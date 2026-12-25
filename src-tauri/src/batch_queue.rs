use crate::blur_tools::{self, BlurJobManager};
use crate::clip_fix;
use crate::compress_tools;
use crate::smooth_tools;
use crate::subtitles;
use crate::ud::CREATE_NO_WINDOW;
use crate::video_tools::{self, JobKind};
use crate::workflow;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const BATCH_QUEUE_EVENT: &str = "batch-queue-update";
pub const BATCH_GPU_EVENT: &str = "batch-gpu-stats";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Pending,
    Running,
    Paused,
    Failed,
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchJob {
    pub id: String,
    pub input: String,
    pub status: JobStatus,
    pub progress: f64,
    pub output: Option<String>,
    pub error: Option<String>,
    pub retries: u32,
    #[serde(default)]
    pub input_size_bytes: Option<u64>,
    #[serde(default)]
    pub output_size_bytes: Option<u64>,
    #[serde(default)]
    pub kind: JobKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GpuStats {
    pub available: bool,
    pub gpu_util: Option<f32>,
    pub vram_used_mb: Option<u64>,
    pub vram_total_mb: Option<u64>,
}

impl Default for GpuStats {
    fn default() -> Self {
        Self {
            available: false,
            gpu_util: None,
            vram_used_mb: None,
            vram_total_mb: None,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CleanupReport {
    pub removed: usize,
    pub skipped: Vec<PathBuf>,
}

#[derive(Debug, Default)]
pub struct BatchQueueCore {
    pub jobs: VecDeque<BatchJob>,
    pub paused: bool,
}

impl BatchQueueCore {
    pub fn enqueue(&mut self, inputs: Vec<String>) -> Vec<BatchJob> {
        self.enqueue_with_kind(inputs, JobKind::Blur)
    }

    pub fn enqueue_with_kind(&mut self, inputs: Vec<String>, kind: JobKind) -> Vec<BatchJob> {
        let mut added = Vec::new();
        for raw in inputs {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                continue;
            }
            let input_size_bytes = std::fs::metadata(&trimmed).ok().map(|m| m.len());
            let job = BatchJob {
                id: uuid::Uuid::new_v4().simple().to_string(),
                input: trimmed,
                status: if self.paused {
                    JobStatus::Paused
                } else {
                    JobStatus::Pending
                },
                progress: 0.0,
                output: None,
                error: None,
                retries: 0,
                input_size_bytes,
                output_size_bytes: None,
                kind: kind.clone(),
            };
            self.jobs.push_back(job.clone());
            added.push(job);
        }
        added
    }

    pub fn next_pending_id(&mut self) -> Option<String> {
        if self.paused || self.jobs.iter().any(|j| j.status == JobStatus::Running) {
            return None;
        }
        for job in self.jobs.iter_mut() {
            if job.status == JobStatus::Pending {
                job.status = JobStatus::Running;
                job.error = None;
                return Some(job.id.clone());
            }
        }
        None
    }

    /// True when the next job to run in FIFO order is a Blur job (safe to keep the RIFE session cached).
    pub fn next_pending_is_blur(&self) -> bool {
        !self.paused
            && self
                .jobs
                .iter()
                .find(|j| j.status == JobStatus::Pending)
                .is_some_and(|j| matches!(j.kind, JobKind::Blur))
    }

    pub fn get_job(&self, id: &str) -> Option<BatchJob> {
        self.jobs.iter().find(|j| j.id == id).cloned()
    }

    pub fn complete(&mut self, id: &str, output: Option<String>) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.status = JobStatus::Done;
            job.progress = 100.0;
            job.output_size_bytes = output
                .as_deref()
                .and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()));
            job.output = output;
            job.error = None;
        }
    }

    pub fn fail(&mut self, id: &str, err: String) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.status = JobStatus::Failed;
            job.error = Some(err);
        }
    }

    pub fn cancel(&mut self, id: &str) -> Option<JobStatus> {
        let job = self.jobs.iter_mut().find(|j| j.id == id)?;
        let prev = job.status;
        if prev == JobStatus::Done {
            return Some(prev);
        }
        job.status = JobStatus::Failed;
        job.error = Some("Cancelled".to_string());
        Some(prev)
    }

    pub fn retry(&mut self, id: &str) -> Result<BatchJob, String> {
        let idx = self
            .jobs
            .iter()
            .position(|j| j.id == id)
            .ok_or_else(|| format!("Job not found: {id}"))?;
        if self.jobs[idx].status != JobStatus::Failed {
            return Err("Only failed jobs can be retried".to_string());
        }
        let mut job = self.jobs.remove(idx).expect("checked index");
        job.status = if self.paused {
            JobStatus::Paused
        } else {
            JobStatus::Pending
        };
        job.progress = 0.0;
        job.error = None;
        job.output = None;
        job.retries = job.retries.saturating_add(1);
        self.jobs.push_back(job.clone());
        Ok(job)
    }

    pub fn clear_done(&mut self) -> usize {
        let before = self.jobs.len();
        self.jobs.retain(|j| j.status != JobStatus::Done);
        before.saturating_sub(self.jobs.len())
    }

    pub fn snapshot(&self) -> Vec<BatchJob> {
        self.jobs.iter().cloned().collect()
    }
}

