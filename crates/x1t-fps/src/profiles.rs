//! Platform presets and deterministic pre-flight readiness scoring.

use std::path::Path;
use x1t_core::fps_types::{ScoreCheck, ScoreResponse, VideoInfo, DEFAULT_PROFILE_ID};

pub const BLOCKER_PENALTY: u32 = 40;
pub const WARNING_PENALTY: u32 = 12;
pub const RECOMMENDATION_PENALTY: u32 = 3;
pub const BLOCKER_SCORE_CAP: u32 = 40;
pub const CRITICAL_UNKNOWN_SCORE_CAP: u32 = 70;
pub const OPTIONAL_UNKNOWN_SCORE_CAP: u32 = 95;
pub const ISSUES_SCORE_MAX: u32 = 49;
pub const READY_SCORE_MIN: u32 = 85;

pub const REMEDIABLE_CHECK_IDS: &[&str] = &[
    "audio",
    "bitrate",
    "frame_rate",
    "video_codec",
    "frame_geometry",
];

#[derive(Debug, Clone)]
pub struct PlatformProfile {
    pub profile_id: &'static str,
    pub label_key: &'static str,
    pub short_name: &'static str,
    pub prefer_mp4: bool,
    pub video_codecs: &'static [&'static str],
    pub preferred_video_codecs: &'static [&'static str],
    pub min_dimension: Option<u32>,
    pub max_dimension: Option<u32>,
    pub dimension_severity: &'static str,
    pub min_aspect: Option<f64>,
    pub max_aspect: Option<f64>,
    pub preferred_aspect: Option<f64>,
    pub aspect_severity: &'static str,
    pub max_short_side: Option<u32>,
    pub min_fps: Option<f64>,
    pub max_fps: Option<f64>,
    pub preferred_min_fps: Option<f64>,
    pub fps_severity: &'static str,
    pub max_duration_s: Option<f64>,
    pub duration_note: &'static str,
    pub max_file_size_bytes: Option<u64>,
    pub audio_sample_rate: Option<u32>,
    pub audio_max_channels: Option<u32>,
    pub bitrate_warning_bps: Option<u64>,
    pub bitrate_evidence: &'static str,
    pub check_hdr: bool,
}

pub const GENERIC_PROFILE: PlatformProfile = PlatformProfile {
    profile_id: "generic",
    label_key: "profile_generic",
    short_name: "Basic",
    prefer_mp4: false,
    video_codecs: &["h264", "hevc", "vp8", "vp9", "av1"],
    preferred_video_codecs: &["h264"],
    min_dimension: None,
    max_dimension: None,
    dimension_severity: "warning",
    min_aspect: None,
    max_aspect: None,
    preferred_aspect: None,
    aspect_severity: "warning",
    max_short_side: None,
    min_fps: None,
    max_fps: None,
    preferred_min_fps: None,
    fps_severity: "warning",
    max_duration_s: None,
    duration_note: "",
    max_file_size_bytes: None,
    audio_sample_rate: Some(48_000),
    audio_max_channels: Some(2),
    bitrate_warning_bps: None,
    bitrate_evidence: "heuristic",
    check_hdr: true,
};

pub const TIKTOK_PROFILE: PlatformProfile = PlatformProfile {
    profile_id: "tiktok",
    label_key: "profile_tiktok",
    short_name: "TikTok",
    prefer_mp4: true,
    video_codecs: &["h264", "hevc", "vp8", "vp9"],
    preferred_video_codecs: &["h264"],
    min_dimension: Some(360),
    max_dimension: Some(4096),
    dimension_severity: "blocker",
    min_aspect: None,
    max_aspect: None,
    preferred_aspect: Some(9.0 / 16.0),
    aspect_severity: "warning",
    max_short_side: None,
    min_fps: Some(23.0),
    max_fps: Some(60.0),
    preferred_min_fps: None,
    fps_severity: "blocker",
    max_duration_s: Some(600.0),
    duration_note: "TikTok's API accepts up to 10 minutes; in-app limits depend on the creator.",
    max_file_size_bytes: Some(4 * 1024 * 1024 * 1024),
    audio_sample_rate: Some(48_000),
    audio_max_channels: Some(2),
    bitrate_warning_bps: Some(20_000_000),
    bitrate_evidence: "heuristic",
    check_hdr: true,
};

