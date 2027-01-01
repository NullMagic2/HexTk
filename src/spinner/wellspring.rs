//! Wellspring uses a 200-unit dial (161 for inline indicators). Cache the
//! translucent lens and composite the moving reflections into a single image.
use crate::{
    color::RgbProfile,
    error::ToolkitError,
    geometry::{PixelDimensions, PixelRect},
    image::{ImagePixels, ImageSnapshot},
    surface::{CpuSurface, RgbaPixel},
    theme::ThemeColor as Ink,
    widget::WidgetDrawContext,
};
use std::{
    f64::consts::{PI, TAU},
    sync::Arc,
};

#[derive(Default)]
pub(super) struct Water {
    lens: Option<Lens>,
    frame: Option<(f64, ImageSnapshot)>,
}

struct Lens {
    base: CpuSurface,
    dark: bool,
    small: bool,
    scale: f64,
    coverage: Vec<u8>,
    touched: Vec<usize>,
}

impl Water {
    pub(super) fn paint(
        &mut self,
        ctx: &WidgetDrawContext,
        rect: PixelRect,
        dark: bool,
        time: f64,
    ) -> Result<(), ToolkitError> {
        let device = ctx.device_scale().snap_rect(rect)?;
        if device.is_empty() {
            return Ok(());
        }
        let dims = PixelDimensions::new(device.width(), device.height())?;
        let small = rect.width() <= 40;
        if self.lens.as_ref().is_none_or(|l| (l.base.dimensions(), l.dark, l.small) != (dims, dark, small)) {
            self.lens = Some(Lens::new(dims, dark, small)?);
            self.frame = None;
        }
        if self.frame.as_ref().is_none_or(|(t, _)| *t != time) {
            let surface = self.lens.as_mut().unwrap().render(time);
            self.frame =
                Some((time, ImageSnapshot::from_pixels(Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)))));
        }
        ctx.paint_physical_mask(&self.frame.as_ref().unwrap().1, rect)
    }
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn alpha(c: Ink, a: f64) -> Ink {
    c.with_alpha((a * 255. + 0.5) as u8)
}
fn white(a: f64) -> Ink {
    alpha(Ink::WHITE, 0.93 * a)
}
fn shade(a: f64) -> Ink {
    alpha(Ink::from_hex(0x003482), a)
}
fn gradient(stops: &[(f64, Ink)], x: f64) -> Ink {
    let mut previous = stops[0];
    for &(end, color) in &stops[1..] {
        if x <= end {
            return previous.1.mix(color, (x - previous.0) / (end - previous.0));
        }
        previous = (end, color);
    }
    previous.1
}

impl Lens {
    fn new(dims: PixelDimensions, dark: bool, small: bool) -> Result<Self, ToolkitError> {
        let mut base = CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?;
        let scale = dims.width().min(dims.height()) as f64 / if small { 161. } else { 200. };
        let tint = |a| alpha(Ink::from_hex(if dark { 0x24baff } else { 0x006fea }), a);
        let pool = [
            (0., tint(if dark { 0.09 } else { 0.018 })),
            (0.18, tint(if dark { 0.16 } else { 0.052 })),
            (0.48, tint(if dark { 0.26 } else { 0.118 })),
            (0.69, tint(if dark { 0.37 } else { 0.208 })),
            (0.79, tint(if dark { 0.53 } else { 0.365 })),
            (0.86, Ink::from_hex_rgba(if dark { 0x008bdfb8 } else { 0x0059c9a2 })),
            (0.924, Ink::from_hex_rgba(if dark { 0x065dbfc4 } else { 0x003c9ed3 })),
            (0.97, Ink::from_hex_rgba(if dark { 0x1fc6fda0 } else { 0x068cdc95 })),
            (1., tint(0.42)),
        ];
        let light = [
            (0., white(0.05)),
            (0.16, white(if dark { 0.32 } else { 0.23 })),
            (0.37, white(0.005)),
            (0.77, shade(if dark { 0.06 } else { 0.026 })),
            (0.96, alpha(tint(1.), 0.18)),
            (1., white(0.28)),
        ];
        for (y, row) in base.pixels_mut().chunks_exact_mut(dims.width() as usize).enumerate() {
            let dy = (y as f64 + 0.5 - dims.height() as f64 / 2.) / scale;
            for (x, pixel) in row.iter_mut().enumerate() {
                let dx = (x as f64 + 0.5 - dims.width() as f64 / 2.) / scale;
                let r = (dx * dx + dy * dy).sqrt();
                let cover = (0.5 + (69. - r) * scale).clamp(0., 1.);
                if cover == 0. {
                    continue;
                }
                let f = 1. - r / 69.;
                let depth = ((dx + 3. * f).powi(2) + (dy + 4. * f).powi(2)).sqrt() / 69.;
                let reflection = gradient(&light, 0.5 + (83. * dx + 109. * dy) / 18770.);
                *pixel = reflection.pixel().source_over(gradient(&pool, depth).pixel());
                pixel.alpha = (pixel.alpha as f64 * cover + 0.5) as u8;
            }
        }
        Ok(Self { base, dark, small, scale, coverage: vec![0; dims.pixel_count() as usize], touched: Vec::new() })
    }

