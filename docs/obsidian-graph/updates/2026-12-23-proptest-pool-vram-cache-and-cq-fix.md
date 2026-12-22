---
tags: [type/update, status/done]
date: 2026-12-23
scope: proptest-p1-pool-p2-vram-cache-cq-fix
---

# 2026-12-23 — Proptest Invariants, P1 Blur Pool, P2 VRAM Cache & Container Queries

Back to [[update]].

## Summary

Four verified improvements completed and bundled into `X1T Hub 2.0.0`:

### 1. Property-Based Testing (`proptest`) + 7 Bug Fixes + Formal Proofs
- Added `proptest = "1"` across `Cargo.toml`, `crates/{x1t-fps,x1t-blur,x1t-smooth,x1t-ud}/Cargo.toml`, and `src-tauri/Cargo.toml`, plus formal proofs and counterexample traceability in `docs/invariants-and-proofs.md` (`8` proofs, `8` counterexample/boundary entries).
- Fixed 7 counterexamples / edge cases:
  - `crates/x1t-fps/src/mp4.rs`: overflow-free `gcd_u128` via `unsigned_abs()`, checked `i128` bounds, and quotient/remainder `round_half_up`.
  - `crates/x1t-blur/src/accumulator.rs`: early return when `total_src_frames == Some(0)` in `compute_shutter_samples`; finite `safe_gamma` clamping across `accumulate_rgb24`, `accumulate_rgb_f32`, and `finish_to_rgb24`.
  - `crates/x1t-blur/src/weights.rs`: reject `!w.is_finite()` both in `normalize_weights` and immediately after parsing custom weights (before resampling).
  - `crates/x1t-smooth/src/settings.rs`: allow `1.0x` passthrough when `source_fps > MAX_FPS_CAP` (`1000.0`).
  - `src-tauri/src/batch_queue.rs`: `TempTracker::cleanup_job` re-inserts `report.skipped` into `self.entries` before `self.save()`.
  - `src-tauri/src/subtitles.rs`: `build_burn_subtitles_filter` strips `'`, `:`, `,`, `;`, `[`, `]`, `\` from `font_name` and omits empty `force_style`.
  - `src-tauri/src/workflow.rs`: exposed `pub(crate) fn is_watch_video` for property testing; registered `#[cfg(test)] mod property_tests;` in `src-tauri/src/lib.rs`.
- Added property test suites: `crates/x1t-fps/tests/property_invariants.rs` (`5`), `crates/x1t-fps/src/zilem.rs` (`+1`), `crates/x1t-blur/tests/property_invariants.rs` (`9`), `crates/x1t-smooth/tests/property_invariants.rs` (`5`), `crates/x1t-ud/tests/property_invariants.rs` (`2`), `crates/x1t-ud/src/extractor.rs` (`+2`), and `src-tauri/src/property_tests.rs` (`6`).

### 2. P1 Memory/RAM Churn Pooling (`crates/x1t-blur/`)
- Replaced per-frame `vec![0u8; frame_bytes]` allocations in `WindowState::ensure_loaded` with a bounded free-buffer pool (`MAX_WINDOW_FREE_BYTES = 64 MiB`, `MAX_WINDOW_FREE_POOL = 8`, `checked_div`).
- Replaced `interp_scratch.clone()` in `crates/x1t-blur/src/pipeline.rs` with `InterpCache` FIFO ownership-recycling (`MAX_INTERP_CACHE_BYTES = 256 MiB`, `MAX_INTERP_CACHE_ENTRIES = 32`, `checked_div`; zero `unsafe` in `pipeline.rs`).
- Added unit tests `pipeline_pooled_matches_reference_unpooled_bit_exact` and `window_state_and_interp_cache_stay_strictly_bounded`.
- Benchmark (`crates/x1t-blur/examples/pipeline_pool_bench.rs`, `--release`, synthetic 1080p RGB, bit-exact hashes matched, `end_live_bytes = 0`):
  - `1080p_8x_36f`: `3026.0 -> 1799.5 ms` (`-40.5%`), `alloc_mib` `6087.02 -> 290.85` (`-95.2%`).
  - `1080p_16x_36f`: `6421.9 -> 3330.8 ms` (`-48.1%`), `alloc_mib` `12731.43 -> 290.72` (`-97.7%`), `peak_live_mib` `978.89 -> 290.70` (`-70.3%`).
  - `1080p_16x_36f_overlap`: `6730.7 -> 4120.4 ms` (`-38.8%`), `alloc_mib` `12731.44 -> 290.73` (`-97.7%`), `peak_live_mib` `1073.81 -> 290.70` (`-72.9%`).

