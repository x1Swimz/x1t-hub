use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::history::JobRecord;

pub const SUPPORTED_EXTENSIONS: &[&str] = &["mp4", "mov", "m4v", "mkv"];
pub const PATCH_EXTENSIONS: &[&str] = &["mp4", "mov", "m4v"];
pub const VALID_PROFILES: &[&str] = &["generic", "tiktok", "instagram", "youtube"];
pub const DEFAULT_PROFILE_ID: &str = "generic";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HazeMode {
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "nvenc")]
    Nvenc,
    #[default]
    #[serde(rename = "cpu-2pass")]
    Cpu2Pass,
}

impl HazeMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "direct" => Some(Self::Direct),
            "nvenc" | "gpu" => Some(Self::Nvenc),
            "cpu-2pass" | "cpu" | "2pass" => Some(Self::Cpu2Pass),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Nvenc => "nvenc",
            Self::Cpu2Pass => "cpu-2pass",
        }
    }
}

pub const VALID_STRATEGIES: &[&str] = &[
    "zilem-mobile",
    "x1t-haze",
    "zilem-v3",
    "zilem",
    "tiktok-ts-remux",
    "tiktok-ts-1080",
    "tiktok-ts",
    "bxd-mobile",
    "bxd-pc",
    "bxd-hybrid",
    "bxd-clean",
    "x1t-bxd",
    "bxd-experimental",
    "v4-forensic",
    "direct-atom",
    "ffmpeg-copy",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfo {
    pub path: PathBuf,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub avg_fps: f64,
    pub r_fps: f64,
    pub duration_s: f64,
    pub timescale: u32,
    pub nb_frames: Option<u64>,
    pub has_audio: bool,
    pub stream_count: u32,
    pub audio_codec: Option<String>,
    pub bit_rate: Option<u64>,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
    pub format_name: Option<String>,
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    pub color_space: Option<String>,
    #[serde(default)]
    pub color_range: Option<String>,
    pub pix_fmt: Option<String>,
    pub file_size_bytes: Option<u64>,
}

impl VideoInfo {
    pub fn fps(&self) -> f64 {
        if self.avg_fps > 0.0 {
            self.avg_fps
        } else {
            self.r_fps
        }
    }

    pub fn is_vfr(&self) -> bool {
        if self.avg_fps <= 0.0 || self.r_fps <= 0.0 {
            return false;
        }
        (self.avg_fps - self.r_fps).abs() > 0.5
    }

    pub fn to_probe_file_json(&self) -> ProbeFileJson {
        ProbeFileJson {
            path: self.path.to_string_lossy().into_owned(),
            codec: self.codec.clone(),
            width: self.width,
            height: self.height,
            fps: (self.fps() * 1_000_000.0).round() / 1_000_000.0,
            duration_s: (self.duration_s * 1_000_000.0).round() / 1_000_000.0,
            timescale: self.timescale,
            has_audio: self.has_audio,
            audio_codec: self.audio_codec.clone(),
            bit_rate: self.bit_rate,
            color_primaries: self.color_primaries.clone(),
            color_transfer: self.color_transfer.clone(),
            color_space: self.color_space.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProbeFileJson {
    pub path: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_s: f64,
    pub timescale: u32,
    pub has_audio: bool,
    pub audio_codec: Option<String>,
    pub bit_rate: Option<u64>,
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    pub color_space: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProbeResponse {
    pub ok: bool,
    pub command: String,
    pub file: ProbeFileJson,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScoreCheck {
    pub id: String,
    pub label: String,
    pub status: String,   // "pass" | "warning" | "error" | "unknown"
    pub severity: String, // "blocker" | "warning" | "recommendation"
    pub detail: String,
    pub measured: String,
    pub recommendation: String,
    pub evidence: String, // "documented" | "recommended" | "heuristic"
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScoreResponse {
    pub ok: bool,
    pub command: String,
    pub profile: String,
    pub status: String, // "ready" | "review" | "issues" | "unknown"
    pub score: u32,
    pub checks: Vec<ScoreCheck>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProbeBundle {
    pub probe: ProbeResponse,
    pub score: ScoreResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchRequest {
    pub src: PathBuf,
    pub out_dir: PathBuf,
    pub timescale: u32,
    pub strategy: String,
    pub overwrite: bool,
    pub auto_rename: bool,
    pub v4_strict_lossless: bool,
    pub v4_preserve_video: bool,
    pub v4_preserve_audio: bool,
    pub v4_sync_mvhd: bool,
    pub v4_export_report: bool,
    pub v4_dry_run: bool,
    pub bxd_padding_bytes: u64,
    pub bxd_max_tail_ms: u32,
    pub auto_normalize_audio: bool,
    pub auto_cap_bitrate: bool,
    pub auto_fix_vfr: bool,
    pub auto_fix_codec: bool,
    pub auto_cap_resolution: bool,
    pub bitrate_target_mbps: u32,
    pub fix_color_tag: bool,
    pub scrub_metadata: bool,
    pub verify_after: bool,
    pub backup_original: bool,
    pub preserve_mtime: bool,
    pub mask_diagnostic_paths: bool,
    pub extra_ffmpeg_args: String,
    pub filename_template: String,
    pub platform_profile: String,
    #[serde(default)]
    pub haze_mode: HazeMode,
}

impl PatchRequest {
    pub fn with_defaults(src: PathBuf, out_dir: PathBuf, timescale: u32, strategy: String) -> Self {
        Self {
            src,
            out_dir,
            timescale,
            strategy,
            overwrite: false,
            auto_rename: true,
            v4_strict_lossless: true,
            v4_preserve_video: true,
            v4_preserve_audio: true,
            v4_sync_mvhd: false,
            v4_export_report: false,
            v4_dry_run: false,
            bxd_padding_bytes: 0,
            bxd_max_tail_ms: 50,
            auto_normalize_audio: false,
            auto_cap_bitrate: false,
            auto_fix_vfr: false,
            auto_fix_codec: false,
            auto_cap_resolution: false,
            bitrate_target_mbps: 16,
            fix_color_tag: false,
            scrub_metadata: false,
            verify_after: true,
            backup_original: true,
            preserve_mtime: true,
            mask_diagnostic_paths: true,
            extra_ffmpeg_args: String::new(),
            filename_template: String::new(),
            platform_profile: DEFAULT_PROFILE_ID.to_string(),
            haze_mode: HazeMode::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PatchResult {
    pub src: PathBuf,
    pub output: PathBuf,
    pub before: VideoInfo,
    pub after: VideoInfo,
    pub elapsed_s: f64,
    pub experimental: bool,
    pub backup_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PatchFileEntry {
    pub input: String,
    pub ok: bool,
    pub output: Option<String>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FpsPatchResponse {
    pub ok: bool,
    pub command: String,
    pub version: String,
    pub cancelled: bool,
    pub files: Vec<PatchFileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UndoResponse {
    pub ok: bool,
    pub command: String,
    pub output: String,
    pub job: JobRecord,
}
