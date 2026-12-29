use crate::batch_queue::{self, BatchJob, BatchQueueManager, GpuStats};
use crate::blur_tools::{self, BlurJobManager, BlurSettings};
use crate::clip_fix::{
    self, ClipFixMediaProbe, ClipFixSettings, HdrPreviewPair, HdrPreviewRequest, HdrToSdrRequest,
    LayoutPreviewRequest, LoopExportRequest, ProbeClipFixRequest, VerticalLayoutRequest,
};
use crate::fps_tools::{self, shell_path, PatchCliSpec, WatcherManager};
use crate::smooth_tools;
use crate::subtitles::{self, WhisperRuntimeStatus};
use crate::ud::{self, AppState, CREATE_NO_WINDOW};
use crate::updates;
use crate::video_tools::JobKind;
use crate::workflow::{self, CompareFramesResult, WorkflowWatcherManager, WorkflowWatcherStatus};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use x1t_core::fps_types::{UndoResponse, VALID_PROFILES};
use x1t_core::history::load_history;
use x1t_core::settings::FpsSettings;

pub fn ud_bridge_from_state(state: &AppState) -> Option<(u16, String)> {
    let port = state
        .runtime
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .port?;
    Some((port, state.token.clone()))
}

pub fn fps_probe_in_process(
    app: Option<&AppHandle>,
    path: &Path,
    profile: Option<&str>,
) -> Result<Value, String> {
    let prof = profile
        .filter(|p| VALID_PROFILES.contains(p))
        .unwrap_or("tiktok");
    let settings = FpsSettings::load(None);
    let ff_dir = fps_tools::resolve_ffmpeg_dir(app, &settings);
    let bundle =
        x1t_fps::probe_and_score(path, Some(prof), ff_dir.as_deref()).map_err(|e| e.to_string())?;
    serde_json::to_value(&bundle).map_err(|e| e.to_string())
}

pub fn fps_history_in_process(
    limit: Option<u32>,
    history_path: Option<&Path>,
) -> Result<Value, String> {
    let n = limit.unwrap_or(20).clamp(1, 100) as usize;
    let jobs = load_history(history_path, n);
    serde_json::to_value(&jobs).map_err(|e| e.to_string())
}

pub fn fps_get_settings_in_process(settings_path: Option<&Path>) -> Result<Value, String> {
    let settings = FpsSettings::load(settings_path);
    serde_json::to_value(&settings).map_err(|e| e.to_string())
}

