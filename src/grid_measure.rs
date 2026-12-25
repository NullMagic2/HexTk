//! Contextual grid measurement and allocation orchestration.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::grid::{Grid, GridAxis, GridChildId, GridSnapshot};
use crate::grid_layout::{
    GridAllocation, GridChildBaselines, GridChildRequest, GridLayout, GridLayoutDirection,
    GridMeasurement, GridRequestedSize, GridTrackAllocation,
};
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::widget::WidgetState;
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAlignment, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection,
    WidgetLayoutProperties, adjust_content_constraint, adjust_request_clamped,
    validate_layout_extent, vote_request_mode,
};
use std::collections::BTreeMap;

pub use crate::widget_layout::WidgetRequestMode as GridRequestMode;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridChildMeasureSpec {
    pub id: GridChildId,
    pub mode: GridRequestMode,
    pub horizontal_expand: bool,
    pub vertical_expand: bool,
    pub direction: WidgetLayoutDirection,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridMeasureQuery { pub id: GridChildId, pub axis: GridAxis, pub mode: GridRequestMode, pub for_size: Option<u32> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridChildMeasurement { pub size: RequestedSize, pub baselines: Option<GridChildBaselines> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridAxisMeasurement {
    pub mode: GridRequestMode,
    pub axis: GridAxis,
    pub size: GridRequestedSize,
    pub minimum_baseline: Option<u32>,
    pub natural_baseline: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GridMeasuredAllocation {
    pub mode: GridRequestMode,
    pub measurement: GridMeasurement,
    pub requests: Vec<GridChildRequest>,
    pub allocation: GridAllocation,
}

struct CapturedChild { spec: GridChildMeasureSpec, properties: WidgetLayoutProperties, participates: bool }

pub struct GridMeasureContext {
    snapshot: GridSnapshot,
    children: Vec<CapturedChild>,
    mode: GridRequestMode,
    direction: GridLayoutDirection,
}

fn overflow() -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "grid measure: arithmetic overflow") }

impl GridMeasureContext {
    pub fn new(grid: &Grid, specs: &[GridChildMeasureSpec], direction: GridLayoutDirection) -> Result<Self, ToolkitError> {
        let snapshot = grid.snapshot();
        let mut caps = BTreeMap::new();
        for spec in specs {
            if caps.insert(spec.id, *spec).is_some() {
                return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::AlreadyAttached, "grid measure: duplicate child"));
            }
        }
        let mut children = Vec::with_capacity(snapshot.children.len());
        for child in &snapshot.children {
            let spec = caps.remove(&child.id)
                .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "grid measure: missing child"))?;
            children.push(CapturedChild {
                spec,
                properties: child.widget.layout_properties(),
                participates: child.widget.is_visible() && !child.widget.is_destroyed(),
            });
        }
        if !caps.is_empty() {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "grid measure: unknown child"));
        }
        let mode = vote_request_mode(children.iter().map(|c| c.spec.mode));
        Ok(Self { snapshot, children, mode, direction })
    }

    pub(crate) fn child_widget(&self, id: GridChildId) -> Result<WidgetState, ToolkitError> {
        self.snapshot.children.iter().find(|c| c.id == id).map(|c| c.widget.clone())
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "grid measure: unknown child"))
    }

    pub const fn request_mode(&self) -> GridRequestMode { self.mode }

    pub fn measure(
        &self, axis: GridAxis, for_size: Option<u32>, allocated_baseline: Option<u32>,
        cb: &mut impl FnMut(&GridMeasureQuery) -> Result<GridChildMeasurement, ToolkitError>,
    ) -> Result<GridAxisMeasurement, ToolkitError> {
        validate_layout_extent(for_size, "grid measure: arithmetic overflow")?;
        validate_layout_extent(allocated_baseline, "grid measure: arithmetic overflow")?;
        let mut op = Operation::new(self, cb)?;
        let dependent = matches!((self.mode, axis), (GridRequestMode::HeightForWidth, GridAxis::Rows) | (GridRequestMode::WidthForHeight, GridAxis::Columns));
        if dependent {
            let opp = opposite_axis(axis);
            op.run_pass(opp, None)?;
            let partial = op.layout()?;
            let extent = for_size.unwrap_or(0).max(axis_request(partial.measurement(), opp).minimum());
            let alloc = partial.allocate_with_baseline(axis_bounds(opp, extent)?, self.direction, allocated_baseline)?;
            let constraints = op.constraints(opp, &alloc)?;
            op.run_pass(axis, Some(&constraints))?;
        } else {
            op.run_pass(axis, None)?;
        }
        let m = op.layout()?.measurement();
        let rows = axis == GridAxis::Rows;
        Ok(GridAxisMeasurement {
            mode: self.mode, axis, size: axis_request(m, axis),
            minimum_baseline: m.minimum_baseline.filter(|_| rows),
            natural_baseline: m.natural_baseline.filter(|_| rows),
        })
    }

    pub fn allocate(
        &self, bounds: PixelRect, baseline: Option<u32>,
        cb: &mut impl FnMut(&GridMeasureQuery) -> Result<GridChildMeasurement, ToolkitError>,
    ) -> Result<GridMeasuredAllocation, ToolkitError> {
        validate_layout_extent(Some(bounds.width()), "grid measure: arithmetic overflow")?;
        validate_layout_extent(Some(bounds.height()), "grid measure: arithmetic overflow")?;
        validate_layout_extent(baseline, "grid measure: arithmetic overflow")?;
        let first = if self.mode == GridRequestMode::WidthForHeight { GridAxis::Rows } else { GridAxis::Columns };
        let mut op = Operation::new(self, cb)?;
        op.run_pass(first, None)?;
        let extent = if first == GridAxis::Columns { bounds.width() } else { bounds.height() };
        let alloc = op.layout()?.allocate_with_baseline(axis_bounds(first, extent)?, self.direction, baseline)?;
        let constraints = op.constraints(first, &alloc)?;
        op.run_pass(opposite_axis(first), Some(&constraints))?;
        let layout = op.layout()?;
        let allocation = layout.allocate_with_baseline(bounds, self.direction, baseline)?;
        Ok(GridMeasuredAllocation { mode: self.mode, measurement: layout.measurement(), requests: op.requests, allocation })
    }

    fn empty_requests(&self) -> Result<Vec<GridChildRequest>, ToolkitError> {
        let zero = RequestedSize::new(0, 0)?;
        let exp = |c: &CapturedChild, axis, auto| c.participates && c.properties.expansion(axis).resolve(auto);
        Ok(self.children.iter().map(|c| GridChildRequest {
            id: c.spec.id, width: zero, height: zero, baselines: None,
            horizontal_expand: exp(c, WidgetLayoutAxis::Horizontal, c.spec.horizontal_expand),
            vertical_expand: exp(c, WidgetLayoutAxis::Vertical, c.spec.vertical_expand),
        }).collect())
    }
}

