//! Module: hex_toolkit.island
//! Purpose: Thread-per-Window UI Islands, cross-island broadcasts, and surface event routing.
//! Created: 2026-12-25
//! Architecture: Consolidates all per-UI-thread state onto an explicit UiIsland bound to one OS
//! thread and MainContext. A process-wide IslandRegistry broadcasts global theme, effect, motion,
//! and GPU preference changes across all active islands while IslandEventRouter demultiplexes
//! native surface events directly to each owning island without cross-window stalls.

#![deny(unsafe_code)]

use crate::color_chooser::ColorChooserSettings;
use crate::concurrency::TaskScope;
use crate::context::{MainContext, MainLoop, MainLoopHandle};
use crate::effects::EffectEngine;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::im_context::ImModuleRegistry;
use crate::motion::MotionEngine;
use crate::resource_registry::ResourceRegistry;
use crate::theme::StyleEngine;
use crate::widget::WidgetConstructionContext;
use crate::window::{WeakWindow, Window};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, RwLock};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};

const INITIAL_ISLAND_ID: u64 = 1;
const ISLAND_THREAD_PREFIX: &str = "hex-ui-";
const ISLAND_THREAD_STACK_BYTES: usize = 4 * 1024 * 1024;

static NEXT_ISLAND_ID: AtomicU64 = AtomicU64::new(INITIAL_ISLAND_ID);

/// Stable copyable identifier for one UI Island (owning thread + MainContext).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct IslandId(u64);

impl IslandId {
    fn next() -> Self {
        Self(NEXT_ISLAND_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Native surface key used by platform I/O workers to route events to the owning UI Island.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum IslandSurfaceKey {
    X11(u32),
    Wayland(u64),
    Win32(usize),
    Custom(u64),
}

/// Demultiplexed surface event routed directly from a platform I/O worker to one UI Island.
#[derive(Clone, Debug, PartialEq)]
pub enum IslandWindowEvent {
    Configure { width: u32, height: u32 },
    Expose,
    Focus(bool),
    PointerMotion { x: f64, y: f64 },
    Button { button: u32, pressed: bool, x: f64, y: f64 },
    Key { keyval: u32, pressed: bool },
    CloseRequested,
    Custom(u64),
}

struct RegisteredIsland {
    id: IslandId,
    loop_handle: MainLoopHandle,
    alive: Arc<AtomicBool>,
}

fn island_registry() -> &'static RwLock<BTreeMap<IslandId, RegisteredIsland>> {
    static REGISTRY: OnceLock<RwLock<BTreeMap<IslandId, RegisteredIsland>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeMap::new()))
}

struct SurfaceRoute {
    owner: IslandId,
    dispatch: Arc<dyn Fn(IslandWindowEvent) -> bool + Send + Sync>,
}

fn surface_router() -> &'static RwLock<BTreeMap<IslandSurfaceKey, SurfaceRoute>> {
    static ROUTER: OnceLock<RwLock<BTreeMap<IslandSurfaceKey, SurfaceRoute>>> = OnceLock::new();
    ROUTER.get_or_init(|| RwLock::new(BTreeMap::new()))
}

struct LocalEventInbox {
    queue: Mutex<VecDeque<IslandWindowEvent>>,
    closed: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl LocalEventInbox {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            closed: AtomicBool::new(false),
            waker: Mutex::new(None),
        })
    }

    fn push(&self, event: IslandWindowEvent) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(event);
        if let Some(waker) = self.waker.lock().unwrap_or_else(PoisonError::into_inner).take() {
            waker.wake();
        }
        true
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if let Some(waker) = self.waker.lock().unwrap_or_else(PoisonError::into_inner).take() {
            waker.wake();
        }
    }
}

struct LocalSurfaceEventFuture<F> {
    inbox: Arc<LocalEventInbox>,
    handler: F,
}

