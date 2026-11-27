//! Module: hex_toolkit.tests.verify_gdk.g05.moves
//! Purpose: Prove window-manager driven geometry: begin_move_drag and begin_resize_drag (and the
//! per-device forms) through _NET_WM_MOVERESIZE and through GDK's emulation without a WM,
//! frame extents, focus through _NET_ACTIVE_WINDOW, fullscreen modes across two monitors and
//! the window frame clock across window-manager reparenting.
//! Created: 2026-11-21
//! Architecture: Pointer input is xdotool (XTEST) on the fake server. GTK facts (V/probes/g05,
//! 3.24.52, same xfwm4): drags follow the pointer delta, frames grow the client by 5/5/29/5,
//! focus moves _NET_ACTIVE_WINDOW and FOCUSED, all-monitors fullscreen spans both monitors.

use crate::fakes::{FakeMonitor, FakeSession, FakeX, FakeXOptions};
use crate::gdk_g05_support::*;
use hex_toolkit::GdkWindow;
use hex_toolkit::GdkWindowDisplay;
use hex_toolkit::gdk_window::{
    GDK_WINDOW_STATE_FOCUSED, GDK_WINDOW_STATE_FULLSCREEN, GdkFullscreenMode, GdkNativeWindowType,
    GdkWindowAttr, GdkWindowError, GdkWindowParent,
};
use hex_toolkit::x11::{X11FocusTime, X11ResizeEdge};

const WIDTH: i32 = 120;
const HEIGHT: i32 = 90;
const BUTTON: u8 = 1;

fn now() -> X11FocusTime {
    X11FocusTime::current_time()
}

fn press_at(fake: &FakeX, x: i32, y: i32) {
    fake.tool_ok(
        "xdotool",
        &[
            "mousemove",
            &x.to_string(),
            &y.to_string(),
            "mousedown",
            "1",
        ],
    );
}

fn move_to(fake: &FakeX, x: i32, y: i32) {
    fake.tool_ok("xdotool", &["mousemove", &x.to_string(), &y.to_string()]);
}

fn release_at(fake: &FakeX, x: i32, y: i32) {
    fake.tool_ok(
        "xdotool",
        &["mousemove", &x.to_string(), &y.to_string(), "mouseup", "1"],
    );
}

fn child_of(session: &FakeSession, parent: &GdkWindow) -> GdkWindow {
    let windows = GdkWindowDisplay::from_native(&session.display).unwrap();
    let attributes = GdkWindowAttr {
        x: Some(3),
        y: Some(3),
        width: 10,
        height: 10,
        window_type: GdkNativeWindowType::Child,
        ..GdkWindowAttr::default()
    };
    let parent = GdkWindowParent::Window(parent.clone());
    session
        .run(GdkWindow::new(&windows, Some(&parent), &attributes))
        .unwrap()
}

#[test]
fn move_drags_hand_the_pointer_to_the_window_manager() {
    let scene = WmScene::start("move_drags_hand_the_pointer");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let (x, y) = origin(s, &window);
    press_at(&scene.fake, x + 10, y + 10);
    s.run(window.begin_move_drag(f64::from(x + 10), f64::from(y + 10), BUTTON, now()))
        .unwrap();
    move_to(&scene.fake, x + 60, y + 40);
    assert!(pump_while(s, WM_WAIT, || origin(s, &window) == (x + 50, y + 30)));
    release_at(&scene.fake, x + 110, y + 70);
    assert!(pump_while(s, WM_WAIT, || origin(s, &window) == (x + 100, y + 60)));
    assert_eq!(size(s, &window), (WIDTH, HEIGHT));
    // After the release the drag is over: the pointer moves alone.
    move_to(&scene.fake, x + 5, y + 5);
    pump_while(s, SETTLE, || false);
    assert_eq!(origin(s, &window), (x + 100, y + 60));
    // The per-device form with the core pointer behaves the same.
    let pointer = s.display.get_default_seat().unwrap().get_pointer().unwrap();
    let (x, y) = origin(s, &window);
    press_at(&scene.fake, x + 10, y + 10);
    s.run(window.begin_move_drag_for_device(
        &pointer,
        f64::from(x + 10),
        f64::from(y + 10),
        BUTTON,
        now(),
    ))
    .unwrap();
    release_at(&scene.fake, x - 30, y - 20);
    assert!(pump_while(s, WM_WAIT, || origin(s, &window) == (x - 40, y - 30)));
}

