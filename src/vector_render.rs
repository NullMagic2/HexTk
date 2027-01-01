//! Vector scene packing (jobs, edges, gradients, images, affine clips, tile bins) for CPU/GPU.

#![deny(unsafe_code)]

use crate::color::{ProfiledColor, RgbProfile};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{PixelDimensions, PixelRect};
use crate::surface::{MAX_SURFACE_PIXELS, RgbaPixel};
use crate::vector_path::{FlattenedPath, PathCoverageMask, PathFillRule, PathPoint, PathSubpixelOrder};
use crate::vector_transform::VectorTransform;
use std::sync::Arc;

pub(crate) const MAX_VECTOR_FILL_JOBS: usize = 1024;
pub(crate) const MAX_VECTOR_GPU_EDGES: usize = 32_768;
pub(crate) const MAX_VECTOR_GPU_COORDINATE: f64 = 65_536.0;
pub(crate) const MAX_VECTOR_GRADIENT_STOPS: usize = 4098;
pub(crate) const MAX_VECTOR_SCENE_GRADIENT_STOPS: usize = MAX_VECTOR_GRADIENT_STOPS;
pub const MAX_VECTOR_IMAGE_TEXELS: usize = 1024 * 1024;

pub(crate) const VECTOR_JOB_WORDS: usize = 22;
pub(crate) const VECTOR_EDGE_WORDS: usize = 4;
pub(crate) const VECTOR_JOB_PREFIX_WORDS: usize = MAX_VECTOR_FILL_JOBS * VECTOR_JOB_WORDS;
pub(crate) const VECTOR_SUBPIXEL_FILTER: [f64; 5] = [8.0 / 256.0, 77.0 / 256.0, 86.0 / 256.0, 77.0 / 256.0, 8.0 / 256.0];
pub(crate) const VECTOR_SUBPIXEL_CROSS_SAMPLES: [f64; 2] = [0.25, 0.75];
pub(crate) const VECTOR_CENTER_SAMPLES: [[f64; 2]; 1] = [[0.5, 0.5]];
pub(crate) const VECTOR_FOUR_SAMPLES: [[f64; 2]; 4] = [[0.25, 0.25], [0.75, 0.25], [0.25, 0.75], [0.75, 0.75]];

