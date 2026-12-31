//! Orchestrates probe -> preflight -> patch -> color/metadata -> verify -> backup -> history -> undo.

use chrono::Local;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use x1t_core::fps_types::{HazeMode, PatchRequest, PatchResult, VideoInfo};
use x1t_core::history::{
    default_history_path, load_history, mark_rolled_back, read_history_file, record_job,
    replace_history_source, JobRecord,
};
use x1t_core::settings::FpsSettings;
use x1t_core::{Result, X1tError};

use crate::bxd::{execute_bxd, execute_x1t_bxd, BxdConfig};
use crate::colr::{sanitize as colr_sanitize, ColorStatus};
use crate::ffmpeg::{parse_extra_ffmpeg_args, run_ffmpeg_streaming, run_ffprobe_json, FFmpegPaths};
use crate::preflight::{
    make_plan, needs_audio_normalize, needs_bitrate_cap, remove_preflight_temp, resolution_target,
    run_preflight, target_bitrate_bps, PreflightEvent, PreflightPlan, BITRATE_TRIGGER_BPS,
};
use crate::prober::{parse_probe, probe};
use crate::profiles::get_profile;
use crate::strategies::{
    build_ffmpeg_args, build_haze_nvenc_ffmpeg_args, build_haze_pass_ffmpeg_args,
    build_zilem_ultra_ffmpeg_args, get_strategy, HAZE_VIDEO_BITRATE, ZILEM_ULTRA_CRF,
    ZILEM_ULTRA_MAXRATE, ZILEM_ULTRA_PRESET,
};
use crate::v4::{execute_v4, patch_video_track_timescale, MethodV4Config};
use crate::verifier::{verify, verify_payload_integrity};
use crate::zilem::{
    build_haze, build_zilem, build_zilem_ultra, verify_haze_output, verify_zilem_output,
    verify_zilem_tail_output, verify_zilem_ultra_output, ZilemEvent, ZilemVariant, HAZE_TAG,
    PRODUCTION_TAG, REFERENCE_TAG, ZILEM_ULTRA_TRAILER,
};

pub const SUPPORTED_PATCH_EXTENSIONS: &[&str] = &["mp4", "mov", "m4v"];

#[derive(Debug, Clone)]
pub enum PatchEvent {
    Log {
        level: &'static str,
        message: String,
    },
    Progress(f64),
}

static DEST_LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();

fn destination_lock(final_path: &Path) -> Arc<Mutex<()>> {
    let key = fs::canonicalize(final_path)
        .unwrap_or_else(|_| final_path.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase();
    let map = DEST_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn mbps_text(bps: Option<u64>) -> String {
    match bps {
        Some(b) if b > 0 => format!("{:.1}", b as f64 / 1_000_000.0),
        _ => "?".into(),
    }
}

pub fn validate_input(path: &Path) -> Result<()> {
    if !path.is_file() {
        return Err(X1tError::FileOrPatch(format!(
            "File not found: {}",
            path.display()
        )));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();
    if !matches!(ext.as_str(), ".mp4" | ".mov" | ".m4v") {
        return Err(X1tError::FileOrPatch(format!(
            "Unsupported file type '{ext}'. Supported: .m4v, .mov, .mp4"
        )));
    }
    Ok(())
}

pub fn render_filename_template(
    template: &str,
    original_stem: &str,
    fps: u32,
    timescale: u32,
    platform: &str,
    strategy: &str,
) -> String {
    let tpl = if template.is_empty() {
        "{name}_{fps}fps"
    } else {
        template
    };
    let date_str = Local::now().format("%Y%m%d").to_string();
    let mut rendered = tpl
        .replace("{name}", original_stem)
        .replace("{fps}", &fps.to_string())
        .replace("{timescale}", &timescale.to_string())
        .replace("{date}", &date_str)
        .replace("{platform}", platform)
        .replace("{strategy}", strategy);

    if rendered.contains('{') || rendered.contains('}') {
        rendered = format!("{original_stem}_{fps}fps");
    }
    for bad in ['\\', '/', ':', '*', '?', '"', '<', '>', '|'] {
        rendered = rendered.replace(bad, "_");
    }
    let trimmed = rendered.trim();
    if trimmed.is_empty() {
        format!("{original_stem}_{fps}fps")
    } else {
        trimmed.to_string()
    }
}

pub fn platform_export_template(template: &str) -> String {
    if template.is_empty() {
        "{name}_ts{timescale}_{platform}".to_string()
    } else if template.contains("{platform}") {
        template.to_string()
    } else {
        format!("{template}_{{platform}}")
    }
}

pub fn output_base_for(req: &PatchRequest) -> PathBuf {
    let is_zilem = matches!(
        req.strategy.as_str(),
        "zilem"
            | "zilem-v3"
            | "zilem-mobile"
            | "x1t-zilem"
            | "x1t-zilem-v3"
            | "x1t-zilem-mobile"
    );
    let is_haze = matches!(req.strategy.as_str(), "x1t-haze" | "haze");
    let is_x1t = !is_haze && (req.strategy.starts_with("bxd-") || req.strategy.starts_with("x1t-"));
    let is_ts = req.strategy.starts_with("tiktok-ts");
    let src_ext = req
        .src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();
    let force_mp4 = is_zilem || is_haze || is_ts || (is_x1t && src_ext == ".mov");
    let out_ext = if force_mp4 { ".mp4" } else { src_ext.as_str() };
    let stem = req
        .src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");

    if req.filename_template.is_empty() {
        if is_zilem {
            return req.out_dir.join(format!("{stem}_X1T.mp4"));
        }
        if is_haze {
            return req.out_dir.join(format!("{stem}_haze.mp4"));
        }
        return req
            .out_dir
            .join(format!("{stem}_ts{}{out_ext}", req.timescale));
    }

    let fps = ((f64::from(req.timescale)) / 1000.0).round() as u32;
    let name = render_filename_template(
        &req.filename_template,
        stem,
        fps,
        req.timescale,
        &req.platform_profile,
        &req.strategy,
    );
    req.out_dir.join(format!("{name}{out_ext}"))
}

pub fn output_path_for(req: &PatchRequest, base: Option<&Path>) -> Result<PathBuf> {
    let base_buf = base.map_or_else(|| output_base_for(req), Path::to_path_buf);
    if req.overwrite || !base_buf.exists() {
        return Ok(base_buf);
    }
    if !req.auto_rename {
        return Err(X1tError::FileOrPatch(format!(
            "Output file already exists at '{}'. Enable overwrite or allow auto-renaming.",
            base_buf.display()
        )));
    }
    let stem = base_buf
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let ext = base_buf
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let mut n = 1u32;
    loop {
        let cand = base_buf.with_file_name(format!("{stem} ({n}){ext}"));
        if !cand.exists() {
            return Ok(cand);
        }
        n += 1;
    }
}

pub fn backup_existing_output(final_path: &Path) -> Result<PathBuf> {
    let name = final_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output");
    for index in 0..10_000u32 {
        let cand_name = if index == 0 {
            format!("{name}.bak")
        } else {
            format!("{name}.{index}.bak")
        };
        let candidate = final_path.with_file_name(cand_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut dst) => {
                let res = (|| -> io::Result<()> {
                    let mut src = File::open(final_path)?;
                    io::copy(&mut src, &mut dst)?;
                    dst.flush()?;
                    Ok(())
                })();
                if let Err(err) = res {
                    let _ = fs::remove_file(&candidate);
                    return Err(X1tError::FileOrPatch(format!(
                        "Could not back up '{name}': {err}"
                    )));
                }
                return Ok(candidate);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(X1tError::FileOrPatch(format!(
                    "Could not back up '{name}': {e}"
                )));
            }
        }
    }
    Err(X1tError::FileOrPatch(format!(
        "Could not find a free backup name for '{name}'."
    )))
}

fn temp_output(final_path: &Path) -> PathBuf {
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let ext = final_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    final_path
        .with_file_name(format!(
            ".{stem}.{}.{}.part",
            uuid::Uuid::new_v4().simple(),
            ext.trim_start_matches('.')
        ))
        // Keep exact `.stem.<id>.ext.part` format so colr/watcher recognizes it
        .with_file_name(format!(
            ".{stem}.{}{ext}.part",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        ))
}

fn cleanup_stale_temps(final_path: &Path) {
    let Some(parent) = final_path.parent() else {
        return;
    };
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let ext = final_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let prefix = format!(".{stem}.");
    let suffix = format!("{ext}.part");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());

    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(&prefix) || !name.ends_with(&suffix) {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(mtime) = meta.modified() {
                if let Ok(d) = mtime.duration_since(UNIX_EPOCH) {
                    if now - d.as_secs_f64() > 24.0 * 3600.0 {
                        let _ = fs::remove_file(p);
                    }
                }
            }
        }
    }
}

