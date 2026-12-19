//! Method BXD Container Engine (`bxd-pc`, `bxd-mobile`, `bxd-hybrid`, `bxd-clean`, `bxd-experimental`).

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use x1t_core::{Result, X1tError};

use crate::mp4::{
    build_box, build_stco_or_co64, build_stsc, build_stsz, build_stts, compress_runs,
    parse_raw_atoms, read_i32, read_i64, read_u32, read_u64, scale_deltas, scale_int, write_i32,
    write_i64, write_u32, write_u64, Frac, RawAtom,
};
use crate::verifier::{
    sample_file_mdat_hashes, verify_atom_structure_meta, verify_mobile_compatibility_meta,
    verify_offsets_meta, verify_sample_tables_meta, Mp4FileMeta,
};

pub const PADDING_NAL: [u8; 8] = [0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00];
pub const PADDING_SIZE: usize = 8;
pub const SILENT_AAC_FRAME: [u8; 6] = [0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c];
pub const SILENT_AAC_FRAME_COUNT: usize = 17;
pub const SILENT_AAC_SAMPLE_DURATION: u32 = 1024;
pub const MAX_PADDING_BYTES: usize = 512 * 1024 * 1024;
const MAX_GHOST_SAMPLES: usize = 50_000;
const CHUNK_SIZE: usize = 1024 * 1024;

#[derive(Default)]
struct AudioTableInfo {
    sample_count: usize,
    sizes: Vec<u32>,
    stts: Vec<(u32, u32)>,
    stsc: Vec<(u32, u32, u32)>,
    offsets: Vec<u64>,
}

struct TopBoxLoc {
    typ: [u8; 4],
    start: u64,
    size: u64,
    header_size: u64,
}

fn scan_top_level_boxes(f: &mut File) -> Result<Vec<TopBoxLoc>> {
    let total = f.seek(SeekFrom::End(0))?;
    let mut pos = 0u64;
    let mut out = Vec::new();
    let mut hdr8 = [0u8; 8];
    while pos + 8 <= total {
        f.seek(SeekFrom::Start(pos))?;
        if f.read_exact(&mut hdr8).is_err() {
            break;
        }
        let s32 = u32::from_be_bytes([hdr8[0], hdr8[1], hdr8[2], hdr8[3]]);
        let typ = [hdr8[4], hdr8[5], hdr8[6], hdr8[7]];
        if !typ.iter().all(|&b| (32..=126).contains(&b)) {
            break;
        }
        let (hdr, size) = if s32 == 1 {
            if pos + 16 > total {
                break;
            }
            let mut hdr16 = [0u8; 8];
            if f.read_exact(&mut hdr16).is_err() {
                break;
            }
            (16u64, u64::from_be_bytes(hdr16))
        } else if s32 == 0 {
            (8u64, total - pos)
        } else {
            (8u64, u64::from(s32))
        };
        if size < hdr || pos.saturating_add(size) > total {
            break;
        }
        out.push(TopBoxLoc {
            typ,
            start: pos,
            size,
            header_size: hdr,
        });
        pos += size;
        if s32 == 0 {
            break;
        }
    }
    Ok(out)
}

fn read_box_bytes(f: &mut File, loc: &TopBoxLoc) -> Result<Vec<u8>> {
    let len = usize::try_from(loc.size)
        .map_err(|_| X1tError::FileOrPatch("box exceeds platform address space".into()))?;
    let mut buf = vec![0u8; len];
    f.seek(SeekFrom::Start(loc.start))?;
    f.read_exact(&mut buf)?;
    Ok(buf)
}

fn read_mvhd_ts_and_dur(mvhd: &RawAtom) -> Result<(u8, u32, u64)> {
    let p = mvhd.payload();
    if p.is_empty() {
        return Err(X1tError::FileOrPatch("malformed mvhd".into()));
    }
    let ver = p[0];
    if ver == 0 {
        Ok((0, read_u32(p, 12)?, u64::from(read_u32(p, 16)?)))
    } else {
        Ok((1, read_u32(p, 20)?, read_u64(p, 24)?))
    }
}

fn patch_mvhd_duration(mvhd: &RawAtom, new_duration: u64) -> Result<Vec<u8>> {
    let mut p = mvhd.payload().to_vec();
    let ver = p[0];
    if ver == 0 && new_duration <= u64::from(u32::MAX) {
        write_u32(&mut p, 16, new_duration as u32)?;
        Ok(build_box(b"mvhd", &p, false))
    } else if ver == 1 {
        write_u64(&mut p, 24, new_duration)?;
        Ok(build_box(b"mvhd", &p, false))
    } else {
        let c_time = read_u32(&p, 4)?;
        let m_time = read_u32(&p, 8)?;
        let ts = read_u32(&p, 12)?;
        let tail = &p[20..];
        let v_flg = (1u32 << 24) | (read_u32(&p, 0)? & 0x00FF_FFFF);
        let mut new_p = Vec::with_capacity(28 + tail.len());
        new_p.extend_from_slice(&v_flg.to_be_bytes());
        new_p.extend_from_slice(&u64::from(c_time).to_be_bytes());
        new_p.extend_from_slice(&u64::from(m_time).to_be_bytes());
        new_p.extend_from_slice(&ts.to_be_bytes());
        new_p.extend_from_slice(&new_duration.to_be_bytes());
        new_p.extend_from_slice(tail);
        Ok(build_box(b"mvhd", &new_p, false))
    }
}

fn build_indeterminate_mvhd(mvhd: &RawAtom) -> Result<Vec<u8>> {
    let p = mvhd.payload();
    let ver = p[0];
    let (c_time, m_time, ts, tail_off) = if ver == 0 {
        (
            u64::from(read_u32(p, 4)?),
            u64::from(read_u32(p, 8)?),
            read_u32(p, 12)?,
            20usize,
        )
    } else {
        (read_u64(p, 4)?, read_u64(p, 12)?, read_u32(p, 20)?, 32usize)
    };
    let tail = p.get(tail_off..).unwrap_or(&[]);
    let v_flg = 1u32 << 24;
    let mut payload = Vec::with_capacity(32 + tail.len());
    payload.extend_from_slice(&v_flg.to_be_bytes());
    payload.extend_from_slice(&c_time.to_be_bytes());
    payload.extend_from_slice(&m_time.to_be_bytes());
    payload.extend_from_slice(&ts.to_be_bytes());
    payload.extend_from_slice(&u64::MAX.to_be_bytes());
    payload.extend_from_slice(tail);
    Ok(build_box(b"mvhd", &payload, false))
}

fn read_tkhd_duration(tkhd: &RawAtom) -> Result<u64> {
    let p = tkhd.payload();
    if p[0] == 0 {
        Ok(u64::from(read_u32(p, 20)?))
    } else {
        read_u64(p, 28)
    }
}

fn patch_tkhd_duration(tkhd: &RawAtom, new_duration: u64) -> Result<Vec<u8>> {
    let mut p = tkhd.payload().to_vec();
    if p[0] == 0 {
        write_u32(&mut p, 20, new_duration.min(u64::from(u32::MAX)) as u32)?;
    } else {
        write_u64(&mut p, 28, new_duration)?;
    }
    Ok(build_box(b"tkhd", &p, false))
}

fn read_mdhd_ts_and_dur(mdhd: &RawAtom) -> Result<(u32, u64)> {
    let p = mdhd.payload();
    if p[0] == 0 {
        Ok((read_u32(p, 12)?, u64::from(read_u32(p, 16)?)))
    } else {
        Ok((read_u32(p, 20)?, read_u64(p, 24)?))
    }
}

