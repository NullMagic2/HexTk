//! Contextual split-pane measurement and allocation orchestration.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::paned::{Paned, PanedChildId, PanedMeasuredChild, PanedSlot, PanedSnapshot, WeakPaned};
use crate::paned_layout::{PANED_CHILD_SLOTS, PanedAllocation, PanedChildPolicy, compute_paned_position};
use crate::widget_layout::{
    UNSET_WIDGET_SIZE_REQUEST, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
    adjust_content_constraint, adjust_request_clamped, opposite_axis, validate_layout_extent,
    vote_request_mode,
};

pub(crate) const MAX_PANED_PROVIDER_CALLS: usize = 18;
const OVF_MSG: &str = "paned measure: arithmetic overflow";
fn overflow() -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, OVF_MSG) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedChildMeasureSpec { pub id: PanedChildId, pub mode: WidgetRequestMode, pub direction: WidgetLayoutDirection }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanedMeasureTarget { Child { id: PanedChildId, slot: PanedSlot }, Handle }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedMeasureQuery {
    pub target: PanedMeasureTarget,
    pub axis: WidgetLayoutAxis,
    pub mode: Option<WidgetRequestMode>,
    pub for_size: Option<u32>,
    pub wide_handle: bool,
}

pub struct PanedMeasureContext {
    paned: WeakPaned,
    specs: Vec<PanedChildMeasureSpec>,
    mode: WidgetRequestMode,
    direction: WidgetLayoutDirection,
}

impl PanedMeasureContext {
    pub fn new(paned: &Paned, specs: &[PanedChildMeasureSpec], direction: WidgetLayoutDirection) -> Result<Self, ToolkitError> {
        if specs.iter().enumerate().any(|(i, s)| specs[..i].iter().any(|o| o.id == s.id)) {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::AlreadyAttached, "paned measure: duplicate child"));
        }
        let snap = paned.snapshot();
        let admitted: Vec<_> = snap.children.iter().flatten().map(|c| c.id).collect();
        if specs.iter().any(|s| !admitted.contains(&s.id)) {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "paned measure: unknown child"));
        }
        if admitted.iter().any(|id| !specs.iter().any(|s| s.id == *id)) {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "paned measure: missing child"));
        }
        let mode = vote_request_mode(specs.iter().map(|s| s.mode));
        Ok(Self { paned: paned.downgrade(), specs: specs.to_vec(), mode, direction })
    }

    fn paned(&self) -> Result<Paned, ToolkitError> {
        self.paned.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "paned measure: expired"))
    }
    pub const fn request_mode(&self) -> WidgetRequestMode { self.mode }

    pub fn measure(
        &self, axis: WidgetLayoutAxis, for_size: Option<u32>,
        provider: &mut impl FnMut(&PanedMeasureQuery) -> Result<RequestedSize, ToolkitError>,
    ) -> Result<RequestedSize, ToolkitError> {
        validate_layout_extent(for_size, OVF_MSG)?;
        let mut op = Operation::new(self, provider)?;
        let orient = op.snapshot.orientation;
        let (mut min, mut nat) = (0u32, 0u32);
        if axis == orient {
            for i in 0..PANED_CHILD_SLOTS {
                if !op.participates(i) { continue; }
                let req = op.child(i, axis, for_size)?;
                if !op.policy(i)?.shrink { min = add_request(min, req.minimum())?; }
                nat = add_request(nat, req.natural())?;
            }
            if op.both_visible() {
                let h = op.handle(orient)?;
                min = add_request(min, h)?;
                nat = add_request(nat, h)?;
            }
        } else {
            let mut constraints = [for_size; PANED_CHILD_SLOTS];
            if let Some(size) = for_size.filter(|_| op.both_visible()) {
                let h = op.handle(axis)?;
                let (c0, c1) = (op.child(0, orient, None)?.minimum() as i32, op.child(1, orient, None)?.minimum() as i32);
                let avail = narrow(i64::from(size) - i64::from(h))?;
                let div = compute_paned_position(avail, c0, c1, op.policy(0)?, op.policy(1)?, op.snapshot.history)?;
                let raw = [div.position, narrow(i64::from(size) - i64::from(div.position) - i64::from(h))?];
                for (i, c) in constraints.iter_mut().enumerate() { *c = query_constraint(slot(i), raw[i])?; }
            }
            for (i, c) in constraints.into_iter().enumerate() {
                if !op.participates(i) { continue; }
                let req = op.child(i, axis, c)?;
                min = min.max(req.minimum());
                nat = nat.max(req.natural());
            }
        }
        RequestedSize::new(min, nat)
    }

    pub fn allocate(
        &self, bounds: PixelRect, provider: &mut impl FnMut(&PanedMeasureQuery) -> Result<RequestedSize, ToolkitError>,
    ) -> Result<PanedAllocation, ToolkitError> {
        validate_layout_extent(Some(bounds.width()), OVF_MSG)?;
        validate_layout_extent(Some(bounds.height()), OVF_MSG)?;
        let mut op = Operation::new(self, provider)?;
        let orient = op.snapshot.orientation;
        let both = op.both_visible();
        let handle = if both { op.handle(orient)? } else { 0 };
        let cross = match orient { WidgetLayoutAxis::Horizontal => bounds.height(), WidgetLayoutAxis::Vertical => bounds.width() };
        let zero = RequestedSize::new(0, 0)?;
        let mut measured = Vec::new();
        for i in 0..PANED_CHILD_SLOTS {
            let Some(id) = op.snapshot.children[i].as_ref().map(|c| c.id) else { continue; };
            let (mut width, mut height) = (zero, zero);
            if both {
                let req = op.child(i, orient, Some(cross))?;
                match orient { WidgetLayoutAxis::Horizontal => width = req, WidgetLayoutAxis::Vertical => height = req }
            }
            measured.push(PanedMeasuredChild { id, width, height });
        }
        let paned = op.paned.clone();
        drop(op);
        paned.allocate(&measured, handle, bounds, self.direction)
    }
}