#[test]
fn resize_drags_grow_the_dragged_edges() {
    let scene = WmScene::start("resize_drags_grow");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let (x, y) = origin(s, &window);
    let (corner_x, corner_y) = (x + WIDTH - 2, y + HEIGHT - 2);
    press_at(&scene.fake, corner_x, corner_y);
    s.run(window.begin_resize_drag(
        X11ResizeEdge::SouthEast,
        BUTTON,
        f64::from(corner_x),
        f64::from(corner_y),
        now(),
    ))
    .unwrap();
    move_to(&scene.fake, corner_x + 20, corner_y + 15);
    release_at(&scene.fake, corner_x + 40, corner_y + 30);
    assert!(pump_while(s, WM_WAIT, || size(s, &window) == (WIDTH + 40, HEIGHT + 30)));
    assert_eq!(origin(s, &window), (x, y), "the north-west corner stays");
    // A west edge drag through the per-device form moves the left edge.
    let pointer = s.display.get_default_seat().unwrap().get_pointer().unwrap();
    let (width, height) = size(s, &window);
    press_at(&scene.fake, x + 1, y + height / 2);
    s.run(window.begin_resize_drag_for_device(
        &pointer,
        X11ResizeEdge::West,
        BUTTON,
        f64::from(x + 1),
        f64::from(y + height / 2),
        now(),
    ))
    .unwrap();
    release_at(&scene.fake, x - 19, y + height / 2);
    assert!(pump_while(s, WM_WAIT, || size(s, &window) == (width + 20, height)));
    assert_eq!(origin(s, &window), (x - 20, y));
}

#[test]
fn drags_refuse_child_windows_foreign_devices_and_destroyed_windows() {
    let scene = WmScene::start("drags_refuse");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let child = child_of(s, &window);
    let wrong = |result: Result<(), GdkWindowError>| {
        assert!(
            matches!(result, Err(GdkWindowError::WrongWindowType)),
            "{result:?}"
        );
    };
    wrong(s.run(child.begin_move_drag(1.0, 1.0, BUTTON, now())));
    wrong(s.run(child.begin_resize_drag(X11ResizeEdge::East, BUTTON, 1.0, 1.0, now())));
    let pointer = s.display.get_default_seat().unwrap().get_pointer().unwrap();
    wrong(s.run(child.begin_move_drag_for_device(&pointer, 1.0, 1.0, BUTTON, now())));
    wrong(s.run(child.begin_resize_drag_for_device(
        &pointer,
        X11ResizeEdge::East,
        BUTTON,
        1.0,
        1.0,
        now(),
    )));
    let other_fake = FakeX::plain();
    let other = FakeSession::open(&other_fake);
    let foreign = other
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert!(matches!(
        s.run(window.begin_move_drag_for_device(&foreign, 1.0, 1.0, BUTTON, now())),
        Err(GdkWindowError::WrongDisplay)
    ));
    assert!(matches!(
        s.run(window.begin_resize_drag_for_device(
            &foreign,
            X11ResizeEdge::North,
            BUTTON,
            1.0,
            1.0,
            now()
        )),
        Err(GdkWindowError::WrongDisplay)
    ));
    // Coordinates beyond the X11 range are refused before anything is sent.
    assert!(matches!(
        s.run(window.begin_move_drag(1.0e10, 0.0, BUTTON, now())),
        Err(GdkWindowError::CoordinateRange)
    ));
    s.run(window.destroy()).unwrap();
    let gone = |result: Result<(), GdkWindowError>| {
        assert!(
            matches!(result, Err(GdkWindowError::Destroyed)),
            "{result:?}"
        );
    };
    gone(s.run(window.begin_move_drag(1.0, 1.0, BUTTON, now())));
    gone(s.run(window.begin_resize_drag(X11ResizeEdge::South, BUTTON, 1.0, 1.0, now())));
    gone(s.run(window.begin_move_drag_for_device(&pointer, 1.0, 1.0, BUTTON, now())));
    gone(s.run(window.begin_resize_drag_for_device(
        &pointer,
        X11ResizeEdge::South,
        BUTTON,
        1.0,
        1.0,
        now(),
    )));
}