pub const INSTAGRAM_PROFILE: PlatformProfile = PlatformProfile {
    profile_id: "instagram",
    label_key: "profile_instagram",
    short_name: "Reels",
    prefer_mp4: true,
    video_codecs: &["h264", "hevc", "vp9", "av1"],
    preferred_video_codecs: &["h264", "hevc"],
    min_dimension: None,
    max_dimension: Some(1920),
    dimension_severity: "warning",
    min_aspect: Some(9.0 / 16.0),
    max_aspect: Some(1.91),
    preferred_aspect: Some(9.0 / 16.0),
    aspect_severity: "blocker",
    max_short_side: None,
    min_fps: Some(30.0),
    max_fps: Some(60.0),
    preferred_min_fps: Some(30.0),
    fps_severity: "warning",
    max_duration_s: Some(180.0),
    duration_note: "Reels over 3 minutes are not recommended to new audiences. 3 minutes is the practical Reels window.",
    max_file_size_bytes: None,
    audio_sample_rate: Some(48_000),
    audio_max_channels: Some(2),
    bitrate_warning_bps: Some(25_000_000),
    bitrate_evidence: "heuristic",
    check_hdr: true,
};

pub const YOUTUBE_PROFILE: PlatformProfile = PlatformProfile {
    profile_id: "youtube",
    label_key: "profile_youtube",
    short_name: "Shorts",
    prefer_mp4: true,
    video_codecs: &["h264", "hevc", "vp9", "av1"],
    preferred_video_codecs: &["h264"],
    min_dimension: None,
    max_dimension: None,
    dimension_severity: "warning",
    min_aspect: None,
    max_aspect: Some(1.0),
    preferred_aspect: None,
    aspect_severity: "warning",
    max_short_side: Some(1080),
    min_fps: Some(24.0),
    max_fps: Some(60.0),
    preferred_min_fps: Some(24.0),
    fps_severity: "warning",
    max_duration_s: Some(180.0),
    duration_note:
        "Square or vertical uploads longer than 3 minutes become regular videos, not Shorts.",
    max_file_size_bytes: None,
    audio_sample_rate: Some(48_000),
    audio_max_channels: Some(2),
    bitrate_warning_bps: None,
    bitrate_evidence: "recommended",
    check_hdr: true,
};

pub fn get_profile(profile_id: Option<&str>) -> &'static PlatformProfile {
    match profile_id.unwrap_or(DEFAULT_PROFILE_ID) {
        "tiktok" => &TIKTOK_PROFILE,
        "instagram" => &INSTAGRAM_PROFILE,
        "youtube" => &YOUTUBE_PROFILE,
        _ => &GENERIC_PROFILE,
    }
}

#[allow(clippy::too_many_arguments)]
fn mk_check(
    id: &str,
    label: &str,
    severity: &str,
    status: &str,
    detail: impl Into<String>,
    measured: impl Into<String>,
    recommendation: impl Into<String>,
    evidence: &str,
) -> ScoreCheck {
    ScoreCheck {
        id: id.into(),
        label: label.into(),
        status: status.into(),
        severity: severity.into(),
        detail: detail.into(),
        measured: measured.into(),
        recommendation: recommendation.into(),
        evidence: evidence.into(),
    }
}

fn path_suffix_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default()
}

fn container_check(info: &VideoInfo, profile: &PlatformProfile) -> ScoreCheck {
    let mut fmt = info
        .format_name
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if fmt == "unknown" || fmt == "none" {
        fmt.clear();
    }
    let suffix = path_suffix_lower(&info.path);
    let is_mp4 =
        fmt.contains("mp4") || (fmt.is_empty() && matches!(suffix.as_str(), ".mp4" | ".m4v"));
    let is_mov = fmt.contains("mov") || (fmt.is_empty() && suffix == ".mov");
    let measured = format!(
        "format={}, suffix={}",
        if fmt.is_empty() { "unknown" } else { &fmt },
        if suffix.is_empty() { "none" } else { &suffix }
    );
    if is_mp4 {
        return mk_check(
            "container",
            "Container",
            "blocker",
            "pass",
            "MP4 container.",
            measured,
            "",
            "documented",
        );
    }
    if is_mov {
        if profile.prefer_mp4 {
            return mk_check(
                "container",
                "Container",
                "recommendation",
                "warning",
                format!(
                    "MOV is accepted by {}, but MP4 is the documented recommendation.",
                    profile.short_name
                ),
                measured,
                "Export MP4 for the widest platform compatibility.",
                "documented",
            );
        }
        return mk_check(
            "container",
            "Container",
            "blocker",
            "pass",
            "MOV container.",
            measured,
            "",
            "documented",
        );
    }
    if fmt.is_empty() && matches!(suffix.as_str(), ".mp4" | ".mov" | ".m4v") {
        return mk_check(
            "container",
            "Container",
            "blocker",
            "pass",
            "MP4/MOV container extension.",
            measured,
            "",
            "documented",
        );
    }
    mk_check(
        "container",
        "Container",
        "blocker",
        "error",
        "Container is not MP4 or MOV.",
        measured,
        "Remux to MP4 (H.264 or HEVC) before uploading.",
        "documented",
    )
}

