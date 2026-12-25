//! Parallel CPU rasterizer for prepared VectorScenes with optional final ICC encoding.

use crate::color::{ProfiledColor, RgbProfile, linear_to_xyz_d50_matrix};
use crate::concurrency::run_cpu_parallel;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::icc::IccProfile;
use crate::renderer::cpu_workers;
use crate::surface::{CpuSurface, MAX_COLOR_CHANNEL, RgbaPixel};
use crate::vector_path::{PathPoint, add_crossing};
use crate::vector_render::{
    VECTOR_CENTER_SAMPLES, VECTOR_EDGE_WORDS, VECTOR_FOUR_SAMPLES, VECTOR_JOB_PREFIX_WORDS,
    VECTOR_JOB_WORDS, VECTOR_SUBPIXEL_CROSS_SAMPLES, VECTOR_SUBPIXEL_FILTER, VectorCompositing,
    VectorCoverage, VectorScene,
};
use std::sync::Arc;

fn path_err(e: ToolkitError) -> ToolkitError { ToolkitError::message(ErrorDomain::Render, ErrorKind::Io, format!("render: vector path: {e:?}")) }

#[derive(Clone, Copy, PartialEq)]
enum JobCov { Scene, Center, Subpixel { vertical: bool, reversed: bool } }
impl JobCov {
    fn from_rule(r: u32) -> Self {
        match (r >> 7) & 7 {
            0 => if r & 64 != 0 { Self::Center } else { Self::Scene },
            o => Self::Subpixel { vertical: o == 3 || o == 4, reversed: o == 2 || o == 4 },
        }
    }
}

struct Edge { start: PathPoint, end: PathPoint }
struct GradLoc { first: usize, count: usize, radial: bool, two_circle: bool, encoded: bool }
struct Paint {
    bounds: [f64; 4], first: usize, count: usize, nonzero: bool, linear: [f64; 3], alpha: f64,
    clip_policy: u32, affine_clip: Option<[f32; 10]>, gradient: Option<GradLoc>, image: Option<usize>,
    coverage: JobCov, opaque: RgbaPixel, interior: Option<([f64; 4], bool)>,
}
struct Prepared { edges: Vec<Edge>, paints: Vec<Paint>, words: Arc<Vec<u32>>, profile: RgbProfile }

fn clear_box(edges: &[Edge], bounds: [f64; 4]) -> Option<[f64; 4]> {
    let mut start = None;
    for (i, e) in edges.iter().enumerate() {
        let first = *start.get_or_insert(e.start);
        if e.end == first { start = None; }
        else if edges.get(i + 1).is_none_or(|n| n.start != e.end) { return None; }
    }
    let mut area = bounds;
    for e in edges {
        let (lo, hi) = ([e.start.x().min(e.end.x()), e.start.y().min(e.end.y())], [e.start.x().max(e.end.x()), e.start.y().max(e.end.y())]);
        if hi[0] <= area[0] || hi[1] <= area[1] || lo[0] >= area[2] || lo[1] >= area[3] { continue; }
        let (cols, rows) = ((area[2].floor() - area[0].ceil()).max(0.0), (area[3].floor() - area[1].ceil()).max(0.0));
        let cuts = [(hi[0], (hi[0].ceil() - area[0].ceil()) * rows), (hi[1], (hi[1].ceil() - area[1].ceil()) * cols),
            (lo[0], (area[2].floor() - lo[0].floor()) * rows), (lo[1], (area[3].floor() - lo[1].floor()) * cols)];
        let side = (1..4).fold(0, |b, s| if cuts[s].1 < cuts[b].1 { s } else { b });
        area[side] = cuts[side].0;
    }
    (area[2] - area[0] >= 1.0 && area[3] - area[1] >= 1.0).then_some(area)
}

