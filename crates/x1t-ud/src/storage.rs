use regex::Regex;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use tokio::net::lookup_host;
use url::Url;
use uuid::Uuid;

static EXTENDED_DOS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^(?:\\\\|//)(?:\?|\.)[/\\]([a-zA-Z]:.*)"#).expect("valid regex")
});
static ILLEGAL_FILENAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).expect("valid regex"));

pub fn default_save_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join("Downloads").join("Universal Downloader")
}

pub fn default_tmp_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TMP_DIR") {
        let p = PathBuf::from(dir);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    std::env::temp_dir().join("x1t-ud-tmp")
}

fn strip_extended_prefix(path: &str) -> String {
    let trimmed = path.trim();
    if let Some(cap) = EXTENDED_DOS_RE.captures(trimmed) {
        if let Some(m) = cap.get(1) {
            return m.as_str().to_string();
        }
    }
    trimmed.to_string()
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

pub fn normalize_windows_path(path_str: &str) -> Option<PathBuf> {
    let cleaned = strip_extended_prefix(path_str);
    if cleaned.is_empty() {
        return None;
    }
    let raw = PathBuf::from(&cleaned);
    let resolved = std::fs::canonicalize(&raw).unwrap_or_else(|_| normalize_lexical(&raw));
    let resolved_str = strip_extended_prefix(&resolved.to_string_lossy());
    #[cfg(windows)]
    {
        Some(PathBuf::from(resolved_str.to_ascii_lowercase()))
    }
    #[cfg(not(windows))]
    {
        Some(PathBuf::from(resolved_str))
    }
}

fn is_unc_network_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    (trimmed.starts_with("\\\\") || trimmed.starts_with("//")) && !EXTENDED_DOS_RE.is_match(trimmed)
}

pub fn is_allowed_path(target_path: &str, allowed_root: &str) -> bool {
    if target_path.trim().is_empty() || allowed_root.trim().is_empty() {
        return false;
    }
    if is_unc_network_path(target_path) || is_unc_network_path(allowed_root) {
        return false;
    }
    let Some(real_target) = normalize_windows_path(target_path) else {
        return false;
    };
    let Some(real_root) = normalize_windows_path(allowed_root) else {
        return false;
    };
    real_target == real_root || real_target.starts_with(&real_root)
}

pub fn is_safe_save_dir(folder: &str) -> std::result::Result<PathBuf, String> {
    let cleaned = folder.trim();
    if cleaned.is_empty() {
        return Err("Save folder must be an absolute path".into());
    }
    if is_unc_network_path(cleaned) {
        return Err("Network / UNC paths are not allowed as save folder".into());
    }
    let norm = strip_extended_prefix(cleaned);
    let path = PathBuf::from(&norm);
    if !path.is_absolute() {
        return Err("Save folder must be an absolute path".into());
    }

    let real = normalize_windows_path(cleaned)
        .ok_or_else(|| "Save folder must be an absolute path".to_string())?;

    // Reject drive roots (e.g., C:\, /)
    if real.parent().is_none() {
        return Err("Cannot use drive root as save folder".into());
    }

    #[cfg(windows)]
    {
        let forbidden = [
            std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()),
            std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into()),
            std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into()),
            std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into()),
            r"C:\Windows".into(),
            r"C:\Windows\System32".into(),
        ];
        for fdir in forbidden {
            if let Some(f_real) = normalize_windows_path(&fdir) {
                if real == f_real || real.starts_with(&f_real) {
                    return Err(format!(
                        "Cannot use system directory as save folder: {fdir}"
                    ));
                }
            }
        }
    }

    let canonical_target = PathBuf::from(&norm);
    std::fs::create_dir_all(&canonical_target)
        .map_err(|e| format!("Save folder is not writable: {e}"))?;
    let probe = canonical_target.join(format!(".write_test_{}", Uuid::new_v4().simple()));
    std::fs::write(&probe, b"ok").map_err(|e| format!("Save folder is not writable: {e}"))?;
    let _ = std::fs::remove_file(&probe);

    Ok(std::fs::canonicalize(&canonical_target).unwrap_or(canonical_target))
}

