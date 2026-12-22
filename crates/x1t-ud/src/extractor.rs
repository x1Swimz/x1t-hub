use crate::mediaops::{
    configure_subprocess_command, locate_ytdlp, normalize_preset, run_ffmpeg_postprocess,
    validate_clip_range,
};
use crate::music::{
    is_music_url, is_resolution_error, music_media_info, resolve_music, resolve_track_for_download,
    tag_audio_file, MusicTags,
};
use crate::storage::validate_url_not_private;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::watch;
use url::Url;
use x1t_core::ud_types::{DownloadFormat, ExtractorStatus, FormatOption, MediaInfo, PreviewEntry};
use x1t_core::win_job::ChildJob;

pub const BROWSER_CHOICES: &[&str] = &["none", "chrome", "edge", "brave", "firefox"];
const MAX_COOKIE_FILE_BYTES: u64 = 5 * 1024 * 1024;

static ANSI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1B(?:[@-Z\\-_]|\[[0-?]*[ -/]*[@-~])").expect("valid regex"));
static COOKIE_FLAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*--cookies(?:-from-browser)?(?:=\S+)?").expect("valid regex"));
static ERROR_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^ERROR:\s*").expect("valid regex"));
static SERVER_5XX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b5\d{2}\b").expect("valid regex"));
static PROGRESS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+(?:\.\d+)?)%(?:.*?at\s+(\d+(?:\.\d+)?)\s*([KMG]?i?B)/s)?")
        .expect("valid regex")
});

#[derive(Debug, Clone)]
pub struct CookiePreferences {
    pub cookies_from_browser: String,
    pub cookies_file: Option<String>,
}

impl Default for CookiePreferences {
    fn default() -> Self {
        Self {
            cookies_from_browser: "none".into(),
            cookies_file: None,
        }
    }
}

pub fn validated_cookie_file(path: Option<&str>) -> std::result::Result<Option<String>, String> {
    let Some(raw) = path else {
        return Ok(None);
    };
    let cleaned = raw.trim();
    if cleaned.is_empty() {
        return Ok(None);
    }
    if cleaned.starts_with("\\\\") || cleaned.starts_with("//") {
        return Err("Cookies file must be on a local drive".into());
    }
    let p = Path::new(cleaned);
    if !p.is_absolute() {
        return Err("Cookies file must be an absolute path".into());
    }
    let ext_ok = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("txt"));
    if !ext_ok {
        return Err("Cookies file must be a .txt file".into());
    }
    let real = std::fs::canonicalize(p).map_err(|_| "Cookies file does not exist".to_string())?;
    let meta = std::fs::metadata(&real).map_err(|_| "Cookies file does not exist".to_string())?;
    if !meta.is_file() {
        return Err("Cookies file does not exist".into());
    }
    let len = meta.len();
    if len == 0 || len > MAX_COOKIE_FILE_BYTES {
        return Err("Cookies file is empty or larger than 5 MB".into());
    }
    Ok(Some(real.to_string_lossy().into_owned()))
}

pub fn validate_browser_choice(browser: &str) -> std::result::Result<String, String> {
    let lower = browser.trim().to_ascii_lowercase();
    if BROWSER_CHOICES.contains(&lower.as_str()) {
        Ok(lower)
    } else {
        Err("Invalid browser cookie source".into())
    }
}

pub fn clean_error_text(message: &str) -> String {
    let no_ansi = ANSI_RE.replace_all(message, "");
    let trimmed = no_ansi.trim();
    let no_prefix = ERROR_PREFIX_RE.replace(trimmed, "");
    let no_flags = COOKIE_FLAG_RE.replace_all(&no_prefix, "");
    let final_str = no_flags.trim();
    if final_str.is_empty() {
        "Download failed".into()
    } else {
        final_str.to_string()
    }
}

pub fn classify_error(message: &str, url: &str) -> &'static str {
    let text = clean_error_text(message);
    let lower = text.to_ascii_lowercase();

    if is_music_url(url) && is_resolution_error(&text) {
        return "UNSUPPORTED_URL";
    }

    let cookie_lock = [
        "could not copy chrome cookie database",
        "cookie database",
        "cookie db",
    ]
    .iter()
    .any(|h| lower.contains(h))
        || (["database is locked", "permission denied"]
            .iter()
            .any(|h| lower.contains(h))
            && ["cookie", "chrome", "edge", "browser"]
                .iter()
                .any(|h| lower.contains(h)));
    if cookie_lock {
        return "COOKIE_LOCKED";
    }
    if text.contains("403") || lower.contains("forbidden") {
        return "AUTH_403";
    }
    if [
        "sign in",
        "sign-in",
        "login",
        "log in",
        "logging in",
        "login page",
        "login required",
        "cookies",
        "private",
        "age-restricted",
        "age restricted",
        "confirm your age",
        "members-only",
        "requires authentication",
    ]
    .iter()
    .any(|h| lower.contains(h))
    {
        return "COOKIE_REQUIRED";
    }
    if text.contains("429") || lower.contains("rate limit") || lower.contains("too many requests") {
        return "RATE_LIMIT";
    }
    if [
        "link has expired",
        "url has expired",
        "link expired",
        "no longer valid",
        "410 gone",
    ]
    .iter()
    .any(|h| lower.contains(h))
    {
        return "LINK_EXPIRED";
    }
    if [
        "failed to parse",
        "unable to parse",
        "unexpected response",
        "extractor is out of date",
        "no media data found",
    ]
    .iter()
    .any(|h| lower.contains(h))
    {
        return "PLATFORM_CHANGED";
    }
    if [
        "timed out",
        "timeout",
        "connection",
        "network",
        "temporary failure",
        "unreachable",
        "getaddrinfo",
    ]
    .iter()
    .any(|h| lower.contains(h))
        || SERVER_5XX_RE.is_match(&text)
    {
        return "NETWORK_TRANSIENT";
    }
    if [
        "unsupported url",
        "no video formats",
        "not available",
        "video unavailable",
        "no media",
    ]
    .iter()
    .any(|h| lower.contains(h))
    {
        return "UNSUPPORTED_URL";
    }
    "UNKNOWN"
}

