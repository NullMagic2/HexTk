//! Module: hex_toolkit.clipboard
//! Purpose: Display-qualified clipboards with lazy local providers, streaming pipes, and native X11/Wayland backends.
//! Created: 2026-10-05
//! Architecture: Connects widgets and selection callers to X11SelectionWorker and WaylandClipboardBridge
//! via lazy ClipboardBackend traits and O_NONBLOCK AsyncPipeStream chunk pumps with O(1) RAM.

use crate::context::{MainContext, WeakMainContext};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use crate::gdk_desktop::GdkDisplay;
use crate::image::ImagePixels;
use crate::selection_data::{
    SELECTION_PNG, SelectionByteOrder, SelectionData, SelectionFormat, SelectionTarget,
    SelectionTargetEntry, SelectionTextLocale, SelectionUriService,
};
use crate::signal::{HandlerId, Signal};
use crate::x11::{X11Atom, X11AtomName};
use crate::x11_selection::{
    X11SelectionDeferredRequest, X11SelectionLargeTarget, X11SelectionNotice, X11SelectionOffer,
    X11SelectionOperation, X11SelectionPayload, X11SelectionReply, X11SelectionStoreOutcome,
    X11SelectionStoreTargets, X11SelectionWorker,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::io::{Read, Write};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

pub(crate) const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const CLIPBOARD_STORE_TIMEOUT: Duration = Duration::from_secs(10);
pub const PIPE_CHUNK_BYTES: usize = 64 * 1024;
pub const PIPE_CREDIT_WINDOW_CHUNKS: usize = 8;
const PIPE_POLL_SLICE_MS: i32 = 25;
const STREAM_DRAIN_LIMIT_BYTES: usize = 64 * 1024 * 1024;
const MAX_PRIORITY_DISPLAY_PASSES: usize = 64;
const CLIPBOARD_SELECTION_NAME: &str = "CLIPBOARD";
const CLIPBOARD_TEXT_REQUEST_TARGETS: [&str; 4] = [
    crate::selection_data::SELECTION_TEXT_UTF8,
    crate::selection_data::SELECTION_UTF8,
    crate::selection_data::SELECTION_COMPOUND_TEXT,
    crate::selection_data::SELECTION_STRING,
];

pub type ClipboardError = ToolkitError;
pub type ClipboardFuture<T> = Pin<Box<dyn Future<Output = Result<T, ClipboardError>>>>;
pub type ClipboardGet = Rc<dyn Fn(&Clipboard, &SelectionTarget, u32) -> Result<SelectionData, ClipboardError>>;
pub type ClipboardStreamOpen =
    Arc<dyn Fn(&SelectionTarget) -> ToolkitResult<Box<dyn Read + Send>> + Send + Sync>;
pub(crate) type ClipboardClear = Rc<dyn Fn(&Clipboard)>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeDirection {
    Read,
    Write,
}

/// Non-blocking OS pipe endpoint carrying an OwnedFd for O(1)-RAM clipboard and DnD streaming.
/// Operations return ToolkitResult and honor cooperative cancellation without blocking callers.
pub struct AsyncPipeStream {
    #[cfg(unix)]
    file: std::fs::File,
    direction: PipeDirection,
    cancelled: Arc<AtomicBool>,
    bytes_transferred: Arc<AtomicU64>,
    credit_window_bytes: usize,
}

impl std::fmt::Debug for AsyncPipeStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsyncPipeStream")
            .field("direction", &self.direction)
            .field("cancelled", &self.is_cancelled())
            .field("bytes_transferred", &self.bytes_transferred())
            .field("credit_window_bytes", &self.credit_window_bytes)
            .finish()
    }
}

impl AsyncPipeStream {
    #[cfg(target_os = "linux")]
    pub fn pipe_pair() -> ToolkitResult<(Self, Self)> {
        let (read_fd, write_fd) = crate::wayland::ffi::create_nonblocking_pipe()?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let reader = Self {
            file: std::fs::File::from(read_fd),
            direction: PipeDirection::Read,
            cancelled: cancelled.clone(),
            bytes_transferred: Arc::new(AtomicU64::new(0)),
            credit_window_bytes: PIPE_CHUNK_BYTES * PIPE_CREDIT_WINDOW_CHUNKS,
        };
        let writer = Self {
            file: std::fs::File::from(write_fd),
            direction: PipeDirection::Write,
            cancelled,
            bytes_transferred: Arc::new(AtomicU64::new(0)),
            credit_window_bytes: PIPE_CHUNK_BYTES * PIPE_CREDIT_WINDOW_CHUNKS,
        };
        Ok((reader, writer))
    }

    #[cfg(not(target_os = "linux"))]
    pub fn pipe_pair() -> ToolkitResult<(Self, Self)> {
        Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unsupported, "pipe: unsupported platform"))
    }

    #[cfg(target_os = "linux")]
    pub fn from_owned_read_fd(fd: OwnedFd) -> ToolkitResult<Self> {
        crate::wayland::ffi::set_fd_nonblocking(fd.as_fd())?;
        Ok(Self {
            file: std::fs::File::from(fd),
            direction: PipeDirection::Read,
            cancelled: Arc::new(AtomicBool::new(false)),
            bytes_transferred: Arc::new(AtomicU64::new(0)),
            credit_window_bytes: PIPE_CHUNK_BYTES * PIPE_CREDIT_WINDOW_CHUNKS,
        })
    }

    #[cfg(target_os = "linux")]
    pub fn from_owned_write_fd(fd: OwnedFd) -> ToolkitResult<Self> {
        crate::wayland::ffi::set_fd_nonblocking(fd.as_fd())?;
        Ok(Self {
            file: std::fs::File::from(fd),
            direction: PipeDirection::Write,
            cancelled: Arc::new(AtomicBool::new(false)),
            bytes_transferred: Arc::new(AtomicU64::new(0)),
            credit_window_bytes: PIPE_CHUNK_BYTES * PIPE_CREDIT_WINDOW_CHUNKS,
        })
    }

    #[cfg(unix)]
    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    #[cfg(unix)]
    pub fn into_owned_fd(self) -> OwnedFd {
        OwnedFd::from(self.file)
    }

    pub fn direction(&self) -> PipeDirection {
        self.direction
    }

    pub fn bytes_transferred(&self) -> u64 {
        self.bytes_transferred.load(Ordering::Acquire)
    }

    pub fn credit_window_bytes(&self) -> usize {
        self.credit_window_bytes
    }

    pub fn with_credit_window_bytes(mut self, bytes: usize) -> Self {
        self.credit_window_bytes = bytes.max(PIPE_CHUNK_BYTES);
        self
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }

    pub fn with_cancel_token(mut self, token: Arc<AtomicBool>) -> Self {
        self.cancelled = token;
        self
    }

    pub fn try_read(&mut self, buf: &mut [u8]) -> ToolkitResult<Option<usize>> {
        if self.direction != PipeDirection::Read {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "pipe: not readable"));
        }
        if self.is_cancelled() {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::PermissionDenied, "pipe: cancelled"));
        }
        #[cfg(unix)]
        {
            match self.file.read(buf) {
                Ok(n) => {
                    self.bytes_transferred.fetch_add(n as u64, Ordering::Relaxed);
                    Ok(Some(n))
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Ok(None),
                Err(e) => Err(ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("pipe: read: {e}"))),
            }
        }
        #[cfg(not(unix))]
        {
            let _ = buf;
            Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unsupported, "pipe: unsupported platform"))
        }
    }

    pub fn try_write(&mut self, buf: &[u8]) -> ToolkitResult<Option<usize>> {
        if self.direction != PipeDirection::Write {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "pipe: not writable"));
        }
        if self.is_cancelled() {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::PermissionDenied, "pipe: cancelled"));
        }
        if buf.is_empty() {
            return Ok(Some(0));
        }
        #[cfg(unix)]
        {
            match self.file.write(buf) {
                Ok(n) => {
                    self.bytes_transferred.fetch_add(n as u64, Ordering::Relaxed);
                    Ok(Some(n))
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Ok(None),
                Err(e) => Err(ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("pipe: write: {e}"))),
            }
        }
        #[cfg(not(unix))]
        {
            Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unsupported, "pipe: unsupported platform"))
        }
    }

    pub fn read_chunk(&mut self, buf: &mut [u8], timeout: Duration) -> ToolkitResult<usize> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(n) = self.try_read(buf)? {
                return Ok(n);
            }
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Busy, "pipe: read timed out"));
            };
            let slice_ms = rem.as_millis().min(PIPE_POLL_SLICE_MS as u128).max(1) as i32;
            #[cfg(target_os = "linux")]
            {
                let state = crate::wayland::ffi::poll_fd_ready(self.as_fd(), false, slice_ms)?;
                if state == crate::wayland::ffi::PipePollState::Closed {
                    return match self.try_read(buf)? {
                        Some(n) => Ok(n),
                        None => Ok(0),
                    };
                }
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = slice_ms;
                return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unsupported, "pipe: unsupported platform"));
            }
        }
    }

    pub fn write_chunk(&mut self, data: &[u8], timeout: Duration) -> ToolkitResult<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(n) = self.try_write(data)? {
                return Ok(n);
            }
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Busy, "pipe: write timed out"));
            };
            let slice_ms = rem.as_millis().min(PIPE_POLL_SLICE_MS as u128).max(1) as i32;
            #[cfg(target_os = "linux")]
            {
                let state = crate::wayland::ffi::poll_fd_ready(self.as_fd(), true, slice_ms)?;
                if state == crate::wayland::ffi::PipePollState::Closed {
                    return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Io, "pipe: peer closed"));
                }
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = slice_ms;
                return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unsupported, "pipe: unsupported platform"));
            }
        }
    }

    pub fn write_all_streaming(
        &mut self,
        reader: &mut dyn Read,
        timeout: Duration,
    ) -> ToolkitResult<u64> {
        let mut buf = vec![0u8; PIPE_CHUNK_BYTES];
        let mut total = 0u64;
        loop {
            if self.is_cancelled() {
                return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::PermissionDenied, "pipe: cancelled"));
            }
            let n = reader.read(&mut buf).map_err(|e| {
                ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("pipe: source read: {e}"))
            })?;
            if n == 0 {
                return Ok(total);
            }
            let mut written = 0usize;
            while written < n {
                let wrote = self.write_chunk(&buf[written..n], timeout)?;
                if wrote == 0 {
                    return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Io, "pipe: zero-byte write"));
                }
                written += wrote;
                total += wrote as u64;
            }
        }
    }

    pub fn read_to_vec_bounded(
        &mut self,
        max_bytes: usize,
        timeout: Duration,
    ) -> ToolkitResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut buf = [0u8; PIPE_CHUNK_BYTES];
        let deadline = Instant::now() + timeout;
        loop {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Busy, "pipe: read timed out"));
            };
            let n = self.read_chunk(&mut buf, rem)?;
            if n == 0 {
                return Ok(out);
            }
            let avail = max_bytes.saturating_sub(out.len());
            if avail == 0 {
                return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Overflow, "pipe: payload exceeds limit"));
            }
            out.extend_from_slice(&buf[..n.min(avail)]);
        }
    }

    pub fn pump_from_reader_background(
        mut self,
        mut reader: Box<dyn Read + Send>,
    ) -> crate::concurrency::TaskHandle {
        crate::concurrency::io_ctx(move |ctx| {
            let mut buf = vec![0u8; PIPE_CHUNK_BYTES];
            loop {
                if !ctx.is_alive() || self.is_cancelled() {
                    break;
                }
                let n = match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let mut offset = 0usize;
                while offset < n {
                    if !ctx.is_alive() || self.is_cancelled() {
                        return;
                    }
                    match self.write_chunk(&buf[offset..n], Duration::from_secs(5)) {
                        Ok(0) | Err(_) => return,
                        Ok(wrote) => offset += wrote,
                    }
                }
            }
        })
        .named("hextk-pipe-pump")
        .run()
    }
}

