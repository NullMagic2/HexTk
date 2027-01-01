//! Shared device-resolution paint layers for color controls.
use super::*;
use crate::{geometry::GdkRectangle as Rect, image::ImageSnapshot, theme::ThemeColor as Ink};
use std::sync::Arc;

// Collect pointer input locally while drawing into the parent's existing surface.
pub(super) fn control() -> Result<crate::EventBox, ToolkitError> {
    use crate::gdk_event::GdkEventMask;
    let control = crate::EventBox::new();
    control.set_visible_window(false)?;
    control.widget().set_events(GdkEventMask::SCROLL.union(GdkEventMask::SMOOTH_SCROLL))?;
    Ok(control)
}

pub(super) fn over(bg: Ink, fg: Ink, coverage: f64) -> Ink {
    if coverage <= 0. {
        return bg;
    }
    Ink(fg.with_alpha((coverage.min(1.) * f64::from(fg.alpha) + 0.5) as u8).pixel().source_over(bg.pixel()))
}

// Each part keeps only its latest native image. A stable Arc lets HexTk reuse
// the same texture across clips, without a separate renderer or a frame timer.
pub(super) type Layer<K> = Option<(K, ImageSnapshot)>;
pub(super) fn cached<K: PartialEq>(
    layer: &mut Layer<K>,
    key: K,
    draw: impl FnOnce() -> Result<ImageSnapshot, ToolkitError>,
) -> Result<&ImageSnapshot, ToolkitError> {
    if layer.as_ref().is_none_or(|(old, _)| *old != key) {
        *layer = Some((key, draw()?));
    }
    Ok(&layer.as_ref().unwrap().1)
}

pub(super) const fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect { x, y, width, height }
}

pub(super) fn raster<T>(r: PixelRect, s: f64, sample: impl Fn(f64, f64) -> T) -> Vec<T> {
    let mut pixels = Vec::with_capacity(r.width() as usize * r.height() as usize);
    for y in r.y()..r.bottom() {
        for x in r.x()..r.right() {
            pixels.push(sample((x as f64 + 0.5) / s, (y as f64 + 0.5) / s));
        }
    }
    pixels
}

pub(super) fn image(buf: CpuSurface) -> ImageSnapshot {
    ImageSnapshot::from_pixels(Arc::new(ImagePixels::new(buf, RgbProfile::Srgb)))
}

pub(super) fn snapshot(r: PixelRect, pixels: Vec<RgbaPixel>) -> Result<ImageSnapshot, ToolkitError> {
    Ok(image(CpuSurface::from_pixels(PixelDimensions::new(r.width(), r.height())?, pixels)?))
}

use super::dial::rounded;
use crate::widget::WidgetDraw;
pub(super) const END: f64 = 16.;
pub(super) type Stamp<K = ()> = Layer<(u32, u32, K)>;

pub(super) fn bounds(a: Rect, r: Rect) -> Result<PixelRect, ToolkitError> {
    Ok(PixelRect::new((a.x + r.x).into(), (a.y + r.y).into(), r.width as u32, r.height as u32)?)
}

// Work in logical coordinates, rasterize once at the snapped device size.
pub(super) fn stamp<K: PartialEq>(
    e: &WidgetDraw,
    layer: &mut Stamp<K>,
    r: Rect,
    key: K,
    sample: impl Fn(f64, f64, f64) -> Ink,
) -> Result<(), ToolkitError> {
    let ctx = &e.context;
    let dst = bounds(e.widget.allocation(), r)?;
    if dst.intersection(ctx.clip).is_none() {
        return Ok(());
    }
    let d = ctx.device_scale().snap_rect(dst)?;
    if d.is_empty() {
        return Ok(());
    }
    let img = cached(layer, (d.width(), d.height(), key), || {
        let sx = f64::from(d.width()) / f64::from(r.width);
        let sy = f64::from(d.height()) / f64::from(r.height);
        let pixels = raster(d.translated(-d.x(), -d.y())?, 1., |x, y| {
            sample(x / sx - f64::from(r.width) / 2., y / sy - f64::from(r.height) / 2., sx.min(sy)).pixel()
        });
        snapshot(d, pixels)
    })?;
    ctx.paint_physical_mask(img, dst)
}

pub(super) fn checker(x: f64, y: f64) -> Ink {
    if ((x / 5.).floor() as i32 + (y / 5.).floor() as i32) % 2 == 0 {
        Ink::from_hex(0xd7ddea)
    } else {
        Ink::WHITE
    }
}

