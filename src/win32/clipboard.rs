//! Native Win32 clipboard bridge, delayed rendering registry, live `WM_CLIPBOARDUPDATE`
//! change fan-out, and pure-Rust bidirectional format codecs.
//!
//! Supported formats:
//! - `CF_UNICODETEXT` (`text/plain;charset=utf-8` / `UTF8_STRING` <-> UTF-16LE with CRLF/LF normalization)
//! - `CF_HTML` (`"HTML Format"` `Version:0.9` byte-offset header framing <-> `text/html`)
//! - `CF_DIB` / `CF_DIBV5` & registered `"PNG"` (`image/png` <-> DIB bitmap info header + BGRA pixels)
//! - `CF_HDROP` (`DROPFILES` UTF-16LE double-NUL file list <-> `text/uri-list` RFC 8089 `file://` URIs)
//! - Custom registered MIME formats (`RegisterClipboardFormatW` on Windows; deterministic registry table cross-platform)
//!
//! All `unsafe` Win32 DLL/memory calls are isolated inside `#[cfg(target_os = "windows")] mod native_clipboard`.

#![deny(unsafe_code)]
#![allow(dead_code)]

#[cfg(target_os = "windows")]
use super::ffi::{decode_wide, encode_wide};
use crate::color::RgbProfile;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use crate::geometry::PixelDimensions;
use crate::png::{MAX_PNG_BYTES, PngDecodeOptions, PngEncodeOptions, decode_png_rgba, encode_png_rgba};
use crate::surface::RgbaPixel;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::mem::size_of;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

// Standard Win32 clipboard format IDs (`WinUser.h`).
pub(crate) const CF_TEXT: u32 = 1;
pub(crate) const CF_DIB: u32 = 8;
pub(crate) const CF_UNICODETEXT: u32 = 13;
pub(crate) const CF_HDROP: u32 = 15;
pub(crate) const CF_DIBV5: u32 = 17;

pub(crate) const WM_DESTROYCLIPBOARD: u32 = 0x0307;
pub(crate) const WM_RENDERFORMAT: u32 = 0x0305;
pub(crate) const WM_RENDERALLFORMATS: u32 = 0x0306;
pub(crate) const WM_CLIPBOARDUPDATE: u32 = 0x031D;

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const LCS_SRGB: u32 = 0x7352_4742; // 'sRGB'
const LCS_GM_IMAGES: u32 = 4;
const DIB_HEADER_SIZE: usize = 40;
const DIBV5_HEADER_SIZE: usize = 124;
const DROPFILES_HEADER_SIZE: usize = 20;
const FIRST_SYNTHETIC_FORMAT_ID: u32 = 0xC000;

/// Win32 `DROPFILES` header preceding a double-NUL-terminated file list in `CF_HDROP` (20 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct DropFiles {
    pub p_files: u32,
    pub pt_x: i32,
    pub pt_y: i32,
    pub f_nc: i32,
    pub f_wide: i32,
}
const _: () = assert!(size_of::<DropFiles>() == DROPFILES_HEADER_SIZE);

fn clip_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, kind, msg)
}

fn clip_msg(kind: ErrorKind, msg: impl Into<String>) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Native, kind, msg)
}

/// Canonical classification of a Win32 clipboard format.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum Win32ClipboardFormat {
    UnicodeText,
    Html,
    Png,
    Dib,
    DibV5,
    HDrop,
    Custom { format_id: u32, mime: String },
}

impl Win32ClipboardFormat {
    /// Returns the primary MIME type corresponding to this Win32 clipboard format.
    pub(crate) fn primary_mime(&self) -> &str {
        match self {
            Self::UnicodeText => "text/plain;charset=utf-8",
            Self::Html => "text/html",
            Self::Png | Self::Dib | Self::DibV5 => "image/png",
            Self::HDrop => "text/uri-list",
            Self::Custom { mime, .. } => mime.as_str(),
        }
    }

    /// Returns the Windows format name used with `RegisterClipboardFormatW`, if registered.
    pub(crate) fn registered_name(&self) -> Option<&str> {
        match self {
            Self::Html => Some("HTML Format"),
            Self::Png => Some("PNG"),
            Self::Custom { mime, .. } => Some(mime.as_str()),
            Self::UnicodeText | Self::Dib | Self::DibV5 | Self::HDrop => None,
        }
    }
}

/// Snapshot of the current clipboard offer (local or external).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Win32ClipboardOffer {
    pub generation: u64,
    pub sequence: u32,
    pub owned_locally: bool,
    pub mimes: Vec<String>,
    pub native_formats: Vec<u32>,
}

/// Live clipboard notifications emitted on `WM_CLIPBOARDUPDATE`, ownership loss,
/// and delayed rendering (`WM_RENDERFORMAT` / `WM_RENDERALLFORMATS`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Win32ClipboardEvent {
    ClipboardUpdated {
        sequence: u32,
        mimes: Vec<String>,
        owned_locally: bool,
    },
    OwnershipLost {
        generation: u64,
    },
    RenderFormatRequested {
        generation: u64,
        format_id: u32,
        mime: String,
    },
    RenderAllFormatsRequested {
        generation: u64,
    },
}

/// Lazy payload producer invoked on `WM_RENDERFORMAT` / `WM_RENDERALLFORMATS` (or local reads).
pub(crate) type Win32RenderProvider =
    Arc<dyn Fn(&str) -> ToolkitResult<Vec<u8>> + Send + Sync>;

/// Callback invoked when another application takes clipboard ownership.
pub(crate) type Win32LostHandler = Arc<dyn Fn(u64) + Send + Sync>;

/// Subscriber callback fanned out on every `Win32ClipboardEvent`.
pub(crate) type Win32ClipboardListener = Arc<dyn Fn(&Win32ClipboardEvent) + Send + Sync>;

// ============================================================================
// Pure-Rust bidirectional Win32 clipboard format codecs
// ============================================================================

/// Encodes UTF-8 text into Win32 `CF_UNICODETEXT` bytes (UTF-16LE, NUL-terminated,
/// LF normalized to CRLF without doubling existing CRLF sequences, interior NUL stripped).
pub(crate) fn encode_cf_unicodetext(utf8: &str) -> Vec<u8> {
    let mut normalized = String::with_capacity(utf8.len() + 16);
    let mut prev_cr = false;
    for ch in utf8.chars() {
        if ch == '\0' {
            prev_cr = false;
            continue;
        }
        if ch == '\n' && !prev_cr {
            normalized.push('\r');
        }
        normalized.push(ch);
        prev_cr = ch == '\r';
    }
    let mut out = Vec::with_capacity((normalized.len() + 1) * 2);
    for unit in normalized.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Decodes Win32 `CF_UNICODETEXT` bytes (UTF-16LE, NUL-terminated) into UTF-8 with
/// CRLF (`\r\n`) normalized to LF (`\n`).
pub(crate) fn decode_cf_unicodetext(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let u = u16::from_le_bytes([chunk[0], chunk[1]]);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    let decoded = String::from_utf16_lossy(&units);
    decoded.replace("\r\n", "\n")
}

/// Wraps an HTML fragment (or document) in the standard Microsoft `CF_HTML` (`"HTML Format"`)
/// envelope with exact 10-digit UTF-8 byte offsets (`StartHTML`, `EndHTML`, `StartFragment`, `EndFragment`).
pub(crate) fn encode_cf_html(html: &str) -> Vec<u8> {
    const PREFIX: &str = "<html>\r\n<body>\r\n<!--StartFragment-->";
    const SUFFIX: &str = "<!--EndFragment-->\r\n</body>\r\n</html>";
    const HEADER_TEMPLATE_LEN: usize =
        "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n"
            .len();

    let clean = html.replace('\0', "");
    let start_html = HEADER_TEMPLATE_LEN;
    let start_fragment = start_html + PREFIX.len();
    let end_fragment = start_fragment + clean.len();
    let end_html = end_fragment + SUFFIX.len();

    let header = format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
    );
    debug_assert_eq!(header.len(), HEADER_TEMPLATE_LEN);

    let mut out = Vec::with_capacity(end_html + 1);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(PREFIX.as_bytes());
    out.extend_from_slice(clean.as_bytes());
    out.extend_from_slice(SUFFIX.as_bytes());
    out
}

/// Extracts the HTML fragment from a Microsoft `CF_HTML` (`"HTML Format"`) payload.
///
/// Honors `StartFragment`/`EndFragment` byte offsets first, falling back to
/// `<!--StartFragment-->`..`<!--EndFragment-->` markers and then `StartHTML`/`EndHTML`.
pub(crate) fn decode_cf_html(bytes: &[u8]) -> ToolkitResult<String> {
    let trimmed_len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let data = &bytes[..trimmed_len];
    if data.is_empty() {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: empty CF_HTML payload"));
    }

    let mut start_html: Option<usize> = None;
    let mut end_html: Option<usize> = None;
    let mut start_frag: Option<usize> = None;
    let mut end_frag: Option<usize> = None;

    // Parse ASCII header lines until we reach the HTML payload or an empty line.
    let header_scan = &data[..data.len().min(2048)];
    for line in header_scan.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() || line.starts_with(b"<") {
            break;
        }
        let Ok(s) = std::str::from_utf8(line) else {
            continue;
        };
        let Some((key, val)) = s.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        let parsed = val.parse::<isize>().ok().and_then(|v| usize::try_from(v).ok());
        if key.eq_ignore_ascii_case("StartHTML") {
            start_html = parsed;
        } else if key.eq_ignore_ascii_case("EndHTML") {
            end_html = parsed;
        } else if key.eq_ignore_ascii_case("StartFragment") {
            start_frag = parsed;
        } else if key.eq_ignore_ascii_case("EndFragment") {
            end_frag = parsed;
        }
    }

    if let (Some(sf), Some(ef)) = (start_frag, end_frag)
        && sf <= ef
        && ef <= data.len()
    {
        return Ok(String::from_utf8_lossy(&data[sf..ef]).into_owned());
    }

    // Fallback 1: look for explicit fragment markers in UTF-8 text.
    let full = String::from_utf8_lossy(data);
    const START_MARK: &str = "<!--StartFragment-->";
    const END_MARK: &str = "<!--EndFragment-->";
    if let Some(s_idx) = full.find(START_MARK) {
        let content_start = s_idx + START_MARK.len();
        if let Some(e_rel) = full[content_start..].find(END_MARK) {
            return Ok(full[content_start..content_start + e_rel].to_owned());
        }
    }

    // Fallback 2: StartHTML..EndHTML slice.
    if let (Some(sh), Some(eh)) = (start_html, end_html)
        && sh <= eh
        && eh <= data.len()
    {
        return Ok(String::from_utf8_lossy(&data[sh..eh]).into_owned());
    }

    Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: malformed CF_HTML framing"))
}

