use serde::{Deserialize, Serialize};

/// Configuration for the X1T-Blur interpolation and motion-blur pipeline.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlurSettings {
    pub engine: String,
    pub runtime_dir: String,
    pub blur: bool,
    pub blur_amount: f64,
    pub blur_output_fps: u32,
    pub blur_weighting: String,
    pub blur_weighting_gaussian_std_dev: f64,
    pub blur_weighting_gaussian_mean: f64,
    pub blur_weighting_gaussian_bound: [f64; 2],
    pub blur_gamma: f64,
    pub interpolate: bool,
    pub interpolated_fps: String,
    pub interpolation_method: String,
    pub pre_interpolate: bool,
    pub pre_interpolated_fps: String,
    pub svp_interpolation_preset: String,
    pub svp_interpolation_algorithm: i32,
    pub interpolation_blocksize: i32,
    pub interpolation_mask_area: i32,
    pub gpu_interpolation: bool,
    pub rife_gpu_index: i32,
    pub rife_model: String,
    pub rife_backend: String,
    pub rife_model_variant: String,
    pub rife_fp16: bool,
    pub rife_ensemble: bool,
    pub rife_scale: f32,
    pub rife_num_streams: u8,
    pub scene_detect: bool,
    pub sc_threshold: f32,
    pub deduplicate: bool,
    pub deduplicate_range: i32,
    pub deduplicate_threshold: f64,
    pub deduplicate_method: String,
    pub timescale: bool,
    pub input_timescale: f64,
    pub output_timescale: f64,
    pub output_timescale_audio_pitch: bool,
    pub filters: bool,
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub gpu_decoding: bool,
    pub gpu_type: String,
    pub codec: String,
    pub quality: u32,
    pub encode_profile: String,
    pub custom_ffmpeg_filters: String,
    pub output_dir: String,
    pub output_suffix: String,
    pub svfi_dir: String,
    pub svfi_algo: String,
    pub svfi_model: String,
}

impl Default for BlurSettings {
    fn default() -> Self {
        Self {
            engine: "auto".to_string(),
            runtime_dir: String::new(),
            blur: true,
            blur_amount: 1.0,
            blur_output_fps: 60,
            blur_weighting: "equal".to_string(),
            blur_weighting_gaussian_std_dev: 2.0,
            blur_weighting_gaussian_mean: 2.0,
            blur_weighting_gaussian_bound: [0.0, 2.0],
            blur_gamma: 1.0,
            interpolate: true,
            interpolated_fps: "5x".to_string(),
            interpolation_method: "svp".to_string(),
            pre_interpolate: false,
            pre_interpolated_fps: "2x".to_string(),
            svp_interpolation_preset: "weak".to_string(),
            svp_interpolation_algorithm: 13,
            interpolation_blocksize: 8,
            interpolation_mask_area: 50,
            gpu_interpolation: true,
            rife_gpu_index: 0,
            rife_model: String::new(),
            rife_backend: "auto".to_string(),
            rife_model_variant: "rife-v4.25-lite".to_string(),
            rife_fp16: true,
            rife_ensemble: false,
            rife_scale: 0.5,
            rife_num_streams: 2,
            scene_detect: true,
            sc_threshold: 0.15,
            deduplicate: false,
            deduplicate_range: 1,
            deduplicate_threshold: 0.001,
            deduplicate_method: "rife".to_string(),
            timescale: false,
            input_timescale: 1.0,
            output_timescale: 1.0,
            output_timescale_audio_pitch: false,
            filters: false,
            brightness: 1.0,
            contrast: 1.0,
            saturation: 1.0,
            gpu_decoding: false,
            gpu_type: "cpu".to_string(),
            codec: "h264".to_string(),
            quality: 18,
            encode_profile: "balanced".to_string(),
            custom_ffmpeg_filters: String::new(),
            output_dir: String::new(),
            output_suffix: "_x1tblur".to_string(),
            svfi_dir: String::new(),
            svfi_algo: "rife".to_string(),
            svfi_model: "official_4.26".to_string(),
        }
    }
}

/// GPU adapter metadata exposed to UI/backend selectors.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BlurGpuInfo {
    pub index: i32,
    pub name: String,
}

/// Dedicated ONNX flow-scale variant (optical flow at 0.5x vs 1.0x with full-res warping).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScaleVariant {
    Scale05,
    Scale10,
}

