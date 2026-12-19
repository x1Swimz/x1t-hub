//! Lossless Rec.709 `colr` atom tagging and `udta`/`meta` metadata scrubbing for ISO-BMFF.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use x1t_core::fps_types::SUPPORTED_EXTENSIONS;
use x1t_core::{Result, X1tError};

use crate::mp4::{read_u16, read_u32, read_u64, write_u32, write_u64, Atom};

const CONTAINER_TYPES: &[[u8; 4]] = &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl"];
const VISUAL_ENTRY_FIELDS: usize = 78;
const VISUAL_SAMPLE_ENTRIES: &[[u8; 4]] = &[
    *b"avc1", *b"avc3", *b"hvc1", *b"hev1", *b"mp4v", *b"av01", *b"vp09",
];
const HDR_BOXES: &[[u8; 4]] = &[*b"mdcv", *b"clli", *b"dvcC", *b"dvvC"];
const REC709_NCLX: [u8; 11] = [b'n', b'c', b'l', b'x', 0, 1, 0, 1, 0, 1, 0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorStatus {
    Patched,
    Unchanged,
    Skipped,
}

impl ColorStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Patched => "patched",
            Self::Unchanged => "unchanged",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ColrResult {
    pub output: PathBuf,
    pub status: ColorStatus,
    pub reason: String,
    pub bytes_delta: i64,
    pub metadata_removed: usize,
}

fn is_supported_container(path: &Path) -> bool {
    let ext_ok = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|s| SUPPORTED_EXTENSIONS.contains(&s.to_ascii_lowercase().as_str()))
    };
    if ext_ok(path) {
        return true;
    }
    path.extension().and_then(|e| e.to_str()) == Some("part") && ext_ok(&path.with_extension(""))
}

fn box_bounds(buf: &[u8], start: usize, end: usize) -> Result<(usize, usize, [u8; 4], u8)> {
    if start + 8 > end || end > buf.len() {
        return Err(X1tError::FileOrPatch("truncated box header".into()));
    }
    let s32 = read_u32(buf, start)?;
    let typ = [
        buf[start + 4],
        buf[start + 5],
        buf[start + 6],
        buf[start + 7],
    ];
    let (header, size) = if s32 == 1 {
        if start + 16 > end {
            return Err(X1tError::FileOrPatch("truncated 64-bit box header".into()));
        }
        let s64 = read_u64(buf, start + 8)?;
        let s = usize::try_from(s64).map_err(|_| X1tError::FileOrPatch("box too large".into()))?;
        (16u8, s)
    } else if s32 == 0 {
        (8u8, end - start)
    } else {
        (8u8, s32 as usize)
    };
    if size < header as usize || start + size > end {
        return Err(X1tError::FileOrPatch(format!(
            "invalid {:?} box size {size}",
            String::from_utf8_lossy(&typ)
        )));
    }
    Ok((start + header as usize, start + size, typ, header))
}

fn parse_children(buf: &[u8], start: usize, end: usize) -> Result<Vec<Atom>> {
    let mut boxes = Vec::new();
    let mut pos = start;
    while pos < end {
        let (p_start, b_end, typ, header) = box_bounds(buf, pos, end)?;
        if CONTAINER_TYPES.contains(&typ) {
            boxes.push(Atom {
                typ,
                header_size: header,
                prefix: Vec::new(),
                payload: Vec::new(),
                children: Some(parse_children(buf, p_start, b_end)?),
            });
        } else {
            boxes.push(Atom {
                typ,
                header_size: header,
                prefix: Vec::new(),
                payload: buf[p_start..b_end].to_vec(),
                children: None,
            });
        }
        pos = b_end;
    }
    if pos != end {
        return Err(X1tError::FileOrPatch("container size mismatch".into()));
    }
    Ok(boxes)
}

fn expand_stsd(stsd: &mut Atom) -> Result<bool> {
    if stsd.payload.len() < 8 {
        return Err(X1tError::FileOrPatch("invalid stsd box".into()));
    }
    let payload = std::mem::take(&mut stsd.payload);
    let mut children = Vec::new();
    let mut unsupported = false;
    let mut pos = 8usize;
    while pos < payload.len() {
        let (p_start, b_end, typ, header) = box_bounds(&payload, pos, payload.len())?;
        if !VISUAL_SAMPLE_ENTRIES.contains(&typ) {
            children.push(Atom {
                typ,
                header_size: header,
                prefix: Vec::new(),
                payload: payload[p_start..b_end].to_vec(),
                children: None,
            });
            unsupported = true;
            pos = b_end;
            continue;
        }
        if p_start + VISUAL_ENTRY_FIELDS > b_end {
            return Err(X1tError::FileOrPatch(format!(
                "truncated {:?} sample entry",
                String::from_utf8_lossy(&typ)
            )));
        }
        children.push(Atom {
            typ,
            header_size: header,
            prefix: payload[p_start..p_start + VISUAL_ENTRY_FIELDS].to_vec(),
            payload: Vec::new(),
            children: Some(parse_children(
                &payload,
                p_start + VISUAL_ENTRY_FIELDS,
                b_end,
            )?),
        });
        pos = b_end;
    }
    stsd.prefix = payload[..8].to_vec();
    stsd.children = Some(children);
    Ok(unsupported)
}

