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
pub const ZILEM_V2_TAG: &[u8] = b"X1T Zilem v2";
pub const ZILEM_ULTRA_TRAILER: &[u8] = b"X1T_OPTIMIZED X1T Zilem ULTRA";
pub const ZILEM_ULTRA_DUP_SAMPLES: usize = 47;
pub const ZILEM_ULTRA_FTYP: [u8; 28] = *b"\x00\x00\x00\x1cftypisom\x00\x00\x02\x00isomiso2mp41";
pub const ZILEM_ULTRA_ALT_BITRATE: u32 = 0x0001_f6f3;
pub const ZILEM_ULTRA_ALT_BTRT: [u8; 20] = [
    0, 0, 0, 20, b'b', b't', b'r', b't', 0, 0, 0, 0, 0x00, 0x01, 0xf6, 0xf3, 0x00, 0x01, 0xf6,
    0xf3,
];
pub const REFERENCE_TAG: &str = "TikQuick Quality Method - https://tikquick.online/ - v25 - Orion";
pub const HAZE_TAG: &str = "X1T Hub | x1t-haze";
pub const ZETA_TRAILER_PREFIX: &str = "ZETA_OPTIMIZED/3";

pub const SILENCE_FRAME: [u8; 6] = [0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c];
pub const APPENDED_SAMPLES: usize = 17;
pub const ZILEM_V2_SILENCE_TOTAL: usize = APPENDED_SAMPLES + 1; // 17 indexed + 1 trailing spacer (matches hny2027 Zilem ref)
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

