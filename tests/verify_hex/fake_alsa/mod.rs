//! Module: hex_toolkit.tests.fake_alsa
//! Purpose: A deterministic fake ALSA kernel (PCM and control nodes) behind the public node seam.
//! Created: 2026-11-25
//! Architecture: Test-only code, includable from any test binary with a #[path] module. FakeCard
//! builds shared card, PCM and control state; nodes implement AudioPcmCharacterNode and
//! AudioControlCharacterNode at the asound.h byte level while the test drives the same state
//! (manual clock, faults, foreign clients) through Arc<Mutex<..>> handles. Logs, queues and
//! buffers are bounded; no threads, sleeps, wall clock or /dev/snd access. Shared here: fault
//! tables, call gates (a caller's worker thread parks until the test releases it, bounded by
//! the harness wait limit) and call logs used by both node kinds.

pub mod abi;
mod card;
mod control;
pub mod harness;
pub mod hw_params;
mod pcm;

pub use card::{FOREIGN_CLIENT_PID, FakeCard, FakeCardIdentity, FakeVolume};
pub use control::{FakeElement, FakeTlv};
pub use pcm::{FakePcm, FakePcmSpec};

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

/// Calls kept per node family; older entries are dropped and counted.
const CALL_LOG_LIMIT: usize = 4_096;

/// One injected deviation. Errno fails before any effect; ErrnoAfter applies the call first;
/// Corrupt rewrites the successful reply record; the rest change transfers or stream state.
#[derive(Clone, Copy, Debug)]
pub enum FakeFault {
    Errno(i32),
    ErrnoAfter(i32),
    Corrupt(fn(&mut [u8])),
    ShortTransfer(usize),
    ExtraFrame,
    Disconnect,
    Suspend,
    Xrun,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FakeRepeat {
    Once,
    Always,
}

#[derive(Default)]
struct GateState {
    held: bool,
    released: bool,
}

/// One-shot hold on a future node call: the caller's thread parks before taking any fake lock
/// until release(); an unreleased hold ends after harness::WAIT_LIMIT, so no test can hang.
#[derive(Clone, Default)]
pub struct FakeGate {
    shared: Arc<(Mutex<GateState>, Condvar)>,
}

impl FakeGate {
    fn state(&self) -> MutexGuard<'_, GateState> {
        self.shared
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether a call is parked on (or has passed) this gate.
    pub fn is_held(&self) -> bool {
        self.state().held
    }

    /// Wait (bounded) until a call is parked on this gate; false if none arrived.
    pub fn wait_held(&self) -> bool {
        let deadline = Instant::now() + harness::WAIT_LIMIT;
        let mut state = self.state();
        while !state.held {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            state = self
                .shared
                .1
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        true
    }

    pub fn release(&self) {
        self.state().released = true;
        self.shared.1.notify_all();
    }

    /// Called by a node on the caller's thread with no fake lock held.
    pub(crate) fn hold(&self) {
        let deadline = Instant::now() + harness::WAIT_LIMIT;
        let mut state = self.state();
        state.held = true;
        self.shared.1.notify_all();
        while !state.released {
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            state = self
                .shared
                .1
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

/// Faults keyed by ioctl command (or a transfer/read pseudo-command from abi), and gates that
/// hold the call after a number of passing calls of the same command.
#[derive(Default)]
pub(crate) struct FaultTable {
    entries: Vec<(u32, FakeFault, FakeRepeat)>,
    gates: Vec<(u32, usize, FakeGate)>,
}

impl FaultTable {
    pub(crate) fn inject(&mut self, command: u32, fault: FakeFault, repeat: FakeRepeat) {
        self.entries.push((command, fault, repeat));
    }

    pub(crate) fn gate(&mut self, command: u32, passing: usize) -> FakeGate {
        let gate = FakeGate::default();
        self.gates.push((command, passing, gate.clone()));
        gate
    }

    /// The gate that holds this call, removed once it applies; earlier calls count down.
    pub(crate) fn take_gate(&mut self, command: u32) -> Option<FakeGate> {
        let index = self.gates.iter().position(|(key, _, _)| *key == command)?;
        if self.gates[index].1 > 0 {
            self.gates[index].1 -= 1;
            return None;
        }
        Some(self.gates.remove(index).2)
    }

    /// Take the first fault for command, removing Once entries.
    pub(crate) fn take(&mut self, command: u32) -> Option<FakeFault> {
        let index = self
            .entries
            .iter()
            .position(|(key, _, _)| *key == command)?;
        let (_, fault, repeat) = self.entries[index];
        if repeat == FakeRepeat::Once {
            self.entries.remove(index);
        }
        Some(fault)
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        for (_, _, gate) in self.gates.drain(..) {
            gate.release();
        }
    }
}

/// One logged node call: the request number, its asound.h name, a decoded summary and errno.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FakeCall {
    pub command: u32,
    pub name: &'static str,
    pub detail: String,
    pub errno: Option<i32>,
}

#[derive(Default)]
pub(crate) struct CallLog {
    calls: VecDeque<FakeCall>,
    dropped: usize,
}

impl CallLog {
    pub(crate) fn push(&mut self, call: FakeCall) {
        if self.calls.len() == CALL_LOG_LIMIT {
            self.calls.pop_front();
            self.dropped += 1;
        }
        self.calls.push_back(call);
    }

    pub(crate) fn snapshot(&self) -> Vec<FakeCall> {
        self.calls.iter().cloned().collect()
    }

    pub(crate) fn dropped(&self) -> usize {
        self.dropped
    }

    pub(crate) fn clear(&mut self) {
        self.calls.clear();
        self.dropped = 0;
    }
}

pub(crate) fn errno(code: i32) -> io::Error {
    io::Error::from_raw_os_error(code)
}

/// Names of a call list, for compact sequence assertions.
pub fn call_names(calls: &[FakeCall]) -> Vec<&'static str> {
    calls.iter().map(|call| call.name).collect()
}