impl Read for AsyncPipeStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.try_read(buf) {
            Ok(Some(n)) => Ok(n),
            Ok(None) => Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
            Err(e) => Err(std::io::Error::other(e.to_string())),
        }
    }
}

impl Write for AsyncPipeStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self.try_write(buf) {
            Ok(Some(n)) => Ok(n),
            Ok(None) => Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
            Err(e) => Err(std::io::Error::other(e.to_string())),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Summary of one priority-ordered Wayland display + pipe pump scheduling turn.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PriorityPumpReport {
    pub display_events_drained: usize,
    pub pipe_bytes_written: u64,
    pub completed_pumps: usize,
    pub failed_pumps: usize,
    pub active_pumps: usize,
}

struct ActivePipePump {
    generation: u64,
    stream: AsyncPipeStream,
    source: Box<dyn Read + Send>,
    buf: Vec<u8>,
    pos: usize,
    len: usize,
    eof: bool,
}

/// Non-starving scheduler that always drains display events before writing bounded pipe chunks.
/// Each active stream owns one fixed PIPE_CHUNK_BYTES buffer for strict O(1) memory usage.
#[derive(Default)]
pub struct PriorityPipeScheduler {
    pumps: VecDeque<ActivePipePump>,
}

impl PriorityPipeScheduler {
    pub fn new() -> Self {
        Self { pumps: VecDeque::new() }
    }

    pub fn enqueue(
        &mut self,
        generation: u64,
        stream: AsyncPipeStream,
        source: Box<dyn Read + Send>,
    ) {
        self.pumps.push_back(ActivePipePump {
            generation,
            stream,
            source,
            buf: vec![0u8; PIPE_CHUNK_BYTES],
            pos: 0,
            len: 0,
            eof: false,
        });
    }

    pub fn cancel_generation(&mut self, generation: u64) {
        self.pumps.retain(|pump| {
            if pump.generation == generation {
                pump.stream.cancel();
                false
            } else {
                true
            }
        });
    }

    pub fn active_count(&self) -> usize {
        self.pumps.len()
    }

    pub fn pump_step_with_priority(
        &mut self,
        mut drain_display: impl FnMut() -> usize,
        chunk_budget: usize,
    ) -> PriorityPumpReport {
        let mut report = PriorityPumpReport::default();
        report.display_events_drained += drain_display_exhaustively(&mut drain_display);

        let budget = chunk_budget.max(1);
        let mut steps = 0usize;
        let mut inspected = 0usize;
        let initial_len = self.pumps.len();

        while steps < budget && inspected < initial_len.max(budget) {
            let Some(mut pump) = self.pumps.pop_front() else {
                break;
            };
            inspected += 1;

            if pump.stream.is_cancelled() {
                report.failed_pumps += 1;
                continue;
            }

            if pump.pos == pump.len && !pump.eof {
                match pump.source.read(&mut pump.buf) {
                    Ok(0) => {
                        pump.eof = true;
                        report.completed_pumps += 1;
                        continue;
                    }
                    Ok(n) => {
                        pump.pos = 0;
                        pump.len = n;
                    }
                    Err(_) => {
                        report.failed_pumps += 1;
                        continue;
                    }
                }
            }

            if pump.pos < pump.len {
                match pump.stream.try_write(&pump.buf[pump.pos..pump.len]) {
                    Ok(Some(0)) => {
                        report.failed_pumps += 1;
                        continue;
                    }
                    Ok(Some(wrote)) => {
                        pump.pos += wrote;
                        report.pipe_bytes_written += wrote as u64;
                        steps += 1;
                        self.pumps.push_back(pump);
                        report.display_events_drained +=
                            drain_display_exhaustively(&mut drain_display);
                    }
                    Ok(None) => {
                        self.pumps.push_back(pump);
                    }
                    Err(_) => {
                        report.failed_pumps += 1;
                    }
                }
            }
        }

        report.display_events_drained += drain_display_exhaustively(&mut drain_display);
        report.active_pumps = self.pumps.len();
        report
    }
}

fn drain_display_exhaustively(drain_display: &mut impl FnMut() -> usize) -> usize {
    let mut total = 0usize;
    for _ in 0..MAX_PRIORITY_DISPLAY_PASSES {
        let drained = drain_display();
        total += drained;
        if drained == 0 {
            break;
        }
    }
    total
}

fn unavail() -> ClipboardError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: unavailable") }
fn closed() -> ClipboardError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: closed") }
fn invalid() -> ClipboardError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "clipboard: invalid value") }
fn stale() -> ClipboardError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "clipboard: stale") }
fn is_fatal(e: &ClipboardError) -> bool { e.has_tag("clipboard: closed") || e.domain() == ErrorDomain::Toolkit }

#[derive(Clone)]
pub struct ClipboardServer {
    pub targets: Vec<SelectionTarget>,
    pub get: Rc<dyn Fn(&SelectionTarget) -> Result<SelectionData, ClipboardError>>,
    pub lost: Rc<dyn Fn()>,
    pub stream_open: Option<ClipboardStreamOpen>,
}

impl ClipboardServer {
    pub fn with_stream_open(mut self, stream_open: ClipboardStreamOpen) -> Self {
        self.stream_open = Some(stream_open);
        self
    }
}

pub trait ClipboardBackend {
    fn supports_owner_change_notifications(&self, _display: &GdkDisplay) -> bool { false }
    fn owns(&self, _selection: SelectionTarget) -> ClipboardFuture<bool> { Box::pin(async { Err(unavail()) }) }
    fn claim(&self, selection: SelectionTarget, server: ClipboardServer) -> ClipboardFuture<bool>;
    fn release(&self, selection: SelectionTarget) -> ClipboardFuture<()>;
    fn set_store_targets(&self, selection: SelectionTarget, targets: Option<Vec<SelectionTarget>>) -> ClipboardFuture<()>;
    fn request(&self, selection: SelectionTarget, target: SelectionTarget) -> ClipboardFuture<SelectionData>;
    fn targets(&self, selection: SelectionTarget) -> ClipboardFuture<Vec<SelectionTarget>>;
    fn store(&self, targets: Vec<SelectionTarget>) -> ClipboardFuture<()>;

    fn open_read_stream(
        &self,
        selection: SelectionTarget,
        target: SelectionTarget,
    ) -> ClipboardFuture<AsyncPipeStream> {
        let req = self.request(selection, target);
        Box::pin(async move {
            let data = req.await?;
            let bytes = data.data().ok_or_else(unavail)?.to_vec();
            let (reader, writer) = AsyncPipeStream::pipe_pair()?;
            writer
                .pump_from_reader_background(Box::new(std::io::Cursor::new(bytes)))
                .detach();
            Ok(reader)
        })
    }

    fn write_stream(
        &self,
        _selection: SelectionTarget,
        _target: SelectionTarget,
    ) -> ClipboardFuture<AsyncPipeStream> {
        Box::pin(async { Err(unavail()) })
    }
}

struct ServedClaim {
    selection: X11Atom,
    offer: Arc<X11SelectionOffer>,
    targets: Vec<(X11Atom, SelectionTarget)>,
    server: ClipboardServer,
}

struct X11BackendState {
    worker: X11SelectionWorker,
    timestamp: Rc<dyn Fn() -> u32>,
    context: WeakMainContext,
    claims: RefCell<Vec<ServedClaim>>,
    serving: Cell<bool>,
    last_times: RefCell<Vec<(X11Atom, u32)>>,
}

#[derive(Clone)]
pub struct X11ClipboardBackend(Rc<X11BackendState>);

impl X11ClipboardBackend {
    pub fn new(context: MainContext, worker: X11SelectionWorker, timestamp: Rc<dyn Fn() -> u32>) -> Self {
        Self(Rc::new(X11BackendState {
            worker, timestamp, context: context.downgrade(),
            claims: RefCell::new(Vec::new()), serving: Cell::new(false), last_times: RefCell::new(Vec::new()),
        }))
    }

    pub fn connect(context: MainContext, display: &GdkDisplay, timestamp: Rc<dyn Fn() -> u32>) -> Result<Self, ClipboardError> {
        display.native_display().ok_or_else(unavail)?;
        let name = display.name().to_owned();
        let addr = crate::x11::X11Display::parse(&name).map_err(native)?;
        let cookie = crate::toolkit_init::xauthority_cookie(&name);
        let worker = X11SelectionWorker::with_factory(move || {
            let mut conn = crate::x11::X11Connection::connect(addr, cookie.as_ref(), Duration::from_secs(5))?;
            let geom = crate::x11::X11WindowGeometry { x: 0, y: 0, width: 1, height: 1 };
            let (win, _) = conn.create_window(geom, crate::x11::X11EventMask::PROPERTY_CHANGED)?;
            crate::x11_selection::X11SelectionSession::new(conn, win)
        }).map_err(native)?;
        Ok(Self::new(context, worker, timestamp))
    }

    async fn op(&self, op: X11SelectionOperation) -> Result<X11SelectionReply, ClipboardError> {
        self.0.worker.submit(op).map_err(native)?.await.map_err(native)
    }

    async fn time(&self, selection: X11Atom) -> Result<u32, ClipboardError> {
        let mut t = match (self.0.timestamp)() {
            crate::gdk_desktop::GDK_CURRENT_TIME => match self.op(X11SelectionOperation::ServerTime).await? {
                X11SelectionReply::ServerTime(t) => t,
                _ => return Err(unavail()),
            },
            t => t,
        };
        let mut last_times = self.0.last_times.borrow_mut();
        match last_times.iter_mut().find(|(k, _)| *k == selection) {
            Some((_, last)) => {
                let behind = last.wrapping_sub(t);
                if behind != 0 && behind < (1 << (u32::BITS - 1)) { t = *last; }
                *last = t;
            }
            None => last_times.push((selection, t)),
        }
        Ok(t)
    }

