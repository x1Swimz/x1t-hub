---
tags: [type/update, status/done]
date: 2026-12-17
scope: smooth-frame-phase1-opt
---

# X1T Smooth Frame Phase 1 Optimization & Low-VRAM Guard

Back to [[update]]

## Changes

- **P1 Bounded 3-Stage Pipeline (`crates/x1t-smooth/src/pipeline.rs`, `crates/x1t-blur/src/pipe_io.rs`):**
  - Replaced sequential decode/infer/encode loop in `run_smooth_pipeline` with a `std::thread::scope` 3-stage pipeline over `mpsc::sync_channel(2)` and pre-seeded RGB24 buffer pools (`5` decode + `4` encode frames).
  - Added `Drop` implementations on `FfmpegPipeSource` and `FfmpegPipeSink` to kill and reap FFmpeg child processes on cancel/error, plus channel-drop-before-join teardown in `run_smooth_pipeline` and deadlock test coverage.
- **P2 Parallel `RGB24 <-> NCHW` & `frame_id` Cache (`crates/x1t-blur/src/rife.rs`, `crates/x1t-smooth/src/engine.rs`):**
  - Parallelized `pad_rgb24_to_nchw_f32`/`f16` (with `OnceLock` 256-entry LUTs), `crop_nchw_f32_to_hwc`/`f16`, and `f32_hwc_to_rgb24` via `rayon`.
  - Added `NchwPairCache<T>` keyed on monotonic `Option<u64>` source `frame_id` and exposed `interpolate_with_ids` / `interpolate_rgb24_with_ids` with bit-for-bit unit test coverage (`nchw_pair_cache_matches_uncached_bit_for_bit`).
- **P4 DirectML Arena Tuning (`crates/x1t-blur/src/rife.rs`):**
  - Configured `with_intra_threads(4)` and `memory.enable_memory_arena_shrinkage = "cpu:0;gpu:0"` on `OrtRifeInterpolator` sessions while keeping DirectML-only `with_memory_pattern(false)` and `with_parallel_execution(false)`.
- **Low-VRAM Warning Banner (`src/features/smooth/SmoothFrameTab.tsx`, `src/app/page.tsx`):**
  - Passed existing `batchQueue.gpu` telemetry into `SmoothFrameTab` (zero duplicate polling) and added a non-blocking amber warning banner above `Interpolate Video` when free VRAM `< 2.0 GB`.

## Verification & Build Artifacts

- **QC gates (`.\scripts\qc.ps1 -Build`):** All 8 QC gates passed (`cargo fmt --check` `0.5s`/`0.2s`, `tsc --noEmit` `1.8s`, `next build` `11.5s`, `cargo clippy` `0.4s`/`2.9s`, `cargo test` workspace `1.6s` including `20` `x1t-blur` + `9` `x1t-smooth`, `cargo test` `src-tauri` `8.5s` `63` passed).
- **Rebuilt `v1.8.0` artifacts (`tauri build`):**
  - `src-tauri/target/release/x1t-hub.exe` — `10,244,096` bytes (`9.77 MiB`)
  - `src-tauri/target/release/bundle/nsis/X1T Hub_1.8.0_x64-setup.exe` — `61,816,552` bytes (`58.95 MiB`)
- **Updater signing status:** Exited `1` at final updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset for placeholder `pubkey` in `src-tauri/tauri.conf.json`).

## Files Modified

- `crates/x1t-blur/src/pipe_io.rs`
- `crates/x1t-blur/src/rife.rs`
- `crates/x1t-smooth/src/engine.rs`
- `crates/x1t-smooth/src/pipeline.rs`
- `src/app/page.tsx`
- `src/features/smooth/SmoothFrameTab.tsx`

## Connected Modules

- [[x1t-blur]]
- [[x1t-smooth]]
- [[SmoothFrameTab]]
