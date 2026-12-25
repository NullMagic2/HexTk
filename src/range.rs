//! Module: hex_toolkit::range
//! Purpose: Connect explicit numeric range movement and direction policy to Adjustment.

use crate::adjustment::{Adjustment, AdjustmentSnapshot};
use crate::box_layout::{BoxMeasurement, BoxOrientation};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::identity::OwnerId;
use crate::layout::RequestedSize;
use crate::signal::{HandledSignal, HandlerId, Signal};
use crate::widget::{WeakWidgetState, WidgetChange, WidgetOrientationStyle, WidgetState, WidgetTickId};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub const DEFAULT_RANGE_MIN_SLIDER_SIZE: i32 = 1;
pub const RANGE_NO_ROUNDING: i32 = -1;
const RANGE_DECIMAL_BASE: f64 = 10.0;
const RANGE_ROUNDING_OFFSET: f64 = 0.5;
const AUTOSCROLL_FACTOR: f64 = 20.0;
const AUTOSCROLL_ACCEL_START: f64 = 20.0;
const AUTOSCROLL_ACCEL_SPAN: f64 = 200.0;
const AUTOSCROLL_ACCEL_UNIT: f64 = 100.0;

#[inline]
fn overflow_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "range: arithmetic overflow") }
#[inline]
fn non_finite_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "adjustment: non finite") }
#[inline]
fn unavail_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "range: geometry unavailable") }

pub(crate) trait RangeStopSource {
    fn target(&self, before: f64, requested: f64) -> Result<f64, ToolkitError>;
}

crate::define_property_enum! {
    pub enum RangeProperty {
        Adjustment => "adjustment",
        FillLevel => "fill-level",
        Inverted => "inverted",
        LowerStepperSensitivity => "lower-stepper-sensitivity",
        RestrictToFillLevel => "restrict-to-fill-level",
        RoundDigits => "round-digits",
        ShowFillLevel => "show-fill-level",
        UpperStepperSensitivity => "upper-stepper-sensitivity",
    }
}