fn patch_mdhd_values(mdhd: &RawAtom, new_ts: u32, new_dur: u64) -> Result<Vec<u8>> {
    let mut p = mdhd.payload().to_vec();
    let ver = p[0];
    if ver == 0 && new_dur <= u64::from(u32::MAX) {
        write_u32(&mut p, 12, new_ts)?;
        write_u32(&mut p, 16, new_dur as u32)?;
        Ok(build_box(b"mdhd", &p, false))
    } else if ver == 1 {
        write_u32(&mut p, 20, new_ts)?;
        write_u64(&mut p, 24, new_dur)?;
        Ok(build_box(b"mdhd", &p, false))
    } else {
        let c_time = read_u32(&p, 4)?;
        let m_time = read_u32(&p, 8)?;
        let tail = &p[20..];
        let v_flg = (1u32 << 24) | (read_u32(&p, 0)? & 0x00FF_FFFF);
        let mut new_p = Vec::with_capacity(28 + tail.len());
        new_p.extend_from_slice(&v_flg.to_be_bytes());
        new_p.extend_from_slice(&u64::from(c_time).to_be_bytes());
        new_p.extend_from_slice(&u64::from(m_time).to_be_bytes());
        new_p.extend_from_slice(&new_ts.to_be_bytes());
        new_p.extend_from_slice(&new_dur.to_be_bytes());
        new_p.extend_from_slice(tail);
        Ok(build_box(b"mdhd", &new_p, false))
    }
}

fn sum_elst_segment_durations(edts: &RawAtom) -> Option<u64> {
    let children = parse_raw_atoms(edts.payload(), 0, None);
    let elst = children.into_iter().find(|a| &a.typ == b"elst")?;
    let p = elst.payload();
    if p.len() < 8 {
        return None;
    }
    let ver = p[0];
    let cnt = read_u32(p, 4).ok()? as usize;
    let mut q = 8usize;
    let mut total = 0u64;
    for _ in 0..cnt {
        if ver == 1 && q + 20 <= p.len() {
            let sd = read_i64(p, q).ok()?;
            if sd > 0 {
                total = total.saturating_add(sd as u64);
            }
            q += 20;
        } else if ver == 0 && q + 12 <= p.len() {
            let sd = read_i32(p, q).ok()?;
            if sd > 0 {
                total = total.saturating_add(sd as u64);
            }
            q += 12;
        }
    }
    Some(total)
}

fn patch_edts_elst(
    edts: &RawAtom,
    media_scale: Option<Frac>,
    add_last_segment_mvhd: u64,
) -> Result<Vec<u8>> {
    let children = parse_raw_atoms(edts.payload(), 0, None);
    let mut parts = Vec::new();
    for ch in children {
        if &ch.typ == b"elst" && ch.payload().len() >= 8 {
            let mut p = ch.payload().to_vec();
            let ver = p[0];
            let cnt = read_u32(&p, 4)? as usize;
            let mut q = 8usize;
            let step = if ver == 1 { 20 } else { 12 };
            for idx in 0..cnt {
                let is_last = idx + 1 == cnt;
                if ver == 1 && q + 20 <= p.len() {
                    let mut seg_dur = read_i64(&p, q)?;
                    let media_time = read_i64(&p, q + 8)?;
                    if is_last && add_last_segment_mvhd > 0 && seg_dur > 0 {
                        seg_dur = seg_dur.saturating_add(add_last_segment_mvhd as i64);
                        write_i64(&mut p, q, seg_dur)?;
                    }
                    if let Some(ms) = media_scale {
                        if media_time >= 0 {
                            let new_mt = scale_int(i128::from(media_time), ms, true, 64)? as i64;
                            write_i64(&mut p, q + 8, new_mt)?;
                        }
                    }
                } else if ver == 0 && q + 12 <= p.len() {
                    let mut seg_dur = read_i32(&p, q)?;
                    let media_time = read_i32(&p, q + 4)?;
                    if is_last && add_last_segment_mvhd > 0 && seg_dur > 0 {
                        seg_dur = seg_dur.saturating_add(add_last_segment_mvhd as i32);
                        write_i32(&mut p, q, seg_dur)?;
                    }
                    if let Some(ms) = media_scale {
                        if media_time >= 0 {
                            let new_mt = scale_int(i128::from(media_time), ms, true, 32)? as i32;
                            write_i32(&mut p, q + 4, new_mt)?;
                        }
                    }
                }
                q += step;
            }
            parts.extend_from_slice(&build_box(b"elst", &p, false));
        } else {
            parts.extend_from_slice(&ch.data);
        }
    }
    Ok(build_box(b"edts", &parts, false))
}

fn find_stbl_atom(trak: &RawAtom) -> Option<RawAtom> {
    let tc = parse_raw_atoms(trak.payload(), 0, None);
    let mdia = tc.into_iter().find(|a| &a.typ == b"mdia")?;
    let mc = parse_raw_atoms(mdia.payload(), 0, None);
    let minf = mc.into_iter().find(|a| &a.typ == b"minf")?;
    let mfc = parse_raw_atoms(minf.payload(), 0, None);
    mfc.into_iter().find(|a| &a.typ == b"stbl")
}

fn parse_audio_table(trak: &RawAtom) -> Result<AudioTableInfo> {
    let Some(stbl) = find_stbl_atom(trak) else {
        return Ok(AudioTableInfo::default());
    };
    let children = parse_raw_atoms(stbl.payload(), 0, None);
    let mut info = AudioTableInfo::default();
    for ch in children {
        let p = ch.payload();
        if &ch.typ == b"stsz" && p.len() >= 12 {
            let def_sz = read_u32(p, 4)?;
            let count = read_u32(p, 8)? as usize;
            info.sample_count = count;
            if def_sz > 0 {
                info.sizes = vec![def_sz; count];
            } else {
                info.sizes.reserve(count);
                for i in 0..count {
                    info.sizes.push(read_u32(p, 12 + i * 4)?);
                }
            }
        } else if &ch.typ == b"stts" && p.len() >= 8 {
            let cnt = read_u32(p, 4)? as usize;
            for i in 0..cnt {
                info.stts
                    .push((read_u32(p, 8 + i * 8)?, read_u32(p, 12 + i * 8)?));
            }
        } else if &ch.typ == b"stsc" && p.len() >= 8 {
            let cnt = read_u32(p, 4)? as usize;
            for i in 0..cnt {
                info.stsc.push((
                    read_u32(p, 8 + i * 12)?,
                    read_u32(p, 12 + i * 12)?,
                    read_u32(p, 16 + i * 12)?,
                ));
            }
        } else if &ch.typ == b"stco" && p.len() >= 8 {
            let cnt = read_u32(p, 4)? as usize;
            for i in 0..cnt {
                info.offsets.push(u64::from(read_u32(p, 8 + i * 4)?));
            }
        } else if &ch.typ == b"co64" && p.len() >= 8 {
            let cnt = read_u32(p, 4)? as usize;
            for i in 0..cnt {
                info.offsets.push(read_u64(p, 8 + i * 8)?);
            }
        }
    }
    Ok(info)
}

fn extract_video_timescale(trak: &RawAtom) -> u32 {
    let tc = parse_raw_atoms(trak.payload(), 0, None);
    let Some(mdia) = tc.into_iter().find(|a| &a.typ == b"mdia") else {
        return 0;
    };
    let mc = parse_raw_atoms(mdia.payload(), 0, None);
    let Some(mdhd) = mc.into_iter().find(|a| &a.typ == b"mdhd") else {
        return 0;
    };
    read_mdhd_ts_and_dur(&mdhd).map_or(0, |(ts, _)| ts)
}

fn extract_video_sample_count(trak: &RawAtom) -> usize {
    let Some(stbl) = find_stbl_atom(trak) else {
        return 30;
    };
    let children = parse_raw_atoms(stbl.payload(), 0, None);
    let Some(stsz) = children.into_iter().find(|a| &a.typ == b"stsz") else {
        return 30;
    };
    read_u32(stsz.payload(), 8).map_or(30, |v| v as usize)
}

