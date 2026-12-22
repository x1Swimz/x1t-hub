//! Extract `VideoInfo` via `ffprobe` JSON or direct ISO-BMFF container parsing.

use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use x1t_core::fps_types::VideoInfo;
use x1t_core::{Result, X1tError};

use crate::ffmpeg::run_ffprobe_json;

const MAX_MOOV_BYTES: u64 = 64 * 1024 * 1024;

fn gcd_i64(mut a: i64, mut b: i64) -> i64 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    if a == 0 {
        1
    } else {
        a
    }
}

/// Parse `'30000/1001'` or `'60'` into reduced `(numerator, denominator)`. Returns `(0, 1)` on invalid.
pub fn parse_fraction_rational(value: Option<&str>) -> (i64, i64) {
    let Some(raw) = value.map(str::trim).filter(|s| !s.is_empty()) else {
        return (0, 1);
    };
    if let Some((num_s, den_s)) = raw.split_once('/') {
        let Ok(num) = num_s.trim().parse::<i64>() else {
            return (0, 1);
        };
        let Ok(den) = den_s.trim().parse::<i64>() else {
            return (0, 1);
        };
        if den == 0 {
            return (0, 1);
        }
        let g = gcd_i64(num, den);
        let sign = if den < 0 { -1 } else { 1 };
        ((num * sign) / g, (den * sign) / g)
    } else if let Ok(v) = raw.parse::<i64>() {
        (v, 1)
    } else if let Ok(f) = raw.parse::<f64>() {
        if !f.is_finite() {
            return (0, 1);
        }
        let scaled = (f * 1_000_000.0).round() as i64;
        let g = gcd_i64(scaled, 1_000_000);
        (scaled / g, 1_000_000 / g)
    } else {
        (0, 1)
    }
}

pub fn parse_fraction(value: Option<&str>) -> f64 {
    let (n, d) = parse_fraction_rational(value);
    if d == 0 || n == 0 {
        0.0
    } else {
        n as f64 / d as f64
    }
}

fn value_as_str(v: Option<&Value>) -> Option<String> {
    let v = v?;
    let text = match v {
        Value::Null => return None,
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    let lower = text.to_ascii_lowercase();
    if lower.is_empty() || lower == "unknown" || lower == "none" {
        None
    } else {
        Some(text)
    }
}

fn value_as_u64(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().map(|f| f as u64)),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn value_as_u32(v: Option<&Value>) -> Option<u32> {
    value_as_u64(v).and_then(|n| u32::try_from(n).ok())
}

fn value_as_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

pub fn parse_probe(path: &Path, data: &Value) -> Result<VideoInfo> {
    let streams = data
        .get("streams")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let video = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("video"))
        .ok_or_else(|| X1tError::FileOrPatch("No video stream found.".into()))?;

    let fmt = data.get("format");

    let tb_str = video.get("time_base").and_then(Value::as_str);
    let (tb_num, tb_den) = parse_fraction_rational(tb_str);
    let timescale = if tb_num == 1 && tb_den > 0 {
        u32::try_from(tb_den).unwrap_or(0)
    } else {
        0
    };

    let duration_s = value_as_f64(video.get("duration"))
        .or_else(|| fmt.and_then(|f| value_as_f64(f.get("duration"))))
        .filter(|d| d.is_finite())
        .unwrap_or(0.0);

    let nb_frames = value_as_u64(video.get("nb_frames"));

    let audio = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("audio"));
    let has_audio = audio.is_some();
    let audio_codec = audio.and_then(|a| value_as_str(a.get("codec_name")));
    let audio_sample_rate = audio.and_then(|a| value_as_u32(a.get("sample_rate")));
    let audio_channels = audio.and_then(|a| value_as_u32(a.get("channels")));

    let file_size_bytes = std::fs::metadata(path).ok().map(|m| m.len());

    let bit_rate = value_as_u64(video.get("bit_rate"))
        .or_else(|| fmt.and_then(|f| value_as_u64(f.get("bit_rate"))))
        .or_else(|| {
            if duration_s > 0.0 {
                file_size_bytes.map(|sz| ((sz as f64 * 8.0) / duration_s) as u64)
            } else {
                None
            }
        });

    Ok(VideoInfo {
        path: path.to_path_buf(),
        codec: value_as_str(video.get("codec_name")).unwrap_or_else(|| "unknown".into()),
        width: value_as_u32(video.get("width")).unwrap_or(0),
        height: value_as_u32(video.get("height")).unwrap_or(0),
        avg_fps: parse_fraction(video.get("avg_frame_rate").and_then(Value::as_str)),
        r_fps: parse_fraction(video.get("r_frame_rate").and_then(Value::as_str)),
        duration_s,
        timescale,
        nb_frames,
        has_audio,
        stream_count: streams.len() as u32,
        audio_codec,
        bit_rate,
        audio_sample_rate,
        audio_channels,
        format_name: fmt.and_then(|f| value_as_str(f.get("format_name"))),
        color_primaries: value_as_str(video.get("color_primaries")),
        color_transfer: value_as_str(video.get("color_transfer")),
        color_space: value_as_str(video.get("color_space")),
        color_range: value_as_str(video.get("color_range")),
        pix_fmt: value_as_str(video.get("pix_fmt")),
        file_size_bytes,
    })
}

