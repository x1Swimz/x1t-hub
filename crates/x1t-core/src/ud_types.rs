use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DownloadFormat {
    Mp3,
    #[default]
    Mp4,
    M4a,
    Opus,
    Images,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InfoRequest {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewRequest {
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueueAddRequest {
    pub urls: Option<Vec<String>>,
    pub url: Option<String>,
    #[serde(default)]
    pub format: DownloadFormat,
    #[serde(default = "default_quality")]
    pub quality: String,
    pub title: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub preset: Option<String>,
    #[serde(default)]
    pub social_bypass: bool,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub search_query: Option<String>,
    pub playlist_title: Option<String>,
    pub track_number: Option<u32>,
    #[serde(default = "default_true")]
    pub save_in_subfolder: bool,
    pub thumbnail: Option<String>,
}

fn default_quality() -> String {
    "1080".into()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormatOption {
    pub format_id: String,
    pub ext: String,
    pub resolution: Option<String>,
    pub filesize: Option<u64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PreviewEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub url: String,
    pub title: String,
    pub duration: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    pub thumbnail: Option<String>,
    pub platform: Option<String>,
    pub media_type: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub search_query: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MediaInfo {
    pub title: String,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    pub uploader: Option<String>,
    pub platform: Option<String>,
    pub formats: Vec<FormatOption>,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub entries: Vec<PreviewEntry>,
    pub media_type: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub search_query: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QueueItem {
    pub id: String,
    pub url: String,
    pub format: DownloadFormat,
    pub quality: String,
    pub title: Option<String>,
    pub platform: Option<String>,
    pub status: String, // "queued" | "downloading" | "paused" | "completed" | "error"
    pub progress: f64,
    pub speed: Option<f64>,
    #[serde(default)]
    pub speed_bps: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    pub filename: Option<String>,
    pub error: Option<String>,
    pub error_code: Option<String>,
    pub retry_count: Option<u32>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub preset: Option<String>,
    pub social_bypass: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryItem {
    pub id: String,
    pub url: String,
    pub title: String,
    pub format: DownloadFormat,
    pub quality: String,
    pub label: String,
    pub platform: Option<String>,
    pub filename: Option<String>,
    #[serde(rename = "completedAt")]
    pub completed_at: u64,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub preset: Option<String>,
    pub social_bypass: Option<bool>,
    pub status: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UdSettings {
    pub max_concurrent: u8,
    pub save_folder: String,
    pub cookies_from_browser: String,
    pub cookies_file: String,
    pub audio_filename_template: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SettingsSyncRequest {
    pub max_concurrent: Option<u8>,
    pub save_folder: Option<String>,
    pub cookies_from_browser: Option<String>,
    pub cookies_file: Option<String>,
    pub audio_filename_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractorStatus {
    pub active_version: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlatformHealthResult {
    pub platform: String,
    pub url: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}
