//! Module: hex_toolkit.tests.verify_gdk.g05.states
//! Purpose: Prove the GdkWindow window-manager states under a real xfwm4: maximize,
//! fullscreen, iconify, stick, keep above/below, the cached state and window-state events,
//! requests before map, child and destroyed windows.
//! Created: 2026-11-21
//! Architecture: Each test owns a WmScene (Xvfb + xfwm4 + session). GTK facts come from
//! V/probes/g05/state_probe.c and hint_probe.c (GTK 3.24.52 under the same xfwm4): hidden
//! windows flip their flag at once with one window-state event and map in that state; mapped
//! ones change only when the WM reports _NET_WM_STATE; above/below are never read back; the
//! default xfwm4 frame is 5/5/29/5 and a maximized title bar 24 high.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g05_support::*;
use hex_toolkit::gdk_window::{
    GDK_WINDOW_STATE_ABOVE, GDK_WINDOW_STATE_BELOW, GDK_WINDOW_STATE_FOCUSED,
    GDK_WINDOW_STATE_FULLSCREEN, GDK_WINDOW_STATE_ICONIFIED, GDK_WINDOW_STATE_MAXIMIZED,
    GDK_WINDOW_STATE_STICKY, GDK_WINDOW_STATE_WITHDRAWN, GdkNativeWindowType, GdkWindowAttr,
    GdkWindowError, GdkWindowParent,
};
use hex_toolkit::x11::{
    X11FocusTime, X11NativeDesktopOperation, X11PropertyData, X11WindowMapState,
};
use hex_toolkit::{GdkWindow, GdkWindowDisplay};

const WIDTH: i32 = 120;
const HEIGHT: i32 = 90;
/// The window-state bits the window manager reports.
const WM_BITS: u32 = GDK_WINDOW_STATE_MAXIMIZED
    | GDK_WINDOW_STATE_FULLSCREEN
    | GDK_WINDOW_STATE_ICONIFIED
    | GDK_WINDOW_STATE_STICKY;

fn net_state(scene: &WmScene, window: &GdkWindow) -> String {
    scene.xprop(window, "_NET_WM_STATE")
}

fn child_of(scene: &WmScene, parent: &GdkWindow) -> GdkWindow {
    let windows = GdkWindowDisplay::from_native(&scene.session.display).unwrap();
    let attributes = GdkWindowAttr {
        x: Some(4),
        y: Some(4),
        width: 20,
        height: 20,
        window_type: GdkNativeWindowType::Child,
        ..GdkWindowAttr::default()
    };
    let parent = GdkWindowParent::Window(parent.clone());
    scene
        .session
        .run(GdkWindow::new(&windows, Some(&parent), &attributes))
        .unwrap()
}

fn map_state(scene: &WmScene, window: &GdkWindow) -> X11WindowMapState {
    scene.session.run(window.attributes()).unwrap().map_state
}

#[test]
fn maximize_follows_the_window_manager_and_unmaximize_restores_the_frame() {
    let scene = WmScene::start("maximize_follows_the_window_manager");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let (before_origin, before_size) = (origin(s, &window), size(s, &window));
    assert_eq!(before_size, (WIDTH, HEIGHT));
    assert_eq!(frame_extents(&scene, &window), [5, 5, 29, 5]);
    let mut log = EventLog::default();
    s.run(window.maximize()).unwrap();
    assert!(log.until(s, |log| {
        log.states(&window)
            .iter()
            .any(|(new, _)| new & GDK_WINDOW_STATE_MAXIMIZED != 0)
    }));
    let maximized: Vec<_> = log
        .states(&window)
        .into_iter()
        .filter(|(_, changed)| changed & GDK_WINDOW_STATE_MAXIMIZED != 0)
        .collect();
    assert_eq!(maximized.len(), 1, "one event: {maximized:x?}");
    let state = s.run(window.get_state()).unwrap();
    assert!(state.maximized && state.maximized_horizontally && state.maximized_vertically);
    assert!(s.run(window.maximized()).unwrap());
    let extents = frame_extents(&scene, &window);
    let top = extents[2] as i32;
    assert_eq!(extents, [0, 0, i64::from(top), 0], "no side borders");
    assert_eq!(origin(s, &window), (0, top));
    assert_eq!(size(s, &window), (SCREEN.0, SCREEN.1 - top));
    let frame = s.run(window.get_frame_extents()).unwrap();
    assert_eq!(
        (frame.x, frame.y, frame.width, frame.height),
        (0.0, 0.0, 640.0, 480.0)
    );
    // Asking again changes nothing and emits nothing.
    log.clear();
    s.run(window.maximize()).unwrap();
    log.settle(s, SETTLE);
    assert!(log.states(&window).is_empty());
    assert_eq!(
        window.get_cached_state_flags() & WM_BITS,
        GDK_WINDOW_STATE_MAXIMIZED
    );
    s.run(window.unmaximize()).unwrap();
    assert!(wait_flags(s, &window, GDK_WINDOW_STATE_MAXIMIZED, 0));
    assert!(pump_while(s, WM_WAIT, || size(s, &window) == before_size));
    assert_eq!(origin(s, &window), before_origin);
    assert_eq!(frame_extents(&scene, &window), [5, 5, 29, 5]);
    assert!(!net_state(&scene, &window).contains("MAXIMIZED"));
    log.clear();
    s.run(window.unmaximize()).unwrap();
    log.settle(s, SETTLE);
    assert!(log.states(&window).is_empty(), "already restored");
}

