//! Color/bitmap X11 cursors, cursor leases and cursor-carrying pointer grabs.

use super::{
    CORE_REPLY_DATA_OFFSET, Cursor, MAX_X11_IMAGE_REQUEST_BYTES, OPCODE_CHANGE_WINDOW_ATTRIBUTES,
    OPCODE_CREATE_GC, OPCODE_FREE_GC, OPCODE_FREE_PIXMAP, WORD_BYTES, X11Connection,
    X11CoreGrabObservation, X11Error, X11FocusTime, X11NativeExtension, X11NativeVersion,
    X11Request, X11Window, put_u16, put_u32, request,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::surface::RgbaPixel;

pub const MAX_X11_CURSOR_EDGE: u16 = 1024;
pub const MAX_X11_CURSOR_GLYPH: u16 = 152;
pub const X11_CURSOR_REPLACEMENT_VERSION: (u32, u32) = (2, 0);

const CURSOR_FREE_OPCODE: u8 = 95;
const CURSOR_UPLOAD_REQUESTS: u64 = MAX_X11_CURSOR_EDGE as u64 * 2 + 19;
type CursorResources = [Option<CursorResource>; 4];

fn invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }
fn unsup(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("x11: unsupported: {msg}")) }
fn limit(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, format!("x11: limit: {msg}")) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum X11CursorDither { #[default] Threshold, Median, Ordered, Diffuse }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11CursorPolicy { pub prefer_argb: bool, pub animate: bool, pub dither: X11CursorDither }
impl Default for X11CursorPolicy {
    fn default() -> Self { Self { prefer_argb: true, animate: true, dither: X11CursorDither::Threshold } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11CursorCapabilities { pub policy: X11CursorPolicy, pub argb: bool, pub animation: bool }

#[derive(Clone, Copy)]
enum CursorRasterSupport { Argb { version: X11NativeVersion, format: u32 }, Core(X11CursorDither) }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct X11CursorImage { width: u16, height: u16, hotspot: [u16; 2], pixels: Vec<RgbaPixel> }
impl X11CursorImage {
    pub fn new(width: u16, height: u16, hotspot: [u16; 2], pixels: &[RgbaPixel]) -> Result<Self, X11Error> {
        if width == 0 || height == 0 || width > MAX_X11_CURSOR_EDGE || height > MAX_X11_CURSOR_EDGE
            || hotspot[0] >= width || hotspot[1] >= height || pixels.len() != usize::from(width) * usize::from(height)
        {
            return Err(invalid("cursor image geometry"));
        }
        Ok(Self { width, height, hotspot, pixels: pixels.to_vec() })
    }
    pub fn dimensions(&self) -> [u16; 2] { [self.width, self.height] }
    pub fn hotspot(&self) -> [u16; 2] { self.hotspot }
    #[cfg(target_os = "linux")]
    pub(crate) fn pixels(&self) -> &[RgbaPixel] { &self.pixels }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct X11CursorAnimationFrame { pub image: X11CursorImage, pub delay_ms: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11CursorLease { owner: crate::identity::OwnerId, id: u32 }
impl X11CursorLease {
    #[cfg(target_os = "linux")]
    pub(crate) const fn from_parts(owner: crate::identity::OwnerId, id: u32) -> Self { Self { owner, id } }
    pub fn id(self) -> u32 { self.id }
}

#[derive(Clone, Copy)]
struct CursorResource { opcode: u8, minor: u8, id: u32 }

impl X11Connection {
    pub fn cursor_policy(&self) -> X11CursorPolicy { self.cursor_policy }
    pub fn set_cursor_policy(&mut self, policy: X11CursorPolicy) -> X11CursorPolicy { std::mem::replace(&mut self.cursor_policy, policy) }

    pub fn create_native_cursor(&mut self, image: X11CursorImage) -> Result<X11CursorLease, X11Error> {
        let support = self.cursor_raster_support()?;
        let (mut resources, mut writes) = ([None; 4], Vec::new());
        let created = self.create_raster_cursor(image, support, &mut resources, &mut writes);
        self.finish_owned_cursor(resources, writes, created)
    }

    pub fn create_native_glyph_cursor(&mut self, glyph: u16) -> Result<X11CursorLease, X11Error> {
        if glyph > MAX_X11_CURSOR_GLYPH || glyph % 2 != 0 { return Err(invalid("cursor font source glyph")); }
        let (mut resources, mut writes) = ([None; 4], Vec::new());
        let created = (|| {
            let (font, cursor) = (self.allocate_resource()?, self.allocate_resource()?);
            let font_name = b"cursor";
            let padded = font_name.len().div_ceil(WORD_BYTES) * WORD_BYTES;
            let mut b = request(45, 0, 12 + padded);
            put_u32(&mut b, font); put_u16(&mut b, font_name.len() as u16); put_u16(&mut b, 0);
            b.extend_from_slice(font_name); b.resize(12 + padded, 0);
            writes.push(self.send(&b)?);
            resources[0] = Some(CursorResource { opcode: 46, minor: 0, id: font });
            let mut b = request(94, 0, 32);
            for v in [cursor, font, font] { put_u32(&mut b, v); }
            for v in [glyph, glyph + 1, 0, 0, 0, u16::MAX, u16::MAX, u16::MAX] { put_u16(&mut b, v); }
            writes.push(self.send(&b)?);
            resources[3] = Some(CursorResource { opcode: CURSOR_FREE_OPCODE, minor: 0, id: cursor });
            Ok(cursor)
        })();
        self.finish_owned_cursor(resources, writes, created)
    }

    fn finish_owned_cursor(&mut self, mut resources: CursorResources, mut writes: Vec<X11Request>, created: Result<u32, X11Error>) -> Result<X11CursorLease, X11Error> {
        if created.is_ok() { resources[3] = None; }
        self.release_cursor_resources(resources, &mut writes);
        let confirmed = self.confirm(&writes);
        let id = created?;
        if let Err(e) = confirmed { let _ = self.free_cursor(id); return Err(e); }
        let lease = X11CursorLease { owner: self.owner, id };
        self.cursors.push(lease);
        Ok(lease)
    }

    pub fn create_native_cursor_animation(&mut self, frames: Vec<X11CursorAnimationFrame>) -> Result<X11CursorLease, X11Error> {
        let ver = self.native_extension_version(X11NativeExtension::Render)?
            .filter(|v| (v.major, v.minor) >= (0, 8) && self.cursor_policy.prefer_argb && self.cursor_policy.animate && frames.len() > 1);
        let Some(ver) = ver else {
            let first = frames.into_iter().next().ok_or_else(|| invalid("empty cursor animation"))?;
            return self.create_native_cursor(first.image);
        };
        let mut b = request(ver.opcode, 31, 8 + frames.len() * 8);
        let id = self.allocate_resource()?;
        put_u32(&mut b, id);
        let (mut admitted, mut created) = (Vec::with_capacity(frames.len()), Ok(()));
        for frame in frames {
            match self.create_native_cursor(frame.image) {
                Ok(c) => { admitted.push(c); put_u32(&mut b, c.id); put_u32(&mut b, frame.delay_ms); }
                Err(e) => { created = Err(e); break; }
            }
        }
        let created = created.and_then(|()| { let r = self.send(&b)?; self.confirm(&[r]) });
        for c in admitted { if let Err(e) = self.retire_native_cursor(c) { return self.close_with(e); } }
        created?;
        let lease = X11CursorLease { owner: self.owner, id };
        self.cursors.push(lease);
        Ok(lease)
    }

    fn check_cursor(&self, c: X11CursorLease) -> Result<(), X11Error> {
        if c.owner != self.owner || !self.cursors.contains(&c) { Err(invalid("foreign or retired cursor")) } else { Ok(()) }
    }

    pub fn retire_native_cursor(&mut self, c: X11CursorLease) -> Result<(), X11Error> {
        self.check_cursor(c)?;
        self.cursors.retain(|cur| *cur != c);
        self.free_cursor(c.id)
    }

    fn free_cursor(&mut self, id: u32) -> Result<(), X11Error> {
        let mut b = request(CURSOR_FREE_OPCODE, 0, 8);
        put_u32(&mut b, id);
        match self.send(&b) { Ok(r) => self.confirm(&[r]), Err(e) => self.close_with(e) }
    }

    pub fn replace_native_cursor(&mut self, src: X11CursorLease, dst: X11CursorLease) -> Result<bool, X11Error> {
        self.check_cursor(src)?; self.check_cursor(dst)?;
        let Some(ver) = self.native_extension_version(X11NativeExtension::XFixes)?
            .filter(|v| (v.major, v.minor) >= X11_CURSOR_REPLACEMENT_VERSION) else { return Ok(false); };
        let mut b = request(ver.opcode, 26, 12);
        put_u32(&mut b, src.id); put_u32(&mut b, dst.id);
        let req = self.send(&b)?;
        self.confirm(&[req])?;
        Ok(true)
    }

    pub fn install_owned_window_cursor(&mut self, win: X11Window, cursor: Option<X11CursorLease>) -> Result<(), X11Error> {
        if let Some(c) = cursor { self.check_cursor(c)?; }
        let req = self.send_window_cursor(win, cursor.map_or(0, |c| c.id))?;
        self.confirm(&[req])
    }

    fn send_window_cursor(&mut self, win: X11Window, cursor: u32) -> Result<X11Request, X11Error> {
        self.check_window(win)?;
        let mut b = request(OPCODE_CHANGE_WINDOW_ATTRIBUTES, 0, 16);
        put_u32(&mut b, win.id); put_u32(&mut b, 1 << 14); put_u32(&mut b, cursor);
        self.send(&b)
    }

    pub(super) fn install_window_cursor(&mut self, win: X11Window, img: Option<X11CursorImage>) -> Result<(), X11Error> {
        self.check_window(win)?;
        self.upload_cursor(img, true, |this, c, writes| { writes.push(this.send_window_cursor(win, c)?); Ok(()) })
    }

    pub fn change_drag_cursor(&mut self, lease: super::drag_grab::X11DragGrabLease, image: X11CursorImage) -> Result<bool, X11Error> {
        if self.drag_pointer_window(lease).is_none() { return Ok(false); }
        if let Some(ctx) = self.drag_pointer_input(lease) {
            let obs = self.upload_cursor(Some(image), true, |this, c, _| this.native_input_grab(&ctx, c))?;
            let granted = obs.status == super::X11CoreGrabStatus::Success;
            if granted { self.restore_drag_pointer(lease); }
            return Ok(granted);
        }
        self.upload_cursor(Some(image), true, |this, c, writes| {
            let mut b = request(30, 0, 16);
            put_u32(&mut b, c); put_u32(&mut b, 0); put_u16(&mut b, super::drag_grab::CORE_DRAG_POINTER_EVENTS); put_u16(&mut b, 0);
            writes.push(this.send(&b)?);
            Ok(true)
        })
    }

    pub fn grab_pointer_with_cursor(&mut self, win: X11Window, oe: bool, ev: u16, time: X11FocusTime, img: X11CursorImage) -> Result<X11CoreGrabObservation, X11Error> {
        self.grab_pointer_with_cursor_confined(win, oe, ev, None, time, img)
    }

    pub fn grab_pointer_with_cursor_confined(
        &mut self, win: X11Window, oe: bool, ev: u16, confine_to: Option<X11Window>, time: X11FocusTime, img: X11CursorImage,
    ) -> Result<X11CoreGrabObservation, X11Error> {
        self.check_window(win)?;
        self.upload_cursor(Some(img), false, |this, c, _| this.native_core_grab_with_cursor(win, oe, Some((ev, confine_to)), time, c))
    }

    pub(super) fn install_input_grab_cursor(&mut self, ctx: super::input::InputGrabContext, img: Option<X11CursorImage>) -> Result<super::input::X11InputGrabObservation, X11Error> {
        self.upload_cursor(img, false, |this, c, _| this.native_input_grab(&ctx, c))
    }

    fn upload_cursor<R>(&mut self, img: Option<X11CursorImage>, strict: bool, target: impl FnOnce(&mut Self, u32, &mut Vec<X11Request>) -> Result<R, X11Error>) -> Result<R, X11Error> {
        self.trap_request_budget(self.sequence + CURSOR_UPLOAD_REQUESTS)?;
        let (mut resources, mut writes) = ([None; 4], Vec::new());
        let res = (|| {
            let c = match img {
                Some(img) => { let s = self.cursor_raster_support()?; self.create_raster_cursor(img, s, &mut resources, &mut writes)? }
                None => 0,
            };
            target(self, c, &mut writes)
        })();
        self.release_cursor_resources(resources, &mut writes);
        let conf = self.confirm(&writes);
        let val = res?;
        if strict { conf?; }
        Ok(val)
    }

    fn release_cursor_resources(&mut self, resources: CursorResources, writes: &mut Vec<X11Request>) {
        for r in resources.into_iter().rev().flatten() {
            let mut b = request(r.opcode, r.minor, 8);
            put_u32(&mut b, r.id);
            match self.send(&b) { Ok(req) => writes.push(req), Err(_) => self.stream = None }
        }
    }

    pub fn cursor_capabilities(&mut self) -> Result<X11CursorCapabilities, X11Error> {
        let s = self.cursor_raster_support()?;
        Ok(X11CursorCapabilities {
            policy: self.cursor_policy,
            argb: matches!(s, CursorRasterSupport::Argb { .. }),
            animation: self.cursor_policy.animate && matches!(s, CursorRasterSupport::Argb { version, .. } if (version.major, version.minor) >= (0, 8)),
        })
    }

    fn cursor_raster_support(&mut self) -> Result<CursorRasterSupport, X11Error> {
        if self.cursor_policy.prefer_argb {
            match self.cursor_argb_format() {
                Ok((version, format)) => return Ok(CursorRasterSupport::Argb { version, format }),
                Err(ref e) if e.is(ErrorKind::Unsupported) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(CursorRasterSupport::Core(self.cursor_policy.dither))
    }

    fn create_raster_cursor(&mut self, img: X11CursorImage, sup: CursorRasterSupport, res: &mut CursorResources, writes: &mut Vec<X11Request>) -> Result<u32, X11Error> {
        match sup {
            CursorRasterSupport::Argb { version, format } => self.create_argb_cursor(img, version, format, res, writes),
            CursorRasterSupport::Core(d) => self.create_core_cursor(img, d, res, writes),
        }
    }

    fn create_core_cursor(&mut self, img: X11CursorImage, dither: X11CursorDither, res: &mut CursorResources, writes: &mut Vec<X11Request>) -> Result<u32, X11Error> {
        let raster = CoreCursorRaster::new(&img, dither);
        let (pad, unit) = (usize::from(self.setup.bitmap_scanline_pad), usize::from(self.setup.bitmap_scanline_unit));
        let (unit_bytes, row_bytes) = (unit / 8, usize::from(img.width).div_ceil(pad) * pad / 8);
        let req_lim = (usize::from(self.setup.maximum_request_words) * WORD_BYTES).min(MAX_X11_IMAGE_REQUEST_BYTES);
        let rows = req_lim.checked_sub(24).map(|b| b / row_bytes).filter(|r| *r != 0).ok_or_else(|| limit("core cursor bitmap request"))?;
        let (source, mask, gc, cursor) = (self.allocate_resource()?, self.allocate_resource()?, self.allocate_resource()?, self.allocate_resource()?);
        for (i, pm) in [source, mask].into_iter().enumerate() {
            let mut b = request(53, 1, 16);
            put_u32(&mut b, pm); put_u32(&mut b, self.screen().root); put_u16(&mut b, img.width); put_u16(&mut b, img.height);
            writes.push(self.send(&b)?);
            res[i] = Some(CursorResource { opcode: OPCODE_FREE_PIXMAP, minor: 0, id: pm });
        }
        let mut b = request(OPCODE_CREATE_GC, 0, 24);
        for v in [gc, source, (1 << 2) | (1 << 3), 1, 0] { put_u32(&mut b, v); }
        writes.push(self.send(&b)?);
        res[2] = Some(CursorResource { opcode: OPCODE_FREE_GC, minor: 0, id: gc });
        for (pm, pix) in [(source, &raster.source), (mask, &raster.mask)] {
            for top in (0..usize::from(img.height)).step_by(rows) {
                let h = rows.min(usize::from(img.height) - top);
                let padded = (h * row_bytes).div_ceil(WORD_BYTES) * WORD_BYTES;
                let mut b = request(72, 0, 24 + padded);
                put_u32(&mut b, pm); put_u32(&mut b, gc);
                put_u16(&mut b, img.width); put_u16(&mut b, h as u16); put_u16(&mut b, 0); put_u16(&mut b, top as u16);
                b.extend([0, 1, 0, 0]); b.resize(24 + padded, 0);
                for y in 0..h {
                    for x in 0..usize::from(img.width) {
                        if pix[(top + y) * usize::from(img.width) + x] == 0 { continue; }
                        let bit = if self.setup.bitmap_least_significant_first { x % unit } else { unit - 1 - x % unit };
                        let byte = if self.setup.image_little_endian { bit / 8 } else { unit_bytes - 1 - bit / 8 };
                        b[24 + y * row_bytes + x / unit * unit_bytes + byte] |= 1 << (bit % 8);
                    }
                }
                writes.push(self.send(&b)?);
            }
        }
        let mut b = request(93, 0, 32);
        for v in [cursor, source, mask] { put_u32(&mut b, v); }
        for v in raster.foreground.into_iter().chain(raster.background) { put_u16(&mut b, v); }
        put_u16(&mut b, img.hotspot[0]); put_u16(&mut b, img.hotspot[1]);
        writes.push(self.send(&b)?);
        res[3] = Some(CursorResource { opcode: CURSOR_FREE_OPCODE, minor: 0, id: cursor });
        Ok(cursor)
    }

    fn cursor_argb_format(&mut self) -> Result<(X11NativeVersion, u32), X11Error> {
        if !self.setup.formats.iter().any(|f| f.depth == 32 && f.bits_per_pixel == 32 && f.scanline_pad == 32) {
            return Err(unsup("32-bit ARGB cursor pixmap"));
        }
        let ver = self.native_extension_version(X11NativeExtension::Render)?
            .filter(|v| (v.major, v.minor) >= (0, 5)).ok_or_else(|| unsup("XRender cursor version"))?;
        let req = self.send(&request(ver.opcode, 1, WORD_BYTES))?;
        let reply = self.await_core_reply(req)?;
        Ok((ver, cursor_picture_format(&reply.header, &reply.additional, ver)?))
    }

    fn create_argb_cursor(&mut self, img: X11CursorImage, ver: X11NativeVersion, fmt: u32, res: &mut CursorResources, writes: &mut Vec<X11Request>) -> Result<u32, X11Error> {
        let row_bytes = usize::from(img.width) * 4;
        let req_lim = (usize::from(self.setup.maximum_request_words) * WORD_BYTES).min(MAX_X11_IMAGE_REQUEST_BYTES);
        let rows = req_lim.checked_sub(24).map(|b| b / row_bytes).filter(|r| *r != 0).ok_or_else(|| limit("cursor image request"))?;
        let (pm, gc, pic, cursor) = (self.allocate_resource()?, self.allocate_resource()?, self.allocate_resource()?, self.allocate_resource()?);
        let mut b = request(53, 32, 16);
        put_u32(&mut b, pm); put_u32(&mut b, self.screen().root); put_u16(&mut b, img.width); put_u16(&mut b, img.height);
        writes.push(self.send(&b)?);
        res[0] = Some(CursorResource { opcode: OPCODE_FREE_PIXMAP, minor: 0, id: pm });
        let mut b = request(OPCODE_CREATE_GC, 0, 16);
        put_u32(&mut b, gc); put_u32(&mut b, pm); put_u32(&mut b, 0);
        writes.push(self.send(&b)?);
        res[1] = Some(CursorResource { opcode: OPCODE_FREE_GC, minor: 0, id: gc });
        for top in (0..usize::from(img.height)).step_by(rows) {
            let h = rows.min(usize::from(img.height) - top);
            let (first, count) = (top * usize::from(img.width), h * usize::from(img.width));
            let mut b = request(72, 2, 24 + h * row_bytes);
            put_u32(&mut b, pm); put_u32(&mut b, gc);
            put_u16(&mut b, img.width); put_u16(&mut b, h as u16); put_u16(&mut b, 0); put_u16(&mut b, top as u16);
            b.extend([0, 32, 0, 0]);
            for p in &img.pixels[first..first + count] {
                let [r, g, bl] = premul(*p);
                let packed = (u32::from(p.alpha) << 24) | (r << 16) | (g << 8) | bl;
                b.extend(if self.setup.image_little_endian { packed.to_le_bytes() } else { packed.to_be_bytes() });
            }
            writes.push(self.send(&b)?);
        }
        let mut b = request(ver.opcode, 4, 20);
        for v in [pic, pm, fmt, 0] { put_u32(&mut b, v); }
        writes.push(self.send(&b)?);
        res[2] = Some(CursorResource { opcode: ver.opcode, minor: 7, id: pic });
        let mut b = request(ver.opcode, 27, 16);
        put_u32(&mut b, cursor); put_u32(&mut b, pic); put_u16(&mut b, img.hotspot[0]); put_u16(&mut b, img.hotspot[1]);
        writes.push(self.send(&b)?);
        res[3] = Some(CursorResource { opcode: CURSOR_FREE_OPCODE, minor: 0, id: cursor });
        Ok(cursor)
    }
}

struct CoreCursorRaster { source: Vec<u8>, mask: Vec<u8>, foreground: [u16; 3], background: [u16; 3] }

fn premul(p: RgbaPixel) -> [u32; 3] { [p.red, p.green, p.blue].map(|c| (u32::from(c) * u32::from(p.alpha) + 127) / 255) }
fn brightness(p: RgbaPixel) -> u32 {
    if p.alpha == 0 { return 0; }
    let ch = premul(p).map(|c| (c * 256 / u32::from(p.alpha)).min(255));
    (ch[0] * 153 + ch[1] * 301 + ch[2] * 58) >> 9
}

impl CoreCursorRaster {
    fn new(img: &X11CursorImage, dither: X11CursorDither) -> Self {
        let mut r = Self { source: vec![0; img.pixels.len()], mask: vec![0; img.pixels.len()], foreground: [0; 3], background: [u16::MAX; 3] };
        match dither {
            X11CursorDither::Threshold | X11CursorDither::Ordered => {
                const ORD: [[u32; 2]; 2] = [[1, 3], [4, 2]];
                for (i, &p) in img.pixels.iter().enumerate() {
                    let (a, br) = (u32::from(p.alpha), brightness(p));
                    let (op, dark) = if dither == X11CursorDither::Threshold {
                        (a >= 128, br <= 128)
                    } else {
                        let t = ORD[(i / usize::from(img.width)) % 2][(i % usize::from(img.width)) % 2];
                        ((a * 5 + 127) / 255 > t, (br * 5 + 127) / 255 <= t)
                    };
                    r.mask[i] = u8::from(op); r.source[i] = u8::from(op && dark);
                }
            }
            X11CursorDither::Median => r.median(img),
            X11CursorDither::Diffuse => r.diffuse(img),
        }
        r
    }

    fn median(&mut self, img: &X11CursorImage) {
        let color = |p: RgbaPixel| premul(p).map(|c| if p.alpha == 0 { 0 } else { c * 255 / u32::from(p.alpha) });
        let (mut colors, mut min, mut max) = (Vec::with_capacity(img.pixels.len()), [255u32; 3], [0u32; 3]);
        for &p in img.pixels.iter().filter(|p| p.alpha >= 128) {
            let ch = color(p);
            for a in 0..3 { min[a] = min[a].min(ch[a]); max[a] = max[a].max(ch[a]); }
            colors.push(ch);
        }
        if colors.is_empty() { return; }
        let rg = |a: usize| max[a] - min[a];
        let axis = if rg(1) >= rg(0) && rg(1) >= rg(2) { 1 } else if rg(0) >= rg(2) { 0 } else { 2 };
        colors.sort_unstable_by_key(|c| c[axis]);
        let (split, median) = (colors.len() / 2, colors[colors.len() / 2][axis]);
        let avg = |cs: &[[u32; 3]]| -> [u16; 3] {
            if cs.is_empty() { return [0; 3]; }
            let mut t = [0u64; 3];
            for c in cs { for a in 0..3 { t[a] += u64::from(c[a]); } }
            t.map(|s| { let ch = (s / cs.len() as u64) as u16; ch | (ch << 8) })
        };
        self.foreground = avg(&colors[..split]);
        self.background = avg(&colors[split..]);
        for (i, &p) in img.pixels.iter().enumerate() {
            let op = p.alpha >= 128;
            self.mask[i] = u8::from(op);
            self.source[i] = u8::from(op && color(p)[axis] < median);
        }
    }

    fn diffuse(&mut self, img: &X11CursorImage) {
        let mut ints = vec![0i64; img.pixels.len()];
        let mut alphas = vec![0i64; img.pixels.len()];
        let (mut min, mut max) = (255i64, 0i64);
        for (i, &p) in img.pixels.iter().enumerate() {
            let v = i64::from(brightness(p));
            ints[i] = v; alphas[i] = i64::from(p.alpha); min = min.min(v); max = max.max(v);
        }
        let (mid, w, h) = ((max + min + 1) / 2, usize::from(img.width), usize::from(img.height));
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let (op, light) = (alphas[i] >= 128, ints[i] >= mid);
                self.mask[i] = u8::from(op); self.source[i] = u8::from(!light);
                let ae = alphas[i] - if op { 255 } else { 0 };
                let ie = ints[i] - if light { max } else { min };
                let spread = |vals: &mut [i64], err: i64| {
                    let p = [7, 3, 5].map(|k| (err * k) >> 4);
                    if x + 1 < w { vals[i + 1] += p[0]; }
                    if y + 1 < h {
                        if x != 0 { vals[i + w - 1] += p[1]; }
                        vals[i + w] += p[2];
                        if x + 1 < w { vals[i + w + 1] += err - p[0] - p[1] - p[2]; }
                    }
                };
                spread(&mut alphas, ae); spread(&mut ints, ie);
            }
        }
        let gray = |v: i64| { let v = v as u16; [v | (v << 8); 3] };
        self.foreground = gray(min); self.background = gray(max);
    }
}

fn cursor_picture_format(header: &[u8], additional: &[u8], ver: X11NativeVersion) -> Result<u32, X11Error> {
    let mut f = Cursor::new(header); f.skip(CORE_REPLY_DATA_OFFSET)?;
    let (formats, screens, depths, visuals) = (f.u32()? as usize, f.u32()? as usize, f.u32()? as usize, f.u32()? as usize);
    let subpixels = if (ver.major, ver.minor) >= (0, 6) { f.u32()? as usize } else { f.skip(WORD_BYTES)?; 0 };
    if subpixels > screens { return Err(invalid("XRender cursor subpixel count")); }
    let (mut body, mut selected) = (Cursor::new(additional), None);
    for _ in 0..formats {
        let mut fmt = Cursor::new(body.take(28)?);
        let (id, direct, depth, _) = (fmt.u32()?, fmt.u8()? == 1, fmt.u8()?, fmt.skip(2)?);
        let mut ch = [0u16; 8];
        for c in &mut ch { *c = fmt.u16()?; }
        if id != 0 && direct && depth == 32 && ch == [16, 255, 8, 255, 0, 255, 24, 255] { selected.get_or_insert(id); }
    }
    let (mut ad, mut av) = (0usize, 0usize);
    for _ in 0..screens {
        let n = body.u32()? as usize; body.skip(WORD_BYTES)?; ad += n;
        for _ in 0..n { body.skip(2)?; let v = usize::from(body.u16()?); body.skip(WORD_BYTES)?; av += v; body.skip(v * 8)?; }
    }
    body.skip(subpixels * WORD_BYTES)?;
    if ad != depths || av != visuals || body.remaining() != 0 { return Err(invalid("XRender cursor format extent")); }
    selected.ok_or_else(|| unsup("XRender ARGB32 cursor format"))
}