    async fn atom(&self, tgt: &SelectionTarget) -> Result<X11Atom, ClipboardError> {
        let name = X11AtomName::new(tgt.name().as_bytes().to_vec()).map_err(native)?;
        match self.op(X11SelectionOperation::InternAtom(name)).await? {
            X11SelectionReply::Atom(a) => Ok(a),
            _ => Err(unavail()),
        }
    }

    async fn atoms(&self, targets: &[SelectionTarget]) -> Result<Vec<X11Atom>, ClipboardError> {
        let mut out = Vec::with_capacity(targets.len());
        for t in targets { out.push(self.atom(t).await?); }
        Ok(out)
    }

    async fn name(&self, op: X11SelectionOperation) -> Result<SelectionTarget, ClipboardError> {
        match self.op(op).await? {
            X11SelectionReply::AtomName(n) => target(std::str::from_utf8(n.as_bytes()).map_err(|_| invalid())?),
            _ => Err(unavail()),
        }
    }

    fn start_serving(&self) -> Result<(), ClipboardError> {
        if self.0.serving.get() { return Ok(()); }
        let ctx = live_context(&self.0.context)?;
        self.0.serving.set(true);
        let (notices, weak) = (self.0.worker.notices(), Rc::downgrade(&self.0));
        ctx.spawn_local(async move {
            while let Some(notice) = notices.next().await {
                let Some(state) = weak.upgrade() else { return };
                let b = X11ClipboardBackend(state);
                match notice {
                    X11SelectionNotice::Request(req) => b.answer(req).await,
                    X11SelectionNotice::Cleared { selection, offer } => b.lost(selection, &offer),
                }
            }
        });
        Ok(())
    }

    async fn answer(&self, req: X11SelectionDeferredRequest) {
        let claim = self.0.claims.borrow().iter()
            .find(|c| Arc::ptr_eq(&c.offer, &req.offer))
            .map(|c| (c.targets.clone(), c.server.clone()));
        let mut values = Vec::new();
        if let Some((targets, server)) = claim {
            for atom in &req.targets {
                let Some((_, name)) = targets.iter().find(|(k, _)| k == atom) else { continue };
                let Ok(data) = (server.get)(name) else { continue };
                if let Ok(v) = self.large_target(*atom, &data).await { values.push(v); }
            }
        }
        let _ = self.op(X11SelectionOperation::Answer { serial: req.serial, values }).await;
    }

    async fn large_target(&self, target: X11Atom, data: &SelectionData) -> Result<X11SelectionLargeTarget, ClipboardError> {
        let (Some(dt), Some(fmt), Some(bytes)) = (data.data_type(), data.format(), data.data()) else {
            return Err(unavail());
        };
        if data.get_length() < 0 { return Err(unavail()); }
        Ok(X11SelectionLargeTarget {
            target, property_type: self.atom(dt).await?,
            data: X11SelectionPayload::new(fmt, bytes).map_err(native)?,
        })
    }

    fn lost(&self, selection: X11Atom, offer: &Arc<X11SelectionOffer>) {
        let lost = {
            let mut claims = self.0.claims.borrow_mut();
            claims.iter().position(|c| c.selection == selection && Arc::ptr_eq(&c.offer, offer))
                .map(|i| claims.remove(i))
        };
        if let Some(c) = lost { (c.server.lost)(); }
    }
}

impl ClipboardBackend for X11ClipboardBackend {
    fn owns(&self, selection: SelectionTarget) -> ClipboardFuture<bool> {
        let b = self.clone();
        Box::pin(async move {
            let a = b.atom(&selection).await?;
            match b.op(X11SelectionOperation::Owns(a)).await? {
                X11SelectionReply::Owns(v) => Ok(v),
                _ => Err(unavail()),
            }
        })
    }

    fn claim(&self, selection: SelectionTarget, server: ClipboardServer) -> ClipboardFuture<bool> {
        let b = self.clone();
        Box::pin(async move {
            let sel = b.atom(&selection).await?;
            let atoms = b.atoms(&server.targets).await?;
            let offer = Arc::new(X11SelectionOffer::new_deferred(atoms.clone()).map_err(native)?);
            b.start_serving()?;
            let time_ms = b.time(sel).await?;
            let pending = b.0.worker.submit(X11SelectionOperation::Claim {
                selection: sel, offer: offer.clone(), time_ms,
            }).map_err(native)?;
            let reply = match pending.await {
                Err(ref e) if e.has_tag("x11 selection: invalid") => return Ok(false),
                r => r.map_err(native)?,
            };
            let X11SelectionReply::Claimed(rep) = reply else { return Err(unavail()) };
            if rep.confirmed {
                let targets = atoms.into_iter().zip(server.targets.clone()).collect();
                let mut claims = b.0.claims.borrow_mut();
                claims.retain(|c| c.selection != sel);
                claims.push(ServedClaim { selection: sel, offer, targets, server });
            }
            Ok(rep.confirmed)
        })
    }

    fn release(&self, selection: SelectionTarget) -> ClipboardFuture<()> {
        let b = self.clone();
        Box::pin(async move {
            let sel = b.atom(&selection).await?;
            match b.op(X11SelectionOperation::ReleaseOwned(sel)).await? {
                X11SelectionReply::ReleasedOwned(_) => {
                    b.0.claims.borrow_mut().retain(|c| c.selection != sel);
                    Ok(())
                }
                _ => Err(unavail()),
            }
        })
    }

    fn set_store_targets(&self, selection: SelectionTarget, targets: Option<Vec<SelectionTarget>>) -> ClipboardFuture<()> {
        let b = self.clone();
        Box::pin(async move {
            let sel = b.atom(&selection).await?;
            let targets = match targets {
                Some(t) => Some(store_policy(b.atoms(&t).await?)),
                None => None,
            };
            match b.op(X11SelectionOperation::SetStoreTargets { selection: sel, targets }).await? {
                X11SelectionReply::StoreTargetsSet(_) => Ok(()),
                _ => Err(unavail()),
            }
        })
    }

    fn request(&self, selection: SelectionTarget, tgt: SelectionTarget) -> ClipboardFuture<SelectionData> {
        let b = self.clone();
        Box::pin(async move {
            let (sel_a, tgt_a) = (b.atom(&selection).await?, b.atom(&tgt).await?);
            let pending = b.0.worker.submit(X11SelectionOperation::Read {
                selection: sel_a, target: tgt_a, time_ms: b.time(sel_a).await?, timeout: CLIPBOARD_TIMEOUT,
            }).map_err(native)?;
            let X11SelectionReply::Value(val) = pending.await.map_err(clipboard_read_error)? else {
                return Err(unavail());
            };
            let dt = b.name(X11SelectionOperation::AtomName(val.property_type)).await?;
            let fmt = match val.format {
                8 => SelectionFormat::Bits8, 16 => SelectionFormat::Bits16, 32 => SelectionFormat::Bits32,
                _ => return Err(invalid()),
            };
            let mut data = SelectionData::new(selection, tgt);
            data.set(dt, fmt, &val.bytes);
            Ok(data)
        })
    }

    fn targets(&self, selection: SelectionTarget) -> ClipboardFuture<Vec<SelectionTarget>> {
        let b = self.clone();
        Box::pin(async move {
            let data = b.request(selection, target("TARGETS")?).await?;
            let mut out = Vec::new();
            for id in data.targets(SelectionByteOrder::Little).map_err(codec)? {
                out.push(b.name(X11SelectionOperation::AtomNameId(id)).await?);
            }
            Ok(out)
        })
    }

    fn store(&self, targets: Vec<SelectionTarget>) -> ClipboardFuture<()> {
        let b = self.clone();
        Box::pin(async move {
            let targets = store_policy(b.atoms(&targets).await?);
            let clip = b.atom(&target(CLIPBOARD_SELECTION_NAME)?).await?;
            match b.op(X11SelectionOperation::Store {
                time_ms: b.time(clip).await?, timeout: CLIPBOARD_STORE_TIMEOUT, targets,
            }).await? {
                X11SelectionReply::Stored(r) if matches!(
                    r.outcome,
                    X11SelectionStoreOutcome::Acknowledged
                        | X11SelectionStoreOutcome::ManagerAbsent
                        | X11SelectionStoreOutcome::OwnerChanged
                ) => Ok(()),
                X11SelectionReply::Stored(r) => Err(ToolkitError::message(
                    ErrorDomain::Native, ErrorKind::Native,
                    format!("clipboard: native: {:?}", format!("clipboard manager: {:?}", r.outcome)),
                )),
                _ => Err(unavail()),
            }
        })
    }

    fn open_read_stream(
        &self,
        selection: SelectionTarget,
        tgt: SelectionTarget,
    ) -> ClipboardFuture<AsyncPipeStream> {
        let b = self.clone();
        Box::pin(async move {
            let (sel_a, tgt_a) = (b.atom(&selection).await?, b.atom(&tgt).await?);
            let time_ms = b.time(sel_a).await?;
            let (reader, writer) = AsyncPipeStream::pipe_pair()?;
            let pending = b
                .0
                .worker
                .submit(X11SelectionOperation::ReadStream {
                    selection: sel_a,
                    target: tgt_a,
                    time_ms,
                    timeout: CLIPBOARD_TIMEOUT,
                    writer,
                })
                .map_err(native)?;
            if let Ok(ctx) = live_context(&b.0.context) {
                ctx.spawn_local(async move {
                    let _ = pending.await;
                });
            }
            Ok(reader)
        })
    }

    fn write_stream(
        &self,
        selection: SelectionTarget,
        tgt: SelectionTarget,
    ) -> ClipboardFuture<AsyncPipeStream> {
        let b = self.clone();
        Box::pin(async move {
            let (reader, writer) = AsyncPipeStream::pipe_pair()?;
            let shared_reader = Arc::new(Mutex::new(Some(reader)));
            let sel_clone = selection.clone();
            let tgt_clone = tgt.clone();
            let reader_for_get = shared_reader.clone();
            let get: Rc<dyn Fn(&SelectionTarget) -> Result<SelectionData, ClipboardError>> =
                Rc::new(move |req| {
                    let mut stream = reader_for_get
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take())
                        .ok_or_else(unavail)?;
                    let bytes = stream.read_to_vec_bounded(STREAM_DRAIN_LIMIT_BYTES, CLIPBOARD_TIMEOUT)?;
                    let mut data = SelectionData::new(sel_clone.clone(), req.clone());
                    data.set(tgt_clone.clone(), SelectionFormat::Bits8, &bytes);
                    Ok(data)
                });
            let stream_open: ClipboardStreamOpen = Arc::new(move |_| {
                let stream = shared_reader
                    .lock()
                    .ok()
                    .and_then(|mut g| g.take())
                    .ok_or_else(unavail)?;
                Ok(Box::new(stream) as Box<dyn Read + Send>)
            });
            let server = ClipboardServer {
                targets: vec![tgt],
                get,
                lost: Rc::new(|| {}),
                stream_open: Some(stream_open),
            };
            if !b.claim(selection, server).await? {
                return Err(unavail());
            }
            Ok(writer)
        })
    }
}

