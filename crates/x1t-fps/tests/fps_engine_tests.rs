use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use x1t_core::error::X1tError;
use x1t_core::fps_types::{HazeMode, PatchRequest, VideoInfo};
use x1t_core::history::{load_history, record_job};
use x1t_fps::bxd::{execute_bxd, execute_x1t_bxd, BxdConfig, SILENT_AAC_FRAME_COUNT};
use x1t_fps::colr::{sanitize, ColorStatus};
use x1t_fps::mp4::{
    build_box, build_full_box, build_stco_or_co64, build_stsc, build_stsz, build_stts,
    parse_raw_atoms,
};
use x1t_fps::patcher::{
    backup_existing_output, output_base_for, output_path_for, patch, render_filename_template,
    run_haze_nvenc_with_fallback, undo_job, PassLogGuard, PatchEvent,
};
use x1t_fps::prober::probe_direct;
use x1t_fps::profiles::evaluate_readiness;
use x1t_fps::strategies::{
    build_ffmpeg_args, build_haze_direct_strip_ffmpeg_args, build_haze_nvenc_ffmpeg_args,
    build_haze_pass_ffmpeg_args, get_strategy, haze_null_sink,
};
use x1t_fps::v4::{execute_v4, patch_video_track_timescale, MethodV4Config};
use x1t_fps::verifier::{
    verify_atom_structure, verify_mobile_compatibility_bytes, verify_offsets_bytes,
    verify_payload_integrity, verify_sample_tables_bytes,
};
use x1t_fps::zilem::{
    build_haze, build_zeta_trailer, build_zilem, verify_haze_output, verify_zilem_output,
    verify_zilem_tail_output, ZilemVariant, HAZE_TAG, PRODUCTION_TAG, REFERENCE_TAG,
};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}_{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn build_esds_aac_lc_48k_stereo() -> Vec<u8> {
    // AudioSpecificConfig: 0x11 0x90 => AOT=2 (AAC-LC), freq=3 (48kHz), ch=2 (stereo)
    let tag5 = [5u8, 2, 0x11, 0x90];
    let mut tag4_payload = vec![
        0x40, 0x15, 0x00, 0x00, 0x00, 0x00, 0x01, 0xf4, 0x00, 0x00, 0x01, 0xf4, 0x00,
    ];
    tag4_payload.extend_from_slice(&tag5);
    let mut tag4 = vec![4u8, tag4_payload.len() as u8];
    tag4.extend_from_slice(&tag4_payload);

    let mut tag3_payload = vec![0x00, 0x02, 0x00];
    tag3_payload.extend_from_slice(&tag4);
    let mut tag3 = vec![3u8, tag3_payload.len() as u8];
    tag3.extend_from_slice(&tag3_payload);

    build_full_box(b"esds", 0, 0, &tag3, false)
}

fn build_mp4a_stsd() -> Vec<u8> {
    let mut entry_body = vec![0u8; 28];
    // data_reference_index = 1 at offset 6..8
    entry_body[6..8].copy_from_slice(&1u16.to_be_bytes());
    // channels = 2 at offset 16..18
    entry_body[16..18].copy_from_slice(&2u16.to_be_bytes());
    // sample_size = 16 at offset 18..20
    entry_body[18..20].copy_from_slice(&16u16.to_be_bytes());
    // sample_rate = 48000 << 16 at offset 24..28
    entry_body[24..28].copy_from_slice(&(48000u32 << 16).to_be_bytes());
    entry_body.extend_from_slice(&build_esds_aac_lc_48k_stereo());

    let mp4a = build_box(b"mp4a", &entry_body, false);
    let mut stsd_payload = Vec::new();
    stsd_payload.extend_from_slice(&1u32.to_be_bytes());
    stsd_payload.extend_from_slice(&mp4a);
    build_full_box(b"stsd", 0, 0, &stsd_payload, false)
}

fn build_avc1_stsd(width: u16, height: u16) -> Vec<u8> {
    let mut entry_body = vec![0u8; 78];
    entry_body[6..8].copy_from_slice(&1u16.to_be_bytes());
    entry_body[24..26].copy_from_slice(&width.to_be_bytes());
    entry_body[26..28].copy_from_slice(&height.to_be_bytes());
    entry_body[28..32].copy_from_slice(&(72u32 << 16).to_be_bytes());
    entry_body[32..36].copy_from_slice(&(72u32 << 16).to_be_bytes());
    entry_body[40..42].copy_from_slice(&1u16.to_be_bytes());
    entry_body[74..76].copy_from_slice(&24u16.to_be_bytes());
    entry_body[76..78].copy_from_slice(&(-1i16).to_be_bytes());

    let avc1 = build_box(b"avc1", &entry_body, false);
    let mut stsd_payload = Vec::new();
    stsd_payload.extend_from_slice(&1u32.to_be_bytes());
    stsd_payload.extend_from_slice(&avc1);
    build_full_box(b"stsd", 0, 0, &stsd_payload, false)
}

fn build_tkhd(track_id: u32, duration: u32, width: u32, height: u32) -> Vec<u8> {
    let mut p = vec![0u8; 88];
    // creation/mod times = 0, track_id at 8..12, duration at 16..20
    p[8..12].copy_from_slice(&track_id.to_be_bytes());
    p[16..20].copy_from_slice(&duration.to_be_bytes());
    // unity matrix at 36..72
    p[36..40].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    p[52..56].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    p[68..72].copy_from_slice(&0x4000_0000u32.to_be_bytes());
    // width/height 16.16 fixed at 80..88
    p[80..84].copy_from_slice(&(width << 16).to_be_bytes());
    p[84..88].copy_from_slice(&(height << 16).to_be_bytes());
    build_full_box(b"tkhd", 0, 3, &p, false)
}

fn build_mdhd(timescale: u32, duration: u32) -> Vec<u8> {
    let mut p = vec![0u8; 20];
    p[8..12].copy_from_slice(&timescale.to_be_bytes());
    p[12..16].copy_from_slice(&duration.to_be_bytes());
    p[16..18].copy_from_slice(&0x55c4u16.to_be_bytes());
    build_full_box(b"mdhd", 0, 0, &p, false)
}

fn build_mvhd(timescale: u32, duration: u32, next_track_id: u32) -> Vec<u8> {
    let mut p = vec![0u8; 96];
    p[8..12].copy_from_slice(&timescale.to_be_bytes());
    p[12..16].copy_from_slice(&duration.to_be_bytes());
    p[16..20].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    p[20..22].copy_from_slice(&0x0100u16.to_be_bytes());
    p[32..36].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    p[48..52].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    p[64..68].copy_from_slice(&0x4000_0000u32.to_be_bytes());
    p[92..96].copy_from_slice(&next_track_id.to_be_bytes());
    build_full_box(b"mvhd", 0, 0, &p, false)
}

fn build_hdlr(handler: &[u8; 4]) -> Vec<u8> {
    let mut p = vec![0u8; 21];
    p[4..8].copy_from_slice(handler);
    build_full_box(b"hdlr", 0, 0, &p, false)
}

fn build_elst(seg_dur: i32, media_time: i32) -> Vec<u8> {
    let mut p = Vec::with_capacity(16);
    p.extend_from_slice(&1u32.to_be_bytes());
    p.extend_from_slice(&seg_dur.to_be_bytes());
    p.extend_from_slice(&media_time.to_be_bytes());
    p.extend_from_slice(&1i16.to_be_bytes());
    p.extend_from_slice(&0i16.to_be_bytes());
    let elst = build_full_box(b"elst", 0, 0, &p, false);
    build_box(b"edts", &elst, false)
}

/// Build a valid synthetic H.264 (30fps, ts=30000, 30 samples) + AAC-LC 48kHz stereo (48 samples) MP4.
fn build_synthetic_mp4(moov_before_mdat: bool) -> Vec<u8> {
    build_synthetic_mp4_with_co64(moov_before_mdat, false)
}

fn build_synthetic_mp4_with_co64(moov_before_mdat: bool, force_co64: bool) -> Vec<u8> {
    let ftyp = build_box(b"ftyp", b"isom\x00\x00\x02\x00isomiso2avc1mp41", false);

    let v_samples = 30usize;
    let v_sample_size = 64u32;
    let a_samples = 48usize;
    let a_sample_size = 16u32;

    let mut mdat_payload = Vec::new();
    for i in 0..v_samples {
        mdat_payload.extend(std::iter::repeat_n(
            (i as u8).wrapping_add(1),
            v_sample_size as usize,
        ));
    }
    let a_offset_in_mdat = mdat_payload.len();
    for i in 0..a_samples {
        mdat_payload.extend(std::iter::repeat_n(
            (i as u8).wrapping_add(0x80),
            a_sample_size as usize,
        ));
    }
    let mdat = build_box(b"mdat", &mdat_payload, false);

    let make_moov = |v_off: u64, a_off: u64| -> Vec<u8> {
        // Video track: ts=30000, 30 frames * 1000 = 30000 ticks (1.0s)
        let mut v_stbl = Vec::new();
        v_stbl.extend_from_slice(&build_avc1_stsd(1080, 1920));
        v_stbl.extend_from_slice(&build_stts(&[(v_samples as u32, 1000)]));
        v_stbl.extend_from_slice(&build_stsc(&[(1, v_samples as u32, 1)]));
        v_stbl.extend_from_slice(&build_stsz(&vec![v_sample_size; v_samples]));
        v_stbl.extend_from_slice(&build_stco_or_co64(&[v_off], force_co64));
        let v_minf = build_box(b"minf", &build_box(b"stbl", &v_stbl, false), false);
        let mut v_mdia_p = Vec::new();
        v_mdia_p.extend_from_slice(&build_mdhd(30_000, 30_000));
        v_mdia_p.extend_from_slice(&build_hdlr(b"vide"));
        v_mdia_p.extend_from_slice(&v_minf);
        let v_mdia = build_box(b"mdia", &v_mdia_p, false);
        let mut v_trak_p = Vec::new();
        v_trak_p.extend_from_slice(&build_tkhd(1, 1000, 1080, 1920));
        v_trak_p.extend_from_slice(&build_elst(1000, 0));
        v_trak_p.extend_from_slice(&v_mdia);
        let v_trak = build_box(b"trak", &v_trak_p, false);

        // Audio track: ts=48000, 48 samples * 1024 = 49152 ticks (1.024s -> mvhd dur = 1024)
        let mut a_stbl = Vec::new();
        a_stbl.extend_from_slice(&build_mp4a_stsd());
        a_stbl.extend_from_slice(&build_stts(&[(a_samples as u32, 1024)]));
        a_stbl.extend_from_slice(&build_stsc(&[(1, a_samples as u32, 1)]));
        a_stbl.extend_from_slice(&build_stsz(&vec![a_sample_size; a_samples]));
        a_stbl.extend_from_slice(&build_stco_or_co64(&[a_off], force_co64));
        let a_minf = build_box(b"minf", &build_box(b"stbl", &a_stbl, false), false);
        let mut a_mdia_p = Vec::new();
        a_mdia_p.extend_from_slice(&build_mdhd(48_000, (a_samples as u32) * 1024));
        a_mdia_p.extend_from_slice(&build_hdlr(b"soun"));
        a_mdia_p.extend_from_slice(&a_minf);
        let a_mdia = build_box(b"mdia", &a_mdia_p, false);
        let mut a_trak_p = Vec::new();
        a_trak_p.extend_from_slice(&build_tkhd(2, 1024, 0, 0));
        a_trak_p.extend_from_slice(&build_elst(1024, 0));
        a_trak_p.extend_from_slice(&a_mdia);
        let a_trak = build_box(b"trak", &a_trak_p, false);

        let udta = build_box(b"udta", b"\x00\x00\x00\x0cdataTEST", false);
        let mut moov_p = Vec::new();
        moov_p.extend_from_slice(&build_mvhd(1000, 1024, 3));
        moov_p.extend_from_slice(&v_trak);
        moov_p.extend_from_slice(&a_trak);
        moov_p.extend_from_slice(&udta);
        build_box(b"moov", &moov_p, false)
    };

    if moov_before_mdat {
        let dummy = make_moov(0, 0);
        let mdat_payload_start = ftyp.len() + dummy.len() + 8;
        let moov = make_moov(
            mdat_payload_start as u64,
            (mdat_payload_start + a_offset_in_mdat) as u64,
        );
        let mut out = Vec::new();
        out.extend_from_slice(&ftyp);
        out.extend_from_slice(&moov);
        out.extend_from_slice(&mdat);
        out
    } else {
        let mdat_payload_start = ftyp.len() + 8;
        let moov = make_moov(
            mdat_payload_start as u64,
            (mdat_payload_start + a_offset_in_mdat) as u64,
        );
        let mut out = Vec::new();
        out.extend_from_slice(&ftyp);
        out.extend_from_slice(&mdat);
        out.extend_from_slice(&moov);
        out
    }
}

#[test]
fn probe_direct_and_readiness_on_synthetic_mp4() {
    let dir = TempDirGuard::new("x1t_probe");
    let src = dir.path().join("clip.mp4");
    fs::write(&src, build_synthetic_mp4(true)).expect("write src");

    let info = probe_direct(&src).expect("probe_direct");
    assert_eq!(info.codec, "h264");
    assert_eq!(info.format_name.as_deref(), Some("mov,mp4,m4a,3gp,3g2,mj2"));
    let via_probe = x1t_fps::probe(&src, None).expect("probe");
    assert_eq!(via_probe.codec, "h264");
    assert_eq!(via_probe.width, 1080);
    assert_eq!(info.width, 1080);
    assert_eq!(info.height, 1920);
    assert_eq!(info.timescale, 30_000);
    assert_eq!(info.nb_frames, Some(30));
    assert!((info.fps() - 30.0).abs() < 0.01);
    assert!(info.has_audio);
    assert_eq!(info.audio_codec.as_deref(), Some("aac"));
    assert_eq!(info.audio_sample_rate, Some(48_000));
    assert_eq!(info.audio_channels, Some(2));

    let tiktok = evaluate_readiness(Some(&info), Some("tiktok"), info.file_size_bytes);
    assert_eq!(tiktok.profile, "tiktok");
    assert_eq!(tiktok.status, "ready"); // missing colr metadata -> optional unknown cap (95), status stays ready
    assert_eq!(tiktok.score, 95);
}

#[test]
fn colr_sanitize_tags_bt709_and_scrubs_udta_preserving_offsets() {
    let dir = TempDirGuard::new("x1t_colr");
    for &(name, faststart) in &[("fast.mp4", true), ("tail_moov.mp4", false)] {
        let p = dir.path().join(name);
        fs::write(&p, build_synthetic_mp4(faststart)).expect("write");

        let res = sanitize(&p, true, true).expect("sanitize");
        assert_eq!(res.status, ColorStatus::Patched);
        assert_eq!(res.metadata_removed, 1);

        let bytes = fs::read(&p).expect("read");
        assert!(verify_offsets_bytes(&bytes).0);
        assert!(verify_sample_tables_bytes(&bytes).0);

        let info = probe_direct(&p).expect("probe");
        assert_eq!(info.color_primaries.as_deref(), Some("bt709"));
        assert_eq!(info.color_transfer.as_deref(), Some("bt709"));
        assert_eq!(info.color_space.as_deref(), Some("bt709"));

        // Second pass should be unchanged
        let res2 = sanitize(&p, true, true).expect("sanitize2");
        assert_eq!(res2.status, ColorStatus::Unchanged);
        assert_eq!(res2.metadata_removed, 0);
    }
}

#[test]
fn direct_atom_and_v4_forensic_patch_preserve_payloads_and_faststart() {
    let dir = TempDirGuard::new("x1t_v4");
    let src_tail = dir.path().join("tail.mp4");
    fs::write(&src_tail, build_synthetic_mp4(false)).expect("write tail");

    let out_direct = dir.path().join("direct.mp4");
    patch_video_track_timescale(&src_tail, &out_direct, 60_000, None).expect("direct-atom");
    let info_d = probe_direct(&out_direct).expect("probe direct");
    assert_eq!(info_d.timescale, 60_000);
    assert!((info_d.fps() - 30.0).abs() < 0.01);
    let d_bytes = fs::read(&out_direct).expect("read");
    assert!(
        verify_atom_structure(&out_direct)
            .expect("struct")
            .faststart
    );
    assert!(verify_offsets_bytes(&d_bytes).0);
    let integrity = verify_payload_integrity(&src_tail, &out_direct).expect("integrity");
    assert_eq!(
        integrity.get("mdat payload").map(String::as_str),
        Some("PASS")
    );
    assert_eq!(
        integrity.get("video payload").map(String::as_str),
        Some("PASS")
    );
    assert_eq!(
        integrity.get("audio payload").map(String::as_str),
        Some("PASS")
    );

    let out_v4 = dir.path().join("v4.mp4");
    let cfg = MethodV4Config {
        src: &src_tail,
        out: &out_v4,
        target_timescale: 60_000,
        sync_mvhd: true,
        strict_lossless: true,
        preserve_video: true,
        preserve_audio: true,
        dry_run: false,
    };
    execute_v4(&cfg, |_| {}, None).expect("v4");
    let info_v4 = probe_direct(&out_v4).expect("probe v4");
    assert_eq!(info_v4.timescale, 60_000);
}

#[test]
fn bxd_strategies_produce_valid_containers() {
    let dir = TempDirGuard::new("x1t_bxd");
    let src = dir.path().join("src.mp4");
    fs::write(&src, build_synthetic_mp4(false)).expect("write src");

    for &(mode, expect_mobile_ok) in &[
        ("bxd-clean", true),
        ("bxd-mobile", true),
        ("bxd-hybrid", true),
        ("bxd-pc", false),
    ] {
        let out = dir.path().join(format!("{mode}.mp4"));
        let cfg = BxdConfig {
            src: &src,
            out: &out,
            target_timescale: Some(60_000),
            multiplier: 10,
            indeterminate_mvhd: true,
            preset_mode: mode,
            padding_bytes: 0,
            max_tail_ms: 50,
        };
        execute_bxd(&cfg, |_| {}, None).expect(mode);
        let info = probe_direct(&out).expect("probe bxd");
        assert_eq!(info.timescale, 60_000);

        let bytes = fs::read(&out).expect("read bxd");
        let mob = verify_mobile_compatibility_bytes(&bytes);
        assert_eq!(
            mob.compatible, expect_mobile_ok,
            "mode {mode} issues: {:?}",
            mob.issues
        );
        if expect_mobile_ok {
            assert!(verify_offsets_bytes(&bytes).0);
            assert!(verify_sample_tables_bytes(&bytes).0);
        }
    }
}

#[test]
fn x1t_bxd_appends_mdat2_and_duplicates_audio() {
    let dir = TempDirGuard::new("x1t_bxd_dual");
    let src = dir.path().join("src.mp4");
    fs::write(&src, build_synthetic_mp4(true)).expect("write src");
    let out = dir.path().join("out_x1t_bxd.mp4");

    execute_x1t_bxd(&src, &out, |_| {}, None).expect("execute x1t-bxd");
    let bytes = fs::read(&out).expect("read out");
    let top = parse_raw_atoms(&bytes, 0, None);
    let mdat_boxes: Vec<_> = top.iter().filter(|a| &a.typ == b"mdat").collect();
    assert_eq!(mdat_boxes.len(), 2, "expected 2 mdat boxes");
    assert_eq!(mdat_boxes[1].data.len(), 110, "expected 110-byte mdat2");
    assert_eq!(
        top.last().map(|a| &a.typ),
        Some(b"moov"),
        "moov must be at end"
    );

    let moov = top.last().unwrap();
    let moov_children = parse_raw_atoms(moov.payload(), 0, None);
    let mvhd = moov_children
        .iter()
        .find(|a| &a.typ == b"mvhd")
        .expect("mvhd");
    assert_eq!(mvhd.payload()[0], 0, "mvhd must be v0");
    let mvhd_ts = u32::from_be_bytes(mvhd.payload()[12..16].try_into().unwrap());
    let mvhd_dur = u32::from_be_bytes(mvhd.payload()[16..20].try_into().unwrap());
    assert_eq!(mvhd_ts, 1000);
    assert!(mvhd_dur > 0 && mvhd_dur != u32::MAX);

    let traks: Vec<_> = moov_children.iter().filter(|a| &a.typ == b"trak").collect();
    assert_eq!(traks.len(), 3, "expected 1 video + 2 audio traks");

    let mut audio_counts = Vec::new();
    for t in &traks {
        let tc = parse_raw_atoms(t.payload(), 0, None);
        let mdia = tc.iter().find(|a| &a.typ == b"mdia").unwrap();
        let mc = parse_raw_atoms(mdia.payload(), 0, None);
        let hdlr = mc.iter().find(|a| &a.typ == b"hdlr").unwrap();
        if &hdlr.payload()[8..12] == b"soun" {
            let minf = mc.iter().find(|a| &a.typ == b"minf").unwrap();
            let mfc = parse_raw_atoms(minf.payload(), 0, None);
            let stbl = mfc.iter().find(|a| &a.typ == b"stbl").unwrap();
            let sc = parse_raw_atoms(stbl.payload(), 0, None);
            let stsz = sc.iter().find(|a| &a.typ == b"stsz").unwrap();
            audio_counts.push(u32::from_be_bytes(
                stsz.payload()[8..12].try_into().unwrap(),
            ));
        }
    }
    assert_eq!(audio_counts.len(), 2);
    assert_eq!(audio_counts[0], audio_counts[1]);
    assert!(audio_counts[0] as usize > SILENT_AAC_FRAME_COUNT);
}

#[test]
fn zilem_variants_match_and_verify() {
    let dir = TempDirGuard::new("x1t_zilem");
    let src = dir.path().join("src.mp4");
    fs::write(&src, build_synthetic_mp4(true)).expect("write src");

    let out_v1 = dir.path().join("zilem_v1.mp4");
    let s1 = build_zilem(
        &src,
        &out_v1,
        PRODUCTION_TAG,
        ZilemVariant::V1,
        None,
        None,
        |_| {},
    )
    .expect("zilem v1");
    assert!(s1.trailer.is_empty());
    verify_zilem_output(&src, &out_v1, PRODUCTION_TAG, &s1.trailer).expect("verify v1");

    let out_v3 = dir.path().join("zilem_v3.mp4");
    let s3 = build_zilem(
        &src,
        &out_v3,
        REFERENCE_TAG,
        ZilemVariant::V1,
        Some("zilem_v3.mp4"),
        None,
        |_| {},
    )
    .expect("zilem v3");
    assert!(!s3.trailer.is_empty());
    verify_zilem_output(&src, &out_v3, REFERENCE_TAG, &s3.trailer).expect("verify v3");

    let out_mob = dir.path().join("zilem_mobile.mp4");
    let sm = build_zilem(
        &src,
        &out_mob,
        REFERENCE_TAG,
        ZilemVariant::Tail,
        Some("zilem_mobile.mp4"),
        None,
        |_| {},
    )
    .expect("zilem mobile");
    verify_zilem_tail_output(&src, &out_mob, REFERENCE_TAG, &sm.trailer).expect("verify tail");

    let trailer = build_zeta_trailer("clip_X1T.mp4", None);
    assert!(String::from_utf8_lossy(&trailer[8..]).starts_with("ZETA_OPTIMIZED/3 "));
}

#[test]
fn zilem_supports_co64_sources() {
    let dir = TempDirGuard::new("x1t_zilem_co64");
    let src = dir.path().join("src_co64.mp4");
    fs::write(&src, build_synthetic_mp4_with_co64(true, true)).expect("write co64 src");

    let out_v1 = dir.path().join("zilem_co64_v1.mp4");
    let s1 = build_zilem(
        &src,
        &out_v1,
        PRODUCTION_TAG,
        ZilemVariant::V1,
        None,
        None,
        |_| {},
    )
    .expect("zilem v1 co64");
    verify_zilem_output(&src, &out_v1, PRODUCTION_TAG, &s1.trailer).expect("verify v1 co64");
    let bytes_v1 = fs::read(&out_v1).expect("read v1 co64");
    let (off_ok_v1, off_msg_v1) = verify_offsets_bytes(&bytes_v1);
    assert!(off_ok_v1, "v1 offsets invalid: {off_msg_v1:?}");
    let (tbl_ok_v1, tbl_msg_v1) = verify_sample_tables_bytes(&bytes_v1);
    assert!(tbl_ok_v1, "v1 sample tables invalid: {tbl_msg_v1:?}");

    let out_mob = dir.path().join("zilem_co64_mobile.mp4");
    let sm = build_zilem(
        &src,
        &out_mob,
        REFERENCE_TAG,
        ZilemVariant::Tail,
        Some("zilem_co64_mobile.mp4"),
        None,
        |_| {},
    )
    .expect("zilem mobile co64");
    verify_zilem_tail_output(&src, &out_mob, REFERENCE_TAG, &sm.trailer).expect("verify tail co64");
    let bytes_mob = fs::read(&out_mob).expect("read mobile co64");
    let (off_ok_mob, off_msg_mob) = verify_offsets_bytes(&bytes_mob);
    assert!(off_ok_mob, "mobile offsets invalid: {off_msg_mob:?}");
    let (tbl_ok_mob, tbl_msg_mob) = verify_sample_tables_bytes(&bytes_mob);
    assert!(tbl_ok_mob, "mobile sample tables invalid: {tbl_msg_mob:?}");
}

#[test]
fn patcher_naming_backup_and_undo_work() {
    let dir = TempDirGuard::new("x1t_patcher");
    let src = dir.path().join("clip.mp4");
    fs::write(&src, build_synthetic_mp4(true)).expect("write src");

    let rendered = render_filename_template(
        "{name}_{fps}fps_{platform}",
        "clip",
        60,
        60000,
        "tiktok",
        "zilem-mobile",
    );
    assert_eq!(rendered, "clip_60fps_tiktok");

    let mut req = PatchRequest::with_defaults(
        src.clone(),
        dir.path().to_path_buf(),
        60_000,
        "zilem-mobile".into(),
    );
    req.verify_after = true;
    req.backup_original = true;
    req.overwrite = true;

    let base = output_base_for(&req);
    assert_eq!(base, dir.path().join("clip_X1T.mp4"));

    // Run patch via patch()
    let mut events = Vec::new();
    let res1 = patch(&req, None, |ev| events.push(ev), None, None).expect("patch 1");
    assert!(res1.output.is_file());
    assert!(res1.backup_path.is_none());

    // Overwrite existing output -> creates .bak
    let res2 = patch(&req, None, |_| {}, None, None).expect("patch 2");
    assert!(res2.backup_path.is_some());
    let bak = backup_existing_output(&res2.output).expect("bak");
    assert!(bak.is_file());

    // Auto-rename check
    req.overwrite = false;
    req.auto_rename = true;
    let renamed = output_path_for(&req, None).expect("renamed");
    assert_eq!(renamed, dir.path().join("clip_X1T (1).mp4"));

    // History + undo against isolated temp history file
    let hist_file = dir.path().join("job_history.json");
    fs::write(&res2.output, b"NEW_DATA").expect("write new");
    let bak_for_undo = dir.path().join("clip_X1T.mp4.undo.bak");
    fs::write(&bak_for_undo, b"ORIGINAL_DATA").expect("write bak");
    let rec = record_job(
        &src,
        &res2.output,
        Some(&bak_for_undo),
        60_000,
        "zilem-mobile",
        "generic",
        Some(&hist_file),
    )
    .expect("record");

    let rolled = undo_job(Some(&rec.job_id), Some(&hist_file)).expect("undo");
    assert!(rolled.rolled_back);
    assert_eq!(
        fs::read(&res2.output).expect("read restored"),
        b"ORIGINAL_DATA"
    );
    let loaded = load_history(Some(&hist_file), 10);
    assert_eq!(loaded.len(), 1);
    assert!(loaded[0].rolled_back);
    let _ = PatchEvent::Progress(1.0);
}

#[test]
fn haze_variant_builds_clean_faststart_and_strips_btrt() {
    let dir = TempDirGuard::new("x1t_haze");
    let src = dir.path().join("src_btrt.mp4");

    // Inject 20-byte btrt boxes into both avc1 and mp4a sample entries inside moov of build_synthetic_mp4(false)
    let mut raw = build_synthetic_mp4(false);
    let btrt = build_box(b"btrt", &[0u8; 12], false);
    assert_eq!(btrt.len(), 20);
    let moov_start = raw.windows(4).position(|w| w == b"moov").expect("moov") - 4;
    for marker in [b"avc1", b"mp4a"] {
        let rel = raw[moov_start..]
            .windows(4)
            .position(|w| w == marker)
            .expect("sample entry");
        let pos = moov_start + rel;
        let entry_start = pos - 4;
        let entry_sz =
            u32::from_be_bytes(raw[entry_start..entry_start + 4].try_into().unwrap()) as usize;
        let entry_end = entry_start + entry_sz;
        let new_sz = (entry_sz + btrt.len()) as u32;
        raw[entry_start..entry_start + 4].copy_from_slice(&new_sz.to_be_bytes());
        raw.splice(entry_end..entry_end, btrt.iter().copied());
    }
    // Fix parent stsd, stbl, minf, mdia, trak, moov box sizes after inserting 40 bytes
    fn fix_moov_sizes(buf: &mut [u8]) {
        // Walk from ftyp + mdat to moov
        let mut p = 0usize;
        while p + 8 <= buf.len() {
            let sz = u32::from_be_bytes(buf[p..p + 4].try_into().unwrap()) as usize;
            if &buf[p + 4..p + 8] == b"moov" {
                let actual = (buf.len() - p) as u32;
                buf[p..p + 4].copy_from_slice(&actual.to_be_bytes());
                fix_children(&mut buf[p + 8..]);
                break;
            }
            p += sz;
        }
    }
    fn fix_children(slice: &mut [u8]) {
        let mut p = 0usize;
        while p + 8 <= slice.len() {
            let typ = [slice[p + 4], slice[p + 5], slice[p + 6], slice[p + 7]];
            let orig_sz = u32::from_be_bytes(slice[p..p + 4].try_into().unwrap()) as usize;
            let sz = if matches!(&typ, b"trak" | b"mdia" | b"minf" | b"stbl" | b"stsd") {
                // Recompute from known delta or find next sibling: only moov/trak/mdia/minf/stbl/stsd grew by 20 each
                if &typ == b"stsd" {
                    let entry_cnt = u32::from_be_bytes(slice[p + 12..p + 16].try_into().unwrap());
                    assert_eq!(entry_cnt, 1);
                    let entry_sz =
                        u32::from_be_bytes(slice[p + 16..p + 20].try_into().unwrap()) as usize;
                    let fixed = 16 + entry_sz;
                    slice[p..p + 4].copy_from_slice(&(fixed as u32).to_be_bytes());
                    fixed
                } else {
                    // For trak/mdia/minf/stbl, they grew by 20 bytes because each contains one stsd
                    let fixed = orig_sz + 20;
                    slice[p..p + 4].copy_from_slice(&(fixed as u32).to_be_bytes());
                    fix_children(&mut slice[p + 8..p + fixed]);
                    fixed
                }
            } else {
                orig_sz
            };
            p += sz;
        }
    }
    fix_moov_sizes(&mut raw);
    fs::write(&src, &raw).expect("write src with btrt");

    let out = dir.path().join("out_haze.mp4");
    let stats = build_haze(&src, &out, HAZE_TAG, None, |_| {}).expect("build_haze");
    assert!(stats.trailer.is_empty());
    assert!(stats.new_track_id.is_some());
    assert_eq!(stats.audio_chunks_after, stats.audio_chunks_before + 2);
    assert_eq!(stats.audio_samples_after, stats.audio_samples_before + 17);
    verify_haze_output(&src, &out, HAZE_TAG).expect("verify_haze_output");

    let bytes = fs::read(&out).expect("read out_haze");
    let top = parse_raw_atoms(&bytes, 0, None);
    let types: Vec<&[u8]> = top.iter().map(|a| a.typ.as_slice()).collect();
    assert_eq!(types, vec![b"ftyp", b"mdat", b"free", b"mdat", b"moov"]);
    assert_eq!(top[3].size, 110);
    assert!(bytes[top[4].start..].windows(4).any(|w| w == b"btrt"));
    let (off_ok, off_msg) = verify_offsets_bytes(&bytes);
    assert!(off_ok, "haze offsets invalid: {off_msg:?}");
    let (tbl_ok, tbl_msg) = verify_sample_tables_bytes(&bytes);
    assert!(tbl_ok, "haze sample tables invalid: {tbl_msg:?}");

    // Verify exact container parity with build_zilem (V1) aside from the preset tag string
    let zout = dir.path().join("out_zilem_cmp.mp4");
    let zstats = build_zilem(&src, &zout, HAZE_TAG, ZilemVariant::V1, None, None, |_| {})
        .expect("build_zilem parity");
    assert_eq!(stats.output_size, zstats.output_size);
    assert_eq!(stats.moov_size, zstats.moov_size);
    assert_eq!(stats.new_track_id, zstats.new_track_id);
    assert_eq!(bytes, fs::read(&zout).expect("read zout"));

    // Verify 2-stage x1t-haze requires FFmpeg via patch(), while pure-Rust build_haze works above.
    let out2 = dir.path().join("src_btrt_haze.mp4");
    let mut req = PatchRequest::with_defaults(
        src.clone(),
        dir.path().to_path_buf(),
        60_000,
        "x1t-haze".into(),
    );
    req.verify_after = true;
    req.overwrite = true;
    assert_eq!(output_base_for(&req), out2);
    let err = patch(&req, None, |_| {}, None, None).expect_err("x1t-haze requires ffmpeg");
    assert!(
        err.to_string().contains("requires FFmpeg"),
        "unexpected error: {err}"
    );

    // Verify zilem direct container patch without FFmpeg (ZilemVariant::V1)
    let mut zreq = PatchRequest::with_defaults(
        src.clone(),
        dir.path().to_path_buf(),
        60_000,
        "zilem".into(),
    );
    zreq.verify_after = true;
    zreq.overwrite = true;
    let zres = patch(&zreq, None, |_| {}, None, None).expect("zilem direct patch without ffmpeg");
    assert!(zres.output.is_file());
}

#[test]
fn haze_patches_interleaved_varying_size_audio_tail_in_place() {
    let dir = TempDirGuard::new("x1t_haze_interleaved");
    let src = dir.path().join("interleaved.mp4");

    let ftyp = build_box(b"ftyp", b"isom\x00\x00\x02\x00isomiso2avc1mp41", false);
    let a_sizes: [u32; 6] = [24, 28, 32, 48, 20, 64];
    let v_sizes: [u32; 2] = [40, 50];

    let mut mdat_payload = Vec::new();
    let a_chunk0_rel = mdat_payload.len() as u64;
    for &sz in &a_sizes[..2] {
        mdat_payload.extend(std::iter::repeat_n(0xaa, sz as usize));
    }
    let v_chunk0_rel = mdat_payload.len() as u64;
    mdat_payload.extend(std::iter::repeat_n(0x11, v_sizes[0] as usize));
    let a_chunk1_rel = mdat_payload.len() as u64;
    mdat_payload.extend(std::iter::repeat_n(0xbb, a_sizes[2] as usize));
    let a_chunk2_rel = mdat_payload.len() as u64;
    mdat_payload.extend(std::iter::repeat_n(0xcc, a_sizes[3] as usize));
    let v_chunk1_rel = mdat_payload.len() as u64;
    mdat_payload.extend(std::iter::repeat_n(0x22, v_sizes[1] as usize));
    let a_chunk3_rel = mdat_payload.len() as u64;
    for &sz in &a_sizes[4..] {
        mdat_payload.extend(std::iter::repeat_n(0xdd, sz as usize));
    }
    let mdat = build_box(b"mdat", &mdat_payload, false);

    let base_data = (ftyp.len() + 8) as u64;
    let mut v_stbl = Vec::new();
    v_stbl.extend_from_slice(&build_avc1_stsd(1080, 1920));
    v_stbl.extend_from_slice(&build_stts(&[(2, 1000)]));
    v_stbl.extend_from_slice(&build_stsc(&[(1, 1, 1)]));
    v_stbl.extend_from_slice(&build_stsz(&v_sizes));
    v_stbl.extend_from_slice(&build_stco_or_co64(
        &[base_data + v_chunk0_rel, base_data + v_chunk1_rel],
        false,
    ));
    let mut v_mdia_p = Vec::new();
    v_mdia_p.extend_from_slice(&build_mdhd(30_000, 2000));
    v_mdia_p.extend_from_slice(&build_hdlr(b"vide"));
    v_mdia_p.extend_from_slice(&build_box(
        b"minf",
        &build_box(b"stbl", &v_stbl, false),
        false,
    ));
    let mut v_trak_p = Vec::new();
    v_trak_p.extend_from_slice(&build_tkhd(1, 67, 1080, 1920));
    v_trak_p.extend_from_slice(&build_box(b"mdia", &v_mdia_p, false));

    let mut a_stbl = Vec::new();
    a_stbl.extend_from_slice(&build_mp4a_stsd());
    a_stbl.extend_from_slice(&build_stts(&[(6, 1024)]));
    a_stbl.extend_from_slice(&build_stsc(&[(1, 2, 1), (2, 1, 1), (4, 2, 1)]));
    a_stbl.extend_from_slice(&build_stsz(&a_sizes));
    a_stbl.extend_from_slice(&build_stco_or_co64(
        &[
            base_data + a_chunk0_rel,
            base_data + a_chunk1_rel,
            base_data + a_chunk2_rel,
            base_data + a_chunk3_rel,
        ],
        false,
    ));
    let mut a_mdia_p = Vec::new();
    a_mdia_p.extend_from_slice(&build_mdhd(48_000, 6144));
    a_mdia_p.extend_from_slice(&build_hdlr(b"soun"));
    a_mdia_p.extend_from_slice(&build_box(
        b"minf",
        &build_box(b"stbl", &a_stbl, false),
        false,
    ));
    let mut a_trak_p = Vec::new();
    a_trak_p.extend_from_slice(&build_tkhd(2, 128, 0, 0));
    a_trak_p.extend_from_slice(&build_box(b"mdia", &a_mdia_p, false));

    let mut moov_p = Vec::new();
    moov_p.extend_from_slice(&build_mvhd(1000, 128, 3));
    moov_p.extend_from_slice(&build_box(b"trak", &v_trak_p, false));
    moov_p.extend_from_slice(&build_box(b"trak", &a_trak_p, false));
    let moov = build_box(b"moov", &moov_p, false);

    let mut raw = Vec::new();
    raw.extend_from_slice(&ftyp);
    raw.extend_from_slice(&mdat);
    raw.extend_from_slice(&moov);
    fs::write(&src, &raw).expect("write interleaved src");

    let out = dir.path().join("interleaved_haze.mp4");
    let stats = build_haze(&src, &out, HAZE_TAG, None, |_| {}).expect("build_haze");
    assert_eq!(stats.audio_chunks_before, 4);
    assert_eq!(stats.audio_chunks_after, 6);
    assert_eq!(stats.audio_samples_after, stats.audio_samples_before + 17);
    verify_haze_output(&src, &out, HAZE_TAG).expect("verify interleaved haze");

    let out_bytes = fs::read(&out).expect("read interleaved out");
    let (off_ok, off_msg) = verify_offsets_bytes(&out_bytes);
    assert!(off_ok, "offsets invalid: {off_msg:?}");
    let (tbl_ok, tbl_msg) = verify_sample_tables_bytes(&out_bytes);
    assert!(tbl_ok, "sample tables invalid: {tbl_msg:?}");

    let top = parse_raw_atoms(&out_bytes, 0, None);
    let out_mdat = &out_bytes[top[1].start + top[1].header_size..top[1].start + top[1].size];
    assert_eq!(out_mdat, mdat_payload.as_slice());
    assert_eq!(top[3].typ, *b"mdat");
    assert_eq!(top[3].size, 110);
    assert_eq!(top[4].typ, *b"moov");
}

#[test]
fn haze_strategy_builds_2pass_abr_16617k_ffmpeg_args() {
    let haze = get_strategy("x1t-haze").expect("x1t-haze strategy");
    assert!(!haze.direct);
    assert_eq!(haze.label, "X1T Haze");

    let req = PatchRequest::with_defaults(
        PathBuf::from("input.mp4"),
        PathBuf::from("out"),
        60_000,
        "x1t-haze".into(),
    );
    let passlog = Path::new("tmp/x1t-haze-test-prefix");
    let passlog_s = passlog.to_string_lossy().into_owned();
    let out = Path::new("out/haze-enc.mp4");
    let mut info = VideoInfo {
        path: PathBuf::from("input.mp4"),
        codec: "h264".into(),
        width: 1080,
        height: 1920,
        avg_fps: 60.0,
        r_fps: 60.0,
        duration_s: 10.0,
        timescale: 60_000,
        nb_frames: Some(600),
        has_audio: true,
        stream_count: 2,
        audio_codec: Some("aac".into()),
        bit_rate: Some(16_000_000),
        audio_sample_rate: Some(48_000),
        audio_channels: Some(2),
        format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
        color_primaries: Some("bt709".into()),
        color_transfer: Some("bt709".into()),
        color_space: Some("bt709".into()),
        color_range: Some("tv".into()),
        pix_fmt: Some("yuv420p".into()),
        file_size_bytes: Some(20_000_000),
    };

    assert!(build_ffmpeg_args(haze, &req, &info, out).is_err());
    assert!(build_haze_pass_ffmpeg_args(&req, &info, 3, passlog, out).is_err());

    let has_pair =
        |list: &[String], k: &str, v: &str| list.windows(2).any(|w| w[0] == k && w[1] == v);
    let tv_vf = "scale=trunc(iw/2)*2:trunc(ih/2)*2,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv,setsar=1";
    let pc_vf = "scale=trunc(iw/2)*2:trunc(ih/2)*2:in_range=pc:out_range=tv:out_color_matrix=bt709,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv,setsar=1";

    let pass1 = build_haze_pass_ffmpeg_args(&req, &info, 1, passlog, out).expect("haze pass 1");
    for (k, v) in [
        ("-vf", tv_vf),
        ("-c:v", "libx264"),
        ("-preset", "faster"),
        ("-b:v", "16617k"),
        ("-pass", "1"),
        ("-passlogfile", passlog_s.as_str()),
        ("-profile:v", "high"),
        ("-level:v", "4.2"),
        ("-pix_fmt", "yuv420p"),
        ("-g", "250"),
        ("-keyint_min", "25"),
        ("-sc_threshold", "40"),
        ("-bf", "3"),
        ("-r", "60"),
        ("-fps_mode", "cfr"),
        ("-color_primaries", "bt709"),
        ("-color_trc", "bt709"),
        ("-colorspace", "bt709"),
        ("-color_range", "tv"),
        ("-f", "null"),
    ] {
        assert!(has_pair(&pass1, k, v), "missing {k} {v} in {pass1:?}");
    }
    assert!(pass1.iter().any(|a| a == "-an"));
    assert_eq!(pass1.last().map(String::as_str), Some(haze_null_sink()));
    for forbidden in ["-crf", "-maxrate", "-bufsize", "-af", "-tune", "-c:a"] {
        assert!(
            !pass1
                .iter()
                .any(|a| a == forbidden || a.contains("loudnorm")),
            "unexpected {forbidden} in {pass1:?}"
        );
    }

    let pass2 = build_haze_pass_ffmpeg_args(&req, &info, 2, passlog, out).expect("haze pass 2");
    for (k, v) in [
        ("-vf", tv_vf),
        ("-c:v", "libx264"),
        ("-preset", "faster"),
        ("-b:v", "16617k"),
        ("-pass", "2"),
        ("-passlogfile", passlog_s.as_str()),
        ("-profile:v", "high"),
        ("-level:v", "4.2"),
        ("-pix_fmt", "yuv420p"),
        ("-g", "250"),
        ("-keyint_min", "25"),
        ("-sc_threshold", "40"),
        ("-bf", "3"),
        ("-r", "60"),
        ("-fps_mode", "cfr"),
        ("-color_primaries", "bt709"),
        ("-color_trc", "bt709"),
        ("-colorspace", "bt709"),
        ("-color_range", "tv"),
        ("-bsf:v", "filter_units=remove_types=6"),
        ("-c:a", "aac"),
        ("-b:a", "164k"),
        ("-ar", "48000"),
        ("-ac", "2"),
        ("-movflags", "+faststart"),
    ] {
        assert!(has_pair(&pass2, k, v), "missing {k} {v} in {pass2:?}");
    }
    for forbidden in ["-crf", "-maxrate", "-bufsize", "-af", "-tune"] {
        assert!(
            !pass2
                .iter()
                .any(|a| a == forbidden || a.contains("loudnorm")),
            "unexpected {forbidden} in {pass2:?}"
        );
    }

    info.color_range = Some("pc".into());
    let pc_args = build_haze_pass_ffmpeg_args(&req, &info, 2, passlog, out).expect("haze pc args");
    assert!(has_pair(&pc_args, "-vf", pc_vf));

    info.color_range = None;
    info.pix_fmt = Some("yuvj420p".into());
    let yuvj_args =
        build_haze_pass_ffmpeg_args(&req, &info, 2, passlog, out).expect("haze yuvj args");
    assert!(has_pair(&yuvj_args, "-vf", pc_vf));

    info.has_audio = false;
    let no_audio =
        build_haze_pass_ffmpeg_args(&req, &info, 2, passlog, out).expect("haze no-audio args");
    assert!(no_audio.iter().any(|a| a == "-an"));
    assert!(!no_audio.iter().any(|a| a == "-c:a"));
}

#[test]
fn haze_pass_log_guard_cleans_up_logs_on_drop_and_error() {
    let dir = TempDirGuard::new("x1t_haze_passlog");
    let prefix = dir.path().join("job_abc123");
    let log0 = PathBuf::from(format!("{}-0.log", prefix.to_string_lossy()));
    let mbtree = PathBuf::from(format!("{}-0.log.mbtree", prefix.to_string_lossy()));
    let log_temp = PathBuf::from(format!("{}-0.log.temp", prefix.to_string_lossy()));
    let mbtree_temp = PathBuf::from(format!("{}-0.log.mbtree.temp", prefix.to_string_lossy()));

    // Normal scope exit
    {
        let guard = PassLogGuard::new(prefix.clone());
        assert_eq!(guard.prefix(), prefix.as_path());
        fs::write(&log0, b"pass1 stats").expect("write log0");
        fs::write(&mbtree, b"mbtree data").expect("write mbtree");
        fs::write(&log_temp, b"partial log").expect("write log temp");
        fs::write(&mbtree_temp, b"partial mbtree").expect("write mbtree temp");
        assert!(log0.is_file() && mbtree.is_file());
    }
    assert!(!log0.exists());
    assert!(!mbtree.exists());
    assert!(!log_temp.exists());
    assert!(!mbtree_temp.exists());

    // Early error return
    fn simulate_error(prefix: PathBuf, log0: &Path, mbtree: &Path) -> Result<(), &'static str> {
        let _guard = PassLogGuard::new(prefix);
        fs::write(log0, b"pass1 stats").expect("write log0");
        fs::write(mbtree, b"mbtree data").expect("write mbtree");
        Err("simulated cancel/error")
    }
    let res = simulate_error(prefix, &log0, &mbtree);
    assert!(res.is_err());
    assert!(!log0.exists());
    assert!(!mbtree.exists());
}

