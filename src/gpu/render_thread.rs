//! Module: hex_toolkit.gpu.render_thread
//! Purpose: Own GPU presenters on a dedicated render thread with latest-frame-wins mailboxes.
//! Created: 2026-12-25
//! Architecture: Decouples Vulkan/OpenGL/CPU frame execution and swapchain presentation from UI
//! threads. Each window owns a RenderSurfaceHandle backed by a damage-coalescing mailbox; Drop
//! synchronously retires the surface on the render thread before native window teardown.

#![deny(unsafe_code)]

use crate::dmabuf::{DmabufCapabilities, DmabufFrame};
use crate::geometry::PixelRect;
use crate::gpu::canvas::FrameProducer;
use crate::gpu::compositor::{AnimationEvent, LayerId, SceneDiff, SceneTree};
use crate::gpu::scene::{GpuDrawList, add_damage, damage_bounds};
use crate::gpu::{GpuBackendKind, GpuDeviceInfo, GpuError, GpuPreference, GpuPresenter};
use crate::surface::RgbaPixel;
use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const RENDER_THREAD_NAME: &str = "hex-gpu-render";
const RENDER_THREAD_STACK_BYTES: usize = 4 * 1024 * 1024;
const INITIAL_SURFACE_ID: u64 = 1;
const DEFAULT_COMPOSITOR_REFRESH_NS: u64 = 8_333_333;
const NANOS_PER_SECOND: u64 = 1_000_000_000;
const MIN_COMPOSITOR_HZ: u32 = 1;
const MAX_COMPOSITOR_HZ: u32 = 1000;

static NEXT_SURFACE_ID: AtomicU64 = AtomicU64::new(INITIAL_SURFACE_ID);

/// Stable identifier for one window surface owned by the GPU render thread.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RenderSurfaceId(u64);

