---
tags: [type/module, layer/frontend]
---

# FpsTab

FPS Patcher Studio frontend tab (`src/features/fps/FpsTab.tsx`) controlling strategy presets, pre-flight toggles, watch folder, and queue execution.

## Responsibilities

- Displays the 3 primary preset cards, strategy dropdown, FPS/timescale controls, Smart Pre-flight checkboxes, output profile, and patch queue.
- Persists and loads studio defaults via Tauri commands backed by [[x1t-core]] and dispatches patching through [[x1t-fps]].

## Dependencies & Connections

- Invokes backend commands backed by [[x1t-fps]] and [[x1t-core]].
- Receives cross-tab handoffs from [[SmoothFrameTab]].

## Changelog

- [[2026-12-23-x1t-haze-3-modes]] — Added dedicated 2-row `X1T Haze` mode card (`Direct (ไม่เข้ารหัสใหม่)` / `Re-encode (16.6 Mbps)` + `GPU (NVENC)` / `CPU (x264 2-pass)` with dimmed disabled state in `Direct`), live `hazeMode` IPC forwarding, dynamic preset subtitle / `Container mode` tile, and H.264-only warning scoping for `Direct`.
- [[2026-12-23-fix-haze-gui-outdir-and-stage]] — Sent `outputDir` verbatim (`""` instead of `null`) from `patchList` so `ใช้ต้นทาง` overrides `settings.output_dir` without mutating `settings.json` when Watch Folder is off.
- [[2026-12-23-x1t-haze-2pass-16617k]] — Updated `x1t-haze` card description to `2-pass x264 16.6 Mbps (16617k), 60fps, clean AAC 164k` and removed `x1t-haze` from `requiresH264`.
- [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]] — Switched viewport-breakpoint grids to `.x1t-cq-*` container queries inside `.x1t-stage` so cards render cleanly at un-maximized `1180x820`.
- [[2026-12-20-remove-fps-credits]] — Removed `CreditBadge`, `TopUpModal`, `useCredits`, `dynamic` import, `noCredits` TH/EN copy, balance pre-check, and `NO_CREDITS` error handling so manual and watch-folder patches run without limits.
- [[2026-12-19-zilem-haze-direct-primary]] — Promoted `zilem` (`X1T Zilem`) to the primary box replacing `zilem-mobile`, moved `zilem-mobile` to `EXTRA_STRATEGIES` (`X1T Zilem Mobile (Tail Patch)`), removed duplicate `zilem` dropdown option, and included `x1t-haze` + `zilem` in `requiresH264`.
- [[2026-12-19-x1t-haze-nvenc-and-fps-progress]] — Subscribed to throttled `x1t:fps-progress` events and rendered Crimson `#E5384F` live progress bar, `tabular-nums` `%`, and stage label (`GPU NVENC`, `CPU x264`, `Patching MP4`) while patching.
- [[2026-12-19-ui-v2-interior-crimson-overhaul]] — Upgraded preset cards with Crimson `Selected` pill, framed drop zone icon, 3-tile status summary (`Preset`, `Timing`, `Container mode`), and `x1t-cta` Run button.
- [[2026-12-19-x1t-haze-2stage-x264-crf9]] — Updated `x1t-haze` card description (`x264 CRF 9, 60fps, clean AAC 164k`) and removed `x1t-haze` from `requiresH264`.
- [[2026-12-19-zilem-quality-x264-preset]] — Moved `X1T Zilem (Quality x264 CRF 18)` into the dropdown `Recommended` group (keeping 3 grid cards), excluded `zilem` from `requiresH264`, fixed `isKnownStrategy` for `"zilem"`, and defaulted all Smart Pre-flight toggles to `false`.