impl ScaleVariant {
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Scale05 => "scale05",
            Self::Scale10 => "scale10",
        }
    }
}

/// Resolve the dedicated ONNX scale variant.
/// Under Auto (`rife_scale <= 0.0`), select `Scale10` for <= 1080p (landscape or portrait) and `Scale05` for >= 1440p.
pub fn resolve_scale_variant(rife_scale: f32, width: u32, height: u32) -> ScaleVariant {
    if rife_scale <= 0.0 {
        if width.max(height) >= 2560 || width.min(height) >= 1440 {
            ScaleVariant::Scale05
        } else {
            ScaleVariant::Scale10
        }
    } else if rife_scale <= 0.75 {
        ScaleVariant::Scale05
    } else {
        ScaleVariant::Scale10
    }
}

/// Parse `"5x"` multipliers or numeric target FPS strings into an absolute FPS value.
pub fn parse_target_fps_setting(raw: &str, src_fps: f64) -> f64 {
    let trimmed = raw.trim();
    if let Some(mult_str) = trimmed
        .strip_suffix('x')
        .or_else(|| trimmed.strip_suffix('X'))
    {
        if let Ok(mult) = mult_str.trim().parse::<f64>() {
            if mult > 0.0 {
                return (src_fps * mult).max(1.0);
            }
        }
    }
    if let Ok(val) = trimmed.parse::<f64>() {
        if val > 0.0 {
            return val;
        }
    }
    (src_fps * 5.0).max(60.0)
}

/// Resolve the active RIFE execution backend from preference, GPU name, and available backends.
pub fn resolve_rife_backend(
    requested: &str,
    gpu_name: Option<&str>,
    available_backends: &[String],
) -> String {
    let req = requested.trim().to_ascii_lowercase();
    let has = |b: &str| available_backends.iter().any(|x| x == b);

    match req.as_str() {
        "trt" | "ort_dml" | "ov_gpu" | "ncnn_vk" => {
            if has(&req) {
                req
            } else {
                "ncnn_vk".to_string()
            }
        }
        _ => {
            let gpu = gpu_name.unwrap_or("").to_ascii_lowercase();
            if gpu.contains("nvidia") && gpu.contains("rtx") {
                if has("trt") {
                    "trt".to_string()
                } else if has("ort_dml") {
                    "ort_dml".to_string()
                } else {
                    "ncnn_vk".to_string()
                }
            } else if gpu.contains("amd")
                || gpu.contains("radeon")
                || (gpu.contains("nvidia") && gpu.contains("gtx"))
            {
                if has("ort_dml") {
                    "ort_dml".to_string()
                } else {
                    "ncnn_vk".to_string()
                }
            } else if gpu.contains("intel") {
                if has("ov_gpu") {
                    "ov_gpu".to_string()
                } else if has("ort_dml") {
                    "ort_dml".to_string()
                } else {
                    "ncnn_vk".to_string()
                }
            } else {
                "ncnn_vk".to_string()
            }
        }
    }
}

