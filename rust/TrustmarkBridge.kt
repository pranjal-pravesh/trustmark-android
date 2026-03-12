/**
 * TrustMark Android Bridge
 *
 * This Kotlin file is the counterpart to the Rust JNI bridge.
 * Copy this file into your Android project.
 *
 * Setup:
 * 1. Place the compiled `libtrustmark.so` files into:
 *    app/src/main/jniLibs/arm64-v8a/libtrustmark.so
 *    app/src/main/jniLibs/armeabi-v7a/libtrustmark.so
 *
 * 2. Place the ONNX model files (encoder_Q.onnx, decoder_Q.onnx) into:
 *    app/src/main/assets/
 *
 * 3. Add ONNX Runtime dependency to your app/build.gradle:
 *    implementation("com.microsoft.onnxruntime:onnxruntime-android:1.16.3")
 */

package com.trustmark.lib

import android.graphics.Bitmap
import java.nio.ByteBuffer

object TrustmarkBridge {

    init {
        System.loadLibrary("trustmark")
    }

    // -----------------------------------------------------------------------
    //  JNI functions (implemented in Rust)
    // -----------------------------------------------------------------------

    /** Prepare image tensor for encoder. Returns FloatArray [1,3,256,256] = 196608 floats */
    external fun prepareEncodeImage(rgbaBytes: ByteArray, width: Int, height: Int, variant: String): FloatArray

    /** Prepare watermark bits tensor. Returns FloatArray of 100 floats */
    external fun prepareEncodeBits(watermark: String, version: String): FloatArray

    /** Apply encoder output to original image. Returns watermarked RGBA bytes */
    external fun finalizeEncode(rgbaBytes: ByteArray, width: Int, height: Int, encoderOutput: FloatArray, variant: String, strength: Float): ByteArray

    /** Prepare image tensor for decoder. Returns FloatArray [1,3,256,256] or [1,3,224,224] */
    external fun prepareDecodeImage(rgbaBytes: ByteArray, width: Int, height: Int, variant: String): FloatArray

    /** Decode watermark from model output. Returns watermark bitstring */
    external fun finalizeDecode(decoderOutput: FloatArray): String

    // -----------------------------------------------------------------------
    //  High-level convenience methods (Kotlin)
    // -----------------------------------------------------------------------

    /**
     * Encode a watermark into a Bitmap.
     *
     * @param bitmap       The input image
     * @param watermark    Bitstring watermark (e.g. "0010101")
     * @param onnxSession  An OrtSession loaded with the encoder ONNX model
     * @param variant      Model variant: "Q", "P", "B", or "C" (default: "Q")
     * @param version      BCH version: "BCH_5", "BCH_SUPER", etc. (default: "BCH_5")
     * @param strength     Watermark strength 0.0-1.0 (default: 0.95)
     * @return             Watermarked Bitmap
     */
    // fun encode(
    //     bitmap: Bitmap,
    //     watermark: String,
    //     onnxSession: OrtSession,
    //     variant: String = "Q",
    //     version: String = "BCH_5",
    //     strength: Float = 0.95f
    // ): Bitmap {
    //     val rgba = bitmapToRgba(bitmap)
    //     val w = bitmap.width
    //     val h = bitmap.height
    //
    //     // Step 1: Rust pre-processing
    //     val imageTensor = prepareEncodeImage(rgba, w, h, variant)
    //     val bitsTensor  = prepareEncodeBits(watermark, version)
    //
    //     // Step 2: ONNX inference (Kotlin)
    //     val inputMap = mapOf(
    //         "onnx::Concat_0" to OnnxTensor.createTensor(env, FloatBuffer.wrap(imageTensor), longArrayOf(1, 3, 256, 256)),
    //         "onnx::Gemm_1"   to OnnxTensor.createTensor(env, FloatBuffer.wrap(bitsTensor), longArrayOf(1, 100))
    //     )
    //     val results = onnxSession.run(inputMap)
    //     val encoderOutput = (results[0].value as Array<*>)  // extract float array
    //
    //     // Step 3: Rust post-processing
    //     val watermarkedRgba = finalizeEncode(rgba, w, h, encoderOutput, variant, strength)
    //
    //     return rgbaToBitmap(watermarkedRgba, w, h)
    // }

    // -----------------------------------------------------------------------
    //  Bitmap ↔ RGBA helpers
    // -----------------------------------------------------------------------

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
