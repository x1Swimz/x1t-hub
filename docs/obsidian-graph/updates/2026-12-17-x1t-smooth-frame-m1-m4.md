---
tags: [type/update, status/done]
date: 2026-12-17
scope: x1t-smooth-frame
---

# X1T Smooth Frame (M1–M4)

Back to [[update]]

## Architectural Decisions

- **Shared inference & pipe I/O:** `x1t-smooth` depends on `x1t-blur` (`pipe_io::FrameSource`, `pipe_io::FrameSink`, `scdet::is_scene_cut`, `runtime_manager`, and `native-ort`) instead of duplicating ONNX Runtime / DirectML provisioning or FFmpeg raw-frame streaming.
- **Streaming 2-frame interpolation:** `run_smooth_pipeline` processes frames through a 2-frame RGB24 sliding window with arbitrary timestep multipliers (`>= 1.0`) and scene-cut fallback so memory stays bounded.
- **Post-interpolation metadata patching:** Reuses `x1t-fps` alongside `x1t-core` (`FpsSettings`) to optionally apply `x1t-haze` / `x1t-bxd` metadata patching after smoothing.
- **Tauri & Batch Queue integration:** `smooth_tools` wraps probe, render, settings persistence (`~/.x1t-hub/smooth_settings.json`), and `x1t:smooth-progress` IPC events, while `batch_queue` and `handoff` connect Smooth Frame with Downloader, FPS Patcher, and Blur.
- **Frontend math & presets:** `SmoothFrameTab` pairs with `fpsMath.ts` and `types.ts` to compute target multipliers, output presets, and runtime download/status state.

## Files Added / Modified

- Workspace & Crates: `Cargo.toml`, `Cargo.lock`, `crates/x1t-smooth/Cargo.toml`, `crates/x1t-smooth/src/lib.rs`, `crates/x1t-smooth/src/engine.rs`, `crates/x1t-smooth/src/pipeline.rs`, `crates/x1t-smooth/src/probe.rs`, `crates/x1t-smooth/src/settings.rs`
- Shared Blur Runtime: `crates/x1t-blur/src/pipe_io.rs`, `crates/x1t-blur/src/runtime_manager.rs`
- Tauri Backend: `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/src/smooth_tools.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/batch_queue.rs`, `src-tauri/src/blur_tools.rs`, `src-tauri/src/platform.rs`, `src-tauri/src/video_tools.rs`, `src-tauri/src/workflow.rs`
- Frontend UI: `src/features/smooth/SmoothFrameTab.tsx`, `src/features/smooth/fpsMath.ts`, `src/features/smooth/types.ts`, `src/features/hub/BatchQueueDrawer.tsx`, `src/features/hub/handoff.ts`, `src/app/page.tsx`

## Connected Modules

- [[x1t-smooth]]
- [[x1t-blur]]
- [[x1t-fps]]
- [[batch-queue]]
- [[SmoothFrameTab]]
