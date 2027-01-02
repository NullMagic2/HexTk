//! Module: hex_toolkit::gpu::scene
//! Purpose: Lightweight physical-pixel 2D draw list recorded by `WidgetDrawContext` and executed
//! directly on the GPU (SDF rounded-rect/rect shader + persistent glyph atlas + image quads),
//! with seamless fallback to CPU rasterization when GPU acceleration is unavailable.

use crate::geometry::PixelRect;
use crate::surface::RgbaPixel;
use std::sync::Arc;

/// Physical-pixel 2D primitive executed by the hardware GPU widget renderer.
#[derive(Clone, Debug)]
pub enum GpuDrawOp {
    /// Solid axis-aligned rectangle already clipped to physical viewport bounds.
    FillRect {
        rect: PixelRect,
        color: RgbaPixel,
    },
    /// Analytical anti-aliased rounded rectangle with optional uniform border.
    RoundedBox {
        rect: PixelRect,
        clip: PixelRect,
        /// Corner radii in physical pixels: `[top_left, top_right, bottom_right, bottom_left]`.
        radii: [f32; 4],
        fill: RgbaPixel,
        border_width: f32,
        border_color: RgbaPixel,
    },
    /// Analytical anti-aliased rounded rectangle filled with a 3-stop vertical linear gradient.
    RoundedVerticalGradient {
        rect: PixelRect,
        clip: PixelRect,
        /// Corner radii in physical pixels: `[top_left, top_right, bottom_right, bottom_left]`.
        radii: [f32; 4],
        top: RgbaPixel,
        mid: RgbaPixel,
        bottom: RgbaPixel,
        /// Physical Y coordinates `(start_y, end_y)` where gradient `t = 0.0` and `t = 1.0`.
        y_span: [f32; 2],
        /// Mid-stop position in `(0.0, 1.0)`.
        mid_stop: f32,
    },
    /// Anti-aliased grayscale glyph mask quad composited from the persistent GPU glyph atlas.
    GlyphQuad {
        key: u64,
        rect: PixelRect,
        clip: PixelRect,
        color: RgbaPixel,
        mask_w: u32,
        mask_h: u32,
        coverage: Arc<[u8]>,
    },
    /// General RGBA image quad (icons, TextView raster rows, or complex vector fallbacks).
    ImageQuad {
        rect: PixelRect,
        clip: PixelRect,
        src_w: u32,
        src_h: u32,
        pixels: QuadPixels,
    },
    /// Zero-copy Linux DMA-BUF scanout quad imported directly into an `EGLImageKHR` or `VkImage`.
    DmabufQuad {
        rect: PixelRect,
        clip: PixelRect,
        /// Corner radii in physical pixels: `[top_left, top_right, bottom_right, bottom_left]`.
        radii: [f32; 4],
        frame: crate::dmabuf::DmabufFrame,
        linear_filter: bool,
    },
}

/// Pixels of an image quad.
#[derive(Clone, Debug)]
pub enum QuadPixels {
    Owned(Vec<RgbaPixel>),
    /// A part of an unchanged image, from `x`, `y`. The renderer may keep the image.
    Shared { image: std::sync::Arc<crate::image::ImagePixels>, x: u32, y: u32 },
}

