use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::Emitter;

const RELEASES_API: &str = "https://codeberg.org/api/v1/repos/x1Swimzft/x1t-hub/releases/latest";
const RELEASES_PAGE: &str = "https://codeberg.org/x1Swimzft/x1t-hub/releases";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub available: bool,
    pub can_install: bool,
    pub current_version: String,
    pub latest_version: String,
    pub release_notes: String,
    pub published_at: String,
    pub fallback_url: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateProgressEvent {
    pub stage: &'static str,
    pub downloaded: usize,
    pub total: Option<u64>,
}

pub fn is_pubkey_configured(pubkey: Option<&str>) -> bool {
    let Some(raw) = pubkey.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    !raw.contains("REPLACE_WITH") && !raw.contains('<') && !raw.contains('>')
}

pub fn configured_updater_pubkey(app: &tauri::AppHandle) -> Option<String> {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|cfg| cfg.get("pubkey"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub fn unconfigured_status(current: &str, fallback_release: Option<&Value>) -> UpdateCheckResult {
    if let Some(rel) = fallback_release {
        let available = rel
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let latest = rel
            .get("latest_version")
            .and_then(Value::as_str)
            .unwrap_or(current)
            .to_string();
        let url = rel
            .get("url")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(RELEASES_PAGE)
            .to_string();
        return UpdateCheckResult {
            available,
            can_install: false,
            current_version: current.to_string(),
            latest_version: latest,
            release_notes: rel
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            published_at: String::new(),
            fallback_url: url,
            message: Some(
                "In-app auto-updater pubkey is not configured; download manually from Codeberg Releases."
                    .into(),
            ),
        };
    }

    UpdateCheckResult {
        available: false,
        can_install: false,
        current_version: current.to_string(),
        latest_version: current.to_string(),
        release_notes: String::new(),
        published_at: String::new(),
        fallback_url: RELEASES_PAGE.to_string(),
        message: Some("In-app auto-updater pubkey is not configured.".into()),
    }
}

pub fn error_status(current: &str, err: &str) -> UpdateCheckResult {
    UpdateCheckResult {
        available: false,
        can_install: false,
        current_version: current.to_string(),
        latest_version: current.to_string(),
        release_notes: String::new(),
        published_at: String::new(),
        fallback_url: RELEASES_PAGE.to_string(),
        message: Some(err.to_string()),
    }
}

pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let trimmed = text.trim().trim_start_matches('v');
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

pub fn update_info(release: &Value, current: &str) -> Value {
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let latest = tag.trim().trim_start_matches('v');
    let url = release
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(RELEASES_PAGE);
    let name = release
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();

    json!({
        "available": is_newer(latest, current),
        "current_version": current,
        "latest_version": latest,
        "name": name,
        "url": url,
    })
}

pub fn fetch_latest(current: &str) -> Result<Value, String> {
    let endpoint = std::env::var("X1T_UPDATE_API").unwrap_or_else(|_| RELEASES_API.to_string());
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .build();
    let response = agent
        .get(&endpoint)
        .set("User-Agent", "x1t-hub")
        .set("Accept", "application/json")
        .call()
        .map_err(|err| err.to_string())?;
    let body = response.into_string().map_err(|err| err.to_string())?;
    let release: Value = serde_json::from_str(&body).map_err(|err| err.to_string())?;
    Ok(update_info(&release, current))
}

#[tauri::command]
pub async fn check_for_update(app: tauri::AppHandle) -> Result<UpdateCheckResult, String> {
    let current = app.package_info().version.to_string();
    let pubkey = configured_updater_pubkey(&app);
    if !is_pubkey_configured(pubkey.as_deref()) {
        let current_copy = current.clone();
        let fallback = tauri::async_runtime::spawn_blocking(move || fetch_latest(&current_copy))
            .await
            .ok()
            .and_then(Result::ok);
        return Ok(unconfigured_status(&current, fallback.as_ref()));
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_updater::UpdaterExt;
        let updater = match app.updater() {
            Ok(u) => u,
            Err(err) => return Ok(error_status(&current, &err.to_string())),
        };
        match updater.check().await {
            Ok(Some(update)) => Ok(UpdateCheckResult {
                available: true,
                can_install: true,
                current_version: update.current_version.clone(),
                latest_version: update.version.clone(),
                release_notes: update.body.clone().unwrap_or_default(),
                published_at: update.date.map(|d| d.to_string()).unwrap_or_default(),
                fallback_url: RELEASES_PAGE.to_string(),
                message: None,
            }),
            Ok(None) => Ok(UpdateCheckResult {
                available: false,
                can_install: true,
                current_version: current.clone(),
                latest_version: current,
                release_notes: String::new(),
                published_at: String::new(),
                fallback_url: RELEASES_PAGE.to_string(),
                message: None,
            }),
            Err(err) => Ok(error_status(&current, &err.to_string())),
        }
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        Ok(unconfigured_status(&current, None))
    }
}

#[tauri::command]
pub async fn download_and_install_update(app: tauri::AppHandle) -> Result<(), String> {
    let pubkey = configured_updater_pubkey(&app);
    if !is_pubkey_configured(pubkey.as_deref()) {
        return Err("In-app auto-updater pubkey is not configured.".into());
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_updater::UpdaterExt;
        let updater = app.updater().map_err(|err| err.to_string())?;
        let Some(update) = updater.check().await.map_err(|err| err.to_string())? else {
            return Err("No update is currently available.".into());
        };
        let mut downloaded = 0usize;
        let progress_app = app.clone();
        let finish_app = app.clone();
        update
            .download_and_install(
                move |chunk_len, content_len| {
                    downloaded = downloaded.saturating_add(chunk_len);
                    let _ = progress_app.emit(
                        "x1t:update-progress",
                        UpdateProgressEvent {
                            stage: "downloading",
                            downloaded,
                            total: content_len,
                        },
                    );
                },
                move || {
                    let _ = finish_app.emit(
                        "x1t:update-progress",
                        UpdateProgressEvent {
                            stage: "installing",
                            downloaded: 0,
                            total: None,
                        },
                    );
                },
            )
            .await
            .map_err(|err| err.to_string())?;
        app.restart();
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        Err("In-app updater is only supported on desktop platforms.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_compares_versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("v2"), Some((2, 0, 0)));
        assert_eq!(parse_version("1.0.0-beta.1"), Some((1, 0, 0)));
        assert_eq!(parse_version("release"), None);

        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("v1.1.0", "1.0.9"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.9", "1.0.0"));
        assert!(!is_newer("garbage", "1.0.0"));
    }

    #[test]
    fn builds_update_info_from_release() {
        let release = json!({
            "tag_name": "v1.2.0",
            "name": "X1T Hub v1.2.0",
            "html_url": "https://codeberg.org/x1Swimzft/x1t-hub/releases/tag/v1.2.0"
        });
        let info = update_info(&release, "1.0.0");
        assert_eq!(info["available"], true);
        assert_eq!(info["latest_version"], "1.2.0");
        assert_eq!(info["current_version"], "1.0.0");
        assert_eq!(
            info["url"],
            "https://codeberg.org/x1Swimzft/x1t-hub/releases/tag/v1.2.0"
        );

        let same = update_info(&json!({ "tag_name": "v1.0.0" }), "1.0.0");
        assert_eq!(same["available"], false);
        assert_eq!(same["url"], RELEASES_PAGE);
    }

    #[test]
    fn validates_pubkey_and_builds_graceful_fallback_statuses() {
        assert!(!is_pubkey_configured(None));
        assert!(!is_pubkey_configured(Some("")));
        assert!(!is_pubkey_configured(Some(
            "<REPLACE_WITH_TAURI_UPDATER_PUBKEY>"
        )));
        assert!(is_pubkey_configured(Some(
            "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXkK"
        )));

        let no_rel = unconfigured_status("1.2.0", None);
        assert!(!no_rel.available);
        assert!(!no_rel.can_install);
        assert_eq!(no_rel.current_version, "1.2.0");
        assert_eq!(no_rel.latest_version, "1.2.0");
        assert_eq!(no_rel.fallback_url, RELEASES_PAGE);
        assert!(no_rel.message.is_some());

        let with_rel = unconfigured_status(
            "1.2.0",
            Some(&json!({
                "available": true,
                "latest_version": "1.3.0",
                "name": "v1.3.0",
                "url": "https://codeberg.org/x1Swimzft/x1t-hub/releases/tag/v1.3.0"
            })),
        );
        assert!(with_rel.available);
        assert!(!with_rel.can_install);
        assert_eq!(with_rel.latest_version, "1.3.0");
        assert_eq!(
            with_rel.fallback_url,
            "https://codeberg.org/x1Swimzft/x1t-hub/releases/tag/v1.3.0"
        );

        let err = error_status("1.2.0", "network timeout");
        assert!(!err.available);
        assert!(!err.can_install);
        assert_eq!(err.message.as_deref(), Some("network timeout"));
    }
}
