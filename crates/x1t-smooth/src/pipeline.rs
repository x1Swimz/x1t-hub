use crate::engine::InterpolationEngine;
use crate::settings::expected_interpolated_frame_count;
use crate::SmoothError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Instant;
use x1t_blur::pipe_io::{FrameSink, FrameSource};
use x1t_blur::scdet::is_scene_cut;
use x1t_blur::BlurError;

#[derive(Debug, Clone, Copy)]
pub struct SmoothProgress {
    pub frame: u64,
    pub total_frames: u64,
    pub fps: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmoothStats {
    pub input_frames: u64,
    pub output_frames: u64,
    pub interpolated_frames: u64,
    pub copied_frames: u64,
    pub scene_cuts_detected: u64,
    pub elapsed_ms: u64,
}

/// Stream frames through a bounded 3-stage pipeline (`Decode -> Infer -> Encode`) with recycled frame pools.
#[allow(clippy::too_many_arguments)]
pub fn run_smooth_pipeline(
    mut source: Box<dyn FrameSource>,
    mut sink: Box<dyn FrameSink>,
    engine: &mut dyn InterpolationEngine,
    multiplier: f64,
    scene_detect: bool,
    sc_threshold: f32,
    expected_total_out: u64,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(SmoothProgress),
) -> Result<SmoothStats, SmoothError> {
    if !multiplier.is_finite() || multiplier < 1.0 {
        return Err(SmoothError::InvalidConfig(format!(
            "Pipeline multiplier must be >= 1.0 (got {multiplier})"
        )));
    }

    let started = Instant::now();
    let width = source.width();
    let height = source.height();
    let frame_bytes = width * height * 3;
    if frame_bytes == 0 {
        return Err(SmoothError::InvalidConfig(
            "Frame dimensions cannot be zero".into(),
        ));
    }

    let abort = AtomicBool::new(false);
    let (decode_tx, decode_rx) = mpsc::sync_channel::<Result<Vec<u8>, BlurError>>(2);
    let (decode_pool_tx, decode_pool_rx) = mpsc::sync_channel::<Vec<u8>>(5);
    for _ in 0..5 {
        let _ = decode_pool_tx.send(vec![0u8; frame_bytes]);
    }

    let (encode_tx, encode_rx) = mpsc::sync_channel::<Vec<u8>>(2);
    let (encode_pool_tx, encode_pool_rx) = mpsc::sync_channel::<Vec<u8>>(4);
    for _ in 0..4 {
        let _ = encode_pool_tx.send(vec![0u8; frame_bytes]);
    }

    std::thread::scope(|scope| {
        let decode_handle = scope.spawn(|| -> Result<(), SmoothError> {
            let mut clean_eof = false;
            loop {
                if cancel.load(Ordering::SeqCst) || abort.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut buf) = decode_pool_rx.recv() else {
                    break;
                };
                if cancel.load(Ordering::SeqCst) || abort.load(Ordering::SeqCst) {
                    break;
                }
                match source.read_frame(&mut buf) {
                    Ok(true) => {
                        if decode_tx.send(Ok(buf)).is_err() {
                            break;
                        }
                    }
                    Ok(false) => {
                        clean_eof = true;
                        break;
                    }
                    Err(e) => {
                        abort.store(true, Ordering::SeqCst);
                        let _ = decode_tx.send(Err(e));
                        break;
                    }
                }
            }
            drop(decode_tx);
            drop(decode_pool_rx);
            if clean_eof && !cancel.load(Ordering::SeqCst) && !abort.load(Ordering::SeqCst) {
                source.finish()?;
            }
            Ok(())
        });

        let encode_handle = scope.spawn(|| -> Result<(), SmoothError> {
            let mut clean_close = false;
            loop {
                let Ok(buf) = encode_rx.recv() else {
                    clean_close = true;
                    break;
                };
                if cancel.load(Ordering::SeqCst) || abort.load(Ordering::SeqCst) {
                    break;
                }
                if let Err(e) = sink.write_frame(&buf) {
                    abort.store(true, Ordering::SeqCst);
                    drop(encode_rx);
                    drop(encode_pool_tx);
                    return Err(SmoothError::from(e));
                }
                let _ = encode_pool_tx.send(buf);
            }
            drop(encode_rx);
            drop(encode_pool_tx);
            if clean_close && !cancel.load(Ordering::SeqCst) && !abort.load(Ordering::SeqCst) {
                sink.finish()?;
            }
            Ok(())
        });

        let infer_res: Result<SmoothStats, SmoothError> = (|| {
            let mut report_progress = |frame: u64| {
                let secs = started.elapsed().as_secs_f64().max(0.001);
                on_progress(SmoothProgress {
                    frame,
                    total_frames: expected_total_out.max(frame),
                    fps: frame as f64 / secs,
                });
            };

            let send_copied = |src: &[u8]| -> Result<(), SmoothError> {
                let mut out_buf = encode_pool_rx.recv().map_err(|_| {
                    if cancel.load(Ordering::SeqCst) {
                        SmoothError::Cancelled
                    } else {
                        SmoothError::Blur(BlurError::Subprocess(
                            "encode worker terminated unexpectedly".into(),
                        ))
                    }
                })?;
                out_buf.copy_from_slice(src);
                encode_tx.send(out_buf).map_err(|_| {
                    if cancel.load(Ordering::SeqCst) {
                        SmoothError::Cancelled
                    } else {
                        SmoothError::Blur(BlurError::Subprocess(
                            "encode channel closed unexpectedly".into(),
                        ))
                    }
                })
            };

            let first = match decode_rx.recv() {
                Ok(Ok(frame)) => Some(frame),
                Ok(Err(e)) => return Err(SmoothError::from(e)),
                Err(_) => None,
            };

            let Some(mut prev_frame) = first else {
                return Ok(SmoothStats {
                    input_frames: 0,
                    output_frames: 0,
                    interpolated_frames: 0,
                    copied_frames: 0,
                    scene_cuts_detected: 0,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                });
            };

            let mut input_frames: u64 = 1;
            let mut src_idx: u64 = 0;
            let mut out_idx: u64 = 0;
            let mut interpolated_frames: u64 = 0;
            let mut copied_frames: u64 = 0;
            let mut scene_cuts_detected: u64 = 0;

            while let Ok(item) = decode_rx.recv() {
                if cancel.load(Ordering::SeqCst) {
                    return Err(SmoothError::Cancelled);
                }
                let curr_frame = item?;
                input_frames += 1;

                let is_cut = scene_detect
                    && is_scene_cut(&prev_frame, &curr_frame, width, height, sc_threshold);
                if is_cut {
                    scene_cuts_detected += 1;
                }

                let next_src = (src_idx + 1) as f64;
                loop {
                    if cancel.load(Ordering::SeqCst) {
                        return Err(SmoothError::Cancelled);
                    }
                    let pos = (out_idx as f64) / multiplier;
                    if pos >= next_src - 1e-9 {
                        break;
                    }
                    let tau = (pos - src_idx as f64).clamp(0.0, 1.0);
                    if tau < 1e-4 {
                        send_copied(&prev_frame)?;
                        copied_frames += 1;
                    } else if tau > 1.0 - 1e-4 {
                        send_copied(&curr_frame)?;
                        copied_frames += 1;
                    } else if is_cut {
                        if tau < 0.5 {
                            send_copied(&prev_frame)?;
                        } else {
                            send_copied(&curr_frame)?;
                        }
                        copied_frames += 1;
                    } else {
                        let mut out_buf = encode_pool_rx.recv().map_err(|_| {
                            if cancel.load(Ordering::SeqCst) {
                                SmoothError::Cancelled
                            } else {
                                SmoothError::Blur(BlurError::Subprocess(
                                    "encode worker terminated unexpectedly".into(),
                                ))
                            }
                        })?;
                        engine.interpolate_rgb24_with_ids(
                            &prev_frame,
                            Some(src_idx),
                            &curr_frame,
                            Some(src_idx + 1),
                            width,
                            height,
                            tau as f32,
                            &mut out_buf,
                        )?;
                        encode_tx.send(out_buf).map_err(|_| {
                            if cancel.load(Ordering::SeqCst) {
                                SmoothError::Cancelled
                            } else {
                                SmoothError::Blur(BlurError::Subprocess(
                                    "encode channel closed unexpectedly".into(),
                                ))
                            }
                        })?;
                        interpolated_frames += 1;
                    }
                    out_idx += 1;
                    report_progress(out_idx);
                }

                let recycled = std::mem::replace(&mut prev_frame, curr_frame);
                let _ = decode_pool_tx.send(recycled);
                src_idx += 1;
            }

            // End-of-stream frame count safety: emit trailing frame N-1 only if within ((N-1)*M).floor() + 1.
            let total_expected = expected_interpolated_frame_count(input_frames, multiplier);
            if out_idx < total_expected {
                if cancel.load(Ordering::SeqCst) {
                    return Err(SmoothError::Cancelled);
                }
                send_copied(&prev_frame)?;
                copied_frames += 1;
                out_idx += 1;
                report_progress(out_idx);
            }

            Ok(SmoothStats {
                input_frames,
                output_frames: out_idx,
                interpolated_frames,
                copied_frames,
                scene_cuts_detected,
                elapsed_ms: started.elapsed().as_millis() as u64,
            })
        })();

        if infer_res.is_err() || cancel.load(Ordering::SeqCst) {
            abort.store(true, Ordering::SeqCst);
        }

        // Drop all channel endpoints before joining workers so neither worker can block on send/recv.
        drop(decode_rx);
        drop(decode_pool_tx);
        drop(encode_tx);
        drop(encode_pool_rx);

        let decode_res = decode_handle
            .join()
            .unwrap_or_else(|_| Err(SmoothError::Probe("decode worker panicked".into())));
        let encode_res = encode_handle
            .join()
            .unwrap_or_else(|_| Err(SmoothError::Probe("encode worker panicked".into())));

        if cancel.load(Ordering::SeqCst) {
            return Err(SmoothError::Cancelled);
        }
        let mut stats = infer_res?;
        decode_res?;
        encode_res?;
        stats.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(stats)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineCapabilities;
    use std::sync::{Arc, Mutex};
    use x1t_blur::BlurError;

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
        written: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl FrameSink for VecFrameSink {
        fn write_frame(&mut self, buf: &[u8]) -> Result<(), BlurError> {
            self.written.lock().unwrap().push(buf.to_vec());
            Ok(())
        }
        fn finish(self: Box<Self>) -> Result<(), BlurError> {
            Ok(())
        }
    }

    struct MockBlendEngine {
        calls: Vec<f32>,
    }

    impl MockBlendEngine {
        fn new() -> Self {
            Self { calls: Vec::new() }
        }
    }

    impl InterpolationEngine for MockBlendEngine {
        fn capabilities(&self) -> EngineCapabilities {
            EngineCapabilities {
                id: "mock",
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
            self.calls.push(tau);
            for ((dst, &a), &b) in out_rgb24.iter_mut().zip(img0.iter()).zip(img1.iter()) {
                let v = (f32::from(a) * (1.0 - tau) + f32::from(b) * tau).round();
                *dst = v.clamp(0.0, 255.0) as u8;
            }
            Ok(())
        }
    }

    fn make_solid_frames(vals: &[u8], w: usize, h: usize) -> Vec<Vec<u8>> {
        vals.iter().map(|&v| vec![v; w * h * 3]).collect()
    }

    #[test]
    fn integer_and_fractional_multipliers_match_exact_frame_count() {
        for (n_in, mult) in [(4usize, 2.0), (4, 3.0), (4, 2.5), (6, 2.4), (5, 1.5)] {
            let vals: Vec<u8> = (0..n_in).map(|i| (i * 10) as u8).collect();
            let frames = make_solid_frames(&vals, 4, 4);
            let expected = expected_interpolated_frame_count(n_in as u64, mult);
            let written = Arc::new(Mutex::new(Vec::new()));
            let mut engine = MockBlendEngine::new();
            let cancel = AtomicBool::new(false);

            let stats = run_smooth_pipeline(
                Box::new(VecFrameSource {
                    width: 4,
                    height: 4,
                    frames,
                    idx: 0,
                }),
                Box::new(VecFrameSink {
                    written: Arc::clone(&written),
                }),
                &mut engine,
                mult,
                false,
                0.15,
                expected,
                &cancel,
                |_| {},
            )
            .unwrap();

            assert_eq!(stats.input_frames, n_in as u64);
            assert_eq!(stats.output_frames, expected, "n={n_in} mult={mult}");
            assert_eq!(written.lock().unwrap().len() as u64, expected);
            assert_eq!(
                stats.interpolated_frames + stats.copied_frames,
                stats.output_frames
            );
            // Every tau passed to the engine must be strictly in (0, 1).
            assert!(engine.calls.iter().all(|&t| t > 0.0 && t < 1.0));
        }
    }

    #[test]
    fn scene_cut_skips_interpolation_and_edge_counts_do_not_panic() {
        // Hard cut from 0 -> 255 between frame 0 and 1.
        let frames = make_solid_frames(&[0, 255, 250], 8, 8);
        let written = Arc::new(Mutex::new(Vec::new()));
        let mut engine = MockBlendEngine::new();
        let cancel = AtomicBool::new(false);

        let stats = run_smooth_pipeline(
            Box::new(VecFrameSource {
                width: 8,
                height: 8,
                frames,
                idx: 0,
            }),
            Box::new(VecFrameSink {
                written: Arc::clone(&written),
            }),
            &mut engine,
            2.0,
            true,
            0.15,
            5,
            &cancel,
            |_| {},
        )
        .unwrap();

        assert_eq!(stats.scene_cuts_detected, 1);
        assert_eq!(stats.output_frames, 5);
        // Only pair (1, 2) at tau=0.5 should call the engine; pair (0, 1) was a scene cut.
        assert_eq!(engine.calls.len(), 1);

        // Single-frame and 0-frame inputs
        for n in [0usize, 1] {
            let frames = make_solid_frames(&vec![42; n], 4, 4);
            let out = Arc::new(Mutex::new(Vec::new()));
            let mut eng = MockBlendEngine::new();
            let stats = run_smooth_pipeline(
                Box::new(VecFrameSource {
                    width: 4,
                    height: 4,
                    frames,
                    idx: 0,
                }),
                Box::new(VecFrameSink {
                    written: Arc::clone(&out),
                }),
                &mut eng,
                2.5,
                true,
                0.15,
                n as u64,
                &cancel,
                |_| {},
            )
            .unwrap();
            assert_eq!(stats.output_frames, n as u64);
            assert!(eng.calls.is_empty());
        }
    }

    #[test]
    fn pipeline_cancel_and_sink_error_exit_cleanly_without_deadlock() {
        // 1. Mid-stream cancel returns Cancelled and joins all workers cleanly.
        let cancel = Arc::new(AtomicBool::new(false));
        struct CancelingEngine(Arc<AtomicBool>);
        impl InterpolationEngine for CancelingEngine {
            fn capabilities(&self) -> EngineCapabilities {
                EngineCapabilities {
                    id: "mock",
                    active_ep: "CPU".into(),
                    supports_arbitrary_timestep: true,
                    has_scale05_model: false,
                }
            }
            fn interpolate_rgb24(
                &mut self,
                _img0: &[u8],
                _img1: &[u8],
                _w: usize,
                _h: usize,
                _tau: f32,
                out: &mut [u8],
            ) -> Result<(), SmoothError> {
                out.fill(128);
                self.0.store(true, Ordering::SeqCst);
                Ok(())
            }
        }

        let frames = make_solid_frames(&[1, 2, 3, 4, 5, 6], 4, 4);
        let written = Arc::new(Mutex::new(Vec::new()));
        let mut cancel_eng = CancelingEngine(Arc::clone(&cancel));
        let res = run_smooth_pipeline(
            Box::new(VecFrameSource {
                width: 4,
                height: 4,
                frames: frames.clone(),
                idx: 0,
            }),
            Box::new(VecFrameSink {
                written: Arc::clone(&written),
            }),
            &mut cancel_eng,
            2.0,
            false,
            0.15,
            11,
            &cancel,
            |_| {},
        );
        assert!(matches!(res, Err(SmoothError::Cancelled)));

        // 2. Sink error propagates without deadlocking decode/infer threads.
        struct FailingSink;
        impl FrameSink for FailingSink {
            fn write_frame(&mut self, _buf: &[u8]) -> Result<(), BlurError> {
                Err(BlurError::Subprocess("simulated broken pipe".into()))
            }
            fn finish(self: Box<Self>) -> Result<(), BlurError> {
                Ok(())
            }
        }
        let mut eng = MockBlendEngine::new();
        let no_cancel = AtomicBool::new(false);
        let err = run_smooth_pipeline(
            Box::new(VecFrameSource {
                width: 4,
                height: 4,
                frames,
                idx: 0,
            }),
            Box::new(FailingSink),
            &mut eng,
            2.0,
            false,
            0.15,
            11,
            &no_cancel,
            |_| {},
        );
        assert!(matches!(err, Err(SmoothError::Blur(_))));
    }
}
