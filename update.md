---
tags: [type/hub, project/changelog]
updated: 2026-12-25
---

# Project Changelog Hub

Root Obsidian hub for verified features, milestones, refactors, and bug fixes.

## 2026-12-25 — [[2026-12-25-v2-1-clip-fix]]

- Bumped version from `2.0.2` to `2.1.0` across `package.json`, `package-lock.json`, `Cargo.toml`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `DownloaderApp.tsx`, and `Sidebar.tsx` (`stale_202_count=0`).
- Added workspace crate [[x1t-hw]] (`crates/x1t-hw`) for Windows registry/RAM/GPU + `nvidia-smi` (2s timeout) probing, cached FFmpeg capability detection, optional `gifski.exe` validation (never bundled), and privacy-safe Markdown diagnostics in `SettingsView.tsx`.
- Implemented [[clip-fix]] (`src-tauri/src/clip_fix.rs`) for HDR-to-SDR tone mapping (`libplacebo` + `zscale/tonemap` fallback), single-pass 9:16 vertical layouts with even-dimension crop clamping and trailing BT.709 `setparams`, and GIF 2-pass / `gifski` / Animated WebP / capability-gated Animated AVIF exports using `CREATE_NO_WINDOW`, `ChildJob`, `TempTracker`, and `150ms` throttled progress.
- Added [[ClipFixWorkspace]] (`src/features/clip-fix/`, `Alt+9` in [[X1tShell]]) with `HDR to SDR`, `9:16 Vertical Layout` (draggable Facecam/Gameplay + `safeZones.json` overlay canvas), and `GIF / WebP / AVIF Studio` wired to [[batch-queue]], Open Folder, and Windows clipboard copy.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed 8/9 gates (`139` workspace + `1` ignored incl. `x1t-hw` `3`, `84` `src-tauri` incl. `clip_fix::tests` `7`), built unsigned `x1t-hub.exe` (`10,525,184` B, SHA-256 `CB8621B324BA67CF87A78620079255CDB25749AFC913CE04E7F6D83D32210923`) and `X1T Hub_2.1.0_x64-setup.exe` (`61,903,114` B / `59.04 MiB`, SHA-256 `480AAF0B2B9588EC6ACF493C902561547CD7CFC0C95E0FAD3A614034F5EE4401`), exiting `1` only at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset; unsigned NSIS chosen). `experiments/` excluded from git.
- **Modules:** [[x1t-hw]], [[clip-fix]], [[ClipFixWorkspace]], [[x1t-core]], [[batch-queue]], [[X1tShell]]

## 2026-12-23 — [[2026-12-23-align-x1t-haze-with-zilem]]

- Aligned all 3 `x1t-haze` modes (`direct`, `nvenc`, `cpu-2pass`) with `X1T Zilem` V1 by delegating `build_haze`/`verify_haze_output` directly to `build_zilem(..., ZilemVariant::V1, None, ...)`/`verify_zilem_output(..., &[])` (`crates/x1t-fps/src/zilem.rs`, removing ~643 lines of duplicated faststart code and unused `TopBox.header_size`).
- Added lossless `NAL 6` (SEI) stripping in `HazeMode::Direct` via `build_haze_direct_strip_ffmpeg_args` (`-c copy -bsf:v filter_units=remove_types=6 -movflags +faststart`, `.haze-direct.mp4` guarded by `RemoveOnDrop` + `TempTracker`).
- **Verification & Build:** User verified `X1T Haze` Direct Upload works normally on TikTok. `.\scripts\qc.ps1 -Build` passed 8/8 gates (`136` workspace + `1` ignored, `70` `src-tauri`, `0` workspace clippy warnings) and rebuilt `X1T Hub_2.0.1_x64-setup.exe` (`61,756,923` B, `58.90 MiB`, SHA-256 `D1DCA79E65A7AE8B61EE3849681DE6F911082E25B8FE5B3940269CC4213A459B`) + `x1t-hub.exe` (`10,136,064` B, `9.67 MiB`, SHA-256 `0A004ED231D5EF8714121A3F68D508DD6D63F26D5408CDDA79C655012767752E`), exiting `1` at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset). Prior 4-way 5s CLI parity test confirmed identical `ftyp -> free -> free(8) -> mdat -> mdat(110) -> moov`, `btrt=4`, `alt_desc=True`, `roll=True/True`, `v=1 a=2`, `a0_frames=253`, `nal6=0` on all 3 `x1t-haze` modes (with `non_sei_match=True` & `audio_prefix_match=True` on `direct`), `ebur128 exit=-22` (`SL+SR`) identical to `x1t-zilem`, and `0` leftover temp files.
- **Modules:** [[x1t-fps]]

