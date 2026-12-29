use crate::batch_queue::BatchQueueManager;
use crate::blur_tools::BlurJobManager;
use crate::fps_tools::{self, shell_path};
use crate::subtitles::{finalize_partial_file, partial_output_path, RemovePartialOnDrop};
use crate::ud::CREATE_NO_WINDOW;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use x1t_core::fps_types::VideoInfo;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const COMPRESS_PROGRESS_EVENT: &str = "x1t:compress-progress";
const PROGRESS_THROTTLE: Duration = Duration::from_millis(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompressFormat {
    Mp4H264,
    Mp4Av1,
    WebmAv1,
    Gif,
}

impl CompressFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4H264 | Self::Mp4Av1 => "mp4",
            Self::WebmAv1 => "webm",
            Self::Gif => "gif",
        }
    }

    pub fn is_av1(self) -> bool {
        matches!(self, Self::Mp4Av1 | Self::WebmAv1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QualityMode {
    FastGpu,
    ExtraQuality2Pass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompressPriority {
    Auto,
    SmoothMotion,
    SharpPicture,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetCompressRequest {
    pub input_path: String,
    pub output_path: Option<String>,
    pub target_size_mb: f64,
    pub format: CompressFormat,
    pub quality_mode: QualityMode,
    pub priority: CompressPriority,
    pub mute_audio: bool,
    pub skip_start_sec: Option<f64>,
    pub skip_end_sec: Option<f64>,
    pub auto_downscale: bool,
    pub copy_to_clipboard: bool,
    pub max_retries: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressPlan {
    pub effective_duration_sec: f64,
    pub video_bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
    pub target_height: Option<u32>,
    pub target_fps: Option<u32>,
    pub encoder: String,
    pub estimated_size_mb: f64,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressFileSummary {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ProgressPayload {
    input: String,
    percent: f64,
}

pub fn validate_request(req: &TargetCompressRequest) -> Result<(), String> {
    if req.input_path.trim().is_empty() {
        return Err("Input path is empty".to_string());
    }
    if !req.target_size_mb.is_finite() || req.target_size_mb <= 0.1 {
        return Err("Target size must be greater than 0.1 MB".to_string());
    }
    let skip_start = req.skip_start_sec.unwrap_or(0.0);
    let skip_end = req.skip_end_sec.unwrap_or(0.0);
    if !skip_start.is_finite() || skip_start < 0.0 {
        return Err("skip_start_sec must be >= 0".to_string());
    }
    if !skip_end.is_finite() || skip_end < 0.0 {
        return Err("skip_end_sec must be >= 0".to_string());
    }
    Ok(())
}

pub fn default_output_path(input: &Path, format: CompressFormat) -> PathBuf {
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("output");
    parent.join(format!("{stem}_cmp.{}", format.extension()))
}

pub fn resolve_output_path(req: &TargetCompressRequest) -> PathBuf {
    if let Some(custom) = req.output_path.as_deref().map(str::trim) {
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
    }
    default_output_path(Path::new(&req.input_path), req.format)
}

fn pick_encoder(format: CompressFormat, mode: QualityMode) -> &'static str {
    match (format, mode) {
        (CompressFormat::Gif, _) => "gif",
        (CompressFormat::Mp4H264, QualityMode::FastGpu) => "h264_nvenc",
        (CompressFormat::Mp4H264, QualityMode::ExtraQuality2Pass) => "libx264",
        (CompressFormat::Mp4Av1 | CompressFormat::WebmAv1, QualityMode::FastGpu) => "av1_nvenc",
        (CompressFormat::Mp4Av1 | CompressFormat::WebmAv1, QualityMode::ExtraQuality2Pass) => {
            "libsvtav1"
        }
    }
}

pub fn calculate_compress_plan(
    info: &VideoInfo,
    req: &TargetCompressRequest,
) -> Result<CompressPlan, String> {
    validate_request(req)?;
    if !info.duration_s.is_finite() || info.duration_s <= 0.0 {
        return Err("Input video duration is invalid or unknown".to_string());
    }

    let skip_start = req.skip_start_sec.unwrap_or(0.0);
    let skip_end = req.skip_end_sec.unwrap_or(0.0);
    let effective_duration = info.duration_s - skip_start - skip_end;
    if !effective_duration.is_finite() || effective_duration < 0.5 {
        return Err(format!(
            "Remaining duration ({effective_duration:.2}s) must be at least 0.5s after trimming"
        ));
    }

    // 6% container overhead margin (1 MB = 8192 kb)
    let total_kbps = (req.target_size_mb * 8192.0 * 0.94) / effective_duration;

    let audio_bitrate_kbps: u32 =
        if req.mute_audio || !info.has_audio || req.format == CompressFormat::Gif {
            0
        } else if total_kbps >= 1000.0 {
            128
        } else if total_kbps >= 450.0 {
            96
        } else {
            64
        };

    let video_bitrate_kbps = (total_kbps - f64::from(audio_bitrate_kbps)).max(100.0) as u32;
    let warning = if video_bitrate_kbps < 150 {
        Some(
            "Video bitrate is below 150 kbps — consider trimming the clip or raising the target size."
                .to_string(),
        )
    } else {
        None
    };

    let src_h = if info.height > 0 { info.height } else { 720 };
    let src_fps_raw = info.fps();
    let src_fps = if src_fps_raw.is_finite() && src_fps_raw > 0.0 {
        src_fps_raw.round().clamp(1.0, 240.0) as u32
    } else {
        30
    };

    let (target_height, target_fps) = if req.format == CompressFormat::Gif {
        let h = src_h.min(480);
        (Some(h), Some(12))
    } else if req.auto_downscale {
        let factor: f64 = if req.format.is_av1() { 0.75 } else { 1.0 };
        let high_thresh = (1800.0 * factor).round() as u32;
        let mid_thresh = (900.0 * factor).round() as u32;
        let low_thresh = (400.0 * factor).round() as u32;

        if video_bitrate_kbps >= high_thresh {
            let h = src_h.min(1080);
            let f = if req.priority == CompressPriority::SmoothMotion {
                src_fps.min(60)
            } else {
                src_fps
            };
            (Some(h), Some(f))
        } else if video_bitrate_kbps >= mid_thresh {
            let h = src_h.min(720);
            let f = if req.priority == CompressPriority::SmoothMotion {
                src_fps
            } else {
                src_fps.min(30)
            };
            (Some(h), Some(f))
        } else if video_bitrate_kbps >= low_thresh {
            let h = src_h.min(480);
            (Some(h), Some(src_fps.min(30)))
        } else {
            let h = src_h.min(360);
            let f = if req.priority == CompressPriority::SmoothMotion {
                src_fps.min(30)
            } else {
                src_fps.min(24)
            };
            (Some(h), Some(f))
        }
    } else {
        (None, None)
    };

    let encoder = pick_encoder(req.format, req.quality_mode).to_string();
    let est_kbps = f64::from(video_bitrate_kbps + audio_bitrate_kbps);
    let estimated_size_mb =
        ((est_kbps * effective_duration) / 8192.0 / 0.94 * 100.0).round() / 100.0;

    Ok(CompressPlan {
        effective_duration_sec: (effective_duration * 1000.0).round() / 1000.0,
        video_bitrate_kbps,
        audio_bitrate_kbps,
        target_height,
        target_fps,
        encoder,
        estimated_size_mb,
        warning,
    })
}

pub fn calculate_retry_bitrate(current_kbps: u32, target_bytes: u64, actual_bytes: u64) -> u32 {
    if actual_bytes == 0 || target_bytes == 0 {
        return current_kbps.max(100);
    }
    let ratio = target_bytes as f64 / actual_bytes as f64;
    let next = (f64::from(current_kbps) * ratio * 0.94) as u32;
    next.max(100)
}

pub fn preview_compress_plan_path(
    app: Option<&AppHandle>,
    req: &TargetCompressRequest,
) -> Result<CompressPlan, String> {
    validate_request(req)?;
    let input = Path::new(&req.input_path);
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", req.input_path));
    }
    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(app, &fps_settings);
    let info = x1t_fps::probe_file(input, ff_dir.as_deref()).map_err(|e| e.to_string())?;
    calculate_compress_plan(&info, req)
}

pub fn probe_file_summaries(
    app: Option<&AppHandle>,
    paths: &[String],
) -> Result<Vec<CompressFileSummary>, String> {
    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(app, &fps_settings);
    let mut out = Vec::with_capacity(paths.len());
    for raw in paths {
        let p = Path::new(raw);
        if !p.is_file() {
            continue;
        }
        let size_bytes = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(raw)
            .to_string();
        match x1t_fps::probe_file(p, ff_dir.as_deref()) {
            Ok(info) => out.push(CompressFileSummary {
                path: raw.clone(),
                name,
                size_bytes,
                duration_sec: info.duration_s,
                width: info.width,
                height: info.height,
                fps: info.fps(),
                has_audio: info.has_audio,
            }),
            Err(err) => return Err(format!("Failed to probe {name}: {err}")),
        }
    }
    Ok(out)
}

fn push_trim_args(args: &mut Vec<String>, req: &TargetCompressRequest, effective_duration: f64) {
    let skip_start = req.skip_start_sec.unwrap_or(0.0);
    let skip_end = req.skip_end_sec.unwrap_or(0.0);
    if skip_start > 0.0 {
        args.push("-ss".into());
        args.push(format!("{skip_start:.3}"));
    }
    if skip_start > 0.0 || skip_end > 0.0 {
        args.push("-t".into());
        args.push(format!("{effective_duration:.3}"));
    }
}

fn build_video_filter(plan: &CompressPlan) -> Option<String> {
    let mut filters = Vec::new();
    if let Some(h) = plan.target_height {
        // Ensure even height/width for H.264/AV1 encoders
        let even_h = (h / 2) * 2;
        filters.push(format!("scale=-2:{even_h}:flags=lanczos"));
    }
    if let Some(fps) = plan.target_fps {
        filters.push(format!("fps={fps}"));
    }
    if filters.is_empty() {
        None
    } else {
        Some(filters.join(","))
    }
}

fn audio_codec_for(format: CompressFormat) -> &'static str {
    match format {
        CompressFormat::WebmAv1 => "libopus",
        _ => "aac",
    }
}

fn null_sink() -> &'static str {
    #[cfg(windows)]
    {
        "NUL"
    }
    #[cfg(not(windows))]
    {
        "/dev/null"
    }
}

fn build_fast_args(
    input: &Path,
    output: &Path,
    req: &TargetCompressRequest,
    plan: &CompressPlan,
    encoder: &str,
    video_kbps: u32,
) -> Vec<String> {
    let mut args = vec![
        "-y".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
    ];
    push_trim_args(&mut args, req, plan.effective_duration_sec);
    args.push("-i".into());
    args.push(input.to_string_lossy().into_owned());

    if let Some(vf) = build_video_filter(plan) {
        args.push("-vf".into());
        args.push(vf);
    }

    let maxrate = (f64::from(video_kbps) * 1.15).round() as u32;
    let bufsize = video_kbps.saturating_mul(2);

    args.push("-c:v".into());
    args.push(encoder.into());
    match encoder {
        "av1_nvenc" => {
            args.extend([
                "-preset".into(),
                "p6".into(),
                "-rc".into(),
                "vbr".into(),
                "-multipass".into(),
                "fullres".into(),
                "-b:v".into(),
                format!("{video_kbps}k"),
                "-maxrate".into(),
                format!("{maxrate}k"),
                "-bufsize".into(),
                format!("{bufsize}k"),
            ]);
        }
        "h264_nvenc" => {
            args.extend([
                "-preset".into(),
                "p6".into(),
                "-profile:v".into(),
                "high".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-rc".into(),
                "vbr".into(),
                "-multipass".into(),
                "fullres".into(),
                "-b:v".into(),
                format!("{video_kbps}k"),
                "-maxrate".into(),
                format!("{maxrate}k"),
                "-bufsize".into(),
                format!("{bufsize}k"),
            ]);
        }
        "libx264" => {
            args.extend([
                "-preset".into(),
                "medium".into(),
                "-profile:v".into(),
                "high".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-b:v".into(),
                format!("{video_kbps}k"),
                "-maxrate".into(),
                format!("{maxrate}k"),
                "-bufsize".into(),
                format!("{bufsize}k"),
            ]);
        }
        "libsvtav1" => {
            args.extend([
                "-preset".into(),
                "6".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-b:v".into(),
                format!("{video_kbps}k"),
                "-maxrate".into(),
                format!("{maxrate}k"),
                "-bufsize".into(),
                format!("{bufsize}k"),
            ]);
        }
        "libaom-av1" => {
            args.extend([
                "-cpu-used".into(),
                "6".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-b:v".into(),
                format!("{video_kbps}k"),
                "-maxrate".into(),
                format!("{maxrate}k"),
                "-bufsize".into(),
                format!("{bufsize}k"),
            ]);
        }
        _ => {
            args.extend(["-b:v".into(), format!("{video_kbps}k")]);
        }
    }

    if plan.audio_bitrate_kbps == 0 {
        args.push("-an".into());
    } else {
        args.extend([
            "-c:a".into(),
            audio_codec_for(req.format).into(),
            "-b:a".into(),
            format!("{}k", plan.audio_bitrate_kbps),
        ]);
    }

    if matches!(req.format, CompressFormat::Mp4H264 | CompressFormat::Mp4Av1) {
        args.extend(["-movflags".into(), "+faststart".into()]);
    }
    args.push(output.to_string_lossy().into_owned());
    args
}

struct TwoPassArgsParams<'a> {
    input: &'a Path,
    output: &'a Path,
    req: &'a TargetCompressRequest,
    plan: &'a CompressPlan,
    encoder: &'a str,
    video_kbps: u32,
    pass: u8,
    passlog: &'a Path,
}

fn build_2pass_args(p: &TwoPassArgsParams<'_>) -> Vec<String> {
    let mut args = vec![
        "-y".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
    ];
    push_trim_args(&mut args, p.req, p.plan.effective_duration_sec);
    args.push("-i".into());
    args.push(p.input.to_string_lossy().into_owned());

    if let Some(vf) = build_video_filter(p.plan) {
        args.push("-vf".into());
        args.push(vf);
    }

    args.extend([
        "-c:v".into(),
        p.encoder.into(),
        "-b:v".into(),
        format!("{}k", p.video_kbps),
        "-pix_fmt".into(),
        "yuv420p".into(),
    ]);
    match p.encoder {
        "libx264" => args.extend(["-preset".into(), "medium".into()]),
        "libsvtav1" => args.extend(["-preset".into(), "6".into()]),
        "libaom-av1" => args.extend(["-cpu-used".into(), "6".into()]),
        _ => {}
    }

    args.extend([
        "-pass".into(),
        p.pass.to_string(),
        "-passlogfile".into(),
        p.passlog.to_string_lossy().into_owned(),
    ]);

    if p.pass == 1 {
        args.extend(["-an".into(), "-f".into(), "null".into(), null_sink().into()]);
    } else {
        if p.plan.audio_bitrate_kbps == 0 {
            args.push("-an".into());
        } else {
            args.extend([
                "-c:a".into(),
                audio_codec_for(p.req.format).into(),
                "-b:a".into(),
                format!("{}k", p.plan.audio_bitrate_kbps),
            ]);
        }
        if matches!(
            p.req.format,
            CompressFormat::Mp4H264 | CompressFormat::Mp4Av1
        ) {
            args.extend(["-movflags".into(), "+faststart".into()]);
        }
        args.push(p.output.to_string_lossy().into_owned());
    }
    args
}

fn has_ffmpeg_encoder(ffmpeg: &Path, encoder: &str) -> bool {
    let mut cmd = Command::new(shell_path(ffmpeg));
    cmd.args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let Ok(out) = cmd.output() else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .any(|line| line.split_whitespace().nth(1) == Some(encoder))
}

fn resolve_av1_cpu_encoder(ffmpeg: &Path) -> &'static str {
    if has_ffmpeg_encoder(ffmpeg, "libsvtav1") {
        "libsvtav1"
    } else {
        "libaom-av1"
    }
}

fn gif_width_for(info: &VideoInfo, plan: &CompressPlan) -> u32 {
    if info.width == 0 || info.height == 0 {
        return 480;
    }
    if let Some(target_h) = plan.target_height {
        let w =
            (f64::from(info.width) * (f64::from(target_h) / f64::from(info.height))).round() as u32;
        return w.clamp(160, 640);
    }
    info.width.min(480)
}

struct FfmpegRunParams<'a> {
    app: &'a AppHandle,
    ffmpeg: &'a Path,
    args: &'a [String],
    manager: &'a BlurJobManager,
    input_label: &'a str,
    duration_sec: f64,
    pct_start: f64,
    pct_end: f64,
}

