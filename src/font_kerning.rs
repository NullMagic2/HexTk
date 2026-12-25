//! OpenType legacy horizontal `kern` table parser (Format 0 pairs and Format 2 classes).

#![deny(unsafe_code)]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::font::{Font, GlyphId};
use std::fmt;

const SUBTABLE_HDR: usize = 6;
const FMT_DATA_OFF: usize = 14;
const COV_HORIZ: u16 = 1;
const COV_OVERRIDE: u16 = 8;

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Text, kind, msg) }
fn malformed() -> ToolkitError { err(ErrorKind::InvalidArgument, "font kerning: malformed") }
fn unsupported() -> ToolkitError { err(ErrorKind::Unsupported, "font kerning: unsupported") }
fn overflow() -> ToolkitError { err(ErrorKind::Overflow, "font kerning: arithmetic overflow") }

struct ClassTable { first_left: u16, first_right: u16, left: Vec<u16>, right: Vec<u16>, values: Vec<i16> }
enum Values { Pairs(Vec<(u32, i16)>), Classes(ClassTable) }
struct Subtable { overrides: bool, values: Values }

pub(crate) struct LegacyKerning { glyph_count: u16, subtables: Vec<Subtable> }

impl fmt::Debug for LegacyKerning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LegacyKerning").field("glyph_count", &self.glyph_count).field("subtables", &self.subtables.len()).finish()
    }
}

impl LegacyKerning {
    pub(crate) fn from_font(font: &Font) -> Result<Option<Self>, ToolkitError> {
        let Some(bytes) = font.kerning_bytes().map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::Style, format!("font kerning: font: {e:?}")))? else {
            return Ok(None);
        };
        if u16_at(bytes, 0)? != 0 { return Err(unsupported()); }
        let count = usize::from(u16_at(bytes, 2)?);
        let (mut subtables, mut cur) = (Vec::with_capacity(count), 4usize);
        for _ in 0..count {
            let hdr = slice(bytes, cur, SUBTABLE_HDR)?;
            if u16_at(hdr, 0)? != 0 { return Err(unsupported()); }
            let len = usize::from(u16_at(hdr, 2)?);
            if len < SUBTABLE_HDR { return Err(malformed()); }
            let tbl = slice(bytes, cur, len)?;
            let cov = u16_at(hdr, 4)?;
            let flags = cov & 0xff;
            if flags & COV_HORIZ == 0 || flags & !(COV_HORIZ | COV_OVERRIDE) != 0 { return Err(unsupported()); }
            let values = match cov >> 8 {
                0 => Values::Pairs(parse_pairs(tbl, font.glyph_count())?),
                2 => Values::Classes(parse_classes(tbl, font.glyph_count())?),
                _ => return Err(unsupported()),
            };
            subtables.push(Subtable { overrides: flags & COV_OVERRIDE != 0, values });
            cur = cur.checked_add(len).ok_or_else(overflow)?;
        }
        let tail = bytes.get(cur..).ok_or_else(|| err(ErrorKind::InvalidArgument, "font kerning: truncated"))?;
        if tail.len() > 3 || tail.iter().any(|&v| v != 0) { return Err(malformed()); }
        Ok(Some(Self { glyph_count: font.glyph_count(), subtables }))
    }

    pub fn horizontal(&self, left: GlyphId, right: GlyphId) -> Result<i32, ToolkitError> {
        if left.value() >= self.glyph_count || right.value() >= self.glyph_count {
            return Err(err(ErrorKind::Native, "font kerning: invalid glyph"));
        }
        let key = (u32::from(left.value()) << 16) | u32::from(right.value());
        let mut total = 0i32;
        for t in &self.subtables {
            let val = match &t.values {
                Values::Pairs(ps) => ps.binary_search_by_key(&key, |p| p.0).ok().map(|i| ps[i].1),
                Values::Classes(c) => {
                    let row = left.value().checked_sub(c.first_left).and_then(|o| c.left.get(usize::from(o))).copied().unwrap_or(0);
                    let col = right.value().checked_sub(c.first_right).and_then(|o| c.right.get(usize::from(o))).copied().unwrap_or(0);
                    if row == 0 || col == 0 { None }
                    else { Some(*c.values.get(usize::from(row) + usize::from(col)).ok_or_else(malformed)?) }
                }
            };
            if let Some(v) = val {
                total = if t.overrides { i32::from(v) } else { total.checked_add(i32::from(v)).ok_or_else(overflow)? };
            }
        }
        Ok(total)
    }
}

