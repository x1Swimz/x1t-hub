# MP4 Container Patcher Spec (`x1t-haze` & `x1t-bxd`)

สเปกนี้อ้างอิงจากโค้ดจริงใน `crates/x1t-fps/src/zilem.rs`, `crates/x1t-fps/src/bxd.rs`, และ `crates/x1t-fps/src/patcher.rs`

---

## 1. `x1t-haze` (`crates/x1t-fps/src/strategies.rs`, `patcher.rs`, `zilem.rs`)

- **Pipeline (3 Modes via `HazeMode` in `x1t-core::fps_types`, re-exported by `x1t-fps`):**
  - **`HazeMode::Direct` (`"direct"`):** เมื่อมี FFmpeg จะรัน lossless stream copy ตัด `NAL 6` (SEI) (`build_haze_direct_strip_ffmpeg_args`: `-map 0:v:0 -map 0:a:0 -c copy -bsf:v filter_units=remove_types=6 -movflags +faststart`, temp `.haze-direct.mp4` คุมด้วย `RemoveOnDrop` + `TempTracker`) ก่อนเข้า Stage 2 **`build_zilem_v2` / `verify_zilem_v2_output`** (`tool_tag = HAZE_TAG.as_bytes()` = `b"X1T Hub | x1t-haze"` ไม่มี `\0` ปิดท้าย, `0–50%` -> `50–100%`) ต้องเป็น H.264 (`avc1`) + AAC-LC `48 kHz` stereo เท่านั้น (reject HEVC/AV1/VP9 และเสียงไม่ใช่ AAC-LC 48 kHz stereo) — หาก `paths` เป็น `None` (unit test) จะข้ามขั้น strip พร้อม `WARN` log
  - **`HazeMode::Nvenc` (`"nvenc"`):** 2-stage (`build_haze_nvenc_ffmpeg_args` -> `build_haze`) ใช้ `-c:v h264_nvenc -preset p5 -tune hq -rc vbr -multipass fullres -b:v 8500k -maxrate 12000k -bufsize 17000k -spatial-aq 1 -temporal-aq 1 -rc-lookahead 32 -profile:v high -level:v 4.2 -pix_fmt yuv420p -g 120 -bf 3 -r 60 -fps_mode cfr`, Rec.709 `bt709` x3 + `tv` (พร้อม `pc -> tv` และ `ffprobe` fallback), `-bsf:v filter_units=remove_types=6`, AAC `164k` `48 kHz` stereo, `-movflags +faststart` (`0–95%` -> `95–100%`). หาก NVENC spawn ไม่ได้หรือ exit non-zero **และไม่ได้ cancel** จะลบ `.haze-enc.mp4` บางส่วนและ fallback ไป `HazeMode::Cpu2Pass` อัตโนมัติ (`run_haze_nvenc_with_fallback`, stage label `"NVENC -> CPU Fallback"` -> `"x264 Pass 1/2"` -> `"x264 Pass 2/2"` -> `"Patching MP4"`)
  - **`HazeMode::Cpu2Pass` (`"cpu-2pass"`, `#[default]`):** 2-stage 2-pass software `libx264` VBV-capped ABR (`build_haze_pass_ffmpeg_args` ใน `strategies.rs`): `-preset faster -b:v 8500k -maxrate 12000k -bufsize 17000k -pass 1/-pass 2 -passlogfile <unique_temp_prefix>` (ส่ง VBV ตรงกันทั้งสอง pass), `-profile:v high -level:v 4.2 -pix_fmt yuv420p -g 120 -keyint_min 12 -sc_threshold 40 -bf 3 -r 60 -fps_mode cfr`, รักษาความละเอียดต้นฉบับแบบเลขคู่ + `setsar=1`, Rec.709 `bt709` x3 + `tv` (แปลง `pc -> tv` อัตโนมัติ พร้อม `ffprobe` fallback เมื่อไฟล์ต้นฉบับไม่มี `colr` box), Pass 1 ใช้ `-an -f null <NUL|/dev/null>`, Pass 2 ใช้ `-bsf:v filter_units=remove_types=6` (strip NAL 6 SEI), `-c:a aac -b:a 164k -ar 48000 -ac 2` (ไม่มี `loudnorm`), `-movflags +faststart`
  - 2-pass log cleanup: `PassLogGuard` (`patcher.rs`) สร้าง unique prefix ต่อ job ใน `std::env::temp_dir()` และลบ `<prefix>-0.log`, `<prefix>-0.log.mbtree`, และไฟล์ `.temp` เสมอเมื่อจบ/error/cancel (และลงทะเบียนกับ `TempTracker` ผ่าน `on_temp`); `.haze-enc.mp4` / `.haze-direct.mp4` ถูกลบผ่าน `RemoveOnDrop`
  - Stage 2 แยกตามโหมด: **`HazeMode::Direct`** ใช้ `build_zilem_v2` / `verify_zilem_v2_output` (รับ `tool_tag: &[u8]` ไม่มี `\0` ปิดท้าย — `x1t-haze` direct ส่ง `HAZE_TAG.as_bytes()`), ส่วน **`zilem`** และ **`zilem-compact`** ใช้ **`build_zilem_ultra` / `verify_zilem_ultra_output`** (faststart 2-audio + trailing `free` box `ZILEM_ULTRA_TRAILER`), และ **`HazeMode::Nvenc` / `HazeMode::Cpu2Pass`** ยังคงใช้ `build_haze` / `verify_haze_output` (**Haze Classic (`hny2027` Dec 27/28) faststart 3-audio**, `ftyp -> moov -> free(8) -> mdat`, `mvhd.timescale = 1000`, `clean_id` แยกก้อนที่ safe chunk boundary ~3 MB หลัง `video[0]`, `udta/meta/ilst/©too` ระดับ `moov` ด้วย `HAZE_TAG + \0`)
  - ส่วน `zilem-v3` (`ZilemVariant::V1`) และ `zilem-mobile` (`ZilemVariant::Tail`) ยังคงใช้ non-faststart dual-`mdat` เดิมไม่เปลี่ยนแปลง
