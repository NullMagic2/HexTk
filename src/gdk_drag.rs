//! Module: hex_toolkit.gdk_drag
//! Purpose: Own XDND source/destination negotiation, managed core drag grabs, and drop selection.

use crate::clipboard::AsyncPipeStream;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use crate::gdk_device::GdkDevice;
use crate::gdk_values::GdkAtom;
use crate::gdk_window::GdkWindow;
use crate::signal::{HandlerId, Signal};
use crate::x11::{
    X11Atom, X11AtomName, X11DesktopOperation, X11DesktopResult, X11Event, X11EventKind,
    X11NativeDesktopOperation, X11NativeDesktopResult, X11PeerWindow, X11PropertyData, X11Request,
};
use crate::x11_worker::{X11Operation, X11OperationResult, X11Worker};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

const DRAG_RETURN_DURATION_US: i64 = 500_000;
const DRAG_RETURN_INTERVAL_MS: u64 = 17;
const DRAG_ICON_EXTENT: u16 = 100;
const MANAGED_CURSOR_ACTIONS: usize = 6;
const XDND_VERSION: u32 = 5;
const XDND_MIN_VERSION: u32 = 3;
const XDND_VERSION_SHIFT: u32 = 24;
const XDND_MORE_TARGETS: u32 = 1;
const XDND_INLINE_TARGETS: usize = 3;
const XDND_MESSAGE_WORDS: usize = 5;
const XDND_MESSAGE_FORMAT: u8 = 32;
const XDND_COORDINATE_SHIFT: u32 = 16;
const XDND_ACCEPT: u32 = 1;
const XDND_WANTS_POSITION: u32 = 2;
const XDND_TYPE_LIST_WORDS: u32 = 1 << 16;
const PREDEFINED_ATOM: u32 = 4;
const ROOT_DROP_TARGETS: [&str; 2] = ["application/x-rootwindow-drop", "application/x-rootwin-drop"];
pub(crate) const GDK_DRAG_SELECTION_NAME: &str = "XdndSelection";
const DRAG_ATOMS: [&str; 20] = [
    "XdndAware", "XdndProxy", "XdndEnter", "XdndPosition", "XdndStatus", "XdndLeave", "XdndDrop",
    "XdndFinished", GDK_DRAG_SELECTION_NAME, "XdndTypeList", "XdndActionCopy", "XdndActionMove",
    "XdndActionLink", "XdndActionAsk", "XdndActionPrivate", "XdndActionList", "TARGETS",
    "TIMESTAMP", "DELETE", "NULL",
];