fn video_codec_check(info: &VideoInfo, profile: &PlatformProfile) -> ScoreCheck {
    let codec = info.codec.trim().to_ascii_lowercase();
    if codec.is_empty() || codec == "unknown" || codec == "none" {
        return mk_check(
            "video_codec",
            "Video codec",
            "blocker",
            "unknown",
            "Video codec could not be identified from probe data.",
            "",
            "Re-probe with FFmpeg/ffprobe or export H.264.",
            "",
        );
    }
    if !profile.video_codecs.contains(&codec.as_str()) {
        return mk_check(
            "video_codec",
            "Video codec",
            "blocker",
            "error",
            format!(
                "'{codec}' is not in {}'s documented codec list.",
                profile.short_name
            ),
            codec,
            "Export H.264 (or HEVC where supported).",
            if profile.profile_id != "generic" {
                "documented"
            } else {
                "heuristic"
            },
        );
    }
    if !profile.preferred_video_codecs.is_empty()
        && !profile.preferred_video_codecs.contains(&codec.as_str())
    {
        return mk_check(
            "video_codec",
            "Video codec",
            "recommendation",
            "warning",
            format!("'{codec}' is accepted, but H.264 has the widest compatibility."),
            codec,
            "Use H.264 High Profile for the safest upload.",
            "recommended",
        );
    }
    mk_check(
        "video_codec",
        "Video codec",
        "blocker",
        "pass",
        format!("'{codec}' is supported."),
        codec,
        "",
        "documented",
    )
}