fn parse_progress(line: &str, duration_s: f64) -> Option<f64> {
    let (key, value) = line.split_once('=')?;
    if (key == "out_time_us" || key == "out_time_ms") && duration_s > 0.0 {
        let us = value.trim().parse::<f64>().ok()?;
        return Some((us / 1_000_000.0 / duration_s).clamp(0.0, 1.0));
    }
    if key == "progress" && value.trim() == "end" {
        return Some(1.0);
    }
    None
}

fn verify_ts_output(
    before: &VideoInfo,
    after: &VideoInfo,
    path: &Path,
    expected_size: Option<(u32, u32)>,
    expected_fps: Option<f64>,
) -> Result<()> {
    use std::io::Read;
    let mut f = File::open(path)?;
    let mut sync = [0u8; 1];
    f.read_exact(&mut sync)
        .map_err(|e| X1tError::FileOrPatch(format!("could not read MPEG-TS output: {e}")))?;
    if sync[0] != 0x47 {
        return Err(X1tError::FileOrPatch(
            "output is not MPEG-TS (first byte is not 0x47)".into(),
        ));
    }
    if !is_supported_direct_codec(&after.codec) {
        return Err(X1tError::FileOrPatch(format!(
            "expected H.264, H.265 (HEVC), or AV1 output, got '{}'",
            after.codec
        )));
    }
    if let Some(exp_fps) = expected_fps {
        if (after.fps() - exp_fps).abs() > 0.5 {
            return Err(X1tError::FileOrPatch(format!(
                "expected {exp_fps} fps output, got {:.3}",
                after.fps()
            )));
        }
    } else if before.fps() > 0.0 && (after.fps() - before.fps()).abs() > 0.5 {
        return Err(X1tError::FileOrPatch(format!(
            "frame rate changed {:.3} -> {:.3}",
            before.fps(),
            after.fps()
        )));
    }
    if let Some((ew, eh)) = expected_size {
        if (after.width, after.height) != (ew, eh) {
            return Err(X1tError::FileOrPatch(format!(
                "expected {ew}x{eh} output, got {}x{}",
                after.width, after.height
            )));
        }
    }
    if after.duration_s <= 0.0 {
        return Err(X1tError::FileOrPatch(
            "output duration is zero or unknown".into(),
        ));
    }
    if before.duration_s > 0.0 {
        let tol = (before.duration_s * 0.001).max(0.1);
        let delta = (after.duration_s - before.duration_s).abs();
        if delta > tol {
            return Err(X1tError::FileOrPatch(format!(
                "duration difference {delta:.3}s exceeds tolerance {tol:.3}s"
            )));
        }
    }
    Ok(())
}

pub fn patch<FEmit>(
    req: &PatchRequest,
    paths: Option<&FFmpegPaths>,
    emit: FEmit,
    cancel: Option<&AtomicBool>,
    force: Option<&AtomicBool>,
) -> Result<PatchResult>
where
    FEmit: FnMut(PatchEvent),
{
    patch_with_temp_hook(req, paths, emit, cancel, force, None)
}

pub type TempFileHook<'a> = &'a dyn Fn(&Path, bool);

/// RAII cleanup guard for libx264 2-pass `-passlogfile` artifacts.
/// Removes `<prefix>-0.log`, `<prefix>-0.log.mbtree`, and `.temp` variants on drop.
pub struct PassLogGuard {
    prefix: PathBuf,
    paths: [PathBuf; 4],
}

impl PassLogGuard {
    pub fn new(prefix: PathBuf) -> Self {
        let base = prefix.to_string_lossy();
        let paths = [
            PathBuf::from(format!("{base}-0.log")),
            PathBuf::from(format!("{base}-0.log.mbtree")),
            PathBuf::from(format!("{base}-0.log.temp")),
            PathBuf::from(format!("{base}-0.log.mbtree.temp")),
        ];
        Self { prefix, paths }
    }

    pub fn unique_in_temp() -> Self {
        let prefix = std::env::temp_dir().join(format!(
            "x1t-haze-pass-{}-{}",
            std::process::id(),
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        ));
        Self::new(prefix)
    }

    pub fn prefix(&self) -> &Path {
        &self.prefix
    }

