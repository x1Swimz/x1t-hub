//! Spotify and Apple Music bridge: metadata resolution and audio tagging.
//!
//! Port of `universal-downloader/backend/app/services/adapters/music.py`.
//! Those sites are DRM-protected, so yt-dlp never sees their URLs: we read
//! public embed/oEmbed metadata, then download audio via `ytsearch1:<query>`.

use crate::mediaops::{configure_subprocess_command, locate_ffmpeg};
use crate::storage::validate_url_not_private;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use url::Url;
use x1t_core::ud_types::{MediaInfo, PreviewEntry};
use x1t_core::win_job::ChildJob;

const MUSIC_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_COVER_BYTES: usize = 10 * 1024 * 1024;
const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

/// Every user-facing resolution error starts with one of these, so callers can
/// tell them apart from raw yt-dlp output.
const RESOLUTION_ERROR_PREFIXES: &[&str] = &[
    "Could not read this",
    "Spotify did not return",
    "Apple Music did not return",
    "This is not a supported Spotify",
    "This is a Spotify or Apple Music",
    "No downloadable track",
    "Could not build a search query",
];

static SPOTIFY_PATH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^/(?:intl-[a-z-]+/)?(track|album|playlist)/([A-Za-z0-9]+)")
        .expect("valid regex")
});
static SPOTIFY_URI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)spotify:track:([A-Za-z0-9]+)").expect("valid regex"));
static META_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<meta\b[^>]*>").expect("valid regex"));
static META_CONTENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)content\s*=\s*["']([^"']*)["']"#).expect("valid regex"));

pub fn is_resolution_error(message: &str) -> bool {
    RESOLUTION_ERROR_PREFIXES
        .iter()
        .any(|p| message.starts_with(p))
}

/// Tags written to the downloaded audio file.
#[derive(Debug, Clone, Default)]
pub struct MusicTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub thumbnail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MusicCollection {
    pub platform: &'static str,
    /// "track" | "album" | "playlist"
    pub media_type: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub thumbnail: Option<String>,
    pub entries: Vec<PreviewEntry>,
}

fn normalized(url: &str) -> String {
    let t = url.trim();
    if t.contains("://") {
        t.to_string()
    } else {
        format!("https://{t}")
    }
}

/// True for Spotify track/album/playlist and Apple Music links.
pub fn is_music_url(url: &str) -> bool {
    if url.trim().is_empty() {
        return false;
    }
    let Ok(parsed) = Url::parse(&normalized(url)) else {
        return false;
    };
    match parsed.host_str().map(str::to_ascii_lowercase).as_deref() {
        Some("open.spotify.com") => SPOTIFY_PATH_RE.is_match(parsed.path()),
        Some("music.apple.com") => !parsed.path().trim_matches('/').is_empty(),
        _ => false,
    }
}

/// YouTube search string used in place of the DRM-protected URL.
pub fn search_query(artist: Option<&str>, title: Option<&str>) -> String {
    let title = title.map(str::trim).unwrap_or("");
    let artist = artist.map(str::trim).unwrap_or("");
    match (artist.is_empty(), title.is_empty()) {
        (false, false) => format!("{artist} - {title} official audio"),
        (true, false) => format!("{title} official audio"),
        _ => String::new(),
    }
}

