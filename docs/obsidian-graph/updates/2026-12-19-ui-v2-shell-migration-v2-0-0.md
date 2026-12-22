---
tags: [type/update, status/done]
date: 2026-12-19
scope: ui-v2-shell-migration-v2-0-0
---

# 2026-12-19 — UI v2 Production Shell Migration & Release v2.0.0

Back to [[update]].

## Summary

Migrated the production desktop shell from the `/ui-lab` sandbox to `/` on branch `feat/ui-v2-migration` without modifying any Rust backend code in `src-tauri/`, then bumped the workspace and installer version from `1.8.5` to `2.0.0`.

## Key Decisions & Behavioral Changes

- **Hybrid Default Layout (C + Left Rail):** Default layout (`dock`) combines a collapsible/resizable grouped Left Rail (`Acquire` / `Video` / `System`) with a permanent resizable right `BatchQueueDrawer` (`mode="dock"`). Users can switch live between `C · Dock + Rail`, `A · 5-Zone Studio`, and `B · Bento Hub` inside **UI Settings (`Ctrl+,`)** or **`Ctrl+K` Command Palette**.
- **Persistent 6-Module Stage:** All 6 real modules (`BridgeGate` Downloader, `CheckerTab`, `FpsTab`, `BlurTab`, `SmoothFrameTab`, `OverlayTab`) stay mounted inside a single persistent stage toggled via `hidden`, preserving active downloads, renders, and Tauri event listeners across module and layout switches.
- **UI Settings, Motion & Resizable Panels (`x1t_ui_prefs_v1`):**
  - Motion presets (`off`, `standard`, `fluid`, `expressive`), startup staggered reveal (`--x1t-intro-shift` / `--x1t-intro-scale` keyframe animation with non-unmounting replay toggle), and speed multiplier (`0.5x–1.5x`).
  - Global Font Size Scale (`90%–140%`, default `110%`) synced with `--font-scale` and UI Density (`compact`, `comfortable`, `spacious`).
  - Interactive pointer-event `DragSplitter` bars and synced settings sliders for Left Rail (`180–340px`), Right Render Queue Dock (`300–560px`), Studio Inspector (`300–520px`), and Bottom Drawer (`200–520px`).
- **Narrow-Width Wrapping Fix:** Updated `BatchQueueDrawer` header, action toolbar (`Add Blur`, `Add Smooth`, `FFmpeg Tools`, `Clear Done`), and FFmpeg tool tabs (`LUFS`, `Trim`, `9:16`, `Chain`, `Sub`) with `flex-wrap`, `whitespace-nowrap`, and `min-h-[30px]` so controls never break mid-label or clip at `300px` width or `140%` font scale.
- **Sandbox Cleanup:** Deleted `src/app/ui-lab/` and `src/components/ui-lab/` (zero mock data or sandbox references remain).

## Touched Files

- Added: `src/components/shell/x1t-shell.css`, `src/components/shell/shellPrefs.ts`, `src/components/shell/DragSplitter.tsx`, `src/components/shell/ShellCommandPalette.tsx`, `src/components/shell/ShellSettingsDrawer.tsx`, `src/components/shell/X1tShell.tsx`
- Modified: `src/app/page.tsx`, `src/features/hub/BatchQueueDrawer.tsx`, `package.json`, `Cargo.toml`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`
- Removed: `src/app/ui-lab/`, `src/components/ui-lab/`

## Verification

- `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`cargo fmt` workspace/`src-tauri`, `tsc --noEmit`, `next build`, `cargo clippy` workspace/`src-tauri`, `cargo test` workspace + `src-tauri` `62 passed; 0 failed`).
- Built `src-tauri/target/release/x1t-hub.exe` (`9.83 MiB`) and `src-tauri/target/release/bundle/nsis/X1T Hub_2.0.0_x64-setup.exe` (`58.96 MiB`).
- `tauri build` exited `1` at the final updater `.sig` signing step because `TAURI_SIGNING_PRIVATE_KEY` is unset.

## Modules

- [[X1tShell]]
- [[batch-queue]]
- [[FpsTab]]
- [[SmoothFrameTab]]