- **Tag / Constants (`zilem.rs`):**
  - `ZILEM_ULTRA_TRAILER = b"X1T_OPTIMIZED X1T Zilem ULTRA"`, `ZILEM_ULTRA_DUP_SAMPLES = 47` (~1.0s at 48 kHz / 1024 samples/frame)
  - `ZILEM_V2_TAG = b"X1T Zilem v2"` (no `\0`) / `HAZE_TAG = "X1T Hub | x1t-haze"` (no `\0` เมื่อส่งเข้า `build_zilem_v2`, `+ \0` ใน `build_haze`) / `PRODUCTION_TAG = "X1T Zilem v1"` / `COPY_CHUNK = 1024 * 1024`
  - `SILENCE_FRAME = [0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c]`, `APPENDED_SAMPLES = 17` (`APPENDED_CHUNK_SIZES = (9, 8)`), `ZILEM_V2_SILENCE_TOTAL = 18` (17 indexed + 1 trailing spacer)
  - `NEW_TRACK_DESCRIPTION = [0x11, 0x80, 0x04, 0xc0, 0x40, 0x00, 0x20, 0x00]`
  - `TAIL_FRAME` / `TAIL_REPLACED_SAMPLES = 4` ยังใช้เฉพาะ `zilem-mobile` (`ZilemVariant::Tail`) เท่านั้น
