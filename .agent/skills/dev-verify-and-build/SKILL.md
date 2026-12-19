---
name: dev-verify-and-build
description: Enforce a 3-stage verification gate for X1T Hub code changes: run scripts/qc.ps1, launch npm run tauri dev for manual smoke testing, and run scripts/qc.ps1 -Build + obsidian-update-graph only after user approval.
---

# Dev Verify & Build (`dev-verify-and-build`)

Enforce a 3-stage verification gate for Rust/Tauri and Next.js changes in **X1T Hub**.

## Stage 1 — Automated Gate (Fast Pre-Check)

- After finishing code changes, run `.\scripts\qc.ps1` (**without** `-Build`) to verify `cargo fmt`, `clippy`, `cargo test`, `tsc --noEmit`, and `next build`.
- If any gate fails, fix it and re-run `.\scripts\qc.ps1` until exit code is `0`.
- Never launch the dev app or run a release build on failing tests.

## Stage 2 — Live Dev App Launch & Manual Verify (Default Pause Point)

- Stop any running `x1t-hub.exe` process first so there are no port or file locks.
- Launch `npm run tauri dev` in the background/terminal so the desktop app opens live for testing.
- Present a concise **Manual Smoke-Test Checklist (1–3 steps)** tailored to the change (exact tab/shortcut to open, input to test, and expected behavior/metric).
- **STOP and wait for user confirmation.** Do not run `.\scripts\qc.ps1 -Build` automatically unless the user passed an explicit upfront override (`"rebuild เลย"`, `"skip dev"`, or `"build now"`).

## Stage 3 — Release Rebuild & Graph Update (On User Approval)

Once the user confirms (`"ผ่าน"`, `"ok"`, `"rebuild เลย"`, `"build"`):

1. Cleanly terminate running `npm run tauri dev`, Next.js dev server, and `x1t-hub.exe` processes so Windows file locks (`os error 5`) do not break the build.
2. Run `.\scripts\qc.ps1 -Build` and verify exit code `0`.
3. Report the generated installer/binary path, file size, and version.
4. Invoke the **`obsidian-update-graph`** skill to record the verified change/release in `update.md` and `docs/obsidian-graph/`.

## Guardrails & Do Not Touch

- Never modify `.cargo/config.toml`, signing keys (`*.key`), or commit binaries in `target/`, `src-tauri/target/`, or `release/`.
- If the user says `"skip dev"` or `"rebuild เลย"` upfront, skip Stage 2 and go straight from Stage 1 to Stage 3.
- Do not trigger this workflow for read-only audits, documentation-only edits, or planning phases.
