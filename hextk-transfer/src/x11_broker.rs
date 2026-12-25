//! Module: hextk_transfer.x11_broker
//! Purpose: Headless X11 XFIXES + dedicated 1x1 INCR window HostSelectionBackend for SelectionBroker.
//! Created: 2026-12-25
//! Architecture: Reuses hex_toolkit::x11::X11Connection (XFixesSelectSelectionInput) and
//! X11SelectionSession/X11SelectionWorker in pure safe Rust with zero-wakeup idle parking.

#![deny(unsafe_code)]

use crate::broker::{HostEventSink, HostPublishedOffer, HostSelectionBackend, HostSelectionEvent};
use hex_toolkit::x11::{
    X11Atom, X11AtomName, X11Connection, X11DesktopOperation, X11Display, X11Event, X11EventKind,
    X11EventMask, X11NativeDesktopOperation, X11ServerMessage, X11Window, X11WindowGeometry,
};
use hex_toolkit::x11_selection::{
    X11SelectionOffer, X11SelectionOperation, X11SelectionReply, X11SelectionSession,
    X11SelectionWorker,
};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const X11_OWNER_WINDOW_EXTENT: u16 = 1;
const X11_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const X11_WATCH_POLL_SLICE: Duration = Duration::from_millis(25);
const X11_CLIPBOARD_ATOM: &[u8] = b"CLIPBOARD";

enum X11WatchCommand {
    SetObserving,
    Shutdown,
}

struct X11BrokerShared {
    worker: X11SelectionWorker,
    clipboard_atom: X11Atom,
    observing: AtomicBool,
    closed: AtomicBool,
    active_token: AtomicU64,
    commands: Mutex<Vec<X11WatchCommand>>,
    wake: Condvar,
    sink: Mutex<Option<HostEventSink>>,
}

/// Headless X11 HostSelectionBackend using XFixesSelectSelectionInput + a 1x1 INCR owner window.
/// Parks its XFIXES watch thread with zero wakeups whenever all sessions disable HostToGuest.
pub struct X11SelectionBrokerBackend {
    shared: Arc<X11BrokerShared>,
    watch_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl X11SelectionBrokerBackend {
    pub fn connect_default() -> ToolkitResult<Self> {
        let display_name = std::env::var("DISPLAY").map_err(|_| {
            ToolkitError::new(
                ErrorDomain::Native,
                ErrorKind::Unavailable,
                "x11 broker: DISPLAY environment variable unset",
            )
        })?;
        Self::connect(&display_name)
    }

    pub fn connect(display_name: &str) -> ToolkitResult<Self> {
        let addr = X11Display::parse(display_name).map_err(|e| {
            ToolkitError::message(
                ErrorDomain::Native,
                ErrorKind::InvalidArgument,
                format!("x11 broker: parse display: {e}"),
            )
        })?;

        let worker_addr = addr.clone();
        let worker = X11SelectionWorker::with_factory(move || {
            let mut conn = X11Connection::connect(worker_addr, None, X11_CONNECT_TIMEOUT)?;
            let geom = X11WindowGeometry {
                x: 0,
                y: 0,
                width: X11_OWNER_WINDOW_EXTENT,
                height: X11_OWNER_WINDOW_EXTENT,
            };
            let (win, _) = conn.create_window(geom, X11EventMask::PROPERTY_CHANGED)?;
            X11SelectionSession::new(conn, win)
        })
        .map_err(|e| {
            ToolkitError::message(
                ErrorDomain::Native,
                ErrorKind::Io,
                format!("x11 broker: start selection worker: {e}"),
            )
        })?;

        let clip_name = X11AtomName::new(X11_CLIPBOARD_ATOM.to_vec())?;
        let clipboard_atom = match submit_sync(&worker, X11SelectionOperation::InternAtom(clip_name))? {
            X11SelectionReply::Atom(a) => a,
            _ => {
                return Err(ToolkitError::new(
                    ErrorDomain::Native,
                    ErrorKind::Native,
                    "x11 broker: failed to intern CLIPBOARD atom",
                ));
            }
        };

        let mut watch_conn = X11Connection::connect(addr, None, X11_CONNECT_TIMEOUT)?;
        let geom = X11WindowGeometry {
            x: 0,
            y: 0,
            width: X11_OWNER_WINDOW_EXTENT,
            height: X11_OWNER_WINDOW_EXTENT,
        };
        let (watch_win, _) = watch_conn.create_window(geom, X11EventMask::PROPERTY_CHANGED)?;
        let watch_clip = watch_conn
            .intern_atom(&X11AtomName::new(X11_CLIPBOARD_ATOM.to_vec())?, false)?
            .ok_or_else(|| {
                ToolkitError::new(
                    ErrorDomain::Native,
                    ErrorKind::Unavailable,
                    "x11 broker: CLIPBOARD atom absent on watch connection",
                )
            })?;
        watch_conn.desktop_operation(X11DesktopOperation::Native(
            X11NativeDesktopOperation::SelectionWatch {
                window: watch_win,
                selection: watch_clip,
            },
        ))?;

        let shared = Arc::new(X11BrokerShared {
            worker,
            clipboard_atom,
            observing: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            active_token: AtomicU64::new(0),
            commands: Mutex::new(Vec::new()),
            wake: Condvar::new(),
            sink: Mutex::new(None),
        });
        let worker_shared = shared.clone();
        let watch_thread = std::thread::Builder::new()
            .name("hextk-x11-xfixes".into())
            .spawn(move || run_xfixes_watch_loop(watch_conn, watch_win, watch_clip, worker_shared))
            .map_err(|e| {
                ToolkitError::message(
                    ErrorDomain::Native,
                    ErrorKind::Io,
                    format!("x11 broker: spawn XFIXES watch thread: {e}"),
                )
            })?;

        Ok(Self {
            shared,
            watch_thread: Mutex::new(Some(watch_thread)),
        })
    }

    fn signal_watch(&self, cmd: X11WatchCommand) {
        if let Ok(mut cmds) = self.shared.commands.lock() {
            cmds.push(cmd);
            self.shared.wake.notify_one();
        }
    }
}

impl Drop for X11SelectionBrokerBackend {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        self.signal_watch(X11WatchCommand::Shutdown);
        if let Ok(mut guard) = self.watch_thread.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}

impl HostSelectionBackend for X11SelectionBrokerBackend {
    fn backend_name(&self) -> &'static str {
        "x11-xfixes-incr"
    }

