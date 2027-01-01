//! Module: hex_toolkit::spin_button
//! Purpose: Numeric entry with GTK-derived spin arithmetic, +/- panels, and update policies.

use crate::adjustment::{Adjustment, AdjustmentSnapshot};
use crate::box_layout::BoxOrientation;
use crate::container::{create_widget_child_window, destroy_widget_child_window, wait_window};
use crate::context::{RuntimeTimer, WeakRuntimeTimingService};
use crate::editable::{EditableClass, EditableModel, EditableSnapshot};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkScrollDirection};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::range::RangeAction;
use crate::signal::{HandledSignal, HandlerId, Signal};
use crate::widget::{
    WidgetAccelRequest, WidgetChange, WidgetChildNotification, WidgetClass, WidgetDragDataReceived,
    WidgetDragDataRequest, WidgetDragDestinationEvent, WidgetDragLeave,
    WidgetDragSourceEvent, WidgetDraw, WidgetError, WidgetEvent, WidgetFocusRequest,
    WidgetHelpRequest, WidgetNativeClassFuture, WidgetParentEvent,
    WidgetState, WidgetStateFlagsChange,
    WidgetTooltipQuery,
};
use crate::widget_layout::{
    WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis,
    WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

pub const SPIN_BUTTON_EPSILON: f64 = 1e-10;
pub const MAX_SPIN_BUTTON_DIGITS: u32 = 20;
pub const SPIN_BUTTON_PAGE_MULTIPLIER: f64 = 10.0;
pub const SPIN_BUTTON_NEGATIVE_ZERO_CAPACITY: usize = 8;
pub(crate) const MIN_SPIN_BUTTON_WIDTH: u32 = 30;
const SPIN_BUTTON_ACCELERATION_CALLS: u32 = 5;
const SPIN_TEXT_WIDTH_VALUE_LIMIT: f64 = 1e7;
const SPIN_TIMEOUT_INITIAL_MS: u64 = 500;
const SPIN_TIMEOUT_REPEAT_MS: u64 = 50;
const SPIN_PANEL_NODE: &str = "button";
const SPIN_PRIMARY_BUTTON: u32 = 1;
const SPIN_MIDDLE_BUTTON: u32 = 2;
const SPIN_SECONDARY_BUTTON: u32 = 3;
const SPIN_BUTTON_EVENTS: GdkEventMask = GdkEventMask::BUTTON_PRESS
    .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::POINTER_MOTION)
    .union(GdkEventMask::LEAVE_NOTIFY).union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::SCROLL);
const SPIN_PANEL_EVENTS: GdkEventMask = GdkEventMask::BUTTON_PRESS
    .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::LEAVE_NOTIFY)
    .union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::POINTER_MOTION);
const SPIN_SWIPE_VELOCITY_DIVISOR: f64 = 20.0;
const SPIN_PENDING_PANEL_EXTENT: i32 = 1;
const SPIN_BINDING_MODIFIERS: u32 = crate::accelerator::ACCEL_SHIFT
    | crate::accelerator::ACCEL_CONTROL | crate::accelerator::ACCEL_ALT
    | crate::accelerator::ACCEL_MOD4 | crate::accelerator::ACCEL_SUPER
    | crate::accelerator::ACCEL_HYPER | crate::accelerator::ACCEL_META;
const SPIN_KEY_BINDINGS: [(&str, u32, RangeAction); 10] = [
    ("Up", 0, RangeAction::StepUp), ("KP_Up", 0, RangeAction::StepUp),
    ("Down", 0, RangeAction::StepDown), ("KP_Down", 0, RangeAction::StepDown),
    ("Page_Up", 0, RangeAction::PageUp), ("Page_Down", 0, RangeAction::PageDown),
    ("End", crate::accelerator::ACCEL_CONTROL, RangeAction::End),
    ("Home", crate::accelerator::ACCEL_CONTROL, RangeAction::Start),
    ("Page_Up", crate::accelerator::ACCEL_CONTROL, RangeAction::End),
    ("Page_Down", crate::accelerator::ACCEL_CONTROL, RangeAction::Start),
];
const NO_SPIN_BASELINES: WidgetBaselines = WidgetBaselines {
    minimum: crate::widget_layout::NO_WIDGET_BASELINE,
    natural: crate::widget_layout::NO_WIDGET_BASELINE,
};
const SPIN_DECIMAL_RADIX: u32 = 10;
const SPIN_UNICODE_DECIMAL_ZEROES: [u32; 76] = [
    0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
    0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
    0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10,
    0x104a0, 0x10d30, 0x10d40, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
    0x11650, 0x116c0, 0x116d0, 0x116da, 0x11730, 0x118e0, 0x11950, 0x11bf0, 0x11c50, 0x11d50,
    0x11da0, 0x11f50, 0x16130, 0x16a60, 0x16ac0, 0x16b50, 0x16d70, 0x1ccf0, 0x1d7ce, 0x1d7d8,
    0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e5f1, 0x1e950, 0x1fbf0,
];

fn spin_err(kind: ErrorKind, detail: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Entry, kind, detail)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SpinButtonPanel { Down, Up }

impl SpinButtonPanel {
    pub const ALL: [Self; 2] = [Self::Down, Self::Up];
    fn index(self) -> usize { self as usize }
    fn style_class(self) -> &'static str { if self == Self::Down { "down" } else { "up" } }
    fn icon_name(self) -> &'static str { if self == Self::Down { "list-remove-symbolic" } else { "list-add-symbolic" } }
    fn sign(self) -> f64 { if self == Self::Down { -1.0 } else { 1.0 } }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpinButtonNumericLocale { decimal: u8, decimal_point: Rc<str>, positive: u8, negative: u8 }

impl SpinButtonNumericLocale {
    pub fn new(decimal_point: &str, positive_sign: &str, negative_sign: &str) -> Self {
        let first = |s: &str, d| s.as_bytes().first().copied().filter(|b| *b != 0).unwrap_or(d);
        let mut positive = first(positive_sign, b'+');
        if cfg!(target_os = "windows") && positive.is_ascii_digit() { positive = b'+'; }
        Self { decimal: decimal_point.as_bytes().first().copied().unwrap_or(0), decimal_point: Rc::from(decimal_point), positive, negative: first(negative_sign, b'-') }
    }

    pub fn decimal_point(&self) -> &str { &self.decimal_point }

