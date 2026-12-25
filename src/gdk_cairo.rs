//! Owned Rust raster drawing surfaces and contexts.

use crate::color::{GdkRgba, RgbProfile};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_window::{GdkDrawingContext, GdkWindowRegion};
use crate::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use crate::image::{ImagePixelChannels, ImagePixels};
use crate::scaling::ScaleFactor;
use crate::surface::{CpuSurface, RgbaPixel, SurfaceError};
use crate::vector_path::{FlattenOptions, FlattenedPath, PathCommand, PathFillRule, PathPoint, PathSnapshot};
use crate::vector_transform::VectorTransform;
use std::cell::{Cell, RefCell, RefMut};
use std::rc::Rc;
use std::sync::Arc;

const SAMPLE_OFFSETS: [[f64; 2]; 4] = [[0.25, 0.25], [0.75, 0.25], [0.25, 0.75], [0.75, 0.75]];

fn invalid_ctx() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidText, "gdk raster: invalid context")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkRasterContent { Color, Alpha, ColorAlpha }

struct RasterSurfaceInner {
    pixels: Rc<RefCell<CpuSurface>>,
    scale: ScaleFactor,
    offset: [f64; 2],
    profile: RgbProfile,
    content: GdkRasterContent,
}

#[derive(Clone)]
pub struct GdkRasterSurface(Rc<RasterSurfaceInner>);

fn map_pixels(pixels: &mut CpuSurface, map: impl Fn(RgbaPixel) -> RgbaPixel) -> Result<(), SurfaceError> {
    let (w, h) = (pixels.dimensions().width(), pixels.dimensions().height());
    for y in 0..h {
        for x in 0..w {
            let p = pixels.pixel(x, y).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: out of bounds"))?;
            pixels.set_pixel(x, y, map(p))?;
        }
    }
    Ok(())
}

impl GdkRasterSurface {
    pub fn allocate(dimensions: PixelDimensions, scale: ScaleFactor, profile: RgbProfile, content: GdkRasterContent) -> Result<Self, ToolkitError> {
        let pixels = CpuSurface::new(dimensions, content_pixel(RgbaPixel::TRANSPARENT, content))?;
        Ok(Self::build(Rc::new(RefCell::new(pixels)), scale, [0.0; 2], profile, content))
    }

    fn build(pixels: Rc<RefCell<CpuSurface>>, scale: ScaleFactor, offset: [f64; 2], profile: RgbProfile, content: GdkRasterContent) -> Self {
        Self(Rc::new(RasterSurfaceInner { pixels, scale, offset, profile, content }))
    }

    pub fn new(pixels: CpuSurface, scale: ScaleFactor, offset: [f64; 2], profile: RgbProfile) -> Result<Self, ToolkitError> {
        Self::from_shared_pixels(Rc::new(RefCell::new(pixels)), scale, offset, profile)
    }

    pub(crate) fn from_shared_pixels(pixels: Rc<RefCell<CpuSurface>>, scale: ScaleFactor, offset: [f64; 2], profile: RgbProfile) -> Result<Self, ToolkitError> {
        PathPoint::new(offset[0], offset[1])?;
        Ok(Self::build(pixels, scale, offset, profile, GdkRasterContent::ColorAlpha))
    }

    pub fn dimensions(&self) -> PixelDimensions { self.0.pixels.borrow().dimensions() }
    pub fn device_scale(&self) -> ScaleFactor { self.0.scale }
    pub fn profile(&self) -> RgbProfile { self.0.profile }
    pub fn content(&self) -> GdkRasterContent { self.0.content }

    pub fn snapshot(&self) -> Result<Arc<ImagePixels>, ToolkitError> {
        let mut pixels = self.0.pixels.borrow().clone();
        let content = self.0.content;
        if content == GdkRasterContent::Alpha {
            map_pixels(&mut pixels, |p| content_pixel(p, content))?;
        }
        let ch = if content == GdkRasterContent::Color { ImagePixelChannels::Rgb } else { ImagePixelChannels::Rgba };
        Ok(Arc::new(ImagePixels::new_with_channels(pixels, self.0.profile, ch)?))
    }

    fn transform(&self) -> Result<VectorTransform, ToolkitError> {
        let [x, y] = self.0.offset;
        Ok(VectorTransform::from_scale(self.0.scale).then(VectorTransform::translation(x, y)?)?)
    }
}

