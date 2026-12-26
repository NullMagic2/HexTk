//! GDI `CreateDIBSection` partial-damage blitter and `UpdateLayeredWindow` alpha presenter.
//!
//! Keeps all `unsafe` Win32 GDI calls isolated in `crate::win32::ffi` while providing
//! cross-platform RGBA → BGRA conversion (opaque and premultiplied alpha), nested-child
//! clipping, partial-damage tracking, and CPU pixel readback.

#![deny(unsafe_code)]
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use crate::geometry::PixelDimensions;
use crate::surface::{CpuSurface, RgbaPixel};

/// Clipped sub-rectangle mapping source pixels `(src_x, src_y)` to destination `(dst_x, dst_y)`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdiUploadClip {
    pub src_x: u32,
    pub src_y: u32,
    pub dst_x: u32,
    pub dst_y: u32,
    pub width: u32,
    pub height: u32,
}

/// Computes the intersection of a source image placed at `(dst_x, dst_y)` against a
/// half-open clip rectangle `(cx0, cy0, cx1, cy1)` inside a target surface `(win_w, win_h)`.
pub(crate) fn clip_upload_rect(
    dst_x: i32,
    dst_y: i32,
    src_w: u32,
    src_h: u32,
    clip: (i32, i32, i32, i32),
    win_w: u32,
    win_h: u32,
) -> Option<GdiUploadClip> {
    let (cx0, cy0, cx1, cy1) = clip;
    let bx0 = cx0.max(0);
    let by0 = cy0.max(0);
    let bx1 = cx1.min(win_w as i32);
    let by1 = cy1.min(win_h as i32);
    let ix0 = dst_x.max(bx0);
    let iy0 = dst_y.max(by0);
    let ix1 = dst_x.saturating_add(src_w as i32).min(bx1);
    let iy1 = dst_y.saturating_add(src_h as i32).min(by1);
    if ix1 <= ix0 || iy1 <= iy0 {
        return None;
    }
    Some(GdiUploadClip {
        src_x: (ix0 - dst_x) as u32,
        src_y: (iy0 - dst_y) as u32,
        dst_x: ix0 as u32,
        dst_y: iy0 as u32,
        width: (ix1 - ix0) as u32,
        height: (iy1 - iy0) as u32,
    })
}

/// Premultiplies a single channel by alpha using exact integer rounding (`(c * a + 127) / 255`).
#[inline]
pub(crate) const fn premul_u8(channel: u8, alpha: u8) -> u8 {
    (((channel as u16) * (alpha as u16) + 127) / 255) as u8
}

/// Copies a clipped sub-rectangle from straight-alpha `RgbaPixel`s into a top-down 32-bit
/// BGRA destination buffer (`dst_stride_px` pixels per row).
///
/// When `premultiply_alpha` is true (required for `UpdateLayeredWindow` with `AC_SRC_ALPHA`),
/// RGB channels are premultiplied by alpha; otherwise RGB channels are written verbatim with
/// `0xFF` alpha for opaque `BitBlt` presentation.
pub(crate) fn blit_rgba_to_bgra(
    src: &[RgbaPixel],
    src_stride_px: u32,
    dst_bgra: &mut [u8],
    dst_stride_px: u32,
    clip: GdiUploadClip,
    premultiply_alpha: bool,
) {
    let src_stride = src_stride_px as usize;
    let dst_stride = (dst_stride_px as usize) * 4;
    let row_px = clip.width as usize;
    for row in 0..(clip.height as usize) {
        let s_off = (clip.src_y as usize + row) * src_stride + clip.src_x as usize;
        let d_off = (clip.dst_y as usize + row) * dst_stride + (clip.dst_x as usize) * 4;
        if s_off + row_px > src.len() || d_off + row_px * 4 > dst_bgra.len() {
            break;
        }
        let s_row = &src[s_off..s_off + row_px];
        let d_row = &mut dst_bgra[d_off..d_off + row_px * 4];
        if premultiply_alpha {
            for (px, out) in s_row.iter().zip(d_row.chunks_exact_mut(4)) {
                let a = px.alpha;
                if a == 255 {
                    out[0] = px.blue;
                    out[1] = px.green;
                    out[2] = px.red;
                    out[3] = 255;
                } else if a == 0 {
                    out[0] = 0;
                    out[1] = 0;
                    out[2] = 0;
                    out[3] = 0;
                } else {
                    out[0] = premul_u8(px.blue, a);
                    out[1] = premul_u8(px.green, a);
                    out[2] = premul_u8(px.red, a);
                    out[3] = a;
                }
            }
        } else {
            for (px, out) in s_row.iter().zip(d_row.chunks_exact_mut(4)) {
                out[0] = px.blue;
                out[1] = px.green;
                out[2] = px.red;
                out[3] = px.alpha;
            }
        }
    }
}