fn nclx_values(payload: &[u8]) -> Option<(u16, u16, u16)> {
    if payload.len() < 11 || &payload[..4] != b"nclx" {
        return None;
    }
    Some((
        read_u16(payload, 4).ok()?,
        read_u16(payload, 6).ok()?,
        read_u16(payload, 8).ok()?,
    ))
}

fn entry_is_hdr(entry: &Atom) -> bool {
    let Some(ref kids) = entry.children else {
        return false;
    };
    for child in kids {
        if HDR_BOXES.contains(&child.typ) {
            return true;
        }
        if &child.typ == b"colr" {
            if let Some((p, t, m)) = nclx_values(&child.payload) {
                if matches!(p, 9 | 12) || matches!(t, 16 | 18) || matches!(m, 9 | 10) {
                    return true;
                }
            }
        }
    }
    false
}

fn tag_entry(entry: &mut Atom) -> ColorStatus {
    if entry_is_hdr(entry) {
        return ColorStatus::Skipped;
    }
    let children = entry.children.get_or_insert_with(Vec::new);
    let first_colr_idx = children.iter().position(|c| &c.typ == b"colr");
    let Some(idx) = first_colr_idx else {
        children.push(Atom::leaf(*b"colr", REC709_NCLX.to_vec()));
        return ColorStatus::Patched;
    };
    let already_709 = nclx_values(&children[idx].payload) == Some((1, 1, 1));
    if !already_709 {
        children[idx].payload = REC709_NCLX.to_vec();
        children[idx].children = None;
        children[idx].prefix.clear();
    }
    let mut seen_first = false;
    children.retain(|c| {
        if &c.typ != b"colr" {
            return true;
        }
        if !seen_first {
            seen_first = true;
            true
        } else {
            false
        }
    });
    if already_709 {
        ColorStatus::Unchanged
    } else {
        ColorStatus::Patched
    }
}

fn scrub(atom: &mut Atom) -> usize {
    let Some(ref mut kids) = atom.children else {
        return 0;
    };
    let mut removed = 0;
    let mut kept = Vec::with_capacity(kids.len());
    for mut child in kids.drain(..) {
        if &child.typ == b"udta" || &child.typ == b"meta" {
            removed += 1;
            continue;
        }
        removed += scrub(&mut child);
        kept.push(child);
    }
    *kids = kept;
    removed
}

struct Layout {
    moov_start: u64,
    moov_end: u64,
    mdat_ranges: Vec<(u64, u64)>,
    fragmented: bool,
}

fn scan_layout(src: &mut File) -> Result<Layout> {
    let total = src.seek(SeekFrom::End(0))?;
    let mut pos = 0u64;
    let mut moov: Option<(u64, u64)> = None;
    let mut mdat_ranges = Vec::new();
    let mut fragmented = false;
    let mut head = [0u8; 16];

    while pos + 8 <= total {
        src.seek(SeekFrom::Start(pos))?;
        let to_read = (total - pos).min(16) as usize;
        src.read_exact(&mut head[..to_read])?;
        let s32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let typ = [head[4], head[5], head[6], head[7]];
        let (header, size) = if s32 == 1 {
            if to_read < 16 {
                return Err(X1tError::FileOrPatch("truncated top-level box".into()));
            }
            (16u64, read_u64(&head, 8)?)
        } else if s32 == 0 {
            (8u64, total - pos)
        } else {
            (8u64, u64::from(s32))
        };
        if size < header || pos.saturating_add(size) > total {
            return Err(X1tError::FileOrPatch(format!(
                "invalid top-level {:?} box size {size}",
                String::from_utf8_lossy(&typ)
            )));
        }
        if &typ == b"moov" {
            if moov.is_some() {
                return Err(X1tError::FileOrPatch("multiple moov boxes".into()));
            }
            moov = Some((pos, pos + size));
        } else if &typ == b"mdat" {
            mdat_ranges.push((pos + header, pos + size));
        } else if &typ == b"moof" || &typ == b"sidx" {
            fragmented = true;
        }
        pos += size;
    }
    let Some((moov_start, moov_end)) = moov else {
        return Err(X1tError::FileOrPatch("moov box not found".into()));
    };
    Ok(Layout {
        moov_start,
        moov_end,
        mdat_ranges,
        fragmented,
    })
}

