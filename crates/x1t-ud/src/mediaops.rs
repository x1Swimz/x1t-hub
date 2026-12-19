use crate::storage::sanitize_name;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use tokio::process::Command;
use x1t_core::win_job::ChildJob;

pub const PRESET_CHOICES: &[&str] = &[
    "edit_ready",
    "audio_norm",
    "audio_lossless",
    "social_bypass",
];

pub const AUDIO_FILENAME_TEMPLATES: &[&str] = &[
    "{track} - {artist} - {title}",
    "{artist} - {title}",
    "{title} ({artist})",
    "{title}",
];

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static TIMESTAMP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(\d{1,2}):)?(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\s*$").expect("valid regex")
});
static SECONDS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(\d+(?:\.\d+)?)\s*$").expect("valid regex"));
static UNKNOWN_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{[^{}]*\}").expect("valid regex"));
static EMPTY_PARENS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\(\s*\)").expect("valid regex"));
static DOUBLE_DASH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*-\s*-\s*").expect("valid regex"));
static EDGE_DASH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\s*-\s*)+|(?:\s*-\s*)+$").expect("valid regex"));

pub fn parse_timestamp(value: Option<&str>) -> std::result::Result<Option<f64>, String> {
    let Some(raw) = value.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let seconds = if let Some(cap) = TIMESTAMP_RE.captures(raw) {
        let hours: u64 = cap
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let minutes: u64 = cap
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .ok_or_else(|| "Invalid timestamp".to_string())?;
        let secs: u64 = cap
            .get(3)
            .and_then(|m| m.as_str().parse().ok())
            .ok_or_else(|| "Invalid timestamp".to_string())?;
        if minutes > 59 || secs > 59 {
            return Err("Timestamp minutes and seconds must be below 60".into());
        }
        let frac_raw = cap.get(4).map(|m| m.as_str()).unwrap_or("0");
        let padded = format!("{frac_raw:0<3}");
        let millis: u64 = padded[..3].parse().unwrap_or(0);
        (hours * 3600 + minutes * 60 + secs) as f64 + (millis as f64 / 1000.0)
    } else if let Some(cap) = SECONDS_RE.captures(raw) {
        cap.get(1)
            .and_then(|m| m.as_str().parse::<f64>().ok())
            .ok_or_else(|| "Use MM:SS or HH:MM:SS for timestamps".to_string())?
    } else {
        return Err("Use MM:SS or HH:MM:SS for timestamps".into());
    };

    if !(0.0..=86400.0).contains(&seconds) {
        return Err("Timestamp must be between 0:00 and 24:00:00".into());
    }
    Ok(Some((seconds * 1000.0).round() / 1000.0))
}

pub fn validate_clip_range(
    start_time: Option<&str>,
    end_time: Option<&str>,
) -> std::result::Result<(Option<f64>, Option<f64>), String> {
    let start = parse_timestamp(start_time)?;
    let end = parse_timestamp(end_time)?;
    if let (Some(s), Some(e)) = (start, end) {
        if s >= e {
            return Err("Start time must be before end time".into());
        }
    }
    Ok((start, end))
}

pub fn normalize_preset(
    preset: Option<&str>,
    social_bypass: bool,
    audio: bool,
) -> std::result::Result<Option<String>, String> {
    if social_bypass && !audio {
        return Ok(Some("social_bypass".into()));
    }
    let Some(p) = preset
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "none")
    else {
        return Ok(None);
    };
    if !PRESET_CHOICES.contains(&p) {
        return Err("Unknown edit preset".into());
    }
    Ok(Some(p.to_string()))
}

pub fn preset_output_ext(preset: &str) -> &'static str {
    match preset {
        "audio_norm" => ".m4a",
        "audio_lossless" => ".flac",
        _ => ".mp4",
    }
}

pub fn preset_ffmpeg_args(
    preset: &str,
    src: &Path,
    dst: &Path,
) -> std::result::Result<Vec<String>, String> {
    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        src.to_string_lossy().into_owned(),
    ];
    match preset {
        "edit_ready" => {
            args.extend(
                [
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-crf",
                    "18",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                    "-movflags",
                    "+faststart",
                ]
                .into_iter()
                .map(str::to_string),
            );
        }
        "audio_norm" => {
            args.extend(
                [
                    "-vn",
                    "-af",
                    "loudnorm=I=-14:TP=-1.5:LRA=11",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                ]
                .into_iter()
                .map(str::to_string),
            );
        }
        "audio_lossless" => {
            args.extend(["-vn", "-c:a", "flac"].into_iter().map(str::to_string));
        }
        "social_bypass" => {
            args.extend(
                [
                    "-vf",
                    "fps=30",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-crf",
                    "20",
                    "-profile:v",
                    "high",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "128k",
                    "-movflags",
                    "+faststart",
                    "-map_metadata",
                    "-1",
                ]
                .into_iter()
                .map(str::to_string),
            );
        }
        _ => return Err("Unknown edit preset".into()),
    }
    args.push(dst.to_string_lossy().into_owned());
    Ok(args)
}

