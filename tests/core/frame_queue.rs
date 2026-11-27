//! Module: hex_toolkit.tests.frame_queue
//! Purpose: Verify bounded scheduling and owned completion with deterministic workers.
//! Created: 2026-10-05
//! Architecture: Injected worker gates check bounded ownership/lifecycle. A default-worker
//! fixture exercises Renderer/backend identity; display timing remains outside scope.

use hex_toolkit::{CpuSurface, FillMode, FrameFuture, FrameQueue, FrameQueueError,
    FrameStatus, GeometryError, PixelDimensions, PixelRect,
    ProfiledColor, RenderBackend, RenderError, RenderFill, RenderReport, RenderRequest,
    RenderSettings, RenderTechnique, RenderedFrame, RgbProfile, RgbaPixel};
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const GREEN: RgbaPixel = RgbaPixel::new(0, 255, 0, 255);
const BLUE: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);
const TEST_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

fn request(pixel: RgbaPixel) -> RenderRequest {
    RenderRequest { logical_dimensions: PixelDimensions::new(1, 1).unwrap(),
        background: ProfiledColor::from_pixel(pixel, RgbProfile::Srgb), fills: Vec::new(),
        settings: RenderSettings::default() }
}

fn frame(request: RenderRequest) -> Result<RenderedFrame, RenderError> {
    Ok(RenderedFrame { surface: CpuSurface::new(request.logical_dimensions, request.background.to_pixel())
        .map_err(RenderError::Surface)?, settings: request.settings,
        report: RenderReport { backend: RenderBackend::Cpu, technique: RenderTechnique::CpuRaster,
            workers: 1, device_name: None,
            fallback: None, gamut_clipped_colors: 0 } })
}

struct ThreadWake(thread::Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) { self.0.unpark(); }

    fn wake_by_ref(self: &Arc<Self>) { self.0.unpark(); }
}

fn wait(future: &mut FrameFuture) -> Result<RenderedFrame, FrameQueueError> {
    let deadline = Instant::now() + TEST_TIMEOUT;
    let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
    loop {
        if let Poll::Ready(result) = Pin::new(&mut *future).poll(&mut Context::from_waker(&waker)) {
            return result;
        }
        assert!(Instant::now() < deadline, "frame completion timed out");
        thread::park_timeout(POLL_INTERVAL);
    }
}

fn join(queue: &FrameQueue) {
    let deadline = Instant::now() + TEST_TIMEOUT;
    loop {
        match queue.try_join() {
            Ok(true) => return,
            Ok(false) => {},
            other => panic!("unexpected thread join result: {other:?}"),
        }
        assert!(Instant::now() < deadline, "frame worker shutdown timed out");
        thread::park_timeout(POLL_INTERVAL);
    }
}

struct Gate {
    entered: (Mutex<bool>, Condvar),
    released: (Mutex<bool>, Condvar),
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self { entered: (Mutex::new(false), Condvar::new()),
            released: (Mutex::new(false), Condvar::new()) })
    }

    fn block(&self) {
        *self.entered.0.lock().unwrap() = true;
        self.entered.1.notify_all();
        let released = self.released.0.lock().unwrap();
        let (released, timeout) = self.released.1.wait_timeout_while(released, TEST_TIMEOUT, |released| !*released).unwrap();
        assert!(*released && !timeout.timed_out(), "mock render gate timed out");
    }

    fn await_entry(&self) {
        let entered = self.entered.0.lock().unwrap();
        let (entered, timeout) = self.entered.1.wait_timeout_while(entered, TEST_TIMEOUT, |entered| !*entered).unwrap();
        assert!(*entered && !timeout.timed_out(), "worker did not enter gate");
    }

    fn release(&self) {
        *self.released.0.lock().unwrap() = true;
        self.released.1.notify_all();
    }
}

fn submit(queue: &FrameQueue, input: RenderRequest) -> FrameFuture {
    match queue.submit(input) {
        Ok(future) => future,
        Err(error) => panic!("expected accepted work: {error:?}"),
    }
}