fn color_primaries_name(code: u16) -> Option<&'static str> {
    match code {
        1 => Some("bt709"),
        4 => Some("bt470m"),
        5 => Some("bt470bg"),
        6 => Some("smpte170m"),
        7 => Some("smpte240m"),
        8 => Some("film"),
        9 => Some("bt2020"),
        10 => Some("smpte428"),
        11 => Some("smpte431"),
        12 => Some("smpte432"),
        22 => Some("ebu3213"),
        _ => None,
    }
}

fn color_transfer_name(code: u16) -> Option<&'static str> {
    match code {
        1 => Some("bt709"),
        4 => Some("gamma22"),
        5 => Some("gamma28"),
        6 => Some("smpte170m"),
        7 => Some("smpte240m"),
        8 => Some("linear"),
        9 => Some("log100"),
        10 => Some("log316"),
        11 => Some("iec61966-2-4"),
        12 => Some("bt1361e"),
        13 => Some("iec61966-2-1"),
        14 => Some("bt2020-10"),
        15 => Some("bt2020-12"),
        16 => Some("smpte2084"),
        17 => Some("smpte428"),
        18 => Some("arib-std-b67"),
        _ => None,
    }
}

fn color_matrix_name(code: u16) -> Option<&'static str> {
    match code {
        0 => Some("gbr"),
        1 => Some("bt709"),
        4 => Some("fcc"),
        5 => Some("bt470bg"),
        6 => Some("smpte170m"),
        7 => Some("smpte240m"),
        8 => Some("ycgco"),
        9 => Some("bt2020nc"),
        10 => Some("bt2020c"),
        11 => Some("smpte2085"),
        12 => Some("chroma-derived-nc"),
        13 => Some("chroma-derived-c"),
        14 => Some("ictcp"),
        _ => None,
    }
}

#[inline]
fn be_u16(b: &[u8], off: usize) -> Option<u16> {
    b.get(off..off + 2)
        .map(|s| u16::from_be_bytes([s[0], s[1]]))
}

#[inline]
fn be_u32(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
fn be_u64(b: &[u8], off: usize) -> Option<u64> {
    b.get(off..off + 8)
        .map(|s| u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

fn find_all_children<'a>(slice: &'a [u8], target: &[u8; 4]) -> Vec<&'a [u8]> {
    let mut res = Vec::new();
    let mut p = 0usize;
    let end = slice.len();
    while p + 8 <= end {
        let Some(s32) = be_u32(slice, p) else { break };
        let typ = &slice[p + 4..p + 8];
        let (hdr, size) = if s32 == 1 {
            if p + 16 > end {
                break;
            }
            let Some(s64) = be_u64(slice, p + 8) else {
                break;
            };
            (16usize, usize::try_from(s64).unwrap_or(usize::MAX))
        } else if s32 == 0 {
            (8usize, end - p)
        } else {
            (8usize, s32 as usize)
        };
        if size < hdr || p.saturating_add(size) > end {
            break;
        }
        if typ == target {
            res.push(&slice[p + hdr..p + size]);
        }
        p += size;
    }
    res
}

fn find_child<'a>(slice: &'a [u8], target: &[u8; 4]) -> Option<&'a [u8]> {
    find_all_children(slice, target).into_iter().next()
}