// GDK's emulation (no _NET_WM_MOVERESIZE) on a core-event session: the button press grabbed
// the pointer for this client with a core grab, which the emulation's pointer grab replaces.
#[test]
fn without_a_window_manager_gdk_emulates_the_drags() {
    let fake = FakeX::plain();
    let session = FakeSession::open_core(&fake);
    emulated_drags(&fake, &session);
}

#[test]
fn without_a_window_manager_gdk_emulates_drags_after_an_xi2_press() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    emulated_drags(&fake, &session);
}

// GDK takes any device for the per-device forms: the emulation grabs that device's seat
// pointer (create_moveresize_window), so a keyboard of the default seat drags as well.
#[test]
fn an_emulated_drag_for_a_keyboard_grabs_its_seat_pointer() {
    let fake = FakeX::plain();
    let s = &FakeSession::open(&fake);
    let keyboard = s
        .display
        .get_default_seat()
        .unwrap()
        .get_keyboard()
        .unwrap();
    let window = crate::gdk_g02_support::shown_toplevel(s, 50, 60, WIDTH, HEIGHT);
    press_at(&fake, 60, 70);
    s.run(window.begin_move_drag_for_device(&keyboard, 60.0, 70.0, BUTTON, now()))
        .unwrap();
    release_at(&fake, 100, 90);
    assert!(pump_while(s, WM_WAIT, || origin(s, &window) == (90, 80)));
}

fn emulated_drags(fake: &FakeX, session: &FakeSession) {
    let s = session;
    let window = crate::gdk_g02_support::shown_toplevel(s, 50, 60, WIDTH, HEIGHT);
    assert_eq!(origin(s, &window), (50, 60));
    press_at(fake, 60, 70);
    s.run(window.begin_move_drag(60.0, 70.0, BUTTON, now()))
        .unwrap();
    move_to(fake, 90, 95);
    assert!(pump_while(s, WM_WAIT, || origin(s, &window) == (80, 85)));
    release_at(fake, 100, 100);
    assert!(pump_while(s, WM_WAIT, || origin(s, &window) == (90, 90)));
    move_to(fake, 200, 200);
    pump_while(s, SETTLE, || false);
    assert_eq!(origin(s, &window), (90, 90), "the release ended the drag");
    // An emulated south-east resize follows the pointer from the corner.
    let (x, y) = (90 + WIDTH - 1, 90 + HEIGHT - 1);
    press_at(fake, x, y);
    s.run(window.begin_resize_drag(
        X11ResizeEdge::SouthEast,
        BUTTON,
        f64::from(x),
        f64::from(y),
        now(),
    ))
    .unwrap();
    release_at(fake, x + 30, y + 10);
    assert!(pump_while(s, WM_WAIT, || size(s, &window) == (WIDTH + 30, HEIGHT + 10)));
    assert_eq!(origin(s, &window), (90, 90));
}

