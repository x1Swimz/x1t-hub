use crate::blur_tools::{self, BlurJobManager};
use crate::fps_tools::{self, shell_path};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tauri::{AppHandle, Emitter};
use x1t_core::settings::FpsSettings;
use x1t_smooth::probe::{probe_video_file, SmoothVideoProbe};
use x1t_smooth::settings::{resolve_and_validate, OutputMode, SmoothSettings};

pub const SMOOTH_PROGRESS_EVENT: &str = "x1t:smooth-progress";

#[derive(Debug, Clone, Serialize)]
pub struct SmoothProgressEvent {
    pub input: String,
    pub stage: String,
    pub frame: u64,
    pub total_frames: u64,
    pub percent: f64,
    pub fps: f64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmoothRenderResult {
    pub ok: bool,
    pub input: String,
    pub output: Option<String>,
    pub engine: String,
    pub active_ep: String,
    pub elapsed_ms: u64,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

fn home_x1t_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".x1t-hub")
}

pub fn settings_path() -> PathBuf {
    home_x1t_dir().join("smooth_settings.json")
}

pub fn load_smooth_settings(path: Option<&Path>) -> SmoothSettings {
    let target = path.map(Path::to_path_buf).unwrap_or_else(settings_path);
    let Ok(raw) = std::fs::read_to_string(&target) else {
        return SmoothSettings::default();
    };
    serde_json::from_str::<SmoothSettings>(&raw).unwrap_or_default()
}

