//! Bounded FIFO native X11/Wayland worker thread.

#![deny(unsafe_code)]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
#[cfg(target_os = "linux")]
use crate::linux_poll::{PollFd, poll};
use crate::surface::CpuSurface;
use crate::x11::{
    X11Atom, X11AtomName, X11ClientDecoration, X11CloseButtonPolicy, X11Connection, X11Error,
    X11Event, X11EventMask, X11FocusDestination, X11FocusRevert, X11FocusTime, X11GpuProtocol,
    X11GpuProtocolVersion, X11GraphicsContext, X11ImagePosition, X11NormalSizeHints,
    X11PresentEventMask, X11PresentMscSchedule, X11PresentSelection, X11PropertyData, X11Request,
    X11Screen, X11ScreenIccSubscription, X11ServerMessage, X11SyncReport, X11Window,
    X11WindowClass, X11WindowControl, X11WindowGeometry, X11WindowTitle, X11WmInputModel,
};
use crate::x11_keyboard::{
    X11CoreKeymap, X11CoreModifierMap, X11KeyboardMappingRequest, X11ModifierMappingRequest,
};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::future::Future;
#[cfg(target_os = "linux")]
use std::io::{Read as _, Write as _};
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd as _, RawFd};
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const MAX_X11_WORKER_REQUESTS: usize = 8;
pub(crate) const MAX_X11_WORKER_POLL_MESSAGES: usize = 16;
const X11_EVENT_WATCH_INTERVAL: Duration = Duration::from_millis(4);

#[derive(Clone, Copy, Debug)]
enum RetirementResource {
    Window(X11Window),
    WindowMapping(X11Window),
    DragGrab(crate::x11::drag_grab::X11DragGrabLease),
    Cursor(crate::x11::X11CursorLease),
}

