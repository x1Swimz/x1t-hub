use crate::settings::{build_audio_timescale_filter, build_encoder_args, BlurSettings};
use crate::BlurError;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Source of decoded RGB24 frames (FFmpeg rawvideo pipe in Option B; swappable with `ffmpeg-next`).
pub trait FrameSource: Send {
    fn width(&self) -> usize;
    fn height(&self) -> usize;
    fn read_frame(&mut self, buf: &mut [u8]) -> Result<bool, BlurError>;
    fn finish(self: Box<Self>) -> Result<(), BlurError>;
}

/// Configuration for Smooth Frame rawvideo decoding (supports optional CFR normalization).
#[derive(Debug, Clone)]
pub struct SmoothDecodeConfig {
    pub gpu_decoding: bool,
    pub gpu_type: String,
    pub cfr_fps: Option<f64>,
}

/// Audio stream strategy for Smooth Frame encoding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SmoothAudioPlan {
    Passthrough,
    Mute,
    Stretch { ratio: f64, sample_rate: u32 },
}

/// Configuration for Smooth Frame rawvideo encoding.
#[derive(Debug, Clone)]
pub struct SmoothEncodeConfig {
    pub out_fps: f64,
    pub has_audio: bool,
    pub audio: SmoothAudioPlan,
    pub gpu_type: String,
    pub codec: String,
    pub quality: u32,
    pub encode_profile: String,
    pub preset: String,
}

/// Destination for final RGB24 frames (FFmpeg rawvideo pipe + audio mux in Option B).
pub trait FrameSink: Send {
    fn write_frame(&mut self, buf: &[u8]) -> Result<(), BlurError>;
    fn finish(self: Box<Self>) -> Result<(), BlurError>;
}

fn new_bg_command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn split_cli_tokens(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

pub struct FfmpegPipeSource {
    width: usize,
    height: usize,
    child: Option<Child>,
    stdout: Option<BufReader<std::process::ChildStdout>>,
    stderr_handle: Option<std::thread::JoinHandle<String>>,
}

impl FfmpegPipeSource {
    pub fn spawn(
        ffmpeg_path: &Path,
        input: &Path,
        width: usize,
        height: usize,
        settings: &BlurSettings,
        on_pid: impl FnOnce(u32),
    ) -> Result<Self, BlurError> {
        let mut cmd = new_bg_command(ffmpeg_path);
        cmd.args(["-v", "error"]);
        if settings.gpu_decoding {
            match settings.gpu_type.trim().to_ascii_lowercase().as_str() {
                "nvidia" => {
                    cmd.args(["-hwaccel", "cuda"]);
                }
                _ => {
                    cmd.args(["-hwaccel", "d3d11va"]);
                }
            }
        }
        cmd.arg("-i").arg(input);

        if settings.timescale
            && settings.input_timescale > 0.0
            && (settings.input_timescale - 1.0).abs() > 1e-6
        {
            cmd.args(["-vf", &format!("setpts={}*PTS", settings.input_timescale)]);
        }

        cmd.args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-fps_mode",
            "passthrough",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| BlurError::Subprocess(format!("failed to start FFmpeg decode: {e}")))?;
        on_pid(child.id());

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| BlurError::Subprocess("missing FFmpeg decode stdout".into()))?;
        let stderr = child.stderr.take();
        let stderr_handle = stderr.map(|err| {
            std::thread::spawn(move || {
                let mut s = String::new();
                let mut r = BufReader::new(err);
                let _ = r.read_to_string(&mut s);
                s
            })
        });

        Ok(Self {
            width,
            height,
            child: Some(child),
            stdout: Some(BufReader::with_capacity(width * height * 3 * 2, stdout)),
            stderr_handle,
        })
    }

    pub fn spawn_smooth(
        ffmpeg_path: &Path,
        input: &Path,
        width: usize,
        height: usize,
        cfg: &SmoothDecodeConfig,
        on_pid: impl FnOnce(u32),
    ) -> Result<Self, BlurError> {
        let mut cmd = new_bg_command(ffmpeg_path);
        cmd.args(["-v", "error"]);
        if cfg.gpu_decoding {
            match cfg.gpu_type.trim().to_ascii_lowercase().as_str() {
                "nvidia" => {
                    cmd.args(["-hwaccel", "cuda"]);
                }
                _ => {
                    cmd.args(["-hwaccel", "d3d11va"]);
                }
            }
        }
        cmd.arg("-i").arg(input);

        if let Some(cfr) = cfg.cfr_fps.filter(|f| f.is_finite() && *f > 0.0) {
            cmd.args(["-vf", &format!("fps={cfr:.6}"), "-fps_mode", "cfr"]);
        } else {
            cmd.args(["-fps_mode", "passthrough"]);
        }

        cmd.args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| BlurError::Subprocess(format!("failed to start FFmpeg decode: {e}")))?;
        on_pid(child.id());

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| BlurError::Subprocess("missing FFmpeg decode stdout".into()))?;
        let stderr = child.stderr.take();
        let stderr_handle = stderr.map(|err| {
            std::thread::spawn(move || {
                let mut s = String::new();
                let mut r = BufReader::new(err);
                let _ = r.read_to_string(&mut s);
                s
            })
        });

        Ok(Self {
            width,
            height,
            child: Some(child),
            stdout: Some(BufReader::with_capacity(width * height * 3 * 2, stdout)),
            stderr_handle,
        })
    }
}

