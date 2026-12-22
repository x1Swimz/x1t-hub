//! Pure-Rust ISO-BMFF MP4 box/atom parser, modifier, and writer.

use x1t_core::{Result, X1tError};

/// Exact rational number matching Python `fractions.Fraction` semantics for timescale math.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frac {
    pub num: i128,
    pub den: i128,
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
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

impl Frac {
    pub fn new(num: i128, den: i128) -> Result<Self> {
        if den == 0 {
            return Err(X1tError::FileOrPatch("zero denominator in fraction".into()));
        }
        let g = gcd_u128(num.unsigned_abs(), den.unsigned_abs());
        let den_mag = den.unsigned_abs() / g;
        let num_mag = num.unsigned_abs() / g;
        let neg = (num < 0) ^ (den < 0);
        let red_den = i128::try_from(den_mag)
            .map_err(|_| X1tError::FileOrPatch("fraction overflow".into()))?;
        let red_num = if neg {
            if num_mag == (i128::MAX as u128) + 1 {
                i128::MIN
            } else {
                -(i128::try_from(num_mag)
                    .map_err(|_| X1tError::FileOrPatch("fraction overflow".into()))?)
            }
        } else {
            i128::try_from(num_mag)
                .map_err(|_| X1tError::FileOrPatch("fraction overflow".into()))?
        };
        Ok(Self {
            num: red_num,
            den: red_den,
        })
    }

    pub fn zero() -> Self {
        Self { num: 0, den: 1 }
    }

    pub fn one() -> Self {
        Self { num: 1, den: 1 }
    }

    pub fn from_int(v: i128) -> Self {
        Self { num: v, den: 1 }
    }

    pub fn checked_add(self, other: Self) -> Result<Self> {
        let num = self
            .num
            .checked_mul(other.den)
            .and_then(|a| {
                other
                    .num
                    .checked_mul(self.den)
                    .and_then(|b| a.checked_add(b))
            })
            .ok_or_else(|| X1tError::FileOrPatch("fraction overflow".into()))?;
        let den = self
            .den
            .checked_mul(other.den)
            .ok_or_else(|| X1tError::FileOrPatch("fraction overflow".into()))?;
        Self::new(num, den)
    }

    pub fn checked_mul(self, other: Self) -> Result<Self> {
        let g1 = gcd_u128(self.num.unsigned_abs(), other.den.unsigned_abs());
        let g2 = gcd_u128(other.num.unsigned_abs(), self.den.unsigned_abs());
        let n1 = (self.num.unsigned_abs() / g1)
            .checked_mul(other.num.unsigned_abs() / g2)
            .ok_or_else(|| X1tError::FileOrPatch("fraction overflow".into()))?;
        let d1 = (self.den.unsigned_abs() / g2)
            .checked_mul(other.den.unsigned_abs() / g1)
            .ok_or_else(|| X1tError::FileOrPatch("fraction overflow".into()))?;
        let neg = (self.num < 0) ^ (other.num < 0) ^ (self.den < 0) ^ (other.den < 0);
        let den =
            i128::try_from(d1).map_err(|_| X1tError::FileOrPatch("fraction overflow".into()))?;
        let num = if neg {
            if n1 == (i128::MAX as u128) + 1 {
                i128::MIN
            } else {
                -(i128::try_from(n1)
                    .map_err(|_| X1tError::FileOrPatch("fraction overflow".into()))?)
            }
        } else {
            i128::try_from(n1).map_err(|_| X1tError::FileOrPatch("fraction overflow".into()))?
        };
        Self::new(num, den)
    }

    /// Round half-up matching Python `int(exact + Fraction(1, 2))` for >= 0 and `-int(-exact + Fraction(1, 2))` for < 0.
    /// Computed via quotient/remainder on `u128` to avoid overflow for large `|num|` or `den`.
    pub fn round_half_up(self) -> i128 {
        let q = self.num / self.den;
        let rem_abs = (self.num % self.den).unsigned_abs();
        let den_abs = self.den.unsigned_abs();
        let half_up = rem_abs >= (den_abs / 2) + (den_abs % 2);
        if half_up {
            if (self.num < 0) ^ (self.den < 0) {
                q - 1
            } else {
                q + 1
            }
        } else {
            q
        }
    }
}