fn parse_colr(
    box_payload: &[u8],
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    if box_payload.len() < 10 {
        return (None, None, None, None);
    }
    let kind = &box_payload[..4];
    if kind != b"nclx" && kind != b"nclc" {
        return (None, None, None, None);
    }
    let p = be_u16(box_payload, 4)
        .and_then(color_primaries_name)
        .map(str::to_string);
    let t = be_u16(box_payload, 6)
        .and_then(color_transfer_name)
        .map(str::to_string);
    let m = be_u16(box_payload, 8)
        .and_then(color_matrix_name)
        .map(str::to_string);
    let r = if kind == b"nclx" && box_payload.len() >= 11 {
        Some(if (box_payload[10] & 0x80) != 0 {
            "pc".to_string()
        } else {
            "tv".to_string()
        })
    } else {
        None
    };
    (p, t, m, r)
}

fn video_color(
    stsd_data: &[u8],
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    if stsd_data.len() < 94 {
        return (None, None, None, None);
    }
    let Some(entry_size) = be_u32(stsd_data, 8) else {
        return (None, None, None, None);
    };
    let entry_end = stsd_data
        .len()
        .min(8usize.saturating_add(entry_size as usize));
    if entry_end <= 94 {
        return (None, None, None, None);
    }
    if let Some(colr) = find_child(&stsd_data[94..entry_end], b"colr") {
        parse_colr(colr)
    } else {
        (None, None, None, None)
    }
}

fn find_top_level(file: &mut File, limit: u64, target: &[u8; 4]) -> Result<Option<(u64, u64)>> {
    let mut pos = 0u64;
    let mut raw8 = [0u8; 8];
    while pos + 8 <= limit {
        file.seek(SeekFrom::Start(pos))?;
        if file.read_exact(&mut raw8).is_err() {
            return Ok(None);
        }
        let s32 = u32::from_be_bytes([raw8[0], raw8[1], raw8[2], raw8[3]]);
        let typ = &raw8[4..8];
        let (hdr, size) = if s32 == 1 {
            if pos + 16 > limit {
                return Ok(None);
            }
            let mut raw64 = [0u8; 8];
            if file.read_exact(&mut raw64).is_err() {
                return Ok(None);
            }
            (16u64, u64::from_be_bytes(raw64))
        } else if s32 == 0 {
            (8u64, limit - pos)
        } else {
            (8u64, u64::from(s32))
        };
        if size < hdr || pos.saturating_add(size) > limit {
            return Ok(None);
        }
        if typ == target {
            return Ok(Some((pos + hdr, size - hdr)));
        }
        pos += size;
    }
    Ok(None)
}

