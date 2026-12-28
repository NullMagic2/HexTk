//! Module: hex_toolkit.concurrency
//! Purpose: Provide persistent CPU/IO worker pools, scoped dedicated threads, and macro grammar.
//! Created: 2026-12-25
//! Architecture: Replaces ad-hoc thread spawns and legacy global locks with panic-isolated worker
//! pools, Condvar-backed interruptible ThreadContext loops, latest-wins keyed TaskScope lifetime
//! management, safe MainContext UI continuations, and front-door macros (thread!, io!, work!, parallel!).

#![deny(unsafe_code)]

use crate::context::MainContext;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::handle::RcHandle;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const DEFAULT_CPU_WORKERS_FALLBACK: usize = 4;
const MAX_CPU_POOL_WORKERS: usize = 64;
const MAX_FILE_IO_POOL_WORKERS: usize = 16;
const MAX_NET_IO_POOL_WORKERS: usize = 32;
const IO_WORKER_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_THREAD_STACK_BYTES: usize = 2 * 1024 * 1024;
const SCOPE_PRUNE_THRESHOLD: usize = 32;
const MIN_PROGRESS: f32 = 0.0;
const MAX_PROGRESS: f32 = 1.0;

type BoxedJob = Box<dyn FnOnce() + Send + 'static>;
type ProgressCallback = Arc<dyn Fn(f32) + Send + Sync>;
type ErrorCallback = Arc<dyn Fn(TaskError) + Send + Sync>;

/// Human-friendly duration literals for timeouts, debounces, and periodic thread loops.
pub trait DurationExt {
    fn us(self) -> Duration;

    fn ms(self) -> Duration;

    fn secs(self) -> Duration;
}

impl DurationExt for u64 {
    fn us(self) -> Duration {
        Duration::from_micros(self)
    }

    fn ms(self) -> Duration {
        Duration::from_millis(self)
    }

    fn secs(self) -> Duration {
        Duration::from_secs(self)
    }
}

/// Failure modes for pooled tasks, offloaded futures, and dedicated threads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskError {
    Panicked,
    Cancelled,
    TimedOut,
    SpawnFailed(String),
    PoolUnavailable,
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Panicked => f.write_str("task panicked"),
            Self::Cancelled => f.write_str("task cancelled"),
            Self::TimedOut => f.write_str("task timed out"),
            Self::SpawnFailed(reason) => write!(f, "thread spawn failed: {reason}"),
            Self::PoolUnavailable => f.write_str("worker pool unavailable"),
        }
    }
}

impl std::error::Error for TaskError {}

impl From<TaskError> for ToolkitError {
    fn from(error: TaskError) -> Self {
        let kind = match &error {
            TaskError::Cancelled => ErrorKind::Stale,
            TaskError::TimedOut => ErrorKind::Busy,
            TaskError::SpawnFailed(_) => ErrorKind::Io,
            TaskError::PoolUnavailable | TaskError::Panicked => ErrorKind::Unavailable,
        };
        ToolkitError::message(ErrorDomain::Toolkit, kind, format!("concurrency: {error}"))
    }
}

/// Scheduling hint for dedicated OS threads created with thread! or ThreadBuilder.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ThreadPriority {
    Low,
    #[default]
    Normal,
    High,
    Realtime,
}

/// Execution lane selecting the specialized threadpool for a pooled task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkLane {
    Cpu,
    FileIo,
    NetIo,
}

#[derive(Default)]
struct CancelState {
    cancelled: bool,
    timed_out: bool,
}

/// Cooperative cancellation signal with instant Condvar wakeups for sleeping threads.
#[derive(Clone, Default)]
pub struct CancelToken {
    inner: Arc<(Mutex<CancelState>, Condvar)>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) -> bool {
        let mut state = lock_unpoison(&self.inner.0);
        if state.cancelled {
            return false;
        }
        state.cancelled = true;
        drop(state);
        self.inner.1.notify_all();
        true
    }

    pub(crate) fn cancel_timeout(&self) -> bool {
        let mut state = lock_unpoison(&self.inner.0);
        if state.cancelled {
            return false;
        }
        state.cancelled = true;
        state.timed_out = true;
        drop(state);
        self.inner.1.notify_all();
        true
    }

    pub fn is_cancelled(&self) -> bool {
        lock_unpoison(&self.inner.0).cancelled
    }

    pub fn is_timed_out(&self) -> bool {
        lock_unpoison(&self.inner.0).timed_out
    }

    /// Waits up to duration, returning false immediately if cancelled during the wait.
    pub fn wait_timeout(&self, duration: Duration) -> bool {
        let Some(deadline) = Instant::now().checked_add(duration) else {
            return !self.is_cancelled();
        };
        self.wait_until(deadline)
    }

    /// Waits until deadline, returning false immediately if cancelled beforehand.
    pub fn wait_until(&self, deadline: Instant) -> bool {
        let mut state = lock_unpoison(&self.inner.0);
        while !state.cancelled {
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            let (guard, timeout) = self
                .inner
                .1
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            state = guard;
            if timeout.timed_out() {
                return !state.cancelled;
            }
        }
        false
    }
}

impl fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = lock_unpoison(&self.inner.0);
        f.debug_struct("CancelToken")
            .field("cancelled", &state.cancelled)
            .field("timed_out", &state.timed_out)
            .finish()
    }
}

/// Execution context passed to dedicated threads and cancellable pooled tasks.
#[derive(Clone)]
pub struct ThreadContext {
    cancel: CancelToken,
    progress: Option<ProgressCallback>,
    next_tick: Option<Instant>,
    last_frame_seq: Option<u64>,
}

impl ThreadContext {
    pub(crate) fn new(cancel: CancelToken, progress: Option<ProgressCallback>) -> Self {
        Self {
            cancel,
            progress,
            next_tick: None,
            last_frame_seq: None,
        }
    }

    pub fn is_alive(&self) -> bool {
        !self.cancel.is_cancelled()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// Interruptible sleep that wakes immediately and returns false on cancellation.
    pub fn sleep(&self, duration: Duration) -> bool {
        self.cancel.wait_timeout(duration)
    }

    /// Drift-free periodic loop helper: fires immediately on first call if alive, then sleeps.
    pub fn every(&mut self, interval: Duration) -> bool {
        if !self.is_alive() {
            return false;
        }
        let now = Instant::now();
        match self.next_tick {
            None => {
                self.next_tick = now.checked_add(interval);
                true
            }
            Some(deadline) => {
                if !self.cancel.wait_until(deadline) {
                    return false;
                }
                let next = deadline
                    .checked_add(interval)
                    .filter(|target| *target > Instant::now())
                    .or_else(|| Instant::now().checked_add(interval));
                self.next_tick = next;
                self.is_alive()
            }
        }
    }

    /// Paces a custom GPU thread to the target FrameProducer's display refresh and exits on close.
    pub fn every_frame(&mut self, producer: &crate::gpu::FrameProducer) -> bool {
        producer.wait_next_frame(&self.cancel, &mut self.last_frame_seq)
    }

    /// Reports normalized progress in [0.0, 1.0] to any attached progress observer.
    pub fn report_progress(&self, fraction: f32) {
        if let Some(callback) = &self.progress {
            let clamped = if fraction.is_nan() {
                MIN_PROGRESS
            } else {
                fraction.clamp(MIN_PROGRESS, MAX_PROGRESS)
            };
            callback(clamped);
        }
    }
}

/// Owning handle for a running pooled task or dedicated thread; cancels on drop unless detached.
#[must_use = "dropping a TaskHandle cancels the task; attach it to a TaskScope or call detach()"]
pub struct TaskHandle {
    cancel: CancelToken,
    running: Arc<AtomicBool>,
    panicked: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
    detached: AtomicBool,
}

impl TaskHandle {
    fn new(
        cancel: CancelToken,
        running: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
    ) -> Self {
        Self::with_panic_flag(cancel, running, Arc::new(AtomicBool::new(false)), join)
    }

    fn with_panic_flag(
        cancel: CancelToken,
        running: Arc<AtomicBool>,
        panicked: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
    ) -> Self {
        Self {
            cancel,
            running,
            panicked,
            join: Mutex::new(join),
            detached: AtomicBool::new(false),
        }
    }

    fn cancelled() -> Self {
        let cancel = CancelToken::new();
        cancel.cancel();
        Self::new(cancel, Arc::new(AtomicBool::new(false)), None)
    }

