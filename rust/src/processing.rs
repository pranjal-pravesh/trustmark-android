// Copyright 2025
// TrustMark processing module — pre/post-processing split for Android integration.
//
// This module provides functions to prepare inputs for and process outputs from
// the TrustMark ONNX encoder/decoder models, without requiring the ONNX runtime.
// The ONNX inference itself is expected to be performed externally (e.g. by
// Android's ONNX Runtime).

use image::{DynamicImage, GenericImageView as _, RgbaImage};
use ndarray::{ArrayD, IxDyn};

use crate::bits::Bits;
use crate::image_processing;
use crate::model::Variant;
use crate::bits::Version;
use crate::Error;

/// Result of preparing encoder inputs.
///
/// Contains the flat f32 arrays that should be fed to the ONNX encoder model.
pub struct EncoderInput {
    /// Image tensor, shape [1, 3, 256, 256], 196608 floats.
    /// Feed this to the model input named `"onnx::Concat_0"`.
    pub image_tensor: Vec<f32>,

    /// Watermark bits tensor, shape [1, 100], 100 floats.
    /// Feed this to the model input named `"onnx::Gemm_1"`.
    pub bits_tensor: Vec<f32>,
}

/// Result of preparing decoder input.
pub struct DecoderInput {
    /// Image tensor, shape [1, 3, decode_size, decode_size].
    /// decode_size is 224 for Variant::P, 256 for others.
    /// Feed this to the model input named `"image"`.
    pub image_tensor: Vec<f32>,

    /// The decode size used (224 or 256).
    pub decode_size: u32,
}

/// Prepare the inputs needed for the ONNX encoder model.
///
/// # Arguments
/// * `rgba_data` - Raw RGBA pixel bytes (4 bytes per pixel, row-major)
/// * `width` - Image width in pixels
/// * `height` - Image height in pixels
/// * `watermark` - Bitstring watermark (e.g. "0010101")
/// * `variant` - Model variant (B, C, P, Q)
/// * `version` - Error correction version (Bch3, Bch4, Bch5, BchSuper)
///
/// # Returns
/// An `EncoderInput` containing the image tensor and bits tensor to feed to the ONNX model.
pub fn prepare_encode(
    rgba_data: &[u8],
    width: u32,
    height: u32,
    watermark: String,
    variant: Variant,
    version: Version,
) -> Result<EncoderInput, Error> {
    let img = rgba_to_dynamic_image(rgba_data, width, height)?;

    let encode_size = 256u32;
    let image_tensor = image_processing::image_to_tensor(encode_size, variant, &img)?;
    // iter() traverses in logical (C-contiguous) order [1,3,H,W], regardless of
    // the physical memory layout which may be HWC-interleaved after axis ops.
    let image_tensor_vec: Vec<f32> = image_tensor.iter().copied().collect();

    let bits = Bits::apply_error_correction_and_schema(watermark, version)?;
    let bits_tensor = bits.to_f32_vec();

    Ok(EncoderInput {
        image_tensor: image_tensor_vec,
        bits_tensor,
    })
}

/// Finalize the encoding by applying the encoder model's output to the original image.
///
/// # Arguments
/// * `rgba_data` - Original RGBA pixel bytes (same image passed to `prepare_encode`)
/// * `width` - Image width in pixels
/// * `height` - Image height in pixels
/// * `encoder_output` - The raw f32 output from the ONNX encoder model.
///   This should be the tensor from the output named `"image"`, shape [1, 3, 256, 256] (196608 floats).
/// * `variant` - Model variant (must match what was used in `prepare_encode`)
/// * `strength` - Watermark strength, 0.0 to 1.0 (0.95 is normal)
///
/// # Returns
/// Watermarked image as RGBA bytes (4 bytes per pixel, row-major).
pub fn finalize_encode(
    rgba_data: &[u8],
    width: u32,
    height: u32,
    encoder_output: &[f32],
    variant: Variant,
    strength: f32,
) -> Result<Vec<u8>, Error> {
    let img = rgba_to_dynamic_image(rgba_data, width, height)?;

    let encode_size = 256u32;
    let aspect_ratio = width as f32 / height as f32;

    // Reconstruct the output tensor as an ndarray
    let output_img = ArrayD::from_shape_vec(
        IxDyn(&[1, 3, encode_size as usize, encode_size as usize]),
        encoder_output.to_vec(),
    )
    .map_err(|_| Error::ImageProcessing(image_processing::Error::InvalidShape))?;

    // Recompute the input tensor (same as in prepare_encode)
    let input_tensor = image_processing::image_to_tensor(encode_size, variant, &img)?;

    // Compute residual: strength * strength_multiplier * (output - input)
    let residual = (variant.strength_multiplier() * strength) * (output_img - &input_tensor);

    // Clamp residual to [-0.2, 0.2]
    let mut residual = residual.mapv(|x| x.clamp(-0.2, 0.2));

    // Remove boundary artifacts for extreme aspect ratios or P variant
    if (variant == Variant::Q && !(0.5..=2.0).contains(&aspect_ratio))
        || variant == Variant::P
    {
        residual = image_processing::remove_boundary_artifact(
            residual,
            (width as usize, height as usize),
            variant,
        );
    }

    // Convert residual tensor back to image
    let residual_image = image_processing::tensor_to_image(encode_size, variant, residual)?;

    // Apply residual to original image
    let watermarked = image_processing::apply_residual(img, residual_image);

    // Return as RGBA bytes
    Ok(watermarked.to_rgba8().into_raw())
}