impl RenderSurfaceId {
    fn next() -> Self {
        Self(NEXT_SURFACE_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Immutable capabilities snapshot returned when the render thread creates a surface.
#[derive(Clone, Debug)]
pub struct RenderSurfaceMeta {
    pub backend: GpuBackendKind,
    pub device_info: GpuDeviceInfo,
    pub supports_draw_list: bool,
    pub dmabuf_capabilities: DmabufCapabilities,
}

/// Presentation feedback emitted by the render thread after executing a frame.
#[derive(Clone, Debug)]
pub struct PresentedFrame {
    pub surface_id: RenderSurfaceId,
    pub serial: u64,
    pub presented_at: Instant,
    pub backend: GpuBackendKind,
    pub error: Option<String>,
}

/// Specification sent to the live render thread to initialize a native GPU presenter.
pub(crate) enum RenderSurfaceSpec {
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    X11 {
        display_name: Option<String>,
        window_id: u32,
        width: u32,
        height: u32,
        preference: GpuPreference,
    },
    #[cfg(target_os = "linux")]
    Wayland {
        handles: crate::wayland::WaylandSurfaceHandles,
        width: u32,
        height: u32,
        preference: GpuPreference,
    },
    #[cfg(target_os = "windows")]
    Win32 {
        handles: crate::win32::Win32SurfaceHandles,
        width: u32,
        height: u32,
        preference: GpuPreference,
    },
}

/// Backend executor trait driving the render thread (implemented by LiveGpuExecutor and tests).
pub trait RenderExecutor: Send + 'static {
    type Spec: Send + 'static;
    type Surface;

    fn create_surface(
        &mut self,
        spec: Self::Spec,
    ) -> Result<(Self::Surface, RenderSurfaceMeta), GpuError>;

    fn render_draw_list(
        &mut self,
        surface: &mut Self::Surface,
        list: &GpuDrawList,
        present: bool,
        cuts: Option<&[PixelRect]>,
        damage: &[PixelRect],
    ) -> Result<(), GpuError>;

    fn present_rgba(
        &mut self,
        surface: &mut Self::Surface,
        pixels: &[RgbaPixel],
        width: u32,
        height: u32,
        alpha: bool,
        dirty: Option<PixelRect>,
    ) -> Result<(), GpuError>;

    fn try_import_dmabuf(
        &mut self,
        surface: &mut Self::Surface,
        frame: &DmabufFrame,
    ) -> Result<(), GpuError>;
}

struct LiveGpuExecutor;

impl RenderExecutor for LiveGpuExecutor {
    type Spec = RenderSurfaceSpec;
    type Surface = GpuPresenter;

    fn create_surface(
        &mut self,
        spec: Self::Spec,
    ) -> Result<(Self::Surface, RenderSurfaceMeta), GpuError> {
        let presenter = match spec {
            RenderSurfaceSpec::X11 {
                display_name,
                window_id,
                width,
                height,
                preference,
            } => GpuPresenter::for_x11_window(
                display_name.as_deref(),
                window_id,
                width,
                height,
                preference,
            )?,
            #[cfg(target_os = "linux")]
            RenderSurfaceSpec::Wayland {
                handles,
                width,
                height,
                preference,
            } => GpuPresenter::for_wayland_surface(handles, width, height, preference)?,
            #[cfg(target_os = "windows")]
            RenderSurfaceSpec::Win32 {
                handles,
                width,
                height,
                preference,
            } => GpuPresenter::for_win32_window(handles, width, height, preference)?,
        };
        let meta = RenderSurfaceMeta {
            backend: presenter.backend(),
            device_info: presenter.device_info().clone(),
            supports_draw_list: presenter.supports_draw_list(),
            dmabuf_capabilities: presenter.dmabuf_capabilities(),
        };
        Ok((presenter, meta))
    }

    fn render_draw_list(
        &mut self,
        surface: &mut Self::Surface,
        list: &GpuDrawList,
        present: bool,
        cuts: Option<&[PixelRect]>,
        damage: &[PixelRect],
    ) -> Result<(), GpuError> {
        surface.render_pass(list, present, cuts, damage)
    }

    fn present_rgba(
        &mut self,
        surface: &mut Self::Surface,
        pixels: &[RgbaPixel],
        width: u32,
        height: u32,
        alpha: bool,
        dirty: Option<PixelRect>,
    ) -> Result<(), GpuError> {
        surface.present_rgba_region(pixels, width, height, alpha, dirty)
    }

    fn try_import_dmabuf(
        &mut self,
        surface: &mut Self::Surface,
        frame: &DmabufFrame,
    ) -> Result<(), GpuError> {
        surface.try_import_dmabuf(frame)
    }
}

enum PendingFrame {
    DrawList {
        serial: u64,
        passes: Vec<GpuDrawList>,
        present: bool,
        cuts: Option<Vec<PixelRect>>,
        damage: Vec<PixelRect>,
    },
    Rgba {
        serial: u64,
        pixels: Vec<RgbaPixel>,
        width: u32,
        height: u32,
        alpha: bool,
        dirty: Option<PixelRect>,
    },
}

struct MailboxState {
    pending: Option<PendingFrame>,
    pending_diffs: Vec<SceneDiff>,
    scene_dirty: bool,
    queued: bool,
    retired: bool,
    last_feedback: Option<PresentedFrame>,
    unread_error: Option<String>,
    coalesced_frames: u64,
    #[cfg(feature = "render-diagnostics")]
    presentations: u64,
    animation_events: Vec<AnimationEvent>,
}

struct SurfaceMailbox {
    next_serial: AtomicU64,
    compositor_frames: AtomicU64,
    active_animations: AtomicBool,
    refresh_interval_ns: AtomicU64,
    state: Mutex<MailboxState>,
}

impl SurfaceMailbox {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            next_serial: AtomicU64::new(1),
            compositor_frames: AtomicU64::new(0),
            active_animations: AtomicBool::new(false),
            refresh_interval_ns: AtomicU64::new(DEFAULT_COMPOSITOR_REFRESH_NS),
            state: Mutex::new(MailboxState {
                pending: None,
                pending_diffs: Vec::new(),
                scene_dirty: false,
                queued: false,
                retired: false,
                last_feedback: None,
                unread_error: None,
                coalesced_frames: 0,
                #[cfg(feature = "render-diagnostics")]
                presentations: 0,
                animation_events: Vec::new(),
            }),
        })
    }

    fn set_refresh_rate_hz(&self, hz: u32) {
        let clamped = hz.clamp(MIN_COMPOSITOR_HZ, MAX_COMPOSITOR_HZ);
        let ns = NANOS_PER_SECOND / u64::from(clamped);
        self.refresh_interval_ns.store(ns, Ordering::Release);
    }

    fn refresh_interval(&self) -> Duration {
        Duration::from_nanos(self.refresh_interval_ns.load(Ordering::Acquire))
    }

    fn enqueue_scene_diffs(&self, diffs: Vec<SceneDiff>) -> (u64, bool) {
        let serial = self.next_serial.fetch_add(1, Ordering::Relaxed);
        let mut state = lock_unpoison(&self.state);
        if state.retired {
            return (serial, false);
        }
        state.pending_diffs.extend(diffs);
        state.scene_dirty = true;
        let should_wake = !state.queued;
        state.queued = true;
        (serial, should_wake)
    }

    fn mark_stream_dirty(&self) -> bool {
        let mut state = lock_unpoison(&self.state);
        if state.retired {
            return false;
        }
        state.scene_dirty = true;
        let should_wake = !state.queued;
        state.queued = true;
        should_wake
    }

    fn enqueue_draw_list(
        &self,
        list: GpuDrawList,
        mut present: bool,
        mut cuts: Option<Vec<PixelRect>>,
        mut damage: Vec<PixelRect>,
    ) -> (u64, bool) {
        let serial = self.next_serial.fetch_add(1, Ordering::Relaxed);
        let mut state = lock_unpoison(&self.state);
        if state.retired {
            return (serial, false);
        }
        let passes = match state.pending.take() {
            Some(PendingFrame::DrawList {
                passes: mut prev_passes,
                present: prev_present,
                cuts: prev_cuts,
                damage: prev_damage,
                ..
            }) => {
                let same_size = prev_passes
                    .first()
                    .is_some_and(|p| p.width == list.width && p.height == list.height);
                if same_size {
                    let mut merged = prev_damage;
                    for rect in damage {
                        add_damage(&mut merged, rect);
                    }
                    damage = merged;
                    present = prev_present || present;
                    cuts = cuts.or(prev_cuts);
                    if list.clear_clip {
                        let covers_all = list.clip.x() <= 0
                            && list.clip.y() <= 0
                            && list.clip.right() >= i64::from(list.width)
                            && list.clip.bottom() >= i64::from(list.height);
                        if list.scrolls.is_empty() {
                            if covers_all {
                                state.coalesced_frames = state
                                    .coalesced_frames
                                    .saturating_add(prev_passes.len() as u64);
                                prev_passes.clear();
                            } else {
                                let after_scroll = prev_passes
                                    .iter()
                                    .rposition(|p| !p.scrolls.is_empty())
                                    .map_or(0, |i| i + 1);
                                let mut idx = 0usize;
                                let mut dropped = 0u64;
                                prev_passes.retain(|p| {
                                    let keep = idx < after_scroll
                                        || p.clip.intersection(list.clip) != Some(p.clip);
                                    idx += 1;
                                    if !keep {
                                        dropped += 1;
                                    }
                                    keep
                                });
                                state.coalesced_frames =
                                    state.coalesced_frames.saturating_add(dropped);
                            }
                        }
                        prev_passes.push(list);
                    } else if list.scrolls.is_empty()
                        && let Some(last) = prev_passes.last_mut()
                        && !last.clear_clip
                        && last.scrolls.is_empty()
                    {
                        state.coalesced_frames = state.coalesced_frames.saturating_add(1);
                        last.clip = damage_bounds(last.clip, list.clip);
                        last.ops.extend(list.ops);
                    } else {
                        prev_passes.push(list);
                    }
                    prev_passes
                } else {
                    state.coalesced_frames = state
                        .coalesced_frames
                        .saturating_add(prev_passes.len() as u64);
                    vec![list]
                }
            }
            Some(PendingFrame::Rgba { .. }) => {
                state.coalesced_frames = state.coalesced_frames.saturating_add(1);
                vec![list]
            }
            None => vec![list],
        };
        state.pending = Some(PendingFrame::DrawList {
            serial,
            passes,
            present,
            cuts,
            damage,
        });
        let should_wake = !state.queued;
        state.queued = true;
        (serial, should_wake)
    }

    fn enqueue_rgba(
        &self,
        pixels: Vec<RgbaPixel>,
        width: u32,
        height: u32,
        alpha: bool,
        mut dirty: Option<PixelRect>,
    ) -> (u64, bool) {
        let serial = self.next_serial.fetch_add(1, Ordering::Relaxed);
        let mut state = lock_unpoison(&self.state);
        if state.retired {
            return (serial, false);
        }
        if let Some(PendingFrame::Rgba {
            width: prev_w,
            height: prev_h,
            dirty: prev_dirty,
            ..
        }) = state.pending.take()
        {
            state.coalesced_frames = state.coalesced_frames.saturating_add(1);
            if prev_w == width && prev_h == height {
                dirty = match (prev_dirty, dirty) {
                    (Some(a), Some(b)) => Some(damage_bounds(a, b)),
                    _ => None,
                };
            } else {
                dirty = None;
            }
        }
        state.pending = Some(PendingFrame::Rgba {
            serial,
            pixels,
            width,
            height,
            alpha,
            dirty,
        });
        let should_wake = !state.queued;
        state.queued = true;
        (serial, should_wake)
    }

    fn take_work(&self) -> (Option<PendingFrame>, Vec<SceneDiff>, bool) {
        let mut state = lock_unpoison(&self.state);
        state.queued = false;
        if state.retired {
            state.pending = None;
            state.pending_diffs.clear();
            state.scene_dirty = false;
            return (None, Vec::new(), false);
        }
        let pending = state.pending.take();
        let diffs = std::mem::take(&mut state.pending_diffs);
        let scene_dirty = std::mem::replace(&mut state.scene_dirty, false);
        (pending, diffs, scene_dirty)
    }

    fn next_compositor_serial(&self) -> u64 {
        self.next_serial.fetch_add(1, Ordering::Relaxed)
    }

    fn record_animation_events(&self, events: Vec<AnimationEvent>, active: bool) {
        self.active_animations.store(active, Ordering::Release);
        if !events.is_empty() {
            lock_unpoison(&self.state).animation_events.extend(events);
        }
    }

    #[cfg(feature = "render-diagnostics")]
    fn record_present(&self) { lock_unpoison(&self.state).presentations += 1; }

    fn record_feedback(&self, feedback: PresentedFrame) {
        let mut state = lock_unpoison(&self.state);
        if let Some(err) = &feedback.error {
            state.unread_error = Some(err.clone());
        }
        state.last_feedback = Some(feedback);
    }

    fn mark_retired(&self) {
        let mut state = lock_unpoison(&self.state);
        state.retired = true;
        state.pending = None;
        state.pending_diffs.clear();
        state.scene_dirty = false;
        state.queued = false;
        self.active_animations.store(false, Ordering::Release);
    }
}

