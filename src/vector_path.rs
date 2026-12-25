//! Path geometry, adaptive curve flattening, polygon clipping/intersection, and exact predicates.

#![deny(unsafe_code)]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::vector_transform::VectorTransform;
use std::cmp::Ordering;

pub(crate) const MAX_PATH_COORDINATE: f64 = 1_000_000_000_000.0;
pub(crate) const MAX_PATH_FLATTEN_DEPTH: u8 = 32;
pub(crate) const MIN_PATH_FLATTEN_TOLERANCE: f64 = 1.0e-12;
pub(crate) const DEFAULT_PATH_FLATTEN_TOLERANCE: f64 = 0.25;
const LIMBS: usize = 36;

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Render, kind, msg) }
fn prec_err() -> ToolkitError { err(ErrorKind::Overflow, "path: precision limit") }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathPoint { x: f64, y: f64 }

impl PathPoint {
    pub fn new(x: f64, y: f64) -> Result<Self, ToolkitError> {
        if !x.is_finite() || !y.is_finite() { return Err(err(ErrorKind::InvalidGeometry, "path: non finite coordinate")); }
        if x.abs() > MAX_PATH_COORDINATE || y.abs() > MAX_PATH_COORDINATE { return Err(err(ErrorKind::Overflow, "path: coordinate limit")); }
        Ok(Self { x, y })
    }
    pub const fn x(self) -> f64 { self.x }
    pub const fn y(self) -> f64 { self.y }
    fn lerp(self, o: Self, t: f64) -> Self {
        Self {
            x: (self.x * (1.0 - t) + o.x * t).clamp(self.x.min(o.x), self.x.max(o.x)),
            y: (self.y * (1.0 - t) + o.y * t).clamp(self.y.min(o.y), self.y.max(o.y)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    Move(PathPoint),
    Line(PathPoint),
    Quadratic { control: PathPoint, end: PathPoint },
    Cubic { control_one: PathPoint, control_two: PathPoint, end: PathPoint },
    Close,
}

#[derive(Clone, Copy, Default)]
struct Cursor { current: Option<PathPoint>, start: Option<PathPoint> }
impl Cursor {
    fn apply(self, cmd: PathCommand) -> Result<Self, ToolkitError> {
        let miss = || err(ErrorKind::NotFound, "path: missing move");
        match cmd {
            PathCommand::Move(p) => Ok(Self { current: Some(p), start: Some(p) }),
            PathCommand::Line(end) | PathCommand::Quadratic { end, .. } | PathCommand::Cubic { end, .. } => {
                self.current.ok_or_else(miss)?;
                Ok(Self { current: Some(end), start: self.start })
            }
            PathCommand::Close => Ok(Self { current: Some(self.start.ok_or_else(miss)?), start: self.start }),
        }
    }
}

fn for_each_seg(cmds: &[PathCommand], mut visit: impl FnMut(PathCommand, PathPoint)) {
    let mut cur = Cursor::default();
    for &c in cmds {
        let next = cur.apply(c).unwrap_or_default();
        if let Some(s) = cur.current.or(next.current) { visit(c, s); }
        cur = next;
    }
}

#[derive(Default)]
pub struct PathBuilder { commands: Vec<PathCommand>, cursor: Cursor }
impl PathBuilder {
    pub fn new() -> Self { Self::default() }
    pub fn push(&mut self, cmd: PathCommand) -> Result<(), ToolkitError> { self.cursor = self.cursor.apply(cmd)?; self.commands.push(cmd); Ok(()) }
    pub fn commands(&self) -> &[PathCommand] { &self.commands }
    pub fn snapshot(&self) -> PathSnapshot { PathSnapshot { commands: self.commands.clone() } }
    pub fn clear(&mut self) { self.commands.clear(); self.cursor = Cursor::default(); }
}

#[derive(Clone, Debug)]
pub struct PathSnapshot { commands: Vec<PathCommand> }

impl PathSnapshot {
    pub fn from_commands(commands: Vec<PathCommand>) -> Result<Self, ToolkitError> {
        let mut cur = Cursor::default();
        for &c in &commands { cur = cur.apply(c)?; }
        Ok(Self { commands })
    }

    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> {
        let commands = self.commands.iter().map(|&c| Ok(match c {
            PathCommand::Move(p) => PathCommand::Move(tf.apply(p)?),
            PathCommand::Line(p) => PathCommand::Line(tf.apply(p)?),
            PathCommand::Quadratic { control, end } => PathCommand::Quadratic { control: tf.apply(control)?, end: tf.apply(end)? },
            PathCommand::Cubic { control_one, control_two, end } =>
                PathCommand::Cubic { control_one: tf.apply(control_one)?, control_two: tf.apply(control_two)?, end: tf.apply(end)? },
            PathCommand::Close => PathCommand::Close,
        })).collect::<Result<Vec<_>, ToolkitError>>()?;
        Ok(Self { commands })
    }

    pub fn commands(&self) -> &[PathCommand] { &self.commands }

    pub(crate) fn control_bounds(&self) -> Option<PathBounds> {
        let mut b = None;
        for &c in &self.commands {
            match c {
                PathCommand::Move(p) | PathCommand::Line(p) => extend(&mut b, p),
                PathCommand::Quadratic { control, end } => { extend(&mut b, control); extend(&mut b, end); }
                PathCommand::Cubic { control_one, control_two, end } => { extend(&mut b, control_one); extend(&mut b, control_two); extend(&mut b, end); }
                PathCommand::Close => {}
            }
        }
        b
    }

    pub(crate) fn curve_bounds(&self) -> Option<PathBounds> {
        let mut b = None;
        for_each_seg(&self.commands, |cmd, start| match cmd {
            PathCommand::Move(p) | PathCommand::Line(p) => extend(&mut b, p),
            PathCommand::Quadratic { control, end } => {
                let pts = [start, control, end];
                extend(&mut b, end);
                for v in [[pts[0].x, pts[1].x, pts[2].x], [pts[0].y, pts[1].y, pts[2].y]] {
                    let (num, den) = (v[0] - v[1], v[0] - 2.0 * v[1] + v[2]);
                    if num != 0.0 && num.is_sign_positive() == den.is_sign_positive() && num.abs() < den.abs() {
                        extend(&mut b, quad_pt(pts, num / den));
                    }
                }
            }
            PathCommand::Cubic { control_one, control_two, end } => {
                let pts = [start, control_one, control_two, end];
                extend(&mut b, end);
                for v in [[pts[0].x, pts[1].x, pts[2].x, pts[3].x], [pts[0].y, pts[1].y, pts[2].y, pts[3].y]] {
                    for t in cubic_extrema(v).into_iter().flatten() { extend(&mut b, cubic_pt(pts, t)); }
                }
            }
            PathCommand::Close => {}
        });
        b
    }

    pub fn flatten(&self, options: FlattenOptions) -> Result<FlattenedPath, ToolkitError> {
        options.validate()?;
        let mut work = FlattenWork { options, path: FlattenedPath::empty(options.tolerance), first: None };
        let mut res = Ok(());
        for_each_seg(&self.commands, |cmd, start| {
            if res.is_err() { return; }
            if !matches!(cmd, PathCommand::Move(_) | PathCommand::Close) && work.first.is_none() { work.begin(start); }
            res = match cmd {
                PathCommand::Move(p) => { work.finish(false); work.begin(p); Ok(()) }
                PathCommand::Line(end) => { work.append(end); Ok(()) }
                PathCommand::Quadratic { control, end } => work.curve(Curve::Q([start, control, end]), 0),
                PathCommand::Cubic { control_one, control_two, end } => work.curve(Curve::C([start, control_one, control_two, end]), 0),
                PathCommand::Close => { work.finish(true); Ok(()) }
            };
        });
        res?;
        work.finish(false);
        Ok(work.path)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathBounds { minimum: PathPoint, maximum: PathPoint }
impl PathBounds {
    pub(crate) fn from_corners(minimum: PathPoint, maximum: PathPoint) -> Option<Self> {
        (minimum.x <= maximum.x && minimum.y <= maximum.y).then_some(Self { minimum, maximum })
    }
    pub const fn minimum(self) -> PathPoint { self.minimum }
    pub const fn maximum(self) -> PathPoint { self.maximum }
    pub fn union(self, o: Self) -> Self {
        Self {
            minimum: PathPoint { x: self.minimum.x.min(o.minimum.x), y: self.minimum.y.min(o.minimum.y) },
            maximum: PathPoint { x: self.maximum.x.max(o.maximum.x), y: self.maximum.y.max(o.maximum.y) },
        }
    }
}

fn extend(b: &mut Option<PathBounds>, p: PathPoint) {
    let n = PathBounds { minimum: p, maximum: p };
    *b = Some(b.map_or(n, |cur| cur.union(n)));
}
fn quad_pt(p: [PathPoint; 3], t: f64) -> PathPoint { p[0].lerp(p[1], t).lerp(p[1].lerp(p[2], t), t) }
fn cubic_pt(p: [PathPoint; 4], t: f64) -> PathPoint { quad_pt([p[0], p[1], p[2]], t).lerp(quad_pt([p[1], p[2], p[3]], t), t) }
fn unit_root(v: f64) -> Option<f64> { (v > 0.0 && v < 1.0).then_some(v) }

fn cubic_extrema(p: [f64; 4]) -> [Option<f64>; 2] {
    let (mut a, mut b, mut c) = (-p[0] + 3.0 * p[1] - 3.0 * p[2] + p[3], 2.0 * (p[0] - 2.0 * p[1] + p[2]), p[1] - p[0]);
    let s = a.abs().max(b.abs()).max(c.abs());
    if s == 0.0 { return [None, None]; }
    (a, b, c) = (a / s, b / s, c / s);
    if a == 0.0 { return [if b == 0.0 { None } else { unit_root(-c / b) }, None]; }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 { return [None, None]; }
    let q = -0.5 * (b + disc.sqrt().copysign(b));
    if q == 0.0 { [unit_root(-b / (2.0 * a)), None] } else { [unit_root(q / a), unit_root(c / q)] }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlattenOptions { pub tolerance: f64, pub maximum_depth: u8 }
impl Default for FlattenOptions { fn default() -> Self { Self { tolerance: DEFAULT_PATH_FLATTEN_TOLERANCE, maximum_depth: 24 } } }
impl FlattenOptions {
    pub fn validate(self) -> Result<(), ToolkitError> {
        if !self.tolerance.is_finite() || self.tolerance < MIN_PATH_FLATTEN_TOLERANCE || self.tolerance > MAX_PATH_COORDINATE
            || self.maximum_depth == 0 || self.maximum_depth > MAX_PATH_FLATTEN_DEPTH
        {
            return Err(err(ErrorKind::Io, "path: invalid flatten options"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PathContour { first: usize, count: usize, closed: bool }
impl PathContour {
    pub const fn first_point(self) -> usize { self.first }
    pub const fn point_count(self) -> usize { self.count }
    pub const fn is_closed(self) -> bool { self.closed }
}

#[derive(Clone, Copy, PartialEq)]
enum Curve { Q([PathPoint; 3]), C([PathPoint; 4]) }
impl Curve {
    fn end(self) -> PathPoint { match self { Self::Q(p) => p[2], Self::C(p) => p[3] } }
    fn flat(self, tol: f64) -> bool {
        let pts = match &self { Self::Q(p) => p.as_slice(), Self::C(p) => p.as_slice() };
        let (s, e) = (pts[0], self.end());
        let (dx, dy) = (e.x - s.x, e.y - s.y);
        let l2 = dx * dx + dy * dy;
        pts[1..pts.len() - 1].iter().all(|p| {
            let (x, y) = (p.x - s.x, p.y - s.y);
            let t = if l2 == 0.0 { 0.0 } else { ((x * dx + y * dy) / l2).clamp(0.0, 1.0) };
            let (rx, ry) = (x - t * dx, y - t * dy);
            rx * rx + ry * ry <= tol * tol
        })
    }
    fn split(self) -> (Self, Self) {
        let h = |a: PathPoint, b| a.lerp(b, 0.5);
        match self {
            Self::Q(p) => { let (a, b) = (h(p[0], p[1]), h(p[1], p[2])); let m = h(a, b); (Self::Q([p[0], a, m]), Self::Q([m, b, p[2]])) }
            Self::C(p) => {
                let (a, b, c) = (h(p[0], p[1]), h(p[1], p[2]), h(p[2], p[3]));
                let (d, e) = (h(a, b), h(b, c)); let m = h(d, e);
                (Self::C([p[0], a, d, m]), Self::C([m, e, c, p[3]]))
            }
        }
    }
}

struct FlattenWork { options: FlattenOptions, path: FlattenedPath, first: Option<usize> }
impl FlattenWork {
    fn begin(&mut self, p: PathPoint) { self.first = Some(self.path.points.len()); self.path.push_point(p); }
    fn append(&mut self, p: PathPoint) { self.path.edge_count += 1; self.path.push_point(p); }
    fn finish(&mut self, closed: bool) {
        if let Some(first) = self.first.take() {
            let count = self.path.points.len() - first;
            if count > 1 || closed { self.path.edge_count += 1; }
            self.path.contours.push(PathContour { first, count, closed });
        }
    }
    fn curve(&mut self, c: Curve, depth: u8) -> Result<(), ToolkitError> {
        if c.flat(self.options.tolerance) { self.append(c.end()); return Ok(()); }
        if depth >= self.options.maximum_depth { return Err(err(ErrorKind::Overflow, "path: subdivision limit")); }
        let (l, r) = c.split();
        if l == c || r == c { return Err(prec_err()); }
        self.curve(l, depth + 1)?;
        self.curve(r, depth + 1)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PathSubpixelOrder { Rgb, Bgr, Vrgb, Vbgr }

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) enum PathCoverageMask { #[default] Area, Center, Subpixel(PathSubpixelOrder) }

#[derive(Debug)]
pub struct FlattenedPath {
    points: Vec<PathPoint>,
    contours: Vec<PathContour>,
    edge_count: usize,
    tolerance: f64,
    bounds: Option<PathBounds>,
    coverage_mask: PathCoverageMask,
    pub(crate) glyph_origin: Option<PathPoint>,
    pub(crate) glyph_shape: u64,
    pub(crate) glyph_hinted: bool,
}

impl FlattenedPath {
    fn empty(tolerance: f64) -> Self {
        Self { points: Vec::new(), contours: Vec::new(), edge_count: 0, tolerance, bounds: None, coverage_mask: PathCoverageMask::Area, glyph_origin: None, glyph_shape: 0, glyph_hinted: false }
    }

    pub(crate) fn translated(&self, dx: f64, dy: f64) -> Result<Self, ToolkitError> {
        let mv = |p: &PathPoint| PathPoint::new(p.x + dx, p.y + dy);
        let points = self.points.iter().map(mv).collect::<Result<Vec<_>, _>>()?;
        let bounds = self.bounds.map(|b| Ok::<_, ToolkitError>(PathBounds { minimum: mv(&b.minimum)?, maximum: mv(&b.maximum)? })).transpose()?;
        Ok(Self {
            points, contours: self.contours.clone(), edge_count: self.edge_count, tolerance: self.tolerance, bounds,
            coverage_mask: self.coverage_mask, glyph_origin: self.glyph_origin.as_ref().map(mv).transpose()?,
            glyph_shape: self.glyph_shape, glyph_hinted: self.glyph_hinted,
        })
    }

    pub(crate) fn with_coverage_mask(mut self, mask: PathCoverageMask) -> Self { self.coverage_mask = mask; self }
    pub(crate) const fn coverage_mask(&self) -> PathCoverageMask { self.coverage_mask }
    fn push_point(&mut self, p: PathPoint) { extend(&mut self.bounds, p); self.points.push(p); }
    fn push_closed(&mut self, pts: &[PathPoint]) {
        self.contours.push(PathContour { first: self.points.len(), count: pts.len(), closed: true });
        self.edge_count += pts.len();
        for &p in pts { self.push_point(p); }
    }

    pub fn transformed(&self, tf: VectorTransform) -> Result<Self, ToolkitError> {
        let norm = tf.deviation_scale()?;
        let tol = self.tolerance * norm;
        if !tol.is_finite() || (self.tolerance > 0.0 && norm > 0.0 && tol == 0.0) {
            return Err(err(ErrorKind::Overflow, "vector transform: arithmetic overflow"));
        }
        let mut path = Self::empty(tol).with_coverage_mask(self.coverage_mask);
        path.points.reserve_exact(self.points.len());
        for &p in &self.points { path.push_point(tf.apply(p)?); }
        path.glyph_origin = self.glyph_origin.map(|p| tf.apply(p)).transpose()?;
        let [xx, xy, yx, yy, ..] = tf.coefficients();
        path.glyph_hinted = self.glyph_hinted && xy == 0.0 && yx == 0.0;
        if [xx, xy, yx, yy] == [1.0, 0.0, 0.0, 1.0] { path.glyph_shape = self.glyph_shape; }
        path.contours.clone_from(&self.contours);
        path.edge_count = self.edge_count;
        Ok(path)
    }

    pub(crate) fn clipped_fill(&self, clip: PathBounds) -> Result<Self, ToolkitError> {
        let mut res = Self::empty(self.tolerance).with_coverage_mask(self.coverage_mask);
        (res.glyph_origin, res.glyph_hinted) = (self.glyph_origin, self.glyph_hinted);
        let (lo, hi) = (clip.minimum, clip.maximum);
        if lo.x >= hi.x || lo.y >= hi.y { return Ok(res); }
        for c in &self.contours {
            if c.count < 3 { continue; }
            let mut cur = self.points[c.first..c.first + c.count].to_vec();
            for (axis, edge, above) in [(0, lo.x, true), (0, hi.x, false), (1, lo.y, true), (1, hi.y, false)] {
                let Some(&last) = cur.last() else { break; };
                let coord = |p: PathPoint| if axis == 0 { p.x } else { p.y };
                let inside = |p| if above { coord(p) >= edge } else { coord(p) <= edge };
                let (mut out, mut prev, mut prev_in) = (Vec::with_capacity(cur.len()), last, inside(last));
                for pt in cur {
                    let pt_in = inside(pt);
                    if prev_in != pt_in {
                        let den = coord(pt) - coord(prev);
                        let t = (edge - coord(prev)) / den;
                        if den == 0.0 || !(0.0..=1.0).contains(&t) { return Err(prec_err()); }
                        out.push(if axis == 0 { PathPoint::new(edge, prev.y + (pt.y - prev.y) * t)? } else { PathPoint::new(prev.x + (pt.x - prev.x) * t, edge)? });
                    }
                    if pt_in { out.push(pt); }
                    (prev, prev_in) = (pt, pt_in);
                }
                cur = out;
            }
            if cur.len() >= 3 { res.push_closed(&cur); }
        }
        Ok(res)
    }

    pub(crate) fn intersected_fill(&self, other: &Self, r1: PathFillRule, r2: PathFillRule) -> Result<Self, ToolkitError> {
        let mut res = Self::empty(self.tolerance.max(other.tolerance)).with_coverage_mask(self.coverage_mask);
        let (Some(a), Some(b)) = (self.bounds, other.bounds) else { return Ok(res); };
        if a.minimum.x >= b.maximum.x || b.minimum.x >= a.maximum.x || a.minimum.y >= b.maximum.y || b.minimum.y >= a.maximum.y { return Ok(res); }
        let (mut edges, mut cuts) = (Vec::new(), Vec::new());
        for (op, path) in [self, other].into_iter().enumerate() {
            for e in path.fill_edges() {
                if e.start.y == e.end.y { continue; }
                let (lo, hi, w) = if e.start.y < e.end.y { (e.start, e.end, 1) } else { (e.end, e.start, -1) };
                edges.push(IntEdge { lo, hi, w, op, line: edges.len() });
                cuts.extend([lo.y, hi.y]);
            }
        }
        let mut par: Vec<usize> = (0..edges.len()).collect();
        for a in 0..edges.len() {
            for b in a + 1..edges.len() {
                match crossing(edges[a], edges[b])? {
                    Cross::None => {}
                    Cross::Collinear => { let (ra, rb) = (uf_root(&mut par, a), uf_root(&mut par, b)); if ra != rb { par[rb] = ra; } }
                    Cross::Pt(p) => cuts.push(p.y),
                }
            }
        }
        for (i, e) in edges.iter_mut().enumerate() { e.line = uf_root(&mut par, i); }
        cuts.sort_unstable_by(f64::total_cmp);
        cuts.dedup();
        let (mut samples, mut line_x, rules) = (Vec::with_capacity(edges.len()), vec![None; edges.len()], [r1, r2]);
        let inside = |w: [i32; 2], p: [bool; 2]| (0..2).all(|i| match rules[i] { PathFillRule::NonZero => w[i] != 0, PathFillRule::EvenOdd => p[i] });
        for band in cuts.windows(2) {
            let (lo, hi) = (band[0], band[1]);
            let mid = lo + (hi - lo) * 0.5;
            if mid <= lo || mid >= hi { return Err(prec_err()); }
            samples.clear(); line_x.fill(None);
            for (i, e) in edges.iter().enumerate() {
                if e.lo.y < mid && mid < e.hi.y { samples.push((*line_x[e.line].get_or_insert_with(|| e.x_at(mid)), i)); }
            }
            samples.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let (mut w, mut p, mut first, mut left) = ([0i32; 2], [false; 2], 0, None);
            while first < samples.len() {
                let (x, se) = samples[first];
                let before = inside(w, p);
                let mut end = first;
                while end < samples.len() && samples[end].0 == x {
                    let e = edges[samples[end].1];
                    if e.line != edges[se].line { return Err(prec_err()); }
                    w[e.op] += e.w; p[e.op] = !p[e.op]; end += 1;
                }
                let after = inside(w, p);
                if !before && after { left = Some(se); }
                if before && !after {
                    let l = left.take().ok_or_else(prec_err)?;
                    let (mut top, mut bot) = ([edges[l].x_at(lo), edges[se].x_at(lo)], [edges[l].x_at(hi), edges[se].x_at(hi)]);
                    if let Cross::Pt(pt) = crossing(edges[l.min(se)], edges[l.max(se)])? {
                        if pt.y == lo { top = [pt.x; 2]; }
                        if pt.y == hi { bot = [pt.x; 2]; }
                    }
                    if top[0] > top[1] || bot[0] > bot[1] { return Err(prec_err()); }
                    if top[0] != top[1] || bot[0] != bot[1] {
                        res.push_closed(&[PathPoint::new(top[0], lo)?, PathPoint::new(top[1], lo)?, PathPoint::new(bot[1], hi)?, PathPoint::new(bot[0], hi)?]);
                    }
                }
                first = end;
            }
            if left.is_some() || w != [0; 2] || p != [false; 2] { return Err(prec_err()); }
        }
        Ok(res)
    }

    pub fn points(&self) -> &[PathPoint] { &self.points }
    pub fn contours(&self) -> &[PathContour] { &self.contours }
    pub fn contour_points(&self, i: usize) -> Option<&[PathPoint]> { self.contours.get(i).map(|c| &self.points[c.first..c.first + c.count]) }
    pub const fn fill_edge_count(&self) -> usize { self.edge_count }
    pub const fn tolerance(&self) -> f64 { self.tolerance }
    pub const fn bounds(&self) -> Option<PathBounds> { self.bounds }
    pub(crate) fn fill_edges(&self) -> PathEdges<'_> { PathEdges { path: self, contour: 0, point: 0 } }

    pub fn evaluate(&self, pt: PathPoint, rule: PathFillRule) -> PathPointEvaluation {
        let (mut winding, mut boundary) = (0i32, false);
        for e in self.fill_edges() { boundary |= add_crossing(e.start, e.end, pt, &mut winding); }
        let parity = winding & 1 != 0;
        let inside = match rule { PathFillRule::NonZero => winding != 0, PathFillRule::EvenOdd => parity };
        PathPointEvaluation {
            winding, parity,
            location: if boundary { PathPointLocation::Boundary } else if inside { PathPointLocation::Inside } else { PathPointLocation::Outside },
        }
    }
}

#[derive(Clone, Copy)]
struct IntEdge { lo: PathPoint, hi: PathPoint, w: i32, op: usize, line: usize }
impl IntEdge {
    fn x_at(self, y: f64) -> f64 {
        if y <= self.lo.y { self.lo.x } else if y >= self.hi.y { self.hi.x }
        else { self.lo.lerp(self.hi, (y - self.lo.y) / (self.hi.y - self.lo.y)).x }
    }
}
enum Cross { None, Collinear, Pt(PathPoint) }

fn crossing(a: IntEdge, b: IntEdge) -> Result<Cross, ToolkitError> {
    if a.hi.y <= b.lo.y || b.hi.y <= a.lo.y || a.lo.x.max(a.hi.x) < b.lo.x.min(b.hi.x) || b.lo.x.max(b.hi.x) < a.lo.x.min(a.hi.x) {
        return Ok(Cross::None);
    }
    let (bl, bu) = (exact_orientation(a.lo, a.hi, b.lo), exact_orientation(a.lo, a.hi, b.hi));
    if bl == PathOrientation::Collinear && bu == PathOrientation::Collinear { return Ok(Cross::Collinear); }
    let (al, au) = (exact_orientation(b.lo, b.hi, a.lo), exact_orientation(b.lo, b.hi, a.hi));
    if [bl, bu, al, au].contains(&PathOrientation::Collinear) || bl == bu || al == au { return Ok(Cross::None); }
    let (rx, ry, sx, sy, qx, qy) = (a.hi.x - a.lo.x, a.hi.y - a.lo.y, b.hi.x - b.lo.x, b.hi.y - b.lo.y, b.lo.x - a.lo.x, b.lo.y - a.lo.y);
    let t = (qx * sy - qy * sx) / (rx * sy - ry * sx);
    if !t.is_finite() || t <= 0.0 || t >= 1.0 { return Err(prec_err()); }
    let pt = a.lo.lerp(a.hi, t);
    if pt.y <= a.lo.y.max(b.lo.y) || pt.y >= a.hi.y.min(b.hi.y) || pt.x < a.lo.x.min(a.hi.x).max(b.lo.x.min(b.hi.x)) || pt.x > a.lo.x.max(a.hi.x).min(b.lo.x.max(b.hi.x)) {
        return Err(prec_err());
    }
    Ok(Cross::Pt(pt))
}

fn uf_root(par: &mut [usize], mut i: usize) -> usize {
    while par[i] != i { let p = par[i]; par[i] = par[p]; i = p; }
    i
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PathEdge { pub start: PathPoint, pub end: PathPoint, pub contour: usize, pub closing: bool }

pub(crate) struct PathEdges<'a> { path: &'a FlattenedPath, contour: usize, point: usize }
impl Iterator for PathEdges<'_> {
    type Item = PathEdge;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let c = self.path.contours.get(self.contour)?;
            let edges = c.count - 1 + usize::from(c.closed || c.count > 1);
            if self.point >= edges { self.contour += 1; self.point = 0; continue; }
            let closing = self.point == c.count - 1;
            let start = self.path.points[c.first + self.point];
            let end = self.path.points[c.first + if closing { 0 } else { self.point + 1 }];
            self.point += 1;
            return Some(PathEdge { start, end, contour: self.contour, closing });
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PathFillRule { #[default] NonZero, EvenOdd }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathPointLocation { Inside, Outside, Boundary }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PathPointEvaluation { pub winding: i32, pub parity: bool, pub location: PathPointLocation }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PathOrientation { Left, Right, Collinear }

#[inline]
pub(crate) fn add_crossing(a: PathPoint, b: PathPoint, p: PathPoint, winding: &mut i32) -> bool {
    let (lo, hi, step) = if a.y <= b.y { (a, b, 1) } else { (b, a, -1) };
    if p.y < lo.y || p.y > hi.y || (p.x > lo.x && p.x > hi.x) { return false; }
    if p.x >= lo.x || p.x >= hi.x {
        if lo.x == hi.x || lo.y == hi.y { return true; }
        match exact_orientation(lo, hi, p) {
            PathOrientation::Collinear => return true,
            PathOrientation::Right => return false,
            PathOrientation::Left => {}
        }
    }
    if p.y < hi.y { *winding += step; }
    false
}

#[inline]
pub(crate) fn exact_orientation(a: PathPoint, b: PathPoint, c: PathPoint) -> PathOrientation {
    let (l, r) = ((a.x - c.x) * (b.y - c.y), (a.y - c.y) * (b.x - c.x));
    let (det, bound) = (l - r, 4.0 * f64::EPSILON * (l.abs() + r.abs()) + f64::MIN_POSITIVE);
    if det > bound { PathOrientation::Left } else if det < -bound { PathOrientation::Right } else { dyadic_orientation(a, b, c) }
}

fn dyadic(v: f64) -> (u64, i32, bool) {
    let b = v.to_bits();
    let (exp, frac, neg) = (((b >> 52) & 0x7ff) as i32, b & ((1u64 << 52) - 1), b >> 63 != 0);
    if exp == 0 { (frac, -1074, neg) } else { (frac | (1u64 << 52), exp - 1075, neg) }
}

fn dyadic_orientation(a: PathPoint, b: PathPoint, c: PathPoint) -> PathOrientation {
    let (mut pos, mut neg) = ([0u64; LIMBS], [0u64; LIMBS]);
    for (x, y, sub) in [(a.x, b.y, false), (b.x, c.y, false), (c.x, a.y, false), (a.y, b.x, true), (b.y, c.x, true), (c.y, a.x, true)] {
        let ((lm, le, ln), (rm, re, rn)) = (dyadic(x), dyadic(y));
        let v = u128::from(lm) * u128::from(rm);
        if v == 0 { continue; }
        let sh = (le + re + 2148) as usize;
        let (idx, off, lo, hi) = (sh / 64, sh % 64, v as u64, (v >> 64) as u64);
        let words = if off == 0 { [lo, hi, 0] } else { [lo << off, (hi << off) | (lo >> (64 - off)), hi >> (64 - off)] };
        let dst = if ln ^ rn ^ sub { &mut neg } else { &mut pos };
        for (wi, mut word) in words.into_iter().enumerate() {
            let mut k = idx + wi;
            while word != 0 { let s = u128::from(dst[k]) + u128::from(word); dst[k] = s as u64; word = (s >> 64) as u64; k += 1; }
        }
    }
    for i in (0..LIMBS).rev() {
        match pos[i].cmp(&neg[i]) { Ordering::Greater => return PathOrientation::Left, Ordering::Less => return PathOrientation::Right, Ordering::Equal => {} }
    }
    PathOrientation::Collinear
}
