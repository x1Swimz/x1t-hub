//! Method V3 (`direct-atom`) and Method V4 (`v4-forensic`) lossless MP4 atom patchers.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use x1t_core::{Result, X1tError};

use crate::mp4::{
    find_children, handler_type, patch_ctts_inplace, patch_elst_inplace, patch_mdhd_inplace,
    patch_stts_inplace, read_box, read_u32, read_u64, scale_int, shift_moov_chunk_offsets_inplace,
    single_child, write_u32, write_u64, BoxSpan, Frac,
};
use crate::sha256::Sha256;
use crate::verifier::verify_atom_structure;

const STREAM_CHUNK: usize = 1024 * 1024;
const MAX_MOOV_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
struct TopBox64 {
    typ: [u8; 4],
    start: u64,
    size: u64,
}

fn scan_top_boxes_file(f: &mut File, total_len: u64) -> Result<Vec<TopBox64>> {
    let mut top = Vec::new();
    let mut pos = 0u64;
    let mut hdr8 = [0u8; 8];
    while pos < total_len {
        if pos + 8 > total_len {
            if top
                .iter()
                .any(|b: &TopBox64| &b.typ == b"moov" || &b.typ == b"mdat")
            {
                break;
            }
            return Err(X1tError::FileOrPatch(format!(
                "Invalid MP4 box header at offset {pos}."
            )));
        }
        f.seek(SeekFrom::Start(pos))?;
        f.read_exact(&mut hdr8)?;
        let size32 = u32::from_be_bytes([hdr8[0], hdr8[1], hdr8[2], hdr8[3]]);
        let typ = [hdr8[4], hdr8[5], hdr8[6], hdr8[7]];
        let (hdr, size) = if size32 == 1 {
            if pos + 16 > total_len {
                if top
                    .iter()
                    .any(|b: &TopBox64| &b.typ == b"moov" || &b.typ == b"mdat")
                {
                    break;
                }
                return Err(X1tError::FileOrPatch(format!(
                    "Invalid extended MP4 box header at offset {pos}."
                )));
            }
            let mut hdr64 = [0u8; 8];
            f.read_exact(&mut hdr64)?;
            (16u64, u64::from_be_bytes(hdr64))
        } else if size32 == 0 {
            (8u64, total_len - pos)
        } else {
            (8u64, u64::from(size32))
        };
        if size < hdr || pos.saturating_add(size) > total_len {
            if top
                .iter()
                .any(|b: &TopBox64| &b.typ == b"moov" || &b.typ == b"mdat")
            {
                break;
            }
            return Err(X1tError::FileOrPatch(format!(
                "Invalid MP4 box size for {:?} at offset {pos}.",
                String::from_utf8_lossy(&typ)
            )));
        }
        top.push(TopBox64 {
            typ,
            start: pos,
            size,
        });
        pos += size;
    }
    Ok(top)
}

fn copy_file_range(
    src: &mut File,
    dst: &mut File,
    start: u64,
    len: u64,
    buf: &mut [u8],
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    if len == 0 {
        return Ok(());
    }
    src.seek(SeekFrom::Start(start))?;
    let mut rem = len;
    while rem > 0 {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(X1tError::Cancelled);
        }
        let take = (rem as usize).min(buf.len());
        let n = src.read(&mut buf[..take])?;
        if n == 0 {
            return Err(X1tError::FileOrPatch(
                "Unexpected EOF while streaming MP4 payload.".into(),
            ));
        }
        dst.write_all(&buf[..n])?;
        rem -= n as u64;
    }
    Ok(())
}

fn parse_top_boxes(data: &[u8]) -> Result<Vec<BoxSpan>> {
    let mut top = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        if pos + 8 > data.len() {
            if top
                .iter()
                .any(|b: &BoxSpan| &b.typ == b"moov" || &b.typ == b"mdat")
            {
                break;
            }
            return Err(X1tError::FileOrPatch(format!(
                "Invalid MP4 box header at offset {pos}."
            )));
        }
        match read_box(data, pos, data.len()) {
            Ok(b) => {
                pos = b.end();
                top.push(b);
            }
            Err(err) => {
                if top
                    .iter()
                    .any(|b: &BoxSpan| &b.typ == b"moov" || &b.typ == b"mdat")
                {
                    break;
                }
                return Err(err);
            }
        }
    }
    Ok(top)
}

