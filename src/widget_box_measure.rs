//! Contextual WidgetBox measurement and allocation orchestration.

#![deny(unsafe_code)]

use crate::box_layout::{BOX_PADDING_EDGES, BoxOrientation};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::layout::RequestedSize;
use crate::widget_box::{
    WidgetBox, WidgetBoxAllocation, WidgetBoxChildId, WidgetBoxChildRequest,
    WidgetBoxLayoutCapture, WidgetBoxMeasurement, WidgetBoxPack, WidgetBoxSnapshot,
};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAlignment, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis,
    WidgetLayoutDirection, WidgetRequestMode, adjust_content_constraint, adjust_request_clamped,
    opposite_axis, validate_layout_extent, vote_request_mode,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WidgetBoxChildMeasureSpec {
    pub id: WidgetBoxChildId,
    pub mode: WidgetRequestMode,
    pub direction: WidgetLayoutDirection,
    pub horizontal_expand: bool,
    pub vertical_expand: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WidgetBoxMeasureQuery {
    pub id: WidgetBoxChildId,
    pub axis: WidgetLayoutAxis,
    pub mode: WidgetRequestMode,
    pub for_size: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WidgetBoxChildMeasurement { pub size: RequestedSize, pub baselines: Option<WidgetBaselines> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetBoxAxisMeasurement { pub size: WidgetAxisSize, pub baselines: Option<WidgetBaselines> }

type Provider<'a> = dyn FnMut(&WidgetBoxMeasureQuery) -> Result<WidgetBoxChildMeasurement, ToolkitError> + 'a;
const OVF_MSG: &str = "widget box measure: arithmetic overflow";

pub(crate) struct WidgetBoxMeasureContext {
    capture: WidgetBoxLayoutCapture,
    specs: Vec<WidgetBoxChildMeasureSpec>,
    mode: WidgetRequestMode,
}

impl WidgetBoxMeasureContext {
    pub fn new(widget_box: &WidgetBox, specs: &[WidgetBoxChildMeasureSpec]) -> Result<Self, ToolkitError> {
        let capture = widget_box.capture_layout()?;
        let mut supplied = BTreeMap::new();
        for s in specs {
            if supplied.insert(s.id, *s).is_some() {
                return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::AlreadyAttached, "widget box measure: duplicate child"));
            }
        }
        let ordered = capture.snapshot().children.iter().map(|c| {
            supplied.remove(&c.id).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "widget box measure: missing child"))
        }).collect::<Result<Vec<_>, _>>()?;
        if !supplied.is_empty() {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "widget box measure: unknown child"));
        }
        if capture.snapshot().spacing < 0 {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Unsupported, "widget box: negative spacing unsupported"));
        }
        let mode = vote_request_mode(ordered.iter().map(|s| s.mode));
        Ok(Self { capture, specs: ordered, mode })
    }

    pub fn snapshot(&self) -> &WidgetBoxSnapshot { self.capture.snapshot() }
    pub(crate) fn request_mode(&self) -> WidgetRequestMode { self.mode }
    pub(crate) fn set_native_direction(&mut self, dir: WidgetLayoutDirection) { self.capture.set_native_direction(dir); }
    pub fn check_current(&self) -> Result<(), ToolkitError> { self.capture.check_current() }

    pub(crate) fn measure_axis(
        &self, axis: WidgetLayoutAxis, for_size: Option<u32>, outer_padding: u32, provider: &mut Provider<'_>,
    ) -> Result<WidgetBoxAxisMeasurement, ToolkitError> {
        validate_layout_extent(for_size, OVF_MSG)?;
        let counterpart = for_size.map(|e| interior_extent(e, outer_padding)).transpose()?;
        let mut op = Operation { context: self, provider, cache: BTreeMap::new() };
        let main = main_axis(self.snapshot().orientation);
        let mut reqs = op.blank_requests()?;
        if axis == main || counterpart.is_none() {
            for i in self.visible_indices() { assign_axis(&mut reqs[i], axis, op.query(i, axis, counterpart)?, axis != main); }
        } else {
            for i in self.visible_indices() { assign_axis(&mut reqs[i], main, op.query(i, main, None)?, false); }
            let plan = self.capture.main_plan(&reqs, for_size.unwrap_or_default(), outer_padding)?;
            for i in self.packing_indices() { assign_axis(&mut reqs[i], axis, op.query(i, axis, Some(self.slot_extent(&plan, i)?))?, true); }
        }
        let zero = RequestedSize::new(0, 0)?;
        for r in &mut reqs {
            match axis {
                WidgetLayoutAxis::Horizontal => { r.vertical = zero; r.baselines = None; }
                WidgetLayoutAxis::Vertical => r.horizontal = zero,
            }
        }
        let measured = if for_size.is_some() { self.capture.measure_ordinary(&reqs, outer_padding)? } else { self.capture.measure(&reqs, outer_padding)? };
        self.check_current()?;
        Ok(axis_measurement(measured, axis))
    }

    pub fn allocate(
        &self, rect: PixelRect, outer_padding: u32, parent_baseline: Option<i32>, provider: &mut Provider<'_>,
    ) -> Result<WidgetBoxAllocation, ToolkitError> {
        validate_layout_extent(Some(rect.width()), OVF_MSG)?;
        validate_layout_extent(Some(rect.height()), OVF_MSG)?;
        if parent_baseline.is_some_and(|b| b < 0) {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "widget box: invalid baseline"));
        }
        let main = main_axis(self.snapshot().orientation);
        let cross = opposite_axis(main);
        let (main_ext, cross_ext) = match main { WidgetLayoutAxis::Horizontal => (rect.width(), rect.height()), WidgetLayoutAxis::Vertical => (rect.height(), rect.width()) };
        let cross_int = interior_extent(cross_ext, outer_padding)?;
        let mut op = Operation { context: self, provider, cache: BTreeMap::new() };
        let mut reqs = op.blank_requests()?;
        for i in self.visible_indices() { assign_axis(&mut reqs[i], main, op.query(i, main, Some(cross_int))?, false); }
        // The parent already assigned the cross extent. Only baseline
        // alignment needs a second measurement at the child's final width.
        let snap = self.snapshot();
        let baseline_child = |i: &usize| {
            let child = &snap.children[*i];
            child.visible && Some(child.id) != snap.center && child.layout.vertical_alignment_with_baseline() == WidgetAlignment::Baseline
        };
        if main == WidgetLayoutAxis::Horizontal && parent_baseline.is_none() {
            let mut aligned = (0..snap.children.len()).filter(baseline_child).peekable();
            if aligned.peek().is_some() {
                let plan = self.capture.allocation_plan(&reqs, main_ext, outer_padding)?;
                for i in aligned {
                    assign_axis(&mut reqs[i], cross, op.query(i, cross, Some(self.slot_extent(&plan, i)?))?, true);
                }
            }
        }
        self.capture.allocate(&reqs, rect, outer_padding, parent_baseline)
    }

    fn slot_extent(&self, plan: &crate::widget_box::WidgetBoxMainPlan, i: usize) -> Result<u32, ToolkitError> {
        plan.slots.iter().find(|s| s.id == self.specs[i].id).map(|s| s.content_extent)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "widget box measure: missing child"))
    }
    fn visible_indices(&self) -> Vec<usize> {
        self.snapshot().children.iter().enumerate().filter_map(|(i, c)| c.visible.then_some(i)).collect()
    }
    fn packing_indices(&self) -> Vec<usize> {
        [WidgetBoxPack::Start, WidgetBoxPack::End].into_iter()
            .flat_map(|p| self.snapshot().children.iter().enumerate().filter_map(move |(i, c)| (c.visible && c.packing.pack == p).then_some(i)))
            .collect()
    }
}

