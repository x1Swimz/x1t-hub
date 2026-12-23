---
tags: [type/module, layer/backend]
---

# x1t-fps

MP4/MOV metadata and dual-audio container patcher crate (`crates/x1t-fps`) supporting `x1t-fps`, `x1t-haze`, and `x1t-bxd`.

## Responsibilities

- Rewrites container frame-rate metadata and timebases without full video re-encoding where applicable.
- Shares `FpsSettings` (`x1t-core`) and patching routines with downstream video pipelines.

## Dependencies & Connections

- Invoked by [[x1t-smooth]] when post-interpolation FPS patching is enabled.
- Scheduled by [[batch-queue]] for standalone or chained patch jobs.
- Linked from [[SmoothFrameTab]] via cross-tab handoff (`sendToFpsPatcher`).

## Changelog

- [[2026-12-23-x1t-haze-2pass-16617k]] — Upgraded `x1t-haze` in-place to 2-stage 2-pass `libx264` ABR `16617k` (no VBV), added `PassLogGuard` + `RemoveOnDrop` cleanup, inter-pass cancel check, `0–45%`/`45–95%`/`95–100%` progress, and `ffprobe` `color_range` fallback while keeping `build_haze` clean and other presets untouched.
- [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]] — Fixed overflow-safe `gcd_u128` / `round_half_up` and checked `i128` bounds in `mp4.rs`; added `crates/x1t-fps/tests/property_invariants.rs` (`5` tests) and `prop_zilem_stco_to_co64_upgrade_threshold` in `zilem.rs`.
- [[2026-12-19-zilem-haze-direct-primary]] — Switched both `zilem` (`label: "X1T Zilem"`) and `x1t-haze` (`label: "X1T Haze"`) back to `direct: true` container-only patching (`build_zilem` V1 / `build_haze`), removed Stage 1 FFmpeg encode from `patch()`, and restored `zilem` + `x1t-haze` in `patch_with_staging` / `remux_mp4`.
- [[2026-12-19-x1t-haze-nvenc-and-fps-progress]] — Added GPU `h264_nvenc` (`p4`, `vbr`, `cq 14`, `50M/78M`) builder and runtime fallback to CPU `libx264` for `x1t-haze`, plus unit test `haze_nvenc_args_include_gpu_encoder_and_color_tags`.
- [[2026-12-19-x1t-haze-2stage-x264-crf9]] — Upgraded `x1t-haze` to 2-stage `libx264 -preset faster -crf 9` (`VBV 50M/78M`, `bt709` `tv` via `setparams`, `pc -> tv` conversion, SEI stripped, AAC `164k` no `loudnorm`) and removed `TAIL_FRAME` corruption from `build_haze`/`verify_haze_output`.
- [[2026-12-19-zilem-quality-x264-preset]] — Upgraded `zilem` to 2-stage FFmpeg software `libx264` unconstrained CRF 18 + Rec.709 + 1-pass `loudnorm` + Zilem V1 container patch; kept `zilem-mobile`/`zilem-v3` lossless.
- [[2026-12-17-x1t-smooth-frame-m1-m4]] — Integrated `x1t-fps` metadata patching into the `x1t-smooth` pipeline and `SmoothFrameTab` handoffs.