    pub fn current() -> Self {
        let Ok(d) = crate::localization::runtime_decimal_point() else { return Self::default(); };
        if d.is_whitespace() || d.is_alphanumeric() || matches!(d, '\0' | '+' | '-') { return Self::default(); }
        Self::new(&d.to_string(), "+", "-")
    }
}

impl Default for SpinButtonNumericLocale { fn default() -> Self { Self::new(".", "+", "-") } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpinButtonUpdatePolicy { Always, IfValid }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpinType { StepForward, StepBackward, PageForward, PageBackward, Home, End, UserDefined }

#[derive(Clone, Debug, PartialEq)]
pub struct SpinButtonSnapshot {
    pub adjustment: AdjustmentSnapshot,
    pub editable: EditableSnapshot,
    pub digits: u32,
    pub climb_rate: f64,
    pub update_policy: SpinButtonUpdatePolicy,
    pub numeric: bool,
    pub wrap: bool,
    pub snap_to_ticks: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpinButtonInputQuery { pub snapshot: SpinButtonSnapshot }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpinButtonInput { Unhandled, Value(f64), Invalid(f64) }

#[derive(Clone, Debug, PartialEq)]
pub struct SpinButtonOutputQuery { pub snapshot: SpinButtonSnapshot }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SpinButtonOutput { Unhandled, Text(String) }

#[derive(Clone, Debug, PartialEq)]
pub struct SpinButtonChangeValue { pub action: RangeAction, pub source: SpinButtonSnapshot }

struct SpinInputEmission { query: SpinButtonInputQuery, result: Cell<SpinButtonInput> }
struct SpinOutputEmission { query: SpinButtonOutputQuery, result: RefCell<SpinButtonOutput> }
type InputHook = Rc<dyn Fn(&SpinButtonInputQuery) -> SpinButtonInput>;
type OutputHook = Rc<dyn Fn(&SpinButtonOutputQuery) -> SpinButtonOutput>;

struct State {
    adjustment: Adjustment,
    source_handlers: Option<(HandlerId, HandlerId)>,
    digits: u32,
    climb_rate: f64,
    update_policy: SpinButtonUpdatePolicy,
    numeric: bool,
    wrap: bool,
    snap_to_ticks: bool,
}

impl State {
    fn disconnect_source(&mut self) {
        if let Some((c, v)) = self.source_handlers.take() {
            self.adjustment.disconnect_changed(c);
            self.adjustment.disconnect_value_changed(v);
        }
    }
}

struct SpinPanelIcon {
    color: crate::color::ProfiledColor,
    effect: crate::css::CssIconEffect,
    pixels: std::sync::Arc<crate::image::ImagePixels>,
}

#[derive(Default)]
struct SpinMetricCache {
    panel_styles: [Option<(WidgetPathState, crate::css::CssComputedStyle)>; 2],
    widget_insets: Option<(WidgetPathState, [i64; 4])>,
    numeric_width: Option<(WidgetPathState, u64, u64, u32, u32)>,
}

#[derive(Default)]
struct SpinPanels {
    outer: Cell<[Option<GdkRectangle>; 2]>,
    windows: RefCell<Vec<(SpinButtonPanel, GdkWindow)>>,
    in_child: Cell<Option<SpinButtonPanel>>,
    click_child: Cell<Option<SpinButtonPanel>>,
    button: Cell<u32>,
    need_timer: Cell<bool>,
    timer: RefCell<Option<RuntimeTimer>>,
    icons: RefCell<[Option<SpinPanelIcon>; 2]>,
    metrics: RefCell<SpinMetricCache>,
    swipe: RefCell<Option<crate::gesture::Gesture>>,
    error: Cell<Option<ToolkitError>>,
}

#[doc(hidden)]
pub struct Inner {
    entry: Entry,
    state: RefCell<State>,
    value_changed: Signal<SpinButtonSnapshot>,
    wrapped: Signal<SpinButtonSnapshot>,
    input_signal: Signal<SpinInputEmission>,
    output_signal: HandledSignal<SpinOutputEmission>,
    change_value_signal: Signal<SpinButtonChangeValue>,
    timer_step: Cell<f64>,
    timer_calls: Cell<u32>,
    input: RefCell<Option<InputHook>>,
    output: RefCell<Option<OutputHook>>,
    numeric_locale: RefCell<SpinButtonNumericLocale>,
    editable_handler: Cell<Option<HandlerId>>,
    base_handler: Cell<Option<HandlerId>>,
    orientation: Cell<BoxOrientation>,
    orientation_style: crate::widget::WidgetOrientationStyle,
    panels: SpinPanels,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.state.get_mut().disconnect_source();
        if let Some(h) = self.editable_handler.take() { self.entry.editable().disconnect_change(h); }
        if let Some(h) = self.base_handler.take() { self.entry.widget().disconnect_changed(h); }
    }
}

#[derive(Clone)]
pub struct SpinButton { inner: Rc<Inner> }

crate::impl_rc_handle!(SpinButton => Inner, inner);
pub type WeakSpinButton = crate::handle::WeakHandle<SpinButton>;

struct SpinEntryClass(WeakSpinButton);
impl crate::entry::EntryClass for SpinEntryClass {
    fn activate(&self, entry: &Entry, _: &crate::entry::EntryActivation) -> bool {
        if let Some(s) = self.0.upgrade() { if entry.editable().get_editable() { let _ = s.update(); } }
        false
    }
    fn get_text_area_size(&self, entry: &Entry) -> Result<GdkRectangle, ToolkitError> {
        let content = entry.get_text_area_size_default()?;
        let Some(s) = self.0.upgrade().filter(|s| s.widget().is_visible()) else { return Ok(content); };
        match s.panel_layout(content) { Ok((t, _)) => Ok(t), Err(e) => { s.keep_class_error(e); Ok(content) } }
    }
    fn text_minimum_width(&self, _: &Entry) -> Option<u32> {
        let s = self.0.upgrade()?;
        Some(s.numeric_text_width().unwrap_or_else(|e| { s.keep_class_error(e); MIN_SPIN_BUTTON_WIDTH }))
    }
}

impl SpinButton {
    pub fn new(adjustment: Option<Adjustment>, climb_rate: f64, digits: u32) -> Result<Self, ToolkitError> {
        validate_configuration(climb_rate, digits)?;
        let adjustment = match adjustment { Some(a) => a, None => zero_adjustment()? };
        let numeric = adjustment.snapshot();
        let locale = SpinButtonNumericLocale::current();
        let link: Rc<OnceCell<WeakSpinButton>> = Rc::new(OnceCell::new());
        let class_link = link.clone();
        let entry = Entry::with_fixed_metrics(&format_value(numeric.value, digits, &locale), move |parent| {
            Rc::new(SpinWidgetClass { parent, spin: class_link })
        })?;
        entry.widget().set_constructed_type("GtkSpinButton", "spinbutton");
        entry.set_alignment(0.5);
        let spin = Self {
            inner: Rc::new(Inner {
                entry,
                state: RefCell::new(State {
                    adjustment, source_handlers: None, digits, climb_rate,
                    update_policy: SpinButtonUpdatePolicy::Always, numeric: false, wrap: false, snap_to_ticks: false,
                }),
                value_changed: Signal::new(), wrapped: Signal::new(),
                input_signal: Signal::new(), output_signal: HandledSignal::new(), change_value_signal: Signal::new(),
                timer_step: Cell::new(numeric.step_increment), timer_calls: Cell::new(0),
                input: RefCell::new(None), output: RefCell::new(None),
                editable_handler: Cell::new(None), numeric_locale: RefCell::new(locale),
                base_handler: Cell::new(None), orientation: Cell::new(BoxOrientation::Horizontal),
                orientation_style: crate::widget::WidgetOrientationStyle::new(), panels: SpinPanels::default(),
            }),
        };
        let _ = link.set(spin.downgrade());
        spin.attach_source();
        let wk = spin.downgrade();
        spin.inner.editable_handler.set(Some(spin.entry().editable().connect_change(move |_| {
            if let Some(s) = wk.upgrade().filter(|s| !s.widget().is_destroyed()) { let _ = s.widget().queue_draw(); }
        })));
        let wk = spin.downgrade();
        spin.inner.base_handler.set(Some(spin.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(s)) = (c, wk.upgrade()) { s.record_destruction(); }
        })?));
        let wk = spin.downgrade();
        spin.widget().set_owned_body_capture(move || wk.upgrade().map(crate::widget_object::OwnedWidget::new))?;
        spin.entry().set_class(Some(Rc::new(SpinEntryClass(spin.downgrade()))));
        let model = spin.entry().editable();
        model.set_class(Some(Rc::new(SpinEditableClass { parent: model.class(), spin: spin.downgrade() })));
        let w = spin.widget();
        w.set_events(w.get_events().union(SPIN_BUTTON_EVENTS)).map_err(|_| spin_err(ErrorKind::Native, "spin button panel native failed"))?;
        spin.synchronize_orientation_style();
        spin.install_swipe()?;
        Ok(spin)
    }

    pub fn with_range(min: f64, max: f64, step: f64) -> Result<Self, ToolkitError> {
        if !step.is_finite() { return Err(spin_err(ErrorKind::InvalidArgument, "non-finite spin button value")); }
        if step == 0.0 { return Err(spin_err(ErrorKind::InvalidArgument, "zero spin button step")); }
        let page = finite(step * SPIN_BUTTON_PAGE_MULTIPLIER)?;
        let digits = if step.abs() >= 1.0 { 0 } else { (-step.abs().log10().floor()).min(f64::from(MAX_SPIN_BUTTON_DIGITS)) as u32 };
        let spin = Self::new(Some(Adjustment::new(min, min, max, step, page, 0.0)?), step, digits)?;
        spin.set_numeric(true)?;
        Ok(spin)
    }

    pub fn widget(&self) -> WidgetState { self.inner.entry.widget() }
    pub fn entry(&self) -> Entry { self.inner.entry.clone() }
    pub fn adjustment(&self) -> Adjustment { self.inner.state.borrow().adjustment.clone() }
    pub fn downgrade(&self) -> WeakSpinButton { crate::handle::RcHandle::downgrade(self) }
    pub fn value(&self) -> f64 { self.adjustment().get_value() }
    pub fn digits(&self) -> u32 { self.inner.state.borrow().digits }
    pub fn climb_rate(&self) -> f64 { self.inner.state.borrow().climb_rate }
    pub fn update_policy(&self) -> SpinButtonUpdatePolicy { self.inner.state.borrow().update_policy }
    pub fn numeric(&self) -> bool { self.inner.state.borrow().numeric }
    pub fn wrap(&self) -> bool { self.inner.state.borrow().wrap }
    pub fn snap_to_ticks(&self) -> bool { self.inner.state.borrow().snap_to_ticks }
    pub fn numeric_locale(&self) -> SpinButtonNumericLocale { self.inner.numeric_locale.borrow().clone() }
    pub fn orientation(&self) -> BoxOrientation { self.inner.orientation.get() }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.panels.error.take() }
    pub fn disconnect_property_notify(&self, h: HandlerId) -> bool { self.widget().disconnect_notify(h) }
    pub fn disconnect_input(&self, h: HandlerId) -> bool { self.inner.input_signal.disconnect(h) }

    pub fn increments(&self) -> (f64, f64) { let s = self.adjustment().snapshot(); (s.step_increment, s.page_increment) }
    pub fn range(&self) -> (f64, f64) { let s = self.adjustment().snapshot(); (s.lower, s.upper) }

    pub fn snapshot(&self) -> SpinButtonSnapshot {
        let s = self.inner.state.borrow();
        SpinButtonSnapshot {
            adjustment: s.adjustment.snapshot(), editable: self.inner.entry.editable().snapshot(),
            digits: s.digits, climb_rate: s.climb_rate, update_policy: s.update_policy,
            numeric: s.numeric, wrap: s.wrap, snap_to_ticks: s.snap_to_ticks,
        }
    }

    pub fn value_as_int(&self) -> Result<i32, ToolkitError> {
        let v = nearest_higher_tie(self.value());
        if v < f64::from(i32::MIN) || v > f64::from(i32::MAX) { return Err(spin_err(ErrorKind::Overflow, "spin button arithmetic overflow")); }
        Ok(v as i32)
    }

    pub fn connect_input(&self, cb: impl Fn(&SpinButtonInputQuery) -> SpinButtonInput + 'static) -> HandlerId {
        self.inner.input_signal.connect(move |e| e.result.set(cb(&e.query)))
    }

    pub fn connect_output(&self, cb: impl Fn(&SpinButtonOutputQuery) -> SpinButtonOutput + 'static) -> HandlerId {
        self.inner.output_signal.connect(move |e| {
            let r = cb(&e.query);
            let h = !matches!(r, SpinButtonOutput::Unhandled);
            *e.result.borrow_mut() = r;
            h
        })
    }

    crate::signal_methods! {
        pub disconnect disconnect_output => [inner.output_signal];
        pub connect connect_change_value(&SpinButtonChangeValue) => [inner.change_value_signal];
        pub disconnect disconnect_change_value => [inner.change_value_signal];
        pub connect connect_value_changed(&SpinButtonSnapshot) => [inner.value_changed];
        pub disconnect disconnect_value_changed => [inner.value_changed];
        pub disconnect disconnect_wrapped => [inner.wrapped];
    }

    pub fn change_value(&self, action: RangeAction) -> Result<(), ToolkitError> {
        self.live()?;
        self.inner.change_value_signal.emit(&SpinButtonChangeValue { action, source: self.snapshot() });
        self.change_value_default(action)
    }

    pub fn reset_key_repeat(&self) -> Result<(), ToolkitError> {
        self.live()?;
        self.inner.timer_step.set(self.adjustment().snapshot().step_increment);
        self.inner.timer_calls.set(0);
        Ok(())
    }

    pub(crate) fn change_value_default(&self, action: RangeAction) -> Result<(), ToolkitError> {
        self.live()?; self.require_editable()?; self.update()?; self.live()?; self.require_editable()?;
        let step = self.inner.timer_step.get();
        let (dir, inc, accel) = match action {
            RangeAction::None | RangeAction::Jump => return Ok(()),
            RangeAction::StepBackward | RangeAction::StepDown | RangeAction::StepLeft => (SpinType::UserDefined, -step, true),
            RangeAction::StepForward | RangeAction::StepUp | RangeAction::StepRight => (SpinType::UserDefined, step, true),
            RangeAction::PageBackward | RangeAction::PageDown | RangeAction::PageLeft => (SpinType::PageBackward, 0.0, false),
            RangeAction::PageForward | RangeAction::PageUp | RangeAction::PageRight => (SpinType::PageForward, 0.0, false),
            RangeAction::Start => (SpinType::Home, 0.0, false),
            RangeAction::End => (SpinType::End, 0.0, false),
        };
        self.spin(dir, inc)?;
        if accel && self.climb_rate() > 0.0 && step < self.adjustment().snapshot().page_increment {
            let calls = self.inner.timer_calls.get();
            if calls < SPIN_BUTTON_ACCELERATION_CALLS { self.inner.timer_calls.set(calls + 1); }
            else { self.inner.timer_calls.set(0); self.inner.timer_step.set(finite(step + self.climb_rate())?); }
        }
        self.live()?;
        self.update()
    }

    fn live(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }

    fn require_editable(&self) -> Result<(), ToolkitError> {
        if self.entry().editable().get_editable() { Ok(()) }
        else { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::PermissionDenied, "editable: read only")) }
    }

    fn attach_source(&self) {
        let adj = self.adjustment();
        let wk = self.downgrade();
        let changed = adj.connect_changed(move |snap| { if let Some(s) = wk.upgrade() { s.source_changed(snap); } });
        let wk = self.downgrade();
        let value = adj.connect_value_changed(move |_| {
            if let Some(s) = wk.upgrade().filter(|s| s.live().is_ok()) { let _ = s.refresh_value(); }
        });
        self.inner.state.borrow_mut().source_handlers = Some((changed, value));
    }

    fn source_changed(&self, snap: &AdjustmentSnapshot) {
        if self.live().is_err() { return; }
        self.inner.timer_step.set(snap.step_increment);
        let _ = self.widget().queue_resize();
    }

    fn record_destruction(&self) {
        self.stop_spinning();
        self.inner.state.borrow_mut().disconnect_source();
        if let Some(h) = self.inner.editable_handler.take() { self.entry().editable().disconnect_change(h); }
        drop(self.inner.input.replace(None));
        drop(self.inner.output.replace(None));
    }

    pub fn configure(&self, adjustment: Option<Adjustment>, climb_rate: f64, digits: u32) -> Result<(), ToolkitError> {
        self.live()?;
        validate_configuration(climb_rate, digits)?;
        let repl = adjustment.filter(|a| !a.same_owner(&self.adjustment()));
        let freeze = self.widget().freeze_notify();
        let (old_d, old_c) = (self.digits(), self.climb_rate());
        let retired = {
            let mut s = self.inner.state.borrow_mut();
            s.climb_rate = climb_rate; s.digits = digits;
            repl.map(|a| { s.disconnect_source(); std::mem::replace(&mut s.adjustment, a) })
        };
        let replaced = retired.is_some();
        drop(retired);
        if replaced { self.attach_source(); self.inner.timer_step.set(self.adjustment().snapshot().step_increment); }
        for (ch, name) in [(replaced, "adjustment"), (old_d != digits, "digits"), (old_c != climb_rate, "climb-rate")] {
            if ch { self.widget().notify_property(name); }
        }
        drop(freeze);
        if replaced { self.widget().queue_resize()?; }
        self.live()?;
        self.refresh_value()
    }

    pub fn set_adjustment(&self, adj: Option<Adjustment>) -> Result<(), ToolkitError> {
        let adj = match adj { Some(a) => a, None => zero_adjustment()? };
        self.configure(Some(adj), self.climb_rate(), self.digits())
    }

    pub fn set_digits(&self, digits: u32) {
        if self.widget().is_destroyed() { return; }
        let digits = digits.min(MAX_SPIN_BUTTON_DIGITS);
        if self.digits() == digits { return; }
        self.inner.state.borrow_mut().digits = digits;
        let _ = self.refresh_value();
        let _ = self.widget().queue_resize();
        self.widget().notify_property("digits");
    }

    pub fn set_increments(&self, step: f64, page: f64) -> Result<(), ToolkitError> {
        self.live()?;
        let src = self.adjustment();
        let c = src.snapshot();
        src.configure(c.value, c.lower, c.upper, step, page, c.page_size)?;
        Ok(())
    }

    pub fn set_range(&self, min: f64, max: f64) -> Result<(), ToolkitError> {
        self.live()?;
        if !min.is_finite() || !max.is_finite() { return Err(spin_err(ErrorKind::InvalidArgument, "non-finite spin button value")); }
        let src = self.adjustment();
        let c = src.snapshot();
        let v = if c.value > max { max } else if c.value < min { min } else { c.value };
        src.configure(v, min, max, c.step_increment, c.page_increment, c.page_size)?;
        Ok(())
    }

    pub fn set_value(&self, value: f64) -> Result<(), ToolkitError> {
        self.live()?;
        if !value.is_finite() { return Err(spin_err(ErrorKind::InvalidArgument, "non-finite spin button value")); }
        if (value - self.value()).abs() > SPIN_BUTTON_EPSILON { self.adjustment().set_value(value)?; Ok(()) }
        else { self.output_current() }
    }

    pub fn set_update_policy(&self, policy: SpinButtonUpdatePolicy) -> Result<(), ToolkitError> {
        self.live()?;
        if std::mem::replace(&mut self.inner.state.borrow_mut().update_policy, policy) != policy {
            self.widget().notify_property("update-policy");
        }
        Ok(())
    }

    pub fn set_wrap(&self, wrap: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if std::mem::replace(&mut self.inner.state.borrow_mut().wrap, wrap) != wrap {
            self.widget().notify_property("wrap");
        }
        Ok(self.widget().queue_draw()?)
    }

    pub fn set_numeric(&self, numeric: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if std::mem::replace(&mut self.inner.state.borrow_mut().numeric, numeric) == numeric { return Ok(()); }
        let dir = if numeric { self.widget().set_direction(Some(WidgetLayoutDirection::LeftToRight)) } else { Ok(()) };
        self.widget().notify_property("numeric");
        Ok(dir?)
    }

    pub fn set_numeric_locale(&self, locale: SpinButtonNumericLocale) -> Result<(), ToolkitError> {
        self.live()?;
        if locale.decimal_point.is_empty() || locale.decimal_point.chars().any(|c| c.is_whitespace() || c.is_ascii_alphanumeric() || matches!(c, '\0' | '+' | '-')) {
            return Err(spin_err(ErrorKind::InvalidText, "invalid spin button numeric locale"));
        }
        self.inner.numeric_locale.replace(locale);
        self.inner.panels.metrics.borrow_mut().numeric_width = None;
        Ok(())
    }

    pub fn set_snap_to_ticks(&self, snap: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if std::mem::replace(&mut self.inner.state.borrow_mut().snap_to_ticks, snap) == snap { return Ok(()); }
        let updated = if snap && self.entry().editable().get_editable() { self.update() } else { Ok(()) };
        self.widget().notify_property("snap-to-ticks");
        updated
    }

    pub fn set_input_hook(&self, h: impl Fn(&SpinButtonInputQuery) -> SpinButtonInput + 'static) -> Result<(), ToolkitError> {
        self.live()?; drop(self.inner.input.replace(Some(Rc::new(h)))); Ok(())
    }
    pub fn clear_input_hook(&self) -> Result<(), ToolkitError> { self.live()?; drop(self.inner.input.replace(None)); Ok(()) }
    pub fn set_output_hook(&self, h: impl Fn(&SpinButtonOutputQuery) -> SpinButtonOutput + 'static) -> Result<(), ToolkitError> {
        self.live()?; drop(self.inner.output.replace(Some(Rc::new(h)))); Ok(())
    }
    pub fn clear_output_hook(&self) -> Result<(), ToolkitError> { self.live()?; drop(self.inner.output.replace(None)); Ok(()) }

    fn output_current(&self) -> Result<(), ToolkitError> {
        self.live()?;
        let snap = self.snapshot();
        let query = SpinButtonOutputQuery { snapshot: snap.clone() };
        let ev = SpinOutputEmission { query: query.clone(), result: RefCell::new(SpinButtonOutput::Unhandled) };
        self.inner.output_signal.emit_handled(&ev);
        let mut res = ev.result.into_inner();
        if res == SpinButtonOutput::Unhandled {
            if let Some(h) = self.inner.output.borrow().clone() { res = h(&query); }
        }
        let text = match res {
            SpinButtonOutput::Unhandled => format_value(snap.adjustment.value, snap.digits, &self.numeric_locale()),
            SpinButtonOutput::Text(t) => t,
        };
        if text != snap.editable.text { self.entry().set_text(&text)?; }
        Ok(())
    }

    fn refresh_value(&self) -> Result<(), ToolkitError> {
        self.output_current()?;
        self.live()?;
        self.inner.value_changed.emit(&self.snapshot());
        let q = self.widget().queue_draw();
        self.widget().notify_property("value");
        Ok(q?)
    }

    pub fn update(&self) -> Result<(), ToolkitError> {
        self.live()?;
        let snap = self.snapshot();
        let ev = SpinInputEmission { query: SpinButtonInputQuery { snapshot: snap.clone() }, result: Cell::new(SpinButtonInput::Unhandled) };
        self.inner.input_signal.emit(&ev);
        let mut input = ev.result.get();
        if input == SpinButtonInput::Unhandled {
            if let Some(h) = self.inner.input.borrow().clone() { input = h(&ev.query); }
        }
        let (mut value, valid) = match input {
            SpinButtonInput::Unhandled => parse_input(&snap.editable.text, &self.numeric_locale())?,
            SpinButtonInput::Value(v) => (v, true),
            SpinButtonInput::Invalid(v) => (v, false),
        };
        self.widget().queue_draw()?;
        let num = snap.adjustment;
        if snap.update_policy == SpinButtonUpdatePolicy::IfValid && (!valid || value < num.lower || value > num.upper) {
            return self.refresh_value();
        }
        if snap.update_policy == SpinButtonUpdatePolicy::Always {
            value = if value < num.lower { num.lower } else if value > num.upper { num.upper } else { value };
        }
        if snap.snap_to_ticks {
            if num.step_increment == 0.0 { return Ok(()); }
            value = num.lower + nearest_higher_tie((value - num.lower) / num.step_increment) * num.step_increment;
        }
        if value.is_nan() { self.output_current() }
        else if value.is_infinite() { Ok(self.adjustment().set_value(finite(num.clamped_value(value))?)?) }
        else { self.set_value(value) }
    }

    pub fn spin(&self, mut dir: SpinType, mut inc: f64) -> Result<(), ToolkitError> {
        self.live()?;
        if !inc.is_finite() { return Err(spin_err(ErrorKind::InvalidArgument, "non-finite spin button value")); }
        let snap = self.snapshot();
        let num = snap.adjustment;
        if inc != 0.0 && inc != num.step_increment && matches!(dir, SpinType::StepForward | SpinType::StepBackward) {
            if dir == SpinType::StepBackward && inc > 0.0 { inc = -inc; }
            dir = SpinType::UserDefined;
        }
        let inc = match dir {
            SpinType::StepForward => num.step_increment,
            SpinType::StepBackward => -num.step_increment,
            SpinType::PageForward => num.page_increment,
            SpinType::PageBackward => -num.page_increment,
            SpinType::Home => -(num.value - num.lower),
            SpinType::End => num.upper - num.value,
            SpinType::UserDefined => inc,
        };
        let unchanged = match dir {
            SpinType::Home => -inc <= SPIN_BUTTON_EPSILON,
            SpinType::End => inc <= SPIN_BUTTON_EPSILON,
            _ => inc == 0.0,
        };
        if unchanged { return Ok(()); }
        let (mut val, mut wrapped) = (num.value + inc, false);
        if inc > 0.0 {
            if snap.wrap && (num.value - num.upper).abs() < SPIN_BUTTON_EPSILON { val = num.lower; wrapped = true; }
            else { val = val.min(num.upper); }
        } else if snap.wrap && (num.value - num.lower).abs() < SPIN_BUTTON_EPSILON { val = num.upper; wrapped = true; }
        else { val = val.max(num.lower); }
        val = finite(val)?;
        if (val - num.value).abs() > SPIN_BUTTON_EPSILON { self.adjustment().set_value(val)?; }
        if wrapped { self.live()?; self.inner.wrapped.emit(&self.snapshot()); }
        Ok(())
    }

    pub fn replace_selection(&self, text: &str) -> Result<(), ToolkitError> {
        self.live()?; self.widget().ensure_interactive()?; self.require_editable()?;
        if self.numeric() {
            let ed = self.entry().editable().snapshot();
            let sel = ed.selection_bounds();
            let rem = format!("{}{}", ed.text.chars().take(sel.start).collect::<String>(), ed.text.chars().skip(sel.end).collect::<String>());
            if !valid_numeric_insert(&rem, text, sel.start, self.digits(), &self.numeric_locale()) {
                return Err(spin_err(ErrorKind::InvalidText, "spin button numeric text rejected"));
            }
        }
        Ok(self.entry().replace_selection(text)?)
    }

    pub fn user_spin(&self, dir: SpinType, inc: f64) -> Result<(), ToolkitError> {
        self.live()?; self.widget().ensure_interactive()?; self.require_editable()?;
        self.update()?;
        self.live()?; self.widget().ensure_interactive()?; self.require_editable()?;
        self.spin(dir, inc)
    }

    pub fn activate(&self) -> Result<(), ToolkitError> { self.live()?; Ok(self.entry().activate()?) }

    pub fn set_orientation(&self, orientation: BoxOrientation) -> Result<(), ToolkitError> {
        self.live()?;
        if self.inner.orientation.replace(orientation) == orientation { return Ok(()); }
        self.synchronize_orientation_style();
        self.widget().notify_property("orientation");
        Ok(self.widget().queue_resize_and_draw()?)
    }

    fn install_swipe(&self) -> Result<(), ToolkitError> {
        use crate::gesture::EventSequenceState;
        let fail = |_| spin_err(ErrorKind::InvalidArgument, "spin button gesture failed");
        let swipe = crate::gesture::GestureSwipe::new(&self.widget()).map_err(fail)?;
        swipe.set_touch_only(true);
        swipe.controller().set_propagation_phase(crate::event_controller::PropagationPhase::Capture).map_err(fail)?;
        let (wk, g) = (self.downgrade(), swipe.downgrade());
        swipe.connect_begin(move |_| {
            let (Some(s), Some(g)) = (wk.upgrade(), g.upgrade()) else { return; };
            if g.get_last_event(g.get_current_sequence()).and_then(|e| s.event_point(&e)).is_some_and(|(_, _, p)| p.is_some()) {
                let _ = g.set_state(EventSequenceState::Denied);
            }
            let _ = g.set_state(EventSequenceState::Claimed);
            s.keep(s.widget().grab_focus().map(drop).map_err(Into::into));
        });
        let (wk, g) = (self.downgrade(), swipe.downgrade());
        swipe.connect_update(move |_| {
            let (Some(s), Some(g)) = (wk.upgrade(), g.upgrade()) else { return; };
            if let Some(v) = g.get_velocity() { s.keep(s.spin(SpinType::UserDefined, -v.y / SPIN_SWIPE_VELOCITY_DIVISOR)); }
        });
        self.inner.panels.swipe.replace(Some(swipe.gesture()));
        Ok(())
    }

    fn synchronize_orientation_style(&self) {
        let o = self.orientation();
        if self.inner.orientation_style.synchronize(&self.widget(), o, || self.orientation() == o).is_err() {
            self.keep_class_error(spin_err(ErrorKind::Render, "spin button panel render failed"));
        }
    }

    fn keep_class_error(&self, e: ToolkitError) { self.inner.panels.error.set(Some(e)); }
    fn keep(&self, r: Result<(), ToolkitError>) { if let Err(e) = r { self.keep_class_error(e); } }
    fn redraw(&self) { if let Err(e) = self.widget().queue_draw() { self.keep_class_error(e.into()); } }

    pub(crate) fn panel_allocation(&self, panel: SpinButtonPanel) -> Option<GdkRectangle> {
        Some(self.panel_style(panel).ok()?.margin.inner_rectangle(self.inner.panels.outer.get()[panel.index()]?))
    }

    pub(crate) fn panel_at_limit(&self, panel: SpinButtonPanel) -> bool {
        if self.wrap() { return false; }
        let num = self.adjustment().snapshot();
        let eff = match (num.step_increment > 0.0, panel) {
            (true, p) => p, (false, SpinButtonPanel::Up) => SpinButtonPanel::Down, (false, SpinButtonPanel::Down) => SpinButtonPanel::Up,
        };
        match eff {
            SpinButtonPanel::Up => num.upper - num.value <= SPIN_BUTTON_EPSILON,
            SpinButtonPanel::Down => num.value - num.lower <= SPIN_BUTTON_EPSILON,
        }
    }

    pub(crate) fn panel_state(&self, panel: SpinButtonPanel) -> WidgetPathState {
        let local = WidgetPathState::FOCUSED.bits() | WidgetPathState::ACTIVE.bits() | WidgetPathState::PRELIGHT.bits() | WidgetPathState::DROP_ACTIVE.bits();
        let mut bits = self.widget().get_state_flags().bits() & !local;
        let p = &self.inner.panels;
        if bits & WidgetPathState::INSENSITIVE.bits() != 0 || self.panel_at_limit(panel) || !self.entry().editable().get_editable() {
            bits |= WidgetPathState::INSENSITIVE.bits();
        } else if p.click_child.get() == Some(panel) { bits |= WidgetPathState::ACTIVE.bits(); }
        else if p.in_child.get() == Some(panel) && p.click_child.get().is_none() { bits |= WidgetPathState::PRELIGHT.bits(); }
        WidgetPathState::from_bits(bits).unwrap_or(WidgetPathState::NORMAL)
    }

    fn panel_style(&self, panel: SpinButtonPanel) -> Result<crate::css::CssComputedStyle, ToolkitError> {
        let state = self.panel_state(panel);
        if let Some((cached, style)) = &self.inner.panels.metrics.borrow().panel_styles[panel.index()] {
            if *cached == state { return Ok(style.clone()); }
        }
        let ctx = self.entry().editable_style_context().map_err(render_failure)?;
        let cap = ctx.capture().and_then(|c| c.child(SPIN_PANEL_NODE, &[panel.style_class()], state)).map_err(render_failure)?;
        let css = cap.computed();
        self.inner.panels.metrics.borrow_mut().panel_styles[panel.index()] = Some((state, css.clone()));
        Ok(css)
    }

    fn panel_size(&self, panel: SpinButtonPanel) -> Result<[i64; 2], ToolkitError> {
        let css = self.panel_style(panel)?;
        let (w, h) = crate::icon_set::IconSizes::new().lookup(crate::icon_set::IconSize::MENU)
            .ok_or(spin_err(ErrorKind::Render, "spin button panel render failed"))?;
        let [l, t, r, b] = box_insets(&css);
        Ok([i64::from(w).max(i64::from(css.minimum_width)) + l + r, i64::from(h).max(i64::from(css.minimum_height)) + t + b])
    }

    fn widget_insets(&self) -> Result<[i64; 4], ToolkitError> {
        let ctx = self.entry().editable_style_context().map_err(render_failure)?;
        let state = ctx.get_state();
        if let Some((cached, insets)) = self.inner.panels.metrics.borrow().widget_insets {
            if cached == state { return Ok(insets); }
        }
        let cap = ctx.capture().map_err(render_failure)?;
        let insets = box_insets(&cap.computed());
        self.inner.panels.metrics.borrow_mut().widget_insets = Some((state, insets));
        Ok(insets)
    }

    fn panel_layout(&self, content: GdkRectangle) -> Result<(GdkRectangle, [GdkRectangle; 2]), ToolkitError> {
        let (down, up) = (self.panel_size(SpinButtonPanel::Down)?, self.panel_size(SpinButtonPanel::Up)?);
        let (x, y, w, h) = (i64::from(content.x), i64::from(content.y), i64::from(content.width), i64::from(content.height));
        let rect = |x: i64, y: i64, w: i64, h: i64| -> Result<GdkRectangle, ToolkitError> {
            Ok(GdkRectangle { x: spin_pixel(x)?, y: spin_pixel(y)?, width: spin_pixel(w.max(0))?, height: spin_pixel(h.max(0))? })
        };
        if self.orientation() == BoxOrientation::Horizontal {
            // Use the same bookends for painting, input windows and the editable area.
            let side = down[0].max(up[0]).min(h).min(w / 2).max(0);
            let cy = y + (h - side) / 2;
            let mut ends = [rect(x, cy, side, side)?, rect(x + w - side, cy, side, side)?];
            if self.widget().direction() == WidgetLayoutDirection::RightToLeft { ends.reverse(); }
            Ok((rect(x + side, y, w - 2 * side, h)?, ends))
        } else {
            let th = h - up[1] - down[1];
            Ok((rect(x, y + up[1], w, th)?, [rect(x, y + up[1] + th.max(0), w, down[1])?, rect(x, y, w, up[1])?]))
        }
    }

    pub fn numeric_text_width(&self) -> Result<u32, ToolkitError> {
        let fail = || spin_err(ErrorKind::Render, "spin button panel render failed");
        let w = self.widget();
        let ctx = self.entry().editable_style_context()?;
        let state = ctx.get_state();
        let ((lo, hi), digits) = (self.range(), self.digits());
        let (lo_bits, hi_bits) = (lo.to_bits(), hi.to_bits());
        if let Some((cs, cl, ch, cd, width)) = self.inner.panels.metrics.borrow().numeric_width {
            if cs == state && cl == lo_bits && ch == hi_bits && cd == digits { return Ok(width); }
        }
        let services = w.effective_text_render_services()?.ok_or_else(fail)?;
        let map = w.effective_font_map()?.ok_or_else(fail)?;
        let desc = ctx.get_font_for_render(state).map_err(render_failure)?.ok_or_else(fail)?;
        let size = f64::from(desc.size) / f64::from(crate::text_attributes::TEXT_FONT_SCALE);
        if !desc.absolute_size || !size.is_finite() || size <= 0.0 { return Err(fail()); }
        let font = map.resolve(&desc).map_err(render_failure)?.font();
        let origin = crate::vector_path::PathPoint::new(0.0, 0.0).map_err(render_failure)?;
        let locale = self.numeric_locale();
        let mut width = MIN_SPIN_BUTTON_WIDTH;
        for val in [hi, lo] {
            let text = format_value(val.clamp(-SPIN_TEXT_WIDTH_VALUE_LIMIT, SPIN_TEXT_WIDTH_VALUE_LIMIT), digits, &locale);
            let mut opts = crate::text_layout::ShapedTextLayoutOptions::new(origin, f64::from(crate::layout::MAX_PIXEL_COUNT), size, crate::text_run::TextShapeDirection::LeftToRight);
            opts.missing_glyphs = services.missing_glyphs;
            let layout = crate::text_layout::ShapedTextLayout::from_text(font.clone(), &text, opts, &services.shaping).map_err(render_failure)?;
            let meas = layout.lines().iter().map(|l| l.width()).fold(0.0, f64::max).ceil();
            if !meas.is_finite() || meas > f64::from(crate::layout::MAX_PIXEL_COUNT) {
                return Err(spin_err(ErrorKind::Overflow, "spin button arithmetic overflow"));
            }
            width = width.max(meas as u32);
        }
        self.inner.panels.metrics.borrow_mut().numeric_width = Some((state, lo_bits, hi_bits, digits, width));
        Ok(width)
    }

    fn measure(&self, axis: WidgetLayoutAxis, entry: (WidgetAxisSize, WidgetBaselines)) -> Result<(WidgetAxisSize, WidgetBaselines), ToolkitError> {
        let (size, base) = entry;
        if size.minimum < 0 || size.natural < 0 { return Ok(entry); }
        let (down, up) = (self.panel_size(SpinButtonPanel::Down)?, self.panel_size(SpinButtonPanel::Up)?);
        let idx = usize::from(axis == WidgetLayoutAxis::Vertical);
        let along = (idx == 0) == (self.orientation() == BoxOrientation::Horizontal);
        let (min, nat) = (i64::from(size.minimum), i64::from(size.natural));
        let (min, nat, shifts) = if along {
            let ext = down[idx] + up[idx];
            (min + ext, nat + ext, [up[1], up[1]])
        } else {
            let [l, t, r, b] = self.widget_insets()?;
            let panels = down[idx].max(up[idx]) + if idx == 0 { l + r } else { t + b };
            let (gm, gn) = (min.max(panels), nat.max(panels));
            (gm, gn, [(gm - min) / 2, (gn - nat) / 2])
        };
        let mv = |b: i32, sh: i64| if b < 0 { Ok(b) } else { spin_pixel(i64::from(b) + sh) };
        Ok((
            WidgetAxisSize { minimum: spin_pixel(min)?, natural: spin_pixel(nat)? },
            WidgetBaselines { minimum: mv(base.minimum, shifts[0])?, natural: mv(base.natural, shifts[1])? },
        ))
    }

    fn allocate_panels(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        if !w.is_visible() { return Ok(()); }
        let (_, panels) = self.panel_layout(self.entry().get_text_area_size_default()?)?;
        let alloc = w.allocation();
        let mut outer = [None; 2];
        for p in SpinButtonPanel::ALL {
            let mut r = panels[p.index()];
            r.x = spin_pixel(i64::from(r.x) + i64::from(alloc.x))?;
            r.y = spin_pixel(i64::from(r.y) + i64::from(alloc.y))?;
            outer[p.index()] = Some(r);
        }
        self.inner.panels.outer.set(outer);
        for (p, win) in self.inner.panels.windows.borrow().clone() {
            let b = self.panel_border_box(p);
            wait_window(&win, win.move_resize(f64::from(b.x), f64::from(b.y), f64::from(b.width), f64::from(b.height)))
                .map_err(|_| spin_err(ErrorKind::Native, "spin button panel native failed"))?;
        }
        Ok(())
    }

    fn panel_border_box(&self, panel: SpinButtonPanel) -> GdkRectangle {
        self.panel_allocation(panel).unwrap_or(GdkRectangle { x: 0, y: 0, width: SPIN_PENDING_PANEL_EXTENT, height: SPIN_PENDING_PANEL_EXTENT })
    }

    fn realize_panels(&self) -> Result<(), ToolkitError> {
        if !self.inner.panels.windows.borrow().is_empty() { return Ok(()); }
        let w = self.widget();
        let parent = w.get_parent_window()?.ok_or(spin_err(ErrorKind::Native, "spin button panel native failed"))?;
        for p in SpinButtonPanel::ALL {
            let win = create_widget_child_window(&w, &parent, self.panel_border_box(p), SPIN_PANEL_EVENTS, true)
                .map_err(|_| spin_err(ErrorKind::Native, "spin button panel native failed"))?;
            self.inner.panels.windows.borrow_mut().push((p, win));
        }
        self.output_current()?;
        Ok(w.queue_resize()?)
    }

    fn panel_windows(&self) -> Vec<GdkWindow> { self.inner.panels.windows.borrow().iter().map(|(_, w)| w.clone()).collect() }

    fn event_point(&self, event: &GdkEvent) -> Option<(i64, i64, Option<SpinButtonPanel>)> {
        let pt = event.get_coords()?;
        if !pt.x.is_finite() || !pt.y.is_finite() { return None; }
        let (x, y) = (pt.x.floor() as i64, pt.y.floor() as i64);
        let a = self.widget().allocation();
        let Some(src) = event.get_native_window_owner() else { return Some((x + i64::from(a.x), y + i64::from(a.y), None)); };
        for (p, win) in self.inner.panels.windows.borrow().clone() {
            if win.shares_object_with(&src) {
                let b = self.panel_allocation(p)?;
                return Some((x + i64::from(b.x), y + i64::from(b.y), Some(p)));
            }
        }
        Some((x, y, None))
    }

    fn panel_at(&self, x: i64, y: i64) -> Option<SpinButtonPanel> {
        SpinButtonPanel::ALL.into_iter().find(|p| {
            self.panel_allocation(*p).is_some_and(|b| {
                let (l, t) = (i64::from(b.x), i64::from(b.y));
                (l..l + i64::from(b.width)).contains(&x) && (t..t + i64::from(b.height)).contains(&y)
            })
        })
    }

    fn event_panel(&self, e: &GdkEvent) -> Option<SpinButtonPanel> {
        let (x, y, w) = self.event_point(e)?;
        w.or_else(|| self.panel_at(x, y))
    }

    fn panel_press(&self, event: &GdkEvent) -> Option<bool> {
        if self.inner.panels.button.get() != 0 { return Some(false); }
        let panel = self.event_panel(event)?;
        let w = self.widget();
        if !w.has_focus() { self.keep(w.grab_focus().map(drop).map_err(Into::into)); }
        let btn = event.get_button().unwrap_or(0);
        self.inner.panels.button.set(btn);
        if self.entry().editable().get_editable() {
            self.keep(self.update());
            let num = self.adjustment().snapshot();
            match btn {
                SPIN_PRIMARY_BUTTON => self.start_spinning(panel, num.step_increment),
                SPIN_MIDDLE_BUTTON => self.start_spinning(panel, num.page_increment),
                _ => self.inner.panels.click_child.set(Some(panel)),
            }
        }
        self.redraw();
        Some(true)
    }

    fn start_spinning(&self, panel: SpinButtonPanel, step: f64) {
        let p = &self.inner.panels;
        p.click_child.set(Some(panel));
        if p.timer.borrow().is_none() {
            self.inner.timer_step.set(step);
            p.need_timer.set(true);
            self.arm_timer(SPIN_TIMEOUT_INITIAL_MS);
        }
        self.keep(self.spin(SpinType::UserDefined, panel.sign() * step));
    }

    fn arm_timer(&self, ms: u64) {
        let svc: Option<WeakRuntimeTimingService> = self.widget().timer_event_runtime().ok().flatten().and_then(|r| r.timing_service());
        let Some(timing) = svc.and_then(|s| s.upgrade()) else { return; };
        let wk = self.downgrade();
        let t = timing.timeout_full(crate::context::DEFAULT_TIMEOUT_PRIORITY, ms, move || {
            if let Some(s) = wk.upgrade() { s.timer_fired(); }
        });
        self.inner.panels.timer.replace(t.ok());
    }

    fn timer_fired(&self) {
        drop(self.inner.panels.timer.take());
        let Some(panel) = self.inner.panels.click_child.get() else { return; };
        let step = self.inner.timer_step.get();
        self.keep(self.spin(SpinType::UserDefined, panel.sign() * step));
        if self.inner.panels.click_child.get().is_none() { return; }
        if !self.inner.panels.need_timer.replace(false) && self.climb_rate() > 0.0 && step < self.adjustment().snapshot().page_increment {
            let calls = self.inner.timer_calls.get();
            if calls < SPIN_BUTTON_ACCELERATION_CALLS { self.inner.timer_calls.set(calls + 1); }
            else { self.inner.timer_calls.set(0); self.inner.timer_step.set(step + self.climb_rate()); }
        }
        if self.inner.panels.timer.borrow().is_none() { self.arm_timer(SPIN_TIMEOUT_REPEAT_MS); }
    }

    fn stop_spinning(&self) -> bool {
        let p = &self.inner.panels;
        let did = p.timer.take().is_some();
        p.need_timer.set(false);
        p.button.set(0);
        self.inner.timer_step.set(self.adjustment().snapshot().step_increment);
        self.inner.timer_calls.set(0);
        p.click_child.set(None);
        did
    }

    fn panel_release(&self, event: &GdkEvent) -> Option<bool> {
        let btn = event.get_button()?;
        if btn == 0 || btn != self.inner.panels.button.get() { return None; }
        let cc = self.inner.panels.click_child.get();
        self.stop_spinning();
        if btn == SPIN_SECONDARY_BUTTON && cc.is_some() && self.event_panel(event) == cc {
            let num = self.adjustment().snapshot();
            let (diff, sign) = if cc == Some(SpinButtonPanel::Down) { (num.value - num.lower, -1.0) } else { (num.upper - num.value, 1.0) };
            if diff > SPIN_BUTTON_EPSILON { self.keep(self.spin(SpinType::UserDefined, sign * diff)); }
        }
        self.redraw();
        Some(true)
    }

    fn panel_motion(&self, event: &GdkEvent) -> Option<bool> {
        if self.inner.panels.button.get() != 0 { return Some(false); }
        let panel = self.event_panel(event);
        if self.inner.panels.in_child.replace(panel) != panel { self.redraw(); }
        if panel.is_some() { return Some(false); }
        self.inner.panels.swipe.borrow().as_ref().map(|s| s.is_recognized()).filter(|r| *r)
    }

    fn panel_crossing(&self, event: &GdkEvent, entered: bool) {
        let p = if entered { self.event_panel(event) } else { None };
        if self.inner.panels.in_child.replace(p) != p { self.redraw(); }
    }

    fn panel_scroll(&self, event: &GdkEvent) -> Option<bool> {
        let sign = match event.get_scroll_direction()? { GdkScrollDirection::Up => 1.0, GdkScrollDirection::Down => -1.0, _ => return None };
        let w = self.widget();
        if !w.has_focus() { self.keep(w.grab_focus().map(drop).map_err(Into::into)); }
        self.keep(self.spin(SpinType::UserDefined, sign * self.adjustment().snapshot().step_increment));
        Some(true)
    }

    fn key_binding(&self, event: &GdkEvent) -> Option<(RangeAction, bool)> {
        let kv = event.get_keyval()?;
        let mods = event.get_state().unwrap_or(0) & SPIN_BINDING_MODIFIERS;
        // Handle printable step keys before Entry can insert them. A main-keyboard
        // plus often carries Shift, even though its translated keyval is already '+'.
        if mods == 0 || mods == crate::accelerator::ACCEL_SHIFT {
            match kv {
                0x2b | 0xffab => return Some((RangeAction::StepUp, true)),   // plus, KP_Add
                0x2d | 0xffad => return Some((RangeAction::StepDown, true)), // minus, KP_Subtract
                _ => {}
            }
        }
        SPIN_KEY_BINDINGS.iter().find(|(n, req, _)| crate::keysym::keyval_from_name(n) == kv && *req == mods)
            .map(|(n, _, a)| (*a, matches!(*n, "Home" | "End")))
    }

    fn activate_binding(&self, action: RangeAction) {
        if let Err(e) = self.change_value(action) { if !e.is(ErrorKind::PermissionDenied) { self.keep_class_error(e); } }
    }

    fn paint_panels(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let outers = self.inner.panels.outer.get();
        for panel in SpinButtonPanel::ALL {
            let Some(outer) = outers[panel.index()] else { continue; };
            let css = self.panel_style(panel)?;
            crate::css_paint::paint_css_box_in_allocation(&css, &draw.context, outer)?;
            let bb = css.margin.inner_rectangle(outer);
            let content = inset(inset(bb, uniform_padding(css.border_width)), css.padding);
            let (Some(area), Some(content)) = (pixel_rect(bb), pixel_rect(content)) else { continue; };
            let mut ctx = draw.context.clone();
            let Some(clip) = ctx.clip.intersection(area) else { continue; };
            ctx.clip = clip;
            let Some(pixels) = self.panel_icon(panel, &css) else { continue; };
            ctx.paint_image(&crate::image::ImageSnapshot::from_pixels(pixels), content).map_err(render_failure)?;
        }
        Ok(())
    }

    fn panel_icon(&self, panel: SpinButtonPanel, css: &crate::css::CssComputedStyle) -> Option<std::sync::Arc<crate::image::ImagePixels>> {
        if let Some(i) = &self.inner.panels.icons.borrow()[panel.index()] {
            if i.color == css.color && i.effect == css.icon_effect { return Some(i.pixels.clone()); }
        }
        let provider = self.entry().icon_provider().or_else(|| {
            let theme: Rc<dyn crate::image::ImageIconProvider> = Rc::new(self.widget().containing_window().ok().flatten()?.environment().icon_theme());
            Some(theme)
        })?;
        let (w, h) = crate::icon_set::IconSizes::new().lookup(crate::icon_set::IconSize::MENU)?;
        let req = crate::image::ImageIconRequest {
            icon: crate::image::ImageIcon::Name(std::sync::Arc::from(panel.icon_name())),
            semantic_size: crate::icon_set::IconSize::MENU, width: u32::try_from(w).ok()?, height: u32::try_from(h).ok()?,
            use_fallback: true, force_size: false,
            symbolic: Some(crate::icon_theme::IconSymbolicColors { foreground: css.color, success: None, warning: None, error: None }),
        };
        let px = match provider.load(&req) {
            Ok(Some(p)) => p, Ok(None) => return None,
            Err(_) => { self.keep_class_error(spin_err(ErrorKind::Render, "spin button panel render failed")); return None; }
        };
        let px = match crate::icon_set::apply_icon_effect(px, css.icon_effect) {
            Ok(p) => p,
            Err(_) => { self.keep_class_error(spin_err(ErrorKind::Render, "spin button panel render failed")); return None; }
        };
        self.inner.panels.icons.borrow_mut()[panel.index()] = Some(SpinPanelIcon { color: css.color, effect: css.icon_effect, pixels: px.clone() });
        Some(px)
    }
}