#[test]
fn frame_extents_grow_the_client_area_by_the_window_manager_frame() {
    let scene = WmScene::start("frame_extents_grow");
    let s = &scene.session;
    let hidden = s.toplevel(20, 30, WIDTH, HEIGHT);
    let frame = s.run(hidden.get_frame_extents()).unwrap();
    assert_eq!(
        (frame.x, frame.y, frame.width, frame.height),
        (20.0, 30.0, 120.0, 90.0),
        "unmanaged: the window itself"
    );
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let (x, y) = origin(s, &window);
    let [left, right, top, bottom] = FRAME;
    let expected = (
        f64::from(x - left),
        f64::from(y - top),
        f64::from(WIDTH + left + right),
        f64::from(HEIGHT + top + bottom),
    );
    let frame = s.run(window.get_frame_extents()).unwrap();
    assert_eq!((frame.x, frame.y, frame.width, frame.height), expected);
    assert_eq!(
        s.run(window.get_root_origin()).unwrap(),
        (expected.0, expected.1)
    );
    // A child reports its toplevel's frame.
    let child = child_of(s, &window);
    let frame = s.run(child.get_frame_extents()).unwrap();
    assert_eq!((frame.x, frame.y, frame.width, frame.height), expected);
    // Without _NET_FRAME_EXTENTS the outermost ancestor below the root is the frame.
    scene.fake.tool_ok(
        "xprop",
        &[
            "-id",
            &window.native_window().id().to_string(),
            "-remove",
            "_NET_FRAME_EXTENTS",
        ],
    );
    let frame = s.run(window.get_frame_extents()).unwrap();
    assert_eq!((frame.x, frame.y, frame.width, frame.height), expected);
    s.run(window.destroy()).unwrap();
    assert!(s.run(window.get_frame_extents()).is_err());
    assert!(s.run(window.get_root_origin()).is_err());
}

#[test]
fn focus_asks_the_window_manager_to_activate_the_window() {
    let scene = WmScene::start("focus_asks_the_window_manager");
    let s = &scene.session;
    let first = scene.managed(20, 30, 100, 80);
    let second = scene.managed(300, 200, 100, 80);
    assert!(pump_while(s, WM_WAIT, || active_window(&scene) == id(&second)));
    assert!(wait_flags(
        s,
        &second,
        GDK_WINDOW_STATE_FOCUSED,
        GDK_WINDOW_STATE_FOCUSED
    ));
    let mut log = EventLog::default();
    s.run(first.focus(now())).unwrap();
    let focused =
        |window: &GdkWindow| window.get_cached_state_flags() & GDK_WINDOW_STATE_FOCUSED != 0;
    assert!(log.until(s, |_| active_window(&scene) == id(&first)
        && focused(&first)
        && !focused(&second)));
    assert!(s.run(first.has_toplevel_focus()).unwrap());
    assert!(
        log.states(&first)
            .iter()
            .any(|(new, changed)| changed & new & GDK_WINDOW_STATE_FOCUSED != 0)
    );
    assert!(
        log.states(&second)
            .iter()
            .any(|(new, changed)| changed & GDK_WINDOW_STATE_FOCUSED != 0
                && new & GDK_WINDOW_STATE_FOCUSED == 0)
    );
    // Focusing the focused window again is harmless.
    s.run(first.focus(now())).unwrap();
    pump_while(s, SETTLE, || false);
    assert_eq!(active_window(&scene), id(&first));
    // A hidden window cannot be activated; nothing changes.
    let hidden = s.toplevel(0, 0, 30, 30);
    s.run(hidden.focus(now())).unwrap();
    pump_while(s, SETTLE, || false);
    assert_eq!(active_window(&scene), id(&first));
    s.run(second.focus(now())).unwrap();
    assert!(pump_while(s, WM_WAIT, || active_window(&scene) == id(&second)));
    assert!(wait_flags(s, &first, GDK_WINDOW_STATE_FOCUSED, 0));
}