impl<F: FnMut(IslandWindowEvent) + Unpin + 'static> Future for LocalSurfaceEventFuture<F> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        loop {
            let batch: Vec<IslandWindowEvent> = {
                let mut q = self
                    .inbox
                    .queue
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                q.drain(..).collect()
            };
            if batch.is_empty() {
                break;
            }
            for event in batch {
                (self.handler)(event);
            }
        }
        if self.inbox.closed.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        *self
            .inbox
            .waker
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(cx.waker().clone());
        let has_more = !self
            .inbox
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty();
        if has_more {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

/// RAII lease unregistering a surface route when its native window closes or drops.
pub struct SurfaceRouteGuard {
    key: IslandSurfaceKey,
    owner: IslandId,
    inbox: Option<Arc<LocalEventInbox>>,
}

impl SurfaceRouteGuard {
    pub const fn key(&self) -> IslandSurfaceKey {
        self.key
    }

    pub const fn owner(&self) -> IslandId {
        self.owner
    }
}

impl Drop for SurfaceRouteGuard {
    fn drop(&mut self) {
        if let Some(inbox) = &self.inbox {
            inbox.close();
        }
        let mut table = surface_router()
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if table.get(&self.key).is_some_and(|r| r.owner == self.owner) {
            table.remove(&self.key);
        }
    }
}

/// Process-wide surface-to-island event demultiplexer shared with X11 and Wayland I/O workers.
pub struct IslandEventRouter;

impl IslandEventRouter {
    /// Registers a local UI-thread handler on the current island for events targeting key.
    pub fn register_local<F>(key: IslandSurfaceKey, handler: F) -> SurfaceRouteGuard
    where
        F: FnMut(IslandWindowEvent) + 'static,
    {
        let island = current_island();
        let owner = island.id;
        let inbox = LocalEventInbox::new();
        let tx_inbox = inbox.clone();
        let _ = island.context.spawn_local(LocalSurfaceEventFuture {
            inbox: inbox.clone(),
            handler: Box::new(handler),
        });
        let dispatch: Arc<dyn Fn(IslandWindowEvent) -> bool + Send + Sync> =
            Arc::new(move |event| tx_inbox.push(event));
        surface_router()
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, SurfaceRoute { owner, dispatch });
        SurfaceRouteGuard {
            key,
            owner,
            inbox: Some(inbox),
        }
    }

    /// Registers a Send+Sync handler dispatched directly onto the specified island's MainLoop.
    pub fn register_send(
        key: IslandSurfaceKey,
        owner: IslandId,
        loop_handle: MainLoopHandle,
        handler: Arc<dyn Fn(IslandWindowEvent) + Send + Sync>,
    ) -> SurfaceRouteGuard {
        let dispatch: Arc<dyn Fn(IslandWindowEvent) -> bool + Send + Sync> =
            Arc::new(move |event| {
                let cb = handler.clone();
                loop_handle.post(move || cb(event)).is_ok()
            });
        surface_router()
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, SurfaceRoute { owner, dispatch });
        SurfaceRouteGuard {
            key,
            owner,
            inbox: None,
        }
    }

    /// Routes one native surface event directly to its owning UI Island without blocking others.
    pub fn route_event(key: IslandSurfaceKey, event: IslandWindowEvent) -> bool {
        let dispatch = {
            let table = surface_router()
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            table.get(&key).map(|route| route.dispatch.clone())
        };
        dispatch.is_some_and(|send| send(event))
    }

    /// Returns the IslandId currently owning the specified native surface key.
    pub fn owner_of(key: IslandSurfaceKey) -> Option<IslandId> {
        surface_router()
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .map(|route| route.owner)
    }
}

struct UiIslandState {
    id: IslandId,
    name: String,
    context: MainContext,
    main_loop: MainLoop,
    task_scope: TaskScope,
    alive: Arc<AtomicBool>,
    gpu_syncs: Arc<AtomicU64>,
    live_windows: RefCell<Vec<WeakWindow>>,
    construction_context: WidgetConstructionContext,
    style_engine: RefCell<Option<StyleEngine>>,
    effect_engine: RefCell<Option<EffectEngine>>,
    motion_engine: RefCell<Option<MotionEngine>>,
    resources: RefCell<Option<ResourceRegistry>>,
    color_settings: RefCell<Option<ColorChooserSettings>>,
    im_modules: RefCell<Option<ImModuleRegistry>>,
    retained: RefCell<Vec<Box<dyn std::any::Any>>>,
}

