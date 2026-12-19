# X1T Hub Optimize Checklist & Impact/Effort Matrix

ใช้เช็กลิสต์นี้ใน **Optimize Mode** เพื่อตรวจคอขวดทั้ง 5 ด้าน แล้วจัดลำดับความสำคัญตาม **Impact / Effort**

---

## เกณฑ์การจัดลำดับ (Impact / Effort Rubric)

- **Impact:**
  - **High:** ลด render time, VRAM/RAM spike, IPC stutter, หรือ memory leak อย่างมีนัยสำคัญ (>15% หรือแก้ปัญหา OOM/กระตุกที่ผู้ใช้เห็นชัด)
  - **Medium:** ลด CPU/process overhead, allocation churn, หรือขนาด bundle ในระดับปานกลาง
  - **Low:** micro-optimization หรือ refactor เพื่อความสะอาดที่ได้ผลด้านเวลาเล็กน้อย
- **Effort:**
  - **Low:** แก้ในไฟล์เดียว–2 ไฟล์ (<50 บรรทัด) ไม่เปลี่ยน public API / architecture
  - **Medium:** ปรับ buffer pooling, caching lifecycle, หรือ split component หลายจุด
  - **High:** เปลี่ยน pipeline architecture, GPU zero-copy / `IoBinding`, หรือ streaming MP4 muxer ใหม่

**ลำดับความสำคัญแนะนำ:**
1. **Quick Wins (High Impact / Low Effort)** — ทำก่อน
2. **Strategic Bets (High Impact / Medium–High Effort)** — ทำถัดไปเมื่อมีผล benchmark ยืนยัน
3. **Incremental Cleanups (Medium Impact / Low Effort)** — เก็บงานระหว่างทาง

---

## เช็กลิสต์ 5 แกนหลัก

### 1. Rust I/O (`crates/x1t-fps`, `crates/x1t-blur`, `crates/x1t-ud`)
- [ ] **Buffer Recycling ใน `WindowState` (`crates/x1t-blur/src/pipeline.rs:63,98-104`):** นำ `Vec<u8>` ที่ `pop_front()` กลับมาเก็บใน pool แทน `vec![0u8; frame_bytes]` ทุกเฟรม
- [ ] **ลด Clone ใน `interp_cache` (`crates/x1t-blur/src/pipeline.rs:270`):** ตรวจว่า `interp_cache` จำเป็นต้องเก็บทุก subframe ที่ `f32` หรือสลับ swap buffer จาก pool / เก็บเฉพาะเมื่อมี shutter overlap ข้าม output frame จริง
- [ ] **Tokio Runtime Reuse (`crates/x1t-fps/src/ffmpeg.rs:121-149`):** หลีกเลี่ยงการสร้าง `tokio::runtime::Builder::new_current_thread()` + helper thread ซ้ำใน `run_on_tokio` ทุกครั้งที่เรียก `locate_ffmpeg` / `get_version`
- [ ] **MP4 Box Memory Usage (`crates/x1t-fps/src/bxd.rs:90-97`, `mp4.rs`):** ตรวจขนาด box ที่อ่านเข้า RAM (`moov` vs `mdat`) และขนาด buffer copy (`CHUNK_SIZE = 1MB`)

### 2. VRAM & Inference (เป้า: ควบคุมให้อยู่ในงบ VRAM 8 GB) (`crates/x1t-blur/src/rife.rs`, `src-tauri/src/blur_tools.rs`)
- [ ] **Session Caching ข้าม Batch Jobs (`src-tauri/src/blur_tools.rs:1891-1901`):** แคช `OrtRifeInterpolator` (key ด้วย `(model_path, backend, gpu_index, fp16, ensemble)`) แทนการสร้าง/drop ORT session ใหม่ทุกคลิปใน `BatchQueueManager`
- [ ] **Reuse Previous Frame Tensor (`crates/x1t-blur/src/rife.rs:700-702,769-770`):** เมื่อเลื่อนคู่เฟรม `(k, k+1)` → `(k+1, k+2)` `img1` เดิมคือ `img0` ใหม่ ลดการแปลง RGB24→NCHW `f16`/`f32` + padding ลงครึ่งหนึ่ง
- [ ] **ORT `IoBinding` & 8 GB VRAM Ceiling (`crates/x1t-blur/src/rife.rs:709-835`):** ลดการ copy tensor ไปกลับ CPU-GPU ทุก subframe และบังคับ/แนะนำ `rife_fp16 = true` + `rife_scale = 0.5` สำหรับคลิป >= 1440p/4K เพื่อไม่ให้ทะลุ VRAM 8 GB
- [ ] **Verify DirectML Constraints:** คง `with_memory_pattern(false)` และ `with_parallel_execution(false)` (`rife.rs:556-560`) ไว้เสมอเมื่อแตะ session builder

