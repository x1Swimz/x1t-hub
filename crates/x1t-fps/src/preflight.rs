//! Smart pre-flight: audio normalization, bitrate capping, VFR->CFR, codec & resolution remediation.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use x1t_core::fps_types::VideoInfo;
use x1t_core::{Result, X1tError};

use crate::ffmpeg::{run_ffmpeg_capture, run_ffmpeg_streaming, FFmpegPaths};
use crate::profiles::PlatformProfile;

pub const TARGET_AUDIO_CODEC: &str = "aac";
pub const TARGET_SAMPLE_RATE: u32 = 48000;
pub const TARGET_CHANNELS: u32 = 2;
pub const TARGET_AUDIO_BITRATE: &str = "192k";

pub const BITRATE_TRIGGER_BPS: u64 = 25_000_000;
pub const BITRATE_TARGET_MBPS: u32 = 16;
pub const BITRATE_TARGET_MBPS_MIN: u32 = 1;
pub const BITRATE_TARGET_MBPS_MAX: u32 = 24;

pub const HW_ENCODERS: &[&str] = &["h264_nvenc", "h264_amf", "h264_qsv"];
pub const SOFTWARE_ENCODER: &str = "libx264";
pub const HW_DECODER: &str = "d3d11va";

const OWNER_TOOL: &str = "fps-patcher-studio";
const OWNER_SUFFIX: &str = ".preflight-owner.json";
const STALE_AGE_S: f64 = 24.0 * 3600.0;

static PREFLIGHT_GPU_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightPlan {
    pub normalize_audio: bool,
    pub cap_bitrate: bool,
    pub fix_vfr: bool,
    pub transcode_codec: bool,
    pub scale_width: Option<u32>,
    pub scale_height: Option<u32>,
    /// Write the pre-flight copy as `.mp4` (QuickTime `.mov` sound descriptions break the Zilem parser).
    pub force_mp4: bool,
}

impl PreflightPlan {
    pub fn needs_video_encode(&self) -> bool {
        self.cap_bitrate
            || self.fix_vfr
            || self.transcode_codec
            || self.scale_width.is_some()
            || self.scale_height.is_some()
    }

    pub fn needed(&self) -> bool {
        self.normalize_audio || self.force_mp4 || self.needs_video_encode()
    }
}

pub fn needs_audio_normalize(info: &VideoInfo) -> bool {
    if !info.has_audio {
        return false;
    }
    let codec = info
        .audio_codec
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    if codec != "aac" && codec != "mp4a" {
        return true;
    }
    if info
        .audio_sample_rate
        .is_some_and(|sr| sr != TARGET_SAMPLE_RATE)
    {
        return true;
    }
    info.audio_channels.is_some_and(|ch| ch != TARGET_CHANNELS)
}

pub fn target_bitrate_bps(target_mbps: u32) -> u64 {
    let clamped = target_mbps.clamp(BITRATE_TARGET_MBPS_MIN, BITRATE_TARGET_MBPS_MAX);
    u64::from(clamped) * 1_000_000
}

pub fn needs_bitrate_cap(info: &VideoInfo, target_bps: u64) -> bool {
    info.bit_rate.is_some_and(|br| br > target_bps)
}

