---
tags: [type/module, layer/backend]
---

# clip-fix

Creator Clip Fix FFmpeg builder and execution module (`src-tauri/src/clip_fix.rs`) wired to Tauri IPC commands and the unified Render Queue.

## Responsibilities

- Parses `ffprobe` color metadata (`smpte2084`, `arib-std-b67`, `bt2020`) safely with zero `unwrap()`/`expect()` outside tests.
- Builds HDR-to-SDR tone-mapping filters (`libplacebo` primary with `zscale/tonemap` CPU fallback and `setparams` forcing for untagged PQ/HLG clips).
- Clamps and rounds normalized `[0..1]` crop boxes to even pixel coordinates inside source bounds (`normalize_even_crop_rect`), building single-pass 9:16 `filter_complex` graphs (`SplitFacecam`, `FullscreenCrop`, `BlurredFill`) with optional pre-`split` HDR-to-SDR chaining and trailing `setparams` BT.709 tags.
- Builds and runs GIF 2-pass (`palettegen`/`paletteuse`), optional external `gifski`, Animated WebP (`libwebp`), and capability-gated Animated AVIF (`libsvtav1` / `libaom-av1`) exports.
- Enforces `CREATE_NO_WINDOW`, `ChildJob` termination, `TempTracker` registration (including `.part.<ext>` atomic rename), and `150ms` throttled `x1t:clip-fix-progress` events.

## Dependencies & Connections

- Uses [[x1t-hw]] for capability gating and encoder selection, [[x1t-core]] (`ChildJob`), and [[batch-queue]] (`TempTracker`, `JobKind::{HdrToSdr, VerticalLayout, LoopExport}`).
- Reuses `compress_tools::copy_file_to_clipboard` and `fps_tools::resolve_ffmpeg_dir` without modifying them.
- Powers [[ClipFixWorkspace]].

## Changelog

- [[2026-12-25-v2-1-clip-fix]] — Implemented `src-tauri/src/clip_fix.rs`, wired 12 Tauri commands using Parameter Structs, fixed trailing `setparams` BT.709 tags on single-pass 9:16 + HDR graphs, and added 7 unit tests.
