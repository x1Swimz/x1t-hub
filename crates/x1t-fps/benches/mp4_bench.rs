use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use std::path::{Path, PathBuf};
use x1t_core::fps_types::VideoInfo;
use x1t_fps::{bxd, mp4, prober, profiles, v4};

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../benchmarks/fixtures")
        .join(name)
}

fn synthetic_moov_bytes(chunk_count: usize) -> Vec<u8> {
    let offsets: Vec<u64> = (0..chunk_count).map(|i| 4096 + (i as u64) * 512).collect();
    let stco = mp4::build_stco_or_co64(&offsets, false);
    let stts = mp4::build_stts(&[(chunk_count as u32, 1000)]);
    let stsc = mp4::build_stsc(&[(1, 1, 1)]);
    let stsz = mp4::build_stsz(&vec![512u32; chunk_count]);

    let mut stbl_payload = Vec::new();
    stbl_payload.extend_from_slice(&stts);
    stbl_payload.extend_from_slice(&stsc);
    stbl_payload.extend_from_slice(&stsz);
    stbl_payload.extend_from_slice(&stco);
    let stbl = mp4::build_box(b"stbl", &stbl_payload, false);
    let minf = mp4::build_box(b"minf", &stbl, false);

    let mut mdhd_payload = [0u8; 20];
    mdhd_payload[8..12].copy_from_slice(&30_000u32.to_be_bytes());
    mdhd_payload[12..16].copy_from_slice(&((chunk_count as u32) * 1000).to_be_bytes());
    let mdhd = mp4::build_full_box(b"mdhd", 0, 0, &mdhd_payload, false);

    let mut hdlr_payload = [0u8; 20];
    hdlr_payload[4..8].copy_from_slice(b"vide");
    let hdlr = mp4::build_full_box(b"hdlr", 0, 0, &hdlr_payload, false);

    let mut mdia_payload = Vec::new();
    mdia_payload.extend_from_slice(&mdhd);
    mdia_payload.extend_from_slice(&hdlr);
    mdia_payload.extend_from_slice(&minf);
    let mdia = mp4::build_box(b"mdia", &mdia_payload, false);
    let trak = mp4::build_box(b"trak", &mdia, false);
    mp4::build_box(b"moov", &trak, false)
}

fn synthetic_video_info() -> VideoInfo {
    VideoInfo {
        path: PathBuf::from("synthetic.mp4"),
        codec: "h264".into(),
        width: 1920,
        height: 1080,
        avg_fps: 60.0,
        r_fps: 60.0,
        duration_s: 15.0,
        timescale: 60_000,
        nb_frames: Some(900),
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
        file_size_bytes: Some(15_000_000),
    }
}

fn bench_mp4_atoms(c: &mut Criterion) {
    let mut group = c.benchmark_group("mp4_atoms");
    for &(label, frames) in &[("3s_180", 180usize), ("15s_900", 900), ("45s_2700", 2700)] {
        let moov = synthetic_moov_bytes(frames);
        group.bench_with_input(
            BenchmarkId::new("parse_raw_atoms", label),
            &moov,
            |b, data| {
                b.iter(|| {
                    let atoms = mp4::parse_raw_atoms(black_box(data), 0, None);
                    black_box(atoms.len())
                });
            },
        );

        group.bench_with_input(
            BenchmarkId::new("shift_moov_offsets", label),
            &moov,
            |b, data| {
                b.iter(|| {
                    let mut buf = data.clone();
                    if let Ok(span) = mp4::read_box(&buf, 0, buf.len()) {
                        let _ = mp4::shift_moov_chunk_offsets_inplace(&mut buf, span, 1024);
                    }
                    black_box(buf.len())
                });
            },
        );

        let deltas = vec![1000u32; frames];
        if let Ok(scale) = mp4::Frac::new(60_000, 30_000) {
            group.bench_with_input(
                BenchmarkId::new("scale_deltas_compress", label),
                &deltas,
                |b, d| {
                    b.iter(|| {
                        if let Ok(scaled) = mp4::scale_deltas(black_box(d), scale) {
                            let runs = mp4::compress_runs(&scaled);
                            black_box(runs.len());
                        }
                    });
                },
            );
        }
    }
    group.finish();
}

fn bench_readiness_and_prober(c: &mut Criterion) {
    let info = synthetic_video_info();
    c.bench_function("evaluate_readiness_tiktok", |b| {
        b.iter(|| {
            let score = profiles::evaluate_readiness(
                black_box(Some(&info)),
                Some("tiktok"),
                info.file_size_bytes,
            );
            black_box(score.score)
        });
    });

    let small = fixture_path("small_720p_3s.mp4");
    if small.is_file() {
        c.bench_function("probe_direct_small_720p", |b| {
            b.iter(|| {
                let res = prober::probe_direct(black_box(&small));
                let _ = black_box(res);
            });
        });
    }
}

fn bench_fixture_patchers(c: &mut Criterion) {
    let small = fixture_path("small_720p_3s.mp4");
    if !small.is_file() {
        return;
    }

    let tmp_dir = std::env::temp_dir().join("x1t_fps_bench_out");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let out_direct = tmp_dir.join("bench_direct.mp4");
    let out_bxd = tmp_dir.join("bench_bxd_clean.mp4");

    c.bench_function("direct_atom_small_720p", |b| {
        b.iter(|| {
            let _ = std::fs::remove_file(&out_direct);
            let res = v4::patch_video_track_timescale(
                black_box(&small),
                black_box(&out_direct),
                60_000,
                None,
            );
            let _ = black_box(res);
        });
    });

    c.bench_function("bxd_clean_small_720p", |b| {
        b.iter(|| {
            let _ = std::fs::remove_file(&out_bxd);
            let cfg = bxd::BxdConfig {
                src: &small,
                out: &out_bxd,
                target_timescale: Some(60_000),
                multiplier: 2,
                indeterminate_mvhd: false,
                preset_mode: "bxd-clean",
                padding_bytes: 0,
                max_tail_ms: 50,
            };
            let res = bxd::execute_bxd(black_box(&cfg), |_| {}, None);
            let _ = black_box(res);
        });
    });

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

criterion_group!(
    benches,
    bench_mp4_atoms,
    bench_readiness_and_prober,
    bench_fixture_patchers
);
criterion_main!(benches);
