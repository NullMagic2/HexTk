//! Stroke-to-fill geometry generator (caps, joins, dashes) with NonZero winding.

#![deny(unsafe_code)]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::vector_path::{FlattenOptions, FlattenedPath, PathBuilder, PathCommand, PathOrientation, PathPoint, exact_orientation};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub(crate) const MAX_STROKE_LENGTH: f64 = 1.0e6;
pub(crate) const MIN_STROKE_LENGTH: f64 = 1.0e-6;
pub(crate) const MIN_STROKE_ARC_TOLERANCE: f64 = 1.0e-9;

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Render, kind, msg) }
fn prec_err() -> ToolkitError { err(ErrorKind::Overflow, "stroke: precision limit") }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum StrokeCap { #[default] Butt, Round, Square }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum StrokeJoin { #[default] Miter, Round, Bevel }

#[derive(Clone, Debug)]
pub(crate) struct StrokeDash { intervals: Vec<f64>, phase: f64, cycle: f64 }

impl StrokeDash {
    pub fn new(intervals: &[f64], phase: f64) -> Result<Self, ToolkitError> {
        if !phase.is_finite() || phase.abs() > 1.0e12 { return Err(err(ErrorKind::Io, "stroke: invalid options")); }
        if intervals.iter().any(|&l| !l.is_finite() || l < 0.0 || (l != 0.0 && l < MIN_STROKE_LENGTH) || l > MAX_STROKE_LENGTH) {
            return Err(err(ErrorKind::Unsupported, "stroke: unsupported dash"));
        }
        let copied = intervals.repeat(if intervals.len() % 2 == 0 { 1 } else { 2 });
        let cycle: f64 = copied.iter().sum();
        if !copied.is_empty() && cycle == 0.0 { return Err(err(ErrorKind::Unsupported, "stroke: unsupported dash")); }
        Ok(Self { intervals: copied, phase: if cycle == 0.0 { 0.0 } else { phase.rem_euclid(cycle) }, cycle })
    }
    pub fn intervals(&self) -> &[f64] { &self.intervals }
    pub const fn cycle(&self) -> f64 { self.cycle }
}

#[derive(Clone, Debug)]
pub(crate) struct StrokeOptions {
    pub width: f64,
    pub cap: StrokeCap,
    pub join: StrokeJoin,
    pub miter_limit: f64,
    pub arc_tolerance: f64,
    pub dash: Option<StrokeDash>,
}

impl Default for StrokeOptions {
    fn default() -> Self {
        Self { width: 1.0, cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: 10.0, arc_tolerance: 0.25, dash: None }
    }
}

#[derive(Debug)]
pub(crate) struct StrokeGeometry { flattened: FlattenedPath }

impl StrokeGeometry {
    pub fn prepare(source: &FlattenedPath, options: &StrokeOptions) -> Result<Self, ToolkitError> {
        if !options.width.is_finite() || options.width < 0.0 || options.width > MAX_STROKE_LENGTH
            || (options.width != 0.0 && options.width < MIN_STROKE_LENGTH)
            || !options.miter_limit.is_finite() || options.miter_limit < 1.0
            || !options.arc_tolerance.is_finite() || !(MIN_STROKE_ARC_TOLERANCE..=MAX_STROKE_LENGTH).contains(&options.arc_tolerance)
        {
            return Err(err(ErrorKind::Io, "stroke: invalid options"));
        }
        if options.dash.as_ref().is_some_and(|d| d.intervals.contains(&0.0)) {
            return Err(err(ErrorKind::Unsupported, "stroke: unsupported dash"));
        }
        let mut work = StrokeWork { options, radius: options.width * 0.5, builder: PathBuilder::new() };
        if options.width != 0.0 {
            let dash = options.dash.as_ref().filter(|d| !d.intervals.is_empty());
            for (i, c) in source.contours().iter().enumerate() {
                let orig = source.contour_points(i).unwrap_or_default();
                if orig.len() == 1 && !c.is_closed() { continue; }
                let mut pts = Vec::with_capacity(orig.len());
                for &p in orig { if pts.last() != Some(&p) { pts.push(p); } }
                if c.is_closed() && pts.len() > 1 && pts.last() == pts.first() { pts.pop(); }
                if pts.len() == 1 {
                    if dash.is_none_or(|d| DashCursor::new(d).on()) && options.cap == StrokeCap::Round { work.circle(pts[0])?; }
                    continue;
                }
                if let Some(d) = dash {
                    for (rpts, rclosed) in work.dashed_runs(&pts, c.is_closed(), d)? { work.stroke_run(&rpts, rclosed)?; }
                } else {
                    work.stroke_run(&pts, c.is_closed())?;
                }
            }
        }
        Ok(Self { flattened: work.builder.snapshot().flatten(FlattenOptions::default())? })
    }

    pub(crate) fn into_flattened(self) -> FlattenedPath { self.flattened }
}

#[derive(Clone, Copy)]
struct Dir(f64, f64);
impl Dir {
    fn between(a: PathPoint, b: PathPoint) -> Result<(Self, f64), ToolkitError> {
        let (x, y) = (b.x() - a.x(), b.y() - a.y());
        let l = x.hypot(y);
        if l < 1.0e-9 { return Err(prec_err()); }
        Ok((Self(x / l, y / l), l))
    }
    fn normal(self, side: f64) -> Self { Self(-self.1 * side, self.0 * side) }
    fn offset(self, c: PathPoint, d: f64) -> Result<PathPoint, ToolkitError> {
        let p = PathPoint::new(c.x() + self.0 * d, c.y() + self.1 * d)?;
        if d != 0.0 && p == c { return Err(prec_err()); }
        Ok(p)
    }
}

struct DashCursor<'a> { dash: &'a StrokeDash, idx: usize, rem: f64 }
impl<'a> DashCursor<'a> {
    fn new(dash: &'a StrokeDash) -> Self {
        let (mut ph, mut idx) = (dash.phase, 0);
        while ph > 0.0 && ph >= dash.intervals[idx] { ph -= dash.intervals[idx]; idx = (idx + 1) % dash.intervals.len(); }
        Self { dash, idx, rem: dash.intervals[idx] - ph }
    }
    fn on(&self) -> bool { self.idx % 2 == 0 }
    fn advance(&mut self) { self.idx = (self.idx + 1) % self.dash.intervals.len(); self.rem = self.dash.intervals[self.idx]; }
}