impl Drop for FfmpegPipeSource {
    fn drop(&mut self) {
        drop(self.stdout.take());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(h) = self.stderr_handle.take() {
            let _ = h.join();
        }
    }
}

impl FrameSource for FfmpegPipeSource {
    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        self.height
    }

    fn read_frame(&mut self, buf: &mut [u8]) -> Result<bool, BlurError> {
        let stdout = self
            .stdout
            .as_mut()
            .ok_or_else(|| BlurError::Subprocess("decode stdout already closed".into()))?;
        let mut offset = 0;
        while offset < buf.len() {
            match stdout.read(&mut buf[offset..]) {
                Ok(0) => {
                    if offset == 0 {
                        return Ok(false);
                    }
                    return Err(BlurError::Subprocess(
                        "unexpected EOF mid-frame from FFmpeg decoder".into(),
                    ));
                }
                Ok(n) => offset += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(BlurError::Io(e)),
            }
        }
        Ok(true)
    }

    fn finish(mut self: Box<Self>) -> Result<(), BlurError> {
        drop(self.stdout.take());
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        let status = child.wait()?;
        let err = self
            .stderr_handle
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        if status.success() {
            Ok(())
        } else {
            Err(BlurError::Subprocess(format!(
                "FFmpeg decode exited with {:?}: {}",
                status.code(),
                err.trim()
            )))
        }
    }
}

pub struct FfmpegPipeSink {
    child: Option<Child>,
    stdin: Option<BufWriter<std::process::ChildStdin>>,
    stderr_handle: Option<std::thread::JoinHandle<String>>,
}