pub fn patch_video_track_timescale(
    src: &Path,
    out: &Path,
    target_timescale: u32,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    if target_timescale == 0 {
        return Err(X1tError::FileOrPatch(
            "Timescale must be a positive integer.".into(),
        ));
    }
    if fs::canonicalize(src).ok() == fs::canonicalize(out).ok() {
        return Err(X1tError::FileOrPatch(format!(
            "Output path equals source file ('{}'); refusing in-place overwrite.",
            src.display()
        )));
    }
    let mut f_src = File::open(src)?;
    let total_len = f_src.metadata()?.len();
    let top = scan_top_boxes_file(&mut f_src, total_len)?;

    if top.iter().any(|b| &b.typ == b"moof") {
        return Err(X1tError::FileOrPatch(
            "Fragmented MP4/MOV (moof) is not supported by Direct Atom Method.".into(),
        ));
    }
    let moov_loc = top
        .iter()
        .find(|b| &b.typ == b"moov")
        .copied()
        .ok_or_else(|| {
            X1tError::FileOrPatch("moov box not found; not a standard MP4/MOV container.".into())
        })?;
    if moov_loc.size > MAX_MOOV_BYTES {
        return Err(X1tError::FileOrPatch(format!(
            "moov box is {} bytes (limit {MAX_MOOV_BYTES} bytes).",
            moov_loc.size
        )));
    }
    let moov_len = usize::try_from(moov_loc.size)
        .map_err(|_| X1tError::FileOrPatch("moov box exceeds platform address space.".into()))?;
    let mut moov_buf = vec![0u8; moov_len];
    f_src.seek(SeekFrom::Start(moov_loc.start))?;
    f_src.read_exact(&mut moov_buf)?;
    let moov = read_box(&moov_buf, 0, moov_buf.len())?;

    let mut video_trak: Option<BoxSpan> = None;
    let mut video_mdia: Option<BoxSpan> = None;
    for trak in find_children(&moov_buf, moov, b"trak")? {
        let Ok(mdia) = single_child(&moov_buf, trak, b"mdia") else {
            continue;
        };
        let Ok(hdlr) = single_child(&moov_buf, mdia, b"hdlr") else {
            continue;
        };
        if let Ok(ht) = handler_type(&moov_buf, hdlr) {
            if &ht == b"vide" {
                if video_trak.is_some() {
                    return Err(X1tError::FileOrPatch(
                        "Multiple video tracks are not supported by Direct Atom Method.".into(),
                    ));
                }
                video_trak = Some(trak);
                video_mdia = Some(mdia);
            }
        }
    }
    let (Some(video_trak), Some(mdia)) = (video_trak, video_mdia) else {
        return Err(X1tError::FileOrPatch("Video track not found.".into()));
    };

    let mdhd = single_child(&moov_buf, mdia, b"mdhd")?;
    let off = mdhd.payload_start();
    let ver = moov_buf[off];
    let old_ts_off = match ver {
        0 => off + 12,
        1 => off + 20,
        _ => {
            return Err(X1tError::FileOrPatch(format!(
                "Unsupported mdhd version {ver}."
            )))
        }
    };
    let old_timescale = read_u32(&moov_buf, old_ts_off)?;
    if old_timescale == 0 {
        return Err(X1tError::FileOrPatch(
            "Source video timescale is invalid.".into(),
        ));
    }

    let tmp = out.with_file_name(format!(
        "{}.tmp_direct",
        out.file_name().and_then(|n| n.to_str()).unwrap_or("out")
    ));

    if old_timescale == target_timescale {
        let mut copy_buf = vec![0u8; STREAM_CHUNK];
        let copy_res = (|| -> Result<()> {
            let mut f_out = File::create(&tmp)?;
            copy_file_range(&mut f_src, &mut f_out, 0, total_len, &mut copy_buf, cancel)?;
            f_out.flush()?;
            Ok(())
        })();
        if let Err(e) = copy_res {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp, out) {
            let _ = fs::remove_file(&tmp);
            return Err(X1tError::Io(e));
        }
        return Ok(());
    }

    let scale = Frac::new(i128::from(target_timescale), i128::from(old_timescale))?;
    patch_mdhd_inplace(&mut moov_buf, mdhd, scale, target_timescale)?;

    for edts in find_children(&moov_buf, video_trak, b"edts")? {
        for elst in find_children(&moov_buf, edts, b"elst")? {
            patch_elst_inplace(&mut moov_buf, elst, scale, None)?;
        }
    }

    let minf = single_child(&moov_buf, mdia, b"minf")?;
    let stbl = single_child(&moov_buf, minf, b"stbl")?;
    for stts in find_children(&moov_buf, stbl, b"stts")? {
        patch_stts_inplace(&mut moov_buf, stts, scale)?;
    }
    for ctts in find_children(&moov_buf, stbl, b"ctts")? {
        patch_ctts_inplace(&mut moov_buf, ctts, scale)?;
    }

    let mdat_before_moov = top
        .iter()
        .find(|b| &b.typ == b"mdat")
        .copied()
        .filter(|mdat| moov_loc.start > mdat.start);

    if mdat_before_moov.is_some() {
        shift_moov_chunk_offsets_inplace(&mut moov_buf, moov, moov_loc.size as i64)?;
    }

    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(X1tError::Cancelled);
    }

    let write_res = (|| -> Result<()> {
        let mut f_out = File::create(&tmp)?;
        let mut copy_buf = vec![0u8; STREAM_CHUNK];
        let moov_end = moov_loc.start + moov_loc.size;
        if let Some(mdat) = mdat_before_moov {
            copy_file_range(&mut f_src, &mut f_out, 0, mdat.start, &mut copy_buf, cancel)?;
            f_out.write_all(&moov_buf)?;
            copy_file_range(
                &mut f_src,
                &mut f_out,
                mdat.start,
                moov_loc.start - mdat.start,
                &mut copy_buf,
                cancel,
            )?;
            copy_file_range(
                &mut f_src,
                &mut f_out,
                moov_end,
                total_len - moov_end,
                &mut copy_buf,
                cancel,
            )?;
        } else {
            copy_file_range(
                &mut f_src,
                &mut f_out,
                0,
                moov_loc.start,
                &mut copy_buf,
                cancel,
            )?;
            f_out.write_all(&moov_buf)?;
            copy_file_range(
                &mut f_src,
                &mut f_out,
                moov_end,
                total_len - moov_end,
                &mut copy_buf,
                cancel,
            )?;
        }
        f_out.flush()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    let struct_res = verify_atom_structure(&tmp)?;
    if !struct_res.is_valid {
        let _ = fs::remove_file(&tmp);
        return Err(X1tError::FileOrPatch(format!(
            "Post-patch structural verification failed: {}",
            struct_res.details.join("; ")
        )));
    }
    if let Err(e) = fs::rename(&tmp, out) {
        let _ = fs::remove_file(&tmp);
        return Err(X1tError::Io(e));
    }
    Ok(())
}

pub struct MethodV4Config<'a> {
    pub src: &'a Path,
    pub out: &'a Path,
    pub target_timescale: u32,
    pub sync_mvhd: bool,
    pub strict_lossless: bool,
    pub preserve_video: bool,
    pub preserve_audio: bool,
    pub dry_run: bool,
}

