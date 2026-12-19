use crate::extractor::{
    clean_url, diagnostic_message, download_media, extract_platform, CookiePreferences,
    DownloadJobParams, DownloadProgress,
};
use crate::history::HistoryStore;
use crate::mediaops::{format_audio_filename, AUDIO_FILENAME_TEMPLATES};
use crate::music::MusicTags;
use crate::storage::{
    cleanup_old_files, default_save_dir, default_tmp_dir, is_allowed_path, is_safe_save_dir,
    safe_filename, sanitize_playlist_folder,
};
use crate::yt_dlp_manager::YtDlpManager;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch, Mutex, RwLock, Semaphore};
use uuid::Uuid;
use x1t_core::ud_types::{
    DownloadFormat, HistoryItem, PlatformHealthResult, QueueAddRequest, QueueItem, UdSettings,
};

#[derive(Debug, Clone)]
pub struct QueueMeta {
    pub artist: Option<String>,
    pub album: Option<String>,
    pub search_query: Option<String>,
    pub thumbnail: Option<String>,
    pub playlist_title: Option<String>,
    pub track_number: Option<u32>,
    pub save_in_subfolder: bool,
}

#[derive(Debug, Clone)]
pub struct QueueEntry {
    pub item: QueueItem,
    pub meta: QueueMeta,
}

#[derive(Clone)]
pub struct QueueManager {
    inner: Arc<QueueInner>,
}

struct QueueInner {
    entries: RwLock<Vec<QueueEntry>>,
    settings: RwLock<UdSettings>,
    cookies: RwLock<CookiePreferences>,
    last_health: RwLock<Vec<PlatformHealthResult>>,
    semaphore: RwLock<Arc<Semaphore>>,
    cancel_senders: Mutex<HashMap<String, watch::Sender<bool>>>,
    pause_requests: Mutex<HashSet<String>>,
    running_jobs: Mutex<HashSet<String>>,
    broadcast_tx: broadcast::Sender<String>,
    shutdown_tx: watch::Sender<bool>,
    history: Arc<HistoryStore>,
    tmp_dir: PathBuf,
    yt_dlp: YtDlpManager,
}

impl QueueManager {
    pub fn new(history: Arc<HistoryStore>, tmp_dir: Option<PathBuf>) -> Self {
        Self::new_with_yt_dlp(history, tmp_dir, YtDlpManager::new())
    }

    pub fn new_with_yt_dlp(
        history: Arc<HistoryStore>,
        tmp_dir: Option<PathBuf>,
        yt_dlp: YtDlpManager,
    ) -> Self {
        let save_dir = default_save_dir();
        let save_dir_str = std::fs::canonicalize(&save_dir)
            .unwrap_or(save_dir)
            .to_string_lossy()
            .into_owned();
        let (broadcast_tx, _) = broadcast::channel(128);
        let (shutdown_tx, _) = watch::channel(false);
        let settings = UdSettings {
            max_concurrent: 3,
            save_folder: save_dir_str,
            cookies_from_browser: "none".into(),
            cookies_file: String::new(),
            audio_filename_template: AUDIO_FILENAME_TEMPLATES[1].into(),
        };
        Self {
            inner: Arc::new(QueueInner {
                entries: RwLock::new(Vec::new()),
                settings: RwLock::new(settings),
                cookies: RwLock::new(CookiePreferences::default()),
                last_health: RwLock::new(Vec::new()),
                semaphore: RwLock::new(Arc::new(Semaphore::new(3))),
                cancel_senders: Mutex::new(HashMap::new()),
                pause_requests: Mutex::new(HashSet::new()),
                running_jobs: Mutex::new(HashSet::new()),
                broadcast_tx,
                shutdown_tx,
                history,
                tmp_dir: tmp_dir.unwrap_or_else(default_tmp_dir),
                yt_dlp,
            }),
        }
    }

    pub async fn has_active_jobs(&self) -> bool {
        !self.inner.running_jobs.lock().await.is_empty()
    }