fn scale_and_shape_stts(
    stts: &RawAtom,
    scale: Option<Frac>,
    tail_add_mdhd: u64,
) -> Result<(Vec<u8>, u64)> {
    let p = stts.payload();
    let count = read_u32(p, 4)? as usize;
    let mut deltas = Vec::new();
    for i in 0..count {
        let sc = read_u32(p, 8 + i * 8)? as usize;
        let d = read_u32(p, 12 + i * 8)?;
        deltas.resize(deltas.len() + sc, d);
    }
    if let Some(sc) = scale {
        deltas = scale_deltas(&deltas, sc)?;
    }
    if tail_add_mdhd > 0 {
        if let Some(last) = deltas.last_mut() {
            *last = last.saturating_add(tail_add_mdhd as u32);
        }
    }
    let total_dur: u64 = deltas.iter().map(|&d| u64::from(d)).sum();
    if scale.is_none() && tail_add_mdhd == 0 {
        return Ok((stts.data.clone(), total_dur));
    }
    let runs = compress_runs(&deltas);
    let mut body = Vec::with_capacity(8 + runs.len() * 8);
    body.extend_from_slice(&p[..4]);
    body.extend_from_slice(&(runs.len() as u32).to_be_bytes());
    for (c, d) in runs {
        body.extend_from_slice(&c.to_be_bytes());
        body.extend_from_slice(&d.to_be_bytes());
    }
    Ok((build_box(b"stts", &body, false), total_dur))
}

fn scale_ctts(ctts: &RawAtom, scale: Frac) -> Result<Vec<u8>> {
    let p = ctts.payload();
    let count = read_u32(p, 4)? as usize;
    let mut body = Vec::with_capacity(8 + count * 8);
    body.extend_from_slice(&p[..4]);
    body.extend_from_slice(&(count as u32).to_be_bytes());
    for i in 0..count {
        let sc = read_u32(p, 8 + i * 8)?;
        let off = read_i32(p, 12 + i * 8)?;
        let new_off = scale_int(i128::from(off), scale, true, 32)? as i32;
        body.extend_from_slice(&sc.to_be_bytes());
        body.extend_from_slice(&new_off.to_be_bytes());
    }
    Ok(build_box(b"ctts", &body, false))
}

fn shift_stbl_offsets(stbl: &RawAtom, shift: i64) -> Result<Vec<u8>> {
    let children = parse_raw_atoms(stbl.payload(), 0, None);
    let mut parts = Vec::new();
    for ch in children {
        let p = ch.payload();
        if &ch.typ == b"stco" {
            let cnt = read_u32(p, 4)? as usize;
            let mut offsets = Vec::with_capacity(cnt);
            for i in 0..cnt {
                let off = i64::from(read_u32(p, 8 + i * 4)?);
                offsets.push((off + shift) as u64);
            }
            parts.extend_from_slice(&build_stco_or_co64(&offsets, false));
        } else if &ch.typ == b"co64" {
            let cnt = read_u32(p, 4)? as usize;
            let mut offsets = Vec::with_capacity(cnt);
            for i in 0..cnt {
                let off = read_u64(p, 8 + i * 8)? as i128;
                offsets.push((off + i128::from(shift)) as u64);
            }
            parts.extend_from_slice(&build_stco_or_co64(&offsets, true));
        } else {
            parts.extend_from_slice(&ch.data);
        }
    }
    Ok(build_box(b"stbl", &parts, false))
}

fn rebuild_video_stbl(
    stbl: &RawAtom,
    shift: i64,
    scale: Option<Frac>,
    tail_add_mdhd: u64,
) -> Result<(Vec<u8>, u64)> {
    let children = parse_raw_atoms(stbl.payload(), 0, None);
    let mut parts = Vec::new();
    let mut stts_sum = 0u64;
    for ch in children {
        let p = ch.payload();
        if &ch.typ == b"stco" {
            let cnt = read_u32(p, 4)? as usize;
            let mut offsets = Vec::with_capacity(cnt);
            for i in 0..cnt {
                offsets.push((i64::from(read_u32(p, 8 + i * 4)?) + shift) as u64);
            }
            parts.extend_from_slice(&build_stco_or_co64(&offsets, false));
        } else if &ch.typ == b"co64" {
            let cnt = read_u32(p, 4)? as usize;
            let mut offsets = Vec::with_capacity(cnt);
            for i in 0..cnt {
                offsets.push((read_u64(p, 8 + i * 8)? as i128 + i128::from(shift)) as u64);
            }
            parts.extend_from_slice(&build_stco_or_co64(&offsets, true));
        } else if &ch.typ == b"stts" {
            let (new_stts, sum) = scale_and_shape_stts(&ch, scale, tail_add_mdhd)?;
            stts_sum = sum;
            parts.extend_from_slice(&new_stts);
        } else if &ch.typ == b"ctts" {
            if let Some(sc) = scale {
                parts.extend_from_slice(&scale_ctts(&ch, sc)?);
            } else {
                parts.extend_from_slice(&ch.data);
            }
        } else {
            parts.extend_from_slice(&ch.data);
        }
    }
    Ok((build_box(b"stbl", &parts, false), stts_sum))
}

#[allow(clippy::too_many_arguments)]
fn rebuild_video_trak(
    trak: &RawAtom,
    shift: i64,
    scale: Option<Frac>,
    eff_v_ts: u32,
    mvhd_ts: u32,
    tail_add_mdhd: u64,
    tail_add_mvhd: u64,
    strip_edts: bool,
) -> Result<Vec<u8>> {
    let children = parse_raw_atoms(trak.payload(), 0, None);
    let mdia = children
        .iter()
        .find(|a| &a.typ == b"mdia")
        .ok_or_else(|| X1tError::FileOrPatch("video trak missing mdia".into()))?;

    // Rebuild mdia
    let mdia_children = parse_raw_atoms(mdia.payload(), 0, None);
    let minf = mdia_children
        .iter()
        .find(|a| &a.typ == b"minf")
        .ok_or_else(|| X1tError::FileOrPatch("video mdia missing minf".into()))?;
    let minf_children = parse_raw_atoms(minf.payload(), 0, None);
    let mut minf_parts = Vec::new();
    let mut stts_sum = 0u64;
    for ch in minf_children {
        if &ch.typ == b"stbl" {
            let (stbl_b, s) = rebuild_video_stbl(&ch, shift, scale, tail_add_mdhd)?;
            stts_sum = s;
            minf_parts.extend_from_slice(&stbl_b);
        } else {
            minf_parts.extend_from_slice(&ch.data);
        }
    }
    let new_minf_bytes = build_box(b"minf", &minf_parts, false);

    let mut mdia_parts = Vec::new();
    let mut final_mdhd_dur = stts_sum;
    for ch in mdia_children {
        if &ch.typ == b"mdhd" {
            let (orig_ts, orig_dur) = read_mdhd_ts_and_dur(&ch)?;
            let use_ts = if eff_v_ts > 0 { eff_v_ts } else { orig_ts };
            let use_dur = if stts_sum > 0 { stts_sum } else { orig_dur };
            final_mdhd_dur = use_dur;
            if scale.is_some() || tail_add_mdhd > 0 {
                mdia_parts.extend_from_slice(&patch_mdhd_values(&ch, use_ts, use_dur)?);
            } else {
                mdia_parts.extend_from_slice(&ch.data);
            }
        } else if &ch.typ == b"minf" {
            mdia_parts.extend_from_slice(&new_minf_bytes);
        } else {
            mdia_parts.extend_from_slice(&ch.data);
        }
    }
    let new_mdia_bytes = build_box(b"mdia", &mdia_parts, false);

    let mut new_edts_bytes: Option<Vec<u8>> = None;
    let mut elst_sum: Option<u64> = None;
    if !strip_edts {
        if let Some(edts_atom) = children.iter().find(|c| &c.typ == b"edts") {
            let patched = patch_edts_elst(edts_atom, scale, tail_add_mvhd)?;
            let parsed_edts = parse_raw_atoms(&patched, 0, None);
            if let Some(pe) = parsed_edts.first() {
                elst_sum = sum_elst_segment_durations(pe);
            }
            new_edts_bytes = Some(patched);
        }
    }

    let mut parts = Vec::new();
    for ch in children {
        if &ch.typ == b"edts" {
            if let Some(ref eb) = new_edts_bytes {
                parts.extend_from_slice(eb);
            }
        } else if &ch.typ == b"tkhd" {
            if !strip_edts && mvhd_ts > 0 && eff_v_ts > 0 {
                if let Some(es) = elst_sum.filter(|&v| v > 0) {
                    parts.extend_from_slice(&patch_tkhd_duration(&ch, es)?);
                } else if final_mdhd_dur > 0 {
                    let expected_tk = ((final_mdhd_dur as f64 * f64::from(mvhd_ts))
                        / f64::from(eff_v_ts))
                    .round() as u64;
                    parts.extend_from_slice(&patch_tkhd_duration(&ch, expected_tk)?);
                } else if tail_add_mvhd > 0 {
                    let orig_tk = read_tkhd_duration(&ch)?;
                    parts.extend_from_slice(&patch_tkhd_duration(&ch, orig_tk + tail_add_mvhd)?);
                } else {
                    parts.extend_from_slice(&ch.data);
                }
            } else {
                parts.extend_from_slice(&ch.data);
            }
        } else if &ch.typ == b"mdia" {
            parts.extend_from_slice(&new_mdia_bytes);
        } else {
            parts.extend_from_slice(&ch.data);
        }
    }
    Ok(build_box(b"trak", &parts, false))
}

