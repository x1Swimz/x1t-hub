---
tags: [type/module, layer/frontend]
---

# X1tShell

Production desktop shell (`src/components/shell/`) serving as the root workspace in `src/app/page.tsx`.

## Responsibilities

- Provides frameless Tauri titlebar (`data-tauri-drag-region`, Minimize/Maximize/Close), `Ctrl+K` Command Palette, `Ctrl+,` UI Settings drawer, `Ctrl+J` Queue drawer toggle, and `Alt+1..6` module shortcuts.
- Manages 3 switchable layouts (`dock` default, `studio`, `bento`) while keeping all 6 real modules mounted via `visited` + `hidden` so active downloads/renders never reset.
- Persists layout, motion preset (`off`/`standard`/`fluid`/`expressive`), startup animation, speed (`0.5x–1.5x`), font scale (`90%–140%`), density, and panel sizes under `x1t_ui_prefs_v1` without touching legacy `localStorage` keys.
- Supplies pointer-event `DragSplitter` resizing and shell-level Tauri file drop fallback on tabs without their own drop listener.

## Dependencies & Connections

- Embeds [[batch-queue]] via `BatchQueueDrawer` (`mode="dock" | "drawer"`), [[FpsTab]], [[SmoothFrameTab]], [[ClipFixWorkspace]], and [[x1t-ud]] (`BridgeGate` / `DownloaderApp`) alongside TikTok Checker, X1T-Blur, and X1T Overlay.

## Changelog

- [[2026-12-25-v2-1-clip-fix]] — Registered [[ClipFixWorkspace]] (`Alt+9`) under the `Video` module group in `shellPrefs.ts`, `X1tShell.tsx`, and `ownDropTab`.
- [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]] — Added `.x1t-stage` CSS container queries (`@container x1t-stage`, `.x1t-cq-*` rules in `x1t-shell.css`), slimmed default sidebar/dock widths in `shellPrefs.ts` (`216` / `312` / `308`), and migrated `BlurTab`, `FpsTab`, `OverlayTab`, `OverlayProfilesBar`, `SmoothFrameTab`, `CheckerTab`, and `FpsComparisonCard` to fix crushed `1180x820` layouts.
- [[2026-12-19-ui-v2-interior-crimson-overhaul]] — Overrode Prism Indigo tokens with Crimson Dark across `.x1t-shell`, harmonized embedded `.hub-dl` (`DownloaderApp`), and added `.x1t-checkerboard`.
- [[2026-12-19-ui-v2-shell-migration-v2-0-0]] — Initial production migration from `/ui-lab` sandbox and `v2.0.0` release.
