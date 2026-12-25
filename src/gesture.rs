//! Pointer/touch gesture recognizers, sequence groups, and gesture signal dispatch.

use crate::box_layout::BoxOrientation;
use crate::context::{MainLoop, RuntimeTimer, RuntimeTimingService, WeakRuntimeTimingService};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ControllerError, EventController, EventControllerClass, WeakEventController};
use crate::gdk_device::{GdkAxisUse, GdkDevice, GdkDeviceTool, GdkDeviceWindow, GdkInputSource};
use crate::gdk_event::{
    GDK_BUTTON1_MASK, GdkEvent, GdkEventMask, GdkEventPayload, GdkEventPoint, GdkEventSequence,
    GdkEventType, GdkTouchpadPhase,
};
use crate::geometry::GdkRectangle;
use crate::signal::{HandlerId, Signal};
use crate::widget::WidgetState;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

pub(crate) const GESTURE_HISTORY_MILLISECONDS: u32 = 150;
pub const DEFAULT_LONG_PRESS_MILLISECONDS: u32 = crate::settings::DEFAULT_LONG_PRESS_MILLISECONDS;
pub(crate) const DEFAULT_MULTI_PRESS_MILLISECONDS: u32 = crate::settings::DEFAULT_DOUBLE_CLICK_MILLISECONDS;
pub const DEFAULT_GESTURE_DISTANCE: f64 = crate::settings::DEFAULT_DOUBLE_CLICK_DISTANCE as f64;
pub(crate) const MIN_LONG_PRESS_DELAY_FACTOR: f64 = 0.5;
pub(crate) const MAX_LONG_PRESS_DELAY_FACTOR: f64 = 2.0;
pub(crate) const DEFAULT_LONG_PRESS_DELAY_FACTOR: f64 = 1.0;
pub const GESTURE_ANY_BUTTON: u32 = 0;

type Sequence = Option<GdkEventSequence>;
type ClassResult = Result<(), ControllerError>;

