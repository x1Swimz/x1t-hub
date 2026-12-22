---
tags: [type/module, layer/backend]
---

# x1t-smooth

Frame interpolation crate (`crates/x1t-smooth`) and Tauri command bridge (`src-tauri/src/smooth_tools.rs`) powering X1T Smooth Frame.

## Responsibilities

- Probes source video dimensions, FPS, and frame counts (`probe.rs`) and validates output presets/settings (`settings.rs`).
- Runs streaming 2-frame RGB24 optical-flow interpolation with arbitrary multipliers and scene-cut fallback (`pipeline.rs`, `engine.rs`).
- Emits `x1t:smooth-progress` Tauri events and persists `~/.x1t-hub/smooth_settings.json` via `smooth_tools.rs`.

## Dependencies & Connections

- Depends on [[x1t-blur]] for `FrameSource`/`FrameSink` pipe I/O, scene-cut detection (`scdet`), and ONNX Runtime / DirectML `runtime_manager`.
- Connects to [[x1t-fps]] for optional post-render FPS/metadata patching.
- Scheduled by [[batch-queue]] for queued multi-file processing.
- Controlled by [[SmoothFrameTab]] on the frontend.

## Changelog

- [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]] — Allowed `1.0x` passthrough when `source_fps > MAX_FPS_CAP` (`1000.0`) in `settings.rs` and added `crates/x1t-smooth/tests/property_invariants.rs` (`5` tests).
- [[2026-12-18-phase2-ort-gpu-tensorrt-fp16]] — Added `trt_cache_subdir` (`~/.x1t-hub/trt-cache/<model>_<w>x<h>`) and `"init"` TensorRT warmup pass in `engine.rs` and `smooth_tools.rs`.
- [[2026-12-17-smooth-frame-phase1-opt-and-vram-guard]] — Switched `run_smooth_pipeline` to a bounded 3-stage `sync_channel(2)` pipeline with recycled pools and `interpolate_rgb24_with_ids` NCHW cache reuse.
- [[2026-12-17-rife-6ch-input-layout-fix]] — Resolved `Got: 7 Expected: 6` runtime ONNX inference error on `RIFE v4.26 Heavy` via `x1t-blur` input layout fix.
- [[2026-12-17-v1-8-0-release]] — Added `_smooth` Watch Folder output guard in `workflow.rs` and bumped `x1t-smooth` workspace version to `1.8.0`.
- [[2026-12-17-x1t-smooth-frame-m1-m4]] — Initial M1–M4 implementation of `x1t-smooth` crate and `smooth_tools.rs` bridge.
