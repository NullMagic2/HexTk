//! Static porcelain and paper masks over solid native fills. Changing hue or
//! alpha never creates another full wheel texture.
use super::super::{artwork::*, dial::rounded};
use super::*;
use crate::{
    geometry::GdkRectangle as Rect,
    theme::{ThemeColor as Ink, current_theme},
    widget::WidgetDraw,
};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Art {
    wheel: Stamp<bool>,
    pointer: Stamp<f64>,
    cursor: Stamp<bool>,
    brush: Brush,
}

fn ceramic(y: f64, r: f64, radius: f64, thick: f64, s: f64, dark: bool) -> Ink {
    let d = radius - r;
    let base = if dark { Ink::from_hex(0x5e677d) } else { Ink::from_hex(0xe7e5e6) };
    let highlight = if dark { Ink::from_hex(0xb4c0d2) } else { Ink::WHITE };
    let t = (d / thick).clamp(0., 1.);
    let a = 0.5 - 0.5 * y / radius;
    let mid = base.mix(highlight, 0.25 + 0.75 * a);
    let lip = mid.mix(Ink::from_hex(0x394359), (2. * t - 1.).powi(4) * (0.33 - 0.18 * a));
    let lip = lip.mix(highlight, (1. - (d - 1.).abs()).max(0.) * 0.8);
    let shadow = Ink::rgba(
        14,
        22,
        38,
        (65. * (1. + (d + 0.13 * y / radius * thick) / (0.33 * thick)).clamp(0., 1.).powi(2)) as u8,
    );
    over(shadow, lip, 0.5 + d * s)
}

// HSV = V(1-S) + VS * pure_hue. Encode the first term as a
// translucent gray layer so HexTk can supply the second with a solid fill.
fn wash(x: f64, y: f64, r: f64, s: f64) -> Ink {
    let (sat, v) = saturation_value(x, y);
    let shade = 1. - 0.16 * (1. - (DISC - r) / 7.).clamp(0., 1.).powi(2);
    let highlight = |radius: f64, width: f64, start: f64, end: f64| {
        if x <= start || x >= end {
            return 0.;
        }
        let t = (x - start) / (end - start);
        (0.5 + ((4. * t * (1. - t)).sqrt() * width - (r - radius).abs()) * s).clamp(0., 1.)
    };
    let glint =
        if y < 0. { 0.86 * highlight(94., 2.6, -82., -27.) } else { 0.73 * highlight(103., 0.7, -77., 62.) };
    let a = 1. - v * sat * shade * (1. - glint);
    let w = scale_round(((1. - sat) * v * shade * (1. - glint) + glint) / a.max(1e-8), 255.) as u8;
    Ink::rgba(w, w, w, scale_round(a, 255.) as u8)
}

fn porcelain(x: f64, y: f64, s: f64, dark: bool) -> Ink {
    let r = (x * x + y * y).sqrt();
    if r <= DISC - 1. {
        return wash(x, y, r, s);
    }
    if r > CENTER {
        return Ink::TRANSPARENT;
    }
    if r < 114. {
        let rim = ceramic(y, r, 116., 10., s, dark);
        return if r >= DISC + 1. { rim } else { over(wash(x, y, r, s), rim, 0.5 + (r - DISC) * s) };
    }
    let lip = ceramic(y, r, 144., 8., s, dark);
    if r > 137. {
        return lip;
    }
    let h = (0.5 + y.atan2(x) / TAU).rem_euclid(1.);
    let pure = Ink(opaque_px(hsv_to_rgb(HsvColor { hue: h, saturation: 1., value: 1. }).unwrap()));
    let edge = (r - 115.).min(136. - r);
    let hue = pure.mix(Ink::BLACK, 0.21 * (1. - edge / 4.).clamp(0., 1.).powi(2));
    over(if r < 118. { ceramic(y, r, 116., 10., s, dark) } else { lip }, hue, 0.5 + edge * s)
}

pub(super) fn well(c: GdkRgba) -> Result<ColorSwatch, ToolkitError> {
    let face = RefCell::new(None);
    let checks = RefCell::new(None);
    ColorSwatch::with_face(c, 76, move |e, sw, color| {
        let a = sw.widget().allocation();
        let r = rect((a.width - 76) / 2, (a.height - 76) / 2, 76, 76);
        let dark = current_theme().variant.is_dark();
        let sample = rect(r.x + 15, r.y + 15, 46, 46);
        if color.alpha < 1. {
            stamp(e, &mut checks.borrow_mut(), sample, (), |x, y, _| checker(x, y))?;
        }
        e.context.fill(
            bounds(a, sample)?,
            Ink(opaque_px(rgb_of(color))).with_alpha(scale_round(color.alpha, 255.) as u8).pixel(),
        )?;
        let focus = sw.widget().has_visible_focus()?;
        stamp(e, &mut face.borrow_mut(), r, (dark, focus), |x, y, s| {
            let d = x.hypot(y);
            let mut rim = ceramic(y, d, 33.5, 11., s, dark);
            if focus {
                rim = over(rim, Ink::from_hex(0x2685ee), 0.5 + (0.9 - (d - 35.).abs()) * s);
            }
            if d >= 23.5 {
                return rim;
            }
            let shade =
                Ink::rgba(0, 6, 34, (85. * ((d - 18.) / 6.).clamp(0., 1.).powi(2) * (0.55 - y / 54.)) as u8);
            let glint = if y > 0. { (1. - ((x.abs() - 14.) / 7.).powi(2)).max(0.) } else { 0. };
            let glass = over(
                shade,
                Ink::WHITE,
                0.9 * (0.5 + (0.95 * glint - (d - 21.).abs()) * s).clamp(0., 1.) * glint,
            );
            over(glass, rim, 0.5 + (d - 22.5) * s)
        })
    })
}