    #[cfg(test)]
    pub(crate) async fn mark_running_for_test(&self, id: &str) {
        self.inner.running_jobs.lock().await.insert(id.to_string());
    }

    pub fn history(&self) -> &Arc<HistoryStore> {
        &self.inner.history
    }

    pub fn tmp_dir(&self) -> &Path {
        &self.inner.tmp_dir
    }

    pub async fn settings(&self) -> UdSettings {
        self.inner.settings.read().await.clone()
    }

    pub async fn cookie_prefs(&self) -> CookiePreferences {
        self.inner.cookies.read().await.clone()
    }

    pub async fn set_max_concurrent(&self, value: u8) {
        if (1..=5).contains(&value) {
            {
                let mut s = self.inner.settings.write().await;
                s.max_concurrent = value;
            }
            {
                let mut sem = self.inner.semaphore.write().await;
                *sem = Arc::new(Semaphore::new(usize::from(value)));
            }
            self.start_workers().await;
        }
    }

    pub async fn set_audio_filename_template(&self, tpl: String) {
        let mut s = self.inner.settings.write().await;
        s.audio_filename_template = tpl;
    }

    pub async fn set_save_dir(&self, folder: String) {
        let mut s = self.inner.settings.write().await;
        s.save_folder = folder;
    }

    pub async fn set_cookie_preferences(
        &self,
        browser: Option<String>,
        file: Option<Option<String>>,
    ) {
        let mut c = self.inner.cookies.write().await;
        let mut s = self.inner.settings.write().await;
        if let Some(b) = browser {
            c.cookies_from_browser = b.clone();
            s.cookies_from_browser = b;
        }
        if let Some(f) = file {
            s.cookies_file = f.clone().unwrap_or_default();
            c.cookies_file = f;
        }
    }

    pub async fn set_last_health(&self, results: Vec<PlatformHealthResult>) {
        let mut guard = self.inner.last_health.write().await;
        *guard = results;
    }

    pub async fn last_health(&self) -> Vec<PlatformHealthResult> {
        self.inner.last_health.read().await.clone()
    }

    pub async fn snapshot(&self) -> Vec<QueueItem> {
        self.inner
            .entries
            .read()
            .await
            .iter()
            .map(|e| e.item.clone())
            .collect()
    }

    pub async fn snapshot_json(&self) -> String {
        let items = self.snapshot().await;
        serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
    }

    pub async fn broadcast(&self) {
        if self.inner.broadcast_tx.receiver_count() == 0 {
            return;
        }
        let payload = self.snapshot_json().await;
        let _ = self.inner.broadcast_tx.send(payload);
    }

    pub async fn subscribe(&self) -> (String, broadcast::Receiver<String>) {
        let rx = self.inner.broadcast_tx.subscribe();
        let initial = self.snapshot_json().await;
        (initial, rx)
    }

    pub async fn get_item(&self, job_id: &str) -> Option<QueueItem> {
        self.inner
            .entries
            .read()
            .await
            .iter()
            .find(|e| e.item.id == job_id)
            .map(|e| e.item.clone())
    }