fn prepare(scene: &VectorScene) -> Result<Prepared, ToolkitError> {
    let words = scene.words_arc();
    let flt = |i: usize| f64::from(f32::from_bits(words[i]));
    let edges = (0..scene.edges()).map(|i| {
        let b = VECTOR_JOB_PREFIX_WORDS + i * VECTOR_EDGE_WORDS;
        Ok(Edge { start: PathPoint::new(flt(b), flt(b + 1))?, end: PathPoint::new(flt(b + 2), flt(b + 3))? })
    }).collect::<Result<Vec<_>, ToolkitError>>().map_err(path_err)?;
    let profile = scene.output_profile();
    let paints = (0..scene.jobs()).map(|i| {
        let b = i * VECTOR_JOB_WORDS;
        let (rule, cpol) = (words[b + 6], words[b + 11]);
        let mut p = Paint {
            bounds: [flt(b), flt(b + 1), flt(b + 2), flt(b + 3)],
            first: words[b + 4] as usize, count: words[b + 5] as usize, nonzero: rule & 1 == 0,
            linear: [flt(b + 7), flt(b + 8), flt(b + 9)], alpha: flt(b + 10), clip_policy: cpol,
            affine_clip: (cpol & 8 != 0).then(|| std::array::from_fn(|k| f32::from_bits(words[b + 12 + k]))),
            coverage: JobCov::from_rule(rule),
            image: (rule & 32 != 0).then(|| words[b + 7] as usize),
            gradient: (rule & 2 != 0).then(|| GradLoc { first: words[b + 7] as usize, count: words[b + 8] as usize, radial: rule & 4 != 0, two_circle: rule & 8 != 0, encoded: rule & 16 != 0 }),
            opaque: RgbaPixel::TRANSPARENT, interior: None,
        };
        let sampled = !matches!(p.coverage, JobCov::Subpixel { .. });
        if sampled && p.gradient.is_none() && p.image.is_none() {
            p.opaque = ProfiledColor::encode_output(p.linear.map(|c| c + 0.0), 1.0, profile).color.to_pixel();
        }
        if let Some(out) = edges.get(p.first..p.first + p.count).filter(|o| (1..=128).contains(&o.len()) && cpol & 4 == 0 && p.affine_clip.is_none() && sampled) {
            p.interior = clear_box(out, p.bounds).and_then(|a| Some((a, winds(out, p.nonzero, PathPoint::new((a[0] + a[2]) / 2.0, (a[1] + a[3]) / 2.0).ok()?))));
        }
        p
    }).collect();
    Ok(Prepared { edges, paints, words, profile })
}

fn winds(edges: &[Edge], nonzero: bool, pt: PathPoint) -> bool {
    let mut w = 0i32;
    for e in edges { if add_crossing(e.start, e.end, pt, &mut w) { return true; } }
    if nonzero { w != 0 } else { w & 1 != 0 }
}

fn inside(prep: &Prepared, p: &Paint, pt: PathPoint) -> bool {
    if let Some((a, filled)) = p.interior && pt.x() > a[0] && pt.y() > a[1] && pt.x() < a[2] && pt.y() < a[3] { return filled; }
    if p.clip_policy & 4 != 0 || p.count == 0 || pt.x() < p.bounds[0] || pt.y() < p.bounds[1] || pt.x() > p.bounds[2] || pt.y() > p.bounds[3] { return false; }
    if (p.clip_policy & 1 != 0 && pt.x() == p.bounds[2]) || (p.clip_policy & 2 != 0 && pt.y() == p.bounds[3]) { return false; }
    if let Some(c) = p.affine_clip {
        let (x, y) = (c[0] * pt.x() as f32 + c[1] * pt.y() as f32 + c[4], c[2] * pt.x() as f32 + c[3] * pt.y() as f32 + c[5]);
        if x < c[6] || y < c[7] || x >= c[8] || y >= c[9] { return false; }
    }
    winds(&prep.edges[p.first..p.first + p.count], p.nonzero, pt)
}

fn solid_subpixel(p: &Paint) -> Option<(bool, bool)> {
    match p.coverage { JobCov::Subpixel { vertical, reversed } if p.gradient.is_none() && p.image.is_none() => Some((vertical, reversed)), _ => None }
}

fn subpixel_cov(prep: &Prepared, p: &Paint, x: u32, y: u32, vertical: bool, reversed: bool) -> Result<[f64; 3], ToolkitError> {
    let mut areas = [0.0; 7];
    for (i, a) in areas.iter_mut().enumerate() {
        let along = (i as f64 - 1.5) / 3.0;
        let mut cov = 0usize;
        for cross in VECTOR_SUBPIXEL_CROSS_SAMPLES {
            let (dx, dy) = if vertical { (cross, along) } else { (along, cross) };
            cov += usize::from(inside(prep, p, PathPoint::new(f64::from(x) + dx, f64::from(y) + dy).map_err(path_err)?));
        }
        *a = cov as f64 / 2.0;
    }
    let mut flt: [f64; 3] = std::array::from_fn(|s| VECTOR_SUBPIXEL_FILTER.iter().enumerate().map(|(t, &w)| w * areas[s + t]).sum::<f64>().min(1.0));
    if reversed { flt.reverse(); }
    Ok(flt)
}