pub fn resolution_target(
    info: &VideoInfo,
    profile: Option<&PlatformProfile>,
) -> (Option<u32>, Option<u32>) {
    let Some(prof) = profile else {
        return (None, None);
    };
    if info.width == 0 || info.height == 0 {
        return (None, None);
    }
    let (width, height) = (info.width, info.height);
    let mut target_w = width;
    let mut target_h = height;
    let mut capped = false;
    if let Some(max_dim) = prof.max_dimension {
        if width.max(height) > max_dim {
            target_w = target_w.min(max_dim);
            target_h = target_h.min(max_dim);
            capped = true;
        }
    }
    if let Some(max_short) = prof.max_short_side {
        if width.min(height) > max_short {
            if width >= height {
                target_h = target_h.min(max_short);
            } else {
                target_w = target_w.min(max_short);
            }
            capped = true;
        }
    }
    if capped {
        (Some(target_w), Some(target_h))
    } else {
        (None, None)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn make_plan(
    info: &VideoInfo,
    normalize_audio: bool,
    cap_bitrate: bool,
    target_mbps: u32,
    fix_vfr: bool,
    fix_codec: bool,
    cap_resolution: bool,
    profile: Option<&PlatformProfile>,
) -> PreflightPlan {
    let (scale_width, scale_height) = if cap_resolution {
        resolution_target(info, profile)
    } else {
        (None, None)
    };
    let codec_lower = info.codec.to_ascii_lowercase();
    PreflightPlan {
        normalize_audio: normalize_audio && needs_audio_normalize(info),
        cap_bitrate: cap_bitrate && needs_bitrate_cap(info, target_bitrate_bps(target_mbps)),
        fix_vfr: fix_vfr && info.is_vfr(),
        transcode_codec: fix_codec
            && profile.is_some_and(|p| !p.video_codecs.contains(&codec_lower.as_str())),
        scale_width,
        scale_height,
        force_mp4: false,
    }
}

fn scale_filter(plan: &PreflightPlan) -> Option<String> {
    if plan.scale_width.is_none() && plan.scale_height.is_none() {
        return None;
    }
    let w = plan
        .scale_width
        .map_or_else(|| "iw".to_string(), |v| v.to_string());
    let h = plan
        .scale_height
        .map_or_else(|| "ih".to_string(), |v| v.to_string());
    Some(format!(
        "scale=w='min(iw,{w})':h='min(ih,{h})':force_original_aspect_ratio=decrease:force_divisible_by=2"
    ))
}

pub fn build_preflight_args(
    src: &Path,
    dst: &Path,
    plan: &PreflightPlan,
    encoder: Option<&str>,
    extra_args: &[String],
    hwaccel: Option<&str>,
    bitrate_target_mbps: u32,
) -> Vec<String> {
    let mut args = vec!["-hide_banner".into(), "-nostdin".into(), "-y".into()];
    if plan.needs_video_encode() {
        if let Some(hw) = hwaccel {
            args.push("-hwaccel".into());
            args.push(hw.into());
        }
    }
    args.push("-i".into());
    args.push(src.to_string_lossy().into_owned());
    args.extend([
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0?".into(),
        "-map_metadata".into(),
        "0".into(),
    ]);

    if plan.needs_video_encode() {
        let enc = encoder.unwrap_or(SOFTWARE_ENCODER);
        let target = target_bitrate_bps(bitrate_target_mbps) / 1_000_000;
        args.extend([
            "-c:v".into(),
            enc.into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
        ]);
        if enc == SOFTWARE_ENCODER {
            args.extend(["-preset".into(), "veryfast".into()]);
        }
        args.extend([
            "-b:v".into(),
            format!("{target}M"),
            "-maxrate".into(),
            format!("{}M", target + 2),
            "-bufsize".into(),
            format!("{}M", target * 2),
        ]);
    } else {
        args.extend(["-c:v".into(), "copy".into()]);
    }

    if plan.fix_vfr {
        args.extend(["-fps_mode".into(), "cfr".into()]);
    }
    if let Some(vf) = scale_filter(plan) {
        args.extend(["-vf".into(), vf]);
    }

    if plan.normalize_audio {
        args.extend([
            "-c:a".into(),
            TARGET_AUDIO_CODEC.into(),
            "-ar".into(),
            TARGET_SAMPLE_RATE.to_string(),
            "-ac".into(),
            TARGET_CHANNELS.to_string(),
            "-b:a".into(),
            TARGET_AUDIO_BITRATE.into(),
        ]);
    } else {
        args.extend(["-c:a".into(), "copy".into()]);
    }

    args.extend(extra_args.iter().cloned());
    args.extend(["-progress".into(), "pipe:1".into()]);
    args.push(dst.to_string_lossy().into_owned());
    args
}

pub fn list_h264_encoders(ffmpeg: &Path) -> Vec<String> {
    let Ok(stdout) = run_ffmpeg_capture(ffmpeg, &["-hide_banner", "-encoders"], 15.0) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 {
            let name = parts[1];
            if HW_ENCODERS.contains(&name) || name == SOFTWARE_ENCODER {
                names.push(name.to_string());
            }
        }
    }
    names
}

pub fn encoder_candidates(available: &[String]) -> Vec<String> {
    let mut out: Vec<String> = HW_ENCODERS
        .iter()
        .filter(|e| available.iter().any(|a| a == **e))
        .map(|s| (*s).to_string())
        .collect();
    out.push(SOFTWARE_ENCODER.to_string());
    out
}

fn owner_marker_path(dst: &Path) -> PathBuf {
    let name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("preflight");
    dst.with_file_name(format!(".{name}{OWNER_SUFFIX}"))
}

fn now_epoch_s() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn mtime_epoch_s(path: &Path) -> Option<f64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64())
}

pub fn remove_preflight_temp(path: &Path) {
    let _ = fs::remove_file(path);
    let marker = owner_marker_path(path);
    let _ = fs::remove_file(marker);
}

fn cleanup_stale_preflight(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let now = now_epoch_s();
    for entry in entries.flatten() {
        let marker = entry.path();
        let Some(name) = marker.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with('.') || !name.ends_with(OWNER_SUFFIX) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&marker) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if val.get("tool").and_then(|v| v.as_str()) != Some(OWNER_TOOL) {
            continue;
        }
        let Some(temp_name) = val.get("temp").and_then(|v| v.as_str()) else {
            continue;
        };
        let temp_path = folder.join(temp_name);
        let age = mtime_epoch_s(&marker).map_or(0.0, |m| now - m);
        if age <= STALE_AGE_S {
            continue;
        }
        let _ = fs::remove_file(&temp_path);
        let _ = fs::remove_file(&marker);
    }
}

