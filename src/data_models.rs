//! Module: hex_toolkit.data_models
//! Purpose: Provide batched UiStream channels, immutable model snapshots, and shared text snapshots.
//! Created: 2026-12-25
//! Architecture: Producers push rows into lock-minimal frame-coalesced UiStream buffers and compute
//! sorted or filtered ModelIndexSnapshot views on the CPU worker pool. SnapshotStore swaps immutable
//! Arc snapshots in O(1), while TextSnapshot shares frozen TextBuffer text across worker threads.

#![deny(unsafe_code)]

use crate::concurrency::{AsTaskScope, CancelToken, TaskError, cpu_pool_workers, run_cpu_parallel, submit_cpu};
use crate::context::MainContext;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, RwLockReadGuard,
    RwLockWriteGuard,
};
use std::task::{Context, Poll, Waker};

/// Default per-frame batch cap for UiStream; set to zero to drain all queued items per turn.
pub const DEFAULT_STREAM_MAX_BATCH_SIZE: usize = 4_096;

const PARALLEL_FILTER_MIN_ROWS: usize = 4_096;
const MAX_PARALLEL_FILTER_CHUNKS: usize = 16;
const INITIAL_SNAPSHOT_GENERATION: u64 = 1;
const PARAGRAPH_SEPARATOR: char = '\u{2029}';

static NEXT_MODEL_GENERATION: AtomicU64 = AtomicU64::new(INITIAL_SNAPSHOT_GENERATION);

type PostSortCallback<T> = Box<dyn FnOnce(&ModelSnapshot<T>, &mut Vec<usize>) + Send + 'static>;

/// Error returned when pushing to a UiStream whose target view or subscription closed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamClosed;

impl fmt::Display for StreamClosed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("target stream is closed")
    }
}

impl std::error::Error for StreamClosed {}

impl From<StreamClosed> for ToolkitError {
    fn from(_: StreamClosed) -> Self {
        ToolkitError::new(
            ErrorDomain::Model,
            ErrorKind::Destroyed,
            "data models: target stream is closed",
        )
    }
}

struct StreamControl {
    dirty: AtomicBool,
    closed: AtomicBool,
    pushed: AtomicU64,
    max_batch_size: AtomicUsize,
    waker: Mutex<Option<Waker>>,
    scope_cancel: OnceLock<CancelToken>,
}

impl StreamControl {
    fn new(max_batch_size: usize) -> Self {
        Self {
            dirty: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            pushed: AtomicU64::new(0),
            max_batch_size: AtomicUsize::new(max_batch_size),
            waker: Mutex::new(None),
            scope_cancel: OnceLock::new(),
        }
    }

    fn is_closed(&self) -> bool {
        if self.closed.load(AtomicOrdering::Acquire) {
            return true;
        }
        if self
            .scope_cancel
            .get()
            .is_some_and(CancelToken::is_cancelled)
        {
            self.close_signal_only();
            return true;
        }
        false
    }

    fn close_signal_only(&self) {
        self.closed.store(true, AtomicOrdering::Release);
        let waker = lock_unpoison(&self.waker).take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn mark_dirty_and_wake(&self) {
        if self.closed.load(AtomicOrdering::Acquire) {
            return;
        }
        if !self.dirty.swap(true, AtomicOrdering::AcqRel) {
            let waker = lock_unpoison(&self.waker).take();
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }
}

struct StreamInner<T> {
    control: Arc<StreamControl>,
    buffer: Mutex<VecDeque<T>>,
}

impl<T> StreamInner<T> {
    fn new(max_batch_size: usize) -> Arc<Self> {
        Arc::new(Self {
            control: Arc::new(StreamControl::new(max_batch_size)),
            buffer: Mutex::new(VecDeque::new()),
        })
    }

    fn is_closed(&self) -> bool {
        if self.control.is_closed() {
            lock_unpoison(&self.buffer).clear();
            return true;
        }
        false
    }

    fn close(&self) {
        self.control.closed.store(true, AtomicOrdering::Release);
        lock_unpoison(&self.buffer).clear();
        let waker = lock_unpoison(&self.control.waker).take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// Handle allowing explicit closure and status inspection of a UiStream subscription.
#[derive(Clone)]
pub struct StreamSubscription {
    control: Arc<StreamControl>,
}

impl StreamSubscription {
    pub fn close(&self) {
        self.control.close_signal_only();
    }

    pub fn is_closed(&self) -> bool {
        self.control.is_closed()
    }

    pub fn is_active(&self) -> bool {
        !self.is_closed()
    }

    pub fn pushed_count(&self) -> u64 {
        self.control.pushed.load(AtomicOrdering::Acquire)
    }
}

impl fmt::Debug for StreamSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamSubscription")
            .field("closed", &self.is_closed())
            .field("pushed", &self.pushed_count())
            .finish()
    }
}

/// Thread-safe frame-coalesced producer handle delivering bounded batches on a MainContext.
pub struct UiStream<T> {
    inner: Arc<StreamInner<T>>,
}

impl<T> Clone for UiStream<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: Send + 'static> fmt::Debug for UiStream<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UiStream")
            .field("closed", &self.is_closed())
            .field("pushed", &self.pushed_count())
            .field("max_batch_size", &self.max_batch_size())
            .finish()
    }
}

