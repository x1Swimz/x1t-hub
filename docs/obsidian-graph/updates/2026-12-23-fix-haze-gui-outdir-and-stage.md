---
tags: [type/update, status/done]
date: 2026-12-23
scope: fix-x1t-haze-gui-bugs
---

# Fix `ใช้ต้นทาง` Output Folder Resolution & `x264 Pass 1/2`/`2/2` Stage Labels

Back to [[update]]

## Root Causes & Fixes

- **Bug #1 (`ใช้ต้นทาง` falling back to `settings.output_dir`):**
  - `src/features/fps/FpsTab.tsx`: Changed `patchList` to send `outputDir` verbatim instead of `outputDir || null`, preserving the distinction between explicit source directory (`""`) and omitted (`null`/`None`). Confirmed `onPickOutDir` and `onResetOutDir` both persist to `settings.json` only when `watchEnabled` is `true`, so no silent settings overwrite was added.
  - `src-tauri/src/fps_tools.rs`: Updated `build_patch_request` to match `spec.output_dir.map(str::trim)`: `Some("")` resolves to the source file's parent directory (`req.out_dir`), `Some(custom)` uses the explicit custom directory, and `None` falls back to `settings.output_dir` when non-empty (else source parent). Kept `PatchRequest.out_dir: PathBuf`, Watch Folder, Batch Queue, and IPC schemas unchanged.
- **Bug #2 (`x264 Pass 1/2` / `2/2` overwritten by `CPU x264`):**
  - `src-tauri/src/fps_tools.rs`: Extracted pure helper `update_stage_from_log(current_stage: &mut String, message: &str)` and guarded the `"libx264"` branch with `!current_stage.starts_with("x264 Pass")` so FFmpeg stderr lines containing `libx264` keep `"x264 Pass 1/2"` and `"x264 Pass 2/2"` intact while still transitioning to `"Patching MP4"` on Stage 2 (`"Executing "`) and setting `"CPU x264"` on 1-pass strategies.
- **Unit Tests (`src-tauri/src/fps_tools.rs`):**
  - Added `build_patch_request_distinguishes_explicit_source_dir_from_default` (`Some("")`, `Some("   ")`, `None`, `Some(r"D:\custom_out")`).
  - Added `update_stage_from_log_preserves_2pass_labels` (Pass 1 -> stderr `libx264` -> Pass 2 -> stderr `libx264` -> `Executing X1T Haze...` -> single-pass `libx264`).

## Verification

- `cargo test --manifest-path src-tauri/Cargo.toml fps_tools`: `10 passed; 0 failed`.
- `.\scripts\qc.ps1`: 8/8 gates passed (`cargo fmt` workspace `0.6s` / `src-tauri` `0.3s`, `tsc --noEmit` `2.7s`, `next build` `15.9s`, `cargo clippy` workspace `0.4s` / `src-tauri` `3.4s`, `cargo test` workspace `2.0s` + `src-tauri` `68 passed; 0 failed` `5.7s`).
- Skipped `.\scripts\qc.ps1 -Build` and did not re-run a `/computer-use` GUI click-through after the fix.

## Files Modified

- `src/features/fps/FpsTab.tsx`
- `src-tauri/src/fps_tools.rs`

## Connected Modules

- [[FpsTab]]
- [[x1t-fps]]