pub fn sanitize_name(text: &str) -> String {
    ILLEGAL_FILENAME_RE
        .replace_all(text, "")
        .trim()
        .trim_matches([' ', '.'])
        .to_string()
}

pub fn sanitize_playlist_folder(title: &str) -> String {
    let cleaned = sanitize_name(title);
    let truncated: String = cleaned.chars().take(100).collect();
    let trimmed = truncated.trim().trim_matches([' ', '.']).to_string();
    if trimmed.is_empty() {
        return "Playlist".into();
    }
    let upper = trimmed.to_ascii_uppercase();
    let is_reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'));
    if is_reserved {
        format!("{trimmed}_")
    } else {
        trimmed
    }
}

pub fn safe_filename(title: &str, ext: &str) -> String {
    let mut safe = sanitize_name(title);
    if safe.is_empty() {
        safe = "download".into();
    }
    let clean_ext = ext.trim().trim_start_matches('.');
    if clean_ext.is_empty() {
        safe
    } else {
        format!("{safe}.{clean_ext}")
    }
}

pub fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                // CGNAT 100.64.0.0/10
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
        }
    }
}

/// Fast synchronous check (scheme + literal IPs + localhost hostnames).
pub fn validate_url_not_private_sync(raw_url: &str) -> bool {
    let cleaned = raw_url.trim();
    if cleaned.is_empty() {
        return false;
    }
    let Ok(parsed) = Url::parse(cleaned) else {
        return false;
    };
    let scheme = parsed.scheme();
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "localhost" | "localhost." | "127.0.0.1" | "::1"
    ) {
        return false;
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return !is_private_or_loopback_ip(ip);
    }
    true
}

/// Async SSRF validation including DNS resolution.
pub async fn validate_url_not_private(raw_url: &str) -> bool {
    if !validate_url_not_private_sync(raw_url) {
        return false;
    }
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let clean_host = host.trim_matches(['[', ']']).to_string();
    if clean_host.parse::<IpAddr>().is_ok() {
        return true;
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    let res = match lookup_host((clean_host.as_str(), port)).await {
        Ok(addrs) => {
            let mut any = false;
            for addr in addrs {
                any = true;
                if is_private_or_loopback_ip(addr.ip()) {
                    return false;
                }
            }
            any
        }
        Err(_) => false,
    };
    res
}

pub async fn cleanup_old_files(tmp_dir: &Path, max_age_minutes: u64) {
    let Ok(mut entries) = tokio::fs::read_dir(tmp_dir).await else {
        return;
    };
    let cutoff = std::time::Duration::from_secs(max_age_minutes * 60);
    let now = std::time::SystemTime::now();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("part") {
            continue;
        }
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Ok(modified) = meta.modified() {
            if let Ok(age) = now.duration_since(modified) {
                if age > cutoff {
                    let _ = tokio::fs::remove_file(&path).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sanitize_playlist_folder;

    #[test]
    fn sanitize_playlist_folder_handles_windows_edge_cases() {
        assert_eq!(
            sanitize_playlist_folder("My Favorite Mix"),
            "My Favorite Mix"
        );
        assert_eq!(
            sanitize_playlist_folder("Top 10: Hits / 2026? <Best>*|\"\\"),
            "Top 10 Hits  2026 Best"
        );
        assert_eq!(sanitize_playlist_folder("../evil"), "evil");
        assert_eq!(sanitize_playlist_folder(".."), "Playlist");
        assert_eq!(sanitize_playlist_folder("..."), "Playlist");
        assert_eq!(sanitize_playlist_folder("   ...   "), "Playlist");
        assert_eq!(sanitize_playlist_folder("<>:\"/\\|?*"), "Playlist");
        assert_eq!(sanitize_playlist_folder("CON"), "CON_");
        assert_eq!(sanitize_playlist_folder("nul"), "nul_");
        assert_eq!(sanitize_playlist_folder("COM1"), "COM1_");
        assert_eq!(sanitize_playlist_folder("lpt9"), "lpt9_");

        let long_unicode = "เพลง".repeat(40);
        let sanitized_long = sanitize_playlist_folder(&long_unicode);
        assert_eq!(sanitized_long.chars().count(), 100);
    }
}