fn store_policy(targets: Vec<X11Atom>) -> X11SelectionStoreTargets {
    if targets.is_empty() { X11SelectionStoreTargets::All } else { X11SelectionStoreTargets::Selected(targets) }
}

struct RuntimeServices {
    context: WeakMainContext,
    backend: Option<Rc<dyn ClipboardBackend>>,
    timestamp: Rc<dyn Fn() -> u32>,
    native: RefCell<Vec<(GdkDisplay, Rc<dyn ClipboardBackend>)>>,
    #[allow(dead_code)]
    uris: SelectionUriService,
    #[allow(dead_code)]
    locale: SelectionTextLocale,
}

struct RuntimeInner {
    context: MainContext,
    services: Rc<RuntimeServices>,
    clipboards: RefCell<Vec<Rc<ClipboardInner>>>,
}

#[derive(Clone)]
pub struct ClipboardRuntime(Rc<RuntimeInner>);

#[cfg(target_os = "linux")]
#[derive(Clone)]
pub(crate) struct WaylandClipboardBackend {
    context: WeakMainContext,
    primary: Rc<RefCell<Option<ClipboardServer>>>,
    local_claim: Rc<RefCell<Option<(u64, ClipboardServer)>>>,
    worker: crate::x11_worker::X11Worker,
    bridge: crate::wayland::WaylandClipboardBridge,
}

#[cfg(target_os = "linux")]
impl WaylandClipboardBackend {
    fn new(
        context: WeakMainContext,
        worker: crate::x11_worker::X11Worker,
        bridge: crate::wayland::WaylandClipboardBridge,
    ) -> Self {
        Self {
            context,
            worker,
            bridge,
            primary: Rc::default(),
            local_claim: Rc::default(),
        }
    }

    async fn sync_worker(&self) {
        if let Ok(fut) = self.worker.submit(crate::x11_worker::X11Operation::Synchronize) { let _ = fut.await; }
    }

    fn target_to_wayland_mimes(name: &str) -> Vec<String> {
        match name {
            "UTF8_STRING" | "COMPOUND_TEXT" | "TEXT" | "STRING" => {
                vec!["text/plain;charset=utf-8".into(), "text/plain".into(), name.into()]
            }
            "text/plain;charset=utf-8" => {
                vec!["text/plain;charset=utf-8".into(), "text/plain".into(), "UTF8_STRING".into()]
            }
            other => vec![other.into()],
        }
    }

    fn match_local_target(targets: &[SelectionTarget], mime: &str) -> Option<SelectionTarget> {
        if let Some(exact) = targets.iter().find(|t| t.name().eq_ignore_ascii_case(mime)) {
            return Some(exact.clone());
        }
        targets
            .iter()
            .find(|t| {
                Self::target_to_wayland_mimes(t.name())
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(mime))
            })
            .cloned()
    }

    fn resolve_offer_mime(&self, req: &str) -> String {
        let mimes = self.bridge.available_mimes();
        let candidates = Self::target_to_wayland_mimes(req);
        for c in &candidates {
            if let Some(m) = mimes.iter().find(|m| m.eq_ignore_ascii_case(c)) { return m.clone(); }
        }
        candidates.into_iter().next().unwrap_or_else(|| req.to_owned())
    }
}

#[cfg(target_os = "linux")]
impl ClipboardBackend for WaylandClipboardBackend {
    fn owns(&self, sel: SelectionTarget) -> ClipboardFuture<bool> {
        let owned = if sel.name() == "PRIMARY" { self.primary.borrow().is_some() } else { self.bridge.owns_selection() };
        Box::pin(async move { Ok(owned) })
    }

    fn claim(&self, sel: SelectionTarget, server: ClipboardServer) -> ClipboardFuture<bool> {
        if sel.name() == "PRIMARY" {
            self.primary.replace(Some(server));
            return Box::pin(async { Ok(true) });
        }
        let b = self.clone();
        Box::pin(async move {
            let mut mimes = Vec::new();
            for tgt in &server.targets {
                for mime in Self::target_to_wayland_mimes(tgt.name()) {
                    if !mimes.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&mime)) {
                        mimes.push(mime);
                    }
                }
            }
            let stream_open = server.stream_open.clone().map(|open| {
                let targets = server.targets.clone();
                Arc::new(move |mime: &str| {
                    let matched = WaylandClipboardBackend::match_local_target(&targets, mime)
                        .ok_or_else(unavail)?;
                    open(&matched)
                }) as crate::wayland::WaylandStreamOpen
            });

            let loop_handle = live_context(&b.context)
                .ok()
                .and_then(|c| c.default_main_loop())
                .map(|m| m.handle());
            let ui_claim = b.local_claim.clone();
            let send_queue: Arc<Mutex<(VecDeque<(u64, String, AsyncPipeStream)>, Option<Waker>, bool)>> =
                Arc::new(Mutex::new((VecDeque::new(), None, false)));
            let send_queue_tx = send_queue.clone();
            let send_handler: crate::wayland::WaylandSendHandler =
                Arc::new(move |generation, mime, stream| {
                    let waker = if let Ok(mut q) = send_queue_tx.lock() {
                        q.0.push_back((generation, mime, stream));
                        q.1.take()
                    } else {
                        None
                    };
                    if let Some(w) = waker {
                        w.wake();
                    }
                    if let Some(handle) = &loop_handle {
                        let _ = handle.post(|| {});
                    }
                });

            let generation = b
                .bridge
                .set_local_offer(mimes, stream_open, Some(send_handler));
            ui_claim.replace(Some((generation, server)));

            if let Ok(ctx) = live_context(&b.context) {
                let claim_ref = b.local_claim.clone();
                let bridge_ref = b.bridge.clone();
                ctx.spawn_local(async move {
                    loop {
                        let next_item = std::future::poll_fn(|cx| {
                            let Ok(mut q) = send_queue.lock() else {
                                return Poll::Ready(None);
                            };
                            if let Some(item) = q.0.pop_front() {
                                return Poll::Ready(Some(item));
                            }
                            if q.2 || !bridge_ref.owns_generation(generation) {
                                return Poll::Ready(None);
                            }
                            q.1 = Some(cx.waker().clone());
                            Poll::Pending
                        })
                        .await;
                        let Some((req_gen, mime, writer)) = next_item else {
                            break;
                        };
                        let active = claim_ref.borrow().clone();
                        let Some((cur_gen, srv)) = active else { continue };
                        if cur_gen != req_gen {
                            continue;
                        }
                        if let Some(matched) =
                            WaylandClipboardBackend::match_local_target(&srv.targets, &mime)
                            && let Ok(data) = (srv.get)(&matched)
                            && let Some(bytes) = data.data()
                        {
                            writer
                                .pump_from_reader_background(Box::new(std::io::Cursor::new(
                                    bytes.to_vec(),
                                )))
                                .detach();
                        }
                    }
                });
            }
            b.sync_worker().await;
            Ok(true)
        })
    }

    fn release(&self, sel: SelectionTarget) -> ClipboardFuture<()> {
        if sel.name() == "PRIMARY" { self.primary.take(); return Box::pin(async { Ok(()) }); }
        let b = self.clone();
        Box::pin(async move {
            b.local_claim.take();
            b.bridge.release_local_selection();
            b.sync_worker().await;
            Ok(())
        })
    }

    fn set_store_targets(&self, _: SelectionTarget, _: Option<Vec<SelectionTarget>>) -> ClipboardFuture<()> {
        Box::pin(async { Ok(()) })
    }

    fn open_read_stream(
        &self,
        sel: SelectionTarget,
        tgt: SelectionTarget,
    ) -> ClipboardFuture<AsyncPipeStream> {
        if sel.name() == "PRIMARY" {
            let p = self.primary.borrow().clone();
            return Box::pin(async move {
                let srv = p.ok_or_else(unavail)?;
                let (reader, writer) = AsyncPipeStream::pipe_pair()?;
                if let Some(open) = &srv.stream_open {
                    let src = open(&tgt)?;
                    writer.pump_from_reader_background(src).detach();
                } else {
                    let data = (srv.get)(&tgt)?;
                    let bytes = data.data().ok_or_else(unavail)?.to_vec();
                    writer
                        .pump_from_reader_background(Box::new(std::io::Cursor::new(bytes)))
                        .detach();
                }
                Ok(reader)
            });
        }
        let b = self.clone();
        Box::pin(async move {
            if b.bridge.owns_selection()
                && let Some((_, srv)) = b.local_claim.borrow().clone()
                && let Some(matched) = Self::match_local_target(&srv.targets, tgt.name())
            {
                let (reader, writer) = AsyncPipeStream::pipe_pair()?;
                if let Some(open) = &srv.stream_open {
                    let src = open(&matched)?;
                    writer.pump_from_reader_background(src).detach();
                } else {
                    let data = (srv.get)(&matched)?;
                    let bytes = data.data().ok_or_else(unavail)?.to_vec();
                    writer
                        .pump_from_reader_background(Box::new(std::io::Cursor::new(bytes)))
                        .detach();
                }
                return Ok(reader);
            }
            b.sync_worker().await;
            let mime = b.resolve_offer_mime(tgt.name());
            let rx = b.bridge.request_read_stream(mime);
            b.sync_worker().await;
            crate::concurrency::offload_io(move || rx.recv_timeout(CLIPBOARD_TIMEOUT))
                .await
                .map_err(|_| unavail())?
                .map_err(|_| unavail())?
        })
    }

    fn write_stream(
        &self,
        sel: SelectionTarget,
        tgt: SelectionTarget,
    ) -> ClipboardFuture<AsyncPipeStream> {
        let b = self.clone();
        Box::pin(async move {
            let (reader, writer) = AsyncPipeStream::pipe_pair()?;
            let shared_reader = Arc::new(Mutex::new(Some(reader)));
            let sel_clone = sel.clone();
            let tgt_clone = tgt.clone();
            let reader_for_get = shared_reader.clone();
            let get: Rc<dyn Fn(&SelectionTarget) -> Result<SelectionData, ClipboardError>> =
                Rc::new(move |req| {
                    let mut stream = reader_for_get
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take())
                        .ok_or_else(unavail)?;
                    let bytes = stream.read_to_vec_bounded(STREAM_DRAIN_LIMIT_BYTES, CLIPBOARD_TIMEOUT)?;
                    let mut data = SelectionData::new(sel_clone.clone(), req.clone());
                    data.set(tgt_clone.clone(), SelectionFormat::Bits8, &bytes);
                    Ok(data)
                });
            let stream_open: ClipboardStreamOpen = Arc::new(move |_| {
                let stream = shared_reader
                    .lock()
                    .ok()
                    .and_then(|mut g| g.take())
                    .ok_or_else(unavail)?;
                Ok(Box::new(stream) as Box<dyn Read + Send>)
            });
            let server = ClipboardServer {
                targets: vec![tgt],
                get,
                lost: Rc::new(|| {}),
                stream_open: Some(stream_open),
            };
            if !b.claim(sel, server).await? {
                return Err(unavail());
            }
            Ok(writer)
        })
    }

    fn request(&self, sel: SelectionTarget, tgt: SelectionTarget) -> ClipboardFuture<SelectionData> {
        if sel.name() == "PRIMARY" {
            let p = self.primary.borrow().clone();
            return Box::pin(async move { (p.ok_or_else(unavail)?.get)(&tgt) });
        }
        let b = self.clone();
        Box::pin(async move {
            let mut stream = b.open_read_stream(sel.clone(), tgt.clone()).await?;
            let bytes = crate::concurrency::offload_io(move || {
                stream.read_to_vec_bounded(STREAM_DRAIN_LIMIT_BYTES, CLIPBOARD_TIMEOUT)
            })
            .await
            .map_err(|_| unavail())??;
            let mut data = SelectionData::new(sel, tgt.clone());
            data.set(tgt, SelectionFormat::Bits8, &bytes);
            Ok(data)
        })
    }

    fn targets(&self, sel: SelectionTarget) -> ClipboardFuture<Vec<SelectionTarget>> {
        if sel.name() == "PRIMARY" {
            let t = self.primary.borrow().as_ref().map(|s| s.targets.clone()).unwrap_or_default();
            return Box::pin(async move { Ok(t) });
        }
        let b = self.clone();
        Box::pin(async move {
            b.sync_worker().await;
            let mut out = Vec::new();
            let mut has_utf8 = false;
            for m in b.bridge.available_mimes() {
                if m.eq_ignore_ascii_case("text/plain;charset=utf-8") || m.eq_ignore_ascii_case("text/plain") {
                    has_utf8 = true;
                }
                if let Ok(s) = SelectionTarget::new(&m) { if !out.contains(&s) { out.push(s); } }
            }
            if has_utf8 {
                for a in ["UTF8_STRING", "text/plain;charset=utf-8", "STRING"] {
                    if let Ok(s) = SelectionTarget::new(a) { if !out.contains(&s) { out.push(s); } }
                }
            }
            Ok(out)
        })
    }

    fn store(&self, _: Vec<SelectionTarget>) -> ClipboardFuture<()> { Box::pin(async { Ok(()) }) }
}

