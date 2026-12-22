---
tags: [type/module, layer/frontend]
---

# SmoothFrameTab

Frontend workspace tab (`src/features/smooth/SmoothFrameTab.tsx`, `fpsMath.ts`, `types.ts`) mounted in `src/app/page.tsx`.

## Responsibilities

- Provides video probing, RIFE model/runtime status & installation controls, multiplier/FPS target planning (`fpsMath.ts`), and render progress tracking (`x1t:smooth-progress`).
- Dispatches outputs to sibling tools (`sendToBlur`, `sendToFpsPatcher`) and receives incoming files via `useHandoff("smooth")`.

## Dependencies & Connections

- Calls [[x1t-smooth]] Tauri commands for probing, settings persistence, and frame interpolation renders.
- Enqueues jobs and exchanges files via [[batch-queue]].
- Hands off rendered videos to [[x1t-fps]] (and Blur) directly from the tab.

## Changelog

- [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]] — Switched viewport-breakpoint grids to `.x1t-cq-*` container queries inside `.x1t-stage` for clean single-column stacking at un-maximized `1180x820`.
- [[2026-12-19-ui-v2-interior-crimson-overhaul]] — Standardized studio header framing (`border-b`, `p-[var(--x1t-pad)]`), Crimson icon accent, and `x1t-cta` primary render button.
- [[2026-12-18-phase2-ort-gpu-tensorrt-fp16]] — Added `gpu_pack_installed` / `ort_gpu_dir` status fields and **Install CUDA/TRT Pack** button calling `blur_install_gpu_pack`.
- [[2026-12-18-round1-clippy-and-smooth-tab-memo]] — Wrapped `SmoothFrameTab` in `React.memo`, passed primitive `freeVramGb` from `page.tsx`, and extracted `LowVramBanner` and `RenderStatusLine`.
- [[2026-12-17-smooth-frame-phase1-opt-and-vram-guard]] — Added non-blocking `< 2.0 GB` free VRAM warning banner reusing `batchQueue.gpu` telemetry.
- [[2026-12-17-x1t-smooth-frame-m1-m4]] — Created `SmoothFrameTab.tsx`, `fpsMath.ts`, `types.ts`, and wired the tab into `src/app/page.tsx`.