fn nonblank(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn music_duration(v: Option<&Value>) -> Option<f64> {
    let n = v?.as_f64()?;
    if n < 0.0 {
        return None;
    }
    let secs = if n > 10000.0 { n / 1000.0 } else { n };
    Some(secs.round())
}

fn positive_int(v: Option<&Value>) -> Option<u32> {
    let v = v?;
    let n = match v {
        Value::Number(n) => n.as_u64()?,
        Value::String(s) => s.trim().parse::<u64>().ok()?,
        _ => return None,
    };
    u32::try_from(n).ok().filter(|&n| n > 0)
}

/// Accept only public http(s) cover URLs.
fn safe_cover_url(value: Option<&str>) -> Option<String> {
    let url = value?.trim();
    crate::storage::validate_url_not_private_sync(url).then(|| url.to_string())
}

#[allow(clippy::too_many_arguments)]
fn music_entry(
    url: String,
    title: &str,
    artist: Option<String>,
    album: Option<String>,
    track_number: Option<u32>,
    duration: Option<f64>,
    thumbnail: Option<&str>,
    platform: &str,
) -> PreviewEntry {
    let title = match title.trim() {
        "" => "Untitled".to_string(),
        t => t.to_string(),
    };
    let artist = artist
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    let album = album
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    let query = search_query(artist.as_deref(), Some(&title));
    PreviewEntry {
        id: None,
        url,
        title,
        duration,
        index: track_number,
        thumbnail: safe_cover_url(thumbnail),
        platform: Some(platform.to_string()),
        media_type: "audio".into(),
        artist,
        album,
        track_number,
        search_query: Some(query),
    }
}

fn unique_music_url(url: String, source: &str, index: usize, seen: &mut HashSet<String>) -> String {
    if seen.insert(url.clone()) {
        return url;
    }
    let mut candidate = format!("{source}#track-{index}");
    if seen.contains(&candidate) {
        candidate = format!("{source}#track-{index}-{}", seen.len() + 1);
    }
    seen.insert(candidate.clone());
    candidate
}

fn collection(
    platform: &'static str,
    media_type: &str,
    title: Option<&str>,
    artist: Option<String>,
    album: Option<String>,
    thumbnail: Option<&str>,
    entries: Vec<PreviewEntry>,
) -> MusicCollection {
    MusicCollection {
        platform,
        media_type: media_type.into(),
        title: match title.map(str::trim) {
            Some(t) if !t.is_empty() => t.to_string(),
            _ => "Music".into(),
        },
        artist,
        album,
        thumbnail: safe_cover_url(thumbnail),
        entries,
    }
}

fn track_collection(platform: &'static str, entry: PreviewEntry) -> MusicCollection {
    collection(
        platform,
        "track",
        Some(&entry.title.clone()),
        entry.artist.clone(),
        entry.album.clone(),
        entry.thumbnail.clone().as_deref(),
        vec![entry],
    )
}

// ---- HTML helpers ---------------------------------------------------------

fn html_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn parse_script_json(html: &str, script_id: &str) -> Option<Value> {
    let pattern = format!(
        r#"(?is)<script[^>]*\bid=["']{}["'][^>]*>(.*?)</script>"#,
        regex::escape(script_id)
    );
    let re = Regex::new(&pattern).ok()?;
    let body = re.captures(html)?.get(1)?.as_str();
    serde_json::from_str(body).ok()
}

fn meta_content(html: &str, prop: &str) -> Option<String> {
    let prop_re = Regex::new(&format!(
        r#"(?i)(?:property|name)\s*=\s*["']{}["']"#,
        regex::escape(prop)
    ))
    .ok()?;
    META_TAG_RE
        .find_iter(html)
        .filter(|tag| prop_re.is_match(tag.as_str()))
        .find_map(|tag| {
            let raw = META_CONTENT_RE.captures(tag.as_str())?.get(1)?.as_str();
            let content = html_unescape(raw).trim().to_string();
            (!content.is_empty()).then_some(content)
        })
}

async fn fetch_text(url: &str) -> Option<String> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(MUSIC_TIMEOUT)
        .build()
        .ok()?;
    let resp = client
        .get(url)
        .header("Accept", "text/html,application/json;q=0.9,*/*;q=0.8")
        .send()
        .await
        .ok()?;
    if resp.status().as_u16() >= 400 {
        return None;
    }
    resp.text().await.ok()
}

// ---- Spotify --------------------------------------------------------------