fn rebuild_generic_trak(trak: &RawAtom, shift: i64, strip_edts: bool) -> Result<Vec<u8>> {
    let children = parse_raw_atoms(trak.payload(), 0, None);
    let mut parts = Vec::new();
    for ch in children {
        if strip_edts && &ch.typ == b"edts" {
            continue;
        }
        if &ch.typ == b"mdia" {
            let mc = parse_raw_atoms(ch.payload(), 0, None);
            let mut mparts = Vec::new();
            for mch in mc {
                if &mch.typ == b"minf" {
                    let mfc = parse_raw_atoms(mch.payload(), 0, None);
                    let mut mfparts = Vec::new();
                    for mfch in mfc {
                        if &mfch.typ == b"stbl" {
                            mfparts.extend_from_slice(&shift_stbl_offsets(&mfch, shift)?);
                        } else {
                            mfparts.extend_from_slice(&mfch.data);
                        }
                    }
                    mparts.extend_from_slice(&build_box(b"minf", &mfparts, false));
                } else {
                    mparts.extend_from_slice(&mch.data);
                }
            }
            parts.extend_from_slice(&build_box(b"mdia", &mparts, false));
        } else {
            parts.extend_from_slice(&ch.data);
        }
    }
    Ok(build_box(b"trak", &parts, false))
}

fn rebuild_inflated_audio_trak(
    trak: &RawAtom,
    shift: i64,
    info: &AudioTableInfo,
    pad_count: usize,
    ghost_offset: u64,
    strip_edts: bool,
) -> Result<Vec<u8>> {
    let mut new_sizes = info.sizes.clone();
    new_sizes.resize(new_sizes.len() + pad_count, PADDING_SIZE as u32);
    let mut new_stts = info.stts.clone();
    new_stts.push((pad_count as u32, 1));
    let mut new_stsc = info.stsc.clone();
    new_stsc.push(((info.offsets.len() + 1) as u32, pad_count as u32, 1));
    let mut new_offsets: Vec<u64> = info
        .offsets
        .iter()
        .map(|&off| (off as i128 + i128::from(shift)) as u64)
        .collect();
    new_offsets.push(ghost_offset);

    let children = parse_raw_atoms(trak.payload(), 0, None);
    let mut parts = Vec::new();
    for ch in children {
        if strip_edts && &ch.typ == b"edts" {
            continue;
        }
        if &ch.typ == b"mdia" {
            let mc = parse_raw_atoms(ch.payload(), 0, None);
            let mut mparts = Vec::new();
            for mch in mc {
                if &mch.typ == b"minf" {
                    let mfc = parse_raw_atoms(mch.payload(), 0, None);
                    let mut mfparts = Vec::new();
                    for mfch in mfc {
                        if &mfch.typ == b"stbl" {
                            let stbl_c = parse_raw_atoms(mfch.payload(), 0, None);
                            let mut sparts = Vec::new();
                            for sch in stbl_c {
                                if &sch.typ == b"stts" {
                                    sparts.extend_from_slice(&build_stts(&new_stts));
                                } else if &sch.typ == b"stsz" {
                                    sparts.extend_from_slice(&build_stsz(&new_sizes));
                                } else if &sch.typ == b"stsc" {
                                    sparts.extend_from_slice(&build_stsc(&new_stsc));
                                } else if &sch.typ == b"stco" || &sch.typ == b"co64" {
                                    sparts.extend_from_slice(&build_stco_or_co64(
                                        &new_offsets,
                                        false,
                                    ));
                                } else {
                                    sparts.extend_from_slice(&sch.data);
                                }
                            }
                            mfparts.extend_from_slice(&build_box(b"stbl", &sparts, false));
                        } else {
                            mfparts.extend_from_slice(&mfch.data);
                        }
                    }
                    mparts.extend_from_slice(&build_box(b"minf", &mfparts, false));
                } else {
                    mparts.extend_from_slice(&mch.data);
                }
            }
            parts.extend_from_slice(&build_box(b"mdia", &mparts, false));
        } else {
            parts.extend_from_slice(&ch.data);
        }
    }
    Ok(build_box(b"trak", &parts, false))
}

pub struct BxdConfig<'a> {
    pub src: &'a Path,
    pub out: &'a Path,
    pub target_timescale: Option<u32>,
    pub multiplier: usize,
    pub indeterminate_mvhd: bool,
    pub preset_mode: &'a str,
    pub padding_bytes: u64,
    pub max_tail_ms: u32,
}

