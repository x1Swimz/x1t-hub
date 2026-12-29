use crate::batch_queue::BatchQueueManager;
use crate::fps_tools::{self, shell_path};
use crate::ud::{self, CREATE_NO_WINDOW};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager};
use x1t_core::settings::FpsSettings;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub use x1t_blur::settings::{
    build_audio_timescale_filter, build_encoder_args, parse_target_fps_setting,
    resolve_rife_backend, BlurGpuInfo, BlurSettings,
};
pub use x1t_blur::weights::compute_weights;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlurRuntimeInfo {
    pub vapoursynth_available: bool,
    pub vspipe_path: Option<String>,
    pub blur_script_path: Option<String>,
    pub rife_model_path: Option<String>,
    pub ffmpeg_path: Option<String>,
    pub ffprobe_path: Option<String>,
    pub active_engine: String,
    pub available_backends: Vec<String>,
    pub x1t_blur_script_path: Option<String>,
    pub trt_cache_dir: String,
    pub user_plugins_dir: String,
    pub svfi_available: bool,
    pub svfi_dir: Option<String>,
    pub svfi_ols_path: Option<String>,
    pub svfi_ncnn_models_dir: Option<String>,
    pub native_available: bool,
    pub native_ready: bool,
    pub native_ort_path: Option<String>,
    pub native_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BlurProgressEvent {
    pub input: String,
    pub stage: String,
    pub frame: u64,
    pub total_frames: u64,
    pub percent: f64,
    pub fps: f64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BlurRenderResult {
    pub ok: bool,
    pub input: String,
    pub output: Option<String>,
    pub engine: String,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BlurInstallProgress {
    pub backend: String,
    pub stage: String,
    pub file: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VsMlrtAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

struct CacheEntry<K, V> {
    key: K,
    value: V,
}

/// Single-slot (`max = 1`) thread-safe cache using Take-and-Return with generation fencing.
/// Releases the `Mutex` before dropping any displaced or evicted value so GPU VRAM is freed
/// outside the lock and two sessions never coexist across key changes.
pub(crate) struct SingleSlotCache<K, V> {
    slot: Mutex<Option<CacheEntry<K, V>>>,
    generation: std::sync::atomic::AtomicU64,
}

impl<K, V> Default for SingleSlotCache<K, V> {
    fn default() -> Self {
        Self {
            slot: Mutex::new(None),
            generation: std::sync::atomic::AtomicU64::new(0),
        }
    }
}

impl<K: PartialEq, V> SingleSlotCache<K, V> {
    /// Take the cached value if `key` matches; otherwise drop the old value outside the lock
    /// before returning `None` (Drop-Before-Create). Returns `(Option<V>, generation_token)`.
    pub(crate) fn take_or_drop_mismatched(&self, key: &K) -> (Option<V>, u64) {
        let (taken, gen) = {
            let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            (guard.take(), self.generation.load(Ordering::SeqCst))
        };
        match taken {
            Some(entry) if &entry.key == key => (Some(entry.value), gen),
            Some(mismatched) => {
                drop(mismatched);
                (None, gen)
            }
            None => (None, gen),
        }
    }

    /// Return `value` to the slot only if `evict()` has not fired since `expected_gen`.
    pub(crate) fn put_if_unchanged(&self, key: K, value: V, expected_gen: u64) -> bool {
        let (stored, displaced) = {
            let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            if self.generation.load(Ordering::SeqCst) != expected_gen {
                (false, Some(value))
            } else {
                let old = guard.replace(CacheEntry { key, value }).map(|e| e.value);
                (true, old)
            }
        };
        drop(displaced);
        stored
    }

    /// Atomically bump generation and evict any cached value, dropping it outside the lock.
    pub(crate) fn evict(&self) -> bool {
        let entry = {
            let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            self.generation.fetch_add(1, Ordering::SeqCst);
            guard.take()
        };
        let had = entry.is_some();
        drop(entry);
        had
    }

    #[cfg(test)]
    pub(crate) fn is_populated(&self) -> bool {
        self.slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RifeSessionKey {
    pub ort_dll: PathBuf,
    pub model_path: PathBuf,
    pub backend: String,
    pub gpu_index: i32,
    pub fp16: bool,
    pub ensemble: bool,
    pub trt_cache_dir: PathBuf,
}

#[derive(Default)]
pub struct BlurJobManager {
    pids: Mutex<Vec<u32>>,
    cancelled: AtomicBool,
    install_pids: Mutex<Vec<u32>>,
    install_cancelled: AtomicBool,
    active_renders: std::sync::atomic::AtomicUsize,
    installing: AtomicBool,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    rife_cache: SingleSlotCache<RifeSessionKey, x1t_blur::rife::OrtRifeInterpolator>,
}

/// Decrements the active render count on drop (covers early returns and panics).
pub struct RenderGuard<'a>(&'a BlurJobManager);
impl Drop for RenderGuard<'_> {
    fn drop(&mut self) {
        self.0.active_renders.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Clears the installing flag on drop.
pub struct InstallGuard<'a>(&'a BlurJobManager);
impl Drop for InstallGuard<'_> {
    fn drop(&mut self) {
        self.0.installing.store(false, Ordering::SeqCst);
    }
}

impl BlurJobManager {
    pub fn begin_render(&self) -> Result<RenderGuard<'_>, String> {
        if self.installing.load(Ordering::SeqCst) {
            return Err("A vs-mlrt install is in progress; wait for it to finish".to_string());
        }
        self.active_renders.fetch_add(1, Ordering::SeqCst);
        Ok(RenderGuard(self))
    }

    pub fn begin_install(&self) -> Result<InstallGuard<'_>, String> {
        if self.active_renders.load(Ordering::SeqCst) > 0 {
            return Err("Cannot install vs-mlrt while a render is running (DLLs are locked). Stop or finish the render first.".to_string());
        }
        if self.installing.swap(true, Ordering::SeqCst) {
            return Err("A vs-mlrt install is already in progress".to_string());
        }
        Ok(InstallGuard(self))
    }

    pub fn reset_cancel(&self) {
        self.cancelled.store(false, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancelled
    }

    pub fn register_pid(&self, pid: u32) {
        let mut guard = self.pids.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.contains(&pid) {
            guard.push(pid);
        }
    }

    pub fn unregister_pid(&self, pid: u32) {
        let mut guard = self.pids.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|&p| p != pid);
    }

    pub fn cancel_all(&self) -> usize {
        self.cancelled.store(true, Ordering::SeqCst);
        let pids: Vec<u32> = {
            let mut guard = self.pids.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *guard)
        };
        let count = pids.len();
        for pid in pids {
            kill_pid(pid);
        }
        self.evict_rife_session_cache();
        count
    }

    /// Immediately drop any cached `OrtRifeInterpolator` session to release GPU VRAM.
    pub fn evict_rife_session_cache(&self) -> bool {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            self.rife_cache.evict()
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            false
        }
    }

    pub fn reset_install_cancel(&self) {
        self.install_cancelled.store(false, Ordering::SeqCst);
    }

    pub fn is_install_cancelled(&self) -> bool {
        self.install_cancelled.load(Ordering::SeqCst)
    }

    pub fn install_cancel_flag(&self) -> &AtomicBool {
        &self.install_cancelled
    }

    pub fn register_install_pid(&self, pid: u32) {
        let mut guard = self.install_pids.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.contains(&pid) {
            guard.push(pid);
        }
    }

    pub fn unregister_install_pid(&self, pid: u32) {
        let mut guard = self.install_pids.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|&p| p != pid);
    }

    pub fn cancel_install(&self) -> bool {
        let was_cancelled = self.install_cancelled.swap(true, Ordering::SeqCst);
        let pids: Vec<u32> = {
            let mut guard = self.install_pids.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *guard)
        };
        let had_pids = !pids.is_empty();
        for pid in pids {
            kill_pid(pid);
        }
        !was_cancelled || had_pids
    }
}

fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/F", "/T", "/PID", &pid.to_string()]);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.output();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    }
}

fn new_bg_command(program: &Path) -> Command {
    let mut cmd = Command::new(shell_path(program));
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn home_x1t_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".x1t-hub")
}

pub fn trt_cache_dir() -> PathBuf {
    home_x1t_dir().join("trt-cache")
}

pub fn user_plugins_dir() -> PathBuf {
    home_x1t_dir().join("vs-plugins")
}

pub fn settings_path() -> PathBuf {
    home_x1t_dir().join("blur_settings.json")
}

pub fn load_blur_settings(path: Option<&Path>) -> BlurSettings {
    let target = path.map(Path::to_path_buf).unwrap_or_else(settings_path);
    let Ok(raw) = std::fs::read_to_string(&target) else {
        return BlurSettings::default();
    };
    serde_json::from_str::<BlurSettings>(&raw).unwrap_or_default()
}

pub fn save_blur_settings(
    settings: &BlurSettings,
    path: Option<&Path>,
) -> Result<BlurSettings, String> {
    let target = path.map(Path::to_path_buf).unwrap_or_else(settings_path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json_text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(&target, json_text).map_err(|e| e.to_string())?;
    Ok(settings.clone())
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn resolve_vspipe_in_dir(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let vspipe_names = if cfg!(windows) {
        vec![
            dir.join("vapoursynth").join("VSPipe.exe"),
            dir.join("VSPipe.exe"),
        ]
    } else {
        vec![dir.join("vapoursynth").join("vspipe"), dir.join("vspipe")]
    };
    let blur_py = dir.join("blur.py");
    if !blur_py.is_file() {
        return None;
    }
    for vspipe in vspipe_names {
        if vspipe.is_file() {
            return Some((vspipe, blur_py));
        }
    }
    None
}

fn resolve_rife_model_in_dir(dir: &Path) -> Option<PathBuf> {
    let preferred = dir.join("models").join("rife-v4.26_ensembleFalse");
    if preferred.is_dir() {
        return Some(preferred);
    }
    let models_dir = dir.join("models");
    if let Ok(entries) = std::fs::read_dir(&models_dir) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                return Some(entry.path());
            }
        }
    }
    None
}

fn resolve_svfi_dir(custom_svfi_dir: Option<&str>) -> Option<(PathBuf, PathBuf, Option<PathBuf>)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = custom_svfi_dir.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(dir));
    } else {
        let saved = load_blur_settings(None);
        if !saved.svfi_dir.trim().is_empty() {
            candidates.push(PathBuf::from(saved.svfi_dir.trim()));
        }
    }
    #[cfg(windows)]
    {
        candidates.push(PathBuf::from(r"E:\SteamLibrary\steamapps\common\SVFI"));
        candidates.push(PathBuf::from(r"D:\SteamLibrary\steamapps\common\SVFI"));
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\SVFI",
        ));
        candidates.push(PathBuf::from(r"C:\SteamLibrary\steamapps\common\SVFI"));
    }

    for dir in candidates {
        let ols = dir.join("one_line_shot_args.exe");
        if ols.is_file() {
            let ncnn_dir = dir
                .join("models")
                .join("vfi")
                .join("ncnn_rife")
                .join("models");
            let ncnn_opt = ncnn_dir.is_dir().then_some(ncnn_dir);
            return Some((dir, ols, ncnn_opt));
        }
    }
    None
}

