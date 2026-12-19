# MP4 Container Patcher Spec (`x1t-haze` & `x1t-bxd`)

สเปกนี้อ้างอิงจากโค้ดจริงใน `crates/x1t-fps/src/zilem.rs`, `crates/x1t-fps/src/bxd.rs`, และ `crates/x1t-fps/src/patcher.rs`

---

## 1. `x1t-haze` (`crates/x1t-fps/src/zilem.rs`)

- **Tag / Constant:**
  - `HAZE_TAG = "X1T Hub | x1t-haze"` (`zilem.rs:16`)
  - `TAIL_FRAME` (15 bytes) และ `TAIL_REPLACED_SAMPLES = 4` (`zilem.rs:25-28`)
  - `COPY_CHUNK = 1024 * 1024` (1 MB streaming buffer, `zilem.rs:32`)
- **เงื่อนไขอินพุต (`build_haze`, `zilem.rs:2153-2225`):**
  - ปฏิเสธการเขียนทับไฟล์ต้นฉบับ (`canonicalize(src) == canonicalize(out)`)
  - ต้องมี `mdat` box เพียง 1 ก้อน (`mdats.len() == 1`)
  - ต้องมีทั้ง video track (`vide`) และ audio track (`soun`)
  - ตรวจ `last_audio_sample_spans(&audio)` ให้ sample ท้ายสุดอยู่ภายในช่วง `mdat` จริง
- **โครงสร้าง Output Layout (`zilem.rs:2232-2395`):**
  - บังคับ top-level layout เป็น `ftyp -> moov -> free (8 bytes) -> mdat` (faststart single-mdat)
  - Rescale movie timescale ใน `moov` เป็น `1000` (`rescale_movie_timescale(&mut moov, 1000)`)
  - ลบ `btrt` box ออกจาก `stsd` ของทั้ง `vide` และ `soun`
  - ลบ `udta` เดิม แล้วใส่ metadata ของ Haze (`build_haze_metadata(tag)`)
  - คำนวณ offset shift (`delta = new_mdat_data_offset - src_mdat_data_offset`) วน converge สูงสุด 4 รอบ แล้วเขียน `stco`/`co64` ใหม่
  - Copy payload จาก `src_mdat` แบบ streaming ทีละ 1 MB (เช็ก `AtomicBool` cancel ทุก chunk) แล้ว patch เฉพาะ audio tail sample 4 ตัวสุดท้ายด้วย `TAIL_FRAME` + zero-padding (`max_pad`), ไม่แตะ sample วิดีโอ
- **การตรวจยืนยัน (`verify_haze_output`, `zilem.rs:2425-2460+`):**
  - ตรวจ top-level box types ต้องตรง `[ftyp, moov, free, mdat]`
  - `free` box ต้องขนาด `8` bytes
  - `mdat` payload length ต้องเท่ากับต้นฉบับ
  - `mvhd` timescale ต้องเท่ากับ `1000`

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
