//! Module: hex_toolkit::scale
//! Purpose: Numeric Scale widget, marks, formatting, CSS gadget layout, and vector painting.

use crate::adjustment::Adjustment;
use crate::box_layout::{BoxMeasurement, BoxOrientation};
use crate::css::CssComputedStyle;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::layout::RequestedSize;
use crate::range::{RangeAction, RangeChange, RangeModel, RangeSnapshot, RangeTextDirection};
use crate::signal::{HandlerId, Signal};
use crate::style_context::StyleContext;
use crate::text_attributes::{TEXT_FONT_SCALE, TextAttributeKey, TextAttributesValues, TextFontDescription};
use crate::text_layout::{
    ItemizedTextLayout, ItemizedTextLineOptions, ItemizedTextSpan, ShapedTextLayout,
    ShapedTextLayoutOptions, ShapedTextWrapMode,
};
use crate::text_markup::TextMarkup;
use crate::text_run::TextShapeDirection;
use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{VectorClipRect, VectorClippedPaintFill, VectorPaint, VectorPaintFill};
use crate::widget::{LabelRenderServices, WidgetChange, WidgetDraw, WidgetEvent, WidgetNativeClassFuture, WidgetState, WidgetStateFlagsChange};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutDirection};
use crate::widget_paint::WidgetPaintPadding;
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

crate::define_property_enum! {
    pub enum ScaleProperty {
        Digits => "digits",
        DrawValue => "draw-value",
        HasOrigin => "has-origin",
        ValuePosition => "value-pos",
    }
}

pub const MAX_SCALE_DIGITS: i32 = 64;
pub const DEFAULT_SCALE_DIGITS: i32 = 1;
pub const SCALE_NO_ROUNDING: i32 = -1;
pub const SCALE_RANGE_CONSTRUCTOR_MAX_DIGITS: i32 = 5;
pub const SCALE_PAGE_MULTIPLIER: f64 = 10.0;
pub const SCALE_MARK_SEPARATION: u32 = 4;

const DEFAULT_FIXED_POINT_DIGITS: usize = 6;
const NEGATIVE_ZERO_BUFFER_CAPACITY: usize = 8;
const MAX_METRIC_EXTENT: u32 = i32::MAX as u32;
const CONTENTS_NODE: &str = "contents";
const TROUGH_NODE: &str = "trough";
const SLIDER_NODE: &str = "slider";
const HIGHLIGHT_NODE: &str = "highlight";
const FILL_NODE: &str = "fill";
const VALUE_NODE: &str = "value";
const MARKS_NODE: &str = "marks";
const MARK_NODE: &str = "mark";
const INDICATOR_NODE: &str = "indicator";
const LABEL_NODE: &str = "label";
const TOP_CLASS: &str = "top";
const BOTTOM_CLASS: &str = "bottom";
const MARKS_BEFORE_CLASS: &str = "marks-before";
const MARKS_AFTER_CLASS: &str = "marks-after";
const HAS_MARKS_ABOVE_CLASS: &str = "scale-has-marks-above";
const HAS_MARKS_BELOW_CLASS: &str = "scale-has-marks-below";
const INDICATOR_LINE_WIDTH: f64 = 1.0;
const HALF_PIXEL: f64 = 0.5;
const QUARTER_ARC_KAPPA: f64 = 0.552_284_749_830_793_6;
const BOX_SIDE_COUNT: usize = 4;

fn scale_err(kind: ErrorKind, detail: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, kind, detail)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScalePosition { Left, Right, Top, Bottom }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScaleMarkSide { Before, After }

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ScaleMarkId { owner: OwnerId, sequence: u64 }

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleMark { pub id: ScaleMarkId, pub value: f64, pub side: ScaleMarkSide, pub label: Option<String> }

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleSnapshot {
    pub range: RangeSnapshot,
    pub digits: i32,
    pub round_digits: i32,
    pub draw_value: bool,
    pub has_origin: bool,
    pub value_position: ScalePosition,
    pub marks: Vec<ScaleMark>,
}

impl ScaleSnapshot {
    pub fn action_request(&self, action: RangeAction) -> Result<f64, ToolkitError> {
        let num = self.range.adjustment;
        let backward = match action {
            RangeAction::StepBackward | RangeAction::PageBackward => true,
            RangeAction::StepLeft | RangeAction::StepUp | RangeAction::PageLeft | RangeAction::PageUp => !self.range.effective_inverted,
            RangeAction::StepRight | RangeAction::StepDown | RangeAction::PageRight | RangeAction::PageDown => self.range.effective_inverted,
            _ => false,
        };
        let page = matches!(action, RangeAction::PageBackward | RangeAction::PageForward | RangeAction::PageLeft | RangeAction::PageRight | RangeAction::PageUp | RangeAction::PageDown);
        let mut req = match action {
            RangeAction::None | RangeAction::Jump => return Ok(num.value),
            RangeAction::Start => return Ok(num.lower),
            RangeAction::End => return Ok(num.upper - num.page_size),
            _ => {
                let step = if page { num.page_increment } else { num.step_increment };
                finite(if backward { num.value - step } else { num.value + step })?
            }
        };
        for m in &self.marks {
            if (num.value < m.value && m.value < req) || (num.value > m.value && m.value > req) {
                req = m.value;
                break;
            }
        }
        Ok(req)
    }