fn sha256_mdat_payload(data: &[u8], top: &[BoxSpan]) -> Result<String> {
    let mdat = top
        .iter()
        .find(|b| &b.typ == b"mdat")
        .ok_or_else(|| X1tError::FileOrPatch("Source file has no mdat box.".into()))?;
    let mut h = Sha256::new();
    h.update(&data[mdat.payload_start()..mdat.end()]);
    Ok(h.finalize_hex())
}

fn hash_track_samples(data: &[u8], stbl: BoxSpan) -> Result<String> {
    let stsz = single_child(data, stbl, b"stsz")?;
    let stsc = single_child(data, stbl, b"stsc")?;
    let stco_list = find_children(data, stbl, b"stco")?;
    let co64_list = find_children(data, stbl, b"co64")?;

    let mut chunk_offsets = Vec::new();
    if let Some(&stco) = stco_list.first() {
        let off = stco.payload_start();
        let cnt = read_u32(data, off + 4)? as usize;
        for i in 0..cnt {
            chunk_offsets.push(u64::from(read_u32(data, off + 8 + i * 4)?));
        }
    } else if let Some(&co64) = co64_list.first() {
        let off = co64.payload_start();
        let cnt = read_u32(data, off + 4)? as usize;
        for i in 0..cnt {
            chunk_offsets.push(read_u64(data, off + 8 + i * 8)?);
        }
    } else {
        return Ok(String::new());
    }

    let s_off = stsz.payload_start();
    let def_sz = read_u32(data, s_off + 4)?;
    let s_cnt = read_u32(data, s_off + 8)? as usize;
    let mut sample_sizes = Vec::with_capacity(s_cnt);
    if def_sz > 0 {
        sample_sizes.resize(s_cnt, def_sz);
    } else {
        for i in 0..s_cnt {
            sample_sizes.push(read_u32(data, s_off + 12 + i * 4)?);
        }
    }

    let sc_off = stsc.payload_start();
    let sc_cnt = read_u32(data, sc_off + 4)? as usize;
    let mut stsc_table = Vec::with_capacity(sc_cnt);
    for i in 0..sc_cnt {
        let p = sc_off + 8 + i * 12;
        stsc_table.push((
            read_u32(data, p)?,
            read_u32(data, p + 4)?,
            read_u32(data, p + 8)?,
        ));
    }

    let mut hasher = Sha256::new();
    let mut sample_idx = 0usize;
    for (c_idx, &c_off) in chunk_offsets.iter().enumerate() {
        if sample_idx >= sample_sizes.len() {
            break;
        }
        let chunk_num = (c_idx + 1) as u32;
        let mut spc = 0u32;
        for &(fc, s_per_c, _) in &stsc_table {
            if fc <= chunk_num {
                spc = s_per_c;
            } else {
                break;
            }
        }
        let mut cur_off = c_off as usize;
        for _ in 0..spc {
            if sample_idx >= sample_sizes.len() {
                break;
            }
            let sz = sample_sizes[sample_idx] as usize;
            if cur_off.saturating_add(sz) <= data.len() {
                hasher.update(&data[cur_off..cur_off + sz]);
            }
            cur_off += sz;
            sample_idx += 1;
        }
    }
    Ok(hasher.finalize_hex())
}

