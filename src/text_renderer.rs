//! Device-space text masks shared by widgets, the GPU atlas and vector scenes.
//!
//! Placement follows GTK 4.22's gsk_gpu_node_processor_add_glyph_node:
//! https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.4/gsk/gpu/gskgpunodeprocessor.c
//! The outline fitter and signed-area scan converter here are native Rust.
//! No display connection, native font library or monitor stripe order is needed.

use crate::geometry::PixelRect;
use crate::vector_path::{FlattenedPath, PathCoverageMask};
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::{
        Arc, OnceLock, PoisonError, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

const MASK_CACHE_SHARDS: usize = 16;
const MASK_SHARD_MAX_BYTES: usize = 1024 * 1024;
const MASK_SHARD_MAX_ENTRIES: usize = 2048;
const PARALLEL_GLYPH_THRESHOLD: usize = 64;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct Key {
    shape: u64,
    scale: [u64; 2],
    phase: [u8; 2],
    coverage: PathCoverageMask,
}

pub(crate) struct Mask {
    pub id: u64,
    pub coverage: Arc<[u8]>,
    bounds: PixelRect,
}

#[derive(Default)]
struct Cache {
    masks: HashMap<Key, Arc<Mask>>,
    bytes: usize,
}

fn mask_cache_shards() -> &'static [RwLock<Cache>; MASK_CACHE_SHARDS] {
    static SHARDS: OnceLock<[RwLock<Cache>; MASK_CACHE_SHARDS]> = OnceLock::new();
    SHARDS.get_or_init(|| std::array::from_fn(|_| RwLock::new(Cache::default())))
}

fn mask_shard_index(key: &Key) -> usize {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    (hasher.finish() as usize) & (MASK_CACHE_SHARDS - 1)
}

/// Returns total cached glyph masks across all concurrent shards (diagnostic helper).
pub fn cached_glyph_mask_count() -> usize {
    mask_cache_shards()
        .iter()
        .map(|shard| shard.read().unwrap_or_else(PoisonError::into_inner).masks.len())
        .sum()
}

// Round in physical pixels, including for negative coordinates and the carry
// from phase 3 to phase 0. The cache and the actual raster use the same phase.
fn place(value: f64, whole: bool) -> (i64, u8) {
    let steps = if whole { 1.0 } else { 4.0 };
    let value = (value * steps + 0.5).floor() / steps;
    (value.floor() as i64, ((value - value.floor()) * 4.0) as u8)
}

fn glyph_key(
    path: &FlattenedPath,
    [sx, sy, dx, dy]: [f64; 4],
) -> Option<(i64, i64, Key, usize)> {
    let origin = path.glyph_origin?;
    let binary = path.coverage_mask() == PathCoverageMask::Center;
    let (x, px) = place(origin.x() * sx + dx, binary);
    let (y, py) = place(origin.y() * sy + dy, binary || path.glyph_hinted);
    let key = Key {
        shape: path.glyph_shape,
        scale: [sx.to_bits(), sy.to_bits()],
        phase: [px, py],
        coverage: path.coverage_mask(),
    };
    let shard_idx = if key.shape != 0 { mask_shard_index(&key) } else { 0 };
    Some((x, y, key, shard_idx))
}

fn place_mask(x: i64, y: i64, mask: Arc<Mask>) -> Option<(PixelRect, Arc<Mask>)> {
    let b = mask.bounds;
    let area = PixelRect::new(
        x.checked_add(b.x())?,
        y.checked_add(b.y())?,
        b.width(),
        b.height(),
    )
    .ok()?;
    Some((area, mask))
}

fn rasterize_glyph(
    path: &FlattenedPath,
    [sx, sy]: [f64; 2],
    key: Key,
    shard_idx: usize,
) -> Option<Arc<Mask>> {
    let origin = path.glyph_origin?;
    let [px, py] = key.phase;
    let mut points: Vec<_> = path
        .points()
        .iter()
        .map(|p| {
            [
                (p.x() - origin.x()) * sx + f64::from(px) * 0.25,
                (p.y() - origin.y()) * sy + f64::from(py) * 0.25,
            ]
        })
        .collect();
    if path.glyph_hinted || key.coverage == PathCoverageMask::Center {
        fit_vertical(path, &mut points);
    }
    let mask = Arc::new(scan(path, &points)?);
    if key.shape != 0 {
        let mut cache = mask_cache_shards()[shard_idx]
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if cache.bytes + mask.coverage.len() > MASK_SHARD_MAX_BYTES
            || cache.masks.len() >= MASK_SHARD_MAX_ENTRIES
        {
            cache.masks.clear();
            cache.bytes = 0;
        }
        cache.bytes += mask.coverage.len();
        cache.masks.insert(key, mask.clone());
    }
    Some(mask)
}