impl QuadPixels {
    pub(crate) fn rows(&self, width: u32, height: u32) -> impl Iterator<Item = &[RgbaPixel]> {
        let (pixels, stride, first) = match self {
            Self::Owned(pixels) => (pixels.as_slice(), width as usize, 0),
            Self::Shared { image, x, y } => {
                let stride = image.dimensions().width() as usize;
                (image.surface().pixels(), stride, *y as usize * stride + *x as usize)
            }
        };
        (0..height as usize).map(move |row| &pixels[first + row * stride..][..width as usize])
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn covers(&self, width: u32, height: u32) -> bool {
        match self {
            Self::Owned(pixels) => pixels.len() >= width as usize * height as usize,
            Self::Shared { image, x, y } => {
                let d = image.dimensions();
                x + width <= d.width() && y + height <= d.height()
            }
        }
    }
}

/// Per-frame GPU 2D command list for a single native window paint pass.
#[derive(Clone, Debug)]
pub struct GpuDrawList {
    pub width: u32,
    pub height: u32,
    pub clip: PixelRect,
    pub clear_clip: bool,
    // Opaque retained regions moved before drawing newly exposed rows.
    pub(crate) scrolls: Vec<(PixelRect, i32)>,
    pub ops: Vec<GpuDrawOp>,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<GpuDrawOp>();
    assert_send_sync::<GpuDrawList>();
};

// Both damage rectangles are clipped to the same u32-sized framebuffer.
pub(crate) fn damage_bounds(a: PixelRect, b: PixelRect) -> PixelRect {
    let x = a.x().min(b.x());
    let y = a.y().min(b.y());
    PixelRect::new(
        x, y,
        (a.right().max(b.right()) - x) as u32,
        (a.bottom().max(b.bottom()) - y) as u32,
    ).expect("framebuffer bounds")
}

// Bound the work when a display buffer stays busy for several frames.
// Vulkan blit destinations must be disjoint.
pub(crate) fn add_damage(pending: &mut Vec<PixelRect>, mut clip: PixelRect) {
    let mut i = 0;
    while i < pending.len() {
        let old = pending[i];
        let bounds = damage_bounds(old, clip);
        let area = |r: PixelRect| u64::from(r.width()) * u64::from(r.height());
        if old.intersection(clip).is_some() || area(bounds) <= area(old).saturating_add(area(clip)) {
            pending.swap_remove(i);
            clip = bounds;
            i = 0;
        } else {
            i += 1;
        }
    }
    if pending.len() >= 8 {
        clip = pending.drain(..).fold(clip, damage_bounds);
    }
    pending.push(clip);
}

impl GpuDrawOp {
    fn covers_opaquely(&self, area: PixelRect) -> bool {
        match self {
            Self::FillRect { rect, color } => color.alpha == 255 && rect.intersection(area) == Some(area),
            Self::RoundedVerticalGradient { rect, clip, radii, top, mid, bottom, .. } =>
                *radii == [0.; 4] && top.alpha == 255 && mid.alpha == 255 && bottom.alpha == 255
                && rect.intersection(area) == Some(area) && clip.intersection(area) == Some(area),
            _ => false,
        }
    }
}

impl GpuDrawList {
    pub fn new(width: u32, height: u32, clip: PixelRect) -> Self {
        Self {
            width,
            height,
            clip,
            clear_clip: true,
            scrolls: Vec::new(),
            ops: Vec::with_capacity(128),
        }
    }

    /// Move a virtual window's commands into its shared framebuffer. Crop
    /// solid fills directly, but preserve the sampling origin of textured quads.
    pub(crate) fn place_child(
        &mut self, x: i64, y: i64, viewport: PixelRect, width: u32, height: u32,
    ) -> bool {
        let Some(visible) = self.clip.translated(x, y).ok()
            .and_then(|clip| clip.intersection(viewport)) else { return false };
        for (rect, _) in &mut self.scrolls {
            *rect = visible;
        }
        self.ops.retain_mut(|op| {
            let mut y_span_ref: Option<&mut [f32; 2]> = None;
            let (rect, scissor) = match op {
                GpuDrawOp::FillRect { rect, .. } => (rect, None),
                GpuDrawOp::RoundedBox { rect, clip, .. }
                | GpuDrawOp::GlyphQuad { rect, clip, .. }
                | GpuDrawOp::ImageQuad { rect, clip, .. }
                | GpuDrawOp::DmabufQuad { rect, clip, .. } => (rect, Some(clip)),
                GpuDrawOp::RoundedVerticalGradient { rect, clip, y_span, .. } => {
                    y_span_ref = Some(y_span);
                    (rect, Some(clip))
                }
            };
            let Ok(position) = rect.translated(x, y) else { return false };
            if let Some(clip) = scissor {
                let Some(crop) = clip.translated(x, y).ok()
                    .and_then(|c| c.intersection(visible)) else { return false };
                if position.intersection(crop).is_none() { return false; }
                *rect = position;
                *clip = crop;
                if let Some(span) = y_span_ref {
                    span[0] += y as f32;
                    span[1] += y as f32;
                }
            } else if let Some(crop) = position.intersection(visible) {
                *rect = crop;
            } else {
                return false;
            }
            true
        });
        self.width = width;
        self.height = height;
        self.clip = visible;
        self.clear_clip = false;
        !self.is_empty()
    }

    pub fn push(&mut self, op: GpuDrawOp) {
        // A maximized window's opaque gradient replaces the initial backdrop.
        if let [GpuDrawOp::FillRect { rect, .. }] = self.ops.as_slice()
            && op.covers_opaquely(*rect)
        {
            self.ops.pop();
        }
        self.ops.push(op);
    }

    pub(super) fn needs_clear(&self, initialized: bool) -> bool {
        // A fresh image still needs initialization outside a partial first pass.
        if !initialized && (self.clip.width() != self.width || self.clip.height() != self.height
            || self.clip.x() != 0 || self.clip.y() != 0) { return true; }
        (!initialized || self.clear_clip) && !self.ops.first().is_some_and(|op| op.covers_opaquely(self.clip))
    }

    pub fn is_empty(&self) -> bool {
        self.scrolls.is_empty() && self.ops.is_empty()
    }
}

#[cfg(test)]
#[path = "../../drawing_tests/unit/gpu/scene.rs"]
mod tests;