fn frame_geometry_check(info: &VideoInfo, profile: &PlatformProfile) -> Option<ScoreCheck> {
    if profile.min_dimension.is_none()
        && profile.max_dimension.is_none()
        && profile.min_aspect.is_none()
        && profile.max_aspect.is_none()
        && profile.preferred_aspect.is_none()
        && profile.max_short_side.is_none()
    {
        return None;
    }
    let (width, height) = (info.width, info.height);
    if width == 0 || height == 0 {
        return Some(mk_check(
            "frame_geometry",
            "Resolution / aspect ratio",
            "warning",
            "unknown",
            "Resolution is unavailable, so aspect-ratio and dimension checks cannot run.",
            "",
            "Re-probe the file with ffprobe.",
            "",
        ));
    }

    let short_side = width.min(height);
    let long_side = width.max(height);
    let aspect = f64::from(width) / f64::from(height);
    let mut problems = Vec::new();
    let mut blockers = Vec::new();
    let mut recommendations = Vec::new();

    if let Some(min_dim) = profile.min_dimension {
        if short_side < min_dim {
            blockers.push(format!("short side {short_side}px is below {min_dim}px"));
        }
    }
    if let Some(max_dim) = profile.max_dimension {
        if long_side > max_dim {
            let msg = format!("long side {long_side}px exceeds {max_dim}px");
            if profile.dimension_severity == "blocker" {
                blockers.push(msg);
            } else {
                problems.push(msg);
            }
        }
    }
    if let Some(min_asp) = profile.min_aspect {
        if aspect < min_asp - 1e-6 {
            let msg = format!("aspect {aspect:.2}:1 is wider than the supported range");
            if profile.aspect_severity == "blocker" {
                blockers.push(msg);
            } else {
                problems.push(msg);
            }
        }
    }
    if let Some(max_asp) = profile.max_aspect {
        if aspect > max_asp + 1e-6 {
            let msg = format!("aspect {aspect:.2}:1 is outside the supported range");
            if profile.aspect_severity == "blocker" {
                blockers.push(msg);
            } else {
                problems.push(msg);
            }
        }
    }
    if let Some(pref_asp) = profile.preferred_aspect {
        if (aspect - pref_asp).abs() / pref_asp > 0.02 {
            problems.push(format!("aspect {aspect:.2}:1 is not the recommended 9:16"));
        }
    }
    if let Some(max_short) = profile.max_short_side {
        if short_side > max_short {
            problems.push(format!(
                "short side {short_side}px exceeds the documented {max_short}px upload size"
            ));
            recommendations.push("Export at 1080x1920 (or 1080x1080) for Shorts.");
        }
    }

    let measured = format!("{width}x{height} ({aspect:.2}:1)");
    if !blockers.is_empty() {
        let mut combined = blockers;
        combined.extend(problems);
        return Some(mk_check(
            "frame_geometry",
            "Resolution / aspect ratio",
            "blocker",
            "error",
            combined.join("; "),
            measured,
            "Resize/crop to a supported vertical frame before uploading.",
            "documented",
        ));
    }
    if !problems.is_empty() {
        let rec = recommendations
            .first()
            .copied()
            .unwrap_or("1080x1920 (9:16) is the safest vertical frame.");
        return Some(mk_check(
            "frame_geometry",
            "Resolution / aspect ratio",
            "warning",
            "warning",
            problems.join("; "),
            measured,
            rec,
            if profile.profile_id == "youtube" {
                "recommended"
            } else {
                "heuristic"
            },
        ));
    }
    Some(mk_check(
        "frame_geometry",
        "Resolution / aspect ratio",
        "warning",
        "pass",
        "Resolution and aspect ratio are suitable.",
        measured,
        "",
        "documented",
    ))
}

fn frame_rate_check(info: &VideoInfo, profile: &PlatformProfile) -> Option<ScoreCheck> {
    if profile.min_fps.is_none() && profile.max_fps.is_none() {
        return None;
    }
    let fps = info.fps();
    if fps <= 0.0 {
        return Some(mk_check(
            "frame_rate",
            "Frame rate",
            "warning",
            "unknown",
            "Frame rate is unavailable.",
            "",
            "Re-probe with ffprobe or export a constant frame rate.",
            "",
        ));
    }
    let measured = format!("{fps:.3} fps");
    let out_of_range = profile.min_fps.is_some_and(|min_f| fps < min_f)
        || profile.max_fps.is_some_and(|max_f| fps > max_f);
    let below_preferred = profile.preferred_min_fps.is_some_and(|pref| fps < pref);
    let mut problems = Vec::new();
    if out_of_range {
        problems.push(format!(
            "{fps:.2} fps is outside {}-{} fps",
            profile.min_fps.unwrap_or(0.0),
            profile.max_fps.unwrap_or(0.0)
        ));
    } else if below_preferred {
        problems.push(format!(
            "{fps:.2} fps is below the recommended {} fps",
            profile.preferred_min_fps.unwrap_or(0.0)
        ));
    }
    if info.is_vfr() {
        problems.push("variable frame rate detected".into());
    }

    if out_of_range && profile.fps_severity == "blocker" {
        return Some(mk_check(
            "frame_rate",
            "Frame rate",
            "blocker",
            "error",
            problems.join("; "),
            measured,
            "Export a constant 30 or 60 fps file.",
            "documented",
        ));
    }
    if !problems.is_empty() {
        return Some(mk_check(
            "frame_rate",
            "Frame rate",
            "warning",
            "warning",
            problems.join("; "),
            measured,
            "Use a constant 30 or 60 fps export for predictable playback.",
            if out_of_range {
                "documented"
            } else {
                "heuristic"
            },
        ));
    }
    Some(mk_check(
        "frame_rate",
        "Frame rate",
        "warning",
        "pass",
        "Frame rate is suitable.",
        measured,
        "",
        "documented",
    ))
}

