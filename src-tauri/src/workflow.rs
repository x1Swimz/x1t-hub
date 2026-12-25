use crate::batch_queue::BatchQueueManager;
use crate::blur_tools::{self, BlurJobManager};
use crate::fps_tools::{self, shell_path};
use crate::smooth_tools;
use crate::ud::CREATE_NO_WINDOW;
use crate::video_tools::{self, FacecamCrop, JobKind};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use x1t_core::settings::FpsSettings;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum WorkflowStep {
    Blur,
    SmoothFrame,
    Patch {
        bitrate_mbps: Option<u32>,
    },
    Loudnorm {
        #[serde(default)]
        fast: bool,
    },
    Trim {
        start: Option<String>,
        end: Option<String>,
        split_parts: Option<u32>,
    },
    Reframe {
        facecam: Option<FacecamCrop>,
    },
}

pub fn preset_steps(preset: &str) -> Result<Vec<WorkflowStep>, String> {
    match preset.trim() {
        "tiktok_full" => Ok(vec![
            WorkflowStep::Blur,
            WorkflowStep::Patch {
                bitrate_mbps: Some(16),
            },
            WorkflowStep::Loudnorm { fast: false },
            WorkflowStep::Reframe { facecam: None },
        ]),
        "lufs_reframe" => Ok(vec![
            WorkflowStep::Loudnorm { fast: false },
            WorkflowStep::Reframe { facecam: None },
        ]),
        "blur_lufs" => Ok(vec![
            WorkflowStep::Blur,
            WorkflowStep::Loudnorm { fast: false },
        ]),
        "smooth_patch" => Ok(vec![
            WorkflowStep::SmoothFrame,
            WorkflowStep::Patch {
                bitrate_mbps: Some(16),
            },
        ]),
        "smooth_blur" => Ok(vec![WorkflowStep::SmoothFrame, WorkflowStep::Blur]),
        other => Err(format!("Unknown workflow preset: {other}")),
    }
}

pub fn validate_workflow_steps(steps: &[WorkflowStep]) -> Result<(), String> {
    if steps.is_empty() {
        return Err("Workflow must contain at least one step".to_string());
    }
    for s in steps {
        match s {
            WorkflowStep::Blur | WorkflowStep::SmoothFrame => {}
            WorkflowStep::Patch { bitrate_mbps } => {
                if let Some(mbps) = bitrate_mbps {
                    if *mbps == 0 || *mbps > 500 {
                        return Err("Patch bitrate_mbps must be between 1 and 500".to_string());
                    }
                }
            }
            WorkflowStep::Loudnorm { .. } => {}
            WorkflowStep::Trim {
                start,
                end,
                split_parts,
            } => video_tools::validate_trim_params(start.as_deref(), end.as_deref(), *split_parts)?,
            WorkflowStep::Reframe { facecam } => {
                if let Some(crop) = facecam {
                    video_tools::validate_crop_bounds(crop, None, None)?;
                }
            }
        }
    }
    Ok(())
}

pub fn execute_chain_with<F, R>(
    initial_input: &Path,
    steps: &[WorkflowStep],
    mut register_temp: R,
    mut run_step: F,
) -> Result<PathBuf, String>
where
    R: FnMut(PathBuf),
    F: FnMut(&Path, &WorkflowStep) -> Result<PathBuf, String>,
{
    validate_workflow_steps(steps)?;
    let mut current = initial_input.to_path_buf();
    for (idx, step) in steps.iter().enumerate() {
        let next_out = run_step(&current, step)?;
        if idx + 1 < steps.len() {
            register_temp(next_out.clone());
        }
        current = next_out;
    }
    Ok(current)
}

