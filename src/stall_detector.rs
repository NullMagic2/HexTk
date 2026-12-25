//! Module: hex_toolkit.stall_detector
//! Purpose: Low-overhead development-mode UI-thread stall detection and telemetry reporting.
//! Created: 2026-12-25
//! Architecture: Uses a single atomic threshold load on the fast path so disabled detection incurs
//! zero clock reads. Initializes lazily from HEXTK_STALL_WARN_MS unless configured via API.
//! Hooked into MainLoop source dispatch, MainContext task polling, and Signal emissions to flag
//! slow UI callbacks and guide callers toward hex_toolkit::offload, work!, or io!.

#![deny(unsafe_code)]

use crate::island::{IslandId, current_island_id_if_bound};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::Instant;

const STALL_ENV_VAR: &str = "HEXTK_STALL_WARN_MS";
const DISABLED_THRESHOLD_MS: u64 = 0;
const UNINITIALIZED_THRESHOLD_MS: u64 = u64::MAX;

static THRESHOLD_MS: AtomicU64 = AtomicU64::new(UNINITIALIZED_THRESHOLD_MS);
static ENV_INIT: OnceLock<()> = OnceLock::new();

/// Callback type receiving structured stall telemetry when UI work exceeds the configured budget.
pub type StallObserver = Arc<dyn Fn(&StallReport) + Send + Sync>;

/// Structured diagnostic emitted when a guarded UI callback exceeds the warning threshold.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StallReport {
    pub scope: &'static str,
    pub elapsed_ms: u64,
    pub threshold_ms: u64,
    pub island_id: Option<IslandId>,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<StallReport>();
};

fn observer_slot() -> &'static RwLock<Option<StallObserver>> {
    static OBSERVER: OnceLock<RwLock<Option<StallObserver>>> = OnceLock::new();
    OBSERVER.get_or_init(|| RwLock::new(None))
}

#[inline]
fn read_threshold_ms() -> u64 {
    let cached = THRESHOLD_MS.load(Ordering::Relaxed);
    if cached != UNINITIALIZED_THRESHOLD_MS {
        return cached;
    }
    init_threshold_from_env()
}

#[cold]
fn init_threshold_from_env() -> u64 {
    ENV_INIT.get_or_init(|| {
        let parsed = std::env::var(STALL_ENV_VAR)
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|&ms| ms < UNINITIALIZED_THRESHOLD_MS)
            .unwrap_or(DISABLED_THRESHOLD_MS);
        let _ = THRESHOLD_MS.compare_exchange(
            UNINITIALIZED_THRESHOLD_MS,
            parsed,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    });
    let current = THRESHOLD_MS.load(Ordering::Acquire);
    if current == UNINITIALIZED_THRESHOLD_MS {
        DISABLED_THRESHOLD_MS
    } else {
        current
    }
}

/// Sets the UI-thread stall warning threshold in milliseconds; None or Some(0) disables checks.
pub fn set_stall_warn_threshold_ms(threshold_ms: Option<u64>) {
    let normalized = threshold_ms
        .unwrap_or(DISABLED_THRESHOLD_MS)
        .min(UNINITIALIZED_THRESHOLD_MS - 1);
    THRESHOLD_MS.store(normalized, Ordering::Release);
    let _ = ENV_INIT.set(());
}

/// Returns the active stall warning threshold in milliseconds, or None when disabled.
pub fn stall_warn_threshold_ms() -> Option<u64> {
    let ms = read_threshold_ms();
    (ms != DISABLED_THRESHOLD_MS).then_some(ms)
}

/// Installs or clears a custom stall telemetry observer; when None, warnings print to stderr.
pub fn set_stall_observer(observer: Option<StallObserver>) {
    *observer_slot()
        .write()
        .unwrap_or_else(PoisonError::into_inner) = observer;
}

/// RAII scope guard measuring one UI callback; skips Instant::now() completely when disabled.
#[must_use = "bind StallGuard to a local variable so it measures until scope exit"]
pub struct StallGuard {
    scope: &'static str,
    threshold_ms: u64,
    started: Option<Instant>,
}

impl StallGuard {
    #[inline]
    pub fn enter(scope: &'static str) -> Self {
        let threshold_ms = read_threshold_ms();
        if threshold_ms == DISABLED_THRESHOLD_MS {
            return Self {
                scope,
                threshold_ms,
                started: None,
            };
        }
        Self {
            scope,
            threshold_ms,
            started: Some(Instant::now()),
        }
    }
}

impl Drop for StallGuard {
    #[inline]
    fn drop(&mut self) {
        let Some(started) = self.started else {
            return;
        };
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if elapsed_ms >= self.threshold_ms {
            report_stall(self.scope, elapsed_ms, self.threshold_ms);
        }
    }
}

#[cold]
fn report_stall(scope: &'static str, elapsed_ms: u64, threshold_ms: u64) {
    let report = StallReport {
        scope,
        elapsed_ms,
        threshold_ms,
        island_id: current_island_id_if_bound(),
    };
    let observer = observer_slot()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(observer) = observer {
        observer(&report);
        return;
    }
    match report.island_id {
        Some(id) => eprintln!(
            "[hextk stall] island={} scope={} elapsed={}ms (threshold={}ms) - offload heavy work with hex_toolkit::offload(...), work!, or io!",
            id.raw(),
            report.scope,
            report.elapsed_ms,
            report.threshold_ms,
        ),
        None => eprintln!(
            "[hextk stall] scope={} elapsed={}ms (threshold={}ms) - offload heavy work with hex_toolkit::offload(...), work!, or io!",
            report.scope,
            report.elapsed_ms,
            report.threshold_ms,
        ),
    }
}
