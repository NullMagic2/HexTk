//! Typed GDK event payloads, display event queues, motion-hint filtering, and multi-click synthesis.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::{GDK_CURRENT_TIME, GdkDisplay, GdkScreen};
use crate::gdk_device::{GdkAxisUse, GdkDevice, GdkDeviceTool, GdkDeviceWindow, GdkSeat, WeakGdkDevice, WeakGdkSeat};
use crate::gdk_values::GdkAtom;
use crate::gdk_window::{GdkWindow, GdkWindowError};
use crate::geometry::GdkRectangle;
use crate::identity::OwnerId;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
use std::task::Waker;

const MOTION_HINT_BLOCKED_SERIAL: u64 = u64::MAX;
pub(crate) const GDK_BUTTON_PRIMARY: u32 = 1;
pub(crate) const GDK_BUTTON_MIDDLE: u32 = 2;
pub(crate) const GDK_BUTTON_SECONDARY: u32 = 3;
pub const GDK_BUTTON1_MASK: u32 = 1 << 8;
pub(crate) const GDK_BUTTON2_MASK: u32 = 1 << 9;
pub(crate) const GDK_BUTTON3_MASK: u32 = 1 << 10;
pub(crate) const GDK_BUTTON4_MASK: u32 = 1 << 11;
pub(crate) const GDK_BUTTON5_MASK: u32 = 1 << 12;