fn paper(x: f64, y: f64, s: f64, half: f64, opacity: bool, height: f64) -> Ink {
    let d = rounded(x, y, half - 3., (height * 0.5 - 1.5).min(20.), 4.);
    let shadow = Ink::rgba(23, 32, 53, (48. * (1. - (d - y / 16.).max(0.) / 3.).max(0.)) as u8);
    let grain = (x * 1.7 + y * 4.).sin() * (x * 2.87 - y * 3.).sin();
    let white = Ink::WHITE.mix(Ink::from_hex(0xe6e3dc), 0.14 + grain * 0.12);
    let base = over(shadow, white, 0.5 - (d + grain * 0.38) * s);
    let v = y + 0.36 * (x * 0.06 + y * 0.25).sin();
    let edge = (v.abs() - 11.5 + grain * 0.4)
        .max(x - half + END + 2.8 * (v * 2.7).sin())
        .max(-x - half + 11. + grain * 0.4);
    let cover = (0.5 - edge * s).clamp(0., 1.);
    let t = ((x + half - END) / (2. * (half - END))).clamp(0., 1.);
    // The cached paper mask exposes the solid pigment underneath:
    // full strength on the left for opacity or in the middle for lightness.
    let ink = if opacity {
        checker(x, y).with_alpha(scale_round(t, 255.) as u8)
    } else {
        let base = if t < 0.5 { Ink::BLACK } else { Ink::WHITE };
        base.with_alpha(scale_round((2. * t - 1.).abs(), 255.) as u8)
    };
    let bristle = (v * 1.9).sin().powi(8) * 0.12;
    base.mix(over(ink, Ink::WHITE, bristle), cover)
}

#[derive(Default)]
pub(super) struct Brush {
    paper: Stamp<i32>,
    handle: Stamp<bool>,
}

impl Brush {
    pub(super) fn position(width: i32, fraction: f64) -> f64 {
        END + fraction * (f64::from(width) - 2. * END)
    }
    fn handle(a: Rect, fraction: f64) -> Rect {
        let height = a.height.min(48);
        rect(Self::position(a.width, fraction).round() as i32 - 10, (a.height - height) / 2, 20, height)
    }

    pub(super) fn invalidate(
        w: &WidgetState,
        old: f64,
        new: f64,
        pigment_changed: bool,
        inset_changed: bool,
    ) -> Result<(), ToolkitError> {
        let a = w.allocation();
        let (prev, next) = (Self::handle(a, old), Self::handle(a, new));
        let tint_height = a.height.min(48) - 12;
        if pigment_changed {
            w.queue_draw_area(8, (a.height - tint_height) / 2, (a.width - 16).max(1), tint_height)?;
        }
        if prev != next {
            w.queue_draw_region(&[prev, next])?;
        } else if inset_changed && !pigment_changed {
            w.queue_draw_region(&[next])?;
        }
        Ok(())
    }
    pub(super) fn draw(
        &mut self,
        e: &WidgetDraw,
        opacity: bool,
        fraction: f64,
        pigment: RgbaPixel,
        inset: RgbaPixel,
    ) -> Result<(), ToolkitError> {
        let a = e.widget.allocation();
        let ctx = &e.context;
        let focus = e.widget.has_visible_focus()?;
        let cy = a.height / 2;
        let height = a.height.min(52);
        let strip = rect(0, cy - height / 2, a.width, height);
        ctx.fill(bounds(a, rect(8, cy - 14, (a.width - 16).max(0), 28))?, pigment)?;
        stamp(e, &mut self.paper, strip, a.width, |x, y, s| {
            paper(x, y, s, f64::from(a.width) / 2., opacity, f64::from(height))
        })?;
        let h = Self::handle(a, fraction);
        ctx.fill(bounds(a, rect(h.x + 6, h.y + 6, 8, (h.height - 12).max(0)))?, inset)?;
        stamp(e, &mut self.handle, h, focus, |x, y, s| {
            let y = y * 48. / f64::from(h.height);
            let d = rounded(x, y, 6.5, 20., 5.);
            let shadow = Ink::rgba(5, 10, 23, (60. * (1. - (d - y * 0.06).max(0.) / 3.).max(0.)) as u8);
            let edge = if focus { Ink::from_hex(0x1375e9) } else { Ink::from_hex(0x6f7787) };
            let rim = over(shadow, edge, 0.5 - d * s);
            let rim = over(
                rim,
                Ink::WHITE.mix(Ink::from_hex(0xb7c0cc), 0.42 + y / 60. + x / 32.),
                0.5 - (d + 0.9) * s,
            );
            let inset = rounded(x, y, 3.1, 16., 2.4);
            let rim = over(rim, Ink::from_hex(0x415068), 0.5 + (0.7 - inset) * s);
            over(Ink::TRANSPARENT, rim, 0.5 + inset * s)
        })
    }
}