fn werr(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk drag: window: {e:?}")) }
fn nerr(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk drag: native: {e:?}")) }
fn serr(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("gdk drag: selection: {e:?}")) }
fn invalid_state() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: invalid state") }
fn wrong_reply() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: wrong reply") }
fn invalid_offer() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: invalid offer") }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkDragProtocol { None, Xdnd, RootWindow, Wayland, Ole }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdkDragProtocolInfo {
    pub protocol: GdkDragProtocol,
    pub target: Option<X11PeerWindow>,
    pub version: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum GdkDragAction { Copy = 1 << 1, Move = 1 << 2, Link = 1 << 3, Private = 1 << 4, Ask = 1 << 5 }

impl GdkDragAction {
    const ALL: [Self; 5] = [Self::Copy, Self::Move, Self::Link, Self::Private, Self::Ask];
    fn atom_name(self) -> &'static str {
        match self {
            Self::Copy => "XdndActionCopy", Self::Move => "XdndActionMove",
            Self::Link => "XdndActionLink", Self::Private => "XdndActionPrivate",
            Self::Ask => "XdndActionAsk",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GdkDragActions(u32);
impl GdkDragActions {
    pub fn new(actions: impl IntoIterator<Item = GdkDragAction>) -> Self {
        Self(actions.into_iter().fold(0, |bits, a| bits | a as u32))
    }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn contains(self, action: GdkDragAction) -> bool { self.0 & action as u32 != 0 }
}

const WL_DND_COPY_BIT: u32 = 1;
const WL_DND_MOVE_BIT: u32 = 2;
const WL_DND_ASK_BIT: u32 = 4;

pub fn gdk_actions_to_wayland(actions: GdkDragActions) -> u32 {
    let mut bits = 0u32;
    if actions.contains(GdkDragAction::Copy) { bits |= WL_DND_COPY_BIT; }
    if actions.contains(GdkDragAction::Move) { bits |= WL_DND_MOVE_BIT; }
    if actions.contains(GdkDragAction::Ask) { bits |= WL_DND_ASK_BIT; }
    bits
}

pub fn wayland_actions_to_gdk(bits: u32) -> GdkDragActions {
    let mut out = Vec::new();
    if bits & WL_DND_COPY_BIT != 0 { out.push(GdkDragAction::Copy); }
    if bits & WL_DND_MOVE_BIT != 0 { out.push(GdkDragAction::Move); }
    if bits & WL_DND_ASK_BIT != 0 { out.push(GdkDragAction::Ask); }
    GdkDragActions::new(out)
}

pub fn wayland_action_to_gdk(bit: u32) -> Option<GdkDragAction> {
    match bit {
        WL_DND_COPY_BIT => Some(GdkDragAction::Copy),
        WL_DND_MOVE_BIT => Some(GdkDragAction::Move),
        WL_DND_ASK_BIT => Some(GdkDragAction::Ask),
        _ => None,
    }
}

#[derive(Clone)]
pub struct GdkDragOffer { pub target: GdkAtom, pub property_type: GdkAtom, pub data: X11PropertyData }

impl GdkDragOffer {
    pub fn from_bytes(mime: &str, bytes: impl Into<Vec<u8>>) -> Result<Self, ToolkitError> {
        let mut atoms = crate::gdk_values::GdkAtomTable::new();
        let target = atoms.intern(mime, false).map_err(|_| invalid_offer())?;
        let property_type = target.clone();
        let data = X11PropertyData::from_bytes(bytes.into()).map_err(nerr)?;
        Ok(Self { target, property_type, data })
    }

    pub fn from_bytes_typed(
        mime: &str,
        property_type: &str,
        bytes: impl Into<Vec<u8>>,
    ) -> Result<Self, ToolkitError> {
        let mut atoms = crate::gdk_values::GdkAtomTable::new();
        let target = atoms.intern(mime, false).map_err(|_| invalid_offer())?;
        let property_type = atoms.intern(property_type, false).map_err(|_| invalid_offer())?;
        let data = X11PropertyData::from_bytes(bytes.into()).map_err(nerr)?;
        Ok(Self { target, property_type, data })
    }

    pub fn from_text(mime: &str, text: &str) -> Result<Self, ToolkitError> {
        Self::from_bytes(mime, text.as_bytes().to_vec())
    }

    pub fn from_uri_list(uris: &[&str]) -> Result<Self, ToolkitError> {
        let mut payload = String::new();
        for uri in uris {
            payload.push_str(uri);
            payload.push_str("\r\n");
        }
        Self::from_bytes("text/uri-list", payload.into_bytes())
    }

    pub fn mime(&self) -> &str { self.target.as_str() }
    pub fn bytes(&self) -> &[u8] { self.data.encoded() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkDragCancelReason { User, NoTarget, SelectionLost, Rejected, Error }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkDragPhase { Dragging, DropSent, Finished, Cancelled }

#[derive(Clone)]
pub struct GdkDragPayload { pub property_type: GdkAtom, pub data: X11PropertyData }

#[derive(Clone)]
pub enum GdkDragSelectionRequest { Data { target: GdkAtom, time: u32 }, Delete { time: u32 } }

pub(crate) type GdkDragSelectionProvider = dyn Fn(&GdkDragContext, &GdkDragSelectionRequest) -> Result<Option<GdkDragPayload>, ToolkitError>;

enum DragSourceOffer { Ready(GdkDragOffer), Deferred(GdkAtom) }
impl DragSourceOffer {
    fn target(&self) -> &GdkAtom { match self { Self::Ready(o) => &o.target, Self::Deferred(t) => t } }
}

struct NativeOffer { target: X11Atom, property_type: Option<X11Atom>, value: DragSourceOffer }

crate::impl_rc_handle!(GdkDragContext => DragInner);
pub(crate) type WeakGdkDragContext = crate::handle::WeakHandle<GdkDragContext>;
impl WeakGdkDragContext {
    pub fn same_context(&self, context: &GdkDragContext) -> bool { self.ptr_eq(&context.downgrade()) }
}

#[derive(Clone)]
struct DragEventBinding {
    runtime: crate::context::WeakEventRuntime,
    native: crate::gdk_desktop::WeakGdkNativeDisplay,
    widget: crate::widget::WeakWidgetState,
    window: crate::gdk_event::GdkEventWindow,
    root: X11PeerWindow,
    screen: crate::gdk_desktop::GdkScreen,
}

struct DragState {
    device: GdkDevice,
    destination: Option<X11PeerWindow>,
    protocol: GdkDragProtocol,
    proxy: Option<X11PeerWindow>,
    version: u32,
    selected: Option<GdkDragAction>,
    suggested: Option<GdkDragAction>,
    phase: GdkDragPhase,
    awaiting_status: bool,
    find_client: Option<X11PeerWindow>,
    last_position: Option<(i32, i32, u32)>,
    last_sent: Option<(i32, i32, u32, Option<GdkDragAction>)>,
    hotspot: (i16, i16),
    succeeded: Option<bool>,
    start_position: Option<(i32, i32)>,
}

struct DragWidgetSource {
    token: crate::identity::OwnerId,
    display: crate::gdk_desktop::GdkDisplay,
    visible: Rc<Cell<bool>>,
    body: crate::widget_object::OwnedWidget,
    prepare_failure: Option<Box<dyn FnOnce(&GdkDragContext, GdkDragCancelReason)>>,
    finish: Option<Box<dyn FnOnce(&GdkDragContext)>>,
    result_claimed: bool,
    finish_ready: bool,
}
impl Drop for DragWidgetSource {
    fn drop(&mut self) {
        self.visible.set(false);
        self.display.unregister_local_drag_source(self.token);
    }
}

#[cfg(target_os = "linux")]
struct WaylandAsyncQueueState<T> {
    items: VecDeque<T>,
    waker: Option<std::task::Waker>,
    closed: bool,
}

#[cfg(target_os = "linux")]
struct WaylandAsyncQueue<T> {
    state: std::sync::Mutex<WaylandAsyncQueueState<T>>,
}

#[cfg(target_os = "linux")]
impl<T> WaylandAsyncQueue<T> {
    fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            state: std::sync::Mutex::new(WaylandAsyncQueueState {
                items: VecDeque::new(),
                waker: None,
                closed: false,
            }),
        })
    }

    fn push(&self, item: T) {
        let waker = if let Ok(mut s) = self.state.lock() {
            if s.closed {
                return;
            }
            s.items.push_back(item);
            s.waker.take()
        } else {
            None
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn close(&self) {
        let waker = if let Ok(mut s) = self.state.lock() {
            s.closed = true;
            s.waker.take()
        } else {
            None
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn next(self: &std::sync::Arc<Self>) -> NextWaylandQueueItem<T> {
        NextWaylandQueueItem {
            queue: std::sync::Arc::clone(self),
        }
    }
}

#[cfg(target_os = "linux")]
struct NextWaylandQueueItem<T> {
    queue: std::sync::Arc<WaylandAsyncQueue<T>>,
}

#[cfg(target_os = "linux")]
impl<T> std::future::Future for NextWaylandQueueItem<T> {
    type Output = Option<T>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let Ok(mut s) = self.queue.state.lock() else {
            return std::task::Poll::Ready(None);
        };
        if let Some(item) = s.items.pop_front() {
            return std::task::Poll::Ready(Some(item));
        }
        if s.closed {
            return std::task::Poll::Ready(None);
        }
        s.waker = Some(cx.waker().clone());
        std::task::Poll::Pending
    }
}

#[cfg(target_os = "linux")]
struct WaylandManagedSource {
    worker: X11Worker,
    listener_id: Cell<Option<u64>>,
    events: std::sync::Arc<WaylandAsyncQueue<crate::wayland::WaylandDndEvent>>,
}

#[cfg(target_os = "linux")]
impl WaylandManagedSource {
    fn retire(&self) {
        if let (Some(id), Some(dnd)) = (self.listener_id.take(), self.worker.wayland_dnd()) {
            dnd.remove_event_listener(id);
        }
        self.events.close();
    }
}

#[cfg(target_os = "linux")]
impl Drop for WaylandManagedSource {
    fn drop(&mut self) {
        self.retire();
    }
}

#[doc(hidden)]
pub struct DragInner {
    source: GdkWindow,
    source_peer: X11PeerWindow,
    worker: X11Worker,
    offers: Vec<NativeOffer>,
    provider: Option<Rc<GdkDragSelectionProvider>>,
    actions: Cell<GdkDragActions>,
    advertised_actions: Cell<Option<GdkDragActions>>,
    advertised_targets: Cell<bool>,
    event_binding: RefCell<Option<DragEventBinding>>,
    widget_source: RefCell<Option<DragWidgetSource>>,
    widget_source_bound: Cell<bool>,
    widget_icon: crate::widget::WidgetDragIconState,
    managed: RefCell<Option<Rc<DragManagedSession>>>,
    #[cfg(target_os = "linux")]
    wayland_managed: RefCell<Option<Rc<WaylandManagedSource>>>,
    #[cfg(target_os = "linux")]
    wayland_send_queue: RefCell<Option<std::sync::Arc<WaylandAsyncQueue<(String, AsyncPipeStream)>>>>,
    action_cursors: RefCell<[Option<crate::gdk_desktop::GdkCursor>; MANAGED_CURSOR_ACTIONS]>,
    drop_done_started: Cell<bool>,
    drop_done_settled: Cell<bool>,
    drop_failure_handled: Cell<bool>,
    drop_animation: RefCell<std::rc::Weak<DragDropAnimation>>,
    start_time: Cell<u32>,
    atoms: BTreeMap<&'static str, X11Atom>,
    atom_type: X11Atom,
    icon: Option<GdkWindow>,
    owned_icon: RefCell<Option<GdkWindow>>,
    state: RefCell<DragState>,
    action_changed: Signal<Option<GdkDragAction>>,
    cancel: Signal<GdkDragCancelReason>,
    finished: Signal<bool>,
}
impl Drop for DragInner {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            if let Some(m) = self.wayland_managed.get_mut().take() {
                m.retire();
            }
            if let Some(q) = self.wayland_send_queue.get_mut().take() {
                q.close();
            }
        }
        if let Some(icon) = self.owned_icon.get_mut().take() { let _ = icon.destroy_queued(); }
    }
}

#[derive(Clone)]
pub struct GdkDragContext(Rc<DragInner>);

impl GdkDragContext {
    pub fn downgrade(&self) -> WeakGdkDragContext { crate::handle::RcHandle::downgrade(self) }
    pub fn same_context(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn get_actions(&self) -> GdkDragActions { self.0.actions.get() }
    pub fn get_dest_window(&self) -> Option<X11PeerWindow> { self.0.state.borrow().destination }
    pub(crate) fn get_device(&self) -> GdkDevice { self.0.state.borrow().device.clone() }
    pub fn get_drag_window(&self) -> Option<GdkWindow> { self.0.icon.clone() }
    pub fn get_selected_action(&self) -> Option<GdkDragAction> { self.0.state.borrow().selected }
    pub fn get_source_window(&self) -> GdkWindow { self.0.source.clone() }
    pub fn get_suggested_action(&self) -> Option<GdkDragAction> { self.0.state.borrow().suggested }
    pub fn list_targets(&self) -> Vec<GdkAtom> { self.0.offers.iter().map(|o| o.value.target().clone()).collect() }
    pub fn phase(&self) -> GdkDragPhase { self.0.state.borrow().phase }

    #[cfg(target_os = "linux")]
    pub fn poll_wayland_events(&self) -> Vec<crate::wayland::WaylandDndEvent> {
        self.0
            .worker
            .wayland_dnd()
            .map_or_else(Vec::new, |dnd| dnd.poll_events())
    }

    #[cfg(target_os = "linux")]
    pub fn set_wayland_event_callback(
        &self,
        callback: Option<std::sync::Arc<dyn Fn(crate::wayland::WaylandDndEvent) + Send + Sync>>,
    ) {
        if let Some(dnd) = self.0.worker.wayland_dnd() {
            dnd.set_event_callback(callback);
        }
    }
    pub fn drop_succeeded(&self) -> Option<bool> { self.0.state.borrow().succeeded }
    pub fn get_selection(&self) -> X11Atom { self.0.atoms[GDK_DRAG_SELECTION_NAME] }
    pub(crate) fn widget_source(&self) -> Option<crate::widget::WidgetState> { self.0.widget_source.borrow().as_ref().map(|s| s.body.widget_state()) }
    pub(crate) fn widget_source_registered(&self) -> bool { self.0.widget_source_bound.get() }
    pub(crate) fn widget_icon(&self) -> &crate::widget::WidgetDragIconState { &self.0.widget_icon }
    pub(crate) fn presentation_scale(&self) -> crate::scaling::ScaleFactor {
        self.0.state.borrow().last_position.map_or_else(|| self.0.source.get_scale_factor(), |(x, y, _)| self.0.source.scale_at_root_point(x, y))
    }

    pub(crate) fn bind_widget_source(
        &self, body: crate::widget_object::OwnedWidget,
        prepare_failure: impl FnOnce(&GdkDragContext, GdkDragCancelReason) + 'static,
        finish: impl FnOnce(&GdkDragContext) + 'static,
    ) -> Result<(), ToolkitError> {
        if self.0.widget_source_bound.get() || self.phase() != GdkDragPhase::Dragging || body.widget_state().is_destroyed() {
            return Err(invalid_state());
        }
        let token = crate::identity::OwnerId::new();
        let display = self.0.source.get_display();
        let visible = Rc::new(Cell::new(false));
        display.register_local_drag_source(token, &self.0.source, &body, visible.clone(), self.downgrade())?;
        let retired = self.0.widget_source.replace(Some(DragWidgetSource {
            token, display, visible: visible.clone(), body,
            prepare_failure: Some(Box::new(prepare_failure)), finish: Some(Box::new(finish)),
            result_claimed: false, finish_ready: false,
        }));
        self.0.widget_source_bound.set(true);
        visible.set(true);
        drop(retired);
        Ok(())
    }

    fn finish_widget_source_if_terminal(&self) {
        if !matches!(self.phase(), GdkDragPhase::Finished | GdkDragPhase::Cancelled) || !self.0.drop_done_settled.get() {
            return;
        }
        let finish = self.0.widget_source.borrow_mut().as_mut().filter(|s| s.finish_ready).and_then(|s| s.finish.take());
        let Some(finish) = finish else { return };
        finish(self);
        drop(self.0.widget_source.borrow_mut().take());
    }

    pub(crate) fn prepare_widget_source_finish(&self, reason: Option<GdkDragCancelReason>) {
        let prepare = {
            let mut source = self.0.widget_source.borrow_mut();
            let Some(s) = source.as_mut().filter(|s| !s.result_claimed) else { return };
            s.result_claimed = true;
            s.prepare_failure.take()
        };
        if let (Some(r), Some(f)) = (reason, prepare) { f(self, r); }
        if let Some(s) = self.0.widget_source.borrow_mut().as_mut() { s.finish_ready = true; }
        self.finish_widget_source_if_terminal();
    }

    pub async fn begin(
        source: &GdkWindow, device: &GdkDevice, offers: Vec<GdkDragOffer>,
        actions: GdkDragActions, icon: Option<&GdkWindow>, time: u32,
    ) -> Result<Self, ToolkitError> {
        Self::begin_owned(source, device, offers.into_iter().map(DragSourceOffer::Ready).collect(), None, actions, icon, time).await
    }

    pub(crate) async fn begin_deferred(
        source: &GdkWindow, device: &GdkDevice, targets: Vec<GdkAtom>,
        provider: Rc<GdkDragSelectionProvider>, actions: GdkDragActions, icon: Option<&GdkWindow>, time: u32,
    ) -> Result<Self, ToolkitError> {
        Self::begin_owned(source, device, targets.into_iter().map(DragSourceOffer::Deferred).collect(), Some(provider), actions, icon, time).await
    }

    fn build(
        source: GdkWindow, device: GdkDevice, source_peer: X11PeerWindow, worker: X11Worker,
        offers: Vec<NativeOffer>, provider: Option<Rc<GdkDragSelectionProvider>>, actions: GdkDragActions,
        advertised: bool, start_time: u32, atoms: BTreeMap<&'static str, X11Atom>, atom_type: X11Atom,
        icon: Option<GdkWindow>, owned_icon: Option<GdkWindow>, last_position: Option<(i32, i32, u32)>,
    ) -> Self {
        Self(Rc::new(DragInner {
            source, source_peer, worker, offers, provider,
            actions: Cell::new(actions),
            advertised_actions: Cell::new(advertised.then_some(actions)),
            advertised_targets: Cell::new(advertised),
            event_binding: RefCell::new(None), widget_source: RefCell::new(None),
            widget_source_bound: Cell::new(false), widget_icon: crate::widget::WidgetDragIconState::default(),
            managed: RefCell::new(None),
            #[cfg(target_os = "linux")]
            wayland_managed: RefCell::new(None),
            #[cfg(target_os = "linux")]
            wayland_send_queue: RefCell::new(None),
            action_cursors: RefCell::new(std::array::from_fn(|_| None)),
            drop_done_started: Cell::new(false), drop_done_settled: Cell::new(false),
            drop_failure_handled: Cell::new(false), drop_animation: RefCell::new(std::rc::Weak::new()),
            start_time: Cell::new(start_time), atoms, atom_type, icon,
            owned_icon: RefCell::new(owned_icon),
            state: RefCell::new(DragState {
                device, destination: None, protocol: GdkDragProtocol::None, proxy: None,
                version: XDND_VERSION, selected: None, suggested: None, phase: GdkDragPhase::Dragging,
                awaiting_status: false, find_client: None, last_position,
                start_position: last_position.map(|(x, y, _)| (x, y)),
                last_sent: None, hotspot: (0, 0), succeeded: None,
            }),
            action_changed: Signal::new(), cancel: Signal::new(), finished: Signal::new(),
        }))
    }

    async fn begin_owned(
        source: &GdkWindow, device: &GdkDevice, offers: Vec<DragSourceOffer>,
        provider: Option<Rc<GdkDragSelectionProvider>>, actions: GdkDragActions,
        icon: Option<&GdkWindow>, time: u32,
    ) -> Result<Self, ToolkitError> {
        if source.get_display() != device.get_display() || icon.is_some_and(|i| i.get_display() != source.get_display()) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: display mismatch"));
        }
        if offers.is_empty() || actions.bits() == 0 { return Err(invalid_offer()); }
        let worker = source.native_display().worker();
        let source_peer = source.get_geometry().await.map_err(werr)?.native.window;
        let atoms = intern_drag_atoms(&worker).await?;
        let mut native_offers: Vec<NativeOffer> = Vec::new();
        for offer in offers {
            if native_offers.iter().any(|c| c.value.target().as_str() == offer.target().as_str()) { return Err(invalid_offer()); }
            let target = intern(&worker, offer.target().as_str()).await?;
            let property_type = match &offer {
                DragSourceOffer::Ready(o) => Some(intern(&worker, o.property_type.as_str()).await?),
                DragSourceOffer::Deferred(_) => None,
            };
            native_offers.push(NativeOffer { target, property_type, value: offer });
        }
        let atom_type = intern(&worker, "ATOM").await?;
        let window = source.native_window();
        #[allow(unused_mut)]
        let mut is_wayland_drag = false;
        #[cfg(target_os = "linux")]
        let mut wayland_send_queue: Option<std::sync::Arc<WaylandAsyncQueue<(String, AsyncPipeStream)>>> = None;
        #[cfg(target_os = "linux")]
        if let Some(dnd) = worker.wayland_dnd() {
            let mimes: Vec<String> = native_offers
                .iter()
                .map(|o| o.value.target().as_str().to_owned())
                .collect();
            let ready_map: std::collections::HashMap<String, Vec<u8>> = native_offers
                .iter()
                .filter_map(|o| match &o.value {
                    DragSourceOffer::Ready(offer) => {
                        Some((offer.target.as_str().to_owned(), offer.data.encoded().to_vec()))
                    }
                    DragSourceOffer::Deferred(_) => None,
                })
                .collect();
            let stream_open = (!ready_map.is_empty()).then(|| {
                std::sync::Arc::new(move |mime: &str| {
                    let bytes = ready_map
                        .get(mime)
                        .cloned()
                        .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: wayland offer unavailable"))?;
                    Ok(Box::new(std::io::Cursor::new(bytes)) as Box<dyn std::io::Read + Send>)
                }) as crate::wayland::WaylandStreamOpen
            });
            let send_handler = provider.as_ref().map(|_| {
                let queue = WaylandAsyncQueue::new();
                let push_q = std::sync::Arc::clone(&queue);
                wayland_send_queue = Some(queue);
                std::sync::Arc::new(move |_gen: u64, mime: String, stream: AsyncPipeStream| {
                    push_q.push((mime, stream));
                }) as crate::wayland::WaylandSendHandler
            });
            let icon_id = icon.map(|i| i.native_window().id());
            dnd.start_drag(
                window.id(),
                icon_id,
                mimes,
                gdk_actions_to_wayland(actions),
                stream_open,
                send_handler,
            );
            let _ = execute(&worker, X11Operation::Synchronize).await;
            is_wayland_drag = true;
        }
        if !is_wayland_drag {
            change_atom_list(&worker, window, atoms["XdndTypeList"], atom_type, native_offers.iter().map(|o| o.target.id()).collect()).await?;
            let action_ids = GdkDragAction::ALL.into_iter().filter(|a| actions.contains(*a)).map(|a| atoms[a.atom_name()].id()).collect();
            change_atom_list(&worker, window, atoms["XdndActionList"], atom_type, action_ids).await?;
            let selection = atoms[GDK_DRAG_SELECTION_NAME];
            native(&worker, X11NativeDesktopOperation::SelectionOwnerSet { selection, window: Some(window), time }).await?;
            if !owns_selection(&worker, selection, source_peer).await? {
                return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "gdk drag: selection not owned"));
            }
        }
        let (icon, owned_icon) = match icon {
            Some(i) => (i.clone(), None),
            None => {
                let root = drag_peer(&worker, source.get_screen().await.map_err(werr)?.root).await?;
                let i = create_drag_icon(source, root).await?;
                (i.clone(), Some(i))
            }
        };
        let ctx = Self::build(
            source.clone(), device.clone(), source_peer, worker, native_offers, provider, actions,
            true, time, atoms, atom_type, Some(icon), owned_icon, None,
        );
        if is_wayland_drag {
            ctx.0.state.borrow_mut().protocol = GdkDragProtocol::Wayland;
            #[cfg(target_os = "linux")]
            if let Some(q) = wayland_send_queue {
                ctx.0.wayland_send_queue.replace(Some(q));
            }
        }
        Ok(ctx)
    }

    pub async fn begin_native_from_point(
        source: &GdkWindow, device: &GdkDevice, targets: Vec<GdkAtom>,
        provider: Option<Rc<GdkDragSelectionProvider>>, x_root: i32, y_root: i32,
    ) -> Result<Self, ToolkitError> {
        if source.get_display() != device.get_display() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: display mismatch"));
        }
        source.ensure_native().map_err(werr)?;
        let worker = source.native_display().worker();
        let geometry = source.get_geometry().await.map_err(werr)?;
        let root = drag_peer(&worker, source.get_screen().await.map_err(werr)?.root).await?;
        let atoms = intern_drag_atoms(&worker).await?;
        let atom_type = intern(&worker, "ATOM").await?;
        let mut offers = Vec::with_capacity(targets.len());
        for target in targets {
            offers.push(NativeOffer {
                target: intern(&worker, target.as_str()).await?, property_type: None, value: DragSourceOffer::Deferred(target),
            });
        }
        let icon = create_drag_icon(source, root).await?;
        Ok(Self::build(
            source.clone(), device.clone(), geometry.native.window, worker, offers, provider,
            GdkDragActions::new([]), false, 0, atoms, atom_type, Some(icon.clone()), Some(icon), Some((x_root, y_root, 0)),
        ))
    }

    pub async fn set_icon_surface(&self, surface: &crate::surface::CpuSurface, hotspot: (i16, i16)) -> Result<(), ToolkitError> {
        self.require_dragging()?;
        let icon = self.get_drag_window().ok_or_else(invalid_state)?;
        let dims = surface.dimensions();
        if u16::try_from(dims.width()).is_err() || u16::try_from(dims.height()).is_err() { return Err(invalid_offer()); }
        let scale = icon.get_scale_factor();
        icon.resize(scale.physical_to_logical(i64::from(dims.width())), scale.physical_to_logical(i64::from(dims.height()))).await.map_err(werr)?;
        let pattern = crate::gdk_window::GdkBackgroundPattern::surface(
            surface.clone(), crate::vector_transform::VectorTransform::IDENTITY, crate::gdk_window::GdkPatternExtend::None,
        ).map_err(werr)?;
        icon.set_background_pattern(Some(&pattern)).map_err(werr)?;
        self.require_dragging()?;
        self.0.state.borrow_mut().hotspot = hotspot;
        let moved = self.0.state.borrow().last_position.is_some();
        self.position_icon(moved).await
    }

    async fn position_icon(&self, show: bool) -> Result<(), ToolkitError> {
        let Some(icon) = &self.0.icon else { return Ok(()); };
        let (position, hotspot) = { let s = self.0.state.borrow(); (s.last_position, s.hotspot) };
        let Some((x, y, _)) = position else { return Ok(()); };
        let scale = icon.get_root_scale_factor();
        icon.move_window(scale.physical_to_logical(i64::from(x) - i64::from(hotspot.0)), scale.physical_to_logical(i64::from(y) - i64::from(hotspot.1))).await.map_err(werr)?;
        if show {
            if icon.get_background_pattern().is_some() { icon.show_unraised().await.map_err(werr)?; }
            icon.raise().await.map_err(werr)?;
        }
        let dims = icon.get_background_pattern().and_then(|p| p.surface_source().map(|(s, _, _)| s.dimensions()));
        if let Some(dims) = dims {
            let region = crate::gdk_window::GdkWindowRegion::new([dims.bounds()]);
            let frame = match icon.begin_draw_frame(&region).await {
                Err(ref e) if e.has_tag("gdk window: invalid drawing context") => return Ok(()),
                res => res.map_err(werr)?,
            };
            icon.end_draw_frame(frame).await.map_err(werr)?;
        }
        Ok(())
    }

    pub async fn bind_event_runtime(&self, native: &crate::gdk_desktop::GdkNativeDisplay, runtime: &crate::context::EventRuntime) -> Result<(), ToolkitError> {
        self.require_dragging()?;
        self.retire_managed();
        if native.identity() != self.0.source.get_display() || native.is_closed() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: display mismatch"));
        }
        let windows = crate::gdk_window::GdkWindowDisplay::from_native(native).map_err(werr)?;
        if windows.lookup_native_window(self.0.source_peer.id()).is_none_or(|w| !w.downgrade().shares_state_with(&self.0.source.downgrade())) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: display mismatch"));
        }
        let observed = self.0.source.get_screen().await.map_err(werr)?;
        let screen = (0..native.get_n_screens()).filter_map(|i| native.get_screen(i))
            .find(|s| s.get_root_window().id() == observed.root)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: display mismatch"))?;
        let device = self.get_device();
        if device.is_retired() || !device.core_pair_authority() { return Err(invalid_state()); }
        let window = crate::gdk_device::GdkDeviceWindow::new(&native.identity(), u64::from(self.0.source_peer.id()))
            .map_err(|e| werr(ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: device: {e:?}"))))?;
        let widget = runtime.event_coordinates().window_widget(&window)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        let window = crate::gdk_event::GdkEventWindow::new(window, screen.identity(), Some(device), Some(native.native_core_keyboard()), 0)
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: event: {e:?}")))?;
        let retired = self.0.event_binding.replace(Some(DragEventBinding {
            runtime: runtime.downgrade(), native: native.downgrade(), widget: widget.downgrade(),
            root: screen.get_root_window(), screen: screen.identity(), window,
        }));
        drop(retired);
        Ok(())
    }

    fn queue_source_status(&self, time: u32, synthetic: bool, x: i32, y: i32) -> Result<(), ToolkitError> {
        let Some(binding) = self.0.event_binding.borrow().clone() else { return Ok(()); };
        let runtime = binding.runtime.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        let device = self.get_device();
        if device.is_retired() || !device.core_pair_authority() { return Err(invalid_state()); }
        let mut event = crate::gdk_event::GdkEvent::new(crate::gdk_event::GdkEventType::DragStatus);
        event.set_window(Some(binding.window.clone())).and_then(|()| event.set_device(Some(device)))
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: event: {e:?}")))?;
        event.set_send_event(synthetic);
        event.set_payload(crate::gdk_event::GdkEventPayload::Drag {
            context: Some(Rc::new(self.clone())), time, root_x: x as i16, root_y: y as i16,
        }).map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: event: {e:?}")))?;
        let weak = self.downgrade();
        runtime.context().post(move || {
            let (Some(rt), Some(src)) = (binding.runtime.upgrade(), weak.upgrade()) else { return };
            if src.0.event_binding.borrow().is_some() && !src.0.source.is_destroyed() { let _ = rt.main_do_event(&event); }
        });
        Ok(())
    }

    pub async fn motion(&self, destination: Option<X11PeerWindow>, x: i16, y: i16, suggested: GdkDragAction, time: u32) -> Result<(), ToolkitError> {
        if !self.get_actions().contains(suggested) { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "gdk drag: invalid action")); }
        self.motion_with_actions(destination, None, i32::from(x), i32::from(y), Some(suggested), self.get_actions(), time).await.map(drop)
    }

    pub async fn motion_with_actions(
        &self, destination: Option<X11PeerWindow>, protocol: Option<GdkDragProtocol>,
        x: i32, y: i32, suggested: Option<GdkDragAction>, possible: GdkDragActions, time: u32,
    ) -> Result<bool, ToolkitError> {
        self.require_dragging()?;
        self.0.actions.set(possible);
        let (prev, prev_proto) = { let s = self.0.state.borrow(); (s.destination, s.protocol) };
        let changed = destination != prev;
        let resolved = match destination.filter(|_| changed) {
            Some(dest) => {
                let res = resolve_drag_protocol(&self.0.source.native_display(), dest).await?;
                if let Some(p) = protocol.filter(|p| *p != res.protocol) {
                    return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("gdk drag: unsupported protocol: {p:?}")));
                }
                if res.protocol == GdkDragProtocol::None {
                    return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("gdk drag: unsupported protocol: {:?}", res.protocol)));
                }
                Some(res)
            }
            None => {
                if let Some(p) = protocol.filter(|p| !changed && destination.is_some() && *p != prev_proto) {
                    return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("gdk drag: unsupported protocol: {p:?}")));
                }
                None
            }
        };
        let next_proto = resolved.map_or(prev_proto, |v| v.protocol);
        { let mut s = self.0.state.borrow_mut(); s.suggested = suggested; s.last_position = Some((x, y, time)); }
        if destination.is_some() && next_proto == GdkDragProtocol::Xdnd { self.advertise(possible).await?; }
        if changed {
            if let Some(prev) = prev.filter(|_| prev_proto == GdkDragProtocol::Xdnd) {
                let recip = self.0.state.borrow().proxy.unwrap_or(prev);
                send_client_message(&self.0.worker, recip, prev, self.0.atoms["XdndLeave"], [self.0.source_peer.id(), 0, 0, 0, 0]).await?;
            }
            {
                let mut s = self.0.state.borrow_mut();
                s.destination = None; s.proxy = None; s.awaiting_status = false; s.last_sent = None;
            }
            self.emit_action(None);
            if let (Some(res), Some(dest)) = (resolved, destination) {
                let recip = res.target.ok_or_else(invalid_state)?;
                let version = res.version.unwrap_or(XDND_VERSION).min(XDND_VERSION);
                {
                    let mut s = self.0.state.borrow_mut();
                    s.destination = Some(dest);
                    s.proxy = (recip != dest).then_some(recip);
                    s.protocol = res.protocol;
                    s.version = version;
                }
                if res.protocol == GdkDragProtocol::Xdnd {
                    let mut payload = [0; XDND_MESSAGE_WORDS];
                    payload[0] = self.0.source_peer.id();
                    payload[1] = (version << XDND_VERSION_SHIFT) | if self.0.offers.len() > XDND_INLINE_TARGETS { XDND_MORE_TARGETS } else { 0 };
                    for (slot, offer) in payload[2..].iter_mut().zip(&self.0.offers) { *slot = offer.target.id(); }
                    send_client_message(&self.0.worker, recip, dest, self.0.atoms["XdndEnter"], payload).await?;
                }
            }
            self.queue_source_status(time, true, x, y)?;
        }
        crate::widget::render_drag_icon_widget(self).map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("gdk drag: presentation: {:?}", Box::new(e))))?;
        if self.widget_icon().has_image() {
            crate::widget::WidgetDragContext::from_native(self.clone()).refresh_icon().await
                .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("gdk drag: presentation: {:?}", Box::new(e))))?;
        }
        self.position_icon(true).await?;
        let (dest, proxy, awaiting) = { let s = self.0.state.borrow(); (s.destination, s.proxy, s.awaiting_status) };
        let Some(dest) = dest else { return Ok(false); };
        if awaiting { return Ok(true); }
        if next_proto == GdkDragProtocol::RootWindow {
            let ok = self.0.offers.iter().any(|o| ROOT_DROP_TARGETS.contains(&o.value.target().as_str()));
            self.emit_action(if ok { suggested } else { None });
            return self.queue_source_status(time, false, x, y).map(|()| false);
        }
        let pos = (u32::from(x as u16) << XDND_COORDINATE_SHIFT) | u32::from(y as u16);
        let action = suggested.map_or(0, |a| self.0.atoms[a.atom_name()].id());
        send_client_message(&self.0.worker, proxy.unwrap_or(dest), dest, self.0.atoms["XdndPosition"], [self.0.source_peer.id(), 0, pos, time, action]).await?;
        let mut s = self.0.state.borrow_mut();
        s.awaiting_status = true;
        s.last_sent = Some((x, y, time, suggested));
        Ok(false)
    }

    async fn advertise(&self, actions: GdkDragActions) -> Result<(), ToolkitError> {
        let window = self.0.source.native_window();
        if !self.0.advertised_targets.get() && self.0.offers.len() > XDND_INLINE_TARGETS {
            let targets = self.0.offers.iter().map(|o| o.target.id()).collect();
            change_atom_list(&self.0.worker, window, self.0.atoms["XdndTypeList"], self.0.atom_type, targets).await?;
            self.0.advertised_targets.set(true);
        }
        if self.0.advertised_actions.get() != Some(actions) {
            self.0.advertised_actions.set(None);
            let action_ids = GdkDragAction::ALL.into_iter().filter(|a| actions.contains(*a)).map(|a| self.0.atoms[a.atom_name()].id()).collect();
            change_atom_list(&self.0.worker, window, self.0.atoms["XdndActionList"], self.0.atom_type, action_ids).await?;
            self.0.advertised_actions.set(Some(actions));
        }
        Ok(())
    }

    pub async fn drop(&self, time: u32) -> Result<X11Request, ToolkitError> {
        self.require_dragging()?;
        self.retire_managed();
        let (dest, proxy) = {
            let s = self.0.state.borrow();
            if s.protocol != GdkDragProtocol::Xdnd {
                return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("gdk drag: unsupported protocol: {:?}", s.protocol)));
            }
            if s.awaiting_status || s.selected.is_none() { return Err(invalid_state()); }
            (s.destination.ok_or_else(invalid_state)?, s.proxy)
        };
        let req = send_client_message(&self.0.worker, proxy.unwrap_or(dest), dest, self.0.atoms["XdndDrop"], [self.0.source_peer.id(), 0, time, 0, 0]).await?;
        self.0.state.borrow_mut().phase = GdkDragPhase::DropSent;
        Ok(req)
    }

    async fn leave_destination(&self) -> Result<(), ToolkitError> {
        let (dest, proxy, proto) = { let mut s = self.0.state.borrow_mut(); (s.destination.take(), s.proxy, s.protocol) };
        if let Some(d) = dest.filter(|_| proto == GdkDragProtocol::Xdnd) {
            send_client_message(&self.0.worker, proxy.unwrap_or(d), d, self.0.atoms["XdndLeave"], [self.0.source_peer.id(), 0, 0, 0, 0]).await?;
        }
        #[cfg(target_os = "linux")]
        if proto == GdkDragProtocol::Wayland
            && let Some(dnd) = self.0.worker.wayland_dnd()
        {
            dnd.cancel_active_drag();
            let _ = execute(&self.0.worker, X11Operation::Synchronize).await;
        }
        Ok(())
    }

    pub async fn abort(&self, reason: GdkDragCancelReason, time: u32) -> Result<(), ToolkitError> {
        self.abort_complete(Some(reason), time).await
    }
    pub(crate) async fn cancel_widget_source(&self, time: u32) -> Result<(), ToolkitError> {
        self.abort_complete(None, time).await
    }

    async fn abort_complete(&self, reason: Option<GdkDragCancelReason>, time: u32) -> Result<(), ToolkitError> {
        self.retire_managed();
        #[cfg(target_os = "linux")]
        self.close_wayland_send_queue();
        let retry = reason.is_none() && self.0.widget_source.borrow().as_ref().is_some_and(|s| !s.result_claimed);
        if self.phase() == GdkDragPhase::Finished || (self.phase() == GdkDragPhase::Cancelled && !retry) {
            return Err(invalid_state());
        }
        { let mut s = self.0.state.borrow_mut(); s.phase = GdkDragPhase::Cancelled; s.succeeded = Some(false); }
        let left = self.leave_destination().await;
        let released = self.release_selection(time).await;
        match reason {
            Some(r) => self.0.cancel.emit(&r),
            None => self.prepare_widget_source_finish(Some(GdkDragCancelReason::Error)),
        }
        self.drop_done(false).await;
        left.and(released)
    }

    pub async fn handle_event(&self, event: &X11Event) -> Result<bool, ToolkitError> {
        let selection = self.get_selection();
        let in_progress = matches!(self.phase(), GdkDragPhase::Dragging | GdkDragPhase::DropSent);
        if let X11EventKind::SelectionRequested(req) = &event.kind {
            if req.owner_window != self.0.source_peer.id() || req.selection != selection.id() || !in_progress {
                return Ok(false);
            }
            return self.answer_selection_request(req).await.map(|()| true);
        }
        if let X11EventKind::SelectionCleared { owner_window, selection: cleared, .. } = event.kind {
            if !event.synthetic && in_progress && owner_window == self.0.source_peer.id() && cleared == selection.id() {
                { let mut s = self.0.state.borrow_mut(); s.phase = GdkDragPhase::Cancelled; s.succeeded = Some(false); }
                self.retire_managed();
                self.0.cancel.emit(&GdkDragCancelReason::SelectionLost);
                self.drop_done(false).await;
                return Ok(true);
            }
        }
        let Some((window, msg, words)) = drop_message(event) else { return Ok(false); };
        if window != self.0.source_peer.id() { return Ok(false); }
        let (dest, proto) = { let s = self.0.state.borrow(); (s.destination, s.protocol) };
        let Some(dest) = dest else { return Ok(false); };
        if proto != GdkDragProtocol::Xdnd || words[0] != dest.id() { return Ok(false); }
        if msg == self.0.atoms["XdndStatus"].id() {
            if self.phase() != GdkDragPhase::Dragging { return Ok(false); }
            self.handle_status(dest, words).await?;
            return Ok(true);
        }
        if msg == self.0.atoms["XdndFinished"].id() {
            let succeeded = {
                let mut s = self.0.state.borrow_mut();
                if s.phase != GdkDragPhase::DropSent { return Ok(false); }
                let ok = if s.version >= XDND_VERSION { words[1] & XDND_ACCEPT != 0 } else { s.selected.is_some() };
                s.phase = GdkDragPhase::Finished;
                s.succeeded = Some(ok);
                ok
            };
            self.retire_managed();
            let release = self.release_selection(0).await;
            self.0.finished.emit(&succeeded);
            self.drop_done(succeeded).await;
            release?;
            return Ok(true);
        }
        Ok(false)
    }

    async fn handle_status(&self, dest: X11PeerWindow, words: [u32; XDND_MESSAGE_WORDS]) -> Result<(), ToolkitError> {
        let action = (words[1] & XDND_ACCEPT != 0)
            .then(|| GdkDragAction::ALL.into_iter().find(|a| self.0.actions.get().contains(*a) && self.0.atoms[a.atom_name()].id() == words[4]))
            .flatten();
        self.0.state.borrow_mut().awaiting_status = false;
        self.emit_action(action);
        let (pos, suggested, sent) = { let s = self.0.state.borrow(); (s.last_position, s.suggested, s.last_sent) };
        if let Some((x, y, time)) = pos.filter(|&(x, y, t)| sent != Some((x, y, t, suggested))) {
            let managed = self.0.managed.borrow().clone();
            match managed {
                Some(session) => session.resume_motion(),
                None => { self.motion_with_actions(Some(dest), Some(GdkDragProtocol::Xdnd), x, y, suggested, self.get_actions(), time).await?; }
            }
        }
        let (x, y) = pos.map_or((0, 0), |(x, y, _)| (x, y));
        self.queue_source_status(0, false, x, y)
    }

    async fn answer_selection_request(&self, req: &crate::x11::X11SelectionRequestEvent) -> Result<(), ToolkitError> {
        let selection = self.get_selection();
        if !owns_selection(&self.0.worker, selection, self.0.source_peer).await? {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "gdk drag: selection not owned"));
        }
        let requestor = drag_peer(&self.0.worker, req.requestor_window).await?;
        let offer = self.0.offers.iter().find(|o| o.target.id() == req.target);
        let time = req.time_ms;
        let mut provider_failure = None;
        let payload = if req.target == self.0.atoms["DELETE"].id() && self.0.provider.is_some() {
            match self.invoke_provider(&GdkDragSelectionRequest::Delete { time }) {
                Ok(_) => Some((self.0.atoms["NULL"], X11PropertyData::from_bytes(Vec::new()).map_err(nerr)?)),
                Err(e) => { provider_failure = Some(e); None }
            }
        } else if let Some(offer) = offer {
            match &offer.value {
                DragSourceOffer::Ready(v) => Some((offer.property_type.ok_or_else(wrong_reply)?, v.data.clone())),
                DragSourceOffer::Deferred(target) => match self.invoke_provider(&GdkDragSelectionRequest::Data { target: target.clone(), time }) {
                    Ok(Some(p)) => Some((intern(&self.0.worker, p.property_type.as_str()).await?, p.data)),
                    Ok(None) => None,
                    Err(e) => { provider_failure = Some(e); None }
                },
            }
        } else if req.target == self.0.atoms["TARGETS"].id() {
            Some((atom_from_id(&self.0.worker, PREDEFINED_ATOM).await?, X11PropertyData::from_words(self.target_ids()).map_err(nerr)?))
        } else if req.target == self.0.atoms["TIMESTAMP"].id() && self.0.start_time.get() != 0 {
            Some((intern(&self.0.worker, "INTEGER").await?, X11PropertyData::from_words(vec![self.0.start_time.get()]).map_err(nerr)?))
        } else { None };
        if !owns_selection(&self.0.worker, selection, self.0.source_peer).await? {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "gdk drag: selection not owned"));
        }
        let property = match payload {
            Some((property_type, data)) => {
                let property = atom_from_id(&self.0.worker, req.property.unwrap_or(req.target)).await?;
                native(&self.0.worker, X11NativeDesktopOperation::PeerPropertyChange { window: requestor, property, property_type, data }).await?;
                Some(property)
            }
            None => None,
        };
        let notification = crate::x11::X11SelectionNotifyEvent {
            time_ms: time, requestor_window: req.requestor_window, selection: req.selection,
            target: req.target, property: property.map(X11Atom::id),
        };
        native(&self.0.worker, X11NativeDesktopOperation::SelectionNotify { window: requestor, notification }).await?;
        provider_failure.map_or(Ok(()), Err)
    }

    fn target_ids(&self) -> Vec<u32> {
        let mut t: Vec<u32> = self.0.offers.iter().map(|o| o.target.id()).collect();
        if self.0.provider.is_some() { t.push(self.0.atoms["DELETE"].id()); }
        t.extend([self.0.atoms["TARGETS"].id(), self.0.atoms["TIMESTAMP"].id()]);
        t
    }

    crate::signal_methods! {
        pub connect connect_action_changed(&Option<GdkDragAction>) => [0.action_changed];
        pub connect connect_cancel(&GdkDragCancelReason) => [0.cancel];
        pub connect connect_dnd_finished(&bool) => [0.finished];
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.action_changed.disconnect(handler) || self.0.cancel.disconnect(handler) || self.0.finished.disconnect(handler)
    }

    fn invoke_provider(&self, request: &GdkDragSelectionRequest) -> Result<Option<GdkDragPayload>, ToolkitError> {
        match self.0.provider.clone() {
            Some(p) => p(self, request),
            None => Ok(None),
        }
    }

    fn require_dragging(&self) -> Result<(), ToolkitError> {
        self.0.source.ensure_native().map_err(werr)?;
        if self.phase() != GdkDragPhase::Dragging { return Err(invalid_state()); }
        Ok(())
    }

    fn emit_action(&self, action: Option<GdkDragAction>) {
        if self.0.state.borrow().selected == action { return; }
        self.0.state.borrow_mut().selected = action;
        if let Some(session) = self.0.managed.borrow().clone() {
            session.cursor_dirty.set(true);
            session.ensure_pump();
        }
        self.0.action_changed.emit(&action);
    }

    async fn release_selection(&self, time: u32) -> Result<(), ToolkitError> {
        if self.0.state.borrow().protocol == GdkDragProtocol::Wayland {
            return Ok(());
        }
        let selection = self.get_selection();
        if owns_selection(&self.0.worker, selection, self.0.source_peer).await? {
            native(&self.0.worker, X11NativeDesktopOperation::SelectionOwnerSet { selection, window: None, time }).await?;
        }
        Ok(())
    }

    pub(crate) fn handle_drop_failure(&self) -> bool {
        if self.0.drop_done_started.get() { return false; }
        self.0.drop_failure_handled.set(true);
        true
    }

    async fn drop_done(&self, success: bool) {
        if self.0.drop_done_started.replace(true) {
            if self.0.drop_done_settled.get() { self.finish_widget_source_if_terminal(); }
            return;
        }
        struct Settle<'a>(&'a GdkDragContext);
        impl Drop for Settle<'_> {
            fn drop(&mut self) { self.0.0.drop_done_settled.set(true); self.0.finish_widget_source_if_terminal(); }
        }
        let _settle = Settle(self);
        self.retire_managed();
        let _ = self.start_drop_done(success).await;
    }

    async fn start_drop_done(&self, success: bool) -> Result<(), ToolkitError> {
        let icon = self.get_drag_window().ok_or_else(invalid_state)?;
        icon.ensure_native().map_err(werr)?;
        if success || self.0.drop_failure_handled.get() { icon.hide().await.map_err(werr)?; return Ok(()); }
        let binding = self.0.event_binding.borrow().clone().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        let runtime = binding.runtime.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        let timing = runtime.timing_service().filter(|t| t.upgrade().is_some()).ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        let clock = icon.get_frame_clock().await.map_err(werr)?.ok_or_else(invalid_state)?;
        let geom = icon.get_geometry().await.map_err(werr)?;
        let (width, height) = (geom.native.geometry.width, geom.native.geometry.height);
        if width == 0 || height == 0 { return Err(invalid_state()); }
        let surface = icon.read_image(crate::x11::X11WindowGeometry { x: 0, y: 0, width, height }).await.map_err(werr)?;
        let pattern = crate::gdk_window::GdkBackgroundPattern::surface(
            surface, crate::vector_transform::VectorTransform::IDENTITY, crate::gdk_window::GdkPatternExtend::None,
        ).map_err(werr)?;
        let (start, last) = {
            let s = self.0.state.borrow();
            (s.start_position.ok_or_else(invalid_state)?, s.last_position.ok_or_else(invalid_state)?)
        };
        let started = clock.get_frame_time().map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: frame clock: {e:?}")))?;
        icon.set_background_pattern(Some(&pattern)).map_err(werr)?;
        let anim = Rc::new(DragDropAnimation {
            context: self.clone(), runtime: binding.runtime, timing, scale: icon.get_root_scale_factor(),
            icon, clock, started, start, last: (last.0, last.1),
            timer: RefCell::new(None), task: Cell::new(None), active: Cell::new(true),
        });
        *self.0.drop_animation.borrow_mut() = Rc::downgrade(&anim);
        anim.schedule()
    }
}