impl<T: Send + 'static> UiStream<T> {
    /// Creates an unscoped UiStream channel drained on context until explicitly closed or dropped.
    pub fn channel<F>(context: &MainContext, on_batch: F) -> (Self, StreamSubscription)
    where
        F: FnMut(Vec<T>) + 'static,
    {
        let inner = StreamInner::new(DEFAULT_STREAM_MAX_BATCH_SIZE);
        let subscription = StreamSubscription {
            control: inner.control.clone(),
        };
        let future = UiStreamDrainFuture {
            inner: inner.clone(),
            on_batch,
        };
        context.spawn_local(future);
        (Self { inner }, subscription)
    }

    /// Creates a UiStream bound to scope; closing or dropping the scope immediately closes pushes.
    pub fn scoped<F>(
        context: &MainContext,
        scope: &impl AsTaskScope,
        on_batch: F,
    ) -> (Self, StreamSubscription)
    where
        F: FnMut(Vec<T>) + 'static,
    {
        let inner = StreamInner::new(DEFAULT_STREAM_MAX_BATCH_SIZE);
        let subscription = StreamSubscription {
            control: inner.control.clone(),
        };
        let future = UiStreamDrainFuture {
            inner: inner.clone(),
            on_batch,
        };
        let task_scope = scope.as_task_scope();
        let handle = task_scope.spawn_local(context, future);
        let _ = inner.control.scope_cancel.set(handle.cancel_token());
        if handle.is_cancelled() {
            inner.close();
        }
        (Self { inner }, subscription)
    }

    /// Configures the maximum batch size drained per UI turn; zero drains all queued items at once.
    pub fn with_max_batch_size(self, max_batch_size: usize) -> Self {
        self.set_max_batch_size(max_batch_size);
        self
    }

    pub fn set_max_batch_size(&self, max_batch_size: usize) {
        self.inner
            .control
            .max_batch_size
            .store(max_batch_size, AtomicOrdering::Release);
    }

    pub fn max_batch_size(&self) -> usize {
        self.inner
            .control
            .max_batch_size
            .load(AtomicOrdering::Acquire)
    }

    /// Enqueues a single item and wakes the target MainContext at most once per UI turn.
    pub fn push(&self, item: T) -> Result<(), StreamClosed> {
        if self.inner.is_closed() {
            return Err(StreamClosed);
        }
        {
            let mut buffer = lock_unpoison(&self.inner.buffer);
            if self.inner.control.closed.load(AtomicOrdering::Acquire) {
                return Err(StreamClosed);
            }
            buffer.push_back(item);
        }
        self.inner
            .control
            .pushed
            .fetch_add(1, AtomicOrdering::Relaxed);
        self.inner.control.mark_dirty_and_wake();
        Ok(())
    }

    /// Enqueues a batch of items and wakes the target MainContext at most once per UI turn.
    pub fn push_batch(&self, items: impl IntoIterator<Item = T>) -> Result<(), StreamClosed> {
        if self.inner.is_closed() {
            return Err(StreamClosed);
        }
        let incoming: Vec<T> = items.into_iter().collect();
        let added = incoming.len();
        if added == 0 {
            return Ok(());
        }
        {
            let mut buffer = lock_unpoison(&self.inner.buffer);
            if self.inner.control.closed.load(AtomicOrdering::Acquire) {
                return Err(StreamClosed);
            }
            if buffer.is_empty() {
                *buffer = VecDeque::from(incoming);
            } else {
                buffer.extend(incoming);
            }
        }
        self.inner
            .control
            .pushed
            .fetch_add(added as u64, AtomicOrdering::Relaxed);
        self.inner.control.mark_dirty_and_wake();
        Ok(())
    }

    pub fn close(&self) {
        self.inner.close();
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    pub fn pushed_count(&self) -> u64 {
        self.inner.control.pushed.load(AtomicOrdering::Acquire)
    }

    pub fn pending_len(&self) -> usize {
        lock_unpoison(&self.inner.buffer).len()
    }
}

