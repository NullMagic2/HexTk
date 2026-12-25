//! Event controllers (key, motion, scroll, pad, custom), coordinate mapping, and policy crossings.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_device::{GdkDevice, GdkDeviceWindow, GdkInputSource};
use crate::gdk_event::{
    GdkCrossingMode, GdkEvent, GdkEventMask, GdkEventPayload, GdkEventPoint, GdkEventType,
    GdkEventWindow, GdkNotifyType, GdkPointerEvent, GdkScrollDirection,
};
use crate::gdk_window::{GdkWindow, GdkWindowParent, WeakGdkWindow};
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::widget::{WeakWidgetState, WidgetError, WidgetState};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

pub(crate) const SCROLL_HISTORY_MILLISECONDS: u32 = 150;
pub(crate) const DEFAULT_NATIVE_CROSSING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
pub type ControllerError = crate::error::ToolkitError;

fn ctrl_err(kind: ErrorKind, msg: &'static str) -> ControllerError {
    ToolkitError::new(ErrorDomain::Input, kind, msg)
}
fn invalid_event() -> ControllerError { ctrl_err(ErrorKind::InvalidArgument, "controller: invalid event") }
fn missing_coords() -> ControllerError { ctrl_err(ErrorKind::NotFound, "controller: missing coordinates") }
fn expired() -> ControllerError { ctrl_err(ErrorKind::InvalidArgument, "controller: expired") }
fn unsupported_coords() -> ControllerError { ctrl_err(ErrorKind::Unsupported, "controller: unsupported coordinates") }
fn stale_op() -> ControllerError { ctrl_err(ErrorKind::Stale, "controller: stale operation") }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PropagationPhase { #[default] None, Capture, Bubble, Target }

#[derive(Clone)]
pub enum ControllerProperty { Phase(PropagationPhase), Widget(Option<WidgetState>) }

pub trait EventControllerClass {
    fn set_runtime_timing(&self, _controller: &EventController, _service: crate::context::WeakRuntimeTimingService) -> Result<(), ControllerError> { Ok(()) }
    fn filter_event(&self, _controller: &EventController, _event: &GdkEvent) -> bool { false }
    fn handle_event(&self, _controller: &EventController, _event: &GdkEvent) -> Result<bool, ControllerError> { Ok(false) }
    fn reset(&self, _controller: &EventController) -> Result<(), ControllerError> { Ok(()) }
    fn widget_destroyed(&self, _controller: &EventController) {}
    fn as_any(&self) -> Option<&dyn std::any::Any> { None }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ClassHandlerSlot { BeforeChainUp, AfterChainUp, KeysAfterChainUp }

impl ClassHandlerSlot {
    fn for_event(self, event: &GdkEvent) -> Option<Self> {
        let key = matches!(event.get_event_type(), GdkEventType::KeyPress | GdkEventType::KeyRelease);
        match self {
            Self::KeysAfterChainUp if key => Some(Self::AfterChainUp),
            Self::KeysAfterChainUp => None,
            slot => Some(slot),
        }
    }
}

#[doc(hidden)]
pub struct ControllerInner {
    widget: WeakWidgetState,
    attached: Cell<bool>,
    phase: Cell<PropagationPhase>,
    class_slot: Cell<Option<ClassHandlerSlot>>,
    event_mask: Cell<GdkEventMask>,
    class: Rc<dyn EventControllerClass>,
    changed: Signal<PropagationPhase>,
}

#[derive(Clone)]
pub struct EventController(Rc<ControllerInner>);
crate::impl_rc_handle!(EventController => ControllerInner);
pub type WeakEventController = crate::handle::WeakHandle<EventController>;

impl EventController {
    pub(crate) fn bind_runtime_timing(&self, service: crate::context::WeakRuntimeTimingService) -> Result<(), ControllerError> {
        self.0.class.set_runtime_timing(self, service)
    }

    pub fn with_class(widget: &WidgetState, class: Rc<dyn EventControllerClass>) -> Result<Self, ControllerError> {
        Self::with_class_mask(widget, class, GdkEventMask::default())
    }

    pub(crate) fn with_class_mask(widget: &WidgetState, class: Rc<dyn EventControllerClass>, mask: GdkEventMask) -> Result<Self, ControllerError> {
        widget.ensure_live()?;
        let controller = Self(Rc::new(ControllerInner {
            widget: widget.downgrade(), attached: Cell::new(true), phase: Cell::new(PropagationPhase::Bubble),
            class_slot: Cell::new(None), event_mask: Cell::new(mask), class, changed: Signal::new(),
        }));
        widget.attach_event_controller(controller.clone())?;
        Ok(controller)
    }

    pub fn detach(&self) -> Result<bool, ControllerError> {
        let detached = self.get_widget().is_some_and(|w| w.detach_event_controller(self));
        if detached { self.0.attached.set(false); self.reset()?; }
        Ok(detached)
    }

    pub fn downgrade(&self) -> WeakEventController { crate::handle::RcHandle::downgrade(self) }
    pub(crate) fn widget_destroyed(&self) { self.0.attached.set(false); self.0.class.widget_destroyed(self); }
    pub(crate) fn class_any(&self) -> Option<&dyn std::any::Any> { self.0.class.as_any() }
    pub fn same_controller(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn get_widget(&self) -> Option<WidgetState> { self.0.attached.get().then(|| self.0.widget.upgrade()).flatten() }
    pub fn event_mask(&self) -> GdkEventMask { self.0.event_mask.get() }
    pub(crate) fn set_event_mask(&self, mask: GdkEventMask) { self.0.event_mask.set(mask); }
    pub(crate) fn run_as_class_handler(&self, slot: ClassHandlerSlot) { self.0.class_slot.set(Some(slot)); }
    fn class_slot_for(&self, event: &GdkEvent) -> Option<ClassHandlerSlot> { self.0.class_slot.get()?.for_event(event) }
    pub(crate) fn get_propagation_phase(&self) -> PropagationPhase { self.0.phase.get() }

    pub fn set_propagation_phase(&self, phase: PropagationPhase) -> Result<(), ControllerError> {
        if self.0.phase.replace(phase) == phase { return Ok(()); }
        if phase == PropagationPhase::None { self.0.class.reset(self)?; }
        self.0.changed.emit(&phase);
        Ok(())
    }

    pub fn get_property(&self, name: &str) -> Result<ControllerProperty, ControllerError> {
        match name {
            "propagation-phase" => Ok(ControllerProperty::Phase(self.get_propagation_phase())),
            "widget" => Ok(ControllerProperty::Widget(self.get_widget())),
            _ => Err(ctrl_err(ErrorKind::InvalidProperty, "controller: wrong property")),
        }
    }

    pub fn set_property(&self, name: &str, value: ControllerProperty) -> Result<(), ControllerError> {
        match (name, value) {
            ("propagation-phase", ControllerProperty::Phase(p)) => self.set_propagation_phase(p),
            _ => Err(ctrl_err(ErrorKind::InvalidProperty, "controller: wrong property")),
        }
    }

    crate::signal_methods! { pub connect connect_phase_changed(&PropagationPhase) => [0.changed]; }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.0.changed.disconnect(id) }

    pub fn handle_event(&self, event: &GdkEvent) -> Result<bool, ControllerError> {
        self.get_widget().ok_or_else(expired)?.ensure_live()?;
        if self.0.class.filter_event(self, event) { return Ok(false); }
        self.0.class.handle_event(self, event)
    }

    pub fn reset(&self) -> Result<(), ControllerError> { self.0.class.reset(self) }

    pub fn event_point(&self, event: &GdkEvent) -> Result<GdkEventPoint, ControllerError> {
        let w = self.get_widget().ok_or_else(expired)?;
        w.event_coordinates()?.ok_or_else(missing_coords)?.point(event, &w)
    }
}

fn controller_widget_shadowed(widget: &WidgetState, event: &GdkEvent, class_handler: bool) -> Result<bool, WidgetError> {
    if event.send_event() && matches!(event.payload(), GdkEventPayload::Crossing { mode, .. }
        if *mode == GdkCrossingMode::GtkGrab as u32 || *mode == GdkCrossingMode::GtkUngrab as u32 || *mode == GdkCrossingMode::StateChanged as u32)
    {
        widget.ensure_ancestry_live()?;
        return Ok(false);
    }
    if class_handler {
        widget.ensure_ancestry_live()?;
        if !widget.is_effectively_sensitive() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: insensitive"));
        }
    } else {
        widget.ensure_interactive()?;
    }
    widget.event_is_shadowed(event.get_device().as_ref())
}

pub(crate) fn dispatch_widget(widget: &WidgetState, event: &GdkEvent, phase: PropagationPhase) -> bool {
    match phase {
        PropagationPhase::None => false,
        PropagationPhase::Bubble => {
            run_controllers(widget, event, phase, Some(ClassHandlerSlot::BeforeChainUp))
                || run_controllers(widget, event, phase, None)
                || run_controllers(widget, event, phase, Some(ClassHandlerSlot::AfterChainUp))
        }
        _ => run_controllers(widget, event, phase, None),
    }
}

fn run_controllers(widget: &WidgetState, event: &GdkEvent, phase: PropagationPhase, slot: Option<ClassHandlerSlot>) -> bool {
    let mut handled = false;
    for controller in widget.event_controllers() {
        if widget.is_destroyed() || controller_widget_shadowed(widget, event, slot.is_some()).unwrap_or(true) { break; }
        let own = if controller.get_propagation_phase() == PropagationPhase::Bubble { controller.class_slot_for(event) } else { None };
        if controller.get_propagation_phase() != phase || own != slot
            || !widget.event_controllers().iter().any(|c| c.same_controller(&controller)) {
            continue;
        }
        if let Ok(true) = controller.handle_event(event) { handled = true; }
    }
    handled
}

#[derive(Clone, Copy, Debug)]
pub struct ControllerKeyEvent { pub keyval: u32, pub keycode: u16, pub state: u32 }

pub trait ControllerInputMethod {
    fn filter_keypress(&self, event: &GdkEvent) -> bool;
    fn filter_keypress_result(&self, event: &GdkEvent) -> Result<bool, ControllerError> { Ok(self.filter_keypress(event)) }
    fn reset(&self) -> Result<(), ControllerError> { Ok(()) }
    fn as_im_context(&self) -> Option<crate::im_context::ImContext> { None }
}

struct KeyInner {
    modifiers: Cell<u32>,
    current: RefCell<Vec<GdkEvent>>,
    pressed: RefCell<Vec<u32>>,
    input_method: RefCell<Option<Rc<dyn ControllerInputMethod>>>,
    focus_in: Signal<()>,
    focus_out: Signal<()>,
    im_update: Signal<()>,
    key_pressed: Signal<ControllerKeyEvent, bool>,
    key_released: Signal<ControllerKeyEvent>,
    modifiers_changed: Signal<u32, bool>,
}

struct CurrentKeyEvent<'a>(&'a RefCell<Vec<GdkEvent>>);
impl Drop for CurrentKeyEvent<'_> {
    fn drop(&mut self) { self.0.borrow_mut().pop(); }
}

