//! X1T Zilem container-only MP4 patcher (`zilem`, `zilem-v3`, `zilem-mobile`).

use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use x1t_core::{Result, X1tError};

use crate::mp4::{read_u16, read_u32, read_u64, write_u32, write_u64, Atom};
use crate::sha256::Sha256;

pub const PRODUCTION_TAG: &str = "X1T Zilem v1";
pub const REFERENCE_TAG: &str = "TikQuick Quality Method - https://tikquick.online/ - v25 - Orion";
pub const HAZE_TAG: &str = "X1T Hub | x1t-haze";
pub const ZETA_TRAILER_PREFIX: &str = "ZETA_OPTIMIZED/3";

pub const SILENCE_FRAME: [u8; 6] = [0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c];
pub const APPENDED_SAMPLES: usize = 17;
pub const APPENDED_CHUNK_SIZES: (u32, u32) = (9, 8);
pub const AUDIO_FRAME_SAMPLES: u64 = 1024;
pub const NEW_TRACK_DESCRIPTION: [u8; 8] = [0x11, 0x80, 0x04, 0xc0, 0x40, 0x00, 0x20, 0x00];

pub const TAIL_FRAME: [u8; 15] = [
    0xa0, 0x98, 0x00, 0x40, 0x01, 0x28, 0x00, 0x64, 0x00, 0x00, 0x03, 0x50, 0x00, 0x00, 0x38,
];
pub const TAIL_REPLACED_SAMPLES: usize = 4;

const MDAT2_SIZE: usize = 8 + SILENCE_FRAME.len() * APPENDED_SAMPLES;
const TAIL_MDAT_SIZE: usize = 8 + TAIL_FRAME.len() * TAIL_REPLACED_SAMPLES;
const COPY_CHUNK: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZilemVariant {
    V1,
    Tail,
}

#[derive(Debug, Clone)]
pub struct ZilemSourceInfo {
    pub path: PathBuf,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub audio_samples: usize,
    pub audio_chunks: usize,
    pub video_samples: usize,
    pub movie_timescale: u32,
    pub audio_timescale: u32,
    pub track_ids: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct ZilemStats {
    pub source_size: u64,
    pub output_size: u64,
    pub moov_size: usize,
    pub video_samples: usize,
    pub audio_samples_before: usize,
    pub audio_samples_after: usize,
    pub audio_chunks_before: usize,
    pub audio_chunks_after: usize,
    pub new_track_id: Option<u32>,
    pub movie_duration: u64,
    pub tag: String,
    pub trailer: Vec<u8>,
}

fn is_container_type(typ: &[u8; 4]) -> bool {
    matches!(
        typ,
        b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"udta" | b"ilst" | b"\xa9too"
    )
}

fn read_header(buf: &[u8], start: usize, end: usize) -> Result<(usize, [u8; 4], usize)> {
    if start + 8 > end || end > buf.len() {
        return Err(X1tError::FileOrPatch("truncated MP4 box header".into()));
    }
    let s32 = read_u32(buf, start)?;
    let typ = [
        buf[start + 4],
        buf[start + 5],
        buf[start + 6],
        buf[start + 7],
    ];
    let (hdr, size) = if s32 == 1 {
        if start + 16 > end {
            return Err(X1tError::FileOrPatch(
                "truncated 64-bit MP4 box header".into(),
            ));
        }
        let s64 = read_u64(buf, start + 8)?;
        let s = usize::try_from(s64)
            .map_err(|_| X1tError::FileOrPatch("MP4 box exceeds address space".into()))?;
        (16usize, s)
    } else if s32 == 0 {
        (8usize, end - start)
    } else {
        (8usize, s32 as usize)
    };
    if size < hdr || start + size > end {
        return Err(X1tError::FileOrPatch(format!(
            "invalid MP4 box '{}' at offset {start}",
            String::from_utf8_lossy(&typ)
        )));
    }
    Ok((size, typ, hdr))
}

fn parse_children(data: &[u8], start: usize, end: usize) -> Result<Vec<Atom>> {
    let mut children = Vec::new();
    let mut pos = start;
    while pos + 8 <= end {
        let (size, typ, hdr) = read_header(data, pos, end)?;
        let payload = &data[pos + hdr..pos + size];
        if &typ == b"meta" {
            let prefix = payload.get(..4).unwrap_or(payload).to_vec();
            let sub = if payload.len() >= 4 {
                parse_children(payload, 4, payload.len())?
            } else {
                Vec::new()
            };
            children.push(Atom {
                typ,
                header_size: hdr as u8,
                prefix,
                payload: Vec::new(),
                children: Some(sub),
            });
        } else if is_container_type(&typ) {
            children.push(Atom {
                typ,
                header_size: hdr as u8,
                prefix: Vec::new(),
                payload: Vec::new(),
                children: Some(parse_children(payload, 0, payload.len())?),
            });
        } else {
            children.push(Atom {
                typ,
                header_size: hdr as u8,
                prefix: Vec::new(),
                payload: payload.to_vec(),
                children: None,
            });
        }
        pos += size;
    }
    Ok(children)
}

fn parse_tree(data: &[u8]) -> Result<Atom> {
    if data.len() < 8 {
        return Err(X1tError::FileOrPatch("moov box is truncated".into()));
    }
    let (size, typ, hdr) = read_header(data, 0, data.len())?;
    let payload = &data[hdr..size];
    if &typ == b"meta" {
        let prefix = payload.get(..4).unwrap_or(payload).to_vec();
        let sub = if payload.len() >= 4 {
            parse_children(payload, 4, payload.len())?
        } else {
            Vec::new()
        };
        return Ok(Atom {
            typ,
            header_size: hdr as u8,
            prefix,
            payload: Vec::new(),
            children: Some(sub),
        });
    }
    if is_container_type(&typ) {
        return Ok(Atom {
            typ,
            header_size: hdr as u8,
            prefix: Vec::new(),
            payload: Vec::new(),
            children: Some(parse_children(payload, 0, payload.len())?),
        });
    }
    Ok(Atom::leaf(typ, payload.to_vec()))
}

struct TopBox {
    offset: u64,
    size: u64,
    header_size: u64,
    typ: [u8; 4],
}

struct Structure {
    size: u64,
    top: Vec<TopBox>,
    moov_offset: u64,
    moov_size: u64,
    moov: Atom,
}

fn read_top_boxes(f: &mut File, total_size: u64) -> Result<Vec<TopBox>> {
    let mut pos = 0u64;
    let mut top = Vec::new();
    let mut hdr8 = [0u8; 8];
    while pos + 8 <= total_size {
        f.seek(SeekFrom::Start(pos))?;
        f.read_exact(&mut hdr8)?;
        let s32 = u32::from_be_bytes([hdr8[0], hdr8[1], hdr8[2], hdr8[3]]);
        let typ = [hdr8[4], hdr8[5], hdr8[6], hdr8[7]];
        let (hdr, size) = if s32 == 1 {
            if pos + 16 > total_size {
                return Err(X1tError::FileOrPatch(
                    "truncated 64-bit MP4 box header".into(),
                ));
            }
            let mut hdr16 = [0u8; 8];
            f.read_exact(&mut hdr16)?;
            (16u64, u64::from_be_bytes(hdr16))
        } else if s32 == 0 {
            (8u64, total_size - pos)
        } else {
            (8u64, u64::from(s32))
        };
        if size < hdr || pos.saturating_add(size) > total_size {
            return Err(X1tError::FileOrPatch(format!(
                "invalid MP4 box '{}' at offset {pos}",
                String::from_utf8_lossy(&typ)
            )));
        }
        top.push(TopBox {
            offset: pos,
            size,
            header_size: hdr,
            typ,
        });
        pos += size;
    }
    Ok(top)
}

fn read_structure(path: &Path) -> Result<Structure> {
    let mut f =
        File::open(path).map_err(|e| X1tError::FileOrPatch(format!("cannot read source: {e}")))?;
    let size = f
        .metadata()
        .map_err(|e| X1tError::FileOrPatch(format!("cannot read source: {e}")))?
        .len();
    if size < 8 {
        return Err(X1tError::FileOrPatch(
            "source is too small to be an MP4 file".into(),
        ));
    }
    let top = read_top_boxes(&mut f, size)?;
    let moovs: Vec<&TopBox> = top.iter().filter(|b| &b.typ == b"moov").collect();
    if moovs.is_empty() {
        return Err(X1tError::FileOrPatch(
            "no moov box found; this is not a non-fragmented MP4".into(),
        ));
    }
    if moovs.len() > 1 {
        return Err(X1tError::FileOrPatch(
            "multiple moov boxes are not supported".into(),
        ));
    }
    if top.iter().any(|b| &b.typ == b"moof") {
        return Err(X1tError::FileOrPatch(
            "fragmented MP4 is not supported; remux it to a regular MP4 first".into(),
        ));
    }
    if !top.iter().any(|b| &b.typ == b"mdat") {
        return Err(X1tError::FileOrPatch(
            "no mdat box found; the MP4 has no media data".into(),
        ));
    }
    let moov_offset = moovs[0].offset;
    let moov_size = moovs[0].size;
    let moov_len = usize::try_from(moov_size)
        .map_err(|_| X1tError::FileOrPatch("moov box exceeds platform address space".into()))?;
    let mut moov_bytes = vec![0u8; moov_len];
    f.seek(SeekFrom::Start(moov_offset))?;
    f.read_exact(&mut moov_bytes)?;

    Ok(Structure {
        size,
        top,
        moov_offset,
        moov_size,
        moov: parse_tree(&moov_bytes)?,
    })
}

fn handler_type(trak: &Atom) -> Result<[u8; 4]> {
    let hdlr = trak.require(b"mdia")?.require(b"hdlr")?;
    if hdlr.payload.len() < 12 {
        return Err(X1tError::FileOrPatch("malformed hdlr box".into()));
    }
    Ok([
        hdlr.payload[8],
        hdlr.payload[9],
        hdlr.payload[10],
        hdlr.payload[11],
    ])
}

struct StsdEntry {
    typ: [u8; 4],
    body: Vec<u8>,
}

impl StsdEntry {
    fn raw(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.body.len());
        out.extend_from_slice(&((8 + self.body.len()) as u32).to_be_bytes());
        out.extend_from_slice(&self.typ);
        out.extend_from_slice(&self.body);
        out
    }
}

fn stsd_entries(stsd: &Atom) -> Result<Vec<StsdEntry>> {
    if stsd.payload.len() < 8 {
        return Err(X1tError::FileOrPatch("malformed stsd box".into()));
    }
    let count = read_u32(&stsd.payload, 4)? as usize;
    let mut entries = Vec::with_capacity(count);
    let mut pos = 8usize;
    for _ in 0..count {
        if pos + 8 > stsd.payload.len() {
            return Err(X1tError::FileOrPatch(
                "stsd entry table is truncated".into(),
            ));
        }
        let size = read_u32(&stsd.payload, pos)? as usize;
        let typ = [
            stsd.payload[pos + 4],
            stsd.payload[pos + 5],
            stsd.payload[pos + 6],
            stsd.payload[pos + 7],
        ];
        if size < 8 || pos + size > stsd.payload.len() {
            return Err(X1tError::FileOrPatch("invalid stsd sample entry".into()));
        }
        entries.push(StsdEntry {
            typ,
            body: stsd.payload[pos + 8..pos + size].to_vec(),
        });
        pos += size;
    }
    Ok(entries)
}

fn find_child_box(body: &[u8], start: usize, typ: &[u8; 4]) -> Option<(usize, usize)> {
    let mut pos = start;
    while pos + 8 <= body.len() {
        let Ok((size, found_typ, _)) = read_header(body, pos, body.len()) else {
            break;
        };
        if &found_typ == typ {
            return Some((pos, size));
        }
        pos += size;
    }
    None
}

