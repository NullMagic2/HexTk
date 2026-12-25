//! GtkPlug and GtkSocket XEMBED embedding over the native X11 display.

use crate::accelerator::{
    AcceleratorClosure, AcceleratorFlags, AcceleratorGroup, AcceleratorKey, AcceleratorPolicy,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::{GdkDisplay, GdkNativeDisplay};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventPayload, GdkEventType};
use crate::geometry::GdkRectangle;
use crate::scaling::ScaleFactor;
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    WidgetClass, WidgetError, WidgetEvent, WidgetFocusDirection, WidgetFocusRequest,
    WidgetNativeClassFuture, WidgetNativeLifecycleKind, WidgetParentEvent, WidgetState,
};
use crate::widget_layout::WidgetAxisSize;
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::{WeakWindow, Window, WindowPlugRole, WindowType};
use crate::window_group::{WindowEnvironment, WindowGroup};
use crate::x11::{
    X11Atom, X11AtomName, X11DesktopOperation, X11DesktopResult, X11Event, X11EventKind,
    X11EventMask, X11NativeDesktopOperation, X11NativeDesktopResult, X11PeerCoreOperation,
    X11PeerWindow, X11PropertyData, X11Window, X11WindowGeometry, X11WindowMapState,
};
use crate::x11_worker::{X11Operation, X11OperationResult};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub(crate) const XEMBED_PROTOCOL_VERSION: u32 = 1;
pub(crate) const XEMBED_MAPPED: u32 = 1;
const XEMBED_INFO_ATOM_NAME: &[u8] = b"_XEMBED_INFO";
const XEMBED_MESSAGE_ATOM_NAME: &[u8] = b"_XEMBED";
const WM_NORMAL_HINTS_ATOM_NAME: &[u8] = b"WM_NORMAL_HINTS";
const WM_SIZE_HINTS_ATOM_NAME: &[u8] = b"WM_SIZE_HINTS";
const XEMBED_MESSAGE_FORMAT: u8 = 32;
const XEMBED_INFO_WORDS: u32 = 2;
const WORD_BYTES: usize = 4;

const XEMBED_EMBEDDED_NOTIFY: u32 = 0;
const XEMBED_WINDOW_ACTIVATE: u32 = 1;
const XEMBED_WINDOW_DEACTIVATE: u32 = 2;
const XEMBED_REQUEST_FOCUS: u32 = 3;
const XEMBED_FOCUS_IN: u32 = 4;
const XEMBED_FOCUS_OUT: u32 = 5;
const XEMBED_FOCUS_NEXT: u32 = 6;
const XEMBED_FOCUS_PREV: u32 = 7;
const XEMBED_MODALITY_ON: u32 = 10;
const XEMBED_MODALITY_OFF: u32 = 11;
const XEMBED_GTK_GRAB_KEY: u32 = 108;
const XEMBED_GTK_UNGRAB_KEY: u32 = 109;
const XEMBED_FOCUS_CURRENT: u32 = 0;
const XEMBED_FOCUS_FIRST: u32 = 1;
const XEMBED_FOCUS_LAST: u32 = 2;
const XEMBED_FOCUS_WRAPAROUND: u32 = 1;
const XEMBED_VERSION_UNKNOWN: u32 = u32::MAX;

const EVENT_CREATE_NOTIFY: u8 = 16;
const EVENT_MAP_REQUEST: u8 = 20;
const EVENT_CONFIGURE_REQUEST: u8 = 23;
const REQUEST_PARENT_OFFSET: usize = 4;
const REQUEST_WINDOW_OFFSET: usize = 8;
const CONFIGURE_REQUEST_MASK_OFFSET: usize = 26;
const CONFIGURE_POSITION_MASK: u16 = 0x0003;
const CONFIGURE_SIZE_MASK: u16 = 0x000c;
const EMBEDDED_APP_WANTS_FOCUS: u8 = 20;

const WM_SIZE_HINTS_WORDS: u32 = 18;
const WM_SIZE_HINTS_MIN_SIZE: u32 = 1 << 4;
const WM_SIZE_HINTS_BASE_SIZE: u32 = 1 << 8;
const WM_SIZE_HINTS_MIN_WIDTH: usize = 5;
const WM_SIZE_HINTS_MIN_HEIGHT: usize = 6;
const WM_SIZE_HINTS_BASE_WIDTH: usize = 15;
const WM_SIZE_HINTS_BASE_HEIGHT: usize = 16;
const MIN_PLUG_REQUEST: i32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XEmbedErrorKind {
    Destroyed,
    WrongDisplay,
    WrongNativeWindow,
    WrongReply,
    Busy,
    Stale,
    Context,
    Native,
    NotAnchored,
}

#[derive(Debug)]
pub struct XEmbedError {
    pub kind: XEmbedErrorKind,
    source: Option<Box<dyn std::error::Error>>,
}

impl XEmbedError {
    fn new(kind: XEmbedErrorKind) -> Self { Self { kind, source: None } }
    fn source(kind: XEmbedErrorKind, source: impl std::error::Error + 'static) -> Self {
        Self { kind, source: Some(Box::new(source)) }
    }
    fn native(source: impl std::error::Error + 'static) -> Self {
        Self::source(XEmbedErrorKind::Native, source)
    }
}

impl std::fmt::Display for XEmbedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "XEmbed: {:?}", self.kind)
    }
}
impl std::error::Error for XEmbedError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> { self.source.as_deref() }
}

fn wrong_reply<T>() -> Result<T, XEmbedError> { Err(XEmbedError::new(XEmbedErrorKind::WrongReply)) }

async fn request(display: &GdkNativeDisplay, op: X11Operation) -> Result<X11OperationResult, XEmbedError> {
    display.worker().submit(op).map_err(|e| XEmbedError::native(e.error))?.await.map_err(XEmbedError::native)
}

async fn desktop(display: &GdkNativeDisplay, op: X11DesktopOperation) -> Result<X11DesktopResult, XEmbedError> {
    match request(display, X11Operation::Desktop(op)).await? {
        X11OperationResult::Desktop(r) => Ok(r),
        _ => wrong_reply(),
    }
}

async fn intern(display: &GdkNativeDisplay, name: &[u8]) -> Result<X11Atom, XEmbedError> {
    let name = X11AtomName::new(name.to_vec()).map_err(XEmbedError::native)?;
    match request(display, X11Operation::InternAtom { name, only_if_exists: false }).await? {
        X11OperationResult::AtomInterned(atom) => atom.map_or_else(wrong_reply, Ok),
        _ => wrong_reply(),
    }
}

fn desktop_now(display: &GdkNativeDisplay, op: X11DesktopOperation) -> Result<X11DesktopResult, XEmbedError> {
    display.worker().wait_native(desktop(display, op)).map_err(XEmbedError::native)?
}

fn intern_now(display: &GdkNativeDisplay, name: &[u8]) -> Result<X11Atom, XEmbedError> {
    display.worker().wait_native(intern(display, name)).map_err(XEmbedError::native)?
}

fn peer_now(display: &GdkNativeDisplay, id: u32) -> Result<X11PeerWindow, XEmbedError> {
    match desktop_now(display, X11DesktopOperation::PeerWindow { id })? {
        X11DesktopResult::PeerWindow(peer) => Ok(peer),
        _ => wrong_reply(),
    }
}

fn peer_map_state(display: &GdkNativeDisplay, window: X11PeerWindow) -> Result<X11WindowMapState, XEmbedError> {
    match desktop_now(display, X11DesktopOperation::PeerAttributes { window })? {
        X11DesktopResult::Attributes(a) if !a.input_only => Ok(a.map_state),
        X11DesktopResult::Attributes(_) => Err(XEmbedError::new(XEmbedErrorKind::WrongNativeWindow)),
        _ => wrong_reply(),
    }
}

fn peer_core(display: &GdkNativeDisplay, window: X11PeerWindow, operation: X11PeerCoreOperation) -> Result<(), XEmbedError> {
    let op = X11DesktopOperation::Native(X11NativeDesktopOperation::PeerCore { window, operation });
    match desktop_now(display, op)? {
        X11DesktopResult::Native(X11NativeDesktopResult::Sent(_) | X11NativeDesktopResult::Done) => Ok(()),
        _ => wrong_reply(),
    }
}