fn run_ffmpeg_with_progress(p: &FfmpegRunParams<'_>) -> Result<(), String> {
    let mut cmd = Command::new(shell_path(p.ffmpeg));
    cmd.args(p.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn ffmpeg: {e}"))?;
    let pid = child.id();
    p.manager.register_pid(pid);

    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut tail: VecDeque<String> = VecDeque::with_capacity(5);
            let mut line = String::new();
            let mut reader = BufReader::new(err);
            while let Ok(n) = reader.read_line(&mut line) {
                if n == 0 {
                    break;
                }
                let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                if tail.len() >= 5 {
                    tail.pop_front();
                }
                tail.push_back(trimmed.chars().take(512).collect());
                line.clear();
            }
            tail
        })
    });

    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut last_emit = -1.0_f64;
        let mut last_emit_at: Option<Instant> = None;
        while let Ok(n) = reader.read_line(&mut line) {
            if n == 0 {
                break;
            }
            if let Some(val) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = val.trim().parse::<f64>() {
                    if p.duration_sec > 0.0 {
                        let frac = (us / 1_000_000.0 / p.duration_sec).clamp(0.0, 1.0);
                        let pct = p.pct_start + frac * (p.pct_end - p.pct_start);
                        let now = Instant::now();
                        let time_ok = last_emit_at
                            .is_none_or(|t| now.saturating_duration_since(t) >= PROGRESS_THROTTLE);
                        if (time_ok && pct - last_emit >= 0.5) || pct >= p.pct_end {
                            last_emit = pct;
                            last_emit_at = Some(now);
                            let _ = p.app.emit(
                                COMPRESS_PROGRESS_EVENT,
                                ProgressPayload {
                                    input: p.input_label.to_string(),
                                    percent: pct,
                                },
                            );
                        }
                    }
                }
            }
            line.clear();
        }
    }

    let status = child.wait();
    p.manager.unregister_pid(pid);
    let stderr_tail = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if p.manager.is_cancelled() {
        return Err("Cancelled".to_string());
    }
    let status = status.map_err(|e| format!("FFmpeg wait error: {e}"))?;
    if !status.success() {
        let tail = stderr_tail.into_iter().collect::<Vec<_>>().join(" | ");
        return Err(format!("FFmpeg failed: {tail}"));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn windows_clipboard_args() -> &'static [&'static str] {
    &[
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        "Set-Clipboard -LiteralPath $env:X1T_CLIP_PATH",
    ]
}