struct DragDropAnimation {
    context: GdkDragContext,
    runtime: crate::context::WeakEventRuntime,
    timing: crate::context::WeakRuntimeTimingService,
    icon: GdkWindow,
    scale: crate::scaling::ScaleFactor,
    clock: crate::frame_pacing::GdkFrameClock,
    started: i64,
    start: (i32, i32),
    last: (i32, i32),
    timer: RefCell<Option<crate::context::RuntimeTimer>>,
    task: Cell<Option<crate::context::TaskId>>,
    active: Cell<bool>,
}
impl DragDropAnimation {
    fn schedule(self: &Rc<Self>) -> Result<(), ToolkitError> {
        let timing = self.timing.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        let anim = self.clone();
        let timer = timing.timeout(DRAG_RETURN_INTERVAL_MS, move || anim.clone().queue_step())
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: scheduling: {e:?}")))?;
        *self.timer.borrow_mut() = Some(timer);
        Ok(())
    }
    fn queue_step(self: Rc<Self>) {
        drop(self.timer.borrow_mut().take());
        let Some(rt) = self.runtime.upgrade().filter(|_| self.active.get() && !self.icon.is_destroyed() && self.timing.upgrade().is_some()) else {
            self.active.set(false);
            drop(self.timer.borrow_mut().take());
            return;
        };
        let anim = self.clone();
        let task = rt.context().spawn_local(async move {
            let next = anim.step().await;
            anim.task.set(None);
            if !matches!(next, Ok(true)) || anim.schedule().is_err() {
                anim.active.set(false);
                drop(anim.timer.borrow_mut().take());
                let _ = anim.icon.hide().await;
            }
        });
        self.task.set(Some(task));
    }
    async fn step(&self) -> Result<bool, ToolkitError> {
        let now = self.clock.get_frame_time().map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: frame clock: {e:?}")))?;
        let elapsed = now.checked_sub(self.started).filter(|e| *e >= 0)
            .ok_or_else(|| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: frame clock: invalid time"))?;
        if elapsed >= DRAG_RETURN_DURATION_US || !(self.active.get() && !self.icon.is_destroyed() && self.timing.upgrade().is_some()) { return Ok(false); }
        let frac = elapsed as f64 / DRAG_RETURN_DURATION_US as f64;
        let eased = (frac - 1.0).powi(3) + 1.0;
        let coord = |last: i32, start: i32, hs: i16| {
            self.scale.physical_to_logical((f64::from(last) - f64::from(hs) + (f64::from(start) - f64::from(last)) * eased).trunc() as i64)
        };
        let hs = self.context.0.state.borrow().hotspot;
        self.icon.show_unraised().await.map_err(werr)?;
        self.icon.raise().await.map_err(werr)?;
        self.icon.move_window(coord(self.last.0, self.start.0, hs.0), coord(self.last.1, self.start.1, hs.1)).await.map_err(werr)?;
        self.icon.set_opacity(1.0 - frac).await.map_err(werr)?;
        Ok(self.active.get() && !self.icon.is_destroyed() && self.timing.upgrade().is_some())
    }
}

async fn execute(worker: &X11Worker, op: X11Operation) -> Result<X11OperationResult, ToolkitError> {
    worker.submit(op).map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: worker: {:?}", e.error)))?
        .await.map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: worker: {e:?}")))
}

async fn native(worker: &X11Worker, op: X11NativeDesktopOperation) -> Result<X11NativeDesktopResult, ToolkitError> {
    match execute(worker, X11Operation::Desktop(X11DesktopOperation::Native(op))).await? {
        X11OperationResult::Desktop(X11DesktopResult::Native(r)) => Ok(r),
        _ => Err(wrong_reply()),
    }
}

async fn intern(worker: &X11Worker, name: &str) -> Result<X11Atom, ToolkitError> {
    let name = X11AtomName::new(name.as_bytes().to_vec()).map_err(nerr)?;
    match execute(worker, X11Operation::InternAtom { name, only_if_exists: false }).await? {
        X11OperationResult::AtomInterned(Some(a)) => Ok(a),
        _ => Err(wrong_reply()),
    }
}

async fn intern_drag_atoms(worker: &X11Worker) -> Result<BTreeMap<&'static str, X11Atom>, ToolkitError> {
    let mut atoms = BTreeMap::new();
    for name in DRAG_ATOMS { atoms.insert(name, intern(worker, name).await?); }
    Ok(atoms)
}

