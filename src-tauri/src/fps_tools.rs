use crate::ud::{self, CREATE_NO_WINDOW};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use x1t_core::fps_types::{
    FpsPatchResponse, HazeMode, PatchFileEntry, PatchRequest, VALID_PROFILES, VALID_STRATEGIES,
};
use x1t_core::settings::FpsSettings;

const FPS_VERSION: &str = "2.5.2";

pub struct PatchCliSpec<'a> {
    pub path: &'a str,
    pub strategy: &'a str,
    pub haze_mode: Option<&'a str>,
    pub fps: Option<u32>,
    pub timescale: Option<u32>,
    pub profile: Option<&'a str>,
    pub output_dir: Option<&'a str>,
    pub template: Option<&'a str>,
    pub overwrite: bool,
    pub normalize_audio: bool,
    pub fix_codec: bool,
    pub fix_vfr: bool,
    pub cap_bitrate: bool,
    pub cap_resolution: bool,
    pub tag_bt709: bool,
    pub scrub_metadata: bool,
}

pub fn shell_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path.to_path_buf(),
    }
}

pub fn resolve_ffmpeg_dir(app: Option<&AppHandle>, settings: &FpsSettings) -> Option<PathBuf> {
    let custom = settings.ffmpeg_dir.trim();
    if !custom.is_empty() {
        return Some(PathBuf::from(custom));
    }
    ud::resolve_asset_standalone(app, "bin")
}

pub fn load_fps_settings() -> FpsSettings {
    FpsSettings::load(None)
}

pub fn build_patch_request(
    spec: &PatchCliSpec<'_>,
    settings: &FpsSettings,
) -> Result<PatchRequest, String> {
    if !VALID_STRATEGIES.contains(&spec.strategy) {
        return Err(format!("unsupported strategy: {}", spec.strategy));
    }
    let timescale = if let Some(ts) = spec.timescale.filter(|&v| v > 0) {
        ts
    } else {
        let preset = spec.fps.unwrap_or(60);
        if preset != 60 && preset != 120 {
            return Err(format!("unsupported fps preset: {preset}"));
        }
        preset * 1000
    };

    let profile = match spec.profile.map(str::trim).filter(|p| !p.is_empty()) {
        Some(prof) => {
            if !VALID_PROFILES.contains(&prof) {
                return Err(format!("unsupported profile: {prof}"));
            }
            prof.to_string()
        }
        None => settings.platform_profile.clone(),
    };

    let src = PathBuf::from(spec.path);
    let src_dir = || {
        src.parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    };
    let out_dir = match spec.output_dir.map(str::trim) {
        Some("") => src_dir(),
        Some(custom) => PathBuf::from(custom),
        None if !settings.output_dir.trim().is_empty() => PathBuf::from(settings.output_dir.trim()),
        None => src_dir(),
    };

    let template = spec
        .template
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if settings.use_filename_template {
                settings.filename_template.clone()
            } else {
                String::new()
            }
        });

    let mut req = PatchRequest::with_defaults(src, out_dir, timescale, spec.strategy.to_string());
    req.haze_mode = match spec.haze_mode.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => HazeMode::parse(raw).ok_or_else(|| format!("unsupported haze_mode: {raw}"))?,
        None => HazeMode::Cpu2Pass,
    };
    req.overwrite = spec.overwrite;
    req.auto_rename = !spec.overwrite;
    req.platform_profile = profile;
    req.filename_template = template;
    req.auto_normalize_audio = spec.normalize_audio;
    req.auto_fix_codec = spec.fix_codec;
    req.auto_fix_vfr = spec.fix_vfr;
    req.auto_cap_bitrate = spec.cap_bitrate;
    req.auto_cap_resolution = spec.cap_resolution;
    req.fix_color_tag = spec.tag_bt709;
    req.scrub_metadata = spec.scrub_metadata;
    req.bitrate_target_mbps = settings.bitrate_target_mbps;
    req.verify_after = settings.verify_after;
    req.backup_original = settings.backup_original;
    req.preserve_mtime = settings.preserve_mtime;
    req.mask_diagnostic_paths = settings.mask_diagnostic_paths;
    req.extra_ffmpeg_args = settings.extra_ffmpeg_args.clone();
    req.v4_strict_lossless = settings.v4_strict_lossless;
    req.v4_preserve_video = settings.v4_preserve_video;
    req.v4_preserve_audio = settings.v4_preserve_audio;
    req.v4_sync_mvhd = settings.v4_sync_mvhd;
    req.v4_export_report = settings.v4_export_report;
    req.v4_dry_run = settings.v4_dry_run;
    req.bxd_padding_bytes = settings.bxd_padding_bytes;
    req.bxd_max_tail_ms = settings.bxd_max_tail_ms;
    Ok(req)
}

