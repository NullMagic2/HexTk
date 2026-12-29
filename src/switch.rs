//! Module: hex_toolkit.switch
//! Purpose: Own switch position, delayed backend state and caller-clock animation.

use crate::container::{
    CssBoxExtents, create_widget_child_window, destroy_widget_child_window, draw_css_box,
    draw_css_outline, draw_css_style_box, wait_window,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ClassHandlerSlot, ControllerError, EventControllerKey, PropagationPhase};
use crate::gdk_event::{GdkEventMask, GdkEventPayload, GdkNotifyType};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::gesture::{EventSequenceState, Gesture, GestureMultiPress, GesturePan, GesturePanDirection};
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    WidgetChange, WidgetClass, WidgetDraw, WidgetEvent, WidgetNativeClassFuture, WidgetState,
    WidgetStateFlags, WidgetTickId,
};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis};
use crate::widget_object::{
    OwnedWidget, WidgetActivationConnection, WidgetActivationObserver, WidgetActivationReceipt,
    WidgetObject,
};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const ACTIVATION_KEYS: [&str; 4] = ["space", "KP_Space", "Return", "KP_Enter"];
pub const SWITCH_ANIMATION_DURATION_NS: u64 = 100_000_000;
const SWITCH_HANDLE_PARTS: u32 = 2;
const NS_PER_US: u64 = 1000;
const SLIDER_NODE: &str = "slider";
const SWITCH_SLIDER_DEFAULT_SIZE: i32 = 16;
const PAN_THRESHOLD: f64 = 0.5;

