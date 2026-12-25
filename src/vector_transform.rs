//! Binary64 affine transforms and rational scale mapping for vector paths and clips.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::scaling::ScaleFactor;
use crate::vector_path::PathPoint;
use crate::vector_render::VectorClipRect;

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Render, kind, msg) }
fn ovf() -> ToolkitError { err(ErrorKind::Overflow, "vector transform: arithmetic overflow") }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorTransform { xx: f64, xy: f64, yx: f64, yy: f64, dx: f64, dy: f64 }

impl Default for VectorTransform { fn default() -> Self { Self::IDENTITY } }

impl VectorTransform {
    pub const IDENTITY: Self = Self { xx: 1.0, xy: 0.0, yx: 0.0, yy: 1.0, dx: 0.0, dy: 0.0 };

    pub fn new(xx: f64, xy: f64, yx: f64, yy: f64, dx: f64, dy: f64) -> Result<Self, ToolkitError> {
        if [xx, xy, yx, yy, dx, dy].iter().any(|v| !v.is_finite()) {
            return Err(err(ErrorKind::InvalidArgument, "vector transform: non finite"));
        }
        Ok(Self { xx, xy, yx, yy, dx, dy })
    }

    pub const fn coefficients(self) -> [f64; 6] { [self.xx, self.xy, self.yx, self.yy, self.dx, self.dy] }
    pub fn translation(dx: f64, dy: f64) -> Result<Self, ToolkitError> { Self::new(1.0, 0.0, 0.0, 1.0, dx, dy) }
    pub fn scaling(x: f64, y: f64) -> Result<Self, ToolkitError> { Self::new(x, 0.0, 0.0, y, 0.0, 0.0) }

    pub fn rotation(radians: f64) -> Result<Self, ToolkitError> {
        if !radians.is_finite() { return Err(err(ErrorKind::InvalidArgument, "vector transform: non finite")); }
        let (s, c) = radians.sin_cos();
        Self::new(c, -s, s, c, 0.0, 0.0)
    }

    pub(crate) fn from_scale(scale: ScaleFactor) -> Self {
        let r = f64::from(scale.numerator()) / f64::from(scale.denominator());
        Self { xx: r, yy: r, ..Self::IDENTITY }
    }

    pub fn then(self, n: Self) -> Result<Self, ToolkitError> {
        Self::new(
            n.xx * self.xx + n.xy * self.yx, n.xx * self.xy + n.xy * self.yy,
            n.yx * self.xx + n.yy * self.yx, n.yx * self.xy + n.yy * self.yy,
            n.xx * self.dx + n.xy * self.dy + n.dx, n.yx * self.dx + n.yy * self.dy + n.dy,
        ).map_err(|_| ovf())
    }

    pub fn inverse(self) -> Result<Self, ToolkitError> {
        let det = self.xx * self.yy - self.xy * self.yx;
        if !det.is_finite() { return Err(ovf()); }
        if det == 0.0 { return Err(err(ErrorKind::InvalidArgument, "vector transform: singular")); }
        Self::new(
            self.yy / det, -self.xy / det, -self.yx / det, self.xx / det,
            (self.xy * self.dy - self.yy * self.dx) / det, (self.yx * self.dx - self.xx * self.dy) / det,
        ).map_err(|_| ovf())
    }

    pub fn apply(self, p: PathPoint) -> Result<PathPoint, ToolkitError> {
        PathPoint::new(self.xx * p.x() + self.xy * p.y() + self.dx, self.yx * p.x() + self.yy * p.y() + self.dy)
            .map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Io, format!("vector transform: path: {e:?}")))
    }

    pub(crate) fn apply_clip(self, clip: VectorClipRect) -> Result<VectorClipRect, ToolkitError> {
        if self.xy != 0.0 || self.yx != 0.0 || self.xx < 0.0 || self.yy < 0.0 {
            return Err(err(ErrorKind::Unsupported, "vector transform: clip transform unsupported"));
        }
        let path_e = |e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Io, format!("vector transform: path: {e:?}"));
        let [x0, y0, x1, y1] = clip.bounds();
        let lo = self.apply(PathPoint::new(x0, y0).map_err(path_e)?)?;
        let hi = self.apply(PathPoint::new(x1, y1).map_err(path_e)?)?;
        VectorClipRect::new(lo.x(), lo.y(), hi.x(), hi.y())
            .map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Io, format!("vector transform: preparation: {e:?}")))
    }

    pub(crate) fn pixel_bounds(self, r: PixelRect) -> Result<PixelRect, ToolkitError> {
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let geom_e = |e| ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidGeometry, format!("vector transform: geometry: {e:?}"));
        for [x, y] in [[r.x(), r.y()], [r.right(), r.y()], [r.x(), r.bottom()], [r.right(), r.bottom()]] {
            let p = self.apply(PathPoint::new(x as f64, y as f64).map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Io, format!("vector transform: path: {e:?}")))?)?;
            (lo[0], lo[1], hi[0], hi[1]) = (lo[0].min(p.x()), lo[1].min(p.y()), hi[0].max(p.x()), hi[1].max(p.y()));
        }
        let (x, y) = (lo[0].floor() as i64, lo[1].floor() as i64);
        if r.is_empty() { return PixelRect::new(x, y, 0, 0).map_err(geom_e); }
        let w = u32::try_from(hi[0].ceil() as i64 - x).map_err(|_| ovf())?;
        let h = u32::try_from(hi[1].ceil() as i64 - y).map_err(|_| ovf())?;
        PixelRect::new(x, y, w, h).map_err(geom_e)
    }

    pub(crate) fn deviation_scale(self) -> Result<f64, ToolkitError> {
        let b = self.xx.hypot(self.xy).hypot(self.yx.hypot(self.yy));
        if !b.is_finite() { return Err(ovf()); }
        Ok(b)
    }
}