    pub fn geometry(&self, input: ScaleLayoutInput, metrics: &ScaleLayoutMetrics) -> Result<ScaleGeometry, ToolkitError> {
        let resolved = resolve_metrics(self, metrics)?;
        validate_boxes(input)?;
        let orient = self.range.orientation;
        let raw_slider = slider_rect(self, input, metrics.slider, self.range.adjustment.value)?;
        let slider = (self.range.adjustment.lower != self.range.adjustment.upper).then_some(raw_slider);
        let value_label = self.draw_value.then(|| value_rect(self, input.range_margin, raw_slider, metrics.value)).transpose()?;
        let highlight = self.has_origin.then(|| highlight_rect(self, input.trough_content, raw_slider, metrics.highlight_minimum_length)).transpose()?;
        let mut stops = Vec::with_capacity(self.marks.len());
        for m in &self.marks {
            let sl = slider_rect(self, input, metrics.slider, m.value)?;
            stops.push(overflow(main_origin(sl, orient).checked_add(i64::from(main_size(slider_size(sl), orient) / 2)))?);
        }
        let mut min_before = main_origin(input.widget_bounds, orient);
        let mut min_after = min_before;
        let mut mark_bands = [None, None];
        for (i, side) in [ScaleMarkSide::Before, ScaleMarkSide::After].into_iter().enumerate() {
            if self.marks.iter().any(|m| m.side == side) {
                let before = side == ScaleMarkSide::Before;
                let cross = if before { resolved.before_cross } else { resolved.after_cross };
                mark_bands[i] = Some(mark_band(orient, input.contents_margin, before, cross)?);
            }
        }
        let mut marks = Vec::with_capacity(self.marks.len());
        for (i, m) in self.marks.iter().enumerate() {
            let metric = resolved.ordered[i];
            let before = m.side == ScaleMarkSide::Before;
            let next = self.marks.iter().enumerate().skip(i + 1)
                .find(|(_, c)| c.side == m.side).map(|(n, _)| stops[n])
                .unwrap_or(main_end(input.widget_bounds, orient));
            let maximum = overflow(next.checked_sub(i64::from(metrics.mark_separation)))?;
            let minimum = if before { min_before } else { min_after };
            let size = main_size(metric.minimum, orient);
            let mut start = overflow(stops[i].checked_sub(i64::from(size / 2)))?.max(minimum);
            if overflow(start.checked_add(i64::from(size)))? > maximum {
                start = overflow(maximum.checked_sub(i64::from(size)))?;
            }
            start = start.max(0);
            let following = overflow(start.checked_add(i64::from(size)).and_then(|e| e.checked_add(i64::from(metrics.mark_separation))))?;
            if before { min_before = following; } else { min_after = following; }
            let si = usize::from(!before);
            let band = inset_rect(mark_bands[si].ok_or(scale_err(ErrorKind::InvalidArgument, "scale: invalid metrics"))?, metrics.marks_insets[si])?;
            let bounds = if orient == BoxOrientation::Horizontal {
                PixelRect::new(start, band.y(), size, band.height())?
            } else {
                PixelRect::new(band.x(), start, band.width(), size)?
            };
            let content = inset_rect(bounds, metric.insets)?;
            let indicator = indicator_rect(orient, content, stops[i], before, metric.indicator)?;
            let label = m.label.is_some().then(|| mark_label_rect(orient, content, indicator, before)).transpose()?;
            marks.push(ScaleMarkGeometry { id: m.id, stop_position: stops[i], bounds, indicator, label });
        }
        Ok(ScaleGeometry {
            widget_bounds: input.widget_bounds, trough: input.trough_content,
            fill_level: self.range.fill_geometry(input.trough_content)?,
            slider, highlight, value_label, marks, mark_bands,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScaleSize { pub width: u32, pub height: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScaleLayoutInput {
    pub widget_bounds: PixelRect,
    pub range_margin: PixelRect,
    pub contents_margin: PixelRect,
    pub trough_content: PixelRect,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScaleMarkMetrics {
    pub id: ScaleMarkId,
    pub minimum: ScaleSize,
    pub indicator: ScaleSize,
    pub insets: WidgetPaintPadding,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScaleLayoutMetrics {
    pub slider: ScaleSize,
    pub value: ScaleSize,
    pub highlight_minimum_length: u32,
    pub mark_separation: u32,
    pub marks: Vec<ScaleMarkMetrics>,
    pub marks_insets: [WidgetPaintPadding; 2],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScaleMarkGeometry {
    pub id: ScaleMarkId,
    pub stop_position: i64,
    pub bounds: PixelRect,
    pub indicator: PixelRect,
    pub label: Option<PixelRect>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScaleGeometry {
    pub widget_bounds: PixelRect,
    pub trough: PixelRect,
    pub fill_level: Option<PixelRect>,
    pub slider: Option<PixelRect>,
    pub highlight: Option<PixelRect>,
    pub value_label: Option<PixelRect>,
    pub marks: Vec<ScaleMarkGeometry>,
    pub mark_bands: [Option<PixelRect>; 2],
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScaleLayoutOffsets { pub x: i64, pub y: i64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScaleChangeKind { Policy, Marks, RangeChanged, ValueChanged, Formatter }

type Formatter = Rc<dyn Fn(f64) -> Option<String>>;

struct State {
    digits: i32,
    draw_value: bool,
    has_origin: bool,
    value_position: ScalePosition,
    marks: Vec<ScaleMark>,
    next_mark: u64,
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    widget: WidgetState,
    range: RangeModel,
    orientation_style: crate::range::RangeOrientationStyle,
    state: RefCell<State>,
    value_layout_offsets: Cell<ScaleLayoutOffsets>,
    render_error: RefCell<Option<ToolkitError>>,
    formatter: RefCell<Option<Formatter>>,
    format_value: Signal<f64, Option<String>>,
    format_after: Signal<f64, Option<String>>,
    format_stops: RefCell<Vec<Rc<Cell<bool>>>>,
    changed: Signal<ScaleChangeKind>,
    value_changed: Signal<f64>,
    input: RefCell<Option<crate::range_input::RangeInput>>,
}

#[derive(Clone)]
pub struct Scale { inner: Rc<Inner> }

crate::impl_rc_handle!(Scale => Inner, inner);
pub type WeakScale = crate::handle::WeakHandle<Scale>;

struct ScaleStopSource(WeakScale);
impl crate::range::RangeStopSource for ScaleStopSource {
    fn target(&self, before: f64, req: f64) -> Result<f64, ToolkitError> {
        let scale = self.0.upgrade().ok_or(scale_err(ErrorKind::Unavailable, "range: geometry unavailable"))?;
        Ok(scale.marks().into_iter().find(|m| (before < m.value && m.value < req) || (before > m.value && m.value > req))
            .map_or(req, |m| m.value))
    }
}

struct ScaleInputTarget(WeakScale);
impl crate::range_input::RangeInputTarget for ScaleInputTarget {
    fn range(&self) -> Option<RangeModel> { self.0.upgrade().map(|s| s.range()) }
    fn kind(&self) -> crate::range_input::RangeInputKind { crate::range_input::RangeInputKind::Scale }
    fn layout(&self, value: f64) -> Result<crate::range_input::RangeInputLayout, ToolkitError> {
        let scale = self.0.upgrade().ok_or(scale_err(ErrorKind::Unavailable, "range: geometry unavailable"))?;
        scale.input_layout(value).map_err(|_| scale_err(ErrorKind::Unavailable, "range: geometry unavailable"))
    }
    fn snap_values(&self) -> Vec<f64> {
        self.0.upgrade().map_or_else(Vec::new, |s| s.marks().into_iter().map(|m| m.value).collect())
    }
}

struct FormatFrame<'a>(&'a RefCell<Vec<Rc<Cell<bool>>>>);
impl Drop for FormatFrame<'_> { fn drop(&mut self) { self.0.borrow_mut().pop(); } }

impl Scale {
    pub fn new(orientation: BoxOrientation, adjustment: Option<Adjustment>) -> Result<Self, ToolkitError> {
        Self::construct(orientation, adjustment, "GtkScale")
    }
    pub fn horizontal(adjustment: Option<Adjustment>) -> Result<Self, ToolkitError> {
        Self::construct(BoxOrientation::Horizontal, adjustment, "GtkHScale")
    }
    pub fn vertical(adjustment: Option<Adjustment>) -> Result<Self, ToolkitError> {
        Self::construct(BoxOrientation::Vertical, adjustment, "GtkVScale")
    }

    fn construct(orientation: BoxOrientation, adjustment: Option<Adjustment>, nominal: &'static str) -> Result<Self, ToolkitError> {
        let adjustment = match adjustment { Some(a) => a, None => Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0)? };
        let range = RangeModel::new(adjustment, orientation);
        range.set_flippable(true);
        range.set_slider_size_fixed(true);
        range.set_round_digits(DEFAULT_SCALE_DIGITS);
        let scale = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                owner: OwnerId::new(),
                widget: WidgetState::with_builtin_class(Rc::new(ScaleWidgetClass(weak.clone())), nominal, "scale"),
                range,
                orientation_style: crate::range::RangeOrientationStyle::new(),
                state: RefCell::new(State {
                    digits: DEFAULT_SCALE_DIGITS, draw_value: true, has_origin: true,
                    value_position: ScalePosition::Top, marks: Vec::new(), next_mark: 0,
                }),
                value_layout_offsets: Cell::new(ScaleLayoutOffsets::default()),
                render_error: RefCell::new(None),
                formatter: RefCell::new(None),
                format_value: Signal::new(),
                format_after: Signal::new(),
                format_stops: RefCell::new(Vec::new()),
                changed: Signal::new(),
                value_changed: Signal::new(),
                input: RefCell::new(None),
            }),
        };
        let input = crate::range_input::RangeInput::new(&scale.widget(), Box::new(ScaleInputTarget(scale.downgrade())))
            .map_err(|e| render_failure("range input", e))?;
        scale.inner.input.replace(Some(input));
        scale.widget().set_can_focus(true)?;
        scale.synchronize_orientation_style()?;
        scale.range().bind_geometry_owner(&scale.widget())?;
        let weak = scale.downgrade();
        scale.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(s)) = (c, weak.upgrade()) {
                drop(s.inner.formatter.replace(None));
                s.inner.format_value.disconnect_all();
                s.inner.format_after.disconnect_all();
                s.inner.changed.disconnect_all();
                s.inner.value_changed.disconnect_all();
            }
        })?;
        scale.range().bind_stop_source(Rc::new(ScaleStopSource(scale.downgrade())));
        let weak = scale.downgrade();
        scale.range().connect_changed(move |_: &RangeChange| {
            if let Some(s) = weak.upgrade() {
                let _ = s.synchronize_orientation_style();
                s.inner.changed.emit(&ScaleChangeKind::RangeChanged);
                s.refresh(true);
            }
        });
        let weak = scale.downgrade();
        scale.range().connect_value_changed(move |r| {
            if let Some(s) = weak.upgrade() {
                s.inner.changed.emit(&ScaleChangeKind::ValueChanged);
                s.inner.value_changed.emit(&r.adjustment.value);
                // Drawing records the new thumb and label positions inside the existing allocation.
                let _ = s.widget().queue_draw();
            }
        });
        Ok(scale)
    }

    pub fn with_range(orientation: BoxOrientation, min: f64, max: f64, step: f64) -> Result<Self, ToolkitError> {
        Self::construct_with_range(orientation, min, max, step, "GtkScale")
    }
    pub fn horizontal_with_range(min: f64, max: f64, step: f64) -> Result<Self, ToolkitError> {
        Self::construct_with_range(BoxOrientation::Horizontal, min, max, step, "GtkHScale")
    }
    pub fn vertical_with_range(min: f64, max: f64, step: f64) -> Result<Self, ToolkitError> {
        Self::construct_with_range(BoxOrientation::Vertical, min, max, step, "GtkVScale")
    }

    fn construct_with_range(orient: BoxOrientation, min: f64, max: f64, step: f64, nominal: &'static str) -> Result<Self, ToolkitError> {
        if !min.is_finite() || !max.is_finite() || !step.is_finite() { return Err(scale_err(ErrorKind::InvalidArgument, "scale: non finite")); }
        if min >= max { return Err(scale_err(ErrorKind::InvalidArgument, "scale: invalid range")); }
        if step == 0.0 { return Err(scale_err(ErrorKind::InvalidArgument, "scale: zero step")); }
        let page = finite(step * SCALE_PAGE_MULTIPLIER)?;
        let digits = if step.abs() >= 1.0 { 0 } else { (-step.abs().log10().floor()).min(f64::from(SCALE_RANGE_CONSTRUCTOR_MAX_DIGITS)) as i32 };
        let scale = Self::construct(orient, Some(Adjustment::new(min, min, max, step, page, 0.0)?), nominal)?;
        scale.inner.state.borrow_mut().digits = digits;
        scale.inner.range.set_round_digits(digits);
        Ok(scale)
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn range(&self) -> RangeModel { self.inner.range.clone() }
    pub fn adjustment(&self) -> Adjustment { self.inner.range.adjustment() }
    pub fn downgrade(&self) -> WeakScale { crate::handle::RcHandle::downgrade(self) }
    pub fn digits(&self) -> i32 { self.inner.state.borrow().digits }
    pub fn draw_value(&self) -> bool { self.inner.state.borrow().draw_value }
    pub fn has_origin(&self) -> bool { self.inner.state.borrow().has_origin }
    pub fn value_position(&self) -> ScalePosition { self.inner.state.borrow().value_position }
    pub fn round_digits(&self) -> i32 { self.inner.range.get_round_digits() }
    pub fn value(&self) -> f64 { self.inner.range.get_value() }
    pub fn marks(&self) -> Vec<ScaleMark> { self.snapshot().marks }
    pub fn take_render_error(&self) -> Option<ToolkitError> { self.inner.render_error.borrow_mut().take() }
    pub fn get_layout_offsets(&self) -> ScaleLayoutOffsets { self.get_layout_offsets_default() }
    pub(crate) fn get_layout_offsets_default(&self) -> ScaleLayoutOffsets {
        if self.draw_value() { self.inner.value_layout_offsets.get() } else { ScaleLayoutOffsets::default() }
    }
    fn input(&self) -> Option<crate::range_input::RangeInput> { self.inner.input.borrow().clone() }

    pub fn snapshot(&self) -> ScaleSnapshot {
        let s = self.inner.state.borrow();
        let range = self.inner.range.snapshot();
        let mut marks = s.marks.clone();
        sort_marks(&mut marks, range.inverted);
        ScaleSnapshot { range, digits: s.digits, round_digits: range.round_digits, draw_value: s.draw_value, has_origin: s.has_origin, value_position: s.value_position, marks }
    }

    fn refresh(&self, resize: bool) {
        let _ = if resize { self.widget().queue_resize_and_draw() } else { self.widget().queue_draw() };
    }

    fn synchronize_orientation_style(&self) -> Result<(), ToolkitError> {
        let orient = self.inner.range.snapshot().orientation;
        self.inner.orientation_style.synchronize(&self.widget(), &self.range(), orient)?;
        Ok(())
    }

    fn policy_changed(&self, prop: ScaleProperty, resize: bool) {
        self.inner.changed.emit(&ScaleChangeKind::Policy);
        self.widget().notify_property(prop.name());
        self.refresh(resize);
    }

    pub fn set_digits(&self, digits: i32) {
        if self.widget().is_destroyed() { return; }
        let digits = digits.clamp(SCALE_NO_ROUNDING, MAX_SCALE_DIGITS);
        if self.digits() == digits { return; }
        self.inner.state.borrow_mut().digits = digits;
        if self.draw_value() { self.inner.range.set_round_digits(digits); }
        self.policy_changed(ScaleProperty::Digits, true);
    }

    pub fn set_draw_value(&self, draw: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.draw_value() == draw { return Ok(()); }
        self.inner.state.borrow_mut().draw_value = draw;
        self.inner.value_layout_offsets.set(ScaleLayoutOffsets::default());
        self.inner.range.set_round_digits(if draw { self.digits() } else { SCALE_NO_ROUNDING });
        self.policy_changed(ScaleProperty::DrawValue, true);
        Ok(())
    }

    pub fn set_has_origin(&self, origin: bool) {
        if !self.widget().is_destroyed() && self.has_origin() != origin {
            self.inner.state.borrow_mut().has_origin = origin;
            self.policy_changed(ScaleProperty::HasOrigin, true);
        }
    }

    pub fn set_value_position(&self, pos: ScalePosition) {
        if !self.widget().is_destroyed() && self.value_position() != pos {
            self.inner.state.borrow_mut().value_position = pos;
            self.policy_changed(ScaleProperty::ValuePosition, true);
        }
    }

    pub fn set_round_digits(&self, digits: i32) {
        if self.widget().is_destroyed() { return; }
        let digits = digits.clamp(SCALE_NO_ROUNDING, MAX_SCALE_DIGITS);
        if self.round_digits() != digits {
            self.inner.range.set_round_digits(digits);
            self.inner.changed.emit(&ScaleChangeKind::Policy);
        }
    }

    pub fn set_orientation(&self, o: BoxOrientation) { self.inner.range.set_orientation(o); }
    pub fn set_inverted(&self, inv: bool) { self.inner.range.set_inverted(inv); }
    pub fn set_text_direction(&self, dir: RangeTextDirection) { self.inner.range.set_text_direction(dir); }
    pub fn set_adjustment(&self, adj: Adjustment) { self.inner.range.set_adjustment(adj); }
    pub fn set_value(&self, value: f64) -> Result<(), ToolkitError> { self.inner.range.set_value(value)?; Ok(()) }
    pub fn input_value(&self, requested: f64) -> Result<(), ToolkitError> { self.change_input(RangeAction::Jump, requested) }
    pub(crate) fn change_input(&self, action: RangeAction, requested: f64) -> Result<(), ToolkitError> {
        self.inner.range.change_value(action, requested)?;
        Ok(())
    }
    pub fn user_input_value(&self, requested: f64) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        self.input_value(requested)
    }
    pub fn apply(&self, action: RangeAction) -> Result<(), ToolkitError> {
        if matches!(action, RangeAction::None | RangeAction::Jump) { return Ok(()); }
        let req = self.snapshot().action_request(action)?;
        self.change_input(self.range().canonical_scroll_action(action), req)
    }
    pub fn move_slider(&self, action: RangeAction) -> Result<(), ToolkitError> { self.range().move_slider(action)?; Ok(()) }
    pub fn user_apply(&self, action: RangeAction) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        self.apply(action)
    }
    pub fn set_bounds(&self, lower: f64, upper: f64) -> Result<(), ToolkitError> { self.inner.range.set_range(lower, upper)?; Ok(()) }
    pub fn set_increments(&self, step: f64, page: f64) -> Result<(), ToolkitError> { self.inner.range.set_increments(step, page)?; Ok(()) }

    pub fn add_mark(&self, value: f64, position: ScalePosition, label: Option<&str>) -> Result<ScaleMarkId, ToolkitError> {
        self.widget().ensure_live()?;
        if !value.is_finite() { return Err(scale_err(ErrorKind::InvalidArgument, "scale: non finite")); }
        let inverted = self.inner.range.snapshot().inverted;
        let id = {
            let mut s = self.inner.state.borrow_mut();
            s.next_mark += 1;
            let id = ScaleMarkId { owner: self.inner.owner, sequence: s.next_mark };
            sort_marks(&mut s.marks, inverted);
            let idx = s.marks.partition_point(|m| if inverted { m.value > value } else { m.value < value });
            let side = if matches!(position, ScalePosition::Left | ScalePosition::Top) { ScaleMarkSide::Before } else { ScaleMarkSide::After };
            s.marks.insert(idx, ScaleMark { id, value, side, label: label.map(str::to_owned) });
            id
        };
        self.marks_changed();
        Ok(id)
    }

    pub fn remove_mark(&self, id: ScaleMarkId) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        {
            let mut s = self.inner.state.borrow_mut();
            let idx = s.marks.iter().position(|m| m.id == id).ok_or(scale_err(ErrorKind::ForeignChild, "scale: foreign or unknown mark"))?;
            s.marks.remove(idx);
        }
        self.marks_changed();
        Ok(())
    }

    pub fn clear_marks(&self) {
        if self.widget().is_destroyed() { return; }
        let removed = std::mem::take(&mut self.inner.state.borrow_mut().marks);
        if removed.is_empty() { self.update_mark_classes(); self.refresh(true); } else { self.marks_changed(); }
    }

    fn marks_changed(&self) {
        self.update_mark_classes();
        self.inner.changed.emit(&ScaleChangeKind::Marks);
        self.refresh(true);
    }

    fn update_mark_classes(&self) {
        let (before, after) = {
            let s = self.inner.state.borrow();
            (s.marks.iter().any(|m| m.side == ScaleMarkSide::Before), s.marks.iter().any(|m| m.side == ScaleMarkSide::After))
        };
        let Ok(ctx) = self.widget().get_style_context() else { return; };
        for (present, classes) in [(before, [MARKS_BEFORE_CLASS, HAS_MARKS_ABOVE_CLASS]), (after, [MARKS_AFTER_CLASS, HAS_MARKS_BELOW_CLASS])] {
            for class in classes {
                if present { let _ = ctx.add_class(class); } else { ctx.remove_class(class); }
            }
        }
    }

    pub fn set_formatter(&self, f: impl Fn(f64) -> Option<String> + 'static) { self.replace_formatter(Some(Rc::new(f))); }
    pub fn clear_formatter(&self) { self.replace_formatter(None); }

    fn replace_formatter(&self, formatter: Option<Formatter>) {
        drop(self.inner.formatter.replace(formatter));
        self.inner.changed.emit(&ScaleChangeKind::Formatter);
        self.refresh(true);
    }

    pub fn format_value(&self, value: f64) -> String {
        self.emit_format_value(value).unwrap_or_else(|| default_format(value, self.digits()))
    }

    pub fn emit_format_value(&self, value: f64) -> Option<String> {
        let stopped = Rc::new(Cell::new(false));
        self.inner.format_stops.borrow_mut().push(stopped.clone());
        let _frame = FormatFrame(&self.inner.format_stops);
        let (ord, aft) = (self.inner.format_value.snapshot_ids(), self.inner.format_after.snapshot_ids());
        let mut res = None;
        self.inner.format_value.emit_in(&value, &ord, |_, t| { res = t; res.is_some() }, || stopped.get());
        if res.is_none() && !stopped.get() {
            if let Some(f) = self.inner.formatter.borrow().clone() { res = f(value); }
        }
        if res.is_none() && !stopped.get() {
            self.inner.format_after.emit_in(&value, &aft, |_, t| { res = t; res.is_some() }, || stopped.get());
        }
        res
    }

    pub fn stop_format_value_emission(&self) -> bool {
        self.inner.format_stops.borrow().last().map(|s| s.set(true)).is_some()
    }

    pub fn get_layout(&self) -> Result<Option<ShapedTextLayout>, ToolkitError> {
        if !self.draw_value() { return Ok(None); }
        let w = self.widget();
        let ctx = w.get_style_context()?;
        let flags = WidgetPathState::from_bits(w.get_state_flags().bits()).map_err(|e| render_failure("state flags", e))?;
        let text = ScaleText::resolve(&w, &ctx, flags)?;
        text.value_layout(&self.format_value(self.value())).map(Some)
    }

    fn record_frame(&self, frame: &ScaleFrame) {
        self.range().record_geometry(frame.contents, frame.slider);
        self.inner.value_layout_offsets.set(frame.value.map_or_else(ScaleLayoutOffsets::default, |v| ScaleLayoutOffsets { x: v.content.x(), y: v.content.y() }));
    }

    pub(crate) fn input_layout(&self, value: f64) -> Result<crate::range_input::RangeInputLayout, ToolkitError> {
        let a = self.widget().allocation();
        let local = PixelRect::new(0, 0, u32::try_from(a.width).unwrap_or(0), u32::try_from(a.height).unwrap_or(0))?;
        let mut r = ScaleRenderer::new(self)?;
        r.snapshot.range.adjustment.value = finite(value)?;
        let frame = r.allocate(local)?;
        let trough = r.trough.style.margin.inner_box(frame.trough)?;
        let slider_border = r.slider.style.margin.inner_box(frame.slider)?;
        Ok(crate::range_input::RangeInputLayout {
            bounds: local, trough, trough_content: frame.geometry.trough,
            slider: frame.geometry.slider, slider_border: frame.geometry.slider.map(|_| slider_border),
            steppers: [None; crate::range_input::RANGE_STEPPER_SLOTS],
        })
    }

    pub fn connect_format_value(&self, f: impl Fn(f64) -> Option<String> + 'static) -> HandlerId { self.inner.format_value.connect(move |v| f(*v)) }
    pub fn connect_format_value_after(&self, f: impl Fn(f64) -> Option<String> + 'static) -> HandlerId { self.inner.format_after.connect(move |v| f(*v)) }
    pub fn disconnect_format_value(&self, h: HandlerId) -> bool { self.inner.format_value.disconnect(h) || self.inner.format_after.disconnect(h) }
    pub fn set_format_value_handler_blocked(&self, h: HandlerId, b: bool) -> bool {
        self.inner.format_value.set_blocked(h, b) || self.inner.format_after.set_blocked(h, b)
    }

    crate::signal_methods! {
        pub connect connect_changed(&ScaleChangeKind) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_value_changed(&f64) => [inner.value_changed];
        pub connect_after connect_value_changed_after(&f64) => [inner.value_changed];
        pub disconnect disconnect_value_changed => [inner.value_changed];
    }
}

struct ScaleWidgetClass(Weak<Inner>);

impl ScaleWidgetClass {
    fn scale(&self) -> Option<Scale> { self.0.upgrade().map(|inner| Scale { inner }) }
    fn measure(&self, orient: BoxOrientation) -> WidgetAxisSize {
        let unmeasured = WidgetAxisSize { minimum: -1, natural: -1 };
        let Some(scale) = self.scale() else { return unmeasured; };
        match ScaleRenderer::new(&scale).and_then(|r| r.measure(orient)) {
            Ok(req) => WidgetAxisSize { minimum: req.minimum() as i32, natural: req.natural() as i32 },
            Err(err) => { scale.inner.render_error.replace(Some(err)); unmeasured }
        }
    }
}

impl crate::widget::WidgetClass for ScaleWidgetClass {
    fn preferred_size(&self, _: &WidgetState, axis: crate::widget_layout::WidgetLayoutAxis, _: i32) -> WidgetAxisSize {
        self.measure(if axis == crate::widget_layout::WidgetLayoutAxis::Horizontal { BoxOrientation::Horizontal } else { BoxOrientation::Vertical })
    }

    fn size_allocate(&self, widget: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        let scale = self.scale().ok_or(scale_err(ErrorKind::Stale, "widget class: stale operation"))?;
        widget.size_allocate_default(alloc)?;
        if let Some(input) = scale.input() {
            input.allocate(alloc).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        }
        match gdk_pixel_rect(alloc).and_then(|b| ScaleRenderer::new(&scale)?.allocate(b)).and_then(|f| { scale.record_frame(&f); f.clip() }) {
            Ok(clip) => widget.set_clip(clip),
            Err(err) => { scale.inner.render_error.replace(Some(err)); Ok(()) }
        }
    }

    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        match self.scale().and_then(|s| s.input()) { Some(i) => i.realize(w), None => w.realize_default() }
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        let input = self.scale().and_then(|s| s.input());
        Box::pin(async move { match input { Some(i) => i.map(w).await, None => w.map_default().await } })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        let input = self.scale().and_then(|s| s.input());
        Box::pin(async move { match input { Some(i) => i.unmap(w).await, None => w.unmap_default().await } })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        let input = self.scale().and_then(|s| s.input());
        Box::pin(async move { match input { Some(i) => i.unrealize(w).await, None => w.unrealize_default().await } })
    }
    fn event(&self, e: &WidgetEvent) -> bool { self.scale().and_then(|s| s.input()).is_some_and(|i| i.event(e)) }
    fn scroll_event(&self, e: &WidgetEvent) -> bool { self.scale().and_then(|s| s.input()).is_some_and(|i| i.scroll_event(e)) }
    fn state_flags_changed(&self, c: &WidgetStateFlagsChange) { if let Some(i) = self.scale().and_then(|s| s.input()) { i.state_flags_changed(c); } }
    fn key_press_event(&self, e: &WidgetEvent) -> bool {
        self.scale().and_then(|s| s.input()).is_some_and(|i| i.key_press(e)) || e.widget.key_event_default(e)
    }
    fn grab_notify(&self, _: &WidgetState, was_shadowed: bool) { if let Some(i) = self.scale().and_then(|s| s.input()) { i.grab_notify(was_shadowed); } }

    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let scale = self.scale().ok_or(scale_err(ErrorKind::Stale, "widget class: stale operation"))?;
        let alloc = draw.widget.allocation();
        if alloc.width <= 0 || alloc.height <= 0 { return Ok(false); }
        let res = gdk_pixel_rect(alloc).and_then(|b| {
            let r = ScaleRenderer::new(&scale)?;
            let f = r.allocate(b)?;
            scale.record_frame(&f);
            r.draw(&f, draw)
        });
        match res {
            Ok(()) => Ok(false),
            Err(err) if err.has_tag("scale: missing services") => { scale.inner.render_error.replace(Some(err)); Ok(false) }
            Err(err) => Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(err)))),
        }
    }
}