fn read_descriptor(data: &[u8], mut pos: usize) -> Result<(u8, Vec<u8>, usize)> {
    if pos >= data.len() {
        return Err(X1tError::FileOrPatch("truncated ESDS descriptor".into()));
    }
    let tag = data[pos];
    pos += 1;
    let mut length = 0usize;
    for _ in 0..4 {
        if pos >= data.len() {
            return Err(X1tError::FileOrPatch(
                "truncated ESDS descriptor length".into(),
            ));
        }
        let byte = data[pos];
        pos += 1;
        length = (length << 7) | usize::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            let end = pos
                .checked_add(length)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| X1tError::FileOrPatch("truncated ESDS descriptor payload".into()))?;
            return Ok((tag, data[pos..end].to_vec(), end));
        }
    }
    Err(X1tError::FileOrPatch(
        "unsupported ESDS descriptor length encoding".into(),
    ))
}

fn encode_descriptor(tag: u8, payload: &[u8]) -> Result<Vec<u8>> {
    let len = payload.len();
    if len > 0x0FFF_FFFF {
        return Err(X1tError::FileOrPatch("ESDS descriptor is too large".into()));
    }
    let mut out = Vec::with_capacity(5 + len);
    out.push(tag);
    out.push((0x80 | ((len >> 21) & 0x7F)) as u8);
    out.push((0x80 | ((len >> 14) & 0x7F)) as u8);
    out.push((0x80 | ((len >> 7) & 0x7F)) as u8);
    out.push((len & 0x7F) as u8);
    out.extend_from_slice(payload);
    Ok(out)
}

fn is_aac_lc_48k_stereo(asc: &[u8]) -> bool {
    if asc.len() < 2 {
        return false;
    }
    let value = (u16::from(asc[0]) << 8) | u16::from(asc[1]);
    let aot = value >> 11;
    let freq_idx = (value >> 7) & 0x0F;
    let ch_cfg = (value >> 3) & 0x0F;
    aot == 2 && freq_idx == 3 && ch_cfg == 2
}

fn esds_audio_specific_config(entry: &StsdEntry) -> Result<Vec<u8>> {
    let (offset, size) = find_child_box(&entry.body, 28, b"esds")
        .ok_or_else(|| X1tError::FileOrPatch("AAC sample entry has no esds box".into()))?;
    let esds = &entry.body[offset..offset + size];
    if esds.len() < 12 || &esds[4..8] != b"esds" {
        return Err(X1tError::FileOrPatch("malformed esds box".into()));
    }
    let descriptors = &esds[12..];
    let (tag3, payload3, _) = read_descriptor(descriptors, 0)?;
    if tag3 != 3 || payload3.len() < 3 {
        return Err(X1tError::FileOrPatch(
            "unsupported ESDS layout (missing ES_Descriptor)".into(),
        ));
    }
    let (tag4, payload4, _) = read_descriptor(&payload3, 3)?;
    if tag4 != 4 || payload4.len() < 13 {
        return Err(X1tError::FileOrPatch(
            "unsupported ESDS layout (missing DecoderConfigDescriptor)".into(),
        ));
    }
    let (tag5, asc, _) = read_descriptor(&payload4, 13)?;
    if tag5 != 5 {
        return Err(X1tError::FileOrPatch(
            "unsupported ESDS layout (missing DecSpecificInfo)".into(),
        ));
    }
    Ok(asc)
}

fn alternate_entry(entry: &StsdEntry) -> Result<StsdEntry> {
    let (offset, size) = find_child_box(&entry.body, 28, b"esds")
        .ok_or_else(|| X1tError::FileOrPatch("AAC sample entry has no esds box".into()))?;
    let esds = &entry.body[offset..offset + size];
    if esds.len() < 12 || &esds[4..8] != b"esds" {
        return Err(X1tError::FileOrPatch("malformed esds box".into()));
    }
    let descriptors = &esds[12..];
    let (tag3, payload3, _) = read_descriptor(descriptors, 0)?;
    if tag3 != 3 || payload3.len() < 3 {
        return Err(X1tError::FileOrPatch(
            "unsupported ESDS layout (missing ES_Descriptor)".into(),
        ));
    }
    let (tag4, payload4, tag4_end) = read_descriptor(&payload3, 3)?;
    if tag4 != 4 || payload4.len() < 13 {
        return Err(X1tError::FileOrPatch(
            "unsupported ESDS layout (missing DecoderConfigDescriptor)".into(),
        ));
    }
    let (tag5, asc, _) = read_descriptor(&payload4, 13)?;
    if tag5 != 5 {
        return Err(X1tError::FileOrPatch(
            "unsupported ESDS layout (missing DecSpecificInfo)".into(),
        ));
    }
    if !is_aac_lc_48k_stereo(&asc) {
        return Err(X1tError::FileOrPatch(
            "X1T Zilem requires AAC-LC 48 kHz stereo audio".into(),
        ));
    }

    let tail = &payload3[tag4_end..];
    let mut new_decoder_payload = payload4[..13].to_vec();
    new_decoder_payload.extend_from_slice(&encode_descriptor(5, &NEW_TRACK_DESCRIPTION)?);
    let mut new_es_payload = payload3[..3].to_vec();
    new_es_payload.extend_from_slice(&encode_descriptor(4, &new_decoder_payload)?);
    new_es_payload.extend_from_slice(tail);
    let new_descriptors = encode_descriptor(3, &new_es_payload)?;

    let mut new_esds = Vec::with_capacity(12 + new_descriptors.len());
    new_esds.extend_from_slice(&((12 + new_descriptors.len()) as u32).to_be_bytes());
    new_esds.extend_from_slice(b"esds");
    new_esds.extend_from_slice(&[0u8; 4]);
    new_esds.extend_from_slice(&new_descriptors);

    let mut new_body = Vec::with_capacity(entry.body.len() - size + new_esds.len());
    new_body.extend_from_slice(&entry.body[..offset]);
    new_body.extend_from_slice(&new_esds);
    new_body.extend_from_slice(&entry.body[offset + size..]);
    Ok(StsdEntry {
        typ: entry.typ,
        body: new_body,
    })
}

fn tkhd_duration(trak: &Atom) -> Result<u64> {
    let tkhd = trak.require(b"tkhd")?;
    let ver = *tkhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed tkhd".into()))?;
    match ver {
        0 => Ok(u64::from(read_u32(&tkhd.payload, 20)?)),
        1 => read_u64(&tkhd.payload, 28),
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported tkhd version {ver}"
        ))),
    }
}

fn tkhd_track_id(trak: &Atom) -> Result<u32> {
    let tkhd = trak.require(b"tkhd")?;
    let ver = *tkhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed tkhd".into()))?;
    match ver {
        0 => read_u32(&tkhd.payload, 12),
        1 => read_u32(&tkhd.payload, 20),
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported tkhd version {ver}"
        ))),
    }
}

fn patch_tkhd(tkhd: &mut Atom, track_id: u32, duration: u64) -> Result<()> {
    let ver = *tkhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed tkhd".into()))?;
    match ver {
        0 => {
            write_u32(&mut tkhd.payload, 12, track_id)?;
            write_u32(
                &mut tkhd.payload,
                20,
                duration.min(u64::from(u32::MAX)) as u32,
            )?;
            Ok(())
        }
        1 => {
            write_u32(&mut tkhd.payload, 20, track_id)?;
            write_u64(&mut tkhd.payload, 28, duration)?;
            Ok(())
        }
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported tkhd version {ver}"
        ))),
    }
}

fn mdhd_timing(mdhd: &Atom) -> Result<(u32, u64)> {
    let ver = *mdhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed mdhd".into()))?;
    match ver {
        0 => Ok((
            read_u32(&mdhd.payload, 12)?,
            u64::from(read_u32(&mdhd.payload, 16)?),
        )),
        1 => Ok((read_u32(&mdhd.payload, 20)?, read_u64(&mdhd.payload, 24)?)),
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported mdhd version {ver}"
        ))),
    }
}

fn patch_mdhd(mdhd: &mut Atom, duration: u64) -> Result<()> {
    let ver = *mdhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed mdhd".into()))?;
    match ver {
        0 => write_u32(
            &mut mdhd.payload,
            16,
            duration.min(u64::from(u32::MAX)) as u32,
        ),
        1 => write_u64(&mut mdhd.payload, 24, duration),
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported mdhd version {ver}"
        ))),
    }
}

fn patch_elst(elst: &mut Atom, duration: u64) -> Result<()> {
    let ver = *elst
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed elst".into()))?;
    match ver {
        0 => write_u32(
            &mut elst.payload,
            8,
            duration.min(u64::from(u32::MAX)) as u32,
        ),
        1 => write_u64(&mut elst.payload, 8, duration),
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported elst version {ver}"
        ))),
    }
}

fn mvhd_info(mvhd: &Atom) -> Result<(u32, u64, u32)> {
    let ver = *mvhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed mvhd".into()))?;
    match ver {
        0 => Ok((
            read_u32(&mvhd.payload, 12)?,
            u64::from(read_u32(&mvhd.payload, 16)?),
            read_u32(&mvhd.payload, 96)?,
        )),
        1 => Ok((
            read_u32(&mvhd.payload, 20)?,
            read_u64(&mvhd.payload, 24)?,
            read_u32(&mvhd.payload, 108)?,
        )),
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported mvhd version {ver}"
        ))),
    }
}

fn is_indeterminate_movie_duration(mvhd: &Atom, duration: u64) -> bool {
    match mvhd.payload.first().copied() {
        Some(0) => duration == u64::from(u32::MAX),
        Some(1) => duration == u64::MAX,
        _ => false,
    }
}

fn patch_mvhd(mvhd: &mut Atom, duration: u64, next_track_id: u32) -> Result<()> {
    let ver = *mvhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed mvhd".into()))?;
    match ver {
        0 => {
            write_u32(
                &mut mvhd.payload,
                16,
                duration.min(u64::from(u32::MAX)) as u32,
            )?;
            write_u32(&mut mvhd.payload, 96, next_track_id)?;
            Ok(())
        }
        1 => {
            write_u64(&mut mvhd.payload, 24, duration)?;
            write_u32(&mut mvhd.payload, 108, next_track_id)?;
            Ok(())
        }
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported mvhd version {ver}"
        ))),
    }
}

fn audio_sample_entry(trak: &Atom) -> Result<StsdEntry> {
    let stsd = trak
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?
        .require(b"stsd")?;
    let mut entries = stsd_entries(stsd)?;
    if entries.len() != 1 {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Zilem needs a single AAC audio sample description; found {}",
            entries.len()
        )));
    }
    Ok(entries.remove(0))
}