- **โครงสร้าง Output Layout (`x1t-haze` Re-encode `nvenc`/`cpu-2pass` — `build_haze`, faststart 3-audio, front contiguous `clean_id`):**
  - `ftyp` (byte-exact) -> `moov` (offset 32, `faststart = true`) -> `free` (8 bytes) -> single `mdat` (`[clean_audio_copy]` + `[orig payload]` + `17×SILENCE_FRAME` ท้ายไฟล์ 102 bytes)
  - วาง `udta/meta/ilst/©too` (`+ \0`) ที่ระดับ **movie (`moov/udta`)**, เพิ่ม `mvhd.next_track_id` ครอบคลุมทั้ง 3 audio tracks (`alt_group = 1` ทุกตัว, ลำดับ `[clean_id, orig_id, clone_id]`)
  - Track เสียงแรก (`clean_id`, `0:a:0`): copy เสียง AAC ต้นฉบับแบบ contiguous chunk เดียวไว้ **ต้น `mdat`** (`stsc=[(1, N, 1)]`, ไม่ alias `orig_id` และไม่ซ้อน video/track 2), คง `elst`/`mdhd`/`tkhd` duration & `media_time`, `stsd` 1 entry (stereo), `sbgp roll` `(N, 1)`, ไม่มี silent tail และไม่มี `SL+SR` PCE (ผ่าน `ebur128` ปกติ)
  - Track เสียงที่ 2 (`orig_id`, `0:a:1`): interleaved เดิม + 17 silent 6-byte chunks (`17×1`), `elst media_time = 0`, `stsd` 2 entries (stereo + `NEW_TRACK_DESCRIPTION` บน 8 เฟรมเงียบท้าย), `sbgp roll` `(N+17, 1)`
  - Track เสียงที่ 3 (`clone_id`, `0:a:2`): alias `stco`/`co64` และ `stsz` ชุดเดียวกับ `orig_id`, `elst media_time = 0`, `stsd` 1 entry (stereo), `sbgp roll` `(N+17, 1)`
- **โครงสร้าง Output Layout (`zilem` & `zilem-compact` Stage 2 — `build_zilem_ultra`, faststart single-`mdat` 2-audio + trailing `free`):**
  - `ftyp` -> `moov` (faststart) -> `mdat` (`[dup_first_47_audio]` + `[orig payload]`) -> `free` (`ZILEM_ULTRA_TRAILER = b"X1T_OPTIMIZED X1T Zilem ULTRA"`)
  - ลบ `moov/udta` และ `video/udta`, ล้าง `video` `compressorname = [0; 32]`, ไม่ต่อ silence frame, คง duration/`elst` (`media_time`) เดิม
  - 2 audio tracks (`alt_group = 1`, ลำดับ `[clean_id, orig_id]`): `clean_id` (`stsd` 1 entry) ชี้ chunk 1 ไปยัง 47 เฟรมเสียงที่ก๊อปไว้ต้น `mdat` ส่วนเฟรมที่เหลือ alias ของเดิม (ตัด split chunk กลางคันอัตโนมัติ), `orig_id` (`stsd` 2 entries `[orig, SL+SR]`) ใช้ `desc_idx = 2` ทุก run และชี้ไปยัง offset เดิมที่เลื่อนผ่าน prefix
  - `zilem-compact` Stage 1: `libx264 -preset slow -crf 22 -maxrate 2850k -bufsize 5700k -profile:v high -level:v 4.0 -g 120 -keyint_min 10 -bf 0 -refs 3 -x264-params aq-mode=2:aq-strength=0.8 -bsf:v filter_units=remove_types=6`, เสียงใช้ `-c:a copy` เมื่อเป็น AAC 48 kHz stereo (fallback `-c:a aac -b:a 192k -ar 48000 -ac 2`), ไม่มี `loudnorm`, รองรับคลิปไร้เสียง (`allow_no_audio = true`)
- **โครงสร้าง Output Layout (`x1t-haze` Direct — `build_zilem_v2`, non-faststart single-`mdat` 3-audio):**
  - คง prefix boxes ก่อน `mdat` แรก (แปลง `moov` เดิมก่อน `mdat` เป็น `free` ขนาดเท่าเดิม) -> single `mdat` (`[orig payload]` + `18×SILENCE_FRAME` 108 B + `[clean_audio_copy]`) -> rebuilt `moov` ท้ายไฟล์ (non-faststart)
  - คง `mvhd.timescale` ต้นฉบับ, ล้าง `video` `compressorname = [0; 32]`, คง `btrt`, ใส่ `udta/meta/ilst/©too` ด้วย `tool_tag: &[u8]` แบบ **ไม่มี `\0` ปิดท้าย** ใต้ **video `trak`** (ไม่มี `moov/udta`), `alt_group = 1` ทุกแทร็กเสียง, ลำดับ `[clean_id, orig_id, clone_id]`
  - `clean_id` (`0:a:0`): single contiguous chunk หลัง 18 silent frames (`stsc=[(1, N, 1)]`), คง `elst`/`mdhd`/`tkhd` และ `media_time`, `stsd` 1 entry, `sbgp roll` `(N, 1)` (ผ่าน `ebur128` ปกติ)
  - `orig_id` (`0:a:1`): interleaved เดิม + 17 silent 1-sample chunks (`9` on desc 1, `8` on desc 2), `elst media_time = 0`, `stsd` 2 entries (`NEW_TRACK_DESCRIPTION`), `sbgp roll` `(N+17, 1)`
  - `clone_id` (`0:a:2`): alias `stco`/`co64` และ `stsz` จาก `orig_id`, `elst media_time = 0`, **`stsd` 2 entries และ `stsc` ทุก entry ใช้ desc `2` (`SL+SR`)**, `sbgp roll` `(N+17, 1)`
