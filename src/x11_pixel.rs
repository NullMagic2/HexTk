//! TrueColor/ARGB ZPixmap upload planning, encoding and native GetImage readbacks.

#![deny(unsafe_code)]

use super::{
    X11Error, X11GeometryObservation, X11PeerWindow, X11PixmapFormat, X11ReportFailure, X11Request,
    X11Screen, X11Setup, X11Visual, X11WindowAttributes, X11WindowGeometry,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelDimensions;
use crate::surface::{CpuSurface, RgbaPixel};

pub const MAX_X11_IMAGE_REQUEST_BYTES: usize = 262_140;
pub const MAX_X11_IMAGE_READBACK_BYTES: usize = super::MAX_X11_EXPLICIT_REPLY_BYTES;

const PUT_IMAGE_BYTES: usize = 24;
const WORD_BYTES: usize = 4;
const MAX_CHANNEL: u64 = 255;

fn unsup(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("x11: unsupported: {msg}")) }
fn invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }
fn limit(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, format!("x11: limit: {msg}")) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct X11ImagePosition { pub x: i16, pub y: i16 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Channel { mask: u32, shift: u32, maximum: u64 }
impl Channel {
    fn new(mask: u32) -> Result<Self, X11Error> {
        if mask == 0 { return Err(unsup("empty TrueColor channel mask")); }
        let shift = mask.trailing_zeros();
        let norm = mask >> shift;
        if norm & norm.wrapping_add(1) != 0 { return Err(unsup("noncontiguous TrueColor channel mask")); }
        Ok(Self { mask, shift, maximum: u64::from(norm) })
    }
    fn encode(self, v: u8) -> u32 { ((((u64::from(v) * self.maximum + 127) / MAX_CHANNEL) as u32) << self.shift) & self.mask }
    fn decode(self, p: u32) -> u8 { ((u64::from((p & self.mask) >> self.shift) * MAX_CHANNEL + self.maximum / 2) / self.maximum) as u8 }
}

fn true_color_channels(visual: X11Visual) -> Result<([Channel; 3], u32), X11Error> {
    if visual.depth == 0 || visual.depth > 32 { return Err(unsup("visual depth")); }
    let [r, g, b] = [visual.red_mask, visual.green_mask, visual.blue_mask].map(Channel::new);
    let ch = [r?, g?, b?];
    let dm = ((1u64 << visual.depth) - 1) as u32;
    let [rm, gm, bm] = ch.map(|c| c.mask);
    if rm & gm != 0 || rm & bm != 0 || gm & bm != 0 || (rm | gm | bm) & !dm != 0 {
        return Err(unsup("overlapping TrueColor masks"));
    }
    Ok((ch, dm))
}

pub(super) fn background_pixel(visual: X11Visual, color: crate::color::GdkRgba) -> Result<u32, X11Error> {
    if !matches!(visual.class, 4 | 5) { return Err(unsup("background visual colormap")); }
    if color.alpha != 1.0 || [color.red, color.green, color.blue].into_iter().any(|c| !c.is_finite() || !(0.0..=1.0).contains(&c)) {
        return Err(invalid("opaque background color"));
    }
    let ([r, g, b], dm) = true_color_channels(visual)?;
    let enc = |c: Channel, v: f64| (((v * c.maximum as f64).trunc() as u32) << c.shift) & c.mask;
    Ok((dm & !(r.mask | g.mask | b.mask)) | enc(r, color.red) | enc(g, color.green) | enc(b, color.blue))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11ImageFormat {
    visual: X11Visual,
    pixmap: X11PixmapFormat,
    little_endian: bool,
    red: Channel,
    green: Channel,
    blue: Channel,
    alpha: Option<Channel>,
}

impl X11ImageFormat {
    pub(super) fn select(setup: &X11Setup, screen: X11Screen) -> Result<Self, X11Error> { Self::select_visual(setup, screen.visual) }

    pub(super) fn select_visual(setup: &X11Setup, visual: X11Visual) -> Result<Self, X11Error> {
        if visual.class != 4 { return Err(unsup("image upload requires TrueColor")); }
        let mut fmts = setup.formats.iter().filter(|f| f.depth == visual.depth);
        let pixmap = *fmts.next().ok_or_else(|| unsup("visual depth has no pixmap format"))?;
        if fmts.next().is_some() { return Err(unsup("ambiguous visual pixmap format")); }
        if !matches!(pixmap.bits_per_pixel, 8 | 16 | 24 | 32) { return Err(unsup("non-byte-addressable ZPixmap")); }
        if !matches!(pixmap.scanline_pad, 8 | 16 | 32) { return Err(unsup("ZPixmap scanline alignment")); }
        if pixmap.bits_per_pixel < visual.depth { return Err(invalid("ZPixmap storage narrower than visual depth")); }
        let ([red, green, blue], dm) = true_color_channels(visual)?;
        let ch = red.mask | green.mask | blue.mask;
        let alpha = visual.is_rgba_8888().then(|| Channel::new(dm & !ch)).transpose()?;
        if ch | alpha.map_or(0, |c| c.mask) != dm { return Err(unsup("incomplete TrueColor masks")); }
        Ok(Self { visual, pixmap, little_endian: setup.image_little_endian, red, green, blue, alpha })
    }

    pub const fn visual(self) -> X11Visual { self.visual }
    pub const fn has_alpha(self) -> bool { self.alpha.is_some() }

    fn stride(self, width: u32) -> usize {
        let bytes = width as usize * usize::from(self.pixmap.bits_per_pixel / 8);
        let align = usize::from(self.pixmap.scanline_pad / 8);
        bytes.div_ceil(align) * align
    }

    fn pixel(self, p: RgbaPixel) -> u32 {
        let ch = |v: u8| if self.alpha.is_some() { ((u64::from(v) * u64::from(p.alpha) + 127) / MAX_CHANNEL) as u8 } else { v };
        self.red.encode(ch(p.red)) | self.green.encode(ch(p.green)) | self.blue.encode(ch(p.blue)) | self.alpha.map_or(0, |a| a.encode(p.alpha))
    }

    pub(super) fn readback_bytes(self, w: u16, h: u16) -> Result<usize, X11Error> {
        if w == 0 || h == 0 { return Err(invalid("zero image readback dimension")); }
        let padded = (self.stride(u32::from(w)) * usize::from(h)).next_multiple_of(WORD_BYTES);
        if padded > MAX_X11_IMAGE_READBACK_BYTES { return Err(limit("image readback reply")); }
        Ok(padded)
    }

    pub(super) fn decode_readback(self, w: u16, h: u16, bytes: &[u8]) -> Result<CpuSurface, X11ImageReadbackError> {
        if bytes.len() != self.readback_bytes(w, h)? { return Err(invalid("image readback data length")); }
        let mut surface = CpuSurface::new(PixelDimensions::new(u32::from(w), u32::from(h))?, RgbaPixel::BLACK)?;
        let (pb, stride) = (usize::from(self.pixmap.bits_per_pixel / 8), self.stride(u32::from(w)));
        for row in 0..usize::from(h) {
            for col in 0..usize::from(w) {
                let sample = &bytes[row * stride + col * pb..][..pb];
                let mut st = [0u8; 4];
                let px = if self.little_endian { st[..pb].copy_from_slice(sample); u32::from_le_bytes(st) }
                    else { st[4 - pb..].copy_from_slice(sample); u32::from_be_bytes(st) };
                let alpha = self.alpha.map_or(255, |c| c.decode(px));
                let unp = |v: u8| if self.alpha.is_none() { v } else if alpha == 0 { 0 }
                    else { ((u64::from(v) * MAX_CHANNEL + u64::from(alpha) / 2) / u64::from(alpha)).min(MAX_CHANNEL) as u8 };
                surface.set_pixel(col as u32, row as u32, RgbaPixel::new(unp(self.red.decode(px)), unp(self.green.decode(px)), unp(self.blue.decode(px)), alpha))?;
            }
        }
        Ok(surface)
    }

    pub(super) fn decode_reply(self, w: u16, h: u16, reply: &super::X11Reply) -> Result<CpuSurface, X11ImageReadbackError> {
        let visual = u32::from_le_bytes(reply.header[8..12].try_into().unwrap());
        if reply.header[1] != self.visual.depth || visual != self.visual.id {
            return Err(unsup("image readback requires matching destination visual"));
        }
        self.decode_readback(w, h, &reply.additional)
    }
}

pub(super) fn readback_request(window: X11PeerWindow, r: X11WindowGeometry) -> Vec<u8> {
    let mut b = super::request(73, 2, 20);
    super::put_u32(&mut b, window.id());
    for v in [r.x as u16, r.y as u16, r.width, r.height] { super::put_u16(&mut b, v); }
    super::put_u32(&mut b, u32::MAX);
    b
}

pub type X11ImageReadbackError = ToolkitError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11ImageTarget {
    pub window: X11PeerWindow,
    pub cached: bool,
    pub attributes_request: Option<X11Request>,
    pub attributes: Option<X11WindowAttributes>,
    pub geometry_request: Option<X11Request>,
    pub geometry: Option<X11GeometryObservation>,
    pub format: Option<X11ImageFormat>,
}

#[derive(Debug)]
pub struct X11ImageReadback {
    pub window: X11PeerWindow,
    pub rectangle: X11WindowGeometry,
    pub target: X11ImageTarget,
    pub format: Option<X11ImageFormat>,
    pub request: Option<X11Request>,
    pub surface: Option<CpuSurface>,
    pub failure: Option<X11ImageReadbackError>,
}
impl X11ImageReadback {
    pub fn is_complete(&self) -> bool { self.request.is_some() && self.surface.is_some() && self.failure.is_none() }
}

#[derive(Debug, Default)]
pub struct X11ImageUploadProgress {
    pub planned_requests: u32,
    pub completed_requests: u32,
    pub pixels: u64,
    pub bytes: u64,
    pub last: Option<X11Request>,
    pub failure: Option<X11ReportFailure>,
}
impl X11ImageUploadProgress {
    pub(super) fn record(&mut self, req: X11Request, tile: &ImageTile, bytes: usize) {
        self.completed_requests += 1;
        self.pixels += u64::from(tile.width) * u64::from(tile.height);
        self.bytes += bytes as u64;
        self.last = Some(req);
    }
    pub fn is_complete(&self) -> bool { self.failure.is_none() && self.completed_requests == self.planned_requests }
}

pub(super) struct ImagePlan {
    format: X11ImageFormat,
    pub(super) requests: u32,
    pub(super) maximum_request_bytes: usize,
    width: u32, height: u32, tile_width: u32, tile_height: u32, columns: u32, position: X11ImagePosition,
}
pub(super) struct ImageTile { source_x: u32, source_y: u32, width: u32, height: u32, destination: X11ImagePosition }

impl ImagePlan {
    pub(super) fn new(format: X11ImageFormat, surface: &CpuSurface, position: X11ImagePosition, server_words: u16) -> Result<Self, X11Error> {
        let (width, height) = (surface.dimensions().width(), surface.dimensions().height());
        if width > u32::from(u16::MAX) || height > u32::from(u16::MAX)
            || i64::from(position.x) + i64::from(width) - 1 > i64::from(i16::MAX)
            || i64::from(position.y) + i64::from(height) - 1 > i64::from(i16::MAX)
        {
            return Err(limit("image dimensions or signed destination extent"));
        }
        if !format.has_alpha() && !surface.known_opaque() && !RgbaPixel::all_opaque(surface.pixels()) {
            return Err(unsup("core TrueColor upload requires opaque pixels"));
        }
        let max_req = (usize::from(server_words) * WORD_BYTES).min(MAX_X11_IMAGE_REQUEST_BYTES);
        let payload = max_req.checked_sub(PUT_IMAGE_BYTES).ok_or_else(|| limit("server image request bytes"))?;
        let align = usize::from(format.pixmap.scanline_pad / 8);
        let bpp = usize::from(format.pixmap.bits_per_pixel / 8);
        let tile_width = width.min(((payload / align * align) / bpp).min(usize::from(u16::MAX)) as u32);
        if tile_width == 0 { return Err(limit("server cannot carry one image pixel")); }
        let tile_height = height.min((payload / format.stride(tile_width)).min(usize::from(u16::MAX)) as u32);
        if tile_height == 0 { return Err(limit("server cannot carry one image row")); }
        let columns = width.div_ceil(tile_width);
        let requests = columns * height.div_ceil(tile_height);
        let maximum_request_bytes = PUT_IMAGE_BYTES + (format.stride(tile_width) * tile_height as usize).div_ceil(WORD_BYTES) * WORD_BYTES;
        Ok(Self { format, requests, maximum_request_bytes, width, height, tile_width, tile_height, columns, position })
    }

    pub(super) fn tile(&self, i: u32) -> ImageTile {
        let (sx, sy) = (i % self.columns * self.tile_width, i / self.columns * self.tile_height);
        ImageTile {
            source_x: sx, source_y: sy,
            width: self.tile_width.min(self.width - sx), height: self.tile_height.min(self.height - sy),
            destination: X11ImagePosition { x: (i32::from(self.position.x) + sx as i32) as i16, y: (i32::from(self.position.y) + sy as i32) as i16 },
        }
    }

    pub(super) fn encode(&self, bytes: &mut Vec<u8>, surface: &CpuSurface, win: u32, gc: u32, tile: &ImageTile) {
        let stride = self.format.stride(tile.width);
        let len = PUT_IMAGE_BYTES + (stride * tile.height as usize).div_ceil(WORD_BYTES) * WORD_BYTES;
        let bpp = usize::from(self.format.pixmap.bits_per_pixel / 8);
        let native32 = self.format.little_endian && bpp == WORD_BYTES
            && [self.format.red.mask, self.format.green.mask, self.format.blue.mask] == super::X11_RGBA_VISUAL_MASKS;
        let mut hdr = [0u8; PUT_IMAGE_BYTES];
        hdr[0] = 72; hdr[1] = 2;
        hdr[2..4].copy_from_slice(&((len / WORD_BYTES) as u16).to_le_bytes());
        hdr[4..8].copy_from_slice(&win.to_le_bytes());
        hdr[8..12].copy_from_slice(&gc.to_le_bytes());
        hdr[12..14].copy_from_slice(&(tile.width as u16).to_le_bytes());
        hdr[14..16].copy_from_slice(&(tile.height as u16).to_le_bytes());
        hdr[16..18].copy_from_slice(&tile.destination.x.to_le_bytes());
        hdr[18..20].copy_from_slice(&tile.destination.y.to_le_bytes());
        hdr[21] = self.format.visual.depth;
        if !native32 { bytes.clear(); }
        bytes.resize(len, 0);
        bytes[..PUT_IMAGE_BYTES].copy_from_slice(&hdr);
        let pixels = surface.pixels();
        for row in 0..tile.height as usize {
            let (inp, out) = ((tile.source_y as usize + row) * self.width as usize + tile.source_x as usize, PUT_IMAGE_BYTES + row * stride);
            let src = &pixels[inp..inp + tile.width as usize];
            // Both common TrueColor visuals use BGR byte order. Only translucent
            // ARGB rows need the general premultiplication path.
            if native32 && (!self.format.has_alpha() || surface.known_opaque() || RgbaPixel::all_opaque(src)) {
                let pad = if self.format.has_alpha() { 255 } else { 0 };
                let dst = bytes[out..out + stride].as_chunks_mut::<4>().0;
                for (p, word) in src.iter().zip(dst) {
                    *word = [p.blue, p.green, p.red, pad];
                }
                continue;
            }
            for (col, &p) in src.iter().enumerate() {
                let px = self.format.pixel(p);
                let dst = &mut bytes[out + col * bpp..][..bpp];
                if self.format.little_endian { dst.copy_from_slice(&px.to_le_bytes()[..bpp]); }
                else { dst.copy_from_slice(&px.to_be_bytes()[4 - bpp..]); }
            }
        }
    }
}