#[test]
fn zilem_strategy_builds_quality_x264_ffmpeg_args() {
    let zilem = get_strategy("zilem").expect("zilem strategy");
    assert!(zilem.direct);
    assert_eq!(zilem.label, "X1T Zilem");
    assert!(get_strategy("zilem-mobile").expect("zilem-mobile").direct);
    assert!(get_strategy("zilem-v3").expect("zilem-v3").direct);

    let req = PatchRequest::with_defaults(
        PathBuf::from("input.mp4"),
        PathBuf::from("out"),
        60_000,
        "zilem".into(),
    );
    let out = Path::new("out/encoded.mp4");

    let mut info = VideoInfo {
        path: PathBuf::from("input.mp4"),
        codec: "h264".into(),
        width: 1080,
        height: 1920,
        avg_fps: 60.0,
        r_fps: 60.0,
        duration_s: 10.0,
        timescale: 60_000,
        nb_frames: Some(600),
        has_audio: true,
        stream_count: 2,
        audio_codec: Some("aac".into()),
        bit_rate: Some(8_000_000),
        audio_sample_rate: Some(48_000),
        audio_channels: Some(2),
        format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
        color_primaries: Some("bt709".into()),
        color_transfer: Some("bt709".into()),
        color_space: Some("bt709".into()),
        color_range: Some("tv".into()),
        pix_fmt: Some("yuv420p".into()),
        file_size_bytes: Some(10_000_000),
    };

    let args = build_ffmpeg_args(zilem, &req, &info, out).expect("zilem ffmpeg args");
    let has_pair = |k: &str, v: &str| args.windows(2).any(|w| w[0] == k && w[1] == v);
    for (k, v) in [
        ("-c:v", "libx264"),
        ("-preset", "fast"),
        ("-crf", "18"),
        ("-profile:v", "high"),
        ("-level:v", "4.2"),
        ("-pix_fmt", "yuv420p"),
        ("-g", "250"),
        ("-bf", "3"),
        ("-r", "60"),
        ("-fps_mode", "cfr"),
        ("-color_primaries", "bt709"),
        ("-color_trc", "bt709"),
        ("-colorspace", "bt709"),
        ("-color_range", "tv"),
        ("-c:a", "aac"),
        ("-b:a", "196k"),
        ("-ar", "48000"),
        ("-ac", "2"),
        ("-af", "loudnorm=I=-14:TP=-1.4:LRA=10"),
        ("-movflags", "+faststart"),
    ] {
        assert!(has_pair(k, v), "missing {k} {v} in {args:?}");
    }
    for forbidden in ["-maxrate", "-bufsize", "-b:v", "-tune"] {
        assert!(
            !args.iter().any(|a| a == forbidden),
            "unexpected {forbidden} in {args:?}"
        );
    }

    info.has_audio = false;
    let no_audio_args = build_ffmpeg_args(zilem, &req, &info, out).expect("zilem no-audio args");
    assert!(no_audio_args.iter().any(|a| a == "-an"));
    assert!(!no_audio_args.iter().any(|a| a == "-af"));
}