pub fn probe_direct(path: &Path) -> Result<VideoInfo> {
    if !path.is_file() {
        return Err(X1tError::FileOrPatch(format!(
            "File not found: {}",
            path.display()
        )));
    }
    let mut fh =
        File::open(path).map_err(|e| X1tError::FileOrPatch(format!("Failed to read file: {e}")))?;
    let file_size = fh
        .metadata()
        .map_err(|e| X1tError::FileOrPatch(format!("Failed to stat file: {e}")))?
        .len();

    let Some((moov_pos, moov_size)) = find_top_level(&mut fh, file_size, b"moov")? else {
        return Err(X1tError::FileOrPatch(
            "Invalid MP4: moov box not found.".into(),
        ));
    };
    if moov_size > MAX_MOOV_BYTES {
        return Err(X1tError::FileOrPatch(format!(
            "Invalid MP4: moov atom is {moov_size} bytes (limit {MAX_MOOV_BYTES} bytes)."
        )));
    }

    let moov_len = usize::try_from(moov_size)
        .map_err(|_| X1tError::FileOrPatch("moov size exceeds platform address space".into()))?;
    let mut moov_data = vec![0u8; moov_len];
    fh.seek(SeekFrom::Start(moov_pos))?;
    fh.read_exact(&mut moov_data)
        .map_err(|_| X1tError::FileOrPatch("Invalid MP4: truncated moov atom.".into()))?;

    let traks = find_all_children(&moov_data, b"trak");
    if traks.is_empty() {
        return Err(X1tError::FileOrPatch(
            "No tracks found in moov atom.".into(),
        ));
    }

    let mut found_video = false;
    let mut v_codec = String::from("unknown");
    let mut v_width = 0u32;
    let mut v_height = 0u32;
    let mut v_avg_fps = 0.0f64;
    let mut v_duration_s = 0.0f64;
    let mut v_timescale = 0u32;
    let mut v_nb_frames: Option<u64> = None;
    let mut v_primaries: Option<String> = None;
    let mut v_transfer: Option<String> = None;
    let mut v_space: Option<String> = None;
    let mut v_range: Option<String> = None;

    let mut has_audio = false;
    let mut audio_codec: Option<String> = None;
    let mut audio_sample_rate: Option<u32> = None;
    let mut audio_channels: Option<u32> = None;
    let stream_count = traks.len() as u32;

    for trak_data in traks {
        let Some(mdia_data) = find_child(trak_data, b"mdia") else {
            continue;
        };
        let Some(hdlr_data) = find_child(mdia_data, b"hdlr") else {
            continue;
        };
        if hdlr_data.len() < 12 {
            continue;
        }
        let handler_type = &hdlr_data[8..12];

        if handler_type == b"soun" {
            has_audio = true;
            if audio_codec.is_none() {
                if let Some(minf_a) = find_child(mdia_data, b"minf") {
                    if let Some(stbl_a) = find_child(minf_a, b"stbl") {
                        if let Some(stsd_a) = find_child(stbl_a, b"stsd") {
                            if stsd_a.len() >= 16 {
                                let raw_entry = String::from_utf8_lossy(&stsd_a[12..16])
                                    .trim()
                                    .to_ascii_lowercase();
                                let mapped = match raw_entry.as_str() {
                                    "mp4a" => "aac",
                                    "alac" => "alac",
                                    "sowt" | "twos" | "in24" | "in32" | "fl32" => "pcm",
                                    "ac-3" => "ac3",
                                    "ec-3" => "eac3",
                                    "opus" => "opus",
                                    other => other,
                                };
                                audio_codec = Some(mapped.to_string());
                                if stsd_a.len() >= 44 {
                                    if let Some(ch) = be_u16(stsd_a, 32) {
                                        audio_channels = (ch > 0).then_some(u32::from(ch));
                                    }
                                    if let Some(rate) = be_u32(stsd_a, 40) {
                                        let sr = rate >> 16;
                                        audio_sample_rate = (sr > 0).then_some(sr);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if handler_type == b"vide" && !found_video {
            found_video = true;
            if let Some(tkhd) = find_child(trak_data, b"tkhd") {
                if tkhd.len() >= 80 {
                    if let (Some(wf), Some(hf)) =
                        (be_u32(tkhd, tkhd.len() - 8), be_u32(tkhd, tkhd.len() - 4))
                    {
                        v_width = wf / 65536;
                        v_height = hf / 65536;
                    }
                }
            }
            let mut duration_ticks = 0u64;
            if let Some(mdhd) = find_child(mdia_data, b"mdhd") {
                if mdhd.len() >= 16 {
                    let ver = mdhd[0];
                    if ver == 0 && mdhd.len() >= 20 {
                        v_timescale = be_u32(mdhd, 12).unwrap_or(0);
                        duration_ticks = u64::from(be_u32(mdhd, 16).unwrap_or(0));
                    } else if ver == 1 && mdhd.len() >= 32 {
                        v_timescale = be_u32(mdhd, 20).unwrap_or(0);
                        duration_ticks = be_u64(mdhd, 24).unwrap_or(0);
                    }
                }
            }
            v_duration_s = if v_timescale > 0 {
                duration_ticks as f64 / f64::from(v_timescale)
            } else {
                0.0
            };

            if let Some(minf) = find_child(mdia_data, b"minf") {
                if let Some(stbl) = find_child(minf, b"stbl") {
                    if let Some(stsd) = find_child(stbl, b"stsd") {
                        if stsd.len() >= 16 {
                            let entry_cnt = be_u32(stsd, 4).unwrap_or(0);
                            if entry_cnt > 0 {
                                let raw_codec =
                                    String::from_utf8_lossy(&stsd[12..16]).trim().to_string();
                                v_codec = match raw_codec.as_str() {
                                    "avc1" | "avc3" => "h264".into(),
                                    "hvc1" | "hev1" => "hevc".into(),
                                    "vp09" => "vp9".into(),
                                    "av01" => "av1".into(),
                                    "mp4v" => "mpeg4".into(),
                                    _ => raw_codec,
                                };
                                let (p, t, m, r) = video_color(stsd);
                                v_primaries = p;
                                v_transfer = t;
                                v_space = m;
                                v_range = r;
                            }
                        }
                    }
                    if let Some(stsz) = find_child(stbl, b"stsz") {
                        if stsz.len() >= 12 {
                            v_nb_frames = be_u32(stsz, 8).map(u64::from);
                        }
                    }
                    if let Some(stts) = find_child(stbl, b"stts") {
                        if stts.len() >= 8 && v_timescale > 0 {
                            let cnt = be_u32(stts, 4).unwrap_or(0) as usize;
                            let mut total_samples = 0u64;
                            let mut total_delta = 0u64;
                            let mut sp = 8usize;
                            for _ in 0..cnt {
                                if sp + 8 > stts.len() {
                                    break;
                                }
                                let sc = u64::from(be_u32(stts, sp).unwrap_or(0));
                                let sd = u64::from(be_u32(stts, sp + 4).unwrap_or(0));
                                total_samples = total_samples.saturating_add(sc);
                                total_delta = total_delta.saturating_add(sc.saturating_mul(sd));
                                sp += 8;
                            }
                            if total_delta > 0 {
                                v_avg_fps = (total_samples * u64::from(v_timescale)) as f64
                                    / total_delta as f64;
                            }
                        }
                    }
                }
            }
        }
    }

    if !found_video {
        return Err(X1tError::FileOrPatch(
            "No video stream found in MP4/MOV container.".into(),
        ));
    }

    let bit_rate = if v_duration_s > 0.0 {
        Some(((file_size as f64 * 8.0) / v_duration_s) as u64)
    } else {
        None
    };

    Ok(VideoInfo {
        path: path.to_path_buf(),
        codec: v_codec,
        width: v_width,
        height: v_height,
        avg_fps: v_avg_fps,
        r_fps: v_avg_fps,
        duration_s: v_duration_s,
        timescale: v_timescale,
        nb_frames: v_nb_frames,
        has_audio,
        stream_count,
        audio_codec,
        bit_rate,
        audio_sample_rate,
        audio_channels,
        format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
        color_primaries: v_primaries,
        color_transfer: v_transfer,
        color_space: v_space,
        color_range: v_range,
        pix_fmt: None,
        file_size_bytes: Some(file_size),
    })
}

pub fn probe(path: &Path, ffprobe: Option<&Path>) -> Result<VideoInfo> {
    if !path.is_file() {
        return Err(X1tError::FileOrPatch(format!(
            "File not found: {}",
            path.display()
        )));
    }
    let direct_res = probe_direct(path);
    if let Ok(ref info) = direct_res {
        if info.width > 0 && info.height > 0 && info.codec != "unknown" && info.avg_fps > 0.0 {
            return Ok(info.clone());
        }
    }
    if let Some(fp) = ffprobe {
        if fp.is_file() {
            let path_s = path.to_string_lossy();
            if let Ok(data) =
                run_ffprobe_json(fp, &["-show_streams", "-show_format", &path_s], 30.0)
            {
                if let Ok(info) = parse_probe(path, &data) {
                    return Ok(info);
                }
            }
        }
    }
    direct_res
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fraction_parsing_matches_python() {
        assert_eq!(parse_fraction_rational(Some("2/180000")), (1, 90000));
        assert_eq!(parse_fraction_rational(Some("0/0")), (0, 1));
        assert!((parse_fraction(Some("30000/1001")) - 29.97002997).abs() < 1e-6);
        assert_eq!(parse_fraction(None), 0.0);
    }

    #[test]
    fn parse_probe_extracts_streams() {
        let data = json!({
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "h264",
                    "width": 1920,
                    "height": 1080,
                    "avg_frame_rate": "60/1",
                    "r_frame_rate": "60/1",
                    "time_base": "1/60000",
                    "duration": "3.000000",
                    "nb_frames": "180",
                    "bit_rate": "12000000",
                    "color_primaries": "bt709",
                    "color_transfer": "bt709",
                    "color_space": "unknown",
                    "color_range": "pc"
                },
                {
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "sample_rate": "48000",
                    "channels": 2
                }
            ],
            "format": {
                "format_name": "mov,mp4,m4a,3gp,3g2,mj2",
                "duration": "3.000000"
            }
        });
        let info = parse_probe(Path::new("clip.mp4"), &data).expect("parse_probe");
        assert_eq!(info.codec, "h264");
        assert_eq!(info.timescale, 60000);
        assert_eq!(info.nb_frames, Some(180));
        assert!(info.has_audio);
        assert_eq!(info.audio_sample_rate, Some(48000));
        assert_eq!(info.color_primaries.as_deref(), Some("bt709"));
        assert_eq!(info.color_space, None);
        assert_eq!(info.color_range.as_deref(), Some("pc"));
    }
}