fn duration_check(info: &VideoInfo, profile: &PlatformProfile) -> Option<ScoreCheck> {
    let limit = profile.max_duration_s?;
    if info.duration_s <= 0.0 {
        return Some(mk_check(
            "duration",
            "Duration",
            "warning",
            "unknown",
            "Duration is unavailable.",
            "",
            "Re-probe with ffprobe.",
            "",
        ));
    }
    let measured = format!("{:.1} s", info.duration_s);
    if info.duration_s > limit {
        return Some(mk_check(
            "duration",
            "Duration",
            "warning",
            "warning",
            format!(
                "{:.1}s exceeds the {limit}s window. {}",
                info.duration_s, profile.duration_note
            ),
            measured,
            "Trim the clip or accept that it will be treated as long-form.",
            "documented",
        ));
    }
    Some(mk_check(
        "duration",
        "Duration",
        "warning",
        "pass",
        format!("Within the {limit}s window."),
        measured,
        "",
        "documented",
    ))
}

fn file_size_check(
    info: &VideoInfo,
    profile: &PlatformProfile,
    file_size_bytes: Option<u64>,
) -> Option<ScoreCheck> {
    let max_bytes = profile.max_file_size_bytes?;
    let size = file_size_bytes
        .or(info.file_size_bytes)
        .or_else(|| std::fs::metadata(&info.path).ok().map(|m| m.len()));
    let Some(size) = size else {
        return Some(mk_check(
            "file_size",
            "File size",
            "warning",
            "unknown",
            "File size is unavailable.",
            "",
            "Check the file on disk before uploading.",
            "",
        ));
    };
    let gib = size as f64 / 1_073_741_824.0;
    let measured = format!("{gib:.2} GiB");
    if size > max_bytes {
        return Some(mk_check(
            "file_size",
            "File size",
            "blocker",
            "error",
            format!("{gib:.2} GiB exceeds the documented 4 GiB limit."),
            measured,
            "Compress or split the file before uploading.",
            "documented",
        ));
    }
    Some(mk_check(
        "file_size",
        "File size",
        "blocker",
        "pass",
        "Within the documented size limit.",
        measured,
        "",
        "documented",
    ))
}

fn audio_check(info: &VideoInfo, profile: &PlatformProfile) -> ScoreCheck {
    if !info.has_audio {
        return mk_check(
            "audio",
            "Audio",
            "warning",
            "pass",
            "No audio track; silence is accepted.",
            "",
            "",
            "documented",
        );
    }
    let codec = info
        .audio_codec
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let sample_rate = info.audio_sample_rate;
    let channels = info.audio_channels;
    let mut measured_parts = vec![if codec.is_empty() {
        "unknown codec".to_string()
    } else {
        codec.clone()
    }];
    if let Some(sr) = sample_rate {
        measured_parts.push(format!("{sr} Hz"));
    }
    if let Some(ch) = channels {
        measured_parts.push(format!("{ch} ch"));
    }
    let measured = measured_parts.join(", ");

    let mut problems = Vec::new();
    if codec.is_empty() || codec == "unknown" {
        problems.push("audio codec could not be identified".to_string());
    } else if codec != "aac" && codec != "mp4a" {
        problems.push(format!("'{codec}' is not AAC-LC"));
    }
    if let (Some(sr), Some(target_sr)) = (sample_rate, profile.audio_sample_rate) {
        if sr != target_sr {
            problems.push(format!("{sr} Hz is not {target_sr} Hz"));
        }
    }
    if let (Some(ch), Some(max_ch)) = (channels, profile.audio_max_channels) {
        if ch > max_ch {
            problems.push(format!("{ch} channels exceeds {max_ch}"));
        }
    }

    let mut unknown_parts = Vec::new();
    if sample_rate.is_none() {
        unknown_parts.push("sample rate");
    }
    if channels.is_none() {
        unknown_parts.push("channel count");
    }

    if !problems.is_empty() {
        return mk_check(
            "audio",
            "Audio",
            "warning",
            "warning",
            problems.join("; "),
            measured,
            "AAC-LC, 48 kHz, mono or stereo.",
            "recommended",
        );
    }
    if !unknown_parts.is_empty() {
        return mk_check(
            "audio",
            "Audio",
            "warning",
            "unknown",
            format!(
                "AAC audio detected, but {} could not be verified.",
                unknown_parts.join(" and ")
            ),
            measured,
            "Re-probe with ffprobe to confirm 48 kHz stereo.",
            "",
        );
    }
    mk_check(
        "audio",
        "Audio",
        "warning",
        "pass",
        "AAC-LC at the recommended sample rate and channel count.",
        measured,
        "",
        "recommended",
    )
}