pub(crate) async fn drag_peer(worker: &X11Worker, id: u32) -> Result<X11PeerWindow, ToolkitError> {
    match execute(worker, X11Operation::Desktop(X11DesktopOperation::PeerWindow { id })).await? {
        X11OperationResult::Desktop(X11DesktopResult::PeerWindow(p)) => Ok(p),
        _ => Err(wrong_reply()),
    }
}

async fn atom_from_id(worker: &X11Worker, id: u32) -> Result<X11Atom, ToolkitError> {
    match native(worker, X11NativeDesktopOperation::AtomFromId { id }).await? {
        X11NativeDesktopResult::Atom(a) => Ok(a),
        _ => Err(wrong_reply()),
    }
}

async fn owns_selection(worker: &X11Worker, selection: X11Atom, owner: X11PeerWindow) -> Result<bool, ToolkitError> {
    Ok(matches!(
        native(worker, X11NativeDesktopOperation::SelectionOwnerGet { selection }).await?,
        X11NativeDesktopResult::SelectionOwner(cur) if cur.window == Some(owner)
    ))
}

async fn change_atom_list(worker: &X11Worker, window: crate::x11::X11Window, property: X11Atom, property_type: X11Atom, words: Vec<u32>) -> Result<(), ToolkitError> {
    let data = X11PropertyData::from_words(words).map_err(nerr)?;
    execute(worker, X11Operation::ChangeProperty { window, property, property_type, data }).await?;
    Ok(())
}

async fn send_client_message(
    worker: &X11Worker, destination: X11PeerWindow, window: X11PeerWindow,
    message_type: X11Atom, payload: [u32; XDND_MESSAGE_WORDS],
) -> Result<X11Request, ToolkitError> {
    match execute(worker, X11Operation::Desktop(X11DesktopOperation::ClientMessage { destination, window, message_type, payload })).await? {
        X11OperationResult::Desktop(X11DesktopResult::Sent(r)) => Ok(r),
        _ => Err(wrong_reply()),
    }
}

async fn create_drag_icon(source: &GdkWindow, root: X11PeerWindow) -> Result<GdkWindow, ToolkitError> {
    let display = source.native_display();
    let X11OperationResult::Desktop(X11DesktopResult::Setup { mut setup, roots, .. }) =
        execute(&display.worker(), X11Operation::Desktop(X11DesktopOperation::Setup)).await?
    else { return Err(wrong_reply()); };
    let idx = roots.iter().position(|c| *c == root).ok_or_else(invalid_state)?;
    if setup.screens.get(idx).is_none_or(|s| s.root != root.id()) { return Err(wrong_reply()); }
    let visuals = &mut setup.screen_metadata.get_mut(idx).ok_or_else(wrong_reply)?.visuals;
    crate::x11::order_visuals(visuals, |v| *v);
    let rgba = visuals.iter().copied().find(|v| v.is_rgba_8888());
    let scale = crate::scaling::ScaleFactor::new(1, 1).expect("unit root scale");
    let geom = crate::x11::X11WindowGeometry { x: 0, y: 0, width: DRAG_ICON_EXTENT, height: DRAG_ICON_EXTENT };
    let events = crate::x11::X11EventMask::STRUCTURE;
    let created = match rgba {
        Some(v) => display.create_output_with_visual(root, geom, events, scale, v, true).await,
        None => display.create_temporary_output(root, geom, events, scale).await,
    }.map_err(werr)?;
    let icon = created.window;
    if let Err(e) = icon.set_type_hint(crate::gdk_window::GdkWindowTypeHint::Dnd).await {
        let _ = icon.destroy_queued();
        return Err(werr(e));
    }
    Ok(icon)
}

pub async fn drag_drop(context: &GdkDragContext, time: u32) -> Result<X11Request, ToolkitError> { context.drop(time).await }