#[test]
fn maximize_before_map_flags_the_window_and_it_maps_maximized() {
    let scene = WmScene::start("maximize_before_map_flags");
    let s = &scene.session;
    let window = s.toplevel(20, 30, WIDTH, HEIGHT);
    assert_eq!(window.get_cached_state_flags(), GDK_WINDOW_STATE_WITHDRAWN);
    let mut log = EventLog::default();
    s.run(window.maximize()).unwrap();
    // GTK: new 0x5 changed 0x4 at once; the hint waits for the map.
    let expected = GDK_WINDOW_STATE_WITHDRAWN | GDK_WINDOW_STATE_MAXIMIZED;
    assert_eq!(window.get_cached_state_flags(), expected);
    assert!(log.until(s, |log| !log.states(&window).is_empty()));
    assert_eq!(
        log.states(&window),
        [(expected, GDK_WINDOW_STATE_MAXIMIZED)]
    );
    assert!(net_state(&scene, &window).contains("not found"));
    s.run(window.unmaximize()).unwrap();
    assert_eq!(window.get_cached_state_flags(), GDK_WINDOW_STATE_WITHDRAWN);
    s.run(window.maximize()).unwrap();
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(pump_while(s, WM_WAIT, || size(s, &window).0 == SCREEN.0));
    let text = net_state(&scene, &window);
    assert!(
        text.contains("_NET_WM_STATE_MAXIMIZED_VERT")
            && text.contains("_NET_WM_STATE_MAXIMIZED_HORZ"),
        "{text}"
    );
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_MAXIMIZED | GDK_WINDOW_STATE_WITHDRAWN,
        GDK_WINDOW_STATE_MAXIMIZED
    ));
    // Hiding withdraws the window; the WM drops _NET_WM_STATE and the flag follows it.
    s.run(window.hide()).unwrap();
    assert!(pump_while(s, WM_WAIT, || net_state(&scene, &window)
        .contains("not found")));
    assert!(wait_flags(s, &window, WM_BITS, 0));
    assert_ne!(
        window.get_cached_state_flags() & GDK_WINDOW_STATE_WITHDRAWN,
        0
    );
}

#[test]
fn fullscreen_covers_the_screen_and_unfullscreen_restores_it() {
    let scene = WmScene::start("fullscreen_covers_the_screen");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let before = (origin(s, &window), size(s, &window));
    s.run(window.fullscreen()).unwrap();
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_FULLSCREEN,
        GDK_WINDOW_STATE_FULLSCREEN
    ));
    assert!(pump_while(s, WM_WAIT, || size(s, &window) == SCREEN));
    assert_eq!(origin(s, &window), (0, 0));
    assert_eq!(frame_extents(&scene, &window), [0, 0, 0, 0]);
    assert!(s.run(window.get_state()).unwrap().fullscreen);
    assert!(net_state(&scene, &window).contains("_NET_WM_STATE_FULLSCREEN"));
    s.run(window.unfullscreen()).unwrap();
    assert!(wait_flags(s, &window, GDK_WINDOW_STATE_FULLSCREEN, 0));
    assert!(pump_while(s, WM_WAIT, || (
        origin(s, &window),
        size(s, &window)
    ) == before));
    assert_eq!(frame_extents(&scene, &window), [5, 5, 29, 5]);
    // Unfullscreen of a window that is not fullscreen is harmless.
    let mut log = EventLog::default();
    s.run(window.unfullscreen()).unwrap();
    log.settle(s, SETTLE);
    assert!(log.states(&window).is_empty());
}

