# MP4 Container Patcher Spec (`x1t-haze` & `x1t-bxd`)

สเปกนี้อ้างอิงจากโค้ดจริงใน `crates/x1t-fps/src/zilem.rs`, `crates/x1t-fps/src/bxd.rs`, และ `crates/x1t-fps/src/patcher.rs`

---

## 1. `x1t-haze` (`crates/x1t-fps/src/strategies.rs`, `patcher.rs`, `zilem.rs`)

- **Pipeline:** 2-stage (`direct: false`, default preset)
  - Stage 1: FFmpeg 2-pass software `libx264` ABR (`build_haze_pass_ffmpeg_args` ใน `strategies.rs`): `-preset faster -b:v 16617k -pass 1/-pass 2 -passlogfile <unique_temp_prefix>` (ไม่มี `-crf`/`-maxrate`/`-bufsize` VBV cap), `-profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -keyint_min 25 -sc_threshold 40 -bf 3 -r 60 -fps_mode cfr`, รักษาความละเอียดต้นฉบับแบบเลขคู่ + `setsar=1`, Rec.709 `bt709` x3 + `tv` (แปลง `pc -> tv` อัตโนมัติ พร้อม `ffprobe` fallback เมื่อไฟล์ต้นฉบับไม่มี `colr` box), Pass 1 ใช้ `-an -f null <NUL|/dev/null>`, Pass 2 ใช้ `-bsf:v filter_units=remove_types=6` (strip NAL 6 SEI), `-c:a aac -b:a 164k -ar 48000 -ac 2` (ไม่มี `loudnorm`), `-movflags +faststart`
  - 2-pass log cleanup: `PassLogGuard` (`patcher.rs`) สร้าง unique prefix ต่อ job ใน `std::env::temp_dir()` และลบ `<prefix>-0.log`, `<prefix>-0.log.mbtree`, และไฟล์ `.temp` เสมอเมื่อจบ/error/cancel (และลงทะเบียนกับ `TempTracker` ผ่าน `on_temp`)
  - Stage 2: Patch ผ่าน `build_haze` (`zilem.rs`): สร้างคอนเทนเนอร์ faststart single-mdat + clean audio tail (ไม่เขียน `TAIL_FRAME` / ไม่มี `mdat #2` `SL+SR` / ไม่มี EOF `moov`)
  - Progress mapping: Pass 1 (`0–45%`), check cancel ระหว่าง Pass 1 และ Pass 2, Pass 2 (`45–95%`), container stage (`95–100%`)
  - ฟังก์ชัน `build_haze_nvenc_ffmpeg_args` ใน `strategies.rs` ยังคงอยู่เป็น helper แต่ไม่ถูกเรียกใน `patch()` แล้ว
  - ส่วน `zilem` (`direct: true`, label `"X1T Zilem"`, primary box) ยังคง patch ตรงผ่าน `build_zilem(..., ZilemVariant::V1, ...)` โดยไม่เข้ารหัสใหม่ และ `zilem-mobile` (`ZilemVariant::Tail`) อยู่ใน dropdown `EXTRA_STRATEGIES`
- **Tag / Constant:**
  - `HAZE_TAG = "X1T Hub | x1t-haze"` (`zilem.rs:16`)
  - `COPY_CHUNK = 1024 * 1024` (1 MB streaming buffer, `zilem.rs:32`)
  - `TAIL_FRAME` / `TAIL_REPLACED_SAMPLES = 4` (`zilem.rs:25-28`) ยังเก็บไว้สำหรับ `zilem-mobile` (`ZilemVariant::Tail`) เท่านั้น
- **เงื่อนไขอินพุต (`build_haze`, `zilem.rs`):**
  - ปฏิเสธการเขียนทับไฟล์ต้นฉบับ (`canonicalize(src) == canonicalize(out)`)
  - ต้องมี `mdat` box เพียง 1 ก้อน (`mdats.len() == 1`)
  - ต้องมีทั้ง video track (`vide`) และ audio track (`soun`, AAC-LC 48 kHz stereo)
- **โครงสร้าง Output Layout (`zilem.rs`):**
  - บังคับ top-level layout เป็น `ftyp -> moov -> free (8 bytes) -> mdat` (faststart single-mdat)
  - Rescale movie timescale ใน `moov` เป็น `1000` (`rescale_movie_timescale(&mut moov, 1000)`)
  - ลบ `btrt` box ออกจาก `stsd` ของทั้ง `vide` และ `soun`
  - ลบ `udta` เดิม แล้วใส่ metadata ของ Haze (`build_haze_metadata(tag)`)
  - คำนวณ offset shift (`delta = new_mdat_data_offset - src_mdat_data_offset`) วน converge สูงสุด 4 รอบ แล้วเขียน `stco`/`co64` ใหม่
  - Copy payload จาก `src_mdat` แบบ streaming ทีละ 1 MB (เช็ก `AtomicBool` cancel ทุก chunk) โดยไม่แก้ไข sample วิดีโอหรือเสียง