fn validate_source(structure: &Structure, path: &Path) -> Result<ZilemSourceInfo> {
    let moov = &structure.moov;
    if moov.find(b"mvex").is_some() {
        return Err(X1tError::FileOrPatch(
            "fragmented MP4 is not supported; remux it to a regular MP4 first".into(),
        ));
    }
    let mvhd = moov.require(b"mvhd")?;
    let traks: Vec<&Atom> = moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|c| &c.typ == b"trak")
        .collect();
    let mut video_traks = Vec::new();
    let mut audio_traks = Vec::new();
    for trak in &traks {
        let ht = handler_type(trak)?;
        if &ht == b"vide" {
            video_traks.push(*trak);
        } else if &ht == b"soun" {
            audio_traks.push(*trak);
        }
    }
    if video_traks.is_empty() {
        return Err(X1tError::FileOrPatch("no video track found".into()));
    }
    if video_traks.len() > 1 {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Zilem supports one video track; found {}",
            video_traks.len()
        )));
    }
    if audio_traks.is_empty() {
        return Err(X1tError::FileOrPatch(
            "no audio track found; X1T Zilem needs one AAC-LC 48 kHz stereo track".into(),
        ));
    }
    if audio_traks.len() > 1 {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Zilem supports one audio track; found {}",
            audio_traks.len()
        )));
    }

    let video = video_traks[0];
    let audio = audio_traks[0];
    let video_stsd = video
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?
        .require(b"stsd")?;
    let video_entries = stsd_entries(video_stsd)?;
    if video_entries.is_empty() {
        return Err(X1tError::FileOrPatch(
            "video track has no sample description".into(),
        ));
    }
    let video_codec = match &video_entries[0].typ {
        b"avc1" | b"avc3" => "h264",
        b"hvc1" | b"hev1" => "hevc",
        b"av01" => "av1",
        b"vp09" => "vp9",
        b"mp4v" => "mpeg4",
        _ => "unknown",
    };
    if !matches!(video_codec, "h264" | "hevc" | "av1") {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Zilem requires an H.264, H.265 (HEVC), or AV1 video track; found '{}' (convert other codecs first)",
            String::from_utf8_lossy(&video_entries[0].typ)
        )));
    }

    let entry = audio_sample_entry(audio)?;
    if &entry.typ != b"mp4a" {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Zilem requires AAC audio; found '{}'",
            String::from_utf8_lossy(&entry.typ)
        )));
    }
    if entry.body.len() < 28 {
        return Err(X1tError::FileOrPatch("malformed AAC sample entry".into()));
    }
    let channels = u32::from(read_u16(&entry.body, 16)?);
    let sample_rate = read_u32(&entry.body, 24)? >> 16;
    if channels != 2 || sample_rate != 48000 {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Zilem requires AAC-LC 48 kHz stereo audio; found {sample_rate} Hz, {channels} channel(s)"
        )));
    }
    let asc = esds_audio_specific_config(&entry)?;
    if !is_aac_lc_48k_stereo(&asc) {
        return Err(X1tError::FileOrPatch(
            "X1T Zilem requires AAC-LC 48 kHz stereo audio".into(),
        ));
    }

    let stbl = audio.require(b"mdia")?.require(b"minf")?.require(b"stbl")?;
    let stsz = stbl.require(b"stsz")?;
    let sample_size = read_u32(&stsz.payload, 4)?;
    let sample_count = read_u32(&stsz.payload, 8)? as usize;
    if sample_size != 0 {
        return Err(X1tError::FileOrPatch(
            "fixed-size audio sample tables are not supported by X1T Zilem".into(),
        ));
    }
    if sample_count < 1 {
        return Err(X1tError::FileOrPatch("audio track has no samples".into()));
    }
    let co_box = find_chunk_offset_box(stbl)?;
    let (chunk_count, _) = chunk_offset_entry_count(co_box)?;
    if chunk_count < 1 {
        return Err(X1tError::FileOrPatch("audio track has no chunks".into()));
    }

    let (movie_timescale, _, _) = mvhd_info(mvhd)?;
    let (audio_timescale, audio_duration) = mdhd_timing(audio.require(b"mdia")?.require(b"mdhd")?)?;
    if audio_timescale == 0 || audio_duration == 0 {
        return Err(X1tError::FileOrPatch(
            "audio track has an invalid timescale or duration".into(),
        ));
    }

    let video_stbl = video.require(b"mdia")?.require(b"minf")?.require(b"stbl")?;
    let video_stsz = video_stbl.require(b"stsz")?;
    let video_sample_size = read_u32(&video_stsz.payload, 4)?;
    let video_samples = read_u32(&video_stsz.payload, 8)? as usize;
    if video_sample_size != 0 || video_samples < 1 {
        return Err(X1tError::FileOrPatch(
            "video track has an unsupported sample table".into(),
        ));
    }

    let mut track_ids = Vec::with_capacity(traks.len());
    for t in traks {
        track_ids.push(tkhd_track_id(t)?);
    }

    Ok(ZilemSourceInfo {
        path: path.to_path_buf(),
        video_codec: video_codec.into(),
        audio_codec: "aac".into(),
        audio_sample_rate: sample_rate,
        audio_channels: channels,
        audio_samples: sample_count,
        audio_chunks: chunk_count,
        video_samples,
        movie_timescale,
        audio_timescale,
        track_ids,
    })
}

fn build_tag_metadata(text: &str) -> Atom {
    let mut hdlr_data = vec![0u8; 25];
    hdlr_data[8..12].copy_from_slice(b"mdir");
    let hdlr = Atom::leaf(*b"hdlr", hdlr_data);

    let mut data_payload = Vec::with_capacity(8 + text.len() + 1);
    data_payload.extend_from_slice(&1u32.to_be_bytes());
    data_payload.extend_from_slice(&0u32.to_be_bytes());
    data_payload.extend_from_slice(text.as_bytes());
    data_payload.push(0);
    let data = Atom::leaf(*b"data", data_payload);
    let too = Atom::container(*b"\xa9too", vec![data]);
    let ilst = Atom::container(*b"ilst", vec![too]);
    let meta = Atom {
        typ: *b"meta",
        header_size: 8,
        prefix: vec![0, 0, 0, 0],
        payload: Vec::new(),
        children: Some(vec![hdlr, ilst]),
    };
    Atom::container(*b"udta", vec![meta])
}

fn apply_video_tag(trak: &mut Atom, text: &str) {
    let tag_udta = build_tag_metadata(text);
    let kids = trak.children.get_or_insert_with(Vec::new);
    let Some(udta) = kids.iter_mut().find(|c| &c.typ == b"udta") else {
        kids.push(tag_udta);
        return;
    };
    let Some(tag_meta) = tag_udta.find(b"meta").cloned() else {
        return;
    };
    let ukids = udta.children.get_or_insert_with(Vec::new);
    let Some(meta) = ukids.iter_mut().find(|c| &c.typ == b"meta") else {
        ukids.push(tag_meta);
        return;
    };
    let Some(tag_ilst) = tag_meta.find(b"ilst").cloned() else {
        return;
    };
    let mkids = meta.children.get_or_insert_with(Vec::new);
    let Some(ilst) = mkids.iter_mut().find(|c| &c.typ == b"ilst") else {
        mkids.push(tag_ilst);
        return;
    };
    let Some(new_too) = tag_ilst.find(b"\xa9too").cloned() else {
        return;
    };
    let ikids = ilst.children.get_or_insert_with(Vec::new);
    if let Some(slot) = ikids.iter_mut().find(|c| &c.typ == b"\xa9too") {
        *slot = new_too;
    } else {
        ikids.push(new_too);
    }
}

fn rebuild_stts_v1(stbl: &mut Atom) -> Result<()> {
    let stts = stbl.require_mut(b"stts")?;
    let vf = stts.payload[..4].to_vec();
    let count = read_u32(&stts.payload, 4)? as usize;
    let mut entries = Vec::with_capacity(count + 1);
    let mut pos = 8usize;
    for _ in 0..count {
        if pos + 8 > stts.payload.len() {
            return Err(X1tError::FileOrPatch("stts table is truncated".into()));
        }
        entries.push((
            read_u32(&stts.payload, pos)?,
            read_u32(&stts.payload, pos + 4)?,
        ));
        pos += 8;
    }
    let Some(last) = entries.last_mut() else {
        return Err(X1tError::FileOrPatch("audio stts table is empty".into()));
    };
    if last.1 == AUDIO_FRAME_SAMPLES as u32 {
        last.0 += APPENDED_SAMPLES as u32;
    } else {
        entries.push((APPENDED_SAMPLES as u32, AUDIO_FRAME_SAMPLES as u32));
    }
    let mut body = Vec::with_capacity(8 + entries.len() * 8);
    body.extend_from_slice(&vf);
    body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for (sc, d) in entries {
        body.extend_from_slice(&sc.to_be_bytes());
        body.extend_from_slice(&d.to_be_bytes());
    }
    stts.payload = body;
    Ok(())
}

fn rebuild_stsc_v1(stbl: &mut Atom, chunk_count: u32, clone: bool) -> Result<()> {
    let stsc = stbl.require_mut(b"stsc")?;
    let vf = stsc.payload[..4].to_vec();
    let count = read_u32(&stsc.payload, 4)? as usize;
    let mut entries = Vec::with_capacity(count + 2);
    let mut pos = 8usize;
    for _ in 0..count {
        if pos + 12 > stsc.payload.len() {
            return Err(X1tError::FileOrPatch("stsc table is truncated".into()));
        }
        entries.push((
            read_u32(&stsc.payload, pos)?,
            read_u32(&stsc.payload, pos + 4)?,
            read_u32(&stsc.payload, pos + 8)?,
        ));
        pos += 12;
    }
    entries.push((chunk_count + 1, APPENDED_CHUNK_SIZES.0, 1));
    entries.push((
        chunk_count + 2,
        APPENDED_CHUNK_SIZES.1,
        if clone { 1 } else { 2 },
    ));
    let mut body = Vec::with_capacity(8 + entries.len() * 12);
    body.extend_from_slice(&vf);
    body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for (fc, spc, didx) in entries {
        body.extend_from_slice(&fc.to_be_bytes());
        body.extend_from_slice(&spc.to_be_bytes());
        body.extend_from_slice(&didx.to_be_bytes());
    }
    stsc.payload = body;
    Ok(())
}

fn rebuild_stsz_v1(stbl: &mut Atom) -> Result<()> {
    let stsz = stbl.require_mut(b"stsz")?;
    let vf = stsz.payload[..4].to_vec();
    let sample_size = read_u32(&stsz.payload, 4)?;
    let count = read_u32(&stsz.payload, 8)? as usize;
    if sample_size != 0 {
        return Err(X1tError::FileOrPatch(
            "fixed-size audio sample tables are not supported by X1T Zilem".into(),
        ));
    }
    if stsz.payload.len() < 12 + count * 4 {
        return Err(X1tError::FileOrPatch("stsz table is truncated".into()));
    }
    let mut body = Vec::with_capacity(12 + (count + APPENDED_SAMPLES) * 4);
    body.extend_from_slice(&vf);
    body.extend_from_slice(&sample_size.to_be_bytes());
    body.extend_from_slice(&((count + APPENDED_SAMPLES) as u32).to_be_bytes());
    body.extend_from_slice(&stsz.payload[12..12 + count * 4]);
    let frame_len_bytes = (SILENCE_FRAME.len() as u32).to_be_bytes();
    for _ in 0..APPENDED_SAMPLES {
        body.extend_from_slice(&frame_len_bytes);
    }
    stsz.payload = body;
    Ok(())
}

fn find_chunk_offset_box(stbl: &Atom) -> Result<&Atom> {
    stbl.find(b"stco")
        .or_else(|| stbl.find(b"co64"))
        .ok_or_else(|| X1tError::FileOrPatch("missing 'stco' or 'co64' box inside 'stbl'".into()))
}

fn find_chunk_offset_box_mut(stbl: &mut Atom) -> Result<&mut Atom> {
    stbl.children
        .as_mut()
        .and_then(|kids| {
            kids.iter_mut()
                .find(|c| &c.typ == b"stco" || &c.typ == b"co64")
        })
        .ok_or_else(|| X1tError::FileOrPatch("missing 'stco' or 'co64' box inside 'stbl'".into()))
}

fn chunk_offset_entry_count(box_atom: &Atom) -> Result<(usize, bool)> {
    if box_atom.payload.len() < 8 {
        return Err(X1tError::FileOrPatch(format!(
            "{} table is truncated",
            String::from_utf8_lossy(&box_atom.typ)
        )));
    }
    let is_co64 = &box_atom.typ == b"co64";
    let entry_size = if is_co64 { 8usize } else { 4usize };
    let count = read_u32(&box_atom.payload, 4)? as usize;
    let needed = count.checked_mul(entry_size).and_then(|n| n.checked_add(8));
    if needed.is_none_or(|n| box_atom.payload.len() < n) {
        return Err(X1tError::FileOrPatch(if is_co64 {
            "co64 table is truncated".into()
        } else {
            "stco table is truncated".into()
        }));
    }
    Ok((count, is_co64))
}

