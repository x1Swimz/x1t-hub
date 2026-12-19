//! Structural, offset, sample-table, mobile compatibility, and payload integrity verification.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use x1t_core::fps_types::VideoInfo;
use x1t_core::{Result, X1tError};

use crate::mp4::{read_i64, read_u32, read_u64};
use crate::sha256::Sha256;

const MAX_MOOV_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct TopBoxMeta {
    pub typ: [u8; 4],
    pub pos: u64,
    pub size: u64,
    pub hdr: u64,
}

#[derive(Debug, Clone)]
pub struct Mp4FileMeta {
    pub file_size: u64,
    pub top_boxes: Vec<TopBoxMeta>,
    pub trailing: usize,
    pub top_issues: Vec<String>,
    pub moov_payload: Option<Vec<u8>>,
}

impl Mp4FileMeta {
    pub fn from_file(path: &Path) -> Result<Self> {
        let mut f = File::open(path)?;
        let file_size = f.metadata()?.len();
        let mut pos = 0u64;
        let mut top_boxes = Vec::new();
        let mut trailing = 0usize;
        let mut top_issues = Vec::new();
        let mut hdr8 = [0u8; 8];

        while pos < file_size {
            if pos + 8 > file_size {
                trailing = (file_size - pos) as usize;
                top_issues.push(format!(
                    "Trailing unboxed data detected: {trailing} bytes at offset {pos}"
                ));
                break;
            }
            f.seek(SeekFrom::Start(pos))?;
            f.read_exact(&mut hdr8)?;
            let s32 = u32::from_be_bytes([hdr8[0], hdr8[1], hdr8[2], hdr8[3]]);
            let typ = [hdr8[4], hdr8[5], hdr8[6], hdr8[7]];
            if !typ.iter().all(|&b| (32..=126).contains(&b)) {
                trailing = (file_size - pos) as usize;
                top_issues.push(format!(
                    "Non-ASCII box type {:?} at offset {pos} ({trailing}B trailing)",
                    String::from_utf8_lossy(&typ)
                ));
                break;
            }
            let (hdr, size) = if s32 == 1 {
                if pos + 16 > file_size {
                    trailing = (file_size - pos) as usize;
                    top_issues.push(format!("Truncated 64-bit largesize header at offset {pos}"));
                    break;
                }
                let mut hdr64 = [0u8; 8];
                f.read_exact(&mut hdr64)?;
                (16u64, u64::from_be_bytes(hdr64))
            } else if s32 == 0 {
                (8u64, file_size - pos)
            } else {
                (8u64, u64::from(s32))
            };
            if size < hdr || pos.saturating_add(size) > file_size {
                trailing = (file_size - pos) as usize;
                top_issues.push(format!(
                    "Invalid atom size {size} for {:?} at offset {pos} ({trailing}B trailing)",
                    String::from_utf8_lossy(&typ)
                ));
                break;
            }
            top_boxes.push(TopBoxMeta {
                typ,
                pos,
                size,
                hdr,
            });
            pos += size;
            if s32 == 0 && pos < file_size {
                trailing = (file_size - pos) as usize;
                top_issues.push(format!(
                    "Box {:?} with size=0 is not the final box at offset {pos}",
                    String::from_utf8_lossy(&typ)
                ));
                break;
            }
        }

        let moov_payload = if let Some(moov) = top_boxes.iter().find(|b| &b.typ == b"moov") {
            let payload_len = moov.size.saturating_sub(moov.hdr);
            if payload_len <= MAX_MOOV_BYTES {
                let len = usize::try_from(payload_len)
                    .map_err(|_| X1tError::FileOrPatch("moov exceeds address space".into()))?;
                let mut buf = vec![0u8; len];
                f.seek(SeekFrom::Start(moov.pos + moov.hdr))?;
                f.read_exact(&mut buf)?;
                Some(buf)
            } else {
                None
            }
        } else {
            None
        };

        Ok(Self {
            file_size,
            top_boxes,
            trailing,
            top_issues,
            moov_payload,
        })
    }
}

#[derive(Debug, Clone)]
pub struct StructuralValidationResult {
    pub status: String,
    pub is_valid: bool,
    pub is_experimental: bool,
    pub has_trailing_data: bool,
    pub trailing_bytes_count: usize,
    pub malformed_atoms: bool,
    pub faststart: bool,
    pub details: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MobileCompatibilityReport {
    pub compatible: bool,
    pub status: String,
    pub faststart: bool,
    pub has_mvex: bool,
    pub atom_structure_ok: bool,
    pub chunk_offsets_ok: bool,
    pub sample_tables_ok: bool,
    pub mvhd_duration_defined: bool,
    pub tkhd_duration_consistent: bool,
    pub audio_duration_consistent: bool,
    pub issues: Vec<String>,
    pub warnings: Vec<String>,
}

const CONTAINER_BOXES: &[[u8; 4]] = &[
    *b"moov", *b"trak", *b"edts", *b"mdia", *b"minf", *b"dinf", *b"stbl", *b"mvex",
];

#[derive(Debug, Clone, Copy)]
pub struct RawBoxInfo {
    pub typ: [u8; 4],
    pub pos: usize,
    pub size: usize,
    pub hdr: usize,
}

pub fn iter_boxes_raw(
    data: &[u8],
    start: usize,
    end: usize,
) -> (Vec<RawBoxInfo>, usize, Vec<String>) {
    let mut pos = start;
    let mut boxes = Vec::new();
    let mut issues = Vec::new();
    let limit = end.min(data.len());

    while pos < limit {
        if pos + 8 > limit {
            let trailing = limit - pos;
            issues.push(format!(
                "Trailing unboxed data detected: {trailing} bytes at offset {pos}"
            ));
            return (boxes, trailing, issues);
        }
        let Ok(s32) = read_u32(data, pos) else {
            return (boxes, limit - pos, issues);
        };
        let typ = [data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]];
        if !typ.iter().all(|&b| (32..=126).contains(&b)) {
            let trailing = limit - pos;
            issues.push(format!(
                "Non-ASCII box type {:?} at offset {pos} ({trailing}B trailing)",
                String::from_utf8_lossy(&typ)
            ));
            return (boxes, trailing, issues);
        }
        let (hdr, size) = if s32 == 1 {
            if pos + 16 > limit {
                issues.push(format!("Truncated 64-bit largesize header at offset {pos}"));
                return (boxes, limit - pos, issues);
            }
            let s64 = read_u64(data, pos + 8).unwrap_or(0);
            (16usize, usize::try_from(s64).unwrap_or(usize::MAX))
        } else if s32 == 0 {
            (8usize, limit - pos)
        } else {
            (8usize, s32 as usize)
        };

        if size < hdr || pos.saturating_add(size) > limit {
            let trailing = limit - pos;
            issues.push(format!(
                "Invalid atom size {size} for {:?} at offset {pos} ({trailing}B trailing)",
                String::from_utf8_lossy(&typ)
            ));
            return (boxes, trailing, issues);
        }

        boxes.push(RawBoxInfo {
            typ,
            pos,
            size,
            hdr,
        });
        pos += size;
        if s32 == 0 && pos < limit {
            issues.push(format!(
                "Box {:?} with size=0 is not the final box at offset {pos}",
                String::from_utf8_lossy(&typ)
            ));
            return (boxes, limit - pos, issues);
        }
    }
    (boxes, 0, issues)
}