struct SyncReply<T> {
    slot: Mutex<Option<T>>,
    ready: Condvar,
}

impl<T> SyncReply<T> {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            slot: Mutex::new(None),
            ready: Condvar::new(),
        })
    }

    fn send(&self, value: T) {
        *lock_unpoison(&self.slot) = Some(value);
        self.ready.notify_all();
    }

    fn wait(&self) -> T {
        let mut guard = lock_unpoison(&self.slot);
        while guard.is_none() {
            guard = self
                .ready
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
        guard.take().expect("reply present")
    }
}

enum ControlRequest<Spec> {
    Create {
        id: RenderSurfaceId,
        spec: Spec,
        mailbox: Arc<SurfaceMailbox>,
        reply: Arc<SyncReply<Result<RenderSurfaceMeta, GpuError>>>,
    },
    ImportDmabuf {
        id: RenderSurfaceId,
        frame: DmabufFrame,
        reply: Arc<SyncReply<Result<(), GpuError>>>,
    },
    Retire {
        id: RenderSurfaceId,
        reply: Arc<SyncReply<()>>,
    },
    Flush {
        reply: Arc<SyncReply<()>>,
    },
    Shutdown,
}

struct WorkerShared<Spec> {
    control: Mutex<VecDeque<ControlRequest<Spec>>>,
    ready: Mutex<VecDeque<RenderSurfaceId>>,
    wake: Condvar,
    shutdown: AtomicBool,
}