fn evt_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, kind, msg)
}
fn foreign_display() -> ToolkitError { evt_err(ErrorKind::ForeignChild, "gdk event: foreign display") }
fn payload_mismatch() -> ToolkitError { evt_err(ErrorKind::InvalidArgument, "gdk event: payload mismatch") }
fn missing_window() -> ToolkitError { evt_err(ErrorKind::NotFound, "gdk event: missing window") }
fn display_closed() -> ToolkitError { evt_err(ErrorKind::Unavailable, "gdk event: display closed") }
fn hint_stale() -> ToolkitError { evt_err(ErrorKind::Stale, "gdk motion hint: stale") }
fn win_event_err(e: impl fmt::Debug) -> GdkWindowError {
    ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: event: {e:?}"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum GdkCrossingMode {
    Normal = 0, Grab = 1, Ungrab = 2, GtkGrab = 3, GtkUngrab = 4, StateChanged = 5,
    #[allow(dead_code)] TouchBegin = 6,
    #[allow(dead_code)] TouchEnd = 7,
    #[allow(dead_code)] DeviceSwitch = 8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum GdkNotifyType { Ancestor = 0, Virtual = 1, Inferior = 2, Nonlinear = 3, NonlinearVirtual = 4, Unknown = 5 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum GdkEventType {
    Nothing = -1, Delete = 0, Destroy = 1, Expose = 2, MotionNotify = 3,
    ButtonPress = 4, DoubleButtonPress = 5, TripleButtonPress = 6, ButtonRelease = 7,
    KeyPress = 8, KeyRelease = 9, EnterNotify = 10, LeaveNotify = 11, FocusChange = 12,
    Configure = 13, Map = 14, Unmap = 15, PropertyNotify = 16,
    SelectionClear = 17, SelectionRequest = 18, SelectionNotify = 19,
    ProximityIn = 20, ProximityOut = 21,
    DragEnter = 22, DragLeave = 23, DragMotion = 24, DragStatus = 25, DropStart = 26, DropFinished = 27,
    ClientEvent = 28, VisibilityNotify = 29, Scroll = 31, WindowState = 32, Setting = 33,
    OwnerChange = 34, GrabBroken = 35, Damage = 36,
    TouchBegin = 37, TouchUpdate = 38, TouchEnd = 39, TouchCancel = 40,
    TouchpadSwipe = 41, TouchpadPinch = 42,
    PadButtonPress = 43, PadButtonRelease = 44, PadRing = 45, PadStrip = 46, PadGroupMode = 47,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkScrollDirection { #[default] Up, Down, Left, Right, Smooth }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkTouchpadPhase { #[default] Begin, Update, End, Cancel }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GdkEventPoint { pub x: f64, pub y: f64 }

#[derive(Clone, Default)]
pub struct GdkPointerEvent {
    pub time: u32,
    pub position: GdkEventPoint,
    pub root: GdkEventPoint,
    pub state: u32,
    pub axes: Option<Vec<f64>>,
    pub device: Option<GdkDevice>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GdkEventSequence(OwnerId);

impl Default for GdkEventSequence { fn default() -> Self { Self::new() } }
impl GdkEventSequence { pub fn new() -> Self { Self(OwnerId::new()) } }

#[derive(Clone)]
pub enum GdkEventPayload {
    Any,
    Expose { area: GdkRectangle, region: Vec<GdkRectangle>, count: i32 },
    Visibility { state: u32 },
    Motion { pointer: GdkPointerEvent, is_hint: bool },
    Button { pointer: GdkPointerEvent, button: u32 },
    Touch { pointer: GdkPointerEvent, sequence: Option<GdkEventSequence>, emulating_pointer: bool },
    Scroll { pointer: GdkPointerEvent, direction: GdkScrollDirection, delta: GdkEventPoint, is_stop: bool },
    Key { time: u32, state: u32, keyval: u32, hardware_keycode: u16, group: u8, is_modifier: bool, text: Vec<u8> },
    Crossing { pointer: GdkPointerEvent, subwindow: Option<GdkDeviceWindow>, mode: u32, detail: u32, focus: bool },
    Focus { in_: bool },
    Configure(GdkRectangle),
    Property { atom: Option<GdkAtom>, time: u32, state: u32 },
    Selection { selection: Option<GdkAtom>, target: Option<GdkAtom>, property: Option<GdkAtom>, time: u32, requestor: Option<GdkDeviceWindow> },
    OwnerChange { owner: Option<GdkDeviceWindow>, reason: u32, selection: Option<GdkAtom>, time: u32, selection_time: u32 },
    Proximity { time: u32, device: Option<GdkDevice> },
    Drag { context: Option<Rc<dyn Any>>, time: u32, root_x: i16, root_y: i16 },
    WindowState { changed_mask: u32, new_window_state: u32 },
    Setting { action: u32, name: Option<String> },
    GrabBroken { keyboard: bool, implicit: bool, grab_window: Option<GdkDeviceWindow> },
    TouchpadSwipe { pointer: GdkPointerEvent, phase: GdkTouchpadPhase, fingers: i8, delta: GdkEventPoint },
    TouchpadPinch { pointer: GdkPointerEvent, phase: GdkTouchpadPhase, fingers: i8, delta: GdkEventPoint, angle_delta: f64, scale: f64 },
    PadButton { time: u32, group: u32, button: u32, mode: u32 },
    PadAxis { time: u32, group: u32, index: u32, mode: u32, value: f64 },
    PadGroup { time: u32, group: u32, mode: u32 },
}

impl GdkEventPayload {
    pub(crate) fn pointer(&self) -> Option<&GdkPointerEvent> {
        match self {
            Self::Motion { pointer, .. } | Self::Button { pointer, .. } | Self::Touch { pointer, .. }
            | Self::Scroll { pointer, .. } | Self::Crossing { pointer, .. }
            | Self::TouchpadSwipe { pointer, .. } | Self::TouchpadPinch { pointer, .. } => Some(pointer),
            _ => None,
        }
    }

    fn device_slot(&mut self) -> Option<&mut Option<GdkDevice>> {
        match self {
            Self::Motion { pointer, .. } | Self::Button { pointer, .. }
            | Self::Touch { pointer, .. } | Self::Scroll { pointer, .. } => Some(&mut pointer.device),
            Self::Proximity { device, .. } => Some(device),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct GdkEventWindow {
    window: GdkDeviceWindow,
    screen: GdkScreen,
    defaults: Rc<RefCell<GdkEventWindowDefaults>>,
}

#[derive(Clone, Default)]
pub(crate) struct GdkEventWindowDefaults {
    pub pointer: Option<GdkDevice>,
    pub keyboard: Option<GdkDevice>,
    pub context_menu_modifiers: u32,
}

impl GdkEventWindow {
    pub fn new(
        window: GdkDeviceWindow, screen: GdkScreen, pointer: Option<GdkDevice>,
        keyboard: Option<GdkDevice>, context_menu_modifiers: u32,
    ) -> Result<Self, ToolkitError> {
        let defaults = GdkEventWindowDefaults { pointer, keyboard, context_menu_modifiers };
        if window.display() != screen.display()
            || !defaults.pointer.iter().chain(defaults.keyboard.iter()).all(|d| d.get_display() == *window.display())
        {
            return Err(foreign_display());
        }
        Ok(Self { window, screen, defaults: Rc::new(RefCell::new(defaults)) })
    }
    pub fn window(&self) -> &GdkDeviceWindow { &self.window }
}

#[derive(Clone)]
pub struct GdkEvent {
    event_type: GdkEventType,
    payload: GdkEventPayload,
    window: Option<GdkEventWindow>,
    screen: Option<GdkScreen>,
    device: Option<GdkDevice>,
    source_device: Option<GdkDevice>,
    tool: Option<GdkDeviceTool>,
    seat: Option<WeakGdkSeat>,
    scancode: u16,
    pointer_emulated: bool,
    send_event: bool,
    native_window_owner: Option<GdkWindow>,
}

impl GdkEvent {
    pub fn new(event_type: GdkEventType) -> Self {
        use GdkEventPayload as P;
        use GdkEventType as T;
        let ptr = GdkPointerEvent::default;
        let payload = match event_type {
            T::Expose | T::Damage => P::Expose { area: GdkRectangle::default(), region: Vec::new(), count: 0 },
            T::VisibilityNotify => P::Visibility { state: 0 },
            T::MotionNotify => P::Motion { pointer: ptr(), is_hint: false },
            T::ButtonPress | T::DoubleButtonPress | T::TripleButtonPress | T::ButtonRelease => P::Button { pointer: ptr(), button: 0 },
            T::TouchBegin | T::TouchUpdate | T::TouchEnd | T::TouchCancel => P::Touch { pointer: ptr(), sequence: None, emulating_pointer: false },
            T::Scroll => P::Scroll { pointer: ptr(), direction: GdkScrollDirection::Up, delta: GdkEventPoint::default(), is_stop: false },
            T::KeyPress | T::KeyRelease => P::Key { time: 0, state: 0, keyval: 0, hardware_keycode: 0, group: 0, is_modifier: false, text: Vec::new() },
            T::EnterNotify | T::LeaveNotify => P::Crossing { pointer: ptr(), subwindow: None, mode: 0, detail: 0, focus: false },
            T::FocusChange => P::Focus { in_: false },
            T::Configure => P::Configure(GdkRectangle::default()),
            T::PropertyNotify => P::Property { atom: None, time: 0, state: 0 },
            T::SelectionClear | T::SelectionRequest | T::SelectionNotify => P::Selection { selection: None, target: None, property: None, time: 0, requestor: None },
            T::OwnerChange => P::OwnerChange { owner: None, reason: 0, selection: None, time: 0, selection_time: 0 },
            T::ProximityIn | T::ProximityOut => P::Proximity { time: 0, device: None },
            T::DragEnter | T::DragLeave | T::DragMotion | T::DragStatus | T::DropStart | T::DropFinished => P::Drag { context: None, time: 0, root_x: 0, root_y: 0 },
            T::WindowState => P::WindowState { changed_mask: 0, new_window_state: 0 },
            T::Setting => P::Setting { action: 0, name: None },
            T::GrabBroken => P::GrabBroken { keyboard: false, implicit: false, grab_window: None },
            T::TouchpadSwipe => P::TouchpadSwipe { pointer: ptr(), phase: GdkTouchpadPhase::Begin, fingers: 0, delta: GdkEventPoint::default() },
            T::TouchpadPinch => P::TouchpadPinch { pointer: ptr(), phase: GdkTouchpadPhase::Begin, fingers: 0, delta: GdkEventPoint::default(), angle_delta: 0.0, scale: 0.0 },
            T::PadButtonPress | T::PadButtonRelease => P::PadButton { time: 0, group: 0, button: 0, mode: 0 },
            T::PadRing | T::PadStrip => P::PadAxis { time: 0, group: 0, index: 0, mode: 0, value: 0.0 },
            T::PadGroupMode => P::PadGroup { time: 0, group: 0, mode: 0 },
            T::Nothing | T::Delete | T::Destroy | T::Map | T::Unmap | T::ClientEvent => P::Any,
        };
        Self {
            event_type, payload, window: None, screen: None, device: None, source_device: None,
            tool: None, seat: None, scancode: 0, pointer_emulated: false, send_event: false, native_window_owner: None,
        }
    }

    pub fn get_event_type(&self) -> GdkEventType { self.event_type }
    pub fn payload(&self) -> &GdkEventPayload { &self.payload }

    pub(crate) fn enter_from_motion(&self) -> Result<Self, ToolkitError> {
        let GdkEventPayload::Motion { pointer, .. } = &self.payload else { return Err(payload_mismatch()); };
        let mut crossing = Self::new(GdkEventType::EnterNotify);
        crossing.window = Some(self.window.clone().ok_or_else(missing_window)?);
        crossing.native_window_owner = self.native_window_owner.clone();
        crossing.set_payload(GdkEventPayload::Crossing {
            pointer: GdkPointerEvent { position: pointer.position, root: pointer.root, state: pointer.state, ..Default::default() },
            subwindow: None, mode: GdkCrossingMode::Normal as u32, detail: GdkNotifyType::Ancestor as u32, focus: false,
        })?;
        crossing.set_device(self.get_device())?;
        crossing.set_send_event(true);
        Ok(crossing)
    }

    pub fn set_payload(&mut self, payload: GdkEventPayload) -> Result<(), ToolkitError> {
        if std::mem::discriminant(&payload) != std::mem::discriminant(&self.payload) { return Err(payload_mismatch()); }
        validate_payload(&payload, self.window_display())?;
        if let Some(seat) = self.seat_display() { validate_payload(&payload, Some(&seat))?; }
        self.payload = payload;
        Ok(())
    }

    pub(crate) fn pointer_synthesis(&self, kind: GdkEventType, payload: GdkEventPayload) -> Result<Self, ToolkitError> {
        let mut event = Self::new(kind);
        event.seat = self.seat.clone();
        event.set_window(self.window.clone())?;
        event.set_payload(payload)?;
        event.set_device(self.get_device())?;
        if let Some(source) = self.get_source_device() { event.set_source_device(&source)?; }
        Ok(event)
    }

    pub fn copy(&self) -> Self {
        let mut copy = self.clone();
        copy.pointer_emulated = false;
        copy.scancode = 0;
        copy
    }
    pub fn free(self) { drop(self); }

    pub(crate) fn set_window(&mut self, window: Option<GdkEventWindow>) -> Result<(), ToolkitError> {
        if let Some(w) = &window {
            let d = w.window.display();
            validate_payload(&self.payload, Some(d))?;
            if self.screen.as_ref().is_some_and(|s| s.display() != d) || !self.devices_on(d) || self.seat_display().is_some_and(|s| s != *d) {
                return Err(foreign_display());
            }
        }
        self.window = window;
        self.native_window_owner = None;
        Ok(())
    }

    pub(crate) fn get_native_window_owner(&self) -> Option<GdkWindow> { self.native_window_owner.clone() }

    pub(crate) fn native(window: &GdkWindow, kind: GdkEventType, payload: GdkEventPayload, device: Option<GdkDevice>, synthetic: bool) -> Result<Self, GdkWindowError> {
        let mut event = Self::new(kind);
        event.set_window(Some(window.state_event_window()?))
            .and_then(|()| event.set_payload(payload))
            .and_then(|()| event.set_device(device))
            .map_err(win_event_err)?;
        event.native_window_owner = Some(window.clone());
        event.send_event = synthetic;
        Ok(event)
    }

    pub(crate) fn retarget_native(&mut self, window: &GdkWindow, offset: GdkEventPoint) -> Result<(), GdkWindowError> {
        let mut payload = self.payload.clone();
        match &mut payload {
            GdkEventPayload::Motion { pointer, .. } | GdkEventPayload::Scroll { pointer, .. } | GdkEventPayload::Button { pointer, .. } => {
                pointer.position.x += offset.x;
                pointer.position.y += offset.y;
            }
            _ => return Err(win_event_err(payload_mismatch())),
        }
        self.set_window(Some(window.state_event_window()?)).and_then(|()| self.set_payload(payload)).map_err(win_event_err)?;
        self.native_window_owner = Some(window.clone());
        Ok(())
    }

    pub(crate) fn native_focus(window: &GdkWindow, device: Option<GdkDevice>, in_: bool) -> Result<Self, GdkWindowError> {
        Self::native(window, GdkEventType::FocusChange, GdkEventPayload::Focus { in_ }, device, false)
    }
    pub(crate) fn native_configure(window: &GdkWindow, geometry: GdkRectangle) -> Result<Self, GdkWindowError> {
        Self::native(window, GdkEventType::Configure, GdkEventPayload::Configure(geometry), None, true)
    }
    pub(crate) fn native_motion(window: &GdkWindow, pointer: GdkPointerEvent, is_hint: bool, synthetic: bool) -> Result<Self, GdkWindowError> {
        let device = pointer.device.clone();
        Self::native(window, GdkEventType::MotionNotify, GdkEventPayload::Motion { pointer, is_hint }, device, synthetic)
    }

    pub(crate) fn native_owner_change(
        window: &GdkWindow, change: crate::x11::X11SelectionOwnerChange, selection: GdkAtom, synthetic: bool,
    ) -> Result<Self, GdkWindowError> {
        if window.is_destroyed() || !change.is_for(window.native_window()) {
            return Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidArgument, "gdk window: wrong display"));
        }
        let owner = change.owner.map(|o| GdkDeviceWindow::new(&window.get_display(), u64::from(o.id()))).transpose()
            .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: device: {e:?}")))?;
        let payload = GdkEventPayload::OwnerChange {
            owner, reason: u32::from(change.reason), selection: Some(selection),
            time: change.time_ms, selection_time: change.selection_time_ms,
        };
        Self::native(window, GdkEventType::OwnerChange, payload, None, synthetic)
    }

    pub fn get_window(&self) -> Option<GdkDeviceWindow> { self.window.as_ref().map(|w| w.window.clone()) }

    pub fn set_screen(&mut self, screen: Option<GdkScreen>) -> Result<(), ToolkitError> {
        if screen.as_ref().is_some_and(|s| {
            self.window_display().is_some_and(|w| w != s.display()) || self.seat_display().is_some_and(|st| st != *s.display())
        }) {
            return Err(foreign_display());
        }
        self.screen = screen;
        Ok(())
    }
    pub(crate) fn get_screen(&self) -> Option<GdkScreen> { self.screen.clone().or_else(|| self.window.as_ref().map(|w| w.screen.clone())) }

    pub(crate) fn set_device(&mut self, device: Option<GdkDevice>) -> Result<(), ToolkitError> {
        self.validate_device(device.as_ref())?;
        if let Some(slot) = self.payload.device_slot() { *slot = device.clone(); }
        self.device = device;
        Ok(())
    }

    pub(crate) fn get_device(&self) -> Option<GdkDevice> {
        if self.device.is_some() { return self.device.clone(); }
        let default = |kb: bool| {
            let d = self.window.as_ref()?.defaults.borrow();
            (if kb { &d.keyboard } else { &d.pointer }).clone().filter(GdkDevice::core_pair_authority)
        };
        match &self.payload {
            GdkEventPayload::Motion { pointer, .. } | GdkEventPayload::Button { pointer, .. }
            | GdkEventPayload::Touch { pointer, .. } | GdkEventPayload::Scroll { pointer, .. } => pointer.device.clone(),
            GdkEventPayload::Proximity { device, .. } => device.clone(),
            GdkEventPayload::Key { .. } => default(true),
            GdkEventPayload::Crossing { .. } | GdkEventPayload::Focus { .. }
            | GdkEventPayload::Drag { .. } | GdkEventPayload::GrabBroken { .. } => default(false),
            _ => None,
        }
    }

    pub(crate) fn set_source_device(&mut self, device: &GdkDevice) -> Result<(), ToolkitError> {
        self.validate_device(Some(device))?;
        self.source_device = Some(device.clone());
        Ok(())
    }
    pub fn get_source_device(&self) -> Option<GdkDevice> { self.source_device.clone().or_else(|| self.get_device()) }
    pub(crate) fn set_device_tool(&mut self, tool: Option<GdkDeviceTool>) { self.tool = tool; }
    pub(crate) fn get_device_tool(&self) -> Option<GdkDeviceTool> { self.tool.clone() }
    pub(crate) fn get_seat(&self) -> Option<GdkSeat> {
        match &self.seat { Some(s) => s.upgrade(), None => self.get_device().and_then(|d| d.get_seat()) }
    }
    pub(crate) fn set_scancode(&mut self, scancode: u16) { self.scancode = scancode; }
    pub(crate) fn set_pointer_emulated(&mut self, emulated: bool) { self.pointer_emulated = emulated; }
    pub fn get_pointer_emulated(&self) -> bool { self.pointer_emulated }
    pub(crate) fn set_send_event(&mut self, send_event: bool) { self.send_event = send_event; }
    pub fn send_event(&self) -> bool { self.send_event }

    pub fn get_time(&self) -> u32 {
        if let Some(p) = self.payload.pointer() { return p.time; }
        match &self.payload {
            GdkEventPayload::Key { time, .. } | GdkEventPayload::Property { time, .. }
            | GdkEventPayload::Selection { time, .. } | GdkEventPayload::Proximity { time, .. }
            | GdkEventPayload::Drag { time, .. } | GdkEventPayload::PadButton { time, .. }
            | GdkEventPayload::PadAxis { time, .. } | GdkEventPayload::PadGroup { time, .. } => *time,
            _ => GDK_CURRENT_TIME,
        }
    }

    pub fn get_state(&self) -> Option<u32> {
        match &self.payload {
            GdkEventPayload::Key { state, .. } => Some(*state),
            p => p.pointer().map(|p| p.state),
        }
    }
    pub fn get_coords(&self) -> Option<GdkEventPoint> {
        match &self.payload {
            GdkEventPayload::Configure(r) => Some(GdkEventPoint { x: f64::from(r.x), y: f64::from(r.y) }),
            p => p.pointer().map(|p| p.position),
        }
    }
    pub fn get_root_coords(&self) -> Option<GdkEventPoint> {
        match &self.payload {
            GdkEventPayload::Drag { root_x, root_y, .. } => Some(GdkEventPoint { x: f64::from(*root_x), y: f64::from(*root_y) }),
            p => p.pointer().map(|p| p.root),
        }
    }
    pub fn get_button(&self) -> Option<u32> {
        match &self.payload {
            GdkEventPayload::Button { button, .. } | GdkEventPayload::PadButton { button, .. } => Some(*button),
            _ => None,
        }
    }
    pub(crate) fn get_click_count(&self) -> Option<u32> {
        match self.event_type {
            GdkEventType::ButtonPress | GdkEventType::ButtonRelease => Some(1),
            GdkEventType::DoubleButtonPress => Some(2),
            GdkEventType::TripleButtonPress => Some(3),
            _ => None,
        }
    }
    pub fn get_keyval(&self) -> Option<u32> {
        match &self.payload { GdkEventPayload::Key { keyval, .. } => Some(*keyval), _ => None }
    }
    pub fn get_keycode(&self) -> Option<u16> {
        match &self.payload { GdkEventPayload::Key { hardware_keycode, .. } => Some(*hardware_keycode), _ => None }
    }
    pub(crate) fn get_event_sequence(&self) -> Option<GdkEventSequence> {
        match &self.payload { GdkEventPayload::Touch { sequence, .. } => *sequence, _ => None }
    }
    pub fn get_scroll_direction(&self) -> Option<GdkScrollDirection> {
        match &self.payload { GdkEventPayload::Scroll { direction, .. } if *direction != GdkScrollDirection::Smooth => Some(*direction), _ => None }
    }
    pub fn get_scroll_deltas(&self) -> Option<GdkEventPoint> {
        match &self.payload { GdkEventPayload::Scroll { direction: GdkScrollDirection::Smooth, delta, .. } => Some(*delta), _ => None }
    }
    pub(crate) fn is_scroll_stop_event(&self) -> bool { matches!(self.payload, GdkEventPayload::Scroll { is_stop: true, .. }) }

    pub(crate) fn get_axis(&self, axis: GdkAxisUse) -> Result<Option<f64>, ToolkitError> {
        let pointer = match &self.payload {
            GdkEventPayload::Motion { pointer, .. } | GdkEventPayload::Touch { pointer, .. } => pointer,
            GdkEventPayload::Button { pointer, .. } if matches!(self.event_type, GdkEventType::ButtonPress | GdkEventType::ButtonRelease) => pointer,
            GdkEventPayload::Scroll { pointer, .. } | GdkEventPayload::Crossing { pointer, .. } if matches!(axis, GdkAxisUse::X | GdkAxisUse::Y) => pointer,
            _ => return Ok(None),
        };
        match axis {
            GdkAxisUse::X => Ok(Some(pointer.position.x)),
            GdkAxisUse::Y => Ok(Some(pointer.position.y)),
            _ => match (&pointer.device, &pointer.axes) {
                (Some(d), Some(a)) => d.get_axis(a, axis).map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk event: device: {e:?}"))),
                _ => Ok(None),
            },
        }
    }

    pub(crate) fn triggers_context_menu(&self) -> bool {
        if self.event_type != GdkEventType::ButtonPress { return false; }
        let (Some(w), GdkEventPayload::Button { pointer, button }) = (&self.window, &self.payload) else { return false; };
        (*button == GDK_BUTTON_SECONDARY && pointer.state & (GDK_BUTTON1_MASK | GDK_BUTTON2_MASK) == 0)
            || (*button == GDK_BUTTON_PRIMARY && pointer.state & (GDK_BUTTON2_MASK | GDK_BUTTON3_MASK) == 0
                && pointer.state & w.defaults.borrow().context_menu_modifiers != 0)
    }

    pub fn put(&self, queues: &GdkEventQueues) -> Result<(), ToolkitError> { queues.put(self) }
    fn window_display(&self) -> Option<&GdkDisplay> { self.window.as_ref().map(|w| w.window.display()) }
    fn seat_display(&self) -> Option<GdkDisplay> { self.seat.as_ref().and_then(WeakGdkSeat::upgrade).map(|s| s.get_display()) }
    fn devices_on(&self, d: &GdkDisplay) -> bool { self.device.iter().chain(self.source_device.iter()).all(|x| x.get_display() == *d) }

    fn validate_for_display(&self, d: &GdkDisplay) -> Result<(), ToolkitError> {
        if self.window_display().is_some_and(|w| w != d) || self.screen.as_ref().is_some_and(|s| s.display() != d)
            || !self.devices_on(d) || self.seat_display().is_some_and(|s| s != *d) {
            return Err(foreign_display());
        }
        validate_payload(&self.payload, Some(d))
    }

    fn validate_device(&self, device: Option<&GdkDevice>) -> Result<(), ToolkitError> {
        if device.is_some_and(|d| {
            let disp = d.get_display();
            self.window_display().is_some_and(|w| *w != disp) || self.seat_display().is_some_and(|s| s != disp)
        }) {
            return Err(foreign_display());
        }
        Ok(())
    }
}

fn validate_payload(payload: &GdkEventPayload, display: Option<&GdkDisplay>) -> Result<(), ToolkitError> {
    let Some(display) = display else { return Ok(()); };
    let (device, window) = match payload {
        GdkEventPayload::Crossing { pointer, subwindow, .. } => (pointer.device.as_ref(), subwindow.as_ref()),
        GdkEventPayload::Proximity { device, .. } => (device.as_ref(), None),
        GdkEventPayload::Selection { requestor, .. } => (None, requestor.as_ref()),
        GdkEventPayload::OwnerChange { owner, .. } => (None, owner.as_ref()),
        GdkEventPayload::GrabBroken { grab_window, .. } => (None, grab_window.as_ref()),
        p => (p.pointer().and_then(|p| p.device.as_ref()), None),
    };
    if device.is_some_and(|d| d.get_display() != *display) || window.is_some_and(|w| w.display() != display) {
        return Err(foreign_display());
    }
    Ok(())
}

struct GdkMotionHintEntry {
    device: WeakGdkDevice,
    connection: Option<crate::x11::X11RequestSerial>,
    serial: u64,
    pending: usize,
}

struct GdkNativeMotionHintsInner {
    display: crate::gdk_desktop::WeakGdkNativeDisplay,
    identity: GdkDisplay,
    entries: RefCell<Vec<GdkMotionHintEntry>>,
}

#[derive(Clone)]
pub(crate) struct GdkNativeMotionHints(Rc<GdkNativeMotionHintsInner>);

#[derive(Debug)]
pub(crate) enum GdkMotionHintAdmission {
    Suppressed,
    #[allow(dead_code)]
    Queued { hint: bool },
    Deferred(GdkDeferredMotion),
}

pub(crate) struct GdkDeferredMotion {
    event: GdkEvent,
    window: GdkWindow,
    expanded_serial: u64,
    selected: GdkEventMask,
}

impl fmt::Debug for GdkDeferredMotion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GdkDeferredMotion").field("expanded_serial", &self.expanded_serial).field("selected", &self.selected).finish_non_exhaustive()
    }
}

impl GdkDeferredMotion {
    pub fn retry(self, hints: &GdkNativeMotionHints, queues: &GdkEventQueues) -> Result<GdkMotionHintAdmission, ToolkitError> {
        hints.admit_native_motion(queues, self.event, &self.window, self.expanded_serial, self.selected)
    }
}

pub(crate) struct GdkMotionRearm { owner: GdkNativeMotionHints, device: WeakGdkDevice }

impl GdkMotionRearm {
    pub(crate) async fn finish_for_window(&self, window: &GdkWindow) -> Result<(), ToolkitError> {
        let device = self.device.upgrade().ok_or_else(hint_stale)?;
        self.owner.enable_for_window_after_query(window, &device, None).await
    }
}

impl Drop for GdkMotionRearm {
    fn drop(&mut self) {
        let Some(device) = self.device.upgrade() else { return; };
        let mut entries = self.owner.0.entries.borrow_mut();
        if let Some(i) = entries.iter().position(|e| e.device.matches(&device)) {
            entries[i].pending -= 1;
            if entries[i].pending == 0 && entries[i].connection.is_none() { entries.remove(i); }
        }
    }
}

impl GdkNativeMotionHints {
    pub(crate) fn for_native_display(display: &crate::gdk_desktop::GdkNativeDisplay) -> Self {
        Self(Rc::new(GdkNativeMotionHintsInner {
            display: display.downgrade(), identity: display.identity(), entries: RefCell::new(Vec::new()),
        }))
    }

    fn native_display(&self) -> Result<crate::gdk_desktop::GdkNativeDisplay, ToolkitError> {
        self.0.display.upgrade().filter(|d| !d.is_closed()).ok_or_else(hint_stale)
    }

    fn validate_device(&self, device: &GdkDevice) -> Result<(), ToolkitError> {
        self.native_display()?;
        if device.is_retired() { return Err(hint_stale()); }
        if device.get_display() != self.0.identity { return Err(foreign_display()); }
        Ok(())
    }

    fn with_entry<R>(&self, device: &GdkDevice, f: impl FnOnce(&mut GdkMotionHintEntry) -> R) -> R {
        let mut entries = self.0.entries.borrow_mut();
        entries.retain(|e| e.device.upgrade().is_some_and(|d| !d.is_retired()));
        let idx = match entries.iter().position(|e| e.device.matches(device)) {
            Some(i) => i,
            None => {
                entries.push(GdkMotionHintEntry { device: device.downgrade(), connection: None, serial: MOTION_HINT_BLOCKED_SERIAL, pending: 0 });
                entries.len() - 1
            }
        };
        f(&mut entries[idx])
    }

    pub(crate) async fn enable_for_window_after_query(&self, window: &GdkWindow, device: &GdkDevice, query_serial: Option<u64>) -> Result<(), ToolkitError> {
        let display = self.native_display()?;
        self.validate_device(device)?;
        if window.get_display() != self.0.identity || window.is_destroyed() { return Err(foreign_display()); }
        let serial = display.request_serial_snapshot().await
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk motion hint: native: {e:?}")))?;
        self.validate_device(device)?;
        if window.is_destroyed() || !serial.is_for_window(window.native_window()) { return Err(hint_stale()); }
        let boundary = serial.next_sequence().saturating_sub(1);
        let threshold = query_serial.map_or(boundary, |q| q.min(boundary));
        self.with_entry(device, |e| { e.serial = e.serial.min(threshold); e.connection = Some(serial); });
        Ok(())
    }

    pub(crate) fn begin_rearm(&self, device: &GdkDevice) -> Result<GdkMotionRearm, ToolkitError> {
        self.validate_device(device)?;
        self.with_entry(device, |e| e.pending += 1);
        Ok(GdkMotionRearm { owner: self.clone(), device: device.downgrade() })
    }

    pub(crate) fn admit_window_motion(&self, queues: &GdkEventQueues, observed: &crate::x11::X11ObservedMessage, window: &GdkWindow) -> Result<GdkMotionHintAdmission, ToolkitError> {
        self.admit_observed_motion(queues, observed, window, window.get_events())
    }

    pub(crate) fn admit_observed_motion(&self, queues: &GdkEventQueues, observed: &crate::x11::X11ObservedMessage, window: &GdkWindow, selected: GdkEventMask) -> Result<GdkMotionHintAdmission, ToolkitError> {
        let serial = observed.event_serial().ok_or_else(|| evt_err(ErrorKind::InvalidArgument, "gdk motion hint: unqualified serial"))?;
        if !serial.is_for_window(window.native_window()) { return Err(foreign_display()); }
        let crate::x11::X11ServerMessage::Event(native) = observed.message() else { return Err(payload_mismatch()); };
        let event = window.translate_motion_event(native)
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk motion hint: window: {e:?}")))?
            .ok_or_else(payload_mismatch)?;
        self.admit_native_motion(queues, event, window, serial.sequence(), selected)
    }

    pub(crate) fn admit_native_motion(
        &self, queues: &GdkEventQueues, mut event: GdkEvent, window: &GdkWindow, expanded_serial: u64, selected: GdkEventMask,
    ) -> Result<GdkMotionHintAdmission, ToolkitError> {
        self.native_display()?;
        if event.event_type != GdkEventType::MotionNotify { return Err(payload_mismatch()); }
        event.validate_for_display(&self.0.identity)?;
        let ew = event.get_window().ok_or_else(missing_window)?;
        if window.is_destroyed() || window.get_display() != self.0.identity || ew.native_id() != u64::from(window.native_window().id()) {
            return Err(foreign_display());
        }
        let GdkEventPayload::Motion { pointer, .. } = &event.payload else { return Err(payload_mismatch()); };
        let device = pointer.device.clone().ok_or_else(|| evt_err(ErrorKind::NotFound, "gdk event: missing device"))?;
        self.validate_device(&device)?;
        if !selected.selects_motion(pointer.state) { return Ok(GdkMotionHintAdmission::Suppressed); }
        let hint = selected.contains(GdkEventMask::POINTER_MOTION_HINT);
        if hint {
            let (conn, serial, pending) = self.0.entries.borrow().iter().find(|e| e.device.matches(&device))
                .map_or((None, MOTION_HINT_BLOCKED_SERIAL, false), |e| (e.connection, e.serial, e.pending != 0));
            if conn.is_some_and(|c| !c.is_for_window(window.native_window())) { return Err(foreign_display()); }
            if pending { return Ok(GdkMotionHintAdmission::Deferred(GdkDeferredMotion { event, window: window.clone(), expanded_serial, selected })); }
            if conn.is_none() || (serial != 0 && expanded_serial < serial) { return Ok(GdkMotionHintAdmission::Suppressed); }
        }
        if let GdkEventPayload::Motion { is_hint, .. } = &mut event.payload { *is_hint = hint; }
        queues.push_native(&self.0.identity, event)?;
        if hint {
            if let Some(e) = self.0.entries.borrow_mut().iter_mut().find(|e| e.device.matches(&device)) {
                e.serial = MOTION_HINT_BLOCKED_SERIAL;
            }
        }
        Ok(GdkMotionHintAdmission::Queued { hint })
    }
}

pub(crate) trait GdkEventPoller {
    fn poll_event(&self, display: &GdkDisplay) -> Result<Option<GdkEvent>, ToolkitError>;
}

pub(crate) type GdkEventHandler = Rc<dyn Fn(&GdkEvent)>;

struct DisplayQueue {
    polling: Rc<Cell<bool>>,
    display: GdkDisplay,
    events: VecDeque<GdkEvent>,
    poller: Option<Rc<dyn GdkEventPoller>>,
    wakeup: Option<Waker>,
    paused: u32,
    flushed: usize,
}

impl DisplayQueue {
    fn deliverable(&self) -> bool { !self.events.is_empty() && (self.paused == 0 || self.flushed != 0) }
    fn pop_deliverable(&mut self) -> Option<GdkEvent> {
        if !self.deliverable() { return None; }
        self.flushed = self.flushed.saturating_sub(1);
        self.events.pop_front()
    }
    fn remove_at(&mut self, index: usize) -> Option<GdkEvent> {
        if index < self.flushed { self.flushed -= 1; }
        self.events.remove(index)
    }
}

#[doc(hidden)]
pub struct QueueState {
    displays: Vec<DisplayQueue>,
    default: Option<GdkDisplay>,
    handler: Option<GdkEventHandler>,
}

impl QueueState {
    fn queue(&mut self, display: &GdkDisplay) -> Option<&mut DisplayQueue> {
        self.displays.iter_mut().find(|q| &q.display == display)
    }
    fn take_wakeup(&mut self, display: &GdkDisplay) -> Option<Waker> { self.queue(display)?.wakeup.take() }
}

fn wake(wakeup: Option<Waker>) { if let Some(w) = wakeup { w.wake(); } }

#[derive(Clone)]
pub struct GdkEventQueues(Rc<RefCell<QueueState>>);
crate::impl_rc_handle!(GdkEventQueues => RefCell<QueueState>);
pub(crate) type WeakGdkEventQueues = crate::handle::WeakHandle<GdkEventQueues>;

impl Default for GdkEventQueues { fn default() -> Self { Self::new() } }

impl GdkEventQueues {
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(QueueState { displays: Vec::new(), default: None, handler: None })))
    }

    pub(crate) fn add_display(&self, display: GdkDisplay, poller: Option<Rc<dyn GdkEventPoller>>) -> Result<(), ToolkitError> {
        if display.is_closed() { return Err(display_closed()); }
        let mut state = self.0.borrow_mut();
        if let Some(q) = state.queue(&display) {
            let prev = std::mem::replace(&mut q.poller, poller);
            drop(state);
            drop(prev);
            return Ok(());
        }
        if state.default.is_none() { state.default = Some(display.clone()); }
        state.displays.push(DisplayQueue { polling: Rc::new(Cell::new(false)), display, events: VecDeque::new(), poller, wakeup: None, paused: 0, flushed: 0 });
        Ok(())
    }

    pub(crate) fn flush_display(&self, display: &GdkDisplay) {
        if let Some(q) = self.0.borrow_mut().queue(display) { q.flushed = q.events.len(); }
    }

    pub(crate) fn pause_display(&self, display: &GdkDisplay) -> bool {
        let mut s = self.0.borrow_mut();
        let Some(q) = s.queue(display) else { return false; };
        q.paused += 1;
        true
    }

    pub(crate) fn unpause_display(&self, display: &GdkDisplay) {
        let wakeup = {
            let mut s = self.0.borrow_mut();
            let Some(q) = s.queue(display) else { return; };
            q.paused = q.paused.saturating_sub(1);
            if q.paused == 0 && !q.events.is_empty() { q.wakeup.take() } else { None }
        };
        wake(wakeup);
    }

    fn display_paused(&self, display: &GdkDisplay) -> bool {
        self.0.borrow().displays.iter().any(|q| &q.display == display && q.paused != 0)
    }

    pub(crate) fn watch_display(&self, display: &GdkDisplay, waker: &Waker) -> bool {
        let mut s = self.0.borrow_mut();
        let Some(q) = s.queue(display) else { return false; };
        let prev = q.wakeup.replace(waker.clone());
        drop(s);
        drop(prev);
        true
    }

    pub(crate) fn has_handler(&self) -> bool { self.0.borrow().handler.is_some() }

    pub(crate) fn prepare_display(&self, display: &GdkDisplay) -> Result<bool, ToolkitError> {
        if !self.has_display_events(display) && !self.display_paused(display) { self.poll_display(display)?; }
        Ok(self.has_display_events(display))
    }

    pub(crate) fn dispatch_display_event(&self, display: &GdkDisplay) -> bool {
        let Some(event) = self.pop_display_event(display) else { return false; };
        let handler = self.0.borrow().handler.clone();
        if let Some(h) = handler { h(&event); }
        true
    }

    pub fn downgrade(&self) -> WeakGdkEventQueues { crate::handle::RcHandle::downgrade(self) }
    pub(crate) fn pop_display_event(&self, display: &GdkDisplay) -> Option<GdkEvent> { self.0.borrow_mut().queue(display)?.pop_deliverable() }
    pub(crate) fn has_display_events(&self, display: &GdkDisplay) -> bool {
        self.0.borrow().displays.iter().any(|q| &q.display == display && q.deliverable())
    }

    pub fn put(&self, event: &GdkEvent) -> Result<(), ToolkitError> {
        let copy = event.copy();
        let mut s = self.0.borrow_mut();
        let display = copy.window_display().cloned().or_else(|| s.default.clone()).ok_or_else(missing_window)?;
        copy.validate_for_display(&display)?;
        let q = s.queue(&display).ok_or_else(foreign_display)?;
        if display.is_closed() { return Err(display_closed()); }
        q.events.push_back(copy);
        let wakeup = q.wakeup.take();
        drop(s);
        wake(wakeup);
        Ok(())
    }

    pub fn synthesize_window_state(&self, window: &GdkWindow, unset_flags: u32, set_flags: u32) -> Result<(), GdkWindowError> {
        self.synthesize_state(window, unset_flags, set_flags, true)
    }
    pub(crate) fn synthesize_mapping_state(&self, window: &GdkWindow, unset_flags: u32, set_flags: u32) -> Result<(), GdkWindowError> {
        self.synthesize_state(window, unset_flags, set_flags, false)
    }

    fn synthesize_state(&self, window: &GdkWindow, unset_flags: u32, set_flags: u32, reconcile: bool) -> Result<(), GdkWindowError> {
        let (before, original, send) = window.state_synthesis_source()?;
        let after = (before | set_flags) & !unset_flags;
        if before == after { return Ok(()); }
        let candidates = if reconcile { window.prepare_state_viewability(after)? } else { Vec::new() };
        if !send {
            window.commit_synthesized_state(after, before);
            return window.reconcile_state_viewability(candidates);
        }
        let mut event = GdkEvent::new(GdkEventType::WindowState);
        event.set_window(Some(window.state_event_window()?)).map_err(win_event_err)?;
        event.native_window_owner = Some(window.clone());
        let display = window.get_display();
        let native_id = u64::from(window.native_window().id());
        let (retired, wakeup) = {
            let mut s = self.0.borrow_mut();
            let q = s.queue(&display).ok_or_else(|| win_event_err(foreign_display()))?;
            if display.is_closed() { return Err(win_event_err(display_closed())); }
            let pending = q.events.iter().position(|e| {
                e.event_type == GdkEventType::WindowState
                    && e.get_window().is_some_and(|id| id.display() == &display && id.native_id() == native_id)
                    && e.native_window_owner.as_ref().is_none_or(|o| o.shares_object_with(window))
            });
            let baseline = if pending.is_some() { original } else { before };
            event.payload = GdkEventPayload::WindowState { changed_mask: after ^ baseline, new_window_state: after };
            let retired = pending.and_then(|i| q.remove_at(i));
            window.commit_synthesized_state(after, baseline);
            q.events.push_back(event);
            (retired, q.wakeup.take())
        };
        drop(retired);
        wake(wakeup);
        window.reconcile_state_viewability(candidates)
    }

    pub fn peek(&self) -> Option<GdkEvent> {
        self.0.borrow().displays.iter().filter(|q| !q.display.is_closed() && q.deliverable())
            .find_map(|q| q.events.front().map(GdkEvent::copy))
    }

    pub fn get(&self) -> Result<Option<GdkEvent>, ToolkitError> {
        let displays: Vec<GdkDisplay> = self.0.borrow().displays.iter().map(|q| q.display.clone()).collect();
        for d in displays {
            if d.is_closed() { continue; }
            if let Some(e) = self.pop_display_event(&d) { return Ok(Some(e)); }
            if self.display_paused(&d) { continue; }
            self.poll_display(&d)?;
            if let Some(e) = self.pop_display_event(&d) { return Ok(Some(e)); }
        }
        Ok(None)
    }

    fn poll_display(&self, display: &GdkDisplay) -> Result<(), ToolkitError> {
        let (poller, guard) = {
            let mut s = self.0.borrow_mut();
            let Some(q) = s.queue(display) else { return Ok(()); };
            let Some(poller) = q.poller.clone().filter(|_| !q.polling.get()) else { return Ok(()); };
            q.polling.set(true);
            (poller, EventPollGuard(q.polling.clone()))
        };
        let observed = poller.poll_event(display)?;
        if let Some(e) = &observed { e.validate_for_display(display)?; }
        let mut s = self.0.borrow_mut();
        let q = s.queue(display).ok_or_else(foreign_display)?;
        if display.is_closed() { return Err(display_closed()); }
        let wakeup = if let Some(event) = observed {
            let generated = display.native_click_event(&event)?;
            q.events.push_back(event);
            q.events.extend(generated);
            q.wakeup.take()
        } else { None };
        drop(s);
        drop(guard);
        wake(wakeup);
        Ok(())
    }

    pub fn handler_set(&self, handler: Option<GdkEventHandler>) {
        let (old, wakeups) = {
            let mut s = self.0.borrow_mut();
            let old = std::mem::replace(&mut s.handler, handler);
            let wakeups: Vec<_> = s.displays.iter_mut().filter_map(|q| q.wakeup.take()).collect();
            (old, wakeups)
        };
        drop(old);
        wakeups.into_iter().for_each(Waker::wake);
    }

    pub(crate) fn push_native(&self, display: &GdkDisplay, event: GdkEvent) -> Result<(), ToolkitError> {
        event.validate_for_display(display)?;
        if display.is_closed() { return Err(display_closed()); }
        let mut s = self.0.borrow_mut();
        let q = s.queue(display).ok_or_else(foreign_display)?;
        let generated = display.native_click_event(&event)?;
        q.events.push_back(event);
        q.events.extend(generated);
        let wakeup = s.take_wakeup(display);
        drop(s);
        wake(wakeup);
        Ok(())
    }
}

