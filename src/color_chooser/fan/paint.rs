//! Device-resolution artwork. The hit test and renderer share strip transforms.
use super::super::artwork::*;
use super::super::dial::rounded;
use super::*;
use crate::geometry::GdkRectangle as Rect;
use crate::{image::ImageSnapshot, widget::WidgetDrawContext};
use ThemeColor as Ink;

const LENGTH: f64 = 210.;
const BAND: f64 = 28.;

#[derive(Clone, Copy, PartialEq)]
struct Strip {
    index: usize,
    sin: f64,
    cos: f64,
    top: f64,
}
impl Strip {
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = (x - PIVOT.0, y - PIVOT.1);
        (x * self.cos + y * self.sin, self.top + y * self.cos - x * self.sin)
    }
}
impl Deck {
    fn strips(self) -> [Strip; 16] {
        let mut order: [usize; 16] = std::array::from_fn(|slot| slot);
        let active = self.position(self.active);
        order.sort_unstable_by_key(|&slot| {
            if self.moving.is_some_and(|(v, _)| self.order[slot] == v) { 0 } else { 1 + active.abs_diff(slot) }
        });
        order.map(|slot| self.strip(self.order[slot]))
    }
    fn strip(self, index: usize) -> Strip {
        let a =
            self.moving.filter(|&(i, _)| i == index).map_or_else(|| angle(self.position(index)), |(_, a)| a);
        let (sin, cos) = a.to_radians().sin_cos();
        Strip { index, sin, cos, top: LENGTH + if self.active == index { 6. } else { 0. } }
    }

    // Only the range between the previous and new front positions changes stacking order.
    fn changed_slots(self, next: Self) -> Result<Option<Rect>, ToolkitError> {
        let slot = |d: &Deck, n: usize| {
            let id = d.order[n];
            (id, id == d.active, d.moving.is_some_and(|(i, _)| i == id))
        };
        let mut changed = (0..16).filter(|&n| slot(&self, n) != slot(&next, n));
        let Some(first) = changed.next() else { return Ok(None) };
        let last = changed.next_back().unwrap_or(first);
        let mut bounds = Strip::slot_bounds(first).union(&Strip::slot_bounds(last))?;
        // A jump across the middle changes the overlap at the crown too.
        if first < 8 && last >= 8 {
            bounds.y = 0;
            bounds.height = FAN.height;
        }
        Ok(Some(bounds))
    }
    pub(super) fn hit(self, p: (f64, f64)) -> Option<Part> {
        if (p.0 - PIVOT.0).hypot(p.1 - PIVOT.1) <= 40. {
            return Some(Part::Hue);
        }
        for strip in self.strips() {
            let (x, y) = strip.point(p.0, p.1);
            if rounded(x, y - LENGTH / 2., 20., LENGTH / 2., 10.) <= 0. {
                return Some(Part::Card(strip.index, ((y / BAND) as usize).min(5)));
            }
        }
        None
    }
}

fn card(art: &mut CpuSurface, strip: Strip, at: PixelRect, clip: PixelRect, scale: f64, behind: bool) {
    let colors = TONES[strip.index].map(Ink::from_hex);
    let radius = 25. / strip.cos;
    for row in clip.y()..clip.bottom() {
        let y = (row as f64 + 0.5) / scale;
        // Scan only the visible width of the rotated card on each line.
        let cx = PIVOT.0 + (PIVOT.1 - y) * strip.sin / strip.cos;
        let lo = (((cx - radius) * scale).floor() as i64).max(clip.x());
        let hi = (((cx + radius) * scale).ceil() as i64).min(clip.right());
        if lo >= hi {
            continue;
        }
        let line = art.row_mut((lo - at.x()) as u32, (row - at.y()) as u32, (hi - lo) as usize).unwrap();
        for (k, p) in line.iter_mut().enumerate() {
            if behind && p.alpha == 255 {
                continue;
            }
            let (x, t) = strip.point((lo as f64 + k as f64 + 0.5) / scale, y);
            if t < -5. || t > LENGTH + 5. {
                continue;
            }
            let d = if (10. ..=LENGTH - 10.).contains(&t) {
                x.abs() - 20.
            } else {
                rounded(x, t - LENGTH / 2., 20., LENGTH / 2., 10.)
            };
            let mut bg = Ink::TRANSPARENT;
            if d > -1.5 {
                bg = over(bg, Ink::from_hex(0x172339), (1. - d.max(0.) / 4.).max(0.).powi(2) * 0.28);
                bg = over(bg, Ink::WHITE, 0.5 - d * scale);
            }
            let j = ((t / BAND) as usize).min(5);

            let mut tone = colors[j];
            let edge = (t / BAND).round();
            if (1.0..=5.).contains(&edge) && (t - edge * BAND).abs() * scale < 0.5 {
                tone = colors[edge as usize - 1].mix(colors[edge as usize], 0.5 + (t - edge * BAND) * scale);
            }
            let pixel = if d < -2. { tone.pixel() } else { over(bg, tone, 0.5 - (d + 1.) * scale).pixel() };
            *p = if behind { p.source_over(pixel) } else { pixel.source_over(*p) };
        }
    }
}