impl RetirementResource {
    fn operation(self) -> X11Operation {
        match self {
            Self::Window(w) => X11Operation::Destroy(w),
            Self::WindowMapping(w) => X11Operation::WindowCore { window: w, operation: crate::x11::X11CoreWindowOperation::Unmap },
            Self::DragGrab(l) => X11Operation::RetireDragGrab(l),
            Self::Cursor(c) => X11Operation::RetireCursor(c),
        }
    }
    fn must_close(self, result: &Result<X11OperationResult, X11WorkerError>) -> bool {
        match self {
            Self::WindowMapping(_) => !matches!(result, Ok(X11OperationResult::WindowCore(crate::x11::X11CoreWindowResult::Sent(_)))),
            Self::Cursor(_) => !matches!(result, Ok(X11OperationResult::CursorRetired)),
            Self::Window(_) | Self::DragGrab(_) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11MessagePollStop { NoCompleteMessage, MessageLimit, Failed }

#[derive(Debug)]
pub struct X11MessagePollReport<T = X11ServerMessage> {
    pub maximum: usize,
    pub polls: usize,
    pub messages: Vec<T>,
    pub stop: X11MessagePollStop,
    pub failure: Option<Arc<X11Error>>,
}

pub(crate) type X11ObservedMessagePollReport = X11MessagePollReport<crate::x11::X11ObservedMessage>;

#[derive(Debug)]
pub enum X11Operation {
    ConfigureCursorPolicy(crate::x11::X11CursorPolicy),
    QueryCursorCapabilities,
    CreateCursor(crate::x11::X11CursorImage),
    CreateGlyphCursor(u16),
    CreateAnimatedCursor(Vec<crate::x11::X11CursorAnimationFrame>),
    RetireCursor(crate::x11::X11CursorLease),
    ReplaceCursor { source: crate::x11::X11CursorLease, destination: crate::x11::X11CursorLease },
    InstallOwnedCursor { window: X11Window, cursor: Option<crate::x11::X11CursorLease> },
    QueryInputDevices,
    GrabInputDevice { request: crate::x11::input::X11InputGrabRequest, image: Option<crate::x11::X11CursorImage> },
    UngrabCurrentInputDevice { expected: Arc<crate::x11::input::X11InputDetails>, time: X11FocusTime },
    QueryInputDetails(crate::x11::input::X11InputDeviceId),
    QueryInputTool { device: crate::x11::input::X11InputDeviceId, property: u32, deleted: bool },
    QueryInputPointer { device: crate::x11::input::X11InputDeviceId, window: crate::x11::X11PeerWindow },
    WarpInputPointer {
        device: crate::x11::input::X11InputDeviceId,
        destination: crate::x11::X11PeerWindow,
        position: [crate::x11::input::X11InputCoordinate; 2],
        expected: Option<Arc<crate::x11::input::X11InputDetails>>,
    },
    AcquireDragGrab {
        window: X11Window,
        root: crate::x11::X11PeerWindow,
        keys: Vec<crate::x11::drag_grab::X11DragKey>,
        pointer_input: Option<Arc<crate::x11::input::X11InputDetails>>,
    },
    RetireDragGrab(crate::x11::drag_grab::X11DragGrabLease),
    ChangeDragCursor { lease: crate::x11::drag_grab::X11DragGrabLease, image: crate::x11::X11CursorImage },
    GrabPointerWithCursor { window: X11Window, owner_events: bool, events: u16, time: X11FocusTime, image: crate::x11::X11CursorImage },
    GrabPointerWithCursorConfined {
        window: X11Window, owner_events: bool, events: u16, confine_to: X11Window, time: X11FocusTime, image: crate::x11::X11CursorImage,
    },
    WindowHint { window: X11Window, operation: crate::x11::X11WindowHintOperation },
    Desktop(crate::x11::X11DesktopOperation),
    WindowCore { window: X11Window, operation: crate::x11::X11CoreWindowOperation },
    Create { geometry: X11WindowGeometry, events: X11EventMask },
    CreateOutput { parent: crate::x11::X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask, override_redirect: bool },
    CreateOutputWithVisual {
        parent: crate::x11::X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask, visual: crate::x11::X11Visual, override_redirect: bool,
    },
    CreateChildOutput { parent: X11Window, geometry: X11WindowGeometry, events: X11EventMask },
    CreateChildInput { parent: X11Window, geometry: X11WindowGeometry, events: X11EventMask },
    CreateInput { parent: crate::x11::X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask, override_redirect: bool },
    Map(X11Window),
    Configure { window: X11Window, geometry: X11WindowGeometry },
    Destroy(X11Window),
    Synchronize,
    RequestSerialSnapshot,
    ReadImage { window: crate::x11::X11PeerWindow, rectangle: X11WindowGeometry },
    SetInputFocus { destination: X11FocusDestination, revert_to: X11FocusRevert, time: X11FocusTime },
    GetInputFocus,
    ReadNextMessage,
    ReadObservedMessage,
    PollMessages { maximum: usize },
    PollObservedMessages { maximum: usize },
    KeyboardMapping,
    GetKeyboardMapping(X11KeyboardMappingRequest),
    ModifierMapping,
    GetModifierMapping(X11ModifierMappingRequest),
    QueryGpuProtocol { protocol: X11GpuProtocol, offered: X11GpuProtocolVersion },
    QueryDri3Modifiers { window: X11Window, depth: u8, bits_per_pixel: u8 },
    SelectPresentEvents { window: X11Window, mask: X11PresentEventMask },
    DeselectPresentEvents(X11PresentSelection),
    QueryPresentCapabilities(X11Window),
    NotifyPresentMsc { selection: X11PresentSelection, serial: u32, schedule: X11PresentMscSchedule },
    ReadScreenIccProfile,
    DiscoverOutputs(crate::x11::outputs::X11OutputOptions),
    DiscoverOutputsOnScreen { screen: usize, options: crate::x11::outputs::X11OutputOptions },
    ObserveDesktopSettings { screen: usize },
    WatchOutputs,
    SetOutputScale { output: crate::x11::outputs::X11OutputId, scale: crate::scaling::ScaleFactor },
    ClearOutputScale(crate::x11::outputs::X11OutputId),
    UnwatchOutputs(crate::x11::outputs::X11OutputWatch),
    CurrentOutputWatch,
    ObserveOutputEvent { watch: crate::x11::outputs::X11OutputWatch, event: X11Event },
    SubscribeScreenIccProfile,
    UnsubscribeScreenIccProfile(X11ScreenIccSubscription),
    CurrentScreenIccSubscription,
    ObserveScreenIccEvent { subscription: X11ScreenIccSubscription, event: X11Event },
    InternAtom { name: X11AtomName, only_if_exists: bool },
    AtomNameId(u32),
    ChangeProperty { window: X11Window, property: X11Atom, property_type: X11Atom, data: X11PropertyData },
    SetTitle { window: X11Window, title: X11WindowTitle },
    SetWindowClass { window: X11Window, class: X11WindowClass },
    RegisterDeleteWindow(X11Window),
    DeleteWindowMessage(X11Window),
    ConfigureWmInputModel { window: X11Window, model: X11WmInputModel },
    ConfigureClientDecoration { window: X11Window, policy: X11ClientDecoration },
    ConfigureCloseButton { window: X11Window, policy: X11CloseButtonPolicy },
    ConfigureAcceptFocus { window: X11Window, accept_focus: bool },
    SetNormalSizeHints { window: X11Window, hints: X11NormalSizeHints },
    RequestWindowControl { window: X11Window, action: X11WindowControl },
    CreateGraphicsContext(X11Window),
    FreeGraphicsContext(X11GraphicsContext),
    UploadSurface { window: X11Window, context: X11GraphicsContext, surface: CpuSurface, position: X11ImagePosition },
}

#[derive(Debug)]
pub enum X11OperationResult {
    CursorCapabilities(crate::x11::X11CursorCapabilities),
    CursorPolicyChanged { previous: crate::x11::X11CursorPolicy, current: crate::x11::X11CursorPolicy },
    CursorCreated(crate::x11::X11CursorLease),
    CursorRetired,
    CursorReplaced(bool),
    CursorInstalled,
    InputGrab(crate::x11::input::X11InputGrabObservation),
    InputUngrab(X11Request),
    InputDevices(Arc<crate::x11::input::X11InputDiscovery>),
    InputDetails(Arc<crate::x11::input::X11InputDetails>),
    InputTool(Option<crate::x11::input::X11InputToolReport>),
    InputPointer(crate::x11::input::X11InputPointer),
    InputWarped,
    DragGrabAcquired(Arc<crate::x11::drag_grab::X11DragGrabReport>),
    DragGrabReleased(bool),
    DragCursor(bool),
    PointerCursorGrab(crate::x11::X11CoreGrabObservation),
    WindowHintSet,
    Desktop(crate::x11::X11DesktopResult),
    WindowCore(crate::x11::X11CoreWindowResult),
    Created { window: X11Window, request: X11Request, screen: X11Screen },
    InputWindowCreated { window: X11Window, request: X11Request },
    ChildWindowCreated { window: X11Window, request: X11Request },
    Mapped(X11Request),
    Configured(X11Request),
    Destroyed(X11Request),
    Synchronized(X11SyncReport),
    RequestSerial(crate::x11::X11RequestSerial),
    ImageReadback(Box<Result<CpuSurface, crate::x11::X11ImageReadbackError>>),
    InputFocusSent(X11Request),
    InputFocusObserved(crate::x11::X11FocusState),
    Message(X11ServerMessage),
    ObservedMessage(crate::x11::X11ObservedMessage),
    MessagesPolled(X11MessagePollReport),
    ObservedMessagesPolled(X11ObservedMessagePollReport),
    KeyboardMapped(X11CoreKeymap),
    ModifiersMapped(X11CoreModifierMap),
    GpuProtocolQueried(Option<X11GpuProtocolVersion>),
    Dri3ModifiersQueried(crate::x11::X11Dri3Modifiers),
    PresentEventsSelected(X11PresentSelection),
    PresentEventsDeselected(X11Request),
    PresentMscRequested(X11Request),
    PresentCapabilitiesQueried(crate::x11::X11PresentCapabilities),
    ScreenIccProfileRead(crate::x11::X11ScreenIccState),
    ScreenIccSubscribed { state: crate::x11::X11ScreenIccState, subscription: Option<X11ScreenIccSubscription> },
    ScreenIccUnsubscribed,
    ScreenIccSubscriptionCurrent(Option<X11ScreenIccSubscription>),
    ScreenIccEventObserved(bool),
    OutputsDiscovered(crate::x11::outputs::X11OutputSnapshot),
    DesktopSettings(crate::x11::xsettings::X11DesktopSettings),
    OutputScaleSet,
    OutputWatchInstalled(crate::x11::outputs::X11OutputWatch),
    OutputWatchRemoved,
    OutputWatchCurrent(Option<crate::x11::outputs::X11OutputWatch>),
    OutputEventObserved { event: X11Event, current: bool },
    AtomInterned(Option<X11Atom>),
    AtomName(X11AtomName),
    PropertyChanged(X11Request),
    TitleSet,
    WindowClassSet(X11Request),
    DeleteWindowRegistered(X11Request),
    DeleteWindowSent(X11Request),
    WmInputModelSet,
    ClientDecorationSet(X11Request),
    CloseButtonSet(X11Request),
    AcceptFocusSet(X11Request),
    NormalSizeHintsSet(X11Request),
    WindowControlSent(bool),
    GraphicsContextCreated { context: X11GraphicsContext, request: X11Request },
    GraphicsContextFreed(X11Request),
    /// The first image request of a completed upload, if any.
    SurfaceUploaded(Option<X11Request>),
}

pub(crate) type X11WorkerError = ToolkitError;

#[derive(Debug)]
pub struct X11SubmissionError { pub error: X11WorkerError, pub operation: X11Operation }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11OperationStatus { Queued, Running, Completed, Taken }

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(PoisonError::into_inner) }
fn closed_err() -> X11WorkerError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "x11 worker: closed") }
fn cancelled_err() -> X11WorkerError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "x11 worker: cancelled") }
fn panicked_err() -> X11WorkerError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11 worker: worker panicked") }
fn conn_err(e: Arc<X11Error>) -> X11WorkerError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("x11 worker: connection: {e:?}")) }

struct Completion {
    status: X11OperationStatus,
    result: Option<Result<X11OperationResult, X11WorkerError>>,
    waker: Option<Waker>,
    abandoned: bool,
    queue: Weak<Shared>,
}
type SharedCompletion = Arc<Mutex<Completion>>;

struct Job { id: u64, operation: X11Operation, completion: Option<SharedCompletion>, retirement: Option<RetirementResource> }

struct QueueState {
    next_id: u64,
    queued: VecDeque<Job>,
    unfinished: BTreeMap<u64, SharedCompletion>,
    admission: Vec<Waker>,
}