struct SpinWidgetClass { parent: Rc<dyn WidgetClass>, spin: Rc<OnceCell<WeakSpinButton>> }

impl SpinWidgetClass {
    fn spin(&self) -> Option<SpinButton> { self.spin.get().and_then(WeakSpinButton::upgrade) }
    fn measured(&self, axis: WidgetLayoutAxis, entry: (WidgetAxisSize, WidgetBaselines)) -> (WidgetAxisSize, WidgetBaselines) {
        let Some(s) = self.spin() else { return entry; };
        s.measure(axis, entry).unwrap_or_else(|e| { s.keep_class_error(e); entry })
    }
    fn width(&self, entry: WidgetAxisSize) -> WidgetAxisSize { self.measured(WidgetLayoutAxis::Horizontal, (entry, NO_SPIN_BASELINES)).0 }
    fn entry_width(&self, width: i32) -> i32 {
        let Some(s) = self.spin().filter(|s| width >= 0 && s.orientation() != BoxOrientation::Vertical) else { return width; };
        let panels: i64 = SpinButtonPanel::ALL.into_iter().map(|p| s.panel_size(p).map(|sz| sz[0])).sum::<Result<i64, _>>().unwrap_or(0);
        i32::try_from((i64::from(width) - panels).max(0)).unwrap_or(width)
    }
}