fn rewrite_chunk_offsets(stbl: &mut Atom, keep_count: usize, appended: &[u64]) -> Result<()> {
    let box_atom = find_chunk_offset_box_mut(stbl)?;
    let (count, was_co64) = chunk_offset_entry_count(box_atom)?;
    if keep_count > count {
        return Err(X1tError::FileOrPatch(if was_co64 {
            "co64 table is truncated".into()
        } else {
            "stco table is truncated".into()
        }));
    }
    let use_co64 = was_co64 || appended.iter().any(|&o| o > u64::from(u32::MAX));
    let total = keep_count
        .checked_add(appended.len())
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| X1tError::FileOrPatch("chunk offset entry count overflow".into()))?;
    let entry_size = if use_co64 { 8usize } else { 4usize };
    let mut body = Vec::with_capacity(8 + (keep_count + appended.len()) * entry_size);
    body.extend_from_slice(&box_atom.payload[..4]);
    body.extend_from_slice(&total.to_be_bytes());
    if !use_co64 {
        body.extend_from_slice(&box_atom.payload[8..8 + keep_count * 4]);
        for &off in appended {
            body.extend_from_slice(&(off as u32).to_be_bytes());
        }
    } else if was_co64 {
        body.extend_from_slice(&box_atom.payload[8..8 + keep_count * 8]);
        for &off in appended {
            body.extend_from_slice(&off.to_be_bytes());
        }
    } else {
        box_atom.typ = *b"co64";
        for i in 0..keep_count {
            let off = u64::from(read_u32(&box_atom.payload, 8 + i * 4)?);
            body.extend_from_slice(&off.to_be_bytes());
        }
        for &off in appended {
            body.extend_from_slice(&off.to_be_bytes());
        }
    }
    box_atom.payload = body;
    Ok(())
}

fn rebuild_stco_v1(stbl: &mut Atom, new_offsets: (u64, u64)) -> Result<()> {
    let (count, _) = chunk_offset_entry_count(find_chunk_offset_box(stbl)?)?;
    rewrite_chunk_offsets(stbl, count, &[new_offsets.0, new_offsets.1])
}

fn make_roll_sgpd() -> Atom {
    let mut data = Vec::with_capacity(18);
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(b"roll");
    data.extend_from_slice(&2u32.to_be_bytes());
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&[0xff, 0xff]);
    Atom::leaf(*b"sgpd", data)
}

fn make_roll_sbgp(sample_count: u32) -> Atom {
    let mut data = Vec::with_capacity(28);
    data.extend_from_slice(&0u32.to_be_bytes());
    data.extend_from_slice(b"roll");
    data.extend_from_slice(&2u32.to_be_bytes());
    data.extend_from_slice(&sample_count.to_be_bytes());
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&(APPENDED_SAMPLES as u32).to_be_bytes());
    data.extend_from_slice(&0u32.to_be_bytes());
    Atom::leaf(*b"sbgp", data)
}

fn rebuild_audio_groups(stbl: &mut Atom, sample_count: u32) {
    let kids = stbl.children.get_or_insert_with(Vec::new);
    let has_sgpd = kids
        .iter()
        .any(|c| &c.typ == b"sgpd" && c.payload.len() >= 8 && &c.payload[4..8] == b"roll");
    if !has_sgpd {
        kids.push(make_roll_sgpd());
    }
    let sbgp_atom = make_roll_sbgp(sample_count);
    if let Some(existing) = kids
        .iter_mut()
        .find(|c| &c.typ == b"sbgp" && c.payload.len() >= 8 && &c.payload[4..8] == b"roll")
    {
        existing.payload = sbgp_atom.payload;
    } else {
        kids.push(sbgp_atom);
    }
}

fn rebuild_audio_track_v1(
    source: &Atom,
    track_id: u32,
    track_duration: u64,
    media_duration: u64,
    chunk_count: u32,
    new_offsets: (u64, u64),
    clone: bool,
) -> Result<Atom> {
    let mut trak = source.clone();
    patch_tkhd(trak.require_mut(b"tkhd")?, track_id, track_duration)?;
    if let Some(edts) = trak.find_mut(b"edts") {
        if let Some(elst) = edts.find_mut(b"elst") {
            patch_elst(elst, track_duration)?;
        }
    }
    let mdia = trak.require_mut(b"mdia")?;
    patch_mdhd(mdia.require_mut(b"mdhd")?, media_duration)?;
    let entry = audio_sample_entry(source)?;
    let stbl = mdia.require_mut(b"minf")?.require_mut(b"stbl")?;
    let stsd = stbl.require_mut(b"stsd")?;
    if clone {
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&entry.raw());
        stsd.payload = p;
    } else {
        let alt = alternate_entry(&entry)?;
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&2u32.to_be_bytes());
        p.extend_from_slice(&entry.raw());
        p.extend_from_slice(&alt.raw());
        stsd.payload = p;
    }
    rebuild_stts_v1(stbl)?;
    rebuild_stsc_v1(stbl, chunk_count, clone)?;
    rebuild_stsz_v1(stbl)?;
    rebuild_stco_v1(stbl, new_offsets)?;
    let stsz = stbl.require(b"stsz")?;
    let total_samples = read_u32(&stsz.payload, 8)?;
    rebuild_audio_groups(stbl, total_samples.saturating_sub(APPENDED_SAMPLES as u32));
    Ok(trak)
}

fn stsc_runs(stbl: &Atom) -> Result<Vec<(u32, u32, u32)>> {
    let stsc = stbl.require(b"stsc")?;
    let count = read_u32(&stsc.payload, 4)? as usize;
    let mut runs = Vec::with_capacity(count);
    let mut pos = 8usize;
    for _ in 0..count {
        if pos + 12 > stsc.payload.len() {
            return Err(X1tError::FileOrPatch("stsc table is truncated".into()));
        }
        runs.push((
            read_u32(&stsc.payload, pos)?,
            read_u32(&stsc.payload, pos + 4)?,
            read_u32(&stsc.payload, pos + 8)?,
        ));
        pos += 12;
    }
    if runs.is_empty() {
        return Err(X1tError::FileOrPatch("audio stsc table is empty".into()));
    }
    Ok(runs)
}

fn chunk_widths(runs: &[(u32, u32, u32)], chunk_count: usize) -> Result<Vec<(u32, u32)>> {
    let mut widths = Vec::new();
    for (i, &(first_chunk, samples, desc)) in runs.iter().enumerate() {
        let last_chunk = if i + 1 < runs.len() {
            runs[i + 1].0 - 1
        } else {
            chunk_count as u32
        };
        if first_chunk as usize != widths.len() + 1 || last_chunk as usize > chunk_count {
            return Err(X1tError::FileOrPatch(
                "audio stsc table does not describe the chunk offsets".into(),
            ));
        }
        for _ in first_chunk..=last_chunk {
            widths.push((samples, desc));
        }
    }
    if widths.len() != chunk_count {
        return Err(X1tError::FileOrPatch(
            "audio stsc table does not cover every chunk".into(),
        ));
    }
    Ok(widths)
}

fn trim_chunk_widths(widths: &[(u32, u32)], removed: usize) -> Result<Vec<(u32, u32)>> {
    let mut trimmed = widths.to_vec();
    let mut remaining = removed as u32;
    while remaining > 0 {
        let Some(&(samples, desc)) = trimmed.last() else {
            return Err(X1tError::FileOrPatch(format!(
                "audio track has fewer than {removed} samples"
            )));
        };
        let take = samples.min(remaining);
        remaining -= take;
        if samples == take {
            trimmed.pop();
        } else if let Some(last) = trimmed.last_mut() {
            *last = (samples - take, desc);
        }
    }
    Ok(trimmed)
}

fn coalesce_chunk_widths(widths: &[(u32, u32)]) -> Result<Vec<(u32, u32, u32)>> {
    let mut runs: Vec<(u32, u32, u32)> = Vec::new();
    for (idx, &(samples, desc)) in widths.iter().enumerate() {
        if runs
            .last()
            .is_some_and(|&(_, ls, ld)| ls == samples && ld == desc)
        {
            continue;
        }
        runs.push(((idx + 1) as u32, samples, desc));
    }
    if runs.is_empty() {
        return Err(X1tError::FileOrPatch("audio track has no chunks".into()));
    }
    Ok(runs)
}

fn rebuild_audio_track_tail(source: &Atom, new_offset: u64) -> Result<(Atom, usize)> {
    let mut trak = source.clone();
    let stbl = trak
        .require_mut(b"mdia")?
        .require_mut(b"minf")?
        .require_mut(b"stbl")?;

    {
        let stsz = stbl.require_mut(b"stsz")?;
        let vf = stsz.payload[..4].to_vec();
        let sample_size = read_u32(&stsz.payload, 4)?;
        let count = read_u32(&stsz.payload, 8)? as usize;
        if count < TAIL_REPLACED_SAMPLES {
            return Err(X1tError::FileOrPatch(format!(
                "audio track has fewer than {TAIL_REPLACED_SAMPLES} samples"
            )));
        }
        let mut new_stsz = Vec::with_capacity(12 + count * 4);
        new_stsz.extend_from_slice(&vf);
        new_stsz.extend_from_slice(&sample_size.to_be_bytes());
        new_stsz.extend_from_slice(&(count as u32).to_be_bytes());
        new_stsz.extend_from_slice(&stsz.payload[12..12 + (count - TAIL_REPLACED_SAMPLES) * 4]);
        let tail_len = (TAIL_FRAME.len() as u32).to_be_bytes();
        for _ in 0..TAIL_REPLACED_SAMPLES {
            new_stsz.extend_from_slice(&tail_len);
        }
        stsz.payload = new_stsz;
    }

    let (chunk_count, _) = chunk_offset_entry_count(find_chunk_offset_box(stbl)?)?;
    let widths = chunk_widths(&stsc_runs(stbl)?, chunk_count)?;
    let desc = widths
        .last()
        .ok_or_else(|| X1tError::FileOrPatch("audio track has no chunks".into()))?
        .1;
    let mut trimmed = trim_chunk_widths(&widths, TAIL_REPLACED_SAMPLES)?;
    trimmed.push((TAIL_REPLACED_SAMPLES as u32, desc));
    let runs = coalesce_chunk_widths(&trimmed)?;

    {
        let stsc = stbl.require_mut(b"stsc")?;
        let mut body = Vec::with_capacity(8 + runs.len() * 12);
        body.extend_from_slice(&stsc.payload[..4]);
        body.extend_from_slice(&(runs.len() as u32).to_be_bytes());
        for (fc, spc, didx) in runs {
            body.extend_from_slice(&fc.to_be_bytes());
            body.extend_from_slice(&spc.to_be_bytes());
            body.extend_from_slice(&didx.to_be_bytes());
        }
        stsc.payload = body;
    }

    let kept = trimmed.len() - 1;
    rewrite_chunk_offsets(stbl, kept, &[new_offset])?;

    Ok((trak, kept + 1))
}