pub fn diagnostic_message(message: &str, url: &str) -> (&'static str, String) {
    let code = classify_error(message, url);
    // Music resolution errors already say what went wrong (private track, empty list, ...).
    if code == "UNSUPPORTED_URL"
        && is_music_url(url)
        && is_resolution_error(&clean_error_text(message))
    {
        return (code, clean_error_text(message));
    }
    let guidance = match code {
        "AUTH_403" => "403 Forbidden - open Settings and enable Browser Cookies, then retry.",
        "COOKIE_REQUIRED" => "Sign-in required - open Settings and enable Browser Cookies, then retry.",
        "COOKIE_LOCKED" => "The browser cookie database is locked. Close Chrome/Edge, then retry, or export cookies.txt and select it in Settings.",
        "RATE_LIMIT" => "Rate limited by the site - wait a moment, then retry, or enable Browser Cookies in Settings.",
        "NETWORK_TRANSIENT" => "Network problem - check your connection, then retry.",
        "UNSUPPORTED_URL" => "This link is unsupported or the media is unavailable.",
        "LINK_EXPIRED" => "This link has expired - request a fresh link and try again.",
        "PLATFORM_CHANGED" => "The site changed its page and this version cannot read it. Update the app, then retry.",
        _ => return (code, clean_error_text(message)),
    };
    (code, guidance.to_string())
}

pub fn error_action(code: &str) -> Option<&'static str> {
    if matches!(
        code,
        "AUTH_403" | "COOKIE_REQUIRED" | "COOKIE_LOCKED" | "RATE_LIMIT"
    ) {
        Some("open_settings")
    } else {
        None
    }
}

pub fn friendly_error(msg: &str, url: &str) -> Option<String> {
    if url.contains("instagram.com")
        && (msg.contains("No video formats found")
            || msg.contains("There is no video in this post"))
    {
        return Some(
            "This Instagram post only contains photos (no video found), or requires logging in."
                .into(),
        );
    }
    if url.contains("tiktok.com") && msg.contains("HTTP Error 403") {
        return Some(
            "TikTok blocked this request (HTTP 403). Your network or region may be blocked - try another network or VPN."
                .into(),
        );
    }
    None
}

pub fn extract_platform(url: &str) -> &'static str {
    let lower = url.to_ascii_lowercase();
    if lower.contains("youtube.com") || lower.contains("youtu.be") {
        "youtube"
    } else if lower.contains("tiktok.com") {
        "tiktok"
    } else if lower.contains("instagram.com") {
        "instagram"
    } else if lower.contains("twitter.com") || lower.contains("x.com") {
        "twitter"
    } else if lower.contains("facebook.com") || lower.contains("fb.watch") {
        "facebook"
    } else if lower.contains("soundcloud.com") {
        "soundcloud"
    } else if lower.contains("bilibili.com") {
        "bilibili"
    } else if lower.contains("reddit.com") {
        "reddit"
    } else if lower.contains("vimeo.com") {
        "vimeo"
    } else if lower.contains("spotify.com") {
        "spotify"
    } else if lower.contains("music.apple.com") {
        "apple"
    } else if lower.contains("twitch.tv") {
        "twitch"
    } else if lower.contains("kick.com") {
        "kick"
    } else if lower.contains("pinterest.") || lower.contains("pin.it") {
        "pinterest"
    } else if lower.contains("bandcamp.com") {
        "bandcamp"
    } else {
        "media"
    }
}

pub fn clean_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let Ok(mut parsed) = Url::parse(&with_scheme) else {
        return with_scheme;
    };
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if host.contains("youtube.com") || host.contains("youtu.be") {
        if host.contains("youtu.be") {
            let vid = parsed
                .path()
                .trim_matches('/')
                .split('/')
                .next()
                .unwrap_or("");
            if !vid.is_empty() {
                return format!("https://www.youtube.com/watch?v={vid}");
            }
        } else if parsed.path().contains("/shorts/") {
            if let Some(after) = parsed.path().split("/shorts/").nth(1) {
                let short_id = after.trim_matches('/').split('/').next().unwrap_or("");
                if !short_id.is_empty() {
                    return format!("https://www.youtube.com/watch?v={short_id}");
                }
            }
        } else if let Some((_, v)) = parsed.query_pairs().find(|(k, _)| k == "v") {
            return format!("https://www.youtube.com/watch?v={v}");
        }
    } else if host.contains("tiktok.com") && parsed.path().contains("/photo/") {
        let new_path = parsed.path().replace("/photo/", "/video/");
        parsed.set_path(&new_path);
        return parsed.to_string();
    } else if host.contains("instagram.com") {
        parsed.set_query(None);
        parsed.set_fragment(None);
        return parsed.to_string();
    }
    with_scheme
}

fn cookie_args(cookies: &CookiePreferences) -> Vec<String> {
    if let Some(ref file) = cookies.cookies_file {
        if !file.is_empty() {
            return vec!["--cookies".into(), file.clone()];
        }
    }
    if !cookies.cookies_from_browser.is_empty() && cookies.cookies_from_browser != "none" {
        return vec![
            "--cookies-from-browser".into(),
            cookies.cookies_from_browser.clone(),
        ];
    }
    Vec::new()
}

