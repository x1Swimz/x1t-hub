use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Result, X1tError};
use crate::fps_types::{DEFAULT_PROFILE_ID, VALID_PROFILES};

pub const APP_DIR_NAME: &str = "FPSPatcherStudio";
pub const DEFAULT_THEME_PRESET: &str = "Crimson Gamer";
pub const MAX_BXD_PADDING_BYTES: u64 = 512 * 1024 * 1024;
pub const BITRATE_TARGET_MBPS: u32 = 16;
pub const BITRATE_TARGET_MBPS_MIN: u32 = 1;
pub const BITRATE_TARGET_MBPS_MAX: u32 = 24;

const THEME_PRESETS: &[&str] = &[
    "Crimson Gamer",
    "Graphite",
    "Midnight Violet",
    "Emerald Terminal",
    "Obsidian",
    "Amber Warm",
    "Light",
];
const BACKDROP_MODES: &[&str] = &["Acrylic", "Mica", "Aero", "Solid"];
const FONT_SIZES: &[&str] = &["S", "M", "L"];
const RADIUS_STYLES: &[&str] = &["Sharp", "Normal", "Round"];
const LAYOUT_DENSITIES: &[&str] = &["Compact", "Comfortable"];
const NOTIFY_MODES: &[&str] = &["none", "sound", "toast"];
const LANGUAGES: &[&str] = &["en", "th"];

/// Persistent user settings stored in `%APPDATA%\FPSPatcherStudio\settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FpsSettings {
    pub ffmpeg_dir: String,
    pub output_dir: String,
    pub last_preset: String,
    pub custom_timescale: u32,
    pub strategy: String,
    pub appearance: String,
    pub overwrite: bool,
    pub auto_rename: bool,
    pub v4_strict_lossless: bool,
    pub v4_preserve_video: bool,
    pub v4_preserve_audio: bool,
    pub v4_sync_mvhd: bool,
    pub v4_export_report: bool,
    pub v4_dry_run: bool,
    pub glass: bool,
    pub window_alpha: f64,

    pub bxd_padding_bytes: u64,
    pub bxd_max_tail_ms: u32,
    pub mask_diagnostic_paths: bool,

    pub theme_preset: String,
    pub custom_accent: String,
    pub tint_strength: i32,
    pub glass_mode: String,
    pub ui_scale: i32,
    pub font_size: String,
    pub radius_style: String,
    pub layout_density: String,
    pub reduce_motion: bool,
    pub qt_v090_migrated: bool,

    pub filename_template: String,
    pub use_filename_template: bool,
    pub open_when_done: bool,
    pub preserve_mtime: bool,

    pub verify_after: bool,
    pub backup_original: bool,
    pub stop_on_error: bool,
    pub auto_normalize_audio: bool,
    pub auto_cap_bitrate: bool,
    pub auto_fix_vfr: bool,
    pub auto_fix_codec: bool,
    pub auto_cap_resolution: bool,
    pub bitrate_target_mbps: u32,
    pub check_updates_on_start: bool,
    pub updates_default_migrated: bool,
    pub zilem_default_migrated: bool,
    pub preset_cleanup_migrated: bool,

    pub check_ffmpeg_on_start: bool,
    pub show_ffmpeg_output: bool,
    pub extra_ffmpeg_args: String,

    pub preview_player: bool,
    pub console_font_size: i32,
    pub max_log_lines: i32,
    pub log_timestamps: bool,
    pub log_autoscroll: bool,
    pub log_to_file: bool,

    pub remember_geometry: bool,
    pub geometry: String,
    pub always_on_top: bool,
    pub tray_enabled: bool,
    pub start_with_windows: bool,
    pub confirm_cancel: bool,
    pub confirm_overwrite: bool,
    pub notify_done: String,
    pub language: String,
    pub skipped_update_version: String,

    pub watch_folder_enabled: bool,
    pub watch_folder: String,
    #[serde(default)]
    pub watch_workflow_preset: String,
    pub explorer_menu: bool,
    pub fix_color_tag: bool,
    pub scrub_metadata: bool,

    pub platform_profile: String,
    pub export_platforms: Vec<String>,
}

