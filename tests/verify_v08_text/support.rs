//! Module: hex_toolkit.tests.verify_v08_text.support
//! Purpose: Share the ordered event log that signal-order scenarios record into.
//! Created: 2026-11-13
//! Architecture: Handlers clone the log and push event names; tests compare complete sequences.

use std::cell::RefCell;
use std::rc::Rc;

/// Ordered event names recorded by signal handlers.
#[derive(Clone, Default)]
pub struct EventLog(Rc<RefCell<Vec<String>>>);

impl EventLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, event: impl Into<String>) {
        self.0.borrow_mut().push(event.into());
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.0.borrow().clone()
    }
}