impl EventControllerClass for KeyInner {
    fn handle_event(&self, _controller: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        if let GdkEventPayload::Focus { in_ } = event.payload() {
            if *in_ { self.focus_in.emit(&()); } else { self.focus_out.emit(&()); }
            return Ok(false);
        }
        let et = event.get_event_type();
        let key = match event.payload() {
            GdkEventPayload::Key { keyval, hardware_keycode, state, .. }
                if matches!(et, GdkEventType::KeyPress | GdkEventType::KeyRelease) =>
                ControllerKeyEvent { keyval: *keyval, keycode: *hardware_keycode, state: *state },
            _ => return Ok(false),
        };
        if let Some(method) = self.input_method.borrow().clone() {
            if method.filter_keypress_result(event)? { self.im_update.emit(&()); return Ok(true); }
        }
        self.current.borrow_mut().push(event.copy());
        let _current = CurrentKeyEvent(&self.current);
        if self.modifiers.replace(key.state) != key.state { self.modifiers_changed.emit_all(&key.state); }
        if et == GdkEventType::KeyPress {
            let handled = self.key_pressed.emit_handled(&key).is_some();
            let mut pressed = self.pressed.borrow_mut();
            if handled && !pressed.contains(&key.keyval) { pressed.push(key.keyval); }
            Ok(handled)
        } else {
            self.key_released.emit(&key);
            let mut pressed = self.pressed.borrow_mut();
            let handled = pressed.iter().position(|&v| v == key.keyval);
            if let Some(i) = handled { pressed.remove(i); }
            Ok(handled.is_some() && key.keyval != 0)
        }
    }
}

#[derive(Clone)]
pub struct EventControllerKey { controller: EventController, inner: Rc<KeyInner> }

impl EventControllerKey {
    pub fn new(widget: &WidgetState) -> Result<Self, ControllerError> {
        let inner = Rc::new(KeyInner {
            modifiers: Cell::new(0), current: RefCell::new(Vec::new()), pressed: RefCell::new(Vec::new()),
            input_method: RefCell::new(None), focus_in: Signal::new(), focus_out: Signal::new(),
            im_update: Signal::new(), key_pressed: Signal::new(), key_released: Signal::new(), modifiers_changed: Signal::new(),
        });
        let controller = EventController::with_class(widget, inner.clone())?;
        Ok(Self { controller, inner })
    }

    pub fn controller(&self) -> EventController { self.controller.clone() }
    pub fn get_group(&self) -> u32 {
        match self.inner.current.borrow().last().map(GdkEvent::payload) {
            Some(GdkEventPayload::Key { group, .. }) => u32::from(*group),
            _ => 0,
        }
    }
    pub fn get_im_context(&self) -> Option<Rc<dyn ControllerInputMethod>> { self.inner.input_method.borrow().clone() }
    pub fn set_im_context(&self, method: Option<Rc<dyn ControllerInputMethod>>) -> Result<(), ControllerError> {
        if let Some(prev) = self.get_im_context() { prev.reset()?; }
        drop(self.inner.input_method.replace(method));
        Ok(())
    }
    pub fn set_im_context_object(&self, context: Option<&crate::im_context::ImContext>) -> Result<(), ControllerError> {
        self.set_im_context(context.map(|c| Rc::new(c.clone()) as Rc<dyn ControllerInputMethod>))
    }
    pub fn get_im_context_object(&self) -> Option<crate::im_context::ImContext> { self.get_im_context()?.as_im_context() }

