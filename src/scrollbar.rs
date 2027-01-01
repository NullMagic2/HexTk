//! Module: hex_toolkit.scrollbar
//! Purpose: Own concrete scrollbar numeric policy, thumb geometry and CSS gadget rendering.

use crate::adjustment::Adjustment;
use crate::box_layout::{BoxMeasurement, BoxOrientation};
use crate::css::CssComputedStyle;
use crate::css_paint::{CssBoxPainter, CssGadget, CssIconPaintRequest, css_gadget_insets};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, LogicalRect, PixelRect};
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::range::{
    RangeAction, RangeBorder, RangeChange, RangeModel, RangeOrientationStyle, RangeSnapshot,
    RangeTextDirection,
};
use crate::range_input::{
    RANGE_STEPPER_SLOTS, RangeInput, RangeInputKind, RangeInputLayout, RangeInputStepper,
    RangeInputTarget, RangeLocation,
};
use crate::signal::Signal;
use crate::style_context::{StyleCapture, StyleContext};
use crate::widget::{
    WidgetClass, WidgetDraw, WidgetEvent, WidgetNativeClassFuture, WidgetState,
    WidgetStateFlagsChange,
};
use crate::widget_layout::WidgetAxisSize;
use crate::widget_object::{WidgetObject, WidgetValueInterfaces};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub const SCROLLBAR_STEPPER_COUNT: usize = 4;
const STEPPER_DEFAULT_SIZE: u32 = 12;
const CONTENTS_NODE: &str = "contents";
const TROUGH_NODE: &str = "trough";
const SLIDER_NODE: &str = "slider";
const FILL_NODE: &str = "fill";
const STEPPER_NODE: &str = "button";
const BACKWARD_STEPPER_CLASS: &str = "up";
const FORWARD_STEPPER_CLASS: &str = "down";
const FILL_TOP_CLASS: &str = "top";
const FILL_BOTTOM_CLASS: &str = "bottom";
const STEPPER_ARROW_UP: f64 = 0.0;
const STEPPER_ARROW_RIGHT: f64 = std::f64::consts::FRAC_PI_2;
const STEPPER_ARROW_DOWN: f64 = std::f64::consts::PI;
const STEPPER_ARROW_LEFT: f64 = 3.0 * std::f64::consts::FRAC_PI_2;

pub use crate::range::RangeSensitivity as ScrollbarSensitivity;

#[inline]
fn overflow_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "scrollbar: arithmetic overflow") }
#[inline]
fn style_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Style, "scrollbar: style") }
#[inline]
fn boxes_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "scrollbar: invalid boxes") }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollbarInputKey { Left, Right, Up, Down, PageUp, PageDown, Plus, Minus, Home, End, Escape }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollbarInputApplicationKind { Drag, Warp, TroughPage, Stepper(ScrollbarStepper), Keyboard }

#[derive(Clone)]
pub struct ScrollbarInputAdapter { target: WeakScrollbar }