    pub fn cancel(&self) -> bool {
        self.cancel.cancel()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn is_finished(&self) -> bool {
        if !self.is_running() {
            return true;
        }
        lock_unpoison(&self.join)
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
    }

    pub fn thread_id(&self) -> Option<thread::ThreadId> {
        lock_unpoison(&self.join)
            .as_ref()
            .map(|handle| handle.thread().id())
    }

    pub fn unpark(&self) {
        if let Some(handle) = lock_unpoison(&self.join).as_ref() {
            handle.thread().unpark();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// Allows the task or thread to continue running after this handle is dropped.
    pub fn detach(self) {
        self.detached.store(true, Ordering::Release);
    }

    /// Waits for a dedicated thread to exit without cancelling it.
    pub fn join(self) {
        let _ = self.join_checked();
    }

    /// Waits for a dedicated thread to exit without cancelling it, reporting panics.
    pub fn join_checked(self) -> Result<(), TaskError> {
        self.detached.store(true, Ordering::Release);
        let handle = lock_unpoison(&self.join).take();
        if let Some(handle) = handle
            && handle.join().is_err()
        {
            return Err(TaskError::Panicked);
        }
        if self.panicked.load(Ordering::Acquire) {
            return Err(TaskError::Panicked);
        }
        Ok(())
    }

    /// Cancels the task or thread and waits for a dedicated thread handle to finish exiting.
    pub fn cancel_and_join(self) {
        self.cancel.cancel();
        self.join();
    }
}

impl Drop for TaskHandle {
    fn drop(&mut self) {
        if !self.detached.load(Ordering::Acquire) {
            self.cancel.cancel();
        }
    }
}

impl fmt::Debug for TaskHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskHandle")
            .field("running", &self.is_running())
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

#[derive(Default)]
struct ScopeState {
    closed: bool,
    next_generation: u64,
    handles: Vec<TaskHandle>,
    keyed: BTreeMap<String, (u64, CancelToken)>,
}

struct ScopeInner {
    state: Mutex<ScopeState>,
}

impl Drop for ScopeInner {
    fn drop(&mut self) {
        let (handles, tokens) = {
            let mut state = lock_unpoison(&self.state);
            state.closed = true;
            let handles = std::mem::take(&mut state.handles);
            let tokens: Vec<_> = std::mem::take(&mut state.keyed)
                .into_values()
                .map(|(_, token)| token)
                .collect();
            (handles, tokens)
        };
        for token in tokens {
            token.cancel();
        }
        for handle in handles {
            handle.cancel();
        }
    }
}

/// Lifetime owner for tasks and dedicated threads; dropping the last clone cancels all work.
#[derive(Clone)]
pub struct TaskScope {
    inner: Arc<ScopeInner>,
}

impl Default for TaskScope {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskScope {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(ScopeInner {
                state: Mutex::new(ScopeState::default()),
            }),
        }
    }

    pub fn attach(&self, handle: TaskHandle) {
        let mut state = lock_unpoison(&self.inner.state);
        if state.closed {
            drop(state);
            handle.cancel();
            return;
        }
        if state.handles.len() >= SCOPE_PRUNE_THRESHOLD {
            state.handles.retain(|item| item.is_running());
        }
        state.handles.push(handle);
    }

    /// Registers a latest-wins keyed token, cancelling any previous task under the same key.
    pub fn register_key(&self, key: &str, token: CancelToken) -> Option<u64> {
        let (previous, generation) = {
            let mut state = lock_unpoison(&self.inner.state);
            if state.closed {
                return None;
            }
            state.next_generation += 1;
            let generation = state.next_generation;
            let previous = state.keyed.insert(key.to_owned(), (generation, token));
            (previous, generation)
        };
        if let Some((_, prior)) = previous {
            prior.cancel();
        }
        Some(generation)
    }

    pub fn is_key_current(&self, key: &str, generation: u64) -> bool {
        let state = lock_unpoison(&self.inner.state);
        !state.closed
            && state
                .keyed
                .get(key)
                .is_some_and(|(current, _)| *current == generation)
    }

    pub fn cancel_key(&self, key: &str) -> bool {
        let removed = lock_unpoison(&self.inner.state).keyed.remove(key);
        match removed {
            Some((_, token)) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    pub fn cancel_all(&self) {
        let (handles, tokens) = {
            let mut state = lock_unpoison(&self.inner.state);
            let handles = std::mem::take(&mut state.handles);
            let tokens: Vec<_> = std::mem::take(&mut state.keyed)
                .into_values()
                .map(|(_, token)| token)
                .collect();
            (handles, tokens)
        };
        for token in tokens {
            token.cancel();
        }
        for handle in handles {
            handle.cancel();
        }
    }

    pub fn close(&self) {
        {
            let mut state = lock_unpoison(&self.inner.state);
            state.closed = true;
        }
        self.cancel_all();
    }

    pub fn active_count(&self) -> usize {
        let mut state = lock_unpoison(&self.inner.state);
        state.handles.retain(|item| item.is_running());
        state.handles.len()
    }

    fn downgrade(&self) -> Weak<ScopeInner> {
        Arc::downgrade(&self.inner)
    }
}

/// Implemented by TaskScope, Window, and widgets so scope: &window works uniformly.
pub trait AsTaskScope {
    fn as_task_scope(&self) -> TaskScope;
}

impl AsTaskScope for TaskScope {
    fn as_task_scope(&self) -> TaskScope {
        self.clone()
    }
}

impl TaskScope {
    /// Spawns a local async Future on context that automatically cancels if this scope closes.
    pub fn spawn_local(
        &self,
        context: &MainContext,
        future: impl Future<Output = ()> + 'static,
    ) -> TaskHandle {
        let cancel = CancelToken::new();
        let running = Arc::new(AtomicBool::new(true));
        let token = cancel.clone();
        let flag = running.clone();
        let scoped = ScopedLocalFuture {
            future: Box::pin(future),
            cancel: token,
            running: flag,
        };
        context.spawn_local(scoped);
        let handle = TaskHandle::new(cancel, running, None);
        finish_handle(handle, Some(self.clone()))
    }
}

struct ScopedLocalFuture {
    future: Pin<Box<dyn Future<Output = ()>>>,
    cancel: CancelToken,
    running: Arc<AtomicBool>,
}

impl Future for ScopedLocalFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.cancel.is_cancelled() {
            self.running.store(false, Ordering::Release);
            return Poll::Ready(());
        }
        match self.future.as_mut().poll(cx) {
            Poll::Ready(()) => {
                self.running.store(false, Ordering::Release);
                Poll::Ready(())
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl fmt::Debug for TaskScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskScope")
            .field("active", &self.active_count())
            .finish()
    }
}

struct GlobalKeyRegistry {
    state: Mutex<(u64, BTreeMap<String, (u64, CancelToken)>)>,
}

fn global_keys() -> &'static GlobalKeyRegistry {
    static REGISTRY: OnceLock<GlobalKeyRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| GlobalKeyRegistry {
        state: Mutex::new((0, BTreeMap::new())),
    })
}

fn register_global_key(key: &str, token: CancelToken) -> u64 {
    let (previous, generation) = {
        let mut guard = lock_unpoison(&global_keys().state);
        guard.0 += 1;
        let generation = guard.0;
        let previous = guard.1.insert(key.to_owned(), (generation, token));
        (previous, generation)
    };
    if let Some((_, prior)) = previous {
        prior.cancel();
    }
    generation
}

fn is_global_key_current(key: &str, generation: u64) -> bool {
    let guard = lock_unpoison(&global_keys().state);
    guard
        .1
        .get(key)
        .is_some_and(|(current, _)| *current == generation)
}

#[derive(Clone)]
struct KeyGuard {
    scope: Option<Weak<ScopeInner>>,
    key: String,
    generation: u64,
}

impl KeyGuard {
    fn is_current(&self) -> bool {
        match &self.scope {
            Some(weak) => weak.upgrade().is_some_and(|inner| {
                let state = lock_unpoison(&inner.state);
                !state.closed
                    && state
                        .keyed
                        .get(&self.key)
                        .is_some_and(|(current, _)| *current == self.generation)
            }),
            None => is_global_key_current(&self.key, self.generation),
        }
    }
}

// Persistent CPU worker pool: fixed warm worker count sized to CPU cores.
struct CpuPool {
    queue: Arc<(Mutex<VecDeque<BoxedJob>>, Condvar)>,
    worker_count: usize,
}

impl CpuPool {
    fn new() -> Self {
        let count = thread::available_parallelism()
            .map_or(DEFAULT_CPU_WORKERS_FALLBACK, |cpus| cpus.get())
            .clamp(1, MAX_CPU_POOL_WORKERS);
        let queue = Arc::new((Mutex::new(VecDeque::<BoxedJob>::new()), Condvar::new()));
        let mut started = 0usize;
        for index in 0..count {
            let shared = queue.clone();
            let spawned = thread::Builder::new()
                .name(format!("hex-cpu-{index}"))
                .stack_size(DEFAULT_THREAD_STACK_BYTES)
                .spawn(move || cpu_worker_loop(shared));
            if spawned.is_ok() {
                started += 1;
            }
        }
        Self {
            queue,
            worker_count: started,
        }
    }

    fn submit(&self, job: BoxedJob) -> Result<(), TaskError> {
        if self.worker_count == 0 {
            return Err(TaskError::PoolUnavailable);
        }
        lock_unpoison(&self.queue.0).push_back(job);
        self.queue.1.notify_one();
        Ok(())
    }
}

fn cpu_worker_loop(queue: Arc<(Mutex<VecDeque<BoxedJob>>, Condvar)>) {
    loop {
        let job = {
            let mut guard = lock_unpoison(&queue.0);
            while guard.is_empty() {
                guard = queue
                    .1
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            guard.pop_front()
        };
        if let Some(job) = job {
            let _ = catch_unwind(AssertUnwindSafe(job));
        }
    }
}

fn cpu_pool() -> &'static CpuPool {
    static POOL: OnceLock<CpuPool> = OnceLock::new();
    POOL.get_or_init(CpuPool::new)
}

// Elastic blocking worker pool parameterized per I/O domain (file vs network/IPC).
struct ElasticPoolState {
    jobs: VecDeque<BoxedJob>,
    idle_workers: usize,
    total_workers: usize,
    next_id: u64,
}

struct ElasticPool {
    prefix: &'static str,
    max_workers: usize,
    shared: Arc<(Mutex<ElasticPoolState>, Condvar)>,
}

impl ElasticPool {
    fn new(prefix: &'static str, max_workers: usize) -> Self {
        Self {
            prefix,
            max_workers,
            shared: Arc::new((
                Mutex::new(ElasticPoolState {
                    jobs: VecDeque::new(),
                    idle_workers: 0,
                    total_workers: 0,
                    next_id: 0,
                }),
                Condvar::new(),
            )),
        }
    }

    fn submit(&self, job: BoxedJob) -> Result<(), TaskError> {
        let spawn_id = {
            let mut state = lock_unpoison(&self.shared.0);
            state.jobs.push_back(job);
            if state.idle_workers > 0 {
                None
            } else if state.total_workers < self.max_workers {
                state.total_workers += 1;
                state.next_id += 1;
                Some(state.next_id)
            } else {
                None
            }
        };
        if let Some(id) = spawn_id {
            let shared = self.shared.clone();
            let prefix = self.prefix;
            let spawned = thread::Builder::new()
                .name(format!("{prefix}-{id}"))
                .stack_size(DEFAULT_THREAD_STACK_BYTES)
                .spawn(move || elastic_worker_loop(shared));
            if let Err(error) = spawned {
                let mut state = lock_unpoison(&self.shared.0);
                state.total_workers = state.total_workers.saturating_sub(1);
                if state.total_workers == 0 {
                    state.jobs.pop_back();
                    return Err(TaskError::SpawnFailed(error.to_string()));
                }
            }
        }
        self.shared.1.notify_one();
        Ok(())
    }
}

fn elastic_worker_loop(shared: Arc<(Mutex<ElasticPoolState>, Condvar)>) {
    loop {
        let job = {
            let mut state = lock_unpoison(&shared.0);
            loop {
                if let Some(job) = state.jobs.pop_front() {
                    break Some(job);
                }
                state.idle_workers += 1;
                let (guard, timeout) = shared
                    .1
                    .wait_timeout(state, IO_WORKER_IDLE_TIMEOUT)
                    .unwrap_or_else(PoisonError::into_inner);
                state = guard;
                state.idle_workers = state.idle_workers.saturating_sub(1);
                if state.jobs.is_empty() && timeout.timed_out() && state.total_workers > 1 {
                    state.total_workers = state.total_workers.saturating_sub(1);
                    break None;
                }
            }
        };
        match job {
            Some(job) => {
                let _ = catch_unwind(AssertUnwindSafe(job));
            }
            None => return,
        }
    }
}

fn file_io_pool() -> &'static ElasticPool {
    static POOL: OnceLock<ElasticPool> = OnceLock::new();
    POOL.get_or_init(|| ElasticPool::new("hex-file-io", MAX_FILE_IO_POOL_WORKERS))
}

fn net_io_pool() -> &'static ElasticPool {
    static POOL: OnceLock<ElasticPool> = OnceLock::new();
    POOL.get_or_init(|| ElasticPool::new("hex-net", MAX_NET_IO_POOL_WORKERS))
}

fn submit_on_lane(lane: WorkLane, job: BoxedJob) -> Result<(), TaskError> {
    match lane {
        WorkLane::Cpu => cpu_pool().submit(job),
        WorkLane::FileIo => file_io_pool().submit(job),
        WorkLane::NetIo => net_io_pool().submit(job),
    }
}

/// Submits a fire-and-forget job onto the persistent CPU compute worker pool.
pub fn submit_cpu(job: impl FnOnce() + Send + 'static) -> Result<(), TaskError> {
    cpu_pool().submit(Box::new(job))
}

/// Submits a fire-and-forget job onto the persistent file I/O worker pool.
pub fn submit_io(job: impl FnOnce() + Send + 'static) -> Result<(), TaskError> {
    file_io_pool().submit(Box::new(job))
}

/// Submits a fire-and-forget job onto the persistent network/IPC worker pool.
pub fn submit_net(job: impl FnOnce() + Send + 'static) -> Result<(), TaskError> {
    net_io_pool().submit(Box::new(job))
}

/// Returns the number of warm worker threads in the persistent CPU pool.
pub fn cpu_pool_workers() -> usize {
    cpu_pool().worker_count
}

struct BatchState<T> {
    results: Vec<Option<Result<T, TaskError>>>,
    remaining: usize,
}

/// Runs a batch of CPU-bound closures across the persistent CPU pool and collects ordered results.
pub(crate) fn run_cpu_parallel<T, F>(jobs: Vec<F>) -> Result<Vec<T>, TaskError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let count = jobs.len();
    if count == 0 {
        return Ok(Vec::new());
    }
    if count == 1 {
        let job = jobs.into_iter().next().expect("single job");
        let output = catch_unwind(AssertUnwindSafe(job)).map_err(|_| TaskError::Panicked)?;
        return Ok(vec![output]);
    }
    let mut results = Vec::with_capacity(count);
    results.resize_with(count, || None);
    let shared = Arc::new((
        Mutex::new(BatchState {
            results,
            remaining: count,
        }),
        Condvar::new(),
    ));
    let mut iter = jobs.into_iter();
    let first_job = iter.next().expect("first job");
    let pool = cpu_pool();
    let mut inline_fallback = Vec::new();
    if pool.worker_count == 0 {
        for (index, job) in iter.enumerate() {
            inline_fallback.push((index + 1, job));
        }
    } else {
        for (index, job) in iter.enumerate() {
            let slot = index + 1;
            let batch = shared.clone();
            let _ = pool.submit(Box::new(move || {
                let outcome =
                    catch_unwind(AssertUnwindSafe(job)).map_err(|_| TaskError::Panicked);
                complete_batch_slot(&batch, slot, outcome);
            }));
        }
    }
    let first_outcome =
        catch_unwind(AssertUnwindSafe(first_job)).map_err(|_| TaskError::Panicked);
    complete_batch_slot(&shared, 0, first_outcome);
    for (slot, job) in inline_fallback {
        let outcome = catch_unwind(AssertUnwindSafe(job)).map_err(|_| TaskError::Panicked);
        complete_batch_slot(&shared, slot, outcome);
    }
    let mut state = lock_unpoison(&shared.0);
    while state.remaining > 0 {
        state = shared
            .1
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner);
    }
    let collected = std::mem::take(&mut state.results);
    drop(state);
    collected
        .into_iter()
        .map(|slot| slot.unwrap_or(Err(TaskError::Panicked)))
        .collect()
}