    fn is_observing(&self) -> bool {
        self.shared.observing.load(Ordering::Acquire)
    }

    fn set_observing(&self, active: bool) -> ToolkitResult<()> {
        let prev = self.shared.observing.swap(active, Ordering::AcqRel);
        if prev != active {
            self.signal_watch(X11WatchCommand::SetObserving);
        }
        Ok(())
    }

    fn publish_offer(&self, offer: HostPublishedOffer) -> ToolkitResult<()> {
        let mut atoms = Vec::with_capacity(offer.mimes.len());
        for mime in &offer.mimes {
            let name = X11AtomName::new(mime.as_bytes().to_vec())?;
            if let X11SelectionReply::Atom(atom) =
                submit_sync(&self.shared.worker, X11SelectionOperation::InternAtom(name))?
            {
                atoms.push(atom);
            }
        }
        let x11_offer = Arc::new(X11SelectionOffer::new_deferred(atoms)?);
        let time_ms = match submit_sync(&self.shared.worker, X11SelectionOperation::ServerTime)? {
            X11SelectionReply::ServerTime(t) => t,
            _ => 1,
        };
        let reply = submit_sync(
            &self.shared.worker,
            X11SelectionOperation::Claim {
                selection: self.shared.clipboard_atom,
                offer: x11_offer,
                time_ms,
            },
        )?;
        match reply {
            X11SelectionReply::Claimed(rep) if rep.confirmed => {
                self.shared.active_token.store(offer.token, Ordering::Release);
                Ok(())
            }
            _ => Err(ToolkitError::new(
                ErrorDomain::Native,
                ErrorKind::Busy,
                "x11 broker: selection claim rejected by X server",
            )),
        }
    }