### 3. P2 Single-Slot VRAM Session Cache + Late-Enqueue Fix
- Added `SingleSlotCache<K, V>` (`max = 1`, zero `unsafe`) and `RifeSessionKey` (`ort_dll`, `model_path`, `backend`, `gpu_index`, `fp16`, `ensemble`, `trt_cache_dir`) in `src-tauri/src/blur_tools.rs`:
  - `take_or_drop_mismatched` drops mismatched sessions outside the `Mutex` before returning `None` (Drop-Before-Create).
  - Generation-fenced `put_if_unchanged` prevents stale in-flight sessions from re-entering after `evict()`.
  - `evict_rife_session_cache()` fires on queue empty, non-Blur FIFO head, cancel, error, and single-clip renders (`render_video` passes `|| false`).
- **Live GPU smoke test catch & fix (`RTX 4060 8188 MiB`, `EP=TensorRT`, `1280x720@60fps`):**
  - Run 1 caught a stale `keep_cached` boolean captured at job start in `src-tauri/src/batch_queue.rs`, causing `clip1.mp4` to evict (`2705 -> 1836 MiB`) and `clip2.mp4` to re-init (`ORT RIFE initialized` fired `2` times) when `clip2.mp4` was enqueued mid-flight.
  - Added `BatchQueueCore::next_pending_is_blur()` (FIFO head check, preventing VRAM overlap with `SmoothFrame`) and changed `render_video_with_cache` / `render_native_pipeline` in `src-tauri/src/blur_tools.rs` to accept `should_keep_cached: impl FnOnce() -> bool` evaluated at job completion.
  - Run 2 confirmed **`ORT RIFE initialized` = `1`**, transition VRAM held steady (`2266 -> 2115 -> 2267 MiB`), and cancelling `clip2.mp4` mid-run dropped VRAM **`2300 -> 1880 MiB`** in `~1s` (settled `1860 MiB`) while removing partial `clip2_x1tblur.mp4`.
- Added 4 `SingleSlotCache` unit tests in `blur_tools.rs` and `next_pending_is_blur_tracks_late_enqueue_and_fifo_head` in `batch_queue.rs`.

### 4. Responsive Container Queries (`@container x1t-stage`)
- Replaced viewport-breakpoint grids that crushed tab content at the un-maximized `1180x820` window width with native CSS container queries (`.x1t-stage` and `.x1t-cq-*` rules in `src/components/shell/x1t-shell.css`).
- Slimmed default sidebars in `src/components/shell/shellPrefs.ts` (`leftRailWidth: 236 -> 216`, `dockRightWidth: 392 -> 312`, `studioRightWidth: 320 -> 308`).
- Applied `.x1t-stage` wrappers in `src/components/shell/X1tShell.tsx` and migrated `src/features/blur/BlurTab.tsx`, `src/features/fps/FpsTab.tsx`, `src/features/overlay/OverlayTab.tsx`, `src/features/overlay/OverlayProfilesBar.tsx`, `src/features/smooth/SmoothFrameTab.tsx`, `src/features/checker/CheckerTab.tsx`, and `src/features/checker/FpsComparisonCard.tsx`.
- Visually verified `FPS Patcher`, `Motion Blur`, `Smooth AI`, and `Overlay` at `1180x820` (bottom Backdrop/color controls inside `Overlay` were not scrolled into view during the quick check).

## Verification & Build

- `.\scripts\qc.ps1 -Build` passed **8/8 QC gates** (`2026-12-23`):
  - `cargo fmt --check (workspace)` PASS (`1.3s`)
  - `cargo fmt --check (src-tauri)` PASS (`0.4s`)
  - `tsc --noEmit` PASS (`4.6s`)
  - `next build` PASS (`13.7s`)
  - `cargo clippy (workspace)` PASS (`7.8s`, `0` warnings)
  - `cargo clippy (src-tauri)` PASS (`19.7s`, same pre-existing `5` lib / `8` lib test warnings)
  - `cargo test (workspace)` PASS (`7s`, `132 passed, 0 failed, 1 ignored`)
  - `cargo test (src-tauri)` PASS (`11.2s`, `66 passed, 0 failed, 0 ignored`)
- Rebuilt release artifacts (`2026-12-23 05:28:15`):
  - `src-tauri/target/release/x1t-hub.exe` (`10,084,864` B, `9.62 MiB`)
  - `src-tauri/target/release/bundle/nsis/X1T Hub_2.0.0_x64-setup.exe` (`61,740,193` B, `58.88 MiB`)
- `tauri build` exited `1` at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset — same expected behavior as prior builds).

## Affected Modules

- [[x1t-blur]]
- [[x1t-fps]]
- [[x1t-smooth]]
- [[x1t-ud]]
- [[batch-queue]]
- [[X1tShell]]
- [[FpsTab]]
- [[SmoothFrameTab]]
