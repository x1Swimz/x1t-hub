use rayon::prelude::*;

/// One sub-frame sample inside an output frame's shutter window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShutterSample {
    pub src_index: usize,
    pub tau: f32,
    pub weight: f32,
}

/// Compute sub-frame source indices and fractional interpolation positions `tau`
/// for output frame `out_idx` without materializing unused intermediate frames.
pub fn compute_shutter_samples(
    out_idx: usize,
    src_fps: f64,
    interp_fps: f64,
    out_fps: f64,
    weights: &[f64],
    total_src_frames: Option<usize>,
) -> Vec<ShutterSample> {
    if weights.is_empty()
        || total_src_frames == Some(0)
        || src_fps <= 0.0
        || interp_fps <= 0.0
        || out_fps <= 0.0
    {
        return Vec::new();
    }

    let t_center = (out_idx as f64) / out_fps;
    let half = (weights.len() / 2) as isize;
    let max_src = total_src_frames.and_then(|n| n.checked_sub(1));

    weights
        .iter()
        .enumerate()
        .map(|(j, &w)| {
            let offset_frames = (j as isize - half) as f64;
            let t = (t_center + offset_frames / interp_fps).max(0.0);
            let src_pos = t * src_fps;
            let mut src_index = src_pos.floor() as usize;
            let mut tau = (src_pos - src_index as f64) as f32;

            if let Some(last) = max_src {
                if src_index >= last {
                    src_index = last;
                    tau = 0.0;
                }
            }
            if tau < 1e-4 {
                tau = 0.0;
            } else if tau > 1.0 - 1e-4 {
                src_index = match max_src {
                    Some(last) if src_index + 1 >= last => last,
                    _ => src_index + 1,
                };
                tau = 0.0;
            }

            ShutterSample {
                src_index,
                tau,
                weight: w as f32,
            }
        })
        .collect()
}

/// Prevent shutter samples from crossing a hard scene cut relative to `center_src_idx`.
/// `is_cut_after(k)` returns true when there is a scene cut between source frame `k` and `k + 1`.
pub fn clamp_samples_for_scene_cuts(
    samples: &mut [ShutterSample],
    center_src_idx: usize,
    is_cut_after: impl Fn(usize) -> bool,
) {
    for sample in samples.iter_mut() {
        let mut cross_forward = None;
        if sample.src_index > center_src_idx
            || (sample.src_index == center_src_idx && sample.tau > 0.0)
        {
            let upper = if sample.tau > 0.0 {
                sample.src_index
            } else {
                sample.src_index.saturating_sub(1)
            };
            for k in center_src_idx..=upper {
                if is_cut_after(k) {
                    cross_forward = Some(k);
                    break;
                }
            }
        }
        if let Some(cut_k) = cross_forward {
            sample.src_index = cut_k;
            sample.tau = 0.0;
            continue;
        }

        if sample.src_index < center_src_idx {
            let mut cross_backward = None;
            for k in (sample.src_index..center_src_idx).rev() {
                if is_cut_after(k) {
                    cross_backward = Some(k + 1);
                    break;
                }
            }
            if let Some(anchor) = cross_backward {
                sample.src_index = anchor;
                sample.tau = 0.0;
            }
        }
    }
}

/// Reusable in-memory RGB float accumulator for temporal motion blur.
pub struct MotionBlurAccumulator {
    acc: Vec<f32>,
}