/// Prepare the input needed for the ONNX decoder model.
///
/// # Arguments
/// * `rgba_data` - Raw RGBA pixel bytes (4 bytes per pixel, row-major)
/// * `width` - Image width in pixels
/// * `height` - Image height in pixels
/// * `variant` - Model variant (B, C, P, Q)
///
/// # Returns
/// A `DecoderInput` containing the image tensor to feed to the ONNX model.
pub fn prepare_decode(
    rgba_data: &[u8],
    width: u32,
    height: u32,
    variant: Variant,
) -> Result<DecoderInput, Error> {
    let img = rgba_to_dynamic_image(rgba_data, width, height)?;

    // P variant has a smaller decode size
    let decode_size = if variant == Variant::P { 224 } else { 256 };

    let image_tensor = image_processing::image_to_tensor(decode_size, variant, &img)?;
    // iter() traverses in logical (C-contiguous) order, matching the shape
    // expected by the ONNX runtime on Android.
    let image_tensor_vec: Vec<f32> = image_tensor.iter().copied().collect();

    Ok(DecoderInput {
        image_tensor: image_tensor_vec,
        decode_size,
    })
}

/// Finalize the decoding by converting the decoder model's output to a watermark string.
///
/// # Arguments
/// * `decoder_output` - The raw f32 output from the ONNX decoder model.
///   This should be the tensor from the output named `"output"`, shape [1, 100] (100 floats).
///
/// # Returns
/// The decoded watermark bitstring (e.g. "1011011110011000...").
pub fn finalize_decode(decoder_output: &[f32]) -> Result<String, Error> {
    let bits = Bits::from_f32_slice(decoder_output)?;
    Ok(bits.get_data())
}

// -- Helper --

/// Convert raw RGBA bytes to a DynamicImage.
fn rgba_to_dynamic_image(
    rgba_data: &[u8],
    width: u32,
    height: u32,
) -> Result<DynamicImage, Error> {
    let rgba_image = RgbaImage::from_raw(width, height, rgba_data.to_vec())
        .ok_or(Error::ImageProcessing(image_processing::Error::Image))?;
    Ok(DynamicImage::ImageRgba8(rgba_image))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_encode_output_shapes() {
        // Create a small test image (64x64 RGBA)
        let width = 64u32;
        let height = 64u32;
        let rgba_data = vec![128u8; (width * height * 4) as usize];

        let result = prepare_encode(
            &rgba_data,
            width,
            height,
            "0010101".to_owned(),
            Variant::Q,
            Version::Bch5,
        )
        .unwrap();

        // Image tensor should be [1, 3, 256, 256] = 196608 floats
        assert_eq!(result.image_tensor.len(), 1 * 3 * 256 * 256);
        // Bits tensor should be 100 floats
        assert_eq!(result.bits_tensor.len(), 100);
    }

    #[test]
    fn prepare_decode_output_shapes() {
        let width = 64u32;
        let height = 64u32;
        let rgba_data = vec![128u8; (width * height * 4) as usize];

        let result = prepare_decode(&rgba_data, width, height, Variant::Q).unwrap();

        // Image tensor should be [1, 3, 256, 256] = 196608 floats
        assert_eq!(result.image_tensor.len(), 1 * 3 * 256 * 256);
        assert_eq!(result.decode_size, 256);
    }

    #[test]
    fn prepare_decode_p_variant() {
        let width = 64u32;
        let height = 64u32;
        let rgba_data = vec![128u8; (width * height * 4) as usize];

        let result = prepare_decode(&rgba_data, width, height, Variant::P).unwrap();

        // P variant uses 224x224
        assert_eq!(result.image_tensor.len(), 1 * 3 * 224 * 224);
        assert_eq!(result.decode_size, 224);
    }

    #[test]
    fn finalize_decode_valid() {
        // This is a known valid bitstring from the bits.rs tests
        let input = "1011011110011000111111000000011111011111011100000110110110111000110010101101111010011011000010000001";
        // Convert to f32 values (>= 0 → positive, < 0 → negative)
        let decoder_output: Vec<f32> = input
            .chars()
            .map(|c| if c == '1' { 1.0 } else { -1.0 })
            .collect();

        let result = finalize_decode(&decoder_output).unwrap();
        assert_eq!(
            result,
            "1011011110011000111111000000011111011111011100000110110110111"
        );
    }
}