pub fn save_smooth_settings(
    settings: &SmoothSettings,
    path: Option<&Path>,
) -> Result<SmoothSettings, String> {
    let target = path.map(Path::to_path_buf).unwrap_or_else(settings_path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json_text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(&target, json_text).map_err(|e| e.to_string())?;
    Ok(settings.clone())
}

fn resolve_ffmpeg_and_ffprobe(app: Option<&AppHandle>) -> Result<(PathBuf, PathBuf), String> {
    let rt = blur_tools::detect_runtime(app, None);
    if let (Some(ff), Some(fp)) = (rt.ffmpeg_path.as_deref(), rt.ffprobe_path.as_deref()) {
        return Ok((PathBuf::from(ff), PathBuf::from(fp)));
    }
    let fps_settings = FpsSettings::load(None);
    let ff_dir = fps_tools::resolve_ffmpeg_dir(app, &fps_settings);
    let paths = x1t_fps::ffmpeg::locate_ffmpeg_paths(ff_dir.as_deref())
        .ok_or_else(|| "FFmpeg and ffprobe not found".to_string())?;
    Ok((paths.ffmpeg, paths.ffprobe))
}

pub fn probe_video(app: Option<&AppHandle>, input: &Path) -> Result<SmoothVideoProbe, String> {
    let (_, ffprobe) = resolve_ffmpeg_and_ffprobe(app)?;
    probe_video_file(&ffprobe, &shell_path(input)).map_err(String::from)
}

fn resolve_output_path(input: &Path, settings: &SmoothSettings) -> PathBuf {
    let out_dir = if !settings.output_dir.trim().is_empty() {
        PathBuf::from(settings.output_dir.trim())
    } else {
        input
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let suffix = if settings.output_suffix.trim().is_empty() {
        "_smooth"
    } else {
        settings.output_suffix.trim()
    };
    let ext = settings.preset.container_ext();
    let mut candidate = out_dir.join(format!("{stem}{suffix}.{ext}"));
    if candidate == input {
        candidate = out_dir.join(format!("{stem}{suffix}_out.{ext}"));
    }
    candidate
}

fn emit_progress(
    app: &AppHandle,
    input: &str,
    stage: &str,
    frame: u64,
    total_frames: u64,
    fps: f64,
    message: &str,
) {
    let percent = if total_frames > 0 {
        ((frame as f64 / total_frames as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let _ = app.emit(
        SMOOTH_PROGRESS_EVENT,
        SmoothProgressEvent {
            input: input.to_string(),
            stage: stage.to_string(),
            frame,
            total_frames,
            percent,
            fps,
            message: message.to_string(),
        },
    );
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn select_ort_backend(requested: &str, available: &[String]) -> String {
    let req = requested.trim().to_ascii_lowercase();
    let has = |b: &str| available.iter().any(|x| x == b);
    match req.as_str() {
        "trt" | "cuda" | "ov_gpu" | "ort_dml" => req,
        _ => {
            for candidate in ["trt", "cuda", "ov_gpu", "ort_dml"] {
                if has(candidate) {
                    return candidate.to_string();
                }
            }
            "ort_dml".to_string()
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn render_video(
    app: &AppHandle,
    manager: &BlurJobManager,
    input: &Path,
    settings: &SmoothSettings,
    clamp_to_cap: bool,
) -> Result<SmoothRenderResult, String> {
    use x1t_blur::pipe_io::{
        FfmpegPipeSink, FfmpegPipeSource, SmoothAudioPlan, SmoothDecodeConfig, SmoothEncodeConfig,
    };
    use x1t_blur::rife::{
        discover_native_runtime, resolve_onnx_model_path_in_dirs, OrtRifeInterpolator,
    };
    use x1t_blur::settings::ScaleVariant;
    use x1t_smooth::engine::{InterpolationEngine, OrtRifeEngine};
    use x1t_smooth::pipeline::run_smooth_pipeline;
    use x1t_smooth::SmoothError;

    let clean_input = shell_path(input);
    if !clean_input.is_file() {
        return Err(format!(
            "Input file does not exist: {}",
            clean_input.display()
        ));
    }

    let _render_guard = manager.begin_render()?;
    manager.reset_cancel();

    let started = Instant::now();
    let input_str = clean_input.to_string_lossy().into_owned();

    let (ffmpeg, ffprobe) = resolve_ffmpeg_and_ffprobe(Some(app))?;
    let probe = probe_video_file(&ffprobe, &clean_input).map_err(String::from)?;
    let mut plan = resolve_and_validate(&probe, settings, clamp_to_cap).map_err(String::from)?;
    if plan.was_clamped {
        for w in &plan.warnings {
            eprintln!("[x1t-smooth] {input_str}: {w}");
            emit_progress(
                app,
                &input_str,
                "warning",
                0,
                plan.expected_output_frames,
                0.0,
                w,
            );
        }
    }

    let discovery = discover_native_runtime(None);
    let ort_dll = discovery
        .ort_dll
        .as_deref()
        .ok_or_else(|| "ONNX Runtime (onnxruntime.dll) is not installed".to_string())?;

    let desired_scale = settings.scale_variant(probe.width, probe.height);
    let exact_scale05 = resolve_onnx_model_path_in_dirs(
        &discovery.model_search_dirs,
        &settings.model_variant,
        ScaleVariant::Scale05,
    );
    let model_path = resolve_onnx_model_path_in_dirs(
        &discovery.model_search_dirs,
        &settings.model_variant,
        desired_scale,
    )
    .or_else(|| {
        if desired_scale == ScaleVariant::Scale05 {
            plan.warnings.push(format!(
                "Model '{}' has no scale05 variant; falling back to scale10",
                settings.model_variant
            ));
            resolve_onnx_model_path_in_dirs(
                &discovery.model_search_dirs,
                &settings.model_variant,
                ScaleVariant::Scale10,
            )
        } else {
            None
        }
    })
    .ok_or_else(|| {
        format!(
            "RIFE ONNX model '{}' not found in {}",
            settings.model_variant,
            discovery.models_dir.display()
        )
    })?;

    let backend = select_ort_backend(&settings.rife_backend, &discovery.available_backends);
    let trt_cache = x1t_blur::rife::trt_cache_subdir(
        &blur_tools::trt_cache_dir(),
        &model_path,
        probe.width as usize,
        probe.height as usize,
    );

    let init_msg = if backend == "trt" {
        let has_engine = std::fs::read_dir(&trt_cache).ok().is_some_and(|rd| {
            rd.flatten().any(|e| {
                e.path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("engine"))
            })
        });
        if has_engine {
            "Loading cached TensorRT FP16 engine...".to_string()
        } else {
            "Building TensorRT FP16 engine cache (first run may take 1–2 min)...".to_string()
        }
    } else {
        format!("Loading RIFE model ({backend})...")
    };

    emit_progress(
        app,
        &input_str,
        "init",
        0,
        plan.expected_output_frames,
        0.0,
        &init_msg,
    );

    let ort_interp = OrtRifeInterpolator::new(
        ort_dll,
        &model_path,
        &backend,
        settings.rife_gpu_index,
        settings.rife_fp16,
        settings.rife_ensemble,
        Some(&trt_cache),
    )
    .map_err(String::from)?;

    let mut engine = OrtRifeEngine::new(ort_interp, exact_scale05.is_some());
    let caps = engine.capabilities();
    if caps.active_ep == "TensorRT" {
        engine
            .warmup(probe.width as usize, probe.height as usize)
            .map_err(String::from)?;
    }
    let stage_label = format!("smooth ({})", caps.active_ep);

    let output = resolve_output_path(&clean_input, settings);
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let cfr_fps = if probe.is_vfr && settings.normalize_cfr {
        Some(probe.source_fps)
    } else {
        None
    };

    let decode_cfg = SmoothDecodeConfig {
        gpu_decoding: settings.gpu_decoding,
        gpu_type: settings.gpu_type.clone(),
        cfr_fps,
    };

    let audio_plan = match settings.output_mode {
        OutputMode::SmoothFps => SmoothAudioPlan::Passthrough,
        OutputMode::SlowMotion => match plan.audio_stretch_ratio {
            Some(ratio) => SmoothAudioPlan::Stretch {
                ratio,
                sample_rate: probe.audio_sample_rate,
            },
            None => SmoothAudioPlan::Mute,
        },
    };

    let encode_cfg = SmoothEncodeConfig {
        out_fps: plan.output_fps,
        has_audio: probe.has_audio,
        audio: audio_plan,
        gpu_type: settings.gpu_type.clone(),
        codec: settings.preset.codec_name().to_string(),
        quality: settings.quality,
        encode_profile: settings.encode_profile.clone(),
        preset: settings.preset.preset_key().to_string(),
    };

    let mut spawned_pids = Vec::new();
    let source = FfmpegPipeSource::spawn_smooth(
        &ffmpeg,
        &clean_input,
        probe.width as usize,
        probe.height as usize,
        &decode_cfg,
        |pid| {
            manager.register_pid(pid);
            spawned_pids.push(pid);
        },
    )
    .map_err(String::from)?;

    let sink = match FfmpegPipeSink::spawn_smooth(
        &ffmpeg,
        &clean_input,
        &output,
        probe.width as usize,
        probe.height as usize,
        &encode_cfg,
        |pid| {
            manager.register_pid(pid);
            spawned_pids.push(pid);
        },
    ) {
        Ok(s) => s,
        Err(e) => {
            for pid in spawned_pids {
                manager.unregister_pid(pid);
            }
            return Err(e.to_string());
        }
    };

    let mut last_emit: Option<Instant> = None;
    let res = run_smooth_pipeline(
        Box::new(source),
        Box::new(sink),
        &mut engine,
        plan.effective_multiplier,
        settings.scene_detect,
        settings.sc_threshold,
        plan.expected_output_frames,
        manager.cancel_flag(),
        |p| {
            let is_final = p.total_frames > 0 && p.frame >= p.total_frames;
            let should_emit = is_final
                || last_emit.is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(150));
            if should_emit {
                last_emit = Some(Instant::now());
                emit_progress(
                    app,
                    &input_str,
                    &stage_label,
                    p.frame,
                    p.total_frames,
                    p.fps,
                    &format!("Frame {}/{} ({:.1} fps)", p.frame, p.total_frames, p.fps),
                );
            }
        },
    );

    drop(engine);
    for pid in spawned_pids {
        manager.unregister_pid(pid);
    }

    let elapsed_ms = started.elapsed().as_millis() as u64;
    match res {
        Ok(_) if output.is_file() => {
            emit_progress(
                app,
                &input_str,
                "done",
                plan.expected_output_frames,
                plan.expected_output_frames,
                0.0,
                "Completed",
            );
            Ok(SmoothRenderResult {
                ok: true,
                input: input_str,
                output: Some(shell_path(&output).to_string_lossy().into_owned()),
                engine: caps.id.to_string(),
                active_ep: caps.active_ep,
                elapsed_ms,
                warnings: plan.warnings,
                error: None,
            })
        }
        Ok(_) => {
            let _ = std::fs::remove_file(&output);
            Ok(SmoothRenderResult {
                ok: false,
                input: input_str,
                output: None,
                engine: caps.id.to_string(),
                active_ep: caps.active_ep,
                elapsed_ms,
                warnings: plan.warnings,
                error: Some("Smooth Frame finished without producing output file".to_string()),
            })
        }
        Err(SmoothError::Cancelled) => {
            let _ = std::fs::remove_file(&output);
            Ok(SmoothRenderResult {
                ok: false,
                input: input_str,
                output: None,
                engine: caps.id.to_string(),
                active_ep: caps.active_ep,
                elapsed_ms,
                warnings: plan.warnings,
                error: Some("Render cancelled".to_string()),
            })
        }
        Err(e) => {
            let _ = std::fs::remove_file(&output);
            Ok(SmoothRenderResult {
                ok: false,
                input: input_str,
                output: None,
                engine: caps.id.to_string(),
                active_ep: caps.active_ep,
                elapsed_ms,
                warnings: plan.warnings,
                error: Some(e.to_string()),
            })
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn render_video(
    _app: &AppHandle,
    _manager: &BlurJobManager,
    _input: &Path,
    _settings: &SmoothSettings,
    _clamp_to_cap: bool,
) -> Result<SmoothRenderResult, String> {
    Err("Smooth Frame GPU interpolation is only supported on desktop".to_string())
}

pub const SMOOTH_INSTALL_PROGRESS_EVENT: &str = "x1t:smooth-install-progress";

pub fn import_local_model(
    manager: &BlurJobManager,
    src_path: &Path,
) -> Result<x1t_blur::runtime_manager::RuntimeInstallStatus, String> {
    let _install_guard = manager.begin_install()?;
    let models_dir = x1t_blur::rife::managed_blur_runtime_dir().join("models");
    x1t_blur::runtime_manager::import_local_model(&shell_path(src_path), &models_dir)
        .map_err(String::from)?;
    Ok(x1t_blur::runtime_manager::inspect_runtime_status(None))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub async fn install_model(
    app: AppHandle,
    manager: &BlurJobManager,
    variant: String,
) -> Result<x1t_blur::runtime_manager::RuntimeInstallStatus, String> {
    let _install_guard = manager.begin_install()?;
    manager.reset_install_cancel();
    let runtime_root = x1t_blur::rife::managed_blur_runtime_dir();
    let manifest = x1t_blur::manifest::RuntimeManifest::default();
    let mut last_emit: Option<Instant> = None;

    x1t_blur::runtime_manager::install_manifest_model(
        &runtime_root,
        &variant,
        &manifest,
        manager.install_cancel_flag(),
        |prog| {
            let is_done = prog.stage == "done" || prog.percent >= 100.0;
            let should_emit = is_done
                || last_emit.is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(150));
            if should_emit {
                last_emit = Some(Instant::now());
                let _ = app.emit(SMOOTH_INSTALL_PROGRESS_EVENT, &prog);
            }
        },
    )
    .await
    .map_err(String::from)
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub async fn install_model(
    _app: AppHandle,
    _manager: &BlurJobManager,
    _variant: String,
) -> Result<x1t_blur::runtime_manager::RuntimeInstallStatus, String> {
    Err("Model downloads are only supported on desktop".to_string())
}