#[cfg(target_os = "linux")]
fn interrupt_pair() -> Option<(UnixStream, UnixStream)> {
    let p = UnixStream::pair().ok()?;
    p.0.set_nonblocking(true).ok()?;
    p.1.set_nonblocking(true).ok()?;
    Some(p)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EventInboxWatch { Waiting, Ready, Closed }

#[derive(Default)]
struct EventInbox {
    messages: VecDeque<crate::x11::X11ObservedMessage>,
    failure: Option<Arc<X11Error>>,
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn wait_readable(connection: Option<RawFd>, wake: &UnixStream, timeout: Option<Duration>) -> bool {
    const POLLIN: i16 = 1;
    let mut fds = [connection.unwrap_or(-1), wake.as_raw_fd()].map(|fd| PollFd { fd, events: POLLIN, revents: 0 });
    let timeout_ms = match timeout {
        None => -1,
        Some(d) if d.is_zero() => 0,
        Some(d) => d.as_millis().clamp(1, i32::MAX as u128) as std::ffi::c_int,
    };
    // SAFETY: both descriptors are borrowed for the call and the count matches the array.
    let rc = unsafe { poll(fds.as_mut_ptr(), fds.len(), timeout_ms) };
    if rc < 0 { return false; }
    if rc > 0 && fds[1].revents != 0 {
        let mut drained = [0; 64];
        while matches!((&*wake).read(&mut drained), Ok(n) if n == drained.len()) {}
    }
    true
}

struct Shared {
    state: Mutex<QueueState>,
    closing: AtomicBool,
    sender: SyncSender<()>,
    #[cfg(target_os = "linux")]
    interrupt: Option<(UnixStream, UnixStream)>,
    win32_wake: Mutex<Option<crate::win32::Win32WakeHandle>>,
    push_active: AtomicBool,
    event_inbox: Mutex<EventInbox>,
    event_waker: Arc<Mutex<Option<Waker>>>,
}

impl Shared {
    fn new() -> (Arc<Self>, Receiver<()>) {
        let (sender, receiver) = sync_channel(1);
        let shared = Arc::new(Self {
            state: Mutex::new(QueueState { next_id: 0, queued: VecDeque::new(), unfinished: BTreeMap::new(), admission: Vec::new() }),
            closing: AtomicBool::new(false),
            sender,
            #[cfg(target_os = "linux")]
            interrupt: interrupt_pair(),
            win32_wake: Mutex::new(None),
            push_active: AtomicBool::new(false),
            event_inbox: Mutex::new(EventInbox::default()),
            event_waker: Arc::new(Mutex::new(None)),
        });
        (shared, receiver)
    }

    fn push(self: &Arc<Self>, mut state: MutexGuard<'_, QueueState>, operation: X11Operation, retirement: Option<RetirementResource>) -> X11OperationFuture {
        state.next_id += 1;
        let id = state.next_id;
        let completion = Arc::new(Mutex::new(Completion {
            status: X11OperationStatus::Queued, result: None, waker: None, abandoned: false, queue: Arc::downgrade(self),
        }));
        if retirement.is_none() { state.unfinished.insert(id, Arc::clone(&completion)); }
        state.queued.push_back(Job { id, operation, completion: Some(Arc::clone(&completion)), retirement });
        drop(state);
        self.notify();
        X11OperationFuture { id, queue: Arc::downgrade(self), completion, cancel_on_drop: retirement.is_none() }
    }

    fn retire_resource(self: &Arc<Self>, resource: RetirementResource) -> Result<X11DetachedOperation, X11WorkerError> {
        let state = lock(&self.state);
        if self.closing.load(Ordering::Acquire) { return Err(closed_err()); }
        Ok(self.push(state, resource.operation(), Some(resource)).detach())
    }

    fn close(&self) {
        self.closing.store(true, Ordering::Release);
        self.publish_admission();
        self.notify();
    }

    fn wait_for_work(&self, receiver: &Receiver<()>, connection: &NativeConnection) -> bool {
        if let NativeConnection::Win32(c) = connection {
            match receiver.try_recv() {
                Ok(()) => return true,
                Err(TryRecvError::Disconnected) => return false,
                Err(TryRecvError::Empty) => {}
            }
            if self.closing.load(Ordering::Acquire) { return false; }
            let timeout = if self.push_active.load(Ordering::Acquire) {
                X11_EVENT_WATCH_INTERVAL
            } else {
                Duration::from_millis(50)
            };
            c.wait_for_work(timeout);
            return !matches!(receiver.try_recv(), Err(TryRecvError::Disconnected));
        }
        if !self.push_active.load(Ordering::Acquire) { return receiver.recv().is_ok(); }
        #[cfg(not(target_os = "linux"))]
        let _ = connection;
        #[cfg(target_os = "linux")]
        if let Some((wake, _)) = &self.interrupt {
            let (fd, timeout) = match connection {
                NativeConnection::X11(c) => (c.input_descriptor(), None),
                NativeConnection::Wayland(c) => (c.display_fd(), c.next_wait_timeout()),
                NativeConnection::Win32(_) => (None, None),
            };
            match receiver.try_recv() {
                Ok(()) => return true,
                Err(TryRecvError::Disconnected) => return false,
                Err(TryRecvError::Empty) => {}
            }
            if wait_readable(fd, wake, timeout) { return true; }
        }
        !matches!(receiver.recv_timeout(X11_EVENT_WATCH_INTERVAL), Err(RecvTimeoutError::Disconnected))
    }

    fn push_pending_events(&self, connection: &mut NativeConnection) -> (bool, Option<X11WorkerError>) {
        if !self.push_active.load(Ordering::Acquire) { return (false, None); }
        let (messages, failure, more_pending, terminal) = connection.drain_observed_events();
        if messages.is_empty() && failure.is_none() { return (more_pending, None); }
        let terminal_error = terminal.then(|| failure.as_ref().map(|e| conn_err(Arc::clone(e)))).flatten();
        let waker = {
            let mut inbox = lock(&self.event_inbox);
            inbox.messages.extend(messages);
            if inbox.failure.is_none() { inbox.failure = failure; }
            if terminal { self.closing.store(true, Ordering::Release); }
            lock(&self.event_waker).take()
        };
        if let Some(w) = waker { w.wake(); }
        (more_pending, terminal_error)
    }

    fn wake_event_waker(&self) {
        let waker = {
            let _inbox = lock(&self.event_inbox);
            lock(&self.event_waker).take()
        };
        if let Some(w) = waker { w.wake(); }
    }

    fn notify(&self) {
        if self.sender.try_send(()).is_ok() {
            #[cfg(target_os = "linux")]
            if let Some((_, interrupt)) = &self.interrupt { let _ = (&*interrupt).write(&[0]); }
        }
        if let Some(wake) = lock(&self.win32_wake).as_ref() { wake.signal(); }
    }

    fn retire(&self, id: u64) {
        lock(&self.state).unfinished.remove(&id);
        self.publish_admission();
    }

    fn publish_admission(&self) {
        let wakers = {
            let mut state = lock(&self.state);
            if !self.closing.load(Ordering::Acquire) && state.unfinished.len() >= MAX_X11_WORKER_REQUESTS { return; }
            std::mem::take(&mut state.admission)
        };
        for w in wakers { w.wake(); }
    }
}

pub struct X11AdmissionFuture { shared: Weak<Shared> }
impl Future for X11AdmissionFuture {
    type Output = Result<(), ToolkitError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let adm_closed = || Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "x11 admission: closed"));
        let Some(shared) = self.shared.upgrade() else { return Poll::Ready(adm_closed()); };
        let mut state = lock(&shared.state);
        if shared.closing.load(Ordering::Acquire) { return Poll::Ready(adm_closed()); }
        if state.unfinished.len() < MAX_X11_WORKER_REQUESTS { return Poll::Ready(Ok(())); }
        if !state.admission.iter().any(|w| w.will_wake(cx.waker())) { state.admission.push(cx.waker().clone()); }
        Poll::Pending
    }
}