struct UiStreamDrainFuture<T, F> {
    inner: Arc<StreamInner<T>>,
    on_batch: F,
}

impl<T, F> Unpin for UiStreamDrainFuture<T, F> {}

impl<T, F> Drop for UiStreamDrainFuture<T, F> {
    fn drop(&mut self) {
        self.inner.close();
    }
}

impl<T, F> Future for UiStreamDrainFuture<T, F>
where
    T: Send + 'static,
    F: FnMut(Vec<T>) + 'static,
{
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.inner.is_closed() {
            return Poll::Ready(());
        }
        self.inner
            .control
            .dirty
            .store(false, AtomicOrdering::Release);
        let (batch, has_more) = {
            let mut buffer = lock_unpoison(&self.inner.buffer);
            let cap = self
                .inner
                .control
                .max_batch_size
                .load(AtomicOrdering::Acquire);
            if buffer.is_empty() {
                (Vec::new(), false)
            } else if cap == 0 || buffer.len() <= cap {
                (Vec::from(std::mem::take(&mut *buffer)), false)
            } else {
                let taken: Vec<T> = buffer.drain(..cap).collect();
                (taken, !buffer.is_empty())
            }
        };
        if !batch.is_empty() {
            (self.on_batch)(batch);
        }
        if self.inner.is_closed() {
            return Poll::Ready(());
        }
        *lock_unpoison(&self.inner.control.waker) = Some(cx.waker().clone());
        let remaining = has_more
            || self.inner.control.dirty.load(AtomicOrdering::Acquire)
            || !lock_unpoison(&self.inner.buffer).is_empty();
        if self.inner.is_closed() {
            return Poll::Ready(());
        }
        if remaining {
            self.inner
                .control
                .dirty
                .store(true, AtomicOrdering::Release);
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

/// Immutable row table shared across UI and worker threads with a monotonic generation stamp.
#[derive(Debug)]
pub struct ModelSnapshot<T> {
    rows: Arc<[T]>,
    generation: u64,
}

impl<T> Clone for ModelSnapshot<T> {
    fn clone(&self) -> Self {
        Self {
            rows: self.rows.clone(),
            generation: self.generation,
        }
    }
}

impl<T> ModelSnapshot<T> {
    pub fn new(rows: impl Into<Arc<[T]>>) -> Self {
        let generation = NEXT_MODEL_GENERATION.fetch_add(1, AtomicOrdering::Relaxed);
        Self {
            rows: rows.into(),
            generation,
        }
    }

    pub fn with_generation(rows: impl Into<Arc<[T]>>, generation: u64) -> Self {
        Self {
            rows: rows.into(),
            generation,
        }
    }

    pub fn new_arc(rows: impl Into<Arc<[T]>>) -> Arc<Self> {
        Arc::new(Self::new(rows))
    }

    pub fn empty() -> Self {
        Self::new(Vec::new())
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn rows(&self) -> &[T] {
        &self.rows
    }

    pub fn rows_arc(&self) -> Arc<[T]> {
        self.rows.clone()
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.rows.get(index)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Materializes a new snapshot containing rows selected by index in projected order.
    pub fn project(&self, index: &ModelIndexSnapshot) -> Self
    where
        T: Clone,
    {
        let projected: Vec<T> = index
            .indices()
            .iter()
            .filter_map(|&row_index| self.rows.get(row_index).cloned())
            .collect();
        Self::new(projected)
    }
}

/// Immutable visible or sorted row index list linked to a specific ModelSnapshot generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelIndexSnapshot {
    indices: Arc<[usize]>,
    source_generation: u64,
}

impl ModelIndexSnapshot {
    pub fn new(indices: impl Into<Arc<[usize]>>, source_generation: u64) -> Self {
        Self {
            indices: indices.into(),
            source_generation,
        }
    }

    pub fn identity(len: usize, source_generation: u64) -> Self {
        let indices: Vec<usize> = (0..len).collect();
        Self::new(indices, source_generation)
    }

    pub fn len(&self) -> usize {
        self.indices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn indices(&self) -> &[usize] {
        &self.indices
    }

    pub fn get(&self, visible_index: usize) -> Option<usize> {
        self.indices.get(visible_index).copied()
    }

    pub fn source_generation(&self) -> u64 {
        self.source_generation
    }

    pub fn matches_snapshot<T>(&self, snapshot: &ModelSnapshot<T>) -> bool {
        self.source_generation == snapshot.generation()
    }

    pub fn resolve<'a, T>(
        &self,
        snapshot: &'a ModelSnapshot<T>,
        visible_index: usize,
    ) -> Option<&'a T> {
        self.get(visible_index)
            .and_then(|source_index| snapshot.get(source_index))
    }

    /// Pure synchronous filter suitable for any caller or worker thread.
    pub fn filter_rows<T, F>(snapshot: &ModelSnapshot<T>, predicate: F) -> Self
    where
        F: Fn(&T) -> bool,
    {
        let indices = filter_range(snapshot.rows(), 0, snapshot.len(), &predicate);
        Self::new(indices, snapshot.generation())
    }

    /// Parallel chunked filter across the persistent CPU worker pool for large snapshots.
    pub fn filter_rows_parallel<T, F>(
        snapshot: &Arc<ModelSnapshot<T>>,
        predicate: Arc<F>,
    ) -> Result<Self, TaskError>
    where
        T: Send + Sync + 'static,
        F: Fn(&T) -> bool + Send + Sync + 'static,
    {
        let len = snapshot.len();
        let workers = cpu_pool_workers().min(MAX_PARALLEL_FILTER_CHUNKS);
        if len < PARALLEL_FILTER_MIN_ROWS || workers <= 1 {
            return Ok(Self::filter_rows(snapshot, predicate.as_ref()));
        }
        let chunk_size = len.div_ceil(workers);
        let mut jobs = Vec::with_capacity(workers);
        let mut start = 0;
        while start < len {
            let end = (start + chunk_size).min(len);
            let snap = snapshot.clone();
            let pred = predicate.clone();
            jobs.push(move || filter_range(snap.rows(), start, end, pred.as_ref()));
            start = end;
        }
        let parts = run_cpu_parallel(jobs)?;
        let total: usize = parts.iter().map(Vec::len).sum();
        let mut merged = Vec::with_capacity(total);
        for mut part in parts {
            merged.append(&mut part);
        }
        Ok(Self::new(merged, snapshot.generation()))
    }

    /// Pure synchronous stable sort producing a sorted row index snapshot.
    pub fn sort_rows<T, F>(snapshot: &ModelSnapshot<T>, mut compare: F) -> Self
    where
        F: FnMut(&T, &T) -> Ordering,
    {
        let rows = snapshot.rows();
        let mut indices: Vec<usize> = (0..rows.len()).collect();
        indices.sort_by(|&left, &right| compare(&rows[left], &rows[right]));
        Self::new(indices, snapshot.generation())
    }

    /// Sorts the indices already selected by this snapshot against the given source rows.
    pub fn sort_indices<T, F>(&self, snapshot: &ModelSnapshot<T>, mut compare: F) -> Self
    where
        F: FnMut(&T, &T) -> Ordering,
    {
        let rows = snapshot.rows();
        let mut indices: Vec<usize> = self
            .indices
            .iter()
            .copied()
            .filter(|&index| index < rows.len())
            .collect();
        indices.sort_by(|&left, &right| compare(&rows[left], &rows[right]));
        Self::new(indices, snapshot.generation())
    }

    /// Offloads chunked parallel filtering onto the CPU worker pool via submit_cpu.
    pub fn build_filtered_offload<T, F>(
        snapshot: Arc<ModelSnapshot<T>>,
        predicate: F,
    ) -> ModelIndexFuture
    where
        T: Send + Sync + 'static,
        F: Fn(&T) -> bool + Send + Sync + 'static,
    {
        build_filtered_offload(snapshot, predicate)
    }

    /// Offloads stable row index sorting onto the CPU worker pool via submit_cpu.
    pub fn build_sorted_offload<T, F>(
        snapshot: Arc<ModelSnapshot<T>>,
        compare: F,
    ) -> ModelIndexFuture
    where
        T: Send + Sync + 'static,
        F: Fn(&T, &T) -> Ordering + Send + 'static,
    {
        build_sorted_offload(snapshot, compare)
    }

    /// Offloads parallel filtering followed by stable sorting onto the CPU worker pool.
    pub fn build_filtered_sorted_offload<T, P, C>(
        snapshot: Arc<ModelSnapshot<T>>,
        predicate: P,
        compare: C,
    ) -> ModelIndexFuture
    where
        T: Send + Sync + 'static,
        P: Fn(&T) -> bool + Send + Sync + 'static,
        C: Fn(&T, &T) -> Ordering + Send + 'static,
    {
        build_filtered_sorted_offload(snapshot, predicate, compare)
    }
}

/// Pure synchronous filter helper producing a ModelIndexSnapshot for any worker thread.
pub fn filter_rows<T, F>(snapshot: &ModelSnapshot<T>, predicate: F) -> ModelIndexSnapshot
where
    F: Fn(&T) -> bool,
{
    ModelIndexSnapshot::filter_rows(snapshot, predicate)
}

/// Pure synchronous stable sort helper producing a ModelIndexSnapshot for any worker thread.
pub fn sort_rows<T, F>(snapshot: &ModelSnapshot<T>, compare: F) -> ModelIndexSnapshot
where
    F: FnMut(&T, &T) -> Ordering,
{
    ModelIndexSnapshot::sort_rows(snapshot, compare)
}

struct IndexCompletion {
    result: Option<Result<ModelIndexSnapshot, TaskError>>,
    waker: Option<Waker>,
}

/// Future and blocking wait handle resolving to an off-thread ModelIndexSnapshot result.
pub struct ModelIndexFuture {
    state: Arc<(Mutex<IndexCompletion>, Condvar)>,
}

impl ModelIndexFuture {
    fn new() -> (Self, Arc<(Mutex<IndexCompletion>, Condvar)>) {
        let state = Arc::new((
            Mutex::new(IndexCompletion {
                result: None,
                waker: None,
            }),
            Condvar::new(),
        ));
        (
            Self {
                state: state.clone(),
            },
            state,
        )
    }

    pub fn is_ready(&self) -> bool {
        lock_unpoison(&self.state.0).result.is_some()
    }

    /// Blocks the calling thread until the CPU worker pool finishes building the index snapshot.
    pub fn wait(self) -> Result<ModelIndexSnapshot, TaskError> {
        let mut guard = lock_unpoison(&self.state.0);
        while guard.result.is_none() {
            guard = self
                .state
                .1
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
        guard.result.take().unwrap_or(Err(TaskError::Panicked))
    }
}

impl Future for ModelIndexFuture {
    type Output = Result<ModelIndexSnapshot, TaskError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut guard = lock_unpoison(&self.state.0);
        match guard.result.take() {
            Some(result) => Poll::Ready(result),
            None => {
                guard.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

fn resolve_index_completion(
    state: &Arc<(Mutex<IndexCompletion>, Condvar)>,
    outcome: Result<ModelIndexSnapshot, TaskError>,
) {
    let waker = {
        let mut guard = lock_unpoison(&state.0);
        guard.result = Some(outcome);
        guard.waker.take()
    };
    state.1.notify_all();
    if let Some(waker) = waker {
        waker.wake();
    }
}

struct FilterAccumulator<T> {
    chunks: Vec<Option<Result<Vec<usize>, TaskError>>>,
    remaining: usize,
    post_sort: Option<PostSortCallback<T>>,
}

/// Offloads chunked parallel filtering onto the CPU worker pool via submit_cpu.
pub fn build_filtered_offload<T, F>(
    snapshot: Arc<ModelSnapshot<T>>,
    predicate: F,
) -> ModelIndexFuture
where
    T: Send + Sync + 'static,
    F: Fn(&T) -> bool + Send + Sync + 'static,
{
    submit_filter_pipeline(snapshot, Arc::new(predicate), None)
}

/// Offloads stable row index sorting onto the CPU worker pool via submit_cpu.
pub fn build_sorted_offload<T, F>(
    snapshot: Arc<ModelSnapshot<T>>,
    compare: F,
) -> ModelIndexFuture
where
    T: Send + Sync + 'static,
    F: Fn(&T, &T) -> Ordering + Send + 'static,
{
    let (future, completion) = ModelIndexFuture::new();
    let done = completion.clone();
    let submitted = submit_cpu(move || {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            ModelIndexSnapshot::sort_rows(&snapshot, compare)
        }))
        .map_err(|_| TaskError::Panicked);
        resolve_index_completion(&done, outcome);
    });
    if let Err(err) = submitted {
        resolve_index_completion(&completion, Err(err));
    }
    future
}

/// Offloads parallel filtering followed by stable sorting onto the CPU worker pool.
pub fn build_filtered_sorted_offload<T, P, C>(
    snapshot: Arc<ModelSnapshot<T>>,
    predicate: P,
    compare: C,
) -> ModelIndexFuture
where
    T: Send + Sync + 'static,
    P: Fn(&T) -> bool + Send + Sync + 'static,
    C: Fn(&T, &T) -> Ordering + Send + 'static,
{
    let post_sort: PostSortCallback<T> = Box::new(move |snap, indices| {
        let rows = snap.rows();
        indices.sort_by(|&left, &right| compare(&rows[left], &rows[right]));
    });
    submit_filter_pipeline(snapshot, Arc::new(predicate), Some(post_sort))
}

fn submit_filter_pipeline<T, P>(
    snapshot: Arc<ModelSnapshot<T>>,
    predicate: Arc<P>,
    post_sort: Option<PostSortCallback<T>>,
) -> ModelIndexFuture
where
    T: Send + Sync + 'static,
    P: Fn(&T) -> bool + Send + Sync + 'static,
{
    let (future, completion) = ModelIndexFuture::new();
    let len = snapshot.len();
    let workers = cpu_pool_workers().min(MAX_PARALLEL_FILTER_CHUNKS);
    if len < PARALLEL_FILTER_MIN_ROWS || workers <= 1 {
        let done = completion.clone();
        let submitted = submit_cpu(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                let mut indices = filter_range(snapshot.rows(), 0, len, predicate.as_ref());
                if let Some(sort_fn) = post_sort {
                    sort_fn(&snapshot, &mut indices);
                }
                ModelIndexSnapshot::new(indices, snapshot.generation())
            }))
            .map_err(|_| TaskError::Panicked);
            resolve_index_completion(&done, outcome);
        });
        if let Err(err) = submitted {
            resolve_index_completion(&completion, Err(err));
        }
        return future;
    }

    let chunk_size = len.div_ceil(workers);
    let mut ranges = Vec::with_capacity(workers);
    let mut start = 0;
    while start < len {
        let end = (start + chunk_size).min(len);
        ranges.push((start, end));
        start = end;
    }
    let chunk_count = ranges.len();
    let mut slots = Vec::with_capacity(chunk_count);
    slots.resize_with(chunk_count, || None);
    let accumulator = Arc::new(Mutex::new(FilterAccumulator {
        chunks: slots,
        remaining: chunk_count,
        post_sort,
    }));

    for (chunk_index, (chunk_start, chunk_end)) in ranges.into_iter().enumerate() {
        let acc = accumulator.clone();
        let snap = snapshot.clone();
        let pred = predicate.clone();
        let done = completion.clone();
        let submitted = submit_cpu(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                filter_range(snap.rows(), chunk_start, chunk_end, pred.as_ref())
            }))
            .map_err(|_| TaskError::Panicked);
            complete_filter_chunk(&acc, &snap, &done, chunk_index, result);
        });
        if let Err(err) = submitted {
            complete_filter_chunk(&accumulator, &snapshot, &completion, chunk_index, Err(err));
        }
    }
    future
}

