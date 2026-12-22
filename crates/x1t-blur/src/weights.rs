fn normalize_weights(mut weights: Vec<f64>) -> Result<Vec<f64>, String> {
    if weights.is_empty() {
        return Err("weights cannot be empty".to_string());
    }
    if weights.iter().any(|w| !w.is_finite()) {
        return Err("weights must be finite".to_string());
    }
    let min_val = weights.iter().copied().fold(f64::INFINITY, f64::min);
    if min_val < 0.0 {
        for w in &mut weights {
            *w = *w - min_val + 1.0;
        }
    }
    let sum: f64 = weights.iter().sum();
    if !sum.is_finite() || sum <= 0.0 {
        return Err("weights sum must be positive".to_string());
    }
    Ok(weights.into_iter().map(|w| w / sum).collect())
}

fn scale_range(n: usize, start: f64, end: f64) -> Vec<f64> {
    if n <= 1 {
        return vec![start; n];
    }
    let denom = (n - 1) as f64;
    (0..n)
        .map(|i| start + (i as f64) * (end - start) / denom)
        .collect()
}

/// Compute normalized temporal motion-blur weights for `frames` sub-frames.
pub fn compute_weights(
    frames: usize,
    weighting_type: &str,
    std_dev: f64,
    mean: f64,
    bound: [f64; 2],
) -> Result<Vec<f64>, String> {
    if frames == 0 {
        return Err("blur_frames must be greater than 0".to_string());
    }
    match weighting_type.trim() {
        "equal" => Ok(vec![1.0 / frames as f64; frames]),
        "ascending" => {
            let raw: Vec<f64> = (1..=frames).map(|i| i as f64).collect();
            normalize_weights(raw)
        }
        "descending" => {
            let raw: Vec<f64> = (1..=frames).rev().map(|i| i as f64).collect();
            normalize_weights(raw)
        }
        "pyramid" => {
            let half = (frames - 1) as f64 / 2.0;
            let raw: Vec<f64> = (0..frames)
                .map(|i| half - ((i as f64) - half).abs() + 1.0)
                .collect();
            normalize_weights(raw)
        }
        "gaussian" => {
            let sd = if std_dev.abs() < 1e-9 { 1.0 } else { std_dev };
            let xs = scale_range(frames, bound[0], bound[1]);
            let raw: Vec<f64> = xs
                .into_iter()
                .map(|x| (-((x - mean).powi(2)) / (2.0 * sd * sd)).exp())
                .collect();
            normalize_weights(raw)
        }
        "gaussian_reverse" => {
            let mut w = compute_weights(frames, "gaussian", std_dev, mean, bound)?;
            w.reverse();
            Ok(w)
        }
        "gaussian_sym" => {
            let max_abs = bound[0].abs().max(bound[1].abs());
            compute_weights(frames, "gaussian", std_dev, 0.0, [-max_abs, max_abs])
        }
        "vegas" => {
            let raw: Vec<f64> = if frames.is_multiple_of(2) && frames >= 2 {
                let mut v = vec![1.0];
                v.extend(std::iter::repeat_n(2.0, frames - 2));
                v.push(1.0);
                v
            } else {
                vec![1.0; frames]
            };
            normalize_weights(raw)
        }
        custom => {
            let parsed: Result<Vec<f64>, _> = custom
                .split(',')
                .map(|part| part.trim().parse::<f64>())
                .collect();
            let weights = parsed.map_err(|_| {
                format!(
                    "Invalid blur weighting type '{weighting_type}'. Expected a preset name or comma-separated numbers."
                )
            })?;
            if weights.is_empty() {
                return Err("Custom weights cannot be empty".to_string());
            }
            if weights.iter().any(|w| !w.is_finite()) {
                return Err("Custom weights must be finite".to_string());
            }
            let indices = scale_range(frames, 0.0, weights.len() as f64 - 0.1);
            let stretched: Vec<f64> = indices
                .into_iter()
                .map(|idx| {
                    let i = (idx as usize).min(weights.len() - 1);
                    weights[i]
                })
                .collect();
            normalize_weights(stretched)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn compute_weights_all_curves_sum_to_one() {
        let curves = [
            "equal",
            "ascending",
            "descending",
            "pyramid",
            "gaussian",
            "gaussian_reverse",
            "gaussian_sym",
            "vegas",
            "1, 2, 3, 2, 1",
        ];
        for curve in curves {
            let w = compute_weights(7, curve, 2.0, 2.0, [0.0, 2.0]).expect(curve);
            assert_eq!(w.len(), 7, "curve={curve}");
            let sum: f64 = w.iter().sum();
            assert!(approx_eq(sum, 1.0), "curve={curve} sum={sum}");
        }
    }
}