fn build_tag_metadata_raw(tag: &[u8], null_terminated: bool) -> Atom {
    let mut hdlr_data = vec![0u8; 25];
    hdlr_data[8..12].copy_from_slice(b"mdir");
    let hdlr = Atom::leaf(*b"hdlr", hdlr_data);

    let mut data_payload = Vec::with_capacity(8 + tag.len() + usize::from(null_terminated));
    data_payload.extend_from_slice(&1u32.to_be_bytes());
    data_payload.extend_from_slice(&0u32.to_be_bytes());
    data_payload.extend_from_slice(tag);
    if null_terminated {
        data_payload.push(0);
    }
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

fn build_tag_metadata(text: &str) -> Atom {
    build_tag_metadata_raw(text.as_bytes(), true)
}

fn apply_video_tag_atom(trak: &mut Atom, tag_udta: Atom) {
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

fn apply_video_tag(trak: &mut Atom, text: &str) {
    apply_video_tag_atom(trak, build_tag_metadata(text));
}

fn apply_video_tag_raw(trak: &mut Atom, tool_tag: &[u8]) {
    apply_video_tag_atom(trak, build_tag_metadata_raw(tool_tag, false));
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

fn tag_bytes_in_video(video: &Atom) -> Option<&[u8]> {
    let too = video
        .find(b"udta")?
        .find(b"meta")?
        .find(b"ilst")?
        .find(b"\xa9too")?;
    let data = too.children.as_ref()?.first()?;
    if data.payload.len() < 8 {
        return None;
    }
    Some(&data.payload[8..])
}

fn tag_text_in_video(video: &Atom) -> Option<String> {
    let mut raw = tag_bytes_in_video(video)?;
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

/// Updated `x1t-haze` Stage 2 matching the Haze Classic (`hny2027`) faststart 3-audio layout:
/// `ftyp -> moov -> free(8) -> mdat` (single `mdat`, `faststart = true`), movie-level `udta/©too`,
/// `3` audio tracks with `alternate_group = 1` in order `[clean_id, orig_id, clone_id]`:
/// - `clean_id` (first audio track, `0:a:0`): contiguous byte-exact copy of original stereo AAC
///   samples, preserved `elst`/`mdhd`/`tkhd` duration and `media_time`, 1 stereo `stsd` entry,
///   single `roll` `sbgp` entry `(N, 1)` — no silent tail and no `SL+SR` PCE.
/// - `orig_id` (`0:a:1`): original interleaved samples + 17 silent 6-byte AAC frames (17×1 chunks),
///   `elst media_time = 0`, 2 `stsd` entries (stereo + `NEW_TRACK_DESCRIPTION` on last 8 frames),
///   single `roll` `sbgp` entry `(N+17, 1)`.
/// - `clone_id` (`0:a:2`): aliases `orig_id`'s `stco`/`co64` and `stsz` with 1 stereo `stsd` entry,
///   `elst media_time = 0`, single `roll` `sbgp` entry `(N+17, 1)`.
fn patch_tkhd_alt_group(tkhd: &mut Atom, alt_group: u16) -> Result<()> {
    let ver = *tkhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed tkhd".into()))?;
    let off = match ver {
        0 => 34,
        1 => 46,
        _ => {
            return Err(X1tError::FileOrPatch(format!(
                "unsupported tkhd version {ver}"
            )))
        }
    };
    if off + 2 > tkhd.payload.len() {
        return Err(X1tError::FileOrPatch("truncated tkhd".into()));
    }
    tkhd.payload[off..off + 2].copy_from_slice(&alt_group.to_be_bytes());
    Ok(())
}

fn tkhd_alt_group(trak: &Atom) -> Result<u16> {
    let tkhd = trak.require(b"tkhd")?;
    let ver = *tkhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed tkhd".into()))?;
    let off = match ver {
        0 => 34,
        1 => 46,
        _ => {
            return Err(X1tError::FileOrPatch(format!(
                "unsupported tkhd version {ver}"
            )))
        }
    };
    read_u16(&tkhd.payload, off)
}

fn patch_elst_entry(elst: &mut Atom, duration: u64, media_time: Option<i64>) -> Result<()> {
    let ver = *elst
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed elst".into()))?;
    let count = read_u32(&elst.payload, 4)? as usize;
    if count == 0 {
        return Ok(());
    }
    let entry_len = if ver == 1 { 20usize } else { 12usize };
    let mut target_off = None;
    for i in 0..count {
        let base = 8 + i * entry_len;
        if base + entry_len > elst.payload.len() {
            return Err(X1tError::FileOrPatch(
                "elst entry table is truncated".into(),
            ));
        }
        let mt = if ver == 1 {
            i64::from_be_bytes(elst.payload[base + 8..base + 16].try_into().unwrap())
        } else {
            i64::from(i32::from_be_bytes(
                elst.payload[base + 4..base + 8].try_into().unwrap(),
            ))
        };
        if mt != -1 {
            target_off = Some(base);
            break;
        }
    }
    let base = target_off.unwrap_or(8);
    if ver == 1 {
        write_u64(&mut elst.payload, base, duration)?;
        if let Some(mt) = media_time {
            elst.payload[base + 8..base + 16].copy_from_slice(&mt.to_be_bytes());
        }
    } else if ver == 0 {
        write_u32(
            &mut elst.payload,
            base,
            duration.min(u64::from(u32::MAX)) as u32,
        )?;
        if let Some(mt) = media_time {
            let mt32 = i32::try_from(mt).unwrap_or(0);
            elst.payload[base + 4..base + 8].copy_from_slice(&mt32.to_be_bytes());
        }
    } else {
        return Err(X1tError::FileOrPatch(format!(
            "unsupported elst version {ver}"
        )));
    }
    Ok(())
}

fn elst_first_media_time(trak: &Atom) -> Option<i64> {
    let elst = trak.find(b"edts")?.find(b"elst")?;
    let ver = *elst.payload.first()?;
    let count = read_u32(&elst.payload, 4).ok()? as usize;
    let entry_len = if ver == 1 { 20usize } else { 12usize };
    for i in 0..count {
        let base = 8 + i * entry_len;
        if base + entry_len > elst.payload.len() {
            return None;
        }
        let mt = if ver == 1 {
            i64::from_be_bytes(elst.payload[base + 8..base + 16].try_into().ok()?)
        } else {
            i64::from(i32::from_be_bytes(
                elst.payload[base + 4..base + 8].try_into().ok()?,
            ))
        };
        if mt != -1 {
            return Some(mt);
        }
    }
    None
}

fn read_chunk_offsets_vec(stbl: &Atom) -> Result<Vec<u64>> {
    let box_atom = find_chunk_offset_box(stbl)?;
    let (count, is_co64) = chunk_offset_entry_count(box_atom)?;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = if is_co64 {
            read_u64(&box_atom.payload, 8 + i * 8)?
        } else {
            u64::from(read_u32(&box_atom.payload, 8 + i * 4)?)
        };
        out.push(off);
    }
    Ok(out)
}

fn write_chunk_offsets_vec(stbl: &mut Atom, offsets: &[u64], force_co64: bool) -> Result<()> {
    let box_atom = find_chunk_offset_box_mut(stbl)?;
    let use_co64 = force_co64 || offsets.iter().any(|&o| o > u64::from(u32::MAX));
    let total = u32::try_from(offsets.len())
        .map_err(|_| X1tError::FileOrPatch("chunk offset entry count overflow".into()))?;
    let entry_size = if use_co64 { 8usize } else { 4usize };
    let mut body = Vec::with_capacity(8 + offsets.len() * entry_size);
    body.extend_from_slice(&box_atom.payload[..4]);
    body.extend_from_slice(&total.to_be_bytes());
    if use_co64 {
        box_atom.typ = *b"co64";
        for &off in offsets {
            body.extend_from_slice(&off.to_be_bytes());
        }
    } else {
        box_atom.typ = *b"stco";
        for &off in offsets {
            body.extend_from_slice(&(off as u32).to_be_bytes());
        }
    }
    box_atom.payload = body;
    Ok(())
}

fn read_sample_sizes_vec(stbl: &Atom) -> Result<Vec<u32>> {
    let stsz = stbl.require(b"stsz")?;
    let fixed = read_u32(&stsz.payload, 4)?;
    let count = read_u32(&stsz.payload, 8)? as usize;
    if fixed != 0 {
        return Ok(vec![fixed; count]);
    }
    if stsz.payload.len() < 12 + count * 4 {
        return Err(X1tError::FileOrPatch("stsz table is truncated".into()));
    }
    let mut sizes = Vec::with_capacity(count);
    for i in 0..count {
        sizes.push(read_u32(&stsz.payload, 12 + i * 4)?);
    }
    Ok(sizes)
}

fn expand_sample_ranges(stbl: &Atom) -> Result<Vec<(u64, u32)>> {
    let offsets = read_chunk_offsets_vec(stbl)?;
    let sizes = read_sample_sizes_vec(stbl)?;
    let widths = chunk_widths(&stsc_runs(stbl)?, offsets.len())?;
    let mut ranges = Vec::with_capacity(sizes.len());
    let mut s_idx = 0usize;
    for (chunk_off, (spc, _)) in offsets.iter().copied().zip(widths) {
        let mut cur = chunk_off;
        for _ in 0..spc {
            let sz = *sizes
                .get(s_idx)
                .ok_or_else(|| X1tError::FileOrPatch("stsc exceeds stsz sample count".into()))?;
            ranges.push((cur, sz));
            cur = cur
                .checked_add(u64::from(sz))
                .ok_or_else(|| X1tError::FileOrPatch("sample offset overflow".into()))?;
            s_idx += 1;
        }
    }
    if s_idx != sizes.len() {
        return Err(X1tError::FileOrPatch(
            "stsc does not cover every sample in stsz".into(),
        ));
    }
    Ok(ranges)
}

fn make_roll_sbgp_single(sample_count: u32) -> Atom {
    let mut data = Vec::with_capacity(20);
    data.extend_from_slice(&0u32.to_be_bytes());
    data.extend_from_slice(b"roll");
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&sample_count.to_be_bytes());
    data.extend_from_slice(&1u32.to_be_bytes());
    Atom::leaf(*b"sbgp", data)
}

fn rebuild_audio_groups_single(stbl: &mut Atom, sample_count: u32) {
    let kids = stbl.children.get_or_insert_with(Vec::new);
    let has_sgpd = kids
        .iter()
        .any(|c| &c.typ == b"sgpd" && c.payload.len() >= 8 && &c.payload[4..8] == b"roll");
    if !has_sgpd {
        kids.push(make_roll_sgpd());
    }
    let sbgp_atom = make_roll_sbgp_single(sample_count);
    if let Some(existing) = kids
        .iter_mut()
        .find(|c| &c.typ == b"sbgp" && c.payload.len() >= 8 && &c.payload[4..8] == b"roll")
    {
        existing.payload = sbgp_atom.payload;
    } else {
        kids.push(sbgp_atom);
    }
}

fn rebuild_stsc_haze_tail(stbl: &mut Atom, chunk_count: u32, switch_to_alt: bool) -> Result<()> {
    let mut runs = stsc_runs(stbl)?;
    let last = runs
        .last()
        .copied()
        .ok_or_else(|| X1tError::FileOrPatch("audio stsc table is empty".into()))?;
    if !(last.1 == 1 && last.2 == 1) {
        runs.push((chunk_count + 1, 1, 1));
    }
    if switch_to_alt {
        runs.push((chunk_count + 1 + APPENDED_CHUNK_SIZES.0, 1, 2));
    }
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
    Ok(())
}

fn mdat_header_len(f: &mut File, offset: u64, size: u64) -> Result<u64> {
    let mut hdr = [0u8; 8];
    f.seek(SeekFrom::Start(offset))?;
    f.read_exact(&mut hdr)?;
    let s32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    if s32 == 1 && size >= 16 {
        Ok(16)
    } else {
        Ok(8)
    }
}

type MdatSpan = (u64, u64, u64);

fn collect_src_mdats(f: &mut File, structure: &Structure) -> Result<(Vec<MdatSpan>, u64)> {
    let mut map = Vec::new();
    let mut total_payload = 0u64;
    for b in structure.top.iter().filter(|b| &b.typ == b"mdat") {
        let hdr = mdat_header_len(f, b.offset, b.size)?;
        let plen = b
            .size
            .checked_sub(hdr)
            .ok_or_else(|| X1tError::FileOrPatch("malformed mdat box size".into()))?;
        map.push((b.offset + hdr, plen, total_payload));
        total_payload = total_payload
            .checked_add(plen)
            .ok_or_else(|| X1tError::FileOrPatch("mdat payload overflow".into()))?;
    }
    if map.is_empty() {
        return Err(X1tError::FileOrPatch("no mdat box found".into()));
    }
    Ok((map, total_payload))
}

const HAZE_CLEAN_AUDIO_INSERT_BYTES: u64 = 3_000_000;
const HAZE_MOVIE_TIMESCALE: u32 = 1000;

fn rescale_movie_ticks(ticks: u64, from_ts: u32, to_ts: u32) -> u64 {
    if from_ts == 0 || from_ts == to_ts {
        return ticks;
    }
    let num = u128::from(ticks) * u128::from(to_ts) + u128::from(from_ts / 2);
    (num / u128::from(from_ts)).min(u128::from(u64::MAX)) as u64
}

fn patch_mvhd_with_timescale(
    mvhd: &mut Atom,
    timescale: u32,
    duration: u64,
    next_track_id: u32,
) -> Result<()> {
    let ver = *mvhd
        .payload
        .first()
        .ok_or_else(|| X1tError::FileOrPatch("malformed mvhd".into()))?;
    match ver {
        0 => {
            write_u32(&mut mvhd.payload, 12, timescale)?;
            write_u32(
                &mut mvhd.payload,
                16,
                duration.min(u64::from(u32::MAX)) as u32,
            )?;
            write_u32(&mut mvhd.payload, 96, next_track_id)?;
            Ok(())
        }
        1 => {
            write_u32(&mut mvhd.payload, 20, timescale)?;
            write_u64(&mut mvhd.payload, 24, duration)?;
            write_u32(&mut mvhd.payload, 108, next_track_id)?;
            Ok(())
        }
        _ => Err(X1tError::FileOrPatch(format!(
            "unsupported mvhd version {ver}"
        ))),
    }
}

fn rescale_trak_movie_durations(trak: &mut Atom, from_ts: u32, to_ts: u32) -> Result<()> {
    if from_ts == 0 || from_ts == to_ts {
        return Ok(());
    }
    let old_dur = tkhd_duration(trak)?;
    let tid = tkhd_track_id(trak)?;
    patch_tkhd(
        trak.require_mut(b"tkhd")?,
        tid,
        rescale_movie_ticks(old_dur, from_ts, to_ts),
    )?;
    if let Some(elst) = trak.find_mut(b"edts").and_then(|e| e.find_mut(b"elst")) {
        let ver = *elst
            .payload
            .first()
            .ok_or_else(|| X1tError::FileOrPatch("malformed elst".into()))?;
        let count = read_u32(&elst.payload, 4)? as usize;
        let entry_len = if ver == 1 { 20usize } else { 12usize };
        for i in 0..count {
            let base = 8 + i * entry_len;
            if base + entry_len > elst.payload.len() {
                return Err(X1tError::FileOrPatch(
                    "elst entry table is truncated".into(),
                ));
            }
            if ver == 1 {
                let d = read_u64(&elst.payload, base)?;
                write_u64(
                    &mut elst.payload,
                    base,
                    rescale_movie_ticks(d, from_ts, to_ts),
                )?;
            } else if ver == 0 {
                let d = u64::from(read_u32(&elst.payload, base)?);
                write_u32(
                    &mut elst.payload,
                    base,
                    rescale_movie_ticks(d, from_ts, to_ts).min(u64::from(u32::MAX)) as u32,
                )?;
            }
        }
    }
    Ok(())
}

fn clear_video_compressorname(video: &mut Atom) -> Result<()> {
    let stsd = video
        .require_mut(b"mdia")?
        .require_mut(b"minf")?
        .require_mut(b"stbl")?
        .require_mut(b"stsd")?;
    let mut entries = stsd_entries(stsd)?;
    let mut p = Vec::with_capacity(stsd.payload.len());
    p.extend_from_slice(&stsd.payload[..4]);
    p.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for entry in &mut entries {
        if entry.body.len() >= 74 {
            entry.body[42..74].fill(0);
        }
        p.extend_from_slice(&entry.raw());
    }
    stsd.payload = p;
    Ok(())
}

fn video_compressorname_is_empty(video: &Atom) -> Result<bool> {
    let stsd = video
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?
        .require(b"stsd")?;
    let entries = stsd_entries(stsd)?;
    Ok(entries
        .iter()
        .all(|e| e.body.len() < 74 || e.body[42..74].iter().all(|&b| b == 0)))
}

fn map_src_offset(
    src_off: u64,
    src_mdats: &[MdatSpan],
    out_mdat_data_start: u64,
    split_rel: u64,
    clean_audio_len: u64,
) -> Result<u64> {
    for &(p_start, p_len, rel_out) in src_mdats {
        if src_off >= p_start && src_off < p_start.saturating_add(p_len) {
            let linear_rel = rel_out + (src_off - p_start);
            let adj = if linear_rel >= split_rel {
                linear_rel + clean_audio_len
            } else {
                linear_rel
            };
            return Ok(out_mdat_data_start + adj);
        }
    }
    Err(X1tError::FileOrPatch(format!(
        "chunk offset {src_off} falls outside source mdat payload"
    )))
}

fn find_haze_split_offset(
    structure: &Structure,
    src_mdats: &[MdatSpan],
    orig_mdat_payload_total: u64,
) -> Result<u64> {
    let mut intervals: Vec<(u64, u64)> = Vec::new();
    for trak in structure.moov.children.as_deref().unwrap_or(&[]) {
        if &trak.typ != b"trak" {
            continue;
        }
        let stbl = trak.require(b"mdia")?.require(b"minf")?.require(b"stbl")?;
        let offsets = read_chunk_offsets_vec(stbl)?;
        let sizes = read_sample_sizes_vec(stbl)?;
        let widths = chunk_widths(&stsc_runs(stbl)?, offsets.len())?;
        let mut s_idx = 0usize;
        for (chunk_off, (spc, _)) in offsets.into_iter().zip(widths) {
            let mut chunk_bytes = 0u64;
            for _ in 0..spc {
                if let Some(&sz) = sizes.get(s_idx) {
                    chunk_bytes += u64::from(sz);
                }
                s_idx += 1;
            }
            if let Some(&(p_start, p_len, rel_out)) = src_mdats
                .iter()
                .find(|&&(ps, pl, _)| chunk_off >= ps && chunk_off < ps.saturating_add(pl))
            {
                let start = rel_out + (chunk_off - p_start);
                let end = (start + chunk_bytes).min(rel_out + p_len);
                if end > start {
                    intervals.push((start, end));
                }
            }
        }
    }
    if intervals.is_empty() {
        return Ok(orig_mdat_payload_total);
    }
    intervals.sort_unstable_by_key(|&(s, _)| s);
    let mut safe_cuts: Vec<u64> = Vec::new();
    let (mut cur_s, mut cur_e) = intervals[0];
    for &(s, e) in &intervals[1..] {
        if s < cur_e {
            cur_e = cur_e.max(e);
        } else {
            safe_cuts.push(cur_e);
            cur_s = s;
            cur_e = e;
        }
    }
    let _ = cur_s;
    safe_cuts.push(cur_e);

    let target = if orig_mdat_payload_total >= HAZE_CLEAN_AUDIO_INSERT_BYTES {
        HAZE_CLEAN_AUDIO_INSERT_BYTES
    } else {
        orig_mdat_payload_total / 2
    };
    Ok(safe_cuts
        .iter()
        .copied()
        .find(|&cut| cut >= target && cut > 0 && cut <= orig_mdat_payload_total)
        .or_else(|| safe_cuts.last().copied())
        .unwrap_or(orig_mdat_payload_total))
}

fn shift_trak_offsets(
    trak: &mut Atom,
    src_mdats: &[MdatSpan],
    out_mdat_data_start: u64,
    split_rel: u64,
    clean_audio_len: u64,
    force_co64: bool,
) -> Result<()> {
    let stbl = trak
        .require_mut(b"mdia")?
        .require_mut(b"minf")?
        .require_mut(b"stbl")?;
    let offsets = read_chunk_offsets_vec(stbl)?;
    let shifted: Vec<u64> = offsets
        .into_iter()
        .map(|o| {
            map_src_offset(
                o,
                src_mdats,
                out_mdat_data_start,
                split_rel,
                clean_audio_len,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    write_chunk_offsets_vec(stbl, &shifted, force_co64)
}

#[allow(clippy::too_many_arguments)]
fn build_haze_moov(
    structure: &Structure,
    info: &ZilemSourceInfo,
    tag: &str,
    src_mdats: &[MdatSpan],
    out_mdat_data_start: u64,
    split_rel: u64,
    clean_audio_len: u64,
    silence_offset: u64,
    force_co64: bool,
) -> Result<(Atom, u64, u32)> {
    let mut moov = structure.moov.clone();
    let mvhd = moov.require(b"mvhd")?.clone();
    let (old_movie_timescale, old_movie_duration, old_next_track) = mvhd_info(&mvhd)?;
    let base_movie_duration = if is_indeterminate_movie_duration(&mvhd, old_movie_duration) {
        0
    } else {
        rescale_movie_ticks(
            old_movie_duration,
            old_movie_timescale,
            HAZE_MOVIE_TIMESCALE,
        )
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
    let orig_audio_id = tkhd_track_id(&audio)?;

    let mut used_ids: HashSet<u32> = info.track_ids.iter().copied().collect();
    let mut alloc_id = || -> u32 {
        let mut candidate = old_next_track.max(1);
        while used_ids.contains(&candidate) {
            candidate += 1;
        }
        used_ids.insert(candidate);
        candidate
    };
    let clone_id = alloc_id();
    let clean_id = alloc_id();
    let new_next_track = old_next_track.max(clone_id + 1).max(clean_id + 1);

    let new_media_duration = old_media_duration + (APPENDED_SAMPLES as u64) * AUDIO_FRAME_SAMPLES;
    let new_track_duration = (new_media_duration * u64::from(HAZE_MOVIE_TIMESCALE)
        + u64::from(info.audio_timescale)
        - 1)
        / u64::from(info.audio_timescale);

    // Shift video offsets into single output mdat; normalize timescale to 1000 ms & clear compressorname.
    shift_trak_offsets(
        &mut video,
        src_mdats,
        out_mdat_data_start,
        split_rel,
        clean_audio_len,
        force_co64,
    )?;
    rescale_trak_movie_durations(&mut video, old_movie_timescale, HAZE_MOVIE_TIMESCALE)?;
    clear_video_compressorname(&mut video)?;
    let entry = audio_sample_entry(&audio)?;
    let clean_audio_offset = out_mdat_data_start + split_rel;

    // Track 1 (first audio, separate contiguous stereo block inserted at a safe chunk boundary
    // ~3 MB after video[0] — matching Haze Classic official layout while avoiding EOF seek stalls).
    let mut clean_audio = audio.clone();
    rescale_trak_movie_durations(&mut clean_audio, old_movie_timescale, HAZE_MOVIE_TIMESCALE)?;
    let clean_audio_dur = tkhd_duration(&clean_audio)?;
    {
        let tkhd = clean_audio.require_mut(b"tkhd")?;
        patch_tkhd(tkhd, clean_id, clean_audio_dur)?;
        patch_tkhd_alt_group(tkhd, 1)?;
        let stbl = clean_audio
            .require_mut(b"mdia")?
            .require_mut(b"minf")?
            .require_mut(b"stbl")?;
        let stsd = stbl.require_mut(b"stsd")?;
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&entry.raw());
        stsd.payload = p;
        let stsc = stbl.require_mut(b"stsc")?;
        let mut sc = Vec::with_capacity(20);
        sc.extend_from_slice(&stsc.payload[..4]);
        sc.extend_from_slice(&1u32.to_be_bytes());
        sc.extend_from_slice(&1u32.to_be_bytes());
        sc.extend_from_slice(&(info.audio_samples as u32).to_be_bytes());
        sc.extend_from_slice(&1u32.to_be_bytes());
        stsc.payload = sc;
        write_chunk_offsets_vec(stbl, &[clean_audio_offset], force_co64)?;
        rebuild_audio_groups_single(stbl, info.audio_samples as u32);
    }

    // Track 2 (orig_id: interleaved + 17 silent 6-byte frames, stsd entry #2 = SL+SR PCE on last 8).
    let mut shifted_orig_offsets =
        read_chunk_offsets_vec(audio.require(b"mdia")?.require(b"minf")?.require(b"stbl")?)?
            .into_iter()
            .map(|o| {
                map_src_offset(
                    o,
                    src_mdats,
                    out_mdat_data_start,
                    split_rel,
                    clean_audio_len,
                )
            })
            .collect::<Result<Vec<_>>>()?;
    shifted_orig_offsets.reserve(APPENDED_SAMPLES);
    for i in 0..APPENDED_SAMPLES {
        shifted_orig_offsets.push(silence_offset + (i * SILENCE_FRAME.len()) as u64);
    }

    let build_tail_track = |track_id: u32, is_clone: bool| -> Result<Atom> {
        let mut trak = audio.clone();
        let tkhd = trak.require_mut(b"tkhd")?;
        patch_tkhd(tkhd, track_id, new_track_duration)?;
        patch_tkhd_alt_group(tkhd, 1)?;
        if let Some(elst) = trak.find_mut(b"edts").and_then(|e| e.find_mut(b"elst")) {
            patch_elst_entry(elst, new_track_duration, Some(0))?;
        }
        let mdia = trak.require_mut(b"mdia")?;
        patch_mdhd(mdia.require_mut(b"mdhd")?, new_media_duration)?;
        let stbl = mdia.require_mut(b"minf")?.require_mut(b"stbl")?;
        let stsd = stbl.require_mut(b"stsd")?;
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        if is_clone {
            p.extend_from_slice(&1u32.to_be_bytes());
            p.extend_from_slice(&entry.raw());
        } else {
            let alt = alternate_entry(&entry)?;
            p.extend_from_slice(&2u32.to_be_bytes());
            p.extend_from_slice(&entry.raw());
            p.extend_from_slice(&alt.raw());
        }
        stsd.payload = p;
        rebuild_stts_v1(stbl)?;
        rebuild_stsc_haze_tail(stbl, info.audio_chunks as u32, !is_clone)?;
        rebuild_stsz_v1(stbl)?;
        write_chunk_offsets_vec(stbl, &shifted_orig_offsets, force_co64)?;
        let total_samples = (info.audio_samples + APPENDED_SAMPLES) as u32;
        rebuild_audio_groups_single(stbl, total_samples);
        Ok(trak)
    };

    let orig_audio = build_tail_track(orig_audio_id, false)?;
    let clone_audio = build_tail_track(clone_id, true)?;

    let mut rebuilt = Vec::with_capacity(children.len() + 3);
    let mut replaced_video = false;
    let mut replaced_audio = false;
    for mut child in children {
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
                rebuilt.push(clean_audio.clone());
                rebuilt.push(orig_audio.clone());
                rebuilt.push(clone_audio.clone());
                replaced_audio = true;
                continue;
            }
            shift_trak_offsets(
                &mut child,
                src_mdats,
                out_mdat_data_start,
                split_rel,
                clean_audio_len,
                force_co64,
            )?;
            rescale_trak_movie_durations(&mut child, old_movie_timescale, HAZE_MOVIE_TIMESCALE)?;
        }
        rebuilt.push(child);
    }
    rebuilt.push(build_tag_metadata(tag));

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
    patch_mvhd_with_timescale(
        moov.require_mut(b"mvhd")?,
        HAZE_MOVIE_TIMESCALE,
        movie_duration,
        new_next_track,
    )?;
    Ok((moov, movie_duration, clean_id))
}

fn hash_sample_ranges(f: &mut File, ranges: &[(u64, u32)]) -> Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    for &(off, sz) in ranges {
        f.seek(SeekFrom::Start(off))?;
        let mut remaining = sz as usize;
        while remaining > 0 {
            let take = remaining.min(buf.len());
            f.read_exact(&mut buf[..take])?;
            h.update(&buf[..take]);
            remaining -= take;
        }
    }
    Ok(h.finalize_hex())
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

    let mut src_file = File::open(src)?;
    let (src_mdats, orig_mdat_payload_total) = collect_src_mdats(&mut src_file, &structure)?;
    let src_audio_trak = structure
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"))
        .ok_or_else(|| X1tError::FileOrPatch("no audio track found".into()))?;
    let src_audio_ranges = expand_sample_ranges(
        src_audio_trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let clean_audio_len: u64 = src_audio_ranges.iter().map(|&(_, sz)| u64::from(sz)).sum();
    let silence_len = (APPENDED_SAMPLES * SILENCE_FRAME.len()) as u64;
    let total_mdat_payload = clean_audio_len
        .checked_add(orig_mdat_payload_total)
        .and_then(|v| v.checked_add(silence_len))
        .ok_or_else(|| X1tError::FileOrPatch("output mdat size overflow".into()))?;
    let mdat_hdr_size: u64 = if total_mdat_payload + 8 > u64::from(u32::MAX) {
        16
    } else {
        8
    };
    let mdat_box_size = mdat_hdr_size + total_mdat_payload;

    let ftyp_bytes = if let Some(ftyp) = structure.top.iter().find(|b| &b.typ == b"ftyp") {
        read_exact_at(&mut src_file, ftyp.offset, ftyp.size as usize)?
    } else {
        Vec::new()
    };
    let free8: [u8; 8] = [0, 0, 0, 8, b'f', b'r', b'e', b'e'];

    let split_rel = find_haze_split_offset(&structure, &src_mdats, orig_mdat_payload_total)?;
    let mut force_co64 = false;
    let (moov_bytes, movie_duration, clean_id) = loop {
        let (draft_moov, _, _) = build_haze_moov(
            &structure,
            &info,
            tag,
            &src_mdats,
            0,
            split_rel,
            clean_audio_len,
            0,
            force_co64,
        )?;
        let draft_len = draft_moov.to_bytes().len() as u64;
        let out_mdat_data_start = ftyp_bytes.len() as u64 + draft_len + 8 + mdat_hdr_size;
        let max_offset = out_mdat_data_start + total_mdat_payload;
        if !force_co64 && max_offset > u64::from(u32::MAX) {
            force_co64 = true;
            continue;
        }
        let silence_offset = out_mdat_data_start + clean_audio_len + orig_mdat_payload_total;
        let (final_moov, movie_dur, cid) = build_haze_moov(
            &structure,
            &info,
            tag,
            &src_mdats,
            out_mdat_data_start,
            split_rel,
            clean_audio_len,
            silence_offset,
            force_co64,
        )?;
        let bytes = final_moov.to_bytes();
        if bytes.len() as u64 != draft_len {
            return Err(X1tError::FileOrPatch(
                "Haze moov size changed during offset fixup".into(),
            ));
        }
        break (bytes, movie_dur, cid);
    };

    let output_size =
        ftyp_bytes.len() as u64 + moov_bytes.len() as u64 + free8.len() as u64 + mdat_box_size;
    let total_copy = clean_audio_len
        .saturating_add(orig_mdat_payload_total)
        .max(1);

    let write_res = (|| -> Result<()> {
        let mut writer = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .read(true)
            .open(out)?;
        if !ftyp_bytes.is_empty() {
            writer.write_all(&ftyp_bytes)?;
        }
        writer.write_all(&moov_bytes)?;
        writer.write_all(&free8)?;
        if mdat_hdr_size == 16 {
            writer.write_all(&1u32.to_be_bytes())?;
            writer.write_all(b"mdat")?;
            writer.write_all(&mdat_box_size.to_be_bytes())?;
        } else {
            writer.write_all(&(mdat_box_size as u32).to_be_bytes())?;
            writer.write_all(b"mdat")?;
        }

        let mut buf = vec![0u8; COPY_CHUNK];
        let mut copied = 0u64;
        let mut inserted_clean = false;
        let copy_span = |src_f: &mut File,
                         dst_f: &mut File,
                         off: u64,
                         mut rem: u64,
                         buf: &mut [u8],
                         copied: &mut u64,
                         ev: &mut FEv|
         -> Result<()> {
            src_f.seek(SeekFrom::Start(off))?;
            while rem > 0 {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err(X1tError::Cancelled);
                }
                let take = (rem as usize).min(buf.len());
                src_f.read_exact(&mut buf[..take])?;
                dst_f.write_all(&buf[..take])?;
                rem -= take as u64;
                *copied += take as u64;
                ev(ZilemEvent::Progress(
                    (0.95 * (*copied as f64 / total_copy as f64)).clamp(0.0, 0.95),
                ));
            }
            Ok(())
        };

        let mut merged_runs: Vec<(u64, u64)> = Vec::new();
        for &(off, sz) in &src_audio_ranges {
            let len = u64::from(sz);
            if let Some(last) = merged_runs.last_mut() {
                if last.0 + last.1 == off {
                    last.1 += len;
                    continue;
                }
            }
            merged_runs.push((off, len));
        }

        let mut linear_written = 0u64;
        for &(p_start, p_len, _) in &src_mdats {
            if !inserted_clean && split_rel >= linear_written && split_rel <= linear_written + p_len
            {
                let before = split_rel - linear_written;
                if before > 0 {
                    copy_span(
                        &mut src_file,
                        &mut writer,
                        p_start,
                        before,
                        &mut buf,
                        &mut copied,
                        &mut on_event,
                    )?;
                }
                for &(a_off, a_len) in &merged_runs {
                    copy_span(
                        &mut src_file,
                        &mut writer,
                        a_off,
                        a_len,
                        &mut buf,
                        &mut copied,
                        &mut on_event,
                    )?;
                }
                inserted_clean = true;
                let after = p_len - before;
                if after > 0 {
                    copy_span(
                        &mut src_file,
                        &mut writer,
                        p_start + before,
                        after,
                        &mut buf,
                        &mut copied,
                        &mut on_event,
                    )?;
                }
            } else {
                copy_span(
                    &mut src_file,
                    &mut writer,
                    p_start,
                    p_len,
                    &mut buf,
                    &mut copied,
                    &mut on_event,
                )?;
            }
            linear_written += p_len;
        }
        if !inserted_clean {
            for &(a_off, a_len) in &merged_runs {
                copy_span(
                    &mut src_file,
                    &mut writer,
                    a_off,
                    a_len,
                    &mut buf,
                    &mut copied,
                    &mut on_event,
                )?;
            }
        }

        for _ in 0..APPENDED_SAMPLES {
            writer.write_all(&SILENCE_FRAME)?;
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
        "[HAZE] faststart 3-audio (split@{split_rel}): {} video samples, clean track id={clean_id} ({} samples) + {} tail samples, tag '{tag}'",
        info.video_samples, info.audio_samples, APPENDED_SAMPLES
    )));

    Ok(ZilemStats {
        source_size: structure.size,
        output_size,
        moov_size: moov_bytes.len(),
        video_samples: info.video_samples,
        audio_samples_before: info.audio_samples,
        audio_samples_after: info.audio_samples + APPENDED_SAMPLES,
        audio_chunks_before: info.audio_chunks,
        audio_chunks_after: info.audio_chunks + APPENDED_SAMPLES,
        new_track_id: Some(clean_id),
        movie_duration,
        tag: tag.to_string(),
        trailer: Vec::new(),
    })
}

pub fn verify_haze_output(src: &Path, out: &Path, tag: &str) -> Result<()> {
    let src_s = read_structure(src)?;
    let src_info = validate_source(&src_s, src)?;
    let tgt_s = read_structure(out)?;

    let has_ftyp = src_s.top.iter().any(|b| &b.typ == b"ftyp");
    let top_types: Vec<&[u8; 4]> = tgt_s.top.iter().map(|b| &b.typ).collect();
    let expected_types: Vec<&[u8; 4]> = if has_ftyp {
        vec![b"ftyp", b"moov", b"free", b"mdat"]
    } else {
        vec![b"moov", b"free", b"mdat"]
    };
    if top_types != expected_types {
        return Err(X1tError::FileOrPatch(
            "Haze output top-level layout must be ftyp -> moov -> free(8) -> mdat".into(),
        ));
    }
    let free_box = tgt_s
        .top
        .iter()
        .find(|b| &b.typ == b"free")
        .ok_or_else(|| X1tError::FileOrPatch("Haze output missing free(8) box".into()))?;
    if free_box.size != 8 {
        return Err(X1tError::FileOrPatch(format!(
            "Haze free box size {} != 8",
            free_box.size
        )));
    }
    if tag_text_in_video(&tgt_s.moov).as_deref() != Some(tag) {
        return Err(X1tError::FileOrPatch(
            "Haze movie-level tag mismatch".into(),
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
    if v_traks.len() != 1 || a_traks.len() != 3 {
        return Err(X1tError::FileOrPatch(format!(
            "Haze output track count mismatch: video={}, audio={} (expected 1, 3)",
            v_traks.len(),
            a_traks.len()
        )));
    }

    for (i, t) in a_traks.iter().enumerate() {
        if tkhd_alt_group(t)? != 1 {
            return Err(X1tError::FileOrPatch(format!(
                "Haze audio track {} alternate_group != 1",
                i + 1
            )));
        }
    }
    let (out_movie_ts, _, next_track_id) = mvhd_info(tgt_s.moov.require(b"mvhd")?)?;
    if out_movie_ts != HAZE_MOVIE_TIMESCALE {
        return Err(X1tError::FileOrPatch(format!(
            "Haze mvhd timescale {out_movie_ts} != {HAZE_MOVIE_TIMESCALE}"
        )));
    }
    if !video_compressorname_is_empty(v_traks[0])? {
        return Err(X1tError::FileOrPatch(
            "Haze video compressorname was not cleared".into(),
        ));
    }
    let max_tid = traks
        .iter()
        .map(|t| tkhd_track_id(t))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .max()
        .unwrap_or(0);
    if next_track_id <= max_tid {
        return Err(X1tError::FileOrPatch(
            "Haze mvhd next_track_id does not exceed allocated track IDs".into(),
        ));
    }

    let clean_stbl = a_traks[0]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    let orig_stbl = a_traks[1]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    let clone_stbl = a_traks[2]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;

    let clean_entries = stsd_entries(clean_stbl.require(b"stsd")?)?;
    let orig_entries = stsd_entries(orig_stbl.require(b"stsd")?)?;
    let clone_entries = stsd_entries(clone_stbl.require(b"stsd")?)?;
    if clean_entries.len() != 1 || orig_entries.len() != 2 || clone_entries.len() != 1 {
        return Err(X1tError::FileOrPatch(
            "Haze audio stsd entry counts mismatch (expected 1, 2, 1)".into(),
        ));
    }
    if esds_audio_specific_config(&orig_entries[1])? != NEW_TRACK_DESCRIPTION {
        return Err(X1tError::FileOrPatch(
            "Haze alternate stsd descriptor mismatch".into(),
        ));
    }
    if a_traks[1]
        .find(b"edts")
        .and_then(|e| e.find(b"elst"))
        .is_some()
        && elst_first_media_time(a_traks[1]) != Some(0)
    {
        return Err(X1tError::FileOrPatch(
            "Haze track 2 elst media_time != 0".into(),
        ));
    }
    if a_traks[2]
        .find(b"edts")
        .and_then(|e| e.find(b"elst"))
        .is_some()
        && elst_first_media_time(a_traks[2]) != Some(0)
    {
        return Err(X1tError::FileOrPatch(
            "Haze track 3 elst media_time != 0".into(),
        ));
    }

    let clean_sizes = read_sample_sizes_vec(clean_stbl)?;
    let orig_sizes = read_sample_sizes_vec(orig_stbl)?;
    let clone_sizes = read_sample_sizes_vec(clone_stbl)?;
    let expected_tail_samples = src_info.audio_samples + APPENDED_SAMPLES;
    if clean_sizes.len() != src_info.audio_samples
        || orig_sizes.len() != expected_tail_samples
        || clone_sizes != orig_sizes
    {
        return Err(X1tError::FileOrPatch(
            "Haze audio sample counts mismatch".into(),
        ));
    }
    let clean_offs = read_chunk_offsets_vec(clean_stbl)?;
    let orig_offs = read_chunk_offsets_vec(orig_stbl)?;
    let clone_offs = read_chunk_offsets_vec(clone_stbl)?;
    let mdat_box = tgt_s
        .top
        .iter()
        .find(|b| &b.typ == b"mdat")
        .ok_or_else(|| X1tError::FileOrPatch("Haze output missing mdat box".into()))?;
    let mut t_f_hdr = File::open(out)?;
    let mdat_data_start =
        mdat_box.offset + mdat_header_len(&mut t_f_hdr, mdat_box.offset, mdat_box.size)?;
    if clean_offs.len() != 1 || clean_offs[0] < mdat_data_start || orig_offs != clone_offs {
        return Err(X1tError::FileOrPatch(
            "Haze audio chunk offset layout mismatch".into(),
        ));
    }

    // Verify clean track contiguous block does not overlap video/orig chunks.
    let clean_start = clean_offs[0];
    let clean_end = clean_start + clean_sizes.iter().map(|&s| u64::from(s)).sum::<u64>();
    let tgt_v_ranges = expand_sample_ranges(
        v_traks[0]
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    if tgt_v_ranges
        .iter()
        .any(|&(o, sz)| o < clean_end && o + u64::from(sz) > clean_start)
    {
        return Err(X1tError::FileOrPatch(
            "Haze clean audio block overlaps video samples".into(),
        ));
    }
    let tgt_orig_ranges = expand_sample_ranges(orig_stbl)?;
    if tgt_orig_ranges
        .iter()
        .any(|&(o, sz)| o < clean_end && o + u64::from(sz) > clean_start)
    {
        return Err(X1tError::FileOrPatch(
            "Haze clean audio block overlaps track 2 samples".into(),
        ));
    }

    // Verify byte-exact video & audio payloads and trailing 17×SILENCE_FRAME.
    let mut s_f = File::open(src)?;
    let mut t_f = File::open(out)?;
    if let Some(ftyp) = src_s.top.iter().find(|b| &b.typ == b"ftyp") {
        let s_ftyp = read_exact_at(&mut s_f, ftyp.offset, ftyp.size as usize)?;
        let t_ftyp = read_exact_at(&mut t_f, 0, ftyp.size as usize)?;
        if s_ftyp != t_ftyp {
            return Err(X1tError::FileOrPatch("ftyp box changed".into()));
        }
    }
    let src_v_trak = src_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"vide"))
        .ok_or_else(|| X1tError::FileOrPatch("source video track missing".into()))?;
    let src_a_trak = src_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"))
        .ok_or_else(|| X1tError::FileOrPatch("source audio track missing".into()))?;
    let src_v_ranges = expand_sample_ranges(
        src_v_trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let src_a_ranges = expand_sample_ranges(
        src_a_trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let tgt_clean_ranges = expand_sample_ranges(clean_stbl)?;
    if hash_sample_ranges(&mut s_f, &src_v_ranges)? != hash_sample_ranges(&mut t_f, &tgt_v_ranges)?
    {
        return Err(X1tError::FileOrPatch("Haze video payload changed".into()));
    }
    let src_a_hash = hash_sample_ranges(&mut s_f, &src_a_ranges)?;
    if src_a_hash != hash_sample_ranges(&mut t_f, &tgt_clean_ranges)? {
        return Err(X1tError::FileOrPatch(
            "Haze clean audio track payload mismatch".into(),
        ));
    }
    if src_a_hash != hash_sample_ranges(&mut t_f, &tgt_orig_ranges[..src_info.audio_samples])? {
        return Err(X1tError::FileOrPatch(
            "Haze track 2 base audio payload mismatch".into(),
        ));
    }

    let silence_bytes_len = APPENDED_SAMPLES * SILENCE_FRAME.len();
    let tail = read_exact_at(
        &mut t_f,
        tgt_s.size - silence_bytes_len as u64,
        silence_bytes_len,
    )?;
    for i in 0..APPENDED_SAMPLES {
        if tail[i * 6..(i + 1) * 6] != SILENCE_FRAME {
            return Err(X1tError::FileOrPatch(
                "Haze trailing silence frames are not intact".into(),
            ));
        }
    }
    Ok(())
}

/// Rewrite clone track `stsc` so every run references `desc_idx = 2` (`NEW_TRACK_DESCRIPTION`)
/// and trailing 1-sample silent chunks stay coalesced onto `desc_idx = 2`.
fn rebuild_stsc_zilem_v2_clone(stbl: &mut Atom, chunk_count: u32) -> Result<()> {
    let orig_runs = stsc_runs(stbl)?;
    let mut runs: Vec<(u32, u32, u32)> = Vec::with_capacity(orig_runs.len() + 1);
    for (fc, spc, _) in orig_runs {
        if runs.last().is_some_and(|&(_, ls, _)| ls == spc) {
            continue;
        }
        runs.push((fc, spc, 2));
    }
    if runs.last().is_none_or(|&(_, ls, _)| ls != 1) {
        runs.push((chunk_count + 1, 1, 2));
    }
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
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_zilem_v2_moov(
    structure: &Structure,
    info: &ZilemSourceInfo,
    tool_tag: &[u8],
    src_mdats: &[MdatSpan],
    orig_mdat_payload_total: u64,
    out_mdat_data_start: u64,
    silence_offset: u64,
    clean_audio_offset: u64,
    force_co64: bool,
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
    let orig_audio_id = tkhd_track_id(&audio)?;

    let mut used_ids: HashSet<u32> = info.track_ids.iter().copied().collect();
    let mut alloc_id = || -> u32 {
        let mut candidate = old_next_track.max(1);
        while used_ids.contains(&candidate) {
            candidate += 1;
        }
        used_ids.insert(candidate);
        candidate
    };
    let clone_id = alloc_id();
    let clean_id = alloc_id();
    let new_next_track = old_next_track.max(clone_id + 1).max(clean_id + 1);

    let new_media_duration = old_media_duration + (APPENDED_SAMPLES as u64) * AUDIO_FRAME_SAMPLES;
    let new_track_duration = ((u128::from(new_media_duration) * u128::from(movie_timescale)
        + u128::from(info.audio_timescale - 1))
        / u128::from(info.audio_timescale))
    .min(u128::from(u64::MAX)) as u64;

    shift_trak_offsets(
        &mut video,
        src_mdats,
        out_mdat_data_start,
        orig_mdat_payload_total,
        0,
        force_co64,
    )?;
    clear_video_compressorname(&mut video)?;
    apply_video_tag_raw(&mut video, tool_tag);

    let entry = audio_sample_entry(&audio)?;
    let alt = alternate_entry(&entry)?;

    // Track 1 (clean_id, 0:a:0): contiguous copy appended after the silence frames inside mdat.
    let mut clean_audio = audio.clone();
    let clean_audio_dur = tkhd_duration(&clean_audio)?;
    {
        let tkhd = clean_audio.require_mut(b"tkhd")?;
        patch_tkhd(tkhd, clean_id, clean_audio_dur)?;
        patch_tkhd_alt_group(tkhd, 1)?;
        let stbl = clean_audio
            .require_mut(b"mdia")?
            .require_mut(b"minf")?
            .require_mut(b"stbl")?;
        let stsd = stbl.require_mut(b"stsd")?;
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&entry.raw());
        stsd.payload = p;
        let stsc = stbl.require_mut(b"stsc")?;
        let mut sc = Vec::with_capacity(20);
        sc.extend_from_slice(&stsc.payload[..4]);
        sc.extend_from_slice(&1u32.to_be_bytes());
        sc.extend_from_slice(&1u32.to_be_bytes());
        sc.extend_from_slice(&(info.audio_samples as u32).to_be_bytes());
        sc.extend_from_slice(&1u32.to_be_bytes());
        stsc.payload = sc;
        write_chunk_offsets_vec(stbl, &[clean_audio_offset], force_co64)?;
        rebuild_audio_groups_single(stbl, info.audio_samples as u32);
    }

    let mut shifted_orig_offsets =
        read_chunk_offsets_vec(audio.require(b"mdia")?.require(b"minf")?.require(b"stbl")?)?
            .into_iter()
            .map(|o| {
                map_src_offset(
                    o,
                    src_mdats,
                    out_mdat_data_start,
                    orig_mdat_payload_total,
                    0,
                )
            })
            .collect::<Result<Vec<_>>>()?;
    shifted_orig_offsets.reserve(APPENDED_SAMPLES);
    for i in 0..APPENDED_SAMPLES {
        shifted_orig_offsets.push(silence_offset + (i * SILENCE_FRAME.len()) as u64);
    }

    let build_tail_track = |track_id: u32, is_clone: bool| -> Result<Atom> {
        let mut trak = audio.clone();
        let tkhd = trak.require_mut(b"tkhd")?;
        patch_tkhd(tkhd, track_id, new_track_duration)?;
        patch_tkhd_alt_group(tkhd, 1)?;
        if let Some(elst) = trak.find_mut(b"edts").and_then(|e| e.find_mut(b"elst")) {
            patch_elst_entry(elst, new_track_duration, Some(0))?;
        }
        let mdia = trak.require_mut(b"mdia")?;
        patch_mdhd(mdia.require_mut(b"mdhd")?, new_media_duration)?;
        let stbl = mdia.require_mut(b"minf")?.require_mut(b"stbl")?;
        let stsd = stbl.require_mut(b"stsd")?;
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&2u32.to_be_bytes());
        p.extend_from_slice(&entry.raw());
        p.extend_from_slice(&alt.raw());
        stsd.payload = p;
        rebuild_stts_v1(stbl)?;
        if is_clone {
            rebuild_stsc_zilem_v2_clone(stbl, info.audio_chunks as u32)?;
        } else {
            rebuild_stsc_haze_tail(stbl, info.audio_chunks as u32, true)?;
        }
        rebuild_stsz_v1(stbl)?;
        write_chunk_offsets_vec(stbl, &shifted_orig_offsets, force_co64)?;
        let total_samples = (info.audio_samples + APPENDED_SAMPLES) as u32;
        rebuild_audio_groups_single(stbl, total_samples);
        Ok(trak)
    };

    let orig_audio = build_tail_track(orig_audio_id, false)?;
    let clone_audio = build_tail_track(clone_id, true)?;

    let mut rebuilt = Vec::with_capacity(children.len() + 2);
    let mut replaced_video = false;
    let mut replaced_audio = false;
    for mut child in children {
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
                rebuilt.push(clean_audio.clone());
                rebuilt.push(orig_audio.clone());
                rebuilt.push(clone_audio.clone());
                replaced_audio = true;
                continue;
            }
            shift_trak_offsets(
                &mut child,
                src_mdats,
                out_mdat_data_start,
                orig_mdat_payload_total,
                0,
                force_co64,
            )?;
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
    Ok((moov, movie_duration, clean_id))
}

/// Shared Zilem v2 container patcher (used by `zilem` and `x1t-haze` direct mode) matching
/// `hny2027_promo_9x16_x1tblur_zilem.mp4` (Dec 29): non-faststart single-`mdat` layout preserving
/// prefix boxes (old `moov` turned into `free`), appending `18 × SILENCE_FRAME` (17 indexed + 1
/// spacer) + contiguous clean audio copy inside `mdat`, and writing a rebuilt `moov` at EOF with
/// 3 audio tracks (`[clean_id, orig_id, clone_id]`, `alt_group = 1`, `stsd` counts `(1, 2, 2)`,
/// `clone_id` reading `desc_idx = 2` for all chunks) and raw `tool_tag` (no trailing `\0`) inside
/// the video `trak` `©too` box.
pub fn build_zilem_v2<FEv>(
    src: &Path,
    out: &Path,
    tool_tag: &[u8],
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

    let mut src_file = File::open(src)?;
    let (src_mdats, orig_mdat_payload_total) = collect_src_mdats(&mut src_file, &structure)?;
    let first_mdat_offset = structure
        .top
        .iter()
        .find(|b| &b.typ == b"mdat")
        .ok_or_else(|| X1tError::FileOrPatch("no mdat box found".into()))?
        .offset;
    let prefix_len = first_mdat_offset;

    let src_audio_trak = structure
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"))
        .ok_or_else(|| X1tError::FileOrPatch("no audio track found".into()))?;
    let src_audio_ranges = expand_sample_ranges(
        src_audio_trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let clean_audio_len: u64 = src_audio_ranges.iter().map(|&(_, sz)| u64::from(sz)).sum();
    let silence_len = (ZILEM_V2_SILENCE_TOTAL * SILENCE_FRAME.len()) as u64;
    let total_mdat_payload = orig_mdat_payload_total
        .checked_add(silence_len)
        .and_then(|v| v.checked_add(clean_audio_len))
        .ok_or_else(|| X1tError::FileOrPatch("output mdat size overflow".into()))?;
    let mdat_hdr_size: u64 = if total_mdat_payload + 8 > u64::from(u32::MAX) {
        16
    } else {
        8
    };
    let mdat_box_size = mdat_hdr_size + total_mdat_payload;
    let out_mdat_data_start = prefix_len + mdat_hdr_size;
    let silence_offset = out_mdat_data_start + orig_mdat_payload_total;
    let clean_audio_offset = silence_offset + silence_len;
    let force_co64 = out_mdat_data_start + total_mdat_payload > u64::from(u32::MAX);

    let (moov, movie_duration, clean_id) = build_zilem_v2_moov(
        &structure,
        &info,
        tool_tag,
        &src_mdats,
        orig_mdat_payload_total,
        out_mdat_data_start,
        silence_offset,
        clean_audio_offset,
        force_co64,
    )?;
    let moov_bytes = moov.to_bytes();
    let output_size = prefix_len + mdat_box_size + moov_bytes.len() as u64;
    let total_copy = prefix_len
        .saturating_add(orig_mdat_payload_total)
        .saturating_add(clean_audio_len)
        .max(1);

    let write_res = (|| -> Result<()> {
        let mut writer = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .read(true)
            .open(out)?;
        let mut buf = vec![0u8; COPY_CHUNK];
        let mut copied = 0u64;
        let copy_span = |src_f: &mut File,
                         dst_f: &mut File,
                         off: u64,
                         mut rem: u64,
                         buf: &mut [u8],
                         copied: &mut u64,
                         ev: &mut FEv|
         -> Result<()> {
            src_f.seek(SeekFrom::Start(off))?;
            while rem > 0 {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err(X1tError::Cancelled);
                }
                let take = (rem as usize).min(buf.len());
                src_f.read_exact(&mut buf[..take])?;
                dst_f.write_all(&buf[..take])?;
                rem -= take as u64;
                *copied += take as u64;
                ev(ZilemEvent::Progress(
                    (0.95 * (*copied as f64 / total_copy as f64)).clamp(0.0, 0.95),
                ));
            }
            Ok(())
        };

        // Preserve prefix boxes before first mdat; flip any source moov box header to free.
        if prefix_len > 0 {
            copy_span(
                &mut src_file,
                &mut writer,
                0,
                prefix_len,
                &mut buf,
                &mut copied,
                &mut on_event,
            )?;
            if structure.moov_offset < first_mdat_offset {
                writer.seek(SeekFrom::Start(structure.moov_offset + 4))?;
                writer.write_all(b"free")?;
                writer.seek(SeekFrom::Start(prefix_len))?;
            }
        }

        if mdat_hdr_size == 16 {
            writer.write_all(&1u32.to_be_bytes())?;
            writer.write_all(b"mdat")?;
            writer.write_all(&mdat_box_size.to_be_bytes())?;
        } else {
            writer.write_all(&(mdat_box_size as u32).to_be_bytes())?;
            writer.write_all(b"mdat")?;
        }

        for &(p_start, p_len, _) in &src_mdats {
            copy_span(
                &mut src_file,
                &mut writer,
                p_start,
                p_len,
                &mut buf,
                &mut copied,
                &mut on_event,
            )?;
        }

        for _ in 0..ZILEM_V2_SILENCE_TOTAL {
            writer.write_all(&SILENCE_FRAME)?;
        }

        let mut merged_runs: Vec<(u64, u64)> = Vec::new();
        for &(off, sz) in &src_audio_ranges {
            let len = u64::from(sz);
            if let Some(last) = merged_runs.last_mut() {
                if last.0 + last.1 == off {
                    last.1 += len;
                    continue;
                }
            }
            merged_runs.push((off, len));
        }
        for &(a_off, a_len) in &merged_runs {
            copy_span(
                &mut src_file,
                &mut writer,
                a_off,
                a_len,
                &mut buf,
                &mut copied,
                &mut on_event,
            )?;
        }

        writer.write_all(&moov_bytes)?;
        writer.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(out);
        return Err(err);
    }

    let tag_label = String::from_utf8_lossy(tool_tag).into_owned();
    on_event(ZilemEvent::Progress(1.0));
    on_event(ZilemEvent::Log(&format!(
        "[ZILEM-V2] single-mdat 3-audio: {} video samples, clean track id={clean_id} ({} samples) + {} indexed/{} written silence frames, tag '{tag_label}'",
        info.video_samples, info.audio_samples, APPENDED_SAMPLES, ZILEM_V2_SILENCE_TOTAL
    )));

    Ok(ZilemStats {
        source_size: structure.size,
        output_size,
        moov_size: moov_bytes.len(),
        video_samples: info.video_samples,
        audio_samples_before: info.audio_samples,
        audio_samples_after: info.audio_samples + APPENDED_SAMPLES,
        audio_chunks_before: info.audio_chunks,
        audio_chunks_after: info.audio_chunks + APPENDED_SAMPLES,
        new_track_id: Some(clean_id),
        movie_duration,
        tag: tag_label,
        trailer: Vec::new(),
    })
}

fn validate_video_only_for_ultra(structure: &Structure) -> Result<(usize, Vec<u32>)> {
    let traks: Vec<&Atom> = structure
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|c| &c.typ == b"trak")
        .collect();
    let mut video_traks = Vec::new();
    let mut track_ids = Vec::with_capacity(traks.len());
    for trak in &traks {
        track_ids.push(tkhd_track_id(trak)?);
        if &handler_type(trak)? == b"vide" {
            video_traks.push(*trak);
        }
    }
    if video_traks.len() != 1 {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Zilem ULTRA supports one video track; found {}",
            video_traks.len()
        )));
    }
    let stbl = video_traks[0]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    let entries = stsd_entries(stbl.require(b"stsd")?)?;
    if entries.is_empty() {
        return Err(X1tError::FileOrPatch(
            "video track has no sample description".into(),
        ));
    }
    if !matches!(
        &entries[0].typ,
        b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"av01"
    ) {
        return Err(X1tError::FileOrPatch(format!(
            "X1T Zilem ULTRA requires an H.264, H.265 (HEVC), or AV1 video track; found '{}'",
            String::from_utf8_lossy(&entries[0].typ)
        )));
    }
    let stsz = stbl.require(b"stsz")?;
    let video_sample_size = read_u32(&stsz.payload, 4)?;
    let video_samples = read_u32(&stsz.payload, 8)? as usize;
    if video_sample_size != 0 || video_samples < 1 {
        return Err(X1tError::FileOrPatch(
            "video track has an unsupported sample table".into(),
        ));
    }
    Ok((video_samples, track_ids))
}

fn rewrite_stsc_all_desc2(stbl: &mut Atom) -> Result<()> {
    let orig_runs = stsc_runs(stbl)?;
    let mut runs: Vec<(u32, u32, u32)> = Vec::with_capacity(orig_runs.len());
    for (fc, spc, _) in orig_runs {
        if runs.last().is_some_and(|&(_, ls, _)| ls == spc) {
            continue;
        }
        runs.push((fc, spc, 2));
    }
    if runs.is_empty() {
        return Err(X1tError::FileOrPatch("audio track has no chunks".into()));
    }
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
    Ok(())
}

fn strip_entry_child_boxes(body: &[u8], start: usize, drop_types: &[&[u8; 4]]) -> Vec<u8> {
    if body.len() < start {
        return body.to_vec();
    }
    let mut out = Vec::with_capacity(body.len());
    out.extend_from_slice(&body[..start]);
    let mut pos = start;
    while pos + 8 <= body.len() {
        let Ok((size, typ, _)) = read_header(body, pos, body.len()) else {
            out.extend_from_slice(&body[pos..]);
            return out;
        };
        if !drop_types.contains(&&typ) {
            out.extend_from_slice(&body[pos..pos + size]);
        }
        pos += size;
    }
    if pos < body.len() {
        out.extend_from_slice(&body[pos..]);
    }
    out
}

fn entry_has_child_box(body: &[u8], start: usize, typ: &[u8; 4]) -> bool {
    find_child_box(body, start, typ).is_some()
}

fn sanitize_ultra_video_stsd(video: &mut Atom) -> Result<()> {
    let stsd = video
        .require_mut(b"mdia")?
        .require_mut(b"minf")?
        .require_mut(b"stbl")?
        .require_mut(b"stsd")?;
    let mut entries = stsd_entries(stsd)?;
    let mut p = Vec::with_capacity(stsd.payload.len());
    p.extend_from_slice(&stsd.payload[..4]);
    p.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for entry in &mut entries {
        if entry.body.len() >= 74 {
            entry.body[42..74].fill(0);
        }
        if entry.body.len() >= 78 {
            entry.body = strip_entry_child_boxes(&entry.body, 78, &[b"pasp", b"btrt"]);
        }
        p.extend_from_slice(&entry.raw());
    }
    stsd.payload = p;
    Ok(())
}

fn clean_audio_entry_ultra(entry: &StsdEntry) -> StsdEntry {
    StsdEntry {
        typ: entry.typ,
        body: strip_entry_child_boxes(&entry.body, 28, &[b"btrt"]),
    }
}

fn alternate_entry_ultra(entry: &StsdEntry) -> Result<StsdEntry> {
    let clean = clean_audio_entry_ultra(entry);
    let (offset, size) = find_child_box(&clean.body, 28, b"esds")
        .ok_or_else(|| X1tError::FileOrPatch("AAC sample entry has no esds box".into()))?;
    let esds = &clean.body[offset..offset + size];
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
    let br_bytes = ZILEM_ULTRA_ALT_BITRATE.to_be_bytes();
    let mut new_decoder_payload = payload4[..13].to_vec();
    new_decoder_payload[5..9].copy_from_slice(&br_bytes);
    new_decoder_payload[9..13].copy_from_slice(&br_bytes);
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

    let mut new_body =
        Vec::with_capacity(clean.body.len() - size + new_esds.len() + ZILEM_ULTRA_ALT_BTRT.len());
    new_body.extend_from_slice(&clean.body[..offset]);
    new_body.extend_from_slice(&new_esds);
    new_body.extend_from_slice(&clean.body[offset + size..]);
    new_body.extend_from_slice(&ZILEM_ULTRA_ALT_BTRT);
    Ok(StsdEntry {
        typ: clean.typ,
        body: new_body,
    })
}

fn find_ultra_dup_split_offset(
    structure: &Structure,
    src_mdats: &[MdatSpan],
    orig_mdat_payload_total: u64,
    dup_ranges: &[(u64, u32)],
) -> Result<u64> {
    let Some(&(last_off, last_sz)) = dup_ranges.last() else {
        return Ok(orig_mdat_payload_total);
    };
    let target = map_src_offset(last_off, src_mdats, 0, orig_mdat_payload_total, 0)?
        .saturating_add(u64::from(last_sz));

    let mut intervals: Vec<(u64, u64)> = Vec::new();
    for trak in structure.moov.children.as_deref().unwrap_or(&[]) {
        if &trak.typ != b"trak" {
            continue;
        }
        let stbl = trak.require(b"mdia")?.require(b"minf")?.require(b"stbl")?;
        let offsets = read_chunk_offsets_vec(stbl)?;
        let sizes = read_sample_sizes_vec(stbl)?;
        let widths = chunk_widths(&stsc_runs(stbl)?, offsets.len())?;
        let mut s_idx = 0usize;
        for (chunk_off, (spc, _)) in offsets.into_iter().zip(widths) {
            let mut chunk_bytes = 0u64;
            for _ in 0..spc {
                if let Some(&sz) = sizes.get(s_idx) {
                    chunk_bytes += u64::from(sz);
                }
                s_idx += 1;
            }
            if let Some(&(p_start, p_len, rel_out)) = src_mdats
                .iter()
                .find(|&&(ps, pl, _)| chunk_off >= ps && chunk_off < ps.saturating_add(pl))
            {
                let start = rel_out + (chunk_off - p_start);
                let end = (start + chunk_bytes).min(rel_out + p_len);
                if end > start {
                    intervals.push((start, end));
                }
            }
        }
    }
    if intervals.is_empty() {
        return Ok(orig_mdat_payload_total);
    }
    intervals.sort_unstable_by_key(|&(s, _)| s);
    let mut safe_cuts: Vec<u64> = Vec::new();
    let (_, mut cur_e) = intervals[0];
    for &(s, e) in &intervals[1..] {
        if s < cur_e {
            cur_e = cur_e.max(e);
        } else {
            safe_cuts.push(cur_e);
            cur_e = e;
        }
    }
    safe_cuts.push(cur_e);

    Ok(safe_cuts
        .iter()
        .copied()
        .find(|&cut| cut >= target && cut > 0 && cut <= orig_mdat_payload_total)
        .or_else(|| safe_cuts.last().copied())
        .unwrap_or(orig_mdat_payload_total))
}

#[allow(clippy::too_many_arguments)]
fn build_zilem_ultra_moov(
    structure: &Structure,
    audio_info: Option<&ZilemSourceInfo>,
    src_mdats: &[MdatSpan],
    out_mdat_data_start: u64,
    split_rel: u64,
    dup_count: usize,
    dup_len: u64,
    force_co64: bool,
) -> Result<(Atom, u64, Option<u32>)> {
    let mut moov = structure.moov.clone();
    let (_, movie_duration, old_next_track) = mvhd_info(moov.require(b"mvhd")?)?;
    let children = moov.children.take().unwrap_or_default();

    let mut clean_id_opt: Option<u32> = None;
    let mut new_next_track = old_next_track;
    let mut audio_pair: Option<(Atom, Atom)> = None;

    if let Some(info) = audio_info {
        let orig_audio = children
            .iter()
            .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"))
            .ok_or_else(|| X1tError::FileOrPatch("no audio track".into()))?;
        let orig_audio_id = tkhd_track_id(orig_audio)?;
        let orig_audio_tkhd_dur = tkhd_duration(orig_audio)?;

        let mut used_ids: HashSet<u32> = info.track_ids.iter().copied().collect();
        let mut candidate = old_next_track.max(1);
        while used_ids.contains(&candidate) {
            candidate += 1;
        }
        used_ids.insert(candidate);
        let clean_id = candidate;
        clean_id_opt = Some(clean_id);
        new_next_track = old_next_track.max(clean_id + 1);

        let raw_entry = audio_sample_entry(orig_audio)?;
        let clean_entry = clean_audio_entry_ultra(&raw_entry);
        let alt_entry = alternate_entry_ultra(&raw_entry)?;
        let dup_offset = out_mdat_data_start + split_rel;

        // Track 1 (clean_id): first `dup_count` samples read the duplicated copy inserted at
        // `split_rel` inside `mdat`, remaining samples alias the shifted original audio samples.
        let mut clean_audio = orig_audio.clone();
        {
            let tkhd = clean_audio.require_mut(b"tkhd")?;
            patch_tkhd(tkhd, clean_id, orig_audio_tkhd_dur)?;
            patch_tkhd_alt_group(tkhd, 1)?;
            let stbl = clean_audio
                .require_mut(b"mdia")?
                .require_mut(b"minf")?
                .require_mut(b"stbl")?;
            let orig_offsets = read_chunk_offsets_vec(stbl)?;
            let orig_sizes = read_sample_sizes_vec(stbl)?;
            let orig_widths = chunk_widths(&stsc_runs(stbl)?, orig_offsets.len())?;

            let mut clean_offsets: Vec<u64> = Vec::with_capacity(orig_offsets.len() + 1);
            let mut clean_widths: Vec<(u32, u32)> = Vec::with_capacity(orig_offsets.len() + 1);
            if dup_count > 0 {
                clean_offsets.push(dup_offset);
                clean_widths.push((dup_count as u32, 1));
            }
            let mut si = 0usize;
            for (orig_off, (spc, _)) in orig_offsets.into_iter().zip(orig_widths) {
                let spc_usize = spc as usize;
                if si + spc_usize <= dup_count {
                    si += spc_usize;
                    continue;
                }
                let shifted =
                    map_src_offset(orig_off, src_mdats, out_mdat_data_start, split_rel, dup_len)?;
                if si < dup_count {
                    let skip_in_chunk = dup_count - si;
                    let byte_skip: u64 = orig_sizes[si..dup_count]
                        .iter()
                        .map(|&s| u64::from(s))
                        .sum();
                    clean_offsets.push(shifted + byte_skip);
                    clean_widths.push(((spc_usize - skip_in_chunk) as u32, 1));
                } else {
                    clean_offsets.push(shifted);
                    clean_widths.push((spc, 1));
                }
                si += spc_usize;
            }
            let runs = coalesce_chunk_widths(&clean_widths)?;
            let stsd = stbl.require_mut(b"stsd")?;
            let mut stsd_p = Vec::new();
            stsd_p.extend_from_slice(&0u32.to_be_bytes());
            stsd_p.extend_from_slice(&1u32.to_be_bytes());
            stsd_p.extend_from_slice(&clean_entry.raw());
            stsd.payload = stsd_p;

            let stsc = stbl.require_mut(b"stsc")?;
            let mut sc = Vec::with_capacity(8 + runs.len() * 12);
            sc.extend_from_slice(&stsc.payload[..4]);
            sc.extend_from_slice(&(runs.len() as u32).to_be_bytes());
            for (fc, spc, didx) in runs {
                sc.extend_from_slice(&fc.to_be_bytes());
                sc.extend_from_slice(&spc.to_be_bytes());
                sc.extend_from_slice(&didx.to_be_bytes());
            }
            stsc.payload = sc;
            write_chunk_offsets_vec(stbl, &clean_offsets, force_co64)?;
            if let Some(sc_children) = stbl.children.as_mut() {
                sc_children.retain(|c| &c.typ != b"sgpd" && &c.typ != b"sbgp");
            }
        }

        // Track 2 (orig_audio_id): keeps original chunk offsets (shifted around `split_rel`),
        // adds exact ref alternate SL+SR stsd entry (113 B with btrt), strips sgpd/sbgp, and
        // points every stsc run to desc_idx 2.
        let mut alt_audio = orig_audio.clone();
        {
            let tkhd = alt_audio.require_mut(b"tkhd")?;
            patch_tkhd(tkhd, orig_audio_id, orig_audio_tkhd_dur)?;
            patch_tkhd_alt_group(tkhd, 1)?;
            let stbl = alt_audio
                .require_mut(b"mdia")?
                .require_mut(b"minf")?
                .require_mut(b"stbl")?;
            let stsd = stbl.require_mut(b"stsd")?;
            let mut stsd_p = Vec::new();
            stsd_p.extend_from_slice(&0u32.to_be_bytes());
            stsd_p.extend_from_slice(&2u32.to_be_bytes());
            stsd_p.extend_from_slice(&clean_entry.raw());
            stsd_p.extend_from_slice(&alt_entry.raw());
            stsd.payload = stsd_p;
            rewrite_stsc_all_desc2(stbl)?;
            if let Some(sc_children) = stbl.children.as_mut() {
                sc_children.retain(|c| &c.typ != b"sgpd" && &c.typ != b"sbgp");
            }
        }
        shift_trak_offsets(
            &mut alt_audio,
            src_mdats,
            out_mdat_data_start,
            split_rel,
            dup_len,
            force_co64,
        )?;
        audio_pair = Some((clean_audio, alt_audio));
    }

    let mut rebuilt = Vec::with_capacity(children.len() + usize::from(audio_pair.is_some()));
    let mut replaced_audio = false;
    for mut child in children {
        if &child.typ == b"udta" {
            continue;
        }
        if &child.typ == b"trak" {
            let ht = handler_type(&child)?;
            if &ht == b"vide" {
                if let Some(vc) = child.children.as_mut() {
                    vc.retain(|c| &c.typ != b"udta");
                }
                sanitize_ultra_video_stsd(&mut child)?;
                shift_trak_offsets(
                    &mut child,
                    src_mdats,
                    out_mdat_data_start,
                    split_rel,
                    dup_len,
                    force_co64,
                )?;
                rebuilt.push(child);
                continue;
            }
            if &ht == b"soun" {
                if !replaced_audio {
                    if let Some((clean_a, alt_a)) = audio_pair.take() {
                        rebuilt.push(clean_a);
                        rebuilt.push(alt_a);
                    }
                    replaced_audio = true;
                }
                continue;
            }
            shift_trak_offsets(
                &mut child,
                src_mdats,
                out_mdat_data_start,
                split_rel,
                dup_len,
                force_co64,
            )?;
        }
        rebuilt.push(child);
    }

    moov.children = Some(rebuilt);
    if audio_info.is_some() {
        patch_mvhd(moov.require_mut(b"mvhd")?, movie_duration, new_next_track)?;
    }
    Ok((moov, movie_duration, clean_id_opt))
}

/// Zilem ULTRA faststart container patcher (`zilem` and `zilem-compact` stage 2) matching
/// `hny2027_promo_9x16_zilem (1).mp4`: 28-byte `isomiso2mp41` `ftyp`, faststart `moov`,
/// `mdat([orig_0..split_rel] + [dup_first_47_audio] + [orig_split_rel..end])`, and EOF
/// `free(trailer)`. Strips `moov/udta`, `video/udta`, video `pasp`/`btrt`, audio `sgpd`/`sbgp`,
/// zeros `compressorname`, emits 2 audio tracks (`[clean_id, orig_id]`, `alt_group = 1`, `stsd`
/// `(1, 2)`, `mp4a[0]` without `btrt`, `mp4a[1]` with exact 113-byte `SL+SR`/`btrt`, `orig` all
/// chunks on `desc_idx = 2`).
pub fn build_zilem_ultra<FEv>(
    src: &Path,
    out: &Path,
    trailer: &[u8],
    allow_no_audio: bool,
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
    if structure.moov.find(b"mvex").is_some() {
        return Err(X1tError::FileOrPatch(
            "fragmented MP4 is not supported; remux it to a regular MP4 first".into(),
        ));
    }
    let has_audio = structure
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .any(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"));

    let (audio_info, video_samples, audio_samples, audio_chunks) = if !allow_no_audio || has_audio {
        let info = validate_source(&structure, src)?;
        let vs = info.video_samples;
        let asam = info.audio_samples;
        let ach = info.audio_chunks;
        (Some(info), vs, asam, ach)
    } else {
        let (vs, _) = validate_video_only_for_ultra(&structure)?;
        (None, vs, 0, 0)
    };

    let mut src_file = File::open(src)?;
    let (src_mdats, orig_mdat_payload_total) = collect_src_mdats(&mut src_file, &structure)?;
    let (dup_count, dup_ranges, dup_len) = if let Some(ref info) = audio_info {
        let src_audio_trak = structure
            .moov
            .children
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"))
            .ok_or_else(|| X1tError::FileOrPatch("no audio track found".into()))?;
        let src_audio_ranges = expand_sample_ranges(
            src_audio_trak
                .require(b"mdia")?
                .require(b"minf")?
                .require(b"stbl")?,
        )?;
        let dc = info.audio_samples.min(ZILEM_ULTRA_DUP_SAMPLES);
        let dr = src_audio_ranges[..dc].to_vec();
        let dl: u64 = dr.iter().map(|&(_, sz)| u64::from(sz)).sum();
        (dc, dr, dl)
    } else {
        (0, Vec::new(), 0)
    };

    let split_rel = if dup_len > 0 {
        find_ultra_dup_split_offset(&structure, &src_mdats, orig_mdat_payload_total, &dup_ranges)?
    } else {
        orig_mdat_payload_total
    };

    let total_mdat_payload = dup_len
        .checked_add(orig_mdat_payload_total)
        .ok_or_else(|| X1tError::FileOrPatch("output mdat size overflow".into()))?;
    let mdat_hdr_size: u64 = if total_mdat_payload + 8 > u64::from(u32::MAX) {
        16
    } else {
        8
    };
    let mdat_box_size = mdat_hdr_size + total_mdat_payload;
    let ftyp_bytes = if structure.top.iter().any(|b| &b.typ == b"ftyp") {
        ZILEM_ULTRA_FTYP.to_vec()
    } else {
        Vec::new()
    };
    let free_box_size = 8u64
        .checked_add(trailer.len() as u64)
        .filter(|&sz| sz <= u64::from(u32::MAX))
        .ok_or_else(|| X1tError::FileOrPatch("Zilem ULTRA trailer is too large".into()))?;

    let mut force_co64 = false;
    let (moov_bytes, movie_duration, clean_id) = loop {
        let (draft_moov, _, _) = build_zilem_ultra_moov(
            &structure,
            audio_info.as_ref(),
            &src_mdats,
            0,
            split_rel,
            dup_count,
            dup_len,
            force_co64,
        )?;
        let draft_len = draft_moov.to_bytes().len() as u64;
        let out_mdat_data_start = ftyp_bytes.len() as u64 + draft_len + mdat_hdr_size;
        if !force_co64 && out_mdat_data_start + total_mdat_payload > u64::from(u32::MAX) {
            force_co64 = true;
            continue;
        }
        let (final_moov, movie_dur, cid) = build_zilem_ultra_moov(
            &structure,
            audio_info.as_ref(),
            &src_mdats,
            out_mdat_data_start,
            split_rel,
            dup_count,
            dup_len,
            force_co64,
        )?;
        let bytes = final_moov.to_bytes();
        if bytes.len() as u64 != draft_len {
            return Err(X1tError::FileOrPatch(
                "Zilem ULTRA moov size changed during offset fixup".into(),
            ));
        }
        break (bytes, movie_dur, cid);
    };

    let output_size =
        ftyp_bytes.len() as u64 + moov_bytes.len() as u64 + mdat_box_size + free_box_size;
    let total_copy = dup_len.saturating_add(orig_mdat_payload_total).max(1);

    let write_res = (|| -> Result<()> {
        let mut writer = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(out)?;
        if !ftyp_bytes.is_empty() {
            writer.write_all(&ftyp_bytes)?;
        }
        writer.write_all(&moov_bytes)?;
        if mdat_hdr_size == 16 {
            writer.write_all(&1u32.to_be_bytes())?;
            writer.write_all(b"mdat")?;
            writer.write_all(&mdat_box_size.to_be_bytes())?;
        } else {
            writer.write_all(&(mdat_box_size as u32).to_be_bytes())?;
            writer.write_all(b"mdat")?;
        }

        let mut buf = vec![0u8; COPY_CHUNK];
        let mut copied = 0u64;
        let copy_span = |src_f: &mut File,
                         dst_f: &mut File,
                         off: u64,
                         mut rem: u64,
                         buf: &mut [u8],
                         copied: &mut u64,
                         ev: &mut FEv|
         -> Result<()> {
            src_f.seek(SeekFrom::Start(off))?;
            while rem > 0 {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err(X1tError::Cancelled);
                }
                let take = (rem as usize).min(buf.len());
                src_f.read_exact(&mut buf[..take])?;
                dst_f.write_all(&buf[..take])?;
                rem -= take as u64;
                *copied += take as u64;
                ev(ZilemEvent::Progress(
                    (0.95 * (*copied as f64 / total_copy as f64)).clamp(0.0, 0.95),
                ));
            }
            Ok(())
        };

        let copy_linear_mdat_range = |src_f: &mut File,
                                      dst_f: &mut File,
                                      rel_start: u64,
                                      rel_len: u64,
                                      buf: &mut [u8],
                                      copied: &mut u64,
                                      ev: &mut FEv|
         -> Result<()> {
            let rel_end = rel_start.saturating_add(rel_len);
            for &(p_start, p_len, rel_out) in &src_mdats {
                let span_end = rel_out.saturating_add(p_len);
                let lo = rel_start.max(rel_out);
                let hi = rel_end.min(span_end);
                if hi > lo {
                    copy_span(
                        src_f,
                        dst_f,
                        p_start + (lo - rel_out),
                        hi - lo,
                        buf,
                        copied,
                        ev,
                    )?;
                }
            }
            Ok(())
        };

        // Phase 1: original mdat payload before `split_rel` (keeps video[0] at mdat start).
        if split_rel > 0 {
            copy_linear_mdat_range(
                &mut src_file,
                &mut writer,
                0,
                split_rel,
                &mut buf,
                &mut copied,
                &mut on_event,
            )?;
        }

        // Phase 2: duplicated first `dup_count` audio frames.
        let mut merged_runs: Vec<(u64, u64)> = Vec::new();
        for &(off, sz) in &dup_ranges {
            let len = u64::from(sz);
            if let Some(last) = merged_runs.last_mut() {
                if last.0 + last.1 == off {
                    last.1 += len;
                    continue;
                }
            }
            merged_runs.push((off, len));
        }
        for &(d_off, d_len) in &merged_runs {
            copy_span(
                &mut src_file,
                &mut writer,
                d_off,
                d_len,
                &mut buf,
                &mut copied,
                &mut on_event,
            )?;
        }

        // Phase 3: remaining original mdat payload starting at `split_rel`.
        if split_rel < orig_mdat_payload_total {
            copy_linear_mdat_range(
                &mut src_file,
                &mut writer,
                split_rel,
                orig_mdat_payload_total - split_rel,
                &mut buf,
                &mut copied,
                &mut on_event,
            )?;
        }

        writer.write_all(&(free_box_size as u32).to_be_bytes())?;
        writer.write_all(b"free")?;
        writer.write_all(trailer)?;
        writer.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(out);
        return Err(err);
    }

    let tag_label = String::from_utf8_lossy(trailer).into_owned();
    on_event(ZilemEvent::Progress(1.0));
    on_event(ZilemEvent::Log(&format!(
        "[ZILEM-ULTRA] faststart: {video_samples} video samples, dup_audio={dup_count} ({dup_len} B @ +{split_rel}), clean_id={clean_id:?}, trailer '{tag_label}'"
    )));

    Ok(ZilemStats {
        source_size: structure.size,
        output_size,
        moov_size: moov_bytes.len(),
        video_samples,
        audio_samples_before: audio_samples,
        audio_samples_after: audio_samples,
        audio_chunks_before: audio_chunks,
        audio_chunks_after: audio_chunks,
        new_track_id: clean_id,
        movie_duration,
        tag: tag_label,
        trailer: trailer.to_vec(),
    })
}

pub fn verify_zilem_ultra_output(
    src: &Path,
    out: &Path,
    trailer: &[u8],
    allow_no_audio: bool,
) -> Result<()> {
    let src_s = read_structure(src)?;
    let tgt_s = read_structure(out)?;

    let has_ftyp = src_s.top.iter().any(|b| &b.typ == b"ftyp");
    let top_types: Vec<&[u8; 4]> = tgt_s.top.iter().map(|b| &b.typ).collect();
    let expected: Vec<&[u8; 4]> = if has_ftyp {
        vec![b"ftyp", b"moov", b"mdat", b"free"]
    } else {
        vec![b"moov", b"mdat", b"free"]
    };
    if top_types != expected {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA top-level layout must be faststart (ftyp -> moov -> mdat -> free)".into(),
        ));
    }

    let mut s_f = File::open(src)?;
    let mut t_f = File::open(out)?;
    if has_ftyp {
        let tgt_ftyp = tgt_s
            .top
            .first()
            .ok_or_else(|| X1tError::FileOrPatch("Zilem ULTRA missing ftyp box".into()))?;
        let ftyp_bytes = read_exact_at(&mut t_f, tgt_ftyp.offset, tgt_ftyp.size as usize)?;
        if ftyp_bytes != ZILEM_ULTRA_FTYP {
            return Err(X1tError::FileOrPatch(
                "Zilem ULTRA ftyp mismatch (expected 28-byte isomiso2mp41)".into(),
            ));
        }
    }
    let free_box = tgt_s
        .top
        .last()
        .ok_or_else(|| X1tError::FileOrPatch("Zilem ULTRA missing trailing free box".into()))?;
    let free_hdr = if free_box.size >= 16 {
        let mut h = [0u8; 8];
        t_f.seek(SeekFrom::Start(free_box.offset))?;
        t_f.read_exact(&mut h)?;
        if u32::from_be_bytes([h[0], h[1], h[2], h[3]]) == 1 {
            16u64
        } else {
            8u64
        }
    } else {
        8u64
    };
    let free_payload = read_exact_at(
        &mut t_f,
        free_box.offset + free_hdr,
        (free_box.size - free_hdr) as usize,
    )?;
    if free_payload != trailer {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA trailing free box payload mismatch".into(),
        ));
    }

    if tgt_s.moov.find(b"udta").is_some() {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA movie-level udta must be absent".into(),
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
    if v_traks.len() != 1 {
        return Err(X1tError::FileOrPatch(format!(
            "Zilem ULTRA video track count mismatch: {} (expected 1)",
            v_traks.len()
        )));
    }
    if v_traks[0].find(b"udta").is_some() {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA video track udta must be absent".into(),
        ));
    }
    if !video_compressorname_is_empty(v_traks[0])? {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA video compressorname was not cleared".into(),
        ));
    }
    let tgt_v_stbl = v_traks[0]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    for v_entry in stsd_entries(tgt_v_stbl.require(b"stsd")?)? {
        if entry_has_child_box(&v_entry.body, 78, b"pasp")
            || entry_has_child_box(&v_entry.body, 78, b"btrt")
        {
            return Err(X1tError::FileOrPatch(
                "Zilem ULTRA video stsd must strip pasp/btrt".into(),
            ));
        }
    }

    let src_v_trak = src_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"vide"))
        .ok_or_else(|| X1tError::FileOrPatch("source video track missing".into()))?;
    let src_v_ranges = expand_sample_ranges(
        src_v_trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let tgt_v_ranges = expand_sample_ranges(tgt_v_stbl)?;
    if hash_sample_ranges(&mut s_f, &src_v_ranges)? != hash_sample_ranges(&mut t_f, &tgt_v_ranges)?
    {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA video payload changed".into(),
        ));
    }

    let src_a_trak_opt = src_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"));

    if src_a_trak_opt.is_none() && allow_no_audio {
        if !a_traks.is_empty() {
            return Err(X1tError::FileOrPatch(
                "Zilem ULTRA audio-less output must have 0 audio tracks".into(),
            ));
        }
        return Ok(());
    }

    let src_info = validate_source(&src_s, src)?;
    let src_a_trak =
        src_a_trak_opt.ok_or_else(|| X1tError::FileOrPatch("source audio track missing".into()))?;
    if a_traks.len() != 2 {
        return Err(X1tError::FileOrPatch(format!(
            "Zilem ULTRA audio track count mismatch: {} (expected 2)",
            a_traks.len()
        )));
    }
    for (i, t) in a_traks.iter().enumerate() {
        if tkhd_alt_group(t)? != 1 {
            return Err(X1tError::FileOrPatch(format!(
                "Zilem ULTRA audio track {} alternate_group != 1",
                i + 1
            )));
        }
    }

    let clean_stbl = a_traks[0]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    let orig_stbl = a_traks[1]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    for (label, stbl) in [("clean", clean_stbl), ("orig", orig_stbl)] {
        if stbl.find(b"sgpd").is_some() || stbl.find(b"sbgp").is_some() {
            return Err(X1tError::FileOrPatch(format!(
                "Zilem ULTRA {label} audio stbl must strip sgpd/sbgp"
            )));
        }
    }
    let clean_entries = stsd_entries(clean_stbl.require(b"stsd")?)?;
    let orig_entries = stsd_entries(orig_stbl.require(b"stsd")?)?;
    if clean_entries.len() != 1 || orig_entries.len() != 2 {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA audio stsd entry counts mismatch (expected 1, 2)".into(),
        ));
    }
    if entry_has_child_box(&clean_entries[0].body, 28, b"btrt")
        || entry_has_child_box(&orig_entries[0].body, 28, b"btrt")
    {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA audio mp4a[0] must strip btrt".into(),
        ));
    }
    if esds_audio_specific_config(&orig_entries[1])? != NEW_TRACK_DESCRIPTION {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA alternate stsd descriptor mismatch".into(),
        ));
    }
    let (btrt_off, btrt_sz) = find_child_box(&orig_entries[1].body, 28, b"btrt")
        .ok_or_else(|| X1tError::FileOrPatch("Zilem ULTRA audio mp4a[1] missing btrt".into()))?;
    if orig_entries[1].body[btrt_off..btrt_off + btrt_sz] != ZILEM_ULTRA_ALT_BTRT {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA audio mp4a[1] btrt mismatch".into(),
        ));
    }
    if stsc_runs(orig_stbl)?.iter().any(|&(_, _, didx)| didx != 2) {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA track 2 stsc must reference desc_idx 2 on every run".into(),
        ));
    }

    let clean_sizes = read_sample_sizes_vec(clean_stbl)?;
    let orig_sizes = read_sample_sizes_vec(orig_stbl)?;
    if clean_sizes.len() != src_info.audio_samples || orig_sizes.len() != src_info.audio_samples {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA audio sample counts mismatch".into(),
        ));
    }

    let tgt_mdat = tgt_s
        .top
        .iter()
        .find(|b| &b.typ == b"mdat")
        .ok_or_else(|| X1tError::FileOrPatch("Zilem ULTRA output missing mdat box".into()))?;
    let tgt_mdat_hdr = mdat_header_len(&mut t_f, tgt_mdat.offset, tgt_mdat.size)?;
    let tgt_mdat_data_start = tgt_mdat.offset + tgt_mdat_hdr;
    let tgt_mdat_data_end = tgt_mdat.offset + tgt_mdat.size;
    let clean_offs = read_chunk_offsets_vec(clean_stbl)?;
    let orig_offs = read_chunk_offsets_vec(orig_stbl)?;
    let clean_first = clean_offs
        .first()
        .copied()
        .ok_or_else(|| X1tError::FileOrPatch("Zilem ULTRA clean audio has no chunks".into()))?;
    if clean_first < tgt_mdat_data_start || clean_first >= tgt_mdat_data_end {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA clean audio chunk 1 offset outside mdat".into(),
        ));
    }
    if clean_offs.first() == orig_offs.first() {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA clean audio chunk 1 must point to duplicated prefix".into(),
        ));
    }

    let src_a_ranges = expand_sample_ranges(
        src_a_trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let tgt_clean_ranges = expand_sample_ranges(clean_stbl)?;
    let tgt_orig_ranges = expand_sample_ranges(orig_stbl)?;
    let src_a_hash = hash_sample_ranges(&mut s_f, &src_a_ranges)?;
    if src_a_hash != hash_sample_ranges(&mut t_f, &tgt_clean_ranges)? {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA clean audio track payload mismatch".into(),
        ));
    }
    if src_a_hash != hash_sample_ranges(&mut t_f, &tgt_orig_ranges)? {
        return Err(X1tError::FileOrPatch(
            "Zilem ULTRA track 2 audio payload mismatch".into(),
        ));
    }
    Ok(())
}