fn complete_batch_slot<T>(
    shared: &Arc<(Mutex<BatchState<T>>, Condvar)>,
    slot: usize,
    outcome: Result<T, TaskError>,
) {
    let mut state = lock_unpoison(&shared.0);
    state.results[slot] = Some(outcome);
    state.remaining = state.remaining.saturating_sub(1);
    let done = state.remaining == 0;
    drop(state);
    if done {
        shared.1.notify_all();
    }
}

struct CompletionState<T> {
    result: Option<Result<T, TaskError>>,
    waker: Option<Waker>,
}

/// Future resolving to a worker pool computation result and waking its polling executor.
pub struct OffloadFuture<T> {
    completion: Arc<Mutex<CompletionState<T>>>,
    cancel: CancelToken,
    running: Arc<AtomicBool>,
    cancel_on_drop: bool,
}

impl<T> OffloadFuture<T> {
    fn from_parts(
        completion: Arc<Mutex<CompletionState<T>>>,
        cancel: CancelToken,
        running: Arc<AtomicBool>,
    ) -> Self {
        Self {
            completion,
            cancel,
            running,
            cancel_on_drop: true,
        }
    }

    pub fn cancel(&self) -> bool {
        self.cancel.cancel()
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn detach_on_drop(mut self) -> Self {
        self.cancel_on_drop = false;
        self
    }
}

impl<T> Future for OffloadFuture<T> {
    type Output = Result<T, TaskError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = lock_unpoison(&self.completion);
        match state.result.take() {
            Some(result) => Poll::Ready(result),
            None => {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

impl<T> Drop for OffloadFuture<T> {
    fn drop(&mut self) {
        if self.cancel_on_drop {
            self.cancel.cancel();
        }
    }
}

fn resolve_completion<T>(
    completion: &Arc<Mutex<CompletionState<T>>>,
    running: &Arc<AtomicBool>,
    outcome: Result<T, TaskError>,
) {
    running.store(false, Ordering::Release);
    let waker = {
        let mut state = lock_unpoison(completion);
        state.result = Some(outcome);
        state.waker.take()
    };
    if let Some(waker) = waker {
        waker.wake();
    }
}

fn spawn_offload<T: Send + 'static>(
    lane: WorkLane,
    work: impl FnOnce(ThreadContext) -> T + Send + 'static,
) -> OffloadFuture<T> {
    let cancel = CancelToken::new();
    let running = Arc::new(AtomicBool::new(true));
    let completion = Arc::new(Mutex::new(CompletionState {
        result: None,
        waker: None,
    }));
    let out = completion.clone();
    let token = cancel.clone();
    let flag = running.clone();
    let job: BoxedJob = Box::new(move || {
        if token.is_cancelled() {
            let err = if token.is_timed_out() {
                TaskError::TimedOut
            } else {
                TaskError::Cancelled
            };
            resolve_completion(&out, &flag, Err(err));
            return;
        }
        let ctx = ThreadContext::new(token.clone(), None);
        let outcome = match catch_unwind(AssertUnwindSafe(|| work(ctx))) {
            Ok(value) => {
                if token.is_timed_out() {
                    Err(TaskError::TimedOut)
                } else if token.is_cancelled() {
                    Err(TaskError::Cancelled)
                } else {
                    Ok(value)
                }
            }
            Err(_) => Err(TaskError::Panicked),
        };
        resolve_completion(&out, &flag, outcome);
    });
    let submitted = submit_on_lane(lane, job);
    if let Err(err) = submitted {
        resolve_completion(&completion, &running, Err(err));
    }
    OffloadFuture::from_parts(completion, cancel, running)
}

/// Offloads CPU-bound work onto the persistent CPU pool and resolves as a Future.
pub fn offload<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> OffloadFuture<T> {
    spawn_offload(WorkLane::Cpu, move |_| work())
}

/// Offloads cancellable CPU-bound work with a ThreadContext onto the persistent CPU pool.
pub fn offload_ctx<T: Send + 'static>(
    work: impl FnOnce(ThreadContext) -> T + Send + 'static,
) -> OffloadFuture<T> {
    spawn_offload(WorkLane::Cpu, work)
}

/// Offloads blocking file I/O work onto the persistent file I/O pool and resolves as a Future.
pub fn offload_io<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> OffloadFuture<T> {
    spawn_offload(WorkLane::FileIo, move |_| work())
}

/// Offloads cancellable file I/O work with a ThreadContext onto the persistent file I/O pool.
pub fn offload_io_ctx<T: Send + 'static>(
    work: impl FnOnce(ThreadContext) -> T + Send + 'static,
) -> OffloadFuture<T> {
    spawn_offload(WorkLane::FileIo, work)
}

/// Offloads blocking network/IPC work onto the persistent network pool and resolves as a Future.
pub fn offload_net<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> OffloadFuture<T> {
    spawn_offload(WorkLane::NetIo, move |_| work())
}

/// Offloads cancellable network/IPC work with a ThreadContext onto the persistent network pool.
pub fn offload_net_ctx<T: Send + 'static>(
    work: impl FnOnce(ThreadContext) -> T + Send + 'static,
) -> OffloadFuture<T> {
    spawn_offload(WorkLane::NetIo, work)
}

