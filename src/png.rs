//! Bounded PNG encoder (RGBA8 sRGB stored DEFLATE) and decoder (full PNG + Adam7 + zlib/iCCP).

use crate::color::{ProfiledColor, RgbProfile};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelDimensions;
use crate::icc::{IccProfile, MAX_ICC_PROFILE_BYTES};
use crate::surface::{RGBA_CHANNEL_COUNT, RgbaPixel};
use std::sync::Arc;

pub const MAX_PNG_BYTES: usize = 64 * 1024 * 1024;
const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const UNAPPLIED_PIXBUF: [[u8; 4]; 10] = [*b"sRGB", *b"iCCP", *b"cHRM", *b"gAMA", *b"cICP", *b"mDCV", *b"cLLI", *b"acTL", *b"fcTL", *b"fdAT"];
const CL_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
const CRC_TABLES: [[u32; 256]; 4] = {
    let mut t = [[0u32; 256]; 4];
    let mut i = 0;
    while i < 256 {
        let (mut v, mut b) = (i as u32, 0);
        while b < 8 { v = (v >> 1) ^ if v & 1 == 0 { 0 } else { 0xedb8_8320 }; b += 1; }
        t[0][i] = v;
        i += 1;
    }
    let mut k = 1;
    while k < 4 {
        let mut j = 0;
        while j < 256 {
            let prev = t[k - 1][j];
            t[k][j] = (prev >> 8) ^ t[0][(prev & 0xff) as usize];
            j += 1;
        }
        k += 1;
    }
    t
};

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, kind, msg) }
fn dec_err(msg: &'static str) -> ToolkitError { err(ErrorKind::InvalidArgument, msg) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PngEncodeOptions { pub max_bytes: usize }
impl Default for PngEncodeOptions { fn default() -> Self { Self { max_bytes: MAX_PNG_BYTES } } }

#[derive(Debug)]
pub struct EncodedPng { dimensions: PixelDimensions, bytes: Vec<u8> }
impl EncodedPng {
    pub const fn dimensions(&self) -> PixelDimensions { self.dimensions }
    pub fn bytes(&self) -> &[u8] { &self.bytes }
    pub fn into_bytes(self) -> Vec<u8> { self.bytes }
}

pub fn encode_png_rgba(
    dimensions: PixelDimensions, pixels: &[RgbaPixel], source_profile: RgbProfile, options: PngEncodeOptions,
) -> Result<EncodedPng, ToolkitError> {
    let ovf = || err(ErrorKind::Overflow, "png encode: size overflow");
    let expected = usize::try_from(dimensions.pixel_count()).map_err(|_| ovf())?;
    if pixels.len() != expected { return Err(err(ErrorKind::Render, "png encode: pixel count mismatch")); }
    if options.max_bytes == 0 || options.max_bytes > MAX_PNG_BYTES { return Err(err(ErrorKind::Overflow, "png encode: byte limit")); }
    let w = dimensions.width() as usize;
    let filtered = w.checked_mul(RGBA_CHANNEL_COUNT).and_then(|v| v.checked_add(1)).and_then(|v| v.checked_mul(dimensions.height() as usize)).ok_or_else(ovf)?;
    let deflate = filtered.div_ceil(65535).checked_mul(5).and_then(|v| v.checked_add(filtered)).ok_or_else(ovf)?;
    let zlib = deflate.checked_add(6).ok_or_else(ovf)?;
    let out_bytes = (8 + 4 * 12 + 13 + 1usize).checked_add(zlib).ok_or_else(ovf)?;
    if out_bytes > options.max_bytes { return Err(err(ErrorKind::Overflow, "png encode: byte limit")); }
    let mut bytes = Vec::with_capacity(out_bytes);
    bytes.extend_from_slice(&PNG_SIG);
    let mut hdr = [0u8; 13];
    hdr[..4].copy_from_slice(&dimensions.width().to_be_bytes());
    hdr[4..8].copy_from_slice(&dimensions.height().to_be_bytes());
    hdr[8..].copy_from_slice(&[8, 6, 0, 0, 0]);
    append_chunk(&mut bytes, *b"IHDR", &hdr);
    append_chunk(&mut bytes, *b"sRGB", &[1]);
    bytes.extend_from_slice(&(zlib as u32).to_be_bytes());
    let crc_start = bytes.len();
    bytes.extend_from_slice(b"IDAT\x78\x01");
    let row_bytes = 1 + w * RGBA_CHANNEL_COUNT;
    let mut row_buf = vec![0u8; row_bytes];
    let mut row_idx = 0usize;
    let mut row_pos = row_bytes;
    let (mut lo, mut hi, mut rem) = (1u32, 0u32, filtered);
    while rem != 0 {
        let len = rem.min(65535) as u16;
        bytes.push(u8::from(rem == usize::from(len)));
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes.extend_from_slice(&(!len).to_le_bytes());
        let block_start = bytes.len();
        let mut need = usize::from(len);
        while need != 0 {
            if row_pos == row_bytes {
                let row = &pixels[row_idx * w..(row_idx + 1) * w];
                row_buf[0] = 0;
                if source_profile == RgbProfile::Srgb {
                    for (dst, &p) in row_buf[1..].chunks_exact_mut(4).zip(row.iter()) {
                        dst[0] = p.red;
                        dst[1] = p.green;
                        dst[2] = p.blue;
                        dst[3] = p.alpha;
                    }
                } else {
                    for (dst, &p) in row_buf[1..].chunks_exact_mut(4).zip(row.iter()) {
                        let o = ProfiledColor::from_pixel(p, source_profile)
                            .convert(RgbProfile::Srgb)
                            .color
                            .to_pixel();
                        dst[0] = o.red;
                        dst[1] = o.green;
                        dst[2] = o.blue;
                        dst[3] = o.alpha;
                    }
                }
                row_idx += 1;
                row_pos = 0;
            }
            let take = need.min(row_bytes - row_pos);
            bytes.extend_from_slice(&row_buf[row_pos..row_pos + take]);
            row_pos += take;
            need -= take;
        }
        adler32_update(&mut lo, &mut hi, &bytes[block_start..]);
        rem -= usize::from(len);
    }
    bytes.extend_from_slice(&((hi << 16) | lo).to_be_bytes());
    let c = crc32(&bytes[crc_start..]);
    bytes.extend_from_slice(&c.to_be_bytes());
    append_chunk(&mut bytes, *b"IEND", &[]);
    Ok(EncodedPng { dimensions, bytes })
}

pub(crate) type PngDecodeError = ToolkitError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PngDecodeOptions {
    pub max_bytes: usize,
    pub max_decoded_bytes: usize,
    pub unmarked_profile: Option<RgbProfile>,
    pub ignore_color_metadata: bool,
}

impl Default for PngDecodeOptions {
    fn default() -> Self { Self { max_bytes: MAX_PNG_BYTES, max_decoded_bytes: MAX_PNG_BYTES, unmarked_profile: None, ignore_color_metadata: false } }
}

impl PngDecodeOptions {
    pub fn pixbuf() -> Self { Self { unmarked_profile: Some(RgbProfile::Srgb), ignore_color_metadata: true, ..Self::default() } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Layout { Gray, GrayAlpha, Rgb, Rgba, Indexed }

impl Layout {
    fn from_color(v: u8) -> Result<Self, PngDecodeError> {
        match v { 0 => Ok(Self::Gray), 4 => Ok(Self::GrayAlpha), 2 => Ok(Self::Rgb), 6 => Ok(Self::Rgba), 3 => Ok(Self::Indexed), _ => Err(err(ErrorKind::Unsupported, "png decode: unsupported format")) }
    }
    const fn channels(self) -> usize { match self { Self::Gray | Self::Indexed => 1, Self::GrayAlpha => 2, Self::Rgb => 3, Self::Rgba => 4 } }
}

#[derive(Clone, Copy)]
struct Encoding { layout: Layout, depth: u8 }

impl Encoding {
    fn new(layout: Layout, depth: u8) -> Result<Self, PngDecodeError> {
        let ok = match layout {
            Layout::Gray => matches!(depth, 1 | 2 | 4 | 8 | 16),
            Layout::Indexed => matches!(depth, 1 | 2 | 4 | 8),
            _ => matches!(depth, 8 | 16),
        };
        if !ok { return Err(err(ErrorKind::Unsupported, "png decode: unsupported format")); }
        Ok(Self { layout, depth })
    }
    fn row_bytes(self, w: usize) -> Result<usize, PngDecodeError> {
        w.checked_mul(self.layout.channels()).and_then(|v| v.checked_mul(usize::from(self.depth)))
            .and_then(|b| b.div_ceil(8).checked_add(1)).ok_or_else(|| err(ErrorKind::Overflow, "png decode: size overflow"))
    }
    fn stride(self) -> usize { (self.layout.channels() * usize::from(self.depth)).div_ceil(8) }
    fn max_val(self) -> u16 { if self.depth == 16 { u16::MAX } else { (1u16 << self.depth) - 1 } }
    fn sample(self, row: &[u8], i: usize) -> u16 {
        match self.depth {
            16 => u16::from_be_bytes([row[i * 2], row[i * 2 + 1]]),
            8 => u16::from(row[i]),
            d => { let pos = i * usize::from(d); u16::from(row[pos / 8] >> (8 - usize::from(d) - pos % 8)) & self.max_val() }
        }
    }
    fn pixel(self, row: &[u8], i: usize, pal: &Palette, trns: Option<Trns>, icc: Option<&IccProfile>) -> Result<RgbaPixel, PngDecodeError> {
        let off = i * self.layout.channels();
        let f = self.sample(row, off);
        if self.layout == Layout::Indexed { return palette_pixel(pal.pixel(usize::from(f))?, icc); }
        let m = self.max_val();
        let raw = match self.layout {
            Layout::Gray => [f, f, f, m],
            Layout::GrayAlpha => [f, f, f, self.sample(row, off + 1)],
            Layout::Rgb => [f, self.sample(row, off + 1), self.sample(row, off + 2), m],
            Layout::Rgba => [f, self.sample(row, off + 1), self.sample(row, off + 2), self.sample(row, off + 3)],
            Layout::Indexed => unreachable!(),
        };
        let is_trns = match trns {
            Some(Trns::Gray(v)) => f == v,
            Some(Trns::Rgb(r, g, b)) => raw[..3] == [r, g, b],
            None => false,
        };
        if let Some(icc) = icc {
            let mf = f64::from(m);
            return icc_pixel(icc, [raw[0], raw[1], raw[2]].map(|s| f64::from(s) / mf), if is_trns { 0.0 } else { f64::from(raw[3]) / mf });
        }
        let mu = u32::from(m);
        let sc = |v: u16| ((u32::from(v) * 255 + mu / 2) / mu) as u8;
        Ok(RgbaPixel::new(sc(raw[0]), sc(raw[1]), sc(raw[2]), if is_trns { 0 } else { sc(raw[3]) }))
    }
}

fn icc_pixel(p: &IccProfile, ch: [f64; 3], a: f64) -> Result<RgbaPixel, PngDecodeError> {
    Ok(p.to_color(ch, a, RgbProfile::Srgb).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("png decode: icc: {:?}", Arc::new(e))))?.color.to_pixel())
}

fn palette_pixel(px: RgbaPixel, icc: Option<&IccProfile>) -> Result<RgbaPixel, PngDecodeError> {
    match icc {
        Some(p) => icc_pixel(p, [px.red, px.green, px.blue].map(|v| f64::from(v) / 255.0), f64::from(px.alpha) / 255.0),
        None => Ok(px),
    }
}

#[derive(Debug)]
struct Palette { colors: [RgbaPixel; 256], len: usize, trns_set: bool }
impl Palette {
    fn new() -> Self { Self { colors: [RgbaPixel::BLACK; 256], len: 0, trns_set: false } }
    fn pixel(&self, i: usize) -> Result<RgbaPixel, PngDecodeError> { self.colors[..self.len].get(i).copied().ok_or_else(|| dec_err("png decode: invalid palette index")) }
}

#[derive(Clone, Copy)]
enum Trns { Gray(u16), Rgb(u16, u16, u16) }

const FULL_PASS: [[usize; 4]; 1] = [[0, 0, 1, 1]];
const ADAM7: [[usize; 4]; 7] = [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]];