pub(crate) struct RangeOrientationStyle(WidgetOrientationStyle);
impl RangeOrientationStyle {
    pub fn new() -> Self { Self(WidgetOrientationStyle::new()) }
    pub(crate) fn synchronize(&self, w: &WidgetState, r: &RangeModel, o: BoxOrientation) -> Result<(), ToolkitError> {
        self.0.synchronize(w, o, || r.get_orientation() == o)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RangeSensitivity { #[default] Auto, On, Off }

impl RangeSensitivity {
    pub(crate) fn resolve(self, auto: bool) -> bool {
        match self { Self::Auto => auto, Self::On => true, Self::Off => false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeValueRequest { pub action: RangeAction, pub value: f64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RangeTextDirection { LeftToRight, RightToLeft }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RangeAction {
    None, Jump, StepBackward, StepForward, PageBackward, PageForward, Start, End,
    StepLeft, StepRight, StepUp, StepDown, PageLeft, PageRight, PageUp, PageDown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeSnapshot {
    pub fill_level: f64,
    pub show_fill_level: bool,
    pub restrict_to_fill_level: bool,
    pub round_digits: i32,
    pub lower_sensitivity: RangeSensitivity,
    pub upper_sensitivity: RangeSensitivity,
    pub min_slider_size: i32,
    pub slider_size_fixed: bool,
    pub adjustment: AdjustmentSnapshot,
    pub orientation: BoxOrientation,
    pub inverted: bool,
    pub flippable: bool,
    pub text_direction: RangeTextDirection,
    pub effective_inverted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RangeChange {
    AdjustmentChanged(RangeSnapshot),
    AdjustmentReplaced(RangeSnapshot),
    PolicyChanged(RangeSnapshot),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RangeEmissionKind { ChangeValue, MoveSlider }

struct EmissionScope<'a> {
    stack: &'a RefCell<Vec<(RangeEmissionKind, Rc<Cell<bool>>)>>,
    stopped: Rc<Cell<bool>>,
}
impl Drop for EmissionScope<'_> { fn drop(&mut self) { self.stack.borrow_mut().pop(); } }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RangeBorder { pub left: i32, pub right: i32, pub top: i32, pub bottom: i32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RangeContentsAllocation { pub contents: PixelRect, pub border: RangeBorder }

struct State {
    fill_level: f64,
    show_fill_level: bool,
    restrict_to_fill_level: bool,
    round_digits: i32,
    lower_sensitivity: RangeSensitivity,
    upper_sensitivity: RangeSensitivity,
    min_slider_size: i32,
    slider_size_fixed: bool,
    adjustment: Adjustment,
    changed_handler: Option<HandlerId>,
    value_handler: Option<HandlerId>,
    orientation: BoxOrientation,
    inverted: bool,
    flippable: bool,
    text_direction: RangeTextDirection,
}

impl State {
    fn snapshot(&self, adjustment: AdjustmentSnapshot) -> RangeSnapshot {
        let rtl_flip = self.orientation == BoxOrientation::Horizontal
            && self.flippable
            && self.text_direction == RangeTextDirection::RightToLeft;
        RangeSnapshot {
            fill_level: self.fill_level, show_fill_level: self.show_fill_level,
            restrict_to_fill_level: self.restrict_to_fill_level, round_digits: self.round_digits,
            lower_sensitivity: self.lower_sensitivity, upper_sensitivity: self.upper_sensitivity,
            min_slider_size: self.min_slider_size, slider_size_fixed: self.slider_size_fixed,
            adjustment, orientation: self.orientation, inverted: self.inverted,
            flippable: self.flippable, text_direction: self.text_direction,
            effective_inverted: self.inverted ^ rtl_flip,
        }
    }
}

#[doc(hidden)]
pub struct Inner {
    geometry_owner: RefCell<Option<WeakWidgetState>>,
    stop_source: RefCell<Option<Rc<dyn RangeStopSource>>>,
    adjust_bounds: Signal<f64>,
    change_value: HandledSignal<RangeValueRequest>,
    change_value_after: HandledSignal<RangeValueRequest>,
    move_slider: Signal<RangeAction>,
    move_slider_after: Signal<RangeAction>,
    emissions: RefCell<Vec<(RangeEmissionKind, Rc<Cell<bool>>)>>,
    drag_input: Cell<Option<OwnerId>>,
    retired: Cell<bool>,
    autoscroll: RefCell<Option<Rc<AutoscrollState>>>,
    state: RefCell<State>,
    changed: Signal<RangeChange>,
    value_changed: Signal<RangeSnapshot>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(s) = self.autoscroll.get_mut().take() { s.end(); }
        let st = self.state.get_mut();
        if let Some(h) = st.changed_handler.take() { st.adjustment.disconnect_changed(h); }
        if let Some(h) = st.value_handler.take() { st.adjustment.disconnect_value_changed(h); }
    }
}

pub(crate) struct RangeDragLease { inner: Weak<Inner>, identity: OwnerId }
impl RangeDragLease {
    pub(crate) fn end(&self) {
        if let Some(i) = self.inner.upgrade() {
            if i.drag_input.get() == Some(self.identity) { i.drag_input.set(None); }
        }
    }
}
impl Drop for RangeDragLease { fn drop(&mut self) { self.end(); } }

struct AutoscrollState {
    range: Weak<Inner>,
    widget: WeakWidgetState,
    mode: RangeAction,
    cross_offset: Cell<f64>,
    tick: Cell<Option<WidgetTickId>>,
}

impl AutoscrollState {
    fn current(&self) -> bool {
        self.widget.upgrade().is_some_and(|w| !w.is_destroyed())
            && self.range.upgrade().is_some_and(|r| r.autoscroll.borrow().as_ref().is_some_and(|s| std::ptr::eq(s.as_ref(), self)))
    }
    fn end(&self) {
        if let Some(r) = self.range.upgrade() {
            let retired = {
                let mut slot = r.autoscroll.borrow_mut();
                if slot.as_ref().is_some_and(|s| std::ptr::eq(s.as_ref(), self)) { slot.take() } else { None }
            };
            drop(retired);
        }
        if let (Some(t), Some(w)) = (self.tick.take(), self.widget.upgrade()) { w.remove_tick_callback(t); }
    }
    fn advance(&self) -> bool {
        let Some(inner) = self.range.upgrade().filter(|_| self.current()) else { return false; };
        let range = RangeModel { inner };
        let n = range.adjustment().snapshot();
        let inc = match self.mode {
            RangeAction::StepForward => n.step_increment,
            RangeAction::StepBackward => -n.step_increment,
            RangeAction::PageForward => n.page_increment,
            RangeAction::PageBackward => -n.page_increment,
            RangeAction::Start | RangeAction::End => {
                let f = (self.cross_offset.get().abs() - AUTOSCROLL_ACCEL_START).clamp(0.0, AUTOSCROLL_ACCEL_SPAN) / AUTOSCROLL_ACCEL_UNIT;
                let v = (1.0 - f) * n.step_increment + f * n.page_increment;
                if self.mode == RangeAction::End { v } else { -v }
            }
            _ => { self.end(); return false; }
        } / AUTOSCROLL_FACTOR;
        if range.change_value(RangeAction::Jump, n.value + inc).is_err() { self.end(); return false; }
        self.current()
    }
}
impl Drop for AutoscrollState { fn drop(&mut self) { self.end(); } }

pub struct RangeAutoscroll(Rc<AutoscrollState>);
impl RangeAutoscroll {
    pub fn stop(&self) { self.0.end(); }
    pub fn is_active(&self) -> bool { self.0.current() }
    pub fn set_cross_offset(&self, offset: f64) -> Result<(), ToolkitError> {
        if !offset.is_finite() { return Err(overflow_err()); }
        if !self.0.current() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidGeometry, "range: obsolete geometry")); }
        self.0.cross_offset.set(offset);
        Ok(())
    }
}
impl Drop for RangeAutoscroll { fn drop(&mut self) { self.stop(); } }

#[derive(Clone)]
pub struct RangeModel { inner: Rc<Inner> }

crate::impl_rc_handle!(RangeModel => Inner, inner);
pub type WeakRangeModel = crate::handle::WeakHandle<RangeModel>;

impl RangeModel {
    pub fn new(adjustment: Adjustment, orientation: BoxOrientation) -> Self {
        let m = Self {
            inner: Rc::new(Inner {
                geometry_owner: RefCell::new(None), stop_source: RefCell::new(None),
                state: RefCell::new(State {
                    fill_level: f64::MAX, show_fill_level: false, restrict_to_fill_level: true,
                    round_digits: RANGE_NO_ROUNDING, lower_sensitivity: RangeSensitivity::Auto,
                    upper_sensitivity: RangeSensitivity::Auto, min_slider_size: DEFAULT_RANGE_MIN_SLIDER_SIZE,
                    slider_size_fixed: false, adjustment, changed_handler: None, value_handler: None,
                    orientation, inverted: false, flippable: false, text_direction: RangeTextDirection::LeftToRight,
                }),
                changed: Signal::new(), adjust_bounds: Signal::new(),
                change_value: HandledSignal::new(), change_value_after: HandledSignal::new(),
                move_slider: Signal::new(), move_slider_after: Signal::new(),
                emissions: RefCell::new(Vec::new()), drag_input: Cell::new(None),
                retired: Cell::new(false), autoscroll: RefCell::new(None), value_changed: Signal::new(),
            }),
        };
        m.attach_handlers();
        m
    }

    fn attach_handlers(&self) {
        let adj = self.adjustment();
        let w1 = Rc::downgrade(&self.inner);
        let ch = adj.connect_changed(move |s| {
            if let Some(i) = w1.upgrade() { let p = RangeChange::AdjustmentChanged(i.state.borrow().snapshot(*s)); i.changed.emit(&p); }
        });
        let w2 = Rc::downgrade(&self.inner);
        let vh = adj.connect_value_changed(move |s| {
            if let Some(i) = w2.upgrade() { let p = i.state.borrow().snapshot(*s); i.value_changed.emit(&p); }
        });
        let mut st = self.inner.state.borrow_mut();
        st.changed_handler = Some(ch);
        st.value_handler = Some(vh);
    }

    pub fn adjustment(&self) -> Adjustment { self.inner.state.borrow().adjustment.clone() }
    pub fn downgrade(&self) -> WeakRangeModel { crate::handle::RcHandle::downgrade(self) }
    pub fn get_value(&self) -> f64 { self.adjustment().get_value() }
    pub fn snapshot(&self) -> RangeSnapshot { let s = self.inner.state.borrow(); s.snapshot(s.adjustment.snapshot()) }
    pub fn get_orientation(&self) -> BoxOrientation { self.inner.state.borrow().orientation }
    pub fn get_round_digits(&self) -> i32 { self.inner.state.borrow().round_digits }
    pub fn get_inverted(&self) -> bool { self.inner.state.borrow().inverted }

    pub fn set_adjustment(&self, adjustment: Adjustment) {
        if self.inner.retired.get() || self.adjustment().same_owner(&adjustment) { return; }
        let (old, ch, vh) = {
            let mut s = self.inner.state.borrow_mut();
            let old = std::mem::replace(&mut s.adjustment, adjustment);
            (old, s.changed_handler.take(), s.value_handler.take())
        };
        self.attach_handlers();
        if let Some(h) = ch { old.disconnect_changed(h); }
        if let Some(h) = vh { old.disconnect_value_changed(h); }
        drop(old);
        self.notify_property(RangeProperty::Adjustment);
        self.inner.changed.emit(&RangeChange::AdjustmentReplaced(self.snapshot()));
    }

    fn fill_limited(&self, value: f64, lower: f64) -> f64 {
        let s = self.inner.state.borrow();
        if s.restrict_to_fill_level { value.min(s.fill_level.max(lower)) } else { value }
    }

    pub fn set_value(&self, value: f64) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if !value.is_finite() { return Err(non_finite_err()); }
        let adj = self.adjustment();
        adj.set_value(self.fill_limited(value, adj.snapshot().lower))
    }

    pub fn set_range(&self, lower: f64, upper: f64) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if lower > upper { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidProperty, "range: invalid property value")); }
        let adj = self.adjustment();
        let st = adj.snapshot();
        adj.configure(self.fill_limited(st.value, st.lower), lower, upper, st.step_increment, st.page_increment, st.page_size)
    }

    pub fn set_increments(&self, step: f64, page: f64) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let adj = self.adjustment();
        let st = adj.snapshot();
        adj.configure(st.value, st.lower, st.upper, step, page, st.page_size)
    }

