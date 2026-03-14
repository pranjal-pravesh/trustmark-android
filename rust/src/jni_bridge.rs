// TrustMark JNI Bridge
//
// This module exposes the TrustMark processing functions to Android/Kotlin via JNI.
// It is only compiled when the "android" feature is enabled.
//
// The JNI function names follow the convention:
//   Java_{package}_{ClassName}_{methodName}
//
// In Kotlin, these are declared as:
//   package com.trustmark.lib
//   object TrustmarkBridge {
//       init { System.loadLibrary("trustmark") }
//       external fun prepareEncode(...): FloatArray
//       ...
//   }

#![cfg(feature = "android")]

use jni::objects::{JByteArray, JClass, JFloatArray, JString};
use jni::sys::{jfloat, jfloatArray, jint};
use jni::JNIEnv;

use crate::model::Variant;
use crate::bits::Version;
use crate::processing;

// ---------------------------------------------------------------------------
//  Helper: Parse Variant from a Java string like "Q", "P", "B", "C"
// ---------------------------------------------------------------------------
fn parse_variant(env: &mut JNIEnv, variant: &JString) -> Variant {
    let s: String = env.get_string(variant).unwrap().into();
    s.parse::<Variant>().unwrap_or(Variant::Q)
}

// ---------------------------------------------------------------------------
//  Helper: Parse Version from a Java string like "BCH_5", "BCH_SUPER", etc.
// ---------------------------------------------------------------------------
fn parse_version(env: &mut JNIEnv, version: &JString) -> Version {
    let s: String = env.get_string(version).unwrap().into();
    s.parse::<Version>().unwrap_or(Version::Bch5)
}

// ===========================================================================
//  ENCODING
// ===========================================================================

/// Prepare inputs for the ONNX encoder model.
///
/// Kotlin signature:
/// ```kotlin
/// external fun prepareEncodeImage(
///     rgbaBytes: ByteArray, width: Int, height: Int,
///     variant: String
/// ): FloatArray   // image tensor, shape [1, 3, 256, 256] = 196608 floats
/// ```
#[no_mangle]
pub extern "system" fn Java_com_trustmark_lib_TrustmarkBridge_prepareEncodeImage(
    mut env: JNIEnv,
    _class: JClass,
    rgba_bytes: JByteArray,
    width: jint,
    height: jint,
    variant: JString,
) -> jfloatArray {
    let rgba = env.convert_byte_array(&rgba_bytes).unwrap();
    let variant = parse_variant(&mut env, &variant);

    let tensor = crate::image_processing::image_to_tensor(
        256,
        variant,
        &rgba_to_image(&rgba, width as u32, height as u32),
    )
    .unwrap();

    // iter() traverses in logical (C-contiguous) order [1,3,H,W], regardless of
    // the physical memory layout which may be HWC-interleaved after axis ops.
    let data: Vec<f32> = tensor.iter().copied().collect();
    let out = env.new_float_array(data.len() as i32).unwrap();
    env.set_float_array_region(&out, 0, &data).unwrap();
    out.into_raw()
}

/// Prepare the watermark bitstring tensor for the ONNX encoder model.
///
/// Kotlin signature:
/// ```kotlin
/// external fun prepareEncodeBits(
///     watermark: String, version: String
/// ): FloatArray   // bits tensor, 100 floats
/// ```
#[no_mangle]
pub extern "system" fn Java_com_trustmark_lib_TrustmarkBridge_prepareEncodeBits(
    mut env: JNIEnv,
    _class: JClass,
    watermark: JString,
    version: JString,
) -> jfloatArray {
    let wm: String = env.get_string(&watermark).unwrap().into();
    let ver = parse_version(&mut env, &version);

    let bits = crate::bits::Bits::apply_error_correction_and_schema(wm, ver).unwrap();
    let data = bits.to_f32_vec();

    let out = env.new_float_array(data.len() as i32).unwrap();
    env.set_float_array_region(&out, 0, &data).unwrap();
    out.into_raw()
}

