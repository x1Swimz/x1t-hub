---
tags: [type/hub, project/changelog]
updated: 2026-12-19
---

# Project Changelog Hub

Root Obsidian hub for verified features, milestones, refactors, and bug fixes.

## 2026-12-19 — [[2026-12-19-zilem-quality-x264-preset]]

- Upgraded `zilem` strategy to 2-stage pipeline (`libx264 -preset fast -crf 18 -profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -bf 3 -r 60 -fps_mode cfr`, Rec.709 SDR tags, AAC `196k` 48kHz stereo + 1-pass `loudnorm=I=-14:TP=-1.4:LRA=10`, `-movflags +faststart`, then Zilem V1 box patch without `LFE+LFE2` tail bug) in `strategies.rs` and `patcher.rs`; kept `zilem-mobile`/`zilem-v3` lossless.
- Narrowed staging checks in `patcher.rs` and `crates/x1t-cli/src/main.rs` to `zilem-mobile`/`zilem-v3`, and added `zilem_strategy_builds_quality_x264_ffmpeg_args` in `fps_engine_tests.rs`.
- Moved `X1T Zilem (Quality x264 CRF 18)` into the `Recommended` dropdown group (keeping 3 grid cards), excluded `zilem` from `requiresH264`, and added `"zilem"` to `isKnownStrategy` in `FpsTab.tsx`.
- Turned off all Smart Pre-flight & Remediation defaults (`auto_normalize_audio: false` in `settings.rs`; `fixCodec`/`normalizeAudio` default `false` in `FpsTab.tsx`).
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`0` workspace warnings, `fps_engine_tests` `11/11`, `src-tauri` `63/63`) and built `X1T Hub_1.8.0_x64-setup.exe` (`58.95 MiB`) + `x1t-hub.exe` (`9.82 MiB`); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-fps]], [[x1t-core]], [[x1t-cli]], [[FpsTab]]

## 2026-12-18 — [[2026-12-18-phase2-ort-gpu-tensorrt-fp16]]

- Added on-demand `~/.x1t-hub/ort-gpu/` downloader (`onnxruntime-gpu 1.23.0` + CUDA 12.9 / cuBLAS / cuFFT 11.4 / NVRTC / cuDNN 9 / TensorRT 10.16 wheels with SHA-256 verification) in `manifest.rs` and `runtime_manager.rs`, keeping `vs-plugins/` untouched.
- Upgraded `rife.rs` discovery and EP fallback (`TensorRT -> CUDA -> OpenVINO -> DirectML -> CPU`) with Windows `SetDllDirectoryW`, TensorRT FP16 engine/timing cache (`~/.x1t-hub/trt-cache/<model>_<w>x<h>`), and `"init"` warmup pass (`warmup` in `rife.rs`, `engine.rs`, `smooth_tools.rs`).
- Added `blur_install_gpu_pack` Tauri command (`blur_tools.rs`, `commands.rs`, `lib.rs`) and **Install CUDA/TRT Pack** button in `SmoothFrameTab.tsx`.
- **Verification & Build:** `live_ort_gpu_loads_tensorrt_or_cuda_not_cpu` passed (`EP=TensorRT`); `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`0` workspace warnings, `63` `src-tauri` tests passed) and built `X1T Hub_1.8.0_x64-setup.exe` (`58.93 MiB`) + `x1t-hub.exe` (`9.8 MiB`), skipping `.sig` updater signing.
- **Modules:** [[x1t-blur]], [[x1t-smooth]], [[SmoothFrameTab]]

## 2026-12-18 — [[2026-12-18-round1-clippy-and-smooth-tab-memo]]

- Cleared all Clippy warnings in `crates/x1t-blur` (`0` workspace warnings) across `pipeline.rs`, `rife.rs`, `weights.rs`, and `examples/blur_bench.rs`.
- Wrapped `SmoothFrameTab` in `React.memo`, passed rounded primitive `freeVramGb` from `src/app/page.tsx`, and extracted `LowVramBanner` + `RenderStatusLine` to prevent `batchQueue.gpu` re-renders.
- Ignored `brandkit/` + `preset-comparison-video/` in `.gitignore` and pointed `codeberg` remote to `https://codeberg.org/x1Swimzft/x1t-hub.git`.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`0` workspace clippy warnings, `63` `src-tauri` tests passed) and built `X1T Hub_1.8.0_x64-setup.exe` (`58.95 MiB`) + `x1t-hub.exe` (`9.77 MiB`); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-blur]], [[SmoothFrameTab]]