/// Retained CPU GDI surface attached to a top-level Win32 window.
///
/// Backed by a top-down 32-bit BGRA `CreateDIBSection` on Windows and a portable BGRA
/// pixel vector on all platforms so partial-damage uploads and readback are unit-testable
/// everywhere.
pub(crate) struct Win32GdiSurface {
    width: u32,
    height: u32,
    layered_alpha: bool,
    backing_bgra: Vec<u8>,
    #[cfg(target_os = "windows")]
    dib: Option<super::ffi::Win32DibSurface>,
    last_damage: Option<GdiUploadClip>,
    present_count: u64,
}

impl Win32GdiSurface {
    pub(crate) fn new(layered_alpha: bool) -> Self {
        Self {
            width: 0,
            height: 0,
            layered_alpha,
            backing_bgra: Vec::new(),
            #[cfg(target_os = "windows")]
            dib: None,
            last_damage: None,
            present_count: 0,
        }
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) const fn is_layered_alpha(&self) -> bool {
        self.layered_alpha
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) const fn last_damage(&self) -> Option<GdiUploadClip> {
        self.last_damage
    }

    #[cfg(test)]
    pub(crate) const fn present_count(&self) -> u64 {
        self.present_count
    }

    #[cfg(test)]
    pub(crate) fn backing_bgra(&self) -> &[u8] {
        &self.backing_bgra
    }

    fn ensure_backing(&mut self, width: u32, height: u32, layered_alpha: bool) {
        let (w, h) = (width.max(1), height.max(1));
        if self.width != w || self.height != h || self.layered_alpha != layered_alpha {
            self.width = w;
            self.height = h;
            self.layered_alpha = layered_alpha;
            self.backing_bgra.clear();
            self.backing_bgra.resize((w as usize) * (h as usize) * 4, 0);
        }
    }