impl FfmpegPipeSink {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        ffmpeg_path: &Path,
        input: &Path,
        output: &Path,
        width: usize,
        height: usize,
        out_fps: u32,
        has_audio: bool,
        sample_rate: u32,
        settings: &BlurSettings,
        on_pid: impl FnOnce(u32),
    ) -> Result<Self, BlurError> {
        let mut cmd = new_bg_command(ffmpeg_path);
        cmd.args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            &format!("{width}x{height}"),
            "-r",
            &out_fps.max(1).to_string(),
            "-i",
            "pipe:0",
        ])
        .arg("-i")
        .arg(input)
        .args(["-map", "0:v:0", "-map", "1:a?"]);

        let mut vf_parts: Vec<String> = Vec::new();
        if settings.timescale
            && settings.output_timescale > 0.0
            && (settings.output_timescale - 1.0).abs() > 1e-6
        {
            vf_parts.push(format!("setpts={}*PTS", 1.0 / settings.output_timescale));
        }
        if settings.filters
            && ((settings.brightness - 1.0).abs() > 1e-4
                || (settings.contrast - 1.0).abs() > 1e-4
                || (settings.saturation - 1.0).abs() > 1e-4)
        {
            vf_parts.push(format!(
                "eq=brightness={:.4}:contrast={:.4}:saturation={:.4}",
                settings.brightness - 1.0,
                settings.contrast,
                settings.saturation
            ));
        }
        if !vf_parts.is_empty() {
            cmd.args(["-vf", &vf_parts.join(",")]);
        }

        cmd.args(build_encoder_args(
            &settings.gpu_type,
            &settings.codec,
            settings.quality,
            &settings.encode_profile,
        ))
        .args(["-pix_fmt", "yuv420p"]);

        if has_audio && settings.timescale {
            let total_scale = if settings.input_timescale > 0.0 {
                settings.output_timescale / settings.input_timescale
            } else {
                settings.output_timescale
            };
            if let Some(af) = build_audio_timescale_filter(
                total_scale,
                settings.output_timescale_audio_pitch,
                sample_rate,
            ) {
                cmd.args(["-af", &af]);
            }
        }

        if !settings.custom_ffmpeg_filters.trim().is_empty() {
            cmd.args(split_cli_tokens(&settings.custom_ffmpeg_filters));
        }

        cmd.arg(output)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| BlurError::Subprocess(format!("failed to start FFmpeg encode: {e}")))?;
        on_pid(child.id());

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| BlurError::Subprocess("missing FFmpeg encode stdin".into()))?;
        let stderr = child.stderr.take();
        let stderr_handle = stderr.map(|err| {
            std::thread::spawn(move || {
                let mut s = String::new();
                let mut r = BufReader::new(err);
                let _ = r.read_to_string(&mut s);
                s
            })
        });

        Ok(Self {
            child: Some(child),
            stdin: Some(BufWriter::with_capacity(width * height * 3 * 2, stdin)),
            stderr_handle,
        })
    }

    pub fn spawn_smooth(
        ffmpeg_path: &Path,
        input: &Path,
        output: &Path,
        width: usize,
        height: usize,
        cfg: &SmoothEncodeConfig,
        on_pid: impl FnOnce(u32),
    ) -> Result<Self, BlurError> {
        let args = build_smooth_encode_args(input, output, width, height, cfg);
        let mut cmd = new_bg_command(ffmpeg_path);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| BlurError::Subprocess(format!("failed to start FFmpeg encode: {e}")))?;
        on_pid(child.id());

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| BlurError::Subprocess("missing FFmpeg encode stdin".into()))?;
        let stderr = child.stderr.take();
        let stderr_handle = stderr.map(|err| {
            std::thread::spawn(move || {
                let mut s = String::new();
                let mut r = BufReader::new(err);
                let _ = r.read_to_string(&mut s);
                s
            })
        });

        Ok(Self {
            child: Some(child),
            stdin: Some(BufWriter::with_capacity(width * height * 3 * 2, stdin)),
            stderr_handle,
        })
    }
}

impl Drop for FfmpegPipeSink {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(h) = self.stderr_handle.take() {
            let _ = h.join();
        }
    }
}

/// Build FFmpeg encode CLI arguments for Smooth Frame, guarding container subtitle compatibility and audio stretch.
pub fn build_smooth_encode_args(
    input: &Path,
    output: &Path,
    width: usize,
    height: usize,
    cfg: &SmoothEncodeConfig,
) -> Vec<String> {
    let fps = if cfg.out_fps.is_finite() && cfg.out_fps > 0.0 {
        cfg.out_fps
    } else {
        60.0
    };
    let mut args = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgb24".into(),
        "-s".into(),
        format!("{width}x{height}"),
        "-r".into(),
        format!("{fps:.6}"),
        "-i".into(),
        "pipe:0".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-map".into(),
        "0:v:0".into(),
    ];

    if !cfg.has_audio || matches!(cfg.audio, SmoothAudioPlan::Mute) {
        args.push("-an".into());
    } else {
        match cfg.audio {
            SmoothAudioPlan::Passthrough => {
                args.extend(["-map".into(), "1:a?".into(), "-c:a".into(), "copy".into()]);
            }
            SmoothAudioPlan::Stretch { ratio, sample_rate } => {
                args.extend(["-map".into(), "1:a?".into()]);
                if let Some(af) = build_audio_timescale_filter(ratio, false, sample_rate) {
                    args.extend([
                        "-af".into(),
                        af,
                        "-c:a".into(),
                        "aac".into(),
                        "-b:a".into(),
                        "192k".into(),
                    ]);
                } else {
                    args.extend(["-c:a".into(), "copy".into()]);
                }
            }
            SmoothAudioPlan::Mute => unreachable!(),
        }
    }

    let is_mkv = output
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mkv"));
    if is_mkv && matches!(cfg.audio, SmoothAudioPlan::Passthrough) {
        args.extend(["-map".into(), "1:s?".into(), "-c:s".into(), "copy".into()]);
    }

    match cfg.preset.trim().to_ascii_lowercase().as_str() {
        "prores" => {
            args.extend([
                "-c:v".into(),
                "prores_ks".into(),
                "-profile:v".into(),
                "3".into(),
                "-pix_fmt".into(),
                "yuv422p10le".into(),
            ]);
        }
        "near_lossless" => {
            args.extend(build_encoder_args(
                &cfg.gpu_type,
                &cfg.codec,
                cfg.quality.min(12),
                "quality",
            ));
            args.extend(["-pix_fmt".into(), "yuv420p".into()]);
        }
        _ => {
            args.extend(build_encoder_args(
                &cfg.gpu_type,
                &cfg.codec,
                cfg.quality,
                &cfg.encode_profile,
            ));
            args.extend(["-pix_fmt".into(), "yuv420p".into()]);
        }
    }

    args.push(output.to_string_lossy().into_owned());
    args
}