pub fn detect_runtime_with_svfi(
    app: Option<&AppHandle>,
    custom_dir: Option<&str>,
    custom_svfi_dir: Option<&str>,
) -> BlurRuntimeInfo {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = custom_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(dir);
        candidates.push(p.clone());
        candidates.push(p.join("lib"));
    }
    if let Some(bundled) = ud::resolve_asset_standalone(app, "blur") {
        candidates.push(bundled.clone());
        candidates.push(bundled.join("lib"));
    }
    #[cfg(windows)]
    {
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\blur\lib"));
        candidates.push(PathBuf::from(r"C:\Program Files\blur\lib"));
        if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
            candidates.push(PathBuf::from(pf86).join("blur").join("lib"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            candidates.push(PathBuf::from(pf).join("blur").join("lib"));
        }
    }

    let mut vspipe_path: Option<PathBuf> = None;
    let mut blur_script_path: Option<PathBuf> = None;
    let mut rife_model_path: Option<PathBuf> = None;
    let mut runtime_lib_dir: Option<PathBuf> = None;

    for dir in candidates {
        if let Some((vs, blur_py)) = resolve_vspipe_in_dir(&dir) {
            vspipe_path = Some(vs);
            blur_script_path = Some(blur_py);
            rife_model_path = resolve_rife_model_in_dir(&dir);
            runtime_lib_dir = Some(dir);
            break;
        }
    }

    let svfi_resolved = resolve_svfi_dir(custom_svfi_dir);
    let svfi_available = svfi_resolved.is_some();
    let (svfi_dir, svfi_ols_path, svfi_ncnn_models_dir) = match svfi_resolved {
        Some((dir, ols, ncnn)) => (Some(dir), Some(ols), ncnn),
        None => (None, None, None),
    };

    let fps_settings = FpsSettings::load(None);
    let ff_dir = fps_tools::resolve_ffmpeg_dir(app, &fps_settings);
    let ffmpeg_bin = exe_name("ffmpeg");
    let ffprobe_bin = exe_name("ffprobe");

    let ffmpeg_path = ff_dir
        .as_ref()
        .map(|d| d.join(&ffmpeg_bin))
        .filter(|p| p.is_file())
        .or_else(|| {
            runtime_lib_dir
                .as_ref()
                .map(|d| d.join("ffmpeg").join(&ffmpeg_bin))
                .filter(|p| p.is_file())
        })
        .or_else(|| {
            svfi_dir
                .as_ref()
                .map(|d| d.join(&ffmpeg_bin))
                .filter(|p| p.is_file())
        })
        .or_else(|| find_in_path(&ffmpeg_bin));

    let ffprobe_path = ff_dir
        .as_ref()
        .map(|d| d.join(&ffprobe_bin))
        .filter(|p| p.is_file())
        .or_else(|| {
            runtime_lib_dir
                .as_ref()
                .map(|d| d.join("ffmpeg").join(&ffprobe_bin))
                .filter(|p| p.is_file())
        })
        .or_else(|| {
            svfi_dir
                .as_ref()
                .map(|d| d.join(&ffprobe_bin))
                .filter(|p| p.is_file())
        })
        .or_else(|| find_in_path(&ffprobe_bin));

    let native_discovery = x1t_blur::rife::discover_native_runtime(svfi_dir.as_deref());
    let native_available = native_discovery.ort_dll.is_some();
    let native_ready = native_available && !native_discovery.discovered_models.is_empty();

    let vapoursynth_available = vspipe_path.is_some() && blur_script_path.is_some();
    let active_engine = if native_ready && ffmpeg_path.is_some() {
        "native".to_string()
    } else if vapoursynth_available && ffmpeg_path.is_some() {
        "vapoursynth".to_string()
    } else if svfi_available && ffmpeg_path.is_some() {
        "svfi".to_string()
    } else if ffmpeg_path.is_some() {
        "ffmpeg".to_string()
    } else {
        "unavailable".to_string()
    };

    let user_plugins = user_plugins_dir();
    let trt_cache = trt_cache_dir();

    let mut vsmlrt_dirs = vec![user_plugins.clone()];
    let mut plugin_dirs = vec![user_plugins.clone()];
    if let Some(lib_dir) = runtime_lib_dir.as_ref() {
        let vs_dir = lib_dir.join("vapoursynth");
        vsmlrt_dirs.push(vs_dir.join("vs-scripts"));
        vsmlrt_dirs.push(vs_dir.join("Lib").join("site-packages"));
        vsmlrt_dirs.push(vs_dir.join("vs-plugins"));
        plugin_dirs.push(vs_dir.join("vs-plugins"));
        plugin_dirs.push(vs_dir.join("vs-coreplugins"));
    }

    let has_file_in =
        |dirs: &[PathBuf], name: &str| -> bool { dirs.iter().any(|d| d.join(name).is_file()) };

    let has_vsmlrt = has_file_in(&vsmlrt_dirs, "vsmlrt.py");
    let mut available_backends = Vec::new();
    if has_vsmlrt {
        if has_file_in(&plugin_dirs, "vstrt.dll") {
            available_backends.push("trt".to_string());
        }
        if has_file_in(&plugin_dirs, "vsort.dll") {
            available_backends.push("ort_dml".to_string());
        }
        if has_file_in(&plugin_dirs, "vsov.dll") {
            available_backends.push("ov_gpu".to_string());
        }
    }
    if has_file_in(&plugin_dirs, "vapoursynth-rife-ncnn-vulkan.dll") || vapoursynth_available {
        available_backends.push("ncnn_vk".to_string());
    }
    for b in &native_discovery.available_backends {
        if !available_backends.iter().any(|x| x == b) {
            available_backends.push(b.clone());
        }
    }

    let x1t_blur_script_path = ud::resolve_asset_standalone(app, "blur/x1t_blur.py")
        .filter(|p| p.is_file())
        .or_else(|| {
            let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sidecars/blur/x1t_blur.py");
            dev.is_file().then_some(dev)
        })
        .map(|p| shell_path(&p).to_string_lossy().into_owned());

    BlurRuntimeInfo {
        vapoursynth_available,
        vspipe_path: vspipe_path.map(|p| shell_path(&p).to_string_lossy().into_owned()),
        blur_script_path: blur_script_path.map(|p| shell_path(&p).to_string_lossy().into_owned()),
        rife_model_path: rife_model_path.map(|p| shell_path(&p).to_string_lossy().into_owned()),
        ffmpeg_path: ffmpeg_path.map(|p| shell_path(&p).to_string_lossy().into_owned()),
        ffprobe_path: ffprobe_path.map(|p| shell_path(&p).to_string_lossy().into_owned()),
        active_engine,
        available_backends,
        x1t_blur_script_path,
        trt_cache_dir: shell_path(&trt_cache).to_string_lossy().into_owned(),
        user_plugins_dir: shell_path(&user_plugins).to_string_lossy().into_owned(),
        svfi_available,
        svfi_dir: svfi_dir.map(|p| shell_path(&p).to_string_lossy().into_owned()),
        svfi_ols_path: svfi_ols_path.map(|p| shell_path(&p).to_string_lossy().into_owned()),
        svfi_ncnn_models_dir: svfi_ncnn_models_dir
            .map(|p| shell_path(&p).to_string_lossy().into_owned()),
        native_available,
        native_ready,
        native_ort_path: native_discovery
            .ort_dll
            .map(|p| shell_path(&p).to_string_lossy().into_owned()),
        native_models: native_discovery.discovered_models,
    }
}

pub fn detect_runtime(app: Option<&AppHandle>, custom_dir: Option<&str>) -> BlurRuntimeInfo {
    detect_runtime_with_svfi(app, custom_dir, None)
}

pub fn parse_rife_gpu_lines(text: &str) -> Vec<BlurGpuInfo> {
    let mut gpus = Vec::new();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(open) = trimmed.find('[') else {
            continue;
        };
        let rest = &trimmed[open + 1..];
        let Some(close) = rest.find(']') else {
            continue;
        };
        let inside = rest[..close].trim();
        let mut parts = inside.splitn(2, char::is_whitespace);
        let Some(idx_str) = parts.next() else {
            continue;
        };
        let Some(name_str) = parts.next() else {
            continue;
        };
        let Ok(index) = idx_str.parse::<i32>() else {
            continue;
        };
        let name = name_str.trim();
        if name.is_empty() || !seen.insert(index) {
            continue;
        }
        gpus.push(BlurGpuInfo {
            index,
            name: name.to_string(),
        });
    }
    gpus
}

pub fn list_rife_gpus(
    app: Option<&AppHandle>,
    custom_dir: Option<&str>,
) -> Result<Vec<BlurGpuInfo>, String> {
    let runtime = detect_runtime(app, custom_dir);
    let Some(vspipe) = runtime.vspipe_path.as_deref() else {
        return Ok(Vec::new());
    };
    let Some(blur_py) = runtime.blur_script_path.as_deref() else {
        return Ok(Vec::new());
    };
    let Some(lib_dir) = Path::new(blur_py).parent() else {
        return Ok(Vec::new());
    };
    let gpu_script = lib_dir.join("get_rife_gpus.py");
    if !gpu_script.is_file() {
        return Ok(Vec::new());
    }

    let output = new_bg_command(Path::new(vspipe))
        .arg(&gpu_script)
        .arg(".")
        .output()
        .map_err(|e| format!("failed to run VSPipe GPU query: {e}"))?;

    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push('\n');
    combined.push_str(&String::from_utf8_lossy(&output.stderr));

    Ok(parse_rife_gpu_lines(&combined))
}

struct BlurVideoProbe {
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    color_range: String,
    duration_s: f64,
    total_frames: u64,
    has_audio: bool,
    sample_rate: u32,
}

fn parse_rate(rate: &str) -> (u32, u32) {
    let mut parts = rate.split('/');
    let num = parts
        .next()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&v| v > 0);
    let den = parts
        .next()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&v| v > 0);
    match (num, den) {
        (Some(n), Some(d)) => (n, d),
        _ => (60, 1),
    }
}

fn probe_video_for_blur(ffprobe: &Path, input: &Path) -> Result<BlurVideoProbe, String> {
    let output = new_bg_command(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name,width,height,duration,color_range,sample_rate,r_frame_rate,nb_frames:format=duration",
            "-of",
            "json",
        ])
        .arg(shell_path(input))
        .output()
        .map_err(|e| format!("ffprobe failed: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffprobe error: {}", stderr.trim()));
    }

    let doc: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("failed to parse ffprobe json: {e}"))?;

    let streams = doc
        .get("streams")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "no streams found in input video".to_string())?;

    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut fps_num = 60_u32;
    let mut fps_den = 1_u32;
    let mut color_range = "tv".to_string();
    let mut stream_duration = 0.0_f64;
    let mut nb_frames = 0_u64;
    let mut has_video = false;
    let mut has_audio = false;
    let mut sample_rate = 48_000_u32;

    for s in streams {
        let kind = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
        if kind == "video" && !has_video {
            has_video = true;
            if let Some(w) = s.get("width").and_then(|v| v.as_u64()) {
                width = w as u32;
            }
            if let Some(h) = s.get("height").and_then(|v| v.as_u64()) {
                height = h as u32;
            }
            if let Some(r) = s.get("r_frame_rate").and_then(|v| v.as_str()) {
                (fps_num, fps_den) = parse_rate(r);
            }
            if let Some(cr) = s.get("color_range").and_then(|v| v.as_str()) {
                if !cr.is_empty() {
                    color_range = cr.to_string();
                }
            }
            if let Some(d) = s
                .get("duration")
                .and_then(|v| v.as_str())
                .and_then(|t| t.parse::<f64>().ok())
            {
                stream_duration = d;
            }
            if let Some(nf) = s
                .get("nb_frames")
                .and_then(|v| v.as_str())
                .and_then(|t| t.parse::<u64>().ok())
            {
                nb_frames = nf;
            }
        } else if kind == "audio" && !has_audio {
            has_audio = true;
            if let Some(sr) = s
                .get("sample_rate")
                .and_then(|v| v.as_str())
                .and_then(|t| t.parse::<u32>().ok())
            {
                if sr > 0 {
                    sample_rate = sr;
                }
            }
        }
    }

    if !has_video {
        return Err("input file has no video stream".to_string());
    }

    let format_duration = doc
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|t| t.parse::<f64>().ok())
        .unwrap_or(0.0);
    let duration_s = if stream_duration > 0.0 {
        stream_duration
    } else {
        format_duration
    };
    let fps = (fps_num as f64) / (fps_den.max(1) as f64);
    let total_frames = if nb_frames > 0 {
        nb_frames
    } else if duration_s > 0.0 && fps > 0.0 {
        (duration_s * fps).round() as u64
    } else {
        0
    };

    Ok(BlurVideoProbe {
        width,
        height,
        fps_num,
        fps_den,
        color_range,
        duration_s,
        total_frames,
        has_audio,
        sample_rate,
    })
}

pub fn build_vspipe_settings_json(
    settings: &BlurSettings,
    runtime: &BlurRuntimeInfo,
    resolved_backend: &str,
) -> Value {
    let resolved_rife_model = if !settings.rife_model.trim().is_empty() {
        settings.rife_model.trim().to_string()
    } else {
        runtime.rife_model_path.clone().unwrap_or_default()
    };

    let bound_str = format!(
        "[{}, {}]",
        settings.blur_weighting_gaussian_bound[0], settings.blur_weighting_gaussian_bound[1]
    );

    let mut doc = json!({
        "blur": settings.blur,
        "blur_amount": settings.blur_amount,
        "blur_output_fps": settings.blur_output_fps.max(1),
        "blur_weighting": settings.blur_weighting,
        "blur_weighting_gaussian_std_dev": settings.blur_weighting_gaussian_std_dev,
        "blur_weighting_gaussian_mean": settings.blur_weighting_gaussian_mean,
        "blur_weighting_gaussian_bound": bound_str,
        "blur_gamma": settings.blur_gamma,
        "interpolate": settings.interpolate,
        "interpolated_fps": settings.interpolated_fps,
        "interpolation_method": settings.interpolation_method,
        "pre_interpolate": settings.pre_interpolate,
        "pre_interpolated_fps": settings.pre_interpolated_fps,
        "svp_interpolation_preset": settings.svp_interpolation_preset,
        "svp_interpolation_algorithm": settings.svp_interpolation_algorithm,
        "interpolation_blocksize": settings.interpolation_blocksize,
        "interpolation_mask_area": settings.interpolation_mask_area,
        "gpu_interpolation": settings.gpu_interpolation,
        "rife_gpu_index": settings.rife_gpu_index,
        "rife_model": resolved_rife_model,
        "deduplicate": settings.deduplicate,
        "deduplicate_range": settings.deduplicate_range,
        "deduplicate_threshold": settings.deduplicate_threshold,
        "deduplicate_method": settings.deduplicate_method,
        "timescale": settings.timescale,
        "input_timescale": settings.input_timescale,
        "output_timescale": settings.output_timescale,
        "output_timescale_audio_pitch": settings.output_timescale_audio_pitch,
        "filters": settings.filters,
        "brightness": settings.brightness,
        "contrast": settings.contrast,
        "saturation": settings.saturation,
        "gpu_decoding": settings.gpu_decoding,
        "manual_svp": false,
        "super_string": "",
        "vectors_string": "",
        "smooth_string": "",
        "debug": false
    });
    if let Some(map) = doc.as_object_mut() {
        map.insert("rife_backend".into(), json!(resolved_backend));
        map.insert(
            "rife_model_variant".into(),
            json!(settings.rife_model_variant),
        );
        map.insert("rife_fp16".into(), json!(settings.rife_fp16));
        map.insert("rife_ensemble".into(), json!(settings.rife_ensemble));
        map.insert("rife_scale".into(), json!(settings.rife_scale));
        map.insert("rife_num_streams".into(), json!(settings.rife_num_streams));
        map.insert("scene_detect".into(), json!(settings.scene_detect));
        map.insert("sc_threshold".into(), json!(settings.sc_threshold));
        map.insert("trt_cache_dir".into(), json!(runtime.trt_cache_dir));
        map.insert("user_plugins_dir".into(), json!(runtime.user_plugins_dir));
        map.insert(
            "svfi_ncnn_models_dir".into(),
            json!(runtime.svfi_ncnn_models_dir.clone().unwrap_or_default()),
        );
    }
    doc
}

