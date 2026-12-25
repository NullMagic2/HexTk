//! Module: hex_toolkit.gpu.canvas
//! Purpose: Provide GpuCanvas widget and Send+Sync FrameProducer for custom user GPU threads.
//! Created: 2026-12-25
//! Architecture: Triple-buffered latest-frame handoff supporting zero-copy DmabufFrame and
//! Arc<[RgbaPixel]> frames. Pairs with ThreadContext::every_frame(&producer) so custom GPU
//! threads pace to display refresh and exit immediately when the canvas or window closes.

#![deny(unsafe_code)]

use crate::concurrency::{AsTaskScope, CancelToken, TaskScope};
use crate::context::MainContext;
use crate::dmabuf::DmabufFrame;
use crate::geometry::PixelRect;
use crate::handle::RcHandle;
use crate::surface::{CpuSurface, RgbaPixel};
use crate::widget::{WidgetClass, WidgetDraw, WidgetState};
use crate::widget_object::WidgetObject;
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

const DEFAULT_REFRESH_INTERVAL_NS: u64 = 16_666_667;
const NANOS_PER_SECOND: u64 = 1_000_000_000;
const MIN_REFRESH_HZ: u32 = 1;
const MAX_REFRESH_HZ: u32 = 1000;

/// Frame payload submitted by a custom GPU thread to a GpuCanvas.
#[derive(Clone, Debug)]
pub enum CanvasFrame {
    /// Zero-copy Linux DMA-BUF scanout frame.
    Dmabuf(DmabufFrame),
    /// Tightly packed RGBA8 pixel buffer shared via Arc.
    Rgba {
        width: u32,
        height: u32,
        pixels: Arc<[RgbaPixel]>,
    },
}

impl CanvasFrame {
    pub fn from_rgba(width: u32, height: u32, pixels: impl Into<Arc<[RgbaPixel]>>) -> Self {
        Self::Rgba {
            width,
            height,
            pixels: pixels.into(),
        }
    }

    pub fn from_surface(surface: &CpuSurface) -> Self {
        let dims = surface.dimensions();
        Self::Rgba {
            width: dims.width(),
            height: dims.height(),
            pixels: Arc::from(surface.pixels()),
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Dmabuf(frame) => (frame.width(), frame.height()),
            Self::Rgba { width, height, .. } => (*width, *height),
        }
    }
}

struct FrameGate {
    presented_seq: u64,
    closed: bool,
}

struct CanvasShared {
    latest: Mutex<Option<CanvasFrame>>,
    generation: AtomicU64,
    dirty: AtomicBool,
    alive: AtomicBool,
    refresh_interval_ns: AtomicU64,
    ui_waker: Mutex<Option<Waker>>,
    next_compositor_token: AtomicU64,
    compositor_wakes: Mutex<Vec<(u64, Arc<dyn Fn() + Send + Sync>)>>,
    gate: Mutex<FrameGate>,
    gate_cv: Condvar,
}

impl CanvasShared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            latest: Mutex::new(None),
            generation: AtomicU64::new(0),
            dirty: AtomicBool::new(false),
            alive: AtomicBool::new(true),
            refresh_interval_ns: AtomicU64::new(DEFAULT_REFRESH_INTERVAL_NS),
            ui_waker: Mutex::new(None),
            next_compositor_token: AtomicU64::new(1),
            compositor_wakes: Mutex::new(Vec::new()),
            gate: Mutex::new(FrameGate {
                presented_seq: 0,
                closed: false,
            }),
            gate_cv: Condvar::new(),
        })
    }

    fn close(&self) {
        self.alive.store(false, Ordering::Release);
        {
            let mut gate = lock_unpoison(&self.gate);
            gate.closed = true;
        }
        self.gate_cv.notify_all();
        lock_unpoison(&self.compositor_wakes).clear();
        if let Some(waker) = lock_unpoison(&self.ui_waker).take() {
            waker.wake();
        }
    }
}

/// Send+Sync handle given to custom GPU threads to present frames into a GpuCanvas.
#[derive(Clone)]
pub struct FrameProducer {
    shared: Arc<CanvasShared>,
}

impl std::fmt::Debug for FrameProducer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameProducer")
            .field("alive", &self.is_alive())
            .field("generation", &self.generation())
            .finish()
    }
}

impl FrameProducer {
    /// Creates a standalone FrameProducer for direct compositor-layer DMA-BUF/RGBA streaming.
    pub fn standalone() -> Self {
        Self {
            shared: CanvasShared::new(),
        }
    }

