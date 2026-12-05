//! Module: hex_toolkit.tests.verify_gtk.s04.support
//! Purpose: Share the gtk3-s04 probe rows, display closer and log of the cell, combo box, app
//! chooser, chooser and printing sweeps of round 3.
//! Created: 2026-12-01
//! Architecture: Rows are "group|state|step|value" (V/probes/gtk3-s04/*.c). Closer closes every
//! display of a scene's runtime when dropped (s02 lesson: leaked connections exhaust the shared
//! Xvfb); declare it right after the scene. Log collects handler entries as "[a,b]" strings.

use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::application::ApplicationRuntime;
use std::cell::RefCell;
use std::rc::Rc;

/// The key fields of every gtk3-s04 probe row: group, state and step.
pub const KEY_FIELDS: usize = 3;

pub struct Closer(ApplicationRuntime);

impl Closer {
    pub fn new(scene: &Scene) -> Self {
        Self(scene.runtime().clone())
    }
}

impl Drop for Closer {
    fn drop(&mut self) {
        for display in self.0.display_manager().list_displays() {
            display.close();
        }
    }
}

/// Handler entries in emission order, taken as the probes print them.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub fn push(&self, entry: impl Into<String>) {
        self.0.borrow_mut().push(entry.into());
    }

    pub fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

/// Probe rows checked by group, state and step; one failing row does not hide the others.
pub struct Rows<'a> {
    pub sweep: &'a mut Sweep,
    pub table: &'a ProbeTable,
}

impl Rows<'_> {
    pub fn check(&mut self, group: &str, state: &str, step: &str, got: impl Into<String>) {
        let key = format!("{group}|{state}|{step}");
        let want = self.table.want(&key).to_owned();
        self.sweep.check(&key, "probe", got.into(), want);
    }

    /// A row where HexTk differs by a named design rule: compares with the named value instead.
    pub fn check_named(&mut self, group: &str, state: &str, step: &str, got: &str, named: &str) {
        let key = format!("{group}|{state}|{step}");
        let _ = self.table.want(&key);
        self.sweep.check(&key, "named", got, named);
    }
}