fn bitrate_check(info: &VideoInfo, profile: &PlatformProfile) -> Option<ScoreCheck> {
    let threshold = profile.bitrate_warning_bps?;
    let Some(br) = info.bit_rate else {
        return Some(mk_check(
            "bitrate",
            "Bitrate",
            "warning",
            "unknown",
            "Bitrate is unavailable, so the profile warning cannot be evaluated.",
            "",
            "Re-probe with ffprobe.",
            profile.bitrate_evidence,
        ));
    };
    let mbps = br as f64 / 1_000_000.0;
    let measured = format!("{mbps:.1} Mbps");
    let thresh_mbps = threshold / 1_000_000;
    if br > threshold {
        return Some(mk_check(
            "bitrate",
            "Bitrate",
            "warning",
            "warning",
            format!(
                "{mbps:.1} Mbps exceeds this profile's {thresh_mbps} Mbps heuristic warning threshold. \
                 This is not a published platform cap."
            ),
            measured,
            "Consider 12-18 Mbps for 1080p short-form exports.",
            profile.bitrate_evidence,
        ));
    }
    Some(mk_check(
        "bitrate",
        "Bitrate",
        "warning",
        "pass",
        format!("Within this profile's {thresh_mbps} Mbps heuristic warning threshold."),
        measured,
        "",
        profile.bitrate_evidence,
    ))
}

fn hdr_check(info: &VideoInfo, profile: &PlatformProfile) -> Option<ScoreCheck> {
    if !profile.check_hdr {
        return None;
    }
    let transfer = info
        .color_transfer
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let primaries = info
        .color_primaries
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let matrix = info
        .color_space
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    let measured = format!(
        "transfer={}, primaries={}, matrix={}",
        if transfer.is_empty() {
            "unknown"
        } else {
            &transfer
        },
        if primaries.is_empty() {
            "unknown"
        } else {
            &primaries
        },
        if matrix.is_empty() {
            "unknown"
        } else {
            &matrix
        },
    );

    if transfer.is_empty() && primaries.is_empty() && matrix.is_empty() {
        return Some(mk_check(
            "hdr_color",
            "Color / HDR",
            "recommendation",
            "unknown",
            "Color metadata is not tagged, so HDR status cannot be verified.",
            "",
            "Tag color metadata at export; keep any HDR signaling intact.",
            "",
        ));
    }

    let is_hdr = matches!(
        transfer.as_str(),
        "smpte2084" | "arib-std-b67" | "pq" | "hlg"
    ) || primaries == "bt2020"
        || matrix.starts_with("bt2020");
    if is_hdr {
        return Some(mk_check(
            "hdr_color",
            "Color / HDR",
            "warning",
            "warning",
            "HDR/BT.2020 source detected. Platform profiles target SDR guidance and do not convert HDR.",
            measured,
            "Keep the HDR/BT.2020 metadata intact; do not force Rec.709 or strip color tags.",
            "recommended",
        ));
    }
    if matches!(transfer.as_str(), "bt709" | "iec61966-2-1") || primaries == "bt709" {
        return Some(mk_check(
            "hdr_color",
            "Color / HDR",
            "recommendation",
            "pass",
            "SDR Rec.709 color metadata.",
            measured,
            "",
            "recommended",
        ));
    }
    Some(mk_check(
        "hdr_color",
        "Color / HDR",
        "recommendation",
        "unknown",
        "Color metadata is present but HDR status could not be verified.",
        measured,
        "Review the tags before uploading; keep them unchanged if HDR.",
        "",
    ))
}

fn severity_penalty(severity: &str) -> u32 {
    match severity {
        "blocker" => BLOCKER_PENALTY,
        "warning" => WARNING_PENALTY,
        _ => RECOMMENDATION_PENALTY,
    }
}

