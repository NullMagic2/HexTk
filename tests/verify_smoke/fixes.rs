//! Module: hex_toolkit.tests.verify_smoke.fixes
//! Purpose: Share geometry and native input helpers of the open-bug regression groups.
//! Created: 2026-11-17
//! Architecture: Each fixed group owns one smoke_fix_<group> module under fixes/; this module
//! holds the request and allocation checks, XTEST input through xdotool, press counting and
//! window ownership lookups those groups reuse with the shared fixture.

use hex_toolkit::gdk_event::GdkEventType;
use hex_toolkit::gdk_window::GdkWindow;
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::widget::{WeakWidgetState, WidgetState};
use hex_toolkit::widget_layout::WidgetAxisSize;
use std::cell::Cell;
use std::rc::Rc;

/// A widget's width and height requests (gtk_widget_get_preferred_width and _height).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub width: WidgetAxisSize,
    pub height: WidgetAxisSize,
}

impl Request {
    pub fn of(widget: &WidgetState) -> Self {
        Self {
            width: widget.get_preferred_width().expect("width request"),
            height: widget.get_preferred_height().expect("height request"),
        }
    }

    pub fn is_non_zero(&self) -> bool {
        self.width.minimum > 0 && self.height.minimum > 0
    }
}

/// Asserts a non-empty child allocation lies inside the parent allocation.
pub fn assert_allocated_inside(child: &WidgetState, parent: &WidgetState) {
    let inner = child.allocation();
    let outer = parent.allocation();
    assert!(
        inner.width > 0 && inner.height > 0,
        "child is allocated: {inner:?}"
    );
    assert!(
        contains(outer, inner),
        "child {inner:?} lies inside {outer:?}"
    );
}

fn contains(outer: GdkRectangle, inner: GdkRectangle) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

/// Runs xdotool (XTEST input on the xvfb-run display) and asserts it succeeded.
pub fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

/// Counts button presses the widget's event signal sees, as target or while bubbling.
pub fn press_counter(widget: &WidgetState) -> Rc<Cell<u32>> {
    let presses = Rc::new(Cell::new(0));
    let count = presses.clone();
    widget
        .connect_event(move |event| {
            if event.event.get_event_type() == GdkEventType::ButtonPress {
                count.set(count.get() + 1);
            }
            false
        })
        .unwrap();
    presses
}

/// The name of the widget owning a native window (its user data), if it is still alive.
pub fn owner_name(window: &GdkWindow) -> Option<String> {
    let owner = window
        .get_user_data()?
        .downcast::<WeakWidgetState>()
        .ok()?
        .upgrade()?;
    Some(owner.get_name().to_string())
}
