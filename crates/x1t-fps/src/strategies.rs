//! Pluggable patch strategies and legacy aliases.

use std::path::Path;
use x1t_core::fps_types::{PatchRequest, VideoInfo};
use x1t_core::{Result, X1tError};

#[derive(Debug, Clone, Copy)]
pub struct StrategySpec {
    pub name: &'static str,
    pub label: &'static str,
    pub direct: bool,
    pub force_1080: bool,
}

pub fn resolve_strategy_alias(name: &str) -> &str {
    match name {
        "timescale" | "timescale+movie" => "ffmpeg-copy",
        "bxd-bypass" | "x1t-bypass" | "x1t-experimental" => "bxd-experimental",
        "x1t-zilem" | "zilem-compact" => "zilem",
        "x1t-zilem-v3" => "zilem-v3",
        "x1t-zilem-mobile" => "zilem-mobile",
        "haze" => "x1t-haze",
        "x1t-pc" => "bxd-pc",
        "x1t-mobile" => "bxd-mobile",
        "x1t-hybrid" => "bxd-hybrid",
        "x1t-clean" => "bxd-clean",
        other => other,
    }
}

pub fn get_strategy(name: &str) -> Result<StrategySpec> {
    let resolved = resolve_strategy_alias(name);
    match resolved {
        "zilem" => Ok(StrategySpec {
            name: "zilem",
            label: "X1T Zilem",
            direct: false,
            force_1080: false,
        }),
        "zilem-v3" => Ok(StrategySpec {
            name: "zilem-v3",
            label: "X1T 1080p",
            direct: true,
            force_1080: false,
        }),
        "zilem-mobile" => Ok(StrategySpec {
            name: "zilem-mobile",
            label: "X1T Zilem",
            direct: true,
            force_1080: false,
        }),
        "x1t-haze" => Ok(StrategySpec {
            name: "x1t-haze",
            label: "X1T Haze",
            direct: false,
            force_1080: false,
        }),
        "bxd-pc" => Ok(StrategySpec {
            name: "bxd-pc",
            label: "X1T For PC",
            direct: true,
            force_1080: false,
        }),
        "bxd-mobile" => Ok(StrategySpec {
            name: "bxd-mobile",
            label: "X1T For Mobile",
            direct: true,
            force_1080: false,
        }),
        "bxd-hybrid" => Ok(StrategySpec {
            name: "bxd-hybrid",
            label: "X1T Hybrid",
            direct: true,
            force_1080: false,
        }),
        "bxd-clean" => Ok(StrategySpec {
            name: "bxd-clean",
            label: "X1T Clean",
            direct: true,
            force_1080: false,
        }),
        "x1t-bxd" => Ok(StrategySpec {
            name: "x1t-bxd",
            label: "X1T BXD",
            direct: true,
            force_1080: false,
        }),
        "bxd-experimental" => Ok(StrategySpec {
            name: "bxd-experimental",
            label: "Experimental X1T Container Method",
            direct: true,
            force_1080: false,
        }),
        "v4-forensic" => Ok(StrategySpec {
            name: "v4-forensic",
            label: "Method V4: Forensic Lossless Patch",
            direct: true,
            force_1080: false,
        }),
        "direct-atom" => Ok(StrategySpec {
            name: "direct-atom",
            label: "Method V3: Direct MP4 Atom Patch",
            direct: true,
            force_1080: false,
        }),
        "ffmpeg-copy" => Ok(StrategySpec {
            name: "ffmpeg-copy",
            label: "FFmpeg Stream Copy (Remux)",
            direct: false,
            force_1080: false,
        }),
        "tiktok-ts" => Ok(StrategySpec {
            name: "tiktok-ts",
            label: "X1T 60fps",
            direct: false,
            force_1080: false,
        }),
        "tiktok-ts-1080" => Ok(StrategySpec {
            name: "tiktok-ts-1080",
            label: "X1T 1080p Re-encode",
            direct: false,
            force_1080: true,
        }),
        "tiktok-ts-remux" => Ok(StrategySpec {
            name: "tiktok-ts-remux",
            label: "X1T 720p",
            direct: false,
            force_1080: false,
        }),
        _ => Err(X1tError::Usage(format!("unknown strategy '{name}'"))),
    }
}

pub fn muxer_for(path: &Path) -> &'static str {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("mov"))
    {
        "mov"
    } else {
        "mp4"
    }
}

