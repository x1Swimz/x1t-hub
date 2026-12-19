use crate::accumulator::{
    clamp_samples_for_scene_cuts, compute_shutter_samples, MotionBlurAccumulator,
};
use crate::pipe_io::{FrameSink, FrameSource};
use crate::rife::FrameInterpolator;
use crate::scdet::is_scene_cut;
use crate::settings::{parse_target_fps_setting, BlurSettings};
use crate::weights::compute_weights;
use crate::BlurError;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Copy)]
pub struct PipelineProgress {
    pub frame: u64,
    pub total_frames: u64,
    pub fps: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct PipelineStats {
    pub output_frames: u64,
    pub interpolated_subframes: u64,
    pub scene_cuts_detected: u64,
    pub elapsed_ms: u64,
    pub decode_ms: u64,
    pub interp_ms: u64,
    pub accum_ms: u64,
    pub encode_ms: u64,
}

struct WindowState {
    base_index: usize,
    frames: VecDeque<Vec<u8>>,
    cut_after: VecDeque<bool>,
    eof: bool,
    width: usize,
    height: usize,
    scene_detect: bool,
    sc_threshold: f32,
    scene_cuts_detected: u64,
}

impl WindowState {
    fn new(width: usize, height: usize, scene_detect: bool, sc_threshold: f32) -> Self {
        Self {
            base_index: 0,
            frames: VecDeque::new(),
            cut_after: VecDeque::new(),
            eof: false,
            width,
            height,
            scene_detect,
            sc_threshold,
            scene_cuts_detected: 0,
        }
    }

    fn ensure_loaded(
        &mut self,
        source: &mut dyn FrameSource,
        target_idx: usize,
    ) -> Result<bool, BlurError> {
        let frame_bytes = self.width * self.height * 3;
        while !self.eof && self.base_index + self.frames.len() <= target_idx {
            let mut buf = vec![0u8; frame_bytes];
            if source.read_frame(&mut buf)? {
                if let Some(prev) = self.frames.back() {
                    let cut = self.scene_detect
                        && is_scene_cut(prev, &buf, self.width, self.height, self.sc_threshold);
                    if cut {
                        self.scene_cuts_detected += 1;
                    }
                    self.cut_after.push_back(cut);
                }
                self.frames.push_back(buf);
            } else {
                self.eof = true;
            }
        }
        Ok(target_idx >= self.base_index && target_idx < self.base_index + self.frames.len())
    }

    fn get(&self, idx: usize) -> Option<&[u8]> {
        if idx < self.base_index {
            return None;
        }
        self.frames.get(idx - self.base_index).map(Vec::as_slice)
    }

    fn is_cut_after(&self, idx: usize) -> bool {
        if idx < self.base_index {
            return false;
        }
        self.cut_after
            .get(idx - self.base_index)
            .copied()
            .unwrap_or(false)
    }

    fn advance_before(&mut self, min_needed_idx: usize) {
        while self.base_index < min_needed_idx && self.frames.len() > 1 {
            self.frames.pop_front();
            self.cut_after.pop_front();
            self.base_index += 1;
        }
    }
}

/// Run the demand-driven native blur pipeline using `FrameSource`, `FrameInterpolator`, and `FrameSink`.
#[allow(clippy::too_many_arguments)]
pub fn run_native_blur_pipeline(
    mut source: Box<dyn FrameSource>,
    mut sink: Box<dyn FrameSink>,
    interpolator: Option<&mut dyn FrameInterpolator>,
    settings: &BlurSettings,
    src_fps: f64,
    total_src_frames: Option<u64>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(PipelineProgress),
) -> Result<PipelineStats, BlurError> {
    let started = Instant::now();
    let width = source.width();
    let height = source.height();
    let frame_bytes = width * height * 3;
    if frame_bytes == 0 {
        return Err(BlurError::InvalidConfig(
            "frame dimensions cannot be zero".into(),
        ));
    }

    let safe_src_fps = if src_fps > 0.0 { src_fps } else { 60.0 };
    let out_fps = if settings.blur {
        settings.blur_output_fps.max(1) as f64
    } else if settings.interpolate {
        parse_target_fps_setting(&settings.interpolated_fps, safe_src_fps)
    } else {
        safe_src_fps
    };
    let interp_fps = if settings.interpolate {
        parse_target_fps_setting(&settings.interpolated_fps, safe_src_fps).max(safe_src_fps)
    } else {
        safe_src_fps
    };

    let weights = if settings.blur && settings.blur_amount > 0.0 {
        let frame_gap = (interp_fps / out_fps).floor() as usize;
        let mut blur_frames = ((frame_gap as f64) * settings.blur_amount).floor() as usize;
        if blur_frames > 0 {
            if blur_frames.is_multiple_of(2) {
                blur_frames += 1;
            }
            compute_weights(
                blur_frames.min(127),
                &settings.blur_weighting,
                settings.blur_weighting_gaussian_std_dev,
                settings.blur_weighting_gaussian_mean,
                settings.blur_weighting_gaussian_bound,
            )
            .map_err(BlurError::InvalidConfig)?
        } else {
            vec![1.0]
        }
    } else {
        vec![1.0]
    };

    let expected_out_frames = total_src_frames
        .map(|n| ((n as f64 / safe_src_fps) * out_fps).round() as u64)
        .unwrap_or(0);

    let mut win = WindowState::new(width, height, settings.scene_detect, settings.sc_threshold);
    let mut acc = MotionBlurAccumulator::new(width, height);
    let mut out_rgb24 = vec![0u8; frame_bytes];
    let mut interp_scratch = vec![0.0_f32; frame_bytes];
    let gamma = settings.blur_gamma as f32;

    let mut interp_opt = interpolator;
    let mut interp_cache: HashMap<(usize, u32), Vec<f32>> = HashMap::new();
    let mut out_idx: usize = 0;
    let mut output_frames: u64 = 0;
    let mut interpolated_subframes: u64 = 0;
    let mut decode_ns: u128 = 0;
    let mut interp_ns: u128 = 0;
    let mut accum_ns: u128 = 0;
    let mut encode_ns: u128 = 0;

    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(BlurError::Cancelled);
        }