pub(crate) fn glyph(
    path: &FlattenedPath,
    transform: [f64; 4],
) -> Option<(PixelRect, Arc<Mask>)> {
    let (x, y, key, shard_idx) = glyph_key(path, transform)?;
    let known = if key.shape != 0 {
        mask_cache_shards()[shard_idx]
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .masks
            .get(&key)
            .cloned()
    } else {
        None
    };
    let mask = match known {
        Some(mask) => mask,
        None => rasterize_glyph(path, [transform[0], transform[1]], key, shard_idx)?,
    };
    place_mask(x, y, mask)
}

/// Rasterizes only cache-missed glyph outlines into the shared sharded mask cache in parallel.
pub(crate) fn prewarm_glyph_masks(
    paths: &[Arc<FlattenedPath>],
    transform: [f64; 4],
) -> Vec<Option<(PixelRect, Arc<Mask>)>> {
    let mut results = vec![None; paths.len()];
    let mut misses: Vec<usize> = Vec::new();
    let shards = mask_cache_shards();
    for (idx, path) in paths.iter().enumerate() {
        let Some((x, y, key, shard_idx)) = glyph_key(path, transform) else {
            continue;
        };
        if key.shape != 0 {
            let known = shards[shard_idx]
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .masks
                .get(&key)
                .cloned();
            if let Some(mask) = known {
                results[idx] = place_mask(x, y, mask);
                continue;
            }
        }
        misses.push(idx);
    }
    if misses.is_empty() {
        return results;
    }
    let workers = crate::concurrency::cpu_pool_workers();
    if misses.len() < PARALLEL_GLYPH_THRESHOLD || workers <= 1 {
        for idx in misses {
            results[idx] = glyph(&paths[idx], transform);
        }
        return results;
    }
    let worker_count = workers.min(misses.len());
    let chunk_size = misses.len().div_ceil(worker_count);
    let jobs: Vec<_> = misses
        .chunks(chunk_size)
        .map(|chunk| {
            let batch: Vec<(usize, Arc<FlattenedPath>)> =
                chunk.iter().map(|&idx| (idx, paths[idx].clone())).collect();
            move || -> Vec<(usize, Option<(PixelRect, Arc<Mask>)>)> {
                batch
                    .into_iter()
                    .map(|(idx, p)| (idx, glyph(&p, transform)))
                    .collect()
            }
        })
        .collect();
    if let Ok(batches) = crate::concurrency::run_cpu_parallel(jobs) {
        for batch in batches {
            for (idx, item) in batch {
                results[idx] = item;
            }
        }
    } else {
        for idx in misses {
            results[idx] = glyph(&paths[idx], transform);
        }
    }
    results
}

// Fit only the outer heights of connected bands. Counters and strokes share
// the same affine map. Detached marks keep a clear row even at small sizes.
fn fit_vertical(path: &FlattenedPath, points: &mut [[f64; 2]]) {
    let mut bands: Vec<_> = path
        .contours()
        .iter()
        .filter_map(|c| {
            let start = c.first_point();
            let ys = &points[start..start + c.point_count()];
            let y = ys.first()?[1];
            Some(
                ys.iter()
                    .fold((y, y), |(a, b), p| (a.min(p[1]), b.max(p[1]))),
            )
        })
        .collect();
    bands.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut count = 0;
    for index in 0..bands.len() {
        let band = bands[index];
        if count != 0 && band.0 <= bands[count - 1].1 {
            bands[count - 1].1 = bands[count - 1].1.max(band.1);
        } else {
            bands[count] = band;
            count += 1;
        }
    }
    bands.truncate(count);
    // Fit the main body first and move detached marks away from it.
    let Some((main, _)) = bands
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
    else {
        return;
    };
    let mut fitted: Vec<_> = bands
        .iter()
        .map(|&(a, b)| {
            let top = a.round();
            (top, b.round().max(top + 1.0))
        })
        .collect();
    for i in (0..main).rev() {
        let shift = (fitted[i].1 + 1.0 - fitted[i + 1].0).max(0.0);
        fitted[i].0 -= shift;
        fitted[i].1 -= shift;
    }
    for i in main + 1..fitted.len() {
        let shift = (fitted[i - 1].1 + 1.0 - fitted[i].0).max(0.0);
        fitted[i].0 += shift;
        fitted[i].1 += shift;
    }
    for p in points {
        let i = bands.partition_point(|b| b.1 < p[1]);
        let (a, b) = bands[i];
        let (top, bottom) = fitted[i];
        if b > a {
            p[1] = top + (p[1] - a) / (b - a) * (bottom - top);
        }
    }
}