fn haze_vf_filter(info: &VideoInfo) -> &'static str {
    let is_full_range = info
        .color_range
        .as_deref()
        .is_some_and(|r| r.eq_ignore_ascii_case("pc") || r.eq_ignore_ascii_case("full"))
        || info
            .pix_fmt
            .as_deref()
            .is_some_and(|p| p.to_ascii_lowercase().starts_with("yuvj"));
    if is_full_range {
        "scale=trunc(iw/2)*2:trunc(ih/2)*2:in_range=pc:out_range=tv:out_color_matrix=bt709,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv,setsar=1"
    } else {
        "scale=trunc(iw/2)*2:trunc(ih/2)*2,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv,setsar=1"
    }
}

pub fn build_haze_nvenc_ffmpeg_args(
    req: &PatchRequest,
    info: &VideoInfo,
    out: &Path,
) -> Result<Vec<String>> {
    let src_s = req.src.to_string_lossy().into_owned();
    let out_s = out.to_string_lossy().into_owned();
    let vf = haze_vf_filter(info);
    let mut args = vec![
        "-hide_banner".into(),
        "-nostats".into(),
        "-y".into(),
        "-i".into(),
        src_s,
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0?".into(),
        "-vf".into(),
        vf.into(),
        "-c:v".into(),
        "h264_nvenc".into(),
        "-preset".into(),
        "p5".into(),
        "-tune".into(),
        "hq".into(),
        "-rc".into(),
        "vbr".into(),
        "-multipass".into(),
        "fullres".into(),
        "-b:v".into(),
        HAZE_VIDEO_BITRATE.into(),
        "-maxrate".into(),
        HAZE_VIDEO_MAXRATE.into(),
        "-bufsize".into(),
        HAZE_VIDEO_BUFSIZE.into(),
        "-spatial-aq".into(),
        "1".into(),
        "-temporal-aq".into(),
        "1".into(),
        "-rc-lookahead".into(),
        "32".into(),
        "-profile:v".into(),
        "high".into(),
        "-level:v".into(),
        "4.2".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-g".into(),
        HAZE_VIDEO_GOP.into(),
        "-bf".into(),
        "3".into(),
        "-r".into(),
        "60".into(),
        "-fps_mode".into(),
        "cfr".into(),
        "-color_primaries".into(),
        "bt709".into(),
        "-color_trc".into(),
        "bt709".into(),
        "-colorspace".into(),
        "bt709".into(),
        "-color_range".into(),
        "tv".into(),
        "-bsf:v".into(),
        "filter_units=remove_types=6".into(),
    ];
    if info.has_audio {
        args.extend([
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "164k".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
        ]);
    } else {
        args.push("-an".into());
    }
    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-f".into(),
        "mp4".into(),
        out_s,
    ]);
    Ok(args)
}

pub const HAZE_VIDEO_BITRATE: &str = "8500k";
pub const HAZE_VIDEO_MAXRATE: &str = "12000k";
pub const HAZE_VIDEO_BUFSIZE: &str = "17000k";
pub const HAZE_VIDEO_GOP: &str = "120";
pub const HAZE_VIDEO_KEYINT_MIN: &str = "12";

/// Lossless stream copy stripping H.264 NAL unit type 6 (SEI) for `HazeMode::Direct`.
pub fn build_haze_direct_strip_ffmpeg_args(src: &Path, out: &Path) -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-nostats".into(),
        "-y".into(),
        "-i".into(),
        src.to_string_lossy().into_owned(),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0".into(),
        "-c".into(),
        "copy".into(),
        "-bsf:v".into(),
        "filter_units=remove_types=6".into(),
        "-movflags".into(),
        "+faststart".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-f".into(),
        "mp4".into(),
        out.to_string_lossy().into_owned(),
    ]
}

pub fn haze_null_sink() -> &'static str {
    if cfg!(windows) {
        "NUL"
    } else {
        "/dev/null"
    }
}