struct WorkerHandle {
    shared: Arc<Shared>,
    thread_id: thread::ThreadId,
    thread: Mutex<Option<crate::concurrency::TaskHandle>>,
    #[cfg(target_os = "linux")]
    wayland_surfaces: Option<crate::wayland::WaylandSurfaceRegistry>,
    #[cfg(target_os = "linux")]
    wayland_clipboard: Option<crate::wayland::WaylandClipboardBridge>,
    #[cfg(target_os = "linux")]
    wayland_dnd: Option<crate::wayland::WaylandDndBridge>,
    win32_surfaces: Option<crate::win32::Win32SurfaceRegistry>,
    win32_clipboard: Option<crate::win32::Win32ClipboardBridge>,
    win32_ime: Option<crate::win32::Win32ImeBridge>,
    win32_dnd: Option<crate::win32::Win32DndBridge>,
    win32_theme_sync: Option<crate::win32::Win32ThemeSyncBridge>,
}
impl Drop for WorkerHandle {
    fn drop(&mut self) { self.shared.close(); }
}

struct NativeFutureWake { ready: Mutex<bool>, changed: std::sync::Condvar }
impl std::task::Wake for NativeFutureWake {
    fn wake(self: Arc<Self>) { self.wake_by_ref(); }
    fn wake_by_ref(self: &Arc<Self>) { *lock(&self.ready) = true; self.changed.notify_one(); }
}

fn created_resource(result: &Result<X11OperationResult, X11WorkerError>) -> Option<RetirementResource> {
    match result {
        Ok(X11OperationResult::Created { window, .. }
            | X11OperationResult::InputWindowCreated { window, .. }
            | X11OperationResult::ChildWindowCreated { window, .. }) => Some(RetirementResource::Window(*window)),
        Ok(X11OperationResult::DragGrabAcquired(r)) => r.lease.map(RetirementResource::DragGrab),
        Ok(X11OperationResult::CursorCreated(c)) => Some(RetirementResource::Cursor(*c)),
        _ => None,
    }
}

fn complete(completion: &SharedCompletion, result: Result<X11OperationResult, X11WorkerError>) {
    let (waker, abandoned) = {
        let mut st = lock(completion);
        if matches!(st.status, X11OperationStatus::Completed | X11OperationStatus::Taken) { return; }
        if st.abandoned {
            st.status = X11OperationStatus::Taken;
            (st.waker.take(), created_resource(&result).map(|r| (r, st.queue.clone())))
        } else {
            st.status = X11OperationStatus::Completed;
            st.result = Some(result);
            (st.waker.take(), None)
        }
    };
    if let Some((res, q)) = abandoned { if let Some(q) = q.upgrade() { let _ = q.retire_resource(res); } }
    if let Some(w) = waker { w.wake(); }
}

fn terminate(shared: &Shared, error: X11WorkerError) {
    {
        let _inbox = lock(&shared.event_inbox);
        shared.closing.store(true, Ordering::Release);
    }
    shared.wake_event_waker();
    let (unfinished, queued) = {
        let mut st = lock(&shared.state);
        (std::mem::take(&mut st.unfinished), std::mem::take(&mut st.queued))
    };
    shared.publish_admission();
    for job in queued { if let Some(c) = &job.completion { complete(c, Err(error.clone())); } }
    for comp in unfinished.into_values() { complete(&comp, Err(error.clone())); }
}