## 2026-12-23 — [[2026-12-23-x1t-haze-3-modes]]

- Added `HazeMode` (`direct`, `nvenc`, `cpu-2pass` `#[default]`) across `x1t-core`, `x1t-fps`, `x1t-cli` (`--haze-mode`), `src-tauri` (`commands.rs`, `fps_tools.rs`), and `src/lib/tauri.ts`.
- Wired `Direct` (no FFmpeg, strict H.264 check, exact stream copy via `build_haze`), `GPU NVENC` (`h264_nvenc -preset p5 -tune hq -rc vbr -multipass fullres -b:v 16617k -maxrate 26700k -bufsize 33234k` + cancel-safe CPU fallback via `run_haze_nvenc_with_fallback`), and existing `CPU x264 2-pass`.
- Added dedicated 2-row `โหมด X1T Haze` card in `src/features/fps/FpsTab.tsx` (Row 1 `Direct` vs `Re-encode`, Row 2 `GPU (NVENC)` vs `CPU (x264 2-pass)` dimmed in `Direct`), synced preset subtitle + `Container mode` tile + H.264-only warning scoping, and updated `mp4-patcher.md`.
- **Verification:** `cargo test -p x1t-fps` (`31` passed); `fps_tools` (`12` passed); `.\scripts\qc.ps1` passed 8/8 gates (`135` workspace + `1` ignored, `70` `src-tauri`, `0` failed; `-Build` skipped); live 5s `x1t-cli` smoke tests passed across all 3 modes (`direct` `0.558s` exact SHA-256 stream copy, `nvenc` `2.635s` real `h264_nvenc` `19.51 Mbps`, `cpu-2pass` `2.742s` `16.62 Mbps`, all `ebur128 exit=0`, `btrt=0`, `haze_tag=True`, `0` leftover temp logs).
- **Modules:** [[x1t-core]], [[x1t-fps]], [[x1t-cli]], [[FpsTab]]

## 2026-12-23 — [[2026-12-23-v2-0-1-release]]

- Prepared clean `release/v2.0.1` branch from `main` (Option A): isolated `x1t-haze` 2-pass `libx264` ABR `16617k` upgrade plus Bug #1 (`ใช้ต้นทาง` output dir) and Bug #2 (`x264 Pass 1/2` / `2/2` stage label preservation), keeping all Blood PoC work safely on `exp/blood-fps-poc`.
- Bumped version from `2.0.0` to `2.0.1` across `package.json`, `package-lock.json`, `Cargo.toml`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `src/features/downloader/DownloaderApp.tsx`, and `src/features/downloader/components/Sidebar.tsx`.
- **Verification:** `.\scripts\qc.ps1` passed 8/8 gates (`135` workspace + `1` ignored, `68` `src-tauri`, `0` failed); `.\scripts\qc.ps1 -Build` passed 8/8 gates and built `X1T Hub_2.0.1_x64-setup.exe` (`61,746,369` B, `58.89 MiB`, SHA-256 `4560263E8000FB4D9EC3AF6C30F42179268E4534562EC3A245A06FFF992B672D`) + `x1t-hub.exe` (`10,114,048` B, `9.65 MiB`, SHA-256 `B664A0FAD93E18322C96F540B2059DE7AC31D98403F757D31DCFFA0A94CB4BD6`), exiting `1` at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-fps]], [[x1t-cli]], [[FpsTab]]