    pub async fn add_url(&self, url: String, req: &QueueAddRequest, single: bool) -> String {
        let job_id = Uuid::new_v4().to_string();
        let platform_raw = extract_platform(&url);
        let mut chars = platform_raw.chars();
        let platform = match chars.next() {
            Some(c) => format!("{}{}", c.to_ascii_uppercase(), chars.as_str()),
            None => "Web".into(),
        };
        let title = if single {
            req.title.clone().filter(|t| !t.trim().is_empty())
        } else {
            None
        }
        .unwrap_or_else(|| url.clone());

        let item = QueueItem {
            id: job_id.clone(),
            url,
            format: req.format,
            quality: req.quality.clone(),
            title: Some(title),
            platform: Some(platform),
            status: "queued".into(),
            progress: 0.0,
            speed: Some(0.0),
            speed_bps: 0,
            eta: None,
            stage: None,
            filename: None,
            error: None,
            error_code: None,
            retry_count: Some(0),
            start_time: req.start_time.clone(),
            end_time: req.end_time.clone(),
            preset: req.preset.clone(),
            social_bypass: Some(req.social_bypass),
        };
        let meta = QueueMeta {
            artist: req.artist.clone(),
            album: req.album.clone(),
            search_query: req.search_query.clone(),
            thumbnail: req.thumbnail.clone(),
            playlist_title: req.playlist_title.clone(),
            track_number: req.track_number,
            save_in_subfolder: req.save_in_subfolder,
        };

        {
            let mut entries = self.inner.entries.write().await;
            entries.push(QueueEntry { item, meta });
        }
        {
            let (tx, _) = watch::channel(false);
            let mut senders = self.inner.cancel_senders.lock().await;
            senders.insert(job_id.clone(), tx);
        }

        self.start_workers().await;
        self.broadcast().await;
        job_id
    }

    pub async fn cancel(&self, job_id: &str) -> bool {
        {
            let senders = self.inner.cancel_senders.lock().await;
            if let Some(tx) = senders.get(job_id) {
                let _ = tx.send(true);
            }
        }
        let existed = {
            let mut entries = self.inner.entries.write().await;
            let before = entries.len();
            entries.retain(|e| e.item.id != job_id);
            entries.len() != before
        };
        self.cleanup_tmp_for_job(job_id).await;
        self.broadcast().await;
        existed
    }

    pub async fn pause(&self, job_id: &str) -> Option<bool> {
        let status = {
            let mut entries = self.inner.entries.write().await;
            let entry = entries.iter_mut().find(|e| e.item.id == job_id)?;
            if entry.item.status == "queued" {
                entry.item.status = "paused".into();
                entry.item.speed = Some(0.0);
                entry.item.speed_bps = 0;
                entry.item.eta = None;
                entry.item.stage = None;
                Some("queued_paused")
            } else if entry.item.status == "downloading" {
                Some("downloading")
            } else {
                None
            }
        };
        match status {
            Some("queued_paused") => {
                self.broadcast().await;
                Some(true)
            }
            Some("downloading") => {
                {
                    let mut pr = self.inner.pause_requests.lock().await;
                    pr.insert(job_id.to_string());
                }
                let senders = self.inner.cancel_senders.lock().await;
                if let Some(tx) = senders.get(job_id) {
                    let _ = tx.send(true);
                }
                Some(true)
            }
            None => Some(false),
            _ => Some(false),
        }
    }

    pub async fn resume(&self, job_id: &str) -> Option<bool> {
        let resumed = {
            let mut entries = self.inner.entries.write().await;
            let entry = entries.iter_mut().find(|e| e.item.id == job_id)?;
            if entry.item.status != "paused" {
                return Some(false);
            }
            entry.item.status = "queued".into();
            entry.item.speed = Some(0.0);
            entry.item.speed_bps = 0;
            entry.item.eta = None;
            entry.item.stage = None;
            entry.item.error = None;
            entry.item.error_code = None;
            true
        };
        if resumed {
            {
                let mut pr = self.inner.pause_requests.lock().await;
                pr.remove(job_id);
            }
            {
                let (tx, _) = watch::channel(false);
                let mut senders = self.inner.cancel_senders.lock().await;
                senders.insert(job_id.to_string(), tx);
            }
            self.start_workers().await;
            self.broadcast().await;
        }
        Some(resumed)
    }

    pub async fn retry(&self, job_id: &str) -> Option<bool> {
        let retried = {
            let mut entries = self.inner.entries.write().await;
            let entry = entries.iter_mut().find(|e| e.item.id == job_id)?;
            if entry.item.status != "error" {
                return Some(false);
            }
            entry.item.status = "queued".into();
            entry.item.progress = 0.0;
            entry.item.speed = Some(0.0);
            entry.item.speed_bps = 0;
            entry.item.eta = None;
            entry.item.stage = None;
            entry.item.filename = None;
            entry.item.error = None;
            entry.item.error_code = None;
            entry.item.retry_count = Some(0);
            true
        };
        if retried {
            {
                let (tx, _) = watch::channel(false);
                let mut senders = self.inner.cancel_senders.lock().await;
                senders.insert(job_id.to_string(), tx);
            }
            self.start_workers().await;
            self.broadcast().await;
        }
        Some(retried)
    }