#[test]
fn haze_nvenc_args_include_gpu_encoder_and_color_tags() {
    let req = PatchRequest::with_defaults(
        PathBuf::from("input.mp4"),
        PathBuf::from("out"),
        60_000,
        "x1t-haze".into(),
    );
    let out = Path::new("out/haze-nvenc.mp4");
    let mut info = VideoInfo {
        path: PathBuf::from("input.mp4"),
        codec: "h264".into(),
        width: 1080,
        height: 1920,
        avg_fps: 60.0,
        r_fps: 60.0,
        duration_s: 10.0,
        timescale: 60_000,
        nb_frames: Some(600),
        has_audio: true,
        stream_count: 2,
        audio_codec: Some("aac".into()),
        bit_rate: Some(16_000_000),
        audio_sample_rate: Some(48_000),
        audio_channels: Some(2),
        format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
        color_primaries: Some("bt709".into()),
        color_transfer: Some("bt709".into()),
        color_space: Some("bt709".into()),
        color_range: Some("tv".into()),
        pix_fmt: Some("yuv420p".into()),
        file_size_bytes: Some(20_000_000),
    };

    let args = build_haze_nvenc_ffmpeg_args(&req, &info, out).expect("haze nvenc args");
    let has_pair =
        |list: &[String], k: &str, v: &str| list.windows(2).any(|w| w[0] == k && w[1] == v);
    for (k, v) in [
        ("-c:v", "h264_nvenc"),
        ("-preset", "p5"),
        ("-tune", "hq"),
        ("-rc", "vbr"),
        ("-multipass", "fullres"),
        ("-b:v", "16617k"),
        ("-maxrate", "26700k"),
        ("-bufsize", "33234k"),
        ("-spatial-aq", "1"),
        ("-temporal-aq", "1"),
        ("-rc-lookahead", "32"),
        ("-profile:v", "high"),
        ("-level:v", "4.2"),
        ("-pix_fmt", "yuv420p"),
        ("-g", "250"),
        ("-bf", "3"),
        ("-r", "60"),
        ("-fps_mode", "cfr"),
        ("-color_primaries", "bt709"),
        ("-color_trc", "bt709"),
        ("-colorspace", "bt709"),
        ("-color_range", "tv"),
        ("-bsf:v", "filter_units=remove_types=6"),
        ("-c:a", "aac"),
        ("-b:a", "164k"),
        ("-ar", "48000"),
        ("-ac", "2"),
        ("-movflags", "+faststart"),
        ("-progress", "pipe:1"),
    ] {
        assert!(has_pair(&args, k, v), "missing {k} {v} in {args:?}");
    }
    for forbidden in ["-cq", "-af"] {
        assert!(
            !args
                .iter()
                .any(|a| a == forbidden || a.contains("loudnorm")),
            "unexpected {forbidden} in {args:?}"
        );
    }

    info.has_audio = false;
    let no_audio = build_haze_nvenc_ffmpeg_args(&req, &info, out).expect("haze nvenc no audio");
    assert!(no_audio.iter().any(|a| a == "-an"));
    assert!(!no_audio.iter().any(|a| a == "-c:a"));
}