fn blend_solid(px: RgbaPixel, p: &Paint, cov: usize, samples: usize, prof: RgbProfile) -> RgbaPixel {
    let sa = p.alpha * cov as f64 / samples as f64;
    if sa == 0.0 { return px; }
    if sa == 1.0 { return p.opaque; }
    let dst = ProfiledColor::from_pixel(px, prof);
    let da = dst.alpha();
    let oa = sa + da * (1.0 - sa);
    let (sw, dw, dl) = (sa / oa, da * (1.0 - sa) / oa, dst.linear_in(prof));
    ProfiledColor::encode_output(std::array::from_fn(|i| p.linear[i] * sw + dl[i] * dw), oa, prof).color.to_pixel()
}

fn blend_components(px: RgbaPixel, p: &Paint, cov: [f64; 3], prof: RgbProfile) -> RgbaPixel {
    let src = cov.map(|v| p.alpha * v);
    let dst = ProfiledColor::from_pixel(px, prof);
    let da = dst.alpha();
    let oa = src[1] + da * (1.0 - src[1]);
    if src == [0.0; 3] || oa == 0.0 { return px; }
    let dl = dst.linear_in(prof);
    ProfiledColor::encode_output(std::array::from_fn(|i| (p.linear[i] * src[i] + dl[i] * da * (1.0 - src[i])) / oa), oa, prof).color.to_pixel()
}

#[derive(Clone, Copy)]
struct LinSample { pre: [f64; 3], alpha: f64 }
const ZERO_SAMPLE: LinSample = LinSample { pre: [0.0; 3], alpha: 0.0 };

fn img_idx(v: i64, sz: u32, ext: u32) -> Option<usize> {
    let s = i64::from(sz);
    Some(match ext {
        0 => v.clamp(0, s - 1),
        1 => if v < 0 || v >= s { return None; } else { v },
        2 => v.rem_euclid(s),
        3 => { let i = v.rem_euclid(2 * s); if i < s { i } else { 2 * s - 1 - i } }
        _ => return None,
    } as usize)
}

fn image_sample(prep: &Prepared, first: usize, pt: PathPoint, samples: usize) -> LinSample {
    let w = &prep.words;
    let sc = |k| f64::from(f32::from_bits(w[first + k]));
    let (x, y) = (pt.x() * sc(0) + pt.y() * sc(1) + sc(4), pt.x() * sc(2) + pt.y() * sc(3) + sc(5));
    let (iw, ih, ext) = (w[first + 6], w[first + 7], w[first + 8]);
    let tex = |tx: i64, ty: i64| -> [f64; 4] {
        let (Some(tx), Some(ty)) = (img_idx(tx, iw, ext), img_idx(ty, ih, ext)) else { return [0.0; 4]; };
        let off = first + 12 + (ty * iw as usize + tx) * 4;
        std::array::from_fn(|c| f64::from(f32::from_bits(w[off + c])))
    };
    let rgba = if w[first + 9] == 0 { tex(x.floor() as i64, y.floor() as i64) } else {
        let (x, y) = (x - 0.5, y - 0.5);
        let (ix, iy, fx, fy) = (x.floor() as i64, y.floor() as i64, x - x.floor(), y - y.floor());
        let (a, b, c, d) = (tex(ix, iy), tex(ix + 1, iy), tex(ix, iy + 1), tex(ix + 1, iy + 1));
        std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
    };
    let alpha = rgba[3];
    if alpha < f64::from(f32::MIN_POSITIVE) * samples as f64 { return ZERO_SAMPLE; }
    let mut pre = [rgba[0], rgba[1], rgba[2]];
    if w[first + 10] != 0 {
        let prof = if w[first + 11] != 0 { RgbProfile::DisplayP3 } else { RgbProfile::Srgb };
        let Ok(col) = ProfiledColor::new(pre.map(|v| (v / alpha).clamp(0.0, 1.0)), alpha, prof) else { return ZERO_SAMPLE; };
        pre = col.linear_in(prep.profile).map(|v| v * alpha);
    }
    LinSample { pre, alpha }
}

