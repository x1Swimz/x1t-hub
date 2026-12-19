---
tags: [type/update, status/done]
date: 2026-12-19
scope: zilem-quality-x264-preset
---

# Upgrade `zilem` Preset to Zilem Quality Method (x264 CRF 18) & Pre-flight Defaults Off

Back to [[update]]

## Architectural Decisions & Changes

- **2-Stage `zilem` Encoding Pipeline (`crates/x1t-fps/src/strategies.rs`, `crates/x1t-fps/src/patcher.rs`):**
  - Switched `get_strategy("zilem")` from `direct: true` to `direct: false` with label `"X1T Zilem (Quality x264 CRF 18)"`.
  - Added `"zilem"` arm in `build_ffmpeg_args`: software `libx264 -preset fast -crf 18 -profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -bf 3 -r 60 -fps_mode cfr`, explicit Rec.709 SDR tags (`-color_primaries bt709 -color_trc bt709 -colorspace bt709 -color_range tv`), AAC-LC `196k` `48000` Hz stereo + 1-pass `-af loudnorm=I=-14:TP=-1.4:LRA=10` (or `-an` when `has_audio` is false), and `-movflags +faststart`. Omitted `-tune`, `-maxrate`, `-bufsize`, and `-b:v` to keep unconstrained CRF rate control.
  - Executed FFmpeg into `tmp.with_extension("zilem-enc.mp4")` (progress 0–90%), set `work_src = encoded_tmp` and `color_done = true`, then passed through `build_zilem(..., PRODUCTION_TAG, ZilemVariant::V1, None, ...)` (progress 90–100%) without replicating the source `LFE+LFE2` tail-packet bug.
  - Kept `zilem-mobile` and `zilem-v3` lossless (`direct: true`), bypassed `patch_with_staging` preflight/remux for `zilem`, and failed fast before encoding when `!before.has_audio`.
- **CLI Staging Alignment (`crates/x1t-cli/src/main.rs`):**
  - Narrowed `is_staging_strategy` to `zilem-mobile`, `zilem-v3`, `x1t-haze`, and `tiktok-ts-remux`.
- **UI Placement & Pre-flight Defaults (`src/features/fps/FpsTab.tsx`, `crates/x1t-core/src/settings.rs`):**
  - Moved `X1T Zilem (Quality x264 CRF 18)` out of `EXTRA_STRATEGIES` into the dropdown `<optgroup label="Recommended">` without adding a 4th grid card.
  - Excluded `zilem` from `requiresH264` and added `val === "zilem"` to `isKnownStrategy` so persisted `"zilem"` settings load cleanly.
  - Turned off all 7 Smart Pre-flight & Remediation defaults (`auto_normalize_audio: false` in `FpsSettings::default()`, plus `fixCodec` and `normalizeAudio` initialized to `false` in `FpsTab`).
- **Unit Test (`crates/x1t-fps/tests/fps_engine_tests.rs`):**
  - Added `zilem_strategy_builds_quality_x264_ffmpeg_args` verifying `direct` flags, required x264/Rec.709/AAC/loudnorm/faststart args, absence of `-maxrate`/`-bufsize`/`-b:v`/`-tune`, and `-an` behavior without audio.

## Verification & Build Artifacts

- **QC gates (`.\scripts\qc.ps1 -Build`):** All 8 QC gates passed (`cargo fmt --check` `0.5s`/`0.2s`, `tsc --noEmit` `1.3s`, `next build` `11.9s`, `cargo clippy` workspace `0.4s` + `src-tauri` `2.2s`, `cargo test` workspace `1.6s` incl. `fps_engine_tests` `11` passed + `src-tauri` `7.7s` `63` passed).
- **Build outputs (v1.8.0):**
  - `src-tauri/target/release/x1t-hub.exe` — `10,294,272` bytes (`9.82 MiB`)
  - `src-tauri/target/release/bundle/nsis/X1T Hub_1.8.0_x64-setup.exe` — `61,810,019` bytes (`58.95 MiB`)
  - `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset; `.sig` signing skipped).

## Files Modified

- `crates/x1t-fps/src/strategies.rs`
- `crates/x1t-fps/src/patcher.rs`
- `crates/x1t-fps/tests/fps_engine_tests.rs`
- `crates/x1t-cli/src/main.rs`
- `crates/x1t-core/src/settings.rs`
- `src/features/fps/FpsTab.tsx`

## Connected Modules

- [[x1t-fps]]
- [[x1t-core]]
- [[x1t-cli]]
- [[FpsTab]]