fn resolve_output_path(input: &Path, settings: &BlurSettings) -> PathBuf {
    let out_dir = if !settings.output_dir.trim().is_empty() {
        PathBuf::from(settings.output_dir.trim())
    } else {
        input
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let suffix = if settings.output_suffix.trim().is_empty() {
        "_x1tblur"
    } else {
        settings.output_suffix.trim()
    };
    let mut candidate = out_dir.join(format!("{stem}{suffix}.mp4"));
    if candidate == input {
        candidate = out_dir.join(format!("{stem}{suffix}_out.mp4"));
    }
    candidate
}

fn split_cli_tokens(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn parse_vspipe_progress(line: &str) -> Option<(u64, u64, f64)> {
    let rest = line.trim().strip_prefix("Frame:")?.trim();
    let (counts, tail) = rest.split_once(' ').unwrap_or((rest, ""));
    let (cur_str, total_str) = counts.split_once('/')?;
    let frame = cur_str.trim().parse::<u64>().ok()?;
    let total = total_str.trim().parse::<u64>().ok()?;
    let mut fps = 0.0;
    if let Some(open) = tail.find('(') {
        let inner = &tail[open + 1..];
        if let Some(fps_part) = inner.split_whitespace().next() {
            fps = fps_part.parse::<f64>().unwrap_or(0.0);
        }
    }
    Some((frame, total, fps))
}

fn read_cr_lf_lines<R: Read, F: FnMut(&str)>(reader: R, mut on_line: F) -> Vec<String> {
    const MAX_PENDING_BYTES: usize = 16 * 1024;
    let mut tail_lines = std::collections::VecDeque::with_capacity(40);
    let mut buf = [0u8; 4096];
    let mut pending = Vec::new();
    let mut reader = reader;

    while let Ok(n) = reader.read(&mut buf) {
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            if b == b'\r' || b == b'\n' {
                if !pending.is_empty() {
                    let line = String::from_utf8_lossy(&pending).into_owned();
                    pending.clear();
                    on_line(&line);
                    if tail_lines.len() >= 40 {
                        tail_lines.pop_front();
                    }
                    tail_lines.push_back(line);
                }
            } else if pending.len() < MAX_PENDING_BYTES {
                pending.push(b);
            }
        }
    }
    if !pending.is_empty() {
        let line = String::from_utf8_lossy(&pending).into_owned();
        on_line(&line);
        if tail_lines.len() >= 40 {
            tail_lines.pop_front();
        }
        tail_lines.push_back(line);
    }
    tail_lines.into_iter().collect()
}

fn emit_progress(
    app: &AppHandle,
    input: &str,
    stage: &str,
    frame: u64,
    total_frames: u64,
    fps: f64,
    message: &str,
) {
    let percent = if total_frames > 0 {
        ((frame as f64 / total_frames as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let _ = app.emit(
        "x1t:blur-progress",
        BlurProgressEvent {
            input: input.to_string(),
            stage: stage.to_string(),
            frame,
            total_frames,
            percent,
            fps,
            message: message.to_string(),
        },
    );
}

fn render_vapoursynth(
    app: &AppHandle,
    manager: &BlurJobManager,
    input: &Path,
    output: &Path,
    settings: &BlurSettings,
    runtime: &BlurRuntimeInfo,
    probe: &BlurVideoProbe,
) -> Result<BlurRenderResult, String> {
    let started = Instant::now();
    let input_str = shell_path(input).to_string_lossy().into_owned();
    let vspipe = runtime
        .vspipe_path
        .as_deref()
        .ok_or_else(|| "VSPipe not found".to_string())?;
    let blur_py = runtime
        .blur_script_path
        .as_deref()
        .ok_or_else(|| "blur.py not found".to_string())?;
    let ffmpeg = runtime
        .ffmpeg_path
        .as_deref()
        .ok_or_else(|| "FFmpeg not found".to_string())?;

    let gpus = list_rife_gpus(Some(app), Some(&settings.runtime_dir)).unwrap_or_default();
    let gpu_name = gpus
        .iter()
        .find(|g| g.index == settings.rife_gpu_index)
        .map(|g| g.name.as_str());
    let resolved_backend = resolve_rife_backend(
        &settings.rife_backend,
        gpu_name,
        &runtime.available_backends,
    );

    if resolved_backend == "trt" {
        let _ = std::fs::create_dir_all(&runtime.trt_cache_dir);
    }

    let (script_path, blur_lib_dir) = if let Some(wrapper) = runtime.x1t_blur_script_path.as_deref()
    {
        let lib_dir = Path::new(blur_py)
            .parent()
            .map(|p| shell_path(p).to_string_lossy().into_owned());
        (wrapper, lib_dir)
    } else {
        (blur_py, None)
    };

    let settings_json =
        build_vspipe_settings_json(settings, runtime, &resolved_backend).to_string();

    let mut vs_cmd = new_bg_command(Path::new(vspipe));
    vs_cmd
        .args(["-c", "y4m", "-p"])
        .arg("-a")
        .arg(format!("video_path={input_str}"))
        .arg("-a")
        .arg(format!("settings={settings_json}"))
        .arg("-a")
        .arg(format!("fps_num={}", probe.fps_num))
        .arg("-a")
        .arg(format!("fps_den={}", probe.fps_den))
        .arg("-a")
        .arg(format!("color_range={}", probe.color_range))
        .arg("-a")
        .arg("enable_lsmash=true");
    if let Some(lib_dir) = blur_lib_dir {
        vs_cmd.arg("-a").arg(format!("blur_lib_dir={lib_dir}"));
    }
    vs_cmd
        .arg(script_path)
        .arg("-")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut vs_child = vs_cmd
        .spawn()
        .map_err(|e| format!("failed to start VSPipe: {e}"))?;
    let vs_pid = vs_child.id();
    manager.register_pid(vs_pid);

    let vs_stdout = vs_child
        .stdout
        .take()
        .ok_or_else(|| "failed to capture VSPipe stdout".to_string())?;
    let vs_stderr = vs_child
        .stderr
        .take()
        .ok_or_else(|| "failed to capture VSPipe stderr".to_string())?;

    let mut ff_cmd = new_bg_command(Path::new(ffmpeg));
    ff_cmd
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "yuv4mpegpipe",
            "-i",
            "-",
        ])
        .arg("-i")
        .arg(shell_path(input))
        .args(["-map", "0:v:0", "-map", "1:a?"])
        .args(build_encoder_args(
            &settings.gpu_type,
            &settings.codec,
            settings.quality,
            &settings.encode_profile,
        ))
        .args(["-pix_fmt", "yuv420p"]);

    if probe.has_audio && settings.timescale {
        let total_scale = if settings.input_timescale > 0.0 {
            settings.output_timescale / settings.input_timescale
        } else {
            settings.output_timescale
        };
        if let Some(af) = build_audio_timescale_filter(
            total_scale,
            settings.output_timescale_audio_pitch,
            probe.sample_rate,
        ) {
            ff_cmd.args(["-af", &af]);
        }
    }

    if !settings.custom_ffmpeg_filters.trim().is_empty() {
        ff_cmd.args(split_cli_tokens(&settings.custom_ffmpeg_filters));
    }

    ff_cmd
        .arg(shell_path(output))
        .stdin(Stdio::from(vs_stdout))
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut ff_child = match ff_cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            manager.unregister_pid(vs_pid);
            let _ = vs_child.kill();
            let _ = vs_child.wait();
            return Err(format!("failed to start FFmpeg: {e}"));
        }
    };
    let ff_pid = ff_child.id();
    manager.register_pid(ff_pid);

    let ff_stderr = ff_child.stderr.take();
    let ff_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(err) = ff_stderr {
            let mut reader = BufReader::new(err);
            let _ = reader.read_to_string(&mut buf);
        }
        buf
    });

    let app_clone = app.clone();
    let input_clone = input_str.clone();
    let vs_stage = if settings.interpolate {
        if settings.interpolation_method.eq_ignore_ascii_case("svp") {
            "vapoursynth (SVP)".to_string()
        } else {
            "vapoursynth (RIFE)".to_string()
        }
    } else {
        "vapoursynth".to_string()
    };
    let vs_thread = std::thread::spawn(move || {
        read_cr_lf_lines(vs_stderr, |line| {
            let line_lower = line.to_ascii_lowercase();
            if line_lower.contains("building tensorrt")
                || line_lower.contains("buildserializednetwork")
                || line_lower.contains("building engine")
                || (line_lower.contains("trt") && line_lower.contains("engine"))
            {
                emit_progress(
                    &app_clone,
                    &input_clone,
                    "trt-build",
                    0,
                    0,
                    0.0,
                    "Building TensorRT Engine (First run only)...",
                );
            } else if line.contains("[x1t-blur]") {
                emit_progress(&app_clone, &input_clone, "info", 0, 0, 0.0, line.trim());
            } else if let Some((frame, total, fps)) = parse_vspipe_progress(line) {
                emit_progress(
                    &app_clone,
                    &input_clone,
                    &vs_stage,
                    frame,
                    total,
                    fps,
                    line.trim(),
                );
            }
        })
    });

    let vs_status = vs_child.wait().map_err(|e| e.to_string())?;
    let ff_status = ff_child.wait().map_err(|e| e.to_string())?;
    manager.unregister_pid(vs_pid);
    manager.unregister_pid(ff_pid);

    let vs_tail = vs_thread.join().unwrap_or_default();
    let ff_err = ff_thread.join().unwrap_or_default();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    if manager.is_cancelled() {
        let _ = std::fs::remove_file(output);
        return Ok(BlurRenderResult {
            ok: false,
            input: input_str,
            output: None,
            engine: "vapoursynth".to_string(),
            elapsed_ms,
            error: Some("Render cancelled".to_string()),
        });
    }

    if vs_status.success() && ff_status.success() && output.is_file() {
        emit_progress(app, &input_str, "done", 1, 1, 0.0, "Completed");
        Ok(BlurRenderResult {
            ok: true,
            input: input_str,
            output: Some(shell_path(output).to_string_lossy().into_owned()),
            engine: "vapoursynth".to_string(),
            elapsed_ms,
            error: None,
        })
    } else {
        let _ = std::fs::remove_file(output);
        let msg = format!(
            "vspipe exit: {:?}, ffmpeg exit: {:?}\n{}\n{}",
            vs_status.code(),
            ff_status.code(),
            vs_tail.join("\n"),
            ff_err.trim()
        );
        Ok(BlurRenderResult {
            ok: false,
            input: input_str,
            output: None,
            engine: "vapoursynth".to_string(),
            elapsed_ms,
            error: Some(msg.trim().to_string()),
        })
    }
}

pub fn build_svfi_ini_config(
    svfi_dir: &Path,
    settings: &BlurSettings,
    src_fps: f64,
    target_fps: f64,
) -> String {
    let algo = if settings.svfi_algo.trim().is_empty() {
        "rife"
    } else {
        settings.svfi_algo.trim()
    };
    let model = if settings.svfi_model.trim().is_empty() {
        "official_4.26"
    } else {
        settings.svfi_model.trim()
    };
    let auto_scale = settings.rife_scale <= 0.0;
    let rife_scale = if auto_scale { 1.0 } else { settings.rife_scale };
    let scdet_threshold = (settings.sc_threshold * 100.0).clamp(5.0, 50.0).round() as i32;
    let remove_dup_mode = if settings.deduplicate { 1 } else { 0 };
    let app_dir_escaped = shell_path(svfi_dir).to_string_lossy().replace('\\', "\\\\");

    format!(
        "[General]\n\
         app_dir={app_dir_escaped}\n\
         input_fps={src_fps:.6}\n\
         target_fps={target_fps:.6}\n\
         is_exp_prior=false\n\
         vfi_algo={algo}\n\
         vfi_model={model}\n\
         use_vfi_gpu={}\n\
         use_vfi_fp16={}\n\
         use_rife_forward_ensemble={}\n\
         use_rife_auto_scale={auto_scale}\n\
         rife_scale={rife_scale:.2}\n\
         is_no_scdet={}\n\
         scdet_threshold={scdet_threshold}\n\
         remove_dup_mode={remove_dup_mode}\n\
         remove_dup_threshold={}\n\
         is_save_audio=false\n\
         is_save_subs=false\n\
         is_keep_cache=false\n\
         is_safe_fps=true\n\
         use_hwaccel_decode={}\n\
         is_no_dedup_render=true\n\
         is_rude_exit=true\n\
         dumb_mode=true\n",
        settings.rife_gpu_index.max(0),
        settings.rife_fp16,
        settings.rife_ensemble,
        !settings.scene_detect,
        settings.deduplicate_threshold,
        settings.gpu_decoding,
    )
}

