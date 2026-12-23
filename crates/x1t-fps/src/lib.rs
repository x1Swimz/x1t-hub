//! FPS Patcher Studio core engine in pure Rust + FFmpeg subprocess wrappers.

pub mod bxd;
pub mod colr;
pub mod ffmpeg;
pub mod mp4;
pub mod patcher;
pub mod preflight;
pub mod prober;
pub mod profiles;
pub mod sha256;
pub mod strategies;
pub mod v4;
pub mod verifier;
pub mod zilem;

use std::path::Path;
use x1t_core::fps_types::{ProbeBundle, ProbeResponse, ScoreResponse, VideoInfo};
use x1t_core::Result;

pub use ffmpeg::{locate_ffmpeg, locate_ffmpeg_paths, FFmpegPaths};
pub use patcher::{patch, patch_with_staging, undo_job, PatchEvent};
pub use prober::probe;
pub use profiles::evaluate_readiness;
pub use x1t_core::fps_types::HazeMode;

/// Probe a video file using direct MP4/MOV atom parsing first, falling back to `ffprobe` if needed.
pub fn probe_file(path: &Path, custom_ffmpeg_dir: Option<&Path>) -> Result<VideoInfo> {
    if let Ok(info) = prober::probe_direct(path) {
        if info.width > 0 && info.height > 0 && info.codec != "unknown" && info.avg_fps > 0.0 {
            return Ok(info);
        }
    }
    let ffprobe = locate_ffmpeg_paths(custom_ffmpeg_dir).map(|p| p.ffprobe);
    probe(path, ffprobe.as_deref())
}

/// Probe and compute deterministic platform readiness score in a single call.
pub fn probe_and_score(
    path: &Path,
    profile: Option<&str>,
    custom_ffmpeg_dir: Option<&Path>,
) -> Result<ProbeBundle> {
    let info = probe_file(path, custom_ffmpeg_dir)?;
    let score: ScoreResponse = evaluate_readiness(Some(&info), profile, info.file_size_bytes);
    let probe_resp = ProbeResponse {
        ok: true,
        command: "probe".into(),
        file: info.to_probe_file_json(),
    };
    Ok(ProbeBundle {
        probe: probe_resp,
        score,
    })
}