    pub fn forward(&self, widget: &WidgetState) -> Result<bool, ControllerError> {
        let event = self.inner.current.borrow().last().map(GdkEvent::copy)
            .ok_or_else(|| ctrl_err(ErrorKind::NotFound, "controller: missing current event"))?;
        widget.ensure_live()?;
        if !widget.get_realized() {
            widget.realize().map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::Native, format!("controller: widget native: {e:?}")))?;
        }
        if dispatch_widget(widget, &event, PropagationPhase::Capture) { return Ok(true); }
        widget.ensure_live()?;
        Ok(widget.emit_event(&event, true))
    }

    pub fn connect_focus_in(&self, cb: impl Fn(&()) + 'static) -> HandlerId { self.inner.focus_in.connect(cb) }
    pub fn connect_focus_out(&self, cb: impl Fn(&()) + 'static) -> HandlerId { self.inner.focus_out.connect(cb) }
    pub fn connect_im_update(&self, cb: impl Fn(&()) + 'static) -> HandlerId { self.inner.im_update.connect(cb) }

    crate::signal_methods! {
        pub connect_ret connect_key_pressed(&ControllerKeyEvent, bool) => [inner.key_pressed];
        pub connect connect_key_released(&ControllerKeyEvent) => [inner.key_released];
        pub connect_ret connect_modifiers(&u32, bool) => [inner.modifiers_changed];
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.inner.focus_in.disconnect(id) || self.inner.focus_out.disconnect(id) || self.inner.im_update.disconnect(id)
            || self.inner.key_pressed.disconnect(id) || self.inner.key_released.disconnect(id) || self.inner.modifiers_changed.disconnect(id)
    }
}

const SHORTCUT_MODIFIER_MASK: u32 = crate::accelerator::ACCEL_SHIFT | crate::accelerator::ACCEL_CONTROL
    | crate::accelerator::ACCEL_ALT | crate::accelerator::ACCEL_SUPER | crate::accelerator::ACCEL_HYPER | crate::accelerator::ACCEL_META;

fn normalize_shortcut_keyval(k: u32) -> u32 {
    if (b'A' as u32..=b'Z' as u32).contains(&k) { k + 32 } else { k }
}

#[derive(Clone)]
pub struct ShortcutInterceptor { controller: EventController, handler: HandlerId }

impl ShortcutInterceptor {
    pub fn handler_id(&self) -> HandlerId { self.handler }
    pub fn detach(&self) -> Result<bool, ControllerError> { self.controller.detach() }
}

impl WidgetState {
    pub fn intercept_key_press(&self, callback: impl Fn(u32, u32) -> bool + 'static) -> Result<ShortcutInterceptor, ControllerError> {
        let key = EventControllerKey::new(self)?;
        let controller = key.controller();
        controller.set_propagation_phase(PropagationPhase::Capture)?;
        let handler = key.connect_key_pressed(move |e| callback(e.keyval, e.state));
        Ok(ShortcutInterceptor { controller, handler })
    }

    pub fn intercept_shortcut(&self, modifiers: u32, keyval: u32, callback: impl Fn() -> bool + 'static) -> Result<ShortcutInterceptor, ControllerError> {
        let (want_mods, want_key) = (modifiers & SHORTCUT_MODIFIER_MASK, normalize_shortcut_keyval(keyval));
        self.intercept_key_press(move |k, s| (s & SHORTCUT_MODIFIER_MASK) == want_mods && normalize_shortcut_keyval(k) == want_key && callback())
    }
}

struct MotionInner { enter: Signal<GdkEventPoint>, motion: Signal<GdkEventPoint>, leave: Signal<()> }

impl EventControllerClass for MotionInner {
    fn handle_event(&self, controller: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        let pt = || match controller.event_point(event) {
            Err(ref e) if e.has_tag("controller: missing coordinates") => event.get_coords().ok_or_else(invalid_event),
            other => other,
        };
        match event.get_event_type() {
            GdkEventType::EnterNotify => self.enter.emit(&pt()?),
            GdkEventType::LeaveNotify => self.leave.emit(&()),
            GdkEventType::MotionNotify => self.motion.emit(&pt()?),
            _ => {}
        }
        Ok(false)
    }
}

#[derive(Clone)]
pub struct EventControllerMotion { controller: EventController, inner: Rc<MotionInner> }

impl EventControllerMotion {
    pub fn new(widget: &WidgetState) -> Result<Self, ControllerError> {
        let inner = Rc::new(MotionInner { enter: Signal::new(), motion: Signal::new(), leave: Signal::new() });
        let controller = EventController::with_class(widget, inner.clone())?;
        Ok(Self { controller, inner })
    }
    pub fn controller(&self) -> EventController { self.controller.clone() }
    crate::signal_methods! {
        pub connect connect_enter(&GdkEventPoint) => [inner.enter];
        pub connect connect_motion(&GdkEventPoint) => [inner.motion];
    }
    pub fn connect_leave(&self, cb: impl Fn(&()) + 'static) -> HandlerId { self.inner.leave.connect(cb) }
    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.inner.enter.disconnect(id) || self.inner.motion.disconnect(id) || self.inner.leave.disconnect(id)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ControllerScrollFlags(u8);

impl ControllerScrollFlags {
    pub const NONE: Self = Self(0);
    pub const VERTICAL: Self = Self(1);
    pub const HORIZONTAL: Self = Self(2);
    pub const DISCRETE: Self = Self(4);
    pub const KINETIC: Self = Self(8);
    pub const BOTH_AXES: Self = Self(3);
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
}

#[derive(Default)]
struct ScrollState { active: bool, remainder: GdkEventPoint, history: VecDeque<(u32, GdkEventPoint)> }

impl ScrollState {
    fn take_velocity(&mut self) -> GdkEventPoint {
        let elapsed = self.history.front().zip(self.history.back()).map_or(0, |(a, b)| b.0.wrapping_sub(a.0));
        let (x, y) = self.history.drain(..).fold((0.0, 0.0), |(x, y), (_, p)| (x + p.x, y + p.y));
        if elapsed == 0 { return GdkEventPoint::default(); }
        let scale = 1000.0 / f64::from(elapsed);
        GdkEventPoint { x: x * scale, y: y * scale }
    }
}

struct ScrollInner {
    flags: Cell<ControllerScrollFlags>,
    state: RefCell<ScrollState>,
    scroll: Signal<GdkEventPoint>,
    begin: Signal<()>,
    end: Signal<()>,
    decelerate: Signal<GdkEventPoint>,
    changed: Signal<ControllerScrollFlags>,
}

impl EventControllerClass for ScrollInner {
    fn handle_event(&self, _controller: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        let GdkEventPayload::Scroll { direction, delta, is_stop, .. } = event.payload() else { return Ok(false); };
        let flags = self.flags.get();
        if !flags.contains(ControllerScrollFlags::VERTICAL) && !flags.contains(ControllerScrollFlags::HORIZONTAL) {
            return Ok(false);
        }
        let smooth = *direction == GdkScrollDirection::Smooth;
        let mut point = match direction {
            GdkScrollDirection::Up => GdkEventPoint { x: 0.0, y: -1.0 },
            GdkScrollDirection::Down => GdkEventPoint { x: 0.0, y: 1.0 },
            GdkScrollDirection::Left => GdkEventPoint { x: -1.0, y: 0.0 },
            GdkScrollDirection::Right => GdkEventPoint { x: 1.0, y: 0.0 },
            GdkScrollDirection::Smooth => *delta,
        };
        if !point.x.is_finite() || !point.y.is_finite() { return Err(invalid_event()); }
        let start = smooth && !self.state.borrow().active && event.get_source_device().is_some_and(|d| matches!(d.get_source(), GdkInputSource::Touchpad | GdkInputSource::Trackpoint));
        if start {
            self.begin.emit(&());
            let mut s = self.state.borrow_mut();
            s.active = true; s.history.clear();
        }
        if !flags.contains(ControllerScrollFlags::VERTICAL) { point.y = 0.0; }
        if !flags.contains(ControllerScrollFlags::HORIZONTAL) { point.x = 0.0; }
        if smooth && flags.contains(ControllerScrollFlags::DISCRETE) {
            let mut s = self.state.borrow_mut();
            s.remainder.x += point.x; s.remainder.y += point.y;
            point = GdkEventPoint { x: s.remainder.x.trunc(), y: s.remainder.y.trunc() };
            s.remainder.x -= point.x; s.remainder.y -= point.y;
        }
        if point.x != 0.0 || point.y != 0.0 { self.scroll.emit(&point); }
        if smooth && flags.contains(ControllerScrollFlags::KINETIC) {
            let time = event.get_time();
            let mut s = self.state.borrow_mut();
            while s.history.front().is_some_and(|(old, _)| time.wrapping_sub(*old) > SCROLL_HISTORY_MILLISECONDS) {
                s.history.pop_front();
            }
            s.history.push_back((time, point));
        }
        if self.state.borrow().active && *is_stop {
            self.end.emit(&());
            let velocity = { let mut s = self.state.borrow_mut(); s.active = false; s.take_velocity() };
            if flags.contains(ControllerScrollFlags::KINETIC) { self.decelerate.emit(&velocity); }
        }
        Ok(true)
    }

    fn reset(&self, _controller: &EventController) -> Result<(), ControllerError> {
        *self.state.borrow_mut() = ScrollState::default();
        Ok(())
    }
}

#[derive(Clone)]
pub struct EventControllerScroll { controller: EventController, inner: Rc<ScrollInner> }

impl EventControllerScroll {
    pub fn new(widget: &WidgetState, flags: ControllerScrollFlags) -> Result<Self, ControllerError> {
        let inner = Rc::new(ScrollInner {
            flags: Cell::new(flags), state: RefCell::new(ScrollState::default()),
            scroll: Signal::new(), begin: Signal::new(), end: Signal::new(), decelerate: Signal::new(), changed: Signal::new(),
        });
        let controller = EventController::with_class_mask(widget, inner.clone(), GdkEventMask::SCROLL.union(GdkEventMask::SMOOTH_SCROLL))?;
        Ok(Self { controller, inner })
    }
    pub fn controller(&self) -> EventController { self.controller.clone() }
    pub fn get_flags(&self) -> ControllerScrollFlags { self.inner.flags.get() }
    pub fn set_flags(&self, flags: ControllerScrollFlags) {
        if self.inner.flags.replace(flags) != flags { self.inner.changed.emit(&flags); }
    }
    pub fn connect_scroll(&self, cb: impl Fn(&GdkEventPoint) + 'static) -> HandlerId { self.inner.scroll.connect(cb) }
    pub fn connect_scroll_begin(&self, cb: impl Fn(&()) + 'static) -> HandlerId { self.inner.begin.connect(cb) }
    pub fn connect_scroll_end(&self, cb: impl Fn(&()) + 'static) -> HandlerId { self.inner.end.connect(cb) }
    crate::signal_methods! {
        pub connect connect_decelerate(&GdkEventPoint) => [inner.decelerate];
        pub connect connect_flags_changed(&ControllerScrollFlags) => [inner.changed];
    }
    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.inner.scroll.disconnect(id) || self.inner.begin.disconnect(id) || self.inner.end.disconnect(id)
            || self.inner.decelerate.disconnect(id) || self.inner.changed.disconnect(id)
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PadActionType { Button, Ring, Strip }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PadActionEntry {
    pub action_type: PadActionType,
    pub index: i32,
    pub mode: i32,
    pub label: String,
    pub action_name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PadControllerProperty { ActionGroup, Pad }

struct PadControllerState {
    group: crate::action::WidgetActionGroup,
    pad: Option<GdkDevice>,
    entries: RefCell<Vec<PadActionEntry>>,
}

impl PadControllerState {
    fn find(&self, action_type: PadActionType, index: i32, mode: i32) -> Option<PadActionEntry> {
        self.entries.borrow().iter().find(|e| e.action_type == action_type && (e.index < 0 || e.index == index) && (e.mode < 0 || e.mode == mode)).cloned()
    }
}

struct PadControllerClass(Rc<PadControllerState>);

impl EventControllerClass for PadControllerClass {
    fn handle_event(&self, _controller: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        let device = event.get_source_device();
        if device.as_ref().is_some_and(GdkDevice::is_retired) || self.0.pad.as_ref().is_some_and(|p| device.as_ref() != Some(p)) {
            return Ok(false);
        }
        let (kind, index, mode, value) = match (event.get_event_type(), event.payload()) {
            (GdkEventType::PadButtonPress, GdkEventPayload::PadButton { button, mode, .. }) => (PadActionType::Button, *button, *mode, None),
            (GdkEventType::PadRing, GdkEventPayload::PadAxis { index, mode, value, .. }) => (PadActionType::Ring, *index, *mode, Some(*value)),
            (GdkEventType::PadStrip, GdkEventPayload::PadAxis { index, mode, value, .. }) => (PadActionType::Strip, *index, *mode, Some(*value)),
            _ => return Ok(false),
        };
        if value.is_some_and(|v| !v.is_finite()) { return Err(invalid_event()); }
        let (mode, index) = (i32::try_from(mode).map_err(|_| invalid_event())?, i32::try_from(index).map_err(|_| invalid_event())?);
        let Some(entry) = self.0.find(kind, index, mode) else { return Ok(false); };
        let _ = self.0.group.activate(&entry.action_name, value.as_ref().map(|v| v as &dyn std::any::Any));
        Ok(true)
    }
}

#[derive(Clone)]
pub struct PadController { controller: EventController, state: Rc<PadControllerState> }

impl PadController {
    pub fn new(window: &crate::window::Window, group: crate::action::WidgetActionGroup, pad: Option<GdkDevice>) -> Result<Self, ControllerError> {
        if pad.as_ref().is_some_and(|p| p.is_retired() || p.get_source() != GdkInputSource::TabletPad) {
            return Err(invalid_event());
        }
        let state = Rc::new(PadControllerState { group, pad, entries: RefCell::new(Vec::new()) });
        let controller = EventController::with_class(&window.widget(), Rc::new(PadControllerClass(state.clone())))?;
        controller.set_propagation_phase(PropagationPhase::Capture)?;
        Ok(Self { controller, state })
    }
    pub fn controller(&self) -> EventController { self.controller.clone() }
    pub fn set_action(&self, action_type: PadActionType, index: i32, mode: i32, label: &str, action_name: &str) -> Result<(), ControllerError> {
        self.set_action_entries(&[PadActionEntry { action_type, index, mode, label: label.to_owned(), action_name: action_name.to_owned() }])
    }
    pub fn set_action_entries(&self, entries: &[PadActionEntry]) -> Result<(), ControllerError> {
        if entries.iter().any(|e| e.label.contains('\0') || e.action_name.is_empty() || e.action_name.contains('\0')) {
            return Err(invalid_event());
        }
        let mut cur = self.state.entries.borrow_mut();
        for e in entries {
            let idx = cur.partition_point(|old| (old.mode, old.index) > (e.mode, e.index));
            cur.insert(idx, e.clone());
        }
        Ok(())
    }
    pub fn action_for(&self, action_type: PadActionType, index: u32, mode: u32) -> Option<PadActionEntry> {
        self.state.find(action_type, i32::try_from(index).ok()?, i32::try_from(mode).ok()?)
    }
}

#[derive(Clone)]
struct CoordinateWindow {
    admission: OwnerId,
    window: GdkDeviceWindow,
    widget: WeakWidgetState,
    parent: Option<GdkDeviceWindow>,
    offset: GdkEventPoint,
    offset_scale: Option<crate::scaling::ScaleFactor>,
    tracks_native_geometry: bool,
    native: Option<WeakGdkWindow>,
    owner_native: Option<WeakGdkWindow>,
}

#[derive(Clone, Default)]
pub struct EventCoordinates(Rc<RefCell<Vec<CoordinateWindow>>>, Option<crate::context::WeakMainContext>);

#[derive(Clone)]
pub struct WeakEventCoordinates(Weak<RefCell<Vec<CoordinateWindow>>>, Option<crate::context::WeakMainContext>);

impl WeakEventCoordinates {
    pub(crate) fn upgrade(&self) -> Option<EventCoordinates> {
        self.0.upgrade().map(|w| EventCoordinates(w, self.1.clone()))
    }
}

fn device_window(display: &crate::gdk_desktop::GdkDisplay, id: u32) -> Result<GdkDeviceWindow, ControllerError> {
    GdkDeviceWindow::new(display, u64::from(id)).map_err(|_| invalid_event())
}
fn native_device_window(window: &GdkWindow) -> Result<GdkDeviceWindow, ControllerError> {
    device_window(&window.get_display(), window.native_window().id())
}
fn native_owner(native: &GdkWindow) -> Option<WidgetState> {
    let (mut cur, mut visited) = (native.clone(), Vec::new());
    loop {
        if let Some(owner) = cur.get_user_data().and_then(|d| d.downcast::<WeakWidgetState>().ok()).and_then(|o| o.upgrade()) {
            return Some(owner);
        }
        visited.push(cur.native_window().id());
        cur = cur.logical_parent_window()?;
        if visited.contains(&cur.native_window().id()) { return None; }
    }
}
fn owner_native_window(widget: &WidgetState) -> Result<Option<GdkWindow>, ControllerError> {
    widget.event_native_window().map_err(|_| invalid_event())
}

async fn native_root(start: &GdkWindow, scale: crate::scaling::ScaleFactor) -> Result<crate::x11::X11PeerWindow, ControllerError> {
    let (mut node, mut visited) = (start.clone(), Vec::new());
    loop {
        if node.get_scale_factor() != scale { return Err(unsupported_coords()); }
        let id = node.native_window().id();
        if visited.contains(&id) { return Err(invalid_event()); }
        visited.push(id);
        match node.get_parent().await? {
            Some(GdkWindowParent::Window(p)) => node = p,
            Some(GdkWindowParent::Root(s)) => return Ok(s.get_root_window()),
            Some(GdkWindowParent::Peer(_)) => return Err(unsupported_coords()),
            None => return Err(missing_coords()),
        }
    }
}

fn native_descendant_offset(native: &GdkWindow, owner: &GdkWindow) -> Option<GdkEventPoint> {
    let scale = owner.get_scale_factor();
    let (mut cur, mut offset, mut visited) = (native.clone(), GdkEventPoint::default(), Vec::new());
    while cur.native_window() != owner.native_window() {
        let id = cur.native_window().id();
        if visited.contains(&id) || cur.get_scale_factor() != scale { return None; }
        visited.push(id);
        let parent = cur.logical_parent_window()?;
        if parent.get_scale_factor() != scale { return None; }
        let (x, y) = cur.logical_position()?;
        offset.x += x; offset.y += y;
        cur = parent;
    }
    Some(offset)
}

impl EventCoordinates {
    pub fn new() -> Self { Self::default() }
    pub fn with_context(context: &crate::context::MainContext) -> Self { Self(Rc::new(RefCell::new(Vec::new())), Some(context.downgrade())) }
    pub fn downgrade(&self) -> WeakEventCoordinates { WeakEventCoordinates(Rc::downgrade(&self.0), self.1.clone()) }
    pub(crate) fn same_domain(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    fn find(&self, window: &GdkDeviceWindow) -> Option<CoordinateWindow> { self.0.borrow().iter().find(|b| &b.window == window).cloned() }

    pub fn register_window(&self, window: GdkDeviceWindow, widget: &WidgetState, parent: Option<GdkDeviceWindow>, offset: GdkEventPoint) -> Result<(), ControllerError> {
        widget.ensure_live()?;
        if !offset.x.is_finite() || !offset.y.is_finite() || window.display().is_closed()
            || parent.as_ref().is_some_and(|p| p == &window || p.display() != window.display())
            || widget.get_display().is_ok_and(|d| &d != window.display())
        { return Err(invalid_event()); }
        if self.find(&window).is_some() { return Err(ctrl_err(ErrorKind::AlreadyAttached, "controller: duplicate window")); }
        widget.bind_event_coordinates(self)?;
        let owner_native = owner_native_window(widget)?;
        let native = owner_native.as_ref().filter(|n| u64::from(n.native_window().id()) == window.native_id()).map(GdkWindow::downgrade);
        self.0.borrow_mut().push(CoordinateWindow {
            admission: OwnerId::new(), window, widget: widget.downgrade(), parent, offset,
            offset_scale: owner_native.as_ref().map(GdkWindow::get_scale_factor),
            tracks_native_geometry: false, native, owner_native: owner_native.as_ref().map(GdkWindow::downgrade),
        });
        Ok(())
    }

    fn set_native(&self, window: &GdkDeviceWindow, native: &GdkWindow) {
        if let Some(b) = self.0.borrow_mut().iter_mut().find(|b| &b.window == window) {
            b.native = Some(native.downgrade());
            b.tracks_native_geometry = true;
        }
    }

    pub async fn register_native_window(&self, native: &GdkWindow, widget: &WidgetState) -> Result<(), ControllerError> {
        let owner = owner_native_window(widget)?.ok_or_else(missing_coords)?;
        if native.get_display() != owner.get_display() || native.is_destroyed() { return Err(invalid_event()); }
        let scale = owner.get_scale_factor();
        let (mut cur, mut offset, mut visited, mut first_parent) = (native.clone(), GdkEventPoint::default(), Vec::new(), None);
        while cur.native_window() != owner.native_window() {
            let id = cur.native_window().id();
            if cur.get_scale_factor() != scale { return Err(unsupported_coords()); }
            if visited.contains(&id) { return Err(invalid_event()); }
            visited.push(id);
            let parent = cur.get_native_parent().await?.ok_or_else(missing_coords)?;
            if parent.get_scale_factor() != scale { return Err(unsupported_coords()); }
            let (x, y) = cur.coords_to_parent(offset.x, offset.y).await?;
            if first_parent.is_none() { first_parent = Some(native_device_window(&parent)?); }
            offset = GdkEventPoint { x, y };
            cur = parent;
        }
        let window = native_device_window(native)?;
        self.register_window(window.clone(), widget, first_parent, offset)?;
        self.set_native(&window, native);
        Ok(())
    }

    pub(crate) async fn register_owned_native_window(&self, native: &GdkWindow, widget: &WidgetState) -> Result<(), ControllerError> {
        let owner = owner_native_window(widget)?.ok_or_else(missing_coords)?;
        let scale = owner.get_scale_factor();
        if !widget.owns_registered_window(native) || native.get_display() != owner.get_display()
            || !native.native_display().worker().shares_connection_with(&owner.native_display().worker()) {
            return Err(invalid_event());
        }
        let window = native_device_window(native)?;
        let offset = if native.native_window() == owner.native_window() {
            GdkEventPoint::default()
        } else {
            if native_root(native, scale).await? != native_root(&owner, scale).await? { return Err(unsupported_coords()); }
            let (orig, own_orig) = (native.get_origin().await?, owner.get_origin().await?);
            if !orig.same_screen || !own_orig.same_screen { return Err(unsupported_coords()); }
            GdkEventPoint {
                x: scale.physical_to_logical(i64::from(orig.native_x) - i64::from(own_orig.native_x)),
                y: scale.physical_to_logical(i64::from(orig.native_y) - i64::from(own_orig.native_y)),
            }
        };
        self.register_window(window.clone(), widget, None, offset)?;
        self.set_native(&window, native);
        Ok(())
    }

    pub fn unregister_window(&self, window: &GdkDeviceWindow) -> bool {
        let mut w = self.0.borrow_mut();
        let before = w.len();
        w.retain(|b| &b.window != window);
        w.len() != before
    }

    pub(crate) fn registration_identity(&self, window: &GdkDeviceWindow) -> Result<OwnerId, ControllerError> {
        Ok(self.binding(window)?.admission)
    }

    pub(crate) fn unregister_admission(&self, window: &GdkDeviceWindow, admission: OwnerId) {
        self.0.borrow_mut().retain(|b| &b.window != window || b.admission != admission);
    }

    fn resolve(&self, window: &GdkDeviceWindow) -> Option<CoordinateWindow> {
        self.find(window).or_else(|| self.native_binding(window))
    }

    fn native_binding(&self, window: &GdkDeviceWindow) -> Option<CoordinateWindow> {
        let native = self.lookup_native(window)?;
        let owner = native_owner(&native)?;
        if !owner.event_coordinates().ok().flatten().is_some_and(|b| b.same_domain(self)) { return None; }
        let owner_native = owner_native_window(&owner).ok().flatten()?;
        let offset = native_descendant_offset(&native, &owner_native)?;
        let parent = native.logical_parent_window().and_then(|p| native_device_window(&p).ok());
        Some(CoordinateWindow {
            admission: OwnerId::new(), window: window.clone(), widget: owner.downgrade(), parent, offset,
            offset_scale: Some(owner_native.get_scale_factor()), tracks_native_geometry: true,
            native: Some(native.downgrade()), owner_native: Some(owner_native.downgrade()),
        })
    }

    fn lookup_native(&self, window: &GdkDeviceWindow) -> Option<GdkWindow> {
        let id = u32::try_from(window.native_id()).ok()?;
        let known: Vec<GdkWindow> = self.0.borrow().iter()
            .flat_map(|b| [b.native.clone(), b.owner_native.clone()]).flatten()
            .filter_map(|w| w.upgrade()).collect();
        known.iter().filter(|k| k.get_display() == *window.display())
            .find_map(|k| k.native_display().lookup_native_window(id))
            .filter(|n| !n.is_destroyed())
    }

    fn binding(&self, window: &GdkDeviceWindow) -> Result<CoordinateWindow, ControllerError> {
        let mut binding = self.resolve(window).ok_or_else(missing_coords)?;
        let owner = binding.widget.upgrade().ok_or_else(expired)?;
        let native_gone = |n: &WeakGdkWindow| n.upgrade().is_none_or(|x| x.is_destroyed());
        let owner_moved = binding.owner_native.as_ref().is_some_and(|exp| {
            owner_native_window(&owner).ok().flatten().is_none_or(|cur| !exp.shares_state_with(&cur.downgrade())) || native_gone(exp)
        });
        if owner.is_destroyed() || owner_moved || window.display().is_closed() || binding.native.as_ref().is_some_and(native_gone) {
            return Err(stale_op());
        }
        if let (true, Some(native), Some(owner_native)) = (
            binding.tracks_native_geometry,
            binding.native.as_ref().and_then(WeakGdkWindow::upgrade),
            binding.owner_native.as_ref().and_then(WeakGdkWindow::upgrade),
        ) {
            if native.get_scale_factor() != owner_native.get_scale_factor() { return Err(unsupported_coords()); }
            if let Some(offset) = native_descendant_offset(&native, &owner_native) {
                binding.offset = offset;
            } else if let Some(prev) = binding.offset_scale {
                let cur = owner_native.get_scale_factor();
                let ratio = f64::from(prev.numerator()) / f64::from(prev.denominator()) * f64::from(cur.denominator()) / f64::from(cur.numerator());
                binding.offset.x *= ratio; binding.offset.y *= ratio;
            }
        }
        Ok(binding)
    }

    pub fn window_widget(&self, window: &GdkDeviceWindow) -> Option<WidgetState> { self.binding(window).ok()?.widget.upgrade() }

    pub fn widget_window(&self, window: &GdkDeviceWindow, widget: &WidgetState) -> Result<GdkDeviceWindow, ControllerError> {
        let native = owner_native_window(widget)?;
        let (mut cur, mut visited) = (window.clone(), Vec::new());
        while !visited.contains(&cur) {
            visited.push(cur.clone());
            let b = self.binding(&cur)?;
            let owned = b.widget.upgrade().is_some_and(|o| o.shares_state_with(widget));
            let native_match = native.as_ref().is_some_and(|n| u64::from(n.native_window().id()) == cur.native_id() && &n.get_display() == cur.display());
            if owned || native_match { return Ok(cur); }
            cur = b.parent.ok_or_else(missing_coords)?;
        }
        Err(invalid_event())
    }

    pub fn point(&self, event: &GdkEvent, target: &WidgetState) -> Result<GdkEventPoint, ControllerError> {
        target.ensure_live()?;
        let binding = self.binding(&event.get_window().ok_or_else(missing_coords)?)?;
        let source = binding.widget.upgrade().ok_or_else(expired)?;
        let mut p = event.get_coords().ok_or_else(invalid_event)?;
        p.x += binding.offset.x; p.y += binding.offset.y;
        if !source.get_has_window() {
            let a = source.allocation();
            p.x -= f64::from(a.x); p.y -= f64::from(a.y);
        }
        let (x, y) = source.translate_coordinates(target, 0, 0)?.ok_or_else(missing_coords)?;
        p.x += f64::from(x); p.y += f64::from(y);
        if !p.x.is_finite() || !p.y.is_finite() { return Err(invalid_event()); }
        Ok(p)
    }

    pub fn device_window(&self, widget: &WidgetState, device: &GdkDevice) -> Result<Option<GdkDeviceWindow>, ControllerError> {
        widget.ensure_live()?;
        if device.is_retired() || device.get_display().is_closed() { return Err(expired()); }
        if device.get_source() == GdkInputSource::Keyboard { return Ok(None); }
        if widget.get_display().is_ok_and(|d| d != device.get_display()) { return Err(invalid_event()); }
        let Some(window) = device.get_last_event_window().map_err(|_| invalid_event())? else { return Ok(None); };
        if self.resolve(&window).is_none() { return Ok(None); }
        Ok(self.binding(&window)?.widget.upgrade().filter(|o| o.shares_state_with(widget)).map(|_| window))
    }

    pub(crate) fn pointer_devices(&self, widget: &WidgetState, manager: &crate::gdk_device::GdkDeviceManager) -> Result<Vec<GdkDevice>, ControllerError> {
        widget.ensure_live()?;
        if widget.get_display().is_ok_and(|d| d != manager.get_display()) { return Err(invalid_event()); }
        let mut result = Vec::new();
        if !widget.get_mapped() { return Ok(result); }
        for kind in [crate::gdk_device::GdkDeviceType::Master, crate::gdk_device::GdkDeviceType::Slave] {
            for d in manager.list_devices(kind) {
                if !d.is_retired() && self.device_window(widget, &d)?.is_some() { result.push(d); }
            }
        }
        Ok(result)
    }

    async fn native_crossing_path(&self, widget: Option<&WidgetState>, device: &GdkDevice, current: &impl Fn() -> Result<(), ControllerError>) -> Result<NativeCrossingPath, ControllerError> {
        let mut path = NativeCrossingPath::default();
        let Some(widget) = widget else { return Ok(path); };
        widget.ensure_live()?;
        let Some(endpoint) = owner_native_window(widget)? else { return Ok(path); };
        let mut native = match self.device_window(widget, device)? {
            Some(w) => self.binding(&w)?.native.as_ref().and_then(WeakGdkWindow::upgrade).ok_or_else(missing_coords)?,
            None => endpoint.clone(),
        };
        loop {
            current()?;
            if native.is_destroyed() || native.get_display() != device.get_display() { return Err(invalid_event()); }
            let window = native_device_window(&native)?;
            let owner = if path.nodes.is_empty() { Some(widget.clone()) }
                else if self.resolve(&window).is_some() { self.binding(&window)?.widget.upgrade() }
                else { None };
            path.push(window, Some(native.clone()), owner)?;
            let mut parent = native.get_effective_parent().await?;
            loop {
                current()?;
                match parent {
                    Some(GdkWindowParent::Window(next)) => { native = next; break; }
                    Some(GdkWindowParent::Root(screen)) => {
                        path.push(device_window(&screen.get_display(), screen.get_root_window().id())?, None, None)?;
                        path.screen = Some(screen.identity());
                        path.root_scale = Some(screen.get_root_scale_factor());
                        return Ok(path);
                    }
                    Some(GdkWindowParent::Peer(peer)) => {
                        if peer.is_root() { return Err(missing_coords()); }
                        if peer.get_display() != device.get_display() || !peer.native_display().worker().shares_connection_with(&endpoint.native_display().worker()) {
                            return Err(invalid_event());
                        }
                        path.push(device_window(&peer.get_display(), peer.native_peer().id())?, None, None)?;
                        parent = peer.get_parent().await?;
                    }
                    None => return Err(missing_coords()),
                }
            }
        }
    }

    pub(crate) async fn synthesize_native_crossing(
        &self, from: Option<&WidgetState>, to: Option<&WidgetState>, device: &GdkDevice,
        mode: GdkCrossingMode, source_current: impl Fn() -> bool,
    ) -> Result<(), ControllerError> {
        let current = || if source_current() && !device.is_retired() && !device.get_display().is_closed() { Ok(()) } else { Err(stale_op()) };
        current()?;
        if (from.is_none() && to.is_none()) || device.get_source() == GdkInputSource::Keyboard { return Err(invalid_event()); }
        let from = self.native_crossing_path(from, device, &current).await?;
        let to = self.native_crossing_path(to, device, &current).await?;
        for step in native_crossing_plan(&from, &to, mode) {
            current()?;
            let path = if step.from_path { &from } else { &to };
            let node = &path.nodes[step.node];
            let (Some(owner), Some(native)) = (node.owner.as_ref().and_then(WeakWidgetState::upgrade), node.native.as_ref()) else { continue; };
            let (Some(screen), Some(scale), Some(root)) = (path.screen.clone(), path.root_scale, path.nodes.last()) else { return Err(missing_coords()); };
            let ptr = device.query_crossing_position(native, &screen, &root.window, scale).await
                .map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("controller: device query: {e:?}")))?;
            current()?;
            if [ptr.x, ptr.y, ptr.root_x, ptr.root_y].iter().any(|v| !v.is_finite()) { return Err(invalid_event()); }
            let kb = device.get_associated_device().filter(|d| d.get_source() == GdkInputSource::Keyboard);
            let ew = GdkEventWindow::new(node.window.clone(), screen, Some(device.clone()), kb, 0).map_err(|_| invalid_event())?;
            let mut event = GdkEvent::new(step.event_type);
            let payload = GdkEventPayload::Crossing {
                pointer: GdkPointerEvent {
                    time: crate::gdk_desktop::GDK_CURRENT_TIME,
                    position: GdkEventPoint { x: ptr.x, y: ptr.y },
                    root: GdkEventPoint { x: ptr.root_x, y: ptr.root_y },
                    state: 0, axes: None, device: Some(device.clone()),
                },
                subwindow: Some(node.window.clone()), mode: mode as u32, detail: step.detail as u32, focus: false,
            };
            event.set_window(Some(ew)).and_then(|()| event.set_payload(payload)).and_then(|()| event.set_device(Some(device.clone()))).map_err(|_| invalid_event())?;
            event.set_send_event(true);
            let target = self.window_widget(&node.window).is_some_and(|w| w.shares_state_with(&owner));
            owner.emit_event(&event, target);
        }
        Ok(())
    }
}

struct NativeCrossingNode { window: GdkDeviceWindow, native: Option<GdkWindow>, owner: Option<WeakWidgetState> }

#[derive(Default)]
struct NativeCrossingPath {
    nodes: Vec<NativeCrossingNode>,
    screen: Option<crate::gdk_desktop::GdkScreen>,
    root_scale: Option<crate::scaling::ScaleFactor>,
}

impl NativeCrossingPath {
    fn push(&mut self, window: GdkDeviceWindow, native: Option<GdkWindow>, owner: Option<WidgetState>) -> Result<(), ControllerError> {
        if self.nodes.iter().any(|n| n.window == window) { return Err(invalid_event()); }
        self.nodes.push(NativeCrossingNode { window, native, owner: owner.as_ref().map(WidgetState::downgrade) });
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct NativeCrossingStep { from_path: bool, node: usize, event_type: GdkEventType, detail: GdkNotifyType }

pub(crate) struct PolicyCrossingState {
    from_grab: bool,
    notified: Vec<GdkDeviceWindow>,
    deadline: Option<std::time::Instant>,
    pub(crate) failure: Option<ControllerError>,
}

impl PolicyCrossingState {
    pub fn new(from_grab: bool) -> Self {
        Self { from_grab, notified: Vec::new(), deadline: std::time::Instant::now().checked_add(DEFAULT_NATIVE_CROSSING_TIMEOUT), failure: None }
    }
    pub(crate) fn note_failure(&mut self, error: ControllerError) { self.failure.get_or_insert(error); }

    fn endpoint(&self, coords: &EventCoordinates, widget: Option<&WidgetState>, device: &GdkDevice) -> Result<Option<GdkDeviceWindow>, ControllerError> {
        let Some(widget) = widget.filter(|w| !w.is_destroyed()) else { return Ok(None); };
        let Some(window) = coords.device_window(widget, device)? else { return Ok(None); };
        let native = coords.binding(&window)?.native.as_ref().and_then(WeakGdkWindow::upgrade).ok_or_else(missing_coords)?;
        if !native.get_support_multidevice() && self.notified.contains(&window) { return Ok(None); }
        Ok(Some(window))
    }

    pub(crate) fn notify_widget(
        &mut self, widget: &WidgetState, old: Option<&WidgetState>, new: Option<&WidgetState>,
        device: Option<&GdkDevice>, was_shadowed: bool, shadowed: bool, source_current: impl Fn() -> bool,
    ) -> Result<(), ControllerError> {
        if was_shadowed == shadowed || !widget.is_effectively_sensitive() || (device.is_none() && !widget.get_mapped()) {
            return Ok(());
        }
        let native = widget.event_native_window().map_err(|_| missing_coords())?;
        let Some(coords) = widget.event_coordinates()? else {
            return if native.is_none() { Ok(()) } else { Err(missing_coords()) };
        };
        let mut devices = Vec::new();
        if let Some(d) = device {
            if !d.is_retired() && coords.device_window(widget, d)?.is_some() { devices.push(d.clone()); }
        }
        if devices.is_empty() && widget.get_mapped() {
            let mgr = native.as_ref().and_then(GdkWindow::event_device_manager)
                .or_else(|| device.and_then(GdkDevice::get_device_manager)).ok_or_else(missing_coords)?;
            devices = coords.pointer_devices(widget, &mgr)?;
        }
        let (from, to, mode) = if shadowed { (Some(widget), new, GdkCrossingMode::GtkGrab) }
            else if self.from_grab { (old, Some(widget), GdkCrossingMode::GtkGrab) }
            else { (old, Some(widget), GdkCrossingMode::GtkUngrab) };
        for d in &devices { self.deliver_device(&coords, from, to, d, mode, &source_current)?; }
        Ok(())
    }

    pub(crate) fn notify_sensitivity(&mut self, widget: &WidgetState, sensitive: bool, source_current: impl Fn() -> bool) -> Result<(), ControllerError> {
        if !widget.get_mapped() || widget.event_is_shadowed(None)? { return Ok(()); }
        self.notified.clear();
        let native = widget.event_native_window().map_err(|_| missing_coords())?;
        let Some(coords) = widget.event_coordinates()? else {
            return if native.is_none() { Ok(()) } else { Err(missing_coords()) };
        };
        let mgr = native.as_ref().and_then(GdkWindow::event_device_manager).ok_or_else(missing_coords)?;
        let (from, to) = if sensitive { (None, Some(widget)) } else { (Some(widget), None) };
        for d in coords.pointer_devices(widget, &mgr)? {
            if !widget.event_is_shadowed(Some(&d))? {
                self.deliver_device(&coords, from, to, &d, GdkCrossingMode::StateChanged, &source_current)?;
            }
        }
        Ok(())
    }

    fn deliver_device(
        &mut self, coords: &EventCoordinates, from: Option<&WidgetState>, to: Option<&WidgetState>,
        device: &GdkDevice, mode: GdkCrossingMode, source_current: impl Fn() -> bool,
    ) -> Result<(), ControllerError> {
        if !source_current() { return Err(stale_op()); }
        let (from_w, to_w) = (self.endpoint(coords, from, device)?, self.endpoint(coords, to, device)?);
        if from_w.is_none() && to_w.is_none() { return Ok(()); }
        let timed_out = || ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument,
            format!("controller: future wait: {:?}", ToolkitError::new(ErrorDomain::Toolkit, ErrorKind::InvalidArgument, "context future: timed out")));
        let deadline = self.deadline.filter(|d| *d > std::time::Instant::now()).ok_or_else(timed_out)?;
        let worker = [&from_w, &to_w].into_iter().flatten()
            .find_map(|w| coords.binding(w).ok()?.native.as_ref()?.upgrade().map(|n| n.native_display().worker()))
            .ok_or_else(missing_coords)?;
        let crossing = coords.synthesize_native_crossing(from.filter(|_| from_w.is_some()), to.filter(|_| to_w.is_some()), device, mode, &source_current);
        let result = match worker.wait_native_until(crossing, Some(deadline)) {
            Ok(Some(r)) => r,
            Ok(None) => Err(timed_out()),
            Err(_) => Err(ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument,
                format!("controller: timing: {:?}", ToolkitError::new(ErrorDomain::Toolkit, ErrorKind::Unavailable, "context: closed")))),
        };
        for w in [from_w, to_w].into_iter().flatten() {
            if !self.notified.contains(&w) { self.notified.push(w); }
        }
        result
    }
}

fn native_crossing_plan(from: &NativeCrossingPath, to: &NativeCrossingPath, mode: GdkCrossingMode) -> Vec<NativeCrossingStep> {
    let mut plan = Vec::with_capacity(from.nodes.len() + to.nodes.len());
    let mut push = |from_path, node, event_type, detail| plan.push(NativeCrossingStep { from_path, node, event_type, detail });
    let (leave, enter) = (GdkEventType::LeaveNotify, GdkEventType::EnterNotify);
    match (from.nodes.first(), to.nodes.first()) {
        (None, None) => {}
        (Some(_), None) => {
            push(true, 0, leave, GdkNotifyType::Ancestor);
            for i in 1..from.nodes.len() { push(true, i, leave, GdkNotifyType::Virtual); }
        }
        (None, Some(_)) => {
            for i in (1..to.nodes.len()).rev() { push(false, i, enter, GdkNotifyType::Virtual); }
            push(false, 0, enter, GdkNotifyType::Ancestor);
        }
        (Some(a), Some(b)) if a.window == b.window => {}
        (Some(a), Some(b)) => {
            if let Some(anc) = to.nodes.iter().position(|n| n.window == a.window) {
                if mode != GdkCrossingMode::GtkUngrab { push(true, 0, leave, GdkNotifyType::Inferior); }
                for i in (1..anc).rev() { push(false, i, enter, GdkNotifyType::Virtual); }
                push(false, 0, enter, GdkNotifyType::Ancestor);
            } else if let Some(anc) = from.nodes.iter().position(|n| n.window == b.window) {
                push(true, 0, leave, GdkNotifyType::Ancestor);
                for i in 1..anc { push(true, i, leave, GdkNotifyType::Virtual); }
                if mode != GdkCrossingMode::GtkGrab { push(false, 0, enter, GdkNotifyType::Inferior); }
            } else {
                let common = from.nodes.iter().rev().zip(to.nodes.iter().rev()).take_while(|(a, b)| a.window == b.window).count();
                push(true, 0, leave, GdkNotifyType::Nonlinear);
                for i in 1..from.nodes.len() - common { push(true, i, leave, GdkNotifyType::NonlinearVirtual); }
                for i in (1..to.nodes.len() - common).rev() { push(false, i, enter, GdkNotifyType::NonlinearVirtual); }
                push(false, 0, enter, GdkNotifyType::Nonlinear);
            }
        }
    }
    plan
}