fn validate_container_children(
    data: &[u8],
    start: usize,
    end: usize,
    path_prefix: &str,
) -> Vec<String> {
    let (boxes, trailing, issues) = iter_boxes_raw(data, start, end);
    let mut out: Vec<String> = issues
        .into_iter()
        .map(|msg| format!("{path_prefix}: {msg}"))
        .collect();
    if trailing > 0 {
        out.push(format!(
            "{path_prefix}: {trailing} unboxed gap bytes inside container"
        ));
    }
    for b in boxes {
        if CONTAINER_BOXES.contains(&b.typ) {
            let sub = format!("{path_prefix}/{}", String::from_utf8_lossy(&b.typ));
            out.extend(validate_container_children(
                data,
                b.pos + b.hdr,
                b.pos + b.size,
                &sub,
            ));
        }
    }
    out
}

fn verify_atom_structure_inner(
    top_boxes: &[TopBoxMeta],
    trailing: usize,
    mut details: Vec<String>,
    moov_payload: Option<&[u8]>,
) -> StructuralValidationResult {
    let mut malformed = !details.is_empty();

    let moov_box = top_boxes.iter().find(|a| &a.typ == b"moov").copied();
    let mdat_box = top_boxes.iter().find(|a| &a.typ == b"mdat").copied();
    let has_moov = moov_box.is_some();
    let has_mdat = mdat_box.is_some();

    if !has_moov {
        details.push("Missing moov container atom".into());
        malformed = true;
    }
    if !has_mdat {
        details.push("Missing mdat atom".into());
        malformed = true;
    }

    let faststart = match (moov_box, mdat_box) {
        (Some(moov), Some(mdat)) => moov.pos < mdat.pos,
        _ => true,
    };

    let mut nested_issues = Vec::new();
    if let Some(mp) = moov_payload {
        nested_issues = validate_container_children(mp, 0, mp.len(), "moov");
        if !nested_issues.is_empty() {
            details.extend(nested_issues.clone());
            malformed = true;
        }
    }

    if malformed && trailing > 0 && has_moov && has_mdat && nested_issues.is_empty() {
        StructuralValidationResult {
            status: "EXPERIMENTAL / NON-STANDARD".into(),
            is_valid: false,
            is_experimental: true,
            has_trailing_data: true,
            trailing_bytes_count: trailing,
            malformed_atoms: false,
            faststart,
            details,
        }
    } else if malformed {
        StructuralValidationResult {
            status: "INVALID".into(),
            is_valid: false,
            is_experimental: false,
            has_trailing_data: trailing > 0,
            trailing_bytes_count: trailing,
            malformed_atoms: true,
            faststart,
            details,
        }
    } else {
        StructuralValidationResult {
            status: "VALID".into(),
            is_valid: true,
            is_experimental: false,
            has_trailing_data: false,
            trailing_bytes_count: 0,
            malformed_atoms: false,
            faststart,
            details,
        }
    }
}

pub fn verify_atom_structure_bytes(data: &[u8]) -> StructuralValidationResult {
    let (atoms, trailing, details) = iter_boxes_raw(data, 0, data.len());
    let top_boxes: Vec<TopBoxMeta> = atoms
        .iter()
        .map(|a| TopBoxMeta {
            typ: a.typ,
            pos: a.pos as u64,
            size: a.size as u64,
            hdr: a.hdr as u64,
        })
        .collect();
    let moov_payload = atoms
        .iter()
        .find(|a| &a.typ == b"moov")
        .map(|m| &data[m.pos + m.hdr..m.pos + m.size]);
    verify_atom_structure_inner(&top_boxes, trailing, details, moov_payload)
}

pub fn verify_atom_structure_meta(meta: &Mp4FileMeta) -> StructuralValidationResult {
    verify_atom_structure_inner(
        &meta.top_boxes,
        meta.trailing,
        meta.top_issues.clone(),
        meta.moov_payload.as_deref(),
    )
}

pub fn verify_atom_structure(path: &Path) -> Result<StructuralValidationResult> {
    let meta = Mp4FileMeta::from_file(path)?;
    Ok(verify_atom_structure_meta(&meta))
}

struct StblTables {
    stsz_count: usize,
    sample_sizes: Vec<u32>,
    stts_runs: Vec<(u32, u32)>,
    stsc_entries: Vec<(u32, u32, u32)>,
    chunk_offsets: Vec<u64>,
    co_type: &'static str,
}