pub(crate) async fn resolve_drag_protocol(windows: &crate::gdk_window::GdkWindowDisplay, target: X11PeerWindow) -> Result<GdkDragProtocolInfo, ToolkitError> {
    let worker = windows.worker();
    windows.display().ensure_open().map_err(|e| werr(ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: display: {e:?}"))))?;
    if drag_peer(&worker, target.id()).await? != target {
        return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: display mismatch"));
    }
    if let Some(w) = windows.lookup_native_window(target.id()) {
        let (kind, reg) = w.drag_registration();
        if kind != crate::gdk_window::GdkNativeWindowType::Foreign {
            return Ok(GdkDragProtocolInfo {
                protocol: if reg { GdkDragProtocol::Xdnd } else { GdkDragProtocol::None },
                target: reg.then_some(target), version: reg.then_some(XDND_VERSION),
            });
        }
    }
    let proxy_atom = intern(&worker, "XdndProxy").await?;
    let aware_atom = intern(&worker, "XdndAware").await?;
    let recipient = match drag_protocol_word(&worker, target, proxy_atom).await?.filter(|id| *id != 0) {
        Some(id) => drag_peer(&worker, id).await?,
        None => target,
    };
    if let Some(ver) = drag_protocol_word(&worker, recipient, aware_atom).await?.filter(|v| *v >= XDND_MIN_VERSION) {
        return Ok(GdkDragProtocolInfo { protocol: GdkDragProtocol::Xdnd, target: Some(recipient), version: Some(ver) });
    }
    let X11OperationResult::Desktop(X11DesktopResult::Setup { roots, .. }) =
        execute(&worker, X11Operation::Desktop(X11DesktopOperation::Setup)).await?
    else { return Err(wrong_reply()); };
    let root = roots.contains(&target);
    Ok(GdkDragProtocolInfo {
        protocol: if root { GdkDragProtocol::RootWindow } else { GdkDragProtocol::None },
        target: root.then_some(target), version: None,
    })
}

async fn drag_protocol_word(worker: &X11Worker, window: X11PeerWindow, property: X11Atom) -> Result<Option<u32>, ToolkitError> {
    let X11NativeDesktopResult::Property(reply) = native(worker, X11NativeDesktopOperation::PropertyGet {
        window, property, expected_type: None, offset: 0, length: 1, delete: false,
    }).await? else { return Err(wrong_reply()); };
    if reply.property_type.is_none() || reply.format != 32 { return Ok(None); }
    Ok(reply.data.as_ref().and_then(|d| Some(u32::from_le_bytes(d.encoded().try_into().ok()?))))
}

const MANAGED_ESCAPE: u32 = 0xff1b;
const MANAGED_SPACE: u32 = 0x20;
const MANAGED_RETURN: u32 = 0xff0d;
const MANAGED_ISO_ENTER: u32 = 0xfe34;
const MANAGED_KP_SPACE: u32 = 0xff80;
const MANAGED_KP_ENTER: u32 = 0xff8d;
const MANAGED_UP: u32 = 0xff52;
const MANAGED_DOWN: u32 = 0xff54;
const MANAGED_LEFT: u32 = 0xff51;
const MANAGED_RIGHT: u32 = 0xff53;
const MANAGED_KP_UP: u32 = 0xff97;
const MANAGED_KP_DOWN: u32 = 0xff99;
const MANAGED_KP_LEFT: u32 = 0xff96;
const MANAGED_KP_RIGHT: u32 = 0xff98;
const MANAGED_ALT: u16 = crate::accelerator::ACCEL_ALT as u16;
const MANAGED_KEYS: [(u32, u16); crate::x11::drag_grab::MAX_X11_DRAG_KEYS] = [
    (MANAGED_ESCAPE, 0), (MANAGED_SPACE, 0), (MANAGED_KP_SPACE, 0), (MANAGED_RETURN, 0), (MANAGED_KP_ENTER, 0),
    (MANAGED_UP, 0), (MANAGED_UP, MANAGED_ALT), (MANAGED_DOWN, 0), (MANAGED_DOWN, MANAGED_ALT),
    (MANAGED_LEFT, 0), (MANAGED_LEFT, MANAGED_ALT), (MANAGED_RIGHT, 0), (MANAGED_RIGHT, MANAGED_ALT),
    (MANAGED_KP_UP, 0), (MANAGED_KP_UP, MANAGED_ALT), (MANAGED_KP_DOWN, 0), (MANAGED_KP_DOWN, MANAGED_ALT),
    (MANAGED_KP_LEFT, 0), (MANAGED_KP_LEFT, MANAGED_ALT), (MANAGED_KP_RIGHT, 0), (MANAGED_KP_RIGHT, MANAGED_ALT),
];
const MANAGED_CURSOR_NAMES: [&str; MANAGED_CURSOR_ACTIONS] = ["dnd-none", "dnd-copy", "dnd-move", "dnd-link", "dnd-none", "dnd-ask"];
const MANAGED_SMALL_STEP: i32 = 1;
const MANAGED_BIG_STEP: i32 = 20;
const SHAPE_INPUT_VERSION: (u32, u32) = (1, 1);
const DRAG_WINDOW_BORDER_EDGES: i32 = 2;

fn managed_cursor_index(action: Option<GdkDragAction>) -> usize {
    match action {
        None => 0, Some(GdkDragAction::Copy) => 1, Some(GdkDragAction::Move) => 2,
        Some(GdkDragAction::Link) => 3, Some(GdkDragAction::Private) => 4, Some(GdkDragAction::Ask) => 5,
    }
}

fn managed_actions(state: u32, allowed: GdkDragActions) -> (Option<GdkDragAction>, GdkDragActions) {
    let (shift, ctrl) = (state & crate::accelerator::ACCEL_SHIFT != 0, state & crate::accelerator::ACCEL_CONTROL != 0);
    if shift || ctrl {
        let a = match (shift, ctrl) { (true, true) => GdkDragAction::Link, (false, true) => GdkDragAction::Copy, _ => GdkDragAction::Move };
        return if allowed.contains(a) { (Some(a), GdkDragActions::new([a])) } else { (None, GdkDragActions::new([])) };
    }
    let pref = if state & crate::accelerator::ACCEL_ALT != 0 && allowed.contains(GdkDragAction::Ask) {
        Some(GdkDragAction::Ask)
    } else {
        [GdkDragAction::Copy, GdkDragAction::Move, GdkDragAction::Link].into_iter().find(|a| allowed.contains(*a))
    };
    (pref, allowed)
}

#[derive(Clone, Copy)]
enum DragManagedInput {
    OutputsChanged,
    Motion { x: i32, y: i32, state: u32, time: u32 },
    Key { keyval: u32, press: bool, state: u32, time: u32 },
    Terminal { reason: Option<GdkDragCancelReason>, time: u32 },
}

struct DragManagedSession {
    owner: WeakGdkDragContext,
    binding: DragEventBinding,
    seat: crate::gdk_device::GdkSeat,
    keyboard: GdkDevice,
    pointer: GdkDevice,
    worker: X11Worker,
    lease: Cell<Option<crate::x11::drag_grab::X11DragGrabLease>>,
    acquired: std::sync::Arc<crate::x11::drag_grab::X11DragGrabReport>,
    controller: RefCell<Option<crate::event_controller::EventController>>,
    task: Cell<Option<crate::context::TaskId>>,
    active: Cell<bool>,
    terminal_pending: Cell<bool>,
    urgent_cancel: Cell<Option<(GdkDragCancelReason, u32)>>,
    pumping: Cell<bool>,
    cursor_dirty: Cell<bool>,
    cursor_scale: Cell<Option<crate::scaling::ScaleFactor>>,
    output_handler: RefCell<Option<(crate::gdk_desktop::GdkNativeScreen, HandlerId)>>,
    cursor_settings_handler: RefCell<Option<(crate::settings::Settings, HandlerId)>>,
    output_monitors: RefCell<Vec<(crate::gdk_desktop::GdkMonitor, HandlerId)>>,
    pending: RefCell<VecDeque<DragManagedInput>>,
    latest_motion: Cell<Option<DragManagedInput>>,
    allowed: GdkDragActions,
}

impl DragManagedSession {
    fn current(&self) -> Option<GdkDragContext> {
        if !self.active.get() { return None; }
        let owner = self.owner.upgrade()?;
        let native = self.binding.native.upgrade()?;
        (owner.phase() == GdkDragPhase::Dragging && !owner.0.source.is_destroyed() && !native.is_closed()
            && native.get_default_seat().as_ref() == Some(&self.seat) && owner.get_device() == self.pointer
            && !self.pointer.is_retired() && !self.keyboard.is_retired()).then_some(owner)
    }

    fn observe_monitor_scales(self: &Rc<Self>, screen: &crate::gdk_desktop::GdkNativeScreen) {
        for (m, h) in self.output_monitors.borrow_mut().drain(..) { m.disconnect(h); }
        let watches = (0..screen.get_n_monitors()).filter_map(|i| screen.get_monitor(i)).map(|m| {
            let weak = Rc::downgrade(self);
            let h = m.connect_changed(move |_| { if let Some(s) = weak.upgrade() { s.enqueue(DragManagedInput::OutputsChanged); } });
            (m, h)
        }).collect();
        self.output_monitors.replace(watches);
    }

    fn observe_outputs(self: &Rc<Self>) {
        let screen = self.binding.native.upgrade().and_then(|n| {
            (0..n.get_n_screens()).filter_map(|i| n.get_screen(i)).find(|s| s.get_root_window() == self.binding.root)
        });
        if let Some(screen) = screen {
            self.observe_monitor_scales(&screen);
            let weak = Rc::downgrade(self);
            let h = screen.connect_monitors_changed(move |sc| {
                if let Some(s) = weak.upgrade() { s.observe_monitor_scales(sc); s.enqueue(DragManagedInput::OutputsChanged); }
            });
            if let Ok(settings) = screen.get_settings() {
                let weak = Rc::downgrade(self);
                let sh = settings.connect_changed(move |c| {
                    if matches!(c.name.as_str(), "gtk-cursor-theme-name" | "gtk-cursor-theme-size") {
                        if let Some(s) = weak.upgrade() { s.cursor_dirty.set(true); s.ensure_pump(); }
                    }
                });
                self.cursor_settings_handler.replace(Some((settings, sh)));
            }
            self.output_handler.replace(Some((screen, h)));
        }
    }

    fn require_current(&self) -> Result<GdkDragContext, ToolkitError> {
        match self.current() { Some(o) if self.urgent_cancel.get().is_none() => Ok(o), _ => Err(invalid_state()) }
    }

    fn request_cancel(self: &Rc<Self>, reason: GdkDragCancelReason, time: u32) -> bool {
        if self.terminal_pending.get() || self.current().is_none() { return false; }
        self.terminal_pending.set(true);
        self.urgent_cancel.set(Some((reason, time)));
        self.pending.borrow_mut().clear();
        self.ensure_pump();
        true
    }

    fn resume_motion(self: &Rc<Self>) {
        if !self.pumping.get() && self.pending.borrow().is_empty() {
            if let Some(input) = self.latest_motion.get() { self.enqueue(input); }
        }
    }

    fn enqueue(self: &Rc<Self>, input: DragManagedInput) {
        if let DragManagedInput::Terminal { reason: Some(r), time } = input { self.request_cancel(r, time); return; }
        if self.terminal_pending.get() { return; }
        {
            let mut q = self.pending.borrow_mut();
            match q.back_mut() {
                Some(last @ DragManagedInput::Motion { .. }) if matches!(input, DragManagedInput::Motion { .. }) => *last = input,
                Some(DragManagedInput::OutputsChanged) if matches!(input, DragManagedInput::OutputsChanged) => {}
                _ => q.push_back(input),
            }
        }
        if matches!(input, DragManagedInput::Terminal { .. }) { self.terminal_pending.set(true); }
        self.ensure_pump();
    }

    fn ensure_pump(self: &Rc<Self>) {
        if self.pumping.replace(true) { return; }
        let Some(rt) = self.binding.runtime.upgrade() else { self.pumping.set(false); self.retire(); return; };
        let weak = Rc::downgrade(self);
        let task = rt.context().spawn_local(async move {
            let Some(s) = weak.upgrade() else { return };
            s.pump().await;
            s.task.set(None);
            s.pumping.set(false);
        });
        self.task.set(Some(task));
    }

    async fn pump(&self) {
        loop {
            let Some(owner) = self.current() else { self.retire(); return; };
            if let Some((r, t)) = self.urgent_cancel.get() { return self.terminal(&owner, Some(r), t).await; }
            if self.cursor_dirty.replace(false) && !self.terminal_pending.get() {
                self.process_cursor(&owner).await;
                continue;
            }
            let Some(input) = self.pending.borrow_mut().pop_front() else { return; };
            if let DragManagedInput::Terminal { reason, time } = input { return self.terminal(&owner, reason, time).await; }
            let res = self.process_motion(&owner, input).await;
            if let Some((r, t)) = self.urgent_cancel.get() {
                match self.current() { Some(o) => self.terminal(&o, Some(r), t).await, None => self.retire() }
                return;
            }
            if res.is_err() { self.retire(); return; }
        }
    }

    async fn process_cursor(&self, owner: &GdkDragContext) {
        let asset = owner.0.action_cursors.borrow()[managed_cursor_index(owner.get_selected_action())].clone();
        let (Some(cursor), Some(lease)) = (asset, self.lease.get()) else { return };
        let scale = owner.presentation_scale();
        let Ok(image) = cursor.native_first_frame_at_scale(scale) else { return };
        if let Ok(pending) = self.worker.submit(X11Operation::ChangeDragCursor { lease, image }) {
            if matches!(pending.await, Ok(X11OperationResult::DragCursor(true))) { self.cursor_scale.set(Some(scale)); }
        }
    }

    async fn terminal(&self, owner: &GdkDragContext, reason: Option<GdkDragCancelReason>, time: u32) {
        let reason = reason.or_else(|| (owner.get_selected_action().is_none() || owner.get_dest_window().is_none()).then_some(GdkDragCancelReason::NoTarget));
        self.retire();
        if owner.phase() != GdkDragPhase::Dragging || owner.0.source.is_destroyed() { return; }
        let _ = match reason { Some(r) => owner.abort(r, time).await, None => owner.drop(time).await.map(drop) };
    }

    async fn query_root_pointer(&self) -> Result<crate::x11::X11PointerObservation, ToolkitError> {
        self.require_current()?;
        let res = execute(&self.worker, X11Operation::Desktop(X11DesktopOperation::PeerPointer { window: self.binding.root })).await?;
        self.require_current()?;
        match res {
            X11OperationResult::Desktop(X11DesktopResult::Pointer(p)) if p.same_screen && p.root == self.binding.root => Ok(p),
            _ => Err(invalid_state()),
        }
    }

    async fn pick_destination(&self, owner: &GdkDragContext, x: i32, y: i32) -> Result<Option<X11PeerWindow>, ToolkitError> {
        let check = || self.require_current().map(drop);
        let picker = DragWindowPicker { worker: &self.worker, root: self.binding.root, check: &check };
        let ignore = owner.get_drag_window().map(|i| i.native_window().id());
        let window = picker.client_window_at(ignore, x, y).await?;
        self.require_current()?;
        let protocol = resolve_drag_protocol(&owner.0.source.native_display(), window).await?;
        self.require_current()?;
        Ok((protocol.protocol != GdkDragProtocol::None).then_some(window))
    }

    async fn process_motion(&self, owner: &GdkDragContext, input: DragManagedInput) -> Result<(), ToolkitError> {
        self.require_current()?;
        let (x, y, state, time) = match input {
            DragManagedInput::Motion { x, y, state, time } => (x, y, state, time),
            DragManagedInput::OutputsChanged => {
                let p = self.query_root_pointer().await?;
                let time = owner.0.state.borrow().last_position.map_or(0, |(_, _, t)| t);
                (i32::from(p.root_x), i32::from(p.root_y), u32::from(p.modifiers), time)
            }
            DragManagedInput::Key { keyval, press, state, time } => {
                let p = self.query_root_pointer().await?;
                let (x, y, _) = owner.0.state.borrow().last_position.ok_or_else(invalid_state)?;
                let step = if state & crate::accelerator::ACCEL_ALT != 0 { MANAGED_BIG_STEP } else { MANAGED_SMALL_STEP };
                let (dx, dy) = match keyval {
                    _ if !press => (0, 0),
                    MANAGED_UP | MANAGED_KP_UP => (0, -step),
                    MANAGED_DOWN | MANAGED_KP_DOWN => (0, step),
                    MANAGED_LEFT | MANAGED_KP_LEFT => (-step, 0),
                    MANAGED_RIGHT | MANAGED_KP_RIGHT => (step, 0),
                    _ => (0, 0),
                };
                let (x, y) = (x + dx, y + dy);
                if dx != 0 || dy != 0 { self.warp_pointer(x, y).await?; }
                (x, y, u32::from(p.modifiers), time)
            }
            DragManagedInput::Terminal { .. } => return Err(invalid_state()),
        };
        self.latest_motion.set(Some(DragManagedInput::Motion { x, y, state, time }));
        let dest = self.pick_destination(owner, x, y).await?;
        self.require_current()?;
        if matches!(input, DragManagedInput::Motion { .. }) && matches!(self.pending.borrow().front(), Some(DragManagedInput::Motion { .. })) {
            return Ok(());
        }
        let (suggested, possible) = managed_actions(state, self.allowed);
        owner.motion_with_actions(dest, None, x, y, suggested, possible, time).await?;
        if self.cursor_scale.get() != Some(owner.presentation_scale()) { self.cursor_dirty.set(true); }
        self.require_current()?;
        Ok(())
    }

    async fn warp_pointer(&self, x: i32, y: i32) -> Result<(), ToolkitError> {
        let native = self.binding.native.upgrade().ok_or_else(invalid_state)?;
        let screen = (0..native.get_n_screens()).filter_map(|i| native.get_screen(i))
            .find(|s| s.get_root_window() == self.binding.root).ok_or_else(invalid_state)?;
        self.require_current()?;
        self.pointer.warp_native(&screen, x, y).await.map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: device query: {e:?}")))?;
        self.require_current()?;
        Ok(())
    }

    fn deactivate(&self) -> Option<impl std::future::Future<Output = ()> + 'static> {
        if !self.active.replace(false) { return None; }
        for (m, h) in self.output_monitors.borrow_mut().drain(..) { m.disconnect(h); }
        if let Some((s, h)) = self.output_handler.borrow_mut().take() { s.disconnect(h); }
        if let Some((s, h)) = self.cursor_settings_handler.borrow_mut().take() { s.disconnect(h); }
        self.pending.borrow_mut().clear();
        if let (Some(t), Some(rt)) = (self.task.take(), self.binding.runtime.upgrade()) {
            if !rt.context().is_executing_task(t) { rt.context().cancel(t); }
        }
        if let Some(c) = self.controller.borrow_mut().take() { let _ = c.detach(); }
        let lease = self.lease.take()?;
        let display = self.keyboard.get_display();
        let changes: Vec<_> = [(&self.pointer, self.acquired.pointer), (&self.keyboard, self.acquired.keyboard)]
            .into_iter().filter_map(|(dev, grant)| {
                let grant = grant?;
                let snap = display.device_grab_snapshot(dev).ok()?;
                (!snap.pending_change && !snap.released && snap.grab_request == Some(grant.request))
                    .then(|| display.begin_grab_change(dev).ok())?
            }).collect();
        let ticket = self.worker.retire_drag_grab(lease).ok()?;
        Some(async move {
            if let Ok(X11OperationResult::DragGrabReleased(true)) = ticket.await {
                for c in changes { c.release(None); }
            }
        })
    }

    fn retire(&self) {
        if let Some(cleanup) = self.deactivate() {
            if let Some(rt) = self.binding.runtime.upgrade() { rt.context().spawn_local(cleanup); }
        }
    }
}
impl Drop for DragManagedSession { fn drop(&mut self) { self.retire(); } }

struct DragWindowPicker<'a> { worker: &'a X11Worker, root: X11PeerWindow, check: &'a dyn Fn() -> Result<(), ToolkitError> }
impl DragWindowPicker<'_> {
    async fn query(&self, op: X11DesktopOperation) -> Result<X11DesktopResult, ToolkitError> {
        (self.check)()?;
        let res = execute(self.worker, X11Operation::Desktop(op)).await?;
        (self.check)()?;
        match res { X11OperationResult::Desktop(r) => Ok(r), _ => Err(wrong_reply()) }
    }
    async fn tree(&self, window: X11PeerWindow) -> Result<crate::x11::X11TreeObservation, ToolkitError> {
        match self.query(X11DesktopOperation::PeerTree { window }).await? {
            X11DesktopResult::Tree(t) if t.root == self.root => Ok(t),
            _ => Err(wrong_reply()),
        }
    }
    async fn mapped_child(&self, child: X11PeerWindow, x: i32, y: i32, input_output: bool) -> Result<Option<(i32, i32)>, ToolkitError> {
        let X11DesktopResult::Attributes(a) = self.query(X11DesktopOperation::PeerAttributes { window: child }).await? else { return Err(wrong_reply()); };
        if a.map_state != crate::x11::X11WindowMapState::Viewable || (input_output && a.input_only) { return Ok(None); }
        let g = match self.query(X11DesktopOperation::PeerGeometry { window: child }).await? {
            X11DesktopResult::Geometry(g) if g.root == self.root => g,
            _ => return Err(wrong_reply()),
        };
        let border = i32::from(g.border_width);
        let (w, h) = (i32::from(g.geometry.width) + border * DRAG_WINDOW_BORDER_EDGES, i32::from(g.geometry.height) + border * DRAG_WINDOW_BORDER_EDGES);
        let (x, y) = (x - i32::from(g.geometry.x), y - i32::from(g.geometry.y));
        if x < 0 || y < 0 || x >= w || y >= h { return Ok(None); }
        Ok(Some((x - border, y - border)))
    }
    async fn has_wm_state(&self, window: X11PeerWindow, atom: X11Atom) -> Result<bool, ToolkitError> {
        let op = X11NativeDesktopOperation::PropertyGet { window, property: atom, expected_type: None, offset: 0, length: 0, delete: false };
        match self.query(X11DesktopOperation::Native(op)).await? {
            X11DesktopResult::Native(X11NativeDesktopResult::Property(p)) => Ok(p.property_type.is_some()),
            _ => Err(wrong_reply()),
        }
    }
    async fn within_shapes(&self, child: X11PeerWindow, x: i32, y: i32, version: crate::x11::X11NativeVersion) -> Result<bool, ToolkitError> {
        for kind in [crate::x11::X11ShapeKind::Bounding, crate::x11::X11ShapeKind::Input] {
            if kind == crate::x11::X11ShapeKind::Input && (version.major, version.minor) < SHAPE_INPUT_VERSION { continue; }
            let X11DesktopResult::Native(X11NativeDesktopResult::ShapeRectangles(rects)) =
                self.query(X11DesktopOperation::Native(X11NativeDesktopOperation::ShapeRectangles { window: child, kind })).await?
            else { return Err(wrong_reply()); };
            if !rects.iter().any(|r: &crate::geometry::PixelRect| (r.x()..r.right()).contains(&i64::from(x)) && (r.y()..r.bottom()).contains(&i64::from(y))) {
                return Ok(false);
            }
        }
        Ok(true)
    }
    async fn client_window_at(&self, ignore: Option<u32>, x: i32, y: i32) -> Result<X11PeerWindow, ToolkitError> {
        let wm_state = intern(self.worker, "WM_STATE").await?;
        let X11DesktopResult::Native(X11NativeDesktopResult::Version(version)) =
            self.query(X11DesktopOperation::Native(X11NativeDesktopOperation::Version(crate::x11::X11NativeExtension::Shape))).await?
        else { return Err(wrong_reply()); };
        for child in self.tree(self.root).await?.children.into_iter().rev() {
            if Some(child.id()) == ignore { continue; }
            let Some((mut lx, mut ly)) = self.mapped_child(child, x, y, false).await? else { continue };
            if let Some(v) = version { if !self.within_shapes(child, lx, ly, v).await? { continue; } }
            let mut cand = child;
            loop {
                if self.has_wm_state(cand, wm_state).await? { return Ok(cand); }
                let mut next = None;
                for gc in self.tree(cand).await?.children.into_iter().rev() {
                    if let Some(pt) = self.mapped_child(gc, lx, ly, true).await? { next = Some((gc, pt)); break; }
                }
                let Some((gc, (nx, ny))) = next else { return Ok(child); };
                (cand, lx, ly) = (gc, nx, ny);
            }
        }
        Ok(self.root)
    }
}