pub struct TempTracker {
    manifest_path: PathBuf,
    entries: HashMap<String, Vec<PathBuf>>,
}

impl TempTracker {
    pub fn load(manifest_path: PathBuf) -> Self {
        let entries = std::fs::read_to_string(&manifest_path)
            .ok()
            .and_then(|s| serde_json::from_str::<HashMap<String, Vec<PathBuf>>>(&s).ok())
            .unwrap_or_default();
        Self {
            manifest_path,
            entries,
        }
    }

    pub fn default_manifest_path() -> PathBuf {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        home.join(".x1t-hub").join("temp_tracker.json")
    }

    fn save(&self) {
        if let Some(parent) = self.manifest_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.entries) {
            let _ = std::fs::write(&self.manifest_path, json);
        }
    }

    pub fn register(&mut self, job_id: &str, path: PathBuf) {
        let list = self.entries.entry(job_id.to_string()).or_default();
        if !list.contains(&path) {
            list.push(path);
        }
        self.save();
    }

    pub fn cleanup_job(&mut self, job_id: &str) -> CleanupReport {
        let Some(paths) = self.entries.remove(job_id) else {
            return CleanupReport::default();
        };
        let mut report = CleanupReport::default();
        for p in paths {
            if remove_path_with_retry(&p, 3, Duration::from_millis(50)) {
                report.removed += 1;
            } else {
                report.skipped.push(p);
            }
        }
        if !report.skipped.is_empty() {
            self.entries
                .insert(job_id.to_string(), report.skipped.clone());
        }
        self.save();
        report
    }

    pub fn cleanup_all_orphans(&mut self) -> CleanupReport {
        let ids: Vec<String> = self.entries.keys().cloned().collect();
        let mut total = CleanupReport::default();
        for id in ids {
            let r = self.cleanup_job(&id);
            total.removed += r.removed;
            total.skipped.extend(r.skipped);
        }
        total
    }
}

fn remove_path_with_retry(path: &Path, attempts: usize, delay: Duration) -> bool {
    for attempt in 0..attempts.max(1) {
        let res = if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        match res {
            Ok(()) => return true,
            Err(e) if e.kind() == ErrorKind::NotFound => return true,
            Err(_) if attempt + 1 < attempts => std::thread::sleep(delay),
            Err(_) => return false,
        }
    }
    false
}

pub fn parse_nvidia_smi_csv(raw: &str) -> Option<GpuStats> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
    if parts.len() < 3 {
        return None;
    }
    let gpu_util = parts[0].parse::<f32>().ok()?;
    let vram_used_mb = parts[1].parse::<u64>().ok()?;
    let vram_total_mb = parts[2].parse::<u64>().ok()?;
    Some(GpuStats {
        available: true,
        gpu_util: Some(gpu_util),
        vram_used_mb: Some(vram_used_mb),
        vram_total_mb: Some(vram_total_mb),
    })
}

