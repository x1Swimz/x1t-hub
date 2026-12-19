//! Locate and run `ffmpeg` / `ffprobe` safely with Windows Job Objects and `CREATE_NO_WINDOW`.

use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use x1t_core::win_job::ChildJob;
use x1t_core::{Result, X1tError};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CANCEL_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct FFmpegPaths {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub version: String,
}

fn exe_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

pub fn managed_bin_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
        });

    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local/share")
        });

    base.join("FPSPatcherStudio").join("bin")
}

fn bundled_bin_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("bin"));
            dirs.push(parent.join("sidecars").join("bin"));
            if let Some(p1) = parent.parent() {
                dirs.push(p1.join("sidecars").join("bin"));
                dirs.push(p1.join("bin"));
                if let Some(p2) = p1.parent() {
                    dirs.push(p2.join("sidecars").join("bin"));
                    if let Some(p3) = p2.parent() {
                        dirs.push(p3.join("sidecars").join("bin"));
                    }
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("sidecars").join("bin"));
        dirs.push(cwd.join("..").join("sidecars").join("bin"));
        dirs.push(cwd.join("bin"));
    }
    dirs
}

fn find_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn candidate_pairs(custom_dir: Option<&Path>) -> Vec<(PathBuf, PathBuf)> {
    let ff_name = exe_name("ffmpeg");
    let fp_name = exe_name("ffprobe");
    let mut dirs = Vec::new();
    if let Some(dir) = custom_dir {
        if !dir.as_os_str().is_empty() {
            dirs.push(dir.to_path_buf());
        }
    }
    dirs.extend(bundled_bin_dirs());
    dirs.push(managed_bin_dir());

    let mut pairs: Vec<(PathBuf, PathBuf)> = dirs
        .into_iter()
        .map(|d| (d.join(&ff_name), d.join(&fp_name)))
        .collect();

    let probe = find_in_path(&fp_name);
    if let Some(ref fp) = probe {
        if let Some(parent) = fp.parent() {
            pairs.push((parent.join(&ff_name), fp.clone()));
        }
    }
    if let (Some(ff), Some(fp)) = (find_in_path(&ff_name), probe) {
        pairs.push((ff, fp));
    }
    pairs
}

fn run_on_tokio<F, T>(fut: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>> + Send,
    T: Send,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| {
            let handle = s.spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(X1tError::Io)?;
                rt.block_on(fut)
            });
            match handle.join() {
                Ok(res) => res,
                Err(_) => Err(X1tError::FileOrPatch(
                    "async helper thread failed unexpectedly".into(),
                )),
            }
        })
    } else {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(X1tError::Io)?;
        rt.block_on(fut)
    }
}