fn complete_filter_chunk<T>(
    accumulator: &Arc<Mutex<FilterAccumulator<T>>>,
    snapshot: &ModelSnapshot<T>,
    completion: &Arc<(Mutex<IndexCompletion>, Condvar)>,
    chunk_index: usize,
    chunk_result: Result<Vec<usize>, TaskError>,
) {
    let finished = {
        let mut guard = lock_unpoison(accumulator);
        guard.chunks[chunk_index] = Some(chunk_result);
        guard.remaining = guard.remaining.saturating_sub(1);
        if guard.remaining == 0 {
            let chunks = std::mem::take(&mut guard.chunks);
            let post_sort = guard.post_sort.take();
            Some((chunks, post_sort))
        } else {
            None
        }
    };
    let Some((chunks, post_sort)) = finished else {
        return;
    };
    let outcome = (|| -> Result<ModelIndexSnapshot, TaskError> {
        let mut parts = Vec::with_capacity(chunks.len());
        let mut total = 0usize;
        for slot in chunks {
            let part = slot.unwrap_or(Err(TaskError::Panicked))?;
            total += part.len();
            parts.push(part);
        }
        let mut merged = Vec::with_capacity(total);
        for mut part in parts {
            merged.append(&mut part);
        }
        if let Some(sort_fn) = post_sort {
            catch_unwind(AssertUnwindSafe(|| sort_fn(snapshot, &mut merged)))
                .map_err(|_| TaskError::Panicked)?;
        }
        Ok(ModelIndexSnapshot::new(merged, snapshot.generation()))
    })();
    resolve_index_completion(completion, outcome);
}