#[derive(Debug)]
pub struct DecodedPng {
    dimensions: PixelDimensions,
    profile: RgbProfile,
    pixels: Vec<RgbaPixel>,
    palette: Palette,
    icc: Option<PngEmbeddedIcc>,
}

impl DecodedPng {
    pub const fn dimensions(&self) -> PixelDimensions { self.dimensions }
    pub const fn profile(&self) -> RgbProfile { self.profile }
    pub fn embedded_icc(&self) -> Option<&PngEmbeddedIcc> { self.icc.as_ref() }
    pub fn pixels(&self) -> &[RgbaPixel] { &self.pixels }
    pub fn palette(&self) -> Option<&[RgbaPixel]> { (self.palette.len != 0).then(|| &self.palette.colors[..self.palette.len]) }
    pub fn into_pixels(self) -> Vec<RgbaPixel> { self.pixels }
}

#[derive(Debug)]
pub struct PngEmbeddedIcc { name: Vec<u8>, profile: Arc<IccProfile> }
impl PngEmbeddedIcc {
    pub fn name(&self) -> &[u8] { &self.name }
    pub fn profile(&self) -> &Arc<IccProfile> { &self.profile }
}

pub fn decode_png_rgba(input: &[u8], opts: PngDecodeOptions) -> Result<DecodedPng, PngDecodeError> {
    if opts.max_bytes == 0 || opts.max_bytes > MAX_PNG_BYTES || input.len() > opts.max_bytes
        || opts.max_decoded_bytes == 0 || opts.max_decoded_bytes > MAX_PNG_BYTES
    {
        return Err(err(ErrorKind::Overflow, "png decode: byte limit"));
    }
    let mut desc = describe_png(input, opts.ignore_color_metadata)?;
    let icc = desc.icc.map(|(name, comp)| decode_icc_chunk(name, comp, opts.max_decoded_bytes)).transpose()?;
    let parsed_icc = icc.as_ref().map(|c| c.profile.as_ref());
    let profile = if icc.is_some() || desc.intent.is_some() { RgbProfile::Srgb }
        else { opts.unmarked_profile.ok_or_else(|| err(ErrorKind::NotFound, "png decode: missing profile"))? };
    let ovf = || err(ErrorKind::Overflow, "png decode: size overflow");
    let patterns: &[[usize; 4]] = if desc.interlaced { &ADAM7 } else { &FULL_PASS };
    let (mut passes, mut filtered_bytes, mut covered) = (Vec::new(), 0usize, 0usize);
    for &[xs, ys, xst, yst] in patterns {
        let w = (desc.dims.width() as usize).saturating_sub(xs).div_ceil(xst);
        let h = (desc.dims.height() as usize).saturating_sub(ys).div_ceil(yst);
        if w == 0 || h == 0 { continue; }
        let rb = desc.enc.row_bytes(w)?;
        let nb = rb.checked_mul(h).ok_or_else(ovf)?;
        passes.push(([xs, ys, xst, yst], w, rb, filtered_bytes, nb));
        filtered_bytes = filtered_bytes.checked_add(nb).ok_or_else(ovf)?;
        covered = w.checked_mul(h).and_then(|v| v.checked_add(covered)).ok_or_else(ovf)?;
    }
    let px_count = usize::try_from(desc.dims.pixel_count()).map_err(|_| ovf())?;
    if covered != px_count { return Err(err(ErrorKind::InvalidGeometry, "png decode: invalid dimensions")); }
    let px_bytes = px_count.checked_mul(std::mem::size_of::<RgbaPixel>()).ok_or_else(ovf)?;
    if filtered_bytes > opts.max_decoded_bytes || px_bytes > opts.max_decoded_bytes {
        return Err(err(ErrorKind::Overflow, "png decode: byte limit"));
    }
    let (mut filtered, mut pixels) = (Vec::new(), Vec::new());
    filtered.try_reserve_exact(filtered_bytes).map_err(|_| err(ErrorKind::InvalidGeometry, "png decode: allocation failed"))?;
    pixels.try_reserve_exact(px_count).map_err(|_| err(ErrorKind::InvalidGeometry, "png decode: allocation failed"))?;
    pixels.resize(px_count, RgbaPixel::TRANSPARENT);
    let mut src = IdatBytes { chunks: desc.idat, payload: &[] };
    decode_zlib(&mut src, &mut filtered, Some(filtered_bytes), opts.max_decoded_bytes)?;
    let img_w = desc.dims.width() as usize;
    let fast_rgba8 = !desc.interlaced
        && desc.enc.layout == Layout::Rgba
        && desc.enc.depth == 8
        && parsed_icc.is_none()
        && desc.trns.is_none();
    for ([xs, ys, xst, yst], w, rb, off, nb) in passes {
        let rows = &mut filtered[off..off + nb];
        reconstruct_rows(rows, rb, desc.enc.stride())?;
        if fast_rgba8 {
            for (ri, row) in rows.chunks_exact(rb).enumerate() {
                let dst = &mut pixels[ri * img_w..(ri + 1) * img_w];
                for (px, rgba) in dst.iter_mut().zip(row[1..].chunks_exact(4)) {
                    *px = RgbaPixel::new(rgba[0], rgba[1], rgba[2], rgba[3]);
                }
            }
        } else {
            for (ri, row) in rows.chunks_exact(rb).enumerate() {
                let y = ys + ri * yst;
                for col in 0..w {
                    *pixels.get_mut(y * img_w + xs + col * xst).ok_or_else(|| err(ErrorKind::InvalidGeometry, "png decode: invalid dimensions"))? =
                        desc.enc.pixel(&row[1..], col, &desc.pal, desc.trns, parsed_icc)?;
                }
            }
        }
    }
    if parsed_icc.is_some() {
        for p in &mut desc.pal.colors[..desc.pal.len] { *p = palette_pixel(*p, parsed_icc)?; }
    }
    Ok(DecodedPng { dimensions: desc.dims, profile, pixels, palette: desc.pal, icc })
}

