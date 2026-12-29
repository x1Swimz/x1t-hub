use crate::batch_queue::BatchQueueManager;
use crate::blur_tools::BlurJobManager;
use crate::compress_tools::copy_file_to_clipboard;
use crate::fps_tools::{self, shell_path};
use crate::ud::CREATE_NO_WINDOW;
use crate::video_tools::read_tail_bytes;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use x1t_core::win_job::ChildJob;
use x1t_hw::{FfmpegCapabilities, GpuVendor, HardwareProfile};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const CLIP_FIX_PROGRESS_EVENT: &str = "x1t:clip-fix-progress";
const PROGRESS_THROTTLE: Duration = Duration::from_millis(150);
const FFPROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipFixSettings {
    #[serde(default)]
    pub custom_gifski_path: Option<String>,
}

fn clip_fix_settings_path() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".x1t-hub").join("clip_fix_settings.json")
}

pub fn load_clip_fix_settings(path: Option<&Path>) -> ClipFixSettings {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(clip_fix_settings_path);
    std::fs::read_to_string(&target)
        .ok()
        .and_then(|raw| serde_json::from_str::<ClipFixSettings>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_clip_fix_settings(
    settings: &ClipFixSettings,
    path: Option<&Path>,
) -> Result<ClipFixSettings, String> {
    let cleaned = ClipFixSettings {
        custom_gifski_path: settings
            .custom_gifski_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    };
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(clip_fix_settings_path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create settings directory: {e}"))?;
    }
    let body = serde_json::to_string_pretty(&cleaned)
        .map_err(|e| format!("Failed to serialize Clip Fix settings: {e}"))?;
    std::fs::write(&target, body).map_err(|e| format!("Failed to save Clip Fix settings: {e}"))?;
    Ok(cleaned)
}

pub fn resolve_ffmpeg_exe(app: Option<&AppHandle>) -> Option<PathBuf> {
    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(app, &fps_settings);
    x1t_fps::locate_ffmpeg(ff_dir.as_deref())
        .ok()
        .map(|p| p.ffmpeg)
}

pub fn probe_hw_for_app(app: Option<&AppHandle>, force_refresh: bool) -> HardwareProfile {
    let ff = resolve_ffmpeg_exe(app);
    let prefs = load_clip_fix_settings(None);
    x1t_hw::probe_hardware(
        ff.as_deref(),
        prefs.custom_gifski_path.as_deref(),
        force_refresh,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VideoColorInfo {
    pub width: u32,
    pub height: u32,
    pub pix_fmt: Option<String>,
    pub color_space: Option<String>,
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    pub fps: f64,
    pub duration_s: f64,
    pub has_audio: bool,
    pub is_hdr: bool,
    pub hdr_label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HdrMode {
    Auto,
    ForcePq,
    ForceHlg,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToneMapAlgo {
    Bt2446a,
    Spline,
    Reinhard,
    Mobius,
}

impl ToneMapAlgo {
    pub fn as_placebo_arg(self) -> &'static str {
        match self {
            Self::Bt2446a => "bt.2446a",
            Self::Spline => "spline",
            Self::Reinhard => "reinhard",
            Self::Mobius => "mobius",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerticalMode {
    SplitFacecam,
    FullscreenCrop,
    BlurredFill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerticalResolution {
    R1080x1920,
    R720x1280,
}

impl VerticalResolution {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::R1080x1920 => (1080, 1920),
            Self::R720x1280 => (720, 1280),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoEncoderChoice {
    Auto,
    Nvenc,
    Qsv,
    Amf,
    Libx264,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LoopFormat {
    GifPalette,
    Gifski,
    Webp,
    Avif,
}

impl LoopFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::GifPalette | Self::Gifski => "gif",
            Self::Webp => "webp",
            Self::Avif => "avif",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HdrToSdrRequest {
    pub input_path: String,
    pub output_path: Option<String>,
    pub hdr_mode: HdrMode,
    pub tonemap_algo: ToneMapAlgo,
    pub prefer_cpu_fallback: bool,
    pub encoder: VideoEncoderChoice,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerticalLayoutRequest {
    pub input_path: String,
    pub output_path: Option<String>,
    pub mode: VerticalMode,
    pub resolution: VerticalResolution,
    pub top_ratio: f64,
    pub divider_px: u32,
    pub divider_color: String,
    pub facecam_rect: NormalizedRect,
    pub gameplay_rect: NormalizedRect,
    pub encoder: VideoEncoderChoice,
    pub apply_hdr_to_sdr: bool,
    pub hdr_mode: HdrMode,
    pub tonemap_algo: ToneMapAlgo,
    pub prefer_cpu_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopExportRequest {
    pub input_path: String,
    pub output_path: Option<String>,
    pub format: LoopFormat,
    pub start_sec: Option<f64>,
    pub end_sec: Option<f64>,
    pub fps: u32,
    pub max_width: Option<u32>,
    pub square_size: Option<u32>,
    pub quality: u32,
    pub loop_count: u32,
    pub apply_hdr_to_sdr: bool,
    pub hdr_mode: HdrMode,
    pub tonemap_algo: ToneMapAlgo,
    pub prefer_cpu_fallback: bool,
    pub copy_to_clipboard: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeClipFixRequest {
    pub path: String,
    pub timestamp_sec: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipFixMediaProbe {
    pub info: VideoColorInfo,
    pub preview_data_url: String,
    pub timestamp_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HdrPreviewRequest {
    pub path: String,
    pub timestamp_sec: f64,
    pub hdr_mode: HdrMode,
    pub tonemap_algo: ToneMapAlgo,
    pub prefer_cpu_fallback: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HdrPreviewPair {
    pub before_data_url: String,
    pub after_data_url: String,
    pub timestamp_sec: f64,
    pub used_filter: String,
    pub fallback_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutPreviewRequest {
    pub path: String,
    pub timestamp_sec: f64,
}

#[derive(Debug, Clone, Serialize)]
struct ProgressPayload {
    input: String,
    percent: f64,
    stage: String,
}

pub fn even_dim(v: u32) -> u32 {
    ((v / 2) * 2).max(2)
}

pub fn normalize_even_crop_rect(
    rect: NormalizedRect,
    src_w: u32,
    src_h: u32,
) -> Result<PixelRect, String> {
    if src_w < 2 || src_h < 2 {
        return Err(format!(
            "Source dimensions must be at least 2x2 (got {src_w}x{src_h})"
        ));
    }
    if !rect.x.is_finite() || !rect.y.is_finite() || !rect.w.is_finite() || !rect.h.is_finite() {
        return Err("Crop coordinates must be finite numbers".to_string());
    }

    let max_even_w = (src_w / 2) * 2;
    let max_even_h = (src_h / 2) * 2;

    let nx = rect.x.clamp(0.0, 1.0);
    let ny = rect.y.clamp(0.0, 1.0);
    let nw = rect.w.clamp(0.0, 1.0);
    let nh = rect.h.clamp(0.0, 1.0);

    let mut x = ((nx * f64::from(src_w)).round().max(0.0) as u32 / 2) * 2;
    let mut y = ((ny * f64::from(src_h)).round().max(0.0) as u32 / 2) * 2;
    if x + 2 > max_even_w {
        x = max_even_w.saturating_sub(2);
    }
    if y + 2 > max_even_h {
        y = max_even_h.saturating_sub(2);
    }

    let raw_w = (nw * f64::from(src_w)).round().max(2.0) as u32;
    let raw_h = (nh * f64::from(src_h)).round().max(2.0) as u32;
    let avail_w = max_even_w.saturating_sub(x).max(2);
    let avail_h = max_even_h.saturating_sub(y).max(2);

    let w = even_dim(raw_w).min(avail_w);
    let h = even_dim(raw_h).min(avail_h);

    Ok(PixelRect { x, y, w, h })
}

fn parse_ratio(raw: Option<&str>) -> f64 {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0.0;
    };
    if let Some((num_s, den_s)) = s.split_once('/') {
        let Ok(num) = num_s.parse::<f64>() else {
            return 0.0;
        };
        let Ok(den) = den_s.parse::<f64>() else {
            return 0.0;
        };
        if num.is_finite() && den.is_finite() && den > 0.0 {
            return num / den;
        }
        return 0.0;
    }
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

pub fn parse_ffprobe_color_info(raw_json: &str) -> Result<VideoColorInfo, String> {
    let root: serde_json::Value =
        serde_json::from_str(raw_json).map_err(|e| format!("Invalid ffprobe JSON output: {e}"))?;
    let streams = root
        .get("streams")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "ffprobe output is missing streams array".to_string())?;

    let video = streams
        .iter()
        .find(|s| match s.get("codec_type").and_then(|v| v.as_str()) {
            Some("video") | None => true,
            Some(_) => false,
        })
        .ok_or_else(|| "No video stream found in media file".to_string())?;

    let has_audio = streams
        .iter()
        .any(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio"));

    let width = video
        .get("width")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| "Video stream is missing valid width".to_string())?;
    let height = video
        .get("height")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| "Video stream is missing valid height".to_string())?;
    if width == 0 || height == 0 {
        return Err("Video stream has zero dimensions".to_string());
    }

    let opt_str = |key: &str| {
        video
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty() && s != "unknown")
    };

    let pix_fmt = opt_str("pix_fmt");
    let color_space = opt_str("color_space");
    let color_primaries = opt_str("color_primaries");
    let color_transfer = opt_str("color_transfer");

    let avg_fps = parse_ratio(video.get("avg_frame_rate").and_then(|v| v.as_str()));
    let r_fps = parse_ratio(video.get("r_frame_rate").and_then(|v| v.as_str()));
    let fps = if avg_fps > 0.0 { avg_fps } else { r_fps };

    let parse_dur = |v: Option<&serde_json::Value>| -> Option<f64> {
        let val = v?;
        if let Some(n) = val.as_f64() {
            return (n.is_finite() && n > 0.0).then_some(n);
        }
        val.as_str()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|&n| n.is_finite() && n > 0.0)
    };
    let duration_s = parse_dur(video.get("duration"))
        .or_else(|| parse_dur(root.get("format").and_then(|f| f.get("duration"))))
        .unwrap_or(0.0);

    let is_pq = color_transfer.as_deref() == Some("smpte2084");
    let is_hlg = color_transfer.as_deref() == Some("arib-std-b67");
    let is_bt2020 = color_primaries.as_deref() == Some("bt2020");
    let is_hdr = is_pq || is_hlg || is_bt2020;

    let hdr_label = if is_pq {
        Some("HDR10 (PQ)".to_string())
    } else if is_hlg {
        Some("HLG".to_string())
    } else if is_bt2020 {
        Some("BT.2020".to_string())
    } else {
        None
    };

    Ok(VideoColorInfo {
        width,
        height,
        pix_fmt,
        color_space,
        color_primaries,
        color_transfer,
        fps,
        duration_s,
        has_audio,
        is_hdr,
        hdr_label,
    })
}

pub fn probe_video_color_info(ffprobe: &Path, input: &Path) -> Result<VideoColorInfo, String> {
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", input.display()));
    }
    let input_str = input.to_string_lossy().into_owned();
    let args = [
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,width,height,pix_fmt,color_space,color_primaries,color_transfer,avg_frame_rate,r_frame_rate,duration",
        "-show_entries",
        "format=duration",
        "-of",
        "json",
        input_str.as_str(),
    ];
    let stdout = x1t_hw::run_command_with_timeout(&shell_path(ffprobe), &args, FFPROBE_TIMEOUT)
        .ok_or_else(|| format!("ffprobe failed or timed out for {}", input.display()))?;
    parse_ffprobe_color_info(&stdout)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HdrFilterPlan {
    pub filter: String,
    pub used_libplacebo: bool,
}

pub fn should_apply_hdr(mode: HdrMode, info: &VideoColorInfo) -> bool {
    match mode {
        HdrMode::Auto => info.is_hdr,
        HdrMode::ForcePq | HdrMode::ForceHlg => true,
        HdrMode::Off => false,
    }
}

pub fn build_hdr_to_sdr_filter(
    mode: HdrMode,
    algo: ToneMapAlgo,
    prefer_cpu_fallback: bool,
    caps: &FfmpegCapabilities,
) -> HdrFilterPlan {
    let force_prefix = match mode {
        HdrMode::ForcePq => {
            "setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc,"
        }
        HdrMode::ForceHlg => {
            "setparams=color_trc=arib-std-b67:color_primaries=bt2020:colorspace=bt2020nc,"
        }
        HdrMode::Auto | HdrMode::Off => "",
    };

    if caps.filters.libplacebo && !prefer_cpu_fallback {
        HdrFilterPlan {
            filter: format!(
                "{force_prefix}libplacebo=tonemapping={}:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv",
                algo.as_placebo_arg()
            ),
            used_libplacebo: true,
        }
    } else {
        HdrFilterPlan {
            filter: format!(
                "{force_prefix}zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p"
            ),
            used_libplacebo: false,
        }
    }
}

fn sdr_color_tags() -> [&'static str; 10] {
    [
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
        "-pix_fmt",
        "yuv420p",
    ]
}

fn sanitize_hex_color(raw: &str) -> &'static str {
    let s = raw.trim().trim_start_matches('#');
    if s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        // Callers interpolate validated hex into drawbox; return via helper below.
        return "VALID";
    }
    "0b0b0d"
}

fn ffmpeg_divider_color(raw: &str) -> String {
    if sanitize_hex_color(raw) == "VALID" {
        format!(
            "0x{}",
            raw.trim().trim_start_matches('#').to_ascii_lowercase()
        )
    } else {
        "0x0b0b0d".to_string()
    }
}

pub fn pick_h264_encoder(choice: VideoEncoderChoice, hw: &HardwareProfile) -> &'static str {
    let enc = &hw.ffmpeg.encoders;
    let has_nvidia = hw.gpus.iter().any(|g| g.vendor == GpuVendor::Nvidia);
    let has_intel = hw.gpus.iter().any(|g| g.vendor == GpuVendor::Intel);
    let has_amd = hw.gpus.iter().any(|g| g.vendor == GpuVendor::Amd);

    match choice {
        VideoEncoderChoice::Nvenc if enc.h264_nvenc => "h264_nvenc",
        VideoEncoderChoice::Qsv if enc.h264_qsv => "h264_qsv",
        VideoEncoderChoice::Amf if enc.h264_amf => "h264_amf",
        VideoEncoderChoice::Libx264 => "libx264",
        VideoEncoderChoice::Auto => {
            if has_nvidia && enc.h264_nvenc {
                "h264_nvenc"
            } else if has_intel && enc.h264_qsv {
                "h264_qsv"
            } else if has_amd && enc.h264_amf {
                "h264_amf"
            } else {
                "libx264"
            }
        }
        _ => "libx264",
    }
}

fn push_h264_encoder_args(args: &mut Vec<String>, encoder: &str) {
    args.extend(["-c:v".into(), encoder.into()]);
    match encoder {
        "h264_nvenc" => args.extend(["-preset".into(), "p4".into(), "-cq".into(), "20".into()]),
        "h264_qsv" => args.extend([
            "-preset".into(),
            "faster".into(),
            "-global_quality".into(),
            "20".into(),
        ]),
        "h264_amf" => args.extend([
            "-quality".into(),
            "balanced".into(),
            "-rc".into(),
            "cqp".into(),
            "-qp_i".into(),
            "20".into(),
            "-qp_p".into(),
            "20".into(),
        ]),
        _ => args.extend([
            "-preset".into(),
            "veryfast".into(),
            "-crf".into(),
            "19".into(),
        ]),
    }
}

pub fn build_vertical_layout_filter_complex(
    req: &VerticalLayoutRequest,
    src_w: u32,
    src_h: u32,
    hdr_filter: Option<&str>,
) -> Result<String, String> {
    let (raw_out_w, raw_out_h) = req.resolution.dimensions();
    let out_w = even_dim(raw_out_w);
    let out_h = even_dim(raw_out_h);

    let (src_label, prefix, tail_tags) = match hdr_filter.map(str::trim).filter(|s| !s.is_empty()) {
        Some(hf) => (
            "sdr",
            format!("[0:v]{hf}[sdr];"),
            ",setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv",
        ),
        None => ("0:v", String::new(), ""),
    };

    let game_crop = normalize_even_crop_rect(req.gameplay_rect, src_w, src_h)?;

    let body = match req.mode {
        VerticalMode::SplitFacecam => {
            let cam_crop = normalize_even_crop_rect(req.facecam_rect, src_w, src_h)?;
            let ratio = if req.top_ratio.is_finite() {
                req.top_ratio.clamp(0.20, 0.50)
            } else {
                0.32
            };
            let top_h =
                even_dim((f64::from(out_h) * ratio).round() as u32).min(out_h.saturating_sub(2));
            let bot_h = even_dim(out_h.saturating_sub(top_h));
            let divider_h = if req.divider_px > 0 { 2 } else { 0 };
            let divider_stage = if divider_h > 0 {
                let y = top_h.saturating_sub(divider_h / 2);
                let color = ffmpeg_divider_color(&req.divider_color);
                format!(
                    "[cam][game]vstack=inputs=2,drawbox=x=0:y={y}:w=iw:h={divider_h}:color={color}@1:t=fill{tail_tags}[outv]"
                )
            } else {
                format!("[cam][game]vstack=inputs=2{tail_tags}[outv]")
            };
            format!(
                "[{src_label}]split=2[s_cam][s_game];\
                 [s_cam]crop={}:{}:{}:{},scale={out_w}:{top_h}:force_original_aspect_ratio=increase:flags=lanczos,crop={out_w}:{top_h}[cam];\
                 [s_game]crop={}:{}:{}:{},scale={out_w}:{bot_h}:force_original_aspect_ratio=increase:flags=lanczos,crop={out_w}:{bot_h}[game];\
                 {divider_stage}",
                cam_crop.w,
                cam_crop.h,
                cam_crop.x,
                cam_crop.y,
                game_crop.w,
                game_crop.h,
                game_crop.x,
                game_crop.y,
            )
        }
        VerticalMode::FullscreenCrop => {
            format!(
                "[{src_label}]crop={}:{}:{}:{},scale={out_w}:{out_h}:force_original_aspect_ratio=increase:flags=lanczos,crop={out_w}:{out_h}{tail_tags}[outv]",
                game_crop.w, game_crop.h, game_crop.x, game_crop.y
            )
        }
        VerticalMode::BlurredFill => {
            format!(
                "[{src_label}]split=2[s_bg][s_fg];\
                 [s_bg]scale={out_w}:{out_h}:force_original_aspect_ratio=increase:flags=lanczos,crop={out_w}:{out_h},boxblur=20:5[bg];\
                 [s_fg]crop={}:{}:{}:{},scale={out_w}:{out_h}:force_original_aspect_ratio=decrease:flags=lanczos,scale=trunc(iw/2)*2:trunc(ih/2)*2[fg];\
                 [bg][fg]overlay=(W-w)/2:(H-h)/2{tail_tags}[outv]",
                game_crop.w, game_crop.h, game_crop.x, game_crop.y
            )
        }
    };

    Ok(format!("{prefix}{body}"))
}

pub fn validate_hdr_request(req: &HdrToSdrRequest) -> Result<(), String> {
    if req.input_path.trim().is_empty() {
        return Err("Input path is empty".to_string());
    }
    Ok(())
}

pub fn validate_vertical_request(req: &VerticalLayoutRequest) -> Result<(), String> {
    if req.input_path.trim().is_empty() {
        return Err("Input path is empty".to_string());
    }
    if !req.top_ratio.is_finite() || !(0.20..=0.50).contains(&req.top_ratio) {
        return Err("Facecam top ratio must be between 0.20 and 0.50".to_string());
    }
    let _ = normalize_even_crop_rect(req.gameplay_rect, 1920, 1080)?;
    if req.mode == VerticalMode::SplitFacecam {
        let _ = normalize_even_crop_rect(req.facecam_rect, 1920, 1080)?;
    }
    Ok(())
}

pub fn validate_loop_request(
    req: &LoopExportRequest,
    hw: Option<&HardwareProfile>,
) -> Result<(), String> {
    if req.input_path.trim().is_empty() {
        return Err("Input path is empty".to_string());
    }
    let max_fps = match req.format {
        LoopFormat::GifPalette | LoopFormat::Gifski => 30,
        LoopFormat::Webp | LoopFormat::Avif => 50,
    };
    if !(10..=max_fps).contains(&req.fps) {
        return Err(format!(
            "FPS must be between 10 and {max_fps} for this format"
        ));
    }
    if !(1..=100).contains(&req.quality) {
        return Err("Quality must be between 1 and 100".to_string());
    }
    if let Some(s) = req.start_sec {
        if !s.is_finite() || s < 0.0 {
            return Err("Start time must be >= 0".to_string());
        }
    }
    if let Some(e) = req.end_sec {
        if !e.is_finite() || e <= 0.0 {
            return Err("End time must be > 0".to_string());
        }
        if let Some(s) = req.start_sec {
            if e <= s {
                return Err("End time must be greater than start time".to_string());
            }
        }
    }
    if let Some(w) = req.max_width {
        if !(240..=1080).contains(&w) {
            return Err("Max width must be between 240 and 1080".to_string());
        }
    }
    if let Some(sz) = req.square_size {
        if !(64..=1080).contains(&sz) {
            return Err("Square size must be between 64 and 1080".to_string());
        }
    }
    if let Some(profile) = hw {
        match req.format {
            LoopFormat::Gifski if profile.gifski_path.is_none() => {
                return Err(
                    "gifski.exe not found. Set a custom path in Settings > Diagnostics or add it to PATH."
                        .to_string(),
                );
            }
            LoopFormat::Avif
                if !(profile.ffmpeg.muxers.avif
                    && (profile.ffmpeg.encoders.libsvtav1
                        || profile.ffmpeg.encoders.libaom_av1)) =>
            {
                return Err(
                    "Current FFmpeg build lacks AVIF muxer or AV1 encoder (libsvtav1 / libaom-av1)."
                        .to_string(),
                );
            }
            LoopFormat::Webp if !profile.ffmpeg.encoders.libwebp => {
                return Err("Current FFmpeg build lacks libwebp encoder.".to_string());
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn build_loop_scale_chain(
    req: &LoopExportRequest,
    src_w: u32,
    src_h: u32,
    hdr_filter: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(hf) = hdr_filter.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(hf.to_string());
    }
    parts.push(format!("fps={}", req.fps));
    if let Some(sz) = req.square_size {
        let s = even_dim(sz);
        parts.push(format!(
            "scale={s}:{s}:force_original_aspect_ratio=increase:flags=lanczos,crop={s}:{s}"
        ));
    } else if let Some(max_w) = req.max_width {
        let w = even_dim(max_w.min(src_w.max(2)));
        parts.push(format!("scale={w}:-2:flags=lanczos"));
    } else {
        let w = even_dim(src_w.max(2));
        let h = even_dim(src_h.max(2));
        if w != src_w || h != src_h {
            parts.push(format!("scale={w}:{h}:flags=lanczos"));
        }
    }
    parts.join(",")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopCommandPlan {
    GifPalette {
        pass1_args: Vec<String>,
        pass2_args: Vec<String>,
        palette_path: PathBuf,
    },
    Gifski {
        extract_args: Vec<String>,
        gifski_args: Vec<String>,
        frames_dir: PathBuf,
    },
    Webp {
        args: Vec<String>,
    },
    Avif {
        args: Vec<String>,
        encoder: String,
    },
}

fn push_loop_trim(args: &mut Vec<String>, req: &LoopExportRequest) {
    if let Some(s) = req.start_sec.filter(|&v| v > 0.0) {
        args.extend(["-ss".into(), format!("{s:.3}")]);
    }
    if let Some(e) = req.end_sec.filter(|&v| v > 0.0) {
        let dur = e - req.start_sec.unwrap_or(0.0).max(0.0);
        if dur > 0.0 {
            args.extend(["-t".into(), format!("{dur:.3}")]);
        }
    }
}

pub struct LoopBuildParams<'a> {
    pub req: &'a LoopExportRequest,
    pub input: &'a Path,
    pub output: &'a Path,
    pub temp_path: &'a Path,
    pub src_w: u32,
    pub src_h: u32,
    pub hdr_filter: Option<&'a str>,
    pub hw: &'a HardwareProfile,
}

pub fn build_loop_export_args(p: &LoopBuildParams<'_>) -> Result<LoopCommandPlan, String> {
    let req = p.req;
    let src_w = p.src_w;
    let src_h = p.src_h;
    validate_loop_request(req, Some(p.hw))?;
    let chain = build_loop_scale_chain(req, src_w, src_h, p.hdr_filter);
    let inp = p.input.to_string_lossy().into_owned();
    let out = p.output.to_string_lossy().into_owned();

    match req.format {
        LoopFormat::GifPalette => {
            let pal = p.temp_path.to_string_lossy().into_owned();
            let mut p1 = vec![
                "-y".into(),
                "-progress".into(),
                "pipe:1".into(),
                "-nostats".into(),
            ];
            push_loop_trim(&mut p1, req);
            p1.extend([
                "-i".into(),
                inp.clone(),
                "-vf".into(),
                format!("{chain},palettegen=stats_mode=diff"),
                "-f".into(),
                "image2".into(),
                "-update".into(),
                "1".into(),
                pal.clone(),
            ]);

            let mut p2 = vec![
                "-y".into(),
                "-progress".into(),
                "pipe:1".into(),
                "-nostats".into(),
            ];
            push_loop_trim(&mut p2, req);
            p2.extend([
                "-i".into(),
                inp,
                "-i".into(),
                pal,
                "-lavfi".into(),
                format!("{chain} [x]; [x][1:v] paletteuse=dither=sierra2_4a"),
                "-loop".into(),
                req.loop_count.to_string(),
                "-f".into(),
                "gif".into(),
                out,
            ]);

            Ok(LoopCommandPlan::GifPalette {
                pass1_args: p1,
                pass2_args: p2,
                palette_path: p.temp_path.to_path_buf(),
            })
        }
        LoopFormat::Gifski => {
            let pattern = p.temp_path.join("f%06d.png").to_string_lossy().into_owned();
            let mut extract = vec![
                "-y".into(),
                "-progress".into(),
                "pipe:1".into(),
                "-nostats".into(),
            ];
            push_loop_trim(&mut extract, req);
            extract.extend(["-i".into(), inp, "-vf".into(), chain, pattern]);

            let target_w = req
                .square_size
                .or(req.max_width)
                .map(|w| even_dim(w.min(src_w.max(2))))
                .unwrap_or_else(|| even_dim(src_w.max(2)));
            let gifski_args = vec![
                "--fps".into(),
                req.fps.to_string(),
                "--width".into(),
                target_w.to_string(),
                "--quality".into(),
                req.quality.to_string(),
                "--repeat".into(),
                req.loop_count.to_string(),
                "-o".into(),
                out,
            ];
            Ok(LoopCommandPlan::Gifski {
                extract_args: extract,
                gifski_args,
                frames_dir: p.temp_path.to_path_buf(),
            })
        }
        LoopFormat::Webp => {
            let mut args = vec![
                "-y".into(),
                "-progress".into(),
                "pipe:1".into(),
                "-nostats".into(),
            ];
            push_loop_trim(&mut args, req);
            args.extend([
                "-i".into(),
                inp,
                "-vf".into(),
                chain,
                "-c:v".into(),
                "libwebp".into(),
                "-lossless".into(),
                "0".into(),
                "-compression_level".into(),
                "4".into(),
                "-q:v".into(),
                req.quality.to_string(),
                "-loop".into(),
                req.loop_count.to_string(),
                "-an".into(),
                "-fps_mode".into(),
                "passthrough".into(),
                "-f".into(),
                "webp".into(),
                out,
            ]);
            Ok(LoopCommandPlan::Webp { args })
        }
        LoopFormat::Avif => {
            let encoder = if p.hw.ffmpeg.encoders.libsvtav1 {
                "libsvtav1"
            } else {
                "libaom-av1"
            };
            let crf = (((100u32.saturating_sub(req.quality)) as f64) * 0.50 + 12.0).round() as u32;
            let mut args = vec![
                "-y".into(),
                "-progress".into(),
                "pipe:1".into(),
                "-nostats".into(),
            ];
            push_loop_trim(&mut args, req);
            args.extend([
                "-i".into(),
                inp,
                "-vf".into(),
                chain,
                "-c:v".into(),
                encoder.into(),
                "-crf".into(),
                crf.to_string(),
            ]);
            if encoder == "libsvtav1" {
                args.extend(["-preset".into(), "6".into()]);
            } else {
                args.extend(["-cpu-used".into(), "6".into(), "-b:v".into(), "0".into()]);
            }
            args.extend([
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-loop".into(),
                req.loop_count.to_string(),
                "-an".into(),
                "-f".into(),
                "avif".into(),
                out,
            ]);
            Ok(LoopCommandPlan::Avif {
                args,
                encoder: encoder.to_string(),
            })
        }
    }
}

fn default_output_path(input: &Path, suffix: &str, ext: &str) -> PathBuf {
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("clip");
    parent.join(format!("{stem}_{suffix}.{ext}"))
}

fn resolve_output_path(input: &Path, custom: Option<&str>, suffix: &str, ext: &str) -> PathBuf {
    match custom.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => default_output_path(input, suffix, ext),
    }
}

fn partial_output_path(final_path: &Path, job_id: &str) -> PathBuf {
    let parent = final_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("out");
    let ext = final_path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("tmp");
    parent.join(format!(".{stem}.{job_id}.part.{ext}"))
}

fn effective_duration(start_sec: Option<f64>, end_sec: Option<f64>, total_s: f64) -> f64 {
    let s = start_sec.unwrap_or(0.0).max(0.0);
    let e = match end_sec {
        Some(end) if end > s => end.min(if total_s > 0.0 { total_s } else { end }),
        _ => total_s,
    };
    (e - s).max(0.0)
}

fn tail_error(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" | ")
}

struct FfmpegProgressRun<'a> {
    app: &'a AppHandle,
    ffmpeg: &'a Path,
    args: &'a [String],
    manager: &'a BlurJobManager,
    input_label: &'a str,
    stage: &'a str,
    duration_sec: f64,
    pct_start: f64,
    pct_end: f64,
}

fn run_ffmpeg_throttled(p: &FfmpegProgressRun<'_>) -> Result<(), String> {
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
    let job = ChildJob::new();
    if let Some(ref j) = job {
        let _ = j.assign_pid(pid);
    }
    p.manager.register_pid(pid);

    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let mut line = String::new();
            let mut reader = BufReader::new(err);
            while let Ok(n) = reader.read_line(&mut line) {
                if n == 0 {
                    break;
                }
                if buf.len() < 32 * 1024 {
                    buf.push_str(&line);
                }
                line.clear();
            }
            buf
        })
    });

    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut last_emit = Instant::now() - PROGRESS_THROTTLE;
        let mut last_pct = -1.0_f64;
        while let Ok(n) = reader.read_line(&mut line) {
            if n == 0 {
                break;
            }
            if p.manager.is_cancelled() {
                if let Some(ref j) = job {
                    j.terminate();
                }
                let _ = child.kill();
                break;
            }
            if let Some(val) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = val.trim().parse::<f64>() {
                    if p.duration_sec > 0.0 && us.is_finite() {
                        let frac = (us / 1_000_000.0 / p.duration_sec).clamp(0.0, 1.0);
                        let pct = p.pct_start + frac * (p.pct_end - p.pct_start);
                        let now = Instant::now();
                        if now.duration_since(last_emit) >= PROGRESS_THROTTLE
                            || pct >= p.pct_end
                            || (pct - last_pct).abs() >= 5.0
                        {
                            last_emit = now;
                            last_pct = pct;
                            let _ = p.app.emit(
                                CLIP_FIX_PROGRESS_EVENT,
                                ProgressPayload {
                                    input: p.input_label.to_string(),
                                    percent: pct,
                                    stage: p.stage.to_string(),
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
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    drop(job);

    if p.manager.is_cancelled() {
        return Err("Cancelled".to_string());
    }
    let status = status.map_err(|e| format!("FFmpeg wait error: {e}"))?;
    if !status.success() {
        return Err(format!("FFmpeg failed: {}", tail_error(&stderr)));
    }
    Ok(())
}

fn run_gifski_managed(
    gifski_bin: &Path,
    frames_dir: &Path,
    base_args: &[String],
    manager: &BlurJobManager,
) -> Result<(), String> {
    let mut frame_names: Vec<String> = std::fs::read_dir(frames_dir)
        .map_err(|e| format!("Failed to list extracted PNG frames: {e}"))?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.ends_with(".png").then_some(name)
        })
        .collect();
    frame_names.sort();
    if frame_names.is_empty() {
        return Err("No PNG frames extracted for gifski".to_string());
    }

    let mut cmd = Command::new(shell_path(gifski_bin));
    cmd.current_dir(frames_dir)
        .args(base_args)
        .args(&frame_names)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn gifski: {e}"))?;
    let pid = child.id();
    let job = ChildJob::new();
    if let Some(ref j) = job {
        let _ = j.assign_pid(pid);
    }
    manager.register_pid(pid);

    let stdout_handle = child.stdout.take().map(|mut s| {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut s, &mut std::io::sink());
        })
    });
    let stderr_handle = child.stderr.take().map(|s| {
        std::thread::spawn(move || {
            let bytes = read_tail_bytes(s, 32 * 1024);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    });

    let status = loop {
        if manager.is_cancelled() {
            if let Some(ref j) = job {
                j.terminate();
            }
            let _ = child.kill();
            break child.wait();
        }
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => break Err(e),
        }
    };

    manager.unregister_pid(pid);
    let _ = stdout_handle.and_then(|h| h.join().ok());
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    drop(job);

    if manager.is_cancelled() {
        return Err("Cancelled".to_string());
    }
    let status = status.map_err(|e| format!("gifski wait error: {e}"))?;
    if !status.success() {
        return Err(format!("gifski failed: {}", tail_error(&stderr)));
    }
    Ok(())
}

fn extract_png_via_temp(
    queue: &BatchQueueManager,
    ffmpeg: &Path,
    input: &Path,
    timestamp_sec: f64,
    vf: Option<&str>,
) -> Result<String, String> {
    let temp_key = format!("clipfix-preview-{}", uuid::Uuid::new_v4().simple());
    let png_path = std::env::temp_dir().join(format!("x1t_{temp_key}.png"));
    queue.register_temp_path(&temp_key, png_path.clone());

    let res = (|| -> Result<String, String> {
        let mut cmd = Command::new(shell_path(ffmpeg));
        cmd.arg("-y");
        if timestamp_sec > 0.0 && timestamp_sec.is_finite() {
            cmd.args(["-ss", &format!("{timestamp_sec:.3}")]);
        }
        cmd.args(["-i", &input.to_string_lossy()]);
        cmd.args(["-frames:v", "1"]);
        if let Some(filter) = vf.map(str::trim).filter(|s| !s.is_empty()) {
            cmd.args(["-vf", filter]);
        }
        cmd.args(["-f", "image2", "-update", "1", &png_path.to_string_lossy()]);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn ffmpeg preview extractor: {e}"))?;
        let job = ChildJob::new();
        if let Some(ref j) = job {
            let _ = j.assign_pid(child.id());
        }
        let stderr_handle = child.stderr.take().map(|s| {
            std::thread::spawn(move || {
                let bytes = read_tail_bytes(s, 32 * 1024);
                String::from_utf8_lossy(&bytes).into_owned()
            })
        });
        let status = child
            .wait()
            .map_err(|e| format!("Preview ffmpeg wait error: {e}"))?;
        let stderr = stderr_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        drop(job);

        if !status.success() || !png_path.is_file() {
            return Err(format!(
                "Preview extraction failed: {}",
                tail_error(&stderr)
            ));
        }
        let bytes = std::fs::read(&png_path)
            .map_err(|e| format!("Failed to read extracted preview PNG: {e}"))?;
        if bytes.is_empty() {
            return Err("Extracted preview PNG is empty".to_string());
        }
        Ok(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    })();

    queue.cleanup_temp_job(&temp_key);
    res
}

fn clamp_preview_time(req_sec: Option<f64>, duration_s: f64) -> f64 {
    let raw = req_sec.unwrap_or(if duration_s > 0.0 {
        duration_s * 0.25
    } else {
        0.0
    });
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    if duration_s > 0.0 {
        raw.clamp(0.0, (duration_s - 0.05).max(0.0))
    } else {
        raw
    }
}

pub fn probe_clip_fix_media(
    app: &AppHandle,
    queue: &BatchQueueManager,
    req: &ProbeClipFixRequest,
) -> Result<ClipFixMediaProbe, String> {
    let input = Path::new(req.path.trim());
    if !input.is_file() {
        return Err(format!("Input file not found: {}", input.display()));
    }
    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let info = probe_video_color_info(&ff_paths.ffprobe, input)?;
    let timestamp_sec = clamp_preview_time(req.timestamp_sec, info.duration_s);
    let preview_data_url = extract_png_via_temp(
        queue,
        &ff_paths.ffmpeg,
        input,
        timestamp_sec,
        Some("scale='min(1280,iw)':-2:flags=lanczos"),
    )?;
    Ok(ClipFixMediaProbe {
        info,
        preview_data_url,
        timestamp_sec,
    })
}

pub fn generate_layout_preview_frame(
    app: &AppHandle,
    queue: &BatchQueueManager,
    req: &LayoutPreviewRequest,
) -> Result<String, String> {
    let input = Path::new(req.path.trim());
    if !input.is_file() {
        return Err(format!("Input file not found: {}", input.display()));
    }
    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let info = probe_video_color_info(&ff_paths.ffprobe, input)?;
    let ts = clamp_preview_time(Some(req.timestamp_sec), info.duration_s);
    extract_png_via_temp(
        queue,
        &ff_paths.ffmpeg,
        input,
        ts,
        Some("scale='min(1280,iw)':-2:flags=lanczos"),
    )
}

pub fn generate_hdr_preview_pair(
    app: &AppHandle,
    queue: &BatchQueueManager,
    req: &HdrPreviewRequest,
) -> Result<HdrPreviewPair, String> {
    let input = Path::new(req.path.trim());
    if !input.is_file() {
        return Err(format!("Input file not found: {}", input.display()));
    }
    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let hw = probe_hw_for_app(Some(app), false);
    let info = probe_video_color_info(&ff_paths.ffprobe, input)?;
    let ts = clamp_preview_time(Some(req.timestamp_sec), info.duration_s);

    let before_data_url = extract_png_via_temp(
        queue,
        &ff_paths.ffmpeg,
        input,
        ts,
        Some("scale='min(1280,iw)':-2:flags=lanczos"),
    )?;

    if !should_apply_hdr(req.hdr_mode, &info) {
        return Ok(HdrPreviewPair {
            after_data_url: before_data_url.clone(),
            before_data_url,
            timestamp_sec: ts,
            used_filter: "none (SDR / Off)".to_string(),
            fallback_warning: None,
        });
    }

    let plan = build_hdr_to_sdr_filter(
        req.hdr_mode,
        req.tonemap_algo,
        req.prefer_cpu_fallback,
        &hw.ffmpeg,
    );
    let primary_vf = format!("{},scale='min(1280,iw)':-2:flags=lanczos", plan.filter);
    match extract_png_via_temp(queue, &ff_paths.ffmpeg, input, ts, Some(&primary_vf)) {
        Ok(after_data_url) => Ok(HdrPreviewPair {
            before_data_url,
            after_data_url,
            timestamp_sec: ts,
            used_filter: if plan.used_libplacebo {
                format!("libplacebo ({})", req.tonemap_algo.as_placebo_arg())
            } else {
                "zscale + tonemap (CPU)".to_string()
            },
            fallback_warning: None,
        }),
        Err(err) if plan.used_libplacebo => {
            let cpu_plan =
                build_hdr_to_sdr_filter(req.hdr_mode, req.tonemap_algo, true, &hw.ffmpeg);
            let cpu_vf = format!("{},scale='min(1280,iw)':-2:flags=lanczos", cpu_plan.filter);
            let after_data_url =
                extract_png_via_temp(queue, &ff_paths.ffmpeg, input, ts, Some(&cpu_vf))?;
            Ok(HdrPreviewPair {
                before_data_url,
                after_data_url,
                timestamp_sec: ts,
                used_filter: "zscale + tonemap (CPU fallback)".to_string(),
                fallback_warning: Some(format!(
                    "libplacebo preview failed ({err}); fell back to CPU zscale/tonemap."
                )),
            })
        }
        Err(err) => Err(err),
    }
}

fn emit_done(app: &AppHandle, input: &str, stage: &str) {
    let _ = app.emit(
        CLIP_FIX_PROGRESS_EVENT,
        ProgressPayload {
            input: input.to_string(),
            percent: 100.0,
            stage: stage.to_string(),
        },
    );
}

fn finalize_partial(partial: &Path, final_path: &Path) -> Result<(), String> {
    if final_path.exists() {
        let _ = std::fs::remove_file(final_path);
    }
    std::fs::rename(partial, final_path)
        .map_err(|e| format!("Failed to finalize output {}: {e}", final_path.display()))
}

fn build_hdr_encode_args(
    input: &Path,
    output: &Path,
    filter: &str,
    encoder: &str,
    audio_copy: bool,
) -> Vec<String> {
    let mut args = vec![
        "-y".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-vf".into(),
        filter.to_string(),
    ];
    push_h264_encoder_args(&mut args, encoder);
    args.extend(sdr_color_tags().into_iter().map(str::to_string));
    if audio_copy {
        args.extend(["-c:a".into(), "copy".into()]);
    } else {
        args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
    }
    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        output.to_string_lossy().into_owned(),
    ]);
    args
}

pub fn run_hdr_to_sdr_job(
    app: &AppHandle,
    queue: &BatchQueueManager,
    manager: &BlurJobManager,
    job_id: &str,
    req: &HdrToSdrRequest,
) -> Result<Option<String>, String> {
    validate_hdr_request(req)?;
    let input = Path::new(req.input_path.trim());
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", input.display()));
    }
    let _guard = manager.begin_render()?;
    manager.reset_cancel();

    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let hw = probe_hw_for_app(Some(app), false);
    let info = probe_video_color_info(&ff_paths.ffprobe, input)?;

    if !should_apply_hdr(req.hdr_mode, &info) {
        return Err(
            "Input video is already SDR (BT.709). Switch HDR Mode to Force HDR10 (PQ) or Force HLG to override."
                .to_string(),
        );
    }

    let final_out = resolve_output_path(input, req.output_path.as_deref(), "sdr", "mp4");
    let partial_out = partial_output_path(&final_out, job_id);
    queue.register_temp_path(job_id, partial_out.clone());

    let primary_plan = build_hdr_to_sdr_filter(
        req.hdr_mode,
        req.tonemap_algo,
        req.prefer_cpu_fallback,
        &hw.ffmpeg,
    );
    let primary_enc = pick_h264_encoder(req.encoder, &hw);

    let run_attempt = |filter: &str, enc: &str, audio_copy: bool, stage: &str| {
        let args = build_hdr_encode_args(input, &partial_out, filter, enc, audio_copy);
        run_ffmpeg_throttled(&FfmpegProgressRun {
            app,
            ffmpeg: &ff_paths.ffmpeg,
            args: &args,
            manager,
            input_label: &req.input_path,
            stage,
            duration_sec: info.duration_s,
            pct_start: 0.0,
            pct_end: 98.0,
        })
    };

    let mut active_filter = primary_plan.filter.clone();
    let mut active_enc = primary_enc;

    let mut res = run_attempt(&active_filter, active_enc, true, "hdr-to-sdr");
    if let Err(ref err) = res {
        if err != "Cancelled" && primary_plan.used_libplacebo {
            eprintln!("[x1t-hub][clip-fix] warning: libplacebo failed ({err}); retrying with CPU zscale/tonemap");
            let cpu_plan =
                build_hdr_to_sdr_filter(req.hdr_mode, req.tonemap_algo, true, &hw.ffmpeg);
            active_filter = cpu_plan.filter;
            res = run_attempt(&active_filter, active_enc, true, "hdr-to-sdr-cpu");
        }
    }
    if let Err(ref err) = res {
        if err != "Cancelled" && active_enc != "libx264" {
            eprintln!("[x1t-hub][clip-fix] warning: encoder {active_enc} failed ({err}); retrying with libx264");
            active_enc = "libx264";
            res = run_attempt(&active_filter, active_enc, true, "hdr-to-sdr-x264");
        }
    }
    if let Err(ref err) = res {
        if err != "Cancelled" && info.has_audio {
            eprintln!("[x1t-hub][clip-fix] warning: audio stream copy failed ({err}); retrying with AAC 192k");
            res = run_attempt(&active_filter, active_enc, false, "hdr-to-sdr-aac");
        }
    }
    res?;

    finalize_partial(&partial_out, &final_out)?;
    emit_done(app, &req.input_path, "hdr-to-sdr");
    Ok(Some(final_out.to_string_lossy().into_owned()))
}

fn build_vertical_encode_args(
    input: &Path,
    output: &Path,
    filter_complex: &str,
    encoder: &str,
    tag_sdr: bool,
    audio_copy: bool,
) -> Vec<String> {
    let mut args = vec![
        "-y".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-filter_complex".into(),
        filter_complex.to_string(),
        "-map".into(),
        "[outv]".into(),
        "-map".into(),
        "0:a?".into(),
    ];
    push_h264_encoder_args(&mut args, encoder);
    if tag_sdr {
        args.extend(sdr_color_tags().into_iter().map(str::to_string));
    } else {
        args.extend(["-pix_fmt".into(), "yuv420p".into()]);
    }
    if audio_copy {
        args.extend(["-c:a".into(), "copy".into()]);
    } else {
        args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
    }
    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        output.to_string_lossy().into_owned(),
    ]);
    args
}

pub fn run_vertical_layout_job(
    app: &AppHandle,
    queue: &BatchQueueManager,
    manager: &BlurJobManager,
    job_id: &str,
    req: &VerticalLayoutRequest,
) -> Result<Option<String>, String> {
    validate_vertical_request(req)?;
    let input = Path::new(req.input_path.trim());
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", input.display()));
    }
    let _guard = manager.begin_render()?;
    manager.reset_cancel();

    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let hw = probe_hw_for_app(Some(app), false);
    let info = probe_video_color_info(&ff_paths.ffprobe, input)?;

    let apply_hdr = req.apply_hdr_to_sdr && should_apply_hdr(req.hdr_mode, &info);
    let primary_hdr = apply_hdr.then(|| {
        build_hdr_to_sdr_filter(
            req.hdr_mode,
            req.tonemap_algo,
            req.prefer_cpu_fallback,
            &hw.ffmpeg,
        )
    });
    let primary_fc = build_vertical_layout_filter_complex(
        req,
        info.width,
        info.height,
        primary_hdr.as_ref().map(|p| p.filter.as_str()),
    )?;

    let final_out = resolve_output_path(input, req.output_path.as_deref(), "9x16", "mp4");
    let partial_out = partial_output_path(&final_out, job_id);
    queue.register_temp_path(job_id, partial_out.clone());

    let mut active_fc = primary_fc;
    let mut active_enc = pick_h264_encoder(req.encoder, &hw);

    let run_attempt = |fc: &str, enc: &str, audio_copy: bool, stage: &str| {
        let args = build_vertical_encode_args(input, &partial_out, fc, enc, apply_hdr, audio_copy);
        run_ffmpeg_throttled(&FfmpegProgressRun {
            app,
            ffmpeg: &ff_paths.ffmpeg,
            args: &args,
            manager,
            input_label: &req.input_path,
            stage,
            duration_sec: info.duration_s,
            pct_start: 0.0,
            pct_end: 98.0,
        })
    };

    let mut res = run_attempt(&active_fc, active_enc, true, "vertical-9x16");
    if let Err(ref err) = res {
        if err != "Cancelled" && primary_hdr.as_ref().is_some_and(|p| p.used_libplacebo) {
            eprintln!("[x1t-hub][clip-fix] warning: libplacebo in 9:16 failed ({err}); retrying with CPU zscale/tonemap");
            let cpu_plan =
                build_hdr_to_sdr_filter(req.hdr_mode, req.tonemap_algo, true, &hw.ffmpeg);
            active_fc = build_vertical_layout_filter_complex(
                req,
                info.width,
                info.height,
                Some(&cpu_plan.filter),
            )?;
            res = run_attempt(&active_fc, active_enc, true, "vertical-9x16-cpu");
        }
    }
    if let Err(ref err) = res {
        if err != "Cancelled" && active_enc != "libx264" {
            eprintln!("[x1t-hub][clip-fix] warning: encoder {active_enc} failed ({err}); retrying with libx264");
            active_enc = "libx264";
            res = run_attempt(&active_fc, active_enc, true, "vertical-9x16-x264");
        }
    }
    if let Err(ref err) = res {
        if err != "Cancelled" && info.has_audio {
            res = run_attempt(&active_fc, active_enc, false, "vertical-9x16-aac");
        }
    }
    res?;

    finalize_partial(&partial_out, &final_out)?;
    emit_done(app, &req.input_path, "vertical-9x16");
    Ok(Some(final_out.to_string_lossy().into_owned()))
}

pub fn run_loop_export_job(
    app: &AppHandle,
    queue: &BatchQueueManager,
    manager: &BlurJobManager,
    job_id: &str,
    req: &LoopExportRequest,
) -> Result<Option<String>, String> {
    let hw = probe_hw_for_app(Some(app), false);
    validate_loop_request(req, Some(&hw))?;
    let input = Path::new(req.input_path.trim());
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", input.display()));
    }
    let _guard = manager.begin_render()?;
    manager.reset_cancel();

    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let info = probe_video_color_info(&ff_paths.ffprobe, input)?;
    let eff_dur = effective_duration(req.start_sec, req.end_sec, info.duration_s);

    let ext = req.format.extension();
    let final_out = resolve_output_path(input, req.output_path.as_deref(), "loop", ext);
    let partial_out = partial_output_path(&final_out, job_id);
    queue.register_temp_path(job_id, partial_out.clone());

    let apply_hdr = req.apply_hdr_to_sdr && should_apply_hdr(req.hdr_mode, &info);
    let hdr_plan = apply_hdr.then(|| {
        build_hdr_to_sdr_filter(
            req.hdr_mode,
            req.tonemap_algo,
            req.prefer_cpu_fallback,
            &hw.ffmpeg,
        )
    });

    let temp_target = match req.format {
        LoopFormat::GifPalette => {
            std::env::temp_dir().join(format!("x1t_clipfix_pal_{job_id}.png"))
        }
        LoopFormat::Gifski => {
            let dir = std::env::temp_dir().join(format!("x1t_clipfix_frames_{job_id}"));
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("Failed to create temp frame dir: {e}"))?;
            dir
        }
        LoopFormat::Webp | LoopFormat::Avif => std::env::temp_dir().join("x1t_unused"),
    };
    if matches!(req.format, LoopFormat::GifPalette | LoopFormat::Gifski) {
        queue.register_temp_path(job_id, temp_target.clone());
    }

    let plan = build_loop_export_args(&LoopBuildParams {
        req,
        input,
        output: &partial_out,
        temp_path: &temp_target,
        src_w: info.width,
        src_h: info.height,
        hdr_filter: hdr_plan.as_ref().map(|p| p.filter.as_str()),
        hw: &hw,
    })?;

    match plan {
        LoopCommandPlan::GifPalette {
            pass1_args,
            pass2_args,
            ..
        } => {
            run_ffmpeg_throttled(&FfmpegProgressRun {
                app,
                ffmpeg: &ff_paths.ffmpeg,
                args: &pass1_args,
                manager,
                input_label: &req.input_path,
                stage: "gif-palette",
                duration_sec: eff_dur,
                pct_start: 0.0,
                pct_end: 45.0,
            })?;
            run_ffmpeg_throttled(&FfmpegProgressRun {
                app,
                ffmpeg: &ff_paths.ffmpeg,
                args: &pass2_args,
                manager,
                input_label: &req.input_path,
                stage: "gif-encode",
                duration_sec: eff_dur,
                pct_start: 45.0,
                pct_end: 98.0,
            })?;
        }
        LoopCommandPlan::Gifski {
            extract_args,
            gifski_args,
            frames_dir,
        } => {
            let gifski_bin = hw
                .gifski_path
                .as_deref()
                .map(PathBuf::from)
                .ok_or_else(|| "gifski.exe not configured or missing".to_string())?;
            run_ffmpeg_throttled(&FfmpegProgressRun {
                app,
                ffmpeg: &ff_paths.ffmpeg,
                args: &extract_args,
                manager,
                input_label: &req.input_path,
                stage: "gifski-extract",
                duration_sec: eff_dur,
                pct_start: 0.0,
                pct_end: 50.0,
            })?;
            run_gifski_managed(&gifski_bin, &frames_dir, &gifski_args, manager)?;
        }
        LoopCommandPlan::Webp { args } => {
            run_ffmpeg_throttled(&FfmpegProgressRun {
                app,
                ffmpeg: &ff_paths.ffmpeg,
                args: &args,
                manager,
                input_label: &req.input_path,
                stage: "webp-encode",
                duration_sec: eff_dur,
                pct_start: 0.0,
                pct_end: 98.0,
            })?;
        }
        LoopCommandPlan::Avif { args, .. } => {
            run_ffmpeg_throttled(&FfmpegProgressRun {
                app,
                ffmpeg: &ff_paths.ffmpeg,
                args: &args,
                manager,
                input_label: &req.input_path,
                stage: "avif-encode",
                duration_sec: eff_dur,
                pct_start: 0.0,
                pct_end: 98.0,
            })?;
        }
    }

    finalize_partial(&partial_out, &final_out)?;
    if req.copy_to_clipboard {
        if let Err(err) = copy_file_to_clipboard(&final_out) {
            eprintln!(
                "[x1t-hub][clip-fix] warning: failed to copy '{}' to clipboard: {err}",
                final_out.display()
            );
        }
    }
    emit_done(app, &req.input_path, "loop-export");
    Ok(Some(final_out.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use x1t_hw::{FfmpegEncoderCaps, FfmpegFilterCaps, FfmpegMuxerCaps, GpuAdapterInfo};

    fn fake_hw(
        libplacebo: bool,
        avif: bool,
        libsvtav1: bool,
        gifski: Option<&str>,
    ) -> HardwareProfile {
        HardwareProfile {
            os_version: "Windows 11".into(),
            cpu_model: "CPU".into(),
            logical_cores: 8,
            total_ram_mb: 16384,
            gpus: vec![GpuAdapterInfo {
                name: "NVIDIA GeForce RTX 4060".into(),
                vendor: GpuVendor::Nvidia,
                vram_total_mb: Some(8188),
                vram_free_mb: Some(6000),
                driver_version: Some("566.0".into()),
            }],
            ffmpeg: FfmpegCapabilities {
                available: true,
                version: Some("9.1".into()),
                encoders: FfmpegEncoderCaps {
                    h264_nvenc: true,
                    libx264: true,
                    libsvtav1,
                    libaom_av1: true,
                    libwebp: true,
                    libwebp_anim: true,
                    ..Default::default()
                },
                filters: FfmpegFilterCaps {
                    libplacebo,
                    zscale: true,
                    tonemap: true,
                    palettegen: true,
                    paletteuse: true,
                },
                muxers: FfmpegMuxerCaps {
                    avif,
                    webp: true,
                    gif: true,
                },
            },
            gifski_path: gifski.map(str::to_string),
        }
    }

    #[test]
    fn parse_ffprobe_hdr10_hlg_sdr_and_malformed() {
        let pq_json = r#"{
            "streams": [{
                "codec_type": "video",
                "width": 3840, "height": 2160,
                "pix_fmt": "yuv420p10le",
                "color_space": "bt2020nc",
                "color_primaries": "bt2020",
                "color_transfer": "smpte2084",
                "avg_frame_rate": "60000/1001",
                "r_frame_rate": "60/1",
                "duration": "12.5"
            }, {
                "codec_type": "audio"
            }]
        }"#;
        let pq = parse_ffprobe_color_info(pq_json).expect("pq");
        assert!(pq.is_hdr);
        assert!(pq.has_audio);
        assert_eq!(pq.hdr_label.as_deref(), Some("HDR10 (PQ)"));
        assert!((pq.fps - 59.94).abs() < 0.02);

        let hlg_json = r#"{
            "streams": [{
                "width": 1920, "height": 1080,
                "color_transfer": "arib-std-b67"
            }],
            "format": { "duration": "8.0" }
        }"#;
        let hlg = parse_ffprobe_color_info(hlg_json).expect("hlg");
        assert!(hlg.is_hdr);
        assert!(!hlg.has_audio);
        assert_eq!(hlg.hdr_label.as_deref(), Some("HLG"));
        assert!((hlg.duration_s - 8.0).abs() < 0.001);

        let sdr_json = r#"{
            "streams": [{
                "codec_type": "video",
                "width": 1920, "height": 1080,
                "color_primaries": "bt709",
                "color_transfer": "bt709"
            }]
        }"#;
        let sdr = parse_ffprobe_color_info(sdr_json).expect("sdr");
        assert!(!sdr.is_hdr);
        assert_eq!(sdr.hdr_label, None);

        assert!(parse_ffprobe_color_info("not json").is_err());
        assert!(parse_ffprobe_color_info(r#"{"streams":[]}"#).is_err());
        assert!(parse_ffprobe_color_info(r#"{"streams":[{"codec_type":"audio"}]}"#).is_err());
        assert!(parse_ffprobe_color_info(r#"{"streams":[{"width":0,"height":1080}]}"#).is_err());
    }

    #[test]
    fn hdr_filter_selects_placebo_or_zscale_and_force_tags() {
        let with_placebo = fake_hw(true, true, true, None);
        let plan = build_hdr_to_sdr_filter(
            HdrMode::Auto,
            ToneMapAlgo::Bt2446a,
            false,
            &with_placebo.ffmpeg,
        );
        assert!(plan.used_libplacebo);
        assert!(plan.filter.contains("libplacebo=tonemapping=bt.2446a"));
        assert!(plan.filter.contains("color_primaries=bt709"));

        let cpu_override = build_hdr_to_sdr_filter(
            HdrMode::ForcePq,
            ToneMapAlgo::Spline,
            true,
            &with_placebo.ffmpeg,
        );
        assert!(!cpu_override.used_libplacebo);
        assert!(cpu_override
            .filter
            .starts_with("setparams=color_trc=smpte2084"));
        assert!(cpu_override.filter.contains("zscale=t=linear:npl=100"));
        assert!(cpu_override.filter.contains("tonemap=hable:desat=0"));

        let no_placebo = fake_hw(false, true, false, None);
        let fallback = build_hdr_to_sdr_filter(
            HdrMode::ForceHlg,
            ToneMapAlgo::Mobius,
            false,
            &no_placebo.ffmpeg,
        );
        assert!(!fallback.used_libplacebo);
        assert!(fallback
            .filter
            .starts_with("setparams=color_trc=arib-std-b67"));
    }

    #[test]
    fn even_crop_rounding_and_bounds_clamping() {
        // Odd normalized coordinates over 1921x1081 must produce even pixels inside bounds.
        let rect = normalize_even_crop_rect(
            NormalizedRect {
                x: 0.77,
                y: 0.81,
                w: 0.50,
                h: 0.40,
            },
            1921,
            1081,
        )
        .expect("crop");
        assert_eq!(rect.x % 2, 0);
        assert_eq!(rect.y % 2, 0);
        assert_eq!(rect.w % 2, 0);
        assert_eq!(rect.h % 2, 0);
        assert!(rect.w >= 2 && rect.h >= 2);
        assert!(rect.x + rect.w <= 1921);
        assert!(rect.y + rect.h <= 1081);

        // Extreme corner out-of-bounds must clamp safely to >= 2x2.
        let edge = normalize_even_crop_rect(
            NormalizedRect {
                x: 1.5,
                y: 1.2,
                w: 0.0,
                h: -0.5,
            },
            1280,
            720,
        )
        .expect("edge crop");
        assert!(edge.x + edge.w <= 1280);
        assert!(edge.y + edge.h <= 720);
        assert_eq!(edge.w, 2);
        assert_eq!(edge.h, 2);

        assert!(normalize_even_crop_rect(
            NormalizedRect {
                x: f64::NAN,
                y: 0.0,
                w: 0.5,
                h: 0.5
            },
            1280,
            720
        )
        .is_err());
    }

    #[test]
    fn single_pass_vertical_layout_with_hdr_chain() {
        let req = VerticalLayoutRequest {
            input_path: "clip.mp4".into(),
            output_path: None,
            mode: VerticalMode::SplitFacecam,
            resolution: VerticalResolution::R1080x1920,
            top_ratio: 0.33,
            divider_px: 2,
            divider_color: "#ee455c".into(),
            facecam_rect: NormalizedRect {
                x: 0.7,
                y: 0.05,
                w: 0.25,
                h: 0.3,
            },
            gameplay_rect: NormalizedRect {
                x: 0.2,
                y: 0.0,
                w: 0.6,
                h: 1.0,
            },
            encoder: VideoEncoderChoice::Auto,
            apply_hdr_to_sdr: true,
            hdr_mode: HdrMode::Auto,
            tonemap_algo: ToneMapAlgo::Bt2446a,
            prefer_cpu_fallback: true,
        };
        let hw = fake_hw(false, true, false, None);
        let hdr = build_hdr_to_sdr_filter(req.hdr_mode, req.tonemap_algo, true, &hw.ffmpeg);
        let fc = build_vertical_layout_filter_complex(&req, 1921, 1081, Some(&hdr.filter))
            .expect("filter_complex");

        // HDR filter must run BEFORE split so video encodes in one pass.
        let hdr_pos = fc.find("zscale=t=linear").expect("hdr present");
        let split_pos = fc.find("[sdr]split=2").expect("split after sdr");
        assert!(hdr_pos < split_pos);
        assert!(fc.contains("vstack=inputs=2"));
        assert!(fc.contains("drawbox="));
        assert!(fc.contains("0xee455c"));
        assert!(fc.contains(
            "setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv[outv]"
        ));
        assert!(fc.ends_with("[outv]"));
    }

    #[test]
    fn loop_export_builders_and_capability_gating() {
        let hw_no_extras = fake_hw(false, false, false, None);
        let base_req = LoopExportRequest {
            input_path: "in.mp4".into(),
            output_path: None,
            format: LoopFormat::GifPalette,
            start_sec: Some(1.0),
            end_sec: Some(6.0),
            fps: 15,
            max_width: Some(481),
            square_size: None,
            quality: 80,
            loop_count: 0,
            apply_hdr_to_sdr: false,
            hdr_mode: HdrMode::Auto,
            tonemap_algo: ToneMapAlgo::Bt2446a,
            prefer_cpu_fallback: true,
            copy_to_clipboard: false,
        };

        let gif_plan = build_loop_export_args(&LoopBuildParams {
            req: &base_req,
            input: Path::new("in.mp4"),
            output: Path::new("out.gif"),
            temp_path: Path::new("pal.png"),
            src_w: 1920,
            src_h: 1080,
            hdr_filter: None,
            hw: &hw_no_extras,
        })
        .expect("gif plan");
        match gif_plan {
            LoopCommandPlan::GifPalette {
                pass1_args,
                pass2_args,
                ..
            } => {
                assert!(pass1_args
                    .iter()
                    .any(|a| a.contains("palettegen=stats_mode=diff")));
                assert!(pass1_args.iter().any(|a| a.contains("scale=480:-2")));
                assert!(pass2_args
                    .iter()
                    .any(|a| a.contains("paletteuse=dither=sierra2_4a")));
            }
            _ => panic!("expected GifPalette"),
        }

        // gifski and AVIF must fail gracefully when unavailable.
        let mut gifski_req = base_req.clone();
        gifski_req.format = LoopFormat::Gifski;
        assert!(validate_loop_request(&gifski_req, Some(&hw_no_extras)).is_err());

        let mut avif_req = base_req.clone();
        avif_req.format = LoopFormat::Avif;
        assert!(validate_loop_request(&avif_req, Some(&hw_no_extras)).is_err());

        // With AVIF + libaom-av1 enabled, builder uses libaom-av1 fallback cleanly.
        let hw_with_avif = fake_hw(false, true, false, Some("gifski.exe"));
        let avif_plan = build_loop_export_args(&LoopBuildParams {
            req: &avif_req,
            input: Path::new("in.mp4"),
            output: Path::new("out.avif"),
            temp_path: Path::new("tmp"),
            src_w: 1920,
            src_h: 1080,
            hdr_filter: None,
            hw: &hw_with_avif,
        })
        .expect("avif plan");
        assert!(
            matches!(avif_plan, LoopCommandPlan::Avif { encoder, .. } if encoder == "libaom-av1")
        );

        let webp_req = LoopExportRequest {
            format: LoopFormat::Webp,
            fps: 24,
            max_width: Some(720),
            ..base_req
        };
        let webp_plan = build_loop_export_args(&LoopBuildParams {
            req: &webp_req,
            input: Path::new("in.mp4"),
            output: Path::new("out.webp"),
            temp_path: Path::new("tmp"),
            src_w: 1920,
            src_h: 1080,
            hdr_filter: None,
            hw: &hw_with_avif,
        })
        .expect("webp plan");
        assert!(
            matches!(webp_plan, LoopCommandPlan::Webp { args } if args.contains(&"libwebp".to_string()))
        );
    }

    #[cfg(windows)]
    #[test]
    fn child_job_terminates_running_subprocess_promptly() {
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/C", "ping -n 30 127.0.0.1 >nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd.spawn().expect("spawn ping");
        let job = ChildJob::new().expect("create job object");
        assert!(job.assign_pid(child.id()));
        job.terminate();

        let deadline = Instant::now() + Duration::from_secs(5);
        let exited = loop {
            if let Ok(Some(_)) = child.try_wait() {
                break true;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(exited, "ChildJob::terminate did not stop child within 5s");
    }

    #[test]
    fn probe_video_color_info_rejects_corrupt_file_without_panic() {
        let root = std::env::temp_dir().join(format!(
            "x1t-clipfix-corrupt-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let bad = root.join("bad.mp4");
        std::fs::write(&bad, vec![0u8; 64]).unwrap();

        let ffprobe = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("sidecars")
            .join("bin")
            .join(if cfg!(windows) {
                "ffprobe.exe"
            } else {
                "ffprobe"
            });
        if ffprobe.is_file() {
            assert!(probe_video_color_info(&ffprobe, &bad).is_err());
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