fn adjust_offsets(atom: &mut Atom, delta: i64, layout: &Layout) -> Result<()> {
    if let Some(ref mut kids) = atom.children {
        for child in kids {
            adjust_offsets(child, delta, layout)?;
        }
        return Ok(());
    }
    if &atom.typ != b"stco" && &atom.typ != b"co64" {
        return Ok(());
    }
    if atom.payload.len() < 8 {
        return Err(X1tError::FileOrPatch("invalid stco/co64 box".into()));
    }
    let count = read_u32(&atom.payload, 4)? as usize;
    let is_32 = &atom.typ == b"stco";
    let step = if is_32 { 4 } else { 8 };
    if atom.payload.len() != 8 + count * step {
        return Err(X1tError::FileOrPatch(
            "invalid stco/co64 entry count".into(),
        ));
    }
    for index in 0..count {
        let pos = 8 + index * step;
        let offset = if is_32 {
            u64::from(read_u32(&atom.payload, pos)?)
        } else {
            read_u64(&atom.payload, pos)?
        };
        let in_mdat = layout
            .mdat_ranges
            .iter()
            .any(|&(s, e)| s <= offset && offset < e);
        if offset < layout.moov_start {
            if !in_mdat {
                return Err(X1tError::FileOrPatch(format!(
                    "chunk offset {offset} is outside every mdat"
                )));
            }
            continue;
        }
        if offset < layout.moov_end {
            return Err(X1tError::FileOrPatch(format!(
                "chunk offset {offset} points inside moov; refusing to guess"
            )));
        }
        if !in_mdat {
            return Err(X1tError::FileOrPatch(format!(
                "chunk offset {offset} is outside every mdat"
            )));
        }
        let shifted = if delta >= 0 {
            offset
                .checked_add(delta as u64)
                .ok_or_else(|| X1tError::FileOrPatch("chunk offset overflow".into()))?
        } else {
            offset
                .checked_sub(delta.unsigned_abs())
                .ok_or_else(|| X1tError::FileOrPatch("chunk offset underflow".into()))?
        };
        if is_32 {
            let s32 = u32::try_from(shifted).map_err(|_| {
                X1tError::FileOrPatch("chunk offset overflow while shifting moov".into())
            })?;
            write_u32(&mut atom.payload, pos, s32)?;
        } else {
            write_u64(&mut atom.payload, pos, shifted)?;
        }
    }
    Ok(())
}