pub fn execute_bxd<FLog>(
    cfg: &BxdConfig<'_>,
    mut emit: FLog,
    cancel: Option<&AtomicBool>,
) -> Result<()>
where
    FLog: FnMut(&str),
{
    let normalized_mode = cfg.preset_mode.to_ascii_lowercase().replace("x1t-", "bxd-");
    let strip_edts = !matches!(
        normalized_mode.as_str(),
        "bxd-mobile" | "bxd-hybrid" | "bxd-clean"
    );
    let inflate_audio_table = !matches!(
        normalized_mode.as_str(),
        "bxd-mobile" | "bxd-hybrid" | "bxd-clean"
    );
    let multiplier = cfg.multiplier.max(2);
    let padding_bytes = (cfg.padding_bytes as usize).min(MAX_PADDING_BYTES);
    let max_tail_ms = cfg.max_tail_ms.min(5000);

    let mode_title = match normalized_mode.as_str() {
        "bxd-pc" | "bxd-experimental" => "X1T For PC (MP4 Timing Compatibility)",
        "bxd-mobile" => "X1T For Mobile (MP4 Timing + Mobile Compatible)",
        "bxd-hybrid" => "X1T Hybrid (MP4 Timing + Tail Delta Shaping)",
        "bxd-clean" => "X1T Clean (Pure MP4 Timing)",
        _ => "X1T",
    };

    emit(&format!("[INIT] {mode_title}"));
    emit(&format!(
        "[READ] {}",
        cfg.src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
    ));

    let mut f_src = File::open(cfg.src)?;
    let top_locs = scan_top_level_boxes(&mut f_src)?;
    if top_locs.iter().any(|b| &b.typ == b"moof") {
        return Err(X1tError::FileOrPatch(
            "Fragmented MP4 (moof) not supported by X1T method.".into(),
        ));
    }
    let ftyp_loc = top_locs.iter().find(|b| &b.typ == b"ftyp");
    let moov_loc = top_locs.iter().find(|b| &b.typ == b"moov").ok_or_else(|| {
        X1tError::FileOrPatch("Missing moov or mdat atom; not a standard MP4 container.".into())
    })?;
    let mdat_loc = top_locs.iter().find(|b| &b.typ == b"mdat").ok_or_else(|| {
        X1tError::FileOrPatch("Missing moov or mdat atom; not a standard MP4 container.".into())
    })?;

    let ftyp_raw = ftyp_loc
        .map(|l| read_box_bytes(&mut f_src, l))
        .transpose()?;
    let is_mov = cfg
        .src
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mov"))
        || ftyp_raw
            .as_ref()
            .is_some_and(|b| b.len() >= 12 && &b[8..12] == b"qt  ");

    let ftyp_bytes = if is_mov || ftyp_raw.is_none() {
        emit("[NORMALIZE] Container branding: QuickTime (.mov) -> MP4 (isom/mp42)");
        build_box(b"ftyp", b"mp42\x00\x00\x02\x00isomiso2mp41mp42", false)
    } else {
        ftyp_raw.unwrap_or_default()
    };

    let orig_mdat_payload_len = mdat_loc.size - mdat_loc.header_size;
    let orig_mdat_sample = sample_file_mdat_hashes(
        cfg.src,
        mdat_loc.start + mdat_loc.header_size,
        orig_mdat_payload_len,
    )?;

    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(X1tError::Cancelled);
    }

    emit("[PARSE] Parsing tracks and timing structures...");
    let moov_bytes_raw = read_box_bytes(&mut f_src, moov_loc)?;
    let moov_payload_start = moov_loc.header_size as usize;
    let moov_children = parse_raw_atoms(&moov_bytes_raw[moov_payload_start..], 0, None);
    let mvhd_atom = moov_children
        .iter()
        .find(|a| &a.typ == b"mvhd")
        .ok_or_else(|| X1tError::FileOrPatch("Missing mvhd atom in moov container.".into()))?;
    let (_, mvhd_ts, orig_mvhd_dur) = read_mvhd_ts_and_dur(mvhd_atom)?;

    let mut video_trak: Option<RawAtom> = None;
    let mut audio_trak: Option<RawAtom> = None;
    let mut other_traks: Vec<RawAtom> = Vec::new();
    let mut has_traks = false;

    for trak in moov_children.iter().filter(|a| &a.typ == b"trak") {
        has_traks = true;
        let tc = parse_raw_atoms(trak.payload(), 0, None);
        let Some(mdia) = tc.into_iter().find(|a| &a.typ == b"mdia") else {
            other_traks.push(trak.clone());
            continue;
        };
        let mc = parse_raw_atoms(mdia.payload(), 0, None);
        let Some(hdlr) = mc.into_iter().find(|a| &a.typ == b"hdlr") else {
            other_traks.push(trak.clone());
            continue;
        };
        if hdlr.payload().len() < 12 {
            other_traks.push(trak.clone());
            continue;
        }
        let h_type = &hdlr.payload()[8..12];
        if h_type == b"vide" && video_trak.is_none() {
            video_trak = Some(trak.clone());
        } else if h_type == b"soun" && audio_trak.is_none() {
            audio_trak = Some(trak.clone());
        } else {
            other_traks.push(trak.clone());
        }
    }

    if !has_traks {
        return Err(X1tError::FileOrPatch(
            "No tracks found in container.".into(),
        ));
    }
    let video_trak = video_trak
        .ok_or_else(|| X1tError::FileOrPatch("No video track found in source file.".into()))?;

    let v_orig_ts = extract_video_timescale(&video_trak);
    let eff_v_ts = cfg
        .target_timescale
        .filter(|&ts| ts > 0)
        .unwrap_or(v_orig_ts);
    let video_scale = if v_orig_ts > 0 && eff_v_ts > 0 && v_orig_ts != eff_v_ts {
        emit(&format!(
            "[PATCH] video timescale: {v_orig_ts} -> {eff_v_ts}"
        ));
        Some(Frac::new(i128::from(eff_v_ts), i128::from(v_orig_ts))?)
    } else {
        None
    };

    let mut tail_add_mdhd = 0u64;
    let mut tail_add_mvhd = 0u64;
    if normalized_mode == "bxd-hybrid" && max_tail_ms > 0 && eff_v_ts > 0 {
        tail_add_mdhd =
            (((f64::from(max_tail_ms) / 1000.0) * f64::from(eff_v_ts)).round() as u64).max(1);
        if mvhd_ts > 0 {
            tail_add_mvhd =
                ((tail_add_mdhd as f64 * f64::from(mvhd_ts)) / f64::from(eff_v_ts)).round() as u64;
        }
        emit(&format!(
            "[PATCH] Hybrid tail delta shaping: +{tail_add_mdhd} ticks ({max_tail_ms} ms ceiling)"
        ));
    }

    let has_audio = audio_trak.is_some();
    let audio_info = match audio_trak.as_ref() {
        Some(at) => parse_audio_table(at)?,
        None => AudioTableInfo::default(),
    };
    let base_pad_samples = if has_audio {
        audio_info.sample_count
    } else {
        extract_video_sample_count(&video_trak)
    };
    let default_pad_count = 10usize.max(base_pad_samples.saturating_mul(multiplier - 1));

    let mut ghost_nal_block = Vec::new();
    let mut free_box_bytes = Vec::new();
    let mut audio_pad_count = 0usize;

    if inflate_audio_table {
        if has_audio {
            let raw_pad = audio_info.sample_count.saturating_mul(multiplier - 1);
            audio_pad_count = raw_pad.min(MAX_GHOST_SAMPLES);
            emit(&format!(
                "[INFLATE] Audio track {multiplier}x ghost sample inflation (PC mode: {audio_pad_count} ghost samples)"
            ));
            emit(
                "[WARN] PC preset adds trailing ghost bytes. May cause buffering or audio mute on \
                 mobile viewers; recommend X1T For Mobile for mobile streaming.",
            );
            if audio_pad_count > 0 {
                ghost_nal_block.reserve(audio_pad_count * PADDING_SIZE);
                for _ in 0..audio_pad_count {
                    ghost_nal_block.extend_from_slice(&PADDING_NAL);
                }
            }
        } else {
            emit("[INFLATE] Video-only container (no audio ghost table inflation)");
        }
    } else if normalized_mode == "bxd-mobile" || normalized_mode == "bxd-hybrid" {
        let pad_len = if padding_bytes > 0 {
            padding_bytes
        } else {
            (default_pad_count * PADDING_SIZE).min(4096)
        }
        .min(MAX_PADDING_BYTES);
        if pad_len > 0 {
            let zeros = vec![0u8; pad_len];
            free_box_bytes = build_box(b"free", &zeros, false);
        }
        emit(&format!(
            "[INFLATE] ISO-BMFF compliant 'free' box padding ({} bytes)",
            free_box_bytes.len()
        ));
    }

    let new_mvhd = if cfg.indeterminate_mvhd {
        emit("[PATCH] mvhd.duration = indeterminate (-1)");
        build_indeterminate_mvhd(mvhd_atom)?
    } else if tail_add_mvhd > 0 {
        patch_mvhd_duration(mvhd_atom, orig_mvhd_dur + tail_add_mvhd)?
    } else {
        mvhd_atom.data.clone()
    };

    let assemble_moov = |shift: i64, ghost_offset: u64| -> Result<Vec<u8>> {
        let mut parts = Vec::new();
        parts.extend_from_slice(&new_mvhd);
        parts.extend_from_slice(&rebuild_video_trak(
            &video_trak,
            shift,
            video_scale,
            eff_v_ts,
            mvhd_ts,
            tail_add_mdhd,
            tail_add_mvhd,
            strip_edts,
        )?);
        if let Some(ref at) = audio_trak {
            if inflate_audio_table && audio_pad_count > 0 {
                parts.extend_from_slice(&rebuild_inflated_audio_trak(
                    at,
                    shift,
                    &audio_info,
                    audio_pad_count,
                    ghost_offset,
                    strip_edts,
                )?);
            } else {
                parts.extend_from_slice(&rebuild_generic_trak(at, shift, strip_edts)?);
            }
        }
        for ot in &other_traks {
            parts.extend_from_slice(&rebuild_generic_trak(ot, shift, strip_edts)?);
        }
        for extra in &moov_children {
            if &extra.typ != b"mvhd" && &extra.typ != b"trak" {
                parts.extend_from_slice(&extra.data);
            }
        }
        Ok(build_box(b"moov", &parts, false))
    };

    let dummy_moov = assemble_moov(0, 0)?;
    let mut final_moov_size = dummy_moov.len() as u64;
    let mut new_mdat_offset = ftyp_bytes.len() as u64 + final_moov_size;
    let old_mdat_offset = mdat_loc.start;
    let mut shift = new_mdat_offset as i64 - old_mdat_offset as i64;
    let mut ghost_offset = new_mdat_offset + mdat_loc.size;
    let mut final_moov = assemble_moov(shift, ghost_offset)?;
    if final_moov.len() as u64 != final_moov_size {
        final_moov_size = final_moov.len() as u64;
        new_mdat_offset = ftyp_bytes.len() as u64 + final_moov_size;
        shift = new_mdat_offset as i64 - old_mdat_offset as i64;
        ghost_offset = new_mdat_offset + mdat_loc.size;
        final_moov = assemble_moov(shift, ghost_offset)?;
    }

    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(X1tError::Cancelled);
    }

    emit(&format!("[WRITE] Writing {mode_title} container..."));
    {
        let mut f_out = File::create(cfg.out)?;
        f_out.write_all(&ftyp_bytes)?;
        f_out.write_all(&final_moov)?;

        f_src.seek(SeekFrom::Start(mdat_loc.start))?;
        let mut mdat_hdr = vec![0u8; mdat_loc.header_size as usize];
        f_src.read_exact(&mut mdat_hdr)?;
        f_out.write_all(&mdat_hdr)?;

        let mut remaining = orig_mdat_payload_len;
        let mut buf = vec![0u8; CHUNK_SIZE];
        while remaining > 0 {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                drop(f_out);
                let _ = fs::remove_file(cfg.out);
                return Err(X1tError::Cancelled);
            }
            let take = (remaining as usize).min(buf.len());
            let n = f_src.read(&mut buf[..take])?;
            if n == 0 {
                break;
            }
            f_out.write_all(&buf[..n])?;
            remaining -= n as u64;
        }
        if !free_box_bytes.is_empty() {
            f_out.write_all(&free_box_bytes)?;
        }
        if !ghost_nal_block.is_empty() {
            f_out.write_all(&ghost_nal_block)?;
        }
        f_out.flush()?;
    }

    emit("[VERIFY] atom structure");
    let out_meta = Mp4FileMeta::from_file(cfg.out)?;
    let struct_res = verify_atom_structure_meta(&out_meta);
    if struct_res.malformed_atoms {
        let _ = fs::remove_file(cfg.out);
        return Err(X1tError::FileOrPatch(format!(
            "CRITICAL: Output atom structure corrupted: {}",
            struct_res.details.join("; ")
        )));
    }
    if struct_res.has_trailing_data {
        emit(&format!(
            "[REPORT] Structure status: {} ({} ghost bytes)",
            struct_res.status, struct_res.trailing_bytes_count
        ));
    } else {
        emit(&format!("[REPORT] Structure status: {}", struct_res.status));
    }

    emit("[VERIFY] chunk offsets");
    let (valid_offsets, offset_issues) = verify_offsets_meta(&out_meta);
    if !valid_offsets {
        emit(&format!(
            "[REPORT] Chunk offsets status: EXPERIMENTAL ({} offsets)",
            offset_issues.len()
        ));
    }

    emit("[VERIFY] sample tables");
    let (valid_tables, table_issues) = verify_sample_tables_meta(&out_meta);
    if !valid_tables {
        let _ = fs::remove_file(cfg.out);
        return Err(X1tError::FileOrPatch(format!(
            "CRITICAL: Sample table validation failed: {}",
            table_issues.join("; ")
        )));
    }

    emit("[VERIFY] mdat payload");
    let verify_mdat = out_meta
        .top_boxes
        .iter()
        .find(|b| &b.typ == b"mdat")
        .ok_or_else(|| {
            let _ = fs::remove_file(cfg.out);
            X1tError::FileOrPatch("Verification failed: output missing mdat atom.".into())
        })?;
    let out_sample = sample_file_mdat_hashes(
        cfg.out,
        verify_mdat.pos + verify_mdat.hdr,
        verify_mdat.size - verify_mdat.hdr,
    )?;
    if out_sample != orig_mdat_sample {
        let _ = fs::remove_file(cfg.out);
        return Err(X1tError::FileOrPatch(
            "CRITICAL: mdat payload modified during patch.".into(),
        ));
    }

    let mob_rep = verify_mobile_compatibility_meta(&out_meta);
    emit(&format!(
        "[VERIFY] mobile compatibility: {}",
        mob_rep.status
    ));
    if !mob_rep.compatible {
        for iss in mob_rep.issues.iter().take(3) {
            emit(&format!("[WARN] Mobile check: {iss}"));
        }
    }
    emit(&format!("[SUCCESS] {mode_title} complete"));
    Ok(())
}