// Integral of clamp(x, 0, 1). Its difference at the endpoints of a sloping
// edge gives the exact fraction of the pixel to the right of that edge.
fn ramp(x: f64) -> f64 {
    if x <= 0.0 {
        0.0
    } else if x < 1.0 {
        x * x * 0.5
    } else {
        x - 0.5
    }
}

fn edge(rows: &mut [f64], stride: usize, a: [f64; 2], b: [f64; 2]) {
    if a[1] == b[1] {
        return;
    }
    let (a, b, sign) = if a[1] < b[1] {
        (a, b, 1.0)
    } else {
        (b, a, -1.0)
    };
    let slope = (b[0] - a[0]) / (b[1] - a[1]);
    for row in a[1].floor() as usize..b[1].ceil() as usize {
        let y0 = a[1].max(row as f64);
        let y1 = b[1].min(row as f64 + 1.0);
        let x0 = a[0] + (y0 - a[1]) * slope;
        let x1 = a[0] + (y1 - a[1]) * slope;
        let (lo, hi) = (x0.min(x1), x0.max(x1));
        let delta = sign * (y1 - y0);
        let line = &mut rows[row * stride..(row + 1) * stride];
        let first = (lo.floor() as usize).min(stride);
        let end = (hi.ceil() as usize).min(stride);
        let mut last = 0.0;
        for (col, cell) in line.iter_mut().enumerate().take(end).skip(first) {
            let right = col as f64 + 1.0;
            let area = if hi - lo < 1e-8 {
                (right - lo).clamp(0.0, 1.0)
            } else {
                (ramp(right - lo) - ramp(right - hi)) / (hi - lo)
            };
            *cell += delta * (area - last);
            last = area;
        }
        if end < stride {
            line[end] += delta * (1.0 - last);
        }
    }
}

// Steepen the antialiased edge around half coverage, without sampling neighbours.
// Complementary coverages still sum to one, so a stem keeps its nominal width.
fn edge_contrast(t: f64) -> f64 {
    t + 0.4 * t * (1.0 - t) * (2.0 * t - 1.0)
}

