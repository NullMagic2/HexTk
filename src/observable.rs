//! Module: hex_toolkit.observable
//! Purpose: Provide thread-safe frame-coalesced Observable values and Send+Sync UiProxy handles.
//! Created: 2026-12-25
//! Architecture: Replaces legacy WidgetTree and manual idle_add plumbing with atomic-dirty
//! Observable subscriptions and a per-MainContext WidgetRegistry plus batched UiCommandQueue.
//! Background threads never lock widgets; updates coalesce and apply on the owning UI thread.

#![deny(unsafe_code)]

use crate::context::MainContext;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::handle::RcHandle;
use crate::progress_bar::ProgressBar;
use crate::scale::Scale;
use crate::widget::{Label, WidgetState};
use crate::window::Window;
use std::any::Any;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::task::{Context, Poll, Waker};

const SUBSCRIBER_PRUNE_THRESHOLD: usize = 16;
const REGISTRY_PRUNE_THRESHOLD: usize = 64;
const INITIAL_GENERATION: u64 = 1;

static NEXT_WIDGET_ID: AtomicU64 = AtomicU64::new(1);

/// Error returned when sending a command to a UiProxy whose widget was destroyed or dropped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetGone;

impl fmt::Display for WidgetGone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("target widget is no longer alive")
    }
}

impl std::error::Error for WidgetGone {}

impl From<WidgetGone> for ToolkitError {
    fn from(_: WidgetGone) -> Self {
        ToolkitError::new(
            ErrorDomain::Widget,
            ErrorKind::Destroyed,
            "proxy: target widget is no longer alive",
        )
    }
}

/// Stable, copyable, thread-safe identity for a widget registered in a MainContext.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct WidgetId(u64);

