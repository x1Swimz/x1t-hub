use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[cfg(windows)]
use std::process::Command;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Window};

const PREFS_FILE: &str = "runtime.json";
#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "X1T Hub";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppPrefs {
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub start_with_windows: bool,
    #[serde(default)]
    pub always_on_top: bool,
    #[serde(default)]
    pub start_minimized: bool,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            start_with_windows: false,
            always_on_top: false,
            start_minimized: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredPrefs {
    #[serde(default = "default_true")]
    close_to_tray: bool,
    #[serde(default)]
    always_on_top: bool,
    #[serde(default)]
    start_minimized: bool,
}

impl Default for StoredPrefs {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            always_on_top: false,
            start_minimized: false,
        }
    }
}

fn default_true() -> bool {
    true
}

fn prefs_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join(PREFS_FILE))
}

fn read_stored(path: Option<PathBuf>) -> StoredPrefs {
    let Some(path) = path else {
        return StoredPrefs::default();
    };
    match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<StoredPrefs>(&raw).unwrap_or_default(),
        Err(_) => StoredPrefs::default(),
    }
}

fn write_stored(path: Option<PathBuf>, prefs: &StoredPrefs) -> Result<(), String> {
    let path = path.ok_or_else(|| "app config directory unavailable".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("failed to create config dir: {e}"))?;
    }
    let body = serde_json::to_string(prefs).map_err(|e| format!("failed to encode prefs: {e}"))?;
    std::fs::write(&path, body).map_err(|e| format!("failed to write prefs: {e}"))
}

pub fn autostart_command() -> String {
    format!(
        "\"{}\" --minimized",
        std::env::current_exe().unwrap_or_default().display()
    )
}

#[cfg(windows)]
fn reg_command() -> Command {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new("reg");
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(windows)]
fn reg_error(output: std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if stderr.is_empty() { stdout } else { stderr };
    if detail.is_empty() {
        format!("reg.exe exited with {}", output.status)
    } else {
        detail
    }
}

#[cfg(windows)]
pub fn read_autostart() -> bool {
    match reg_command()
        .args(["query", RUN_KEY, "/v", RUN_VALUE])
        .output()
    {
        Ok(output) => output.status.success(),
        Err(_) => false,
    }
}

#[cfg(not(windows))]
pub fn read_autostart() -> bool {
    false
}

#[cfg(windows)]
pub fn write_autostart(on: bool) -> Result<(), String> {
    if on {
        let command = autostart_command();
        let output = reg_command()
            .args([
                "add",
                RUN_KEY,
                "/v",
                RUN_VALUE,
                "/t",
                "REG_SZ",
                "/d",
                command.as_str(),
                "/f",
            ])
            .output()
            .map_err(|e| format!("failed to run reg.exe: {e}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(reg_error(output))
        }
    } else {
        let output = reg_command()
            .args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
            .output()
            .map_err(|e| format!("failed to run reg.exe: {e}"))?;
        if output.status.success() || !read_autostart() {
            Ok(())
        } else {
            Err(reg_error(output))
        }
    }
}

#[cfg(not(windows))]
pub fn write_autostart(_on: bool) -> Result<(), String> {
    Ok(())
}

pub fn is_minimized_args(args: &[String]) -> bool {
    args.iter()
        .skip(1)
        .any(|arg| arg == "--minimized" || arg == "--autostart")
}

pub fn is_minimized_launch() -> bool {
    let args: Vec<String> = std::env::args().collect();
    is_minimized_args(&args)
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn toggle_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let visible = window.is_visible().unwrap_or(false);
        let minimized = window.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = window.hide();
        } else {
            show_main(app);
        }
    }
}

pub fn apply_window_prefs(app: &AppHandle) {
    let stored = read_stored(prefs_path(app));
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_always_on_top(stored.always_on_top);
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<bool> {
    let show_item = MenuItem::with_id(app, "show", "Show X1T Hub", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

    let Some(icon) = app.default_window_icon().cloned() else {
        return Ok(false);
    };

    TrayIconBuilder::new()
        .icon(icon)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main(tray.app_handle());
            }
        })
        .build(app)?;

    Ok(true)
}

pub fn handle_close(window: &Window, api: &tauri::CloseRequestApi) {
    if read_stored(prefs_path(window.app_handle())).close_to_tray {
        api.prevent_close();
        let _ = window.hide();
    }
}

fn current_prefs(app: &AppHandle) -> AppPrefs {
    let stored = read_stored(prefs_path(app));
    AppPrefs {
        close_to_tray: stored.close_to_tray,
        start_with_windows: read_autostart(),
        always_on_top: stored.always_on_top,
        start_minimized: stored.start_minimized,
    }
}

#[tauri::command]
pub fn get_app_prefs(app: AppHandle) -> AppPrefs {
    current_prefs(&app)
}