fn scan(path: &FlattenedPath, points: &[[f64; 2]]) -> Option<Mask> {
    let mut min = *points.first()?;
    let mut max = min;
    for p in points {
        for i in 0..2 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    let [x, y] = min.map(f64::floor);
    let width = (max[0].ceil() - x) as usize;
    let height = (max[1].ceil() - y) as usize;
    let len = width.checked_mul(height)?;
    if len == 0 || len > 1024 * 1024 {
        return None;
    }
    let bounds = PixelRect::new(x as i64, y as i64, width as u32, height as u32).ok()?;
    let mut rows = vec![0.0; len];
    let local = |p: [f64; 2]| [p[0] - x, p[1] - y];
    for c in path.contours() {
        let start = c.first_point();
        let vertices = &points[start..start + c.point_count()];
        if let Some(&last) = vertices.last() {
            let mut a = local(last);
            for &p in vertices {
                let b = local(p);
                edge(&mut rows, width, a, b);
                a = b;
            }
        }
    }
    let mut coverage = Vec::with_capacity(len);
    for row in rows.chunks_exact(width) {
        let mut ink = 0.0;
        for &change in row {
            ink += change;
            let area = ink.abs().min(1.0);
            let alpha = match path.coverage_mask() {
                PathCoverageMask::Area => edge_contrast(area),
                PathCoverageMask::Center => area.round(),
                PathCoverageMask::Subpixel(_) => area,
            };
            coverage.push((alpha * 255.0).round() as u8);
        }
    }
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    Some(Mask {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        bounds,
        coverage: coverage.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector_path::{PathBuilder, PathCommand, PathPoint};
    fn outline(boxes: &[[f64; 4]]) -> FlattenedPath {
        let mut builder = PathBuilder::new();
        for &[x, y, r, b] in boxes {
            let p = |a, b| PathPoint::new(a, b).unwrap();
            for cmd in [
                PathCommand::Move(p(x, y)),
                PathCommand::Line(p(r, y)),
                PathCommand::Line(p(r, b)),
                PathCommand::Line(p(x, b)),
                PathCommand::Close,
            ] {
                builder.push(cmd).unwrap();
            }
        }
        let mut path = builder.snapshot().flatten(Default::default()).unwrap();
        path.glyph_origin = Some(PathPoint::new(0.0, 0.0).unwrap());
        path
    }

    #[test]
    fn phase_uses_physical_quarters_and_hinted_rows() {
        assert_eq!(place(-0.125, false), (0, 0));
        assert_eq!(place(-0.2, false), (-1, 3));
        assert_eq!(place(0.875, false), (1, 0));
        assert_eq!(place(1.25, true), (1, 0));
    }

    #[test]
    fn glyph_masks_use_physical_resolution_in_both_render_paths() {
        let mut p = outline(&[[0.0, 0.0, 1.0, 1.0]]);
        p.glyph_shape = u64::MAX;
        let path = Arc::new(p);
        for scale in [1.0, 1.25, 2.0, 4.0] {
            let transform = [scale, scale, 0.0, 0.0];
            let (area, mask) = glyph(&path, transform).unwrap();
            assert_eq!(area.width(), scale.ceil() as u32);
            assert_eq!(area.height(), scale.ceil() as u32);
            let batch = prewarm_glyph_masks(std::slice::from_ref(&path), transform);
            let (rect, cached) = batch[0].as_ref().unwrap();
            assert_eq!(area, *rect);
            assert!(Arc::ptr_eq(&mask, cached));
            if scale == 1.25 {
                assert_eq!(mask.coverage[0], 255);
                assert!((1..64).contains(&mask.coverage[1]));
            } else {
                assert!(mask.coverage.iter().all(|&v| v == 255));
            }
        }
    }

    #[test]
    fn text_contrast_preserves_stem_width_and_fractional_edges() {
        let p = outline(&[[0.0, 0.0, 1.0, 1.0]]);
        let transform = [1.0, 1.0, 0.25, 0.0];
        let (_, sharp) = glyph(&p, transform).unwrap();
        let [left, right] = *sharp.coverage else { panic!("expected a two-pixel stem") };
        assert!(left > 191 && left < 255);
        assert!(right < 64 && right > 0);
        assert_eq!(u16::from(left) + u16::from(right), 255);
        for t in [0.0, 0.5, 1.0] {
            assert_eq!(edge_contrast(t), t);
        }
        let rgb = outline(&[[0.0, 0.0, 1.0, 1.0]]).with_coverage_mask(PathCoverageMask::Subpixel(
            crate::vector_path::PathSubpixelOrder::Rgb,
        ));
        assert_eq!(&*glyph(&rgb, transform).unwrap().1.coverage, &[191, 64]);
        let mono = p.with_coverage_mask(PathCoverageMask::Center);
        let (_, binary) = glyph(&mono, transform).unwrap();
        assert_eq!(&*binary.coverage, &[255]);
    }

    #[test]
    fn detached_marks_clear_the_body_at_fractional_scales() {
        for base in [0.0, 3.36] {
            let mut p = outline(&[[0.0, -7.50, 1.35, base], [0.0, -10.32, 1.35, -8.75]]);
            p.glyph_hinted = true;
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 4.0] {
                let (rect, m) = glyph(&p, [scale, scale, 0.0, 0.25]).unwrap();
                let rows: Vec<_> = m
                    .coverage
                    .chunks(rect.width() as usize)
                    .map(|r| r.iter().any(|v| *v > 0))
                    .collect();
                assert_eq!(rows.first(), Some(&true));
                assert_eq!(rows.last(), Some(&true));
                assert!(rows.contains(&false));
                assert_eq!(rect.bottom(), (base * scale).round() as i64);
            }
        }
    }

    #[test]
    fn counters_cancel_and_edges_keep_fractional_ink() {
        let p = outline(&[[0.0, 0.0, 3.0, 3.0], [1.0, 2.0, 2.0, 1.0]]);
        let (_, m) = glyph(&p, [1.0, 1.0, 0.0, 0.0]).unwrap();
        assert_eq!(&*m.coverage, &[255, 255, 255, 255, 0, 255, 255, 255, 255]);
        let mut row = [0.0; 2];
        edge(&mut row, 2, [0.0, 0.0], [2.0, 1.0]);
        assert_eq!(row, [0.25, 0.5]);
    }
}