#[cfg(target_os = "windows")]
#[derive(Clone)]
pub(crate) struct Win32ClipboardBackend {
    context: WeakMainContext,
    primary: Rc<RefCell<Option<ClipboardServer>>>,
    local_claim: Rc<RefCell<Option<(u64, ClipboardServer)>>>,
    bridge: crate::win32::clipboard::Win32ClipboardBridge,
}

#[cfg(target_os = "windows")]
impl Win32ClipboardBackend {
    pub(crate) fn new(
        context: WeakMainContext,
        bridge: crate::win32::clipboard::Win32ClipboardBridge,
    ) -> Self {
        Self {
            context,
            bridge,
            primary: Rc::default(),
            local_claim: Rc::default(),
        }
    }

    fn target_to_win32_mimes(name: &str) -> Vec<String> {
        match name {
            "UTF8_STRING" | "COMPOUND_TEXT" | "TEXT" | "STRING" | "text/plain" | "text/plain;charset=utf-8" => {
                vec!["text/plain;charset=utf-8".into()]
            }
            other => vec![other.to_ascii_lowercase()],
        }
    }

    fn match_local_target(targets: &[SelectionTarget], mime: &str) -> Option<SelectionTarget> {
        if let Some(exact) = targets.iter().find(|t| t.name().eq_ignore_ascii_case(mime)) {
            return Some(exact.clone());
        }
        let canon = crate::win32::clipboard::canonical_mime(mime);
        targets
            .iter()
            .find(|t| crate::win32::clipboard::canonical_mime(t.name()) == canon)
            .cloned()
    }
}

#[cfg(target_os = "windows")]
impl ClipboardBackend for Win32ClipboardBackend {
    fn supports_owner_change_notifications(&self, _display: &GdkDisplay) -> bool {
        self.bridge.has_attached_window()
    }

    fn owns(&self, sel: SelectionTarget) -> ClipboardFuture<bool> {
        let owned = if sel.name() == "PRIMARY" {
            self.primary.borrow().is_some()
        } else {
            self.bridge.owns_selection()
        };
        Box::pin(async move { Ok(owned) })
    }

    fn claim(&self, sel: SelectionTarget, server: ClipboardServer) -> ClipboardFuture<bool> {
        if sel.name() == "PRIMARY" {
            self.primary.replace(Some(server));
            return Box::pin(async { Ok(true) });
        }
        let b = self.clone();
        Box::pin(async move {
            let mut mimes = Vec::new();
            for tgt in &server.targets {
                for mime in Self::target_to_win32_mimes(tgt.name()) {
                    if !mimes.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&mime)) {
                        mimes.push(mime);
                    }
                }
            }

            let delayed = b.bridge.has_attached_window();
            let mut eager_payloads = std::collections::HashMap::new();
            if !delayed {
                for mime in &mimes {
                    if let Some(matched) = Self::match_local_target(&server.targets, mime)
                        && let Ok(data) = (server.get)(&matched)
                        && let Some(bytes) = data.data()
                    {
                        eager_payloads.insert(mime.clone(), bytes.to_vec());
                    }
                }
            }

            let loop_handle = live_context(&b.context)
                .ok()
                .and_then(|c| c.default_main_loop())
                .map(|m| m.handle());

            // Route delayed WM_RENDERFORMAT callbacks to the UI MainContext (or directly to stream_open).
            let render_queue: Arc<
                Mutex<(
                    VecDeque<(String, std::sync::mpsc::SyncSender<ToolkitResult<Vec<u8>>>)>,
                    Option<Waker>,
                    bool,
                )>,
            > = Arc::new(Mutex::new((VecDeque::new(), None, false)));
            let lost_queue: Arc<Mutex<(Option<u64>, Option<Waker>)>> =
                Arc::new(Mutex::new((None, None)));

            let provider: crate::win32::clipboard::Win32RenderProvider =
                if let Some(open) = server.stream_open.clone() {
                    let targets = server.targets.clone();
                    Arc::new(move |mime: &str| {
                        let matched = Win32ClipboardBackend::match_local_target(&targets, mime)
                            .ok_or_else(unavail)?;
                        let mut reader = open(&matched)?;
                        let mut out = Vec::new();
                        let mut buf = [0u8; PIPE_CHUNK_BYTES];
                        loop {
                            let n = reader.read(&mut buf).map_err(|e| {
                                ToolkitError::message(
                                    ErrorDomain::Io,
                                    ErrorKind::Io,
                                    format!("clipboard: stream: {e}"),
                                )
                            })?;
                            if n == 0 {
                                break;
                            }
                            if out.len().saturating_add(n) > STREAM_DRAIN_LIMIT_BYTES {
                                return Err(ToolkitError::new(
                                    ErrorDomain::Io,
                                    ErrorKind::Overflow,
                                    "clipboard: payload exceeds limit",
                                ));
                            }
                            out.extend_from_slice(&buf[..n]);
                        }
                        Ok(out)
                    })
                } else {
                    let rq = render_queue.clone();
                    let lh = loop_handle.clone();
                    Arc::new(move |mime: &str| {
                        let (tx, rx) = std::sync::mpsc::sync_channel(1);
                        let waker = if let Ok(mut q) = rq.lock() {
                            q.0.push_back((mime.to_owned(), tx));
                            q.1.take()
                        } else {
                            None
                        };
                        if let Some(w) = waker {
                            w.wake();
                        }
                        if let Some(handle) = &lh {
                            let _ = handle.post(|| {});
                        }
                        rx.recv_timeout(Duration::from_secs(2))
                            .map_err(|_| unavail())?
                    })
                };

            let lq = lost_queue.clone();
            let lh_lost = loop_handle.clone();
            let lost_handler: crate::win32::clipboard::Win32LostHandler = Arc::new(move |lost_gen| {
                let waker = if let Ok(mut g) = lq.lock() {
                    g.0 = Some(lost_gen);
                    g.1.take()
                } else {
                    None
                };
                if let Some(w) = waker {
                    w.wake();
                }
                if let Some(handle) = &lh_lost {
                    let _ = handle.post(|| {});
                }
            });

            let generation = b
                .bridge
                .set_local_offer(mimes, delayed, eager_payloads, Some(provider), Some(lost_handler))
                .map_err(native)?;
            b.local_claim.replace(Some((generation, server)));

            if let Ok(ctx) = live_context(&b.context) {
                let claim_ref = b.local_claim.clone();
                let bridge_ref = b.bridge.clone();
                ctx.spawn_local(async move {
                    loop {
                        let next_item = std::future::poll_fn(|cx| {
                            let Ok(mut q) = render_queue.lock() else {
                                return Poll::Ready(None);
                            };
                            if let Some(item) = q.0.pop_front() {
                                return Poll::Ready(Some(item));
                            }
                            if q.2 || !bridge_ref.owns_generation(generation) {
                                return Poll::Ready(None);
                            }
                            q.1 = Some(cx.waker().clone());
                            Poll::Pending
                        })
                        .await;
                        let Some((mime, reply)) = next_item else {
                            break;
                        };
                        let active = claim_ref.borrow().clone();
                        let res = match active {
                            Some((cur_gen, srv)) if cur_gen == generation => {
                                match Win32ClipboardBackend::match_local_target(&srv.targets, &mime) {
                                    Some(matched) => match (srv.get)(&matched) {
                                        Ok(data) => data
                                            .data()
                                            .map(|bytes| bytes.to_vec())
                                            .ok_or_else(unavail),
                                        Err(e) => Err(e),
                                    },
                                    None => Err(unavail()),
                                }
                            }
                            _ => Err(stale()),
                        };
                        let _ = reply.send(res);
                    }
                });

                let claim_ref_lost = b.local_claim.clone();
                ctx.spawn_local(async move {
                    let lost_gen = std::future::poll_fn(|cx| {
                        let Ok(mut g) = lost_queue.lock() else {
                            return Poll::Ready(None);
                        };
                        if let Some(lg) = g.0.take() {
                            return Poll::Ready(Some(lg));
                        }
                        g.1 = Some(cx.waker().clone());
                        Poll::Pending
                    })
                    .await;
                    if let Some(lg) = lost_gen {
                        let retired = {
                            let mut slot = claim_ref_lost.borrow_mut();
                            if slot.as_ref().is_some_and(|(cur, _)| *cur == lg) {
                                slot.take().map(|(_, srv)| srv)
                            } else {
                                None
                            }
                        };
                        if let Some(srv) = retired {
                            (srv.lost)();
                        }
                    }
                });
            }

            Ok(true)
        })
    }

    fn release(&self, sel: SelectionTarget) -> ClipboardFuture<()> {
        if sel.name() == "PRIMARY" {
            self.primary.take();
            return Box::pin(async { Ok(()) });
        }
        let b = self.clone();
        Box::pin(async move {
            b.local_claim.take();
            b.bridge.release_local_selection().map_err(native)?;
            Ok(())
        })
    }

    fn set_store_targets(
        &self,
        _: SelectionTarget,
        _: Option<Vec<SelectionTarget>>,
    ) -> ClipboardFuture<()> {
        Box::pin(async { Ok(()) })
    }

    fn request(&self, sel: SelectionTarget, tgt: SelectionTarget) -> ClipboardFuture<SelectionData> {
        if sel.name() == "PRIMARY" {
            let p = self.primary.borrow().clone();
            return Box::pin(async move { (p.ok_or_else(unavail)?.get)(&tgt) });
        }
        let b = self.clone();
        Box::pin(async move {
            if b.bridge.owns_selection()
                && let Some((_, srv)) = b.local_claim.borrow().clone()
                && let Some(matched) = Self::match_local_target(&srv.targets, tgt.name())
            {
                return (srv.get)(&matched);
            }
            let bytes = b.bridge.read_mime(tgt.name()).map_err(native)?;
            let mut data = SelectionData::new(sel, tgt.clone());
            data.set(tgt, SelectionFormat::Bits8, &bytes);
            Ok(data)
        })
    }

    fn targets(&self, sel: SelectionTarget) -> ClipboardFuture<Vec<SelectionTarget>> {
        if sel.name() == "PRIMARY" {
            let t = self
                .primary
                .borrow()
                .as_ref()
                .map(|s| s.targets.clone())
                .unwrap_or_default();
            return Box::pin(async move { Ok(t) });
        }
        let b = self.clone();
        Box::pin(async move {
            let mut out = Vec::new();
            let mut has_utf8 = false;
            for m in b.bridge.available_mimes() {
                if m.eq_ignore_ascii_case("text/plain;charset=utf-8")
                    || m.eq_ignore_ascii_case("text/plain")
                {
                    has_utf8 = true;
                }
                if let Ok(s) = SelectionTarget::new(&m)
                    && !out.contains(&s)
                {
                    out.push(s);
                }
            }
            if has_utf8 {
                for alias in ["UTF8_STRING", "text/plain;charset=utf-8", "STRING"] {
                    if let Ok(s) = SelectionTarget::new(alias)
                        && !out.contains(&s)
                    {
                        out.push(s);
                    }
                }
            }
            Ok(out)
        })
    }

    fn store(&self, _: Vec<SelectionTarget>) -> ClipboardFuture<()> {
        let b = self.clone();
        Box::pin(async move {
            let _ = b.bridge.handle_render_all_formats();
            Ok(())
        })
    }
}