impl Default for FpsSettings {
    fn default() -> Self {
        Self {
            ffmpeg_dir: String::new(),
            output_dir: String::new(),
            last_preset: "60 FPS".into(),
            custom_timescale: 90000,
            strategy: "zilem".into(),
            appearance: "dark".into(),
            overwrite: false,
            auto_rename: true,
            v4_strict_lossless: true,
            v4_preserve_video: true,
            v4_preserve_audio: true,
            v4_sync_mvhd: false,
            v4_export_report: false,
            v4_dry_run: false,
            glass: true,
            window_alpha: 1.0,
            bxd_padding_bytes: 0,
            bxd_max_tail_ms: 50,
            mask_diagnostic_paths: true,
            theme_preset: DEFAULT_THEME_PRESET.into(),
            custom_accent: String::new(),
            tint_strength: 80,
            glass_mode: "Solid".into(),
            ui_scale: 100,
            font_size: "M".into(),
            radius_style: "Normal".into(),
            layout_density: "Comfortable".into(),
            reduce_motion: false,
            qt_v090_migrated: true,
            filename_template: "{name}_{fps}fps".into(),
            use_filename_template: false,
            open_when_done: false,
            preserve_mtime: true,
            verify_after: true,
            backup_original: true,
            stop_on_error: false,
            auto_normalize_audio: false,
            auto_cap_bitrate: false,
            auto_fix_vfr: false,
            auto_fix_codec: false,
            auto_cap_resolution: false,
            bitrate_target_mbps: BITRATE_TARGET_MBPS,
            check_updates_on_start: true,
            updates_default_migrated: false,
            zilem_default_migrated: false,
            preset_cleanup_migrated: false,
            check_ffmpeg_on_start: true,
            show_ffmpeg_output: false,
            extra_ffmpeg_args: String::new(),
            preview_player: false,
            console_font_size: 12,
            max_log_lines: 2000,
            log_timestamps: true,
            log_autoscroll: true,
            log_to_file: true,
            remember_geometry: true,
            geometry: String::new(),
            always_on_top: false,
            tray_enabled: true,
            start_with_windows: false,
            confirm_cancel: true,
            confirm_overwrite: true,
            notify_done: "none".into(),
            language: "en".into(),
            skipped_update_version: String::new(),
            watch_folder_enabled: false,
            watch_folder: String::new(),
            watch_workflow_preset: String::new(),
            explorer_menu: false,
            fix_color_tag: false,
            scrub_metadata: false,
            platform_profile: DEFAULT_PROFILE_ID.into(),
            export_platforms: Vec::new(),
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(home_dir);

    #[cfg(target_os = "macos")]
    let base = home_dir().join("Library").join("Application Support");

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));

    let dir = base.join(APP_DIR_NAME);
    let _ = fs::create_dir_all(&dir);
    dir
}

fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn migrate_strategy_name(name: &str) -> (String, Option<String>) {
    match name {
        "zilem" | "zilem-v3" | "zilem-mobile" | "x1t-haze" | "x1t-bxd" | "bxd-pc"
        | "bxd-mobile" | "bxd-hybrid" | "bxd-clean" | "tiktok-ts" | "tiktok-ts-1080"
        | "tiktok-ts-remux" => (name.to_string(), None),
        "zilem-compact" => ("zilem".to_string(), None),
        "haze" => ("x1t-haze".to_string(), None),
        "x1t-zilem" | "x1t-zilem-v3" | "x1t-zilem-mobile" => {
            (name.strip_prefix("x1t-").unwrap_or(name).to_string(), None)
        }
        "x1t-pc" | "x1t-mobile" | "x1t-hybrid" | "x1t-clean" => {
            (name.replacen("x1t-", "bxd-", 1), None)
        }
        "bxd-bypass" | "bxd-experimental" | "x1t-bypass" | "x1t-experimental" => {
            ("bxd-pc".to_string(), Some(name.to_string()))
        }
        "direct-atom" | "v4-forensic" | "ffmpeg-copy" | "timescale" | "timescale+movie" => {
            ("bxd-clean".to_string(), Some(name.to_string()))
        }
        _ => ("zilem".to_string(), Some(name.to_string())),
    }
}

fn is_truthy_migration_flag(raw: Option<&Value>) -> bool {
    match raw {
        Some(Value::Bool(true)) => true,
        Some(Value::Bool(false)) | None => false,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes"),
        _ => false,
    }
}

impl FpsSettings {
    pub fn default_path() -> PathBuf {
        app_data_dir().join("settings.json")
    }

    pub fn target_timescale(&self) -> u32 {
        match self.last_preset.as_str() {
            "60 FPS" => 60000,
            "120 FPS" => 120000,
            _ => self.custom_timescale.max(1),
        }
    }

    pub fn load(path: Option<&Path>) -> Self {
        let target = path.map(PathBuf::from).unwrap_or_else(Self::default_path);
        let text = match fs::read_to_string(&target) {
            Ok(s) => s,
            Err(_) => return Self::default(),
        };
        let raw: Value = match serde_json::from_str::<Value>(&text) {
            Ok(v) if v.is_object() => v,
            _ => return Self::default(),
        };

        let needs_qt_migration = !is_truthy_migration_flag(raw.get("qt_v090_migrated"));
        let needs_zilem_migration = !is_truthy_migration_flag(raw.get("zilem_default_migrated"));
        let needs_preset_migration = !is_truthy_migration_flag(raw.get("preset_cleanup_migrated"));

        let mut instance: Self = serde_json::from_value(raw.clone()).unwrap_or_default();

        if needs_qt_migration {
            let old_alpha = raw
                .get("window_alpha")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let old_theme = raw
                .get("theme_preset")
                .and_then(Value::as_str)
                .unwrap_or("Obsidian");
            if old_theme == "Obsidian" || old_alpha < 1.0 {
                instance.theme_preset = DEFAULT_THEME_PRESET.to_string();
            }
            instance.window_alpha = 1.0;
            instance.qt_v090_migrated = true;
        }

        instance.clamp();
        if needs_qt_migration || needs_zilem_migration || needs_preset_migration {
            let _ = instance.save(Some(&target));
        }
        instance
    }