fn content_pixel(mut p: RgbaPixel, c: GdkRasterContent) -> RgbaPixel {
    match c {
        GdkRasterContent::Color => p.alpha = u8::MAX,
        GdkRasterContent::Alpha => (p.red, p.green, p.blue) = (0, 0, 0),
        GdkRasterContent::ColorAlpha => {}
    }
    p
}

pub(crate) fn premultiplied_channel(channel: u8, alpha: u8) -> u32 {
    let prod = u32::from(channel) * u32::from(alpha) + 128;
    ((prod >> 8) + prod) >> 8
}

pub(crate) fn unpremultiplied_channel(channel: u8, alpha: u8) -> u8 {
    let a = u32::from(alpha);
    if a == 0 { 0 } else { ((u32::from(channel) * 255 + a / 2) / a).min(255) as u8 }
}

fn normalized_byte(v: f64) -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 }

fn covering_rect(left: f64, top: f64, right: f64, bottom: f64) -> Result<PixelRect, ToolkitError> {
    let (x, y) = (left.floor(), top.floor());
    let ext = |v: f64| (0.0..=f64::from(u32::MAX)).contains(&v).then_some(v as u32)
        .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Overflow, "gdk raster: capacity"));
    Ok(PixelRect::new(x as i64, y as i64, ext(right.ceil() - x)?, ext(bottom.ceil() - y)?)?)
}

#[derive(Clone)]
enum RasterSource {
    Solid(GdkRgba),
    Image { surface: GdkRasterSurface, device_to_image: VectorTransform },
}

#[derive(Clone)]
struct RasterParameters {
    source: RasterSource,
    clip: GdkWindowRegion,
    user_transform: VectorTransform,
    fill_rule: PathFillRule,
}

struct RasterState {
    parameters: RasterParameters,
    path: Vec<PathCommand>,
    saved: Vec<RasterParameters>,
}

enum RasterTarget {
    Image(GdkRasterSurface),
    Frame(crate::gdk_window::WeakGdkDrawingContext),
    #[allow(dead_code)]
    Direct(crate::gdk_window::GdkDirectDrawing),
}

struct RasterContextInner {
    marked_for_widget_draw: Cell<bool>,
    target: RasterTarget,
    base_transform: VectorTransform,
    state: RefCell<RasterState>,
}

#[derive(Clone)]
pub struct GdkRasterContext(Rc<RasterContextInner>);

impl GdkRasterContext {
    pub fn new(surface: &GdkRasterSurface) -> Result<Self, ToolkitError> {
        let clip = GdkWindowRegion::new([surface.dimensions().bounds()]);
        Ok(Self::from_target(RasterTarget::Image(surface.clone()), surface.transform()?, clip))
    }

    pub(crate) fn for_frame(frame: &GdkDrawingContext) -> Result<Self, ToolkitError> {
        let tf = VectorTransform::from_scale(frame.get_window().get_scale_factor());
        Ok(Self::from_target(RasterTarget::Frame(frame.downgrade()), tf, frame.raster_clip()?))
    }

    fn from_target(target: RasterTarget, base_transform: VectorTransform, clip: GdkWindowRegion) -> Self {
        Self(Rc::new(RasterContextInner {
            marked_for_widget_draw: Cell::new(false), target, base_transform,
            state: RefCell::new(RasterState {
                parameters: RasterParameters {
                    source: RasterSource::Solid(GdkRgba::new(0.0, 0.0, 0.0, 1.0)), clip,
                    user_transform: VectorTransform::IDENTITY, fill_rule: PathFillRule::NonZero,
                },
                path: Vec::new(), saved: Vec::new(),
            }),
        }))
    }