fn spotify_artists(v: Option<&Value>) -> Vec<String> {
    let names = |item: &Value| -> Option<String> {
        let name = item.get("name").unwrap_or(item).as_str()?.trim();
        (!name.is_empty()).then(|| name.to_string())
    };
    match v {
        Some(Value::Array(items)) => items.iter().filter_map(names).collect(),
        Some(item @ (Value::Object(_) | Value::String(_))) => names(item).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn joined_artists(node: &Value) -> Option<String> {
    let names = spotify_artists(node.get("artists"));
    if names.is_empty() {
        nonblank(node.get("subtitle"))
    } else {
        Some(names.join(", "))
    }
}

fn spotify_cover(node: &Value) -> Option<String> {
    let mut sources: Vec<&Value> = Vec::new();
    match node.get("coverArt") {
        Some(c @ Value::Object(_)) => match c.get("sources").and_then(Value::as_array) {
            Some(list) => sources.extend(list),
            None => sources.push(c),
        },
        Some(Value::String(s)) => return safe_cover_url(Some(s)),
        _ => {}
    }
    if sources.is_empty() {
        if let Some(list) = node
            .get("visualIdentity")
            .and_then(|v| v.get("image"))
            .and_then(Value::as_array)
        {
            sources.extend(list);
        }
    }
    let dim = |item: &Value, a: &str, b: &str| {
        item.get(a)
            .or_else(|| item.get(b))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let mut best: Option<String> = None;
    let mut best_area: i128 = -1;
    for item in sources {
        let Some(url) = safe_cover_url(item.get("url").and_then(Value::as_str)) else {
            continue;
        };
        let area = i128::from(dim(item, "width", "maxWidth"))
            * i128::from(dim(item, "height", "maxHeight"));
        if area >= best_area {
            best = Some(url);
            best_area = area;
        }
    }
    best
}

fn find_spotify_entity(node: &Value) -> Option<&Value> {
    match node {
        Value::Object(map) => {
            if map.get("trackList").is_some_and(Value::is_array) {
                return Some(node);
            }
            let is_kind = matches!(
                map.get("type").and_then(Value::as_str),
                Some("track" | "album" | "playlist")
            );
            if is_kind && (map.contains_key("name") || map.contains_key("title")) {
                return Some(node);
            }
            map.values().find_map(find_spotify_entity)
        }
        Value::Array(items) => items.iter().find_map(find_spotify_entity),
        _ => None,
    }
}

fn duration_of(node: &Value) -> Option<f64> {
    match node.get("duration") {
        Some(v) if !v.is_null() => music_duration(Some(v)),
        _ => music_duration(node.get("duration_ms")),
    }
}

fn spotify_entity_track(entity: &Value, source: &str) -> Option<PreviewEntry> {
    let title = nonblank(entity.get("name")).or_else(|| nonblank(entity.get("title")))?;
    let album = match entity.get("album") {
        Some(a @ Value::Object(_)) => nonblank(a.get("name")),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    Some(music_entry(
        source.to_string(),
        &title,
        joined_artists(entity),
        album,
        positive_int(entity.get("trackNumber")),
        duration_of(entity),
        spotify_cover(entity).as_deref(),
        "spotify",
    ))
}

fn spotify_list_entry(
    item: &Value,
    index: usize,
    source: &str,
    top_artist: Option<&str>,
    album: Option<&str>,
    top_cover: Option<&str>,
) -> PreviewEntry {
    let uri = item.get("uri").and_then(Value::as_str).unwrap_or("");
    let url = match SPOTIFY_URI_RE.captures(uri) {
        Some(c) => format!("https://open.spotify.com/track/{}", &c[1]),
        None => format!("{source}#track-{index}"),
    };
    let artist = nonblank(item.get("subtitle"))
        .or_else(|| {
            let names = spotify_artists(item.get("artists"));
            (!names.is_empty()).then(|| names.join(", "))
        })
        .or_else(|| top_artist.map(str::to_string));
    let item_album = item
        .get("album")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| album.map(str::to_string));
    let title = nonblank(item.get("title"))
        .or_else(|| nonblank(item.get("name")))
        .unwrap_or_else(|| "Untitled".into());
    let cover = spotify_cover(item).or_else(|| top_cover.map(str::to_string));
    music_entry(
        url,
        &title,
        artist,
        item_album,
        positive_int(item.get("trackNumber")).or(u32::try_from(index).ok()),
        duration_of(item),
        cover.as_deref(),
        "spotify",
    )
}

fn spotify_track_from_embed(source: &str, html: &str) -> Option<PreviewEntry> {
    let data = parse_script_json(html, "__NEXT_DATA__")?;
    spotify_entity_track(find_spotify_entity(&data)?, source)
}

fn spotify_oembed_entry(source: &str, payload: &str) -> Option<PreviewEntry> {
    let payload: Value = serde_json::from_str(payload).ok()?;
    let title = nonblank(payload.get("title"))?;
    Some(music_entry(
        source.to_string(),
        &title,
        nonblank(payload.get("author_name")),
        None,
        None,
        None,
        payload.get("thumbnail_url").and_then(Value::as_str),
        "spotify",
    ))
}

fn spotify_list(kind: &str, source: &str, html: &str) -> Result<MusicCollection, String> {
    const NO_LIST: &str = "Spotify did not return a track list for this album or playlist.";
    let data = parse_script_json(html, "__NEXT_DATA__");
    let entity = data.as_ref().and_then(find_spotify_entity).ok_or(NO_LIST)?;
    let track_list = entity
        .get("trackList")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty())
        .ok_or(NO_LIST)?;

    let title = nonblank(entity.get("name")).or_else(|| nonblank(entity.get("title")));
    let title_text = title.clone().unwrap_or_else(|| "Spotify playlist".into());
    let mut artist = joined_artists(entity);
    let cover = spotify_cover(entity);
    let album = (kind == "album").then(|| title_text.clone());

    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for (i, item) in track_list.iter().enumerate() {
        if !item.is_object() {
            continue;
        }
        let index = i + 1;
        let mut entry = spotify_list_entry(
            item,
            index,
            source,
            artist.as_deref(),
            album.as_deref(),
            cover.as_deref(),
        );
        entry.url = unique_music_url(entry.url, source, index, &mut seen);
        entries.push(entry);
    }
    if entries.is_empty() {
        return Err(NO_LIST.into());
    }
    if artist.is_none() {
        artist = entries[0].artist.clone();
    }
    Ok(collection(
        "spotify",
        kind,
        Some(&title_text),
        artist,
        album,
        cover.as_deref(),
        entries,
    ))
}

async fn resolve_spotify(url: &str) -> Result<MusicCollection, String> {
    let parsed =
        Url::parse(url).map_err(|_| "This is not a supported Spotify link.".to_string())?;
    let caps = SPOTIFY_PATH_RE
        .captures(parsed.path())
        .ok_or("This is not a supported Spotify link.")?;
    let kind = caps[1].to_ascii_lowercase();
    let id = caps[2].to_string();
    let source = format!("https://open.spotify.com/{kind}/{id}");
    let html = fetch_text(&format!("https://open.spotify.com/embed/{kind}/{id}"))
        .await
        .unwrap_or_default();

    if kind != "track" {
        return spotify_list(&kind, &source, &html);
    }
    let entry = match spotify_track_from_embed(&source, &html) {
        Some(e) => Some(e),
        None => {
            let oembed = format!(
                "https://open.spotify.com/oembed?url={}",
                percent_encoding::utf8_percent_encode(&source, percent_encoding::NON_ALPHANUMERIC)
            );
            fetch_text(&oembed)
                .await
                .and_then(|p| spotify_oembed_entry(&source, &p))
        }
    };
    entry
        .map(|e| track_collection("spotify", e))
        .ok_or_else(|| {
            "Could not read this Spotify track. It may be private or unavailable.".into()
        })
}

// ---- Apple Music ----------------------------------------------------------

struct AppleTarget {
    kind: &'static str,
    source: String,
    embed: String,
    track_id: Option<String>,
}

fn apple_target(url: &str) -> Result<AppleTarget, String> {
    let mut parsed =
        Url::parse(url).map_err(|_| "This is not a supported Apple Music link.".to_string())?;
    parsed.set_fragment(None);
    let path = parsed.path().to_string();
    let lower = path.to_ascii_lowercase();
    let track_id = parsed
        .query_pairs()
        .find(|(k, _)| k == "i")
        .map(|(_, v)| v.into_owned());
    let kind = if track_id.is_some() || lower.contains("/song/") {
        "track"
    } else if lower.contains("/playlist/") {
        "playlist"
    } else {
        "album"
    };
    let mut embed = format!("https://embed.music.apple.com{path}");
    if let Some(q) = parsed.query() {
        embed.push('?');
        embed.push_str(q);
    }
    Ok(AppleTarget {
        kind,
        source: parsed.to_string(),
        embed,
        track_id,
    })
}

fn collect_apple_songs<'a>(
    node: &'a Value,
    songs: &mut Vec<&'a Value>,
    seen: &mut HashSet<String>,
) {
    match node {
        Value::Object(map) => {
            let title = nonblank(map.get("title"));
            let artist = nonblank(map.get("artistName"));
            let node_type = map
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if let (Some(title), Some(artist)) = (title, artist) {
                if node_type != "album" && node_type != "playlist" {
                    let key = ["id", "songId"]
                        .iter()
                        .find_map(|k| match map.get(*k) {
                            Some(Value::String(s)) => Some(s.clone()),
                            Some(Value::Number(n)) => Some(n.to_string()),
                            _ => None,
                        })
                        .unwrap_or_else(|| {
                            format!("{}\u{0}{}", title.to_lowercase(), artist.to_lowercase())
                        });
                    if seen.insert(key) {
                        songs.push(node);
                    }
                }
            }
            for v in map.values() {
                collect_apple_songs(v, songs, seen);
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|v| collect_apple_songs(v, songs, seen)),
        _ => {}
    }
}

fn apple_artwork(node: &Value) -> Option<String> {
    let url = match node.get("artwork") {
        Some(a @ Value::Object(_)) => a
            .get("url")
            .or_else(|| a.get("template"))
            .and_then(Value::as_str),
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
    .or_else(|| node.get("artworkUrl").and_then(Value::as_str));
    // Templates carry `{w}`/`{h}` placeholders, which the URL check rejects.
    let filled = url?.replace("{w}", "600").replace("{h}", "600");
    safe_cover_url(Some(&filled))
}

fn apple_entry(
    song: &Value,
    index: usize,
    fallback_url: &str,
    collection_album: Option<&str>,
    fallback_cover: Option<&str>,
) -> PreviewEntry {
    let url = song
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| {
            Url::parse(u).is_ok_and(|p| {
                matches!(p.scheme(), "http" | "https")
                    && p.host_str()
                        .is_some_and(|h| h.eq_ignore_ascii_case("music.apple.com"))
            })
        })
        .unwrap_or(fallback_url)
        .to_string();
    let album = nonblank(song.get("albumName")).or_else(|| collection_album.map(str::to_string));
    let duration = match song.get("durationInMillis") {
        Some(v) if !v.is_null() => music_duration(Some(v)),
        _ => music_duration(song.get("duration")),
    };
    let title = nonblank(song.get("title"))
        .or_else(|| nonblank(song.get("name")))
        .unwrap_or_else(|| "Untitled".into());
    let cover = apple_artwork(song).or_else(|| fallback_cover.map(str::to_string));
    music_entry(
        url,
        &title,
        nonblank(song.get("artistName")),
        album,
        positive_int(song.get("trackNumber")).or(u32::try_from(index).ok()),
        duration,
        cover.as_deref(),
        "apple",
    )
}

fn apple_collection(target: &AppleTarget, html: &str) -> Result<MusicCollection, String> {
    let data = parse_script_json(html, "serialized-server-data");
    let mut songs = Vec::new();
    if let Some(d) = data.as_ref() {
        collect_apple_songs(d, &mut songs, &mut HashSet::new());
    }
    let og_title = meta_content(html, "og:title");
    let og_image = safe_cover_url(meta_content(html, "og:image").as_deref());
    let source = target.source.as_str();

    if target.kind == "track" {
        let mut chosen = None;
        if let Some(id) = &target.track_id {
            let needle = format!("i={id}");
            chosen = songs.iter().enumerate().find(|(_, s)| {
                s.get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|u| u.contains(&needle))
                    || match s.get("id") {
                        Some(Value::String(v)) => v == id,
                        Some(Value::Number(n)) => n.to_string() == *id,
                        _ => false,
                    }
            });
        }
        if chosen.is_none() {
            chosen = songs.first().map(|s| (0, s));
        }
        if let Some((i, song)) = chosen {
            let entry = apple_entry(song, i + 1, source, None, og_image.as_deref());
            return Ok(track_collection("apple", entry));
        }
        if let Some(title) = og_title {
            let entry = music_entry(
                source.to_string(),
                &title,
                None,
                None,
                None,
                None,
                og_image.as_deref(),
                "apple",
            );
            return Ok(track_collection("apple", entry));
        }
        return Err(
            "Could not read this Apple Music track. It may be private or unavailable.".into(),
        );
    }

    if songs.is_empty() {
        return Err("Apple Music did not return a track list for this album or playlist.".into());
    }
    let album = (target.kind == "album")
        .then(|| songs.iter().find_map(|s| nonblank(s.get("albumName"))))
        .flatten();
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for (i, song) in songs.iter().enumerate() {
        let index = i + 1;
        let mut entry = apple_entry(
            song,
            index,
            &format!("{source}#track-{index}"),
            album.as_deref(),
            og_image.as_deref(),
        );
        entry.url = unique_music_url(entry.url, source, index, &mut seen);
        entries.push(entry);
    }
    let title = og_title
        .or_else(|| album.clone())
        .or_else(|| nonblank(songs[0].get("title")));
    let artist = entries[0].artist.clone();
    let cover = og_image.or_else(|| entries[0].thumbnail.clone());
    Ok(collection(
        "apple",
        target.kind,
        title.as_deref().or(Some("Apple Music")),
        artist,
        album,
        cover.as_deref(),
        entries,
    ))
}

async fn resolve_apple(url: &str) -> Result<MusicCollection, String> {
    let target = apple_target(url)?;
    let html = fetch_text(&target.embed).await.unwrap_or_default();
    apple_collection(&target, &html)
}

// ---- Public entry points --------------------------------------------------

/// Resolve a Spotify or Apple Music link into preview entries.
pub async fn resolve_music(url: &str) -> Result<MusicCollection, String> {
    let target = normalized(url);
    if !is_music_url(&target) {
        return Err("This is not a supported Spotify or Apple Music link.".into());
    }
    let host = Url::parse(&target)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    if host == "open.spotify.com" {
        resolve_spotify(&target).await
    } else {
        resolve_apple(&target).await
    }
}

/// Shape a resolved collection like the Python `_music_media_info`.
pub fn music_media_info(data: MusicCollection) -> MediaInfo {
    let platform = Some(data.platform.to_string());
    if data.media_type == "track" {
        if let Some(entry) = data.entries.first().cloned() {
            return MediaInfo {
                title: entry.title,
                thumbnail: entry.thumbnail.or(data.thumbnail),
                duration: entry.duration,
                uploader: entry.artist.clone().or(data.artist),
                platform,
                formats: Vec::new(),
                images: Vec::new(),
                entries: Vec::new(),
                media_type: "video".into(),
                artist: entry.artist,
                album: entry.album,
                track_number: entry.track_number,
                search_query: entry.search_query,
            };
        }
    }
    MediaInfo {
        title: data.title,
        thumbnail: data.thumbnail,
        duration: None,
        uploader: data.artist.clone(),
        platform,
        formats: Vec::new(),
        images: Vec::new(),
        entries: data.entries,
        media_type: "playlist".into(),
        artist: data.artist,
        album: data.album,
        track_number: None,
        search_query: None,
    }
}

/// Resolve a music link that must be a single track and return its download
/// query plus tags. Albums and playlists need track selection first.
pub async fn resolve_track_for_download(url: &str) -> Result<(String, MusicTags), String> {
    let resolved = resolve_music(url).await?;
    if resolved.media_type != "track" {
        return Err("This is a Spotify or Apple Music album or playlist. Select individual tracks to download.".into());
    }
    let entry = resolved
        .entries
        .into_iter()
        .next()
        .ok_or("No downloadable track was found for this music link.")?;
    let query = entry
        .search_query
        .clone()
        .filter(|q| !q.is_empty())
        .ok_or("Could not build a search query for this music track.")?;
    let tags = MusicTags {
        title: Some(entry.title),
        artist: entry.artist,
        album: entry.album,
        track_number: entry.track_number,
        thumbnail: entry.thumbnail.or(resolved.thumbnail),
    };
    Ok((query, tags))
}

// ---- Cover art and ID3 tagging --------------------------------------------

fn image_extension(content_type: &str) -> &'static str {
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("png") {
        ".png"
    } else if ct.contains("webp") {
        ".webp"
    } else if ct.contains("gif") {
        ".gif"
    } else {
        ".jpg"
    }
}