pub async fn drag_find_window_for_screen(
    context: &GdkDragContext, drag_window: Option<&GdkWindow>, screen: &crate::gdk_desktop::GdkNativeScreen, x_root: i32, y_root: i32,
) -> Result<(Option<X11PeerWindow>, GdkDragProtocol), ToolkitError> {
    let display = context.0.source.get_display();
    if screen.get_display() != display || drag_window.is_some_and(|w| w.get_display() != display) {
        return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: display mismatch"));
    }
    let check = || display.ensure_open().map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: desktop: {e:?}")));
    let picker = DragWindowPicker { worker: &context.0.worker, root: screen.get_root_window(), check: &check };
    let client = picker.client_window_at(drag_window.map(|w| w.native_window().id()), x_root, y_root).await?;
    let repeated = {
        let mut s = context.0.state.borrow_mut();
        let rep = s.find_client == Some(client);
        s.find_client = Some(client);
        rep.then_some((s.destination, s.protocol))
    };
    if let Some(cur) = repeated { return Ok(cur); }
    let info = resolve_drag_protocol(&context.0.source.native_display(), client).await?;
    Ok(match info.protocol { GdkDragProtocol::None => (None, GdkDragProtocol::None), p => (Some(client), p) })
}

struct DragManagedController(std::rc::Weak<DragManagedSession>);
impl crate::event_controller::EventControllerClass for DragManagedController {
    fn handle_event(&self, _c: &crate::event_controller::EventController, event: &crate::gdk_event::GdkEvent) -> Result<bool, crate::event_controller::ControllerError> {
        use crate::gdk_event::{GdkEventPayload, GdkEventType};
        let Some(session) = self.0.upgrade() else { return Ok(false); };
        let Some(owner) = session.current() else { session.retire(); return Ok(false); };
        if event.get_window().as_ref() != Some(session.binding.window.window())
            || event.get_screen().is_some_and(|s| s != session.binding.screen)
            || event.get_seat().is_some_and(|s| s != session.seat)
        { return Ok(false); }
        let device = event.get_device();
        let from_ptr = device.as_ref() == Some(&session.pointer);
        let time = event.get_time();
        let input = match (event.get_event_type(), event.payload()) {
            (GdkEventType::MotionNotify, GdkEventPayload::Motion { pointer, .. }) if from_ptr => {
                let pt = pointer.root;
                let range = f64::from(i16::MIN)..=f64::from(i16::MAX);
                if !range.contains(&pt.x) || !range.contains(&pt.y) { return Ok(false); }
                DragManagedInput::Motion { x: pt.x as i32, y: pt.y as i32, state: pointer.state, time }
            }
            (GdkEventType::ButtonRelease, _) if from_ptr => DragManagedInput::Terminal { reason: None, time },
            (kind @ (GdkEventType::KeyPress | GdkEventType::KeyRelease), GdkEventPayload::Key { keyval, state, .. })
                if device.as_ref() == Some(&session.keyboard) =>
            {
                let press = kind == GdkEventType::KeyPress;
                match *keyval {
                    MANAGED_ESCAPE if press => DragManagedInput::Terminal { reason: Some(GdkDragCancelReason::User), time },
                    MANAGED_SPACE | MANAGED_RETURN | MANAGED_ISO_ENTER | MANAGED_KP_ENTER | MANAGED_KP_SPACE if press => {
                        DragManagedInput::Terminal { reason: None, time }
                    }
                    kv => DragManagedInput::Key { keyval: kv, press, state: *state, time },
                }
            }
            (GdkEventType::GrabBroken, GdkEventPayload::GrabBroken { implicit, grab_window, .. }) if from_ptr => {
                let ours = grab_window.as_ref().is_some_and(|w| {
                    w == session.binding.window.window()
                        || owner.get_drag_window().is_some_and(|i| w.display() == &i.get_display() && w.native_id() == u64::from(i.native_window().id()))
                });
                if *implicit || ours { return Ok(false); }
                DragManagedInput::Terminal { reason: Some(GdkDragCancelReason::Error), time }
            }
            _ => return Ok(false),
        };
        session.enqueue(input);
        Ok(true)
    }
    fn reset(&self, _c: &crate::event_controller::EventController) -> Result<(), crate::event_controller::ControllerError> {
        if let Some(s) = self.0.upgrade() { s.retire(); }
        Ok(())
    }
}

impl GdkDragContext {
    fn retire_managed(&self) {
        if let Some(s) = self.0.managed.borrow_mut().take() { s.retire(); }
        #[cfg(target_os = "linux")]
        if let Some(m) = self.0.wayland_managed.borrow_mut().take() { m.retire(); }
    }

    #[cfg(target_os = "linux")]
    fn close_wayland_send_queue(&self) {
        if let Some(q) = self.0.wayland_send_queue.borrow_mut().take() {
            q.close();
        }
    }

    pub fn request_managed_cancel(&self, reason: GdkDragCancelReason, time: u32) -> bool {
        self.0.managed.borrow().clone().is_some_and(|s| s.request_cancel(reason, time))
    }