struct EventPollGuard(Rc<Cell<bool>>);
impl Drop for EventPollGuard { fn drop(&mut self) { self.0.set(false); } }

struct GdkClickObservation {
    window: u64,
    lifetime: std::rc::Weak<RefCell<GdkEventWindowDefaults>>,
    button: u32,
    time: u32,
    position: GdkEventPoint,
}

struct GdkDeviceClicks {
    device: Option<WeakGdkDevice>,
    source: Option<WeakGdkDevice>,
    history: [Option<GdkClickObservation>; 2],
}

#[derive(Default)]
pub(crate) struct GdkClickState { devices: Vec<GdkDeviceClicks> }

impl GdkClickState {
    pub(crate) fn clear(&mut self) { self.devices.clear(); }

    pub(crate) fn remove_device(&mut self, device: &GdkDevice) {
        let m = |k: &Option<WeakGdkDevice>| k.as_ref().is_some_and(|k| k.matches(device));
        self.devices.retain(|e| !m(&e.device) && !m(&e.source));
    }

    pub(crate) fn observe(&mut self, display: &GdkDisplay, event: &GdkEvent, policy: crate::gdk_desktop::GdkClickPolicy) -> Result<Option<GdkEvent>, ToolkitError> {
        event.validate_for_display(display)?;
        self.devices.retain_mut(|e| {
            for c in &mut e.history { if c.as_ref().is_some_and(|c| c.lifetime.strong_count() == 0) { *c = None; } }
            e.device.as_ref().is_none_or(|d| d.upgrade().is_some_and(|d| !d.is_retired()))
        });
        if event.get_event_type() == GdkEventType::Destroy {
            if let Some(w) = event.window.as_ref() {
                let lt = Rc::downgrade(&w.defaults);
                for e in &mut self.devices {
                    if e.history.iter().flatten().any(|c| c.window == w.window.native_id() && c.lifetime.ptr_eq(&lt)) {
                        e.history = [None, None];
                        e.source = None;
                    }
                }
            }
            return Ok(None);
        }
        if event.get_event_type() != GdkEventType::ButtonPress { return Ok(None); }
        let window = event.window.as_ref().ok_or_else(missing_window)?;
        let lt = Rc::downgrade(&window.defaults);
        let GdkEventPayload::Button { pointer, button } = &event.payload else { return Err(payload_mismatch()); };
        let (device, source) = (event.get_device(), event.get_source_device());
        if device.iter().chain(source.iter()).any(GdkDevice::is_retired) {
            return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument,
                format!("gdk event: device: {:?}", evt_err(ErrorKind::InvalidArgument, "gdk device: retired"))));
        }
        let same = |k: &Option<WeakGdkDevice>, c: &Option<GdkDevice>| match (k, c) {
            (None, None) => true,
            (Some(k), Some(c)) => k.upgrade().is_some_and(|k| &k == c),
            _ => false,
        };
        let idx = match self.devices.iter().position(|e| same(&e.device, &device)) {
            Some(i) => i,
            None => {
                self.devices.push(GdkDeviceClicks { device: device.as_ref().map(GdkDevice::downgrade), source: None, history: [None, None] });
                self.devices.len() - 1
            }
        };
        let entry = &mut self.devices[idx];
        let same_src = same(&entry.source, &source);
        let matches = |old: Option<&GdkClickObservation>, interval: u32| {
            old.is_some_and(|o| {
                pointer.time < o.time.wrapping_add(interval)
                    && o.window == window.window.native_id() && o.lifetime.ptr_eq(&lt) && o.lifetime.strong_count() != 0
                    && o.button == *button && same_src
                    && (pointer.position.x - o.position.x).abs() <= f64::from(policy.distance)
                    && (pointer.position.y - o.position.y).abs() <= f64::from(policy.distance)
            })
        };
        let multiple = if matches(entry.history[1].as_ref(), policy.time_ms.wrapping_mul(2)) {
            entry.history = [None, None];
            entry.source = None;
            Some(GdkEventType::TripleButtonPress)
        } else {
            let double = matches(entry.history[0].as_ref(), policy.time_ms);
            entry.history[1] = if double { entry.history[0].take() } else { None };
            entry.history[0] = Some(GdkClickObservation {
                window: window.window.native_id(), lifetime: lt, button: *button, time: pointer.time, position: pointer.position,
            });
            entry.source = source.as_ref().map(GdkDevice::downgrade);
            double.then_some(GdkEventType::DoubleButtonPress)
        };
        Ok(multiple.map(|kind| { let mut g = event.copy(); g.event_type = kind; g }))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GdkEventMask(u32);

