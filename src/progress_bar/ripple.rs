//! Ripple Echo. Evaluate the wave once per column, and the glass tint once per row.
//! All distances along the bar are logical pixels. The thin highlights and capsule
//! edge are sampled on the target device grid.
use super::*;
use crate::geometry::PixelDimensions;
use crate::image::{ImagePixels, ImageSnapshot};
use crate::surface::CpuSurface;
use crate::widget::WidgetDrawContext;

const PERIOD: f32 = 5.3;
const FRAME_US: i64 = 33_333;

#[derive(Default)]
pub(super) struct Ripple {
    pub(super) pending: Cell<bool>,
    phase: Cell<f32>,
    last: Cell<i64>,
    changed: Cell<i64>,
    damage: Cell<Option<GdkRectangle>>,
}

impl Ripple {
    pub(super) fn record(&self, alloc: GdkRectangle, fill: Option<PixelRect>) {
        self.damage.set(fill.map(|r| GdkRectangle {
            x: (r.x() - i64::from(alloc.x)) as i32,
            y: (r.y() - i64::from(alloc.y)) as i32,
            width: r.width() as i32,
            height: r.height() as i32,
        }));
    }

    fn enabled(w: &WidgetState) -> bool {
        w.is_drawable()
            && w.is_effectively_visible()
            && w.is_effectively_sensitive()
            && crate::motion::effective_motion_enabled()
            && w.setting_boolean("gtk-enable-animations", true)
    }

    // An unchanged value is a static meter. Let the last wave travel for
    // one period, then release the clock until the next progress change.
    pub(super) fn advance(&self, bar: &ProgressBar) -> Result<(), ToolkitError> {
        let w = bar.widget();
        if !Self::enabled(&w) {
            return Ok(());
        }
        let Some(clock) = w.bound_frame_clock()? else {
            return Ok(());
        };
        let now = clock.get_frame_time()?;
        self.changed.set(now);
        if bar.inner.tick.get().is_some() {
            return Ok(());
        }
        self.last.set(now);
        let weak = bar.downgrade();
        let id = w.add_tick_callback(move |ev| {
            let Some(bar) = weak.upgrade() else {
                return false;
            };
            let ripple = &bar.inner.ripple;
            let running = ev.clock.get_frame_time().is_ok_and(|now| {
                let elapsed = now.saturating_sub(ripple.last.get());
                if elapsed < FRAME_US {
                    return true;
                }
                let Some(r) = ripple.damage.get() else {
                    return false;
                };
                if !Self::enabled(&ev.widget) {
                    return false;
                }
                let speed = crate::motion::effective_speed_scale();
                if now.saturating_sub(ripple.changed.get()) as f32 * speed > PERIOD * 1e6 {
                    return false;
                }
                ripple.last.set(now);
                ripple
                    .phase
                    .set((ripple.phase.get() + elapsed as f32 * 1e-6 * speed) % PERIOD);
                ev.widget
                    .queue_draw_area(r.x, r.y, r.width, r.height)
                    .is_ok()
            });
            if !running {
                bar.inner.tick.set(None);
            }
            running
        })?;
        bar.inner.tick.set(Some(id));
        Ok(())
    }

    pub(super) fn paint(
        &self,
        ctx: &WidgetDrawContext,
        rect: PixelRect,
        vertical: bool,
        inverted: bool,
        sapphire: bool,
    ) -> Result<(), ToolkitError> {
        if rect.intersection(ctx.clip).is_none() {
            return Ok(());
        }
        let device = ctx.device_scale().snap_rect(rect)?;
        if device.is_empty() {
            return Ok(());
        }
        let dims = PixelDimensions::new(device.width(), device.height())?;
        let mut surface = CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?;
        let (length, height, logical) = if vertical {
            (dims.height(), dims.width(), rect.height())
        } else {
            (dims.width(), dims.height(), rect.width())
        };
        let width = dims.width() as usize;
        let scale = length as f32 / logical as f32;
        let h = height as f32;
        let radius = length.min(height) as f32 * 0.5;
        let water: Vec<_> = (0..length)
            .map(|x| {
                let from_tip = if inverted { x } else { length - 1 - x };
                Wave::at((from_tip as f32 + 0.5) / scale, self.phase.get())
            })
            .collect();
        let pixels = surface.pixels_mut();
        for y in 0..height {
            let depth = (y as f32 + 0.5) / h;
            let base = tint(depth, sapphire);
            let dy = (radius - depth.min(1.0 - depth) * h).max(0.0);
            for (x, wave) in water.iter().enumerate() {
                let dx = (radius - x.min(length as usize - 1 - x) as f32 - 0.5).max(0.0);
                let coverage = if dx > 0.0 && dy > 0.0 {
                    (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let offset = if vertical {
                    x * width + y as usize
                } else {
                    y as usize * width + x
                };
                pixels[offset] =
                    wave.pixel(depth, h, base, coverage, if sapphire { 0.72 } else { 1.0 });
            }
        }
        let mut image =
            ImageSnapshot::from_pixels(Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)));
        image.logical_dimensions = Some(PixelDimensions::new(rect.width(), rect.height())?);
        ctx.paint_image(&image, rect)?;
        Ok(())
    }
}