fn words_of(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(WORD_BYTES).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect()
}

fn read_words(
    display: &GdkNativeDisplay,
    window: X11PeerWindow,
    property: X11Atom,
    property_type: X11Atom,
    length: u32,
) -> Result<Option<Vec<u32>>, XEmbedError> {
    let op = X11NativeDesktopOperation::PropertyGet {
        window, property, expected_type: Some(property_type), offset: 0, length, delete: false,
    };
    let X11DesktopResult::Native(X11NativeDesktopResult::Property(reply)) =
        desktop_now(display, X11DesktopOperation::Native(op))?
    else { return wrong_reply(); };
    if reply.property_type != Some(property_type) || reply.format != XEMBED_MESSAGE_FORMAT {
        return Ok(None);
    }
    Ok(reply.data.map(|d| words_of(d.encoded())))
}

fn read_info(display: &GdkNativeDisplay, window: X11PeerWindow, info_atom: X11Atom) -> Result<Option<(u32, u32)>, XEmbedError> {
    let words = read_words(display, window, info_atom, info_atom, XEMBED_INFO_WORDS)?;
    Ok(words.filter(|w| w.len() >= XEMBED_INFO_WORDS as usize).map(|w| (w[0], w[1])))
}

fn write_info(display: &GdkNativeDisplay, window: X11Window, info_atom: X11Atom, flags: u32) -> Result<(), XEmbedError> {
    let data = X11PropertyData::from_words(vec![XEMBED_PROTOCOL_VERSION, flags]).map_err(XEmbedError::native)?;
    let op = X11Operation::ChangeProperty { window, property: info_atom, property_type: info_atom, data };
    match display.worker().wait_native(request(display, op)).map_err(XEmbedError::native)?? {
        X11OperationResult::PropertyChanged(_) => Ok(()),
        _ => wrong_reply(),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct XEmbedMessage { message: u32, detail: u32, data1: u32, data2: u32 }

impl XEmbedMessage {
    const fn new(message: u32, detail: u32, data1: u32, data2: u32) -> Self {
        Self { message, detail, data1, data2 }
    }
    fn decode(event: &X11Event, window: u32, atom: X11Atom) -> Option<Self> {
        let X11EventKind::ClientMessage { window: target, message_type, format, data } = &event.kind else {
            return None;
        };
        if *target != window || *message_type != atom.id() || *format != XEMBED_MESSAGE_FORMAT {
            return None;
        }
        let w = words_of(data);
        Some(Self::new(w[1], w[2], w[3], w[4]))
    }
}

fn send_message(
    display: &GdkNativeDisplay,
    message_atom: X11Atom,
    recipient: X11PeerWindow,
    time: u32,
    msg: XEmbedMessage,
) -> Result<(), XEmbedError> {
    let op = X11DesktopOperation::ClientMessage {
        destination: recipient,
        window: recipient,
        message_type: message_atom,
        payload: [time, msg.message, msg.detail, msg.data1, msg.data2],
    };
    match desktop_now(display, op)? {
        X11DesktopResult::Sent(_) => Ok(()),
        _ => wrong_reply(),
    }
}

fn raw_word(b: &[u8], o: usize) -> u32 { u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) }
fn raw_half(b: &[u8], o: usize) -> u16 { u16::from_le_bytes([b[o], b[o + 1]]) }
fn event_time(env: &WindowEnvironment) -> u32 {
    env.native_services().map_or(0, |s| s.events.get_current_event_time())
}
fn backward(dir: WidgetFocusDirection) -> bool {
    matches!(dir, WidgetFocusDirection::Up | WidgetFocusDirection::Left | WidgetFocusDirection::TabBackward)
}

struct XEmbedEntry<T> { display: GdkDisplay, id: u32, object: T }

#[derive(Default)]
pub(crate) struct XEmbedState {
    sockets: RefCell<Vec<XEmbedEntry<WeakSocket>>>,
    plugs: RefCell<Vec<XEmbedEntry<WeakPlug>>>,
    current: RefCell<Vec<XEmbedMessage>>,
}

struct XEmbedMessageScope<'a>(&'a XEmbedState);
impl Drop for XEmbedMessageScope<'_> {
    fn drop(&mut self) { self.0.current.borrow_mut().pop(); }
}

fn lookup_entry<T: crate::handle::RcHandle>(
    list: &RefCell<Vec<XEmbedEntry<crate::handle::WeakHandle<T>>>>,
    display: &GdkDisplay,
    id: u32,
) -> Option<T> {
    let mut entries = list.borrow_mut();
    entries.retain(|e| e.object.upgrade().is_some());
    entries.iter().find(|e| e.id == id && e.display == *display).and_then(|e| e.object.upgrade())
}

fn register_entry<T: crate::handle::RcHandle>(
    list: &RefCell<Vec<XEmbedEntry<crate::handle::WeakHandle<T>>>>,
    display: GdkDisplay,
    id: u32,
    obj: &T,
) {
    let mut entries = list.borrow_mut();
    entries.retain(|e| e.id != id || e.display != display);
    entries.push(XEmbedEntry { display, id, object: obj.downgrade() });
}

fn unregister_entry<T>(list: &RefCell<Vec<XEmbedEntry<T>>>, display: &GdkDisplay, id: u32) {
    list.borrow_mut().retain(|e| e.id != id || e.display != *display);
}

impl XEmbedState {
    fn socket(&self, display: &GdkDisplay, id: u32) -> Option<Socket> { lookup_entry(&self.sockets, display, id) }
    fn plug(&self, display: &GdkDisplay, id: u32) -> Option<Plug> { lookup_entry(&self.plugs, display, id) }
    fn is_plug_window(&self, window: &Window) -> bool {
        self.plugs.borrow().iter().any(|e| {
            e.object.upgrade().is_some_and(|p| p.widget().shares_state_with(&window.widget()))
        })
    }
    fn register_socket(&self, display: GdkDisplay, id: u32, socket: &Socket) {
        register_entry(&self.sockets, display, id, socket);
    }
    fn unregister_socket(&self, display: &GdkDisplay, id: u32) { unregister_entry(&self.sockets, display, id); }
    fn register_plug(&self, display: GdkDisplay, id: u32, plug: &Plug) {
        register_entry(&self.plugs, display, id, plug);
    }
    fn unregister_plug(&self, display: &GdkDisplay, id: u32) { unregister_entry(&self.plugs, display, id); }
    fn push(&self, message: XEmbedMessage) -> XEmbedMessageScope<'_> {
        self.current.borrow_mut().push(message);
        XEmbedMessageScope(self)
    }
    fn focus_flags(&self) -> u32 {
        self.current.borrow().last().map_or(0, |c| match c.message {
            XEMBED_FOCUS_IN | XEMBED_FOCUS_NEXT | XEMBED_FOCUS_PREV => c.data1 & XEMBED_FOCUS_WRAPAROUND,
            _ => 0,
        })
    }
    fn focus_wrapped(&self) -> bool {
        self.current.borrow().last().is_some_and(|c| c.data1 & XEMBED_FOCUS_WRAPAROUND != 0)
    }
    fn set_focus_wrapped(&self) {
        if let Some(c) = self.current.borrow_mut().last_mut() { c.data1 |= XEMBED_FOCUS_WRAPAROUND; }
    }
}

#[derive(Clone)]
pub struct XEmbedSocketWindow { display: GdkDisplay, peer: X11PeerWindow }

impl XEmbedSocketWindow {
    pub fn get_display(&self) -> GdkDisplay { self.display.clone() }
    pub fn get_id(&self) -> u32 { self.peer.id() }
}

pub(crate) type XEmbedPlugWindow = XEmbedSocketWindow;

