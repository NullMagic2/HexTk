//! Double-buffered `wl_shm` surface and cursor buffer allocator for smooth Wayland CPU fallback.

#![allow(unsafe_code)]

use super::ffi::{
    MAP_FAILED, MAP_SHARED, MFD_CLOEXEC, PROT_READ, PROT_WRITE, WL_SHM_FORMAT_ARGB8888,
    WL_SHM_FORMAT_XRGB8888, WaylandClientLib, WlArgument, WlMessage, WlProxy, close, ftruncate,
    memfd_create, mmap, munmap,
};
use crate::geometry::PixelRect;
use crate::gpu::scene::add_damage;
use crate::surface::RgbaPixel;
use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct ShmSlot {
    pub buffer: *mut WlProxy,
    pool: *mut WlProxy,
    data: *mut u8,
    size: usize,
    pub width: u32,
    pub height: u32,
    // True once this slot has received an initial full-buffer write.
    initialized: bool,
    // All backing changes since this particular slot was last submitted.
    missing: Vec<PixelRect>,
    busy: Arc<AtomicBool>,
    // Raw clone of `busy` handed to wl_buffer.release dispatcher; freed on destroy.
    busy_raw: *const AtomicBool,
}

unsafe impl Send for ShmSlot {}

unsafe extern "C" fn shm_buffer_release_dispatcher(
    _impl: *const c_void,
    _target: *mut c_void,
    opcode: u32,
    _msg: *const WlMessage,
    _args: *mut WlArgument,
) -> c_int {
    if opcode == 0 && !_impl.is_null() {
        let busy = unsafe { &*(_impl.cast::<AtomicBool>()) };
        busy.store(false, Ordering::Release);
    }
    0
}

impl ShmSlot {
    pub fn create(
        wl: &WaylandClientLib,
        shm: *mut WlProxy,
        width: u32,
        height: u32,
        alpha: bool,
    ) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);
        let stride = w
            .checked_mul(4)
            .ok_or_else(|| "shm stride overflow".to_owned())?;
        let size = (stride as usize)
            .checked_mul(h as usize)
            .ok_or_else(|| "shm size overflow".to_owned())?;

        let fd = unsafe { memfd_create(c"hextk-wl-shm".as_ptr(), MFD_CLOEXEC) };
        if fd < 0 {
            return Err("memfd_create failed for Wayland wl_shm buffer".into());
        }
        if unsafe { ftruncate(fd, size as i64) } < 0 {
            unsafe { close(fd) };
            return Err("ftruncate failed for Wayland wl_shm buffer".into());
        }
        let mapped = unsafe {
            mmap(
                ptr::null_mut(),
                size,
                PROT_READ | PROT_WRITE,
                MAP_SHARED,
                fd,
                0,
            )
        };
        if mapped.is_null() || mapped == MAP_FAILED {
            unsafe { close(fd) };
            return Err("mmap failed for Wayland wl_shm buffer".into());
        }

        let mut pool_args = [
            WlArgument::new_id(),
            WlArgument::fd(fd),
            WlArgument::int(size as i32),
        ];
        let pool = unsafe { wl.create(shm, 0, wl.wl_shm_pool_interface, &mut pool_args) };
        unsafe { close(fd) };
        if pool.is_null() {
            unsafe { munmap(mapped, size) };
            return Err("wl_shm.create_pool failed".into());
        }

        let format = if alpha {
            WL_SHM_FORMAT_ARGB8888
        } else {
            WL_SHM_FORMAT_XRGB8888
        };
        let mut buf_args = [
            WlArgument::new_id(),
            WlArgument::int(0),
            WlArgument::int(w as i32),
            WlArgument::int(h as i32),
            WlArgument::int(stride as i32),
            WlArgument::uint(format),
        ];
        let buffer = unsafe { wl.create(pool, 0, wl.wl_buffer_interface, &mut buf_args) };
        if buffer.is_null() {
            unsafe {
                wl.call_destroy(pool, 1);
                munmap(mapped, size);
            }
            return Err("wl_shm_pool.create_buffer failed".into());
        }

        let busy = Arc::new(AtomicBool::new(false));
        let busy_raw = Arc::into_raw(Arc::clone(&busy));
        unsafe {
            (wl.proxy_add_dispatcher)(
                buffer,
                shm_buffer_release_dispatcher,
                busy_raw.cast(),
                ptr::null_mut(),
            );
        }

        Ok(Self {
            buffer,
            pool,
            data: mapped.cast(),
            size,
            width: w,
            height: h,
            initialized: false,
            missing: Vec::new(),
            busy,
            busy_raw,
        })
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    pub(crate) fn mark_busy(&self) {
        self.busy.store(true, Ordering::Release);
    }

    pub(crate) fn write_rgba(&mut self, pixels: &[RgbaPixel], alpha: bool) {
        let count = (self.width as usize)
            .saturating_mul(self.height as usize)
            .min(pixels.len());
        let dst = unsafe { std::slice::from_raw_parts_mut(self.data.cast::<u32>(), count) };
        if !self.initialized {
            // Newly allocated buffers and cursor images need every pixel once.
            Self::convert(dst, pixels, alpha);
            self.initialized = true;
            self.missing.clear();
        } else {
            let stride = self.width as usize;
            for rect in self.missing.drain(..) {
                for y in rect.y()..rect.bottom() {
                    let start = y as usize * stride + rect.x() as usize;
                    let end = start + rect.width() as usize;
                    Self::convert(&mut dst[start..end], &pixels[start..end], alpha);
                }
            }
        }
    }

    fn convert(dst: &mut [u32], pixels: &[RgbaPixel], alpha: bool) {
        if alpha {
            // Wayland ARGB8888 is premultiplied BGRA in little-endian memory.
            for (word, px) in dst.iter_mut().zip(pixels) {
                let a = u32::from(px.alpha);
                let (r, g, b) = if a == 255 {
                    (u32::from(px.red), u32::from(px.green), u32::from(px.blue))
                } else if a == 0 {
                    (0, 0, 0)
                } else {
                    (
                        (u32::from(px.red) * a + 127) / 255,
                        (u32::from(px.green) * a + 127) / 255,
                        (u32::from(px.blue) * a + 127) / 255,
                    )
                };
                *word = (a << 24) | (r << 16) | (g << 8) | b;
            }
        } else {
            for (word, px) in dst.iter_mut().zip(pixels) {
                *word = 0xff00_0000
                    | (u32::from(px.red) << 16)
                    | (u32::from(px.green) << 8)
                    | u32::from(px.blue);
            }
        }
    }

    pub fn destroy(&mut self, wl: &WaylandClientLib) {
        if !self.buffer.is_null() {
            unsafe { wl.call_destroy(self.buffer, 0) };
            self.buffer = ptr::null_mut();
        }
        if !self.pool.is_null() {
            unsafe { wl.call_destroy(self.pool, 1) };
            self.pool = ptr::null_mut();
        }
        if !self.data.is_null() {
            unsafe { munmap(self.data.cast(), self.size) };
            self.data = ptr::null_mut();
        }
        if !self.busy_raw.is_null() {
            unsafe { drop(Arc::from_raw(self.busy_raw)) };
            self.busy_raw = ptr::null();
        }
    }
}