    pub async fn clear_finished(&self) -> usize {
        let cleared = {
            let mut entries = self.inner.entries.write().await;
            let before = entries.len();
            entries.retain(|e| e.item.status != "completed" && e.item.status != "done");
            before - entries.len()
        };
        if cleared > 0 {
            self.broadcast().await;
        }
        cleared
    }

    pub fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.inner.shutdown_tx.subscribe()
    }

    pub async fn shutdown_all(&self) {
        let _ = self.inner.shutdown_tx.send(true);
        let senders = self.inner.cancel_senders.lock().await;
        for tx in senders.values() {
            let _ = tx.send(true);
        }
    }

    pub async fn cleanup_old_tmp(&self) {
        cleanup_old_files(&self.inner.tmp_dir, 15).await;
    }

    async fn cleanup_tmp_for_job(&self, job_id: &str) {
        let prefix = format!("{job_id}.");
        let Ok(mut dir) = tokio::fs::read_dir(&self.inner.tmp_dir).await else {
            return;
        };
        while let Ok(Some(entry)) = dir.next_entry().await {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with(&prefix) {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
    }

    async fn start_workers(&self) {
        let queued_ids: Vec<String> = {
            let entries = self.inner.entries.read().await;
            let running = self.inner.running_jobs.lock().await;
            entries
                .iter()
                .filter(|e| e.item.status == "queued" && !running.contains(&e.item.id))
                .map(|e| e.item.id.clone())
                .collect()
        };

        for jid in queued_ids {
            {
                let mut running = self.inner.running_jobs.lock().await;
                if !running.insert(jid.clone()) {
                    continue;
                }
            }
            let mgr = self.clone();
            tokio::spawn(async move {
                mgr.run_worker(jid).await;
            });
        }
    }

    async fn run_worker(&self, job_id: String) {
        let sem = self.inner.semaphore.read().await.clone();
        let _permit = match sem.acquire().await {
            Ok(p) => p,
            Err(_) => {
                self.inner.running_jobs.lock().await.remove(&job_id);
                return;
            }
        };

        let cancel_rx = {
            let senders = self.inner.cancel_senders.lock().await;
            senders.get(&job_id).map(|tx| tx.subscribe())
        };
        let Some(cancel_rx) = cancel_rx else {
            self.inner.running_jobs.lock().await.remove(&job_id);
            return;
        };

        let snapshot_entry = {
            let mut entries = self.inner.entries.write().await;
            let Some(entry) = entries.iter_mut().find(|e| e.item.id == job_id) else {
                self.inner.running_jobs.lock().await.remove(&job_id);
                return;
            };
            if entry.item.status != "queued" || *cancel_rx.borrow() {
                self.inner.running_jobs.lock().await.remove(&job_id);
                return;
            }
            entry.item.status = "downloading".into();
            entry.item.progress = 0.0;
            entry.item.speed = Some(0.0);
            entry.item.speed_bps = 0;
            entry.item.eta = None;
            entry.item.stage = Some("resolving".into());
            entry.clone()
        };
        self.broadcast().await;

        let params = DownloadJobParams {
            job_id: job_id.clone(),
            url: snapshot_entry.item.url.clone(),
            format: snapshot_entry.item.format,
            quality: snapshot_entry.item.quality.clone(),
            start_time: snapshot_entry.item.start_time.clone(),
            end_time: snapshot_entry.item.end_time.clone(),
            preset: snapshot_entry.item.preset.clone(),
            social_bypass: snapshot_entry.item.social_bypass.unwrap_or(false),
            search_query: snapshot_entry.meta.search_query.clone(),
            music: {
                let m = &snapshot_entry.meta;
                (m.search_query.is_some() || m.artist.is_some() || m.album.is_some()).then(|| {
                    MusicTags {
                        title: snapshot_entry.item.title.clone(),
                        artist: m.artist.clone(),
                        album: m.album.clone(),
                        track_number: m.track_number,
                        thumbnail: m.thumbnail.clone(),
                    }
                })
            },
        };

        let mut retry_count: u32 = 0;
        loop {
            if let Err(err) = self.inner.yt_dlp.ensure_yt_dlp().await {
                let failed_item = {
                    let mut entries = self.inner.entries.write().await;
                    if let Some(entry) = entries.iter_mut().find(|e| e.item.id == job_id) {
                        entry.item.status = "error".into();
                        entry.item.speed = Some(0.0);
                        entry.item.speed_bps = 0;
                        entry.item.eta = None;
                        entry.item.stage = None;
                        entry.item.error = Some(err);
                        entry.item.error_code = Some("YTDLP_MISSING".into());
                        Some(entry.item.clone())
                    } else {
                        None
                    }
                };
                if let Some(item) = failed_item {
                    self.record_history(&item, "failed");
                }
                break;
            }
            let cookies = self.cookie_prefs().await;
            let mgr_prog = self.clone();
            let jid_prog = job_id.clone();
            let last_emit = Arc::new(std::sync::Mutex::new((
                Instant::now() - Duration::from_secs(1),
                "",
            )));

            let res = download_media(
                &params,
                &self.inner.tmp_dir,
                &cookies,
                cancel_rx.clone(),
                move |p: DownloadProgress| {
                    let should_emit = match last_emit.lock() {
                        Ok(mut state) => {
                            let (prev_at, prev_stage) = *state;
                            let now = Instant::now();
                            if p.stage != prev_stage
                                || p.percent >= 100.0
                                || now.duration_since(prev_at) >= Duration::from_millis(120)
                            {
                                *state = (now, p.stage);
                                true
                            } else {
                                false
                            }
                        }
                        Err(_) => true,
                    };
                    if !should_emit {
                        return;
                    }
                    let mgr = mgr_prog.clone();
                    let jid = jid_prog.clone();
                    tokio::spawn(async move {
                        let mut changed = false;
                        {
                            let mut entries = mgr.inner.entries.write().await;
                            if let Some(entry) = entries.iter_mut().find(|e| e.item.id == jid) {
                                let next_stage = Some(p.stage.to_string());
                                if (entry.item.progress - p.percent).abs() >= 0.1
                                    || entry.item.speed_bps != p.speed_bps
                                    || entry.item.eta != p.eta
                                    || entry.item.stage != next_stage
                                {
                                    entry.item.progress = p.percent;
                                    entry.item.speed_bps = p.speed_bps;
                                    entry.item.speed = Some(
                                        ((p.speed_bps as f64 / 1_048_576.0) * 10.0).round() / 10.0,
                                    );
                                    entry.item.eta = p.eta;
                                    entry.item.stage = next_stage;
                                    changed = true;
                                }
                            }
                        }
                        if changed {
                            mgr.broadcast().await;
                        }
                    });
                },
            )
            .await;

            match res {
                Ok((tmp_path, extracted_title)) => {
                    let settings = self.settings().await;
                    let save_dir = settings.save_folder.clone();
                    let title = snapshot_entry
                        .item
                        .title
                        .clone()
                        .filter(|t| t != &snapshot_entry.item.url && !t.is_empty())
                        .unwrap_or(extracted_title);

                    let ext = tmp_path.extension().and_then(|e| e.to_str()).unwrap_or(
                        match snapshot_entry.item.format {
                            DownloadFormat::Mp3 => "mp3",
                            DownloadFormat::Mp4 => "mp4",
                            DownloadFormat::M4a => "m4a",
                            DownloadFormat::Opus => "opus",
                            DownloadFormat::Images => "zip",
                        },
                    );
                    let is_audio =
                        matches!(ext.to_ascii_lowercase().as_str(), "mp3" | "m4a" | "opus")
                            || (ext.eq_ignore_ascii_case("flac")
                                && snapshot_entry.item.preset.as_deref() == Some("audio_lossless"));

                    let clean_name = if is_audio {
                        format_audio_filename(
                            &settings.audio_filename_template,
                            Some(&title),
                            snapshot_entry.meta.artist.as_deref(),
                            snapshot_entry.meta.album.as_deref(),
                            snapshot_entry.meta.track_number,
                            ext,
                            snapshot_entry.meta.playlist_title.is_some(),
                        )
                    } else {
                        playlist_video_filename(
                            &title,
                            ext,
                            snapshot_entry.meta.playlist_title.as_deref(),
                            snapshot_entry.meta.track_number,
                        )
                    };

                    let mut target_dir = PathBuf::from(&save_dir);
                    if let Some(ref pl) = snapshot_entry.meta.playlist_title {
                        if snapshot_entry.meta.save_in_subfolder {
                            let folder_name = sanitize_playlist_folder(pl);
                            let candidate = target_dir.join(folder_name);
                            if is_allowed_path(&candidate.to_string_lossy(), &save_dir) {
                                target_dir = candidate;
                            }
                        }
                    }

                    let _ = tokio::fs::create_dir_all(&target_dir).await;
                    let dest_path = unique_dest_path(&target_dir, &clean_name);
                    let moved = tokio::fs::rename(&tmp_path, &dest_path).await.is_ok()
                        || (tokio::fs::copy(&tmp_path, &dest_path).await.is_ok()
                            && tokio::fs::remove_file(&tmp_path).await.is_ok());

                    let final_path = if moved {
                        dest_path.to_string_lossy().into_owned()
                    } else {
                        tmp_path.to_string_lossy().into_owned()
                    };

                    let completed_item = {
                        let mut entries = self.inner.entries.write().await;
                        if let Some(entry) = entries.iter_mut().find(|e| e.item.id == job_id) {
                            entry.item.title = Some(title);
                            entry.item.status = "completed".into();
                            entry.item.progress = 100.0;
                            entry.item.speed = Some(0.0);
                            entry.item.speed_bps = 0;
                            entry.item.eta = None;
                            entry.item.stage = Some("done".into());
                            entry.item.filename = Some(final_path);
                            entry.item.error = None;
                            entry.item.error_code = None;
                            Some(entry.item.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(item) = completed_item {
                        self.record_history(&item, "completed");
                    }
                    break;
                }
                Err(err) => {
                    let is_paused = self.inner.pause_requests.lock().await.contains(&job_id);
                    if is_paused {
                        let mut entries = self.inner.entries.write().await;
                        if let Some(entry) = entries.iter_mut().find(|e| e.item.id == job_id) {
                            entry.item.status = "paused".into();
                            entry.item.speed = Some(0.0);
                            entry.item.speed_bps = 0;
                            entry.item.eta = None;
                            entry.item.stage = None;
                            entry.item.error = None;
                            entry.item.error_code = None;
                        }
                        break;
                    }
                    if *cancel_rx.borrow() {
                        let mut entries = self.inner.entries.write().await;
                        entries.retain(|e| e.item.id != job_id);
                        drop(entries);
                        self.cleanup_tmp_for_job(&job_id).await;
                        break;
                    }

                    let (code, user_msg) = diagnostic_message(&err, &snapshot_entry.item.url);
                    if code == "NETWORK_TRANSIENT" && retry_count < 2 {
                        retry_count += 1;
                        {
                            let mut entries = self.inner.entries.write().await;
                            if let Some(entry) = entries.iter_mut().find(|e| e.item.id == job_id) {
                                entry.item.retry_count = Some(retry_count);
                                entry.item.speed = Some(0.0);
                                entry.item.speed_bps = 0;
                                entry.item.eta = None;
                                entry.item.stage = Some("resolving".into());
                                entry.item.error = Some(user_msg);
                                entry.item.error_code = Some(code.into());
                            }
                        }
                        self.broadcast().await;
                        tokio::time::sleep(std::time::Duration::from_secs(1 << (retry_count - 1)))
                            .await;
                        continue;
                    }

                    let failed_item = {
                        let mut entries = self.inner.entries.write().await;
                        if let Some(entry) = entries.iter_mut().find(|e| e.item.id == job_id) {
                            entry.item.status = "error".into();
                            entry.item.speed = Some(0.0);
                            entry.item.speed_bps = 0;
                            entry.item.eta = None;
                            entry.item.stage = None;
                            entry.item.error = Some(user_msg);
                            entry.item.error_code = Some(code.into());
                            Some(entry.item.clone())
                        } else {
                            None
                        }
                    };
                    self.cleanup_tmp_for_job(&job_id).await;
                    if let Some(item) = failed_item {
                        self.record_history(&item, "failed");
                    }
                    break;
                }
            }
        }

        self.inner.pause_requests.lock().await.remove(&job_id);
        self.inner.cancel_senders.lock().await.remove(&job_id);
        self.inner.running_jobs.lock().await.remove(&job_id);
        self.broadcast().await;
    }

    fn record_history(&self, item: &QueueItem, status: &str) {
        let label = format!("{:?}", item.format).to_ascii_lowercase();
        let entry = HistoryItem {
            id: item.id.clone(),
            url: item.url.clone(),
            title: item.title.clone().unwrap_or_else(|| clean_url(&item.url)),
            format: item.format,
            quality: item.quality.clone(),
            label,
            platform: item.platform.clone(),
            filename: if status == "completed" {
                item.filename.clone()
            } else {
                None
            },
            completed_at: u64::try_from(Utc::now().timestamp_millis()).unwrap_or(0),
            start_time: item.start_time.clone(),
            end_time: item.end_time.clone(),
            preset: item.preset.clone(),
            social_bypass: item.social_bypass,
            status: Some(status.into()),
            error_code: if status == "failed" {
                item.error_code.clone()
            } else {
                None
            },
        };
        let _ = self.inner.history.add(entry);
    }
}

fn unique_dest_path(dir: &Path, filename: &str) -> PathBuf {
    let initial = dir.join(filename);
    if !initial.exists() {
        return initial;
    }
    let p = Path::new(filename);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("download");
    let ext = p.extension().and_then(|s| s.to_str());
    for counter in 1..10_000 {
        let candidate_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({counter}).{e}"),
            _ => format!("{stem} ({counter})"),
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    initial
}

pub(crate) fn playlist_video_filename(
    title: &str,
    ext: &str,
    playlist_title: Option<&str>,
    track_number: Option<u32>,
) -> String {
    let base = safe_filename(title, ext);
    if playlist_title.is_some() {
        if let Some(n) = track_number.filter(|&n| n > 0) {
            return format!("{n:02} - {base}");
        }
    }
    base
}

pub fn validate_save_dir_path(folder: &str) -> std::result::Result<String, String> {
    is_safe_save_dir(folder).map(|p| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::playlist_video_filename;

    #[test]
    fn playlist_video_filename_prefixes_index_only_for_playlist_items() {
        assert_eq!(
            playlist_video_filename("Intro: Part 1", "mp4", Some("Course"), Some(1)),
            "01 - Intro Part 1.mp4"
        );
        assert_eq!(
            playlist_video_filename("Episode Ten", "mp4", Some("Course"), Some(10)),
            "10 - Episode Ten.mp4"
        );
        assert_eq!(
            playlist_video_filename("Standalone Video", "mp4", None, Some(1)),
            "Standalone Video.mp4"
        );
        assert_eq!(
            playlist_video_filename("No Index", "mp4", Some("Course"), None),
            "No Index.mp4"
        );
    }
}