impl WidgetId {
    pub fn next() -> Self {
        Self(NEXT_WIDGET_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

struct ObservableSubscriber {
    dirty: AtomicBool,
    alive: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl ObservableSubscriber {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            dirty: AtomicBool::new(false),
            alive: AtomicBool::new(true),
            waker: Mutex::new(None),
        })
    }

    fn mark_dirty_and_wake(&self) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        if !self.dirty.swap(true, Ordering::AcqRel) {
            let waker = lock_unpoison(&self.waker).take();
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }

    fn close(&self) {
        self.alive.store(false, Ordering::Release);
        let waker = lock_unpoison(&self.waker).take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// Handle allowing explicit disconnection of an Observable UI binding.
#[derive(Clone)]
pub struct BindingHandle {
    subscriber: Arc<ObservableSubscriber>,
}

impl BindingHandle {
    pub fn unbind(&self) {
        self.subscriber.close();
    }

    pub fn is_active(&self) -> bool {
        self.subscriber.alive.load(Ordering::Acquire)
    }
}

struct ObservableInner<T> {
    value: RwLock<Arc<T>>,
    generation: AtomicU64,
    subscribers: Mutex<Vec<Arc<ObservableSubscriber>>>,
}

/// Thread-safe reactive value with automatic frame coalescing for UI widget bindings.
pub struct Observable<T> {
    inner: Arc<ObservableInner<T>>,
}

impl<T> Clone for Observable<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: Default + Send + Sync + 'static> Default for Observable<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: fmt::Debug> fmt::Debug for Observable<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = read_unpoison(&self.inner.value);
        f.debug_struct("Observable")
            .field("generation", &self.inner.generation.load(Ordering::Acquire))
            .field("value", &**value)
            .finish()
    }
}

impl<T: Send + Sync + 'static> Observable<T> {
    pub fn new(initial: T) -> Self {
        Self {
            inner: Arc::new(ObservableInner {
                value: RwLock::new(Arc::new(initial)),
                generation: AtomicU64::new(INITIAL_GENERATION),
                subscribers: Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn generation(&self) -> u64 {
        self.inner.generation.load(Ordering::Acquire)
    }

    pub fn get_arc(&self) -> Arc<T> {
        read_unpoison(&self.inner.value).clone()
    }

    pub fn get(&self) -> T
    where
        T: Clone,
    {
        (**read_unpoison(&self.inner.value)).clone()
    }

    /// Replaces the value and wakes each subscribed UI binding at most once per UI turn.
    pub fn set(&self, next: T) -> u64 {
        {
            let mut slot = write_unpoison(&self.inner.value);
            *slot = Arc::new(next);
        }
        let generation = self.inner.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.notify_subscribers();
        generation
    }

    /// Updates the value only when it differs from the current one, avoiding redundant wakes.
    pub fn set_if_changed(&self, next: T) -> bool
    where
        T: PartialEq,
    {
        {
            let mut slot = write_unpoison(&self.inner.value);
            if **slot == next {
                return false;
            }
            *slot = Arc::new(next);
        }
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
        self.notify_subscribers();
        true
    }

    /// Clones, mutates, stores the updated value, and notifies subscribed UI bindings.
    pub fn update(&self, mutate: impl FnOnce(&mut T)) -> u64
    where
        T: Clone,
    {
        {
            let mut slot = write_unpoison(&self.inner.value);
            let mut copy = (**slot).clone();
            mutate(&mut copy);
            *slot = Arc::new(copy);
        }
        let generation = self.inner.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.notify_subscribers();
        generation
    }

    pub fn subscriber_count(&self) -> usize {
        let mut list = lock_unpoison(&self.inner.subscribers);
        list.retain(|sub| sub.alive.load(Ordering::Acquire));
        list.len()
    }

    /// Binds a UI widget on context to this Observable, applying immediately and coalescing updates.
    pub fn bind<W, F>(&self, context: &MainContext, target: &W, mut apply: F) -> BindingHandle
    where
        W: RcHandle + 'static,
        F: FnMut(&W, &T) + 'static,
    {
        let initial = self.get_arc();
        apply(target, &initial);
        let subscriber = ObservableSubscriber::new();
        {
            let mut list = lock_unpoison(&self.inner.subscribers);
            if list.len() >= SUBSCRIBER_PRUNE_THRESHOLD {
                list.retain(|sub| sub.alive.load(Ordering::Acquire));
            }
            list.push(subscriber.clone());
        }
        let future = ObservableBindFuture {
            observable: self.clone(),
            subscriber: subscriber.clone(),
            weak: target.downgrade(),
            apply,
        };
        context.spawn_local(future);
        BindingHandle { subscriber }
    }

    fn notify_subscribers(&self) {
        let subs = {
            let mut list = lock_unpoison(&self.inner.subscribers);
            if list.is_empty() {
                return;
            }
            if list.len() >= SUBSCRIBER_PRUNE_THRESHOLD {
                list.retain(|sub| sub.alive.load(Ordering::Acquire));
            }
            list.clone()
        };
        for sub in subs {
            sub.mark_dirty_and_wake();
        }
    }
}

struct ObservableBindFuture<T, W: RcHandle, F> {
    observable: Observable<T>,
    subscriber: Arc<ObservableSubscriber>,
    weak: crate::handle::WeakHandle<W>,
    apply: F,
}

impl<T, W, F> Unpin for ObservableBindFuture<T, W, F> where W: RcHandle {}

impl<T, W, F> Future for ObservableBindFuture<T, W, F>
where
    T: Send + Sync + 'static,
    W: RcHandle + 'static,
    F: FnMut(&W, &T) + 'static,
{
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if !self.subscriber.alive.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        let Some(widget) = self.weak.upgrade() else {
            self.subscriber.alive.store(false, Ordering::Release);
            return Poll::Ready(());
        };
        if self.subscriber.dirty.swap(false, Ordering::AcqRel) {
            let latest = self.observable.get_arc();
            (self.apply)(&widget, &latest);
        }
        *lock_unpoison(&self.subscriber.waker) = Some(cx.waker().clone());
        if self.subscriber.dirty.load(Ordering::Acquire) {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

type TypeErasedUpgrader = Box<dyn Fn() -> Option<Box<dyn Any>>>;
type BoxedUiApply = Box<dyn FnOnce(Box<dyn Any>) + Send + 'static>;

struct RegisteredWidget {
    upgrade: TypeErasedUpgrader,
    alive: Arc<AtomicBool>,
}

/// Per-MainContext weak widget lookup table replacing legacy WidgetTree.
#[derive(Default)]
pub(crate) struct WidgetRegistry {
    entries: BTreeMap<WidgetId, RegisteredWidget>,
}

impl WidgetRegistry {
    pub(crate) fn register<W: RcHandle + 'static>(&mut self, target: &W) -> (WidgetId, Arc<AtomicBool>) {
        if self.entries.len() >= REGISTRY_PRUNE_THRESHOLD {
            self.prune();
        }
        let id = WidgetId::next();
        let weak = target.downgrade();
        let alive = Arc::new(AtomicBool::new(true));
        let alive_check = alive.clone();
        let upgrade: TypeErasedUpgrader = Box::new(move || match weak.upgrade() {
            Some(widget) => Some(Box::new(widget) as Box<dyn Any>),
            None => {
                alive_check.store(false, Ordering::Release);
                None
            }
        });
        self.entries.insert(id, RegisteredWidget { upgrade, alive: alive.clone() });
        (id, alive)
    }

    pub(crate) fn upgrade(&mut self, id: WidgetId) -> Option<Box<dyn Any>> {
        let upgraded = self.entries.get(&id).and_then(|entry| (entry.upgrade)());
        if upgraded.is_none()
            && let Some(entry) = self.entries.remove(&id)
        {
            entry.alive.store(false, Ordering::Release);
        }
        upgraded
    }

    fn prune(&mut self) {
        self.entries.retain(|_, entry| {
            let live = entry.alive.load(Ordering::Acquire) && (entry.upgrade)().is_some();
            if !live {
                entry.alive.store(false, Ordering::Release);
            }
            live
        });
    }

    pub(crate) fn clear(&mut self) {
        for (_, entry) in std::mem::take(&mut self.entries) {
            entry.alive.store(false, Ordering::Release);
        }
    }
}

struct QueuedCommand {
    id: WidgetId,
    apply: BoxedUiApply,
}

struct QueueInner {
    commands: Mutex<VecDeque<QueuedCommand>>,
    dirty: AtomicBool,
    closed: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

/// Thread-safe batched command queue drained once per UI turn on its owning MainContext.
#[derive(Clone)]
pub struct UiCommandQueue {
    inner: Arc<QueueInner>,
}

impl UiCommandQueue {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(QueueInner {
                commands: Mutex::new(VecDeque::new()),
                dirty: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                waker: Mutex::new(None),
            }),
        }
    }

    fn push(&self, command: QueuedCommand) -> Result<(), WidgetGone> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(WidgetGone);
        }
        lock_unpoison(&self.inner.commands).push_back(command);
        if !self.inner.dirty.swap(true, Ordering::AcqRel) {
            let waker = lock_unpoison(&self.inner.waker).take();
            if let Some(waker) = waker {
                waker.wake();
            }
        }
        Ok(())
    }

    pub(crate) fn close(&self) {
        self.inner.closed.store(true, Ordering::Release);
        lock_unpoison(&self.inner.commands).clear();
        let waker = lock_unpoison(&self.inner.waker).take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub(crate) fn drain_future(&self, context: &MainContext) -> UiCommandDrainFuture {
        UiCommandDrainFuture {
            queue: self.clone(),
            context: context.downgrade(),
        }
    }
}

pub(crate) struct UiCommandDrainFuture {
    queue: UiCommandQueue,
    context: crate::context::WeakMainContext,
}

impl Future for UiCommandDrainFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.queue.inner.closed.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        let Some(context) = self.context.upgrade() else {
            self.queue.close();
            return Poll::Ready(());
        };
        self.queue.inner.dirty.store(false, Ordering::Release);
        let batch: Vec<_> = lock_unpoison(&self.queue.inner.commands).drain(..).collect();
        for command in batch {
            if let Some(widget) = context.upgrade_registered_widget(command.id) {
                (command.apply)(widget);
            }
        }
        *lock_unpoison(&self.queue.inner.waker) = Some(cx.waker().clone());
        if !lock_unpoison(&self.queue.inner.commands).is_empty() {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

/// Thread-safe handle for enqueuing batched UI mutations on a widget from any thread.
pub struct UiProxy<W: RcHandle + 'static> {
    id: WidgetId,
    queue: UiCommandQueue,
    alive: Arc<AtomicBool>,
    _marker: PhantomData<fn() -> W>,
}

impl<W: RcHandle + 'static> Clone for UiProxy<W> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            queue: self.queue.clone(),
            alive: self.alive.clone(),
            _marker: PhantomData,
        }
    }
}