impl UiIslandState {
    fn new(name: String, context: MainContext, main_loop: MainLoop) -> Rc<Self> {
        let id = IslandId::next();
        let task_scope = TaskScope::new();
        let alive = Arc::new(AtomicBool::new(true));
        let gpu_syncs = Arc::new(AtomicU64::new(0));
        let entry = RegisteredIsland {
            id,
            loop_handle: main_loop.handle(),
            alive: alive.clone(),
        };
        island_registry()
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, entry);
        Rc::new(Self {
            id,
            name,
            context,
            main_loop,
            task_scope,
            alive,
            gpu_syncs,
            live_windows: RefCell::new(Vec::new()),
            construction_context: WidgetConstructionContext::new(),
            style_engine: RefCell::new(None),
            effect_engine: RefCell::new(None),
            motion_engine: RefCell::new(None),
            resources: RefCell::new(None),
            color_settings: RefCell::new(None),
            im_modules: RefCell::new(None),
            retained: RefCell::new(Vec::new()),
        })
    }

    fn shutdown(&self) {
        self.alive.store(false, Ordering::Release);
        self.task_scope.cancel_all();
        self.retained.borrow_mut().clear();
        self.live_windows.borrow_mut().clear();
        island_registry()
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

impl Drop for UiIslandState {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// Single consolidated thread-local slot binding each UI OS thread to its explicit UiIsland.
thread_local! {
    static ACTIVE_ISLAND: RefCell<Option<Rc<UiIslandState>>> = const { RefCell::new(None) };
}

fn current_island() -> Rc<UiIslandState> {
    ACTIVE_ISLAND.with(|slot| {
        if let Some(existing) = slot.borrow().as_ref() {
            return existing.clone();
        }
        let context = MainContext::new();
        let main_loop = MainLoop::new(context.clone());
        let island = UiIslandState::new("main".to_owned(), context, main_loop);
        *slot.borrow_mut() = Some(island.clone());
        island
    })
}

pub(crate) fn current_island_id_if_bound() -> Option<IslandId> {
    ACTIVE_ISLAND.with(|slot| slot.borrow().as_ref().map(|island| island.id))
}

pub(crate) fn register_live_window(window: &Window) {
    let island = current_island();
    let mut windows = island.live_windows.borrow_mut();
    windows.retain(|weak| weak.upgrade().is_some());
    windows.push(window.downgrade());
}

pub(crate) fn live_windows_on_current_island() -> Vec<Window> {
    let island = current_island();
    let mut windows = island.live_windows.borrow_mut();
    windows.retain(|weak| weak.upgrade().is_some());
    windows.iter().filter_map(|weak| weak.upgrade()).collect()
}

pub(crate) fn note_gpu_preference_applied_on_current_island() {
    current_island().gpu_syncs.fetch_add(1, Ordering::AcqRel);
}

pub(crate) fn default_construction_context() -> WidgetConstructionContext {
    current_island().construction_context.clone()
}

pub(crate) fn default_style_engine() -> StyleEngine {
    let island = current_island();
    if let Some(engine) = island.style_engine.borrow().as_ref() {
        return engine.clone();
    }
    let engine = crate::theme::build_island_style_engine();
    *island.style_engine.borrow_mut() = Some(engine.clone());
    engine
}

pub(crate) fn default_effect_engine() -> EffectEngine {
    let island = current_island();
    if let Some(engine) = island.effect_engine.borrow().as_ref() {
        return engine.clone();
    }
    let engine = crate::effects::build_island_effect_engine();
    *island.effect_engine.borrow_mut() = Some(engine.clone());
    engine
}

pub(crate) fn default_motion_engine() -> MotionEngine {
    let island = current_island();
    if let Some(engine) = island.motion_engine.borrow().as_ref() {
        return engine.clone();
    }
    let engine = crate::motion::build_island_motion_engine();
    *island.motion_engine.borrow_mut() = Some(engine.clone());
    engine
}

pub(crate) fn default_resources() -> ResourceRegistry {
    let island = current_island();
    let mut slot = island.resources.borrow_mut();
    slot.get_or_insert_with(ResourceRegistry::new).clone()
}

pub(crate) fn default_color_settings() -> ColorChooserSettings {
    let island = current_island();
    let mut slot = island.color_settings.borrow_mut();
    slot.get_or_insert_with(ColorChooserSettings::new_memory_internal)
        .clone()
}

pub(crate) fn set_default_color_settings(settings: &ColorChooserSettings) {
    let island = current_island();
    *island.color_settings.borrow_mut() = Some(settings.clone());
}

pub(crate) fn default_im_module_registry() -> ImModuleRegistry {
    let island = current_island();
    let mut slot = island.im_modules.borrow_mut();
    slot.get_or_insert_with(ImModuleRegistry::default).clone()
}

fn broadcast_to_other_islands(
    exclude: Option<IslandId>,
    make_task: impl Fn() -> Box<dyn FnOnce() + Send>,
) {
    let targets: Vec<MainLoopHandle> = {
        let registry = island_registry()
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        registry
            .values()
            .filter(|entry| {
                entry.alive.load(Ordering::Acquire) && exclude.is_none_or(|id| id != entry.id)
            })
            .map(|entry| entry.loop_handle.clone())
            .collect()
    };
    for handle in targets {
        let task = make_task();
        let _ = handle.post(task);
    }
}

pub(crate) fn broadcast_theme_changed(origin: Option<IslandId>) {
    broadcast_to_other_islands(origin, || {
        Box::new(|| {
            crate::theme::sync_current_island_theme();
        })
    });
}

pub(crate) fn broadcast_effect_settings_changed(origin: Option<IslandId>) {
    broadcast_to_other_islands(origin, || {
        Box::new(|| {
            crate::effects::sync_current_island_effects();
        })
    });
}

pub(crate) fn broadcast_motion_settings_changed(origin: Option<IslandId>) {
    broadcast_to_other_islands(origin, || {
        Box::new(|| {
            crate::motion::sync_current_island_motion();
        })
    });
}

pub(crate) fn broadcast_gpu_preference_changed(origin: Option<IslandId>) {
    broadcast_to_other_islands(origin, || {
        Box::new(|| {
            crate::window::apply_global_gpu_preference_on_current_island();
        })
    });
}

/// Session view handed to an island's init closure on its dedicated UI OS thread.
pub struct UiIslandSession {
    island: Rc<UiIslandState>,
}

impl UiIslandSession {
    pub fn id(&self) -> IslandId {
        self.island.id
    }

    pub fn name(&self) -> &str {
        &self.island.name
    }

    pub fn context(&self) -> &MainContext {
        &self.island.context
    }

    pub fn main_loop(&self) -> &MainLoop {
        &self.island.main_loop
    }

    pub fn loop_handle(&self) -> MainLoopHandle {
        self.island.main_loop.handle()
    }

    pub fn task_scope(&self) -> TaskScope {
        self.island.task_scope.clone()
    }

    /// Retains an island-local (!Send) value until this UI Island shuts down.
    pub fn retain<T: 'static>(&self, value: T) {
        self.island.retained.borrow_mut().push(Box::new(value));
    }

    pub fn quit(&self) {
        self.island.task_scope.cancel_all();
        self.island.main_loop.main_quit();
    }
}

/// Cloneable Send+Sync handle controlling a running UI Island from any thread.
#[derive(Clone)]
pub struct IslandHandle {
    id: IslandId,
    name: Arc<str>,
    loop_handle: MainLoopHandle,
    task_scope: TaskScope,
    alive: Arc<AtomicBool>,
    gpu_syncs: Arc<AtomicU64>,
    join: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl std::fmt::Debug for IslandHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IslandHandle")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("running", &self.is_running())
            .finish()
    }
}