## 2026-12-23 — [[2026-12-23-fix-haze-gui-outdir-and-stage]]

- Fixed `ใช้ต้นทาง` output-directory fallback bug (`src/features/fps/FpsTab.tsx`, `src-tauri/src/fps_tools.rs`): `FpsTab.tsx` sends `outputDir` verbatim (`""` instead of `null`), and `build_patch_request` maps `Some("")`/`Some("   ")` explicitly to source parent while keeping `None` fallback to `settings.output_dir`.
- Extracted `update_stage_from_log` in `src-tauri/src/fps_tools.rs` so `"libx264"` stderr lines no longer overwrite `"x264 Pass 1/2"` / `"x264 Pass 2/2"` back to `"CPU x264"`, while keeping `"Patching MP4"` and 1-pass `"CPU x264"` transitions intact.
- Added 2 unit tests in `src-tauri/src/fps_tools.rs` (`build_patch_request_distinguishes_explicit_source_dir_from_default`, `update_stage_from_log_preserves_2pass_labels`).
- **Verification:** `cargo test --manifest-path src-tauri/Cargo.toml fps_tools` (`10 passed; 0 failed`); `.\scripts\qc.ps1` passed 8/8 gates (`68` `src-tauri` tests passed; `0` failed; `-Build` skipped).
- **Modules:** [[FpsTab]], [[x1t-fps]]

## 2026-12-23 — [[2026-12-23-x1t-haze-2pass-16617k]]

- Updated existing default preset `x1t-haze` in-place to 2-stage 2-pass software `libx264` ABR (`direct: false`, `-preset faster -b:v 16617k`, `-g 250 -keyint_min 25 -sc_threshold 40 -bf 3`, no `-crf`/`-maxrate`/`-bufsize`), preserving source even dimensions + `setsar=1`, `60 fps` CFR, `bt709`/`tv` with `ffprobe` `color_range` fallback, SEI strip, AAC `164k` `48 kHz` stereo (no `loudnorm`), and clean `build_haze` container stage (`ftyp -> moov -> free (8 B) -> mdat`).
- Added RAII `PassLogGuard` (`-0.log`, `-0.log.mbtree`, `.temp` variants) and `RemoveOnDrop` for `.haze-enc.mp4` registered via `on_temp`/`TempTracker`, plus cancel check between Pass 1 and Pass 2 and `0–45%` / `45–95%` / `95–100%` progress mapping with `x264 Pass 1/2` / `x264 Pass 2/2` labels.
- Removed `x1t-haze` from staging/`requiresH264`, updated `FpsTab.tsx` copy and `mp4-patcher.md`, kept all other presets intact, and updated/added `x1t-fps` tests incl. `haze_pass_log_guard_cleans_up_logs_on_drop_and_error`.
- **Verification:** `cargo test -p x1t-fps` (`31` passed); `.\scripts\qc.ps1` passed 8/8 gates (`135` workspace + `1` ignored, `66` `src-tauri`, `0` failed, `0` workspace clippy warnings); real 2s `1080x1920` 60fps smoke encode passed `ffprobe`, `ebur128` (`rc=0`), `x264` SEI 2-pass match, `ftyp -> moov -> free(8) -> mdat`, `NAL 6` stripped, and `0` leftover temp logs (`-Build` skipped).
- **Modules:** [[x1t-fps]], [[x1t-cli]], [[FpsTab]]

## 2026-12-23 — [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]]