    pub fn set_round_digits(&self, d: i32) {
        if self.ensure_live().is_ok() { self.set_policy(Some(RangeProperty::RoundDigits), |s| &mut s.round_digits, d.max(RANGE_NO_ROUNDING)); }
    }
    pub fn set_slider_size_fixed(&self, v: bool) { self.set_policy(None, |s| &mut s.slider_size_fixed, v); }
    pub fn set_lower_stepper_sensitivity(&self, v: RangeSensitivity) { self.set_policy(Some(RangeProperty::LowerStepperSensitivity), |s| &mut s.lower_sensitivity, v); }
    pub fn set_upper_stepper_sensitivity(&self, v: RangeSensitivity) { self.set_policy(Some(RangeProperty::UpperStepperSensitivity), |s| &mut s.upper_sensitivity, v); }
    pub fn set_orientation(&self, o: BoxOrientation) { self.set_policy(None, |s| &mut s.orientation, o); }
    pub fn set_inverted(&self, v: bool) { self.set_policy(Some(RangeProperty::Inverted), |s| &mut s.inverted, v); }
    pub fn set_flippable(&self, v: bool) { self.set_policy(None, |s| &mut s.flippable, v); }
    pub fn set_text_direction(&self, d: RangeTextDirection) { self.set_policy(None, |s| &mut s.text_direction, d); }

