---
tags: [type/module, layer/backend]
---

# batch-queue

Unified background job queue (`src-tauri/src/batch_queue.rs`) and UI drawer (`src/features/hub/BatchQueueDrawer.tsx`) with cross-tab handoffs (`src/features/hub/handoff.ts`).

## Responsibilities

- Queues, dispatches, tracks, and cancels sequential or chained media jobs across X1T Hub tools.
- Routes files between tabs (`downloader`, `checker`, `fps`, `overlay`, `blur`, `smooth`) through typed `HandoffEnvelope` queues.

## Dependencies & Connections

- Orchestrates jobs for [[x1t-smooth]], [[x1t-blur]], [[x1t-fps]], and [[clip-fix]].
- Connects directly with [[SmoothFrameTab]] via `BatchQueueDrawer` and `useHandoff("smooth")`, and with [[ClipFixWorkspace]] via `x1t:clip-fix-progress` and `useHandoff("clipfix")`.

## Changelog

- [[2026-12-25-v2-1-clip-fix]] — Added `JobKind::{HdrToSdr, VerticalLayout, LoopExport}` dispatch arms (`batch_queue.rs`, `video_tools.rs`), `clipfix` handoff target (`handoff.ts`), and `x1t:clip-fix-progress` listener (`batchQueue.ts`). Confirmed `batch_queue.rs:60` clippy warning is pre-existing (`1a56051`).
- [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]] — Preserved `report.skipped` entries in `TempTracker::cleanup_job` before `save()`, added `BatchQueueCore::next_pending_is_blur()` evaluated at job completion via closure (fixing mid-flight Blur enqueue cache miss and preventing VRAM overlap with `SmoothFrame`), added `evict_rife_session_cache()` on non-running cancel/error/empty queue, and added `next_pending_is_blur_tracks_late_enqueue_and_fifo_head` plus `src-tauri/src/property_tests.rs` invariants.
- [[2026-12-19-ui-v2-shell-migration-v2-0-0]] — Added `mode="floating" | "dock" | "drawer"` for [[X1tShell]] and fixed narrow-width button/header wrapping in `BatchQueueDrawer.tsx`.
- [[2026-12-17-v1-8-0-release]] — Guarded `workflow.rs` Watch Folder (`is_watch_video`) against `_smooth` output loops for `v1.8.0`.
- [[2026-12-17-x1t-smooth-frame-m1-m4]] — Added `smooth` job support to `batch_queue.rs`, `BatchQueueDrawer.tsx`, and `handoff.ts`.