fn write_rewritten(src_path: &Path, layout: &Layout, moov_bytes: &[u8]) -> Result<()> {
    let parent = src_path.parent().unwrap_or_else(|| Path::new("."));
    let fname = src_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("video");
    let tmp = parent.join(format!(
        ".{fname}.{}.{}.colr.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));

    let res = (|| -> Result<()> {
        let mut src = File::open(src_path)?;
        let mut dst = File::create(&tmp)?;
        let mut buf = vec![0u8; 1024 * 1024];
        let mut remaining = layout.moov_start;
        while remaining > 0 {
            let to_read = (remaining as usize).min(buf.len());
            src.read_exact(&mut buf[..to_read])
                .map_err(|_| X1tError::FileOrPatch("unexpected EOF before moov".into()))?;
            dst.write_all(&buf[..to_read])?;
            remaining -= to_read as u64;
        }
        dst.write_all(moov_bytes)?;
        src.seek(SeekFrom::Start(layout.moov_end))?;
        io::copy(&mut src, &mut dst)?;
        dst.flush()?;
        dst.sync_all()?;
        Ok(())
    })();

    if let Err(err) = res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, src_path) {
        let _ = fs::remove_file(&tmp);
        return Err(X1tError::FileOrPatch(format!(
            "failed to rewrite {fname}: {err}"
        )));
    }
    Ok(())
}

pub fn sanitize(path: &Path, fix_color: bool, scrub_metadata: bool) -> Result<ColrResult> {
    if !path.is_file() {
        return Err(X1tError::FileOrPatch(format!(
            "file not found: {}",
            path.display()
        )));
    }
    if !is_supported_container(path) {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("(none)");
        return Err(X1tError::FileOrPatch(format!(
            "unsupported container: {ext}"
        )));
    }
    if !fix_color && !scrub_metadata {
        return Ok(ColrResult {
            output: path.to_path_buf(),
            status: ColorStatus::Unchanged,
            reason: "nothing requested".into(),
            bytes_delta: 0,
            metadata_removed: 0,
        });
    }

    let (layout, moov_data) = {
        let mut src = File::open(path)?;
        let layout = scan_layout(&mut src)?;
        if layout.fragmented {
            return Ok(ColrResult {
                output: path.to_path_buf(),
                status: ColorStatus::Skipped,
                reason: "fragmented MP4 is not supported".into(),
                bytes_delta: 0,
                metadata_removed: 0,
            });
        }
        let moov_len = usize::try_from(layout.moov_end - layout.moov_start)
            .map_err(|_| X1tError::FileOrPatch("moov too large".into()))?;
        let mut moov_data = vec![0u8; moov_len];
        src.seek(SeekFrom::Start(layout.moov_start))?;
        src.read_exact(&mut moov_data)?;
        (layout, moov_data)
    };

    let (p_start, _, _, header) = box_bounds(&moov_data, 0, moov_data.len())?;
    let mut moov = Atom {
        typ: *b"moov",
        header_size: header,
        prefix: Vec::new(),
        payload: Vec::new(),
        children: Some(parse_children(&moov_data, p_start, moov_data.len())?),
    };
    if moov.to_bytes() != moov_data {
        return Err(X1tError::FileOrPatch(
            "moov round-trip changed bytes; refusing to rewrite".into(),
        ));
    }

    let mut color_status = ColorStatus::Unchanged;
    let mut reasons = Vec::new();

    if fix_color {
        let mut statuses = Vec::new();
        let mut unsupported_entries = false;
        if let Some(ref mut kids) = moov.children {
            for trak in kids.iter_mut().filter(|c| &c.typ == b"trak") {
                let Some(mdia) = trak.find_mut(b"mdia") else {
                    continue;
                };
                let is_vide = mdia
                    .find(b"hdlr")
                    .is_some_and(|h| h.payload.len() >= 12 && &h.payload[8..12] == b"vide");
                if !is_vide {
                    continue;
                }
                let Some(minf) = mdia.find_mut(b"minf") else {
                    continue;
                };
                let Some(stbl) = minf.find_mut(b"stbl") else {
                    continue;
                };
                let Some(stsd) = stbl.find_mut(b"stsd") else {
                    continue;
                };
                if stsd.children.is_none() {
                    unsupported_entries = expand_stsd(stsd)? || unsupported_entries;
                }
                if let Some(ref mut entries) = stsd.children {
                    for entry in entries.iter_mut() {
                        if VISUAL_SAMPLE_ENTRIES.contains(&entry.typ) {
                            statuses.push(tag_entry(entry));
                        }
                    }
                }
            }
        }
        if unsupported_entries {
            reasons.push("unsupported sample entry left untouched".to_string());
        }
        if statuses.is_empty() {
            color_status = ColorStatus::Skipped;
            reasons.push("no supported video sample entry".to_string());
        } else if statuses.contains(&ColorStatus::Patched) {
            color_status = ColorStatus::Patched;
            reasons.push("Rec.709 nclx written".to_string());
        } else if statuses.contains(&ColorStatus::Skipped) {
            color_status = ColorStatus::Skipped;
            reasons.push("HDR/BT.2020 detected; color left untouched".to_string());
        } else {
            reasons.push("color already Rec.709".to_string());
        }
    }

    let removed = if scrub_metadata { scrub(&mut moov) } else { 0 };
    if removed > 0 {
        reasons.push(format!("removed {removed} udta/meta box(es)"));
    }
    if reasons.is_empty() {
        reasons.push("nothing to change".to_string());
    }

    if color_status == ColorStatus::Unchanged && removed == 0 {
        return Ok(ColrResult {
            output: path.to_path_buf(),
            status: ColorStatus::Unchanged,
            reason: reasons.join("; "),
            bytes_delta: 0,
            metadata_removed: 0,
        });
    }

    let new_moov_initial = moov.to_bytes();
    let old_moov_size = layout.moov_end - layout.moov_start;
    let delta = new_moov_initial.len() as i64 - old_moov_size as i64;
    adjust_offsets(&mut moov, delta, &layout)?;
    let new_moov = moov.to_bytes();
    if new_moov.len() as i64 - old_moov_size as i64 != delta {
        return Err(X1tError::FileOrPatch(
            "moov size changed while shifting offsets".into(),
        ));
    }

    write_rewritten(path, &layout, &new_moov)?;
    Ok(ColrResult {
        output: path.to_path_buf(),
        status: color_status,
        reason: reasons.join("; "),
        bytes_delta: delta,
        metadata_removed: removed,
    })
}