pub fn format_audio_filename(
    template: &str,
    title: Option<&str>,
    artist: Option<&str>,
    album: Option<&str>,
    track_number: Option<u32>,
    ext: &str,
    playlist: bool,
) -> String {
    let chosen = if template.trim().is_empty() {
        AUDIO_FILENAME_TEMPLATES[1]
    } else {
        template.trim()
    };
    let clean_title = title.map(str::trim).unwrap_or("");
    let clean_artist = artist.map(str::trim).unwrap_or("");
    let clean_album = album.map(str::trim).unwrap_or("");
    let track_str = track_number
        .filter(|&n| n > 0)
        .map(|n| format!("{n:02}"))
        .unwrap_or_default();

    let mut name = chosen
        .replace("{track}", &track_str)
        .replace("{artist}", clean_artist)
        .replace("{title}", clean_title)
        .replace("{album}", clean_album);

    name = UNKNOWN_TOKEN_RE.replace_all(&name, "").into_owned();
    name = EMPTY_PARENS_RE.replace_all(&name, "").into_owned();
    name = DOUBLE_DASH_RE.replace_all(&name, " - ").into_owned();
    name = EDGE_DASH_RE.replace_all(&name, "").into_owned();

    let mut final_name = sanitize_name(&name);
    if final_name.is_empty() {
        final_name = sanitize_name(clean_title);
    }
    if final_name.is_empty() {
        final_name = "Untitled".into();
    }
    if playlist && !track_str.is_empty() && !chosen.contains("{track}") {
        final_name = format!("{track_str} - {final_name}");
    }

    let clean_ext = ext.trim().trim_start_matches('.');
    if clean_ext.is_empty() {
        final_name
    } else {
        format!("{final_name}.{clean_ext}")
    }
}

pub fn locate_binary(env_override: Option<&str>, names: &[&str]) -> Option<PathBuf> {
    if let Some(key) = env_override {
        if let Ok(val) = std::env::var(key) {
            let p = PathBuf::from(val.trim());
            if p.is_file() {
                return Some(p);
            }
        }
    }

    let mut candidate_dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidate_dirs.push(dir.to_path_buf());
            candidate_dirs.push(dir.join("sidecars").join("bin"));
            candidate_dirs.push(dir.join("..").join("sidecars").join("bin"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidate_dirs.push(cwd.join("sidecars").join("bin"));
        candidate_dirs.push(cwd.join("..").join("sidecars").join("bin"));
    }
    let manifest_sidecar = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("sidecars")
        .join("bin");
    candidate_dirs.push(manifest_sidecar);

    for dir in candidate_dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

pub fn locate_ffmpeg() -> Option<PathBuf> {
    #[cfg(windows)]
    let names = &["ffmpeg.exe", "ffmpeg"];
    #[cfg(not(windows))]
    let names = &["ffmpeg"];
    locate_binary(Some("FFMPEG_PATH"), names)
}

pub fn locate_ytdlp() -> Option<PathBuf> {
    crate::yt_dlp_manager::locate_ytdlp_default()
}

pub fn configure_subprocess_command(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    cmd.kill_on_drop(true)
        .env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub async fn run_ffmpeg_postprocess(
    path: &Path,
    preset: &str,
) -> std::result::Result<PathBuf, String> {
    let ffmpeg = locate_ffmpeg().ok_or_else(|| {
        "FFmpeg was not found. Reinstall the app or add FFmpeg to PATH.".to_string()
    })?;
    let ext = preset_output_ext(preset);
    let final_path = path.with_extension(ext.trim_start_matches('.'));
    let temp_path = PathBuf::from(format!("{}.preset{ext}", path.to_string_lossy()));
    let args = preset_ffmpeg_args(preset, path, &temp_path)?;

    let mut cmd = configure_subprocess_command(&ffmpeg);
    cmd.args(&args);
    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn FFmpeg: {e}"))?;

    let job = ChildJob::new();
    if let (Some(ref j), Some(pid)) = (&job, child.id()) {
        j.assign_pid(pid);
    }

    let output = tokio::time::timeout(
        std::time::Duration::from_secs(900),
        child.wait_with_output(),
    )
    .await
    .map_err(|_| {
        if let Some(ref j) = job {
            j.terminate();
        }
        "FFmpeg post-processing timed out".to_string()
    })?
    .map_err(|e| format!("FFmpeg execution failed: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stderr.lines().last().unwrap_or("unknown error").trim();
        let _ = tokio::fs::remove_file(&temp_path).await;
        return Err(format!("FFmpeg post-processing failed: {last}"));
    }
    if !temp_path.is_file() {
        return Err("FFmpeg did not produce an output file".into());
    }
    tokio::fs::rename(&temp_path, &final_path)
        .await
        .map_err(|e| format!("Failed to save post-processed file: {e}"))?;
    if path != final_path {
        let _ = tokio::fs::remove_file(path).await;
    }
    Ok(final_path)
}