fn render_failure(stage: &'static str, error: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("scale: render (stage={stage:?}, detail={:?})", format!("{error:?}")))
}

fn gdk_pixel_rect(r: GdkRectangle) -> Result<PixelRect, ToolkitError> {
    let ext = |v: i32| u32::try_from(v).map_err(|_| scale_err(ErrorKind::InvalidArgument, "scale: invalid boxes"));
    Ok(PixelRect::new(i64::from(r.x), i64::from(r.y), ext(r.width)?, ext(r.height)?)?)
}

fn pixel_gdk_rect(r: PixelRect) -> Result<GdkRectangle, ToolkitError> {
    let n = |v: i64| i32::try_from(v).map_err(|_| scale_err(ErrorKind::Overflow, "scale: arithmetic overflow"));
    Ok(GdkRectangle { x: n(r.x())?, y: n(r.y())?, width: n(i64::from(r.width()))?, height: n(i64::from(r.height()))? })
}

fn layout_extent(v: f64) -> Result<u32, ToolkitError> {
    let v = v.ceil();
    if v.is_finite() && v >= 0.0 && v <= f64::from(MAX_METRIC_EXTENT) { Ok(v as u32) }
    else { Err(scale_err(ErrorKind::Overflow, "scale: arithmetic overflow")) }
}