fn filter_range<T, F>(rows: &[T], start: usize, end: usize, predicate: &F) -> Vec<usize>
where
    F: Fn(&T) -> bool,
{
    let mut matches = Vec::new();
    for (offset, row) in rows[start..end].iter().enumerate() {
        if predicate(row) {
            matches.push(start + offset);
        }
    }
    matches
}

struct SnapshotStoreInner<T> {
    current: RwLock<Arc<ModelSnapshot<T>>>,
    index: RwLock<Option<Arc<ModelIndexSnapshot>>>,
    generation: AtomicU64,
}

/// Lock-minimal O(1) store for swapping immutable ModelSnapshot and ModelIndexSnapshot handles.
pub struct SnapshotStore<T> {
    inner: Arc<SnapshotStoreInner<T>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T> Default for SnapshotStore<T> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<T: fmt::Debug> fmt::Debug for SnapshotStore<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SnapshotStore")
            .field("generation", &self.generation())
            .field("len", &self.len())
            .finish()
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(initial: Arc<ModelSnapshot<T>>) -> Self {
        let initial_gen = initial.generation().max(INITIAL_SNAPSHOT_GENERATION);
        Self {
            inner: Arc::new(SnapshotStoreInner {
                current: RwLock::new(initial),
                index: RwLock::new(None),
                generation: AtomicU64::new(initial_gen),
            }),
        }
    }