impl ScrollbarInputAdapter {
    pub fn new(target: &Scrollbar) -> Self { Self { target: target.downgrade() } }
    pub fn target(&self) -> Option<Scrollbar> { self.target.upgrade() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollbarStepper { BackwardLeading, ForwardLeading, BackwardTrailing, ForwardTrailing }

impl ScrollbarStepper {
    fn index(self) -> usize { self as usize }
    fn backward(self) -> bool { matches!(self, Self::BackwardLeading | Self::BackwardTrailing) }
}

const STEPPERS: [ScrollbarStepper; SCROLLBAR_STEPPER_COUNT] = [
    ScrollbarStepper::BackwardLeading, ScrollbarStepper::ForwardLeading,
    ScrollbarStepper::BackwardTrailing, ScrollbarStepper::ForwardTrailing,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScrollbarSteppers {
    pub backward_leading: bool,
    pub forward_leading: bool,
    pub backward_trailing: bool,
    pub forward_trailing: bool,
}

impl Default for ScrollbarSteppers {
    fn default() -> Self {
        Self { backward_leading: true, forward_leading: false, backward_trailing: false, forward_trailing: true }
    }
}

impl ScrollbarSteppers {
    pub fn contains(self, stepper: ScrollbarStepper) -> bool {
        match stepper {
            ScrollbarStepper::BackwardLeading => self.backward_leading,
            ScrollbarStepper::ForwardLeading => self.forward_leading,
            ScrollbarStepper::BackwardTrailing => self.backward_trailing,
            ScrollbarStepper::ForwardTrailing => self.forward_trailing,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScrollbarLayoutInput {
    pub widget: PixelRect,
    pub contents_margin: PixelRect,
    pub trough: PixelRect,
    pub steppers: [Option<PixelRect>; SCROLLBAR_STEPPER_COUNT],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarSnapshot {
    pub range: RangeSnapshot,
    pub fixed_slider_length: bool,
    pub steppers: ScrollbarSteppers,
    pub lower_sensitivity: ScrollbarSensitivity,
    pub upper_sensitivity: ScrollbarSensitivity,
}

#[derive(Clone, Copy)]
struct StepperGeom { sensitive: bool }

#[derive(Clone, Copy)]
struct Geom {
    thumb: PixelRect,
    fill_level: Option<PixelRect>,
    steppers: [Option<StepperGeom>; SCROLLBAR_STEPPER_COUNT],
}

impl ScrollbarSnapshot {
    fn compute_geometry(self, input: ScrollbarLayoutInput, slider: BoxMeasurement) -> Result<Geom, ToolkitError> {
        validate_boxes(self, input)?;
        let num = self.range.adjustment;
        let total = finite(num.upper - num.lower)?;
        let usable = finite(total - num.page_size)?;
        let horiz = self.range.orientation == BoxOrientation::Horizontal;
        let (length, cross, min_len, slider_cross, start, cross_start) = if horiz {
            (input.trough.width(), input.trough.height(), slider.horizontal.minimum(), slider.vertical.minimum(),
             local(input.trough.x(), input.widget.x())?, local(input.trough.y(), input.widget.y())?)
        } else {
            (input.trough.height(), input.trough.width(), slider.vertical.minimum(), slider.horizontal.minimum(),
             local(input.trough.y(), input.widget.y())?, local(input.trough.x(), input.widget.x())?)
        };
        let prop = if total == 0.0 { f64::from(min_len) } else { finite(f64::from(length) * finite(num.page_size / total)?)? };
        let prop = bounded_int(prop, 0, i64::from(i32::MAX))? as u32;
        let thumb_len = if self.fixed_slider_length { min_len } else { prop.max(min_len) }.min(length);
        let dist = if usable == 0.0 { 0.0 } else {
            finite(f64::from(length - thumb_len) * finite(finite(num.value - num.lower)? / usable)?)?
        };
        let end = add(start, i64::from(length))?;
        let mut pos = bounded_int(finite(start as f64 + dist)?, i64::from(i32::MIN), i64::from(i32::MAX))?.clamp(start, end);
        if self.range.effective_inverted {
            pos = end.checked_sub(pos - start).and_then(|v| v.checked_sub(i64::from(thumb_len))).ok_or_else(overflow_err)?;
        }
        let slider_cross = slider_cross.min(cross);
        let cross_pos = add(cross_start, (i64::from(cross) - i64::from(slider_cross)) / 2)?;
        let thumb = if horiz {
            PixelRect::new(add(input.widget.x(), pos)?, add(input.widget.y(), cross_pos)?, thumb_len, slider_cross)?
        } else {
            PixelRect::new(add(input.widget.x(), cross_pos)?, add(input.widget.y(), pos)?, slider_cross, thumb_len)?
        };
        let lower = self.lower_sensitivity.resolve(num.value > num.lower);
        let upper = self.upper_sensitivity.resolve(num.value < finite(num.upper - num.page_size)?);
        let mut steppers = [None; SCROLLBAR_STEPPER_COUNT];
        for s in STEPPERS {
            if input.steppers[s.index()].is_some() {
                let toward_lower = s.backward() != self.range.effective_inverted;
                steppers[s.index()] = Some(StepperGeom { sensitive: if toward_lower { lower } else { upper } });
            }
        }
        Ok(Geom { thumb, fill_level: self.range.fill_geometry(input.trough)?, steppers })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollbarChangeKind { Parameters, Value, Source, RangePolicy, StylePolicy }

#[doc(hidden)]
pub struct Inner {
    orientation_style: RangeOrientationStyle,
    layout_metrics: Cell<Option<BoxMeasurement>>,
    widget: WidgetState,
    range: RangeModel,
    steppers: Cell<ScrollbarSteppers>,
    changed: Signal<ScrollbarChangeKind>,
    value_changed: Signal<f64>,
    input: RefCell<Option<RangeInput>>,
}

#[derive(Clone)]
pub struct Scrollbar { inner: Rc<Inner> }

crate::impl_rc_handle!(Scrollbar => Inner, inner);
pub type WeakScrollbar = crate::handle::WeakHandle<Scrollbar>;

impl WidgetObject for Scrollbar {
    fn value_interfaces(&self) -> WidgetValueInterfaces {
        WidgetValueInterfaces { slider: Some(self.adjustment()), ..Default::default() }
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
}

impl Scrollbar {
    pub fn new(orientation: BoxOrientation, adjustment: Option<Adjustment>) -> Result<Self, ToolkitError> {
        Self::construct(orientation, adjustment, "GtkScrollbar")
    }
    pub fn horizontal(adjustment: Option<Adjustment>) -> Result<Self, ToolkitError> {
        Self::construct(BoxOrientation::Horizontal, adjustment, "GtkHScrollbar")
    }
    pub fn vertical(adjustment: Option<Adjustment>) -> Result<Self, ToolkitError> {
        Self::construct(BoxOrientation::Vertical, adjustment, "GtkVScrollbar")
    }

    fn construct(orientation: BoxOrientation, adjustment: Option<Adjustment>, nominal: &'static str) -> Result<Self, ToolkitError> {
        let adj = match adjustment { Some(s) => s, None => Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0)? };
        let sb = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                orientation_style: RangeOrientationStyle::new(),
                layout_metrics: Cell::new(None),
                widget: WidgetState::with_builtin_class(Rc::new(ScrollbarWidgetClass(weak.clone())), nominal, "scrollbar"),
                range: RangeModel::new(adj, orientation),
                steppers: Cell::new(ScrollbarSteppers::default()),
                changed: Signal::new(),
                value_changed: Signal::new(),
                input: RefCell::new(None),
            }),
        };
        sb.widget().set_can_focus(true)?;
        let input = RangeInput::new(&sb.widget(), Box::new(ScrollbarInputTarget(sb.downgrade())))
            .map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "scrollbar: invalid metrics"))?;
        sb.inner.input.replace(Some(input));
        sb.inner.range.bind_geometry_owner(&sb.widget())?;
        sb.sync_orientation_style()?;
        let w1 = sb.downgrade();
        sb.inner.range.connect_changed(move |c| {
            let kind = match c {
                RangeChange::AdjustmentChanged(_) => ScrollbarChangeKind::Parameters,
                RangeChange::AdjustmentReplaced(_) => ScrollbarChangeKind::Source,
                RangeChange::PolicyChanged(_) => ScrollbarChangeKind::RangePolicy,
            };
            if let Some(s) = w1.upgrade() { let _ = s.sync_orientation_style(); s.emit_changed(kind); }
        });
        let w2 = sb.downgrade();
        sb.inner.range.connect_value_changed(move |r| {
            if let Some(s) = w2.upgrade() {
                s.emit_changed(ScrollbarChangeKind::Value);
                s.inner.value_changed.emit(&r.adjustment.value);
            }
        });
        Ok(sb)
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn range(&self) -> RangeModel { self.inner.range.clone() }
    pub fn adjustment(&self) -> Adjustment { self.inner.range.adjustment() }
    pub fn downgrade(&self) -> WeakScrollbar { crate::handle::RcHandle::downgrade(self) }
    fn input(&self) -> Option<RangeInput> { self.inner.input.borrow().clone() }

    pub fn snapshot(&self) -> ScrollbarSnapshot {
        let range = self.inner.range.snapshot();
        ScrollbarSnapshot {
            range, fixed_slider_length: range.slider_size_fixed, steppers: self.inner.steppers.get(),
            lower_sensitivity: range.lower_sensitivity, upper_sensitivity: range.upper_sensitivity,
        }
    }

    fn emit_changed(&self, kind: ScrollbarChangeKind) {
        self.inner.changed.emit(&kind);
        let _ = if matches!(kind, ScrollbarChangeKind::Value | ScrollbarChangeKind::Parameters) {
            self.inner.widget.queue_draw()
        } else { self.inner.widget.queue_resize_and_draw() };
    }

    fn sync_orientation_style(&self) -> Result<(), ToolkitError> {
        let o = self.inner.range.snapshot().orientation;
        self.inner.orientation_style.synchronize(&self.widget(), &self.inner.range, o).map_err(|_| style_err())
    }

    pub fn set_fixed_slider_length(&self, fixed: bool) { self.inner.range.set_slider_size_fixed(fixed); }
    pub fn set_steppers(&self, steppers: ScrollbarSteppers) {
        if self.inner.steppers.replace(steppers) != steppers { self.emit_changed(ScrollbarChangeKind::StylePolicy); }
    }
    pub fn set_sensitivity(&self, lower: ScrollbarSensitivity, upper: ScrollbarSensitivity) {
        self.inner.range.set_lower_stepper_sensitivity(lower);
        self.inner.range.set_upper_stepper_sensitivity(upper);
    }
    pub fn set_adjustment(&self, adjustment: Option<Adjustment>) -> Result<(), ToolkitError> {
        let adj = match adjustment { Some(s) => s, None => Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0)? };
        self.inner.range.set_adjustment(adj);
        Ok(())
    }
    pub fn set_orientation(&self, o: BoxOrientation) { self.inner.range.set_orientation(o); }
    pub fn set_inverted(&self, v: bool) { self.inner.range.set_inverted(v); }
    pub fn set_flippable(&self, v: bool) { self.inner.range.set_flippable(v); }
    pub fn set_text_direction(&self, d: RangeTextDirection) { self.inner.range.set_text_direction(d); }
    pub fn set_value(&self, v: f64) -> Result<(), ToolkitError> { self.inner.range.set_value(v) }
    pub fn input_value(&self, v: f64) -> Result<(), ToolkitError> { self.inner.range.change_value(RangeAction::Jump, v) }
    pub fn user_input_value(&self, v: f64) -> Result<(), ToolkitError> { self.widget().ensure_interactive()?; self.input_value(v) }
    pub fn user_apply(&self, a: RangeAction) -> Result<(), ToolkitError> {
        self.inner.widget.ensure_interactive()?;
        self.inner.range.apply(a).map(|_| ())
    }

    crate::signal_methods! {
        pub connect connect_changed(&ScrollbarChangeKind) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_value_changed(&f64) => [inner.value_changed];
        pub connect_after connect_value_changed_after(&f64) => [inner.value_changed];
        pub disconnect disconnect_value_changed => [inner.value_changed];
    }

    pub fn measure_axis(&self, contents: BoxMeasurement, orientation: BoxOrientation) -> Result<RequestedSize, ToolkitError> {
        let empty = RequestedSize::new(0, 0).map_err(|_| overflow_err())?;
        self.inner.range.measure_geometry(contents, RangeBorder::default(), orientation, empty)
    }

    pub(crate) fn input_layout(&self, value: f64) -> Result<RangeInputLayout, ToolkitError> {
        let boxes = self.gadget_boxes(value)?;
        let styles = &boxes.styles;
        let border = |s: &CssComputedStyle, mb: PixelRect| s.margin.inner_box(mb).map_err(ToolkitError::from);
        let mut steppers = [None; RANGE_STEPPER_SLOTS];
        let mut present = styles.steppers.iter();
        for s in STEPPERS {
            if let Some(rect) = boxes.steppers[s.index()] {
                let st = present.next().ok_or_else(boxes_err)?;
                let sensitive = boxes.geometry.steppers[s.index()].is_none_or(|g| g.sensitive);
                steppers[s.index()] = Some(RangeInputStepper { bounds: border(st, rect)?, backward: s.backward(), sensitive });
            }
        }
        // Keep the drag target as wide as the track while the visible thumb changes width.
        let thumb = boxes.geometry.thumb;
        let track = boxes.trough_content;
        let hit = match self.range().get_orientation() {
            BoxOrientation::Horizontal => PixelRect::new(thumb.x(), track.y(), thumb.width(), track.height())?,
            BoxOrientation::Vertical => PixelRect::new(track.x(), thumb.y(), track.width(), thumb.height())?,
        };
        Ok(RangeInputLayout {
            bounds: boxes.local, trough: border(&styles.trough, boxes.trough)?, trough_content: boxes.trough_content,
            slider: Some(thumb), slider_border: Some(hit), steppers,
        })
    }

    fn gadget_boxes(&self, value: f64) -> Result<Box<ScrollbarBoxes>, ToolkitError> {
        let a = self.widget().allocation();
        let local = PixelRect::new(0, 0, u32::try_from(a.width).unwrap_or(0), u32::try_from(a.height).unwrap_or(0))?;
        let styles = ScrollbarStyles::resolve(self)?;
        let mut snap = self.snapshot();
        snap.range.adjustment.value = finite(value)?;
        let orient = snap.range.orientation;
        let content = |s: &CssComputedStyle, mb: PixelRect| css_gadget_insets(s.clone()).map_err(|_| style_err())?.inner_box(mb);
        let extent = |axis| { let sz = styles.contents_extent(orient, axis)?; RequestedSize::new(sz, sz).map_err(|_| overflow_err()) };
        let measured = BoxMeasurement { horizontal: extent(BoxOrientation::Horizontal)?, vertical: extent(BoxOrientation::Vertical)? };
        let contents = self.inner.range.allocate_contents(content(&styles.root, local)?, measured, RangeBorder::default())?.contents;
        let inner = content(&styles.contents, contents)?;
        let along = |start: i64, len: i64| -> Result<PixelRect, ToolkitError> {
            let len = u32::try_from(len.max(0)).map_err(|_| overflow_err())?;
            Ok(match orient {
                BoxOrientation::Horizontal => PixelRect::new(start, inner.y(), len, inner.height())?,
                BoxOrientation::Vertical => PixelRect::new(inner.x(), start, inner.width(), len)?,
            })
        };
        // In a short viewport, share the available length instead of overlapping the arrows.
        let length = if orient == BoxOrientation::Horizontal { inner.width() } else { inner.height() };
        let limit = length / (styles.steppers.len() as u32).max(1);
        let mut sizes = [None; SCROLLBAR_STEPPER_COUNT];
        for (s, st) in STEPPERS.into_iter().filter(|s| snap.steppers.contains(*s)).zip(&styles.steppers) {
            sizes[s.index()] = Some(i64::from(gadget_extent(st, orient, stepper_content(st, orient))?.min(limit)));
        }
        let mut start = if orient == BoxOrientation::Horizontal { inner.x() } else { inner.y() };
        let mut end = add(start, i64::from(if orient == BoxOrientation::Horizontal { inner.width() } else { inner.height() }))?;
        let mut steppers = [None; SCROLLBAR_STEPPER_COUNT];
        for s in [ScrollbarStepper::BackwardLeading, ScrollbarStepper::ForwardLeading] {
            if let Some(sz) = sizes[s.index()] { steppers[s.index()] = Some(along(start, sz)?); start = add(start, sz)?; }
        }
        for s in [ScrollbarStepper::ForwardTrailing, ScrollbarStepper::BackwardTrailing] {
            if let Some(sz) = sizes[s.index()] { end = sub(end, sz)?; steppers[s.index()] = Some(along(end, sz)?); }
        }
        let trough = along(start, sub(end, start)?)?;
        let trough_content = content(&styles.trough, trough)?;
        let sl = |axis| { let sz = gadget_extent(&styles.slider, axis, 0)?; RequestedSize::new(sz, sz).map_err(|_| overflow_err()) };
        let slider = BoxMeasurement { horizontal: sl(BoxOrientation::Horizontal)?, vertical: sl(BoxOrientation::Vertical)? };
        let geometry = snap.compute_geometry(ScrollbarLayoutInput { widget: local, contents_margin: contents, trough: trough_content, steppers }, slider)?;
        Ok(Box::new(ScrollbarBoxes { local, contents, trough, trough_content, steppers, geometry, styles }))
    }

    fn draw(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let alloc = draw.widget.allocation();
        if alloc.width <= 0 || alloc.height <= 0 { return Ok(()); }
        let (local, contents, trough, geometry, steppers, slider) = {
            let b = self.gadget_boxes(self.inner.range.get_value())?;
            (b.local, b.contents, b.trough, b.geometry, b.steppers, b.styles.slider)
        };
        let w = self.widget();
        let input = self.input();
        let flags = |loc| {
            let st = input.as_ref().map_or_else(|| w.get_state_flags(), |i| i.gadget_state(loc));
            WidgetPathState::from_bits(st.bits()).map_err(|_| style_err())
        };
        let contents_node = (CONTENTS_NODE, &[][..], flags(RangeLocation::None)?);
        let trough_flags = flags(RangeLocation::Trough)?;
        let trough_node = (TROUGH_NODE, &[][..], trough_flags);
        let mut pass = Box::new(DrawPass {
            context: w.get_style_context().map_err(|_| style_err())?,
            painter: CssBoxPainter::new(draw.context.clip, crate::vector_path::FlattenOptions::default())?,
            draw,
            origin: (i64::from(alloc.x), i64::from(alloc.y)),
        });
        pass.node(&[], local, NodeInk::Box)?;
        pass.node(&[contents_node], contents, NodeInk::Box)?;
        pass.node(&[contents_node, trough_node], trough, NodeInk::Box)?;
        let snap = self.snapshot();
        if let Some(fill) = geometry.fill_level {
            let cls = if snap.range.effective_inverted { FILL_BOTTOM_CLASS } else { FILL_TOP_CLASS };
            pass.node(&[contents_node, trough_node, (FILL_NODE, &[cls][..], trough_flags)], fill, NodeInk::Box)?;
        }
        if w.has_visible_focus()? { pass.node(&[contents_node, trough_node], trough, NodeInk::Focus)?; }
        // Paint the same CSS animation sample used to measure the thumb.
        pass.painter.gadget(&CssGadget::new(slider)?, geometry.thumb.translated(pass.origin.0, pass.origin.1)?)?;
        let horiz = snap.range.orientation == BoxOrientation::Horizontal;
        for s in STEPPERS {
            let Some(rect) = steppers[s.index()] else { continue; };
            let cls = if s.backward() { BACKWARD_STEPPER_CLASS } else { FORWARD_STEPPER_CLASS };
            let angle = match (horiz, s.backward()) {
                (true, true) => STEPPER_ARROW_LEFT, (true, false) => STEPPER_ARROW_RIGHT,
                (false, true) => STEPPER_ARROW_UP, (false, false) => STEPPER_ARROW_DOWN,
            };
            let state = if geometry.steppers[s.index()].is_some_and(|g| !g.sensitive) {
                flags(RangeLocation::None)?.union(WidgetPathState::INSENSITIVE)
            } else {
                flags(RangeLocation::Stepper(s.index()))?
            };
            pass.node(&[contents_node, (STEPPER_NODE, &[cls][..], state)], rect, NodeInk::Arrow(angle))?;
        }
        pass.painter.finish(&draw.context)
    }
}

fn finite(v: f64) -> Result<f64, ToolkitError> { if v.is_finite() { Ok(v) } else { Err(overflow_err()) } }
fn add(a: i64, b: i64) -> Result<i64, ToolkitError> { a.checked_add(b).ok_or_else(overflow_err) }
fn sub(a: i64, b: i64) -> Result<i64, ToolkitError> { a.checked_sub(b).ok_or_else(overflow_err) }
fn local(c: i64, o: i64) -> Result<i64, ToolkitError> { i32::try_from(sub(c, o)?).map(i64::from).map_err(|_| overflow_err()) }
fn bounded_int(v: f64, lo: i64, hi: i64) -> Result<i64, ToolkitError> {
    if !v.is_finite() || v < lo as f64 || v > hi as f64 { Err(overflow_err()) } else { Ok(v as i64) }
}
fn contains_rect(b: PixelRect, c: PixelRect) -> bool {
    c.x() >= b.x() && c.y() >= b.y() && c.right() <= b.right() && c.bottom() <= b.bottom()
}
fn validate_boxes(snap: ScrollbarSnapshot, input: ScrollbarLayoutInput) -> Result<(), ToolkitError> {
    if input.widget.width() > MAX_PIXEL_COUNT || input.widget.height() > MAX_PIXEL_COUNT
        || !contains_rect(input.widget, input.contents_margin) || !contains_rect(input.contents_margin, input.trough)
    { return Err(boxes_err()); }
    for s in STEPPERS {
        let r = input.steppers[s.index()];
        if r.is_some() != snap.steppers.contains(s) || r.is_some_and(|r| !contains_rect(input.contents_margin, r)) {
            return Err(boxes_err());
        }
    }
    Ok(())
}

type NodeSpec<'a> = (&'a str, &'a [&'a str], WidgetPathState);
#[derive(Clone, Copy)]
enum NodeInk { Box, Focus, Arrow(f64) }

struct DrawPass<'a> { context: StyleContext, painter: CssBoxPainter, draw: &'a WidgetDraw, origin: (i64, i64) }

impl DrawPass<'_> {
    #[inline(never)]
    fn node(&mut self, path: &[NodeSpec<'_>], local: PixelRect, ink: NodeInk) -> Result<(), ToolkitError> {
        let mut cap = self.context.capture().map_err(|_| style_err())?;
        for (name, classes, state) in path { cap = cap.child(name, classes, *state).map_err(|_| style_err())?; }
        let gadget = CssGadget::new(cap.computed())?;
        let mb = local.translated(self.origin.0, self.origin.1)?;
        if let NodeInk::Focus = ink { return self.painter.outline(&gadget, mb); }
        self.painter.gadget(&gadget, mb)?;
        let NodeInk::Arrow(angle) = ink else { return Ok(()); };
        let content = gadget.content(mb)?;
        if content.is_empty() { return Ok(()); }
        let clip = crate::vector_render::VectorClipRect::from_rect(self.draw.context.clip).map_err(|_| boxes_err())?;
        let req = CssIconPaintRequest {
            bounds: LogicalRect { x: content.x() as f64, y: content.y() as f64, width: f64::from(content.width()), height: f64::from(content.height()) },
            clip: Some(clip),
            device_scale: self.draw.context.device_scale(),
            flatten: crate::vector_path::FlattenOptions::default(),
            image_resources: None,
            image_decode_options: crate::png::PngDecodeOptions { unmarked_profile: Some(crate::color::RgbProfile::Srgb), ..Default::default() },
        };
        self.painter.extend(req.paint_arrow_indicator(&cap, angle)?.clipped_fills);
        Ok(())
    }
}

struct ScrollbarBoxes {
    local: PixelRect, contents: PixelRect, trough: PixelRect, trough_content: PixelRect,
    steppers: [Option<PixelRect>; SCROLLBAR_STEPPER_COUNT], geometry: Geom, styles: ScrollbarStyles,
}

struct ScrollbarStyles {
    root: CssComputedStyle, contents: CssComputedStyle, trough: CssComputedStyle,
    slider: CssComputedStyle, fill: Option<CssComputedStyle>, steppers: Vec<CssComputedStyle>,
}

impl ScrollbarStyles {
    fn resolve(sb: &Scrollbar) -> Result<Self, ToolkitError> {
        let w = sb.widget();
        let ctx = w.get_style_context().map_err(|_| style_err())?;
        let flags = WidgetPathState::from_bits(w.get_state_flags().bits()).map_err(|_| style_err())?;
        let root = ctx.capture().map_err(|_| style_err())?;
        let child = |p: &StyleCapture, name: &str, cls: &[&str]| p.clone().child(name, cls, flags).map_err(|_| style_err());
        let contents = child(&root, CONTENTS_NODE, &[])?;
        let trough = child(&contents, TROUGH_NODE, &[])?;
        let mut thumb_flags = sb.input().map_or(flags, |i| {
            WidgetPathState::from_bits(i.gadget_state(RangeLocation::Slider).bits()).unwrap_or(flags)
        });
        if w.has_visible_focus()? { thumb_flags = thumb_flags.union(WidgetPathState::ACTIVE); }
        let slider = trough.clone().child(SLIDER_NODE, &[], thumb_flags)?.computed();
        let snap = sb.snapshot();
        let fill = snap.range.show_fill_level.then(|| {
            let cls = if snap.range.effective_inverted { FILL_BOTTOM_CLASS } else { FILL_TOP_CLASS };
            child(&trough, FILL_NODE, &[cls]).map(|c| c.computed())
        }).transpose()?;
        let mut steppers = Vec::with_capacity(SCROLLBAR_STEPPER_COUNT);
        for s in STEPPERS {
            if snap.steppers.contains(s) {
                let cls = if s.backward() { BACKWARD_STEPPER_CLASS } else { FORWARD_STEPPER_CLASS };
                steppers.push(child(&contents, STEPPER_NODE, &[cls])?.computed());
            }
        }
        Ok(Self {
            root: root.computed(), contents: contents.computed(), trough: trough.computed(),
            slider, fill, steppers,
        })
    }

