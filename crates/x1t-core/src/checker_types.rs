use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StreamInfo {
    pub gear_name: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: Option<u32>,
    pub resolution: String,
    pub bitrate_bps: Option<u64>,
    pub bitrate_mbps: Option<f64>,
    pub bitrate_mb_per_s: Option<f64>,
    pub size_bytes: Option<u64>,
    pub size_mb: Option<f64>,
    pub url_key: Option<String>,
    pub source: String,
    pub is_browser_compatible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub urls: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Statistics {
    pub views: u64,
    pub likes: u64,
    pub comments: u64,
    pub favorites: u64,
    pub shares: u64,
    pub downloads: u64,
    pub downloads_available: bool,
    pub reposts: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Author {
    pub nickname: String,
    pub unique_id: String,
    pub verified: bool,
    pub followers: Option<u64>,
}

impl Default for Author {
    fn default() -> Self {
        Self {
            nickname: "Unknown".into(),
            unique_id: String::new(),
            verified: false,
            followers: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Information {
    pub id: String,
    pub caption: String,
    pub created_at: Option<String>,
    pub author: Author,
    pub region: String,
    pub region_name: String,
    pub region_flag: String,
    pub source: String,
    pub shadowban: String,
    pub restriction_reasons: Vec<String>,
    pub music_title: String,
    pub music_url: String,
    pub duration_seconds: Option<u64>,
}

impl Default for Information {
    fn default() -> Self {
        Self {
            id: String::new(),
            caption: String::new(),
            created_at: None,
            author: Author::default(),
            region: "Unknown".into(),
            region_name: "Unknown".into(),
            region_flag: String::new(),
            source: "Unknown".into(),
            shadowban: "Unknown".into(),
            restriction_reasons: Vec::new(),
            music_title: String::new(),
            music_url: String::new(),
            duration_seconds: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OriginalDimensions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Quality {
    pub original: OriginalDimensions,
    pub vq_score: Option<f64>,
    pub browser: Option<StreamInfo>,
    pub phone: Option<StreamInfo>,
    pub play_addr_bytevc1: Vec<StreamInfo>,
    pub tiers: Vec<StreamInfo>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Health {
    pub score: u32,
    pub grade: String,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckerResult {
    pub ok: bool,
    pub meta: BTreeMap<String, Value>,
    pub statistics: Statistics,
    pub information: Information,
    pub quality: Quality,
    pub health: Health,
    pub categories: Vec<String>,
    pub warnings: Vec<String>,
}