#[test]
fn haze_direct_mode_runs_without_ffmpeg_and_rejects_non_h264() {
    let dir = TempDirGuard::new("x1t_haze_direct");
    let src_h264 = dir.path().join("src_h264.mp4");
    let h264_bytes = build_synthetic_mp4(false);
    fs::write(&src_h264, &h264_bytes).expect("write h264 src");

    let mut req = PatchRequest::with_defaults(
        src_h264.clone(),
        dir.path().to_path_buf(),
        60_000,
        "x1t-haze".into(),
    );
    req.haze_mode = HazeMode::Direct;
    req.verify_after = true;
    req.overwrite = true;

    let res = patch(&req, None, |_| {}, None, None).expect("haze direct without ffmpeg");
    assert!(res.output.is_file());
    verify_haze_output(&src_h264, &res.output, HAZE_TAG).expect("verify direct haze output");

    // Mutate sample entry codec in stsd (inside moov, not ftyp brand) from avc1 to hvc1
    let mut hevc_bytes = h264_bytes;
    let moov_pos = hevc_bytes
        .windows(4)
        .position(|w| w == b"moov")
        .expect("moov box");
    let rel_avc = hevc_bytes[moov_pos..]
        .windows(4)
        .position(|w| w == b"avc1")
        .expect("avc1 sample entry");
    let avc_pos = moov_pos + rel_avc;
    hevc_bytes[avc_pos..avc_pos + 4].copy_from_slice(b"hvc1");
    let src_hevc = dir.path().join("src_hevc.mp4");
    fs::write(&src_hevc, &hevc_bytes).expect("write hevc src");

    req.src = src_hevc;
    let err = patch(&req, None, |_| {}, None, None).expect_err("direct rejects non-h264");
    let msg = err.to_string();
    assert!(
        msg.contains("Direct mode requires an H.264 source") && msg.contains("Re-encode"),
        "unexpected error: {msg}"
    );
}