struct StrokeWork<'a> { options: &'a StrokeOptions, radius: f64, builder: PathBuilder }

impl StrokeWork<'_> {
    fn dashed_runs(&mut self, pts: &[PathPoint], closed: bool, dash: &StrokeDash) -> Result<Vec<(Vec<PathPoint>, bool)>, ToolkitError> {
        let (mut cur, mut runs, mut act) = (DashCursor::new(dash), Vec::<(Vec<PathPoint>, bool)>::new(), Vec::new());
        let push = |v: &mut Vec<PathPoint>, p: PathPoint| { if v.last() != Some(&p) { v.push(p); } };
        let flush = |rs: &mut Vec<(Vec<PathPoint>, bool)>, a: &mut Vec<PathPoint>| { if !a.is_empty() { rs.push((std::mem::take(a), false)); } };
        for i in 0..pts.len() - 1 + usize::from(closed) {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (_, len) = Dir::between(a, b)?;
            let (mut along, mut start) = (0.0, a);
            while along < len {
                let rem = len - along;
                let step = rem.min(cur.rem);
                let next = along + step;
                if step <= 0.0 || next <= along { return Err(prec_err()); }
                let (seg_done, dash_done) = (step >= rem, step >= cur.rem);
                let end = if seg_done { b } else {
                    let t = next / len;
                    PathPoint::new(a.x() * (1.0 - t) + b.x() * t, a.y() * (1.0 - t) + b.y() * t)?
                };
                if end == start { return Err(prec_err()); }
                if cur.on() { push(&mut act, start); push(&mut act, end); }
                if dash_done { if cur.on() { flush(&mut runs, &mut act); } cur.advance(); } else { cur.rem -= step; }
                along = if seg_done { len } else { next };
                start = end;
            }
        }
        flush(&mut runs, &mut act);
        if closed && !runs.is_empty() && runs[0].0.first() == pts.first() && runs.last().and_then(|r| r.0.last()) == pts.first() {
            if runs.len() == 1 { runs[0].0.pop(); runs[0].1 = true; }
            else {
                let first = runs.remove(0);
                let mut last = runs.pop().ok_or_else(prec_err)?;
                last.0.extend(first.0.into_iter().skip(1));
                runs.push(last);
            }
        }
        Ok(runs)
    }

    fn polygon(&mut self, pts: &[PathPoint]) -> Result<(), ToolkitError> {
        let mut orient = PathOrientation::Collinear;
        for i in 1..pts.len() - 1 {
            let s = exact_orientation(pts[0], pts[i], pts[i + 1]);
            if s == PathOrientation::Collinear { continue; }
            if orient != PathOrientation::Collinear && orient != s { return Err(prec_err()); }
            orient = s;
        }
        if orient == PathOrientation::Collinear { return Ok(()); }
        let rev = orient == PathOrientation::Right;
        self.builder.push(PathCommand::Move(pts[if rev { pts.len() - 1 } else { 0 }]))?;
        for k in 1..pts.len() { self.builder.push(PathCommand::Line(pts[if rev { pts.len() - 1 - k } else { k }]))?; }
        self.builder.push(PathCommand::Close)
    }

    fn rect(&mut self, a: PathPoint, b: PathPoint, d: Dir) -> Result<(), ToolkitError> {
        let n = d.normal(1.0);
        self.polygon(&[n.offset(a, self.radius)?, n.offset(a, -self.radius)?, n.offset(b, -self.radius)?, n.offset(b, self.radius)?])
    }

    fn arc_count(&self, angle: f64) -> Result<usize, ToolkitError> {
        let max_a = (4.0 * (self.options.arc_tolerance / (2.0 * self.radius)).min(1.0).sqrt().asin()).min(FRAC_PI_2);
        if !max_a.is_finite() || max_a <= 0.0 { return Err(prec_err()); }
        Ok(((angle.abs() / max_a).ceil() as usize).max(1))
    }

    fn arc(&mut self, c: PathPoint, start: Dir, end: Dir, sweep: f64) -> Result<(), ToolkitError> {
        let n = self.arc_count(sweep)?;
        let mut pts = Vec::with_capacity(n + 2);
        pts.push(c);
        pts.push(start.offset(c, self.radius)?);
        let a0 = start.1.atan2(start.0);
        for i in 1..n {
            let th = a0 + sweep * i as f64 / n as f64;
            pts.push(Dir(th.cos(), th.sin()).offset(c, self.radius)?);
        }
        pts.push(end.offset(c, self.radius)?);
        self.polygon(&pts)
    }

    fn circle(&mut self, c: PathPoint) -> Result<(), ToolkitError> {
        let n = self.arc_count(TAU)?.max(4);
        let pts = (0..n).map(|i| { let th = TAU * i as f64 / n as f64; Dir(th.cos(), th.sin()).offset(c, self.radius) }).collect::<Result<Vec<_>, _>>()?;
        self.polygon(&pts)
    }

    fn join(&mut self, prev: PathPoint, c: PathPoint, next: PathPoint) -> Result<(), ToolkitError> {
        let ((inc, _), (out, _)) = (Dir::between(prev, c)?, Dir::between(c, next)?);
        let orient = exact_orientation(prev, c, next);
        let dot = (inc.0 * out.0 + inc.1 * out.1).clamp(-1.0, 1.0);
        if orient == PathOrientation::Collinear {
            return if dot < 0.0 && self.options.join == StrokeJoin::Round { self.circle(c) } else { Ok(()) };
        }
        let side = if orient == PathOrientation::Left { -1.0 } else { 1.0 };
        let (a, b) = (inc.normal(side), out.normal(side));
        let (oa, ob) = (a.offset(c, self.radius)?, b.offset(c, self.radius)?);
        match self.options.join {
            StrokeJoin::Bevel => self.polygon(&[c, oa, ob]),
            StrokeJoin::Round => {
                let sweep = (inc.0 * out.1 - inc.1 * out.0).atan2(dot);
                if sweep == 0.0 || (sweep > 0.0) != (orient == PathOrientation::Left) { return Err(prec_err()); }
                self.arc(c, a, b, sweep)
            }
            StrokeJoin::Miter => {
                let denom = 1.0 + dot;
                if denom > 0.0 {
                    let (x, y) = ((a.0 + b.0) / denom, (a.1 + b.1) / denom);
                    let r = x.hypot(y);
                    if r.is_finite() && r <= self.options.miter_limit {
                        let tip = PathPoint::new(c.x() + x * self.radius, c.y() + y * self.radius)?;
                        return self.polygon(&[c, oa, tip, ob]);
                    }
                }
                self.polygon(&[c, oa, ob])
            }
        }
    }

    fn cap(&mut self, c: PathPoint, d: Dir, start: bool) -> Result<(), ToolkitError> {
        match self.options.cap {
            StrokeCap::Butt => Ok(()),
            StrokeCap::Square => self.rect(c, d.offset(c, if start { -self.radius } else { self.radius })?, d),
            StrokeCap::Round => {
                let s = if start { 1.0 } else { -1.0 };
                self.arc(c, d.normal(s), d.normal(-s), PI)
            }
        }
    }

    fn stroke_run(&mut self, pts: &[PathPoint], closed: bool) -> Result<(), ToolkitError> {
        let n = pts.len();
        if n < 2 { return Err(prec_err()); }
        for i in 0..n - 1 + usize::from(closed) {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            self.rect(a, b, Dir::between(a, b)?.0)?;
        }
        if closed {
            for i in 0..n { self.join(pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n])?; }
        } else {
            for i in 1..n - 1 { self.join(pts[i - 1], pts[i], pts[i + 1])?; }
            self.cap(pts[0], Dir::between(pts[0], pts[1])?.0, true)?;
            self.cap(pts[n - 1], Dir::between(pts[n - 2], pts[n - 1])?.0, false)?;
        }
        Ok(())
    }
}
