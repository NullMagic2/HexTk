//! One shared index-tab silhouette for Notebook and stack navigation.
use super::{NOTEBOOK_INACTIVE_TAB_RECESS_PX, NotebookTabPosition as Side, recess_outer_edge};
use crate::error::ToolkitError;
use crate::frame::blend_rgba;
use crate::geometry::{PixelDimensions, PixelRect};
use crate::image::{ImagePixels, ImageSnapshot};
use crate::surface::{CpuSurface, RgbaPixel as Color};
use crate::widget::WidgetDrawContext;
use std::{cell::RefCell, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
struct Face {
    size: PixelDimensions,
    side: Side,
    rtl: bool,
    radius: f32,
    stroke: f32,
    slope: f32,
    top: Color,
    bottom: Color,
    edge: Color,
    accent: Option<Color>,
    hover: Option<Color>,
}

impl Face {
    // Work in coordinates along the tab and towards the page. Round the two
    // outer corners and taper only the trailing edge of the folder tab.
    fn raster(self) -> Result<Arc<ImagePixels>, ToolkitError> {
        let (w, h) = (self.size.width() as f32, self.size.height() as f32);
        let (length, depth) = if self.side.horizontal() { (w, h) } else { (h, w) };
        let radius = self.radius.min(length * 0.3).min(depth * 0.5);
        let run = self.slope.min(length * 0.16).min(depth * 0.26);
        let mut pixels = Vec::with_capacity(self.size.pixel_count() as usize);
        for y in 0..self.size.height() {
            for x in 0..self.size.width() {
                let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                let (mut u, v) = match self.side {
                    Side::Top => (x, y),
                    Side::Bottom => (x, h - y),
                    Side::Left => (y, x),
                    Side::Right => (y, w - x),
                };
                if self.rtl {
                    u = length - u;
                }
                let t = v / depth;
                // Ease the inclined edge out into the bottom seam.
                let foot = (1.0 - (depth - v) / (4.0 * self.stroke)).max(0.0);
                let edge = u.min(length - u - run * (1.0 - t) - self.stroke * (1.0 - foot * foot));
                let distance = if v < radius && edge < radius {
                    radius - ((radius - v).powi(2) + (radius - edge).powi(2)).sqrt()
                } else {
                    edge.min(v)
                };
                let mut c = blend_rgba(self.top, self.bottom, t);
                // Taper the tint to zero before the overhang, which belongs
                // to the next button's damage rectangle.
                if let Some(tint) = self.hover {
                    let weight = ((length - u) / self.stroke - OVERLAP as f32).clamp(0., 8.) / 8.;
                    c = blend_rgba(c, tint, 0.55 * weight);
                }
                if self.edge.alpha != 0 {
                    c = blend_rgba(c, self.edge, (self.stroke + 0.5 - distance).clamp(0., 1.));
                }
                if let Some(accent) = self.accent {
                    // Curve the inner edge of the raised rim into both shoulders.
                    let shoulder = (radius - edge).max(0.);
                    let rim = 4.0 * self.stroke + 0.04 * shoulder * shoulder / self.stroke;
                    let highlight = (self.stroke - v + 0.5).clamp(0., 1.);
                    let rim_color = blend_rgba(accent, Color::WHITE, 0.28 * highlight);
                    c = blend_rgba(c, rim_color, (rim + 0.5 - v).clamp(0., 1.));
                }
                c.alpha = (c.alpha as f32 * (distance + 0.5).clamp(0., 1.)).round() as u8;
                pixels.push(c);
            }
        }
        Ok(Arc::new(ImagePixels::new(CpuSurface::from_pixels(self.size, pixels)?, crate::color::RgbProfile::Srgb)))
    }
}

pub(crate) const START_INSET: u32 = 16;
pub(crate) const OVERLAP: u32 = 6;

// Overlap the artwork only. Width requests, pointer targets and scroll limits
// remain a row of independent slots. The last tab stays inside the strip.
pub(crate) fn overlap(slot: PixelRect, side: Side, rtl: bool, last: bool) -> Result<PixelRect, ToolkitError> {
    if last {
        return Ok(slot);
    }
    let (w, h) = (slot.width(), slot.height());
    let n = OVERLAP.min(w.min(h) / 4);
    Ok(if side.horizontal() {
        PixelRect::new(slot.x() - if rtl { i64::from(n) } else { 0 }, slot.y(), w + n, h)?
    } else {
        PixelRect::new(slot.x(), slot.y(), w, h + n)?
    })
}

pub(crate) fn paint(
    ctx: &WidgetDrawContext,
    slot: PixelRect,
    side: Side,
    rtl: bool,
    radius: f64,
    selected: bool,
    hover: bool,
    paper: Color,
    edge: Color,
) -> Result<(), ToolkitError> {
    let rect = if selected {
        super::extend_inner_edge(slot, side, 1)
    } else {
        recess_outer_edge(slot, side, NOTEBOOK_INACTIVE_TAB_RECESS_PX)
    };
    if ctx.clip.intersection(rect).is_none() {
        return Ok(());
    }
    let theme = crate::theme::current_theme();
    let dark = theme.variant.is_dark();
    let fx = crate::effects::current_effect_settings();
    let gradients = fx.effective_gradients().needs_gradient_pass();
    let (mut top, bottom) = if selected {
        (paper, paper)
    } else {
        let base = theme.palette.surfaces.panel.0;
        (
            blend_rgba(base, Color::WHITE, if dark { 0.1 } else { 0.22 }),
            blend_rgba(base, theme.palette.borders.strong.0, 0.18),
        )
    };
    if !gradients {
        top = bottom;
    }
    let scale = ctx.device_scale();
    let physical = scale.snap_rect(rect)?;
    if physical.is_empty() {
        return Ok(());
    }
    let sf = scale.numerator() as f32 / scale.denominator() as f32;
    let face = Face {
        size: PixelDimensions::new(physical.width(), physical.height())?,
        side,
        rtl,
        radius: radius as f32 * sf,
        stroke: sf.max(1.),
        slope: 9. * sf,
        top,
        bottom,
        edge,
        hover: (hover && !selected).then_some(theme.resolved_accent.soft_hover.0),
        accent: selected.then_some(if dark {
            blend_rgba(theme.resolved_accent.base.0, Color::WHITE, 0.24)
        } else {
            theme.resolved_accent.base.0
        }),
    };
    // Keep immutable physical pixels for the GPU's shared image path. No path
    // rasterization or upload on repeated hovers. Limit resize history.
    thread_local! { static FACES: RefCell<Vec<(Face,Arc<ImagePixels>)>> = const { RefCell::new(Vec::new()) }; }
    let hit = FACES.with(|cache| cache.borrow().iter().find(|v| v.0 == face).map(|v| v.1.clone()));
    let pixels = if let Some(p) = hit {
        p
    } else {
        let p = face.raster()?;
        if face.size.pixel_count() <= 65536 {
            FACES.with(|cache| {
                let mut cache = cache.borrow_mut();
                if cache.len() == 32 {
                    cache.remove(0);
                }
                cache.push((face, p.clone()));
            });
        }
        p
    };
    ctx.paint_physical_image(&ImageSnapshot::from_pixels(pixels), rect)
}