/// Best-effort cover fetch into `tmp_dir`; every redirect hop is re-validated.
async fn download_cover(url: &str, tmp_dir: &Path, job_id: &str) -> Option<PathBuf> {
    let mut current = safe_cover_url(Some(url))?;
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(MUSIC_TIMEOUT)
        .build()
        .ok()?;
    for _ in 0..4 {
        if !validate_url_not_private(&current).await {
            return None;
        }
        let mut resp = client
            .get(&current)
            .header("Accept", "image/*")
            .send()
            .await
            .ok()?;
        if resp.status().is_redirection() {
            let loc = resp.headers().get("location")?.to_str().ok()?.to_string();
            current = Url::parse(&current).ok()?.join(&loc).ok()?.to_string();
            continue;
        }
        if resp.status().as_u16() >= 400 {
            return None;
        }
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !ct.starts_with("image/") {
            return None;
        }
        let path = tmp_dir.join(format!("{job_id}.cover{}", image_extension(&ct)));
        let mut file = tokio::fs::File::create(&path).await.ok()?;
        let mut written = 0usize;
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    written += chunk.len();
                    if written > MAX_COVER_BYTES || file.write_all(&chunk).await.is_err() {
                        drop(file);
                        let _ = tokio::fs::remove_file(&path).await;
                        return None;
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    drop(file);
                    let _ = tokio::fs::remove_file(&path).await;
                    return None;
                }
            }
        }
        return Some(path);
    }
    None
}