fn execute(c: &mut X11Connection, op: X11Operation) -> (Result<X11OperationResult, X11WorkerError>, bool) {
    if let Err(e) = c.drain_abandoned_composites() { return (Err(conn_err(Arc::new(e))), c.is_closed()); }
    use X11Operation as O;
    use X11OperationResult as R;
    let res = match op {
        O::ConfigureCursorPolicy(current) => Ok(R::CursorPolicyChanged { previous: c.set_cursor_policy(current), current }),
        O::QueryCursorCapabilities => c.cursor_capabilities().map(R::CursorCapabilities),
        O::CreateCursor(img) => c.create_native_cursor(img).map(R::CursorCreated),
        O::CreateGlyphCursor(g) => c.create_native_glyph_cursor(g).map(R::CursorCreated),
        O::CreateAnimatedCursor(fs) => c.create_native_cursor_animation(fs).map(R::CursorCreated),
        O::RetireCursor(cur) => c.retire_native_cursor(cur).map(|()| R::CursorRetired),
        O::ReplaceCursor { source, destination } => c.replace_native_cursor(source, destination).map(R::CursorReplaced),
        O::InstallOwnedCursor { window, cursor } => c.install_owned_window_cursor(window, cursor).map(|()| R::CursorInstalled),
        O::QueryInputDevices => c.query_input_devices().map(|d| R::InputDevices(Arc::new(d))),
        O::GrabInputDevice { request, image } => c.grab_input_device(request, image).map(R::InputGrab),
        O::UngrabCurrentInputDevice { expected, time } => c.ungrab_current_input_device(expected, time).map(R::InputUngrab),
        O::QueryInputDetails(d) => c.query_input_details(d).map(|x| R::InputDetails(Arc::new(x))),
        O::QueryInputTool { device, property, deleted } => c.query_input_tool(device, property, deleted).map(R::InputTool),
        O::QueryInputPointer { device, window } => c.query_input_pointer(device, window).map(R::InputPointer),
        O::WarpInputPointer { device, destination, position, expected } => c.warp_input_pointer(device, destination, position, expected).map(|()| R::InputWarped),
        O::AcquireDragGrab { window, root, keys, pointer_input } => {
            c.supersede_drag_lease();
            c.acquire_drag_grab(window, root, keys, pointer_input).map(|r| R::DragGrabAcquired(Arc::new(r)))
        }
        O::RetireDragGrab(l) => c.retire_drag_grab(l).map(R::DragGrabReleased),
        O::ChangeDragCursor { lease, image } => c.change_drag_cursor(lease, image).map(R::DragCursor),
        O::GrabPointerWithCursor { window, owner_events, events, time, image } => c.grab_pointer_with_cursor(window, owner_events, events, time, image).map(R::PointerCursorGrab),
        O::GrabPointerWithCursorConfined { window, owner_events, events, confine_to, time, image } => c.grab_pointer_with_cursor_confined(window, owner_events, events, Some(confine_to), time, image).map(R::PointerCursorGrab),
        O::WindowHint { window, operation } => c.window_hint_operation(window, operation).map(|()| R::WindowHintSet),
        O::Desktop(op) => c.desktop_operation(op).map(R::Desktop),
        O::WindowCore { window, operation } => c.window_core_operation(window, operation).map(R::WindowCore),
        O::Create { geometry, events } => c.create_window(geometry, events).map(|(window, request)| R::Created { window, request, screen: c.screen() }),
        O::CreateOutput { parent, geometry, events, override_redirect } => c.create_output_window(parent, geometry, events, override_redirect).map(|(window, request, screen)| R::Created { window, request, screen }),
        O::CreateOutputWithVisual { parent, geometry, events, visual, override_redirect } => c.create_output_window_with_visual(parent, geometry, events, visual, override_redirect).map(|(window, request, screen)| R::Created { window, request, screen }),
        O::CreateChildOutput { parent, geometry, events } => c.create_child_output_window(parent, geometry, events).map(|(window, request)| R::ChildWindowCreated { window, request }),
        O::CreateChildInput { parent, geometry, events } => c.create_child_input_window(parent, geometry, events).map(|(window, request)| R::ChildWindowCreated { window, request }),
        O::CreateInput { parent, geometry, events, override_redirect } => c.create_input_window_with_policy(parent, geometry, events, override_redirect).map(|(window, request)| R::InputWindowCreated { window, request }),
        O::Map(w) => c.map_window(w).map(R::Mapped),
        O::Configure { window, geometry } => c.configure_window(window, geometry).map(R::Configured),
        O::Destroy(w) => c.destroy_window(w).map(R::Destroyed),
        O::Synchronize => c.synchronize().map(R::Synchronized),
        O::RequestSerialSnapshot => c.request_serial_snapshot().map(R::RequestSerial),
        O::ReadImage { window, rectangle } => Ok(R::ImageReadback(Box::new(c.read_image(window, rectangle)))),
        O::SetInputFocus { destination, revert_to, time } => c.set_input_focus(destination, revert_to, time).map(R::InputFocusSent),
        O::GetInputFocus => c.get_input_focus().map(R::InputFocusObserved),
        O::ReadNextMessage => c.read_message().map(R::Message),
        O::ReadObservedMessage => c.read_observed_message().map(R::ObservedMessage),
        O::PollObservedMessages { maximum } => poll_messages_with(c, maximum, X11Connection::poll_observed_message).map(R::ObservedMessagesPolled),
        O::PollMessages { maximum } => poll_messages_with(c, maximum, X11Connection::poll_message).map(R::MessagesPolled),
        O::KeyboardMapping => c.keyboard_mapping().map(R::KeyboardMapped),
        O::GetKeyboardMapping(q) => c.get_keyboard_mapping(q).map(R::KeyboardMapped),
        O::ModifierMapping => c.modifier_mapping().map(R::ModifiersMapped),
        O::GetModifierMapping(q) => c.get_modifier_mapping(q).map(R::ModifiersMapped),
        O::QueryGpuProtocol { protocol, offered } => c.query_gpu_protocol(protocol, offered).map(R::GpuProtocolQueried),
        O::QueryDri3Modifiers { window, depth, bits_per_pixel } => c.query_dri3_modifiers(window, depth, bits_per_pixel).map(R::Dri3ModifiersQueried),
        O::SelectPresentEvents { window, mask } => c.select_present_events(window, mask).map(R::PresentEventsSelected),
        O::DeselectPresentEvents(s) => c.deselect_present_events(s).map(R::PresentEventsDeselected),
        O::QueryPresentCapabilities(w) => c.query_present_capabilities(w).map(R::PresentCapabilitiesQueried),
        O::NotifyPresentMsc { selection, serial, schedule } => c.notify_present_msc(selection, serial, schedule).map(R::PresentMscRequested),
        O::DiscoverOutputsOnScreen { screen, options } => c.discover_outputs_for_screen(screen, &options).map(R::OutputsDiscovered),
        O::DiscoverOutputs(o) => c.discover_outputs(&o).map(R::OutputsDiscovered),
        O::SetOutputScale { output, scale } => c.set_output_scale(output, scale).map(|()| R::OutputScaleSet),
        O::ClearOutputScale(o) => c.clear_output_scale(o).map(|()| R::OutputScaleSet),
        O::ObserveDesktopSettings { screen } => Ok(R::DesktopSettings(c.desktop_settings(screen))),
        O::WatchOutputs => c.watch_outputs().map(R::OutputWatchInstalled),
        O::UnwatchOutputs(w) => c.unwatch_outputs(w).map(|()| R::OutputWatchRemoved),
        O::CurrentOutputWatch => Ok(R::OutputWatchCurrent(c.current_output_watch())),
        O::ObserveOutputEvent { watch, event } => { let current = c.output_event_is_current(watch, &event); Ok(R::OutputEventObserved { event, current }) }
        O::ReadScreenIccProfile => c.read_screen_icc_profile().map(R::ScreenIccProfileRead),
        O::SubscribeScreenIccProfile => c.subscribe_screen_icc_profile().map(|(state, subscription)| R::ScreenIccSubscribed { state, subscription }),
        O::UnsubscribeScreenIccProfile(s) => c.unsubscribe_screen_icc_profile(s).map(|()| R::ScreenIccUnsubscribed),
        O::CurrentScreenIccSubscription => Ok(R::ScreenIccSubscriptionCurrent(c.current_screen_icc_subscription())),
        O::ObserveScreenIccEvent { subscription, event } => Ok(R::ScreenIccEventObserved(c.observe_screen_icc_event(subscription, &event))),
        O::InternAtom { name, only_if_exists } => c.intern_atom(&name, only_if_exists).map(R::AtomInterned),
        O::AtomNameId(id) => c.observed_atom(id).and_then(|a| c.get_atom_name(a)).map(R::AtomName),
        O::ChangeProperty { window, property, property_type, data } => c.change_property(window, property, property_type, &data).map(R::PropertyChanged),
        O::SetTitle { window, title } => c.set_title(window, &title).map(|()| R::TitleSet),
        O::SetWindowClass { window, class } => c.set_window_class(window, &class).map(R::WindowClassSet),
        O::RegisterDeleteWindow(w) => c.register_delete_window(w).map(R::DeleteWindowRegistered),
        O::DeleteWindowMessage(w) => c.send_delete_window(w).map(R::DeleteWindowSent),
        O::ConfigureWmInputModel { window, model } => c.configure_wm_input_model(window, model).map(|()| R::WmInputModelSet),
        O::ConfigureClientDecoration { window, policy } => c.configure_client_decoration(window, policy).map(R::ClientDecorationSet),
        O::ConfigureCloseButton { window, policy } => c.configure_close_button(window, policy).map(R::CloseButtonSet),
        O::ConfigureAcceptFocus { window, accept_focus } => c.configure_accept_focus(window, accept_focus).map(R::AcceptFocusSet),
        O::SetNormalSizeHints { window, hints } => c.configure_normal_size_hints(window, hints).map(R::NormalSizeHintsSet),
        O::RequestWindowControl { window, action } => c.request_window_control(window, action).map(R::WindowControlSent),
        O::CreateGraphicsContext(w) => c.create_graphics_context(w).map(|(context, request)| R::GraphicsContextCreated { context, request }),
        O::FreeGraphicsContext(gc) => c.free_graphics_context(gc).map(R::GraphicsContextFreed),
        O::UploadSurface { window, context, surface, position } => {
            let upload = c.upload_surface_reported(window, context, &surface, position);
            match upload.failure {
                Some(f) => Err(f.error),
                // Tiles are sent consecutively. An Expose during the upload
                // may still need repair, so use the first tile as the cutoff.
                None => Ok(R::SurfaceUploaded(upload.last.map(|last| X11Request {
                    sequence: last.sequence + 1 - u64::from(upload.completed_requests), ..last
                }))),
            }
        }
    };
    (res.map_err(|e| conn_err(Arc::new(e))), c.is_closed())
}

