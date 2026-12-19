use serde_json::json;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;
use x1t_hub::commands::{
    fps_get_settings_in_process, fps_history_in_process, fps_probe_in_process, ud_bridge_from_state,
};
use x1t_hub::ud::{AppState, Runtime};

fn summarize(samples_ms: &[f64]) -> serde_json::Value {
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len() as f64;
    let min = sorted.first().copied().unwrap_or(0.0);
    let mean = if sorted.is_empty() {
        0.0
    } else {
        sorted.iter().sum::<f64>() / n
    };
    let median = if sorted.is_empty() {
        0.0
    } else if sorted.len() % 2 == 1 {
        sorted[sorted.len() / 2]
    } else {
        (sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) / 2.0
    };
    let p95_idx = ((sorted.len() as f64) * 0.95).ceil() as usize;
    let p95 = sorted
        .get(
            p95_idx
                .saturating_sub(1)
                .min(sorted.len().saturating_sub(1)),
        )
        .copied()
        .unwrap_or(0.0);
    let var = if sorted.len() > 1 {
        sorted.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0)
    } else {
        0.0
    };
    let stddev = var.sqrt();
    json!({
        "min_ms": (min * 1000.0).round() / 1000.0,
        "mean_ms": (mean * 1000.0).round() / 1000.0,
        "median_ms": (median * 1000.0).round() / 1000.0,
        "p95_ms": (p95 * 1000.0).round() / 1000.0,
        "stddev_ms": (stddev * 1000.0).round() / 1000.0,
        "samples": sorted.len(),
    })
}

fn measure<F, T, E>(warmup: usize, iters: usize, mut f: F) -> Result<serde_json::Value, E>
where
    F: FnMut() -> Result<T, E>,
{
    for _ in 0..warmup {
        std::hint::black_box(f()?);
    }
    let mut times = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        std::hint::black_box(f()?);
        times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(summarize(&times))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut warmup = 3usize;
    let mut iters = 15usize;
    let mut probe_path: Option<PathBuf> = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--warmup" => {
                if let Some(v) = args.next().and_then(|s| s.parse().ok()) {
                    warmup = v;
                }
            }
            "--iterations" => {
                if let Some(v) = args.next().and_then(|s| s.parse().ok()) {
                    iters = v;
                }
            }
            "--probe" => {
                if let Some(v) = args.next() {
                    probe_path = Some(PathBuf::from(v));
                }
            }
            _ => {}
        }
    }

    let fixture = probe_path.unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../benchmarks/fixtures/small_720p_3s.mp4")
    });

    let app_state = AppState {
        token: "bench-token".into(),
        runtime: Mutex::new(Runtime {
            port: Some(45001),
            server: None,
            quitting: false,
        }),
    };

    let fps_get_settings = measure(warmup, iters, || fps_get_settings_in_process(None))?;
    let fps_history = measure(warmup, iters, || fps_history_in_process(Some(20), None))?;
    let ud_bridge = measure(warmup, iters, || {
        ud_bridge_from_state(&app_state).ok_or_else(|| "missing ud_bridge port".to_string())
    })?;
    let fps_probe = if fixture.is_file() {
        Some(measure(warmup, iters, || {
            fps_probe_in_process(None, &fixture, Some("tiktok"))
        })?)
    } else {
        None
    };

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "warmup": warmup,
            "iterations": iters,
            "fps_get_settings": fps_get_settings,
            "fps_history": fps_history,
            "ud_bridge": ud_bridge,
            "fps_probe": fps_probe,
        }))?
    );
    Ok(())
}
