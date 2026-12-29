use crate::batch_queue::BatchQueueManager;
use crate::blur_tools::BlurJobManager;
use crate::fps_tools::{self, shell_path};
use crate::subtitles::{finalize_partial_file, partial_output_path, RemovePartialOnDrop};
use crate::ud::CREATE_NO_WINDOW;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tauri::{AppHandle, Manager};

const MAX_STDERR_TAIL_BYTES: usize = 64 * 1024;

pub(crate) fn read_tail_bytes<R: Read>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut tail: VecDeque<u8> = VecDeque::with_capacity(limit.min(8192));
    let mut chunk = [0u8; 4096];
    while let Ok(n) = reader.read(&mut chunk) {
        if n == 0 {
            break;
        }
        if n >= limit {
            tail.clear();
            tail.extend(&chunk[n - limit..n]);
            continue;
        }
        let overflow = (tail.len() + n).saturating_sub(limit);
        if overflow > 0 {
            tail.drain(..overflow);
        }
        tail.extend(&chunk[..n]);
    }
    tail.into_iter().collect()
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FacecamCrop {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobKind {
    #[default]
    Blur,
    Loudness {
        #[serde(default)]
        fast: bool,
    },
    Trim {
        start: Option<String>,
        end: Option<String>,
        split_parts: Option<u32>,
    },
    Reframe {
        facecam: Option<FacecamCrop>,
    },
    Workflow {
        steps: Vec<crate::workflow::WorkflowStep>,
        #[serde(default)]
        keep_intermediates: bool,
    },
    SmoothFrame,
    Subtitle {
        config: crate::subtitles::SubtitleConfig,
    },
    BurnSubtitle {
        srt_path: String,
        font_name: Option<String>,
        fonts_dir: Option<String>,
    },
    Compress {
        req: crate::compress_tools::TargetCompressRequest,
    },
    HdrToSdr {
        req: crate::clip_fix::HdrToSdrRequest,
    },
    VerticalLayout {
        req: crate::clip_fix::VerticalLayoutRequest,
    },
    LoopExport {
        req: crate::clip_fix::LoopExportRequest,
    },
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LoudnormStats {
    pub input_i: String,
    pub input_tp: String,
    pub input_lra: String,
    pub input_thresh: String,
    pub target_offset: String,
}

pub fn parse_timestamp_secs(raw: &str) -> Result<f64, String> {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('-') {
        return Err(format!("Invalid timestamp: {raw}"));
    }
    let parts: Vec<&str> = s.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(format!("Invalid timestamp format: {raw}"));
    }
    let mut total = 0.0_f64;
    for (idx, part) in parts.iter().enumerate() {
        let val: f64 = part
            .parse()
            .map_err(|_| format!("Invalid timestamp number: {raw}"))?;
        if !val.is_finite() || val < 0.0 {
            return Err(format!("Invalid timestamp value: {raw}"));
        }
        if idx > 0 && val >= 60.0 {
            return Err(format!("Timestamp segment out of range: {raw}"));
        }
        total = total * 60.0 + val;
    }
    Ok(total)
}

pub fn validate_trim_params(
    start: Option<&str>,
    end: Option<&str>,
    split_parts: Option<u32>,
) -> Result<(), String> {
    if let Some(n) = split_parts {
        if !(2..=100).contains(&n) {
            return Err("split_parts must be between 2 and 100".to_string());
        }
        return Ok(());
    }
    let s = start.map(str::trim).filter(|v| !v.is_empty());
    let e = end.map(str::trim).filter(|v| !v.is_empty());
    if s.is_none() && e.is_none() {
        return Err("Provide start, end, or split_parts".to_string());
    }
    let s_secs = s.map(parse_timestamp_secs).transpose()?;
    let e_secs = e.map(parse_timestamp_secs).transpose()?;
    if let (Some(a), Some(b)) = (s_secs, e_secs) {
        if a >= b {
            return Err("Trim start must be strictly before end".to_string());
        }
    }
    Ok(())
}

pub fn validate_crop_bounds(
    crop: &FacecamCrop,
    video_w: Option<u32>,
    video_h: Option<u32>,
) -> Result<(), String> {
    if crop.w == 0 || crop.h == 0 {
        return Err("Facecam crop width and height must be > 0".to_string());
    }
    if let (Some(vw), Some(vh)) = (video_w, video_h) {
        let right = crop
            .x
            .checked_add(crop.w)
            .ok_or_else(|| "Facecam crop x+w overflow".to_string())?;
        let bottom = crop
            .y
            .checked_add(crop.h)
            .ok_or_else(|| "Facecam crop y+h overflow".to_string())?;
        if right > vw || bottom > vh {
            return Err(format!(
                "Facecam crop ({},{} {}x{}) exceeds video bounds ({}x{})",
                crop.x, crop.y, crop.w, crop.h, vw, vh
            ));
        }
    }
    Ok(())
}

pub fn validate_job_kind(kind: &JobKind) -> Result<(), String> {
    match kind {
        JobKind::Blur | JobKind::SmoothFrame | JobKind::Loudness { .. } => Ok(()),
        JobKind::Trim {
            start,
            end,
            split_parts,
        } => validate_trim_params(start.as_deref(), end.as_deref(), *split_parts),
        JobKind::Reframe { facecam } => {
            if let Some(crop) = facecam {
                validate_crop_bounds(crop, None, None)?;
            }
            Ok(())
        }
        JobKind::Workflow { steps, .. } => crate::workflow::validate_workflow_steps(steps),
        JobKind::Subtitle { config } => crate::subtitles::validate_subtitle_config(config),
        JobKind::BurnSubtitle { srt_path, .. } => {
            let clean = srt_path.trim();
            if clean.is_empty() || !Path::new(clean).is_file() {
                return Err(format!("SRT file not found: {srt_path}"));
            }
            Ok(())
        }
        JobKind::Compress { req } => crate::compress_tools::validate_request(req),
        JobKind::HdrToSdr { req } => crate::clip_fix::validate_hdr_request(req),
        JobKind::VerticalLayout { req } => crate::clip_fix::validate_vertical_request(req),
        JobKind::LoopExport { req } => crate::clip_fix::validate_loop_request(req, None),
    }
}

pub fn build_loudnorm_pass1_args(input: &Path) -> Vec<String> {
    vec![
        "-y".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-af".into(),
        "loudnorm=I=-14:TP=-1.5:LRA=11:print_format=json".into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]
}

pub fn parse_loudnorm_json(stderr: &str) -> Result<LoudnormStats, String> {
    let mut best: Option<LoudnormStats> = None;
    let mut search_from = 0;
    while let Some(rel_start) = stderr[search_from..].find('{') {
        let start = search_from + rel_start;
        if let Some(rel_end) = stderr[start..].find('}') {
            let block = &stderr[start..=start + rel_end];
            if block.contains("\"input_i\"") {
                if let Ok(parsed) = serde_json::from_str::<LoudnormStats>(block) {
                    best = Some(parsed);
                }
            }
            search_from = start + rel_end + 1;
        } else {
            break;
        }
    }
    best.ok_or_else(|| "Failed to parse loudnorm JSON stats from FFmpeg stderr".to_string())
}

pub fn build_loudnorm_pass2_args(input: &Path, output: &Path, s: &LoudnormStats) -> Vec<String> {
    let filter = format!(
        "loudnorm=I=-14:TP=-1.5:LRA=11:measured_I={}:measured_TP={}:measured_LRA={}:measured_thresh={}:offset={}:linear=true",
        s.input_i, s.input_tp, s.input_lra, s.input_thresh, s.target_offset
    );
    vec![
        "-y".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-c:v".into(),
        "copy".into(),
        "-af".into(),
        filter,
        output.to_string_lossy().into_owned(),
    ]
}

pub fn build_loudnorm_fast_args(input: &Path, output: &Path) -> Vec<String> {
    vec![
        "-y".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-c:v".into(),
        "copy".into(),
        "-af".into(),
        "loudnorm=I=-14:TP=-1.5:LRA=11".into(),
        output.to_string_lossy().into_owned(),
    ]
}

pub fn build_trim_args(
    input: &Path,
    output: &Path,
    start: Option<&str>,
    end: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["-y".to_string()];
    if let Some(s) = start.map(str::trim).filter(|v| !v.is_empty()) {
        args.push("-ss".into());
        args.push(s.to_string());
    }
    if let Some(e) = end.map(str::trim).filter(|v| !v.is_empty()) {
        args.push("-to".into());
        args.push(e.to_string());
    }
    args.push("-i".into());
    args.push(input.to_string_lossy().into_owned());
    args.push("-c".into());
    args.push("copy".into());
    args.push("-avoid_negative_ts".into());
    args.push("make_zero".into());
    args.push(output.to_string_lossy().into_owned());
    args
}

pub fn build_reframe_filtergraph(facecam: Option<&FacecamCrop>) -> String {
    match facecam {
        None => "[0:v]scale=1080:1920:force_original_aspect_ratio=increase,crop=1080:1920,boxblur=20:5[bg];[0:v]scale=1080:-2[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2[outv]".to_string(),
        Some(c) => format!(
            "[0:v]scale=1080:1920:force_original_aspect_ratio=increase,crop=1080:1920,boxblur=20:5[bg];[0:v]scale=1080:-2[fg];[0:v]crop={}:{}:{}:{},scale=420:-2[cam];[bg][fg]overlay=(W-w)/2:(H-h)/2[mid];[mid][cam]overlay=(W-w)/2:80[outv]",
            c.w, c.h, c.x, c.y
        ),
    }
}

pub fn build_reframe_args(
    input: &Path,
    output: &Path,
    facecam: Option<&FacecamCrop>,
) -> Vec<String> {
    vec![
        "-y".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-filter_complex".into(),
        build_reframe_filtergraph(facecam),
        "-map".into(),
        "[outv]".into(),
        "-map".into(),
        "0:a?".into(),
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

fn sibling_output(input: &Path, suffix: &str) -> PathBuf {
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("output");
    let ext = input
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("mp4");
    parent.join(format!("{stem}_{suffix}.{ext}"))
}

pub(crate) fn run_ffmpeg_managed(
    ffmpeg: &Path,
    args: &[String],
    manager: &BlurJobManager,
) -> Result<String, String> {
    let mut cmd = Command::new(shell_path(ffmpeg));
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn ffmpeg: {e}"))?;
    let pid = child.id();
    manager.register_pid(pid);
    let stderr_handle = child
        .stderr
        .take()
        .map(|s| std::thread::spawn(move || read_tail_bytes(s, MAX_STDERR_TAIL_BYTES)));
    let status = child.wait();
    manager.unregister_pid(pid);
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let status = status.map_err(|e| format!("FFmpeg wait error: {e}"))?;
    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
    if manager.is_cancelled() {
        return Err("Cancelled".to_string());
    }
    if !status.success() {
        let tail = stderr
            .lines()
            .rev()
            .take(5)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(format!("FFmpeg failed: {tail}"));
    }
    Ok(stderr)
}

fn run_atomic_video_out<F>(app: &AppHandle, final_out: &Path, tag: &str, f: F) -> Result<(), String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    let partial = partial_output_path(final_out, tag);
    let tracker_id = format!("vt-{tag}-{}", uuid::Uuid::new_v4().simple());
    if let Some(queue) = app.try_state::<BatchQueueManager>() {
        queue.register_temp_path(&tracker_id, partial.clone());
    }
    let _partial_guard = RemovePartialOnDrop(partial.clone());
    let res = (|| {
        f(&partial)?;
        finalize_partial_file(&partial, final_out)
    })();
    if let Some(queue) = app.try_state::<BatchQueueManager>() {
        queue.cleanup_temp_job(&tracker_id);
    }
    res
}

pub fn run_video_tool_job(
    app: &AppHandle,
    manager: &BlurJobManager,
    input: &Path,
    kind: &JobKind,
) -> Result<Option<String>, String> {
    if !input.is_file() {
        return Err(format!("Input file does not exist: {}", input.display()));
    }
    validate_job_kind(kind)?;
    let _guard = manager.begin_render()?;
    manager.reset_cancel();

    let fps_settings = fps_tools::load_fps_settings();
    let ff_dir = fps_tools::resolve_ffmpeg_dir(Some(app), &fps_settings);
    let ff_paths = x1t_fps::locate_ffmpeg(ff_dir.as_deref()).map_err(|e| e.to_string())?;

    match kind {
        JobKind::Blur => Err("Use blur_tools::render_video for blur jobs".to_string()),
        JobKind::Loudness { fast } => {
            let out = sibling_output(input, "lufs");
            if *fast {
                run_atomic_video_out(app, &out, "lufs", |partial| {
                    let args = build_loudnorm_fast_args(input, partial);
                    run_ffmpeg_managed(&ff_paths.ffmpeg, &args, manager)?;
                    Ok(())
                })?;
            } else {
                let p1_args = build_loudnorm_pass1_args(input);
                let stderr = run_ffmpeg_managed(&ff_paths.ffmpeg, &p1_args, manager)?;
                let stats = parse_loudnorm_json(&stderr)?;
                run_atomic_video_out(app, &out, "lufs", |partial| {
                    let p2_args = build_loudnorm_pass2_args(input, partial, &stats);
                    run_ffmpeg_managed(&ff_paths.ffmpeg, &p2_args, manager)?;
                    Ok(())
                })?;
            }
            Ok(Some(out.to_string_lossy().into_owned()))
        }
        JobKind::Trim {
            start,
            end,
            split_parts,
        } => {
            if let Some(n) = split_parts {
                let info =
                    x1t_fps::probe_file(input, ff_dir.as_deref()).map_err(|e| e.to_string())?;
                if !info.duration_s.is_finite() || info.duration_s <= 0.0 {
                    return Err("Cannot split video with unknown duration".to_string());
                }
                let seg = info.duration_s / f64::from(*n);
                let mut last_out = None;
                for idx in 0..*n {
                    let s = format!("{:.3}", seg * f64::from(idx));
                    let e = format!("{:.3}", seg * f64::from(idx + 1));
                    let tag = format!("part{}", idx + 1);
                    let out = sibling_output(input, &tag);
                    run_atomic_video_out(app, &out, &tag, |partial| {
                        let args = build_trim_args(input, partial, Some(&s), Some(&e));
                        run_ffmpeg_managed(&ff_paths.ffmpeg, &args, manager)?;
                        Ok(())
                    })?;
                    last_out = Some(out.to_string_lossy().into_owned());
                }
                Ok(last_out)
            } else {
                let out = sibling_output(input, "trim");
                run_atomic_video_out(app, &out, "trim", |partial| {
                    let args = build_trim_args(input, partial, start.as_deref(), end.as_deref());
                    run_ffmpeg_managed(&ff_paths.ffmpeg, &args, manager)?;
                    Ok(())
                })?;
                Ok(Some(out.to_string_lossy().into_owned()))
            }
        }
        JobKind::Reframe { facecam } => {
            if let Some(crop) = facecam {
                let info =
                    x1t_fps::probe_file(input, ff_dir.as_deref()).map_err(|e| e.to_string())?;
                validate_crop_bounds(crop, Some(info.width), Some(info.height))?;
            }
            let out = sibling_output(input, "9x16");
            run_atomic_video_out(app, &out, "9x16", |partial| {
                let args = build_reframe_args(input, partial, facecam.as_ref());
                run_ffmpeg_managed(&ff_paths.ffmpeg, &args, manager)?;
                Ok(())
            })?;
            Ok(Some(out.to_string_lossy().into_owned()))
        }
        JobKind::Workflow { .. } => {
            Err("Use workflow::run_workflow_job for workflow jobs".to_string())
        }
        JobKind::SmoothFrame => {
            Err("Use smooth_tools::render_video for smooth_frame jobs".to_string())
        }
        JobKind::Subtitle { .. } => {
            Err("Use subtitles::run_subtitle_job for subtitle jobs".to_string())
        }
        JobKind::BurnSubtitle { .. } => {
            Err("Use subtitles::burn_srt_into_video for burn_subtitle jobs".to_string())
        }
        JobKind::Compress { .. } => {
            Err("Use compress_tools::run_compress_job for compress jobs".to_string())
        }
        JobKind::HdrToSdr { .. } => {
            Err("Use clip_fix::run_hdr_to_sdr_job for hdr_to_sdr jobs".to_string())
        }
        JobKind::VerticalLayout { .. } => {
            Err("Use clip_fix::run_vertical_layout_job for vertical_layout jobs".to_string())
        }
        JobKind::LoopExport { .. } => {
            Err("Use clip_fix::run_loop_export_job for loop_export jobs".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loudnorm_arg_builders_and_json_parse() {
        let inp = Path::new("clip.mp4");
        let out = Path::new("clip_lufs.mp4");

        let p1 = build_loudnorm_pass1_args(inp);
        assert_eq!(
            p1,
            vec![
                "-y",
                "-i",
                "clip.mp4",
                "-af",
                "loudnorm=I=-14:TP=-1.5:LRA=11:print_format=json",
                "-f",
                "null",
                "-"
            ]
        );

        let stderr = r#"
[Parsed_loudnorm_0 @ 000001]
{
	"input_i" : "-18.42",
	"input_tp" : "-2.10",
	"input_lra" : "6.30",
	"input_thresh" : "-28.80",
	"output_i" : "-14.01",
	"target_offset" : "0.12"
}
"#;
        let stats = parse_loudnorm_json(stderr).expect("parse loudnorm json");
        let p2 = build_loudnorm_pass2_args(inp, out, &stats);
        assert!(p2.contains(&"-c:v".to_string()));
        assert!(p2.contains(&"copy".to_string()));
        assert!(p2.iter().any(|a| a.contains("measured_I=-18.42")
            && a.contains("offset=0.12")
            && a.contains("linear=true")));

        let fast = build_loudnorm_fast_args(inp, out);
        assert!(fast.contains(&"loudnorm=I=-14:TP=-1.5:LRA=11".to_string()));
    }

    #[test]
    fn trim_validation_and_arg_builder() {
        assert!(validate_trim_params(Some("00:00:02"), Some("00:00:10"), None).is_ok());
        assert!(validate_trim_params(Some("10"), Some("5"), None).is_err());
        assert!(validate_trim_params(Some("-1"), Some("5"), None).is_err());
        assert!(validate_trim_params(Some("00:65"), None, None).is_err());
        assert!(validate_trim_params(None, None, None).is_err());
        assert!(validate_trim_params(None, None, Some(1)).is_err());
        assert!(validate_trim_params(None, None, Some(3)).is_ok());

        let args = build_trim_args(
            Path::new("in.mp4"),
            Path::new("in_trim.mp4"),
            Some("00:00:02"),
            Some("00:00:15"),
        );
        assert_eq!(
            args,
            vec![
                "-y",
                "-ss",
                "00:00:02",
                "-to",
                "00:00:15",
                "-i",
                "in.mp4",
                "-c",
                "copy",
                "-avoid_negative_ts",
                "make_zero",
                "in_trim.mp4"
            ]
        );
    }

    #[test]
    fn reframe_crop_validation_and_arg_builder() {
        let ok_crop = FacecamCrop {
            x: 1500,
            y: 40,
            w: 380,
            h: 220,
        };
        assert!(validate_crop_bounds(&ok_crop, Some(1920), Some(1080)).is_ok());
        assert!(validate_crop_bounds(
            &FacecamCrop {
                x: 1600,
                y: 40,
                w: 400,
                h: 220
            },
            Some(1920),
            Some(1080)
        )
        .is_err());
        assert!(validate_crop_bounds(
            &FacecamCrop {
                x: 0,
                y: 0,
                w: 0,
                h: 100
            },
            None,
            None
        )
        .is_err());

        let fg_plain = build_reframe_filtergraph(None);
        assert!(fg_plain.contains("boxblur=20:5[bg]"));
        assert!(!fg_plain.contains("[cam]"));

        let args_cam = build_reframe_args(
            Path::new("game.mp4"),
            Path::new("game_9x16.mp4"),
            Some(&ok_crop),
        );
        assert!(args_cam
            .iter()
            .any(|a| a.contains("crop=380:220:1500:40,scale=420:-2[cam]")));
        assert!(args_cam.contains(&"-filter_complex".to_string()));
    }

    #[test]
    fn burn_subtitle_job_kind_validation() {
        let missing = JobKind::BurnSubtitle {
            srt_path: "nonexistent_x1t_test.srt".into(),
            font_name: None,
            fonts_dir: None,
        };
        assert!(validate_job_kind(&missing).is_err());

        let dir =
            std::env::temp_dir().join(format!("x1t-burn-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let srt = dir.join("test.srt");
        std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:01,000\nhi\n").unwrap();

        let valid = JobKind::BurnSubtitle {
            srt_path: srt.to_string_lossy().into_owned(),
            font_name: Some("Inter".into()),
            fonts_dir: None,
        };
        assert!(validate_job_kind(&valid).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_tail_bytes_keeps_trailing_slice_only() {
        let mut data = vec![b'x'; 5000];
        data.extend_from_slice(b"TAIL_MARKER");
        let tail = read_tail_bytes(std::io::Cursor::new(data), 32);
        assert_eq!(tail.len(), 32);
        assert!(tail.ends_with(b"TAIL_MARKER"));
    }
}