#[test]
fn fullscreen_before_map_is_a_client_flag_until_the_window_maps() {
    let scene = WmScene::start("fullscreen_before_map");
    let s = &scene.session;
    let window = s.toplevel(0, 0, WIDTH, HEIGHT);
    let mut log = EventLog::default();
    s.run(window.fullscreen()).unwrap();
    s.run(window.unfullscreen()).unwrap();
    s.run(window.fullscreen()).unwrap();
    log.settle(s, SETTLE);
    let fullscreen = GDK_WINDOW_STATE_WITHDRAWN | GDK_WINDOW_STATE_FULLSCREEN;
    assert_eq!(window.get_cached_state_flags(), fullscreen);
    // Pending window-state events merge, as GDK replaces the queued one.
    assert_eq!(
        log.states(&window),
        [(fullscreen, GDK_WINDOW_STATE_FULLSCREEN)]
    );
    assert!(net_state(&scene, &window).contains("not found"));
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(pump_while(s, WM_WAIT, || size(s, &window) == SCREEN));
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_FULLSCREEN | GDK_WINDOW_STATE_WITHDRAWN,
        GDK_WINDOW_STATE_FULLSCREEN
    ));
    assert_eq!(frame_extents(&scene, &window), [0, 0, 0, 0]);
}

#[test]
fn iconify_hides_through_the_window_manager_and_deiconify_shows_again() {
    let scene = WmScene::start("iconify_hides_through_the_wm");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    s.run(window.iconify()).unwrap();
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_ICONIFIED,
        GDK_WINDOW_STATE_ICONIFIED
    ));
    assert!(wait_managed(s, &window, ICCCM_ICONIC));
    assert_eq!(map_state(&scene, &window), X11WindowMapState::Unmapped);
    assert!(net_state(&scene, &window).contains("_NET_WM_STATE_HIDDEN"));
    let state = s.run(window.get_state()).unwrap();
    assert!(state.iconified && !state.withdrawn);
    // Still logically mapped: GTK keeps it visible and not withdrawn.
    assert_eq!(
        window.get_cached_state_flags() & GDK_WINDOW_STATE_WITHDRAWN,
        0
    );
    // A WM-dependent request while iconified still goes to the WM (it is not withdrawn).
    s.run(window.maximize()).unwrap();
    assert!(pump_while(s, WM_WAIT, || net_state(&scene, &window)
        .contains("MAXIMIZED_HORZ")));
    s.run(window.unmaximize()).unwrap();
    assert!(pump_while(s, WM_WAIT, || !net_state(&scene, &window)
        .contains("MAXIMIZED")));
    s.run(window.deiconify()).unwrap();
    assert!(wait_flags(s, &window, GDK_WINDOW_STATE_ICONIFIED, 0));
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(pump_while(s, WM_WAIT, || map_state(&scene, &window)
        == X11WindowMapState::Viewable));
    assert!(!net_state(&scene, &window).contains("HIDDEN"));
    // Deiconify of a shown window is a plain show.
    s.run(window.deiconify()).unwrap();
    assert_eq!(map_state(&scene, &window), X11WindowMapState::Viewable);
}

#[test]
fn iconify_before_map_maps_iconic_and_deiconify_before_map_does_not_show() {
    let scene = WmScene::start("iconify_before_map");
    let s = &scene.session;
    let window = s.toplevel(20, 30, WIDTH, HEIGHT);
    let mut log = EventLog::default();
    s.run(window.iconify()).unwrap();
    let iconic = GDK_WINDOW_STATE_WITHDRAWN | GDK_WINDOW_STATE_ICONIFIED;
    assert_eq!(window.get_cached_state_flags(), iconic);
    s.run(window.deiconify()).unwrap();
    assert_eq!(window.get_cached_state_flags(), GDK_WINDOW_STATE_WITHDRAWN);
    log.settle(s, SETTLE);
    assert_eq!(map_state(&scene, &window), X11WindowMapState::Unmapped);
    assert_eq!(icccm_state(s, &window), None, "never shown");
    s.run(window.iconify()).unwrap();
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_ICONIC));
    assert_eq!(map_state(&scene, &window), X11WindowMapState::Unmapped);
    assert!(scene.xprop(&window, "WM_HINTS").contains("Iconic"));
    assert!(net_state(&scene, &window).contains("_NET_WM_STATE_HIDDEN"));
    assert_eq!(
        window.get_cached_state_flags() & (iconic | GDK_WINDOW_STATE_MAXIMIZED),
        GDK_WINDOW_STATE_ICONIFIED
    );
    s.run(window.deiconify()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(wait_flags(s, &window, GDK_WINDOW_STATE_ICONIFIED, 0));
}