/// Finalize encoding: apply the ONNX encoder's output to the original image.
///
/// Kotlin signature:
/// ```kotlin
/// external fun finalizeEncode(
///     rgbaBytes: ByteArray, width: Int, height: Int,
///     encoderOutput: FloatArray,   // [1, 3, 256, 256] from ONNX
///     variant: String, strength: Float
/// ): ByteArray   // watermarked RGBA bytes
/// ```
#[no_mangle]
pub extern "system" fn Java_com_trustmark_lib_TrustmarkBridge_finalizeEncode(
    mut env: JNIEnv,
    _class: JClass,
    rgba_bytes: JByteArray,
    width: jint,
    height: jint,
    encoder_output: JFloatArray,
    variant: JString,
    strength: jfloat,
) -> jni::sys::jbyteArray {
    let rgba = env.convert_byte_array(&rgba_bytes).unwrap();
    let variant = parse_variant(&mut env, &variant);

    let output_len = env.get_array_length(&encoder_output).unwrap() as usize;
    let mut output_data = vec![0f32; output_len];
    env.get_float_array_region(&encoder_output, 0, &mut output_data).unwrap();

    let result = processing::finalize_encode(
        &rgba,
        width as u32,
        height as u32,
        &output_data,
        variant,
        strength,
    )
    .unwrap();

    let out = env.byte_array_from_slice(&result).unwrap();
    out.into_raw()
}

// ===========================================================================
//  DECODING
// ===========================================================================

/// Prepare the input for the ONNX decoder model.
///
/// Kotlin signature:
/// ```kotlin
/// external fun prepareDecodeImage(
///     rgbaBytes: ByteArray, width: Int, height: Int,
///     variant: String
/// ): FloatArray   // image tensor, shape [1, 3, 256, 256] or [1, 3, 224, 224]
/// ```
#[no_mangle]
pub extern "system" fn Java_com_trustmark_lib_TrustmarkBridge_prepareDecodeImage(
    mut env: JNIEnv,
    _class: JClass,
    rgba_bytes: JByteArray,
    width: jint,
    height: jint,
    variant: JString,
) -> jfloatArray {
    let rgba = env.convert_byte_array(&rgba_bytes).unwrap();
    let variant = parse_variant(&mut env, &variant);

    let decode_size = if variant == Variant::P { 224 } else { 256 };

    let tensor = crate::image_processing::image_to_tensor(
        decode_size,
        variant,
        &rgba_to_image(&rgba, width as u32, height as u32),
    )
    .unwrap();

    // iter() traverses in logical (C-contiguous) order, matching the shape
    // expected by the ONNX runtime on Android.
    let data: Vec<f32> = tensor.iter().copied().collect();
    let out = env.new_float_array(data.len() as i32).unwrap();
    env.set_float_array_region(&out, 0, &data).unwrap();
    out.into_raw()
}

/// Finalize decoding: convert the ONNX decoder's output to a watermark string.
///
/// Kotlin signature:
/// ```kotlin
/// external fun finalizeDecode(
///     decoderOutput: FloatArray   // [1, 100] from ONNX, or just 100 floats
/// ): String   // the recovered watermark bitstring
/// ```
#[no_mangle]
pub extern "system" fn Java_com_trustmark_lib_TrustmarkBridge_finalizeDecode(
    mut env: JNIEnv,
    _class: JClass,
    decoder_output: JFloatArray,
) -> jni::sys::jstring {
    let len = env.get_array_length(&decoder_output).unwrap() as usize;
    let mut data = vec![0f32; len];
    env.get_float_array_region(&decoder_output, 0, &mut data).unwrap();

    let watermark = processing::finalize_decode(&data).unwrap_or_default();

    let jstr = env.new_string(&watermark).unwrap();
    jstr.into_raw()
}

// ---------------------------------------------------------------------------
//  Internal helper
// ---------------------------------------------------------------------------
fn rgba_to_image(rgba: &[u8], width: u32, height: u32) -> image::DynamicImage {
    let rgba_image = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .expect("Invalid RGBA data dimensions");
    image::DynamicImage::ImageRgba8(rgba_image)
}
