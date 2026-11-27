//! Module: hex_toolkit.tests.verify_gtk.k02.support
//! Purpose: Share the gtk-k02 window phases, future waits and value printers.
//! Created: 2026-11-22
//! Architecture: The k02 probes place the window itself (not a child) in each phase, as
//! place_window does here: unrealized (new), mapped (shown), hidden (shown then hidden) and
//! destroyed (shown then destroyed). Native window members are async on the realized window's
//! adapter, so wait blocks on the scene context with a deadline. Values print the way the C
//! probes print them ("true", "null", enum nicks).

use crate::sweep::{Phase, Scene};
use hex_toolkit::window::Window;
use std::future::Future;
use std::time::Duration;

/// Deadline of one awaited native call.
pub const WAIT: Duration = Duration::from_secs(5);
/// Main-loop period after a phase change, as the probes' spin_ms(20).
pub const PHASE_SETTLE: Duration = Duration::from_millis(20);

/// Runs a future to completion on the scene context; panics only when the deadline passes.
pub fn wait<F: Future>(scene: &Scene, future: F) -> F::Output {
    scene
        .runtime()
        .context()
        .wait_future(future, WAIT)
        .expect("the native call finishes in time")
}

/// Drives a scene toplevel into the phase, as the probes' placed_window.
pub fn place_window(scene: &Scene, window: &Window, phase: Phase) {
    let widget = window.widget();
    if phase == Phase::Unrealized {
        return;
    }
    widget.show().unwrap();
    assert!(
        scene.settle_until(|| widget.get_mapped()),
        "the window maps"
    );
    match phase {
        Phase::Hidden => {
            widget.hide().unwrap();
            assert!(
                scene.settle_until(|| !widget.get_mapped()),
                "the window unmaps"
            );
        }
        Phase::Destroyed | Phase::OwnerDropped => widget.destroy(),
        _ => {}
    }
    scene.settle_for(PHASE_SETTLE);
}

pub fn flag(value: bool) -> String {
    value.to_string()
}

pub fn text<T: AsRef<str>>(value: Option<T>) -> String {
    value.map_or("null".to_owned(), |value| value.as_ref().to_owned())
}

pub fn present<T>(value: Option<T>, name: &str) -> String {
    if value.is_some() { name } else { "null" }.to_owned()
}

/// A failed read prints "error"; the probes never print it, so such a row always differs.
pub fn or_error<T, E>(value: Result<T, E>, show: impl FnOnce(T) -> String) -> String {
    value.map_or("error".to_owned(), show)
}