fn claim_owner_marker(src: &Path, dst: &Path) -> Result<PathBuf> {
    let marker = owner_marker_path(dst);
    let payload = serde_json::json!({
        "tool": OWNER_TOOL,
        "pid": std::process::id(),
        "created": now_epoch_s(),
        "source": src.to_string_lossy(),
        "temp": dst.file_name().and_then(|n| n.to_str()).unwrap_or(""),
    })
    .to_string();

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .map_err(|e| {
            X1tError::FileOrPatch(format!(
                "Cannot claim pre-flight temp for {}: {e}",
                src.file_name().and_then(|n| n.to_str()).unwrap_or("file")
            ))
        })?;
    file.write_all(payload.as_bytes())?;
    Ok(marker)
}

#[derive(Debug, Clone)]
pub enum PreflightEvent<'a> {
    Log(&'static str, &'a str),
    StdoutLine(&'a str),
}

#[allow(clippy::too_many_arguments)]
pub fn run_preflight<FEv>(
    src: &Path,
    plan: &PreflightPlan,
    paths: &FFmpegPaths,
    mut on_event: FEv,
    cancel: Option<&AtomicBool>,
    extra_args: &[String],
    force: Option<&AtomicBool>,
    bitrate_target_mbps: u32,
) -> Result<PathBuf>
where
    FEv: FnMut(PreflightEvent<'_>),
{
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
    let ext = if plan.force_mp4 {
        "mp4"
    } else {
        src.extension().and_then(|e| e.to_str()).unwrap_or("mp4")
    };
    let dst = src.with_file_name(format!(
        "{stem}.preflight-{}-{}.{ext}",
        std::process::id(),
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    ));

    if let Some(parent) = src.parent() {
        cleanup_stale_preflight(parent);
    }

    let _guard = loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(X1tError::Cancelled);
        }
        match PREFLIGHT_GPU_LOCK.try_lock() {
            Ok(g) => break g,
            Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };

    let marker = claim_owner_marker(src, &dst)?;
    let attempts: Vec<(Option<&str>, Option<String>)> = if plan.needs_video_encode() {
        let encoders = encoder_candidates(&list_h264_encoders(&paths.ffmpeg));
        let mut list = Vec::with_capacity(encoders.len() * 2);
        for enc in &encoders {
            list.push((Some(HW_DECODER), Some(enc.clone())));
        }
        for enc in &encoders {
            list.push((None, Some(enc.clone())));
        }
        list
    } else {
        vec![(None, None)]
    };

    let mut last_tail: Vec<String> = Vec::new();
    for (hwaccel, encoder) in attempts {
        let mut label = encoder.clone().unwrap_or_else(|| "audio only".to_string());
        if let Some(hw) = hwaccel {
            label.push_str(&format!(" ({hw} decode)"));
        }
        on_event(PreflightEvent::Log(
            "INFO",
            &format!("[PREFLIGHT] ffmpeg pass ({label})"),
        ));

        let args = build_preflight_args(
            src,
            &dst,
            plan,
            encoder.as_deref(),
            extra_args,
            hwaccel,
            bitrate_target_mbps,
        );

        let mut tail = Vec::new();
        let res = run_ffmpeg_streaming(
            &paths.ffmpeg,
            &args,
            |is_stdout, line| {
                if is_stdout {
                    on_event(PreflightEvent::StdoutLine(line));
                } else {
                    tail.push(line.to_string());
                    if tail.len() > 15 {
                        tail.remove(0);
                    }
                }
            },
            cancel,
            force,
        );

        match res {
            Ok(0) if dst.is_file() && fs::metadata(&dst).is_ok_and(|m| m.len() > 0) => {
                return Ok(dst);
            }
            Ok(code) => {
                let _ = fs::remove_file(&dst);
                last_tail = tail;
                on_event(PreflightEvent::Log(
                    "WARN",
                    &format!("[PREFLIGHT] {label} failed (exit {code}); trying next option"),
                ));
            }
            Err(err) => {
                let _ = fs::remove_file(&dst);
                let _ = fs::remove_file(&marker);
                return Err(err);
            }
        }
    }

    let _ = fs::remove_file(&dst);
    let _ = fs::remove_file(&marker);
    let detail = if last_tail.is_empty() {
        String::new()
    } else {
        format!(": {}", last_tail.join(" | "))
    };
    Err(X1tError::FileOrPatch(format!(
        "Pre-flight conversion failed{detail}"
    )))
}