pub fn copy_file_to_clipboard(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("File not found: {}", path.display()));
    }
    let canonical = shell_path(&std::fs::canonicalize(path).map_err(|e| e.to_string())?);
    #[cfg(windows)]
    {
        // Always use Windows PowerShell 5.1 (powershell.exe), not pwsh, because PS 7 removed -LiteralPath.
        let mut cmd = Command::new("powershell.exe");
        cmd.args(windows_clipboard_args())
            .env("X1T_CLIP_PATH", canonical.as_os_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000);

        let out = cmd
            .output()
            .map_err(|e| format!("Failed to copy file to clipboard: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                "Clipboard copy failed".to_string()
            } else {
                err
            });
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = canonical;
        Err("File drop clipboard copy is only supported on Windows".to_string())
    }
}

pub fn run_compress_job(
    app: &AppHandle,
    queue: &BatchQueueManager,
    manager: &BlurJobManager,
    job_id: &str,
    req: &TargetCompressRequest,
) -> Result<Option<String>, String> {
    validate_request(req)?;
    let input = Path::new(&req.input_path);
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", req.input_path));
    }

    let _guard = manager.begin_render()?;
    manager.reset_cancel();

    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let info = x1t_fps::probe_file(input, ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let plan = calculate_compress_plan(&info, req)?;
    let output = resolve_output_path(req);
    let partial = partial_output_path(&output, "compress");
    queue.register_temp_path(job_id, partial.clone());
    let _partial_guard = RemovePartialOnDrop(partial.clone());
    let input_label = req.input_path.clone();

    let max_retries = req.max_retries.unwrap_or(2);
    let target_bytes = (req.target_size_mb * 1_048_576.0) as u64;
    let mut video_kbps = plan.video_bitrate_kbps;

    for attempt in 0..=max_retries {
        if manager.is_cancelled() {
            return Err("Cancelled".to_string());
        }

        match req.format {
            CompressFormat::Gif => {
                let palette = std::env::temp_dir().join(format!("x1t_palette_{job_id}.png"));
                queue.register_temp_path(job_id, palette.clone());
                let w = gif_width_for(&info, &plan);
                let vf1 = format!("fps=12,scale={w}:-1:flags=lanczos,palettegen=stats_mode=diff");
                let mut p1 = vec![
                    "-y".into(),
                    "-progress".into(),
                    "pipe:1".into(),
                    "-nostats".into(),
                ];
                push_trim_args(&mut p1, req, plan.effective_duration_sec);
                p1.extend([
                    "-i".into(),
                    input.to_string_lossy().into_owned(),
                    "-vf".into(),
                    vf1,
                    palette.to_string_lossy().into_owned(),
                ]);
                run_ffmpeg_with_progress(&FfmpegRunParams {
                    app,
                    ffmpeg: &ff_paths.ffmpeg,
                    args: &p1,
                    manager,
                    input_label: &input_label,
                    duration_sec: plan.effective_duration_sec,
                    pct_start: 0.0,
                    pct_end: 45.0,
                })?;

                let vf2 = format!(
                    "fps=12,scale={w}:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=3"
                );
                let mut p2 = vec![
                    "-y".into(),
                    "-progress".into(),
                    "pipe:1".into(),
                    "-nostats".into(),
                ];
                push_trim_args(&mut p2, req, plan.effective_duration_sec);
                p2.extend([
                    "-i".into(),
                    input.to_string_lossy().into_owned(),
                    "-i".into(),
                    palette.to_string_lossy().into_owned(),
                    "-lavfi".into(),
                    vf2,
                    partial.to_string_lossy().into_owned(),
                ]);
                run_ffmpeg_with_progress(&FfmpegRunParams {
                    app,
                    ffmpeg: &ff_paths.ffmpeg,
                    args: &p2,
                    manager,
                    input_label: &input_label,
                    duration_sec: plan.effective_duration_sec,
                    pct_start: 45.0,
                    pct_end: 100.0,
                })?;
            }
            _ => match req.quality_mode {
                QualityMode::FastGpu => {
                    let primary = pick_encoder(req.format, QualityMode::FastGpu);
                    let args = build_fast_args(input, &partial, req, &plan, primary, video_kbps);
                    let res = run_ffmpeg_with_progress(&FfmpegRunParams {
                        app,
                        ffmpeg: &ff_paths.ffmpeg,
                        args: &args,
                        manager,
                        input_label: &input_label,
                        duration_sec: plan.effective_duration_sec,
                        pct_start: 0.0,
                        pct_end: 100.0,
                    });
                    if let Err(err) = res {
                        if err == "Cancelled" {
                            return Err(err);
                        }
                        let fallback = if req.format == CompressFormat::Mp4H264 {
                            "libx264"
                        } else {
                            resolve_av1_cpu_encoder(&ff_paths.ffmpeg)
                        };
                        let fb_args =
                            build_fast_args(input, &partial, req, &plan, fallback, video_kbps);
                        run_ffmpeg_with_progress(&FfmpegRunParams {
                            app,
                            ffmpeg: &ff_paths.ffmpeg,
                            args: &fb_args,
                            manager,
                            input_label: &input_label,
                            duration_sec: plan.effective_duration_sec,
                            pct_start: 0.0,
                            pct_end: 100.0,
                        })?;
                    }
                }
                QualityMode::ExtraQuality2Pass => {
                    let passlog = std::env::temp_dir().join(format!("x1t_pass_{job_id}_{attempt}"));
                    queue.register_temp_path(
                        job_id,
                        PathBuf::from(format!("{}-0.log", passlog.to_string_lossy())),
                    );
                    queue.register_temp_path(
                        job_id,
                        PathBuf::from(format!("{}-0.log.mbtree", passlog.to_string_lossy())),
                    );
                    let encoder = if req.format == CompressFormat::Mp4H264 {
                        "libx264"
                    } else {
                        resolve_av1_cpu_encoder(&ff_paths.ffmpeg)
                    };
                    let p1_args = build_2pass_args(&TwoPassArgsParams {
                        input,
                        output: &partial,
                        req,
                        plan: &plan,
                        encoder,
                        video_kbps,
                        pass: 1,
                        passlog: &passlog,
                    });
                    run_ffmpeg_with_progress(&FfmpegRunParams {
                        app,
                        ffmpeg: &ff_paths.ffmpeg,
                        args: &p1_args,
                        manager,
                        input_label: &input_label,
                        duration_sec: plan.effective_duration_sec,
                        pct_start: 0.0,
                        pct_end: 45.0,
                    })?;
                    let p2_args = build_2pass_args(&TwoPassArgsParams {
                        input,
                        output: &partial,
                        req,
                        plan: &plan,
                        encoder,
                        video_kbps,
                        pass: 2,
                        passlog: &passlog,
                    });
                    run_ffmpeg_with_progress(&FfmpegRunParams {
                        app,
                        ffmpeg: &ff_paths.ffmpeg,
                        args: &p2_args,
                        manager,
                        input_label: &input_label,
                        duration_sec: plan.effective_duration_sec,
                        pct_start: 45.0,
                        pct_end: 100.0,
                    })?;
                }
            },
        }

        let actual_bytes = std::fs::metadata(&partial)
            .map_err(|e| format!("Failed to stat compressed output: {e}"))?
            .len();

        if actual_bytes <= target_bytes
            || attempt >= max_retries
            || req.format == CompressFormat::Gif
        {
            break;
        }
        let next_kbps = calculate_retry_bitrate(video_kbps, target_bytes, actual_bytes);
        if next_kbps == video_kbps && video_kbps == 100 {
            break;
        }
        video_kbps = next_kbps;
    }

    finalize_partial_file(&partial, &output)?;

    if req.copy_to_clipboard {
        if let Err(err) = copy_file_to_clipboard(&output) {
            eprintln!(
                "[x1t-hub][compress] warning: failed to copy '{}' to clipboard: {err}",
                output.display()
            );
        }
    }

    Ok(Some(output.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_video_info(duration_s: f64, width: u32, height: u32, fps: f64) -> VideoInfo {
        VideoInfo {
            path: PathBuf::from("sample.mp4"),
            codec: "h264".into(),
            width,
            height,
            avg_fps: fps,
            r_fps: fps,
            duration_s,
            timescale: 30000,
            nb_frames: None,
            has_audio: true,
            stream_count: 2,
            audio_codec: Some("aac".into()),
            bit_rate: None,
            audio_sample_rate: Some(48000),
            audio_channels: Some(2),
            format_name: Some("mp4".into()),
            color_primaries: None,
            color_transfer: None,
            color_space: None,
            color_range: None,
            pix_fmt: Some("yuv420p".into()),
            file_size_bytes: Some(50_000_000),
        }
    }

    fn base_req(target_size_mb: f64) -> TargetCompressRequest {
        TargetCompressRequest {
            input_path: "sample.mp4".into(),
            output_path: None,
            target_size_mb,
            format: CompressFormat::Mp4H264,
            quality_mode: QualityMode::FastGpu,
            priority: CompressPriority::Auto,
            mute_audio: false,
            skip_start_sec: None,
            skip_end_sec: None,
            auto_downscale: true,
            copy_to_clipboard: false,
            max_retries: Some(2),
        }
    }

    #[test]
    fn test_bitrate_calc_with_mute_and_skip() {
        let info = sample_video_info(60.0, 1920, 1080, 60.0);
        let mut req_audio = base_req(10.0);
        req_audio.skip_start_sec = Some(5.0);
        req_audio.skip_end_sec = Some(15.0);
        // effective duration = 40s, total = (10 * 8192 * 0.94) / 40 = 1925.12 kbps
        let plan_audio = calculate_compress_plan(&info, &req_audio).expect("plan with audio");
        assert!((plan_audio.effective_duration_sec - 40.0).abs() < 0.001);
        assert_eq!(plan_audio.audio_bitrate_kbps, 128);
        assert_eq!(plan_audio.video_bitrate_kbps, (1925.12_f64 - 128.0) as u32);

        let mut req_muted = req_audio.clone();
        req_muted.mute_audio = true;
        let plan_muted = calculate_compress_plan(&info, &req_muted).expect("plan muted");
        assert_eq!(plan_muted.audio_bitrate_kbps, 0);
        assert_eq!(plan_muted.video_bitrate_kbps, 1925);
        assert!(plan_muted.video_bitrate_kbps > plan_audio.video_bitrate_kbps);
    }

    #[test]
    fn test_auto_downscale_thresholds() {
        let info = sample_video_info(10.0, 1920, 1080, 60.0);

        // ~1540 kbps total -> 1412 kbps video (in 900..1799 for H.264)
        let mut req_h264_sharp = base_req(2.0);
        req_h264_sharp.priority = CompressPriority::SharpPicture;
        let p_sharp = calculate_compress_plan(&info, &req_h264_sharp).unwrap();
        assert_eq!(p_sharp.target_height, Some(720));
        assert_eq!(p_sharp.target_fps, Some(30));

        // SmoothMotion keeps source FPS (60) at 720p
        let mut req_h264_smooth = req_h264_sharp.clone();
        req_h264_smooth.priority = CompressPriority::SmoothMotion;
        let p_smooth = calculate_compress_plan(&info, &req_h264_smooth).unwrap();
        assert_eq!(p_smooth.target_height, Some(720));
        assert_eq!(p_smooth.target_fps, Some(60));

        // AV1 lowers thresholds by 25%: high_thresh = 1350 kbps -> 1412 kbps keeps 1080p!
        let mut req_av1 = req_h264_sharp.clone();
        req_av1.format = CompressFormat::Mp4Av1;
        let p_av1 = calculate_compress_plan(&info, &req_av1).unwrap();
        assert_eq!(p_av1.target_height, Some(1080));
        assert_eq!(p_av1.target_fps, Some(60));
    }

    #[test]
    fn test_retry_bitrate_reduction() {
        let target = 10 * 1_048_576_u64;
        let actual = 12 * 1_048_576_u64;
        let next = calculate_retry_bitrate(1800, target, actual);
        // 1800 * (10/12) * 0.94 = 1410
        assert_eq!(next, 1410);
        assert!(next < 1800);

        // Floor clamp at 100 kbps even on extreme overshoot
        let clamped = calculate_retry_bitrate(200, 1_000_000, 100_000_000);
        assert_eq!(clamped, 100);
    }

    #[test]
    fn test_invalid_skip_window_returns_error() {
        let info = sample_video_info(10.0, 1920, 1080, 30.0);

        let mut req_equal = base_req(10.0);
        req_equal.skip_start_sec = Some(5.0);
        req_equal.skip_end_sec = Some(5.0);
        assert!(calculate_compress_plan(&info, &req_equal).is_err());

        let mut req_too_short = base_req(10.0);
        req_too_short.skip_start_sec = Some(9.6);
        req_too_short.skip_end_sec = Some(0.0);
        assert!(calculate_compress_plan(&info, &req_too_short).is_err());

        let req_bad_size = base_req(0.05);
        assert!(calculate_compress_plan(&info, &req_bad_size).is_err());
    }

    #[test]
    fn test_2pass_arg_builders_and_clipboard_flags() {
        let info = sample_video_info(10.0, 1280, 720, 30.0);
        let req_h264 = base_req(10.0);
        let plan_h264 = calculate_compress_plan(&info, &req_h264).unwrap();
        let passlog = Path::new("passlog_test");

        let p1 = build_2pass_args(&TwoPassArgsParams {
            input: Path::new("in.mp4"),
            output: Path::new("out.mp4"),
            req: &req_h264,
            plan: &plan_h264,
            encoder: "libx264",
            video_kbps: 1500,
            pass: 1,
            passlog,
        });
        assert!(p1.windows(2).any(|w| w == ["-preset", "medium"]));
        assert!(p1.windows(2).any(|w| w == ["-pass", "1"]));
        assert!(p1.windows(2).any(|w| w == ["-passlogfile", "passlog_test"]));
        assert!(p1.contains(&"-an".to_string()));

        let mut req_av1 = base_req(10.0);
        req_av1.format = CompressFormat::WebmAv1;
        req_av1.quality_mode = QualityMode::ExtraQuality2Pass;
        let plan_av1 = calculate_compress_plan(&info, &req_av1).unwrap();

        let p2_svt = build_2pass_args(&TwoPassArgsParams {
            input: Path::new("in.mp4"),
            output: Path::new("out.webm"),
            req: &req_av1,
            plan: &plan_av1,
            encoder: "libsvtav1",
            video_kbps: 1200,
            pass: 2,
            passlog,
        });
        assert!(p2_svt.windows(2).any(|w| w == ["-preset", "6"]));
        assert!(p2_svt.windows(2).any(|w| w == ["-c:a", "libopus"]));

        let p2_aom = build_2pass_args(&TwoPassArgsParams {
            input: Path::new("in.mp4"),
            output: Path::new("out.webm"),
            req: &req_av1,
            plan: &plan_av1,
            encoder: "libaom-av1",
            video_kbps: 1200,
            pass: 2,
            passlog,
        });
        assert!(p2_aom.windows(2).any(|w| w == ["-cpu-used", "6"]));
        assert!(p2_aom.windows(2).any(|w| w == ["-pass", "2"]));
        assert!(p2_aom.windows(2).any(|w| w == ["-c:a", "libopus"]));

        let clip_args = windows_clipboard_args();
        assert!(clip_args.contains(&"-NoProfile"));
        assert!(clip_args.contains(&"-NonInteractive"));
        assert!(clip_args.contains(&"Set-Clipboard -LiteralPath $env:X1T_CLIP_PATH"));
    }
}