struct TaskOptions {
    name: Option<String>,
    key: Option<String>,
    debounce: Option<Duration>,
    timeout: Option<Duration>,
    scope: Option<TaskScope>,
    progress: Option<ProgressCallback>,
}

impl Default for TaskOptions {
    fn default() -> Self {
        Self {
            name: None,
            key: None,
            debounce: None,
            timeout: None,
            scope: None,
            progress: None,
        }
    }
}

type StageWork<T> = Box<dyn FnOnce(ThreadContext) -> Result<T, TaskError> + Send + 'static>;

/// Fluent builder for pooled CPU and I/O tasks with debounce, timeout, latest-wins keys, and UI handoff.
pub struct TaskBuilder<T: Send + 'static> {
    lane: WorkLane,
    work: StageWork<T>,
    options: TaskOptions,
}

/// Starts a CPU-pool task builder.
pub fn work<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> TaskBuilder<T> {
    work_ctx(move |_| f())
}

/// Starts a CPU-pool task builder receiving a cooperative ThreadContext.
pub fn work_ctx<T: Send + 'static>(
    f: impl FnOnce(ThreadContext) -> T + Send + 'static,
) -> TaskBuilder<T> {
    TaskBuilder {
        lane: WorkLane::Cpu,
        work: Box::new(move |ctx| Ok(f(ctx))),
        options: TaskOptions::default(),
    }
}

/// Starts a blocking file I/O-pool task builder.
pub fn io<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> TaskBuilder<T> {
    io_ctx(move |_| f())
}

/// Starts a blocking file I/O-pool task builder receiving a cooperative ThreadContext.
pub fn io_ctx<T: Send + 'static>(
    f: impl FnOnce(ThreadContext) -> T + Send + 'static,
) -> TaskBuilder<T> {
    TaskBuilder {
        lane: WorkLane::FileIo,
        work: Box::new(move |ctx| Ok(f(ctx))),
        options: TaskOptions::default(),
    }
}

/// Starts a blocking network/IPC-pool task builder.
pub fn net<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> TaskBuilder<T> {
    net_ctx(move |_| f())
}

/// Starts a blocking network/IPC-pool task builder receiving a cooperative ThreadContext.
pub fn net_ctx<T: Send + 'static>(
    f: impl FnOnce(ThreadContext) -> T + Send + 'static,
) -> TaskBuilder<T> {
    TaskBuilder {
        lane: WorkLane::NetIo,
        work: Box::new(move |ctx| Ok(f(ctx))),
        options: TaskOptions::default(),
    }
}