fn read_tkhd_track_id(tkhd: &RawAtom) -> Result<u32> {
    let p = tkhd.payload();
    if p.is_empty() {
        return Err(X1tError::FileOrPatch("malformed tkhd".into()));
    }
    if p[0] == 0 {
        read_u32(p, 12)
    } else {
        read_u32(p, 20)
    }
}

fn patch_tkhd_id_and_duration(
    tkhd: &RawAtom,
    new_track_id: Option<u32>,
    new_duration: u64,
) -> Result<Vec<u8>> {
    let mut p = tkhd.payload().to_vec();
    if p.is_empty() {
        return Err(X1tError::FileOrPatch("malformed tkhd".into()));
    }
    if p[0] == 0 {
        if let Some(tid) = new_track_id {
            write_u32(&mut p, 12, tid)?;
        }
        write_u32(&mut p, 20, new_duration.min(u64::from(u32::MAX)) as u32)?;
    } else {
        if let Some(tid) = new_track_id {
            write_u32(&mut p, 20, tid)?;
        }
        write_u64(&mut p, 28, new_duration)?;
    }
    Ok(build_box(b"tkhd", &p, false))
}

fn build_mvhd_v0_finite(
    mvhd: &RawAtom,
    timescale: u32,
    duration: u64,
    next_track_id: u32,
) -> Result<Vec<u8>> {
    let p = mvhd.payload();
    if p.is_empty() {
        return Err(X1tError::FileOrPatch("malformed mvhd".into()));
    }
    let dur32 = duration.min(u64::from(u32::MAX)) as u32;
    let mut out = if p[0] == 0 && p.len() >= 100 {
        let mut v = p.to_vec();
        write_u32(&mut v, 12, timescale)?;
        write_u32(&mut v, 16, dur32)?;
        v
    } else if p[0] == 1 && p.len() >= 112 {
        let c_time = read_u64(p, 4)?.min(u64::from(u32::MAX)) as u32;
        let m_time = read_u64(p, 12)?.min(u64::from(u32::MAX)) as u32;
        let tail = &p[32..];
        let mut v = Vec::with_capacity(20 + tail.len());
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&c_time.to_be_bytes());
        v.extend_from_slice(&m_time.to_be_bytes());
        v.extend_from_slice(&timescale.to_be_bytes());
        v.extend_from_slice(&dur32.to_be_bytes());
        v.extend_from_slice(tail);
        v
    } else {
        return Err(X1tError::FileOrPatch("unsupported mvhd layout".into()));
    };
    let n_off = out.len() - 4;
    write_u32(&mut out, n_off, next_track_id)?;
    Ok(build_box(b"mvhd", &out, false))
}