pub async fn run_ytdlp_capture(
    args: &[String],
    timeout: Duration,
) -> std::result::Result<String, String> {
    let bin = locate_ytdlp()
        .ok_or_else(|| "yt-dlp executable was not found in sidecars/bin or PATH.".to_string())?;
    let mut cmd = configure_subprocess_command(&bin);
    cmd.args(args);
    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start yt-dlp: {e}"))?;
    let job = ChildJob::new();
    if let (Some(ref j), Some(pid)) = (&job, child.id()) {
        j.assign_pid(pid);
    }

    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| {
            if let Some(ref j) = job {
                j.terminate();
            }
            "yt-dlp timed out".to_string()
        })?
        .map_err(|e| format!("yt-dlp execution failed: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        return Err(if msg.is_empty() {
            format!("yt-dlp exited with {}", output.status)
        } else {
            msg
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

const INFO_CACHE_TTL: Duration = Duration::from_secs(300);
const INFO_CACHE_MAX_ENTRIES: usize = 64;

static OEMBED_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

static INFO_CACHE: LazyLock<Mutex<HashMap<String, (Instant, MediaInfo)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn is_youtube_single_video_url(clean_url: &str) -> bool {
    let Ok(parsed) = Url::parse(clean_url) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if host != "youtube.com" && host != "www.youtube.com" && host != "m.youtube.com" {
        return false;
    }
    let path = parsed.path();
    if path.contains("/playlist") || path != "/watch" {
        return false;
    }
    parsed
        .query_pairs()
        .any(|(k, v)| k == "v" && !v.trim().is_empty())
}

pub fn video_format_selector(quality: &str) -> String {
    let q = quality.trim().trim_end_matches(['p', 'P']);
    let lower = q.to_ascii_lowercase();
    if lower == "best" {
        return "bestvideo*+bestaudio/best".to_string();
    }
    let h: u32 = match lower.as_str() {
        "4k" => 2160,
        "2k" => 1440,
        "1k" => 1080,
        _ => lower.parse().unwrap_or(1080),
    };
    if h > 1080 {
        format!("bestvideo[height>1080][height<={h}]+bestaudio[ext=m4a]/bestvideo[height>1080][height<={h}]+bestaudio/bestvideo[height<={h}]+bestaudio/best[height<={h}]/best")
    } else {
        format!("bestvideo[height<={h}][vcodec^=avc1]+bestaudio[ext=m4a]/bestvideo[height<={h}][vcodec^=avc1]+bestaudio/bestvideo[height<={h}]+bestaudio/best[height<={h}]/best")
    }
}

fn standard_youtube_formats() -> Vec<FormatOption> {
    let mut out: Vec<FormatOption> = ["2160p", "1440p", "1080p", "720p", "480p"]
        .iter()
        .map(|res| FormatOption {
            format_id: (*res).to_string(),
            ext: "mp4".to_string(),
            resolution: Some((*res).to_string()),
            filesize: None,
            note: Some(format!("max {res}")),
        })
        .collect();
    out.push(FormatOption {
        format_id: "audio".to_string(),
        ext: "m4a".to_string(),
        resolution: Some("audio".to_string()),
        filesize: None,
        note: Some("audio".to_string()),
    });
    out
}

async fn fetch_youtube_oembed(clean_url: &str) -> Option<MediaInfo> {
    if !is_youtube_single_video_url(clean_url) {
        return None;
    }
    let resp = OEMBED_CLIENT
        .get("https://www.youtube.com/oembed")
        .query(&[("url", clean_url), ("format", "json")])
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let title = body
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let uploader = body
        .get("author_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let thumbnail = body
        .get("thumbnail_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .map(str::to_string);

    Some(MediaInfo {
        title,
        thumbnail,
        duration: None,
        uploader,
        platform: Some("youtube".into()),
        formats: standard_youtube_formats(),
        images: Vec::new(),
        entries: Vec::new(),
        media_type: "video".into(),
        artist: None,
        album: None,
        track_number: None,
        search_query: None,
    })
}

fn cache_get_info(key: &str) -> Option<MediaInfo> {
    let mut guard = INFO_CACHE.lock().ok()?;
    if let Some((ts, info)) = guard.get(key) {
        if ts.elapsed() < INFO_CACHE_TTL {
            return Some(info.clone());
        }
        guard.remove(key);
    }
    None
}

fn cache_put_info(key: String, info: &MediaInfo) {
    if let Ok(mut guard) = INFO_CACHE.lock() {
        guard.retain(|_, (ts, _)| ts.elapsed() < INFO_CACHE_TTL);
        if guard.len() >= INFO_CACHE_MAX_ENTRIES {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, (ts, _))| *ts)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(key, (Instant::now(), info.clone()));
    }
}

pub async fn extract_info(
    url: &str,
    cookies: &CookiePreferences,
) -> std::result::Result<MediaInfo, String> {
    if !validate_url_not_private(url).await {
        return Err("Invalid or private URL not allowed".into());
    }
    // Spotify/Apple Music are DRM-protected: resolve metadata ourselves, never hand the URL to yt-dlp.
    if is_music_url(url) {
        return resolve_music(url).await.map(music_media_info);
    }
    let cleaned = clean_url(url);
    let cache_key = format!(
        "{cleaned}|b:{}|f:{}",
        cookies.cookies_from_browser,
        cookies.cookies_file.is_some()
    );
    if let Some(cached) = cache_get_info(&cache_key) {
        return Ok(cached);
    }

    if let Some(oembed_info) = fetch_youtube_oembed(&cleaned).await {
        cache_put_info(cache_key, &oembed_info);
        return Ok(oembed_info);
    }

    let mut args = vec![
        "--dump-single-json".into(),
        "--no-warnings".into(),
        "--skip-download".into(),
        "--no-check-formats".into(),
        if is_youtube_single_video_url(&cleaned) {
            "--no-playlist".into()
        } else {
            "--flat-playlist".into()
        },
        "--socket-timeout".into(),
        "15".into(),
    ];
    args.extend(cookie_args(cookies));
    args.push(cleaned.clone());

    let stdout = run_ytdlp_capture(&args, Duration::from_secs(45)).await?;
    let info: Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("Failed to parse extractor metadata: {e}"))?;

    let result = parse_ytdlp_info(&info, &cleaned);
    cache_put_info(cache_key, &result);
    Ok(result)
}

fn extract_thumbnail(val: &Value) -> Option<String> {
    let valid_http = |s: &str| {
        let trimmed = s.trim();
        (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
            .then(|| trimmed.to_string())
    };
    if let Some(direct) = val
        .get("thumbnail")
        .and_then(Value::as_str)
        .and_then(valid_http)
    {
        return Some(direct);
    }
    val.get("thumbnails")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .rev()
                .filter_map(|t| t.get("url").and_then(Value::as_str).and_then(valid_http))
                .next()
        })
}

pub fn parse_ytdlp_info(info: &Value, cleaned_url: &str) -> MediaInfo {
    if info.get("_type").and_then(Value::as_str) == Some("playlist") {
        let entries = parse_entries(info, cleaned_url);
        if !entries.is_empty() {
            return MediaInfo {
                title: info
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Playlist")
                    .to_string(),
                thumbnail: extract_thumbnail(info)
                    .or_else(|| entries.first().and_then(|e| e.thumbnail.clone())),
                duration: info
                    .get("duration")
                    .and_then(Value::as_f64)
                    .map(|d| d.round()),
                uploader: info
                    .get("uploader")
                    .or_else(|| info.get("channel"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                platform: Some(extract_platform(cleaned_url).to_string()),
                formats: Vec::new(),
                images: Vec::new(),
                entries,
                media_type: "playlist".into(),
                artist: None,
                album: None,
                track_number: None,
                search_query: None,
            };
        }
    }

    let mut formats = Vec::new();
    let mut seen_res = BTreeSet::new();
    if let Some(arr) = info.get("formats").and_then(Value::as_array) {
        for f in arr {
            let ext = f
                .get("ext")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let height = f.get("height").and_then(Value::as_u64);
            let acodec = f.get("acodec").and_then(Value::as_str).unwrap_or("none");
            let vcodec = f.get("vcodec").and_then(Value::as_str).unwrap_or("none");
            let filesize = f
                .get("filesize")
                .or_else(|| f.get("filesize_approx"))
                .and_then(Value::as_u64);
            let format_id = f
                .get("format_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();

            if vcodec != "none" {
                if let Some(h) = height {
                    let res = format!("{h}p");
                    if seen_res.insert(res.clone()) {
                        formats.push(FormatOption {
                            format_id,
                            ext,
                            resolution: Some(res),
                            filesize,
                            note: f
                                .get("format_note")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        });
                    }
                }
            } else if acodec != "none" {
                let bitrate = f
                    .get("abr")
                    .or_else(|| f.get("tbr"))
                    .and_then(Value::as_f64);
                let note = bitrate
                    .map(|b| format!("audio {b}kbps"))
                    .unwrap_or_else(|| "audio".into());
                formats.push(FormatOption {
                    format_id,
                    ext,
                    resolution: Some("audio".into()),
                    filesize,
                    note: Some(note),
                });
            }
        }
    }

    MediaInfo {
        title: info
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Unknown")
            .to_string(),
        thumbnail: extract_thumbnail(info),
        duration: info
            .get("duration")
            .and_then(Value::as_f64)
            .map(|d| d.round()),
        uploader: info
            .get("uploader")
            .or_else(|| info.get("channel"))
            .or_else(|| info.get("creator"))
            .and_then(Value::as_str)
            .map(str::to_string),
        platform: Some(extract_platform(cleaned_url).to_string()),
        formats,
        images: Vec::new(),
        entries: Vec::new(),
        media_type: "video".into(),
        artist: None,
        album: None,
        track_number: None,
        search_query: None,
    }
}

fn parse_entries(info: &Value, fallback_url: &str) -> Vec<PreviewEntry> {
    let Some(raw) = info.get("entries").and_then(Value::as_array) else {
        return Vec::new();
    };
    let parent_yt = info
        .get("extractor_key")
        .or_else(|| info.get("ie_key"))
        .and_then(Value::as_str)
        .is_some_and(|s| s.to_ascii_lowercase().contains("youtube"))
        || extract_platform(fallback_url) == "youtube";

    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in raw {
        let entry_id = entry
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let raw_url = entry
            .get("webpage_url")
            .or_else(|| entry.get("url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(entry_id.as_deref())
            .unwrap_or("");
        if raw_url.is_empty() {
            continue;
        }
        let url = if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
            raw_url.to_string()
        } else if parent_yt {
            format!("https://www.youtube.com/watch?v={raw_url}")
        } else {
            continue;
        };
        if !seen.insert(url.clone()) {
            continue;
        }
        let title = entry
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled")
            .to_string();
        let index = entry
            .get("playlist_index")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
            .or_else(|| u32::try_from(out.len() + 1).ok());
        out.push(PreviewEntry {
            id: entry_id,
            platform: Some(extract_platform(&url).to_string()),
            url,
            title,
            duration: entry.get("duration").and_then(Value::as_f64),
            index,
            thumbnail: extract_thumbnail(entry),
            media_type: "video".into(),
            artist: None,
            album: None,
            track_number: index,
            search_query: None,
        });
        if out.len() >= 100 {
            break;
        }
    }
    if out.is_empty() && info.get("_type").and_then(Value::as_str) != Some("playlist") {
        let url = info
            .get("webpage_url")
            .and_then(Value::as_str)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .unwrap_or(fallback_url)
            .to_string();
        let entry_id = info
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        out.push(PreviewEntry {
            id: entry_id,
            platform: Some(extract_platform(&url).to_string()),
            url,
            title: info
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Untitled")
                .to_string(),
            duration: info.get("duration").and_then(Value::as_f64),
            index: Some(1),
            thumbnail: extract_thumbnail(info),
            media_type: "video".into(),
            artist: None,
            album: None,
            track_number: None,
            search_query: None,
        });
    }
    out
}

pub async fn inspect_entries(
    url: &str,
    cookies: &CookiePreferences,
) -> std::result::Result<Vec<PreviewEntry>, String> {
    if !validate_url_not_private(url).await {
        return Err("Invalid or private URL not allowed".into());
    }
    if is_music_url(url) {
        return resolve_music(url).await.map(|c| c.entries);
    }
    let cleaned = clean_url(url);
    if let Some(info) = fetch_youtube_oembed(&cleaned).await {
        return Ok(vec![PreviewEntry {
            id: None,
            url: cleaned,
            title: info.title,
            duration: info.duration,
            index: Some(1),
            thumbnail: info.thumbnail,
            platform: info.platform,
            media_type: info.media_type,
            artist: None,
            album: None,
            track_number: None,
            search_query: None,
        }]);
    }
    let mut args = vec![
        "--dump-single-json".into(),
        "--no-warnings".into(),
        "--skip-download".into(),
        "--no-check-formats".into(),
        if is_youtube_single_video_url(&cleaned) {
            "--no-playlist".into()
        } else {
            "--flat-playlist".into()
        },
        "--socket-timeout".into(),
        "15".into(),
    ];
    args.extend(cookie_args(cookies));
    args.push(cleaned.clone());

    let stdout = run_ytdlp_capture(&args, Duration::from_secs(45)).await?;
    let info: Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("Failed to parse preview metadata: {e}"))?;
    let entries = parse_entries(&info, &cleaned);
    if entries.is_empty() {
        return Err("This playlist has no downloadable entries".into());
    }
    Ok(entries)
}

pub struct DownloadJobParams {
    pub job_id: String,
    pub url: String,
    pub format: DownloadFormat,
    pub quality: String,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub preset: Option<String>,
    pub social_bypass: bool,
    pub search_query: Option<String>,
    /// Tags and cover to embed once the audio is downloaded.
    pub music: Option<MusicTags>,
}

fn find_output_file(tmp_dir: &Path, job_id: &str, preferred_ext: Option<&str>) -> Option<PathBuf> {
    let cover_prefix = format!("{job_id}.cover.");
    let entries = std::fs::read_dir(tmp_dir).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with(job_id)
            && !name.starts_with(&cover_prefix)
            && !name.ends_with(".part")
            && !name.ends_with(".ytdl")
        {
            candidates.push(path);
        }
    }
    if let Some(ext) = preferred_ext {
        let suffix = format!(".{}", ext.to_ascii_lowercase());
        if let Some(found) = candidates.iter().find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(&suffix))
        }) {
            return Some(found.clone());
        }
    }
    candidates.into_iter().next()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DownloadProgress {
    pub percent: f64,
    pub speed_bps: u64,
    pub eta: Option<u64>,
    pub stage: &'static str,
}

fn parse_optional_f64(raw: &str) -> Option<Option<f64>> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "na" | "n/a" | "none" | "unknown"
        )
    {
        return Some(None);
    }
    let val = trimmed.parse::<f64>().ok()?;
    val.is_finite().then_some(Some(val))
}

