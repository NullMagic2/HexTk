//! Module: hex_toolkit.tests.verify_gdk.g06.support
//! Purpose: Shared helpers of the gdk-g06 batch: child windows of every class, regions as pixel
//! sets, server SHAPE rectangles, server stacking order and window properties read back.
//! Created: 2026-11-21
//! Architecture: Builds on FakeSession and the g02/g03 helpers. Regions compare as sets of covered
//! pixels so rectangle banding never matters; server observations go through the session's own
//! connection (SHAPE rectangles, QueryTree) or xprop/xwininfo on the fake display.

use crate::fakes::{FakeSession, FakeX};
use hex_toolkit::gdk_window::{
    GdkNativeWindowType, GdkWindowAttr, GdkWindowParent, GdkWindowRegion, GdkWindowWindowClass,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::x11::{X11NativeDesktopOperation, X11NativeDesktopResult, X11ShapeKind};
use hex_toolkit::{GdkWindow, GdkWindowDisplay};
use std::collections::BTreeSet;

/// One rectangle as (x, y, width, height) in window pixels.
pub type Rect = (i64, i64, u32, u32);

pub fn windows(session: &FakeSession) -> GdkWindowDisplay {
    GdkWindowDisplay::from_native(&session.display).expect("window registry")
}

/// A new window of the given class and type inside a parent window (None: the default root).
pub fn window_in(
    session: &FakeSession,
    parent: Option<&GdkWindow>,
    class: GdkWindowWindowClass,
    window_type: GdkNativeWindowType,
    area: Rect,
) -> GdkWindow {
    let attributes = GdkWindowAttr {
        x: Some(area.0 as i32),
        y: Some(area.1 as i32),
        width: area.2 as i32,
        height: area.3 as i32,
        wclass: class,
        window_type,
        ..GdkWindowAttr::default()
    };
    let parent = parent.map(|parent| GdkWindowParent::Window(parent.clone()));
    session
        .run(GdkWindow::new(
            &windows(session),
            parent.as_ref(),
            &attributes,
        ))
        .expect("window is created")
}

/// An unmapped input-output child window.
pub fn child(session: &FakeSession, parent: &GdkWindow, area: Rect) -> GdkWindow {
    window_in(
        session,
        Some(parent),
        GdkWindowWindowClass::InputOutput,
        GdkNativeWindowType::Child,
        area,
    )
}

/// A mapped input-output child window, applied on the server.
pub fn shown_child(session: &FakeSession, parent: &GdkWindow, area: Rect) -> GdkWindow {
    let window = child(session, parent, area);
    session.run(window.show()).expect("child shows");
    session.run(session.display.sync()).expect("server maps");
    window
}

pub fn rect(area: Rect) -> PixelRect {
    PixelRect::new(area.0, area.1, area.2, area.3).expect("rectangle")
}

pub fn region(areas: &[Rect]) -> GdkWindowRegion {
    GdkWindowRegion::new(areas.iter().map(|area| rect(*area)))
}

/// The pixels a list of rectangles covers.
pub fn pixels_of(areas: &[Rect]) -> BTreeSet<(i64, i64)> {
    let mut pixels = BTreeSet::new();
    for (x, y, width, height) in areas {
        for py in *y..*y + i64::from(*height) {
            for px in *x..*x + i64::from(*width) {
                pixels.insert((px, py));
            }
        }
    }
    pixels
}

pub fn pixels(region: &GdkWindowRegion) -> BTreeSet<(i64, i64)> {
    let areas: Vec<Rect> = region
        .rectangles()
        .iter()
        .map(|area| (area.x(), area.y(), area.width(), area.height()))
        .collect();
    pixels_of(&areas)
}

/// Asserts that a region covers exactly the given rectangles, whatever its banding.
pub fn assert_covers(region: &GdkWindowRegion, expected: &[Rect], what: &str) {
    assert_eq!(
        pixels(region),
        pixels_of(expected),
        "{what}: got {:?}",
        region.rectangles()
    );
}

/// The window's SHAPE rectangles of one kind as the server reports them.
pub fn server_shape(session: &FakeSession, window: &GdkWindow, kind: X11ShapeKind) -> Vec<Rect> {
    let peer = session
        .run(window.get_geometry())
        .expect("geometry")
        .native
        .window;
    let operation = X11NativeDesktopOperation::ShapeRectangles { window: peer, kind };
    match session.run(session.display.native_operation(operation)) {
        Ok(X11NativeDesktopResult::ShapeRectangles(rectangles)) => rectangles
            .into_iter()
            .map(|area| (area.x(), area.y(), area.width(), area.height()))
            .collect(),
        other => panic!("shape rectangles: {:?}", other.err()),
    }
}

pub fn assert_server_shape(
    session: &FakeSession,
    window: &GdkWindow,
    kind: X11ShapeKind,
    expected: &[Rect],
) {
    let shape = server_shape(session, window, kind);
    assert_eq!(
        pixels_of(&shape),
        pixels_of(expected),
        "{kind:?} shape on the server: {shape:?}"
    );
}

/// The parent's native children on the server, bottom first, without the toplevel's
/// _NET_WM_USER_TIME_WINDOW (GTK's focus window is a server child too).
pub fn server_stack(session: &FakeSession, parent: &GdkWindow) -> Vec<u32> {
    let user_time = session
        .run(parent.read_native_property(b"_NET_WM_USER_TIME_WINDOW"))
        .ok()
        .flatten()
        .and_then(|reply| reply.data)
        .and_then(|data| data.encoded().first_chunk::<4>().copied())
        .map(u32::from_le_bytes);
    session
        .run(parent.tree())
        .expect("tree query")
        .children
        .iter()
        .map(|child| child.id())
        .filter(|id| Some(*id) != user_time)
        .collect()
}

/// Logical children of a window, topmost first, as native ids.
pub fn logical_children(session: &FakeSession, parent: &GdkWindow) -> Vec<u32> {
    session
        .run(parent.peek_children())
        .expect("children")
        .iter()
        .map(|child| child.native_window().id())
        .collect()
}

pub fn ids(windows: &[&GdkWindow]) -> Vec<u32> {
    windows
        .iter()
        .map(|window| window.native_window().id())
        .collect()
}

/// One property of a window as xprop prints it.
pub fn xprop(fake: &FakeX, window: &GdkWindow, property: &str) -> String {
    let id = format!("{:#x}", window.native_window().id());
    fake.tool_ok("xprop", &["-id", &id, property])
}

/// Whether the server reports the window viewable (xwininfo map state).
pub fn server_map_state(fake: &FakeX, window: &GdkWindow) -> String {
    let id = format!("{:#x}", window.native_window().id());
    let info = fake.tool_ok("xwininfo", &["-id", &id]);
    info.lines()
        .find_map(|line| line.trim().strip_prefix("Map State: "))
        .unwrap_or_default()
        .to_owned()
}