        let center_src_idx = (((out_idx as f64) / out_fps) * safe_src_fps).floor() as usize;
        let t_dec0 = Instant::now();
        let has_center = win.ensure_loaded(source.as_mut(), center_src_idx)?;
        decode_ns += t_dec0.elapsed().as_nanos();
        if !has_center {
            break;
        }

        let total_known = if win.eof {
            Some(win.base_index + win.frames.len())
        } else {
            total_src_frames.map(|n| n as usize)
        };

        let mut samples = compute_shutter_samples(
            out_idx,
            safe_src_fps,
            interp_fps,
            out_fps,
            &weights,
            total_known,
        );

        let max_needed = samples
            .iter()
            .map(|s| {
                if s.tau > 0.0 {
                    s.src_index + 1
                } else {
                    s.src_index
                }
            })
            .max()
            .unwrap_or(center_src_idx);
        let t_dec1 = Instant::now();
        let _ = win.ensure_loaded(source.as_mut(), max_needed)?;
        decode_ns += t_dec1.elapsed().as_nanos();

        // Clamp samples beyond true EOF if total_src_frames wasn't exact.
        let available_end = win.base_index + win.frames.len();
        if win.eof && available_end > 0 {
            let last_idx = available_end - 1;
            for s in &mut samples {
                if s.src_index >= last_idx {
                    s.src_index = last_idx;
                    s.tau = 0.0;
                }
            }
        }

        if settings.scene_detect {
            clamp_samples_for_scene_cuts(&mut samples, center_src_idx, |k| win.is_cut_after(k));
        }

        let t_acc0 = Instant::now();
        acc.reset();
        accum_ns += t_acc0.elapsed().as_nanos();

        for s in &samples {
            if s.tau <= 0.0 || interp_opt.is_none() {
                if let Some(frame) = win.get(s.src_index) {
                    let t_a = Instant::now();
                    acc.accumulate_rgb24(frame, s.weight, gamma);
                    accum_ns += t_a.elapsed().as_nanos();
                }
                continue;
            }

            let key = (s.src_index, (s.tau * 1000.0).round() as u32);
            if let Some(cached) = interp_cache.get(&key) {
                let t_a = Instant::now();
                acc.accumulate_rgb_f32(cached, s.weight, gamma);
                accum_ns += t_a.elapsed().as_nanos();
                continue;
            }

            if let (Some(f0), Some(f1), Some(interp)) = (
                win.get(s.src_index),
                win.get(s.src_index + 1),
                interp_opt.as_deref_mut(),
            ) {
                let t_i = Instant::now();
                interp.interpolate(f0, f1, width, height, s.tau, &mut interp_scratch)?;
                interp_ns += t_i.elapsed().as_nanos();
                interpolated_subframes += 1;

                let t_a = Instant::now();
                acc.accumulate_rgb_f32(&interp_scratch, s.weight, gamma);
                accum_ns += t_a.elapsed().as_nanos();
                interp_cache.insert(key, interp_scratch.clone());
            } else if let Some(frame) = win.get(s.src_index) {
                let t_a = Instant::now();
                acc.accumulate_rgb24(frame, s.weight, gamma);
                accum_ns += t_a.elapsed().as_nanos();
            }
        }

        let t_fin = Instant::now();
        acc.finish_to_rgb24(&mut out_rgb24, gamma);
        accum_ns += t_fin.elapsed().as_nanos();

        let t_enc = Instant::now();
        sink.write_frame(&out_rgb24)?;
        encode_ns += t_enc.elapsed().as_nanos();
        output_frames += 1;
        out_idx += 1;

        let min_future_src =
            ((((out_idx as f64) / out_fps) * safe_src_fps).floor() as usize).saturating_sub(2);
        win.advance_before(min_future_src);
        interp_cache.retain(|&(idx, _), _| idx >= win.base_index);