impl<Spec> WorkerShared<Spec> {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            control: Mutex::new(VecDeque::new()),
            ready: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            shutdown: AtomicBool::new(false),
        })
    }

    fn push_control(&self, request: ControlRequest<Spec>) {
        lock_unpoison(&self.control).push_back(request);
        self.wake.notify_one();
    }

    fn push_ready(&self, id: RenderSurfaceId) {
        lock_unpoison(&self.ready).push_back(id);
        self.wake.notify_one();
    }
}

/// Dedicated GPU render thread managing all surfaces via latest-frame-wins mailboxes.
pub struct RenderWorker<Spec: Send + 'static> {
    shared: Arc<WorkerShared<Spec>>,
}

impl<Spec: Send + 'static> Clone for RenderWorker<Spec> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}

impl<Spec: Send + 'static> RenderWorker<Spec> {
    /// Spawns a dedicated render worker thread driving the supplied RenderExecutor.
    pub fn spawn<E>(name: impl Into<String>, executor: E) -> Result<Self, GpuError>
    where
        E: RenderExecutor<Spec = Spec>,
    {
        let shared = WorkerShared::<Spec>::new();
        let worker_shared = shared.clone();
        crate::concurrency::thread(name)
            .stack_size(RENDER_THREAD_STACK_BYTES)
            .try_run(move |_ctx| render_thread_loop(worker_shared, executor))
            .map_err(|err| GpuError(format!("render thread spawn failed: {err}")))?
            .detach();
        Ok(Self { shared })
    }

    /// Synchronously creates a GPU surface on the render thread and returns its handle.
    pub fn create_surface(&self, spec: Spec) -> Result<RenderSurfaceHandle<Spec>, GpuError> {
        if self.shared.shutdown.load(Ordering::Acquire) {
            return Err(GpuError("render thread is shut down".into()));
        }
        let id = RenderSurfaceId::next();
        let mailbox = SurfaceMailbox::new();
        let reply = SyncReply::new();
        self.shared.push_control(ControlRequest::Create {
            id,
            spec,
            mailbox: mailbox.clone(),
            reply: reply.clone(),
        });
        let meta = reply.wait()?;
        Ok(RenderSurfaceHandle {
            id,
            meta,
            mailbox,
            shared: self.shared.clone(),
            last_size: Cell::new(None),
            retired: AtomicBool::new(false),
        })
    }

    /// Waits until all control requests and frames queued prior to this call have finished.
    pub fn flush(&self) {
        if self.shared.shutdown.load(Ordering::Acquire) {
            return;
        }
        let reply = SyncReply::new();
        self.shared
            .push_control(ControlRequest::Flush { reply: reply.clone() });
        reply.wait();
    }

    /// Signals the render thread to retire remaining surfaces and exit.
    pub fn shutdown(&self) {
        if !self.shared.shutdown.swap(true, Ordering::AcqRel) {
            self.shared.push_control(ControlRequest::Shutdown);
        }
    }
}