- **โครงสร้าง Output Layout (`zilem-v3` — `ZilemVariant::V1`, ไม่เปลี่ยน):**
  - คง `ftyp` และ `mdat` ต้นฉบับแบบ byte-exact, เปลี่ยน header `moov` เดิมเป็น `free`, ต่อท้าย `mdat2` (`110` bytes, `17 × SILENCE_FRAME`) + rebuilt `moov` ที่ EOF (non-faststart)
  - Duplicate audio track เป็น 2 tracks: track เดิมมี `stsd` 2 entries, clone track มี `stsd` 1 entry, ใส่ `udta/meta/ilst/©too` ใต้ video `trak`
- **การตรวจยืนยัน (`verify_haze_output` / `verify_zilem_v2_output` / `verify_zilem_output`):**
  - `verify_haze_output`: ตรวจ `ftyp -> moov -> free(8) -> mdat`, movie `©too`, `1` video + `3` audio (`alt_group=1`), `stsd` `(1, 2, 1)`, `orig[1]` ASC == `NEW_TRACK_DESCRIPTION`, `elst media_time=0` บน track 2/3, `clean_offs == [mdat_data_start]` (non-overlapping), `stco`/`co64` & `stsz` ของ track 2/3 ตรงกัน, SHA-256 video/clean/base audio ตรงต้นฉบับ, และ 17×`SILENCE_FRAME` ท้าย `mdat`
  - `verify_zilem_ultra_output`: ตรวจ `[ftyp, moov, mdat, free]`, payload ของ `free` == `ZILEM_ULTRA_TRAILER`, ไม่มี `moov/udta` และ `video/udta`, `compressorname` ว่าง, SHA-256 ของ video ตรงต้นฉบับ, และเมื่อมีเสียง (หรือ `!allow_no_audio`) ตรวจ `2` audio (`alt_group=1`), `stsd` `(1, 2)`, `orig[1]` ASC == `NEW_TRACK_DESCRIPTION`, `orig` `stsc` ทุก run ใช้ desc `2`, sample count เท่าต้นฉบับ, `clean` chunk 1 == `mdat_data_start` และต่างจาก `orig`, และ SHA-256 ของเสียงทั้งสองตรงต้นฉบับ
  - `verify_zilem_v2_output`: ตรวจ prefix boxes (old `moov -> free`) -> single `mdat` -> `moov`, ไม่มี `moov/udta`, video `©too` raw bytes == `tool_tag` (ห้ามมี `\0` ปิดท้าย), `compressorname` ว่าง, `mvhd.timescale` คงเดิม, `1` video + `3` audio (`alt_group=1`), `stsd` `(1, 2, 2)`, `orig[1]` & `clone[1]` ASC == `NEW_TRACK_DESCRIPTION`, `clone` `stsc` ทุก run ใช้ desc `2`, `orig` `stsc` ท้าย 9×desc1 + 8×desc2, `elst media_time=0` บน track 2/3, `clean` ต่อท้าย 18×`SILENCE_FRAME`, `stco`/`co64` & `stsz` ของ track 2/3 ตรงกัน, และ SHA-256 video/clean/base audio ตรงต้นฉบับ
  - `verify_zilem_output`: ตรวจขนาด `src_size + 110 + moov_size`, `ftyp` ไม่เปลี่ยน, old `moov -> free`, `mdat` SHA-256 ตรง, `mdat2` 17×`SILENCE_FRAME`, `1` video + `2` audio tracks, `orig + 17` audio samples, และ video `©too` ตรง `tag`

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