fn is_postprocess_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("X1T_POSTPROCESS:")
        || trimmed.starts_with("[ExtractAudio]")
        || trimmed.starts_with("[Merger]")
        || trimmed.starts_with("[VideoConvertor]")
        || trimmed.starts_with("[Fixup")
}

pub(crate) fn parse_progress_line(line: &str) -> Option<(f64, u64, Option<u64>)> {
    let no_ansi = ANSI_RE.replace_all(line, "");
    let cleaned = no_ansi.trim();
    let body = cleaned
        .strip_prefix("[download]")
        .map(str::trim)
        .unwrap_or(cleaned);
    if body.contains('|') {
        let parts: Vec<&str> = body.split('|').collect();
        if parts.len() == 2 || parts.len() == 3 {
            let pct_str = parts[0].trim();
            if let Some(num_str) = pct_str.strip_suffix('%') {
                if let Ok(pct) = num_str.trim().parse::<f64>() {
                    if pct.is_finite() {
                        let speed_bps = parse_optional_f64(parts[1])?
                            .filter(|&n| n > 0.0)
                            .map(|n| n.round() as u64)
                            .unwrap_or(0);
                        let eta = if parts.len() == 3 {
                            parse_optional_f64(parts[2])?
                                .filter(|&n| n >= 0.0)
                                .map(|n| n.round() as u64)
                        } else {
                            None
                        };
                        let clamped = pct.clamp(0.0, 100.0);
                        return Some(((clamped * 10.0).round() / 10.0, speed_bps, eta));
                    }
                }
            }
        }
    }

    let cap = PROGRESS_RE.captures(&no_ansi)?;
    let pct: f64 = cap.get(1)?.as_str().parse().ok()?;
    let speed_bps = match (cap.get(2), cap.get(3)) {
        (Some(val), Some(unit)) => {
            let n: f64 = val.as_str().parse().unwrap_or(0.0);
            let mult = match unit.as_str() {
                "B" => 1.0,
                "KiB" | "KB" => 1024.0,
                "MiB" | "MB" => 1_048_576.0,
                "GiB" | "GB" => 1_073_741_824.0,
                _ => 0.0,
            };
            let bytes = n * mult;
            if bytes.is_finite() && bytes > 0.0 {
                bytes.round() as u64
            } else {
                0
            }
        }
        _ => 0,
    };
    let clamped = pct.clamp(0.0, 100.0);
    Some(((clamped * 10.0).round() / 10.0, speed_bps, None))
}