pub fn build_patch_request_from_settings(
    src: &Path,
    settings: &FpsSettings,
    force_auto_rename: bool,
) -> Result<PatchRequest, String> {
    let (fps, timescale) = match settings.last_preset.as_str() {
        "60 FPS" => (Some(60), None),
        "120 FPS" => (Some(120), None),
        _ => (
            None,
            Some(if settings.custom_timescale > 0 {
                settings.custom_timescale
            } else {
                60_000
            }),
        ),
    };
    let strategy = if settings.strategy.trim().is_empty() {
        "x1t-haze"
    } else {
        settings.strategy.trim()
    };
    let profile =
        (!settings.platform_profile.trim().is_empty()).then_some(settings.platform_profile.trim());
    let output_dir = (!settings.output_dir.trim().is_empty()).then_some(settings.output_dir.trim());
    let template =
        if settings.use_filename_template && !settings.filename_template.trim().is_empty() {
            Some(settings.filename_template.trim())
        } else {
            None
        };
    let overwrite = !force_auto_rename && settings.overwrite;
    let path_str = src.to_string_lossy();

    build_patch_request(
        &PatchCliSpec {
            path: &path_str,
            strategy,
            haze_mode: None,
            fps,
            timescale,
            profile,
            output_dir,
            template,
            overwrite,
            normalize_audio: settings.auto_normalize_audio,
            fix_codec: settings.auto_fix_codec,
            fix_vfr: settings.auto_fix_vfr,
            cap_bitrate: settings.auto_cap_bitrate,
            cap_resolution: settings.auto_cap_resolution,
            tag_bt709: settings.fix_color_tag,
            scrub_metadata: settings.scrub_metadata,
        },
        settings,
    )
}

#[derive(Clone, Serialize)]
struct FpsProgressPayload {
    path: String,
    percent: f32,
    stage: String,
}

fn update_stage_from_log(current_stage: &mut String, message: &str) {
    if message.contains("falling back to CPU x264 2-pass") {
        *current_stage = "NVENC -> CPU Fallback".to_string();
    } else if message.contains("Direct Patch:") {
        *current_stage = "Direct Patch".to_string();
    } else if message.contains("h264_nvenc") && !message.contains("falling back") {
        if !current_stage.starts_with("NVENC -> CPU") && !current_stage.starts_with("x264 Pass") {
            *current_stage = "GPU NVENC".to_string();
        }
    } else if message.contains("GPU NVENC") && !message.contains("falling back") {
        *current_stage = "GPU NVENC".to_string();
    } else if message.contains("Pass 1/2") {
        *current_stage = "x264 Pass 1/2".to_string();
    } else if message.contains("Pass 2/2") {
        *current_stage = "x264 Pass 2/2".to_string();
    } else if message.contains("libx264") {
        if !current_stage.starts_with("x264 Pass") && !current_stage.starts_with("NVENC -> CPU") {
            *current_stage = "CPU x264".to_string();
        }
    } else if message.contains("Executing ") {
        *current_stage = "Patching MP4".to_string();
    }
}

pub fn run_patch_in_process(
    app: Option<&AppHandle>,
    req: &PatchRequest,
    settings: &FpsSettings,
) -> Result<Value, String> {
    let ff_dir = resolve_ffmpeg_dir(app, settings);
    let ff_paths = x1t_fps::locate_ffmpeg_paths(ff_dir.as_deref());
    let src_path = req.src.to_string_lossy().into_owned();
    let mut current_stage = String::from("Preparing");
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut last_pct: f32 = -1.0;

    let temp_job_id = format!("fps-{}", uuid::Uuid::new_v4().simple());
    let temp_hook = |tmp_path: &Path, register: bool| {
        if let Some(handle) = app {
            if let Some(mgr) = handle.try_state::<crate::batch_queue::BatchQueueManager>() {
                if register {
                    mgr.register_temp_path(&temp_job_id, tmp_path.to_path_buf());
                } else {
                    mgr.cleanup_temp_job(&temp_job_id);
                }
                return;
            }
        }
        let mut tracker = crate::batch_queue::TempTracker::load(
            crate::batch_queue::TempTracker::default_manifest_path(),
        );
        if register {
            tracker.register(&temp_job_id, tmp_path.to_path_buf());
        } else {
            let _ = tracker.cleanup_job(&temp_job_id);
        }
    };

    let result = x1t_fps::patcher::patch_with_staging_and_temp_hook(
        req,
        ff_paths.as_ref(),
        |ev| match ev {
            x1t_fps::PatchEvent::Log { message, .. } => {
                update_stage_from_log(&mut current_stage, &message);
            }
            x1t_fps::PatchEvent::Progress(frac) => {
                let Some(handle) = app else {
                    return;
                };
                let pct = (frac * 100.0).clamp(0.0, 100.0) as f32;
                let now = Instant::now();
                if pct >= 100.0
                    || (pct - last_pct).abs() >= 1.0
                    || now.duration_since(last_emit) >= Duration::from_millis(100)
                {
                    last_pct = pct;
                    last_emit = now;
                    let _ = handle.emit(
                        "x1t:fps-progress",
                        FpsProgressPayload {
                            path: src_path.clone(),
                            percent: pct,
                            stage: current_stage.clone(),
                        },
                    );
                }
            }
        },
        None,
        None,
        Some(&temp_hook),
    )
    .map_err(|e| e.to_string())?;
    let resp = FpsPatchResponse {
        ok: true,
        command: "patch".into(),
        version: FPS_VERSION.into(),
        cancelled: false,
        files: vec![PatchFileEntry {
            input: req.src.to_string_lossy().into_owned(),
            ok: true,
            output: Some(result.output.to_string_lossy().into_owned()),
            error: None,
            platform: None,
        }],
    };
    serde_json::to_value(&resp).map_err(|e| e.to_string())
}