    fn contents_extent(&self, orient: BoxOrientation, axis: BoxOrientation) -> Result<u32, ToolkitError> {
        let mut tc = gadget_extent(&self.slider, axis, 0)?;
        if let Some(f) = &self.fill { tc = tc.max(gadget_extent(f, axis, 0)?); }
        let mut children = gadget_extent(&self.trough, axis, tc)?;
        for s in &self.steppers {
            let req = gadget_extent(s, axis, stepper_content(s, axis))?;
            children = if axis == orient { children.checked_add(req).ok_or_else(overflow_err)? } else { children.max(req) };
        }
        gadget_extent(&self.contents, axis, children)
    }

    fn measure(&self, sb: &Scrollbar, axis: BoxOrientation) -> Result<RequestedSize, ToolkitError> {
        let orient = sb.inner.range.get_orientation();
        let ext = |a| { let sz = self.contents_extent(orient, a)?; RequestedSize::new(sz, sz).map_err(|_| overflow_err()) };
        let range = sb.measure_axis(BoxMeasurement { horizontal: ext(BoxOrientation::Horizontal)?, vertical: ext(BoxOrientation::Vertical)? }, axis)?;
        RequestedSize::new(gadget_extent(&self.root, axis, range.minimum())?, gadget_extent(&self.root, axis, range.natural())?)
            .map_err(|_| overflow_err())
    }
}

fn css_min(s: &CssComputedStyle, a: BoxOrientation) -> u32 {
    match a { BoxOrientation::Horizontal => s.minimum_width, BoxOrientation::Vertical => s.minimum_height }
}
fn stepper_content(s: &CssComputedStyle, a: BoxOrientation) -> u32 { if css_min(s, a) > 0 { 0 } else { STEPPER_DEFAULT_SIZE } }
fn gadget_extent(s: &CssComputedStyle, a: BoxOrientation, content: u32) -> Result<u32, ToolkitError> {
    let insets = css_gadget_insets(s.clone()).map_err(|_| style_err())?;
    let extra = match a { BoxOrientation::Horizontal => insets.horizontal(), BoxOrientation::Vertical => insets.vertical() };
    u32::try_from((i64::from(content.max(css_min(s, a))) + extra).max(0)).ok().filter(|v| *v <= MAX_PIXEL_COUNT).ok_or_else(overflow_err)
}

struct ScrollbarInputTarget(WeakScrollbar);
impl RangeInputTarget for ScrollbarInputTarget {
    fn range(&self) -> Option<RangeModel> { self.0.upgrade().map(|s| s.range()) }
    fn kind(&self) -> RangeInputKind { RangeInputKind::Scrollbar }
    fn layout(&self, value: f64) -> Result<RangeInputLayout, ToolkitError> {
        let err = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "range: geometry unavailable");
        self.0.upgrade().ok_or_else(err)?.input_layout(value).map_err(|_| err())
    }
}