fn paint_sample(prep: &Prepared, p: &Paint, pt: PathPoint, samples: usize) -> LinSample {
    if let Some(first) = p.image { return image_sample(prep, first, pt, samples); }
    let Some(g) = &p.gradient else { return LinSample { pre: p.linear.map(|v| v * p.alpha), alpha: p.alpha }; };
    let w = &prep.words;
    let sc = |i| f64::from(f32::from_bits(w[i]));
    let f = g.first;
    let d = [pt.x() - sc(f), pt.y() - sc(f + 1)];
    let p1 = d[0] * sc(f + 2) + d[1] * sc(f + 3);
    let param = if g.radial {
        let p2 = d[0] * sc(f + 5) + d[1] * sc(f + 6);
        if g.two_circle {
            let [dx, dy, rad, dr] = [sc(f + 7), sc(f + 8), sc(f + 9), sc(f + 10)];
            let (a, b, c) = (dx * dx + dy * dy - dr * dr, p1 * dx + p2 * dy + rad * dr, p1 * p1 + p2 * p2 - rad * rad);
            let valid = |t: f64| t.is_finite() && rad + t * dr >= 0.0;
            let opt = if a == 0.0 { (b != 0.0).then(|| c / (2.0 * b)).filter(|&t| valid(t)) } else {
                let disc = b * b - a * c;
                if disc < 0.0 { None } else {
                    let q = b + disc.sqrt().copysign(b);
                    let cands = if q == 0.0 { [b / a; 2] } else { [q / a, c / q] };
                    cands.into_iter().filter(|&t| valid(t)).max_by(f64::total_cmp)
                }
            };
            let Some(t) = opt else { return ZERO_SAMPLE; };
            t
        } else { p1.hypot(p2) }
    } else { p1 };
    let t = match w[f + 4] {
        1 => param - param.floor(),
        2 => { let p = param - (param * 0.5).floor() * 2.0; if p > 1.0 { 2.0 - p } else { p } }
        _ => param.clamp(0.0, 1.0),
    };
    let start = f + if g.two_circle { 11 } else if g.radial { 7 } else { 5 };
    let read = |i: usize| { let b = start + i * 5; LinSample { pre: [sc(b + 1), sc(b + 2), sc(b + 3)], alpha: sc(b + 4) } };
    let (mut lo, mut res) = (0, read(g.count - 1));
    for hi in 1..g.count {
        let ho = sc(start + hi * 5);
        if t < ho {
            let lo_o = sc(start + lo * 5);
            let wt = ((t - lo_o) / (ho - lo_o)).clamp(0.0, 1.0);
            let (a, b) = (read(lo), read(hi));
            res = LinSample { pre: std::array::from_fn(|k| a.pre[k] + (b.pre[k] - a.pre[k]) * wt), alpha: a.alpha + (b.alpha - a.alpha) * wt };
            break;
        }
        lo = hi;
    }
    if res.alpha < f64::from(f32::MIN_POSITIVE) * samples as f64 { return ZERO_SAMPLE; }
    if g.encoded {
        let Ok(col) = ProfiledColor::new(res.pre.map(|v| v.clamp(0.0, 1.0)), res.alpha, RgbProfile::Srgb) else { return ZERO_SAMPLE; };
        res.pre = col.linear_in(prep.profile).map(|v| v * res.alpha);
    }
    res
}