fn configure_command(binary: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

async fn get_version_async(binary: &Path) -> Option<String> {
    if !binary.is_file() {
        return None;
    }
    let mut cmd = configure_command(binary, &["-hide_banner", "-version"]);
    let child = cmd.spawn().ok()?;
    let job = ChildJob::new();
    if let (Some(ref j), Some(pid)) = (&job, child.id()) {
        j.assign_pid(pid);
    }
    let out = match tokio::time::timeout(Duration::from_secs(10), child.wait_with_output()).await {
        Ok(Ok(o)) => o,
        _ => {
            if let Some(ref j) = job {
                j.terminate();
            }
            return None;
        }
    };
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn get_version(binary: &Path) -> Option<String> {
    run_on_tokio(async move { Ok(get_version_async(binary).await) })
        .ok()
        .flatten()
}

/// Locate `ffmpeg` and `ffprobe` executables on disk without spawning `-version` subprocesses.
pub fn locate_ffmpeg_paths(custom_dir: Option<&Path>) -> Option<FFmpegPaths> {
    let mut seen = HashSet::new();
    for (ffmpeg, ffprobe) in candidate_pairs(custom_dir) {
        let key = (ffmpeg.clone(), ffprobe.clone());
        if !seen.insert(key) || !ffmpeg.is_file() || !ffprobe.is_file() {
            continue;
        }
        return Some(FFmpegPaths {
            ffmpeg,
            ffprobe,
            version: String::new(),
        });
    }
    None
}

pub fn locate_ffmpeg(custom_dir: Option<&Path>) -> Result<FFmpegPaths> {
    run_on_tokio(locate_ffmpeg_async(custom_dir))
}

pub async fn locate_ffmpeg_async(custom_dir: Option<&Path>) -> Result<FFmpegPaths> {
    let mut seen = HashSet::new();
    for (ffmpeg, ffprobe) in candidate_pairs(custom_dir) {
        let key = (ffmpeg.clone(), ffprobe.clone());
        if !seen.insert(key) || !ffmpeg.is_file() || !ffprobe.is_file() {
            continue;
        }
        if let (Some(version), Some(_)) = (
            get_version_async(&ffmpeg).await,
            get_version_async(&ffprobe).await,
        ) {
            return Ok(FFmpegPaths {
                ffmpeg,
                ffprobe,
                version,
            });
        }
    }

    let mut details = Vec::new();
    if let Some(dir) = custom_dir {
        if !dir.as_os_str().is_empty() {
            details.push(format!("custom directory '{}'", dir.display()));
        }
    }
    details.push("bundled 'sidecars/bin/' or 'bin/' directory".into());
    details.push(format!(
        "auto-download directory '{}'",
        managed_bin_dir().display()
    ));
    details.push("system PATH".into());
    Err(X1tError::FileOrPatch(format!(
        "FFmpeg not found (checked: {}). Please install FFmpeg (both ffmpeg and ffprobe), \
         add it to PATH, place the executables in 'sidecars/bin/', or select the folder in Settings.",
        details.join("; ")
    )))
}

pub fn parse_extra_ffmpeg_args(text: &str) -> Result<Vec<String>> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    if text.contains('\0') {
        return Err(X1tError::FileOrPatch(
            "Extra FFmpeg arguments contain a NUL byte.".into(),
        ));
    }

    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            in_token = true;
            continue;
        }
        if in_double {
            if ch == '"' {
                in_double = false;
            } else if ch == '\\' {
                if let Some(&next) = chars.peek() {
                    if matches!(next, '"' | '\\' | '$' | '`') {
                        chars.next();
                        current.push(next);
                    } else {
                        current.push('\\');
                    }
                } else {
                    return Err(X1tError::FileOrPatch(
                        "Invalid extra FFmpeg arguments: trailing backslash".into(),
                    ));
                }
            } else {
                current.push(ch);
            }
            in_token = true;
            continue;
        }

        match ch {
            '\'' => {
                in_single = true;
                in_token = true;
            }
            '"' => {
                in_double = true;
                in_token = true;
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    in_token = true;
                } else {
                    return Err(X1tError::FileOrPatch(
                        "Invalid extra FFmpeg arguments: trailing backslash".into(),
                    ));
                }
            }
            c if c.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            c => {
                current.push(c);
                in_token = true;
            }
        }
    }

    if in_single || in_double {
        return Err(X1tError::FileOrPatch(
            "Invalid extra FFmpeg arguments: unclosed quote".into(),
        ));
    }
    if in_token {
        tokens.push(current);
    }

    let mut reserved: Vec<String> = tokens
        .iter()
        .filter(|tok| matches!(tok.as_str(), "-i" | "-y" | "-n") || tok.starts_with("-i="))
        .cloned()
        .collect();
    reserved.sort();
    reserved.dedup();
    if !reserved.is_empty() {
        return Err(X1tError::FileOrPatch(format!(
            "Extra FFmpeg arguments may not override the app's input/output: {}",
            reserved.join(", ")
        )));
    }

    Ok(tokens)
}