#[test]
fn stick_puts_the_window_on_every_desktop_and_unstick_on_the_current_one() {
    let scene = WmScene::start("stick_puts_the_window");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let other = scene.managed(200, 200, 60, 60);
    assert_eq!(numbers(&scene.xprop(&window, "_NET_WM_DESKTOP")), [0]);
    s.run(window.stick()).unwrap();
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_STICKY,
        GDK_WINDOW_STATE_STICKY
    ));
    assert_eq!(
        numbers(&scene.xprop(&window, "_NET_WM_DESKTOP")),
        [i64::from(u32::MAX)]
    );
    let state = s.run(window.get_state()).unwrap();
    assert!(state.sticky && state.desktop == Some(u32::MAX));
    // Switching to desktop 2 keeps the sticky window viewable and hides the other one.
    scene.fake.tool_ok("xdotool", &["set_desktop", "2"]);
    assert!(pump_while(s, WM_WAIT, || numbers(
        &scene.root_xprop("_NET_CURRENT_DESKTOP")
    ) == [2]));
    assert!(pump_while(s, WM_WAIT, || map_state(&scene, &other)
        == X11WindowMapState::Unmapped));
    assert_eq!(map_state(&scene, &window), X11WindowMapState::Viewable);
    assert_eq!(
        other.get_cached_state_flags() & GDK_WINDOW_STATE_ICONIFIED,
        0,
        "a WM with _NET_WM_STATE_HIDDEN does not iconify on unmap"
    );
    // Unstick moves the window to the current desktop (2).
    s.run(window.unstick()).unwrap();
    assert!(wait_flags(s, &window, GDK_WINDOW_STATE_STICKY, 0));
    assert!(pump_while(s, WM_WAIT, || numbers(
        &scene.xprop(&window, "_NET_WM_DESKTOP")
    ) == [2]));
    s.run(window.unstick()).unwrap();
    assert_eq!(numbers(&scene.xprop(&window, "_NET_WM_DESKTOP")), [2]);
}

#[test]
fn stick_before_map_flags_the_window_and_it_maps_on_all_desktops() {
    let scene = WmScene::start("stick_before_map");
    let s = &scene.session;
    let window = s.toplevel(20, 30, WIDTH, HEIGHT);
    let mut log = EventLog::default();
    s.run(window.stick()).unwrap();
    s.run(window.unstick()).unwrap();
    assert_eq!(window.get_cached_state_flags(), GDK_WINDOW_STATE_WITHDRAWN);
    s.run(window.stick()).unwrap();
    log.settle(s, SETTLE);
    let sticky = GDK_WINDOW_STATE_WITHDRAWN | GDK_WINDOW_STATE_STICKY;
    assert_eq!(log.states(&window), [(sticky, GDK_WINDOW_STATE_STICKY)]);
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(pump_while(s, WM_WAIT, || numbers(
        &scene.xprop(&window, "_NET_WM_DESKTOP")
    ) == [i64::from(u32::MAX)]));
    assert!(net_state(&scene, &window).contains("_NET_WM_STATE_STICKY"));
    assert!(wait_flags(s, &window, sticky, GDK_WINDOW_STATE_STICKY));
}