#[derive(Clone)]
pub(crate) struct ScaleGadget { style: CssComputedStyle, insets: WidgetPaintPadding, signed: crate::css::CssInsets }

impl ScaleGadget {
    pub fn new(style: CssComputedStyle) -> Result<Self, ToolkitError> {
        let signed = crate::css_paint::css_gadget_insets(style.clone()).map_err(|e| render_failure("gadget extents", e))?;
        let side = |v: i32| v.max(0).unsigned_abs();
        let insets = WidgetPaintPadding { left: side(signed.left), top: side(signed.top), right: side(signed.right), bottom: side(signed.bottom) };
        Ok(Self { style, insets, signed })
    }

    fn preferred(&self, content: ScaleSize) -> Result<ScaleSize, ToolkitError> {
        let ext = |sz: u32, extra: i64| checked_extent((i64::from(sz) + extra).max(0).unsigned_abs());
        Ok(ScaleSize {
            width: ext(content.width.max(self.style.minimum_width), self.signed.horizontal())?,
            height: ext(content.height.max(self.style.minimum_height), self.signed.vertical())?,
        })
    }

    pub(crate) fn content(&self, margin_box: PixelRect) -> Result<PixelRect, ToolkitError> { Ok(self.signed.inner_box(margin_box)?) }

    fn border_widths(&self) -> [u32; BOX_SIDE_COUNT] {
        let s = &self.style;
        let side = |i: i32, m: i32, p: u32| (i64::from(i) - i64::from(m) - i64::from(p)).clamp(0, i64::from(u32::MAX)) as u32;
        [
            side(self.signed.top, s.margin.top, s.padding.top),
            side(self.signed.right, s.margin.right, s.padding.right),
            side(self.signed.bottom, s.margin.bottom, s.padding.bottom),
            side(self.signed.left, s.margin.left, s.padding.left),
        ]
    }
}

struct ScaleMarkStyles { marks: ScaleGadget, mark: ScaleGadget, indicator: ScaleGadget, label: ScaleGadget }
struct ScaleMarkText { layout: ItemizedTextLayout, colors: Vec<Option<crate::color::ProfiledColor>> }
impl ScaleMarkText {
    fn size(&self) -> Result<ScaleSize, ToolkitError> {
        Ok(ScaleSize { width: layout_extent(self.layout.width())?, height: layout_extent(self.layout.height())? })
    }
}

struct ScaleText {
    services: Arc<LabelRenderServices>,
    font_map: crate::font_chooser::FontMap,
    font: Arc<crate::font::Font>,
    description: TextFontDescription,
    size: f64,
    direction: TextShapeDirection,
}

impl ScaleText {
    fn resolve(widget: &WidgetState, ctx: &StyleContext, flags: WidgetPathState) -> Result<Self, ToolkitError> {
        let services = widget.effective_label_render_services()?.ok_or(scale_err(ErrorKind::Unavailable, "text render services"))?;
        let font_map = widget.effective_font_map()?.ok_or(scale_err(ErrorKind::Unavailable, "font map"))?;
        let description = ctx.get_font_for_render(flags).map_err(|e| render_failure("font description", e))?.ok_or(scale_err(ErrorKind::Unavailable, "font description"))?;
        let size = f64::from(description.size) / f64::from(TEXT_FONT_SCALE);
        if !description.absolute_size || !size.is_finite() || size <= 0.0 { return Err(render_failure("font size", "unresolved logical size")); }
        let font = font_map.resolve(&description).map_err(|e| render_failure("font face", e))?.font();
        let direction = if widget.direction() == WidgetLayoutDirection::RightToLeft { TextShapeDirection::RightToLeft } else { TextShapeDirection::LeftToRight };
        Ok(Self { services, font_map, font, description, size, direction })
    }

    fn value_layout(&self, text: &str) -> Result<ShapedTextLayout, ToolkitError> {
        let origin = PathPoint::new(0.0, 0.0).map_err(|e| render_failure("origin", e))?;
        let mut opts = ShapedTextLayoutOptions::new(origin, f64::from(crate::layout::MAX_PIXEL_COUNT), self.size, self.direction);
        opts.missing_glyphs = self.services.missing_glyphs;
        ShapedTextLayout::from_text_clipped(self.font.clone(), text, opts, &self.services.shaping).map_err(|e| render_failure("value layout", e))
    }