/// FFmpeg arguments (after the executable); pure so it can be unit tested.
pub fn ffmpeg_tag_args(
    src: &Path,
    dst: &Path,
    tags: &MusicTags,
    cover: Option<&Path>,
) -> Vec<String> {
    let ext = dst
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_default();
    let mut args: Vec<String> = vec!["-y".into(), "-i".into(), src.to_string_lossy().into_owned()];
    match cover {
        Some(c) if matches!(ext.as_str(), ".mp3" | ".m4a" | ".flac") => {
            for a in [
                "-i",
                &c.to_string_lossy(),
                "-map",
                "0:a",
                "-map",
                "1:v",
                "-c",
                "copy",
                "-disposition:v",
                "attached_pic",
                "-metadata:s:v",
                "title=Album cover",
                "-metadata:s:v",
                "comment=Cover (front)",
            ] {
                args.push(a.into());
            }
        }
        _ => args.extend(["-map_metadata", "0", "-c", "copy"].map(String::from)),
    }
    for (key, value) in [
        ("title", &tags.title),
        ("artist", &tags.artist),
        ("album", &tags.album),
    ] {
        if let Some(v) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            args.push("-metadata".into());
            args.push(format!("{key}={v}"));
        }
    }
    if let Some(n) = tags.track_number.filter(|&n| n > 0) {
        args.push("-metadata".into());
        args.push(format!("track={n}"));
    }
    args.push(dst.to_string_lossy().into_owned());
    args
}