impl<T: Send + 'static> TaskBuilder<T> {
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.options.name = Some(name.into());
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.options.key = Some(key.into());
        self
    }

    pub fn debounce(mut self, duration: Duration) -> Self {
        self.options.debounce = Some(duration);
        self
    }

    pub fn timeout(mut self, duration: Duration) -> Self {
        self.options.timeout = Some(duration);
        self
    }

    pub fn scoped_to(mut self, scope: &impl AsTaskScope) -> Self {
        self.options.scope = Some(scope.as_task_scope());
        self
    }

    pub fn on_progress(mut self, callback: impl Fn(f32) + Send + Sync + 'static) -> Self {
        self.options.progress = Some(Arc::new(callback));
        self
    }

    /// Chains a follow-up stage on the CPU worker pool.
    pub fn then_work<U: Send + 'static>(
        self,
        next: impl FnOnce(T) -> U + Send + 'static,
    ) -> TaskBuilder<U> {
        let prev_lane = self.lane;
        let prev_work = self.work;
        TaskBuilder {
            lane: prev_lane,
            work: Box::new(move |ctx| {
                let value = prev_work(ctx.clone())?;
                if ctx.is_cancelled() {
                    return Err(cancel_reason(&ctx.cancel));
                }
                if prev_lane == WorkLane::Cpu {
                    Ok(next(value))
                } else {
                    run_single_on_lane(WorkLane::Cpu, move || next(value))
                }
            }),
            options: self.options,
        }
    }

    /// Chains a follow-up stage on the blocking file I/O pool.
    pub fn then_io<U: Send + 'static>(
        self,
        next: impl FnOnce(T) -> U + Send + 'static,
    ) -> TaskBuilder<U> {
        let prev_lane = self.lane;
        let prev_work = self.work;
        TaskBuilder {
            lane: prev_lane,
            work: Box::new(move |ctx| {
                let value = prev_work(ctx.clone())?;
                if ctx.is_cancelled() {
                    return Err(cancel_reason(&ctx.cancel));
                }
                if prev_lane == WorkLane::FileIo {
                    Ok(next(value))
                } else {
                    run_single_on_lane(WorkLane::FileIo, move || next(value))
                }
            }),
            options: self.options,
        }
    }

    /// Chains a follow-up stage on the blocking network/IPC pool.
    pub fn then_net<U: Send + 'static>(
        self,
        next: impl FnOnce(T) -> U + Send + 'static,
    ) -> TaskBuilder<U> {
        let prev_lane = self.lane;
        let prev_work = self.work;
        TaskBuilder {
            lane: prev_lane,
            work: Box::new(move |ctx| {
                let value = prev_work(ctx.clone())?;
                if ctx.is_cancelled() {
                    return Err(cancel_reason(&ctx.cancel));
                }
                if prev_lane == WorkLane::NetIo {
                    Ok(next(value))
                } else {
                    run_single_on_lane(WorkLane::NetIo, move || next(value))
                }
            }),
            options: self.options,
        }
    }

    /// Submits the task onto its worker pool and returns a Future for its result.
    pub fn into_future(self) -> (OffloadFuture<T>, TaskHandle) {
        let (future, handle, _guard, scope) = self.start_internal();
        if let Some(scope) = scope {
            let returned = TaskHandle::new(
                handle.cancel_token(),
                handle.running.clone(),
                None,
            );
            scope.attach(handle);
            return (future, returned);
        }
        (future, handle)
    }

    /// Runs the task on its pool without a UI continuation; auto-attaches if scoped.
    pub fn run(self) -> TaskHandle {
        let (future, handle, _guard, scope) = self.start_internal();
        let _detached_future = future.detach_on_drop();
        finish_handle(handle, scope)
    }

    /// Runs the task on its pool and invokes on_done on the worker thread with the outcome.
    pub fn run_then(
        self,
        on_done: impl FnOnce(Result<T, TaskError>) + Send + 'static,
    ) -> TaskHandle {
        let scope = self.options.scope.clone();
        let mapped = TaskBuilder {
            lane: self.lane,
            work: Box::new(move |ctx| {
                let result = (self.work)(ctx);
                on_done(result);
                Ok(())
            }),
            options: self.options,
        };
        let (future, handle, _guard, _) = mapped.start_internal();
        let _detached_future = future.detach_on_drop();
        finish_handle(handle, scope)
    }

    /// Runs the task off-thread and applies on_ui on context if target is alive and key is current.
    pub fn then_ui<W, F>(self, context: &MainContext, target: &W, on_ui: F) -> TaskHandle
    where
        W: RcHandle + 'static,
        F: FnOnce(W, T) + 'static,
    {
        let (future, handle, key_guard, scope) = self.start_internal();
        let weak = target.downgrade();
        let future = future.detach_on_drop();
        context.spawn_local(async move {
            let outcome = future.await;
            if key_guard.as_ref().is_some_and(|g| !g.is_current()) {
                return;
            }
            if let Ok(value) = outcome
                && let Some(widget) = weak.upgrade()
            {
                on_ui(widget, value);
            }
        });
        finish_handle(handle, scope)
    }

    /// Runs the task off-thread and binds its result directly to a widget setter method on context.
    pub fn bind_to<W>(
        self,
        context: &MainContext,
        target: &W,
        setter: fn(&W, T),
    ) -> TaskHandle
    where
        W: RcHandle + 'static,
    {
        self.then_ui(context, target, move |widget, value| setter(&widget, value))
    }

    /// Runs the task off-thread and routes Ok to on_ui and TaskError to on_err on context.
    pub fn then_ui_or_err<W, E, F, G>(
        self,
        context: &MainContext,
        target: &W,
        on_ui: F,
        err_target: &E,
        on_err: G,
    ) -> TaskHandle
    where
        W: RcHandle + 'static,
        E: RcHandle + 'static,
        F: FnOnce(W, T) + 'static,
        G: FnOnce(E, TaskError) + 'static,
    {
        let (future, handle, key_guard, scope) = self.start_internal();
        let weak = target.downgrade();
        let weak_err = err_target.downgrade();
        let future = future.detach_on_drop();
        context.spawn_local(async move {
            let outcome = future.await;
            if key_guard.as_ref().is_some_and(|g| !g.is_current()) {
                return;
            }
            match outcome {
                Ok(value) => {
                    if let Some(widget) = weak.upgrade() {
                        on_ui(widget, value);
                    }
                }
                Err(TaskError::Cancelled) => {}
                Err(error) => {
                    if let Some(err_widget) = weak_err.upgrade() {
                        on_err(err_widget, error);
                    }
                }
            }
        });
        finish_handle(handle, scope)
    }

    fn start_internal(
        self,
    ) -> (
        OffloadFuture<T>,
        TaskHandle,
        Option<KeyGuard>,
        Option<TaskScope>,
    ) {
        let cancel = CancelToken::new();
        let running = Arc::new(AtomicBool::new(true));
        let completion = Arc::new(Mutex::new(CompletionState {
            result: None,
            waker: None,
        }));
        let key_guard = match (&self.options.key, &self.options.scope) {
            (Some(key), Some(scope)) => match scope.register_key(key, cancel.clone()) {
                Some(generation) => Some(KeyGuard {
                    scope: Some(scope.downgrade()),
                    key: key.clone(),
                    generation,
                }),
                None => {
                    cancel.cancel();
                    resolve_completion(&completion, &running, Err(TaskError::Cancelled));
                    return (
                        OffloadFuture::from_parts(completion, cancel, running),
                        TaskHandle::cancelled(),
                        None,
                        self.options.scope,
                    );
                }
            },
            (Some(key), None) => {
                let generation = register_global_key(key, cancel.clone());
                Some(KeyGuard {
                    scope: None,
                    key: key.clone(),
                    generation,
                })
            }
            (None, _) => None,
        };
        let handle = TaskHandle::new(cancel.clone(), running.clone(), None);
        let out = completion.clone();
        let token = cancel.clone();
        let flag = running.clone();
        let guard_clone = key_guard.clone();
        let debounce = self.options.debounce;
        let timeout = self.options.timeout;
        let progress = self.options.progress;
        let work = self.work;
        let lane = self.lane;
        let execute: BoxedJob = Box::new(move || {
            if token.is_cancelled() || guard_clone.as_ref().is_some_and(|g| !g.is_current()) {
                resolve_completion(&out, &flag, Err(cancel_reason(&token)));
                return;
            }
            let done_signal = timeout.map(|limit| start_timeout_watcher(token.clone(), limit));
            let ctx = ThreadContext::new(token.clone(), progress);
            let outcome = match catch_unwind(AssertUnwindSafe(|| work(ctx))) {
                Ok(Ok(value)) => {
                    if token.is_timed_out() {
                        Err(TaskError::TimedOut)
                    } else if token.is_cancelled()
                        || guard_clone.as_ref().is_some_and(|g| !g.is_current())
                    {
                        Err(TaskError::Cancelled)
                    } else {
                        Ok(value)
                    }
                }
                Ok(Err(err)) => Err(err),
                Err(_) => Err(TaskError::Panicked),
            };
            if let Some(signal) = done_signal {
                signal.cancel();
            }
            resolve_completion(&out, &flag, outcome);
        });
        let submitted = if let Some(delay) = debounce {
            let wait_token = cancel.clone();
            let wait_out = completion.clone();
            let wait_flag = running.clone();
            file_io_pool().submit(Box::new(move || {
                if !wait_token.wait_timeout(delay) {
                    resolve_completion(&wait_out, &wait_flag, Err(cancel_reason(&wait_token)));
                    return;
                }
                let next = match lane {
                    WorkLane::FileIo => {
                        execute();
                        Ok(())
                    }
                    other => submit_on_lane(other, execute),
                };
                if let Err(err) = next {
                    resolve_completion(&wait_out, &wait_flag, Err(err));
                }
            }))
        } else {
            submit_on_lane(lane, execute)
        };
        if let Err(err) = submitted {
            resolve_completion(&completion, &running, Err(err));
        }
        (
            OffloadFuture::from_parts(completion, cancel, running),
            handle,
            key_guard,
            self.options.scope,
        )
    }
}

fn finish_handle(handle: TaskHandle, scope: Option<TaskScope>) -> TaskHandle {
    if let Some(scope) = scope {
        let observer = TaskHandle::new(handle.cancel_token(), handle.running.clone(), None);
        observer.detached.store(true, Ordering::Release);
        scope.attach(handle);
        observer
    } else {
        handle
    }
}