macro_rules! fwd_parent {
    ($(fn $m:ident(&self $(, $a:ident : $t:ty)*) $(-> $r:ty)?;)*) => {
        $(fn $m(&self $(, $a: $t)*) $(-> $r)? { self.parent.$m($($a),*) })*
    };
}

impl WidgetClass for SpinWidgetClass {
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        let _ = w.set_events(w.get_events().union(GdkEventMask::KEY_RELEASE));
        self.parent.realize(w)?;
        if let Some(s) = self.spin() { if let Err(e) = s.realize_panels() { s.keep_class_error(e); } }
        Ok(())
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = self.parent.map(w).await?;
            if let Some(s) = self.spin() { for win in s.panel_windows() { win.show().await?; } }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let mut first = None;
            if let Some(s) = self.spin() {
                s.stop_spinning();
                for win in s.panel_windows() { first = first.or(Some(win.hide().await?)); }
            }
            Ok(first.or(self.parent.unmap(w).await?))
        })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let mut first = None;
            if let Some(s) = self.spin() {
                let retired = std::mem::take(&mut *s.inner.panels.windows.borrow_mut());
                s.inner.panels.in_child.set(None);
                for (_, win) in retired { first = first.or(destroy_widget_child_window(w, &win).await?); }
            }
            Ok(first.or(self.parent.unrealize(w).await?))
        })
    }
    fn preferred_size(&self, w: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        if axis == WidgetLayoutAxis::Horizontal {
            self.width(self.parent.preferred_size(w, axis, for_size))
        } else {
            self.get_preferred_height_and_baseline_for_width(w, for_size).0
        }
    }
    fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, width: i32) -> (WidgetAxisSize, WidgetBaselines) {
        self.measured(WidgetLayoutAxis::Vertical, self.parent.get_preferred_height_and_baseline_for_width(w, self.entry_width(width)))
    }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let Some(s) = self.spin() else { return self.parent.size_allocate(w, alloc, baseline); };
        let baseline = match s.orientation() {
            BoxOrientation::Vertical if baseline >= 0 => s.panel_size(SpinButtonPanel::Up).ok().and_then(|sz| i32::try_from(i64::from(baseline) - sz[1]).ok()).unwrap_or(baseline),
            _ => baseline,
        };
        self.parent.size_allocate(w, alloc, baseline)?;
        if let Err(e) = s.allocate_panels() { s.keep_class_error(e); }
        Ok(())
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let h = self.parent.draw(draw)?;
        if let Some(s) = self.spin() { if let Err(e) = s.paint_panels(draw) { s.keep_class_error(e); } }
        Ok(h)
    }
    fn style_updated(&self, w: &WidgetState) {
        if let Some(s) = self.spin() {
            *s.inner.panels.icons.borrow_mut() = [None, None];
            *s.inner.panels.metrics.borrow_mut() = SpinMetricCache::default();
        }
        self.parent.style_updated(w)
    }
    fn button_press_event(&self, e: &WidgetEvent) -> bool { self.spin().and_then(|s| s.panel_press(&e.event)).unwrap_or_else(|| self.parent.button_press_event(e)) }
    fn button_release_event(&self, e: &WidgetEvent) -> bool { self.spin().and_then(|s| s.panel_release(&e.event)).unwrap_or_else(|| self.parent.button_release_event(e)) }
    fn motion_notify_event(&self, e: &WidgetEvent) -> bool { self.spin().and_then(|s| s.panel_motion(&e.event)).unwrap_or_else(|| self.parent.motion_notify_event(e)) }
    fn enter_notify_event(&self, e: &WidgetEvent) -> bool { if let Some(s) = self.spin() { s.panel_crossing(&e.event, true); } self.parent.enter_notify_event(e) }
    fn leave_notify_event(&self, e: &WidgetEvent) -> bool { if let Some(s) = self.spin() { s.panel_crossing(&e.event, false); } self.parent.leave_notify_event(e) }
    fn scroll_event(&self, e: &WidgetEvent) -> bool { self.spin().and_then(|s| s.panel_scroll(&e.event)).unwrap_or_else(|| self.parent.scroll_event(e)) }
    fn key_press_event(&self, e: &WidgetEvent) -> bool {
        let Some(s) = self.spin() else { return self.parent.key_press_event(e); };
        let Some((act, overrides)) = s.key_binding(&e.event) else { return self.parent.key_press_event(e); };
        if !overrides && self.parent.key_press_event(e) { return true; }
        if e.widget.is_destroyed() { return false; }
        s.activate_binding(act);
        true
    }
    fn key_release_event(&self, e: &WidgetEvent) -> bool {
        match self.spin() { Some(s) => { let _ = s.reset_key_repeat(); true } None => self.parent.key_release_event(e) }
    }
    fn focus_out_event(&self, e: &WidgetEvent) -> bool {
        if let Some(s) = self.spin() { if s.entry().editable().get_editable() { s.keep(s.update()); } }
        self.parent.focus_out_event(e)
    }
    fn grab_notify(&self, w: &WidgetState, was_shadowed: bool) {
        self.parent.grab_notify(w, was_shadowed);
        if let (false, Some(s)) = (was_shadowed, self.spin()) { if s.stop_spinning() { s.redraw(); } }
    }
    fn state_flags_changed(&self, c: &WidgetStateFlagsChange) {
        self.parent.state_flags_changed(c);
        if let (false, Some(s)) = (c.widget.is_sensitive(), self.spin()) { s.stop_spinning(); s.redraw(); }
    }
    fn retire_signal_handlers(&self, w: &WidgetState) {
        if let Some(s) = self.spin() {
            let i = &s.inner;
            i.value_changed.disconnect_all(); i.wrapped.disconnect_all(); i.input_signal.disconnect_all();
            i.output_signal.disconnect_all(); i.change_value_signal.disconnect_all();
        }
        self.parent.retire_signal_handlers(w)
    }

    fwd_parent! {
        fn hierarchy_changed(&self, e: &WidgetParentEvent);
        fn get_accessible(&self, w: &WidgetState) -> Result<crate::accessibility::Accessible, ToolkitError>;
        fn drag_begin(&self, e: &WidgetDragSourceEvent);
        fn drag_end(&self, e: &WidgetDragSourceEvent);
        fn drag_data_delete(&self, e: &WidgetDragSourceEvent);
        fn drag_data_get(&self, r: &WidgetDragDataRequest);
        fn drag_motion(&self, e: &WidgetDragDestinationEvent) -> bool;
        fn drag_drop(&self, e: &WidgetDragDestinationEvent) -> bool;
        fn drag_leave(&self, e: &WidgetDragLeave);
        fn drag_data_received(&self, e: &WidgetDragDataReceived);
        fn compute_expand(&self, w: &WidgetState, h: &mut bool, v: &mut bool) -> Result<(), ToolkitError>;
        fn focus(&self, r: &WidgetFocusRequest) -> Result<bool, WidgetError>;
        fn move_focus(&self, r: &WidgetFocusRequest) -> Result<(), WidgetError>;
        fn keynav_failed(&self, r: &WidgetFocusRequest) -> Result<bool, WidgetError>;
        fn popup_menu(&self, w: &WidgetState) -> Result<bool, WidgetError>;
        fn can_activate_accel(&self, r: &WidgetAccelRequest) -> Result<bool, WidgetError>;
        fn mnemonic_activate(&self, w: &WidgetState, g: bool) -> Result<bool, WidgetError>;
        fn show_help(&self, r: &WidgetHelpRequest) -> Result<bool, ToolkitError>;
        fn query_tooltip(&self, q: &WidgetTooltipQuery) -> Result<bool, ToolkitError>;
        fn child_notify(&self, n: &WidgetChildNotification);
        fn dispatch_child_properties_changed(&self, w: &WidgetState, p: &[Rc<str>]) -> Result<(), WidgetError>;
        fn show(&self, w: &WidgetState) -> Result<(), WidgetError>;
        fn show_all(&self, w: &WidgetState) -> Result<bool, WidgetError>;
        fn hide(&self, w: &WidgetState) -> Result<(), WidgetError>;
        fn destroy(&self, w: &WidgetState);
        fn grab_focus(&self, w: &WidgetState) -> Result<bool, WidgetError>;
        fn direction_changed(&self, w: &WidgetState, p: WidgetLayoutDirection);
        fn event(&self, e: &WidgetEvent) -> bool;
        fn touch_event(&self, e: &WidgetEvent) -> bool;
        fn focus_in_event(&self, e: &WidgetEvent) -> bool;
        fn window_state_event(&self, e: &WidgetEvent) -> bool;
        fn selection_clear_event(&self, e: &WidgetEvent) -> bool;
        fn selection_request_event(&self, e: &WidgetEvent) -> bool;
        fn selection_notify_event(&self, e: &WidgetEvent) -> bool;
        fn grab_broken_event(&self, e: &WidgetEvent) -> bool;
        fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode;
        fn has_baseline_support(&self, w: &WidgetState) -> bool;
        fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError>;
        fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError>;
        fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError>;
        fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError>;
    }
}