fn invalid_event() -> ControllerError {
    ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: invalid event")
}
fn missing_coords() -> ControllerError {
    ToolkitError::new(ErrorDomain::Input, ErrorKind::NotFound, "controller: missing coordinates")
}
fn wrong_prop() -> ControllerError {
    ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidProperty, "controller: wrong property")
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum EventSequenceState { #[default] None, Claimed, Denied }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GestureKind { Basic, Single, Drag, Pan, Rotate, Zoom, Swipe, MultiPress, LongPress, Stylus }

fn gesture_event_mask(kind: GestureKind, touch_only: bool) -> GdkEventMask {
    if matches!(kind, GestureKind::Basic | GestureKind::Rotate | GestureKind::Zoom) {
        GdkEventMask::TOUCH.union(GdkEventMask::TOUCHPAD_GESTURE)
    } else if touch_only {
        GdkEventMask::TOUCH
    } else {
        GdkEventMask::TOUCH.union(GdkEventMask::BUTTON_PRESS).union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::BUTTON_MOTION)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GestureSequenceChange { pub sequence: Option<GdkEventSequence>, pub state: EventSequenceState }

#[derive(Clone, Copy, Debug)]
pub struct GestureAngle { pub angle: f64, pub delta: f64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GesturePanDirection { Left, Right, Up, Down }

#[derive(Clone, Copy, Debug)]
pub struct GesturePanEvent { pub direction: GesturePanDirection, pub offset: f64 }

#[derive(Clone, Copy, Debug)]
pub struct GesturePress { pub count: u32, pub position: GdkEventPoint }

#[derive(Clone)]
pub enum GestureProperty {
    Bool(bool), Button(u32), Points(usize), Window(Option<GdkDeviceWindow>),
    Orientation(BoxOrientation), DelayFactor(f64),
}

struct GesturePoint {
    sequence: Sequence,
    event: GdkEvent,
    position: GdkEventPoint,
    state: EventSequenceState,
    ending: bool,
    touchpad_fingers: Option<usize>,
}

impl GesturePoint {
    fn live(&self) -> bool { !self.ending && self.state != EventSequenceState::Denied }
    fn present(&self) -> bool {
        self.state != EventSequenceState::Denied
            && !matches!(self.event.get_event_type(), GdkEventType::TouchEnd | GdkEventType::ButtonRelease)
    }
}

struct GestureState {
    points: Vec<GesturePoint>,
    last_sequence: Sequence,
    device: Option<GdkDevice>,
    window: Option<GdkDeviceWindow>,
    filter_window: Option<GdkDeviceWindow>,
    recognized: bool,
    origin: GdkEventPoint,
    manual_coordinates: bool,
    touchpad_delta: GdkEventPoint,
    button: u32,
    current_button: u32,
    current_sequence: Sequence,
    touch_only: bool,
    exclusive: bool,
    orientation: BoxOrientation,
    panning: bool,
    start: GdkEventPoint,
    last: GdkEventPoint,
    initial_distance: f64,
    initial_angle: f64,
    touchpad_scale: f64,
    touchpad_angle: f64,
    history: VecDeque<(u32, GdkEventPoint)>,
    deadline: Option<u32>,
    delay_factor: f64,
    long_press_triggered: bool,
    long_press_cancelled: bool,
    multi_deadline: Option<u32>,
    multi_device: Option<crate::gdk_device::WeakGdkDevice>,
    multi_button: u32,
    press_release_count: u32,
    press_count: u32,
    last_press_position: GdkEventPoint,
    press_area: Option<GdkRectangle>,
}

impl GestureState {
    fn new(orientation: BoxOrientation) -> Self {
        Self {
            points: Vec::new(), last_sequence: None, device: None, window: None, filter_window: None,
            recognized: false, origin: GdkEventPoint::default(), manual_coordinates: false,
            touchpad_delta: GdkEventPoint::default(), button: 1, current_button: 0, current_sequence: None,
            touch_only: false, exclusive: false, orientation, panning: false,
            start: GdkEventPoint::default(), last: GdkEventPoint::default(),
            initial_distance: 0.0, initial_angle: 0.0, touchpad_scale: 1.0, touchpad_angle: 0.0,
            history: VecDeque::new(), deadline: None, delay_factor: DEFAULT_LONG_PRESS_DELAY_FACTOR,
            long_press_triggered: false, long_press_cancelled: false, multi_deadline: None,
            multi_device: None, multi_button: 0, press_release_count: 0, press_count: 0,
            last_press_position: GdkEventPoint::default(), press_area: None,
        }
    }
    fn point(&self, sequence: Sequence) -> Option<&GesturePoint> {
        self.points.iter().find(|p| p.sequence == sequence)
    }
}

struct GestureGroup { members: RefCell<Vec<Weak<GestureInner>>> }

struct GestureSignal<T> { ordinary: Signal<T>, after: Signal<T> }
impl<T> Default for GestureSignal<T> {
    fn default() -> Self { Self { ordinary: Signal::new(), after: Signal::new() } }
}

#[derive(Default)]
struct GestureTiming {
    service: RefCell<Option<WeakRuntimeTimingService>>,
    owned: RefCell<Option<RuntimeTimingService>>,
    timer: RefCell<Option<RuntimeTimer>>,
}
impl GestureTiming {
    fn cancel(&self) { drop(self.timer.take()); }
}

struct GestureInner {
    kind: GestureKind,
    n_points: usize,
    controller: RefCell<Option<WeakEventController>>,
    group: RefCell<Rc<GestureGroup>>,
    state: RefCell<GestureState>,
    signals: GestureSignals,
    emissions: RefCell<Vec<(GestureSignalKind, Rc<Cell<bool>>)>>,
    timing: GestureTiming,
}

#[derive(Clone)]
pub struct Gesture { inner: Rc<GestureInner>, controller: EventController }

#[derive(Clone)]
pub struct WeakGesture { inner: Weak<GestureInner>, controller: WeakEventController }

impl WeakGesture {
    pub fn upgrade(&self) -> Option<Gesture> {
        Some(Gesture { inner: self.inner.upgrade()?, controller: self.controller.upgrade()? })
    }
}

struct GestureHandler(Rc<GestureInner>);

impl GestureHandler {
    fn gesture(&self, controller: &EventController) -> Gesture {
        Gesture { inner: self.0.clone(), controller: controller.clone() }
    }
}

impl EventControllerClass for GestureHandler {
    fn set_runtime_timing(&self, controller: &EventController, service: WeakRuntimeTimingService) -> ClassResult {
        self.gesture(controller).bind_runtime_timing(service);
        Ok(())
    }

    fn filter_event(&self, _controller: &EventController, event: &GdkEvent) -> bool {
        let wrong = |f: &i8| usize::try_from(*f).ok() != Some(self.0.n_points);
        match event.payload() {
            GdkEventPayload::TouchpadSwipe { fingers, .. } => {
                !matches!(self.0.kind, GestureKind::Drag | GestureKind::Pan | GestureKind::Swipe) || wrong(fingers)
            }
            GdkEventPayload::TouchpadPinch { fingers, .. } => {
                !matches!(self.0.kind, GestureKind::Rotate | GestureKind::Zoom) || wrong(fingers)
            }
            _ => false,
        }
    }

    fn handle_event(&self, controller: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        self.gesture(controller).process(event)
    }

    fn reset(&self, controller: &EventController) -> ClassResult {
        self.gesture(controller).reset_sequences()
    }

    fn widget_destroyed(&self, _controller: &EventController) {
        self.0.timing.cancel();
        let mut s = self.0.state.borrow_mut();
        s.deadline = None;
        s.multi_deadline = None;
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> { Some(self) }
}

impl Gesture {
    fn construct(widget: &WidgetState, kind: GestureKind, n_points: usize, orientation: BoxOrientation) -> Result<Self, ControllerError> {
        if n_points == 0 { return Err(invalid_event()); }
        let n_points = if matches!(kind, GestureKind::Rotate | GestureKind::Zoom) { 2 } else { n_points };
        let group = Rc::new(GestureGroup { members: RefCell::new(Vec::new()) });
        let inner = Rc::new(GestureInner {
            kind, n_points,
            controller: RefCell::new(None),
            group: RefCell::new(group.clone()),
            state: RefCell::new(GestureState::new(orientation)),
            signals: GestureSignals::default(),
            emissions: RefCell::new(Vec::new()),
            timing: GestureTiming::default(),
        });
        group.members.borrow_mut().push(Rc::downgrade(&inner));
        let controller = EventController::with_class_mask(widget, Rc::new(GestureHandler(inner.clone())), gesture_event_mask(kind, false))?;
        inner.controller.replace(Some(controller.downgrade()));
        Ok(Self { inner, controller })
    }

    pub fn new(widget: &WidgetState, n_points: usize) -> Result<Self, ControllerError> {
        Self::construct(widget, GestureKind::Basic, n_points, BoxOrientation::Horizontal)
    }

    pub fn controller(&self) -> EventController { self.controller.clone() }
    pub fn downgrade(&self) -> WeakGesture { WeakGesture { inner: Rc::downgrade(&self.inner), controller: self.controller.downgrade() } }
    pub fn kind(&self) -> GestureKind { self.inner.kind }
    pub fn n_points(&self) -> usize { self.inner.n_points }

    fn widget(&self) -> Result<WidgetState, ControllerError> {
        self.controller.get_widget().ok_or_else(|| ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: expired"))
    }
    fn notify(&self, name: &str) { self.inner.signals.property.emit(&name.to_owned()); }

    pub fn get_property(&self, name: &str) -> Result<GestureProperty, ControllerError> {
        Ok(match name {
            "n-points" => GestureProperty::Points(self.n_points()),
            "window" => GestureProperty::Window(self.get_window()),
            "button" => GestureProperty::Button(self.get_button()),
            "exclusive" => GestureProperty::Bool(self.get_exclusive()),
            "touch-only" => GestureProperty::Bool(self.get_touch_only()),
            "orientation" => GestureProperty::Orientation(self.get_orientation()),
            "delay-factor" => GestureProperty::DelayFactor(self.delay_factor()),
            _ => return Err(wrong_prop()),
        })
    }

    pub fn set_property(&self, name: &str, value: GestureProperty) -> ClassResult {
        match (name, value) {
            ("window", GestureProperty::Window(w)) => return self.set_window_value(w.as_ref(), true),
            ("button", GestureProperty::Button(b)) => self.set_button(b),
            ("exclusive", GestureProperty::Bool(v)) => self.set_exclusive(v),
            ("touch-only", GestureProperty::Bool(v)) => self.set_touch_only(v),
            ("orientation", GestureProperty::Orientation(v)) => self.set_orientation(v),
            ("delay-factor", GestureProperty::DelayFactor(v)) => {
                let unchanged = self.delay_factor() == v;
                self.set_delay_factor(v)?;
                if unchanged { self.notify("delay-factor"); }
                return Ok(());
            }
            _ => return Err(wrong_prop()),
        }
        Ok(())
    }

    pub fn get_device(&self) -> Option<GdkDevice> { self.inner.state.borrow().device.clone() }
    pub fn get_window(&self) -> Option<GdkDeviceWindow> { self.inner.state.borrow().filter_window.clone() }
    pub fn set_window(&self, window: Option<&GdkDeviceWindow>) -> ClassResult { self.set_window_value(window, false) }

    fn set_window_value(&self, window: Option<&GdkDeviceWindow>, always_notify: bool) -> ClassResult {
        let widget = self.widget()?;
        if let Some(w) = window {
            if !window_registered_to(&widget, w)? { return Err(invalid_event()); }
        }
        if self.get_window().as_ref() == window {
            if !always_notify { return Ok(()); }
        } else {
            self.inner.state.borrow_mut().filter_window = window.cloned();
        }
        self.notify("window");
        Ok(())
    }

    pub fn set_coordinate_origin(&self, origin: GdkEventPoint) -> ClassResult {
        if !finite(origin) { return Err(invalid_event()); }
        let mut s = self.inner.state.borrow_mut();
        s.origin = origin;
        s.manual_coordinates = true;
        Ok(())
    }

    pub fn get_last_updated_sequence(&self) -> Sequence { self.inner.state.borrow().last_sequence }
    pub fn get_last_event(&self, seq: Sequence) -> Option<GdkEvent> { self.inner.state.borrow().point(seq).map(|p| p.event.copy()) }
    pub(crate) fn get_point(&self, seq: Sequence) -> Option<GdkEventPoint> { self.inner.state.borrow().point(seq).map(|p| p.position) }
    pub fn get_sequence_state(&self, seq: Sequence) -> EventSequenceState {
        self.inner.state.borrow().point(seq).map_or(EventSequenceState::None, |p| p.state)
    }
    pub fn handles_sequence(&self, seq: Sequence) -> bool {
        self.inner.state.borrow().point(seq).is_some_and(|p| p.state != EventSequenceState::Denied)
    }
    pub fn is_active(&self) -> bool {
        self.inner.state.borrow().points.iter().any(|p| p.live() && p.touchpad_fingers.unwrap_or(1) != 0)
    }
    pub fn is_recognized(&self) -> bool { self.inner.state.borrow().recognized }

    pub fn get_bounding_box(&self) -> Result<Option<GdkRectangle>, ControllerError> {
        let state = self.inner.state.borrow();
        let mut pts = state.points.iter().filter(|p| p.present()).filter_map(|p| p.event.get_coords());
        let Some(first) = pts.next() else { return Ok(None); };
        let (mut l, mut t, mut r, mut b) = (first.x, first.y, first.x, first.y);
        for p in pts { l = l.min(p.x); t = t.min(p.y); r = r.max(p.x); b = b.max(p.y); }
        if [l, t, r - l, b - t].iter().any(|v| !v.is_finite() || *v < f64::from(i32::MIN) || *v > f64::from(i32::MAX)) {
            return Err(invalid_event());
        }
        Ok(Some(GdkRectangle { x: l as i32, y: t as i32, width: (r - l) as i32, height: (b - t) as i32 }))
    }

    pub fn get_bounding_box_center(&self) -> Result<Option<GdkEventPoint>, ControllerError> {
        let seq = self.get_last_updated_sequence();
        if self.get_last_event(seq).is_some_and(|e| matches!(e.payload(), GdkEventPayload::TouchpadSwipe { .. } | GdkEventPayload::TouchpadPinch { .. })) {
            return Ok(self.get_point(seq));
        }
        Ok(self.get_bounding_box()?.map(|r| GdkEventPoint { x: f64::from(r.x) + f64::from(r.width / 2), y: f64::from(r.y) + f64::from(r.height / 2) }))
    }

    pub fn get_group(&self) -> Vec<Gesture> {
        let group = self.inner.group.borrow().clone();
        group.members.borrow().iter().filter_map(Weak::upgrade)
            .filter_map(|inner| {
                let controller = inner.controller.borrow().as_ref()?.upgrade()?;
                Some(Gesture { inner, controller })
            })
            .collect()
    }

    pub fn is_grouped_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner.group.borrow(), &other.inner.group.borrow()) }

    pub fn group(&self, other: &Self) -> ClassResult {
        let widget = self.widget()?;
        if !other.controller.get_widget().is_some_and(|o| widget.shares_state_with(&o)) { return Err(invalid_event()); }
        if self.is_grouped_with(other) { return Ok(()); }
        self.ungroup();
        let group = other.inner.group.borrow().clone();
        {
            let mut members = group.members.borrow_mut();
            members.retain(|m| m.strong_count() != 0);
            let idx = members.iter().position(|m| std::ptr::eq(m.as_ptr(), Rc::as_ptr(&other.inner))).map_or(members.len(), |i| i + 1);
            members.insert(idx, Rc::downgrade(&self.inner));
        }
        self.inner.group.replace(group);
        Ok(())
    }

    pub fn ungroup(&self) {
        let old = self.inner.group.borrow().clone();
        let own = Rc::as_ptr(&self.inner);
        old.members.borrow_mut().retain(|m| m.strong_count() != 0 && !std::ptr::eq(m.as_ptr(), own));
        self.inner.group.replace(Rc::new(GestureGroup { members: RefCell::new(vec![Rc::downgrade(&self.inner)]) }));
    }

    pub fn set_sequence_state(&self, seq: Sequence, next: EventSequenceState) -> Result<bool, ControllerError> {
        self.change_state(seq, next, true)
    }

    fn widget_gestures(widget: &WidgetState) -> Vec<Self> {
        widget.event_controllers().iter()
            .filter_map(|c| c.class_any()?.downcast_ref::<GestureHandler>().map(|h| h.gesture(c)))
            .collect()
    }

    fn widget_state_changed(&self, seq: Sequence, next: EventSequenceState) -> ClassResult {
        let Some(widget) = self.controller.get_widget() else { return Ok(()); };
        for g in Self::widget_gestures(&widget) {
            if Rc::ptr_eq(&g.inner, &self.inner) { continue; }
            if self.is_grouped_with(&g) {
                g.change_state(seq, next, false)?;
            } else if next == EventSequenceState::Claimed && g.get_sequence_state(seq) == EventSequenceState::Claimed {
                g.change_state(seq, EventSequenceState::Denied, false)?;
            }
        }
        if next != EventSequenceState::Claimed { return Ok(()); }
        let last = Self::widget_gestures(&widget).iter().find_map(|g| g.get_last_event(seq));
        let Some(window) = last.as_ref().and_then(GdkEvent::get_window) else { return Ok(()); };
        let (mut current, mut below) = (window_owner(&widget, &window).ok().flatten(), true);
        while let Some(member) = current {
            if member.shares_state_with(&widget) {
                below = false;
            } else if below {
                for g in Self::widget_gestures(&member) {
                    if g.handles_sequence(seq) { g.cancel_sequence(seq)?; }
                }
            } else {
                for g in Self::widget_gestures(&member) {
                    if g.get_sequence_state(seq) == EventSequenceState::Claimed {
                        g.change_state(seq, EventSequenceState::Denied, false)?;
                    }
                }
            }
            current = member.checked_container_parent().ok().flatten();
        }
        Ok(())
    }

    fn change_state(&self, seq: Sequence, next: EventSequenceState, widget_handler: bool) -> Result<bool, ControllerError> {
        {
            let mut state = self.inner.state.borrow_mut();
            let Some(point) = state.points.iter_mut().find(|p| p.sequence == seq) else { return Ok(false); };
            let cur = point.state;
            if cur == next || cur == EventSequenceState::Denied || (next == EventSequenceState::None && cur != EventSequenceState::None) {
                return Ok(false);
            }
            point.state = next;
        }
        if widget_handler { self.widget_state_changed(seq, next)?; }
        self.emit_sequence(&GestureSequenceChange { sequence: seq, state: next })?;
        if next == EventSequenceState::Denied { self.check_recognition(seq)?; }
        Ok(true)
    }

    pub fn set_state(&self, state: EventSequenceState) -> Result<bool, ControllerError> {
        let mut changed = false;
        for seq in self.sequences() { changed |= self.set_sequence_state(seq, state)?; }
        Ok(changed)
    }

    fn sequences(&self) -> Vec<Sequence> { self.inner.state.borrow().points.iter().map(|p| p.sequence).collect() }

    fn reset_sequences(&self) -> ClassResult {
        if self.kind() == GestureKind::MultiPress { self.multi_press_stop()?; }
        for seq in self.sequences() { self.cancel_sequence(seq)?; }
        Ok(())
    }

    fn matching_points(&self) -> bool {
        let s = self.inner.state.borrow();
        let f = |p: &GesturePoint| p.touchpad_fingers.unwrap_or(1);
        s.points.iter().map(f).sum::<usize>() == self.n_points()
            && s.points.iter().filter(|p| p.live()).map(f).sum::<usize>() == self.n_points()
    }

    fn check_recognition(&self, seq: Sequence) -> ClassResult {
        let (matching, recognized) = (self.matching_points(), self.is_recognized());
        if recognized && !matching {
            self.set_recognized(false, seq)?;
        } else if !recognized && matching && self.check_default() {
            self.set_recognized(true, seq)?;
        }
        Ok(())
    }

    fn set_recognized(&self, recognized: bool, seq: Sequence) -> ClassResult {
        self.inner.state.borrow_mut().recognized = recognized;
        if recognized { self.emit_begin(&seq) } else { self.emit_end(&seq) }
    }

    fn drag_sequence(&self, seq: Sequence) -> Sequence {
        if matches!(self.kind(), GestureKind::Drag | GestureKind::Pan) { self.get_current_sequence() } else { seq }
    }

    fn begin_default(&self, seq: Sequence) -> ClassResult {
        if !self.is_recognized() { return Ok(()); }
        self.begin_kind(self.drag_sequence(seq))
    }

    fn update_default(&self, seq: Sequence) -> ClassResult {
        if self.is_recognized() && self.handles_sequence(seq) {
            self.update_kind(seq)
        } else if matches!(self.kind(), GestureKind::Drag | GestureKind::Pan) && self.get_point(seq).is_none() {
            let offset = {
                let s = self.inner.state.borrow();
                GdkEventPoint { x: s.last.x - s.start.x, y: s.last.y - s.start.y }
            };
            self.emit_drag_update(&offset)
        } else { Ok(()) }
    }

    fn end_default(&self, seq: Sequence) -> ClassResult { self.end_kind(self.drag_sequence(seq)) }

    fn cancel_default(&self, seq: Sequence) -> ClassResult {
        match self.kind() {
            GestureKind::LongPress => self.long_press_end()?,
            GestureKind::MultiPress => self.multi_press_stop()?,
            _ => {}
        }
        let mut s = self.inner.state.borrow_mut();
        if s.current_sequence == seq { s.current_button = 0; }
        Ok(())
    }

    fn single_filter(&self, event: &GdkEvent) -> Result<bool, ControllerError> {
        if matches!(event.payload(), GdkEventPayload::TouchpadSwipe { .. })
            || matches!(self.kind(), GestureKind::Basic | GestureKind::Rotate | GestureKind::Zoom) {
            return Ok(true);
        }
        let Some(device) = event.get_source_device() else { return Ok(false); };
        let state = self.inner.state.borrow();
        let not_touch = state.touch_only && device.get_source() != GdkInputSource::Touchscreen;
        let mut button = match event.payload() {
            GdkEventPayload::Touch { emulating_pointer, .. } => {
                if state.exclusive && !emulating_pointer { return Ok(false); }
                1
            }
            GdkEventPayload::Button { .. } | GdkEventPayload::Motion { .. } if not_touch => return Ok(false),
            GdkEventPayload::Button { button, .. } => *button,
            GdkEventPayload::Motion { pointer, .. } => {
                let pressed = |b: u32| pointer.state & (GDK_BUTTON1_MASK << (b - 1)) != 0;
                if state.current_button > 0 && state.current_button <= 5 && pressed(state.current_button) {
                    state.current_button
                } else if state.current_button == 0 {
                    (1..=3).find(|b| pressed(*b)).unwrap_or(0)
                } else { 0 }
            }
            GdkEventPayload::GrabBroken { .. } => return Ok(true),
            _ => return Ok(false),
        };
        if event.get_event_type() == GdkEventType::TouchCancel { button = 1; }
        let accepted = button != 0 && (state.button == 0 || state.button == button) && (state.current_button == 0 || state.current_button == button);
        drop(state);
        if !accepted {
            if self.is_active() { self.reset_sequences()?; }
            return Ok(false);
        }
        if matches!(event.get_event_type(), GdkEventType::ButtonPress | GdkEventType::TouchBegin | GdkEventType::MotionNotify | GdkEventType::TouchUpdate) {
            let mut s = self.inner.state.borrow_mut();
            if !s.points.iter().any(GesturePoint::live) { s.current_sequence = event.get_event_sequence(); }
            s.current_button = button;
        }
        Ok(true)
    }

    fn process(&self, event: &GdkEvent) -> Result<bool, ControllerError> {
        if self.kind() == GestureKind::Stylus { self.process_stylus(event) } else { self.process_sequence(event) }
    }

    fn process_sequence(&self, event: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(device) = event.get_device() else { return Ok(false); };
        if !self.single_filter(event)? { return Ok(false); }
        let seq = event.get_event_sequence();
        match event.get_event_type() {
            GdkEventType::GrabBroken => { self.reset_sequences()?; return Ok(false); }
            GdkEventType::TouchCancel => { self.cancel_sequence(seq)?; return Ok(false); }
            _ => {}
        }
        let phase = match event.get_event_type() {
            GdkEventType::ButtonPress | GdkEventType::TouchBegin => GdkTouchpadPhase::Begin,
            GdkEventType::ButtonRelease | GdkEventType::TouchEnd => GdkTouchpadPhase::End,
            GdkEventType::MotionNotify | GdkEventType::TouchUpdate => GdkTouchpadPhase::Update,
            GdkEventType::TouchpadPinch | GdkEventType::TouchpadSwipe => match event.payload() {
                GdkEventPayload::TouchpadPinch { phase, .. } | GdkEventPayload::TouchpadSwipe { phase, .. } => *phase,
                _ => return Ok(false),
            },
            _ => return Ok(false),
        };
        if phase == GdkTouchpadPhase::Cancel { self.cancel_sequence(seq)?; return Ok(false); }
        let raw = event.get_coords().ok_or_else(invalid_event)?;
        if !finite(raw) { return Err(invalid_event()); }
        if event.get_event_type() == GdkEventType::MotionNotify && event.get_state().unwrap_or(0) & (GDK_BUTTON1_MASK * 0b11111) == 0 {
            return Ok(false);
        }
        let widget = self.widget()?;
        let coordinates = widget.event_coordinates()?;
        let window = match (&coordinates, event.get_window()) {
            (Some(c), Some(w)) => Some(c.widget_window(&w, &widget)?),
            (_, w) => w,
        };
        let touchpad = matches!(event.payload(), GdkEventPayload::TouchpadPinch { .. } | GdkEventPayload::TouchpadSwipe { .. });
        let mut state = self.inner.state.borrow_mut();
        let mut position = if let Some(c) = coordinates {
            c.point(event, &widget)?
        } else if state.manual_coordinates {
            GdkEventPoint { x: raw.x - state.origin.x, y: raw.y - state.origin.y }
        } else { return Err(missing_coords()); };
        let tp_delta = match event.payload() {
            GdkEventPayload::TouchpadPinch { delta, .. } | GdkEventPayload::TouchpadSwipe { delta, .. } => match phase {
                GdkTouchpadPhase::Begin => GdkEventPoint::default(),
                GdkTouchpadPhase::Update => GdkEventPoint { x: state.touchpad_delta.x + delta.x, y: state.touchpad_delta.y + delta.y },
                _ => state.touchpad_delta,
            },
            _ => GdkEventPoint::default(),
        };
        position.x += tp_delta.x;
        position.y += tp_delta.y;
        if !finite(position) { return Err(invalid_event()); }
        if state.device.as_ref().is_some_and(|c| *c != device)
            || state.filter_window.as_ref().is_some_and(|f| window.as_ref() != Some(f)) {
            return Ok(false);
        }
        if phase == GdkTouchpadPhase::Begin
            && (state.window.as_ref().is_some_and(|c| window.as_ref() != Some(c))
                || (touchpad && !state.points.is_empty())
                || (!touchpad && state.points.iter().any(|p| p.touchpad_fingers.is_some()))) {
            return Ok(false);
        }
        if state.points.is_empty() { state.device = Some(device); state.window = window; }
        state.touchpad_delta = tp_delta;
        let existing = state.points.iter().position(|p| p.sequence == seq);
        match (phase, existing) {
            (GdkTouchpadPhase::Begin, Some(_)) => return Ok(false),
            (GdkTouchpadPhase::Begin, None) => {
                let fingers = match event.payload() {
                    GdkEventPayload::TouchpadPinch { fingers, .. } | GdkEventPayload::TouchpadSwipe { fingers, .. } => {
                        Some(usize::try_from(*fingers).map_err(|_| invalid_event())?)
                    }
                    _ => None,
                };
                state.points.push(GesturePoint { sequence: seq, event: event.copy(), position, state: EventSequenceState::None, ending: false, touchpad_fingers: fingers });
            }
            (_, Some(i)) => {
                let p = &mut state.points[i];
                p.position = position;
                p.event = event.copy();
                p.ending = phase == GdkTouchpadPhase::End;
            }
            (_, None) => return Ok(false),
        }
        if state.point(seq).is_some_and(|p| p.state != EventSequenceState::Denied) { state.last_sequence = seq; }
        if let GdkEventPayload::TouchpadPinch { angle_delta, scale, .. } = event.payload() {
            match phase {
                GdkTouchpadPhase::Begin | GdkTouchpadPhase::End => state.touchpad_angle = 0.0,
                GdkTouchpadPhase::Update => state.touchpad_angle += angle_delta,
                GdkTouchpadPhase::Cancel => {}
            }
            state.touchpad_scale = *scale;
        }
        drop(state);
        let result = self.check_recognition(seq).and_then(|()| {
            if phase == GdkTouchpadPhase::Update && self.is_recognized() { self.emit_update(&seq)?; }
            Ok(self.get_sequence_state(seq) == EventSequenceState::Claimed)
        });
        if phase == GdkTouchpadPhase::End {
            self.remove_point(seq);
            return result.map(|_| false);
        }
        result
    }

    fn remove_point(&self, seq: Sequence) {
        let mut s = self.inner.state.borrow_mut();
        let Some(i) = s.points.iter().position(|p| p.sequence == seq) else { return; };
        let retired = s.points.remove(i);
        if s.current_sequence == seq { s.current_button = 0; }
        if s.points.is_empty() { s.device = None; s.window = None; }
        drop(s);
        drop(retired);
    }

    fn cancel_sequence(&self, seq: Sequence) -> ClassResult {
        if self.inner.state.borrow().point(seq).is_none() { return Ok(()); }
        let emitted = self.emit_cancel(&seq);
        self.remove_point(seq);
        emitted.and(self.check_recognition(seq))
    }

    fn begin_kind(&self, seq: Sequence) -> ClassResult {
        match self.kind() {
            GestureKind::LongPress => return self.long_press_begin(),
            GestureKind::MultiPress => return self.multi_press_begin(seq),
            _ => {}
        }
        let point = self.get_point(seq).unwrap_or_default();
        let pair = self.pair_measure();
        {
            let mut s = self.inner.state.borrow_mut();
            s.start = point; s.panning = false; s.last = point;
            if self.kind() != GestureKind::Swipe { s.history.clear(); }
            s.initial_distance = pair.map_or(0.0, |p| p.0);
            s.initial_angle = pair.map_or(0.0, |p| p.1);
        }
        if matches!(self.kind(), GestureKind::Drag | GestureKind::Pan) { self.emit_drag_begin(&point) } else { Ok(()) }
    }

    fn track(&self, point: GdkEventPoint) -> GdkEventPoint {
        let mut s = self.inner.state.borrow_mut();
        s.last = point;
        GdkEventPoint { x: point.x - s.start.x, y: point.y - s.start.y }
    }

    fn update_kind(&self, seq: Sequence) -> ClassResult {
        let point = self.get_point(seq).unwrap_or_default();
        let offset = self.track(point);
        match self.kind() {
            GestureKind::Swipe => self.append_swipe_event(seq),
            GestureKind::Drag | GestureKind::Pan => self.emit_drag_update(&offset),
            GestureKind::Rotate => {
                let angle = self.pair_measure().map_or(0.0, |p| p.1);
                let mut delta = self.get_angle_delta();
                if delta < 0.0 { delta += std::f64::consts::TAU; }
                self.emit_angle_changed(&GestureAngle { angle, delta })
            }
            GestureKind::Zoom => {
                if self.pair_measure().map_or(0.0, |p| p.0) == 0.0 || self.inner.state.borrow().initial_distance == 0.0 {
                    return Ok(());
                }
                self.emit_scale_changed(&self.get_scale_delta())
            }
            GestureKind::LongPress => self.long_press_update(self.get_current_sequence()),
            GestureKind::MultiPress if !self.multi_press_within(point)? => self.multi_press_stop(),
            _ => Ok(()),
        }
    }

    fn drag_update_default(&self, offset: &GdkEventPoint) -> ClassResult {
        if self.kind() != GestureKind::Pan { return Ok(()); }
        if !finite(*offset) { return Err(invalid_event()); }
        let (orientation, panning) = { let s = self.inner.state.borrow(); (s.orientation, s.panning) };
        if !panning {
            let guessed = if offset.x.abs() > offset.y.abs() * 2.0 { BoxOrientation::Horizontal }
                else if offset.y.abs() > offset.x.abs() * 2.0 { BoxOrientation::Vertical }
                else { return Ok(()); };
            if guessed != orientation { self.set_state(EventSequenceState::Denied)?; return Ok(()); }
            self.inner.state.borrow_mut().panning = true;
        }
        let amount = if orientation == BoxOrientation::Horizontal { offset.x } else { offset.y };
        let direction = match (orientation, amount > 0.0) {
            (BoxOrientation::Horizontal, true) => GesturePanDirection::Right,
            (BoxOrientation::Horizontal, false) => GesturePanDirection::Left,
            (BoxOrientation::Vertical, true) => GesturePanDirection::Down,
            (BoxOrientation::Vertical, false) => GesturePanDirection::Up,
        };
        self.emit_pan(&GesturePanEvent { direction, offset: amount.abs() })
    }

    fn drag_end_default(&self, _offset: &GdkEventPoint) -> ClassResult {
        if self.kind() == GestureKind::Pan { self.inner.state.borrow_mut().panning = false; }
        Ok(())
    }

    fn end_kind(&self, seq: Sequence) -> ClassResult {
        let last = self.inner.state.borrow().last;
        let offset = self.track(self.get_point(seq).unwrap_or(last));
        match self.kind() {
            GestureKind::Drag | GestureKind::Pan => self.emit_drag_end(&offset),
            GestureKind::Swipe => {
                if self.get_sequence_state(self.get_current_sequence()) == EventSequenceState::Denied || self.is_active() {
                    return Ok(());
                }
                self.append_swipe_event(seq)?;
                let emitted = self.emit_swipe(&self.velocity());
                self.inner.state.borrow_mut().history.clear();
                emitted
            }
            GestureKind::MultiPress => self.multi_press_end(),
            GestureKind::LongPress => self.long_press_end(),
            _ => Ok(()),
        }
    }

    fn pair_measure(&self) -> Option<(f64, f64)> {
        let s = self.inner.state.borrow();
        if s.points.iter().any(|p| p.touchpad_fingers.is_some()) { return Some((s.touchpad_scale, s.touchpad_angle)); }
        let mut pts = s.points.iter().filter(|p| p.live()).map(|p| p.position);
        let (a, b) = (pts.next()?, pts.next()?);
        let (x, y) = (a.x - b.x, a.y - b.y);
        Some((x.hypot(y), (std::f64::consts::TAU - x.atan2(y)) % std::f64::consts::TAU))
    }

    pub fn get_angle_delta(&self) -> f64 {
        if !self.is_recognized() { return 0.0; }
        self.pair_measure().map_or(0.0, |p| p.1 - self.inner.state.borrow().initial_angle)
    }
    pub fn get_scale_delta(&self) -> f64 {
        if !self.is_recognized() { return 1.0; }
        self.pair_measure().map_or(1.0, |p| p.0 / self.inner.state.borrow().initial_distance)
    }

    fn append_swipe_event(&self, seq: Sequence) -> ClassResult {
        let time = self.get_last_event(seq).map_or(0, |e| e.get_time());
        let p = self.get_point(seq).ok_or_else(invalid_event)?;
        let int_coord = |v: f64| {
            let v = v.trunc();
            (v.is_finite() && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v)).then_some(v).ok_or_else(invalid_event)
        };
        let point = GdkEventPoint { x: int_coord(p.x)?, y: int_coord(p.y)? };
        let mut s = self.inner.state.borrow_mut();
        clear_swipe_backlog(&mut s.history, time);
        s.history.push_back((time, point));
        Ok(())
    }

    fn velocity(&self) -> GdkEventPoint {
        let time = self.get_last_event(self.get_current_sequence()).map_or(0, |e| e.get_time());
        let mut s = self.inner.state.borrow_mut();
        clear_swipe_backlog(&mut s.history, time);
        let Some((first, last)) = s.history.front().zip(s.history.back()) else { return GdkEventPoint::default(); };
        let elapsed = last.0.wrapping_sub(first.0);
        if elapsed == 0 { return GdkEventPoint::default(); }
        GdkEventPoint { x: (last.1.x - first.1.x) * 1000.0 / f64::from(elapsed), y: (last.1.y - first.1.y) * 1000.0 / f64::from(elapsed) }
    }

    pub fn get_velocity(&self) -> Option<GdkEventPoint> {
        (self.kind() == GestureKind::Swipe && self.is_recognized()).then(|| self.velocity())
    }
    pub fn get_start_point(&self) -> Option<GdkEventPoint> {
        self.handles_sequence(self.get_current_sequence()).then(|| self.inner.state.borrow().start)
    }
    pub fn get_offset(&self) -> Option<GdkEventPoint> {
        self.handles_sequence(self.get_current_sequence()).then(|| {
            let s = self.inner.state.borrow();
            GdkEventPoint { x: s.last.x - s.start.x, y: s.last.y - s.start.y }
        })
    }

    pub fn get_button(&self) -> u32 { self.inner.state.borrow().button }
    pub fn get_current_button(&self) -> u32 { self.inner.state.borrow().current_button }
    pub fn get_current_sequence(&self) -> Sequence { self.inner.state.borrow().current_sequence }
    pub fn get_exclusive(&self) -> bool { self.inner.state.borrow().exclusive }
    pub fn get_touch_only(&self) -> bool { self.inner.state.borrow().touch_only }
    pub fn get_orientation(&self) -> BoxOrientation { self.inner.state.borrow().orientation }
    pub fn get_area(&self) -> Option<GdkRectangle> { self.inner.state.borrow().press_area }
    pub fn set_area(&self, area: Option<GdkRectangle>) { self.inner.state.borrow_mut().press_area = area; }
    pub fn delay_factor(&self) -> f64 { self.inner.state.borrow().delay_factor }

    fn set_field<V: PartialEq>(&self, name: &str, value: V, field: fn(&mut GestureState) -> &mut V) {
        let changed = {
            let mut s = self.inner.state.borrow_mut();
            let slot = field(&mut s);
            let changed = *slot != value;
            *slot = value;
            changed
        };
        if changed { self.notify(name); }
    }

    pub fn set_button(&self, button: u32) { self.set_field("button", button, |s| &mut s.button); }
    pub fn set_exclusive(&self, exclusive: bool) { self.set_field("exclusive", exclusive, |s| &mut s.exclusive); }
    pub fn set_orientation(&self, orientation: BoxOrientation) { self.set_field("orientation", orientation, |s| &mut s.orientation); }
    pub fn set_touch_only(&self, touch_only: bool) {
        if self.get_touch_only() != touch_only { self.controller.set_event_mask(gesture_event_mask(self.kind(), touch_only)); }
        self.set_field("touch-only", touch_only, |s| &mut s.touch_only);
    }
    pub fn set_delay_factor(&self, factor: f64) -> ClassResult {
        if !(MIN_LONG_PRESS_DELAY_FACTOR..=MAX_LONG_PRESS_DELAY_FACTOR).contains(&factor) { return Err(invalid_event()); }
        self.set_field("delay-factor", factor, |s| &mut s.delay_factor);
        Ok(())
    }

    pub fn advance_time(&self, time: u32) -> ClassResult {
        let due = {
            let s = self.inner.state.borrow();
            let dl = if self.kind() == GestureKind::MultiPress { s.multi_deadline } else { s.deadline };
            dl.is_some_and(|d| time.wrapping_sub(d) < (1_u32 << 31))
        };
        if due { self.timing_fired()?; }
        Ok(())
    }

    fn process_stylus(&self, event: &GdkEvent) -> Result<bool, ControllerError> {
        self.process_sequence(event)?;
        if event.get_device_tool().is_none() { return Ok(false); }
        let raw = event.get_coords().ok_or_else(invalid_event)?;
        let widget = self.widget()?;
        let point = if let Some(c) = widget.event_coordinates()? {
            c.point(event, &widget)?
        } else {
            let s = self.inner.state.borrow();
            if !s.manual_coordinates { return Err(missing_coords()); }
            GdkEventPoint { x: raw.x - s.origin.x, y: raw.y - s.origin.y }
        };
        if !finite(point) { return Err(invalid_event()); }
        let emit: fn(&Self, &GdkEventPoint) -> ClassResult = match event.get_event_type() {
            GdkEventType::ButtonPress => Self::emit_stylus_down,
            GdkEventType::ButtonRelease => Self::emit_stylus_up,
            GdkEventType::MotionNotify if event.get_state().unwrap_or(0) & GDK_BUTTON1_MASK != 0 => Self::emit_stylus_motion,
            GdkEventType::MotionNotify => Self::emit_stylus_proximity,
            _ => return Ok(false),
        };
        emit(self, &point).map(|()| true)
    }

    fn current_event(&self) -> Option<GdkEvent> { self.get_last_event(self.get_current_sequence()) }
    pub fn get_device_tool(&self) -> Option<GdkDeviceTool> { self.current_event().as_ref().and_then(GdkEvent::get_device_tool) }
    pub fn get_axis(&self, axis: GdkAxisUse) -> Result<Option<f64>, ControllerError> {
        match self.current_event() { Some(e) => e.get_axis(axis).map_err(|_| invalid_event()), None => Ok(None) }
    }
    pub fn get_axes(&self, axes: &[GdkAxisUse]) -> Result<Option<Vec<f64>>, ControllerError> {
        let Some(event) = self.current_event() else { return Ok(None); };
        let mut values = Vec::new();
        for axis in axes.iter().take_while(|a| **a != GdkAxisUse::Ignore) {
            match event.get_axis(*axis).map_err(|_| invalid_event())? {
                Some(v) => values.push(v),
                None => return Ok(None),
            }
        }
        Ok(Some(values))
    }

    pub fn connect_property_changed(&self, callback: impl Fn(&String) + 'static) -> HandlerId {
        self.inner.signals.property.connect(callback)
    }

    fn dispatch<T>(&self, kind: GestureSignalKind, signal: &GestureSignal<T>, value: &T, class: impl FnOnce() -> ClassResult) -> ClassResult {
        let stopped = Rc::new(Cell::new(false));
        self.inner.emissions.borrow_mut().push((kind, stopped.clone()));
        let live = |g: &Self| g.controller.get_widget().is_some_and(|w| !w.is_destroyed());
        let started_live = live(self);
        let interrupted = || stopped.get() || (started_live && !live(self));
        let ordinary_ids = signal.ordinary.snapshot_ids();
        let after_ids = signal.after.snapshot_ids();
        let ordinary = || signal.ordinary.emit_in(value, &ordinary_ids, |_, ()| false, &interrupted);
        let run_first = matches!(kind, GestureSignalKind::AngleChanged | GestureSignalKind::ScaleChanged);
        if !run_first { ordinary(); }
        let result = if !interrupted() { class() } else { Ok(()) };
        if result.is_ok() && run_first && !interrupted() { ordinary(); }
        if result.is_ok() && !interrupted() { signal.after.emit_in(value, &after_ids, |_, ()| false, &interrupted); }
        let mut emissions = self.inner.emissions.borrow_mut();
        if let Some(i) = emissions.iter().rposition(|(_, f)| Rc::ptr_eq(f, &stopped)) { emissions.remove(i); }
        result
    }

    pub fn stop_signal(&self, kind: GestureSignalKind) -> bool {
        let emissions = self.inner.emissions.borrow();
        let Some((_, stopped)) = emissions.iter().rev().find(|(k, _)| *k == kind) else { return false; };
        stopped.set(true);
        true
    }

    pub fn set_main_loop(&self, main_loop: Option<MainLoop>) {
        let timing = &self.inner.timing;
        if let (Some(ml), Some(owned)) = (&main_loop, &*timing.owned.borrow()) {
            if owned.uses_main_loop(ml) { return; }
        }
        let next = main_loop.map(RuntimeTimingService::new);
        timing.cancel();
        timing.service.replace(next.as_ref().map(RuntimeTimingService::downgrade));
        if let Some(retired) = timing.owned.replace(next) { retired.close(); }
    }

    pub fn bind_runtime_timing(&self, service: WeakRuntimeTimingService) {
        let timing = &self.inner.timing;
        if timing.service.borrow().as_ref().is_some_and(|c| c.same_service(&service)) { return; }
        timing.cancel();
        timing.service.replace(Some(service));
        if let Some(retired) = timing.owned.take() { retired.close(); }
    }

    fn schedule_timing(&self, milliseconds: u64) -> ClassResult {
        self.inner.timing.cancel();
        let Some(service) = self.inner.timing.service.borrow().as_ref().and_then(WeakRuntimeTimingService::upgrade) else { return Ok(()); };
        let weak = self.downgrade();
        let timer = service.timeout(milliseconds, move || {
            if let Some(g) = weak.upgrade() { let _ = g.timing_fired(); }
        }).map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("controller: timing: {e:?}")))?;
        self.inner.timing.timer.replace(Some(timer));
        Ok(())
    }

    fn timing_fired(&self) -> ClassResult {
        self.inner.timing.cancel();
        match self.kind() {
            GestureKind::LongPress => {
                let Some(point) = self.get_point(self.get_last_updated_sequence()) else { return Ok(()); };
                {
                    let mut s = self.inner.state.borrow_mut();
                    if s.deadline.is_none() || !s.recognized { return Ok(()); }
                    s.deadline = None;
                    s.long_press_triggered = true;
                }
                self.emit_long_pressed(&point)
            }
            GestureKind::MultiPress => {
                self.inner.state.borrow_mut().multi_deadline = None;
                self.multi_press_stop()
            }
            _ => Ok(()),
        }
    }

    fn check_default(&self) -> bool {
        let s = self.inner.state.borrow();
        let live = s.points.iter().filter(|p| p.live());
        match self.kind() {
            GestureKind::LongPress if s.long_press_cancelled => false,
            GestureKind::MultiPress => live.count() == 1 || s.multi_deadline.is_some(),
            _ => live.map(|p| p.touchpad_fingers.unwrap_or(1)).sum::<usize>() == self.n_points(),
        }
    }

    fn sequence_state_changed_default(&self, event: &GestureSequenceChange) -> ClassResult {
        if self.kind() == GestureKind::LongPress && event.state == EventSequenceState::Denied { self.long_press_end()?; }
        Ok(())
    }

    fn long_press_begin(&self) -> ClassResult {
        let seq = self.get_current_sequence();
        let Some(event) = self.get_last_event(seq) else { return Ok(()); };
        if !matches!(event.get_event_type(), GdkEventType::ButtonPress | GdkEventType::TouchBegin) { return Ok(()); }
        let widget = self.widget()?;
        let point = self.get_point(seq).ok_or_else(invalid_event)?;
        let delay = (widget.setting_integer("gtk-long-press-time", i64::from(DEFAULT_LONG_PRESS_MILLISECONDS)) as f64 * self.delay_factor()).trunc();
        if !(0.0..=f64::from(i32::MAX)).contains(&delay) { return Err(invalid_event()); }
        {
            let mut s = self.inner.state.borrow_mut();
            s.start = point; s.last = point;
            s.deadline = Some(event.get_time().wrapping_add(delay as u32));
        }
        self.schedule_timing(delay as u64)
    }

    fn long_press_update(&self, seq: Sequence) -> ClassResult {
        let Some(point) = self.get_point(seq) else { return Ok(()); };
        let initial = self.inner.state.borrow().start;
        let coord = |v: f64| {
            let v = v.trunc();
            (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v).then_some(v as i32).ok_or_else(invalid_event)
        };
        if !self.widget()?.drag_check_threshold(coord(initial.x)?, coord(initial.y)?, coord(point.x)?, coord(point.y)?)? {
            return Ok(());
        }
        self.cancel_long_press()?;
        self.inner.state.borrow_mut().long_press_cancelled = true;
        self.check_recognition(self.get_last_updated_sequence())
    }

    fn cancel_long_press(&self) -> ClassResult {
        let pending = self.inner.state.borrow_mut().deadline.take().is_some();
        self.inner.timing.cancel();
        if pending { self.emit_cancelled(&())?; }
        Ok(())
    }

    fn long_press_end(&self) -> ClassResult {
        self.cancel_long_press()?;
        let mut s = self.inner.state.borrow_mut();
        s.long_press_cancelled = false;
        s.long_press_triggered = false;
        Ok(())
    }

    fn multi_press_stop(&self) -> ClassResult {
        {
            let mut s = self.inner.state.borrow_mut();
            if s.press_count == 0 { return Ok(()); }
            s.multi_device = None; s.multi_button = 0; s.press_count = 0;
        }
        self.emit_stopped(&())?;
        self.check_recognition(self.get_last_updated_sequence())
    }

    fn multi_press_within(&self, point: GdkEventPoint) -> Result<bool, ControllerError> {
        let dist = self.widget()?.setting_integer("gtk-double-click-distance", DEFAULT_GESTURE_DISTANCE as i64) as f64;
        let s = self.inner.state.borrow();
        Ok(s.press_count == 0
            || ((s.last_press_position.x - point.x).abs() < dist
                && (s.last_press_position.y - point.y).abs() < dist
                && s.press_area.is_none_or(|a| inside(a, point))))
    }

    fn multi_press_begin(&self, seq: Sequence) -> ClassResult {
        if !self.handles_sequence(seq) { return Ok(()); }
        let Some(event) = self.get_last_event(seq) else { return Ok(()); };
        let button = match (event.get_event_type(), event.payload()) {
            (GdkEventType::ButtonPress, GdkEventPayload::Button { button, .. }) => *button,
            (GdkEventType::TouchBegin, GdkEventPayload::Touch { .. }) => 1,
            _ => return Ok(()),
        };
        let device = event.get_source_device().ok_or_else(invalid_event)?;
        let current = self.get_current_sequence();
        let changed = {
            let s = self.inner.state.borrow();
            (s.press_count > 0 && s.multi_button != button) || s.multi_device.as_ref().is_some_and(|o| !o.matches(&device))
        };
        if changed { self.multi_press_stop()?; }
        {
            let mut s = self.inner.state.borrow_mut();
            s.multi_device = Some(device.downgrade());
            s.multi_button = button;
        }
        let delay = u32::try_from(self.widget()?.setting_integer("gtk-double-click-time", i64::from(DEFAULT_MULTI_PRESS_MILLISECONDS)))
            .map_err(|_| invalid_event())?;
        self.inner.state.borrow_mut().multi_deadline = Some(event.get_time().wrapping_add(delay));
        self.schedule_timing(u64::from(delay))?;
        let point = self.get_point(current).ok_or_else(invalid_event)?;
        if !self.multi_press_within(point)? { self.multi_press_stop()?; }
        let count = self.inner.state.borrow().press_count + 1;
        self.inner.state.borrow_mut().press_release_count = count;
        self.emit_pressed(&GesturePress { count, position: point })?;
        let mut s = self.inner.state.borrow_mut();
        if s.press_count == 0 { s.last_press_position = point; }
        s.press_count += 1;
        Ok(())
    }

    fn multi_press_end(&self) -> ClassResult {
        let current = self.get_current_sequence();
        let count = self.inner.state.borrow().press_release_count;
        let emitted = match self.get_point(current) {
            Some(position) if self.get_sequence_state(current) != EventSequenceState::Denied => {
                self.emit_released(&GesturePress { count, position })
            }
            _ => Ok(()),
        };
        self.inner.state.borrow_mut().press_release_count = 0;
        emitted
    }
}

