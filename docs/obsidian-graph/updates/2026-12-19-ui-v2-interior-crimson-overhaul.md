---
tags: [type/update, status/done]
date: 2026-12-19
scope: ui-v2-interior-crimson-overhaul
---

# 2026-12-19 — UI v2 Interior Crimson Dark Overhaul (All 6 Modules, v2.0.0)

Back to [[update]].

## Summary

Aligned the interior UI of all 6 X1T Hub modules with the `/ui-lab` Crimson Dark design language (`#0B0B0D` → `#121216` → `#1A1A20`, `#C8283F` / `#E5384F`) without modifying any Rust code or Tauri IPC contracts, then rebuilt `v2.0.0`.

## Key Changes

- **Global Crimson Dark & Downloader (`src/components/shell/x1t-shell.css`):** Overrode Prism Indigo accent variables inside `.x1t-shell` (`--accent`, `--accent-hover`, `--accent-dim`, `--accent-dim-border`, `--glow`) plus light-theme crimson variants, harmonized embedded `.hub-dl` (`DownloaderApp`) surfaces/inputs/progress bars/primary buttons, and added `.x1t-checkerboard` preview grid utility.
- **TikTok Checker (`src/features/checker/CheckerTab.tsx`):** Added studio header framing, 3-card KPI strip (`Account Health /100`, `Shadowban Check`, `Best Stream Tier`), and interactive Crimson bar chart for `Best Times` (clicking a bar highlights `#E5384F` and shows slot details while preserving the full list and Copy action).
- **FPS Patcher (`src/features/fps/FpsTab.tsx`):** Upgraded `PRIMARY_STRATEGIES` into spacious preset cards with a `Selected` Crimson pill, framed drop zone icon container, added 3-tile status summary (`Preset`, `Timing`, `Container mode`), and enabled `x1t-cta` hover glow on Run.
- **X1T Overlay (`src/features/overlay/OverlayTab.tsx`):** Added studio header framing, `NVML Monitor` badge, active/stopped pill, and replaced the old gradient OSD preview with `.x1t-checkerboard` + crosshair cue.
- **X1T-Blur (`src/features/blur/BlurTab.tsx`) & Smooth Frame (`src/features/smooth/SmoothFrameTab.tsx`):** Standardized studio header framing (`border-b`, `p-[var(--x1t-pad)]`), Crimson icon accents, and `x1t-cta` primary render buttons.

## Verification & Release Rebuild

- `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`cargo fmt`, `tsc --noEmit`, `next build`, `cargo clippy`, `cargo test` workspace + `src-tauri` `62 passed; 0 failed`).
- Rebuilt `src-tauri/target/release/x1t-hub.exe` (`9.83 MiB`) and `src-tauri/target/release/bundle/nsis/X1T Hub_2.0.0_x64-setup.exe` (`58.96 MiB`).
- `tauri build` exited `1` at the final updater `.sig` signing step because `TAURI_SIGNING_PRIVATE_KEY` is unset.

## Modules

- [[X1tShell]]
- [[FpsTab]]
- [[SmoothFrameTab]]
- [[batch-queue]]