struct PlugNative {
    display: GdkNativeDisplay,
    window: X11Window,
    root: X11PeerWindow,
    info_atom: X11Atom,
    message_atom: X11Atom,
    filter: HandlerId,
}
impl Drop for PlugNative {
    fn drop(&mut self) { self.display.remove_native_filter(self.filter); }
}

type PlugFocus = Rc<dyn Fn(&WidgetFocusRequest) -> Result<bool, WidgetError>>;

#[doc(hidden)]
pub struct PlugInner {
    window: Window,
    role_focus: Option<PlugFocus>,
    socket: RefCell<Option<XEmbedSocketWindow>>,
    local_socket: RefCell<Option<WeakSocket>>,
    native: RefCell<Option<Rc<PlugNative>>>,
    grabbed_keys: RefCell<Option<Vec<AcceleratorKey>>>,
    modality_group: RefCell<Option<WindowGroup>>,
    modality_window: RefCell<Option<Window>>,
    lifecycle: RefCell<Vec<(WidgetNativeLifecycleKind, HandlerId)>>,
    keys_handler: Cell<Option<HandlerId>>,
    focus_handler: Cell<Option<HandlerId>>,
    failure: RefCell<Option<XEmbedError>>,
    retired: Cell<bool>,
}

impl PlugInner {
    fn disconnect(&self) {
        let widget = self.window.widget();
        for (kind, handler) in self.lifecycle.borrow_mut().drain(..) {
            widget.disconnect_native_lifecycle(kind, handler);
        }
        if let Some(h) = self.keys_handler.take() { self.window.disconnect_keys_changed(h); }
        if let Some(h) = self.focus_handler.take() { self.window.disconnect_set_focus(h); }
    }
}
impl Drop for PlugInner {
    fn drop(&mut self) { self.disconnect(); }
}

/// GtkPlug: a toplevel Window embedded into a socket window of this or another client.
#[derive(Clone)]
pub struct Plug(Rc<PlugInner>);
crate::impl_rc_handle!(Plug => PlugInner);
pub(crate) type WeakPlug = crate::handle::WeakHandle<Plug>;

impl WidgetObject for Plug {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.window().show_all_children() }
}

impl Plug {
    pub fn new(environment: &WindowEnvironment, socket_id: u32) -> Result<Self, XEmbedError> {
        let plug = Self::create(environment)?;
        plug.construct(socket_id)?;
        Ok(plug)
    }

    pub fn new_for_display(
        environment: &WindowEnvironment,
        display: &GdkNativeDisplay,
        socket_id: u32,
    ) -> Result<Self, XEmbedError> {
        let plug = Self::create(environment)?;
        plug.widget()
            .bind_native_screen(Some(&display.get_default_screen()))
            .map_err(|e| XEmbedError::source(XEmbedErrorKind::Context, e))?;
        plug.construct_for_display(display, socket_id)?;
        Ok(plug)
    }

    fn create(environment: &WindowEnvironment) -> Result<Self, XEmbedError> {
        let window = Window::with_type_environment(WindowType::Toplevel, environment)
            .map_err(|e| XEmbedError::source(XEmbedErrorKind::Context, e))?;
        let plug = Self(Rc::new_cyclic(|weak: &Weak<PlugInner>| {
            let weak = WeakPlug::from_weak(weak.clone());
            let focus: PlugFocus = Rc::new(move |req| match weak.upgrade() {
                Some(plug) if !plug.widget().has_container_parent() => plug.focus(req.direction),
                _ => req.widget.focus_default(),
            });
            Self::inner(window, Some(focus))
        }));
        plug.install_role(None);
        plug.connect_window()?;
        Ok(plug)
    }

    fn inner(window: Window, role_focus: Option<PlugFocus>) -> PlugInner {
        PlugInner {
            window, role_focus,
            socket: RefCell::new(None), local_socket: RefCell::new(None), native: RefCell::new(None),
            grabbed_keys: RefCell::new(None), modality_group: RefCell::new(None),
            modality_window: RefCell::new(None), lifecycle: RefCell::new(Vec::new()),
            keys_handler: Cell::new(None), focus_handler: Cell::new(None),
            failure: RefCell::new(None), retired: Cell::new(false),
        }
    }

    fn install_role(&self, parent: Option<X11PeerWindow>) {
        if let Some(focus) = &self.0.role_focus {
            self.window().set_plug_role(Some(WindowPlugRole { parent, focus: focus.clone() }));
        }
    }

    pub(crate) fn construct(&self, socket_id: u32) -> Result<(), XEmbedError> {
        if socket_id == 0 { return Ok(()); }
        let display = self.window().environment().native_services()
            .and_then(|s| s.displays.get_default_display())
            .ok_or(XEmbedError::new(XEmbedErrorKind::WrongDisplay))?;
        self.construct_for_display(&display, socket_id)
    }

    pub(crate) fn construct_for_display(&self, display: &GdkNativeDisplay, socket_id: u32) -> Result<(), XEmbedError> {
        if socket_id == 0 { return Ok(()); }
        let identity = display.identity();
        if let Some(socket) = self.window().environment().xembed().socket(&identity, socket_id) {
            return self.join_local_socket(&socket);
        }
        if local_window_has_owner(display, socket_id) {
            return Err(XEmbedError::new(XEmbedErrorKind::WrongNativeWindow));
        }
        let peer = peer_now(display, socket_id)?;
        if peer_map_state(display, peer).is_err() { return Ok(()); }
        *self.0.local_socket.borrow_mut() = None;
        *self.0.socket.borrow_mut() = Some(XEmbedSocketWindow { display: identity, peer });
        if !self.widget().get_realized() { self.install_role(Some(peer)); }
        self.widget().notify_property("embedded");
        Ok(())
    }

    fn connect_window(&self) -> Result<(), XEmbedError> {
        let widget = self.widget();
        let ctx = |e| XEmbedError::source(XEmbedErrorKind::Context, e);
        for (kind, after) in [
            (WidgetNativeLifecycleKind::Realize, true),
            (WidgetNativeLifecycleKind::Map, true),
            (WidgetNativeLifecycleKind::Unmap, true),
            (WidgetNativeLifecycleKind::Unrealize, false),
        ] {
            let weak = self.downgrade();
            let h = widget.connect_native_lifecycle(kind, after, move |_| {
                if let Some(p) = weak.upgrade() { p.lifecycle(kind); }
            }).map_err(ctx)?;
            self.0.lifecycle.borrow_mut().push((kind, h));
        }
        let weak = self.downgrade();
        self.0.keys_handler.set(Some(self.window().connect_keys_changed(move |_| {
            if let Some(p) = weak.upgrade() { p.keys_changed(); }
        })));
        let weak = self.downgrade();
        self.0.focus_handler.set(Some(self.window().connect_set_focus(true, move |req| {
            if let Some(p) = weak.upgrade() { p.focus_set(req.target.is_some()); }
        })));
        Ok(())
    }

    fn lifecycle(&self, kind: WidgetNativeLifecycleKind) {
        let child = self.widget().has_container_parent();
        let res = match kind {
            WidgetNativeLifecycleKind::Realize
            | WidgetNativeLifecycleKind::Map
            | WidgetNativeLifecycleKind::Unmap if child => Ok(()),
            WidgetNativeLifecycleKind::Realize => self.attach_native(),
            WidgetNativeLifecycleKind::Map => self.publish_info(true),
            WidgetNativeLifecycleKind::Unmap => self.publish_info(false),
            WidgetNativeLifecycleKind::Unrealize => { self.detach_native(); Ok(()) }
        };
        if let Err(e) = res { self.0.failure.replace(Some(e)); }
    }

    pub fn downgrade(&self) -> WeakPlug { crate::handle::RcHandle::downgrade(self) }
    pub fn unbind(&self) {
        if self.0.retired.replace(true) { return; }
        self.0.disconnect();
        self.detach_native();
    }
    pub fn window(&self) -> Window { self.0.window.clone() }
    pub fn widget(&self) -> WidgetState { self.0.window.widget() }

