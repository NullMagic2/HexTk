//! Satin glass for selected objects. A view shares one frame callback across
//! its visible selections. No animation state is needed for an empty view.
use super::{WidgetDrawContext, WidgetState, WidgetTick};
use crate::error::ToolkitError;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::motion::EasingCurve;
use crate::theme::{AccentColor, ThemeColor as Color};

pub(super) struct Tide {
    start: i64,
    last: i64,
    colors: [Color; 4],
    dark: bool,
    areas: Vec<GdkRectangle>,
}

fn colors(dark: bool, progress: f64) -> [Color; 4] {
    let (warm, cool) = if dark {
        (
            [0x706637, 0x544710, 0x544200, 0xba9e32],
            [0x506887, 0x183f69, 0x0f467c, 0x34a8ee],
        )
    } else {
        (
            [0xf9f9df, 0xf4f3b8, 0xeded90, 0xcac531],
            [0xdceaf6, 0xcfe2f3, 0xb9d3eb, 0x80a9cf],
        )
    };
    // Sample the rising soft edge at the three gradient stops and the rim.
    std::array::from_fn(|i| {
        let y = [0., 0.49, 1., 0.5][i];
        let mix = (y + progress * 2.4 - 1.088) / 1.224;
        Color::from_hex(warm[i])
            .with_alpha([232, 236, 250, 255][i])
            .mix(Color::from_hex(cool[i]), mix)
    })
}

impl Tide {
    // A repaint replaces the selection(s) inside its clip, including when
    // deselecting, scrolling or moving a previously selected row.
    pub(super) fn forget(&mut self, origin: GdkRectangle, clip: PixelRect) {
        self.areas.retain(|r| {
            let x = i64::from(origin.x) + i64::from(r.x);
            let y = i64::from(origin.y) + i64::from(r.y);
            x >= clip.right()
                || y >= clip.bottom()
                || x + i64::from(r.width) <= clip.x()
                || y + i64::from(r.height) <= clip.y()
        });
    }
}

fn animated(w: &WidgetState) -> bool {
    crate::motion::effective_motion_enabled()
        && w.setting_boolean("gtk-enable-animations", true)
        && w.is_drawable()
        && w.is_effectively_visible()
        && w.is_effectively_sensitive()
}

fn advance(ev: &WidgetTick) -> bool {
    let w = &ev.widget;
    let mut slot = w.inner.frame.tide.borrow_mut();
    let Some(tide) = slot.as_mut() else {
        return false;
    };
    if tide.areas.is_empty() || !animated(w) {
        if !tide.areas.is_empty() && w.is_drawable() && w.is_effectively_visible() {
            let _ = w.queue_draw_region(&tide.areas);
        }
        *slot = None;
        return false;
    }
    let Ok(now) = ev.clock.get_frame_time() else {
        *slot = None;
        return false;
    };
    if now - tide.last < 32_000 {
        return true;
    }
    tide.last = now;
    let phase = ((now - tide.start) as f64 * 1.1 / 7_000_000.) % 2.;
    let t = 1. - (1. - phase).abs();
    let progress = EasingCurve::CubicBezier(0.4, 0., 0.6, 1.).sample(((t - 0.05) / 0.9) as f32);
    let next = colors(tide.dark, f64::from(progress));
    if next != tide.colors {
        tide.colors = next;
        let _ = w.queue_draw_region(&tide.areas);
        // Only selected items painted again will register for the next frame.
        tide.areas.clear();
    }
    true
}

impl WidgetState {
    pub(crate) fn paint_object_selection(
        &self,
        ctx: &WidgetDrawContext,
        bounds: PixelRect,
    ) -> Result<bool, ToolkitError> {
        if bounds.intersection(ctx.clip).is_none() {
            return Ok(true);
        }
        let effects = crate::effects::current_effect_settings();
        if !effects.effective_gradients().needs_gradient_pass() {
            return Ok(false);
        }
        let style = self.get_style_context()?;
        if !self.is_effectively_sensitive()
            || style
                .theme_pixel("accent")?
                .is_some_and(|c| c != AccentColor::BLUE.base().pixel())
        {
            return Ok(false);
        }
        let dark = style
            .theme_pixel("surface_window")?
            .is_some_and(|c| Color(c).relative_luminance() < 0.18);
        let mut slot = self.inner.frame.tide.borrow_mut();
        if slot.is_none()
            && animated(self)
            && let Some(clock) = self.bound_frame_clock()?
        {
            let start = clock.get_frame_time()?;
            self.add_tick_callback(advance)?;
            *slot = Some(Box::new(Tide {
                start,
                last: start,
                colors: colors(dark, 0.),
                dark,
                areas: Vec::new(),
            }));
        }
        let [top, mid, bottom, rim] = if let Some(tide) = slot.as_mut() {
            if tide.dark != dark {
                tide.dark = dark;
                tide.colors = colors(dark, 1.);
            }
            tide.colors
        } else {
            colors(dark, 1.)
        };
        let radius = if effects.effective_rounded_corners() {
            7f64.min(f64::from(bounds.height().min(bounds.width())) / 2.)
        } else {
            0.
        };
        let top = top.mix(Color::WHITE, if dark { 0.10 } else { 0.24 });
        if !ctx.fill_rounded_vertical_gradient(
            bounds,
            [radius; 4],
            top.pixel(),
            mid.pixel(),
            bottom.pixel(),
            bounds.y() as f64,
            bounds.bottom() as f64,
            0.49,
        )? {
            return Ok(false);
        }
        let edge = if self.has_visible_focus()? {
            style.theme_pixel("focus_ring")?.unwrap_or(rim.pixel())
        } else {
            rim.pixel()
        };
        ctx.fill_rounded_box(bounds, radius, Color::TRANSPARENT.pixel(), 1, edge)?;
        if bounds.width() > 14 && bounds.height() > 4 {
            ctx.fill(
                PixelRect::new(bounds.x() + 6, bounds.y() + 1, bounds.width() - 12, 1)?,
                Color::WHITE
                    .with_alpha(if dark { 110 } else { 220 })
                    .pixel(),
            )?;
        }
        if let Some(tide) = slot.as_mut() {
            let a = self.allocation();
            let area = GdkRectangle {
                x: bounds.x() as i32 - a.x,
                y: bounds.y() as i32 - a.y,
                width: bounds.width() as i32,
                height: bounds.height() as i32,
            };
            if !tide.areas.contains(&area) {
                tide.areas.push(area);
            }
        }
        Ok(true)
    }

    pub(crate) fn paint_selected_row(&self, ctx: &WidgetDrawContext) -> Result<bool, ToolkitError> {
        let rect = super::frame::pixel_rect(&self.allocation())?;
        let css = self.get_style_context()?.capture()?;
        self.paint_object_selection(ctx, css.computed().margin.inner_box(rect)?)
    }
}
