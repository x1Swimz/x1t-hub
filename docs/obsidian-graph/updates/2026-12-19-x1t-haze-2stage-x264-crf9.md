---
tags: [type/update, status/done]
date: 2026-12-19
scope: x1t-haze-2stage-x264-crf9
---

# Upgrade `x1t-haze` to 2-Stage x264 CRF 9 & Remove `TAIL_FRAME` Audio Corruption

Back to [[update]]

## Architectural Decisions & Changes

- **2-Stage `x1t-haze` Pipeline (`crates/x1t-fps/src/strategies.rs`, `crates/x1t-fps/src/patcher.rs`):**
  - Switched `get_strategy("x1t-haze")` to `direct: false` with label `"X1T Haze (Quality x264 CRF 9)"` while keeping `x1t-haze` as the default preset.
  - Added `"x1t-haze"` arm in `build_ffmpeg_args`: software `libx264 -preset faster -crf 9 -maxrate 50M -bufsize 78M -profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -bf 3 -r 60 -fps_mode cfr`, source resolution preserved with even rounding (`scale=trunc(iw/2)*2:trunc(ih/2)*2`) and `setsar=1`, automatic `in_range=pc:out_range=tv:out_color_matrix=bt709` conversion when input is `pc`/`full` or `yuvj*`, `setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv` + explicit output tags so `colr nclx` and SPS VUI always carry `bt709` x3 + `tv`, `-bsf:v filter_units=remove_types=6` (NAL 6 SEI stripped), AAC-LC `48000 Hz` `2 ch` `-b:a 164k` without `loudnorm`, and `-movflags +faststart`.
  - Consolidated Stage 1 FFmpeg execution for `x1t-haze` (`haze-enc.mp4`) and `zilem` (`zilem-enc.mp4`) in `patcher.rs`, added an `ffprobe` fallback when `probe_direct` returns `color_range: None` (MP4s without a `colr` box), required audio before Stage 1, dropped `x1t-haze` from `patch_with_staging` / `remux_mp4`, and verified `build_haze` runs after Stage 1 (`0.90–1.00` progress).
- **Clean Audio Tail in `build_haze` (`crates/x1t-fps/src/zilem.rs`):**
  - Removed `TAIL_FRAME` overwrite from `build_haze` (root cause of `ChannelElement 1.0 missing` / `LFE+LFE2` tail decode corruption in `short_06_final_haze.mp4`), deleted unused `last_audio_sample_spans`, and kept `HAZE_TAG = "X1T Hub | x1t-haze"`.
  - Updated `verify_haze_output` to confirm the last 4 audio sample sizes and trailing `min(mdat_len, 65_536)` bytes match the Stage 1 source verbatim while keeping `TAIL_FRAME` intact for `zilem-mobile` (`ZilemVariant::Tail`).
- **`VideoInfo.color_range` (`crates/x1t-core/src/fps_types.rs`, `crates/x1t-fps/src/prober.rs`):**
  - Added `#[serde(default)] pub color_range: Option<String>` to `VideoInfo`, populated from `ffprobe` and `colr` `nclx` byte 10 (`full_range_flag`).
  - Updated `VideoInfo` initializers across `mp4_bench.rs`, `profiles.rs`, `fps_engine_tests.rs`, and `x1t-smooth` test fixtures.
- **CLI, UI & Docs (`crates/x1t-cli/src/main.rs`, `src/features/fps/FpsTab.tsx`, `.agent/skills/x1t-hub-qc/references/mp4-patcher.md`):**
  - Removed `x1t-haze` from `is_staging_strategy` in CLI and from `requiresH264` in `FpsTab.tsx`; updated card description to `"x264 CRF 9, 60fps, clean AAC 164k"`.
  - Updated `mp4-patcher.md` to match the 2-stage pipeline and clean audio tail.

## Verification

- **Unit & Integration (`cargo test -p x1t-fps`):** `9` unit + `12` integration passed (incl. new `haze_strategy_builds_quality_x264_ffmpeg_args` and byte-for-byte `mdat` tail verification).
- **Real Encode Forensics (`x1t-cli.exe fps patch --strategy x1t-haze` on FFmpeg 9.1):**
  - `dark_tv_haze.mp4` (`1080x1920`): `14,080.4 kbps` (`BPP 0.1132`), `AAC 154.1k` (`-15.9 LUFS`, `Peak -2.1 dBFS`)
  - `bright_motion_tv_haze.mp4` (`1080x1920`, synthetic noise): `55,891.8 kbps` under `-bufsize 78M` (down from `63,782.9 kbps` / `BPP 0.5127` with `-bufsize 100M`)
  - `full_pc_odd_haze.mp4` (`1081x1919` `pc` -> `1080x1918` `tv`): `16,716.7 kbps` (`BPP 0.1345`)
  - All 3 outputs passed: `ftyp -> moov -> free (8 B) -> mdat`, `btrt=False`, `mvhd_ts=1000`, `colr nclx bt709/bt709/bt709 tv`, `©too = "X1T Hub | x1t-haze"`, `NAL 6 = 0`, `profile_idc=100`, `level_idc=42`, `max_num_ref_frames=4`, `l0=1`, `l1=0`, `chroma_qp_index_offset=0`, `weighted_pred_flag=1`, `weighted_bipred_idc=2`, `pic_init_qp_minus26=-17`, `disable_deblocking_filter_idc=0`, and EOF decode `rc=0` with `0` audio errors.
  - Updated `-bufsize` from `100M` to `78M` (`vbv_bufsize=78000`) and verified zero `VBV buffer > level limit` warnings from `libx264` on both `dark_tv` and `bright_motion_tv`.
- **QC Gate & Release Build (`.\scripts\qc.ps1 -Build`):**
  - All 8/8 QC gates passed (`cargo fmt` workspace `0.7s` / src-tauri `0.3s`, `tsc --noEmit` `3.7s`, `next build` `20.8s`, `cargo clippy` workspace `0.7s` / src-tauri `4.1s`, `cargo test` workspace `105 passed; 1 ignored` `2.2s` + `src-tauri` `62 passed; 0 failed` `9.2s`).
  - Built `src-tauri/target/release/x1t-hub.exe` (`10,308,608` B, `9.83 MiB`) and `src-tauri/target/release/bundle/nsis/X1T Hub_2.0.0_x64-setup.exe` (`61,811,146` B, `58.95 MiB`).
  - `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset; `.sig` signing skipped).

## Files Modified

- `crates/x1t-core/src/fps_types.rs`
- `crates/x1t-fps/src/strategies.rs`
- `crates/x1t-fps/src/patcher.rs`
- `crates/x1t-fps/src/prober.rs`
- `crates/x1t-fps/src/zilem.rs`
- `crates/x1t-fps/src/profiles.rs`
- `crates/x1t-fps/benches/mp4_bench.rs`
- `crates/x1t-fps/tests/fps_engine_tests.rs`
- `crates/x1t-cli/src/main.rs`
- `crates/x1t-smooth/src/probe.rs`
- `crates/x1t-smooth/src/settings.rs`
- `src/features/fps/FpsTab.tsx`
- `.agent/skills/x1t-hub-qc/references/mp4-patcher.md`

## Connected Modules

- [[x1t-fps]]
- [[x1t-core]]
- [[x1t-cli]]
- [[FpsTab]]
