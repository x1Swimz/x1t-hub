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

- [[2026-12-19-zilem-quality-x264-preset]] — Moved `X1T Zilem (Quality x264 CRF 18)` into the dropdown `Recommended` group (keeping 3 grid cards), excluded `zilem` from `requiresH264`, fixed `isKnownStrategy` for `"zilem"`, and defaulted all Smart Pre-flight toggles to `false`.