fn start_timeout_watcher(target: CancelToken, duration: Duration) -> CancelToken {
    let done = CancelToken::new();
    let signal = done.clone();
    let _ = net_io_pool().submit(Box::new(move || {
        if signal.wait_timeout(duration) {
            target.cancel_timeout();
        }
    }));
    done
}

fn run_single_on_lane<U: Send + 'static>(
    lane: WorkLane,
    work: impl FnOnce() -> U + Send + 'static,
) -> Result<U, TaskError> {
    let done = Arc::new((Mutex::new(None::<Result<U, TaskError>>), Condvar::new()));
    let slot = done.clone();
    let job: BoxedJob = Box::new(move || {
        let outcome = catch_unwind(AssertUnwindSafe(work)).map_err(|_| TaskError::Panicked);
        *lock_unpoison(&slot.0) = Some(outcome);
        slot.1.notify_all();
    });
    submit_on_lane(lane, job)?;
    let mut guard = lock_unpoison(&done.0);
    while guard.is_none() {
        guard = done
            .1
            .wait(guard)
            .unwrap_or_else(PoisonError::into_inner);
    }
    guard.take().unwrap_or(Err(TaskError::Panicked))
}

fn cancel_reason(token: &CancelToken) -> TaskError {
    if token.is_timed_out() {
        TaskError::TimedOut
    } else {
        TaskError::Cancelled
    }
}

/// Builder for parallel CPU fan-out across a collection with progress and UI delivery.
pub struct ParallelBuilder<I, T, F>
where
    I: Send + 'static,
    T: Send + 'static,
    F: Fn(I) -> T + Send + Sync + 'static,
{
    items: Vec<I>,
    mapper: Arc<F>,
    options: TaskOptions,
}

/// Starts a parallel fan-out task mapping every item across the persistent CPU worker pool.
pub fn parallel_map<I, T, F>(
    items: impl IntoIterator<Item = I>,
    mapper: F,
) -> ParallelBuilder<I, T, F>
where
    I: Send + 'static,
    T: Send + 'static,
    F: Fn(I) -> T + Send + Sync + 'static,
{
    ParallelBuilder {
        items: items.into_iter().collect(),
        mapper: Arc::new(mapper),
        options: TaskOptions::default(),
    }
}

impl<I, T, F> ParallelBuilder<I, T, F>
where
    I: Send + 'static,
    T: Send + 'static,
    F: Fn(I) -> T + Send + Sync + 'static,
{
    pub fn scoped_to(mut self, scope: &impl AsTaskScope) -> Self {
        self.options.scope = Some(scope.as_task_scope());
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.options.key = Some(key.into());
        self
    }

    pub fn timeout(mut self, duration: Duration) -> Self {
        self.options.timeout = Some(duration);
        self
    }

    pub fn on_progress(mut self, callback: impl Fn(f32) + Send + Sync + 'static) -> Self {
        self.options.progress = Some(Arc::new(callback));
        self
    }

    /// Converts this parallel fan-out into a TaskBuilder<Vec<T>> for UI handoff or error routing.
    pub fn into_task(self) -> TaskBuilder<Vec<T>> {
        let items = self.items;
        let mapper = self.mapper;
        TaskBuilder {
            lane: WorkLane::Cpu,
            work: Box::new(move |ctx| {
                let total = items.len();
                if total == 0 {
                    ctx.report_progress(MAX_PROGRESS);
                    return Ok(Vec::new());
                }
                let completed = Arc::new(AtomicUsize::new(0));
                let jobs: Vec<_> = items
                    .into_iter()
                    .map(|item| {
                        let mapper = mapper.clone();
                        let ctx = ctx.clone();
                        let completed = completed.clone();
                        move || {
                            if ctx.is_cancelled() {
                                return Err(cancel_reason(&ctx.cancel));
                            }
                            let value = mapper(item);
                            let done = completed.fetch_add(1, Ordering::AcqRel) + 1;
                            ctx.report_progress(done as f32 / total as f32);
                            Ok(value)
                        }
                    })
                    .collect();
                let batch = run_cpu_parallel(jobs)?;
                batch.into_iter().collect()
            }),
            options: self.options,
        }
    }

    pub fn then_ui<W, G>(self, context: &MainContext, target: &W, on_ui: G) -> TaskHandle
    where
        W: RcHandle + 'static,
        G: FnOnce(W, Vec<T>) + 'static,
    {
        self.into_task().then_ui(context, target, on_ui)
    }

    pub fn run_then(
        self,
        on_done: impl FnOnce(Result<Vec<T>, TaskError>) + Send + 'static,
    ) -> TaskHandle {
        self.into_task().run_then(on_done)
    }
}

/// Tuple-appending helper for zero-boilerplate .share(&x) and .give(y) captures on ThreadBuilder.
pub trait CapturePush<T> {
    type Output;

    fn push(self, value: T) -> Self::Output;
}

impl<T> CapturePush<T> for () {
    type Output = (T,);

    fn push(self, value: T) -> Self::Output {
        (value,)
    }
}

impl<A, T> CapturePush<T> for (A,) {
    type Output = (A, T);

    fn push(self, value: T) -> Self::Output {
        (self.0, value)
    }
}

impl<A, B, T> CapturePush<T> for (A, B) {
    type Output = (A, B, T);

    fn push(self, value: T) -> Self::Output {
        (self.0, self.1, value)
    }
}

impl<A, B, C, T> CapturePush<T> for (A, B, C) {
    type Output = (A, B, C, T);

    fn push(self, value: T) -> Self::Output {
        (self.0, self.1, self.2, value)
    }
}

/// Builder for dedicated named OS threads (audio, custom GPU loops, hardware monitors).
pub struct ThreadBuilder<C = ()> {
    name: String,
    priority: ThreadPriority,
    stack_size: usize,
    scope: Option<TaskScope>,
    on_error: Option<ErrorCallback>,
    captures: C,
}

/// Starts configuring a dedicated named OS thread.
pub fn thread(name: impl Into<String>) -> ThreadBuilder<()> {
    ThreadBuilder {
        name: name.into(),
        priority: ThreadPriority::Normal,
        stack_size: DEFAULT_THREAD_STACK_BYTES,
        scope: None,
        on_error: None,
        captures: (),
    }
}

impl<C: Send + 'static> ThreadBuilder<C> {
    pub fn priority(mut self, priority: ThreadPriority) -> Self {
        self.priority = priority;
        self
    }

    pub fn realtime(self) -> Self {
        self.priority(ThreadPriority::Realtime)
    }

    pub fn high_priority(self) -> Self {
        self.priority(ThreadPriority::High)
    }

    pub fn low_priority(self) -> Self {
        self.priority(ThreadPriority::Low)
    }

    pub fn stack_size(mut self, bytes: usize) -> Self {
        self.stack_size = bytes;
        self
    }

    pub fn scoped_to(mut self, scope: &impl AsTaskScope) -> Self {
        self.scope = Some(scope.as_task_scope());
        self
    }

    pub fn on_error(mut self, callback: impl Fn(TaskError) + Send + Sync + 'static) -> Self {
        self.on_error = Some(Arc::new(callback));
        self
    }

    /// Clones a shared Arc-like value into the thread without manual pre-cloning boilerplate.
    pub fn share<T: Clone + Send + 'static>(self, value: &T) -> ThreadBuilder<C::Output>
    where
        C: CapturePush<T>,
    {
        ThreadBuilder {
            name: self.name,
            priority: self.priority,
            stack_size: self.stack_size,
            scope: self.scope,
            on_error: self.on_error,
            captures: self.captures.push(value.clone()),
        }
    }

    /// Moves an owned Send value into the thread.
    pub fn give<T: Send + 'static>(self, value: T) -> ThreadBuilder<C::Output>
    where
        C: CapturePush<T>,
    {
        ThreadBuilder {
            name: self.name,
            priority: self.priority,
            stack_size: self.stack_size,
            scope: self.scope,
            on_error: self.on_error,
            captures: self.captures.push(value),
        }
    }

    fn try_spawn_inner(
        self,
        invoke: impl FnOnce(ThreadContext, C) + Send + 'static,
    ) -> Result<TaskHandle, TaskError> {
        let cancel = CancelToken::new();
        let running = Arc::new(AtomicBool::new(true));
        let panicked = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let flag = running.clone();
        let panic_flag = panicked.clone();
        let captures = self.captures;
        let panic_error = self.on_error.clone();
        let spawn_error = self.on_error;
        let _priority = self.priority;
        let spawned = thread::Builder::new()
            .name(self.name)
            .stack_size(self.stack_size)
            .spawn(move || {
                let ctx = ThreadContext::new(token, None);
                let result = catch_unwind(AssertUnwindSafe(move || invoke(ctx, captures)));
                if result.is_err() {
                    panic_flag.store(true, Ordering::Release);
                }
                flag.store(false, Ordering::Release);
                if result.is_err()
                    && let Some(callback) = panic_error
                {
                    callback(TaskError::Panicked);
                }
            });
        match spawned {
            Ok(join) => {
                let handle = TaskHandle::with_panic_flag(cancel, running, panicked, Some(join));
                Ok(finish_handle(handle, self.scope))
            }
            Err(error) => {
                running.store(false, Ordering::Release);
                let err = TaskError::SpawnFailed(error.to_string());
                if let Some(callback) = spawn_error {
                    callback(err.clone());
                }
                Err(err)
            }
        }
    }

    fn spawn_inner(self, invoke: impl FnOnce(ThreadContext, C) + Send + 'static) -> TaskHandle {
        self.try_spawn_inner(invoke)
            .unwrap_or_else(|_| TaskHandle::cancelled())
    }
}