impl ClipboardRuntime {
    pub fn new(context: MainContext, backend: Rc<dyn ClipboardBackend>) -> Self {
        Self::with_text_locale(context, backend, SelectionTextLocale::default())
    }

    #[cfg(target_os = "windows")]
    #[allow(dead_code)]
    pub(crate) fn with_win32_bridge(
        context: MainContext,
        bridge: crate::win32::clipboard::Win32ClipboardBridge,
    ) -> Self {
        let backend = Rc::new(Win32ClipboardBackend::new(context.downgrade(), bridge));
        Self::new(context, backend)
    }

    pub(crate) fn with_text_locale(context: MainContext, backend: Rc<dyn ClipboardBackend>, locale: SelectionTextLocale) -> Self {
        Self::with_services(context, Some(backend), Rc::new(|| crate::gdk_desktop::GDK_CURRENT_TIME), locale)
    }

    pub fn native(context: MainContext, timestamp: Rc<dyn Fn() -> u32>) -> Self {
        Self::with_services(context, None, timestamp, SelectionTextLocale::default())
    }

    fn with_services(
        context: MainContext,
        backend: Option<Rc<dyn ClipboardBackend>>,
        timestamp: Rc<dyn Fn() -> u32>,
        locale: SelectionTextLocale,
    ) -> Self {
        Self(Rc::new(RuntimeInner {
            services: Rc::new(RuntimeServices {
                context: context.downgrade(), backend, timestamp,
                native: RefCell::new(Vec::new()), uris: SelectionUriService::new(), locale,
            }),
            context,
            clipboards: RefCell::new(Vec::new()),
        }))
    }

    fn display_backend(&self, display: &GdkDisplay) -> Result<Rc<dyn ClipboardBackend>, ClipboardError> {
        let svc = &self.0.services;
        if let Some(b) = &svc.backend { return Ok(b.clone()); }
        if let Some(b) = svc.native.borrow().iter().find(|(k, _)| k == display).map(|(_, b)| b.clone()) {
            return Ok(b);
        }
        #[cfg(target_os = "linux")]
        let native_backend: Option<Rc<dyn ClipboardBackend>> = display.native_display().and_then(|n| {
            let w = n.worker();
            w.wayland_clipboard().map(|br| {
                Rc::new(WaylandClipboardBackend::new(svc.context.clone(), w, br))
                    as Rc<dyn ClipboardBackend>
            })
        });
        #[cfg(target_os = "windows")]
        let native_backend: Option<Rc<dyn ClipboardBackend>> = {
            let bridge = display
                .native_display()
                .and_then(|n| n.worker().win32_clipboard())
                .unwrap_or_default();
            Some(Rc::new(Win32ClipboardBackend::new(svc.context.clone(), bridge)))
        };
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let native_backend: Option<Rc<dyn ClipboardBackend>> = None;
        let b: Rc<dyn ClipboardBackend> = match native_backend {
            Some(b) => b,
            None => Rc::new(X11ClipboardBackend::connect(self.0.context.clone(), display, svc.timestamp.clone())?),
        };
        svc.native.borrow_mut().push((display.clone(), b.clone()));
        Ok(b)
    }

    pub fn context(&self) -> MainContext { self.0.context.clone() }

    pub(crate) fn handle_owner_change(&self, event: &crate::gdk_event::GdkEvent) -> Result<(), ClipboardError> {
        let win = event.get_window().ok_or_else(invalid)?;
        let sel = owner_change_selection(event)?;
        win.display().ensure_open().map_err(|_| closed())?;
        let known = self.0.clipboards.borrow().iter()
            .find(|c| &c.display == win.display() && c.selection.name() == sel).cloned();
        match known { Some(c) => Clipboard(c).emit_owner_change(event), None => Ok(()) }
    }

    pub(crate) fn get_for_display(&self, display: &GdkDisplay, selection: SelectionTarget) -> Result<Clipboard, ClipboardError> {
        display.ensure_open().map_err(|_| closed())?;
        if let Some(c) = self.0.clipboards.borrow().iter()
            .find(|o| o.display == *display && o.selection == selection).cloned()
        {
            return Ok(Clipboard(c));
        }
        let backend = self.display_backend(display)?;
        let clip = Clipboard(Rc::new(ClipboardInner {
            services: self.0.services.clone(), backend, display: display.clone(), selection,
            provider: RefCell::new(None), busy: Cell::new(false), busy_waiters: RefCell::new(Vec::new()),
            provider_changed: Signal::new(), owner_changed: Signal::new(), owner_changed_after: Signal::new(),
            owner_change_stops: RefCell::new(Vec::new()), cached_targets: RefCell::new(None), storable: RefCell::new(None),
        }));
        self.0.clipboards.borrow_mut().push(clip.0.clone());
        if let Some(native) = display.native_display() {
            let weak = clip.downgrade();
            native.connect_closed(move |_| { if let Some(c) = weak.upgrade() { c.display_closed(); } });
        }
        Ok(clip)
    }

    pub fn get_default(&self, display: &GdkDisplay) -> Result<Clipboard, ClipboardError> {
        self.get_for_display(display, target(CLIPBOARD_SELECTION_NAME)?)
    }

    pub fn get(&self, display: &GdkDisplay, selection: SelectionTarget) -> Result<Clipboard, ClipboardError> {
        self.get_for_display(display, selection)
    }
}

fn owner_change_selection(event: &crate::gdk_event::GdkEvent) -> Result<&str, ClipboardError> {
    if event.get_event_type() != crate::gdk_event::GdkEventType::OwnerChange { return Err(invalid()); }
    match event.payload() {
        crate::gdk_event::GdkEventPayload::OwnerChange { selection, .. } => {
            Ok(selection.as_ref().map_or(CLIPBOARD_SELECTION_NAME, |s| s.as_str()))
        }
        _ => Err(invalid()),
    }
}

struct OwnerInner {
    payload: Box<dyn Any>,
    clipboards: RefCell<Vec<Weak<ClipboardInner>>>,
}

impl Drop for OwnerInner {
    fn drop(&mut self) {
        let id = self as *const OwnerInner;
        for weak in self.clipboards.get_mut().drain(..) {
            let Some(inner) = weak.upgrade() else { continue };
            let clip = Clipboard(inner);
            let Some(p) = clip.provider() else { continue };
            if !p.owner.as_ref().is_some_and(|o| o.as_ptr() == id) { continue; }
            p.orphaned.set(true);
            clip.owner_change_default();
            let expected = Rc::downgrade(&p);
            if let Ok(ctx) = live_context(&clip.0.services.context) {
                ctx.spawn_local(async move {
                    clip.wait_available().await;
                    let _ = clip.clear_provider(Some(expected)).await;
                });
            }
        }
    }
}

#[derive(Clone)]
pub struct ClipboardOwner(Rc<OwnerInner>);

impl ClipboardOwner {
    pub fn new(payload: impl Any) -> Self {
        Self(Rc::new(OwnerInner { payload: Box::new(payload), clipboards: RefCell::new(Vec::new()) }))
    }
    pub fn downcast_ref<T: Any>(&self) -> Option<&T> { self.0.payload.downcast_ref() }
}