impl GdkEventMask {
    pub const EXPOSURE: Self = Self(1 << 1);
    pub const POINTER_MOTION: Self = Self(1 << 2);
    pub(crate) const POINTER_MOTION_HINT: Self = Self(1 << 3);
    pub const BUTTON_MOTION: Self = Self(1 << 4);
    pub const BUTTON1_MOTION: Self = Self(1 << 5);
    pub(crate) const BUTTON2_MOTION: Self = Self(1 << 6);
    pub(crate) const BUTTON3_MOTION: Self = Self(1 << 7);
    pub const BUTTON_PRESS: Self = Self(1 << 8);
    pub const BUTTON_RELEASE: Self = Self(1 << 9);
    pub(crate) const KEY_PRESS: Self = Self(1 << 10);
    pub(crate) const KEY_RELEASE: Self = Self(1 << 11);
    pub(crate) const ENTER_NOTIFY: Self = Self(1 << 12);
    pub(crate) const LEAVE_NOTIFY: Self = Self(1 << 13);
    pub(crate) const FOCUS_CHANGE: Self = Self(1 << 14);
    pub const STRUCTURE: Self = Self(1 << 15);
    pub const PROPERTY_CHANGE: Self = Self(1 << 16);
    pub(crate) const VISIBILITY_NOTIFY: Self = Self(1 << 17);
    pub(crate) const PROXIMITY_IN: Self = Self(1 << 18);
    pub(crate) const PROXIMITY_OUT: Self = Self(1 << 19);
    pub const SUBSTRUCTURE: Self = Self(1 << 20);
    pub const SCROLL: Self = Self(1 << 21);
    pub(crate) const TOUCH: Self = Self(1 << 22);
    pub const SMOOTH_SCROLL: Self = Self(1 << 23);
    pub(crate) const TOUCHPAD_GESTURE: Self = Self(1 << 24);
    pub const ALL: Self = Self(0x3fffffe);