#[test]
fn haze_direct_strip_args_use_lossless_copy_and_remove_sei() {
    let args = build_haze_direct_strip_ffmpeg_args(
        Path::new("input.mp4"),
        Path::new("out/haze-direct.mp4"),
    );
    let has_pair = |k: &str, v: &str| args.windows(2).any(|w| w[0] == k && w[1] == v);
    for (k, v) in [
        ("-map", "0:v:0"),
        ("-map", "0:a:0"),
        ("-c", "copy"),
        ("-bsf:v", "filter_units=remove_types=6"),
        ("-movflags", "+faststart"),
        ("-progress", "pipe:1"),
        ("-f", "mp4"),
    ] {
        assert!(has_pair(k, v), "missing {k} {v} in {args:?}");
    }
    for forbidden in ["-c:v", "-c:a", "-b:v", "-crf"] {
        assert!(
            !args.iter().any(|a| a == forbidden),
            "unexpected re-encode arg {forbidden} in {args:?}"
        );
    }
}

#[test]
fn haze_nvenc_fallback_runs_cpu_on_error_but_not_on_cancel() {
    let cancel_false = AtomicBool::new(false);
    let cancel_true = AtomicBool::new(true);

    // 1) NVENC succeeds -> Ok(true), CPU not invoked
    let mut state = (false, Vec::<String>::new());
    let used_nvenc = run_haze_nvenc_with_fallback(
        Some(&cancel_false),
        &mut state,
        |_| Ok(()),
        |(cpu_called, _)| {
            *cpu_called = true;
            Ok(())
        },
        |(_, logs), msg| logs.push(msg.to_string()),
    )
    .expect("nvenc ok");
    assert!(used_nvenc);
    assert!(!state.0);
    assert!(state.1.is_empty());

    // 2) NVENC fails without cancel -> falls back to CPU, Ok(false)
    let mut state = (false, Vec::<String>::new());
    let used_nvenc = run_haze_nvenc_with_fallback(
        Some(&cancel_false),
        &mut state,
        |_| Err(X1tError::FileOrPatch("no NVENC device".into())),
        |(cpu_called, _)| {
            *cpu_called = true;
            Ok(())
        },
        |(_, logs), msg| logs.push(msg.to_string()),
    )
    .expect("cpu fallback ok");
    assert!(!used_nvenc);
    assert!(state.0);
    assert!(state
        .1
        .iter()
        .any(|m| m.contains("falling back to CPU x264 2-pass")));

    // 3) Explicit Cancelled error -> no CPU fallback
    let mut cpu_called = false;
    let err = run_haze_nvenc_with_fallback(
        Some(&cancel_false),
        &mut cpu_called,
        |_| Err(X1tError::Cancelled),
        |called| {
            *called = true;
            Ok(())
        },
        |_, _| {},
    )
    .expect_err("cancelled");
    assert!(matches!(err, X1tError::Cancelled));
    assert!(!cpu_called);

    // 4) Non-zero exit while cancel flag is set -> no CPU fallback
    let mut cpu_called = false;
    let err = run_haze_nvenc_with_fallback(
        Some(&cancel_true),
        &mut cpu_called,
        |_| Err(X1tError::FileOrPatch("killed".into())),
        |called| {
            *called = true;
            Ok(())
        },
        |_, _| {},
    )
    .expect_err("cancelled via flag");
    assert!(matches!(err, X1tError::Cancelled));
    assert!(!cpu_called);
}
