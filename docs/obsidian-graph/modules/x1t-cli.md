---
tags: [type/module, layer/backend]
---

# x1t-cli

Command-line interface (`crates/x1t-cli`) wrapping `x1t-fps`, `x1t-core`, and batch patching flows.

## Responsibilities

- Parses CLI flags for FPS patching, strategy selection, preflight remediation, and settings management.
- Dispatches jobs into [[x1t-fps]] using shared types from [[x1t-core]].

## Dependencies & Connections

- Depends on [[x1t-core]] and [[x1t-fps]].

## Changelog

- [[2026-12-23-x1t-haze-3-modes]] — Added `--haze-mode <direct|nvenc|cpu-2pass>` (default `cpu-2pass`) on `fps patch` parsed via `HazeMode::parse`.
- [[2026-12-23-x1t-haze-2pass-16617k]] — Removed `x1t-haze` from `is_staging_strategy` now that it executes 2-pass `libx264` ABR `16617k` encoding directly.
- [[2026-12-19-zilem-haze-direct-primary]] — Added `"zilem"` and `"x1t-haze"` to `is_staging_strategy` to match their `direct: true` container-only mode.
- [[2026-12-19-x1t-haze-2stage-x264-crf9]] — Removed `x1t-haze` from `is_staging_strategy` now that `x1t-haze` runs a 2-stage FFmpeg encode.
- [[2026-12-19-zilem-quality-x264-preset]] — Updated `is_staging_strategy` to match `zilem-mobile`/`zilem-v3` (excluding re-encoding `zilem` strategy from staging).
