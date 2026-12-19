use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::AppHandle;

use crate::fps_tools::shell_path;

const STORE_VERSION: u32 = 1;
const MAX_NAME_LEN: usize = 48;

static PROFILE_LOCK: Mutex<()> = Mutex::new(());

const VALID_ANCHORS: &[&str] = &[
    "top-left",
    "top-center",
    "top-right",
    "middle-left",
    "middle-center",
    "middle-right",
    "bottom-left",
    "bottom-center",
    "bottom-right",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OverlayConfig {
    pub pos_x: i32,
    pub pos_y: i32,
    pub anchor: String,
    pub bg: String,
    pub layout: String,
    pub font_size: i32,
    pub text_color: String,
    pub show_fps: bool,
    pub show_1pct: bool,
    pub show_01pct: bool,
    pub show_graph: bool,
    pub show_cpu: bool,
    pub show_cpu_temp: bool,
    pub show_cpu_power: bool,
    pub show_gpu: bool,
    pub show_gpu_temp: bool,
    pub show_gpu_power: bool,
    pub show_ram: bool,
    pub rtss_shm: bool,
    pub cpu_temp_source: String,
    pub hotkey_toggle: String,
    pub hotkey_quit: String,
    pub hotkey_panel: String,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            pos_x: 12,
            pos_y: 12,
            anchor: "top-left".into(),
            bg: "translucent".into(),
            layout: "single".into(),
            font_size: 15,
            text_color: "FFFFFF".into(),
            show_fps: true,
            show_1pct: true,
            show_01pct: true,
            show_graph: false,
            show_cpu: true,
            show_cpu_temp: true,
            show_cpu_power: true,
            show_gpu: true,
            show_gpu_temp: true,
            show_gpu_power: true,
            show_ram: true,
            rtss_shm: true,
            cpu_temp_source: "auto".into(),
            hotkey_toggle: "ctrl+alt+o".into(),
            hotkey_quit: "ctrl+alt+q".into(),
            hotkey_panel: "ctrl+alt+p".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OverlayProfile {
    pub id: String,
    pub name: String,
    pub updated_at: String,
    pub config: OverlayConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OverlayProfileStore {
    pub version: u32,
    pub active_profile_id: String,
    pub profiles: Vec<OverlayProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlayProfilesPayload {
    pub active_profile_id: String,
    pub profiles: Vec<OverlayProfile>,
    pub config: Value,
}

fn now_iso() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

pub fn profiles_json_path(ini_path: &Path) -> PathBuf {
    ini_path.with_file_name("overlay-profiles.json")
}

fn parse_ini_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn is_valid_anchor(val: &str) -> bool {
    VALID_ANCHORS.contains(&val)
}

fn normalize_hex_color(raw: &str) -> Option<String> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(hex.to_ascii_uppercase())
    } else {
        None
    }
}

pub fn parse_overlay_ini(text: &str) -> OverlayConfig {
    let mut cfg = OverlayConfig::default();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "pos" => {
                if let Some((x, y)) = val.split_once(',') {
                    if let (Ok(px), Ok(py)) = (x.trim().parse::<i32>(), y.trim().parse::<i32>()) {
                        cfg.pos_x = px.clamp(-4000, 4000);
                        cfg.pos_y = py.clamp(-4000, 4000);
                    }
                }
            }
            "anchor" => {
                let norm = val.to_ascii_lowercase();
                if is_valid_anchor(&norm) {
                    cfg.anchor = norm;
                }
            }
            "bg" => {
                let norm = val.to_ascii_lowercase();
                if matches!(norm.as_str(), "solid" | "translucent" | "none") {
                    cfg.bg = norm;
                }
            }
            "layout" => {
                let norm = val.to_ascii_lowercase();
                if matches!(norm.as_str(), "single" | "multiline") {
                    cfg.layout = norm;
                }
            }
            "font_size" => {
                if let Ok(n) = val.parse::<f32>() {
                    cfg.font_size = n.clamp(10.0, 40.0).round() as i32;
                }
            }
            "text_color" => {
                if let Some(hex) = normalize_hex_color(val) {
                    cfg.text_color = hex;
                }
            }
            "cpu_temp_source" => {
                let norm = val.to_ascii_lowercase();
                if matches!(norm.as_str(), "auto" | "acpi") {
                    cfg.cpu_temp_source = norm;
                }
            }
            "hotkey_toggle" if !val.is_empty() => cfg.hotkey_toggle = val.to_string(),
            "hotkey_quit" if !val.is_empty() => cfg.hotkey_quit = val.to_string(),
            "hotkey_panel" if !val.is_empty() => cfg.hotkey_panel = val.to_string(),
            "show_fps" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_fps = b;
                }
            }
            "show_1pct" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_1pct = b;
                }
            }
            "show_01pct" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_01pct = b;
                }
            }
            "show_graph" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_graph = b;
                }
            }
            "show_cpu" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_cpu = b;
                }
            }
            "show_cpu_temp" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_cpu_temp = b;
                }
            }
            "show_cpu_power" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_cpu_power = b;
                }
            }
            "show_gpu" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_gpu = b;
                }
            }
            "show_gpu_temp" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_gpu_temp = b;
                }
            }
            "show_gpu_power" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_gpu_power = b;
                }
            }
            "show_ram" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.show_ram = b;
                }
            }
            "rtss_shm" => {
                if let Some(b) = parse_ini_bool(val) {
                    cfg.rtss_shm = b;
                }
            }
            _ => {}
        }
    }
    cfg
}