async fn run_ffmpeg_tag(ffmpeg: &Path, args: &[String]) -> bool {
    let mut cmd = configure_subprocess_command(ffmpeg);
    cmd.args(args);
    let Ok(child) = cmd.spawn() else {
        return false;
    };
    let job = ChildJob::new();
    if let (Some(j), Some(pid)) = (job.as_ref(), child.id()) {
        j.assign_pid(pid);
    }
    match tokio::time::timeout(Duration::from_secs(300), child.wait_with_output()).await {
        Ok(Ok(out)) => out.status.success(),
        Ok(Err(_)) => false,
        Err(_) => {
            if let Some(j) = job.as_ref() {
                j.terminate();
            }
            false
        }
    }
}

/// Attach tags and cover art, falling back to the untagged file on any failure.
pub async fn tag_audio_file(
    path: &Path,
    tags: &MusicTags,
    tmp_dir: &Path,
    job_id: &str,
) -> PathBuf {
    let Some(ffmpeg) = locate_ffmpeg() else {
        return path.to_path_buf();
    };
    let cover = match tags.thumbnail.as_deref() {
        Some(url) => download_cover(url, tmp_dir, job_id).await,
        None => None,
    };
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let temp = PathBuf::from(format!("{}.tagged.{ext}", path.to_string_lossy()));
    let mut attempts = Vec::new();
    if let Some(c) = cover.as_deref() {
        attempts.push(ffmpeg_tag_args(path, &temp, tags, Some(c)));
    }
    attempts.push(ffmpeg_tag_args(path, &temp, tags, None));

    for args in attempts {
        if run_ffmpeg_tag(&ffmpeg, &args).await
            && temp.is_file()
            && tokio::fs::rename(&temp, path).await.is_ok()
        {
            break;
        }
        let _ = tokio::fs::remove_file(&temp).await;
    }
    if let Some(c) = cover {
        let _ = tokio::fs::remove_file(c).await;
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn script(id: &str, payload: &Value) -> String {
        format!(r#"<html><script id="{id}" type="application/json">{payload}</script></html>"#)
    }

    #[test]
    fn detects_music_urls() {
        for ok in [
            "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=x",
            "https://open.spotify.com/intl-th/album/abc123",
            "open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
            "https://music.apple.com/us/album/lonely/1?i=42",
            "https://music.apple.com/us/playlist/road/pl.123",
        ] {
            assert!(is_music_url(ok), "{ok}");
        }
        for bad in [
            "",
            "https://open.spotify.com/",
            "https://open.spotify.com/user/bob",
            "https://music.apple.com/",
            "https://www.youtube.com/watch?v=abc",
            "https://evil.com/open.spotify.com/track/abc",
        ] {
            assert!(!is_music_url(bad), "{bad}");
        }
    }

    #[test]
    fn builds_search_queries() {
        assert_eq!(
            search_query(Some("Daft Punk"), Some("One More Time")),
            "Daft Punk - One More Time official audio"
        );
        assert_eq!(search_query(None, Some(" Solo ")), "Solo official audio");
        assert_eq!(search_query(Some("A"), None), "");
    }

    #[test]
    fn spotify_track_embed_yields_query_and_tags() {
        let payload = json!({"props": {"pageProps": {"state": {"data": {"entity": {
            "type": "track", "name": "Song", "artists": [{"name": "A"}, {"name": "B"}],
            "duration": 215000, "trackNumber": 3,
            "visualIdentity": {"image": [
                {"url": "https://i.scdn.co/small", "maxWidth": 64, "maxHeight": 64},
                {"url": "https://i.scdn.co/big", "maxWidth": 640, "maxHeight": 640}]}
        }}}}}});
        let e = spotify_track_from_embed(
            "https://open.spotify.com/track/t1",
            &script("__NEXT_DATA__", &payload),
        )
        .unwrap();
        assert_eq!(e.title, "Song");
        assert_eq!(e.artist.as_deref(), Some("A, B"));
        assert_eq!(e.duration, Some(215.0));
        assert_eq!(e.track_number, Some(3));
        assert_eq!(e.thumbnail.as_deref(), Some("https://i.scdn.co/big"));
        assert_eq!(
            e.search_query.as_deref(),
            Some("A, B - Song official audio")
        );
        assert_eq!(e.url, "https://open.spotify.com/track/t1");
    }

    #[test]
    fn spotify_oembed_fallback() {
        let e = spotify_oembed_entry(
            "https://open.spotify.com/track/t2",
            r#"{"title":"Fallback","author_name":"Band","thumbnail_url":"https://i.scdn.co/c"}"#,
        )
        .unwrap();
        assert_eq!(
            e.search_query.as_deref(),
            Some("Band - Fallback official audio")
        );
        assert!(spotify_oembed_entry("x", "not json").is_none());
    }

    #[test]
    fn spotify_album_lists_tracks_and_fails_cleanly() {
        let payload = json!({"entity": {"type": "album", "name": "Alb", "subtitle": "Artist", "trackList": [
            {"uri": "spotify:track:one", "title": "One", "subtitle": "Artist"},
            {"uri": "spotify:track:one", "title": "One again", "subtitle": "Artist"},
            {"title": "No uri"}]}});
        let c = spotify_list(
            "album",
            "https://open.spotify.com/album/x",
            &script("__NEXT_DATA__", &payload),
        )
        .unwrap();
        assert_eq!(c.media_type, "album");
        assert_eq!(c.entries[0].url, "https://open.spotify.com/track/one");
        assert_eq!(c.entries[1].url, "https://open.spotify.com/album/x#track-2");
        assert_eq!(c.entries[2].track_number, Some(3));
        assert_eq!(c.entries[2].album.as_deref(), Some("Alb"));

        let empty = json!({"entity": {"type": "album", "name": "E", "trackList": []}});
        let err = spotify_list("album", "s", &script("__NEXT_DATA__", &empty)).unwrap_err();
        assert!(is_resolution_error(&err));
    }

    #[test]
    fn apple_playlist_uses_unique_urls() {
        let payload = json!({"data": [{"items": [
            {"id": "1", "title": "First", "artistName": "Ann", "albumName": "Alb", "url": "https://music.apple.com/us/album/first/100?i=1"},
            {"id": "2", "title": "Second", "artistName": "Ann", "url": "https://music.apple.com/us/album/first/100?i=1"}]}]});
        let html = format!(
            r#"{}<meta property="og:title" content="Road &amp; Apple">"#,
            script("serialized-server-data", &payload)
        );
        let t = apple_target("https://music.apple.com/us/playlist/road/pl.123").unwrap();
        assert_eq!(t.kind, "playlist");
        assert_eq!(
            t.embed,
            "https://embed.music.apple.com/us/playlist/road/pl.123"
        );
        let c = apple_collection(&t, &html).unwrap();
        assert_eq!(c.title, "Road & Apple");
        assert_eq!(c.entries.len(), 2);
        assert_eq!(
            c.entries[1].url,
            "https://music.apple.com/us/playlist/road/pl.123#track-2"
        );
        assert_eq!(
            c.entries[0].search_query.as_deref(),
            Some("Ann - First official audio")
        );
    }

    #[test]
    fn apple_single_song_picks_matching_id_or_og_fallback() {
        let t = apple_target("https://music.apple.com/us/album/lonely/1?i=42").unwrap();
        assert_eq!(t.kind, "track");
        let payload = json!([
            {"id": "41", "title": "Other", "artistName": "X"},
            {"id": "42", "title": "Lonely", "artistName": "Y", "albumName": "Alb"}]);
        let c = apple_collection(&t, &script("serialized-server-data", &payload)).unwrap();
        assert_eq!(c.entries[0].title, "Lonely");
        assert_eq!(c.entries[0].album.as_deref(), Some("Alb"));

        let og = r#"<meta property="og:title" content="Just OG"><meta property="og:image" content="https://is1.mzstatic.com/a.jpg">"#;
        let c = apple_collection(&t, og).unwrap();
        assert_eq!(c.entries[0].title, "Just OG");
        assert_eq!(c.entries[0].url, t.source);

        let err = apple_collection(&t, "<html></html>").unwrap_err();
        assert!(is_resolution_error(&err));
    }

    #[test]
    fn media_info_matches_python_shape() {
        let entry = music_entry(
            "u".into(),
            "T",
            Some("A".into()),
            Some("Al".into()),
            Some(2),
            Some(10.0),
            None,
            "spotify",
        );
        let info = music_media_info(track_collection("spotify", entry));
        assert_eq!(info.media_type, "video");
        assert!(info.formats.is_empty());
        assert_eq!(info.uploader.as_deref(), Some("A"));
        assert_eq!(info.search_query.as_deref(), Some("A - T official audio"));
    }

    #[test]
    fn ffmpeg_args_embed_cover_only_for_supported_containers() {
        let tags = MusicTags {
            title: Some("T".into()),
            artist: Some("A".into()),
            track_number: Some(4),
            ..Default::default()
        };
        let with = ffmpeg_tag_args(
            Path::new("a.mp3"),
            Path::new("b.mp3"),
            &tags,
            Some(Path::new("c.jpg")),
        );
        assert!(with.contains(&"attached_pic".to_string()));
        assert!(with.contains(&"track=4".to_string()));
        let opus = ffmpeg_tag_args(
            Path::new("a.opus"),
            Path::new("b.opus"),
            &tags,
            Some(Path::new("c.jpg")),
        );
        assert!(!opus.contains(&"attached_pic".to_string()));
        assert!(opus.contains(&"-map_metadata".to_string()));
    }
}