/// Double-buffered `wl_shm` backing for a single Wayland window.
#[derive(Default)]
pub(super) struct ShmSurface {
    slots: [Option<ShmSlot>; 2],
    alpha: bool,
    backing: Vec<RgbaPixel>,
    pending: Vec<PixelRect>,
    width: u32,
    height: u32,
}

impl ShmSurface {
    pub(crate) fn present_rect(
        &mut self,
        wl: &WaylandClientLib,
        shm: *mut WlProxy,
        surface: *mut WlProxy,
        win_w: u32,
        win_h: u32,
        scale: i32,
        alpha: bool,
        defer: bool,
        composite_child: bool,
        src_pixels: &[RgbaPixel],
        src_w: u32,
        src_h: u32,
        dst_x: i32,
        dst_y: i32,
    ) -> Result<(), String> {
        let w = win_w.max(1);
        let h = win_h.max(1);
        let bounds = PixelRect::new(0, 0, w, h).expect("window bounds");
        if self.width != w || self.height != h || self.alpha != alpha {
            // A child or caret may be the first upload after a resize.
            // Keep the overlapping part of the last frame until Expose repaints it.
            let fill = if alpha { RgbaPixel::TRANSPARENT } else { RgbaPixel::BLACK };
            let mut next = vec![fill; w as usize * h as usize];
            if self.width != 0 {
                let overlap = w.min(self.width) as usize;
                for (old, new) in self.backing.chunks_exact(self.width as usize)
                    .zip(next.chunks_exact_mut(w as usize))
                {
                    new[..overlap].copy_from_slice(&old[..overlap]);
                }
            }
            self.backing = next;
            self.pending.clear();
            self.pending.push(bounds);
            self.width = w;
            self.height = h;
            self.alpha = alpha;
            self.destroy_slots(wl);
        }

        // Blit only the clamped sub-rectangle into retained window backing.
        let copy_x0 = dst_x.max(0);
        let copy_y0 = dst_y.max(0);
        let copy_x1 = dst_x.saturating_add(src_w as i32).min(w as i32);
        let copy_y1 = dst_y.saturating_add(src_h as i32).min(h as i32);
        if copy_x1 > copy_x0 && copy_y1 > copy_y0 {
            let sx0 = (copy_x0 - dst_x) as usize;
            let sy0 = (copy_y0 - dst_y) as usize;
            let copy_w = (copy_x1 - copy_x0) as usize;
            let copy_h = (copy_y1 - copy_y0) as usize;
            let src_stride = src_w as usize;
            let dst_stride = w as usize;
            for row in 0..copy_h {
                let src_start = (sy0 + row) * src_stride + sx0;
                let Some(src_row) = src_pixels.get(src_start..src_start + copy_w) else {
                    break;
                };
                let dst_start = (copy_y0 as usize + row) * dst_stride + copy_x0 as usize;
                let dst_row = &mut self.backing[dst_start..dst_start + copy_w];
                if !composite_child || RgbaPixel::all_opaque(src_row) {
                    dst_row.copy_from_slice(src_row);
                } else {
                    for (dst, &px) in dst_row.iter_mut().zip(src_row) {
                        *dst = if px.alpha < 255 {
                            px.source_over(*dst)
                        } else {
                            px
                        };
                    }
                }
            }
        }

        let upload = PixelRect::new(i64::from(dst_x), i64::from(dst_y), src_w, src_h)
            .expect("i32 offset and u32 extent");
        if let Some(clip) = upload.intersection(bounds) {
            add_damage(&mut self.pending, clip);
            for slot in self.slots.iter_mut().flatten() {
                add_damage(&mut slot.missing, clip);
            }
        }
        if !defer {
            let _ = self.retry_pending(wl, shm, surface, scale)?;
        }
        Ok(())
    }