    pub fn log_paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

impl Drop for PassLogGuard {
    fn drop(&mut self) {
        for p in &self.paths {
            let _ = fs::remove_file(p);
        }
    }
}

/// Run the `x1t-haze` NVENC encode closure, falling back to CPU x264 2-pass on failure
/// only when cancellation has not been requested. Returns `Ok(true)` if NVENC succeeded
/// and `Ok(false)` if the CPU fallback completed.
pub fn run_haze_nvenc_with_fallback<Ctx, FNvenc, FCpu, FLog>(
    cancel: Option<&AtomicBool>,
    ctx: &mut Ctx,
    run_nvenc: FNvenc,
    run_cpu: FCpu,
    mut on_log: FLog,
) -> Result<bool>
where
    FNvenc: FnOnce(&mut Ctx) -> Result<()>,
    FCpu: FnOnce(&mut Ctx) -> Result<()>,
    FLog: FnMut(&mut Ctx, &str),
{
    match run_nvenc(ctx) {
        Ok(()) => Ok(true),
        Err(X1tError::Cancelled) => Err(X1tError::Cancelled),
        Err(err) => {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(X1tError::Cancelled);
            }
            on_log(
                ctx,
                &format!("NVENC failed/unavailable ({err}) — falling back to CPU x264 2-pass"),
            );
            run_cpu(ctx)?;
            Ok(false)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_haze_cpu_2pass<FEmit>(
    ff: &FFmpegPaths,
    work_req: &PatchRequest,
    work_before: &VideoInfo,
    duration_s: f64,
    encoded_tmp: &Path,
    extra_args: &[String],
    emit: &mut FEmit,
    cancel: Option<&AtomicBool>,
    force: Option<&AtomicBool>,
    on_temp: Option<TempFileHook<'_>>,
) -> Result<()>
where
    FEmit: FnMut(PatchEvent),
{
    let pass_guard = PassLogGuard::unique_in_temp();
    if let Some(hook) = on_temp {
        for log_path in pass_guard.log_paths() {
            hook(log_path, true);
        }
    }

    let pass1_args =
        build_haze_pass_ffmpeg_args(work_req, work_before, 1, pass_guard.prefix(), encoded_tmp)?;
    emit(PatchEvent::Log {
        level: "INFO",
        message: format!(
            "Encoding with X1T Haze Pass 1/2 (libx264 faster, {HAZE_VIDEO_BITRATE} ABR)..."
        ),
    });
    let mut stderr_tail = Vec::new();
    let code1 = run_ffmpeg_streaming(
        &ff.ffmpeg,
        &pass1_args,
        |is_stdout, line| {
            if is_stdout {
                if let Some(frac) = parse_progress(line, duration_s) {
                    emit(PatchEvent::Progress((0.45 * frac).clamp(0.0, 0.45)));
                }
            } else {
                stderr_tail.push(line.to_string());
                if stderr_tail.len() > 15 {
                    stderr_tail.remove(0);
                }
                emit(PatchEvent::Log {
                    level: "DEBUG",
                    message: line.to_string(),
                });
            }
        },
        cancel,
        force,
    )?;
    if code1 != 0 {
        let tail = stderr_tail
            .last()
            .map(|l| format!(": {l}"))
            .unwrap_or_default();
        return Err(X1tError::FileOrPatch(format!(
            "ffmpeg haze pass 1 exited with code {code1}{tail}"
        )));
    }
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(X1tError::Cancelled);
    }

    let mut pass2_args =
        build_haze_pass_ffmpeg_args(work_req, work_before, 2, pass_guard.prefix(), encoded_tmp)?;
    if !extra_args.is_empty() {
        let last = pass2_args.pop();
        pass2_args.extend(extra_args.iter().cloned());
        if let Some(l) = last {
            pass2_args.push(l);
        }
    }
    emit(PatchEvent::Log {
        level: "INFO",
        message: format!(
            "Encoding with X1T Haze Pass 2/2 (libx264 faster, {HAZE_VIDEO_BITRATE} ABR, AAC 164k)..."
        ),
    });
    stderr_tail.clear();
    let code2 = run_ffmpeg_streaming(
        &ff.ffmpeg,
        &pass2_args,
        |is_stdout, line| {
            if is_stdout {
                if let Some(frac) = parse_progress(line, duration_s) {
                    emit(PatchEvent::Progress((0.45 + 0.50 * frac).clamp(0.45, 0.95)));
                }
            } else {
                stderr_tail.push(line.to_string());
                if stderr_tail.len() > 15 {
                    stderr_tail.remove(0);
                }
                emit(PatchEvent::Log {
                    level: "DEBUG",
                    message: line.to_string(),
                });
            }
        },
        cancel,
        force,
    )?;
    if code2 != 0 {
        let tail = stderr_tail
            .last()
            .map(|l| format!(": {l}"))
            .unwrap_or_default();
        return Err(X1tError::FileOrPatch(format!(
            "ffmpeg haze pass 2 exited with code {code2}{tail}"
        )));
    }
    drop(pass_guard);
    Ok(())
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Removes an intermediate temp file on drop and notifies `on_temp(path, false)`.
pub struct TrackedTempFile<'a> {
    path: PathBuf,
    on_temp: Option<TempFileHook<'a>>,
}

impl<'a> TrackedTempFile<'a> {
    pub fn new(path: PathBuf, on_temp: Option<TempFileHook<'a>>) -> Self {
        if let Some(hook) = on_temp {
            hook(&path, true);
        }
        Self { path, on_temp }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TrackedTempFile<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        if let Some(hook) = self.on_temp {
            hook(&self.path, false);
        }
    }
}

/// Same as [`patch`], invoking `on_temp(tmp_path, true)` before writing and
/// `on_temp(tmp_path, false)` after rename/cleanup so callers can track temp files.
pub fn patch_with_temp_hook<FEmit>(
    req: &PatchRequest,
    paths: Option<&FFmpegPaths>,
    mut emit: FEmit,
    cancel: Option<&AtomicBool>,
    force: Option<&AtomicBool>,
    on_temp: Option<TempFileHook<'_>>,
) -> Result<PatchResult>
where
    FEmit: FnMut(PatchEvent),
{
    let start = Instant::now();
    let src = &req.src;
    validate_input(src)?;
    if req.timescale == 0 {
        return Err(X1tError::FileOrPatch(
            "Timescale must be a positive integer.".into(),
        ));
    }
    fs::create_dir_all(&req.out_dir)?;

    let strategy = get_strategy(&req.strategy)?;
    let is_ts = strategy.name.starts_with("tiktok-ts");
    let is_zilem = strategy.name.starts_with("zilem");
    let is_zilem_ultra = strategy.name == "zilem";
    let is_haze = strategy.name == "x1t-haze";
    if (!strategy.direct || is_zilem_ultra) && paths.is_none() {
        return Err(X1tError::FileOrPatch(format!(
            "Strategy '{}' requires FFmpeg executable, but FFmpeg is not configured.",
            strategy.label
        )));
    }

    let src_name = src.file_name().and_then(|n| n.to_str()).unwrap_or("video");
    emit(PatchEvent::Log {
        level: "INFO",
        message: format!("Probing {src_name}"),
    });
    let ffprobe_bin = paths.map(|p| p.ffprobe.as_path());
    let before = probe(src, ffprobe_bin)?;
    emit(PatchEvent::Log {
        level: "INFO",
        message: format!(
            "Source: {} {}x{} {:.3} fps, {} Mbps, timescale {}",
            before.codec,
            before.width,
            before.height,
            before.fps(),
            mbps_text(before.bit_rate),
            before.timescale
        ),
    });
    if before.is_vfr() {
        emit(PatchEvent::Log {
            level: "WARN",
            message: "Variable frame rate detected; result may differ per player.".into(),
        });
    }
    if strategy.name == "tiktok-ts-remux" && !is_supported_direct_codec(&before.codec) {
        return Err(X1tError::FileOrPatch(format!(
            "{} requires an H.264, H.265 (HEVC), or AV1 source; convert the source first.",
            strategy.label
        )));
    }
    if is_zilem && !is_zilem_ultra && !is_supported_direct_codec(&before.codec) {
        return Err(X1tError::FileOrPatch(format!(
            "{} requires an H.264, H.265 (HEVC), or AV1 source; found '{}'.",
            strategy.label, before.codec
        )));
    }
    if ((is_zilem && !is_zilem_ultra) || is_haze) && !before.has_audio {
        return Err(X1tError::FileOrPatch(format!(
            "{} requires an audio track (AAC-LC 48 kHz stereo).",
            strategy.label
        )));
    }
    if let Some(br) = before.bit_rate {
        if br > BITRATE_TRIGGER_BPS {
            let mbps = br as f64 / 1_000_000.0;
            emit(PatchEvent::Log {
                level: "WARN",
                message: format!(
                    "High bitrate detected ({mbps:.1} Mbps > {} Mbps). Bypassed videos stream at \
                     source quality on TikTok; bitrates >20 Mbps may cause buffering for mobile \
                     viewers. Recommended: 12-18 Mbps for 1080p.",
                    BITRATE_TRIGGER_BPS / 1_000_000
                ),
            });
        }
    }
    if before.has_audio {
        if let Some(ref ac) = before.audio_codec {
            let acl = ac.to_ascii_lowercase();
            if acl != "aac" && acl != "mp4a" {
                emit(PatchEvent::Log {
                    level: "WARN",
                    message: format!(
                        "Non-AAC audio codec detected ('{ac}'). TikTok may mute non-AAC audio \
                         when bypass is active. Recommended: AAC 48kHz."
                    ),
                });
            }
        }
    }

    let base = output_base_for(req);
    emit(PatchEvent::Log {
        level: "INFO",
        message: format!("Strategy: {}", strategy.label),
    });

    let extra_args = parse_extra_ffmpeg_args(&req.extra_ffmpeg_args)?;
    let mut work_src = src.to_path_buf();
    let mut work_before = before.clone();

    let plan: Option<PreflightPlan> = if is_ts || is_zilem || is_haze {
        None
    } else {
        Some(make_plan(
            &before,
            req.auto_normalize_audio,
            req.auto_cap_bitrate,
            req.bitrate_target_mbps,
            req.auto_fix_vfr,
            req.auto_fix_codec,
            req.auto_cap_resolution,
            Some(get_profile(Some(&req.platform_profile))),
        ))
    };

    if let Some(ref p) = plan {
        if p.fix_vfr || p.transcode_codec || p.scale_width.is_some() || p.scale_height.is_some() {
            let hdr_transfer = before
                .color_transfer
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if hdr_transfer == "smpte2084" || hdr_transfer == "arib-std-b67" {
                return Err(X1tError::FileOrPatch(format!(
                    "Auto-fix would re-encode an HDR source ({hdr_transfer}) to 8-bit SDR. \
                     HDR needs tone-mapping, which is not auto-fixed; disable the VFR/codec/resolution \
                     auto-fixes or tone-map the file before patching."
                )));
            }
        }
    }

    let dest_arc = destination_lock(&base);
    let _dest_guard = dest_arc.lock().unwrap_or_else(|e| e.into_inner());

    let final_out = output_path_for(req, Some(&base))?;
    if fs::canonicalize(&final_out).ok() == fs::canonicalize(src).ok() {
        return Err(X1tError::FileOrPatch(format!(
            "Output path equals source file ('{}'); refusing to overwrite source.",
            src.display()
        )));
    }
    cleanup_stale_temps(&final_out);
    let tmp = temp_output(&final_out);
    if let Some(hook) = on_temp {
        hook(&tmp, true);
    }

    let run_res: Result<(PatchResult, bool)> = (|| {
        if let Some(ref p) = plan {
            if p.needed() {
                if let Some(ff) = paths {
                    let mut parts = Vec::new();
                    if p.normalize_audio {
                        parts.push("audio -> AAC 48kHz stereo".to_string());
                    }
                    if p.cap_bitrate {
                        parts.push(format!("bitrate cap ~{} Mbps", req.bitrate_target_mbps));
                    }
                    if p.fix_vfr {
                        parts.push("VFR -> CFR".to_string());
                    }
                    if p.transcode_codec {
                        parts.push("codec -> H.264".to_string());
                    }
                    if p.scale_width.is_some() || p.scale_height.is_some() {
                        parts.push(format!("scale -> {:?}x{:?}", p.scale_width, p.scale_height));
                    }
                    emit(PatchEvent::Log {
                        level: "INFO",
                        message: format!("[PREFLIGHT] Auto-fix: {}", parts.join(" + ")),
                    });
                    if p.needs_video_encode() {
                        emit(PatchEvent::Log {
                            level: "WARN",
                            message: "[PREFLIGHT] WARNING: Lossy video re-encode active (VFR/codec/resolution/bitrate fix). The video stream will be re-encoded to H.264.".into(),
                        });
                    }
                    let pre_path = run_preflight(
                        src,
                        p,
                        ff,
                        |ev| match ev {
                            PreflightEvent::Log(lvl, msg) => {
                                let level = match lvl {
                                    "WARN" => "WARN",
                                    "OK" => "OK",
                                    _ => "INFO",
                                };
                                emit(PatchEvent::Log {
                                    level,
                                    message: msg.to_string(),
                                });
                            }
                            PreflightEvent::StdoutLine(line) => {
                                if let Some(frac) = parse_progress(line, before.duration_s) {
                                    emit(PatchEvent::Progress(frac));
                                }
                            }
                        },
                        cancel,
                        &extra_args,
                        force,
                        req.bitrate_target_mbps,
                    )?;
                    work_src = pre_path;
                    work_before = probe(&work_src, ffprobe_bin)?;
                    emit(PatchEvent::Log {
                        level: "OK",
                        message: "[PREFLIGHT] Done; patching the fixed copy.".into(),
                    });
                } else {
                    emit(PatchEvent::Log {
                        level: "WARN",
                        message: "[PREFLIGHT] Skipped: FFmpeg is not configured.".into(),
                    });
                }
            }
        }

        let norm_name = strategy.name.replace("x1t-", "bxd-");
        let is_pc = norm_name == "bxd-experimental" || norm_name == "bxd-pc";
        let mut color_done = false;
        if is_pc && (req.fix_color_tag || req.scrub_metadata) && work_src != *src {
            let colr = colr_sanitize(&work_src, req.fix_color_tag, req.scrub_metadata)?;
            emit(PatchEvent::Log {
                level: if colr.status == ColorStatus::Skipped {
                    "WARN"
                } else {
                    "OK"
                },
                message: format!("[COLOR] {}: {}", colr.status.as_str(), colr.reason),
            });
            color_done = true;
        }

        let mut zilem_tag = PRODUCTION_TAG;
        let mut zilem_trailer = Vec::new();
        let is_zilem_tail = strategy.name == "zilem-mobile";

        let mut _haze_enc_guard: Option<RemoveOnDrop> = None;
        let mut _zilem_ultra_enc_guard: Option<TrackedTempFile<'_>> = None;
        if is_haze {
            {
                let ff = paths.ok_or_else(|| {
                    X1tError::FileOrPatch(format!(
                        "Strategy '{}' requires FFmpeg executable, but FFmpeg is not configured.",
                        strategy.label
                    ))
                })?;
                // probe_direct leaves color_range/pix_fmt unset when an MP4 omits a colr box.
                if work_before.color_range.is_none() && ff.ffprobe.is_file() {
                    let src_s = work_src.to_string_lossy();
                    if let Ok(data) = run_ffprobe_json(
                        &ff.ffprobe,
                        &["-show_streams", "-show_format", &src_s],
                        30.0,
                    ) {
                        if let Ok(probed) = parse_probe(&work_src, &data) {
                            work_before.color_range = probed.color_range;
                            if work_before.pix_fmt.is_none() {
                                work_before.pix_fmt = probed.pix_fmt;
                            }
                        }
                    }
                }
                let encoded_tmp = tmp.with_extension("haze-enc.mp4");
                if let Some(hook) = on_temp {
                    hook(&encoded_tmp, true);
                }
                _haze_enc_guard = Some(RemoveOnDrop(encoded_tmp.clone()));

                let mut work_req = req.clone();
                work_req.src = work_src.clone();

                match req.haze_mode {
                    HazeMode::Nvenc => {
                        let mut nvenc_args =
                            build_haze_nvenc_ffmpeg_args(&work_req, &work_before, &encoded_tmp)?;
                        if !extra_args.is_empty() {
                            let last = nvenc_args.pop();
                            nvenc_args.extend(extra_args.iter().cloned());
                            if let Some(l) = last {
                                nvenc_args.push(l);
                            }
                        }
                        run_haze_nvenc_with_fallback(
                            cancel,
                            &mut emit,
                            |emit| {
                                emit(PatchEvent::Log {
                                    level: "INFO",
                                    message: format!(
                                        "Encoding with X1T Haze (GPU NVENC {HAZE_VIDEO_BITRATE})..."
                                    ),
                                });
                                let mut stderr_tail = Vec::new();
                                let code = run_ffmpeg_streaming(
                                    &ff.ffmpeg,
                                    &nvenc_args,
                                    |is_stdout, line| {
                                        if is_stdout {
                                            if let Some(frac) =
                                                parse_progress(line, before.duration_s)
                                            {
                                                emit(PatchEvent::Progress(
                                                    (0.95 * frac).clamp(0.0, 0.95),
                                                ));
                                            }
                                        } else {
                                            stderr_tail.push(line.to_string());
                                            if stderr_tail.len() > 15 {
                                                stderr_tail.remove(0);
                                            }
                                            emit(PatchEvent::Log {
                                                level: "DEBUG",
                                                message: line.to_string(),
                                            });
                                        }
                                    },
                                    cancel,
                                    force,
                                )?;
                                if code != 0 {
                                    let _ = fs::remove_file(&encoded_tmp);
                                    let tail = stderr_tail
                                        .last()
                                        .map(|l| format!(": {l}"))
                                        .unwrap_or_default();
                                    return Err(X1tError::FileOrPatch(format!(
                                        "h264_nvenc exited with code {code}{tail}"
                                    )));
                                }
                                Ok(())
                            },
                            |emit| {
                                let _ = fs::remove_file(&encoded_tmp);
                                run_haze_cpu_2pass(
                                    ff,
                                    &work_req,
                                    &work_before,
                                    before.duration_s,
                                    &encoded_tmp,
                                    &extra_args,
                                    emit,
                                    cancel,
                                    force,
                                    on_temp,
                                )
                            },
                            |emit, msg| {
                                emit(PatchEvent::Log {
                                    level: "WARN",
                                    message: msg.to_string(),
                                });
                            },
                        )?;
                    }
                    HazeMode::Cpu2Pass => {
                        run_haze_cpu_2pass(
                            ff,
                            &work_req,
                            &work_before,
                            before.duration_s,
                            &encoded_tmp,
                            &extra_args,
                            &mut emit,
                            cancel,
                            force,
                            on_temp,
                        )?;
                    }
                }

                work_src = encoded_tmp;
                color_done = true;

                emit(PatchEvent::Log {
                    level: "INFO",
                    message: format!("Executing {}...", strategy.label),
                });
                build_haze(&work_src, &tmp, HAZE_TAG, cancel, |ev| match ev {
                    ZilemEvent::Progress(frac) => {
                        emit(PatchEvent::Progress((0.95 + 0.05 * frac).clamp(0.95, 1.0)));
                    }
                    ZilemEvent::Log(msg) => emit(PatchEvent::Log {
                        level: "DEBUG",
                        message: msg.to_string(),
                    }),
                })?;
            }
        } else if is_zilem_ultra {
            let ff = paths.ok_or_else(|| {
                X1tError::FileOrPatch(format!(
                    "Strategy '{}' requires FFmpeg executable, but FFmpeg is not configured.",
                    strategy.label
                ))
            })?;
            let encoded_tmp = tmp.with_extension("zilem-ultra-enc.mp4");
            let guard = TrackedTempFile::new(encoded_tmp, on_temp);
            let encoded_path = guard.path().to_path_buf();
            _zilem_ultra_enc_guard = Some(guard);

            let mut work_req = req.clone();
            work_req.src = work_src.clone();
            let mut enc_args =
                build_zilem_ultra_ffmpeg_args(&work_req, &work_before, &encoded_path)?;
            if !extra_args.is_empty() {
                let last = enc_args.pop();
                enc_args.extend(extra_args.iter().cloned());
                if let Some(l) = last {
                    enc_args.push(l);
                }
            }
            emit(PatchEvent::Log {
                level: "INFO",
                message: format!(
                    "Encoding with {} (libx264 {ZILEM_ULTRA_PRESET}, CRF {ZILEM_ULTRA_CRF}, max {ZILEM_ULTRA_MAXRATE}, L4.0, bf=0)...",
                    strategy.label
                ),
            });
            let mut stderr_tail = Vec::new();
            let code = run_ffmpeg_streaming(
                &ff.ffmpeg,
                &enc_args,
                |is_stdout, line| {
                    if is_stdout {
                        if let Some(frac) = parse_progress(line, before.duration_s) {
                            emit(PatchEvent::Progress((0.95 * frac).clamp(0.0, 0.95)));
                        }
                    } else {
                        stderr_tail.push(line.to_string());
                        if stderr_tail.len() > 15 {
                            stderr_tail.remove(0);
                        }
                        emit(PatchEvent::Log {
                            level: "DEBUG",
                            message: line.to_string(),
                        });
                    }
                },
                cancel,
                force,
            )?;
            if code != 0 {
                let tail = stderr_tail
                    .last()
                    .map(|l| format!(": {l}"))
                    .unwrap_or_default();
                return Err(X1tError::FileOrPatch(format!(
                    "ffmpeg zilem exited with code {code}{tail}"
                )));
            }
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(X1tError::Cancelled);
            }

            work_src = encoded_path;
            color_done = true;

            emit(PatchEvent::Log {
                level: "INFO",
                message: "Applying Zilem ULTRA faststart 2-audio container...".into(),
            });
            build_zilem_ultra(
                &work_src,
                &tmp,
                ZILEM_ULTRA_TRAILER,
                true,
                cancel,
                |ev| match ev {
                    ZilemEvent::Progress(frac) => {
                        emit(PatchEvent::Progress((0.95 + 0.05 * frac).clamp(0.95, 1.0)));
                    }
                    ZilemEvent::Log(msg) => emit(PatchEvent::Log {
                        level: "DEBUG",
                        message: msg.to_string(),
                    }),
                },
            )?;
        } else if is_zilem {
            emit(PatchEvent::Log {
                level: "INFO",
                message: format!("Executing {}...", strategy.label),
            });
            let is_zilem_ref = strategy.name == "zilem-v3" || strategy.name == "zilem-mobile";
            zilem_tag = if is_zilem_ref {
                REFERENCE_TAG
            } else {
                PRODUCTION_TAG
            };
            let trailer_name = if is_zilem_ref {
                final_out.file_name().and_then(|n| n.to_str())
            } else {
                None
            };
            let stats = build_zilem(
                &work_src,
                &tmp,
                zilem_tag,
                if is_zilem_tail {
                    ZilemVariant::Tail
                } else {
                    ZilemVariant::V1
                },
                trailer_name,
                cancel,
                |ev| match ev {
                    ZilemEvent::Progress(frac) => emit(PatchEvent::Progress(frac)),
                    ZilemEvent::Log(msg) => emit(PatchEvent::Log {
                        level: "DEBUG",
                        message: msg.to_string(),
                    }),
                },
            )?;
            zilem_trailer = stats.trailer;
        } else if strategy.name == "v4-forensic" {
            emit(PatchEvent::Log {
                level: "INFO",
                message: "Executing Method V4 Forensic Lossless Patch...".into(),
            });
            let v4_cfg = MethodV4Config {
                src: &work_src,
                out: &tmp,
                target_timescale: req.timescale,
                sync_mvhd: req.v4_sync_mvhd,
                strict_lossless: req.v4_strict_lossless,
                preserve_video: req.v4_preserve_video,
                preserve_audio: req.v4_preserve_audio,
                dry_run: req.v4_dry_run,
            };
            execute_v4(
                &v4_cfg,
                |msg| {
                    let level = if msg.starts_with("[SUCCESS") {
                        "OK"
                    } else {
                        "DEBUG"
                    };
                    emit(PatchEvent::Log {
                        level,
                        message: msg.to_string(),
                    });
                },
                cancel,
            )?;
            if req.v4_dry_run {
                emit(PatchEvent::Log {
                    level: "INFO",
                    message: "Dry-run complete: no output file created.".into(),
                });
                let _ = fs::remove_file(&tmp);
                return Ok((
                    PatchResult {
                        src: src.clone(),
                        output: src.clone(),
                        before: before.clone(),
                        after: before.clone(),
                        elapsed_s: 0.0,
                        experimental: false,
                        backup_path: None,
                    },
                    true,
                ));
            }
        } else if strategy.name == "x1t-bxd" {
            emit(PatchEvent::Log {
                level: "INFO",
                message: format!("Executing {}...", strategy.label),
            });
            execute_x1t_bxd(
                &work_src,
                &tmp,
                |msg| {
                    let level = if msg.starts_with("[SUCCESS") {
                        "OK"
                    } else if msg.starts_with("[WARN") {
                        "WARN"
                    } else {
                        "DEBUG"
                    };
                    emit(PatchEvent::Log {
                        level,
                        message: msg.to_string(),
                    });
                },
                cancel,
            )?;
        } else if matches!(
            strategy.name,
            "bxd-experimental" | "bxd-pc" | "bxd-mobile" | "bxd-hybrid" | "bxd-clean"
        ) {
            emit(PatchEvent::Log {
                level: "INFO",
                message: format!("Executing {}...", strategy.label),
            });
            let bxd_cfg = BxdConfig {
                src: &work_src,
                out: &tmp,
                target_timescale: Some(req.timescale),
                multiplier: 10,
                indeterminate_mvhd: true,
                preset_mode: strategy.name,
                padding_bytes: req.bxd_padding_bytes,
                max_tail_ms: req.bxd_max_tail_ms,
            };
            execute_bxd(
                &bxd_cfg,
                |msg| {
                    let level = if msg.starts_with("[SUCCESS") {
                        "OK"
                    } else if msg.starts_with("[WARN") {
                        "WARN"
                    } else {
                        "DEBUG"
                    };
                    emit(PatchEvent::Log {
                        level,
                        message: msg.to_string(),
                    });
                },
                cancel,
            )?;
        } else if strategy.name == "direct-atom" {
            emit(PatchEvent::Log {
                level: "INFO",
                message: "Executing Method V3 Direct MP4 atom patch...".into(),
            });
            patch_video_track_timescale(&work_src, &tmp, req.timescale, cancel)?;
        } else {
            let ff = paths.ok_or_else(|| {
                X1tError::FileOrPatch("FFmpeg executable required for stream copy.".into())
            })?;
            let mut work_req = req.clone();
            work_req.src = work_src.clone();
            let mut args = build_ffmpeg_args(strategy, &work_req, &work_before, &tmp)?;
            if !extra_args.is_empty() {
                let last = args.pop();
                args.extend(extra_args.iter().cloned());
                if let Some(l) = last {
                    args.push(l);
                }
            }
            let mut stderr_tail = Vec::new();
            let code = run_ffmpeg_streaming(
                &ff.ffmpeg,
                &args,
                |is_stdout, line| {
                    if is_stdout {
                        if let Some(frac) = parse_progress(line, before.duration_s) {
                            emit(PatchEvent::Progress(frac));
                        }
                    } else {
                        stderr_tail.push(line.to_string());
                        if stderr_tail.len() > 15 {
                            stderr_tail.remove(0);
                        }
                        emit(PatchEvent::Log {
                            level: "DEBUG",
                            message: line.to_string(),
                        });
                    }
                },
                cancel,
                force,
            )?;
            if code != 0 {
                let tail_lower = stderr_tail.join("\n").to_ascii_lowercase();
                if is_ts && (tail_lower.contains("h264_mf") || tail_lower.contains("mft")) {
                    return Err(X1tError::FileOrPatch(
                        "Media Foundation H.264 encoder unavailable or failed (Windows only); \
                         no fallback by design."
                            .into(),
                    ));
                }
                return Err(X1tError::FileOrPatch(format!(
                    "ffmpeg exited with code {code}"
                )));
            }
        }

        if (req.fix_color_tag || req.scrub_metadata) && !color_done {
            if is_pc {
                emit(PatchEvent::Log {
                    level: "WARN",
                    message:
                        "[COLOR] skipped: X1T For PC ghost bytes are not compatible with \
                              color/metadata rewrite; use X1T For Mobile or enable a preflight fix."
                            .into(),
                });
            } else if is_ts {
                emit(PatchEvent::Log {
                    level: "WARN",
                    message: "[COLOR] skipped: not ISO-BMFF".into(),
                });
            } else if is_zilem || is_haze || strategy.name == "x1t-bxd" {
                emit(PatchEvent::Log {
                    level: "WARN",
                    message: format!(
                        "[COLOR] skipped: {} rewrites the container only",
                        strategy.label
                    ),
                });
            } else {
                let colr = colr_sanitize(&tmp, req.fix_color_tag, req.scrub_metadata)?;
                emit(PatchEvent::Log {
                    level: if colr.status == ColorStatus::Skipped {
                        "WARN"
                    } else {
                        "OK"
                    },
                    message: format!("[COLOR] {}: {}", colr.status.as_str(), colr.reason),
                });
            }
        }

        let mut after = probe(&tmp, ffprobe_bin)?;
        let mut experimental = false;
        if req.verify_after {
            if is_ts {
                let expected_size = if strategy.force_1080 {
                    Some((1920, 1080))
                } else {
                    None
                };
                let expected_fps = if strategy.name == "tiktok-ts-remux" {
                    None
                } else {
                    Some(60.0)
                };
                verify_ts_output(&work_before, &after, &tmp, expected_size, expected_fps)?;
                emit(PatchEvent::Log {
                    level: "OK",
                    message: "[VERIFY] MPEG-TS sync byte, H.264 codec, frame rate, duration PASS"
                        .into(),
                });
            } else if is_haze {
                verify_haze_output(&work_src, &tmp, HAZE_TAG)?;
                emit(PatchEvent::Log {
                    level: "OK",
                    message: "[VERIFY] Haze faststart 3-audio container fingerprint PASS".into(),
                });
            } else if is_zilem_ultra {
                verify_zilem_ultra_output(&work_src, &tmp, ZILEM_ULTRA_TRAILER, true)?;
                emit(PatchEvent::Log {
                    level: "OK",
                    message: "[VERIFY] Zilem ULTRA faststart 2-audio container fingerprint PASS"
                        .into(),
                });
            } else if is_zilem {
                if is_zilem_tail {
                    verify_zilem_tail_output(&work_src, &tmp, zilem_tag, &zilem_trailer)?;
                    emit(PatchEvent::Log {
                        level: "OK",
                        message: "[VERIFY] Zilem container fingerprint PASS".into(),
                    });
                } else {
                    verify_zilem_output(&work_src, &tmp, zilem_tag, &zilem_trailer)?;
                    emit(PatchEvent::Log {
                        level: "OK",
                        message: "[VERIFY] Zilem container fingerprint PASS".into(),
                    });
                }
            } else {
                let is_x1t_bxd = strategy.name == "x1t-bxd";
                if is_x1t_bxd {
                    let expected_streams =
                        work_before.stream_count + u32::from(work_before.has_audio);
                    let mut problems = Vec::new();
                    if after.codec != work_before.codec {
                        problems.push(format!(
                            "codec changed {} -> {}",
                            work_before.codec, after.codec
                        ));
                    }
                    if (after.width, after.height) != (work_before.width, work_before.height) {
                        problems.push("resolution changed".into());
                    }
                    if after.timescale != work_before.timescale {
                        problems.push(format!(
                            "video timescale changed {} -> {}",
                            work_before.timescale, after.timescale
                        ));
                    }
                    if after.stream_count != expected_streams {
                        problems.push(format!(
                            "stream count is {}, expected {expected_streams}",
                            after.stream_count
                        ));
                    }
                    if let (Some(bf), Some(af)) = (work_before.nb_frames, after.nb_frames) {
                        if af != bf {
                            problems
                                .push(format!("frame count mismatch (before: {bf}, after: {af})"));
                        }
                    }
                    if (after.duration_s - work_before.duration_s).abs() > 0.5 {
                        problems.push(format!(
                            "duration delta {:.3}s exceeds 0.500s",
                            (after.duration_s - work_before.duration_s).abs()
                        ));
                    }
                    if !problems.is_empty() {
                        return Err(X1tError::FileOrPatch(problems.join("; ")));
                    }
                } else {
                    let dur_tol = if norm_name == "bxd-hybrid" && req.bxd_max_tail_ms > 0 {
                        Some((f64::from(req.bxd_max_tail_ms) / 1000.0 + 0.1).max(0.25))
                    } else {
                        None
                    };
                    let warnings = verify(&work_before, &after, req.timescale, dur_tol)?;
                    for w in warnings {
                        emit(PatchEvent::Log {
                            level: "WARN",
                            message: w,
                        });
                    }
                }
                let integrity = verify_payload_integrity(&work_src, &tmp)?;
                experimental = integrity.values().any(|s| s == "EXPERIMENTAL");
                let mut failed = Vec::new();
                for (item, status) in &integrity {
                    let level = match status.as_str() {
                        "PASS" => "OK",
                        "EXPERIMENTAL" => "WARN",
                        _ => "ERROR",
                    };
                    emit(PatchEvent::Log {
                        level,
                        message: format!("[VERIFY] {item:<18} {status}"),
                    });
                    if status == "FAIL" {
                        failed.push(item.clone());
                    }
                }
                if !failed.is_empty() {
                    return Err(X1tError::FileOrPatch(format!(
                        "Payload integrity verification failed: {}",
                        failed.join(", ")
                    )));
                }
            }
        } else {
            emit(PatchEvent::Log {
                level: "WARN",
                message: "[VERIFY] Skipped: verify_after is disabled.".into(),
            });
        }

        let backup = if req.backup_original && final_out.exists() {
            let b = backup_existing_output(&final_out)?;
            emit(PatchEvent::Log {
                level: "INFO",
                message: format!("Backup: {}", b.display()),
            });
            Some(b)
        } else {
            None
        };

        fs::rename(&tmp, &final_out)?;
        if req.preserve_mtime {
            if let Ok(meta) = fs::metadata(src) {
                if let Ok(mtime) = meta.modified() {
                    if let Ok(f) = OpenOptions::new().write(true).open(&final_out) {
                        let _ = f.set_modified(mtime);
                    }
                }
            }
        }
        after.path = final_out.clone();

        let elapsed = start.elapsed().as_secs_f64();
        emit(PatchEvent::Progress(1.0));
        emit(PatchEvent::Log {
            level: if experimental { "WARN" } else { "OK" },
            message: format!(
                "Done{} in {elapsed:.2}s: timescale {} -> {}, bitrate {} -> {} Mbps. Output: {}",
                if experimental {
                    " (experimental, non-standard output)"
                } else {
                    ""
                },
                before.timescale,
                after.timescale,
                mbps_text(before.bit_rate),
                mbps_text(after.bit_rate),
                final_out.display()
            ),
        });

        Ok((
            PatchResult {
                src: src.clone(),
                output: final_out.clone(),
                before: before.clone(),
                after,
                elapsed_s: elapsed,
                experimental,
                backup_path: backup,
            },
            false,
        ))
    })();

    if work_src != *src {
        remove_preflight_temp(&work_src);
    }

    let result = match run_res {
        Ok((result, is_dry_run)) => {
            if !is_dry_run {
                let _ = record_job(
                    &result.src,
                    &result.output,
                    result.backup_path.as_deref(),
                    req.timescale,
                    &req.strategy,
                    &req.platform_profile,
                    None,
                );
            }
            Ok(result)
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(err)
        }
    };
    if let Some(hook) = on_temp {
        hook(&tmp, false);
    }
    result
}

/// Patch with automatic preflight staging for `zilem*` and `tiktok-ts-remux` (matching `engine/x1t_cli.py`).
pub fn patch_with_staging<FEmit>(
    req: &PatchRequest,
    paths: Option<&FFmpegPaths>,
    emit: FEmit,
    cancel: Option<&AtomicBool>,
    force: Option<&AtomicBool>,
) -> Result<PatchResult>
where
    FEmit: FnMut(PatchEvent),
{
    patch_with_staging_and_temp_hook(req, paths, emit, cancel, force, None)
}

/// Same as [`patch_with_staging`] with an optional temp-file lifecycle callback.
pub fn patch_with_staging_and_temp_hook<FEmit>(
    req: &PatchRequest,
    paths: Option<&FFmpegPaths>,
    mut emit: FEmit,
    cancel: Option<&AtomicBool>,
    force: Option<&AtomicBool>,
    on_temp: Option<TempFileHook<'_>>,
) -> Result<PatchResult>
where
    FEmit: FnMut(PatchEvent),
{
    let strat = get_strategy(&req.strategy)?;
    let is_zilem_direct = strat.name == "zilem-mobile" || strat.name == "zilem-v3";
    let needs_staging_strategy = is_zilem_direct || strat.name == "tiktok-ts-remux";
    let any_fix = req.auto_fix_codec
        || req.auto_normalize_audio
        || req.auto_fix_vfr
        || req.auto_cap_bitrate
        || req.auto_cap_resolution;
    // QuickTime .mov uses v1/v2 sound descriptions and `wave`-wrapped esds that Zilem
    // cannot read; remux to MP4 first so the audio sample entry is plain v0.
    let remux_mp4 = is_zilem_direct
        && req
            .src
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("mov") || e.eq_ignore_ascii_case("qt"));

