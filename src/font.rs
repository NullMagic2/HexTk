//! Module: hex_toolkit.font
//! Purpose: Bounded OpenType Unicode maps, metrics, outlines (TrueType/CFF1), GDEF, and colour glyphs (CBDT/CBLC, sbix, COLR v0/CPAL).

#![deny(unsafe_code)]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::vector_path::{PathBounds, PathBuilder, PathCommand, PathPoint, PathSnapshot};
use read_fonts::FontRead;
use read_fonts::ps::{
    cff::{CffFontRef, index::Index as CffIndex},
    cs::{self as cff_charstring, CharstringContext, CharstringKind, NopFilterSink, TransformSink},
    error::Error as CffError,
};
use std::cell::Cell;
use std::fmt;
use std::sync::{Arc, OnceLock};

const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;
const MAX_FONT_COLLECTION_BYTES: usize = 512 * 1024 * 1024;
const MAX_FONT_COLLECTION_FACES: u32 = 4096;
const MAX_FONT_TABLES: usize = 128;
const MAX_FONT_CMAP_RECORDS: usize = 64;
const MAX_FONT_CMAP_SEGMENTS: usize = 4096;
const MAX_FONT_CMAP_GROUPS: usize = 16_384;
const MAX_FONT_CMAP_UVS_SELECTORS: usize = 260;
const MAX_FONT_CMAP_UVS_ENTRIES: usize = 65_536;
const MAX_FONT_GLYPH_BYTES: usize = 1024 * 1024;
const MAX_FONT_GLYPH_POINTS: usize = 8192;
const MAX_FONT_GLYPH_CONTOURS: usize = 1024;
const MAX_FONT_COMPONENTS: usize = 256;
const MAX_FONT_COMPONENT_DEPTH: usize = 16;
const MAX_FONT_OUTLINE_COORDINATE: f64 = 1.0e9;
const MAX_FONT_CFF_PROGRAM_BYTES: usize = MAX_FONT_GLYPH_BYTES;
const MAX_FONT_CFF_DICT_BYTES: usize = 64 * 1024;
const MAX_FONT_CFF_SUBFONTS: u32 = 256;
const MAX_FONT_PROBE_NAME_BYTES: usize = 1024 * 1024;
const MAX_FONT_PROBE_CMAP_BYTES: usize = 16 * 1024 * 1024;
const MAX_COLOR_STRIKES: usize = 64;
const MAX_COLOR_SUBTABLES: usize = 4096;
const MAX_COLOR_LAYERS: usize = 1024;
const MAX_COLOR_BITMAP_CACHE: usize = 512;

const SFNT_VERSION: u32 = 0x0001_0000;
const APPLE_TRUE_VERSION: u32 = u32::from_be_bytes(*b"true");
const POSTSCRIPT_SFNT_VERSION: u32 = u32::from_be_bytes(*b"OTTO");
const COLLECTION_SIGNATURE: u32 = u32::from_be_bytes(*b"ttcf");