    fn mark_text(&self, markup: &str, origin: PathPoint) -> Result<ScaleMarkText, ToolkitError> {
        let parsed = TextMarkup::parse(markup).ok();
        let (text, runs) = parsed.as_ref().map_or(("", &[][..]), |m| (m.text(), m.runs()));
        let mut cuts = vec![0, text.len()];
        for r in runs { cuts.extend([r.bytes.start.min(text.len()), r.bytes.end.min(text.len())]); }
        cuts.sort_unstable();
        cuts.dedup();
        let base = TextAttributesValues { font: Some(self.description.clone()), ..TextAttributesValues::default() };
        let (mut spans, mut colors) = (Vec::new(), Vec::new());
        if !text.is_empty() {
            for p in cuts.windows(2) {
                let bytes = p[0]..p[1];
                let active: Vec<_> = runs.iter().filter(|r| r.bytes.start <= bytes.start && r.bytes.end >= bytes.end).map(|r| r.style.clone()).collect();
                let vals = crate::text_attributes::resolve_text_attributes(&base, &active).map_err(|e| render_failure("mark attributes", e))?;
                let size_set = active.iter().any(|s| s.is_set(TextAttributeKey::Size));
                let font_size = crate::widget_paint::label_paint_font_size(self.size, &vals, size_set).map_err(|e| render_failure("mark font size", e))?;
                spans.push(ItemizedTextSpan {
                    bytes,
                    description: vals.font.clone().unwrap_or_else(|| self.description.clone()),
                    font_size,
                    configuration: vals.shaping_configuration(&self.services.shaping),
                    rise: f64::from(vals.rise) / f64::from(TEXT_FONT_SCALE),
                });
                colors.push(vals.foreground);
            }
        }
        let mut opts = ItemizedTextLineOptions::new(origin, self.size);
        opts.missing_glyphs = self.services.missing_glyphs;
        let layout = ItemizedTextLayout::from_attributed_text(
            &self.font_map, &self.description, text, &spans, opts, 0.0, ShapedTextWrapMode::None, None, &self.services.shaping,
        ).map_err(|e| render_failure("mark layout", e))?;
        Ok(ScaleMarkText { layout, colors })
    }
}

fn shaped_size(layout: &ShapedTextLayout) -> Result<ScaleSize, ToolkitError> {
    let w = layout.lines().iter().map(|l| l.width()).fold(0.0, f64::max);
    Ok(ScaleSize { width: layout_extent(w)?, height: layout_extent(layout.height())? })
}

fn stack_mark(axis: BoxOrientation, ind: ScaleSize, lbl: ScaleSize) -> Result<ScaleSize, ToolkitError> {
    let sum = |a: u32, b: u32| checked_extent(u64::from(a) + u64::from(b));
    Ok(if axis == BoxOrientation::Horizontal {
        ScaleSize { width: ind.width.max(lbl.width), height: sum(ind.height, lbl.height)? }
    } else {
        ScaleSize { width: sum(ind.width, lbl.width)?, height: ind.height.max(lbl.height) }
    })
}

#[derive(Clone, Copy)]
struct ScaleValueBox { margin: PixelRect, content: PixelRect }

struct ScaleFrame {
    allocation: PixelRect,
    contents: PixelRect,
    trough: PixelRect,
    slider: PixelRect,
    value: Option<ScaleValueBox>,
    geometry: ScaleGeometry,
}

impl ScaleFrame {
    fn clip(&self) -> Result<GdkRectangle, ToolkitError> {
        let mut clip = pixel_gdk_rect(self.allocation)?;
        let rects = self.geometry.marks.iter().map(|m| m.bounds)
            .chain(self.geometry.mark_bands.iter().flatten().copied())
            .chain(self.value.map(|v| v.margin));
        for r in rects { clip = clip.union(&pixel_gdk_rect(r)?)?; }
        Ok(clip)
    }
}

struct ScaleRenderer {
    scale: Scale,
    widget: WidgetState,
    snapshot: ScaleSnapshot,
    text: ScaleText,
    root: ScaleGadget,
    contents: ScaleGadget,
    trough: ScaleGadget,
    slider: ScaleGadget,
    highlight: Option<ScaleGadget>,
    fill: Option<ScaleGadget>,
    value: Option<ScaleGadget>,
    // Avoid reserving eight computed styles on the stack for an unmarked scale.
    sides: [Option<Box<ScaleMarkStyles>>; 2],
    contents_request: ScaleSize,
    metrics: ScaleLayoutMetrics,
}

impl ScaleRenderer {
    fn new(scale: &Scale) -> Result<Self, ToolkitError> {
        let widget = scale.widget();
        let ctx = widget.get_style_context()?;
        let flags = WidgetPathState::from_bits(widget.get_state_flags().bits()).map_err(|e| render_failure("state flags", e))?;
        let text = ScaleText::resolve(&widget, &ctx, flags)?;
        let snapshot = scale.snapshot();
        let style = ctx.capture().map_err(|e| render_failure("style capture", e))?;
        let child = |parent: &crate::style_context::StyleCapture, name: &str, classes: &[&str], state| {
            parent.clone().child(name, classes, state).map_err(|e| render_failure("gadget style", e))
        };
        let origin_class = if snapshot.range.effective_inverted { BOTTOM_CLASS } else { TOP_CLASS };
        let input = scale.input();
        let node_flags = |loc| -> Result<WidgetPathState, ToolkitError> {
            let st = input.as_ref().map_or_else(|| widget.get_state_flags(), |i| i.gadget_state(loc));
            WidgetPathState::from_bits(st.bits()).map_err(|e| render_failure("state flags", e))
        };
        let contents_flags = node_flags(crate::range_input::RangeLocation::None)?;
        let trough_flags = node_flags(crate::range_input::RangeLocation::Trough)?;
        let slider_flags = node_flags(crate::range_input::RangeLocation::Slider)?;
        // Resolve each ancestor once. Slider, highlight and fill share the trough.
        let root = ScaleGadget::new(style.computed())?;
        let contents_style = child(&style, CONTENTS_NODE, &[], contents_flags)?;
        let contents = ScaleGadget::new(contents_style.computed())?;
        let trough_style = child(&contents_style, TROUGH_NODE, &[], trough_flags)?;
        let trough = ScaleGadget::new(trough_style.computed())?;
        let trough_child = |name: &str, classes: &[&str], state| {
            ScaleGadget::new(child(&trough_style, name, classes, state)?.computed())
        };
        let slider = trough_child(SLIDER_NODE, &[], slider_flags)?;
        let highlight = snapshot.has_origin.then(|| trough_child(HIGHLIGHT_NODE, &[origin_class], trough_flags)).transpose()?;
        let fill = snapshot.range.show_fill_level.then(|| trough_child(FILL_NODE, &[origin_class], trough_flags)).transpose()?;
        let value = snapshot.draw_value.then(|| ScaleGadget::new(child(&style, VALUE_NODE, &[], flags)?.computed())).transpose()?;
        let mut sides = [None, None];
        for (i, (side, cls)) in [(ScaleMarkSide::Before, TOP_CLASS), (ScaleMarkSide::After, BOTTOM_CLASS)].into_iter().enumerate() {
            if !snapshot.marks.iter().any(|m| m.side == side) { continue; }
            let marks = child(&style, MARKS_NODE, &[cls], flags)?;
            let mark = child(&marks, MARK_NODE, &[], flags)?;
            sides[i] = Some(Box::new(ScaleMarkStyles {
                marks: ScaleGadget::new(marks.computed())?,
                mark: ScaleGadget::new(mark.computed())?,
                indicator: ScaleGadget::new(child(&mark, INDICATOR_NODE, &[], flags)?.computed())?,
                label: ScaleGadget::new(child(&mark, LABEL_NODE, &[], flags)?.computed())?,
            }));
        }
        let mut r = Self {
            scale: scale.clone(), widget, snapshot, text, root, contents, trough, slider, highlight, fill, value, sides,
            contents_request: ScaleSize::default(),
            metrics: ScaleLayoutMetrics {
                slider: ScaleSize::default(), value: ScaleSize::default(), highlight_minimum_length: 0,
                mark_separation: SCALE_MARK_SEPARATION, marks: Vec::new(), marks_insets: [WidgetPaintPadding::default(); 2],
            },
        };
        r.resolve_requests()?;
        Ok(r)
    }

    fn resolve_requests(&mut self) -> Result<(), ToolkitError> {
        let orient = self.snapshot.range.orientation;
        let empty = ScaleSize::default();
        let slider = self.slider.preferred(empty)?;
        let mut tc = slider;
        for g in [&self.highlight, &self.fill].into_iter().flatten() {
            let sz = g.preferred(empty)?;
            tc.width = tc.width.max(sz.width);
            tc.height = tc.height.max(sz.height);
        }
        let highlight_minimum_length = self.highlight.as_ref().map(|h| Ok::<_, ToolkitError>(main_size(h.preferred(empty)?, orient))).transpose()?.unwrap_or(0);
        self.contents_request = self.contents.preferred(self.trough.preferred(tc)?)?;
        let value = match &self.value {
            Some(g) => {
                let num = self.snapshot.range.adjustment;
                let mut sz = ScaleSize::default();
                for bound in [num.lower, num.upper] {
                    let b = shaped_size(&self.text.value_layout(&self.scale.format_value(bound))?)?;
                    sz.width = sz.width.max(b.width);
                    sz.height = sz.height.max(b.height);
                }
                g.preferred(sz)?
            }
            None => empty,
        };
        let origin = PathPoint::new(0.0, 0.0).map_err(|e| render_failure("origin", e))?;
        let mut marks = Vec::with_capacity(self.snapshot.marks.len());
        for m in &self.snapshot.marks {
            let styles = self.sides[usize::from(m.side == ScaleMarkSide::After)].as_deref().ok_or(scale_err(ErrorKind::InvalidArgument, "scale: invalid metrics"))?;
            let ind = styles.indicator.preferred(empty)?;
            let content = match &m.label {
                Some(markup) => stack_mark(orient, ind, styles.label.preferred(self.text.mark_text(markup, origin)?.size()?)?)?,
                None => ind,
            };
            marks.push(ScaleMarkMetrics { id: m.id, minimum: styles.mark.preferred(content)?, indicator: ind, insets: styles.mark.insets });
        }
        let insets = |i: usize| self.sides[i].as_ref().map_or_else(WidgetPaintPadding::default, |s| s.marks.insets);
        self.metrics = ScaleLayoutMetrics { slider, value, highlight_minimum_length, mark_separation: SCALE_MARK_SEPARATION, marks, marks_insets: [insets(0), insets(1)] };
        Ok(())
    }