    fn withdraw_offer(&self, expected_token: u64) -> ToolkitResult<bool> {
        let swapped = self
            .shared
            .active_token
            .compare_exchange(expected_token, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        if !swapped {
            return Ok(false);
        }
        let _ = submit_sync(
            &self.shared.worker,
            X11SelectionOperation::ReleaseOwned(self.shared.clipboard_atom),
        );
        Ok(true)
    }

    fn active_offer_token(&self) -> Option<u64> {
        let token = self.shared.active_token.load(Ordering::Acquire);
        (token != 0).then_some(token)
    }

    fn install_host_event_sink(&self, sink: HostEventSink) {
        if let Ok(mut guard) = self.shared.sink.lock() {
            *guard = Some(sink);
        }
    }
}

fn run_xfixes_watch_loop(
    mut conn: X11Connection,
    _watch_win: X11Window,
    watch_clip: X11Atom,
    shared: Arc<X11BrokerShared>,
) {
    loop {
        let cmds = {
            let mut guard = shared.commands.lock().unwrap_or_else(|e| e.into_inner());
            while guard.is_empty()
                && !shared.closed.load(Ordering::Acquire)
                && !shared.observing.load(Ordering::Acquire)
            {
                guard = shared.wake.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            std::mem::take(&mut *guard)
        };
        for cmd in cmds {
            if matches!(cmd, X11WatchCommand::Shutdown) {
                return;
            }
        }
        if shared.closed.load(Ordering::Acquire) {
            return;
        }
        if !shared.observing.load(Ordering::Acquire) {
            continue;
        }
        match conn.poll_message(X11_WATCH_POLL_SLICE) {
            Ok(Some(X11ServerMessage::Event(X11Event {
                kind: X11EventKind::SelectionOwnerChanged(change),
                ..
            }))) if change.selection == watch_clip => {
                let owner_token = {
                    let tok = shared.active_token.load(Ordering::Acquire);
                    (tok != 0).then_some(tok)
                };
                let sink = shared.sink.lock().ok().and_then(|g| g.clone());
                if let Some(sink) = sink {
                    sink(HostSelectionEvent::HostChanged {
                        mimes: vec!["UTF8_STRING".to_owned(), "text/plain;charset=utf-8".to_owned()],
                        owner_token,
                        content_digest: None,
                    });
                }
            }
            Ok(_) => {}
            Err(_) => {
                shared.closed.store(true, Ordering::Release);
                return;
            }
        }
    }
}

fn submit_sync(
    worker: &X11SelectionWorker,
    op: X11SelectionOperation,
) -> ToolkitResult<X11SelectionReply> {
    let future = worker.submit(op).map_err(|e| e.error)?;
    block_on_simple(future)
}

fn block_on_simple<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    struct SignalWake {
        ready: Mutex<bool>,
        cv: Condvar,
    }
    impl Wake for SignalWake {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            if let Ok(mut g) = self.ready.lock() {
                *g = true;
                self.cv.notify_one();
            }
        }
    }
    let gate = Arc::new(SignalWake {
        ready: Mutex::new(false),
        cv: Condvar::new(),
    });
    let waker = Waker::from(gate.clone());
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(future);
    loop {
        if let Poll::Ready(val) = fut.as_mut().poll(&mut cx) {
            return val;
        }
        let guard = gate.ready.lock().unwrap_or_else(|e| e.into_inner());
        let mut guard = gate
            .cv
            .wait_while(guard, |r| !*r)
            .unwrap_or_else(|e| e.into_inner());
        *guard = false;
    }
}

/// Deterministic in-memory HostSelectionBackend for headless testing and embedded sessions.
#[derive(Default)]
pub struct MemorySelectionBackend {
    observing: AtomicBool,
    published: Mutex<Option<HostPublishedOffer>>,
    sink: Mutex<Option<HostEventSink>>,
    publish_count: AtomicU64,
    withdraw_count: AtomicU64,
}

impl MemorySelectionBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn published_offer(&self) -> Option<HostPublishedOffer> {
        self.published.lock().ok()?.clone()
    }

    pub fn publish_count(&self) -> u64 {
        self.publish_count.load(Ordering::Acquire)
    }

    pub fn withdraw_count(&self) -> u64 {
        self.withdraw_count.load(Ordering::Acquire)
    }

    pub fn simulate_host_copy(&self, mimes: Vec<String>, digest: Option<[u8; 32]>) {
        let owner_token = self.active_offer_token();
        let sink = self.sink.lock().ok().and_then(|g| g.clone());
        if let Some(sink) = sink {
            sink(HostSelectionEvent::HostChanged {
                mimes,
                owner_token,
                content_digest: digest,
            });
        }
    }

    pub fn simulate_external_host_copy(&self, mimes: Vec<String>, digest: Option<[u8; 32]>) {
        if let Ok(mut guard) = self.published.lock() {
            *guard = None;
        }
        let sink = self.sink.lock().ok().and_then(|g| g.clone());
        if let Some(sink) = sink {
            sink(HostSelectionEvent::HostChanged {
                mimes,
                owner_token: None,
                content_digest: digest,
            });
        }
    }
}

impl HostSelectionBackend for MemorySelectionBackend {
    fn backend_name(&self) -> &'static str {
        "memory-selection-backend"
    }

    fn is_observing(&self) -> bool {
        self.observing.load(Ordering::Acquire)
    }

    fn set_observing(&self, active: bool) -> ToolkitResult<()> {
        self.observing.store(active, Ordering::Release);
        Ok(())
    }

    fn publish_offer(&self, offer: HostPublishedOffer) -> ToolkitResult<()> {
        self.publish_count.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut guard) = self.published.lock() {
            *guard = Some(offer);
        }
        Ok(())
    }

    fn withdraw_offer(&self, expected_token: u64) -> ToolkitResult<bool> {
        let mut guard = self.published.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|o| o.token == expected_token) {
            *guard = None;
            self.withdraw_count.fetch_add(1, Ordering::Relaxed);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn active_offer_token(&self) -> Option<u64> {
        self.published
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|o| o.token))
    }

    fn install_host_event_sink(&self, sink: HostEventSink) {
        if let Ok(mut guard) = self.sink.lock() {
            *guard = Some(sink);
        }
    }
}