#[test]
fn keep_above_and_below_replace_each_other_and_are_not_read_back() {
    let scene = WmScene::start("keep_above_and_below");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let mut log = EventLog::default();
    s.run(window.set_keep_above(true)).unwrap();
    assert!(pump_while(s, WM_WAIT, || net_state(&scene, &window)
        .contains("_NET_WM_STATE_ABOVE")));
    s.run(window.set_keep_below(true)).unwrap();
    assert!(pump_while(s, WM_WAIT, || {
        let text = net_state(&scene, &window);
        text.contains("_NET_WM_STATE_BELOW") && !text.contains("_NET_WM_STATE_ABOVE")
    }));
    s.run(window.set_keep_above(true)).unwrap();
    assert!(pump_while(s, WM_WAIT, || {
        let text = net_state(&scene, &window);
        text.contains("_NET_WM_STATE_ABOVE") && !text.contains("_NET_WM_STATE_BELOW")
    }));
    s.run(window.set_keep_above(false)).unwrap();
    assert!(pump_while(s, WM_WAIT, || !net_state(&scene, &window)
        .contains("_NET_WM_STATE_ABOVE")));
    log.settle(s, SETTLE);
    // GTK reads neither flag back from the window manager.
    assert!(
        log.states(&window)
            .iter()
            .all(|(_, changed)| changed & (GDK_WINDOW_STATE_ABOVE | GDK_WINDOW_STATE_BELOW) == 0),
        "{:x?}",
        log.states(&window)
    );
    assert_eq!(
        window.get_cached_state_flags() & (GDK_WINDOW_STATE_ABOVE | GDK_WINDOW_STATE_BELOW),
        0
    );
}

#[test]
fn keep_above_before_map_is_a_client_flag_published_on_map() {
    let scene = WmScene::start("keep_above_before_map");
    let s = &scene.session;
    let window = s.toplevel(20, 30, WIDTH, HEIGHT);
    let mut log = EventLog::default();
    s.run(window.set_keep_above(true)).unwrap();
    log.settle(s, SETTLE);
    let hidden = GDK_WINDOW_STATE_WITHDRAWN;
    assert_eq!(
        log.states(&window),
        [(hidden | GDK_WINDOW_STATE_ABOVE, GDK_WINDOW_STATE_ABOVE)]
    );
    log.clear();
    // GTK probe: below replaces above in one event (new 0x41, changed 0x60).
    s.run(window.set_keep_below(true)).unwrap();
    log.settle(s, SETTLE);
    assert_eq!(
        log.states(&window),
        [(
            hidden | GDK_WINDOW_STATE_BELOW,
            GDK_WINDOW_STATE_ABOVE | GDK_WINDOW_STATE_BELOW
        )]
    );
    s.run(window.set_keep_below(false)).unwrap();
    assert_eq!(window.get_cached_state_flags(), hidden);
    s.run(window.set_keep_above(true)).unwrap();
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    let text = net_state(&scene, &window);
    assert!(
        text.contains("_NET_WM_STATE_ABOVE") && !text.contains("BELOW"),
        "{text}"
    );
    assert_ne!(window.get_cached_state_flags() & GDK_WINDOW_STATE_ABOVE, 0);
}

#[test]
fn hidden_windows_republish_their_states_on_every_map() {
    let scene = WmScene::start("hidden_windows_republish");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    s.run(window.stick()).unwrap();
    s.run(window.fullscreen()).unwrap();
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_STICKY | GDK_WINDOW_STATE_FULLSCREEN,
        GDK_WINDOW_STATE_STICKY | GDK_WINDOW_STATE_FULLSCREEN
    ));
    // Hidden, the WM withdraws the window and drops its _NET_WM_STATE; GDK clears the flags.
    s.run(window.hide()).unwrap();
    assert!(wait_managed_gone(&scene, &window));
    assert!(wait_flags(s, &window, WM_BITS, 0));
    // States requested while hidden are what the next map publishes.
    s.run(window.maximize()).unwrap();
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(wait_flags(s, &window, WM_BITS, GDK_WINDOW_STATE_MAXIMIZED));
    let text = net_state(&scene, &window);
    assert!(
        !text.contains("STICKY") && !text.contains("FULLSCREEN"),
        "{text}"
    );
}

fn wait_managed_gone(scene: &WmScene, window: &GdkWindow) -> bool {
    pump_while(&scene.session, WM_WAIT, || {
        icccm_state(&scene.session, window) == Some(0)
            && net_state(scene, window).contains("not found")
    })
}