    pub const fn from_bits(bits: u32) -> Option<Self> { if bits & !Self::ALL.0 == 0 { Some(Self(bits)) } else { None } }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
    pub const fn intersection(self, other: Self) -> Self { Self(self.0 & other.0) }
    pub const fn difference(self, other: Self) -> Self { Self(self.0 & !other.0) }

    pub(crate) fn selects_motion(self, state: u32) -> bool {
        let buttons = GDK_BUTTON1_MASK | GDK_BUTTON2_MASK | GDK_BUTTON3_MASK | GDK_BUTTON4_MASK | GDK_BUTTON5_MASK;
        self.contains(Self::POINTER_MOTION)
            || (self.contains(Self::BUTTON_MOTION) && state & buttons != 0)
            || (self.contains(Self::BUTTON1_MOTION) && state & GDK_BUTTON1_MASK != 0)
            || (self.contains(Self::BUTTON2_MOTION) && state & GDK_BUTTON2_MASK != 0)
            || (self.contains(Self::BUTTON3_MOTION) && state & GDK_BUTTON3_MASK != 0)
    }

    pub(crate) fn core_selection(self) -> (crate::x11::X11EventMask, Self) { self.core_selection_for_window(false) }

    pub(crate) fn core_selection_for_window(self, native_hints: bool) -> (crate::x11::X11EventMask, Self) {
        use crate::x11::X11EventMask as X;
        let mappings = [
            (Self::EXPOSURE, 1 << 15), (Self::POINTER_MOTION, 1 << 6), (Self::BUTTON_PRESS, 1 << 2),
            (Self::BUTTON_RELEASE, 1 << 3), (Self::KEY_PRESS, 1 << 0), (Self::KEY_RELEASE, 1 << 1),
            (Self::ENTER_NOTIFY, 1 << 4), (Self::LEAVE_NOTIFY, 1 << 5), (Self::FOCUS_CHANGE, 1 << 21),
            (Self::STRUCTURE, 1 << 17), (Self::PROPERTY_CHANGE, 1 << 22),
            (Self::VISIBILITY_NOTIFY, X::VISIBILITY.bits()), (Self::SUBSTRUCTURE, X::SUBSTRUCTURE.bits()),
            (Self::SCROLL, 1 << 2), (Self::BUTTON_MOTION, 1 << 13), (Self::BUTTON1_MOTION, 1 << 8),
            (Self::BUTTON2_MOTION, 1 << 9), (Self::BUTTON3_MOTION, 1 << 10),
        ];
        let mut native = if native_hints && self.contains(Self::POINTER_MOTION_HINT) { X::POINTER_MOTION_HINT.bits() } else { 0 };
        let mut supported = self.0 & Self::POINTER_MOTION_HINT.0;
        for (logical, wire) in mappings {
            if self.0 & logical.0 != 0 { native |= wire; supported |= logical.0; }
        }
        (X::from_bits(native).expect("supported core mapping"), Self(self.0 & !supported))
    }

