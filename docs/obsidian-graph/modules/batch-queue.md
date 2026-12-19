---
tags: [type/module, layer/backend]
---

# batch-queue

Unified background job queue (`src-tauri/src/batch_queue.rs`) and UI drawer (`src/features/hub/BatchQueueDrawer.tsx`) with cross-tab handoffs (`src/features/hub/handoff.ts`).

## Responsibilities

- Queues, dispatches, tracks, and cancels sequential or chained media jobs across X1T Hub tools.
- Routes files between tabs (`downloader`, `checker`, `fps`, `overlay`, `blur`, `smooth`) through typed `HandoffEnvelope` queues.

## Dependencies & Connections

- Orchestrates jobs for [[x1t-smooth]], [[x1t-blur]], and [[x1t-fps]].
- Connects directly with [[SmoothFrameTab]] via `BatchQueueDrawer` and `useHandoff("smooth")`.

## Changelog

- [[2026-12-17-v1-8-0-release]] — Guarded `workflow.rs` Watch Folder (`is_watch_video`) against `_smooth` output loops for `v1.8.0`.
- [[2026-12-17-x1t-smooth-frame-m1-m4]] — Added `smooth` job support to `batch_queue.rs`, `BatchQueueDrawer.tsx`, and `handoff.ts`.