/// Encodes straight RGBA8 pixels into a bottom-up 32-bpp BGRA `CF_DIB` (`BITMAPINFOHEADER`).
pub(crate) fn rgba_to_dib(dims: PixelDimensions, pixels: &[RgbaPixel]) -> ToolkitResult<Vec<u8>> {
    let expected = usize::try_from(dims.pixel_count())
        .map_err(|_| clip_err(ErrorKind::Overflow, "win32 clipboard: DIB pixel count overflow"))?;
    if pixels.len() != expected {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: RGBA buffer length mismatch"));
    }
    let w = dims.width() as usize;
    let h = dims.height() as usize;
    let img_bytes = expected
        .checked_mul(4)
        .filter(|&n| n <= MAX_PNG_BYTES)
        .ok_or_else(|| clip_err(ErrorKind::Overflow, "win32 clipboard: DIB image too large"))?;

    let mut out = Vec::with_capacity(DIB_HEADER_SIZE + img_bytes);
    out.extend_from_slice(&(DIB_HEADER_SIZE as u32).to_le_bytes()); // biSize
    out.extend_from_slice(&(dims.width() as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(dims.height() as i32).to_le_bytes()); // biHeight (>0 = bottom-up)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&BI_RGB.to_le_bytes()); // biCompression
    out.extend_from_slice(&(img_bytes as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant
    debug_assert_eq!(out.len(), DIB_HEADER_SIZE);

    for y in (0..h).rev() {
        let row = &pixels[y * w..(y + 1) * w];
        for px in row {
            out.extend_from_slice(&[px.blue, px.green, px.red, px.alpha]);
        }
    }
    Ok(out)
}

/// Encodes straight RGBA8 pixels into a bottom-up 32-bpp BGRA `CF_DIBV5` (`BITMAPV5HEADER`)
/// with explicit RGBA bitmasks and sRGB color space metadata.
pub(crate) fn rgba_to_dibv5(dims: PixelDimensions, pixels: &[RgbaPixel]) -> ToolkitResult<Vec<u8>> {
    let expected = usize::try_from(dims.pixel_count())
        .map_err(|_| clip_err(ErrorKind::Overflow, "win32 clipboard: DIBV5 pixel count overflow"))?;
    if pixels.len() != expected {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: RGBA buffer length mismatch"));
    }
    let w = dims.width() as usize;
    let h = dims.height() as usize;
    let img_bytes = expected
        .checked_mul(4)
        .filter(|&n| n <= MAX_PNG_BYTES)
        .ok_or_else(|| clip_err(ErrorKind::Overflow, "win32 clipboard: DIBV5 image too large"))?;

    let mut out = Vec::with_capacity(DIBV5_HEADER_SIZE + img_bytes);
    // First 40 bytes match BITMAPINFOHEADER with bV5Size = 124 and bV5Compression = BI_BITFIELDS.
    out.extend_from_slice(&(DIBV5_HEADER_SIZE as u32).to_le_bytes()); // bV5Size
    out.extend_from_slice(&(dims.width() as i32).to_le_bytes()); // bV5Width
    out.extend_from_slice(&(dims.height() as i32).to_le_bytes()); // bV5Height (bottom-up)
    out.extend_from_slice(&1u16.to_le_bytes()); // bV5Planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bV5BitCount
    out.extend_from_slice(&BI_BITFIELDS.to_le_bytes()); // bV5Compression
    out.extend_from_slice(&(img_bytes as u32).to_le_bytes()); // bV5SizeImage
    out.extend_from_slice(&0i32.to_le_bytes()); // bV5XPelsPerMeter
    out.extend_from_slice(&0i32.to_le_bytes()); // bV5YPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // bV5ClrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // bV5ClrImportant
    // V4/V5 masks + color space (bytes 40..124).
    out.extend_from_slice(&0x00FF_0000u32.to_le_bytes()); // bV5RedMask
    out.extend_from_slice(&0x0000_FF00u32.to_le_bytes()); // bV5GreenMask
    out.extend_from_slice(&0x0000_00FFu32.to_le_bytes()); // bV5BlueMask
    out.extend_from_slice(&0xFF00_0000u32.to_le_bytes()); // bV5AlphaMask
    out.extend_from_slice(&LCS_SRGB.to_le_bytes()); // bV5CSType ('sRGB')
    out.extend_from_slice(&[0u8; 36]); // bV5Endpoints (CIEXYZTRIPLE)
    out.extend_from_slice(&0u32.to_le_bytes()); // bV5GammaRed
    out.extend_from_slice(&0u32.to_le_bytes()); // bV5GammaGreen
    out.extend_from_slice(&0u32.to_le_bytes()); // bV5GammaBlue
    out.extend_from_slice(&LCS_GM_IMAGES.to_le_bytes()); // bV5Intent
    out.extend_from_slice(&0u32.to_le_bytes()); // bV5ProfileData
    out.extend_from_slice(&0u32.to_le_bytes()); // bV5ProfileSize
    out.extend_from_slice(&0u32.to_le_bytes()); // bV5Reserved
    debug_assert_eq!(out.len(), DIBV5_HEADER_SIZE);

    for y in (0..h).rev() {
        let row = &pixels[y * w..(y + 1) * w];
        for px in row {
            out.extend_from_slice(&[px.blue, px.green, px.red, px.alpha]);
        }
    }
    Ok(out)
}

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_i32_le(buf: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn extract_masked_u8(word: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max_val = mask >> shift;
    if max_val == 0 {
        return 0;
    }
    let raw = (word & mask) >> shift;
    if max_val == 255 {
        raw as u8
    } else {
        ((u64::from(raw) * 255 + u64::from(max_val) / 2) / u64::from(max_val)) as u8
    }
}

/// Decodes a `CF_DIB` (`BITMAPINFOHEADER`) or `CF_DIBV5` (`BITMAPV5HEADER`) buffer (24-bpp or
/// 32-bpp, top-down or bottom-up, `BI_RGB` or `BI_BITFIELDS`) into straight `RgbaPixel`s.
pub(crate) fn dib_to_rgba(dib: &[u8]) -> ToolkitResult<(PixelDimensions, Vec<RgbaPixel>)> {
    if dib.len() < DIB_HEADER_SIZE {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: truncated DIB header"));
    }
    let hdr_size = read_u32_le(dib, 0) as usize;
    if hdr_size < DIB_HEADER_SIZE || hdr_size > dib.len() {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: invalid DIB header size"));
    }
    let raw_w = read_i32_le(dib, 4);
    let raw_h = read_i32_le(dib, 8);
    if raw_w <= 0 || raw_h == 0 || raw_h == i32::MIN {
        return Err(clip_err(ErrorKind::InvalidGeometry, "win32 clipboard: invalid DIB dimensions"));
    }
    let width = raw_w as u32;
    let top_down = raw_h < 0;
    let height = raw_h.unsigned_abs();
    let dims = PixelDimensions::new(width, height)?;
    let planes = read_u16_le(dib, 12);
    let bit_count = read_u16_le(dib, 14);
    let compression = read_u32_le(dib, 16);
    let clr_used = read_u32_le(dib, 32) as usize;

    if planes != 1 || !matches!(bit_count, 24 | 32) {
        return Err(clip_err(ErrorKind::Unsupported, "win32 clipboard: unsupported DIB bit depth"));
    }
    if !matches!(compression, BI_RGB | BI_BITFIELDS) {
        return Err(clip_err(ErrorKind::Unsupported, "win32 clipboard: unsupported DIB compression"));
    }

    // Determine channel masks and pixel data offset.
    let (mut r_mask, mut g_mask, mut b_mask, mut a_mask) =
        (0x00FF_0000u32, 0x0000_FF00u32, 0x0000_00FFu32, 0xFF00_0000u32);
    let mut pixel_offset = hdr_size;
    if compression == BI_BITFIELDS {
        if hdr_size == DIB_HEADER_SIZE {
            if dib.len() < DIB_HEADER_SIZE + 12 {
                return Err(clip_err(
                    ErrorKind::InvalidArgument,
                    "win32 clipboard: truncated BI_BITFIELDS masks",
                ));
            }
            r_mask = read_u32_le(dib, 40);
            g_mask = read_u32_le(dib, 44);
            b_mask = read_u32_le(dib, 48);
            a_mask = !(r_mask | g_mask | b_mask);
            pixel_offset += 12;
        } else if hdr_size >= 52 {
            r_mask = read_u32_le(dib, 40);
            g_mask = read_u32_le(dib, 44);
            b_mask = read_u32_le(dib, 48);
            a_mask = if hdr_size >= 56 { read_u32_le(dib, 52) } else { !(r_mask | g_mask | b_mask) };
        }
    }
    pixel_offset = pixel_offset
        .checked_add(clr_used.saturating_mul(4))
        .ok_or_else(|| clip_err(ErrorKind::Overflow, "win32 clipboard: DIB palette overflow"))?;

    let w = width as usize;
    let h = height as usize;
    let row_stride = if bit_count == 32 {
        w.checked_mul(4)
    } else {
        w.checked_mul(3).and_then(|v| v.checked_add(3)).map(|v| v & !3)
    }
    .ok_or_else(|| clip_err(ErrorKind::Overflow, "win32 clipboard: DIB stride overflow"))?;
    let total_src = row_stride
        .checked_mul(h)
        .ok_or_else(|| clip_err(ErrorKind::Overflow, "win32 clipboard: DIB size overflow"))?;
    let pixel_count = w
        .checked_mul(h)
        .filter(|&n| n.saturating_mul(4) <= MAX_PNG_BYTES)
        .ok_or_else(|| clip_err(ErrorKind::Overflow, "win32 clipboard: DIB exceeds image limit"))?;
    if pixel_offset.checked_add(total_src).is_none_or(|end| end > dib.len()) {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: truncated DIB pixels"));
    }

    let mut pixels = vec![RgbaPixel::TRANSPARENT; pixel_count];
    let mut any_nonzero_alpha = false;
    for y in 0..h {
        let src_y = if top_down { y } else { h - 1 - y };
        let src_row = &dib[pixel_offset + src_y * row_stride..pixel_offset + (src_y + 1) * row_stride];
        let dst_row = &mut pixels[y * w..(y + 1) * w];
        if bit_count == 24 {
            for x in 0..w {
                let b = src_row[x * 3];
                let g = src_row[x * 3 + 1];
                let r = src_row[x * 3 + 2];
                dst_row[x] = RgbaPixel::new(r, g, b, 255);
            }
            any_nonzero_alpha = true;
        } else if compression == BI_RGB {
            for x in 0..w {
                let b = src_row[x * 4];
                let g = src_row[x * 4 + 1];
                let r = src_row[x * 4 + 2];
                let a = src_row[x * 4 + 3];
                if a != 0 {
                    any_nonzero_alpha = true;
                }
                dst_row[x] = RgbaPixel::new(r, g, b, a);
            }
        } else {
            for x in 0..w {
                let word = read_u32_le(src_row, x * 4);
                let r = extract_masked_u8(word, r_mask);
                let g = extract_masked_u8(word, g_mask);
                let b = extract_masked_u8(word, b_mask);
                let a = if a_mask != 0 { extract_masked_u8(word, a_mask) } else { 255 };
                if a != 0 {
                    any_nonzero_alpha = true;
                }
                dst_row[x] = RgbaPixel::new(r, g, b, a);
            }
        }
    }

    // Legacy GDI apps writing 32-bpp BI_RGB leave the 4th reserved byte as 0 for opaque images.
    if bit_count == 32 && compression == BI_RGB && !any_nonzero_alpha {
        for px in &mut pixels {
            px.alpha = 255;
        }
    }

    Ok((dims, pixels))
}

/// Converts PNG bytes (`image/png`) into a `CF_DIB` payload.
pub(crate) fn png_to_dib(png: &[u8]) -> ToolkitResult<Vec<u8>> {
    let decoded = decode_png_rgba(png, PngDecodeOptions::pixbuf())?;
    rgba_to_dib(decoded.dimensions(), decoded.pixels())
}

/// Converts PNG bytes (`image/png`) into a `CF_DIBV5` payload.
pub(crate) fn png_to_dibv5(png: &[u8]) -> ToolkitResult<Vec<u8>> {
    let decoded = decode_png_rgba(png, PngDecodeOptions::pixbuf())?;
    rgba_to_dibv5(decoded.dimensions(), decoded.pixels())
}

/// Converts a `CF_DIB` or `CF_DIBV5` payload into PNG bytes (`image/png`).
pub(crate) fn dib_to_png(dib: &[u8]) -> ToolkitResult<Vec<u8>> {
    let (dims, pixels) = dib_to_rgba(dib)?;
    let encoded = encode_png_rgba(dims, &pixels, RgbProfile::Srgb, PngEncodeOptions::default())?;
    Ok(encoded.into_bytes())
}

/// Encodes a slice of native file paths into a Win32 `CF_HDROP` (`DROPFILES` + UTF-16LE
/// double-NUL-terminated list) payload.
pub(crate) fn encode_cf_hdrop(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DROPFILES_HEADER_SIZE + paths.len() * 64 + 4);
    out.extend_from_slice(&(DROPFILES_HEADER_SIZE as u32).to_le_bytes()); // pFiles = 20
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0i32.to_le_bytes()); // fNC = FALSE
    out.extend_from_slice(&1i32.to_le_bytes()); // fWide = TRUE (UTF-16LE)
    debug_assert_eq!(out.len(), DROPFILES_HEADER_SIZE);

    for path in paths {
        if path.is_empty() {
            continue;
        }
        for unit in path.encode_utf16().filter(|&u| u != 0) {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    // Double-NUL list terminator.
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Decodes a Win32 `CF_HDROP` (`DROPFILES` + UTF-16LE or ANSI double-NUL file list) into paths.
pub(crate) fn decode_cf_hdrop(bytes: &[u8]) -> ToolkitResult<Vec<String>> {
    if bytes.len() < DROPFILES_HEADER_SIZE {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: truncated DROPFILES header"));
    }
    let offset = read_u32_le(bytes, 0) as usize;
    let f_wide = read_i32_le(bytes, 16) != 0;
    if offset < DROPFILES_HEADER_SIZE || offset > bytes.len() {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: invalid DROPFILES offset"));
    }
    let payload = &bytes[offset..];
    let mut paths = Vec::new();
    if f_wide {
        let mut cur = Vec::new();
        for chunk in payload.chunks_exact(2) {
            let u = u16::from_le_bytes([chunk[0], chunk[1]]);
            if u == 0 {
                if cur.is_empty() {
                    break;
                }
                paths.push(String::from_utf16_lossy(&cur));
                cur.clear();
            } else {
                cur.push(u);
            }
        }
        if !cur.is_empty() {
            paths.push(String::from_utf16_lossy(&cur));
        }
    } else {
        for part in payload.split(|&b| b == 0) {
            if part.is_empty() {
                break;
            }
            paths.push(String::from_utf8_lossy(part).into_owned());
        }
    }
    Ok(paths)
}

fn percent_encode_uri_path(path: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &b in path.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/' | b':' | b'@' | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=');
        if unreserved {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
}

fn percent_decode_bytes(input: &str) -> Vec<u8> {
    let hex_val = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%'
            && i + 2 < raw.len()
            && let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

/// Converts a single Windows (or POSIX) path into an RFC 8089 `file://` URI.
pub(crate) fn path_to_file_uri(path: &str) -> String {
    let trimmed = path.trim();
    if let Some(unc) = trimmed.strip_prefix(r"\\") {
        let slashed = unc.replace('\\', "/");
        let mut out = String::from("file://");
        percent_encode_uri_path(&slashed, &mut out);
        return out;
    }
    let slashed = trimmed.replace('\\', "/");
    let mut out = String::from("file://");
    if !slashed.starts_with('/') {
        out.push('/');
    }
    percent_encode_uri_path(&slashed, &mut out);
    out
}

/// Converts an RFC 8089 `file://` URI into a Windows native path (e.g. `file:///C:/foo%20bar`
/// -> `C:\foo bar`, `file://server/share/a` -> `\\server\share\a`).
pub(crate) fn file_uri_to_windows_path(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let rest = trimmed
        .strip_prefix("file://")
        .or_else(|| trimmed.strip_prefix("FILE://"))?;
    let (authority, path_part) = if let Some(after_slash) = rest.strip_prefix('/') {
        ("", after_slash)
    } else if let Some((host, tail)) = rest.split_once('/') {
        if host.eq_ignore_ascii_case("localhost") {
            ("", tail)
        } else {
            (host, tail)
        }
    } else {
        return None;
    };

    let decoded_path = String::from_utf8_lossy(&percent_decode_bytes(path_part)).into_owned();
    if !authority.is_empty() {
        let decoded_host_bytes = percent_decode_bytes(authority);
        let decoded_host = String::from_utf8_lossy(&decoded_host_bytes);
        let win_tail = decoded_path.replace('/', "\\");
        return Some(format!(r"\\{decoded_host}\{win_tail}"));
    }

    // Drive letter path (`C:/...` or `/C:/...` or `C|/...`).
    let stripped = decoded_path.strip_prefix('/').unwrap_or(&decoded_path);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && (bytes[1] == b':' || bytes[1] == b'|') {
        let mut win = String::with_capacity(stripped.len());
        win.push(bytes[0] as char);
        win.push(':');
        win.push_str(&stripped[2..].replace('/', "\\"));
        return Some(win);
    }

    // Fallback POSIX-style path.
    Some(format!("/{}", stripped))
}

/// Converts a `CF_HDROP` payload into an RFC 2483 `text/uri-list` payload (`\r\n`-separated).
pub(crate) fn hdrop_to_uri_list(hdrop: &[u8]) -> ToolkitResult<Vec<u8>> {
    let paths = decode_cf_hdrop(hdrop)?;
    let mut out = String::new();
    for path in paths {
        out.push_str(&path_to_file_uri(&path));
        out.push_str("\r\n");
    }
    Ok(out.into_bytes())
}

/// Converts an RFC 2483 `text/uri-list` payload into a `CF_HDROP` payload.
pub(crate) fn uri_list_to_hdrop(uri_list: &[u8]) -> ToolkitResult<Vec<u8>> {
    let text = std::str::from_utf8(uri_list)
        .map_err(|_| clip_err(ErrorKind::InvalidText, "win32 clipboard: invalid UTF-8 in text/uri-list"))?;
    let mut paths = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(p) = file_uri_to_windows_path(trimmed) {
            paths.push(p);
        }
    }
    if paths.is_empty() {
        return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: no file:// URIs in list"));
    }
    Ok(encode_cf_hdrop(&paths))
}

// ============================================================================
// Deterministic / native Win32 format registry
// ============================================================================

/// Canonicalizes HexTk / X11 / Wayland MIME aliases into a normalized lowercase MIME key.
pub(crate) fn canonical_mime(mime: &str) -> String {
    match mime.trim() {
        "UTF8_STRING" | "COMPOUND_TEXT" | "TEXT" | "STRING" | "text/plain" | "text/plain;charset=utf-8" => {
            "text/plain;charset=utf-8".to_owned()
        }
        other => other.to_ascii_lowercase(),
    }
}

/// Bidirectional registry mapping Win32 clipboard format IDs <-> MIME strings.
///
/// Uses `RegisterClipboardFormatW` on Windows and deterministic `0xC000+` IDs on non-Windows
/// so pure-Rust and headless tests exercise the exact same dispatch table.
#[derive(Debug)]
pub(crate) struct Win32FormatRegistry {
    html_format_id: u32,
    png_format_id: u32,
    rtf_format_id: u32,
    next_synthetic_id: u32,
    mime_to_id: HashMap<String, u32>,
    id_to_mime: BTreeMap<u32, String>,
}

impl Default for Win32FormatRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl Win32FormatRegistry {
    pub(crate) fn new() -> Self {
        let mut reg = Self {
            html_format_id: 0,
            png_format_id: 0,
            rtf_format_id: 0,
            next_synthetic_id: FIRST_SYNTHETIC_FORMAT_ID,
            mime_to_id: HashMap::new(),
            id_to_mime: BTreeMap::new(),
        };
        reg.html_format_id = reg.register_name("HTML Format");
        reg.png_format_id = reg.register_name("PNG");
        reg.rtf_format_id = reg.register_name("Rich Text Format");
        reg.mime_to_id.insert("text/html".into(), reg.html_format_id);
        reg.id_to_mime.insert(reg.html_format_id, "text/html".into());
        reg.mime_to_id.insert("image/png".into(), reg.png_format_id);
        reg.id_to_mime.insert(reg.png_format_id, "image/png".into());
        reg.mime_to_id.insert("text/rtf".into(), reg.rtf_format_id);
        reg.id_to_mime.insert(reg.rtf_format_id, "text/rtf".into());
        reg
    }

    fn register_name(&mut self, name: &str) -> u32 {
        #[cfg(target_os = "windows")]
        if let Some(id) = native_clipboard::register_format(name) {
            return id;
        }
        #[cfg(not(target_os = "windows"))]
        let _ = name;
        let id = self.next_synthetic_id;
        self.next_synthetic_id = self.next_synthetic_id.saturating_add(1);
        id
    }

    pub(crate) fn html_format_id(&self) -> u32 {
        self.html_format_id
    }

    pub(crate) fn png_format_id(&self) -> u32 {
        self.png_format_id
    }

    /// Registers (or retrieves) the Win32 format ID(s) to advertise for a MIME type.
    ///
    /// For `image/png`, advertises `"PNG"`, `CF_DIBV5`, and `CF_DIB` so both modern apps
    /// (Chromium, Electron, Figma) and legacy Win32 apps (Paint, WordPad) can paste seamlessly.
    pub(crate) fn format_ids_for_mime(&mut self, mime: &str) -> Vec<u32> {
        let canon = canonical_mime(mime);
        match canon.as_str() {
            "text/plain;charset=utf-8" => vec![CF_UNICODETEXT],
            "text/html" => vec![self.html_format_id],
            "image/png" => vec![self.png_format_id, CF_DIBV5, CF_DIB],
            "image/bmp" => vec![CF_DIB],
            "text/uri-list" => vec![CF_HDROP],
            _ => {
                if let Some(&id) = self.mime_to_id.get(&canon) {
                    return vec![id];
                }
                let id = self.register_name(&canon);
                self.mime_to_id.insert(canon.clone(), id);
                self.id_to_mime.insert(id, canon);
                vec![id]
            }
        }
    }

    /// Classifies a Win32 clipboard format ID into a `Win32ClipboardFormat`.
    pub(crate) fn classify_format(&mut self, format_id: u32) -> Option<Win32ClipboardFormat> {
        match format_id {
            CF_UNICODETEXT => Some(Win32ClipboardFormat::UnicodeText),
            CF_DIB => Some(Win32ClipboardFormat::Dib),
            CF_DIBV5 => Some(Win32ClipboardFormat::DibV5),
            CF_HDROP => Some(Win32ClipboardFormat::HDrop),
            id if id == self.html_format_id => Some(Win32ClipboardFormat::Html),
            id if id == self.png_format_id => Some(Win32ClipboardFormat::Png),
            id => {
                if let Some(mime) = self.id_to_mime.get(&id).cloned() {
                    return Some(Win32ClipboardFormat::Custom { format_id: id, mime });
                }
                #[cfg(target_os = "windows")]
                if let Some(name) = native_clipboard::format_name(id) {
                    let mime = if name.eq_ignore_ascii_case("HTML Format") {
                        return Some(Win32ClipboardFormat::Html);
                    } else if name.eq_ignore_ascii_case("PNG") {
                        return Some(Win32ClipboardFormat::Png);
                    } else if name.eq_ignore_ascii_case("Rich Text Format") {
                        "text/rtf".to_owned()
                    } else {
                        name
                    };
                    self.id_to_mime.insert(id, mime.clone());
                    self.mime_to_id.entry(mime.to_ascii_lowercase()).or_insert(id);
                    return Some(Win32ClipboardFormat::Custom { format_id: id, mime });
                }
                None
            }
        }
    }

    /// Encodes a MIME payload into the wire bytes expected by Win32 format `format_id`.
    pub(crate) fn encode_for_format(
        &mut self,
        format_id: u32,
        mime: &str,
        payload: &[u8],
    ) -> ToolkitResult<Vec<u8>> {
        match self.classify_format(format_id) {
            Some(Win32ClipboardFormat::UnicodeText) => {
                let text = String::from_utf8_lossy(payload);
                Ok(encode_cf_unicodetext(&text))
            }
            Some(Win32ClipboardFormat::Html) => {
                let html = String::from_utf8_lossy(payload);
                Ok(encode_cf_html(&html))
            }
            Some(Win32ClipboardFormat::Png) => Ok(payload.to_vec()),
            Some(Win32ClipboardFormat::Dib) => {
                if canonical_mime(mime) == "image/bmp" {
                    Ok(payload.to_vec())
                } else {
                    png_to_dib(payload)
                }
            }
            Some(Win32ClipboardFormat::DibV5) => png_to_dibv5(payload),
            Some(Win32ClipboardFormat::HDrop) => uri_list_to_hdrop(payload),
            Some(Win32ClipboardFormat::Custom { .. }) => Ok(payload.to_vec()),
            None => Err(clip_msg(
                ErrorKind::Unsupported,
                format!("win32 clipboard: unknown target format 0x{format_id:x}"),
            )),
        }
    }

    /// Decodes Win32 clipboard bytes of `format_id` into canonical MIME payload bytes.
    pub(crate) fn decode_from_format(
        &mut self,
        format_id: u32,
        raw: &[u8],
    ) -> ToolkitResult<Vec<u8>> {
        match self.classify_format(format_id) {
            Some(Win32ClipboardFormat::UnicodeText) => Ok(decode_cf_unicodetext(raw).into_bytes()),
            Some(Win32ClipboardFormat::Html) => Ok(decode_cf_html(raw)?.into_bytes()),
            Some(Win32ClipboardFormat::Png) => Ok(raw.to_vec()),
            Some(Win32ClipboardFormat::Dib | Win32ClipboardFormat::DibV5) => dib_to_png(raw),
            Some(Win32ClipboardFormat::HDrop) => hdrop_to_uri_list(raw),
            Some(Win32ClipboardFormat::Custom { .. }) => Ok(raw.to_vec()),
            None => Err(clip_msg(
                ErrorKind::Unsupported,
                format!("win32 clipboard: unsupported source format 0x{format_id:x}"),
            )),
        }
    }
}

// ============================================================================
// Thread-safe Win32ClipboardBridge (delayed rendering + live change listener)
// ============================================================================

struct DelayedRenderEntry {
    mime: String,
    rendered: bool,
}

struct Win32ClipboardShared {
    registry: Win32FormatRegistry,
    owner_hwnd: usize,
    listener_attached: bool,
    owns_selection: bool,
    local_generation: u64,
    last_sequence: u32,
    local_mimes: Vec<String>,
    local_payloads: HashMap<String, Vec<u8>>,
    local_provider: Option<Win32RenderProvider>,
    local_lost: Option<Win32LostHandler>,
    /// Delayed rendering table mapping native Win32 format ID -> source MIME type.
    delayed_formats: BTreeMap<u32, DelayedRenderEntry>,
    /// Cached external offer (used on non-Windows / headless tests and for quick diffing).
    external_mimes: Vec<String>,
    external_formats: Vec<u32>,
    external_payloads: HashMap<u32, Vec<u8>>,
    next_listener_id: u64,
    listeners: Vec<(u64, Win32ClipboardListener)>,
    pending_events: VecDeque<Win32ClipboardEvent>,
}

impl Default for Win32ClipboardShared {
    fn default() -> Self {
        Self {
            registry: Win32FormatRegistry::new(),
            owner_hwnd: 0,
            listener_attached: false,
            owns_selection: false,
            local_generation: 0,
            last_sequence: 0,
            local_mimes: Vec::new(),
            local_payloads: HashMap::new(),
            local_provider: None,
            local_lost: None,
            delayed_formats: BTreeMap::new(),
            external_mimes: Vec::new(),
            external_formats: Vec::new(),
            external_payloads: HashMap::new(),
            next_listener_id: 1,
            listeners: Vec::new(),
            pending_events: VecDeque::new(),
        }
    }
}

/// Thread-safe bridge connecting HexTk's `Clipboard` runtime to the native Win32 clipboard,
/// delayed rendering (`WM_RENDERFORMAT` / `WM_RENDERALLFORMATS`), and live change listener
/// (`AddClipboardFormatListener` / `WM_CLIPBOARDUPDATE`).
#[derive(Clone, Default)]
pub(crate) struct Win32ClipboardBridge {
    inner: Arc<Mutex<Win32ClipboardShared>>,
}

impl Win32ClipboardBridge {
    fn lock(&self) -> MutexGuard<'_, Win32ClipboardShared> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit_event(state: &mut Win32ClipboardShared, event: Win32ClipboardEvent) -> Vec<Win32ClipboardListener> {
        state.pending_events.push_back(event);
        state.listeners.iter().map(|(_, cb)| Arc::clone(cb)).collect()
    }

    /// Returns the currently attached Win32 owner/listener `HWND`, if any.
    pub(crate) fn owner_hwnd(&self) -> Option<usize> {
        let hwnd = self.lock().owner_hwnd;
        (hwnd != 0).then_some(hwnd)
    }

    /// Attaches a Win32 owner/listener `HWND` and registers `AddClipboardFormatListener`.
    pub(crate) fn attach_window(&self, hwnd: usize) -> ToolkitResult<()> {
        if hwnd == 0 {
            return Err(clip_err(ErrorKind::InvalidArgument, "win32 clipboard: null HWND"));
        }
        #[cfg(target_os = "windows")]
        native_clipboard::add_format_listener(hwnd)?;
        let mut s = self.lock();
        s.owner_hwnd = hwnd;
        s.listener_attached = true;
        Ok(())
    }

    /// Detaches the Win32 `HWND` and calls `RemoveClipboardFormatListener`.
    pub(crate) fn detach_window(&self, hwnd: usize) {
        let should_remove = {
            let mut s = self.lock();
            if s.owner_hwnd == hwnd && s.listener_attached {
                s.listener_attached = false;
                s.owner_hwnd = 0;
                true
            } else {
                false
            }
        };
        if should_remove {
            #[cfg(target_os = "windows")]
            native_clipboard::remove_format_listener(hwnd);
        }
    }

    /// Registers a live listener notified on `WM_CLIPBOARDUPDATE`, ownership loss, and
    /// delayed render requests. Returns a subscription ID for `unsubscribe_changes`.
    pub(crate) fn subscribe_changes(&self, listener: Win32ClipboardListener) -> u64 {
        let mut s = self.lock();
        let id = s.next_listener_id;
        s.next_listener_id = s.next_listener_id.saturating_add(1);
        s.listeners.push((id, listener));
        id
    }

    /// Removes a previously registered live change listener.
    pub(crate) fn unsubscribe_changes(&self, id: u64) -> bool {
        let mut s = self.lock();
        let before = s.listeners.len();
        s.listeners.retain(|(lid, _)| *lid != id);
        s.listeners.len() != before
    }

    /// Drains queued `Win32ClipboardEvent` notifications.
    pub(crate) fn drain_events(&self) -> Vec<Win32ClipboardEvent> {
        self.lock().pending_events.drain(..).collect()
    }

    pub(crate) fn owns_selection(&self) -> bool {
        self.lock().owns_selection
    }

    pub(crate) fn has_attached_window(&self) -> bool {
        let s = self.lock();
        s.owner_hwnd != 0 && s.listener_attached
    }

    pub(crate) fn owns_generation(&self, generation: u64) -> bool {
        let s = self.lock();
        s.owns_selection && s.local_generation == generation
    }

    /// Returns a snapshot of the current clipboard offer (local or external).
    pub(crate) fn current_offer(&self) -> Win32ClipboardOffer {
        let s = self.lock();
        if s.owns_selection {
            Win32ClipboardOffer {
                generation: s.local_generation,
                sequence: s.last_sequence,
                owned_locally: true,
                mimes: s.local_mimes.clone(),
                native_formats: s.delayed_formats.keys().copied().collect(),
            }
        } else {
            Win32ClipboardOffer {
                generation: 0,
                sequence: s.last_sequence,
                owned_locally: false,
                mimes: s.external_mimes.clone(),
                native_formats: s.external_formats.clone(),
            }
        }
    }

    /// Returns the MIME types currently available on the clipboard.
    pub(crate) fn available_mimes(&self) -> Vec<String> {
        {
            let s = self.lock();
            if s.owns_selection {
                return s.local_mimes.clone();
            }
        }
        #[cfg(target_os = "windows")]
        {
            let hwnd = self.lock().owner_hwnd;
            if let Ok(ids) = native_clipboard::enumerate_formats(hwnd) {
                let mut s = self.lock();
                let mimes = Self::mimes_from_format_ids(&mut s.registry, &ids);
                s.external_formats = ids;
                s.external_mimes = mimes.clone();
                return mimes;
            }
        }
        self.lock().external_mimes.clone()
    }

    fn mimes_from_format_ids(registry: &mut Win32FormatRegistry, ids: &[u32]) -> Vec<String> {
        let mut mimes = Vec::new();
        let mut push_unique = |m: &str| {
            if !mimes.iter().any(|existing: &String| existing.eq_ignore_ascii_case(m)) {
                mimes.push(m.to_owned());
            }
        };
        for &id in ids {
            if let Some(fmt) = registry.classify_format(id) {
                match fmt {
                    Win32ClipboardFormat::UnicodeText => {
                        push_unique("text/plain;charset=utf-8");
                        push_unique("text/plain");
                        push_unique("UTF8_STRING");
                        push_unique("STRING");
                    }
                    Win32ClipboardFormat::Html => push_unique("text/html"),
                    Win32ClipboardFormat::Png | Win32ClipboardFormat::Dib | Win32ClipboardFormat::DibV5 => {
                        push_unique("image/png");
                    }
                    Win32ClipboardFormat::HDrop => push_unique("text/uri-list"),
                    Win32ClipboardFormat::Custom { mime, .. } => push_unique(&mime),
                }
            }
        }
        mimes
    }

    /// Claims clipboard ownership with either delayed rendering (`delayed = true`, placing NULL
    /// handles via `SetClipboardData` and rendering lazily on `WM_RENDERFORMAT`) or eager
    /// pre-populated payloads.
    pub(crate) fn set_local_offer(
        &self,
        mimes: Vec<String>,
        delayed: bool,
        eager_payloads: HashMap<String, Vec<u8>>,
        provider: Option<Win32RenderProvider>,
        lost_handler: Option<Win32LostHandler>,
    ) -> ToolkitResult<u64> {
        let (generation, hwnd, format_plan, encoded_eager) = {
            let mut s = self.lock();
            s.local_generation = s.local_generation.saturating_add(1).max(1);
            let generation = s.local_generation;
            let mut canonical_mimes = Vec::new();
            let mut delayed_map = BTreeMap::new();
            let mut format_ids = Vec::new();

            for mime in &mimes {
                let canon = canonical_mime(mime);
                if !canonical_mimes.iter().any(|m| m == &canon) {
                    canonical_mimes.push(canon.clone());
                }
                for fmt_id in s.registry.format_ids_for_mime(&canon) {
                    if let std::collections::btree_map::Entry::Vacant(e) = delayed_map.entry(fmt_id) {
                        e.insert(DelayedRenderEntry {
                            mime: canon.clone(),
                            rendered: !delayed,
                        });
                        format_ids.push((fmt_id, canon.clone()));
                    }
                }
            }

            let mut encoded_eager = Vec::new();
            if !delayed {
                for &(fmt_id, ref canon) in &format_ids {
                    if let Some(raw_mime_bytes) = eager_payloads.get(canon)
                        && let Ok(wire) = s.registry.encode_for_format(fmt_id, canon, raw_mime_bytes)
                    {
                        encoded_eager.push((fmt_id, wire));
                    }
                }
            }

            s.local_mimes = canonical_mimes;
            s.local_payloads = eager_payloads;
            s.local_provider = provider;
            s.local_lost = lost_handler;
            s.delayed_formats = delayed_map;
            s.owns_selection = true;
            s.last_sequence = s.last_sequence.wrapping_add(1);
            (generation, s.owner_hwnd, format_ids, encoded_eager)
        };

        #[cfg(target_os = "windows")]
        {
            if delayed {
                let ids: Vec<u32> = format_plan.iter().map(|(id, _)| *id).collect();
                native_clipboard::claim_delayed(hwnd, &ids)?;
            } else {
                native_clipboard::claim_eager(hwnd, &encoded_eager)?;
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (hwnd, format_plan, encoded_eager);

        Ok(generation)
    }

    /// Releases local clipboard ownership (and empties the OS clipboard if we own it).
    pub(crate) fn release_local_selection(&self) -> ToolkitResult<()> {
        let (was_owner, hwnd) = {
            let mut s = self.lock();
            let was = s.owns_selection;
            s.owns_selection = false;
            s.local_generation = s.local_generation.saturating_add(1);
            s.local_mimes.clear();
            s.local_payloads.clear();
            s.local_provider = None;
            s.local_lost = None;
            s.delayed_formats.clear();
            (was, s.owner_hwnd)
        };
        #[cfg(target_os = "windows")]
        if was_owner {
            let _ = native_clipboard::empty_if_owner(hwnd);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (was_owner, hwnd);
        Ok(())
    }

    /// Handles a delayed-rendering request (`WM_RENDERFORMAT` with `wparam == format_id`).
    ///
    /// Renders the requested format lazily through the registered provider, encodes it to the
    /// native Win32 wire layout, and (on Windows) commits it directly via `SetClipboardData`
    /// without calling `OpenClipboard`/`CloseClipboard` (per Win32 `WM_RENDERFORMAT` contract).
    /// Returns the encoded Win32 wire bytes on success.
    pub(crate) fn handle_render_format(&self, format_id: u32) -> ToolkitResult<Vec<u8>> {
        let (generation, mime, cached, provider, event, listeners) = {
            let mut s = self.lock();
            if !s.owns_selection {
                return Err(clip_err(
                    ErrorKind::Unavailable,
                    "win32 clipboard: render requested while not owner",
                ));
            }
            let Some(entry) = s.delayed_formats.get(&format_id) else {
                return Err(clip_err(
                    ErrorKind::NotFound,
                    "win32 clipboard: format not registered for delayed rendering",
                ));
            };
            let mime = entry.mime.clone();
            let generation = s.local_generation;
            let cached = s.local_payloads.get(&mime).cloned();
            let provider = s.local_provider.clone();
            let ev = Win32ClipboardEvent::RenderFormatRequested {
                generation,
                format_id,
                mime: mime.clone(),
            };
            let listeners = Self::emit_event(&mut s, ev.clone());
            (generation, mime, cached, provider, ev, listeners)
        };
        for cb in listeners {
            cb(&event);
        }

        let mime_bytes = if let Some(bytes) = cached {
            bytes
        } else if let Some(prov) = provider {
            prov(&mime)?
        } else {
            return Err(clip_err(
                ErrorKind::Unavailable,
                "win32 clipboard: no delayed render provider registered",
            ));
        };

        let wire = {
            let mut s = self.lock();
            if !s.owns_selection || s.local_generation != generation {
                return Err(clip_err(
                    ErrorKind::Stale,
                    "win32 clipboard: ownership changed during delayed render",
                ));
            }
            let wire = s.registry.encode_for_format(format_id, &mime, &mime_bytes)?;
            if let Some(entry) = s.delayed_formats.get_mut(&format_id) {
                entry.rendered = true;
            }
            s.local_payloads.entry(mime).or_insert(mime_bytes);
            wire
        };

        #[cfg(target_os = "windows")]
        native_clipboard::set_data_already_open(format_id, &wire)?;

        Ok(wire)
    }

    /// Handles `WM_RENDERALLFORMATS` (sent before the clipboard-owning window is destroyed).
    /// Renders all unrendered delayed formats so clipboard contents survive window closure.
    pub(crate) fn handle_render_all_formats(&self) -> ToolkitResult<usize> {
        let (unrendered_ids, hwnd, event, listeners) = {
            let mut s = self.lock();
            if !s.owns_selection {
                return Ok(0);
            }
            let ids: Vec<u32> = s
                .delayed_formats
                .iter()
                .filter(|(_, e)| !e.rendered)
                .map(|(&id, _)| id)
                .collect();
            let ev = Win32ClipboardEvent::RenderAllFormatsRequested {
                generation: s.local_generation,
            };
            let listeners = Self::emit_event(&mut s, ev.clone());
            (ids, s.owner_hwnd, ev, listeners)
        };
        for cb in listeners {
            cb(&event);
        }
        if unrendered_ids.is_empty() {
            return Ok(0);
        }

        let mut rendered_payloads = Vec::with_capacity(unrendered_ids.len());
        for fmt_id in unrendered_ids {
            // Render bytes first without holding the OS clipboard open across provider calls.
            let (mime, cached, provider) = {
                let s = self.lock();
                let Some(entry) = s.delayed_formats.get(&fmt_id) else {
                    continue;
                };
                (
                    entry.mime.clone(),
                    s.local_payloads.get(&entry.mime).cloned(),
                    s.local_provider.clone(),
                )
            };
            let mime_bytes = if let Some(b) = cached {
                b
            } else if let Some(prov) = provider {
                match prov(&mime) {
                    Ok(b) => b,
                    Err(_) => continue,
                }
            } else {
                continue;
            };
            let mut s = self.lock();
            if let Ok(wire) = s.registry.encode_for_format(fmt_id, &mime, &mime_bytes) {
                if let Some(entry) = s.delayed_formats.get_mut(&fmt_id) {
                    entry.rendered = true;
                }
                rendered_payloads.push((fmt_id, wire));
            }
        }

        #[cfg(target_os = "windows")]
        if !rendered_payloads.is_empty() {
            native_clipboard::render_all_into_open_clipboard(hwnd, &rendered_payloads)?;
        }
        #[cfg(not(target_os = "windows"))]
        let _ = hwnd;

        Ok(rendered_payloads.len())
    }

    /// Handles `WM_DESTROYCLIPBOARD` when another application empties the clipboard.
    pub(crate) fn on_destroy_clipboard(&self) {
        let (lost_cb, event, listeners) = {
            let mut s = self.lock();
            if !s.owns_selection {
                return;
            }
            let generation = s.local_generation;
            s.owns_selection = false;
            s.local_mimes.clear();
            s.local_payloads.clear();
            s.local_provider = None;
            s.delayed_formats.clear();
            let lost_cb = s.local_lost.take();
            let ev = Win32ClipboardEvent::OwnershipLost { generation };
            let listeners = Self::emit_event(&mut s, ev.clone());
            (lost_cb.map(|cb| (cb, generation)), ev, listeners)
        };
        if let Some((cb, generation)) = lost_cb {
            cb(generation);
        }
        for cb in listeners {
            cb(&event);
        }
    }

    /// Handles `WM_CLIPBOARDUPDATE` from the Win32 message loop, updating cached offers,
    /// retiring lost local ownership if another process took over, and fanning out
    /// `Win32ClipboardEvent::ClipboardUpdated` to all subscribers.
    pub(crate) fn on_clipboard_update(
        &self,
        sequence: u32,
        observed_formats: Option<Vec<u32>>,
        still_local_owner: Option<bool>,
    ) {
        #[cfg(target_os = "windows")]
        let (ids, owned_now, seq_now) = {
            let hwnd = self.lock().owner_hwnd;
            let seq = if sequence != 0 {
                sequence
            } else {
                native_clipboard::sequence_number()
            };
            let owned = still_local_owner.unwrap_or_else(|| native_clipboard::is_owner(hwnd));
            let fmts = observed_formats
                .or_else(|| native_clipboard::enumerate_formats(hwnd).ok())
                .unwrap_or_default();
            (fmts, owned, seq)
        };
        #[cfg(not(target_os = "windows"))]
        let (ids, owned_now, seq_now) = (
            observed_formats.unwrap_or_default(),
            still_local_owner.unwrap_or(false),
            sequence,
        );

        let mut callbacks: Vec<(Win32ClipboardEvent, Vec<Win32ClipboardListener>)> = Vec::new();
        let mut lost_hook: Option<(Win32LostHandler, u64)> = None;

        {
            let mut s = self.lock();
            s.last_sequence = seq_now;
            if s.owns_selection && !owned_now {
                let generation = s.local_generation;
                s.owns_selection = false;
                s.local_mimes.clear();
                s.local_payloads.clear();
                s.local_provider = None;
                s.delayed_formats.clear();
                lost_hook = s.local_lost.take().map(|cb| (cb, generation));
                let ev = Win32ClipboardEvent::OwnershipLost { generation };
                let ls = Self::emit_event(&mut s, ev.clone());
                callbacks.push((ev, ls));
            }
            let mimes = if s.owns_selection {
                s.local_mimes.clone()
            } else {
                let m = Self::mimes_from_format_ids(&mut s.registry, &ids);
                s.external_formats = ids;
                s.external_mimes = m.clone();
                m
            };
            let ev = Win32ClipboardEvent::ClipboardUpdated {
                sequence: seq_now,
                mimes,
                owned_locally: s.owns_selection,
            };
            let ls = Self::emit_event(&mut s, ev.clone());
            callbacks.push((ev, ls));
        }

        if let Some((cb, generation)) = lost_hook {
            cb(generation);
        }
        for (ev, ls) in callbacks {
            for cb in ls {
                cb(&ev);
            }
        }
    }

    /// Installs simulated external clipboard data (primarily for pure-Rust / headless tests).
    #[cfg(test)]
    pub(crate) fn inject_external_formats(&self, sequence: u32, formats: Vec<(u32, Vec<u8>)>) {
        let ids: Vec<u32> = formats.iter().map(|(id, _)| *id).collect();
        {
            let mut s = self.lock();
            s.external_payloads.clear();
            for (id, data) in formats {
                s.external_payloads.insert(id, data);
            }
        }
        self.on_clipboard_update(sequence, Some(ids), Some(false));
    }

    /// Reads the requested MIME type from either the active local offer or the OS clipboard.
    pub(crate) fn read_mime(&self, mime: &str) -> ToolkitResult<Vec<u8>> {
        let canon = canonical_mime(mime);

        // 1. Fast path: local ownership.
        let local_lookup = {
            let s = self.lock();
            if s.owns_selection {
                Some((s.local_payloads.get(&canon).cloned(), s.local_provider.clone()))
            } else {
                None
            }
        };
        if let Some((cached, provider)) = local_lookup {
            if let Some(bytes) = cached {
                return Ok(bytes);
            }
            if let Some(prov) = provider {
                return prov(&canon);
            }
            return Err(clip_err(ErrorKind::NotFound, "win32 clipboard: local offer lacks MIME"));
        }

        // 2. Determine candidate Win32 format IDs in preference order (e.g. PNG -> DIBV5 -> DIB).
        let (hwnd, candidates) = {
            let mut s = self.lock();
            let ids = s.registry.format_ids_for_mime(&canon);
            (s.owner_hwnd, ids)
        };

        // 3. Native Windows read.
        #[cfg(target_os = "windows")]
        {
            if let Some((fmt_id, raw)) = native_clipboard::read_first_available(hwnd, &candidates)? {
                let mut s = self.lock();
                return s.registry.decode_from_format(fmt_id, &raw);
            }
            return Err(clip_err(ErrorKind::Unavailable, "win32 clipboard: requested format unavailable"));
        }

        // 4. Non-Windows / headless fallback reads from injected external payloads.
        #[cfg(not(target_os = "windows"))]
        {
            let _ = hwnd;
            let mut s = self.lock();
            for fmt_id in candidates {
                if let Some(raw) = s.external_payloads.get(&fmt_id).cloned() {
                    return s.registry.decode_from_format(fmt_id, &raw);
                }
            }
            Err(clip_err(ErrorKind::Unavailable, "win32 clipboard: requested format unavailable"))
        }
    }
}

// ============================================================================
// Isolated Win32 native clipboard FFI (`user32.dll`, `kernel32.dll`, `shell32.dll`)
// ============================================================================

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native_clipboard {
    use super::*;
    use crate::win32::ffi::{Bool32, Dword, Handle, Hglobal, Hwnd, Uint};
    use libloading::Library;
    use std::ptr;
    use std::sync::OnceLock;

    const GMEM_MOVEABLE: Uint = 0x0002;
    const OPEN_CLIPBOARD_RETRIES: usize = 8;

    struct NativeClipboardApi {
        _user32: Library,
        _kernel32: Library,
        _shell32: Option<Library>,
        open_clipboard: unsafe extern "system" fn(Hwnd) -> Bool32,
        close_clipboard: unsafe extern "system" fn() -> Bool32,
        empty_clipboard: unsafe extern "system" fn() -> Bool32,
        get_clipboard_data: unsafe extern "system" fn(Uint) -> Handle,
        set_clipboard_data: unsafe extern "system" fn(Uint, Handle) -> Handle,
        enum_clipboard_formats: unsafe extern "system" fn(Uint) -> Uint,
        register_clipboard_format_w: unsafe extern "system" fn(*const u16) -> Uint,
        get_clipboard_format_name_w: Option<unsafe extern "system" fn(Uint, *mut u16, i32) -> i32>,
        add_clipboard_format_listener: Option<unsafe extern "system" fn(Hwnd) -> Bool32>,
        remove_clipboard_format_listener: Option<unsafe extern "system" fn(Hwnd) -> Bool32>,
        get_clipboard_sequence_number: Option<unsafe extern "system" fn() -> Dword>,
        get_clipboard_owner: Option<unsafe extern "system" fn() -> Hwnd>,
        global_alloc: unsafe extern "system" fn(Uint, usize) -> Hglobal,
        global_free: unsafe extern "system" fn(Hglobal) -> Hglobal,
        global_lock: unsafe extern "system" fn(Hglobal) -> *mut std::ffi::c_void,
        global_unlock: unsafe extern "system" fn(Hglobal) -> Bool32,
        global_size: unsafe extern "system" fn(Hglobal) -> usize,
    }

    // Function pointers loaded from process-global system DLLs are thread-safe to invoke.
    unsafe impl Send for NativeClipboardApi {}
    unsafe impl Sync for NativeClipboardApi {}

    unsafe fn sym<T: Copy>(lib: &Library, name: &'static [u8]) -> Result<T, ToolkitError> {
        unsafe { lib.get::<T>(name) }.map(|s| *s).map_err(|e| {
            clip_msg(
                ErrorKind::NotFound,
                format!("win32 clipboard: missing symbol {:?}: {e}", String::from_utf8_lossy(name)),
            )
        })
    }

    unsafe fn opt_sym<T: Copy>(lib: &Library, name: &'static [u8]) -> Option<T> {
        unsafe { lib.get::<T>(name) }.ok().map(|s| *s)
    }

    fn api() -> Result<&'static NativeClipboardApi, ToolkitError> {
        static API: OnceLock<Result<NativeClipboardApi, String>> = OnceLock::new();
        let res = API.get_or_init(|| {
            let user32 = unsafe { Library::new("user32.dll") }
                .map_err(|e| format!("user32.dll unavailable: {e}"))?;
            let kernel32 = unsafe { Library::new("kernel32.dll") }
                .map_err(|e| format!("kernel32.dll unavailable: {e}"))?;
            let shell32 = unsafe { Library::new("shell32.dll") }.ok();
            unsafe {
                Ok(NativeClipboardApi {
                    open_clipboard: sym(&user32, b"OpenClipboard\0").map_err(|e| e.to_string())?,
                    close_clipboard: sym(&user32, b"CloseClipboard\0").map_err(|e| e.to_string())?,
                    empty_clipboard: sym(&user32, b"EmptyClipboard\0").map_err(|e| e.to_string())?,
                    get_clipboard_data: sym(&user32, b"GetClipboardData\0")
                        .map_err(|e| e.to_string())?,
                    set_clipboard_data: sym(&user32, b"SetClipboardData\0")
                        .map_err(|e| e.to_string())?,
                    enum_clipboard_formats: sym(&user32, b"EnumClipboardFormats\0")
                        .map_err(|e| e.to_string())?,
                    register_clipboard_format_w: sym(&user32, b"RegisterClipboardFormatW\0")
                        .map_err(|e| e.to_string())?,
                    get_clipboard_format_name_w: opt_sym(&user32, b"GetClipboardFormatNameW\0"),
                    add_clipboard_format_listener: opt_sym(
                        &user32,
                        b"AddClipboardFormatListener\0",
                    ),
                    remove_clipboard_format_listener: opt_sym(
                        &user32,
                        b"RemoveClipboardFormatListener\0",
                    ),
                    get_clipboard_sequence_number: opt_sym(
                        &user32,
                        b"GetClipboardSequenceNumber\0",
                    ),
                    get_clipboard_owner: opt_sym(&user32, b"GetClipboardOwner\0"),
                    global_alloc: sym(&kernel32, b"GlobalAlloc\0").map_err(|e| e.to_string())?,
                    global_free: sym(&kernel32, b"GlobalFree\0").map_err(|e| e.to_string())?,
                    global_lock: sym(&kernel32, b"GlobalLock\0").map_err(|e| e.to_string())?,
                    global_unlock: sym(&kernel32, b"GlobalUnlock\0").map_err(|e| e.to_string())?,
                    global_size: sym(&kernel32, b"GlobalSize\0").map_err(|e| e.to_string())?,
                    _user32: user32,
                    _kernel32: kernel32,
                    _shell32: shell32,
                })
            }
        });
        res.as_ref().map_err(|msg| clip_msg(ErrorKind::Unavailable, msg.clone()))
    }

    struct ClipboardGuard(&'static NativeClipboardApi);

    impl ClipboardGuard {
        fn open(hwnd: usize) -> ToolkitResult<Self> {
            let api = api()?;
            for attempt in 0..OPEN_CLIPBOARD_RETRIES {
                if unsafe { (api.open_clipboard)(hwnd as Hwnd) } != 0 {
                    return Ok(Self(api));
                }
                if attempt + 1 < OPEN_CLIPBOARD_RETRIES {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            Err(clip_err(ErrorKind::Busy, "win32 clipboard: OpenClipboard failed"))
        }
    }

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                (self.0.close_clipboard)();
            }
        }
    }

    unsafe fn alloc_hglobal(api: &NativeClipboardApi, bytes: &[u8]) -> ToolkitResult<Hglobal> {
        let len = bytes.len().max(1);
        let hmem = unsafe { (api.global_alloc)(GMEM_MOVEABLE, len) };
        if hmem.is_null() {
            return Err(clip_err(ErrorKind::Unavailable, "win32 clipboard: GlobalAlloc failed"));
        }
        let ptr = unsafe { (api.global_lock)(hmem) };
        if ptr.is_null() {
            unsafe { (api.global_free)(hmem) };
            return Err(clip_err(ErrorKind::Unavailable, "win32 clipboard: GlobalLock failed"));
        }
        unsafe {
            if !bytes.is_empty() {
                ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
            } else {
                *ptr.cast::<u8>() = 0;
            }
            (api.global_unlock)(hmem);
        }
        Ok(hmem)
    }

    pub(super) fn register_format(name: &str) -> Option<u32> {
        let api = api().ok()?;
        let wide = encode_wide(name);
        let id = unsafe { (api.register_clipboard_format_w)(wide.as_ptr()) };
        (id != 0).then_some(id)
    }

    pub(super) fn format_name(format_id: u32) -> Option<String> {
        let api = api().ok()?;
        let get_name = api.get_clipboard_format_name_w?;
        let mut buf = [0u16; 256];
        let len = unsafe { get_name(format_id, buf.as_mut_ptr(), buf.len() as i32) };
        (len > 0).then(|| decode_wide(&buf[..len as usize]))
    }

    pub(super) fn add_format_listener(hwnd: usize) -> ToolkitResult<()> {
        let api = api()?;
        if let Some(add_fn) = api.add_clipboard_format_listener
            && unsafe { add_fn(hwnd as Hwnd) } == 0
        {
            return Err(clip_err(
                ErrorKind::Native,
                "win32 clipboard: AddClipboardFormatListener failed",
            ));
        }
        Ok(())
    }

    pub(super) fn remove_format_listener(hwnd: usize) {
        if let Ok(api) = api()
            && let Some(rem_fn) = api.remove_clipboard_format_listener
        {
            unsafe {
                let _ = rem_fn(hwnd as Hwnd);
            }
        }
    }

    pub(super) fn sequence_number() -> u32 {
        api()
            .ok()
            .and_then(|a| a.get_clipboard_sequence_number)
            .map_or(0, |f| unsafe { f() })
    }

    pub(super) fn is_owner(hwnd: usize) -> bool {
        if hwnd == 0 {
            return false;
        }
        api()
            .ok()
            .and_then(|a| a.get_clipboard_owner)
            .is_some_and(|f| unsafe { f() as usize } == hwnd)
    }

    pub(super) fn enumerate_formats(hwnd: usize) -> ToolkitResult<Vec<u32>> {
        let guard = ClipboardGuard::open(hwnd)?;
        let mut out = Vec::new();
        let mut fmt = 0u32;
        loop {
            fmt = unsafe { (guard.0.enum_clipboard_formats)(fmt) };
            if fmt == 0 {
                break;
            }
            out.push(fmt);
        }
        Ok(out)
    }

    pub(super) fn claim_delayed(hwnd: usize, format_ids: &[u32]) -> ToolkitResult<()> {
        let guard = ClipboardGuard::open(hwnd)?;
        if unsafe { (guard.0.empty_clipboard)() } == 0 {
            return Err(clip_err(ErrorKind::Native, "win32 clipboard: EmptyClipboard failed"));
        }
        for &fmt_id in format_ids {
            // Passing NULL handle registers delayed rendering for `WM_RENDERFORMAT`.
            unsafe {
                let _ = (guard.0.set_clipboard_data)(fmt_id, ptr::null_mut());
            }
        }
        Ok(())
    }

    pub(super) fn claim_eager(hwnd: usize, payloads: &[(u32, Vec<u8>)]) -> ToolkitResult<()> {
        let guard = ClipboardGuard::open(hwnd)?;
        if unsafe { (guard.0.empty_clipboard)() } == 0 {
            return Err(clip_err(ErrorKind::Native, "win32 clipboard: EmptyClipboard failed"));
        }
        for (fmt_id, bytes) in payloads {
            let hmem = unsafe { alloc_hglobal(guard.0, bytes)? };
            if unsafe { (guard.0.set_clipboard_data)(*fmt_id, hmem) }.is_null() {
                unsafe { (guard.0.global_free)(hmem) };
            }
        }
        Ok(())
    }

    pub(super) fn set_data_already_open(format_id: u32, bytes: &[u8]) -> ToolkitResult<()> {
        let api = api()?;
        let hmem = unsafe { alloc_hglobal(api, bytes)? };
        if unsafe { (api.set_clipboard_data)(format_id, hmem) }.is_null() {
            unsafe { (api.global_free)(hmem) };
            return Err(clip_err(ErrorKind::Native, "win32 clipboard: SetClipboardData failed"));
        }
        Ok(())
    }

    pub(super) fn render_all_into_open_clipboard(
        hwnd: usize,
        payloads: &[(u32, Vec<u8>)],
    ) -> ToolkitResult<()> {
        let guard = ClipboardGuard::open(hwnd)?;
        for (fmt_id, bytes) in payloads {
            let hmem = unsafe { alloc_hglobal(guard.0, bytes)? };
            if unsafe { (guard.0.set_clipboard_data)(*fmt_id, hmem) }.is_null() {
                unsafe { (guard.0.global_free)(hmem) };
            }
        }
        Ok(())
    }

    pub(super) fn empty_if_owner(hwnd: usize) -> ToolkitResult<()> {
        if !is_owner(hwnd) {
            return Ok(());
        }
        let guard = ClipboardGuard::open(hwnd)?;
        let _ = unsafe { (guard.0.empty_clipboard)() };
        Ok(())
    }

    pub(super) fn read_first_available(
        hwnd: usize,
        candidates: &[u32],
    ) -> ToolkitResult<Option<(u32, Vec<u8>)>> {
        let guard = ClipboardGuard::open(hwnd)?;
        for &fmt_id in candidates {
            let handle = unsafe { (guard.0.get_clipboard_data)(fmt_id) };
            if handle.is_null() {
                continue;
            }
            let size = unsafe { (guard.0.global_size)(handle) };
            if size == 0 {
                return Ok(Some((fmt_id, Vec::new())));
            }
            let ptr = unsafe { (guard.0.global_lock)(handle) };
            if ptr.is_null() {
                continue;
            }
            let data = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec() };
            unsafe {
                let _ = (guard.0.global_unlock)(handle);
            }
            return Ok(Some((fmt_id, data)));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn cf_unicodetext_roundtrip_and_crlf_normalization() {
        let src = "Hello\nWorld\r\nOlá 🚀\nLine4";
        let encoded = encode_cf_unicodetext(src);
        // Must end with UTF-16LE NUL terminator.
        assert!(encoded.len() >= 2);
        assert_eq!(&encoded[encoded.len() - 2..], &[0, 0]);
        // Must contain CRLF for every newline without doubling existing CRLF.
        let units: Vec<u16> = encoded
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        let raw_win = String::from_utf16(&units).unwrap();
        assert_eq!(raw_win, "Hello\r\nWorld\r\nOlá 🚀\r\nLine4");
        assert_eq!(decode_cf_unicodetext(&encoded), "Hello\nWorld\nOlá 🚀\nLine4");
    }

    #[test]
    fn cf_html_byte_offset_framing_with_utf8_roundtrip() {
        let fragment = "<p>HexTk <b>café 🚀</b> &amp; Win32</p>";
        let framed = encode_cf_html(fragment);
        let text = std::str::from_utf8(&framed).unwrap();
        assert!(text.starts_with("Version:0.9\r\nStartHTML:"));
        assert!(text.contains("<!--StartFragment-->"));
        assert!(text.contains("<!--EndFragment-->"));
        assert_eq!(decode_cf_html(&framed).unwrap(), fragment);

        // Also parse real-world Chromium-style CF_HTML with SourceURL header (exact byte offsets).
        let body = "<html>\r\n<body>\r\n<!--StartFragment--><span>hi</span><!--EndFragment-->\r\n</body>\r\n</html>";
        let header_stub = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\nSourceURL:https://example.com/\r\n";
        let sh = header_stub.len();
        let sf = sh + body.find("<span>hi</span>").unwrap();
        let ef = sf + "<span>hi</span>".len();
        let eh = sh + body.len();
        let chromium = format!(
            "Version:0.9\r\nStartHTML:{sh:010}\r\nEndHTML:{eh:010}\r\nStartFragment:{sf:010}\r\nEndFragment:{ef:010}\r\nSourceURL:https://example.com/\r\n{body}"
        );
        assert_eq!(decode_cf_html(chromium.as_bytes()).unwrap(), "<span>hi</span>");

        // Marker fallback when StartFragment/EndFragment headers are negative/omitted.
        let marker_only = "Version:0.9\r\nStartHTML:-1\r\nEndHTML:-1\r\n<html><body><!--StartFragment--><em>ok</em><!--EndFragment--></body></html>";
        assert_eq!(decode_cf_html(marker_only.as_bytes()).unwrap(), "<em>ok</em>");
    }

    #[test]
    fn png_and_dib_and_dibv5_roundtrip() {
        let dims = PixelDimensions::new(2, 2).unwrap();
        let pixels = vec![
            RgbaPixel::new(255, 0, 0, 255),
            RgbaPixel::new(0, 255, 0, 180),
            RgbaPixel::new(0, 0, 255, 90),
            RgbaPixel::new(255, 255, 255, 0),
        ];
        let png = encode_png_rgba(dims, &pixels, RgbProfile::Srgb, PngEncodeOptions::default())
            .unwrap()
            .into_bytes();

        // PNG -> CF_DIB -> PNG -> RGBA.
        let dib = png_to_dib(&png).unwrap();
        assert_eq!(dib.len(), DIB_HEADER_SIZE + 2 * 2 * 4);
        let round_png = dib_to_png(&dib).unwrap();
        let decoded = decode_png_rgba(&round_png, PngDecodeOptions::pixbuf()).unwrap();
        assert_eq!(decoded.dimensions(), dims);
        assert_eq!(decoded.pixels(), pixels.as_slice());

        // PNG -> CF_DIBV5 -> RGBA.
        let dibv5 = png_to_dibv5(&png).unwrap();
        assert_eq!(dibv5.len(), DIBV5_HEADER_SIZE + 2 * 2 * 4);
        let (d5_dims, d5_pixels) = dib_to_rgba(&dibv5).unwrap();
        assert_eq!(d5_dims, dims);
        assert_eq!(d5_pixels, pixels);

        // Legacy 24-bpp DIB with 4-byte row padding (3x1 image: 9 bytes -> padded to 12 bytes).
        let mut dib24 = Vec::new();
        dib24.extend_from_slice(&(DIB_HEADER_SIZE as u32).to_le_bytes());
        dib24.extend_from_slice(&3i32.to_le_bytes());
        dib24.extend_from_slice(&(-1i32).to_le_bytes()); // top-down
        dib24.extend_from_slice(&1u16.to_le_bytes());
        dib24.extend_from_slice(&24u16.to_le_bytes());
        dib24.extend_from_slice(&BI_RGB.to_le_bytes());
        dib24.extend_from_slice(&[0u8; 20]);
        // BGR pixels + 3 padding bytes = 12 bytes.
        dib24.extend_from_slice(&[10, 20, 30, 40, 50, 60, 70, 80, 90, 0, 0, 0]);
        let (d24, p24) = dib_to_rgba(&dib24).unwrap();
        assert_eq!(d24, PixelDimensions::new(3, 1).unwrap());
        assert_eq!(
            p24,
            vec![
                RgbaPixel::new(30, 20, 10, 255),
                RgbaPixel::new(60, 50, 40, 255),
                RgbaPixel::new(90, 80, 70, 255),
            ]
        );
    }

    #[test]
    fn cf_hdrop_and_uri_list_roundtrip_with_spaces_unicode_and_unc() {
        let paths = vec![
            r"C:\Users\Alice Smith\report #1.pdf".to_owned(),
            r"D:\Projetos\café\notas.txt".to_owned(),
            r"\\fileserver\shared\build 2026\app.exe".to_owned(),
        ];
        let hdrop = encode_cf_hdrop(&paths);
        assert_eq!(decode_cf_hdrop(&hdrop).unwrap(), paths);

        let uri_list = hdrop_to_uri_list(&hdrop).unwrap();
        let uri_str = std::str::from_utf8(&uri_list).unwrap();
        assert!(uri_str.contains("file:///C:/Users/Alice%20Smith/report%20%231.pdf\r\n"));
        assert!(uri_str.contains("file://fileserver/shared/build%202026/app.exe\r\n"));

        let round_hdrop = uri_list_to_hdrop(&uri_list).unwrap();
        assert_eq!(decode_cf_hdrop(&round_hdrop).unwrap(), paths);
    }

    #[test]
    fn delayed_rendering_registry_and_live_change_fanout() {
        let bridge = Win32ClipboardBridge::default();
        let events_seen = Arc::new(AtomicUsize::new(0));
        let counter = events_seen.clone();
        let sub_id = bridge.subscribe_changes(Arc::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        }));

        let render_calls = Arc::new(AtomicUsize::new(0));
        let render_calls_cb = render_calls.clone();
        let provider: Win32RenderProvider = Arc::new(move |mime| {
            render_calls_cb.fetch_add(1, Ordering::SeqCst);
            match mime {
                "text/plain;charset=utf-8" => Ok(b"lazy hello\nwin32".to_vec()),
                "text/html" => Ok(b"<b>lazy</b>".to_vec()),
                "application/x-hextk-custom" => Ok(b"custom-blob".to_vec()),
                _ => Err(clip_err(ErrorKind::NotFound, "unsupported")),
            }
        });

        let lost_flag = Arc::new(AtomicUsize::new(0));
        let lost_flag_cb = lost_flag.clone();
        let generation = bridge
            .set_local_offer(
                vec![
                    "text/plain;charset=utf-8".into(),
                    "text/html".into(),
                    "application/x-hextk-custom".into(),
                ],
                true,
                HashMap::new(),
                Some(provider),
                Some(Arc::new(move |_| {
                    lost_flag_cb.fetch_add(1, Ordering::SeqCst);
                })),
            )
            .unwrap();
        assert!(bridge.owns_selection());
        assert!(bridge.owns_generation(generation));
        assert_eq!(render_calls.load(Ordering::SeqCst), 0);

        // Trigger delayed WM_RENDERFORMAT for CF_UNICODETEXT.
        let rendered_text = bridge.handle_render_format(CF_UNICODETEXT).unwrap();
        assert_eq!(decode_cf_unicodetext(&rendered_text), "lazy hello\nwin32");
        assert_eq!(render_calls.load(Ordering::SeqCst), 1);

        // Trigger WM_RENDERALLFORMATS for remaining unrendered formats (HTML + custom).
        let remaining = bridge.handle_render_all_formats().unwrap();
        assert_eq!(remaining, 2);
        assert_eq!(render_calls.load(Ordering::SeqCst), 3);

        // External app takes over via WM_CLIPBOARDUPDATE.
        bridge.inject_external_formats(42, vec![(CF_UNICODETEXT, encode_cf_unicodetext("from notepad"))]);
        assert!(!bridge.owns_selection());
        assert_eq!(lost_flag.load(Ordering::SeqCst), 1);
        assert_eq!(bridge.read_mime("UTF8_STRING").unwrap(), b"from notepad");
        assert!(bridge.available_mimes().iter().any(|m| m == "text/plain;charset=utf-8"));
        assert!(events_seen.load(Ordering::SeqCst) >= 4);

        assert!(bridge.unsubscribe_changes(sub_id));
        assert!(!bridge.drain_events().is_empty());
    }
}
