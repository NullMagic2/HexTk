//! Module: hex_toolkit.tests.verify_gtk.gm.support
//! Purpose: Close the X connections a gtk-missing test opened, and record ordered event logs.
//! Created: 2026-12-01
//! Architecture: Closer is the gtk3-s02 helper (tests/verify_gtk/s02/support.rs): it closes every
//! display of a scene's runtime when dropped (declare it right after the scene), so verify_gtk
//! stays under the shared xvfb-run client limit. Log keeps entries in order and prints them as
//! the probes do, "[a,b]".

use crate::sweep::Scene;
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

#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub fn push(&self, entry: impl Into<String>) {
        self.0.borrow_mut().push(entry.into());
    }

    /// How many entries were recorded since the last take.
    pub fn peek(&self) -> usize {
        self.0.borrow().len()
    }

    /// The entries since the last take, as "[a,b]".
    pub fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

/// Keeps the entries of a probe log "[a,b]" that the filter accepts, in order.
pub fn filtered(log: &str, keep: impl Fn(&str) -> bool) -> String {
    let inner = log.trim_start_matches('[').trim_end_matches(']');
    let kept: Vec<&str> = inner
        .split(',')
        .filter(|entry| !entry.is_empty() && keep(entry))
        .collect();
    format!("[{}]", kept.join(","))
}
