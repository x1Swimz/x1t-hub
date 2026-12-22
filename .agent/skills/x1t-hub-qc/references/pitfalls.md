# X1T Hub Pitfalls & Open Risks

> **Last Verified:** `2026-12-15` | **Latest Commit:** `ba6c9b0` (`release: v1.7.0 (x1t-bxd dual-audio container and x1t-blur)`)
> *(หมายเหตุ: working tree มีไฟล์แก้ไขค้างอยู่จาก session ปัจจุบัน — แก้ Watch Folder clean shutdown + skip `_x1tblur`/`x1t_`/temp, ผูก `x1t_svfi_*.ini` เข้า `TempTracker`, และย้าย `burn_srt_into_video` เข้า `BatchQueueManager` แล้ว)*

---

## 1. Permanent Pitfalls (ข้อควรระวังถาวรของสถาปัตยกรรมและ Toolchain)

1. **`src-tauri` ถูก `exclude` ออกจาก Root Workspace (`Cargo.toml:11`)**
   - การรัน `cargo fmt --check`, `cargo clippy --workspace`, หรือ `cargo test --workspace` ที่ root **จะไม่ตรวจ `src-tauri`**
   - ต้องรันคำสั่งแยกกับ `--manifest-path src-tauri/Cargo.toml` เสมอ (รวมไว้ใน `scripts/qc.ps1` แล้ว)

2. **`rc.exe` ไม่อยู่ใน `PATH` มาตรฐานบน Windows**
   - `tauri-build` / `winres` ต้องการ `rc.exe` (Windows SDK) เพื่อ compile resources ของ `x1t-hub.exe`
   - หากไม่เพิ่ม `C:\Program Files (x86)\Windows Kits\10\bin\<version>\x64` เข้า `$env:PATH` ก่อน `cargo` / `tauri build` จะ build ล้มเหลว

3. **`x1t-hub.exe` File Lock ระหว่าง `npm run tauri build`**
   - ถ้า `x1t-hub.exe` เปิดค้างอยู่ (หรือซ่อนอยู่ใน system tray จาก `close_to_tray`) linker จะเขียนทับ binary ไม่ได้ (`Access is denied`)
   - ต้อง kill `x1t-hub.exe` ก่อนสั่ง `tauri build` เสมอ

4. **`x1t-blur` กับ Feature Flag `native-ort` (`src-tauri/Cargo.toml:16,30-31`)**
   - Desktop build เปิด `native-ort` ส่วน mobile (`android`/`ios`) ปิดไว้
   - `OrtRifeInterpolator` อยู่ภายใต้ `#[cfg(feature = "native-ort")]` (`crates/x1t-blur/src/rife.rs:867`) ดังนั้นถ้าแก้ code ใน `rife.rs` หรือ `blur_tools.rs` ต้องตรวจทั้งกรณีมีและไม่มี `native-ort` (และ `cfg(target_os = "android"/"ios")`)

5. **Tauri Static Export (`next.config.mjs:3-6`)**
   - Next.js build เป็น static export (`output: "export"`, `images.unoptimized: true`) ห้ามใช้ฟีเจอร์ที่ต้องพึ่ง Node.js SSR runtime (`headers()`, server actions, API routes ใน `src/app/api`) เพราะ `frontendDist` คือโฟลเดอร์ `out/`

6. **Child Process Cleanup บน Windows (`crates/x1t-core/src/win_job.rs`, `src-tauri/src/blur_tools.rs`)**
   - Process ลูก (`ffmpeg`, `ffprobe`, `yt-dlp`, `vspipe`) ต้องตั้ง `CREATE_NO_WINDOW` (`0x0800_0000`) และผูกกับ `ChildJob` หรือ register PID ใน `BlurJobManager` เพื่อให้ปิด/ยกเลิกได้ครบทั้ง process tree ไม่ค้างเป็น orphan

7. **DirectML Session Options (`crates/x1t-blur/src/rife.rs:555-561`)**
   - เมื่อรันบน DirectML (`ort_dml`) ห้ามเปิด `with_memory_pattern(true)` หรือ `with_parallel_execution(true)` มิฉะนั้น DirectML มัก crash หรือ alloc ผิดพลาด