pub(crate) fn paint_css_gadget_box(ctx: &crate::widget::WidgetDrawContext, outer: GdkRectangle, css: &crate::css::CssComputedStyle) -> Result<(), ToolkitError> {
    use crate::vector_render::{VectorClipRect, VectorClippedPaintFill, VectorPaint};
    let Some(area) = pixel_rect(css.margin.inner_rectangle(outer)) else { return Ok(()); };
    let Some(clip) = ctx.clip.intersection(area) else { return Ok(()); };
    let clip = VectorClipRect::from_rect(clip).map_err(render_failure)?;
    let flatten = crate::vector_path::FlattenOptions::default();
    let mut paints = css.background_fills(area, Some(clip)).map_err(render_failure)?;
    let side = |w: f64, lim: u32| if w.is_finite() && w > 0.0 { w.round().min(f64::from(lim)) as u32 } else { 0 };
    let (top, left) = (side(css.border_widths.top, area.height()), side(css.border_widths.left, area.width()));
    let (bottom, right) = (side(css.border_widths.bottom, area.height() - top), side(css.border_widths.right, area.width() - left));
    let mid = area.height() - top - bottom;
    for (x, y, w, h, color) in [
        (area.x(), area.y(), area.width(), top, css.border),
        (area.x(), area.bottom() - i64::from(bottom), area.width(), bottom, css.border_bottom),
        (area.x(), area.y() + i64::from(top), left, mid, css.border_left),
        (area.right() - i64::from(right), area.y() + i64::from(top), right, mid, css.border_right),
    ] {
        if w > 0 && h > 0 {
            let rect = PixelRect::new(x, y, w, h).map_err(render_failure)?;
            let mut fill = crate::vector_render::VectorPaintFill::from(crate::widget_paint::rectangle_fill(rect, css.background, flatten).map_err(render_failure)?);
            fill.paint = VectorPaint::Solid(color);
            paints.push(VectorClippedPaintFill { fill, clip: Some(clip) });
        }
    }
    ctx.paint_vector_paints(&paints).map_err(render_failure)
}

