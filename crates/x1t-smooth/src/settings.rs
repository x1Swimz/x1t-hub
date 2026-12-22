use crate::probe::{SmoothVideoProbe, MAX_FPS_CAP, MAX_MULTIPLIER_CAP};
use crate::SmoothError;
use serde::{Deserialize, Serialize};
use x1t_blur::settings::{resolve_scale_variant, ScaleVariant};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    #[default]
    SmoothFps,
    SlowMotion,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum GoalMode {
    #[default]
    Multiplier,
    TargetFps,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SlowMoAudio {
    #[default]
    Mute,
    Stretch,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OutputPreset {
    #[default]
    Mp4H264,
    Mp4Hevc,
    NearLossless,
    ProRes,
}

impl OutputPreset {
    pub fn container_ext(self) -> &'static str {
        match self {
            Self::ProRes => "mov",
            _ => "mp4",
        }
    }

    pub fn codec_name(self) -> &'static str {
        match self {
            Self::Mp4H264 => "h264",
            Self::Mp4Hevc | Self::NearLossless => "hevc",
            Self::ProRes => "prores",
        }
    }

    pub fn preset_key(self) -> &'static str {
        match self {
            Self::Mp4H264 => "mp4_h264",
            Self::Mp4Hevc => "mp4_hevc",
            Self::NearLossless => "near_lossless",
            Self::ProRes => "prores",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SmoothSettings {
    pub output_mode: OutputMode,
    pub goal_mode: GoalMode,
    pub multiplier: f64,
    pub target_fps: f64,
    pub slowmo_playback_fps: f64,
    pub slowmo_audio: SlowMoAudio,
    pub normalize_cfr: bool,
    pub scene_detect: bool,
    pub sc_threshold: f32,
    pub flow_scale: f32,
    pub model_variant: String,
    pub rife_backend: String,
    pub rife_gpu_index: i32,
    pub rife_fp16: bool,
    pub rife_ensemble: bool,
    pub gpu_decoding: bool,
    pub gpu_type: String,
    pub preset: OutputPreset,
    pub quality: u32,
    pub encode_profile: String,
    pub output_dir: String,
    pub output_suffix: String,
}

impl Default for SmoothSettings {
    fn default() -> Self {
        Self {
            output_mode: OutputMode::SmoothFps,
            goal_mode: GoalMode::Multiplier,
            multiplier: 2.0,
            target_fps: 120.0,
            slowmo_playback_fps: 60.0,
            slowmo_audio: SlowMoAudio::Mute,
            normalize_cfr: true,
            scene_detect: true,
            sc_threshold: 0.15,
            flow_scale: 1.0,
            model_variant: "rife-v4.25-lite".to_string(),
            rife_backend: "auto".to_string(),
            rife_gpu_index: 0,
            rife_fp16: true,
            rife_ensemble: false,
            gpu_decoding: false,
            gpu_type: "nvidia".to_string(),
            preset: OutputPreset::Mp4H264,
            quality: 16,
            encode_profile: "quality".to_string(),
            output_dir: String::new(),
            output_suffix: "_smooth".to_string(),
        }
    }
}

impl SmoothSettings {
    pub fn scale_variant(&self, width: u32, height: u32) -> ScaleVariant {
        resolve_scale_variant(self.flow_scale, width, height)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ResolvedSmoothPlan {
    pub effective_multiplier: f64,
    pub output_fps: f64,
    pub expected_output_frames: u64,
    pub output_duration_s: f64,
    pub audio_stretch_ratio: Option<f64>,
    pub warnings: Vec<String>,
    pub was_clamped: bool,
}

/// Compute exact expected output frames using `((N - 1) * M).floor() + 1` so `tau > 0` never overruns frame `N`.
pub fn expected_interpolated_frame_count(input_frames: u64, multiplier: f64) -> u64 {
    if input_frames <= 1 {
        return input_frames;
    }
    (((input_frames - 1) as f64) * multiplier + 1e-9).floor() as u64 + 1
}

/// Validate settings against a probed clip and resolve exact multiplier, FPS, duration, audio ratio, and warnings.
pub fn resolve_and_validate(
    probe: &SmoothVideoProbe,
    settings: &SmoothSettings,
    clamp_to_cap: bool,
) -> Result<ResolvedSmoothPlan, SmoothError> {
    if !probe.source_fps.is_finite() || probe.source_fps <= 0.0 {
        return Err(SmoothError::InvalidConfig(
            "Source video FPS must be > 0".into(),
        ));
    }

    let mut warnings = Vec::new();
    let mut was_clamped = false;

    let (effective_multiplier, output_fps, audio_stretch_ratio) = match settings.output_mode {
        OutputMode::SmoothFps => {
            let raw_mult = match settings.goal_mode {
                GoalMode::Multiplier => settings.multiplier,
                GoalMode::TargetFps => {
                    if !settings.target_fps.is_finite() || settings.target_fps <= 0.0 {
                        return Err(SmoothError::InvalidConfig(
                            "Target FPS must be a positive number".into(),
                        ));
                    }
                    settings.target_fps / probe.source_fps
                }
            };

            if !raw_mult.is_finite() || raw_mult < 1.0 - 1e-6 {
                return Err(SmoothError::InvalidConfig(format!(
                    "Multiplier must be >= 1.0x (got {raw_mult:.2}x)"
                )));
            }
            let mult = raw_mult.max(1.0);
            let raw_fps = probe.source_fps * mult;

            let clamped_mult = if mult > 1.0 + 1e-9
                && (mult > probe.smooth_max_multiplier + 1e-9 || raw_fps > MAX_FPS_CAP + 1e-6)
            {
                if clamp_to_cap {
                    was_clamped = true;
                    warnings.push(format!(
                        "Clamped multiplier from {mult:.2}x ({raw_fps:.1} fps) to clip cap {:.2}x ({:.1} fps)",
                        probe.smooth_max_multiplier, probe.smooth_max_fps
                    ));
                    probe.smooth_max_multiplier
                } else {
                    return Err(SmoothError::InvalidConfig(format!(
                        "Requested {mult:.2}x ({raw_fps:.1} fps) exceeds max allowed {:.2}x ({:.1} fps) for this {:.2} fps video",
                        probe.smooth_max_multiplier, probe.smooth_max_fps, probe.source_fps
                    )));
                }
            } else {
                mult
            };

            let out_fps = if clamped_mult <= 1.0 + 1e-9 {
                probe.source_fps
            } else {
                (probe.source_fps * clamped_mult).min(MAX_FPS_CAP)
            };
            (clamped_mult, out_fps, None)
        }
        OutputMode::SlowMotion => {
            let mult = settings.multiplier;
            if !mult.is_finite() || mult < 1.0 - 1e-6 {
                return Err(SmoothError::InvalidConfig(format!(
                    "Slow Motion multiplier must be >= 1.0x (got {mult:.2}x)"
                )));
            }
            let playback_fps = settings.slowmo_playback_fps;
            if !playback_fps.is_finite() || playback_fps <= 0.0 || playback_fps > MAX_FPS_CAP {
                return Err(SmoothError::InvalidConfig(format!(
                    "Slow Motion playback FPS must be between 1 and {MAX_FPS_CAP} (got {playback_fps})"
                )));
            }

            let clamped_mult = if mult > MAX_MULTIPLIER_CAP + 1e-9 {
                if clamp_to_cap {
                    was_clamped = true;
                    warnings.push(format!(
                        "Clamped Slow Motion multiplier from {mult:.2}x to {MAX_MULTIPLIER_CAP:.0}x"
                    ));
                    MAX_MULTIPLIER_CAP
                } else {
                    return Err(SmoothError::InvalidConfig(format!(
                        "Slow Motion multiplier {mult:.2}x exceeds hard cap {MAX_MULTIPLIER_CAP:.0}x"
                    )));
                }
            } else {
                mult.max(1.0)
            };

            let stretch = match settings.slowmo_audio {
                SlowMoAudio::Mute => None,
                SlowMoAudio::Stretch => {
                    if probe.has_audio {
                        Some(playback_fps / (probe.source_fps * clamped_mult))
                    } else {
                        None
                    }
                }
            };
            (clamped_mult, playback_fps, stretch)
        }
    };

    if effective_multiplier > 8.0 + 1e-6 {
        warnings.push(format!(
            "High interpolation ratio ({effective_multiplier:.2}x) may introduce artifacts on fast camera flicks"
        ));
    }
    if output_fps > 480.0 + 1e-6 {
        warnings.push(format!(
            "Output frame rate ({output_fps:.0} fps) exceeds 480 fps; playback or decoder limits may apply"
        ));
    }
    if settings.output_mode == OutputMode::SmoothFps && settings.preset == OutputPreset::Mp4H264 {
        let is_4k = probe.width.max(probe.height) >= 3840;
        if (is_4k && output_fps > 120.0 + 1e-6) || output_fps > 300.0 + 1e-6 {
            warnings.push(
                "H.264 NVENC level limits may reject this frame rate; consider switching to H.265/HEVC or Slow Motion".into(),
            );
        }
    }

    let expected_output_frames =
        expected_interpolated_frame_count(probe.estimated_frames, effective_multiplier);
    let output_duration_s = if expected_output_frames > 0 && output_fps > 0.0 {
        expected_output_frames as f64 / output_fps
    } else if probe.duration_s > 0.0 {
        probe.duration_s * (probe.source_fps * effective_multiplier / output_fps.max(1.0))
    } else {
        0.0
    };

    Ok(ResolvedSmoothPlan {
        effective_multiplier,
        output_fps,
        expected_output_frames,
        output_duration_s,
        audio_stretch_ratio,
        warnings,
        was_clamped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::probe_from_video_info;
    use std::path::PathBuf;
    use x1t_core::fps_types::VideoInfo;

    fn make_probe(
        fps: f64,
        width: u32,
        height: u32,
        frames: u64,
        has_audio: bool,
    ) -> SmoothVideoProbe {
        let info = VideoInfo {
            path: PathBuf::from("test.mp4"),
            codec: "h264".into(),
            width,
            height,
            avg_fps: fps,
            r_fps: fps,
            duration_s: frames as f64 / fps,
            timescale: 60000,
            nb_frames: Some(frames),
            has_audio,
            stream_count: if has_audio { 2 } else { 1 },
            audio_codec: has_audio.then(|| "aac".into()),
            bit_rate: None,
            audio_sample_rate: has_audio.then_some(48000),
            audio_channels: has_audio.then_some(2),
            format_name: Some("mp4".into()),
            color_primaries: None,
            color_transfer: None,
            color_space: None,
            color_range: None,
            pix_fmt: Some("yuv420p".into()),
            file_size_bytes: None,
        };
        probe_from_video_info(&info).unwrap()
    }

    #[test]
    fn smooth_fps_target_mode_and_h264_warning() {
        let probe = make_probe(60.0, 1920, 1080, 600, true);
        let settings = SmoothSettings {
            output_mode: OutputMode::SmoothFps,
            goal_mode: GoalMode::TargetFps,
            target_fps: 360.0,
            preset: OutputPreset::Mp4H264,
            ..Default::default()
        };
        let plan = resolve_and_validate(&probe, &settings, false).unwrap();
        assert!((plan.effective_multiplier - 6.0).abs() < 1e-6);
        assert!((plan.output_fps - 360.0).abs() < 1e-6);
        assert!(plan.warnings.iter().any(|w| w.contains("H.264")));
    }

    #[test]
    fn smooth_fps_rejects_above_cap_unless_batch_clamped() {
        let probe = make_probe(240.0, 1920, 1080, 2400, true);
        let settings = SmoothSettings {
            output_mode: OutputMode::SmoothFps,
            goal_mode: GoalMode::Multiplier,
            multiplier: 8.0,
            ..Default::default()
        };
        assert!(resolve_and_validate(&probe, &settings, false).is_err());

        let clamped = resolve_and_validate(&probe, &settings, true).unwrap();
        assert!(clamped.was_clamped);
        assert_eq!(clamped.effective_multiplier, 4.16);
    }

    #[test]
    fn slowmo_allows_16x_on_120fps_and_computes_audio_stretch_and_mute() {
        let probe = make_probe(120.0, 1920, 1080, 240, true);
        let settings = SmoothSettings {
            output_mode: OutputMode::SlowMotion,
            multiplier: 16.0,
            slowmo_playback_fps: 120.0,
            slowmo_audio: SlowMoAudio::Stretch,
            ..Default::default()
        };
        let plan = resolve_and_validate(&probe, &settings, false).unwrap();
        assert_eq!(plan.effective_multiplier, 16.0);
        assert_eq!(plan.output_fps, 120.0);
        assert!((plan.audio_stretch_ratio.unwrap() - (1.0 / 16.0)).abs() < 1e-6);

        let no_audio_probe = make_probe(60.0, 1920, 1080, 120, false);
        let no_audio_plan = resolve_and_validate(&no_audio_probe, &settings, false).unwrap();
        assert_eq!(no_audio_plan.audio_stretch_ratio, None);
    }
}