struct Provider {
    targets: Vec<SelectionTargetEntry>,
    get: ClipboardGet,
    stream_open: Option<ClipboardStreamOpen>,
    clear: Option<ClipboardClear>,
    owner: Option<Weak<OwnerInner>>,
    orphaned: Cell<bool>,
}

impl Provider {
    fn target_names(&self) -> Vec<SelectionTarget> { self.targets.iter().map(|e| e.target.clone()).collect() }
    fn offers(&self, t: &SelectionTarget) -> bool { self.targets.iter().any(|e| &e.target == t) }
    fn convert(&self, clip: &Clipboard, t: &SelectionTarget) -> Result<SelectionData, ClipboardError> {
        let e = self.targets.iter().find(|e| &e.target == t).filter(|_| !self.orphaned.get()).ok_or_else(unavail)?;
        (self.get)(clip, t, e.info)
    }
}

#[derive(Clone)]
pub(crate) struct ClipboardOwnerChange {
    pub clipboard: Clipboard,
    #[allow(dead_code)]
    pub event: crate::gdk_event::GdkEvent,
}

impl std::fmt::Debug for ClipboardOwnerChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardOwnerChange").field("selection", &self.clipboard.0.selection).finish_non_exhaustive()
    }
}

#[doc(hidden)]
pub struct ClipboardInner {
    services: Rc<RuntimeServices>,
    backend: Rc<dyn ClipboardBackend>,
    display: GdkDisplay,
    selection: SelectionTarget,
    provider: RefCell<Option<Rc<Provider>>>,
    busy: Cell<bool>,
    busy_waiters: RefCell<Vec<Waker>>,
    provider_changed: Signal<bool>,
    owner_changed: Signal<ClipboardOwnerChange>,
    owner_changed_after: Signal<ClipboardOwnerChange>,
    owner_change_stops: RefCell<Vec<Rc<Cell<bool>>>>,
    cached_targets: RefCell<Option<Vec<SelectionTarget>>>,
    storable: RefCell<Option<Vec<SelectionTarget>>>,
}

#[derive(Clone)]
pub struct Clipboard(Rc<ClipboardInner>);

crate::impl_rc_handle!(Clipboard => ClipboardInner);
pub(crate) type WeakClipboard = crate::handle::WeakHandle<Clipboard>;

struct Busy(Clipboard);
impl Drop for Busy {
    fn drop(&mut self) {
        self.0.0.busy.set(false);
        for w in std::mem::take(&mut *self.0.0.busy_waiters.borrow_mut()) { w.wake(); }
    }
}

struct OwnerChangeStop<'a>(&'a RefCell<Vec<Rc<Cell<bool>>>>);
impl Drop for OwnerChangeStop<'_> { fn drop(&mut self) { self.0.borrow_mut().pop(); } }