    pub fn empty() -> Self {
        Self::new(Arc::new(ModelSnapshot::empty()))
    }

    pub fn load(&self) -> Arc<ModelSnapshot<T>> {
        read_unpoison(&self.inner.current).clone()
    }

    pub fn index(&self) -> Option<Arc<ModelIndexSnapshot>> {
        read_unpoison(&self.inner.index).clone()
    }

    pub fn generation(&self) -> u64 {
        self.inner.generation.load(AtomicOrdering::Acquire)
    }

    /// Swaps the active snapshot in O(1), clearing any index whose source generation no longer matches.
    pub fn swap(&self, next: Arc<ModelSnapshot<T>>) -> Arc<ModelSnapshot<T>> {
        let next_gen = next.generation();
        let previous = {
            let mut slot = write_unpoison(&self.inner.current);
            std::mem::replace(&mut *slot, next)
        };
        {
            let mut index_slot = write_unpoison(&self.inner.index);
            if index_slot
                .as_ref()
                .is_some_and(|idx| idx.source_generation() != next_gen)
            {
                *index_slot = None;
            }
        }
        self.inner
            .generation
            .fetch_add(1, AtomicOrdering::AcqRel);
        previous
    }

    /// Replaces the active snapshot with newly wrapped rows in O(1).
    pub fn swap_rows(&self, rows: impl Into<Arc<[T]>>) -> Arc<ModelSnapshot<T>> {
        self.swap(ModelSnapshot::new_arc(rows))
    }

