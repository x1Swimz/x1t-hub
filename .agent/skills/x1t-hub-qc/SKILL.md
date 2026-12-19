---
name: x1t-hub-qc
description: Quality Control, bug audit, E2E verification, and performance optimization skill for X1T Hub. Triggers on x1t-hub, QC, optimize, tauri build, batch queue, watch folder, yt-dlp progress, FPS Patcher (x1t-fps, x1t-haze, x1t-bxd), X1T-Blur, TikTok Checker, X1T Overlay, FFmpeg video tools, Frame Compare, and Whisper Subtitles.
---

# X1T Hub Quality Control (`x1t-hub-qc`)

สกิลนี้ใช้ควบคุมคุณภาพ ตรวจสอบบั๊ก ตรวจ E2E และวิเคราะห์คอขวดของโปรเจกต์ `x1t-hub`

## กฎเหล็ก (Non-Negotiable Rules)

1. **ตอบกลับเป็นภาษาไทยเท่านั้น:** ใช้ภาษาไทยในการอธิบาย สรุป รายงาน และถาม-ตอบทั้งหมด **ยกเว้น** โค้ด, คำสั่ง shell, file path, symbol name, error message และศัพท์เทคนิค (เช่น `VRAM`, `Tauri IPC`, `DirectML`, `FFmpeg`, `serde`, `MutexGuard`) ให้คงไว้ตามต้นฉบับ
2. **เชื่อโค้ดจริงมากกว่าเอกสาร:** อ่านไฟล์ซอร์สโค้ดจริงและอ้างอิง `file:line` ทุกครั้ง ถ้าพบว่าเอกสารใน `references/` ไม่ตรงกับโค้ดปัจจุบัน ให้แจ้งและอัปเดต `references/` ให้ตรงกัน
3. **ไฟล์ Reference ในสกิลนี้:**
   - [architecture.md](references/architecture.md) — map จริงของ `crates/*`, `src-tauri/src/*`, `src/*`
   - [mp4-patcher.md](references/mp4-patcher.md) — สเปก `x1t-haze` และ `x1t-bxd` จากโค้ดจริง (`crates/x1t-fps`)
   - [pitfalls.md](references/pitfalls.md) — แยก **Permanent Pitfalls** กับ **Open Risks** พร้อมวันที่และ `git rev-parse --short HEAD`
   - [optimize-checklist.md](references/optimize-checklist.md) — เช็กลิสต์คอขวด Rust I/O, VRAM 8 GB, Tauri IPC throttle, FFmpeg stream copy, Next.js re-render
   - [sample-srt.txt](fixtures/sample-srt.txt) — fixture ซับไทย 2 บรรทัดสำหรับเทส path มีช่องว่าง + ภาษาไทย

---

## โหมดการทำงาน 3 โหมด (3 Operating Modes)

1. **Audit Mode (อ่านและรายงานเท่านั้น — ห้ามแก้ไฟล์):**
   - สแกนโค้ดจริง + ตรวจ `git status` + รัน `.\scripts\qc.ps1` (ไม่แก้โค้ดหรือ config)
   - รายงานแยกความรุนแรง `P0`–`P3` พร้อม `file:line`
2. **Fix Mode (เสนอแผนก่อนแก้เสมอ):**
   - เสนอแผนก่อนแก้: แยก **🎯 ต้องแก้**, **🔧 ควรปรับ**, **🚫 ห้ามแตะ** พร้อมไฟล์/บรรทัดและวิธีตรวจ
   - รอผู้ใช้ยืนยันก่อนแก้ไขไฟล์ (เว้นแต่ผู้ใช้สั่งแก้ทันที)
   - หลังแก้ให้รัน `.\scripts\qc.ps1` ยืนยันผล และปิดท้าย 1–2 บรรทัดว่าข้ามอะไรและมี residual risk ใด
3. **Optimize Mode (วิเคราะห์คอขวด + จัดลำดับ Impact / Effort):**
   - ตรวจ 5 ด้านตาม [optimize-checklist.md](references/optimize-checklist.md): Rust I/O, VRAM 8 GB, Tauri IPC throttle, FFmpeg stream copy, Next.js re-render
   - จัดลำดับในตาราง **Impact / Effort Matrix** (ทำ **High Impact + Low Effort** ก่อน)

---

## ขอบเขตห้ามแตะ (Do Not Touch)

ห้ามแก้ไข ลบ หรือ commit ไฟล์/โฟลเดอร์เหล่านี้โดยเด็ดขาด:
- `target/` และ `src-tauri/target/`
- `release/*.exe`
- Signing keys: `TAURI_SIGNING_PRIVATE_KEY`, `*.key`
- `.cargo/config.toml`

---

## Prerequisites Check

ก่อนรัน QC/E2E ที่ต้องพึ่ง binary ภายนอก ให้ตรวจว่ามีเครื่องมือเหล่านี้พร้อม:
- `ffmpeg` / `ffprobe` (`sidecars/bin/` หรือ `PATH`)
- `yt-dlp` (`~/.x1t-hub` managed bin, `sidecars/bin/`, หรือ `PATH`)
- `nvidia-smi` (สำหรับ GPU stats & VRAM monitoring)
- `whisper-cli` (ใน `~/.x1t-hub/whisper/` หรือ `PATH` สำหรับงาน subtitle)
- `vspipe` (เฉพาะเมื่อใช้ VapourSynth engine ใน X1T-Blur)