fn render_failure<E>(_: E) -> ToolkitError { spin_err(ErrorKind::Render, "spin button panel render failed") }
fn spin_pixel(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(|_| spin_err(ErrorKind::Overflow, "spin button arithmetic overflow")) }

fn box_insets(css: &crate::css::CssComputedStyle) -> [i64; 4] {
    let b = i64::from(css.border_width);
    [
        i64::from(css.margin.left) + b + i64::from(css.padding.left),
        i64::from(css.margin.top) + b + i64::from(css.padding.top),
        i64::from(css.margin.right) + b + i64::from(css.padding.right),
        i64::from(css.margin.bottom) + b + i64::from(css.padding.bottom),
    ]
}

fn uniform_padding(w: u32) -> crate::widget_paint::WidgetPaintPadding {
    crate::widget_paint::WidgetPaintPadding { left: w, top: w, right: w, bottom: w }
}

fn inset(r: GdkRectangle, s: crate::widget_paint::WidgetPaintPadding) -> GdkRectangle {
    let c = |v: i64| i32::try_from(v).unwrap_or(i32::MAX);
    GdkRectangle {
        x: c(i64::from(r.x) + i64::from(s.left)),
        y: c(i64::from(r.y) + i64::from(s.top)),
        width: c((i64::from(r.width) - i64::from(s.left) - i64::from(s.right)).max(0)),
        height: c((i64::from(r.height) - i64::from(s.top) - i64::from(s.bottom)).max(0)),
    }
}