    /// Swaps both the snapshot and its matching index projection together in O(1).
    pub fn swap_with_index(
        &self,
        next: Arc<ModelSnapshot<T>>,
        index: Arc<ModelIndexSnapshot>,
    ) -> Arc<ModelSnapshot<T>> {
        let next_gen = next.generation();
        let previous = {
            let mut slot = write_unpoison(&self.inner.current);
            std::mem::replace(&mut *slot, next)
        };
        {
            let mut index_slot = write_unpoison(&self.inner.index);
            *index_slot = (index.source_generation() == next_gen).then_some(index);
        }
        self.inner
            .generation
            .fetch_add(1, AtomicOrdering::AcqRel);
        previous
    }

    /// Installs an off-thread ModelIndexSnapshot in O(1) if it matches the current snapshot generation.
    pub fn swap_index(&self, index: Arc<ModelIndexSnapshot>) -> bool {
        let current_gen = read_unpoison(&self.inner.current).generation();
        if index.source_generation() != current_gen {
            return false;
        }
        *write_unpoison(&self.inner.index) = Some(index);
        self.inner
            .generation
            .fetch_add(1, AtomicOrdering::AcqRel);
        true
    }

    pub fn clear_index(&self) {
        let mut slot = write_unpoison(&self.inner.index);
        if slot.take().is_some() {
            self.inner
                .generation
                .fetch_add(1, AtomicOrdering::AcqRel);
        }
    }

