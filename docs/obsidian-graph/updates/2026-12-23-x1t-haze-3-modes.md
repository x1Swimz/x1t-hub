---
tags: [type/update, status/done]
date: 2026-12-23
scope: x1t-haze-3-modes
---

# X1T Haze 3 Selectable Modes (`direct` / `nvenc` / `cpu-2pass`)

Back to [[update]].

## Summary

Added a unified `HazeMode` enum and 3-mode execution pipeline to the existing `x1t-haze` preset while keeping all other presets (`zilem`, `zilem-mobile`, `zilem-v3`, `x1t-bxd`) untouched and preserving clean `+faststart` stereo MP4 output across all modes.

- **`HazeMode::Direct` (`"direct"`):** Container-only patch through `build_haze` without FFmpeg re-encoding; requires H.264 (`avc1`) + audio and rejects non-H.264 sources with an actionable message recommending `Re-encode`.
- **`HazeMode::Nvenc` (`"nvenc"`):** Fast 1-pass `h264_nvenc` multipass encode (`-preset p5 -tune hq -rc vbr -multipass fullres -b:v 16617k -maxrate 26700k -bufsize 33234k -spatial-aq 1 -temporal-aq 1 -rc-lookahead 32`, `bt709`/`tv`, `filter_units=remove_types=6`, AAC `164k` 48 kHz stereo, `+faststart`) followed by `build_haze`. Automatically falls back to `cpu-2pass` via `run_haze_nvenc_with_fallback` on spawn failure or non-zero exit only when cancellation is not requested, deleting partial `.haze-enc.mp4` before fallback.
- **`HazeMode::Cpu2Pass` (`"cpu-2pass"`, `#[default]`):** Existing verified `libx264` 2-pass ABR `16617k` (no VBV cap) + `PassLogGuard` + `build_haze`.
- **Dedicated UI box (`FpsTab`):** Separate 2-row Crimson Gamer card below `พรีเซ็ต` when `strategy === "x1t-haze"` (`Direct (ไม่เข้ารหัสใหม่)` / `Re-encode (16.6 Mbps)` and `GPU (NVENC)` / `CPU (x264 2-pass)` dimmed/disabled in `Direct` while remembering `lastHazeEncoder`). Syncs preset subtitle, `Container mode` tile, and H.264-only warning scoping (`isHazeDirect`).

## Files Modified

- `crates/x1t-core/src/fps_types.rs`
- `crates/x1t-fps/src/lib.rs`
- `crates/x1t-fps/src/strategies.rs`
- `crates/x1t-fps/src/patcher.rs`
- `crates/x1t-fps/tests/fps_engine_tests.rs`
- `crates/x1t-cli/src/main.rs`
- `src-tauri/src/commands.rs`
- `src-tauri/src/fps_tools.rs`
- `src/lib/tauri.ts`
- `src/features/fps/FpsTab.tsx`
- `.agent/skills/x1t-hub-qc/references/mp4-patcher.md`

## Verification

- `cargo test -p x1t-fps`: `10` unit + `16` engine + `5` proptest passed (`0` failed).
- `cargo test --manifest-path src-tauri/Cargo.toml fps_tools`: `12` passed (`0` failed).
- `.\scripts\qc.ps1`: passed `8/8` gates (`135` workspace + `1` ignored, `70` `src-tauri`, `0` failed, `0` workspace clippy warnings; `-Build` skipped).
- Live 5s `1080x1920` `60fps` `x1t-cli` smoke test across all 3 modes:
  - `direct`: `0.558s`, exact SHA-256 stream copy (`10,118,965` B video / `122,614` B audio), `ebur128 exit=0`, `ftyp -> moov -> free(8) -> mdat`, `btrt=0`, `haze_tag=True`.
  - `nvenc`: `2.635s`, real `Lavc63.15.100 h264_nvenc`, `19.51 Mbps` video / `161.9 kbps` AAC, `bt709`/`tv`, `ebur128 exit=0`, `nal6=0`, `btrt=0`, `haze_tag=True`.
  - `cpu-2pass`: `2.742s`, `rc=2pass` `bitrate=16617`, `16.62 Mbps` video / `161.9 kbps` AAC, `bt709`/`tv`, `ebur128 exit=0`, `nal6=0`, `btrt=0`, `haze_tag=True`.
  - Temp hygiene: `afterLogs=0`, `afterEnc=0`.

## Affected Modules

- [[x1t-core]]
- [[x1t-fps]]
- [[x1t-cli]]
- [[FpsTab]]