    pub fn same_object(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    pub fn is_valid(&self) -> bool {
        match &self.0.target {
            RasterTarget::Image(_) => true,
            RasterTarget::Frame(f) => f.upgrade().is_some_and(|f| f.is_valid()),
            RasterTarget::Direct(d) => d.window().is_some(),
        }
    }

    fn ensure_valid(&self) -> Result<(), ToolkitError> { self.is_valid().then_some(()).ok_or_else(invalid_ctx) }
    fn state(&self) -> Result<RefMut<'_, RasterState>, ToolkitError> { self.ensure_valid()?; Ok(self.0.state.borrow_mut()) }
    fn device_transform(&self, s: &RasterState) -> Result<VectorTransform, ToolkitError> { Ok(s.parameters.user_transform.then(self.0.base_transform)?) }

    fn content(&self) -> GdkRasterContent {
        match &self.0.target {
            RasterTarget::Image(s) => s.content(),
            RasterTarget::Frame(_) | RasterTarget::Direct(_) => GdkRasterContent::ColorAlpha,
        }
    }

    pub fn target_surface(&self) -> Option<GdkRasterSurface> {
        match &self.0.target { RasterTarget::Image(s) => Some(s.clone()), _ => None }
    }

    pub fn save(&self) -> Result<(), ToolkitError> {
        let mut s = self.state()?;
        let p = s.parameters.clone();
        s.saved.push(p);
        Ok(())
    }

    pub fn restore(&self) -> Result<(), ToolkitError> {
        let mut s = self.state()?;
        s.parameters = s.saved.pop().ok_or_else(invalid_ctx)?;
        Ok(())
    }

    pub fn transform(&self) -> Result<VectorTransform, ToolkitError> { Ok(self.state()?.parameters.user_transform) }

    pub fn set_transform(&self, tf: VectorTransform) -> Result<(), ToolkitError> {
        let mut s = self.state()?;
        tf.then(self.0.base_transform)?.inverse()?;
        s.parameters.user_transform = tf;
        Ok(())
    }

    pub(crate) fn set_source_surface(&self, surface: &GdkRasterSurface, x: f64, y: f64) -> Result<(), ToolkitError> {
        let mut s = self.state()?;
        PathPoint::new(x, y)?;
        let device_to_image = self.device_transform(&s)?.inverse()?
            .then(VectorTransform::translation(-x, -y)?)?.then(surface.transform()?)?;
        s.parameters.source = RasterSource::Image { surface: surface.clone(), device_to_image };
        Ok(())
    }

    fn append_path(&self, path: &PathSnapshot) -> Result<(), ToolkitError> {
        let mut s = self.state()?;
        let tf = path.transformed(self.device_transform(&s)?)?;
        let mut combined = s.path.clone();
        combined.extend_from_slice(tf.commands());
        s.path = PathSnapshot::from_commands(combined)?.commands().to_vec();
        Ok(())
    }

    pub fn device_path(&self) -> Result<PathSnapshot, ToolkitError> {
        Ok(PathSnapshot::from_commands(self.state()?.path.clone())?)
    }

    pub fn rectangle(&self, r: GdkRectangle) -> Result<(), ToolkitError> {
        self.append_boxes([[r.x, r.y, r.width, r.height].map(f64::from)])
    }

    pub fn region(&self, region: &GdkWindowRegion) -> Result<(), ToolkitError> {
        self.append_boxes(region.rectangles().iter().map(|r| [r.x() as f64, r.y() as f64, r.width().into(), r.height().into()]))
    }

    fn append_boxes(&self, boxes: impl IntoIterator<Item = [f64; 4]>) -> Result<(), ToolkitError> {
        let mut cmds = Vec::new();
        for [x, y, w, h] in boxes {
            let (r, b) = (x + w, y + h);
            cmds.extend([
                PathCommand::Move(PathPoint::new(x, y)?), PathCommand::Line(PathPoint::new(r, y)?),
                PathCommand::Line(PathPoint::new(r, b)?), PathCommand::Line(PathPoint::new(x, b)?), PathCommand::Close,
            ]);
        }
        self.append_path(&PathSnapshot::from_commands(cmds)?)
    }

    pub fn fill(&self) -> Result<usize, ToolkitError> { self.render(true, false) }
    pub fn paint(&self) -> Result<usize, ToolkitError> { self.render(false, true) }

    fn render(&self, use_path: bool, preserve: bool) -> Result<usize, ToolkitError> {
        let mut s = self.state()?;
        let path = use_path.then(|| PathSnapshot::from_commands(s.path.clone())).transpose()?;
        let flat = path.as_ref().map(|p| p.flatten(FlattenOptions::default())).transpose()?;
        let src = PreparedSource::new(&s.parameters.source)?;
        let mut clip = s.parameters.clip.clone();
        if let Some(p) = &path {
            clip = match p.control_bounds() {
                None => GdkWindowRegion::default(),
                Some(b) => {
                    let (lo, hi) = (b.minimum(), b.maximum());
                    clip.intersection(covering_rect(lo.x(), lo.y(), hi.x(), hi.y())?)
                }
            };
        }
        let (rule, content) = (s.parameters.fill_rule, self.content());
        let count = self.with_target(&clip, |target, auth| {
            let c = clip.intersection_region(auth).intersection(target.dimensions().bounds());
            rasterize(target, &c, flat.as_ref(), rule, &src, content)
        })?;
        if use_path && !preserve { s.path.clear(); }
        Ok(count)
    }

    fn with_target<T>(&self, touched: &GdkWindowRegion, op: impl FnOnce(&mut CpuSurface, &GdkWindowRegion) -> Result<T, ToolkitError>) -> Result<T, ToolkitError> {
        self.ensure_valid()?;
        match &self.0.target {
            RasterTarget::Direct(d) => d.with_surface(touched, |px| {
                let a = GdkWindowRegion::new([px.dimensions().bounds()]);
                op(px, &a)
            }),
            RasterTarget::Image(s) => {
                let mut px = s.0.pixels.borrow_mut();
                let a = GdkWindowRegion::new([px.dimensions().bounds()]);
                op(&mut px, &a)
            }
            RasterTarget::Frame(f) => f.upgrade().ok_or_else(invalid_ctx)?.with_raster_surface(op),
        }
    }

    pub fn draw_widget(&self, widget: &crate::widget::WidgetState) -> Result<bool, ToolkitError> {
        let params = self.state()?.parameters.clone();
        let tf = params.user_transform.then(self.0.base_transform)?;
        let (scale, profile, frame) = match &self.0.target {
            RasterTarget::Image(s) => (s.device_scale(), s.profile(), None),
            RasterTarget::Direct(d) => { let w = d.window().ok_or_else(invalid_ctx)?; (w.get_scale_factor(), w.raster_profile(), None) }
            RasterTarget::Frame(f) => { let l = f.upgrade().ok_or_else(invalid_ctx)?; (l.get_window().get_scale_factor(), RgbProfile::Srgb, Some(f.clone())) }
        };
        let (copy, clip) = self.with_target(&GdkWindowRegion::default(), |t, a| {
            Ok((t.clone(), params.clip.intersection_region(a).intersection(t.dimensions().bounds())))
        })?;
        let Some(first) = clip.rectangles().first() else { return Ok(false); };
        let (mut l, mut t, mut r, mut b) = (first.x(), first.y(), first.right(), first.bottom());
        for rect in clip.rectangles() {
            (l, t, r, b) = (l.min(rect.x()), t.min(rect.y()), r.max(rect.right()), b.max(rect.bottom()));
        }
        let bounds = covering_rect(l as f64, t as f64, r as f64, b as f64)?;
        let completed = Rc::new(RefCell::new(copy));
        let marked = self.0.marked_for_widget_draw.replace(true);
        let handled = crate::widget::WidgetDrawContext::from_device_transform(completed.clone(), bounds, tf, scale, profile, frame)
            .map_err(ToolkitError::from)
            .and_then(|ctx| widget.draw_checked(&ctx.with_widget_renderer(widget))
                .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk raster: widget class: {:?}", Box::new(e)))));
        self.0.marked_for_widget_draw.set(marked);
        self.0.state.borrow_mut().parameters = params;
        let handled = handled?;
        let completed = completed.borrow();
        let content = self.content();
        self.with_target(&clip, |target, _| {
            for rect in clip.rectangles() {
                for y in rect.y()..rect.bottom() {
                    for x in rect.x()..rect.right() {
                        let p = completed.pixel(x as u32, y as u32).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: out of bounds"))?;
                        target.set_pixel(x as u32, y as u32, content_pixel(p, content))?;
                    }
                }
            }
            Ok(handled)
        })
    }

    pub fn fill_vector(&self, fill: &crate::vector_render::VectorFill) -> Result<usize, ToolkitError> {
        let mut builder = crate::vector_path::PathBuilder::new();
        for i in 0..fill.path.contours().len() {
            let pts = fill.path.contour_points(i).ok_or_else(invalid_ctx)?;
            if let Some((first, rest)) = pts.split_first() {
                builder.push(PathCommand::Move(*first))?;
                for pt in rest { builder.push(PathCommand::Line(*pt))?; }
                builder.push(PathCommand::Close)?;
            }
        }
        let path = builder.snapshot();
        let profile = match &self.0.target {
            RasterTarget::Image(s) => s.profile(),
            RasterTarget::Direct(d) => d.window().ok_or_else(invalid_ctx)?.raster_profile(),
            RasterTarget::Frame(f) => f.upgrade().ok_or_else(invalid_ctx)?.get_window().raster_profile(),
        };
        let color = fill.color.convert(profile).color;
        let [r, g, b] = color.channels();
        let saved = { let mut s = self.state()?; (std::mem::take(&mut s.path), s.parameters.clone()) };
        let res = (|| -> Result<usize, ToolkitError> {
            let ch = [r, g, b, color.alpha()];
            if ch.iter().any(|c| !c.is_finite()) {
                return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk raster: non finite"));
            }
            {
                let mut s = self.state()?;
                let [r, g, b, a] = ch.map(|c| c.clamp(0.0, 1.0));
                s.parameters.source = RasterSource::Solid(GdkRgba::new(r, g, b, a));
                s.parameters.fill_rule = fill.rule;
            }
            self.append_path(&path)?;
            self.fill()
        })();
        let mut s = self.0.state.borrow_mut();
        (s.path, s.parameters) = saved;
        res
    }
}

enum PreparedSource {
    Solid([f64; 4]),
    Image { pixels: Arc<ImagePixels>, device_to_image: VectorTransform },
}

impl PreparedSource {
    fn new(src: &RasterSource) -> Result<Self, ToolkitError> {
        Ok(match src {
            RasterSource::Solid(c) => Self::Solid([c.red * c.alpha, c.green * c.alpha, c.blue * c.alpha, c.alpha]),
            RasterSource::Image { surface, device_to_image } => Self::Image { pixels: surface.snapshot()?, device_to_image: *device_to_image },
        })
    }

    fn sample(&self, point: PathPoint) -> Result<[f64; 4], ToolkitError> {
        let (pixels, tf) = match self {
            Self::Solid(c) => return Ok(*c),
            Self::Image { pixels, device_to_image } => (pixels, device_to_image),
        };
        let pt = tf.apply(point)?;
        let (x, y) = (pt.x() - 0.5, pt.y() - 0.5);
        let (l, t) = (x.floor() as i64, y.floor() as i64);
        let (hx, vy) = (x - l as f64, y - t as f64);
        let mut out = [0.0; 4];
        for (px, wx) in [(l, 1.0 - hx), (l + 1, hx)] {
            for (py, wy) in [(t, 1.0 - vy), (t + 1, vy)] {
                let p = u32::try_from(px).ok().zip(u32::try_from(py).ok())
                    .and_then(|(x, y)| pixels.surface().pixel(x, y)).unwrap_or(RgbaPixel::TRANSPARENT);
                let w = wx * wy;
                for (i, ch) in [p.red, p.green, p.blue].into_iter().enumerate() {
                    out[i] += f64::from(premultiplied_channel(ch, p.alpha)) / 255.0 * w;
                }
                out[3] += f64::from(p.alpha) / 255.0 * w;
            }
        }
        Ok(out)
    }
}

fn rasterize(
    target: &mut CpuSurface, clip: &GdkWindowRegion, path: Option<&FlattenedPath>,
    rule: PathFillRule, source: &PreparedSource, content: GdkRasterContent,
) -> Result<usize, ToolkitError> {
    let mut count = 0;
    for rect in clip.rectangles() {
        for y in rect.y()..rect.bottom() {
            for x in rect.x()..rect.right() {
                let mut covered = 0usize;
                for [dx, dy] in SAMPLE_OFFSETS {
                    let pt = PathPoint::new(x as f64 + dx, y as f64 + dy)?;
                    let inside = path.is_none_or(|p| {
                        let ev = p.evaluate(pt, rule);
                        match rule { PathFillRule::NonZero => ev.winding != 0, PathFillRule::EvenOdd => ev.parity }
                    });
                    covered += usize::from(inside);
                }
                if covered == 0 { continue; }
                let cov = covered as f64 / 4.0;
                let col = source.sample(PathPoint::new(x as f64 + 0.5, y as f64 + 0.5)?)?.map(|c| c * cov);
                if col[3] <= 0.0 { continue; }
                let px = RgbaPixel::new(normalized_byte(col[0] / col[3]), normalized_byte(col[1] / col[3]), normalized_byte(col[2] / col[3]), normalized_byte(col[3]));
                let dst = target.pixel(x as u32, y as u32).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: out of bounds"))?;
                target.set_pixel(x as u32, y as u32, content_pixel(px.source_over(dst), content))?;
                count += 1;
            }
        }
    }
    Ok(count)
}