fn parse_icc_chunk(data: &[u8]) -> Result<(&[u8], &[u8]), PngDecodeError> {
    let end = data.iter().position(|&b| b == 0).ok_or_else(|| dec_err("png decode: invalid chunk"))?;
    let name = &data[..end];
    if name.is_empty() || name.len() > 79 || name[0] == b' ' || name[name.len() - 1] == b' '
        || name.windows(2).any(|p| p == b"  ") || name.iter().any(|&b| !((b' '..=0x7e).contains(&b) || b >= 0xa1))
    {
        return Err(dec_err("png decode: invalid chunk"));
    }
    let comp = data.get(end + 1..).ok_or_else(|| dec_err("png decode: truncated"))?;
    if comp.first().copied() != Some(0) { return Err(err(ErrorKind::Unsupported, "png decode: unsupported compression")); }
    if comp.len() < 2 { return Err(dec_err("png decode: truncated")); }
    Ok((name, &comp[1..]))
}

fn decode_icc_chunk(name: &[u8], comp: &[u8], max_bytes: usize) -> Result<PngEmbeddedIcc, PngDecodeError> {
    let mut dec = Vec::new();
    let mut src = comp.iter().copied();
    if decode_zlib(&mut src, &mut dec, None, max_bytes.min(MAX_ICC_PROFILE_BYTES))? != 0 {
        return Err(dec_err("png decode: invalid zlib"));
    }
    let profile = IccProfile::parse(&dec).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("png decode: icc: {:?}", Arc::new(e))))?;
    let intent = big_u32(&dec[64..68]);
    if intent != 1 { return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Unsupported, format!("png decode: unsupported icc intent: {intent:?}"))); }
    Ok(PngEmbeddedIcc { name: name.to_vec(), profile: Arc::new(profile) })
}

