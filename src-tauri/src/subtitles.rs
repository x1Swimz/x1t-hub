use crate::batch_queue::BatchQueueManager;
use crate::blur_tools::BlurJobManager;
use crate::fps_tools::{self, shell_path};
use crate::ud::CREATE_NO_WINDOW;
use crate::video_tools::{read_tail_bytes, run_ffmpeg_managed};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tauri::AppHandle;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleConfig {
    pub model_path: String,
    pub whisper_bin: Option<String>,
    pub language: String,
    pub burn_in: bool,
    pub font_name: Option<String>,
    pub fonts_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WhisperRuntimeStatus {
    pub binary_path: Option<String>,
    pub model_exists: bool,
    pub model_path: String,
    pub recommended_models_dir: String,
}

fn home_whisper_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".x1t-hub").join("whisper")
}

pub fn recommended_models_dir() -> PathBuf {
    home_whisper_dir().join("models")
}

pub fn resolve_whisper_binary(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let dir = home_whisper_dir();
    for name in ["whisper-cli.exe", "main.exe", "whisper-cli", "main"] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for folder in std::env::split_paths(&path_var) {
        for name in [
            "whisper-cli.exe",
            "whisper-cpp.exe",
            "main.exe",
            "whisper-cli",
            "whisper-cpp",
            "main",
        ] {
            let candidate = folder.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn check_whisper_status(
    model_path: Option<&str>,
    whisper_bin: Option<&str>,
) -> WhisperRuntimeStatus {
    let raw_model = model_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            recommended_models_dir()
                .join("ggml-small.bin")
                .to_string_lossy()
                .into_owned()
        });
    let model_exists = Path::new(&raw_model).is_file();
    let binary_path = resolve_whisper_binary(whisper_bin).map(|p| p.to_string_lossy().into_owned());
    WhisperRuntimeStatus {
        binary_path,
        model_exists,
        model_path: raw_model,
        recommended_models_dir: recommended_models_dir().to_string_lossy().into_owned(),
    }
}

pub fn validate_subtitle_config(cfg: &SubtitleConfig) -> Result<(), String> {
    let model = cfg.model_path.trim();
    if model.is_empty() {
        return Err(
            "Select a local Whisper ggml model file first (e.g. ggml-small.bin)".to_string(),
        );
    }
    if !Path::new(model).is_file() {
        return Err(format!("Whisper model file not found: {model}"));
    }
    Ok(())
}

/// Escape a filesystem path for FFmpeg's libass `subtitles` filter argument.
pub fn escape_ffmpeg_subtitle_path(path: &Path) -> String {
    let fwd = path.to_string_lossy().replace('\\', "/");
    let mut out = String::with_capacity(fwd.len() + 8);
    for ch in fwd.chars() {
        match ch {
            ':' | '\'' | '[' | ']' | ',' | ';' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

pub fn build_burn_subtitles_filter(
    srt_path: &Path,
    font_name: Option<&str>,
    fonts_dir: Option<&str>,
) -> String {
    let mut filter = format!("subtitles='{}'", escape_ffmpeg_subtitle_path(srt_path));
    if let Some(dir) = fonts_dir.map(str::trim).filter(|s| !s.is_empty()) {
        filter.push_str(&format!(
            ":fontsdir='{}'",
            escape_ffmpeg_subtitle_path(Path::new(dir))
        ));
    }
    if let Some(font) = font_name.map(str::trim).filter(|s| !s.is_empty()) {
        let safe_font: String = font
            .chars()
            .filter(|c| !matches!(c, '\'' | ':' | ',' | ';' | '[' | ']' | '\\'))
            .collect();
        if !safe_font.is_empty() {
            filter.push_str(&format!(":force_style='FontName={safe_font}'"));
        }
    }
    filter
}

pub fn build_extract_wav_args(input: &Path, wav_out: &Path) -> Vec<String> {
    vec![
        "-y".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-vn".into(),
        "-acodec".into(),
        "pcm_s16le".into(),
        "-ar".into(),
        "16000".into(),
        "-ac".into(),
        "1".into(),
        wav_out.to_string_lossy().into_owned(),
    ]
}

pub fn build_whisper_args(
    model_path: &Path,
    wav_path: &Path,
    out_prefix: &Path,
    language: &str,
) -> Vec<String> {
    let lang = match language.trim().to_ascii_lowercase().as_str() {
        "th" | "en" | "auto" => language.trim().to_ascii_lowercase(),
        _ => "auto".to_string(),
    };
    vec![
        "-m".into(),
        model_path.to_string_lossy().into_owned(),
        "-f".into(),
        wav_path.to_string_lossy().into_owned(),
        "-l".into(),
        lang,
        "-osrt".into(),
        "-of".into(),
        out_prefix.to_string_lossy().into_owned(),
    ]
}

pub fn build_burn_in_args(
    input: &Path,
    srt_path: &Path,
    output: &Path,
    font_name: Option<&str>,
    fonts_dir: Option<&str>,
) -> Vec<String> {
    vec![
        "-y".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-vf".into(),
        build_burn_subtitles_filter(srt_path, font_name, fonts_dir),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-crf".into(),
        "20".into(),
        "-c:a".into(),
        "copy".into(),
        output.to_string_lossy().into_owned(),
    ]
}

fn run_whisper_managed(
    whisper_bin: &Path,
    args: &[String],
    manager: &BlurJobManager,
) -> Result<(), String> {
    let mut cmd = Command::new(shell_path(whisper_bin));
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn whisper binary: {e}"))?;
    let pid = child.id();
    manager.register_pid(pid);
    let stdout_handle = child.stdout.take().map(|mut s| {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut s, &mut std::io::sink());
        })
    });
    let stderr_handle = child
        .stderr
        .take()
        .map(|s| std::thread::spawn(move || read_tail_bytes(s, 16 * 1024)));
    let status = child.wait();
    manager.unregister_pid(pid);
    let _ = stdout_handle.and_then(|h| h.join().ok());
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let status = status.map_err(|e| format!("Whisper wait error: {e}"))?;
    if manager.is_cancelled() {
        return Err("Cancelled".to_string());
    }
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_bytes);
        let tail = stderr.lines().rev().take(4).collect::<Vec<_>>().join(" | ");
        return Err(format!("Whisper failed: {tail}"));
    }
    Ok(())
}

