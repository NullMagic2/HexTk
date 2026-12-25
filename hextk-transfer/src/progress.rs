//! Module: hextk_transfer.progress
//! Purpose: Reactive TransferHandle with throughput, ETA, Observable binding, and instant cancel.
//! Created: 2026-12-25
//! Architecture: Exposes thread-safe TransferProgress snapshots and HexTk Observable updates for
//! native progress bars/dialogs while coordinating immediate mid-stream cancellation and revocation.

#![deny(unsafe_code)]

use crate::peer::{OfferEpoch, SessionId};
use crate::policy::TransferDirection;
use hex_toolkit::observable::Observable;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransferState {
    Pending,
    Active,
    Completed,
    Cancelled,
    Revoked,
    Failed,
}

/// Snapshot of an ongoing or finished file/clipboard stream for UI progress bars and diagnostics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransferProgress {
    pub state: TransferState,
    pub direction: TransferDirection,
    pub session_id: SessionId,
    pub epoch: OfferEpoch,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub files_completed: u64,
    pub total_files: u64,
    pub throughput_bytes_per_sec: f64,
    pub eta_seconds: Option<f64>,
}

impl TransferProgress {
    pub fn fraction(&self) -> f64 {
        if self.total_bytes == 0 {
            return if self.state == TransferState::Completed {
                1.0
            } else {
                0.0
            };
        }
        ((self.bytes_transferred as f64) / (self.total_bytes as f64)).clamp(0.0, 1.0)
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self.state,
            TransferState::Completed
                | TransferState::Cancelled
                | TransferState::Revoked
                | TransferState::Failed
        )
    }
}

type ProgressCallback = Arc<dyn Fn(TransferProgress) + Send + Sync>;
type AbortCallback = Arc<dyn Fn() + Send + Sync>;

struct HandleState {
    progress: TransferProgress,
    started_at: Option<Instant>,
    subscribers: Vec<(u64, ProgressCallback)>,
    next_sub_id: u64,
    abort_hooks: Vec<AbortCallback>,
}

struct HandleInner {
    cancelled: AtomicBool,
    revoked: AtomicBool,
    state: Mutex<HandleState>,
    observable: Observable<TransferProgress>,
}

/// Optional progress, ETA, and cancellation controller for native HexTk dialogs or status bars.
#[derive(Clone)]
pub struct TransferHandle(Arc<HandleInner>);

impl std::fmt::Debug for TransferHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransferHandle")
            .field("progress", &self.progress())
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

impl TransferHandle {
    pub fn new(
        session_id: SessionId,
        epoch: OfferEpoch,
        direction: TransferDirection,
        total_files: u64,
        total_bytes: u64,
    ) -> Self {
        let initial = TransferProgress {
            state: TransferState::Pending,
            direction,
            session_id,
            epoch,
            bytes_transferred: 0,
            total_bytes,
            files_completed: 0,
            total_files,
            throughput_bytes_per_sec: 0.0,
            eta_seconds: None,
        };
        Self(Arc::new(HandleInner {
            cancelled: AtomicBool::new(false),
            revoked: AtomicBool::new(false),
            state: Mutex::new(HandleState {
                progress: initial,
                started_at: None,
                subscribers: Vec::new(),
                next_sub_id: 0,
                abort_hooks: Vec::new(),
            }),
            observable: Observable::new(initial),
        }))
    }

    pub fn progress(&self) -> TransferProgress {
        self.0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .progress
    }