    fn contents_measurement(&self) -> Result<BoxMeasurement, ToolkitError> {
        let s = self.contents_request;
        Ok(BoxMeasurement { horizontal: RequestedSize::new(s.width, s.width)?, vertical: RequestedSize::new(s.height, s.height)? })
    }

    fn measure(&self, orient: BoxOrientation) -> Result<RequestedSize, ToolkitError> {
        let border = range_border(&self.snapshot, &self.metrics)?;
        let val = self.value.as_ref().map_or(0, |_| main_size(self.metrics.value, orient));
        let range = self.scale.range().measure_geometry(self.contents_measurement()?, border, orient, RequestedSize::new(val, val)?)?;
        let css_min = main_size(ScaleSize { width: self.root.style.minimum_width, height: self.root.style.minimum_height }, orient);
        let extra = padding_axes(self.root.insets, orient).0;
        let grow = |r: u32| checked_extent(u64::from(r.max(css_min)) + extra);
        let (mut min, mut nat) = (grow(range.minimum())?, grow(range.natural())?);
        if orient == self.snapshot.range.orientation {
            let res = resolve_metrics(&self.snapshot, &self.metrics)?;
            let mk = res.before_main.max(res.after_main);
            min = min.max(mk); nat = nat.max(mk);
        }
        Ok(RequestedSize::new(min, nat)?)
    }

    fn allocate(&self, alloc: PixelRect) -> Result<ScaleFrame, ToolkitError> {
        let border = range_border(&self.snapshot, &self.metrics)?;
        let contents = self.scale.range().allocate_contents(self.root.content(alloc)?, self.contents_measurement()?, border)?.contents;
        let trough = self.contents.content(contents)?;
        let input = ScaleLayoutInput { widget_bounds: alloc, range_margin: alloc, contents_margin: contents, trough_content: self.trough.content(trough)? };
        let mut geometry = self.snapshot.geometry(input, &self.metrics)?;
        let slider = slider_rect(&self.snapshot, input, self.metrics.slider, self.snapshot.range.adjustment.value)?;
        let value = match &self.value {
            Some(g) => {
                let sb = self.slider.style.margin.inner_box(slider)?;
                let margin = value_rect(&self.snapshot, alloc, sb, self.metrics.value)?;
                Some(ScaleValueBox { margin, content: g.content(margin)? })
            }
            None => None,
        };
        geometry.value_label = value.map(|v| v.margin);
        Ok(ScaleFrame { allocation: alloc, contents, trough, slider, value, geometry })
    }

    fn draw(&self, frame: &ScaleFrame, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let mut painter = ScalePainter::new(draw.context.clip, self.text.services.flatten)?;
        let orient = self.snapshot.range.orientation;
        for (i, band) in frame.geometry.mark_bands.iter().enumerate() {
            let (Some(band), Some(styles)) = (band, &self.sides[i]) else { continue; };
            painter.gadget(&styles.marks, *band)?;
            for (m, g) in self.snapshot.marks.iter().zip(&frame.geometry.marks) {
                if usize::from(m.side == ScaleMarkSide::After) != i { continue; }
                painter.gadget(&styles.mark, g.bounds)?;
                painter.gadget(&styles.indicator, g.indicator)?;
                painter.indicator(&styles.indicator, g.indicator, orient)?;
                if let (Some(markup), Some(bounds)) = (&m.label, g.label) {
                    painter.gadget(&styles.label, bounds)?;
                    let c = styles.label.content(bounds)?;
                    let origin = PathPoint::new(c.x() as f64, c.y() as f64).map_err(|e| render_failure("label origin", e))?;
                    painter.mark_text(&self.text.mark_text(markup, origin)?, styles.label.style.color)?;
                }
            }
        }
        painter.control_box(&draw.context, &self.root, frame.allocation)?;
        painter.control_box(&draw.context, &self.contents, frame.contents)?;
        painter.control_box(&draw.context, &self.trough, frame.trough)?;
        if let (Some(f), Some(b)) = (&self.fill, frame.geometry.fill_level) { painter.control_box(&draw.context, f, b)?; }
        if let (Some(h), Some(b)) = (&self.highlight, frame.geometry.highlight) {
            painter.highlight(&draw.context, h, frame.geometry.trough, b)?;
        }
        if self.widget.has_visible_focus()? { painter.outline(&self.trough, frame.trough)?; }
        if frame.geometry.slider.is_some() { painter.control_box(&draw.context, &self.slider, frame.slider)?; }
        if let (Some(g), Some(v)) = (&self.value, frame.value) {
            painter.gadget(g, v.margin)?;
            painter.value_text(self.text.value_layout(&self.scale.format_value(self.scale.value()))?, v.content, g.style.color)?;
        }
        draw.context.paint_vector_paints(&painter.fills).map_err(|e| render_failure("paint", e))
    }
}

#[derive(Clone, Copy)]
struct RoundedBox { x: f64, y: f64, width: f64, height: f64, radii: [[f64; 2]; BOX_SIDE_COUNT] }

impl RoundedBox {
    fn new(rect: PixelRect, radii: crate::css::CssBorderRadii) -> Self {
        let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
        let cr = |r: crate::css::CssCornerRadius| [r.x.resolve(w).max(0.0), r.y.resolve(h).max(0.0)];
        let mut c = [cr(radii.top_left), cr(radii.top_right), cr(radii.bottom_right), cr(radii.bottom_left)];
        let mut f = 1.0_f64;
        for (sum, ext) in [(c[0][0] + c[1][0], w), (c[3][0] + c[2][0], w), (c[0][1] + c[3][1], h), (c[1][1] + c[2][1], h)] {
            if sum > ext { f = f.min(ext / sum); }
        }
        for corner in &mut c { corner[0] *= f; corner[1] *= f; }
        Self { x: rect.x() as f64, y: rect.y() as f64, width: w, height: h, radii: c }
    }

    fn inset(self, [t, r, b, l]: [u32; BOX_SIDE_COUNT]) -> Self {
        let [t, r, b, l] = [t, r, b, l].map(f64::from);
        let sh = |[x, y]: [f64; 2], dx: f64, dy: f64| [(x - dx).max(0.0), (y - dy).max(0.0)];
        Self {
            x: self.x + l, y: self.y + t, width: (self.width - l - r).max(0.0), height: (self.height - t - b).max(0.0),
            radii: [sh(self.radii[0], l, t), sh(self.radii[1], r, t), sh(self.radii[2], r, b), sh(self.radii[3], l, b)],
        }
    }

    fn append(self, path: &mut Vec<(f64, f64, PathCorner)>) {
        let (l, t, r, b) = (self.x, self.y, self.x + self.width, self.y + self.height);
        let [tl, tr, br, bl] = self.radii;
        path.extend_from_slice(&[
            (l + tl[0], t, PathCorner::Start), (r - tr[0], t, PathCorner::Line), (r, t + tr[1], PathCorner::Arc(r, t)),
            (r, b - br[1], PathCorner::Line), (r - br[0], b, PathCorner::Arc(r, b)), (l + bl[0], b, PathCorner::Line),
            (l, b - bl[1], PathCorner::Arc(l, b)), (l, t + tl[1], PathCorner::Line), (l + tl[0], t, PathCorner::Arc(l, t)),
        ]);
    }
}

#[derive(Clone, Copy)]
enum PathCorner { Start, Line, Arc(f64, f64) }

pub(crate) struct ScalePainter { clip: VectorClipRect, flatten: FlattenOptions, fills: Vec<VectorClippedPaintFill> }

impl ScalePainter {
    pub fn new(clip: PixelRect, flatten: FlattenOptions) -> Result<Self, ToolkitError> {
        Ok(Self { clip: VectorClipRect::from_rect(clip).map_err(|e| render_failure("clip", e))?, flatten, fills: Vec::new() })
    }

    fn push(&mut self, contour: &[(f64, f64, PathCorner)], paint: VectorPaint, rule: PathFillRule) -> Result<(), ToolkitError> {
        let pt = |x: f64, y: f64| PathPoint::new(x, y).map_err(|e| render_failure("path point", e));
        let mut b = PathBuilder::new();
        let mut prev = (0.0, 0.0);
        for &(x, y, c) in contour {
            let cmd = match c {
                PathCorner::Start => {
                    if !b.commands().is_empty() { b.push(PathCommand::Close).map_err(|e| render_failure("path", e))?; }
                    PathCommand::Move(pt(x, y)?)
                }
                PathCorner::Line => PathCommand::Line(pt(x, y)?),
                PathCorner::Arc(cx, cy) => PathCommand::Cubic {
                    control_one: pt(prev.0 + (cx - prev.0) * QUARTER_ARC_KAPPA, prev.1 + (cy - prev.1) * QUARTER_ARC_KAPPA)?,
                    control_two: pt(x + (cx - x) * QUARTER_ARC_KAPPA, y + (cy - y) * QUARTER_ARC_KAPPA)?,
                    end: pt(x, y)?,
                },
            };
            b.push(cmd).map_err(|e| render_failure("path", e))?;
            prev = (x, y);
        }
        b.push(PathCommand::Close).map_err(|e| render_failure("path", e))?;
        let path = b.snapshot().flatten(self.flatten).map_err(|e| render_failure("flatten", e))?;
        self.fills.push(VectorPaintFill { path: Arc::new(path), paint, rule }.with_clip(self.clip));
        Ok(())
    }

    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<(f64, f64, PathCorner)> {
        vec![(x, y, PathCorner::Start), (x + w, y, PathCorner::Line), (x + w, y + h, PathCorner::Line), (x, y + h, PathCorner::Line)]
    }

    fn highlight(&mut self, ctx: &crate::widget::WidgetDrawContext, g: &ScaleGadget, track: PixelRect, value: PixelRect) -> Result<(), ToolkitError> {
        // Keep explicit borders, margins and images relative to the value box.
        let style = &g.style;
        if style.background_image.is_some() || g.border_widths() != [0; BOX_SIDE_COUNT]
            || style.margin != Default::default() || style.border_radii.is_right_angled()
        {
            return self.control_box(ctx, g, value);
        }
        // Clip the full rounded track at the thumb centre. Rounding the moving
        // end independently would leave two small gaps against the thumb.
        let Some(clip) = value.intersection(ctx.clip) else { return Ok(()); };
        let mut clipped = ctx.clone();
        clipped.clip = clip;
        if self.fills.is_empty() && clipped.paint_rounded_css_box(track, style)? {
            return Ok(());
        }
        let saved = self.clip;
        self.clip = VectorClipRect::from_rect(clip).map_err(|e| render_failure("highlight clip", e))?;
        let result = self.gadget(g, track);
        self.clip = saved;
        result
    }