const TILE_SIDE: u32 = 32;

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Render, kind, msg) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VectorCoverage { #[default] Center, FourSamples }
impl VectorCoverage {
    pub(crate) const fn offsets(self) -> &'static [[f64; 2]] { match self { Self::Center => &VECTOR_CENTER_SAMPLES, Self::FourSamples => &VECTOR_FOUR_SAMPLES } }
    pub const fn samples(self) -> u32 { match self { Self::Center => 1, Self::FourSamples => 4 } }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VectorCompositing { #[default] QuantizedLayers, LinearSamples }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorClipRect { bounds: [f64; 4] }
impl VectorClipRect {
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Result<Self, ToolkitError> {
        let bounds = [x0, y0, x1, y1];
        if bounds.iter().any(|c| !c.is_finite()) || x0 > x1 || y0 > y1 { return Err(err(ErrorKind::Overflow, "vector render: invalid clip bounds")); }
        if bounds.iter().any(|c| c.abs() > MAX_VECTOR_GPU_COORDINATE) { return Err(err(ErrorKind::Overflow, "vector render: coordinate limit")); }
        Ok(Self { bounds })
    }
    pub(crate) fn from_rect(r: PixelRect) -> Result<Self, ToolkitError> { Self::new(r.x() as f64, r.y() as f64, r.right() as f64, r.bottom() as f64) }
    pub const fn bounds(self) -> [f64; 4] { self.bounds }
    pub const fn is_empty(self) -> bool { self.bounds[0] == self.bounds[2] || self.bounds[1] == self.bounds[3] }
    pub fn intersection(self, o: Self) -> Self {
        let (x0, y0) = (self.bounds[0].max(o.bounds[0]), self.bounds[1].max(o.bounds[1]));
        Self { bounds: [x0, y0, self.bounds[2].min(o.bounds[2]).max(x0), self.bounds[3].min(o.bounds[3]).max(y0)] }
    }
    pub fn contains(self, x: f64, y: f64) -> bool { x >= self.bounds[0] && y >= self.bounds[1] && x < self.bounds[2] && y < self.bounds[3] }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VectorAffineClip { rectangle: VectorClipRect, transform: VectorTransform, inverse: VectorTransform }
impl VectorAffineClip {
    pub fn new(rectangle: VectorClipRect, transform: VectorTransform) -> Result<Self, ToolkitError> {
        Ok(Self { rectangle, transform, inverse: transform.inverse()? })
    }
    fn axis_rectangle(self) -> Option<VectorClipRect> { self.transform.apply_clip(self.rectangle).ok() }
}

#[derive(Clone, Debug)]
pub struct VectorFill { pub path: Arc<FlattenedPath>, pub color: ProfiledColor, pub rule: PathFillRule }
impl VectorFill {
    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> {
        if tf == VectorTransform::IDENTITY { return Ok(self.clone()); }
        Ok(Self { path: Arc::new(self.path.transformed(tf)?), color: self.color, rule: self.rule })
    }
    pub fn with_clip(self, clip: VectorClipRect) -> VectorClippedFill { VectorClippedFill { fill: self, clip: Some(clip) } }
    pub(crate) fn unclipped(self) -> VectorClippedFill { VectorClippedFill { fill: self, clip: None } }
    pub(crate) fn from_stroke(stroke: crate::vector_stroke::StrokeGeometry, color: ProfiledColor) -> Self {
        Self { path: Arc::new(stroke.into_flattened()), color, rule: PathFillRule::NonZero }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorGradientStop { pub offset: f64, pub color: ProfiledColor }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VectorGradientSpread { Pad, Repeat, Reflect }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum VectorGradientInterpolation { #[default] LinearLight, EncodedSrgb }

fn grad_tf_err(e: ToolkitError) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Render, ErrorKind::Io, format!("vector transform: preparation: {:?}", ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, format!("vector render: gradient: {e:?}"))))
}

fn transform_rows<const N: usize>(origin: [f64; 2], rows: [[f64; 2]; N], tf: VectorTransform) -> Result<([f64; 2], [[f64; 2]; N]), ToolkitError> {
    let [xx, xy, yx, yy, _, _] = tf.inverse()?.coefficients();
    let pt = tf.apply(PathPoint::new(origin[0], origin[1]).map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Io, format!("vector transform: path: {e:?}")))?)?;
    Ok(([pt.x(), pt.y()], rows.map(|r| [r[0] * xx + r[1] * yx, r[0] * xy + r[1] * yy])))
}

#[derive(Clone, Debug)]
pub struct VectorLinearGradient {
    origin: [f64; 2], axis: [f64; 2], spread: VectorGradientSpread,
    stops: Arc<[VectorGradientStop]>, interpolation: VectorGradientInterpolation,
}

impl VectorLinearGradient {
    pub fn new(start: PathPoint, end: PathPoint, spread: VectorGradientSpread, stops: Vec<VectorGradientStop>) -> Result<Self, ToolkitError> {
        validate_stops(&stops)?;
        let (origin, dir) = ([start.x(), start.y()], [end.x() - start.x(), end.y() - start.y()]);
        let l2 = dir[0] * dir[0] + dir[1] * dir[1];
        if !l2.is_finite() || l2 == 0.0 || [start.x(), start.y(), end.x(), end.y()].iter().any(|v| v.abs() > MAX_VECTOR_GPU_COORDINATE) {
            return Err(err(ErrorKind::InvalidArgument, "vector gradient: invalid line"));
        }
        let axis = dir.map(|v| v / l2);
        validate_axis(origin, axis)?;
        Ok(Self { origin, axis, spread, stops: stops.into(), interpolation: VectorGradientInterpolation::LinearLight })
    }
    pub fn stops(&self) -> &[VectorGradientStop] { &self.stops }
    pub(crate) fn with_interpolation(mut self, i: VectorGradientInterpolation) -> Result<Self, ToolkitError> {
        validate_interp(&self.stops, i)?; self.interpolation = i; Ok(self)
    }
    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> {
        let (origin, [axis]) = transform_rows(self.origin, [self.axis], tf)?;
        validate_axis(origin, axis).map_err(grad_tf_err)?;
        Ok(Self { origin, axis, ..self.clone() })
    }
}

#[derive(Clone, Debug)]
pub struct VectorRadialGradient {
    origin: [f64; 2], axes: [[f64; 2]; 2], spread: VectorGradientSpread,
    stops: Arc<[VectorGradientStop]>, circles: Option<[f64; 4]>, interpolation: VectorGradientInterpolation,
}

impl VectorRadialGradient {
    pub fn new(center: PathPoint, radius: f64, spread: VectorGradientSpread, stops: Vec<VectorGradientStop>) -> Result<Self, ToolkitError> {
        validate_stops(&stops)?;
        if !radius.is_finite() || radius <= 0.0 || radius > MAX_VECTOR_GPU_COORDINATE { return Err(err(ErrorKind::InvalidArgument, "vector gradient: invalid radial")); }
        let (origin, inv) = ([center.x(), center.y()], radius.recip());
        let axes = [[inv, 0.0], [0.0, inv]];
        validate_radial(origin, axes)?;
        Ok(Self { origin, axes, spread, stops: stops.into(), circles: None, interpolation: VectorGradientInterpolation::LinearLight })
    }

    pub(crate) fn new_two_circle(start: PathPoint, r0: f64, end: PathPoint, r1: f64, spread: VectorGradientSpread, stops: Vec<VectorGradientStop>) -> Result<Self, ToolkitError> {
        validate_stops(&stops)?;
        if [r0, r1].iter().any(|r| !r.is_finite() || *r < 0.0 || *r > MAX_VECTOR_GPU_COORDINATE)
            || [end.x(), end.y()].iter().any(|v| v.abs() > MAX_VECTOR_GPU_COORDINATE)
        {
            return Err(err(ErrorKind::InvalidArgument, "vector gradient: invalid radial"));
        }
        let (origin, d) = ([start.x(), start.y()], [end.x() - start.x(), end.y() - start.y()]);
        let sc = d[0].abs().max(d[1].abs()).max(r0).max(r1);
        let sc = if sc == 0.0 { 1.0 } else { sc };
        let axes = [[sc.recip(), 0.0], [0.0, sc.recip()]];
        validate_radial(origin, axes)?;
        Ok(Self { origin, axes, spread, stops: stops.into(), circles: Some([d[0] / sc, d[1] / sc, r0 / sc, (r1 - r0) / sc]), interpolation: VectorGradientInterpolation::LinearLight })
    }
    pub fn stops(&self) -> &[VectorGradientStop] { &self.stops }
    pub(crate) fn with_interpolation(mut self, i: VectorGradientInterpolation) -> Result<Self, ToolkitError> {
        validate_interp(&self.stops, i)?; self.interpolation = i; Ok(self)
    }
    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> {
        let (origin, axes) = transform_rows(self.origin, self.axes, tf)?;
        validate_radial(origin, axes).map_err(grad_tf_err)?;
        Ok(Self { origin, axes, ..self.clone() })
    }
}

fn validate_stops(stops: &[VectorGradientStop]) -> Result<(), ToolkitError> {
    if stops.len() < 2 || stops.len() > MAX_VECTOR_GRADIENT_STOPS { return Err(err(ErrorKind::Overflow, "vector gradient: stop limit")); }
    if stops[0].offset != 0.0 || stops[stops.len() - 1].offset != 1.0
        || stops.iter().any(|s| !s.offset.is_finite() || !(0.0..=1.0).contains(&s.offset))
        || stops.windows(2).any(|w| w[0].offset > w[1].offset || (w[0].offset < w[1].offset && (w[1].offset as f32 - w[0].offset as f32) < f32::MIN_POSITIVE))
    {
        return Err(err(ErrorKind::InvalidArgument, "vector gradient: invalid stops"));
    }
    Ok(())
}

fn validate_interp(stops: &[VectorGradientStop], i: VectorGradientInterpolation) -> Result<(), ToolkitError> {
    if i == VectorGradientInterpolation::EncodedSrgb && stops.iter().any(|s| s.color.profile() != RgbProfile::Srgb) {
        return Err(err(ErrorKind::Io, "vector gradient: interpolation profile"));
    }
    Ok(())
}

fn validate_axis(origin: [f64; 2], axis: [f64; 2]) -> Result<(), ToolkitError> {
    if origin.iter().any(|v| !v.is_finite() || v.abs() > MAX_VECTOR_GPU_COORDINATE)
        || axis.iter().any(|v| !v.is_finite() || v.abs() > MAX_VECTOR_GPU_COORDINATE || (*v != 0.0 && (*v as f32).abs() < f32::MIN_POSITIVE))
        || axis == [0.0; 2]
    {
        return Err(err(ErrorKind::InvalidArgument, "vector gradient: invalid line"));
    }
    Ok(())
}

fn validate_radial(origin: [f64; 2], axes: [[f64; 2]; 2]) -> Result<(), ToolkitError> {
    let bad = || err(ErrorKind::InvalidArgument, "vector gradient: invalid radial");
    for a in axes { validate_axis(origin, a).map_err(|_| bad())?; }
    let d = axes[0][0] * axes[1][1] - axes[0][1] * axes[1][0];
    let p = axes.map(|r| r.map(|v| v as f32));
    let pd = p[0][0] * p[1][1] - p[0][1] * p[1][0];
    if !d.is_finite() || d == 0.0 || !pd.is_finite() || pd.abs() < f32::MIN_POSITIVE { return Err(bad()); }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VectorImageExtend { #[default] Pad, Transparent, Repeat, Reflect }
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VectorImageFilter { Nearest, #[default] Bilinear }
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VectorImageInterpolation { #[default] LinearLight, EncodedSource }

#[derive(Clone, Debug)]
pub struct VectorImagePaint {
    pixels: Arc<crate::image::ImagePixels>, crop: PixelRect, inverse: VectorTransform,
    extend: VectorImageExtend, filter: VectorImageFilter, interpolation: VectorImageInterpolation,
}

impl VectorImagePaint {
    pub fn new(
        pixels: Arc<crate::image::ImagePixels>, crop: PixelRect, image_to_path: VectorTransform,
        extend: VectorImageExtend, filter: VectorImageFilter, interpolation: VectorImageInterpolation,
    ) -> Result<Self, ToolkitError> {
        let d = pixels.dimensions();
        if crop.is_empty() || crop.x() < 0 || crop.y() < 0 || crop.right() > i64::from(d.width()) || crop.bottom() > i64::from(d.height()) {
            return Err(err(ErrorKind::InvalidArgument, "vector image: invalid crop"));
        }
        let inverse = image_to_path.inverse().map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, format!("vector image: transform: {e:?}")))?;
        Ok(Self { pixels, crop, inverse, extend, filter, interpolation })
    }
    pub fn pixels(&self) -> &Arc<crate::image::ImagePixels> { &self.pixels }
    pub const fn crop(&self) -> PixelRect { self.crop }
    pub const fn extend(&self) -> VectorImageExtend { self.extend }
    pub const fn filter(&self) -> VectorImageFilter { self.filter }
    pub(crate) fn is_pixel_copy_at(&self, x: f64, y: f64) -> bool {
        self.filter == VectorImageFilter::Nearest && self.crop == self.pixels.dimensions().bounds()
            && self.inverse.coefficients() == [1., 0., 0., 1., -x, -y]
    }
    pub const fn interpolation(&self) -> VectorImageInterpolation { self.interpolation }
    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> { Ok(Self { inverse: tf.inverse()?.then(self.inverse)?, ..self.clone() }) }
}

#[derive(Clone, Debug)]
pub enum VectorPaint { Solid(ProfiledColor), Image(VectorImagePaint), LinearGradient(VectorLinearGradient), RadialGradient(VectorRadialGradient) }

#[derive(Clone, Debug)]
pub struct VectorPaintFill { pub path: Arc<FlattenedPath>, pub paint: VectorPaint, pub rule: PathFillRule }
impl From<VectorFill> for VectorPaintFill {
    fn from(f: VectorFill) -> Self { Self { path: f.path, paint: VectorPaint::Solid(f.color), rule: f.rule } }
}
impl VectorPaintFill {
    pub fn with_clip(self, clip: VectorClipRect) -> VectorClippedPaintFill { VectorClippedPaintFill { fill: self, clip: Some(clip) } }
    pub(crate) fn unclipped(self) -> VectorClippedPaintFill { VectorClippedPaintFill { fill: self, clip: None } }
    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> {
        let paint = match &self.paint {
            VectorPaint::Solid(c) => VectorPaint::Solid(*c),
            VectorPaint::Image(im) => VectorPaint::Image(im.transformed(tf)?),
            VectorPaint::LinearGradient(g) => VectorPaint::LinearGradient(g.transformed(tf)?),
            VectorPaint::RadialGradient(g) => VectorPaint::RadialGradient(g.transformed(tf)?),
        };
        Ok(Self { path: Arc::new(self.path.transformed(tf)?), paint, rule: self.rule })
    }
}

#[derive(Clone, Debug)]
pub struct VectorClippedPaintFill { pub fill: VectorPaintFill, pub clip: Option<VectorClipRect> }
impl From<VectorClippedFill> for VectorClippedPaintFill {
    fn from(f: VectorClippedFill) -> Self { Self { fill: f.fill.into(), clip: f.clip } }
}
impl VectorClippedPaintFill {
    pub(crate) fn transformed_affine(&self, tf: VectorTransform) -> Result<VectorTransformedPaintFill, ToolkitError> {
        Ok(VectorTransformedPaintFill { fill: self.fill.transformed(tf)?, clip: self.clip.map(|c| VectorAffineClip::new(c, tf)).transpose()? })
    }
    pub fn with_clip(mut self, clip: VectorClipRect) -> Self { self.clip = Some(self.clip.map_or(clip, |p| p.intersection(clip))); self }
    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> {
        Ok(Self { fill: self.fill.transformed(tf)?, clip: self.clip.map(|c| tf.apply_clip(c)).transpose()? })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct VectorTransformedPaintFill { pub fill: VectorPaintFill, pub clip: Option<VectorAffineClip> }

#[derive(Clone, Debug)]
pub struct VectorClippedFill { pub fill: VectorFill, pub clip: Option<VectorClipRect> }
impl VectorClippedFill {
    pub fn with_clip(mut self, clip: VectorClipRect) -> Self { self.clip = Some(self.clip.map_or(clip, |p| p.intersection(clip))); self }
    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> {
        Ok(Self { fill: self.fill.transformed(tf)?, clip: self.clip.map(|c| tf.apply_clip(c)).transpose()? })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VectorScene {
    dimensions: PixelDimensions, background: RgbaPixel, output_profile: RgbProfile,
    coverage: VectorCoverage, compositing: VectorCompositing, jobs: usize, edges: usize, words: Arc<Vec<u32>>,
}

impl VectorScene {
    pub fn prepare(d: PixelDimensions, bg: RgbaPixel, out: RgbProfile, cov: VectorCoverage, fills: &[VectorFill]) -> Result<Self, ToolkitError> {
        Self::prepare_entries(d, bg, out, cov, fills.iter().map(|f| Entry { path: &f.path, rule: f.rule, clip: None, affine: None, paint: PaintRef::Solid(f.color) }))
    }
    pub fn prepare_paints(d: PixelDimensions, bg: RgbaPixel, out: RgbProfile, cov: VectorCoverage, fills: &[VectorPaintFill]) -> Result<Self, ToolkitError> {
        Self::prepare_entries(d, bg, out, cov, fills.iter().map(|f| Entry { path: &f.path, rule: f.rule, clip: None, affine: None, paint: PaintRef::from(&f.paint) }))
    }
    pub(crate) fn prepare_clipped_paints(d: PixelDimensions, bg: RgbaPixel, out: RgbProfile, cov: VectorCoverage, fills: &[VectorClippedPaintFill]) -> Result<Self, ToolkitError> {
        Self::prepare_entries(d, bg, out, cov, fills.iter().map(|f| Entry { path: &f.fill.path, rule: f.fill.rule, clip: f.clip, affine: None, paint: PaintRef::from(&f.fill.paint) }))
    }
    pub(crate) fn prepare_transformed_paints(d: PixelDimensions, bg: RgbaPixel, out: RgbProfile, cov: VectorCoverage, fills: &[VectorTransformedPaintFill]) -> Result<Self, ToolkitError> {
        Self::prepare_entries(d, bg, out, cov, fills.iter().map(|f| {
            let axis = f.clip.and_then(VectorAffineClip::axis_rectangle);
            Entry { path: &f.fill.path, rule: f.fill.rule, clip: axis, affine: f.clip.filter(|_| axis.is_none()), paint: PaintRef::from(&f.fill.paint) }
        }))
    }

    fn prepare_entries<'a>(dims: PixelDimensions, background: RgbaPixel, out_prof: RgbProfile, cov: VectorCoverage, fills: impl Iterator<Item = Entry<'a>>) -> Result<Self, ToolkitError> {
        if dims.pixel_count() > MAX_SURFACE_PIXELS { return Err(err(ErrorKind::Overflow, "vector render: pixel limit")); }
        let mut fills: Vec<Entry<'_>> = fills.collect();
        if fills.len() > MAX_VECTOR_FILL_JOBS { return Err(err(ErrorKind::Overflow, "vector render: job limit")); }
        let (mut glyphs, mut texels) = (Vec::new(), 0usize);
        for (i, f) in fills.iter().enumerate() {
            if let PaintRef::Solid(color) = f.paint && let Some((rect, mask)) = crate::text_renderer::glyph(f.path, [1.0, 1.0, 0.0, 0.0]) {
                texels += mask.coverage.len();
                if texels > MAX_VECTOR_IMAGE_TEXELS { return Err(err(ErrorKind::Overflow, "vector render: image texel limit")); }
                let img = glyph_image(rect, color, &mask.coverage)?;
                let quad = crate::widget_paint::rectangle_fill(rect, color, Default::default()).map_err(|_| err(ErrorKind::Overflow, "vector render: coordinate limit"))?;
                glyphs.push((i, quad.path, img));
            }
        }
        for (i, p, im) in &glyphs { fills[*i].path = p; fills[*i].paint = PaintRef::Image(im); }
        let edges: usize = fills.iter().map(|f| f.path.fill_edge_count()).sum();
        if edges > MAX_VECTOR_GPU_EDGES { return Err(err(ErrorKind::Overflow, "vector render: edge limit")); }
        let stops_sum: usize = fills.iter().map(|f| match f.paint { PaintRef::Grad(g) => g.stops.len(), _ => 0 }).sum();
        let tex_sum: usize = fills.iter().map(|f| match f.paint { PaintRef::Image(im) => im.crop.width() as usize * im.crop.height() as usize, _ => 0 }).sum();
        if stops_sum > MAX_VECTOR_SCENE_GRADIENT_STOPS { return Err(err(ErrorKind::Overflow, "vector render: gradient stop limit")); }
        if tex_sum > MAX_VECTOR_IMAGE_TEXELS { return Err(err(ErrorKind::Overflow, "vector render: image texel limit")); }
        let out_p3 = u32::from(out_prof == RgbProfile::DisplayP3);
        let (mut words, mut pdata, mut first_edge) = (vec![0u32; VECTOR_JOB_PREFIX_WORDS], Vec::new(), 0usize);
        for (idx, f) in fills.iter().enumerate() {
            let fp = pdata.len() as u32;
            let (pflags, pwords, alpha) = match f.paint {
                PaintRef::Solid(c) => { let (lin, a) = prep_color(c, out_prof, cov)?; (0, lin.map(f32::to_bits), a) }
                PaintRef::Image(im) => (32, [fp, im.crop.width() * im.crop.height(), out_p3], prep_image(im, dims, out_prof, cov, &mut pdata)?),
                PaintRef::Grad(g) => { let (fl, a) = prep_gradient(g, dims, out_prof, cov, &mut pdata)?; (fl, [fp, g.stops.len() as u32, out_p3], a) }
            };
            let mut bounds: Option<[f32; 4]> = None;
            for e in f.path.fill_edges() {
                let o = [e.start.x(), e.start.y(), e.end.x(), e.end.y()];
                if o.iter().any(|c| c.abs() > MAX_VECTOR_GPU_COORDINATE) { return Err(err(ErrorKind::Overflow, "vector render: coordinate limit")); }
                let p = o.map(|c| c as f32);
                for [x, y] in [[p[0], p[1]], [p[2], p[3]]] {
                    bounds = Some(bounds.map_or([x, y, x, y], |[x0, y0, x1, y1]| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]));
                }
                words.extend(p.map(f32::to_bits));
            }
            let cflags = match f.path.coverage_mask() {
                PathCoverageMask::Area => 0,
                PathCoverageMask::Center => 64,
                PathCoverageMask::Subpixel(ord) => {
                    let (code, horiz) = match ord { PathSubpixelOrder::Rgb => (1u32, true), PathSubpixelOrder::Bgr => (2, true), PathSubpixelOrder::Vrgb => (3, false), PathSubpixelOrder::Vbgr => (4, false) };
                    let ax = usize::from(!horiz);
                    if let Some(b) = bounds.as_mut() { b[ax] -= 2.0; b[ax + 2] += 2.0; }
                    code << 7
                }
            };
            let mut cpol = f.clip.map_or(0, |c| clip_policy(c, &mut bounds));
            let mut aw = [0u32; 10];
            if let Some(c) = f.affine {
                aw = prep_affine_clip(c, dims)?;
                cpol |= 8;
                let pk = |k: usize| f32::from_bits(aw[6 + k]);
                if c.rectangle.is_empty() || pk(0) >= pk(2) || pk(1) >= pk(3) { cpol |= 4; }
            }
            let b = bounds.unwrap_or([0.0; 4]);
            let ec = f.path.fill_edge_count();
            let base = idx * VECTOR_JOB_WORDS;
            words[base..base + 12].copy_from_slice(&[
                b[0].to_bits(), b[1].to_bits(), b[2].to_bits(), b[3].to_bits(), first_edge as u32, ec as u32,
                u32::from(f.rule == PathFillRule::EvenOdd) | pflags | cflags, pwords[0], pwords[1], pwords[2], alpha.to_bits(), cpol,
            ]);
            words[base + 12..base + 22].copy_from_slice(&aw);
            first_edge += ec;
        }
        let bins = prepare_bins(dims, fills.len(), &words);
        words.extend(bins);
        let pbase = words.len() as u32;
        for i in 0..fills.len() {
            let base = i * VECTOR_JOB_WORDS;
            if words[base + 6] & (2 | 32) != 0 { words[base + 7] += pbase; }
        }
        words.extend(pdata);
        Ok(Self { dimensions: dims, background, output_profile: out_prof, coverage: cov, compositing: VectorCompositing::QuantizedLayers, jobs: fills.len(), edges, words: Arc::new(words) })
    }

    pub const fn dimensions(&self) -> PixelDimensions { self.dimensions }
    pub const fn background(&self) -> RgbaPixel { self.background }
    pub const fn output_profile(&self) -> RgbProfile { self.output_profile }
    pub const fn coverage(&self) -> VectorCoverage { self.coverage }
    pub const fn jobs(&self) -> usize { self.jobs }
    pub const fn edges(&self) -> usize { self.edges }
    pub(crate) fn storage_bytes(&self) -> usize { self.words.len() * 4 }
    fn bin_footer(&self) -> usize { VECTOR_JOB_PREFIX_WORDS + self.edges * VECTOR_EDGE_WORDS }
    pub fn with_compositing(mut self, c: VectorCompositing) -> Self {
        let f = self.bin_footer();
        let m = &mut Arc::make_mut(&mut self.words)[f];
        *m = (*m & !2) | if c == VectorCompositing::LinearSamples { 2 } else { 0 };
        self.compositing = c;
        self
    }
    pub const fn compositing(&self) -> VectorCompositing { self.compositing }
    pub(crate) fn words_arc(&self) -> Arc<Vec<u32>> { self.words.clone() }
    pub(crate) fn tile_jobs(&self, x: u32, y: u32) -> Option<&[u32]> {
        let f = self.bin_footer();
        if self.words[f] & 1 == 0 { return None; }
        let cols = self.words[f + 1] as usize;
        let rec = f + 4 + ((y / TILE_SIDE) as usize * cols + (x / TILE_SIDE) as usize) * 2;
        let (s, c) = (self.words[rec] as usize, self.words[rec + 1] as usize);
        Some(&self.words[s..s + c])
    }
}

#[derive(Clone, Copy)]
enum PaintRef<'a> { Solid(ProfiledColor), Image(&'a VectorImagePaint), Grad(GradRef<'a>) }
#[derive(Clone, Copy)]
struct GradRef<'a> { origin: [f64; 2], axis: [f64; 2], axis2: Option<[f64; 2]>, spread: VectorGradientSpread, stops: &'a [VectorGradientStop], circles: Option<[f64; 4]>, interp: VectorGradientInterpolation }
impl<'a> From<&'a VectorPaint> for PaintRef<'a> {
    fn from(p: &'a VectorPaint) -> Self {
        match p {
            VectorPaint::Solid(c) => Self::Solid(*c),
            VectorPaint::Image(im) => Self::Image(im),
            VectorPaint::LinearGradient(g) => Self::Grad(GradRef { origin: g.origin, axis: g.axis, axis2: None, spread: g.spread, stops: &g.stops, circles: None, interp: g.interpolation }),
            VectorPaint::RadialGradient(g) => Self::Grad(GradRef { origin: g.origin, axis: g.axes[0], axis2: Some(g.axes[1]), spread: g.spread, stops: &g.stops, circles: g.circles, interp: g.interpolation }),
        }
    }
}
#[derive(Clone, Copy)]
struct Entry<'a> { path: &'a FlattenedPath, paint: PaintRef<'a>, rule: PathFillRule, clip: Option<VectorClipRect>, affine: Option<VectorAffineClip> }

fn clip_policy(clip: VectorClipRect, bounds: &mut Option<[f32; 4]>) -> u32 {
    let pk = clip.bounds().map(|c| c as f32);
    let Some(b) = bounds.as_mut().filter(|_| pk[0] < pk[2] && pk[1] < pk[3]) else { return 4; };
    let mut pol = u32::from(pk[2] <= b[2]) | (u32::from(pk[3] <= b[3]) << 1);
    *b = [b[0].max(pk[0]), b[1].max(pk[1]), b[2].min(pk[2]), b[3].min(pk[3])];
    if b[0] > b[2] || b[1] > b[3] || (b[0] == b[2] && pol & 1 != 0) || (b[1] == b[3] && pol & 2 != 0) { pol |= 4; }
    pol
}

fn prep_gradient(g: GradRef<'_>, dims: PixelDimensions, out: RgbProfile, cov: VectorCoverage, data: &mut Vec<u32>) -> Result<(u32, f32), ToolkitError> {
    let enc = g.interp == VectorGradientInterpolation::EncodedSrgb;
    let flags = 2 | if enc { 16 } else { 0 } | if g.axis2.is_some() { 4 } else { 0 } | if g.circles.is_some() { 8 } else { 0 };
    let (origin, axis) = (g.origin.map(|v| v as f32), g.axis.map(|v| v as f32));
    let pbound = |r: [f32; 2]| (f64::from(dims.width()) + f64::from(origin[0].abs())) * f64::from(r[0].abs()) + (f64::from(dims.height()) + f64::from(origin[1].abs())) * f64::from(r[1].abs());
    let a2 = g.axis2.map(|r| r.map(|v| v as f32));
    let maxp = a2.map_or(pbound(axis), |r| pbound(axis).hypot(pbound(r)));
    let ge = |inner: ToolkitError| ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, format!("vector render: gradient: {inner:?}"));
    if !maxp.is_finite() || maxp > MAX_VECTOR_GPU_COORDINATE { return Err(ge(err(ErrorKind::Overflow, "vector gradient: projection limit"))); }
    data.extend(origin.into_iter().chain(axis).map(f32::to_bits));
    data.push(match g.spread { VectorGradientSpread::Pad => 0, VectorGradientSpread::Repeat => 1, VectorGradientSpread::Reflect => 2 });
    if let Some(r) = a2 { data.extend(r.map(f32::to_bits)); }
    if let Some(cs) = g.circles {
        let pk = cs.map(|v| v as f32);
        if cs.into_iter().zip(pk).any(|(v, r)| !r.is_finite() || (v != 0.0 && r.abs() < f32::MIN_POSITIVE)) {
            return Err(ge(err(ErrorKind::InvalidArgument, "vector gradient: invalid radial")));
        }
        if g.spread != VectorGradientSpread::Pad {
            let [dx, dy, rad, dr] = pk.map(f64::from);
            let sd = dx * dx + dy * dy;
            let a = sd - dr * dr;
            let m = (sd + dr * dr) * f64::from(f32::EPSILON) * 16.0;
            let min_a = a.abs() - m;
            let b = maxp * sd.sqrt() + (rad * dr).abs();
            let c = maxp * maxp + rad * rad;
            let mp = (b + (b * b + (a.abs() + m) * c).sqrt()) / min_a;
            if min_a <= 0.0 || !mp.is_finite() || mp > MAX_VECTOR_GPU_COORDINATE {
                return Err(ge(err(ErrorKind::Overflow, "vector gradient: projection limit")));
            }
        }
        data.extend(pk.map(f32::to_bits));
    }
    let mut max_a = 0.0f32;
    for s in g.stops {
        let (lin, a) = prep_color(s.color, out, cov)?;
        max_a = max_a.max(a);
        data.push((s.offset as f32).to_bits());
        let comp = if enc { s.color.channels().map(|v| v as f32) } else { lin.map(|v| v * a) };
        data.extend(comp.map(f32::to_bits));
        data.push(a.to_bits());
    }
    Ok((flags, max_a))
}

fn prep_affine_clip(clip: VectorAffineClip, dims: PixelDimensions) -> Result<[u32; 10], ToolkitError> {
    let mut w = [0u32; 10];
    for (i, v) in clip.inverse.coefficients().into_iter().chain(clip.rectangle.bounds()).enumerate() {
        let r = v as f32;
        if !r.is_finite() || (i < 6 && v != 0.0 && (r == 0.0 || r.is_subnormal())) { return Err(err(ErrorKind::Overflow, "vector render: coordinate limit")); }
        w[i] = r.to_bits();
    }
    let v = w.map(|x| f64::from(f32::from_bits(x)));
    let det = v[0] * v[3] - v[1] * v[2];
    if det == 0.0 || !det.is_finite() { return Err(err(ErrorKind::Overflow, "vector render: invalid clip bounds")); }
    if !proj_fits(v, dims, f32::MAX as f64 / 4.0) { return Err(err(ErrorKind::Overflow, "vector render: coordinate limit")); }
    Ok(w)
}

fn proj_fits(m: [f64; 10], d: PixelDimensions, lim: f64) -> bool {
    [(m[0], m[1], m[4]), (m[2], m[3], m[5])].into_iter().all(|(a, b, t)| {
        let bnd = a.abs() * f64::from(d.width()) + b.abs() * f64::from(d.height()) + t.abs();
        bnd.is_finite() && bnd <= lim
    })
}

fn glyph_image(rect: PixelRect, color: ProfiledColor, cov: &[u8]) -> Result<VectorImagePaint, ToolkitError> {
    let sz = PixelDimensions::new(rect.width(), rect.height()).map_err(|_| err(ErrorKind::Overflow, "vector render: pixel limit"))?;
    let mut px = color.to_pixel();
    let pxs = cov.iter().map(|&k| { px.alpha = (f64::from(k) * color.alpha()).round() as u8; px }).collect();
    let surf = crate::surface::CpuSurface::from_pixels(sz, pxs).map_err(|_| err(ErrorKind::Overflow, "vector render: pixel limit"))?;
    let off = VectorTransform::translation(rect.x() as f64, rect.y() as f64).map_err(|_| err(ErrorKind::Overflow, "vector render: coordinate limit"))?;
    VectorImagePaint::new(Arc::new(crate::image::ImagePixels::new(surf, color.profile())), sz.bounds(), off, VectorImageExtend::Transparent, VectorImageFilter::Nearest, VectorImageInterpolation::LinearLight)
        .map_err(|_| err(ErrorKind::Unsupported, "vector render: paint unsupported"))
}

fn prep_image(im: &VectorImagePaint, dims: PixelDimensions, out: RgbProfile, cov: VectorCoverage, words: &mut Vec<u32>) -> Result<f32, ToolkitError> {
    let unsup = || err(ErrorKind::Unsupported, "vector render: paint unsupported");
    let inv = im.inverse.coefficients().map(|v| v as f32);
    if inv.iter().any(|v| !v.is_finite() || (*v != 0.0 && v.abs() < f32::MIN_POSITIVE)) { return Err(unsup()); }
    let m = inv.map(f64::from);
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det == 0.0 { return Err(unsup()); }
    let mut pad = [0.0; 10];
    pad[..6].copy_from_slice(&m);
    if !proj_fits(pad, dims, MAX_VECTOR_GPU_COORDINATE) { return Err(err(ErrorKind::Overflow, "vector render: coordinate limit")); }
    let enc = im.interpolation == VectorImageInterpolation::EncodedSource;
    words.extend(inv.map(f32::to_bits));
    words.extend([
        im.crop.width(), im.crop.height(),
        match im.extend { VectorImageExtend::Pad => 0, VectorImageExtend::Transparent => 1, VectorImageExtend::Repeat => 2, VectorImageExtend::Reflect => 3 },
        u32::from(im.filter == VectorImageFilter::Bilinear), u32::from(enc), u32::from(im.pixels.profile() == RgbProfile::DisplayP3),
    ]);
    let mut max_a = 0.0f32;
    for y in im.crop.y()..im.crop.bottom() {
        for x in im.crop.x()..im.crop.right() {
            let px = im.pixels.surface().pixel(x as u32, y as u32).ok_or_else(unsup)?;
            let col = ProfiledColor::from_pixel(px, im.pixels.profile());
            let (lin, a) = prep_color(col, out, cov)?;
            let comp = if enc { col.channels().map(|c| c as f32 * a) } else { lin.map(|c| c * a) };
            max_a = max_a.max(a);
            words.extend(comp.map(f32::to_bits));
            words.push(a.to_bits());
        }
    }
    Ok(max_a)
}

fn prep_color(c: ProfiledColor, out: RgbProfile, cov: VectorCoverage) -> Result<([f32; 3], f32), ToolkitError> {
    let lin = c.linear_in(out);
    let a = c.alpha() as f32;
    if lin.iter().any(|v| !v.is_finite() || v.abs() > 16.0) || (c.alpha() > 0.0 && a < f32::MIN_POSITIVE * cov.samples() as f32) {
        return Err(err(ErrorKind::Unsupported, "vector render: paint unsupported"));
    }
    Ok((lin.map(|v| v as f32), a))
}

fn prepare_bins(dims: PixelDimensions, jobs: usize, geom: &[u32]) -> Vec<u32> {
    let flat = vec![0; 4];
    let (cols, rows) = (dims.width().div_ceil(TILE_SIDE), dims.height().div_ceil(TILE_SIDE));
    let tiles = cols as usize * rows as usize;
    if jobs == 0 || tiles > 16_384 { return flat; }
    let ranges: Vec<Option<[u32; 4]>> = (0..jobs).map(|j| {
        let b = j * VECTOR_JOB_WORDS;
        if geom[b + 11] & 4 != 0 || geom[b + 5] == 0 || f32::from_bits(geom[b + 10]) == 0.0 { return None; }
        let span = |lo, hi, ext: u32| {
            let lim = f64::from(ext);
            (f64::from(f32::from_bits(geom[b + lo])).floor().clamp(0.0, lim) as u32, (f64::from(f32::from_bits(geom[b + hi])).floor() + 1.0).clamp(0.0, lim) as u32)
        };
        let ((x0, x1), (y0, y1)) = (span(0, 2, dims.width()), span(1, 3, dims.height()));
        (x0 < x1 && y0 < y1).then_some([x0 / TILE_SIDE, x1.div_ceil(TILE_SIDE), y0 / TILE_SIDE, y1.div_ceil(TILE_SIDE)])
    }).collect();
    let mut counts = vec![0u32; tiles];
    for &[c0, c1, r0, r1] in ranges.iter().flatten() { for r in r0..r1 { for c in c0..c1 { counts[(r * cols + c) as usize] += 1; } } }
    let refs: usize = counts.iter().map(|&c| c as usize).sum();
    if refs > 65_536 { return flat; }
    let mut tq = 0u64;
    for r in 0..rows {
        let h = TILE_SIDE.min(dims.height() - r * TILE_SIDE);
        for c in 0..cols {
            tq += u64::from(TILE_SIDE.min(dims.width() - c * TILE_SIDE)) * u64::from(h) * u64::from(counts[(r * cols + c) as usize]);
        }
    }
    if tq >= dims.pixel_count() * jobs as u64 { return flat; }
    let tbl_w = 4 + tiles * 2;
    let mut words = vec![0u32; tbl_w + refs];
    words[..4].copy_from_slice(&[1, cols, tiles as u32, refs as u32]);
    let (mut cur, mut next) = (tbl_w, vec![0usize; tiles]);
    for (t, &cnt) in counts.iter().enumerate() {
        words[4 + t * 2] = (geom.len() + cur) as u32;
        words[4 + t * 2 + 1] = cnt;
        next[t] = cur;
        cur += cnt as usize;
    }
    for (j, rng) in ranges.iter().enumerate() {
        if let Some(&[c0, c1, r0, r1]) = rng.as_ref() {
            for r in r0..r1 { for c in c0..c1 { let t = (r * cols + c) as usize; words[next[t]] = j as u32; next[t] += 1; } }
        }
    }
    words
}