    pub(crate) fn from_core_selection(mask: crate::x11::X11EventMask) -> Self {
        use crate::x11::X11EventMask as X;
        let mappings = [
            (1 << 0, Self::KEY_PRESS), (1 << 1, Self::KEY_RELEASE), (1 << 2, Self::BUTTON_PRESS.union(Self::SCROLL)),
            (1 << 3, Self::BUTTON_RELEASE), (1 << 4, Self::ENTER_NOTIFY), (1 << 5, Self::LEAVE_NOTIFY),
            (1 << 6, Self::POINTER_MOTION), (1 << 8, Self::BUTTON1_MOTION), (1 << 9, Self::BUTTON2_MOTION),
            (1 << 10, Self::BUTTON3_MOTION), (1 << 13, Self::BUTTON_MOTION), (1 << 15, Self::EXPOSURE),
            (X::VISIBILITY.bits(), Self::VISIBILITY_NOTIFY), (X::STRUCTURE.bits(), Self::STRUCTURE),
            (X::SUBSTRUCTURE.bits(), Self::SUBSTRUCTURE), (1 << 21, Self::FOCUS_CHANGE),
            (X::PROPERTY_CHANGED.bits(), Self::PROPERTY_CHANGE),
        ];
        mappings.into_iter().filter(|(w, _)| mask.bits() & w != 0).fold(Self::default(), |a, (_, l)| a.union(l))
    }
}