struct OwnedSurface<S> {
    surface: S,
    backend: GpuBackendKind,
    mailbox: Arc<SurfaceMailbox>,
    scene: Option<SceneTree>,
    stream_wakes: BTreeMap<LayerId, (FrameProducer, u64)>,
    next_tick_at: Option<Instant>,
}

impl<S> OwnedSurface<S> {
    fn detach_all_streams(&mut self) {
        for (_, (producer, token)) in std::mem::take(&mut self.stream_wakes) {
            producer.detach_compositor_wake(token);
        }
    }

    fn replace_stream_wake<Spec: Send + 'static>(
        &mut self,
        surface_id: RenderSurfaceId,
        layer_id: LayerId,
        producer: Option<FrameProducer>,
        shared: &Arc<WorkerShared<Spec>>,
    ) {
        if let Some((old_producer, old_token)) = self.stream_wakes.remove(&layer_id) {
            old_producer.detach_compositor_wake(old_token);
        }
        if let Some(producer) = producer {
            let wake_mailbox = self.mailbox.clone();
            let wake_shared = shared.clone();
            let token = producer.attach_compositor_wake(Arc::new(move || {
                if wake_mailbox.mark_stream_dirty() {
                    wake_shared.push_ready(surface_id);
                }
            }));
            self.stream_wakes.insert(layer_id, (producer, token));
        }
    }

    fn prune_removed_streams(&mut self) {
        let Some(scene) = self.scene.as_ref() else {
            self.detach_all_streams();
            return;
        };
        let stale: Vec<LayerId> = self
            .stream_wakes
            .keys()
            .copied()
            .filter(|id| scene.layer(*id).is_none())
            .collect();
        for id in stale {
            if let Some((producer, token)) = self.stream_wakes.remove(&id) {
                producer.detach_compositor_wake(token);
            }
        }
    }
}

fn render_scene_frame<E: RenderExecutor>(
    executor: &mut E,
    id: RenderSurfaceId,
    entry: &mut OwnedSurface<E::Surface>,
    now: Instant,
    events: Vec<AnimationEvent>,
) {
    let Some(scene) = entry.scene.as_ref() else {
        return;
    };
    let (list, consumed_producers) = scene.flatten();
    let damage = vec![list.clip];
    let serial = entry.mailbox.next_compositor_serial();
    let res = catch_unwind(AssertUnwindSafe(|| {
        executor.render_draw_list(&mut entry.surface, &list, true, None, &damage)
    }))
    .unwrap_or_else(|_| Err(GpuError("render thread panicked during compositor scene".into())));
    for producer in consumed_producers {
        producer.notify_frame_consumed();
    }
    entry
        .mailbox
        .compositor_frames
        .fetch_add(1, Ordering::AcqRel);
    #[cfg(feature = "render-diagnostics")]
    if res.is_ok() { entry.mailbox.record_present(); }
    let active = scene.has_active_animations();
    let refresh = entry.mailbox.refresh_interval();
    entry.next_tick_at = scene.next_animation_deadline(now, refresh);
    entry.mailbox.record_animation_events(events, active);
    entry.mailbox.record_feedback(PresentedFrame {
        surface_id: id,
        serial,
        presented_at: Instant::now(),
        backend: entry.backend,
        error: res.err().map(|e| e.0),
    });
}