- Added `proptest` suites across `x1t-fps`, `x1t-blur`, `x1t-smooth`, `x1t-ud`, and `src-tauri`, wrote `docs/invariants-and-proofs.md`, and fixed 7 counterexamples (`mp4.rs`, `accumulator.rs`, `weights.rs`, `settings.rs`, `batch_queue.rs`, `subtitles.rs`, `workflow.rs`).
- Added P1 bounded buffer pools in `crates/x1t-blur/src/pipeline.rs` (`WindowState` free pool `64 MiB`/`8`, `InterpCache` FIFO `256 MiB`/`32`, zero `unsafe`), cutting synthetic 1080p allocated MiB by `95.2%–97.7%` and elapsed time by `38.8%–48.1%` with bit-exact output.
- Added P2 `SingleSlotCache<K, V>` (`max = 1`, Drop-Before-Create, generation-fenced) in `src-tauri/src/blur_tools.rs` plus `BatchQueueCore::next_pending_is_blur()` evaluated at completion via closure in `src-tauri/src/batch_queue.rs`; live RTX 4060 smoke test verified `ORT RIFE initialized` dropped `2 -> 1` on mid-flight enqueue and cancel dropped VRAM `2300 -> 1880 -> 1860 MiB` in `~1s`.
- Replaced crushed viewport breakpoints with `@container x1t-stage` container queries (`src/components/shell/x1t-shell.css`, `shellPrefs.ts`, `X1tShell.tsx`) across `BlurTab`, `FpsTab`, `OverlayTab`, `OverlayProfilesBar`, `SmoothFrameTab`, `CheckerTab`, and `FpsComparisonCard`.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed 8/8 QC gates (`132` workspace tests + `1` ignored, `66` `src-tauri` tests, `0` failed, `0` new clippy warnings) and rebuilt `x1t-hub.exe` (`9.62 MiB`, `10,084,864` B) + `X1T Hub_2.0.0_x64-setup.exe` (`58.88 MiB`, `61,740,193` B); `tauri build` exited `1` at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-blur]], [[x1t-fps]], [[x1t-smooth]], [[x1t-ud]], [[batch-queue]], [[X1tShell]], [[FpsTab]], [[SmoothFrameTab]]

## 2026-12-20 — [[2026-12-20-remove-fps-credits]]

- Removed the FPS Patcher credit system (`src-tauri/src/credits.rs`, `src/features/fps/credits/`, `scripts/mint-credit-code.mjs`) and dropped `CreditService` state plus `fps_credit_status`, `fps_credit_packages`, and `fps_credit_redeem` IPC commands (`src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/fps_tools.rs`).
- Removed `CreditBadge`, `TopUpModal`, `useCredits`, balance gating, and `NO_CREDITS` handling from `src/features/fps/FpsTab.tsx`, cleaned `sha2` and `ed25519-compact` from `src-tauri/Cargo.toml`, and updated `README.md`.
- Added EN/TH 1920x1080 infographics under `brandkit/` (`x1t-fps-no-credits-infographic*.{html,png}`) matching `brand-lock.json` and fixed the Thai `.compare` flex overflow (`flex: 1 0 auto`).
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed 8/8 QC gates (`106` workspace tests + `55` `src-tauri` tests, `0` failed) and rebuilt `X1T Hub_2.0.0_x64-setup.exe` (`58.87 MiB`, `61,729,345` B) + `x1t-hub.exe` (`9.59 MiB`, `10,059,264` B); `tauri build` exited `1` at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[FpsTab]], [[x1t-fps]]

## 2026-12-19 — [[2026-12-19-zilem-haze-direct-primary]]

- Switched `zilem` (`label: "X1T Zilem"`) and `x1t-haze` (`label: "X1T Haze"`) to `direct: true` container-only patching (`crates/x1t-fps/src/strategies.rs`, `crates/x1t-fps/src/patcher.rs`), removing Stage 1 FFmpeg encoding so `build_haze` and `build_zilem(..., ZilemVariant::V1, ...)` run directly without re-encoding (`0.0–1.0` progress).
- Restored `"zilem"` and `"x1t-haze"` to `patch_with_staging` / `remux_mp4` (`patcher.rs`) and CLI `is_staging_strategy` (`crates/x1t-cli/src/main.rs`), enforcing upfront `is_supported_direct_codec` and `has_audio` checks.
- Promoted `zilem` to the primary box in `src/features/fps/FpsTab.tsx`, moved `zilem-mobile` to `EXTRA_STRATEGIES` (`X1T Zilem Mobile (Tail Patch)`), removed the duplicate `zilem` dropdown option, and added `x1t-haze` + `zilem` to `requiresH264`.
- Updated `crates/x1t-fps/tests/fps_engine_tests.rs` (verified `patch(&req, None, ...)` succeeds without FFmpeg for both) and `.agent/skills/x1t-hub-qc/references/mp4-patcher.md`.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed 8/8 QC gates (`106` workspace tests + `62` `src-tauri` tests, `0` failed) and rebuilt `X1T Hub_2.0.0_x64-setup.exe` (`59.01 MiB`, `61,871,723` B) + `x1t-hub.exe` (`9.83 MiB`, `10,302,976` B); `tauri build` exited `1` at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-fps]], [[x1t-cli]], [[FpsTab]]