fn sibling_with_suffix_ext(input: &Path, suffix: &str, ext: &str) -> PathBuf {
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("output");
    parent.join(format!("{stem}{suffix}.{ext}"))
}

pub(crate) fn partial_output_path(final_path: &Path, tag: &str) -> PathBuf {
    let parent = final_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("output");
    let ext = final_path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("mp4");
    parent.join(format!(".{stem}.{tag}.part.{ext}"))
}

pub(crate) struct RemovePartialOnDrop(pub(crate) PathBuf);

impl Drop for RemovePartialOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(crate) fn finalize_partial_file(partial: &Path, final_path: &Path) -> Result<(), String> {
    if final_path.exists() {
        let _ = std::fs::remove_file(final_path);
    }
    std::fs::rename(partial, final_path)
        .map_err(|e| format!("Failed to finalize output {}: {e}", final_path.display()))
}

pub fn run_subtitle_job(
    app: &AppHandle,
    queue: &BatchQueueManager,
    blur_mgr: &BlurJobManager,
    job_id: &str,
    input: &Path,
    cfg: &SubtitleConfig,
) -> Result<Option<String>, String> {
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", input.display()));
    }
    validate_subtitle_config(cfg)?;
    let whisper_bin = resolve_whisper_binary(cfg.whisper_bin.as_deref())
        .ok_or_else(|| "whisper-cli binary not found in ~/.x1t-hub/whisper or PATH".to_string())?;

    let _guard = blur_mgr.begin_render()?;
    blur_mgr.reset_cancel();

    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;

    let wav_path = std::env::temp_dir().join(format!("x1t_sub_{job_id}.wav"));
    queue.register_temp_path(job_id, wav_path.clone());

    let wav_args = build_extract_wav_args(input, &wav_path);
    run_ffmpeg_managed(&ff_paths.ffmpeg, &wav_args, blur_mgr)?;

    let out_prefix = input
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(input.file_stem().unwrap_or_default());
    let srt_path = sibling_with_suffix_ext(input, "", "srt");
    let whisper_args = build_whisper_args(
        Path::new(&cfg.model_path),
        &wav_path,
        &out_prefix,
        &cfg.language,
    );
    run_whisper_managed(&whisper_bin, &whisper_args, blur_mgr)?;

    if !srt_path.is_file() {
        return Err(format!("Whisper did not generate {}", srt_path.display()));
    }

    if cfg.burn_in {
        let ext = input
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("mp4");
        let burned_out = sibling_with_suffix_ext(input, "_sub", ext);
        let burn_args = build_burn_in_args(
            input,
            &srt_path,
            &burned_out,
            cfg.font_name.as_deref(),
            cfg.fonts_dir.as_deref(),
        );
        run_ffmpeg_managed(&ff_paths.ffmpeg, &burn_args, blur_mgr)?;
        Ok(Some(burned_out.to_string_lossy().into_owned()))
    } else {
        Ok(Some(srt_path.to_string_lossy().into_owned()))
    }
}