fn poll_messages_with<T>(
    connection: &mut X11Connection,
    maximum: usize,
    poll_fn: fn(&mut X11Connection, Duration) -> Result<Option<T>, X11Error>,
) -> Result<X11MessagePollReport<T>, X11Error> {
    if maximum == 0 || maximum > MAX_X11_WORKER_POLL_MESSAGES {
        return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, "x11: limit: worker message poll count"));
    }
    let mut report = X11MessagePollReport { maximum, polls: 0, messages: Vec::with_capacity(maximum), stop: X11MessagePollStop::MessageLimit, failure: None };
    for _ in 0..maximum {
        report.polls += 1;
        match poll_fn(connection, Duration::ZERO) {
            Ok(Some(m)) => report.messages.push(m),
            Ok(None) => { report.stop = X11MessagePollStop::NoCompleteMessage; break; }
            Err(e) => { report.stop = X11MessagePollStop::Failed; report.failure = Some(Arc::new(e)); break; }
        }
    }
    Ok(report)
}

enum NativeConnection {
    X11(X11Connection),
    #[cfg(target_os = "linux")]
    Wayland(crate::wayland::WaylandConnection),
    Win32(crate::win32::Win32Connection),
}
impl NativeConnection {
    fn pump_native(&mut self) {
        if let Self::Win32(c) = self {
            c.pump_events();
        }
    }
    fn drain_observed_events(&mut self) -> (Vec<crate::x11::X11ObservedMessage>, Option<Arc<X11Error>>, bool, bool) {
        match self {
            Self::X11(c) => {
                const MAX_PUSH_BATCH: usize = 256;
                let mut messages = Vec::new();
                for _ in 0..MAX_PUSH_BATCH {
                    match c.poll_observed_message(Duration::ZERO) {
                        Ok(Some(m)) => messages.push(m),
                        Ok(None) => return (messages, None, false, false),
                        Err(e) => return (messages, Some(Arc::new(e)), false, c.is_closed()),
                    }
                }
                (messages, None, true, false)
            }
            #[cfg(target_os = "linux")]
            Self::Wayland(c) => {
                let messages = c.drain_observed_events();
                let closed = c.is_closed();
                let failure = closed.then(|| Arc::new(ToolkitError::new(
                    ErrorDomain::Native,
                    ErrorKind::Unavailable,
                    "wayland: display closed",
                )));
                (messages, failure, false, closed)
            }
            Self::Win32(c) => (c.drain_observed_events(), None, false, false),
        }
    }
    fn execute(&mut self, op: X11Operation) -> (Result<X11OperationResult, X11WorkerError>, bool) {
        match self {
            Self::X11(c) => execute(c, op),
            #[cfg(target_os = "linux")]
            Self::Wayland(c) => c.execute(op),
            Self::Win32(c) => c.execute(op),
        }
    }
}

fn run_worker(shared: &Shared, receiver: Receiver<()>, mut conn: NativeConnection) {
    let mut more_pending = false;
    while more_pending || shared.wait_for_work(&receiver, &conn) {
        loop {
            if shared.closing.load(Ordering::Acquire) { terminate(shared, closed_err()); return; }
            let Some(job) = lock(&shared.state).queued.pop_front() else { break; };
            if let Some(completion) = &job.completion {
                let mut c = lock(completion);
                if c.status != X11OperationStatus::Queued {
                    drop(c);
                    shared.retire(job.id);
                    continue;
                }
                c.status = X11OperationStatus::Running;
            }
            let (result, terminal) = conn.execute(job.operation);
            if job.retirement.is_some_and(|r| r.must_close(&result)) { shared.close(); }
            if terminal { shared.closing.store(true, Ordering::Release); }
            let terminal_error = terminal.then(|| match &result {
                Err(e) => Some(e.clone()),
                Ok(X11OperationResult::MessagesPolled(r)) => r.failure.as_ref().map(|e| conn_err(Arc::clone(e))),
                _ => None,
            }).flatten();
            if let Some(completion) = &job.completion {
                shared.retire(job.id);
                complete(completion, result);
            }
            if let Some(err) = terminal_error { terminate(shared, err); return; }
        }
        if !shared.push_active.load(Ordering::Acquire) {
            conn.pump_native();
        }
        let (more, terminal_error) = shared.push_pending_events(&mut conn);
        more_pending = more;
        if let Some(err) = terminal_error { terminate(shared, err); return; }
    }
    terminate(shared, closed_err());
}

#[derive(Clone)]
pub struct X11Worker { handle: Arc<WorkerHandle> }

impl X11Worker {
    pub(crate) fn wait_native<F: Future>(&self, future: F) -> Result<F::Output, X11WorkerError> {
        self.wait_native_until(future, None)?.ok_or_else(cancelled_err)
    }