pub fn format_overlay_ini(cfg: &OverlayConfig) -> String {
    format!(
        "pos={},{}\n\
         anchor={}\n\
         bg={}\n\
         layout={}\n\
         font_size={}\n\
         text_color={}\n\
         show_fps={}\n\
         show_1pct={}\n\
         show_01pct={}\n\
         show_graph={}\n\
         show_cpu={}\n\
         show_cpu_temp={}\n\
         show_cpu_power={}\n\
         show_gpu={}\n\
         show_gpu_temp={}\n\
         show_gpu_power={}\n\
         show_ram={}\n\
         rtss_shm={}\n\
         cpu_temp_source={}\n\
         hotkey_toggle={}\n\
         hotkey_quit={}\n\
         hotkey_panel={}\n",
        cfg.pos_x,
        cfg.pos_y,
        cfg.anchor,
        cfg.bg,
        cfg.layout,
        cfg.font_size,
        cfg.text_color,
        cfg.show_fps,
        cfg.show_1pct,
        cfg.show_01pct,
        cfg.show_graph,
        cfg.show_cpu,
        cfg.show_cpu_temp,
        cfg.show_cpu_power,
        cfg.show_gpu,
        cfg.show_gpu_temp,
        cfg.show_gpu_power,
        cfg.show_ram,
        cfg.rtss_shm,
        cfg.cpu_temp_source,
        cfg.hotkey_toggle,
        cfg.hotkey_quit,
        cfg.hotkey_panel,
    )
}

