---
tags: [type/module, layer/frontend]
---

# ClipFixWorkspace

Crimson Dark Clip Fix frontend workspace (`src/features/clip-fix/`) integrated into [[X1tShell]] under Video tools (`Alt+9`).

## Responsibilities

- Shared clip drop zone, file browse picker, and probed color/HDR metadata strip (`ClipFixWorkspace.tsx`).
- `HDR to SDR` sub-tab (`HdrToSdrPanel.tsx`): Auto / Force PQ / Force HLG / Off, tone-mapping algorithm picker, CPU fallback toggle, and Before/After split preview slider.
- `9:16 Vertical Layout` sub-tab (`VerticalLayoutPanel.tsx`): draggable and resizable normalized Facecam/Gameplay boxes over 16:9 preview, live HTML5 `<canvas>` 9:16 composition, single-pass HDR-to-SDR toggle, and declarative `safeZones.json` guides (`TikTok`, `YouTube Shorts`, `Instagram Reels`, `X`).
- `GIF / WebP / AVIF Studio` sub-tab (`LoopStudioPanel.tsx`): Discord presets, capability-gated `gifski`/AVIF options, trim/FPS/width/quality/loop sliders, Discord 10 MB size badge, Open Folder, and Copy File to Clipboard.

## Dependencies & Connections

- Calls [[clip-fix]] and [[x1t-hw]] Tauri IPC commands (`src/features/clip-fix/types.ts`).
- Subscribes to [[batch-queue]] updates and `handoff` navigation (`"clipfix"`), mounted inside [[X1tShell]].

## Changelog

- [[2026-12-25-v2-1-clip-fix]] — Built `ClipFixWorkspace`, `HdrToSdrPanel`, `VerticalLayoutPanel`, `LoopStudioPanel`, `safeZones.json`, and `types.ts`, plus the Hardware & FFmpeg Diagnostics card in `SettingsView.tsx`.