fn parse_stbl_tables(data: &[u8], stbl_start: usize, stbl_end: usize) -> StblTables {
    let (boxes, _, _) = iter_boxes_raw(data, stbl_start, stbl_end);
    let mut out = StblTables {
        stsz_count: 0,
        sample_sizes: Vec::new(),
        stts_runs: Vec::new(),
        stsc_entries: Vec::new(),
        chunk_offsets: Vec::new(),
        co_type: "stco",
    };

    for b in boxes {
        let p_start = b.pos + b.hdr;
        let p_end = b.pos + b.size;
        if &b.typ == b"stsz" && p_start + 12 <= p_end {
            let def_sz = read_u32(data, p_start + 4).unwrap_or(0);
            let cnt = read_u32(data, p_start + 8).unwrap_or(0) as usize;
            out.stsz_count = cnt;
            if def_sz > 0 {
                out.sample_sizes = vec![def_sz; cnt.min(data.len())];
            } else {
                let mut q = p_start + 12;
                for _ in 0..cnt {
                    if q + 4 > p_end {
                        break;
                    }
                    out.sample_sizes.push(read_u32(data, q).unwrap_or(0));
                    q += 4;
                }
            }
        } else if &b.typ == b"stts" && p_start + 8 <= p_end {
            let cnt = read_u32(data, p_start + 4).unwrap_or(0) as usize;
            let mut q = p_start + 8;
            if cnt == 1 && p_end - p_start == 12 {
                let sc = read_u32(data, p_start + 4).unwrap_or(0);
                let sd = read_u32(data, p_start + 8).unwrap_or(0);
                out.stts_runs.push((sc, sd));
            } else {
                for _ in 0..cnt {
                    if q + 8 > p_end {
                        break;
                    }
                    let sc = read_u32(data, q).unwrap_or(0);
                    let sd = read_u32(data, q + 4).unwrap_or(0);
                    out.stts_runs.push((sc, sd));
                    q += 8;
                }
            }
        } else if &b.typ == b"stsc" && p_start + 8 <= p_end {
            let cnt = read_u32(data, p_start + 4).unwrap_or(0) as usize;
            let mut q = p_start + 8;
            for _ in 0..cnt {
                if q + 12 > p_end {
                    break;
                }
                let fc = read_u32(data, q).unwrap_or(0);
                let spc = read_u32(data, q + 4).unwrap_or(0);
                let didx = read_u32(data, q + 8).unwrap_or(0);
                out.stsc_entries.push((fc, spc, didx));
                q += 12;
            }
        } else if &b.typ == b"stco" && p_start + 8 <= p_end {
            out.co_type = "stco";
            let cnt = read_u32(data, p_start + 4).unwrap_or(0) as usize;
            let mut q = p_start + 8;
            for _ in 0..cnt {
                if q + 4 > p_end {
                    break;
                }
                out.chunk_offsets
                    .push(u64::from(read_u32(data, q).unwrap_or(0)));
                q += 4;
            }
        } else if &b.typ == b"co64" && p_start + 8 <= p_end {
            out.co_type = "co64";
            let cnt = read_u32(data, p_start + 4).unwrap_or(0) as usize;
            let mut q = p_start + 8;
            for _ in 0..cnt {
                if q + 8 > p_end {
                    break;
                }
                out.chunk_offsets.push(read_u64(data, q).unwrap_or(0));
                q += 8;
            }
        }
    }
    out
}

fn find_all_stbl_ranges(data: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    fn walk(data: &[u8], start: usize, end: usize, out: &mut Vec<(usize, usize)>) {
        let (boxes, _, _) = iter_boxes_raw(data, start, end);
        for b in boxes {
            if &b.typ == b"stbl" {
                out.push((b.pos + b.hdr, b.pos + b.size));
            } else if CONTAINER_BOXES.contains(&b.typ) {
                walk(data, b.pos + b.hdr, b.pos + b.size, out);
            }
        }
    }
    walk(data, 0, data.len(), &mut out);
    out
}

