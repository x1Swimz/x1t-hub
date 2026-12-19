---
tags: [type/update, status/done]
date: 2026-12-18
scope: round1-clippy-and-smooth-tab-memo
---

# Round 1 QC: Clippy 0 Warnings, SmoothFrameTab Memo & Git Hygiene

Back to [[update]]

## Changes

- **Clippy cleanup in `crates/x1t-blur` (`0` workspace warnings):**
  - Added `#[allow(clippy::too_many_arguments)]` on `run_native_blur_pipeline` (`crates/x1t-blur/src/pipeline.rs`), `pad_rgb24_to_nchw_lut` (`crates/x1t-blur/src/rife.rs`), and `NchwPairCache::prepare` (`crates/x1t-blur/src/rife.rs`) matching existing pipeline conventions without breaking public APIs.
  - Replaced `% 2 == 0` with `.is_multiple_of(2)` in `crates/x1t-blur/src/pipeline.rs` and `crates/x1t-blur/src/weights.rs`.
  - Replaced `BlurSettings::default()` + field reassignments with struct literals in `crates/x1t-blur/src/pipeline.rs` (test) and `crates/x1t-blur/examples/blur_bench.rs`.
- **SmoothFrameTab re-render isolation (`src/app/page.tsx`, `src/features/smooth/SmoothFrameTab.tsx`):**
  - Computed `smoothFreeVramGb` (rounded to 0.1 GB primitive) in `src/app/page.tsx` instead of passing the changing `batchQueue.gpu` object.
  - Wrapped `SmoothFrameTab` with `React.memo` and extracted `LowVramBanner` and `RenderStatusLine` into memoized sub-components.
- **Git hygiene (`.gitignore`, `codeberg` remote):**
  - Added `brandkit/` and `preset-comparison-video/` to `.gitignore` and pointed `codeberg` remote directly to `https://codeberg.org/x1Swimzft/x1t-hub.git`.

## Verification & Build Artifacts

- **QC gates (`.\scripts\qc.ps1 -Build`):** All 8 QC gates passed (`cargo fmt --check` `2s`/`0.4s`, `tsc --noEmit` `4.4s`, `next build` `21.4s`, `cargo clippy` workspace `7.3s` `0` warnings + `src-tauri` `81.2s`, `cargo test` workspace `57.4s` + `src-tauri` `20.7s` `63` passed).
- **Build outputs:**
  - `src-tauri/target/release/x1t-hub.exe` — `10,244,096` bytes (`9.77 MiB`)
  - `src-tauri/target/release/bundle/nsis/X1T Hub_1.8.0_x64-setup.exe` — `61,810,380` bytes (`58.95 MiB`)
  - `tauri build` exited `1` at final updater signing because `TAURI_SIGNING_PRIVATE_KEY` was unset in the shell.

## Files Modified

- `.gitignore`
- `crates/x1t-blur/src/pipeline.rs`
- `crates/x1t-blur/src/rife.rs`
- `crates/x1t-blur/src/weights.rs`
- `crates/x1t-blur/examples/blur_bench.rs`
- `src/app/page.tsx`
- `src/features/smooth/SmoothFrameTab.tsx`

## Connected Modules

- [[x1t-blur]]
- [[SmoothFrameTab]]