#[test]
fn state_requests_refuse_child_windows_and_destroyed_windows() {
    let scene = WmScene::start("state_requests_refuse");
    let s = &scene.session;
    let window = scene.managed(20, 30, WIDTH, HEIGHT);
    let child = child_of(&scene, &window);
    let wrong = |result: Result<(), GdkWindowError>| {
        assert!(
            matches!(result, Err(GdkWindowError::WrongWindowType)),
            "{result:?}"
        );
    };
    wrong(s.run(child.maximize()));
    wrong(s.run(child.unmaximize()));
    wrong(s.run(child.fullscreen()));
    wrong(s.run(child.unfullscreen()));
    wrong(s.run(child.iconify()));
    wrong(s.run(child.deiconify()));
    wrong(s.run(child.stick()));
    wrong(s.run(child.unstick()));
    wrong(s.run(child.set_keep_above(true)));
    wrong(s.run(child.set_keep_below(true)));
    wrong(s.run(child.focus(X11FocusTime::current_time())));
    assert_eq!(child.get_cached_state_flags() & WM_BITS, 0);
    assert!(scene.xprop(&child, "_NET_WM_STATE").contains("not found"));
    s.run(window.destroy()).unwrap();
    let gone = |result: Result<(), GdkWindowError>| {
        assert!(
            matches!(result, Err(GdkWindowError::Destroyed)),
            "{result:?}"
        );
    };
    gone(s.run(window.maximize()));
    gone(s.run(window.unmaximize()));
    gone(s.run(window.fullscreen()));
    gone(s.run(window.unfullscreen()));
    gone(s.run(window.iconify()));
    gone(s.run(window.deiconify()));
    gone(s.run(window.stick()));
    gone(s.run(window.unstick()));
    gone(s.run(window.set_keep_above(true)));
    gone(s.run(window.set_keep_below(false)));
    gone(s.run(window.focus(X11FocusTime::current_time())));
    assert!(s.run(window.get_state()).is_err());
    assert_ne!(
        window.get_cached_state_flags() & GDK_WINDOW_STATE_WITHDRAWN,
        0
    );
    assert!(s.run(window.get_frame_extents()).is_err());
}

#[test]
fn get_state_reports_the_native_window_manager_view() {
    let scene = WmScene::start("get_state_reports");
    let s = &scene.session;
    let window = s.toplevel(20, 30, WIDTH, HEIGHT);
    let fresh = s.run(window.get_state()).unwrap();
    assert!(fresh.withdrawn && !fresh.iconified && !fresh.maximized && !fresh.focused);
    assert_eq!((fresh.icccm_state, fresh.desktop), (None, None));
    assert!(fresh.native_atoms.is_empty());
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(pump_while(s, WM_WAIT, || s
        .run(window.get_state())
        .unwrap()
        .focused));
    let shown = s.run(window.get_state()).unwrap();
    assert!(!shown.withdrawn && !shown.sticky);
    assert_eq!(shown.icccm_state, Some(ICCCM_NORMAL));
    assert_eq!(shown.desktop, Some(0));
    assert_eq!(shown.attributes.map_state, X11WindowMapState::Viewable);
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_FOCUSED | GDK_WINDOW_STATE_WITHDRAWN,
        GDK_WINDOW_STATE_FOCUSED
    ));
    // A child window has no window-manager state of its own.
    let child = child_of(&scene, &window);
    let state = s.run(child.get_state()).unwrap();
    assert_eq!(state.icccm_state, None);
    assert!(state.native_atoms.is_empty());
    s.run(window.hide()).unwrap();
    assert!(wait_managed_gone(&scene, &window));
    let hidden = s.run(window.get_state()).unwrap();
    assert!(hidden.withdrawn && !hidden.focused);
    assert_eq!(hidden.icccm_state, Some(0));
}

// Writes the window's property as a window manager would (another request on the server).
fn set_words(session: &FakeSession, window: &GdkWindow, name: &str, kind: &str, words: Vec<u32>) {
    let operation = X11NativeDesktopOperation::PeerPropertyChange {
        window: session.run(window.get_geometry()).unwrap().native.window,
        property: session.atom(name),
        property_type: session.atom(kind),
        data: X11PropertyData::from_words(words).unwrap(),
    };
    session
        .run(session.display.native_operation(operation))
        .unwrap();
    session.run(session.display.sync()).unwrap();
}

fn set_atoms(session: &FakeSession, window: &GdkWindow, atoms: &[&str]) {
    let words = atoms.iter().map(|atom| session.atom(atom).id()).collect();
    set_words(session, window, "_NET_WM_STATE", "ATOM", words);
}