pub fn run_workflow_job(
    app: &AppHandle,
    queue: &BatchQueueManager,
    blur_mgr: &BlurJobManager,
    job_id: &str,
    input: &Path,
    steps: &[WorkflowStep],
    keep_intermediates: bool,
) -> Result<Option<String>, String> {
    let final_out = execute_chain_with(
        input,
        steps,
        |temp_path| {
            if !keep_intermediates {
                queue.register_temp_path(job_id, temp_path);
            }
        },
        |step_input, step| match step {
            WorkflowStep::Blur => {
                let settings = blur_tools::load_blur_settings(None);
                let res = blur_tools::render_video(app, blur_mgr, step_input, &settings)?;
                if !res.ok {
                    return Err(res.error.unwrap_or_else(|| "Blur step failed".to_string()));
                }
                res.output
                    .map(PathBuf::from)
                    .ok_or_else(|| "Blur step produced no output path".to_string())
            }
            WorkflowStep::SmoothFrame => {
                let settings = smooth_tools::load_smooth_settings(None);
                let res = smooth_tools::render_video(app, blur_mgr, step_input, &settings, true)?;
                if !res.ok {
                    return Err(res
                        .error
                        .unwrap_or_else(|| "Smooth Frame step failed".to_string()));
                }
                res.output
                    .map(PathBuf::from)
                    .ok_or_else(|| "Smooth Frame step produced no output path".to_string())
            }
            WorkflowStep::Patch { bitrate_mbps } => {
                let mut settings = fps_tools::load_fps_settings();
                if let Some(mbps) = bitrate_mbps {
                    settings.auto_cap_bitrate = true;
                    settings.bitrate_target_mbps = *mbps;
                }
                let req =
                    x1t_fps::patcher::build_request_from_settings(step_input, None, &settings);
                let resp = fps_tools::run_patch_in_process(Some(app), &req, &settings)?;
                fps_tools::extract_patch_output(&resp)
                    .ok_or_else(|| "Patch step produced no output path".to_string())
            }
            WorkflowStep::Loudnorm { fast } => {
                let out = video_tools::run_video_tool_job(
                    app,
                    blur_mgr,
                    step_input,
                    &JobKind::Loudness { fast: *fast },
                )?;
                out.map(PathBuf::from)
                    .ok_or_else(|| "Loudnorm step produced no output path".to_string())
            }
            WorkflowStep::Trim {
                start,
                end,
                split_parts,
            } => {
                let out = video_tools::run_video_tool_job(
                    app,
                    blur_mgr,
                    step_input,
                    &JobKind::Trim {
                        start: start.clone(),
                        end: end.clone(),
                        split_parts: *split_parts,
                    },
                )?;
                out.map(PathBuf::from)
                    .ok_or_else(|| "Trim step produced no output path".to_string())
            }
            WorkflowStep::Reframe { facecam } => {
                let out = video_tools::run_video_tool_job(
                    app,
                    blur_mgr,
                    step_input,
                    &JobKind::Reframe {
                        facecam: facecam.clone(),
                    },
                )?;
                out.map(PathBuf::from)
                    .ok_or_else(|| "Reframe step produced no output path".to_string())
            }
        },
    )?;
    Ok(Some(final_out.to_string_lossy().into_owned()))
}

#[derive(Debug, Default)]
pub struct FileSizeDebouncer {
    pending: HashMap<PathBuf, (u64, Instant)>,
}

impl FileSizeDebouncer {
    pub fn observe(&mut self, path: PathBuf, size: u64, now: Instant) {
        if size == 0 {
            self.pending.remove(&path);
            return;
        }
        match self.pending.get(&path) {
            Some((prev_size, _)) if *prev_size == size => {}
            _ => {
                self.pending.insert(path, (size, now));
            }
        }
    }

    pub fn tracked_paths(&self) -> Vec<PathBuf> {
        self.pending.keys().cloned().collect()
    }

    pub fn drain_ready(&mut self, now: Instant, stable_for: Duration) -> Vec<PathBuf> {
        let ready: Vec<PathBuf> = self
            .pending
            .iter()
            .filter_map(|(path, (_, since))| {
                if now.duration_since(*since) >= stable_for {
                    Some(path.clone())
                } else {
                    None
                }
            })
            .collect();
        for p in &ready {
            self.pending.remove(p);
        }
        ready
    }
}

