---
tags: [type/module, layer/backend]
---

# x1t-blur

ONNX Runtime / DirectML inference and FFmpeg pipe I/O crate (`crates/x1t-blur`) plus Tauri bridge (`src-tauri/src/blur_tools.rs`).

## Responsibilities

- Manages shared ONNX Runtime / TensorRT / DirectML execution provider setup and model runtime provisioning (`runtime_manager.rs`).
- Provides reusable `FrameSource` / `FrameSink` RGB24 streaming pipes (`pipe_io.rs`) and scene-cut detection (`scdet`).
- Executes AI blur masking jobs and exposes shared runtime helpers to sibling crates.

## Dependencies & Connections

- Consumed by [[x1t-smooth]] (`pipe_io`, `scdet`, `runtime_manager`, `native-ort` feature, and `BlurJobManager` helpers).
- Scheduled by [[batch-queue]] for queued processing and cross-tool handoffs.

## Changelog

- [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]] — Added 9 `proptest` invariants (`accumulator.rs` zero-frame/finite-gamma fixes, `weights.rs` pre-resample non-finite check), P1 bounded buffer pools in `pipeline.rs` (`WindowState` free pool `64 MiB`/`8`, `InterpCache` FIFO `256 MiB`/`32`, `-95.2%` to `-97.7%` alloc MiB, bit-exact), and P2 `SingleSlotCache<K, V>` (`max = 1`, Drop-Before-Create, completion-time `should_keep_cached` callback) in `blur_tools.rs`.
- [[2026-12-18-phase2-ort-gpu-tensorrt-fp16]] — Added on-demand `ort-gpu` CUDA 12 / cuDNN 9 / TensorRT 10 pack downloader, `SetDllDirectoryW` DLL registration, `TensorRT -> CUDA -> DirectML -> CPU` discovery, TRT engine/timing cache + warmup, and unit tests.
- [[2026-12-18-round1-clippy-and-smooth-tab-memo]] — Cleared all 7 Clippy warnings in `pipeline.rs`, `rife.rs`, `weights.rs`, and `examples/blur_bench.rs` (`0` workspace warnings).
- [[2026-12-17-smooth-frame-phase1-opt-and-vram-guard]] — Added `rayon` + LUT `RGB24 <-> NCHW` conversion, `NchwPairCache<T>`, ORT arena shrinkage, and `Drop` process cleanup on `FfmpegPipeSource`/`FfmpegPipeSink`.
- [[2026-12-17-rife-6ch-input-layout-fix]] — Fixed ONNX RIFE input layout detection (`7-ch`, `6-ch + timestep`, `6-ch fixed 0.5` with depth-4 midpoint bisection, and 3-input `[1, 1, 1, 1]` timestep shapes) in `crates/x1t-blur/src/rife.rs`.
- [[2026-12-17-x1t-smooth-frame-m1-m4]] — Extended `pipe_io.rs`, `runtime_manager.rs`, and `blur_tools.rs` to support shared runtime and streaming needs in `x1t-smooth`.
