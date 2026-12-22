use proptest::prelude::*;
use x1t_fps::mp4::{compress_runs, read_box, scale_deltas, Frac};
use x1t_fps::prober::{parse_fraction, parse_fraction_rational};

fn expand_runs(runs: &[(u32, u32)]) -> Vec<u32> {
    let mut out = Vec::new();
    for &(count, val) in runs {
        out.extend(std::iter::repeat_n(val, count as usize));
    }
    out
}

proptest! {
    #[test]
    fn prop_frac_gcd_and_round_half_up_never_panics_and_matches_exact_spec(
        num in prop_oneof![
            Just(i128::MIN),
            Just(i128::MIN + 1),
            Just(i128::MAX),
            Just(i128::MAX - 1),
            Just(-1i128),
            Just(0i128),
            Just(1i128),
            -1_000_000_000_000i128..=1_000_000_000_000i128,
            any::<i128>(),
        ],
        den in prop_oneof![
            Just(i128::MIN),
            Just(i128::MAX),
            Just(-1i128),
            Just(1i128),
            Just(2i128),
            -1_000_000_000_000i128..=1_000_000_000_000i128,
            any::<i128>(),
        ],
    ) {
        if den == 0 {
            prop_assert!(Frac::new(num, den).is_err());
            return Ok(());
        }
        let Ok(f) = Frac::new(num, den) else {
            // Only overflow case is i128::MIN / -1 or irreducible den == i128::MIN.
            prop_assert!(num == i128::MIN || den == i128::MIN);
            return Ok(());
        };
        prop_assert!(f.den > 0);
        let r = f.round_half_up();

        // Exactness invariant: |r - num/den| <= 0.5  <=>  2 * |r * den - num| <= den
        if let (Some(rd), false) = (r.checked_mul(f.den), false) {
            if let Some(diff) = rd.checked_sub(f.num) {
                let abs_diff = diff.unsigned_abs();
                let den_abs = f.den.unsigned_abs();
                prop_assert!(abs_diff <= (den_abs / 2) + (den_abs % 2));
                if let Some(double_diff) = abs_diff.checked_mul(2) {
                    prop_assert!(double_diff <= den_abs);
                }
            }
        }

        // Odd symmetry: round_half_up(-x) == -round_half_up(x) when -x fits i128.
        if f.num != i128::MIN {
            let neg = Frac::new(-f.num, f.den).expect("negated frac");
            prop_assert_eq!(neg.round_half_up(), -r);
        }

        // Smoke checked_add / checked_mul never panic.
        let _ = f.checked_add(Frac::one());
        let _ = f.checked_mul(Frac::new(3, 2).unwrap());
    }

    #[test]
    fn prop_scale_deltas_zero_cumulative_drift(
        deltas in prop::collection::vec(1u32..=100_000, 1..64),
        num in 1i128..=10_000,
        den in 1i128..=10_000,
    ) {
        let scale = Frac::new(num, den).unwrap();
        let min_delta = i128::from(*deltas.iter().min().unwrap());
        let guaranteed_positive = min_delta * num >= den;

        match scale_deltas(&deltas, scale) {
            Ok(out) => {
                prop_assert_eq!(out.len(), deltas.len());
                prop_assert!(out.iter().all(|&d| d > 0));
                let out_sum: i128 = out.iter().map(|&d| i128::from(d)).sum();
                let in_sum: i128 = deltas.iter().map(|&d| i128::from(d)).sum();
                let expected_sum = Frac::from_int(in_sum).checked_mul(scale).unwrap().round_half_up();
                prop_assert_eq!(out_sum, expected_sum);
            }
            Err(_) => {
                // If min_delta * scale >= 1 and sums fit u32, scaling must never fail.
                let max_out = (i128::from(*deltas.iter().max().unwrap()) * num + den - 1) / den;
                prop_assert!(!guaranteed_positive || max_out > i128::from(u32::MAX));
            }
        }
    }

    #[test]
    fn prop_compress_runs_lossless_roundtrip(
        values in prop::collection::vec(0u32..16, 0..128),
    ) {
        let runs = compress_runs(&values);
        let expanded = expand_runs(&runs);
        prop_assert_eq!(expanded, values);
        for pair in runs.windows(2) {
            prop_assert!(pair[0].0 > 0 && pair[1].0 > 0);
            if pair[0].0 < u32::MAX {
                prop_assert_ne!(pair[0].1, pair[1].1);
            }
        }
    }

    #[test]
    fn prop_mp4_read_box_never_panics_on_arbitrary_bytes(
        data in prop::collection::vec(any::<u8>(), 0..128),
        pos in 0usize..128,
        limit_delta in 0usize..128,
    ) {
        let limit = data.len().min(pos.saturating_add(limit_delta));
        if let Ok(span) = read_box(&data, pos, limit) {
            prop_assert_eq!(span.start, pos);
            prop_assert!(span.header_size == 8 || span.header_size == 16);
            prop_assert!(span.size >= span.header_size);
            prop_assert!(span.end() <= limit);
            prop_assert!(limit <= data.len());
        }
    }

    #[test]
    fn prop_parse_fraction_and_prober_safety(raw in "\\PC{0,64}") {
        let (n, d) = parse_fraction_rational(Some(&raw));
        prop_assert!(d > 0);
        let f = parse_fraction(Some(&raw));
        prop_assert!(f.is_finite());
        if n == 0 {
            prop_assert_eq!(f, 0.0);
        }
    }
}