### 3. Tauri IPC (`src-tauri/src/*`, `src/lib/tauri.ts`, `src/features/*`)
- [ ] **Throttle Progress Events (`src-tauri/src/blur_tools.rs:940-966,1980-1990`):** จำกัดอัตราการ `app.emit("x1t:blur-progress", ...)` เช่น ทุก ~100ms หรือเมื่อ percent เปลี่ยน >= 0.5% (รวมถึง sync ชื่อ event ใน `BatchQueueDrawer.tsx:206`)
- [ ] **ลด Overhead `poll_gpu_stats` (`src-tauri/src/batch_queue.rs:291-308,460-472`):** หยุด spawn `nvidia-smi.exe` ซ้ำถ้าไม่มี NVIDIA GPU (ตรวจครั้งเดียวหรือ backoff) หรือลดความถี่ลงเมื่อ UI drawer ปิดอยู่
- [ ] **หลีกเลี่ยง Base64 Payload ขนาดใหญ่ผ่าน IPC (`src-tauri/src/workflow.rs:531-532`, `src/features/hub/FrameCompareModal.tsx:42`):** ส่ง path ชั่วคราวผ่าน Tauri asset protocol หรือบีบอัด/resize preview frame แทนส่ง raw PNG base64 สองภาพผ่าน JSON IPC
- [ ] **Event Delta vs Full Snapshot (`src-tauri/src/batch_queue.rs:385,533`):** หากคิวยาวมาก ควรตรวจขนาด `Vec<BatchJob>` ที่ emit ซ้ำๆ

### 4. FFmpeg & Stream Copy (`crates/x1t-blur/src/pipe_io.rs`, `crates/x1t-fps/src/ffmpeg.rs`, `src-tauri/src/video_tools.rs`)
- [ ] **Stream Copy (`-c copy` / `-c:v copy` / `-c:a copy`) ทุกครั้งที่ไม่ต้อง re-encode:** ตรวจ `build_trim_args` (`video_tools.rs:231-232`), `build_loudnorm_pass2_args` (`video_tools.rs:193-194`), และ `build_reframe_args` (`video_tools.rs:270-271`) ให้คง stream copy ไว้เสมอ
- [ ] **ลดการ Probe ซ้ำ (`src-tauri/src/blur_tools.rs:2119`, `video_tools.rs:372,397`):** cache หรือ reuse probe metadata ใน chained workflow (`workflow.rs`) แทนการ spawn `ffprobe` หลายรอบต่อไฟล์เดียว
- [ ] **Pipe Buffer & Pixel Format (`crates/x1t-blur/src/pipe_io.rs:131,302`):** `BufReader`/`BufWriter` ใช้ `width * height * 3 * 2` (~12MB ที่ 1080p) — ตรวจ backpressure ระหว่าง decode/inference/encode thread (ปัจจุบัน decode+inference+encode ทำงาน synchronous ใน thread เดียวใน `pipeline.rs`, ไม่มี dedicated reader/writer thread ทำให้ GPU รอ pipe I/O)
- [ ] **Reframe / Subtitle Hardware Encode (`src-tauri/src/video_tools.rs:264-269`):** `build_reframe_args` hardcode `libx264 -preset veryfast` ไม่ใช้ hardware encoder (`h264_nvenc`/`amf`/`qsv`) ตาม settings ที่มีใน `x1t-blur`

### 5. Next.js Frontend (`src/*`, `next.config.mjs`)
- [ ] **Isolate High-Frequency Progress State (`src/features/blur/BlurTab.tsx`, `src/app/page.tsx`):** แยก progress bar / GPU badge เป็น component ย่อย เพื่อไม่ให้การอัปเดต progress re-render ฟอร์ม settings ขนาดใหญ่ (~2,659 บรรทัด)
- [ ] **Lazy / Conditional Tab Mounting (`src/app/page.tsx:111-117`):** `visited` mount tab ค้างไว้ถาวรหลังเปิดครั้งแรก (`BlurTab`, `FpsTab`, `CheckerTab`, `OverlayTab`) — ตรวจ memory footprint และ event listeners ที่ยังทำงานอยู่เมื่อสลับออกนอก tab
- [ ] **Clean Up Global Listeners:** ตรวจให้แน่ใจว่าทุก `listen(...)` ใน `useEffect` มี cleanup function ที่รองรับกรณี unmount ก่อน promise resolve (เช่น pattern `alive` flag ใน `BatchQueueDrawer.tsx:173-218`)