fn wheel(x: f64, y: f64, s: f64) -> Ink {
    let r = x.hypot(y);
    if r > 44. {
        return Ink::TRANSPARENT;
    }
    let shadow = Ink::rgba(14, 24, 40, ((43. - x.hypot(y - 1.)).clamp(0., 5.) * 12.) as u8);
    let shine = (0.5 - y / 84. + 0.16 * ((r - 32.) * 1.5).sin()).clamp(0., 1.);
    let metal = Ink::from_hex(0x647187).mix(Ink::WHITE, shine);
    let mut ink = over(shadow, metal, 0.5 + (39.5 - r) * s);
    ink = over(ink, Ink::WHITE, 0.7 * (0.5 + (0.45 - (r - 38.).abs()) * s).clamp(0., 1.));
    ink = over(ink, Ink::from_hex(0x162039), 0.5 + (32.7 - r) * s);
    if r < 33. {
        let hue = (180. + x.atan2(-y).to_degrees()) / 360.;
        let rgb = hsv_to_rgb(HsvColor { hue, saturation: (r / 32.).min(1.), value: 1. }).unwrap();
        ink = over(ink, Ink(opaque_px(rgb)), 0.5 + (32. - r) * s);
    }
    ink
}

// Keep shading on the paper rim only. The entire inset uses the selected RGB.
pub(super) fn chip(color: GdkRgba) -> Result<ColorSwatch, ToolkitError> {
    let cache = RefCell::new(None);
    let sw = ColorSwatch::with_face(color, 60, move |e, sw, rgba| {
        let focus = sw.widget().has_visible_focus()?;
        let rgb = opaque_px(rgb_of(rgba));
        stamp(e, &mut cache.borrow_mut(), rect(0, 0, 110, 60), (rgb, focus), |x, y, s| {
            let (u, v) = (0.99756 * x - 0.06976 * y, 0.06976 * x + 0.99756 * y);
            if u.abs() < 41. && v.abs() < 18. {
                return Ink(rgb);
            }
            let d = rounded(u, v, 48., 23., 6.);
            let shadow = Ink::rgba(10, 18, 34, (74. * (1. - (d - y * 0.06).max(0.) / 4.).max(0.)) as u8);
            let rim = if focus { Ink::from_hex(0x3585ee) } else { Ink::from_hex(0xfdfdff) };
            let paper = over(shadow, rim, 0.5 - d * s);
            over(paper, Ink(rgb), 0.5 - (d + 4.) * s)
        })
    })?;
    sw.widget().set_size_request(110, 60);
    sw.widget().set_tooltip_text(Some("Edit exact color"))?;
    sw.set_selectable(false);
    sw.set_use_alpha(false)?;
    Ok(sw)
}

#[derive(Default)]
pub(super) struct Artwork {
    scale: crate::scaling::ScaleFactor,
    phase: (i64, i64),
    strips: [Layer<Strip>; 16],
    background: Option<(Deck, CpuSurface)>,
    mark: Layer<(Strip, usize)>,
    wheel: Layer<()>,
    cursor: Layer<(f64, f64)>,
}

const FAN: Rect = rect(8, 0, 374, 222);
const DIAL: Rect = rect(151, 176, 88, 88);
impl Strip {
    fn slot_bounds(slot: usize) -> Rect {
        let (sin, cos) = angle(slot).to_radians().sin_cos();
        Strip { index: slot, sin, cos, top: LENGTH + 6. }.bounds()
    }
    fn bounds(self) -> Rect {
        let x = PIVOT.0 + self.top * self.sin;
        let y = (PIVOT.1 - self.top * self.cos - 25.).max(0.).floor() as i32;
        let left = (x.min(PIVOT.0) - 25.).max(8.).floor() as i32;
        rect(left, y, (x.max(PIVOT.0) + 25.).min(382.).ceil() as i32 - left, 222 - y)
    }
    fn mark(self, shade: usize) -> Rect {
        let r = self.top - (shade as f64 + 0.5) * BAND;
        rect((PIVOT.0 + r * self.sin).round() as i32 - 23, (PIVOT.1 - r * self.cos).round() as i32 - 23, 46, 46)
    }
}

impl Paint {
    fn cursor(self) -> (f64, f64) {
        let (sin, cos) = (self.h - 180.).to_radians().sin_cos();
        (PIVOT.0 + 29. * self.s * sin, PIVOT.1 - 29. * self.s * cos)
    }
    fn cursor_rect(self) -> Rect {
        let (x, y) = self.cursor();
        rect(x.round() as i32 - 7, y.round() as i32 - 7, 14, 14)
    }
}