fn find_track_hashes(
    data: &[u8],
    moov: BoxSpan,
) -> Result<(Option<String>, Option<String>, Option<u32>)> {
    let mut v_hash = None;
    let mut a_hash = None;
    let mut v_ts = None;
    for trak in find_children(data, moov, b"trak")? {
        let Ok(mdia) = single_child(data, trak, b"mdia") else {
            continue;
        };
        let Ok(hdlr) = single_child(data, mdia, b"hdlr") else {
            continue;
        };
        let Ok(ht) = handler_type(data, hdlr) else {
            continue;
        };
        let Ok(minf) = single_child(data, mdia, b"minf") else {
            continue;
        };
        let Ok(stbl) = single_child(data, minf, b"stbl") else {
            continue;
        };
        if &ht == b"vide" && v_hash.is_none() {
            let mdhd = single_child(data, mdia, b"mdhd")?;
            let off = mdhd.payload_start();
            let ts = match data[off] {
                0 => read_u32(data, off + 12)?,
                1 => read_u32(data, off + 20)?,
                _ => 0,
            };
            v_ts = Some(ts);
            v_hash = Some(hash_track_samples(data, stbl)?);
        } else if &ht == b"soun" && a_hash.is_none() {
            a_hash = Some(hash_track_samples(data, stbl)?);
        }
    }
    Ok((v_hash, a_hash, v_ts))
}