pub fn sanitize_overlay_config(raw: &Value) -> Result<OverlayConfig, String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "config must be a JSON object".to_string())?;
    let def = OverlayConfig::default();

    let bval = |k: &str, fb: bool| obj.get(k).and_then(Value::as_bool).unwrap_or(fb);
    let hk = |k: &str, fb: &str| {
        obj.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fb)
            .to_string()
    };

    let anchor = obj
        .get("anchor")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .filter(|s| is_valid_anchor(s))
        .unwrap_or_else(|| def.anchor.clone());
    let bg = obj
        .get("bg")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .filter(|s| matches!(s.as_str(), "solid" | "translucent" | "none"))
        .unwrap_or_else(|| def.bg.clone());
    let layout = obj
        .get("layout")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .filter(|s| matches!(s.as_str(), "single" | "multiline"))
        .unwrap_or_else(|| def.layout.clone());
    let cpu_temp_source = obj
        .get("cpu_temp_source")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .filter(|s| matches!(s.as_str(), "auto" | "acpi"))
        .unwrap_or_else(|| def.cpu_temp_source.clone());
    let text_color = obj
        .get("text_color")
        .and_then(Value::as_str)
        .and_then(normalize_hex_color)
        .unwrap_or_else(|| def.text_color.clone());

    Ok(OverlayConfig {
        pos_x: obj
            .get("pos_x")
            .and_then(Value::as_i64)
            .unwrap_or(def.pos_x as i64)
            .clamp(-4000, 4000) as i32,
        pos_y: obj
            .get("pos_y")
            .and_then(Value::as_i64)
            .unwrap_or(def.pos_y as i64)
            .clamp(-4000, 4000) as i32,
        anchor,
        bg,
        layout,
        font_size: obj
            .get("font_size")
            .and_then(Value::as_i64)
            .unwrap_or(def.font_size as i64)
            .clamp(10, 40) as i32,
        text_color,
        show_fps: bval("show_fps", def.show_fps),
        show_1pct: bval("show_1pct", def.show_1pct),
        show_01pct: bval("show_01pct", def.show_01pct),
        show_graph: bval("show_graph", def.show_graph),
        show_cpu: bval("show_cpu", def.show_cpu),
        show_cpu_temp: bval("show_cpu_temp", def.show_cpu_temp),
        show_cpu_power: bval("show_cpu_power", def.show_cpu_power),
        show_gpu: bval("show_gpu", def.show_gpu),
        show_gpu_temp: bval("show_gpu_temp", def.show_gpu_temp),
        show_gpu_power: bval("show_gpu_power", def.show_gpu_power),
        show_ram: bval("show_ram", def.show_ram),
        rtss_shm: bval("rtss_shm", def.rtss_shm),
        cpu_temp_source,
        hotkey_toggle: hk("hotkey_toggle", &def.hotkey_toggle),
        hotkey_quit: hk("hotkey_quit", &def.hotkey_quit),
        hotkey_panel: hk("hotkey_panel", &def.hotkey_panel),
    })
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create directory: {e}"))?;
        }
    }
    let ext = format!(
        "tmp_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    );
    let tmp = path.with_extension(ext);
    if let Err(err) = std::fs::write(&tmp, content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("failed to write {}: {err}", path.display()));
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("failed to finalize {}: {err}", path.display()));
    }
    Ok(())
}

pub fn config_with_ini_path(cfg: &OverlayConfig, ini_path: &Path) -> Result<Value, String> {
    let mut val = serde_json::to_value(cfg).map_err(|e| e.to_string())?;
    if let Value::Object(map) = &mut val {
        map.insert(
            "ini_path".into(),
            json!(shell_path(ini_path).to_string_lossy().into_owned()),
        );
    }
    Ok(val)
}

pub fn read_ini_config_value(ini_path: &Path) -> Result<Value, String> {
    let cfg = match std::fs::read_to_string(ini_path) {
        Ok(text) => parse_overlay_ini(&text),
        Err(_) => OverlayConfig::default(),
    };
    config_with_ini_path(&cfg, ini_path)
}

fn template_competitive_compact() -> OverlayConfig {
    OverlayConfig {
        pos_x: 12,
        pos_y: 12,
        anchor: "top-left".into(),
        bg: "translucent".into(),
        layout: "single".into(),
        font_size: 13,
        text_color: "FFFFFF".into(),
        show_fps: true,
        show_1pct: true,
        show_01pct: true,
        show_graph: false,
        show_cpu: false,
        show_cpu_temp: false,
        show_cpu_power: false,
        show_gpu: false,
        show_gpu_temp: false,
        show_gpu_power: false,
        show_ram: false,
        rtss_shm: true,
        ..OverlayConfig::default()
    }
}

fn template_full_sensor_debug() -> OverlayConfig {
    OverlayConfig {
        pos_x: 12,
        pos_y: 12,
        anchor: "top-left".into(),
        bg: "solid".into(),
        layout: "multiline".into(),
        font_size: 14,
        text_color: "FFFFFF".into(),
        show_fps: true,
        show_1pct: true,
        show_01pct: true,
        show_graph: true,
        show_cpu: true,
        show_cpu_temp: true,
        show_cpu_power: true,
        show_gpu: true,
        show_gpu_temp: true,
        show_gpu_power: true,
        show_ram: true,
        rtss_shm: true,
        ..OverlayConfig::default()
    }
}

fn save_store(store_path: &Path, store: &OverlayProfileStore) -> Result<(), String> {
    let json_text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    write_atomic(store_path, &json_text)
}