pub fn burn_srt_into_video(
    app: &AppHandle,
    blur_mgr: &BlurJobManager,
    video_path: &Path,
    srt_path: &Path,
    font_name: Option<&str>,
    fonts_dir: Option<&str>,
) -> Result<String, String> {
    if !video_path.is_file() {
        return Err(format!("Video file not found: {}", video_path.display()));
    }
    if !srt_path.is_file() {
        return Err(format!("SRT file not found: {}", srt_path.display()));
    }
    let _guard = blur_mgr.begin_render()?;
    blur_mgr.reset_cancel();

    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;
    let ext = video_path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("mp4");
    let burned_out = sibling_with_suffix_ext(video_path, "_sub", ext);
    let args = build_burn_in_args(video_path, srt_path, &burned_out, font_name, fonts_dir);
    run_ffmpeg_managed(&ff_paths.ffmpeg, &args, blur_mgr)?;
    Ok(burned_out.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_srt_path_escaping_and_filter() {
        let p = Path::new(r"C:\Users\Video's [1]\thai,sub;test.srt");
        let escaped = escape_ffmpeg_subtitle_path(p);
        assert_eq!(escaped, r"C\:/Users/Video\'s \[1\]/thai\,sub\;test.srt");

        let filter =
            build_burn_subtitles_filter(p, Some("Noto Sans Thai"), Some(r"C:\Windows\Fonts"));
        assert_eq!(
            filter,
            r"subtitles='C\:/Users/Video\'s \[1\]/thai\,sub\;test.srt':fontsdir='C\:/Windows/Fonts':force_style='FontName=Noto Sans Thai'"
        );
    }

    #[test]
    fn wav_and_whisper_arg_builders() {
        let wav_args = build_extract_wav_args(Path::new("clip.mp4"), Path::new("tmp.wav"));
        assert_eq!(
            wav_args,
            vec![
                "-y",
                "-i",
                "clip.mp4",
                "-vn",
                "-acodec",
                "pcm_s16le",
                "-ar",
                "16000",
                "-ac",
                "1",
                "tmp.wav"
            ]
        );

        let w_args = build_whisper_args(
            Path::new("ggml-small.bin"),
            Path::new("tmp.wav"),
            Path::new("out/clip"),
            "th",
        );
        assert_eq!(
            w_args,
            vec![
                "-m",
                "ggml-small.bin",
                "-f",
                "tmp.wav",
                "-l",
                "th",
                "-osrt",
                "-of",
                "out/clip"
            ]
        );

        let fallback = build_whisper_args(
            Path::new("ggml-small.bin"),
            Path::new("tmp.wav"),
            Path::new("out/clip"),
            "invalid",
        );
        assert_eq!(fallback[5], "auto");
    }
}