type CacheKey = (PanedMeasureTarget, WidgetLayoutAxis, Option<u32>);

struct Operation<'a, F> {
    context: &'a PanedMeasureContext,
    paned: Paned,
    snapshot: PanedSnapshot,
    provider: &'a mut F,
    cache: Vec<(CacheKey, RequestedSize)>,
    calls: usize,
}

impl<'a, F: FnMut(&PanedMeasureQuery) -> Result<RequestedSize, ToolkitError>> Operation<'a, F> {
    fn new(context: &'a PanedMeasureContext, provider: &'a mut F) -> Result<Self, ToolkitError> {
        let paned = context.paned()?;
        Ok(Self { context, snapshot: paned.snapshot(), paned, provider, cache: Vec::new(), calls: 0 })
    }
    fn call(&mut self, query: PanedMeasureQuery) -> Result<RequestedSize, ToolkitError> {
        if self.calls == MAX_PANED_PROVIDER_CALLS {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "paned measure: call limit"));
        }
        self.calls += 1;
        (self.provider)(&query)
    }
    fn participates(&self, i: usize) -> bool {
        self.snapshot.children[i].as_ref().is_some_and(|c| c.widget.is_visible() && !c.widget.is_destroyed())
    }
    fn both_visible(&self) -> bool { self.participates(0) && self.participates(1) }
    fn policy(&self, i: usize) -> Result<PanedChildPolicy, ToolkitError> {
        self.snapshot.children[i].as_ref().map(|c| c.policy)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "paned measure: missing child"))
    }
    fn cached(&self, key: CacheKey) -> Option<RequestedSize> { self.cache.iter().find(|(k, _)| *k == key).map(|(_, r)| *r) }

    fn handle(&mut self, axis: WidgetLayoutAxis) -> Result<u32, ToolkitError> {
        let key = (PanedMeasureTarget::Handle, axis, None);
        if let Some(r) = self.cached(key) { return Ok(r.natural()); }
        let r = self.call(PanedMeasureQuery { target: PanedMeasureTarget::Handle, axis, mode: None, for_size: None, wide_handle: self.snapshot.wide_handle })?;
        self.cache.push((key, r));
        Ok(r.natural())
    }

    fn child(&mut self, index: usize, axis: WidgetLayoutAxis, constraint: Option<u32>) -> Result<RequestedSize, ToolkitError> {
        let child = self.snapshot.children[index].as_ref()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "paned measure: missing child"))?;
        let (id, props) = (child.id, child.widget.layout_properties());
        let spec = *self.context.specs.iter().find(|s| s.id == id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "paned measure: missing child"))?;
        let target = PanedMeasureTarget::Child { id, slot: slot(index) };
        let constraint = constraint.filter(|_| spec.mode != WidgetRequestMode::ConstantSize);
        let key = (target, axis, constraint);
        if let Some(r) = self.cached(key) { return Ok(r); }
        let for_size = match constraint {
            None => None,
            Some(ext) => {
                let opp = opposite_axis(axis);
                let cp = self.child(index, opp, None)?;
                Some(adjust_content_constraint(props, opp, spec.direction, cp, ext, ErrorKind::Overflow, OVF_MSG)?)
            }
        };
        let raw = self.call(PanedMeasureQuery { target, axis, mode: Some(spec.mode), for_size, wide_handle: self.snapshot.wide_handle })?;
        let req = adjust_request_clamped(props, axis, raw, OVF_MSG)?;
        self.cache.push((key, req));
        Ok(req)
    }
}

fn slot(i: usize) -> PanedSlot { if i == 0 { PanedSlot::First } else { PanedSlot::Second } }
fn narrow(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(|_| overflow()) }
fn add_request(a: u32, b: u32) -> Result<u32, ToolkitError> { a.checked_add(b).filter(|s| *s <= MAX_PIXEL_COUNT).ok_or_else(overflow) }
fn query_constraint(s: PanedSlot, raw: i32) -> Result<Option<u32>, ToolkitError> {
    if raw < UNSET_WIDGET_SIZE_REQUEST {
        return Err(ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("paned measure: invalid split constraint (slot={:?}, constraint={:?})", s, raw)));
    }
    Ok(u32::try_from(raw).ok())
}