#[tauri::command]
pub fn set_close_to_tray(app: AppHandle, enabled: bool) -> AppPrefs {
    let path = prefs_path(&app);
    let mut stored = read_stored(path.clone());
    stored.close_to_tray = enabled;
    let _ = write_stored(path, &stored);
    AppPrefs {
        close_to_tray: enabled,
        start_with_windows: read_autostart(),
        always_on_top: stored.always_on_top,
        start_minimized: stored.start_minimized,
    }
}

#[tauri::command]
pub fn set_start_with_windows(app: AppHandle, enabled: bool) -> Result<AppPrefs, String> {
    write_autostart(enabled)?;
    let mut prefs = current_prefs(&app);
    prefs.start_with_windows = enabled;
    Ok(prefs)
}

#[tauri::command]
pub fn set_always_on_top(app: AppHandle, enabled: bool) -> AppPrefs {
    let path = prefs_path(&app);
    let mut stored = read_stored(path.clone());
    stored.always_on_top = enabled;
    let _ = write_stored(path, &stored);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_always_on_top(enabled);
    }
    AppPrefs {
        close_to_tray: stored.close_to_tray,
        start_with_windows: read_autostart(),
        always_on_top: enabled,
        start_minimized: stored.start_minimized,
    }
}

#[tauri::command]
pub fn set_start_minimized(app: AppHandle, enabled: bool) -> AppPrefs {
    let path = prefs_path(&app);
    let mut stored = read_stored(path.clone());
    stored.start_minimized = enabled;
    let _ = write_stored(path, &stored);
    AppPrefs {
        close_to_tray: stored.close_to_tray,
        start_with_windows: read_autostart(),
        always_on_top: stored.always_on_top,
        start_minimized: enabled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_command_quotes_exe_and_passes_minimized() {
        let command = autostart_command();
        assert!(command.starts_with('"'), "unquoted command: {command}");
        assert!(
            command.ends_with("\" --minimized"),
            "missing minimized flag: {command}"
        );
        let exe = std::env::current_exe().expect("current exe");
        let exe = exe.display().to_string();
        assert!(command.contains(exe.as_str()));
    }

    #[test]
    fn app_prefs_defaults() {
        let prefs = AppPrefs::default();
        assert!(prefs.close_to_tray);
        assert!(!prefs.start_with_windows);
        assert!(!prefs.always_on_top);
        assert!(!prefs.start_minimized);
    }

    #[test]
    fn prefs_serde_defaults_when_keys_absent() {
        let stored: StoredPrefs = serde_json::from_str("{}").expect("stored prefs");
        assert!(stored.close_to_tray);
        assert!(!stored.always_on_top);
        assert!(!stored.start_minimized);
        let prefs: AppPrefs = serde_json::from_str("{}").expect("app prefs");
        assert!(prefs.close_to_tray);
        assert!(!prefs.start_with_windows);
        assert!(!prefs.always_on_top);
        assert!(!prefs.start_minimized);
    }

    #[test]
    fn stored_prefs_round_trip() {
        let stored = StoredPrefs {
            close_to_tray: false,
            always_on_top: true,
            start_minimized: true,
        };
        let raw = serde_json::to_string(&stored).expect("encode");
        assert_eq!(
            raw,
            r#"{"close_to_tray":false,"always_on_top":true,"start_minimized":true}"#
        );
        let parsed: StoredPrefs = serde_json::from_str(&raw).expect("decode");
        assert!(!parsed.close_to_tray);
        assert!(parsed.always_on_top);
        assert!(parsed.start_minimized);
    }

    #[test]
    fn app_prefs_serde_round_trip() {
        let prefs = AppPrefs {
            close_to_tray: false,
            start_with_windows: true,
            always_on_top: true,
            start_minimized: true,
        };
        let raw = serde_json::to_string(&prefs).expect("encode");
        assert_eq!(
            raw,
            r#"{"close_to_tray":false,"start_with_windows":true,"always_on_top":true,"start_minimized":true}"#
        );
        let parsed: AppPrefs = serde_json::from_str(&raw).expect("decode");
        assert!(!parsed.close_to_tray);
        assert!(parsed.start_with_windows);
        assert!(parsed.always_on_top);
        assert!(parsed.start_minimized);
    }

    #[test]
    fn minimized_launch_flag_detection() {
        let normal = vec!["x1t-hub.exe".to_string()];
        assert!(!is_minimized_args(&normal));

        let min_flag = vec!["x1t-hub.exe".to_string(), "--minimized".to_string()];
        assert!(is_minimized_args(&min_flag));

        let auto_flag = vec!["x1t-hub.exe".to_string(), "--autostart".to_string()];
        assert!(is_minimized_args(&auto_flag));
    }
}