## 2026-12-19 — [[2026-12-19-x1t-haze-nvenc-and-fps-progress]]

- Added GPU `h264_nvenc` (`-preset p4 -rc vbr -cq 14 -maxrate 50M -bufsize 78M`, Rec.709 `bt709` `tv`, SEI strip, AAC `164k`) for `x1t-haze` in `crates/x1t-fps/src/strategies.rs` with automatic CPU `libx264` fallback in `crates/x1t-fps/src/patcher.rs` and unit test `haze_nvenc_args_include_gpu_encoder_and_color_tags`.
- Added throttled `x1t:fps-progress` backend events (`FpsProgressPayload { path, percent, stage }`) in `src-tauri/src/fps_tools.rs` and rendered live Crimson `#E5384F` `%` progress bar + stage label (`GPU NVENC`, `CPU x264`, `Patching MP4`) in `src/features/fps/FpsTab.tsx`.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed 8/8 QC gates (`106` workspace tests + `62` `src-tauri` tests, `0` failed) and rebuilt `X1T Hub_2.0.0_x64-setup.exe` (`58.95 MiB`, `61,813,536` B) + `x1t-hub.exe` (`9.84 MiB`, `10,321,408` B); `tauri build` exited `1` at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-fps]], [[FpsTab]]

## 2026-12-19 — [[2026-12-19-ui-v2-interior-crimson-overhaul]]

- Overrode Prism Indigo accent variables inside `.x1t-shell` (`src/components/shell/x1t-shell.css`) to Crimson Dark (`#C8283F` / `#E5384F`), harmonized embedded `.hub-dl` (`DownloaderApp`) surfaces/inputs/progress bars/buttons, and added `.x1t-checkerboard`.
- Upgraded `CheckerTab.tsx` (studio header, 3-card KPI strip, interactive Crimson `Best Times` bar chart) and `FpsTab.tsx` (spacious preset cards with `Selected` pill, framed drop zone icon, 3-tile status summary, `x1t-cta`).
- Upgraded `OverlayTab.tsx` (`.x1t-checkerboard` + crosshair HUD preview canvas, `NVML Monitor` badge) plus `BlurTab.tsx` and `SmoothFrameTab.tsx` (studio header framing and `x1t-cta` primary buttons).
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`fmt`, `tsc --noEmit`, `next build`, `clippy`, `cargo test` workspace + `src-tauri` `62 passed; 0 failed`) and rebuilt `X1T Hub_2.0.0_x64-setup.exe` (`58.96 MiB`) + `x1t-hub.exe` (`9.83 MiB`); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[X1tShell]], [[FpsTab]], [[SmoothFrameTab]], [[batch-queue]]

## 2026-12-19 — [[2026-12-19-x1t-haze-2stage-x264-crf9]]