fn build_clean_x1t_udta() -> Vec<u8> {
    let hdlr_payload =
        b"\x00\x00\x00\x00\x00\x00\x00\x00mdirappl\x00\x00\x00\x00\x00\x00\x00\x00\x00";
    let hdlr = build_box(b"hdlr", hdlr_payload, false);

    let mut data_payload = Vec::with_capacity(8 + 7);
    data_payload.extend_from_slice(&1u32.to_be_bytes());
    data_payload.extend_from_slice(&0u32.to_be_bytes());
    data_payload.extend_from_slice(b"X1T Hub");
    let data_box = build_box(b"data", &data_payload, false);
    let too_box = build_box(b"\xa9too", &data_box, false);
    let ilst = build_box(b"ilst", &too_box, false);

    let mut meta_payload = Vec::with_capacity(4 + hdlr.len() + ilst.len());
    meta_payload.extend_from_slice(&0u32.to_be_bytes());
    meta_payload.extend_from_slice(&hdlr);
    meta_payload.extend_from_slice(&ilst);
    let meta = build_box(b"meta", &meta_payload, false);
    build_box(b"udta", &meta, false)
}

fn build_x1t_bxd_audio_trak(
    trak: &RawAtom,
    info: &AudioTableInfo,
    mdat2_payload_offset: u64,
    new_track_id: Option<u32>,
    new_mdhd_dur: u64,
    new_tkhd_dur: u64,
    add_elst_mvhd: u64,
) -> Result<Vec<u8>> {
    let mut new_sizes = info.sizes.clone();
    new_sizes.resize(
        new_sizes.len() + SILENT_AAC_FRAME_COUNT,
        SILENT_AAC_FRAME.len() as u32,
    );

    let mut new_stts = info.stts.clone();
    new_stts.push((SILENT_AAC_FRAME_COUNT as u32, SILENT_AAC_SAMPLE_DURATION));

    let mut new_stsc = info.stsc.clone();
    let new_chunk_idx = (info.offsets.len() + 1) as u32;
    new_stsc.push((new_chunk_idx, SILENT_AAC_FRAME_COUNT as u32, 1));

    let mut new_offsets = info.offsets.clone();
    new_offsets.push(mdat2_payload_offset);
    let use_co64 = new_offsets.iter().any(|&o| o > u64::from(u32::MAX));

    let children = parse_raw_atoms(trak.payload(), 0, None);
    let mut parts = Vec::new();
    for ch in children {
        if &ch.typ == b"tkhd" {
            parts.extend_from_slice(&patch_tkhd_id_and_duration(
                &ch,
                new_track_id,
                new_tkhd_dur,
            )?);
        } else if &ch.typ == b"edts" {
            parts.extend_from_slice(&patch_edts_elst(&ch, None, add_elst_mvhd)?);
        } else if &ch.typ == b"mdia" {
            let mc = parse_raw_atoms(ch.payload(), 0, None);
            let mut mparts = Vec::new();
            for mch in mc {
                if &mch.typ == b"mdhd" {
                    let (ts, _) = read_mdhd_ts_and_dur(&mch)?;
                    mparts.extend_from_slice(&patch_mdhd_values(&mch, ts, new_mdhd_dur)?);
                } else if &mch.typ == b"minf" {
                    let mfc = parse_raw_atoms(mch.payload(), 0, None);
                    let mut mfparts = Vec::new();
                    for mfch in mfc {
                        if &mfch.typ == b"stbl" {
                            let stbl_c = parse_raw_atoms(mfch.payload(), 0, None);
                            let mut sparts = Vec::new();
                            for sch in stbl_c {
                                if &sch.typ == b"stts" {
                                    sparts.extend_from_slice(&build_stts(&new_stts));
                                } else if &sch.typ == b"stsz" {
                                    sparts.extend_from_slice(&build_stsz(&new_sizes));
                                } else if &sch.typ == b"stsc" {
                                    sparts.extend_from_slice(&build_stsc(&new_stsc));
                                } else if &sch.typ == b"stco" || &sch.typ == b"co64" {
                                    sparts.extend_from_slice(&build_stco_or_co64(
                                        &new_offsets,
                                        use_co64,
                                    ));
                                } else {
                                    sparts.extend_from_slice(&sch.data);
                                }
                            }
                            mfparts.extend_from_slice(&build_box(b"stbl", &sparts, false));
                        } else {
                            mfparts.extend_from_slice(&mfch.data);
                        }
                    }
                    mparts.extend_from_slice(&build_box(b"minf", &mfparts, false));
                } else {
                    mparts.extend_from_slice(&mch.data);
                }
            }
            parts.extend_from_slice(&build_box(b"mdia", &mparts, false));
        } else {
            parts.extend_from_slice(&ch.data);
        }
    }
    Ok(build_box(b"trak", &parts, false))
}