pub(super) fn copy_icon() -> Result<Arc<ImagePixels>, ToolkitError> {
    let mut buf = blank_surface(16, 16)?;
    for y in 0..16 {
        for x in 0..16 {
            let (u, v) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let front = rounded(u - 10., v - 10., 4.5, 5., 1.6);
            let back = rounded(u - 6., v - 6., 4.5, 5., 1.6);
            let d = if front > 1.8 { front.min(back.abs()) } else { front.abs() };
            buf.set_pixel(x, y, Ink::rgba(116, 133, 161, ((1.15 - d).clamp(0., 1.) * 255.) as u8).pixel())?;
        }
    }
    Ok(Arc::new(ImagePixels::new(buf, RgbProfile::Srgb)))
}

impl Color {
    fn mark(self, a: Rect) -> Rect {
        let (x, y) = self.cursor();
        rect(a.width / 2 + x.round() as i32 - 9, a.height / 2 + y.round() as i32 - 9, 18, 18)
    }
    fn tab(self, a: Rect) -> Rect {
        let (y, x) = (self.hsv.hue * TAU).sin_cos();
        rect(
            a.width / 2 - (RING * x).round() as i32 - 17,
            a.height / 2 - (RING * y).round() as i32 - 17,
            34,
            34,
        )
    }
}

impl ColorEditor {
    pub(super) fn invalidate(&self, prev: Color, next: Color) -> Result<(), ToolkitError> {
        let wheel = self.0.wheel.widget();
        let a = wheel.allocation();
        if prev.hsv.hue != next.hsv.hue {
            wheel.queue_draw_region(&[
                rect(a.width / 2 - 107, a.height / 2 - 107, 214, 214),
                prev.tab(a),
                next.tab(a),
                prev.mark(a),
                next.mark(a),
            ])?;
        } else if prev.mark(a) != next.mark(a) {
            wheel.queue_draw_region(&[prev.mark(a), next.mark(a)])?;
        }
        if self.0.sample.use_alpha() {
            Brush::invalidate(
                &self.0.strip.widget(),
                1. - prev.rgba.alpha,
                1. - next.rgba.alpha,
                opaque_px(rgb_of(prev.rgba)) != opaque_px(rgb_of(next.rgba)),
                false,
            )?;
        }
        Ok(())
    }

    pub(super) fn paint(&self, e: &WidgetDraw, alpha: bool) -> Result<(), ToolkitError> {
        let mut art = self.0.art.borrow_mut();
        let a = e.widget.allocation();
        let ctx = &e.context;
        let c = self.0.color.get();
        let (cx, cy) = (a.width / 2, a.height / 2);
        if alpha {
            let rgb = opaque_px(rgb_of(c.rgba));
            return art.brush.draw(e, true, 1. - c.rgba.alpha, rgb, rgb);
        }
        let focus = e.widget.has_visible_focus()?;
        let dark = current_theme().variant.is_dark();
        let h = c.hsv.hue;
        let pure = opaque_px(hsv_to_rgb(HsvColor { hue: h, saturation: 1., value: 1. })?);
        // Three solid bands cover the disc; their corners stay under the opaque ring.
        for (w, y, height) in [(80, -108, 36), (108, -72, 144), (80, 72, 36)] {
            let r = bounds(a, rect(cx - w, cy + y, 2 * w, height))?;
            if r.intersection(ctx.clip).is_some() {
                ctx.fill(r, pure)?;
            }
        }
        stamp(e, &mut art.wheel, rect(cx - SIDE / 2, cy - SIDE / 2, SIDE, SIDE), dark, |x, y, s| {
            porcelain(x, y, s, dark)
        })?;
        stamp(e, &mut art.pointer, c.tab(a), h, |x, y, s| {
            let (sin, cos) = (TAU * h).sin_cos();
            let d = rounded(x * cos + y * sin, y * cos - x * sin, 14., 5., 4.8);
            let shadow = Ink::rgba(0, 5, 28, (86. * (1. - (d - y * 0.085).max(0.) / 3.).max(0.)) as u8);
            let rim = over(shadow, Ink::from_hex(0x727886), 0.5 - d * s);
            let face = Ink::WHITE.mix(Ink::from_hex(0x999aa1), (d + 2.8).max(0.) * 0.18 + y / 78.);
            over(rim, face, 0.5 - (d + 0.8) * s)
        })?;
        stamp(e, &mut art.cursor, c.mark(a), focus, |x, y, s| {
            let d = (x.hypot(y) - 5.6).abs();
            let ring = over(
                Ink::TRANSPARENT,
                Ink::rgba(9, 22, 46, if focus { 255 } else { 158 }),
                0.5 + (if focus { 2.6 } else { 2. } - d) * s,
            );
            over(ring, Ink::WHITE, 0.5 + (1.1 - d) * s)
        })
    }
}
