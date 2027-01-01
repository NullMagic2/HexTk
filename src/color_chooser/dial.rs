//! Classic ColorButton face. All pointer distances are logical pixels.
use super::*;
use crate::image::ImageSnapshot;
use crate::theme::{ThemeColor, current_theme};
use crate::widget::{ButtonClass, WidgetDrawContext};
use std::f64::consts::TAU;

const SIZE: i32 = 54;
const SQUARE_WIDTH: i32 = SIZE + 6 + 10 + 2;
const FIELD_X: f64 = (SIZE - SQUARE_WIDTH) as f64 / 2.;
const STRIP_X: f64 = SQUARE_WIDTH as f64 / 2. - 7.;
const SV_SPAN: f64 = SIZE as f64 - 10.;
const HUE_SPAN: f64 = SIZE as f64 - 6.;

fn marker(hsv: HsvColor) -> (f64, f64) {
    (
        FIELD_X + (hsv.saturation - 0.5) * SV_SPAN,
        (0.5 - hsv.value) * SV_SPAN,
    )
}

fn strip_hue(y: f64) -> f64 {
    (y / HUE_SPAN + 0.5).clamp(0., 1.)
}

const TRAVEL: f64 = 115.0;

#[derive(Clone, Copy)]
struct Drag {
    start: [f64; 2],
    hsv: HsvColor,
    color: GdkRgba,
    adjust_hue: bool,
    moved: bool,
}

pub(super) struct Dial {
    pub(super) hsv: Cell<HsvColor>,
    drag: Cell<Option<Drag>>,
}

impl Default for Dial {
    fn default() -> Self {
        Self {
            hsv: Cell::new(HsvColor {
                hue: 0.,
                saturation: 0.,
                value: 0.,
            }),
            drag: Cell::default(),
        }
    }
}

impl ColorButton {
    pub(super) fn install_dial(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let (width, tip) = match self.variant() {
            ColorButtonVariant::Dial => (
                SIZE,
                "Drag the rim for hue or the center for saturation and brightness.",
            ),
            ColorButtonVariant::Square => (
                SQUARE_WIDTH,
                "Drag the strip for hue or the square for saturation and brightness.",
            ),
        };
        w.set_size_request(width, SIZE);
        w.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        w.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        set_a11y_name(&w, "Color")?;
        w.set_tooltip_text(Some(&format!("{tip} Double-click to choose a color.")))?;
        self.0
            .button
            .set_class(Some(Rc::new(DialFace(Rc::downgrade(&self.0)))))?;
        let weak = Rc::downgrade(&self.0);
        w.connect_event(move |ev| {
            let Some(inner) = weak.upgrade() else {
                return false;
            };
            ColorButton(inner).dial_input(&ev.event).unwrap_or(false)
        })?;
        Ok(())
    }

    pub(super) fn update_dial(&self, hsv: HsvColor, rgba: GdkRgba) -> Result<(), ToolkitError> {
        let old = std::mem::replace(&mut self.0.state.borrow_mut().rgba, rgba);
        let previous = self.0.dial.hsv.replace(hsv);
        if self.variant() == ColorButtonVariant::Square && previous.hue == hsv.hue {
            // The gradient is unchanged. Only the old and new ring need painting.
            let (x, y) = marker(previous);
            let (u, v) = marker(hsv);
            if (x, y) != (u, v) {
                let a = self.widget().allocation();
                self.widget().queue_draw_area(
                    a.width / 2 + x.min(u).floor() as i32 - 5,
                    a.height / 2 + y.min(v).floor() as i32 - 5,
                    (x.max(u).ceil() - x.min(u).floor()) as i32 + 10,
                    (y.max(v).ceil() - y.min(v).floor()) as i32 + 10,
                )?;
            }
        } else if previous.hue != hsv.hue
            || rgb_of(old) != rgb_of(rgba)
            || (self.use_alpha() && old.alpha != rgba.alpha)
        {
            self.widget().queue_draw()?;
        }
        if old != rgba {
            self.notify("rgba");
        }
        Ok(())
    }

    fn edit(&self, hsv: HsvColor) -> Result<(), ToolkitError> {
        if hsv == self.0.dial.hsv.get() {
            return Ok(());
        }
        let [r, g, b] = hsv_to_rgb(hsv)?;
        self.update_dial(hsv, GdkRgba::new(r, g, b, self.get_rgba().alpha))
    }

    fn finish_drag(&self, cancel: bool) -> Result<(), ToolkitError> {
        let Some(drag) = self.0.dial.drag.take() else {
            return Ok(());
        };
        self.widget().grab_remove()?;
        if cancel {
            self.update_dial(drag.hsv, drag.color)?;
        } else if self.get_rgba() != drag.color {
            self.0.color_set.emit(&self.get_rgba());
        }
        Ok(())
    }

