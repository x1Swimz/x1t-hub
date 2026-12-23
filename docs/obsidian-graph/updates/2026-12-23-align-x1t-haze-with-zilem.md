---
tags: [type/update, status/done]
date: 2026-12-23
scope: align-x1t-haze-with-zilem
---

# Align `x1t-haze` Container with `X1T Zilem` V1 + Lossless Direct `NAL 6` Strip

Back to [[update]].

## Summary

Aligned all 3 modes of `x1t-haze` (`direct`, `nvenc`, `cpu-2pass`) with `X1T Zilem`'s working TikTok container structure (`ZilemVariant::V1`) after user testing showed TikTok still re-compressed faststart single-`mdat` `x1t-haze` while preserving `X1T Zilem` quality.

- **Shared `ZilemVariant::V1` Stage 2:** Delegated `build_haze` directly to `build_zilem(src, out, tag, ZilemVariant::V1, None, cancel, on_event)` and `verify_haze_output` to `verify_zilem_output(src, out, tag, &[])` in `crates/x1t-fps/src/zilem.rs`, removing ~640 lines of duplicated faststart container code and unused `TopBox.header_size`. Keeps `HAZE_TAG = "X1T Hub | x1t-haze"` under the video `trak` `©too` box.
- **Lossless `NAL 6` (SEI) Strip in `HazeMode::Direct`:** Added `build_haze_direct_strip_ffmpeg_args` (`-map 0:v:0 -map 0:a:0 -c copy -bsf:v filter_units=remove_types=6 -movflags +faststart`) in `crates/x1t-fps/src/strategies.rs` and wired it before `build_haze` in `crates/x1t-fps/src/patcher.rs` (`0–50%` -> `50–100%`, temp `.haze-direct.mp4` guarded by `RemoveOnDrop` + `on_temp`/`TempTracker`; warns and skips if `paths` is `None` in unit tests).
- **Transparent `ebur128` Note:** Matching `X1T Zilem` V1 (`NEW_TRACK_DESCRIPTION` alternate `stsd` entry + `17` appended silent AAC frames in `mdat2`), FFmpeg `ebur128` exits `-22` on the final appended `SL+SR` frames across all 4 outputs identically (`zilem`, `haze-direct`, `haze-nvenc`, `haze-cpu-2pass`).

## Files Modified

- `crates/x1t-fps/src/zilem.rs`
- `crates/x1t-fps/src/strategies.rs`
- `crates/x1t-fps/src/patcher.rs`
- `crates/x1t-fps/tests/fps_engine_tests.rs`
- `.agent/skills/x1t-hub-qc/references/mp4-patcher.md`

## Verification

- `cargo test -p x1t-fps`: `10` lib + `17` engine + `5` proptest passed (`0` failed).
- `cargo test --manifest-path src-tauri/Cargo.toml fps_tools`: `12` passed (`0` failed).
- `.\scripts\qc.ps1`: passed `8/8` gates (`41s`, `136` workspace + `1` ignored, `70` `src-tauri`, `0` workspace clippy warnings; `-Build` skipped).
- 4-way 5s `1080x1920` `60fps` CLI parity test (`x1t-zilem` vs `x1t-haze` `direct`/`nvenc`/`cpu-2pass`):
  - All 4 share exact `ftyp -> free -> free(8) -> mdat -> mdat(110) -> moov`, `btrt=4`, `mdat2_110_ok=True`, `alt_desc=True`, `roll=True/True`, `v=1 a=2`, `a0_frames=253`, and `ebur128 exit=-22` (`SL+SR`).
  - `haze-direct`: `nal6=0`, `non_sei_match=True`, `audio_prefix_match=True`, `1.138s` (`mvhd_ts=384000` from FFmpeg remux).
  - `haze-nvenc`: `nal6=0`, `19.51 Mbps`, `bt709`/`tv`, `2.916s`.
  - `haze-cpu-2pass`: `nal6=0`, `16.62 Mbps` (`rc=2pass`, no VBV), `bt709`/`tv`, `4.618s`.
  - Temp hygiene: `AFTER_TEMP logs=0 haze_tmp=0`, `TEST_DIR_EXISTS=False`.

- **User TikTok Test & Production Rebuild:** Confirmed `X1T Haze` Direct Upload works normally on TikTok. `.\scripts\qc.ps1 -Build` passed `8/8` QC gates and built:
  - `src-tauri/target/release/bundle/nsis/X1T Hub_2.0.1_x64-setup.exe` (`61,756,923` B, `58.90 MiB`, `2026-12-23 17:10:47`, SHA-256 `D1DCA79E65A7AE8B61EE3849681DE6F911082E25B8FE5B3940269CC4213A459B`).
  - `src-tauri/target/release/x1t-hub.exe` (`10,136,064` B, `9.67 MiB`, `2026-12-23 17:10:47`, SHA-256 `0A004ED231D5EF8714121A3F68D508DD6D63F26D5408CDDA79C655012767752E`).
  - Exited `1` at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` not set).

## Affected Modules

- [[x1t-fps]]
