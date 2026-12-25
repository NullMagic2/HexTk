//! Base-widget alignment, margins, size requests, expansion policy, and shared measure helpers.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};

pub(crate) const UNSET_WIDGET_SIZE_REQUEST: i32 = -1;
pub(crate) const MIN_WIDGET_SIZE_REQUEST: i32 = 1;
pub(crate) const NO_WIDGET_BASELINE: i32 = -1;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FrameShadowType { None, In, Out, #[default] EtchedIn, EtchedOut }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Border { pub left: i16, pub right: i16, pub top: i16, pub bottom: i16 }
impl Border { pub const fn new() -> Self { Self { left: 0, right: 0, top: 0, bottom: 0 } } }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Requisition { pub width: i32, pub height: i32 }
impl Requisition { pub const fn new() -> Self { Self { width: 0, height: 0 } } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetLayoutAxis { Horizontal, Vertical }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WidgetRequestMode { #[default] ConstantSize, HeightForWidth, WidthForHeight }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WidgetAlignment { #[default] Fill, Start, End, Center, Baseline }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetLayoutDirection { LeftToRight, RightToLeft }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetMargins { pub left: i16, pub right: i16, pub top: i16, pub bottom: i16 }

impl WidgetMargins {
    pub const fn start(self, dir: WidgetLayoutDirection) -> i16 {
        match dir { WidgetLayoutDirection::LeftToRight => self.left, WidgetLayoutDirection::RightToLeft => self.right }
    }
    pub const fn end(self, dir: WidgetLayoutDirection) -> i16 {
        match dir { WidgetLayoutDirection::LeftToRight => self.right, WidgetLayoutDirection::RightToLeft => self.left }
    }
    pub(crate) fn with_start(mut self, dir: WidgetLayoutDirection, m: i16) -> Self {
        match dir { WidgetLayoutDirection::LeftToRight => self.left = m, WidgetLayoutDirection::RightToLeft => self.right = m }
        self
    }
    pub(crate) fn with_end(mut self, dir: WidgetLayoutDirection, m: i16) -> Self {
        match dir { WidgetLayoutDirection::LeftToRight => self.right = m, WidgetLayoutDirection::RightToLeft => self.left = m }
        self
    }
    pub const fn clamped(self) -> Self {
        Self {
            left: if self.left < 0 { 0 } else { self.left },
            right: if self.right < 0 { 0 } else { self.right },
            top: if self.top < 0 { 0 } else { self.top },
            bottom: if self.bottom < 0 { 0 } else { self.bottom },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetSizeRequest { width: Option<u32>, height: Option<u32> }

impl WidgetSizeRequest {
    pub fn new(width: i32, height: i32) -> Result<Self, ToolkitError> {
        let dim = |v: i32| match v {
            UNSET_WIDGET_SIZE_REQUEST => Ok(None),
            0 => Ok(Some(MIN_WIDGET_SIZE_REQUEST as u32)),
            v if v >= MIN_WIDGET_SIZE_REQUEST => Ok(Some(v as u32)),
            _ => Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "widget layout: invalid size request")),
        };
        Ok(Self { width: dim(width)?, height: dim(height)? })
    }
    pub const fn clamped(width: i32, height: i32) -> Self {
        const fn dim(v: i32) -> Option<u32> {
            if v <= UNSET_WIDGET_SIZE_REQUEST { None } else if v == 0 { Some(MIN_WIDGET_SIZE_REQUEST as u32) } else { Some(v as u32) }
        }
        Self { width: dim(width), height: dim(height) }
    }
    pub const fn width(self) -> Option<u32> { self.width }
    pub const fn height(self) -> Option<u32> { self.height }
    pub(crate) fn as_signed(self) -> (i32, i32) {
        (self.width.map_or(UNSET_WIDGET_SIZE_REQUEST, |v| v as i32), self.height.map_or(UNSET_WIDGET_SIZE_REQUEST, |v| v as i32))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetExpansion { pub requested: bool, pub explicitly_set: bool }

impl WidgetExpansion {
    pub const fn resolve(self, child_expansion: bool) -> bool {
        if self.explicitly_set { self.requested } else { child_expansion }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetLayoutProperties {
    pub(crate) horizontal: WidgetAlignment,
    pub(crate) vertical: WidgetAlignment,
    pub(crate) margins: WidgetMargins,
    pub(crate) size_request: WidgetSizeRequest,
    pub(crate) horizontal_expansion: WidgetExpansion,
    pub(crate) vertical_expansion: WidgetExpansion,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetAxisSize { pub minimum: i32, pub natural: i32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetAxisAllocation { pub request: WidgetAxisSize, pub position: i32, pub size: i32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetBaselines { pub minimum: i32, pub natural: i32 }

fn overflow() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "widget layout: arithmetic overflow")
}

impl WidgetLayoutProperties {
    pub const fn horizontal_alignment(self) -> WidgetAlignment {
        match self.horizontal { WidgetAlignment::Baseline => WidgetAlignment::Fill, other => other }
    }
    pub const fn vertical_alignment(self) -> WidgetAlignment {
        match self.vertical { WidgetAlignment::Baseline => WidgetAlignment::Fill, other => other }
    }
    pub const fn vertical_alignment_with_baseline(self) -> WidgetAlignment { self.vertical }
    pub const fn stored_alignment(self, axis: WidgetLayoutAxis) -> WidgetAlignment {
        match axis { WidgetLayoutAxis::Horizontal => self.horizontal, WidgetLayoutAxis::Vertical => self.vertical }
    }
    pub const fn margins(self) -> WidgetMargins { self.margins }
    pub const fn size_request(self) -> WidgetSizeRequest { self.size_request }
    pub const fn expansion(self, axis: WidgetLayoutAxis) -> WidgetExpansion {
        match axis { WidgetLayoutAxis::Horizontal => self.horizontal_expansion, WidgetLayoutAxis::Vertical => self.vertical_expansion }
    }
    fn axis_margins(self, axis: WidgetLayoutAxis) -> (i32, i32) {
        match axis {
            WidgetLayoutAxis::Horizontal => (i32::from(self.margins.left), i32::from(self.margins.right)),
            WidgetLayoutAxis::Vertical => (i32::from(self.margins.top), i32::from(self.margins.bottom)),
        }
    }

    pub(crate) fn adjust_size_request(self, axis: WidgetLayoutAxis, req: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        let explicit = match axis { WidgetLayoutAxis::Horizontal => self.size_request.width, WidgetLayoutAxis::Vertical => self.size_request.height };
        let minimum = explicit.map_or(req.minimum, |v| req.minimum.max(v as i32));
        let natural = req.natural.max(minimum);
        let (s, e) = self.axis_margins(axis);
        let margin = s + e;
        Ok(WidgetAxisSize { minimum: minimum.checked_add(margin).ok_or_else(overflow)?, natural: natural.checked_add(margin).ok_or_else(overflow)? })
    }

    pub(crate) fn adjust_size_allocation(
        self, axis: WidgetLayoutAxis, dir: WidgetLayoutDirection, alloc: WidgetAxisAllocation,
    ) -> Result<WidgetAxisAllocation, ToolkitError> {
        let (start, end) = self.axis_margins(axis);
        let margin = i64::from(start + end);
        let minimum = i64::from(alloc.request.minimum) - margin;
        let natural = i64::from(alloc.request.natural) - margin;
        let mut position = i64::from(alloc.position) + i64::from(start);
        let mut size = i64::from(alloc.size) - margin;
        let mut align = self.stored_alignment(axis);
        if axis == WidgetLayoutAxis::Horizontal && dir == WidgetLayoutDirection::RightToLeft {
            align = match align { WidgetAlignment::Start => WidgetAlignment::End, WidgetAlignment::End => WidgetAlignment::Start, o => o };
        }
        match align {
            WidgetAlignment::Fill | WidgetAlignment::Baseline => {}
            WidgetAlignment::Start => size = size.min(natural),
            WidgetAlignment::End if size > natural => { position += size - natural; size = natural; }
            WidgetAlignment::Center if size > natural => { position += (size - natural) / 2; size = natural; }
            WidgetAlignment::End | WidgetAlignment::Center => {}
        }
        let n = |v: i64| i32::try_from(v).map_err(|_| overflow());
        Ok(WidgetAxisAllocation {
            request: WidgetAxisSize { minimum: n(minimum)?, natural: n(natural)? },
            position: n(position)?,
            size: n(size)?,
        })
    }

    pub(crate) fn adjust_baseline_request(self, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> {
        if self.size_request.height.is_some() {
            return Ok(WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE });
        }
        let top = i32::from(self.margins.top);
        Ok(WidgetBaselines {
            minimum: b.minimum.checked_add(top).ok_or_else(overflow)?,
            natural: b.natural.checked_add(top).ok_or_else(overflow)?,
        })
    }

    pub(crate) fn adjust_baseline_allocation(self, baseline: i32) -> Result<i32, ToolkitError> {
        if baseline < 0 { return Ok(baseline); }
        baseline.checked_sub(i32::from(self.margins.top)).ok_or_else(overflow)
    }
}

pub(crate) fn opposite_axis(axis: WidgetLayoutAxis) -> WidgetLayoutAxis {
    match axis { WidgetLayoutAxis::Horizontal => WidgetLayoutAxis::Vertical, WidgetLayoutAxis::Vertical => WidgetLayoutAxis::Horizontal }
}

pub(crate) fn vote_request_mode(modes: impl IntoIterator<Item = WidgetRequestMode>) -> WidgetRequestMode {
    let (mut hfw, mut wfh) = (0usize, 0usize);
    for m in modes {
        match m { WidgetRequestMode::HeightForWidth => hfw += 1, WidgetRequestMode::WidthForHeight => wfh += 1, WidgetRequestMode::ConstantSize => {} }
    }
    if hfw == 0 && wfh == 0 { WidgetRequestMode::ConstantSize }
    else if wfh > hfw { WidgetRequestMode::WidthForHeight }
    else { WidgetRequestMode::HeightForWidth }
}

pub(crate) fn validate_layout_extent(extent: Option<u32>, msg: &'static str) -> Result<(), ToolkitError> {
    if extent.is_some_and(|v| v > MAX_PIXEL_COUNT) {
        return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, msg));
    }
    Ok(())
}

pub(crate) fn adjust_content_constraint(
    props: WidgetLayoutProperties, opposite: WidgetLayoutAxis, dir: WidgetLayoutDirection,
    counterpart: RequestedSize, extent: u32, kind: ErrorKind, msg: &'static str,
) -> Result<u32, ToolkitError> {
    let alloc = props.adjust_size_allocation(opposite, dir, WidgetAxisAllocation {
        request: WidgetAxisSize { minimum: counterpart.minimum() as i32, natural: counterpart.natural() as i32 },
        position: 0,
        size: extent as i32,
    })?;
    u32::try_from(alloc.size.max(alloc.request.minimum)).map_err(|_| ToolkitError::new(ErrorDomain::Layout, kind, msg))
}

pub(crate) fn adjust_request_clamped(
    props: WidgetLayoutProperties, axis: WidgetLayoutAxis, raw: RequestedSize, msg: &'static str,
) -> Result<RequestedSize, ToolkitError> {
    let raw_size = WidgetAxisSize { minimum: raw.minimum() as i32, natural: raw.natural() as i32 };
    let adj = props.adjust_size_request(axis, raw_size)?;
    let adj = if adj.minimum < raw_size.minimum || adj.natural < raw_size.natural || adj.minimum > adj.natural { raw_size } else { adj };
    let conv = |v: i32| u32::try_from(v).map_err(|_| ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, msg));
    RequestedSize::new(conv(adj.minimum)?, conv(adj.natural)?)
}