pub(crate) fn is_watch_video(path: &Path) -> bool {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if file_name.starts_with("x1t_") || file_name.ends_with(".tmp") || file_name.ends_with(".part")
    {
        return false;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if !matches!(ext.as_deref(), Some("mp4" | "mov" | "mkv" | "webm")) {
        return false;
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ![
        "_lufs", "_trim", "_9x16", "_blur", "_x1tblur", "_x1t", "_patched", "_part", "_reframe",
        "_sub", "_smooth", "_cmp",
    ]
    .iter()
    .any(|suf| stem.ends_with(suf))
        && !stem.contains("_part")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowWatcherStatus {
    pub enabled: bool,
    pub running: bool,
    pub folder: String,
    pub preset: String,
}

#[derive(Default)]
pub struct WorkflowWatcherManager {
    inner: Mutex<Option<WatcherHandle>>,
}

struct WatcherHandle {
    folder: String,
    preset: String,
    stop: Arc<AtomicBool>,
    wake: Arc<(Mutex<bool>, Condvar)>,
    poller: Option<std::thread::JoinHandle<()>>,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    _watcher: notify::RecommendedWatcher,
}

impl WorkflowWatcherManager {
    pub fn status(&self) -> WorkflowWatcherStatus {
        let settings = fps_tools::load_fps_settings();
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (running, folder, preset) = match guard.as_ref() {
            Some(h) => (true, h.folder.clone(), h.preset.clone()),
            None => (false, settings.watch_folder, settings.watch_workflow_preset),
        };
        WorkflowWatcherStatus {
            enabled: settings.watch_folder_enabled,
            running,
            folder,
            preset,
        }
    }

    pub fn stop(&self) {
        // Take under lock; watcher drop and poller join happen after the guard is released.
        let old = self.inner.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut h) = old {
            h.stop.store(true, Ordering::SeqCst);
            {
                let (lock, cv) = &*h.wake;
                let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                *stopped = true;
                cv.notify_all();
            }
            if let Some(handle) = h.poller.take() {
                let _ = handle.join();
            }
        }
    }

    pub fn sync(
        &self,
        app: &AppHandle,
        enabled: bool,
        folder: &str,
        preset: &str,
    ) -> Result<WorkflowWatcherStatus, String> {
        let clean_folder = folder.trim().to_string();
        let clean_preset = preset.trim().to_string();

        if enabled {
            if clean_folder.is_empty() || !Path::new(&clean_folder).is_dir() {
                return Err("Watch folder does not exist".to_string());
            }
            let _ = preset_steps(&clean_preset)?;
        }

        let mut settings: FpsSettings = fps_tools::load_fps_settings();
        settings.watch_folder_enabled = enabled;
        settings.watch_folder = clean_folder.clone();
        settings.watch_workflow_preset = clean_preset.clone();
        settings.save(None).map_err(|e| e.to_string())?;

        self.stop();

        if !enabled {
            return Ok(self.status());
        }
        let app = app.clone();
        let steps = preset_steps(&clean_preset)?;
        self.start(clean_folder, clean_preset, move |inputs| {
            let queue = app.state::<BatchQueueManager>();
            let _ = queue.enqueue_tool_jobs(
                &app,
                inputs,
                JobKind::Workflow {
                    steps: steps.clone(),
                    keep_intermediates: false,
                },
            );
        })
    }

    fn start(
        &self,
        clean_folder: String,
        clean_preset: String,
        on_ready: impl Fn(Vec<String>) + Send + 'static,
    ) -> Result<WorkflowWatcherStatus, String> {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let _ = on_ready;
            return Err("Watch folder is not supported on mobile".to_string());
        }

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            use notify::{RecursiveMode, Watcher};

            let stop = Arc::new(AtomicBool::new(false));
            let wake = Arc::new((Mutex::new(false), Condvar::new()));
            let debouncer = Arc::new(Mutex::new(FileSizeDebouncer::default()));
            let queued = Arc::new(Mutex::new(HashSet::<PathBuf>::new()));

            let cb_debouncer = Arc::clone(&debouncer);
            let mut watcher =
                notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                    let Ok(ev) = res else { return };
                    if !matches!(
                        ev.kind,
                        notify::EventKind::Create(_) | notify::EventKind::Modify(_)
                    ) {
                        return;
                    }
                    let now = Instant::now();
                    let mut guard = cb_debouncer.lock().unwrap_or_else(|e| e.into_inner());
                    for path in ev.paths {
                        if !is_watch_video(&path) {
                            continue;
                        }
                        if let Ok(meta) = std::fs::metadata(&path) {
                            if meta.is_file() {
                                guard.observe(path, meta.len(), now);
                            }
                        }
                    }
                })
                .map_err(|e| format!("Failed to start watcher: {e}"))?;

            watcher
                .watch(Path::new(&clean_folder), RecursiveMode::NonRecursive)
                .map_err(|e| format!("Failed to watch folder: {e}"))?;

            let poller_stop = Arc::clone(&stop);
            let poller_wake = Arc::clone(&wake);
            let poller_debouncer = Arc::clone(&debouncer);
            let poller_queued = Arc::clone(&queued);
            let poller = std::thread::spawn(move || {
                let (wake_lock, wake_cv) = &*poller_wake;
                while !poller_stop.load(Ordering::SeqCst) {
                    {
                        let guard = wake_lock.lock().unwrap_or_else(|e| e.into_inner());
                        if !*guard {
                            let _ = wake_cv.wait_timeout(guard, Duration::from_millis(500));
                        }
                    }
                    if poller_stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let now = Instant::now();
                    let ready: Vec<PathBuf> = {
                        let mut guard = poller_debouncer.lock().unwrap_or_else(|e| e.into_inner());
                        let tracked = guard.tracked_paths();
                        for p in tracked {
                            let size = std::fs::metadata(&p)
                                .ok()
                                .filter(|m| m.is_file())
                                .map(|m| m.len())
                                .unwrap_or(0);
                            guard.observe(p, size, now);
                        }
                        guard.drain_ready(now, Duration::from_secs(2))
                    };
                    if ready.is_empty() {
                        continue;
                    }
                    let mut new_inputs = Vec::new();
                    {
                        let mut seen = poller_queued.lock().unwrap_or_else(|e| e.into_inner());
                        for p in ready {
                            if seen.insert(p.clone()) {
                                new_inputs.push(p.to_string_lossy().into_owned());
                            }
                        }
                    }
                    if !new_inputs.is_empty() {
                        on_ready(new_inputs);
                    }
                }
            });

            {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                *guard = Some(WatcherHandle {
                    folder: clean_folder,
                    preset: clean_preset,
                    stop,
                    wake,
                    poller: Some(poller),
                    _watcher: watcher,
                });
            }
            Ok(self.status())
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CompareFramesResult {
    pub before_data_url: String,
    pub after_data_url: String,
    pub duration_s: f64,
    pub timestamp_s: f64,
}

pub fn build_extract_frame_args(input: &Path, timestamp_secs: f64) -> Vec<String> {
    let ts = if timestamp_secs.is_finite() && timestamp_secs > 0.0 {
        timestamp_secs
    } else {
        0.0
    };
    vec![
        "-y".into(),
        "-ss".into(),
        format!("{ts:.3}"),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-frames:v".into(),
        "1".into(),
        "-f".into(),
        "image2pipe".into(),
        "-vcodec".into(),
        "png".into(),
        "pipe:1".into(),
    ]
}

fn extract_frame_png_data_url(
    ffmpeg: &Path,
    input: &Path,
    timestamp_secs: f64,
) -> Result<String, String> {
    let args = build_extract_frame_args(input, timestamp_secs);
    let mut cmd = Command::new(shell_path(ffmpeg));
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .output()
        .map_err(|e| format!("Failed to spawn ffmpeg frame extractor: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "Failed to extract frame from {}: {}",
            input.display(),
            err.lines().last().unwrap_or("unknown error")
        ));
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&out.stdout);
    Ok(format!("data:image/png;base64,{b64}"))
}