fn new_moov_v1(
    structure: &Structure,
    info: &ZilemSourceInfo,
    tag: &str,
    source_size: u64,
) -> Result<(Atom, u64, u32)> {
    let mut moov = structure.moov.clone();
    let mvhd = moov.require(b"mvhd")?.clone();
    let (movie_timescale, old_movie_duration, old_next_track) = mvhd_info(&mvhd)?;
    let base_movie_duration = if is_indeterminate_movie_duration(&mvhd, old_movie_duration) {
        0
    } else {
        old_movie_duration
    };

    let children = moov.children.take().unwrap_or_default();
    let mut video_opt: Option<Atom> = None;
    let mut audio_opt: Option<Atom> = None;
    for c in &children {
        if &c.typ == b"trak" {
            let ht = handler_type(c)?;
            if &ht == b"vide" && video_opt.is_none() {
                video_opt = Some(c.clone());
            } else if &ht == b"soun" && audio_opt.is_none() {
                audio_opt = Some(c.clone());
            }
        }
    }
    let mut video = video_opt.ok_or_else(|| X1tError::FileOrPatch("no video track".into()))?;
    let audio = audio_opt.ok_or_else(|| X1tError::FileOrPatch("no audio track".into()))?;
    let (_, old_media_duration) = mdhd_timing(audio.require(b"mdia")?.require(b"mdhd")?)?;
    let old_track_duration = tkhd_duration(&audio)?;

    let delta_ticks =
        (u64::from(APPENDED_SAMPLES as u32) * AUDIO_FRAME_SAMPLES * u64::from(movie_timescale)
            + u64::from(info.audio_timescale)
            - 1)
            / u64::from(info.audio_timescale);
    let new_track_duration = old_track_duration + delta_ticks;
    let new_media_duration = old_media_duration + (APPENDED_SAMPLES as u64) * AUDIO_FRAME_SAMPLES;

    let used_ids: HashSet<u32> = info.track_ids.iter().copied().collect();
    let new_track_id = if used_ids.contains(&old_next_track) {
        used_ids.iter().copied().max().unwrap_or(0) + 1
    } else {
        old_next_track
    };
    let new_next_track = old_next_track.max(new_track_id + 1);

    let payload_start = source_size + 8;
    let new_offsets = (
        payload_start,
        payload_start + u64::from(APPENDED_CHUNK_SIZES.0) * (SILENCE_FRAME.len() as u64),
    );

    let audio_id = tkhd_track_id(&audio)?;
    let new_audio = rebuild_audio_track_v1(
        &audio,
        audio_id,
        new_track_duration,
        new_media_duration,
        info.audio_chunks as u32,
        new_offsets,
        false,
    )?;
    let clone = rebuild_audio_track_v1(
        &audio,
        new_track_id,
        new_track_duration,
        new_media_duration,
        info.audio_chunks as u32,
        new_offsets,
        true,
    )?;
    apply_video_tag(&mut video, tag);

    let mut rebuilt = Vec::with_capacity(children.len() + 1);
    let mut replaced_audio = false;
    let mut replaced_video = false;
    for child in children {
        if &child.typ == b"udta" {
            continue;
        }
        if &child.typ == b"trak" {
            let ht = handler_type(&child)?;
            if &ht == b"vide" && !replaced_video {
                rebuilt.push(video.clone());
                replaced_video = true;
                continue;
            }
            if &ht == b"soun" && !replaced_audio {
                rebuilt.push(new_audio.clone());
                rebuilt.push(clone.clone());
                replaced_audio = true;
                continue;
            }
        }
        rebuilt.push(child);
    }

    let mut movie_duration = base_movie_duration;
    for trak in &rebuilt {
        if &trak.typ == b"trak" {
            let ht = handler_type(trak)?;
            if &ht == b"vide" || &ht == b"soun" {
                movie_duration = movie_duration.max(tkhd_duration(trak)?);
            }
        }
    }
    moov.children = Some(rebuilt);
    patch_mvhd(moov.require_mut(b"mvhd")?, movie_duration, new_next_track)?;
    Ok((moov, movie_duration, new_track_id))
}

fn new_moov_tail(structure: &Structure, tag: &str, source_size: u64) -> Result<(Atom, usize)> {
    let mut moov = structure.moov.clone();
    let children = moov.children.take().unwrap_or_default();
    let mut video_opt: Option<Atom> = None;
    let mut audio_opt: Option<Atom> = None;
    let mut v_cnt = 0usize;
    let mut a_cnt = 0usize;
    for c in &children {
        if &c.typ == b"trak" {
            let ht = handler_type(c)?;
            if &ht == b"vide" {
                v_cnt += 1;
                video_opt = Some(c.clone());
            } else if &ht == b"soun" {
                a_cnt += 1;
                audio_opt = Some(c.clone());
            }
        }
    }
    if v_cnt != 1 || a_cnt != 1 {
        return Err(X1tError::FileOrPatch(
            "X1T 1080p Mobile needs exactly one video and one audio track".into(),
        ));
    }
    let mut video = video_opt.ok_or_else(|| X1tError::FileOrPatch("no video track".into()))?;
    let audio = audio_opt.ok_or_else(|| X1tError::FileOrPatch("no audio track".into()))?;
    let (new_audio, chunks_after) = rebuild_audio_track_tail(&audio, source_size + 8)?;
    apply_video_tag(&mut video, tag);

    let mut rebuilt = Vec::with_capacity(children.len());
    let mut replaced_audio = false;
    let mut replaced_video = false;
    for child in children {
        if &child.typ == b"udta" {
            continue;
        }
        if &child.typ == b"trak" {
            let ht = handler_type(&child)?;
            if &ht == b"vide" && !replaced_video {
                rebuilt.push(video.clone());
                replaced_video = true;
                continue;
            }
            if &ht == b"soun" && !replaced_audio {
                rebuilt.push(new_audio.clone());
                replaced_audio = true;
                continue;
            }
        }
        rebuilt.push(child);
    }
    moov.children = Some(rebuilt);
    Ok((moov, chunks_after))
}

pub fn build_zeta_trailer(name: &str, when: Option<DateTime<Utc>>) -> Vec<u8> {
    let stamp = when.unwrap_or_else(Utc::now);
    let ms = stamp.timestamp_subsec_millis();
    let text = format!(
        "{ZETA_TRAILER_PREFIX} {}.{:03}Z {name}",
        stamp.format("%Y-%m-%dT%H:%M:%S"),
        ms
    );
    let payload = text.as_bytes();
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(b"free");
    out.extend_from_slice(payload);
    out
}

#[derive(Debug, Clone)]
pub enum ZilemEvent<'a> {
    Progress(f64),
    Log(&'a str),
}

pub fn build_zilem<FEv>(
    src: &Path,
    out: &Path,
    tag: &str,
    variant: ZilemVariant,
    trailer_name: Option<&str>,
    cancel: Option<&AtomicBool>,
    mut on_event: FEv,
) -> Result<ZilemStats>
where
    FEv: FnMut(ZilemEvent<'_>),
{
    if fs::canonicalize(src).ok() == fs::canonicalize(out).ok() {
        return Err(X1tError::FileOrPatch(
            "output path equals source; refusing to overwrite".into(),
        ));
    }
    let structure = read_structure(src)?;
    let info = validate_source(&structure, src)?;

    let (moov, chunks_after, movie_duration, new_track_id, mdat2) = match variant {
        ZilemVariant::Tail => {
            let (moov, chunks_after) = new_moov_tail(&structure, tag, structure.size)?;
            let (_, movie_dur, _) = mvhd_info(moov.require(b"mvhd")?)?;
            let mut m2 = Vec::with_capacity(TAIL_MDAT_SIZE);
            m2.extend_from_slice(&(TAIL_MDAT_SIZE as u32).to_be_bytes());
            m2.extend_from_slice(b"mdat");
            for _ in 0..TAIL_REPLACED_SAMPLES {
                m2.extend_from_slice(&TAIL_FRAME);
            }
            (moov, chunks_after, movie_dur, None, m2)
        }
        ZilemVariant::V1 => {
            let (moov, movie_dur, new_tid) = new_moov_v1(&structure, &info, tag, structure.size)?;
            let mut m2 = Vec::with_capacity(MDAT2_SIZE);
            m2.extend_from_slice(&(MDAT2_SIZE as u32).to_be_bytes());
            m2.extend_from_slice(b"mdat");
            for _ in 0..APPENDED_SAMPLES {
                m2.extend_from_slice(&SILENCE_FRAME);
            }
            (moov, info.audio_chunks + 2, movie_dur, Some(new_tid), m2)
        }
    };

    let moov_bytes = moov.to_bytes();
    let trailer = trailer_name
        .map(|n| build_zeta_trailer(n, None))
        .unwrap_or_default();
    let output_size =
        structure.size + mdat2.len() as u64 + moov_bytes.len() as u64 + trailer.len() as u64;

    let write_res = (|| -> Result<()> {
        let mut reader = File::open(src)?;
        let mut writer = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .read(true)
            .open(out)?;
        let mut buf = vec![0u8; COPY_CHUNK];
        let mut copied = 0u64;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(X1tError::Cancelled);
            }
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            copied += n as u64;
            on_event(ZilemEvent::Progress(
                (0.90 * (copied as f64 / structure.size as f64)).clamp(0.0, 1.0),
            ));
        }
        if copied != structure.size {
            return Err(X1tError::FileOrPatch(
                "source changed or was truncated while copying".into(),
            ));
        }
        writer.seek(SeekFrom::Start(structure.moov_offset + 4))?;
        writer.write_all(b"free")?;
        writer.seek(SeekFrom::End(0))?;
        writer.write_all(&mdat2)?;
        writer.write_all(&moov_bytes)?;
        if !trailer.is_empty() {
            writer.write_all(&trailer)?;
        }
        writer.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(out);
        return Err(err);
    }

    on_event(ZilemEvent::Progress(1.0));
    let suffix = if trailer.is_empty() {
        String::new()
    } else {
        format!(", trailer {} bytes", trailer.len())
    };
    match variant {
        ZilemVariant::Tail => on_event(ZilemEvent::Log(&format!(
            "[ZILEM] {} video samples copied, {TAIL_REPLACED_SAMPLES} audio tail samples replaced, tag '{tag}'{suffix}",
            info.video_samples
        ))),
        ZilemVariant::V1 => on_event(ZilemEvent::Log(&format!(
            "[ZILEM] {} video samples copied, {} -> {} audio samples, tag '{tag}'{suffix}",
            info.video_samples,
            info.audio_samples,
            info.audio_samples + APPENDED_SAMPLES
        ))),
    }

    Ok(ZilemStats {
        source_size: structure.size,
        output_size,
        moov_size: moov_bytes.len(),
        video_samples: info.video_samples,
        audio_samples_before: info.audio_samples,
        audio_samples_after: match variant {
            ZilemVariant::Tail => info.audio_samples,
            ZilemVariant::V1 => info.audio_samples + APPENDED_SAMPLES,
        },
        audio_chunks_before: info.audio_chunks,
        audio_chunks_after: chunks_after,
        new_track_id,
        movie_duration,
        tag: tag.to_string(),
        trailer,
    })
}

fn hash_file_range(f: &mut File, offset: u64, size: u64) -> Result<String> {
    f.seek(SeekFrom::Start(offset))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut remaining = size;
    while remaining > 0 {
        let take = (remaining as usize).min(buf.len());
        f.read_exact(&mut buf[..take])?;
        h.update(&buf[..take]);
        remaining -= take as u64;
    }
    Ok(h.finalize_hex())
}

fn read_exact_at(f: &mut File, offset: u64, len: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    f.seek(SeekFrom::Start(offset))?;
    f.read_exact(&mut buf)?;
    Ok(buf)
}

fn tag_text_in_video(video: &Atom) -> Option<String> {
    let too = video
        .find(b"udta")?
        .find(b"meta")?
        .find(b"ilst")?
        .find(b"\xa9too")?;
    let data = too.children.as_ref()?.first()?;
    if data.payload.len() < 8 {
        return None;
    }
    let mut raw = &data.payload[8..];
    if let Some(stripped) = raw.strip_suffix(&[0]) {
        raw = stripped;
    }
    std::str::from_utf8(raw).ok().map(str::to_string)
}