fn resolve_linear(scene: &VectorScene, prep: &Prepared, x: u32, y: u32, offs: &[[f64; 2]], cands: Option<&[u32]>) -> Result<([f64; 3], f64, bool), ToolkitError> {
    let bg = ProfiledColor::from_pixel(scene.background(), scene.output_profile());
    let (alpha, linear) = (bg.alpha(), bg.linear_in(scene.output_profile()));
    let mut samples = [LinSample { pre: linear.map(|v| v * alpha), alpha }; 4];
    let mut painted = false;
    let cnt = cands.map_or(prep.paints.len(), <[u32]>::len);
    for c in 0..cnt {
        let p = &prep.paints[cands.map_or(c, |j| j[c] as usize)];
        if p.alpha == 0.0 { continue; }
        if let Some((v, rev)) = solid_subpixel(p) {
            let src = subpixel_cov(prep, p, x, y, v, rev)?.map(|val| p.alpha * val);
            if src == [0.0; 3] { continue; }
            for s in samples.iter_mut().take(offs.len()) {
                for (i, d) in s.pre.iter_mut().enumerate() { *d = p.linear[i] * src[i] + *d * (1.0 - src[i]); }
                s.alpha = src[1] + s.alpha * (1.0 - src[1]);
            }
            painted = true;
            continue;
        }
        let center = PathPoint::new(f64::from(x) + 0.5, f64::from(y) + 0.5).map_err(path_err)?;
        let c_in = p.coverage == JobCov::Center && inside(prep, p, center);
        for (s, off) in samples.iter_mut().zip(offs) {
            let mut pt = PathPoint::new(f64::from(x) + off[0], f64::from(y) + off[1]).map_err(path_err)?;
            if p.coverage == JobCov::Center { if !c_in { continue; } pt = center; } else if !inside(prep, p, pt) { continue; }
            let src = paint_sample(prep, p, pt, offs.len());
            if src.alpha == 0.0 { continue; }
            let rem = 1.0 - src.alpha;
            for (d, v) in s.pre.iter_mut().zip(src.pre) { *d = v + *d * rem; }
            s.alpha = src.alpha + s.alpha * rem;
            painted = true;
        }
    }
    if !painted { return Ok((linear, alpha, false)); }
    let (mut sum, mut asum) = ([0.0; 3], 0.0);
    for s in &samples[..offs.len()] { for (d, v) in sum.iter_mut().zip(s.pre) { *d += v; } asum += s.alpha; }
    Ok((sum.map(|v| v / asum), asum / offs.len() as f64, true))
}

fn settled_pixel(scene: &VectorScene, prep: &Prepared, x: u32, y: u32, cands: Option<&[u32]>) -> Option<RgbaPixel> {
    let (l, t, r, b) = (f64::from(x), f64::from(y), f64::from(x) + 1.0, f64::from(y) + 1.0);
    let cnt = cands.map_or(prep.paints.len(), <[u32]>::len);
    for c in (0..cnt).rev() {
        let p = &prep.paints[cands.map_or(c, |j| j[c] as usize)];
        let reach = if matches!(p.coverage, JobCov::Subpixel { .. }) { 2.0 } else { 0.0 };
        if p.alpha == 0.0 || p.count == 0 || p.clip_policy & 4 != 0
            || r + reach <= p.bounds[0] || b + reach <= p.bounds[1] || l - reach >= p.bounds[2] || t - reach >= p.bounds[3] { continue; }
        let (a, filled) = p.interior?;
        if l < a[0] || t < a[1] || r > a[2] || b > a[3] { return None; }
        if filled { return (p.alpha == 1.0 && p.gradient.is_none() && p.image.is_none()).then_some(p.opaque); }
    }
    Some(scene.background())
}

fn quantized_pixel(scene: &VectorScene, prep: &Prepared, x: u32, y: u32, offs: &[[f64; 2]], cands: Option<&[u32]>) -> Result<RgbaPixel, ToolkitError> {
    if let Some(px) = settled_pixel(scene, prep, x, y, cands) { return Ok(px); }
    let mut px = scene.background();
    let cnt = cands.map_or(prep.paints.len(), <[u32]>::len);
    for c in 0..cnt {
        let p = &prep.paints[cands.map_or(c, |j| j[c] as usize)];
        if p.alpha == 0.0 { continue; }
        let offs: &[[f64; 2]] = if p.coverage == JobCov::Center { &VECTOR_CENTER_SAMPLES } else { offs };
        if let Some((v, rev)) = solid_subpixel(p) {
            px = blend_components(px, p, subpixel_cov(prep, p, x, y, v, rev)?, scene.output_profile());
        } else if p.gradient.is_some() || p.image.is_some() {
            let mut sum = ZERO_SAMPLE;
            for o in offs {
                let pt = PathPoint::new(f64::from(x) + o[0], f64::from(y) + o[1]).map_err(path_err)?;
                if !inside(prep, p, pt) { continue; }
                let s = paint_sample(prep, p, pt, offs.len());
                for (d, v) in sum.pre.iter_mut().zip(s.pre) { *d += v; }
                sum.alpha += s.alpha;
            }
            let sa = sum.alpha / offs.len() as f64;
            if sa != 0.0 {
                let dst = ProfiledColor::from_pixel(px, scene.output_profile());
                let (tw, oa, dl) = (dst.alpha() * (1.0 - sa), sa + dst.alpha() * (1.0 - sa), dst.linear_in(scene.output_profile()));
                px = ProfiledColor::encode_output(std::array::from_fn(|i| (sum.pre[i] / offs.len() as f64 + dl[i] * tw) / oa), oa, scene.output_profile()).color.to_pixel();
            }
        } else {
            let mut cov = 0;
            for o in offs { cov += usize::from(inside(prep, p, PathPoint::new(f64::from(x) + o[0], f64::from(y) + o[1]).map_err(path_err)?)); }
            if cov != 0 { px = blend_solid(px, p, cov, offs.len(), scene.output_profile()); }
        }
    }
    Ok(px)
}