    fn set_policy<T: PartialEq>(&self, prop: Option<RangeProperty>, field: impl FnOnce(&mut State) -> &mut T, val: T) -> bool {
        if self.inner.retired.get() { return false; }
        {
            let mut st = self.inner.state.borrow_mut();
            let slot = field(&mut st);
            if *slot == val { return false; }
            *slot = val;
        }
        if let Some(p) = prop { self.notify_property(p); }
        self.inner.changed.emit(&RangeChange::PolicyChanged(self.snapshot()));
        true
    }

    fn emission_scope(&self, kind: RangeEmissionKind) -> EmissionScope<'_> {
        let stopped = Rc::new(Cell::new(false));
        self.inner.emissions.borrow_mut().push((kind, stopped.clone()));
        EmissionScope { stack: &self.inner.emissions, stopped }
    }

    pub fn stop_emission(&self, kind: RangeEmissionKind) -> bool {
        self.inner.emissions.borrow().iter().rev().find(|(k, _)| *k == kind)
            .is_some_and(|(_, s)| { s.set(true); true })
    }

    fn emit_change_value(sig: &HandledSignal<RangeValueRequest>, req: &RangeValueRequest, ids: &[HandlerId], stopped: &Cell<bool>) -> bool {
        let mut handled = false;
        sig.emit_in(req, ids, |_, r| { handled = r; r }, || stopped.get());
        handled || stopped.get()
    }

    pub fn change_value(&self, action: RangeAction, value: f64) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if !value.is_finite() { return Err(non_finite_err()); }
        let scope = self.emission_scope(RangeEmissionKind::ChangeValue);
        let normal = self.inner.change_value.snapshot_ids();
        let after = self.inner.change_value_after.snapshot_ids();
        let req = RangeValueRequest { action, value };
        if Self::emit_change_value(&self.inner.change_value, &req, &normal, &scope.stopped) { return Ok(()); }
        self.change_value_default(action, value)?;
        if !scope.stopped.get() { Self::emit_change_value(&self.inner.change_value_after, &req, &after, &scope.stopped); }
        Ok(())
    }

    pub(crate) fn change_value_default(&self, _: RangeAction, value: f64) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if !value.is_finite() { return Err(non_finite_err()); }
        self.inner.adjust_bounds.emit(&value);
        let snap = self.snapshot();
        let n = snap.adjustment;
        let max = (n.upper - n.page_size).max(n.lower);
        let mut target = self.fill_limited(value, n.lower).min(max).max(n.lower);
        if snap.round_digits >= 0 {
            let factor = (0..snap.round_digits).fold(1.0, |f, _| f * RANGE_DECIMAL_BASE);
            let rounded = (target * factor + RANGE_ROUNDING_OFFSET).floor() / factor;
            if rounded.is_nan() { return Err(overflow_err()); }
            target = rounded.min(max).max(n.lower);
        }
        let auto = self.inner.autoscroll.borrow().clone().is_some_and(|s| s.tick.get().is_some() && s.current());
        if self.inner.drag_input.get().is_some() || auto {
            self.adjustment().set_value(target)
        } else {
            self.adjustment().animate_to_value(target)
        }
    }

    pub fn start_autoscroll(&self, mode: RangeAction, cross_offset: f64) -> Result<RangeAutoscroll, ToolkitError> {
        if !matches!(mode, RangeAction::StepForward | RangeAction::StepBackward | RangeAction::PageForward | RangeAction::PageBackward | RangeAction::Start | RangeAction::End) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidProperty, "range: invalid property value"));
        }
        if !cross_offset.is_finite() { return Err(overflow_err()); }
        let widget = self.geometry_owner().ok_or_else(unavail_err)?;
        widget.ensure_live()?;
        self.stop_autoscroll();
        let state = Rc::new(AutoscrollState {
            range: Rc::downgrade(&self.inner), widget: widget.downgrade(),
            mode, cross_offset: Cell::new(cross_offset), tick: Cell::new(None),
        });
        *self.inner.autoscroll.borrow_mut() = Some(state.clone());
        let weak = Rc::downgrade(&state);
        match widget.add_tick_callback(move |_| weak.upgrade().is_some_and(|s| s.advance())) {
            Ok(t) => state.tick.set(Some(t)),
            Err(e) => { state.end(); return Err(e); }
        }
        Ok(RangeAutoscroll(state))
    }

    pub fn stop_autoscroll(&self) {
        if let Some(s) = self.inner.autoscroll.take() { s.end(); }
    }

    pub(crate) fn begin_drag_input(&self) -> Result<Rc<RangeDragLease>, ToolkitError> {
        if self.inner.drag_input.get().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Busy, "range: interaction active"));
        }
        let identity = OwnerId::new();
        self.inner.drag_input.set(Some(identity));
        Ok(Rc::new(RangeDragLease { inner: Rc::downgrade(&self.inner), identity }))
    }

    crate::signal_methods! {
        pub connect connect_adjust_bounds(&f64) => [inner.adjust_bounds];
        pub disconnect disconnect_adjust_bounds => [inner.adjust_bounds];
        pub connect_ret connect_change_value(&RangeValueRequest, bool) => [inner.change_value];
        pub connect_ret connect_change_value_after(&RangeValueRequest, bool) => [inner.change_value_after];
        pub connect connect_move_slider(&RangeAction) => [inner.move_slider];
        pub connect connect_move_slider_after(&RangeAction) => [inner.move_slider_after];
        pub connect connect_changed(&RangeChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_value_changed(&RangeSnapshot) => [inner.value_changed];
        pub disconnect disconnect_value_changed => [inner.value_changed];
    }

    pub fn disconnect_change_value(&self, h: HandlerId) -> bool {
        self.inner.change_value.disconnect(h) || self.inner.change_value_after.disconnect(h)
    }

    pub(crate) fn canonical_scroll_action(&self, action: RangeAction) -> RangeAction {
        let inv = self.snapshot().effective_inverted;
        match action {
            RangeAction::StepLeft | RangeAction::StepUp => if inv { RangeAction::StepForward } else { RangeAction::StepBackward },
            RangeAction::StepRight | RangeAction::StepDown => if inv { RangeAction::StepBackward } else { RangeAction::StepForward },
            RangeAction::PageLeft | RangeAction::PageUp => if inv { RangeAction::PageForward } else { RangeAction::PageBackward },
            RangeAction::PageRight | RangeAction::PageDown => if inv { RangeAction::PageBackward } else { RangeAction::PageForward },
            a => a,
        }
    }

    pub fn move_slider(&self, action: RangeAction) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let scope = self.emission_scope(RangeEmissionKind::MoveSlider);
        let normal = self.inner.move_slider.snapshot_ids();
        let after = self.inner.move_slider_after.snapshot_ids();
        let stopped = || scope.stopped.get();
        self.inner.move_slider.emit_in(&action, &normal, |_, ()| false, stopped);
        if stopped() { return Ok(()); }
        if !self.apply(action)? {
            if let Some(o) = self.geometry_owner() { let _ = o.request_error_bell(); }
        }
        if !stopped() { self.inner.move_slider_after.emit_in(&action, &after, |_, ()| false, stopped); }
        Ok(())
    }

    pub fn apply(&self, action: RangeAction) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        if matches!(action, RangeAction::None | RangeAction::Jump) { return Ok(false); }
        let snap = self.snapshot();
        let n = snap.adjustment;
        let backward = match action {
            RangeAction::StepBackward | RangeAction::PageBackward => true,
            RangeAction::StepLeft | RangeAction::StepUp | RangeAction::PageLeft | RangeAction::PageUp => !snap.effective_inverted,
            RangeAction::StepRight | RangeAction::StepDown | RangeAction::PageRight | RangeAction::PageDown => snap.effective_inverted,
            _ => false,
        };
        let target = match action {
            RangeAction::Start => n.lower,
            RangeAction::End => n.upper - n.page_size,
            _ => {
                let inc = if matches!(action, RangeAction::PageBackward | RangeAction::PageForward | RangeAction::PageLeft | RangeAction::PageRight | RangeAction::PageUp | RangeAction::PageDown) {
                    n.page_increment
                } else { n.step_increment };
                if backward { n.value - inc } else { n.value + inc }
            }
        };
        let before = self.get_value();
        let sig_action = self.canonical_scroll_action(action);
        let stop = self.inner.stop_source.borrow().clone();
        let target = match stop {
            Some(src) if !matches!(action, RangeAction::Start | RangeAction::End) => src.target(before, target)?,
            _ => target,
        };
        if !target.is_finite() { return Err(overflow_err()); }
        self.change_value(sig_action, target)?;
        Ok(self.get_value() != before)
    }

    pub(crate) fn bind_stop_source(&self, src: Rc<dyn RangeStopSource>) { self.inner.stop_source.replace(Some(src)); }
    fn notify_property(&self, p: RangeProperty) { if let Some(o) = self.geometry_owner() { o.notify_property(p.name()); } }
    fn ensure_live(&self) -> Result<(), ToolkitError> {
        if self.inner.retired.get() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }
    fn geometry_owner(&self) -> Option<WidgetState> { self.inner.geometry_owner.borrow().as_ref().and_then(|o| o.upgrade()) }

    fn retire(&self) {
        self.inner.retired.set(true);
        self.stop_autoscroll();
        let (adj, ch, vh) = {
            let mut s = self.inner.state.borrow_mut();
            (s.adjustment.clone(), s.changed_handler.take(), s.value_handler.take())
        };
        if let Some(h) = ch { adj.disconnect_changed(h); }
        if let Some(h) = vh { adj.disconnect_value_changed(h); }
        self.inner.adjust_bounds.disconnect_all();
        self.inner.change_value.disconnect_all();
        self.inner.change_value_after.disconnect_all();
        self.inner.move_slider.disconnect_all();
        self.inner.move_slider_after.disconnect_all();
        self.inner.changed.disconnect_all();
        self.inner.value_changed.disconnect_all();
    }

    pub(crate) fn bind_geometry_owner(&self, owner: &WidgetState) -> Result<(), ToolkitError> {
        owner.ensure_live().map_err(|_| unavail_err())?;
        if self.geometry_owner().is_some_and(|c| !c.shares_state_with(owner)) { return Err(unavail_err()); }
        *self.inner.geometry_owner.borrow_mut() = Some(owner.downgrade());
        let weak = self.downgrade();
        owner.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(r)) = (c, weak.upgrade()) { r.retire(); }
        })?;
        Ok(())
    }

    pub fn measure_geometry(&self, contents: BoxMeasurement, border: RangeBorder, orient: BoxOrientation, subclass: RequestedSize) -> Result<RequestedSize, ToolkitError> {
        let (c, extra) = match orient {
            BoxOrientation::Horizontal => (contents.horizontal, i64::from(border.left) + i64::from(border.right)),
            BoxOrientation::Vertical => (contents.vertical, i64::from(border.top) + i64::from(border.bottom)),
        };
        let ext = |v: u32| u32::try_from(i64::from(v) + extra).map_err(|_| overflow_err());
        RequestedSize::new(ext(c.minimum())?.max(subclass.minimum()), ext(c.natural())?.max(subclass.natural())).map_err(|_| overflow_err())
    }

    pub(crate) fn record_geometry(&self, _range: PixelRect, _slider: PixelRect) {}

    pub fn allocate_contents(&self, alloc: PixelRect, min: BoxMeasurement, border: RangeBorder) -> Result<RangeContentsAllocation, ToolkitError> {
        let vertical = self.get_orientation() == BoxOrientation::Vertical;
        let (left, right, width) = distribute_axis(i64::from(alloc.width()), i64::from(border.left), i64::from(border.right), i64::from(min.horizontal.minimum()), vertical);
        let (top, bottom, height) = distribute_axis(i64::from(alloc.height()), i64::from(border.top), i64::from(border.bottom), i64::from(min.vertical.minimum()), !vertical);
        let x = alloc.x().checked_add(left).ok_or_else(overflow_err)?;
        let y = alloc.y().checked_add(top).ok_or_else(overflow_err)?;
        let contents = PixelRect::new(x, y, u32::try_from(width).map_err(|_| overflow_err())?, u32::try_from(height).map_err(|_| overflow_err())?).map_err(|_| overflow_err())?;
        let part = |v| i32::try_from(v).map_err(|_| overflow_err());
        Ok(RangeContentsAllocation { contents, border: RangeBorder { left: part(left)?, right: part(right)?, top: part(top)?, bottom: part(bottom)? } })
    }
}