    pub(crate) fn retry_pending(&mut self, wl: &WaylandClientLib, shm: *mut WlProxy,
                         surface: *mut WlProxy, scale: i32) -> Result<bool, String> {
        if self.pending.is_empty() {
            return Ok(false);
        }
        let (w, h, alpha) = (self.width, self.height, self.alpha);
        // Coalesce in backing until wl_buffer.release. Never write a busy slot.
        let Some(idx) = self.slots.iter().position(|s| s.as_ref().is_none_or(|s| !s.is_busy())) else {
            return Ok(false);
        };
        if self.slots[idx].is_none() {
            self.slots[idx] = Some(ShmSlot::create(wl, shm, w, h, alpha)?);
        }
        let slot = self.slots[idx].as_mut().expect("slot initialized");
        slot.write_rgba(&self.backing, alpha);
        slot.mark_busy();

        unsafe {
            // wl_surface.set_buffer_scale (opcode 8, available since v3)
            if scale > 1 && (wl.proxy_get_version)(surface) >= 3 {
                let mut scale_args = [WlArgument::int(scale)];
                wl.call(surface, 8, &mut scale_args);
            }
            // wl_surface.attach (opcode 1)
            let mut attach_args = [
                WlArgument::obj(slot.buffer.cast()),
                WlArgument::int(0),
                WlArgument::int(0),
            ];
            wl.call(surface, 1, &mut attach_args);
            // wl_surface.damage_buffer (opcode 9 since v4) or damage (opcode 2)
            if (wl.proxy_get_version)(surface) >= 4 {
                for rect in &self.pending {
                    let mut args = [rect.x() as i32, rect.y() as i32, rect.width() as i32,
                        rect.height() as i32].map(WlArgument::int);
                    wl.call(surface, 9, &mut args);
                }
            } else {
                let s = i64::from(scale.max(1));
                for rect in &self.pending {
                    let x0 = rect.x().div_euclid(s) as i32;
                    let y0 = rect.y().div_euclid(s) as i32;
                    let x1 = (rect.right() + s - 1).div_euclid(s) as i32;
                    let y1 = (rect.bottom() + s - 1).div_euclid(s) as i32;
                    let mut args = [x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)].map(WlArgument::int);
                    wl.call(surface, 2, &mut args);
                }
            }
            self.pending.clear();
            // wl_surface.commit (opcode 6)
            wl.call(surface, 6, &mut []);
        }
        Ok(true)
    }

    pub(crate) fn backing_pixels(&self) -> (u32, u32, &[RgbaPixel]) {
        (self.width, self.height, &self.backing)
    }

    pub(crate) fn destroy_slots(&mut self, wl: &WaylandClientLib) {
        for slot in &mut self.slots {
            if let Some(mut s) = slot.take() {
                s.destroy(wl);
            }
        }
    }
}

#[test]
fn reused_shm_slot_updates_only_missed_rectangles() {
    let mut words = [0u32; 12];
    let mut slot = ShmSlot {
        buffer: ptr::null_mut(),
        pool: ptr::null_mut(),
        data: words.as_mut_ptr().cast(),
        size: std::mem::size_of_val(&words),
        width: 4,
        height: 3,
        initialized: false,
        missing: Vec::new(),
        busy: Arc::new(AtomicBool::new(false)),
        busy_raw: ptr::null(),
    };
    slot.write_rgba(&[RgbaPixel::BLACK; 12], false);
    assert_eq!(words, [0xff00_0000; 12]);
    add_damage(&mut slot.missing, PixelRect::new(1, 0, 2, 2).unwrap());
    add_damage(&mut slot.missing, PixelRect::new(3, 2, 1, 1).unwrap());
    slot.write_rgba(&[RgbaPixel::WHITE; 12], false);
    assert!(slot.missing.is_empty());
    for (i, word) in words.into_iter().enumerate() {
        assert_eq!(word, if [1, 2, 5, 6, 11].contains(&i) { u32::MAX } else { 0xff00_0000 });
    }
    // Once initialized, an empty missing list must not rewrite the whole buffer.
    let snapshot = words;
    slot.write_rgba(&[RgbaPixel::new(10, 20, 30, 255); 12], false);
    assert_eq!(words, snapshot);
}