- **การตรวจยืนยัน (`verify_haze_output`, `zilem.rs`):**
  - ตรวจ top-level box types ต้องตรง `[ftyp, moov, free, mdat]`
  - `free` box ต้องขนาด `8` bytes
  - `mdat` payload length ต้องเท่ากับต้นฉบับ
  - `mvhd` timescale ต้องเท่ากับ `1000`, `meta/hdlr` zeroed, `©too` ตรง `tag`, ไม่มี `btrt`
  - ตรวจขนาด audio tail 4 sample ท้ายและ bytes ท้ายสุดของ `mdat` (สูงสุด `65,536` bytes) ต้องตรงกับต้นฉบับ 100%

---

## 2. `x1t-bxd` (`crates/x1t-fps/src/bxd.rs`)

- **ฟังก์ชันหลัก:** `execute_x1t_bxd` (`bxd.rs:1260-1499`) — **Dual-Audio Append Container (non-faststart)**
- **Constants (`bxd.rs:21-26`):**
  - `SILENT_AAC_FRAME: [u8; 6] = [0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c]`
  - `SILENT_AAC_FRAME_COUNT = 17` (รวม `102` bytes payload + `8` bytes header = `110` bytes `mdat2` box)
  - `SILENT_AAC_SAMPLE_DURATION = 1024`
  - `CHUNK_SIZE = 1024 * 1024` (1 MB)
- **เงื่อนไขอินพุต (`bxd.rs:1275-1297`):**
  - Reject fragmented MP4 ที่มี top-level box `moof`
  - ต้องมี `moov` และ `mdat` และต้องมี video track (`vide`)
  - เก็บ `orig_mdat_sample = sample_file_mdat_hashes(...)` ก่อนแก้ เพื่อตรวจความสมบูรณ์ของ payload หลังเขียนเสร็จ
- **กลไกการ Patch (`bxd.rs:1348-1465`):**
  - สร้าง `mdat2_box` บรรจุ silent AAC 17 เฟรม ต่อท้ายไฟล์ต้นฉบับ (`mdat2_payload_offset = src_len + 8`)
  - ถ้ามี audio track (`soun`):
    - เพิ่มจำนวน sample ของ silent AAC (`add_samples = 17 * 1024 = 17408`) ลงใน `mdhd`/`tkhd`/`elst`
    - สร้าง audio track 2 ชุด (`a1` ใช้ track ID เดิม และ `a2` ใช้ `dup_track_id = max_track_id + 1`) ชี้ sample ที่ต่อท้ายไปยัง `mdat2_payload_offset`
  - ถ้าเป็น video-only: สร้าง `mvhd` v0 แบบ finite (timescale `1000`) และ non-faststart `moov`
  - เขียน `final_moov` ที่ประกอบด้วย `mvhd v0` + `video_trak` + `audio_traks` (2 tracks) + `other_traks` + clean `udta` (`build_clean_x1t_udta()`)
  - Streaming copy ไฟล์ต้นฉบับทีละ 1 MB โดยแปลง box type ของ `moov` เดิมในตำแหน่งต้นฉบับเป็น `"free"` แล้ว append `mdat2_box` + `final_moov` ที่ท้ายไฟล์
- **การตรวจยืนยัน (`bxd.rs:1467-1495`):**
  - `verify_atom_structure_meta` ตรวจไม่ให้ malformed atoms
  - `sample_file_mdat_hashes` ของ `mdat` ใหม่ต้องตรงกับ `orig_mdat_sample` 100% (หากผิดพลาดจะลบ output ทิ้งทันที)

---

## 3. ข้อควรจำร่วมกัน
- ทั้ง `build_haze` และ `execute_x1t_bxd` รองรับ cancellation ผ่าน `Option<&AtomicBool>` และลบไฟล์ปลายทางที่ยังไม่สมบูรณ์ทิ้งอัตโนมัติเมื่อ error หรือ cancel
- งาน patch ปกติใน `patcher.rs` ป้องกันการเขียนชนกันบนปลายทางเดียวกันด้วย `destination_lock` (`patcher.rs:46-57`)