impl Clipboard {
    pub fn downgrade(&self) -> WeakClipboard { crate::handle::RcHandle::downgrade(self) }
    pub fn owner_change_default(&self) { drop(self.0.cached_targets.borrow_mut().take()); }
    pub(crate) fn main_context(&self) -> MainContext { self.0.services.context.upgrade().unwrap_or_default() }
    pub(crate) fn shares_identity(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn get_display(&self) -> GdkDisplay { self.0.display.clone() }
    pub fn get_selection(&self) -> SelectionTarget { self.0.selection.clone() }
    fn ensure_open(&self) -> Result<(), ClipboardError> { self.0.display.ensure_open().map_err(|_| closed()) }
    fn provider(&self) -> Option<Rc<Provider>> { self.0.provider.borrow().clone() }
    fn current_owner(&self) -> Option<ClipboardOwner> { Some(ClipboardOwner(self.provider()?.owner.as_ref()?.upgrade()?)) }

    pub(crate) fn emit_owner_change(&self, event: &crate::gdk_event::GdkEvent) -> Result<(), ClipboardError> {
        self.ensure_open()?;
        if event.get_window().is_none_or(|w| w.display() != &self.0.display)
            || owner_change_selection(event)? != self.0.selection.name()
        {
            return Err(invalid());
        }
        let stopped = Rc::new(Cell::new(false));
        self.0.owner_change_stops.borrow_mut().push(stopped.clone());
        let _stop = OwnerChangeStop(&self.0.owner_change_stops);
        let (n_ids, a_ids) = (self.0.owner_changed.snapshot_ids(), self.0.owner_changed_after.snapshot_ids());
        let change = ClipboardOwnerChange { clipboard: self.clone(), event: event.clone() };
        self.owner_change_default();
        for (sig, ids) in [(&self.0.owner_changed, n_ids), (&self.0.owner_changed_after, a_ids)] {
            if stopped.get() { break; }
            sig.emit_in(&change, &ids, |_, ()| false, || stopped.get());
        }
        Ok(())
    }

    async fn wait_available(&self) {
        std::future::poll_fn(|cx| {
            if !self.0.busy.get() { return Poll::Ready(()); }
            self.0.busy_waiters.borrow_mut().push(cx.waker().clone());
            Poll::Pending
        }).await
    }

    async fn exclusive(&self) -> Busy {
        loop {
            self.wait_available().await;
            if !self.0.busy.replace(true) { return Busy(self.clone()); }
        }
    }

    pub(crate) fn get_owner(&self) -> Option<ClipboardOwner> {
        let c = self.clone();
        if self.wait(Box::pin(async move { c.reconcile_provider().await })) != Ok(true) { return None; }
        self.current_owner()
    }

    pub fn request_owner(&self) -> ClipboardFuture<Option<ClipboardOwner>> {
        let c = self.clone();
        Box::pin(async move { Ok(if c.reconcile_provider().await? { c.current_owner() } else { None }) })
    }

    fn retire_current(&self) {
        let retired = self.0.provider.borrow_mut().take();
        self.owner_change_default();
        self.retire(retired);
        self.0.provider_changed.emit(&false);
    }

    async fn reconcile_provider(&self) -> Result<bool, ClipboardError> {
        self.wait_available().await;
        self.ensure_open()?;
        let Some(src) = self.provider() else { return Ok(false) };
        let owned = self.0.backend.owns(self.0.selection.clone()).await?;
        if !self.provider().is_some_and(|c| Rc::ptr_eq(&c, &src)) { return Err(stale()); }
        if owned && src.owner.as_ref().is_none_or(|o| o.strong_count() != 0) { return Ok(true); }
        if owned {
            self.clear_provider(Some(Rc::downgrade(&src))).await?;
        } else {
            self.retire_current();
        }
        Ok(false)
    }

    fn provider_lost(&self, lost: &Weak<Provider>) {
        if self.provider().is_some_and(|c| std::ptr::eq(Rc::as_ptr(&c), lost.as_ptr())) {
            self.retire_current();
        }
    }

    pub fn set_with_data<T: Into<SelectionTargetEntry>>(
        &self, targets: impl IntoIterator<Item = T>, get: ClipboardGet, clear: Option<ClipboardClear>,
    ) -> ClipboardFuture<bool> {
        self.set_provider(targets.into_iter().map(Into::into).collect(), get, None, clear, None)
    }

    pub fn set_with_stream<T: Into<SelectionTargetEntry>>(
        &self,
        targets: impl IntoIterator<Item = T>,
        stream_open: ClipboardStreamOpen,
        clear: Option<ClipboardClear>,
    ) -> ClipboardFuture<bool> {
        let sel = self.0.selection.clone();
        let fallback_open = stream_open.clone();
        let get: ClipboardGet = Rc::new(move |_, t, _| {
            let mut reader = fallback_open(t)?;
            let mut out = Vec::new();
            let mut buf = [0u8; PIPE_CHUNK_BYTES];
            loop {
                let n = reader.read(&mut buf).map_err(|e| {
                    ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("clipboard: stream: {e}"))
                })?;
                if n == 0 {
                    break;
                }
                if out.len().saturating_add(n) > STREAM_DRAIN_LIMIT_BYTES {
                    return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Overflow, "clipboard: payload exceeds limit"));
                }
                out.extend_from_slice(&buf[..n]);
            }
            let mut data = SelectionData::new(sel.clone(), t.clone());
            data.set(t.clone(), SelectionFormat::Bits8, &out);
            Ok(data)
        });
        self.set_provider(
            targets.into_iter().map(Into::into).collect(),
            get,
            Some(stream_open),
            clear,
            None,
        )
    }

    pub fn set_with_owner<T: Into<SelectionTargetEntry>>(
        &self, targets: impl IntoIterator<Item = T>, get: ClipboardGet, clear: Option<ClipboardClear>, owner: &ClipboardOwner,
    ) -> ClipboardFuture<bool> {
        self.set_provider(targets.into_iter().map(Into::into).collect(), get, None, clear, Some(Rc::downgrade(&owner.0)))
    }

    fn set_provider(
        &self,
        targets: Vec<SelectionTargetEntry>,
        get: ClipboardGet,
        stream_open: Option<ClipboardStreamOpen>,
        clear: Option<ClipboardClear>,
        owner: Option<Weak<OwnerInner>>,
    ) -> ClipboardFuture<bool> {
        let c = self.clone();
        let p = Rc::new(Provider { targets, get, stream_open, clear, owner, orphaned: Cell::new(false) });
        Box::pin(async move {
            if p.targets.is_empty() { return Err(invalid()); }
            let busy = c.exclusive().await;
            let owner = p.owner.as_ref().map(|o| o.upgrade().ok_or_else(closed)).transpose()?;
            c.ensure_open()?;
            let srv = c.server(&p);
            if !c.0.backend.claim(c.0.selection.clone(), srv).await? { return Ok(false); }
            let retired = c.0.provider.replace(Some(p.clone()));
            c.owner_change_default();
            drop(busy);
            if let Some(o) = &owner {
                let this = Rc::downgrade(&c.0);
                let mut bs = o.clipboards.borrow_mut();
                bs.retain(|w| w.strong_count() != 0);
                if !bs.iter().any(|w| w.ptr_eq(&this)) { bs.push(this); }
            }
            let same_owner = retired.as_ref().is_some_and(|old| matches!((&old.owner, &p.owner), (Some(a), Some(b)) if a.ptr_eq(b)));
            if !same_owner { c.0.storable.replace(None); c.retire(retired); }
            c.0.provider_changed.emit(&true);
            Ok(true)
        })
    }

    fn server(&self, p: &Rc<Provider>) -> ClipboardServer {
        let (cw, pw) = (Rc::downgrade(&self.0), Rc::downgrade(p));
        let get = Rc::new(move |t: &SelectionTarget| {
            let c = cw.upgrade().map(Clipboard).ok_or_else(closed)?;
            let p = pw.upgrade().ok_or_else(stale)?;
            c.ensure_open()?;
            c.validate_data(p.convert(&c, t)?, t)
        });
        let (cw, pw) = (Rc::downgrade(&self.0), Rc::downgrade(p));
        let lost = Rc::new(move || {
            if let Some(c) = cw.upgrade().map(Clipboard) {
                c.0.storable.replace(None);
                c.provider_lost(&pw);
            }
        });
        ClipboardServer { targets: p.target_names(), get, lost, stream_open: p.stream_open.clone() }
    }

    fn retire(&self, p: Option<Rc<Provider>>) {
        if let Some(clear) = p.filter(|p| !p.orphaned.get()).and_then(|p| p.clear.clone()) { clear(self); }
    }

    pub fn clear(&self) -> ClipboardFuture<()> { self.clear_provider(None) }

    fn display_closed(&self) {
        let retired = self.0.provider.borrow_mut().take();
        self.owner_change_default();
        self.0.storable.replace(None);
        let owned = retired.is_some();
        self.retire(retired);
        if owned {
            let rel = self.0.backend.release(self.0.selection.clone());
            if let Ok(ctx) = live_context(&self.0.services.context) {
                ctx.spawn_local(async move { let _ = rel.await; });
            }
            self.0.provider_changed.emit(&false);
        }
        self.0.owner_changed.disconnect_all();
        self.0.owner_changed_after.disconnect_all();
        self.0.provider_changed.disconnect_all();
    }

    fn clear_provider(&self, expected: Option<Weak<Provider>>) -> ClipboardFuture<()> {
        let c = self.clone();
        Box::pin(async move {
            let busy = c.exclusive().await;
            let Some(cur) = c.provider() else { return Ok(()) };
            if expected.is_some_and(|e| !std::ptr::eq(Rc::as_ptr(&cur), e.as_ptr())) { return Ok(()); }
            c.0.backend.release(c.0.selection.clone()).await?;
            let retired = c.0.provider.borrow_mut().take();
            c.owner_change_default();
            c.0.storable.replace(None);
            drop(busy);
            c.retire(retired);
            c.ensure_open()?;
            c.0.provider_changed.emit(&false);
            Ok(())
        })
    }

    pub fn set_text(&self, text: &str) -> ClipboardFuture<bool> {
        let text = text.split('\0').next().unwrap_or_default().to_owned();
        let sel = self.0.selection.clone();
        let get: ClipboardGet = Rc::new(move |_, t, _| {
            let mut data = SelectionData::new(sel.clone(), t.clone());
            data.set_text(&text).map_err(codec)?;
            Ok(data)
        });
        match crate::selection_data::TEXT_ENCODING_TARGETS.iter().map(|n| target(n)).collect::<Result<Vec<_>, _>>() {
            Ok(targets) => self.set_storable(targets, get),
            Err(e) => Box::pin(async move { Err(e) }),
        }
    }

    fn set_storable(&self, targets: Vec<SelectionTarget>, get: ClipboardGet) -> ClipboardFuture<bool> {
        let (c, inst) = (self.clone(), self.set_with_data(targets, get, None));
        Box::pin(async move {
            let ok = inst.await?;
            if ok { c.set_can_store(None)?; }
            Ok(ok)
        })
    }

    pub fn set_image(&self, pixels: Arc<ImagePixels>) -> ClipboardFuture<bool> {
        let sel = self.0.selection.clone();
        let get: ClipboardGet = Rc::new(move |_, t, _| {
            let mut data = SelectionData::new(sel.clone(), t.clone());
            data.set_image_rgba(pixels.surface().dimensions(), pixels.surface().pixels(), pixels.profile()).map_err(codec)?;
            Ok(data)
        });
        match target(SELECTION_PNG) {
            Ok(t) => self.set_storable(vec![t], get),
            Err(e) => Box::pin(async move { Err(e) }),
        }
    }

    pub fn request_contents(&self, tgt: SelectionTarget) -> ClipboardFuture<SelectionData> {
        let c = self.clone();
        Box::pin(async move {
            if c.reconcile_provider().await? {
                if let Some(p) = c.provider().filter(|p| p.offers(&tgt)) {
                    c.ensure_open()?;
                    return c.validate_data(p.convert(&c, &tgt)?, &tgt);
                }
            }
            let data = c.0.backend.request(c.0.selection.clone(), tgt.clone()).await?;
            c.validate_data(data, &tgt)
        })
    }

    pub fn open_read_stream(&self, tgt: SelectionTarget) -> ClipboardFuture<AsyncPipeStream> {
        let c = self.clone();
        Box::pin(async move {
            if c.reconcile_provider().await?
                && let Some(p) = c.provider().filter(|p| p.offers(&tgt))
            {
                c.ensure_open()?;
                let (reader, writer) = AsyncPipeStream::pipe_pair()?;
                if let Some(open) = &p.stream_open {
                    let src = open(&tgt)?;
                    writer.pump_from_reader_background(src).detach();
                } else {
                    let data = c.validate_data(p.convert(&c, &tgt)?, &tgt)?;
                    let bytes = data.data().ok_or_else(unavail)?.to_vec();
                    writer
                        .pump_from_reader_background(Box::new(std::io::Cursor::new(bytes)))
                        .detach();
                }
                return Ok(reader);
            }
            c.0.backend.open_read_stream(c.0.selection.clone(), tgt).await
        })
    }

    pub fn write_stream(&self, tgt: SelectionTarget) -> ClipboardFuture<AsyncPipeStream> {
        let c = self.clone();
        Box::pin(async move {
            c.ensure_open()?;
            c.0.backend.write_stream(c.0.selection.clone(), tgt).await
        })
    }

    fn validate_data(&self, data: SelectionData, t: &SelectionTarget) -> Result<SelectionData, ClipboardError> {
        if data.selection() == &self.0.selection && data.target() == t { Ok(data) } else { Err(invalid()) }
    }

    pub fn request_targets(&self) -> ClipboardFuture<Vec<SelectionTarget>> {
        let c = self.clone();
        Box::pin(async move {
            c.ensure_open()?;
            if c.0.backend.supports_owner_change_notifications(&c.0.display) {
                if let Some(cached) = c.0.cached_targets.borrow().clone() { return Ok(cached); }
            }
            c.reconcile_provider().await?;
            c.ensure_open()?;
            let targets = c.0.backend.targets(c.0.selection.clone()).await?;
            c.ensure_open()?;
            Ok(targets)
        })
    }

    pub fn request_text(&self) -> ClipboardFuture<Option<String>> {
        let c = self.clone();
        Box::pin(async move {
            for name in CLIPBOARD_TEXT_REQUEST_TARGETS {
                match c.request_contents(target(name)?).await {
                    Ok(data) => if let Ok(text) = data.text() { return Ok(Some(text)); },
                    Err(e) if is_fatal(&e) => return Err(e),
                    Err(_) => {}
                }
            }
            Ok(None)
        })
    }

    pub(crate) fn request_rich_text(&self, formats: Vec<SelectionTarget>) -> ClipboardFuture<Option<(SelectionTarget, Vec<u8>)>> {
        let c = self.clone();
        Box::pin(async move {
            for fmt in formats {
                let data = match c.request_contents(fmt.clone()).await {
                    Ok(d) => d,
                    Err(e) if is_fatal(&e) => return Err(e),
                    Err(_) => continue,
                };
                if let Some(bytes) = data.data().filter(|b| !b.is_empty()) {
                    return Ok(Some((fmt, bytes.to_vec())));
                }
            }
            Ok(None)
        })
    }

    pub(crate) fn set_can_store(&self, targets: Option<Vec<SelectionTarget>>) -> Result<(), ClipboardError> {
        if self.0.selection.name() != CLIPBOARD_SELECTION_NAME { return Ok(()); }
        let targets = targets.unwrap_or_default();
        if self.0.storable.replace(Some(targets.clone())).is_none() && self.provider().is_some() {
            let adv = self.0.backend.set_store_targets(self.0.selection.clone(), Some(targets));
            if let Ok(ctx) = live_context(&self.0.services.context) {
                ctx.spawn_local(async move { let _ = adv.await; });
            }
        }
        Ok(())
    }

    pub fn store(&self) -> ClipboardFuture<()> {
        let c = self.clone();
        Box::pin(async move {
            let Some(targets) = c.0.storable.borrow().clone() else { return Ok(()) };
            if !c.reconcile_provider().await? { return Ok(()); }
            let _busy = c.exclusive().await;
            c.0.backend.store(targets).await
        })
    }

    pub fn wait<T>(&self, mut future: ClipboardFuture<T>) -> Result<T, ClipboardError> {
        let gate = Arc::new(ClipboardWake { notified: Mutex::new(false), ready: Condvar::new() });
        let waker = Waker::from(gate.clone());
        let mut cx = Context::from_waker(&waker);
        let start = Instant::now();
        loop {
            self.ensure_open()?;
            if let Poll::Ready(r) = future.as_mut().poll(&mut cx) {
                self.ensure_open()?;
                return r;
            }
            if start.elapsed() >= CLIPBOARD_TIMEOUT {
                return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "clipboard: timeout"));
            }
            live_context(&self.0.services.context)?.nested_iteration().map_err(context_error)?;
            let n = gate.notified.lock().map_err(|_| closed())?;
            let (mut n, _) = gate.ready.wait_timeout_while(n, Duration::from_millis(1), |n| !*n).map_err(|_| closed())?;
            *n = false;
        }
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.provider_changed.disconnect(id)
            || self.0.owner_changed.disconnect(id)
            || self.0.owner_changed_after.disconnect(id)
    }
}

struct ClipboardWake { notified: Mutex<bool>, ready: Condvar }
impl Wake for ClipboardWake {
    fn wake(self: Arc<Self>) { self.wake_by_ref(); }
    fn wake_by_ref(self: &Arc<Self>) {
        if let Ok(mut n) = self.notified.lock() { *n = true; self.ready.notify_one(); }
    }
}

fn clipboard_read_error(error: ToolkitError) -> ClipboardError {
    let t = format!("{error:?}");
    if t.contains("Refused") || t.contains("refused") { unavail() } else { native(&error) }
}

fn live_context(ctx: &WeakMainContext) -> Result<MainContext, ClipboardError> {
    ctx.upgrade().ok_or_else(|| context_error(ToolkitError::new(ErrorDomain::Toolkit, ErrorKind::Unavailable, "context: closed")))
}

fn context_error(e: ToolkitError) -> ClipboardError {
    ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidText, format!("clipboard: context: {:?}", format!("{e:?}")))
}

fn target(name: &str) -> Result<SelectionTarget, ClipboardError> { SelectionTarget::new(name).map_err(codec) }

fn codec(e: impl std::fmt::Debug) -> ClipboardError {
    ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("clipboard: codec: {:?}", format!("{e:?}")))
}

fn native(e: impl std::fmt::Debug) -> ClipboardError {
    ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("clipboard: native: {:?}", format!("{e:?}")))
}