impl FrameSink for FfmpegPipeSink {
    fn write_frame(&mut self, buf: &[u8]) -> Result<(), BlurError> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| BlurError::Subprocess("encode stdin already closed".into()))?;
        stdin.write_all(buf)?;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), BlurError> {
        if let Some(mut stdin) = self.stdin.take() {
            stdin.flush()?;
        }
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        let status = child.wait()?;
        let err = self
            .stderr_handle
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        if status.success() {
            Ok(())
        } else {
            Err(BlurError::Subprocess(format!(
                "FFmpeg encode exited with {:?}: {}",
                status.code(),
                err.trim()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_encode_cfg() -> SmoothEncodeConfig {
        SmoothEncodeConfig {
            out_fps: 120.0,
            has_audio: true,
            audio: SmoothAudioPlan::Passthrough,
            gpu_type: "nvidia".into(),
            codec: "h264".into(),
            quality: 16,
            encode_profile: "quality".into(),
            preset: "mp4_h264".into(),
        }
    }

    #[test]
    fn mp4_omits_subtitles_while_mkv_copies_subtitles() {
        let cfg = base_encode_cfg();
        let mp4 =
            build_smooth_encode_args(Path::new("in.mkv"), Path::new("out.mp4"), 1920, 1080, &cfg);
        assert!(!mp4.iter().any(|a| a == "1:s?"));
        assert!(mp4.windows(2).any(|w| w == ["-c:a", "copy"]));

        let mkv =
            build_smooth_encode_args(Path::new("in.mkv"), Path::new("out.mkv"), 1920, 1080, &cfg);
        assert!(mkv.windows(2).any(|w| w == ["-map", "1:s?"]));
        assert!(mkv.windows(2).any(|w| w == ["-c:s", "copy"]));
    }

    #[test]
    fn no_audio_or_mute_emits_an_without_af() {
        let mut cfg = base_encode_cfg();
        cfg.has_audio = false;
        cfg.audio = SmoothAudioPlan::Stretch {
            ratio: 0.25,
            sample_rate: 48000,
        };
        let args =
            build_smooth_encode_args(Path::new("in.mp4"), Path::new("out.mp4"), 1920, 1080, &cfg);
        assert!(args.iter().any(|a| a == "-an"));
        assert!(!args.iter().any(|a| a == "-af"));
        assert!(!args.iter().any(|a| a == "1:a?"));
    }

    #[test]
    fn slowmo_1_16x_chains_four_atempo_stages_and_prores_uses_yuv422p10le() {
        let mut cfg = base_encode_cfg();
        cfg.audio = SmoothAudioPlan::Stretch {
            ratio: 1.0 / 16.0,
            sample_rate: 48000,
        };
        cfg.preset = "prores".into();
        let args =
            build_smooth_encode_args(Path::new("in.mp4"), Path::new("out.mov"), 1920, 1080, &cfg);
        let af_idx = args.iter().position(|a| a == "-af").expect("-af present");
        assert_eq!(
            args[af_idx + 1],
            "atempo=0.5,atempo=0.5,atempo=0.5,atempo=0.5"
        );
        assert!(args.windows(2).any(|w| w == ["-c:v", "prores_ks"]));
        assert!(args.windows(2).any(|w| w == ["-pix_fmt", "yuv422p10le"]));
    }
}