    pub fn clamp(&mut self) {
        let (new_strat, _) = migrate_strategy_name(&self.strategy);
        self.strategy = new_strat;

        if !self.zilem_default_migrated {
            if self.strategy == "tiktok-ts-remux" {
                self.strategy = "zilem".to_string();
            }
            self.zilem_default_migrated = true;
        }

        if !self.preset_cleanup_migrated {
            if matches!(
                self.strategy.as_str(),
                "zilem" | "tiktok-ts" | "tiktok-ts-1080"
            ) {
                self.strategy = "x1t-haze".to_string();
            }
            self.preset_cleanup_migrated = true;
        }

        if !THEME_PRESETS.contains(&self.theme_preset.as_str()) {
            self.theme_preset = DEFAULT_THEME_PRESET.to_string();
        }
        if !BACKDROP_MODES.contains(&self.glass_mode.as_str()) {
            self.glass_mode = "Acrylic".to_string();
        }
        if !FONT_SIZES.contains(&self.font_size.as_str()) {
            self.font_size = "M".to_string();
        }
        if !RADIUS_STYLES.contains(&self.radius_style.as_str()) {
            self.radius_style = "Normal".to_string();
        }
        if !LAYOUT_DENSITIES.contains(&self.layout_density.as_str()) {
            self.layout_density = "Comfortable".to_string();
        }
        if !NOTIFY_MODES.contains(&self.notify_done.as_str()) {
            self.notify_done = "none".to_string();
        }
        if !LANGUAGES.contains(&self.language.as_str()) {
            self.language = "en".to_string();
        }
        if !VALID_PROFILES.contains(&self.platform_profile.as_str()) {
            self.platform_profile = DEFAULT_PROFILE_ID.to_string();
        }

        let mut seen = HashSet::new();
        self.export_platforms.retain(|pid| {
            pid != DEFAULT_PROFILE_ID
                && VALID_PROFILES.contains(&pid.as_str())
                && seen.insert(pid.clone())
        });

        self.tint_strength = self.tint_strength.clamp(0, 100);
        self.window_alpha = self.window_alpha.clamp(0.85, 1.0);
        self.ui_scale = self.ui_scale.clamp(50, 200);
        self.console_font_size = self.console_font_size.clamp(8, 24);
        self.max_log_lines = self.max_log_lines.clamp(100, 20000);
        self.bxd_padding_bytes = self.bxd_padding_bytes.min(MAX_BXD_PADDING_BYTES);
        self.bxd_max_tail_ms = self.bxd_max_tail_ms.min(5000);
        self.bitrate_target_mbps = self
            .bitrate_target_mbps
            .clamp(BITRATE_TARGET_MBPS_MIN, BITRATE_TARGET_MBPS_MAX);

        if self.filename_template.is_empty() {
            self.filename_template = "{name}_{fps}fps".to_string();
        }
        self.watch_folder = self.watch_folder.trim().to_string();
        self.watch_workflow_preset = self.watch_workflow_preset.trim().to_string();

        if !self.updates_default_migrated {
            self.check_updates_on_start = true;
            self.updates_default_migrated = true;
        }
    }

    pub fn save(&mut self, path: Option<&Path>) -> Result<()> {
        self.clamp();
        let target = path.map(PathBuf::from).unwrap_or_else(Self::default_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(self)?;
        let tmp = target.with_extension(format!(
            "tmp_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        if let Err(err) = fs::write(&tmp, body) {
            let _ = fs::remove_file(&tmp);
            return Err(X1tError::Io(err));
        }
        if let Err(err) = fs::rename(&tmp, &target) {
            let _ = fs::remove_file(&tmp);
            return Err(X1tError::Io(err));
        }
        Ok(())
    }

    /// Merge known keys from a JSON object patch (used by `x1t-cli fps-settings set <json>`).
    pub fn apply_json_patch(&mut self, patch: &serde_json::Map<String, Value>) -> Result<()> {
        let mut current = serde_json::to_value(&*self)?;
        let Some(obj) = current.as_object_mut() else {
            return Err(X1tError::FileOrPatch(
                "settings serialization did not produce an object".into(),
            ));
        };
        for (k, v) in patch {
            if obj.contains_key(k) {
                obj.insert(k.clone(), v.clone());
            }
        }
        let updated: Self = serde_json::from_value(current)?;
        *self = updated;
        self.clamp();
        Ok(())
    }
}