    pub(crate) fn wait_native_until<F: Future>(&self, future: F, deadline: Option<Instant>) -> Result<Option<F::Output>, X11WorkerError> {
        if thread::current().id() == self.handle.thread_id {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11 worker: would deadlock"));
        }
        let wake = Arc::new(NativeFutureWake { ready: Mutex::new(false), changed: std::sync::Condvar::new() });
        let waker = Waker::from(wake.clone());
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            *lock(&wake.ready) = false;
            if let Poll::Ready(r) = future.as_mut().poll(&mut cx) { return Ok(Some(r)); }
            let ready = lock(&wake.ready);
            match deadline {
                None => drop(wake.changed.wait_while(ready, |r| !*r).unwrap_or_else(PoisonError::into_inner)),
                Some(dl) => {
                    let Some(rem) = dl.checked_duration_since(Instant::now()) else { return Ok(None); };
                    drop(wake.changed.wait_timeout_while(ready, rem, |r| !*r).unwrap_or_else(PoisonError::into_inner));
                }
            }
        }
    }

    pub(crate) fn enable_event_push(&self) {
        let shared = &self.handle.shared;
        if !shared.push_active.swap(true, Ordering::AcqRel) {
            shared.notify();
        }
    }

    pub(crate) fn is_event_push_active(&self) -> bool {
        self.handle.shared.push_active.load(Ordering::Acquire)
    }

    pub(crate) fn drain_pushed_events(
        &self,
        maximum: Option<usize>,
    ) -> (Vec<crate::x11::X11ObservedMessage>, Option<Arc<X11Error>>, bool) {
        let mut inbox = lock(&self.handle.shared.event_inbox);
        let count = maximum.map_or(inbox.messages.len(), |max| max.min(inbox.messages.len()));
        let messages: Vec<_> = inbox.messages.drain(..count).collect();
        let has_more = !inbox.messages.is_empty();
        let failure = if has_more { None } else { inbox.failure.take() };
        (messages, failure, has_more)
    }

    pub(crate) fn register_event_waker(&self, waker: &Waker) -> EventInboxWatch {
        let shared = &self.handle.shared;
        let inbox = lock(&shared.event_inbox);
        if !inbox.messages.is_empty() || inbox.failure.is_some() {
            return EventInboxWatch::Ready;
        }
        if shared.closing.load(Ordering::Acquire) {
            return EventInboxWatch::Closed;
        }
        let mut slot = lock(&shared.event_waker);
        if !slot.as_ref().is_some_and(|existing| existing.will_wake(waker)) {
            *slot = Some(waker.clone());
        }
        EventInboxWatch::Waiting
    }

    pub(crate) fn shares_connection_with(&self, other: &Self) -> bool { Arc::ptr_eq(&self.handle, &other.handle) }

    pub fn with_factory<F>(factory: F) -> Result<Self, X11WorkerError>
    where
        F: FnOnce() -> Result<X11Connection, X11Error> + Send + 'static,
    {
        let (shared, receiver) = Shared::new();
        let ws = Arc::clone(&shared);
        let panic_ws = Arc::clone(&shared);
        let thread = crate::concurrency::thread("hex-toolkit-x11-core")
            .on_error(move |err| {
                if err == crate::concurrency::TaskError::Panicked { terminate(&panic_ws, panicked_err()); }
            })
            .try_run(move |_ctx| match factory() {
                Ok(c) => run_worker(&ws, receiver, NativeConnection::X11(c)),
                Err(e) => terminate(&ws, conn_err(Arc::new(e))),
            })
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11 worker: worker spawn: {e}")))?;
        let thread_id = thread.thread_id().unwrap_or_else(|| thread::current().id());
        Ok(Self {
            handle: Arc::new(WorkerHandle {
                shared, thread_id, thread: Mutex::new(Some(thread)),
                #[cfg(target_os = "linux")] wayland_surfaces: None,
                #[cfg(target_os = "linux")] wayland_clipboard: None,
                #[cfg(target_os = "linux")] wayland_dnd: None,
                win32_surfaces: None,
                win32_clipboard: None,
                win32_ime: None,
                win32_dnd: None,
                win32_theme_sync: None,
            }),
        })
    }

    pub(crate) fn with_win32(display_name: Option<String>) -> Result<(Self, crate::x11::X11Setup), X11WorkerError> {
        let (shared, receiver) = Shared::new();
        let surfaces = crate::win32::Win32SurfaceRegistry::default();
        let clipboard = crate::win32::Win32ClipboardBridge::default();
        let ime = crate::win32::Win32ImeBridge::default();
        let dnd = crate::win32::Win32DndBridge::default();
        let theme_sync = crate::win32::Win32ThemeSyncBridge::default();
        let (ws, panic_ws, wsurf, wclip, wime, wdnd, wtheme) = (
            Arc::clone(&shared),
            Arc::clone(&shared),
            surfaces.clone(),
            clipboard.clone(),
            ime.clone(),
            dnd.clone(),
            theme_sync.clone(),
        );
        let (init_tx, init_rx) = sync_channel::<Result<crate::x11::X11Setup, Arc<X11Error>>>(1);
        let thread = crate::concurrency::thread("hex-toolkit-win32")
            .on_error(move |err| {
                if err == crate::concurrency::TaskError::Panicked { terminate(&panic_ws, panicked_err()); }
            })
            .try_run(move |_ctx| {
                match crate::win32::Win32Connection::connect(
                    display_name.as_deref(),
                    wsurf,
                    wclip,
                    wime,
                    wdnd,
                    wtheme,
                    Arc::clone(&ws.event_waker),
                ) {
                    Ok((c, wake)) => {
                        *lock(&ws.win32_wake) = Some(wake);
                        let _ = init_tx.send(Ok(c.setup()));
                        run_worker(&ws, receiver, NativeConnection::Win32(c));
                    }
                    Err(e) => { let e = Arc::new(e); let _ = init_tx.send(Err(Arc::clone(&e))); terminate(&ws, conn_err(e)); }
                }
            })
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11 worker: worker spawn: {e}")))?;
        let setup = match init_rx.recv() {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => { thread.join(); return Err(conn_err(e)); }
            Err(_) => { thread.join(); return Err(panicked_err()); }
        };
        let thread_id = thread.thread_id().unwrap_or_else(|| thread::current().id());
        Ok((Self {
            handle: Arc::new(WorkerHandle {
                shared, thread_id, thread: Mutex::new(Some(thread)),
                #[cfg(target_os = "linux")] wayland_surfaces: None,
                #[cfg(target_os = "linux")] wayland_clipboard: None,
                #[cfg(target_os = "linux")] wayland_dnd: None,
                win32_surfaces: Some(surfaces),
                win32_clipboard: Some(clipboard),
                win32_ime: Some(ime),
                win32_dnd: Some(dnd),
                win32_theme_sync: Some(theme_sync),
            }),
        }, setup))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn with_wayland(display_name: Option<String>) -> Result<(Self, crate::x11::X11Setup), X11WorkerError> {
        let (shared, receiver) = Shared::new();
        let surfaces = crate::wayland::WaylandSurfaceRegistry::default();
        let clipboard = crate::wayland::WaylandClipboardBridge::default();
        let dnd = crate::wayland::WaylandDndBridge::default();
        let (ws, panic_ws, wsurf, wclip, wdnd) = (Arc::clone(&shared), Arc::clone(&shared), surfaces.clone(), clipboard.clone(), dnd.clone());
        let (init_tx, init_rx) = sync_channel::<Result<crate::x11::X11Setup, Arc<X11Error>>>(1);
        let thread = crate::concurrency::thread("hex-toolkit-wayland")
            .on_error(move |err| {
                if err == crate::concurrency::TaskError::Panicked { terminate(&panic_ws, panicked_err()); }
            })
            .try_run(move |_ctx| {
                match crate::wayland::WaylandConnection::connect(display_name.as_deref(), wsurf, wclip, wdnd) {
                    Ok(c) => { let _ = init_tx.send(Ok(c.setup())); run_worker(&ws, receiver, NativeConnection::Wayland(c)); }
                    Err(e) => { let e = Arc::new(e); let _ = init_tx.send(Err(Arc::clone(&e))); terminate(&ws, conn_err(e)); }
                }
            })
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11 worker: worker spawn: {e}")))?;
        let setup = match init_rx.recv() {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => { thread.join(); return Err(conn_err(e)); }
            Err(_) => { thread.join(); return Err(panicked_err()); }
        };
        let thread_id = thread.thread_id().unwrap_or_else(|| thread::current().id());
        Ok((Self {
            handle: Arc::new(WorkerHandle {
                shared, thread_id, thread: Mutex::new(Some(thread)),
                wayland_surfaces: Some(surfaces), wayland_clipboard: Some(clipboard), wayland_dnd: Some(dnd),
                win32_surfaces: None,
                win32_clipboard: None,
                win32_ime: None,
                win32_dnd: None,
                win32_theme_sync: None,
            }),
        }, setup))
    }

    pub(crate) fn is_wayland(&self) -> bool {
        #[cfg(target_os = "linux")] { self.handle.wayland_surfaces.is_some() }
        #[cfg(not(target_os = "linux"))] { false }
    }
    pub(crate) fn is_win32(&self) -> bool { self.handle.win32_surfaces.is_some() }
    #[allow(dead_code)]
    pub(crate) fn win32_surface(&self, id: u32) -> Option<crate::win32::Win32SurfaceHandles> { self.handle.win32_surfaces.as_ref()?.get(id) }
    #[allow(dead_code)]
    pub(crate) fn mark_win32_gpu_bound(&self, id: u32) { if let Some(s) = self.handle.win32_surfaces.as_ref() { s.mark_gpu_bound(id); } }
    #[allow(dead_code)]
    pub(crate) fn clear_win32_gpu_bound(&self, id: u32) { if let Some(s) = self.handle.win32_surfaces.as_ref() { s.clear_gpu_bound(id); } }
    #[allow(dead_code)]
    pub(crate) fn win32_clipboard(&self) -> Option<crate::win32::Win32ClipboardBridge> { self.handle.win32_clipboard.clone() }
    #[allow(dead_code)]
    pub(crate) fn win32_ime(&self) -> Option<crate::win32::Win32ImeBridge> { self.handle.win32_ime.clone() }
    #[allow(dead_code)]
    pub(crate) fn win32_dnd(&self) -> Option<crate::win32::Win32DndBridge> { self.handle.win32_dnd.clone() }
    #[allow(dead_code)]
    pub(crate) fn win32_theme_sync(&self) -> Option<crate::win32::Win32ThemeSyncBridge> { self.handle.win32_theme_sync.clone() }
    #[cfg(all(target_os = "linux", feature = "render-diagnostics"))]
    pub(crate) fn wayland_commits(&self, id: u32) -> Option<u64> {
        Some(self.handle.wayland_surfaces.as_ref()?.commits(id))
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn begin_wayland_frame(&self) -> Option<crate::wayland::WaylandFrameBatch> { self.handle.wayland_surfaces.as_ref()?.begin_frame() }
    #[cfg(target_os = "linux")]
    pub(crate) fn wayland_surface(&self, id: u32) -> Option<crate::wayland::WaylandSurfaceHandles> { self.handle.wayland_surfaces.as_ref()?.get(id) }
    #[cfg(target_os = "linux")]
    pub(crate) fn mark_wayland_gpu_bound(&self, id: u32) { if let Some(s) = self.handle.wayland_surfaces.as_ref() { s.mark_gpu_bound(id); } }
    #[cfg(target_os = "linux")]
    pub(crate) fn clear_wayland_gpu_bound(&self, id: u32) { if let Some(s) = self.handle.wayland_surfaces.as_ref() { s.clear_gpu_bound(id); } }
    #[cfg(target_os = "linux")]
    pub(crate) fn set_wayland_shadow(&self, id: u32, shown: bool) { if let Some(s) = self.handle.wayland_surfaces.as_ref() { s.set_shadow(id, shown); } }
    pub(crate) fn supports_server_decorations(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(s) = self.handle.wayland_surfaces.as_ref() { return s.supports_server_decorations(); }
        true
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn wayland_clipboard(&self) -> Option<crate::wayland::WaylandClipboardBridge> { self.handle.wayland_clipboard.clone() }
    #[cfg(target_os = "linux")]
    pub(crate) fn wayland_dnd(&self) -> Option<crate::wayland::WaylandDndBridge> { self.handle.wayland_dnd.clone() }

    pub fn wait_for_capacity(&self) -> Result<X11AdmissionFuture, ToolkitError> {
        if self.is_closed() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "x11 admission: closed"));
        }
        Ok(X11AdmissionFuture { shared: Arc::downgrade(&self.handle.shared) })
    }

    pub fn submit(&self, operation: X11Operation) -> Result<X11OperationFuture, X11SubmissionError> {
        let shared = &self.handle.shared;
        let state = lock(&shared.state);
        let error = if shared.closing.load(Ordering::Acquire) {
            closed_err()
        } else if state.unfinished.len() >= MAX_X11_WORKER_REQUESTS {
            ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11 worker: backpressure")
        } else {
            return Ok(shared.push(state, operation, None));
        };
        Err(X11SubmissionError { error, operation })
    }

    pub(crate) fn submit_queued(&self, operation: X11Operation) -> Result<(), X11WorkerError> {
        let shared = &self.handle.shared;
        let mut state = lock(&shared.state);
        if shared.closing.load(Ordering::Acquire) { return Err(closed_err()); }
        state.queued.push_back(Job { id: 0, operation, completion: None, retirement: None });
        drop(state);
        shared.notify();
        Ok(())
    }

    pub(crate) fn retire_window(&self, w: X11Window) -> Result<X11DetachedOperation, X11WorkerError> {
        self.handle.shared.retire_resource(RetirementResource::Window(w))
    }
    pub(crate) fn retire_window_mapping(&self, w: X11Window) -> Result<X11DetachedOperation, X11WorkerError> {
        self.handle.shared.retire_resource(RetirementResource::WindowMapping(w))
    }
    pub fn retire_drag_grab(&self, l: crate::x11::drag_grab::X11DragGrabLease) -> Result<X11DetachedOperation, X11WorkerError> {
        self.handle.shared.retire_resource(RetirementResource::DragGrab(l))
    }
    pub(crate) fn retire_cursor(&self, c: crate::x11::X11CursorLease) -> Result<X11DetachedOperation, X11WorkerError> {
        self.handle.shared.retire_resource(RetirementResource::Cursor(c))
    }

    pub fn request_shutdown(&self) { self.handle.shared.close(); }
    pub fn is_closed(&self) -> bool { self.handle.shared.closing.load(Ordering::Acquire) }

    pub fn try_join(&self) -> Result<bool, X11WorkerError> {
        let mut t = lock(&self.handle.thread);
        if t.as_ref().is_some_and(|h| !h.is_finished()) { return Ok(false); }
        match t.take() {
            Some(h) => h.join_checked().map(|()| true).map_err(|_| panicked_err()),
            None => Ok(true),
        }
    }
}