impl ThreadBuilder<()> {
    /// Spawns the dedicated OS thread with panic isolation and automatic scope attachment.
    pub fn run(self, body: impl FnOnce(ThreadContext) + Send + 'static) -> TaskHandle {
        self.spawn_inner(move |ctx, ()| body(ctx))
    }

    /// Fallibly spawns the dedicated OS thread, returning SpawnFailed if the OS rejects creation.
    pub fn try_run(
        self,
        body: impl FnOnce(ThreadContext) + Send + 'static,
    ) -> Result<TaskHandle, TaskError> {
        self.try_spawn_inner(move |ctx, ()| body(ctx))
    }
}

impl<A: Send + 'static> ThreadBuilder<(A,)> {
    /// Spawns the dedicated OS thread unpacking one captured value into the closure.
    pub fn run(self, body: impl FnOnce(ThreadContext, A) + Send + 'static) -> TaskHandle {
        self.spawn_inner(move |ctx, (a,)| body(ctx, a))
    }
}

impl<A: Send + 'static, B: Send + 'static> ThreadBuilder<(A, B)> {
    /// Spawns the dedicated OS thread unpacking two captured values into the closure.
    pub fn run(self, body: impl FnOnce(ThreadContext, A, B) + Send + 'static) -> TaskHandle {
        self.spawn_inner(move |ctx, (a, b)| body(ctx, a, b))
    }
}

impl<A: Send + 'static, B: Send + 'static, C: Send + 'static> ThreadBuilder<(A, B, C)> {
    /// Spawns the dedicated OS thread unpacking three captured values into the closure.
    pub fn run(self, body: impl FnOnce(ThreadContext, A, B, C) + Send + 'static) -> TaskHandle {
        self.spawn_inner(move |ctx, (a, b, c)| body(ctx, a, b, c))
    }
}

impl<A: Send + 'static, B: Send + 'static, C: Send + 'static, D: Send + 'static>
    ThreadBuilder<(A, B, C, D)>
{
    /// Spawns the dedicated OS thread unpacking four captured values into the closure.
    pub fn run(self, body: impl FnOnce(ThreadContext, A, B, C, D) + Send + 'static) -> TaskHandle {
        self.spawn_inner(move |ctx, (a, b, c, d)| body(ctx, a, b, c, d))
    }
}

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Default macro grammar for dedicated named OS threads (audio, custom GPU, monitors).
#[macro_export]
macro_rules! thread {
    (@munch $b:ident , $($rest:tt)*) => {
        $crate::thread!(@munch $b $($rest)*)
    };
    (@munch $b:ident realtime $($rest:tt)*) => {{
        $b = $b.realtime();
        $crate::thread!(@munch $b $($rest)*)
    }};
    (@munch $b:ident high $($rest:tt)*) => {{
        $b = $b.high_priority();
        $crate::thread!(@munch $b $($rest)*)
    }};
    (@munch $b:ident low $($rest:tt)*) => {{
        $b = $b.low_priority();
        $crate::thread!(@munch $b $($rest)*)
    }};
    (@munch $b:ident priority: $prio:expr , $($rest:tt)*) => {{
        $b = $b.priority($prio);
        $crate::thread!(@munch $b $($rest)*)
    }};
    (@munch $b:ident priority: $prio:expr => $($rest:tt)*) => {{
        $b = $b.priority($prio);
        $crate::thread!(@munch $b => $($rest)*)
    }};
    (@munch $b:ident stack: $bytes:expr , $($rest:tt)*) => {{
        $b = $b.stack_size($bytes);
        $crate::thread!(@munch $b $($rest)*)
    }};
    (@munch $b:ident stack: $bytes:expr => $($rest:tt)*) => {{
        $b = $b.stack_size($bytes);
        $crate::thread!(@munch $b => $($rest)*)
    }};
    (@munch $b:ident scope: $scope:expr , $($rest:tt)*) => {{
        $b = $b.scoped_to($scope);
        $crate::thread!(@munch $b $($rest)*)
    }};
    (@munch $b:ident scope: $scope:expr => $($rest:tt)*) => {{
        $b = $b.scoped_to($scope);
        $crate::thread!(@munch $b => $($rest)*)
    }};
    (@munch $b:ident use $name:ident $($rest:tt)*) => {{
        let $name = $name.clone();
        $crate::thread!(@munch $b $($rest)*)
    }};
    (@munch $b:ident move $name:ident = $expr:expr , $($rest:tt)*) => {{
        let $name = $expr;
        $crate::thread!(@munch $b $($rest)*)
    }};
    (@munch $b:ident move $name:ident = $expr:expr => $($rest:tt)*) => {{
        let $name = $expr;
        $crate::thread!(@munch $b => $($rest)*)
    }};
    (@munch $b:ident => |$ctx:ident| $body:block) => {{
        $b.run(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        })
    }};
    (@munch $b:ident => $body:block) => {{
        $b.run(move |_ctx| $body)
    }};
    (@munch $b:ident $name:ident $($rest:tt)*) => {{
        let $name = $name.clone();
        $crate::thread!(@munch $b $($rest)*)
    }};

    ($name:expr, $($rest:tt)*) => {{
        let mut __hextk_thread = $crate::concurrency::thread($name);
        $crate::thread!(@munch __hextk_thread $($rest)*)
    }};

    ($name:expr => $($rest:tt)*) => {{
        let mut __hextk_thread = $crate::concurrency::thread($name);
        $crate::thread!(@munch __hextk_thread => $($rest)*)
    }};
}

