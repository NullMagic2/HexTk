//! Module: hex_toolkit::gdk_device
//! Purpose: Own device hierarchies, axis/key mappings, tablet tools, seats, and native X11/XI2 routing.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::{
    GdkCursor, GdkDisplay, GdkNativeDesktopError, GdkNativeDisplay, GdkNativeInputPointer,
    GdkNativeScreen, GdkScreen, WeakGdkNativeDisplay,
};
use crate::gdk_event::{GdkCrossingMode, GdkEventMask, GdkNotifyType};
use crate::gdk_values::GdkAtom;
use crate::gdk_window::{GdkWindow, GdkWindowDisplay};
use crate::signal::{HandlerId, Signal};
use crate::x11::input::{X11InputClass, X11InputDetails, X11InputDeviceId, X11InputDeviceUse};
use crate::x11::{X11PeerWindow, X11Request};
use crate::x11_worker::{X11Operation, X11OperationResult};
use std::cell::{Cell, Ref, RefCell};
use std::io::Write;
use std::rc::{Rc, Weak};
use std::sync::Arc;

const X11_FIRST_EXTENSION_OPCODE: u8 = 128;
const GDK_SEAT_CURRENT_TIME: u32 = 0;
const WINDOW_AT_POSITION_ATTEMPTS: usize = 3;
const NATIVE_TAPPING_ITEMS: u32 = 1;
const NATIVE_PRODUCT_ITEMS: u32 = 2;
const NATIVE_PRODUCT_UNIT_BYTES: usize = std::mem::size_of::<u32>();
const NATIVE_INPUT_GROUP_SHIFT: u32 = 13;
const NATIVE_SLAVE_ATTACHED: u32 = 1 << 4;
const NATIVE_SLAVE_DETACHED: u32 = 1 << 5;
const NATIVE_DEVICE_ENABLED: u32 = 1 << 6;
const NATIVE_DEVICE_DISABLED: u32 = 1 << 7;
const NATIVE_AXIS_LABELS: &[(&[u8], GdkAxisUse)] = &[
    (b"Abs X", GdkAxisUse::X), (b"Abs Y", GdkAxisUse::Y),
    (b"Abs Pressure", GdkAxisUse::Pressure), (b"Abs Tilt X", GdkAxisUse::XTilt),
    (b"Abs Tilt Y", GdkAxisUse::YTilt), (b"Abs Wheel", GdkAxisUse::Wheel),
];

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, kind, msg)
}
fn err_msg(kind: ErrorKind, msg: String) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Native, kind, msg)
}
fn native_device_error(error: GdkNativeDesktopError) -> ToolkitError {
    if error.is(ErrorKind::Stale) { err(ErrorKind::Stale, "gdk device: stale observation") } else { error }
}

// GDK window-mode translation: keep resolution aspect centered inside window; fallback to screen size.
fn window_axis_coordinate(axes: &[GdkDeviceAxis], index: usize, value: f64, window: [f64; 2], screen: [f64; 2]) -> Option<f64> {
    let axis = &axes[index];
    if !matches!(axis.use_, GdkAxisUse::X | GdkAxisUse::Y) { return None; }
    let find = |use_| axes.iter().find(|c| c.use_ == use_);
    let (xa, ya) = (find(GdkAxisUse::X)?, find(GdkAxisUse::Y)?);
    let (dw, xmin) = if xa.maximum - xa.minimum > 0.0 { (xa.maximum - xa.minimum, xa.minimum) } else { (screen[0], 0.0) };
    let (dh, ymin) = if ya.maximum - ya.minimum > 0.0 { (ya.maximum - ya.minimum, ya.minimum) } else { (screen[1], 0.0) };
    let (xr, yr) = if xa.resolution == 0.0 || ya.resolution == 0.0 { (1.0, 1.0) } else { (xa.resolution, ya.resolution) };
    let (xs, ys, xo, yo) = if ((dh * yr) / (dw * xr)) * window[0] >= window[1] {
        let xs = window[0] / dw;
        let ys = (xs * xr) / yr;
        (xs, ys, 0.0, -(dh * ys - window[1]) / 2.0)
    } else {
        let ys = window[1] / dh;
        let xs = (ys * yr) / xr;
        (xs, ys, -(dw * xs - window[0]) / 2.0, 0.0)
    };
    Some(if axis.use_ == GdkAxisUse::X { xo + xs * (value - xmin) } else { yo + ys * (value - ymin) })
}