    pub async fn manage_dnd(&self, ipc_window: &GdkWindow, actions: GdkDragActions) -> Result<bool, ToolkitError> {
        if self.0.managed.borrow().is_some() { return Ok(false); }
        #[cfg(target_os = "linux")]
        if self.0.wayland_managed.borrow().is_some() { return Ok(false); }
        if !ipc_window.shares_object_with(&self.0.source) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: display mismatch"));
        }
        #[cfg(target_os = "linux")]
        if self.0.worker.is_wayland() {
            return self.manage_wayland_source(actions).await;
        }
        let native = self.0.event_binding.borrow().as_ref()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?
            .native.upgrade().ok_or_else(invalid_state)?;
        let keymap = crate::gdk_keymap::GdkKeymap::get_for_display(&native).await
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: keymap: {e:?}")))?;
        self.load_theme_action_cursors();
        self.manage_native_core(&keymap, actions).await
    }

    #[cfg(target_os = "linux")]
    async fn manage_wayland_source(&self, actions: GdkDragActions) -> Result<bool, ToolkitError> {
        self.require_dragging()?;
        let runtime = self
            .0
            .event_binding
            .borrow()
            .as_ref()
            .and_then(|b| b.runtime.upgrade())
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        let dnd = self
            .0
            .worker
            .wayland_dnd()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: wayland dnd unavailable"))?;
        self.0.actions.set(actions);
        self.0.state.borrow_mut().protocol = GdkDragProtocol::Wayland;

        let event_queue = WaylandAsyncQueue::new();
        let push_events = std::sync::Arc::clone(&event_queue);
        let listener_id = dnd.add_event_listener(std::sync::Arc::new(move |event| {
            if matches!(
                event,
                crate::wayland::WaylandDndEvent::SourceTarget { .. }
                    | crate::wayland::WaylandDndEvent::SourceAction { .. }
                    | crate::wayland::WaylandDndEvent::SourceDropPerformed
                    | crate::wayland::WaylandDndEvent::SourceFinished
                    | crate::wayland::WaylandDndEvent::SourceCancelled
            ) {
                push_events.push(event);
            }
        }));
        let managed = Rc::new(WaylandManagedSource {
            worker: self.0.worker.clone(),
            listener_id: Cell::new(Some(listener_id)),
            events: std::sync::Arc::clone(&event_queue),
        });
        *self.0.wayland_managed.borrow_mut() = Some(managed);

        let ui_ctx = runtime.context();
        if let Some(send_queue) = self.0.wayland_send_queue.borrow().clone() {
            let weak_ctx = self.downgrade();
            ui_ctx.spawn_local(async move {
                while let Some((mime, write_stream)) = send_queue.next().await {
                    let Some(ctx) = weak_ctx.upgrade() else { break; };
                    if !matches!(ctx.phase(), GdkDragPhase::Dragging | GdkDragPhase::DropSent) {
                        continue;
                    }
                    let target = ctx
                        .0
                        .offers
                        .iter()
                        .find(|o| o.value.target().as_str() == mime)
                        .map(|o| o.value.target().clone())
                        .or_else(|| {
                            crate::gdk_values::GdkAtomTable::new()
                                .intern(&mime, false)
                                .ok()
                        });
                    let Some(target) = target else { continue; };
                    let time = ctx.0.start_time.get();
                    if let Ok(Some(payload)) =
                        ctx.invoke_provider(&GdkDragSelectionRequest::Data { target, time })
                    {
                        let bytes = payload.data.encoded().to_vec();
                        write_stream
                            .pump_from_reader_background(Box::new(std::io::Cursor::new(bytes)))
                            .detach();
                    }
                }
            });
        }

        let weak_ctx = self.downgrade();
        ui_ctx.spawn_local(async move {
            while let Some(event) = event_queue.next().await {
                let Some(ctx) = weak_ctx.upgrade() else { break; };
                match event {
                    crate::wayland::WaylandDndEvent::SourceAction { action } => {
                        let selected = wayland_action_to_gdk(action);
                        let changed = {
                            let mut s = ctx.0.state.borrow_mut();
                            let prev = s.selected;
                            s.selected = selected;
                            prev != selected
                        };
                        if changed {
                            ctx.0.action_changed.emit(&selected);
                        }
                    }
                    crate::wayland::WaylandDndEvent::SourceDropPerformed => {
                        let mut s = ctx.0.state.borrow_mut();
                        if s.phase == GdkDragPhase::Dragging {
                            s.phase = GdkDragPhase::DropSent;
                            s.succeeded = Some(true);
                        }
                    }
                    crate::wayland::WaylandDndEvent::SourceFinished => {
                        if ctx.get_selected_action() == Some(GdkDragAction::Move)
                            && ctx.0.provider.is_some()
                        {
                            let time = ctx.0.start_time.get();
                            let _ = ctx.invoke_provider(&GdkDragSelectionRequest::Delete { time });
                        }
                        {
                            let mut s = ctx.0.state.borrow_mut();
                            s.phase = GdkDragPhase::Finished;
                            s.succeeded = Some(true);
                        }
                        ctx.0.finished.emit(&true);
                        ctx.drop_done(true).await;
                        ctx.retire_managed();
                        ctx.close_wayland_send_queue();
                        break;
                    }
                    crate::wayland::WaylandDndEvent::SourceCancelled => {
                        if ctx.phase() != GdkDragPhase::Finished {
                            {
                                let mut s = ctx.0.state.borrow_mut();
                                s.phase = GdkDragPhase::Cancelled;
                                s.succeeded = Some(false);
                            }
                            ctx.0.cancel.emit(&GdkDragCancelReason::User);
                            ctx.drop_done(false).await;
                            ctx.retire_managed();
                            ctx.close_wayland_send_queue();
                        }
                        break;
                    }
                    _ => {}
                }
            }
        });
        Ok(true)
    }

    async fn manage_native_core(&self, keymap: &crate::gdk_keymap::GdkKeymap, actions: GdkDragActions) -> Result<bool, ToolkitError> {
        self.require_dragging()?;
        if self.0.managed.borrow().is_some() { return Err(invalid_state()); }
        let binding = self.0.event_binding.borrow().clone().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        let native = binding.native.upgrade().ok_or_else(invalid_state)?;
        let widget = binding.widget.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"))?;
        if !native.worker().shares_connection_with(&self.0.worker) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: event queue unavailable"));
        }
        let (pointer, keyboard) = (self.get_device(), native.native_core_keyboard());
        let seat = native.get_default_seat().ok_or_else(invalid_state)?;
        if !pointer.core_pair_authority() || !keyboard.core_pair_authority()
            || pointer != native.native_core_pointer()
            || seat.get_pointer().as_ref() != Some(&pointer) || seat.get_keyboard().as_ref() != Some(&keyboard)
            || pointer.get_seat().as_ref() != Some(&seat) || keyboard.get_seat().as_ref() != Some(&seat)
        { return Err(invalid_state()); }
        let mut keys = Vec::new();
        for (kv, modifiers) in MANAGED_KEYS {
            if let Some(e) = keymap.get_entries_for_keyval(kv).first() {
                let key = crate::x11::drag_grab::X11DragKey { keycode: u8::try_from(e.keycode).map_err(|_| invalid_state())?, modifiers };
                if !keys.contains(&key) { keys.push(key); }
            }
        }
        let pointer_input = match native.client_master_device(&pointer) {
            Some(m) => match execute(&self.0.worker, X11Operation::QueryInputDetails(m)).await? {
                X11OperationResult::InputDetails(d) if d.id == m => Some(d),
                _ => return Err(wrong_reply()),
            },
            None => None,
        };
        let display = native.identity();
        let pointer_change = display.begin_grab_change(&pointer).map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: desktop: {e:?}")))?;
        let keyboard_change = match display.begin_grab_change(&keyboard) {
            Ok(c) => c,
            Err(e) => { pointer_change.refused(); return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: desktop: {e:?}"))); }
        };
        let X11OperationResult::DragGrabAcquired(acquired) = execute(&self.0.worker, X11Operation::AcquireDragGrab {
            window: self.0.source.native_window(), root: binding.root, keys, pointer_input,
        }).await? else { return Err(wrong_reply()); };
        let released = acquired.lease.is_none();
        for (change, obs) in [(&pointer_change, acquired.pointer), (&keyboard_change, acquired.keyboard)] {
            match obs {
                Some(o) if o.status == crate::x11::X11CoreGrabStatus::Success => {
                    change.grab(u64::from(self.0.source_peer.id()), false, 0, Some(o.request), Some(self.0.source.downgrade()));
                    if released { change.release(None); }
                }
                _ => change.refused(),
            }
        }
        let Some(lease) = acquired.lease.filter(|_| acquired.accepted()) else { return Ok(false); };
        let session = Rc::new(DragManagedSession {
            owner: self.downgrade(), binding, seat, keyboard, pointer, worker: self.0.worker.clone(),
            lease: Cell::new(Some(lease)), acquired, controller: RefCell::new(None), task: Cell::new(None),
            active: Cell::new(true), terminal_pending: Cell::new(false), urgent_cancel: Cell::new(None),
            pumping: Cell::new(false), cursor_dirty: Cell::new(true), cursor_scale: Cell::new(None),
            output_handler: RefCell::new(None), cursor_settings_handler: RefCell::new(None),
            output_monitors: RefCell::new(Vec::new()), pending: RefCell::new(VecDeque::new()),
            latest_motion: Cell::new(None), allowed: actions,
        });
        self.0.actions.set(actions);
        self.0.state.borrow_mut().protocol = GdkDragProtocol::Xdnd;
        self.position_icon(true).await?;
        use crate::gdk_event::GdkEventMask as M;
        let mask = M::BUTTON_RELEASE.union(M::POINTER_MOTION).union(M::KEY_PRESS).union(M::KEY_RELEASE);
        let ctrl = crate::event_controller::EventController::with_class_mask(&widget, Rc::new(DragManagedController(Rc::downgrade(&session))), mask)
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: controller: {e:?}")))?;
        *session.controller.borrow_mut() = Some(ctrl.clone());
        ctrl.set_propagation_phase(crate::event_controller::PropagationPhase::Target)
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: controller: {e:?}")))?;
        if session.current().is_none() { return Err(invalid_state()); }
        *self.0.managed.borrow_mut() = Some(session.clone());
        session.observe_outputs();
        session.ensure_pump();
        Ok(true)
    }

    fn load_theme_action_cursors(&self) {
        let (display, scale, theme) = (self.0.source.get_display(), self.0.source.get_scale_factor(), crate::gdk_desktop::GdkCursorTheme::default());
        for (slot, name) in self.0.action_cursors.borrow_mut().iter_mut().zip(MANAGED_CURSOR_NAMES) {
            if slot.is_none() {
                *slot = crate::gdk_desktop::GdkCursor::new_from_name(&display, name, &theme).ok().filter(|c| c.native_image_at_scale(scale).is_ok());
            }
        }
    }

    pub(crate) fn queue_managed_motion(&self, x: i32, y: i32, state: u32, time: u32) -> bool {
        let Some(s) = self.0.managed.borrow().clone().filter(|s| s.current().is_some()) else { return false; };
        s.enqueue(DragManagedInput::Motion { x, y, state, time });
        true
    }

    pub(crate) fn set_start_point(&self, x: i32, y: i32, time: u32) {
        let mut s = self.0.state.borrow_mut();
        s.start_position = Some((x, y));
        s.last_position = Some((x, y, time));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkDropPhase { Entered, Positioned, Dropped, Left, Finished }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GdkDropObservation {
    pub phase: GdkDropPhase,
    pub root_position: Option<[i16; 2]>,
    pub time: u32,
    pub suggested: Option<GdkDragAction>,
}

#[doc(hidden)]
pub struct DropDestinationInner {
    destination: GdkWindow,
    worker: X11Worker,
    source: X11PeerWindow,
    local_source: Option<WeakGdkDragContext>,
    atoms: BTreeMap<&'static str, X11Atom>,
    targets: Vec<X11Atom>,
    target_names: Vec<GdkAtom>,
    version: u32,
    wayland_serial: Cell<Option<u32>>,
    wayland_actions: Cell<u32>,
    wayland_position: Cell<Option<(f64, f64)>>,
    wayland_accepted_mime: RefCell<Option<String>>,
    observation: Cell<GdkDropObservation>,
    selected: Cell<Option<GdkDragAction>>,
}

#[derive(Clone)]
pub struct GdkDropContext(Rc<DropDestinationInner>);

crate::impl_rc_handle!(GdkDropContext => DropDestinationInner);
pub type WeakGdkDropContext = crate::handle::WeakHandle<GdkDropContext>;

impl GdkDropContext {
    async fn from_enter_inner(destination: &GdkWindow, event: &X11Event, local_source: Option<&GdkDragContext>) -> Result<Self, ToolkitError> {
        destination.ensure_native().map_err(werr)?;
        let (window, msg, words) = drop_message(event).ok_or_else(wrong_reply)?;
        if window != destination.native_window().id() || words[0] == 0 { return Err(invalid_offer()); }
        let version = words[1] >> XDND_VERSION_SHIFT;
        if version < XDND_MIN_VERSION { return Err(invalid_offer()); }
        let worker = destination.native_display().worker();
        let atoms = intern_drag_atoms(&worker).await?;
        if msg != atoms["XdndEnter"].id() { return Err(wrong_reply()); }
        let source = drag_peer(&worker, words[0]).await?;
        match local_source {
            Some(local) => drop_local_source_current(local, destination, source, &worker)?,
            None if destination.native_display().lookup_native_window(source.id()).is_some() => return Err(invalid_state()),
            None => {}
        }
        match execute(&worker, X11Operation::Desktop(X11DesktopOperation::PeerAttributes { window: source })).await? {
            X11OperationResult::Desktop(X11DesktopResult::Attributes(a)) if !a.input_only => {}
            _ => return Err(wrong_reply()),
        }
        let ids = if words[1] & XDND_MORE_TARGETS != 0 {
            let atom_type = atom_from_id(&worker, PREDEFINED_ATOM).await?;
            match native(&worker, X11NativeDesktopOperation::PropertyGet {
                window: source, property: atoms["XdndTypeList"], expected_type: Some(atom_type),
                offset: 0, length: XDND_TYPE_LIST_WORDS, delete: false,
            }).await? {
                X11NativeDesktopResult::Property(p) if p.property_type == Some(atom_type) && p.format == XDND_MESSAGE_FORMAT && p.bytes_after == 0 => {
                    p.data.ok_or_else(invalid_offer)?.encoded().chunks_exact(4)
                        .map(|w| u32::from_le_bytes(w.try_into().expect("four-byte word"))).collect()
                }
                _ => return Err(invalid_offer()),
            }
        } else {
            words[2..].iter().copied().filter(|id| *id != 0).collect::<Vec<_>>()
        };
        let (mut targets, mut target_names, mut names) = (Vec::with_capacity(ids.len()), Vec::with_capacity(ids.len()), crate::gdk_values::GdkAtomTable::new());
        for id in ids {
            if id == 0 { return Err(invalid_offer()); }
            targets.push(atom_from_id(&worker, id).await?);
            let X11OperationResult::AtomName(name) = execute(&worker, X11Operation::AtomNameId(id)).await? else { return Err(wrong_reply()); };
            let name = std::str::from_utf8(name.as_bytes()).map_err(|_| invalid_offer())?;
            target_names.push(names.intern(name, false).map_err(|_| invalid_offer())?);
        }
        destination.ensure_native().map_err(werr)?;
        if let Some(local) = local_source { drop_local_source_current(local, destination, source, &worker)?; }
        Ok(Self(Rc::new(DropDestinationInner {
            destination: destination.clone(), worker, source, local_source: local_source.map(GdkDragContext::downgrade),
            atoms, targets, target_names, version,
            wayland_serial: Cell::new(None), wayland_actions: Cell::new(0),
            wayland_position: Cell::new(None), wayland_accepted_mime: RefCell::new(None),
            observation: Cell::new(GdkDropObservation { phase: GdkDropPhase::Entered, root_position: None, time: 0, suggested: None }),
            selected: Cell::new(None),
        })))
    }

    #[cfg(target_os = "linux")]
    pub async fn from_wayland_enter(
        destination: &GdkWindow,
        serial: u32,
        mimes: &[String],
        source_actions: u32,
        selected_action: u32,
    ) -> Result<Self, ToolkitError> {
        destination.ensure_native().map_err(werr)?;
        let worker = destination.native_display().worker();
        let atoms = intern_drag_atoms(&worker).await?;
        let source = drag_peer(&worker, destination.native_window().id()).await?;
        let mut names = crate::gdk_values::GdkAtomTable::new();
        let mut targets = Vec::with_capacity(mimes.len());
        let mut target_names = Vec::with_capacity(mimes.len());
        for mime in mimes {
            targets.push(intern(&worker, mime).await?);
            target_names.push(names.intern(mime, false).map_err(|_| invalid_offer())?);
        }
        let effective_source_actions = if source_actions == 0 && selected_action == 0 {
            WL_DND_COPY_BIT
        } else {
            source_actions | selected_action
        };
        let suggested = wayland_action_to_gdk(selected_action)
            .or_else(|| {
                let actions = wayland_actions_to_gdk(effective_source_actions);
                GdkDragAction::ALL.into_iter().find(|a| actions.contains(*a))
            });
        Ok(Self(Rc::new(DropDestinationInner {
            destination: destination.clone(),
            worker,
            source,
            local_source: None,
            atoms,
            targets,
            target_names,
            version: XDND_VERSION,
            wayland_serial: Cell::new(Some(serial)),
            wayland_actions: Cell::new(effective_source_actions),
            wayland_position: Cell::new(None),
            wayland_accepted_mime: RefCell::new(None),
            observation: Cell::new(GdkDropObservation {
                phase: GdkDropPhase::Entered,
                root_position: None,
                time: 0,
                suggested,
            }),
            selected: Cell::new(wayland_action_to_gdk(selected_action)),
        })))
    }

    #[cfg(target_os = "linux")]
    pub fn observe_wayland_event(
        &self,
        event: &crate::wayland::WaylandDndEvent,
    ) -> Result<Option<GdkDropObservation>, ToolkitError> {
        self.0.destination.ensure_native().map_err(werr)?;
        let win_id = self.0.destination.native_window().id();
        let mut obs = self.observation();
        if matches!(obs.phase, GdkDropPhase::Finished | GdkDropPhase::Left) {
            return Ok(None);
        }
        match event {
            crate::wayland::WaylandDndEvent::Motion { window_id, time_ms, x, y }
                if *window_id == win_id && obs.phase != GdkDropPhase::Dropped =>
            {
                obs.phase = GdkDropPhase::Positioned;
                obs.root_position = Some([x.round() as i16, y.round() as i16]);
                obs.time = *time_ms;
                self.0.wayland_position.set(Some((*x, *y)));
            }
            crate::wayland::WaylandDndEvent::Drop { window_id }
                if *window_id == win_id && obs.phase != GdkDropPhase::Dropped =>
            {
                obs.phase = GdkDropPhase::Dropped;
            }
            crate::wayland::WaylandDndEvent::Leave { window_id }
                if *window_id == win_id && obs.phase != GdkDropPhase::Dropped =>
            {
                obs.phase = GdkDropPhase::Left;
                self.0.selected.set(None);
            }
            _ => return Ok(None),
        }
        self.0.observation.set(obs);
        Ok(Some(obs))
    }

    pub fn is_wayland(&self) -> bool { self.0.wayland_serial.get().is_some() }
    pub fn wayland_position(&self) -> Option<(f64, f64)> { self.0.wayland_position.get() }
    pub fn set_wayland_position(&self, x: f64, y: f64) { self.0.wayland_position.set(Some((x, y))); }
    pub fn wayland_accepted_mime(&self) -> Option<String> { self.0.wayland_accepted_mime.borrow().clone() }
    pub fn set_wayland_accepted_mime(&self, mime: Option<&str>) {
        self.0.wayland_accepted_mime.replace(mime.map(str::to_owned));
    }

    pub fn downgrade(&self) -> WeakGdkDropContext { crate::handle::RcHandle::downgrade(self) }
    pub fn get_source_window(&self) -> X11PeerWindow { self.0.source }
    pub fn get_dest_window(&self) -> GdkWindow { self.0.destination.clone() }
    pub fn version(&self) -> u32 { self.0.version }
    pub fn targets(&self) -> &[X11Atom] { &self.0.targets }
    pub fn list_targets(&self) -> Vec<GdkAtom> { self.0.target_names.clone() }
    pub fn local_source(&self) -> Option<GdkDragContext> { self.0.local_source.as_ref()?.upgrade() }
    pub fn same_context(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn get_actions(&self) -> GdkDragActions {
        if self.0.wayland_serial.get().is_some() {
            return wayland_actions_to_gdk(self.0.wayland_actions.get());
        }
        self.local_source().map_or_else(|| GdkDragActions::new(self.0.observation.get().suggested), |s| s.get_actions())
    }
    pub fn get_suggested_action(&self) -> Option<GdkDragAction> { self.0.observation.get().suggested }
    pub fn get_selected_action(&self) -> Option<GdkDragAction> { self.0.selected.get() }
    pub fn observation(&self) -> GdkDropObservation { self.0.observation.get() }

    pub fn observe_event(&self, event: &X11Event) -> Result<Option<GdkDropObservation>, ToolkitError> {
        self.0.destination.ensure_native().map_err(werr)?;
        let Some((window, msg, words)) = drop_message(event) else { return Ok(None); };
        if window != self.0.destination.native_window().id() || words[0] != self.0.source.id() { return Ok(None); }
        let mut obs = self.observation();
        if matches!(obs.phase, GdkDropPhase::Finished | GdkDropPhase::Left) { return Ok(None); }
        let dropped = obs.phase == GdkDropPhase::Dropped;
        if msg == self.0.atoms["XdndPosition"].id() && !dropped {
            obs.phase = GdkDropPhase::Positioned;
            obs.root_position = Some([(words[2] >> XDND_COORDINATE_SHIFT) as u16 as i16, words[2] as u16 as i16]);
            obs.time = words[3];
            obs.suggested = if words[4] == self.0.atoms["XdndActionPrivate"].id() {
                Some(GdkDragAction::Copy)
            } else {
                GdkDragAction::ALL.into_iter().find(|a| self.0.atoms[a.atom_name()].id() == words[4])
            };
        } else if msg == self.0.atoms["XdndDrop"].id() && !dropped {
            obs.phase = GdkDropPhase::Dropped;
            obs.time = words[2];
        } else if msg == self.0.atoms["XdndLeave"].id() {
            obs.phase = GdkDropPhase::Left;
            self.0.selected.set(None);
        } else { return Ok(None); }
        self.0.observation.set(obs);
        Ok(Some(obs))
    }

    pub async fn drag_status(&self, action: Option<GdkDragAction>, _time: u32) -> Result<(), ToolkitError> {
        self.0.destination.ensure_native().map_err(werr)?;
        if !matches!(self.0.observation.get().phase, GdkDropPhase::Entered | GdkDropPhase::Positioned) { return Err(invalid_state()); }
        self.0.selected.set(action);
        #[cfg(target_os = "linux")]
        if let (Some(serial), Some(dnd)) = (self.0.wayland_serial.get(), self.0.worker.wayland_dnd()) {
            let mime = match action {
                Some(_) => self
                    .0
                    .wayland_accepted_mime
                    .borrow()
                    .clone()
                    .or_else(|| self.0.target_names.first().map(|a| a.as_str().to_owned())),
                None => {
                    self.0.wayland_accepted_mime.replace(None);
                    None
                }
            };
            dnd.accept_offer(serial, mime);
            let wl_act = action.map_or(0, |a| gdk_actions_to_wayland(GdkDragActions::new([a])));
            dnd.set_offer_actions(wl_act, wl_act);
            let _ = execute(&self.0.worker, X11Operation::Synchronize).await;
            return Ok(());
        }
        let flags = if action.is_some() { XDND_ACCEPT | XDND_WANTS_POSITION } else { 0 };
        let atom = match action { Some(GdkDragAction::Private) | None => 0, Some(a) => self.0.atoms[a.atom_name()].id() };
        self.send_reply("XdndStatus", [self.0.destination.native_window().id(), flags, 0, 0, atom]).await
    }

    pub async fn drop_finish(&self, success: bool, _time: u32) -> Result<(), ToolkitError> {
        self.0.destination.get_display().ensure_open().map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: desktop: {e:?}")))?;
        if self.0.observation.get().phase != GdkDropPhase::Dropped { return Err(invalid_state()); }
        #[cfg(target_os = "linux")]
        if self.0.wayland_serial.get().is_some()
            && let Some(dnd) = self.0.worker.wayland_dnd()
        {
            dnd.finish_offer(success);
            let _ = execute(&self.0.worker, X11Operation::Synchronize).await;
            let mut obs = self.observation();
            obs.phase = GdkDropPhase::Finished;
            self.0.observation.set(obs);
            return Ok(());
        }
        let action = if success { match self.0.selected.get() { Some(GdkDragAction::Private) | None => 0, Some(a) => self.0.atoms[a.atom_name()].id() } } else { 0 };
        self.send_reply("XdndFinished", [self.0.destination.native_window().id(), u32::from(success), action, 0, 0]).await?;
        let mut obs = self.observation();
        obs.phase = GdkDropPhase::Finished;
        self.0.observation.set(obs);
        Ok(())
    }

    async fn send_reply(&self, name: &'static str, payload: [u32; XDND_MESSAGE_WORDS]) -> Result<(), ToolkitError> {
        self.0.destination.get_display().ensure_open().map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: desktop: {e:?}")))?;
        let message_type = self.0.atoms[name];
        let Some(local) = &self.0.local_source else {
            send_client_message(&self.0.worker, self.0.source, self.0.source, message_type, payload).await?;
            return Ok(());
        };
        let local = local.upgrade().ok_or_else(invalid_state)?;
        drop_local_source_current(&local, &self.0.destination, self.0.source, &self.0.worker)?;
        let mut data = [0; 4 * XDND_MESSAGE_WORDS];
        for (word, bytes) in payload.iter().zip(data.chunks_exact_mut(4)) { bytes.copy_from_slice(&word.to_le_bytes()); }
        let event = X11Event {
            sequence: None, synthetic: true,
            kind: X11EventKind::ClientMessage { window: self.0.source.id(), message_type: message_type.id(), format: XDND_MESSAGE_FORMAT, data },
        };
        local.handle_event(&event).await?;
        Ok(())
    }

    pub async fn finish(&self, service: &GdkDropSelectionService, success: bool, delete: bool, time: u32) -> Result<(), ToolkitError> {
        if success && delete && !self.is_wayland() {
            if self.0.observation.get().phase != GdkDropPhase::Dropped { return Err(invalid_state()); }
            let target = crate::selection_data::SelectionTarget::new("DELETE").expect("static selection target");
            service.request(self, target, time).await?;
        }
        self.drop_finish(success, time).await
    }
}

#[cfg(target_os = "linux")]
pub async fn accept_wayland_drop_enter(
    window: &GdkWindow,
    serial: u32,
    mimes: &[String],
    source_actions: u32,
    selected_action: u32,
) -> Result<(GdkDropContext, GdkDropSelectionService), ToolkitError> {
    let context = GdkDropContext::from_wayland_enter(
        window,
        serial,
        mimes,
        source_actions,
        selected_action,
    )
    .await?;
    let service = GdkDropSelectionService::for_wayland(&context)?;
    Ok((context, service))
}

pub(crate) async fn accept_drop_enter(window: &GdkWindow, event: &X11Event) -> Result<(GdkDropContext, GdkDropSelectionService), ToolkitError> {
    let (_, _, words) = drop_message(event).ok_or_else(wrong_reply)?;
    let display = window.get_display();
    if let Some(local) = display.local_drag_context(words[0]) {
        let context = GdkDropContext::from_enter_inner(window, event, Some(&local)).await?;
        let service = GdkDropSelectionService::create(&context, None)?;
        return Ok((context, service));
    }
    let context = GdkDropContext::from_enter_inner(window, event, None).await?;
    let name = display.name().to_owned();
    let address = crate::x11::X11Display::parse(&name).map_err(nerr)?;
    let cookie = crate::toolkit_init::xauthority_cookie(&name).map(std::sync::Arc::new);
    let service = GdkDropSelectionService::create(&context, Some(DropSelectionNative {
        address, cookie, socket_timeout: DROP_SELECTION_SOCKET_TIMEOUT,
    }))?;
    Ok((context, service))
}

pub(crate) async fn xdnd_enter_atom(window: &GdkWindow) -> Result<u32, ToolkitError> {
    Ok(intern(&window.native_display().worker(), "XdndEnter").await?.id())
}

pub(crate) fn drop_message_type(window: &GdkWindow, event: &X11Event) -> Option<u32> {
    let (target, message_type, _) = drop_message(event)?;
    (target == window.native_window().id()).then_some(message_type)
}

fn drop_message(event: &X11Event) -> Option<(u32, u32, [u32; XDND_MESSAGE_WORDS])> {
    let X11EventKind::ClientMessage { window, message_type, format: XDND_MESSAGE_FORMAT, data } = &event.kind else { return None; };
    let mut words = [0; XDND_MESSAGE_WORDS];
    for (w, b) in words.iter_mut().zip(data.chunks_exact(4)) { *w = u32::from_le_bytes(b.try_into().ok()?); }
    Some((*window, *message_type, words))
}

pub async fn drag_status(context: &GdkDropContext, action: Option<GdkDragAction>, time: u32) -> Result<(), ToolkitError> {
    context.drag_status(action, time).await
}
pub async fn drop_finish(context: &GdkDropContext, success: bool, time: u32) -> Result<(), ToolkitError> {
    context.drop_finish(success, time).await
}
pub async fn drag_finish(context: &GdkDropContext, service: &GdkDropSelectionService, success: bool, delete: bool, time: u32) -> Result<(), ToolkitError> {
    context.finish(service, success, delete, time).await
}

fn drop_local_source_current(source: &GdkDragContext, dest: &GdkWindow, peer: X11PeerWindow, worker: &X11Worker) -> Result<(), ToolkitError> {
    source.0.source.ensure_native().map_err(werr)?;
    if source.0.source_peer != peer || !source.0.worker.shares_connection_with(worker)
        || source.0.source.get_display() != dest.get_display()
        || source.0.state.borrow().protocol != GdkDragProtocol::Xdnd
        || source.get_dest_window().map(|p| p.id()) != Some(dest.native_window().id())
    { return Err(invalid_state()); }
    Ok(())
}

const DROP_SELECTION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(35);
const DROP_SELECTION_SOCKET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
#[cfg(target_os = "linux")]
const DROP_STREAM_DRAIN_LIMIT_BYTES: usize = 64 * 1024 * 1024;
const DROP_TIME_POLL: std::time::Duration = std::time::Duration::from_millis(10);
const DROP_REQUESTOR_EXTENT: u16 = 1;
const DROP_TIME_PROPERTY: &[u8] = b"_HEX_TOOLKIT_DND_TIME";

#[derive(Clone)]
struct DropSelectionNative {
    address: crate::x11::X11Display,
    cookie: Option<std::sync::Arc<crate::x11::X11Cookie>>,
    socket_timeout: std::time::Duration,
}

struct DropSelectionServiceInner { owner: WeakGdkDropContext, native: Option<DropSelectionNative> }

#[derive(Clone)]
pub struct GdkDropSelectionService(Rc<DropSelectionServiceInner>);

impl GdkDropSelectionService {
    pub fn new(context: &GdkDropContext) -> Result<Self, ToolkitError> {
        if context.is_wayland() || context.0.local_source.is_some() {
            return Self::create(context, None);
        }
        let display = context.0.destination.get_display();
        let name = display.name().to_owned();
        let address = crate::x11::X11Display::parse(&name).map_err(nerr)?;
        let cookie = crate::toolkit_init::xauthority_cookie(&name).map(std::sync::Arc::new);
        Self::create(context, Some(DropSelectionNative {
            address,
            cookie,
            socket_timeout: DROP_SELECTION_SOCKET_TIMEOUT,
        }))
    }

    #[cfg(target_os = "linux")]
    pub fn for_wayland(context: &GdkDropContext) -> Result<Self, ToolkitError> {
        if !context.is_wayland() {
            return Err(invalid_state());
        }
        Self::create(context, None)
    }

    fn create(context: &GdkDropContext, native: Option<DropSelectionNative>) -> Result<Self, ToolkitError> {
        context.0.destination.ensure_native().map_err(werr)?;
        Ok(Self(Rc::new(DropSelectionServiceInner { owner: context.downgrade(), native })))
    }

    #[cfg(target_os = "linux")]
    async fn open_wayland_read_stream(
        context: &GdkDropContext,
        target: &crate::selection_data::SelectionTarget,
    ) -> ToolkitResult<AsyncPipeStream> {
        let dnd = context
            .0
            .worker
            .wayland_dnd()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: wayland dnd unavailable"))?;
        let rx = dnd.receive_offer_stream(target.name().to_owned());
        let _ = execute(&context.0.worker, X11Operation::Synchronize).await;
        crate::concurrency::offload_io(move || rx.recv_timeout(DROP_SELECTION_TIMEOUT))
            .await
            .map_err(|_| ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "gdk drag: stream channel failed"))?
            .map_err(|_| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk drag: wayland offer timed out"))?
    }

    pub async fn request(&self, context: &GdkDropContext, target: crate::selection_data::SelectionTarget, time: u32) -> Result<Option<crate::selection_data::SelectionData>, ToolkitError> {
        if self.0.owner.upgrade().is_none_or(|c| !Rc::ptr_eq(&c.0, &context.0)) { return Err(invalid_state()); }
        context.0.destination.get_display().ensure_open().map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: desktop: {e:?}")))?;
        if matches!(context.0.observation.get().phase, GdkDropPhase::Finished | GdkDropPhase::Left) { return Err(invalid_state()); }
        #[cfg(target_os = "linux")]
        if context.0.wayland_serial.get().is_some() {
            let mut stream = Self::open_wayland_read_stream(context, &target).await?;
            let bytes = crate::concurrency::offload_io(move || {
                stream.read_to_vec_bounded(DROP_STREAM_DRAIN_LIMIT_BYTES, DROP_SELECTION_TIMEOUT)
            })
            .await
            .map_err(|_| ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "gdk drag: stream failed"))??;
            return Ok(Some(drop_selection_data(&target, target.name(), 8, &bytes)?));
        }
        match (&context.0.local_source, &self.0.native) {
            (Some(src), _) => {
                let src = src.upgrade().ok_or_else(invalid_state)?;
                drop_local_source_current(&src, &context.0.destination, context.0.source, &context.0.worker)?;
                if !matches!(src.phase(), GdkDragPhase::Dragging | GdkDragPhase::DropSent) { return Err(invalid_state()); }
                Ok(read_local(&src, &target, time).await.ok())
            }
            (None, Some(cfg)) => read_native(cfg.clone(), &target, time).await,
            (None, None) => Err(invalid_state()),
        }
    }

    pub async fn open_read_stream(
        &self,
        context: &GdkDropContext,
        target: crate::selection_data::SelectionTarget,
        time: u32,
    ) -> ToolkitResult<AsyncPipeStream> {
        if self.0.owner.upgrade().is_none_or(|c| !Rc::ptr_eq(&c.0, &context.0)) {
            return Err(invalid_state());
        }
        context.0.destination.get_display().ensure_open().map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: desktop: {e:?}")))?;
        if matches!(context.0.observation.get().phase, GdkDropPhase::Finished | GdkDropPhase::Left) {
            return Err(invalid_state());
        }
        #[cfg(target_os = "linux")]
        if context.0.wayland_serial.get().is_some() {
            return Self::open_wayland_read_stream(context, &target).await;
        }
        let (reader, writer) = AsyncPipeStream::pipe_pair()?;
        let data = self.request(context, target, time).await?.ok_or_else(invalid_offer)?;
        let bytes = data.data().ok_or_else(invalid_offer)?.to_vec();
        writer
            .pump_from_reader_background(Box::new(std::io::Cursor::new(bytes)))
            .detach();
        Ok(reader)
    }
}

async fn read_local(source: &GdkDragContext, target: &crate::selection_data::SelectionTarget, time: u32) -> Result<crate::selection_data::SelectionData, ToolkitError> {
    if !owns_selection(&source.0.worker, source.get_selection(), source.0.source_peer).await? {
        return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "gdk drag: selection not owned"));
    }
    let name = target.name();
    let offer = source.0.offers.iter().find(|o| o.value.target().as_str() == name);
    let (datatype, data) = match offer.map(|o| &o.value) {
        _ if name == "DELETE" && source.0.provider.is_some() => {
            source.invoke_provider(&GdkDragSelectionRequest::Delete { time })?;
            ("NULL".to_owned(), X11PropertyData::from_bytes(Vec::new()).map_err(nerr)?)
        }
        Some(DragSourceOffer::Ready(o)) => (o.property_type.as_str().to_owned(), o.data.clone()),
        _ if name == "TARGETS" => ("ATOM".to_owned(), X11PropertyData::from_words(source.target_ids()).map_err(nerr)?),
        _ if name == "TIMESTAMP" && source.0.start_time.get() != 0 => {
            ("INTEGER".to_owned(), X11PropertyData::from_words(vec![source.0.start_time.get()]).map_err(nerr)?)
        }
        offer => {
            let t = match offer {
                Some(DragSourceOffer::Deferred(t)) => t.clone(),
                _ => crate::gdk_values::GdkAtomTable::new().intern(name, false).map_err(|_| invalid_offer())?,
            };
            let p = source.invoke_provider(&GdkDragSelectionRequest::Data { target: t, time })?
                .ok_or_else(|| serr("x11 selection: refused"))?;
            (p.property_type.as_str().to_owned(), p.data)
        }
    };
    source.0.source.ensure_native().map_err(werr)?;
    drop_selection_data(target, &datatype, data.format(), data.encoded())
}