struct Desc<'a> {
    dims: PixelDimensions, interlaced: bool, enc: Encoding, trns: Option<Trns>,
    pal: Palette, intent: Option<u8>, idat: &'a [u8], icc: Option<(&'a [u8], &'a [u8])>,
}

fn describe_png(input: &[u8], ignore_meta: bool) -> Result<Desc<'_>, PngDecodeError> {
    if !input.starts_with(&PNG_SIG) { return Err(dec_err("png decode: invalid signature")); }
    let (mut cur, mut dims, mut interlaced, mut enc) = (8usize, None, false, Encoding { layout: Layout::Rgba, depth: 8 });
    let (mut trns, mut pal, mut intent, mut icc) = (None, Palette::new(), None, None);
    let (mut idat_s, mut idat_e, mut idat_closed) = (None, 8usize, false);
    let ovf = || err(ErrorKind::Overflow, "png decode: size overflow");
    while cur < input.len() {
        let pe = cur.checked_add(8).ok_or_else(ovf)?;
        let pfx = input.get(cur..pe).ok_or_else(|| dec_err("png decode: truncated"))?;
        let len = big_u32(&pfx[..4]) as usize;
        let de = pe.checked_add(len).ok_or_else(ovf)?;
        let ce = de.checked_add(4).ok_or_else(ovf)?;
        let chunk = input.get(cur..ce).ok_or_else(|| dec_err("png decode: truncated"))?;
        let kind: [u8; 4] = pfx[4..8].try_into().unwrap();
        if !kind.iter().all(u8::is_ascii_alphabetic) { return Err(dec_err("png decode: invalid chunk")); }
        let data = &input[pe..de];
        if crc32(&chunk[4..chunk.len() - 4]) != big_u32(&chunk[chunk.len() - 4..]) { return Err(dec_err("png decode: invalid checksum")); }
        if dims.is_none() && kind != *b"IHDR" { return Err(dec_err("png decode: invalid order")); }
        if idat_s.is_some() && kind != *b"IDAT" { idat_closed = true; }
        if ignore_meta && UNAPPLIED_PIXBUF.contains(&kind) { cur = ce; continue; }
        match &kind {
            b"IHDR" => {
                if dims.is_some() || data.len() != 13 { return Err(dec_err("png decode: invalid order")); }
                if data[10..12] != [0, 0] || data[12] > 1 { return Err(err(ErrorKind::Unsupported, "png decode: unsupported format")); }
                interlaced = data[12] == 1;
                enc = Encoding::new(Layout::from_color(data[9])?, data[8])?;
                dims = Some(PixelDimensions::new(big_u32(&data[..4]), big_u32(&data[4..8])).map_err(|_| err(ErrorKind::InvalidGeometry, "png decode: invalid dimensions"))?);
            }
            b"sRGB" => {
                if icc.is_some() { return Err(err(ErrorKind::Io, "png decode: conflicting profiles")); }
                if intent.is_some() || idat_s.is_some() || pal.len != 0 || data.len() != 1 || data[0] > 3 { return Err(dec_err("png decode: invalid order")); }
                intent = Some(data[0]);
            }
            b"iCCP" => {
                if icc.is_some() || intent.is_some() { return Err(err(ErrorKind::Io, "png decode: conflicting profiles")); }
                if idat_s.is_some() || pal.len != 0 { return Err(dec_err("png decode: invalid order")); }
                if !matches!(enc.layout, Layout::Rgb | Layout::Rgba | Layout::Indexed) { return Err(err(ErrorKind::Unsupported, "png decode: unsupported profile")); }
                icc = Some(parse_icc_chunk(data)?);
            }
            b"PLTE" => {
                if pal.len != 0 || idat_s.is_some() || trns.is_some() || pal.trns_set
                    || !matches!(enc.layout, Layout::Rgb | Layout::Rgba | Layout::Indexed)
                    || data.is_empty() || data.len() % 3 != 0 || data.len() / 3 > 256
                { return Err(dec_err("png decode: invalid chunk")); }
                let cnt = data.len() / 3;
                if enc.layout == Layout::Indexed && cnt > (1usize << enc.depth) { return Err(dec_err("png decode: invalid chunk")); }
                for (i, s) in data.chunks_exact(3).enumerate() { pal.colors[i] = RgbaPixel::new(s[0], s[1], s[2], 255); }
                pal.len = cnt;
            }
            b"tRNS" => {
                if trns.is_some() || pal.trns_set || idat_s.is_some() { return Err(dec_err("png decode: invalid order")); }
                if enc.layout == Layout::Indexed {
                    if pal.len == 0 || data.len() > pal.len { return Err(dec_err("png decode: invalid chunk")); }
                    for (i, &a) in data.iter().enumerate() { pal.colors[i].alpha = a; }
                    pal.trns_set = true;
                } else {
                    let ch = match enc.layout { Layout::Gray => 1, Layout::Rgb => 3, _ => return Err(dec_err("png decode: invalid chunk")) };
                    if data.len() != ch * 2 { return Err(dec_err("png decode: invalid chunk")); }
                    let mut v = [0u16; 3];
                    for (i, s) in data.chunks_exact(2).enumerate() { v[i] = u16::from_be_bytes([s[0], s[1]]) & enc.max_val(); }
                    trns = Some(if ch == 1 { Trns::Gray(v[0]) } else { Trns::Rgb(v[0], v[1], v[2]) });
                }
            }
            b"IDAT" => {
                if idat_closed || (enc.layout == Layout::Indexed && pal.len == 0) { return Err(dec_err("png decode: invalid order")); }
                idat_s.get_or_insert(cur);
                idat_e = ce;
            }
            b"IEND" => {
                if !data.is_empty() || ce != input.len() { return Err(dec_err("png decode: invalid order")); }
                let s = idat_s.ok_or_else(|| dec_err("png decode: invalid order"))?;
                return Ok(Desc { dims: dims.ok_or_else(|| dec_err("png decode: invalid order"))?, enc, interlaced, trns, pal, intent, idat: &input[s..idat_e], icc });
            }
            b"cHRM" | b"gAMA" | b"cICP" | b"mDCV" | b"cLLI" => return Err(err(ErrorKind::Unsupported, "png decode: unsupported profile")),
            b"acTL" | b"fcTL" | b"fdAT" => return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Unsupported, format!("png decode: unsupported chunk: {kind:?}"))),
            _ if kind[0].is_ascii_uppercase() => return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Unsupported, format!("png decode: unsupported chunk: {kind:?}"))),
            _ => {}
        }
        cur = ce;
    }
    Err(dec_err("png decode: truncated"))
}

