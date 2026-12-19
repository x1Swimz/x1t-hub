use crate::mediaops::configure_subprocess_command;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, RwLock};
use x1t_core::win_job::ChildJob;

pub const OFFICIAL_RELEASE_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
pub const OFFICIAL_LATEST_API: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
const LATEST_CACHE_TTL: Duration = Duration::from_secs(600);

#[cfg(windows)]
pub const YTDLP_BIN_NAME: &str = "yt-dlp.exe";
#[cfg(not(windows))]
pub const YTDLP_BIN_NAME: &str = "yt-dlp";

#[cfg(windows)]
const YTDLP_CANDIDATE_NAMES: &[&str] = &["yt-dlp.exe", "yt-dlp"];
#[cfg(not(windows))]
const YTDLP_CANDIDATE_NAMES: &[&str] = &["yt-dlp"];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum YtDlpSource {
    Managed,
    Bundled,
    Path,
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct YtDlpStatusResponse {
    pub installed: bool,
    pub version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub source: YtDlpSource,
    pub path: Option<String>,
    pub updating: bool,
    pub progress_pct: Option<u8>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct YtDlpUpdateResponse {
    pub updated: bool,
    pub version: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YtDlpError {
    Conflict(String),
    Failed(String),
}

impl std::fmt::Display for YtDlpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict(msg) | Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for YtDlpError {}

#[derive(Default)]
struct YtDlpRuntimeState {
    updating: bool,
    progress_pct: Option<u8>,
    last_error: Option<String>,
    cached_version: Option<(PathBuf, Option<SystemTime>, String)>,
    latest_release_cache: Option<(Instant, String)>,
}

#[derive(Clone)]
pub struct YtDlpManager {
    inner: Arc<YtDlpManagerInner>,
}

struct YtDlpManagerInner {
    managed_dir: PathBuf,
    release_base: String,
    update_lock: Mutex<()>,
    state: RwLock<YtDlpRuntimeState>,
    http: reqwest::Client,
    #[cfg(test)]
    test_probe_version: Option<String>,
}

/// Writable per-user directory for self-managed binaries (`%LOCALAPPDATA%\X1T Hub\bin` on Windows).
pub fn managed_bin_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join("AppData").join("Local"))
                .unwrap_or_else(|| PathBuf::from("."))
        });

    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|p| PathBuf::from(p).join("Library").join("Application Support"))
        .unwrap_or_else(|| PathBuf::from("."));

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(|p| PathBuf::from(p).join(".local").join("share"))
                .unwrap_or_else(|| PathBuf::from("."))
        });

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let dir = base.join("X1T Hub").join("bin");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let dir = base.join("x1t-hub").join("bin");

    dir
}

pub fn bundled_sidecar_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.join("sidecars").join("bin"));
            dirs.push(dir.join("..").join("sidecars").join("bin"));
            dirs.push(dir.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("sidecars").join("bin"));
        dirs.push(cwd.join("..").join("sidecars").join("bin"));
    }
    dirs.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("sidecars")
            .join("bin"),
    );
    dirs
}

fn path_env_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default()
}

/// Resolve `yt-dlp` binary strictly in priority order:
/// 1) Managed user-data dir
/// 2) Bundled sidecar dirs
/// 3) System PATH dirs
pub fn resolve_ytdlp_in(
    managed_dir: &Path,
    bundled_dirs: &[PathBuf],
    path_dirs: &[PathBuf],
) -> Option<(PathBuf, YtDlpSource)> {
    for name in YTDLP_CANDIDATE_NAMES {
        let cand = managed_dir.join(name);
        if cand.is_file() {
            return Some((cand, YtDlpSource::Managed));
        }
    }
    for dir in bundled_dirs {
        for name in YTDLP_CANDIDATE_NAMES {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some((cand, YtDlpSource::Bundled));
            }
        }
    }
    for dir in path_dirs {
        for name in YTDLP_CANDIDATE_NAMES {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some((cand, YtDlpSource::Path));
            }
        }
    }
    None
}