    if !needs_staging_strategy || !(any_fix || remux_mp4) || !req.src.is_file() {
        return patch_with_temp_hook(req, paths, emit, cancel, force, on_temp);
    }

    let ff = paths.ok_or_else(|| {
        X1tError::FileOrPatch("FFmpeg executable required for pre-flight staging.".into())
    })?;
    let info = probe(&req.src, Some(&ff.ffprobe))?;
    let need_h264 = req.auto_fix_codec && !info.codec.eq_ignore_ascii_case("h264");
    let need_audio = req.auto_normalize_audio && needs_audio_normalize(&info);
    let need_vfr = req.auto_fix_vfr && info.is_vfr();
    let need_cap = req.auto_cap_bitrate
        && needs_bitrate_cap(&info, target_bitrate_bps(req.bitrate_target_mbps));
    let (scale_w, scale_h) = if req.auto_cap_resolution {
        resolution_target(&info, Some(get_profile(Some(&req.platform_profile))))
    } else {
        (None, None)
    };

    if !(need_h264
        || need_audio
        || need_vfr
        || need_cap
        || remux_mp4
        || scale_w.is_some()
        || scale_h.is_some())
    {
        return patch_with_temp_hook(req, paths, emit, cancel, force, on_temp);
    }

    if remux_mp4 {
        emit(PatchEvent::Log {
            level: "INFO",
            message: "[PREFLIGHT] QuickTime .mov source: remuxing to MP4 before Zilem patch."
                .into(),
        });
    }
    let plan = PreflightPlan {
        normalize_audio: need_audio || (need_h264 && info.has_audio),
        cap_bitrate: need_cap,
        fix_vfr: need_vfr,
        transcode_codec: need_h264,
        scale_width: scale_w,
        scale_height: scale_h,
        force_mp4: remux_mp4,
    };
    let pre_file = run_preflight(
        &req.src,
        &plan,
        ff,
        |ev| {
            if let PreflightEvent::Log(lvl, msg) = ev {
                let level = match lvl {
                    "WARN" => "WARN",
                    "OK" => "OK",
                    _ => "INFO",
                };
                emit(PatchEvent::Log {
                    level,
                    message: msg.to_string(),
                });
            }
        },
        cancel,
        &[],
        force,
        req.bitrate_target_mbps,
    )?;

