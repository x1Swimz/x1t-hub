use proptest::prelude::*;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use x1t_blur::pipe_io::{FrameSink, FrameSource};
use x1t_blur::BlurError;
use x1t_core::fps_types::VideoInfo;
use x1t_smooth::engine::{EngineCapabilities, InterpolationEngine};
use x1t_smooth::pipeline::run_smooth_pipeline;
use x1t_smooth::probe::{
    build_quick_picks, compute_smooth_max_multiplier, detect_vfr, probe_from_video_info,
    MAX_FPS_CAP, MAX_MULTIPLIER_CAP,
};
use x1t_smooth::settings::{
    expected_interpolated_frame_count, resolve_and_validate, GoalMode, OutputMode, SmoothSettings,
};
use x1t_smooth::SmoothError;

fn sample_info(source_fps: f64) -> VideoInfo {
    VideoInfo {
        path: PathBuf::from("clip.mp4"),
        codec: "h264".into(),
        width: 1280,
        height: 720,
        avg_fps: source_fps,
        r_fps: source_fps,
        duration_s: 2.0,
        timescale: 60000,
        nb_frames: Some((source_fps * 2.0).round() as u64),
        has_audio: true,
        stream_count: 2,
        audio_codec: Some("aac".into()),
        bit_rate: Some(8_000_000),
        audio_sample_rate: Some(48000),
        audio_channels: Some(2),
        format_name: Some("mp4".into()),
        color_primaries: None,
        color_transfer: None,
        color_space: None,
        color_range: None,
        pix_fmt: Some("yuv420p".into()),
        file_size_bytes: Some(2_000_000),
    }
}

struct VecFrameSource {
    width: usize,
    height: usize,
    frames: Vec<Vec<u8>>,
    idx: usize,
}

impl FrameSource for VecFrameSource {
    fn width(&self) -> usize {
        self.width
    }
    fn height(&self) -> usize {
        self.height
    }
    fn read_frame(&mut self, buf: &mut [u8]) -> Result<bool, BlurError> {
        if self.idx >= self.frames.len() {
            return Ok(false);
        }
        buf.copy_from_slice(&self.frames[self.idx]);
        self.idx += 1;
        Ok(true)
    }
    fn finish(self: Box<Self>) -> Result<(), BlurError> {
        Ok(())
    }
}

struct VecFrameSink {
    written: Arc<Mutex<usize>>,
}

impl FrameSink for VecFrameSink {
    fn write_frame(&mut self, _buf: &[u8]) -> Result<(), BlurError> {
        *self.written.lock().unwrap() += 1;
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), BlurError> {
        Ok(())
    }
}

struct DummyEngine;

impl InterpolationEngine for DummyEngine {
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            id: "dummy",
            active_ep: "CPU".into(),
            supports_arbitrary_timestep: true,
            has_scale05_model: true,
        }
    }
    fn interpolate_rgb24(
        &mut self,
        img0: &[u8],
        img1: &[u8],
        _width: usize,
        _height: usize,
        tau: f32,
        out_rgb24: &mut [u8],
    ) -> Result<(), SmoothError> {
        for ((d, &a), &b) in out_rgb24.iter_mut().zip(img0.iter()).zip(img1.iter()) {
            *d = (f32::from(a) * (1.0 - tau) + f32::from(b) * tau).round() as u8;
        }
        Ok(())
    }
}