impl MotionBlurAccumulator {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            acc: vec![0.0; width * height * 3],
        }
    }

    pub fn len(&self) -> usize {
        self.acc.len()
    }

    pub fn is_empty(&self) -> bool {
        self.acc.is_empty()
    }

    pub fn reset(&mut self) {
        self.acc.fill(0.0);
    }

    /// Accumulate an RGB24 frame with optional gamma correction (`gamma == 1.0` uses fast linear add).
    pub fn accumulate_rgb24(&mut self, rgb: &[u8], weight: f32, gamma: f32) {
        debug_assert_eq!(rgb.len(), self.acc.len());
        let safe_gamma = if gamma.is_finite() {
            gamma.max(0.01)
        } else {
            1.0
        };
        let inv_255 = 1.0_f32 / 255.0_f32;
        if (safe_gamma - 1.0).abs() < 1e-4 {
            self.acc
                .par_chunks_mut(65536)
                .zip(rgb.par_chunks(65536))
                .for_each(|(a_chunk, b_chunk)| {
                    for (a, &b) in a_chunk.iter_mut().zip(b_chunk.iter()) {
                        *a += weight * (f32::from(b) * inv_255);
                    }
                });
        } else {
            self.acc
                .par_chunks_mut(65536)
                .zip(rgb.par_chunks(65536))
                .for_each(|(a_chunk, b_chunk)| {
                    for (a, &b) in a_chunk.iter_mut().zip(b_chunk.iter()) {
                        let norm = (f32::from(b) * inv_255).clamp(0.0, 1.0);
                        *a += weight * norm.powf(safe_gamma);
                    }
                });
        }
    }

    /// Accumulate a `[0.0, 1.0]` RGB f32 frame, clamping out-of-gamut values before `powf` to prevent `NaN`.
    pub fn accumulate_rgb_f32(&mut self, rgb_f32: &[f32], weight: f32, gamma: f32) {
        debug_assert_eq!(rgb_f32.len(), self.acc.len());
        let safe_gamma = if gamma.is_finite() {
            gamma.max(0.01)
        } else {
            1.0
        };
        if (safe_gamma - 1.0).abs() < 1e-4 {
            self.acc
                .par_chunks_mut(65536)
                .zip(rgb_f32.par_chunks(65536))
                .for_each(|(a_chunk, v_chunk)| {
                    for (a, &v) in a_chunk.iter_mut().zip(v_chunk.iter()) {
                        let clean = if v.is_finite() {
                            v.clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        *a += weight * clean;
                    }
                });
        } else {
            self.acc
                .par_chunks_mut(65536)
                .zip(rgb_f32.par_chunks(65536))
                .for_each(|(a_chunk, v_chunk)| {
                    for (a, &v) in a_chunk.iter_mut().zip(v_chunk.iter()) {
                        let clean = if v.is_finite() {
                            v.clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        *a += weight * clean.powf(safe_gamma);
                    }
                });
        }
    }

    /// Convert accumulated float buffer back to RGB24 `u8`.
    pub fn finish_to_rgb24(&self, out: &mut [u8], gamma: f32) {
        debug_assert_eq!(out.len(), self.acc.len());
        let safe_gamma = if gamma.is_finite() {
            gamma.max(0.01)
        } else {
            1.0
        };
        if (safe_gamma - 1.0).abs() < 1e-4 {
            out.par_chunks_mut(65536)
                .zip(self.acc.par_chunks(65536))
                .for_each(|(dst_chunk, a_chunk)| {
                    for (dst, &a) in dst_chunk.iter_mut().zip(a_chunk.iter()) {
                        let v = if a.is_finite() {
                            a.clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        *dst = (v * 255.0).round() as u8;
                    }
                });
        } else {
            let inv_gamma = 1.0 / safe_gamma;
            out.par_chunks_mut(65536)
                .zip(self.acc.par_chunks(65536))
                .for_each(|(dst_chunk, a_chunk)| {
                    for (dst, &a) in dst_chunk.iter_mut().zip(a_chunk.iter()) {
                        let v = if a.is_finite() {
                            a.clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        *dst = (v.powf(inv_gamma) * 255.0).round() as u8;
                    }
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weights::compute_weights;

    #[test]
    fn accumulator_conserves_constant_color_and_clamps_negative_gamma() {
        let mut acc = MotionBlurAccumulator::new(2, 2);
        let weights = compute_weights(5, "gaussian_sym", 2.0, 0.0, [0.0, 2.0]).unwrap();

        let frame_u8 = vec![128u8; 2 * 2 * 3];
        acc.reset();
        for &w in &weights {
            acc.accumulate_rgb24(&frame_u8, w as f32, 2.2);
        }
        let mut out = vec![0u8; 2 * 2 * 3];
        acc.finish_to_rgb24(&mut out, 2.2);
        for px in out {
            assert!((px as i32 - 128).abs() <= 1, "got {px}");
        }

        // Out-of-gamut float values must never produce NaN when gamma != 1.0.
        let bad_f32 = vec![
            -0.25_f32,
            1.4_f32,
            f32::NAN,
            0.5,
            0.5,
            0.5,
            0.0,
            1.0,
            0.25,
            -1.0,
            2.0,
            0.5,
        ];
        acc.reset();
        acc.accumulate_rgb_f32(&bad_f32, 1.0, 2.2);
        assert!(acc.acc.iter().all(|v| v.is_finite()));
        let mut out_bad = vec![0u8; 2 * 2 * 3];
        acc.finish_to_rgb24(&mut out_bad, 2.2);
        assert_eq!(out_bad[0], 0);
        assert_eq!(out_bad[1], 255);
        assert_eq!(out_bad[2], 0);
    }

    #[test]
    fn scene_cut_clamping_isolates_samples_across_cut() {
        let weights = compute_weights(5, "equal", 1.0, 0.0, [0.0, 1.0]).unwrap();
        // 60fps -> 300fps -> 60fps: output frame 2 is centered at src_index=2.
        let mut samples = compute_shutter_samples(2, 60.0, 300.0, 60.0, &weights, Some(10));
        // Cut between frame 2 and frame 3.
        clamp_samples_for_scene_cuts(&mut samples, 2, |k| k == 2);
        assert!(samples.iter().all(|s| s.src_index <= 2));
        for s in &samples {
            if s.src_index == 2 {
                assert_eq!(s.tau, 0.0);
            }
        }
    }

    #[test]
    fn demand_driven_shutter_skips_unused_subframes() {
        // 60 -> 600 -> 60 with blur_amount=0.5 uses 5 samples instead of 10.
        let weights = compute_weights(5, "equal", 1.0, 0.0, [0.0, 1.0]).unwrap();
        let samples = compute_shutter_samples(5, 60.0, 600.0, 60.0, &weights, Some(20));
        let non_zero_interp = samples.iter().filter(|s| s.tau > 0.0).count();
        assert!(non_zero_interp <= 5);
    }
}
