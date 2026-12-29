//! Module: hex_toolkit::range_input
//! Purpose: GtkRange's native input shared by Scale and Scrollbar.

use crate::box_layout::BoxOrientation;
use crate::container::{create_widget_child_window, destroy_widget_child_window, wait_window};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::ControllerError;
use crate::gdk_event::{
    GDK_BUTTON_MIDDLE, GDK_BUTTON_PRIMARY, GDK_BUTTON_SECONDARY, GdkEvent, GdkEventMask,
    GdkEventType, GdkScrollDirection,
};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::gesture::{EventSequenceState, Gesture, GestureDrag, GestureLongPress, GestureMultiPress};
use crate::range::{RangeAction, RangeAutoscroll, RangeDragLease, RangeModel};
use crate::widget::{WeakWidgetState, WidgetEvent, WidgetState, WidgetStateFlags, WidgetStateFlagsChange};
use crate::x11::X11Request;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const STEPPER_DELAY_MS: u64 = 380;
const STEPPER_REPEAT_MS: u64 = 70;
const PAGE_DELAY_MS: u64 = 750;
const PAGE_REPEAT_MS: u64 = 250;
const SCROLL_EDGE_SIZE: f64 = 15.0;
const MARK_SNAP_LENGTH: f64 = 12.0;
const MARK_APPROACH_LENGTH: f64 = 3.0;
const SCALE_ZOOM: f64 = 0.25;
const WHEEL_EXPONENT: f64 = 2.0 / 3.0;
const WHEEL_PAGE_DIVISOR: f64 = 2.0;
const SHIFT_MASK: u32 = 1;
const KEY_ESCAPE: u32 = 0xff1b;
const KEY_SHIFT_L: u32 = 0xffe1;
const KEY_SHIFT_R: u32 = 0xffe2;
pub const RANGE_STEPPER_SLOTS: usize = 4;
const FINE_TUNE_CLASS: &str = "fine-tune";
const DRAGGING_CLASS: &str = "dragging";
const RANGE_EVENT_MASK: GdkEventMask = GdkEventMask::SCROLL
    .union(GdkEventMask::SMOOTH_SCROLL).union(GdkEventMask::BUTTON_PRESS)
    .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::ENTER_NOTIFY)
    .union(GdkEventMask::LEAVE_NOTIFY).union(GdkEventMask::POINTER_MOTION);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RangeLocation { #[default] None, Widget, Trough, Slider, Stepper(usize) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RangeInputStepper { pub bounds: PixelRect, pub backward: bool, pub sensitive: bool }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RangeInputLayout {
    pub bounds: PixelRect,
    pub trough: PixelRect,
    pub trough_content: PixelRect,
    pub slider: Option<PixelRect>,
    pub slider_border: Option<PixelRect>,
    pub steppers: [Option<RangeInputStepper>; RANGE_STEPPER_SLOTS],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RangeInputKind { #[allow(dead_code)] Scale, Scrollbar }

pub(crate) trait RangeInputTarget {
    fn range(&self) -> Option<RangeModel>;
    fn kind(&self) -> RangeInputKind;
    fn layout(&self, value: f64) -> Result<RangeInputLayout, ToolkitError>;
    fn snap_values(&self) -> Vec<f64> { Vec::new() }
}

#[derive(Clone, Copy, Default)]
struct Pointer {
    mouse: Option<(f64, f64)>,
    mouse_location: RangeLocation,
    grab: RangeLocation,
    grab_button: u32,
    trough_click_forward: bool,
    in_drag: bool,
    zoom: bool,
    slide_initial_slider_position: f64,
    slide_initial_coordinate_delta: f64,
}

struct Gestures { drag: Gesture, press: Gesture, long_press: Gesture }

struct State {
    widget: WeakWidgetState,
    target: Box<dyn RangeInputTarget>,
    pointer: Cell<Pointer>,
    window: RefCell<Option<GdkWindow>>,
    gestures: RefCell<Option<Gestures>>,
    drag_lease: RefCell<Option<Rc<RangeDragLease>>>,
    timer: RefCell<Option<crate::context::RuntimeTimer>>,
    step: Cell<RangeAction>,
    autoscroll: RefCell<Option<RangeAutoscroll>>,
    autoscroll_mode: Cell<RangeAction>,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(g) = self.gestures.get_mut().take() {
            for gesture in [g.long_press, g.press, g.drag] { let _ = gesture.controller().detach(); }
        }
    }
}

#[derive(Clone)]
pub(crate) struct RangeInput { state: Rc<State> }

impl RangeInput {
    pub(crate) fn new(widget: &WidgetState, target: Box<dyn RangeInputTarget>) -> Result<Self, ControllerError> {
        let state = Rc::new(State {
            widget: widget.downgrade(), target, pointer: Cell::new(Pointer::default()),
            window: RefCell::new(None), gestures: RefCell::new(None), drag_lease: RefCell::new(None),
            timer: RefCell::new(None), step: Cell::new(RangeAction::None),
            autoscroll: RefCell::new(None), autoscroll_mode: Cell::new(RangeAction::None),
        });
        install_gestures(&state, widget)?;
        Ok(Self { state })
    }

    pub(crate) fn realize(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        widget.realize_default()?;
        let parent = widget.get_parent_window()?
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let win = create_widget_child_window(widget, &parent, widget.allocation(), RANGE_EVENT_MASK, true)?;
        self.state.window.replace(Some(win));
        Ok(())
    }

    pub(crate) async fn map(&self, widget: &WidgetState) -> Result<Option<X11Request>, ToolkitError> {
        let first = widget.map_default().await?;
        let win = self.state.window.borrow().clone();
        if let Some(w) = win { w.show().await?; }
        Ok(first)
    }

    pub(crate) async fn unmap(&self, widget: &WidgetState) -> Result<Option<X11Request>, ToolkitError> {
        self.state.stop_scrolling();
        let win = self.state.window.borrow().clone();
        let hidden = match win { Some(w) => Some(w.hide().await?), None => None };
        Ok(hidden.or(widget.unmap_default().await?))
    }

    pub(crate) async fn unrealize(&self, widget: &WidgetState) -> Result<Option<X11Request>, ToolkitError> {
        drop(self.state.timer.take());
        let retired = self.state.window.borrow_mut().take();
        let first = match retired { Some(w) => destroy_widget_child_window(widget, &w).await?, None => None };
        Ok(first.or(widget.unrealize_default().await?))
    }

    pub(crate) fn allocate(&self, a: GdkRectangle) -> Result<(), ToolkitError> {
        let win = self.state.window.borrow().clone();
        if let Some(w) = win {
            wait_window(&w, w.move_resize(f64::from(a.x), f64::from(a.y), f64::from(a.width), f64::from(a.height)))?;
        }
        Ok(())
    }

    pub(crate) fn event(&self, event: &WidgetEvent) -> bool {
        let mut p = self.state.pointer.get();
        if event.event.get_event_type() == GdkEventType::LeaveNotify { p.mouse = None; }
        else if let Some(pt) = event.event.get_coords() { p.mouse = Some((pt.x, pt.y)); }
        else { return false; }
        self.state.pointer.set(p);
        self.state.update_mouse_location();
        false
    }

    pub(crate) fn scroll_event(&self, event: &WidgetEvent) -> bool {
        let Some(range) = self.state.target.range() else { return false; };
        if !event.widget.is_effectively_sensitive() { return false; }
        let delta = wheel_delta(&range, self.state.target.kind(), &event.event);
        let adj = range.adjustment();
        let start = adj.get_target_value();
        let target = adj.snapshot().clamped_value(start + delta);
        target != start && range.change_value(RangeAction::Jump, target).is_ok()
    }

    pub(crate) fn state_flags_changed(&self, c: &WidgetStateFlagsChange) {
        if c.current.contains(WidgetStateFlags::INSENSITIVE) { self.state.stop_scrolling(); }
    }

    pub(crate) fn key_press(&self, event: &WidgetEvent) -> bool {
        let Some(kv) = event.event.get_keyval() else { return false; };
        let p = self.state.pointer.get();
        let dragging = self.state.gesture(|g| &g.drag).is_some_and(|d| d.is_active());
        if dragging && kv == KEY_ESCAPE && p.grab != RangeLocation::None {
            self.state.stop_scrolling();
            return true;
        }
        if p.in_drag && matches!(kv, KEY_SHIFT_L | KEY_SHIFT_R) {
            self.state.restart_slide();
            self.state.update_zoom_state(!p.zoom);
            return true;
        }
        false
    }

    pub(crate) fn grab_notify(&self, was_shadowed: bool) { if !was_shadowed { self.state.stop_scrolling(); } }
    pub(crate) fn gadget_state(&self, loc: RangeLocation) -> WidgetStateFlags { self.state.gadget_state(loc) }
}

fn install_gestures(state: &Rc<State>, widget: &WidgetState) -> Result<(), ControllerError> {
    let drag = GestureDrag::new(widget)?.gesture();
    drag.set_button(0);
    let press = GestureMultiPress::new(widget)?.gesture();
    press.set_button(0);
    drag.group(&press)?;
    let long_press = GestureLongPress::new(widget)?.gesture();
    long_press.set_button(0);
    drag.group(&long_press)?;
    let w = Rc::downgrade(state);
    drag.connect_drag_begin(move |_| with_state(&w, |s| s.drag_begin()));
    let w = Rc::downgrade(state);
    drag.connect_drag_update(move |o| { let o = *o; with_state(&w, |s| s.drag_update(o.x, o.y)); });
    let w = Rc::downgrade(state);
    drag.connect_drag_end(move |_| with_state(&w, |s| { s.set_pointer(|p| p.in_drag = false); s.stop_scrolling(); }));
    let w = Rc::downgrade(state);
    press.connect_pressed(move |pr| { let pt = pr.position; with_state(&w, |s| s.pressed(pt.x, pt.y)); });
    let w = Rc::downgrade(state);
    press.connect_released(move |pr| {
        let pt = pr.position;
        with_state(&w, |s| { s.set_pointer(|p| { p.mouse = Some((pt.x, pt.y)); p.in_drag = false; }); s.stop_scrolling(); });
    });
    let w = Rc::downgrade(state);
    long_press.connect_long_pressed(move |_| with_state(&w, |s| s.long_pressed()));
    state.gestures.replace(Some(Gestures { drag, press, long_press }));
    Ok(())
}

fn with_state(weak: &Weak<State>, f: impl FnOnce(&Rc<State>)) { if let Some(s) = weak.upgrade() { f(&s); } }

impl State {
    fn widget(&self) -> Option<WidgetState> { self.widget.upgrade().filter(|w| !w.is_destroyed()) }
    fn set_pointer(&self, f: impl FnOnce(&mut Pointer)) { let mut p = self.pointer.get(); f(&mut p); self.pointer.set(p); }
    fn gesture(&self, pick: impl FnOnce(&Gestures) -> &Gesture) -> Option<Gesture> { self.gestures.borrow().as_ref().map(|g| pick(g).clone()) }
    fn layout(&self) -> Option<RangeInputLayout> { let r = self.target.range()?; self.target.layout(r.get_value()).ok() }
    fn horizontal(&self) -> bool { self.target.range().is_some_and(|r| r.get_orientation() == BoxOrientation::Horizontal) }
    fn main_axis(&self, x: f64, y: f64) -> f64 { if self.horizontal() { x } else { y } }

    fn gadget_state(&self, loc: RangeLocation) -> WidgetStateFlags {
        let Some(w) = self.widget() else { return WidgetStateFlags::NORMAL; };
        let cleared = WidgetStateFlags::PRELIGHT.bits() | WidgetStateFlags::ACTIVE.bits();
        let mut bits = w.get_state_flags().bits() & !cleared;
        let p = self.pointer.get();
        if matches!(loc, RangeLocation::None | RangeLocation::Widget) {
            return WidgetStateFlags::from_bits(bits).unwrap_or(WidgetStateFlags::NORMAL);
        }
        if p.mouse_location == loc && bits & WidgetStateFlags::INSENSITIVE.bits() == 0 { bits |= WidgetStateFlags::PRELIGHT.bits(); }
        if p.grab == loc { bits |= WidgetStateFlags::ACTIVE.bits(); }
        WidgetStateFlags::from_bits(bits).unwrap_or(WidgetStateFlags::NORMAL)
    }

    fn update_mouse_location(&self) {
        let Some(w) = self.widget() else { return; };
        let p = self.pointer.get();
        let loc = if p.grab != RangeLocation::None { p.grab } else {
            match (p.mouse, self.layout()) { (Some((x, y)), Some(l)) => location_at(&l, x, y), _ => RangeLocation::None }
        };
        if loc == p.mouse_location { return; }
        self.set_pointer(|p| p.mouse_location = loc);
        let _ = if loc == RangeLocation::None { w.unset_state_flags(WidgetStateFlags::PRELIGHT) } else { w.set_state_flags(WidgetStateFlags::PRELIGHT, false) };
        let _ = w.queue_draw();
    }

    fn set_style_class(&self, cls: &str, on: bool) {
        if let Some(ctx) = self.widget().and_then(|w| w.get_style_context().ok()) {
            if on { let _ = ctx.add_class(cls); } else { ctx.remove_class(cls); }
        }
    }
    fn update_zoom_state(&self, on: bool) { self.set_style_class(FINE_TUNE_CLASS, on); self.set_pointer(|p| p.zoom = on); }

    fn grab_add(&self, loc: RangeLocation) {
        self.set_pointer(|p| p.grab = loc);
        if let Some(w) = self.widget() { let _ = w.grab_add(); }
        if loc == RangeLocation::Slider && self.drag_lease.borrow().is_none() {
            self.drag_lease.replace(self.target.range().and_then(|r| r.begin_drag_input().ok()));
        }
        self.update_mouse_location();
        self.set_style_class(DRAGGING_CLASS, true);
        if let Some(w) = self.widget() { let _ = w.queue_draw(); }
    }

    fn grab_remove(&self) {
        if self.pointer.get().grab == RangeLocation::None { return; }
        self.set_pointer(|p| p.grab = RangeLocation::None);
        if let Some(w) = self.widget() { let _ = w.grab_remove(); }
        drop(self.drag_lease.take());
        self.update_mouse_location();
        self.update_zoom_state(false);
        self.set_style_class(DRAGGING_CLASS, false);
        if let Some(w) = self.widget() { let _ = w.queue_draw(); }
    }

    fn stop_scrolling(&self) {
        self.grab_remove();
        drop(self.timer.take());
        self.step.set(RangeAction::None);
        self.remove_autoscroll();
    }

    fn remove_autoscroll(&self) {
        if let Some(a) = self.autoscroll.take() { a.stop(); }
        self.autoscroll_mode.set(RangeAction::None);
    }

    fn add_autoscroll(&self, mode: RangeAction) {
        self.remove_autoscroll();
        if let Some(r) = self.target.range() {
            if let Ok(a) = r.start_autoscroll(mode, 0.0) {
                self.autoscroll.replace(Some(a));
                self.autoscroll_mode.set(mode);
            }
        }
    }

    fn coord_to_value(&self, layout: &RangeInputLayout, coord: f64) -> Option<f64> {
        let range = self.target.range()?;
        let snap = range.snapshot();
        let h = self.horizontal();
        let main = |r: PixelRect| if h { (r.x() as f64, f64::from(r.width())) } else { (r.y() as f64, f64::from(r.height())) };
        let (start, tl) = main(layout.trough_content);
        let sl = layout.slider.map_or(0.0, |s| main(s).1);
        let mut frac = if tl == sl { 1.0 } else { (coord - start).max(0.0) / (tl - sl) };
        if snap.effective_inverted { frac = 1.0 - frac; }
        let n = snap.adjustment;
        let val = n.lower + frac * (n.upper - n.lower - n.page_size);
        val.is_finite().then_some(val)
    }

    fn scroll_for_grab(&self, layout: &RangeInputLayout) -> RangeAction {
        let p = self.pointer.get();
        let inv = self.target.range().is_some_and(|r| r.snapshot().effective_inverted);
        let pick = |fwd: bool, back, onward| if fwd != inv { onward } else { back };
        match p.grab {
            RangeLocation::Stepper(i) => {
                let fwd = layout.steppers[i].is_some_and(|s| !s.backward);
                match p.grab_button {
                    GDK_BUTTON_PRIMARY => pick(fwd, RangeAction::StepBackward, RangeAction::StepForward),
                    GDK_BUTTON_SECONDARY => pick(fwd, RangeAction::PageBackward, RangeAction::PageForward),
                    GDK_BUTTON_MIDDLE => pick(fwd, RangeAction::Start, RangeAction::End),
                    _ => RangeAction::None,
                }
            }
            RangeLocation::Trough => if p.trough_click_forward { RangeAction::PageForward } else { RangeAction::PageBackward },
            _ => RangeAction::None,
        }
    }

    fn scroll(&self, action: RangeAction) { if let Some(r) = self.target.range() { let _ = r.apply(action); } }

    fn add_step_timer(self: &Rc<Self>, step: RangeAction) {
        if step == RangeAction::None { return; }
        drop(self.timer.take());
        self.step.set(step);
        let arrow = matches!(self.pointer.get().grab, RangeLocation::Stepper(_));
        let (delay, repeat) = if arrow { (STEPPER_DELAY_MS, STEPPER_REPEAT_MS) } else { (PAGE_DELAY_MS, PAGE_REPEAT_MS) };
        self.arm_timer(delay, repeat);
        self.scroll(step);
    }

    fn arm_timer(self: &Rc<Self>, ms: u64, repeat: u64) {
        let Some(svc) = self.widget().and_then(|w| w.timer_event_runtime().ok().flatten())
            .and_then(|rt| rt.timing_service()).and_then(|s| s.upgrade()) else { return; };
        let weak = Rc::downgrade(self);
        self.timer.replace(svc.timeout_full(crate::context::DEFAULT_IDLE_PRIORITY, ms, move || {
            if let Some(s) = weak.upgrade() { s.timer_fired(repeat); }
        }).ok());
    }

    fn timer_fired(self: &Rc<Self>, repeat: u64) {
        drop(self.timer.take());
        let step = self.step.get();
        if step == RangeAction::None { return; }
        self.scroll(step);
        if self.step.get() != RangeAction::None && self.timer.borrow().is_none() {
            self.arm_timer(repeat, repeat);
        }
    }

    fn pressed(self: &Rc<Self>, x: f64, y: f64) {
        let (Some(w), Some(press)) = (self.widget(), self.gesture(|g| &g.press)) else { return; };
        if !w.has_focus() { let _ = w.grab_focus(); }
        let btn = press.get_current_button();
        let ev = press.get_last_event(press.get_current_sequence());
        let shift = ev.as_ref().and_then(GdkEvent::get_state).is_some_and(|s| s & SHIFT_MASK != 0);
        let touch = ev.as_ref().and_then(GdkEvent::get_source_device)
            .is_some_and(|d| d.get_source() == crate::gdk_device::GdkInputSource::Touchscreen);
        self.set_pointer(|p| { p.mouse = Some((x, y)); p.grab_button = btn; });
        self.update_mouse_location();
        let loc = self.pointer.get().mouse_location;
        // A track click pages a scrollbar and seeks on a scale. Respect explicit desktop settings.
        let primary_warps = || {
            use crate::settings::{PRIMARY_BUTTON_WARPS_SLIDER_SETTING, SettingSource, SettingValue};
            match w.bound_settings().ok().flatten().and_then(|s| s.observation(PRIMARY_BUTTON_WARPS_SLIDER_SETTING).ok()) {
                Some(pref) if pref.source != SettingSource::Default => matches!(pref.value, SettingValue::Boolean(true)),
                _ => self.target.kind() == RangeInputKind::Scale && crate::settings::DEFAULT_PRIMARY_BUTTON_WARPS_SLIDER,
            }
        };
        let (primary, middle, secondary) = (btn == GDK_BUTTON_PRIMARY, btn == GDK_BUTTON_MIDDLE, btn == GDK_BUTTON_SECONDARY);
        let Some(layout) = self.layout() else { return; };
        if loc == RangeLocation::Slider && secondary {
            let _ = press.set_state(EventSequenceState::Claimed);
            let _ = w.popup_menu();
            return;
        }
        match loc {
            RangeLocation::Slider => {
                if shift { self.update_zoom_state(true); }
                if let Some(s) = layout.slider { self.update_initial_slider_position(x, y, s); }
                self.grab_add(RangeLocation::Slider);
            }
            RangeLocation::Stepper(i) => {
                if !layout.steppers[i].is_some_and(|s| s.sensitive) { return; }
                self.grab_add(RangeLocation::Stepper(i));
                let s = self.scroll_for_grab(&layout);
                if matches!(s, RangeAction::Start | RangeAction::End) { self.scroll(s); }
                else { self.add_step_timer(s); }
            }
            RangeLocation::Trough if touch || (primary && primary_warps() != shift) || (middle && !primary_warps()) => self.warp(&layout, x, y),
            RangeLocation::Trough if primary || middle => { self.trough_click(&layout, x, y); self.add_step_timer(self.scroll_for_grab(&layout)); }
            RangeLocation::Trough if secondary => {
                self.trough_click(&layout, x, y);
                self.add_autoscroll(if self.pointer.get().trough_click_forward { RangeAction::End } else { RangeAction::Start });
            }
            _ => {}
        }
        let grab = self.pointer.get().grab;
        if grab != RangeLocation::None && grab != RangeLocation::Slider { let _ = press.set_state(EventSequenceState::Claimed); }
    }

    fn trough_click(&self, layout: &RangeInputLayout, x: f64, y: f64) {
        let val = self.target.range().map_or(0.0, |r| r.get_value());
        let clicked = self.coord_to_value(layout, self.main_axis(x, y));
        self.set_pointer(|p| p.trough_click_forward = clicked.is_some_and(|c| c > val));
        self.grab_add(RangeLocation::Trough);
    }

    fn warp(&self, layout: &RangeInputLayout, x: f64, y: f64) {
        let h = self.horizontal();
        let len = layout.slider.map_or(0.0, |s| f64::from(if h { s.width() } else { s.height() }));
        let c = self.main_axis(x, y);
        let (Some(hi), Some(lo)) = (self.coord_to_value(layout, c), self.coord_to_value(layout, c - len)) else { return; };
        if let Some(s) = self.target.layout((lo + hi) / 2.0).ok().and_then(|l| l.slider).or(layout.slider) {
            self.update_initial_slider_position(x, y, s);
        }
        self.grab_add(RangeLocation::Slider);
        self.update_slider_position(x, y);
    }

    fn update_initial_slider_position(&self, x: f64, y: f64, slider: PixelRect) {
        let pos = (if self.horizontal() { slider.x() } else { slider.y() } as f64).max(0.0);
        let coord = self.main_axis(x, y);
        self.set_pointer(|p| { p.slide_initial_slider_position = pos; p.slide_initial_coordinate_delta = coord - pos; });
    }

    fn restart_slide(&self) {
        if let Some(s) = self.layout().and_then(|l| l.slider) {
            let orig = if self.horizontal() { s.x() } else { s.y() } as f64;
            self.set_pointer(|p| p.slide_initial_slider_position = orig);
        }
    }

    fn update_slider_position(&self, x: f64, y: f64) {
        let (Some(range), Some(layout)) = (self.target.range(), self.layout()) else { return; };
        let p = self.pointer.get();
        let n = range.adjustment().snapshot();
        let zoom = if p.zoom {
            let trough = f64::from(if self.horizontal() { layout.trough.width() } else { layout.trough.height() });
            let f = (trough / (n.upper - n.lower - n.page_size)).min(1.0);
            if f == 1.0 { SCALE_ZOOM } else { f }
        } else { 1.0 };
        let delta = self.main_axis(x, y) - p.slide_initial_coordinate_delta - p.slide_initial_slider_position;
        let pos = p.slide_initial_slider_position + zoom * delta;
        let (Some(mut val), Some(next)) = (self.coord_to_value(&layout, pos), self.coord_to_value(&layout, pos + 1.0)) else { return; };
        let md = (next - val).abs();
        if let Some(mark) = self.target.snap_values().into_iter().find(|m| (n.value - m).abs() < MARK_APPROACH_LENGTH * md && (val - m).abs() < MARK_SNAP_LENGTH * md) {
            val = mark;
        }
        let _ = range.change_value(RangeAction::Jump, val);
    }

    fn update_autoscroll_mode(&self) {
        let p = self.pointer.get();
        let mut mode = RangeAction::None;
        if let (true, Some(w), Some((x, y))) = (p.zoom, self.widget(), p.mouse) {
            let a = w.allocation();
            let (sz, pos) = if self.horizontal() { (f64::from(a.width), x) } else { (f64::from(a.height), y) };
            let inv = self.target.range().is_some_and(|r| r.get_inverted());
            if pos < SCROLL_EDGE_SIZE { mode = if inv { RangeAction::StepForward } else { RangeAction::StepBackward }; }
            else if pos > sz - SCROLL_EDGE_SIZE { mode = if inv { RangeAction::StepBackward } else { RangeAction::StepForward }; }
        }
        if mode != self.autoscroll_mode.get() {
            if mode == RangeAction::None { self.remove_autoscroll(); } else { self.add_autoscroll(mode); }
        }
    }

    fn drag_begin(&self) {
        if self.pointer.get().grab == RangeLocation::Slider {
            if let Some(d) = self.gesture(|g| &g.drag) { let _ = d.set_state(EventSequenceState::Claimed); }
        }
    }

    fn drag_update(&self, ox: f64, oy: f64) {
        let h = self.horizontal();
        if let Some(a) = self.autoscroll.borrow().as_ref() { let _ = a.set_cross_offset(if h { oy } else { ox }); }
        if self.pointer.get().grab != RangeLocation::Slider { return; }
        let Some(start) = self.gesture(|g| &g.drag).and_then(|d| d.get_start_point()) else { return; };
        let (x, y) = (start.x + ox, start.y + oy);
        self.set_pointer(|p| { p.mouse = Some((x, y)); p.in_drag = true; });
        self.update_autoscroll_mode();
        if self.autoscroll_mode.get() == RangeAction::None { self.update_slider_position(x, y); }
    }

    fn long_pressed(&self) {
        self.update_mouse_location();
        let p = self.pointer.get();
        if !p.in_drag && p.mouse_location == RangeLocation::Slider { self.update_zoom_state(true); }
    }
}

fn contains(r: PixelRect, x: f64, y: f64) -> bool {
    x >= r.x() as f64 && x < r.right() as f64 && y >= r.y() as f64 && y < r.bottom() as f64
}

fn location_at(l: &RangeInputLayout, x: f64, y: f64) -> RangeLocation {
    for (i, s) in l.steppers.iter().enumerate() {
        if s.is_some_and(|s| contains(s.bounds, x, y)) { return RangeLocation::Stepper(i); }
    }
    if l.slider_border.is_some_and(|s| contains(s, x, y)) { return RangeLocation::Slider; }
    let trace = l.slider_border.map_or(l.trough, |s| {
        let (rx, ry) = (l.trough.x().min(s.x()), l.trough.y().min(s.y()));
        let (rr, rb) = (l.trough.right().max(s.right()), l.trough.bottom().max(s.bottom()));
        PixelRect::new(rx, ry, u32::try_from(rr - rx).unwrap_or(u32::MAX), u32::try_from(rb - ry).unwrap_or(u32::MAX)).unwrap_or(l.trough)
    });
    if contains(trace, x, y) { RangeLocation::Trough }
    else if contains(l.bounds, x, y) { RangeLocation::Widget }
    else { RangeLocation::None }
}

pub(crate) fn scrollbar_unit(n: crate::adjustment::AdjustmentSnapshot) -> f64 {
    if n.page_size > 0.0 {
        n.page_size.powf(WHEEL_EXPONENT).min(n.page_size / WHEEL_PAGE_DIVISOR)
    } else {
        n.step_increment
    }
}

fn wheel_delta(range: &RangeModel, kind: RangeInputKind, ev: &GdkEvent) -> f64 {
    let n = range.adjustment().snapshot();
    let unit = match kind {
        RangeInputKind::Scrollbar => scrollbar_unit(n),
        RangeInputKind::Scale => n.page_increment,
    };
    let h_range = range.get_orientation() == BoxOrientation::Horizontal;
    let (delta, h_move) = if let Some(d) = ev.get_scroll_deltas() {
        if d.x != 0.0 && h_range { (d.x * unit, true) } else { (d.y * unit, false) }
    } else if let Some(dir) = ev.get_scroll_direction() {
        let h = matches!(dir, GdkScrollDirection::Left | GdkScrollDirection::Right);
        let back = matches!(dir, GdkScrollDirection::Up | GdkScrollDirection::Left);
        (if back { -unit } else { unit }, h)
    } else { (0.0, false) };
    if range.get_inverted() && h_range == h_move { -delta } else { delta }
}
