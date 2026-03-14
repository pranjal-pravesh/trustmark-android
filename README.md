# TrustMark for Android

A fork of [Adobe TrustMark](https://github.com/adobe/trustmark) modified to run on Android. See [`README_original.md`](README_original.md) for the original documentation.

## Why this fork exists

The original TrustMark Rust library bundles everything into one binary: image preprocessing, ONNX model inference (via the `ort` crate), and postprocessing. Compiling `ort` for Android produces a massive `.so` file (~50MB+), has ABI issues across ARM variants, and cannot use Android's native hardware accelerators (NPU/GPU).

This fork splits the pipeline so that Rust handles the math and Android handles the ML inference separately.

## Architecture

The watermarking pipeline has three stages: preprocessing, model inference, and postprocessing. In the original library, Rust does all three. In this fork, the inference step is removed from Rust and performed by Android's `onnxruntime-android` library instead.

Rust exposes four functions through JNI:

| Function | Input | Output |
|---|---|---|
| `prepareEncodeImage` | RGBA bytes, dimensions, variant | Image tensor `[1, 3, 256, 256]` (196608 floats) |
| `prepareEncodeBits` | Watermark bitstring, BCH version | Bits tensor (100 floats) |
| `finalizeEncode` | Original RGBA bytes, encoder model output, variant, strength | Watermarked RGBA bytes |
| `prepareDecodeImage` | RGBA bytes, dimensions, variant | Image tensor for decoder |
| `finalizeDecode` | Decoder model output (100 floats) | Recovered watermark bitstring |

**Encoding flow:**

```
[Rust] prepareEncodeImage + prepareEncodeBits
        |
        v
[Android/ONNX] Run encoder model
        |
        v
[Rust] finalizeEncode --> watermarked image
```

**Decoding flow:**

```
[Rust] prepareDecodeImage
        |
        v
[Android/ONNX] Run decoder model
        |
        v
[Rust] finalizeDecode --> watermark bitstring
```

## Prerequisites

- Rust toolchain (1.75.0+)
- Android NDK (set `ANDROID_NDK_HOME` environment variable)
- `cargo-ndk`: `cargo install cargo-ndk`
- Android target: `rustup target add aarch64-linux-android`
- ONNX model files: `encoder_Q.onnx` and `decoder_Q.onnx` (from the original TrustMark release)

## Compilation

### For Android

This builds a small `.so` with only the pre/postprocessing and BCH logic, no ONNX runtime:

```bash
cd rust

export ANDROID_NDK_HOME=/path/to/your/ndk

# arm64 (most modern devices)
cargo ndk -t arm64-v8a -- build --release --no-default-features --features android

# The output is at:
# target/aarch64-linux-android/release/libtrustmark.so
```

To also build for 32-bit ARM or x86 emulator:

```bash
# armv7 (older devices)
cargo ndk -t armeabi-v7a -- build --release --no-default-features --features android

# x86_64 (emulator)
cargo ndk -t x86_64 -- build --release --no-default-features --features android
```

### For desktop (full pipeline, for testing)

The default build includes the ONNX runtime so you can test encoding/decoding without Android:

```bash
cd rust
cargo build --release
```

## Android integration

### 1. Add the native library

Copy `libtrustmark.so` into your Android project:

```
app/src/main/jniLibs/arm64-v8a/libtrustmark.so
```

### 2. Add the ONNX Runtime dependency

In your app's `build.gradle.kts`:

```kotlin
dependencies {
    implementation("com.microsoft.onnxruntime:onnxruntime-android:1.17.0")
}
```

### 3. Declare the JNI bridge

Create the Kotlin bridge object. The package must be `com.trustmark.lib` to match the compiled JNI symbols.

```kotlin
package com.trustmark.lib

import android.graphics.Bitmap
import java.nio.ByteBuffer

object TrustmarkBridge {
    init {
        System.loadLibrary("trustmark")
    }

    // -- JNI functions (implemented in Rust) --

    external fun prepareEncodeImage(
        rgbaBytes: ByteArray, width: Int, height: Int, variant: String
    ): FloatArray

    external fun prepareEncodeBits(watermark: String, version: String): FloatArray

    external fun finalizeEncode(
        rgbaBytes: ByteArray, width: Int, height: Int,
        encoderOutput: FloatArray, variant: String, strength: Float
    ): ByteArray

    external fun prepareDecodeImage(
        rgbaBytes: ByteArray, width: Int, height: Int, variant: String
    ): FloatArray

    external fun finalizeDecode(decoderOutput: FloatArray): String

    // -- Bitmap helpers --

    fun bitmapToRgba(bitmap: Bitmap): ByteArray {
        val buffer = ByteBuffer.allocate(bitmap.width * bitmap.height * 4)
        bitmap.copyPixelsToBuffer(buffer)
        return buffer.array()
    }

    fun rgbaToBitmap(rgba: ByteArray, width: Int, height: Int): Bitmap {
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(rgba))
        return bitmap
    }
}
```

### 4. Place the ONNX models

Copy `encoder_Q.onnx` and `decoder_Q.onnx` to your app's assets or download them at runtime. The examples below assume they are available as `File` objects.

### 5. Encode a watermark

```kotlin
import ai.onnxruntime.OnnxTensor
import ai.onnxruntime.OrtEnvironment
import ai.onnxruntime.OrtSession
import com.trustmark.lib.TrustmarkBridge
import java.nio.FloatBuffer

fun encodeWatermark(bitmap: Bitmap, watermarkBits: String, modelsDir: File): Bitmap {
    val env = OrtEnvironment.getEnvironment()
    val session = env.createSession(File(modelsDir, "encoder_Q.onnx").absolutePath)

    val rgba = TrustmarkBridge.bitmapToRgba(bitmap)
    val w = bitmap.width
    val h = bitmap.height

    // Step 1: Prepare tensors
    val imageTensor = TrustmarkBridge.prepareEncodeImage(rgba, w, h, "Q")
    val bitsTensor = TrustmarkBridge.prepareEncodeBits(watermarkBits, "BCH_5")

    // Step 2: Run ONNX encoder
    val imageOnnx = OnnxTensor.createTensor(
        env, FloatBuffer.wrap(imageTensor), longArrayOf(1, 3, 256, 256)
    )
    val bitsOnnx = OnnxTensor.createTensor(
        env, FloatBuffer.wrap(bitsTensor), longArrayOf(1, bitsTensor.size.toLong())
    )

    val encoderOutput: FloatArray
    imageOnnx.use { imgT ->
        bitsOnnx.use { bitsT ->
            val results = session.run(
                mapOf("onnx::Concat_0" to imgT, "onnx::Gemm_1" to bitsT)
            )
            results.use { r ->
                // Flatten the [1, 3, 256, 256] output to a contiguous FloatArray
                @Suppress("UNCHECKED_CAST")
                val out = r[0].value as Array<Array<Array<FloatArray>>>
                val channels = out[0]
                val size = 256 * 256
                encoderOutput = FloatArray(3 * size)
                for (c in 0 until 3) {
                    for (y in 0 until 256) {
                        System.arraycopy(
                            channels[c][y], 0,
                            encoderOutput, c * size + y * 256, 256
                        )
                    }
                }
            }
        }
    }

    // Step 3: Apply watermark to original image
    val watermarkedRgba = TrustmarkBridge.finalizeEncode(rgba, w, h, encoderOutput, "Q", 0.95f)

    session.close()
    return TrustmarkBridge.rgbaToBitmap(watermarkedRgba, w, h)
}
```

### 6. Decode (detect) a watermark

```kotlin
fun decodeWatermark(bitmap: Bitmap, modelsDir: File): String {
    val env = OrtEnvironment.getEnvironment()
    val session = env.createSession(File(modelsDir, "decoder_Q.onnx").absolutePath)

    val rgba = TrustmarkBridge.bitmapToRgba(bitmap)
    val w = bitmap.width
    val h = bitmap.height

    // Step 1: Prepare tensor
    val imageTensor = TrustmarkBridge.prepareDecodeImage(rgba, w, h, "Q")

    // Step 2: Run ONNX decoder
    val imageOnnx = OnnxTensor.createTensor(
        env, FloatBuffer.wrap(imageTensor), longArrayOf(1, 3, 256, 256)
    )

    val decoderOutput: FloatArray
    imageOnnx.use { imgT ->
        val results = session.run(mapOf("image" to imgT))
        results.use { r ->
            @Suppress("UNCHECKED_CAST")
            val raw = r[0].value
            decoderOutput = when (raw) {
                is Array<*> -> (raw as Array<FloatArray>)[0]
                is FloatArray -> raw
                else -> throw IllegalStateException("Unexpected output type")
            }
        }
    }

    // Step 3: Decode the bitstring
    session.close()
    return TrustmarkBridge.finalizeDecode(decoderOutput)
}
```

## Parameters

**Variant** (`"Q"`, `"P"`, `"B"`, `"C"`): The model variant. Each has a corresponding encoder/decoder ONNX file. `Q` is the default and recommended.

**Version** (`"BCH_5"`, `"BCH_3"`, `"BCH_4"`, `"BCH_SUPER"`): The BCH error-correction level. Higher tolerance means fewer data bits. `BCH_5` is a good default.

| Version | Data bits | Bit-flip tolerance |
|---|---|---|
| `BCH_SUPER` | 40 | 8 |
| `BCH_5` | 61 | 5 |
| `BCH_4` | 68 | 4 |
| `BCH_3` | 75 | 3 |

**Strength** (`0.0` to `1.0`): Controls how strongly the watermark is embedded. `0.95` is the default. Higher values are more robust to image manipulation but may become slightly perceptible.

## Changes from the original

This fork modifies only the Rust crate (`rust/`). The Python and JS implementations are untouched.

### What was added

- **`processing.rs`** -- New module exposing `prepare_encode`, `finalize_encode`, `prepare_decode`, and `finalize_decode` as public functions that work without the ONNX runtime.
- **`jni_bridge.rs`** -- JNI bindings that wrap the processing functions for Android/Kotlin.
- **`android` feature flag** in `Cargo.toml` -- Enables the JNI bridge and the `jni` dependency.

### What was changed

- **`lib.rs`** -- Made `processing` and `jni_bridge` modules public. The original `Trustmark` struct and its `encode`/`decode` methods are unchanged and still available behind the `ort-runtime` feature.
- **`image_processing.rs`** -- Made `image_to_tensor`, `tensor_to_image`, `apply_residual`, and `remove_boundary_artifact` functions `pub(crate)` so they can be called from `processing.rs`.
- **`bits.rs`** -- Added `to_f32_vec()` and `from_f32_slice()` methods to convert between `Bits` and flat float arrays for JNI transport.
- **`model.rs`** -- Made `Variant` and `strength_multiplier()` accessible without the `ort-runtime` feature.

### What was NOT changed

- The core watermarking math (tensor operations, residual computation, BCH error correction) is identical to the original.
- The `ort-runtime` feature and the original `Trustmark::encode`/`decode` API still work exactly as before for desktop usage.
- The Python and JS directories are unmodified.