fn sw_err(e: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("switch: widget: {e:?}"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SwitchRequestId(u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitchSnapshot {
    pub active: bool,
    pub state: bool,
    pub handle_position: f64,
    pub animating: bool,
    pub animations_enabled: bool,
    pub pending_request: Option<SwitchRequestId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SwitchChangeKind { Active, State, Visual, RequestCompleted, Destroyed }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitchChange { pub kind: SwitchChangeKind, pub previous: SwitchSnapshot, pub current: SwitchSnapshot }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SwitchStateRequest { pub id: SwitchRequestId, pub state: bool, pub snapshot: SwitchSnapshot }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SwitchPropertyNotification { pub name: &'static str, pub value: bool }

#[derive(Clone, Copy, Default)]
struct Animation { first_frame: Option<u64>, last_frame: Option<u64> }

struct State { snapshot: SwitchSnapshot, next_request: u64, animation: Option<Animation> }
struct SwitchGestures { press: Gesture, pan: Gesture }

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    tick: Cell<Option<WidgetTickId>>,
    property_notify: Signal<SwitchPropertyNotification>,
    keyboard: RefCell<Option<EventControllerKey>>,
    state: RefCell<State>,
    changed: Signal<SwitchChange>,
    state_set: Signal<SwitchStateRequest, bool>,
    activated: Signal<SwitchSnapshot>,
    base_handler: Cell<Option<HandlerId>>,
    event_window: RefCell<Option<GdkWindow>>,
    gestures: RefCell<Option<SwitchGestures>>,
    in_switch: Cell<bool>,
    class_error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(k) = self.keyboard.get_mut().take() { let _ = k.controller().detach(); }
        if let Some(g) = self.gestures.get_mut().take() {
            let _ = g.press.controller().detach();
            let _ = g.pan.controller().detach();
        }
        if let Some(t) = self.tick.take() { self.widget.remove_tick_callback(t); }
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
    }
}

#[derive(Clone)]
pub struct Switch { inner: Rc<Inner> }

crate::impl_rc_handle!(Switch => Inner, inner);
pub type WeakSwitch = crate::handle::WeakHandle<Switch>;

impl Default for Switch { fn default() -> Self { Self::new() } }

impl WidgetObject for Switch {
    fn activation_signal(&self) -> Option<&'static str> { Some("activate") }
    fn emit_activation(&self) -> Option<WidgetActivationReceipt> { Some(WidgetActivationReceipt::new(self.activate())) }
    fn connect_action_activation(&self, cb: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
        let src = self.clone();
        let h = self.inner.activated.connect(move |_| cb());
        Ok(Some(WidgetActivationConnection::new(self.widget(), move || { src.disconnect(h); })))
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
}

impl Switch {
    pub fn new() -> Self {
        let sw = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(SwitchWidgetClass(weak.clone())), "GtkSwitch", "switch"),
                tick: Cell::new(None), property_notify: Signal::new(), keyboard: RefCell::new(None),
                state: RefCell::new(State {
                    snapshot: SwitchSnapshot { active: false, state: false, handle_position: 0.0, animating: false, animations_enabled: true, pending_request: None },
                    next_request: 0, animation: None,
                }),
                changed: Signal::new(), state_set: Signal::new(), activated: Signal::new(),
                base_handler: Cell::new(None), event_window: RefCell::new(None),
                gestures: RefCell::new(None), in_switch: Cell::new(false), class_error: RefCell::new(None),
            }),
        };
        let w = sw.widget();
        w.set_has_window(false).expect("fresh windowless Switch");
        w.set_can_focus(true).expect("fresh focusable Switch");
        let wk = sw.downgrade();
        w.set_owned_body_capture(move || wk.upgrade().map(OwnedWidget::new)).expect("fresh Switch body capture");
        let wk = sw.downgrade();
        w.set_activation_callback(Some(Rc::new(move || {
            wk.upgrade().map_or(Ok(false), |s| s.activate().map(|()| true).map_err(|e| e.to_widget_error()))
        }))).expect("fresh Switch activation hook");
        let kb = EventControllerKey::new(&w).expect("fresh Switch key controller");
        kb.controller().run_as_class_handler(ClassHandlerSlot::AfterChainUp);
        let wk = sw.downgrade();
        kb.connect_key_pressed(move |ev| {
            let mods = ev.state & crate::accelerator::ACCEL_MODIFIER_MASK & !(crate::accelerator::ACCEL_LOCK | crate::accelerator::ACCEL_MOD2);
            if mods != 0 || !ACTIVATION_KEYS.iter().any(|n| ev.keyval == crate::keysym::keyval_from_name(n)) { return false; }
            if let Some(s) = wk.upgrade() { let _ = s.widget().activate(); true } else { false }
        });
        *sw.inner.keyboard.borrow_mut() = Some(kb);
        sw.install_gestures().expect("fresh Switch pointer gestures");
        w.style_class().set_accessible_role(crate::accessibility::AccessibleRole::TOGGLE_BUTTON);
        let wk = sw.downgrade();
        let h = w.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(s) = wk.upgrade() { s.record_destruction(); } }
        }).expect("fresh switch base state is live");
        sw.inner.base_handler.set(Some(h));
        let (r, wr) = (sw.downgrade(), sw.downgrade());
        w.install_action_presentation(Some(Rc::new(crate::action::WidgetActionPresentation::toggle(
            move || r.upgrade().map(|s| s.is_active()).ok_or_else(|| ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale")),
            move |active| wr.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale"))?
                .set_active(active).map_err(|e| ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("widget action sync: source: {:?}", Some(Box::new(e))))),
        )))).expect("fresh Switch action projection");
        sw
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakSwitch { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> SwitchSnapshot { self.inner.state.borrow().snapshot }
    pub fn is_active(&self) -> bool { self.snapshot().active }
    pub fn state(&self) -> bool { self.snapshot().state }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }

    fn commit(&self, f: impl FnOnce(&mut State) -> bool) -> Option<(SwitchSnapshot, SwitchSnapshot)> {
        let mut s = self.inner.state.borrow_mut();
        let prev = s.snapshot;
        f(&mut s).then_some((prev, s.snapshot))
    }
    fn update(&self, kind: SwitchChangeKind, f: impl FnOnce(&mut State) -> bool) {
        if let Some((prev, cur)) = self.commit(f) { self.notify(kind, prev, cur); }
    }
    fn notify(&self, kind: SwitchChangeKind, previous: SwitchSnapshot, current: SwitchSnapshot) {
        let w = self.widget();
        let _ = w.queue_allocate().and_then(|()| w.queue_draw());
        let _ = self.synchronize_tick();
        self.inner.changed.emit(&SwitchChange { kind, previous, current });
        let prop = match kind {
            SwitchChangeKind::Active => Some(("active", current.active)),
            SwitchChangeKind::State => Some(("state", current.state)),
            _ => None,
        };
        if let Some((name, value)) = prop {
            w.notify_property(name);
            self.inner.property_notify.emit(&SwitchPropertyNotification { name, value });
        }
    }

    pub fn on_changed(&self, cb: impl Fn(&SwitchChange) + 'static) -> HandlerId { self.inner.changed.connect(cb) }
    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.inner.changed.disconnect(id) || self.inner.state_set.disconnect(id) || self.inner.activated.disconnect(id)
    }
    pub fn set_blocked(&self, id: HandlerId, b: bool) -> bool {
        self.inner.changed.set_blocked(id, b) || self.inner.state_set.set_blocked(id, b) || self.inner.activated.set_blocked(id, b)
    }

    pub fn set_active(&self, active: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live().map_err(sw_err)?;
        let mut req = None;
        let Some((prev, cur)) = self.commit(|s| {
            let p = s.snapshot;
            if p.active == active && !p.animating { return false; }
            if p.active != active {
                s.next_request += 1;
                let id = SwitchRequestId(s.next_request);
                req = Some(id);
                s.snapshot.pending_request = Some(id);
                s.snapshot.handle_position = if active { 1.0 } else { 0.0 };
            }
            s.snapshot.active = active;
            s.snapshot.animating = false;
            s.animation = None;
            true
        }) else { return Ok(()); };
        let Some(id) = req else { self.notify(SwitchChangeKind::Visual, prev, cur); return Ok(()); };
        let mut res = Ok(());
        if self.inner.state_set.emit_handled(&SwitchStateRequest { id, state: active, snapshot: cur }).is_none() {
            if self.widget().get_action_name().is_some() { let _ = self.widget().activate_bound_action(); }
            res = self.set_state(active).map(|()| self.clear_request(id));
        }
        self.notify(SwitchChangeKind::Active, prev, cur);
        res
    }

    pub fn set_state(&self, backend: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live().map_err(sw_err)?;
        let (prev, cur) = {
            let mut s = self.inner.state.borrow_mut();
            let p = s.snapshot;
            if p.state == backend { return Ok(()); }
            s.snapshot.state = backend;
            s.snapshot.pending_request = None;
            (p, s.snapshot)
        };
        let res = self.set_active(backend);
        let w = self.widget();
        let flagged = if backend { w.set_state_flags(WidgetStateFlags::CHECKED, false) } else { w.unset_state_flags(WidgetStateFlags::CHECKED) };
        self.notify(SwitchChangeKind::State, prev, cur);
        res.and(flagged.map_err(sw_err))
    }

    pub fn complete_request(&self, id: SwitchRequestId, backend: bool) -> Result<(), ToolkitError> {
        if self.snapshot().pending_request != Some(id) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "switch: stale request"));
        }
        if self.state() == backend { self.set_active(backend)?; } else { self.set_state(backend)?; }
        self.clear_request(id);
        Ok(())
    }

    fn clear_request(&self, id: SwitchRequestId) {
        self.update(SwitchChangeKind::RequestCompleted, |s| s.snapshot.pending_request.take_if(|p| *p == id).is_some());
    }

    fn record_destruction(&self) {
        self.update(SwitchChangeKind::Destroyed, |s| { s.snapshot.animating = false; s.snapshot.pending_request = None; s.animation = None; true });
        self.inner.state_set.disconnect_all();
        self.inner.activated.disconnect_all();
        self.inner.property_notify.disconnect_all();
    }

    pub fn set_animations_enabled(&self, on: bool) {
        self.update(SwitchChangeKind::Visual, |s| std::mem::replace(&mut s.snapshot.animations_enabled, on) != on);
    }

    fn begin_toggle_animation(&self) -> Result<(), ToolkitError> {
        if self.snapshot().animations_enabled && self.widget().setting_boolean("gtk-enable-animations", true) {
            self.update(SwitchChangeKind::Visual, |s| { s.animation = Some(Animation::default()); s.snapshot.animating = true; true });
            Ok(())
        } else { self.set_active(!self.is_active()) }
    }

    pub fn advance_frame(&self, now_ns: u64) -> Result<(), ToolkitError> {
        let (mut anim, snap) = {
            let s = self.inner.state.borrow();
            let Some(a) = s.animation else { return Ok(()); };
            (a, s.snapshot)
        };
        if anim.last_frame.is_some_and(|l| now_ns < l) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "switch: non monotonic time"));
        }
        let first = anim.first_frame.unwrap_or(now_ns);
        if now_ns - first > SWITCH_ANIMATION_DURATION_NS || !snap.animations_enabled {
            return self.set_active(!snap.active);
        }
        let rem = 1.0 - (now_ns - first) as f64 / SWITCH_ANIMATION_DURATION_NS as f64;
        let eased = 1.0 - rem * rem * rem;
        anim.first_frame = Some(first); anim.last_frame = Some(now_ns);
        self.update(SwitchChangeKind::Visual, |s| {
            s.snapshot.handle_position = if snap.active { 1.0 - eased } else { eased };
            s.animation = Some(anim);
            true
        });
        Ok(())
    }

    pub fn activate(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live().map_err(sw_err)?;
        self.begin_toggle_animation()?;
        if !self.widget().is_destroyed() { self.inner.activated.emit(&self.snapshot()); }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_property_notify(&SwitchPropertyNotification) => [inner.property_notify];
        pub disconnect disconnect_property_notify => [inner.property_notify];
    }

    fn synchronize_tick(&self) -> Result<(), ToolkitError> {
        if !self.snapshot().animating || self.widget().is_destroyed() {
            if let Some(id) = self.inner.tick.take() { self.widget().remove_tick_callback(id); }
            return Ok(());
        }
        if self.inner.tick.get().is_some() { return Ok(()); }
        let wk = self.downgrade();
        let id = self.widget().add_tick_callback(move |ev| {
            let Some(s) = wk.upgrade() else { return false; };
            if let Some(t) = ev.clock.get_frame_time().ok().and_then(|t| u64::try_from(t).ok()?.checked_mul(NS_PER_US)) {
                let _ = s.advance_frame(t);
            }
            let active = s.snapshot().animating && !s.widget().is_destroyed();
            if !active { s.inner.tick.set(None); }
            active
        }).map_err(sw_err)?;
        self.inner.tick.set(Some(id));
        Ok(())
    }

    fn install_gestures(&self) -> Result<(), ControllerError> {
        let w = self.widget();
        let press = GestureMultiPress::new(&w)?.gesture();
        let pan = GesturePan::new_with_orientation(&w, crate::box_layout::BoxOrientation::Horizontal)?.gesture();
        for g in [&press, &pan] {
            g.set_touch_only(false);
            g.set_exclusive(true);
            g.controller().set_propagation_phase(PropagationPhase::Bubble)?;
        }
        let wk = self.downgrade();
        press.connect_pressed(move |p| { if let Some(s) = wk.upgrade() { s.press_pressed(p.position.x); } });
        let wk = self.downgrade();
        press.connect_released(move |_| { if let Some(s) = wk.upgrade() { s.press_released(); } });
        let wk = self.downgrade();
        pan.connect_pan(move |e| { if let Some(s) = wk.upgrade() { s.pan_moved(e.direction, e.offset); } });
        let wk = self.downgrade();
        pan.connect_drag_end(move |_| { if let Some(s) = wk.upgrade() { s.pan_ended(); } });
        self.inner.gestures.replace(Some(SwitchGestures { press, pan }));
        Ok(())
    }

    fn gestures(&self) -> Option<(Gesture, Gesture)> {
        self.inner.gestures.borrow().as_ref().map(|g| (g.press.clone(), g.pan.clone()))
    }
    fn press_pressed(&self, x: f64) {
        let Some((press, pan)) = self.gestures() else { return; };
        let _ = press.set_state(EventSequenceState::Claimed);
        self.inner.in_switch.set(true);
        let half = f64::from(self.widget().allocated_width()) / 2.0;
        let active = self.is_active();
        if (active && x <= half) || (!active && x > half) { let _ = pan.set_state(EventSequenceState::Denied); }
    }
    fn press_released(&self) {
        let Some((press, _)) = self.gestures() else { return; };
        if self.inner.in_switch.get() && press.handles_sequence(press.get_current_sequence()) { let _ = self.begin_toggle_animation(); }
    }
    fn pan_moved(&self, dir: GesturePanDirection, off: f64) {
        let Some((_, pan)) = self.gestures() else { return; };
        let off = if dir == GesturePanDirection::Left { -off } else { off };
        let _ = pan.set_state(EventSequenceState::Claimed);
        let widget = self.widget();
        let Ok(extents) = CssBoxExtents::of(&widget) else { return; };
        let content = extents.content_box(widget.allocation());
        let (width, height) = (content.width.max(0) as u32, content.height.max(0) as u32);
        let travel = width - handle_diameter(width, height);
        if travel == 0 { return; }
        let start = if self.is_active() { 1.0 } else { 0.0 };
        self.set_handle_position((start + off / f64::from(travel)).clamp(0.0, 1.0));
    }
    fn pan_ended(&self) {
        let Some((press, pan)) = self.gestures() else { return; };
        let seq = pan.get_current_sequence();
        let active = if pan.get_sequence_state(seq) == EventSequenceState::Claimed {
            self.snapshot().handle_position >= PAN_THRESHOLD
        } else if !press.handles_sequence(seq) { self.is_active() } else { return; };
        self.set_handle_position(if active { 1.0 } else { 0.0 });
        let _ = self.set_active(active);
    }
    fn set_handle_position(&self, pos: f64) {
        self.update(SwitchChangeKind::Visual, |s| std::mem::replace(&mut s.snapshot.handle_position, pos) != pos);
    }

    fn slider_style(&self) -> Result<crate::css::CssComputedStyle, ToolkitError> {
        let se = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {e:?}"));
        let w = self.widget();
        w.ensure_computed_style().map_err(se)?;
        let ctx = w.get_style_context().map_err(se)?;
        let flags = ctx.get_state();
        Ok(ctx.capture().and_then(|c| c.child(SLIDER_NODE, &[], flags)).map_err(se)?.computed())
    }

    fn measure_class(&self, axis: WidgetLayoutAxis) -> Result<WidgetAxisSize, ToolkitError> {
        let w = self.widget();
        w.ensure_computed_style().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {e:?}")))?;
        let ss = self.slider_style()?;
        let def = match axis {
            WidgetLayoutAxis::Horizontal if ss.minimum_width == 0 => SWITCH_SLIDER_DEFAULT_SIZE,
            WidgetLayoutAxis::Vertical if ss.minimum_height == 0 => SWITCH_SLIDER_DEFAULT_SIZE,
            _ => 0,
        };
        let slider = CssBoxExtents::of_style(&ss)?.request(axis, WidgetAxisSize { minimum: def, natural: def })?;
        let content = match axis {
            WidgetLayoutAxis::Horizontal => WidgetAxisSize { minimum: slider.minimum.saturating_mul(2), natural: slider.natural.saturating_mul(2) },
            WidgetLayoutAxis::Vertical => slider,
        };
        CssBoxExtents::of(&w)?.request(axis, content)
    }

    fn draw_class(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let w = self.widget();
        let alloc = w.allocation();
        draw_css_box(&w, &draw.context, alloc)?;
        let content = CssBoxExtents::of(&w)?.content_box(alloc);
        let de = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)));
        let bounds = PixelRect::new(i64::from(content.x), i64::from(content.y), content.width.max(0) as u32, content.height.max(0) as u32).map_err(de)?;
        let sl = self.snapshot().handle_bounds(bounds).map_err(de)?;
        let n = |v: i64| i32::try_from(v).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"));
        let slider = GdkRectangle { x: n(sl.x())?, y: n(sl.y())?, width: n(i64::from(sl.width()))?, height: n(i64::from(sl.height()))? };
        draw_css_style_box(self.slider_style()?, &draw.context, slider)?;
        if w.has_visible_focus()? {
            let root = w.get_style_context().and_then(|c| c.capture())
                .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {e:?}")))?.computed();
            draw_css_outline(&root, &draw.context, alloc)?;
        }
        Ok(())
    }

    fn realize_class(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        w.realize_default()?;
        let parent = w.get_parent_window()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let mask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::BUTTON1_MOTION)
            .union(GdkEventMask::POINTER_MOTION).union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY);
        self.inner.event_window.replace(Some(create_widget_child_window(w, &parent, w.allocation(), mask, true)?));
        Ok(())
    }

    fn is_event_window(&self, ev: &WidgetEvent) -> bool {
        match (self.inner.event_window.borrow().as_ref(), ev.event.get_window()) {
            (Some(w), Some(t)) => t.native_id() == u64::from(w.native_window().id()),
            _ => false,
        }
    }
}