fn wait_device<T, E: Into<ToolkitError>>(display: &GdkNativeDisplay, future: impl std::future::Future<Output = Result<T, E>>) -> Result<T, ToolkitError> {
    display.worker().wait_native(future).map_err(|_| err(ErrorKind::Io, "gdk device: invalid backend observation"))?.map_err(Into::into)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkDeviceType { Master, Slave, Floating }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GdkInputSource { Mouse, Pen, Eraser, Cursor, Keyboard, Touchscreen, Touchpad, Trackpoint, TabletPad }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum GdkInputMode { #[default] Disabled, Screen, Window }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum GdkAxisUse { Ignore, X, Y, Pressure, XTilt, YTilt, Wheel, Distance, Rotation, Slider }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GdkAxisFlags(u32);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GdkDeviceAxis {
    pub label: Option<GdkAtom>,
    pub use_: GdkAxisUse,
    pub minimum: f64,
    pub maximum: f64,
    pub resolution: f64,
}
impl GdkDeviceAxis {
    fn normalized_range(&self) -> [f64; 2] {
        match self.use_ {
            GdkAxisUse::X | GdkAxisUse::Y => [0.0, 0.0],
            GdkAxisUse::XTilt | GdkAxisUse::YTilt => [-1.0, 1.0],
            _ => [0.0, 1.0],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct GdkDeviceKey { pub keyval: u32, pub modifiers: u32 }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkDeviceToolType { #[default] Unknown, Pen, Eraser, Brush, Pencil, Airbrush, Mouse, Lens }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GdkDeviceTool(Rc<GdkDeviceToolProperties>);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GdkDeviceToolProperties {
    pub serial: u64,
    pub hardware_id: u64,
    pub tool_type: GdkDeviceToolType,
    pub axes: GdkAxisFlags,
}
impl GdkDeviceTool {
    pub fn new(properties: GdkDeviceToolProperties) -> Self { Self(Rc::new(properties)) }
    pub(crate) fn get_serial(&self) -> u64 { self.0.serial }
    pub(crate) fn get_hardware_id(&self) -> u64 { self.0.hardware_id }
    pub fn same_object(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct GdkPadLayout;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GdkDeviceWindow { display: GdkDisplay, native_id: u64 }
impl GdkDeviceWindow {
    pub fn new(display: &GdkDisplay, native_id: u64) -> Result<Self, ToolkitError> {
        display.ensure_open()?;
        if native_id == 0 { return Err(err(ErrorKind::Io, "gdk device: invalid backend observation")); }
        Ok(Self { display: display.clone(), native_id })
    }
    pub fn display(&self) -> &GdkDisplay { &self.display }
    pub fn native_id(&self) -> u64 { self.native_id }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GdkDevicePosition { pub screen: GdkScreen, pub x: f64, pub y: f64 }

pub(crate) struct GdkDeviceCrossingPosition { pub x: f64, pub y: f64, pub root_x: f64, pub root_y: f64 }

#[derive(Clone, Debug)]
pub struct GdkDeviceWindowPointer {
    pub x: f64,
    pub y: f64,
    pub root_x: f64,
    pub root_y: f64,
    pub root: Option<X11PeerWindow>,
    pub child: Option<X11PeerWindow>,
    pub same_screen: bool,
    pub modifiers: u32,
    request_sequence: Option<u64>,
}
impl GdkDeviceWindowPointer {
    pub(crate) fn request_sequence(&self) -> Option<u64> { self.request_sequence }
}

enum NativePointer {
    Core(crate::x11::X11PointerObservation),
    Xi2(GdkNativeInputPointer),
}
impl NativePointer {
    fn child(&self) -> Option<X11PeerWindow> {
        match self { Self::Core(v) => v.child, Self::Xi2(r) => r.observation.child }
    }
    fn window_position(&self) -> (f64, f64) {
        match self {
            Self::Core(v) => (f64::from(v.x), f64::from(v.y)),
            Self::Xi2(r) => (r.observation.window_x.to_f64(), r.observation.window_y.to_f64()),
        }
    }
    fn root_position(&self) -> Option<(X11PeerWindow, bool, f64, f64)> {
        match self {
            Self::Core(v) => Some((v.root, v.same_screen, f64::from(v.root_x), f64::from(v.root_y))),
            Self::Xi2(r) => {
                let v = &r.observation;
                Some((v.root, v.same_screen, v.root_x.to_f64(), v.root_y.to_f64()))
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct GdkDeviceWindowAt<T> { pub window: GdkDeviceWindow, pub x: T, pub y: T }

#[derive(Clone)]
struct GrabRequest {
    window: GdkDeviceWindow,
    owner_events: bool,
    event_mask: u32,
    cursor: Option<GdkCursor>,
    time: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkGrabStatus { Success, AlreadyGrabbed, InvalidTime, NotViewable, Frozen, Failed }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GdkDeviceGrabInfo { pub window: GdkDeviceWindow, pub owner_events: bool }

pub(crate) trait GdkDeviceBackend {}

#[derive(Clone, Debug)]
pub(crate) struct GdkDeviceDescriptor {
    pub name: String,
    pub device_type: GdkDeviceType,
    pub source: GdkInputSource,
    pub mode: GdkInputMode,
    #[allow(dead_code)] pub has_cursor: bool,
    #[allow(dead_code)] pub vendor_id: Option<String>,
    #[allow(dead_code)] pub product_id: Option<String>,
    #[allow(dead_code)] pub num_touches: u32,
    pub axes: Vec<GdkDeviceAxis>,
    pub keys: Vec<GdkDeviceKey>,
    pub pad: Option<GdkPadLayout>,
}

struct DeviceState {
    descriptor: GdkDeviceDescriptor,
    associated: Option<Weak<DeviceInner>>,
    seat_owner: Option<Weak<SeatInner>>,
    tool: Option<GdkDeviceTool>,
    last_event_window: Option<GdkDeviceWindow>,
    native: Option<Arc<X11InputDetails>>,
    adopted_core: bool,
    retired: bool,
    last_axes: Vec<f64>,
    scroll_last: Vec<(u16, f64)>,
}

#[doc(hidden)]
pub struct DeviceInner {
    display: GdkDisplay,
    manager: Weak<ManagerInner>,
    state: RefCell<DeviceState>,
    native_queries: RefCell<Option<WeakGdkNativeDisplay>>,
}

#[derive(Clone)]
pub struct GdkDevice(Rc<DeviceInner>);

crate::impl_rc_handle!(GdkDevice => DeviceInner);
pub(crate) type WeakGdkDevice = crate::handle::WeakHandle<GdkDevice>;

impl WeakGdkDevice {
    pub(crate) fn matches(&self, device: &GdkDevice) -> bool {
        self.as_weak().as_ptr() == Rc::as_ptr(&device.0)
    }
}
impl PartialEq for GdkDevice {
    fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
}
impl Eq for GdkDevice {}

impl GdkDevice {
    pub fn downgrade(&self) -> WeakGdkDevice { crate::handle::RcHandle::downgrade(self) }
    fn state(&self) -> Ref<'_, DeviceState> { self.0.state.borrow() }
    pub(crate) fn is_retired(&self) -> bool { self.state().retired }
    pub fn get_display(&self) -> GdkDisplay { self.0.display.clone() }
    pub(crate) fn get_device_manager(&self) -> Option<GdkDeviceManager> { self.0.manager.upgrade().map(GdkDeviceManager) }
    pub(crate) fn get_device_type(&self) -> GdkDeviceType { self.state().descriptor.device_type }
    pub(crate) fn get_source(&self) -> GdkInputSource { self.state().descriptor.source }
    pub(crate) fn get_seat(&self) -> Option<GdkSeat> { self.state().seat_owner.as_ref().and_then(Weak::upgrade).map(GdkSeat) }
    pub(crate) fn get_tool(&self) -> Option<GdkDeviceTool> { self.state().tool.clone() }
    pub(crate) fn get_associated_device(&self) -> Option<GdkDevice> { self.state().associated.as_ref().and_then(Weak::upgrade).map(GdkDevice) }

    pub(crate) fn observe_x11_event(&self, event: &crate::x11::X11Event) -> Result<bool, ToolkitError> {
        if event.synthetic { return Ok(false); }
        match &event.kind {
            crate::x11::X11EventKind::Destroy { window, .. } => self.forget_event_window(u64::from(*window)),
            crate::x11::X11EventKind::Crossing(c) => self.observe_crossing(
                c.entered, u64::from(c.window), u32::from(c.mode), u32::from(c.detail), c.same_screen,
            ),
            _ => Ok(false),
        }
    }

    pub(crate) fn observe_crossing(&self, entered: bool, window: u64, mode: u32, detail: u32, same_screen: bool) -> Result<bool, ToolkitError> {
        if (mode != GdkCrossingMode::Normal as u32 && mode != GdkCrossingMode::Ungrab as u32)
            || detail == GdkNotifyType::Virtual as u32
            || detail >= GdkNotifyType::NonlinearVirtual as u32
        {
            return Ok(false);
        }
        if !entered { return self.forget_event_window(window); }
        self.ensure_core_pointer()?;
        let window = same_screen.then(|| GdkDeviceWindow::new(&self.0.display, window)).transpose()?;
        self.record_event_window(window)?;
        Ok(true)
    }

    fn forget_event_window(&self, left: u64) -> Result<bool, ToolkitError> {
        self.ensure_core_pointer()?;
        let recorded = self.get_last_event_window()?.is_some_and(|w| w.native_id() == left);
        if recorded { self.record_event_window(None)?; }
        Ok(recorded)
    }

    fn ensure_core_pointer(&self) -> Result<(), ToolkitError> {
        self.ensure_pointer()?;
        if self.core_pair_authority() { Ok(()) } else { Err(err(ErrorKind::Unsupported, "gdk device: unsupported")) }
    }

    pub(crate) fn list_slave_devices(&self) -> Vec<GdkDevice> {
        if self.get_device_type() != GdkDeviceType::Master { return Vec::new(); }
        self.get_device_manager().map_or_else(Vec::new, |m| {
            m.list_devices(GdkDeviceType::Slave).into_iter().filter(|d| d.get_associated_device().as_ref() == Some(self)).collect()
        })
    }

    pub(crate) fn get_axis(&self, values: &[f64], use_: GdkAxisUse) -> Result<Option<f64>, ToolkitError> {
        self.ensure_pointer()?;
        let state = self.state();
        if values.len() < state.descriptor.axes.len() {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid axes"));
        }
        Ok(state.descriptor.axes.iter().position(|a| a.use_ == use_).map(|i| values[i]))
    }

    fn seat_owner_is(&self, seat: *const SeatInner) -> bool {
        self.state().seat_owner.as_ref().is_some_and(|o| o.as_ptr() == seat)
    }
    fn set_seat_owner(&self, owner: Option<&Rc<SeatInner>>) {
        let same = match owner {
            Some(o) => self.seat_owner_is(Rc::as_ptr(o)),
            None => self.state().seat_owner.is_none(),
        };
        if !same { self.0.state.borrow_mut().seat_owner = owner.map(Rc::downgrade); }
    }

    pub(crate) fn update_tool(&self, tool: Option<GdkDeviceTool>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let mut state = self.0.state.borrow_mut();
        if state.descriptor.device_type == GdkDeviceType::Master {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
        }
        let same = match (&state.tool, &tool) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_object(b),
            _ => false,
        };
        if same { return Ok(()); }
        state.tool = tool.clone();
        let seat = state.seat_owner.as_ref().and_then(Weak::upgrade).map(GdkSeat);
        drop(state);
        if let (Some(seat), Some(tool)) = (seat, tool) { seat.add_tool(tool); }
        Ok(())
    }

    pub(crate) fn get_last_event_window(&self) -> Result<Option<GdkDeviceWindow>, ToolkitError> {
        self.ensure_pointer()?;
        Ok(self.state().last_event_window.clone())
    }

    fn record_event_window(&self, window: Option<GdkDeviceWindow>) -> Result<(), ToolkitError> {
        self.ensure_pointer()?;
        if !self.core_pair_authority() { return Err(err(ErrorKind::Unsupported, "gdk device: unsupported")); }
        if let Some(w) = &window { self.validate_window(w)?; }
        self.0.state.borrow_mut().last_event_window = window;
        Ok(())
    }

    pub fn get_position(&self) -> Result<(GdkScreen, i32, i32), ToolkitError> {
        self.ensure_pointer()?;
        let source = self.seat_native_source()?.ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        let pos = wait_device(&source.display, self.query_position_on(None))?;
        Ok((pos.screen, rounded_coordinate(pos.x)?, rounded_coordinate(pos.y)?))
    }

    pub(crate) fn get_window_at_position(&self) -> Result<Option<GdkDeviceWindowAt<i32>>, ToolkitError> {
        let display = self.native_sync_display()?.ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        self.ensure_pointer()?;
        self.ensure_slave_grabbed()?;
        let windows = display.native_window_registry().ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        let found = wait_device(&display, self.query_window_at_position_double(&windows))?;
        found.map(|p| Ok(GdkDeviceWindowAt { window: p.window, x: rounded_coordinate(p.x)?, y: rounded_coordinate(p.y)? })).transpose()
    }

    pub fn grab_info_libgtk_only(&self) -> Result<Option<GdkDeviceGrabInfo>, ToolkitError> {
        self.ensure_live()?;
        self.0.display.last_device_grab_info(self)
    }

    pub fn ungrab(&self, time: u32) -> Result<(), ToolkitError> {
        let display = self.native_sync_display()?.ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        wait_device(&display, self.ungrab_async(time))
    }

    fn native_sync_display(&self) -> Result<Option<GdkNativeDisplay>, ToolkitError> {
        self.ensure_live()?;
        if self.0.native_queries.borrow().is_none() { return Ok(None); }
        self.native_display().map(Some)
    }

    fn ensure_slave_grabbed(&self) -> Result<(), ToolkitError> {
        if self.get_device_type() == GdkDeviceType::Slave {
            let grab = self.grab_info_libgtk_only()?.ok_or_else(|| err(ErrorKind::Native, "gdk device: slave not grabbed"))?;
            self.validate_window(&grab.window)?;
        }
        Ok(())
    }

    fn ensure_live(&self) -> Result<(), ToolkitError> {
        self.0.display.ensure_open()?;
        if self.is_retired() { Err(err(ErrorKind::InvalidArgument, "gdk device: retired")) } else { Ok(()) }
    }

    fn ensure_pointer(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.get_source() == GdkInputSource::Keyboard { Err(err(ErrorKind::InvalidArgument, "gdk device: keyboard device")) } else { Ok(()) }
    }

    fn validate_window(&self, window: &GdkDeviceWindow) -> Result<(), ToolkitError> {
        if window.display != self.0.display { Err(err(ErrorKind::InvalidArgument, "gdk desktop: display mismatch")) } else { Ok(()) }
    }
}

#[doc(hidden)]
pub struct ManagerInner {
    display: GdkDisplay,
    native_queries: RefCell<Option<WeakGdkNativeDisplay>>,
    devices: RefCell<Vec<GdkDevice>>,
    client_pointer: RefCell<Option<Weak<DeviceInner>>>,
    client_masters: Cell<Option<[X11InputDeviceId; 2]>>,
    added: Signal<GdkDevice>,
    changed: Signal<GdkDevice>,
    removed: Signal<GdkDevice>,
}

#[derive(Clone)]
pub struct GdkDeviceManager(Rc<ManagerInner>);

crate::impl_rc_handle!(GdkDeviceManager => ManagerInner);

impl Drop for ManagerInner {
    fn drop(&mut self) {
        for device in self.devices.get_mut().iter() {
            let mut s = device.0.state.borrow_mut();
            s.retired = true;
            s.associated = None;
        }
    }
}

impl GdkDeviceManager {
    pub fn new(display: &GdkDisplay) -> Result<Self, ToolkitError> {
        display.ensure_open()?;
        Ok(Self(Rc::new(ManagerInner {
            display: display.clone(),
            native_queries: RefCell::new(None),
            devices: RefCell::new(Vec::new()),
            client_pointer: RefCell::new(None),
            client_masters: Cell::new(None),
            added: Signal::new(),
            changed: Signal::new(),
            removed: Signal::new(),
        })))
    }

    pub fn get_display(&self) -> GdkDisplay { self.0.display.clone() }

    pub(crate) fn bind_native_queries(&self, display: &GdkNativeDisplay) -> Result<(), ToolkitError> {
        self.0.display.ensure_open()?;
        if display.identity() != self.0.display || display.is_closed() {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        let prev = self.0.native_queries.borrow().as_ref().and_then(|s| s.upgrade());
        match prev {
            Some(p) if p.worker().shares_connection_with(&display.worker()) => Ok(()),
            Some(_) => Err(err(ErrorKind::ForeignChild, "gdk device: foreign device")),
            None => { self.0.native_queries.replace(Some(display.downgrade())); Ok(()) }
        }
    }

    fn native_display(&self) -> Result<GdkNativeDisplay, ToolkitError> {
        let display = self.0.native_queries.borrow().as_ref().and_then(|s| s.upgrade())
            .ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        if display.is_closed() || display.identity() != self.0.display {
            return Err(err(ErrorKind::Stale, "gdk device: stale observation"));
        }
        Ok(display)
    }

    pub fn list_devices(&self, device_type: GdkDeviceType) -> Vec<GdkDevice> {
        self.0.devices.borrow().iter().filter(|d| d.get_device_type() == device_type).cloned().collect()
    }

    fn get_client_pointer(&self) -> Option<GdkDevice> {
        self.0.client_pointer.borrow().as_ref().and_then(Weak::upgrade).map(GdkDevice).filter(|d| !d.is_retired())
    }

    pub(crate) fn set_client_pointer(&self, device: Option<&GdkDevice>) -> Result<(), ToolkitError> {
        self.0.display.ensure_open()?;
        if let Some(d) = device {
            self.validate_member(d)?;
            if d.get_device_type() != GdkDeviceType::Master || d.get_source() == GdkInputSource::Keyboard {
                return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
            }
        }
        *self.0.client_pointer.borrow_mut() = device.map(|d| Rc::downgrade(&d.0));
        Ok(())
    }

    fn make_device(&self, descriptor: GdkDeviceDescriptor, native: Option<Arc<X11InputDetails>>, binding: Option<WeakGdkNativeDisplay>) -> GdkDevice {
        GdkDevice(Rc::new(DeviceInner {
            display: self.0.display.clone(),
            manager: Rc::downgrade(&self.0),
            state: RefCell::new(DeviceState {
                descriptor, associated: None, seat_owner: None, tool: None, last_event_window: None,
                native, adopted_core: false, retired: false, last_axes: Vec::new(), scroll_last: Vec::new(),
            }),
            native_queries: RefCell::new(binding),
        }))
    }

    pub(crate) fn add_device(&self, descriptor: GdkDeviceDescriptor, _backend: Option<Rc<dyn GdkDeviceBackend>>) -> Result<GdkDevice, ToolkitError> {
        self.0.display.ensure_open()?;
        validate_descriptor(&descriptor)?;
        if descriptor.device_type == GdkDeviceType::Slave {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
        }
        let device = self.make_device(descriptor, None, None);
        self.0.devices.borrow_mut().push(device.clone());
        self.0.added.emit(&device);
        Ok(device)
    }

    fn attach_slave(&self, device: &GdkDevice, master: Option<&GdkDevice>) -> Result<(), ToolkitError> {
        self.validate_member(device)?;
        if device.get_device_type() == GdkDeviceType::Master {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
        }
        if let Some(m) = master {
            self.validate_member(m)?;
            if m.get_device_type() != GdkDeviceType::Master || (m.get_source() == GdkInputSource::Keyboard) != (device.get_source() == GdkInputSource::Keyboard) {
                return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
            }
        }
        if let Some(old) = device.get_associated_device() {
            self.set_association(device, None);
            self.0.changed.emit(&old);
            if let Some(seat) = old.get_seat() { seat.reconcile(); }
        }
        if let Some(m) = master {
            self.set_association(device, Some(m));
            if let Some(seat) = m.get_seat() { seat.reconcile(); }
            self.0.changed.emit(m);
        }
        self.0.changed.emit(device);
        Ok(())
    }

    pub(crate) fn pair_masters(&self, pointer: &GdkDevice, keyboard: &GdkDevice) -> Result<(), ToolkitError> {
        self.validate_member(pointer)?;
        self.validate_member(keyboard)?;
        if pointer == keyboard
            || pointer.get_device_type() != GdkDeviceType::Master || keyboard.get_device_type() != GdkDeviceType::Master
            || pointer.get_source() == GdkInputSource::Keyboard || keyboard.get_source() != GdkInputSource::Keyboard
            || pointer.get_associated_device().is_some() || keyboard.get_associated_device().is_some()
        {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
        }
        pointer.0.state.borrow_mut().associated = Some(Rc::downgrade(&keyboard.0));
        keyboard.0.state.borrow_mut().associated = Some(Rc::downgrade(&pointer.0));
        self.0.changed.emit(pointer);
        self.0.changed.emit(keyboard);
        Ok(())
    }

    fn replace_axes(&self, device: &GdkDevice, axes: Vec<GdkDeviceAxis>) -> Result<(), ToolkitError> {
        self.validate_member(device)?;
        validate_axes(&axes)?;
        if device.get_source() == GdkInputSource::Keyboard && !axes.is_empty() {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid axes"));
        }
        device.0.state.borrow_mut().descriptor.axes = axes;
        Ok(())
    }

    fn remove_device_sparing(&self, device: &GdkDevice, leaving: impl Fn(&GdkDevice) -> bool) -> Result<(), ToolkitError> {
        self.validate_member(device)?;
        let seat = device.get_seat();
        {
            let mut s = device.0.state.borrow_mut();
            s.retired = true;
            s.associated = None;
        }
        self.0.devices.borrow_mut().retain(|p| p != device);
        let mut cp = self.0.client_pointer.borrow_mut();
        if cp.as_ref().is_some_and(|p| p.as_ptr() == Rc::as_ptr(&device.0)) { *cp = None; }
        drop(cp);
        if let Some(seat) = seat { seat.reconcile(); }
        let peers: Vec<GdkDevice> = self.0.devices.borrow().iter()
            .filter(|p| p.get_associated_device().as_ref() == Some(device) && !leaving(p))
            .map(|p| {
                let mut s = p.0.state.borrow_mut();
                s.associated = None;
                if s.descriptor.device_type == GdkDeviceType::Slave { s.descriptor.device_type = GdkDeviceType::Floating; }
                p.clone()
            }).collect();
        for peer in peers { self.0.changed.emit(&peer); }
        self.0.removed.emit(device);
        Ok(())
    }

    pub(crate) fn on_device_removed(&self, callback: impl Fn(&GdkDevice) + 'static) -> HandlerId {
        self.0.removed.connect(callback)
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.added.disconnect(id) || self.0.changed.disconnect(id) || self.0.removed.disconnect(id)
    }

    fn validate_member(&self, device: &GdkDevice) -> Result<(), ToolkitError> {
        device.ensure_live()?;
        if device.0.manager.as_ptr() != Rc::as_ptr(&self.0) {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        Ok(())
    }

    fn set_association(&self, device: &GdkDevice, associated: Option<&GdkDevice>) {
        let mut s = device.0.state.borrow_mut();
        s.associated = associated.map(|d| Rc::downgrade(&d.0));
        s.descriptor.device_type = if associated.is_some() { GdkDeviceType::Slave } else { GdkDeviceType::Floating };
    }
}

fn validate_descriptor(d: &GdkDeviceDescriptor) -> Result<(), ToolkitError> {
    if d.name.is_empty() || d.name.contains('\0') { return Err(err(ErrorKind::InvalidText, "gdk device: invalid name")); }
    if d.source == GdkInputSource::Keyboard && !d.axes.is_empty() { return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid axes")); }
    if d.pad.is_some() && d.source != GdkInputSource::TabletPad { return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid pad")); }
    validate_axes(&d.axes)
}

fn validate_axes(axes: &[GdkDeviceAxis]) -> Result<(), ToolkitError> {
    if axes.iter().any(|a| !a.minimum.is_finite() || !a.maximum.is_finite() || !a.resolution.is_finite() || a.maximum < a.minimum || a.resolution < 0.0) {
        Err(err(ErrorKind::InvalidArgument, "gdk device: invalid axes"))
    } else { Ok(()) }
}

fn finite_pair(x: f64, y: f64) -> bool { x.is_finite() && y.is_finite() }

fn rounded_coordinate(value: f64) -> Result<i32, ToolkitError> {
    let r = value.round();
    if !r.is_finite() || r < f64::from(i32::MIN) || r > f64::from(i32::MAX) {
        Err(err(ErrorKind::Io, "gdk device: invalid backend observation"))
    } else { Ok(r as i32) }
}

fn unscaled(value: f64, scale: crate::scaling::ScaleFactor) -> f64 {
    value * f64::from(scale.denominator()) / f64::from(scale.numerator())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GdkSeatCapabilities(u32);
impl GdkSeatCapabilities {
    pub const NONE: Self = Self(0);
    pub const POINTER: Self = Self(1 << 0);
    pub(crate) const TOUCH: Self = Self(1 << 1);
    pub(crate) const TABLET_STYLUS: Self = Self(1 << 2);
    pub const KEYBOARD: Self = Self(1 << 3);
    pub(crate) const ALL_POINTING: Self = Self(Self::POINTER.0 | Self::TOUCH.0 | Self::TABLET_STYLUS.0);
    pub const ALL: Self = Self(Self::ALL_POINTING.0 | Self::KEYBOARD.0);
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
}

pub(crate) type GdkSeatPrepareFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ToolkitError>>>>;
pub(crate) type GdkSeatGrabPrepare = dyn Fn(&GdkSeat, &GdkWindow) -> GdkSeatPrepareFuture;

fn seat_pointer_events(caps: GdkSeatCapabilities) -> u32 {
    use GdkEventMask as M;
    let mut events = if caps.bits() & (GdkSeatCapabilities::POINTER.bits() | GdkSeatCapabilities::TABLET_STYLUS.bits()) != 0 {
        M::POINTER_MOTION.bits() | M::BUTTON_PRESS.bits() | M::BUTTON_RELEASE.bits() | M::SCROLL.bits()
            | M::SMOOTH_SCROLL.bits() | M::ENTER_NOTIFY.bits() | M::LEAVE_NOTIFY.bits()
            | M::PROXIMITY_IN.bits() | M::PROXIMITY_OUT.bits() | M::TOUCHPAD_GESTURE.bits()
    } else { 0 };
    if caps.contains(GdkSeatCapabilities::TOUCH) { events |= M::TOUCH.bits(); }
    events
}

fn seat_keyboard_events() -> u32 {
    GdkEventMask::KEY_PRESS.bits() | GdkEventMask::KEY_RELEASE.bits() | GdkEventMask::FOCUS_CHANGE.bits()
}

fn seat_core_pointer_events(logical: u32) -> u16 {
    use GdkEventMask as M;
    const MAP: [(M, u16); 10] = [
        (M::POINTER_MOTION, 1 << 6), (M::BUTTON_MOTION, 1 << 13), (M::BUTTON1_MOTION, 1 << 8),
        (M::BUTTON2_MOTION, 1 << 9), (M::BUTTON3_MOTION, 1 << 10), (M::BUTTON_PRESS, 1 << 2),
        (M::BUTTON_RELEASE, 1 << 3), (M::ENTER_NOTIFY, 1 << 4), (M::LEAVE_NOTIFY, 1 << 5),
        (M::SCROLL, (1 << 2) | (1 << 3)),
    ];
    MAP.iter().fold(0, |n, (m, w)| n | if logical & m.bits() != 0 { *w } else { 0 })
}

fn device_native_interests(logical: u32) -> u32 {
    use GdkEventMask as M;
    let always = M::POINTER_MOTION.bits() | M::BUTTON_PRESS.bits() | M::BUTTON_RELEASE.bits()
        | M::ENTER_NOTIFY.bits() | M::LEAVE_NOTIFY.bits() | M::SCROLL.bits();
    let cond = M::POINTER_MOTION_HINT.bits() | M::BUTTON_MOTION.bits()
        | M::BUTTON1_MOTION.bits() | M::BUTTON2_MOTION.bits() | M::BUTTON3_MOTION.bits();
    always | (logical & !cond)
}

fn seat_input_events(logical: u32) -> Result<crate::x11::input::X11InputGrabEvents, ToolkitError> {
    use crate::x11::input::X11InputGrabEvents as X;
    use GdkEventMask as G;
    G::from_bits(logical).ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?;
    let map = [
        (G::POINTER_MOTION.union(G::POINTER_MOTION_HINT), X::MOTION),
        (G::BUTTON_PRESS, X::BUTTON_PRESS), (G::BUTTON_RELEASE, X::BUTTON_RELEASE),
        (G::KEY_PRESS, X::KEY_PRESS), (G::KEY_RELEASE, X::KEY_RELEASE),
        (G::ENTER_NOTIFY, X::ENTER), (G::LEAVE_NOTIFY, X::LEAVE),
        (G::FOCUS_CHANGE, X::FOCUS_IN.union(X::FOCUS_OUT)),
        (G::SCROLL, X::BUTTON_PRESS.union(X::BUTTON_RELEASE)),
        (G::BUTTON_MOTION.union(G::BUTTON1_MOTION).union(G::BUTTON2_MOTION).union(G::BUTTON3_MOTION),
            X::BUTTON_PRESS.union(X::BUTTON_RELEASE).union(X::MOTION)),
        (G::TOUCH, X::TOUCH_BEGIN.union(X::TOUCH_UPDATE).union(X::TOUCH_END)),
    ];
    let mut events = X::from_bits(0).expect("empty XI2 interests");
    for (sel, nat) in map { if logical & sel.bits() != 0 { events = events.union(nat); } }
    Ok(events)
}

fn seat_native_status(s: crate::x11::X11CoreGrabStatus) -> GdkGrabStatus {
    use crate::x11::X11CoreGrabStatus as S;
    match s {
        S::Success => GdkGrabStatus::Success,
        S::AlreadyGrabbed => GdkGrabStatus::AlreadyGrabbed,
        S::InvalidTime => GdkGrabStatus::InvalidTime,
        S::NotViewable => GdkGrabStatus::NotViewable,
        S::Frozen => GdkGrabStatus::Frozen,
    }
}

fn seat_native_time(time: u32) -> Result<crate::x11::X11FocusTime, ToolkitError> {
    if time == GDK_SEAT_CURRENT_TIME { Ok(crate::x11::X11FocusTime::current_time()) }
    else { crate::x11::X11FocusTime::timestamp(time).map_err(|e| err_msg(ErrorKind::Native, format!("gdk seat grab: protocol: {e:?}"))) }
}

struct SeatNativeSource { display: GdkNativeDisplay, pointer: bool, input: Option<Arc<X11InputDetails>> }

impl GdkDevice {
    fn native_display(&self) -> Result<GdkNativeDisplay, ToolkitError> {
        let display = self.0.native_queries.borrow().as_ref().and_then(|s| s.upgrade())
            .ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        if display.is_closed() || display.identity() != self.0.display {
            return Err(err(ErrorKind::Stale, "gdk device: stale observation"));
        }
        Ok(display)
    }

    fn seat_native_source(&self) -> Result<Option<SeatNativeSource>, ToolkitError> {
        self.ensure_live()?;
        if self.0.native_queries.borrow().is_none() { return Ok(None); }
        let display = self.native_display()?;
        let input = self.state().native.clone();
        let pointer = match &input {
            Some(d) => match d.device().map(|dev| dev.use_) {
                Some(X11InputDeviceUse::MasterKeyboard | X11InputDeviceUse::SlaveKeyboard) => false,
                Some(X11InputDeviceUse::Floating) => self.get_source() != GdkInputSource::Keyboard,
                Some(_) => true,
                None => return Err(err(ErrorKind::Io, "gdk device: invalid backend observation")),
            },
            None if display.native_core_pointer() == *self => true,
            None if display.native_core_keyboard() == *self => false,
            None => return Err(err(ErrorKind::Unsupported, "gdk device: unsupported")),
        };
        Ok(Some(SeatNativeSource { display, pointer, input }))
    }

    async fn native_grab_input(&self, source: &SeatNativeSource) -> Result<Option<Arc<X11InputDetails>>, ToolkitError> {
        if source.input.is_some() || !source.pointer { return Ok(source.input.clone()); }
        let Some(master) = source.display.client_master_device(self) else { return Ok(None); };
        let pending = source.display.worker().submit(X11Operation::QueryInputDetails(master))
            .map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("gdk seat grab: worker: {:?}", e.error)))?;
        match pending.await.map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("gdk seat grab: worker: {e:?}")))? {
            X11OperationResult::InputDetails(d) if d.id == master => Ok(Some(d)),
            _ => Err(err(ErrorKind::InvalidArgument, "gdk seat grab: wrong reply")),
        }
    }

    async fn grab_native(&self, window: &GdkWindow, request: GrabRequest, confine_to: Option<&GdkWindow>) -> Result<GdkGrabStatus, ToolkitError> {
        self.validate_window(&request.window)?;
        if window.get_display() != self.0.display
            || request.window.native_id() != u64::from(window.native_window().id())
            || request.cursor.as_ref().is_some_and(|c| c.get_display() != &self.0.display)
        {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        if window.is_destroyed() { return Ok(GdkGrabStatus::NotViewable); }
        let target = match window.native_grab_target() {
            Ok(t) => t,
            Err(ref e) if e.is(ErrorKind::Destroyed) || e.has_tag("gdk window: not viewable") => return Ok(GdkGrabStatus::NotViewable),
            Err(e) => return Err(e),
        };
        let mut source = self.seat_native_source()?.ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        source.input = self.native_grab_input(&source).await?;
        if !window.native_display().worker().shares_connection_with(&source.display.worker()) {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        if source.display.program().debug_flags().contains(&crate::gdk_program::GdkDebugFlag::NoGrabs) {
            let change = self.0.display.begin_grab_change(self)?;
            if !change.grab(request.window.native_id(), request.owner_events, request.time, None, Some(target.downgrade())) {
                return Err(err(ErrorKind::Stale, "gdk seat grab: stale"));
            }
            return Ok(GdkGrabStatus::Success);
        }
        let native_window = target.native_window();
        let confine = confine_to.filter(|_| source.pointer).map(GdkWindow::native_window);
        let image = if source.pointer || source.input.is_some() {
            let scale = window.get_scale_factor();
            request.cursor.as_ref().map(|c| c.native_first_frame_at_scale(scale)).transpose()?
        } else { None };
        let cursor_requested = image.is_some();
        let time = seat_native_time(request.time)?;
        let interests = device_native_interests(request.event_mask);
        let operation = match &source.input {
            Some(details) => X11Operation::GrabInputDevice {
                request: crate::x11::input::X11InputGrabRequest {
                    expected: details.clone(), window: native_window,
                    owner_events: request.owner_events, events: seat_input_events(interests)?, time,
                },
                image,
            },
            None => {
                let events = seat_core_pointer_events(interests);
                match (image, confine) {
                    (Some(image), Some(confine_to)) => X11Operation::GrabPointerWithCursorConfined {
                        window: native_window, owner_events: request.owner_events, events, confine_to, time, image,
                    },
                    (Some(image), None) => X11Operation::GrabPointerWithCursor {
                        window: native_window, owner_events: request.owner_events, events, time, image,
                    },
                    (None, _) => {
                        use crate::x11::X11NativeDesktopOperation as N;
                        let n = if source.pointer {
                            N::PointerGrab { window: native_window, owner_events: request.owner_events, events, confine_to: confine, time }
                        } else {
                            N::KeyboardGrab { window: native_window, owner_events: request.owner_events, time }
                        };
                        X11Operation::Desktop(crate::x11::X11DesktopOperation::Native(n))
                    }
                }
            }
        };
        let change = self.0.display.begin_grab_change(self)?;
        let result = submit_native(&source.display, operation, &change).await?;
        let expected = source.input.as_ref().map(|d| d.id);
        let (status, grab_request) = match result {
            X11OperationResult::InputGrab(n) if expected == Some(n.device) && n.window == native_window => (n.status, n.request),
            X11OperationResult::PointerCursorGrab(n) if expected.is_none() && cursor_requested && n.window == native_window && n.pointer => (n.status, n.request),
            X11OperationResult::Desktop(crate::x11::X11DesktopResult::Native(crate::x11::X11NativeDesktopResult::Grab(n)))
                if expected.is_none() && !cursor_requested && n.window == native_window && n.pointer == source.pointer => (n.status, n.request),
            _ => return Err(err(ErrorKind::InvalidArgument, "gdk seat grab: wrong reply")),
        };
        let status = seat_native_status(status);
        if status != GdkGrabStatus::Success {
            change.refused();
        } else if !change.grab(request.window.native_id(), request.owner_events, request.time, Some(grab_request), Some(target.downgrade())) {
            return Err(err(ErrorKind::Stale, "gdk seat grab: stale"));
        }
        Ok(status)
    }

    pub async fn ungrab_async(&self, time: u32) -> Result<(), ToolkitError> {
        let mut source = self.seat_native_source()?.ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        let core_grab = self.core_pair_authority()
            && self.0.display.device_grab_snapshot(self).ok().filter(|s| !s.released)
                .and_then(|s| s.grab_request).is_some_and(|r| r.opcode < X11_FIRST_EXTENSION_OPCODE);
        source.input = if core_grab { None } else { self.native_grab_input(&source).await? };
        let operation = match &source.input {
            Some(details) => X11Operation::UngrabCurrentInputDevice { expected: details.clone(), time: seat_native_time(time)? },
            None if source.pointer => X11Operation::Desktop(crate::x11::X11DesktopOperation::UngrabPointer { time }),
            None => X11Operation::Desktop(crate::x11::X11DesktopOperation::UngrabKeyboard { time }),
        };
        let change = self.0.display.begin_grab_change(self)?;
        let request = match submit_native(&source.display, operation, &change).await? {
            X11OperationResult::InputUngrab(r) if source.input.is_some() => r,
            X11OperationResult::Desktop(crate::x11::X11DesktopResult::Sent(r)) if source.input.is_none() => r,
            _ => return Err(err(ErrorKind::InvalidArgument, "gdk seat grab: wrong reply")),
        };
        if !change.release_at(time, Some(request)) { return Err(err(ErrorKind::Stale, "gdk seat grab: stale")); }
        Ok(())
    }
}

pub async fn pointer_grab(
    window: &GdkWindow, owner_events: bool, event_mask: u32,
    confine_to: Option<&GdkWindow>, cursor: Option<&GdkCursor>, time: u32,
) -> Result<GdkGrabStatus, ToolkitError> {
    let display = window.native_display().native_desktop().ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
    let confine_to = match confine_to {
        Some(c) if c.is_destroyed() => {
            let _ = writeln!(std::io::stderr().lock(), "Gdk-WARNING **: Can't confine to grabbed window, not native");
            None
        }
        Some(c) if c.get_display() != window.get_display() => return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device")),
        c => c,
    };
    let identity = GdkDeviceWindow::new(&window.get_display(), u64::from(window.native_window().id()))?;
    let mut status = GdkGrabStatus::Success;
    for seat in display.list_seats() {
        let Some(pointer) = seat.get_pointer() else { continue };
        let req = GrabRequest { window: identity.clone(), owner_events, event_mask, cursor: cursor.cloned(), time };
        status = pointer.grab_native(window, req, confine_to).await?;
    }
    Ok(status)
}

async fn submit_native(display: &GdkNativeDisplay, op: X11Operation, change: &crate::gdk_desktop::GdkGrabChange) -> Result<X11OperationResult, ToolkitError> {
    let pending = display.worker().submit(op).map_err(|e| {
        change.refused();
        err_msg(ErrorKind::InvalidArgument, format!("gdk seat grab: worker: {:?}", e.error))
    })?;
    pending.await.map_err(|e| {
        if e.has_tag("x11 worker: cancelled") || e.domain() == ErrorDomain::Native || e.domain() == ErrorDomain::Io {
            change.refused();
        }
        err_msg(ErrorKind::InvalidArgument, format!("gdk seat grab: worker: {e:?}"))
    })
}

impl GdkSeat {
    pub(crate) fn ensure_native_grab_window(&self, window: &GdkWindow) -> Result<(), ToolkitError> {
        if window.is_destroyed() || window.get_display() != self.get_display() {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        let pointer = self.get_pointer().ok_or_else(|| err(ErrorKind::Stale, "gdk device: stale observation"))?;
        let keyboard = self.get_keyboard().ok_or_else(|| err(ErrorKind::Stale, "gdk device: stale observation"))?;
        for (device, pointing) in [(pointer, true), (keyboard, false)] {
            let source = device.seat_native_source()?.ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
            if source.pointer != pointing || !window.native_display().worker().shares_connection_with(&source.display.worker()) {
                return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
            }
        }
        Ok(())
    }

    pub async fn grab(
        &self, window: &GdkWindow, capabilities: GdkSeatCapabilities, owner_events: bool,
        cursor: Option<&GdkCursor>, event: Option<&crate::gdk_event::GdkEvent>, prepare: Option<Rc<GdkSeatGrabPrepare>>,
    ) -> Result<GdkGrabStatus, ToolkitError> {
        let caps = GdkSeatCapabilities(capabilities.bits() & GdkSeatCapabilities::ALL.bits());
        if caps == GdkSeatCapabilities::NONE { return Err(err(ErrorKind::InvalidArgument, "gdk seat grab: invalid capabilities")); }
        if window.get_display() != self.get_display() || cursor.is_some_and(|c| c.get_display() != &self.get_display()) {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        let pointer = self.get_pointer().ok_or_else(|| err(ErrorKind::Stale, "gdk seat grab: stale"))?;
        let keyboard = self.get_keyboard().ok_or_else(|| err(ErrorKind::Stale, "gdk seat grab: stale"))?;
        let time = event.map_or(GDK_SEAT_CURRENT_TIME, crate::gdk_event::GdkEvent::get_time);
        let was_visible = window.is_visible().await?;
        if let Some(prepare) = prepare { prepare(self, window).await?; }
        if window.is_destroyed() { return Err(err(ErrorKind::Stale, "gdk seat grab: stale")); }
        if !window.is_visible().await? { return Ok(GdkGrabStatus::NotViewable); }
        let dw = GdkDeviceWindow::new(&self.get_display(), u64::from(window.native_window().id()))?;
        let req = |event_mask| GrabRequest { window: dw.clone(), owner_events, event_mask, cursor: cursor.cloned(), time };
        let mut pointer_granted = false;
        let result = async {
            let mut status = GdkGrabStatus::Success;
            if caps.bits() & GdkSeatCapabilities::ALL_POINTING.bits() != 0 {
                status = pointer.grab_native(window, req(seat_pointer_events(caps)), None).await?;
                pointer_granted = status == GdkGrabStatus::Success;
            }
            if status == GdkGrabStatus::Success && caps.contains(GdkSeatCapabilities::KEYBOARD) {
                status = keyboard.grab_native(window, req(seat_keyboard_events()), None).await?;
            }
            Ok::<_, ToolkitError>(status)
        }.await;
        if matches!(result, Ok(GdkGrabStatus::Success)) { return result; }
        let mut cleanup = Ok(());
        if pointer_granted { cleanup = pointer.ungrab_async(time).await; }
        if !was_visible { cleanup = cleanup.and(window.hide().await.map(drop)); }
        let status = result?;
        cleanup.map(|()| status)
    }

    pub async fn ungrab(&self) -> Result<(), ToolkitError> {
        let pointer = self.get_pointer().ok_or_else(|| err(ErrorKind::Stale, "gdk seat grab: stale"))?;
        let keyboard = self.get_keyboard().ok_or_else(|| err(ErrorKind::Stale, "gdk seat grab: stale"))?;
        let p = pointer.ungrab_async(GDK_SEAT_CURRENT_TIME).await;
        let k = keyboard.ungrab_async(GDK_SEAT_CURRENT_TIME).await;
        p.and(k)
    }
}

struct SeatMember { device: GdkDevice, capability: Option<GdkSeatCapabilities> }

#[doc(hidden)]
pub struct SeatInner {
    id: u64,
    manager: GdkDeviceManager,
    pointer: Weak<DeviceInner>,
    keyboard: Weak<DeviceInner>,
    manager_handlers: RefCell<Vec<HandlerId>>,
    members: RefCell<Vec<SeatMember>>,
    tools: RefCell<Vec<GdkDeviceTool>>,
    reconciling: Cell<bool>,
    pending: Cell<bool>,
    device_removed: Signal<GdkDevice>,
}

#[derive(Clone)]
pub struct GdkSeat(Rc<SeatInner>);

crate::impl_rc_handle!(GdkSeat => SeatInner);
pub(crate) type WeakGdkSeat = crate::handle::WeakHandle<GdkSeat>;

impl PartialEq for GdkSeat {
    fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
}
impl Eq for GdkSeat {}

fn seat_reconciler<T>(weak: Weak<SeatInner>) -> impl Fn(&T) {
    move |_| { if let Some(seat) = weak.upgrade() { GdkSeat(seat).reconcile(); } }
}

impl GdkSeat {
    pub fn downgrade(&self) -> WeakGdkSeat { crate::handle::RcHandle::downgrade(self) }

    pub fn new(manager: &GdkDeviceManager, id: u64, pointer: &GdkDevice, keyboard: &GdkDevice) -> Result<Self, ToolkitError> {
        manager.validate_member(pointer)?;
        manager.validate_member(keyboard)?;
        if id == 0
            || pointer.get_device_type() != GdkDeviceType::Master || keyboard.get_device_type() != GdkDeviceType::Master
            || pointer.get_source() == GdkInputSource::Keyboard || keyboard.get_source() != GdkInputSource::Keyboard
            || pointer.get_associated_device().as_ref() != Some(keyboard)
            || keyboard.get_associated_device().as_ref() != Some(pointer)
            || pointer.get_seat().is_some() || keyboard.get_seat().is_some()
        {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
        }
        let seat = Self(Rc::new(SeatInner {
            id, manager: manager.clone(), pointer: Rc::downgrade(&pointer.0), keyboard: Rc::downgrade(&keyboard.0),
            manager_handlers: RefCell::new(Vec::new()), members: RefCell::new(Vec::new()), tools: RefCell::new(Vec::new()),
            reconciling: Cell::new(false), pending: Cell::new(false), device_removed: Signal::new(),
        }));
        *seat.0.manager_handlers.borrow_mut() = vec![
            manager.0.added.connect_after(seat_reconciler(Rc::downgrade(&seat.0))),
            manager.0.changed.connect_after(seat_reconciler(Rc::downgrade(&seat.0))),
            manager.0.removed.connect_after(seat_reconciler(Rc::downgrade(&seat.0))),
        ];
        seat.reconcile();
        Ok(seat)
    }

    pub fn id(&self) -> u64 { self.0.id }
    pub fn get_display(&self) -> GdkDisplay { self.0.manager.get_display() }
    pub fn get_pointer(&self) -> Option<GdkDevice> { self.0.pointer.upgrade().map(GdkDevice).filter(|d| !d.is_retired()) }
    pub fn get_keyboard(&self) -> Option<GdkDevice> { self.0.keyboard.upgrade().map(GdkDevice).filter(|d| !d.is_retired()) }

    pub(crate) fn get_slaves(&self, capabilities: GdkSeatCapabilities) -> Vec<GdkDevice> {
        let members = self.0.members.borrow();
        let matching = |kb: bool| members.iter()
            .filter(move |m| m.capability.is_some_and(|c| capabilities.contains(c)) && (m.device.get_source() == GdkInputSource::Keyboard) == kb)
            .map(|m| m.device.clone());
        matching(true).chain(matching(false)).collect()
    }

    crate::signal_methods! {
        pub connect connect_device_removed(&GdkDevice) => [0.device_removed];
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool { self.0.device_removed.disconnect(handler) }

    pub(crate) fn get_tool(&self, serial: u64, hardware_id: u64) -> Option<GdkDeviceTool> {
        self.0.tools.borrow().iter().find(|t| t.get_serial() == serial && t.get_hardware_id() == hardware_id).cloned()
    }

    pub(crate) fn add_tool(&self, tool: GdkDeviceTool) -> bool {
        let mut tools = self.0.tools.borrow_mut();
        if tools.iter().any(|c| c.same_object(&tool)) { return false; }
        tools.push(tool);
        true
    }

    fn reconcile(&self) {
        self.0.pending.set(true);
        if self.0.reconciling.replace(true) { return; }
        while self.0.pending.replace(false) { self.reconcile_once(); }
        self.0.reconciling.set(false);
    }

    fn reconcile_once(&self) {
        let (pointer, keyboard) = (self.get_pointer(), self.get_keyboard());
        let is_master = |d: &GdkDevice| Some(d) == pointer.as_ref() || Some(d) == keyboard.as_ref();
        let devices: Vec<GdkDevice> = self.0.manager.0.devices.borrow().iter()
            .filter(|d| !d.is_retired() && (is_master(d) || d.get_associated_device().is_some_and(|m| is_master(&m))))
            .cloned().collect();
        let this = Rc::as_ptr(&self.0);
        let old = std::mem::take(&mut *self.0.members.borrow_mut());
        let (mut members, mut removed) = (Vec::new(), Vec::new());
        for m in old {
            if devices.contains(&m.device) { members.push(m); continue; }
            if m.device.seat_owner_is(this) { m.device.set_seat_owner(None); }
            removed.push(m.device);
        }
        for d in &devices {
            if members.iter().any(|m| &m.device == d) { continue; }
            d.set_seat_owner(Some(&self.0));
            let capability = (d.get_device_type() == GdkDeviceType::Slave).then(|| match d.get_source() {
                GdkInputSource::Keyboard => GdkSeatCapabilities::KEYBOARD,
                GdkInputSource::Touchscreen => GdkSeatCapabilities::TOUCH,
                _ => GdkSeatCapabilities::POINTER,
            });
            members.push(SeatMember { device: d.clone(), capability });
        }
        *self.0.members.borrow_mut() = members;
        for d in removed { self.0.device_removed.emit(&d); }
        for tool in devices.iter().filter_map(GdkDevice::get_tool) { self.add_tool(tool); }
    }
}

impl Drop for SeatInner {
    fn drop(&mut self) {
        let this: *const SeatInner = self;
        for h in self.manager_handlers.get_mut().drain(..) { self.manager.disconnect(h); }
        for m in self.members.get_mut().drain(..) {
            if m.device.seat_owner_is(this) { m.device.0.state.borrow_mut().seat_owner = None; }
            self.device_removed.emit(&m.device);
        }
    }
}

impl GdkDevice {
    pub(crate) fn bind_native_queries(&self, display: &GdkNativeDisplay) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.get_display() != display.identity() || (*self != display.native_core_pointer() && *self != display.native_core_keyboard()) {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        *self.0.native_queries.borrow_mut() = Some(display.downgrade());
        Ok(())
    }

    pub(crate) async fn query_drag_position(&self, window: &GdkWindow) -> Result<(i32, i32), ToolkitError> {
        window.ensure_native()?;
        if window.get_display() != self.get_display() { return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device")); }
        let pos = self.query_position_on(Some(window.native_display())).await?;
        Ok((rounded_coordinate(pos.x)?, rounded_coordinate(pos.y)?))
    }

    fn query_master(&self) -> Result<GdkDevice, ToolkitError> {
        self.ensure_pointer()?;
        if self.get_device_type() != GdkDeviceType::Slave { return Ok(self.clone()); }
        if !self.0.display.device_is_grabbed(self)? { return Err(err(ErrorKind::Native, "gdk device: slave not grabbed")); }
        let master = self.get_associated_device()
            .filter(|m| m.get_device_type() == GdkDeviceType::Master && m.get_display() == self.get_display())
            .ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"))?;
        master.ensure_pointer()?;
        Ok(master)
    }

    async fn query_position_on(&self, windows: Option<GdkWindowDisplay>) -> Result<GdkDevicePosition, ToolkitError> {
        let queried = self.query_master()?;
        let source = queried.seat_native_source()?.ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device query: unbound"))?;
        let windows = match windows { Some(w) => w, None => GdkWindowDisplay::from_native(&source.display)? };
        if !source.pointer || windows.display() != source.display.identity() || !source.display.worker().shares_connection_with(&windows.worker()) {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        for i in 0..source.display.get_n_screens() {
            let screen = source.display.get_screen(i).ok_or_else(|| err(ErrorKind::Stale, "gdk device query: stale"))?;
            let root = screen.get_root_window();
            let ptr = queried.query_screen_pointer(&windows, root).await?;
            let (obs_root, same, x, y) = ptr.root_position().ok_or_else(|| err(ErrorKind::Io, "gdk device query: invalid observation"))?;
            if same && obs_root == root {
                let scale = screen.get_root_scale_factor();
                let (x, y) = (unscaled(x, scale), unscaled(y, scale));
                if !finite_pair(x, y) { return Err(err(ErrorKind::Io, "gdk device query: invalid observation")); }
                return Ok(GdkDevicePosition { screen: screen.identity(), x, y });
            }
        }
        Err(err(ErrorKind::Io, "gdk device query: invalid observation"))
    }

    async fn query_screen_pointer(&self, windows: &GdkWindowDisplay, root: X11PeerWindow) -> Result<NativePointer, ToolkitError> {
        let ptr = self.query_pointer_once(root).await?;
        if ptr.root_position().is_some_and(|(_, same, _, _)| same) { return Ok(ptr); }
        let geom = crate::x11::X11WindowGeometry { x: 0, y: 0, width: 1, height: 1 };
        let events = crate::x11::X11EventMask::from_bits(0).expect("empty pointer query mask");
        let win = windows.create_input_only_with_policy(root, geom, events, Default::default(), false).await?;
        let res = match win.get_geometry().await {
            Ok(g) => self.query_pointer_once(g.native.window).await,
            Err(e) => Err(e),
        };
        drop(win.destroy_queued());
        let ptr = res?;
        if ptr.root_position().is_none() { return Err(err(ErrorKind::Io, "gdk device query: invalid observation")); }
        Ok(ptr)
    }

    async fn query_pointer_once(&self, window: X11PeerWindow) -> Result<NativePointer, ToolkitError> {
        if self.core_input_authority() {
            Ok(NativePointer::Core(self.native_query_source()?.query_peer_pointer(window).await?))
        } else {
            let details = self.native_details()?;
            Ok(NativePointer::Xi2(self.native_display()?.query_input_pointer(details.id, window).await?))
        }
    }

    pub(crate) fn native_query_source(&self) -> Result<GdkNativeDisplay, ToolkitError> {
        self.ensure_pointer()?;
        if !self.core_pair_authority() { return Err(err(ErrorKind::Unsupported, "gdk device query: unsupported device")); }
        let display = self.0.native_queries.borrow().as_ref().and_then(|d| d.upgrade())
            .ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device query: unbound"))?;
        if display.is_closed() || display.identity() != self.get_display() {
            return Err(err(ErrorKind::Stale, "gdk device query: stale"));
        }
        if display.native_core_pointer() != *self { return Err(err(ErrorKind::Unsupported, "gdk device query: unsupported device")); }
        Ok(display)
    }

    pub(crate) async fn query_crossing_position(
        &self, window: &GdkWindow, screen: &GdkScreen, root: &GdkDeviceWindow, root_scale: crate::scaling::ScaleFactor,
    ) -> Result<GdkDeviceCrossingPosition, ToolkitError> {
        self.ensure_pointer()?;
        if window.get_display() != self.get_display() || screen.display() != &self.0.display
            || root.display() != &self.0.display || window.is_destroyed()
        {
            return Err(err(ErrorKind::Io, "gdk device query: invalid observation"));
        }
        let display = self.native_query_source()?;
        let ns = (0..display.get_n_screens()).filter_map(|i| display.get_screen(i))
            .find(|c| c.identity() == *screen).ok_or_else(|| err(ErrorKind::Io, "gdk device query: invalid observation"))?;
        if u64::from(ns.get_root_window().id()) != root.native_id() || ns.get_root_scale_factor() != root_scale {
            return Err(err(ErrorKind::Io, "gdk device query: invalid observation"));
        }
        let ptr = window.get_device_position_double(self).await?.pointer;
        if !ptr.same_screen || ptr.root.is_none_or(|o| u64::from(o.id()) != root.native_id()) {
            return Err(err(ErrorKind::Io, "gdk device query: invalid observation"));
        }
        let pos = GdkDeviceCrossingPosition {
            x: ptr.x, y: ptr.y, root_x: unscaled(ptr.root_x, root_scale), root_y: unscaled(ptr.root_y, root_scale),
        };
        if !finite_pair(pos.x, pos.y) || !finite_pair(pos.root_x, pos.root_y) {
            return Err(err(ErrorKind::Io, "gdk device query: invalid observation"));
        }
        Ok(pos)
    }

    pub async fn query_window_pointer(&self, window: &GdkWindow) -> Result<GdkDeviceWindowPointer, ToolkitError> {
        self.ensure_pointer()?;
        if window.get_display() != self.get_display() { return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device")); }
        window.ensure_native()?;
        let scale = window.get_scale_factor();
        let master = self.query_master()?;
        let source = master.seat_native_source()?.ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device query: unbound"))?;
        if !source.pointer || !source.display.worker().shares_connection_with(&window.native_display().worker()) {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        let geom = window.get_geometry().await?;
        let ptr = match master.query_pointer_once(geom.native.window).await? {
            NativePointer::Core(p) => GdkDeviceWindowPointer {
                x: scale.physical_to_logical(i64::from(p.x)), y: scale.physical_to_logical(i64::from(p.y)),
                root_x: f64::from(p.root_x), root_y: f64::from(p.root_y),
                root: Some(p.root), child: p.child, same_screen: p.same_screen,
                modifiers: u32::from(p.modifiers), request_sequence: Some(p.request.sequence),
            },
            NativePointer::Xi2(r) => {
                let v = &r.observation;
                GdkDeviceWindowPointer {
                    x: unscaled(v.window_x.to_f64(), scale), y: unscaled(v.window_y.to_f64(), scale),
                    root_x: v.root_x.to_f64(), root_y: v.root_y.to_f64(),
                    root: Some(v.root), child: v.child, same_screen: v.same_screen,
                    modifiers: r.modifiers, request_sequence: None,
                }
            }
        };
        if !finite_pair(ptr.x, ptr.y) || !finite_pair(ptr.root_x, ptr.root_y) {
            return Err(err(ErrorKind::Io, "gdk device query: invalid observation"));
        }
        Ok(ptr)
    }

    async fn query_window_at_position_double(&self, windows: &GdkWindowDisplay) -> Result<Option<GdkDeviceWindowAt<f64>>, ToolkitError> {
        let queried = self.query_master()?;
        let display = queried.native_display()?;
        if windows.display() != display.identity() { return Err(err(ErrorKind::Unsupported, "gdk device query: unsupported device")); }
        let default_root = display.get_default_screen().get_root_window();
        for _ in 0..WINDOW_AT_POSITION_ATTEMPTS {
            if let Some(found) = queried.walk_pointer_chain(&display, windows, default_root).await? { return Ok(found); }
        }
        Err(err(ErrorKind::Stale, "gdk device query: stale"))
    }

    async fn walk_pointer_chain(&self, display: &GdkNativeDisplay, windows: &GdkWindowDisplay, default_root: X11PeerWindow) -> Result<Option<Option<GdkDeviceWindowAt<f64>>>, ToolkitError> {
        let root = self.query_pointer_once(default_root).await?;
        let obs = root.root_position().ok_or_else(|| err(ErrorKind::Io, "gdk device query: invalid observation"))?;
        let Some(mut cur) = (if obs.0 == default_root { root.child() } else { Some(obs.0) }) else { return Ok(Some(None)); };
        let mut seen = Vec::new();
        let leaf = loop {
            if seen.contains(&cur.id()) { return Err(err(ErrorKind::Io, "gdk device query: invalid observation")); }
            seen.push(cur.id());
            let ptr = self.query_pointer_once(cur).await?;
            match ptr.child() { Some(next) => cur = next, None => break ptr }
        };
        let conf = self.query_pointer_once(default_root).await?;
        if conf.root_position() != Some(obs) || conf.child() != root.child() { return Ok(None); }
        let Some(win) = windows.lookup_native_window(cur.id()) else { return Ok(Some(None)); };
        let scale = win.get_scale_factor();
        let (x, y) = leaf.window_position();
        Ok(Some(Some(GdkDeviceWindowAt {
            window: GdkDeviceWindow::new(&display.identity(), u64::from(win.native_window().id()))?,
            x: unscaled(x, scale), y: unscaled(y, scale),
        })))
    }

    pub(crate) async fn warp_native(&self, screen: &GdkNativeScreen, x: i32, y: i32) -> Result<X11Request, ToolkitError> {
        let display = self.native_query_source()?;
        let idx = (0..display.get_n_screens())
            .find(|i| display.get_screen(*i).is_some_and(|c| c.identity() == screen.identity() && c.get_root_window() == screen.get_root_window()))
            .ok_or_else(|| err(ErrorKind::Unsupported, "gdk device query: unsupported device"))?;
        let scale = screen.get_root_scale_factor();
        let phys = |v: i32| (f64::from(v) * f64::from(scale.numerator()) / f64::from(scale.denominator())).round() as i64 as i16;
        display.warp_pointer(idx, phys(x), phys(y)).await
    }

    pub(crate) fn translate_event_axes(&self, valuators: &[Option<f64>], position: [f64; 2], window: [f64; 2], screen: [f64; 2]) -> Vec<f64> {
        let (axes, mode, last) = {
            let s = self.state();
            (s.descriptor.axes.clone(), s.descriptor.mode, s.last_axes.clone())
        };
        let mut values = vec![0.0; axes.len()];
        for (i, value) in values.iter_mut().enumerate() {
            let Some(raw) = valuators.get(i).copied().flatten() else {
                *value = last.get(i).copied().unwrap_or(0.0);
                continue;
            };
            let axis = &axes[i];
            *value = match axis.use_ {
                GdkAxisUse::X | GdkAxisUse::Y if mode == GdkInputMode::Window => {
                    window_axis_coordinate(&axes, i, raw, window, screen).unwrap_or(0.0)
                }
                GdkAxisUse::X => position[0],
                GdkAxisUse::Y => position[1],
                _ => {
                    let [low, high] = axis.normalized_range();
                    let w = axis.maximum - axis.minimum;
                    if w == 0.0 { 0.0 } else { (high * (raw - axis.minimum) + low * (axis.maximum - raw)) / w }
                }
            };
        }
        self.0.state.borrow_mut().last_axes = values.clone();
        values
    }

    fn scroll_valuator_delta(&self, number: u16, value: f64) -> Option<(bool, f64)> {
        let (horizontal, increment) = self.state().native.as_ref()?.device()?.classes.iter().find_map(|c| match c {
            X11InputClass::Scroll { number: n, horizontal, increment, .. } if *n == number => Some((*horizontal, increment.to_f64())),
            _ => None,
        })?;
        let mut state = self.0.state.borrow_mut();
        let delta = match state.scroll_last.iter_mut().find(|(s, _)| *s == number) {
            Some((_, last)) => {
                let d = if increment == 0.0 { 0.0 } else { (value - *last) / increment };
                *last = value;
                d
            }
            None => { state.scroll_last.push((number, value)); 0.0 }
        };
        Some((horizontal, delta))
    }

    pub(crate) fn scroll_valuators_changed(&self, valuators: &[Option<f64>]) -> Option<[f64; 2]> {
        let count = self.state().native.as_ref().and_then(|n| n.device()).map_or(0, |d| {
            d.classes.iter().filter(|c| matches!(c, X11InputClass::Valuator { .. })).count()
        });
        let mut deltas = None;
        for (number, value) in valuators.iter().enumerate().take(count) {
            let (Some(v), Ok(n)) = (value, u16::try_from(number)) else { continue };
            if let Some((horiz, delta)) = self.scroll_valuator_delta(n, *v) {
                deltas.get_or_insert([0.0; 2])[usize::from(!horiz)] = delta;
            }
        }
        deltas
    }

    pub(crate) fn reset_scroll_valuators(&self) { self.0.state.borrow_mut().scroll_last.clear(); }
    pub(crate) fn core_input_authority(&self) -> bool { self.state().native.is_none() }
    pub(crate) fn core_pair_authority(&self) -> bool { let s = self.state(); s.native.is_none() || s.adopted_core }
    pub fn get_native_input_id(&self) -> Option<X11InputDeviceId> { self.state().native.as_ref().map(|d| d.id) }

    fn native_details(&self) -> Result<Arc<X11InputDetails>, ToolkitError> {
        self.ensure_pointer()?;
        self.state().native.clone().ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))
    }

    pub(crate) fn window_menu_source(&self, worker: &crate::x11_worker::X11Worker) -> Result<Option<Arc<X11InputDetails>>, ToolkitError> {
        let source = self.seat_native_source()?.ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        if !source.display.worker().shares_connection_with(worker) {
            return Err(err(ErrorKind::ForeignChild, "gdk device: foreign device"));
        }
        Ok(source.input)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdkNativeAxisUse { pub number: u16, pub use_: GdkAxisUse }

#[derive(Debug)]
pub(crate) struct GdkNativeInputClassification {
    pub source: GdkInputSource,
    pub device_type: GdkDeviceType,
    pub mode: GdkInputMode,
    pub has_cursor: bool,
    pub num_touches: u32,
    pub vendor_id: Option<String>,
    pub product_id: Option<String>,
    pub axes: Vec<GdkNativeAxisUse>,
}

fn native_device_name(device: &crate::x11::input::X11InputDevice) -> &[u8] {
    device.name.split(|b| *b == 0).next().unwrap_or_default()
}

pub(crate) fn classify_native_input(details: &X11InputDetails) -> Result<GdkNativeInputClassification, ToolkitError> {
    let device = details.device().ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?;
    let (mut axes, mut abs_x, mut abs_y) = (Vec::new(), false, false);
    for class in &device.classes {
        if let X11InputClass::Valuator { number, label, absolute, .. } = class {
            let name = if *label == 0 { None } else {
                Some(details.labels.iter().find(|k| k.atom == *label)
                    .ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?.name.as_bytes())
            };
            let use_ = NATIVE_AXIS_LABELS.iter().find(|(k, _)| name == Some(*k)).map_or(GdkAxisUse::Ignore, |(_, u)| *u);
            abs_x |= *absolute && use_ == GdkAxisUse::X;
            abs_y |= *absolute && use_ == GdkAxisUse::Y;
            axes.push(GdkNativeAxisUse { number: *number, use_ });
        }
    }
    let keyboard = matches!(device.use_, X11InputDeviceUse::MasterKeyboard | X11InputDeviceUse::SlaveKeyboard);
    let touch = (device.use_ == X11InputDeviceUse::SlavePointer).then(|| {
        device.classes.iter().find_map(|c| match c {
            X11InputClass::Touch { direct, touches, .. } if *touches > 0 => Some((
                if *direct { GdkInputSource::Touchscreen } else { GdkInputSource::Touchpad }, u32::from(*touches),
            )),
            _ => None,
        })
    }).flatten();
    let mut num_touches = 0;
    let source = if keyboard {
        GdkInputSource::Keyboard
    } else if details.tapping.integer_data(u8::BITS as u8, NATIVE_TAPPING_ITEMS).is_some() {
        GdkInputSource::Touchpad
    } else if let Some((src, t)) = touch {
        num_touches = t;
        src
    } else {
        let name = native_device_name(device);
        let has = |needle: &[u8]| name.windows(needle.len()).any(|p| p.eq_ignore_ascii_case(needle));
        if has(b"eraser") { GdkInputSource::Eraser }
        else if has(b"cursor") { GdkInputSource::Cursor }
        else if has(b" pad") { GdkInputSource::TabletPad }
        else if has(b"wacom") || has(b"pen") || has(b"stylus") { GdkInputSource::Pen }
        else if !has(b"mouse") && !has(b"pointer") && !has(b"usb tablet") && !has(b"vdagent tablet") && abs_x && abs_y {
            GdkInputSource::Touchscreen
        } else if has(b"trackpoint") || has(b"dualpoint stick") { GdkInputSource::Trackpoint }
        else { GdkInputSource::Mouse }
    };
    let (device_type, mode) = match device.use_ {
        X11InputDeviceUse::MasterPointer | X11InputDeviceUse::MasterKeyboard => (GdkDeviceType::Master, GdkInputMode::Screen),
        X11InputDeviceUse::SlavePointer | X11InputDeviceUse::SlaveKeyboard => (GdkDeviceType::Slave, GdkInputMode::Disabled),
        X11InputDeviceUse::Floating => (GdkDeviceType::Floating, GdkInputMode::Disabled),
    };
    let (vendor_id, product_id) = (device_type != GdkDeviceType::Master)
        .then(|| details.product.integer_data(u32::BITS as u8, NATIVE_PRODUCT_ITEMS)).flatten()
        .map(|data| {
            let w = |b: &[u8]| format!("{:04x}", u32::from_le_bytes(b.try_into().expect("validated product word")));
            (w(&data[..NATIVE_PRODUCT_UNIT_BYTES]), w(&data[NATIVE_PRODUCT_UNIT_BYTES..]))
        }).unzip();
    Ok(GdkNativeInputClassification {
        source, device_type, mode, has_cursor: device.use_ == X11InputDeviceUse::MasterPointer,
        num_touches, vendor_id, product_id, axes,
    })
}

pub(crate) fn native_input_modifier_state(pointer: &crate::x11::input::X11InputPointer) -> u32 {
    let (mods, group) = (&pointer.modifiers, &pointer.group);
    let mut state = mods.base | mods.latched | mods.locked;
    for (idx, mask) in [crate::gdk_event::GDK_BUTTON1_MASK, crate::gdk_event::GDK_BUTTON2_MASK, crate::gdk_event::GDK_BUTTON3_MASK].into_iter().enumerate() {
        let btn = idx + 1;
        if pointer.buttons.get(btn / 8).is_some_and(|v| v & (1 << (btn % 8)) != 0) { state |= mask; }
    }
    state | (u32::from(group.base | group.latched | group.locked) << NATIVE_INPUT_GROUP_SHIFT)
}

pub(crate) fn native_device_descriptor(
    details: &X11InputDetails, cls: &GdkNativeInputClassification, atoms: &mut crate::gdk_values::GdkAtomTable,
) -> Result<GdkDeviceDescriptor, ToolkitError> {
    let device = details.device().ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?;
    let name = std::str::from_utf8(native_device_name(device)).map_err(|_| err(ErrorKind::InvalidText, "gdk device: invalid name"))?;
    let mut desc = GdkDeviceDescriptor {
        name: name.to_owned(), device_type: cls.device_type, source: cls.source, mode: cls.mode,
        has_cursor: cls.has_cursor, vendor_id: cls.vendor_id.clone(), product_id: cls.product_id.clone(),
        num_touches: cls.num_touches, axes: Vec::new(), keys: Vec::new(), pad: None,
    };
    let mut classified = cls.axes.iter();
    for class in &device.classes {
        match class {
            X11InputClass::Keys { keycodes, .. } => {
                desc.keys = keycodes.iter().map(|k| GdkDeviceKey { keyval: *k, modifiers: 0 }).collect();
            }
            X11InputClass::Valuator { number, label, minimum, maximum, resolution, .. } => {
                let axis = classified.next().filter(|a| a.number == *number)
                    .ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?;
                let label = if *label == 0 { None } else {
                    let obs = details.labels.iter().find(|o| o.atom == *label)
                        .ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?;
                    let s = std::str::from_utf8(obs.name.as_bytes()).map_err(|_| err(ErrorKind::InvalidText, "gdk device: invalid name"))?;
                    Some(atoms.intern(s, false).map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("gdk device: atom: {e:?}")))?)
                };
                desc.axes.push(GdkDeviceAxis { label, use_: axis.use_, minimum: minimum.to_f64(), maximum: maximum.to_f64(), resolution: f64::from(*resolution) });
            }
            _ => {}
        }
    }
    if classified.next().is_some() { return Err(err(ErrorKind::Io, "gdk device: invalid backend observation")); }
    validate_descriptor(&desc)?;
    Ok(desc)
}

fn native_client_pair(inv: &crate::x11::input::X11InputDiscovery) -> Result<(&crate::x11::input::X11InputDevice, &crate::x11::input::X11InputDevice), ToolkitError> {
    let find = |id| inv.devices.iter().find(|d| Some(d.id) == id).ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
    let pointer = find(inv.client_pointer)?;
    let keyboard = find(pointer.attachment)?;
    if pointer.use_ != X11InputDeviceUse::MasterPointer || keyboard.use_ != X11InputDeviceUse::MasterKeyboard
        || keyboard.attachment != Some(pointer.id) || !pointer.enabled || !keyboard.enabled
    {
        return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
    }
    Ok((pointer, keyboard))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct GdkNativeHierarchyChange { pub device: u16, pub flags: u32 }

impl GdkDeviceManager {
    fn multidevice_display(&self) -> Result<GdkNativeDisplay, ToolkitError> {
        let d = self.native_display()?;
        if d.program().snapshot().core_devices_only { Err(err(ErrorKind::Unsupported, "gdk device: unsupported")) } else { Ok(d) }
    }

    pub(crate) fn native_device_by_value(&self, id: u16) -> Option<GdkDevice> {
        self.0.devices.borrow().iter().find(|d| !d.is_retired() && d.get_native_input_id().is_some_and(|n| n.value() == id)).cloned()
    }

    pub(crate) fn event_device_by_value(&self, id: u16) -> Option<GdkDevice> {
        if let Some(d) = self.native_device_by_value(id) { return Some(d); }
        let masters = self.0.client_masters.get()?;
        let display = self.native_display().ok()?;
        let core = if id == masters[0].value() { display.native_core_pointer() }
            else if id == masters[1].value() { display.native_core_keyboard() }
            else { return None; };
        core.core_input_authority().then_some(core)
    }

    pub(crate) fn client_master_id(&self, device: &GdkDevice) -> Option<u16> {
        self.client_master(device).map(X11InputDeviceId::value)
    }

    pub(crate) fn client_master(&self, device: &GdkDevice) -> Option<X11InputDeviceId> {
        let display = self.native_display().ok()?;
        let core = *device == display.native_core_pointer() || *device == display.native_core_keyboard();
        if core && device.state().adopted_core { return device.get_native_input_id(); }
        let masters = self.0.client_masters.get()?;
        if !device.core_input_authority() { return None; }
        if *device == display.native_core_pointer() { Some(masters[0]) }
        else if *device == display.native_core_keyboard() { Some(masters[1]) }
        else { None }
    }

    fn native_device(&self, id: X11InputDeviceId) -> Option<GdkDevice> {
        self.0.devices.borrow().iter().find(|d| !d.is_retired() && d.get_native_input_id() == Some(id)).cloned()
    }

    async fn import_native(&self, id: X11InputDeviceId, allow_parent: bool) -> Result<GdkDevice, ToolkitError> {
        use X11InputDeviceUse as U;
        self.0.display.ensure_open()?;
        let display = self.multidevice_display()?;
        let first = display.query_input_description(id).await.map_err(native_device_error)?;
        let raw = first.observation.device().ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?;
        let (use_, partner, client) = (raw.use_, raw.attachment, first.observation.discovery.client_pointer);
        let (pair, slave) = (matches!(use_, U::MasterPointer | U::MasterKeyboard), matches!(use_, U::SlavePointer | U::SlaveKeyboard));
        let mut descriptions = vec![first];
        if pair {
            let partner = partner.ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"))?;
            let paired = descriptions[0].observation.discovery.devices.iter().any(|p| {
                p.id == partner && p.attachment == Some(id)
                    && matches!((use_, p.use_), (U::MasterPointer, U::MasterKeyboard) | (U::MasterKeyboard, U::MasterPointer))
            });
            if !paired { return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy")); }
            descriptions.push(display.query_input_description(partner).await.map_err(native_device_error)?);
        } else if slave {
            let partner = partner.ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"))?;
            let disc = &descriptions[0].observation.discovery;
            if self.native_device(partner).is_none() && self.client_core_master(&display, disc, partner).is_none() {
                let expected = if use_ == U::SlavePointer { U::MasterPointer } else { U::MasterKeyboard };
                if !allow_parent || !disc.devices.iter().any(|d| d.id == partner && d.use_ == expected) {
                    return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
                }
                Box::pin(self.import_native(partner, false)).await?;
            }
        }
        let mut admitted = Vec::new();
        for d in &descriptions {
            let raw = d.observation.device().ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?;
            if !raw.enabled { return Err(err(ErrorKind::Io, "gdk device: invalid backend observation")); }
            admitted.push((d.descriptor.clone()?, d.observation.clone()));
        }
        let existing: Vec<GdkDevice> = admitted.iter().filter_map(|(_, d)| self.native_device(d.id)).collect();
        if !existing.is_empty() { return self.reuse_native(id, partner, pair, slave, &existing, &admitted); }
        if display.native_core_pointer().core_input_authority() && pair && (client == Some(id) || client == partner) {
            return Err(err(ErrorKind::Io, "gdk device: core adoption required"));
        }
        let master = if slave {
            let disc = &descriptions[0].observation.discovery;
            let m = partner.and_then(|p| self.native_device(p).or_else(|| self.client_core_master(&display, disc, p)))
                .ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"))?;
            if m.get_device_type() != GdkDeviceType::Master || (m.get_source() == GdkInputSource::Keyboard) != (use_ == U::SlaveKeyboard) {
                return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
            }
            Some(m)
        } else { None };
        let devices: Vec<GdkDevice> = admitted.into_iter().map(|(desc, det)| self.make_device(desc, Some(det), Some(display.downgrade()))).collect();
        if pair {
            devices[0].0.state.borrow_mut().associated = Some(Rc::downgrade(&devices[1].0));
            devices[1].0.state.borrow_mut().associated = Some(Rc::downgrade(&devices[0].0));
        } else if let Some(m) = &master {
            let mut s = devices[0].0.state.borrow_mut();
            s.associated = Some(Rc::downgrade(&m.0));
            s.seat_owner = m.get_seat().map(|seat| Rc::downgrade(&seat.0));
        }
        self.0.devices.borrow_mut().extend(devices.iter().cloned());
        if pair {
            let (ptr, kb) = if use_ == U::MasterPointer { (&devices[0], &devices[1]) } else { (&devices[1], &devices[0]) };
            self.0.added.emit(&devices[0]);
            let seat_id = ptr.get_native_input_id().map_or(0, |n| u64::from(n.value()));
            let seat = GdkSeat::new(self, seat_id, ptr, kb)?;
            display.add_seat(seat).map_err(native_device_error)?;
            self.0.added.emit(&devices[1]);
        } else {
            if let Some(seat) = devices[0].get_seat() { seat.reconcile(); }
            for d in &devices { self.0.added.emit(d); }
        }
        devices.into_iter().find(|d| d.get_native_input_id() == Some(id)).ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"))
    }

    fn client_core_master(&self, display: &GdkNativeDisplay, disc: &crate::x11::input::X11InputDiscovery, master: X11InputDeviceId) -> Option<GdkDevice> {
        let (ptr, kb) = native_client_pair(disc).ok()?;
        let core = if master == ptr.id { display.native_core_pointer() }
            else if master == kb.id { display.native_core_keyboard() }
            else { return None; };
        core.core_input_authority().then_some(core)
    }

    pub(crate) async fn import_native_hierarchy(&self) -> Result<(), ToolkitError> {
        let display = self.multidevice_display()?;
        let inv = display.query_input_devices().await.map_err(native_device_error)?;
        let client = native_client_pair(&inv).map(|(p, k)| [p.id, k.id]).ok();
        self.0.client_masters.set(client);
        if client.is_some() { let _ = self.adopt_native_core_pair().await; }
        for dev in inv.devices.iter().filter(|d| d.enabled) {
            if client.is_some_and(|pair| pair.contains(&dev.id)) { continue; }
            drop(self.import_native(dev.id, true).await);
        }
        Ok(())
    }

    pub(crate) async fn apply_native_hierarchy(&self, changes: &[GdkNativeHierarchyChange]) -> Result<(), ToolkitError> {
        let display = self.multidevice_display()?;
        let disabled: Vec<u16> = changes.iter().filter(|c| c.flags & NATIVE_DEVICE_DISABLED != 0).map(|c| c.device).collect();
        let leaving = |p: &GdkDevice| p.get_native_input_id().is_some_and(|id| disabled.contains(&id.value()));
        for c in changes {
            if c.flags & NATIVE_DEVICE_ENABLED != 0 {
                let inv = display.query_input_devices().await.map_err(native_device_error)?;
                if let Some(d) = inv.devices.iter().find(|d| d.id.value() == c.device) { drop(self.import_native(d.id, true).await); }
            } else if c.flags & NATIVE_DEVICE_DISABLED != 0 {
                if let Some(d) = self.native_device_by_value(c.device) {
                    if d.get_device_type() == GdkDeviceType::Master {
                        if let Some(seat) = d.get_seat() { display.remove_seat(&seat).map_err(native_device_error)?; }
                    }
                    self.remove_device_sparing(&d, leaving)?;
                }
            } else if c.flags & (NATIVE_SLAVE_ATTACHED | NATIVE_SLAVE_DETACHED) != 0 {
                let (Some(slave), Some(id)) = (self.native_device_by_value(c.device), self.native_device_by_value(c.device).and_then(|s| s.get_native_input_id())) else { continue };
                let mut master = None;
                if c.flags & NATIVE_SLAVE_ATTACHED != 0 {
                    let desc = display.query_input_description(id).await.map_err(native_device_error)?;
                    let raw = desc.observation.device().ok_or_else(|| err(ErrorKind::Io, "gdk device: invalid backend observation"))?;
                    master = raw.attachment.and_then(|aid| self.native_device(aid).or_else(|| self.client_core_master(&display, &desc.observation.discovery, aid)));
                }
                self.attach_slave(&slave, master.as_ref())?;
            }
        }
        Ok(())
    }

    pub(crate) async fn refresh_native_axes(&self, device: &GdkDevice) -> Result<(), ToolkitError> {
        let display = self.multidevice_display()?;
        let id = device.get_native_input_id().ok_or_else(|| err(ErrorKind::Unsupported, "gdk device: unsupported"))?;
        let desc = display.query_input_description(id).await.map_err(native_device_error)?;
        let descriptor = desc.descriptor?;
        {
            let mut s = device.0.state.borrow_mut();
            s.native = Some(desc.observation);
            s.scroll_last.clear();
        }
        self.replace_axes(device, descriptor.axes)
    }

    fn reuse_native(
        &self, id: X11InputDeviceId, partner: Option<X11InputDeviceId>, pair: bool, slave: bool,
        existing: &[GdkDevice], admitted: &[(GdkDeviceDescriptor, Arc<X11InputDetails>)],
    ) -> Result<GdkDevice, ToolkitError> {
        if existing.len() != admitted.len() { return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy")); }
        for (dev, (_, det)) in existing.iter().zip(admitted) {
            let same = dev.state().native.as_ref().and_then(|n| n.device()).zip(det.device()).is_some_and(|(o, n)| o.same_description_as(n));
            if !same { return Err(err(ErrorKind::Stale, "gdk device: stale observation")); }
        }
        if pair && (existing[0].get_associated_device().as_ref() != Some(&existing[1]) || existing[1].get_associated_device().as_ref() != Some(&existing[0])) {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
        }
        if slave && existing[0].get_associated_device().and_then(|d| d.get_native_input_id()) != partner {
            return Err(err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"));
        }
        existing.iter().find(|d| d.get_native_input_id() == Some(id)).cloned().ok_or_else(|| err(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy"))
    }

    async fn adopt_native_core_pair(&self) -> Result<(), ToolkitError> {
        self.0.display.ensure_open()?;
        let display = self.multidevice_display()?;
        let (pointer, keyboard) = (display.native_core_pointer(), display.native_core_keyboard());
        if !pointer.core_input_authority() || !keyboard.core_input_authority() {
            return Err(err(ErrorKind::Unsupported, "gdk device: unsupported"));
        }
        let inv = display.query_input_devices().await.map_err(native_device_error)?;
        let (np, nk) = native_client_pair(&inv)?;
        let ids = [np.id, nk.id];
        let mut adopted = Vec::new();
        for id in ids {
            let desc = display.query_input_description(id).await.map_err(native_device_error)?;
            let (p, k) = native_client_pair(&desc.observation.discovery)?;
            if [p.id, k.id] != ids { return Err(err(ErrorKind::Stale, "gdk device: stale observation")); }
            adopted.push((desc.descriptor.clone()?, desc.observation.clone()));
        }
        for dev in [&pointer, &keyboard] { self.0.display.idle_device_grab_intent(dev)?; }
        if !pointer.core_input_authority() || !keyboard.core_input_authority()
            || self.get_client_pointer().as_ref() != Some(&pointer) || pointer.get_associated_device().as_ref() != Some(&keyboard)
        {
            return Err(err(ErrorKind::Stale, "gdk device: stale observation"));
        }
        for ((descriptor, details), dev) in adopted.into_iter().zip([&pointer, &keyboard]) {
            let mut s = dev.0.state.borrow_mut();
            s.descriptor = descriptor;
            s.native = Some(details);
            s.adopted_core = true;
            s.last_event_window = None;
        }
        Ok(())
    }
}