impl<W: RcHandle + 'static> fmt::Debug for UiProxy<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UiProxy")
            .field("id", &self.id)
            .field("alive", &self.is_alive())
            .finish()
    }
}

impl<W: RcHandle + 'static> UiProxy<W> {
    /// Creates a Send+Sync proxy registered on the given MainContext.
    pub fn new(context: &MainContext, target: &W) -> Self {
        let (id, alive, queue) = context.register_widget_proxy(target);
        Self {
            id,
            queue,
            alive,
            _marker: PhantomData,
        }
    }

    pub fn widget_id(&self) -> WidgetId {
        self.id
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire) && !self.queue.inner.closed.load(Ordering::Acquire)
    }

    /// Enqueues a mutation to execute on the UI thread; returns Err(WidgetGone) if destroyed.
    pub fn try_update<F>(&self, apply: F) -> Result<(), WidgetGone>
    where
        F: FnOnce(&W) + Send + 'static,
    {
        if !self.is_alive() {
            return Err(WidgetGone);
        }
        let command = QueuedCommand {
            id: self.id,
            apply: Box::new(move |any: Box<dyn Any>| {
                if let Ok(widget) = any.downcast::<W>() {
                    apply(&widget);
                }
            }),
        };
        self.queue.push(command)
    }

    /// Enqueues a mutation to execute on the UI thread, silently ignoring destroyed targets.
    pub fn update<F>(&self, apply: F)
    where
        F: FnOnce(&W) + Send + 'static,
    {
        let _ = self.try_update(apply);
    }
}

