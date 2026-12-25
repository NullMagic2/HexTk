//! Module: hextk_vm_view.x11_egl_import
//! Purpose: X11 DRI3 and EGL_EXT_image_dma_buf_import zero-copy texture import state machine.
//! Created: 2026-12-25
//! Architecture: Builds validated EGL_LINUX_DMA_BUF_EXT attribute lists with DRM modifier support,
//! caches imported EGLImage handles by buffer_id, and synchronizes explicit fences before sampling.

#![deny(unsafe_code)]

use crate::scanout::ScanoutFrame;
use hex_toolkit::dmabuf::{DRM_FORMAT_MOD_INVALID, DmabufFrame, SUPPORTED_DRM_FOURCCS};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const EGL_NONE: i64 = 0x3038;
pub const EGL_WIDTH: i64 = 0x3057;
pub const EGL_HEIGHT: i64 = 0x3056;
pub const EGL_LINUX_DRM_FOURCC_EXT: i64 = 0x3271;
pub const EGL_DMA_BUF_PLANE0_FD_EXT: i64 = 0x3272;
pub const EGL_DMA_BUF_PLANE0_OFFSET_EXT: i64 = 0x3273;
pub const EGL_DMA_BUF_PLANE0_PITCH_EXT: i64 = 0x3274;
pub const EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT: i64 = 0x3443;
pub const EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT: i64 = 0x3444;

const PLANE_FD_ATTRS: [i64; 4] = [0x3272, 0x3275, 0x3278, 0x3440];
const PLANE_OFFSET_ATTRS: [i64; 4] = [0x3273, 0x3276, 0x3279, 0x3441];
const PLANE_PITCH_ATTRS: [i64; 4] = [0x3274, 0x3277, 0x327A, 0x3442];
const PLANE_MOD_LO_ATTRS: [i64; 4] = [0x3443, 0x3445, 0x3447, 0x3449];
const PLANE_MOD_HI_ATTRS: [i64; 4] = [0x3444, 0x3446, 0x3448, 0x344A];

/// Validated EGLImage descriptor produced from a DMA-BUF frame for X11 DRI3/EGL texture binding.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportedX11EglImage {
    pub handle_id: u64,
    pub buffer_id: u64,
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub plane_count: usize,
    pub egl_attribs: Vec<i64>,
}

/// Telemetry for X11 DRI3/EGL DMA-BUF imports.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct X11ImportStats {
    pub frames_presented: u64,
    pub images_created: u64,
    pub cache_hits: u64,
    pub vram_blits: u64,
}

/// Builds an EGL_EXT_image_dma_buf_import(_modifiers) attribute array terminated by EGL_NONE.
pub fn build_egl_dmabuf_attribs(
    frame: &DmabufFrame,
    modifiers_supported: bool,
) -> ToolkitResult<Vec<i64>> {
    if !SUPPORTED_DRM_FOURCCS.contains(&frame.fourcc()) {
        return Err(ToolkitError::new(
            ErrorDomain::Render,
            ErrorKind::Unsupported,
            "x11 egl import: unsupported DRM FourCC format",
        ));
    }
    let planes = frame.planes();
    if planes.is_empty() || planes.len() > 4 {
        return Err(ToolkitError::new(
            ErrorDomain::Render,
            ErrorKind::InvalidArgument,
            "x11 egl import: invalid plane count",
        ));
    }
    let has_mod = frame.modifier() != DRM_FORMAT_MOD_INVALID;
    if has_mod && !modifiers_supported && frame.modifier() != 0 {
        return Err(ToolkitError::new(
            ErrorDomain::Render,
            ErrorKind::Unsupported,
            "x11 egl import: non-linear DRM modifier requires EGL_EXT_image_dma_buf_import_modifiers",
        ));
    }

    let mut attribs = Vec::with_capacity(8 + planes.len() * 10);
    attribs.push(EGL_WIDTH);
    attribs.push(i64::from(frame.width()));
    attribs.push(EGL_HEIGHT);
    attribs.push(i64::from(frame.height()));
    attribs.push(EGL_LINUX_DRM_FOURCC_EXT);
    attribs.push(i64::from(frame.fourcc()));

    let mod_lo = (frame.modifier() & 0xFFFF_FFFF) as u32;
    let mod_hi = (frame.modifier() >> 32) as u32;

    for (idx, plane) in planes.iter().enumerate() {
        attribs.push(PLANE_FD_ATTRS[idx]);
        attribs.push(i64::from(plane.fd.as_raw_fd()));
        attribs.push(PLANE_OFFSET_ATTRS[idx]);
        attribs.push(i64::from(plane.offset));
        attribs.push(PLANE_PITCH_ATTRS[idx]);
        attribs.push(i64::from(plane.stride));
        if modifiers_supported && has_mod {
            attribs.push(PLANE_MOD_LO_ATTRS[idx]);
            attribs.push(i64::from(mod_lo));
            attribs.push(PLANE_MOD_HI_ATTRS[idx]);
            attribs.push(i64::from(mod_hi));
        }
    }
    attribs.push(EGL_NONE);
    Ok(attribs)
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
struct X11CacheKey {
    buffer_id: u64,
    width: u32,
    height: u32,
    fourcc: u32,
    modifier: u64,
}

struct ImporterState {
    modifiers_supported: bool,
    next_handle: u64,
    cache: HashMap<X11CacheKey, ImportedX11EglImage>,
    stats: X11ImportStats,
}

/// Zero-copy X11 DRI3 / EGLImage importer caching imported DMA-BUF handles across swapchain flips.
#[derive(Clone)]
pub struct X11Dri3EglImporter(Arc<Mutex<ImporterState>>);

impl X11Dri3EglImporter {
    pub fn new(modifiers_supported: bool) -> Self {
        Self(Arc::new(Mutex::new(ImporterState {
            modifiers_supported,
            next_handle: 1,
            cache: HashMap::new(),
            stats: X11ImportStats::default(),
        })))
    }

    pub fn stats(&self) -> X11ImportStats {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).stats
    }

    /// Synchronizes any explicit acquire fence and imports/reuses the zero-copy EGLImage handle.
    pub fn import_scanout(&self, scanout: &ScanoutFrame) -> ToolkitResult<ImportedX11EglImage> {
        if let Some(fence) = &scanout.acquire_fence {
            let _ = fence.wait(Duration::from_millis(16));
        }
        let frame = &scanout.frame;
        let key = X11CacheKey {
            buffer_id: frame.buffer_id(),
            width: frame.width(),
            height: frame.height(),
            fourcc: frame.fourcc(),
            modifier: frame.modifier(),
        };

        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        st.stats.frames_presented += 1;
        if let Some(cached) = st.cache.get(&key).cloned() {
            st.stats.cache_hits += 1;
            return Ok(cached);
        }
        let egl_attribs = build_egl_dmabuf_attribs(frame, st.modifiers_supported)?;
        if st.cache.len() >= 16 {
            st.cache.clear();
        }
        let handle_id = st.next_handle;
        st.next_handle = st.next_handle.saturating_add(1);
        let imported = ImportedX11EglImage {
            handle_id,
            buffer_id: key.buffer_id,
            width: key.width,
            height: key.height,
            fourcc: key.fourcc,
            modifier: key.modifier,
            plane_count: frame.planes().len(),
            egl_attribs,
        };
        st.cache.insert(key, imported.clone());
        st.stats.images_created += 1;
        Ok(imported)
    }
}