struct ScrollbarWidgetClass(Weak<Inner>);
impl ScrollbarWidgetClass {
    fn input(&self) -> Option<RangeInput> { self.0.upgrade().and_then(|i| i.input.borrow().clone()) }
    fn measure(&self, orient: BoxOrientation) -> WidgetAxisSize {
        let Some(inner) = self.0.upgrade() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        let sb = Scrollbar { inner };
        let req = match sb.inner.layout_metrics.get() {
            Some(c) => sb.measure_axis(c, orient),
            None => ScrollbarStyles::resolve(&sb).and_then(|s| s.measure(&sb, orient)),
        };
        match req {
            Ok(r) => WidgetAxisSize { minimum: r.minimum() as i32, natural: r.natural() as i32 },
            Err(_) => WidgetAxisSize { minimum: -1, natural: -1 },
        }
    }
}

pub(crate) fn navigation_action(e: &WidgetEvent) -> Option<RangeAction> {
    let mask = crate::accelerator::AcceleratorPolicy::default().get_default_mod_mask();
    if !e.widget.is_effectively_sensitive() || e.event.get_state().unwrap_or(0) & mask != 0 {
        return None;
    }
    let key = e.event.get_keyval().and_then(crate::keysym::keyval_name);
    Some(match key.as_deref() {
        Some("Left" | "KP_Left") => RangeAction::StepLeft,
        Some("Right" | "KP_Right") => RangeAction::StepRight,
        Some("Up" | "KP_Up") => RangeAction::StepUp,
        Some("Down" | "KP_Down") => RangeAction::StepDown,
        Some("Page_Up" | "Prior" | "KP_Page_Up" | "KP_Prior") => RangeAction::PageUp,
        Some("Page_Down" | "Next" | "KP_Page_Down" | "KP_Next") => RangeAction::PageDown,
        Some("Home" | "KP_Home") => RangeAction::Start,
        Some("End" | "KP_End") => RangeAction::End,
        _ => return None,
    })
}