    pub fn is_alive(&self) -> bool {
        self.shared.alive.load(Ordering::Acquire)
    }

    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    /// Returns the most recently submitted frame without waking or touching the UI thread.
    pub fn latest_frame(&self) -> Option<CanvasFrame> {
        lock_unpoison(&self.shared.latest).clone()
    }

    /// Closes the producer so any paced every_frame loop exits cleanly.
    pub fn close(&self) {
        self.shared.close();
    }

    pub(crate) fn attach_compositor_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) -> u64 {
        let token = self.shared.next_compositor_token.fetch_add(1, Ordering::Relaxed);
        lock_unpoison(&self.shared.compositor_wakes).push((token, wake));
        token
    }

    pub(crate) fn detach_compositor_wake(&self, token: u64) {
        lock_unpoison(&self.shared.compositor_wakes).retain(|(id, _)| *id != token);
    }

    /// Configures the fallback frame pacing interval when explicit display vsync acks are absent.
    pub fn set_refresh_rate_hz(&self, hz: u32) {
        let clamped = hz.clamp(MIN_REFRESH_HZ, MAX_REFRESH_HZ);
        let ns = NANOS_PER_SECOND / u64::from(clamped);
        self.shared.refresh_interval_ns.store(ns, Ordering::Release);
    }

    pub fn refresh_interval(&self) -> Duration {
        Duration::from_nanos(self.shared.refresh_interval_ns.load(Ordering::Acquire))
    }

    /// Atomically publishes the latest frame, superseding any unconsumed frame and waking consumers.
    pub fn present(&self, frame: CanvasFrame) -> bool {
        if !self.is_alive() {
            return false;
        }
        *lock_unpoison(&self.shared.latest) = Some(frame);
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        let wakes: Vec<Arc<dyn Fn() + Send + Sync>> = lock_unpoison(&self.shared.compositor_wakes)
            .iter()
            .map(|(_, cb)| cb.clone())
            .collect();
        for wake in wakes {
            wake();
        }
        if !self.shared.dirty.swap(true, Ordering::AcqRel)
            && let Some(waker) = lock_unpoison(&self.shared.ui_waker).take()
        {
            waker.wake();
        }
        true
    }

    /// Signals that the display consumed the last frame, waking a waiting every_frame() loop.
    pub fn notify_frame_consumed(&self) {
        {
            let mut gate = lock_unpoison(&self.shared.gate);
            gate.presented_seq = gate.presented_seq.wrapping_add(1);
        }
        self.shared.gate_cv.notify_all();
    }

    /// Waits for the next frame opportunity, waking immediately on cancel or canvas close.
    pub(crate) fn wait_next_frame(
        &self,
        cancel: &CancelToken,
        last_seq: &mut Option<u64>,
    ) -> bool {
        if cancel.is_cancelled() || !self.is_alive() {
            return false;
        }
        let observed = lock_unpoison(&self.shared.gate).presented_seq;
        if last_seq.is_none() {
            *last_seq = Some(observed);
            return true;
        }
        let expected = last_seq.unwrap_or(observed);
        let deadline = Instant::now() + self.refresh_interval();
        let mut gate = lock_unpoison(&self.shared.gate);
        while !gate.closed && gate.presented_seq == expected && !cancel.is_cancelled() {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let step = (deadline - now).min(Duration::from_millis(4));
            let (guard, _) = self
                .shared
                .gate_cv
                .wait_timeout(gate, step)
                .unwrap_or_else(PoisonError::into_inner);
            gate = guard;
        }
        let alive = !gate.closed && !cancel.is_cancelled() && self.is_alive();
        *last_seq = Some(gate.presented_seq);
        alive
    }
}

#[doc(hidden)]
pub struct GpuCanvasInner {
    widget: WidgetState,
    shared: Arc<CanvasShared>,
}

impl Drop for GpuCanvasInner {
    fn drop(&mut self) {
        self.shared.close();
    }
}

struct GpuCanvasClass(Weak<GpuCanvasInner>);

impl WidgetClass for GpuCanvasClass {
    fn can_draw_directly(&self) -> bool {
        true
    }

    fn destroy(&self, _widget: &WidgetState) {
        if let Some(inner) = self.0.upgrade() {
            inner.shared.close();
        }
    }