    pub fn get_id(&self) -> Result<u32, XEmbedError> {
        if self.0.retired.get() { return Err(XEmbedError::new(XEmbedErrorKind::Destroyed)); }
        let widget = self.widget();
        if !widget.get_realized() {
            widget.realize().map_err(|e| XEmbedError::source(XEmbedErrorKind::Native, e))?;
        }
        widget.get_window().map(|w| w.native_window().id()).ok_or(XEmbedError::new(XEmbedErrorKind::Destroyed))
    }

    pub fn get_embedded(&self) -> bool { !self.widget().is_destroyed() && self.0.socket.borrow().is_some() }
    pub fn take_failure(&self) -> Option<XEmbedError> { self.0.failure.borrow_mut().take() }
    fn native(&self) -> Option<Rc<PlugNative>> { self.0.native.borrow().clone() }

    fn set_is_child(&self, is_child: bool) -> Result<(), XEmbedError> {
        let window = self.window();
        if is_child {
            self.modality_off();
            if let Some(g) = self.0.modality_group.take() { let _ = g.remove_window(&window); }
            window.set_is_toplevel(false);
            return Ok(());
        }
        window.set_is_toplevel(true);
        self.install_role(None);
        if self.0.modality_group.borrow().is_none() && self.widget().get_realized() {
            let group = WindowGroup::new();
            group.add_window(&window).map_err(|e| XEmbedError::source(XEmbedErrorKind::Context, e))?;
            self.0.modality_group.replace(Some(group));
        }
        Ok(())
    }

    fn join_local_socket(&self, socket: &Socket) -> Result<(), XEmbedError> {
        if !self.widget().get_realized() {
            self.add_to_socket(socket)?;
            self.widget().notify_property("embedded");
            return Ok(());
        }
        let work = self.window().widget_work_context().ok_or(XEmbedError::new(XEmbedErrorKind::Context))?;
        let (plug, socket) = (self.downgrade(), socket.downgrade());
        let _ = work.spawn_local(async move {
            let (Some(plug), Some(socket)) = (plug.upgrade(), socket.upgrade()) else { return; };
            if let Err(e) = plug.widget().unrealize().await {
                plug.0.failure.replace(Some(XEmbedError::native(e)));
                return;
            }
            match plug.add_to_socket(&socket) {
                Ok(()) => plug.widget().notify_property("embedded"),
                Err(e) => drop(plug.0.failure.replace(Some(e))),
            }
        });
        Ok(())
    }

    fn add_to_socket(&self, socket: &Socket) -> Result<(), XEmbedError> {
        let native = socket.native_state()?;
        let widget = self.widget();
        self.set_is_child(true)?;
        socket.0.plug_widget.replace(Some(self.clone()));
        *self.0.local_socket.borrow_mut() = Some(socket.downgrade());
        *self.0.socket.borrow_mut() = Some(XEmbedSocketWindow { display: native.display.identity(), peer: native.host });
        widget.notify_property("embedded");
        widget.set_parent(&socket.widget()).map_err(|_| XEmbedError::new(XEmbedErrorKind::Context))?;
        Ok(())
    }

    async fn remove_from_socket(&self, socket: &Socket) {
        let widget = self.widget();
        let (realized, was_visible) = (widget.get_realized(), widget.is_visible());
        self.0.local_socket.replace(None);
        self.0.socket.replace(None);
        let _ = widget.unparent_async().await;
        socket.0.plug_widget.replace(None);
        if let Err(e) = self.set_is_child(false) { self.0.failure.replace(Some(e)); }
        socket.plug_removed();
        if realized { self.send_delete_event(); }
        let sw = socket.widget();
        if was_visible && !sw.is_destroyed() && sw.is_visible() { let _ = sw.queue_resize(); }
    }

    fn attach_native(&self) -> Result<(), XEmbedError> {
        let nw = self.widget().get_window().ok_or(XEmbedError::new(XEmbedErrorKind::Destroyed))?;
        let display = nw.native_display().native_desktop().ok_or(XEmbedError::new(XEmbedErrorKind::WrongDisplay))?;
        let root = self.window().get_screen().ok_or(XEmbedError::new(XEmbedErrorKind::WrongDisplay))?.get_root_window();
        let info_atom = intern_now(&display, XEMBED_INFO_ATOM_NAME)?;
        let message_atom = intern_now(&display, XEMBED_MESSAGE_ATOM_NAME)?;
        let weak = self.downgrade();
        let filter = display.add_native_filter(move |ev| { if let Some(p) = weak.upgrade() { p.filter_event(ev); } });
        let window = nw.native_window();
        self.0.native.replace(Some(Rc::new(PlugNative {
            display: display.clone(), window, root, info_atom, message_atom, filter,
        })));
        self.window().environment().xembed().register_plug(display.identity(), window.id(), self);
        if self.0.modality_group.borrow().is_none() {
            let group = WindowGroup::new();
            group.add_window(&self.window()).map_err(|e| XEmbedError::source(XEmbedErrorKind::Context, e))?;
            self.0.modality_group.replace(Some(group));
        }
        write_info(&display, window, info_atom, if self.widget().get_mapped() { XEMBED_MAPPED } else { 0 })?;
        let local = self.0.local_socket.borrow().as_ref().and_then(WeakSocket::upgrade);
        if let Some(socket) = local.filter(|s| s.get_plug_window().is_none()) {
            socket.add_window(window.id(), false)?;
        }
        Ok(())
    }

    fn detach_native(&self) {
        if self.0.socket.replace(None).is_some() {
            self.0.local_socket.replace(None);
            self.widget().notify_property("embedded");
        }
        self.install_role(None);
        self.modality_off();
        if let Some(g) = self.0.modality_group.take() { let _ = g.remove_window(&self.window()); }
        if let Some(n) = self.0.native.take() {
            self.window().environment().xembed().unregister_plug(&n.display.identity(), n.window.id());
        }
    }

    fn publish_info(&self, mapped: bool) -> Result<(), XEmbedError> {
        let Some(native) = self.native() else { return Ok(()); };
        write_info(&native.display, native.window, native.info_atom, if mapped { XEMBED_MAPPED } else { 0 })?;
        if let Some(s) = self.0.local_socket.borrow().as_ref().and_then(WeakSocket::upgrade) { s.info_changed(); }
        Ok(())
    }

    fn filter_event(&self, event: &X11Event) {
        let Some(native) = self.native() else { return; };
        let id = native.window.id();
        if let Some(msg) = XEmbedMessage::decode(event, id, native.message_atom) {
            let env = self.window().environment();
            let _scope = env.xembed().push(msg);
            self.handle_message(msg);
            return;
        }
        if let X11EventKind::Reparent { window, parent, .. } = &event.kind {
            if *window == id && !event.synthetic {
                if let Err(e) = self.apply_parent(&native, *parent) { self.0.failure.replace(Some(e)); }
            }
        }
    }

    fn apply_parent(&self, native: &PlugNative, parent: u32) -> Result<(), XEmbedError> {
        let was_embedded = self.get_embedded();
        let root = native.root.id();
        if was_embedded {
            if self.0.socket.borrow().as_ref().map(XEmbedSocketWindow::get_id) == Some(parent) {
                return Ok(());
            }
            self.0.socket.replace(None);
            self.0.local_socket.replace(None);
            if parent == root {
                if self.0.role_focus.is_some() { self.send_delete_event(); }
                self.widget().notify_property("embedded");
            }
        }
        if parent == root { return Ok(()); }
        let identity = native.display.identity();
        let local = self.window().environment().xembed().socket(&identity, parent);
        if local.is_none() && local_window_has_owner(&native.display, parent) { return Ok(()); }
        let peer = peer_now(&native.display, parent)?;
        *self.0.local_socket.borrow_mut() = local.map(|s| s.downgrade());
        *self.0.socket.borrow_mut() = Some(XEmbedSocketWindow { display: identity, peer });
        let keys = self.0.grabbed_keys.borrow().clone().unwrap_or_default();
        for key in keys {
            self.send_to_socket(XEmbedMessage::new(XEMBED_GTK_GRAB_KEY, 0, key.keyval, key.modifiers));
        }
        self.widget().notify_property("embedded");
        Ok(())
    }