    fn control_box(&mut self, ctx: &crate::widget::WidgetDrawContext, g: &ScaleGadget, mbox: PixelRect) -> Result<(), ToolkitError> {
        let style = &g.style;
        let bounds = style.margin.inner_box(mbox)?;
        let widths = g.border_widths();
        if bounds.is_empty() { return Ok(()); }
        if widths == [style.border_width; BOX_SIDE_COUNT] && style.check_uniform_border_paint().is_ok() {
            if !self.fills.is_empty() {
                ctx.paint_vector_paints(&self.fills).map_err(|e| render_failure("scale details", e))?;
                self.fills.clear();
            }
            if ctx.paint_rounded_css_box(bounds, style).map_err(|e| render_failure("scale box", e))? { return Ok(()); }
        }
        self.paint_box(style, bounds, widths)
    }

    pub(crate) fn gadget(&mut self, g: &ScaleGadget, mbox: PixelRect) -> Result<(), ToolkitError> {
        self.paint_box(&g.style, g.style.margin.inner_box(mbox)?, g.border_widths())
    }

    fn paint_box(&mut self, style: &CssComputedStyle, border_box: PixelRect, widths: [u32; BOX_SIDE_COUNT]) -> Result<(), ToolkitError> {
        if border_box.is_empty() { return Ok(()); }
        let outer = RoundedBox::new(border_box, style.border_radii);
        let mut contour = Vec::new();
        outer.append(&mut contour);
        if style.background.to_pixel().alpha != 0 { self.push(&contour, VectorPaint::Solid(style.background), PathFillRule::NonZero)?; }
        let area = crate::geometry::LogicalRect { x: border_box.x() as f64, y: border_box.y() as f64, width: f64::from(border_box.width()), height: f64::from(border_box.height()) };
        for ink in style.background_image_layers(area).map_err(|e| render_failure("background image", e))? {
            let lclip = crate::css_image::css_ink_clip(&ink).map_err(|e| render_failure("background image", e))?;
            let saved = self.clip;
            self.clip = saved.intersection(lclip);
            let pushed = self.push(&contour, ink.paint, PathFillRule::NonZero);
            self.clip = saved;
            pushed?;
        }
        if widths.iter().all(|w| *w == 0) { return Ok(()); }
        let inner = outer.inset(widths);
        if !style.border_radii.is_right_angled() {
            inner.append(&mut contour);
            return self.push(&contour, VectorPaint::Solid(style.border), PathFillRule::EvenOdd);
        }
        let oc = [(outer.x, outer.y), (outer.x + outer.width, outer.y), (outer.x + outer.width, outer.y + outer.height), (outer.x, outer.y + outer.height)];
        let ic = [(inner.x, inner.y), (inner.x + inner.width, inner.y), (inner.x + inner.width, inner.y + inner.height), (inner.x, inner.y + inner.height)];
        for (side, color) in style.border_colors().into_iter().enumerate() {
            if widths[side] == 0 { continue; }
            let n = (side + 1) % BOX_SIDE_COUNT;
            let quad = [(oc[side].0, oc[side].1, PathCorner::Start), (oc[n].0, oc[n].1, PathCorner::Line), (ic[n].0, ic[n].1, PathCorner::Line), (ic[side].0, ic[side].1, PathCorner::Line)];
            self.push(&quad, VectorPaint::Solid(color), PathFillRule::NonZero)?;
        }
        Ok(())
    }

    pub(crate) fn outline(&mut self, g: &ScaleGadget, mbox: PixelRect) -> Result<(), ToolkitError> {
        let ol = g.style.outline;
        let bb = g.style.margin.inner_box(mbox)?;
        if matches!(ol.style, crate::css::CssBorderStyle::None | crate::css::CssBorderStyle::Hidden) || !ol.width.is_finite() || ol.width <= 0.0 || bb.is_empty() {
            return Ok(());
        }
        let grow = |d: f64| (bb.x() as f64 - d, bb.y() as f64 - d, f64::from(bb.width()) + 2.0 * d, f64::from(bb.height()) + 2.0 * d);
        let (x, y, w, h) = grow(ol.offset + ol.width);
        let mut contour = Self::rectangle(x, y, w, h);
        let (x, y, w, h) = grow(ol.offset);
        if w > 0.0 && h > 0.0 { contour.extend(Self::rectangle(x, y, w, h)); }
        self.push(&contour, VectorPaint::Solid(ol.color), PathFillRule::EvenOdd)
    }

    fn indicator(&mut self, g: &ScaleGadget, mbox: PixelRect, axis: BoxOrientation) -> Result<(), ToolkitError> {
        let c = g.content(mbox)?;
        let (w, h) = (i64::from(c.width()), i64::from(c.height()));
        if w == 0 || h == 0 { return Ok(()); }
        let line = if axis == BoxOrientation::Horizontal {
            Self::rectangle((c.x() + w / 2) as f64, c.y() as f64 + HALF_PIXEL, INDICATOR_LINE_WIDTH, h as f64)
        } else {
            Self::rectangle(c.x() as f64 + HALF_PIXEL, (c.y() + h / 2) as f64, w as f64, INDICATOR_LINE_WIDTH)
        };
        self.push(&line, VectorPaint::Solid(g.style.color), PathFillRule::NonZero)
    }

    fn glyphs(&mut self, fills: Vec<crate::vector_render::VectorFill>) {
        self.fills.extend(fills.into_iter().map(|f| VectorPaintFill::from(f).with_clip(self.clip)));
    }

    fn value_text(&mut self, layout: ShapedTextLayout, content: PixelRect, color: crate::color::ProfiledColor) -> Result<(), ToolkitError> {
        let origin = PathPoint::new(content.x() as f64, content.y() as f64).map_err(|e| render_failure("value origin", e))?;
        let layout = layout.positioned(origin).map_err(|e| render_failure("value layout", e))?;
        for line in layout.lines() {
            self.glyphs(line.run().vector_fills(self.flatten, color).map_err(|e| render_failure("value glyphs", e))?);
        }
        Ok(())
    }

    fn mark_text(&mut self, text: &ScaleMarkText, color: crate::color::ProfiledColor) -> Result<(), ToolkitError> {
        for line in text.layout.lines() {
            for part in line.body.parts() {
                let c = part.span.and_then(|s| text.colors.get(s).copied().flatten()).unwrap_or(color);
                self.glyphs(part.run.vector_fills(self.flatten, c).map_err(|e| render_failure("mark glyphs", e))?);
            }
        }
        Ok(())
    }
}

fn finite(v: f64) -> Result<f64, ToolkitError> {
    if v.is_finite() { Ok(v) } else { Err(scale_err(ErrorKind::Overflow, "scale: arithmetic overflow")) }
}
fn overflow(v: Option<i64>) -> Result<i64, ToolkitError> { v.ok_or(scale_err(ErrorKind::Overflow, "scale: arithmetic overflow")) }

fn default_format(value: f64, digits: i32) -> String {
    if value.is_nan() { return (if value.is_sign_negative() { "-nan" } else { "nan" }).to_owned(); }
    if value.is_infinite() { return (if value.is_sign_negative() { "-inf" } else { "inf" }).to_owned(); }
    let prec = usize::try_from(digits).unwrap_or(DEFAULT_FIXED_POINT_DIGITS);
    let mut text = format!("{value:.prec$}");
    if text.starts_with('-') && text.len() < NEGATIVE_ZERO_BUFFER_CAPACITY && text.parse::<f64>() == Ok(0.0) { text.remove(0); }
    text
}

fn sort_marks(marks: &mut [ScaleMark], inverted: bool) {
    marks.sort_by(|l, r| { let o = l.value.total_cmp(&r.value); if inverted { o.reverse() } else { o } });
}

fn checked_extent(v: u64) -> Result<u32, ToolkitError> {
    u32::try_from(v).ok().filter(|v| *v <= MAX_METRIC_EXTENT).ok_or(scale_err(ErrorKind::Overflow, "scale: arithmetic overflow"))
}

fn validate_size(s: ScaleSize) -> Result<(), ToolkitError> {
    if s.width > MAX_METRIC_EXTENT || s.height > MAX_METRIC_EXTENT { Err(scale_err(ErrorKind::InvalidArgument, "scale: invalid metrics")) } else { Ok(()) }
}

fn slider_size(r: PixelRect) -> ScaleSize { ScaleSize { width: r.width(), height: r.height() } }
fn main_size(s: ScaleSize, a: BoxOrientation) -> u32 { if a == BoxOrientation::Horizontal { s.width } else { s.height } }
fn cross_size(s: ScaleSize, a: BoxOrientation) -> u32 { if a == BoxOrientation::Horizontal { s.height } else { s.width } }
fn main_origin(r: PixelRect, a: BoxOrientation) -> i64 { if a == BoxOrientation::Horizontal { r.x() } else { r.y() } }
fn main_end(r: PixelRect, a: BoxOrientation) -> i64 { if a == BoxOrientation::Horizontal { r.right() } else { r.bottom() } }

struct ResolvedMetrics<'a> { ordered: Vec<&'a ScaleMarkMetrics>, before_main: u32, after_main: u32, before_cross: u32, after_cross: u32 }