pub fn poll_gpu_stats() -> GpuStats {
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=utilization.gpu,memory.used,memory.total",
        "--format=csv,noheader,nounits",
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(out) = cmd.output() else {
        return GpuStats::default();
    };
    if !out.status.success() {
        return GpuStats::default();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_nvidia_smi_csv(&text).unwrap_or_default()
}

struct QueueShared {
    state: Mutex<BatchQueueCore>,
    cv: Condvar,
    temp: Mutex<TempTracker>,
    worker_started: AtomicBool,
}

#[derive(Clone)]
pub struct BatchQueueManager {
    shared: Arc<QueueShared>,
}

impl Default for BatchQueueManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BatchQueueManager {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(QueueShared {
                state: Mutex::new(BatchQueueCore::default()),
                cv: Condvar::new(),
                temp: Mutex::new(TempTracker::load(TempTracker::default_manifest_path())),
                worker_started: AtomicBool::new(false),
            }),
        }
    }

    pub fn cleanup_startup_orphans(&self) -> CleanupReport {
        let mut tracker = self.shared.temp.lock().unwrap_or_else(|e| e.into_inner());
        tracker.cleanup_all_orphans()
    }

    pub fn register_temp_path(&self, job_id: &str, path: PathBuf) {
        let mut tracker = self.shared.temp.lock().unwrap_or_else(|e| e.into_inner());
        tracker.register(job_id, path);
    }

    pub fn cleanup_temp_job(&self, job_id: &str) {
        let mut tracker = self.shared.temp.lock().unwrap_or_else(|e| e.into_inner());
        let _ = tracker.cleanup_job(job_id);
    }

    pub fn snapshot(&self) -> Vec<BatchJob> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot()
    }

    pub fn enqueue_jobs(&self, app: &AppHandle, inputs: Vec<String>) -> Vec<BatchJob> {
        self.enqueue_jobs_with_kind(app, inputs, JobKind::Blur)
    }

    pub fn enqueue_tool_jobs(
        &self,
        app: &AppHandle,
        inputs: Vec<String>,
        kind: JobKind,
    ) -> Result<Vec<BatchJob>, String> {
        video_tools::validate_job_kind(&kind)?;
        Ok(self.enqueue_jobs_with_kind(app, inputs, kind))
    }

    fn enqueue_jobs_with_kind(
        &self,
        app: &AppHandle,
        inputs: Vec<String>,
        kind: JobKind,
    ) -> Vec<BatchJob> {
        self.ensure_worker(app);
        let added = {
            let mut guard = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let added = guard.enqueue_with_kind(inputs, kind);
            self.shared.cv.notify_all();
            added
        };
        let _ = app.emit(BATCH_QUEUE_EVENT, self.snapshot());
        added
    }

    pub fn cancel_job(&self, app: &AppHandle, id: &str) -> Result<bool, String> {
        let prev = {
            let mut guard = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.cancel(id)
        };
        let Some(prev_status) = prev else {
            return Err(format!("Job not found: {id}"));
        };
        if prev_status == JobStatus::Running {
            let blur_mgr = app.state::<BlurJobManager>();
            blur_mgr.cancel_all();
        } else {
            let blur_mgr = app.state::<BlurJobManager>();
            blur_mgr.evict_rife_session_cache();
        }
        {
            let mut tracker = self.shared.temp.lock().unwrap_or_else(|e| e.into_inner());
            let _ = tracker.cleanup_job(id);
        }
        let _ = app.emit(BATCH_QUEUE_EVENT, self.snapshot());
        Ok(true)
    }

    pub fn retry_job(&self, app: &AppHandle, id: &str) -> Result<BatchJob, String> {
        self.ensure_worker(app);
        let job = {
            let mut guard = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let job = guard.retry(id)?;
            self.shared.cv.notify_all();
            job
        };
        let _ = app.emit(BATCH_QUEUE_EVENT, self.snapshot());
        Ok(job)
    }

    pub fn clear_done(&self, app: &AppHandle) -> usize {
        let removed = {
            let mut guard = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.clear_done()
        };
        let _ = app.emit(BATCH_QUEUE_EVENT, self.snapshot());
        removed
    }

    fn ensure_worker(&self, app: &AppHandle) {
        if self.shared.worker_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let queue_mgr = self.clone();
        let app_handle = app.clone();
        std::thread::spawn(move || loop {
            let job = {
                let mut guard = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if let Some(id) = guard.next_pending_id() {
                        break guard.get_job(&id);
                    }
                    guard = shared.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
            };
            let Some(job) = job else { continue };
            let _ = app_handle.emit(
                BATCH_QUEUE_EVENT,
                shared
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .snapshot(),
            );

            let running_flag = Arc::new(AtomicBool::new(true));
            let poll_flag = Arc::clone(&running_flag);
            let poll_app = app_handle.clone();
            let poll_thread = std::thread::spawn(move || {
                while poll_flag.load(Ordering::SeqCst) {
                    let stats = poll_gpu_stats();
                    let _ = poll_app.emit(BATCH_GPU_EVENT, stats);
                    // Sleep in short ticks so polling stops promptly when the job finishes.
                    for _ in 0..20 {
                        if !poll_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            });

            let blur_mgr = app_handle.state::<BlurJobManager>();
            let job_outcome: Result<Option<String>, String> = match &job.kind {
                JobKind::Blur => {
                    let settings = blur_tools::load_blur_settings(None);
                    match blur_tools::render_video_with_cache(
                        &app_handle,
                        &blur_mgr,
                        Path::new(&job.input),
                        &settings,
                        || {
                            // Evaluate at job completion so clips enqueued mid-render still reuse the session.
                            shared
                                .state
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .next_pending_is_blur()
                        },
                    ) {
                        Ok(res) if res.ok => Ok(res.output),
                        Ok(res) => Err(res.error.unwrap_or_else(|| "Render failed".to_string())),
                        Err(err) => Err(err),
                    }
                }
                JobKind::SmoothFrame => {
                    let settings = smooth_tools::load_smooth_settings(None);
                    match smooth_tools::render_video(
                        &app_handle,
                        &blur_mgr,
                        Path::new(&job.input),
                        &settings,
                        true,
                    ) {
                        Ok(res) if res.ok => Ok(res.output),
                        Ok(res) => Err(res
                            .error
                            .unwrap_or_else(|| "Smooth Frame render failed".to_string())),
                        Err(err) => Err(err),
                    }
                }
                JobKind::Workflow {
                    steps,
                    keep_intermediates,
                } => workflow::run_workflow_job(
                    &app_handle,
                    &queue_mgr,
                    &blur_mgr,
                    &job.id,
                    Path::new(&job.input),
                    steps,
                    *keep_intermediates,
                ),
                JobKind::Subtitle { config } => subtitles::run_subtitle_job(
                    &app_handle,
                    &queue_mgr,
                    &blur_mgr,
                    &job.id,
                    Path::new(&job.input),
                    config,
                ),
                JobKind::BurnSubtitle {
                    srt_path,
                    font_name,
                    fonts_dir,
                } => subtitles::burn_srt_into_video(
                    &app_handle,
                    &blur_mgr,
                    Path::new(&job.input),
                    Path::new(srt_path),
                    font_name.as_deref(),
                    fonts_dir.as_deref(),
                )
                .map(Some),
                JobKind::Compress { req } => compress_tools::run_compress_job(
                    &app_handle,
                    &queue_mgr,
                    &blur_mgr,
                    &job.id,
                    req,
                ),
                JobKind::HdrToSdr { req } => {
                    clip_fix::run_hdr_to_sdr_job(&app_handle, &queue_mgr, &blur_mgr, &job.id, req)
                }
                JobKind::VerticalLayout { req } => clip_fix::run_vertical_layout_job(
                    &app_handle,
                    &queue_mgr,
                    &blur_mgr,
                    &job.id,
                    req,
                ),
                JobKind::LoopExport { req } => {
                    clip_fix::run_loop_export_job(&app_handle, &queue_mgr, &blur_mgr, &job.id, req)
                }
                kind => video_tools::run_video_tool_job(
                    &app_handle,
                    &blur_mgr,
                    Path::new(&job.input),
                    kind,
                ),
            };

            running_flag.store(false, Ordering::SeqCst);
            let _ = poll_thread.join();

            {
                let mut tracker = shared.temp.lock().unwrap_or_else(|e| e.into_inner());
                let _ = tracker.cleanup_job(&job.id);
            }

            {
                let mut guard = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                let still_running = guard
                    .get_job(&job.id)
                    .map(|j| j.status == JobStatus::Running)
                    .unwrap_or(false);
                let job_failed = job_outcome.is_err();
                if still_running {
                    match job_outcome {
                        Ok(output) => guard.complete(&job.id, output),
                        Err(err) => guard.fail(&job.id, err),
                    }
                }
                let has_more_blur = guard.next_pending_is_blur();
                let snap = guard.snapshot();
                drop(guard);
                if job_failed || !has_more_blur {
                    blur_mgr.evict_rife_session_cache();
                }
                let _ = app_handle.emit(BATCH_QUEUE_EVENT, snap);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_fifo_and_single_active_limit() {
        let mut q = BatchQueueCore::default();
        let added = q.enqueue(vec!["a.mp4".into(), "  ".into(), "b.mp4".into()]);
        assert_eq!(added.len(), 2);
        assert_eq!(added[0].status, JobStatus::Pending);

        let first = q.next_pending_id().expect("first pending");
        assert_eq!(first, added[0].id);
        assert_eq!(q.get_job(&first).unwrap().status, JobStatus::Running);

        // Max 1 active render job at a time.
        assert_eq!(q.next_pending_id(), None);

        q.complete(&first, Some("a_out.mp4".into()));
        assert_eq!(q.get_job(&first).unwrap().status, JobStatus::Done);
        assert_eq!(q.get_job(&first).unwrap().progress, 100.0);

        let second = q.next_pending_id().expect("second pending");
        assert_eq!(second, added[1].id);
    }

    #[test]
    fn queue_retry_cancel_and_clear_done() {
        let mut q = BatchQueueCore::default();
        let added = q.enqueue(vec!["a.mp4".into(), "b.mp4".into(), "c.mp4".into()]);

        let id_a = q.next_pending_id().unwrap();
        q.fail(&id_a, "OOM".into());
        assert_eq!(q.get_job(&id_a).unwrap().status, JobStatus::Failed);

        // Retry failed job resets state, increments retries, moves to FIFO tail.
        let retried = q.retry(&id_a).expect("retry failed");
        assert_eq!(retried.status, JobStatus::Pending);
        assert_eq!(retried.retries, 1);
        assert_eq!(retried.error, None);

        // Cancel running job.
        let id_b = q.next_pending_id().unwrap();
        assert_eq!(id_b, added[1].id);
        assert_eq!(q.cancel(&id_b), Some(JobStatus::Running));
        assert_eq!(q.get_job(&id_b).unwrap().status, JobStatus::Failed);
        assert_eq!(
            q.get_job(&id_b).unwrap().error.as_deref(),
            Some("Cancelled")
        );

        // Complete c.mp4 and clear_done removes only Done jobs.
        let id_c = q.next_pending_id().unwrap();
        assert_eq!(id_c, added[2].id);
        q.complete(&id_c, None);
        assert_eq!(q.clear_done(), 1);
        assert_eq!(q.snapshot().len(), 2);
    }

    #[test]
    fn temp_tracker_cleanup_and_orphans() {
        let root =
            std::env::temp_dir().join(format!("x1t-temp-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = root.join("temp_tracker.json");

        let file1 = root.join("part1.tmp");
        let dir1 = root.join("frames_dir");
        std::fs::write(&file1, b"abc").unwrap();
        std::fs::create_dir_all(&dir1).unwrap();
        std::fs::write(dir1.join("f.png"), b"png").unwrap();

        let missing = root.join("already_gone.tmp");
        let orphan = root.join("orphan.tmp");
        std::fs::write(&orphan, b"old").unwrap();

        {
            let mut tracker = TempTracker::load(manifest.clone());
            tracker.register("job-1", file1.clone());
            tracker.register("job-1", dir1.clone());
            tracker.register("job-1", missing);
            tracker.register("job-orphan", orphan.clone());

            let rep = tracker.cleanup_job("job-1");
            assert_eq!(rep.removed, 3);
            assert!(rep.skipped.is_empty());
            assert!(!file1.exists());
            assert!(!dir1.exists());
        }

        // Simulate app restart loading manifest and cleaning orphans.
        let mut restarted = TempTracker::load(manifest.clone());
        let orphan_rep = restarted.cleanup_all_orphans();
        assert_eq!(orphan_rep.removed, 1);
        assert!(!orphan.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_nvidia_smi_csv_cases() {
        let parsed = parse_nvidia_smi_csv("42, 3200, 8192\n10, 500, 8192\n").unwrap();
        assert_eq!(
            parsed,
            GpuStats {
                available: true,
                gpu_util: Some(42.0),
                vram_used_mb: Some(3200),
                vram_total_mb: Some(8192),
            }
        );
        assert_eq!(parse_nvidia_smi_csv(""), None);
        assert_eq!(parse_nvidia_smi_csv("N/A, N/A, N/A"), None);
    }

    #[test]
    fn next_pending_is_blur_tracks_late_enqueue_and_fifo_head() {
        let mut q = BatchQueueCore::default();
        let first = q.enqueue(vec!["clip1.mp4".into()]);
        let _ = q.next_pending_id().unwrap();
        assert!(!q.next_pending_is_blur());

        // Enqueue clip2 while clip1 is still running: completion-time check must see clip2.
        q.enqueue(vec!["clip2.mp4".into()]);
        assert!(q.next_pending_is_blur());

        q.paused = true;
        assert!(!q.next_pending_is_blur());
        q.paused = false;

        // If a non-Blur job sits at the FIFO head, evict instead of holding both sessions in VRAM.
        q.complete(&first[0].id, None);
        let second = q.next_pending_id().unwrap();
        let _ = second;
        q.enqueue_with_kind(vec!["smooth.mp4".into()], JobKind::SmoothFrame);
        q.enqueue(vec!["clip3.mp4".into()]);
        assert!(!q.next_pending_is_blur());
    }
}