fn append_post_vfi_filters(
    vf_parts: &mut Vec<String>,
    settings: &BlurSettings,
    working_fps: f64,
) -> Result<(), String> {
    let out_fps = settings.blur_output_fps.max(1) as f64;
    if settings.blur && settings.blur_amount > 0.0 {
        let frame_gap = (working_fps / out_fps).floor() as usize;
        let mut blur_frames = ((frame_gap as f64) * settings.blur_amount).floor() as usize;
        if blur_frames > 0 {
            if blur_frames % 2 == 0 {
                blur_frames += 1;
            }
            let capped_frames = blur_frames.min(127);
            let weights = compute_weights(
                capped_frames,
                &settings.blur_weighting,
                settings.blur_weighting_gaussian_std_dev,
                settings.blur_weighting_gaussian_mean,
                settings.blur_weighting_gaussian_bound,
            )?;
            let weight_str = weights
                .iter()
                .map(|w| format!("{w:.6}"))
                .collect::<Vec<_>>()
                .join(" ");
            vf_parts.push(format!(
                "tmix=frames={capped_frames}:weights='{weight_str}'"
            ));
        }
        vf_parts.push(format!("fps={}", settings.blur_output_fps.max(1)));
    }

    if settings.timescale
        && settings.output_timescale > 0.0
        && (settings.output_timescale - 1.0).abs() > 1e-6
    {
        vf_parts.push(format!("setpts={}*PTS", 1.0 / settings.output_timescale));
    }

    if settings.filters
        && ((settings.brightness - 1.0).abs() > 1e-4
            || (settings.contrast - 1.0).abs() > 1e-4
            || (settings.saturation - 1.0).abs() > 1e-4)
    {
        vf_parts.push(format!(
            "eq=brightness={:.4}:contrast={:.4}:saturation={:.4}",
            settings.brightness - 1.0,
            settings.contrast,
            settings.saturation
        ));
    }

    Ok(())
}

fn configure_ffmpeg_output_args(
    ff_cmd: &mut Command,
    output: &Path,
    settings: &BlurSettings,
    probe: &BlurVideoProbe,
) {
    ff_cmd
        .args(build_encoder_args(
            &settings.gpu_type,
            &settings.codec,
            settings.quality,
            &settings.encode_profile,
        ))
        .args(["-pix_fmt", "yuv420p"]);

    if probe.has_audio && settings.timescale {
        let total_scale = if settings.input_timescale > 0.0 {
            settings.output_timescale / settings.input_timescale
        } else {
            settings.output_timescale
        };
        if let Some(af) = build_audio_timescale_filter(
            total_scale,
            settings.output_timescale_audio_pitch,
            probe.sample_rate,
        ) {
            ff_cmd.args(["-af", &af]);
        }
    }

    if !settings.custom_ffmpeg_filters.trim().is_empty() {
        ff_cmd.args(split_cli_tokens(&settings.custom_ffmpeg_filters));
    }

    ff_cmd
        .args(["-progress", "pipe:2", "-nostats"])
        .arg(shell_path(output))
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
}

fn expected_output_frames(settings: &BlurSettings, probe: &BlurVideoProbe, out_fps: f64) -> u64 {
    if probe.duration_s > 0.0 {
        let scale = if settings.timescale && settings.output_timescale > 0.0 {
            settings.input_timescale.max(0.01) / settings.output_timescale
        } else {
            1.0
        };
        (probe.duration_s * scale * out_fps).round() as u64
    } else {
        probe.total_frames
    }
}

fn spawn_ffmpeg_progress_thread(
    app: &AppHandle,
    input_str: &str,
    stage: &'static str,
    expected_out_frames: u64,
    ff_stderr: std::process::ChildStderr,
) -> std::thread::JoinHandle<Vec<String>> {
    let app_clone = app.clone();
    let input_clone = input_str.to_string();
    std::thread::spawn(move || {
        let mut last_frame = 0_u64;
        let mut last_fps = 0.0_f64;
        read_cr_lf_lines(ff_stderr, |line| {
            let trimmed = line.trim();
            if let Some(val) = trimmed.strip_prefix("frame=") {
                if let Ok(f) = val.trim().parse::<u64>() {
                    last_frame = f;
                }
            } else if let Some(val) = trimmed.strip_prefix("fps=") {
                if let Ok(r) = val.trim().parse::<f64>() {
                    last_fps = r;
                }
            } else if trimmed.starts_with("progress=") {
                emit_progress(
                    &app_clone,
                    &input_clone,
                    stage,
                    last_frame,
                    expected_out_frames,
                    last_fps,
                    trimmed,
                );
            }
        })
    })
}

fn render_svfi_pipeline(
    app: &AppHandle,
    manager: &BlurJobManager,
    input: &Path,
    output: &Path,
    settings: &BlurSettings,
    runtime: &BlurRuntimeInfo,
    probe: &BlurVideoProbe,
) -> Result<BlurRenderResult, String> {
    let started = Instant::now();
    let input_str = shell_path(input).to_string_lossy().into_owned();
    let svfi_dir = runtime
        .svfi_dir
        .as_deref()
        .ok_or_else(|| "SVFI directory not found".to_string())?;
    let svfi_ols = runtime
        .svfi_ols_path
        .as_deref()
        .ok_or_else(|| "SVFI one_line_shot_args.exe not found".to_string())?;
    let ffmpeg = runtime
        .ffmpeg_path
        .as_deref()
        .ok_or_else(|| "FFmpeg not found".to_string())?;

    let src_fps = (probe.fps_num as f64) / (probe.fps_den.max(1) as f64);
    let target_fps = if settings.interpolate {
        parse_target_fps_setting(&settings.interpolated_fps, src_fps).max(src_fps)
    } else {
        src_fps
    };

    let task_id: String = uuid::Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(13)
        .collect();
    struct SvfiTempGuard<'a> {
        app: &'a AppHandle,
        job_id: String,
        ini_path: PathBuf,
    }
    impl Drop for SvfiTempGuard<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.ini_path);
            if let Some(queue) = self.app.try_state::<BatchQueueManager>() {
                queue.cleanup_temp_job(&self.job_id);
            }
        }
    }

    let ini_path = std::env::temp_dir().join(format!("x1t_svfi_{task_id}.ini"));
    let tracker_id = format!("svfi-{task_id}");
    if let Some(queue) = app.try_state::<BatchQueueManager>() {
        queue.register_temp_path(&tracker_id, ini_path.clone());
    }
    let _ini_guard = SvfiTempGuard {
        app,
        job_id: tracker_id,
        ini_path: ini_path.clone(),
    };
    let ini_text = build_svfi_ini_config(Path::new(svfi_dir), settings, src_fps, target_fps);
    std::fs::write(&ini_path, ini_text).map_err(|e| format!("failed to write SVFI config: {e}"))?;

    let mut vf_parts: Vec<String> = Vec::new();
    if settings.timescale
        && settings.input_timescale > 0.0
        && (settings.input_timescale - 1.0).abs() > 1e-6
    {
        vf_parts.push(format!("setpts={}*PTS", settings.input_timescale));
    }
    append_post_vfi_filters(&mut vf_parts, settings, target_fps)?;

    let mut svfi_cmd = new_bg_command(Path::new(svfi_ols));
    svfi_cmd
        .current_dir(svfi_dir)
        .arg("-i")
        .arg(shell_path(input))
        .arg("--config")
        .arg(shell_path(&ini_path))
        .arg("-t")
        .arg(&task_id)
        .arg("--pipe-out")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut svfi_child = svfi_cmd
        .spawn()
        .map_err(|e| format!("failed to start SVFI OLS: {e}"))?;
    let svfi_pid = svfi_child.id();
    manager.register_pid(svfi_pid);

    let svfi_stdout = match svfi_child.stdout.take() {
        Some(s) => s,
        None => {
            manager.unregister_pid(svfi_pid);
            let _ = svfi_child.kill();
            let _ = svfi_child.wait();
            return Err("failed to capture SVFI stdout".to_string());
        }
    };
    let svfi_stderr = match svfi_child.stderr.take() {
        Some(s) => s,
        None => {
            manager.unregister_pid(svfi_pid);
            let _ = svfi_child.kill();
            let _ = svfi_child.wait();
            return Err("failed to capture SVFI stderr".to_string());
        }
    };

    let mut ff_cmd = new_bg_command(Path::new(ffmpeg));
    ff_cmd
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "yuv4mpegpipe",
            "-i",
            "-",
        ])
        .arg("-i")
        .arg(shell_path(input))
        .args(["-map", "0:v:0", "-map", "1:a?"]);
    if !vf_parts.is_empty() {
        ff_cmd.args(["-vf", &vf_parts.join(",")]);
    }
    configure_ffmpeg_output_args(&mut ff_cmd, output, settings, probe);
    ff_cmd.stdin(Stdio::from(svfi_stdout));

    let mut ff_child = match ff_cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            manager.unregister_pid(svfi_pid);
            let _ = svfi_child.kill();
            let _ = svfi_child.wait();
            return Err(format!("failed to start FFmpeg: {e}"));
        }
    };
    let ff_pid = ff_child.id();
    manager.register_pid(ff_pid);

    let ff_stderr = ff_child
        .stderr
        .take()
        .ok_or_else(|| "failed to capture FFmpeg stderr".to_string())?;
    let out_fps = settings.blur_output_fps.max(1) as f64;
    let expected_out_frames = expected_output_frames(settings, probe, out_fps);
    let ff_thread =
        spawn_ffmpeg_progress_thread(app, &input_str, "svfi", expected_out_frames, ff_stderr);

    let app_clone = app.clone();
    let input_clone = input_str.clone();
    let svfi_thread = std::thread::spawn(move || {
        read_cr_lf_lines(svfi_stderr, |line| {
            let trimmed = line.trim();
            if !trimmed.is_empty() && trimmed.to_ascii_lowercase().contains("trt") {
                emit_progress(&app_clone, &input_clone, "trt-build", 0, 0, 0.0, trimmed);
            }
        })
    });

    let svfi_status = svfi_child.wait().map_err(|e| e.to_string())?;
    let ff_status = ff_child.wait().map_err(|e| e.to_string())?;
    manager.unregister_pid(svfi_pid);
    manager.unregister_pid(ff_pid);

    let svfi_tail = svfi_thread.join().unwrap_or_default();
    let ff_tail = ff_thread.join().unwrap_or_default();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    if manager.is_cancelled() {
        let _ = std::fs::remove_file(output);
        return Ok(BlurRenderResult {
            ok: false,
            input: input_str,
            output: None,
            engine: "svfi".to_string(),
            elapsed_ms,
            error: Some("Render cancelled".to_string()),
        });
    }

    if svfi_status.success() && ff_status.success() && output.is_file() {
        emit_progress(app, &input_str, "done", 1, 1, 0.0, "Completed");
        Ok(BlurRenderResult {
            ok: true,
            input: input_str,
            output: Some(shell_path(output).to_string_lossy().into_owned()),
            engine: "svfi".to_string(),
            elapsed_ms,
            error: None,
        })
    } else {
        let _ = std::fs::remove_file(output);
        let svfi_log = svfi_tail.join("\n");
        let steam_err = svfi_log.contains("SteamNotLoadedException")
            || svfi_log.contains("Failed to initiate Steam API");
        let msg = if steam_err {
            format!(
                "Steam client must be running to use SVFI engine.\n{}",
                svfi_log.trim()
            )
        } else {
            format!(
                "svfi exit: {:?}, ffmpeg exit: {:?}\n{}\n{}",
                svfi_status.code(),
                ff_status.code(),
                svfi_log,
                ff_tail.join("\n")
            )
        };
        Ok(BlurRenderResult {
            ok: false,
            input: input_str,
            output: None,
            engine: "svfi".to_string(),
            elapsed_ms,
            error: Some(msg.trim().to_string()),
        })
    }
}

fn render_ffmpeg_native(
    app: &AppHandle,
    manager: &BlurJobManager,
    input: &Path,
    output: &Path,
    settings: &BlurSettings,
    runtime: &BlurRuntimeInfo,
    probe: &BlurVideoProbe,
) -> Result<BlurRenderResult, String> {
    let started = Instant::now();
    let input_str = shell_path(input).to_string_lossy().into_owned();
    let ffmpeg = runtime
        .ffmpeg_path
        .as_deref()
        .ok_or_else(|| "FFmpeg not found".to_string())?;

    let src_fps = (probe.fps_num as f64) / (probe.fps_den.max(1) as f64);
    let mut vf_parts: Vec<String> = Vec::new();

    if settings.timescale
        && settings.input_timescale > 0.0
        && (settings.input_timescale - 1.0).abs() > 1e-6
    {
        vf_parts.push(format!("setpts={}*PTS", settings.input_timescale));
    }

    let mut working_fps = src_fps;
    if settings.interpolate {
        let target_fps = parse_target_fps_setting(&settings.interpolated_fps, src_fps);
        if target_fps > src_fps {
            let capped_fps = target_fps.min(480.0);
            vf_parts.push(format!(
                "minterpolate=fps={capped_fps:.2}:mi_mode=mci:mc_mode=aobmc:me_mode=bidir:vsbmc=1"
            ));
            working_fps = capped_fps;
        }
    }

    let out_fps = settings.blur_output_fps.max(1) as f64;
    append_post_vfi_filters(&mut vf_parts, settings, working_fps)?;

    let mut ff_cmd = new_bg_command(Path::new(ffmpeg));
    ff_cmd
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(shell_path(input));

    if !vf_parts.is_empty() {
        ff_cmd.args(["-vf", &vf_parts.join(",")]);
    }

    configure_ffmpeg_output_args(&mut ff_cmd, output, settings, probe);

    let mut ff_child = ff_cmd
        .spawn()
        .map_err(|e| format!("failed to start FFmpeg: {e}"))?;
    let ff_pid = ff_child.id();
    manager.register_pid(ff_pid);

    let ff_stderr = ff_child
        .stderr
        .take()
        .ok_or_else(|| "failed to capture FFmpeg stderr".to_string())?;

    let expected_out_frames = expected_output_frames(settings, probe, out_fps);
    let err_thread =
        spawn_ffmpeg_progress_thread(app, &input_str, "ffmpeg", expected_out_frames, ff_stderr);

    let status = ff_child.wait().map_err(|e| e.to_string())?;
    manager.unregister_pid(ff_pid);
    let tail = err_thread.join().unwrap_or_default();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    if manager.is_cancelled() {
        let _ = std::fs::remove_file(output);
        return Ok(BlurRenderResult {
            ok: false,
            input: input_str,
            output: None,
            engine: "ffmpeg".to_string(),
            elapsed_ms,
            error: Some("Render cancelled".to_string()),
        });
    }

    if status.success() && output.is_file() {
        emit_progress(app, &input_str, "done", 1, 1, 0.0, "Completed");
        Ok(BlurRenderResult {
            ok: true,
            input: input_str,
            output: Some(shell_path(output).to_string_lossy().into_owned()),
            engine: "ffmpeg".to_string(),
            elapsed_ms,
            error: None,
        })
    } else {
        let _ = std::fs::remove_file(output);
        Ok(BlurRenderResult {
            ok: false,
            input: input_str,
            output: None,
            engine: "ffmpeg".to_string(),
            elapsed_ms,
            error: Some(tail.join("\n")),
        })
    }
}