struct Operation<'a, F> {
    context: &'a GridMeasureContext,
    callback: &'a mut F,
    cache: BTreeMap<(GridChildId, bool, Option<u32>), GridChildMeasurement>,
    requests: Vec<GridChildRequest>,
}

impl<'a, F: FnMut(&GridMeasureQuery) -> Result<GridChildMeasurement, ToolkitError>> Operation<'a, F> {
    fn new(context: &'a GridMeasureContext, callback: &'a mut F) -> Result<Self, ToolkitError> {
        Ok(Self { context, callback, cache: BTreeMap::new(), requests: context.empty_requests()? })
    }
    fn layout(&self) -> Result<GridLayout, ToolkitError> { GridLayout::new(&self.context.snapshot, &self.requests) }

    fn run_pass(&mut self, axis: GridAxis, constraints: Option<&[Option<u32>]>) -> Result<(), ToolkitError> {
        for nonspanning in [true, false] {
            for i in 0..self.context.children.len() {
                if !self.context.children[i].participates { continue; }
                let att = self.context.snapshot.children[i].attachment;
                let span = if axis == GridAxis::Columns { att.width() } else { att.height() };
                if (span == 1) != nonspanning { continue; }
                let m = self.query(i, axis, constraints.and_then(|v| v[i]))?;
                match axis {
                    GridAxis::Columns => self.requests[i].width = m.size,
                    GridAxis::Rows => { self.requests[i].height = m.size; self.requests[i].baselines = m.baselines; }
                }
            }
        }
        Ok(())
    }

