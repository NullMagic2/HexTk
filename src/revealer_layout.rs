//! Revealer measurement and constrained child geometry.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::revealer::{Revealer, RevealerChildId, RevealerSnapshot, RevealerTransitionType, WeakRevealer};
use crate::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection, WidgetLayoutProperties, WidgetRequestMode};
use crate::widget_object::WeakOwnedWidget;

pub(crate) const MAX_REVEALER_PADDING: u16 = i16::MAX as u16;
const BIN_BORDER_EDGES: u32 = 2;
fn overflow() -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "revealer layout: arithmetic overflow") }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RevealerPadding { pub left: u16, pub right: u16, pub top: u16, pub bottom: u16 }

impl RevealerPadding {
    fn validate(self) -> Result<(), ToolkitError> {
        if [self.left, self.right, self.top, self.bottom].iter().any(|&v| v > MAX_REVEALER_PADDING) {
            Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "revealer layout: padding out of range"))
        } else { Ok(()) }
    }
    fn axis(self, axis: WidgetLayoutAxis) -> u32 {
        match axis { WidgetLayoutAxis::Horizontal => u32::from(self.left) + u32::from(self.right), WidgetLayoutAxis::Vertical => u32::from(self.top) + u32::from(self.bottom) }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RevealerLayoutStyle { pub padding: RevealerPadding, pub bin_border_width: u16 }

#[derive(Clone, Copy, Debug, PartialEq)]
struct RevealerLayoutPolicy {
    transition: RevealerTransitionType,
    direction: WidgetLayoutDirection,
    position: f64,
    opacity: f64,
    mapped: bool,
    child_visible: bool,
}

impl RevealerLayoutPolicy {
    fn from_snapshot(s: &RevealerSnapshot) -> Self {
        Self { transition: s.transition, direction: s.direction, position: s.position, opacity: s.opacity, mapped: s.mapped, child_visible: s.child_visible }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevealerAllocationQuery { pub axis: WidgetLayoutAxis, pub for_size: u32 }

#[derive(Clone, Debug, PartialEq)]
pub struct RevealerAllocation {
    pub viewport: PixelRect,
    pub bin: PixelRect,
    pub child: Option<PixelRect>,
    pub child_in_parent: Option<PixelRect>,
    pub content_clip: Option<PixelRect>,
    pub view_visible: bool,
    pub effective_transition: RevealerTransitionType,
    pub query: RevealerAllocationQuery,
    pub opacity: f64,
    pub child_visible: bool,
}

fn signed(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(|_| overflow()) }
fn validate_bounds(b: PixelRect) -> Result<(), ToolkitError> {
    for e in [b.x(), b.y(), b.right(), b.bottom()] { signed(e)?; }
    if b.width() > MAX_PIXEL_COUNT || b.height() > MAX_PIXEL_COUNT { return Err(overflow()); }
    Ok(())
}

#[derive(Clone, Copy)]
struct RevealerLayout { policy: RevealerLayoutPolicy, style: RevealerLayoutStyle }

impl RevealerLayout {
    fn new(policy: RevealerLayoutPolicy, style: RevealerLayoutStyle) -> Result<Self, ToolkitError> {
        style.padding.validate()?;
        if !(0.0..=1.0).contains(&policy.position) || !(0.0..=1.0).contains(&policy.opacity) {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "revealer layout: invalid position"));
        }
        Ok(Self { policy, style })
    }
    fn transition(&self) -> RevealerTransitionType { self.policy.transition.effective(self.policy.direction) }

    fn measure(&self, axis: WidgetLayoutAxis, child: Option<RequestedSize>) -> Result<RequestedSize, ToolkitError> {
        let child = child.unwrap_or(RequestedSize::new(0, 0)?);
        let extra = BIN_BORDER_EDGES * u32::from(self.style.bin_border_width) + self.style.padding.axis(axis);
        let grow = |v: u32| v.checked_add(extra).filter(|v| *v <= MAX_PIXEL_COUNT).ok_or_else(overflow);
        let (min, nat) = (grow(child.minimum())?, grow(child.natural())?);
        let scaled = matches!((axis, self.transition()),
            (_, RevealerTransitionType::None)
            | (WidgetLayoutAxis::Horizontal, RevealerTransitionType::SlideLeft | RevealerTransitionType::SlideRight)
            | (WidgetLayoutAxis::Vertical, RevealerTransitionType::SlideUp | RevealerTransitionType::SlideDown)
        );
        let scale = if scaled { self.policy.position } else { 1.0 };
        let (min, nat) = ((f64::from(min) * scale).round() as u32, (f64::from(nat) * scale).round() as u32);
        RequestedSize::new(min.min(nat), nat)
    }

    fn allocation_query(&self, bounds: PixelRect) -> Result<RevealerAllocationQuery, ToolkitError> {
        validate_bounds(bounds)?;
        let pad = self.style.padding;
        if matches!(self.transition(), RevealerTransitionType::SlideLeft | RevealerTransitionType::SlideRight) {
            Ok(RevealerAllocationQuery { axis: WidgetLayoutAxis::Horizontal, for_size: bounds.height().saturating_sub(pad.axis(WidgetLayoutAxis::Vertical)) })
        } else {
            Ok(RevealerAllocationQuery { axis: WidgetLayoutAxis::Vertical, for_size: bounds.width().saturating_sub(pad.axis(WidgetLayoutAxis::Horizontal)) })
        }
    }

    fn allocate(&self, bounds: PixelRect, child_req: Option<RequestedSize>, child_vis: bool) -> Result<RevealerAllocation, ToolkitError> {
        let query = self.allocation_query(bounds)?;
        let pad = self.style.padding;
        let requested = if child_vis {
            child_req.ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "revealer layout: missing child request"))?.natural()
        } else { 0 };
        let mut width = bounds.width().saturating_sub(pad.axis(WidgetLayoutAxis::Horizontal));
        let mut height = bounds.height().saturating_sub(pad.axis(WidgetLayoutAxis::Vertical));
        match query.axis { WidgetLayoutAxis::Horizontal => width = width.max(requested), WidgetLayoutAxis::Vertical => height = height.max(requested) }
        let transition = self.transition();
        let (bx, by) = match transition {
            RevealerTransitionType::SlideDown => (i64::from(pad.left), i64::from(bounds.height()) - i64::from(height) - i64::from(pad.bottom)),
            RevealerTransitionType::SlideRight => (i64::from(bounds.width()) - i64::from(width) - i64::from(pad.right), i64::from(pad.top)),
            _ => (i64::from(pad.left), i64::from(pad.top)),
        };
        signed(bx)?; signed(by)?;
        let bin = PixelRect::new(bx, by, width, height)?;
        let child = child_vis.then(|| PixelRect::new(0, 0, width, height)).transpose()?;
        let child_in_parent = child.map(|_| bin.translated(bounds.x(), bounds.y())).transpose()?;
        let content_clip = child_in_parent.filter(|_| self.policy.mapped && self.policy.child_visible).and_then(|c| c.intersection(bounds));
        Ok(RevealerAllocation {
            viewport: bounds, bin, child, child_in_parent, content_clip,
            view_visible: self.policy.mapped && !bounds.is_empty(),
            effective_transition: transition, query, opacity: self.policy.opacity, child_visible: self.policy.child_visible,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevealerChildMeasureSpec { pub id: RevealerChildId, pub mode: WidgetRequestMode }

#[derive(Clone)]
pub struct RevealerMeasureQuery {
    #[allow(dead_code)] pub id: RevealerChildId,
    pub object: WeakOwnedWidget,
    pub axis: WidgetLayoutAxis,
    pub for_size: Option<u32>,
    #[allow(dead_code)] pub mode: WidgetRequestMode,
    #[allow(dead_code)] pub layout: WidgetLayoutProperties,
}

type ProviderResult = Result<RequestedSize, ToolkitError>;

pub struct RevealerMeasureContext {
    revealer: WeakRevealer,
    spec: Option<RevealerChildMeasureSpec>,
    style: RevealerLayoutStyle,
}

impl RevealerMeasureContext {
    pub(crate) fn new(revealer: &Revealer, spec: Option<RevealerChildMeasureSpec>, style: RevealerLayoutStyle) -> Result<Self, ToolkitError> {
        style.padding.validate()?;
        let ctx = Self { revealer: revealer.downgrade(), spec, style };
        ctx.prepare()?;
        Ok(ctx)
    }

    fn prepare(&self) -> Result<(Revealer, RevealerSnapshot), ToolkitError> {
        let rev = self.revealer.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "revealer measure: target dropped"))?;
        let snap = rev.snapshot();
        match (&snap.child, self.spec) {
            (None, None) => {}
            (Some(c), Some(s)) if c.id == s.id => {}
            (Some(_), None) => return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "revealer measure: missing child")),
            _ => return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "revealer measure: unknown child")),
        }
        Ok((rev, snap))
    }

    fn query(&self, snap: &RevealerSnapshot, axis: WidgetLayoutAxis, for_size: Option<u32>, provider: &mut impl FnMut(&RevealerMeasureQuery) -> ProviderResult) -> Result<Option<RequestedSize>, ToolkitError> {
        let (Some(child), Some(spec)) = (&snap.child, self.spec) else { return Ok(None); };
        if !child_visible(snap) { return Ok(None); }
        let for_size = for_size.filter(|_| spec.mode != WidgetRequestMode::ConstantSize);
        provider(&RevealerMeasureQuery { id: child.id, object: child.object.downgrade(), axis, for_size, mode: spec.mode, layout: child.widget.layout_properties() }).map(Some)
    }

    pub(crate) fn measure(&self, axis: WidgetLayoutAxis, for_size: Option<u32>, provider: &mut impl FnMut(&RevealerMeasureQuery) -> ProviderResult) -> Result<RequestedSize, ToolkitError> {
        let (_, snap) = self.prepare()?;
        let layout = RevealerLayout::new(RevealerLayoutPolicy::from_snapshot(&snap), self.style)?;
        let border = i64::from(BIN_BORDER_EDGES * u32::from(self.style.bin_border_width));
        let constraint = match for_size.filter(|_| child_visible(&snap)) {
            Some(s) => {
                let adj = i64::from(s) - border;
                Some(u32::try_from(adj).ok().filter(|v| *v <= MAX_PIXEL_COUNT)
                    .ok_or_else(|| ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("revealer measure: invalid constraint (value={:?})", adj)))?)
            }
            None => None,
        };
        let child = self.query(&snap, axis, constraint, provider)?;
        layout.measure(axis, child)
    }

    pub(crate) fn allocate(&self, bounds: PixelRect, provider: &mut impl FnMut(&RevealerMeasureQuery) -> ProviderResult) -> Result<RevealerAllocation, ToolkitError> {
        let (rev, snap) = self.prepare()?;
        let layout = RevealerLayout::new(RevealerLayoutPolicy::from_snapshot(&snap), self.style)?;
        let q = layout.allocation_query(bounds)?;
        let child = self.query(&snap, q.axis, Some(q.for_size), provider)?;
        let alloc = layout.allocate(bounds, child, child_visible(&snap))?;
        rev.commit_allocation(snap.revision, alloc.clone())?;
        Ok(alloc)
    }
}

fn child_visible(s: &RevealerSnapshot) -> bool { s.child.as_ref().is_some_and(|c| c.widget.is_visible() && !c.widget.is_destroyed()) }