    fn dial_input(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        use GdkEventType::*;
        let dial = &self.0.dial;
        let primary = event.get_button() == Some(GDK_BUTTON_PRIMARY);
        let offset = || {
            let p = event.get_coords()?;
            let a = self.widget().allocation();
            Some([p.x - f64::from(a.width / 2), p.y - f64::from(a.height / 2)])
        };
        match event.get_event_type() {
            ButtonPress | DoubleButtonPress if primary => {
                self.widget().ensure_interactive()?;
                let Some([x, y]) = offset() else {
                    return Ok(true);
                };
                let adjust_hue = match self.variant() {
                    ColorButtonVariant::Dial => {
                        let a = self.widget().allocation();
                        let size = f64::from(SIZE.min(a.width).min(a.height));
                        if x.hypot(y) > size / 2.0 {
                            return Ok(true);
                        }
                        x.hypot(y) >= size * 0.29
                    }
                    ColorButtonVariant::Square => {
                        if y.abs() > SIZE as f64 / 2. || x.abs() > SQUARE_WIDTH as f64 / 2. {
                            return Ok(true);
                        }
                        x >= STRIP_X - 8.
                    }
                };
                if event.get_event_type() == DoubleButtonPress {
                    // GDK delivers a second ordinary press before its double press.
                    self.finish_drag(false)?;
                    self.button().activate()?;
                } else {
                    self.widget().grab_focus()?;
                    self.widget().grab_add()?;
                    let color = self.get_rgba();
                    dial.drag.set(Some(Drag {
                        start: [x, y],
                        hsv: dial.hsv.get(),
                        color,
                        adjust_hue,
                        moved: false,
                    }));
                }
            }
            MotionNotify => {
                let Some(mut drag) = dial.drag.get() else {
                    return Ok(false);
                };
                let Some([x, y]) = offset() else {
                    return Ok(true);
                };
                let (dx, dy) = (x - drag.start[0], y - drag.start[1]);
                if !drag.moved && dx.hypot(dy) < 3.0 {
                    return Ok(true);
                }
                drag.moved = true;
                dial.drag.set(Some(drag));
                let mut hsv = drag.hsv;
                if self.variant() == ColorButtonVariant::Square {
                    if drag.adjust_hue {
                        hsv.hue = strip_hue(y);
                    } else {
                        hsv.saturation = ((x - FIELD_X) / SV_SPAN + 0.5).clamp(0., 1.);
                        hsv.value = (0.5 - y / SV_SPAN).clamp(0., 1.);
                    }
                } else if drag.adjust_hue {
                    if x.hypot(y) < 5.0 {
                        return Ok(true);
                    }
                    hsv.hue = hue(x, y);
                } else {
                    hsv.saturation = (hsv.saturation + dx / TRAVEL).clamp(0.0, 1.0);
                    hsv.value = (hsv.value - dy / TRAVEL).clamp(0.0, 1.0);
                }
                self.edit(hsv)?;
            }
            ButtonRelease if primary => self.finish_drag(false)?,
            GrabBroken | Unmap if dial.drag.get().is_some() => {
                self.finish_drag(true)?;
                return Ok(false);
            }
            KeyPress => {
                self.widget().ensure_interactive()?;
                let Some(key) = key_name(event) else {
                    return Ok(false);
                };
                let key = key.trim_start_matches("KP_");
                if key == "Escape" && dial.drag.get().is_some() {
                    self.finish_drag(true)?;
                    return Ok(true);
                }
                let mods = event.get_state().unwrap_or(0);
                if mods
                    & (crate::accelerator::ACCEL_CONTROL
                        | crate::accelerator::ACCEL_ALT
                        | crate::accelerator::ACCEL_SUPER)
                    != 0
                {
                    return Ok(false);
                }
                let old = self.get_rgba();
                let mut hsv = dial.hsv.get();
                let sign = if matches!(key, "Left" | "Down") {
                    -1.0
                } else {
                    1.0
                };
                match key {
                    "Enter" | "Return" | "ISO_Enter" | "space" | "Space" => {
                        return self.button().activate().map(|()| true);
                    }
                    "Up" | "Down" => hsv.value = (hsv.value + sign * 0.025).clamp(0.0, 1.0),
                    "Left" | "Right" if mods & crate::accelerator::ACCEL_SHIFT != 0 => {
                        hsv.saturation = (hsv.saturation + sign * 0.025).clamp(0.0, 1.0)
                    }
                    "Left" | "Right" => hsv.hue = (hsv.hue + sign / 120.0).rem_euclid(1.0),
                    _ => return Ok(false),
                }
                self.edit(hsv)?;
                if old != self.get_rgba() {
                    self.0.color_set.emit(&self.get_rgba());
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn hue(x: f64, y: f64) -> f64 {
    (x.atan2(-y) / TAU).rem_euclid(1.0)
}

struct DialFace(std::rc::Weak<ColorButtonInner>);

impl ButtonClass for DialFace {
    fn draw_face(
        &self,
        button: &Button,
        ctx: &WidgetDrawContext,
        frame: PixelRect,
    ) -> Result<bool, ToolkitError> {
        let Some(inner) = self.0.upgrade() else {
            return Ok(false);
        };
        if inner.variant == ColorButtonVariant::Square {
            return draw_square(button, ctx, frame, inner.dial.hsv.get());
        }
        let size = frame.width().min(frame.height()).min(SIZE as u32);
        let rect = PixelRect::new(
            frame.x() + i64::from((frame.width() - size) / 2),
            frame.y() + i64::from((frame.height() - size) / 2),
            size,
            size,
        )?;
        if rect.intersection(ctx.clip).is_none() {
            return Ok(true);
        }
        let device = ctx.device_scale().snap_rect(rect)?;
        if device.is_empty() {
            return Ok(true);
        }
        let (w, h) = (device.width(), device.height());
        let scale = f64::from(w.min(h)) / f64::from(SIZE);
        let mut surface = blank_surface(w, h)?;
        let palette = current_theme().palette;
        let widget = button.widget();
        let hot = widget
            .get_state_flags()
            .contains(WidgetStateFlags::PRELIGHT);
        let focus = widget.has_visible_focus()?;
        let sensitive = widget.is_effectively_sensitive();
        let st = inner.state.borrow();
        let c = st.rgba;
        let alpha = if st.use_alpha { c.alpha } else { 1.0 };
        let face = ThemeColor::from_pixel(opaque_px(rgb_of(c)));
        let edge = if focus {
            palette.borders.focus_ring
        } else {
            palette.borders.default
        };
        let (sin, cos) = (inner.dial.hsv.get().hue * TAU).sin_cos();
        let radius = if hot { 16.0 } else { 18.0 };
        let (saturation, value) = if hot { (0.81, 0.95) } else { (0.65, 0.86) };
        let marker_start = [sin * (radius + 0.5), -cos * (radius + 0.5)];
        let marker_end = [sin * 23.5, -cos * 23.5];
        // Analytic coverage at the output scale keeps the rim and the radial marker smooth.
        let cover = |dist: f64| (0.5 + dist * scale).clamp(0.0, 1.0);
        for (i, p) in surface.pixels_mut().iter_mut().enumerate() {
            let x = (f64::from(i as u32 % w) + 0.5 - f64::from(w) / 2.0) / scale;
            let y = (f64::from(i as u32 / w) + 0.5 - f64::from(h) / 2.0) / scale;
            let r = x.hypot(y);
            let coverage = cover(27.0 - r);
            if coverage == 0.0 {
                continue;
            }
            let mut ink = face;
            if alpha < 1.0 {
                let checker = if ((x / 5.0).floor() + (y / 5.0).floor()) as i32 & 1 == 0 {
                    ThemeColor::WHITE
                } else {
                    ThemeColor::from_hex(0xb5b8c0)
                };
                ink = checker.mix(face, alpha);
            }
            if r > radius - 1.0 - 0.5 / scale {
                let chrome = ThemeColor::WHITE.mix(palette.borders.strong, (y + 27.0) / 54.0);
                ink = ink
                    .mix(ThemeColor::BLACK, 0.19 * cover(r - radius + 1.0))
                    .mix(ThemeColor::WHITE, cover(r - radius));
                let rim = cover(r - radius - 1.5);
                let bevel = cover(r - 24.5);
                if rim > 0.0 && bevel < 1.0 {
                    let hue = hue(x, y);
                    // Lift yellow between orange and lime without shifting the hue under the pointer.
                    let yellow = (1.5 - (hue * 12.0 - 2.0).abs()).clamp(0.0, 1.0);
                    let ring = hsv_to_rgb(HsvColor {
                        hue,
                        saturation: saturation + 0.10 * yellow,
                        value: value + (1.0 - value) * yellow,
                    })?;
                    ink = ink.mix(ThemeColor::from_pixel(opaque_px(ring)), rim);
                }
                ink = ink
                    .mix(chrome, bevel)
                    .mix(edge, cover(r - if focus { 25.2 } else { 26.25 }));
                let d = seg_dist([x, y], marker_start, marker_end);
                ink = ink
                    .mix(ThemeColor::from_hex(0x283047), cover(3.25 - d))
                    .mix(ThemeColor::WHITE, cover(2.15 - d));
            }
            if !sensitive {
                ink = ink.mix(palette.surfaces.window, 0.55);
            }
            *p = ink.with_alpha((coverage * 255.0).round() as u8).pixel();
        }
        let image = ImageSnapshot::from_pixels(std::sync::Arc::new(ImagePixels::new(
            surface,
            RgbProfile::Srgb,
        )));
        ctx.paint_physical_image(&image, rect)?;
        Ok(true)
    }
}

// Signed distance from a rounded box centered at the origin.
pub(super) fn rounded(x: f64, y: f64, half_w: f64, half_h: f64, r: f64) -> f64 {
    let dx = x.abs() - half_w + r;
    let dy = y.abs() - half_h + r;
    dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - r
}

fn draw_square(
    button: &Button,
    ctx: &WidgetDrawContext,
    frame: PixelRect,
    hsv: HsvColor,
) -> Result<bool, ToolkitError> {
    let rect = PixelRect::new(
        frame.x() + i64::from(frame.width() / 2) - i64::from(SQUARE_WIDTH / 2),
        frame.y() + i64::from(frame.height() / 2) - i64::from(SIZE / 2),
        SQUARE_WIDTH as u32,
        SIZE as u32,
    )?;
    let Some(clip) = rect
        .intersection(ctx.clip)
        .and_then(|r| r.intersection(frame))
    else {
        return Ok(true);
    };
    let device = ctx.device_scale().snap_rect(rect)?;
    let patch = ctx.device_scale().snap_rect(clip)?;
    if patch.is_empty() {
        return Ok(true);
    }
    let scale = f64::from(device.width()) / f64::from(SQUARE_WIDTH);
    let mut surface = blank_surface(patch.width(), patch.height())?;
    let palette = current_theme().palette;
    let w = button.widget();
    let edge = if w.has_visible_focus()? {
        palette.borders.focus_ring
    } else if w.get_state_flags().contains(WidgetStateFlags::PRELIGHT) {
        palette.borders.strong
    } else {
        palette.borders.default
    };
    let sensitive = w.is_effectively_sensitive();
    let pure = |hue| {
        hsv_to_rgb(HsvColor {
            hue,
            saturation: 1.,
            value: 1.,
        })
    };
    let base = pure(hsv.hue)?;
    let (mx, my) = marker(hsv);
    let hy = (hsv.hue - 0.5) * HUE_SPAN;
    let cover = |d: f64| (0.5 - d * scale).clamp(0., 1.);
    for (row, pixels) in surface
        .pixels_mut()
        .chunks_mut(patch.width() as usize)
        .enumerate()
    {
        let y = ((patch.y() - device.y()) as f64 + row as f64 + 0.5) / scale - SIZE as f64 / 2.;
        let value = (0.5 - y / SV_SPAN).clamp(0., 1.);
        let hue = pure(strip_hue(y))?;
        for (col, p) in pixels.iter_mut().enumerate() {
            let x = ((patch.x() - device.x()) as f64 + col as f64 + 0.5) / scale
                - SQUARE_WIDTH as f64 / 2.;
            let (distance, rgb, ring) = if x < STRIP_X - 8. {
                let s = ((x - FIELD_X) / SV_SPAN + 0.5).clamp(0., 1.);
                let rgb = base.map(|c| value * (1. - (1. - c) * s));
                (
                    rounded(x - FIELD_X, y, 27., 27., 7.5),
                    rgb,
                    ((x - mx).hypot(y - my) - 3.1).abs(),
                )
            } else {
                (
                    rounded(x - STRIP_X, y, 5., 27., 3.),
                    hue,
                    rounded(x - STRIP_X, y - hy, 5.6, 1.8, 1.3).abs(),
                )
            };
            let outline = cover(ring - 1.24);
            let alpha = cover(distance).max(outline);
            if alpha == 0. {
                continue;
            }
            let mut ink = edge.mix(
                ThemeColor::from_pixel(opaque_px(rgb)),
                cover(distance + 0.9),
            );
            if outline > 0. {
                ink = ink
                    .mix(ThemeColor::from_hex(0x141b2b), outline)
                    .mix(ThemeColor::WHITE, cover(ring - 0.74));
            }
            if !sensitive {
                ink = ink.mix(palette.surfaces.window, 0.55);
            }
            *p = ink.with_alpha((alpha * 255.).round() as u8).pixel();
        }
    }
    let image = ImageSnapshot::from_pixels(std::sync::Arc::new(ImagePixels::new(
        surface,
        RgbProfile::Srgb,
    )));
    ctx.paint_physical_image(&image, clip)?;
    Ok(true)
}
