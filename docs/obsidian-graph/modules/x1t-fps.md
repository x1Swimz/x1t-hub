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

- [[2026-12-19-zilem-quality-x264-preset]] — Upgraded `zilem` to 2-stage FFmpeg software `libx264` unconstrained CRF 18 + Rec.709 + 1-pass `loudnorm` + Zilem V1 container patch; kept `zilem-mobile`/`zilem-v3` lossless.
- [[2026-12-17-x1t-smooth-frame-m1-m4]] — Integrated `x1t-fps` metadata patching into the `x1t-smooth` pipeline and `SmoothFrameTab` handoffs.