    fn render(&mut self, t: f64) -> CpuSurface {
        let mut surface = self.base.clone();
        let dims = surface.dimensions();
        let mut brush = Brush {
            pixels: surface.pixels_mut(),
            w: dims.width() as usize,
            h: dims.height() as usize,
            scale: self.scale,
            dark: self.dark,
            small: self.small,
            coverage: &mut self.coverage,
            touched: &mut self.touched,
        };
        let age = t / 2.62;
        let spin = t * 1.49 * 0.86;
        brush.waves(age, spin);
        brush.spray(age, spin);
        surface
    }
}

struct Brush<'a> {
    pixels: &'a mut [RgbaPixel],
    w: usize,
    h: usize,
    scale: f64,
    dark: bool,
    small: bool,
    coverage: &'a mut [u8],
    touched: &'a mut Vec<usize>,
}

impl Brush<'_> {
    // A stroke is a chain of overlapping round dabs. Composite the maximum
    // coverage once to keep even a subpixel glint smooth and translucent.
    fn stroke(&mut self, length: f64, ink: Ink, path: impl Fn(f64) -> (f64, f64, f64)) {
        if ink.alpha == 0 {
            return;
        }
        let count = (length * self.scale.min(3.) * 1.8).ceil().max(2.) as usize;
        for i in 0..=count {
            let (x, y, width) = path(i as f64 / count as f64);
            let x = x * self.scale + (self.w as f64 - 1.) * 0.5;
            let y = y * self.scale + (self.h as f64 - 1.) * 0.5;
            let width = width * self.scale;
            let extent = 0.5 + 0.5 * width.max(1.);
            let strength = 255. * width.min(1.);
            for py in (y - extent).ceil() as usize..self.h.min((y + extent).floor() as usize + 1) {
                let dy = (py as f64 - y).powi(2);
                for px in (x - extent).ceil() as usize..self.w.min((x + extent).floor() as usize + 1) {
                    let d = ((px as f64 - x).powi(2) + dy).sqrt();
                    let a = ((extent - d).min(1.) * strength + 0.5) as u8;
                    let index = py * self.w + px;
                    if a > self.coverage[index] {
                        if self.coverage[index] == 0 {
                            self.touched.push(index)
                        }
                        self.coverage[index] = a;
                    }
                }
            }
        }
        for i in self.touched.drain(..) {
            let a = std::mem::take(&mut self.coverage[i]);
            let pixel = ink.with_alpha(((u16::from(ink.alpha) * u16::from(a) + 127) / 255) as u8);
            self.pixels[i] = pixel.pixel().source_over(self.pixels[i]);
        }
    }

    fn ribbon(&mut self, a: f64, span: f64, r: f64, slope: f64, bend: f64, width: f64, ink: Ink) {
        self.stroke(span * r + slope.abs(), ink, |u| {
            let taper = (PI * u).sin();
            let d = r + slope * (u - 0.5) + bend * taper;
            let (y, x) = (a + span * (u - 0.5)).sin_cos();
            (x * d, y * d, width * taper)
        });
    }

    fn waves(&mut self, age: f64, spin: f64) {
        let reach = |p: f64| p + 0.32 * p * (1. - p);
        for offset in [0., 0.5] {
            let p = (1.33 * age + offset).fract();
            let r = 2. + 66. * reach(p);
            let w = if self.small { 4. } else { 1.03 };
            let shine = if self.dark { 0.15 } else { 0.18 };
            self.stroke(TAU * r, white(shine * (PI * p).sin()), |u| {
                let (y, x) = (TAU * u).sin_cos();
                (r * x, r * y, w)
            });
        }
        // Outward motion slows at the rim, where the spiral joins the spray.
        let count = if self.small { 3 } else { 4 };
        for i in 0..count {
            let offset = i as f64 / count as f64;
            let p = (age + offset).fract();
            let r = 1.4 + 65.7 * reach(p);
            let a = spin + TAU * offset + 2.267 * p * (2. - p);
            let strength = smooth(11. * p) * smooth(7. * (1. - p));
            let span = 2.24 - 0.61 * p + 0.23 * (PI * p).sin();
            let slope = -(r * 0.47).min(15.6) * (1. - 0.31 * p);
            for k in [0., 1.] {
                let start = a + k * PI + 0.10 * (a * 0.84 + k).sin();
                let bend = 1.1 + 0.85 * (2. * start + 0.4).sin() * (PI * p).sin();
                let shine = strength * (1. - 0.28 * k);
                let thick = if self.small { 6.1 } else { 1.53 + 0.46 * (a + k).cos() };
                let spec = if self.small { 0.91 } else { 0.68 + 0.29 * (start + 2.2).cos() };
                let shadow = if self.dark { 0.28 } else { 0.148 };
                self.ribbon(
                    start - 0.21,
                    span + 0.44,
                    r + 2.1,
                    slope - 0.7,
                    bend + 0.2,
                    thick * 2.35,
                    shade(shadow * shine),
                );
                self.ribbon(start, span, r, slope, bend, thick, white(spec * shine));
                if !self.small {
                    self.ribbon(
                        start + 0.37,
                        span * 0.61,
                        r - 2.4,
                        slope * 0.6,
                        bend * 0.72,
                        0.75,
                        white(0.54 * shine),
                    );
                    let glint = 0.24 + 0.31 * (1.8 * start).sin();
                    self.ribbon(
                        start + glint,
                        0.67,
                        r + slope * glint / span,
                        slope * 0.67 / span,
                        bend * 0.8,
                        thick * 0.86,
                        white(0.93 * shine),
                    );
                }
            }
        }
        if !self.small {
            for i in 0..21 {
                let j = i as f64;
                let p = (age + 0.618 * j).fract();
                let a = spin + j * 2.31 + 2.267 * p * (2. - p) + 0.14 * (j + PI * p).sin();
                let w = (PI * p).sin();
                self.ribbon(a, 0.2 + 0.43 * w, 3. + 64. * reach(p), -4. * w, 0., 0.62 + 0.62 * w, white(0.54 * w));
            }
        }
    }

    fn bead(&mut self, d: f64, a: f64, r: f64, stretch: f64) {
        if r < 0.16 {
            return;
        }
        let (sin, cos) = a.sin_cos();
        let x = cos * d * self.scale + (self.w as f64 - 1.) * 0.5;
        let y = sin * d * self.scale + (self.h as f64 - 1.) * 0.5;
        let radius = r * self.scale;
        let extent = radius * stretch + 0.5;
        let tint = if self.dark { Ink::from_hex(0xa5f4ff) } else { Ink::from_hex(0x0465bd) };
        let edge = if self.dark { Ink::from_hex(0x10a8f1) } else { Ink::from_hex(0x003778) };
        for py in (y - extent).ceil() as usize..self.h.min((y + extent) as usize + 1) {
            for px in (x - extent).ceil() as usize..self.w.min((x + extent) as usize + 1) {
                let (dx, dy) = (px as f64 - x, py as f64 - y);
                let u = (dx * cos + dy * sin) / stretch;
                let v = dy * cos - dx * sin;
                let dist = (u * u + v * v).sqrt();
                let coverage = (radius + 0.5 - dist).clamp(0., 1.) * (2. * radius).min(1.);
                if coverage <= 0. {
                    continue;
                }
                let color = if radius < 1.15 {
                    alpha(tint, 0.86)
                } else {
                    let f = dist / radius;
                    let rim = gradient(
                        &[
                            (0., white(0.23)),
                            (0.5, alpha(tint, 0.23)),
                            (0.86, edge),
                            (1., if self.dark { tint } else { edge }),
                        ],
                        f,
                    );
                    let glint = ((dx / radius + 0.28).powi(2) + (dy / radius + 0.37).powi(2)).sqrt();
                    rim.mix(Ink::WHITE, 1. - smooth((glint - 0.13) / 0.35))
                };
                let pixel = &mut self.pixels[py * self.w + px];
                *pixel = alpha(color, coverage * f64::from(color.alpha) / 255.).pixel().source_over(*pixel);
            }
        }
    }

    fn spray(&mut self, age: f64, spin: f64) {
        let cyan = Ink::from_hex_rgba(if self.dark { 0x3fcfff57 } else { 0x27cdf554 });
        let rim = Ink::from_hex_rgba(if self.dark { 0x8eeaffc4 } else { 0x0050b8bd });
        for i in 0..3 {
            let j = i as f64;
            let a = spin + TAU * j / 3. + 0.06 * (TAU * age + j * 2.).sin();
            let widths = if self.small { [10., 8., 5.15, 6.8] } else { [7.3, 4.6, 2.53, 3.42] };
            self.ribbon(a, 2.24, 60., -10., 2., widths[0], shade(if self.dark { 0.44 } else { 0.36 }));
            self.ribbon(a + 0.29, 1.87, 55.2, -9., 1., widths[1], cyan);
            self.ribbon(a + 0.28, 2.11, 58., -10., 1.1, widths[2], white(0.57));
            self.ribbon(a - 0.14, 1.32, 64.1, -6.3, 0.73, widths[3], white(0.84));
            if self.small {
                let p = (age * 1.54 + j / 3.).fract();
                self.bead(67. + 10. * p, spin + j * TAU / 3., 4.24 * (PI * p).sin(), 1.17);
            } else {
                self.ribbon(a + 0.32, 1.53, 63.7, -7.2, 1.77, 1.1, white(0.67));
                self.ribbon(a - 0.27, 1.75, 68.4, -4.2, 0.48, 2.6, rim);
                self.ribbon(a - 0.42, 1.36, 69.3, -3.1, 0.42, 1., white(0.92));
            }
        }
        if self.small {
            return;
        }
        // Each crest stretches into a bead, pinches off and disperses.
        for i in 0..11 {
            let j = i as f64;
            let a = spin + TAU * j / 11. + 0.14 * (j * 33.).sin();
            let p = (age * (1.52 + 0.18 * (j * 4.1).sin()) + 0.382 * j).fract();
            let height = 17.9 * (0.79 + 0.21 * (j * 15.3).cos());
            let lift = smooth(p / 0.43) * (1. - smooth((p - 0.38) / 0.27));
            let tip = a + 0.21 * p;
            let width = 1.02 + 0.22 * (11.7 * j).sin();
            let whorl = (PI * p).sin();
            self.ribbon(tip - 0.18, 0.54, 69. + whorl * 5.36, -7., 1.8, 1.6 * whorl, rim);
            if lift > 0.02 {
                let extent = height * lift;
                let strength = smooth(lift * 4.);
                for (offset, w, ink) in [(0., 4.9, alpha(rim, 0.65 * strength)), (-0.018, 1.18, white(0.92 * strength))]
                {
                    self.stroke(extent + 9., ink, |u| {
                        let d = 64. + u * (3. + extent);
                        let (y, x) = (tip + offset - 0.19 * (1. - u).powi(2)).sin_cos();
                        (x * d, y * d, w * (1. + (1. - u).powi(3)) * smooth(4. * u) * width)
                    });
                }
            }
            for (k, r) in [3.36, 2.14, 1.42].into_iter().enumerate() {
                let f = (p - 0.303 - k as f64 * 0.065) / (0.69 - k as f64 * 0.075);
                if !(0.0..1.0).contains(&f) {
                    continue;
                }
                let d = 67. + height * (0.73 + 0.58 * f) + f * if k == 0 { 6. } else { 2. };
                let angle = tip + (f * [-12., -21., 3.][k] - k as f64 * 1.55) / d;
                self.bead(d, angle, width * r * smooth(f * 8.) * smooth((1. - f) * 3.5), 1.55 - 0.58 * smooth(2. * f));
            }
            for k in 0..6 {
                let k = k as f64;
                let f = (age * (1.37 + 0.27 * (8. * k + 2. * j).cos()) + 0.297 * k + 0.215 * j).fract();
                let d = 62. + f * (26. + 6. * (j + 4. * k).sin());
                let angle = a - 0.39 + 0.094 * k + 0.35 * f - 0.2 * f * f;
                let r = (f * PI).sin().powf(0.55) * (1.48 + 0.7 * (95. * j + 7. * k).cos());
                self.bead(d, angle, r, 1.16);
            }
        }
        for i in 0..9 {
            let j = i as f64;
            let p = (1.18 * age + j * 0.618).fract();
            let a = spin + TAU * j / 9. + 0.33 + 0.19 * (7.2 * j).sin() - 0.47 * p * p;
            let d = 67. + (26. + 3. * (3.7 * j).sin()) * (1. - (1. - p).powf(1.43));
            let w = (2.52 + 0.8 * (5.1 * j).sin()) * smooth(6. * p) * smooth((1. - p) * 3.1);
            let trail = 1. - smooth(p * 1.74);
            if trail > 0. && w > 0.02 {
                self.stroke(d - 60., alpha(rim, 0.74 * smooth(12. * p) * smooth(3. * trail)), |u| {
                    let r = 67. + (d - 67.) * u;
                    let (y, x) = (a + 0.09 * (1. - u).powi(2)).sin_cos();
                    (r * x, r * y, 2. * w * trail)
                });
            }
            self.bead(d, a, w, 1. + trail * 0.77);
            self.bead(d - 3. - p * 4., a + 0.056 + p * 0.038, w * 0.51, 1.15);
        }
    }
}