    fn send_delete_event(&self) {
        let widget = self.widget();
        let Some(Ok(window)) = widget.get_window().map(|n| n.state_event_window()) else { return; };
        let mut event = GdkEvent::new(GdkEventType::Delete);
        if event.set_window(Some(window)).is_err() { return; }
        event.set_send_event(false);
        if !widget.event(&event) { widget.destroy(); }
    }

    fn handle_message(&self, msg: XEmbedMessage) {
        let window = self.window();
        match msg.message {
            XEMBED_WINDOW_ACTIVATE => window.observe_embedded_focus(false, true),
            XEMBED_WINDOW_DEACTIVATE => window.observe_embedded_focus(false, false),
            XEMBED_MODALITY_ON => self.modality_on(),
            XEMBED_MODALITY_OFF => self.modality_off(),
            XEMBED_FOCUS_IN => {
                window.observe_embedded_focus(true, true);
                match msg.detail {
                    XEMBED_FOCUS_FIRST => self.focus_first_last(WidgetFocusDirection::TabForward),
                    XEMBED_FOCUS_LAST => self.focus_first_last(WidgetFocusDirection::TabBackward),
                    _ => {}
                }
            }
            XEMBED_FOCUS_OUT => window.observe_embedded_focus(true, false),
            _ => {}
        }
    }

    fn modality_on(&self) {
        if self.0.modality_window.borrow().is_some() { return; }
        let Some(group) = self.0.modality_group.borrow().clone() else { return; };
        let Ok(popup) = Window::with_type_environment(WindowType::Popup, &self.window().environment()) else { return; };
        if group.add_window(&popup).is_ok() { let _ = group.add_grab(&OwnedWidget::new(popup.clone())); }
        self.0.modality_window.replace(Some(popup));
    }

    fn modality_off(&self) {
        let Some(popup) = self.0.modality_window.take() else { return; };
        if let Some(group) = self.0.modality_group.borrow().as_ref() { group.remove_grab(&popup.widget()); }
        popup.widget().destroy();
    }

    fn focus_first_last(&self, direction: WidgetFocusDirection) {
        let window = self.window();
        if window.get_focus().is_some() { let _ = window.set_focus(None); }
        let _ = window.widget().child_focus(direction);
    }

    fn focus(&self, direction: WidgetFocusDirection) -> Result<bool, WidgetError> {
        let window = self.window();
        let child = window.child().map(|c| c.widget_state());
        let had_focus = window.get_focus().is_some();
        if let Some(child) = &child {
            if child.child_focus(direction)? { return Ok(true); }
        }
        if had_focus && window.get_focus().is_some() {
            window.set_focus(None).map_err(|e| e.to_widget_error())?;
        }
        if window.get_focus().is_none() {
            let msg = if backward(direction) { XEMBED_FOCUS_PREV } else { XEMBED_FOCUS_NEXT };
            self.send_focus_message(msg, 0);
        }
        Ok(false)
    }

    fn focus_set(&self, has_target: bool) {
        if has_target && !self.window().has_toplevel_focus() {
            self.send_to_socket(XEmbedMessage::new(XEMBED_REQUEST_FOCUS, 0, 0, 0));
        }
    }

    fn keys_changed(&self) {
        let Ok(mut keys) = self.window().key_bindings() else { return; };
        keys.sort();
        keys.dedup();
        let old = self.0.grabbed_keys.replace(Some(keys.clone()));
        if !self.get_embedded() { return; }
        for k in &keys {
            if old.as_ref().is_none_or(|o| !o.contains(k)) {
                self.send_to_socket(XEmbedMessage::new(XEMBED_GTK_GRAB_KEY, 0, k.keyval, k.modifiers));
            }
        }
        for k in old.unwrap_or_default() {
            if !keys.contains(&k) {
                self.send_to_socket(XEmbedMessage::new(XEMBED_GTK_UNGRAB_KEY, 0, k.keyval, k.modifiers));
            }
        }
    }

    fn send_focus_message(&self, message: u32, detail: u32) {
        let flags = self.window().environment().xembed().focus_flags();
        self.send_to_socket(XEmbedMessage::new(message, detail, flags, 0));
    }

    fn send_to_socket(&self, message: XEmbedMessage) {
        let socket = self.0.socket.borrow().as_ref().map(|s| s.peer);
        let (Some(native), Some(socket)) = (self.native(), socket) else { return; };
        let time = event_time(&self.window().environment());
        if let Err(e) = send_message(&native.display, native.message_atom, socket, time, message) {
            self.0.failure.replace(Some(e));
        }
    }
}

fn local_window_has_owner(display: &GdkNativeDisplay, id: u32) -> bool {
    crate::gdk_window::GdkWindowDisplay::from_native(display).ok()
        .and_then(|w| w.lookup_native_window(id))
        .is_some_and(|w| w.get_user_data().is_some())
}

struct SocketNative {
    display: GdkNativeDisplay,
    environment: WindowEnvironment,
    host: X11PeerWindow,
    scale: ScaleFactor,
    info_atom: X11Atom,
    message_atom: X11Atom,
    hints_atom: X11Atom,
    size_hints_atom: X11Atom,
    filter: HandlerId,
}
impl Drop for SocketNative {
    fn drop(&mut self) {
        self.display.remove_native_filter(self.filter);
        self.environment.xembed().unregister_socket(&self.display.identity(), self.host.id());
    }
}

#[derive(Clone, Copy, Default)]
struct SocketSize {
    request_width: i32,
    request_height: i32,
    have_size: bool,
    is_mapped: bool,
    need_map: bool,
    resize_count: u32,
}

struct SocketToplevel { window: WeakWindow, handler: HandlerId }

#[doc(hidden)]
pub struct SocketInner {
    widget: WidgetState,
    accel_group: AcceleratorGroup,
    native: RefCell<Option<Rc<SocketNative>>>,
    plug: RefCell<Option<XEmbedPlugWindow>>,
    plug_widget: RefCell<Option<Plug>>,
    xembed_version: Cell<u32>,
    size: Cell<SocketSize>,
    focus_in: Cell<bool>,
    active: Cell<bool>,
    toplevel: RefCell<Option<SocketToplevel>>,
    focus_notify: Cell<Option<HandlerId>>,
    removed: Signal<Socket, bool>,
    removed_after: Signal<Socket, bool>,
    failure: RefCell<Option<XEmbedError>>,
}

impl SocketInner {
    fn release_toplevel(&self) {
        if let Some(t) = self.toplevel.take() {
            if let Some(w) = t.window.upgrade() {
                let _ = w.remove_accel_group(&self.accel_group);
                w.disconnect_property_notify(t.handler);
            }
        }
    }
}
impl Drop for SocketInner {
    fn drop(&mut self) {
        if let Some(h) = self.focus_notify.take() { self.widget.disconnect_notify(h); }
        self.release_toplevel();
    }
}

struct SocketWidgetClass(Weak<SocketInner>);
impl SocketWidgetClass {
    fn socket(&self) -> Option<Socket> { self.0.upgrade().map(Socket) }
}

impl WidgetClass for SocketWidgetClass {
    fn realize(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        let window = crate::container::realize_own_window(widget, GdkEventMask::FOCUS_CHANGE)?;
        self.socket().map_or(Ok(()), |s| s.realize_native(&window))
    }