struct Operation<'a, 'p> {
    context: &'a WidgetBoxMeasureContext,
    provider: &'a mut Provider<'p>,
    cache: BTreeMap<(WidgetBoxChildId, bool, Option<u32>), WidgetBoxChildMeasurement>,
}

impl Operation<'_, '_> {
    fn blank_requests(&self) -> Result<Vec<WidgetBoxChildRequest>, ToolkitError> {
        let zero = RequestedSize::new(0, 0)?;
        let main = main_axis(self.context.snapshot().orientation);
        Ok(self.context.specs.iter().zip(&self.context.snapshot().children).map(|(s, c)| {
            let auto = if main == WidgetLayoutAxis::Horizontal { s.horizontal_expand } else { s.vertical_expand };
            WidgetBoxChildRequest { id: s.id, horizontal: zero, vertical: zero, computed_expand: c.layout.expansion(main).resolve(auto), baselines: None }
        }).collect())
    }

    fn query(&mut self, index: usize, axis: WidgetLayoutAxis, constraint: Option<u32>) -> Result<WidgetBoxChildMeasurement, ToolkitError> {
        let (spec, props) = (self.context.specs[index], self.context.snapshot().children[index].layout);
        let constraint = constraint.filter(|_| spec.mode != WidgetRequestMode::ConstantSize);
        validate_layout_extent(constraint, OVF_MSG)?;
        let key = (spec.id, axis == WidgetLayoutAxis::Vertical, constraint);
        if let Some(m) = self.cache.get(&key) { return Ok(*m); }
        let for_size = match constraint {
            Some(ext) => {
                let opp = opposite_axis(axis);
                let cp = self.query(index, opp, None)?.size;
                Some(adjust_content_constraint(props, opp, spec.direction, cp, ext, ErrorKind::Overflow, OVF_MSG)?)
            }
            None => None,
        };
        let raw = (self.provider)(&WidgetBoxMeasureQuery { id: spec.id, axis, mode: spec.mode, for_size })?;
        let size = adjust_request_clamped(props, axis, raw.size, OVF_MSG)?;
        let aligned = axis == WidgetLayoutAxis::Vertical && props.vertical_alignment_with_baseline() == WidgetAlignment::Baseline;
        let mut baselines = None;
        if let Some(pair) = raw.baselines.filter(|_| aligned) {
            validate_baselines(pair, raw.size)?;
            let pair = props.adjust_baseline_request(pair)?;
            if pair.minimum != NO_WIDGET_BASELINE || pair.natural != NO_WIDGET_BASELINE {
                validate_baselines(pair, size)?;
                baselines = Some(pair);
            }
        }
        let measured = WidgetBoxChildMeasurement { size, baselines };
        self.cache.insert(key, measured);
        Ok(measured)
    }
}