fn pixel_rect(r: GdkRectangle) -> Option<PixelRect> {
    PixelRect::new(r.x.into(), r.y.into(), u32::try_from(r.width).ok().filter(|w| *w > 0)?, u32::try_from(r.height).ok().filter(|h| *h > 0)?).ok()
}

fn validate_configuration(climb_rate: f64, digits: u32) -> Result<(), ToolkitError> {
    if !climb_rate.is_finite() { return Err(spin_err(ErrorKind::InvalidArgument, "non-finite spin button value")); }
    if digits > MAX_SPIN_BUTTON_DIGITS { return Err(spin_err(ErrorKind::InvalidArgument, "too many spin button digits")); }
    Ok(())
}

fn zero_adjustment() -> Result<Adjustment, ToolkitError> { Ok(Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0)?) }
fn finite(v: f64) -> Result<f64, ToolkitError> { if v.is_finite() { Ok(v) } else { Err(spin_err(ErrorKind::Overflow, "spin button arithmetic overflow")) } }
fn nearest_higher_tie(v: f64) -> f64 { if v - v.floor() < v.ceil() - v { v.floor() } else { v.ceil() } }

fn format_value(value: f64, digits: u32, locale: &SpinButtonNumericLocale) -> String {
    let mut text = crate::color::ascii_fixed_to_string(value, digits as usize, locale.decimal_point());
    if text.starts_with('-') && text.len() < SPIN_BUTTON_NEGATIVE_ZERO_CAPACITY
        && text == crate::color::ascii_fixed_to_string(-0.0, digits as usize, locale.decimal_point())
    { text.remove(0); }
    text
}