pub fn scale_int(value: i128, scale: Frac, signed: bool, bits: u32) -> Result<i128> {
    if value == -1 && signed {
        return Ok(-1);
    }
    let exact = Frac::from_int(value).checked_mul(scale)?;
    let scaled = exact.round_half_up();
    let (lo, hi): (i128, i128) = if signed {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else if bits == 64 {
        (0, i128::from(u64::MAX))
    } else {
        (0, (1i128 << bits) - 1)
    };
    if scaled < lo || scaled > hi {
        return Err(X1tError::FileOrPatch(format!(
            "Scaled timing value {scaled} does not fit {bits}-bit field."
        )));
    }
    Ok(scaled)
}

pub fn scale_deltas(deltas: &[u32], scale: Frac) -> Result<Vec<u32>> {
    let mut out = Vec::with_capacity(deltas.len());
    let mut cumulative = Frac::zero();
    let mut prev_target = 0i128;
    for &delta in deltas {
        let term = Frac::from_int(i128::from(delta)).checked_mul(scale)?;
        cumulative = cumulative.checked_add(term)?;
        let target = cumulative.round_half_up();
        let out_delta = target - prev_target;
        if out_delta <= 0 {
            return Err(X1tError::FileOrPatch(
                "Timescale conversion produced non-positive sample duration.".into(),
            ));
        }
        let d_u32 = u32::try_from(out_delta).map_err(|_| {
            X1tError::FileOrPatch("Timescale conversion produced an oversized stts delta.".into())
        })?;
        out.push(d_u32);
        prev_target = target;
    }
    Ok(out)
}

pub fn compress_runs(values: &[u32]) -> Vec<(u32, u32)> {
    let Some(&first) = values.first() else {
        return Vec::new();
    };
    let mut runs = Vec::new();
    let mut current = first;
    let mut count = 1u32;
    for &val in &values[1..] {
        if val == current && count < u32::MAX {
            count += 1;
        } else {
            runs.push((count, current));
            current = val;
            count = 1;
        }
    }
    runs.push((count, current));
    runs
}

#[inline]
pub fn read_u16(b: &[u8], off: usize) -> Result<u16> {
    let s = b
        .get(off..off + 2)
        .ok_or_else(|| X1tError::FileOrPatch("truncated u16 in MP4 atom".into()))?;
    Ok(u16::from_be_bytes([s[0], s[1]]))
}

#[inline]
pub fn read_u32(b: &[u8], off: usize) -> Result<u32> {
    let s = b
        .get(off..off + 4)
        .ok_or_else(|| X1tError::FileOrPatch("truncated u32 in MP4 atom".into()))?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
pub fn read_i32(b: &[u8], off: usize) -> Result<i32> {
    let s = b
        .get(off..off + 4)
        .ok_or_else(|| X1tError::FileOrPatch("truncated i32 in MP4 atom".into()))?;
    Ok(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
pub fn read_u64(b: &[u8], off: usize) -> Result<u64> {
    let s = b
        .get(off..off + 8)
        .ok_or_else(|| X1tError::FileOrPatch("truncated u64 in MP4 atom".into()))?;
    Ok(u64::from_be_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

#[inline]
pub fn read_i64(b: &[u8], off: usize) -> Result<i64> {
    let s = b
        .get(off..off + 8)
        .ok_or_else(|| X1tError::FileOrPatch("truncated i64 in MP4 atom".into()))?;
    Ok(i64::from_be_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

#[inline]
pub fn write_u32(b: &mut [u8], off: usize, val: u32) -> Result<()> {
    let s = b
        .get_mut(off..off + 4)
        .ok_or_else(|| X1tError::FileOrPatch("out of bounds write_u32".into()))?;
    s.copy_from_slice(&val.to_be_bytes());
    Ok(())
}

#[inline]
pub fn write_i32(b: &mut [u8], off: usize, val: i32) -> Result<()> {
    let s = b
        .get_mut(off..off + 4)
        .ok_or_else(|| X1tError::FileOrPatch("out of bounds write_i32".into()))?;
    s.copy_from_slice(&val.to_be_bytes());
    Ok(())
}

#[inline]
pub fn write_u64(b: &mut [u8], off: usize, val: u64) -> Result<()> {
    let s = b
        .get_mut(off..off + 8)
        .ok_or_else(|| X1tError::FileOrPatch("out of bounds write_u64".into()))?;
    s.copy_from_slice(&val.to_be_bytes());
    Ok(())
}

#[inline]
pub fn write_i64(b: &mut [u8], off: usize, val: i64) -> Result<()> {
    let s = b
        .get_mut(off..off + 8)
        .ok_or_else(|| X1tError::FileOrPatch("out of bounds write_i64".into()))?;
    s.copy_from_slice(&val.to_be_bytes());
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct BoxSpan {
    pub start: usize,
    pub size: usize,
    pub header_size: usize,
    pub typ: [u8; 4],
}

impl BoxSpan {
    pub fn payload_start(self) -> usize {
        self.start + self.header_size
    }

    pub fn end(self) -> usize {
        self.start + self.size
    }
}

pub fn read_box(data: &[u8], pos: usize, limit: usize) -> Result<BoxSpan> {
    if pos + 8 > limit || limit > data.len() {
        return Err(X1tError::FileOrPatch(format!(
            "Invalid MP4 box header at offset {pos}."
        )));
    }
    let size32 = read_u32(data, pos)?;
    let typ: [u8; 4] = [data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]];
    let (header, size) = if size32 == 1 {
        if pos + 16 > limit {
            return Err(X1tError::FileOrPatch(format!(
                "Invalid extended MP4 box header at offset {pos}."
            )));
        }
        let s64 = read_u64(data, pos + 8)?;
        let s_usize = usize::try_from(s64)
            .map_err(|_| X1tError::FileOrPatch(format!("MP4 box too large at offset {pos}.")))?;
        (16usize, s_usize)
    } else if size32 == 0 {
        (8usize, limit - pos)
    } else {
        (8usize, size32 as usize)
    };
    if size < header || pos.saturating_add(size) > limit {
        return Err(X1tError::FileOrPatch(format!(
            "Invalid MP4 box size for {:?} at offset {pos}.",
            String::from_utf8_lossy(&typ)
        )));
    }
    Ok(BoxSpan {
        start: pos,
        size,
        header_size: header,
        typ,
    })
}

pub fn children(data: &[u8], parent: BoxSpan) -> Result<Vec<BoxSpan>> {
    let mut pos = parent.payload_start();
    let end = parent.end();
    let mut out = Vec::new();
    while pos < end {
        let b = read_box(data, pos, end)?;
        pos = b.end();
        out.push(b);
    }
    if pos != end {
        return Err(X1tError::FileOrPatch(format!(
            "Malformed child boxes in {:?}.",
            String::from_utf8_lossy(&parent.typ)
        )));
    }
    Ok(out)
}

pub fn find_children(data: &[u8], parent: BoxSpan, typ: &[u8; 4]) -> Result<Vec<BoxSpan>> {
    Ok(children(data, parent)?
        .into_iter()
        .filter(|b| &b.typ == typ)
        .collect())
}

pub fn single_child(data: &[u8], parent: BoxSpan, typ: &[u8; 4]) -> Result<BoxSpan> {
    find_children(data, parent, typ)?
        .into_iter()
        .next()
        .ok_or_else(|| {
            X1tError::FileOrPatch(format!(
                "Required MP4 box {} not found.",
                String::from_utf8_lossy(typ)
            ))
        })
}

pub fn handler_type(data: &[u8], hdlr: BoxSpan) -> Result<[u8; 4]> {
    if hdlr.size < hdlr.header_size + 12 {
        return Err(X1tError::FileOrPatch("Malformed hdlr box.".into()));
    }
    let off = hdlr.payload_start() + 8;
    Ok([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

/// Tree representation for modifying & re-serializing `moov` and nested atoms.
#[derive(Debug, Clone)]
pub struct Atom {
    pub typ: [u8; 4],
    pub header_size: u8,
    pub prefix: Vec<u8>,
    pub payload: Vec<u8>,
    pub children: Option<Vec<Atom>>,
}

impl Atom {
    pub fn leaf(typ: [u8; 4], payload: Vec<u8>) -> Self {
        Self {
            typ,
            header_size: 8,
            prefix: Vec::new(),
            payload,
            children: None,
        }
    }

    pub fn container(typ: [u8; 4], children: Vec<Atom>) -> Self {
        Self {
            typ,
            header_size: 8,
            prefix: Vec::new(),
            payload: Vec::new(),
            children: Some(children),
        }
    }

    pub fn payload_bytes(&self) -> Vec<u8> {
        if let Some(ref kids) = self.children {
            let mut buf = Vec::with_capacity(self.prefix.len() + kids.len() * 32);
            buf.extend_from_slice(&self.prefix);
            for child in kids {
                buf.extend_from_slice(&child.to_bytes());
            }
            buf
        } else {
            self.payload.clone()
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let payload = self.payload_bytes();
        let size32 = (self.header_size as usize).saturating_add(payload.len());
        if self.header_size == 16 || size32 > u32::MAX as usize {
            let total64 = 16u64 + payload.len() as u64;
            let mut out = Vec::with_capacity(16 + payload.len());
            out.extend_from_slice(&1u32.to_be_bytes());
            out.extend_from_slice(&self.typ);
            out.extend_from_slice(&total64.to_be_bytes());
            out.extend_from_slice(&payload);
            out
        } else {
            let mut out = Vec::with_capacity(8 + payload.len());
            out.extend_from_slice(&(size32 as u32).to_be_bytes());
            out.extend_from_slice(&self.typ);
            out.extend_from_slice(&payload);
            out
        }
    }

    pub fn find(&self, typ: &[u8; 4]) -> Option<&Atom> {
        self.children.as_ref()?.iter().find(|c| &c.typ == typ)
    }

    pub fn find_mut(&mut self, typ: &[u8; 4]) -> Option<&mut Atom> {
        self.children.as_mut()?.iter_mut().find(|c| &c.typ == typ)
    }

    pub fn require(&self, typ: &[u8; 4]) -> Result<&Atom> {
        self.find(typ).ok_or_else(|| {
            X1tError::FileOrPatch(format!(
                "missing '{}' box inside '{}'",
                String::from_utf8_lossy(typ),
                String::from_utf8_lossy(&self.typ)
            ))
        })
    }

    pub fn require_mut(&mut self, typ: &[u8; 4]) -> Result<&mut Atom> {
        let parent_name = String::from_utf8_lossy(&self.typ).into_owned();
        self.find_mut(typ).ok_or_else(|| {
            X1tError::FileOrPatch(format!(
                "missing '{}' box inside '{parent_name}'",
                String::from_utf8_lossy(typ)
            ))
        })
    }
}

pub fn build_box(typ: &[u8; 4], payload: &[u8], force_largesize: bool) -> Vec<u8> {
    let total32 = payload.len() as u64 + 8;
    if force_largesize || total32 > u64::from(u32::MAX) {
        let total64 = payload.len() as u64 + 16;
        let mut out = Vec::with_capacity(16 + payload.len());
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(typ);
        out.extend_from_slice(&total64.to_be_bytes());
        out.extend_from_slice(payload);
        out
    } else {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&(total32 as u32).to_be_bytes());
        out.extend_from_slice(typ);
        out.extend_from_slice(payload);
        out
    }
}

pub fn build_full_box(
    typ: &[u8; 4],
    version: u8,
    flags: u32,
    payload: &[u8],
    force_largesize: bool,
) -> Vec<u8> {
    let v_flg = (u32::from(version) << 24) | (flags & 0x00FF_FFFF);
    let mut inner = Vec::with_capacity(4 + payload.len());
    inner.extend_from_slice(&v_flg.to_be_bytes());
    inner.extend_from_slice(payload);
    build_box(typ, &inner, force_largesize)
}

pub fn build_stts(runs: &[(u32, u32)]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + runs.len() * 8);
    payload.extend_from_slice(&(runs.len() as u32).to_be_bytes());
    for &(c, d) in runs {
        payload.extend_from_slice(&c.to_be_bytes());
        payload.extend_from_slice(&d.to_be_bytes());
    }
    build_full_box(b"stts", 0, 0, &payload, false)
}

pub fn build_stsz(sizes: &[u32]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(8 + sizes.len() * 4);
    payload.extend_from_slice(&0u32.to_be_bytes());
    payload.extend_from_slice(&(sizes.len() as u32).to_be_bytes());
    for &s in sizes {
        payload.extend_from_slice(&s.to_be_bytes());
    }
    build_full_box(b"stsz", 0, 0, &payload, false)
}

pub fn build_stsc(entries: &[(u32, u32, u32)]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + entries.len() * 12);
    payload.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for &(fc, spc, didx) in entries {
        payload.extend_from_slice(&fc.to_be_bytes());
        payload.extend_from_slice(&spc.to_be_bytes());
        payload.extend_from_slice(&didx.to_be_bytes());
    }
    build_full_box(b"stsc", 0, 0, &payload, false)
}

pub fn build_stco_or_co64(offsets: &[u64], force_co64: bool) -> Vec<u8> {
    let fits_32 = !force_co64 && offsets.iter().all(|&o| o <= u64::from(u32::MAX));
    if fits_32 {
        let mut payload = Vec::with_capacity(4 + offsets.len() * 4);
        payload.extend_from_slice(&(offsets.len() as u32).to_be_bytes());
        for &off in offsets {
            payload.extend_from_slice(&(off as u32).to_be_bytes());
        }
        build_full_box(b"stco", 0, 0, &payload, false)
    } else {
        let mut payload = Vec::with_capacity(4 + offsets.len() * 8);
        payload.extend_from_slice(&(offsets.len() as u32).to_be_bytes());
        for &off in offsets {
            payload.extend_from_slice(&off.to_be_bytes());
        }
        build_full_box(b"co64", 0, 0, &payload, false)
    }
}

pub fn build_elst_single(segment_duration: i64, media_time: i64) -> Vec<u8> {
    let elst = if segment_duration > i64::from(i32::MAX) || media_time > i64::from(i32::MAX) {
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&1u32.to_be_bytes());
        payload.extend_from_slice(&segment_duration.to_be_bytes());
        payload.extend_from_slice(&media_time.to_be_bytes());
        payload.extend_from_slice(&1i16.to_be_bytes());
        payload.extend_from_slice(&0i16.to_be_bytes());
        build_full_box(b"elst", 1, 0, &payload, false)
    } else {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&1u32.to_be_bytes());
        payload.extend_from_slice(&(segment_duration as i32).to_be_bytes());
        payload.extend_from_slice(&(media_time as i32).to_be_bytes());
        payload.extend_from_slice(&1i16.to_be_bytes());
        payload.extend_from_slice(&0i16.to_be_bytes());
        build_full_box(b"elst", 0, 0, &payload, false)
    };
    build_box(b"edts", &elst, false)
}

#[derive(Debug, Clone)]
pub struct RawAtom {
    pub typ: [u8; 4],
    pub start: usize,
    pub size: usize,
    pub header_size: usize,
    pub data: Vec<u8>,
}

impl RawAtom {
    pub fn payload(&self) -> &[u8] {
        &self.data[self.header_size..]
    }
}

pub fn parse_raw_atoms(data: &[u8], start: usize, limit: Option<usize>) -> Vec<RawAtom> {
    let lim = limit.unwrap_or(data.len()).min(data.len());
    let mut pos = start;
    let mut atoms = Vec::new();
    while pos < lim {
        if pos + 8 > lim {
            break;
        }
        let Ok(s32) = read_u32(data, pos) else { break };
        let typ = [data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]];
        if !typ.iter().all(|&b| (32..=126).contains(&b)) {
            break;
        }
        let (hdr, size) = if s32 == 1 {
            if pos + 16 > lim {
                break;
            }
            let Ok(s64) = read_u64(data, pos + 8) else {
                break;
            };
            (16usize, usize::try_from(s64).unwrap_or(usize::MAX))
        } else if s32 == 0 {
            (8usize, lim - pos)
        } else {
            (8usize, s32 as usize)
        };
        if size < hdr || pos.saturating_add(size) > lim {
            break;
        }
        atoms.push(RawAtom {
            typ,
            start: pos,
            size,
            header_size: hdr,
            data: data[pos..pos + size].to_vec(),
        });
        pos += size;
        if s32 == 0 {
            break;
        }
    }
    atoms
}

/// Shift all `stco`/`co64` chunk offsets inside an `Atom` tree by `delta` if `offset >= min_offset`.
pub fn shift_chunk_offsets_in_atom(atom: &mut Atom, delta: i64, min_offset: u64) -> Result<()> {
    if let Some(ref mut kids) = atom.children {
        for child in kids {
            shift_chunk_offsets_in_atom(child, delta, min_offset)?;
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
    for idx in 0..count {
        let pos = 8 + idx * step;
        let offset = if is_32 {
            u64::from(read_u32(&atom.payload, pos)?)
        } else {
            read_u64(&atom.payload, pos)?
        };
        if offset < min_offset {
            continue;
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
            let s32 = u32::try_from(shifted)
                .map_err(|_| X1tError::FileOrPatch("chunk offset overflow in stco".into()))?;
            write_u32(&mut atom.payload, pos, s32)?;
        } else {
            write_u64(&mut atom.payload, pos, shifted)?;
        }
    }
    Ok(())
}

/// Patch `mdhd` in place inside raw MP4 bytes, returning the old duration.
pub fn patch_mdhd_inplace(
    data: &mut [u8],
    box_span: BoxSpan,
    scale: Frac,
    target_ts: u32,
) -> Result<u64> {
    let off = box_span.payload_start();
    let ver = *data
        .get(off)
        .ok_or_else(|| X1tError::FileOrPatch("Malformed mdhd box.".into()))?;
    if ver == 0 {
        if box_span.size < box_span.header_size + 24 {
            return Err(X1tError::FileOrPatch(
                "Malformed version-0 mdhd box.".into(),
            ));
        }
        let old_dur = read_u32(data, off + 16)?;
        let new_dur = scale_int(i128::from(old_dur), scale, false, 32)? as u32;
        write_u32(data, off + 12, target_ts)?;
        write_u32(data, off + 16, new_dur)?;
        Ok(u64::from(old_dur))
    } else if ver == 1 {
        if box_span.size < box_span.header_size + 36 {
            return Err(X1tError::FileOrPatch(
                "Malformed version-1 mdhd box.".into(),
            ));
        }
        let old_dur = read_u64(data, off + 24)?;
        let new_dur = scale_int(i128::from(old_dur), scale, false, 64)? as u64;
        write_u32(data, off + 20, target_ts)?;
        write_u64(data, off + 24, new_dur)?;
        Ok(old_dur)
    } else {
        Err(X1tError::FileOrPatch(format!(
            "Unsupported mdhd version {ver}."
        )))
    }
}

pub fn patch_stts_inplace(data: &mut [u8], box_span: BoxSpan, scale: Frac) -> Result<()> {
    let off = box_span.payload_start();
    if box_span.size < box_span.header_size + 8 {
        return Err(X1tError::FileOrPatch("Malformed stts box.".into()));
    }
    let count = read_u32(data, off + 4)? as usize;
    let mut pos = off + 8;
    let end = box_span.end();
    if pos + count * 8 != end {
        return Err(X1tError::FileOrPatch("Malformed stts entry count.".into()));
    }
    let max_samples = data.len();
    let mut deltas = Vec::new();
    for _ in 0..count {
        let sample_count = read_u32(data, pos)? as usize;
        let delta = read_u32(data, pos + 4)?;
        if sample_count == 0 {
            return Err(X1tError::FileOrPatch(
                "stts contains zero-length run.".into(),
            ));
        }
        if deltas.len().saturating_add(sample_count) > max_samples {
            return Err(X1tError::FileOrPatch(
                "stts sample count exceeds file size.".into(),
            ));
        }
        deltas.resize(deltas.len() + sample_count, delta);
        pos += 8;
    }

    let scaled = scale_deltas(&deltas, scale)?;
    let runs = compress_runs(&scaled);
    let new_payload_len = 8 + 8 * runs.len();
    let old_payload_len = box_span.size - box_span.header_size;
    if new_payload_len > old_payload_len {
        return Err(X1tError::FileOrPatch(
            "stts expansion exceeds original box capacity.".into(),
        ));
    }

    let mut new_payload = vec![0u8; old_payload_len];
    new_payload[..4].copy_from_slice(&data[off..off + 4]);
    write_u32(&mut new_payload, 4, runs.len() as u32)?;
    let mut wp = 8;
    for (rc, d) in runs {
        write_u32(&mut new_payload, wp, rc)?;
        write_u32(&mut new_payload, wp + 4, d)?;
        wp += 8;
    }
    data[off..off + old_payload_len].copy_from_slice(&new_payload);
    Ok(())
}

pub fn patch_ctts_inplace(data: &mut [u8], box_span: BoxSpan, scale: Frac) -> Result<()> {
    let off = box_span.payload_start();
    if box_span.size < box_span.header_size + 8 {
        return Err(X1tError::FileOrPatch("Malformed ctts box.".into()));
    }
    let ver = data[off];
    if ver != 0 && ver != 1 {
        return Err(X1tError::FileOrPatch(format!(
            "Unsupported ctts version {ver}."
        )));
    }
    let count = read_u32(data, off + 4)? as usize;
    let mut pos = off + 8;
    if pos + count * 8 != box_span.end() {
        return Err(X1tError::FileOrPatch("Malformed ctts entry count.".into()));
    }
    for _ in 0..count {
        let sc = read_u32(data, pos)?;
        if sc == 0 {
            return Err(X1tError::FileOrPatch(
                "ctts contains zero-length run.".into(),
            ));
        }
        let raw = read_i32(data, pos + 4)?;
        let scaled = scale_int(i128::from(raw), scale, true, 32)? as i32;
        write_i32(data, pos + 4, scaled)?;
        pos += 8;
    }
    Ok(())
}

pub fn patch_elst_inplace(
    data: &mut [u8],
    box_span: BoxSpan,
    scale: Frac,
    movie_scale: Option<Frac>,
) -> Result<()> {
    let off = box_span.payload_start();
    if box_span.size < box_span.header_size + 8 {
        return Err(X1tError::FileOrPatch("Malformed elst box.".into()));
    }
    let ver = data[off];
    let count = read_u32(data, off + 4)? as usize;
    let mut pos = off + 8;
    let entry_size = if ver == 1 { 20 } else { 12 };
    if pos + count * entry_size != box_span.end() {
        return Err(X1tError::FileOrPatch("Malformed elst entry count.".into()));
    }
    for _ in 0..count {
        if ver == 1 {
            if let Some(ms) = movie_scale {
                let seg_dur = read_i64(data, pos)?;
                let new_seg = scale_int(i128::from(seg_dur), ms, true, 64)? as i64;
                write_i64(data, pos, new_seg)?;
            }
            let mt = read_i64(data, pos + 8)?;
            let new_mt = scale_int(i128::from(mt), scale, true, 64)? as i64;
            write_i64(data, pos + 8, new_mt)?;
        } else {
            if let Some(ms) = movie_scale {
                let seg_dur = read_i32(data, pos)?;
                let new_seg = scale_int(i128::from(seg_dur), ms, true, 32)? as i32;
                write_i32(data, pos, new_seg)?;
            }
            let mt = read_i32(data, pos + 4)?;
            let new_mt = scale_int(i128::from(mt), scale, true, 32)? as i32;
            write_i32(data, pos + 4, new_mt)?;
        }
        pos += entry_size;
    }
    Ok(())
}

pub fn shift_moov_chunk_offsets_inplace(data: &mut [u8], moov: BoxSpan, shift: i64) -> Result<()> {
    for trak in find_children(data, moov, b"trak")? {
        for mdia in find_children(data, trak, b"mdia")? {
            for minf in find_children(data, mdia, b"minf")? {
                for stbl in find_children(data, minf, b"stbl")? {
                    for stco in find_children(data, stbl, b"stco")? {
                        let count = read_u32(data, stco.payload_start() + 4)? as usize;
                        let mut pos = stco.payload_start() + 8;
                        for _ in 0..count {
                            let off = i64::from(read_u32(data, pos)?);
                            let shifted = u32::try_from(off + shift).map_err(|_| {
                                X1tError::FileOrPatch("chunk offset overflow in stco".into())
                            })?;
                            write_u32(data, pos, shifted)?;
                            pos += 4;
                        }
                    }
                    for co64 in find_children(data, stbl, b"co64")? {
                        let count = read_u32(data, co64.payload_start() + 4)? as usize;
                        let mut pos = co64.payload_start() + 8;
                        for _ in 0..count {
                            let off = read_u64(data, pos)?;
                            let shifted = if shift >= 0 {
                                off.checked_add(shift as u64)
                            } else {
                                off.checked_sub(shift.unsigned_abs())
                            }
                            .ok_or_else(|| {
                                X1tError::FileOrPatch("chunk offset overflow in co64".into())
                            })?;
                            write_u64(data, pos, shifted)?;
                            pos += 8;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_deltas_preserves_cumulative_duration() {
        // 30fps (delta 1000 @ ts 30000) -> ts 60000 => delta 2000
        let scaled = scale_deltas(&[1000, 1000, 1000], Frac::new(60000, 30000).expect("frac"))
            .expect("scale");
        assert_eq!(scaled, vec![2000, 2000, 2000]);
        assert_eq!(compress_runs(&scaled), vec![(3, 2000)]);
    }
}