/// Execute `x1t-bxd`: non-faststart dual-audio append container with 17 silent AAC frames in a 2nd `mdat`.
pub fn execute_x1t_bxd<FLog>(
    src: &Path,
    out: &Path,
    mut emit: FLog,
    cancel: Option<&AtomicBool>,
) -> Result<()>
where
    FLog: FnMut(&str),
{
    emit("[INIT] X1T BXD (Dual-Audio Append Container)");
    emit(&format!(
        "[READ] {}",
        src.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));

    let mut f_src = File::open(src)?;
    let src_len = f_src.seek(SeekFrom::End(0))?;
    let top_locs = scan_top_level_boxes(&mut f_src)?;
    if top_locs.iter().any(|b| &b.typ == b"moof") {
        return Err(X1tError::FileOrPatch(
            "Fragmented MP4 (moof) not supported by X1T BXD.".into(),
        ));
    }
    let moov_loc = top_locs.iter().find(|b| &b.typ == b"moov").ok_or_else(|| {
        X1tError::FileOrPatch("Missing moov atom; not a standard MP4 container.".into())
    })?;
    let mdat_loc = top_locs.iter().find(|b| &b.typ == b"mdat").ok_or_else(|| {
        X1tError::FileOrPatch("Missing mdat atom; not a standard MP4 container.".into())
    })?;

    let orig_mdat_sample = sample_file_mdat_hashes(
        src,
        mdat_loc.start + mdat_loc.header_size,
        mdat_loc.size - mdat_loc.header_size,
    )?;

    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(X1tError::Cancelled);
    }

    emit("[PARSE] Parsing tracks and audio sample tables...");
    let moov_bytes_raw = read_box_bytes(&mut f_src, moov_loc)?;
    let moov_children = parse_raw_atoms(&moov_bytes_raw[moov_loc.header_size as usize..], 0, None);
    let mvhd_atom = moov_children
        .iter()
        .find(|a| &a.typ == b"mvhd")
        .ok_or_else(|| X1tError::FileOrPatch("Missing mvhd atom in moov container.".into()))?;

    let mut video_trak: Option<RawAtom> = None;
    let mut audio_trak: Option<RawAtom> = None;
    let mut other_traks: Vec<RawAtom> = Vec::new();
    let mut max_track_id = 0u32;

    for trak in moov_children.iter().filter(|a| &a.typ == b"trak") {
        let tc = parse_raw_atoms(trak.payload(), 0, None);
        if let Some(tkhd) = tc.iter().find(|a| &a.typ == b"tkhd") {
            if let Ok(tid) = read_tkhd_track_id(tkhd) {
                max_track_id = max_track_id.max(tid);
            }
        }
        let Some(mdia) = tc.into_iter().find(|a| &a.typ == b"mdia") else {
            other_traks.push(trak.clone());
            continue;
        };
        let mc = parse_raw_atoms(mdia.payload(), 0, None);
        let Some(hdlr) = mc.into_iter().find(|a| &a.typ == b"hdlr") else {
            other_traks.push(trak.clone());
            continue;
        };
        if hdlr.payload().len() < 12 {
            other_traks.push(trak.clone());
            continue;
        }
        let h_type = &hdlr.payload()[8..12];
        if h_type == b"vide" && video_trak.is_none() {
            video_trak = Some(trak.clone());
        } else if h_type == b"soun" && audio_trak.is_none() {
            audio_trak = Some(trak.clone());
        } else {
            other_traks.push(trak.clone());
        }
    }

    let video_trak = video_trak
        .ok_or_else(|| X1tError::FileOrPatch("No video track found in source file.".into()))?;

    let mut mdat2_payload = Vec::with_capacity(SILENT_AAC_FRAME_COUNT * SILENT_AAC_FRAME.len());
    for _ in 0..SILENT_AAC_FRAME_COUNT {
        mdat2_payload.extend_from_slice(&SILENT_AAC_FRAME);
    }
    let mdat2_box = build_box(b"mdat", &mdat2_payload, false);
    let mdat2_payload_offset = src_len + 8;

    let mut moov_parts = Vec::new();
    let (mvhd_dur, next_track_id, audio_traks) = if let Some(ref at) = audio_trak {
        let audio_info = parse_audio_table(at)?;
        let tc = parse_raw_atoms(at.payload(), 0, None);
        let orig_tkhd_dur = tc
            .iter()
            .find(|a| &a.typ == b"tkhd")
            .and_then(|t| read_tkhd_duration(t).ok())
            .unwrap_or(0);
        let (audio_ts, orig_mdhd_dur) = tc
            .iter()
            .find(|a| &a.typ == b"mdia")
            .and_then(|m| {
                parse_raw_atoms(m.payload(), 0, None)
                    .into_iter()
                    .find(|a| &a.typ == b"mdhd")
            })
            .and_then(|md| read_mdhd_ts_and_dur(&md).ok())
            .unwrap_or((48000, 0));

        let add_samples = u64::from(SILENT_AAC_FRAME_COUNT as u32 * SILENT_AAC_SAMPLE_DURATION);
        let new_mdhd_dur = orig_mdhd_dur.saturating_add(add_samples);
        let new_tkhd_dur = if audio_ts > 0 {
            ((new_mdhd_dur as f64 / f64::from(audio_ts)) * 1000.0).round() as u64
        } else {
            orig_tkhd_dur
        };
        let add_elst_mvhd = new_tkhd_dur.saturating_sub(orig_tkhd_dur);
        let dup_track_id = max_track_id.saturating_add(1);

        emit(&format!(
            "[PATCH] Appending 110B mdat2 ({SILENT_AAC_FRAME_COUNT} silent AAC frames) + duplicating soun track (id={dup_track_id})"
        ));
        let a1 = build_x1t_bxd_audio_trak(
            at,
            &audio_info,
            mdat2_payload_offset,
            None,
            new_mdhd_dur,
            new_tkhd_dur,
            add_elst_mvhd,
        )?;
        let a2 = build_x1t_bxd_audio_trak(
            at,
            &audio_info,
            mdat2_payload_offset,
            Some(dup_track_id),
            new_mdhd_dur,
            new_tkhd_dur,
            add_elst_mvhd,
        )?;
        (new_tkhd_dur, dup_track_id.saturating_add(1), vec![a1, a2])
    } else {
        let (_, orig_ts, orig_dur) = read_mvhd_ts_and_dur(mvhd_atom)?;
        let dur_ms = if orig_ts > 0 {
            ((orig_dur as f64 / f64::from(orig_ts)) * 1000.0).round() as u64
        } else {
            orig_dur
        };
        emit("[PATCH] Video-only container: finite mvhd v0 + non-faststart moov");
        (dur_ms, max_track_id.saturating_add(1), Vec::new())
    };

    moov_parts.extend_from_slice(&build_mvhd_v0_finite(
        mvhd_atom,
        1000,
        mvhd_dur,
        next_track_id,
    )?);
    moov_parts.extend_from_slice(&video_trak.data);
    for at_bytes in audio_traks {
        moov_parts.extend_from_slice(&at_bytes);
    }
    for ot in &other_traks {
        moov_parts.extend_from_slice(&ot.data);
    }
    for extra in &moov_children {
        if &extra.typ != b"mvhd" && &extra.typ != b"trak" && &extra.typ != b"udta" {
            moov_parts.extend_from_slice(&extra.data);
        }
    }
    moov_parts.extend_from_slice(&build_clean_x1t_udta());
    let final_moov = build_box(b"moov", &moov_parts, false);

    emit("[WRITE] Writing X1T BXD non-faststart container...");
    {
        f_src.seek(SeekFrom::Start(0))?;
        let mut f_out = File::create(out)?;
        let mut buf = vec![0u8; CHUNK_SIZE];
        let mut pos = 0u64;
        let moov_type_start = moov_loc.start + 4;
        let moov_type_end = moov_loc.start + 8;

        while pos < src_len {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                drop(f_out);
                let _ = fs::remove_file(out);
                return Err(X1tError::Cancelled);
            }
            let take = ((src_len - pos) as usize).min(buf.len());
            let n = f_src.read(&mut buf[..take])?;
            if n == 0 {
                break;
            }
            let chunk_end = pos + n as u64;
            if chunk_end > moov_type_start && pos < moov_type_end {
                for (idx, b) in b"free".iter().enumerate() {
                    let target = moov_type_start + idx as u64;
                    if target >= pos && target < chunk_end {
                        buf[(target - pos) as usize] = *b;
                    }
                }
            }
            f_out.write_all(&buf[..n])?;
            pos = chunk_end;
        }
        f_out.write_all(&mdat2_box)?;
        f_out.write_all(&final_moov)?;
        f_out.flush()?;
    }

    emit("[VERIFY] atom structure and payload");
    let out_meta = Mp4FileMeta::from_file(out)?;
    let struct_res = verify_atom_structure_meta(&out_meta);
    if struct_res.malformed_atoms {
        let _ = fs::remove_file(out);
        return Err(X1tError::FileOrPatch(format!(
            "CRITICAL: Output atom structure corrupted: {}",
            struct_res.details.join("; ")
        )));
    }
    let verify_mdat = out_meta
        .top_boxes
        .iter()
        .find(|b| &b.typ == b"mdat")
        .ok_or_else(|| {
            let _ = fs::remove_file(out);
            X1tError::FileOrPatch("Verification failed: output missing mdat atom.".into())
        })?;
    let out_sample = sample_file_mdat_hashes(
        out,
        verify_mdat.pos + verify_mdat.hdr,
        verify_mdat.size - verify_mdat.hdr,
    )?;
    if out_sample != orig_mdat_sample {
        let _ = fs::remove_file(out);
        return Err(X1tError::FileOrPatch(
            "CRITICAL: mdat payload modified during patch.".into(),
        ));
    }

    emit("[SUCCESS] X1T BXD complete");
    Ok(())
}