    fn unrealize<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            if let Some(s) = self.socket() {
                if let Some(p) = s.plug_widget() { p.remove_from_socket(&s).await; }
                s.unrealize_native();
            }
            widget.unrealize_default().await
        })
    }

    fn map<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(widget.map_container_default())
    }
    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(widget.unmap_container_default())
    }

    fn size_allocate(&self, widget: &WidgetState, allocation: GdkRectangle, _baseline: i32) -> Result<(), ToolkitError> {
        widget.size_allocate_default(allocation)?;
        if let Some(s) = self.socket() { s.allocate_plug(allocation); }
        Ok(())
    }

    fn get_preferred_width(&self, _widget: &WidgetState) -> WidgetAxisSize {
        self.socket().map_or_else(minimum_request, |s| s.request(true))
    }
    fn get_preferred_height(&self, _widget: &WidgetState) -> WidgetAxisSize {
        self.socket().map_or_else(minimum_request, |s| s.request(false))
    }

    fn draw(&self, draw: &crate::widget::WidgetDraw) -> bool {
        if let Some(p) = self.socket().and_then(|s| s.plug_widget()).filter(|p| p.widget().is_drawable()) {
            let _ = p.widget().draw(&draw.context);
        }
        false
    }

    fn hierarchy_changed(&self, _event: &WidgetParentEvent) {
        if let Some(s) = self.socket() { s.update_toplevel(); }
    }

    fn grab_notify(&self, _widget: &WidgetState, was_shadowed: bool) {
        if let Some(s) = self.socket() {
            let msg = if was_shadowed { XEMBED_MODALITY_OFF } else { XEMBED_MODALITY_ON };
            s.send_plug(XEmbedMessage::new(msg, 0, 0, 0));
        }
    }

    fn key_press_event(&self, event: &WidgetEvent) -> bool { self.socket().is_some_and(|s| s.key_event(event)) }
    fn key_release_event(&self, event: &WidgetEvent) -> bool { self.socket().is_some_and(|s| s.key_event(event)) }

    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let Some(s) = self.socket() else { return Ok(false); };
        match s.plug_widget() {
            Some(p) => p.widget().child_focus(req.direction),
            None => Ok(s.focus(req.direction)),
        }
    }
}

fn minimum_request() -> WidgetAxisSize { WidgetAxisSize { minimum: MIN_PLUG_REQUEST, natural: MIN_PLUG_REQUEST } }

/// GtkSocket: a windowed widget that embeds one plug window of this or another client.
#[derive(Clone)]
pub struct Socket(Rc<SocketInner>);
crate::impl_rc_handle!(Socket => SocketInner);
pub(crate) type WeakSocket = crate::handle::WeakHandle<Socket>;

impl WidgetObject for Socket {
    fn widget_state(&self) -> WidgetState { self.widget() }
}
impl Default for Socket {
    fn default() -> Self { Self::new() }
}

impl Socket {
    pub fn new() -> Self {
        let socket = Self(Rc::new_cyclic(|weak| SocketInner {
            widget: WidgetState::with_builtin_class(Rc::new(SocketWidgetClass(weak.clone())), "GtkSocket", "widget"),
            accel_group: AcceleratorGroup::new(&AcceleratorPolicy::default()),
            native: RefCell::new(None), plug: RefCell::new(None), plug_widget: RefCell::new(None),
            xembed_version: Cell::new(XEMBED_VERSION_UNKNOWN), size: Cell::new(SocketSize::default()),
            focus_in: Cell::new(false), active: Cell::new(false), toplevel: RefCell::new(None),
            focus_notify: Cell::new(None), removed: Signal::new(), removed_after: Signal::new(),
            failure: RefCell::new(None),
        }));
        let widget = socket.widget();
        widget.set_has_window(true).expect("fresh unrealized socket");
        let body = socket.downgrade();
        widget.set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh socket body");
        let weak = socket.downgrade();
        let h = widget.connect_notify(Some("is-focus"), move |_| {
            if let Some(s) = weak.upgrade() { s.update_focus_in(); }
        });
        socket.0.focus_notify.set(Some(h));
        socket
    }