pub async fn download_media<F>(
    params: &DownloadJobParams,
    tmp_dir: &Path,
    cookies: &CookiePreferences,
    mut cancel_rx: watch::Receiver<bool>,
    on_progress: F,
) -> std::result::Result<(PathBuf, String), String>
where
    F: Fn(DownloadProgress) + Send + Sync + 'static,
{
    if !validate_url_not_private(&params.url).await {
        return Err("Invalid or private URL not allowed".into());
    }
    let clean = clean_url(&params.url);
    let mut search_query = params.search_query.clone();
    let mut music = params.music.clone();
    if search_query.is_none() && is_music_url(&params.url) {
        let (query, tags) = resolve_track_for_download(&params.url).await?;
        search_query = Some(query);
        music.get_or_insert(tags);
    }
    let (start, end) =
        validate_clip_range(params.start_time.as_deref(), params.end_time.as_deref())?;

    let fmt_str = match params.format {
        DownloadFormat::Mp3 => "mp3",
        DownloadFormat::Mp4 => "mp4",
        DownloadFormat::M4a => "m4a",
        DownloadFormat::Opus => "opus",
        DownloadFormat::Images => "images",
    };
    let is_audio = matches!(
        params.format,
        DownloadFormat::Mp3 | DownloadFormat::M4a | DownloadFormat::Opus
    ) || search_query.is_some();
    let mut preset_name =
        normalize_preset(params.preset.as_deref(), params.social_bypass, is_audio)?;
    if is_audio && matches!(preset_name.as_deref(), Some("edit_ready" | "social_bypass")) {
        preset_name = None;
    }

    let bin = locate_ytdlp()
        .ok_or_else(|| "yt-dlp executable was not found in sidecars/bin or PATH.".to_string())?;
    tokio::fs::create_dir_all(tmp_dir)
        .await
        .map_err(|e| format!("Failed to create temp directory: {e}"))?;

    let target_url = if let Some(ref q) = search_query {
        format!("ytsearch1:{}", q.trim())
    } else {
        clean.clone()
    };

    let out_template = tmp_dir
        .join(format!("{}.%(ext)s", params.job_id))
        .to_string_lossy()
        .into_owned();

    let mut args = vec![
        "--newline".into(),
        "--progress".into(),
        "--progress-template".into(),
        "download:%(progress._percent_str)s|%(progress.speed)s|%(progress.eta)s".into(),
        "--progress-template".into(),
        "postprocess:X1T_POSTPROCESS:%(progress.status)s".into(),
        "--no-warnings".into(),
        "--no-playlist".into(),
        "--continue".into(),
        "--socket-timeout".into(),
        "30".into(),
        "-o".into(),
        out_template,
        "--print".into(),
        "after_move:X1T_TITLE:%(title)s".into(),
    ];
    args.extend(cookie_args(cookies));

    if start.is_some() || end.is_some() {
        let s = start.unwrap_or(0.0);
        let e = end.map(|v| format!("{v}")).unwrap_or_else(|| "inf".into());
        args.push("--download-sections".into());
        args.push(format!("*{s}-{e}"));
        args.push("--force-keyframes-at-cuts".into());
    }

    if is_audio {
        let audio_codec = if matches!(
            params.format,
            DownloadFormat::Mp3 | DownloadFormat::M4a | DownloadFormat::Opus
        ) {
            fmt_str
        } else {
            "mp3"
        };
        args.extend([
            "-f".into(),
            "bestaudio/best".into(),
            "-x".into(),
            "--audio-format".into(),
            audio_codec.into(),
            "--audio-quality".into(),
            if audio_codec == "mp3" {
                params.quality.clone()
            } else {
                "0".into()
            },
        ]);
    } else {
        let fmt_expr = video_format_selector(&params.quality);
        args.extend([
            "-f".into(),
            fmt_expr,
            "--merge-output-format".into(),
            "mp4".into(),
        ]);
    }
    args.push(target_url);

    let mut cmd = configure_subprocess_command(&bin);
    cmd.args(&args);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn yt-dlp: {e}"))?;

    let job = ChildJob::new();
    if let (Some(ref j), Some(pid)) = (&job, child.id()) {
        j.assign_pid(pid);
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let title_holder = std::sync::Arc::new(Mutex::new(None::<String>));
    let title_clone = title_holder.clone();
    let stderr_holder = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let stderr_clone = stderr_holder.clone();

    let on_progress = std::sync::Arc::new(on_progress);
    let on_progress_out = on_progress.clone();
    let on_progress_err = on_progress.clone();
    let on_progress_post = on_progress;

    let stdout_task = tokio::spawn(async move {
        if let Some(out) = stdout_pipe {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(rest) = line.strip_prefix("X1T_TITLE:") {
                    if let Ok(mut guard) = title_clone.lock() {
                        *guard = Some(rest.trim().to_string());
                    }
                } else if is_postprocess_line(&line) {
                    on_progress_out(DownloadProgress {
                        percent: 100.0,
                        speed_bps: 0,
                        eta: None,
                        stage: "postprocessing",
                    });
                } else if let Some((percent, speed_bps, eta)) = parse_progress_line(&line) {
                    on_progress_out(DownloadProgress {
                        percent,
                        speed_bps,
                        eta,
                        stage: "downloading",
                    });
                }
            }
        }
    });

    let stderr_task = tokio::spawn(async move {
        if let Some(err) = stderr_pipe {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if is_postprocess_line(&line) {
                    on_progress_err(DownloadProgress {
                        percent: 100.0,
                        speed_bps: 0,
                        eta: None,
                        stage: "postprocessing",
                    });
                    continue;
                }
                if let Some((percent, speed_bps, eta)) = parse_progress_line(&line) {
                    on_progress_err(DownloadProgress {
                        percent,
                        speed_bps,
                        eta,
                        stage: "downloading",
                    });
                    continue;
                }
                if let Ok(mut guard) = stderr_clone.lock() {
                    if guard.len() < 32 {
                        guard.push(line);
                    }
                }
            }
        }
    });

    let status = tokio::select! {
        res = child.wait() => {
            res.map_err(|e| format!("yt-dlp wait failed: {e}"))?
        }
        _ = cancel_rx.changed() => {
            if let Some(ref j) = job {
                j.terminate();
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err("Cancelled by user".into());
        }
    };

    let _ = stdout_task.await;
    let _ = stderr_task.await;

    if *cancel_rx.borrow() {
        return Err("Cancelled by user".into());
    }
    if !status.success() {
        let errs = stderr_holder
            .lock()
            .map(|g| g.join("\n"))
            .unwrap_or_default();
        return Err(if errs.trim().is_empty() {
            format!("yt-dlp exited with {status}")
        } else {
            errs
        });
    }

    let preferred = if is_audio { Some(fmt_str) } else { None };
    let mut filepath = find_output_file(tmp_dir, &params.job_id, preferred)
        .ok_or_else(|| format!("Output file not found for job {}", params.job_id))?;

    if let Some(preset) = preset_name.as_deref() {
        on_progress_post(DownloadProgress {
            percent: 100.0,
            speed_bps: 0,
            eta: None,
            stage: "postprocessing",
        });
        filepath = run_ffmpeg_postprocess(&filepath, preset).await?;
    }

    let extracted_title = title_holder
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "download".into());

    if search_query.is_some() || music.is_some() {
        on_progress_post(DownloadProgress {
            percent: 100.0,
            speed_bps: 0,
            eta: None,
            stage: "postprocessing",
        });
        let mut tags = music.unwrap_or_default();
        if tags.title.as_deref().is_none_or(|t| t.trim().is_empty()) {
            tags.title = Some(extracted_title.clone());
        }
        filepath = tag_audio_file(&filepath, &tags, tmp_dir, &params.job_id).await;
    }

    Ok((filepath, extracted_title))
}