## 2026-12-17 — [[2026-12-17-smooth-frame-phase1-opt-and-vram-guard]]

- Implemented bounded 3-stage `Decode -> Infer -> Encode` pipeline (`sync_channel(2)` + recycled pools) and `Drop` FFmpeg child cleanup in `crates/x1t-smooth/src/pipeline.rs` and `crates/x1t-blur/src/pipe_io.rs`.
- Parallelized `RGB24 <-> NCHW` conversion (`rayon` + LUTs), added `NchwPairCache<T>` keyed on `frame_id`, and configured ORT arena shrinkage in `crates/x1t-blur/src/rife.rs` and `crates/x1t-smooth/src/engine.rs`.
- Added non-blocking `< 2.0 GB` free VRAM warning banner in `SmoothFrameTab.tsx` reusing `batchQueue.gpu` telemetry.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`20` `x1t-blur`, `9` `x1t-smooth`, `63` `src-tauri`) and rebuilt `X1T Hub_1.8.0_x64-setup.exe` (`58.95 MiB`) + `x1t-hub.exe` (`9.77 MiB`); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-blur]], [[x1t-smooth]], [[SmoothFrameTab]]

## 2026-12-17 — [[2026-12-17-rife-6ch-input-layout-fix]]

- Fixed ONNX RIFE input tensor dimension mismatch (`Got: 7 Expected: 6` on `rife_v4.26_heavy_scale10.onnx`) in `crates/x1t-blur/src/rife.rs`.
- Implemented `detect_input_layout` and `detect_timestep_shape` supporting 7+ channel concat, 6-channel + separate `timestep` (`[1]`, `[1, 1]`, `[1, 1, 1, 1]`, `[1, 1, H, W]`), 3-input `[1, 1, 1, 1]`, and 6-channel fixed `t = 0.5` with zero-allocation iterative midpoint bisection (max depth `4`).
- Added unit tests for all RIFE input layouts and midpoint bisection scheduling.
- **Verification:** `.\scripts\qc.ps1` passed all 8 gates (`fmt`, `tsc`, `next build`, `clippy`, `cargo test` workspace + `src-tauri` `63` passed, `x1t-blur` `19` passed).
- **Modules:** [[x1t-blur]], [[x1t-smooth]]

## 2026-12-17 — [[2026-12-17-v1-8-0-release]]

- Added `"_smooth"` to `is_watch_video` ignored suffixes and unit test in `src-tauri/src/workflow.rs` to prevent Watch Folder loops on Smooth Frame outputs.
- Bumped version from `1.7.0` to `1.8.0` across `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, and `Cargo.toml`.
- Ran `.\scripts\qc.ps1 -Build`: all 8 QC gates passed (`fmt`, `tsc`, `next build`, `clippy`, `cargo test` workspace + `src-tauri` 63 passed) and built `X1T Hub_1.8.0_x64-setup.exe` (`58.93 MiB`) plus `x1t-hub.exe` (`9.72 MiB`); `tauri build` exited 1 at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-smooth]], [[x1t-blur]], [[x1t-fps]], [[batch-queue]], [[SmoothFrameTab]]

## 2026-12-17 — [[2026-12-17-x1t-smooth-frame-m1-m4]]

- Added workspace crate `x1t-smooth` (`engine`, `pipeline`, `probe`, `settings`) with 2-frame RGB24 arbitrary-timestep interpolation and scene-cut fallback, reusing `x1t-blur` pipe I/O and ORT/DirectML runtime management plus `x1t-fps` metadata patching.
- Wired Tauri backend commands and pipeline bridge (`smooth_tools`, `commands`, `lib`, `workflow`) emitting `x1t:smooth-progress` events and persisting `~/.x1t-hub/smooth_settings.json`.
- Integrated Smooth Frame jobs into the batch queue and cross-tab handoff system (`batch_queue`, `BatchQueueDrawer`, `handoff`).
- Built the `SmoothFrameTab` UI (`SmoothFrameTab`, `fpsMath`, `types`) and registered the tab in `page.tsx`.
- **Verification:** Initial graph bootstrap from the current working tree; test/build suites were not executed during documentation bootstrap.
- **Modules:** [[x1t-smooth]], [[x1t-blur]], [[x1t-fps]], [[batch-queue]], [[SmoothFrameTab]]
