//! Bounded CPU RGBA pixel storage, clipped compositing, and A8 box blur masks.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{PixelDimensions, PixelRect};

pub const MAX_SURFACE_PIXELS: u64 = 33_554_432;
pub(crate) const MAX_COLOR_CHANNEL: u32 = u8::MAX as u32;
pub(crate) const RGBA_CHANNEL_COUNT: usize = 4;
const ALPHA_MASK_ALIGN: usize = 4;
const ALPHA_BLUR_PASSES: usize = 3;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RgbaPixel {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl RgbaPixel {
    pub const TRANSPARENT: Self = Self::new(0, 0, 0, 0);
    pub const BLACK: Self = Self::new(0, 0, 0, u8::MAX);
    pub const WHITE: Self = Self::new(u8::MAX, u8::MAX, u8::MAX, u8::MAX);

    pub const fn new(red: u8, green: u8, blue: u8, alpha: u8) -> Self { Self { red, green, blue, alpha } }

    #[inline]
    pub(crate) fn all_opaque(pixels: &[Self]) -> bool {
        let (groups, rest) = pixels.as_chunks::<4>();
        groups.iter().all(|[a, b, c, d]| a.alpha & b.alpha & c.alpha & d.alpha == u8::MAX)
            && rest.iter().all(|p| p.alpha == u8::MAX)
    }

    #[inline]
    pub fn source_over(self, dst: Self) -> Self {
        if self.alpha == 0 { return dst; }
        if self.alpha == u8::MAX || dst.alpha == 0 { return self; }
        let sa = u32::from(self.alpha);
        let dw = u32::from(dst.alpha) * (MAX_COLOR_CHANNEL - sa);
        let sw = sa * MAX_COLOR_CHANNEL;
        let cw = sw + dw;
        let ch = |s: u8, d: u8| ((u32::from(s) * sw + u32::from(d) * dw + cw / 2) / cw) as u8;
        Self::new(ch(self.red, dst.red), ch(self.green, dst.green), ch(self.blue, dst.blue), ((cw + MAX_COLOR_CHANNEL / 2) / MAX_COLOR_CHANNEL) as u8)
    }
}

pub type SurfaceError = ToolkitError;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum AlphaBlurAxes {
    #[allow(dead_code)] None,
    #[allow(dead_code)] Horizontal,
    #[allow(dead_code)] Vertical,
    #[default] Both,
}

#[derive(Clone, Copy, Debug)]
struct AlphaBlurPass { width: u32, offset: u32 }

#[derive(Clone, Copy, Debug)]
pub(crate) struct AlphaBlurKernel {
    passes: [AlphaBlurPass; ALPHA_BLUR_PASSES],
    padding: u32,
}

impl AlphaBlurKernel {
    pub fn new(radius: f64) -> Result<Self, ToolkitError> {
        if !radius.is_finite() || radius < 0.0 {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "alpha mask: invalid radius"));
        }
        let factor = ALPHA_BLUR_PASSES as f64 * std::f64::consts::TAU.sqrt() / 4.0;
        let ir = radius.trunc() as u32;
        let w = if ir <= 1 { 1 } else { (factor * f64::from(ir)).trunc() as u32 };
        let passes = if w % 2 == 0 {
            [AlphaBlurPass { width: w, offset: (w - 1) / 2 }, AlphaBlurPass { width: w, offset: (w + 1) / 2 }, AlphaBlurPass { width: w + 1, offset: w / 2 }]
        } else {
            [AlphaBlurPass { width: w, offset: w / 2 }; ALPHA_BLUR_PASSES]
        };
        Ok(Self { passes, padding: (radius * factor * 1.5 + 0.5).floor() as u32 })
    }

    pub const fn padding(self) -> u32 { self.padding }
    const fn is_noop(self) -> bool { self.passes[0].width == 1 }
}

#[derive(Debug)]
pub(crate) struct AlphaMask {
    dimensions: PixelDimensions,
    stride: usize,
    bytes: Vec<u8>,
}