fn render_thread_loop<E: RenderExecutor>(shared: Arc<WorkerShared<E::Spec>>, mut executor: E) {
    let mut surfaces: BTreeMap<RenderSurfaceId, OwnedSurface<E::Surface>> = BTreeMap::new();
    let mut flush_waiters: Vec<Arc<SyncReply<()>>> = Vec::new();
    loop {
        // 1. Always process control requests first (create, dmabuf import, retire, shutdown).
        loop {
            let req = lock_unpoison(&shared.control).pop_front();
            let Some(req) = req else { break };
            match req {
                ControlRequest::Create {
                    id,
                    spec,
                    mailbox,
                    reply,
                } => {
                    let outcome = catch_unwind(AssertUnwindSafe(|| executor.create_surface(spec)))
                        .unwrap_or_else(|_| Err(GpuError("render thread panicked on create".into())));
                    match outcome {
                        Ok((surface, meta)) => {
                            let backend = meta.backend;
                            surfaces.insert(
                                id,
                                OwnedSurface {
                                    surface,
                                    backend,
                                    mailbox,
                                    scene: None,
                                    stream_wakes: BTreeMap::new(),
                                    next_tick_at: None,
                                },
                            );
                            reply.send(Ok(meta));
                        }
                        Err(err) => reply.send(Err(err)),
                    }
                }
                ControlRequest::ImportDmabuf { id, frame, reply } => {
                    let outcome = match surfaces.get_mut(&id) {
                        Some(entry) => catch_unwind(AssertUnwindSafe(|| {
                            executor.try_import_dmabuf(&mut entry.surface, &frame)
                        }))
                        .unwrap_or_else(|_| {
                            Err(GpuError("render thread panicked on dmabuf import".into()))
                        }),
                        None => Err(GpuError("render surface retired".into())),
                    };
                    reply.send(outcome);
                }
                ControlRequest::Retire { id, reply } => {
                    if let Some(mut entry) = surfaces.remove(&id) {
                        entry.detach_all_streams();
                        entry.mailbox.mark_retired();
                        drop(entry.surface);
                    }
                    reply.send(());
                }
                ControlRequest::Flush { reply } => {
                    flush_waiters.push(reply);
                }
                ControlRequest::Shutdown => {
                    for (_, mut entry) in std::mem::take(&mut surfaces) {
                        entry.detach_all_streams();
                        entry.mailbox.mark_retired();
                        drop(entry.surface);
                    }
                    for waiter in flush_waiters.drain(..) {
                        waiter.send(());
                    }
                    return;
                }
            }
        }

        // 2. Pop next ready surface mailbox and apply retained diffs or execute its latest frame.
        let next_id = lock_unpoison(&shared.ready).pop_front();
        if let Some(id) = next_id {
            if let Some(entry) = surfaces.get_mut(&id) {
                let (pending_frame, diffs, scene_dirty) = entry.mailbox.take_work();
                if !diffs.is_empty() || scene_dirty {
                    let now = Instant::now();
                    let mut events = Vec::new();
                    let mut should_render = scene_dirty;
                    for diff in diffs {
                        match &diff {
                            SceneDiff::SetViewport { width, height, .. } => {
                                if entry.scene.is_none() {
                                    entry.scene = Some(SceneTree::new(*width, *height));
                                }
                            }
                            SceneDiff::UpsertLayer(layer) => {
                                if entry.scene.is_none() {
                                    let w = layer.bounds.right().max(1) as u32;
                                    let h = layer.bounds.bottom().max(1) as u32;
                                    entry.scene = Some(SceneTree::new(w, h));
                                }
                                let producer =
                                    layer.canvas_stream.as_ref().map(|b| b.producer.clone());
                                entry.replace_stream_wake(id, layer.id, producer, &shared);
                            }
                            SceneDiff::AttachCanvasStream { id: layer_id, binding } => {
                                entry.replace_stream_wake(
                                    id,
                                    *layer_id,
                                    Some(binding.producer.clone()),
                                    &shared,
                                );
                            }
                            SceneDiff::DetachCanvasStream { id: layer_id } => {
                                entry.replace_stream_wake(id, *layer_id, None, &shared);
                            }
                            _ => {}
                        }
                        let is_remove = matches!(diff, SceneDiff::RemoveLayer(_));
                        let scene = entry.scene.get_or_insert_with(|| SceneTree::new(1, 1));
                        should_render |= scene.apply_diff(diff, now, &mut events);
                        if is_remove {
                            entry.prune_removed_streams();
                        }
                    }
                    if let Some(scene) = entry.scene.as_mut() {
                        should_render |= scene.tick_animations(now, &mut events);
                    }
                    if should_render {
                        render_scene_frame(&mut executor, id, entry, now, events);
                    } else if let Some(scene) = entry.scene.as_ref() {
                        let active = scene.has_active_animations();
                        entry.next_tick_at =
                            scene.next_animation_deadline(now, entry.mailbox.refresh_interval());
                        entry.mailbox.record_animation_events(events, active);
                    }
                }
                if let Some(frame) = pending_frame {
                    let (serial, result) = match frame {
                        PendingFrame::DrawList {
                            serial,
                            passes,
                            present,
                            cuts,
                            damage,
                        } => {
                            let last_idx = passes.len().saturating_sub(1);
                            let mut res = Ok(());
                            for (idx, list) in passes.iter().enumerate() {
                                let is_last = idx == last_idx;
                                let pass_present = is_last && present;
                                let pass_cuts = if pass_present { cuts.as_deref() } else { None };
                                let single = [list.clip];
                                let pass_damage: &[PixelRect] =
                                    if is_last { &damage } else { &single };
                                let step = catch_unwind(AssertUnwindSafe(|| {
                                    executor.render_draw_list(
                                        &mut entry.surface,
                                        list,
                                        pass_present,
                                        pass_cuts,
                                        pass_damage,
                                    )
                                }))
                                .unwrap_or_else(|_| {
                                    Err(GpuError("render thread panicked during draw list".into()))
                                });
                                #[cfg(feature = "render-diagnostics")]
                                if pass_present && step.is_ok() { entry.mailbox.record_present(); }
                                if step.is_err() {
                                    res = step;
                                    break;
                                }
                            }
                            (serial, res)
                        }
                        PendingFrame::Rgba {
                            serial,
                            pixels,
                            width,
                            height,
                            alpha,
                            dirty,
                        } => {
                            let res = catch_unwind(AssertUnwindSafe(|| {
                                executor.present_rgba(
                                    &mut entry.surface,
                                    &pixels,
                                    width,
                                    height,
                                    alpha,
                                    dirty,
                                )
                            }))
                            .unwrap_or_else(|_| {
                                Err(GpuError("render thread panicked during rgba present".into()))
                            });
                            #[cfg(feature = "render-diagnostics")]
                            if res.is_ok() { entry.mailbox.record_present(); }
                            (serial, res)
                        }
                    };
                    entry.mailbox.record_feedback(PresentedFrame {
                        surface_id: id,
                        serial,
                        presented_at: Instant::now(),
                        backend: entry.backend,
                        error: result.err().map(|e| e.0),
                    });
                }
            }
            continue;
        }

        // 2b. Tick autonomous compositor animations for any surface whose deadline has arrived.
        let now = Instant::now();
        let due_surfaces: Vec<RenderSurfaceId> = surfaces
            .iter()
            .filter_map(|(&id, entry)| {
                entry
                    .next_tick_at
                    .is_some_and(|deadline| now >= deadline)
                    .then_some(id)
            })
            .collect();
        if !due_surfaces.is_empty() {
            for id in due_surfaces {
                if let Some(entry) = surfaces.get_mut(&id) {
                    let mut events = Vec::new();
                    let changed = entry
                        .scene
                        .as_mut()
                        .is_some_and(|scene| scene.tick_animations(now, &mut events));
                    if changed || !events.is_empty() {
                        render_scene_frame(&mut executor, id, entry, now, events);
                    } else if let Some(scene) = entry.scene.as_ref() {
                        let active = scene.has_active_animations();
                        entry.next_tick_at =
                            scene.next_animation_deadline(now, entry.mailbox.refresh_interval());
                        entry.mailbox.record_animation_events(events, active);
                    }
                }
            }
            continue;
        }

        for waiter in flush_waiters.drain(..) {
            waiter.send(());
        }

        // 3. Sleep until a control request, ready surface, or compositor animation tick arrives.
        let earliest_deadline = surfaces
            .values()
            .filter_map(|entry| entry.next_tick_at)
            .min();
        let mut ready = lock_unpoison(&shared.ready);
        while ready.is_empty() && lock_unpoison(&shared.control).is_empty() {
            if let Some(deadline) = earliest_deadline {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let (guard, timeout) = shared
                    .wake
                    .wait_timeout(ready, deadline - now)
                    .unwrap_or_else(PoisonError::into_inner);
                ready = guard;
                if timeout.timed_out() {
                    break;
                }
            } else {
                ready = shared
                    .wake
                    .wait(ready)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
    }
}

/// Non-Clone handle to a surface on the render thread; Drop synchronously retires the GPU surface.
pub struct RenderSurfaceHandle<Spec: Send + 'static> {
    id: RenderSurfaceId,
    meta: RenderSurfaceMeta,
    mailbox: Arc<SurfaceMailbox>,
    shared: Arc<WorkerShared<Spec>>,
    last_size: Cell<Option<(u32, u32)>>,
    retired: AtomicBool,
}

impl<Spec: Send + 'static> RenderSurfaceHandle<Spec> {
    pub fn id(&self) -> RenderSurfaceId {
        self.id
    }

    pub fn backend(&self) -> GpuBackendKind {
        self.meta.backend
    }

    pub fn device_info(&self) -> &GpuDeviceInfo {
        &self.meta.device_info
    }

    pub fn supports_draw_list(&self) -> bool {
        self.meta.supports_draw_list
    }

    pub fn dmabuf_capabilities(&self) -> DmabufCapabilities {
        self.meta.dmabuf_capabilities.clone()
    }

    pub fn needs_full_redraw(&self, width: u32, height: u32) -> bool {
        self.last_size.get() != Some((width, height))
    }

    /// Non-blocking draw-list submission with latest-frame-wins damage coalescing.
    pub fn submit_draw_list(
        &self,
        list: GpuDrawList,
        present: bool,
        cuts: Option<Vec<PixelRect>>,
        damage: Vec<PixelRect>,
    ) -> u64 {
        let size = (list.width, list.height);
        let (serial, should_wake) = self.mailbox.enqueue_draw_list(list, present, cuts, damage);
        self.last_size.set(Some(size));
        if should_wake {
            self.shared.push_ready(self.id);
        }
        serial
    }

    /// Non-blocking RGBA pixel frame submission with latest-frame-wins damage coalescing.
    pub fn submit_rgba(
        &self,
        pixels: Vec<RgbaPixel>,
        width: u32,
        height: u32,
        alpha: bool,
        dirty: Option<PixelRect>,
    ) -> u64 {
        let (serial, should_wake) = self
            .mailbox
            .enqueue_rgba(pixels, width, height, alpha, dirty);
        self.last_size.set(Some((width, height)));
        if should_wake {
            self.shared.push_ready(self.id);
        }
        serial
    }

    /// Synchronously validates DMA-BUF import on the render thread.
    pub fn try_import_dmabuf(&self, frame: &DmabufFrame) -> Result<(), GpuError> {
        if self.retired.load(Ordering::Acquire) || self.shared.shutdown.load(Ordering::Acquire) {
            return Err(GpuError("render surface retired".into()));
        }
        let reply = SyncReply::new();
        self.shared.push_control(ControlRequest::ImportDmabuf {
            id: self.id,
            frame: frame.clone(),
            reply: reply.clone(),
        });
        reply.wait()
    }

    #[cfg(feature = "render-diagnostics")]
    /// Successful presents only. Intermediate passes and failed calls are excluded.
    pub fn presentation_count(&self) -> u64 { lock_unpoison(&self.mailbox.state).presentations }

    /// Returns the most recent presentation feedback written by the render thread.
    pub fn last_feedback(&self) -> Option<PresentedFrame> {
        lock_unpoison(&self.mailbox.state).last_feedback.clone()
    }

    /// Takes any unread GPU execution error reported by the render thread.
    pub fn take_error(&self) -> Option<String> {
        let err = lock_unpoison(&self.mailbox.state).unread_error.take();
        if err.is_some() {
            self.last_size.set(None);
        }
        err
    }

    /// Non-blocking retained SceneDiff submission evaluated on the compositor thread.
    pub fn submit_scene_diff(&self, diffs: Vec<SceneDiff>) -> u64 {
        if diffs.is_empty() {
            return self.mailbox.next_serial.load(Ordering::Relaxed);
        }
        let (serial, should_wake) = self.mailbox.enqueue_scene_diffs(diffs);
        if should_wake {
            self.shared.push_ready(self.id);
        }
        serial
    }

    /// Configures the compositor animation tick cadence in Hz for this surface (default 120 Hz).
    pub fn set_compositor_refresh_hz(&self, hz: u32) {
        self.mailbox.set_refresh_rate_hz(hz);
    }

    /// Drains coarse animation lifecycle events (Started, Completed, Cancelled) since last read.
    pub fn take_animation_events(&self) -> Vec<AnimationEvent> {
        std::mem::take(&mut lock_unpoison(&self.mailbox.state).animation_events)
    }

    /// Returns how many frames were composited autonomously from this surface's SceneTree.
    pub fn compositor_frames_rendered(&self) -> u64 {
        self.mailbox.compositor_frames.load(Ordering::Acquire)
    }

    /// Returns true while at least one compositor animation is currently active on this surface.
    pub fn has_active_compositor_animations(&self) -> bool {
        self.mailbox.active_animations.load(Ordering::Acquire)
    }

    /// Returns how many superseded frames were coalesced while the render thread was busy.
    pub fn coalesced_count(&self) -> u64 {
        lock_unpoison(&self.mailbox.state).coalesced_frames
    }

    fn retire_sync(&self) {
        if self.retired.swap(true, Ordering::AcqRel) {
            return;
        }
        self.mailbox.mark_retired();
        if self.shared.shutdown.load(Ordering::Acquire) {
            return;
        }
        let reply = SyncReply::new();
        self.shared.push_control(ControlRequest::Retire {
            id: self.id,
            reply: reply.clone(),
        });
        reply.wait();
    }
}

