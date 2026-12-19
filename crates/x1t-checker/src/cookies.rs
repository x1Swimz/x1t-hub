use std::collections::BTreeMap;
use std::path::Path;
use x1t_core::{Result, X1tError};

/// Parse a `name=value; name2=value2` HTTP `Cookie:` header string.
pub fn parse_cookie_string(value: &str) -> BTreeMap<String, String> {
    let mut cookies = BTreeMap::new();
    for part in value.split(';') {
        let Some((name, raw_value)) = part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty() {
            cookies.insert(name.to_string(), raw_value.trim().to_string());
        }
    }
    cookies
}

/// Return whether a cookie domain belongs to `tiktok.com` or `tiktokv.com`.
pub fn is_cookie_domain_allowed(domain: &str) -> bool {
    let normalized = domain.trim().trim_start_matches('.').to_ascii_lowercase();
    normalized == "tiktok.com"
        || normalized.ends_with(".tiktok.com")
        || normalized == "tiktokv.com"
        || normalized.ends_with(".tiktokv.com")
}

/// Read a Netscape `cookies.txt` file, keeping only `tiktok.com` and `tiktokv.com` entries.
pub fn load_cookie_file(path: impl AsRef<Path>) -> Result<BTreeMap<String, String>> {
    let cookie_path = path.as_ref();
    if !cookie_path.is_file() {
        return Err(X1tError::Usage(format!(
            "Cookie file not found: {}",
            cookie_path.display()
        )));
    }
    let bytes = std::fs::read(cookie_path)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut cookies = BTreeMap::new();
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line = if let Some(rest) = trimmed.strip_prefix("#HttpOnly_") {
            rest
        } else if trimmed.starts_with('#') {
            continue;
        } else {
            trimmed
        };
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 7 {
            continue;
        }
        if !is_cookie_domain_allowed(parts[0]) {
            continue;
        }
        let name = parts[5].trim();
        let value = parts[6].trim();
        if !name.is_empty() {
            cookies.insert(name.to_string(), value.to_string());
        }
    }
    Ok(cookies)
}

/// Merge an optional Netscape `cookies.txt` file and optional raw `Cookie:` header string.
pub fn load_cookies(
    cookies_file: Option<&Path>,
    cookie_header: Option<&str>,
) -> Result<BTreeMap<String, String>> {
    let mut cookies = BTreeMap::new();
    if let Some(path) = cookies_file {
        cookies.extend(load_cookie_file(path)?);
    }
    if let Some(raw) = cookie_header {
        cookies.extend(parse_cookie_string(raw));
    }
    Ok(cookies)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cookie_header_string() {
        let parsed = parse_cookie_string("sessionid=abc123; tt_webid = xyz=1 ; ; invalid");
        assert_eq!(parsed.get("sessionid").map(String::as_str), Some("abc123"));
        assert_eq!(parsed.get("tt_webid").map(String::as_str), Some("xyz=1"));
        assert_eq!(parsed.len(), 2);
    }

    #[test]
    fn loads_netscape_cookies_filtering_tiktok_domains() {
        let dir = std::env::temp_dir().join(format!("x1t_ck_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cookies.txt");
        let content = "\
# Netscape HTTP Cookie File
.tiktok.com\tTRUE\t/\tTRUE\t1999999999\tsessionid\tsecret123
#HttpOnly_.tiktokv.com\tTRUE\t/\tTRUE\t1999999999\todin_tt\tdeadbeef
.youtube.com\tTRUE\t/\tTRUE\t1999999999\tVISITOR\tignored
sub.tiktok.com\tFALSE\t/\tFALSE\t0\ttt_csrf_token\ttok
";
        std::fs::write(&file, content).unwrap();
        let loaded = load_cookie_file(&file).unwrap();
        assert_eq!(
            loaded.get("sessionid").map(String::as_str),
            Some("secret123")
        );
        assert_eq!(loaded.get("odin_tt").map(String::as_str), Some("deadbeef"));
        assert_eq!(loaded.get("tt_csrf_token").map(String::as_str), Some("tok"));
        assert!(!loaded.contains_key("VISITOR"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_cookie_file_returns_usage_exit_2() {
        let err = load_cookie_file(Path::new("Z:/nonexistent_cookies_x1t.txt")).unwrap_err();
        assert_eq!(err.exit_code(), 2);
    }
}