impl AlphaMask {
    pub(crate) fn from_surface(surface: &CpuSurface) -> Self {
        let dimensions = surface.dimensions();
        let w = dimensions.width() as usize;
        let stride = w.div_ceil(ALPHA_MASK_ALIGN) * ALPHA_MASK_ALIGN;
        let mut bytes = vec![0; stride * dimensions.height() as usize];
        if w > 0 {
            for (src, row) in surface.pixels().chunks_exact(w).zip(bytes.chunks_exact_mut(stride)) {
                for (p, a) in src.iter().zip(row.iter_mut()) { *a = p.alpha; }
            }
        }
        Self { dimensions, stride, bytes }
    }

    pub fn row(&self, y: u32) -> Option<&[u8]> {
        (y < self.dimensions.height()).then(|| {
            let s = y as usize * self.stride;
            &self.bytes[s..s + self.dimensions.width() as usize]
        })
    }

    pub fn blurred(&self, kernel: AlphaBlurKernel, axes: AlphaBlurAxes) -> Self {
        let horiz = matches!(axes, AlphaBlurAxes::Horizontal | AlphaBlurAxes::Both) && !kernel.is_noop();
        let vert = matches!(axes, AlphaBlurAxes::Vertical | AlphaBlurAxes::Both) && !kernel.is_noop();
        let h = self.dimensions.height() as usize;
        let mut bytes = self.bytes.clone();
        if horiz || vert {
            let mut scratch = vec![0; bytes.len()];
            if vert {
                alpha_transpose(&mut scratch, &bytes, self.stride, h);
                alpha_blur_rows(&mut scratch, &mut bytes, h, kernel);
                alpha_transpose(&mut bytes, &scratch, h, self.stride);
            }
            if horiz { alpha_blur_rows(&mut bytes, &mut scratch, self.stride, kernel); }
        }
        Self { dimensions: self.dimensions, stride: self.stride, bytes }
    }

    pub(crate) fn colored(&self, color: RgbaPixel) -> Result<CpuSurface, ToolkitError> {
        let pixels = (0..self.dimensions.height()).flat_map(|y| self.row(y).unwrap_or_default()).map(|&a| {
            let alpha = (u32::from(a) * u32::from(color.alpha) + MAX_COLOR_CHANNEL / 2) / MAX_COLOR_CHANNEL;
            RgbaPixel::new(color.red, color.green, color.blue, alpha as u8)
        }).collect();
        CpuSurface::from_pixels(self.dimensions, pixels)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("alpha mask: surface: {e:?}")))
    }
}

fn alpha_transpose(dst: &mut [u8], src: &[u8], w: usize, h: usize) {
    for x in 0..w { for y in 0..h { dst[x * h + y] = src[y * w + x]; } }
}

fn alpha_blur_rows(bytes: &mut [u8], scratch: &mut [u8], span: usize, kernel: AlphaBlurKernel) {
    for row in bytes.chunks_exact_mut(span) {
        for pass in kernel.passes {
            let (w, off) = (pass.width as usize, pass.offset as usize);
            let mut sum: u64 = row[..span.min(off + 1)].iter().map(|&v| u64::from(v)).sum();
            for x in 0..span {
                if x != 0 {
                    let enter = x + off;
                    if enter < span { sum += u64::from(row[enter]); }
                    if enter >= w { sum -= u64::from(row[enter - w]); }
                }
                scratch[x] = ((sum + u64::from(pass.width / 2)) / u64::from(pass.width)) as u8;
            }
            row.copy_from_slice(&scratch[..span]);
        }
    }
}

#[derive(Clone, Debug)]
pub struct CpuSurface {
    dimensions: PixelDimensions,
    pixels: std::sync::OnceLock<Vec<RgbaPixel>>,
    initial: RgbaPixel,
    known_opaque: bool,
}

impl CpuSurface {
    pub fn from_pixels(dimensions: PixelDimensions, pixels: Vec<RgbaPixel>) -> Result<Self, SurfaceError> {
        Self::from_upload(dimensions, pixels, false)
    }