trait ByteSource: Iterator<Item = u8> {
    fn read_exact_into(&mut self, mut len: usize, out: &mut Vec<u8>) -> Result<(), PngDecodeError> {
        while len != 0 {
            out.push(self.next().ok_or_else(|| dec_err("png decode: truncated"))?);
            len -= 1;
        }
        Ok(())
    }
}

struct IdatBytes<'a> { chunks: &'a [u8], payload: &'a [u8] }
impl Iterator for IdatBytes<'_> {
    type Item = u8;
    fn next(&mut self) -> Option<u8> {
        while self.payload.is_empty() {
            let len = big_u32(self.chunks.get(..4)?) as usize;
            let end = 8usize.checked_add(len)?;
            self.payload = self.chunks.get(8..end)?;
            self.chunks = self.chunks.get(end.checked_add(4)?..)?;
        }
        let (&f, r) = self.payload.split_first()?;
        self.payload = r;
        Some(f)
    }
}
impl ByteSource for IdatBytes<'_> {
    fn read_exact_into(&mut self, mut len: usize, out: &mut Vec<u8>) -> Result<(), PngDecodeError> {
        while len != 0 {
            while self.payload.is_empty() {
                let chunk_len = big_u32(self.chunks.get(..4).ok_or_else(|| dec_err("png decode: truncated"))?) as usize;
                let end = 8usize.checked_add(chunk_len).ok_or_else(|| dec_err("png decode: truncated"))?;
                self.payload = self.chunks.get(8..end).ok_or_else(|| dec_err("png decode: truncated"))?;
                let next_off = end.checked_add(4).ok_or_else(|| dec_err("png decode: truncated"))?;
                self.chunks = self.chunks.get(next_off..).ok_or_else(|| dec_err("png decode: truncated"))?;
            }
            let take = len.min(self.payload.len());
            out.extend_from_slice(&self.payload[..take]);
            self.payload = &self.payload[take..];
            len -= take;
        }
        Ok(())
    }
}
impl ByteSource for std::iter::Copied<std::slice::Iter<'_, u8>> {}