fn model_fallback_rank(name: &str) -> (bool, Vec<u32>, &str) {
    let lower = name.to_ascii_lowercase();
    let is_lite = lower.contains("lite");
    let nums: Vec<u32> = lower
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();
    (is_lite, nums, name)
}

fn pick_preferred_fallback_model(discovered_models: &[String]) -> Option<&str> {
    discovered_models
        .iter()
        .max_by_key(|name| model_fallback_rank(name))
        .map(String::as_str)
}

fn resolve_native_model_for_job(
    settings: &BlurSettings,
    runtime: &BlurRuntimeInfo,
    width: u32,
    height: u32,
) -> Option<PathBuf> {
    let discovery =
        x1t_blur::rife::discover_native_runtime(runtime.svfi_dir.as_deref().map(Path::new));
    let scale_variant =
        x1t_blur::settings::resolve_scale_variant(settings.rife_scale, width, height);
    x1t_blur::rife::resolve_onnx_model_path_in_dirs(
        &discovery.model_search_dirs,
        &settings.rife_model_variant,
        scale_variant,
    )
    .or_else(|| {
        (scale_variant == x1t_blur::settings::ScaleVariant::Scale05).then(|| {
            x1t_blur::rife::resolve_onnx_model_path_in_dirs(
                &discovery.model_search_dirs,
                &settings.rife_model_variant,
                x1t_blur::settings::ScaleVariant::Scale10,
            )
        })?
    })
    .or_else(|| {
        pick_preferred_fallback_model(&discovery.discovered_models).and_then(|name| {
            discovery
                .model_search_dirs
                .iter()
                .map(|d| d.join(name))
                .find(|p| p.is_file())
        })
    })
}

