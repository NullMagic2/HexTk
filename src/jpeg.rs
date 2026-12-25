//! Sequential & progressive Huffman JPEG decoder and baseline JFIF 4:2:0 JPEG encoder.

use crate::color::RgbProfile;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelDimensions;
use crate::image::{ImagePixelChannels, ImagePixels};
use crate::surface::{CpuSurface, MAX_SURFACE_PIXELS, RGBA_CHANNEL_COUNT, RgbaPixel};

pub(crate) const MAX_JPEG_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const JPEG_DEFAULT_QUALITY: u8 = 75;
pub(crate) const JPEG_MAX_QUALITY: u8 = 100;

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
const LUMA_QUANT: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const CHROMA_QUANT: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];
const DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_SYMS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_LUMA_SYMS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
];
const AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHROMA_SYMS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
];

type QuantTable = [u16; 64];

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, kind, msg) }
fn unsup(what: &str) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::Unsupported, format!("jpeg decode: unsupported: {what}")) }

pub(crate) fn is_jpeg(input: &[u8]) -> bool { input.starts_with(&[0xff, 0xd8]) }

pub(crate) fn decode_jpeg(input: &[u8], max_decoded_bytes: usize) -> Result<ImagePixels, ToolkitError> {
    if input.len() > MAX_JPEG_BYTES { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: input too large")); }
    if !is_jpeg(input) { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid signature")); }
    let mut dec = Decoder {
        input, pos: 2, max_decoded_bytes, frame: None,
        dc: Default::default(), ac: Default::default(), quant: [None; 4],
        dri: 0, jfif: false, adobe: None, scans: 0,
    };
    match dec.read_markers() {
        Ok(()) => {}
        Err(ref e) if (format!("{e:?}").contains("Truncated") || format!("{e:?}").contains("truncated")) && dec.scans > 0 => {}
        Err(e) => return Err(e),
    }
    dec.finish()
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ColorSpace { Gray, YCbCr, Rgb, Cmyk, Ycck }
#[derive(Clone, Copy, Eq, PartialEq)]
enum ScanKind { Sequential, DcFirst, DcRefine, AcFirst, AcRefine }

#[derive(Clone)]
struct HuffTable { lookup: [u16; 512], max_code: [i32; 17], val_off: [i32; 17], syms: Vec<u8>, max_sym: u8 }

impl HuffTable {
    fn new(counts: &[u8], syms: &[u8]) -> Result<Self, ToolkitError> {
        let mut t = Self { lookup: [0; 512], max_code: [-1; 17], val_off: [0; 17], syms: syms.to_vec(), max_sym: syms.iter().copied().max().unwrap_or(0) };
        let (mut code, mut idx) = (0i32, 0i32);
        for (i, &cnt) in counts.iter().enumerate() {
            let len = i + 1;
            if cnt > 0 {
                t.val_off[len] = idx - code;
                for _ in 0..cnt {
                    if len <= 9 {
                        let sym = usize::try_from(idx).ok().and_then(|k| t.syms.get(k).copied()).unwrap_or(0);
                        let sh = 9 - len;
                        let entry = ((len as u16) << 8) | u16::from(sym);
                        if let Some(sl) = t.lookup.get_mut((code as usize) << sh..((code as usize) + 1) << sh) { sl.fill(entry); }
                    }
                    code += 1; idx += 1;
                }
                t.max_code[len] = code - 1;
                if code >= 1 << len { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid huffman table")); }
            }
            code <<= 1;
        }
        Ok(t)
    }
}

struct Comp {
    id: u8, h: usize, v: usize, qslot: usize, quant: Option<QuantTable>,
    sw: usize, sh: usize, used_bw: usize, used_bh: usize, bw: usize,
    plane: Vec<u8>, coeffs: Vec<i16>,
}

impl Comp {
    fn coeff_block(&mut self, bx: usize, by: usize) -> Option<&mut [i16; 64]> {
        let s = (by * self.bw + bx) * 64;
        self.coeffs.get_mut(s..s + 64)?.try_into().ok()
    }
    fn store_block(&mut self, bx: usize, by: usize, block: &[i16; 64]) {
        let Some(q) = self.quant.as_ref() else { return; };
        let samples = idct(block, q);
        let stride = self.bw * 8;
        for (r, src) in samples.chunks_exact(8).enumerate() {
            let s = (by * 8 + r) * stride + bx * 8;
            if let Some(dst) = self.plane.get_mut(s..s + 8) { dst.copy_from_slice(src); }
        }
    }
    fn sample(&self, x: usize, y: usize) -> i32 {
        self.plane.get(y * self.bw * 8 + x).copied().map_or(128, i32::from)
    }
    fn upsample_row(&self, f: &Frame, y: usize, out: &mut [u8]) {
        let (hx, vy, fancy) = (f.max_h / self.h, f.max_v / self.v, self.sw > 2);
        let (last_c, last_r, upper, nr) = (self.sw.saturating_sub(1), self.sh.saturating_sub(1), y % 2 == 0, y / 2);
        let fr = if upper { nr.saturating_sub(1) } else { (nr + 1).min(last_r) };
        let csum = |c: usize| 3 * self.sample(c, nr) + self.sample(c, fr);
        for (x, slot) in out.iter_mut().enumerate() {
            let val = match (hx, vy) {
                (1, 1) => self.sample(x, y),
                (2, 1) if fancy => {
                    let (c, near) = (x / 2, 3 * self.sample(x / 2, y));
                    if x % 2 == 0 { (near + self.sample(c.saturating_sub(1), y) + 1) >> 2 }
                    else { (near + self.sample((c + 1).min(last_c), y) + 2) >> 2 }
                }
                (1, 2) => (csum(x) + if upper { 1 } else { 2 }) >> 2,
                (2, 2) if fancy => {
                    let (c, near) = (x / 2, 3 * csum(x / 2));
                    if x % 2 == 0 { (near + csum(c.saturating_sub(1)) + 8) >> 4 }
                    else { (near + csum((c + 1).min(last_c)) + 7) >> 4 }
                }
                _ => self.sample(x / hx, y / vy),
            };
            *slot = val.clamp(0, 255) as u8;
        }
    }
}

struct Frame {
    progressive: bool, dims: PixelDimensions, w: usize, h: usize,
    max_h: usize, max_v: usize, mcus_w: usize, mcus_h: usize, comps: Vec<Comp>,
}
struct ScanComp { idx: usize, dc: Option<HuffTable>, ac: Option<HuffTable> }
struct Scan { kind: ScanKind, comps: Vec<ScanComp>, ss: usize, se: usize, al: u8 }

struct Seg<'a>(&'a [u8], usize);
impl<'a> Seg<'a> {
    fn is_empty(&self) -> bool { self.1 >= self.0.len() }
    fn take(&mut self, n: usize) -> Result<&'a [u8], ToolkitError> {
        let end = self.1.checked_add(n).ok_or_else(|| err(ErrorKind::InvalidArgument, "jpeg decode: invalid segment"))?;
        let s = self.0.get(self.1..end).ok_or_else(|| err(ErrorKind::InvalidArgument, "jpeg decode: invalid segment"))?;
        self.1 = end;
        Ok(s)
    }
    fn byte(&mut self) -> Result<u8, ToolkitError> { Ok(self.take(1)?[0]) }
    fn word(&mut self) -> Result<u16, ToolkitError> { let b = self.take(2)?; Ok(u16::from_be_bytes([b[0], b[1]])) }
}

struct Entropy<'a> { input: &'a [u8], pos: usize, acc: u64, bits: u32, marker: Option<u8>, m_end: usize, eof: bool }
impl<'a> Entropy<'a> {
    fn new(input: &'a [u8], pos: usize) -> Self { Self { input, pos, acc: 0, bits: 0, marker: None, m_end: pos, eof: false } }
    fn set_eoi(&mut self) { self.marker = Some(0xd9); self.pos = self.input.len(); self.m_end = self.input.len(); }
    fn fill(&mut self) {
        while self.bits <= 56 && self.marker.is_none() {
            match self.input.get(self.pos) {
                None => self.set_eoi(),
                Some(&0xff) => {
                    let mut n = self.pos + 1;
                    while self.input.get(n) == Some(&0xff) { n += 1; }
                    match self.input.get(n) {
                        Some(&0x00) => { self.acc = (self.acc << 8) | 0xff; self.bits += 8; self.pos = n + 1; }
                        Some(&code) => { self.marker = Some(code); self.pos = n - 1; self.m_end = n + 1; }
                        None => self.set_eoi(),
                    }
                }
                Some(&b) => { self.acc = (self.acc << 8) | u64::from(b); self.bits += 8; self.pos += 1; }
            }
        }
    }
    fn read_bits(&mut self, n: u8) -> u32 {
        let n = u32::from(n);
        if n == 0 { return 0; }
        if self.bits < n { self.fill(); }
        if self.bits < n { self.eof = true; self.acc <<= n - self.bits; self.bits = n; }
        self.bits -= n;
        ((self.acc >> self.bits) & ((1u64 << n) - 1)) as u32
    }
    fn decode_sym(&mut self, t: &HuffTable) -> u8 {
        if self.bits < 9 { self.fill(); }
        if self.bits >= 9 {
            let e = t.lookup[((self.acc >> (self.bits - 9)) & 511) as usize];
            if e != 0 { self.bits -= u32::from(e >> 8); return e as u8; }
        }
        let mut code = 0i32;
        for len in 1..=16 {
            code = (code << 1) | self.read_bits(1) as i32;
            if code <= t.max_code[len] {
                return usize::try_from(t.val_off[len] + code).ok().and_then(|i| t.syms.get(i).copied()).unwrap_or(0);
            }
        }
        0
    }
    fn seek_marker(&mut self) {
        match find_marker(self.input, self.pos) {
            Some((c, end)) => { self.marker = Some(c); self.pos = end - 2; self.m_end = end; }
            None => self.set_eoi(),
        }
    }
    fn restart(&mut self, expected: u8) {
        (self.acc, self.bits) = (0, 0);
        if self.marker.is_none() { self.seek_marker(); }
        while let Some(m) = self.marker {
            let act = if m < 0xc0 { 1 } // Skip
                else if !(0xd0..=0xd7).contains(&m) { 2 } // Keep
                else {
                    let ahead = (m - 0xd0 + 8 - expected) % 8;
                    if (1..=2).contains(&ahead) { 2 } else if ahead >= 6 { 1 } else { 0 }
                };
            if act == 2 { break; }
            self.pos = self.m_end; self.marker = None;
            if act == 1 { self.seek_marker(); }
        }
        if self.marker.is_none() { self.eof = false; }
    }
}

struct Decoder<'a> {
    input: &'a [u8], pos: usize, max_decoded_bytes: usize, frame: Option<Frame>,
    dc: [Option<HuffTable>; 4], ac: [Option<HuffTable>; 4], quant: [Option<QuantTable>; 4],
    dri: u16, jfif: bool, adobe: Option<u8>, scans: usize,
}

impl<'a> Decoder<'a> {
    fn read_markers(&mut self) -> Result<(), ToolkitError> {
        loop {
            let Some((m, after)) = find_marker(self.input, self.pos) else {
                return if self.scans > 0 { Ok(()) } else { Err(err(ErrorKind::InvalidArgument, "jpeg decode: truncated")) };
            };
            self.pos = after;
            match m {
                0xd9 => return if self.scans > 0 { Ok(()) } else { Err(err(ErrorKind::NotFound, "jpeg decode: missing scan")) },
                0xda => self.read_scan()?,
                0xc0 | 0xc1 => { let b = self.segment()?; self.read_frame(false, b)?; }
                0xc2 => { let b = self.segment()?; self.read_frame(true, b)?; }
                0xc3 => return Err(unsup("Lossless")),
                0xc5..=0xc7 | 0xde | 0xdf => return Err(unsup("Hierarchical")),
                0xc4 => { let b = self.segment()?; self.read_dht(b)?; }
                0xcc | 0xe1..=0xed | 0xef | 0xfe | 0xdc => { self.segment()?; }
                0xc9..=0xcf => return Err(unsup("ArithmeticCoding")),
                0xdb => { let b = self.segment()?; self.read_dqt(b)?; }
                0xdd => {
                    let mut r = Seg(self.segment()?, 0);
                    self.dri = r.word()?;
                    if !r.is_empty() { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid segment")); }
                }
                0xe0 => { let b = self.segment()?; if b.len() >= 14 && b.starts_with(b"JFIF\0") { self.jfif = true; } }
                0xee => { let b = self.segment()?; if b.len() >= 12 && b.starts_with(b"Adobe") { self.adobe = b.get(11).copied(); } }
                0xd0..=0xd7 | 0x01 => {}
                o => return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("jpeg decode: invalid marker: {o:?}"))),
            }
        }
    }

    fn segment(&mut self) -> Result<&'a [u8], ToolkitError> {
        let trunc = || err(ErrorKind::InvalidArgument, "jpeg decode: truncated");
        let lb = self.input.get(self.pos..self.pos + 2).ok_or_else(trunc)?;
        let len = usize::from(u16::from_be_bytes([lb[0], lb[1]]));
        if len < 2 { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid segment")); }
        let body = self.input.get(self.pos + 2..self.pos + len).ok_or_else(trunc)?;
        self.pos += len;
        Ok(body)
    }

    fn read_dht(&mut self, body: &[u8]) -> Result<(), ToolkitError> {
        let mut r = Seg(body, 0);
        let bad = || err(ErrorKind::InvalidArgument, "jpeg decode: invalid huffman table");
        while !r.is_empty() {
            let sel = r.byte()?;
            let counts = r.take(16)?;
            let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
            if total > 256 { return Err(bad()); }
            let t = HuffTable::new(counts, r.take(total)?)?;
            let tbls = match sel >> 4 { 0 => &mut self.dc, 1 => &mut self.ac, _ => return Err(bad()) };
            *tbls.get_mut(usize::from(sel & 0x0f)).ok_or_else(bad)? = Some(t);
        }
        Ok(())
    }

    fn read_dqt(&mut self, body: &[u8]) -> Result<(), ToolkitError> {
        let mut r = Seg(body, 0);
        let bad = || err(ErrorKind::InvalidArgument, "jpeg decode: invalid quant table");
        while !r.is_empty() {
            let sel = r.byte()?;
            let prec = sel >> 4;
            if prec > 1 { return Err(bad()); }
            let mut t = [0u16; 64];
            for &nat in &ZIGZAG { t[nat] = if prec == 1 { r.word()? } else { u16::from(r.byte()?) }; }
            *self.quant.get_mut(usize::from(sel & 0x0f)).ok_or_else(bad)? = Some(t);
        }
        Ok(())
    }

    fn read_frame(&mut self, progressive: bool, body: &[u8]) -> Result<(), ToolkitError> {
        if self.frame.is_some() { return Err(err(ErrorKind::AlreadyAttached, "jpeg decode: duplicate frame")); }
        let mut r = Seg(body, 0);
        let (prec, h, w, cnt) = (r.byte()?, r.word()?, r.word()?, r.byte()?);
        if body.len() != 6 + usize::from(cnt) * 3 { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid segment")); }
        if prec != 8 { return Err(unsup(&format!("Precision({prec})"))); }
        if h == 0 { return Err(unsup("DefinedNumberOfLines")); }
        if !matches!(cnt, 1 | 3 | 4) { return Err(unsup(&format!("ComponentCount({cnt})"))); }
        let dims = PixelDimensions::new(u32::from(w), u32::from(h)).map_err(|e| {
            err(ErrorKind::InvalidGeometry, if e.has_tag("geometry: dimension too large") { "jpeg decode: dimensions too large" } else { "jpeg decode: invalid dimensions" })
        })?;
        if dims.pixel_count() > MAX_SURFACE_PIXELS { return Err(err(ErrorKind::InvalidGeometry, "jpeg decode: dimensions too large")); }
        let (w, h) = (usize::from(w), usize::from(h));
        let ovf = || err(ErrorKind::Overflow, "jpeg decode: size overflow");
        if w.checked_mul(h).and_then(|p| p.checked_mul(RGBA_CHANNEL_COUNT)).ok_or_else(ovf)? > self.max_decoded_bytes {
            return Err(err(ErrorKind::Overflow, "jpeg decode: byte limit"));
        }
        let mut specs = Vec::with_capacity(usize::from(cnt));
        for _ in 0..cnt {
            let (id, samp, qs) = (r.byte()?, r.byte()?, usize::from(r.byte()?));
            let (sh, sv) = (usize::from(samp >> 4), usize::from(samp & 0x0f));
            if !(1..=4).contains(&sh) || !(1..=4).contains(&sv) { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid sampling")); }
            if qs >= 4 { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid quant table")); }
            specs.push((id, sh, sv, qs));
        }
        let (max_h, max_v) = (specs.iter().map(|s| s.1).max().unwrap_or(1), specs.iter().map(|s| s.2).max().unwrap_or(1));
        if specs.iter().any(|s| max_h % s.1 != 0 || max_v % s.2 != 0) { return Err(unsup("FractionalSampling")); }
        let (mcus_w, mcus_h) = (w.div_ceil(8 * max_h), h.div_ceil(8 * max_v));
        let (mut work, lim, mut layouts) = (0usize, self.max_decoded_bytes.saturating_mul(4), Vec::with_capacity(specs.len()));
        for &(_, sh, sv, _) in &specs {
            let bw = mcus_w * sh;
            let pb = bw.checked_mul(mcus_h * sv).and_then(|b| b.checked_mul(64)).ok_or_else(ovf)?;
            let cc = if progressive { pb } else { 0 };
            work = work.checked_add(pb).and_then(|v| v.checked_add(cc.checked_mul(2)?)).ok_or_else(ovf)?;
            layouts.push((bw, pb, cc));
        }
        if work > lim { return Err(err(ErrorKind::Overflow, "jpeg decode: byte limit")); }
        let comps = specs.iter().zip(&layouts).map(|(&(id, sh, sv, qslot), &(bw, pb, cc))| {
            let (sw, sht) = ((w * sh).div_ceil(max_h), (h * sv).div_ceil(max_v));
            Comp { id, h: sh, v: sv, qslot, quant: None, sw, sh: sht, used_bw: sw.div_ceil(8), used_bh: sht.div_ceil(8), bw, plane: vec![128; pb], coeffs: vec![0; cc] }
        }).collect();
        self.frame = Some(Frame { progressive, dims, w, h, max_h, max_v, mcus_w, mcus_h, comps });
        Ok(())
    }

    fn read_scan(&mut self) -> Result<(), ToolkitError> {
        let body = self.segment()?;
        if self.scans >= 1000 { return Err(err(ErrorKind::Overflow, "jpeg decode: scan limit")); }
        let Some(frame) = self.frame.as_mut() else { return Err(err(ErrorKind::NotFound, "jpeg decode: missing frame")); };
        let mut r = Seg(body, 0);
        let cnt = usize::from(r.byte()?);
        if cnt == 0 || cnt > 4 || body.len() != 1 + cnt * 2 + 3 { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid segment")); }
        let bad_scan = || err(ErrorKind::InvalidArgument, "jpeg decode: invalid scan");
        let mut sels: Vec<(usize, u8)> = Vec::with_capacity(cnt);
        for _ in 0..cnt {
            let (id, tbl) = (r.byte()?, r.byte()?);
            let idx = frame.comps.iter().position(|c| c.id == id).ok_or_else(bad_scan)?;
            if sels.iter().any(|&(s, _)| s == idx) { return Err(bad_scan()); }
            sels.push((idx, tbl));
        }
        let (ss, se, approx) = (usize::from(r.byte()?), usize::from(r.byte()?), r.byte()?);
        let (ah, al) = (approx >> 4, approx & 0x0f);
        let kind = if !frame.progressive { ScanKind::Sequential } else {
            if (ss == 0 && se != 0) || (ss != 0 && (se < ss || se > 63 || cnt != 1)) || (ah != 0 && al + 1 != ah) || al > 13 { return Err(bad_scan()); }
            match (ss == 0, ah == 0) { (true, true) => ScanKind::DcFirst, (true, false) => ScanKind::DcRefine, (false, true) => ScanKind::AcFirst, (false, false) => ScanKind::AcRefine }
        };
        if cnt > 1 && sels.iter().filter_map(|&(i, _)| frame.comps.get(i)).map(|c| c.h * c.v).sum::<usize>() > 10 {
            return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid sampling"));
        }
        let (need_dc, need_ac) = (matches!(kind, ScanKind::Sequential | ScanKind::DcFirst), matches!(kind, ScanKind::Sequential | ScanKind::AcFirst | ScanKind::AcRefine));
        let mut comps = Vec::with_capacity(cnt);
        for (idx, tbl) in sels {
            let dc = if need_dc {
                let t = self.dc.get(usize::from(tbl >> 4)).and_then(Option::as_ref).ok_or_else(|| err(ErrorKind::NotFound, "jpeg decode: missing huffman table"))?;
                if t.max_sym > 15 { return Err(err(ErrorKind::InvalidArgument, "jpeg decode: invalid huffman table")); }
                Some(t.clone())
            } else { None };
            let ac = if need_ac {
                Some(self.ac.get(usize::from(tbl & 0x0f)).and_then(Option::as_ref).ok_or_else(|| err(ErrorKind::NotFound, "jpeg decode: missing huffman table"))?.clone())
            } else { None };
            let c = frame.comps.get_mut(idx).ok_or_else(bad_scan)?;
            if c.quant.is_none() {
                c.quant = Some(self.quant.get(c.qslot).copied().flatten().ok_or_else(|| err(ErrorKind::NotFound, "jpeg decode: missing quant table"))?);
            }
            comps.push(ScanComp { idx, dc, ac });
        }
        let scan = Scan { kind, comps, ss, se, al };
        let mut ent = Entropy::new(self.input, self.pos);
        decode_scan(frame, &scan, &mut ent, self.dri);
        self.pos = ent.pos;
        self.scans += 1;
        Ok(())
    }

    fn finish(self) -> Result<ImagePixels, ToolkitError> {
        let Some(mut frame) = self.frame else { return Err(err(ErrorKind::NotFound, "jpeg decode: missing frame")); };
        if frame.progressive {
            for c in &mut frame.comps {
                if c.quant.is_none() { continue; }
                let coeffs = std::mem::take(&mut c.coeffs);
                for (i, ch) in coeffs.chunks_exact(64).enumerate() {
                    if let Ok(b) = <&[i16; 64]>::try_from(ch) { c.store_block(i % c.bw, i / c.bw, b); }
                }
            }
        }
        let cs = match frame.comps.len() {
            1 => ColorSpace::Gray,
            4 => if matches!(self.adobe, None | Some(0)) { ColorSpace::Cmyk } else { ColorSpace::Ycck },
            _ if self.jfif => ColorSpace::YCbCr,
            _ => match self.adobe {
                Some(0) => ColorSpace::Rgb,
                Some(_) => ColorSpace::YCbCr,
                None if frame.comps.iter().map(|c| c.id).eq(*b"RGB") => ColorSpace::Rgb,
                None => ColorSpace::YCbCr,
            },
        };
        let mut pixels = Vec::with_capacity(frame.w * frame.h);
        let mut rows: Vec<Vec<u8>> = frame.comps.iter().map(|_| vec![0; frame.w]).collect();
        for y in 0..frame.h {
            for (c, r) in frame.comps.iter().zip(rows.iter_mut()) { c.upsample_row(&frame, y, r); }
            convert_row(cs, &rows, &mut pixels);
        }
        let map_e = |e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("jpeg decode: surface: {e:?}"));
        let surf = CpuSurface::from_pixels(frame.dims, pixels).map_err(map_e)?;
        ImagePixels::new_with_channels(surf, RgbProfile::Srgb, ImagePixelChannels::Rgb).map_err(map_e)
    }
}

fn find_marker(input: &[u8], mut pos: usize) -> Option<(u8, usize)> {
    loop {
        let p = pos + input.get(pos..)?.iter().position(|&b| b == 0xff)?;
        let mut c = p + 1;
        while input.get(c) == Some(&0xff) { c += 1; }
        let code = *input.get(c)?;
        if code != 0x00 { return Some((code, c + 1)); }
        pos = c + 1;
    }
}

fn decode_scan(frame: &mut Frame, scan: &Scan, ent: &mut Entropy<'_>, dri: u16) {
    let inter = scan.comps.len() > 1;
    let (mw, mh) = if inter { (frame.mcus_w, frame.mcus_h) } else {
        scan.comps.first().and_then(|s| frame.comps.get(s.idx)).map_or((0, 0), |c| (c.used_bw, c.used_bh))
    };
    let (mut preds, mut eob, mut rleft, mut next_r) = ([0i32; 4], 0u32, dri, 0u8);
    for my in 0..mh {
        for mx in 0..mw {
            if dri > 0 {
                if rleft == 0 { ent.restart(next_r); next_r = (next_r + 1) % 8; preds = [0; 4]; eob = 0; rleft = dri; }
                rleft -= 1;
            }
            let skip = ent.eof;
            for (sc, pred) in scan.comps.iter().zip(preds.iter_mut()) {
                let Some(c) = frame.comps.get_mut(sc.idx) else { continue; };
                let (w, h) = if inter { (c.h, c.v) } else { (1, 1) };
                for by in my * h..(my + 1) * h {
                    for bx in mx * w..(mx + 1) * w {
                        if scan.kind == ScanKind::Sequential {
                            let mut blk = [0i16; 64];
                            if !skip { decode_seq(ent, pred, sc, &mut blk); }
                            c.store_block(bx, by, &blk);
                        } else if !skip && let Some(blk) = c.coeff_block(bx, by) {
                            decode_prog(ent, pred, &mut eob, scan, sc, blk);
                        }
                    }
                }
            }
        }
    }
}

fn extend(bits: u32, sz: u8) -> i32 {
    if sz == 0 { 0 } else { let v = bits as i32; if v < 1 << (sz - 1) { v - (1 << sz) + 1 } else { v } }
}

fn dc_diff(ent: &mut Entropy<'_>, pred: &mut i32, t: &HuffTable) -> i32 {
    let sz = ent.decode_sym(t);
    *pred = pred.wrapping_add(extend(ent.read_bits(sz), sz));
    *pred
}

fn decode_seq(ent: &mut Entropy<'_>, pred: &mut i32, sc: &ScanComp, blk: &mut [i16; 64]) {
    let (Some(dc), Some(ac)) = (&sc.dc, &sc.ac) else { return; };
    blk[0] = dc_diff(ent, pred, dc) as i16;
    let mut i = 1usize;
    while i < 64 {
        let sym = ent.decode_sym(ac);
        let (run, sz) = (usize::from(sym >> 4), sym & 0x0f);
        if sz != 0 { i += run; blk[ZIGZAG[i.min(63)]] = extend(ent.read_bits(sz), sz) as i16; }
        else if run == 15 { i += 15; }
        else { break; }
        i += 1;
    }
}

fn decode_prog(ent: &mut Entropy<'_>, pred: &mut i32, eob: &mut u32, scan: &Scan, sc: &ScanComp, blk: &mut [i16; 64]) {
    let lo = u32::from(scan.al);
    match scan.kind {
        ScanKind::DcFirst => if let Some(dc) = &sc.dc { blk[0] = dc_diff(ent, pred, dc).wrapping_shl(lo) as i16; }
        ScanKind::DcRefine => if ent.read_bits(1) != 0 { blk[0] |= (1i32 << lo) as i16; }
        ScanKind::AcFirst => if let Some(ac) = &sc.ac {
            if *eob > 0 { *eob -= 1; return; }
            let mut i = scan.ss;
            while i <= scan.se {
                let sym = ent.decode_sym(ac);
                let (run, sz) = (sym >> 4, sym & 0x0f);
                if sz != 0 { i += usize::from(run); blk[ZIGZAG[i.min(63)]] = extend(ent.read_bits(sz), sz).wrapping_shl(lo) as i16; }
                else if run == 15 { i += 15; }
                else { *eob = (1u32 << run) + ent.read_bits(run) - 1; break; }
                i += 1;
            }
        }
        ScanKind::AcRefine => if let Some(ac) = &sc.ac {
            let pos = 1i32 << scan.al;
            let refine = |ent: &mut Entropy<'_>, c: &mut i16| {
                if ent.read_bits(1) != 0 {
                    let cur = i32::from(*c);
                    if cur & pos == 0 { *c = cur.wrapping_add(if cur >= 0 { pos } else { -pos }) as i16; }
                }
            };
            let mut i = scan.ss;
            if *eob == 0 {
                while i <= scan.se {
                    let sym = ent.decode_sym(ac);
                    let (mut run, mut val) = (i32::from(sym >> 4), 0i32);
                    if sym & 0x0f != 0 { val = if ent.read_bits(1) != 0 { pos } else { -pos }; }
                    else if sym >> 4 != 15 { *eob = (1u32 << (sym >> 4)) + ent.read_bits(sym >> 4); break; }
                    while i <= scan.se {
                        let c = &mut blk[ZIGZAG[i.min(63)]];
                        if *c != 0 { refine(ent, c); } else { run -= 1; if run < 0 { break; } }
                        i += 1;
                    }
                    if val != 0 { blk[ZIGZAG[i.min(63)]] = val as i16; }
                    i += 1;
                }
            }
            if *eob > 0 {
                while i <= scan.se {
                    let c = &mut blk[ZIGZAG[i.min(63)]];
                    if *c != 0 { refine(ent, c); }
                    i += 1;
                }
                *eob -= 1;
            }
        }
        ScanKind::Sequential => {}
    }
}

fn descale(v: i64, sh: u32) -> i64 { (v + (1 << (sh - 1))) >> sh }
fn idct_clamp(v: i64) -> u8 { ((((v + 512) & 1023) - 512) + 128).clamp(0, 255) as u8 }

fn butterfly([d0, d1, d2, d3, d4, d5, d6, d7]: [i64; 8]) -> [i64; 8] {
    let z1 = (d2 + d6) * 4433;
    let (e2, e3) = (z1 - d6 * 15137, z1 + d2 * 6270);
    let (e0, e1) = ((d0 + d4) << 13, (d0 - d4) << 13);
    let (t10, t13, t11, t12) = (e0 + e3, e0 - e3, e1 + e2, e1 - e2);
    let z5 = (d7 + d3 + d5 + d1) * 9633;
    let (z1, z2) = (-(d7 + d1) * 7373, -(d5 + d3) * 20995);
    let (z3, z4) = (-(d7 + d3) * 16069 + z5, -(d5 + d1) * 3196 + z5);
    let (o0, o1, o2, o3) = (d7 * 2446 + z1 + z3, d5 * 16819 + z2 + z4, d3 * 25172 + z2 + z3, d1 * 12299 + z1 + z4);
    [t10 + o3, t11 + o2, t12 + o1, t13 + o0, t13 - o0, t12 - o1, t11 - o2, t10 - o3]
}

fn idct(blk: &[i16; 64], q: &QuantTable) -> [u8; 64] {
    let mut ws = [0i32; 64];
    for c in 0..8 {
        let inp: [i64; 8] = std::array::from_fn(|r| i64::from(blk[r * 8 + c]) * i64::from(q[r * 8 + c]));
        if (1..8).all(|r| blk[r * 8 + c] == 0) {
            let dc = (inp[0] << 2) as i32;
            for r in 0..8 { ws[r * 8 + c] = dc; }
        } else {
            for (r, v) in butterfly(inp).into_iter().enumerate() { ws[r * 8 + c] = descale(v, 11) as i32; }
        }
    }
    let mut out = [128u8; 64];
    for (r, row) in out.chunks_exact_mut(8).enumerate() {
        let inp: [i64; 8] = std::array::from_fn(|c| i64::from(ws[r * 8 + c]));
        if inp[1..].iter().all(|&v| v == 0) { row.fill(idct_clamp(descale(inp[0], 5))); }
        else { for (s, v) in row.iter_mut().zip(butterfly(inp)) { *s = idct_clamp(descale(v, 18)); } }
    }
    out
}

fn ycc_to_rgb(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let (y, cb, cr) = (i32::from(y), i32::from(cb) - 128, i32::from(cr) - 128);
    [
        y + ((91_881 * cr + 32_768) >> 16),
        y + ((32_768 - 22_554 * cb - 46_802 * cr) >> 16),
        y + ((116_130 * cb + 32_768) >> 16),
    ].map(|c| c.clamp(0, 255) as u8)
}

fn convert_row(cs: ColorSpace, rows: &[Vec<u8>], px: &mut Vec<RgbaPixel>) {
    let op = |[r, g, b]: [u8; 3]| RgbaPixel::new(r, g, b, 255);
    match (cs, rows) {
        (ColorSpace::Gray, [g]) => px.extend(g.iter().map(|&v| op([v; 3]))),
        (ColorSpace::Rgb | ColorSpace::YCbCr, [a, b, c]) => {
            for ((&a, &b), &c) in a.iter().zip(b).zip(c) {
                px.push(op(if cs == ColorSpace::Rgb { [a, b, c] } else { ycc_to_rgb(a, b, c) }));
            }
        }
        (ColorSpace::Cmyk | ColorSpace::Ycck, [a, b, c, k]) => {
            for (((&a, &b), &c), &k) in a.iter().zip(b).zip(c).zip(k) {
                let inks = if cs == ColorSpace::Ycck { ycc_to_rgb(a, b, c).map(|v| 255 - v) } else { [a, b, c] };
                px.push(op(inks.map(|i| (u32::from(i) * u32::from(k) / 255) as u8)));
            }
        }
        _ => {}
    }
}

pub fn encode_jpeg(dimensions: PixelDimensions, pixels: &[RgbaPixel], quality: u8) -> Result<Vec<u8>, ToolkitError> {
    if quality > JPEG_MAX_QUALITY { return Err(err(ErrorKind::InvalidArgument, "jpeg encode: invalid quality")); }
    if dimensions.width() > 65535 || dimensions.height() > 65535 { return Err(err(ErrorKind::InvalidGeometry, "jpeg encode: dimensions too large")); }
    let exp = usize::try_from(dimensions.pixel_count()).map_err(|_| err(ErrorKind::Overflow, "jpeg encode: size overflow"))?;
    if pixels.len() != exp { return Err(err(ErrorKind::Render, "jpeg encode: pixel count mismatch")); }
    let scale_q = |base: &QuantTable| -> QuantTable {
        let q = u32::from(quality.max(1));
        let sc = if q < 50 { 5000 / q } else { 200 - q * 2 };
        base.map(|v| ((u32::from(v) * sc + 50) / 100).clamp(1, 255) as u16)
    };
    let quant = [scale_q(&LUMA_QUANT), scale_q(&CHROMA_QUANT)];
    let mut out = vec![0xff, 0xd8];
    let seg = |out: &mut Vec<u8>, m: u8, body: &[u8]| {
        out.extend_from_slice(&[0xff, m]);
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
    };
    seg(&mut out, 0xe0, b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00");
    let mut dqt = Vec::new();
    for (s, t) in quant.iter().enumerate() { dqt.push(s as u8); dqt.extend(ZIGZAG.iter().map(|&n| t[n] as u8)); }
    seg(&mut out, 0xdb, &dqt);
    let (h_b, w_b) = ((dimensions.height() as u16).to_be_bytes(), (dimensions.width() as u16).to_be_bytes());
    seg(&mut out, 0xc0, &[8, h_b[0], h_b[1], w_b[0], w_b[1], 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    let mut dht = Vec::new();
    for (hdr, bits, syms) in [
        (0x00u8, &DC_LUMA_BITS, &DC_SYMS[..]), (0x10, &AC_LUMA_BITS, &AC_LUMA_SYMS[..]),
        (0x01, &DC_CHROMA_BITS, &DC_SYMS[..]), (0x11, &AC_CHROMA_BITS, &AC_CHROMA_SYMS[..]),
    ] { dht.push(hdr); dht.extend_from_slice(bits); dht.extend_from_slice(syms); }
    seg(&mut out, 0xc4, &dht);
    seg(&mut out, 0xda, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);
    let dc_c = [huff_codes(&DC_LUMA_BITS, &DC_SYMS), huff_codes(&DC_CHROMA_BITS, &DC_SYMS)];
    let ac_c = [huff_codes(&AC_LUMA_BITS, &AC_LUMA_SYMS), huff_codes(&AC_CHROMA_BITS, &AC_CHROMA_SYMS)];
    let cos: [[f32; 8]; 8] = std::array::from_fn(|u| {
        let sc = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 / 2.0 } else { 0.5 };
        std::array::from_fn(|x| sc * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos())
    });
    let (w, h) = (dimensions.width() as usize, dimensions.height() as usize);
    let plane = |wt: [f32; 3], off: f32| -> Vec<f32> {
        pixels.iter().map(|p| wt[0] * f32::from(p.red) + wt[1] * f32::from(p.green) + wt[2] * f32::from(p.blue) + off).collect()
    };
    let planes = [plane([0.299, 0.587, 0.114], 0.0), plane([-0.168_736, -0.331_264, 0.5], 128.0), plane([0.5, -0.418_688, -0.081_312], 128.0)];
    let sample = |c: usize, x: usize, y: usize| planes[c][y.min(h - 1) * w + x.min(w - 1)];
    let mut bw = BitWriter { out, buf: 0, cnt: 0 };
    let mut preds = [0i32; 3];
    for my in 0..h.div_ceil(16) {
        for mx in 0..w.div_ceil(16) {
            let (x0, y0) = (mx * 16, my * 16);
            for (by, bx) in [(0, 0), (0, 8), (8, 0), (8, 8)] {
                let blk: [f32; 64] = std::array::from_fn(|i| sample(0, x0 + bx + i % 8, y0 + by + i / 8) - 128.0);
                encode_block(&mut bw, &blk, &cos, &quant[0], &dc_c[0], &ac_c[0], &mut preds[0]);
            }
            for c in 1..3 {
                let blk: [f32; 64] = std::array::from_fn(|i| {
                    let (x, y) = (x0 + (i % 8) * 2, y0 + (i / 8) * 2);
                    (sample(c, x, y) + sample(c, x + 1, y) + sample(c, x, y + 1) + sample(c, x + 1, y + 1)) / 4.0 - 128.0
                });
                encode_block(&mut bw, &blk, &cos, &quant[1], &dc_c[1], &ac_c[1], &mut preds[c]);
            }
        }
    }
    let mut out = bw.finish();
    out.extend_from_slice(&[0xff, 0xd9]);
    Ok(out)
}

fn huff_codes(bits: &[u8; 16], syms: &[u8]) -> [(u16, u8); 256] {
    let (mut codes, mut code, mut it) = ([(0, 0); 256], 0u16, syms.iter());
    for (len, &cnt) in (1..=16u8).zip(bits) {
        for _ in 0..cnt {
            if let Some(&s) = it.next() { codes[usize::from(s)] = (code, len); }
            code += 1;
        }
        code <<= 1;
    }
    codes
}

fn encode_block(bw: &mut BitWriter, s: &[f32; 64], cos: &[[f32; 8]; 8], q: &QuantTable, dc_c: &[(u16, u8); 256], ac_c: &[(u16, u8); 256], pred: &mut i32) {
    let mut rows = [0f32; 64];
    for y in 0..8 { for u in 0..8 { rows[y * 8 + u] = (0..8).map(|x| cos[u][x] * s[y * 8 + x]).sum(); } }
    let coeffs: [i32; 64] = std::array::from_fn(|i| {
        let (v, u) = (i / 8, i % 8);
        ((0..8).map(|y| cos[v][y] * rows[y * 8 + u]).sum::<f32>() / f32::from(q[i])).round() as i32
    });
    let mag = |v: i32| -> (u8, u16) {
        let cat = (32 - v.unsigned_abs().leading_zeros()) as u8;
        (cat, if v < 0 { (v - 1) as u16 & ((1u32 << cat) - 1) as u16 } else { v as u16 })
    };
    let (cat, bits) = mag(coeffs[0] - *pred);
    *pred = coeffs[0];
    bw.code(dc_c[usize::from(cat)]); bw.bits(bits, cat);
    let mut run = 0u8;
    for &nat in &ZIGZAG[1..] {
        let v = coeffs[nat];
        if v == 0 { run += 1; continue; }
        while run >= 16 { bw.code(ac_c[0xf0]); run -= 16; }
        let (cat, bits) = mag(v);
        bw.code(ac_c[usize::from((run << 4) | cat)]); bw.bits(bits, cat);
        run = 0;
    }
    if run > 0 { bw.code(ac_c[0]); }
}

struct BitWriter { out: Vec<u8>, buf: u32, cnt: u32 }
impl BitWriter {
    fn code(&mut self, (c, l): (u16, u8)) { self.bits(c, l); }
    fn bits(&mut self, val: u16, len: u8) {
        for b in (0..len).rev() {
            self.buf = (self.buf << 1) | u32::from((val >> b) & 1);
            self.cnt += 1;
            if self.cnt == 8 { self.push(self.buf as u8); self.buf = 0; self.cnt = 0; }
        }
    }
    fn push(&mut self, b: u8) { self.out.push(b); if b == 0xff { self.out.push(0); } }
    fn finish(mut self) -> Vec<u8> {
        if self.cnt > 0 { let p = 8 - self.cnt; self.push(((self.buf << p) | ((1 << p) - 1)) as u8); }
        self.out
    }
}