    fn query(&mut self, index: usize, axis: GridAxis, for_size: Option<u32>) -> Result<GridChildMeasurement, ToolkitError> {
        let (spec, props) = (self.context.children[index].spec, self.context.children[index].properties);
        let for_size = for_size.filter(|_| spec.mode != GridRequestMode::ConstantSize);
        let key = (spec.id, axis == GridAxis::Rows, for_size);
        if let Some(m) = self.cache.get(&key) { return Ok(*m); }
        let content_c = match for_size {
            Some(ext) => {
                let opp = opposite_axis(axis);
                let req = self.query(index, opp, None)?.size;
                Some(adjust_content_constraint(props, widget_axis(opp), spec.direction, req, ext, ErrorKind::InvalidArgument, "grid measure: negative constraint")?)
            }
            None => None,
        };
        let raw = (self.callback)(&GridMeasureQuery { id: spec.id, axis, mode: spec.mode, for_size: content_c })?;
        let size = adjust_request_clamped(props, widget_axis(axis), raw.size, "grid measure: arithmetic overflow")?;
        let baselines = adjust_baselines(axis, props, raw.baselines, raw.size, size)?;
        let m = GridChildMeasurement { size, baselines };
        self.cache.insert(key, m);
        Ok(m)
    }

    fn constraints(&self, axis: GridAxis, alloc: &GridAllocation) -> Result<Vec<Option<u32>>, ToolkitError> {
        let (tracks, spacing) = if axis == GridAxis::Columns { (&alloc.columns, self.context.snapshot.column_spacing) } else { (&alloc.rows, self.context.snapshot.row_spacing) };
        let mut res = vec![None; self.context.children.len()];
        for (i, c) in self.context.children.iter().enumerate() {
            if !c.participates { continue; }
            let att = self.context.snapshot.children[i].attachment;
            let (pos, span) = if axis == GridAxis::Columns { (att.left(), att.width()) } else { (att.top(), att.height()) };
            let ext = raw_span_extent(tracks, pos, span, spacing)?;
            if ext != i64::from(NO_WIDGET_BASELINE) || opposite_axis(axis) != GridAxis::Rows {
                res[i] = Some(u32::try_from(ext).map_err(|_| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "grid measure: negative constraint"))?);
            }
        }
        Ok(res)
    }
}

fn adjust_baselines(axis: GridAxis, props: WidgetLayoutProperties, baselines: Option<GridChildBaselines>, raw: RequestedSize, adj: RequestedSize) -> Result<Option<GridChildBaselines>, ToolkitError> {
    let unsup = || ToolkitError::new(ErrorDomain::Layout, ErrorKind::Unsupported, "grid measure: unsupported baseline");
    if axis != GridAxis::Rows || props.vertical_alignment_with_baseline() != WidgetAlignment::Baseline { return Ok(None); }
    let Some(b) = baselines else { return Ok(None); };
    if b.minimum > raw.minimum() || b.natural > raw.natural() { return Err(unsup()); }
    let b = props.adjust_baseline_request(WidgetBaselines { minimum: b.minimum as i32, natural: b.natural as i32 })?;
    if b.minimum == NO_WIDGET_BASELINE && b.natural == NO_WIDGET_BASELINE { return Ok(None); }
    let (min, nat) = (u32::try_from(b.minimum).map_err(|_| unsup())?, u32::try_from(b.natural).map_err(|_| unsup())?);
    if min > adj.minimum() || nat > adj.natural() { return Err(unsup()); }
    Ok(Some(GridChildBaselines { minimum: min, natural: nat }))
}

fn raw_span_extent(tracks: &[GridTrackAllocation], pos: i32, span: u32, spacing: u32) -> Result<i64, ToolkitError> {
    let start = tracks.first().ok_or_else(overflow)?.index;
    let first = usize::try_from(i64::from(pos) - i64::from(start)).map_err(|_| overflow())?;
    let last = first.checked_add(span as usize).ok_or_else(overflow)?;
    let slice = tracks.get(first..last).ok_or_else(overflow)?;
    let extent = i64::from(span - 1) * i64::from(spacing) + slice.iter().map(|t| t.size).sum::<i64>();
    if extent < i64::from(i32::MIN) || extent > i64::from(MAX_PIXEL_COUNT) { return Err(overflow()); }
    Ok(extent)
}

fn widget_axis(a: GridAxis) -> WidgetLayoutAxis { match a { GridAxis::Columns => WidgetLayoutAxis::Horizontal, GridAxis::Rows => WidgetLayoutAxis::Vertical } }
fn opposite_axis(a: GridAxis) -> GridAxis { match a { GridAxis::Columns => GridAxis::Rows, GridAxis::Rows => GridAxis::Columns } }
fn axis_request(m: GridMeasurement, a: GridAxis) -> GridRequestedSize { match a { GridAxis::Columns => m.width, GridAxis::Rows => m.height } }
fn axis_bounds(a: GridAxis, ext: u32) -> Result<PixelRect, ToolkitError> {
    let (w, h) = if a == GridAxis::Columns { (ext, 0) } else { (0, ext) };
    PixelRect::new(0, 0, w, h).map_err(|_| overflow())
}