impl IslandHandle {
    pub const fn id(&self) -> IslandId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn main_loop(&self) -> MainLoopHandle {
        self.loop_handle.clone()
    }

    pub fn task_scope(&self) -> TaskScope {
        self.task_scope.clone()
    }

    pub fn is_running(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn gpu_preference_sync_count(&self) -> u64 {
        self.gpu_syncs.load(Ordering::Acquire)
    }

    /// Posts a one-shot callback onto this island's own UI thread without touching other islands.
    pub fn post(&self, task: impl FnOnce() + Send + 'static) -> Result<(), ToolkitError> {
        if !self.is_running() {
            return Err(ToolkitError::new(
                ErrorDomain::Toolkit,
                ErrorKind::Unavailable,
                "ui island: closed",
            ));
        }
        self.loop_handle.post(task).map(|_| ())
    }

    /// Cancels island-scoped tasks and exits the island's MainLoop cleanly.
    pub fn quit(&self) {
        self.task_scope.cancel_all();
        let _ = self.loop_handle.close();
    }

    /// Requests shutdown if still running and blocks until the island's OS thread exits.
    pub fn join(&self) {
        self.quit();
        if let Some(handle) = self.join.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = handle.join();
        }
    }
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<IslandId>();
    assert_send_sync::<IslandSurfaceKey>();
    assert_send_sync::<IslandWindowEvent>();
    assert_send_sync::<IslandHandle>();
};