pub fn run_ffprobe_json(ffprobe: &Path, args: &[&str], timeout_secs: f64) -> Result<Value> {
    run_on_tokio(run_ffprobe_json_async(ffprobe, args, timeout_secs))
}

pub async fn run_ffprobe_json_async(
    ffprobe: &Path,
    args: &[&str],
    timeout_secs: f64,
) -> Result<Value> {
    if !ffprobe.is_file() {
        return Err(X1tError::FileOrPatch(format!(
            "Executable not found: {}",
            ffprobe.display()
        )));
    }
    let mut full_args = Vec::with_capacity(args.len() + 4);
    full_args.extend(["-v", "error", "-print_format", "json"]);
    full_args.extend_from_slice(args);

    let mut cmd = configure_command(ffprobe, &full_args);
    let child = cmd
        .spawn()
        .map_err(|e| X1tError::FileOrPatch(format!("ffprobe failed to run: {e}")))?;
    let job = ChildJob::new();
    if let (Some(ref j), Some(pid)) = (&job, child.id()) {
        j.assign_pid(pid);
    }

    let timeout_dur = Duration::from_secs_f64(timeout_secs.max(0.5));
    let out = match tokio::time::timeout(timeout_dur, child.wait_with_output()).await {
        Ok(res) => res.map_err(|e| X1tError::FileOrPatch(format!("ffprobe failed: {e}")))?,
        Err(_) => {
            if let Some(ref j) = job {
                j.terminate();
            }
            return Err(X1tError::FileOrPatch(format!(
                "ffprobe timed out after {timeout_secs}s"
            )));
        }
    };

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let msg = if stderr.is_empty() {
            format!("ffprobe exited with {}", out.status)
        } else {
            stderr
        };
        return Err(X1tError::FileOrPatch(msg));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let body = if stdout.trim().is_empty() {
        "{}"
    } else {
        stdout.as_ref()
    };
    serde_json::from_str::<Value>(body)
        .map_err(|e| X1tError::FileOrPatch(format!("Invalid ffprobe JSON: {e}")))
}

pub fn run_ffmpeg_capture(ffmpeg: &Path, args: &[&str], timeout_secs: f64) -> Result<String> {
    run_on_tokio(async move {
        if !ffmpeg.is_file() {
            return Err(X1tError::FileOrPatch(format!(
                "Executable not found: {}",
                ffmpeg.display()
            )));
        }
        let mut cmd = configure_command(ffmpeg, args);
        let child = cmd
            .spawn()
            .map_err(|e| X1tError::FileOrPatch(format!("ffmpeg failed to run: {e}")))?;
        let job = ChildJob::new();
        if let (Some(ref j), Some(pid)) = (&job, child.id()) {
            j.assign_pid(pid);
        }
        let timeout_dur = Duration::from_secs_f64(timeout_secs.max(1.0));
        let out = match tokio::time::timeout(timeout_dur, child.wait_with_output()).await {
            Ok(res) => res.map_err(|e| X1tError::FileOrPatch(format!("ffmpeg failed: {e}")))?,
            Err(_) => {
                if let Some(ref j) = job {
                    j.terminate();
                }
                return Err(X1tError::FileOrPatch("ffmpeg timed out".into()));
            }
        };
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    })
}