/// Default macro grammar for blocking I/O pool tasks with optional CPU hop and UI delivery.
#[macro_export]
macro_rules! io {
    (@cap) => {};
    (@cap , $($rest:tt)*) => { $crate::io!(@cap $($rest)*); };
    (@cap named: $name:expr $(, $($rest:tt)*)?) => { $crate::io!(@cap $($($rest)*)?); };
    (@cap scope: $scope:expr $(, $($rest:tt)*)?) => { $crate::io!(@cap $($($rest)*)?); };
    (@cap key: $key:expr $(, $($rest:tt)*)?) => { $crate::io!(@cap $($($rest)*)?); };
    (@cap debounce: $dur:expr $(, $($rest:tt)*)?) => { $crate::io!(@cap $($($rest)*)?); };
    (@cap timeout: $dur:expr $(, $($rest:tt)*)?) => { $crate::io!(@cap $($($rest)*)?); };
    (@cap use $name:ident $(, $($rest:tt)*)?) => {
        let $name = $name.clone();
        $crate::io!(@cap $($($rest)*)?);
    };
    (@cap move $name:ident = $expr:expr $(, $($rest:tt)*)?) => {
        let $name = $expr;
        $crate::io!(@cap $($($rest)*)?);
    };
    (@cap $name:ident $(, $($rest:tt)*)?) => {
        let $name = $name.clone();
        $crate::io!(@cap $($($rest)*)?);
    };

    (@opts $b:ident,) => {};
    (@opts $b:ident, named: $name:expr $(, $($rest:tt)*)?) => {
        $b = $b.named($name);
        $crate::io!(@opts $b, $($($rest)*)?);
    };
    (@opts $b:ident, scope: $scope:expr $(, $($rest:tt)*)?) => {
        $b = $b.scoped_to($scope);
        $crate::io!(@opts $b, $($($rest)*)?);
    };
    (@opts $b:ident, key: $key:expr $(, $($rest:tt)*)?) => {
        $b = $b.key($key);
        $crate::io!(@opts $b, $($($rest)*)?);
    };
    (@opts $b:ident, debounce: $dur:expr $(, $($rest:tt)*)?) => {
        $b = $b.debounce($dur);
        $crate::io!(@opts $b, $($($rest)*)?);
    };
    (@opts $b:ident, timeout: $dur:expr $(, $($rest:tt)*)?) => {
        $b = $b.timeout($dur);
        $crate::io!(@opts $b, $($($rest)*)?);
    };
    (@opts $b:ident, use $name:ident $(, $($rest:tt)*)?) => {
        $crate::io!(@opts $b, $($($rest)*)?);
    };
    (@opts $b:ident, move $name:ident = $expr:expr $(, $($rest:tt)*)?) => {
        $crate::io!(@opts $b, $($($rest)*)?);
    };
    (@opts $b:ident, $name:ident $(, $($rest:tt)*)?) => {
        $crate::io!(@opts $b, $($($rest)*)?);
    };

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block work => |$wval:pat_param| $wbody:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block err($ectx:expr, &$etarget:ident) => |$eval:pat_param| $ebody:block) => {{
        let __hextk_target = &$target;
        let __hextk_err_target = &$etarget;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::io_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        let __b = __b.then_work(move |$wval| $wbody);
        let _ = $ectx;
        __b.then_ui_or_err($mctx, __hextk_target, move |$target, $uval| $ubody, __hextk_err_target, move |$etarget, $eval| $ebody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block work => |$wval:pat_param| $wbody:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        let __hextk_target = &$target;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::io_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        __b.then_work(move |$wval| $wbody)
            .then_ui($mctx, __hextk_target, move |$target, $uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => $body:block work => |$wval:pat_param| $wbody:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        $crate::io!(@parse ($($opts)*) => |__hextk_ctx| $body work => |$wval| $wbody ui($mctx, &$target) => |$uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block err($ectx:expr, &$etarget:ident) => |$eval:pat_param| $ebody:block) => {{
        let __hextk_target = &$target;
        let __hextk_err_target = &$etarget;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::io_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        let _ = $ectx;
        __b.then_ui_or_err($mctx, __hextk_target, move |$target, $uval| $ubody, __hextk_err_target, move |$etarget, $eval| $ebody)
    }};

    (@parse ($($opts:tt)*) => $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block err($ectx:expr, &$etarget:ident) => |$eval:pat_param| $ebody:block) => {{
        $crate::io!(@parse ($($opts)*) => |__hextk_ctx| $body ui($mctx, &$target) => |$uval| $ubody err($ectx, &$etarget) => |$eval| $ebody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        let __hextk_target = &$target;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::io_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        __b.then_ui($mctx, __hextk_target, move |$target, $uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        $crate::io!(@parse ($($opts)*) => |__hextk_ctx| $body ui($mctx, &$target) => |$uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block) => {{
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::io_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        __b.run()
    }};

    (@parse ($($opts:tt)*) => $body:block) => {{
        $crate::io!(@parse ($($opts)*) => |__hextk_ctx| $body)
    }};

    (@parse ($($opts:tt)*) $head:tt $($rest:tt)*) => {{
        $crate::io!(@parse ($($opts)* $head) $($rest)*)
    }};

    ($($opts:tt)*) => {{
        $crate::io!(@parse () $($opts)*)
    }};
}

/// Default macro grammar for CPU worker pool tasks with optional UI delivery and error handling.
#[macro_export]
macro_rules! work {
    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block err($ectx:expr, &$etarget:ident) => |$eval:pat_param| $ebody:block) => {{
        let __hextk_target = &$target;
        let __hextk_err_target = &$etarget;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::work_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        let _ = $ectx;
        __b.then_ui_or_err($mctx, __hextk_target, move |$target, $uval| $ubody, __hextk_err_target, move |$etarget, $eval| $ebody)
    }};

    (@parse ($($opts:tt)*) => $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block err($ectx:expr, &$etarget:ident) => |$eval:pat_param| $ebody:block) => {{
        $crate::work!(@parse ($($opts)*) => |__hextk_ctx| $body ui($mctx, &$target) => |$uval| $ubody err($ectx, &$etarget) => |$eval| $ebody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        let __hextk_target = &$target;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::work_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        __b.then_ui($mctx, __hextk_target, move |$target, $uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        $crate::work!(@parse ($($opts)*) => |__hextk_ctx| $body ui($mctx, &$target) => |$uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block) => {{
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::work_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        __b.run()
    }};

    (@parse ($($opts:tt)*) => $body:block) => {{
        $crate::work!(@parse ($($opts)*) => |__hextk_ctx| $body)
    }};

    (@parse ($($opts:tt)*) $head:tt $($rest:tt)*) => {{
        $crate::work!(@parse ($($opts)* $head) $($rest)*)
    }};

    ($($opts:tt)*) => {{
        $crate::work!(@parse () $($opts)*)
    }};
}

/// Default macro grammar for network/IPC worker pool tasks with optional CPU hop and UI delivery.
#[macro_export]
macro_rules! net {
    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block work => |$wval:pat_param| $wbody:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block err($ectx:expr, &$etarget:ident) => |$eval:pat_param| $ebody:block) => {{
        let __hextk_target = &$target;
        let __hextk_err_target = &$etarget;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::net_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        let __b = __b.then_work(move |$wval| $wbody);
        let _ = $ectx;
        __b.then_ui_or_err($mctx, __hextk_target, move |$target, $uval| $ubody, __hextk_err_target, move |$etarget, $eval| $ebody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block work => |$wval:pat_param| $wbody:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        let __hextk_target = &$target;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::net_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        __b.then_work(move |$wval| $wbody)
            .then_ui($mctx, __hextk_target, move |$target, $uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => $body:block work => |$wval:pat_param| $wbody:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        $crate::net!(@parse ($($opts)*) => |__hextk_ctx| $body work => |$wval| $wbody ui($mctx, &$target) => |$uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block err($ectx:expr, &$etarget:ident) => |$eval:pat_param| $ebody:block) => {{
        let __hextk_target = &$target;
        let __hextk_err_target = &$etarget;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::net_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        let _ = $ectx;
        __b.then_ui_or_err($mctx, __hextk_target, move |$target, $uval| $ubody, __hextk_err_target, move |$etarget, $eval| $ebody)
    }};

    (@parse ($($opts:tt)*) => $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block err($ectx:expr, &$etarget:ident) => |$eval:pat_param| $ebody:block) => {{
        $crate::net!(@parse ($($opts)*) => |__hextk_ctx| $body ui($mctx, &$target) => |$uval| $ubody err($ectx, &$etarget) => |$eval| $ebody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        let __hextk_target = &$target;
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::net_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        __b.then_ui($mctx, __hextk_target, move |$target, $uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => $body:block ui($mctx:expr, &$target:ident) => |$uval:pat_param| $ubody:block) => {{
        $crate::net!(@parse ($($opts)*) => |__hextk_ctx| $body ui($mctx, &$target) => |$uval| $ubody)
    }};

    (@parse ($($opts:tt)*) => |$ctx:ident| $body:block) => {{
        $crate::io!(@cap $($opts)*);
        let mut __b = $crate::concurrency::net_ctx(move |mut $ctx| {
            let _ = &mut $ctx;
            $body
        });
        $crate::io!(@opts __b, $($opts)*);
        __b.run()
    }};

    (@parse ($($opts:tt)*) => $body:block) => {{
        $crate::net!(@parse ($($opts)*) => |__hextk_ctx| $body)
    }};

    (@parse ($($opts:tt)*) $head:tt $($rest:tt)*) => {{
        $crate::net!(@parse ($($opts)* $head) $($rest)*)
    }};

    ($($opts:tt)*) => {{
        $crate::net!(@parse () $($opts)*)
    }};
}

/// Default macro grammar for parallel CPU fan-out over a collection with optional UI delivery.
#[macro_export]
macro_rules! parallel {
    ($items:expr, |$item:pat_param| $body:expr, scope: $scope:expr, ui($mctx:expr, &$target:ident) => |$res:pat_param| $ubody:block) => {{
        $crate::concurrency::parallel_map($items, move |$item| $body)
            .scoped_to($scope)
            .then_ui($mctx, &$target, move |$target, $res| $ubody)
    }};

    ($items:expr, |$item:pat_param| $body:expr, ui($mctx:expr, &$target:ident) => |$res:pat_param| $ubody:block) => {{
        $crate::concurrency::parallel_map($items, move |$item| $body)
            .then_ui($mctx, &$target, move |$target, $res| $ubody)
    }};

    ($items:expr, |$item:pat_param| $body:expr, scope: $scope:expr, on_done: $done:expr) => {{
        $crate::concurrency::parallel_map($items, move |$item| $body)
            .scoped_to($scope)
            .run_then($done)
    }};

    ($items:expr, |$item:pat_param| $body:expr, on_done: $done:expr) => {{
        $crate::concurrency::parallel_map($items, move |$item| $body)
            .run_then($done)
    }};
}
