use crate::SmoothError;
use serde::{Deserialize, Serialize};
use std::path::Path;
use x1t_core::fps_types::VideoInfo;
use x1t_fps::ffmpeg::run_ffprobe_json;
use x1t_fps::prober::parse_probe;

pub const MAX_MULTIPLIER_CAP: f64 = 16.0;
pub const MAX_FPS_CAP: f64 = 1000.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuickPickChip {
    pub label: String,
    pub multiplier: f64,
    pub target_fps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SmoothVideoProbe {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub avg_fps: f64,
    pub r_fps: f64,
    pub source_fps: f64,
    pub duration_s: f64,
    pub estimated_frames: u64,
    pub codec: String,
    pub pix_fmt: Option<String>,
    pub has_audio: bool,
    pub audio_sample_rate: u32,
    pub file_size_bytes: Option<u64>,
    pub is_vfr: bool,
    pub vfr_reason: Option<String>,
    pub smooth_max_multiplier: f64,
    pub smooth_max_fps: f64,
    pub slowmo_max_multiplier: f64,
    pub recommended_smooth_max_fps: f64,
    pub quick_picks: Vec<QuickPickChip>,
}

/// Compute Smooth FPS max multiplier: `min(16.0, floor((1000 / source_fps) * 100) / 100)`.
pub fn compute_smooth_max_multiplier(source_fps: f64) -> f64 {
    if !source_fps.is_finite() || source_fps <= 0.0 {
        return 1.0;
    }
    let scaled = ((MAX_FPS_CAP / source_fps) * 100.0).floor() / 100.0;
    MAX_MULTIPLIER_CAP.min(scaled).max(1.0)
}

/// Build tailored quick-pick multiplier chips constrained to the clip's Smooth FPS cap.
pub fn build_quick_picks(source_fps: f64, smooth_max_mult: f64) -> Vec<QuickPickChip> {
    let candidates: &[f64] = if source_fps <= 31.0 {
        &[2.0, 4.0, 8.0]
    } else if source_fps <= 125.0 {
        &[2.0, 3.0, 4.0]
    } else {
        &[2.0, 3.0]
    };

    candidates
        .iter()
        .copied()
        .filter(|&m| m <= smooth_max_mult + 1e-9 && source_fps * m <= MAX_FPS_CAP + 1e-6)
        .map(|m| {
            let target = (source_fps * m * 100.0).round() / 100.0;
            let mult_str = if (m.fract()).abs() < 1e-6 {
                format!("{}x", m as u32)
            } else {
                format!("{m:.2}x")
            };
            let fps_str = if (target.fract()).abs() < 0.05 {
                format!("{}", target.round() as u64)
            } else {
                format!("{target:.2}")
            };
            QuickPickChip {
                label: format!("{mult_str} ({fps_str})"),
                multiplier: m,
                target_fps: target,
            }
        })
        .collect()
}

/// Detect Variable Frame Rate by comparing `avg_frame_rate` and `r_frame_rate`.
pub fn detect_vfr(avg_fps: f64, r_fps: f64) -> (bool, Option<String>) {
    if avg_fps <= 0.0 || r_fps <= 0.0 {
        return (false, None);
    }
    let rel_diff = (avg_fps - r_fps).abs() / r_fps.max(1.0);
    if r_fps > 240.0 && avg_fps < r_fps * 0.95 {
        return (
            true,
            Some(format!(
                "Variable frame rate detected (avg {avg_fps:.2} fps vs timebase rate {r_fps:.2} fps)"
            )),
        );
    }
    if rel_diff > 0.01 {
        return (
            true,
            Some(format!(
                "Variable frame rate detected (avg {avg_fps:.2} fps vs nominal {r_fps:.2} fps)"
            )),
        );
    }
    (false, None)
}

/// Build `SmoothVideoProbe` from parsed `x1t_core::fps_types::VideoInfo`.
pub fn probe_from_video_info(info: &VideoInfo) -> Result<SmoothVideoProbe, SmoothError> {
    if info.width == 0 || info.height == 0 {
        return Err(SmoothError::Probe(
            "Video stream has invalid zero dimensions".into(),
        ));
    }
    let source_fps = if info.avg_fps.is_finite() && info.avg_fps > 0.0 {
        info.avg_fps
    } else if info.r_fps.is_finite() && info.r_fps > 0.0 {
        info.r_fps
    } else {
        return Err(SmoothError::Probe(
            "Could not determine a valid source FPS from video stream".into(),
        ));
    };

    let (is_vfr, vfr_reason) = detect_vfr(info.avg_fps, info.r_fps);
    let smooth_max_multiplier = compute_smooth_max_multiplier(source_fps);
    let smooth_max_fps = (source_fps * smooth_max_multiplier).min(MAX_FPS_CAP);
    let slowmo_max_multiplier = MAX_MULTIPLIER_CAP;
    let recommended_smooth_max_fps = if info.width.max(info.height) >= 3840 {
        120.0
    } else {
        300.0
    };

    let estimated_frames = info.nb_frames.filter(|&n| n > 0).unwrap_or_else(|| {
        if info.duration_s > 0.0 {
            (info.duration_s * source_fps).round().max(0.0) as u64
        } else {
            0
        }
    });

    let quick_picks = build_quick_picks(source_fps, smooth_max_multiplier);

    Ok(SmoothVideoProbe {
        path: info.path.to_string_lossy().into_owned(),
        width: info.width,
        height: info.height,
        avg_fps: info.avg_fps,
        r_fps: info.r_fps,
        source_fps,
        duration_s: info.duration_s,
        estimated_frames,
        codec: info.codec.clone(),
        pix_fmt: info.pix_fmt.clone(),
        has_audio: info.has_audio,
        audio_sample_rate: info.audio_sample_rate.unwrap_or(48000),
        file_size_bytes: info.file_size_bytes,
        is_vfr,
        vfr_reason,
        smooth_max_multiplier,
        smooth_max_fps,
        slowmo_max_multiplier,
        recommended_smooth_max_fps,
        quick_picks,
    })
}

/// Probe a video file via `ffprobe` and compute Smooth Frame capabilities.
pub fn probe_video_file(ffprobe: &Path, input: &Path) -> Result<SmoothVideoProbe, SmoothError> {
    if !input.is_file() {
        return Err(SmoothError::Probe(format!(
            "Input file not found: {}",
            input.display()
        )));
    }
    let path_s = input.to_string_lossy();
    let data = run_ffprobe_json(ffprobe, &["-show_streams", "-show_format", &path_s], 30.0)
        .map_err(|e| SmoothError::Probe(e.to_string()))?;
    let info = parse_probe(input, &data).map_err(|e| SmoothError::Probe(e.to_string()))?;
    probe_from_video_info(&info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_info(avg_fps: f64, r_fps: f64, width: u32, height: u32) -> VideoInfo {
        VideoInfo {
            path: PathBuf::from("clip.mp4"),
            codec: "h264".into(),
            width,
            height,
            avg_fps,
            r_fps,
            duration_s: 10.0,
            timescale: 60000,
            nb_frames: Some(600),
            has_audio: true,
            stream_count: 2,
            audio_codec: Some("aac".into()),
            bit_rate: Some(12_000_000),
            audio_sample_rate: Some(48000),
            audio_channels: Some(2),
            format_name: Some("mp4".into()),
            color_primaries: None,
            color_transfer: None,
            color_space: None,
            color_range: None,
            pix_fmt: Some("yuv420p".into()),
            file_size_bytes: Some(15_000_000),
        }
    }

    #[test]
    fn vfr_detection_distinguishes_cfr_vfr_and_high_timebase() {
        assert!(!detect_vfr(60.0, 60.0).0);
        assert!(!detect_vfr(59.94, 60000.0 / 1001.0).0);
        assert!(detect_vfr(58.2, 60.0).0);
        assert!(detect_vfr(60.0, 1000.0).0);
    }

    #[test]
    fn smooth_and_slowmo_cap_math_uses_precise_floor() {
        assert_eq!(compute_smooth_max_multiplier(60.0), 16.0);
        assert_eq!(compute_smooth_max_multiplier(120.0), 8.33);
        assert_eq!(compute_smooth_max_multiplier(240.0), 4.16);
        assert_eq!(compute_smooth_max_multiplier(1000.0), 1.0);

        let p120 = probe_from_video_info(&sample_info(120.0, 120.0, 1920, 1080)).unwrap();
        assert_eq!(p120.smooth_max_multiplier, 8.33);
        assert_eq!(p120.slowmo_max_multiplier, 16.0);
    }

    #[test]
    fn quick_picks_filter_above_cap() {
        let p30 = probe_from_video_info(&sample_info(30.0, 30.0, 1920, 1080)).unwrap();
        let mults30: Vec<f64> = p30.quick_picks.iter().map(|c| c.multiplier).collect();
        assert_eq!(mults30, vec![2.0, 4.0, 8.0]);

        let p240 = probe_from_video_info(&sample_info(240.0, 240.0, 1920, 1080)).unwrap();
        let mults240: Vec<f64> = p240.quick_picks.iter().map(|c| c.multiplier).collect();
        assert_eq!(mults240, vec![2.0, 3.0]);
    }
}