impl WidgetClass for ScrollbarWidgetClass {
    fn preferred_size(&self, _: &WidgetState, axis: crate::widget_layout::WidgetLayoutAxis, _: i32) -> WidgetAxisSize {
        self.measure(if axis == crate::widget_layout::WidgetLayoutAxis::Horizontal { BoxOrientation::Horizontal } else { BoxOrientation::Vertical })
    }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.size_allocate_default(alloc)?;
        if let Some(i) = self.input() {
            i.allocate(alloc).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        }
        Ok(())
    }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        match self.input() { Some(i) => i.realize(w), None => w.realize_default() }
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        let i = self.input();
        Box::pin(async move { match i { Some(i) => i.map(w).await, None => w.map_default().await } })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        let i = self.input();
        Box::pin(async move { match i { Some(i) => i.unmap(w).await, None => w.unmap_default().await } })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        let i = self.input();
        Box::pin(async move { match i { Some(i) => i.unrealize(w).await, None => w.unrealize_default().await } })
    }
    fn event(&self, e: &WidgetEvent) -> bool { self.input().is_some_and(|i| i.event(e)) }
    fn scroll_event(&self, e: &WidgetEvent) -> bool { self.input().is_some_and(|i| i.scroll_event(e)) }
    fn state_flags_changed(&self, c: &WidgetStateFlagsChange) { if let Some(i) = self.input() { i.state_flags_changed(c); } }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(inner) = self.0.upgrade() else { return Ok(false); };
        Scrollbar { inner }.draw(draw).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))?;
        Ok(false)
    }
    fn key_press_event(&self, e: &WidgetEvent) -> bool {
        if self.input().is_some_and(|i| i.key_press(e)) { return true; }
        if e.widget.key_event_default(e) { return true; }
        let Some(action) = navigation_action(e) else { return false; };
        self.0.upgrade().is_some_and(|i| i.range.move_slider(action).is_ok())
    }
    fn grab_notify(&self, _: &WidgetState, was_shadowed: bool) {
        if let Some(i) = self.input() { i.grab_notify(was_shadowed); }
    }
}