pub fn extract_compare_frames(
    app: &AppHandle,
    before: &Path,
    after: &Path,
    timestamp_secs: f64,
) -> Result<CompareFramesResult, String> {
    if !before.is_file() {
        return Err(format!("Original video not found: {}", before.display()));
    }
    if !after.is_file() {
        return Err(format!("Processed video not found: {}", after.display()));
    }
    let settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let info = x1t_fps::probe_file(before, ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let duration_s = if info.duration_s.is_finite() && info.duration_s > 0.0 {
        info.duration_s
    } else {
        0.0
    };
    let clamped = if duration_s > 0.0 {
        timestamp_secs.clamp(0.0, (duration_s - 0.05).max(0.0))
    } else {
        0.0
    };
    let before_data_url = extract_frame_png_data_url(&ff_paths.ffmpeg, before, clamped)?;
    let after_data_url = extract_frame_png_data_url(&ff_paths.ffmpeg, after, clamped)?;
    Ok(CompareFramesResult {
        before_data_url,
        after_data_url,
        duration_s,
        timestamp_s: clamped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_filter_skips_generated_outputs_and_temp_files() {
        assert!(is_watch_video(Path::new("raw_clip.mp4")));
        assert!(is_watch_video(Path::new("gameplay.MOV")));
        assert!(!is_watch_video(Path::new("raw_clip_lufs.mp4")));
        assert!(!is_watch_video(Path::new("raw_clip_reframe.mp4")));
        assert!(!is_watch_video(Path::new("raw_clip_blur.mp4")));
        assert!(!is_watch_video(Path::new("raw_clip_x1tblur.mp4")));
        assert!(!is_watch_video(Path::new("raw_clip_sub.mp4")));
        assert!(!is_watch_video(Path::new("raw_clip_smooth.mp4")));
        assert!(!is_watch_video(Path::new("x1t_temp_clip.mp4")));
        assert!(!is_watch_video(Path::new("raw_clip.mp4.tmp")));
        assert!(!is_watch_video(Path::new("raw_clip.part")));
    }

    #[test]
    fn watcher_enable_disable_reenable_does_not_block() {
        let dir = std::env::temp_dir().to_string_lossy().into_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let m = WorkflowWatcherManager::default();
            let a = m.start(dir.clone(), "blur_lufs".into(), |_| {}).is_ok();
            m.stop();
            let b = m.start(dir, "blur_lufs".into(), |_| {}).is_ok();
            m.stop();
            tx.send(a && b).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
    }

    #[test]
    fn workflow_chain_passes_outputs_and_tracks_intermediates() {
        let steps = preset_steps("blur_lufs").unwrap();
        let mut recorded_temps = Vec::new();
        let mut seen_inputs = Vec::new();

        let final_out = execute_chain_with(
            Path::new("raw.mp4"),
            &steps,
            |p| recorded_temps.push(p),
            |inp, step| {
                seen_inputs.push(inp.to_path_buf());
                match step {
                    WorkflowStep::Blur => Ok(PathBuf::from("raw_blur.mp4")),
                    WorkflowStep::Loudnorm { .. } => Ok(PathBuf::from("raw_blur_lufs.mp4")),
                    _ => unreachable!(),
                }
            },
        )
        .expect("chain succeeds");

        assert_eq!(
            seen_inputs,
            vec![PathBuf::from("raw.mp4"), PathBuf::from("raw_blur.mp4")]
        );
        // Only intermediate output is registered as temp; final output is preserved.
        assert_eq!(recorded_temps, vec![PathBuf::from("raw_blur.mp4")]);
        assert_eq!(final_out, PathBuf::from("raw_blur_lufs.mp4"));

        // Failure on step 2 leaves step 1 intermediate tracked for cleanup.
        let full = preset_steps("tiktok_full").unwrap();
        let mut temps_on_err = Vec::new();
        let err = execute_chain_with(
            Path::new("raw.mp4"),
            &full,
            |p| temps_on_err.push(p),
            |_, step| match step {
                WorkflowStep::Blur => Ok(PathBuf::from("step1_blur.mp4")),
                WorkflowStep::Patch { .. } => Err("patch error".into()),
                _ => unreachable!(),
            },
        );
        assert!(err.is_err());
        assert_eq!(temps_on_err, vec![PathBuf::from("step1_blur.mp4")]);
    }

    #[test]
    fn smooth_patch_chain_respects_keep_intermediates_and_preserves_endpoints() {
        let steps = preset_steps("smooth_patch").unwrap();
        let mut tracked = Vec::new();
        let out = execute_chain_with(
            Path::new("clip.mp4"),
            &steps,
            |p| tracked.push(p),
            |inp, step| match step {
                WorkflowStep::SmoothFrame => Ok(inp.with_file_name("clip_smooth.mp4")),
                WorkflowStep::Patch { .. } => Ok(inp.with_file_name("clip_smooth_patched.mp4")),
                _ => unreachable!(),
            },
        )
        .unwrap();
        assert_eq!(out, PathBuf::from("clip_smooth_patched.mp4"));
        assert_eq!(tracked, vec![PathBuf::from("clip_smooth.mp4")]);
        assert!(!tracked.contains(&PathBuf::from("clip.mp4")));
        assert!(!tracked.contains(&out));
    }

    #[test]
    fn debouncer_waits_for_2s_size_stability() {
        let mut d = FileSizeDebouncer::default();
        let p = PathBuf::from("incoming.mp4");
        let zero = PathBuf::from("empty.mp4");
        let t0 = Instant::now();

        d.observe(zero.clone(), 0, t0);
        d.observe(p.clone(), 100, t0);
        assert!(
            d.drain_ready(t0 + Duration::from_secs(3), Duration::from_secs(2))
                .len()
                == 1
        );

        // Size keeps growing -> timer resets and does not fire before 2s of stability.
        d.observe(p.clone(), 100, t0);
        d.observe(p.clone(), 200, t0 + Duration::from_millis(1200));
        assert!(d
            .drain_ready(t0 + Duration::from_millis(2500), Duration::from_secs(2))
            .is_empty());

        // Still 200 bytes at t0 + 3200ms -> 2s elapsed since 1200ms.
        d.observe(p.clone(), 200, t0 + Duration::from_millis(3200));
        let ready = d.drain_ready(t0 + Duration::from_millis(3200), Duration::from_secs(2));
        assert_eq!(ready, vec![p]);
        assert!(!ready.contains(&zero));
    }

    #[test]
    fn extract_frame_args_format() {
        let args = build_extract_frame_args(Path::new("clip.mp4"), 3.25);
        assert_eq!(
            args,
            vec![
                "-y",
                "-ss",
                "3.250",
                "-i",
                "clip.mp4",
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-vcodec",
                "png",
                "pipe:1",
            ]
        );
    }
}
