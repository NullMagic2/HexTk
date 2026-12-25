//! Static GTK split-pane measurement, divider positioning, and clipped-child geometry.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::layout::RequestedSize;
use crate::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection, opposite_axis};

pub const PANED_CHILD_SLOTS: usize = 2;
pub(crate) const MIN_PANED_EXTENT: i32 = 1;
const DIVIDER_ROUNDING_OFFSET: f64 = 0.5;
fn overflow() -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "paned layout: arithmetic overflow") }
fn narrow(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(|_| overflow()) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedChildPolicy { pub resize: bool, pub shrink: bool }
impl PanedChildPolicy {
    pub const FIRST_DEFAULT: Self = Self { resize: false, shrink: true };
    pub const SECOND_DEFAULT: Self = Self { resize: true, shrink: true };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PanedChildRequest { pub visible: bool, pub width: RequestedSize, pub height: RequestedSize, pub policy: PanedChildPolicy }
impl PanedChildRequest {
    fn axis(self, axis: WidgetLayoutAxis) -> RequestedSize {
        match axis { WidgetLayoutAxis::Horizontal => self.width, WidgetLayoutAxis::Vertical => self.height }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PanedPositionHistory { pub position: i32, pub explicitly_set: bool, pub last_allocation: Option<i32> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedPosition { pub position: i32, pub minimum: i32, pub maximum: i32, pub allocation: i32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedMeasurement { pub width: RequestedSize, pub height: RequestedSize }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedChildAllocation { pub viewport: PixelRect, pub content: PixelRect, pub child_visible: bool }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedAllocation {
    pub position: Option<PanedPosition>,
    pub first: Option<PanedChildAllocation>,
    pub second: Option<PanedChildAllocation>,
    pub handle: Option<PixelRect>,
}

pub(crate) fn compute_paned_position(
    allocation: i32, first_req: i32, second_req: i32,
    first_pol: PanedChildPolicy, second_pol: PanedChildPolicy, history: PanedPositionHistory,
) -> Result<PanedPosition, ToolkitError> {
    if first_req < 0 || second_req < 0 || (history.explicitly_set && history.position < 0) {
        return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "paned layout: invalid size"));
    }
    let minimum = if first_pol.shrink { 0 } else { first_req };
    let maximum = if second_pol.shrink { allocation }
        else { narrow((i64::from(allocation) - i64::from(second_req)).max(i64::from(MIN_PANED_EXTENT)))? }.max(minimum);
    let ratio = |alloc: i32, num: i32, den: i32| -> Result<i32, ToolkitError> {
        let v = (f64::from(alloc) * (f64::from(num) / f64::from(den)) + DIVIDER_ROUNDING_OFFSET).trunc();
        if v < f64::from(i32::MIN) || v > f64::from(i32::MAX) { Err(overflow()) } else { Ok(v as i32) }
    };
    let position = if !history.explicitly_set {
        if first_pol.resize && !second_pol.resize { narrow((i64::from(allocation) - i64::from(second_req)).max(0))? }
        else if !first_pol.resize && second_pol.resize { first_req }
        else {
            let total = first_req.checked_add(second_req).ok_or_else(overflow)?;
            if total != 0 { ratio(allocation, first_req, total)? } else { ratio(allocation, 1, PANED_CHILD_SLOTS as i32)? }
        }
    } else if let Some(prev) = history.last_allocation.filter(|v| *v > 0) {
        if first_pol.resize && !second_pol.resize { narrow(i64::from(history.position) + i64::from(allocation) - i64::from(prev))? }
        else if !first_pol.resize && second_pol.resize { history.position }
        else { ratio(allocation, history.position, prev)? }
    } else { history.position };
    Ok(PanedPosition { position: position.clamp(minimum, maximum), minimum, maximum, allocation })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedLayout { axis: WidgetLayoutAxis, children: [Option<PanedChildRequest>; PANED_CHILD_SLOTS], handle_size: i32 }

impl PanedLayout {
    pub fn new(axis: WidgetLayoutAxis, children: [Option<PanedChildRequest>; PANED_CHILD_SLOTS], handle_size: u32) -> Result<Self, ToolkitError> {
        let handle_size = i32::try_from(handle_size).map_err(|_| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "paned layout: invalid size"))?;
        Ok(Self { axis, children, handle_size })
    }
    fn visible(self, i: usize) -> Option<PanedChildRequest> { self.children[i].filter(|c| c.visible) }

    pub fn measurement(self) -> Result<PanedMeasurement, ToolkitError> {
        let both = self.visible(0).is_some() && self.visible(1).is_some();
        let (mut mmin, mut mnat, mut cmin, mut cnat) = (0i32, 0i32, 0i32, 0i32);
        let opp = opposite_axis(self.axis);
        for c in [self.visible(0), self.visible(1)].into_iter().flatten() {
            let (m, cr) = (c.axis(self.axis), c.axis(opp));
            if !c.policy.shrink { mmin = mmin.checked_add(m.minimum() as i32).ok_or_else(overflow)?; }
            mnat = mnat.checked_add(m.natural() as i32).ok_or_else(overflow)?;
            cmin = cmin.max(cr.minimum() as i32);
            cnat = cnat.max(cr.natural() as i32);
        }
        if both {
            mmin = mmin.checked_add(self.handle_size).ok_or_else(overflow)?;
            mnat = mnat.checked_add(self.handle_size).ok_or_else(overflow)?;
        }
        let (main, cross) = (RequestedSize::new(mmin as u32, mnat as u32)?, RequestedSize::new(cmin as u32, cnat as u32)?);
        Ok(match self.axis {
            WidgetLayoutAxis::Horizontal => PanedMeasurement { width: main, height: cross },
            WidgetLayoutAxis::Vertical => PanedMeasurement { width: cross, height: main },
        })
    }

    fn axis_rect(self, base: PixelRect, delta: i64, extent: u32) -> Result<PixelRect, ToolkitError> {
        match self.axis {
            WidgetLayoutAxis::Horizontal => PixelRect::new(base.x().checked_add(delta).ok_or_else(overflow)?, base.y(), extent, base.height()),
            WidgetLayoutAxis::Vertical => PixelRect::new(base.x(), base.y().checked_add(delta).ok_or_else(overflow)?, base.width(), extent),
        }
    }

    pub fn allocate(self, bounds: PixelRect, dir: WidgetLayoutDirection, history: PanedPositionHistory) -> Result<PanedAllocation, ToolkitError> {
        if bounds.width() > i32::MAX as u32 || bounds.height() > i32::MAX as u32 {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "paned layout: invalid size"));
        }
        let (Some(first), Some(second)) = (self.visible(0), self.visible(1)) else {
            let c = PanedChildAllocation { viewport: bounds, content: bounds, child_visible: true };
            return Ok(PanedAllocation { position: None, handle: None, first: self.visible(0).map(|_| c), second: self.visible(1).map(|_| c) });
        };
        let main = match self.axis { WidgetLayoutAxis::Horizontal => bounds.width(), WidgetLayoutAxis::Vertical => bounds.height() } as i32;
        let avail = (main - self.handle_size).max(MIN_PANED_EXTENT);
        let (fmin, smin) = (first.axis(self.axis).minimum() as i32, second.axis(self.axis).minimum() as i32);
        let pos = compute_paned_position(avail, fmin, smin, first.policy, second.policy, history)?;
        let fext = pos.position.max(MIN_PANED_EXTENT);
        let soff = i64::from(pos.position) + i64::from(self.handle_size);
        let sext = narrow((i64::from(main) - soff).max(i64::from(MIN_PANED_EXTENT)))?;
        let mirror = self.axis == WidgetLayoutAxis::Horizontal && dir == WidgetLayoutDirection::RightToLeft;
        let rect = |off: i64, ext: i32| self.axis_rect(bounds, if mirror { i64::from(main) - off - i64::from(ext) } else { off }, ext as u32);
        let (fv, sv, handle) = (rect(0, fext)?, rect(soff, sext)?, rect(i64::from(pos.position), self.handle_size)?);
        let content = |vp: PixelRect, ext: i32, min: i32, shift: bool| {
            let desired = ext.max(min);
            self.axis_rect(vp, if shift { i64::from(ext) - i64::from(desired) } else { 0 }, desired as u32)
        };
        Ok(PanedAllocation {
            position: Some(pos),
            handle: Some(handle),
            first: Some(PanedChildAllocation { viewport: fv, content: content(fv, fext, fmin, !mirror)?, child_visible: pos.position != 0 }),
            second: Some(PanedChildAllocation { viewport: sv, content: content(sv, sext, smin, mirror)?, child_visible: pos.position != avail }),
        })
    }
}