#[test]
fn bounded_fifo_returns_rejected_owned_input_and_preserves_accepted_order() {
    let gate = Gate::new();
    let render_gate = gate.clone();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let observed = trace.clone();
    let mut first = true;
    let queue = FrameQueue::with_render_function(move |request| {
        if first { first = false; render_gate.block(); }
        observed.lock().unwrap().push(request.background.to_pixel());
        frame(request)
    }).unwrap();
    let mut red = submit(&queue, request(RED));
    gate.await_entry();
    assert_eq!(red.status(), FrameStatus::Running);
    let mut original = request(GREEN);
    let mut green = submit(&queue, original.clone());
    original.background = ProfiledColor::from_pixel(BLUE, RgbProfile::Srgb);
    let mut blue = submit(&queue, request(BLUE));
    let rejected = match queue.submit(request(RgbaPixel::WHITE)) {
        Err(error) => error,
        Ok(_) => panic!("fourth unfinished frame incorrectly accepted"),
    };
    assert!(matches!(rejected.error, FrameQueueError::Backpressure));
    assert_eq!(rejected.request.background.to_pixel(), RgbaPixel::WHITE);
    gate.release();
    assert_eq!(wait(&mut red).unwrap().surface.pixel(0, 0), Some(RED));
    assert_eq!(wait(&mut green).unwrap().surface.pixel(0, 0), Some(GREEN));
    assert_eq!(wait(&mut blue).unwrap().surface.pixel(0, 0), Some(BLUE));
    assert_eq!(*trace.lock().unwrap(), vec![RED, GREEN, BLUE]);
    let mut retry = submit(&queue, rejected.request);
    assert_eq!(wait(&mut retry).unwrap().surface.pixel(0, 0), Some(RgbaPixel::WHITE));
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn queued_cancel_and_drop_suppress_rendering_while_running_cancel_refuses() {
    let gate = Gate::new();
    let render_gate = gate.clone();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let observed = trace.clone();
    let mut first = true;
    let queue = FrameQueue::with_render_function(move |request| {
        if first { first = false; render_gate.block(); }
        observed.lock().unwrap().push(request.background.to_pixel());
        frame(request)
    }).unwrap();
    let mut running = submit(&queue, request(RED));
    gate.await_entry();
    let mut cancelled = submit(&queue, request(GREEN));
    let dropped = submit(&queue, request(BLUE));
    assert!(!running.cancel());
    assert!(cancelled.cancel());
    assert!(!cancelled.cancel());
    assert!(matches!(wait(&mut cancelled), Err(FrameQueueError::Cancelled)));
    drop(dropped);
    let mut replacement = submit(&queue, request(RgbaPixel::WHITE));
    gate.release();
    wait(&mut running).unwrap();
    assert_eq!(wait(&mut replacement).unwrap().surface.pixel(0, 0), Some(RgbaPixel::WHITE));
    assert_eq!(*trace.lock().unwrap(), vec![RED, RgbaPixel::WHITE]);
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn cancellation_notification_coalescing_never_loses_replacement_work() {
    let gate = Gate::new();
    let render_gate = gate.clone();
    let mut first = true;
    let queue = FrameQueue::with_render_function(move |request| {
        if first { first = false; render_gate.block(); }
        frame(request)
    }).unwrap();
    let mut running = submit(&queue, request(RED));
    gate.await_entry();
    const CANCELLED_REPLACEMENTS: usize = 20;
    for _ in 0..CANCELLED_REPLACEMENTS {
        let cancelled = submit(&queue, request(GREEN));
        assert!(cancelled.cancel());
    }
    let mut final_work = submit(&queue, request(BLUE));
    gate.release();
    wait(&mut running).unwrap();
    assert_eq!(wait(&mut final_work).unwrap().surface.pixel(0, 0), Some(BLUE));
    queue.request_shutdown();
    join(&queue);
}

#[derive(Default)]
struct CounterWake(AtomicUsize);

impl Wake for CounterWake {
    fn wake(self: Arc<Self>) { self.wake_by_ref(); }

    fn wake_by_ref(self: &Arc<Self>) { self.0.fetch_add(1, Ordering::SeqCst); }
}

#[test]
fn owned_frame_completes_once_latest_waker_only_and_second_poll_reports_already_taken() {
    let gate = Gate::new();
    let render_gate = gate.clone();
    let queue = FrameQueue::with_render_function(move |request| { render_gate.block(); frame(request) }).unwrap();
    let mut future = submit(&queue, request(RED));
    gate.await_entry();
    let first = Arc::new(CounterWake::default());
    let latest = Arc::new(CounterWake::default());
    assert!(Pin::new(&mut future).poll(&mut Context::from_waker(&Waker::from(first.clone()))).is_pending());
    assert!(Pin::new(&mut future).poll(&mut Context::from_waker(&Waker::from(latest.clone()))).is_pending());
    gate.release();
    let deadline = Instant::now() + TEST_TIMEOUT;
    while latest.0.load(Ordering::SeqCst) == 0 && Instant::now() < deadline { thread::yield_now(); }
    assert_eq!(first.0.load(Ordering::SeqCst), 0);
    assert_eq!(latest.0.load(Ordering::SeqCst), 1);
    let rendered = wait(&mut future).unwrap();
    assert_eq!(future.status(), FrameStatus::Taken);
    assert_eq!(rendered.surface.pixel(0, 0), Some(RED));
    assert!(matches!(wait(&mut future), Err(FrameQueueError::AlreadyTaken)));
    assert_eq!(latest.0.load(Ordering::SeqCst), 1);
    assert!(!future.cancel());
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn renderer_factory_runs_once_on_persistent_thread_and_can_own_non_send_local_state() {
    let owner = thread::current().id();
    let factories = Arc::new(AtomicUsize::new(0));
    let factory_count = factories.clone();
    let threads: Arc<Mutex<Vec<ThreadId>>> = Arc::new(Mutex::new(Vec::new()));
    let observed = threads.clone();
    let queue = FrameQueue::with_factory(move || {
        assert_ne!(thread::current().id(), owner);
        factory_count.fetch_add(1, Ordering::SeqCst);
        let local = Rc::new(Cell::new(0));
        move |request| {
            local.set(local.get() + 1);
            observed.lock().unwrap().push(thread::current().id());
            frame(request)
        }
    }).unwrap();
    for pixel in [RED, GREEN, BLUE] {
        let mut future = submit(&queue, request(pixel));
        assert_eq!(wait(&mut future).unwrap().surface.pixel(0, 0), Some(pixel));
    }
    assert_eq!(factories.load(Ordering::SeqCst), 1);
    let ids = threads.lock().unwrap();
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().all(|id| *id == ids[0] && *id != owner));
    drop(ids);
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn shutdown_is_nonblocking_finishes_running_frame_and_marks_queued_work_closed() {
    let gate = Gate::new();
    let render_gate = gate.clone();
    let queue = FrameQueue::with_render_function(move |request| { render_gate.block(); frame(request) }).unwrap();
    let mut running = submit(&queue, request(RED));
    gate.await_entry();
    let mut queued = submit(&queue, request(GREEN));
    queue.request_shutdown();
    assert!(queue.is_closed());
    assert_eq!(queue.try_join().unwrap(), false);
    let rejected = match queue.submit(request(BLUE)) {
        Err(error) => error,
        Ok(_) => panic!("closed queue accepted work"),
    };
    assert!(matches!(rejected.error, FrameQueueError::Closed));
    assert_eq!(rejected.request.background.to_pixel(), BLUE);
    gate.release();
    assert_eq!(wait(&mut running).unwrap().surface.pixel(0, 0), Some(RED));
    assert!(matches!(wait(&mut queued), Err(FrameQueueError::Closed)));
    join(&queue);
    assert!(queue.try_join().unwrap());
}

#[test]
fn last_queue_owner_drop_detaches_without_waiting_and_futures_do_not_keep_worker_open() {
    let gate = Gate::new();
    let render_gate = gate.clone();
    let queue = FrameQueue::with_render_function(move |request| { render_gate.block(); frame(request) }).unwrap();
    let clone = queue.clone();
    let mut running = submit(&queue, request(RED));
    gate.await_entry();
    drop(queue);
    assert!(!clone.is_closed());
    let mut queued = submit(&clone, request(GREEN));
    drop(clone);
    assert_eq!(running.status(), FrameStatus::Running);
    gate.release();
    wait(&mut running).unwrap();
    assert!(matches!(wait(&mut queued), Err(FrameQueueError::Closed)));
}

#[test]
fn render_error_is_owned_terminal_result_and_does_not_abort_later_frames() {
    let mut first = true;
    let queue = FrameQueue::with_render_function(move |request| {
        if first { first = false; Err(RenderError::Geometry(GeometryError::EmptyDimensions)) }
        else { frame(request) }
    }).unwrap();
    let mut failed = submit(&queue, request(RED));
    assert!(matches!(wait(&mut failed), Err(FrameQueueError::Render(RenderError::Geometry(GeometryError::EmptyDimensions)))));
    let mut next = submit(&queue, request(GREEN));
    assert_eq!(wait(&mut next).unwrap().surface.pixel(0, 0), Some(GREEN));
    assert!(!queue.is_closed());
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn render_panic_closes_worker_and_completes_every_accepted_request_explicitly() {
    let gate = Gate::new();
    let render_gate = gate.clone();
    let queue = FrameQueue::with_render_function(move |_| {
        render_gate.block();
        panic!("intentional renderer failure")
    }).unwrap();
    let mut running = submit(&queue, request(RED));
    gate.await_entry();
    let mut queued = submit(&queue, request(GREEN));
    gate.release();
    assert!(matches!(wait(&mut running), Err(FrameQueueError::WorkerPanicked)));
    assert!(matches!(wait(&mut queued), Err(FrameQueueError::WorkerPanicked)));
    assert!(queue.is_closed());
    join(&queue);
}

#[test]
fn factory_panic_completes_queued_work_without_stranding_futures() {
    let gate = Gate::new();
    let factory_gate = gate.clone();
    let queue = FrameQueue::with_factory(move || -> fn(RenderRequest) -> Result<RenderedFrame, RenderError> {
        factory_gate.block();
        panic!("intentional renderer initialization failure")
    }).unwrap();
    gate.await_entry();
    let mut queued = submit(&queue, request(RED));
    gate.release();
    assert!(matches!(wait(&mut queued), Err(FrameQueueError::WorkerPanicked)));
    assert!(queue.is_closed());
    join(&queue);
}

struct PanickingWake;

impl Wake for PanickingWake {
    fn wake(self: Arc<Self>) { panic!("intentional waker failure"); }
}

#[test]
fn panicking_waker_closes_the_worker_without_stranding_accepted_frames() {
    // A panicking waker ends the worker at its thread boundary: the woken frame keeps its
    // result and later frames complete with WorkerPanicked instead of hanging.
    let gate = Gate::new();
    let render_gate = gate.clone();
    let mut first = true;
    let queue = FrameQueue::with_render_function(move |request| {
        if first { first = false; render_gate.block(); }
        frame(request)
    }).unwrap();
    let mut first = submit(&queue, request(RED));
    gate.await_entry();
    let mut next = submit(&queue, request(GREEN));
    let waker = Waker::from(Arc::new(PanickingWake));
    assert!(Pin::new(&mut first).poll(&mut Context::from_waker(&waker)).is_pending());
    gate.release();
    assert!(matches!(wait(&mut next), Err(FrameQueueError::WorkerPanicked)));
    assert_eq!(wait(&mut first).unwrap().surface.pixel(0, 0), Some(RED));
    assert!(queue.is_closed());
    join(&queue);
}

#[test]
fn default_worker_renders_owned_pixels_with_actual_backend_report() {
    let queue = FrameQueue::new().unwrap();
    let mut input = request(RED);
    input.logical_dimensions = PixelDimensions::new(2, 1).unwrap();
    input.fills.push(RenderFill { rectangle: PixelRect::new(0, 0, 1, 1).unwrap(),
        color: ProfiledColor::from_pixel(BLUE, RgbProfile::Srgb), mode: FillMode::Replace });
    let mut future = submit(&queue, input);
    let output = wait(&mut future).unwrap();
    assert_eq!(output.surface.pixel(0, 0), Some(BLUE));
    assert_eq!(output.surface.pixel(1, 0), Some(RED));
    assert_eq!(output.settings, RenderSettings::default());
    assert!(output.report.workers > 0);
    match output.report.backend {
        RenderBackend::Cpu => assert!(output.report.fallback.is_some()),
        RenderBackend::VulkanHardware | RenderBackend::VulkanSoftware => {
            assert!(output.report.device_name.is_some());
            assert!(output.report.fallback.is_none());
        }
    }
    queue.request_shutdown();
    join(&queue);
}