    /// Uploads a clipped RGBA rectangle into the retained BGRA backing and presents it
    /// via `BitBlt` (partial dirty rect) or `UpdateLayeredWindow` (premultiplied alpha).
    pub(crate) fn present_rect(
        &mut self,
        #[cfg(target_os = "windows")] host: Option<&super::ffi::Win32Host>,
        hwnd: usize,
        window_pos: (i32, i32),
        win_w: u32,
        win_h: u32,
        layered_alpha: bool,
        src: &[RgbaPixel],
        src_w: u32,
        src_h: u32,
        dst_x: i32,
        dst_y: i32,
        clip: (i32, i32, i32, i32),
    ) -> Option<GdiUploadClip> {
        self.ensure_backing(win_w, win_h, layered_alpha);
        let region = clip_upload_rect(dst_x, dst_y, src_w, src_h, clip, self.width, self.height)?;
        blit_rgba_to_bgra(
            src,
            src_w,
            &mut self.backing_bgra,
            self.width,
            region,
            self.layered_alpha,
        );
        self.last_damage = Some(region);
        self.present_count = self.present_count.saturating_add(1);

        #[cfg(target_os = "windows")]
        if hwnd != 0
            && let Some(host) = host
        {
            let dib = self.dib.get_or_insert_with(|| super::ffi::Win32DibSurface::new(host.api()));
            if dib.ensure_size(self.width, self.height) {
                dib.copy_bgra_rect(
                    &self.backing_bgra,
                    self.width,
                    region.dst_x,
                    region.dst_y,
                    region.width,
                    region.height,
                );
                if self.layered_alpha {
                    dib.update_layered(hwnd, window_pos.0, window_pos.1);
                } else {
                    dib.bit_blt_rect(
                        hwnd,
                        region.dst_x as i32,
                        region.dst_y as i32,
                        region.width as i32,
                        region.height as i32,
                    );
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (hwnd, window_pos);

        Some(region)
    }

    /// Re-blits a dirty rectangle from the retained DIB backing onto `hwnd` (e.g., on `WM_PAINT`).
    pub(crate) fn repaint_rect(
        &self,
        hwnd: usize,
        window_pos: (i32, i32),
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) {
        #[cfg(target_os = "windows")]
        if hwnd != 0
            && let Some(dib) = &self.dib
        {
            if self.layered_alpha {
                dib.update_layered(hwnd, window_pos.0, window_pos.1);
            } else {
                dib.bit_blt_rect(hwnd, x, y, w as i32, h as i32);
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (hwnd, window_pos, x, y, w, h);
    }

    /// Reads a rectangle back from the retained BGRA backing into a `CpuSurface` (`RgbaPixel`).
    pub(crate) fn read_rect_rgba(&self, x: i32, y: i32, w: u32, h: u32) -> Option<CpuSurface> {
        let dims = PixelDimensions::new(w.max(1), h.max(1)).ok()?;
        let mut surf = CpuSurface::new(dims, RgbaPixel::BLACK).ok()?;
        if self.width == 0 || self.height == 0 || self.backing_bgra.is_empty() {
            return Some(surf);
        }
        let stride = (self.width as usize) * 4;
        for row in 0..h {
            let sy = y + row as i32;
            if sy < 0 || sy >= self.height as i32 {
                continue;
            }
            for col in 0..w {
                let sx = x + col as i32;
                if sx < 0 || sx >= self.width as i32 {
                    continue;
                }
                let off = (sy as usize) * stride + (sx as usize) * 4;
                if off + 4 <= self.backing_bgra.len() {
                    let b = self.backing_bgra[off];
                    let g = self.backing_bgra[off + 1];
                    let r = self.backing_bgra[off + 2];
                    let a = self.backing_bgra[off + 3];
                    let _ = surf.set_pixel(col, row, RgbaPixel::new(r, g, b, a));
                }
            }
        }
        Some(surf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_upload_rect_handles_child_bounds_and_partial_overhang() {
        // 40x30 source placed at (-10, 5) clipped to child rect (0, 10, 20, 25) inside 100x100 window
        let clip = clip_upload_rect(-10, 5, 40, 30, (0, 10, 20, 25), 100, 100).unwrap();
        assert_eq!(
            clip,
            GdiUploadClip { src_x: 10, src_y: 5, dst_x: 0, dst_y: 10, width: 20, height: 15 }
        );
        // Fully outside returns None
        assert!(clip_upload_rect(50, 50, 10, 10, (0, 0, 20, 20), 100, 100).is_none());
    }

    #[test]
    fn gdi_surface_preserves_partial_damage_and_premultiplies_layered_alpha() {
        let mut opaque = Win32GdiSurface::new(false);
        let red = vec![RgbaPixel::new(200, 40, 10, 255); 4 * 4];
        let blue = vec![RgbaPixel::new(10, 20, 240, 255); 2 * 2];

        let r1 = opaque
            .present_rect(
                #[cfg(target_os = "windows")]
                None,
                0, (0, 0), 4, 4, false, &red, 4, 4, 0, 0, (0, 0, 4, 4),
            )
            .unwrap();
        assert_eq!((r1.width, r1.height), (4, 4));
        // Partial 2x2 update at (2, 1) must leave (0, 0) red and update (2, 1) to blue
        let r2 = opaque
            .present_rect(
                #[cfg(target_os = "windows")]
                None,
                0, (0, 0), 4, 4, false, &blue, 2, 2, 2, 1, (0, 0, 4, 4),
            )
            .unwrap();
        assert_eq!((r2.dst_x, r2.dst_y, r2.width, r2.height), (2, 1, 2, 2));
        assert_eq!(opaque.present_count(), 2);

        let readback = opaque.read_rect_rgba(0, 0, 4, 4).unwrap();
        assert_eq!(readback.pixel(0, 0), Some(RgbaPixel::new(200, 40, 10, 255)));
        assert_eq!(readback.pixel(2, 1), Some(RgbaPixel::new(10, 20, 240, 255)));

        // Layered alpha premultiplies RGB by alpha (e.g., 50% alpha: 128/255)
        let mut layered = Win32GdiSurface::new(true);
        let semi = [RgbaPixel::new(200, 100, 50, 128)];
        layered
            .present_rect(
                #[cfg(target_os = "windows")]
                None,
                0, (10, 20), 1, 1, true, &semi, 1, 1, 0, 0, (0, 0, 1, 1),
            )
            .unwrap();
        let bgra = layered.backing_bgra();
        assert_eq!(bgra[0], premul_u8(50, 128));  // B
        assert_eq!(bgra[1], premul_u8(100, 128)); // G
        assert_eq!(bgra[2], premul_u8(200, 128)); // R
        assert_eq!(bgra[3], 128);                 // A
    }
}