struct StartupGate {
    ready: Mutex<Option<(IslandId, MainLoopHandle, TaskScope, Arc<AtomicBool>, Arc<AtomicU64>)>>,
    cv: Condvar,
}

/// Entry point for inspecting the current thread's UI Island or spawning new independent islands.
pub struct UiIsland;

impl UiIsland {
    pub fn current_id() -> IslandId {
        current_island().id
    }

    pub fn current_context() -> MainContext {
        current_island().context.clone()
    }

    pub fn current_loop() -> MainLoop {
        current_island().main_loop.clone()
    }

    pub fn current_handle() -> MainLoopHandle {
        current_island().main_loop.handle()
    }

    pub fn current_task_scope() -> TaskScope {
        current_island().task_scope.clone()
    }

    /// Returns how many live UI Islands are currently registered across the process.
    pub fn active_island_count() -> usize {
        island_registry()
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|entry| entry.alive.load(Ordering::Acquire))
            .count()
    }

    /// Returns the IslandIds of all currently active UI Islands across the process.
    pub fn active_island_ids() -> Vec<IslandId> {
        island_registry()
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|entry| entry.alive.load(Ordering::Acquire))
            .map(|entry| entry.id)
            .collect()
    }

    /// Spawns a dedicated UI Island on its own OS thread with an independent MainContext/MainLoop.
    /// Waits until init completes before returning the Send+Sync IslandHandle.
    pub fn spawn<F>(name: impl Into<String>, init: F) -> Result<IslandHandle, ToolkitError>
    where
        F: FnOnce(&UiIslandSession) + Send + 'static,
    {
        let label = name.into();
        let thread_name = format!("{ISLAND_THREAD_PREFIX}{label}");
        let gate = Arc::new(StartupGate {
            ready: Mutex::new(None),
            cv: Condvar::new(),
        });
        let worker_gate = gate.clone();
        let worker_name = label.clone();

        let join_handle = thread::Builder::new()
            .name(thread_name)
            .stack_size(ISLAND_THREAD_STACK_BYTES)
            .spawn(move || {
                let context = MainContext::new();
                let main_loop = MainLoop::new(context.clone());
                let island = UiIslandState::new(worker_name, context, main_loop.clone());
                ACTIVE_ISLAND.with(|slot| {
                    *slot.borrow_mut() = Some(island.clone());
                });
                let session = UiIslandSession {
                    island: island.clone(),
                };
                init(&session);
                {
                    let mut guard = worker_gate
                        .ready
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    *guard = Some((
                        island.id,
                        island.main_loop.handle(),
                        island.task_scope.clone(),
                        island.alive.clone(),
                        island.gpu_syncs.clone(),
                    ));
                    worker_gate.cv.notify_all();
                }
                let _ = main_loop.main();
                island.shutdown();
                ACTIVE_ISLAND.with(|slot| {
                    *slot.borrow_mut() = None;
                });
            })
            .map_err(|err| {
                ToolkitError::message(
                    ErrorDomain::Toolkit,
                    ErrorKind::Unavailable,
                    format!("ui island: thread spawn failed: {err}"),
                )
            })?;

        let (id, loop_handle, task_scope, alive, gpu_syncs) = {
            let mut guard = gate.ready.lock().unwrap_or_else(PoisonError::into_inner);
            while guard.is_none() {
                guard = gate.cv.wait(guard).unwrap_or_else(PoisonError::into_inner);
            }
            guard.take().expect("island startup gate")
        };

        Ok(IslandHandle {
            id,
            name: Arc::from(label),
            loop_handle,
            task_scope,
            alive,
            gpu_syncs,
            join: Arc::new(Mutex::new(Some(join_handle))),
        })
    }
}