fn render_pixels<F>(scene: &VectorScene, encode: F) -> Result<CpuSurface, ToolkitError>
where F: Fn(&VectorScene, &Prepared, u32, u32, &[[f64; 2]], Option<&[u32]>) -> Result<RgbaPixel, ToolkitError> + Send + Sync + 'static {
    let (prep, dims) = (prepare(scene)?, scene.dimensions());
    let (w, h, workers) = (dims.width(), dims.height(), cpu_workers(dims) as u32);
    let offs: &[[f64; 2]] = match scene.coverage() { VectorCoverage::Center => &VECTOR_CENTER_SAMPLES, VectorCoverage::FourSamples => &VECTOR_FOUR_SAMPLES };
    let surf_e = |e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Native, format!("render: surface: {e:?}"));
    if workers == 1 {
        let mut pxs = Vec::with_capacity(w as usize * h as usize);
        for y in 0..h { for x in 0..w { pxs.push(encode(scene, &prep, x, y, offs, scene.tile_jobs(x, y))?); } }
        return CpuSurface::from_pixels(dims, pxs).map_err(surf_e);
    }
    let (prep, enc, mut jobs, mut first) = (Arc::new(prep), Arc::new(encode), Vec::with_capacity(workers as usize), 0);
    for i in 0..workers {
        let rows = h / workers + u32::from(i < h % workers);
        let rng = first..first + rows;
        first += rows;
        let (sc, pr, en) = (scene.clone(), prep.clone(), enc.clone());
        jobs.push(move || -> Result<Vec<RgbaPixel>, ToolkitError> {
            let mut out = Vec::with_capacity(rng.len() * w as usize);
            for y in rng { for x in 0..w { out.push(en(&sc, &pr, x, y, offs, sc.tile_jobs(x, y))?); } }
            Ok(out)
        });
    }
    let strips = run_cpu_parallel(jobs).map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "render: worker panic"))?
        .into_iter().collect::<Result<Vec<_>, _>>()?;
    CpuSurface::from_pixels(dims, strips.concat()).map_err(surf_e)
}

pub(crate) fn render_vector_cpu(scene: &VectorScene) -> Result<CpuSurface, ToolkitError> {
    render_pixels(scene, |sc, pr, x, y, offs, cands| {
        if sc.compositing() == VectorCompositing::QuantizedLayers { return quantized_pixel(sc, pr, x, y, offs, cands); }
        let (lin, a, painted) = resolve_linear(sc, pr, x, y, offs, cands)?;
        if !painted { return Ok(sc.background()); }
        Ok(ProfiledColor::encode_output(lin, a, sc.output_profile()).color.to_pixel())
    })
}

pub fn render_vector_cpu_with_icc(scene: &VectorScene, output_profile: Arc<IccProfile>) -> Result<CpuSurface, ToolkitError> {
    let prof_e = |e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Io, format!("cpu icc vector: profile: {e:?}"));
    output_profile.admit_inverse_work(scene.dimensions().pixel_count()).map_err(prof_e)?;
    let mat = linear_to_xyz_d50_matrix(scene.output_profile());
    let ch = |v: f64| (v.clamp(0.0, 1.0) * f64::from(MAX_COLOR_CHANNEL)).round() as u8;
    render_pixels(scene, move |sc, pr, x, y, offs, cands| {
        let (lin, a) = if sc.compositing() == VectorCompositing::LinearSamples {
            let (l, a, _) = resolve_linear(sc, pr, x, y, offs, cands)?;
            (l, ch(a))
        } else {
            let w = quantized_pixel(sc, pr, x, y, offs, cands)?;
            (ProfiledColor::from_pixel(w, sc.output_profile()).linear_in(sc.output_profile()), w.alpha)
        };
        let xyz = mat.map(|r| r[0] * lin[0] + r[1] * lin[1] + r[2] * lin[2]);
        let [r, g, b] = output_profile.from_pcs_xyz(xyz).map_err(prof_e)?.channels.map(ch);
        Ok(RgbaPixel::new(r, g, b, a))
    })
}