fn set_desktop(session: &FakeSession, window: &GdkWindow, desktop: u32) {
    set_words(
        session,
        window,
        "_NET_WM_DESKTOP",
        "CARDINAL",
        vec![desktop],
    );
}

#[test]
fn reported_net_wm_state_updates_the_cached_state_as_gdk_does() {
    // A posing window manager (root properties only) lets the test write the window's state.
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let s = &session;
    session.pose_as_window_manager(&["_NET_WM_STATE", "_NET_WM_STATE_HIDDEN"]);
    let window = crate::gdk_g02_support::shown_toplevel(s, 0, 0, 50, 50);
    let mut log = EventLog::default();
    log.settle(s, SETTLE);
    let base = window.get_cached_state_flags();
    assert_eq!(base & WM_BITS, 0);
    // GTK (V/probes/g06/state_probe.c): shown without _NET_WM_STATE_FOCUSED support, focused.
    assert_ne!(base & GDK_WINDOW_STATE_FOCUSED, 0);
    // Above is never read back; a WM without _NET_WM_STATE_FOCUSED leaves the window focused.
    log.clear();
    set_atoms(s, &window, &["_NET_WM_STATE_ABOVE"]);
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_FOCUSED,
        GDK_WINDOW_STATE_FOCUSED
    ));
    assert_eq!(window.get_cached_state_flags() & GDK_WINDOW_STATE_ABOVE, 0);
    // One direction of maximization is not GDK's maximized.
    set_atoms(s, &window, &["_NET_WM_STATE_MAXIMIZED_VERT"]);
    log.settle(s, SETTLE);
    assert_eq!(
        window.get_cached_state_flags() & GDK_WINDOW_STATE_MAXIMIZED,
        0
    );
    set_atoms(
        s,
        &window,
        &[
            "_NET_WM_STATE_MAXIMIZED_VERT",
            "_NET_WM_STATE_MAXIMIZED_HORZ",
            "_NET_WM_STATE_FULLSCREEN",
        ],
    );
    assert!(wait_flags(
        s,
        &window,
        WM_BITS,
        GDK_WINDOW_STATE_MAXIMIZED | GDK_WINDOW_STATE_FULLSCREEN
    ));
    // Sticky starts with either the state or the all-desktops desktop, and lasts with both.
    set_atoms(s, &window, &["_NET_WM_STATE_STICKY"]);
    assert!(wait_flags(s, &window, WM_BITS, GDK_WINDOW_STATE_STICKY));
    set_desktop(s, &window, 3);
    assert!(wait_flags(s, &window, GDK_WINDOW_STATE_STICKY, 0));
    set_desktop(s, &window, u32::MAX);
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_STICKY,
        GDK_WINDOW_STATE_STICKY
    ));
    set_atoms(s, &window, &["_NET_WM_STATE_HIDDEN"]);
    assert!(wait_flags(s, &window, WM_BITS, GDK_WINDOW_STATE_ICONIFIED));
    // The all-desktops desktop alone would make the window sticky again on the next report.
    set_desktop(s, &window, 0);
    // Once the WM supports _NET_WM_STATE_FOCUSED, only the atom focuses the window.
    session.pose_as_window_manager(&["_NET_WM_STATE", "_NET_WM_STATE_FOCUSED"]);
    set_atoms(s, &window, &[]);
    assert!(wait_flags(
        s,
        &window,
        WM_BITS | GDK_WINDOW_STATE_FOCUSED,
        0
    ));
    set_atoms(s, &window, &["_NET_WM_STATE_FOCUSED"]);
    assert!(wait_flags(
        s,
        &window,
        GDK_WINDOW_STATE_FOCUSED,
        GDK_WINDOW_STATE_FOCUSED
    ));
    // Each report gives one window-state event for its difference only.
    log.clear();
    set_atoms(
        s,
        &window,
        &["_NET_WM_STATE_FOCUSED", "_NET_WM_STATE_FULLSCREEN"],
    );
    assert!(log.until(s, |log| !log.states(&window).is_empty()));
    log.settle(s, SETTLE);
    let (new, changed) = log.states(&window)[0];
    assert_eq!(changed, GDK_WINDOW_STATE_FULLSCREEN);
    assert_ne!(new & GDK_WINDOW_STATE_FULLSCREEN, 0);
    assert_eq!(log.states(&window).len(), 1);
}
