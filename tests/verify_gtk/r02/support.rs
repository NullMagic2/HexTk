//! Module: hex_toolkit.tests.verify_gtk.r02.support
//! Purpose: Share the gtk2-r02 window states (toplevel and popup, five phases), the native
//! adapter reads and the probe value printers.
//! Created: 2026-11-26
//! Architecture: The r02 probes place a fresh window of a type in one state as
//! V/probes/gtk2-r02/window_reads.c does: unrealized (new), mapped (shown), hidden (shown then
//! hidden), destroyed (shown then destroyed) and destroyed-early (destroyed before any realize).
//! Popups get a 100x80 size request like the probes' popups. Native members wait on the scene
//! context with the k02 deadline.

use crate::gtk_k02_support::wait;
use crate::sweep::Scene;
use hex_toolkit::window::{Window, WindowNative, WindowType};
use std::future::Future;
use std::time::Duration;

/// The probes' spin_ms(20) after each phase change.
pub const STATE_SETTLE: Duration = Duration::from_millis(20);
pub const WIDTH: i32 = 100;
pub const HEIGHT: i32 = 80;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowState {
    Unrealized,
    Mapped,
    Hidden,
    Destroyed,
    DestroyedEarly,
}

impl WindowState {
    pub const ALL: [WindowState; 5] = [
        WindowState::Unrealized,
        WindowState::Mapped,
        WindowState::Hidden,
        WindowState::Destroyed,
        WindowState::DestroyedEarly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WindowState::Unrealized => "unrealized",
            WindowState::Mapped => "mapped",
            WindowState::Hidden => "hidden",
            WindowState::Destroyed => "destroyed",
            WindowState::DestroyedEarly => "destroyed-early",
        }
    }

    pub fn destroyed(self) -> bool {
        matches!(self, WindowState::Destroyed | WindowState::DestroyedEarly)
    }
}

pub fn type_label(window_type: WindowType) -> &'static str {
    match window_type {
        WindowType::Toplevel => "toplevel",
        WindowType::Popup => "popup",
    }
}

/// A fresh scene window of the type, sized like the probes' windows.
pub fn new_window(scene: &Scene, window_type: WindowType) -> Window {
    let environment = scene.runtime().window_environment();
    let window = Window::with_type_environment(window_type, &environment).unwrap();
    window.set_default_size(WIDTH, HEIGHT).unwrap();
    if window_type == WindowType::Popup {
        window.widget().set_size_request(WIDTH, HEIGHT).unwrap();
    }
    crate::fixture::bind_text_services(&window.widget());
    window
}

/// Drives the window into the state, as the probes' placed().
pub fn place(scene: &Scene, window: &Window, state: WindowState) {
    let widget = window.widget();
    match state {
        WindowState::Unrealized => return,
        WindowState::DestroyedEarly => {
            widget.destroy();
            return;
        }
        _ => {}
    }
    widget.show().unwrap();
    let mapped = scene.settle_until(|| widget.get_mapped());
    assert!(mapped, "the window maps: {:?}", window.take_native_error());
    scene.settle_for(STATE_SETTLE);
    match state {
        WindowState::Hidden => {
            widget.hide().unwrap();
            assert!(
                scene.settle_until(|| !widget.get_mapped()),
                "the window unmaps"
            );
        }
        WindowState::Destroyed => widget.destroy(),
        _ => {}
    }
    scene.settle_for(STATE_SETTLE);
}

/// Runs a native read on the window's adapter; "error" without an adapter or on failure.
pub fn native_read<F, T>(
    scene: &Scene,
    window: &Window,
    read: impl FnOnce(WindowNative) -> F,
    show: impl FnOnce(T) -> String,
) -> String
where
    F: Future<Output = Result<T, hex_toolkit::window::WindowNativeError>>,
{
    match window.native_adapter() {
        Some(native) => wait(scene, read(native)).map_or("error".to_owned(), show),
        None => "error".to_owned(),
    }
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

/// The named rows of a constant table: the row's replacement value, if listed.
pub fn named<'a>(rows: &'a [(&str, &str)], member: &str) -> Option<&'a str> {
    rows.iter()
        .find(|(name, _)| *name == member)
        .map(|(_, value)| *value)
}

/// An enum's Debug name in GTK's nick form: "NorthWest" prints "north-west".
pub fn nick(value: impl std::fmt::Debug) -> String {
    let mut out = String::new();
    for (index, character) in format!("{value:?}").chars().enumerate() {
        if character.is_ascii_uppercase() {
            if index > 0 {
                out.push('-');
            }
            out.push(character.to_ascii_lowercase());
        } else {
            out.push(character);
        }
    }
    out
}

/// A transparent square image of the side, as the probes' gdk_pixbuf_new.
pub fn pixels(side: u32) -> std::sync::Arc<hex_toolkit::image::ImagePixels> {
    use hex_toolkit::surface::{CpuSurface, RgbaPixel};
    let clear = RgbaPixel {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 0,
    };
    let dimensions = hex_toolkit::geometry::PixelDimensions::new(side, side).unwrap();
    std::sync::Arc::new(hex_toolkit::image::ImagePixels::new(
        CpuSurface::new(dimensions, clear).unwrap(),
        hex_toolkit::color::RgbProfile::Srgb,
    ))
}

/// The 16x16 PNG fixture beside the round-1 tests (V/probes/gtk2-r02/data/icon16.png).
pub const ICON_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/verify_gtk/k02/data/icon16.png"
);

/// Gives the widget a unique name (before any notify recording starts) and returns it, so
/// identity checks later read names without writing them.
pub fn tag(widget: &hex_toolkit::widget::WidgetState) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!("r02-tag-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    widget.set_name(Some(&name)).expect("widget takes a name");
    name
}

/// Whether the candidate carries the tag (a read only).
pub fn tagged(candidate: &hex_toolkit::widget::WidgetState, tag: &str) -> bool {
    &*candidate.get_name() == tag
}
