---
trigger: always_on
---

After completing any Rust/Tauri or Next.js bug fix or feature change in X1T Hub, follow the `dev-verify-and-build` skill: run `.\scripts\qc.ps1`, launch `npm run tauri dev` with a 1–3 item verification checklist, and wait for user approval before running `.\scripts\qc.ps1 -Build` (unless the user explicitly asks to skip dev verification and rebuild immediately).