- Upgraded `x1t-haze` to a 2-stage pipeline (`direct: false`, kept default): `libx264 -preset faster -crf 9 -maxrate 50M -bufsize 78M -profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -bf 3 -r 60 -fps_mode cfr`, even source resolution + `setsar=1`, `setparams` + output tags for `bt709` x3 + `tv` (`colr nclx`), automatic `pc -> tv` conversion, `-bsf:v filter_units=remove_types=6` (`NAL 6 = 0`), AAC-LC `48 kHz` stereo `164k` (no `loudnorm`), and `-movflags +faststart`.
- Removed `TAIL_FRAME` overwrite from `build_haze` (`zilem.rs`) to fix `ChannelElement 1.0 missing` / `LFE+LFE2` tail decode corruption while keeping `HAZE_TAG = "X1T Hub | x1t-haze"` and preserving `TAIL_FRAME` for `zilem-mobile`.
- Added `VideoInfo.color_range` (`fps_types.rs`, `prober.rs` incl. `colr nclx` byte 10 and `ffprobe` fallback in `patcher.rs`); removed `x1t-haze` from CLI `is_staging_strategy` and UI `requiresH264`.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed 8/8 QC gates (`105` workspace tests + `62` `src-tauri` tests); real `x1t-cli` encodes passed `colr nclx`, `NAL 6 = 0`, `trace_headers`, EOF decode `rc=0`, and `0` `VBV buffer > level limit` warnings under `-bufsize 78M` (`dark_tv`: `14,080.4 kbps`, `bright_motion_tv`: `55,891.8 kbps`). Built `X1T Hub_2.0.0_x64-setup.exe` (`58.95 MiB`, `61,811,146` B) + `x1t-hub.exe` (`9.83 MiB`, `10,308,608` B); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-fps]], [[x1t-core]], [[x1t-cli]], [[FpsTab]]

## 2026-12-19 — [[2026-12-19-ui-v2-shell-migration-v2-0-0]]

- Migrated the production desktop shell to `src/components/shell/` (`X1tShell`, `DragSplitter`, `ShellCommandPalette`, `ShellSettingsDrawer`, `shellPrefs`, `x1t-shell.css`) on branch `feat/ui-v2-migration` with default hybrid **Layout C (Dock) + Collapsible/Resizable Left Rail** and live A/B/C switching in UI Settings (`Ctrl+,`).
- Connected all 6 real modules, `BatchQueueDrawer` (`mode="dock" | "drawer"`), Watch Folder, real GPU/DL telemetry, Tauri window controls, and `tauri://drag-drop` fallback with zero Rust edits in `src-tauri/` and removed `src/app/ui-lab/` + `src/components/ui-lab/`.
- Added motion presets (`off`/`standard`/`fluid`/`expressive`), non-unmounting startup reveal replay (`--x1t-intro-shift` / `--x1t-intro-scale`), speed (`0.5x–1.5x`), font scale (`90%–140%`), UI density, resizable panel splitters (`x1t_ui_prefs_v1`), and fixed narrow-dock wrapping in `BatchQueueDrawer.tsx`.
- Bumped version from `1.8.5` to `2.0.0` across `package.json`, `Cargo.toml`, `src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json`.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`tsc --noEmit`, `next build`, `cargo fmt`, `cargo clippy`, `cargo test` workspace + `src-tauri` `62 passed; 0 failed`) and built `X1T Hub_2.0.0_x64-setup.exe` (`58.96 MiB`) + `x1t-hub.exe` (`9.83 MiB`); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[X1tShell]], [[batch-queue]], [[FpsTab]], [[SmoothFrameTab]]

## 2026-12-19 — [[2026-12-19-zilem-quality-x264-preset]]