pub fn locate_ytdlp_with_managed(managed_dir: &Path) -> Option<(PathBuf, YtDlpSource)> {
    if let Ok(val) = std::env::var("YTDLP_PATH") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                let src = if p.starts_with(managed_dir) {
                    YtDlpSource::Managed
                } else if p.to_string_lossy().to_ascii_lowercase().contains("sidecar") {
                    YtDlpSource::Bundled
                } else {
                    YtDlpSource::Path
                };
                return Some((p, src));
            }
        }
    }
    resolve_ytdlp_in(managed_dir, &bundled_sidecar_dirs(), &path_env_dirs())
}

pub fn locate_ytdlp_default() -> Option<PathBuf> {
    locate_ytdlp_with_managed(&managed_bin_dir()).map(|(p, _)| p)
}

/// Compare installed `yt-dlp` version tag against latest upstream release tag.
pub fn is_ytdlp_update_available(installed: Option<&str>, latest: Option<&str>) -> bool {
    let Some(lat) = latest
        .map(str::trim)
        .map(|s| s.trim_start_matches('v'))
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let Some(cur) = installed
        .map(str::trim)
        .map(|s| s.trim_start_matches('v'))
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    lat > cur
}

/// Parse `SHA2-256SUMS` file content for `target_filename` (e.g. `yt-dlp.exe`).
pub fn parse_sha256sums(content: &str, target_filename: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let rest = parts.next()?.trim();
        let file = rest.trim_start_matches('*').trim_start_matches("./");
        if file.eq_ignore_ascii_case(target_filename)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

async fn probe_version_command(bin: &Path) -> std::result::Result<String, String> {
    let mut cmd = configure_subprocess_command(bin);
    cmd.arg("--version");
    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to execute {}: {e}", bin.display()))?;
    let job = ChildJob::new();
    if let (Some(ref j), Some(pid)) = (&job, child.id()) {
        j.assign_pid(pid);
    }

    let output = tokio::time::timeout(Duration::from_secs(15), child.wait_with_output())
        .await
        .map_err(|_| {
            if let Some(ref j) = job {
                j.terminate();
            }
            "yt-dlp --version timed out".to_string()
        })?
        .map_err(|e| format!("Failed waiting for yt-dlp --version: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("yt-dlp --version exited with {}", output.status)
        } else {
            stderr
        });
    }

    let version = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if version.is_empty() {
        return Err("yt-dlp --version produced empty output".into());
    }
    Ok(version)
}

impl Default for YtDlpManager {
    fn default() -> Self {
        Self::new()
    }
}

impl YtDlpManager {
    pub fn new() -> Self {
        Self::with_config(managed_bin_dir(), OFFICIAL_RELEASE_BASE)
    }

