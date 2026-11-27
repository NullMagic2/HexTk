//! Module: hex_toolkit.tests.verify_gtk.k10.support
//! Purpose: Share the gtk-k10 menu environment, signal recorder and state printers of the menu,
//! popover, toolbar and accelerator sweeps.
//! Created: 2026-11-23
//! Architecture: The probes (V/probes/gtk-k10/*.c) print "key|key|values" rows with the
//! k09 log ("n:<property>" notify names and plain signal names in emission order). Menus made
//! here join the scene's window environment, so popups realize on the runner's Xvfb display.

use crate::gtk_k08_support::Log;
use crate::sweep::Scene;
use hex_toolkit::menu::MenuEnvironment;

/// The key fields of the gtk-k10 probe rows.
pub const KEY_FIELDS: usize = 2;

/// A menu environment bound to the scene's window environment.
pub fn menus(scene: &Scene) -> MenuEnvironment {
    let menus = MenuEnvironment::default();
    menus.set_window_environment(&scene.runtime().window_environment());
    menus
}

/// A callback that records one fixed name in the log.
pub fn note<T: ?Sized>(log: &Log, name: &'static str) -> impl Fn(&T) + 'static {
    let log = log.clone();
    move |_| log.push(name)
}

pub fn text(value: Option<&str>) -> String {
    value.unwrap_or("null").to_owned()
}
