use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use x1t_blur::pipe_io::{FfmpegPipeSink, FfmpegPipeSource};
use x1t_blur::pipeline::run_native_blur_pipeline;
use x1t_blur::rife::{
    discover_native_runtime, resolve_onnx_model_path_in_dirs, FrameInterpolator,
    OrtRifeInterpolator,
};
use x1t_blur::settings::{resolve_scale_variant, BlurSettings};

fn parse_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn probe_video(ffprobe: &Path, input: &Path) -> Result<(u32, u32, f64, u64, bool, u32), String> {
    let out = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,width,height,r_frame_rate,nb_frames,sample_rate:format=duration",
            "-of",
            "json",
        ])
        .arg(input)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let streams = doc["streams"].as_array().ok_or("no streams")?;
    let mut w = 0u32;
    let mut h = 0u32;
    let mut fps = 60.0f64;
    let mut frames = 0u64;
    let mut has_audio = false;
    let mut sr = 48000u32;
    for s in streams {
        match s["codec_type"].as_str().unwrap_or("") {
            "video" if w == 0 => {
                w = s["width"].as_u64().unwrap_or(0) as u32;
                h = s["height"].as_u64().unwrap_or(0) as u32;
                if let Some(r) = s["r_frame_rate"].as_str() {
                    let mut p = r.split('/');
                    let n: f64 = p.next().and_then(|x| x.parse().ok()).unwrap_or(60.0);
                    let d: f64 = p.next().and_then(|x| x.parse().ok()).unwrap_or(1.0);
                    fps = if d > 0.0 { n / d } else { 60.0 };
                }
                frames = s["nb_frames"]
                    .as_str()
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
            }
            "audio" => {
                has_audio = true;
                sr = s["sample_rate"]
                    .as_str()
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(48000);
            }
            _ => {}
        }
    }
    Ok((w, h, fps, frames, has_audio, sr))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let input = PathBuf::from(parse_arg(&args, "--input").expect("--input required"));
    let output = PathBuf::from(parse_arg(&args, "--output").expect("--output required"));
    let mult = parse_arg(&args, "--mult").unwrap_or_else(|| "5x".to_string());
    let backend = parse_arg(&args, "--backend").unwrap_or_else(|| "auto".to_string());
    let model = parse_arg(&args, "--model").unwrap_or_else(|| "rife-v4.6".to_string());
    let gpu_type = parse_arg(&args, "--gpu-type").unwrap_or_else(|| "nvidia".to_string());
    let codec = parse_arg(&args, "--codec").unwrap_or_else(|| "h264".to_string());
    let ffmpeg = PathBuf::from(parse_arg(&args, "--ffmpeg").unwrap_or_else(|| {
        let local = PathBuf::from("sidecars/bin/ffmpeg.exe");
        if local.is_file() {
            local.to_string_lossy().into_owned()
        } else {
            "ffmpeg".to_string()
        }
    }));
    let ffprobe = PathBuf::from(parse_arg(&args, "--ffprobe").unwrap_or_else(|| {
        let local = PathBuf::from("sidecars/bin/ffprobe.exe");
        if local.is_file() {
            local.to_string_lossy().into_owned()
        } else {
            "ffprobe".to_string()
        }
    }));
    let svfi_dir = parse_arg(&args, "--svfi-dir")
        .or_else(|| std::env::var("SVFI_DIR").ok())
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    let (w, h, src_fps, total_frames, has_audio, sr) =
        probe_video(&ffprobe, &input).expect("ffprobe failed");

    let settings = BlurSettings {
        engine: "native".to_string(),
        interpolated_fps: mult,
        rife_backend: backend.clone(),
        rife_model_variant: model.clone(),
        gpu_type,
        codec,
        blur: true,
        blur_amount: 1.0,
        blur_output_fps: 60,
        rife_scale: 0.0,
        ..Default::default()
    };

    let discovery = discover_native_runtime(svfi_dir.as_deref());
    let ort_dll = parse_arg(&args, "--ort-dll")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| discovery.ort_dll.clone())
        .expect("onnxruntime.dll not found");
    let scale_variant = resolve_scale_variant(settings.rife_scale, w, h);
    let model_path =
        resolve_onnx_model_path_in_dirs(&discovery.model_search_dirs, &model, scale_variant)
            .or_else(|| {
                discovery.discovered_models.first().and_then(|name| {
                    discovery
                        .model_search_dirs
                        .iter()
                        .map(|d| d.join(name))
                        .find(|p| p.is_file())
                })
            })
            .expect("RIFE .onnx model not found");

    let trt_cache = std::env::temp_dir().join("x1t-blur-bench-trt");
    let mut interp = OrtRifeInterpolator::new(
        &ort_dll,
        &model_path,
        &backend,
        0,
        settings.rife_fp16,
        settings.rife_ensemble,
        Some(&trt_cache),
    )
    .expect("OrtRifeInterpolator::new failed");

    let active_ep = interp.active_ep().to_string();
    let input_shape_debug = interp.input_shape_debug().to_string();

    let source =
        FfmpegPipeSource::spawn(&ffmpeg, &input, w as usize, h as usize, &settings, |_| {})
            .expect("FfmpegPipeSource failed");
    let sink = FfmpegPipeSink::spawn(
        &ffmpeg,
        &input,
        &output,
        w as usize,
        h as usize,
        settings.blur_output_fps,
        has_audio,
        sr,
        &settings,
        |_| {},
    )
    .expect("FfmpegPipeSink failed");

    let cancel = AtomicBool::new(false);
    let stats = run_native_blur_pipeline(
        Box::new(source),
        Box::new(sink),
        Some(&mut interp as &mut dyn FrameInterpolator),
        &settings,
        src_fps,
        (total_frames > 0).then_some(total_frames),
        &cancel,
        |_| {},
    )
    .expect("pipeline failed");

    let pipe_ms = stats.decode_ms + stats.encode_ms;
    let pipe_overhead_pct = if stats.elapsed_ms > 0 {
        (pipe_ms as f64 / stats.elapsed_ms as f64) * 100.0
    } else {
        0.0
    };
    let out_fps = if stats.elapsed_ms > 0 {
        stats.output_frames as f64 / (stats.elapsed_ms as f64 / 1000.0)
    } else {
        0.0
    };

    let summary = json!({
        "ort_dll": ort_dll.to_string_lossy(),
        "model_path": model_path.to_string_lossy(),
        "active_ep": active_ep,
        "input_shape_debug": input_shape_debug,
        "output_frames": stats.output_frames,
        "interpolated_subframes": stats.interpolated_subframes,
        "scene_cuts_detected": stats.scene_cuts_detected,
        "elapsed_ms": stats.elapsed_ms,
        "fps": (out_fps * 100.0).round() / 100.0,
        "decode_ms": stats.decode_ms,
        "interp_ms": stats.interp_ms,
        "accum_ms": stats.accum_ms,
        "encode_ms": stats.encode_ms,
        "pipe_overhead_pct": (pipe_overhead_pct * 100.0).round() / 100.0,
    });
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
}