    /// Returns a consistent snapshot and optional active index pair for lock-free UI painting.
    pub fn visible_pair(&self) -> (Arc<ModelSnapshot<T>>, Option<Arc<ModelIndexSnapshot>>) {
        let snapshot = read_unpoison(&self.inner.current).clone();
        let index = read_unpoison(&self.inner.index)
            .clone()
            .filter(|idx| idx.source_generation() == snapshot.generation());
        (snapshot, index)
    }

    pub fn len(&self) -> usize {
        let (snapshot, index) = self.visible_pair();
        index.map_or(snapshot.len(), |idx| idx.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Immutable frozen UTF-8 text snapshot with precomputed line-start byte offsets for worker threads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextSnapshot {
    revision: u64,
    text: Arc<str>,
    line_starts: Arc<[usize]>,
}

impl TextSnapshot {
    /// Builds an immutable snapshot and line-start byte index for the given revision and text.
    pub fn from_text(revision: u64, text: impl Into<Arc<str>>) -> Self {
        let text: Arc<str> = text.into();
        let line_starts = compute_line_start_bytes(&text);
        Self {
            revision,
            text,
            line_starts: line_starts.into(),
        }
    }

    pub fn from_parts(revision: u64, text: Arc<str>, line_starts: Arc<[usize]>) -> Self {
        Self {
            revision,
            text,
            line_starts,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn text_arc(&self) -> Arc<str> {
        self.text.clone()
    }

    pub fn line_starts(&self) -> &[usize] {
        &self.line_starts
    }

    pub fn len_bytes(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Returns the half-open byte range of line, including its trailing line delimiter if present.
    pub fn line_range(&self, line: usize) -> Option<Range<usize>> {
        let start = *self.line_starts.get(line)?;
        let end = self
            .line_starts
            .get(line + 1)
            .copied()
            .unwrap_or(self.text.len());
        Some(start..end)
    }

    /// Returns the UTF-8 slice for line, including its trailing line delimiter if present.
    pub fn line_text(&self, line: usize) -> Option<&str> {
        self.line_range(line).map(|range| &self.text[range])
    }

    /// Converts a valid UTF-8 byte offset into a zero-based line and scalar column pair.
    pub fn byte_to_line_col(&self, byte: usize) -> Option<(usize, usize)> {
        if byte > self.text.len() || !self.text.is_char_boundary(byte) {
            return None;
        }
        let line = self
            .line_starts
            .partition_point(|&start| start <= byte)
            .saturating_sub(1);
        let line_start = self.line_starts[line];
        let col = self.text[line_start..byte].chars().count();
        Some((line, col))
    }
}

fn compute_line_start_bytes(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    let mut chars = text.char_indices().peekable();
    while let Some((byte_index, ch)) = chars.next() {
        let next_byte = byte_index + ch.len_utf8();
        match ch {
            '\r' => {
                if let Some(&(_, '\n')) = chars.peek() {
                    let (lf_byte, lf_ch) = chars.next().expect("peeked lf");
                    starts.push(lf_byte + lf_ch.len_utf8());
                } else {
                    starts.push(next_byte);
                }
            }
            '\n' | PARAGRAPH_SEPARATOR => starts.push(next_byte),
            _ => {}
        }
    }
    starts
}

/// Immutable styled byte span produced off-thread for a specific TextSnapshot revision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextStyleRange {
    pub start_byte: usize,
    pub end_byte: usize,
    pub tag: Arc<str>,
}

impl TextStyleRange {
    pub fn new(start_byte: usize, end_byte: usize, tag: impl Into<Arc<str>>) -> Self {
        Self {
            start_byte,
            end_byte,
            tag: tag.into(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.start_byte >= self.end_byte
    }
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<StreamClosed>();
    assert_send_sync::<StreamSubscription>();
    assert_send_sync::<UiStream<String>>();
    assert_send_sync::<ModelSnapshot<String>>();
    assert_send_sync::<ModelIndexSnapshot>();
    assert_send_sync::<ModelIndexFuture>();
    assert_send_sync::<SnapshotStore<String>>();
    assert_send_sync::<TextSnapshot>();
    assert_send_sync::<TextStyleRange>();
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
