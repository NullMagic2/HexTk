//! Nested native X11 error-trap intervals on a single connection.

use super::{X11Connection, X11Error, X11RequestError, X11ServerMessage};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use std::sync::{Arc, Mutex, Weak};

const WIRE_SEQUENCE_MODULUS: u64 = u16::MAX as u64 + 1;
const MAX_TRAPPED_REQUESTS: u64 = WIRE_SEQUENCE_MODULUS - 2;

fn invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct X11ErrorTrapSnapshot {
    pub start_sequence: Option<u64>,
    pub end_sequence: Option<u64>,
    pub error_code: u8,
    pub last_error: Option<X11RequestError>,
    pub active: bool,
    pub processed: bool,
}

struct TrapShared { connection: Mutex<Option<OwnerId>>, snapshot: Mutex<X11ErrorTrapSnapshot> }

#[derive(Clone)]
pub struct X11ErrorTrapStatus(Arc<TrapShared>);
impl std::fmt::Debug for X11ErrorTrapStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_tuple("X11ErrorTrapStatus").field(&self.snapshot()).finish() }
}
impl Default for X11ErrorTrapStatus { fn default() -> Self { Self::new() } }
impl X11ErrorTrapStatus {
    pub fn new() -> Self { Self(Arc::new(TrapShared { connection: Mutex::new(None), snapshot: Mutex::new(X11ErrorTrapSnapshot::default()) })) }
    pub fn snapshot(&self) -> X11ErrorTrapSnapshot { *self.0.snapshot.lock().expect("error trap snapshot poisoned") }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11ErrorTrapAction { Push, Pop, PopIgnored }

pub(super) struct TrapRecord { shared: Weak<TrapShared>, snapshot: X11ErrorTrapSnapshot }
impl TrapRecord {
    fn publish(&self) { if let Some(s) = self.shared.upgrade() { *s.snapshot.lock().expect("error trap snapshot poisoned") = self.snapshot; } }
    fn is(&self, status: &X11ErrorTrapStatus) -> bool { Weak::as_ptr(&self.shared) == Arc::as_ptr(&status.0) }
}

impl X11Connection {
    pub(super) fn trap_request_budget(&self, sequence: u64) -> Result<(), X11Error> {
        if !self.error_traps.is_empty() && sequence.saturating_sub(self.error_trap_processed) > MAX_TRAPPED_REQUESTS + u64::from(self.error_trap_barrier) {
            return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, "x11: limit: error trap outstanding requests; pop or synchronize"));
        }
        Ok(())
    }

    fn retire_abandoned_error_traps(&mut self) {
        let end = self.sequence + 1;
        for t in &mut self.error_traps {
            if t.snapshot.active && t.shared.strong_count() == 0 { t.snapshot.active = false; t.snapshot.end_sequence = Some(end); }
        }
        self.prune_error_traps();
    }

    fn prune_error_traps(&mut self) {
        let processed = self.error_trap_processed;
        self.error_traps.retain_mut(|t| {
            let done = t.snapshot.end_sequence.is_some_and(|e| e.saturating_sub(1) <= processed);
            if done { t.snapshot.processed = true; t.publish(); }
            !done
        });
    }

    pub(super) fn observe_error_traps(&mut self, message: &X11ServerMessage) {
        let wire = match message {
            X11ServerMessage::Reply(r) => r.sequence,
            X11ServerMessage::Error(_) if self.error_traps.is_empty() => return,
            X11ServerMessage::Error(e) => e.sequence,
            X11ServerMessage::Event(_) => return,
        };
        let mut seq = (self.sequence & !(u16::MAX as u64)) | u64::from(wire);
        if seq > self.sequence {
            let Some(prev) = seq.checked_sub(WIRE_SEQUENCE_MODULUS) else { return; };
            seq = prev;
        }
        self.error_trap_processed = self.error_trap_processed.max(seq);
        if let X11ServerMessage::Error(err) = message {
            if let Some(t) = self.error_traps.iter_mut().rev().find(|t| {
                t.snapshot.start_sequence.is_some_and(|s| s <= seq) && t.snapshot.end_sequence.is_none_or(|e| seq < e)
            }) {
                t.snapshot.error_code = err.code;
                t.snapshot.last_error = Some(*err);
                t.publish();
            }
        }
        self.prune_error_traps();
    }

    fn drain_error_trap_barriers(&mut self) -> Result<(), X11Error> {
        while self.error_trap_processed < self.sequence {
            let b = self.synchronize()?;
            self.error_trap_processed = self.error_trap_processed.max(b.request.sequence);
            self.prune_error_traps();
        }
        Ok(())
    }

    pub fn error_trap(&mut self, status: &X11ErrorTrapStatus, action: X11ErrorTrapAction) -> Result<u8, X11Error> {
        {
            let mut conn = status.0.connection.lock().expect("error trap owner poisoned");
            if conn.is_some_and(|o| o != self.owner) { return Err(invalid("foreign error trap")); }
            *conn = Some(self.owner);
        }
        if self.is_closed() { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "x11: closed")); }
        self.retire_abandoned_error_traps();
        let before = status.snapshot();
        if action == X11ErrorTrapAction::Push {
            if before.start_sequence.is_some() { return Err(invalid("error trap already pushed")); }
            self.drain_error_trap_barriers()?;
            let rec = TrapRecord {
                shared: Arc::downgrade(&status.0),
                snapshot: X11ErrorTrapSnapshot { start_sequence: Some(self.sequence + 1), active: true, ..X11ErrorTrapSnapshot::default() },
            };
            rec.publish();
            self.error_traps.push(rec);
            return Ok(0);
        }
        match self.error_traps.iter().rposition(|t| t.snapshot.active) {
            Some(i) if self.error_traps[i].is(status) => {}
            _ if before.start_sequence.is_none() => return Ok(0),
            Some(_) => return Err(invalid("error trap pop order")),
            None => return Err(invalid("error trap not active")),
        }
        if action == X11ErrorTrapAction::Pop { self.drain_error_trap_barriers()?; }
        let end = self.sequence + 1;
        let idx = self.error_traps.iter().rposition(|t| t.snapshot.active)
            .filter(|&i| self.error_traps[i].is(status)).ok_or_else(|| invalid("error trap pop order changed"))?;
        let trap = &mut self.error_traps[idx];
        trap.snapshot.end_sequence = Some(end);
        trap.snapshot.active = false;
        let code = trap.snapshot.error_code;
        trap.publish();
        self.prune_error_traps();
        Ok(if action == X11ErrorTrapAction::Pop { code } else { 0 })
    }
}