pub fn verify_zilem_output(src: &Path, out: &Path, tag: &str, trailer: &[u8]) -> Result<()> {
    let src_s = read_structure(src)?;
    let src_info = validate_source(&src_s, src)?;
    let tgt_s = read_structure(out)?;

    let expected_size = src_s.size + MDAT2_SIZE as u64 + tgt_s.moov_size + trailer.len() as u64;
    if tgt_s.size != expected_size {
        return Err(X1tError::FileOrPatch(format!(
            "output size {} != source + mdat2 + moov + trailer ({expected_size})",
            tgt_s.size
        )));
    }
    let moov_start = src_s.size + MDAT2_SIZE as u64;
    let moov_end = moov_start + tgt_s.moov_size;
    if tgt_s.moov_offset != moov_start {
        return Err(X1tError::FileOrPatch(
            "rebuilt moov is not at the expected offset".into(),
        ));
    }
    if moov_end + trailer.len() as u64 != tgt_s.size {
        return Err(X1tError::FileOrPatch(
            "trailing bytes after the final moov box".into(),
        ));
    }

    let mut s_f = File::open(src)?;
    let mut t_f = File::open(out)?;
    if !trailer.is_empty() {
        let Some(tb) = tgt_s.top.last() else {
            return Err(X1tError::FileOrPatch("missing trailer".into()));
        };
        if &tb.typ != b"free" || tb.offset != moov_end || tb.size != trailer.len() as u64 {
            return Err(X1tError::FileOrPatch(
                "reference trailer box is missing or malformed".into(),
            ));
        }
        if read_exact_at(&mut t_f, moov_end, trailer.len())? != trailer {
            return Err(X1tError::FileOrPatch(
                "reference trailer content mismatch".into(),
            ));
        }
    } else if tgt_s.top.last().is_none_or(|b| &b.typ != b"moov") {
        return Err(X1tError::FileOrPatch(
            "output does not end with a moov box (unexpected trailer)".into(),
        ));
    }

    let old_free = tgt_s
        .top
        .iter()
        .find(|b| b.offset == src_s.moov_offset && b.size == src_s.moov_size);
    if old_free.is_none_or(|b| &b.typ != b"free") {
        return Err(X1tError::FileOrPatch(
            "old moov box was not converted to free".into(),
        ));
    }

    if let Some(ftyp) = src_s.top.iter().find(|b| &b.typ == b"ftyp") {
        let s_ftyp = read_exact_at(&mut s_f, ftyp.offset, ftyp.size as usize)?;
        let t_ftyp = read_exact_at(&mut t_f, ftyp.offset, ftyp.size as usize)?;
        if s_ftyp != t_ftyp {
            return Err(X1tError::FileOrPatch("ftyp box changed".into()));
        }
    }

    for b in src_s.top.iter().filter(|b| &b.typ == b"mdat") {
        if hash_file_range(&mut s_f, b.offset, b.size)?
            != hash_file_range(&mut t_f, b.offset, b.size)?
        {
            return Err(X1tError::FileOrPatch(format!(
                "media data changed in mdat at offset {}",
                b.offset
            )));
        }
    }

    let mdat2 = read_exact_at(&mut t_f, src_s.size, MDAT2_SIZE)?;
    if mdat2[..4] != (MDAT2_SIZE as u32).to_be_bytes() || &mdat2[4..8] != b"mdat" {
        return Err(X1tError::FileOrPatch(
            "mdat2 box has an invalid header".into(),
        ));
    }
    for i in 0..APPENDED_SAMPLES {
        if mdat2[8 + i * 6..8 + (i + 1) * 6] != SILENCE_FRAME {
            return Err(X1tError::FileOrPatch(
                "mdat2 silence frames are not intact".into(),
            ));
        }
    }

    let traks: Vec<&Atom> = tgt_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|c| &c.typ == b"trak")
        .collect();
    let v_traks: Vec<&Atom> = traks
        .iter()
        .copied()
        .filter(|t| handler_type(t).is_ok_and(|h| &h == b"vide"))
        .collect();
    let a_traks: Vec<&Atom> = traks
        .iter()
        .copied()
        .filter(|t| handler_type(t).is_ok_and(|h| &h == b"soun"))
        .collect();
    if v_traks.len() != 1 || a_traks.len() != 2 {
        return Err(X1tError::FileOrPatch(
            "Zilem output track count mismatch".into(),
        ));
    }
    if tag_text_in_video(v_traks[0]).as_deref() != Some(tag) {
        return Err(X1tError::FileOrPatch("video tag mismatch".into()));
    }
    let expected_samples = src_info.audio_samples + APPENDED_SAMPLES;
    for (idx, trak) in a_traks.iter().enumerate() {
        let stsz = trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?
            .require(b"stsz")?;
        let cnt = read_u32(&stsz.payload, 8)? as usize;
        if cnt != expected_samples {
            return Err(X1tError::FileOrPatch(format!(
                "audio track {} sample count {cnt} != {expected_samples}",
                idx + 1
            )));
        }
    }
    Ok(())
}

pub fn verify_zilem_tail_output(src: &Path, out: &Path, tag: &str, trailer: &[u8]) -> Result<()> {
    let src_s = read_structure(src)?;
    let src_info = validate_source(&src_s, src)?;
    let tgt_s = read_structure(out)?;

    let expected_size = src_s.size + TAIL_MDAT_SIZE as u64 + tgt_s.moov_size + trailer.len() as u64;
    if tgt_s.size != expected_size {
        return Err(X1tError::FileOrPatch(format!(
            "output size {} != source + filler mdat + moov + trailer ({expected_size})",
            tgt_s.size
        )));
    }
    let moov_start = src_s.size + TAIL_MDAT_SIZE as u64;
    let moov_end = moov_start + tgt_s.moov_size;
    if tgt_s.moov_offset != moov_start {
        return Err(X1tError::FileOrPatch(
            "rebuilt moov is not at the expected offset".into(),
        ));
    }
    if moov_end + trailer.len() as u64 != tgt_s.size {
        return Err(X1tError::FileOrPatch(
            "trailing bytes after the final moov box".into(),
        ));
    }
    let mut t_f = File::open(out)?;
    if !trailer.is_empty() {
        let Some(tb) = tgt_s.top.last() else {
            return Err(X1tError::FileOrPatch("missing trailer".into()));
        };
        if &tb.typ != b"free" || tb.offset != moov_end || tb.size != trailer.len() as u64 {
            return Err(X1tError::FileOrPatch(
                "reference trailer box is missing or malformed".into(),
            ));
        }
        if read_exact_at(&mut t_f, moov_end, trailer.len())? != trailer {
            return Err(X1tError::FileOrPatch(
                "reference trailer content mismatch".into(),
            ));
        }
    } else if tgt_s.top.last().is_none_or(|b| &b.typ != b"moov") {
        return Err(X1tError::FileOrPatch(
            "output does not end with a moov box (unexpected trailer)".into(),
        ));
    }

    let filler = read_exact_at(&mut t_f, src_s.size, TAIL_MDAT_SIZE)?;
    if filler[..4] != (TAIL_MDAT_SIZE as u32).to_be_bytes() || &filler[4..8] != b"mdat" {
        return Err(X1tError::FileOrPatch(
            "filler mdat box has an invalid header".into(),
        ));
    }
    for i in 0..TAIL_REPLACED_SAMPLES {
        if filler[8 + i * 15..8 + (i + 1) * 15] != TAIL_FRAME {
            return Err(X1tError::FileOrPatch(
                "filler mdat payload is not intact".into(),
            ));
        }
    }

    if tgt_s.moov.find(b"udta").is_some() {
        return Err(X1tError::FileOrPatch(
            "movie-level udta was not removed".into(),
        ));
    }
    let traks: Vec<&Atom> = tgt_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|c| &c.typ == b"trak")
        .collect();
    let v_traks: Vec<&Atom> = traks
        .iter()
        .copied()
        .filter(|t| handler_type(t).is_ok_and(|h| &h == b"vide"))
        .collect();
    let a_traks: Vec<&Atom> = traks
        .iter()
        .copied()
        .filter(|t| handler_type(t).is_ok_and(|h| &h == b"soun"))
        .collect();
    if v_traks.len() != 1 || a_traks.len() != 1 {
        return Err(X1tError::FileOrPatch(
            "Zilem tail output track count mismatch".into(),
        ));
    }
    if tag_text_in_video(v_traks[0]).as_deref() != Some(tag) {
        return Err(X1tError::FileOrPatch("video tag mismatch".into()));
    }
    let stsz = a_traks[0]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?
        .require(b"stsz")?;
    let cnt = read_u32(&stsz.payload, 8)? as usize;
    if cnt != src_info.audio_samples {
        return Err(X1tError::FileOrPatch(format!(
            "audio sample count {cnt} != source {}",
            src_info.audio_samples
        )));
    }
    Ok(())
}

fn rescale_duration(dur: u64, old_ts: u32, new_ts: u32) -> u64 {
    if old_ts == 0 || old_ts == new_ts {
        return dur;
    }
    ((u128::from(dur) * u128::from(new_ts) + u128::from(old_ts) / 2) / u128::from(old_ts)) as u64
}

fn read_chunk_offsets(stbl: &Atom) -> Result<Vec<u64>> {
    let box_atom = find_chunk_offset_box(stbl)?;
    let (count, is_co64) = chunk_offset_entry_count(box_atom)?;
    let mut offsets = Vec::with_capacity(count);
    for i in 0..count {
        let off = if is_co64 {
            read_u64(&box_atom.payload, 8 + i * 8)?
        } else {
            u64::from(read_u32(&box_atom.payload, 8 + i * 4)?)
        };
        offsets.push(off);
    }
    Ok(offsets)
}

fn write_all_chunk_offsets(stbl: &mut Atom, offsets: &[u64]) -> Result<()> {
    let box_atom = find_chunk_offset_box_mut(stbl)?;
    if box_atom.payload.len() < 4 {
        return Err(X1tError::FileOrPatch(
            "chunk offset box is truncated".into(),
        ));
    }
    let use_co64 = offsets.iter().any(|&o| o > u64::from(u32::MAX));
    let count = u32::try_from(offsets.len())
        .map_err(|_| X1tError::FileOrPatch("chunk offset entry count overflow".into()))?;
    let entry_size = if use_co64 { 8usize } else { 4usize };
    let mut body = Vec::with_capacity(8 + offsets.len() * entry_size);
    body.extend_from_slice(&box_atom.payload[..4]);
    body.extend_from_slice(&count.to_be_bytes());
    box_atom.typ = if use_co64 { *b"co64" } else { *b"stco" };
    for &off in offsets {
        if use_co64 {
            body.extend_from_slice(&off.to_be_bytes());
        } else {
            body.extend_from_slice(&(off as u32).to_be_bytes());
        }
    }
    box_atom.payload = body;
    Ok(())
}

fn stsd_entry_child_start(entry: &StsdEntry, is_video: bool) -> Result<Option<usize>> {
    if is_video {
        return Ok((entry.body.len() >= 78).then_some(78));
    }
    if entry.body.len() < 20 {
        return Ok(None);
    }
    let ver = read_u16(&entry.body, 8)?;
    let start = match ver {
        0 => 28,
        1 => 44,
        2 => 64,
        _ => return Ok(None),
    };
    Ok((entry.body.len() >= start).then_some(start))
}

fn strip_btrt_from_stsd(stsd: &mut Atom, is_video: bool) -> Result<()> {
    let mut entries = stsd_entries(stsd)?;
    for entry in &mut entries {
        let Some(child_start) = stsd_entry_child_start(entry, is_video)? else {
            continue;
        };
        let mut new_body = Vec::with_capacity(entry.body.len());
        new_body.extend_from_slice(&entry.body[..child_start]);
        let mut pos = child_start;
        while pos + 8 <= entry.body.len() {
            let Ok((size, typ, _)) = read_header(&entry.body, pos, entry.body.len()) else {
                new_body.extend_from_slice(&entry.body[pos..]);
                pos = entry.body.len();
                break;
            };
            if &typ != b"btrt" {
                new_body.extend_from_slice(&entry.body[pos..pos + size]);
            }
            pos += size;
        }
        if pos < entry.body.len() {
            new_body.extend_from_slice(&entry.body[pos..]);
        }
        entry.body = new_body;
    }
    let mut payload = Vec::with_capacity(stsd.payload.len());
    payload.extend_from_slice(&stsd.payload[..4]);
    payload.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for entry in &entries {
        payload.extend_from_slice(&entry.raw());
    }
    stsd.payload = payload;
    Ok(())
}