    /// Only mark uploads opaque when the entire buffer was composited onto an opaque background.
    pub(crate) fn from_upload(dimensions: PixelDimensions, pixels: Vec<RgbaPixel>, known_opaque: bool) -> Result<Self, SurfaceError> {
        if pixels.len() != surface_pixel_count(dimensions)? {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Render, "surface: invalid pixel count"));
        }
        Ok(Self { dimensions, pixels: pixels.into(), initial: RgbaPixel::TRANSPARENT, known_opaque })
    }

    pub fn new(dimensions: PixelDimensions, initial: RgbaPixel) -> Result<Self, SurfaceError> {
        let count = surface_pixel_count(dimensions)?;
        Ok(Self { dimensions, pixels: vec![initial; count].into(), initial, known_opaque: initial.alpha == 255 })
    }

    pub const fn dimensions(&self) -> PixelDimensions { self.dimensions }

    pub(crate) fn deferred(dimensions: PixelDimensions, initial: RgbaPixel) -> Result<Self, SurfaceError> {
        surface_pixel_count(dimensions)?;
        Ok(Self { dimensions, initial, known_opaque: initial.alpha == 255, pixels: std::sync::OnceLock::new() })
    }

    pub fn pixels(&self) -> &[RgbaPixel] {
        self.pixels.get_or_init(|| vec![self.initial; self.dimensions.width() as usize * self.dimensions.height() as usize])
    }

    pub fn into_pixels(self) -> Vec<RgbaPixel> { self.pixels(); self.pixels.into_inner().unwrap() }

    // Carry the full-frame opacity check through the swap to the native uploader.
    pub(crate) fn check_opaque(&mut self) -> bool {
        self.known_opaque = self.known_opaque || RgbaPixel::all_opaque(self.pixels());
        self.known_opaque
    }

    pub(crate) fn known_opaque(&self) -> bool { self.known_opaque }

    pub fn pixels_mut(&mut self) -> &mut [RgbaPixel] {
        self.known_opaque = false;
        self.storage_mut()
    }

    fn storage_mut(&mut self) -> &mut [RgbaPixel] {
        if self.pixels.get_mut().is_none() { self.pixels(); }
        self.pixels.get_mut().unwrap()
    }

    pub(crate) fn shift_rows(&mut self, rows: u32, up: bool) {
        let count = (rows as usize * self.dimensions.width() as usize).min(self.pixels().len());
        let kept = self.pixels().len() - count;
        if up { self.pixels_mut().copy_within(count.., 0); } else { self.pixels_mut().copy_within(..kept, count); }
    }

    pub(crate) fn replace_rows(&mut self, strip: &Self, first: u32) {
        debug_assert_eq!(self.dimensions.width(), strip.dimensions.width());
        let start = (first as usize * self.dimensions.width() as usize).min(self.pixels().len());
        let count = strip.pixels().len().min(self.pixels().len() - start);
        self.pixels_mut()[start..start + count].copy_from_slice(&strip.pixels()[..count]);
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<RgbaPixel> { self.index(x, y).map(|i| self.pixels()[i]) }

    pub fn set_pixel(&mut self, x: u32, y: u32, pixel: RgbaPixel) -> Result<(), SurfaceError> {
        let i = self.index(x, y).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: out of bounds"))?;
        self.known_opaque &= pixel.alpha == 255;
        self.storage_mut()[i] = pixel;
        Ok(())
    }

    pub fn fill_rect(&mut self, rect: PixelRect, pixel: RgbaPixel) -> usize {
        let Some(c) = rect.intersection(self.dimensions.bounds()) else { return 0; };
        let area = c.width() as usize * c.height() as usize;
        if self.pixels.get().is_none() {
            if self.initial == pixel { return area; }
            if c == self.dimensions.bounds() {
                self.initial = pixel;
                self.known_opaque = pixel.alpha == 255;
                return area;
            }
        }
        self.known_opaque = pixel.alpha == 255 && (self.known_opaque || c == self.dimensions.bounds());
        let w = c.width() as usize;
        for row in c.y()..c.bottom() {
            let s = self.row_index(c.x() as u32, row as u32);
            self.storage_mut()[s..s + w].fill(pixel);
        }
        area
    }

    pub(crate) fn row_mut(&mut self, x: u32, y: u32, w: usize) -> Option<&mut [RgbaPixel]> {
        self.known_opaque = false;
        self.blend_row_mut(x, y, w)
    }

    /// For source-over blending and opaque fills only. Neither can reduce alpha.
    pub(crate) fn blend_row_mut(&mut self, x: u32, y: u32, w: usize) -> Option<&mut [RgbaPixel]> {
        if y >= self.dimensions.height() || x as usize + w > self.dimensions.width() as usize { return None; }
        let s = self.row_index(x, y);
        self.storage_mut().get_mut(s..s + w)
    }

    pub fn composite_rect(&mut self, rect: PixelRect, source: RgbaPixel) -> usize {
        if source.alpha == u8::MAX { return self.fill_rect(rect, source); }
        let Some(c) = rect.intersection(self.dimensions.bounds()) else { return 0; };
        let w = c.width() as usize;
        for row in c.y()..c.bottom() {
            let s = self.row_index(c.x() as u32, row as u32);
            for p in &mut self.storage_mut()[s..s + w] { *p = source.source_over(*p); }
        }
        w * c.height() as usize
    }

    pub fn blit(&mut self, src: &Self, src_rect: PixelRect, dx: i64, dy: i64) -> Result<usize, SurfaceError> {
        self.blit_with_opacity(src, src_rect, dx, dy, 1.0)
    }

    pub(crate) fn blit_with_opacity(&mut self, src: &Self, src_rect: PixelRect, dx: i64, dy: i64, opacity: f64) -> Result<usize, SurfaceError> {
        let ovf = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "geometry: coordinate overflow");
        let Some(sc) = src_rect.intersection(src.dimensions.bounds()) else { return Ok(0); };
        let tx = dx.checked_add(sc.x().checked_sub(src_rect.x()).ok_or_else(ovf)?).ok_or_else(ovf)?;
        let ty = dy.checked_add(sc.y().checked_sub(src_rect.y()).ok_or_else(ovf)?).ok_or_else(ovf)?;
        let target = PixelRect::new(tx, ty, sc.width(), sc.height())?;
        let Some(tc) = target.intersection(self.dimensions.bounds()) else { return Ok(0); };
        let (sx, sy, w) = (sc.x() + (tc.x() - target.x()), sc.y() + (tc.y() - target.y()), tc.width() as usize);
        for row in 0..tc.height() {
            let s = &src.pixels()[src.row_index(sx as u32, sy as u32 + row)..][..w];
            let d_idx = self.row_index(tc.x() as u32, tc.y() as u32 + row);
            let d = &mut self.storage_mut()[d_idx..][..w];
            if opacity == 1.0 {
                if src.known_opaque || RgbaPixel::all_opaque(s) { d.copy_from_slice(s); continue; }
                for (sb, db) in s.chunks(32).zip(d.chunks_mut(32)) {
                    if RgbaPixel::all_opaque(sb) { db.copy_from_slice(sb); }
                    else if sb.iter().fold(0, |a, p| a | p.alpha) != 0 {
                        for (p, dst) in sb.iter().zip(db) { *dst = p.source_over(*dst); }
                    }
                }
            } else {
                for (mut p, dst) in s.iter().copied().zip(d) {
                    p.alpha = (f64::from(p.alpha) * opacity).round() as u8;
                    *dst = p.source_over(*dst);
                }
            }
        }
        Ok(w * tc.height() as usize)
    }

    pub(crate) fn copy_rect_from(&mut self, src: &Self, origin: (u32, u32), rect: PixelRect) {
        let w = rect.width() as usize;
        for (row, y) in (rect.y()..rect.bottom()).enumerate() {
            let inp = src.row_index(origin.0, origin.1 + row as u32);
            let out = self.row_index(rect.x() as u32, y as u32);
            self.pixels_mut()[out..out + w].copy_from_slice(&src.pixels()[inp..inp + w]);
        }
    }

    fn index(&self, x: u32, y: u32) -> Option<usize> {
        (x < self.dimensions.width() && y < self.dimensions.height()).then(|| self.row_index(x, y))
    }
    fn row_index(&self, x: u32, y: u32) -> usize { y as usize * self.dimensions.width() as usize + x as usize }
}

fn surface_pixel_count(d: PixelDimensions) -> Result<usize, SurfaceError> {
    let c = d.pixel_count();
    if c > MAX_SURFACE_PIXELS { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: pixel limit exceeded")); }
    usize::try_from(c).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: allocation size overflow"))
}

#[cfg(test)]
#[path = "../drawing_tests/unit/surface_deferred.rs"]
mod deferred_tests;