pub fn build_haze_pass_ffmpeg_args(
    req: &PatchRequest,
    info: &VideoInfo,
    pass: u8,
    passlogfile: &Path,
    out: &Path,
) -> Result<Vec<String>> {
    if pass != 1 && pass != 2 {
        return Err(X1tError::Usage(format!(
            "x1t-haze pass must be 1 or 2, got {pass}"
        )));
    }
    let src_s = req.src.to_string_lossy().into_owned();
    let passlog_s = passlogfile.to_string_lossy().into_owned();
    let vf = haze_vf_filter(info);
    let mut args = vec![
        "-hide_banner".into(),
        "-nostats".into(),
        "-y".into(),
        "-i".into(),
        src_s,
        "-map".into(),
        "0:v:0".into(),
    ];
    if pass == 2 {
        args.extend(["-map".into(), "0:a:0?".into()]);
    }
    args.extend([
        "-vf".into(),
        vf.into(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "faster".into(),
        "-b:v".into(),
        HAZE_VIDEO_BITRATE.into(),
        "-maxrate".into(),
        HAZE_VIDEO_MAXRATE.into(),
        "-bufsize".into(),
        HAZE_VIDEO_BUFSIZE.into(),
        "-pass".into(),
        pass.to_string(),
        "-passlogfile".into(),
        passlog_s,
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-profile:v".into(),
        "high".into(),
        "-level:v".into(),
        "4.2".into(),
        "-g".into(),
        HAZE_VIDEO_GOP.into(),
        "-keyint_min".into(),
        HAZE_VIDEO_KEYINT_MIN.into(),
        "-sc_threshold".into(),
        "40".into(),
        "-bf".into(),
        "3".into(),
        "-r".into(),
        "60".into(),
        "-fps_mode".into(),
        "cfr".into(),
        "-color_primaries".into(),
        "bt709".into(),
        "-color_trc".into(),
        "bt709".into(),
        "-colorspace".into(),
        "bt709".into(),
        "-color_range".into(),
        "tv".into(),
    ]);
    if pass == 1 {
        args.extend([
            "-an".into(),
            "-progress".into(),
            "pipe:1".into(),
            "-f".into(),
            "null".into(),
            haze_null_sink().into(),
        ]);
    } else {
        args.extend(["-bsf:v".into(), "filter_units=remove_types=6".into()]);
        if info.has_audio {
            args.extend([
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                "164k".into(),
                "-ar".into(),
                "48000".into(),
                "-ac".into(),
                "2".into(),
            ]);
        } else {
            args.push("-an".into());
        }
        args.extend([
            "-movflags".into(),
            "+faststart".into(),
            "-progress".into(),
            "pipe:1".into(),
            "-f".into(),
            "mp4".into(),
            out.to_string_lossy().into_owned(),
        ]);
    }
    Ok(args)
}

pub const ZILEM_ULTRA_PRESET: &str = "slow";
pub const ZILEM_ULTRA_CRF: &str = "22";
pub const ZILEM_ULTRA_MAXRATE: &str = "2850k";
pub const ZILEM_ULTRA_BUFSIZE: &str = "5700k";
pub const ZILEM_ULTRA_GOP: &str = "120";
pub const ZILEM_ULTRA_KEYINT_MIN: &str = "10";
pub const ZILEM_ULTRA_X264_PARAMS: &str = "aq-mode=2:aq-strength=0.8";
pub const ZILEM_ULTRA_VF: &str =
    "scale=trunc(iw/2)*2:trunc(ih/2)*2:in_range=auto:out_range=tv:out_color_matrix=bt709,setsar=1";
pub const ZILEM_ULTRA_AUDIO_FALLBACK_BITRATE: &str = "192k";

/// Stage-1 FFmpeg arguments for `zilem` (Zilem ULTRA: High@L4.0, bf=0, CRF 22, constrained VBV,
/// audio stream copy for AAC-LC 48 kHz stereo or AAC 192k fallback).
pub fn build_zilem_ultra_ffmpeg_args(
    req: &PatchRequest,
    info: &VideoInfo,
    out: &Path,
) -> Result<Vec<String>> {
    let src_s = req.src.to_string_lossy().into_owned();
    let out_s = out.to_string_lossy().into_owned();
    let mut args = vec![
        "-hide_banner".into(),
        "-nostats".into(),
        "-y".into(),
        "-i".into(),
        src_s,
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0?".into(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        ZILEM_ULTRA_PRESET.into(),
        "-crf".into(),
        ZILEM_ULTRA_CRF.into(),
        "-maxrate".into(),
        ZILEM_ULTRA_MAXRATE.into(),
        "-bufsize".into(),
        ZILEM_ULTRA_BUFSIZE.into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-profile:v".into(),
        "high".into(),
        "-level:v".into(),
        "4.0".into(),
        "-g".into(),
        ZILEM_ULTRA_GOP.into(),
        "-keyint_min".into(),
        ZILEM_ULTRA_KEYINT_MIN.into(),
        "-bf".into(),
        "0".into(),
        "-refs".into(),
        "3".into(),
        "-x264-params".into(),
        ZILEM_ULTRA_X264_PARAMS.into(),
        "-bsf:v".into(),
        "filter_units=remove_types=6".into(),
    ];
    let src_fps = info.fps();
    if src_fps <= 0.0 || (src_fps - 60.0).abs() <= 0.5 {
        args.extend(["-r".into(), "60".into()]);
    }
    args.extend([
        "-fps_mode".into(),
        "cfr".into(),
        "-vf".into(),
        ZILEM_ULTRA_VF.into(),
        "-color_primaries".into(),
        "bt709".into(),
        "-color_trc".into(),
        "bt709".into(),
        "-colorspace".into(),
        "bt709".into(),
        "-color_range".into(),
        "tv".into(),
    ]);
    if info.has_audio {
        let can_copy_audio = info
            .audio_codec
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("aac"))
            && info.audio_sample_rate == Some(48_000)
            && info.audio_channels == Some(2);
        if can_copy_audio {
            args.extend(["-c:a".into(), "copy".into()]);
        } else {
            args.extend([
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                ZILEM_ULTRA_AUDIO_FALLBACK_BITRATE.into(),
                "-ar".into(),
                "48000".into(),
                "-ac".into(),
                "2".into(),
            ]);
        }
    } else {
        args.push("-an".into());
    }
    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-f".into(),
        "mp4".into(),
        out_s,
    ]);
    Ok(args)
}