async fn read_native(config: DropSelectionNative, target: &crate::selection_data::SelectionTarget, time: u32) -> Result<Option<crate::selection_data::SelectionData>, ToolkitError> {
    use crate::x11_selection::{X11SelectionOperation as Op, X11SelectionReply as Reply};
    use std::sync::atomic::{AtomicU32, Ordering};
    let effective_time = std::sync::Arc::new(AtomicU32::new(time));
    let resolved = effective_time.clone();
    let worker = crate::x11_selection::X11SelectionWorker::with_factory(move || {
        let mut conn = crate::x11::X11Connection::connect(config.address, config.cookie.as_deref(), config.socket_timeout)?;
        let (window, _) = conn.create_window(
            crate::x11::X11WindowGeometry { x: 0, y: 0, width: DROP_REQUESTOR_EXTENT, height: DROP_REQUESTOR_EXTENT },
            crate::x11::X11EventMask::PROPERTY_CHANGED,
        )?;
        if time == 0 { resolved.store(drop_selection_server_time(&mut conn, window, config.socket_timeout)?, Ordering::Release); }
        crate::x11_selection::X11SelectionSession::new(conn, window)
    }).map_err(serr)?;
    let sel_name = X11AtomName::new(GDK_DRAG_SELECTION_NAME.as_bytes().to_vec()).map_err(nerr)?;
    let tgt_name = X11AtomName::new(target.name().as_bytes().to_vec()).map_err(nerr)?;
    let Reply::Atom(selection) = worker.submit(Op::InternAtom(sel_name)).map_err(|e| serr(e.error))?.await.map_err(serr)? else { return Err(wrong_reply()); };
    let Reply::Atom(target_atom) = worker.submit(Op::InternAtom(tgt_name)).map_err(|e| serr(e.error))?.await.map_err(serr)? else { return Err(wrong_reply()); };
    let pending = worker.submit(Op::Read {
        selection, target: target_atom, time_ms: effective_time.load(Ordering::Acquire), timeout: DROP_SELECTION_TIMEOUT,
    }).map_err(|e| serr(e.error))?;
    let converted = async {
        let Reply::Value(val) = pending.await.map_err(serr)? else { return Err(wrong_reply()); };
        let Reply::AtomName(name) = worker.submit(Op::AtomName(val.property_type)).map_err(|e| serr(e.error))?.await.map_err(serr)? else { return Err(wrong_reply()); };
        let datatype = String::from_utf8(name.as_bytes().to_vec()).map_err(|_| invalid_offer())?;
        drop_selection_data(target, &datatype, val.format, &val.bytes)
    };
    Ok(converted.await.ok())
}

fn drop_selection_data(target: &crate::selection_data::SelectionTarget, datatype: &str, format: u8, bytes: &[u8]) -> Result<crate::selection_data::SelectionData, ToolkitError> {
    use crate::selection_data::{SelectionData, SelectionFormat, SelectionTarget};
    let sderr = |e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("gdk drag: selection data: {e:?}"));
    let selection = SelectionTarget::new(GDK_DRAG_SELECTION_NAME).map_err(sderr)?;
    let datatype = SelectionTarget::new(datatype).map_err(sderr)?;
    let format = match format { 8 => SelectionFormat::Bits8, 16 => SelectionFormat::Bits16, 32 => SelectionFormat::Bits32, _ => return Err(invalid_offer()) };
    let mut data = SelectionData::new(selection, target.clone());
    data.set(datatype, format, bytes);
    Ok(data)
}

fn drop_selection_server_time(conn: &mut crate::x11::X11Connection, window: crate::x11::X11Window, timeout: std::time::Duration) -> Result<u32, ToolkitError> {
    let atom = conn.intern_atom(&X11AtomName::new(DROP_TIME_PROPERTY.to_vec())?, false)?.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "missing timestamp atom"))?;
    let integer = conn.intern_atom(&X11AtomName::new(b"INTEGER".to_vec())?, false)?.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "missing integer atom"))?;
    let data = X11PropertyData::from_words(vec![1])?;
    let started = std::time::Instant::now();
    loop {
        let req = conn.change_property(window, atom, integer, &data)?;
        if let Some(e) = conn.synchronize()?.errors.first() {
            return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11 selection: server rejected: {:?}", *e)));
        }
        let mut wrapped = false;
        while started.elapsed() < timeout {
            let rem = timeout.saturating_sub(started.elapsed());
            match conn.poll_message(rem.min(DROP_TIME_POLL))? {
                Some(crate::x11::X11ServerMessage::Event(X11Event {
                    synthetic: false, sequence: Some(seq),
                    kind: X11EventKind::PropertyChanged { window: id, atom: prop, time_ms, state: crate::x11::X11PropertyState::NewValue },
                })) if id == window.id() && prop == atom.id() && seq == req.sequence as u16 => {
                    if time_ms != 0 { return Ok(time_ms); }
                    wrapped = true;
                    break;
                }
                Some(crate::x11::X11ServerMessage::Error(e)) => {
                    return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11 selection: server rejected: {e:?}")));
                }
                _ => {}
            }
        }
        if !wrapped { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11 selection: timed out")); }
    }
}