pub fn extract_patch_output(val: &Value) -> Option<PathBuf> {
    let entry = val.get("files")?.as_array()?.first()?;
    if entry.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    entry
        .get("output")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

pub fn show_windows_toast(title: &str, body: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const SCRIPT: &str = "\
$ErrorActionPreference = 'Stop'\n\
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null\n\
$tpl = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)\n\
$texts = $tpl.GetElementsByTagName('text')\n\
$texts.Item(0).AppendChild($tpl.CreateTextNode($env:FPS_TOAST_TITLE)) | Out-Null\n\
$texts.Item(1).AppendChild($tpl.CreateTextNode($env:FPS_TOAST_BODY)) | Out-Null\n\
$toast = [Windows.UI.Notifications.ToastNotification]::new($tpl)\n\
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($env:FPS_TOAST_APP_ID).Show($toast)";

        let short_title: String = title.chars().take(120).collect();
        let short_body: String = body.chars().take(512).collect();
        let _ = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                SCRIPT,
            ])
            .env("FPS_TOAST_TITLE", short_title)
            .env("FPS_TOAST_BODY", short_body)
            .env("FPS_TOAST_APP_ID", "com.x1t.hub")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = (title, body);
    }
}

pub fn is_supported_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp4" | "mov" | "m4v" | "mkv"
            )
        })
}

fn normalize_watch_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path)
        .map(|p| shell_path(&p))
        .unwrap_or_else(|_| {
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(path))
                    .unwrap_or_else(|_| path.to_path_buf())
            }
        });
    resolved.to_string_lossy().to_ascii_lowercase()
}

fn strip_dup_suffix(stem: &str) -> &str {
    let Some(stripped) = stem.strip_suffix(')') else {
        return stem;
    };
    let Some((base, num)) = stripped.rsplit_once(" (") else {
        return stem;
    };
    if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
        base
    } else {
        stem
    }
}