pub fn build_ffmpeg_args(
    strategy: StrategySpec,
    req: &PatchRequest,
    info: &VideoInfo,
    out: &Path,
) -> Result<Vec<String>> {
    let src_s = req.src.to_string_lossy().into_owned();
    let out_s = out.to_string_lossy().into_owned();

    match strategy.name {
        "x1t-haze" => Err(X1tError::FileOrPatch(
            "Strategy 'x1t-haze' uses 2-pass encoding; call build_haze_pass_ffmpeg_args.".into(),
        )),
        "zilem" => build_zilem_ultra_ffmpeg_args(req, info, out),
        "ffmpeg-copy" => Ok(vec![
            "-hide_banner".into(),
            "-nostats".into(),
            "-y".into(),
            "-i".into(),
            src_s,
            "-map".into(),
            "0".into(),
            "-c".into(),
            "copy".into(),
            "-map_metadata".into(),
            "0".into(),
            "-video_track_timescale".into(),
            req.timescale.to_string(),
            "-movflags".into(),
            "+faststart".into(),
            "-progress".into(),
            "pipe:1".into(),
            "-f".into(),
            muxer_for(&req.src).into(),
            out_s,
        ]),
        "tiktok-ts" | "tiktok-ts-1080" => {
            let vf = if strategy.force_1080 {
                "scale=1920:1080:force_original_aspect_ratio=decrease:force_divisible_by=2,\
                 pad=1920:1080:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=60"
            } else {
                "fps=60"
            };
            Ok(vec![
                "-hide_banner".into(),
                "-nostats".into(),
                "-y".into(),
                "-i".into(),
                src_s,
                "-map".into(),
                "0:v:0".into(),
                "-map".into(),
                "0:a:0?".into(),
                "-map_metadata".into(),
                "-1".into(),
                "-vf".into(),
                vf.into(),
                "-pix_fmt".into(),
                "nv12".into(),
                "-c:v".into(),
                "h264_mf".into(),
                "-profile:v".into(),
                "77".into(),
                "-rate_control".into(),
                "u_vbr".into(),
                "-b:v".into(),
                "20480k".into(),
                "-g".into(),
                "60".into(),
                "-bf".into(),
                "2".into(),
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                "128k".into(),
                "-ar".into(),
                "48000".into(),
                "-ac".into(),
                "2".into(),
                "-progress".into(),
                "pipe:1".into(),
                "-f".into(),
                "mpegts".into(),
                out_s,
            ])
        }
        "tiktok-ts-remux" => Ok(vec![
            "-hide_banner".into(),
            "-nostats".into(),
            "-y".into(),
            "-i".into(),
            src_s,
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "0:a:0?".into(),
            "-map_metadata".into(),
            "-1".into(),
            "-c:v".into(),
            "copy".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "128k".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            "-progress".into(),
            "pipe:1".into(),
            "-f".into(),
            "mpegts".into(),
            out_s,
        ]),
        _ => Err(X1tError::FileOrPatch(format!(
            "Strategy '{}' does not use FFmpeg arguments.",
            strategy.name
        ))),
    }
}