impl<Spec: Send + 'static> Drop for RenderSurfaceHandle<Spec> {
    fn drop(&mut self) {
        self.retire_sync();
    }
}

pub(crate) type LiveRenderSurface = RenderSurfaceHandle<RenderSurfaceSpec>;

fn live_render_worker() -> Result<&'static RenderWorker<RenderSurfaceSpec>, GpuError> {
    static WORKER: OnceLock<Result<RenderWorker<RenderSurfaceSpec>, String>> = OnceLock::new();
    match WORKER.get_or_init(|| {
        RenderWorker::spawn(RENDER_THREAD_NAME, LiveGpuExecutor).map_err(|err| err.0)
    }) {
        Ok(worker) => Ok(worker),
        Err(reason) => Err(GpuError(reason.clone())),
    }
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn create_x11_render_surface(
    display_name: Option<String>,
    window_id: u32,
    width: u32,
    height: u32,
    preference: GpuPreference,
) -> Result<LiveRenderSurface, GpuError> {
    live_render_worker()?.create_surface(RenderSurfaceSpec::X11 {
        display_name,
        window_id,
        width,
        height,
        preference,
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn create_wayland_render_surface(
    handles: crate::wayland::WaylandSurfaceHandles,
    width: u32,
    height: u32,
    preference: GpuPreference,
) -> Result<LiveRenderSurface, GpuError> {
    live_render_worker()?.create_surface(RenderSurfaceSpec::Wayland {
        handles,
        width,
        height,
        preference,
    })
}

#[cfg(target_os = "windows")]
pub(crate) fn create_win32_render_surface(
    handles: crate::win32::Win32SurfaceHandles,
    width: u32,
    height: u32,
    preference: GpuPreference,
) -> Result<LiveRenderSurface, GpuError> {
    live_render_worker()?.create_surface(RenderSurfaceSpec::Win32 {
        handles,
        width,
        height,
        preference,
    })
}

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