---

## Automated Gate & E2E Matrix

### Automated Gate (`scripts/qc.ps1`)
- QC มาตรฐาน: `.\scripts\qc.ps1` (auto-detect `rc.exe`, `cargo fmt --check`, `tsc --noEmit`, `npm run build`, `cargo clippy`, `cargo test` ทั้ง workspace และ `src-tauri`)
- ข้าม fmt ชั่วคราว: `.\scripts\qc.ps1 -SkipFmt`
- Build Installer: `.\scripts\qc.ps1 -Build` (kill `x1t-hub.exe` แล้วรัน `npm run tauri build`)

### E2E Verification Matrix (`[AUTO]` / `[MANUAL]`)

| หัวข้อ | ประเภท | เกณฑ์ผ่านที่วัดได้ (Acceptance Criteria) |
| :--- | :--- | :--- |
| Rust Unit + Integration + Tauri Tests | `[AUTO]` | `.\scripts\qc.ps1` ผ่านทั้ง workspace (`83+`) และ `src-tauri` (`59+`) |
| TypeScript & Static Export | `[AUTO]` | `npx tsc --noEmit` และ `npm run build` (`out/`) exit code `0` |
| FPS Patcher (`x1t-haze` / `x1t-bxd`) | `[AUTO]` / `[MANUAL]` | Output MP4 ผ่าน `verifier` (`moov`/`mdat` valid, mdat video samples ไม่เสียหาย) |
| Loudness Normalization (`JobKind::Loudness`) | `[MANUAL]` | วัด integrated loudness ด้วย `ffprobe`/`ffmpeg ebur128` ได้ `-14.0 LUFS +/- 1.0` |
| Trim / Split (`JobKind::Trim`) | `[MANUAL]` | ความยาว output ตรงช่วงที่กำหนดภายใน `+/- 0.5s` |
| Reframe 9:16 (`JobKind::Reframe`) | `[MANUAL]` | ความละเอียด output เป็น `1080x1920` พร้อม audio stream ครบ |
| Whisper Subtitles (Thai + Space Path) | `[MANUAL]` | ใช้ [sample-srt.txt](fixtures/sample-srt.txt) บน path ที่มีช่องว่าง + ภาษาไทย: burn-in ผ่านโดย FFmpeg ไม่ error escape |
| X1T-Blur + Batch Queue + Frame Compare + Watch Folder | `[MANUAL]` | Progress bar ใน `BlurTab` และ `BatchQueueDrawer` อัปเดต, cancel คืน temp (`TempTracker`), ไม่มี orphan `ffmpeg`/`vspipe` |
| TikTok Checker + `yt-dlp` Download + X1T Overlay | `[MANUAL]` | `CheckerTab` inspect URL ได้, `x1t-ud` SSE stream progress, `OverlayTab` start/stop + profile switch ทำงาน |

---

## New Feature Checklist (เช็กลิสต์ก่อนเพิ่มฟีเจอร์ใหม่)

1. Register command ใน `tauri::generate_handler![...]` (`src-tauri/src/lib.rs`)
2. TypeScript types ฝั่ง `src/` ต้องตรงกับ `serde` struct/enum ใน Rust (ชื่อ field, `rename_all`, optional `null`/`undefined`)
3. Command ที่ทำงานหนักหรือ blocking I/O/subprocess ต้องเป็น `async` และห่อด้วย `tauri::async_runtime::spawn_blocking`
4. ต้อง drop `MutexGuard` ทุกตัวก่อนเรียก `watch`, callback, `app.emit(...)`, หรือ `enqueue` เพื่อกัน deadlock
5. ไฟล์ชั่วคราวทุกไฟล์ใน batch/workflow ต้องลงทะเบียนกับ `TempTracker` (`batch_queue.rs`)
6. เพิ่ม unit test อย่างน้อย 1 เคสสำหรับ logic ใหม่ที่ไม่ trivial

---

## UI Rules (Crimson Gamer)

- **Accent Palette:** `#c8283f` (`--accent`) และ `#e5384f` (hover/highlight)
- **Typography:** ใช้ฟอนต์ `Inter` (`InterVariable.woff2`) พร้อม fallback ภาษาไทย (`Noto Sans Thai`, `Leelawadee UI`, `Segoe UI`) และ `font-variant-numeric: tabular-nums` สำหรับตัวเลข/progress/timer

---

## Report Format (ภาษาไทยเท่านั้น)

```markdown
### สรุปผล QC / Audit / Optimize
- **Automated Gate (`.\scripts\qc.ps1`):** [PASS/FAIL พร้อมสรุปแต่ละ step]
- **ข้อค้นพบ (เรียงตาม P0–P3 หรือ Impact/Effort):**
  - **[P1 / High Impact - Low Effort]** `path/to/file:line` — สาเหตุ, ผลกระทบ, แนวทางแก้
- **ขอบเขต (กรณี Fix Mode):**
  - 🎯 ต้องแก้ / 🔧 ควรปรับ / 🚫 ห้ามแตะ
- **หมายเหตุปิดท้าย:** สิ่งที่จงใจข้ามหรือยังไม่ได้ทดสอบ + residual risk
```
