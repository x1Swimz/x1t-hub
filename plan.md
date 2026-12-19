# X1T Hub Future Roadmap (`plan.md`)

## Executive Summary

X1T Hub `1.0.6` is a local-first Windows x64 desktop suite (Tauri 2 + Next.js 14 static export, zero telemetry) bundling four tools in one window: Universal Downloader (15 supported sites), TikTok Checker, FPS Patcher Studio (14 patch strategies, 4 platform profiles, watch-folder auto-patching, Explorer `--quick-patch`, and a local Ed25519 credit store), and X1T Overlay (PresentMon OSD).

The repository currently sits at an architectural inflection point. Inside [`x1t-hub-rust-edition/`](file:///e:/Project/x1t-hub/x1t-hub-rust-edition/Cargo.toml), a v1.1.0 Rust workspace (`x1t-core`, `x1t-fps`, `x1t-checker`, `x1t-ud`, `x1t-cli`) replaces the Python PyInstaller sidecars (`ud-engine` and `x1t-cli`) and compiles directly into `src-tauri`. Per [`x1t-hub-rust-edition/BENCHMARK.md`](file:///e:/Project/x1t-hub/x1t-hub-rust-edition/BENCHMARK.md), it already passed 20/20 parity checks while cutting the NSIS installer by 34.7% (`92.93 MiB` down to `60.72 MiB`), reducing downloader idle RAM by 9.96x (`69.18 MB` down to `6.95 MB`), and accelerating in-process Tauri IPC by 252x to 1,591x (`fps_history`, `fps_get_settings`).

The next four minor releases and v2.0 should follow a strict sequence: consolidate the Rust core and CI pipeline first, harden updates and distribution second, connect the four isolated tabs into one creator workflow third, and enable online monetization plus macOS support last.

---

## Current Baseline & Known Gaps

| Area | Current State | Concrete Gap |
| --- | --- | --- |
| **Architecture & Packaging** | `main` has 36 modified uncommitted files (including [`src-tauri/src/platform.rs`](file:///e:/Project/x1t-hub/src-tauri/src/platform.rs) and `src/features/system/`) plus 101.0 MB of PyInstaller sidecars (`sidecars/x1t-cli/` + `sidecars/ud-engine/`), while [`x1t-hub-rust-edition/`](file:///e:/Project/x1t-hub/x1t-hub-rust-edition/Cargo.toml) sits untracked in a subdirectory. | Two diverging trees exist in the same repo; shipping builds still spawn external `x1t-cli.exe` and Python HTTP sidecars. |
| **Processing Performance** | Pure-Rust MP4 probing (`x1t_fps::prober::probe_direct`) runs in `87.3 µs` median and `direct-atom` runs in `4.54 ms` in Criterion benchmarks. | Full `fps patch` and `fps_probe` still spend ~90–120 ms per file spawning external `ffprobe.exe`, and `bxd-clean` / `direct-atom` peak at `101.43 MB` RAM on a 46.7 MB MP4 due to full-file buffering. |
| **Distribution & Reliability** | [`src-tauri/src/updates.rs`](file:///e:/Project/x1t-hub/src-tauri/src/updates.rs) queries the GitHub Releases API and links to the releases webpage. No `.github/workflows/` CI files exist. | No signed in-app auto-updater, no automated CI/release pipeline, no Windows Authenticode signing, and no single-instance lock for tray or Explorer `--quick-patch` launches. |
| **Product Cohesion** | [`src/app/page.tsx`](file:///e:/Project/x1t-hub/src/app/page.tsx) hosts Downloader, Checker, FPS Patcher, and Overlay as independent tabs. Clicking the header gear icon emits `x1t:open-settings` and switches the user to Downloader. | Zero handoff between tabs (completed downloads cannot jump straight into FPS Patcher; Checker results cannot feed back into FPS strategy selection); settings UX is coupled to the Downloader view. |
| **Monetization & Credits** | [`src-tauri/src/credits.rs`](file:///e:/Project/x1t-hub/src-tauri/src/credits.rs) and [`TopUpModal.tsx`](file:///e:/Project/x1t-hub/src/features/fps/credits/TopUpModal.tsx) implement `X1T1.<payload>.<signature>` Ed25519 key redemption, a `RedeemProvider` trait, and 30 free daily credits. | Online checkout is disconnected, `VENDOR_PUBLIC_KEY` uses a dev seed that must be rotated before commercial sales, and binding the MAC to Windows `MachineGuid` wipes purchased credits on OS reinstall. |
| **Frontend Maintainability** | UI lives in large single-file components: [`FpsTab.tsx`](file:///e:/Project/x1t-hub/src/features/fps/FpsTab.tsx) (1,483 lines), [`DownloaderApp.tsx`](file:///e:/Project/x1t-hub/src/features/downloader/DownloaderApp.tsx) (945 lines), [`CheckerTab.tsx`](file:///e:/Project/x1t-hub/src/features/checker/CheckerTab.tsx) (751 lines), [`OverlayTab.tsx`](file:///e:/Project/x1t-hub/src/features/overlay/OverlayTab.tsx) (728 lines), plus split `globals.css` and `downloader.css`. | High coupling makes UI changes and multi-tab state sharing error-prone; no automated frontend smoke tests exist. |

---

## Phased Roadmap (`v1.1` to `v2.0`)

### Phase 1 (`v1.1`): Rust Core Consolidation & CI Foundation (Weeks 1–3)

Eliminate the split codebase, capture the remaining Rust performance wins documented in `BENCHMARK.md`, and automate verification.

1. **Reconcile `main` and promote the Rust workspace:**
   - Review and commit the pending `main` work (tray integration, [`platform.rs`](file:///e:/Project/x1t-hub/src-tauri/src/platform.rs), `src/features/system/`, and `probe-and-score`).
   - Promote `x1t-hub-rust-edition/crates/*` (`x1t-core`, `x1t-fps`, `x1t-checker`, `x1t-ud`, `x1t-cli`) and the in-process `src-tauri` command wiring to the repository root.
   - Retire PyInstaller builds (`engine/`, `sidecars/ud-engine/`, `sidecars/x1t-cli/`), keeping only `ffmpeg.exe`, `ffprobe.exe`, `x1t-overlay.exe`, and `presentmon.exe` as external runtime binaries.
2. **Ship the three remaining benchmarked Rust optimizations:**
   - Bypass `ffprobe.exe` during post-patch verification on standard MP4/MOV outputs by calling `x1t_fps::prober::probe_direct` (`87.3 µs` median vs. ~100 ms subprocess spawn).
   - Replace full-file `Vec<u8>` reads in `crates/x1t-fps/src/bxd.rs` and `direct-atom` with streaming `mdat` copies (matching `zilem-mobile`, which peaked at `8.59 MB` RAM on a 46.7 MB MP4) or `memmap2` read mapping to keep peak RAM under 15 MB.
   - Switch `[profile.release]` in `Cargo.toml` from `lto = "thin"` to `lto = "fat"` for shipping builds.
3. **Establish GitHub Actions CI/CD:**
   - Add `.github/workflows/ci.yml` running `npm run typecheck`, `npm run build`, `cargo test --workspace`, and `benchmarks/parity-gate.ps1` on every pull request.
   - Add `.github/workflows/release.yml` to build tagged Windows NSIS installers reproducibly.

### Phase 2 (`v1.2`): Distribution, Auto-Updates & Resilience (Weeks 4–6)

Remove manual reinstall friction and protect against external platform breakage without compromising the local-only guarantee.

1. **In-app signed updates:** Replace the browser-link-only check in [`updates.rs`](file:///e:/Project/x1t-hub/src-tauri/src/updates.rs) with `tauri-plugin-updater` + `tauri-plugin-process` so users download, verify, and restart into new releases inside the app.
2. **Single-instance & tray handoff:** Integrate `tauri-plugin-single-instance` so launching the app again or triggering Explorer `--quick-patch` focuses or routes through the running tray instance instead of spawning competing `x1t-ud` servers.
3. **Decoupled `yt-dlp` updates:** Expose `crates/x1t-ud/src/yt_dlp_manager.rs` in the Downloader UI (installed version check + one-click extractor update) so TikTok, YouTube, Instagram, and X extractor fixes roll out independently of full Hub releases.
4. **TikTok TLS resilience:** Keep the `HttpTransport` trait in `crates/x1t-checker/src/transport.rs` backed by a swappable browser-TLS impersonation adapter (`wreq` / `rquest` or fallback binary) ready to activate if TikTok tightens JA3/JA4 enforcement beyond `reqwest` + `rustls`.
5. **Authenticode signing & local diagnostics:** Sign `x1t-hub.exe` and the NSIS installer (Azure Trusted Signing or SignPath) to clear Windows SmartScreen warnings. Write rotating local `tracing` logs and add a "Copy Diagnostics" button (redacting file paths, cookies, and license keys) while preserving zero telemetry.

### Phase 3 (`v1.3`): Connected Creator Workflows (Weeks 7–10)

Turn four standalone utilities into one pipeline for short-form video creators.

1. **Downloader -> FPS Patcher handoff:** Add a "Send to FPS Patcher" action on completed Downloader cards, plus an optional auto-queue toggle per platform or download folder.
2. **Checker <-> FPS Patcher feedback loop:** Store patched strategy and profile metadata alongside local history so users can compare pre-upload FPS readiness scores against post-upload TikTok Checker results (VQ score, HEVC tier retention, 60fps retention, bitrate).
3. **Checker -> Downloader bridge:** Add a one-click "Queue in Downloader" button inside [`CheckerTab.tsx`](file:///e:/Project/x1t-hub/src/features/checker/CheckerTab.tsx) for audio tracks and video streams.
4. **Dedicated Hub Settings view:** Decouple the top-right settings button in [`src/app/page.tsx`](file:///e:/Project/x1t-hub/src/app/page.tsx) from Downloader (`x1t:open-settings`) and move shared controls (language, theme, tray, autostart, always-on-top, update channel) alongside per-tool sections into one unified Settings drawer or view.
5. **Named Overlay profiles:** Extend [`OverlayTab.tsx`](file:///e:/Project/x1t-hub/src/features/overlay/OverlayTab.tsx) from a single `x1t-overlay.ini` file to switchable per-game profiles (e.g., competitive FPS compact bar vs. full sensor debug layout).

### Phase 4 (`v1.4`): Production Monetization & Credit Recovery (Weeks 11–14)

Operationalize the credit architecture already built in [`credits.rs`](file:///e:/Project/x1t-hub/src-tauri/src/credits.rs) and [`TopUpModal.tsx`](file:///e:/Project/x1t-hub/src/features/fps/credits/TopUpModal.tsx).

1. **Key rotation & signing service:** Rotate `VENDOR_PUBLIC_KEY` in `credits.rs` before commercial launch and isolate the Ed25519 private seed inside a minimal serverless minting endpoint.
2. **Checkout & deep-link redemption:** Connect package selection in `TopUpModal.tsx` to Stripe and PromptPay (supporting Thai creators, given `"th"` is the default language in `src/app/page.tsx`). Return signed `X1T1.<payload>.<signature>` codes via `x1thub://redeem?code=...` deep links for one-click redemption.
3. **Reinstall recovery:** Address the current `MachineGuid` MAC limitation (where reinstalling Windows resets `fps-credits.json`) by issuing a signed purchase receipt or offering email-verified license re-issuance for unused/remaining paid balances.
4. **Tier options:** Retain 30 free daily credits (1 credit manual patch, 10 credits watch-folder patch) and introduce a flat Creator/Pro pass for high-volume watch-folder workflows.

### Phase 5 (`v2.0`): Frontend Refactor & macOS Expansion (Quarter 2+)

1. **Modularize the Next.js UI:** Split `FpsTab.tsx`, `DownloaderApp.tsx`, `CheckerTab.tsx`, `OverlayTab.tsx`, and `SettingsView.tsx` into focused components and custom hooks; merge `downloader.css` tokens into `globals.css` so all tabs share one design system.
2. **Add UI smoke coverage:** Run Playwright against the Next.js static export (`out/`) with mocked `@tauri-apps/api` IPC handlers to verify tab switching, TH/EN copy, queue actions, and credit modal states in CI.
3. **Ship macOS (`universal-apple-darwin`):** Package Downloader, TikTok Checker, and FPS Patcher for macOS creators while gating Windows-only features (`OverlayTab`/PresentMon, HKCU Run autostart, and Explorer context menu) cleanly behind `#[cfg(target_os = "windows")]` and capability flags.

---

## Priority Matrix & Exit Criteria

| Phase | Target Version | Primary Outcome | Measurable Exit Criteria |
| --- | --- | --- | --- |
| **1. Rust Consolidation & CI** | `v1.1` | Single Rust-backed codebase, zero Python sidecars | `parity-gate.ps1` 20/20 pass; `fps patch` median `< 50 ms` on 15s 1080p MP4; peak RAM `< 15 MB`; installer `<= 60 MiB`; CI green on PRs |
| **2. Distribution & Resilience** | `v1.2` | Self-updating, signed, resilient desktop client | Signed NSIS + `tauri-plugin-updater` working end-to-end; single-instance Explorer `--quick-patch` verified; in-app `yt-dlp` update flow |
| **3. Connected Workflows** | `v1.3` | Unified creator pipeline across tabs | Downloader -> FPS Patcher handoff; Checker <-> FPS comparison metadata; unified Hub Settings; multi-profile Overlay |
| **4. Monetization** | `v1.4` | Live checkout and safe credit recovery | Rotated production `VENDOR_PUBLIC_KEY`; Stripe/PromptPay minting webhook + `x1thub://` redemption; reinstall recovery documented & tested |
| **5. UI Refactor & macOS** | `v2.0` | Maintainable UI & cross-platform reach | No tab component `> 400` lines; Playwright smoke suite in CI; macOS `.dmg` release for Downloader + Checker + FPS |

---

## Key Technical Risks & Mitigations

- **Branch divergence on `main` vs. `x1t-hub-rust-edition/`:** Uncommitted UX changes (`platform.rs`, tray prefs, TH/EN copy) risk getting overwritten during consolidation. *Mitigation:* Commit and tag `main` before merging `x1t-hub-rust-edition/` crates, and treat `parity-gate.ps1` as a mandatory merge gate.
- **TikTok anti-bot / TLS fingerprinting:** Switching from Python `curl_cffi` (`chrome136`) to `reqwest` + `rustls` passed live smoke tests, but TikTok can tighten JA3/JA4 enforcement without warning. *Mitigation:* Preserve the `HttpTransport` abstraction in `crates/x1t-checker/src/transport.rs` and maintain a ready browser-TLS backend swap.
- **Extractor churn on 15 video/music sites:** Bundled extractor versions break frequently when platforms change web players. *Mitigation:* Prioritize Phase 2's decoupled `yt-dlp` updater inside `x1t-ud` so users update extractors in seconds without waiting for a Hub release.
- **Credit store loss & key abuse:** Local `MachineGuid` MAC protection prevents casual file copying but penalizes legitimate Windows reinstalls, and the current `VENDOR_PUBLIC_KEY` in `credits.rs` is paired with a dev seed. *Mitigation:* Rotate keys strictly before launching payments and pair offline `X1T1` keys with an order-lookup recovery flow.