fn patch_mvhd_timescale(data: &mut [u8], mvhd: BoxSpan, target_ts: u32) -> Result<Frac> {
    let off = mvhd.payload_start();
    let ver = data[off];
    if ver == 0 && mvhd.size >= mvhd.header_size + 24 {
        let old_ts = read_u32(data, off + 12)?;
        if old_ts == 0 {
            return Ok(Frac::one());
        }
        let scale = Frac::new(i128::from(target_ts), i128::from(old_ts))?;
        let old_dur = read_u32(data, off + 16)?;
        let new_dur = scale_int(i128::from(old_dur), scale, false, 32)? as u32;
        write_u32(data, off + 12, target_ts)?;
        write_u32(data, off + 16, new_dur)?;
        return Ok(scale);
    }
    if ver == 1 && mvhd.size >= mvhd.header_size + 36 {
        let old_ts = read_u32(data, off + 20)?;
        if old_ts == 0 {
            return Ok(Frac::one());
        }
        let scale = Frac::new(i128::from(target_ts), i128::from(old_ts))?;
        let old_dur = read_u64(data, off + 24)?;
        let new_dur = scale_int(i128::from(old_dur), scale, false, 64)? as u64;
        write_u32(data, off + 20, target_ts)?;
        write_u64(data, off + 24, new_dur)?;
        return Ok(scale);
    }
    Ok(Frac::one())
}

fn patch_tkhd_duration(data: &mut [u8], tkhd: BoxSpan, scale: Frac) -> Result<()> {
    let off = tkhd.payload_start();
    let ver = data[off];
    if ver == 0 && tkhd.size >= tkhd.header_size + 24 {
        let old_dur = read_u32(data, off + 20)?;
        let new_dur = scale_int(i128::from(old_dur), scale, false, 32)? as u32;
        write_u32(data, off + 20, new_dur)?;
    } else if ver == 1 && tkhd.size >= tkhd.header_size + 36 {
        let old_dur = read_u64(data, off + 28)?;
        let new_dur = scale_int(i128::from(old_dur), scale, false, 64)? as u64;
        write_u64(data, off + 28, new_dur)?;
    }
    Ok(())
}