- Upgraded `zilem` strategy to 2-stage pipeline (`libx264 -preset fast -crf 18 -profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -bf 3 -r 60 -fps_mode cfr`, Rec.709 SDR tags, AAC `196k` 48kHz stereo + 1-pass `loudnorm=I=-14:TP=-1.4:LRA=10`, `-movflags +faststart`, then Zilem V1 box patch without `LFE+LFE2` tail bug) in `strategies.rs` and `patcher.rs`; kept `zilem-mobile`/`zilem-v3` lossless.
- Narrowed staging checks in `patcher.rs` and `crates/x1t-cli/src/main.rs` to `zilem-mobile`/`zilem-v3`, and added `zilem_strategy_builds_quality_x264_ffmpeg_args` in `fps_engine_tests.rs`.
- Moved `X1T Zilem (Quality x264 CRF 18)` into the `Recommended` dropdown group (keeping 3 grid cards), excluded `zilem` from `requiresH264`, and added `"zilem"` to `isKnownStrategy` in `FpsTab.tsx`.
- Turned off all Smart Pre-flight & Remediation defaults (`auto_normalize_audio: false` in `settings.rs`; `fixCodec`/`normalizeAudio` default `false` in `FpsTab.tsx`).
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`0` workspace warnings, `fps_engine_tests` `11/11`, `src-tauri` `63/63`) and built `X1T Hub_1.8.0_x64-setup.exe` (`58.95 MiB`) + `x1t-hub.exe` (`9.82 MiB`); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-fps]], [[x1t-core]], [[x1t-cli]], [[FpsTab]]

## 2026-12-18 — [[2026-12-18-phase2-ort-gpu-tensorrt-fp16]]

- Added on-demand `~/.x1t-hub/ort-gpu/` downloader (`onnxruntime-gpu 1.23.0` + CUDA 12.9 / cuBLAS / cuFFT 11.4 / NVRTC / cuDNN 9 / TensorRT 10.16 wheels with SHA-256 verification) in `manifest.rs` and `runtime_manager.rs`, keeping `vs-plugins/` untouched.
- Upgraded `rife.rs` discovery and EP fallback (`TensorRT -> CUDA -> OpenVINO -> DirectML -> CPU`) with Windows `SetDllDirectoryW`, TensorRT FP16 engine/timing cache (`~/.x1t-hub/trt-cache/<model>_<w>x<h>`), and `"init"` warmup pass (`warmup` in `rife.rs`, `engine.rs`, `smooth_tools.rs`).
- Added `blur_install_gpu_pack` Tauri command (`blur_tools.rs`, `commands.rs`, `lib.rs`) and **Install CUDA/TRT Pack** button in `SmoothFrameTab.tsx`.
- **Verification & Build:** `live_ort_gpu_loads_tensorrt_or_cuda_not_cpu` passed (`EP=TensorRT`); `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`0` workspace warnings, `63` `src-tauri` tests passed) and built `X1T Hub_1.8.0_x64-setup.exe` (`58.93 MiB`) + `x1t-hub.exe` (`9.8 MiB`), skipping `.sig` updater signing.
- **Modules:** [[x1t-blur]], [[x1t-smooth]], [[SmoothFrameTab]]

## 2026-12-18 — [[2026-12-18-round1-clippy-and-smooth-tab-memo]]

- Cleared all Clippy warnings in `crates/x1t-blur` (`0` workspace warnings) across `pipeline.rs`, `rife.rs`, `weights.rs`, and `examples/blur_bench.rs`.
- Wrapped `SmoothFrameTab` in `React.memo`, passed rounded primitive `freeVramGb` from `src/app/page.tsx`, and extracted `LowVramBanner` + `RenderStatusLine` to prevent `batchQueue.gpu` re-renders.
- Ignored `brandkit/` + `preset-comparison-video/` in `.gitignore` and pointed `codeberg` remote to `https://codeberg.org/x1Swimzft/x1t-hub.git`.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`0` workspace clippy warnings, `63` `src-tauri` tests passed) and built `X1T Hub_1.8.0_x64-setup.exe` (`58.95 MiB`) + `x1t-hub.exe` (`9.77 MiB`); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-blur]], [[SmoothFrameTab]]

## 2026-12-17 — [[2026-12-17-smooth-frame-phase1-opt-and-vram-guard]]