#[test]
fn without_a_window_manager_focus_raises_and_sets_the_input_focus() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let s = &session;
    let lower = crate::gdk_g02_support::shown_toplevel(s, 0, 0, 60, 60);
    let upper = crate::gdk_g02_support::shown_toplevel(s, 20, 20, 60, 60);
    s.run(upper.focus(now())).unwrap();
    assert!(s.run(upper.has_toplevel_focus()).unwrap());
    s.run(lower.focus(now())).unwrap();
    s.run(s.display.sync()).unwrap();
    assert!(s.run(lower.has_toplevel_focus()).unwrap());
    assert!(!s.run(upper.has_toplevel_focus()).unwrap());
    // Raised: the lower window is now on top where they overlap.
    let stacking = fake.tool_ok("xwininfo", &["-root", "-children"]);
    let position =
        |window: &GdkWindow| stacking.find(&format!("{:#x}", window.native_window().id()));
    assert!(position(&lower) < position(&upper), "top first: {stacking}");
    // An unviewable window: the server refuses the focus, GDK ignores the error.
    let hidden = s.toplevel(0, 0, 30, 30);
    s.run(hidden.focus(now())).unwrap();
    s.run(s.display.sync()).unwrap();
    assert!(s.run(lower.has_toplevel_focus()).unwrap());
}

#[test]
fn fullscreen_modes_span_one_or_all_monitors() {
    let left = FakeMonitor::new(0, 0, 640, 480, 170, 127);
    let right = FakeMonitor::new(640, 0, 640, 480, 170, 127);
    let scene = WmScene::start_prepared(
        "fullscreen_modes_span",
        FakeXOptions::screen(1280, 480, 24),
        |fake| {
            fake.set_monitor("*LEFT", left);
            fake.set_monitor("RIGHT", right);
        },
    );
    let s = &scene.session;
    assert_eq!(s.display.get_n_monitors(), 2);
    let window = scene.managed(700, 100, 100, 80);
    assert_eq!(
        window.get_fullscreen_mode(),
        GdkFullscreenMode::CurrentMonitor
    );
    let place = |expected: ((i32, i32), (i32, i32))| {
        pump_while(s, WM_WAIT, || {
            (origin(s, &window), size(s, &window)) == expected
        })
    };
    s.run(window.fullscreen()).unwrap();
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_FULLSCREEN,
        GDK_WINDOW_STATE_FULLSCREEN
    ));
    assert!(place(((640, 0), (640, 480))), "the current (right) monitor");
    s.run(window.set_fullscreen_mode(GdkFullscreenMode::AllMonitors))
        .unwrap();
    assert_eq!(window.get_fullscreen_mode(), GdkFullscreenMode::AllMonitors);
    assert!(place(((0, 0), (1280, 480))), "both monitors");
    assert_eq!(
        numbers(&scene.xprop(&window, "_NET_WM_FULLSCREEN_MONITORS")),
        [0, 0, 0, 1],
        "top, bottom, left, right monitor indices"
    );
    // Setting the same mode again sends nothing new; the current monitor mode returns.
    s.run(window.set_fullscreen_mode(GdkFullscreenMode::AllMonitors))
        .unwrap();
    s.run(window.set_fullscreen_mode(GdkFullscreenMode::CurrentMonitor))
        .unwrap();
    assert!(place(((640, 0), (640, 480))));
    s.run(window.unfullscreen()).unwrap();
    assert!(wait_flags(s, &window, GDK_WINDOW_STATE_FULLSCREEN, 0));
    // All-monitors mode chosen while hidden applies when the window maps fullscreen.
    let late = s.toplevel(10, 10, 100, 80);
    s.run(late.set_fullscreen_mode(GdkFullscreenMode::AllMonitors))
        .unwrap();
    s.run(late.fullscreen()).unwrap();
    s.run(late.show()).unwrap();
    assert!(wait_managed(s, &late, ICCCM_NORMAL));
    assert!(pump_while(s, WM_WAIT, || (
        origin(s, &late),
        size(s, &late)
    ) == ((0, 0), (1280, 480))));
    // A child has no fullscreen mode to apply; a destroyed window refuses.
    let child = child_of(s, &late);
    assert!(
        s.run(child.set_fullscreen_mode(GdkFullscreenMode::AllMonitors))
            .is_err()
    );
    s.run(late.destroy()).unwrap();
    assert!(matches!(
        s.run(late.set_fullscreen_mode(GdkFullscreenMode::CurrentMonitor)),
        Err(GdkWindowError::Destroyed)
    ));
    assert_eq!(late.get_fullscreen_mode(), GdkFullscreenMode::AllMonitors);
}