pub fn execute_v4<FLog>(
    cfg: &MethodV4Config<'_>,
    mut emit: FLog,
    cancel: Option<&AtomicBool>,
) -> Result<()>
where
    FLog: FnMut(&str),
{
    emit("[INIT] Method V4 Direct Forensic Patch Engine");
    if cfg.target_timescale == 0 {
        return Err(X1tError::FileOrPatch(
            "Target timescale must be a positive integer.".into(),
        ));
    }
    if fs::canonicalize(cfg.src).ok() == fs::canonicalize(cfg.out).ok() {
        return Err(X1tError::FileOrPatch(
            "Refusing to patch in-place: destination path identical to source.".into(),
        ));
    }

    emit(&format!(
        "[READ] {}",
        cfg.src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
    ));
    let raw = fs::read(cfg.src)?;
    let mut data = raw.clone();

    let top = parse_top_boxes(&data)?;
    if top.iter().any(|b| &b.typ == b"moof") {
        return Err(X1tError::FileOrPatch(
            "Fragmented MP4 (moof) is not supported by Method V4 direct patch.".into(),
        ));
    }
    let orig_mdat_sha = sha256_mdat_payload(&data, &top)?;
    let moov = top
        .iter()
        .find(|b| &b.typ == b"moov")
        .copied()
        .ok_or_else(|| X1tError::FileOrPatch("moov container box not found.".into()))?;
    let (orig_v_hash, orig_a_hash, old_ts_opt) = find_track_hashes(&data, moov)?;

    emit("[PARSE] MP4 atoms");
    let mut video_trak: Option<BoxSpan> = None;
    let mut video_mdia: Option<BoxSpan> = None;
    for trak in find_children(&data, moov, b"trak")? {
        let Ok(mdia) = single_child(&data, trak, b"mdia") else {
            continue;
        };
        let Ok(hdlr) = single_child(&data, mdia, b"hdlr") else {
            continue;
        };
        if let Ok(ht) = handler_type(&data, hdlr) {
            if &ht == b"vide" {
                video_trak = Some(trak);
                video_mdia = Some(mdia);
                break;
            }
        }
    }
    let (Some(video_trak), Some(mdia)) = (video_trak, video_mdia) else {
        return Err(X1tError::FileOrPatch(
            "No video track found in source file.".into(),
        ));
    };

    let old_timescale = old_ts_opt.unwrap_or(0);
    if old_timescale == 0 {
        return Err(X1tError::FileOrPatch("Invalid source timescale.".into()));
    }
    let scale = Frac::new(i128::from(cfg.target_timescale), i128::from(old_timescale))?;

    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(X1tError::Cancelled);
    }

    emit("[PATCH] mdhd.timescale");
    let mdhd = single_child(&data, mdia, b"mdhd")?;
    patch_mdhd_inplace(&mut data, mdhd, scale, cfg.target_timescale)?;

    let mut mvhd_scale: Option<Frac> = None;
    if cfg.sync_mvhd {
        emit("[PATCH] mvhd.timescale");
        let mvhd = single_child(&data, moov, b"mvhd")?;
        let ms = patch_mvhd_timescale(&mut data, mvhd, cfg.target_timescale)?;
        mvhd_scale = Some(ms);
        for trak in find_children(&data, moov, b"trak")? {
            let tkhd = single_child(&data, trak, b"tkhd")?;
            patch_tkhd_duration(&mut data, tkhd, ms)?;
            if trak.start != video_trak.start {
                for edts in find_children(&data, trak, b"edts")? {
                    for elst in find_children(&data, edts, b"elst")? {
                        patch_elst_inplace(&mut data, elst, Frac::one(), Some(ms))?;
                    }
                }
            }
        }
    }

    emit("[PATCH] timing tables");
    for edts in find_children(&data, video_trak, b"edts")? {
        for elst in find_children(&data, edts, b"elst")? {
            patch_elst_inplace(&mut data, elst, scale, mvhd_scale)?;
        }
    }
    let minf = single_child(&data, mdia, b"minf")?;
    let stbl = single_child(&data, minf, b"stbl")?;
    for stts in find_children(&data, stbl, b"stts")? {
        patch_stts_inplace(&mut data, stts, scale)?;
    }
    for ctts in find_children(&data, stbl, b"ctts")? {
        patch_ctts_inplace(&mut data, ctts, scale)?;
    }

    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(X1tError::Cancelled);
    }

    let tmp_out = cfg.out.with_file_name(format!(
        "{}.tmp_v4",
        cfg.out
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("out")
    ));
    if cfg.dry_run {
        emit("[DRY RUN] Simulation mode active; output file write skipped.");
    } else {
        fs::write(&tmp_out, &data)?;
    }

    emit("[VERIFY] mdat hash");
    let patched_top = parse_top_boxes(&data)?;
    let patched_mdat_sha = sha256_mdat_payload(&data, &patched_top)?;
    if cfg.strict_lossless && orig_mdat_sha != patched_mdat_sha {
        if !cfg.dry_run {
            let _ = fs::remove_file(&tmp_out);
        }
        return Err(X1tError::FileOrPatch(
            "CRITICAL: mdat payload hash mismatch; video bytes were modified.".into(),
        ));
    }

    let patched_moov = patched_top
        .iter()
        .find(|b| &b.typ == b"moov")
        .copied()
        .ok_or_else(|| X1tError::FileOrPatch("moov missing after patch".into()))?;
    let (patch_v_hash, patch_a_hash, patch_v_ts) = find_track_hashes(&data, patched_moov)?;

    if cfg.preserve_video || cfg.strict_lossless {
        emit("[VERIFY] video payload");
        if orig_v_hash != patch_v_hash {
            if !cfg.dry_run {
                let _ = fs::remove_file(&tmp_out);
            }
            return Err(X1tError::FileOrPatch(
                "CRITICAL: Video sample payload hash mismatch.".into(),
            ));
        }
    }
    if cfg.preserve_audio || cfg.strict_lossless {
        emit("[VERIFY] audio payload");
        if orig_a_hash != patch_a_hash {
            if !cfg.dry_run {
                let _ = fs::remove_file(&tmp_out);
            }
            return Err(X1tError::FileOrPatch(
                "CRITICAL: Audio sample payload hash mismatch.".into(),
            ));
        }
    }

    emit("[VERIFY] MP4 structure");
    if patch_v_ts.is_some_and(|ts| ts != cfg.target_timescale) {
        if !cfg.dry_run {
            let _ = fs::remove_file(&tmp_out);
        }
        return Err(X1tError::FileOrPatch(format!(
            "Verification failed: expected timescale {}, got {:?}",
            cfg.target_timescale, patch_v_ts
        )));
    }

    if !cfg.dry_run {
        if let Err(e) = fs::rename(&tmp_out, cfg.out) {
            let _ = fs::remove_file(&tmp_out);
            return Err(X1tError::Io(e));
        }
    }
    emit("[SUCCESS] lossless patch complete");
    Ok(())
}
