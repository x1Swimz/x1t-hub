use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Runtime {
    pub port: Option<u16>,
    pub server: Option<x1t_ud::UdServerHandle>,
    pub quitting: bool,
}

pub struct AppState {
    pub token: String,
    pub runtime: Mutex<Runtime>,
}

pub fn resolve_asset_standalone(app: Option<&AppHandle>, rel: &str) -> Option<PathBuf> {
    if let Some(app) = app {
        if let Ok(dir) = app.path().resource_dir() {
            for base in [dir.join("sidecars"), dir] {
                let candidate = base.join(rel);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for base in [dir.join("sidecars"), dir.to_path_buf()] {
                let candidate = base.join(rel);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    for rel_base in ["../sidecars", "../../sidecars"] {
        let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(rel_base)
            .join(rel);
        if dev.exists() {
            return Some(dev);
        }
    }
    None
}

pub fn resolve_asset(app: &AppHandle, rel: &str) -> Option<PathBuf> {
    resolve_asset_standalone(Some(app), rel)
}

pub fn configure_sidecar_env(app: Option<&AppHandle>) {
    let ff_name = if cfg!(windows) {
        "bin/ffmpeg.exe"
    } else {
        "bin/ffmpeg"
    };
    if std::env::var_os("FFMPEG_PATH")
        .filter(|v| !v.is_empty())
        .is_none()
    {
        if let Some(ffmpeg) = resolve_asset_standalone(app, ff_name) {
            std::env::set_var("FFMPEG_PATH", &ffmpeg);
        }
    }
    if let Some(bin_dir) = resolve_asset_standalone(app, "bin") {
        let existing = std::env::var_os("PATH").unwrap_or_default();
        let mut paths: Vec<PathBuf> = std::env::split_paths(&existing).collect();
        if !paths.iter().any(|p| p == &bin_dir) {
            paths.insert(0, bin_dir);
            if let Ok(joined) = std::env::join_paths(paths) {
                std::env::set_var("PATH", joined);
            }
        }
    }
}

pub fn default_frontend_origins() -> Vec<String> {
    vec![
        "http://tauri.localhost".into(),
        "https://tauri.localhost".into(),
        "tauri://localhost".into(),
        "http://localhost:3000".into(),
        "http://127.0.0.1:3000".into(),
    ]
}

fn block_on_any<F: std::future::Future>(fut: F) -> F::Output {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        tokio::task::block_in_place(|| handle.block_on(fut))
    } else {
        tauri::async_runtime::block_on(fut)
    }
}

pub fn start_backend(app: &AppHandle, state: &AppState) -> Result<u16, String> {
    {
        let runtime = state.runtime.lock().unwrap_or_else(|e| e.into_inner());
        if runtime.quitting {
            return Err("quitting".into());
        }
    }

    configure_sidecar_env(Some(app));

    let handle = block_on_any(x1t_ud::start_server(
        state.token.clone(),
        default_frontend_origins(),
    ))
    .map_err(|e| format!("failed to start in-process x1t-ud server: {e}"))?;

    let yt_dlp = handle.yt_dlp().clone();
    if !yt_dlp.is_installed() {
        tauri::async_runtime::spawn(async move {
            let _ = yt_dlp.ensure_yt_dlp().await;
        });
    }

    let port = handle.port();
    let cancelled_handle = {
        let mut runtime = state.runtime.lock().unwrap_or_else(|e| e.into_inner());
        if runtime.quitting {
            Some(handle)
        } else {
            runtime.port = Some(port);
            runtime.server = Some(handle);
            None
        }
    };

    if let Some(handle) = cancelled_handle {
        block_on_any(handle.shutdown());
        return Err("quitting".into());
    }

    Ok(port)
}

pub fn health_payload(body: &Value) -> bool {
    body.get("status").and_then(Value::as_str) == Some("ok")
}

pub fn shutdown(app: &AppHandle) {
    let state = app.state::<AppState>();
    let handle = {
        let mut runtime = state.runtime.lock().unwrap_or_else(|e| e.into_inner());
        runtime.quitting = true;
        runtime.port = None;
        runtime.server.take()
    };
    if let Some(handle) = handle {
        block_on_any(handle.shutdown());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn accepts_only_the_backend_health_payload() {
        assert!(health_payload(&json!({ "status": "ok" })));
        assert!(!health_payload(&json!({ "status": "degraded" })));
        assert!(!health_payload(&json!({ "ok": true })));
        assert!(!health_payload(&Value::Null));
    }

    #[test]
    fn in_process_ud_server_binds_ephemeral_port_and_shuts_down() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.block_on(async {
            let handle = x1t_ud::start_server_with_options(
                0,
                "test-token".into(),
                default_frontend_origins(),
                None,
                None,
            )
            .await
            .expect("start_server");
            let port = handle.port();
            assert_ne!(port, 0);

            let url = format!("{}/health", handle.base_url());
            let resp = tokio::task::spawn_blocking(move || {
                ureq::get(&url)
                    .call()
                    .ok()
                    .and_then(|r| r.into_string().ok())
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            })
            .await
            .expect("join")
            .expect("health response");
            assert!(health_payload(&resp));

            handle.shutdown().await;
        });
    }
}