macro_rules! gesture_signals {
    ($($field:ident: $ty:ty, $kind:ident, $connect:ident, $after:ident, $emit:ident, |$g:ident, $v:ident| $call:expr;)*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum GestureSignalKind { $($kind,)* }

        #[derive(Default)]
        struct GestureSignals { $($field: GestureSignal<$ty>,)* property: Signal<String> }

        impl Gesture {
            $(
                pub fn $connect(&self, cb: impl Fn(&$ty) + 'static) -> HandlerId { self.inner.signals.$field.ordinary.connect(cb) }
                pub fn $after(&self, cb: impl Fn(&$ty) + 'static) -> HandlerId { self.inner.signals.$field.after.connect(cb) }
                fn $emit(&self, $v: &$ty) -> ClassResult {
                    let $g = self;
                    self.dispatch(GestureSignalKind::$kind, &self.inner.signals.$field, $v, || $call)
                }
            )*
            pub fn disconnect(&self, id: HandlerId) -> bool {
                let s = &self.inner.signals;
                $(s.$field.ordinary.disconnect(id) || s.$field.after.disconnect(id) ||)* s.property.disconnect(id)
            }
            pub fn block_handler(&self, id: HandlerId, blocked: bool) -> bool {
                let s = &self.inner.signals;
                $(s.$field.ordinary.set_blocked(id, blocked) || s.$field.after.set_blocked(id, blocked) ||)* s.property.set_blocked(id, blocked)
            }
        }
    };
}

gesture_signals! {
    begin: Sequence, Begin, connect_begin, connect_begin_after, emit_begin, |g, v| g.begin_default(*v);
    update: Sequence, Update, connect_update, connect_update_after, emit_update, |g, v| g.update_default(*v);
    end: Sequence, End, connect_end, connect_end_after, emit_end, |g, v| g.end_default(*v);
    cancel: Sequence, Cancel, connect_cancel, connect_cancel_after, emit_cancel, |g, v| g.cancel_default(*v);
    sequence: GestureSequenceChange, SequenceStateChanged, connect_sequence_state_changed, connect_sequence_state_changed_after, emit_sequence, |g, v| g.sequence_state_changed_default(v);
    drag_begin: GdkEventPoint, DragBegin, connect_drag_begin, connect_drag_begin_after, emit_drag_begin, |_g, _v| Ok(());
    drag_update: GdkEventPoint, DragUpdate, connect_drag_update, connect_drag_update_after, emit_drag_update, |g, v| g.drag_update_default(v);
    drag_end: GdkEventPoint, DragEnd, connect_drag_end, connect_drag_end_after, emit_drag_end, |g, v| g.drag_end_default(v);
    pan: GesturePanEvent, Pan, connect_pan, connect_pan_after, emit_pan, |_g, _v| Ok(());
    angle: GestureAngle, AngleChanged, connect_angle_changed, connect_angle_changed_after, emit_angle_changed, |_g, _v| Ok(());
    scale: f64, ScaleChanged, connect_scale_changed, connect_scale_changed_after, emit_scale_changed, |_g, _v| Ok(());
    swipe: GdkEventPoint, Swipe, connect_swipe, connect_swipe_after, emit_swipe, |_g, _v| Ok(());
    pressed: GesturePress, Pressed, connect_pressed, connect_pressed_after, emit_pressed, |_g, _v| Ok(());
    released: GesturePress, Released, connect_released, connect_released_after, emit_released, |_g, _v| Ok(());
    stopped: (), Stopped, connect_stopped, connect_stopped_after, emit_stopped, |_g, _v| Ok(());
    long_pressed: GdkEventPoint, LongPressed, connect_long_pressed, connect_long_pressed_after, emit_long_pressed, |_g, _v| Ok(());
    cancelled: (), Cancelled, connect_cancelled, connect_cancelled_after, emit_cancelled, |_g, _v| Ok(());
    stylus_down: GdkEventPoint, StylusDown, connect_stylus_down, connect_stylus_down_after, emit_stylus_down, |_g, _v| Ok(());
    stylus_motion: GdkEventPoint, StylusMotion, connect_stylus_motion, connect_stylus_motion_after, emit_stylus_motion, |_g, _v| Ok(());
    stylus_up: GdkEventPoint, StylusUp, connect_stylus_up, connect_stylus_up_after, emit_stylus_up, |_g, _v| Ok(());
    stylus_proximity: GdkEventPoint, StylusProximity, connect_stylus_proximity, connect_stylus_proximity_after, emit_stylus_proximity, |_g, _v| Ok(());
}

fn clear_swipe_backlog(history: &mut VecDeque<(u32, GdkEventPoint)>, time: u32) {
    let threshold = time.wrapping_sub(GESTURE_HISTORY_MILLISECONDS);
    if let Some(i) = history.iter().position(|(t, _)| *t >= threshold) { history.drain(..i.saturating_sub(1)); }
}

fn inside(a: GdkRectangle, p: GdkEventPoint) -> bool {
    p.x >= f64::from(a.x) && p.y >= f64::from(a.y) && p.x < f64::from(a.x) + f64::from(a.width) && p.y < f64::from(a.y) + f64::from(a.height)
}

fn finite(p: GdkEventPoint) -> bool { p.x.is_finite() && p.y.is_finite() }

macro_rules! gesture_type {
    ($name:ident, $kind:ident) => {
        #[derive(Clone)]
        pub struct $name(Gesture);
        impl std::ops::Deref for $name {
            type Target = Gesture;
            fn deref(&self) -> &Self::Target { &self.0 }
        }
        impl $name {
            pub fn new(widget: &WidgetState) -> Result<Self, ControllerError> {
                Gesture::construct(widget, GestureKind::$kind, 1, BoxOrientation::Horizontal).map(Self)
            }
            pub fn gesture(&self) -> Gesture { self.0.clone() }
            pub fn controller(&self) -> EventController { self.0.controller() }
        }
    };
}

gesture_type!(GestureSingle, Single);
gesture_type!(GestureDrag, Drag);
gesture_type!(GesturePan, Pan);
gesture_type!(GestureRotate, Rotate);
gesture_type!(GestureZoom, Zoom);
gesture_type!(GestureSwipe, Swipe);
gesture_type!(GestureMultiPress, MultiPress);
gesture_type!(GestureLongPress, LongPress);
gesture_type!(GestureStylus, Stylus);

impl GesturePan {
    pub fn new_with_orientation(widget: &WidgetState, orientation: BoxOrientation) -> Result<Self, ControllerError> {
        Gesture::construct(widget, GestureKind::Pan, 1, orientation).map(Self)
    }
}

fn window_owner(widget: &WidgetState, window: &GdkDeviceWindow) -> Result<Option<WidgetState>, ControllerError> {
    let registered = widget.get_window()
        .filter(|n| n.get_display() == *window.display())
        .and_then(|n| n.native_display().lookup_native_window(u32::try_from(window.native_id()).ok()?));
    if let Some(reg) = registered {
        return Ok(reg.get_user_data().and_then(|d| d.downcast::<crate::widget::WeakWidgetState>().ok()).and_then(|o| o.upgrade()));
    }
    Ok(widget.event_coordinates()?.ok_or_else(missing_coords)?.window_widget(window))
}

fn window_registered_to(widget: &WidgetState, window: &GdkDeviceWindow) -> Result<bool, ControllerError> {
    Ok(window_owner(widget, window)?.is_some_and(|o| o.shares_state_with(widget)))
}
