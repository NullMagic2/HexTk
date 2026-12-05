//! Module: hex_toolkit.tests.verify_gtk.s06.support
//! Purpose: Share the display closer, handler log and probe row checker of the gtk3-s06 sweeps
//! (round-3 leftovers: widget core, containers, embedding, input methods, completion, cells).
//! Created: 2026-12-01
//! Architecture: Closer closes every display of a scene's runtime when dropped (s02 lesson:
//! leaked X connections exhaust the shared Xvfb); declare it right after the scene. Log collects
//! handler entries as the probes print them ("[a,b]"). Rows compares one probe key per check.

use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::application::ApplicationRuntime;
use std::cell::RefCell;
use std::rc::Rc;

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
}

/// Probe rows checked by key; one failing row does not hide the others.
pub struct Rows<'a> {
    pub sweep: &'a mut Sweep,
    pub table: &'a ProbeTable,
}

impl Rows<'_> {
    pub fn check(&mut self, key: &str, got: impl Into<String>) {
        let want = self.table.want(key).to_owned();
        self.sweep.check(key, "probe", got.into(), want);
    }

    /// A row where HexTk differs by a named design rule: compared with the named value.
    pub fn check_named(&mut self, key: &str, got: impl Into<String>, named: &str) {
        let _ = self.table.want(key);
        self.sweep.check(key, "named", got.into(), named.to_owned());
    }
}