struct SpinEditableClass { parent: Rc<dyn EditableClass>, spin: WeakSpinButton }

impl EditableClass for SpinEditableClass {
    fn insert_text(&self, model: &EditableModel, pos: usize, text: &str) -> Result<usize, ToolkitError> {
        if let Some(s) = self.spin.upgrade().filter(SpinButton::numeric) {
            let ex = model.text();
            let pos = pos.min(ex.chars().count());
            if !valid_numeric_insert(&ex, text, pos, s.digits(), &s.numeric_locale()) { return Ok(pos); }
        }
        self.parent.insert_text(model, pos, text)
    }
    fn delete_text(&self, m: &EditableModel, s: usize, e: Option<usize>) -> Result<(), ToolkitError> { self.parent.delete_text(m, s, e) }
    fn set_position(&self, m: &EditableModel, p: Option<usize>) { self.parent.set_position(m, p) }
    fn set_selection_bounds(&self, m: &EditableModel, s: usize, e: Option<usize>) { self.parent.set_selection_bounds(m, s, e) }
    fn set_selection_bounds_signed(&self, m: &EditableModel, s: i32, e: i32) { self.parent.set_selection_bounds_signed(m, s, e) }
    fn set_editable(&self, m: &EditableModel, e: bool) { self.parent.set_editable(m, e) }
}

fn valid_numeric_insert(existing: &str, inserted: &str, pos: usize, digits: u32, loc: &SpinButtonNumericLocale) -> bool {
    let len = existing.chars().count();
    let prefix = &existing.as_bytes()[..len];
    let mut sign = prefix.iter().any(|b| *b == loc.negative || *b == loc.positive);
    if sign && pos == 0 { return false; }
    let mut dot = prefix.iter().position(|b| *b == loc.decimal);
    if let Some(d) = dot {
        if pos > d && i64::from(digits) - len as i64 + d as i64 - inserted.len() as i64 + 1 < 0 { return false; }
    }
    for (i, b) in inserted.bytes().enumerate() {
        if b == loc.negative || b == loc.positive {
            if sign || pos != 0 || i != 0 { return false; }
            sign = true;
        } else if b == loc.decimal {
            if digits == 0 || dot.is_some() || inserted.len() - 1 - i + len - pos > digits as usize { return false; }
            dot = Some(pos + i);
        } else if !b.is_ascii_digit() { return false; }
    }
    true
}

fn unicode_decimal_digit(ch: char) -> Option<u32> {
    let sc = u32::from(ch);
    let i = SPIN_UNICODE_DECIMAL_ZEROES.partition_point(|z| *z <= sc).checked_sub(1)?;
    let d = sc - SPIN_UNICODE_DECIMAL_ZEROES[i];
    (d < SPIN_DECIMAL_RADIX).then_some(d)
}

fn parse_input(text: &str, locale: &SpinButtonNumericLocale) -> Result<(f64, bool), ToolkitError> {
    let mut conv = crate::color::ascii_double_prefix(text).unwrap_or((0.0, 0));
    let sep = locale.decimal_point();
    if sep != "." {
        if let Some(pos) = text.find(sep) {
            let norm = format!("{}.{}", &text[..pos], &text[pos + sep.len()..]);
            if let Some((v, c)) = crate::color::ascii_double_prefix(&norm) {
                let end = if c > pos { c + sep.len() - 1 } else { c };
                if end >= conv.1 { conv = (v, end); }
            }
        }
    }
    if conv.1 == text.len() { return Ok((conv.0, true)); }
    let (mut int, mut neg) = (0_i64, false);
    for (i, ch) in text.chars().enumerate() {
        if i == 0 && ch == '-' { neg = true; continue; }
        let Some(d) = unicode_decimal_digit(ch) else { return Ok((conv.0, false)); };
        int = int.checked_mul(i64::from(SPIN_DECIMAL_RADIX)).and_then(|v| v.checked_add(i64::from(d)))
            .ok_or(spin_err(ErrorKind::Overflow, "spin button arithmetic overflow"))?;
    }
    Ok(((if neg { -int } else { int }) as f64, true))
}