8. **`src-tauri` ต้องการโฟลเดอร์ `out/` ก่อนคอมไพล์ (`src-tauri/src/lib.rs:193`, `src-tauri/tauri.conf.json:7`)**
   - Macro `tauri::generate_context!()` จะ panic ทันทีถ้า `frontendDist` (`../out`) ยังไม่มีอยู่
   - ดังนั้นต้องรัน `npm run build` (`next build`) ก่อน `cargo clippy --manifest-path src-tauri/Cargo.toml` หรือ `cargo test --manifest-path src-tauri/Cargo.toml` เสมอ (จัดลำดับไว้ใน `scripts/qc.ps1` แล้ว)

---

## 2. Open Risks (ความเสี่ยงที่พบในโค้ดปัจจุบัน — ต้องติดตาม/แก้ไข)

1. **[Resolved - Release] Updater `pubkey` กำหนดค่าแล้วและชี้ GitHub Releases (`src-tauri/tauri.conf.json:48-55`)**
   - **สถานะปัจจุบัน:** `plugins.updater.pubkey` ใช้ minisign public key จริง (`40FA035E50E7AF12`) และ `endpoints[0]` ชี้ `https://github.com/x1Swimz/x1t-hub/releases/latest/download/latest.json` (`bundle.createUpdaterArtifacts: true`)
   - **ข้อควรระวัง:** ต้องตั้ง `TAURI_SIGNING_PRIVATE_KEY` ที่จับคู่กับ key `40FA035E50E7AF12` ตอน build/CI เพื่อสร้าง `.exe.sig` และ `latest.json` (หากไม่ได้ตั้ง จะข้ามการเซ็น updater artifact)

2. **[P1 - Memory/RAM] `interp_cache` Clone Buffer `f32` ขนาดเต็มเฟรมทุก Subframe (`crates/x1t-blur/src/pipeline.rs:270`)**
   - **จุดที่พบ:** `interp_cache.insert(key, interp_scratch.clone())` และ `WindowState::ensure_loaded` (`pipeline.rs:63`) alloc `vec![0u8; frame_bytes]` ใหม่ทุกเฟรม
   - **ผลกระทบ:** สำหรับ 1080p เฟรม `f32` 1 ใบใช้ ~24.9 MB; การ clone ลง cache และ alloc ซ้ำเพิ่ม memory churn และ bandwidth overhead สูง

3. **[P2 - VRAM / Session Lifecycle] สร้างและทำลาย `OrtRifeInterpolator` ใหม่ทุก Job (`src-tauri/src/blur_tools.rs:1891-1901`)**
   - **จุดที่พบ:** ทุกรอบ `render_native_pipeline` สร้าง `OrtRifeInterpolator::new(...)` (โหลด `.onnx`, init Execution Provider, จอง VRAM) แล้ว drop ทิ้งเมื่อจบคลิปเดียว
   - **ผลกระทบ:** Batch render หลายคลิปติดต่อกันเสียเวลาโหลด/compile graph (โดยเฉพาะ TensorRT/DirectML) และ fragment VRAM ซ้ำๆ

4. **[P2 - Process Spawn / IPC] `poll_gpu_stats` Spawn `nvidia-smi.exe` ทุก ~2 วินาที (`src-tauri/src/batch_queue.rs:291-308,460-472`)**
   - **จุดที่พบ:** สร้าง process `nvidia-smi` ใหม่ตลอดเวลาที่มี job รันอยู่ และ emit `Vec<BatchJob>` ทั้งก้อนทุกครั้งที่ state เปลี่ยน (`batch_queue.rs:385,405,417,426,448,533`)
   - **ผลกระทบ:** เปลือง overhead การสร้าง process บน Windows และ serialize queue array ทั้งก้อนข้าม IPC

5. **[P2 - Frontend Maintainability] Component ขนาดใหญ่ (`src/features/blur/BlurTab.tsx` ~2,659 บรรทัด)**
   - **จุดที่พบ:** State จำนวนมากและ event listener อยู่รวมในไฟล์เดียว
   - **ผลกระทบ:** Progress update เพียงค่าเดียวอาจ trigger re-render ทั้งฟอร์มและรายการ preset