pub(crate) const FONT_NAME_ID_FAMILY: u16 = 1;
pub(crate) const FONT_NAME_ID_SUBFAMILY: u16 = 2;
pub(crate) const FONT_NAME_ID_TYPOGRAPHIC_FAMILY: u16 = 16;
pub(crate) const FONT_NAME_ID_TYPOGRAPHIC_SUBFAMILY: u16 = 17;

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Text, kind, msg) }
fn trunc() -> ToolkitError { err(ErrorKind::InvalidArgument, "font: truncated") }
fn bad(msg: &'static str) -> ToolkitError { err(ErrorKind::InvalidArgument, msg) }
fn over(msg: &'static str) -> ToolkitError { err(ErrorKind::Overflow, msg) }
fn unsup(msg: &'static str) -> ToolkitError { err(ErrorKind::Unsupported, msg) }
fn bad_glyph() -> ToolkitError { err(ErrorKind::Native, "font: invalid glyph") }
fn coord_limit() -> ToolkitError { err(ErrorKind::Overflow, "font: coordinate limit") }
fn missing(tag: [u8; 4]) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::NotFound, format!("font: missing table: {tag:?}"))
}

fn slice(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], ToolkitError> {
    let end = offset.checked_add(length).ok_or_else(trunc)?;
    bytes.get(offset..end).ok_or_else(trunc)
}
fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, ToolkitError> {
    let d = slice(bytes, offset, 2)?;
    Ok(u16::from_be_bytes([d[0], d[1]]))
}
fn i16_at(bytes: &[u8], offset: usize) -> Result<i16, ToolkitError> { Ok(u16_at(bytes, offset)? as i16) }
fn u24_at(bytes: &[u8], offset: usize) -> Result<u32, ToolkitError> {
    let d = slice(bytes, offset, 3)?;
    Ok(u32::from_be_bytes([0, d[0], d[1], d[2]]))
}
fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, ToolkitError> {
    let d = slice(bytes, offset, 4)?;
    Ok(u32::from_be_bytes([d[0], d[1], d[2], d[3]]))
}
fn usize32_at(bytes: &[u8], offset: usize) -> Result<usize, ToolkitError> {
    usize::try_from(u32_at(bytes, offset)?).map_err(|_| trunc())
}
fn bsearch(count: usize, mut less: impl FnMut(usize) -> Result<bool, ToolkitError>) -> Result<usize, ToolkitError> {
    let (mut low, mut high) = (0, count);
    while low < high {
        let mid = low + (high - low) / 2;
        if less(mid)? { low = mid + 1; } else { high = mid; }
    }
    Ok(low)
}

#[derive(Clone, Debug)]
pub(crate) struct FontPostScriptError(Arc<dyn std::error::Error + Send + Sync>);

impl FontPostScriptError {
    pub fn error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) { self.0.as_ref() }
}
impl PartialEq for FontPostScriptError {
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}
impl Eq for FontPostScriptError {}
impl fmt::Display for FontPostScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(self.error(), f) }
}
impl std::error::Error for FontPostScriptError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> { Some(self.error()) }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct GlyphId(u16);
impl GlyphId {
    pub const fn new(value: u16) -> Self { Self(value) }
    pub const fn value(self) -> u16 { self.0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GlyphMetrics { pub advance_width: u16, pub left_side_bearing: i16 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FontMetrics { pub ascent: i16, pub descent: i16, pub line_gap: i16 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FontUnderlineMetrics { pub position: i16, pub thickness: i16 }
pub(crate) type FontStrikethroughMetrics = FontUnderlineMetrics;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct GlyphDeclaredBounds { x_min: i16, y_min: i16, x_max: i16, y_max: i16 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FontCapabilities {
    pub has_layout_tables: bool,
    pub has_color_tables: bool,
    pub has_hinting_tables: bool,
}

#[derive(Clone, Copy, Debug)]
struct Table { offset: usize, length: usize }
impl Table {
    fn data<'a>(self, bytes: &'a [u8]) -> Result<&'a [u8], ToolkitError> { slice(bytes, self.offset, self.length) }
}

#[derive(Clone, Copy)]
struct Record { tag: [u8; 4], table: Table }
struct FontDirectory { version: u32, records: Vec<Record> }

fn font_directory(bytes: &[u8], start: usize, table_floor: usize) -> Result<FontDirectory, ToolkitError> {
    if start < table_floor || start % 4 != 0 { return Err(bad("font directory offset")); }
    let version = u32_at(bytes, start)?;
    if !matches!(version, SFNT_VERSION | APPLE_TRUE_VERSION | POSTSCRIPT_SFNT_VERSION) {
        return Err(unsup("non-static OpenType sfnt/container"));
    }
    let count = usize::from(u16_at(bytes, start.checked_add(4).ok_or_else(trunc)?)?);
    if count == 0 || count > MAX_FONT_TABLES { return Err(over("directory tables")); }
    let dir_bytes = 12 + count * 16;
    let dir_end = start.checked_add(dir_bytes).ok_or_else(trunc)?;
    let dir = slice(bytes, start, dir_bytes)?;
    let mut records: Vec<Record> = Vec::with_capacity(count);
    for i in 0..count {
        let base = 12 + i * 16;
        let t = slice(dir, base, 4)?;
        let tag = [t[0], t[1], t[2], t[3]];
        if records.last().is_some_and(|p| p.tag >= tag) { return Err(bad("unordered/duplicate table tag")); }
        let offset = usize32_at(dir, base + 8)?;
        let length = usize32_at(dir, base + 12)?;
        if offset < table_floor || offset % 4 != 0 || (offset >= start && offset < dir_end) {
            return Err(bad("table offset"));
        }
        slice(bytes, offset, length)?;
        if length != 0 && offset < dir_end && start < offset + length { return Err(bad("table offset")); }
        if records.iter().any(|p| length != 0 && p.table.length != 0 && offset < p.table.offset + p.table.length && p.table.offset < offset + length) {
            return Err(bad("overlapping sfnt tables"));
        }
        records.push(Record { tag, table: Table { offset, length } });
    }
    Ok(FontDirectory { version, records })
}

struct FontCollectionHeader { faces: u32, bytes: usize }

fn font_collection_header(bytes: &[u8]) -> Result<FontCollectionHeader, ToolkitError> {
    if bytes.len() > MAX_FONT_COLLECTION_BYTES { return Err(over("font collection bytes")); }
    if u32_at(bytes, 0)? != COLLECTION_SIGNATURE { return Err(unsup("font collection signature")); }
    let version = u32_at(bytes, 4)?;
    if !matches!(version, 0x0001_0000 | 0x0002_0000) { return Err(unsup("font collection version")); }
    let faces = u32_at(bytes, 8)?;
    if faces == 0 || faces > MAX_FONT_COLLECTION_FACES { return Err(over("font collection faces")); }
    let offsets_end = 12 + usize::try_from(faces).map_err(|_| trunc())? * 4;
    let header_end = offsets_end + if version == 0x0002_0000 { 12 } else { 0 };
    slice(bytes, 0, header_end)?;
    if version == 0x0002_0000 {
        let (tag, length, offset) = (u32_at(bytes, offsets_end)?, usize32_at(bytes, offsets_end + 4)?, usize32_at(bytes, offsets_end + 8)?);
        if tag == 0 {
            if length != 0 || offset != 0 { return Err(bad("font collection signature fields")); }
        } else if tag != u32::from_be_bytes(*b"DSIG") || length == 0 || offset < header_end {
            return Err(bad("font collection signature range"));
        } else {
            slice(bytes, offset, length)?;
        }
    }
    Ok(FontCollectionHeader { faces, bytes: header_end })
}

fn font_checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0_u32, |sum, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

fn font_aligned_length(bytes: usize) -> Result<usize, ToolkitError> {
    bytes.checked_add(3).map(|b| b & !3).ok_or_else(|| over("aligned font bytes"))
}

#[derive(Clone, Copy, Debug)]
enum Cmap { Four { table: Table, segments: usize }, Twelve { table: Table, groups: usize } }

#[derive(Clone, Copy, Debug)]
struct VariationCmap { table: Table, selectors: usize }

#[derive(Clone, Copy)]
enum FontOutlines {
    TrueType { glyf: Table, loca: Table, long_loca: bool },
    Cff(Table),
    Bitmap,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CffDictRole { Top, Font, Private }

fn validate_cff_dictionary(data: &[u8], dict: &[u8], role: CffDictRole, work: &mut usize) -> Result<(), ToolkitError> {
    use read_fonts::ps::cff::dict::{self, Entry};
    if dict.len() > MAX_FONT_CFF_DICT_BYTES { return Err(over("CFF dictionary bytes")); }
    *work = work.checked_sub(dict.len().max(1)).ok_or_else(|| over("CFF dictionary work"))?;
    for entry in dict::entries(dict, None) {
        match entry? {
            Entry::CharstringType(v) if v != 2 => return Err(unsup("CFF charstring type")),
            Entry::PrivateDictRange(range) => {
                if role == CffDictRole::Private { return Err(bad("nested CFF private dictionary")); }
                validate_cff_dictionary(data, data.get(range).ok_or_else(trunc)?, CffDictRole::Private, work)?;
            }
            Entry::FdArrayOffset(offset) => {
                if role != CffDictRole::Top { return Err(bad("nested CFF font dictionary array")); }
                let fonts = CffIndex::new(data.get(offset..).ok_or_else(trunc)?, false)?;
                if fonts.count() == 0 || fonts.count() > MAX_FONT_CFF_SUBFONTS { return Err(over("CFF subfont count")); }
                for i in 0..fonts.count() {
                    let sub = fonts.get(usize::try_from(i).map_err(|_| trunc())?).ok_or_else(|| bad("CFF font dictionary index"))?;
                    validate_cff_dictionary(data, sub, CffDictRole::Font, work)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_cff_metadata(data: &[u8]) -> Result<(), ToolkitError> {
    if data.first().copied() != Some(1) { return Err(unsup("CFF major version")); }
    let cff = read_fonts::tables::cff::Cff::read(data.into())?;
    if cff.names().count() != 1 || cff.top_dicts().count() != 1 { return Err(bad("OpenType CFF font set count")); }
    let top = cff.top_dicts().get(0).ok_or_else(|| bad("CFF top dictionary"))?;
    let mut work = MAX_FONT_CFF_PROGRAM_BYTES;
    validate_cff_dictionary(data, top, CffDictRole::Top, &mut work)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum FontNameLanguage { Platform(u16), Tag(String), UnknownTag(u16) }

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FontNameRecord {
    pub platform: u16,
    pub encoding: u16,
    pub language: FontNameLanguage,
    pub name_id: u16,
    pub text: Option<String>,
}

impl Font {
    #[allow(dead_code)]
    pub(crate) fn from_bytes_at_index(bytes: Arc<[u8]>, index: u32) -> Result<Self, ToolkitError> {
        Self::from_bytes_at_index_variation(bytes, index, &[])
    }

    pub(crate) fn from_bytes_at_index_variation(
        bytes: Arc<[u8]>,
        index: u32,
        user_axes: &[([u8; 4], f64)],
    ) -> Result<Self, ToolkitError> {
        let faces = match u32_at(&bytes, 0)? {
            COLLECTION_SIGNATURE => font_collection_header(&bytes)?.faces,
            SFNT_VERSION | APPLE_TRUE_VERSION | POSTSCRIPT_SFNT_VERSION => {
                if bytes.len() > MAX_FONT_BYTES { return Err(over("font bytes")); }
                1
            }
            _ => return Err(unsup("font container")),
        };
        if index >= faces {
            return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("font: invalid face index (index={index:?}, faces={faces:?})")));
        }
        if u32_at(&bytes, 0)? != COLLECTION_SIGNATURE { return Self::from_bytes_at_variation(bytes, user_axes); }
        let collection = font_collection_header(&bytes)?;
        let dir_offset = usize32_at(&bytes, 12 + usize::try_from(index).map_err(|_| trunc())? * 4)?;
        let mut dir = font_directory(&bytes, dir_offset, collection.bytes)?;
        dir.records.retain(|r| r.tag != *b"DSIG");
        if !dir.records.iter().any(|r| r.tag == *b"head") { return Err(missing(*b"head")); }
        let count = dir.records.len();
        let dir_bytes = 12 + count * 16;
        let mut total = dir_bytes;
        for r in &dir.records {
            total = total.checked_add(font_aligned_length(r.table.length)?)
                .filter(|&t| t <= MAX_FONT_BYTES)
                .ok_or_else(|| over("selected collection face bytes"))?;
        }
        let mut out = vec![0; total];
        out[..4].copy_from_slice(&dir.version.to_be_bytes());
        let selector = count.ilog2();
        let search = (1_usize << selector) * 16;
        for (off, val) in [(4, count), (6, search), (8, selector as usize), (10, count * 16 - search)] {
            out[off..off + 2].copy_from_slice(&u16::try_from(val).map_err(|_| over("directory search fields"))?.to_be_bytes());
        }
        let (mut target, mut head) = (dir_bytes, None);
        for (i, r) in dir.records.iter().enumerate() {
            let base = 12 + i * 16;
            out[base..base + 4].copy_from_slice(&r.tag);
            out[target..target + r.table.length].copy_from_slice(r.table.data(&bytes)?);
            if r.tag == *b"head" {
                if r.table.length < 54 { return Err(trunc()); }
                out[target + 8..target + 12].fill(0);
                head = Some(target + 8);
            }
            let csum = font_checksum(&out[target..target + r.table.length]);
            out[base + 4..base + 8].copy_from_slice(&csum.to_be_bytes());
            for (off, val) in [(8, target), (12, r.table.length)] {
                out[base + off..base + off + 4].copy_from_slice(&u32::try_from(val).map_err(|_| over("selected face table bytes"))?.to_be_bytes());
            }
            target += font_aligned_length(r.table.length)?;
        }
        let head = head.ok_or_else(|| missing(*b"head"))?;
        let adj = 0xb1b0_afba_u32.wrapping_sub(font_checksum(&out));
        out[head..head + 4].copy_from_slice(&adj.to_be_bytes());
        Self::from_bytes_at_variation(out.into(), user_axes)
    }

    pub(crate) fn name_records(&self) -> Result<Vec<FontNameRecord>, ToolkitError> {
        match self.name { Some(t) => decode_name_table(t.data(&self.bytes)?), None => Ok(Vec::new()) }
    }
}

fn decode_name_table(data: &[u8]) -> Result<Vec<FontNameRecord>, ToolkitError> {
    let version = u16_at(data, 0)?;
    if version > 1 { return Err(unsup("name table version")); }
    let (count, storage) = (usize::from(u16_at(data, 2)?), usize::from(u16_at(data, 4)?));
    let records_end = 6 + count * 12;
    slice(data, 0, records_end)?;
    let lang_count = if version == 1 { usize::from(u16_at(data, records_end)?) } else { 0 };
    let langs_start = records_end + 2;
    let header_end = if version == 1 { langs_start + lang_count * 4 } else { records_end };
    slice(data, 0, header_end)?;
    if storage < header_end || storage > data.len() { return Err(bad("name storage offset")); }
    let mut languages = Vec::with_capacity(lang_count);
    for i in 0..lang_count {
        let base = langs_start + i * 4;
        let tag = decode_font_name(slice(data, storage + usize::from(u16_at(data, base + 2)?), usize::from(u16_at(data, base)?))?)?;
        if tag.is_empty() || tag.len() > 256 || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || tag.starts_with('-') || tag.ends_with('-') || tag.contains("--")
        {
            return Err(bad("name language tag"));
        }
        languages.push(tag);
    }
    let mut records = Vec::with_capacity(count);
    for i in 0..count {
        let base = 6 + i * 12;
        let (platform, encoding, lang) = (u16_at(data, base)?, u16_at(data, base + 2)?, u16_at(data, base + 4)?);
        if version == 0 && lang >= 0x8000 && !(240..=255).contains(&platform) { return Err(bad("version-0 name language ID")); }
        let (name_id, len, off) = (u16_at(data, base + 6)?, usize::from(u16_at(data, base + 8)?), storage + usize::from(u16_at(data, base + 10)?));
        let raw = slice(data, off, len)?;
        let language = if lang >= 0x8000 && version == 1 {
            languages.get(usize::from(lang - 0x8000)).map_or(FontNameLanguage::UnknownTag(lang), |t| FontNameLanguage::Tag(t.clone()))
        } else {
            FontNameLanguage::Platform(lang)
        };
        let unicode = (platform == 0 && encoding <= 6) || (platform == 3 && matches!(encoding, 0 | 1 | 10));
        records.push(FontNameRecord { platform, encoding, language, name_id, text: if unicode { Some(decode_font_name(raw)?) } else { None } });
    }
    Ok(records)
}

#[derive(Clone, Debug)]
pub(crate) struct FontFaceProbe {
    pub index: u32,
    pub names: Vec<FontNameRecord>,
    pub weight_class: Option<u16>,
    pub weight_range: Option<(u16, u16, u16)>,
    pub width_class: Option<u16>,
    pub selection: Option<u16>,
    pub variable: bool,
    pub color: bool,
}

impl FontFaceProbe {
    pub(crate) fn read_all<R: std::io::Read + std::io::Seek>(reader: &mut R) -> Result<Vec<Self>, ToolkitError> {
        let header = read_exact_at(reader, 0, 12)?;
        if u32_at(&header, 0)? != COLLECTION_SIGNATURE { return Ok(vec![Self::read_face(reader, 0, 0)?]); }
        let faces = u32_at(&header, 8)?;
        if faces == 0 || faces > MAX_FONT_COLLECTION_FACES { return Err(over("font collection faces")); }
        let offsets = read_exact_at(reader, 12, usize::try_from(faces).map_err(|_| trunc())? * 4)?;
        (0..faces).zip(offsets.chunks_exact(4))
            .map(|(i, off)| Self::read_face(reader, i, u64::from(u32_at(off, 0)?)))
            .collect()
    }

    fn read_face<R: std::io::Read + std::io::Seek>(reader: &mut R, index: u32, start: u64) -> Result<Self, ToolkitError> {
        let tables = probed_tables(reader, start)?;
        let has = |w: &[u8; 4]| tables.iter().any(|(t, _, _)| t == w);
        let tt_variable = has(b"fvar") && has(b"glyf") && !has(b"CFF2") && !has(b"VARC");
        let mut probe = Self {
            index, names: Vec::new(), weight_class: None, weight_range: None, width_class: None, selection: None,
            variable: false, color: has(b"CBDT") && has(b"CBLC") || has(b"sbix") || has(b"COLR") && has(b"CPAL"),
        };
        for (tag, offset, length) in tables {
            probe.variable |= matches!(&tag, b"fvar" | b"CFF2");
            if &tag == b"name" {
                if length > MAX_FONT_PROBE_NAME_BYTES { return Err(over("probed name table")); }
                probe.names = decode_name_table(&read_exact_at(reader, offset, length)?)?;
            } else if &tag == b"OS/2" {
                let data = read_exact_at(reader, offset, length.min(64))?;
                probe.weight_class = u16_at(&data, 4).ok();
                probe.width_class = u16_at(&data, 6).ok();
                probe.selection = u16_at(&data, 62).ok();
            } else if &tag == b"fvar" && tt_variable && length <= 65_536 {
                if let Ok(data) = read_exact_at(reader, offset, length)
                    && let Ok(fvar) = read_fonts::tables::fvar::Fvar::read(read_fonts::FontData::new(&data))
                    && let Ok(axes) = fvar.axes()
                {
                    for axis in axes {
                        if axis.axis_tag() == read_fonts::types::Tag::new(b"wght") {
                            let to_u16 = |f: read_fonts::types::Fixed| f.to_f64().round().clamp(1.0, 1000.0) as u16;
                            probe.weight_range = Some((
                                to_u16(axis.min_value()),
                                to_u16(axis.default_value()),
                                to_u16(axis.max_value()),
                            ));
                            break;
                        }
                    }
                }
            }
        }
        Ok(probe)
    }

    pub(crate) fn read_coverage<R: std::io::Read + std::io::Seek>(reader: &mut R, index: u32) -> Result<FontCoverage, ToolkitError> {
        let header = read_exact_at(reader, 0, 12)?;
        let start = if u32_at(&header, 0)? == COLLECTION_SIGNATURE {
            if index >= u32_at(&header, 8)? { return Err(over("font collection faces")); }
            u64::from(u32_at(&read_exact_at(reader, 12 + u64::from(index) * 4, 4)?, 0)?)
        } else { 0 };
        let tables = probed_tables(reader, start)?;
        let find = |w: &[u8; 4]| tables.iter().find(|(t, _, _)| t == w).map(|&(_, o, l)| (o, l)).ok_or_else(|| missing(*w));
        let glyph_count = u16_at(&read_exact_at(reader, find(b"maxp")?.0, 6)?, 4)?;
        let (cmap, length) = find(b"cmap")?;
        if length > MAX_FONT_PROBE_CMAP_BYTES { return Err(over("probed cmap table")); }
        let data = read_exact_at(reader, cmap, length)?;
        let selected = select_cmap(&data, Table { offset: 0, length }, glyph_count)?;
        FontCoverage::from_cmap(&data, selected)
    }
}

fn probed_tables<R: std::io::Read + std::io::Seek>(reader: &mut R, start: u64) -> Result<Vec<([u8; 4], u64, usize)>, ToolkitError> {
    let header = read_exact_at(reader, start, 12)?;
    if !matches!(u32_at(&header, 0)?, SFNT_VERSION | APPLE_TRUE_VERSION | POSTSCRIPT_SFNT_VERSION) {
        return Err(unsup("non-static OpenType sfnt/container"));
    }
    let count = usize::from(u16_at(&header, 4)?);
    if count == 0 || count > MAX_FONT_TABLES { return Err(over("directory tables")); }
    read_exact_at(reader, start + 12, count * 16)?.chunks_exact(16).map(|r| {
        Ok(([r[0], r[1], r[2], r[3]], u64::from(u32_at(r, 8)?), usize32_at(r, 12)?))
    }).collect()
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FontCoverage { ranges: Vec<[u32; 2]> }

impl FontCoverage {
    pub fn contains(&self, ch: char) -> bool {
        let code = u32::from(ch);
        let idx = self.ranges.partition_point(|r| r[1] < code);
        self.ranges.get(idx).is_some_and(|r| r[0] <= code)
    }
    pub fn len(&self) -> usize { self.ranges.iter().map(|r| (r[1] - r[0]) as usize + 1).sum() }
    pub fn is_empty(&self) -> bool { self.ranges.is_empty() }

    fn push(&mut self, first: u32, last: u32) {
        match self.ranges.last_mut() {
            Some(r) if r[1].checked_add(1) == Some(first) => r[1] = last,
            _ => self.ranges.push([first, last]),
        }
    }

    fn from_cmap(bytes: &[u8], cmap: Cmap) -> Result<Self, ToolkitError> {
        let mut cov = Self::default();
        match cmap {
            Cmap::Four { table, segments } => {
                let data = table.data(bytes)?;
                for i in 0..segments.saturating_sub(1) {
                    let end = u16_at(data, 14 + i * 2)?;
                    let start = u16_at(data, 16 + segments * 2 + i * 2)?;
                    let delta = u16_at(data, 16 + segments * 4 + i * 2)?;
                    let range_pos = 16 + segments * 6 + i * 2;
                    let range = usize::from(u16_at(data, range_pos)?);
                    if range == 0 {
                        let zero = 0u16.wrapping_sub(delta);
                        let (first, last) = (u32::from(start), u32::from(end));
                        if (start..=end).contains(&zero) {
                            if zero > start { cov.push(first, u32::from(zero) - 1); }
                            if zero < end { cov.push(u32::from(zero) + 1, last); }
                        } else {
                            cov.push(first, last);
                        }
                    } else {
                        for code in start..=end {
                            let glyph = u16_at(data, range_pos + range + usize::from(code - start) * 2)?;
                            if glyph != 0 && glyph.wrapping_add(delta) != 0 { cov.push(u32::from(code), u32::from(code)); }
                        }
                    }
                }
            }
            Cmap::Twelve { table, groups } => {
                let data = table.data(bytes)?;
                for i in 0..groups {
                    let base = 16 + i * 12;
                    let (start, end) = (u32_at(data, base)?, u32_at(data, base + 4)?);
                    let first = if u32_at(data, base + 8)? == 0 { start + 1 } else { start };
                    if first <= end { cov.push(first, end); }
                }
            }
        }
        Ok(cov)
    }
}

fn read_exact_at<R: std::io::Read + std::io::Seek>(reader: &mut R, offset: u64, length: usize) -> Result<Vec<u8>, ToolkitError> {
    reader.seek(std::io::SeekFrom::Start(offset)).map_err(|_| trunc())?;
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).map_err(|_| trunc())?;
    Ok(bytes)
}

fn decode_font_name(data: &[u8]) -> Result<String, ToolkitError> {
    if data.len() % 2 != 0 { return Err(bad("name UTF-16 length")); }
    char::decode_utf16(data.chunks_exact(2).map(|u| u16::from_be_bytes([u[0], u[1]])))
        .collect::<Result<String, _>>()
        .map_err(|_| bad("name UTF-16 surrogate"))
}

pub struct Font {
    id: u64,
    bytes: Arc<[u8]>,
    outlines: FontOutlines,
    hmtx: Table,
    kern: Option<Table>,
    gdef: Option<Table>,
    post: Option<Table>,
    os2: Option<Table>,
    name: Option<Table>,
    cmap: Cmap,
    variation_cmap: Option<VariationCmap>,
    glyph_count: u16,
    metric_count: u16,
    units_per_em: u16,
    metrics: FontMetrics,
    capabilities: FontCapabilities,
    pub(crate) shaping_face: OnceLock<Option<harfrust::Font>>,
    color: FontColorTables,
    color_bitmaps: ColorBitmapCache,
    variation: FontVariation,
}

#[derive(Clone, Debug, Default)]
struct FontVariation {
    gvar: Option<Table>,
    hvar: Option<Table>,
    coords: Vec<read_fonts::types::F2Dot14>,
}

impl FontVariation {
    fn is_active(&self) -> bool {
        self.coords.iter().any(|&c| c != read_fonts::types::F2Dot14::ZERO)
    }
}

type ColorBitmapCache = std::sync::Mutex<std::collections::HashMap<(u16, u16), Option<Arc<ColorGlyphBitmap>>>>;

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Font")
            .field("byte_count", &self.bytes.len())
            .field("glyph_count", &self.glyph_count)
            .field("units_per_em", &self.units_per_em)
            .field("metrics", &self.metrics)
            .field("capabilities", &self.capabilities)
            .finish()
    }
}

impl Font {
    pub fn from_bytes(bytes: Arc<[u8]>) -> Result<Self, ToolkitError> {
        Self::from_bytes_at_variation(bytes, &[])
    }

    pub fn from_bytes_at_variation(bytes: Arc<[u8]>, user_axes: &[([u8; 4], f64)]) -> Result<Self, ToolkitError> {
        if bytes.len() > MAX_FONT_BYTES { return Err(over("font bytes")); }
        let directory = font_directory(&bytes, 0, 0)?;
        let postscript = directory.version == POSTSCRIPT_SFNT_VERSION;
        let records = directory.records;
        let find = |tag| records.iter().find(|r| r.tag == tag).map(|r| r.table);
        if [*b"CFF2", *b"VARC"].iter().any(|&t| find(t).is_some()) {
            return Err(unsup("CFF2 or VARC variable-font data"));
        }
        if postscript && [*b"fvar", *b"gvar"].iter().any(|&t| find(t).is_some()) {
            return Err(unsup("CFF variable-font data"));
        }
        let variation = if let Some(fvar_tbl) = find(*b"fvar") {
            let fvar = read_fonts::tables::fvar::Fvar::read(read_fonts::FontData::new(fvar_tbl.data(&bytes)?))
                .map_err(|_| bad("fvar table"))?;
            let avar = match find(*b"avar") {
                Some(avar_tbl) => read_fonts::tables::avar::Avar::read(read_fonts::FontData::new(avar_tbl.data(&bytes)?)).ok(),
                None => None,
            };
            let axis_count = fvar.axes().map(|a| a.len()).unwrap_or(0);
            let mut coords = vec![read_fonts::types::F2Dot14::ZERO; axis_count];
            if !user_axes.is_empty() && axis_count > 0 {
                fvar.user_to_normalized(
                    avar.as_ref(),
                    user_axes.iter().map(|&(tag, val)| (read_fonts::types::Tag::new(&tag), read_fonts::types::Fixed::from_f64(val))),
                    &mut coords,
                );
            }
            FontVariation { gvar: find(*b"gvar"), hvar: find(*b"HVAR"), coords }
        } else {
            FontVariation::default()
        };
        if !postscript && find(*b"CFF ").is_some() { return Err(bad("CFF outlines require OTTO sfnt")); }
        let required = |tag| find(tag).ok_or_else(|| missing(tag));
        let head = required(*b"head")?.data(&bytes)?;
        slice(head, 0, 54)?;
        if u32_at(head, 0)? != SFNT_VERSION || u32_at(head, 12)? != 0x5f0f_3cf5 || i16_at(head, 52)? != 0 {
            return Err(bad("head version/magic/glyph format"));
        }
        let units_per_em = u16_at(head, 18)?;
        if !(16..=16_384).contains(&units_per_em) { return Err(bad("unitsPerEm")); }
        let long_loca = match i16_at(head, 50)? { 0 => false, 1 => true, _ => return Err(unsup("loca format")) };
        let maxp = required(*b"maxp")?.data(&bytes)?;
        slice(maxp, 0, if postscript { 6 } else { 32 })?;
        if u32_at(maxp, 0)? != if postscript { 0x0000_5000 } else { SFNT_VERSION } { return Err(unsup("maxp version")); }
        let glyph_count = u16_at(maxp, 4)?;
        if glyph_count == 0 { return Err(bad("zero glyph count")); }
        let hhea = required(*b"hhea")?.data(&bytes)?;
        slice(hhea, 0, 36)?;
        if u32_at(hhea, 0)? != SFNT_VERSION || i16_at(hhea, 32)? != 0 { return Err(unsup("hhea version/metric format")); }
        let metric_count = u16_at(hhea, 34)?;
        if metric_count == 0 || metric_count > glyph_count { return Err(bad("hmtx metric count")); }
        let metrics = FontMetrics { ascent: i16_at(hhea, 4)?, descent: i16_at(hhea, 6)?, line_gap: i16_at(hhea, 8)? };
        let hmtx = required(*b"hmtx")?;
        slice(hmtx.data(&bytes)?, 0, usize::from(metric_count) * 4 + usize::from(glyph_count - metric_count) * 2)?;
        let bitmap_only = !postscript && find(*b"glyf").is_none() && find(*b"loca").is_none()
            && (find(*b"CBDT").is_some() && find(*b"CBLC").is_some() || find(*b"sbix").is_some());
        let outlines = if bitmap_only {
            FontOutlines::Bitmap
        } else if postscript {
            if long_loca || find(*b"glyf").is_some() || find(*b"loca").is_some() {
                return Err(bad("CFF and glyf outline directory"));
            }
            let table = required(*b"CFF ")?;
            validate_cff_metadata(table.data(&bytes)?)?;
            let cff = CffFontRef::new_cff(table.data(&bytes)?, 0, Some(i32::from(units_per_em)))?;
            if cff.num_glyphs() != u32::from(glyph_count) { return Err(bad("CFF and maxp glyph counts")); }
            FontOutlines::Cff(table)
        } else {
            let (glyf, loca) = (required(*b"glyf")?, required(*b"loca")?);
            let loca_data = loca.data(&bytes)?;
            slice(loca_data, 0, (usize::from(glyph_count) + 1) * if long_loca { 4 } else { 2 })?;
            let mut prev = 0usize;
            for i in 0..=usize::from(glyph_count) {
                let off = loca_offset(loca_data, long_loca, i)?;
                if i == 0 && off != 0 { return Err(bad("first loca offset")); }
                if off < prev || off > glyf.length { return Err(bad("loca range/order")); }
                if off - prev > MAX_FONT_GLYPH_BYTES { return Err(over("glyph byte range")); }
                prev = off;
            }
            FontOutlines::TrueType { glyf, loca, long_loca }
        };
        let cmap_table = required(*b"cmap")?;
        let cmap = select_cmap(&bytes, cmap_table, glyph_count)?;
        let variation_cmap = select_variation_cmap(&bytes, cmap_table, glyph_count)?;
        let capabilities = FontCapabilities {
            has_layout_tables: [*b"GSUB", *b"GPOS", *b"kern"].iter().any(|&t| find(t).is_some()),
            has_color_tables: [*b"COLR", *b"CPAL", *b"CBDT", *b"CBLC", *b"sbix", *b"SVG ", *b"EBDT", *b"EBLC"].iter().any(|&t| find(t).is_some()),
            has_hinting_tables: [*b"fpgm", *b"prep", *b"cvt "].iter().any(|&t| find(t).is_some()),
        };
        let color = FontColorTables {
            colr: find(*b"COLR"), cpal: find(*b"CPAL"), cbdt: find(*b"CBDT"), cblc: find(*b"CBLC"), sbix: find(*b"sbix"),
        };
        static NEXT_FONT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Ok(Self {
            id: NEXT_FONT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            bytes, outlines, hmtx, kern: find(*b"kern"), gdef: find(*b"GDEF"), post: find(*b"post"),
            os2: find(*b"OS/2"), name: find(*b"name"), cmap, variation_cmap, glyph_count, metric_count,
            units_per_em, metrics, capabilities, shaping_face: OnceLock::new(), color,
            color_bitmaps: ColorBitmapCache::default(),
            variation,
        })
    }

    pub const fn units_per_em(&self) -> u16 { self.units_per_em }
    pub const fn metrics(&self) -> FontMetrics { self.metrics }
    pub const fn glyph_count(&self) -> u16 { self.glyph_count }
    pub const fn capabilities(&self) -> FontCapabilities { self.capabilities }
    pub(crate) fn id(&self) -> u64 { self.id }
    pub(crate) fn kerning_bytes(&self) -> Result<Option<&[u8]>, ToolkitError> { self.kern.map(|t| t.data(&self.bytes)).transpose() }
    pub(crate) fn source_bytes(&self) -> Arc<[u8]> { self.bytes.clone() }
    pub fn coverage(&self) -> Result<FontCoverage, ToolkitError> { FontCoverage::from_cmap(&self.bytes, self.cmap) }

    pub(crate) fn underline_metrics(&self) -> Result<Option<FontUnderlineMetrics>, ToolkitError> {
        let Some(table) = self.post else { return Ok(None) };
        let data = table.data(&self.bytes)?;
        slice(data, 0, 32)?;
        if !matches!(u32_at(data, 0)?, 0x0001_0000 | 0x0002_0000 | 0x0002_5000 | 0x0003_0000) {
            return Err(unsup("post underline header version"));
        }
        Ok(Some(FontUnderlineMetrics { position: i16_at(data, 8)?, thickness: i16_at(data, 10)? }))
    }

    pub(crate) fn strikethrough_metrics(&self) -> Result<Option<FontStrikethroughMetrics>, ToolkitError> {
        let Some(table) = self.os2 else { return Ok(None) };
        let data = table.data(&self.bytes)?;
        slice(data, 0, 30)?;
        if u16_at(data, 0)? > 5 { return Err(unsup("OS2 strikethrough metrics version")); }
        Ok(Some(FontUnderlineMetrics { position: i16_at(data, 28)?, thickness: i16_at(data, 26)? }))
    }

    pub fn glyph_for_char(&self, character: char) -> Result<Option<GlyphId>, ToolkitError> {
        let code = u32::from(character);
        let value = match self.cmap {
            Cmap::Four { table, segments } => cmap4_lookup(table.data(&self.bytes)?, segments, code)?,
            Cmap::Twelve { table, groups } => cmap12_lookup(table.data(&self.bytes)?, groups, code)?,
        };
        if value >= u32::from(self.glyph_count) { return Err(bad_glyph()); }
        Ok((value != 0).then_some(GlyphId::new(value as u16)))
    }

    pub(crate) fn glyph_for_variation(&self, character: char, selector: char) -> Result<Option<GlyphId>, ToolkitError> {
        let sel = u32::from(selector);
        if !is_variation_selector(sel) { return Err(unsup("non-variation-selector input")); }
        let Some(cmap) = self.variation_cmap else { return Ok(None) };
        let data = cmap.table.data(&self.bytes)?;
        let low = bsearch(cmap.selectors, |m| Ok(u24_at(data, 10 + m * 11)? < sel))?;
        let record = 10 + low * 11;
        if low == cmap.selectors || u24_at(data, record)? != sel { return Ok(None); }
        let records_end = 10 + cmap.selectors * 11;
        let defaults = variation_array(data, u32_at(data, record + 3)?, records_end, 4)?;
        let nondefaults = variation_array(data, u32_at(data, record + 7)?, records_end, 5)?;
        let code = u32::from(character);
        if let Some(glyph) = nondefaults.map(|a| variation_mapping(data, a, code)).transpose()?.flatten() {
            return Ok((glyph != 0).then_some(GlyphId::new(glyph)));
        }
        if defaults.map(|a| variation_default_contains(data, a, code)).transpose()?.unwrap_or(false) {
            return self.glyph_for_char(character);
        }
        Ok(None)
    }

    pub(crate) fn glyph_metrics(&self, glyph: GlyphId) -> Result<GlyphMetrics, ToolkitError> {
        self.check_glyph(glyph)?;
        let bytes = self.hmtx.data(&self.bytes)?;
        let (id, long_count) = (usize::from(glyph.value()), usize::from(self.metric_count));
        let mut advance_width = i32::from(u16_at(bytes, id.min(long_count - 1) * 4)?);
        let bearing = if id < long_count { id * 4 + 2 } else { long_count * 4 + (id - long_count) * 2 };
        let mut left_side_bearing = i32::from(i16_at(bytes, bearing)?);
        if self.variation.is_active() {
            let gid = read_fonts::types::GlyphId::new(u32::from(glyph.value()));
            if let Some(hvar_tbl) = self.variation.hvar
                && let Ok(hvar_data) = hvar_tbl.data(&self.bytes)
                && let Ok(hvar) = read_fonts::tables::hvar::Hvar::read(read_fonts::FontData::new(hvar_data))
            {
                if let Some(d) = hvar.advance_delta(gid, &self.variation.coords) {
                    advance_width += d.to_f64().round() as i32;
                }
                if let Some(d) = hvar.lsb_delta(gid, &self.variation.coords) {
                    left_side_bearing += d.to_f64().round() as i32;
                }
            }
        }
        Ok(GlyphMetrics {
            advance_width: advance_width.clamp(0, i32::from(u16::MAX)) as u16,
            left_side_bearing: left_side_bearing.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
        })
    }

    pub fn glyph_outline(&self, glyph: GlyphId) -> Result<GlyphOutline, ToolkitError> {
        self.check_glyph(glyph)?;
        if let FontOutlines::Cff(table) = self.outlines {
            let mut work = MAX_FONT_CFF_PROGRAM_BYTES;
            return self.cff_outline(glyph, table, &mut work);
        }
        let mut work = OutlineWork::default();
        if !matches!(self.outlines, FontOutlines::Bitmap) {
            glyph_bounds(self.glyph_data(glyph)?)?;
            self.decode(glyph, Affine::identity(), &mut work)?;
        }
        Ok(GlyphOutline { metrics: self.glyph_metrics(glyph)?, path: work.path()? })
    }

    fn cff_outline(&self, glyph: GlyphId, table: Table, work: &mut usize) -> Result<GlyphOutline, ToolkitError> {
        let data = table.data(&self.bytes)?;
        let cff = CffFontRef::new_cff(data, 0, Some(i32::from(self.units_per_em)))?;
        let engine_glyph = read_fonts::types::GlyphId::new(u32::from(glyph.value()));
        let subfont = cff.subfont(cff.subfont_index(engine_glyph).ok_or_else(|| bad("CFF FDSelect glyph"))?, &[])?;
        let local_subrs = if subfont.subrs_offset() == 0 {
            CffIndex::Empty
        } else {
            CffIndex::new(data.get(usize::try_from(subfont.subrs_offset()).map_err(|_| trunc())?..).ok_or_else(trunc)?, false)?
        };
        let (charstrings, global_subrs) = (cff.charstrings(), cff.global_subrs());
        let program = charstrings.get(usize::from(glyph.value())).ok_or_else(|| bad("CFF charstring index"))?;
        let limit = (*work).min(MAX_FONT_CFF_PROGRAM_BYTES);
        let context = FontCffContext {
            source: (data, charstrings, global_subrs, &local_subrs),
            global: global_subrs.clone(), local: local_subrs.clone(),
            remaining: Cell::new(limit), exhausted: Cell::new(false),
        };
        if context.charge(program.len()).is_err() { return Err(over("CFF charstring work")); }
        let mut pen = FontCffPen { builder: PathBuilder::new(), points: 0, contours: 0, failure: None };
        let eval = {
            let mut filter = NopFilterSink::new(&mut pen);
            let mut transform = TransformSink::new(&mut filter, cff.transform(&subfont, None));
            cff_charstring::evaluate(&context, None, program, &mut transform)
        };
        *work -= limit - context.remaining.get();
        if let Some(error) = pen.failure { return Err(error); }
        if context.exhausted.get() { return Err(over("CFF charstring work")); }
        eval?;
        Ok(GlyphOutline { metrics: self.glyph_metrics(glyph)?, path: pen.builder.snapshot() })
    }

    pub(crate) fn glyph_shaping_extents(&self, glyph: GlyphId, work: &mut usize) -> Result<Option<[i32; 4]>, ToolkitError> {
        self.check_glyph(glyph)?;
        match self.outlines {
            FontOutlines::TrueType { .. } => Ok(glyph_bounds(self.glyph_data(glyph)?)?.map(|b| {
                [i32::from(b.x_min), i32::from(b.y_max), i32::from(b.x_max) - i32::from(b.x_min), i32::from(b.y_min) - i32::from(b.y_max)]
            })),
            FontOutlines::Bitmap => Ok(None),
            FontOutlines::Cff(table) => {
                let outline = self.cff_outline(glyph, table, work)?;
                let Some(b) = outline.control_bounds() else { return Ok(Some([0; 4])) };
                let (l, t, r, bot) = ((b.minimum().x() as f32).floor(), (b.maximum().y() as f32).floor(), (b.maximum().x() as f32).ceil(), (b.minimum().y() as f32).ceil());
                let int = |v: f64| if !v.is_finite() || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) { Err(coord_limit()) } else { Ok(v as i32) };
                Ok(Some([int(f64::from(l))?, int(f64::from(t))?, int(f64::from(r) - f64::from(l))?, int(f64::from(bot) - f64::from(t))?]))
            }
        }
    }

    fn check_glyph(&self, glyph: GlyphId) -> Result<(), ToolkitError> {
        if glyph.value() >= self.glyph_count { Err(bad_glyph()) } else { Ok(()) }
    }

    fn glyph_data(&self, glyph: GlyphId) -> Result<&[u8], ToolkitError> {
        self.check_glyph(glyph)?;
        let FontOutlines::TrueType { glyf, loca, long_loca } = self.outlines else {
            return Err(unsup("glyf data requested from a CFF or bitmap font"));
        };
        let loca = loca.data(&self.bytes)?;
        let start = loca_offset(loca, long_loca, usize::from(glyph.value()))?;
        let end = loca_offset(loca, long_loca, usize::from(glyph.value()) + 1)?;
        slice(glyf.data(&self.bytes)?, start, end - start)
    }

    fn decode(&self, glyph: GlyphId, transform: Affine, work: &mut OutlineWork) -> Result<(), ToolkitError> {
        if work.stack.contains(&glyph) { return Err(err(ErrorKind::Cycle, "font: composite cycle")); }
        if work.stack.len() > MAX_FONT_COMPONENT_DEPTH { return Err(over("component depth")); }
        work.stack.push(glyph);
        let result = (|| {
            let bytes = self.glyph_data(glyph)?;
            if bytes.is_empty() { return Ok(()); }
            slice(bytes, 0, 10)?;
            glyph_bounds(bytes)?;
            let contours = i16_at(bytes, 0)?;
            if contours >= 0 { self.decode_simple(glyph, bytes, contours as usize, transform, work) }
            else if contours == -1 { self.decode_composite(glyph, bytes, transform, work) }
            else { Err(unsup("negative composite contour marker")) }
        })();
        work.stack.pop();
        result
    }

    fn decode_simple(&self, glyph: GlyphId, bytes: &[u8], contours: usize, transform: Affine, work: &mut OutlineWork) -> Result<(), ToolkitError> {
        if contours == 0 {
            if bytes.len() != 10 {
                let mut r = Reader::new(bytes, 10);
                let instr = usize::from(r.u16()?);
                r.skip(instr)?;
            }
            return Ok(());
        }
        if contours > MAX_FONT_GLYPH_CONTOURS - work.contour_ends.len() { return Err(over("outline contours")); }
        let mut r = Reader::new(bytes, 10);
        let mut ends = Vec::with_capacity(contours);
        for _ in 0..contours {
            let end = usize::from(r.u16()?);
            if ends.last().is_some_and(|&p| p >= end) { return Err(bad("contour end points")); }
            ends.push(end);
        }
        let count = ends[contours - 1] + 1;
        if count > MAX_FONT_GLYPH_POINTS - work.points.len() { return Err(over("outline points")); }
        let instr = usize::from(r.u16()?);
        r.skip(instr)?;
        let mut flags = Vec::with_capacity(count);
        while flags.len() < count {
            let flag = r.u8()?;
            if flag & 0x80 != 0 { return Err(bad("reserved simple flag")); }
            let repeat = if flag & 0x08 != 0 { usize::from(r.u8()?) } else { 0 };
            if repeat + 1 > count - flags.len() { return Err(bad("flag repeat count")); }
            flags.resize(flags.len() + repeat + 1, flag);
        }
        let mut points = Vec::with_capacity(count);
        let mut coord = 0i32;
        for &flag in &flags {
            coord = coord.checked_add(coordinate_delta(&mut r, flag, 0x02, 0x10)?).ok_or_else(coord_limit)?;
            if i16::try_from(coord).is_err() { return Err(bad("simple x coordinate range")); }
            points.push(GlyphPoint { x: f64::from(coord), y: 0.0, on_curve: flag & 0x01 != 0 });
        }
        coord = 0;
        for (pt, &flag) in points.iter_mut().zip(&flags) {
            coord = coord.checked_add(coordinate_delta(&mut r, flag, 0x04, 0x20)?).ok_or_else(coord_limit)?;
            if i16::try_from(coord).is_err() { return Err(bad("simple y coordinate range")); }
            pt.y = f64::from(coord);
        }
        if self.variation.is_active()
            && let Some(gvar_tbl) = self.variation.gvar
        {
            apply_gvar_simple_deltas(&self.bytes, gvar_tbl, &self.variation.coords, glyph, &mut points, &ends)?;
        }
        let base = work.points.len();
        for pt in points {
            let t = transform.point(pt)?;
            work.points.push(GlyphPoint { x: t.x(), y: t.y(), on_curve: pt.on_curve });
        }
        work.contour_ends.extend(ends.into_iter().map(|e| base + e + 1));
        Ok(())
    }

    fn decode_composite(&self, glyph: GlyphId, bytes: &[u8], parent: Affine, work: &mut OutlineWork) -> Result<(), ToolkitError> {
        let comp_deltas = if self.variation.is_active()
            && let Some(gvar_tbl) = self.variation.gvar
        {
            compute_gvar_composite_deltas(&self.bytes, gvar_tbl, &self.variation.coords, glyph)?
        } else {
            Vec::new()
        };
        let mut r = Reader::new(bytes, 10);
        let (mut has_instr, parent_base, mut first, mut comp_idx) = (false, work.points.len(), true, 0usize);
        loop {
            if work.components >= MAX_FONT_COMPONENTS { return Err(over("components")); }
            work.components += 1;
            let flags = r.u16()?;
            let glyph = GlyphId::new(r.u16()?);
            self.check_glyph(glyph)?;
            if flags & 0xe010 != 0 { return Err(bad("reserved composite flags")); }
            let args = ComponentArgs::read(&mut r, flags)?;
            if first && matches!(args, ComponentArgs::Points { .. }) { return Err(bad("first component must use XY arguments")); }
            first = false;
            if (flags & (0x08 | 0x40 | 0x80)).count_ones() > 1 { return Err(bad("multiple component transforms")); }
            let mut child = Affine::identity();
            if flags & 0x08 != 0 { child.a = r.fixed()?; child.d = child.a; }
            else if flags & 0x40 != 0 { child.a = r.fixed()?; child.d = r.fixed()?; }
            else if flags & 0x80 != 0 { child.a = r.fixed()?; child.b = r.fixed()?; child.c = r.fixed()?; child.d = r.fixed()?; }
            if let ComponentArgs::Offset { x, y } = args {
                let (scaled, unscaled) = (flags & 0x0800 != 0, flags & 0x1000 != 0);
                if scaled && unscaled { return Err(bad("conflicting component offsets")); }
                let (dx, dy) = comp_deltas.get(comp_idx).copied().unwrap_or((0.0, 0.0));
                let (ox, oy) = (x + dx, y + dy);
                if scaled { child.x = child.a * ox + child.c * oy; child.y = child.b * ox + child.d * oy; }
                else { child.x = ox; child.y = oy; }
            }
            comp_idx += 1;
            has_instr |= flags & 0x0100 != 0;
            let child_base = work.points.len();
            self.decode(glyph, parent.compose(child)?, work)?;
            if let ComponentArgs::Points { parent: p_idx, child: c_idx } = args {
                let p = work.points[parent_base..child_base].get(p_idx).copied().ok_or_else(|| unsup("composite parent phantom/missing point"))?;
                let c = work.points[child_base..].get(c_idx).copied().ok_or_else(|| unsup("composite child phantom/missing point"))?;
                let tr = Affine { x: p.x - c.x, y: p.y - c.y, ..Affine::identity() };
                for pt in &mut work.points[child_base..] {
                    let s = tr.point(*pt)?;
                    pt.x = s.x();
                    pt.y = s.y();
                }
            }
            if flags & 0x20 == 0 { break; }
        }
        if has_instr { let instr = usize::from(r.u16()?); r.skip(instr)?; }
        Ok(())
    }
}

fn apply_gvar_simple_deltas(
    font_bytes: &[u8],
    gvar_tbl: Table,
    coords: &[read_fonts::types::F2Dot14],
    glyph: GlyphId,
    points: &mut [GlyphPoint],
    ends: &[usize],
) -> Result<(), ToolkitError> {
    let gvar_data = gvar_tbl.data(font_bytes)?;
    let Ok(gvar) = read_fonts::tables::gvar::Gvar::read(read_fonts::FontData::new(gvar_data)) else {
        return Ok(());
    };
    let gid = read_fonts::types::GlyphId::new(u32::from(glyph.value()));
    let Ok(Some(var_data)) = gvar.glyph_variation_data(gid) else {
        return Ok(());
    };
    let n = points.len();
    if n == 0 {
        return Ok(());
    }
    let orig: Vec<(f64, f64)> = points.iter().map(|p| (p.x, p.y)).collect();
    let mut acc = vec![(0.0f64, 0.0f64); n];
    for (tuple, scalar) in var_data.active_tuples_at(coords) {
        let s = f64::from(scalar.to_f32());
        if s == 0.0 {
            continue;
        }
        if tuple.has_deltas_for_all_points() {
            for delta in tuple.deltas() {
                let idx = usize::from(delta.position);
                if idx < n {
                    acc[idx].0 += f64::from(delta.x_delta) * s;
                    acc[idx].1 += f64::from(delta.y_delta) * s;
                }
            }
        } else {
            let mut sparse = vec![(0.0f64, 0.0f64); n];
            let mut touched = vec![false; n];
            for delta in tuple.deltas() {
                let idx = usize::from(delta.position);
                if idx < n {
                    sparse[idx] = (f64::from(delta.x_delta), f64::from(delta.y_delta));
                    touched[idx] = true;
                }
            }
            let mut start = 0usize;
            for &end in ends {
                if end < n && start <= end {
                    iup_contour(&orig, &touched, &mut sparse, start, end);
                }
                start = end + 1;
            }
            for i in 0..n {
                acc[i].0 += sparse[i].0 * s;
                acc[i].1 += sparse[i].1 * s;
            }
        }
    }
    for (pt, (dx, dy)) in points.iter_mut().zip(acc) {
        pt.x += dx.round();
        pt.y += dy.round();
    }
    Ok(())
}

fn iup_contour(
    orig: &[(f64, f64)],
    touched: &[bool],
    deltas: &mut [(f64, f64)],
    start: usize,
    end: usize,
) {
    let mut touched_indices = Vec::new();
    for i in start..=end {
        if touched[i] {
            touched_indices.push(i);
        }
    }
    if touched_indices.is_empty() {
        return;
    }
    if touched_indices.len() == 1 {
        let d = deltas[touched_indices[0]];
        for i in start..=end {
            deltas[i] = d;
        }
        return;
    }
    let count = end - start + 1;
    let m = touched_indices.len();
    for ti in 0..m {
        let p1 = touched_indices[ti];
        let p2 = touched_indices[(ti + 1) % m];
        let mut cur = if p1 == end { start } else { p1 + 1 };
        let mut steps = 0usize;
        while cur != p2 && steps < count {
            deltas[cur].0 = iup_axis(orig[p1].0, orig[p2].0, orig[cur].0, deltas[p1].0, deltas[p2].0);
            deltas[cur].1 = iup_axis(orig[p1].1, orig[p2].1, orig[cur].1, deltas[p1].1, deltas[p2].1);
            cur = if cur == end { start } else { cur + 1 };
            steps += 1;
        }
    }
}

fn iup_axis(c1: f64, c2: f64, ck: f64, d1: f64, d2: f64) -> f64 {
    if c1 == c2 {
        if d1 == d2 { d1 } else { 0.0 }
    } else if c1 < c2 {
        if ck <= c1 { d1 } else if ck >= c2 { d2 } else { d1 + (d2 - d1) * ((ck - c1) / (c2 - c1)) }
    } else if ck <= c2 {
        d2
    } else if ck >= c1 {
        d1
    } else {
        d2 + (d1 - d2) * ((ck - c2) / (c1 - c2))
    }
}

fn compute_gvar_composite_deltas(
    font_bytes: &[u8],
    gvar_tbl: Table,
    coords: &[read_fonts::types::F2Dot14],
    glyph: GlyphId,
) -> Result<Vec<(f64, f64)>, ToolkitError> {
    let gvar_data = gvar_tbl.data(font_bytes)?;
    let Ok(gvar) = read_fonts::tables::gvar::Gvar::read(read_fonts::FontData::new(gvar_data)) else {
        return Ok(Vec::new());
    };
    let gid = read_fonts::types::GlyphId::new(u32::from(glyph.value()));
    let Ok(Some(var_data)) = gvar.glyph_variation_data(gid) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (tuple, scalar) in var_data.active_tuples_at(coords) {
        let s = f64::from(scalar.to_f32());
        if s == 0.0 {
            continue;
        }
        for delta in tuple.deltas() {
            let idx = usize::from(delta.position);
            if idx >= MAX_FONT_COMPONENTS {
                continue;
            }
            if out.len() <= idx {
                out.resize(idx + 1, (0.0, 0.0));
            }
            out[idx].0 += f64::from(delta.x_delta) * s;
            out[idx].1 += f64::from(delta.y_delta) * s;
        }
    }
    for (dx, dy) in &mut out {
        *dx = dx.round();
        *dy = dy.round();
    }
    Ok(out)
}

#[derive(Debug)]
pub struct GlyphOutline { metrics: GlyphMetrics, path: PathSnapshot }

impl GlyphOutline {
    pub fn path(&self) -> &PathSnapshot { &self.path }
    pub const fn metrics(&self) -> GlyphMetrics { self.metrics }
    pub(crate) fn control_bounds(&self) -> Option<PathBounds> { self.path.control_bounds() }
}

struct FontCffContext<'a, C> {
    source: C,
    global: CffIndex<'a>,
    local: CffIndex<'a>,
    remaining: Cell<usize>,
    exhausted: Cell<bool>,
}

impl<'a, C> FontCffContext<'a, C> {
    fn charge(&self, bytes: usize) -> Result<(), CffError> {
        let Some(rem) = self.remaining.get().checked_sub(bytes.max(1)) else {
            self.exhausted.set(true);
            return Err(CffError::Malformed);
        };
        self.remaining.set(rem);
        Ok(())
    }
    fn subroutine(&self, table: &CffIndex<'a>, index: i32) -> Result<&'a [u8], CffError> {
        let idx = index.checked_add(table.subr_bias()).and_then(|i| usize::try_from(i).ok()).ok_or(CffError::Malformed)?;
        let prog = table.get(idx).ok_or(CffError::Malformed)?;
        self.charge(prog.len())?;
        Ok(prog)
    }
}

impl<C: CharstringContext> CharstringContext for FontCffContext<'_, C> {
    fn kind(&self) -> CharstringKind { self.source.kind() }
    fn seac_components(&self, base: i32, accent: i32) -> Result<[&[u8]; 2], CffError> {
        let comps = self.source.seac_components(base, accent)?;
        for prog in comps { self.charge(prog.len())?; }
        Ok(comps)
    }
    fn global_subr(&self, index: i32) -> Result<&[u8], CffError> { self.subroutine(&self.global, index) }
    fn subr(&self, index: i32) -> Result<&[u8], CffError> { self.subroutine(&self.local, index) }
    fn weight_vector(&self) -> &[read_fonts::types::Fixed] { self.source.weight_vector() }
}

struct FontCffPen { builder: PathBuilder, points: usize, contours: usize, failure: Option<ToolkitError> }

impl FontCffPen {
    fn point(x: read_fonts::types::Fixed, y: read_fonts::types::Fixed) -> Result<PathPoint, ToolkitError> {
        let (x, y) = (x.to_f64(), y.to_f64());
        if !x.is_finite() || !y.is_finite() || x.abs() > MAX_FONT_OUTLINE_COORDINATE || y.abs() > MAX_FONT_OUTLINE_COORDINATE {
            return Err(coord_limit());
        }
        Ok(PathPoint::new(x, y)?)
    }
    fn push(&mut self, points: usize, contours: usize, cmd: Result<PathCommand, ToolkitError>) {
        if self.failure.is_some() { return; }
        let res = (|| {
            self.points = self.points.checked_add(points).filter(|&p| p <= MAX_FONT_GLYPH_POINTS).ok_or_else(|| over("CFF outline points"))?;
            self.contours = self.contours.checked_add(contours).filter(|&c| c <= MAX_FONT_GLYPH_CONTOURS).ok_or_else(|| over("CFF outline contours"))?;
            self.builder.push(cmd?)?;
            Ok(())
        })();
        if let Err(e) = res { self.failure = Some(e); }
    }
}

impl cff_charstring::CommandSink for FontCffPen {
    fn move_to(&mut self, x: read_fonts::types::Fixed, y: read_fonts::types::Fixed) { self.push(1, 0, Self::point(x, y).map(PathCommand::Move)); }
    fn line_to(&mut self, x: read_fonts::types::Fixed, y: read_fonts::types::Fixed) { self.push(1, 0, Self::point(x, y).map(PathCommand::Line)); }
    fn curve_to(&mut self, cx0: read_fonts::types::Fixed, cy0: read_fonts::types::Fixed, cx1: read_fonts::types::Fixed, cy1: read_fonts::types::Fixed, x: read_fonts::types::Fixed, y: read_fonts::types::Fixed) {
        let cmd = (|| Ok(PathCommand::Cubic { control_one: Self::point(cx0, cy0)?, control_two: Self::point(cx1, cy1)?, end: Self::point(x, y)? }))();
        self.push(3, 0, cmd);
    }
    fn close(&mut self) { self.push(0, 1, Ok(PathCommand::Close)); }
}

#[derive(Default)]
struct OutlineWork { points: Vec<GlyphPoint>, contour_ends: Vec<usize>, stack: Vec<GlyphId>, components: usize }

impl OutlineWork {
    fn path(&self) -> Result<PathSnapshot, ToolkitError> {
        let mut builder = PathBuilder::new();
        let mut first = 0;
        for &end in &self.contour_ends {
            emit_contour(&self.points[first..end], Affine::identity(), &mut builder)?;
            first = end;
        }
        Ok(builder.snapshot())
    }
}

#[derive(Clone, Copy)]
enum ComponentArgs { Offset { x: f64, y: f64 }, Points { parent: usize, child: usize } }

impl ComponentArgs {
    fn read(r: &mut Reader<'_>, flags: u16) -> Result<Self, ToolkitError> {
        let words = flags & 0x01 != 0;
        Ok(if flags & 0x02 != 0 {
            let (x, y) = if words { (f64::from(r.i16()?), f64::from(r.i16()?)) } else { (f64::from(r.i8()?), f64::from(r.i8()?)) };
            Self::Offset { x, y }
        } else {
            let (parent, child) = if words { (usize::from(r.u16()?), usize::from(r.u16()?)) } else { (usize::from(r.u8()?), usize::from(r.u8()?)) };
            Self::Points { parent, child }
        })
    }
}

#[derive(Clone, Copy)]
struct GlyphPoint { x: f64, y: f64, on_curve: bool }
impl GlyphPoint {
    fn midpoint(self, other: Self) -> Self { Self { x: (self.x + other.x) * 0.5, y: (self.y + other.y) * 0.5, on_curve: true } }
}

#[derive(Clone, Copy)]
struct Affine { a: f64, b: f64, c: f64, d: f64, x: f64, y: f64 }
impl Affine {
    fn identity() -> Self { Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, x: 0.0, y: 0.0 } }
    fn compose(self, c: Self) -> Result<Self, ToolkitError> {
        let r = Self {
            a: self.a * c.a + self.c * c.b, b: self.b * c.a + self.d * c.b,
            c: self.a * c.c + self.c * c.d, d: self.b * c.c + self.d * c.d,
            x: self.a * c.x + self.c * c.y + self.x, y: self.b * c.x + self.d * c.y + self.y,
        };
        if [r.a, r.b, r.c, r.d, r.x, r.y].iter().any(|v| !v.is_finite()) { return Err(coord_limit()); }
        Ok(r)
    }
    fn point(self, pt: GlyphPoint) -> Result<PathPoint, ToolkitError> {
        let (x, y) = (self.a * pt.x + self.c * pt.y + self.x, self.b * pt.x + self.d * pt.y + self.y);
        if !x.is_finite() || !y.is_finite() || x.abs() > MAX_FONT_OUTLINE_COORDINATE || y.abs() > MAX_FONT_OUTLINE_COORDINATE {
            return Err(coord_limit());
        }
        Ok(PathPoint::new(x, y)?)
    }
}

fn emit_contour(points: &[GlyphPoint], tr: Affine, builder: &mut PathBuilder) -> Result<(), ToolkitError> {
    let (first, last) = (points[0], points[points.len() - 1]);
    let (origin, begin, count) = if first.on_curve { (first, 1, points.len() - 1) }
        else if last.on_curve { (last, 0, points.len() - 1) }
        else { (last.midpoint(first), 0, points.len()) };
    let start = tr.point(origin)?;
    builder.push(PathCommand::Move(start))?;
    let mut pending: Option<GlyphPoint> = None;
    for &pt in &points[begin..begin + count] {
        if pt.on_curve {
            if let Some(ctrl) = pending.take() {
                builder.push(PathCommand::Quadratic { control: tr.point(ctrl)?, end: tr.point(pt)? })?;
            } else {
                builder.push(PathCommand::Line(tr.point(pt)?))?;
            }
        } else {
            if let Some(ctrl) = pending {
                builder.push(PathCommand::Quadratic { control: tr.point(ctrl)?, end: tr.point(ctrl.midpoint(pt))? })?;
            }
            pending = Some(pt);
        }
    }
    if let Some(ctrl) = pending { builder.push(PathCommand::Quadratic { control: tr.point(ctrl)?, end: start })?; }
    builder.push(PathCommand::Close)?;
    Ok(())
}

fn glyph_bounds(bytes: &[u8]) -> Result<Option<GlyphDeclaredBounds>, ToolkitError> {
    if bytes.is_empty() { return Ok(None); }
    slice(bytes, 0, 10)?;
    let b = GlyphDeclaredBounds { x_min: i16_at(bytes, 2)?, y_min: i16_at(bytes, 4)?, x_max: i16_at(bytes, 6)?, y_max: i16_at(bytes, 8)? };
    if b.x_min > b.x_max || b.y_min > b.y_max { return Err(bad("glyph header bounds")); }
    Ok(Some(b))
}

fn coordinate_delta(r: &mut Reader<'_>, flag: u8, short: u8, same: u8) -> Result<i32, ToolkitError> {
    if flag & short != 0 { let v = i32::from(r.u8()?); Ok(if flag & same != 0 { v } else { -v }) }
    else if flag & same != 0 { Ok(0) }
    else { Ok(i32::from(r.i16()?)) }
}

fn loca_offset(bytes: &[u8], long: bool, index: usize) -> Result<usize, ToolkitError> {
    if long { usize32_at(bytes, index * 4) } else { Ok(usize::from(u16_at(bytes, index * 2)?) * 2) }
}

fn select_cmap(bytes: &[u8], table: Table, glyph_count: u16) -> Result<Cmap, ToolkitError> {
    let data = table.data(bytes)?;
    if u16_at(data, 0)? != 0 { return Err(unsup("cmap version")); }
    let records = usize::from(u16_at(data, 2)?);
    if records > MAX_FONT_CMAP_RECORDS { return Err(over("cmap encoding records")); }
    let records_end = 4 + records * 8;
    slice(data, 0, records_end)?;
    let (mut selected, mut best_rank) = (None, 0u8);
    for i in 0..records {
        let base = 4 + i * 8;
        let (platform, encoding, offset) = (u16_at(data, base)?, u16_at(data, base + 2)?, usize32_at(data, base + 4)?);
        if offset < records_end { return Err(bad("cmap subtable offset")); }
        let format = u16_at(data, offset)?;
        let rank = match (platform, encoding, format) { (3, 10, 12) => 4, (0, _, 12) => 3, (3, 1, 4) => 2, (0, _, 4) => 1, _ => 0 };
        if rank > best_rank { selected = Some((offset, format)); best_rank = rank; }
    }
    let (offset, format) = selected.ok_or_else(|| unsup("Unicode cmap format 4/12 absent"))?;
    let available = slice(data, offset, data.len() - offset)?;
    let length = if format == 4 { usize::from(u16_at(available, 2)?) } else { usize32_at(available, 4)? };
    slice(available, 0, length)?;
    let subtable = Table { offset: table.offset + offset, length };
    let data = subtable.data(bytes)?;
    if format == 4 {
        let segs_x2 = usize::from(u16_at(data, 6)?);
        if segs_x2 == 0 || segs_x2 % 2 != 0 { return Err(bad("cmap4 segment count")); }
        let segments = segs_x2 / 2;
        if segments > MAX_FONT_CMAP_SEGMENTS { return Err(over("cmap4 segments")); }
        let arrays_end = 16 + segments * 8;
        slice(data, 0, arrays_end)?;
        if u16_at(data, 14 + segments * 2)? != 0 { return Err(bad("cmap4 reserved pad")); }
        let mut prev = None;
        for i in 0..segments {
            let (end, start) = (u16_at(data, 14 + i * 2)?, u16_at(data, 16 + segments * 2 + i * 2)?);
            if start > end || prev.is_some_and(|p| start <= p) { return Err(bad("cmap4 segment order")); }
            let range_pos = 16 + segments * 6 + i * 2;
            let range = usize::from(u16_at(data, range_pos)?);
            if range != 0 {
                let first = range_pos + range;
                if range % 2 != 0 || first < arrays_end { return Err(bad("cmap4 glyph array offset")); }
                slice(data, first + usize::from(end - start) * 2, 2)?;
            }
            if i == segments - 1 && (start != 0xffff || end != 0xffff) { return Err(bad("cmap4 sentinel")); }
            prev = Some(end);
        }
        Ok(Cmap::Four { table: subtable, segments })
    } else {
        slice(data, 0, 16)?;
        if u16_at(data, 2)? != 0 { return Err(bad("cmap12 reserved field")); }
        let groups = usize32_at(data, 12)?;
        if groups > MAX_FONT_CMAP_GROUPS { return Err(over("cmap12 groups")); }
        slice(data, 16, groups * 12)?;
        let mut prev = None;
        for i in 0..groups {
            let base = 16 + i * 12;
            let (start, end, glyph) = (u32_at(data, base)?, u32_at(data, base + 4)?, u32_at(data, base + 8)?);
            if start > end || end > 0x10ffff || prev.is_some_and(|p| start <= p) { return Err(bad("cmap12 group order/range")); }
            if glyph.checked_add(end - start).ok_or_else(bad_glyph)? >= u32::from(glyph_count) { return Err(bad_glyph()); }
            prev = Some(end);
        }
        Ok(Cmap::Twelve { table: subtable, groups })
    }
}

#[derive(Clone, Copy)]
struct VariationArray { offset: usize, count: usize }

fn is_variation_selector(c: u32) -> bool {
    (0x180b..=0x180d).contains(&c) || c == 0x180f || (0xfe00..=0xfe0f).contains(&c) || (0xe0100..=0xe01ef).contains(&c)
}
fn unicode_scalar_range(start: u32, end: u32) -> bool {
    start <= end && end <= 0x10ffff && (end < 0xd800 || start > 0xdfff)
}

fn variation_array(data: &[u8], offset: u32, records_end: usize, stride: usize) -> Result<Option<VariationArray>, ToolkitError> {
    if offset == 0 { return Ok(None); }
    let offset = usize::try_from(offset).map_err(|_| trunc())?;
    if offset < records_end { return Err(bad("cmap14 array offset into header/records")); }
    let count = usize32_at(data, offset)?;
    if count > MAX_FONT_CMAP_UVS_ENTRIES { return Err(over("cmap14 array entries")); }
    let entries = offset.checked_add(4).ok_or_else(trunc)?;
    slice(data, entries, count.checked_mul(stride).ok_or_else(trunc)?)?;
    Ok(Some(VariationArray { offset: entries, count }))
}

fn variation_range(data: &[u8], array: VariationArray, index: usize) -> Result<(u32, u32), ToolkitError> {
    let off = array.offset + index * 4;
    let start = u24_at(data, off)?;
    let end = start.checked_add(u32::from(slice(data, off + 3, 1)?[0])).ok_or_else(|| bad("cmap14 range end"))?;
    Ok((start, end))
}

fn select_variation_cmap(bytes: &[u8], table: Table, glyph_count: u16) -> Result<Option<VariationCmap>, ToolkitError> {
    let data = table.data(bytes)?;
    let count = usize::from(u16_at(data, 2)?);
    if count > MAX_FONT_CMAP_RECORDS { return Err(over("cmap encoding records")); }
    let records_end = 4 + count * 8;
    slice(data, 0, records_end)?;
    let mut selected = None;
    for i in 0..count {
        let rec = 4 + i * 8;
        let (platform, encoding, offset) = (u16_at(data, rec)?, u16_at(data, rec + 2)?, usize32_at(data, rec + 4)?);
        if offset < records_end { return Err(bad("cmap subtable offset")); }
        let format = u16_at(data, offset)?;
        let is_uvs = platform == 0 && encoding == 5;
        if format == 14 && !is_uvs { return Err(bad("cmap14 platform/encoding")); }
        if !is_uvs { continue; }
        if format != 14 { return Err(unsup("Unicode variation encoding requires cmap14")); }
        if selected.is_some() { return Err(bad("duplicate cmap14 encoding record")); }
        selected = Some(offset);
    }
    let Some(offset) = selected else { return Ok(None) };
    let available = slice(data, offset, data.len() - offset)?;
    let length = usize32_at(available, 2)?;
    let sub = slice(available, 0, length)?;
    slice(sub, 0, 10)?;
    let selectors = usize32_at(sub, 6)?;
    if selectors > MAX_FONT_CMAP_UVS_SELECTORS { return Err(over("cmap14 selectors")); }
    let rec_end = 10 + selectors * 11;
    slice(sub, 0, rec_end)?;
    let (mut prev_sel, mut visited) = (None, 0usize);
    for i in 0..selectors {
        let rec = 10 + i * 11;
        let sel = u24_at(sub, rec)?;
        if !is_variation_selector(sel) || prev_sel.is_some_and(|p| p >= sel) { return Err(bad("cmap14 selector value/order")); }
        prev_sel = Some(sel);
        let defaults = variation_array(sub, u32_at(sub, rec + 3)?, rec_end, 4)?;
        let nondefaults = variation_array(sub, u32_at(sub, rec + 7)?, rec_end, 5)?;
        let entries = defaults.map_or(0, |a| a.count).checked_add(nondefaults.map_or(0, |a| a.count)).ok_or_else(|| over("cmap14 aggregate entries"))?;
        visited = visited.checked_add(entries).ok_or_else(|| over("cmap14 aggregate entries"))?;
        if visited > MAX_FONT_CMAP_UVS_ENTRIES { return Err(over("cmap14 aggregate entries")); }
        if let Some(arr) = defaults {
            let mut prev_end = None;
            for r in 0..arr.count {
                let (s, e) = variation_range(sub, arr, r)?;
                if !unicode_scalar_range(s, e) || prev_end.is_some_and(|p| s <= p) { return Err(bad("cmap14 default range/order")); }
                prev_end = Some(e);
            }
        }
        if let Some(arr) = nondefaults {
            let (mut prev_code, mut def_idx) = (None, 0usize);
            for m in 0..arr.count {
                let entry = arr.offset + m * 5;
                let (code, glyph) = (u24_at(sub, entry)?, u16_at(sub, entry + 3)?);
                if !unicode_scalar_range(code, code) || prev_code.is_some_and(|p| code <= p) { return Err(bad("cmap14 nondefault value/order")); }
                if glyph >= glyph_count { return Err(bad_glyph()); }
                prev_code = Some(code);
                if let Some(defs) = defaults {
                    while def_idx < defs.count {
                        let (s, e) = variation_range(sub, defs, def_idx)?;
                        if code > e { def_idx += 1; } else if code >= s { return Err(bad("cmap14 default/nondefault overlap")); } else { break; }
                    }
                }
            }
        }
    }
    Ok(Some(VariationCmap { table: Table { offset: table.offset + offset, length }, selectors }))
}

fn variation_default_contains(data: &[u8], array: VariationArray, code: u32) -> Result<bool, ToolkitError> {
    let low = bsearch(array.count, |m| Ok(variation_range(data, array, m)?.1 < code))?;
    Ok(low < array.count && variation_range(data, array, low)?.0 <= code)
}

fn variation_mapping(data: &[u8], array: VariationArray, code: u32) -> Result<Option<u16>, ToolkitError> {
    let low = bsearch(array.count, |m| Ok(u24_at(data, array.offset + m * 5)? < code))?;
    let entry = array.offset + low * 5;
    Ok((low < array.count && u24_at(data, entry)? == code).then(|| u16_at(data, entry + 3)).transpose()?)
}

fn cmap4_lookup(data: &[u8], segments: usize, code: u32) -> Result<u32, ToolkitError> {
    if code > 0xffff { return Ok(0); }
    let code = code as u16;
    let low = bsearch(segments, |m| Ok(u16_at(data, 14 + m * 2)? < code))?;
    if low == segments { return Ok(0); }
    let start = u16_at(data, 16 + segments * 2 + low * 2)?;
    if code < start { return Ok(0); }
    let delta = u16_at(data, 16 + segments * 4 + low * 2)?;
    let range_pos = 16 + segments * 6 + low * 2;
    let range = usize::from(u16_at(data, range_pos)?);
    let glyph = if range == 0 { code } else { u16_at(data, range_pos + range + usize::from(code - start) * 2)? };
    if range != 0 && glyph == 0 { return Ok(0); }
    Ok(u32::from(glyph.wrapping_add(delta)))
}

fn cmap12_lookup(data: &[u8], groups: usize, code: u32) -> Result<u32, ToolkitError> {
    let low = bsearch(groups, |m| Ok(u32_at(data, 16 + m * 12 + 4)? < code))?;
    if low == groups { return Ok(0); }
    let base = 16 + low * 12;
    let start = u32_at(data, base)?;
    if code < start { return Ok(0); }
    u32_at(data, base + 8)?.checked_add(code - start).ok_or_else(bad_glyph)
}

struct Reader<'a> { bytes: &'a [u8], pos: usize }
impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], pos: usize) -> Self { Self { bytes, pos } }
    fn skip(&mut self, len: usize) -> Result<(), ToolkitError> { slice(self.bytes, self.pos, len)?; self.pos += len; Ok(()) }
    fn u8(&mut self) -> Result<u8, ToolkitError> { let v = slice(self.bytes, self.pos, 1)?[0]; self.pos += 1; Ok(v) }
    fn i8(&mut self) -> Result<i8, ToolkitError> { Ok(self.u8()? as i8) }
    fn u16(&mut self) -> Result<u16, ToolkitError> { let v = u16_at(self.bytes, self.pos)?; self.pos += 2; Ok(v) }
    fn i16(&mut self) -> Result<i16, ToolkitError> { Ok(self.u16()? as i16) }
    fn fixed(&mut self) -> Result<f64, ToolkitError> { Ok(f64::from(self.i16()?) / 16_384.0) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub(crate) enum FontGlyphClass { Unclassified = 0, Base = 1, Ligature = 2, Mark = 3, Component = 4 }

impl FontGlyphClass {
    fn read(v: u16) -> Result<Self, ToolkitError> {
        match v {
            0 => Ok(Self::Unclassified), 1 => Ok(Self::Base), 2 => Ok(Self::Ligature),
            3 => Ok(Self::Mark), 4 => Ok(Self::Component),
            _ => Err(bad("GDEF glyph class")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FontLigatureCaret { pub design_units: f64, pub device_pixels: i16 }

pub(crate) struct FontGlyphDefinitions<'a> {
    font: &'a Font,
    classes: Option<FontGdefArray<'a>>,
    ligatures: Option<FontGdefLigatures<'a>>,
}

pub(crate) struct FontLigatureCarets<'a> { font: &'a Font, glyph: GlyphId, data: &'a [u8], count: usize }

struct FontGdefArray<'a> { data: &'a [u8], format: u16, count: usize, coverage: bool, covered: usize }

impl<'a> FontGdefArray<'a> {
    fn parse(data: &'a [u8], glyph_count: u16, coverage: bool) -> Result<Self, ToolkitError> {
        let format = u16_at(data, 0)?;
        let count = usize::from(u16_at(data, if !coverage && format == 1 { 4 } else { 2 })?);
        let header = if !coverage && format == 1 { 6 } else { 4 };
        let stride = match format { 1 => 2, 2 => 6, _ => return Err(unsup("GDEF coverage/class format")) };
        slice(data, header, count * stride)?;
        let (mut prev, mut covered) = (None, 0usize);
        if format == 1 && !coverage {
            if usize::from(u16_at(data, 2)?) + count > usize::from(glyph_count) { return Err(bad("GDEF class array extent")); }
            for i in 0..count { FontGlyphClass::read(u16_at(data, header + i * stride)?)?; }
        } else {
            for i in 0..count {
                let at = header + i * stride;
                let first = u16_at(data, at)?;
                let last = if format == 2 { u16_at(data, at + 2)? } else { first };
                if first > last || last >= glyph_count || prev.is_some_and(|old| old >= first) {
                    return Err(bad("GDEF glyph coverage order/range"));
                }
                if format == 2 {
                    let val = u16_at(data, at + 4)?;
                    if coverage { if usize::from(val) != covered { return Err(bad("GDEF coverage index")); } }
                    else { FontGlyphClass::read(val)?; }
                }
                covered += usize::from(last) - usize::from(first) + 1;
                prev = Some(last);
            }
        }
        Ok(Self { data, format, count, coverage, covered: if coverage { covered } else { 0 } })
    }

    fn lookup(&self, glyph: GlyphId) -> Result<Option<u16>, ToolkitError> {
        let g = glyph.value();
        if self.format == 1 && !self.coverage {
            let Some(idx) = g.checked_sub(u16_at(self.data, 2)?).map(usize::from) else { return Ok(None) };
            return if idx < self.count { u16_at(self.data, 6 + idx * 2).map(Some) } else { Ok(None) };
        }
        let (mut low, mut high, stride) = (0, self.count, if self.format == 1 { 2 } else { 6 });
        while low < high {
            let mid = low + (high - low) / 2;
            let at = 4 + mid * stride;
            let first = u16_at(self.data, at)?;
            let last = if self.format == 2 { u16_at(self.data, at + 2)? } else { first };
            if g < first { high = mid; }
            else if g > last { low = mid + 1; }
            else if self.format == 1 { return Ok(Some(u16::try_from(mid).map_err(|_| bad("GDEF coverage index"))?)); }
            else {
                let val = u16_at(self.data, at + 4)?;
                return Ok(Some(if self.coverage { val.checked_add(g - first).ok_or_else(|| bad("GDEF coverage index"))? } else { val }));
            }
        }
        Ok(None)
    }
}

struct FontGdefLigatures<'a> { data: &'a [u8], coverage: FontGdefArray<'a>, count: usize }

impl Font {
    pub(crate) fn glyph_definitions(&self) -> Result<Option<FontGlyphDefinitions<'_>>, ToolkitError> {
        let Some(table) = self.gdef else { return Ok(None) };
        let data = table.data(&self.bytes)?;
        let header = match u32_at(data, 0)? {
            0x0001_0000 => 12, 0x0001_0002 => 14, 0x0001_0003 => 18,
            _ => return Err(unsup("GDEF version")),
        };
        slice(data, 0, header)?;
        let c_off = usize::from(u16_at(data, 4)?);
        let classes = if c_off == 0 { None } else { Some(FontGdefArray::parse(data.get(c_off..).ok_or_else(trunc)?, self.glyph_count, false)?) };
        let l_off = usize::from(u16_at(data, 8)?);
        let ligatures = if l_off == 0 {
            None
        } else {
            let list = data.get(l_off..).ok_or_else(trunc)?;
            let count = usize::from(u16_at(list, 2)?);
            slice(list, 4, count * 2)?;
            let cov_off = usize::from(u16_at(list, 0)?);
            if cov_off == 0 { return Err(bad("GDEF ligature coverage offset")); }
            let coverage = FontGdefArray::parse(list.get(cov_off..).ok_or_else(trunc)?, self.glyph_count, true)?;
            if coverage.covered != count { return Err(bad("GDEF ligature coverage/count")); }
            Some(FontGdefLigatures { data: list, coverage, count })
        };
        Ok(Some(FontGlyphDefinitions { font: self, classes, ligatures }))
    }

    fn glyph_control_point(&self, glyph: GlyphId, point: u16) -> Result<Option<PathPoint>, ToolkitError> {
        self.check_glyph(glyph)?;
        if matches!(self.outlines, FontOutlines::Cff(_) | FontOutlines::Bitmap) {
            return Err(unsup("CFF contour-point caret indexing"));
        }
        let mut work = OutlineWork::default();
        self.decode(glyph, Affine::identity(), &mut work)?;
        work.points.get(usize::from(point)).map(|p| PathPoint::new(p.x, p.y).map_err(ToolkitError::from)).transpose()
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ColorGlyph { Layers(Vec<ColorGlyphLayer>), Bitmap(Arc<ColorGlyphBitmap>) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ColorGlyphLayer { pub glyph: GlyphId, pub color: Option<crate::surface::RgbaPixel> }

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct ColorGlyphBitmap {
    pub dimensions: crate::geometry::PixelDimensions,
    pub pixels: Vec<crate::surface::RgbaPixel>,
    pub pixels_per_em: u16,
    pub left: i32,
    pub top: i32,
}

#[derive(Clone, Copy, Debug, Default)]
struct FontColorTables { colr: Option<Table>, cpal: Option<Table>, cbdt: Option<Table>, cblc: Option<Table>, sbix: Option<Table> }

#[derive(Clone, Copy)]
struct ColorStrike { pixels_per_em: u16, offset: usize }

fn best_strike(strikes: &[ColorStrike], pixel_size: f64) -> Option<ColorStrike> {
    strikes.iter().filter(|s| f64::from(s.pixels_per_em) >= pixel_size).min_by_key(|s| s.pixels_per_em)
        .or_else(|| strikes.iter().max_by_key(|s| s.pixels_per_em))
        .copied()
}

fn decode_color_png(data: &[u8], pixels_per_em: u16, left: i32, top: i32) -> Result<ColorGlyphBitmap, ToolkitError> {
    let decoded = crate::png::decode_png_rgba(data, crate::png::PngDecodeOptions::pixbuf()).map_err(|_| bad("colour glyph PNG"))?;
    Ok(ColorGlyphBitmap { dimensions: decoded.dimensions(), pixels: decoded.into_pixels(), pixels_per_em, left, top })
}

impl Font {
    pub(crate) fn color_glyph(&self, glyph: GlyphId, pixel_size: f64) -> Result<Option<ColorGlyph>, ToolkitError> {
        self.check_glyph(glyph)?;
        if self.color.sbix.is_some() || (self.color.cbdt.is_some() && self.color.cblc.is_some()) {
            if let Some(bitmap) = self.cached_color_bitmap(glyph, pixel_size)? {
                return Ok(Some(ColorGlyph::Bitmap(bitmap)));
            }
        }
        if self.color.colr.is_some() && self.color.cpal.is_some() {
            return Ok(self.colr_layers(glyph)?.map(ColorGlyph::Layers));
        }
        Ok(None)
    }

    fn cached_color_bitmap(&self, glyph: GlyphId, pixel_size: f64) -> Result<Option<Arc<ColorGlyphBitmap>>, ToolkitError> {
        let strike = match self.sbix_strikes()? {
            s if !s.is_empty() => best_strike(&s, pixel_size),
            _ => best_strike(&self.cblc_strikes(glyph)?, pixel_size),
        };
        let Some(strike) = strike else { return Ok(None) };
        let key = (glyph.value(), strike.pixels_per_em);
        let mut cache = self.color_bitmaps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(known) = cache.get(&key) { return Ok(known.clone()); }
        let decoded = if self.color.sbix.is_some() { self.sbix_bitmap(glyph, strike)? } else { self.cbdt_bitmap(glyph, strike)? }.map(Arc::new);
        if cache.len() >= MAX_COLOR_BITMAP_CACHE { cache.clear(); }
        cache.insert(key, decoded.clone());
        Ok(decoded)
    }

    fn sbix_strikes(&self) -> Result<Vec<ColorStrike>, ToolkitError> {
        let Some(table) = self.color.sbix else { return Ok(Vec::new()) };
        let data = table.data(&self.bytes)?;
        slice(data, 0, 8)?;
        let count = usize::try_from(u32_at(data, 4)?).map_err(|_| over("sbix strikes"))?;
        if count > MAX_COLOR_STRIKES { return Err(over("sbix strikes")); }
        (0..count).map(|i| {
            let offset = usize32_at(data, 8 + i * 4)?;
            Ok(ColorStrike { pixels_per_em: u16_at(data, offset)?, offset })
        }).collect()
    }

    fn sbix_bitmap(&self, glyph: GlyphId, strike: ColorStrike) -> Result<Option<ColorGlyphBitmap>, ToolkitError> {
        let data = self.color.sbix.ok_or_else(|| missing(*b"sbix"))?.data(&self.bytes)?;
        let mut id = usize::from(glyph.value());
        for _ in 0..4 {
            let offsets = strike.offset + 4;
            let (start, end) = (usize32_at(data, offsets + id * 4)?, usize32_at(data, offsets + (id + 1) * 4)?);
            if end <= start { return Ok(None); }
            let record = slice(data, strike.offset + start, end - start)?;
            slice(record, 0, 8)?;
            let payload = &record[8..];
            match &record[4..8] {
                b"dupe" => { id = usize::from(u16_at(payload, 0)?); self.check_glyph(GlyphId::new(id as u16))?; }
                b"png " => {
                    let mut bmp = decode_color_png(payload, strike.pixels_per_em, i32::from(i16_at(record, 0)?), 0)?;
                    let h = i32::try_from(bmp.dimensions.height()).map_err(|_| coord_limit())?;
                    bmp.top = i32::from(i16_at(record, 2)?) + h;
                    return Ok(Some(bmp));
                }
                _ => return Ok(None),
            }
        }
        Err(bad("sbix dupe chain"))
    }

    fn cblc_strikes(&self, glyph: GlyphId) -> Result<Vec<ColorStrike>, ToolkitError> {
        let (Some(cblc), Some(_)) = (self.color.cblc, self.color.cbdt) else { return Ok(Vec::new()) };
        let data = cblc.data(&self.bytes)?;
        slice(data, 0, 8)?;
        if !(2..=3).contains(&u16_at(data, 0)?) { return Err(unsup("CBLC version")); }
        let count = usize::try_from(u32_at(data, 4)?).map_err(|_| over("CBLC sizes"))?;
        if count > MAX_COLOR_STRIKES { return Err(over("CBLC sizes")); }
        let mut strikes = Vec::new();
        for i in 0..count {
            let rec = 8 + i * 48;
            slice(data, rec, 48)?;
            if (u16_at(data, rec + 40)?..=u16_at(data, rec + 42)?).contains(&glyph.value()) {
                strikes.push(ColorStrike { pixels_per_em: u16::from(data[rec + 45]), offset: rec });
            }
        }
        Ok(strikes)
    }

    fn cbdt_bitmap(&self, glyph: GlyphId, strike: ColorStrike) -> Result<Option<ColorGlyphBitmap>, ToolkitError> {
        let cblc = self.color.cblc.ok_or_else(|| missing(*b"CBLC"))?.data(&self.bytes)?;
        let cbdt = self.color.cbdt.ok_or_else(|| missing(*b"CBDT"))?.data(&self.bytes)?;
        let array = usize32_at(cblc, strike.offset)?;
        let subtables = usize32_at(cblc, strike.offset + 8)?;
        if subtables > MAX_COLOR_SUBTABLES { return Err(over("CBLC index subtables")); }
        let id = glyph.value();
        for i in 0..subtables {
            let entry = array + i * 8;
            let (first, last) = (u16_at(cblc, entry)?, u16_at(cblc, entry + 2)?);
            if !(first..=last).contains(&id) { continue; }
            let subtable = array + usize32_at(cblc, entry + 4)?;
            return self.cbdt_record(cblc, cbdt, subtable, usize::from(id - first), id, strike);
        }
        Ok(None)
    }

    fn cbdt_record(&self, cblc: &[u8], cbdt: &[u8], subtable: usize, pos: usize, id: u16, strike: ColorStrike) -> Result<Option<ColorGlyphBitmap>, ToolkitError> {
        let (idx_fmt, img_fmt, img_data) = (u16_at(cblc, subtable)?, u16_at(cblc, subtable + 2)?, usize32_at(cblc, subtable + 4)?);
        let body = subtable + 8;
        let mut index_metrics = None;
        let range = match idx_fmt {
            1 => Some(usize32_at(cblc, body + pos * 4)?..usize32_at(cblc, body + (pos + 1) * 4)?),
            3 => Some(usize::from(u16_at(cblc, body + pos * 2)?)..usize::from(u16_at(cblc, body + (pos + 1) * 2)?)),
            2 => {
                let sz = usize32_at(cblc, body)?;
                index_metrics = Some(slice(cblc, body + 4, 8)?);
                Some(sz * pos..sz * (pos + 1))
            }
            4 => {
                let count = usize32_at(cblc, body)?;
                if count > usize::from(u16::MAX) { return Err(over("CBLC glyph pairs")); }
                let mut found = None;
                for p in 0..count {
                    let at = body + 4 + p * 4;
                    if u16_at(cblc, at)? == id {
                        found = Some(usize::from(u16_at(cblc, at + 2)?)..usize::from(u16_at(cblc, at + 6)?));
                        break;
                    }
                }
                found
            }
            5 => {
                let sz = usize32_at(cblc, body)?;
                index_metrics = Some(slice(cblc, body + 4, 8)?);
                let count = usize32_at(cblc, body + 12)?;
                if count > usize::from(u16::MAX) { return Err(over("CBLC glyph ids")); }
                let mut found = None;
                for s in 0..count {
                    if u16_at(cblc, body + 16 + s * 2)? == id { found = Some(sz * s..sz * (s + 1)); break; }
                }
                found
            }
            _ => return Err(unsup("CBLC index format")),
        };
        let Some(range) = range.filter(|r| r.end > r.start) else { return Ok(None) };
        let rec = slice(cbdt, img_data + range.start, range.end - range.start)?;
        let (metrics, png) = match img_fmt {
            17 => (&rec[..5], slice(rec, 9, u32_at(rec, 5)? as usize)?),
            18 => (&rec[..8], slice(rec, 12, u32_at(rec, 8)? as usize)?),
            19 => (index_metrics.ok_or_else(|| bad("CBDT format 19 metrics"))?, slice(rec, 4, u32_at(rec, 0)? as usize)?),
            _ => return Ok(None),
        };
        Ok(Some(decode_color_png(png, strike.pixels_per_em, i32::from(metrics[2] as i8), i32::from(metrics[3] as i8))?))
    }

    fn colr_layers(&self, glyph: GlyphId) -> Result<Option<Vec<ColorGlyphLayer>>, ToolkitError> {
        let (Some(colr), Some(cpal)) = (self.color.colr, self.color.cpal) else { return Ok(None) };
        let (colr, cpal) = (colr.data(&self.bytes)?, cpal.data(&self.bytes)?);
        slice(colr, 0, 14)?;
        slice(cpal, 0, 14)?;
        let (bases, base_off, layer_off, layer_count) = (usize::from(u16_at(colr, 2)?), usize32_at(colr, 4)?, usize32_at(colr, 8)?, usize::from(u16_at(colr, 12)?));
        let low = bsearch(bases, |m| Ok(u16_at(colr, base_off + m * 6)? < glyph.value()))?;
        let record = base_off + low * 6;
        if low == bases || u16_at(colr, record)? != glyph.value() { return Ok(None); }
        let (first, count) = (usize::from(u16_at(colr, record + 2)?), usize::from(u16_at(colr, record + 4)?));
        if count > MAX_COLOR_LAYERS || first + count > layer_count { return Err(bad("COLR layer range")); }
        let (entries, records, colors, palette) = (u16_at(cpal, 2)?, usize::from(u16_at(cpal, 6)?), usize32_at(cpal, 8)?, usize::from(u16_at(cpal, 12)?));
        let mut layers = Vec::with_capacity(count);
        for layer in first..first + count {
            let at = layer_off + layer * 4;
            let lg = GlyphId::new(u16_at(colr, at)?);
            self.check_glyph(lg)?;
            let idx = u16_at(colr, at + 2)?;
            let color = if idx == u16::MAX || idx >= entries {
                None
            } else {
                let slot = palette + usize::from(idx);
                if slot >= records { return Err(bad("CPAL color index")); }
                let bgra = slice(cpal, colors + slot * 4, 4)?;
                Some(crate::surface::RgbaPixel { red: bgra[2], green: bgra[1], blue: bgra[0], alpha: bgra[3] })
            };
            layers.push(ColorGlyphLayer { glyph: lg, color });
        }
        Ok(Some(layers))
    }
}

impl<'a> FontGlyphDefinitions<'a> {
    pub(crate) fn glyph_class(&self, glyph: GlyphId) -> Result<FontGlyphClass, ToolkitError> {
        self.font.check_glyph(glyph)?;
        let val = self.classes.as_ref().map(|c| c.lookup(glyph)).transpose()?.flatten().unwrap_or(0);
        FontGlyphClass::read(val)
    }

    pub(crate) fn ligature_carets(&self, glyph: GlyphId) -> Result<Option<FontLigatureCarets<'a>>, ToolkitError> {
        self.font.check_glyph(glyph)?;
        let Some(list) = &self.ligatures else { return Ok(None) };
        let Some(idx) = list.coverage.lookup(glyph)? else { return Ok(None) };
        let idx = usize::from(idx);
        if idx >= list.count { return Err(bad("GDEF ligature index")); }
        let off = usize::from(u16_at(list.data, 4 + idx * 2)?);
        if off == 0 { return Err(bad("GDEF ligature offset")); }
        let data = list.data.get(off..).ok_or_else(trunc)?;
        let count = usize::from(u16_at(data, 0)?);
        slice(data, 2, count * 2)?;
        Ok(Some(FontLigatureCarets { font: self.font, glyph, data, count }))
    }
}

impl FontLigatureCarets<'_> {
    pub fn get(&self, index: usize, ppem: Option<u16>) -> Result<Option<FontLigatureCaret>, ToolkitError> {
        if index >= self.count { return Ok(None); }
        let off = usize::from(u16_at(self.data, 2 + index * 2)?);
        if off == 0 { return Err(bad("GDEF caret offset")); }
        let data = self.data.get(off..).ok_or_else(trunc)?;
        let mut caret = FontLigatureCaret { design_units: 0.0, device_pixels: 0 };
        match u16_at(data, 0)? {
            1 => caret.design_units = f64::from(i16_at(data, 2)?),
            2 => caret.design_units = self.font.glyph_control_point(self.glyph, u16_at(data, 2)?)?.ok_or_else(|| bad("GDEF caret contour point"))?.x(),
            3 => {
                caret.design_units = f64::from(i16_at(data, 2)?);
                let d_off = usize::from(u16_at(data, 4)?);
                if d_off != 0 { caret.device_pixels = font_caret_device_delta(data.get(d_off..).ok_or_else(trunc)?, ppem)?; }
            }
            _ => return Err(unsup("GDEF caret format")),
        }
        Ok(Some(caret))
    }
}

fn font_caret_device_delta(data: &[u8], ppem: Option<u16>) -> Result<i16, ToolkitError> {
    slice(data, 0, 6)?;
    let fmt = u16_at(data, 4)?;
    if fmt == 0x8000 { return Ok(0); }
    let bits = match fmt { 1 => 2usize, 2 => 4, 3 => 8, _ => return Err(unsup("GDEF device delta format")) };
    let (first, last) = (u16_at(data, 0)?, u16_at(data, 2)?);
    if first > last { return Err(bad("GDEF device size range")); }
    let per_word = 16 / bits;
    let words = (usize::from(last) - usize::from(first) + 1).div_ceil(per_word);
    slice(data, 6, words * 2)?;
    let Some(ppem) = ppem.filter(|&p| p != 0 && p >= first && p <= last) else { return Ok(0) };
    let idx = usize::from(ppem - first);
    let word = u16_at(data, 6 + (idx / per_word) * 2)?;
    let raw = (word >> (16 - bits * (idx % per_word + 1))) & ((1u16 << bits) - 1);
    Ok(if raw & (1u16 << (bits - 1)) == 0 { raw as i16 } else { (i32::from(raw) - (1i32 << bits)) as i16 })
}