proptest! {
    #[test]
    fn prop_smooth_max_multiplier_cap_and_monotonicity(
        f1 in 1.0f64..=1000.0,
        f2 in 1.0f64..=1000.0,
    ) {
        let m1 = compute_smooth_max_multiplier(f1);
        let m2 = compute_smooth_max_multiplier(f2);
        prop_assert!((1.0..=MAX_MULTIPLIER_CAP).contains(&m1));
        prop_assert!(f1 * m1 <= MAX_FPS_CAP + 1e-6);

        let (lo, hi, m_lo, m_hi) = if f1 <= f2 {
            (f1, f2, m1, m2)
        } else {
            (f2, f1, m2, m1)
        };
        let _ = (lo, hi);
        prop_assert!(m_lo >= m_hi - 1e-12);
    }

    #[test]
    fn prop_quick_picks_always_respect_cap(f in 1.0f64..=1000.0) {
        let max_m = compute_smooth_max_multiplier(f);
        let chips = build_quick_picks(f, max_m);
        for chip in chips {
            prop_assert!(chip.multiplier <= max_m + 1e-9);
            prop_assert!(f * chip.multiplier <= MAX_FPS_CAP + 1e-6);
        }
    }

    #[test]
    fn prop_detect_vfr_reflexive_and_high_timebase(
        f in 1.0f64..=1000.0,
        r_high in 241.0f64..=2000.0,
        frac in 0.01f64..=0.94,
    ) {
        prop_assert_eq!(detect_vfr(f, f), (false, None));
        let avg = r_high * frac;
        prop_assert!(detect_vfr(avg, r_high).0);
    }

    #[test]
    fn prop_resolve_and_validate_clamping_and_passthrough(
        source_fps in 1.0f64..=1500.0,
        multiplier in 1.0f64..=32.0,
    ) {
        let probe = probe_from_video_info(&sample_info(source_fps)).unwrap();

        // Passthrough (1.0x) must always succeed even when source_fps > MAX_FPS_CAP.
        let passthrough = SmoothSettings {
            output_mode: OutputMode::SmoothFps,
            goal_mode: GoalMode::Multiplier,
            multiplier: 1.0,
            ..Default::default()
        };
        let p_plan = resolve_and_validate(&probe, &passthrough, false).expect("1.0x passthrough");
        prop_assert!((p_plan.effective_multiplier - 1.0).abs() < 1e-9);

        // With clamp_to_cap = true, any valid multiplier >= 1.0 succeeds within bounds.
        let settings = SmoothSettings {
            output_mode: OutputMode::SmoothFps,
            goal_mode: GoalMode::Multiplier,
            multiplier,
            ..Default::default()
        };
        let plan = resolve_and_validate(&probe, &settings, true).expect("clamped smooth plan");
        prop_assert!(plan.effective_multiplier >= 1.0);
        prop_assert!(plan.effective_multiplier <= MAX_MULTIPLIER_CAP + 1e-9);
        prop_assert!(plan.output_fps <= MAX_FPS_CAP.max(source_fps) + 1e-6);
    }

    #[test]
    fn prop_smooth_pipeline_exact_frame_count_and_no_deadlock(
        input_frames in 0usize..=20,
        mult_hundredths in 100u32..=800,
    ) {
        let multiplier = f64::from(mult_hundredths) / 100.0;
        let width = 4usize;
        let height = 4usize;
        let frames: Vec<Vec<u8>> = (0..input_frames)
            .map(|i| vec![((i * 17) % 256) as u8; width * height * 3])
            .collect();
        let expected = expected_interpolated_frame_count(input_frames as u64, multiplier);
        let written = Arc::new(Mutex::new(0usize));
        let mut engine = DummyEngine;
        let cancel = AtomicBool::new(false);

        let stats = run_smooth_pipeline(
            Box::new(VecFrameSource {
                width,
                height,
                frames,
                idx: 0,
            }),
            Box::new(VecFrameSink {
                written: Arc::clone(&written),
            }),
            &mut engine,
            multiplier,
            true,
            0.15,
            expected,
            &cancel,
            |_| {},
        )
        .expect("pipeline must succeed");

        prop_assert_eq!(stats.input_frames, input_frames as u64);
        prop_assert_eq!(stats.output_frames, expected);
        prop_assert_eq!(stats.interpolated_frames + stats.copied_frames, stats.output_frames);
        prop_assert_eq!(*written.lock().unwrap() as u64, expected);
    }
}