    fn draw(&self, draw: &WidgetDraw) -> bool {
        let Some(inner) = self.0.upgrade() else {
            return false;
        };
        let frame = lock_unpoison(&inner.shared.latest).clone();
        let Some(frame) = frame else {
            return false;
        };
        let alloc = draw.widget.allocation();
        if alloc.width <= 0 || alloc.height <= 0 {
            return false;
        }
        let Ok(dst) = PixelRect::new(
            i64::from(alloc.x),
            i64::from(alloc.y),
            alloc.width as u32,
            alloc.height as u32,
        ) else {
            return false;
        };
        match frame {
            CanvasFrame::Dmabuf(dmabuf) => {
                let _ = draw.context.paint_dmabuf(&dmabuf, dst, true);
            }
            CanvasFrame::Rgba {
                width,
                height,
                pixels,
            } => {
                if let Ok(dims) = crate::geometry::PixelDimensions::new(width, height)
                    && let Ok(surface) = CpuSurface::from_pixels(dims, pixels.to_vec())
                {
                    let img = crate::image::ImagePixels::new(surface, crate::color::RgbProfile::Srgb);
                    let _ = draw.context.paint_scaled_pixels(&img, dst, dst);
                }
            }
        }
        {
            let mut gate = lock_unpoison(&inner.shared.gate);
            gate.presented_seq = gate.presented_seq.wrapping_add(1);
        }
        inner.shared.gate_cv.notify_all();
        true
    }
}

/// Widget surface receiving frames from a custom user GPU thread via FrameProducer.
#[derive(Clone)]
pub struct GpuCanvas(Rc<GpuCanvasInner>);

crate::impl_rc_handle!(GpuCanvas => GpuCanvasInner);
pub type WeakGpuCanvas = crate::handle::WeakHandle<GpuCanvas>;

impl Default for GpuCanvas {
    fn default() -> Self {
        Self::new()
    }
}

impl WidgetObject for GpuCanvas {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }
}

impl AsTaskScope for GpuCanvas {
    fn as_task_scope(&self) -> TaskScope {
        self.widget().task_scope()
    }
}

impl GpuCanvas {
    pub fn new() -> Self {
        let shared = CanvasShared::new();
        let canvas = Self(Rc::new_cyclic(|weak| GpuCanvasInner {
            widget: WidgetState::with_builtin_class(
                Rc::new(GpuCanvasClass(weak.clone())),
                "GpuCanvas",
                "gpucanvas",
            ),
            shared,
        }));
        let _ = (
            canvas.0.widget.set_has_window(false),
            canvas.0.widget.set_app_paintable(true),
        );
        canvas
    }

    pub fn widget(&self) -> WidgetState {
        self.0.widget.clone()
    }

    pub fn task_scope(&self) -> TaskScope {
        self.0.widget.task_scope()
    }

    /// Returns a Send+Sync producer handle for a custom GPU thread.
    pub fn producer(&self) -> FrameProducer {
        FrameProducer {
            shared: self.0.shared.clone(),
        }
    }

    pub fn latest_frame(&self) -> Option<CanvasFrame> {
        lock_unpoison(&self.0.shared.latest).clone()
    }

    pub fn frame_generation(&self) -> u64 {
        self.0.shared.generation.load(Ordering::Acquire)
    }

    pub fn notify_presented(&self) {
        self.producer().notify_frame_consumed();
    }

    /// Connects a coalesced UI-thread callback invoked whenever the GPU thread presents a frame.
    pub fn on_frame<F>(&self, context: &MainContext, apply: F)
    where
        F: FnMut(&Self, &CanvasFrame) + 'static,
    {
        let future = CanvasFrameFuture {
            shared: self.0.shared.clone(),
            weak: self.downgrade(),
            apply,
        };
        context.spawn_local(future);
    }
}

struct CanvasFrameFuture<F> {
    shared: Arc<CanvasShared>,
    weak: WeakGpuCanvas,
    apply: F,
}

impl<F> Unpin for CanvasFrameFuture<F> {}

impl<F: FnMut(&GpuCanvas, &CanvasFrame) + 'static> Future for CanvasFrameFuture<F> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if !self.shared.alive.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        let Some(canvas) = self.weak.upgrade() else {
            self.shared.close();
            return Poll::Ready(());
        };
        if self.shared.dirty.swap(false, Ordering::AcqRel) {
            let latest = lock_unpoison(&self.shared.latest).clone();
            if let Some(frame) = latest {
                (self.apply)(&canvas, &frame);
                let _ = canvas.widget().queue_draw();
            }
        }
        *lock_unpoison(&self.shared.ui_waker) = Some(cx.waker().clone());
        if self.shared.dirty.load(Ordering::Acquire) {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<CanvasFrame>();
    assert_send_sync::<FrameProducer>();
};

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