    let tmp_dir = std::env::temp_dir().join(format!(
        "x1t-hub-pre-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    ));
    fs::create_dir_all(&tmp_dir)?;
    let mut staged = tmp_dir.join(
        req.src
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("video.mp4")),
    );
    if plan.force_mp4 {
        staged.set_extension("mp4");
    }
    if fs::rename(&pre_file, &staged).is_err() {
        fs::copy(&pre_file, &staged)?;
        let _ = fs::remove_file(&pre_file);
    }
    remove_preflight_temp(&pre_file);

    if req.preserve_mtime {
        if let Ok(meta) = fs::metadata(&req.src) {
            if let Ok(mtime) = meta.modified() {
                if let Ok(f) = OpenOptions::new().write(true).open(&staged) {
                    let _ = f.set_modified(mtime);
                }
            }
        }
    }

    let mut staged_req = req.clone();
    staged_req.src = staged.clone();
    if staged_req.out_dir.as_os_str().is_empty() {
        staged_req.out_dir = req
            .src
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    }

    let res = patch_with_temp_hook(&staged_req, paths, emit, cancel, force, on_temp);
    replace_history_source(&staged, &req.src, None);
    let _ = fs::remove_dir_all(&tmp_dir);
    res.map(|mut r| {
        r.src = req.src.clone();
        r
    })
}

pub fn undo_job(job_id: Option<&str>, history_path: Option<&Path>) -> Result<JobRecord> {
    let path = history_path
        .map(PathBuf::from)
        .unwrap_or_else(default_history_path);
    let records = read_history_file(&path);
    let record = if let Some(id) = job_id {
        records
            .into_iter()
            .find(|r| r.job_id == id)
            .ok_or_else(|| X1tError::FileOrPatch(format!("Job not found: {id}")))?
    } else {
        records
            .into_iter()
            .find(|r| !r.rolled_back)
            .ok_or_else(|| X1tError::FileOrPatch("No patch job to roll back.".into()))?
    };
    if record.rolled_back {
        return Err(X1tError::FileOrPatch(format!(
            "Job {} was already rolled back.",
            record.job_id
        )));
    }
    let Some(ref backup_str) = record.backup else {
        return Err(X1tError::FileOrPatch(format!(
            "Job {} has no backup to restore.",
            record.job_id
        )));
    };
    let backup = Path::new(backup_str);
    let output = Path::new(&record.output);
    if !backup.is_file() {
        return Err(X1tError::FileOrPatch(format!(
            "Backup file is missing: {}",
            backup.display()
        )));
    }

    let lock = destination_lock(output);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    fs::rename(backup, output).map_err(|e| {
        X1tError::FileOrPatch(format!("Could not restore '{}': {e}", output.display()))
    })?;
    drop(_guard);

    mark_rolled_back(&record.job_id, Some(&path))
}

pub fn build_request_from_settings(
    src: &Path,
    out_dir: Option<&Path>,
    settings: &FpsSettings,
) -> PatchRequest {
    let resolved_out = out_dir
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| {
            (!settings.output_dir.trim().is_empty())
                .then(|| PathBuf::from(settings.output_dir.trim()))
        })
        .unwrap_or_else(|| {
            src.parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        });

