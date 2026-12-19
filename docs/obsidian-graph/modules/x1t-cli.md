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

- [[2026-12-19-zilem-quality-x264-preset]] — Updated `is_staging_strategy` to match `zilem-mobile`/`zilem-v3` (excluding re-encoding `zilem` strategy from staging).