    pub fn observable(&self) -> Observable<TransferProgress> {
        self.0.observable.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire) || self.0.revoked.load(Ordering::Acquire)
    }

    pub fn is_revoked(&self) -> bool {
        self.0.revoked.load(Ordering::Acquire)
    }

    pub fn subscribe(&self, cb: impl Fn(TransferProgress) + Send + Sync + 'static) -> u64 {
        let mut guard = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.next_sub_id = guard.next_sub_id.saturating_add(1);
        let id = guard.next_sub_id;
        guard.subscribers.push((id, Arc::new(cb)));
        id
    }

    pub fn unsubscribe(&self, id: u64) -> bool {
        let mut guard = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        let before = guard.subscribers.len();
        guard.subscribers.retain(|(sub_id, _)| *sub_id != id);
        guard.subscribers.len() != before
    }

    pub(crate) fn on_abort(&self, hook: impl Fn() + Send + Sync + 'static) {
        let already = self.is_cancelled();
        if already {
            hook();
            return;
        }
        let mut guard = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_cancelled() {
            drop(guard);
            hook();
        } else {
            guard.abort_hooks.push(Arc::new(hook));
        }
    }

    /// Cancels the transfer immediately and runs all registered FD/stream cleanup hooks.
    pub fn cancel(&self) {
        self.terminate(TransferState::Cancelled, false);
    }

    /// Revokes the transfer immediately due to a SharingPolicy toggle.
    pub fn revoke(&self) {
        self.terminate(TransferState::Revoked, true);
    }

    pub fn record_progress(&self, delta_bytes: u64, files_completed: u64) {
        let (snap, subs) = {
            let mut guard = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.progress.is_terminal() {
                return;
            }
            let now = Instant::now();
            let started = *guard.started_at.get_or_insert(now);
            let elapsed = now.duration_since(started).as_secs_f64().max(1e-6);

            guard.progress.state = TransferState::Active;
            guard.progress.bytes_transferred = guard
                .progress
                .bytes_transferred
                .saturating_add(delta_bytes)
                .min(guard.progress.total_bytes.max(guard.progress.bytes_transferred.saturating_add(delta_bytes)));
            guard.progress.files_completed =
                files_completed.min(guard.progress.total_files.max(files_completed));

            let throughput = (guard.progress.bytes_transferred as f64) / elapsed;
            guard.progress.throughput_bytes_per_sec = throughput;
            let remaining = guard
                .progress
                .total_bytes
                .saturating_sub(guard.progress.bytes_transferred);
            guard.progress.eta_seconds = if remaining == 0 {
                Some(0.0)
            } else if throughput > 0.0 {
                Some((remaining as f64) / throughput)
            } else {
                None
            };
            if guard.progress.total_bytes > 0
                && guard.progress.bytes_transferred >= guard.progress.total_bytes
            {
                guard.progress.state = TransferState::Completed;
                guard.progress.eta_seconds = Some(0.0);
            }
            let subs: Vec<ProgressCallback> =
                guard.subscribers.iter().map(|(_, cb)| cb.clone()).collect();
            (guard.progress, subs)
        };
        self.0.observable.set(snap);
        for cb in subs {
            cb(snap);
        }
    }

    pub fn mark_completed(&self) {
        let (snap, subs) = {
            let mut guard = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.progress.is_terminal() {
                return;
            }
            guard.progress.state = TransferState::Completed;
            guard.progress.bytes_transferred = guard.progress.total_bytes;
            guard.progress.files_completed = guard.progress.total_files;
            guard.progress.eta_seconds = Some(0.0);
            let subs: Vec<ProgressCallback> =
                guard.subscribers.iter().map(|(_, cb)| cb.clone()).collect();
            (guard.progress, subs)
        };
        self.0.observable.set(snap);
        for cb in subs {
            cb(snap);
        }
    }

    pub fn mark_failed(&self) {
        let (snap, subs) = {
            let mut guard = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.progress.is_terminal() {
                return;
            }
            guard.progress.state = TransferState::Failed;
            guard.progress.eta_seconds = None;
            let subs: Vec<ProgressCallback> =
                guard.subscribers.iter().map(|(_, cb)| cb.clone()).collect();
            (guard.progress, subs)
        };
        self.0.observable.set(snap);
        for cb in subs {
            cb(snap);
        }
    }

    fn terminate(&self, terminal_state: TransferState, is_revoke: bool) {
        self.0.cancelled.store(true, Ordering::Release);
        if is_revoke {
            self.0.revoked.store(true, Ordering::Release);
        }
        let (snap, subs, hooks) = {
            let mut guard = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.progress.is_terminal() {
                guard.progress.state = terminal_state;
                guard.progress.eta_seconds = None;
            }
            let subs: Vec<ProgressCallback> =
                guard.subscribers.iter().map(|(_, cb)| cb.clone()).collect();
            let hooks = std::mem::take(&mut guard.abort_hooks);
            (guard.progress, subs, hooks)
        };
        for hook in hooks {
            hook();
        }
        self.0.observable.set(snap);
        for cb in subs {
            cb(snap);
        }
    }
}
