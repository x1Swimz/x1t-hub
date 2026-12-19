/// Fast strided Rec.709 luma mean absolute difference normalized to `[0.0, 1.0]`.
pub fn frame_luma_mad_rgb24(
    a: &[u8],
    b: &[u8],
    width: usize,
    height: usize,
    pixel_stride: usize,
) -> f32 {
    let expected = width.saturating_mul(height).saturating_mul(3);
    if expected == 0 || a.len() < expected || b.len() < expected {
        return 0.0;
    }

    let step = pixel_stride.max(1);
    let mut sum: u64 = 0;
    let mut count: u64 = 0;

    for y in (0..height).step_by(step) {
        let row_base = y * width * 3;
        for x in (0..width).step_by(step) {
            let idx = row_base + x * 3;
            // Integer Rec.709 approximation: (54*R + 183*G + 19*B) >> 8
            let ya =
                (54 * u32::from(a[idx]) + 183 * u32::from(a[idx + 1]) + 19 * u32::from(a[idx + 2]))
                    >> 8;
            let yb =
                (54 * u32::from(b[idx]) + 183 * u32::from(b[idx + 1]) + 19 * u32::from(b[idx + 2]))
                    >> 8;
            sum += u64::from(ya.abs_diff(yb));
            count += 1;
        }
    }

    if count == 0 {
        0.0
    } else {
        (sum as f64 / (count as f64 * 255.0)) as f32
    }
}

/// Detect whether the transition between `a` and `b` exceeds `threshold` (`[0.0, 1.0]`).
pub fn is_scene_cut(a: &[u8], b: &[u8], width: usize, height: usize, threshold: f32) -> bool {
    // Stride 2 samples 25% of pixels in a regular grid, keeping detection sub-millisecond at 1080p.
    frame_luma_mad_rgb24(a, b, width, height, 2) >= threshold.clamp(0.01, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scdet_distinguishes_identical_fade_and_hard_cut() {
        let w = 64;
        let h = 64;
        let black = vec![0u8; w * h * 3];
        let slight_fade = vec![12u8; w * h * 3];
        let white = vec![255u8; w * h * 3];

        assert_eq!(frame_luma_mad_rgb24(&black, &black, w, h, 1), 0.0);
        let white_diff = frame_luma_mad_rgb24(&black, &white, w, h, 1);
        assert!((white_diff - 1.0).abs() < 0.01, "diff={white_diff}");

        assert!(!is_scene_cut(&black, &slight_fade, w, h, 0.15));
        assert!(is_scene_cut(&black, &white, w, h, 0.15));
    }
}