fn handle_diameter(width: u32, height: u32) -> u32 {
    (width / SWITCH_HANDLE_PARTS).min(height)
}

impl SwitchSnapshot {
    pub fn handle_bounds(self, content: PixelRect) -> Result<PixelRect, ToolkitError> {
        if !self.handle_position.is_finite() || !(0.0..=1.0).contains(&self.handle_position) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidGeometry, "switch: invalid handle position"));
        }
        let width = handle_diameter(content.width(), content.height());
        let offset = (self.handle_position * f64::from(content.width() - width)).round() as i64;
        let x = content.x().checked_add(offset).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidGeometry, "switch: geometry: overflow"))?;
        let y = content.y() + i64::from((content.height() - width) / 2);
        PixelRect::new(x, y, width, width)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidGeometry, format!("switch: geometry: {e:?}")))
    }
}

struct SwitchWidgetClass(Weak<Inner>);
impl SwitchWidgetClass {
    fn owner(&self) -> Option<Switch> { self.0.upgrade().map(|inner| Switch { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis) -> WidgetAxisSize {
        let zero = WidgetAxisSize { minimum: 0, natural: 0 };
        let Some(sw) = self.owner() else { return zero; };
        sw.measure_class(axis).unwrap_or_else(|e| { sw.inner.class_error.replace(Some(e)); zero })
    }
}

impl WidgetClass for SwitchWidgetClass {
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, _: i32) -> WidgetAxisSize { self.measure(axis) }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(a)?;
        if let Some(win) = self.owner().and_then(|s| s.inner.event_window.borrow().clone()) {
            wait_window(&win, win.move_resize(f64::from(a.x), f64::from(a.y), f64::from(a.width), f64::from(a.height)))
                .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        }
        Ok(())
    }
    fn draw(&self, d: &WidgetDraw) -> Result<bool, ToolkitError> {
        self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?.draw_class(d)?;
        Ok(false)
    }
    fn style_updated(&self, w: &WidgetState) { let _ = w.queue_resize(); }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.realize_class(w)
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = w.map_default().await?;
            if let Some(win) = self.owner().and_then(|s| s.inner.event_window.borrow().clone()) { win.show().await?; }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let win = self.owner().and_then(|s| s.inner.event_window.borrow().clone());
            let hidden = match win { Some(win) => Some(win.hide().await?), None => None };
            Ok(hidden.or(w.unmap_default().await?))
        })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let retired = self.owner().and_then(|s| s.inner.event_window.borrow_mut().take());
            let first = match retired { Some(win) => destroy_widget_child_window(w, &win).await?, None => None };
            Ok(first.or(w.unrealize_default().await?))
        })
    }
    fn enter_notify_event(&self, e: &WidgetEvent) -> bool {
        if let Some(sw) = self.owner().filter(|s| s.is_event_window(e)) {
            sw.inner.in_switch.set(true);
            let _ = e.widget.set_state_flags(WidgetStateFlags::PRELIGHT, false);
        }
        e.widget.button_event_default(e)
    }
    fn leave_notify_event(&self, e: &WidgetEvent) -> bool {
        let inf = matches!(e.event.payload(), GdkEventPayload::Crossing { detail, .. } if *detail == GdkNotifyType::Inferior as u32);
        if let Some(sw) = self.owner().filter(|s| s.is_event_window(e) && !inf) {
            sw.inner.in_switch.set(false);
            let _ = e.widget.unset_state_flags(WidgetStateFlags::PRELIGHT);
        }
        e.widget.button_event_default(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_request_uses_two_slider_halves_without_caption_space() {
        let switch = Switch::new();
        let width = switch.measure_class(WidgetLayoutAxis::Horizontal).unwrap();
        let height = switch.measure_class(WidgetLayoutAxis::Vertical).unwrap();
        let content = CssBoxExtents::of(&switch.widget()).unwrap().content_box(GdkRectangle {
            x: 0,
            y: 0,
            width: width.natural,
            height: height.natural,
        });
        assert_eq!(content.width, 2 * SWITCH_SLIDER_DEFAULT_SIZE);
        assert_eq!(content.height, SWITCH_SLIDER_DEFAULT_SIZE);
        let bounds = PixelRect::new(0, 0, 40, 20).unwrap();
        for (active, left) in [(false, 0), (true, 20), (false, 0)] {
            switch.set_active(active).unwrap();
            let snapshot = switch.snapshot();
            assert_eq!(snapshot.state, active);
            assert_eq!(snapshot.handle_bounds(bounds).unwrap().x(), left);
        }
    }
}