fn assign_axis(r: &mut WidgetBoxChildRequest, axis: WidgetLayoutAxis, m: WidgetBoxChildMeasurement, incl_b: bool) {
    match axis {
        WidgetLayoutAxis::Horizontal => r.horizontal = m.size,
        WidgetLayoutAxis::Vertical => { r.vertical = m.size; r.baselines = m.baselines.filter(|_| incl_b); }
    }
}
fn axis_measurement(m: WidgetBoxMeasurement, axis: WidgetLayoutAxis) -> WidgetBoxAxisMeasurement {
    match axis {
        WidgetLayoutAxis::Horizontal => WidgetBoxAxisMeasurement { size: WidgetAxisSize { minimum: m.horizontal.minimum() as i32, natural: m.horizontal.natural() as i32 }, baselines: None },
        WidgetLayoutAxis::Vertical => WidgetBoxAxisMeasurement { size: WidgetAxisSize { minimum: m.vertical_minimum as i32, natural: m.vertical_natural as i32 }, baselines: m.baselines },
    }
}
fn main_axis(o: BoxOrientation) -> WidgetLayoutAxis { match o { BoxOrientation::Horizontal => WidgetLayoutAxis::Horizontal, BoxOrientation::Vertical => WidgetLayoutAxis::Vertical } }
fn interior_extent(ext: u32, pad: u32) -> Result<u32, ToolkitError> {
    let p = pad.checked_mul(BOX_PADDING_EDGES).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, OVF_MSG))?;
    validate_layout_extent(Some(p), OVF_MSG)?;
    ext.checked_sub(p).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "widget box measure: below outer padding"))
}
fn validate_baselines(p: WidgetBaselines, s: RequestedSize) -> Result<(), ToolkitError> {
    if p.minimum < 0 || p.natural < 0 || p.minimum as u32 > s.minimum() || p.natural as u32 > s.natural() {
        Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Unsupported, "widget box measure: unsupported baseline"))
    } else { Ok(()) }
}
