use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;
use x1t_core::ud_types::HistoryItem;

const MAX_ENTRIES: usize = 200;

fn default_history_path() -> PathBuf {
    if let Some(env_path) = std::env::var_os("UD_HISTORY_FILE") {
        let p = PathBuf::from(env_path);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local)
            .join("UniversalDownloader")
            .join("history.json");
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".universal-downloader").join("history.json")
}

/// JSON-backed download history store, newest entry first.
pub struct HistoryStore {
    lock: Mutex<()>,
    override_path: Option<PathBuf>,
}

impl Default for HistoryStore {
    fn default() -> Self {
        Self::new(None)
    }
}

impl HistoryStore {
    pub fn new(override_path: Option<PathBuf>) -> Self {
        Self {
            lock: Mutex::new(()),
            override_path,
        }
    }

    fn path(&self) -> PathBuf {
        self.override_path
            .clone()
            .unwrap_or_else(default_history_path)
    }

    fn read_file(path: &Path) -> Vec<HistoryItem> {
        let Ok(data) = std::fs::read(path) else {
            return Vec::new();
        };
        serde_json::from_slice::<Vec<HistoryItem>>(&data).unwrap_or_default()
    }

    fn write_file(path: &Path, items: &[HistoryItem]) -> std::io::Result<()> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(dir)?;
        let temp = dir.join(format!(".history-{}.tmp", Uuid::new_v4().simple()));
        let payload = serde_json::to_vec_pretty(items).map_err(std::io::Error::other)?;
        if let Err(err) = std::fs::write(&temp, payload) {
            let _ = std::fs::remove_file(&temp);
            return Err(err);
        }
        if let Err(err) = std::fs::rename(&temp, path) {
            let _ = std::fs::remove_file(&temp);
            return Err(err);
        }
        Ok(())
    }

    pub fn add(&self, entry: HistoryItem) -> std::io::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.path();
        let mut items = Vec::with_capacity(MAX_ENTRIES);
        items.push(entry);
        items.extend(Self::read_file(&path));
        items.truncate(MAX_ENTRIES);
        Self::write_file(&path, &items)
    }

    pub fn list(&self) -> Vec<HistoryItem> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        Self::read_file(&self.path())
    }

    pub fn delete(&self, item_id: &str) -> std::io::Result<bool> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.path();
        let items = Self::read_file(&path);
        let original_len = items.len();
        let remaining: Vec<HistoryItem> = items.into_iter().filter(|i| i.id != item_id).collect();
        if remaining.len() == original_len {
            return Ok(false);
        }
        Self::write_file(&path, &remaining)?;
        Ok(true)
    }

    pub fn clear(&self) -> std::io::Result<usize> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.path();
        let items = Self::read_file(&path);
        let count = items.len();
        if count > 0 {
            Self::write_file(&path, &[])?;
        }
        Ok(count)
    }

    pub fn count(&self) -> usize {
        self.list().len()
    }
}