impl ColorFan {
    pub(super) fn invalidate(&self, prev: Deck, next: Deck, old: Paint, c: Paint) -> Result<(), ToolkitError> {
        let w = self.0.canvas.widget();
        let dx = (w.allocation().width - WIDTH) / 2;
        let mut dirty = Vec::new();
        fn pair(dirty: &mut Vec<Rect>, a: Rect, b: Rect) -> Result<(), ToolkitError> {
            if a.intersect(&b)?.is_some() {
                dirty.push(a.union(&b)?);
            } else {
                dirty.extend([a, b]);
            }
            Ok(())
        }
        if prev != next {
            if let Some(mut r) = prev.changed_slots(next)? {
                for d in [prev, next] {
                    if let Some((i, _)) = d.moving {
                        r = r.union(&d.strip(i).bounds())?
                    }
                }
                dirty.push(r);
            } else if let (Some((i, _)), Some((j, _))) = (prev.moving, next.moving) {
                dirty.push(prev.strip(i).bounds().union(&next.strip(j).bounds())?);
            } else {
                let strip = next.strip(next.active);
                pair(&mut dirty, strip.mark(prev.shade), strip.mark(next.shade))?;
            }
        }
        if (old.h, old.s) != (c.h, c.s) && (old.s != 0. || c.s != 0.) {
            pair(&mut dirty, old.cursor_rect(), c.cursor_rect())?;
        }
        let rgb = opaque_px(rgb_of(old.rgba)) != opaque_px(rgb_of(c.rgba));
        if rgb {
            self.0.chip.set_rgba(GdkRgba { alpha: 1., ..c.rgba })?;
            self.0.hex.set_text(&hex_text(c.rgba))?;
        }
        Brush::invalidate(
            &self.0.strips[0].widget(),
            old.l,
            c.l,
            opaque_px(old.rgb(0.5)) != opaque_px(c.rgb(0.5)),
            rgb,
        )?;
        Brush::invalidate(&self.0.strips[1].widget(), 1. - old.rgba.alpha, 1. - c.rgba.alpha, rgb, false)?;
        if !dirty.is_empty() {
            for r in &mut dirty {
                r.x += dx;
            }
            w.queue_draw_region(&dirty)?;
        }
        Ok(())
    }