fn stsd_has_btrt(stsd: &Atom, is_video: bool) -> Result<bool> {
    for entry in stsd_entries(stsd)? {
        let Some(child_start) = stsd_entry_child_start(&entry, is_video)? else {
            continue;
        };
        if find_child_box(&entry.body, child_start, b"btrt").is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn rescale_movie_timescale(moov: &mut Atom, target_ts: u32) -> Result<(u64, u32)> {
    let old_ts;
    let old_mvhd_dur;
    {
        let mvhd = moov.require_mut(b"mvhd")?;
        let ver = *mvhd
            .payload
            .first()
            .ok_or_else(|| X1tError::FileOrPatch("malformed mvhd".into()))?;
        match ver {
            0 => {
                old_ts = read_u32(&mvhd.payload, 12)?;
                old_mvhd_dur = u64::from(read_u32(&mvhd.payload, 16)?);
                let new_dur = if old_mvhd_dur == u64::from(u32::MAX) {
                    old_mvhd_dur
                } else {
                    rescale_duration(old_mvhd_dur, old_ts, target_ts)
                };
                write_u32(&mut mvhd.payload, 12, target_ts)?;
                write_u32(
                    &mut mvhd.payload,
                    16,
                    new_dur.min(u64::from(u32::MAX)) as u32,
                )?;
            }
            1 => {
                old_ts = read_u32(&mvhd.payload, 20)?;
                old_mvhd_dur = read_u64(&mvhd.payload, 24)?;
                let new_dur = if old_mvhd_dur == u64::MAX {
                    old_mvhd_dur
                } else {
                    rescale_duration(old_mvhd_dur, old_ts, target_ts)
                };
                write_u32(&mut mvhd.payload, 20, target_ts)?;
                write_u64(&mut mvhd.payload, 24, new_dur)?;
            }
            _ => {
                return Err(X1tError::FileOrPatch(format!(
                    "unsupported mvhd version {ver}"
                )))
            }
        }
    }

    let final_mvhd_dur = mvhd_info(moov.require(b"mvhd")?)?.1;
    let kids = moov.children.get_or_insert_with(Vec::new);
    for child in kids.iter_mut() {
        if &child.typ != b"trak" {
            continue;
        }
        {
            let tkhd = child.require_mut(b"tkhd")?;
            let ver = *tkhd
                .payload
                .first()
                .ok_or_else(|| X1tError::FileOrPatch("malformed tkhd".into()))?;
            match ver {
                0 => {
                    let old_d = u64::from(read_u32(&tkhd.payload, 20)?);
                    if old_d != u64::from(u32::MAX) {
                        let new_d = rescale_duration(old_d, old_ts, target_ts);
                        write_u32(&mut tkhd.payload, 20, new_d.min(u64::from(u32::MAX)) as u32)?;
                    }
                }
                1 => {
                    let old_d = read_u64(&tkhd.payload, 28)?;
                    if old_d != u64::MAX {
                        let new_d = rescale_duration(old_d, old_ts, target_ts);
                        write_u64(&mut tkhd.payload, 28, new_d)?;
                    }
                }
                _ => {
                    return Err(X1tError::FileOrPatch(format!(
                        "unsupported tkhd version {ver}"
                    )))
                }
            }
        }
        if let Some(elst) = child.find_mut(b"edts").and_then(|e| e.find_mut(b"elst")) {
            let ver = *elst
                .payload
                .first()
                .ok_or_else(|| X1tError::FileOrPatch("malformed elst".into()))?;
            let count = read_u32(&elst.payload, 4)? as usize;
            match ver {
                0 => {
                    for i in 0..count {
                        let off = 8 + i * 12;
                        if off + 12 > elst.payload.len() {
                            break;
                        }
                        let seg = read_u32(&elst.payload, off)?;
                        if seg != u32::MAX {
                            let new_seg = rescale_duration(u64::from(seg), old_ts, target_ts);
                            write_u32(
                                &mut elst.payload,
                                off,
                                new_seg.min(u64::from(u32::MAX)) as u32,
                            )?;
                        }
                    }
                }
                1 => {
                    for i in 0..count {
                        let off = 8 + i * 20;
                        if off + 20 > elst.payload.len() {
                            break;
                        }
                        let seg = read_u64(&elst.payload, off)?;
                        if seg != u64::MAX {
                            let new_seg = rescale_duration(seg, old_ts, target_ts);
                            write_u64(&mut elst.payload, off, new_seg)?;
                        }
                    }
                }
                _ => {
                    return Err(X1tError::FileOrPatch(format!(
                        "unsupported elst version {ver}"
                    )))
                }
            }
        }
    }
    Ok((final_mvhd_dur, old_ts))
}

fn build_haze_metadata(tag: &str) -> Atom {
    let mut hdlr_data = vec![0u8; 25];
    hdlr_data[8..12].copy_from_slice(b"mdir");
    let hdlr = Atom::leaf(*b"hdlr", hdlr_data);

    let mut data_payload = Vec::with_capacity(8 + tag.len());
    data_payload.extend_from_slice(&1u32.to_be_bytes());
    data_payload.extend_from_slice(&0u32.to_be_bytes());
    data_payload.extend_from_slice(tag.as_bytes());
    let data = Atom::leaf(*b"data", data_payload);
    let too = Atom::container(*b"\xa9too", vec![data]);
    let ilst = Atom::container(*b"ilst", vec![too]);
    let meta = Atom {
        typ: *b"meta",
        header_size: 8,
        prefix: vec![0, 0, 0, 0],
        payload: Vec::new(),
        children: Some(vec![hdlr, ilst]),
    };
    Atom::container(*b"udta", vec![meta])
}

fn last_audio_sample_spans(audio: &Atom) -> Result<Vec<(u64, usize)>> {
    let stbl = audio.require(b"mdia")?.require(b"minf")?.require(b"stbl")?;
    let stsz = stbl.require(b"stsz")?;
    let sample_size = read_u32(&stsz.payload, 4)?;
    let count = read_u32(&stsz.payload, 8)? as usize;
    if sample_size != 0 {
        return Err(X1tError::FileOrPatch(
            "fixed-size audio sample tables are not supported by X1T Haze".into(),
        ));
    }
    if count < TAIL_REPLACED_SAMPLES || stsz.payload.len() < 12 + count * 4 {
        return Err(X1tError::FileOrPatch(format!(
            "audio track has fewer than {TAIL_REPLACED_SAMPLES} samples"
        )));
    }
    let chunk_offsets = read_chunk_offsets(stbl)?;
    let widths = chunk_widths(&stsc_runs(stbl)?, chunk_offsets.len())?;

    let mut spans = Vec::with_capacity(TAIL_REPLACED_SAMPLES);
    let mut sample_idx = 0usize;
    for (chunk_idx, &(spc, _)) in widths.iter().enumerate() {
        let mut cur = chunk_offsets[chunk_idx];
        for _ in 0..spc {
            if sample_idx >= count {
                return Err(X1tError::FileOrPatch(
                    "audio stsc sample count exceeds stsz count".into(),
                ));
            }
            let sz = read_u32(&stsz.payload, 12 + sample_idx * 4)? as usize;
            if sample_idx >= count - TAIL_REPLACED_SAMPLES {
                if sz < TAIL_FRAME.len() {
                    return Err(X1tError::FileOrPatch(format!(
                        "audio tail sample {sample_idx} is {sz} bytes (< {} required)",
                        TAIL_FRAME.len()
                    )));
                }
                spans.push((cur, sz));
            }
            cur = cur
                .checked_add(sz as u64)
                .ok_or_else(|| X1tError::FileOrPatch("audio sample offset overflow".into()))?;
            sample_idx += 1;
        }
    }
    if spans.len() != TAIL_REPLACED_SAMPLES {
        return Err(X1tError::FileOrPatch(
            "audio stsc does not cover all audio samples".into(),
        ));
    }
    Ok(spans)
}

pub fn build_haze<FEv>(
    src: &Path,
    out: &Path,
    tag: &str,
    cancel: Option<&AtomicBool>,
    mut on_event: FEv,
) -> Result<ZilemStats>
where
    FEv: FnMut(ZilemEvent<'_>),
{
    if fs::canonicalize(src).ok() == fs::canonicalize(out).ok() {
        return Err(X1tError::FileOrPatch(
            "output path equals source; refusing to overwrite".into(),
        ));
    }
    let structure = read_structure(src)?;
    let info = validate_source(&structure, src)?;

    let mdats: Vec<&TopBox> = structure.top.iter().filter(|b| &b.typ == b"mdat").collect();
    if mdats.len() != 1 {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Haze requires a single mdat box; found {}",
            mdats.len()
        )));
    }
    let src_mdat = mdats[0];
    let src_mdat_data_offset = src_mdat.offset + src_mdat.header_size;
    let src_mdat_data_len = src_mdat.size - src_mdat.header_size;

    let mut src_file = File::open(src)?;
    let ftyp_bytes = if let Some(ftyp_box) = structure.top.iter().find(|b| &b.typ == b"ftyp") {
        let len = usize::try_from(ftyp_box.size)
            .map_err(|_| X1tError::FileOrPatch("ftyp box too large".into()))?;
        read_exact_at(&mut src_file, ftyp_box.offset, len)?
    } else {
        let mut ftyp = Vec::with_capacity(32);
        ftyp.extend_from_slice(&32u32.to_be_bytes());
        ftyp.extend_from_slice(b"ftyp");
        ftyp.extend_from_slice(b"isom");
        ftyp.extend_from_slice(&512u32.to_be_bytes());
        ftyp.extend_from_slice(b"isomiso2avc1mp41");
        ftyp
    };

    let mut moov = structure.moov.clone();
    let (movie_duration, _) = rescale_movie_timescale(&mut moov, 1000)?;

    let children = moov.children.take().unwrap_or_default();
    let mut video_opt: Option<Atom> = None;
    let mut audio_opt: Option<Atom> = None;
    for child in &children {
        if &child.typ == b"trak" {
            let ht = handler_type(child)?;
            if &ht == b"vide" && video_opt.is_none() {
                video_opt = Some(child.clone());
            } else if &ht == b"soun" && audio_opt.is_none() {
                audio_opt = Some(child.clone());
            }
        }
    }
    let mut video = video_opt.ok_or_else(|| X1tError::FileOrPatch("no video track".into()))?;
    let mut audio = audio_opt.ok_or_else(|| X1tError::FileOrPatch("no audio track".into()))?;

    let tail_spans = last_audio_sample_spans(&audio)?;
    let src_mdat_end = src_mdat_data_offset + src_mdat_data_len;
    for &(off, sz) in &tail_spans {
        if off < src_mdat_data_offset || off.saturating_add(sz as u64) > src_mdat_end {
            return Err(X1tError::FileOrPatch(
                "audio tail sample lies outside mdat".into(),
            ));
        }
    }
    let new_mdat_data_len = src_mdat_data_len;
    let new_mdat_hdr_size: u64 = if new_mdat_data_len + 8 > u64::from(u32::MAX) {
        16
    } else {
        8
    };

    strip_btrt_from_stsd(
        video
            .require_mut(b"mdia")?
            .require_mut(b"minf")?
            .require_mut(b"stbl")?
            .require_mut(b"stsd")?,
        true,
    )?;

    let orig_video_offsets =
        read_chunk_offsets(video.require(b"mdia")?.require(b"minf")?.require(b"stbl")?)?;

    strip_btrt_from_stsd(
        audio
            .require_mut(b"mdia")?
            .require_mut(b"minf")?
            .require_mut(b"stbl")?
            .require_mut(b"stsd")?,
        false,
    )?;
    let orig_audio_offsets =
        read_chunk_offsets(audio.require(b"mdia")?.require(b"minf")?.require(b"stbl")?)?;

    let mut rebuilt = Vec::with_capacity(children.len());
    let mut replaced_video = false;
    let mut replaced_audio = false;
    for child in children {
        if &child.typ == b"udta" {
            continue;
        }
        if &child.typ == b"trak" {
            let ht = handler_type(&child)?;
            if &ht == b"vide" && !replaced_video {
                rebuilt.push(video.clone());
                replaced_video = true;
                continue;
            }
            if &ht == b"soun" && !replaced_audio {
                rebuilt.push(audio.clone());
                replaced_audio = true;
                continue;
            }
        }
        rebuilt.push(child);
    }
    rebuilt.push(build_haze_metadata(tag));
    moov.children = Some(rebuilt);

    let mut moov_bytes = moov.to_bytes();
    for _ in 0..4 {
        let moov_len = moov_bytes.len() as u64;
        let new_mdat_data_offset = ftyp_bytes.len() as u64 + moov_len + 8 + new_mdat_hdr_size;
        let delta = i128::from(new_mdat_data_offset) - i128::from(src_mdat_data_offset);

        let shifted_video: Vec<u64> = orig_video_offsets
            .iter()
            .map(|&o| {
                u64::try_from(i128::from(o) + delta).map_err(|_| {
                    X1tError::FileOrPatch("video chunk offset underflow/overflow".into())
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let shifted_audio: Vec<u64> = orig_audio_offsets
            .iter()
            .map(|&o| {
                u64::try_from(i128::from(o) + delta).map_err(|_| {
                    X1tError::FileOrPatch("audio chunk offset underflow/overflow".into())
                })
            })
            .collect::<Result<Vec<_>>>()?;

        for child in moov.children.as_deref_mut().unwrap_or(&mut []) {
            if &child.typ == b"trak" {
                let ht = handler_type(child)?;
                let stbl = child
                    .require_mut(b"mdia")?
                    .require_mut(b"minf")?
                    .require_mut(b"stbl")?;
                if &ht == b"vide" {
                    write_all_chunk_offsets(stbl, &shifted_video)?;
                } else if &ht == b"soun" {
                    write_all_chunk_offsets(stbl, &shifted_audio)?;
                }
            }
        }

        let next_bytes = moov.to_bytes();
        let converged = next_bytes.len() as u64 == moov_len;
        moov_bytes = next_bytes;
        if converged {
            break;
        }
    }

    let free_box: [u8; 8] = [0, 0, 0, 8, b'f', b'r', b'e', b'e'];
    let final_mdat_data_offset =
        ftyp_bytes.len() as u64 + moov_bytes.len() as u64 + 8 + new_mdat_hdr_size;
    let new_mdat_total = new_mdat_hdr_size + new_mdat_data_len;
    let output_size = ftyp_bytes.len() as u64 + moov_bytes.len() as u64 + 8 + new_mdat_total;
    let max_pad = tail_spans
        .iter()
        .map(|&(_, sz)| sz - TAIL_FRAME.len())
        .max()
        .unwrap_or(0);
    let zeros = vec![0u8; max_pad];

    let write_res = (|| -> Result<()> {
        let mut writer = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .read(true)
            .open(out)?;
        writer.write_all(&ftyp_bytes)?;
        writer.write_all(&moov_bytes)?;
        writer.write_all(&free_box)?;
        if new_mdat_hdr_size == 16 {
            writer.write_all(&1u32.to_be_bytes())?;
            writer.write_all(b"mdat")?;
            writer.write_all(&new_mdat_total.to_be_bytes())?;
        } else {
            writer.write_all(&(new_mdat_total as u32).to_be_bytes())?;
            writer.write_all(b"mdat")?;
        }

        src_file.seek(SeekFrom::Start(src_mdat_data_offset))?;
        let mut buf = vec![0u8; COPY_CHUNK];
        let mut remaining = src_mdat_data_len;
        let mut copied = 0u64;
        while remaining > 0 {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(X1tError::Cancelled);
            }
            let take = (remaining as usize).min(buf.len());
            src_file.read_exact(&mut buf[..take])?;
            writer.write_all(&buf[..take])?;
            remaining -= take as u64;
            copied += take as u64;
            if src_mdat_data_len > 0 {
                on_event(ZilemEvent::Progress(
                    (0.95 * (copied as f64 / src_mdat_data_len as f64)).clamp(0.0, 1.0),
                ));
            }
        }
        for &(orig_off, sz) in &tail_spans {
            let out_off = final_mdat_data_offset + (orig_off - src_mdat_data_offset);
            writer.seek(SeekFrom::Start(out_off))?;
            writer.write_all(&TAIL_FRAME)?;
            let pad = sz - TAIL_FRAME.len();
            if pad > 0 {
                writer.write_all(&zeros[..pad])?;
            }
        }
        writer.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(out);
        return Err(err);
    }

    on_event(ZilemEvent::Progress(1.0));
    on_event(ZilemEvent::Log(&format!(
        "[HAZE] {} video samples copied (faststart single-mdat), {TAIL_REPLACED_SAMPLES} audio tail samples patched in-place (zero-padded), tag '{tag}'",
        info.video_samples
    )));

    Ok(ZilemStats {
        source_size: structure.size,
        output_size,
        moov_size: moov_bytes.len(),
        video_samples: info.video_samples,
        audio_samples_before: info.audio_samples,
        audio_samples_after: info.audio_samples,
        audio_chunks_before: info.audio_chunks,
        audio_chunks_after: info.audio_chunks,
        new_track_id: None,
        movie_duration,
        tag: tag.to_string(),
        trailer: Vec::new(),
    })
}

pub fn verify_haze_output(src: &Path, out: &Path, tag: &str) -> Result<()> {
    let src_s = read_structure(src)?;
    let src_info = validate_source(&src_s, src)?;
    let tgt_s = read_structure(out)?;

    let top_types: Vec<[u8; 4]> = tgt_s.top.iter().map(|b| b.typ).collect();
    if top_types != [*b"ftyp", *b"moov", *b"free", *b"mdat"] {
        return Err(X1tError::FileOrPatch(
            "x1t-haze output must have top-level layout ftyp -> moov -> free -> mdat".into(),
        ));
    }
    if tgt_s.top[2].size != 8 {
        return Err(X1tError::FileOrPatch(
            "x1t-haze free box must be 8 bytes".into(),
        ));
    }
    let src_mdats: Vec<&TopBox> = src_s.top.iter().filter(|b| &b.typ == b"mdat").collect();
    if src_mdats.len() != 1 {
        return Err(X1tError::FileOrPatch(
            "x1t-haze source must have a single mdat box".into(),
        ));
    }
    let src_mdat_data_len = src_mdats[0].size - src_mdats[0].header_size;
    let tgt_mdat_data_len = tgt_s.top[3].size - tgt_s.top[3].header_size;
    if tgt_mdat_data_len != src_mdat_data_len {
        return Err(X1tError::FileOrPatch(format!(
            "x1t-haze mdat data length {tgt_mdat_data_len} != source {src_mdat_data_len}"
        )));
    }

    let (mvhd_ts, _, _) = mvhd_info(tgt_s.moov.require(b"mvhd")?)?;
    if mvhd_ts != 1000 {
        return Err(X1tError::FileOrPatch(format!(
            "x1t-haze mvhd timescale must be 1000; found {mvhd_ts}"
        )));
    }

    let meta = tgt_s.moov.require(b"udta")?.require(b"meta")?;
    let hdlr = meta.require(b"hdlr")?;
    if hdlr.payload.len() < 24 || hdlr.payload[12..24].iter().any(|&b| b != 0) {
        return Err(X1tError::FileOrPatch(
            "x1t-haze meta hdlr manufacturer/flags must be zeroed".into(),
        ));
    }
    let too = meta.require(b"ilst")?.require(b"\xa9too")?;
    let data = too
        .children
        .as_ref()
        .and_then(|c| c.first())
        .ok_or_else(|| X1tError::FileOrPatch("x1t-haze ©too missing data box".into()))?;
    if data.payload.len() < 8 {
        return Err(X1tError::FileOrPatch(
            "x1t-haze ©too data box truncated".into(),
        ));
    }
    let mut raw = &data.payload[8..];
    if let Some(stripped) = raw.strip_suffix(&[0]) {
        raw = stripped;
    }
    if std::str::from_utf8(raw).ok() != Some(tag) {
        return Err(X1tError::FileOrPatch("x1t-haze ©too tag mismatch".into()));
    }

    let traks: Vec<&Atom> = tgt_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|c| &c.typ == b"trak")
        .collect();
    let v_traks: Vec<&Atom> = traks
        .iter()
        .copied()
        .filter(|t| handler_type(t).is_ok_and(|h| &h == b"vide"))
        .collect();
    let a_traks: Vec<&Atom> = traks
        .iter()
        .copied()
        .filter(|t| handler_type(t).is_ok_and(|h| &h == b"soun"))
        .collect();
    if v_traks.len() != 1 || a_traks.len() != 1 {
        return Err(X1tError::FileOrPatch(
            "x1t-haze output track count mismatch".into(),
        ));
    }

    let v_stbl = v_traks[0]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    if stsd_has_btrt(v_stbl.require(b"stsd")?, true)? {
        return Err(X1tError::FileOrPatch(
            "x1t-haze video stsd still contains btrt".into(),
        ));
    }
    let a_stbl = a_traks[0]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    if stsd_has_btrt(a_stbl.require(b"stsd")?, false)? {
        return Err(X1tError::FileOrPatch(
            "x1t-haze audio stsd still contains btrt".into(),
        ));
    }

    let src_a_trak = src_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"))
        .ok_or_else(|| X1tError::FileOrPatch("source audio track missing".into()))?;
    let src_stsz = src_a_trak
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?
        .require(b"stsz")?;
    let stsz = a_stbl.require(b"stsz")?;
    let cnt = read_u32(&stsz.payload, 8)? as usize;
    if cnt != src_info.audio_samples {
        return Err(X1tError::FileOrPatch(format!(
            "audio sample count {cnt} != source {}",
            src_info.audio_samples
        )));
    }
    for i in (cnt - TAIL_REPLACED_SAMPLES)..cnt {
        let tgt_sz = read_u32(&stsz.payload, 12 + i * 4)?;
        let src_sz = read_u32(&src_stsz.payload, 12 + i * 4)?;
        if tgt_sz != src_sz {
            return Err(X1tError::FileOrPatch(format!(
                "x1t-haze audio tail sample {i} size {tgt_sz} != source {src_sz}"
            )));
        }
    }

    let spans = last_audio_sample_spans(a_traks[0])?;
    let mut t_f = File::open(out)?;
    for (off, sz) in spans {
        let bytes = read_exact_at(&mut t_f, off, sz)?;
        if bytes[..TAIL_FRAME.len()] != TAIL_FRAME
            || bytes[TAIL_FRAME.len()..].iter().any(|&b| b != 0)
        {
            return Err(X1tError::FileOrPatch(
                "x1t-haze audio tail payload is not intact".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_chunk_offsets_upgrades_stco_to_co64_when_appended_exceeds_u32() {
        let mut stco_payload = Vec::new();
        stco_payload.extend_from_slice(&[0u8; 4]);
        stco_payload.extend_from_slice(&2u32.to_be_bytes());
        stco_payload.extend_from_slice(&100u32.to_be_bytes());
        stco_payload.extend_from_slice(&200u32.to_be_bytes());

        let mut stbl = Atom::container(*b"stbl", vec![Atom::leaf(*b"stco", stco_payload)]);
        let big_offset = u64::from(u32::MAX) + 4096;
        rewrite_chunk_offsets(&mut stbl, 1, &[big_offset]).expect("upgrade stco to co64");

        assert!(stbl.find(b"stco").is_none());
        let co64 = stbl.find(b"co64").expect("co64 box");
        assert_eq!(read_u32(&co64.payload, 4).unwrap(), 2);
        assert_eq!(co64.payload.len(), 8 + 2 * 8);
        assert_eq!(read_u64(&co64.payload, 8).unwrap(), 100);
        assert_eq!(read_u64(&co64.payload, 16).unwrap(), big_offset);
    }
}