    pub fn with_config(managed_dir: PathBuf, release_base: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("X1T-Hub/1.0")
            .connect_timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            inner: Arc::new(YtDlpManagerInner {
                managed_dir,
                release_base: release_base.into().trim_end_matches('/').to_string(),
                update_lock: Mutex::new(()),
                state: RwLock::new(YtDlpRuntimeState::default()),
                http,
                #[cfg(test)]
                test_probe_version: None,
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_test_probe(
        managed_dir: PathBuf,
        release_base: impl Into<String>,
        version: &str,
    ) -> Self {
        let mut mgr = Self::with_config(managed_dir, release_base);
        if let Some(inner) = Arc::get_mut(&mut mgr.inner) {
            inner.test_probe_version = Some(version.to_string());
        }
        mgr
    }

    async fn probe_bin(&self, bin: &Path) -> std::result::Result<String, String> {
        #[cfg(test)]
        if let Some(ref v) = self.inner.test_probe_version {
            return Ok(v.clone());
        }
        probe_version_command(bin).await
    }

    pub fn managed_dir(&self) -> &Path {
        &self.inner.managed_dir
    }

    pub fn managed_binary_path(&self) -> PathBuf {
        self.inner.managed_dir.join(YTDLP_BIN_NAME)
    }

    pub fn resolve(&self) -> Option<(PathBuf, YtDlpSource)> {
        locate_ytdlp_with_managed(&self.inner.managed_dir)
    }

    pub fn is_installed(&self) -> bool {
        self.resolve().is_some()
    }

    pub async fn check_latest_version(&self) -> Option<String> {
        {
            let guard = self.inner.state.read().await;
            if let Some((fetched_at, ref tag)) = guard.latest_release_cache {
                if fetched_at.elapsed() < LATEST_CACHE_TTL {
                    return Some(tag.clone());
                }
            }
        }
        let endpoint = std::env::var("X1T_YTDLP_LATEST_API")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| OFFICIAL_LATEST_API.to_string());
        let resp = tokio::time::timeout(
            Duration::from_secs(8),
            self.inner
                .http
                .get(&endpoint)
                .header("Accept", "application/vnd.github+json")
                .send(),
        )
        .await
        .ok()?
        .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let json: serde_json::Value = resp.json().await.ok()?;
        let tag = json
            .get("tag_name")
            .and_then(serde_json::Value::as_str)?
            .trim()
            .trim_start_matches('v')
            .to_string();
        if tag.is_empty() {
            return None;
        }
        let mut guard = self.inner.state.write().await;
        guard.latest_release_cache = Some((Instant::now(), tag.clone()));
        Some(tag)
    }

    pub async fn status(&self) -> YtDlpStatusResponse {
        self.status_with_latest(false).await
    }

    pub async fn status_with_latest(&self, check_latest: bool) -> YtDlpStatusResponse {
        let resolved = self.resolve();
        let (updating, progress_pct, last_error, cached, cached_latest) = {
            let guard = self.inner.state.read().await;
            (
                guard.updating,
                guard.progress_pct,
                guard.last_error.clone(),
                guard.cached_version.clone(),
                guard
                    .latest_release_cache
                    .as_ref()
                    .filter(|(at, _)| at.elapsed() < LATEST_CACHE_TTL)
                    .map(|(_, tag)| tag.clone()),
            )
        };
        let latest_version = if check_latest {
            self.check_latest_version().await.or(cached_latest)
        } else {
            cached_latest
        };

        let Some((path, source)) = resolved else {
            return YtDlpStatusResponse {
                installed: false,
                version: None,
                update_available: latest_version.is_some(),
                latest_version,
                source: YtDlpSource::Missing,
                path: None,
                updating,
                progress_pct,
                last_error,
            };
        };

        let mtime = tokio::fs::metadata(&path)
            .await
            .ok()
            .and_then(|m| m.modified().ok());
        let version = match cached {
            Some((ref cp, cm, ref cv)) if cp == &path && cm == mtime => Some(cv.clone()),
            _ => match self.probe_bin(&path).await {
                Ok(v) => {
                    let mut guard = self.inner.state.write().await;
                    guard.cached_version = Some((path.clone(), mtime, v.clone()));
                    Some(v)
                }
                Err(_) => None,
            },
        };
        let update_available =
            is_ytdlp_update_available(version.as_deref(), latest_version.as_deref());

        YtDlpStatusResponse {
            installed: true,
            version,
            latest_version,
            update_available,
            source,
            path: Some(path.to_string_lossy().into_owned()),
            updating,
            progress_pct,
            last_error,
        }
    }

    /// Ensure `yt-dlp` is available; if missing, auto-download and verify into the managed dir.
    pub async fn ensure_yt_dlp(&self) -> std::result::Result<PathBuf, String> {
        if let Some((path, _)) = self.resolve() {
            return Ok(path);
        }
        let _guard = self.inner.update_lock.lock().await;
        if let Some((path, _)) = self.resolve() {
            return Ok(path);
        }
        let res = self.download_and_install_locked().await?;
        Ok(PathBuf::from(res.path))
    }

    /// Force download/update `yt-dlp` into the managed directory, guarding against active downloads.
    pub async fn force_update(
        &self,
        has_active_jobs: bool,
    ) -> std::result::Result<YtDlpUpdateResponse, YtDlpError> {
        self.force_update_if_idle(|| async move { has_active_jobs })
            .await
    }

    pub async fn force_update_if_idle<F, Fut>(
        &self,
        is_busy: F,
    ) -> std::result::Result<YtDlpUpdateResponse, YtDlpError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = bool>,
    {
        let Ok(_guard) = self.inner.update_lock.try_lock() else {
            return Err(YtDlpError::Conflict(
                "yt-dlp update is already in progress".into(),
            ));
        };
        if is_busy().await {
            let msg = "Wait for active downloads to finish before updating yt-dlp".to_string();
            let mut st = self.inner.state.write().await;
            st.last_error = Some(msg.clone());
            return Err(YtDlpError::Conflict(msg));
        }
        self.download_and_install_locked()
            .await
            .map_err(YtDlpError::Failed)
    }

    async fn set_error(&self, msg: String) -> String {
        let mut st = self.inner.state.write().await;
        st.updating = false;
        st.progress_pct = None;
        st.last_error = Some(msg.clone());
        msg
    }

    async fn download_and_install_locked(
        &self,
    ) -> std::result::Result<YtDlpUpdateResponse, String> {
        {
            let mut st = self.inner.state.write().await;
            st.updating = true;
            st.progress_pct = Some(0);
            st.last_error = None;
        }

        if let Err(err) = tokio::fs::create_dir_all(&self.inner.managed_dir).await {
            return Err(self
                .set_error(format!(
                    "Failed to create yt-dlp directory {}: {err}",
                    self.inner.managed_dir.display()
                ))
                .await);
        }

        let sums_url = format!("{}/SHA2-256SUMS", self.inner.release_base);
        let sums_resp = match tokio::time::timeout(
            Duration::from_secs(30),
            self.inner.http.get(&sums_url).send(),
        )
        .await
        {
            Ok(Ok(r)) => r,
            Ok(Err(err)) => {
                return Err(self
                    .set_error(format!("Failed to fetch yt-dlp SHA2-256SUMS: {err}"))
                    .await);
            }
            Err(_) => {
                return Err(self
                    .set_error("Timed out fetching yt-dlp SHA2-256SUMS".into())
                    .await);
            }
        };

        if !sums_resp.status().is_success() {
            return Err(self
                .set_error(format!(
                    "yt-dlp SHA2-256SUMS request failed with HTTP {}",
                    sums_resp.status()
                ))
                .await);
        }
        let sums_text = match sums_resp.text().await {
            Ok(t) => t,
            Err(err) => {
                return Err(self
                    .set_error(format!("Failed to read yt-dlp SHA2-256SUMS: {err}"))
                    .await);
            }
        };
        let Some(expected_hash) = parse_sha256sums(&sums_text, YTDLP_BIN_NAME) else {
            return Err(self
                .set_error(format!(
                    "SHA2-256SUMS did not contain a checksum for {YTDLP_BIN_NAME}"
                ))
                .await);
        };

        let bin_url = format!("{}/{YTDLP_BIN_NAME}", self.inner.release_base);
        let bin_resp = match tokio::time::timeout(
            Duration::from_secs(600),
            self.inner.http.get(&bin_url).send(),
        )
        .await
        {
            Ok(Ok(r)) => r,
            Ok(Err(err)) => {
                return Err(self
                    .set_error(format!("Failed to download {YTDLP_BIN_NAME}: {err}"))
                    .await);
            }
            Err(_) => {
                return Err(self
                    .set_error(format!("Timed out downloading {YTDLP_BIN_NAME}"))
                    .await);
            }
        };
        if !bin_resp.status().is_success() {
            return Err(self
                .set_error(format!(
                    "yt-dlp download failed with HTTP {}",
                    bin_resp.status()
                ))
                .await);
        }

        let total_bytes = bin_resp.content_length();
        let target_path = self.managed_binary_path();
        let part_path = self
            .inner
            .managed_dir
            .join(format!("{YTDLP_BIN_NAME}.part"));
        let _ = tokio::fs::remove_file(&part_path).await;

        let mut part_file = match tokio::fs::File::create(&part_path).await {
            Ok(f) => f,
            Err(err) => {
                return Err(self
                    .set_error(format!(
                        "Failed to create temp file {}: {err}",
                        part_path.display()
                    ))
                    .await);
            }
        };

        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut stream = bin_resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(err) => {
                    drop(part_file);
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return Err(self
                        .set_error(format!(
                            "Interrupted while downloading {YTDLP_BIN_NAME}: {err}"
                        ))
                        .await);
                }
            };
            if let Err(err) = part_file.write_all(&chunk).await {
                drop(part_file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(self
                    .set_error(format!("Failed to write {YTDLP_BIN_NAME}: {err}"))
                    .await);
            }
            hasher.update(&chunk);
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if let Some(total) = total_bytes.filter(|&t| t > 0) {
                let pct = ((downloaded.saturating_mul(100)) / total).min(99) as u8;
                let mut st = self.inner.state.write().await;
                st.progress_pct = Some(pct);
            }
        }

        if let Err(err) = part_file.flush().await {
            drop(part_file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(self
                .set_error(format!("Failed to flush {YTDLP_BIN_NAME}: {err}"))
                .await);
        }
        drop(part_file);

        let actual_hash = format!("{:x}", hasher.finalize());
        if actual_hash != expected_hash {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(self
                .set_error(format!(
                    "SHA-256 verification failed for {YTDLP_BIN_NAME}: expected {expected_hash}, got {actual_hash}"
                ))
                .await);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = tokio::fs::metadata(&part_path).await {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = tokio::fs::set_permissions(&part_path, perms).await;
            }
        }

        let version = match self.probe_bin(&part_path).await {
            Ok(v) => v,
            Err(err) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(self
                    .set_error(format!("Downloaded yt-dlp failed sanity check: {err}"))
                    .await);
            }
        };

        if let Err(err) = tokio::fs::rename(&part_path, &target_path).await {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(self
                .set_error(format!(
                    "Failed to install {} (is another download using it?): {err}",
                    target_path.display()
                ))
                .await);
        }

        let mtime = tokio::fs::metadata(&target_path)
            .await
            .ok()
            .and_then(|m| m.modified().ok());
        {
            let mut st = self.inner.state.write().await;
            st.updating = false;
            st.progress_pct = Some(100);
            st.last_error = None;
            st.cached_version = Some((target_path.clone(), mtime, version.clone()));
        }

        Ok(YtDlpUpdateResponse {
            updated: true,
            version,
            path: target_path.to_string_lossy().into_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body, extract::State, http::StatusCode, response::IntoResponse, routing::get, Router,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;
    use uuid::Uuid;

    fn temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{prefix}_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolve_priority_managed_over_bundled_over_path() {
        let root = temp_dir("x1t_ytdlp_prio");
        let managed = root.join("managed");
        let bundled = root.join("bundled");
        let path_dir = root.join("path");
        std::fs::create_dir_all(&managed).unwrap();
        std::fs::create_dir_all(&bundled).unwrap();
        std::fs::create_dir_all(&path_dir).unwrap();

        let bundled_dirs = vec![bundled.clone()];
        let path_dirs = vec![path_dir.clone()];

        // Missing everywhere
        assert!(resolve_ytdlp_in(&managed, &bundled_dirs, &path_dirs).is_none());

        // Only in PATH
        let path_bin = path_dir.join(YTDLP_BIN_NAME);
        std::fs::write(&path_bin, b"path").unwrap();
        assert_eq!(
            resolve_ytdlp_in(&managed, &bundled_dirs, &path_dirs),
            Some((path_bin.clone(), YtDlpSource::Path))
        );

        // Bundled overrides PATH
        let bundled_bin = bundled.join(YTDLP_BIN_NAME);
        std::fs::write(&bundled_bin, b"bundled").unwrap();
        assert_eq!(
            resolve_ytdlp_in(&managed, &bundled_dirs, &path_dirs),
            Some((bundled_bin.clone(), YtDlpSource::Bundled))
        );

        // Managed overrides Bundled and PATH
        let managed_bin = managed.join(YTDLP_BIN_NAME);
        std::fs::write(&managed_bin, b"managed").unwrap();
        assert_eq!(
            resolve_ytdlp_in(&managed, &bundled_dirs, &path_dirs),
            Some((managed_bin, YtDlpSource::Managed))
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_sha256sums_handles_standard_and_binary_prefix() {
        let expected = "a".repeat(64);
        let other = "b".repeat(64);
        let sums = format!("# comment\n{other}  yt-dlp_linux\n{expected}  *{YTDLP_BIN_NAME}\n");
        assert_eq!(
            parse_sha256sums(&sums, YTDLP_BIN_NAME).as_deref(),
            Some(expected.as_str())
        );
        assert!(parse_sha256sums(&sums, "missing.exe").is_none());
        assert!(
            parse_sha256sums(&format!("not-hex  {YTDLP_BIN_NAME}\n"), YTDLP_BIN_NAME).is_none()
        );
    }

    #[derive(Clone)]
    struct MockReleaseState {
        payload: Vec<u8>,
        sums_body: String,
        hits: Arc<AtomicUsize>,
        delay_ms: u64,
    }

    async fn start_mock_release_server(
        payload: Vec<u8>,
        sums_body: String,
        delay_ms: u64,
    ) -> (String, Arc<AtomicUsize>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let st = MockReleaseState {
            payload,
            sums_body,
            hits: hits.clone(),
            delay_ms,
        };
        let bin_route = format!("/{YTDLP_BIN_NAME}");
        let app = Router::new()
            .route(
                "/SHA2-256SUMS",
                get(|State(s): State<MockReleaseState>| async move { s.sums_body }),
            )
            .route(
                &bin_route,
                get(|State(s): State<MockReleaseState>| async move {
                    s.hits.fetch_add(1, Ordering::SeqCst);
                    if s.delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(s.delay_ms)).await;
                    }
                    (StatusCode::OK, Body::from(s.payload)).into_response()
                }),
            )
            .with_state(st);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://127.0.0.1:{}", addr.port()), hits)
    }

    #[tokio::test]
    async fn checksum_mismatch_rejects_download_and_cleans_part_file() {
        let root = temp_dir("x1t_ytdlp_bad_sha");
        let payload = b"corrupted-binary-payload".to_vec();
        let wrong_sum = "0".repeat(64);
        let sums = format!("{wrong_sum}  {YTDLP_BIN_NAME}\n");
        let (base_url, _hits) = start_mock_release_server(payload, sums, 0).await;

        let mgr = YtDlpManager::with_config(root.clone(), base_url);
        let err = mgr.force_update(false).await.unwrap_err();
        match err {
            YtDlpError::Failed(msg) => assert!(msg.contains("SHA-256 verification failed")),
            other => panic!("unexpected error variant: {other:?}"),
        }
        assert!(!root.join(YTDLP_BIN_NAME).exists());
        assert!(!root.join(format!("{YTDLP_BIN_NAME}.part")).exists());
        let st = mgr.status().await;
        assert!(!st.updating);
        assert!(st.last_error.as_deref().unwrap_or("").contains("SHA-256"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn force_update_returns_conflict_when_jobs_active() {
        let root = temp_dir("x1t_ytdlp_busy");
        let mgr = YtDlpManager::with_config(root.clone(), "http://127.0.0.1:1");
        let err = mgr.force_update(true).await.unwrap_err();
        assert_eq!(
            err,
            YtDlpError::Conflict(
                "Wait for active downloads to finish before updating yt-dlp".into()
            )
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn single_flight_ensure_deduplicates_concurrent_downloads() {
        let root = temp_dir("x1t_ytdlp_single_flight");
        let payload = b"MZ-simulated-yt-dlp-binary-payload".to_vec();
        let digest = format!("{:x}", Sha256::digest(&payload));
        let sums = format!("{digest}  {YTDLP_BIN_NAME}\n");
        let (base_url, hits) = start_mock_release_server(payload, sums, 120).await;

        let mgr = YtDlpManager::with_test_probe(root.clone(), base_url, "2026.11.25");
        let m1 = mgr.clone();
        let m2 = mgr.clone();
        let (r1, r2) = tokio::join!(m1.ensure_yt_dlp(), m2.ensure_yt_dlp());
        let p1 = r1.expect("first ensure_yt_dlp should succeed");
        let p2 = r2.expect("second ensure_yt_dlp should succeed");
        assert_eq!(p1, p2);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        let st = mgr.status().await;
        assert!(st.installed);
        assert_eq!(st.source, YtDlpSource::Managed);
        assert_eq!(st.version.as_deref(), Some("2026.11.25"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn concurrent_force_update_returns_conflict_and_compares_versions() {
        assert!(is_ytdlp_update_available(
            Some("2026.10.01"),
            Some("2026.11.25")
        ));
        assert!(!is_ytdlp_update_available(
            Some("2026.11.25"),
            Some("2026.11.25")
        ));
        assert!(!is_ytdlp_update_available(Some("2026.11.25"), None));
        assert!(is_ytdlp_update_available(None, Some("2026.11.25")));

        let root = temp_dir("x1t_ytdlp_concurrent");
        let mgr = YtDlpManager::with_config(root.clone(), "http://127.0.0.1:1");
        let held = mgr.inner.update_lock.lock().await;
        let err = mgr.force_update(false).await.unwrap_err();
        assert_eq!(
            err,
            YtDlpError::Conflict("yt-dlp update is already in progress".into())
        );
        drop(held);
        let _ = std::fs::remove_dir_all(&root);
    }
}