pub struct X11OperationFuture { id: u64, queue: Weak<Shared>, completion: SharedCompletion, cancel_on_drop: bool }
pub struct X11DetachedOperation { inner: X11OperationFuture }

impl X11DetachedOperation {
    pub const fn id(&self) -> u64 { self.inner.id() }
    pub fn status(&self) -> X11OperationStatus { self.inner.status() }
}
impl fmt::Debug for X11DetachedOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("X11DetachedOperation").field("id", &self.id()).field("status", &self.status()).finish()
    }
}
impl Future for X11DetachedOperation {
    type Output = Result<X11OperationResult, X11WorkerError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> { Pin::new(&mut self.get_mut().inner).poll(cx) }
}

impl X11OperationFuture {
    pub fn detach(mut self) -> X11DetachedOperation { self.cancel_on_drop = false; X11DetachedOperation { inner: self } }
    pub const fn id(&self) -> u64 { self.id }
    pub fn status(&self) -> X11OperationStatus { lock(&self.completion).status }

    pub fn cancel(&self) -> bool {
        let waker = {
            let mut st = lock(&self.completion);
            if st.status != X11OperationStatus::Queued { return false; }
            st.status = X11OperationStatus::Completed;
            st.result = Some(Err(cancelled_err()));
            st.waker.take()
        };
        if let Some(w) = waker { w.wake(); }
        true
    }
}

impl Future for X11OperationFuture {
    type Output = Result<X11OperationResult, X11WorkerError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if self.queue.upgrade().is_none() { complete(&self.completion, Err(closed_err())); }
        let mut st = lock(&self.completion);
        if st.status == X11OperationStatus::Taken {
            return Poll::Ready(Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "x11 worker: already taken")));
        }
        if let Some(res) = st.result.take() {
            st.status = X11OperationStatus::Taken;
            st.waker = None;
            return Poll::Ready(res);
        }
        if !st.waker.as_ref().is_some_and(|w| w.will_wake(cx.waker())) { st.waker = Some(cx.waker().clone()); }
        Poll::Pending
    }
}

impl Drop for X11OperationFuture {
    fn drop(&mut self) {
        let abandoned = {
            let mut st = lock(&self.completion);
            st.abandoned = true;
            st.waker = None;
            let res = st.result.take();
            if res.is_some() { st.status = X11OperationStatus::Taken; }
            res.as_ref().and_then(created_resource)
        };
        if let (Some(res), Some(q)) = (abandoned, self.queue.upgrade()) { let _ = q.retire_resource(res); }
        if self.cancel_on_drop { self.cancel(); }
    }
}
