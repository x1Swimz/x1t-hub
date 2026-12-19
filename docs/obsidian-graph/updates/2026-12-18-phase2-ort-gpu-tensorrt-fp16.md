---
tags: [type/update, status/done]
date: 2026-12-18
scope: phase2-ort-gpu-tensorrt-fp16
---

# Phase 2 Optimize: On-Demand ORT CUDA 12 / TensorRT FP16 GPU Pack

Back to [[update]]

## Architectural Decisions & Changes

- **Isolated On-Demand GPU Pack (`crates/x1t-blur/src/manifest.rs`, `crates/x1t-blur/src/runtime_manager.rs`):**
  - Added `GpuPackComponent` manifest entries (`onnxruntime-win-x64-gpu-1.23.0.zip` + official PyPI `win_amd64` wheels `nvidia-cuda-runtime-cu12`, `nvidia-cublas-cu12`, `nvidia-cufft-cu12`, `nvidia-cuda-nvrtc-cu12`, `nvidia-cudnn-cu12`, `tensorrt-cu12-libs`) with verified SHA-256 checksums.
  - Installed into `~/.x1t-hub/ort-gpu/` via `install_gpu_runtime_pack` and `extract_matching_dlls_from_zip` without touching `~/.x1t-hub/vs-plugins/` so DirectML fallback stays intact.
- **EP Priority, DLL Loading & TensorRT Cache (`crates/x1t-blur/src/rife.rs`, `crates/x1t-smooth/src/engine.rs`, `src-tauri/src/smooth_tools.rs`):**
  - Upgraded `discover_native_runtime_with_gpu_in` to prioritize `~/.x1t-hub/ort-gpu` and backends in `TensorRT -> CUDA -> OpenVINO -> DirectML -> CPU` order, logging selected EP and fallback causes.
  - Registered `~/.x1t-hub/ort-gpu` via `PATH` and Windows `SetDllDirectoryW` before `ort::init_from`.
  - Enabled TensorRT FP16 + Engine Cache + Timing Cache in `~/.x1t-hub/trt-cache/<model_stem>_<w>x<h>` (excluded from `TempTracker`) and added a dummy `"init"` warmup pass (`OrtRifeInterpolator::warmup` / `OrtRifeEngine::warmup`) so engine compilation completes during `"init"` instead of stalling `Frame 1/N`.
- **Tauri & UI Controls (`src-tauri/src/blur_tools.rs`, `commands.rs`, `lib.rs`, `src/features/smooth/types.ts`, `SmoothFrameTab.tsx`):**
  - Added `blur_install_gpu_pack` command and the **Install CUDA/TRT Pack** action in `SmoothFrameTab`.

## Verification & Build Artifacts

- **Live GPU EP verification:** `cargo test -p x1t-blur live_ort_gpu_loads_tensorrt_or_cuda_not_cpu -- --ignored --nocapture` confirmed `EP=TensorRT` (`fp16=true`); live `tauri dev` initialized `EP=TensorRT` and generated `.engine` cache in `~/.x1t-hub/trt-cache/`.
- **QC gates (`.\scripts\qc.ps1 -Build`):** All 8 QC gates passed (`cargo fmt --check` `0.5s`/`0.2s`, `tsc --noEmit` `2.1s`, `next build` `13.7s`, `cargo clippy` workspace `1.1s` `0` warnings + `src-tauri` `3.7s`, `cargo test` workspace `6.3s` + `src-tauri` `10.8s` `63` passed).
- **Build outputs:**
  - `src-tauri/target/release/x1t-hub.exe` — `10,277,376` bytes (`9.8 MiB`)
  - `src-tauri/target/release/bundle/nsis/X1T Hub_1.8.0_x64-setup.exe` — `61,794,873` bytes (`58.93 MiB`)
  - `tauri build` exited `1` at updater signing (intentionally skipped `.sig` without `TAURI_SIGNING_PRIVATE_KEY`; release signing runs via `scripts/release-codeberg.ps1`).

## Files Modified

- `crates/x1t-blur/src/manifest.rs`
- `crates/x1t-blur/src/runtime_manager.rs`
- `crates/x1t-blur/src/rife.rs`
- `crates/x1t-smooth/src/engine.rs`
- `src-tauri/src/blur_tools.rs`
- `src-tauri/src/smooth_tools.rs`
- `src-tauri/src/commands.rs`
- `src-tauri/src/lib.rs`
- `src/features/smooth/types.ts`
- `src/features/smooth/SmoothFrameTab.tsx`

## Connected Modules

- [[x1t-blur]]
- [[x1t-smooth]]
- [[SmoothFrameTab]]