fn verify_offsets_inner(
    limit: u64,
    top_boxes: &[TopBoxMeta],
    moov_payload: Option<&[u8]>,
) -> (bool, Vec<String>) {
    let mut problems = Vec::new();
    let mdat_ranges: Vec<(u64, u64)> = top_boxes
        .iter()
        .filter(|b| &b.typ == b"mdat")
        .map(|b| (b.pos + b.hdr, b.pos + b.size))
        .collect();

    let in_any_mdat = |s: u64, e: u64| -> bool {
        !mdat_ranges.is_empty() && mdat_ranges.iter().any(|&(ms, me)| ms <= s && e <= me)
    };
    let mdat_desc = if mdat_ranges.is_empty() {
        "no mdat".to_string()
    } else {
        mdat_ranges
            .iter()
            .map(|(s, e)| format!("{s}-{e}"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    if let Some(mp) = moov_payload {
        for (stbl_start, stbl_end) in find_all_stbl_ranges(mp) {
            let tables = parse_stbl_tables(mp, stbl_start, stbl_end);
            let mut sample_idx = 0usize;
            for (c_idx, &off) in tables.chunk_offsets.iter().enumerate() {
                let chunk_num = (c_idx + 1) as u32;
                let mut spc = 0u32;
                for &(fc, s_per_c, _) in &tables.stsc_entries {
                    if fc <= chunk_num {
                        spc = s_per_c;
                    } else {
                        break;
                    }
                }
                let mut chunk_byte_len = 0u64;
                for _ in 0..spc {
                    if sample_idx < tables.sample_sizes.len() {
                        chunk_byte_len += u64::from(tables.sample_sizes[sample_idx]);
                        sample_idx += 1;
                    }
                }
                let end_off = off.saturating_add(chunk_byte_len);
                if off > limit || end_off > limit {
                    problems.push(format!(
                        "{} chunk {chunk_num} ({off}..{end_off}) points beyond file size ({limit})",
                        tables.co_type
                    ));
                } else if !mdat_ranges.is_empty() && !in_any_mdat(off, end_off) {
                    problems.push(format!(
                        "{} offset {off} (end {end_off}) points outside mdat ({mdat_desc})",
                        tables.co_type
                    ));
                }
            }
        }
    }

    let mut seen = HashSet::new();
    problems.retain(|p| seen.insert(p.clone()));
    (problems.is_empty(), problems)
}

pub fn verify_offsets_bytes(data: &[u8]) -> (bool, Vec<String>) {
    let (atoms, _, _) = iter_boxes_raw(data, 0, data.len());
    let top_boxes: Vec<TopBoxMeta> = atoms
        .iter()
        .map(|a| TopBoxMeta {
            typ: a.typ,
            pos: a.pos as u64,
            size: a.size as u64,
            hdr: a.hdr as u64,
        })
        .collect();
    let moov_payload = atoms
        .iter()
        .find(|a| &a.typ == b"moov")
        .map(|m| &data[m.pos + m.hdr..m.pos + m.size]);
    verify_offsets_inner(data.len() as u64, &top_boxes, moov_payload)
}

pub fn verify_offsets_meta(meta: &Mp4FileMeta) -> (bool, Vec<String>) {
    verify_offsets_inner(
        meta.file_size,
        &meta.top_boxes,
        meta.moov_payload.as_deref(),
    )
}

fn verify_sample_tables_inner(moov_payload: Option<&[u8]>) -> (bool, Vec<String>) {
    let mut problems = Vec::new();
    let Some(mp) = moov_payload else {
        return (true, problems);
    };
    let stbls = find_all_stbl_ranges(mp);
    for (idx, (stbl_start, stbl_end)) in stbls.into_iter().enumerate() {
        let track_num = idx + 1;
        let tables = parse_stbl_tables(mp, stbl_start, stbl_end);
        if tables.stsz_count == 0 || tables.sample_sizes.len() != tables.stsz_count {
            problems.push(format!(
                "Track {track_num}: stsz has 0 or truncated samples ({}/{})",
                tables.sample_sizes.len(),
                tables.stsz_count
            ));
            continue;
        }
        let stts_total: usize = tables.stts_runs.iter().map(|&(sc, _)| sc as usize).sum();
        if stts_total != tables.stsz_count {
            problems.push(format!(
                "Track {track_num}: stts sample count ({stts_total}) != stsz sample count ({})",
                tables.stsz_count
            ));
        }
        if !tables.stsc_entries.is_empty() && !tables.chunk_offsets.is_empty() {
            let total_chunks = tables.chunk_offsets.len() as u32;
            let mut stsc_samples = 0usize;
            for (i, &(fc, spc, _)) in tables.stsc_entries.iter().enumerate() {
                if fc < 1 || fc > total_chunks {
                    problems.push(format!(
                        "Track {track_num}: stsc first_chunk {fc} out of range (1..{total_chunks})"
                    ));
                    break;
                }
                let next_fc = if i + 1 < tables.stsc_entries.len() {
                    tables.stsc_entries[i + 1].0
                } else {
                    total_chunks + 1
                };
                if next_fc < fc {
                    problems.push(format!(
                        "Track {track_num}: non-monotonic stsc first_chunk ({fc} -> {next_fc})"
                    ));
                    break;
                }
                stsc_samples += ((next_fc.min(total_chunks + 1) - fc) as usize) * (spc as usize);
            }
            if stsc_samples != tables.stsz_count && problems.is_empty() {
                problems.push(format!(
                    "Track {track_num}: stsc mapped samples ({stsc_samples}) != stsz sample count ({})",
                    tables.stsz_count
                ));
            }
        }
    }
    (problems.is_empty(), problems)
}

pub fn verify_sample_tables_bytes(data: &[u8]) -> (bool, Vec<String>) {
    let (atoms, _, _) = iter_boxes_raw(data, 0, data.len());
    let moov_payload = atoms
        .iter()
        .find(|a| &a.typ == b"moov")
        .map(|m| &data[m.pos + m.hdr..m.pos + m.size]);
    verify_sample_tables_inner(moov_payload)
}

pub fn verify_sample_tables_meta(meta: &Mp4FileMeta) -> (bool, Vec<String>) {
    verify_sample_tables_inner(meta.moov_payload.as_deref())
}

fn verify_mobile_compatibility_inner(
    limit: u64,
    top_boxes: &[TopBoxMeta],
    trailing: usize,
    top_issues: Vec<String>,
    moov_payload: Option<&[u8]>,
) -> MobileCompatibilityReport {
    let mut issues = Vec::new();
    let mut warnings = Vec::new();

    let struct_res = verify_atom_structure_inner(top_boxes, trailing, top_issues, moov_payload);
    let atom_structure_ok = !struct_res.malformed_atoms && !struct_res.has_trailing_data;
    if struct_res.malformed_atoms {
        issues.extend(struct_res.details.clone());
    }
    if struct_res.has_trailing_data {
        issues.push(format!(
            "Unboxed trailing bytes after top-level atoms ({} bytes)",
            struct_res.trailing_bytes_count
        ));
    }
    if !struct_res.faststart {
        warnings.push("moov atom is placed after mdat (non-faststart layout)".into());
    }

    let (ok_offsets, offset_problems) = verify_offsets_inner(limit, top_boxes, moov_payload);
    if !ok_offsets {
        issues.extend(offset_problems.into_iter().take(5));
    }
    let (ok_tables, table_problems) = verify_sample_tables_inner(moov_payload);
    if !ok_tables {
        issues.extend(table_problems);
    }

    let mvhd_duration_defined = true;
    let mut tkhd_duration_consistent = true;
    let mut audio_duration_consistent = true;
    let mut has_mvex = false;

    if let Some(mp) = moov_payload {
        let (moov_children, _, _) = iter_boxes_raw(mp, 0, mp.len());
        has_mvex = moov_children.iter().any(|b| &b.typ == b"mvex");

        let mut mvhd_ts = 0u32;
        let mut mvhd_dur = 0u64;
        if let Some(mvhd_box) = moov_children.iter().find(|b| &b.typ == b"mvhd") {
            let ms = mvhd_box.pos + mvhd_box.hdr;
            let me = mvhd_box.pos + mvhd_box.size;
            if ms < me {
                let ver = mp[ms];
                if ver == 0 && ms + 20 <= me {
                    mvhd_ts = read_u32(mp, ms + 12).unwrap_or(0);
                    mvhd_dur = u64::from(read_u32(mp, ms + 16).unwrap_or(0));
                    if mvhd_dur == u64::from(u32::MAX) && !has_mvex {
                        warnings.push(
                            "mvhd v0 duration is indeterminate (0xFFFFFFFF) without mvex".into(),
                        );
                    }
                } else if ver == 1 && ms + 32 <= me {
                    mvhd_ts = read_u32(mp, ms + 20).unwrap_or(0);
                    mvhd_dur = read_u64(mp, ms + 24).unwrap_or(0);
                    if mvhd_dur == u64::MAX && !has_mvex {
                        warnings.push(
                            "mvhd v1 duration is indeterminate (0xFFFFFFFFFFFFFFFF) without mvex"
                                .into(),
                        );
                    }
                }
            }
        }

        let mut max_tkhd_dur = 0u64;
        let mut video_dur_s: Option<f64> = None;
        let mut audio_durs_s = Vec::new();

        for (t_idx, trak_box) in moov_children
            .iter()
            .filter(|b| &b.typ == b"trak")
            .enumerate()
        {
            let track_num = t_idx + 1;
            let (trak_children, _, _) = iter_boxes_raw(
                mp,
                trak_box.pos + trak_box.hdr,
                trak_box.pos + trak_box.size,
            );
            let tkhd_box = trak_children.iter().find(|b| &b.typ == b"tkhd");
            let edts_box = trak_children.iter().find(|b| &b.typ == b"edts");
            let mdia_box = trak_children.iter().find(|b| &b.typ == b"mdia");

            let mut tkhd_dur = 0u64;
            if let Some(tk) = tkhd_box {
                let ts = tk.pos + tk.hdr;
                let te = tk.pos + tk.size;
                if ts < te {
                    let ver = mp[ts];
                    if ver == 0 && ts + 24 <= te {
                        tkhd_dur = u64::from(read_u32(mp, ts + 20).unwrap_or(0));
                    } else if ver == 1 && ts + 36 <= te {
                        tkhd_dur = read_u64(mp, ts + 28).unwrap_or(0);
                    }
                    max_tkhd_dur = max_tkhd_dur.max(tkhd_dur);
                }
            }

            let mut elst_sum: Option<u64> = None;
            if let Some(edts) = edts_box {
                let (ec, _, _) = iter_boxes_raw(mp, edts.pos + edts.hdr, edts.pos + edts.size);
                if let Some(elst) = ec.iter().find(|b| &b.typ == b"elst") {
                    let es = elst.pos + elst.hdr;
                    let ee = elst.pos + elst.size;
                    if es + 8 <= ee {
                        let ever = mp[es];
                        let ecnt = read_u32(mp, es + 4).unwrap_or(0) as usize;
                        let mut q = es + 8;
                        let mut sum = 0i64;
                        for _ in 0..ecnt {
                            if ever == 1 && q + 20 <= ee {
                                let sd = read_i64(mp, q).unwrap_or(0);
                                if sd > 0 {
                                    sum = sum.saturating_add(sd);
                                }
                                q += 20;
                            } else if ever == 0 && q + 12 <= ee {
                                let sd = i64::from(read_u32(mp, q).unwrap_or(0) as i32);
                                if sd > 0 {
                                    sum = sum.saturating_add(sd);
                                }
                                q += 12;
                            }
                        }
                        elst_sum = u64::try_from(sum).ok();
                    }
                }
            }

            if let Some(mdia) = mdia_box {
                let (mc, _, _) = iter_boxes_raw(mp, mdia.pos + mdia.hdr, mdia.pos + mdia.size);
                let mdhd_box = mc.iter().find(|b| &b.typ == b"mdhd");
                let hdlr_box = mc.iter().find(|b| &b.typ == b"hdlr");
                let minf_box = mc.iter().find(|b| &b.typ == b"minf");

                let mut mdhd_ts = 0u32;
                let mut mdhd_dur = 0u64;
                if let Some(md) = mdhd_box {
                    let ms = md.pos + md.hdr;
                    let me = md.pos + md.size;
                    if ms < me {
                        let ver = mp[ms];
                        if ver == 0 && ms + 20 <= me {
                            mdhd_ts = read_u32(mp, ms + 12).unwrap_or(0);
                            mdhd_dur = u64::from(read_u32(mp, ms + 16).unwrap_or(0));
                        } else if ver == 1 && ms + 32 <= me {
                            mdhd_ts = read_u32(mp, ms + 20).unwrap_or(0);
                            mdhd_dur = read_u64(mp, ms + 24).unwrap_or(0);
                        }
                    }
                }

                let mut h_type = [0u8; 4];
                if let Some(hd) = hdlr_box {
                    if hd.size >= hd.hdr + 12 {
                        let ho = hd.pos + hd.hdr + 8;
                        h_type = [mp[ho], mp[ho + 1], mp[ho + 2], mp[ho + 3]];
                    }
                }

                if mdhd_ts > 0 && mdhd_dur > 0 {
                    let dur_s = mdhd_dur as f64 / f64::from(mdhd_ts);
                    if &h_type == b"vide" && video_dur_s.is_none() {
                        video_dur_s = Some(dur_s);
                    } else if &h_type == b"soun" {
                        audio_durs_s.push(dur_s);
                    }
                }

                if let Some(minf) = minf_box {
                    if !has_mvex {
                        let (mfc, _, _) =
                            iter_boxes_raw(mp, minf.pos + minf.hdr, minf.pos + minf.size);
                        if let Some(stbl) = mfc.iter().find(|b| &b.typ == b"stbl") {
                            let tables =
                                parse_stbl_tables(mp, stbl.pos + stbl.hdr, stbl.pos + stbl.size);
                            let stts_dur: u64 = tables
                                .stts_runs
                                .iter()
                                .map(|&(sc, sd)| u64::from(sc) * u64::from(sd))
                                .sum();
                            if mdhd_dur > 0 && stts_dur.abs_diff(mdhd_dur) > 1 {
                                if &h_type == b"soun" {
                                    audio_duration_consistent = false;
                                }
                                issues.push(format!(
                                    "Track {track_num} ({}): stts duration sum ({stts_dur}) != mdhd.duration ({mdhd_dur})",
                                    String::from_utf8_lossy(&h_type)
                                ));
                            }
                            if &h_type == b"soun"
                                && tables.stsz_count > 10
                                && tables
                                    .stts_runs
                                    .last()
                                    .is_some_and(|&(sc, sd)| sd == 1 && sc >= 5)
                                && tables.sample_sizes.len() >= 5
                                && tables.sample_sizes[tables.sample_sizes.len() - 5..]
                                    .iter()
                                    .all(|&sz| sz == 8)
                            {
                                audio_duration_consistent = false;
                                let ghost_n = tables.stts_runs.last().map_or(0, |r| r.0);
                                issues.push(format!(
                                    "Track {track_num} (soun): contains {ghost_n} BXD 8-byte ghost samples"
                                ));
                            }
                        }
                    }
                }

                if !has_mvex && mvhd_ts > 0 && mdhd_ts > 0 && tkhd_dur > 0 {
                    if let Some(esum) = elst_sum.filter(|&v| v > 0) {
                        if tkhd_dur.abs_diff(esum) > 1 {
                            tkhd_duration_consistent = false;
                            issues.push(format!(
                                "Track {track_num}: tkhd.duration ({tkhd_dur}) != elst segment sum ({esum})"
                            ));
                        }
                    } else if mdhd_dur > 0 {
                        let expected_tkhd = ((mdhd_dur as f64 * f64::from(mvhd_ts))
                            / f64::from(mdhd_ts))
                        .round() as u64;
                        if tkhd_dur.abs_diff(expected_tkhd) > 1 {
                            tkhd_duration_consistent = false;
                            issues.push(format!(
                                "Track {track_num}: tkhd.duration ({tkhd_dur}) inconsistent with mdhd ({expected_tkhd})"
                            ));
                        }
                    }
                }
            }
        }

        if let Some(v_dur) = video_dur_s {
            for a_dur in audio_durs_s {
                if (a_dur - v_dur).abs() > 0.5f64.max(v_dur * 0.25) {
                    audio_duration_consistent = false;
                    issues.push(format!(
                        "Audio duration ({a_dur:.2}s) diverges from video duration ({v_dur:.2}s)"
                    ));
                }
            }
        }

        if !has_mvex
            && mvhd_dur != 0
            && mvhd_dur != u64::from(u32::MAX)
            && mvhd_dur != u64::MAX
            && max_tkhd_dur > 0
            && mvhd_dur + 1 < max_tkhd_dur
        {
            issues.push(format!(
                "mvhd.duration ({mvhd_dur}) is shorter than longest track tkhd.duration ({max_tkhd_dur})"
            ));
        }
    }

    let compatible = issues.is_empty();
    let status = if compatible {
        "Structure OK (likely mobile-compatible)"
    } else {
        "Non-standard (PC-oriented / likely fails on mobile)"
    }
    .to_string();

    MobileCompatibilityReport {
        compatible,
        status,
        faststart: struct_res.faststart,
        has_mvex,
        atom_structure_ok,
        chunk_offsets_ok: ok_offsets,
        sample_tables_ok: ok_tables,
        mvhd_duration_defined,
        tkhd_duration_consistent,
        audio_duration_consistent,
        issues,
        warnings,
    }
}

pub fn verify_mobile_compatibility_bytes(data: &[u8]) -> MobileCompatibilityReport {
    let (atoms, trailing, top_issues) = iter_boxes_raw(data, 0, data.len());
    let top_boxes: Vec<TopBoxMeta> = atoms
        .iter()
        .map(|a| TopBoxMeta {
            typ: a.typ,
            pos: a.pos as u64,
            size: a.size as u64,
            hdr: a.hdr as u64,
        })
        .collect();
    let moov_payload = atoms
        .iter()
        .find(|a| &a.typ == b"moov")
        .map(|m| &data[m.pos + m.hdr..m.pos + m.size]);
    verify_mobile_compatibility_inner(
        data.len() as u64,
        &top_boxes,
        trailing,
        top_issues,
        moov_payload,
    )
}

pub fn verify_mobile_compatibility_meta(meta: &Mp4FileMeta) -> MobileCompatibilityReport {
    verify_mobile_compatibility_inner(
        meta.file_size,
        &meta.top_boxes,
        meta.trailing,
        meta.top_issues.clone(),
        meta.moov_payload.as_deref(),
    )
}

type StblRangePair = (Vec<(usize, usize)>, Vec<(usize, usize)>);

fn find_track_stbl_ranges_in_moov(moov_payload: &[u8]) -> StblRangePair {
    let mut video_ranges = Vec::new();
    let mut audio_ranges = Vec::new();
    let (traks, _, _) = iter_boxes_raw(moov_payload, 0, moov_payload.len());
    for trak in traks.into_iter().filter(|b| &b.typ == b"trak") {
        let (tc, _, _) = iter_boxes_raw(moov_payload, trak.pos + trak.hdr, trak.pos + trak.size);
        let Some(mdia) = tc.iter().find(|b| &b.typ == b"mdia") else {
            continue;
        };
        let (mc, _, _) = iter_boxes_raw(moov_payload, mdia.pos + mdia.hdr, mdia.pos + mdia.size);
        let Some(hdlr) = mc.iter().find(|b| &b.typ == b"hdlr") else {
            continue;
        };
        let Some(minf) = mc.iter().find(|b| &b.typ == b"minf") else {
            continue;
        };
        if hdlr.size < hdlr.hdr + 12 {
            continue;
        }
        let h_off = hdlr.pos + hdlr.hdr + 8;
        let h_type = &moov_payload[h_off..h_off + 4];
        let (mfc, _, _) = iter_boxes_raw(moov_payload, minf.pos + minf.hdr, minf.pos + minf.size);
        let Some(stbl) = mfc.iter().find(|b| &b.typ == b"stbl") else {
            continue;
        };
        let range = (stbl.pos + stbl.hdr, stbl.pos + stbl.size);
        if h_type == b"vide" {
            video_ranges.push(range);
        } else if h_type == b"soun" {
            audio_ranges.push(range);
        }
    }
    (video_ranges, audio_ranges)
}

fn sample_track_samples_from_file(
    fh: &mut File,
    file_size: u64,
    moov_payload: &[u8],
    stbl_start: usize,
    stbl_end: usize,
    max_sample_count: Option<usize>,
) -> Result<(usize, Vec<Vec<u8>>)> {
    let tables = parse_stbl_tables(moov_payload, stbl_start, stbl_end);
    if tables.chunk_offsets.is_empty() || tables.sample_sizes.is_empty() {
        return Ok((tables.stsz_count, Vec::new()));
    }
    let mut chunk_sample_ranges = Vec::with_capacity(tables.chunk_offsets.len());
    let mut cur_s_idx = 0usize;
    for c_idx in 0..tables.chunk_offsets.len() {
        let chunk_num = (c_idx + 1) as u32;
        let mut spc = 0usize;
        for &(fc, s_per_c, _) in &tables.stsc_entries {
            if fc <= chunk_num {
                spc = s_per_c as usize;
            } else {
                break;
            }
        }
        chunk_sample_ranges.push((cur_s_idx, spc));
        cur_s_idx += spc;
    }

    let valid_chunks: Vec<usize> = chunk_sample_ranges
        .iter()
        .enumerate()
        .filter(|(_, &(s_start, _))| max_sample_count.is_none_or(|m| s_start < m))
        .map(|(i, _)| i)
        .collect();
    if valid_chunks.is_empty() {
        return Ok((tables.stsz_count, Vec::new()));
    }

    let mut check_indices = vec![valid_chunks[0]];
    if valid_chunks.len() > 2 {
        check_indices.push(valid_chunks[valid_chunks.len() / 2]);
    }
    if valid_chunks.len() > 1 {
        check_indices.push(valid_chunks[valid_chunks.len() - 1]);
    }

    let mut sampled_chunks = Vec::with_capacity(check_indices.len());
    for c_idx in check_indices {
        let off = tables.chunk_offsets[c_idx];
        let (s_start, mut spc) = chunk_sample_ranges[c_idx];
        if let Some(max_sc) = max_sample_count {
            if s_start + spc > max_sc {
                spc = max_sc.saturating_sub(s_start);
            }
        }
        let end_idx = (s_start + spc).min(tables.sample_sizes.len());
        let chunk_len: u64 = tables.sample_sizes[s_start..end_idx]
            .iter()
            .map(|&s| u64::from(s))
            .sum();
        if off.saturating_add(chunk_len) <= file_size {
            let len = usize::try_from(chunk_len).unwrap_or(0);
            let mut buf = vec![0u8; len];
            fh.seek(SeekFrom::Start(off))?;
            fh.read_exact(&mut buf)?;
            sampled_chunks.push(buf);
        } else {
            sampled_chunks.push(Vec::new());
        }
    }
    Ok((tables.stsz_count, sampled_chunks))
}

pub fn verify_payload_integrity(
    orig_path: &Path,
    patched_path: &Path,
) -> Result<BTreeMap<String, String>> {
    let orig_meta = Mp4FileMeta::from_file(orig_path)?;
    let patch_meta = Mp4FileMeta::from_file(patched_path)?;

    let mut res = BTreeMap::new();
    let struct_res = verify_atom_structure_meta(&patch_meta);
    res.insert(
        "atom structure".into(),
        if struct_res.is_valid {
            "PASS"
        } else if struct_res.is_experimental {
            "EXPERIMENTAL"
        } else {
            "FAIL"
        }
        .into(),
    );
    res.insert(
        "trailing data".into(),
        if !struct_res.has_trailing_data {
            "PASS"
        } else {
            "EXPERIMENTAL"
        }
        .into(),
    );

    let (valid_offsets, _) = verify_offsets_meta(&patch_meta);
    res.insert(
        "chunk offsets".into(),
        if valid_offsets {
            "PASS"
        } else {
            "EXPERIMENTAL"
        }
        .into(),
    );

    let (valid_tables, _) = verify_sample_tables_meta(&patch_meta);
    res.insert(
        "sample tables".into(),
        if valid_tables { "PASS" } else { "FAIL" }.into(),
    );

    let mob_rep = verify_mobile_compatibility_meta(&patch_meta);
    res.insert(
        "mobile playback".into(),
        if mob_rep.compatible {
            "PASS"
        } else {
            "EXPERIMENTAL"
        }
        .into(),
    );

    let orig_mdat = orig_meta
        .top_boxes
        .iter()
        .find(|b| &b.typ == b"mdat")
        .map(|b| sample_file_mdat_hashes(orig_path, b.pos + b.hdr, b.size.saturating_sub(b.hdr)))
        .transpose()?;
    let patch_mdat = patch_meta
        .top_boxes
        .iter()
        .find(|b| &b.typ == b"mdat")
        .map(|b| sample_file_mdat_hashes(patched_path, b.pos + b.hdr, b.size.saturating_sub(b.hdr)))
        .transpose()?;
    res.insert(
        "mdat payload".into(),
        match (orig_mdat, patch_mdat) {
            (Some(o), Some(p)) => {
                if o == p {
                    "PASS"
                } else {
                    "FAIL"
                }
            }
            _ => "CHECK",
        }
        .into(),
    );

    let (o_v_ranges, o_a_ranges) = orig_meta
        .moov_payload
        .as_deref()
        .map(find_track_stbl_ranges_in_moov)
        .unwrap_or_default();
    let (p_v_ranges, p_a_ranges) = patch_meta
        .moov_payload
        .as_deref()
        .map(find_track_stbl_ranges_in_moov)
        .unwrap_or_default();

    let mut orig_fh = File::open(orig_path)?;
    let mut patch_fh = File::open(patched_path)?;

    if let (Some(&ov), Some(&pv), Some(omp), Some(pmp)) = (
        o_v_ranges.first(),
        p_v_ranges.first(),
        orig_meta.moov_payload.as_deref(),
        patch_meta.moov_payload.as_deref(),
    ) {
        let (o_cnt, o_chunks) = sample_track_samples_from_file(
            &mut orig_fh,
            orig_meta.file_size,
            omp,
            ov.0,
            ov.1,
            None,
        )?;
        let (p_cnt, p_chunks) = sample_track_samples_from_file(
            &mut patch_fh,
            patch_meta.file_size,
            pmp,
            pv.0,
            pv.1,
            None,
        )?;
        let v_match = !o_chunks.is_empty() && o_chunks == p_chunks && o_cnt == p_cnt;
        res.insert(
            "video payload".into(),
            if v_match { "PASS" } else { "FAIL" }.into(),
        );
    } else {
        res.insert("video payload".into(), "CHECK".into());
    }

    if let (Some(&oa), Some(&pa), Some(omp), Some(pmp)) = (
        o_a_ranges.first(),
        p_a_ranges.first(),
        orig_meta.moov_payload.as_deref(),
        patch_meta.moov_payload.as_deref(),
    ) {
        let (o_cnt, o_chunks) = sample_track_samples_from_file(
            &mut orig_fh,
            orig_meta.file_size,
            omp,
            oa.0,
            oa.1,
            None,
        )?;
        let (p_cnt, p_chunks) = sample_track_samples_from_file(
            &mut patch_fh,
            patch_meta.file_size,
            pmp,
            pa.0,
            pa.1,
            Some(o_cnt),
        )?;
        let a_match = !o_chunks.is_empty() && o_chunks == p_chunks;
        res.insert(
            "audio payload".into(),
            if a_match { "PASS" } else { "FAIL" }.into(),
        );
        if p_cnt > o_cnt {
            res.insert("audio ghost samples".into(), "EXPERIMENTAL".into());
        }
    } else if o_a_ranges.is_empty() && p_a_ranges.is_empty() {
        res.insert("audio payload".into(), "PASS".into());
    } else {
        res.insert("audio payload".into(), "CHECK".into());
    }

    Ok(res)
}

pub fn verify(
    before: &VideoInfo,
    after: &VideoInfo,
    expected_timescale: u32,
    duration_tolerance_s: Option<f64>,
) -> Result<Vec<String>> {
    let tol = duration_tolerance_s.unwrap_or_else(|| (before.duration_s * 0.001).max(0.1));
    let mut problems = Vec::new();
    if after.codec != before.codec {
        problems.push(format!(
            "codec changed {} -> {} (re-encode?)",
            before.codec, after.codec
        ));
    }
    if after.stream_count != before.stream_count {
        problems.push(format!(
            "stream count changed {} -> {}",
            before.stream_count, after.stream_count
        ));
    }
    if (before.width, before.height) != (after.width, after.height) {
        problems.push("resolution changed".into());
    }
    if after.timescale != expected_timescale {
        problems.push(format!(
            "timescale is {}, expected {expected_timescale}",
            after.timescale
        ));
    }
    if after.has_audio != before.has_audio {
        problems.push(format!(
            "audio stream mismatch (before: {}, after: {})",
            before.has_audio, after.has_audio
        ));
    }
    if let (Some(bf), Some(af)) = (before.nb_frames, after.nb_frames) {
        if af != bf {
            problems.push(format!("frame count mismatch (before: {bf}, after: {af})"));
        }
    }
    let duration_delta = (after.duration_s - before.duration_s).abs();
    if duration_delta > tol {
        problems.push(format!(
            "duration difference {duration_delta:.3}s exceeds tolerance {tol:.3}s"
        ));
    }
    if !problems.is_empty() {
        return Err(X1tError::FileOrPatch(problems.join("; ")));
    }
    let mut warnings = Vec::new();
    if duration_delta > 0.0 && duration_delta <= tol {
        warnings.push(format!(
            "minor duration delta: {duration_delta:.3}s (within tolerance)"
        ));
    }
    Ok(warnings)
}

pub fn sample_file_mdat_hashes(
    path: &Path,
    start: u64,
    payload_len: u64,
) -> Result<(u64, String, String, String)> {
    use std::io::Seek;
    use std::io::SeekFrom;
    let mut f = File::open(path)?;
    let sample_sz = payload_len.min(65536) as usize;
    let mut buf = vec![0u8; sample_sz];

    f.seek(SeekFrom::Start(start))?;
    f.read_exact(&mut buf)?;
    let mut h1 = Sha256::new();
    h1.update(&buf);

    let mid_pos = start + payload_len.saturating_sub(sample_sz as u64) / 2;
    f.seek(SeekFrom::Start(mid_pos))?;
    f.read_exact(&mut buf)?;
    let mut h2 = Sha256::new();
    h2.update(&buf);

    let tail_pos = start + payload_len.saturating_sub(sample_sz as u64);
    f.seek(SeekFrom::Start(tail_pos))?;
    f.read_exact(&mut buf)?;
    let mut h3 = Sha256::new();
    h3.update(&buf);

    Ok((
        payload_len,
        h1.finalize_hex(),
        h2.finalize_hex(),
        h3.finalize_hex(),
    ))
}