struct Bits<'s, S: Iterator<Item = u8>> { src: &'s mut S, pend: u8, rem: u8 }
impl<S: Iterator<Item = u8>> Bits<'_, S> {
    fn read(&mut self, n: u8) -> Result<u16, PngDecodeError> {
        let mut v = 0u16;
        for sh in 0..n {
            if self.rem == 0 { self.pend = next_byte(self.src)?; self.rem = 8; }
            v |= u16::from(self.pend & 1) << sh;
            self.pend >>= 1;
            self.rem -= 1;
        }
        Ok(v)
    }
    fn align(&mut self) { self.pend = 0; self.rem = 0; }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Alpha { CodeLen, LitLen, Dist }

struct Huff { counts: [u16; 16], first: [u32; 16], offsets: [usize; 16], syms: [u16; 288], max_bits: u8 }

impl Huff {
    fn new(lens: &[u8], alpha: Alpha) -> Result<Self, PngDecodeError> {
        let bad = || dec_err("png decode: invalid huffman");
        let mut r = Self { counts: [0; 16], first: [0; 16], offsets: [0; 16], syms: [0; 288], max_bits: 0 };
        if lens.len() > 288 { return Err(bad()); }
        let lim = if alpha == Alpha::CodeLen { 7 } else { 15 };
        let mut occ = 0;
        for &l in lens {
            if l > lim { return Err(bad()); }
            if l != 0 { r.counts[usize::from(l)] += 1; r.max_bits = r.max_bits.max(l); occ += 1; }
        }
        if occ == 0 { return if alpha == Alpha::Dist { Ok(r) } else { Err(bad()) }; }
        let mut rem = 1i32;
        for w in 1..16 {
            rem = (rem << 1) - i32::from(r.counts[w]);
            if rem < 0 { return Err(bad()); }
            r.first[w] = (r.first[w - 1] + u32::from(r.counts[w - 1])) << 1;
            r.offsets[w] = r.offsets[w - 1] + usize::from(r.counts[w - 1]);
        }
        if rem != 0 && (alpha == Alpha::CodeLen || occ != 1 || r.counts[1] != 1) { return Err(bad()); }
        let mut next = r.offsets;
        for (sym, &l) in lens.iter().enumerate() {
            if l != 0 { let w = usize::from(l); r.syms[next[w]] = sym as u16; next[w] += 1; }
        }
        Ok(r)
    }