fn distribute_axis(avail: i64, mut start: i64, mut end: i64, mut size: i64, pad_extra: bool) -> (i64, i64, i64) {
    let extra = avail - start - end - size;
    if extra > 0 {
        if pad_extra { start += extra / 2; end += extra / 2 + extra % 2; } else { size += extra; }
    }
    if size > avail {
        (0, 0, avail)
    } else {
        let shortage = size + start + end - avail;
        if shortage > 0 { start -= shortage / 2; end -= shortage / 2 + shortage % 2; }
        (start, end, size)
    }
}

impl RangeSnapshot {
    pub fn fill_geometry(&self, trough: PixelRect) -> Result<Option<PixelRect>, ToolkitError> {
        if !self.show_fill_level { return Ok(None); }
        let min = self.adjustment.lower;
        let max = self.adjustment.upper - self.adjustment.page_size;
        let usable = max - min;
        if !max.is_finite() || !usable.is_finite() { return Err(overflow_err()); }
        if usable == 0.0 { return Ok(None); }
        let frac = (self.fill_level.clamp(min, max) - min) / usable;
        if !frac.is_finite() || !(0.0..=1.0).contains(&frac) { return Err(overflow_err()); }
        let horiz = self.orientation == BoxOrientation::Horizontal;
        let ext = if horiz { trough.width() } else { trough.height() };
        let filled = (f64::from(ext) * frac).trunc() as u32;
        let off = if self.effective_inverted { ext - filled } else { 0 };
        let r = if horiz {
            PixelRect::new(trough.x() + i64::from(off), trough.y(), filled, trough.height())
        } else {
            PixelRect::new(trough.x(), trough.y() + i64::from(off), trough.width(), filled)
        };
        r.map(Some).map_err(|_| overflow_err())
    }
}
