---
tags: [type/update, status/done]
date: 2026-12-19
scope: zilem-haze-direct-primary
---

# Switch `zilem` & `x1t-haze` to Direct Container-Only Mode (`direct: true`) & Promote `zilem` to Primary Card

Back to [[update]]

## Architectural Decisions & Changes

- **Direct Container-Only Strategies (`crates/x1t-fps/src/strategies.rs`, `crates/x1t-fps/src/patcher.rs`):**
  - Switched `get_strategy("zilem")` to `direct: true`, `label: "X1T Zilem"` and `get_strategy("x1t-haze")` to `direct: true`, `label: "X1T Haze"`.
  - Removed Stage 1 FFmpeg encoding from `patch()` for both `x1t-haze` and `zilem`, so `build_haze` and `build_zilem(..., ZilemVariant::V1, ...)` rewrite containers directly without re-encoding (`0.0–1.0` progress).
  - Enforced `is_supported_direct_codec` and `has_audio` upfront for both `is_zilem` and `is_haze`, and included `"zilem"` + `"x1t-haze"` in `patch_with_staging` / `remux_mp4` for QuickTime `.mov` sources.
  - Dropped unused Stage 1 imports (`build_haze_nvenc_ffmpeg_args`, `list_h264_encoders`, `run_ffprobe_json`, `parse_probe`) from `patcher.rs`.
  - Retained `build_haze_nvenc_ffmpeg_args` and the `build_ffmpeg_args` arms in `strategies.rs` as uncalled `pub`/helper code.
- **CLI Staging Parity (`crates/x1t-cli/src/main.rs`):**
  - Added `"zilem"` and `"x1t-haze"` to `is_staging_strategy`.
- **UI Card Promotion (`src/features/fps/FpsTab.tsx`):**
  - Replaced `zilem-mobile` on the second primary box with `zilem` (`label: "X1T Zilem"`, no re-encode description), leaving `x1t-haze` and `x1t-bxd` as the other two primary boxes.
  - Moved `zilem-mobile` into `EXTRA_STRATEGIES` as `"X1T Zilem Mobile (Tail Patch)"`.
  - Removed the duplicate `<option value="zilem">X1T Zilem (Quality x264 CRF 18)</option>` from `<optgroup label="Recommended">` and added `x1t-haze` + `zilem` to `requiresH264`.
- **Tests & Docs (`crates/x1t-fps/tests/fps_engine_tests.rs`, `.agent/skills/x1t-hub-qc/references/mp4-patcher.md`):**
  - Verified both `x1t-haze` and `zilem` run end-to-end via `patch(&req, None, ...)` without FFmpeg, and flipped `direct` assertions to `true`.
  - Updated `mp4-patcher.md` to reflect direct container-only patching.

## Verification & Release Rebuild

- **QC Gate (`.\scripts\qc.ps1 -Build`):**
  - 8/8 automated QC gates passed (`cargo fmt --check` workspace `0.6s` / `src-tauri` `0.3s`, `tsc --noEmit` `2.2s`, `next build` `14.5s`, `cargo clippy` workspace `0.5s` / `src-tauri` `3.5s`, `cargo test` workspace `106 passed; 0 failed; 1 ignored` `1.7s` + `src-tauri` `62 passed; 0 failed` `7.9s`).
  - Manual dev verification (`npm run tauri dev`) approved by user.
- **Release Artifacts (v2.0.0):**
  - `src-tauri/target/release/x1t-hub.exe` (`10,302,976` B, `9.83 MiB`)
  - `src-tauri/target/release/bundle/nsis/X1T Hub_2.0.0_x64-setup.exe` (`61,871,723` B, `59.01 MiB`)
  - `tauri build` exited `1` at the final updater `.sig` signing step because `TAURI_SIGNING_PRIVATE_KEY` is unset.

## Files Modified

- `crates/x1t-fps/src/strategies.rs`
- `crates/x1t-fps/src/patcher.rs`
- `crates/x1t-cli/src/main.rs`
- `src/features/fps/FpsTab.tsx`
- `crates/x1t-fps/tests/fps_engine_tests.rs`
- `.agent/skills/x1t-hub-qc/references/mp4-patcher.md`

## Connected Modules

- [[x1t-fps]]
- [[x1t-cli]]
- [[FpsTab]]