fn ensure_store_locked(ini_path: &Path) -> Result<OverlayProfileStore, String> {
    let store_path = profiles_json_path(ini_path);
    if let Ok(text) = std::fs::read_to_string(&store_path) {
        if let Ok(mut store) = serde_json::from_str::<OverlayProfileStore>(&text) {
            if !store.profiles.is_empty() {
                if !store
                    .profiles
                    .iter()
                    .any(|p| p.id == store.active_profile_id)
                {
                    store.active_profile_id = store.profiles[0].id.clone();
                    let _ = save_store(&store_path, &store);
                }
                return Ok(store);
            }
        }
    }

    let default_cfg = match std::fs::read_to_string(ini_path) {
        Ok(text) => parse_overlay_ini(&text),
        Err(_) => OverlayConfig::default(),
    };
    let ts = now_iso();
    let store = OverlayProfileStore {
        version: STORE_VERSION,
        active_profile_id: "default".into(),
        profiles: vec![
            OverlayProfile {
                id: "default".into(),
                name: "Default".into(),
                updated_at: ts.clone(),
                config: default_cfg,
            },
            OverlayProfile {
                id: "competitive-fps-compact".into(),
                name: "Competitive FPS Compact".into(),
                updated_at: ts.clone(),
                config: template_competitive_compact(),
            },
            OverlayProfile {
                id: "full-sensor-debug".into(),
                name: "Full Sensor Debug".into(),
                updated_at: ts,
                config: template_full_sensor_debug(),
            },
        ],
    };
    save_store(&store_path, &store)?;
    Ok(store)
}

fn payload_from_store(
    store: &OverlayProfileStore,
    ini_path: &Path,
) -> Result<OverlayProfilesPayload, String> {
    let active = store
        .profiles
        .iter()
        .find(|p| p.id == store.active_profile_id)
        .or_else(|| store.profiles.first())
        .ok_or_else(|| "overlay profile store is empty".to_string())?;
    Ok(OverlayProfilesPayload {
        active_profile_id: active.id.clone(),
        profiles: store.profiles.clone(),
        config: config_with_ini_path(&active.config, ini_path)?,
    })
}

fn validate_profile_name(
    raw: &str,
    profiles: &[OverlayProfile],
    ignore_id: Option<&str>,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Profile name cannot be empty.".into());
    }
    if trimmed.chars().count() > MAX_NAME_LEN {
        return Err(format!(
            "Profile name must be at most {MAX_NAME_LEN} characters."
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Profile name contains invalid control characters.".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    let dup = profiles.iter().any(|p| {
        ignore_id.map_or(true, |id| p.id != id) && p.name.trim().to_ascii_lowercase() == lower
    });
    if dup {
        return Err(format!("A profile named \"{trimmed}\" already exists."));
    }
    Ok(trimmed.to_string())
}

fn unique_profile_id(name: &str, profiles: &[OverlayProfile]) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let base = slug.trim_matches('-');
    let base = if base.is_empty() { "profile" } else { base };
    if !profiles.iter().any(|p| p.id == base) {
        return base.to_string();
    }
    for n in 2..=1000 {
        let candidate = format!("{base}-{n}");
        if !profiles.iter().any(|p| p.id == candidate) {
            return candidate;
        }
    }
    format!("profile-{}", uuid::Uuid::new_v4().simple())
}

pub fn list_profiles_at(ini_path: &Path) -> Result<OverlayProfilesPayload, String> {
    let _guard = PROFILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let store = ensure_store_locked(ini_path)?;
    payload_from_store(&store, ini_path)
}

pub fn switch_profile_at(ini_path: &Path, id: &str) -> Result<OverlayProfilesPayload, String> {
    let _guard = PROFILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = ensure_store_locked(ini_path)?;
    let target = store
        .profiles
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or_else(|| format!("Profile not found: {id}"))?;
    write_atomic(ini_path, &format_overlay_ini(&target.config))?;
    store.active_profile_id = target.id.clone();
    save_store(&profiles_json_path(ini_path), &store)?;
    payload_from_store(&store, ini_path)
}

pub fn create_profile_at(
    ini_path: &Path,
    name: &str,
    template: Option<&str>,
    base_config: Option<&Value>,
) -> Result<OverlayProfilesPayload, String> {
    let _guard = PROFILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = ensure_store_locked(ini_path)?;
    let clean_name = validate_profile_name(name, &store.profiles, None)?;

    let cfg = match template
        .unwrap_or("current")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "competitive" | "competitive-fps-compact" => template_competitive_compact(),
        "full-sensor" | "full-sensor-debug" => template_full_sensor_debug(),
        "default" => OverlayConfig::default(),
        _ => {
            if let Some(raw) = base_config {
                sanitize_overlay_config(raw)?
            } else {
                store
                    .profiles
                    .iter()
                    .find(|p| p.id == store.active_profile_id)
                    .map(|p| p.config.clone())
                    .unwrap_or_default()
            }
        }
    };

    let profile = OverlayProfile {
        id: unique_profile_id(&clean_name, &store.profiles),
        name: clean_name,
        updated_at: now_iso(),
        config: cfg.clone(),
    };
    write_atomic(ini_path, &format_overlay_ini(&cfg))?;
    store.active_profile_id = profile.id.clone();
    store.profiles.push(profile);
    save_store(&profiles_json_path(ini_path), &store)?;
    payload_from_store(&store, ini_path)
}