#[test]
fn fullscreen_on_monitor_moves_to_that_monitor_first() {
    let left = FakeMonitor::new(0, 0, 640, 480, 170, 127);
    let right = FakeMonitor::new(640, 0, 640, 480, 170, 127);
    let scene = WmScene::start_prepared(
        "fullscreen_on_monitor_moves",
        FakeXOptions::screen(1280, 480, 24),
        |fake| {
            fake.set_monitor("*LEFT", left);
            fake.set_monitor("RIGHT", right);
        },
    );
    let s = &scene.session;
    let screen = s.display.get_default_screen();
    let window = scene.managed(100, 100, 100, 80);
    s.run(window.fullscreen_on_monitor(&screen, 0)).unwrap();
    assert!(pump_while(s, WM_WAIT, || (
        origin(s, &window),
        size(s, &window)
    ) == ((0, 0), (640, 480))));
    s.run(window.unfullscreen()).unwrap();
    assert!(pump_while(s, WM_WAIT, || size(s, &window) == (100, 80)));
    s.run(window.set_fullscreen_mode(GdkFullscreenMode::AllMonitors))
        .unwrap();
    s.run(window.fullscreen_on_monitor(&screen, 1)).unwrap();
    assert_eq!(
        window.get_fullscreen_mode(),
        GdkFullscreenMode::CurrentMonitor
    );
    assert!(pump_while(s, WM_WAIT, || (
        origin(s, &window),
        size(s, &window)
    ) == ((640, 0), (640, 480))));
    s.run(window.unfullscreen()).unwrap();
    assert!(pump_while(s, WM_WAIT, || size(s, &window) == (100, 80)));
    assert!(origin(s, &window).0 >= 640, "it stays on the right monitor");
    s.run(window.fullscreen_on_monitor(&screen, 0)).unwrap();
    assert!(pump_while(s, WM_WAIT, || (
        origin(s, &window),
        size(s, &window)
    ) == ((0, 0), (640, 480))));
    assert!(matches!(
        s.run(window.fullscreen_on_monitor(&screen, 2)),
        Err(GdkWindowError::InvalidMonitor)
    ));
    let child = child_of(s, &window);
    assert!(matches!(
        s.run(child.fullscreen_on_monitor(&screen, 0)),
        Err(GdkWindowError::InvalidMonitor)
    ));
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.fullscreen_on_monitor(&screen, 0)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn the_frame_clock_survives_window_manager_reparenting_and_retires_with_the_window() {
    let scene = WmScene::start("the_frame_clock_survives");
    let s = &scene.session;
    let window = s.toplevel(20, 30, WIDTH, HEIGHT);
    let clock = s
        .run(window.get_frame_clock())
        .unwrap()
        .expect("a toplevel clock");
    let child = child_of(s, &window);
    let shared = s.run(child.get_frame_clock()).unwrap().unwrap();
    assert!(shared.same_object(&clock));
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    let managed = s.run(window.get_frame_clock()).unwrap().unwrap();
    assert!(
        managed.same_object(&clock),
        "reparenting into the frame keeps the clock"
    );
    s.run(window.hide()).unwrap();
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(
        s.run(window.get_frame_clock())
            .unwrap()
            .unwrap()
            .same_object(&clock)
    );
    let other = scene.managed(200, 200, 40, 40);
    let separate = s.run(other.get_frame_clock()).unwrap().unwrap();
    assert!(!separate.same_object(&clock));
    s.run(window.destroy()).unwrap();
    assert!(s.run(window.get_frame_clock()).unwrap_or(None).is_none());
    assert!(s.run(child.get_frame_clock()).unwrap_or(None).is_none());
}