    fn decode<S: Iterator<Item = u8>>(&self, bits: &mut Bits<'_, S>) -> Result<u16, PngDecodeError> {
        let mut code = 0u32;
        for w in 1..=usize::from(self.max_bits) {
            code = (code << 1) | u32::from(bits.read(1)?);
            if let Some(off) = code.checked_sub(self.first[w]) && off < u32::from(self.counts[w]) {
                return Ok(self.syms[self.offsets[w] + off as usize]);
            }
        }
        Err(dec_err("png decode: invalid huffman"))
    }
}

struct Sink<'a> { bytes: &'a mut Vec<u8>, expected: Option<usize>, limit: usize, window: usize, lo: u32, hi: u32 }
impl Sink<'_> {
    fn reserve(&self, n: usize) -> Result<(), PngDecodeError> {
        let end = self.bytes.len().checked_add(n).ok_or_else(|| err(ErrorKind::Overflow, "png decode: size overflow"))?;
        if self.expected.is_some_and(|e| end > e) { return Err(dec_err("png decode: invalid zlib")); }
        if end > self.limit { return Err(err(ErrorKind::Overflow, "png decode: byte limit")); }
        Ok(())
    }
    fn push(&mut self, v: u8) -> Result<(), PngDecodeError> {
        self.reserve(1)?;
        self.bytes.push(v);
        self.lo = (self.lo + u32::from(v)) % 65_521;
        self.hi = (self.hi + self.lo) % 65_521;
        Ok(())
    }
    fn copy(&mut self, len: usize, dist: usize) -> Result<(), PngDecodeError> {
        if dist == 0 || dist > self.bytes.len() || dist > self.window { return Err(dec_err("png decode: invalid back reference")); }
        self.reserve(len)?;
        for _ in 0..len { let v = self.bytes[self.bytes.len() - dist]; self.push(v)?; }
        Ok(())
    }
}

fn decode_zlib<S: ByteSource>(src: &mut S, out: &mut Vec<u8>, expected: Option<usize>, limit: usize) -> Result<usize, PngDecodeError> {
    let (cmf, flg) = (next_byte(src)?, next_byte(src)?);
    if cmf & 0x0f != 8 || (cmf >> 4) > 7 || u16::from_be_bytes([cmf, flg]) % 31 != 0 || flg & 0x20 != 0 {
        return Err(dec_err("png decode: invalid zlib"));
    }
    let mut bits = Bits { src, pend: 0, rem: 0 };
    let mut sink = Sink { bytes: out, expected, limit, window: 1usize << (u32::from(cmf >> 4) + 8), lo: 1, hi: 0 };
    let mut fixed = None;
    loop {
        let last = bits.read(1)? != 0;
        match bits.read(2)? {
            0 => {
                bits.align();
                let (len, nlen) = (bits.read(16)?, bits.read(16)?);
                if nlen != !len { return Err(dec_err("png decode: invalid zlib")); }
                let count = usize::from(len);
                sink.reserve(count)?;
                let start = sink.bytes.len();
                bits.src.read_exact_into(count, sink.bytes)?;
                adler32_update(&mut sink.lo, &mut sink.hi, &sink.bytes[start..]);
            }
            1 => {
                let (lit, dst) = fixed_tables(&mut fixed)?;
                decode_huff_block(&mut bits, &mut sink, lit, dst)?;
            }
            2 => {
                let (lit, dst) = dynamic_tables(&mut bits)?;
                decode_huff_block(&mut bits, &mut sink, &lit, &dst)?;
            }
            _ => return Err(err(ErrorKind::Unsupported, "png decode: unsupported compression")),
        }
        if last { break; }
    }
    bits.align();
    let adler = u32::from_be_bytes([bits.read(8)? as u8, bits.read(8)? as u8, bits.read(8)? as u8, bits.read(8)? as u8]);
    if adler != ((sink.hi << 16) | sink.lo) { return Err(dec_err("png decode: invalid checksum")); }
    if expected.is_some_and(|e| sink.bytes.len() != e) { return Err(dec_err("png decode: invalid zlib")); }
    Ok((&mut *bits.src).count())
}