pub fn duplicate_profile_at(
    ini_path: &Path,
    id: &str,
    new_name: Option<&str>,
) -> Result<OverlayProfilesPayload, String> {
    let _guard = PROFILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = ensure_store_locked(ini_path)?;
    let source = store
        .profiles
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or_else(|| format!("Profile not found: {id}"))?;

    let clean_name = match new_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(custom) => validate_profile_name(custom, &store.profiles, None)?,
        None => {
            let mut candidate = format!("{} (Copy)", source.name);
            if candidate.chars().count() > MAX_NAME_LEN {
                candidate = format!(
                    "{} Copy",
                    source
                        .name
                        .chars()
                        .take(MAX_NAME_LEN - 7)
                        .collect::<String>()
                );
            }
            if validate_profile_name(&candidate, &store.profiles, None).is_ok() {
                candidate
            } else {
                let mut n = 2;
                loop {
                    let next = format!("{} (Copy {})", source.name, n);
                    let next = if next.chars().count() > MAX_NAME_LEN {
                        format!(
                            "{} ({})",
                            source
                                .name
                                .chars()
                                .take(MAX_NAME_LEN - 6)
                                .collect::<String>(),
                            n
                        )
                    } else {
                        next
                    };
                    if validate_profile_name(&next, &store.profiles, None).is_ok() {
                        break next;
                    }
                    n += 1;
                }
            }
        }
    };

    let copy = OverlayProfile {
        id: unique_profile_id(&clean_name, &store.profiles),
        name: clean_name,
        updated_at: now_iso(),
        config: source.config.clone(),
    };
    write_atomic(ini_path, &format_overlay_ini(&copy.config))?;
    store.active_profile_id = copy.id.clone();
    store.profiles.push(copy);
    save_store(&profiles_json_path(ini_path), &store)?;
    payload_from_store(&store, ini_path)
}

pub fn rename_profile_at(
    ini_path: &Path,
    id: &str,
    new_name: &str,
) -> Result<OverlayProfilesPayload, String> {
    let _guard = PROFILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = ensure_store_locked(ini_path)?;
    if !store.profiles.iter().any(|p| p.id == id) {
        return Err(format!("Profile not found: {id}"));
    }
    let clean_name = validate_profile_name(new_name, &store.profiles, Some(id))?;
    if let Some(target) = store.profiles.iter_mut().find(|p| p.id == id) {
        target.name = clean_name;
        target.updated_at = now_iso();
    }
    save_store(&profiles_json_path(ini_path), &store)?;
    payload_from_store(&store, ini_path)
}

pub fn delete_profile_at(ini_path: &Path, id: &str) -> Result<OverlayProfilesPayload, String> {
    let _guard = PROFILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = ensure_store_locked(ini_path)?;
    if store.profiles.len() <= 1 {
        return Err("Cannot delete the last remaining overlay profile.".into());
    }
    let Some(pos) = store.profiles.iter().position(|p| p.id == id) else {
        return Err(format!("Profile not found: {id}"));
    };
    let was_active = store.active_profile_id == id;
    store.profiles.remove(pos);
    if was_active {
        let next_active = store.profiles[0].clone();
        store.active_profile_id = next_active.id.clone();
        write_atomic(ini_path, &format_overlay_ini(&next_active.config))?;
    }
    save_store(&profiles_json_path(ini_path), &store)?;
    payload_from_store(&store, ini_path)
}