    let mut req = PatchRequest::with_defaults(
        src.to_path_buf(),
        resolved_out,
        settings.target_timescale(),
        settings.strategy.clone(),
    );
    req.overwrite = settings.overwrite;
    req.auto_rename = !settings.overwrite;
    req.v4_strict_lossless = settings.v4_strict_lossless;
    req.v4_preserve_video = settings.v4_preserve_video;
    req.v4_preserve_audio = settings.v4_preserve_audio;
    req.v4_sync_mvhd = settings.v4_sync_mvhd;
    req.v4_export_report = settings.v4_export_report;
    req.v4_dry_run = settings.v4_dry_run;
    req.bxd_padding_bytes = settings.bxd_padding_bytes;
    req.bxd_max_tail_ms = settings.bxd_max_tail_ms;
    req.auto_normalize_audio = settings.auto_normalize_audio;
    req.auto_cap_bitrate = settings.auto_cap_bitrate;
    req.auto_fix_vfr = settings.auto_fix_vfr;
    req.auto_fix_codec = settings.auto_fix_codec;
    req.auto_cap_resolution = settings.auto_cap_resolution;
    req.bitrate_target_mbps = settings.bitrate_target_mbps;
    req.fix_color_tag = settings.fix_color_tag;
    req.scrub_metadata = settings.scrub_metadata;
    req.verify_after = settings.verify_after;
    req.backup_original = settings.backup_original;
    req.preserve_mtime = settings.preserve_mtime;
    req.mask_diagnostic_paths = settings.mask_diagnostic_paths;
    req.extra_ffmpeg_args = settings.extra_ffmpeg_args.clone();
    req.filename_template = if settings.use_filename_template {
        settings.filename_template.clone()
    } else {
        String::new()
    };
    req.platform_profile = settings.platform_profile.clone();
    req
}

pub fn load_recent_history(limit: usize, history_path: Option<&Path>) -> Vec<JobRecord> {
    load_history(history_path, limit)
}

pub fn is_supported_direct_codec(codec: &str) -> bool {
    let norm = codec.trim().to_ascii_lowercase();
    matches!(norm.as_str(), "h264" | "hevc" | "h265" | "av1")
}

pub fn check_supported_extensions(path: &Path) -> bool {
    let valid: HashSet<&str> = ["mp4", "mov", "m4v"].into_iter().collect();
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|s| valid.contains(s.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_mp4_mov_and_h264_hevc_av1_without_auto_convert() {
        assert!(check_supported_extensions(Path::new("clip.mp4")));
        assert!(check_supported_extensions(Path::new("clip.MOV")));
        assert!(!check_supported_extensions(Path::new("clip.avi")));

        assert!(is_supported_direct_codec("h264"));
        assert!(is_supported_direct_codec("hevc"));
        assert!(is_supported_direct_codec("h265"));
        assert!(is_supported_direct_codec("av1"));
        assert!(!is_supported_direct_codec("vp9"));
    }
}