impl UiProxy<Label> {
    pub fn set_text(&self, text: impl Into<String>) {
        let text = text.into();
        self.update(move |label| {
            let _ = label.set_text(text);
        });
    }

    pub fn try_set_text(&self, text: impl Into<String>) -> Result<(), WidgetGone> {
        let text = text.into();
        self.try_update(move |label| {
            let _ = label.set_text(text);
        })
    }

    pub fn set_label(&self, text: impl Into<String>) {
        let text = text.into();
        self.update(move |label| {
            let _ = label.set_label(text);
        });
    }
}

impl UiProxy<ProgressBar> {
    pub fn set_fraction(&self, fraction: f64) {
        self.update(move |bar| bar.set_fraction(fraction));
    }

    pub fn try_set_fraction(&self, fraction: f64) -> Result<(), WidgetGone> {
        self.try_update(move |bar| bar.set_fraction(fraction))
    }

    pub fn set_text(&self, text: Option<String>) {
        self.update(move |bar| {
            let _ = bar.set_text(text.as_deref());
        });
    }
}

impl UiProxy<Scale> {
    pub fn set_value(&self, value: f64) {
        self.update(move |scale| {
            let _ = scale.set_value(value);
        });
    }

    pub fn try_set_value(&self, value: f64) -> Result<(), WidgetGone> {
        self.try_update(move |scale| {
            let _ = scale.set_value(value);
        })
    }
}

impl UiProxy<WidgetState> {
    pub fn set_visible(&self, visible: bool) {
        self.update(move |widget| {
            let _ = widget.set_visible(visible);
        });
    }

    pub fn try_set_visible(&self, visible: bool) -> Result<(), WidgetGone> {
        self.try_update(move |widget| {
            let _ = widget.set_visible(visible);
        })
    }

    pub fn set_sensitive(&self, sensitive: bool) {
        self.update(move |widget| {
            let _ = widget.set_sensitive(sensitive);
        });
    }

    pub fn try_set_sensitive(&self, sensitive: bool) -> Result<(), WidgetGone> {
        self.try_update(move |widget| {
            let _ = widget.set_sensitive(sensitive);
        })
    }
}

impl UiProxy<Window> {
    pub fn set_title(&self, title: Option<String>) {
        self.update(move |window| {
            let _ = window.set_title(title.as_deref());
        });
    }

    pub fn try_set_title(&self, title: Option<String>) -> Result<(), WidgetGone> {
        self.try_update(move |window| {
            let _ = window.set_title(title.as_deref());
        })
    }
}

impl crate::concurrency::AsTaskScope for WidgetState {
    fn as_task_scope(&self) -> crate::concurrency::TaskScope {
        self.task_scope()
    }
}

impl crate::concurrency::AsTaskScope for Window {
    fn as_task_scope(&self) -> crate::concurrency::TaskScope {
        self.widget().task_scope()
    }
}

