use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::{Result, X1tError};
use crate::settings::app_data_dir;

pub const MAX_HISTORY: usize = 200;

static HISTORY_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobRecord {
    pub job_id: String,
    pub timestamp: String,
    pub src: String,
    pub output: String,
    pub backup: Option<String>,
    pub timescale: u32,
    pub strategy: String,
    pub platform_profile: String,
    #[serde(default)]
    pub rolled_back: bool,
}

pub fn default_history_path() -> PathBuf {
    app_data_dir().join("job_history.json")
}

pub fn read_history_file(path: &Path) -> Vec<JobRecord> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(&text) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| serde_json::from_value::<JobRecord>(v).ok())
        .collect()
}

pub fn write_history_file(path: &Path, records: &[JobRecord]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(records)?;
    let tmp = path.with_extension(format!(
        "tmp_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    if let Err(err) = fs::write(&tmp, body) {
        let _ = fs::remove_file(&tmp);
        return Err(X1tError::Io(err));
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(X1tError::Io(err));
    }
    Ok(())
}

pub fn load_history(history_path: Option<&Path>, limit: usize) -> Vec<JobRecord> {
    let _guard = HISTORY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = history_path
        .map(PathBuf::from)
        .unwrap_or_else(default_history_path);
    let mut records = read_history_file(&path);
    records.truncate(limit);
    records
}

pub fn record_job(
    src: &Path,
    output: &Path,
    backup: Option<&Path>,
    timescale: u32,
    strategy: &str,
    platform_profile: &str,
    history_path: Option<&Path>,
) -> Option<JobRecord> {
    let _guard = HISTORY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = history_path
        .map(PathBuf::from)
        .unwrap_or_else(default_history_path);
    let record = JobRecord {
        job_id: uuid::Uuid::new_v4().simple().to_string(),
        timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        src: src.to_string_lossy().into_owned(),
        output: output.to_string_lossy().into_owned(),
        backup: backup.map(|p| p.to_string_lossy().into_owned()),
        timescale,
        strategy: strategy.to_string(),
        platform_profile: platform_profile.to_string(),
        rolled_back: false,
    };

    let mut records = read_history_file(&path);
    records.insert(0, record.clone());
    records.truncate(MAX_HISTORY);
    if write_history_file(&path, &records).is_err() {
        return None;
    }
    Some(record)
}

pub fn mark_rolled_back(job_id: &str, history_path: Option<&Path>) -> Result<JobRecord> {
    let _guard = HISTORY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = history_path
        .map(PathBuf::from)
        .unwrap_or_else(default_history_path);
    let mut records = read_history_file(&path);
    let Some(pos) = records.iter().position(|r| r.job_id == job_id) else {
        return Err(X1tError::FileOrPatch(format!("Job not found: {job_id}")));
    };
    records[pos].rolled_back = true;
    let updated = records[pos].clone();
    let _ = write_history_file(&path, &records);
    Ok(updated)
}

/// Replace staged preflight source path in `job_history.json` with the user's original source path.
pub fn replace_history_source(staged: &Path, original_src: &Path, history_path: Option<&Path>) {
    let _guard = HISTORY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = history_path
        .map(PathBuf::from)
        .unwrap_or_else(default_history_path);
    let staged_str = staged.to_string_lossy().into_owned();
    let orig_str = original_src.to_string_lossy().into_owned();
    let mut records = read_history_file(&path);
    let mut changed = false;
    for rec in &mut records {
        if rec.src == staged_str {
            rec.src = orig_str.clone();
            changed = true;
        }
    }
    if changed {
        let _ = write_history_file(&path, &records);
    }
}