pub fn verify_zilem_v2_output(src: &Path, out: &Path, tool_tag: &[u8]) -> Result<()> {
    let src_s = read_structure(src)?;
    let src_info = validate_source(&src_s, src)?;
    let tgt_s = read_structure(out)?;

    let first_src_mdat = src_s
        .top
        .iter()
        .find(|b| &b.typ == b"mdat")
        .ok_or_else(|| X1tError::FileOrPatch("source missing mdat box".into()))?;
    let mut expected_top: Vec<[u8; 4]> = src_s
        .top
        .iter()
        .take_while(|b| b.offset < first_src_mdat.offset)
        .map(|b| if &b.typ == b"moov" { *b"free" } else { b.typ })
        .collect();
    expected_top.push(*b"mdat");
    expected_top.push(*b"moov");
    let actual_top: Vec<[u8; 4]> = tgt_s.top.iter().map(|b| b.typ).collect();
    if actual_top != expected_top {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 output top-level layout mismatch (expected prefix -> single mdat -> moov)"
                .into(),
        ));
    }

    if src_s.moov_offset < first_src_mdat.offset {
        let old_free = tgt_s
            .top
            .iter()
            .find(|b| b.offset == src_s.moov_offset && b.size == src_s.moov_size);
        if old_free.is_none_or(|b| &b.typ != b"free") {
            return Err(X1tError::FileOrPatch(
                "old moov box before mdat was not converted to free".into(),
            ));
        }
    }

    if tgt_s.moov.find(b"udta").is_some() {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 movie-level udta must be absent".into(),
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
    if v_traks.len() != 1 || a_traks.len() != 3 {
        return Err(X1tError::FileOrPatch(format!(
            "Zilem v2 output track count mismatch: video={}, audio={} (expected 1, 3)",
            v_traks.len(),
            a_traks.len()
        )));
    }
    if tag_bytes_in_video(v_traks[0]) != Some(tool_tag) {
        return Err(X1tError::FileOrPatch("Zilem v2 video tag mismatch".into()));
    }
    if !video_compressorname_is_empty(v_traks[0])? {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 video compressorname was not cleared".into(),
        ));
    }
    for (i, t) in a_traks.iter().enumerate() {
        if tkhd_alt_group(t)? != 1 {
            return Err(X1tError::FileOrPatch(format!(
                "Zilem v2 audio track {} alternate_group != 1",
                i + 1
            )));
        }
    }
    let (src_movie_ts, _, _) = mvhd_info(src_s.moov.require(b"mvhd")?)?;
    let (out_movie_ts, _, next_track_id) = mvhd_info(tgt_s.moov.require(b"mvhd")?)?;
    if out_movie_ts != src_movie_ts {
        return Err(X1tError::FileOrPatch(format!(
            "Zilem v2 mvhd timescale {out_movie_ts} != source {src_movie_ts}"
        )));
    }
    let max_tid = traks
        .iter()
        .map(|t| tkhd_track_id(t))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .max()
        .unwrap_or(0);
    if next_track_id <= max_tid {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 mvhd next_track_id does not exceed allocated track IDs".into(),
        ));
    }

    let clean_stbl = a_traks[0]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    let orig_stbl = a_traks[1]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;
    let clone_stbl = a_traks[2]
        .require(b"mdia")?
        .require(b"minf")?
        .require(b"stbl")?;

    let clean_entries = stsd_entries(clean_stbl.require(b"stsd")?)?;
    let orig_entries = stsd_entries(orig_stbl.require(b"stsd")?)?;
    let clone_entries = stsd_entries(clone_stbl.require(b"stsd")?)?;
    if clean_entries.len() != 1 || orig_entries.len() != 2 || clone_entries.len() != 2 {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 audio stsd entry counts mismatch (expected 1, 2, 2)".into(),
        ));
    }
    if esds_audio_specific_config(&orig_entries[1])? != NEW_TRACK_DESCRIPTION
        || esds_audio_specific_config(&clone_entries[1])? != NEW_TRACK_DESCRIPTION
    {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 alternate stsd descriptor mismatch".into(),
        ));
    }
    if a_traks[1]
        .find(b"edts")
        .and_then(|e| e.find(b"elst"))
        .is_some()
        && elst_first_media_time(a_traks[1]) != Some(0)
    {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 track 2 elst media_time != 0".into(),
        ));
    }
    if a_traks[2]
        .find(b"edts")
        .and_then(|e| e.find(b"elst"))
        .is_some()
        && elst_first_media_time(a_traks[2]) != Some(0)
    {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 track 3 elst media_time != 0".into(),
        ));
    }

    let clean_runs = stsc_runs(clean_stbl)?;
    if clean_runs != vec![(1u32, src_info.audio_samples as u32, 1u32)] {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 clean track stsc must be a single contiguous chunk".into(),
        ));
    }
    let clone_runs = stsc_runs(clone_stbl)?;
    if clone_runs.iter().any(|&(_, _, didx)| didx != 2) {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 clone track stsc must reference desc_idx 2 on every run".into(),
        ));
    }
    let orig_runs = stsc_runs(orig_stbl)?;
    if orig_runs
        .last()
        .is_none_or(|&(_, spc, didx)| spc != 1 || didx != 2)
    {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 track 2 stsc must switch to desc_idx 2 for trailing silence chunks".into(),
        ));
    }

    let clean_sizes = read_sample_sizes_vec(clean_stbl)?;
    let orig_sizes = read_sample_sizes_vec(orig_stbl)?;
    let clone_sizes = read_sample_sizes_vec(clone_stbl)?;
    let expected_tail_samples = src_info.audio_samples + APPENDED_SAMPLES;
    if clean_sizes.len() != src_info.audio_samples
        || orig_sizes.len() != expected_tail_samples
        || clone_sizes != orig_sizes
    {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 audio sample counts mismatch".into(),
        ));
    }
    let clean_offs = read_chunk_offsets_vec(clean_stbl)?;
    let orig_offs = read_chunk_offsets_vec(orig_stbl)?;
    let clone_offs = read_chunk_offsets_vec(clone_stbl)?;
    if clean_offs.len() != 1 || orig_offs != clone_offs {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 audio chunk offset layout mismatch".into(),
        ));
    }

    let mut s_f = File::open(src)?;
    let mut t_f = File::open(out)?;
    if let Some(ftyp) = src_s.top.iter().find(|b| &b.typ == b"ftyp") {
        let s_ftyp = read_exact_at(&mut s_f, ftyp.offset, ftyp.size as usize)?;
        let t_ftyp = read_exact_at(&mut t_f, ftyp.offset, ftyp.size as usize)?;
        if s_ftyp != t_ftyp {
            return Err(X1tError::FileOrPatch("ftyp box changed".into()));
        }
    }

    let (_, orig_mdat_payload_total) = collect_src_mdats(&mut s_f, &src_s)?;
    let tgt_mdat = tgt_s
        .top
        .iter()
        .find(|b| &b.typ == b"mdat")
        .ok_or_else(|| X1tError::FileOrPatch("Zilem v2 output missing mdat box".into()))?;
    let tgt_mdat_data_start =
        tgt_mdat.offset + mdat_header_len(&mut t_f, tgt_mdat.offset, tgt_mdat.size)?;
    let silence_start = tgt_mdat_data_start + orig_mdat_payload_total;
    let silence_bytes_len = ZILEM_V2_SILENCE_TOTAL * SILENCE_FRAME.len();
    if clean_offs[0] != silence_start + silence_bytes_len as u64 {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 clean audio offset does not immediately follow silence block".into(),
        ));
    }
    let sil_buf = read_exact_at(&mut t_f, silence_start, silence_bytes_len)?;
    for i in 0..ZILEM_V2_SILENCE_TOTAL {
        if sil_buf[i * 6..(i + 1) * 6] != SILENCE_FRAME {
            return Err(X1tError::FileOrPatch(
                "Zilem v2 silence frames are not intact".into(),
            ));
        }
    }

    let src_v_trak = src_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"vide"))
        .ok_or_else(|| X1tError::FileOrPatch("source video track missing".into()))?;
    let src_a_trak = src_s
        .moov
        .children
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .find(|c| &c.typ == b"trak" && handler_type(c).is_ok_and(|h| &h == b"soun"))
        .ok_or_else(|| X1tError::FileOrPatch("source audio track missing".into()))?;
    let src_v_ranges = expand_sample_ranges(
        src_v_trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let tgt_v_ranges = expand_sample_ranges(
        v_traks[0]
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let src_a_ranges = expand_sample_ranges(
        src_a_trak
            .require(b"mdia")?
            .require(b"minf")?
            .require(b"stbl")?,
    )?;
    let tgt_clean_ranges = expand_sample_ranges(clean_stbl)?;
    let tgt_orig_ranges = expand_sample_ranges(orig_stbl)?;
    if hash_sample_ranges(&mut s_f, &src_v_ranges)? != hash_sample_ranges(&mut t_f, &tgt_v_ranges)?
    {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 video payload changed".into(),
        ));
    }
    let src_a_hash = hash_sample_ranges(&mut s_f, &src_a_ranges)?;
    if src_a_hash != hash_sample_ranges(&mut t_f, &tgt_clean_ranges)? {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 clean audio track payload mismatch".into(),
        ));
    }
    if src_a_hash != hash_sample_ranges(&mut t_f, &tgt_orig_ranges[..src_info.audio_samples])? {
        return Err(X1tError::FileOrPatch(
            "Zilem v2 track 2 base audio payload mismatch".into(),
        ));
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

    proptest::proptest! {
        #[test]
        fn prop_zilem_stco_to_co64_upgrade_threshold(
            existing in proptest::collection::vec(0u32..u32::MAX, 1..24),
            keep_ratio in 0usize..24,
            appended in proptest::collection::vec(0u64..=(u64::from(u32::MAX) + 100_000_000), 0..8),
        ) {
            let keep_count = keep_ratio.min(existing.len());
            let mut stco_payload = Vec::with_capacity(8 + existing.len() * 4);
            stco_payload.extend_from_slice(&[0u8; 4]);
            stco_payload.extend_from_slice(&(existing.len() as u32).to_be_bytes());
            for &off in &existing {
                stco_payload.extend_from_slice(&off.to_be_bytes());
            }

            let mut stbl = Atom::container(*b"stbl", vec![Atom::leaf(*b"stco", stco_payload)]);
            let expect_co64 = appended.iter().any(|&o| o > u64::from(u32::MAX));
            rewrite_chunk_offsets(&mut stbl, keep_count, &appended).expect("rewrite");

            let expected_total = keep_count + appended.len();
            if expect_co64 {
                proptest::prop_assert!(stbl.find(b"stco").is_none());
                let co64 = stbl.find(b"co64").expect("upgraded co64");
                proptest::prop_assert_eq!(read_u32(&co64.payload, 4).unwrap() as usize, expected_total);
                proptest::prop_assert_eq!(co64.payload.len(), 8 + expected_total * 8);
                for (i, &orig) in existing.iter().take(keep_count).enumerate() {
                    proptest::prop_assert_eq!(read_u64(&co64.payload, 8 + i * 8).unwrap(), u64::from(orig));
                }
                for (j, &off) in appended.iter().enumerate() {
                    proptest::prop_assert_eq!(read_u64(&co64.payload, 8 + (keep_count + j) * 8).unwrap(), off);
                }
            } else {
                proptest::prop_assert!(stbl.find(b"co64").is_none());
                let stco = stbl.find(b"stco").expect("kept stco");
                proptest::prop_assert_eq!(read_u32(&stco.payload, 4).unwrap() as usize, expected_total);
                proptest::prop_assert_eq!(stco.payload.len(), 8 + expected_total * 4);
                for (i, &orig) in existing.iter().take(keep_count).enumerate() {
                    proptest::prop_assert_eq!(read_u32(&stco.payload, 8 + i * 4).unwrap(), orig);
                }
                for (j, &off) in appended.iter().enumerate() {
                    proptest::prop_assert_eq!(u64::from(read_u32(&stco.payload, 8 + (keep_count + j) * 4).unwrap()), off);
                }
            }
        }
    }
}
