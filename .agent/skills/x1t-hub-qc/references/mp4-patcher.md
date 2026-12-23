# MP4 Container Patcher Spec (`x1t-haze` & `x1t-bxd`)

สเปกนี้อ้างอิงจากโค้ดจริงใน `crates/x1t-fps/src/zilem.rs`, `crates/x1t-fps/src/bxd.rs`, และ `crates/x1t-fps/src/patcher.rs`

---

## 1. `x1t-haze` (`crates/x1t-fps/src/strategies.rs`, `patcher.rs`, `zilem.rs`)

- **Pipeline (3 Modes via `HazeMode` in `x1t-core::fps_types`, re-exported by `x1t-fps`):**
  - **`HazeMode::Direct` (`"direct"`):** เมื่อมี FFmpeg จะรัน lossless stream copy ตัด `NAL 6` (SEI) (`build_haze_direct_strip_ffmpeg_args`: `-map 0:v:0 -map 0:a:0 -c copy -bsf:v filter_units=remove_types=6 -movflags +faststart`, temp `.haze-direct.mp4` คุมด้วย `RemoveOnDrop` + `TempTracker`) ก่อนเข้า Stage 2 `build_haze` (`0–50%` -> `50–100%`) ต้องเป็น H.264 (`avc1`) + audio track เท่านั้น (reject HEVC/AV1/VP9 พร้อมแนะนำสลับเป็น Re-encode) — หาก `paths` เป็น `None` (unit test) จะข้ามขั้น strip พร้อม `WARN` log
  - **`HazeMode::Nvenc` (`"nvenc"`):** 2-stage (`build_haze_nvenc_ffmpeg_args` -> `build_haze`) ใช้ `-c:v h264_nvenc -preset p5 -tune hq -rc vbr -multipass fullres -b:v 16617k -maxrate 26700k -bufsize 33234k -spatial-aq 1 -temporal-aq 1 -rc-lookahead 32 -profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -bf 3 -r 60 -fps_mode cfr`, Rec.709 `bt709` x3 + `tv` (พร้อม `pc -> tv` และ `ffprobe` fallback), `-bsf:v filter_units=remove_types=6`, AAC `164k` `48 kHz` stereo, `-movflags +faststart` (`0–95%` -> `95–100%`). หาก NVENC spawn ไม่ได้หรือ exit non-zero **และไม่ได้ cancel** จะลบ `.haze-enc.mp4` บางส่วนและ fallback ไป `HazeMode::Cpu2Pass` อัตโนมัติ (`run_haze_nvenc_with_fallback`, stage label `"NVENC -> CPU Fallback"` -> `"x264 Pass 1/2"` -> `"x264 Pass 2/2"` -> `"Patching MP4"`)
  - **`HazeMode::Cpu2Pass` (`"cpu-2pass"`, `#[default]`):** 2-stage 2-pass software `libx264` ABR (`build_haze_pass_ffmpeg_args` ใน `strategies.rs`): `-preset faster -b:v 16617k -pass 1/-pass 2 -passlogfile <unique_temp_prefix>` (ไม่มี `-crf`/`-maxrate`/`-bufsize` VBV cap), `-profile:v high -level:v 4.2 -pix_fmt yuv420p -g 250 -keyint_min 25 -sc_threshold 40 -bf 3 -r 60 -fps_mode cfr`, รักษาความละเอียดต้นฉบับแบบเลขคู่ + `setsar=1`, Rec.709 `bt709` x3 + `tv` (แปลง `pc -> tv` อัตโนมัติ พร้อม `ffprobe` fallback เมื่อไฟล์ต้นฉบับไม่มี `colr` box), Pass 1 ใช้ `-an -f null <NUL|/dev/null>`, Pass 2 ใช้ `-bsf:v filter_units=remove_types=6` (strip NAL 6 SEI), `-c:a aac -b:a 164k -ar 48000 -ac 2` (ไม่มี `loudnorm`), `-movflags +faststart`
  - 2-pass log cleanup: `PassLogGuard` (`patcher.rs`) สร้าง unique prefix ต่อ job ใน `std::env::temp_dir()` และลบ `<prefix>-0.log`, `<prefix>-0.log.mbtree`, และไฟล์ `.temp` เสมอเมื่อจบ/error/cancel (และลงทะเบียนกับ `TempTracker` ผ่าน `on_temp`); `.haze-enc.mp4` / `.haze-direct.mp4` ถูกลบผ่าน `RemoveOnDrop`
  - Stage 2 (ทั้ง 3 โหมด): `build_haze` (`zilem.rs`) delegate ตรงไปยัง **`build_zilem(src, out, tag, ZilemVariant::V1, None, cancel, on_event)`** และ `verify_haze_output` delegate ไปยัง **`verify_zilem_output(src, out, tag, &[])`** — ใช้โครงสร้างคอนเทนเนอร์เดียวกับ `X1T Zilem` ทุกประการ (ยกเว้น `HAZE_TAG = "X1T Hub | x1t-haze"`)
  - ส่วน `zilem` (`direct: true`, label `"X1T Zilem"`, primary box) และ `zilem-mobile` (`ZilemVariant::Tail`) ยังคงเหมือนเดิมไม่เปลี่ยนแปลง
- **Tag / Constants (`zilem.rs`):**
  - `HAZE_TAG = "X1T Hub | x1t-haze"` / `PRODUCTION_TAG = "X1T Zilem v1"` / `COPY_CHUNK = 1024 * 1024`
  - `SILENCE_FRAME = [0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c]`, `APPENDED_SAMPLES = 17` (`MDAT2_SIZE = 110` bytes, chunks `(9, 8)`)
  - `NEW_TRACK_DESCRIPTION = [0x11, 0x80, 0x04, 0xc0, 0x40, 0x00, 0x20, 0x00]`
  - `TAIL_FRAME` / `TAIL_REPLACED_SAMPLES = 4` ยังใช้เฉพาะ `zilem-mobile` (`ZilemVariant::Tail`) เท่านั้น
- **โครงสร้าง Output Layout (ทั้ง `x1t-zilem` และ `x1t-haze`):**
  - คง `ftyp` และ `mdat` ต้นฉบับแบบ byte-exact (SHA-256 ตรง), เปลี่ยน header `moov` เดิมเป็น `free`
  - ต่อท้าย `mdat2` (`110` bytes, `17 × SILENCE_FRAME`) + rebuilt `moov` ที่ EOF (non-faststart)
  - คง `mvhd`/`tkhd`/`elst` timescale เดิมและคง `btrt` ตามต้นฉบับ (เพิ่ม duration เฉพาะ audio `+17 × 1024` ticks และ `mvhd.next_track_id`)
  - Duplicate audio track เป็น 2 tracks: track เดิมมี `stsd` 2 entries (`mp4a` + `alternate_entry` ด้วย `NEW_TRACK_DESCRIPTION`), clone track มี `stsd` 1 entry, ทั้งคู่เพิ่ม `sgpd`/`sbgp` (`roll`), `stts`, `stsc`, `stsz`, `stco`/`co64`
  - ลบ movie-level `udta` แล้วใส่ `udta/meta/ilst/©too` (`+ \0`) ไว้ใต้ **video `trak`**
- **การตรวจยืนยัน (`verify_haze_output` -> `verify_zilem_output`):**
  - ตรวจขนาด `src_size + 110 + moov_size`, `ftyp` ไม่เปลี่ยน, old `moov -> free`, `mdat` SHA-256 ตรง, `mdat2` 17×`SILENCE_FRAME`, `1` video + `2` audio tracks, `orig + 17` audio samples, และ video `©too` ตรง `tag`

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