impl crate::concurrency::AsTaskScope for Label {
    fn as_task_scope(&self) -> crate::concurrency::TaskScope {
        self.widget().task_scope()
    }
}

impl crate::concurrency::AsTaskScope for ProgressBar {
    fn as_task_scope(&self) -> crate::concurrency::TaskScope {
        self.widget().task_scope()
    }
}

impl crate::concurrency::AsTaskScope for Scale {
    fn as_task_scope(&self) -> crate::concurrency::TaskScope {
        self.widget().task_scope()
    }
}

impl WidgetState {
    pub fn proxy(&self, context: &MainContext) -> UiProxy<Self> {
        UiProxy::new(context, self)
    }

    pub fn spawn_local(
        &self,
        context: &MainContext,
        future: impl Future<Output = ()> + 'static,
    ) -> crate::concurrency::TaskHandle {
        self.task_scope().spawn_local(context, future)
    }

    pub fn bind<T: Send + Sync + 'static>(
        &self,
        context: &MainContext,
        observable: &Observable<T>,
        apply: impl FnMut(&Self, &T) + 'static,
    ) -> BindingHandle {
        observable.bind(context, self, apply)
    }

    pub fn bind_visible(&self, context: &MainContext, observable: &Observable<bool>) -> BindingHandle {
        observable.bind(context, self, |widget, visible| {
            let _ = widget.set_visible(*visible);
        })
    }

    pub fn bind_sensitive(
        &self,
        context: &MainContext,
        observable: &Observable<bool>,
    ) -> BindingHandle {
        observable.bind(context, self, |widget, sensitive| {
            let _ = widget.set_sensitive(*sensitive);
        })
    }
}

impl Window {
    pub fn task_scope(&self) -> crate::concurrency::TaskScope {
        self.widget().task_scope()
    }

    pub fn proxy(&self, context: &MainContext) -> UiProxy<Self> {
        UiProxy::new(context, self)
    }

    pub fn spawn_local(
        &self,
        context: &MainContext,
        future: impl Future<Output = ()> + 'static,
    ) -> crate::concurrency::TaskHandle {
        self.task_scope().spawn_local(context, future)
    }
}

impl Label {
    pub fn task_scope(&self) -> crate::concurrency::TaskScope {
        self.widget().task_scope()
    }

    pub fn proxy(&self, context: &MainContext) -> UiProxy<Self> {
        UiProxy::new(context, self)
    }

    pub fn bind_text(&self, context: &MainContext, observable: &Observable<String>) -> BindingHandle {
        observable.bind(context, self, |label, text| {
            let _ = label.set_text(text.as_str());
        })
    }
}

impl ProgressBar {
    pub fn task_scope(&self) -> crate::concurrency::TaskScope {
        self.widget().task_scope()
    }

    pub fn proxy(&self, context: &MainContext) -> UiProxy<Self> {
        UiProxy::new(context, self)
    }

    pub fn bind_fraction(
        &self,
        context: &MainContext,
        observable: &Observable<f64>,
    ) -> BindingHandle {
        observable.bind(context, self, |bar, fraction| {
            bar.set_fraction(*fraction);
        })
    }
}

impl Scale {
    pub fn task_scope(&self) -> crate::concurrency::TaskScope {
        self.widget().task_scope()
    }

    pub fn proxy(&self, context: &MainContext) -> UiProxy<Self> {
        UiProxy::new(context, self)
    }

    /// Two-way reactive binding between a Scale slider and an Observable<f64>.
    pub fn bind_value(&self, context: &MainContext, observable: &Observable<f64>) -> BindingHandle {
        let obs_from_ui = observable.clone();
        self.connect_value_changed(move |value| {
            obs_from_ui.set_if_changed(*value);
        });
        observable.bind(context, self, |scale, value| {
            if (scale.value() - *value).abs() > f64::EPSILON {
                let _ = scale.set_value(*value);
            }
        })
    }
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<WidgetId>();
    assert_send_sync::<Observable<String>>();
    assert_send_sync::<Observable<f64>>();
    assert_send_sync::<UiProxy<Label>>();
    assert_send_sync::<UiProxy<ProgressBar>>();
    assert_send_sync::<UiProxy<Scale>>();
    assert_send_sync::<UiProxy<WidgetState>>();
    assert_send_sync::<UiProxy<Window>>();
};

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read_unpoison<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_unpoison<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}