- Implemented bounded 3-stage `Decode -> Infer -> Encode` pipeline (`sync_channel(2)` + recycled pools) and `Drop` FFmpeg child cleanup in `crates/x1t-smooth/src/pipeline.rs` and `crates/x1t-blur/src/pipe_io.rs`.
- Parallelized `RGB24 <-> NCHW` conversion (`rayon` + LUTs), added `NchwPairCache<T>` keyed on `frame_id`, and configured ORT arena shrinkage in `crates/x1t-blur/src/rife.rs` and `crates/x1t-smooth/src/engine.rs`.
- Added non-blocking `< 2.0 GB` free VRAM warning banner in `SmoothFrameTab.tsx` reusing `batchQueue.gpu` telemetry.
- **Verification & Build:** `.\scripts\qc.ps1 -Build` passed all 8 QC gates (`20` `x1t-blur`, `9` `x1t-smooth`, `63` `src-tauri`) and rebuilt `X1T Hub_1.8.0_x64-setup.exe` (`58.95 MiB`) + `x1t-hub.exe` (`9.77 MiB`); `tauri build` exited `1` at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-blur]], [[x1t-smooth]], [[SmoothFrameTab]]

## 2026-12-17 — [[2026-12-17-rife-6ch-input-layout-fix]]

- Fixed ONNX RIFE input tensor dimension mismatch (`Got: 7 Expected: 6` on `rife_v4.26_heavy_scale10.onnx`) in `crates/x1t-blur/src/rife.rs`.
- Implemented `detect_input_layout` and `detect_timestep_shape` supporting 7+ channel concat, 6-channel + separate `timestep` (`[1]`, `[1, 1]`, `[1, 1, 1, 1]`, `[1, 1, H, W]`), 3-input `[1, 1, 1, 1]`, and 6-channel fixed `t = 0.5` with zero-allocation iterative midpoint bisection (max depth `4`).
- Added unit tests for all RIFE input layouts and midpoint bisection scheduling.
- **Verification:** `.\scripts\qc.ps1` passed all 8 gates (`fmt`, `tsc`, `next build`, `clippy`, `cargo test` workspace + `src-tauri` `63` passed, `x1t-blur` `19` passed).
- **Modules:** [[x1t-blur]], [[x1t-smooth]]

## 2026-12-17 — [[2026-12-17-v1-8-0-release]]

- Added `"_smooth"` to `is_watch_video` ignored suffixes and unit test in `src-tauri/src/workflow.rs` to prevent Watch Folder loops on Smooth Frame outputs.
- Bumped version from `1.7.0` to `1.8.0` across `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, and `Cargo.toml`.
- Ran `.\scripts\qc.ps1 -Build`: all 8 QC gates passed (`fmt`, `tsc`, `next build`, `clippy`, `cargo test` workspace + `src-tauri` 63 passed) and built `X1T Hub_1.8.0_x64-setup.exe` (`58.93 MiB`) plus `x1t-hub.exe` (`9.72 MiB`); `tauri build` exited 1 at updater signing (`TAURI_SIGNING_PRIVATE_KEY` unset).
- **Modules:** [[x1t-smooth]], [[x1t-blur]], [[x1t-fps]], [[batch-queue]], [[SmoothFrameTab]]

## 2026-12-17 — [[2026-12-17-x1t-smooth-frame-m1-m4]]

- Added workspace crate `x1t-smooth` (`engine`, `pipeline`, `probe`, `settings`) with 2-frame RGB24 arbitrary-timestep interpolation and scene-cut fallback, reusing `x1t-blur` pipe I/O and ORT/DirectML runtime management plus `x1t-fps` metadata patching.
- Wired Tauri backend commands and pipeline bridge (`smooth_tools`, `commands`, `lib`, `workflow`) emitting `x1t:smooth-progress` events and persisting `~/.x1t-hub/smooth_settings.json`.
- Integrated Smooth Frame jobs into the batch queue and cross-tab handoff system (`batch_queue`, `BatchQueueDrawer`, `handoff`).
- Built the `SmoothFrameTab` UI (`SmoothFrameTab`, `fpsMath`, `types`) and registered the tab in `page.tsx`.
- **Verification:** Initial graph bootstrap from the current working tree; test/build suites were not executed during documentation bootstrap.
- **Modules:** [[x1t-smooth]], [[x1t-blur]], [[x1t-fps]], [[batch-queue]], [[SmoothFrameTab]]