    pub(super) fn paint(&self, ctx: &WidgetDrawContext) -> Result<(), ToolkitError> {
        let a = self.0.canvas.widget().allocation();
        let origin = (i64::from(a.x + (a.width - WIDTH) / 2), i64::from(a.y));
        let bounds = PixelRect::new(origin.0, origin.1, WIDTH as u32, HEIGHT as u32)?;
        let Some(clip) = bounds.intersection(ctx.clip) else { return Ok(()) };
        let scale = ctx.device_scale();
        let s = f64::from(scale.numerator()) / f64::from(scale.denominator());
        let device = scale.snap_rect(clip)?;
        if device.is_empty() {
            return Ok(());
        }
        let left = device.x() - scale.snap_edge(origin.0)?;
        let top = device.y() - scale.snap_edge(origin.1)?;
        let mut output = if ctx.records_gpu_commands() {
            None
        } else {
            Some(blank_surface(device.width(), device.height())?)
        };
        let mut artwork = self.0.art.borrow_mut();
        let art = &mut *artwork;
        let den = i64::from(scale.denominator());
        let phase = (origin.0.rem_euclid(den), origin.1.rem_euclid(den));
        if art.scale != scale || art.phase != phase {
            *art = Artwork { scale, phase, ..Default::default() };
        }
        let color = self.0.color.get();
        let deck = self.0.deck.get();
        let logical = |r: Rect| {
            PixelRect::new(origin.0 + r.x as i64, origin.1 + r.y as i64, r.width as u32, r.height as u32)
        };
        let base = scale.snap_rect(bounds)?;
        let region = |r: Rect| -> Result<PixelRect, ToolkitError> {
            Ok(scale.snap_rect(logical(r)?)?.translated(-base.x(), -base.y())?)
        };
        let patch = PixelRect::new(left, top, device.width(), device.height())?;
        // HexTk clips shared textures and composites them directly on accelerated
        // windows. Software windows blend the same layers in one damage-sized patch.
        let layer =
            |output: &mut Option<CpuSurface>, img: &ImageSnapshot, r: Rect| -> Result<(), ToolkitError> {
                if let Some(buf) = output {
                    let bounds = region(r)?;
                    if let Some(p) = bounds.intersection(patch) {
                        buf.blit(
                            img.storage.pixels().unwrap().surface(),
                            p.translated(-bounds.x(), -bounds.y())?,
                            p.x() - left,
                            p.y() - top,
                        )?;
                    }
                    Ok(())
                } else {
                    ctx.paint_physical_image(img, logical(r)?)
                }
            };
        let fan = region(FAN)?;
        // The opaque centre of the dial hides every strip underneath it.
        let local = rect(
            (clip.x() - origin.0) as i32,
            (clip.y() - origin.1) as i32,
            clip.width() as i32,
            clip.height() as i32,
        );
        let dx = (local.x - 195).abs().max((local.x + local.width - 195).abs());
        let dy = (local.y - 220).abs().max((local.y + local.height - 220).abs());
        let under_dial = dx * dx + dy * dy <= 38 * 38;
        if !under_dial && let Some(visible) = fan.intersection(patch) {
            let strips = deck.strips();
            // On CPU, flatten stationary strips once and update only changed slots.
            if let Some(buf) = &mut output {
                let dirty = match &art.background {
                    Some((last, _)) => last.changed_slots(deck)?,
                    None => {
                        art.background = Some((deck, blank_surface(fan.width(), fan.height())?));
                        Some(FAN)
                    }
                };
                let (last, bg) = art.background.as_mut().unwrap();
                if let Some(dirty) = dirty {
                    let area = region(dirty)?;
                    bg.fill_rect(area.translated(-fan.x(), -fan.y())?, RgbaPixel::TRANSPARENT);
                    for &strip in strips.iter().skip(usize::from(deck.moving.is_some())) {
                        card(bg, strip, fan, area, s, true);
                    }
                    *last = deck;
                }
                let p = visible;
                buf.copy_rect_from(
                    bg,
                    ((p.x() - fan.x()) as u32, (p.y() - fan.y()) as u32),
                    p.translated(-left, -top)?,
                );
            }
            for strip in strips.into_iter().rev() {
                if let Some(buf) = &mut output {
                    if deck.moving.is_some_and(|(i, _)| i == strip.index) {
                        card(buf, strip, patch, visible, s, false);
                    }
                } else {
                    let r = strip.bounds();
                    let bounds = region(r)?;
                    if bounds.intersection(patch).is_none() {
                        continue;
                    }
                    let card_image = cached(&mut art.strips[strip.index], strip, || {
                        let mut surface = blank_surface(bounds.width(), bounds.height())?;
                        card(&mut surface, strip, bounds, bounds, s, false);
                        Ok(image(surface))
                    })?;
                    layer(&mut output, card_image, r)?;
                }
                if strip.index == deck.active {
                    let r = strip.mark(deck.shade);
                    if region(r)?.intersection(patch).is_none() {
                        continue;
                    }
                    let selection = cached(&mut art.mark, (strip, deck.shade), || {
                        let mark = if Ink::from_hex(TONES[deck.active][deck.shade]).relative_luminance() > 0.42
                        {
                            Ink::from_hex(0x192237)
                        } else {
                            Ink::WHITE
                        };
                        let rect = region(r)?;
                        let stamp = raster(rect, s, |x, y| {
                            let (x, t) = strip.point(x, y);
                            let ring = rounded(x, t - (deck.shade as f64 + 0.5) * BAND, 16., 11., 3.).abs();
                            let tone =
                                over(Ink::TRANSPARENT, Ink::BLACK, 0.3 * (0.5 + (2. - ring) * s).clamp(0., 1.));
                            over(tone, mark, 0.5 + (1. - ring) * s).pixel()
                        });
                        snapshot(rect, stamp)
                    })?;
                    layer(&mut output, selection, r)?;
                }
            }
        }
        let dial = region(DIAL)?;
        if dial.intersection(patch).is_some() {
            let wheel_img = cached(&mut art.wheel, (), || {
                let data = raster(dial, s, |x, y| wheel(x - PIVOT.0, y - PIVOT.1, s).pixel());
                snapshot(dial, data)
            })?;
            layer(&mut output, wheel_img, DIAL)?;
            let (x, y) = color.cursor();
            let cursor = region(color.cursor_rect())?;
            if cursor.intersection(patch).is_some() {
                let cursor_img = cached(&mut art.cursor, (x, y), || {
                    let data = raster(cursor, s, |u, v| {
                        let d = (u - x).hypot(v - y);
                        let rim = over(Ink::TRANSPARENT, Ink::rgba(30, 40, 60, 160), 0.5 + (5.7 - d) * s);
                        let rim = over(rim, Ink::WHITE, 0.5 + (4.8 - d) * s);
                        over(Ink::TRANSPARENT, rim, 0.5 + (d - 2.5) * s).pixel()
                    });
                    snapshot(cursor, data)
                })?;
                layer(&mut output, cursor_img, color.cursor_rect())?;
            }
        }
        if let Some(buf) = output {
            ctx.paint_physical_mask(&image(buf), clip)?;
        }
        Ok(())
    }
}
