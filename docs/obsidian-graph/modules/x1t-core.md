---
tags: [type/module, layer/backend]
---

# x1t-core

Shared core types, `FpsSettings` persistence, history records, and error definitions (`crates/x1t-core`).

## Responsibilities

- Defines `PatchRequest`, `VideoInfo`, valid strategies/profiles, and `FpsSettings` defaults/migrations.
- Provides shared process helpers (Windows Job Objects) and history storage across workspace crates.

## Dependencies & Connections

- Used by [[x1t-fps]], [[x1t-cli]], [[x1t-blur]], [[x1t-smooth]], [[x1t-hw]], and [[clip-fix]].
- Supplies `FpsSettings` defaults mirrored in [[FpsTab]].

## Changelog

- [[2026-12-25-v2-1-clip-fix]] — Reused `win_job::ChildJob` across [[x1t-hw]] and [[clip-fix]] for zero-orphan Windows child termination.
- [[2026-12-23-x1t-haze-3-modes]] — Added `HazeMode` (`Direct`, `Nvenc`, `Cpu2Pass` `#[default]`) with `parse()` / `as_str()` and `#[serde(default)] pub haze_mode: HazeMode` on `PatchRequest`.
- [[2026-12-19-x1t-haze-2stage-x264-crf9]] — Added `#[serde(default)] pub color_range: Option<String>` to `VideoInfo` for automatic `pc -> tv` color range handling.
- [[2026-12-19-zilem-quality-x264-preset]] — Set `auto_normalize_audio: false` in `FpsSettings::default()` so all Smart Pre-flight & Remediation defaults start off.
