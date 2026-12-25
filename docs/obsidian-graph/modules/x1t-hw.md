---
tags: [type/module, layer/backend]
---

# x1t-hw

Lightweight hardware and FFmpeg capability probe crate (`crates/x1t-hw`) with privacy-safe Markdown diagnostics formatting.

## Responsibilities

- Probes OS version, CPU brand string, logical core count, and physical RAM via Windows registry and `GlobalMemoryStatusEx` (zero new external crates).
- Probes GPU adapters via display-class registry keys supplemented by `nvidia-smi` (`CREATE_NO_WINDOW`, 2s timeout).
- Parses and caches FFmpeg encoders, filters (`libplacebo`, `zscale`, `tonemap`, `palettegen`, `paletteuse`), and muxers (`avif`, `webp`, `gif`) in `OnceLock<RwLock<HashMap<...>>>` keyed by `(ffmpeg_path, custom_gifski_path)`.
- Validates optional user-provided or `PATH` `gifski.exe` via `--version` (2s timeout) without bundling any AGPL binary.
- Formats privacy-safe GitHub-ready Markdown reports (`render_diagnostics_markdown`) omitting usernames and personal file paths.

## Dependencies & Connections

- Depends on [[x1t-core]] (`win_job::ChildJob`), `serde`, `serde_json`, and `windows-sys 0.59.0`.
- Consumed by [[clip-fix]] and surfaced in Settings (`src/features/settings/SettingsView.tsx`).

## Changelog

- [[2026-12-25-v2-1-clip-fix]] — Created `crates/x1t-hw` with GPU/FFmpeg probing, caching, `gifski` detection, Markdown diagnostics formatter, and 3 unit tests.