pub fn save_active_config_at(ini_path: &Path, raw_cfg: &Value) -> Result<Value, String> {
    let _guard = PROFILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = sanitize_overlay_config(raw_cfg)?;
    write_atomic(ini_path, &format_overlay_ini(&cfg))?;

    let mut store = ensure_store_locked(ini_path)?;
    let ts = now_iso();
    if let Some(active) = store
        .profiles
        .iter_mut()
        .find(|p| p.id == store.active_profile_id)
    {
        active.config = cfg.clone();
        active.updated_at = ts;
    } else if let Some(first) = store.profiles.first_mut() {
        first.config = cfg.clone();
        first.updated_at = ts;
        store.active_profile_id = first.id.clone();
    }
    save_store(&profiles_json_path(ini_path), &store)?;
    config_with_ini_path(&cfg, ini_path)
}

#[tauri::command]
pub fn overlay_list_profiles(app: AppHandle) -> Result<OverlayProfilesPayload, String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        return Err("X1T Overlay is only supported on Windows.".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let path = crate::commands::overlay_ini_path(&app)?;
        list_profiles_at(&path)
    }
}

#[tauri::command]
pub fn overlay_switch_profile(
    app: AppHandle,
    id: String,
) -> Result<OverlayProfilesPayload, String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, id);
        return Err("X1T Overlay is only supported on Windows.".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let path = crate::commands::overlay_ini_path(&app)?;
        switch_profile_at(&path, &id)
    }
}

#[tauri::command]
pub fn overlay_create_profile(
    app: AppHandle,
    name: String,
    template: Option<String>,
    base_config: Option<Value>,
) -> Result<OverlayProfilesPayload, String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, name, template, base_config);
        return Err("X1T Overlay is only supported on Windows.".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let path = crate::commands::overlay_ini_path(&app)?;
        create_profile_at(&path, &name, template.as_deref(), base_config.as_ref())
    }
}

#[tauri::command]
pub fn overlay_duplicate_profile(
    app: AppHandle,
    id: String,
    new_name: Option<String>,
) -> Result<OverlayProfilesPayload, String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, id, new_name);
        return Err("X1T Overlay is only supported on Windows.".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let path = crate::commands::overlay_ini_path(&app)?;
        duplicate_profile_at(&path, &id, new_name.as_deref())
    }
}

#[tauri::command]
pub fn overlay_rename_profile(
    app: AppHandle,
    id: String,
    new_name: String,
) -> Result<OverlayProfilesPayload, String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, id, new_name);
        return Err("X1T Overlay is only supported on Windows.".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let path = crate::commands::overlay_ini_path(&app)?;
        rename_profile_at(&path, &id, &new_name)
    }
}