fn slice(b: &[u8], off: usize, len: usize) -> Result<&[u8], ToolkitError> {
    let end = off.checked_add(len).ok_or_else(overflow)?;
    b.get(off..end).ok_or_else(|| err(ErrorKind::InvalidArgument, "font kerning: truncated"))
}
fn u16_at(b: &[u8], off: usize) -> Result<u16, ToolkitError> { let s = slice(b, off, 2)?; Ok(u16::from_be_bytes([s[0], s[1]])) }
fn i16_at(b: &[u8], off: usize) -> Result<i16, ToolkitError> { let s = slice(b, off, 2)?; Ok(i16::from_be_bytes([s[0], s[1]])) }

fn parse_pairs(b: &[u8], n_glyphs: u16) -> Result<Vec<(u32, i16)>, ToolkitError> {
    let n = usize::from(u16_at(b, SUBTABLE_HDR)?);
    slice(b, FMT_DATA_OFF, n * 6)?;
    let mut pairs: Vec<(u32, i16)> = Vec::with_capacity(n);
    for i in 0..n {
        let off = FMT_DATA_OFF + i * 6;
        let (l, r) = (u16_at(b, off)?, u16_at(b, off + 2)?);
        if l >= n_glyphs || r >= n_glyphs { return Err(malformed()); }
        let key = (u32::from(l) << 16) | u32::from(r);
        if pairs.last().is_some_and(|p| p.0 >= key) { return Err(malformed()); }
        pairs.push((key, i16_at(b, off + 4)?));
    }
    Ok(pairs)
}

fn read_classes(b: &[u8], off: usize, n_glyphs: u16) -> Result<(u16, Vec<u16>), ToolkitError> {
    if off < FMT_DATA_OFF { return Err(malformed()); }
    let (first, count) = (u16_at(b, off)?, usize::from(u16_at(b, off + 2)?));
    if usize::from(first) + count > usize::from(n_glyphs) { return Err(malformed()); }
    slice(b, off, 4 + count * 2)?;
    Ok((first, (0..count).map(|i| u16_at(b, off + 4 + i * 2)).collect::<Result<_, _>>()?))
}

fn parse_classes(b: &[u8], n_glyphs: u16) -> Result<ClassTable, ToolkitError> {
    let (row_b, lo, ro, ao) = (usize::from(u16_at(b, 6)?), usize::from(u16_at(b, 8)?), usize::from(u16_at(b, 10)?), usize::from(u16_at(b, 12)?));
    if row_b == 0 || row_b % 2 != 0 || ao < FMT_DATA_OFF { return Err(malformed()); }
    let (first_left, mut left) = read_classes(b, lo, n_glyphs)?;
    let (first_right, mut right) = read_classes(b, ro, n_glyphs)?;
    if left.iter().any(|&r| usize::from(r) % row_b != 0) || right.iter().any(|&c| usize::from(c) % 2 != 0 || usize::from(c) >= row_b) {
        return Err(malformed());
    }
    let arr_b = usize::from(left.iter().copied().max().unwrap_or(0)).checked_add(row_b).ok_or_else(overflow)?;
    slice(b, ao, arr_b)?;
    let values: Vec<i16> = (0..arr_b / 2).map(|i| i16_at(b, ao + i * 2)).collect::<Result<_, _>>()?;
    let cols = row_b / 2;
    if values[..cols].iter().any(|&v| v != 0) || values.iter().step_by(cols).any(|&v| v != 0) { return Err(malformed()); }
    for v in &mut left { *v /= 2; }
    for v in &mut right { *v /= 2; }
    Ok(ClassTable { first_left, first_right, left, right, values })
}