pub fn is_own_output(path: &Path, recorded: &HashSet<String>) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    let lower_name = name.to_ascii_lowercase();
    if lower_name.starts_with('.') || lower_name.starts_with("~$") {
        return true;
    }
    if !is_supported_video(path) {
        return true;
    }
    if lower_name
        .split('.')
        .skip(1)
        .any(|seg| matches!(seg, "tmp" | "part" | "crdownload" | "preflight" | "colr"))
    {
        return true;
    }
    if recorded.contains(&normalize_watch_key(path)) {
        return true;
    }
    let Some(raw_stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return true;
    };
    let stem_lower = raw_stem.to_ascii_lowercase();
    let stem = strip_dup_suffix(&stem_lower);
    if stem.ends_with("_x1t") || stem.ends_with("_zilem") {
        return true;
    }
    if let Some((_, tail)) = stem.rsplit_once("_ts") {
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    if let Some((_, tail)) = stem.rsplit_once('_') {
        if let Some(fps) = tail.strip_suffix("fps") {
            if !fps.is_empty() && fps.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

fn is_file_locked(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        match OpenOptions::new().read(true).write(true).open(path) {
            Ok(_) => false,
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                let is_ro = std::fs::metadata(path)
                    .map(|m| m.permissions().readonly())
                    .unwrap_or(false);
                if is_ro {
                    OpenOptions::new()
                        .read(true)
                        .share_mode(0)
                        .open(path)
                        .is_err()
                } else {
                    true
                }
            }
            Err(_) => true,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

struct WatchEntry {
    size: u64,
    mtime_ns: u128,
    stable: u8,
    initial: bool,
    emitted: bool,
}

#[derive(Default)]
pub struct WatchState {
    entries: HashMap<PathBuf, WatchEntry>,
    recorded: HashSet<String>,
    primed: bool,
}

impl WatchState {
    pub fn record_own_output(&mut self, path: &Path) {
        self.recorded.insert(normalize_watch_key(path));
    }

    pub fn merge_recorded(&mut self, paths: &HashSet<String>) {
        self.recorded.extend(paths.iter().cloned());
    }

    pub fn scan(&mut self, dir: &Path) -> Vec<PathBuf> {
        let first = !self.primed;
        let mut ready = Vec::new();
        let mut present = HashSet::new();
        let Ok(read_dir) = std::fs::read_dir(dir) else {
            return ready;
        };

        for entry in read_dir.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else { continue };
            if !ft.is_file() || is_own_output(&path, &self.recorded) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let size = meta.len();
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            present.insert(path.clone());

            match self.entries.get_mut(&path) {
                Some(prev) => {
                    if prev.size != size || prev.mtime_ns != mtime_ns {
                        prev.size = size;
                        prev.mtime_ns = mtime_ns;
                        prev.stable = 0;
                        prev.initial = false;
                        prev.emitted = false;
                    } else if !prev.initial && !prev.emitted {
                        prev.stable = prev.stable.saturating_add(1);
                        if prev.stable >= 2 && !is_file_locked(&path) {
                            prev.emitted = true;
                            ready.push(path);
                        }
                    }
                }
                None => {
                    self.entries.insert(
                        path,
                        WatchEntry {
                            size,
                            mtime_ns,
                            stable: 0,
                            initial: first,
                            emitted: false,
                        },
                    );
                }
            }
        }

        self.entries.retain(|path, _| present.contains(path));
        self.primed = true;
        ready
    }
}

#[derive(Default)]
struct WatcherInner {
    generation: u64,
    enabled: bool,
    folder: String,
    active: bool,
    last_error: Option<String>,
}

#[derive(Clone, Default)]
pub struct WatcherManager {
    inner: Arc<Mutex<WatcherInner>>,
    recorded: Arc<Mutex<HashSet<String>>>,
}

impl WatcherManager {
    pub fn status(&self) -> Value {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        json!({
            "enabled": g.enabled,
            "folder": g.folder,
            "active": g.active,
            "error": g.last_error,
        })
    }

    pub fn sync(&self, app: &AppHandle, enabled: bool, folder: &str) -> Result<Value, String> {
        let trimmed = folder.trim().to_string();
        let gen = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.enabled == enabled && g.folder == trimmed && (g.active || !enabled) {
                return Ok(json!({
                    "enabled": g.enabled,
                    "folder": g.folder,
                    "active": g.active,
                    "error": g.last_error,
                }));
            }
            g.generation = g.generation.saturating_add(1);
            g.enabled = enabled;
            g.folder = trimmed.clone();
            g.last_error = None;
            g.active = false;
            g.generation
        };

        if !enabled {
            return Ok(self.status());
        }
        if trimmed.is_empty() {
            return Ok(self.status());
        }
        if !Path::new(&trimmed).is_dir() {
            let msg = format!("Watch folder does not exist: {trimmed}");
            self.inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_error = Some(msg.clone());
            return Err(msg);
        }

        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.generation == gen {
                g.active = true;
            }
        }

        let app_handle = app.clone();
        let inner = self.inner.clone();
        let recorded = self.recorded.clone();
        let watch_dir = trimmed;

        std::thread::Builder::new()
            .name("fps-watch-folder".into())
            .spawn(move || {
                let mut state = WatchState::default();
                loop {
                    if inner.lock().unwrap_or_else(|e| e.into_inner()).generation != gen {
                        return;
                    }
                    {
                        let rec = recorded.lock().unwrap_or_else(|e| e.into_inner());
                        state.merge_recorded(&rec);
                    }
                    let ready = state.scan(Path::new(&watch_dir));
                    for src in ready {
                        if inner.lock().unwrap_or_else(|e| e.into_inner()).generation != gen {
                            return;
                        }
                        let src_str = src.to_string_lossy().into_owned();
                        let _ = app_handle.emit(
                            "fps://watch-event",
                            json!({ "kind": "queued", "path": src_str }),
                        );
                        let settings = load_fps_settings();
                        let req = match build_patch_request_from_settings(&src, &settings, true) {
                            Ok(r) => r,
                            Err(err) => {
                                let _ = app_handle.emit(
                                    "fps://watch-event",
                                    json!({ "kind": "error", "path": src_str, "error": err }),
                                );
                                continue;
                            }
                        };
                        let _ = app_handle.emit(
                            "fps://watch-event",
                            json!({ "kind": "patching", "path": src_str }),
                        );
                        match run_patch_in_process(Some(&app_handle), &req, &settings) {
                            Ok(res) => {
                                if let Some(out) = extract_patch_output(&res) {
                                    state.record_own_output(&out);
                                    recorded
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .insert(normalize_watch_key(&out));
                                    let out_str = out.to_string_lossy().into_owned();
                                    let _ = app_handle.emit(
                                        "fps://watch-event",
                                        json!({
                                            "kind": "done",
                                            "path": src_str,
                                            "output": out_str,
                                        }),
                                    );
                                    if settings.notify_done == "toast" {
                                        let name = out
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("video");
                                        show_windows_toast(
                                            "X1T Watch Folder",
                                            &format!("Patched: {name}"),
                                        );
                                    }
                                } else {
                                    let err = res
                                        .get("files")
                                        .and_then(Value::as_array)
                                        .and_then(|a| a.first())
                                        .and_then(|f| f.get("error"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("Patch failed")
                                        .to_string();
                                    let _ = app_handle.emit(
                                        "fps://watch-event",
                                        json!({ "kind": "error", "path": src_str, "error": err }),
                                    );
                                }
                            }
                            Err(err) => {
                                let _ = app_handle.emit(
                                    "fps://watch-event",
                                    json!({ "kind": "error", "path": src_str, "error": err }),
                                );
                            }
                        }
                    }

                    for _ in 0..6 {
                        if inner.lock().unwrap_or_else(|e| e.into_inner()).generation != gen {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            })
            .map_err(|e| format!("failed to start watcher thread: {e}"))?;

        Ok(self.status())
    }

    pub fn record_output(&self, path: &Path) {
        self.recorded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(normalize_watch_key(path));
    }
}

pub fn explorer_quick_patch_command(exe: &Path) -> String {
    format!("\"{}\" --quick-patch \"%1\"", shell_path(exe).display())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    QuickPatch(PathBuf),
    FocusMain,
    Ignore,
}

fn strip_matching_quotes(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

pub fn parse_quick_patch_arg<I, S>(args: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg.as_ref() == "--quick-patch" {
            return iter
                .next()
                .map(|v| strip_matching_quotes(v.as_ref()).trim().to_string())
                .filter(|v| !v.is_empty() && !v.starts_with('-'))
                .map(PathBuf::from);
        }
    }
    None
}

pub fn resolve_cli_path(path: &Path, cwd: &str) -> PathBuf {
    if path.is_absolute() || cwd.trim().is_empty() {
        path.to_path_buf()
    } else {
        PathBuf::from(cwd.trim()).join(path)
    }
}

pub fn parse_cli_action<I, S>(args: I, cwd: &str) -> CliAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let collected: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    if let Some(target) = parse_quick_patch_arg(&collected) {
        return CliAction::QuickPatch(resolve_cli_path(&target, cwd));
    }
    if collected.iter().skip(1).any(|a| a == "--minimized") {
        return CliAction::Ignore;
    }
    CliAction::FocusMain
}

const EXPLORER_EXTENSIONS: [&str; 4] = ["mp4", "mov", "m4v", "mkv"];
const EXPLORER_LABEL: &str = "Quick Patch with X1T";

pub fn is_explorer_menu_installed() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        for ext in EXPLORER_EXTENSIONS {
            let key = format!(
                r"HKCU\Software\Classes\SystemFileAssociations\.{ext}\shell\X1THubQuickPatch\command"
            );
            let Ok(out) = Command::new("reg")
                .args(["query", &key, "/ve"])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
            else {
                return false;
            };
            if !out.status.success() {
                return false;
            }
            if !String::from_utf8_lossy(&out.stdout).contains("--quick-patch") {
                return false;
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn set_explorer_menu(enabled: bool) -> Result<bool, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe_clean = shell_path(&exe);
        let cmd = explorer_quick_patch_command(&exe_clean);
        let icon = format!("\"{}\",0", exe_clean.display());

        for ext in EXPLORER_EXTENSIONS {
            let base = format!(
                r"HKCU\Software\Classes\SystemFileAssociations\.{ext}\shell\X1THubQuickPatch"
            );
            if enabled {
                let s1 = Command::new("reg")
                    .args([
                        "add",
                        &base,
                        "/ve",
                        "/t",
                        "REG_SZ",
                        "/d",
                        EXPLORER_LABEL,
                        "/f",
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .map_err(|e| e.to_string())?;
                if !s1.success() {
                    return Err(format!("reg add failed for .{ext}"));
                }
                let s2 = Command::new("reg")
                    .args([
                        "add", &base, "/v", "Icon", "/t", "REG_SZ", "/d", &icon, "/f",
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .map_err(|e| e.to_string())?;
                if !s2.success() {
                    return Err(format!("reg add icon failed for .{ext}"));
                }
                let s3 = Command::new("reg")
                    .args([
                        "add",
                        &format!(r"{base}\command"),
                        "/ve",
                        "/t",
                        "REG_SZ",
                        "/d",
                        &cmd,
                        "/f",
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .map_err(|e| e.to_string())?;
                if !s3.success() {
                    return Err(format!("reg add command failed for .{ext}"));
                }
            } else {
                let _ = Command::new("reg")
                    .args(["delete", &base, "/f"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status();
            }
        }
        Ok(enabled)
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err("Explorer context menu is Windows-only".into())
    }
}

fn execute_quick_patch(app: Option<&AppHandle>, target: &Path) -> i32 {
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("video");
    let src_str = target.to_string_lossy().into_owned();
    if !target.is_file() || !is_supported_video(target) {
        let msg = format!("Unsupported or missing video: {}", target.display());
        eprintln!("{msg}");
        if let Some(app_handle) = app {
            let _ = app_handle.emit(
                "fps://watch-event",
                json!({ "kind": "error", "path": src_str, "error": msg }),
            );
        }
        show_windows_toast("X1T Quick Patch Failed", &msg);
        return 1;
    }

    let settings = load_fps_settings();
    let result = build_patch_request_from_settings(target, &settings, false)
        .and_then(|req| run_patch_in_process(app, &req, &settings));

    match result {
        Ok(val) => {
            if let Some(out) = extract_patch_output(&val) {
                let out_name = out.file_name().and_then(|n| n.to_str()).unwrap_or(name);
                if let Some(app_handle) = app {
                    app_handle.state::<WatcherManager>().record_output(&out);
                    let _ = app_handle.emit(
                        "fps://watch-event",
                        json!({
                            "kind": "done",
                            "path": src_str,
                            "output": out.to_string_lossy().into_owned(),
                        }),
                    );
                }
                println!("Patched: {}", out.display());
                show_windows_toast("X1T Quick Patch", &format!("Complete: {out_name}"));
                0
            } else {
                let err = val
                    .get("files")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(|f| f.get("error"))
                    .and_then(Value::as_str)
                    .unwrap_or("Patch failed");
                eprintln!("Quick patch failed: {err}");
                if let Some(app_handle) = app {
                    let _ = app_handle.emit(
                        "fps://watch-event",
                        json!({ "kind": "error", "path": src_str, "error": err }),
                    );
                }
                show_windows_toast("X1T Quick Patch Failed", &format!("{name}: {err}"));
                1
            }
        }
        Err(err) => {
            eprintln!("Quick patch failed: {err}");
            if let Some(app_handle) = app {
                let _ = app_handle.emit(
                    "fps://watch-event",
                    json!({ "kind": "error", "path": src_str, "error": err }),
                );
            }
            show_windows_toast("X1T Quick Patch Failed", &format!("{name}: {err}"));
            1
        }
    }
}

pub fn run_quick_patch_cli(target: &Path) -> i32 {
    execute_quick_patch(None, target)
}

pub fn run_quick_patch_in_app(app: &AppHandle, target: &Path) -> i32 {
    execute_quick_patch(Some(app), target)
}

pub fn copy_file_to_clipboard(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let real = shell_path(&std::fs::canonicalize(path).map_err(|e| e.to_string())?);
        if !real.is_file() {
            return Err("file does not exist".into());
        }
        const SCRIPT: &str = "\
$ErrorActionPreference = 'Stop'\n\
Add-Type -AssemblyName System.Windows.Forms\n\
$p = $env:X1T_CLIP_PATH\n\
if (-not (Test-Path -LiteralPath $p)) { exit 1 }\n\
$data = New-Object System.Windows.Forms.DataObject\n\
$list = New-Object System.Collections.Specialized.StringCollection\n\
[void]$list.Add($p)\n\
$data.SetFileDropList($list)\n\
$data.SetText($p)\n\
[System.Windows.Forms.Clipboard]::SetDataObject($data, $true)";

        let out = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                SCRIPT,
            ])
            .env("X1T_CLIP_PATH", real.to_string_lossy().as_ref())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("clipboard failed: {e}"))?;
        if !out.status.success() {
            return Err("failed to set Windows clipboard".into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("clipboard file drop is Windows-only".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_patch_request_honoring_settings_and_watch_auto_rename() {
        let settings = FpsSettings {
            strategy: "zilem-mobile".into(),
            last_preset: "120 FPS".into(),
            custom_timescale: 90000,
            platform_profile: "tiktok".into(),
            output_dir: r"C:\Out".into(),
            filename_template: "{name}_X1T".into(),
            use_filename_template: true,
            overwrite: true,
            auto_normalize_audio: true,
            auto_fix_codec: true,
            auto_fix_vfr: false,
            auto_cap_bitrate: true,
            auto_cap_resolution: false,
            fix_color_tag: true,
            scrub_metadata: true,
            ..FpsSettings::default()
        };
        let req = build_patch_request_from_settings(Path::new(r"C:\In\clip.mp4"), &settings, true)
            .expect("request");
        assert_eq!(req.timescale, 120_000);
        assert_eq!(req.out_dir, PathBuf::from(r"C:\Out"));
        assert_eq!(req.filename_template, "{name}_X1T");
        assert!(req.auto_rename);
        assert!(!req.overwrite);
        assert!(req.auto_normalize_audio);
        assert!(req.auto_fix_codec);
        assert!(!req.auto_fix_vfr);
        assert!(req.auto_cap_bitrate);
        assert!(!req.auto_cap_resolution);
        assert!(req.fix_color_tag);
        assert!(req.scrub_metadata);
    }

    #[test]
    fn builds_custom_timescale_request_when_preset_is_custom() {
        let settings = FpsSettings {
            strategy: "zilem-v3".into(),
            last_preset: "Custom".into(),
            custom_timescale: 90000,
            overwrite: true,
            ..FpsSettings::default()
        };
        let req = build_patch_request_from_settings(Path::new(r"C:\In\clip.mp4"), &settings, false)
            .expect("request");
        assert_eq!(req.timescale, 90_000);
        assert!(req.overwrite);
        assert!(!req.auto_rename);
    }

    #[test]
    fn extracts_patch_output_when_ok() {
        let ok_res = json!({
            "ok": true,
            "files": [{ "input": "a.mp4", "ok": true, "output": "C:\\Out\\a_X1T.mp4", "error": null }]
        });
        assert_eq!(
            extract_patch_output(&ok_res),
            Some(PathBuf::from(r"C:\Out\a_X1T.mp4"))
        );
        let err_res = json!({
            "ok": false,
            "files": [{ "input": "a.mp4", "ok": false, "output": null, "error": "boom" }]
        });
        assert_eq!(extract_patch_output(&err_res), None);
    }

    #[test]
    fn watch_state_ignores_backlog_own_outputs_and_waits_for_settle() {
        let dir =
            std::env::temp_dir().join(format!("x1t-watch-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let old_clip = dir.join("old.mp4");
        let own_x1t = dir.join("clip_X1T.mp4");
        let own_ts = dir.join("clip_ts60000 (1).mp4");
        let own_fps = dir.join("clip_tiktok_60fps.mp4");
        let preflight = dir.join("clip.preflight.mp4");
        std::fs::write(&old_clip, b"old").unwrap();
        std::fs::write(&own_x1t, b"x1t").unwrap();
        std::fs::write(&own_ts, b"ts").unwrap();
        std::fs::write(&own_fps, b"fps").unwrap();
        std::fs::write(&preflight, b"pre").unwrap();

        let mut state = WatchState::default();
        assert!(
            state.scan(&dir).is_empty(),
            "initial prime must emit nothing"
        );

        let fresh = dir.join("render.mp4");
        let custom_out = dir.join("custom_export_name.mp4");
        std::fs::write(&fresh, b"v1").unwrap();
        std::fs::write(&custom_out, b"out").unwrap();
        state.record_own_output(&custom_out);

        assert!(
            state.scan(&dir).is_empty(),
            "first sight must wait to settle"
        );
        assert!(state.scan(&dir).is_empty(), "first stable scan still waits");
        let ready = state.scan(&dir);
        assert_eq!(ready, vec![fresh.clone()]);
        assert!(
            state.scan(&dir).is_empty(),
            "already emitted must not repeat"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recognizes_own_outputs_and_allows_raw_videos() {
        let recorded = HashSet::new();
        assert!(is_own_output(Path::new(r"C:\W\clip_X1T.mp4"), &recorded));
        assert!(is_own_output(
            Path::new(r"C:\W\clip_ts60000 (1).mp4"),
            &recorded
        ));
        assert!(is_own_output(
            Path::new(r"C:\W\clip_tiktok_60fps.mp4"),
            &recorded
        ));
        assert!(is_own_output(
            Path::new(r"C:\W\clip_zilem (2).mp4"),
            &recorded
        ));
        assert!(is_own_output(
            Path::new(r"C:\W\clip.preflight.mp4"),
            &recorded
        ));
        assert!(is_own_output(Path::new(r"C:\W\clip.colr.mp4"), &recorded));
        assert!(is_own_output(Path::new(r"C:\W\clip.mp4.part"), &recorded));
        assert!(is_own_output(Path::new(r"C:\W\render.tmp.mp4"), &recorded));
        assert!(is_own_output(Path::new(r"C:\W\render.part.mp4"), &recorded));
        assert!(!is_own_output(Path::new(r"C:\W\part1_raw.mp4"), &recorded));
        assert!(!is_own_output(
            Path::new(r"C:\W\gameplay_60_raw.mp4"),
            &recorded
        ));
        assert!(!is_own_output(Path::new(r"C:\W\capture.mkv"), &recorded));
    }

    #[test]
    fn watch_state_allows_settled_readonly_file() {
        let dir =
            std::env::temp_dir().join(format!("x1t-watch-ro-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut state = WatchState::default();
        assert!(state.scan(&dir).is_empty());

        let ro_file = dir.join("readonly_clip.mp4");
        std::fs::write(&ro_file, b"readonly").unwrap();
        let mut perms = std::fs::metadata(&ro_file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&ro_file, perms).unwrap();

        assert!(state.scan(&dir).is_empty());
        assert!(state.scan(&dir).is_empty());
        let ready = state.scan(&dir);

        let mut reset_perms = std::fs::metadata(&ro_file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        reset_perms.set_readonly(false);
        let _ = std::fs::set_permissions(&ro_file, reset_perms);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(ready, vec![ro_file]);
    }

    #[test]
    fn formats_explorer_quick_patch_command_and_parses_arg() {
        let cmd = explorer_quick_patch_command(Path::new(r"C:\Apps\X1T Hub.exe"));
        assert_eq!(cmd, r#""C:\Apps\X1T Hub.exe" --quick-patch "%1""#);
        assert_eq!(
            parse_quick_patch_arg(["X1T Hub.exe", "--quick-patch", r"C:\v.mp4"]),
            Some(PathBuf::from(r"C:\v.mp4"))
        );
        assert_eq!(parse_quick_patch_arg(["X1T Hub.exe"]), None);
        assert_eq!(
            parse_quick_patch_arg(["X1T Hub.exe", "--quick-patch"]),
            None
        );
    }

    #[test]
    fn parses_cli_actions_and_resolves_relative_paths_against_cwd() {
        assert_eq!(
            parse_cli_action(
                ["x1t-hub.exe", "--quick-patch", r"clips\clip 1.mp4"],
                r"C:\Users\demo\Videos",
            ),
            CliAction::QuickPatch(PathBuf::from(r"C:\Users\demo\Videos").join(r"clips\clip 1.mp4"))
        );
        assert_eq!(
            parse_cli_action(
                ["x1t-hub.exe", "--quick-patch", r#""D:\Media\my video.mp4""#],
                r"C:\Other",
            ),
            CliAction::QuickPatch(PathBuf::from(r"D:\Media\my video.mp4"))
        );
        assert_eq!(
            parse_cli_action(["x1t-hub.exe"], r"C:\Users\demo"),
            CliAction::FocusMain
        );
        assert_eq!(
            parse_cli_action(["x1t-hub.exe", "--minimized"], r"C:\Users\demo"),
            CliAction::Ignore
        );
    }

    #[test]
    fn build_patch_request_distinguishes_explicit_source_dir_from_default() {
        let settings = FpsSettings {
            output_dir: r"C:\Users\demo\Videos\tiktok".into(),
            ..FpsSettings::default()
        };
        let make_spec = |output_dir| PatchCliSpec {
            path: r"C:\Temp\clip.mp4",
            strategy: "x1t-haze",
            haze_mode: None,
            fps: Some(60),
            timescale: None,
            profile: Some("tiktok"),
            output_dir,
            template: None,
            overwrite: false,
            normalize_audio: false,
            fix_codec: false,
            fix_vfr: false,
            cap_bitrate: false,
            cap_resolution: false,
            tag_bt709: false,
            scrub_metadata: false,
        };

        let req_empty = build_patch_request(&make_spec(Some("")), &settings).expect("empty dir");
        assert_eq!(req_empty.out_dir, PathBuf::from(r"C:\Temp"));

        let req_ws = build_patch_request(&make_spec(Some("   ")), &settings).expect("ws dir");
        assert_eq!(req_ws.out_dir, PathBuf::from(r"C:\Temp"));

        let req_none = build_patch_request(&make_spec(None), &settings).expect("none dir");
        assert_eq!(
            req_none.out_dir,
            PathBuf::from(r"C:\Users\demo\Videos\tiktok")
        );

        let req_custom =
            build_patch_request(&make_spec(Some(r"D:\custom_out")), &settings).expect("custom");
        assert_eq!(req_custom.out_dir, PathBuf::from(r"D:\custom_out"));
    }

    #[test]
    fn update_stage_from_log_preserves_2pass_labels() {
        let mut stage = String::from("Preparing");
        update_stage_from_log(
            &mut stage,
            "Encoding with X1T Haze Pass 1/2 (libx264 faster, 16617k ABR)...",
        );
        assert_eq!(stage, "x264 Pass 1/2");

        update_stage_from_log(&mut stage, "[libx264 @ 000001e4a412a040] using SAR=1/1");
        assert_eq!(stage, "x264 Pass 1/2");

        update_stage_from_log(
            &mut stage,
            "Encoding with X1T Haze Pass 2/2 (libx264 faster, 16617k ABR, AAC 164k)...",
        );
        assert_eq!(stage, "x264 Pass 2/2");

        update_stage_from_log(&mut stage, "[libx264 @ 0000013fa38000c0] kb/s:16385.43");
        assert_eq!(stage, "x264 Pass 2/2");

        update_stage_from_log(&mut stage, "Executing X1T Haze...");
        assert_eq!(stage, "Patching MP4");

        let mut single_pass = String::from("Preparing");
        update_stage_from_log(&mut single_pass, "Encoding with libx264 CRF 18...");
        assert_eq!(single_pass, "CPU x264");
    }

    #[test]
    fn build_patch_request_maps_haze_mode_and_rejects_invalid() {
        let settings = FpsSettings::default();
        let make_spec = |haze_mode| PatchCliSpec {
            path: r"C:\Temp\clip.mp4",
            strategy: "x1t-haze",
            haze_mode,
            fps: Some(60),
            timescale: None,
            profile: Some("tiktok"),
            output_dir: Some(""),
            template: None,
            overwrite: false,
            normalize_audio: false,
            fix_codec: false,
            fix_vfr: false,
            cap_bitrate: false,
            cap_resolution: false,
            tag_bt709: false,
            scrub_metadata: false,
        };

        assert_eq!(
            build_patch_request(&make_spec(None), &settings)
                .expect("default haze mode")
                .haze_mode,
            HazeMode::Cpu2Pass
        );
        assert_eq!(
            build_patch_request(&make_spec(Some("direct")), &settings)
                .expect("direct haze mode")
                .haze_mode,
            HazeMode::Direct
        );
        assert_eq!(
            build_patch_request(&make_spec(Some("nvenc")), &settings)
                .expect("nvenc haze mode")
                .haze_mode,
            HazeMode::Nvenc
        );
        assert_eq!(
            build_patch_request(&make_spec(Some("cpu-2pass")), &settings)
                .expect("cpu-2pass haze mode")
                .haze_mode,
            HazeMode::Cpu2Pass
        );
        assert!(build_patch_request(&make_spec(Some("invalid")), &settings).is_err());
    }

    #[test]
    fn update_stage_from_log_handles_3_haze_modes_and_nvenc_fallback() {
        let mut direct_stage = String::from("Preparing");
        update_stage_from_log(
            &mut direct_stage,
            "Direct Patch: executing X1T Haze without re-encoding...",
        );
        assert_eq!(direct_stage, "Direct Patch");

        let mut nvenc_stage = String::from("Preparing");
        update_stage_from_log(
            &mut nvenc_stage,
            "Encoding with X1T Haze (GPU NVENC 16617k)...",
        );
        assert_eq!(nvenc_stage, "GPU NVENC");

        update_stage_from_log(
            &mut nvenc_stage,
            "Stream #0:0 -> #0:0 (h264 (native) -> h264 (h264_nvenc))",
        );
        assert_eq!(nvenc_stage, "GPU NVENC");

        update_stage_from_log(
            &mut nvenc_stage,
            "NVENC failed/unavailable (h264_nvenc exited with code 1) — falling back to CPU x264 2-pass",
        );
        assert_eq!(nvenc_stage, "NVENC -> CPU Fallback");

        // Late h264_nvenc / libx264 lines must not overwrite fallback label
        update_stage_from_log(&mut nvenc_stage, "[h264_nvenc @ 0x01] closed");
        assert_eq!(nvenc_stage, "NVENC -> CPU Fallback");
        update_stage_from_log(&mut nvenc_stage, "[libx264 @ 0x02] info");
        assert_eq!(nvenc_stage, "NVENC -> CPU Fallback");

        update_stage_from_log(
            &mut nvenc_stage,
            "Encoding with X1T Haze Pass 1/2 (libx264 faster, 16617k ABR)...",
        );
        assert_eq!(nvenc_stage, "x264 Pass 1/2");
        update_stage_from_log(&mut nvenc_stage, "[libx264 @ 0x03] using SAR=1/1");
        assert_eq!(nvenc_stage, "x264 Pass 1/2");
        update_stage_from_log(
            &mut nvenc_stage,
            "Encoding with X1T Haze Pass 2/2 (libx264 faster, 16617k ABR, AAC 164k)...",
        );
        assert_eq!(nvenc_stage, "x264 Pass 2/2");
        update_stage_from_log(&mut nvenc_stage, "Executing X1T Haze...");
        assert_eq!(nvenc_stage, "Patching MP4");
    }
}
