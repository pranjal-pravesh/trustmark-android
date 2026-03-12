# TrustMark for Android (Rust Processing Core)

> **Note:** For the original Adobe TrustMark documentation, see [`README_original.md`](README_original.md).

This repository is a specialized fork of the [Adobe TrustMark](https://github.com/adobe/trustmark) library. It has been specifically architected and refactored to enable **seamless, lightweight, and 100% accurate watermarking on Android devices**.

## 📱 The Android Problem

The original TrustMark Rust library orchestrates everything internally: it pre-processes the image, runs the ONNX Machine Learning models using the Rust `ort` crate, and then post-processes the results. 

**Why doesn't this work on Android?**
Attempting to compile the `ort` ONNX Runtime into a single Rust `.so` library for Android results in massive file sizes (~50MB+), ABI compatibility nightmares across different ARM architectures, and conflicts with Android's native hardware accelerators (NPU/GPU).

## 🏗️ The Solution: Split Architecture

To bring TrustMark to Android efficiently, we **decoupled the math from the machine learning**. 

Instead of Rust doing everything, we force Rust and Kotlin to work as a team:
1. **Rust does what it's best at:** Pixel-perfect image manipulation, heavy tensor math, and the incredibly complex BCH error-correction coding.
2. **Android/Kotlin does what it's best at:** Running the ONNX models natively using the official `onnxruntime-android` library, which automatically leverages device hardware.

### How it works under the hood:

The core codebase remains identical, but the ML is now optional. When building for Android, we drop the ONNX runtime completely and expose four pure-math functions:

- `prepare_encode`: Takes an image and a watermark string → Outputs raw tensors for the model.
- `finalize_encode`: Takes the ONNX model's output tensor → Applies residuals and outputs a watermarked image.
- `prepare_decode`: Takes an image → Outputs a raw tensor for the model.
- `finalize_decode`: Takes the ONNX model's output tensor → Decodes the BCH error correction and returns the watermark string.

## ⚙️ Compilation Guide

Because of the architectural split, this repository can be compiled in two ways.

### 1. Compiling for Android (The Split Pipeline)
This strips out all ML dependencies and produces a tiny, ultra-fast `libtrustmark.so` file containing just the preprocessing, postprocessing, and BCH logic.

```bash
cd rust
# The --no-default-features flag disables the ONNX runtime
cargo build --no-default-features --release --target aarch64-linux-android
```

### 2. Compiling for Windows/Desktop (The Original Pipeline)
If you want to test the full pipeline (including ONNX inference) on your computer, simply build it normally. The `ort-runtime` feature is enabled by default.

```bash
cd rust
cargo build --release
```

## 🔄 The Android/Kotlin Workflow (Conceptual)

Once you compile the `.so` file and include it in your Android project, the encoding workflow looks like this:

```kotlin
// 1. RUST: Pre-process the image and watermark into model-ready tensors
val inputs = TrustmarkBridge.prepareEncode(imageBytes, width, height, "MyWatermark", "Q", "BCH_5")

// 2. KOTLIN: Run the native Android ONNX model using Rust's prepared tensors
val modelOutputTensor = onnxSession.run(inputs.imageTensor, inputs.bitsTensor)

// 3. RUST: Post-process the model's output to generate the final watermarked image
val watermarkedBytes = TrustmarkBridge.finalizeEncode(imageBytes, width, height, modelOutputTensor, "Q", 0.95f)
```

By manually orchestrating these three steps in series, you get exactly the same results as the original Python/Rust implementation, but with a drastically smaller app size and native Android performance!
