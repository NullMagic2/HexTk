//! Module: hex_toolkit.grid_layout
//! Purpose: Measure and allocate bounded integer grid tracks from owned requests.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::grid::{
    GridAttachment, GridAxis, GridBaselinePosition, GridChildId, GridSnapshot, MAX_GRID_SPACING,
};
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize, distribute_natural_allocation};
use std::collections::{BTreeMap, BTreeSet};

const MIN_CHILD_ALLOC: i64 = 1;
const GTK_GRID_NO_BASELINE: i64 = -1;

fn lerr(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, kind, msg) }
fn overflow() -> ToolkitError { lerr(ErrorKind::Overflow, "grid layout: arithmetic overflow") }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GridLayoutDirection { #[default] LeftToRight, RightToLeft }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridChildBaselines { pub minimum: u32, pub natural: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridChildRequest {
    pub id: GridChildId,
    pub width: RequestedSize,
    pub height: RequestedSize,
    pub horizontal_expand: bool,
    pub vertical_expand: bool,
    pub baselines: Option<GridChildBaselines>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridMeasurement {
    pub width: GridRequestedSize,
    pub height: GridRequestedSize,
    pub minimum_baseline: Option<u32>,
    pub natural_baseline: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridRequestedSize { minimum: u32, natural: u32 }

impl GridRequestedSize {
    pub const fn minimum(self) -> u32 { self.minimum }
    pub const fn natural(self) -> u32 { self.natural }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridTrackAllocation {
    pub index: i32,
    pub offset: i64,
    pub size: i64,
    pub empty: bool,
    pub baseline: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridChildAllocation {
    pub id: GridChildId,
    pub rect: PixelRect,
    pub baseline: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GridAllocation {
    pub bounds: PixelRect,
    pub baseline: Option<u32>,
    pub children: Vec<GridChildAllocation>,
    pub columns: Vec<GridTrackAllocation>,
    pub rows: Vec<GridTrackAllocation>,
}

#[derive(Clone)]
struct Child { request: GridChildRequest, attachment: GridAttachment, visible: bool, live: bool }

impl Child {
    fn span(&self, axis: GridAxis) -> (i32, u32) {
        match axis {
            GridAxis::Columns => (self.attachment.left(), self.attachment.width()),
            GridAxis::Rows => (self.attachment.top(), self.attachment.height()),
        }
    }
    fn size(&self, axis: GridAxis) -> RequestedSize {
        match axis { GridAxis::Columns => self.request.width, GridAxis::Rows => self.request.height }
    }
    fn expands(&self, axis: GridAxis) -> bool {
        match axis { GridAxis::Columns => self.request.horizontal_expand, GridAxis::Rows => self.request.vertical_expand }
    }
    fn participates(&self) -> bool { self.live && self.visible }
}

#[derive(Clone, Copy, Default)]
struct RawTrackRequest { minimum: u32, natural: u32 }

#[derive(Clone, Default)]
struct Track {
    request: RawTrackRequest,
    minimum_parts: Option<(u32, u32)>,
    natural_parts: Option<(u32, u32)>,
    expand: bool,
    empty: bool,
    need_expand: bool,
}

#[derive(Clone)]
struct AxisTracks {
    start: i32,
    axis: GridAxis,
    spacing: u32,
    homogeneous: bool,
    tracks: Vec<Track>,
    requisition_expand: Vec<bool>,
}

#[derive(Clone)]
pub struct GridLayout {
    baseline_row: i32,
    children: Vec<Child>,
    columns: AxisTracks,
    rows: AxisTracks,
    row_baselines: BTreeMap<i32, GridBaselinePosition>,
    measurement: GridMeasurement,
}

impl GridLayout {
    pub fn new(snap: &GridSnapshot, requests: &[GridChildRequest]) -> Result<Self, ToolkitError> {
        if snap.row_spacing > MAX_GRID_SPACING || snap.column_spacing > MAX_GRID_SPACING {
            return Err(lerr(ErrorKind::InvalidArgument, "grid layout: invalid spacing"));
        }
        let mut req_map = BTreeMap::new();
        for &r in requests {
            if req_map.insert(r.id, r).is_some() { return Err(lerr(ErrorKind::AlreadyAttached, "grid layout: duplicate child")); }
            if let Some(b) = r.baselines {
                if b.minimum > r.height.minimum() || b.natural > r.height.natural() {
                    return Err(lerr(ErrorKind::InvalidArgument, "grid layout: invalid baseline"));
                }
            }
        }
        let mut seen = BTreeSet::new();
        let mut children = Vec::with_capacity(snap.children.len());
        for c in &snap.children {
            if !seen.insert(c.id) { return Err(lerr(ErrorKind::AlreadyAttached, "grid layout: duplicate child")); }
            let request = req_map.remove(&c.id).ok_or_else(|| lerr(ErrorKind::NotFound, "grid layout: missing child request"))?;
            children.push(Child { request, attachment: c.attachment, visible: c.widget.is_visible(), live: !c.widget.is_destroyed() });
        }
        if !req_map.is_empty() { return Err(lerr(ErrorKind::NotFound, "grid layout: unknown child")); }
        let columns = AxisTracks::measure(GridAxis::Columns, snap.column_spacing, snap.column_homogeneous, &children, &snap.row_baselines)?;
        let rows = AxisTracks::measure(GridAxis::Rows, snap.row_spacing, snap.row_homogeneous, &children, &snap.row_baselines)?;
        let (width, _, _) = columns.sum(snap.baseline_row)?;
        let (height, minimum_baseline, natural_baseline) = rows.sum(snap.baseline_row)?;
        Ok(Self {
            baseline_row: snap.baseline_row,
            children, columns, rows,
            row_baselines: snap.row_baselines.clone(),
            measurement: GridMeasurement { width, height, minimum_baseline, natural_baseline },
        })
    }

    pub const fn measurement(&self) -> GridMeasurement { self.measurement }

    pub fn allocate_with_baseline(&self, bounds: PixelRect, dir: GridLayoutDirection, baseline: Option<u32>) -> Result<GridAllocation, ToolkitError> {
        if bounds.width() > MAX_PIXEL_COUNT || bounds.height() > MAX_PIXEL_COUNT { return Err(overflow()); }
        if baseline.is_some_and(|v| v > MAX_PIXEL_COUNT) { return Err(lerr(ErrorKind::InvalidArgument, "grid layout: invalid baseline")); }
        let columns = self.columns.allocate(bounds.width(), &self.row_baselines, &self.children, None)?;
        let rows = self.rows.allocate(bounds.height(), &self.row_baselines, &self.children, baseline.map(|v| (self.baseline_row, v)))?;
        let mut children = Vec::with_capacity(self.children.len());
        for c in self.children.iter().filter(|c| c.participates()) {
            let (mut x, w, _) = self.columns.child_allocation(c, &columns)?;
            let (y, h, bl) = self.rows.child_allocation(c, &rows)?;
            let w = nonnegative_size(w.max(MIN_CHILD_ALLOC))?;
            let h = nonnegative_size(h.max(MIN_CHILD_ALLOC))?;
            if dir == GridLayoutDirection::RightToLeft { x = i64::from(bounds.width()) - x - i64::from(w); }
            let ox = bounds.x().checked_add(x).ok_or_else(overflow)?;
            let oy = bounds.y().checked_add(y).ok_or_else(overflow)?;
            let rect = PixelRect::new(ox, oy, w, h).map_err(|_| overflow())?;
            children.push(GridChildAllocation { id: c.request.id, rect, baseline: bl });
        }
        Ok(GridAllocation { bounds, baseline, children, columns, rows })
    }
}

impl AxisTracks {
    fn measure(
        axis: GridAxis, spacing: u32, homogeneous: bool, children: &[Child],
        policies: &BTreeMap<i32, GridBaselinePosition>,
    ) -> Result<Self, ToolkitError> {
        let (mut start, mut end) = (i32::MAX, i32::MIN);
        for c in children {
            let (pos, span) = c.span(axis);
            start = start.min(pos);
            end = end.max(i32::try_from(i64::from(pos) + i64::from(span)).map_err(|_| overflow())?);
        }
        let count = if children.is_empty() { 0 } else { (i64::from(end) - i64::from(start)) as usize };
        if count == 0 { start = 0; }
        let mut res = Self {
            start, axis, spacing, homogeneous,
            tracks: vec![Track { empty: true, ..Track::default() }; count],
            requisition_expand: Vec::new(),
        };
        for c in children.iter().filter(|c| c.participates()) {
            let (pos, span) = c.span(axis);
            if span != 1 { continue; }
            let off = res.offset(pos);
            let t = &mut res.tracks[off];
            if c.expands(axis) { t.expand = true; }
            let sz = c.size(axis);
            if let Some(bl) = (axis == GridAxis::Rows).then_some(c.request.baselines).flatten() {
                extend_parts(&mut t.minimum_parts, bl.minimum, sz.minimum() - bl.minimum);
                extend_parts(&mut t.natural_parts, bl.natural, sz.natural() - bl.natural);
            } else {
                t.request.minimum = t.request.minimum.max(sz.minimum());
                t.request.natural = t.request.natural.max(sz.natural());
            }
        }
        for off in 0..res.tracks.len() {
            let policy = policies.get(&res.index(off)).copied().unwrap_or_default();
            let t = &mut res.tracks[off];
            if let (Some(min_p), Some(nat_p)) = (t.minimum_parts, t.natural_parts) {
                t.request.minimum = t.request.minimum.max(checked_add(min_p.0, min_p.1)?);
                t.request.natural = t.request.natural.max(checked_add(nat_p.0, nat_p.1)?);
                t.minimum_parts = Some(adjust_parts(min_p, t.request.minimum, policy)?);
                t.natural_parts = Some(adjust_parts(nat_p, t.request.natural, policy)?);
            }
        }
        res.homogenize();
        for c in children.iter().filter(|c| c.participates()) {
            let (pos, span) = c.span(axis);
            if span == 1 { continue; }
            let first = res.offset(pos);
            let last = first + span as usize;
            let sp = checked_mul(span - 1, spacing)?;
            let sz = c.size(axis);
            res.grow_span(first, last, sp, sz.minimum(), false)?;
            res.grow_span(first, last, sp, sz.natural(), true)?;
        }
        res.homogenize();
        res.requisition_expand = res.tracks.iter().map(|t| t.expand).collect();
        res.compute_expand_region(children, 0, res.tracks.len());
        Ok(res)
    }

    fn offset(&self, idx: i32) -> usize { (i64::from(idx) - i64::from(self.start)) as usize }
    fn index(&self, off: usize) -> i32 { (i64::from(self.start) + off as i64) as i32 }

    fn homogenize(&mut self) {
        if !self.homogeneous { return; }
        let min = self.tracks.iter().map(|t| t.request.minimum).max().unwrap_or(0);
        let nat = self.tracks.iter().map(|t| t.request.natural).max().unwrap_or(0);
        for t in &mut self.tracks { t.request.minimum = min; t.request.natural = nat; }
    }

    fn grow_span(&mut self, first: usize, last: usize, spacing: u32, req: u32, natural: bool) -> Result<(), ToolkitError> {
        let tracks = &mut self.tracks[first..last];
        let (mut total, mut expanders) = (spacing, 0u32);
        for t in tracks.iter() {
            total = checked_add(total, if natural { t.request.natural } else { t.request.minimum })?;
            if t.expand { expanders += 1; }
        }
        if total >= req { return Ok(()); }
        if self.homogeneous {
            let needed = (req - spacing).div_ceil(tracks.len() as u32);
            for t in tracks {
                let dst = if natural { &mut t.request.natural } else { &mut t.request.minimum };
                *dst = (*dst).max(needed);
            }
        } else {
            let force = expanders == 0;
            if force { expanders = tracks.len() as u32; }
            let mut extra = req - total;
            for t in tracks {
                if force || t.expand {
                    let share = extra / expanders;
                    let dst = if natural { &mut t.request.natural } else { &mut t.request.minimum };
                    *dst = checked_add(*dst, share)?;
                    extra -= share;
                    expanders -= 1;
                }
            }
        }
        Ok(())
    }

    fn compute_expand_region(&mut self, children: &[Child], first: usize, last: usize) -> (usize, u32) {
        for t in &mut self.tracks[first..last] { t.empty = true; t.expand = false; t.need_expand = false; }
        for c in children.iter().filter(|c| c.participates()) {
            let (pos, span) = c.span(self.axis);
            if span != 1 { continue; }
            let off = self.offset(pos);
            if off < first || off >= last { continue; }
            self.tracks[off].empty = false;
            self.tracks[off].expand |= c.expands(self.axis);
        }
        for c in children.iter().filter(|c| c.participates()) {
            let (pos, span) = c.span(self.axis);
            if span == 1 { continue; }
            let cf = self.offset(pos);
            let cl = cf + span as usize;
            let has_exp = self.tracks[cf..cl].iter().any(|t| t.expand);
            for off in cf..cl {
                if off >= last || cf + 1 < first { continue; }
                self.tracks[off].empty = false;
                if !has_exp && c.expands(self.axis) { self.tracks[off].need_expand = true; }
            }
        }
        let (mut nonempty, mut expand) = (0, 0);
        for t in &mut self.tracks[first..last] {
            t.expand |= t.need_expand;
            if !t.empty { nonempty += 1; }
            if t.expand { expand += 1; }
        }
        (nonempty, expand)
    }

    fn sum(&self, baseline_row: i32) -> Result<(GridRequestedSize, Option<u32>, Option<u32>), ToolkitError> {
        let (mut min, mut nat, mut nonempty) = (0i64, 0i64, 0usize);
        let (mut min_bl, mut nat_bl) = (None, None);
        for (off, t) in self.tracks.iter().enumerate() {
            if self.axis == GridAxis::Rows && self.index(off) == baseline_row {
                if let (Some(mp), Some(np)) = (t.minimum_parts, t.natural_parts) {
                    min_bl = Some(nonnegative_size(min + i64::from(mp.0))?);
                    nat_bl = Some(nonnegative_size(nat + i64::from(np.0))?);
                }
            }
            min += i64::from(t.request.minimum);
            nat += i64::from(t.request.natural);
            if !t.empty { nonempty += 1; min += i64::from(self.spacing); nat += i64::from(self.spacing); }
        }
        if nonempty > 0 { min -= i64::from(self.spacing); nat -= i64::from(self.spacing); }
        Ok((GridRequestedSize { minimum: nonnegative_size(min)?, natural: nonnegative_size(nat)? }, min_bl, nat_bl))
    }

    fn allocate(
        &self, total: u32, policies: &BTreeMap<i32, GridBaselinePosition>,
        children: &[Child], parent_bl: Option<(i32, u32)>,
    ) -> Result<Vec<GridTrackAllocation>, ToolkitError> {
        let mut working = self.clone();
        for (t, &exp) in working.tracks.iter_mut().zip(&self.requisition_expand) {
            t.expand = exp; t.empty = true; t.need_expand = false;
        }
        let aligned = parent_bl.and_then(|(row, bl)| {
            let off = i64::from(row) - i64::from(self.start);
            if self.axis != GridAxis::Rows || off < 0 || off >= self.tracks.len() as i64 { return None; }
            self.tracks[off as usize].minimum_parts.map(|p| (off as usize, bl, p.0))
        });
        let len = working.tracks.len();
        let (split, c1, e1, c2, e2, s1, s2) = if let Some((split, bl, above)) = aligned {
            let split_pos = i64::from(bl) - i64::from(above);
            let (c1, e1) = working.compute_expand_region(children, 0, split);
            let (c2, e2) = working.compute_expand_region(children, split, len);
            let (s1, s2) = if c2 > 0 {
                (split_pos - c1 as i64 * i64::from(self.spacing), i64::from(total) - split_pos - (c2 - 1) as i64 * i64::from(self.spacing))
            } else { (partition_size(total, c1, self.spacing), 0) };
            (split, c1, e1, c2, e2, s1, s2)
        } else {
            let (c, e) = working.compute_expand_region(children, 0, len);
            (len, c, e, 0, 0, partition_size(total, c, self.spacing), 0)
        };
        let mut sizes = vec![0i64; len];
        if working.homogeneous {
            let (mut share, mut rem) = (0, 0);
            if c1 > 0 { let a = signed_pixel(s1)?; share = a / c1 as i64; rem = a % c1 as i64; }
            if c2 > 0 {
                let a = signed_pixel(s2)?;
                let sh2 = a / c2 as i64;
                if sh2 < share || c1 == 0 { share = sh2; rem = a % c2 as i64; }
            }
            for (off, t) in working.tracks.iter().enumerate() {
                if t.empty { continue; }
                sizes[off] = share + i64::from(rem > 0);
                if rem > 0 { rem -= 1; }
            }
        } else {
            working.allocate_partition(0, split, c1, e1, s1, &mut sizes)?;
            working.allocate_partition(split, len, c2, e2, s2, &mut sizes)?;
        }
        let (mut offsets, mut baselines, mut pos) = (vec![0i64; len], vec![None; len], 0i64);
        for (off, t) in working.tracks.iter().enumerate() {
            if t.empty { continue; }
            baselines[off] = if let Some(p) = t.minimum_parts {
                let policy = policies.get(&working.index(off)).copied().unwrap_or_default();
                let spare = signed_pixel(sizes[off] - (i64::from(p.0) + i64::from(p.1)))?;
                Some(match policy {
                    GridBaselinePosition::Top => i64::from(p.0),
                    GridBaselinePosition::Center => i64::from(p.0) + spare / 2,
                    GridBaselinePosition::Bottom => sizes[off] - i64::from(p.1),
                })
            } else { None };
            if let Some((split, bl, above)) = aligned {
                if off == split {
                    let new_pos = i64::from(bl) - i64::from(above);
                    let shift = new_pos - pos;
                    for prev in 0..off { if !working.tracks[prev].empty { offsets[prev] += shift; } }
                    pos = new_pos;
                    baselines[off] = Some(i64::from(above));
                }
            }
            offsets[off] = pos;
            pos += sizes[off] + i64::from(self.spacing);
        }
        working.tracks.iter().enumerate().map(|(off, t)| Ok(GridTrackAllocation {
            index: self.index(off),
            offset: signed_pixel(offsets[off])?,
            size: signed_pixel(sizes[off])?,
            empty: t.empty,
            baseline: baselines[off].map(signed_pixel).transpose()?.filter(|&v| v != GTK_GRID_NO_BASELINE),
        })).collect()
    }

    fn allocate_partition(&self, first: usize, last: usize, count: usize, expanders: u32, avail: i64, sizes: &mut [i64]) -> Result<(), ToolkitError> {
        if count == 0 { return Ok(()); }
        let avail = signed_pixel(avail)?;
        let mut reqs = Vec::with_capacity(count);
        let mut min = 0;
        for t in self.tracks[first..last].iter().filter(|t| !t.empty) {
            min = checked_add(min, t.request.minimum)?;
            reqs.push(t.request);
        }
        let extra = signed_pixel(avail - i64::from(min))?.max(0);
        let surplus = distribute_raw_natural(extra, &mut reqs)?;
        let share = if expanders == 0 { 0 } else { surplus / i64::from(expanders) };
        let mut rem = if expanders == 0 { 0 } else { surplus % i64::from(expanders) };
        let mut cur = 0;
        for off in first..last {
            let t = &self.tracks[off];
            if t.empty { continue; }
            let r = reqs.get(cur).ok_or_else(overflow)?;
            sizes[off] = i64::from(r.minimum);
            cur += 1;
            if t.expand {
                sizes[off] = signed_pixel(sizes[off] + share)?;
                if rem > 0 { sizes[off] = signed_pixel(sizes[off] + 1)?; rem -= 1; }
            }
        }
        Ok(())
    }

    fn child_allocation(&self, c: &Child, allocs: &[GridTrackAllocation]) -> Result<(i64, i64, Option<i64>), ToolkitError> {
        let (pos, span) = c.span(self.axis);
        let first = self.offset(pos);
        let mut size = i64::from(checked_mul(span - 1, self.spacing)?);
        for t in &allocs[first..first + span as usize] { size = signed_pixel(size + t.size)?; }
        let bl = if self.axis == GridAxis::Rows && span == 1 { allocs[first].baseline } else { None };
        Ok((allocs[first].offset, size, bl))
    }
}

fn extend_parts(parts: &mut Option<(u32, u32)>, above: u32, below: u32) {
    *parts = Some(match *parts { Some(p) => (p.0.max(above), p.1.max(below)), None => (above, below) });
}

fn adjust_parts(p: (u32, u32), size: u32, policy: GridBaselinePosition) -> Result<(u32, u32), ToolkitError> {
    let spare = size - checked_add(p.0, p.1)?;
    Ok(match policy {
        GridBaselinePosition::Top => (p.0, checked_add(p.1, spare)?),
        GridBaselinePosition::Center => (checked_add(p.0, spare / 2)?, checked_add(p.1, spare / 2)?),
        GridBaselinePosition::Bottom => (checked_add(p.0, spare)?, p.1),
    })
}

fn partition_size(total: u32, count: usize, spacing: u32) -> i64 {
    if count == 0 { i64::from(total) } else { i64::from(total) - (count - 1) as i64 * i64::from(spacing) }
}

fn distribute_raw_natural(mut extra: i64, reqs: &mut [RawTrackRequest]) -> Result<i64, ToolkitError> {
    if reqs.iter().all(|r| r.natural >= r.minimum) {
        let mut val = reqs.iter().map(|r| RequestedSize::new(r.minimum, r.natural).map_err(|_| overflow())).collect::<Result<Vec<_>, _>>()?;
        let rem = distribute_natural_allocation(nonnegative_size(extra)?, &mut val).map_err(|_| overflow())?;
        for (r, a) in reqs.iter_mut().zip(val) { r.minimum = a.minimum(); }
        return Ok(i64::from(rem));
    }
    let mut order: Vec<_> = (0..reqs.len()).collect();
    order.sort_by_key(|&i| ((i64::from(reqs[i].natural) - i64::from(reqs[i].minimum)).max(0), i));
    for (pos, &idx) in order.iter().enumerate() {
        if extra == 0 { break; }
        let rem = (reqs.len() - pos) as i64;
        let share = (extra + rem - 1) / rem;
        let r = &mut reqs[idx];
        let amount = share.min(i64::from(r.natural) - i64::from(r.minimum));
        r.minimum = nonnegative_size(i64::from(r.minimum) + amount)?;
        extra = signed_pixel(extra - amount)?;
    }
    Ok(extra)
}

fn signed_pixel(v: i64) -> Result<i64, ToolkitError> {
    if v < i64::from(i32::MIN) || v > i64::from(i32::MAX) { Err(overflow()) } else { Ok(v) }
}

fn nonnegative_size(v: i64) -> Result<u32, ToolkitError> {
    if v < 0 || v > i64::from(MAX_PIXEL_COUNT) { Err(overflow()) } else { Ok(v as u32) }
}

fn checked_add(a: u32, b: u32) -> Result<u32, ToolkitError> {
    let v = a.checked_add(b).ok_or_else(overflow)?;
    if v > MAX_PIXEL_COUNT { Err(overflow()) } else { Ok(v) }
}

fn checked_mul(a: u32, b: u32) -> Result<u32, ToolkitError> {
    let v = a.checked_mul(b).ok_or_else(overflow)?;
    if v > MAX_PIXEL_COUNT { Err(overflow()) } else { Ok(v) }
}