// Original soft Ripple Echo, at half speed. The two glints follow the
// outgoing disturbance. There is no alternating dark band under the crest.
struct Wave {
    surface: f32,
    glint: f32,
}

impl Wave {
    fn at(d: f32, phase: f32) -> Self {
        let time = (phase + 1.8) % PERIOD;
        let mut surface = 0.34
            + 0.022 * (0.044 * d + 2.0 * phase * std::f32::consts::TAU / PERIOD).sin()
            + 0.011 * (0.074 * d - phase * std::f32::consts::TAU / PERIOD).sin();
        let mut glint = 0.5 * bell((d - 9.) / 6.);
        for i in 0..3 {
            let age = (time + i as f32 * PERIOD) * 0.5;
            let dx = d - 66.0 * age;
            let amplitude = (age * 5.).min(1.) * (7.95 - age).min(1.) * (-0.41 * age).exp();
            surface += 0.126 * amplitude * bell(dx / 38.73) * (0.137 * dx - 1.33 * age).sin();
            let offset = dx - (1.33 * age - std::f32::consts::FRAC_PI_2) / 0.137;
            glint += amplitude * (bell(offset / 9.) + 0.52 * bell((offset + 40.) / 9.));
        }
        Self { surface, glint }
    }

    fn pixel(
        &self,
        y: f32,
        height: f32,
        base: [f32; 3],
        coverage: f32,
        intensity: f32,
    ) -> RgbaPixel {
        let delta = y - self.surface;
        let line = (1.0 - delta.abs() * height.min(25.) * 0.74).max(0.);
        let reflection = (1.0 - (delta - 0.36).abs() * 11.).max(0.);
        let light = (line * (0.42 + 0.42 * self.glint)
            + reflection * reflection * self.glint * 0.91
            + (-delta * 12.).clamp(0., 1.) * 0.17)
            .min(1.)
            * intensity;
        let lit = |v| (v + (255.0 - v) * light) as u8;
        RgbaPixel::new(
            lit(base[0]),
            lit(base[1]),
            lit(base[2]),
            (coverage * 255. + 0.5) as u8,
        )
    }
}

fn bell(x: f32) -> f32 {
    (-x * x).exp()
}

fn tint(y: f32, sapphire: bool) -> [f32; 3] {
    const STOPS: [(f32, [u32; 2]); 7] = [
        (0., [0x1778cb, 0x184fae]),
        (0.12, [0xafe6ff, 0x82bbef]),
        (0.34, [0x45baf8, 0x3985dc]),
        (0.58, [0x208eea, 0x255ac3]),
        (0.83, [0x0a59b9, 0x153d9b]),
        (0.96, [0x083d8c, 0x102b70]),
        (1., [0x1355a8, 0x204b98]),
    ];
    let i = STOPS.partition_point(|(p, _)| *p < y);
    let (lo, a) = STOPS[i - 1];
    let (hi, b) = STOPS[i];
    let channel = |rgb: [u32; 2], n: usize| ((rgb[sapphire as usize] >> (16 - 8 * n)) & 255) as f32;
    std::array::from_fn(|n| channel(a, n) + (channel(b, n) - channel(a, n)) * (y - lo) / (hi - lo))
}