#[tauri::command]
pub fn overlay_delete_profile(
    app: AppHandle,
    id: String,
) -> Result<OverlayProfilesPayload, String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, id);
        return Err("X1T Overlay is only supported on Windows.".into());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let path = crate::commands::overlay_ini_path(&app)?;
        delete_profile_at(&path, &id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "x1t-overlay-prof-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn ini(&self) -> PathBuf {
            self.0.join("x1t-overlay.ini")
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn auto_migrates_legacy_ini_preserving_negative_offsets_and_fields() {
        let dir = TempDirGuard::new();
        let ini_path = dir.ini();
        let legacy = "\
pos=-24,-12
anchor=bottom-right
bg=solid
layout=multiline
font_size=22
text_color=#ff5a70
show_fps=true
show_1pct=false
show_01pct=false
show_graph=true
show_cpu=true
show_cpu_temp=false
show_cpu_power=false
show_gpu=true
show_gpu_temp=true
show_gpu_power=false
show_ram=false
rtss_shm=false
cpu_temp_source=acpi
hotkey_toggle=f9
hotkey_quit=f10
hotkey_panel=f11
";
        std::fs::write(&ini_path, legacy).unwrap();

        let payload = list_profiles_at(&ini_path).unwrap();
        assert_eq!(payload.active_profile_id, "default");
        assert!(payload.profiles.len() >= 3);

        let default_prof = payload
            .profiles
            .iter()
            .find(|p| p.id == "default")
            .expect("Default profile");
        assert_eq!(default_prof.name, "Default");
        assert_eq!(default_prof.config.pos_x, -24);
        assert_eq!(default_prof.config.pos_y, -12);
        assert_eq!(default_prof.config.anchor, "bottom-right");
        assert_eq!(default_prof.config.bg, "solid");
        assert_eq!(default_prof.config.layout, "multiline");
        assert_eq!(default_prof.config.font_size, 22);
        assert_eq!(default_prof.config.text_color, "FF5A70");
        assert!(!default_prof.config.show_1pct);
        assert!(default_prof.config.show_graph);
        assert!(!default_prof.config.show_ram);
        assert!(!default_prof.config.rtss_shm);
        assert_eq!(default_prof.config.cpu_temp_source, "acpi");
        assert_eq!(default_prof.config.hotkey_toggle, "f9");
        assert!(profiles_json_path(&ini_path).exists());
    }

    #[test]
    fn create_duplicate_rename_switch_and_delete_update_ini() {
        let dir = TempDirGuard::new();
        let ini_path = dir.ini();

        let initial = list_profiles_at(&ini_path).unwrap();
        assert_eq!(initial.active_profile_id, "default");

        let switched = switch_profile_at(&ini_path, "competitive-fps-compact").unwrap();
        assert_eq!(switched.active_profile_id, "competitive-fps-compact");
        let ini_after_switch = parse_overlay_ini(&std::fs::read_to_string(&ini_path).unwrap());
        assert_eq!(ini_after_switch.font_size, 13);
        assert!(!ini_after_switch.show_cpu);

        let created =
            create_profile_at(&ini_path, "Valorant Minimal", Some("competitive"), None).unwrap();
        let val_id = created.active_profile_id.clone();
        assert!(created
            .profiles
            .iter()
            .any(|p| p.id == val_id && p.name == "Valorant Minimal"));

        let dup = duplicate_profile_at(&ini_path, &val_id, None).unwrap();
        let dup_id = dup.active_profile_id.clone();
        assert!(dup
            .profiles
            .iter()
            .any(|p| p.id == dup_id && p.name == "Valorant Minimal (Copy)"));

        let renamed = rename_profile_at(&ini_path, &dup_id, "CS2 Compact").unwrap();
        assert!(renamed
            .profiles
            .iter()
            .any(|p| p.id == dup_id && p.name == "CS2 Compact"));
        assert!(rename_profile_at(&ini_path, &dup_id, "   ").is_err());
        assert!(rename_profile_at(&ini_path, &dup_id, "valorant minimal").is_err());

        let after_del = delete_profile_at(&ini_path, &dup_id).unwrap();
        assert!(!after_del.profiles.iter().any(|p| p.id == dup_id));
        assert_eq!(after_del.active_profile_id, "default");
        let ini_after_del = parse_overlay_ini(&std::fs::read_to_string(&ini_path).unwrap());
        assert_eq!(ini_after_del.font_size, 15);
    }

    #[test]
    fn rejects_deleting_last_remaining_profile() {
        let dir = TempDirGuard::new();
        let ini_path = dir.ini();

        let mut payload = list_profiles_at(&ini_path).unwrap();
        while payload.profiles.len() > 1 {
            let last_id = payload.profiles.last().unwrap().id.clone();
            payload = delete_profile_at(&ini_path, &last_id).unwrap();
        }
        assert_eq!(payload.profiles.len(), 1);
        let final_id = payload.profiles[0].id.clone();
        assert!(delete_profile_at(&ini_path, &final_id).is_err());
    }

    #[test]
    fn save_active_config_updates_both_ini_and_active_profile() {
        let dir = TempDirGuard::new();
        let ini_path = dir.ini();
        let _ = list_profiles_at(&ini_path).unwrap();

        let mut raw = serde_json::to_value(OverlayConfig::default()).unwrap();
        raw["pos_x"] = json!(-18);
        raw["pos_y"] = json!(-6);
        raw["text_color"] = json!("#4ade80");
        raw["show_graph"] = json!(true);

        let saved = save_active_config_at(&ini_path, &raw).unwrap();
        assert_eq!(saved["pos_x"], -18);
        assert_eq!(saved["pos_y"], -6);
        assert_eq!(saved["text_color"], "4ADE80");

        let disk_ini = parse_overlay_ini(&std::fs::read_to_string(&ini_path).unwrap());
        assert_eq!(disk_ini.pos_x, -18);
        assert!(disk_ini.show_graph);

        let reloaded = list_profiles_at(&ini_path).unwrap();
        let active = reloaded
            .profiles
            .iter()
            .find(|p| p.id == reloaded.active_profile_id)
            .unwrap();
        assert_eq!(active.config.pos_x, -18);
        assert_eq!(active.config.text_color, "4ADE80");
    }
}