pub fn run_ffmpeg_streaming<FLine>(
    ffmpeg: &Path,
    args: &[String],
    mut on_line: FLine,
    cancel: Option<&AtomicBool>,
    force: Option<&AtomicBool>,
) -> Result<i32>
where
    FLine: FnMut(bool, &str),
{
    if !ffmpeg.is_file() {
        return Err(X1tError::FileOrPatch(format!(
            "Executable not found: {}",
            ffmpeg.display()
        )));
    }
    let ffmpeg_owned = ffmpeg.to_path_buf();
    let args_owned = args.to_vec();

    let (tx, rx) = std::sync::mpsc::channel::<(bool, String)>();
    let res = std::thread::scope(|s| {
        let runner = s.spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(X1tError::Io)?;
            rt.block_on(async move {
                let mut cmd = Command::new(&ffmpeg_owned);
                cmd.args(&args_owned)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                #[cfg(windows)]
                {
                    cmd.creation_flags(CREATE_NO_WINDOW);
                }

                let mut child = cmd
                    .spawn()
                    .map_err(|e| X1tError::FileOrPatch(format!("ffmpeg failed to run: {e}")))?;
                let job = ChildJob::new();
                if let (Some(ref j), Some(pid)) = (&job, child.id()) {
                    j.assign_pid(pid);
                }

                let stdout_task = child.stdout.take().map(|stdout| {
                    let tx_out = tx.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(stdout).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            let clean = line.trim_end_matches(&['\r', '\n'][..]).to_string();
                            if !clean.is_empty() && tx_out.send((true, clean)).is_err() {
                                break;
                            }
                        }
                    })
                });
                let stderr_task = child.stderr.take().map(|stderr| {
                    let tx_err = tx.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(stderr).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            let clean = line.trim_end_matches(&['\r', '\n'][..]).to_string();
                            if !clean.is_empty() && tx_err.send((false, clean)).is_err() {
                                break;
                            }
                        }
                    })
                });
                drop(tx);

                let mut cancelled = false;
                let mut cancel_deadline: Option<Instant> = None;
                let exit_code: i32;

                loop {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        if !cancelled {
                            cancelled = true;
                            if let Some(ref j) = job {
                                j.terminate();
                            }
                            let _ = child.start_kill();
                            cancel_deadline = Some(Instant::now() + CANCEL_GRACE);
                        }
                        let forced = force.is_some_and(|f| f.load(Ordering::Relaxed));
                        if forced || cancel_deadline.is_some_and(|d| Instant::now() >= d) {
                            if let Some(ref j) = job {
                                j.terminate();
                            }
                            let _ = child.kill().await;
                            break;
                        }
                    }

                    match child.try_wait() {
                        Ok(Some(status)) => {
                            exit_code = status.code().unwrap_or(1);
                            if let Some(t) = stdout_task {
                                let _ = t.await;
                            }
                            if let Some(t) = stderr_task {
                                let _ = t.await;
                            }
                            if cancelled {
                                return Err(X1tError::Cancelled);
                            }
                            return Ok(exit_code);
                        }
                        Ok(None) => {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        Err(e) => {
                            if let Some(ref j) = job {
                                j.terminate();
                            }
                            return Err(X1tError::Io(e));
                        }
                    }
                }

                if let Some(t) = stdout_task {
                    let _ = t.await;
                }
                if let Some(t) = stderr_task {
                    let _ = t.await;
                }
                Err(X1tError::Cancelled)
            })
        });

        for (is_stdout, line) in rx {
            on_line(is_stdout, &line);
        }

        match runner.join() {
            Ok(r) => r,
            Err(_) => Err(X1tError::FileOrPatch("ffmpeg runner thread failed".into())),
        }
    });

    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_args_rejects_reserved_and_unclosed() {
        assert_eq!(
            parse_extra_ffmpeg_args("").expect("empty"),
            Vec::<String>::new()
        );
        assert_eq!(
            parse_extra_ffmpeg_args("-movflags +faststart -metadata 'title=hi world'")
                .expect("valid"),
            vec!["-movflags", "+faststart", "-metadata", "title=hi world"]
        );
        assert!(parse_extra_ffmpeg_args("-i foo.mp4").is_err());
        assert!(parse_extra_ffmpeg_args("-i=foo.mp4").is_err());
        assert!(parse_extra_ffmpeg_args("-y").is_err());
        assert!(parse_extra_ffmpeg_args("-metadata \"unclosed").is_err());
        assert!(parse_extra_ffmpeg_args("a\0b").is_err());
    }
}