pub fn get_native_runtime_status(
    svfi_dir: Option<&str>,
) -> x1t_blur::runtime_manager::RuntimeInstallStatus {
    let resolved_svfi = resolve_svfi_dir(svfi_dir).map(|(dir, _, _)| dir);
    x1t_blur::runtime_manager::inspect_runtime_status(resolved_svfi.as_deref())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn should_emit_runtime_progress(
    last_emit: &mut Option<Instant>,
    stage: &str,
    percent: f64,
    now: Instant,
) -> bool {
    let is_terminal = stage == "done" || stage == "error" || percent >= 100.0;
    if is_terminal
        || last_emit.is_none_or(|t| {
            now.saturating_duration_since(t) >= std::time::Duration::from_millis(150)
        })
    {
        *last_emit = Some(now);
        true
    } else {
        false
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub async fn install_native_runtime(
    app: AppHandle,
    manager: &BlurJobManager,
    runtime_dir: Option<String>,
    svfi_dir: Option<String>,
) -> Result<BlurRuntimeInfo, String> {
    let _install_guard = manager.begin_install()?;
    manager.reset_install_cancel();
    let resolved_svfi = resolve_svfi_dir(svfi_dir.as_deref()).map(|(dir, _, _)| dir);
    let runtime_root = x1t_blur::rife::managed_blur_runtime_dir();
    let manifest = x1t_blur::manifest::RuntimeManifest::default();
    let mut last_emit: Option<Instant> = None;

    x1t_blur::runtime_manager::install_default_runtime(
        &runtime_root,
        resolved_svfi.as_deref(),
        &manifest,
        manager.install_cancel_flag(),
        |prog| {
            if should_emit_runtime_progress(
                &mut last_emit,
                &prog.stage,
                prog.percent,
                Instant::now(),
            ) {
                let _ = app.emit("x1t:blur-runtime-progress", &prog);
            }
        },
    )
    .await
    .map_err(String::from)?;

    Ok(detect_runtime_with_svfi(
        Some(&app),
        runtime_dir.as_deref(),
        svfi_dir.as_deref(),
    ))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub async fn install_gpu_pack(
    app: AppHandle,
    manager: &BlurJobManager,
    svfi_dir: Option<String>,
) -> Result<x1t_blur::runtime_manager::RuntimeInstallStatus, String> {
    let _install_guard = manager.begin_install()?;
    manager.reset_install_cancel();
    let resolved_svfi = resolve_svfi_dir(svfi_dir.as_deref()).map(|(dir, _, _)| dir);
    let runtime_root = x1t_blur::rife::managed_blur_runtime_dir();
    let ort_gpu_dir = x1t_blur::rife::managed_ort_gpu_dir();
    let manifest = x1t_blur::manifest::RuntimeManifest::default();
    let mut last_emit: Option<Instant> = None;

    x1t_blur::runtime_manager::install_gpu_runtime_pack(
        &runtime_root,
        &ort_gpu_dir,
        resolved_svfi.as_deref(),
        &manifest,
        manager.install_cancel_flag(),
        |prog| {
            if should_emit_runtime_progress(
                &mut last_emit,
                &prog.stage,
                prog.percent,
                Instant::now(),
            ) {
                let _ = app.emit("x1t:blur-runtime-progress", &prog);
            }
        },
    )
    .await
    .map_err(String::from)
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub async fn install_native_runtime(
    _app: AppHandle,
    _manager: &BlurJobManager,
    _runtime_dir: Option<String>,
    _svfi_dir: Option<String>,
) -> Result<BlurRuntimeInfo, String> {
    Err("Native GPU runtime installation is only supported on desktop".to_string())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub async fn install_gpu_pack(
    _app: AppHandle,
    _manager: &BlurJobManager,
    _svfi_dir: Option<String>,
) -> Result<x1t_blur::runtime_manager::RuntimeInstallStatus, String> {
    Err("GPU Pack installation is only supported on desktop".to_string())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[allow(clippy::too_many_arguments)]
fn render_native_pipeline(
    app: &AppHandle,
    manager: &BlurJobManager,
    input: &Path,
    output: &Path,
    settings: &BlurSettings,
    runtime: &BlurRuntimeInfo,
    probe: &BlurVideoProbe,
    should_keep_cached: impl FnOnce() -> bool,
) -> Result<BlurRenderResult, String> {
    let started = Instant::now();
    let input_str = shell_path(input).to_string_lossy().into_owned();
    let ffmpeg = runtime
        .ffmpeg_path
        .as_deref()
        .ok_or_else(|| "FFmpeg not found".to_string())?;
    if probe.width == 0 || probe.height == 0 {
        return Err("Failed to determine video dimensions for native pipeline".to_string());
    }

    let discovery =
        x1t_blur::rife::discover_native_runtime(runtime.svfi_dir.as_deref().map(Path::new));
    let ort_dll = discovery
        .ort_dll
        .as_deref()
        .ok_or_else(|| "Native ONNX Runtime (onnxruntime.dll) is not installed".to_string())?;

    let mut active_model_name = String::new();
    let mut cache_state: Option<(RifeSessionKey, u64)> = None;
    let mut reused_session = false;
    let mut ort_interp = if settings.interpolate {
        let model_path = resolve_native_model_for_job(settings, runtime, probe.width, probe.height)
            .ok_or_else(|| {
                format!(
                    "Native RIFE ONNX model not found in {}",
                    discovery.models_dir.display()
                )
            })?;
        active_model_name = model_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("rife.onnx")
            .to_string();
        let backend =
            resolve_rife_backend(&settings.rife_backend, None, &discovery.available_backends);
        let trt_cache = Path::new(&runtime.trt_cache_dir);
        let key = RifeSessionKey {
            ort_dll: ort_dll.to_path_buf(),
            model_path: model_path.clone(),
            backend: backend.trim().to_ascii_lowercase(),
            gpu_index: settings.rife_gpu_index.max(0),
            fp16: settings.rife_fp16,
            ensemble: settings.rife_ensemble,
            trt_cache_dir: trt_cache.to_path_buf(),
        };
        // Drop-Before-Create: mismatched session is dropped outside the lock before new() runs.
        let (cached, cache_gen) = manager.rife_cache.take_or_drop_mismatched(&key);
        let interp = match cached {
            Some(existing) => {
                reused_session = true;
                existing
            }
            None => x1t_blur::rife::OrtRifeInterpolator::new(
                ort_dll,
                &model_path,
                &backend,
                settings.rife_gpu_index,
                settings.rife_fp16,
                settings.rife_ensemble,
                Some(trt_cache),
            )
            .map_err(String::from)?,
        };
        cache_state = Some((key, cache_gen));
        Some(interp)
    } else {
        manager.evict_rife_session_cache();
        None
    };

    let stage_label = ort_interp
        .as_ref()
        .map(|i| format!("native ({})", i.active_ep()))
        .unwrap_or_else(|| "native".to_string());

    if ort_interp.is_some() {
        let init_msg = if reused_session {
            format!("Reusing cached {stage_label} ({active_model_name})")
        } else {
            format!("Initialized {stage_label} ({active_model_name})")
        };
        emit_progress(
            app,
            &input_str,
            &stage_label,
            0,
            probe.total_frames,
            0.0,
            &init_msg,
        );
    }

    let mut spawned_pids = Vec::new();
    let src_fps = (probe.fps_num as f64) / (probe.fps_den.max(1) as f64);
    let out_fps = if settings.blur {
        settings.blur_output_fps.max(1)
    } else if settings.interpolate {
        parse_target_fps_setting(&settings.interpolated_fps, src_fps)
            .round()
            .max(1.0) as u32
    } else {
        src_fps.round().max(1.0) as u32
    };

    let source = x1t_blur::pipe_io::FfmpegPipeSource::spawn(
        Path::new(ffmpeg),
        &shell_path(input),
        probe.width as usize,
        probe.height as usize,
        settings,
        |pid| {
            manager.register_pid(pid);
            spawned_pids.push(pid);
        },
    )
    .map_err(String::from)?;

    let sink = match x1t_blur::pipe_io::FfmpegPipeSink::spawn(
        Path::new(ffmpeg),
        &shell_path(input),
        &shell_path(output),
        probe.width as usize,
        probe.height as usize,
        out_fps,
        probe.has_audio,
        probe.sample_rate,
        settings,
        |pid| {
            manager.register_pid(pid);
            spawned_pids.push(pid);
        },
    ) {
        Ok(s) => s,
        Err(e) => {
            for pid in spawned_pids {
                manager.unregister_pid(pid);
            }
            return Err(e.to_string());
        }
    };

    let mut last_progress_emit: Option<Instant> = None;
    let res = x1t_blur::pipeline::run_native_blur_pipeline(
        Box::new(source),
        Box::new(sink),
        ort_interp
            .as_mut()
            .map(|i| i as &mut dyn x1t_blur::rife::FrameInterpolator),
        settings,
        src_fps,
        (probe.total_frames > 0).then_some(probe.total_frames),
        manager.cancel_flag(),
        |p| {
            let is_final = p.total_frames > 0 && p.frame >= p.total_frames;
            let should_emit = is_final
                || last_progress_emit
                    .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(100));
            if should_emit {
                last_progress_emit = Some(Instant::now());
                emit_progress(
                    app,
                    &input_str,
                    &stage_label,
                    p.frame,
                    p.total_frames,
                    p.fps,
                    &format!("Frame {}/{} ({:.1} fps)", p.frame, p.total_frames, p.fps),
                );
            }
        },
    );

    for pid in spawned_pids {
        manager.unregister_pid(pid);
    }

    let elapsed_ms = started.elapsed().as_millis() as u64;
    match res {
        Ok(_) if output.is_file() => {
            if should_keep_cached() {
                if let (Some(interp), Some((key, cache_gen))) = (ort_interp.take(), cache_state) {
                    manager.rife_cache.put_if_unchanged(key, interp, cache_gen);
                }
            } else {
                drop(ort_interp);
                manager.evict_rife_session_cache();
            }
            emit_progress(app, &input_str, "done", 1, 1, 0.0, "Completed");
            Ok(BlurRenderResult {
                ok: true,
                input: input_str,
                output: Some(shell_path(output).to_string_lossy().into_owned()),
                engine: "native".to_string(),
                elapsed_ms,
                error: None,
            })
        }
        Ok(_) => {
            drop(ort_interp);
            manager.evict_rife_session_cache();
            let _ = std::fs::remove_file(output);
            Ok(BlurRenderResult {
                ok: false,
                input: input_str,
                output: None,
                engine: "native".to_string(),
                elapsed_ms,
                error: Some("Native pipeline finished without producing output file".to_string()),
            })
        }
        Err(x1t_blur::BlurError::Cancelled) => {
            drop(ort_interp);
            manager.evict_rife_session_cache();
            let _ = std::fs::remove_file(output);
            Ok(BlurRenderResult {
                ok: false,
                input: input_str,
                output: None,
                engine: "native".to_string(),
                elapsed_ms,
                error: Some("Render cancelled".to_string()),
            })
        }
        Err(e) => {
            drop(ort_interp);
            manager.evict_rife_session_cache();
            let _ = std::fs::remove_file(output);
            Ok(BlurRenderResult {
                ok: false,
                input: input_str,
                output: None,
                engine: "native".to_string(),
                elapsed_ms,
                error: Some(e.to_string()),
            })
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[allow(clippy::too_many_arguments)]
fn render_native_pipeline(
    _app: &AppHandle,
    _manager: &BlurJobManager,
    _input: &Path,
    _output: &Path,
    _settings: &BlurSettings,
    _runtime: &BlurRuntimeInfo,
    _probe: &BlurVideoProbe,
    _should_keep_cached: impl FnOnce() -> bool,
) -> Result<BlurRenderResult, String> {
    Err("Native ONNX Runtime blur engine is only supported on desktop".to_string())
}

pub(crate) fn select_auto_engine(
    settings: &BlurSettings,
    runtime: &BlurRuntimeInfo,
    has_native_model: bool,
    native_backends: &[String],
) -> &'static str {
    // Native ORT pipeline only implements RIFE; SVP, pre-interpolation, and deduplicate require VapourSynth.
    let needs_vapoursynth_feature = (settings.interpolate
        && (settings.interpolation_method.eq_ignore_ascii_case("svp") || settings.pre_interpolate))
        || settings.deduplicate;
    if needs_vapoursynth_feature && runtime.vapoursynth_available {
        return "vapoursynth";
    }

    if settings.interpolate && settings.interpolation_method.eq_ignore_ascii_case("rife") {
        let req_backend = settings.rife_backend.trim().to_ascii_lowercase();
        let wants_trt = req_backend == "trt" || req_backend == "auto" || req_backend.is_empty();
        let vs_has_trt = runtime.available_backends.iter().any(|b| b == "trt");
        let native_has_fast_cuda = native_backends.iter().any(|b| b == "trt" || b == "cuda");
        if runtime.vapoursynth_available && wants_trt && vs_has_trt && !native_has_fast_cuda {
            return "vapoursynth";
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if runtime.native_available && (!settings.interpolate || has_native_model) {
        return "native";
    }

    let _ = (has_native_model, native_backends);
    if runtime.vapoursynth_available {
        "vapoursynth"
    } else if runtime.svfi_available {
        "svfi"
    } else {
        "ffmpeg"
    }
}

pub fn render_video(
    app: &AppHandle,
    manager: &BlurJobManager,
    input: &Path,
    settings: &BlurSettings,
) -> Result<BlurRenderResult, String> {
    render_video_with_cache(app, manager, input, settings, || false)
}

pub(crate) fn render_video_with_cache(
    app: &AppHandle,
    manager: &BlurJobManager,
    input: &Path,
    settings: &BlurSettings,
    should_keep_cached: impl FnOnce() -> bool,
) -> Result<BlurRenderResult, String> {
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", input.display()));
    }
    let _render_guard = manager.begin_render()?;
    manager.reset_cancel();

    let runtime = detect_runtime_with_svfi(
        Some(app),
        Some(&settings.runtime_dir),
        Some(&settings.svfi_dir),
    );
    let ffprobe = runtime
        .ffprobe_path
        .as_deref()
        .ok_or_else(|| "ffprobe not found".to_string())?;
    let probe = probe_video_for_blur(Path::new(ffprobe), input)?;

    let output = resolve_output_path(input, settings);
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    match settings.engine.trim() {
        "native" => {
            if !runtime.native_available {
                return Err("Native ONNX Runtime is not available".to_string());
            }
            render_native_pipeline(
                app,
                manager,
                input,
                &output,
                settings,
                &runtime,
                &probe,
                should_keep_cached,
            )
        }
        "vapoursynth" => {
            if !runtime.vapoursynth_available {
                return Err("VapourSynth runtime is not available".to_string());
            }
            render_vapoursynth(app, manager, input, &output, settings, &runtime, &probe)
        }
        "svfi" => {
            if !runtime.svfi_available {
                return Err("SVFI runtime is not available".to_string());
            }
            render_svfi_pipeline(app, manager, input, &output, settings, &runtime, &probe)
        }
        "ffmpeg" => render_ffmpeg_native(app, manager, input, &output, settings, &runtime, &probe),
        _ => {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let (has_native_model, native_backends) = {
                let discovery = x1t_blur::rife::discover_native_runtime(
                    runtime.svfi_dir.as_deref().map(Path::new),
                );
                let has_model = !settings.interpolate
                    || resolve_native_model_for_job(settings, &runtime, probe.width, probe.height)
                        .is_some();
                (has_model, discovery.available_backends)
            };
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let (has_native_model, native_backends): (bool, Vec<String>) = (false, Vec::new());

            match select_auto_engine(settings, &runtime, has_native_model, &native_backends) {
                "native" => render_native_pipeline(
                    app,
                    manager,
                    input,
                    &output,
                    settings,
                    &runtime,
                    &probe,
                    should_keep_cached,
                ),
                "vapoursynth" => {
                    render_vapoursynth(app, manager, input, &output, settings, &runtime, &probe)
                }
                "svfi" => {
                    render_svfi_pipeline(app, manager, input, &output, settings, &runtime, &probe)
                }
                _ => render_ffmpeg_native(app, manager, input, &output, settings, &runtime, &probe),
            }
        }
    }
}

const VSMLRT_RELEASES_API: &str =
    "https://api.github.com/repos/AmusementClub/vs-mlrt/releases/latest";

pub fn select_vsmlrt_assets(
    backend: &str,
    release_assets: &[VsMlrtAsset],
    has_models: bool,
) -> Result<Vec<VsMlrtAsset>, String> {
    let req = backend.trim().to_ascii_lowercase();
    let mut selected: Vec<VsMlrtAsset> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_prefix = |prefix: &str| {
        let mut matches: Vec<VsMlrtAsset> = release_assets
            .iter()
            .filter(|a| a.name.starts_with(prefix))
            .cloned()
            .collect();
        matches.sort_by(|a, b| a.name.cmp(&b.name));
        for asset in matches {
            if seen.insert(asset.name.clone()) {
                selected.push(asset);
            }
        }
    };

    match req.as_str() {
        "trt" => {
            push_prefix("vsmlrt-windows-x64-tensorrt.");
            push_prefix("scripts.");
        }
        "ort_dml" => {
            push_prefix("scripts.");
            push_prefix("VSORT-Windows-x64.");
            if !has_models {
                push_prefix("models.");
            }
        }
        "ov_gpu" => {
            push_prefix("scripts.");
            push_prefix("VSOV-Windows-x64.");
            if !has_models {
                push_prefix("models.");
            }
        }
        "all" => {
            push_prefix("vsmlrt-windows-x64-tensorrt.");
            push_prefix("VSORT-Windows-x64.");
            push_prefix("VSOV-Windows-x64.");
            push_prefix("scripts.");
            let has_trt_bundle = release_assets
                .iter()
                .any(|a| a.name.starts_with("vsmlrt-windows-x64-tensorrt."));
            if !has_trt_bundle && !has_models {
                push_prefix("models.");
            }
        }
        other => {
            return Err(format!("Unsupported vs-mlrt backend to install: {other}"));
        }
    }

    if selected.is_empty() {
        return Err(format!(
            "No matching release assets found for backend '{req}'"
        ));
    }

    Ok(selected)
}

pub fn resolve_7z_path(runtime_lib_dir: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(lib_dir) = runtime_lib_dir {
        candidates.push(lib_dir.join("vapoursynth").join("7z.exe"));
        candidates.push(lib_dir.join("7z.exe"));
    }
    #[cfg(windows)]
    {
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\blur\lib\vapoursynth\7z.exe",
        ));
        candidates.push(PathBuf::from(
            r"C:\Program Files\blur\lib\vapoursynth\7z.exe",
        ));
        candidates.push(PathBuf::from(r"C:\Program Files\7-Zip\7z.exe"));
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\7-Zip\7z.exe"));
    }
    for cand in candidates {
        if cand.is_file() {
            return Some(cand);
        }
    }
    find_in_path(&exe_name("7z"))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("create_dir {}: {e}", dst.display()))?;
    let entries = std::fs::read_dir(src).map_err(|e| format!("read_dir {}: {e}", src.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else if path.is_file() {
            std::fs::copy(&path, &target)
                .map_err(|e| format!("copy {} -> {}: {e}", path.display(), target.display()))?;
        }
    }
    Ok(())
}

pub fn flatten_extracted_plugins(staging_dir: &Path, dest_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("create_dir {}: {e}", dest_dir.display()))?;
    walk_flatten_dir(staging_dir, dest_dir)
}

fn walk_flatten_dir(dir: &Path, dest_dir: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("read_dir {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();

        if path.is_dir() {
            if lower == "models" {
                copy_dir_recursive(&path, &dest_dir.join("models"))?;
            } else if lower == "rife" {
                copy_dir_recursive(&path, &dest_dir.join("models").join("rife"))?;
            } else if lower == "vsmlrt-cuda" {
                copy_dir_recursive(&path, &dest_dir.join("vsmlrt-cuda"))?;
            } else {
                walk_flatten_dir(&path, dest_dir)?;
            }
        } else if path.is_file() {
            let is_plugin_file = lower == "vsmlrt.py"
                || lower.ends_with(".dll")
                || lower.ends_with(".exe")
                || lower.ends_with(".xml")
                || lower.ends_with(".json")
                || lower.ends_with(".bin");
            if is_plugin_file {
                std::fs::copy(&path, &dest_dir.join(&name))
                    .map_err(|e| format!("copy {}: {e}", path.display()))?;
            }
        }
    }
    Ok(())
}

fn emit_install_progress(
    app: &AppHandle,
    backend: &str,
    stage: &str,
    file: &str,
    downloaded_bytes: u64,
    total_bytes: u64,
    message: &str,
) {
    let percent = if total_bytes > 0 {
        ((downloaded_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let _ = app.emit(
        "x1t:blur-install-progress",
        BlurInstallProgress {
            backend: backend.to_string(),
            stage: stage.to_string(),
            file: file.to_string(),
            downloaded_bytes,
            total_bytes,
            percent,
            message: message.to_string(),
        },
    );
}

fn is_archive_entrypoint(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".7z") || lower.ends_with(".7z.001")
}

pub fn install_vsmlrt_backend(
    app: &AppHandle,
    manager: &BlurJobManager,
    backend: &str,
    custom_dir: Option<&str>,
) -> Result<BlurRuntimeInfo, String> {
    use std::time::Duration;

    let _install_guard = manager.begin_install()?;
    manager.reset_install_cancel();
    let runtime_before = detect_runtime(Some(app), custom_dir);
    let runtime_lib_dir = runtime_before
        .blur_script_path
        .as_deref()
        .and_then(|p| Path::new(p).parent().map(Path::to_path_buf));

    let seven_z = resolve_7z_path(runtime_lib_dir.as_deref()).ok_or_else(|| {
        "7z.exe not found (checked blur/lib/vapoursynth, 7-Zip, and PATH)".to_string()
    })?;

    let dest_dir = user_plugins_dir();
    std::fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("failed to create {}: {e}", dest_dir.display()))?;

    emit_install_progress(
        app,
        backend,
        "fetching",
        "",
        0,
        0,
        "Fetching latest vs-mlrt release metadata...",
    );

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build();

    let release_resp = agent
        .get(VSMLRT_RELEASES_API)
        .set("User-Agent", "x1t-hub")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("GitHub API request failed: {e}"))?;
    let release_body = release_resp
        .into_string()
        .map_err(|e| format!("failed to read release metadata: {e}"))?;
    let release_json: Value = serde_json::from_str(&release_body)
        .map_err(|e| format!("failed to parse release metadata: {e}"))?;

    let assets: Vec<VsMlrtAsset> = release_json
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "GitHub release metadata missing assets array".to_string())?
        .iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.to_string();
            let url = item.get("browser_download_url")?.as_str()?.to_string();
            let size = item.get("size").and_then(Value::as_u64).unwrap_or(0);
            Some(VsMlrtAsset { name, url, size })
        })
        .collect();

    let has_models = dest_dir.join("models").join("rife").is_dir();
    let selected = select_vsmlrt_assets(backend, &assets, has_models)?;
    let total_bytes: u64 = selected.iter().map(|a| a.size).sum();

    let downloads_dir = dest_dir.join(".downloads");
    let staging_dir = dest_dir.join(".staging");
    let _ = std::fs::remove_dir_all(&downloads_dir);
    let _ = std::fs::remove_dir_all(&staging_dir);
    std::fs::create_dir_all(&downloads_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&staging_dir).map_err(|e| e.to_string())?;

    // Drop guard: removes .downloads/.staging on every exit path, including `?` errors.
    struct DirCleanup<'a>(&'a Path, &'a Path);
    impl Drop for DirCleanup<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0);
            let _ = std::fs::remove_dir_all(self.1);
        }
    }
    let _dir_guard = DirCleanup(&downloads_dir, &staging_dir);
    let cleanup = || {};

    let mut downloaded_total: u64 = 0;
    let mut buf = vec![0u8; 256 * 1024];

    for asset in &selected {
        if manager.is_install_cancelled() {
            cleanup();
            return Err("Installation cancelled".to_string());
        }

        let target_file = downloads_dir.join(&asset.name);
        emit_install_progress(
            app,
            backend,
            "downloading",
            &asset.name,
            downloaded_total,
            total_bytes,
            &format!("Downloading {}...", asset.name),
        );

        let resp = match agent.get(&asset.url).set("User-Agent", "x1t-hub").call() {
            Ok(r) => r,
            Err(e) => {
                cleanup();
                return Err(format!("Download failed for {}: {e}", asset.name));
            }
        };

        let mut reader = resp.into_reader();
        let mut out_file = match std::fs::File::create(&target_file) {
            Ok(f) => f,
            Err(e) => {
                cleanup();
                return Err(format!("Failed to create {}: {e}", target_file.display()));
            }
        };

        let mut last_emit = Instant::now();
        loop {
            if manager.is_install_cancelled() {
                drop(out_file);
                cleanup();
                return Err("Installation cancelled".to_string());
            }
            let n = match reader.read(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    drop(out_file);
                    cleanup();
                    return Err(format!("Download interrupted for {}: {e}", asset.name));
                }
            };
            if n == 0 {
                break;
            }
            if let Err(e) = out_file.write_all(&buf[..n]) {
                drop(out_file);
                cleanup();
                return Err(format!("Write failed for {}: {e}", asset.name));
            }
            downloaded_total += n as u64;
            if last_emit.elapsed() >= Duration::from_millis(120) {
                emit_install_progress(
                    app,
                    backend,
                    "downloading",
                    &asset.name,
                    downloaded_total,
                    total_bytes,
                    &format!("Downloading {}...", asset.name),
                );
                last_emit = Instant::now();
            }
        }
    }

    let extract_targets: Vec<&VsMlrtAsset> = selected
        .iter()
        .filter(|a| is_archive_entrypoint(&a.name))
        .collect();

    for (idx, asset) in extract_targets.iter().enumerate() {
        if manager.is_install_cancelled() {
            cleanup();
            return Err("Installation cancelled".to_string());
        }

        let archive_path = downloads_dir.join(&asset.name);
        let stage_sub = staging_dir.join(format!("part_{idx}"));
        std::fs::create_dir_all(&stage_sub).map_err(|e| e.to_string())?;

        emit_install_progress(
            app,
            backend,
            "extracting",
            &asset.name,
            total_bytes,
            total_bytes,
            &format!("Extracting {}...", asset.name),
        );

        let mut cmd = new_bg_command(&seven_z);
        cmd.arg("x")
            .arg(shell_path(&archive_path))
            .arg(format!("-o{}", shell_path(&stage_sub).display()))
            .arg("-y")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                cleanup();
                return Err(format!("Failed to launch 7z.exe: {e}"));
            }
        };
        let pid = child.id();
        manager.register_install_pid(pid);
        let status = child.wait();
        manager.unregister_install_pid(pid);

        if manager.is_install_cancelled() {
            cleanup();
            return Err("Installation cancelled".to_string());
        }

        let status = match status {
            Ok(s) => s,
            Err(e) => {
                cleanup();
                return Err(format!("7z.exe failed for {}: {e}", asset.name));
            }
        };
        if !status.success() {
            cleanup();
            return Err(format!(
                "7z.exe exited with {:?} while extracting {}",
                status.code(),
                asset.name
            ));
        }

        if let Err(e) = flatten_extracted_plugins(&stage_sub, &dest_dir) {
            cleanup();
            return Err(e);
        }
    }

    cleanup();
    let updated = detect_runtime(Some(app), custom_dir);
    emit_install_progress(
        app,
        backend,
        "done",
        "",
        total_bytes,
        total_bytes,
        "Installation complete",
    );
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn compute_weights_all_curves_sum_to_one() {
        let curves = [
            "equal",
            "ascending",
            "descending",
            "pyramid",
            "gaussian",
            "gaussian_reverse",
            "gaussian_sym",
            "vegas",
            "1, 2, 3, 2, 1",
        ];
        for curve in curves {
            let w = compute_weights(7, curve, 2.0, 2.0, [0.0, 2.0]).expect(curve);
            assert_eq!(w.len(), 7, "curve={curve}");
            let sum: f64 = w.iter().sum();
            assert!(approx_eq(sum, 1.0), "curve={curve} sum={sum}");
        }

        let pyr = compute_weights(5, "pyramid", 1.0, 0.0, [0.0, 2.0]).unwrap();
        assert!(approx_eq(pyr[0], pyr[4]));
        assert!(approx_eq(pyr[1], pyr[3]));
        assert!(pyr[2] > pyr[1]);

        let gsym = compute_weights(5, "gaussian_sym", 1.0, 0.0, [0.0, 2.0]).unwrap();
        assert!(approx_eq(gsym[0], gsym[4]));
        assert!(approx_eq(gsym[1], gsym[3]));

        let vegas_even = compute_weights(4, "vegas", 1.0, 0.0, [0.0, 2.0]).unwrap();
        assert!(approx_eq(vegas_even[0], vegas_even[3]));
        assert!(vegas_even[1] > vegas_even[0]);

        let asc = compute_weights(5, "ascending", 1.0, 0.0, [0.0, 2.0]).unwrap();
        let desc = compute_weights(5, "descending", 1.0, 0.0, [0.0, 2.0]).unwrap();
        for i in 0..4 {
            assert!(asc[i] < asc[i + 1]);
            assert!(desc[i] > desc[i + 1]);
        }
    }

    #[test]
    fn encoder_args_match_expected_encoders() {
        let nv = build_encoder_args("nvidia", "h264", 18, "balanced");
        assert!(nv.contains(&"h264_nvenc".to_string()));
        let amd = build_encoder_args("amd", "hevc", 20, "balanced");
        assert!(amd.contains(&"hevc_amf".to_string()));
        let intel = build_encoder_args("intel", "av1", 22, "balanced");
        assert!(intel.contains(&"av1_qsv".to_string()));
        let cpu = build_encoder_args("cpu", "h264", 16, "balanced");
        assert!(cpu.contains(&"libx264".to_string()));
    }

    #[test]
    fn audio_timescale_chains_atempo_and_pitch() {
        assert_eq!(build_audio_timescale_filter(1.0, false, 48000), None);
        assert_eq!(
            build_audio_timescale_filter(0.25, false, 48000).as_deref(),
            Some("atempo=0.5,atempo=0.5")
        );
        assert_eq!(
            build_audio_timescale_filter(4.0, false, 48000).as_deref(),
            Some("atempo=2.0,atempo=2.0")
        );
        assert_eq!(
            build_audio_timescale_filter(0.5, true, 48000).as_deref(),
            Some("asetrate=24000,aresample=48000")
        );
    }

    #[test]
    fn settings_round_trip_and_vspipe_json_shape() {
        let dir =
            std::env::temp_dir().join(format!("x1t-blur-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("blur_settings.json");

        let mut s = BlurSettings::default();
        s.blur_weighting = "gaussian_sym".to_string();
        s.blur_amount = 1.25;
        s.codec = "hevc".to_string();
        save_blur_settings(&s, Some(&path)).expect("save");
        let loaded = load_blur_settings(Some(&path));
        assert_eq!(loaded, s);

        let rt = BlurRuntimeInfo {
            vapoursynth_available: true,
            vspipe_path: None,
            blur_script_path: None,
            rife_model_path: Some("C:/models/rife".to_string()),
            ffmpeg_path: None,
            ffprobe_path: None,
            active_engine: "vapoursynth".to_string(),
            available_backends: vec!["trt".into(), "ort_dml".into(), "ncnn_vk".into()],
            x1t_blur_script_path: None,
            trt_cache_dir: "C:/cache/trt".to_string(),
            user_plugins_dir: "C:/plugins".to_string(),
            svfi_available: true,
            svfi_dir: Some("E:/SteamLibrary/steamapps/common/SVFI".to_string()),
            svfi_ols_path: Some(
                "E:/SteamLibrary/steamapps/common/SVFI/one_line_shot_args.exe".to_string(),
            ),
            svfi_ncnn_models_dir: Some(
                "E:/SteamLibrary/steamapps/common/SVFI/models/vfi/ncnn_rife/models".to_string(),
            ),
            native_available: false,
            native_ready: false,
            native_ort_path: None,
            native_models: Vec::new(),
        };
        let vs_json = build_vspipe_settings_json(&s, &rt, "trt");
        assert!(vs_json["blur_weighting_gaussian_bound"].is_string());
        assert_eq!(vs_json["manual_svp"], false);
        assert_eq!(vs_json["rife_model"], "C:/models/rife");
        assert_eq!(vs_json["rife_backend"], "trt");
        assert_eq!(vs_json["rife_model_variant"], "rife-v4.25-lite");
        assert_eq!(vs_json["rife_fp16"], true);
        assert_eq!(vs_json["rife_ensemble"], false);
        assert_eq!(vs_json["rife_scale"], 0.5);
        assert_eq!(vs_json["rife_num_streams"], 2);
        assert_eq!(vs_json["scene_detect"], true);
        assert!((vs_json["sc_threshold"].as_f64().unwrap() - 0.15).abs() < 1e-6);
        assert_eq!(vs_json["trt_cache_dir"], "C:/cache/trt");
        assert_eq!(vs_json["user_plugins_dir"], "C:/plugins");
        assert_eq!(
            vs_json["svfi_ncnn_models_dir"],
            "E:/SteamLibrary/steamapps/common/SVFI/models/vfi/ncnn_rife/models"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_rife_gpus_deduplicates_indices() {
        let sample = "\
[0 NVIDIA GeForce RTX 4060]  queueC=2[8]
[0 NVIDIA GeForce RTX 4060]  bugsbn1=0
[1 Intel(R) UHD Graphics 770]  queueC=0[1]
";
        let gpus = parse_rife_gpu_lines(sample);
        assert_eq!(
            gpus,
            vec![
                BlurGpuInfo {
                    index: 0,
                    name: "NVIDIA GeForce RTX 4060".to_string()
                },
                BlurGpuInfo {
                    index: 1,
                    name: "Intel(R) UHD Graphics 770".to_string()
                },
            ]
        );
    }

    #[test]
    fn resolve_rife_backend_selects_expected_backend() {
        let all = vec![
            "trt".to_string(),
            "ort_dml".to_string(),
            "ov_gpu".to_string(),
            "ncnn_vk".to_string(),
        ];
        let no_trt = vec![
            "ort_dml".to_string(),
            "ov_gpu".to_string(),
            "ncnn_vk".to_string(),
        ];
        let only_ncnn = vec!["ncnn_vk".to_string()];

        assert_eq!(
            resolve_rife_backend("auto", Some("NVIDIA GeForce RTX 4070"), &all),
            "trt"
        );
        assert_eq!(
            resolve_rife_backend("auto", Some("NVIDIA GeForce RTX 4070"), &no_trt),
            "ort_dml"
        );
        assert_eq!(
            resolve_rife_backend("auto", Some("NVIDIA GeForce GTX 1660"), &all),
            "ort_dml"
        );
        assert_eq!(
            resolve_rife_backend("auto", Some("AMD Radeon RX 7800 XT"), &all),
            "ort_dml"
        );
        assert_eq!(
            resolve_rife_backend("auto", Some("Intel(R) Arc(TM) A770"), &all),
            "ov_gpu"
        );
        assert_eq!(
            resolve_rife_backend("auto", Some("Intel(R) Arc(TM) A770"), &only_ncnn),
            "ncnn_vk"
        );
        assert_eq!(
            resolve_rife_backend("trt", Some("NVIDIA GeForce RTX 4070"), &only_ncnn),
            "ncnn_vk"
        );
        assert_eq!(resolve_rife_backend("ort_dml", None, &all), "ort_dml");
    }

    #[test]
    fn encoder_args_respect_profiles_and_amf_qp_b_guard() {
        let nv_fast = build_encoder_args("nvidia", "h264", 18, "fast");
        assert!(nv_fast.windows(2).any(|w| w == ["-preset", "p3"]));
        assert!(nv_fast.windows(2).any(|w| w == ["-spatial-aq", "1"]));
        assert!(nv_fast.windows(2).any(|w| w == ["-multipass", "qres"]));

        let nv_bal = build_encoder_args("nvidia", "hevc", 18, "balanced");
        assert!(nv_bal.windows(2).any(|w| w == ["-preset", "p4"]));
        assert!(nv_bal.windows(2).any(|w| w == ["-spatial-aq", "1"]));
        assert!(nv_bal.windows(2).any(|w| w == ["-multipass", "qres"]));

        let nv_qual = build_encoder_args("nvidia", "av1", 18, "quality");
        assert!(nv_qual.windows(2).any(|w| w == ["-preset", "p6"]));
        assert!(nv_qual.windows(2).any(|w| w == ["-spatial-aq", "1"]));
        assert!(nv_qual.windows(2).any(|w| w == ["-multipass", "qres"]));

        let amd_h264 = build_encoder_args("amd", "h264", 20, "quality");
        assert!(amd_h264.windows(2).any(|w| w == ["-quality", "quality"]));
        assert!(amd_h264.contains(&"-qp_b".to_string()));

        let amd_hevc = build_encoder_args("amd", "hevc", 20, "fast");
        assert!(amd_hevc.windows(2).any(|w| w == ["-quality", "speed"]));
        assert!(!amd_hevc.contains(&"-qp_b".to_string()));

        let amd_av1 = build_encoder_args("amd", "av1", 20, "balanced");
        assert!(amd_av1.windows(2).any(|w| w == ["-quality", "balanced"]));
        assert!(!amd_av1.contains(&"-qp_b".to_string()));

        let intel_fast = build_encoder_args("intel", "h264", 20, "fast");
        assert!(intel_fast.windows(2).any(|w| w == ["-preset", "veryfast"]));
        let intel_bal = build_encoder_args("intel", "hevc", 20, "balanced");
        assert!(intel_bal.windows(2).any(|w| w == ["-preset", "medium"]));
        let intel_qual = build_encoder_args("intel", "av1", 20, "quality");
        assert!(intel_qual.windows(2).any(|w| w == ["-preset", "slow"]));

        let cpu_fast = build_encoder_args("cpu", "h264", 18, "fast");
        assert!(cpu_fast.windows(2).any(|w| w == ["-preset", "veryfast"]));
        let cpu_bal = build_encoder_args("cpu", "hevc", 18, "balanced");
        assert!(cpu_bal.windows(2).any(|w| w == ["-preset", "medium"]));
    }

    #[test]
    fn legacy_settings_json_deserializes_with_new_defaults() {
        let legacy_json = r#"{"blur": true, "codec": "hevc", "quality": 20}"#;
        let parsed: BlurSettings = serde_json::from_str(legacy_json).expect("deserialize legacy");
        assert!(parsed.blur);
        assert_eq!(parsed.codec, "hevc");
        assert_eq!(parsed.quality, 20);
        assert_eq!(parsed.rife_backend, "auto");
        assert_eq!(parsed.rife_model_variant, "rife-v4.25-lite");
        assert!(parsed.rife_fp16);
        assert!(!parsed.rife_ensemble);
        assert!((parsed.rife_scale - 0.5).abs() < 1e-6);
        assert_eq!(parsed.rife_num_streams, 2);
        assert!(parsed.scene_detect);
        assert!((parsed.sc_threshold - 0.15).abs() < 1e-6);
        assert_eq!(parsed.encode_profile, "balanced");
        assert_eq!(parsed.svfi_dir, "");
        assert_eq!(parsed.svfi_algo, "rife");
        assert_eq!(parsed.svfi_model, "official_4.26");
    }

    #[test]
    fn svfi_ini_config_maps_settings_correctly() {
        let mut s = BlurSettings::default();
        s.svfi_algo = "DRBA".to_string();
        s.svfi_model = "DRBA_RIFE_v4.26".to_string();
        s.rife_scale = 0.0;
        s.scene_detect = false;
        s.sc_threshold = 0.22;
        s.rife_fp16 = true;
        s.rife_ensemble = true;
        s.deduplicate = true;
        s.deduplicate_threshold = 0.002;

        let ini = build_svfi_ini_config(
            Path::new(r"E:\SteamLibrary\steamapps\common\SVFI"),
            &s,
            60.0,
            300.0,
        );
        assert!(ini.contains("[General]"));
        assert!(ini.contains("vfi_algo=DRBA"));
        assert!(ini.contains("vfi_model=DRBA_RIFE_v4.26"));
        assert!(ini.contains("input_fps=60.000000"));
        assert!(ini.contains("target_fps=300.000000"));
        assert!(ini.contains("use_rife_auto_scale=true"));
        assert!(ini.contains("is_no_scdet=true"));
        assert!(ini.contains("scdet_threshold=22"));
        assert!(ini.contains("use_vfi_fp16=true"));
        assert!(ini.contains("use_rife_forward_ensemble=true"));
        assert!(ini.contains("remove_dup_mode=1"));
    }

    #[test]
    fn select_vsmlrt_assets_picks_expected_archives() {
        let sample = vec![
            VsMlrtAsset {
                name: "scripts.v15.16.7z".into(),
                url: "https://example.com/scripts.7z".into(),
                size: 17_000,
            },
            VsMlrtAsset {
                name: "models.v15.16.7z".into(),
                url: "https://example.com/models.7z".into(),
                size: 800_000_000,
            },
            VsMlrtAsset {
                name: "vsmlrt-windows-x64-tensorrt.v15.16.7z.002".into(),
                url: "https://example.com/trt.002".into(),
                size: 500_000_000,
            },
            VsMlrtAsset {
                name: "vsmlrt-windows-x64-tensorrt.v15.16.7z.001".into(),
                url: "https://example.com/trt.001".into(),
                size: 2_000_000_000,
            },
            VsMlrtAsset {
                name: "VSORT-Windows-x64.v15.16.7z".into(),
                url: "https://example.com/vsort.7z".into(),
                size: 59_000_000,
            },
            VsMlrtAsset {
                name: "VSOV-Windows-x64.v15.16.7z".into(),
                url: "https://example.com/vsov.7z".into(),
                size: 17_000_000,
            },
        ];

        let trt = select_vsmlrt_assets("trt", &sample, false).unwrap();
        let trt_names: Vec<&str> = trt.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            trt_names,
            vec![
                "vsmlrt-windows-x64-tensorrt.v15.16.7z.001",
                "vsmlrt-windows-x64-tensorrt.v15.16.7z.002",
                "scripts.v15.16.7z",
            ]
        );

        let dml_with_models = select_vsmlrt_assets("ort_dml", &sample, false).unwrap();
        assert!(dml_with_models.iter().any(|a| a.name == "models.v15.16.7z"));
        assert!(dml_with_models
            .iter()
            .any(|a| a.name == "VSORT-Windows-x64.v15.16.7z"));

        let dml_existing_models = select_vsmlrt_assets("ort_dml", &sample, true).unwrap();
        assert!(!dml_existing_models
            .iter()
            .any(|a| a.name == "models.v15.16.7z"));

        let ov = select_vsmlrt_assets("ov_gpu", &sample, false).unwrap();
        assert!(ov.iter().any(|a| a.name == "VSOV-Windows-x64.v15.16.7z"));
        assert!(ov.iter().any(|a| a.name == "scripts.v15.16.7z"));

        let all = select_vsmlrt_assets("all", &sample, false).unwrap();
        assert_eq!(all.len(), 5);
        assert!(!all.iter().any(|a| a.name == "models.v15.16.7z"));
    }

    #[test]
    fn flatten_extracted_plugins_normalizes_layout() {
        let dir = std::env::temp_dir().join(format!(
            "x1t-blur-flatten-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let staging = dir.join("staging");
        let dest = dir.join("dest");

        std::fs::create_dir_all(staging.join("plugins64").join("vsmlrt-cuda")).unwrap();
        std::fs::create_dir_all(staging.join("plugins64").join("models").join("rife")).unwrap();
        std::fs::write(staging.join("vsmlrt.py"), b"# vsmlrt").unwrap();
        std::fs::write(staging.join("plugins64").join("vstrt.dll"), b"dll").unwrap();
        std::fs::write(
            staging
                .join("plugins64")
                .join("vsmlrt-cuda")
                .join("trtexec.exe"),
            b"exe",
        )
        .unwrap();
        std::fs::write(
            staging
                .join("plugins64")
                .join("models")
                .join("rife")
                .join("rife_v4.25_lite.onnx"),
            b"onnx",
        )
        .unwrap();

        flatten_extracted_plugins(&staging, &dest).expect("flatten");

        assert!(dest.join("vsmlrt.py").is_file());
        assert!(dest.join("vstrt.dll").is_file());
        assert!(dest.join("vsmlrt-cuda").join("trtexec.exe").is_file());
        assert!(dest
            .join("models")
            .join("rife")
            .join("rife_v4.25_lite.onnx")
            .is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn select_auto_engine_routes_svp_and_trt_to_vapoursynth() {
        let rt = BlurRuntimeInfo {
            vapoursynth_available: true,
            vspipe_path: None,
            blur_script_path: None,
            rife_model_path: None,
            ffmpeg_path: None,
            ffprobe_path: None,
            active_engine: "native".to_string(),
            available_backends: vec!["trt".into(), "ort_dml".into(), "ncnn_vk".into()],
            x1t_blur_script_path: None,
            trt_cache_dir: String::new(),
            user_plugins_dir: String::new(),
            svfi_available: false,
            svfi_dir: None,
            svfi_ols_path: None,
            svfi_ncnn_models_dir: None,
            native_available: true,
            native_ready: true,
            native_ort_path: None,
            native_models: vec!["rife_v4.10.onnx".into()],
        };
        let dml_only = vec!["ort_dml".to_string()];
        let with_trt = vec!["trt".to_string(), "ort_dml".to_string()];

        let mut s = BlurSettings::default();
        s.interpolation_method = "svp".to_string();
        assert_eq!(select_auto_engine(&s, &rt, true, &with_trt), "vapoursynth");

        s.interpolation_method = "rife".to_string();
        s.rife_backend = "trt".to_string();
        assert_eq!(select_auto_engine(&s, &rt, true, &dml_only), "vapoursynth");
        assert_eq!(select_auto_engine(&s, &rt, true, &with_trt), "native");

        s.rife_backend = "ort_dml".to_string();
        assert_eq!(select_auto_engine(&s, &rt, true, &dml_only), "native");

        s.deduplicate = true;
        assert_eq!(select_auto_engine(&s, &rt, true, &with_trt), "vapoursynth");
    }

    #[test]
    fn preferred_fallback_model_picks_newest_lite_or_highest_version() {
        let models = vec![
            "rife_v4.0.onnx".to_string(),
            "rife_v4.10.onnx".to_string(),
            "rife_v4.2.onnx".to_string(),
            "rife_v4.9.onnx".to_string(),
        ];
        assert_eq!(
            pick_preferred_fallback_model(&models),
            Some("rife_v4.10.onnx")
        );

        let with_lite = vec![
            "rife_v4.10.onnx".to_string(),
            "rife_v4.25_lite_ensembleFalse.onnx".to_string(),
        ];
        assert_eq!(
            pick_preferred_fallback_model(&with_lite),
            Some("rife_v4.25_lite_ensembleFalse.onnx")
        );
    }

    struct DropTrackerSession {
        id: u32,
        log: std::sync::Arc<Mutex<Vec<String>>>,
    }

    impl DropTrackerSession {
        fn new(id: u32, log: std::sync::Arc<Mutex<Vec<String>>>) -> Self {
            log.lock().unwrap().push(format!("create:{id}"));
            Self { id, log }
        }
    }

    impl Drop for DropTrackerSession {
        fn drop(&mut self) {
            self.log.lock().unwrap().push(format!("drop:{}", self.id));
        }
    }

    #[test]
    fn single_slot_cache_hit_reuses_instance() {
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let cache = SingleSlotCache::<String, DropTrackerSession>::default();
        let key = "modelA|cuda|0|fp16=true|ens=false".to_string();

        let (miss, g1) = cache.take_or_drop_mismatched(&key);
        assert!(miss.is_none());
        let sess = DropTrackerSession::new(1, std::sync::Arc::clone(&log));
        assert!(cache.put_if_unchanged(key.clone(), sess, g1));
        assert!(cache.is_populated());

        let (hit, g2) = cache.take_or_drop_mismatched(&key);
        let hit_sess = hit.expect("expected cache hit");
        assert_eq!(hit_sess.id, 1);
        assert_eq!(g1, g2);
        assert!(cache.put_if_unchanged(key, hit_sess, g2));

        assert_eq!(*log.lock().unwrap(), vec!["create:1"]);
        assert!(cache.evict());
        assert!(!cache.is_populated());
        assert_eq!(*log.lock().unwrap(), vec!["create:1", "drop:1"]);
    }

    #[test]
    fn single_slot_cache_key_mismatch_drops_old_before_create() {
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let cache = SingleSlotCache::<String, DropTrackerSession>::default();
        let key_a = "modelA|trt|0|fp16=true|ens=false".to_string();
        let key_b = "modelB|trt|0|fp16=true|ens=false".to_string();

        let (_, g1) = cache.take_or_drop_mismatched(&key_a);
        cache.put_if_unchanged(
            key_a,
            DropTrackerSession::new(1, std::sync::Arc::clone(&log)),
            g1,
        );

        let (miss, g2) = cache.take_or_drop_mismatched(&key_b);
        assert!(miss.is_none());
        // Old session 1 MUST already be dropped BEFORE session 2 is created!
        assert_eq!(*log.lock().unwrap(), vec!["create:1", "drop:1"]);

        let sess2 = DropTrackerSession::new(2, std::sync::Arc::clone(&log));
        assert!(cache.put_if_unchanged(key_b, sess2, g2));
        assert_eq!(*log.lock().unwrap(), vec!["create:1", "drop:1", "create:2"]);
    }

    #[test]
    fn single_slot_cache_error_and_evict_prevent_stale_return() {
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let cache = SingleSlotCache::<String, DropTrackerSession>::default();
        let key = "modelA|cuda|0|fp16=true|ens=false".to_string();

        // Error path: session is dropped and never returned to cache.
        let (_, g1) = cache.take_or_drop_mismatched(&key);
        let sess = DropTrackerSession::new(1, std::sync::Arc::clone(&log));
        drop(sess);
        assert!(!cache.is_populated());
        assert_eq!(*log.lock().unwrap(), vec!["create:1", "drop:1"]);

        // Evict while session is in-flight: stale return is dropped immediately.
        let (_, g2) = cache.take_or_drop_mismatched(&key);
        let in_flight = DropTrackerSession::new(2, std::sync::Arc::clone(&log));
        assert!(!cache.evict()); // slot was empty during inference, still bumps generation
        assert!(!cache.put_if_unchanged(key, in_flight, g2));
        assert!(!cache.is_populated());
        assert_eq!(g1, g2);
        assert_eq!(
            *log.lock().unwrap(),
            vec!["create:1", "drop:1", "create:2", "drop:2"]
        );
    }

    #[test]
    fn single_slot_cache_concurrent_evict_never_deadlocks() {
        let cache = std::sync::Arc::new(SingleSlotCache::<u32, DropTrackerSession>::default());
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let (done_tx, done_rx) = std::sync::mpsc::channel();

        let c1 = std::sync::Arc::clone(&cache);
        let l1 = std::sync::Arc::clone(&log);
        let t1 = std::thread::spawn(move || {
            for i in 0..50u32 {
                let (existing, g) = c1.take_or_drop_mismatched(&i);
                let s = existing
                    .unwrap_or_else(|| DropTrackerSession::new(i, std::sync::Arc::clone(&l1)));
                let _ = c1.put_if_unchanged(i, s, g);
            }
        });

        let c2 = std::sync::Arc::clone(&cache);
        let t2 = std::thread::spawn(move || {
            for _ in 0..50 {
                let _ = c2.evict();
            }
            let _ = done_tx.send(());
        });

        done_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("evict thread deadlocked");
        t1.join().unwrap();
        t2.join().unwrap();
        cache.evict();
        assert!(!cache.is_populated());
    }
}