fn score_checks(checks: &[ScoreCheck]) -> (u32, &'static str) {
    let mut penalty = 0u32;
    let mut has_blocker = false;
    let mut has_warning = false;
    let mut has_critical_unknown = false;
    let mut has_optional_unknown = false;

    for check in checks {
        match check.status.as_str() {
            "error" => {
                penalty += severity_penalty(&check.severity);
                if check.severity == "blocker" {
                    has_blocker = true;
                }
            }
            "warning" => {
                penalty += severity_penalty(&check.severity);
                if check.severity == "blocker" || check.severity == "warning" {
                    has_warning = true;
                }
            }
            "unknown" => {
                if check.severity == "blocker" || check.severity == "warning" {
                    has_critical_unknown = true;
                } else {
                    has_optional_unknown = true;
                }
            }
            _ => {}
        }
    }

    let mut score = 100u32.saturating_sub(penalty);
    if has_blocker {
        score = score.min(BLOCKER_SCORE_CAP);
    }
    if has_critical_unknown {
        score = score.min(CRITICAL_UNKNOWN_SCORE_CAP);
    } else if has_optional_unknown {
        score = score.min(OPTIONAL_UNKNOWN_SCORE_CAP);
    }

    let status = if has_blocker || score <= ISSUES_SCORE_MAX {
        "issues"
    } else if has_warning || has_critical_unknown || score < READY_SCORE_MIN {
        "review"
    } else {
        "ready"
    };
    (score, status)
}

pub fn evaluate_readiness(
    info: Option<&VideoInfo>,
    profile_id: Option<&str>,
    file_size_bytes: Option<u64>,
) -> ScoreResponse {
    let profile = get_profile(profile_id);
    let Some(info) = info else {
        return ScoreResponse {
            ok: true,
            command: "score".into(),
            profile: profile.profile_id.into(),
            status: "unknown".into(),
            score: 0,
            checks: vec![mk_check(
                "probe",
                "Probe",
                "blocker",
                "unknown",
                "No probe data is available for this file.",
                "",
                "Wait for probing to finish, then review the result.",
                "",
            )],
        };
    };

    let mut checks = Vec::new();
    checks.push(container_check(info, profile));
    checks.push(video_codec_check(info, profile));
    if let Some(c) = frame_geometry_check(info, profile) {
        checks.push(c);
    }
    if let Some(c) = frame_rate_check(info, profile) {
        checks.push(c);
    }
    if let Some(c) = duration_check(info, profile) {
        checks.push(c);
    }
    if let Some(c) = file_size_check(info, profile, file_size_bytes) {
        checks.push(c);
    }
    checks.push(audio_check(info, profile));
    if let Some(c) = bitrate_check(info, profile) {
        checks.push(c);
    }
    if let Some(c) = hdr_check(info, profile) {
        checks.push(c);
    }

    let (score, status) = score_checks(&checks);
    ScoreResponse {
        ok: true,
        command: "score".into(),
        profile: profile.profile_id.into(),
        status: status.into(),
        score,
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_tiktok_ready() -> VideoInfo {
        VideoInfo {
            path: PathBuf::from("clip.mp4"),
            codec: "h264".into(),
            width: 1080,
            height: 1920,
            avg_fps: 60.0,
            r_fps: 60.0,
            duration_s: 15.0,
            timescale: 60000,
            nb_frames: Some(900),
            has_audio: true,
            stream_count: 2,
            audio_codec: Some("aac".into()),
            bit_rate: Some(12_000_000),
            audio_sample_rate: Some(48000),
            audio_channels: Some(2),
            format_name: Some("mov,mp4,m4a".into()),
            color_primaries: Some("bt709".into()),
            color_transfer: Some("bt709".into()),
            color_space: Some("bt709".into()),
            color_range: Some("tv".into()),
            pix_fmt: Some("yuv420p".into()),
            file_size_bytes: Some(22_500_000),
        }
    }

    #[test]
    fn ready_tiktok_clip_scores_100() {
        let info = sample_tiktok_ready();
        let resp = evaluate_readiness(Some(&info), Some("tiktok"), None);
        assert_eq!(resp.score, 100);
        assert_eq!(resp.status, "ready");
        assert_eq!(resp.profile, "tiktok");
    }

    #[test]
    fn av1_on_tiktok_is_blocker() {
        let mut info = sample_tiktok_ready();
        info.codec = "av1".into();
        let resp = evaluate_readiness(Some(&info), Some("tiktok"), None);
        assert!(resp.score <= BLOCKER_SCORE_CAP);
        assert_eq!(resp.status, "issues");
    }
}
