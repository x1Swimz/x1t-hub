---
tags: [type/update, status/done]
date: 2026-12-19
scope: x1t-haze-nvenc-and-fps-progress
---

# 2026-12-19 — `x1t-haze` GPU NVENC Acceleration & Live FPS Progress Bar (v2.0.0)

Back to [[update]].

## Summary

Added GPU `h264_nvenc` acceleration (with automatic CPU `libx264` fallback) to the `x1t-haze` 2-stage pipeline and exposed real-time `x1t:fps-progress` percentage and stage feedback in `FpsTab` so encoding no longer appears stalled without progress, then rebuilt `v2.0.0`.

## Key Changes

- **NVENC command builder (`crates/x1t-fps/src/strategies.rs`):** Extracted `haze_vf_filter(info: &VideoInfo)` and added `build_haze_nvenc_ffmpeg_args` using `-c:v h264_nvenc -preset p4 -rc vbr -cq 14 -b:v 0 -maxrate 50M -bufsize 78M -profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -bf 3 -r 60 -fps_mode cfr`, Rec.709 `bt709` x3 + `tv`, `-bsf:v filter_units=remove_types=6`, AAC `164k` 48 kHz stereo (`-an` when no audio), `-movflags +faststart`, and `-progress pipe:1`. Retained CPU `build_ffmpeg_args` for fallback.
- **Runtime detection & fallback (`crates/x1t-fps/src/patcher.rs`):** Checked `list_h264_encoders(&ff.ffmpeg)` for `h264_nvenc` on `is_haze`; on non-zero exit (when not cancelled), removed the partial `encoded_tmp`, logged fallback, and retried CPU `libx264`.
- **Unit test (`crates/x1t-fps/tests/fps_engine_tests.rs`):** Added `haze_nvenc_args_include_gpu_encoder_and_color_tags`.
- **Backend progress events (`src-tauri/src/fps_tools.rs`):** Added `FpsProgressPayload { path, percent, stage }` and replaced the no-op callback in `run_patch_in_process` to emit throttled `x1t:fps-progress` events (`>= 100ms`, `>= 1%`, or `>= 100%`) with stages `"GPU NVENC"`, `"CPU x264"`, and `"Patching MP4"`.
- **Frontend progress UI (`src/features/fps/FpsTab.tsx`):** Subscribed to `x1t:fps-progress`, tracked `progress` and `stage` on `QueueFile`, reset/completed progress cleanly across patching states, and rendered a Crimson `#E5384F` progress bar with `tabular-nums` `%` and stage label while `item.status === "patching"`.

## Verification & Release Rebuild

- `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`cargo fmt --check` workspace + `src-tauri`, `tsc --noEmit`, `next build`, `cargo clippy` workspace + `src-tauri`, `cargo test` workspace `106 passed; 0 failed; 1 ignored` including `haze_nvenc_args_include_gpu_encoder_and_color_tags`, `cargo test` `src-tauri` `62 passed; 0 failed`).
- Rebuilt `src-tauri/target/release/x1t-hub.exe` (`9.84 MiB`, `10,321,408` B, `12/19/2026 12:53:33 PM`) and `src-tauri/target/release/bundle/nsis/X1T Hub_2.0.0_x64-setup.exe` (`58.95 MiB`, `61,813,536` B, `12/19/2026 12:53:33 PM`).
- `tauri build` exited `1` at the final updater `.sig` signing step because `TAURI_SIGNING_PRIVATE_KEY` is unset.

## Modules

- [[x1t-fps]]
- [[FpsTab]]