    pub fn downgrade(&self) -> WeakSocket { crate::handle::RcHandle::downgrade(self) }
    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }

    fn anchored_realize(&self) -> Result<(), XEmbedError> {
        let w = self.widget();
        let anchored = w.containing_window().map_err(|e| XEmbedError::source(XEmbedErrorKind::Destroyed, e))?.is_some();
        if !anchored { return Err(XEmbedError::new(XEmbedErrorKind::NotAnchored)); }
        if !w.get_realized() { w.realize().map_err(|e| XEmbedError::source(XEmbedErrorKind::Native, e))?; }
        Ok(())
    }

    pub fn get_id(&self) -> Result<u32, XEmbedError> {
        self.anchored_realize()?;
        self.native_state().map(|n| n.host.id())
    }
    pub fn add_id(&self, window: u32) -> Result<(), XEmbedError> {
        self.anchored_realize()?;
        self.add_window(window, true)
    }
    pub fn get_plug_window(&self) -> Option<XEmbedPlugWindow> { self.0.plug.borrow().clone() }
    pub fn connect_plug_removed(&self, after: bool, cb: impl Fn(&Socket) -> bool + 'static) -> HandlerId {
        if after { self.0.removed_after.connect(cb) } else { self.0.removed.connect(cb) }
    }
    pub fn disconnect_plug_removed(&self, handler: HandlerId) -> bool {
        self.0.removed.disconnect(handler) || self.0.removed_after.disconnect(handler)
    }
    pub fn take_failure(&self) -> Option<XEmbedError> { self.0.failure.borrow_mut().take() }

    fn native_state(&self) -> Result<Rc<SocketNative>, XEmbedError> {
        self.0.native.borrow().clone().ok_or(XEmbedError::new(XEmbedErrorKind::Destroyed))
    }
    fn plug_peer(&self) -> Option<X11PeerWindow> { self.0.plug.borrow().as_ref().map(|p| p.peer) }
    fn record(&self, res: Result<(), XEmbedError>) {
        if let Err(e) = res { self.0.failure.replace(Some(e)); }
    }

    fn realize_native(&self, window: &crate::gdk_window::GdkWindow) -> Result<(), ToolkitError> {
        use crate::container::wait_window;
        let current = wait_window(window, window.get_native_events())?;
        let events = X11EventMask::from_bits(
            current.bits() | X11EventMask::SUBSTRUCTURE.bits() | X11EventMask::SUBSTRUCTURE_REDIRECT.bits(),
        ).map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::Native, format!("gdk window: native: {:?}", e)))?;
        wait_window(window, window.set_native_events(events))?;
        let missing = || ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window");
        let stale = |_| ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation");
        let display = window.native_display().native_desktop().ok_or_else(missing)?;
        let environment = self.widget().containing_window()?.ok_or_else(missing)?.environment();
        let info_atom = intern_now(&display, XEMBED_INFO_ATOM_NAME).map_err(stale)?;
        let message_atom = intern_now(&display, XEMBED_MESSAGE_ATOM_NAME).map_err(stale)?;
        let hints_atom = intern_now(&display, WM_NORMAL_HINTS_ATOM_NAME).map_err(stale)?;
        let size_hints_atom = intern_now(&display, WM_SIZE_HINTS_ATOM_NAME).map_err(stale)?;
        let host = peer_now(&display, window.native_window().id()).map_err(stale)?;
        let weak = self.downgrade();
        let filter = display.add_native_filter(move |ev| { if let Some(s) = weak.upgrade() { s.filter_event(ev); } });
        environment.xembed().register_socket(display.identity(), host.id(), self);
        self.0.native.replace(Some(Rc::new(SocketNative {
            display, environment, host, scale: window.get_scale_factor(),
            info_atom, message_atom, hints_atom, size_hints_atom, filter,
        })));
        wait_window(window, window.synchronize())?;
        Ok(())
    }

    fn unrealize_native(&self) {
        if self.0.plug.borrow().is_some() { self.end_embedding(); }
        self.0.native.take();
    }

    fn add_window(&self, id: u32, need_reparent: bool) -> Result<(), XEmbedError> {
        let native = self.native_state()?;
        if self.0.plug.borrow().is_some() || self.plug_widget().is_some() {
            return Err(XEmbedError::new(XEmbedErrorKind::Busy));
        }
        let display = &native.display;
        let identity = display.identity();
        let local_plug = native.environment.xembed().plug(&identity, id).is_some();
        if !local_plug && local_window_has_owner(display, id) {
            return Err(XEmbedError::new(XEmbedErrorKind::WrongNativeWindow));
        }
        let peer = peer_now(display, id)?;
        let map_state = peer_map_state(display, peer)?;
        if !local_plug {
            let events = X11EventMask::from_bits(X11EventMask::STRUCTURE.bits() | X11EventMask::PROPERTY_CHANGED.bits())
                .map_err(XEmbedError::native)?;
            peer_core(display, peer, X11PeerCoreOperation::SelectEvents(events))?;
        }
        *self.0.plug.borrow_mut() = Some(XEmbedPlugWindow { display: identity, peer });
        if need_reparent {
            if map_state != X11WindowMapState::Unmapped { peer_core(display, peer, X11PeerCoreOperation::Unmap)?; }
            peer_core(display, peer, X11PeerCoreOperation::Reparent { parent: native.host, x: 0, y: 0 })?;
        }
        let mut size = self.0.size.get();
        size.have_size = false;
        match read_info(display, peer, native.info_atom)? {
            Some((v, f)) => { self.0.xembed_version.set(v.min(XEMBED_PROTOCOL_VERSION)); size.is_mapped = f & XEMBED_MAPPED != 0; }
            None => { self.0.xembed_version.set(XEMBED_VERSION_UNKNOWN); size.is_mapped = true; }
        }
        size.need_map = size.is_mapped;
        self.0.size.set(size);
        if !local_plug { peer_core(display, peer, X11PeerCoreOperation::SaveSetInsert)?; }
        self.send_plug(XEmbedMessage::new(XEMBED_EMBEDDED_NOTIFY, 0, native.host.id(), self.0.xembed_version.get()));
        self.update_active();
        self.update_focus_in();
        self.widget().queue_resize().map_err(|e| XEmbedError::source(XEmbedErrorKind::Context, e))?;
        Ok(())
    }

    fn plug_widget(&self) -> Option<Plug> {
        let plug = self.0.plug_widget.borrow().clone()?;
        let w = plug.widget();
        let parented = w.container_parent().is_some_and(|p| p.shares_state_with(&self.widget()));
        (parented && !w.is_destroyed()).then_some(plug)
    }

    fn end_embedding(&self) {
        self.0.plug.replace(None);
        let mut s = self.0.size.get();
        s.resize_count = 0;
        self.0.size.set(s);
        self.0.accel_group.disconnect_all();
    }

    fn plug_removed(&self) {
        self.end_embedding();
        if self.0.removed.emit_handled(self).is_none() && self.0.removed_after.emit_handled(self).is_none() {
            self.widget().destroy();
        }
    }

    fn filter_event(&self, event: &X11Event) {
        let Ok(native) = self.native_state() else { return; };
        let host = native.host.id();
        let plug = self.plug_peer().map(X11PeerWindow::id);
        if plug.is_none() && self.plug_widget().is_some() { return; }
        if let Some(msg) = XEmbedMessage::decode(event, host, native.message_atom) {
            let _scope = native.environment.xembed().push(msg);
            self.handle_message(msg);
            return;
        }
        match &event.kind {
            X11EventKind::Opaque { event_type, bytes } if raw_word(bytes, REQUEST_PARENT_OFFSET) == host => {
                let win = raw_word(bytes, REQUEST_WINDOW_OFFSET);
                if matches!(*event_type, EVENT_CREATE_NOTIFY | EVENT_MAP_REQUEST | EVENT_CONFIGURE_REQUEST) && plug.is_none() {
                    self.record(self.add_window(win, false));
                }
                if self.plug_peer().is_some() {
                    match *event_type {
                        EVENT_MAP_REQUEST => self.handle_map_request(),
                        EVENT_CONFIGURE_REQUEST => self.configure_request(raw_half(bytes, CONFIGURE_REQUEST_MASK_OFFSET)),
                        _ => {}
                    }
                }
            }
            X11EventKind::Destroy { window, .. } if !event.synthetic && plug == Some(*window) => self.plug_removed(),
            X11EventKind::Focus { window, focused: true, mode, .. }
                if *window == host && *mode == EMBEDDED_APP_WANTS_FOCUS => self.claim_focus(true),
            X11EventKind::PropertyChanged { window, atom, .. } if plug == Some(*window) => {
                if *atom == native.hints_atom.id() {
                    let mut s = self.0.size.get();
                    s.have_size = false;
                    self.0.size.set(s);
                    let _ = self.widget().queue_resize();
                } else if *atom == native.info_atom.id() {
                    self.info_changed();
                }
            }
            X11EventKind::Reparent { window, parent, .. } if !event.synthetic => {
                if plug.is_none() && *parent == host { self.record(self.add_window(*window, false)); }
                else if plug == Some(*window) && *parent != host { self.plug_removed(); }
            }
            X11EventKind::Unmap { window, .. } if !event.synthetic && plug == Some(*window) => self.unmap_notify(),
            _ => {}
        }
    }

    fn configure_request(&self, mask: u16) {
        if mask & CONFIGURE_SIZE_MASK != 0 {
            let mut s = self.0.size.get();
            s.resize_count += 1;
            self.0.size.set(s);
            let _ = self.widget().queue_resize();
        } else if mask & CONFIGURE_POSITION_MASK != 0 {
            let alloc = self.widget().allocation();
            self.send_configure(alloc.width, alloc.height);
        }
    }

    fn handle_message(&self, msg: XEmbedMessage) {
        let key = AcceleratorKey { keyval: msg.data1, modifiers: msg.data2 };
        match msg.message {
            XEMBED_GTK_GRAB_KEY => self.add_grabbed_key(key),
            XEMBED_GTK_UNGRAB_KEY => { self.0.accel_group.disconnect_key(key); }
            XEMBED_REQUEST_FOCUS => self.claim_focus(true),
            XEMBED_FOCUS_NEXT => self.advance_toplevel_focus(WidgetFocusDirection::TabForward),
            XEMBED_FOCUS_PREV => self.advance_toplevel_focus(WidgetFocusDirection::TabBackward),
            _ => {}
        }
    }

    fn add_grabbed_key(&self, key: AcceleratorKey) {
        let weak = self.downgrade();
        let closure = AcceleratorClosure::new(move |_| weak.upgrade().is_some_and(|s| s.forward_current_key()));
        let _ = self.0.accel_group.connect(key, AcceleratorFlags::LOCKED, &closure);
    }

    fn forward_current_key(&self) -> bool {
        let ev = self.native_state().ok().and_then(|n| n.environment.native_services()?.events.get_current_event());
        matches!(ev, Some(ref e) if e.get_event_type() == GdkEventType::KeyPress) && self.send_key(&ev.unwrap())
    }

    fn send_key(&self, event: &GdkEvent) -> bool {
        let GdkEventPayload::Key { time, state, hardware_keycode, .. } = event.payload() else { return false; };
        let (Ok(native), Some(plug), Ok(keycode)) = (self.native_state(), self.plug_peer(), u8::try_from(*hardware_keycode)) else {
            return false;
        };
        let op = X11PeerCoreOperation::SendKey {
            press: event.get_event_type() == GdkEventType::KeyPress, keycode, state: *state as u16, time: *time,
        };
        self.record(peer_core(&native.display, plug, op));
        true
    }

    fn key_event(&self, event: &WidgetEvent) -> bool {
        self.widget().has_focus() && self.plug_peer().is_some() && self.send_key(&event.event)
    }

    fn focus(&self, direction: WidgetFocusDirection) -> bool {
        if self.widget().is_focus() { return false; }
        self.send_focus_message(XEMBED_FOCUS_IN, if backward(direction) { XEMBED_FOCUS_LAST } else { XEMBED_FOCUS_FIRST });
        self.claim_focus(false);
        true
    }

    fn claim_focus(&self, send_event: bool) {
        if !send_event { self.0.focus_in.set(true); }
        let w = self.widget();
        let _ = w.set_can_focus(true);
        let _ = w.grab_focus();
        let _ = w.set_can_focus(false);
    }

    fn advance_toplevel_focus(&self, direction: WidgetFocusDirection) {
        let Some(toplevel) = self.toplevel() else { return; };
        let env = toplevel.environment();
        if env.xembed().is_plug_window(&toplevel) {
            let _ = toplevel.widget().child_focus(direction);
            return;
        }
        let child = toplevel.child().map(|c| c.widget_state());
        if toplevel.get_focus().is_some() {
            if child.as_ref().is_some_and(|c| c.child_focus(direction).unwrap_or(false)) { return; }
            if env.xembed().focus_wrapped() { return; }
            env.xembed().set_focus_wrapped();
        }
        if toplevel.get_focus().is_some() { let _ = toplevel.set_focus(None); }
        if let Some(c) = &child { let _ = c.child_focus(direction); }
    }

    fn toplevel(&self) -> Option<Window> { self.widget().containing_window().ok().flatten() }

    fn update_toplevel(&self) {
        let toplevel = self.toplevel();
        let current = self.0.toplevel.borrow().as_ref().and_then(|t| t.window.upgrade());
        let same = match (&toplevel, &current) {
            (Some(a), Some(b)) => a.widget().shares_state_with(&b.widget()),
            (None, None) => true,
            _ => false,
        };
        if same { return; }
        self.0.release_toplevel();
        if let Some(w) = &toplevel {
            let _ = w.add_accel_group(&self.0.accel_group);
            let weak = self.downgrade();
            let handler = w.connect_property_notify(move |n| {
                let Some(s) = weak.upgrade() else { return; };
                match n.name {
                    "has-toplevel-focus" => s.update_focus_in(),
                    "is-active" => s.update_active(),
                    _ => {}
                }
            });
            self.0.toplevel.replace(Some(SocketToplevel { window: w.downgrade(), handler }));
        }
        self.update_focus_in();
        self.update_active();
    }

    fn update_focus_in(&self) {
        let focus_in = self.plug_peer().is_some()
            && self.toplevel().is_some_and(|t| t.has_toplevel_focus())
            && self.widget().is_focus();
        if self.0.focus_in.replace(focus_in) == focus_in { return; }
        if focus_in { self.send_focus_message(XEMBED_FOCUS_IN, XEMBED_FOCUS_CURRENT); }
        else { self.send_plug(XEmbedMessage::new(XEMBED_FOCUS_OUT, 0, 0, 0)); }
    }

    fn update_active(&self) {
        let active = self.plug_peer().is_some() && self.toplevel().is_some_and(|t| t.is_active());
        if self.0.active.replace(active) == active { return; }
        let msg = if active { XEMBED_WINDOW_ACTIVATE } else { XEMBED_WINDOW_DEACTIVATE };
        self.send_plug(XEmbedMessage::new(msg, 0, 0, 0));
    }

    fn send_focus_message(&self, message: u32, detail: u32) {
        if let Ok(n) = self.native_state() {
            let flags = n.environment.xembed().focus_flags();
            self.send_plug(XEmbedMessage::new(message, detail, flags, 0));
        }
    }

    fn send_plug(&self, msg: XEmbedMessage) {
        let (Ok(n), Some(plug)) = (self.native_state(), self.plug_peer()) else { return; };
        self.record(send_message(&n.display, n.message_atom, plug, event_time(&n.environment), msg));
    }

    fn handle_map_request(&self) {
        let mut s = self.0.size.get();
        if s.is_mapped { return; }
        s.is_mapped = true;
        s.need_map = true;
        self.0.size.set(s);
        let _ = self.widget().queue_resize();
    }

    fn unmap_notify(&self) {
        let mut s = self.0.size.get();
        if !s.is_mapped { return; }
        s.is_mapped = false;
        self.0.size.set(s);
        let _ = self.widget().queue_resize();
    }

    fn info_changed(&self) {
        let (Ok(n), Some(plug)) = (self.native_state(), self.plug_peer()) else { return; };
        let flags = match read_info(&n.display, plug, n.info_atom) {
            Ok(Some((_, f))) => f,
            Ok(None) => return,
            Err(e) => { self.0.failure.replace(Some(e)); return; }
        };
        let is_mapped = flags & XEMBED_MAPPED != 0;
        if self.0.size.get().is_mapped == is_mapped { return; }
        if is_mapped { self.handle_map_request(); }
        else {
            self.record(peer_core(&n.display, plug, X11PeerCoreOperation::Unmap));
            self.unmap_notify();
        }
    }

    fn size_request(&self) {
        let mut size = self.0.size.get();
        size.request_width = MIN_PLUG_REQUEST;
        size.request_height = MIN_PLUG_REQUEST;
        if let (Ok(n), Some(plug)) = (self.native_state(), self.plug_peer()) {
            if let Ok(Some(w)) = read_words(&n.display, plug, n.hints_atom, n.size_hints_atom, WM_SIZE_HINTS_WORDS) {
                let pair = match w.first().copied().unwrap_or(0) {
                    f if f & WM_SIZE_HINTS_MIN_SIZE != 0 => Some((WM_SIZE_HINTS_MIN_WIDTH, WM_SIZE_HINTS_MIN_HEIGHT)),
                    f if f & WM_SIZE_HINTS_BASE_SIZE != 0 => Some((WM_SIZE_HINTS_BASE_WIDTH, WM_SIZE_HINTS_BASE_HEIGHT)),
                    _ => None,
                };
                if let Some((wi, hi)) = pair {
                    let logical = |i: usize| {
                        let v = i64::from(w.get(i).copied().unwrap_or(0)) * i64::from(n.scale.denominator())
                            / i64::from(n.scale.numerator());
                        i32::try_from(v).unwrap_or(i32::MAX).max(MIN_PLUG_REQUEST)
                    };
                    size.request_width = logical(wi);
                    size.request_height = logical(hi);
                }
            }
        }
        size.have_size = true;
        self.0.size.set(size);
    }

    fn request(&self, horizontal: bool) -> WidgetAxisSize {
        if let Some(p) = self.plug_widget() {
            let r = if horizontal { p.widget().get_preferred_width() } else { p.widget().get_preferred_height() };
            return r.unwrap_or_else(|_| minimum_request());
        }
        let s = self.0.size.get();
        if s.is_mapped && !s.have_size && self.plug_peer().is_some() { self.size_request(); }
        let s = self.0.size.get();
        let v = if !s.is_mapped || !s.have_size { MIN_PLUG_REQUEST }
            else if horizontal { s.request_width.max(MIN_PLUG_REQUEST) }
            else { s.request_height.max(MIN_PLUG_REQUEST) };
        WidgetAxisSize { minimum: v, natural: v }
    }

    fn physical_extent(native: &SocketNative, logical: i32) -> u16 {
        native.scale.snap_edge(i64::from(logical)).ok().and_then(|v| u16::try_from(v).ok()).unwrap_or(u16::MAX).max(1)
    }

    fn allocate_plug(&self, allocation: GdkRectangle) {
        if let Some(p) = self.plug_widget() {
            let child = GdkRectangle { x: 0, y: 0, width: allocation.width, height: allocation.height };
            if let Err(e) = p.widget().size_allocate(child) {
                self.record(Err(XEmbedError::source(XEmbedErrorKind::Context, e)));
            }
            return;
        }
        if !self.widget().get_realized() { return; }
        let (Ok(n), Some(plug)) = (self.native_state(), self.plug_peer()) else { return; };
        let geom = X11WindowGeometry {
            x: 0, y: 0, width: Self::physical_extent(&n, allocation.width), height: Self::physical_extent(&n, allocation.height),
        };
        self.record(peer_core(&n.display, plug, X11PeerCoreOperation::Configure(geom)));
        let mut s = self.0.size.get();
        s.resize_count = s.resize_count.saturating_sub(1);
        let configure = s.resize_count == 0;
        let map = std::mem::replace(&mut s.need_map, false);
        self.0.size.set(s);
        if configure { self.send_configure(allocation.width, allocation.height); }
        if map { self.record(peer_core(&n.display, plug, X11PeerCoreOperation::Map)); }
    }

    fn send_configure(&self, width: i32, height: i32) {
        let (Ok(n), Some(plug)) = (self.native_state(), self.plug_peer()) else { return; };
        let op = X11PeerCoreOperation::SendConfigure {
            width: Self::physical_extent(&n, width), height: Self::physical_extent(&n, height),
        };
        self.record(peer_core(&n.display, plug, op));
    }
}
