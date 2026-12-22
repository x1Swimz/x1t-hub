---
tags: [type/update, status/done]
date: 2026-12-20
scope: remove-fps-credits
---

# Remove FPS Patcher Credits System

Back to [[update]].

## Summary

Removed the local FPS Patcher credit system, Top-Up UI, license key redemption, and balance gating across the frontend, Tauri backend, Cargo dependencies, helper script, and README so manual and watch-folder patches run without limits.

## Architectural & Behavioral Changes

- Dropped `CreditService` state management and the `fps_credit_status`, `fps_credit_packages`, and `fps_credit_redeem` IPC commands.
- Removed credit reservation, refund, and `credits` payload injection from `fps_patch` and the watch-folder patch loop.
- Removed `CreditBadge`, `TopUpModal`, `useCredits`, `next/dynamic` import, `NO_CREDITS` handling, and TH/EN `noCredits` copy from [[FpsTab]].
- Removed `sha2` and `ed25519-compact` from `src-tauri/Cargo.toml` (retained `chrono` for `overlay_profiles.rs` and `base64` for `workflow.rs`).
- Removed the FPS credits section from `README.md` and generated EN/TH 1920x1080 infographics matching `brandkit/brand-lock.json` (with the Thai `.compare` flex overflow fixed via `flex: 1 0 auto`).

## Files Changed

- **Deleted:** `src-tauri/src/credits.rs`, `src/features/fps/credits/CreditBadge.tsx`, `src/features/fps/credits/TopUpModal.tsx`, `src/features/fps/credits/types.ts`, `src/features/fps/credits/useCredits.ts`, `scripts/mint-credit-code.mjs`
- **Modified:** `src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/fps_tools.rs`, `src-tauri/Cargo.toml`, `src/features/fps/FpsTab.tsx`, `README.md`
- **Added (brandkit):** `brandkit/x1t-fps-no-credits-infographic.html`, `brandkit/x1t-fps-no-credits-infographic.png`, `brandkit/x1t-fps-no-credits-infographic-th.html`, `brandkit/x1t-fps-no-credits-infographic-th.png`

## Verification & Build

- `git grep -i -n -E "credit|top.?up|NO_CREDITS|fps_credit_" -- src src-tauri crates scripts` returned 0 matches.
- `.\scripts\qc.ps1 -Build`: all 8 QC gates passed (`cargo fmt`, `tsc --noEmit`, `next build`, `cargo clippy`, `cargo test` — `106` workspace tests with `1` ignored + `55` `src-tauri` tests, `0` failed).
- Built `src-tauri/target/release/bundle/nsis/X1T Hub_2.0.0_x64-setup.exe` (`58.87 MiB`, `61,729,345` B) and `src-tauri/target/release/x1t-hub.exe` (`9.59 MiB`, `10,059,264` B).
- `tauri build` exited `1` only at updater `.sig` signing (`TAURI_SIGNING_PRIVATE_KEY` unset).

## Related Modules

- [[FpsTab]]
- [[x1t-fps]]
