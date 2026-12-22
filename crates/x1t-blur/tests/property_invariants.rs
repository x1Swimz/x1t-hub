use proptest::prelude::*;
use x1t_blur::accumulator::{
    clamp_samples_for_scene_cuts, compute_shutter_samples, MotionBlurAccumulator, ShutterSample,
};
use x1t_blur::rife::{
    crop_nchw_f32_to_hwc, detect_input_layout, f32_hwc_to_rgb24, midpoint_bisection_steps,
    pad_rgb24_to_nchw_f32, InputLayout, TimestepShape, MAX_MIDPOINT_BISECTION_DEPTH,
};
use x1t_blur::scdet::{frame_luma_mad_rgb24, is_scene_cut};
use x1t_blur::weights::compute_weights;

const PRESET_CURVES: &[&str] = &[
    "equal",
    "ascending",
    "descending",
    "pyramid",
    "gaussian",
    "gaussian_reverse",
    "gaussian_sym",
    "vegas",
];

fn eval_bisection(steps: &[bool]) -> f32 {
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    for &right in steps {
        let mid = 0.5 * (lo + hi);
        if right {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

proptest! {
    #[test]
    fn prop_weights_simplex_nonnegative_and_length(
        frames in 1usize..=127,
        curve_idx in 0usize..PRESET_CURVES.len(),
        std_dev in -10.0f64..=10.0,
        mean in -10.0f64..=10.0,
        b0 in -10.0f64..=10.0,
        b1 in -10.0f64..=10.0,
    ) {
        let curve = PRESET_CURVES[curve_idx];
        match compute_weights(frames, curve, std_dev, mean, [b0, b1]) {
            Ok(w) => {
                prop_assert_eq!(w.len(), frames);
                let mut sum = 0.0_f64;
                for &v in &w {
                    prop_assert!(v.is_finite());
                    prop_assert!(v >= 0.0);
                    sum += v;
                }
                prop_assert!((sum - 1.0).abs() < 1e-6, "curve={curve} frames={frames} sum={sum}");
            }
            Err(err) => {
                // Only Gaussian curves can legally fail on finite params via IEEE-754 exp() underflow to 0.0.
                prop_assert!(
                    matches!(curve, "gaussian" | "gaussian_reverse" | "gaussian_sym"),
                    "non-gaussian curve={curve} failed: {err}"
                );
                prop_assert!(err.contains("positive"), "unexpected error: {err}");
            }
        }
    }

    #[test]
    fn prop_weights_symmetry_and_reversal(
        frames in 1usize..=63,
        std_dev in 0.1f64..=10.0,
        mean in -5.0f64..=5.0,
        b0 in -5.0f64..=5.0,
        b1 in -5.0f64..=5.0,
    ) {
        let pyr = compute_weights(frames, "pyramid", std_dev, mean, [b0, b1]).unwrap();
        for i in 0..frames {
            prop_assert!((pyr[i] - pyr[frames - 1 - i]).abs() < 1e-9);
        }
        if let Ok(gsym) = compute_weights(frames, "gaussian_sym", std_dev, mean, [b0, b1]) {
            for i in 0..frames {
                prop_assert!((gsym[i] - gsym[frames - 1 - i]).abs() < 1e-9);
            }
        }

        if let (Ok(g), Ok(mut grev)) = (
            compute_weights(frames, "gaussian", std_dev, mean, [b0, b1]),
            compute_weights(frames, "gaussian_reverse", std_dev, mean, [b0, b1]),
        ) {
            grev.reverse();
            for i in 0..frames {
                prop_assert!((g[i] - grev[i]).abs() < 1e-12);
            }
        }

        let asc = compute_weights(frames, "ascending", std_dev, mean, [b0, b1]).unwrap();
        let desc = compute_weights(frames, "descending", std_dev, mean, [b0, b1]).unwrap();
        for pair in asc.windows(2) {
            prop_assert!(pair[0] <= pair[1] + 1e-12);
        }
        for pair in desc.windows(2) {
            prop_assert!(pair[0] >= pair[1] - 1e-12);
        }
    }

    #[test]
    fn prop_custom_weights_handles_negatives_and_rejects_nonfinite(
        frames in 1usize..=32,
        vals in prop::collection::vec(-100.0f64..=100.0, 1..=12),
    ) {
        let spec = vals.iter().map(|v| format!("{v:.3}")).collect::<Vec<_>>().join(", ");
        match compute_weights(frames, &spec, 1.0, 0.0, [0.0, 1.0]) {
            Ok(w) => {
                prop_assert_eq!(w.len(), frames);
                prop_assert!(w.iter().all(|v| v.is_finite() && *v >= 0.0));
                let sum: f64 = w.iter().sum();
                prop_assert!((sum - 1.0).abs() < 1e-6);
            }
            Err(err) => {
                // Only valid rejection for finite custom weights is non-positive sum (all zeros).
                prop_assert!(err.contains("positive"), "unexpected error: {err} for {spec}");
            }
        }

        prop_assert!(compute_weights(frames, "NaN, 1.0", 1.0, 0.0, [0.0, 1.0]).is_err());
        prop_assert!(compute_weights(frames, "inf, 1.0", 1.0, 0.0, [0.0, 1.0]).is_err());
        prop_assert!(compute_weights(frames, "-inf, 1.0", 1.0, 0.0, [0.0, 1.0]).is_err());
        prop_assert!(compute_weights(frames, "1.0, NaN", 1.0, 0.0, [0.0, 1.0]).is_err());
    }

    #[test]
    fn prop_shutter_samples_bounds_and_zero_frames(
        out_idx in 0usize..120,
        src_fps in 10.0f64..=240.0,
        interp_fps in 10.0f64..=960.0,
        out_fps in 10.0f64..=240.0,
        n_weights in 1usize..=17,
        total_src in 1usize..=120,
    ) {
        let weights = compute_weights(n_weights, "equal", 1.0, 0.0, [0.0, 1.0]).unwrap();
        let empty = compute_shutter_samples(out_idx, src_fps, interp_fps, out_fps, &weights, Some(0));
        prop_assert!(empty.is_empty());

        let samples = compute_shutter_samples(
            out_idx,
            src_fps,
            interp_fps,
            out_fps,
            &weights,
            Some(total_src),
        );
        prop_assert_eq!(samples.len(), n_weights);
        for s in &samples {
            prop_assert!(s.src_index < total_src);
            prop_assert!(s.tau >= 0.0 && s.tau < 1.0);
            if s.src_index == total_src - 1 {
                prop_assert_eq!(s.tau, 0.0);
            }
        }
    }

    #[test]
    fn prop_scene_cut_clamping_isolates_every_cut(
        total in 2usize..=32,
        center_raw in 0usize..32,
        cuts in prop::collection::vec(any::<bool>(), 1..=32),
        sample_specs in prop::collection::vec((0usize..32, 0.0f32..0.999), 1..=16),
    ) {
        let center = center_raw % total;
        let mut samples: Vec<ShutterSample> = sample_specs
            .into_iter()
            .map(|(idx, tau)| {
                let clamped_idx = idx % total;
                ShutterSample {
                    src_index: clamped_idx,
                    tau: if clamped_idx == total - 1 { 0.0 } else { tau },
                    weight: 1.0,
                }
            })
            .collect();

        let is_cut = |k: usize| cuts.get(k).copied().unwrap_or(false);
        clamp_samples_for_scene_cuts(&mut samples, center, is_cut);

        for s in &samples {
            if s.src_index > center || (s.src_index == center && s.tau > 0.0) {
                let upper = if s.tau > 0.0 {
                    s.src_index
                } else {
                    s.src_index - 1
                };
                for k in center..=upper {
                    prop_assert!(!is_cut(k), "forward sample crossed cut at {k} (center={center}, sample={s:?})");
                }
            } else if s.src_index < center {
                for k in s.src_index..center {
                    prop_assert!(!is_cut(k), "backward sample crossed cut at {k} (center={center}, sample={s:?})");
                }
            }
        }
    }

    #[test]
    fn prop_accumulator_constant_color_conservation_and_nan_safety(
        c in 0u8..=255,
        n_weights in 1usize..=9,
        gamma in 0.05f32..=5.0,
        bad_gamma in prop_oneof![Just(-5.0f32), Just(0.0f32), Just(f32::NAN), Just(f32::INFINITY)],
        f32_vals in prop::collection::vec(
            prop_oneof![
                -2.0f32..=2.0,
                Just(f32::NAN),
                Just(f32::INFINITY),
                Just(f32::NEG_INFINITY),
            ],
            12..=12,
        ),
    ) {
        let mut acc = MotionBlurAccumulator::new(2, 2);
        let weights = compute_weights(n_weights, "gaussian_sym", 2.0, 0.0, [0.0, 2.0]).unwrap();
        let frame = vec![c; 2 * 2 * 3];

        acc.reset();
        for &w in &weights {
            acc.accumulate_rgb24(&frame, w as f32, gamma);
        }
        let mut out = vec![0u8; 2 * 2 * 3];
        acc.finish_to_rgb24(&mut out, gamma);
        for px in out {
            prop_assert!(
                (i32::from(px) - i32::from(c)).abs() <= 1,
                "c={c} gamma={gamma} got={px}"
            );
        }

        // Arbitrary f32 + bad gamma must never poison accumulator or crash.
        acc.reset();
        acc.accumulate_rgb_f32(&f32_vals, 1.0, bad_gamma);
        acc.accumulate_rgb24(&frame, 0.5, bad_gamma);
        let mut out_bad = vec![0u8; 2 * 2 * 3];
        acc.finish_to_rgb24(&mut out_bad, bad_gamma);
        // With clamped gamma >= 0.01 and clean inputs in [0, 1], output cannot produce NaN.
        acc.reset();
        acc.accumulate_rgb_f32(&f32_vals, 1.0, bad_gamma);
        acc.finish_to_rgb24(&mut out_bad, bad_gamma);
    }

    #[test]
    fn prop_rife_pad_crop_roundtrip_and_bisection_convergence(
        width in 1usize..=48,
        height in 1usize..=48,
        pad_extra_w in 0usize..=16,
        pad_extra_h in 0usize..=16,
        fill in any::<u8>(),
        tau in 0.001f32..=0.999,
    ) {
        let len = width * height * 3;
        let src: Vec<u8> = (0..len).map(|i| fill.wrapping_add((i % 251) as u8)).collect();
        let pw = width + pad_extra_w;
        let ph = height + pad_extra_h;
        let mut nchw = Vec::new();
        pad_rgb24_to_nchw_f32(&src, width, height, pw, ph, &mut nchw);
        let mut hwc = vec![0.0_f32; len];
        crop_nchw_f32_to_hwc(&nchw, width, height, pw, ph, &mut hwc);
        let mut roundtrip = vec![0u8; len];
        f32_hwc_to_rgb24(&hwc, &mut roundtrip);
        prop_assert_eq!(roundtrip, src);

        let steps = midpoint_bisection_steps(tau, MAX_MIDPOINT_BISECTION_DEPTH);
        prop_assert!(steps.len() <= MAX_MIDPOINT_BISECTION_DEPTH);
        let approx = eval_bisection(&steps);
        let max_err = 0.5_f32.powi((MAX_MIDPOINT_BISECTION_DEPTH + 1) as i32) + 1e-4;
        prop_assert!((approx - tau).abs() <= max_err, "tau={tau} approx={approx} steps={steps:?}");
    }

    #[test]
    fn prop_detect_input_layout_6ch_never_7ch(
        batch in 1i64..=4,
        h in 16i64..=1080,
        w in 16i64..=1920,
    ) {
        let concat6 = [batch, 6, h, w];
        prop_assert_eq!(
            detect_input_layout(&[&concat6]),
            InputLayout::Concat6FixedMidpoint
        );

        let ts1 = [1i64];
        prop_assert_eq!(
            detect_input_layout(&[&concat6, &ts1]),
            InputLayout::TwoInputsConcat6 {
                timestep: TimestepShape::Scalar1
            }
        );

        let img3 = [batch, 3, h, w];
        let ts4 = [1i64, 1, 1, 1];
        prop_assert_eq!(
            detect_input_layout(&[&img3, &img3, &ts4]),
            InputLayout::ThreeInputs {
                timestep: TimestepShape::Scalar1x1x1x1
            }
        );

        let concat7 = [batch, 7, h, w];
        prop_assert_eq!(
            detect_input_layout(&[&concat7]),
            InputLayout::ConcatChannels(7)
        );
    }

    #[test]
    fn prop_scdet_reflexive_symmetric_and_monotone(
        width in 4usize..=24,
        height in 4usize..=24,
        seed_a in any::<u8>(),
        seed_b in any::<u8>(),
        t1 in 0.01f32..=1.0,
        t2 in 0.01f32..=1.0,
    ) {
        let len = width * height * 3;
        let a: Vec<u8> = (0..len).map(|i| seed_a.wrapping_add((i * 7) as u8)).collect();
        let b: Vec<u8> = (0..len).map(|i| seed_b.wrapping_add((i * 13) as u8)).collect();

        prop_assert_eq!(frame_luma_mad_rgb24(&a, &a, width, height, 2), 0.0);
        prop_assert!(!is_scene_cut(&a, &a, width, height, t1));

        let d_ab = frame_luma_mad_rgb24(&a, &b, width, height, 2);
        let d_ba = frame_luma_mad_rgb24(&b, &a, width, height, 2);
        prop_assert!((d_ab - d_ba).abs() < 1e-7);
        prop_assert_eq!(
            is_scene_cut(&a, &b, width, height, t1),
            is_scene_cut(&b, &a, width, height, t1)
        );

        let (lo, hi) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
        if is_scene_cut(&a, &b, width, height, hi) {
            prop_assert!(is_scene_cut(&a, &b, width, height, lo));
        }
    }
}