fn resolve_metrics<'a>(snap: &ScaleSnapshot, metrics: &'a ScaleLayoutMetrics) -> Result<ResolvedMetrics<'a>, ToolkitError> {
    if metrics.marks.len() != snap.marks.len() { return Err(scale_err(ErrorKind::InvalidArgument, "scale: metrics mismatch")); }
    validate_size(metrics.slider)?;
    validate_size(metrics.value)?;
    if metrics.highlight_minimum_length > MAX_METRIC_EXTENT || metrics.mark_separation > MAX_METRIC_EXTENT {
        return Err(scale_err(ErrorKind::InvalidArgument, "scale: invalid metrics"));
    }
    let mut res = ResolvedMetrics { ordered: Vec::with_capacity(snap.marks.len()), before_main: 0, after_main: 0, before_cross: 0, after_cross: 0 };
    let orient = snap.range.orientation;
    for m in &snap.marks {
        let mut found = metrics.marks.iter().filter(|x| x.id == m.id);
        let metric = found.next().ok_or(scale_err(ErrorKind::InvalidArgument, "scale: metrics mismatch"))?;
        if found.next().is_some() { return Err(scale_err(ErrorKind::InvalidArgument, "scale: metrics mismatch")); }
        validate_size(metric.minimum)?;
        if metric.minimum.width < metric.indicator.width || metric.minimum.height < metric.indicator.height {
            return Err(scale_err(ErrorKind::InvalidArgument, "scale: invalid metrics"));
        }
        let (sum, cross) = if m.side == ScaleMarkSide::Before { (&mut res.before_main, &mut res.before_cross) } else { (&mut res.after_main, &mut res.after_cross) };
        *sum = checked_extent(u64::from(*sum) + u64::from(main_size(metric.minimum, orient)))?;
        *cross = (*cross).max(cross_size(metric.minimum, orient));
        res.ordered.push(metric);
    }
    for (side, insets) in [ScaleMarkSide::Before, ScaleMarkSide::After].into_iter().zip(metrics.marks_insets) {
        if !snap.marks.iter().any(|m| m.side == side) { continue; }
        let (sum, cross) = if side == ScaleMarkSide::Before { (&mut res.before_main, &mut res.before_cross) } else { (&mut res.after_main, &mut res.after_cross) };
        let (me, ce) = padding_axes(insets, orient);
        *sum = checked_extent(u64::from(*sum) + me)?;
        *cross = checked_extent(u64::from(*cross) + ce)?;
    }
    Ok(res)
}

fn padding_axes(i: WidgetPaintPadding, a: BoxOrientation) -> (u64, u64) {
    let (h, v) = (u64::from(i.left) + u64::from(i.right), u64::from(i.top) + u64::from(i.bottom));
    if a == BoxOrientation::Horizontal { (h, v) } else { (v, h) }
}

fn inset_rect(r: PixelRect, i: WidgetPaintPadding) -> Result<PixelRect, ToolkitError> {
    Ok(PixelRect::new(
        overflow(r.x().checked_add(i64::from(i.left)))?,
        overflow(r.y().checked_add(i64::from(i.top)))?,
        r.width().saturating_sub(i.left.saturating_add(i.right)),
        r.height().saturating_sub(i.top.saturating_add(i.bottom)),
    )?)
}

fn range_border(snap: &ScaleSnapshot, metrics: &ScaleLayoutMetrics) -> Result<crate::range::RangeBorder, ToolkitError> {
    let res = resolve_metrics(snap, metrics)?;
    let (mut l, mut r, mut t, mut b) = (0u32, 0u32, 0u32, 0u32);
    if snap.draw_value {
        match snap.value_position {
            ScalePosition::Left => l = metrics.value.width, ScalePosition::Right => r = metrics.value.width,
            ScalePosition::Top => t = metrics.value.height, ScalePosition::Bottom => b = metrics.value.height,
        }
    }
    let (lead, trail) = if snap.range.orientation == BoxOrientation::Horizontal { (&mut t, &mut b) } else { (&mut l, &mut r) };
    *lead = checked_extent(u64::from(*lead) + u64::from(res.before_cross))?;
    *trail = checked_extent(u64::from(*trail) + u64::from(res.after_cross))?;
    Ok(crate::range::RangeBorder { left: l as i32, right: r as i32, top: t as i32, bottom: b as i32 })
}

fn contains(o: PixelRect, i: PixelRect) -> bool { i.x() >= o.x() && i.y() >= o.y() && i.right() <= o.right() && i.bottom() <= o.bottom() }

fn validate_boxes(input: ScaleLayoutInput) -> Result<(), ToolkitError> {
    if !contains(input.widget_bounds, input.range_margin) || !contains(input.range_margin, input.contents_margin) || !contains(input.contents_margin, input.trough_content) {
        return Err(scale_err(ErrorKind::InvalidArgument, "scale: invalid boxes"));
    }
    validate_size(slider_size(input.widget_bounds))
}

fn slider_rect(snap: &ScaleSnapshot, input: ScaleLayoutInput, size: ScaleSize, value: f64) -> Result<PixelRect, ToolkitError> {
    let orient = snap.range.orientation;
    let trough = input.trough_content;
    let w_origin = main_origin(input.widget_bounds, orient);
    let local = overflow(main_origin(trough, orient).checked_sub(w_origin))?;
    let length = main_size(slider_size(trough), orient);
    let req_len = main_size(size, orient);
    let sl_len = req_len.min(length);
    let half = i64::from(req_len / 2);
    let lower = overflow(local.checked_sub(half))?;
    let upper = overflow(local.checked_add(i64::from(length)).and_then(|e| e.checked_add(half)))?;
    let num = snap.range.adjustment;
    let denom = num.upper - num.lower - num.page_size;
    let mut pos = lower;
    if denom != 0.0 {
        let ratio = finite((value - num.lower) / denom)?;
        let pf = finite(lower as f64 + (upper - lower - i64::from(sl_len)) as f64 * ratio)?;
        if pf < i64::MIN as f64 || pf >= i64::MAX as f64 { return Err(scale_err(ErrorKind::Overflow, "scale: arithmetic overflow")); }
        pos = pf.trunc() as i64;
    }
    pos = pos.min(upper).max(lower);
    if snap.range.effective_inverted {
        let off = overflow(pos.checked_sub(lower).and_then(|o| o.checked_add(i64::from(sl_len))))?;
        pos = overflow(upper.checked_sub(off))?;
    }
    pos = overflow(pos.checked_add(w_origin))?;
    if orient == BoxOrientation::Horizontal {
        let cross = overflow(trough.y().checked_add((i64::from(trough.height()) - i64::from(size.height)) / 2))?;
        Ok(PixelRect::new(pos, cross, sl_len, size.height)?)
    } else {
        let cross = overflow(trough.x().checked_add((i64::from(trough.width()) - i64::from(size.width)) / 2))?;
        Ok(PixelRect::new(cross, pos, size.width, sl_len)?)
    }
}

fn source_clamp(v: i64, lo: i64, hi: i64) -> i64 { if v > hi { hi } else if v < lo { lo } else { v } }

fn value_rect(snap: &ScaleSnapshot, range: PixelRect, slider: PixelRect, size: ScaleSize) -> Result<PixelRect, ToolkitError> {
    let ctr = |o: i64, out: u32, inn: u32| overflow(o.checked_add((i64::from(out) - i64::from(inn)) / 2));
    let (cx, cy) = (ctr(range.x(), range.width(), size.width)?, ctr(range.y(), range.height(), size.height)?);
    let (mx, my) = (overflow(range.right().checked_sub(i64::from(size.width)))?, overflow(range.bottom().checked_sub(i64::from(size.height)))?);
    let sx = source_clamp(ctr(slider.x(), slider.width(), size.width)?, range.x(), mx);
    let sy = source_clamp(ctr(slider.y(), slider.height(), size.height)?, range.y(), my);
    let (x, y) = if snap.range.orientation == BoxOrientation::Horizontal {
        match snap.value_position { ScalePosition::Left => (range.x(), cy), ScalePosition::Right => (mx, cy), ScalePosition::Top => (sx, range.y()), ScalePosition::Bottom => (sx, my) }
    } else {
        match snap.value_position { ScalePosition::Left => (range.x(), sy), ScalePosition::Right => (mx, sy), ScalePosition::Top => (cx, range.y()), ScalePosition::Bottom => (cx, my) }
    };
    Ok(PixelRect::new(x, y, size.width, size.height)?)
}

fn highlight_rect(snap: &ScaleSnapshot, trough: PixelRect, slider: PixelRect, min: u32) -> Result<PixelRect, ToolkitError> {
    let orient = snap.range.orientation;
    let center = overflow(main_origin(slider, orient).checked_add(i64::from(main_size(slider_size(slider), orient) / 2)))?;
    let (orig, end) = (main_origin(trough, orient), main_end(trough, orient));
    let inv = snap.range.effective_inverted;
    let raw = overflow(if inv { end.checked_sub(center) } else { center.checked_sub(orig) })?;
    let len = u32::try_from(raw.max(i64::from(min))).map_err(|_| scale_err(ErrorKind::Overflow, "scale: arithmetic overflow"))?;
    let start = if inv { overflow(end.checked_sub(i64::from(len)))? } else { orig };
    Ok(if orient == BoxOrientation::Horizontal { PixelRect::new(start, trough.y(), len, trough.height())? } else { PixelRect::new(trough.x(), start, trough.width(), len)? })
}

fn mark_band(axis: BoxOrientation, c: PixelRect, before: bool, cross: u32) -> Result<PixelRect, ToolkitError> {
    Ok(if axis == BoxOrientation::Horizontal {
        let y = if before { overflow(c.y().checked_sub(i64::from(cross)))? } else { c.bottom() };
        PixelRect::new(c.x(), y, c.width(), cross)?
    } else {
        let x = if before { overflow(c.x().checked_sub(i64::from(cross)))? } else { c.right() };
        PixelRect::new(x, c.y(), cross, c.height())?
    })
}

fn indicator_rect(axis: BoxOrientation, b: PixelRect, stop: i64, before: bool, s: ScaleSize) -> Result<PixelRect, ToolkitError> {
    let (x, y) = if axis == BoxOrientation::Horizontal {
        (overflow(stop.checked_sub(i64::from(s.width / 2)))?, if before { overflow(b.bottom().checked_sub(i64::from(s.height)))? } else { b.y() })
    } else {
        (if before { overflow(b.right().checked_sub(i64::from(s.width)))? } else { b.x() }, overflow(stop.checked_sub(i64::from(s.height / 2)))?)
    };
    Ok(PixelRect::new(x, y, s.width, s.height)?)
}

fn mark_label_rect(axis: BoxOrientation, b: PixelRect, ind: PixelRect, before: bool) -> Result<PixelRect, ToolkitError> {
    Ok(if axis == BoxOrientation::Horizontal {
        PixelRect::new(b.x(), if before { b.y() } else { ind.bottom() }, b.width(), b.height().saturating_sub(ind.height()))?
    } else {
        PixelRect::new(if before { b.x() } else { ind.right() }, b.y(), b.width().saturating_sub(ind.width()), b.height())?
    })
}