        let secs = started.elapsed().as_secs_f64().max(0.001);
        on_progress(PipelineProgress {
            frame: output_frames,
            total_frames: expected_out_frames,
            fps: output_frames as f64 / secs,
        });
    }

    let t_end_dec = Instant::now();
    source.finish()?;
    decode_ns += t_end_dec.elapsed().as_nanos();

    let t_end_enc = Instant::now();
    sink.finish()?;
    encode_ns += t_end_enc.elapsed().as_nanos();

    Ok(PipelineStats {
        output_frames,
        interpolated_subframes,
        scene_cuts_detected: win.scene_cuts_detected,
        elapsed_ms: started.elapsed().as_millis() as u64,
        decode_ms: (decode_ns / 1_000_000) as u64,
        interp_ms: (interp_ns / 1_000_000) as u64,
        accum_ms: (accum_ns / 1_000_000) as u64,
        encode_ms: (encode_ns / 1_000_000) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct VecSource {
        width: usize,
        height: usize,
        frames: Vec<Vec<u8>>,
        pos: usize,
    }

    impl FrameSource for VecSource {
        fn width(&self) -> usize {
            self.width
        }
        fn height(&self) -> usize {
            self.height
        }
        fn read_frame(&mut self, buf: &mut [u8]) -> Result<bool, BlurError> {
            if self.pos >= self.frames.len() {
                return Ok(false);
            }
            buf.copy_from_slice(&self.frames[self.pos]);
            self.pos += 1;
            Ok(true)
        }
        fn finish(self: Box<Self>) -> Result<(), BlurError> {
            Ok(())
        }
    }

    struct VecSink {
        frames: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl FrameSink for VecSink {
        fn write_frame(&mut self, buf: &[u8]) -> Result<(), BlurError> {
            self.frames.lock().unwrap().push(buf.to_vec());
            Ok(())
        }
        fn finish(self: Box<Self>) -> Result<(), BlurError> {
            Ok(())
        }
    }

    struct LinearMockInterpolator;

    impl FrameInterpolator for LinearMockInterpolator {
        fn interpolate(
            &mut self,
            img0_rgb24: &[u8],
            img1_rgb24: &[u8],
            _width: usize,
            _height: usize,
            tau: f32,
            out_rgb_f32: &mut [f32],
        ) -> Result<(), BlurError> {
            for ((dst, &a), &b) in out_rgb_f32.iter_mut().zip(img0_rgb24).zip(img1_rgb24) {
                let fa = f32::from(a) / 255.0;
                let fb = f32::from(b) / 255.0;
                *dst = fa * (1.0 - tau) + fb * tau;
            }
            Ok(())
        }
    }

    #[test]
    fn synthetic_pipeline_blurs_and_respects_scene_cut_and_cancel() {
        let w = 8;
        let h = 8;
        // 6 frames: frames 0..3 are dark (20), frames 3..6 are bright (240) -> hard cut between 2 and 3.
        let mut frames = Vec::new();
        for i in 0..6 {
            let val = if i < 3 { 20u8 } else { 240u8 };
            frames.push(vec![val; w * h * 3]);
        }

        let out_store = Arc::new(Mutex::new(Vec::new()));
        let source = Box::new(VecSource {
            width: w,
            height: h,
            frames: frames.clone(),
            pos: 0,
        });
        let sink = Box::new(VecSink {
            frames: Arc::clone(&out_store),
        });
        let mut interp = LinearMockInterpolator;
        let settings = BlurSettings {
            interpolate: true,
            interpolated_fps: "5x".to_string(),
            blur: true,
            blur_output_fps: 60,
            blur_amount: 1.0,
            scene_detect: true,
            sc_threshold: 0.15,
            ..Default::default()
        };

        let cancel = AtomicBool::new(false);
        let stats = run_native_blur_pipeline(
            source,
            sink,
            Some(&mut interp),
            &settings,
            60.0,
            Some(6),
            &cancel,
            |_| {},
        )
        .expect("pipeline succeeds");

        assert_eq!(stats.output_frames, 6);
        assert_eq!(stats.scene_cuts_detected, 1);
        let written = out_store.lock().unwrap();
        assert_eq!(written.len(), 6);
        // Frame 2 (before cut) must remain purely 20, frame 3 (after cut) must remain purely 240.
        assert_eq!(written[2][0], 20);
        assert_eq!(written[3][0], 240);

        // Cancellation test.
        let cancel_flag = AtomicBool::new(true);
        let source2 = Box::new(VecSource {
            width: w,
            height: h,
            frames,
            pos: 0,
        });
        let sink2 = Box::new(VecSink {
            frames: Arc::new(Mutex::new(Vec::new())),
        });
        let err = run_native_blur_pipeline(
            source2,
            sink2,
            None,
            &settings,
            60.0,
            Some(6),
            &cancel_flag,
            |_| {},
        )
        .unwrap_err();
        assert!(matches!(err, BlurError::Cancelled));
    }
}