/// Build FFmpeg video encoder CLI flags for the selected hardware vendor, codec, quality, and profile.
pub fn build_encoder_args(
    gpu_type: &str,
    codec: &str,
    quality: u32,
    encode_profile: &str,
) -> Vec<String> {
    let q = quality.clamp(1, 51).to_string();
    let gpu = gpu_type.trim().to_ascii_lowercase();
    let c = codec.trim().to_ascii_lowercase();
    let profile = encode_profile.trim().to_ascii_lowercase();

    match (gpu.as_str(), c.as_str()) {
        ("nvidia", "h264" | "hevc" | "av1") => {
            let encoder = match c.as_str() {
                "h264" => "h264_nvenc",
                "hevc" => "hevc_nvenc",
                _ => "av1_nvenc",
            };
            let preset = match profile.as_str() {
                "fast" => "p3",
                "quality" => "p6",
                _ => "p4",
            };
            vec![
                "-c:v".into(),
                encoder.into(),
                "-preset".into(),
                preset.into(),
                "-tune".into(),
                "hq".into(),
                "-rc".into(),
                "vbr".into(),
                "-cq".into(),
                q,
                "-b:v".into(),
                "0".into(),
                "-spatial-aq".into(),
                "1".into(),
                "-multipass".into(),
                "qres".into(),
            ]
        }
        ("amd", "h264" | "hevc" | "av1") => {
            let encoder = match c.as_str() {
                "h264" => "h264_amf",
                "hevc" => "hevc_amf",
                _ => "av1_amf",
            };
            let qual = match profile.as_str() {
                "fast" => "speed",
                "quality" => "quality",
                _ => "balanced",
            };
            let mut args = vec![
                "-c:v".into(),
                encoder.into(),
                "-usage".into(),
                "transcoding".into(),
                "-quality".into(),
                qual.into(),
                "-rc".into(),
                "cqp".into(),
                "-qp_i".into(),
                q.clone(),
                "-qp_p".into(),
                q.clone(),
            ];
            if c == "h264" {
                args.push("-qp_b".into());
                args.push(q);
            }
            args
        }
        ("intel", "h264" | "hevc" | "av1") => {
            let encoder = match c.as_str() {
                "h264" => "h264_qsv",
                "hevc" => "hevc_qsv",
                _ => "av1_qsv",
            };
            let preset = match profile.as_str() {
                "fast" => "veryfast",
                "quality" => "slow",
                _ => "medium",
            };
            vec![
                "-c:v".into(),
                encoder.into(),
                "-preset".into(),
                preset.into(),
                "-global_quality".into(),
                q,
            ]
        }
        (_, "av1") => vec![
            "-c:v".into(),
            "libaom-av1".into(),
            "-cpu-used".into(),
            "4".into(),
            "-crf".into(),
            q,
        ],
        (_, "vp9") => vec![
            "-c:v".into(),
            "libvpx-vp9".into(),
            "-deadline".into(),
            "good".into(),
            "-crf".into(),
            q,
            "-b:v".into(),
            "0".into(),
        ],
        _ => {
            let encoder = if c == "hevc" { "libx265" } else { "libx264" };
            let preset = match profile.as_str() {
                "fast" => "veryfast",
                _ => "medium",
            };
            vec![
                "-c:v".into(),
                encoder.into(),
                "-preset".into(),
                preset.into(),
                "-crf".into(),
                q,
            ]
        }
    }
}

/// Build an FFmpeg `-af` filter string for timescale adjustment with optional pitch shift.
pub fn build_audio_timescale_filter(
    total_scale: f64,
    adjust_pitch: bool,
    sample_rate: u32,
) -> Option<String> {
    if !total_scale.is_finite() || total_scale <= 0.0 || (total_scale - 1.0).abs() < 1e-6 {
        return None;
    }
    if adjust_pitch {
        let sr = sample_rate.max(8000);
        let scaled = ((sr as f64) * total_scale).round().max(1000.0) as u32;
        return Some(format!("asetrate={scaled},aresample={sr}"));
    }

    let mut remaining = total_scale;
    let mut stages = Vec::new();
    while remaining >= 2.0 - 1e-6 {
        stages.push("atempo=2.0".to_string());
        remaining /= 2.0;
    }
    while remaining <= 0.5 + 1e-6 {
        stages.push("atempo=0.5".to_string());
        remaining /= 0.5;
    }
    if (remaining - 1.0).abs() >= 1e-4 {
        stages.push(format!("atempo={remaining:.6}"));
    }
    if stages.is_empty() {
        None
    } else {
        Some(stages.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_variant_auto_selects_scale10_for_1080p_and_scale05_for_1440p_plus() {
        assert_eq!(
            resolve_scale_variant(0.0, 1920, 1080),
            ScaleVariant::Scale10
        );
        assert_eq!(
            resolve_scale_variant(0.0, 1080, 1920),
            ScaleVariant::Scale10
        );
        assert_eq!(resolve_scale_variant(0.0, 1280, 720), ScaleVariant::Scale10);
        assert_eq!(
            resolve_scale_variant(0.0, 2560, 1440),
            ScaleVariant::Scale05
        );
        assert_eq!(
            resolve_scale_variant(0.0, 1440, 2560),
            ScaleVariant::Scale05
        );
        assert_eq!(
            resolve_scale_variant(0.0, 3840, 2160),
            ScaleVariant::Scale05
        );
        assert_eq!(
            resolve_scale_variant(0.5, 1920, 1080),
            ScaleVariant::Scale05
        );
        assert_eq!(
            resolve_scale_variant(1.0, 3840, 2160),
            ScaleVariant::Scale10
        );
    }
}