pub fn fps_set_settings_in_process(
    patch: Value,
    settings_path: Option<&Path>,
) -> Result<Value, String> {
    let obj = patch
        .as_object()
        .ok_or_else(|| "settings patch must be a JSON object".to_string())?;
    let mut settings = FpsSettings::load(settings_path);
    settings.apply_json_patch(obj).map_err(|e| e.to_string())?;
    settings.save(settings_path).map_err(|e| e.to_string())?;
    let reloaded = FpsSettings::load(settings_path);
    serde_json::to_value(&reloaded).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn ud_bridge(state: State<'_, AppState>) -> Option<(u16, String)> {
    ud_bridge_from_state(&state)
}

#[tauri::command]
pub async fn checker_inspect(
    url: String,
    cookies_file: Option<String>,
    cookie: Option<String>,
    timeout: Option<f64>,
    retries: Option<u32>,
) -> Result<Value, String> {
    let cf = cookies_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let ch = cookie
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let cookies =
        x1t_checker::load_cookies(cf.as_deref(), ch.as_deref()).map_err(|e| e.to_string())?;
    let opts = x1t_checker::InspectOptions {
        cookies_file: cf,
        cookie_header: ch,
        cookies,
        timeout_secs: timeout.map(|t| t.clamp(5.0, 120.0)).unwrap_or(30.0),
        retries: retries.map(|r| r.min(5)).unwrap_or(1),
    };
    let result = x1t_checker::inspect_tiktok(&url, &opts)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_value(&result).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn checker_download(url: String, out: String) -> Result<String, String> {
    x1t_checker::download_cdn(&url, Path::new(&out))
        .await
        .map_err(|e| e.to_string())?;
    Ok(out)
}

#[tauri::command]
pub async fn checker_best_times(
    handle: String,
    cookies_file: Option<String>,
) -> Result<Value, String> {
    let yt_dlp = x1t_ud::yt_dlp_manager::locate_ytdlp_default().ok_or_else(|| {
        "yt-dlp executable was not found in managed bin, sidecars/bin, or PATH.".to_string()
    })?;
    let cf = cookies_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let report = x1t_checker::fetch_best_times(&yt_dlp, &handle, 24, cf.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_value(&report).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FpsPatchOpts {
    pub path: String,
    pub strategy: String,
    pub haze_mode: Option<String>,
    pub fps: Option<u32>,
    pub timescale: Option<u32>,
    pub profile: Option<String>,
    pub output_dir: Option<String>,
    pub template: Option<String>,
    pub overwrite: Option<bool>,
    pub normalize_audio: Option<bool>,
    pub fix_codec: Option<bool>,
    pub fix_vfr: Option<bool>,
    pub cap_bitrate: Option<bool>,
    pub cap_resolution: Option<bool>,
    pub tag_bt709: Option<bool>,
    pub scrub_metadata: Option<bool>,
}

#[tauri::command]
pub async fn fps_patch(
    app: AppHandle,
    watcher: State<'_, WatcherManager>,
    opts: FpsPatchOpts,
) -> Result<Value, String> {
    let settings = fps_tools::load_fps_settings();
    let req = fps_tools::build_patch_request(
        &PatchCliSpec {
            path: &opts.path,
            strategy: &opts.strategy,
            haze_mode: opts.haze_mode.as_deref(),
            fps: opts.fps,
            timescale: opts.timescale,
            profile: opts.profile.as_deref(),
            output_dir: opts.output_dir.as_deref(),
            template: opts.template.as_deref(),
            overwrite: opts.overwrite.unwrap_or(false),
            normalize_audio: opts.normalize_audio.unwrap_or(false),
            fix_codec: opts.fix_codec.unwrap_or(false),
            fix_vfr: opts.fix_vfr.unwrap_or(false),
            cap_bitrate: opts.cap_bitrate.unwrap_or(false),
            cap_resolution: opts.cap_resolution.unwrap_or(false),
            tag_bt709: opts.tag_bt709.unwrap_or(false),
            scrub_metadata: opts.scrub_metadata.unwrap_or(false),
        },
        &settings,
    )?;

    let joined = tauri::async_runtime::spawn_blocking(move || {
        fps_tools::run_patch_in_process(Some(&app), &req, &settings)
    })
    .await;
    let res = match joined {
        Ok(Ok(value)) => value,
        Ok(Err(err)) => return Err(err),
        Err(err) => return Err(err.to_string()),
    };
    if let Some(out) = fps_tools::extract_patch_output(&res) {
        watcher.record_output(&out);
    }
    Ok(res)
}

#[tauri::command]
pub async fn fps_probe(
    app: AppHandle,
    path: String,
    profile: Option<String>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        fps_probe_in_process(Some(&app), Path::new(&path), profile.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fps_history(limit: Option<u32>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || fps_history_in_process(limit, None))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fps_undo(job_id: Option<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let id = job_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let job = x1t_fps::undo_job(id, None).map_err(|e| e.to_string())?;
        let resp = UndoResponse {
            ok: true,
            command: "undo".into(),
            output: job.output.clone(),
            job,
        };
        serde_json::to_value(&resp).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fps_get_settings() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(|| fps_get_settings_in_process(None))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fps_set_settings(patch: Value) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || fps_set_settings_in_process(patch, None))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn fps_watcher_sync(
    app: AppHandle,
    watcher: State<'_, WatcherManager>,
    enabled: bool,
    folder: String,
) -> Result<Value, String> {
    watcher.sync(&app, enabled, &folder)
}

#[tauri::command]
pub fn fps_watcher_status(watcher: State<'_, WatcherManager>) -> Value {
    watcher.status()
}

#[tauri::command]
pub async fn fps_explorer_menu_status() -> bool {
    tauri::async_runtime::spawn_blocking(fps_tools::is_explorer_menu_installed)
        .await
        .unwrap_or(false)
}

#[tauri::command]
pub async fn fps_explorer_menu_set(enabled: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || fps_tools::set_explorer_menu(enabled))
        .await
        .map_err(|e| e.to_string())?
}

const TIKTOK_STUDIO_UPLOAD_URL: &str = "https://www.tiktok.com/tiktokstudio/upload";

#[tauri::command]
pub async fn open_tiktok_studio(app: AppHandle, path: Option<String>) -> Result<Value, String> {
    let candidate = path.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    let copied_path = if let Some(ref file_path) = candidate {
        let p = PathBuf::from(file_path);
        if p.is_file() {
            let p_clone = p.clone();
            let ok = tauri::async_runtime::spawn_blocking(move || {
                fps_tools::copy_file_to_clipboard(&p_clone)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
            .is_ok();
            if ok {
                Some(shell_path(&p).to_string_lossy().into_owned())
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    app.opener()
        .open_url(TIKTOK_STUDIO_UPLOAD_URL, None::<&str>)
        .map_err(|e| e.to_string())?;

    Ok(json!({
        "opened": true,
        "url": TIKTOK_STUDIO_UPLOAD_URL,
        "copiedPath": copied_path,
    }))
}

#[tauri::command]
pub fn overlay_start(app: AppHandle, panel: bool) -> Result<(), String> {
    let exe = ud::resolve_asset(&app, "overlay/x1t-overlay.exe")
        .ok_or_else(|| "missing sidecars/overlay/x1t-overlay.exe".to_string())?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(exe.parent().unwrap_or(Path::new(".")));
    if panel {
        cmd.arg("--panel");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to start overlay: {e}"))
}

fn is_overlay_running() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let Ok(out) = Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq x1t-overlay.exe", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        else {
            return false;
        };
        String::from_utf8_lossy(&out.stdout)
            .to_ascii_lowercase()
            .contains("x1t-overlay.exe")
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[tauri::command]
pub async fn overlay_running() -> bool {
    tauri::async_runtime::spawn_blocking(is_overlay_running)
        .await
        .unwrap_or(false)
}

#[tauri::command]
pub async fn overlay_stop() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let status = Command::new("taskkill")
                .args(["/IM", "x1t-overlay.exe", "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map_err(|e| e.to_string())?;
            if !status.success() && is_overlay_running() {
                let _ = Command::new("powershell")
                    .args([
                        "-NoProfile",
                        "-WindowStyle",
                        "Hidden",
                        "-Command",
                        "Start-Process taskkill -ArgumentList '/IM','x1t-overlay.exe','/F' -Verb RunAs -WindowStyle Hidden -Wait",
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .map_err(|e| e.to_string())?;
            }
            if is_overlay_running() {
                return Err("Overlay is still running (elevation cancelled or failed).".into());
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) fn overlay_ini_path(app: &AppHandle) -> Result<PathBuf, String> {
    let exe = ud::resolve_asset(app, "overlay/x1t-overlay.exe")
        .ok_or_else(|| "missing sidecars/overlay/x1t-overlay.exe".to_string())?;
    Ok(exe
        .parent()
        .unwrap_or(Path::new("."))
        .join("x1t-overlay.ini"))
}

#[tauri::command]
pub fn overlay_get_config(app: AppHandle) -> Result<Value, String> {
    let path = overlay_ini_path(&app)?;
    crate::overlay_profiles::read_ini_config_value(&path)
}

#[tauri::command]
pub fn overlay_save_config(app: AppHandle, cfg: Value) -> Result<Value, String> {
    let path = overlay_ini_path(&app)?;
    crate::overlay_profiles::save_active_config_at(&path, &cfg)
}

#[tauri::command]
pub async fn pick_videos(app: AppHandle) -> Option<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let picked = app
            .dialog()
            .file()
            .add_filter("Video files", &["mp4", "mov", "m4v", "mkv", "webm"])
            .blocking_pick_files()?;
        Some(
            picked
                .into_iter()
                .filter_map(|p| p.into_path().ok())
                .map(|p| shell_path(&p).to_string_lossy().into_owned())
                .collect(),
        )
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle, current: Option<String>) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file();
        if let Some(dir) = current.filter(|d| Path::new(d).is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        let picked = dialog.blocking_pick_folder()?;
        picked
            .into_path()
            .ok()
            .map(|p| shell_path(&p).to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn pick_cookies_file(app: AppHandle) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let picked = app
            .dialog()
            .file()
            .add_filter("Netscape cookies", &["txt"])
            .blocking_pick_file()?;
        picked
            .into_path()
            .ok()
            .map(|p| shell_path(&p).to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn save_video_dialog(app: AppHandle, default_name: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let picked = app
            .dialog()
            .file()
            .set_file_name(&default_name)
            .add_filter("MP4 video", &["mp4"])
            .blocking_save_file()?;
        picked
            .into_path()
            .ok()
            .map(|p| shell_path(&p).to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevealTarget {
    SelectFile(PathBuf),
    OpenDir(PathBuf),
}

pub fn normalize_windows_path(path: &Path) -> String {
    shell_path(path).to_string_lossy().replace('/', "\\")
}

pub fn build_explorer_arg(target: &RevealTarget) -> String {
    match target {
        RevealTarget::SelectFile(p) => {
            let norm = normalize_windows_path(p).replace('"', "");
            format!("/select,\"{norm}\"")
        }
        RevealTarget::OpenDir(p) => {
            let norm = normalize_windows_path(p).replace('"', "");
            format!("\"{norm}\"")
        }
    }
}

pub fn resolve_reveal_target(raw: &str) -> Result<RevealTarget, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Path is empty".to_string());
    }
    if trimmed.contains('\0') {
        return Err("Path contains invalid null byte".to_string());
    }
    let path = Path::new(trimmed);
    if path.is_file() {
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        return Ok(RevealTarget::SelectFile(shell_path(&real)));
    }
    if path.is_dir() {
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        return Ok(RevealTarget::OpenDir(shell_path(&real)));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && parent.is_dir() {
            let real = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
            return Ok(RevealTarget::OpenDir(shell_path(&real)));
        }
    }
    Err(format!("Path does not exist: {trimmed}"))
}

#[tauri::command]
pub async fn reveal_file_in_explorer(app: AppHandle, path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let target = resolve_reveal_target(&path)?;
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = app;
            let raw = build_explorer_arg(&target);
            std::process::Command::new("explorer.exe")
                .raw_arg(raw)
                .spawn()
                .map_err(|e| format!("Failed to open Explorer: {e}"))?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            match target {
                RevealTarget::SelectFile(p) => app
                    .opener()
                    .reveal_item_in_dir(&p)
                    .map_err(|e| e.to_string()),
                RevealTarget::OpenDir(p) => app
                    .opener()
                    .open_path(p.to_string_lossy(), None::<&str>)
                    .map_err(|e| e.to_string()),
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn reveal_file(app: AppHandle, path: String) -> Result<(), String> {
    let real = shell_path(&std::fs::canonicalize(&path).map_err(|e| e.to_string())?);
    if real.is_file() {
        app.opener()
            .reveal_item_in_dir(&real)
            .map_err(|e| e.to_string())
    } else {
        app.opener()
            .open_path(real.to_string_lossy(), None::<&str>)
            .map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn drag_file_out(window: tauri::Window, path: String) -> Result<(), String> {
    let file = std::fs::canonicalize(&path).map_err(|_| "file not found".to_string())?;
    if !file.is_file() {
        return Err("file not found".to_string());
    }
    drag::start_drag(
        &window,
        drag::DragItem::Files(vec![file]),
        drag::Image::Raw(include_bytes!("../icons/icon.png").to_vec()),
        |_, _| {},
        drag::Options::default(),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_app_update() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(|| updates::fetch_latest(env!("CARGO_PKG_VERSION")))
        .await
        .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn read_clipboard_text() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut clipboard = arboard::Clipboard::new().map_err(|err| err.to_string())?;
        clipboard.get_text().map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub fn open_update_page(app: AppHandle, url: String) -> Result<(), String> {
    let allowed = url.starts_with("https://github.com/x1Swimz/x1t-hub/");
    if !allowed {
        return Err("unsupported update URL".into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn blur_detect_runtime(
    app: AppHandle,
    runtime_dir: Option<String>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let info = blur_tools::detect_runtime(Some(&app), runtime_dir.as_deref());
        serde_json::to_value(&info).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn blur_list_gpus(app: AppHandle, runtime_dir: Option<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gpus = blur_tools::list_rife_gpus(Some(&app), runtime_dir.as_deref())?;
        serde_json::to_value(&gpus).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn blur_get_settings() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let settings = blur_tools::load_blur_settings(None);
        serde_json::to_value(&settings).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn blur_set_settings(settings: BlurSettings) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let saved = blur_tools::save_blur_settings(&settings, None)?;
        serde_json::to_value(&saved).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn blur_render(
    app: AppHandle,
    path: String,
    settings: Option<BlurSettings>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let resolved_settings = match settings {
            Some(s) => {
                let _ = blur_tools::save_blur_settings(&s, None);
                s
            }
            None => blur_tools::load_blur_settings(None),
        };
        let manager = app.state::<BlurJobManager>();
        let res = blur_tools::render_video(&app, &manager, Path::new(&path), &resolved_settings)?;
        serde_json::to_value(&res).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn blur_cancel(manager: State<'_, BlurJobManager>) -> usize {
    manager.cancel_all()
}

#[tauri::command]
pub async fn blur_install_backend(
    app: AppHandle,
    backend: String,
    runtime_dir: Option<String>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let manager = app.state::<BlurJobManager>();
        let runtime =
            blur_tools::install_vsmlrt_backend(&app, &manager, &backend, runtime_dir.as_deref())?;
        serde_json::to_value(&runtime).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn blur_cancel_install(manager: State<'_, BlurJobManager>) -> bool {
    manager.cancel_install()
}

#[tauri::command]
pub async fn blur_runtime_status(svfi_dir: Option<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let status = blur_tools::get_native_runtime_status(svfi_dir.as_deref());
        serde_json::to_value(&status).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn blur_install_runtime(
    app: AppHandle,
    runtime_dir: Option<String>,
    svfi_dir: Option<String>,
) -> Result<Value, String> {
    let manager = app.state::<BlurJobManager>();
    let info =
        blur_tools::install_native_runtime(app.clone(), &manager, runtime_dir, svfi_dir).await?;
    serde_json::to_value(&info).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn blur_install_gpu_pack(
    app: AppHandle,
    svfi_dir: Option<String>,
) -> Result<Value, String> {
    let manager = app.state::<BlurJobManager>();
    let status = blur_tools::install_gpu_pack(app.clone(), &manager, svfi_dir).await?;
    serde_json::to_value(&status).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn blur_cancel_runtime_install(manager: State<'_, BlurJobManager>) -> bool {
    manager.cancel_install()
}

#[tauri::command]
pub fn enqueue_jobs(
    app: AppHandle,
    queue: State<'_, BatchQueueManager>,
    paths: Vec<String>,
) -> Vec<BatchJob> {
    queue.enqueue_jobs(&app, paths)
}

#[tauri::command]
pub fn enqueue_tool_jobs(
    app: AppHandle,
    queue: State<'_, BatchQueueManager>,
    paths: Vec<String>,
    kind: JobKind,
) -> Result<Vec<BatchJob>, String> {
    queue.enqueue_tool_jobs(&app, paths, kind)
}

#[tauri::command]
pub fn cancel_job(
    app: AppHandle,
    queue: State<'_, BatchQueueManager>,
    id: String,
) -> Result<bool, String> {
    queue.cancel_job(&app, &id)
}

#[tauri::command]
pub fn retry_job(
    app: AppHandle,
    queue: State<'_, BatchQueueManager>,
    id: String,
) -> Result<BatchJob, String> {
    queue.retry_job(&app, &id)
}

#[tauri::command]
pub fn clear_done(app: AppHandle, queue: State<'_, BatchQueueManager>) -> usize {
    queue.clear_done(&app)
}

#[tauri::command]
pub fn get_batch_queue(queue: State<'_, BatchQueueManager>) -> Vec<BatchJob> {
    queue.snapshot()
}

#[tauri::command]
pub async fn get_gpu_stats() -> Result<GpuStats, String> {
    tauri::async_runtime::spawn_blocking(batch_queue::poll_gpu_stats)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn workflow_watcher_set(
    app: AppHandle,
    enabled: bool,
    folder: String,
    preset: String,
) -> Result<WorkflowWatcherStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<WorkflowWatcherManager>()
            .sync(&app, enabled, &folder, &preset)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn workflow_watcher_status(
    watcher: State<'_, WorkflowWatcherManager>,
) -> WorkflowWatcherStatus {
    watcher.status()
}

#[tauri::command]
pub async fn extract_compare_frames(
    app: AppHandle,
    before_path: String,
    after_path: String,
    timestamp_secs: f64,
) -> Result<CompareFramesResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        workflow::extract_compare_frames(
            &app,
            Path::new(&before_path),
            Path::new(&after_path),
            timestamp_secs,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn check_whisper_status(
    model_path: Option<String>,
    whisper_bin: Option<String>,
) -> WhisperRuntimeStatus {
    subtitles::check_whisper_status(model_path.as_deref(), whisper_bin.as_deref())
}

#[tauri::command]
pub async fn pick_whisper_model(app: AppHandle) -> Option<String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        None
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    tauri::async_runtime::spawn_blocking(move || {
        let picked = app
            .dialog()
            .file()
            .add_filter("Whisper GGML Model", &["bin", "gguf"])
            .blocking_pick_file()?;
        picked
            .into_path()
            .ok()
            .map(|p| shell_path(&p).to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn read_srt_file(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::read_to_string(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_srt_file(path: String, content: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::write(&path, content).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn burn_srt_into_video(
    app: AppHandle,
    queue: State<'_, BatchQueueManager>,
    video_path: String,
    srt_path: String,
    font_name: Option<String>,
    fonts_dir: Option<String>,
) -> Result<BatchJob, String> {
    if !Path::new(&video_path).is_file() {
        return Err(format!("Video file not found: {video_path}"));
    }
    let kind = JobKind::BurnSubtitle {
        srt_path,
        font_name,
        fonts_dir,
    };
    let added = queue.enqueue_tool_jobs(&app, vec![video_path], kind)?;
    added
        .into_iter()
        .next()
        .ok_or_else(|| "Failed to enqueue burn subtitle job".to_string())
}

#[tauri::command]
pub async fn preview_compress_plan(
    app: AppHandle,
    req: crate::compress_tools::TargetCompressRequest,
) -> Result<crate::compress_tools::CompressPlan, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::compress_tools::preview_compress_plan_path(Some(&app), &req)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn enqueue_target_compress(
    app: AppHandle,
    queue: State<'_, BatchQueueManager>,
    req: crate::compress_tools::TargetCompressRequest,
) -> Result<String, String> {
    crate::compress_tools::validate_request(&req)?;
    let input_path = req.input_path.clone();
    if !Path::new(&input_path).is_file() {
        return Err(format!("Input file does not exist: {input_path}"));
    }
    let added = queue.enqueue_tool_jobs(&app, vec![input_path], JobKind::Compress { req })?;
    added
        .into_iter()
        .next()
        .map(|j| j.id)
        .ok_or_else(|| "Failed to enqueue target compress job".to_string())
}

#[tauri::command]
pub async fn copy_file_to_clipboard(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::compress_tools::copy_file_to_clipboard(Path::new(&path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn probe_compress_files(
    app: AppHandle,
    paths: Vec<String>,
) -> Result<Vec<crate::compress_tools::CompressFileSummary>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::compress_tools::probe_file_summaries(Some(&app), &paths)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn smooth_probe_video(app: AppHandle, path: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let probe = smooth_tools::probe_video(Some(&app), Path::new(&path))?;
        serde_json::to_value(&probe).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn smooth_get_settings() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let settings = smooth_tools::load_smooth_settings(None);
        serde_json::to_value(&settings).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn smooth_set_settings(
    settings: x1t_smooth::settings::SmoothSettings,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let saved = smooth_tools::save_smooth_settings(&settings, None)?;
        serde_json::to_value(&saved).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn smooth_render(
    app: AppHandle,
    path: String,
    settings: Option<x1t_smooth::settings::SmoothSettings>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let resolved = match settings {
            Some(s) => {
                let _ = smooth_tools::save_smooth_settings(&s, None);
                s
            }
            None => smooth_tools::load_smooth_settings(None),
        };
        let manager = app.state::<BlurJobManager>();
        let res = smooth_tools::render_video(&app, &manager, Path::new(&path), &resolved, false)?;
        serde_json::to_value(&res).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn smooth_cancel(manager: State<'_, BlurJobManager>) -> usize {
    manager.cancel_all()
}

#[tauri::command]
pub async fn smooth_pick_onnx_model(app: AppHandle) -> Option<String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        None
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    tauri::async_runtime::spawn_blocking(move || {
        let picked = app
            .dialog()
            .file()
            .add_filter("ONNX Model", &["onnx"])
            .blocking_pick_file()?;
        picked
            .into_path()
            .ok()
            .map(|p| shell_path(&p).to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn smooth_import_local_model(app: AppHandle, path: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let manager = app.state::<BlurJobManager>();
        let status = smooth_tools::import_local_model(&manager, Path::new(&path))?;
        serde_json::to_value(&status).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn smooth_install_model(app: AppHandle, variant: String) -> Result<Value, String> {
    let manager = app.state::<BlurJobManager>();
    let status = smooth_tools::install_model(app.clone(), &manager, variant).await?;
    serde_json::to_value(&status).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_hardware_diagnostics(app: AppHandle) -> Result<x1t_hw::HardwareProfile, String> {
    tauri::async_runtime::spawn_blocking(move || clip_fix::probe_hw_for_app(Some(&app), false))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn refresh_hardware_diagnostics(
    app: AppHandle,
) -> Result<x1t_hw::HardwareProfile, String> {
    tauri::async_runtime::spawn_blocking(move || clip_fix::probe_hw_for_app(Some(&app), true))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_diagnostics_markdown(
    app: AppHandle,
    force_refresh: Option<bool>,
) -> Result<String, String> {
    let refresh = force_refresh.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let profile = clip_fix::probe_hw_for_app(Some(&app), refresh);
        x1t_hw::render_diagnostics_markdown(&profile)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_clip_fix_settings() -> ClipFixSettings {
    clip_fix::load_clip_fix_settings(None)
}

#[tauri::command]
pub fn set_clip_fix_settings(settings: ClipFixSettings) -> Result<ClipFixSettings, String> {
    clip_fix::save_clip_fix_settings(&settings, None)
}

#[tauri::command]
pub async fn pick_gifski_binary(app: AppHandle) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let picked = app
            .dialog()
            .file()
            .add_filter("gifski executable", &["exe"])
            .blocking_pick_file()?;
        picked
            .into_path()
            .ok()
            .map(|p| shell_path(&p).to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn probe_clip_fix_media(
    app: AppHandle,
    req: ProbeClipFixRequest,
) -> Result<ClipFixMediaProbe, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let queue = app.state::<BatchQueueManager>();
        clip_fix::probe_clip_fix_media(&app, &queue, &req)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn generate_hdr_preview_pair(
    app: AppHandle,
    req: HdrPreviewRequest,
) -> Result<HdrPreviewPair, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let queue = app.state::<BatchQueueManager>();
        clip_fix::generate_hdr_preview_pair(&app, &queue, &req)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn generate_layout_preview_frame(
    app: AppHandle,
    req: LayoutPreviewRequest,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let queue = app.state::<BatchQueueManager>();
        clip_fix::generate_layout_preview_frame(&app, &queue, &req)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn enqueue_hdr_to_sdr(
    app: AppHandle,
    queue: State<'_, BatchQueueManager>,
    req: HdrToSdrRequest,
) -> Result<BatchJob, String> {
    clip_fix::validate_hdr_request(&req)?;
    let input_path = req.input_path.clone();
    let mut added = queue.enqueue_tool_jobs(&app, vec![input_path], JobKind::HdrToSdr { req })?;
    added
        .pop()
        .ok_or_else(|| "Failed to enqueue HDR-to-SDR job".to_string())
}

#[tauri::command]
pub fn enqueue_vertical_layout(
    app: AppHandle,
    queue: State<'_, BatchQueueManager>,
    req: VerticalLayoutRequest,
) -> Result<BatchJob, String> {
    clip_fix::validate_vertical_request(&req)?;
    let input_path = req.input_path.clone();
    let mut added =
        queue.enqueue_tool_jobs(&app, vec![input_path], JobKind::VerticalLayout { req })?;
    added
        .pop()
        .ok_or_else(|| "Failed to enqueue 9:16 layout job".to_string())
}

#[tauri::command]
pub async fn enqueue_loop_export(
    app: AppHandle,
    req: LoopExportRequest,
) -> Result<BatchJob, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let hw = clip_fix::probe_hw_for_app(Some(&app), false);
        clip_fix::validate_loop_request(&req, Some(&hw))?;
        let queue = app.state::<BatchQueueManager>();
        let input_path = req.input_path.clone();
        let mut added =
            queue.enqueue_tool_jobs(&app, vec![input_path], JobKind::LoopExport { req })?;
        added
            .pop()
            .ok_or_else(|| "Failed to enqueue loop export job".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ud::Runtime;
    use std::sync::Mutex;
    use std::time::Instant;

    #[test]
    fn in_process_settings_and_history_round_trip() {
        let dir =
            std::env::temp_dir().join(format!("x1t-cmd-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings_path = dir.join("settings.json");
        let history_path = dir.join("job_history.json");

        let initial = fps_get_settings_in_process(Some(&settings_path)).expect("get settings");
        assert_eq!(initial["strategy"], "x1t-haze");

        let updated = fps_set_settings_in_process(
            json!({ "strategy": "bxd-clean", "bitrate_target_mbps": 18 }),
            Some(&settings_path),
        )
        .expect("set settings");
        assert_eq!(updated["strategy"], "bxd-clean");
        assert_eq!(updated["bitrate_target_mbps"], 18);

        let rec = x1t_core::history::record_job(
            Path::new("C:\\in.mp4"),
            Path::new("C:\\out.mp4"),
            None,
            60_000,
            "bxd-clean",
            "tiktok",
            Some(&history_path),
        )
        .expect("record job");
        let hist = fps_history_in_process(Some(20), Some(&history_path)).expect("history");
        let arr = hist.as_array().expect("array");
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["job_id"], rec.job_id);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ud_bridge_reads_state_in_process() {
        let state = AppState {
            token: "tok-123".into(),
            runtime: Mutex::new(Runtime {
                port: None,
                server: None,
                quitting: false,
            }),
        };
        assert_eq!(ud_bridge_from_state(&state), None);
        state.runtime.lock().unwrap().port = Some(43210);
        assert_eq!(
            ud_bridge_from_state(&state),
            Some((43210, "tok-123".to_string()))
        );
    }

    #[test]
    fn ipc_handler_timing_smoke_in_process() {
        let dir = std::env::temp_dir().join(format!(
            "x1t-ipc-bench-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let settings_path = dir.join("settings.json");
        let history_path = dir.join("job_history.json");
        let _ = fps_set_settings_in_process(
            json!({ "strategy": "zilem-mobile" }),
            Some(&settings_path),
        )
        .expect("seed settings");

        let state = AppState {
            token: "bench-token".into(),
            runtime: Mutex::new(Runtime {
                port: Some(45000),
                server: None,
                quitting: false,
            }),
        };

        let start = Instant::now();
        for _ in 0..10 {
            let _ = fps_get_settings_in_process(Some(&settings_path)).expect("settings");
            let _ = fps_history_in_process(Some(20), Some(&history_path)).expect("history");
            assert!(ud_bridge_from_state(&state).is_some());
        }
        let elapsed = start.elapsed();
        assert!(elapsed.as_secs_f64() < 5.0);

        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../benchmarks/fixtures/small_720p_3s.mp4");
        if fixture.is_file() {
            let bundle = fps_probe_in_process(None, &fixture, Some("tiktok")).expect("probe");
            assert_eq!(bundle["probe"]["ok"], true);
            assert_eq!(bundle["score"]["profile"], "tiktok");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reveal_target_validation_and_explorer_arg_with_unicode_and_spaces() {
        assert!(resolve_reveal_target("").is_err());
        assert!(resolve_reveal_target("   ").is_err());
        assert!(resolve_reveal_target("C:\\bad\0path.mp4").is_err());

        let base = std::env::temp_dir().join(format!(
            "x1t-reveal test ไทย-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("คลิป ทดสอบ.mp4");
        std::fs::write(&file, b"ok").unwrap();

        let target_file = resolve_reveal_target(file.to_str().unwrap()).expect("file target");
        match &target_file {
            RevealTarget::SelectFile(p) => {
                let arg = build_explorer_arg(&target_file);
                assert!(arg.starts_with("/select,\""));
                assert!(arg.ends_with('"'));
                assert!(arg.contains("คลิป ทดสอบ.mp4"));
                assert!(!arg.contains('/') || arg.starts_with("/select,"));
                assert!(!p.to_string_lossy().starts_with(r"\\?\"));
            }
            RevealTarget::OpenDir(_) => panic!("expected SelectFile"),
        }

        let missing_in_existing_dir = base.join("deleted_video.mp4");
        let fallback =
            resolve_reveal_target(missing_in_existing_dir.to_str().unwrap()).expect("fallback dir");
        assert!(matches!(fallback, RevealTarget::OpenDir(_)));
        let dir_arg = build_explorer_arg(&fallback);
        assert!(dir_arg.starts_with('"') && dir_arg.ends_with('"'));
        assert!(dir_arg.contains("x1t-reveal test ไทย-"));

        let missing_all = base.join("no_such_dir").join("no_file.mp4");
        assert!(resolve_reveal_target(missing_all.to_str().unwrap()).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn explorer_arg_normalizes_slashes_and_strips_extended_prefix() {
        let arg = build_explorer_arg(&RevealTarget::SelectFile(PathBuf::from(
            r"\\?\C:/Users/Test User/วิดีโอ ใหม่.mp4",
        )));
        assert_eq!(arg, r#"/select,"C:\Users\Test User\วิดีโอ ใหม่.mp4""#);
    }
}