pub async fn get_extractor_status() -> ExtractorStatus {
    let path = locate_ytdlp();
    let Some(bin) = path else {
        return ExtractorStatus {
            active_version: "unavailable".into(),
            source: "missing".into(),
            location: None,
            restart_required: Some(false),
            user_version: None,
            updated: None,
            latest_version: None,
            message: Some("yt-dlp was not found in sidecars/bin or PATH".into()),
        };
    };

    let location = Some(bin.to_string_lossy().into_owned());
    let version = match run_ytdlp_capture(&["--version".into()], Duration::from_secs(10)).await {
        Ok(v) => v.trim().to_string(),
        Err(_) => "unknown".into(),
    };
    let source = if bin
        .to_string_lossy()
        .to_ascii_lowercase()
        .contains("sidecar")
    {
        "sidecar"
    } else {
        "path"
    };

    ExtractorStatus {
        active_version: version.clone(),
        source: source.into(),
        location,
        restart_required: Some(false),
        user_version: Some(version),
        updated: None,
        latest_version: None,
        message: None,
    }
}

pub async fn update_extractor() -> std::result::Result<ExtractorStatus, String> {
    let before = get_extractor_status().await;
    if before.source == "missing" {
        return Err("yt-dlp executable was not found in sidecars/bin or PATH.".into());
    }
    let out = run_ytdlp_capture(&["-U".into()], Duration::from_secs(120)).await?;
    let after = get_extractor_status().await;
    let updated = after.active_version != before.active_version
        || out.to_ascii_lowercase().contains("updated yt-dlp");
    Ok(ExtractorStatus {
        active_version: after.active_version.clone(),
        source: after.source,
        location: after.location,
        restart_required: Some(false),
        user_version: Some(after.active_version.clone()),
        updated: Some(updated),
        latest_version: Some(after.active_version),
        message: Some(if updated {
            "yt-dlp updated.".into()
        } else {
            "yt-dlp is already up to date".into()
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        clean_url, is_youtube_single_video_url, parse_progress_line, parse_ytdlp_info,
        video_format_selector,
    };
    use serde_json::json;

    #[test]
    fn video_format_selector_supports_best_and_k_aliases() {
        assert_eq!(video_format_selector("best"), "bestvideo*+bestaudio/best");
        assert_eq!(video_format_selector("Best"), "bestvideo*+bestaudio/best");

        let s4k = video_format_selector("4k");
        assert_eq!(s4k, video_format_selector("2160p"));
        assert!(s4k.contains("height<=2160"));

        let s2k = video_format_selector("2K");
        assert_eq!(s2k, video_format_selector("1440p"));
        assert!(s2k.contains("height<=1440"));

        let s1k = video_format_selector("1k");
        assert_eq!(s1k, video_format_selector("1080p"));
        assert!(s1k.contains("height<=1080"));

        assert!(video_format_selector("720p").contains("height<=720"));
        assert!(video_format_selector("invalid").contains("height<=1080"));
    }

    #[test]
    fn youtube_single_video_detection_distinguishes_watch_and_playlist() {
        let watch = clean_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL123");
        assert!(is_youtube_single_video_url(&watch));

        let short_share = clean_url("https://youtu.be/dQw4w9WgXcQ?si=abc");
        assert!(is_youtube_single_video_url(&short_share));

        let shorts = clean_url("https://www.youtube.com/shorts/abcdefghijk");
        assert!(is_youtube_single_video_url(&shorts));

        let playlist = clean_url("https://www.youtube.com/playlist?list=PL12345");
        assert!(!is_youtube_single_video_url(&playlist));

        assert!(!is_youtube_single_video_url("https://vimeo.com/123456"));
        assert!(!is_youtube_single_video_url(
            "https://www.youtube.com/watch"
        ));
    }

    #[test]
    fn parse_ytdlp_info_parses_flat_playlist_entries() {
        let payload = json!({
            "_type": "playlist",
            "title": "Rust & Tauri Mix",
            "extractor_key": "YoutubeTab",
            "uploader": "X1T Channel",
            "entries": [
                {
                    "id": "abc123",
                    "title": "First Video",
                    "url": "https://www.youtube.com/watch?v=abc123",
                    "duration": 125.0,
                    "playlist_index": 1,
                    "thumbnails": [{"url": "https://i.ytimg.com/vi/abc123/hqdefault.jpg"}]
                },
                {
                    "id": null,
                    "url": null,
                    "title": "[Deleted video]"
                },
                {
                    "id": "def456",
                    "title": "Second Video",
                    "url": "def456",
                    "duration": 240.5
                }
            ]
        });

        let info = parse_ytdlp_info(&payload, "https://www.youtube.com/playlist?list=PLxyz");
        assert_eq!(info.media_type, "playlist");
        assert_eq!(info.title, "Rust & Tauri Mix");
        assert_eq!(info.uploader.as_deref(), Some("X1T Channel"));
        assert_eq!(
            info.thumbnail.as_deref(),
            Some("https://i.ytimg.com/vi/abc123/hqdefault.jpg")
        );
        assert!(info.formats.is_empty());
        assert_eq!(info.entries.len(), 2);

        let first = &info.entries[0];
        assert_eq!(first.id.as_deref(), Some("abc123"));
        assert_eq!(first.title, "First Video");
        assert_eq!(first.url, "https://www.youtube.com/watch?v=abc123");
        assert_eq!(first.duration, Some(125.0));
        assert_eq!(first.index, Some(1));
        assert_eq!(first.track_number, Some(1));

        let second = &info.entries[1];
        assert_eq!(second.id.as_deref(), Some("def456"));
        assert_eq!(second.title, "Second Video");
        assert_eq!(second.url, "https://www.youtube.com/watch?v=def456");
        assert_eq!(second.duration, Some(240.5));
        assert_eq!(second.index, Some(2));
        assert_eq!(second.track_number, Some(2));
    }

    #[test]
    fn parse_ytdlp_info_falls_back_to_single_video() {
        let payload = json!({
            "id": "vid789",
            "title": "Single Clip",
            "duration": 62.4,
            "thumbnail": "https://cdn.example.com/thumb.jpg",
            "uploader": "Creator",
            "formats": [
                {
                    "format_id": "137",
                    "ext": "mp4",
                    "height": 1080,
                    "vcodec": "avc1",
                    "acodec": "none",
                    "filesize": 10485760
                },
                {
                    "format_id": "140",
                    "ext": "m4a",
                    "vcodec": "none",
                    "acodec": "mp4a",
                    "abr": 128.0
                }
            ]
        });

        let info = parse_ytdlp_info(&payload, "https://vimeo.com/789");
        assert_eq!(info.media_type, "video");
        assert_eq!(info.title, "Single Clip");
        assert_eq!(info.duration, Some(62.0));
        assert!(info.entries.is_empty());
        assert_eq!(info.formats.len(), 2);
        assert_eq!(info.formats[0].resolution.as_deref(), Some("1080p"));
        assert_eq!(info.formats[1].resolution.as_deref(), Some("audio"));
    }

    #[test]
    fn parse_progress_line_extracts_speed_bps_from_template_and_default_output() {
        assert_eq!(
            parse_progress_line(" 42.3%|1572864.0|12"),
            Some((42.3, 1_572_864, Some(12)))
        );
        assert_eq!(
            parse_progress_line(" 15.0%|86400.5|45.2"),
            Some((15.0, 86_401, Some(45)))
        );
        assert_eq!(
            parse_progress_line("100.0%|NA|0"),
            Some((100.0, 0, Some(0)))
        );
        assert_eq!(
            parse_progress_line("  0.0%|None|None"),
            Some((0.0, 0, None))
        );
        assert_eq!(
            parse_progress_line("[download]  33.3% of   3.40MiB at  512.00KiB/s ETA 00:04"),
            Some((33.3, 524_288, None))
        );
        assert_eq!(
            parse_progress_line("[youtube] Extracting URL: ytsearch1:Track Name"),
            None
        );
    }

    proptest::proptest! {
        #[test]
        fn prop_parse_progress_line_never_panics(line in "\\PC{0,160}") {
            if let Some((pct, _speed, _eta)) = parse_progress_line(&line) {
                proptest::prop_assert!(pct.is_finite());
                proptest::prop_assert!((0.0..=100.0).contains(&pct));
            }
        }

        #[test]
        fn prop_parse_progress_line_template_roundtrip(
            pct in 0.0f64..=100.0,
            speed in 0.0f64..=1e12,
            eta in 0u64..=86_400,
        ) {
            let line = format!("{pct:.1}%|{speed:.1}|{eta}");
            let parsed = parse_progress_line(&line).expect("valid template progress line");
            proptest::prop_assert!((0.0..=100.0).contains(&parsed.0));
            proptest::prop_assert_eq!(parsed.2, Some(eta));
        }
    }
}