fn fixed_tables(cache: &mut Option<(Huff, Huff)>) -> Result<&(Huff, Huff), PngDecodeError> {
    if cache.is_none() {
        let mut l = [8u8; 288];
        l[144..256].fill(9);
        l[256..280].fill(7);
        *cache = Some((Huff::new(&l, Alpha::LitLen)?, Huff::new(&[5; 32], Alpha::Dist)?));
    }
    cache.as_ref().ok_or_else(|| dec_err("png decode: invalid huffman"))
}

fn dynamic_tables<S: Iterator<Item = u8>>(bits: &mut Bits<'_, S>) -> Result<(Huff, Huff), PngDecodeError> {
    let bad = || dec_err("png decode: invalid huffman");
    let (hlit, hdist, hclen) = (usize::from(bits.read(5)?) + 257, usize::from(bits.read(5)?) + 1, usize::from(bits.read(4)?) + 4);
    if hlit > 286 { return Err(bad()); }
    let mut cl = [0u8; 19];
    for &s in &CL_ORDER[..hclen] { cl[s] = bits.read(3)? as u8; }
    let ct = Huff::new(&cl, Alpha::CodeLen)?;
    let (mut lens, total, mut cur) = ([0u8; 320], hlit + hdist, 0);
    while cur < total {
        let (val, rep) = match ct.decode(bits)? {
            v if v <= 15 => (v as u8, 1),
            16 => { if cur == 0 { return Err(bad()); } (lens[cur - 1], usize::from(bits.read(2)?) + 3) }
            17 => (0, usize::from(bits.read(3)?) + 3),
            18 => (0, usize::from(bits.read(7)?) + 11),
            _ => return Err(bad()),
        };
        if rep > total - cur { return Err(bad()); }
        lens[cur..cur + rep].fill(val);
        cur += rep;
    }
    if lens[256] == 0 { return Err(bad()); }
    Ok((Huff::new(&lens[..hlit], Alpha::LitLen)?, Huff::new(&lens[hlit..total], Alpha::Dist)?))
}

fn decode_huff_block<S: Iterator<Item = u8>>(bits: &mut Bits<'_, S>, sink: &mut Sink<'_>, lits: &Huff, dists: &Huff) -> Result<(), PngDecodeError> {
    loop {
        let sym = usize::from(lits.decode(bits)?);
        if sym < 256 { sink.push(sym as u8)?; }
        else if sym == 256 { return Ok(()); }
        else {
            let li = sym - 257;
            let lb = *LEN_BASE.get(li).ok_or_else(|| dec_err("png decode: invalid huffman"))?;
            let len = usize::from(lb) + usize::from(bits.read(LEN_EXTRA[li])?);
            let di = usize::from(dists.decode(bits)?);
            let db = *DIST_BASE.get(di).ok_or_else(|| dec_err("png decode: invalid back reference"))?;
            let dist = usize::from(db) + usize::from(bits.read(DIST_EXTRA[di])?);
            sink.copy(len, dist)?;
        }
    }
}

fn next_byte<S: Iterator<Item = u8>>(s: &mut S) -> Result<u8, PngDecodeError> { s.next().ok_or_else(|| dec_err("png decode: truncated")) }
fn big_u32(b: &[u8]) -> u32 { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) }

fn reconstruct_rows(bytes: &mut [u8], rb: usize, ch: usize) -> Result<(), PngDecodeError> {
    for row in 0..bytes.len() / rb {
        let s = row * rb;
        let f = bytes[s];
        if f == 0 { continue; }
        if f > 4 { return Err(dec_err("png decode: invalid filter")); }
        for o in 1..rb {
            let i = s + o;
            let a = if o > ch { bytes[i - ch] } else { 0 };
            let b = if row > 0 { bytes[i - rb] } else { 0 };
            let c = if row > 0 && o > ch { bytes[i - rb - ch] } else { 0 };
            let pred = match f {
                1 => a, 2 => b, 3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => {
                    let p = i16::from(a) + i16::from(b) - i16::from(c);
                    let (da, db, dc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
                    if da <= db && da <= dc { a } else if db <= dc { b } else { c }
                }
                _ => 0,
            };
            bytes[i] = bytes[i].wrapping_add(pred);
        }
    }
    Ok(())
}

fn adler32_update(lo: &mut u32, hi: &mut u32, data: &[u8]) {
    let mut s1 = *lo;
    let mut s2 = *hi;
    for chunk in data.chunks(5552) {
        for &b in chunk {
            s1 += u32::from(b);
            s2 += s1;
        }
        s1 %= 65_521;
        s2 %= 65_521;
    }
    *lo = s1;
    *hi = s2;
}

fn append_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let s = out.len();
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&out[s..]).to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    let mut chunks = bytes.chunks_exact(4);
    for c in &mut chunks {
        let word = crc ^ u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        crc = CRC_TABLES[3][(word & 0xff) as usize]
            ^ CRC_TABLES[2][((word >> 8) & 0xff) as usize]
            ^ CRC_TABLES[1][((word >> 16) & 0xff) as usize]
            ^ CRC_TABLES[0][(word >> 24) as usize];
    }
    for &b in chunks.remainder() {
        crc = CRC_TABLES[0][((crc ^ u32::from(b)) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}
