//! Module: hex_toolkit.tests.verify_gdk.g05.hints
//! Purpose: Prove the GdkWindow window-manager hints under a real xfwm4: Motif decorations and
//! functions, type hints, skip-taskbar/pager, modal, transient-for, urgency, accept-focus,
//! focus-on-map and window groups, with how the window manager reacts to each.
//! Created: 2026-11-21
//! Architecture: Each test owns a WmScene; xprop reads the server independently of HexTk. GTK
//! facts from V/probes/g05/hint_probe.c and state_probe.c (GTK 3.24.52, same xfwm4): no
//! decorations give zero frame extents, BORDER|TITLE keeps the frame, MOVE|CLOSE functions drop
//! resize/maximize/minimize actions, docks and splash screens are frameless, a dock is sticky,
//! skip/modal hints survive hide and show, and an input-less window is never activated.

use crate::fakes::FakeX;
use crate::gdk_g05_support::*;
use hex_toolkit::gdk_window::{
    GDK_WINDOW_STATE_STICKY, GdkNativeWindowType, GdkWindowAttr, GdkWindowError, GdkWindowParent,
    GdkWindowTypeHint,
};
use hex_toolkit::x11::X11FocusTime;
use hex_toolkit::{GdkWindow, GdkWindowDisplay};

/// GdkWMDecoration and GdkWMFunction bits.
const DECOR_BORDER: u32 = 1 << 1;
const DECOR_TITLE: u32 = 1 << 3;
const FUNC_MOVE: u32 = 1 << 2;
const FUNC_CLOSE: u32 = 1 << 5;
const FUNC_ALL: u32 = 1;
/// _MOTIF_WM_HINTS flag bits: functions, decorations.
const MOTIF_FUNCTIONS: i64 = 1;
const MOTIF_DECORATIONS: i64 = 2;
/// WM_HINTS flag bits: input, state, window group, urgency.
const HINT_INPUT: i64 = 1;
const HINT_GROUP: i64 = 1 << 6;
const HINT_URGENCY: i64 = 1 << 8;

fn net_state(scene: &WmScene, window: &GdkWindow) -> String {
    scene.xprop(window, "_NET_WM_STATE")
}

fn wm_hints(scene: &WmScene, window: &GdkWindow) -> Vec<i64> {
    let id = window.native_window().id().to_string();
    let output = scene.fake.tool_ok(
        "xprop",
        &[
            "-id", &id, "-notype", "-f", "WM_HINTS", "32c", " = $0+", "WM_HINTS",
        ],
    );
    numbers(&output)
}

fn motif(scene: &WmScene, window: &GdkWindow) -> Vec<i64> {
    let id = window.native_window().id().to_string();
    let output = scene.fake.tool_ok(
        "xprop",
        &[
            "-id",
            &id,
            "-notype",
            "-f",
            "_MOTIF_WM_HINTS",
            "32c",
            " = $0+",
            "_MOTIF_WM_HINTS",
        ],
    );
    numbers(&output)
}

fn child_of(scene: &WmScene, parent: &GdkWindow) -> GdkWindow {
    let windows = GdkWindowDisplay::from_native(&scene.session.display).unwrap();
    let attributes = GdkWindowAttr {
        x: Some(2),
        y: Some(2),
        width: 10,
        height: 10,
        window_type: GdkNativeWindowType::Child,
        ..GdkWindowAttr::default()
    };
    let parent = GdkWindowParent::Window(parent.clone());
    scene
        .session
        .run(GdkWindow::new(&windows, Some(&parent), &attributes))
        .unwrap()
}

#[test]
fn decorations_remove_and_restore_the_window_manager_frame() {
    let scene = WmScene::start("decorations_remove_and_restore");
    let s = &scene.session;
    let window = scene.managed(20, 30, 120, 90);
    assert_eq!(s.run(window.get_decorations()).unwrap(), None, "GTK: FALSE");
    assert!(s.run(window.decorated()).unwrap());
    let client = origin(s, &window);
    s.run(window.set_decorations(0)).unwrap();
    assert!(pump_while(s, WM_WAIT, || frame_extents(&scene, &window)
        == [0, 0, 0, 0]));
    assert_eq!(motif(&scene, &window), [MOTIF_DECORATIONS, 0, 0, 0, 0]);
    assert_eq!(s.run(window.get_decorations()).unwrap(), Some(0));
    assert!(!s.run(window.decorated()).unwrap());
    let frame = s.run(window.get_frame_extents()).unwrap();
    let (x, y) = origin(s, &window);
    assert_eq!(
        (frame.x, frame.y, frame.width, frame.height),
        (f64::from(x), f64::from(y), 120.0, 90.0),
        "the frame is the client area"
    );
    let border_title = DECOR_BORDER | DECOR_TITLE;
    s.run(window.set_decorations(border_title)).unwrap();
    assert!(pump_while(s, WM_WAIT, || frame_extents(&scene, &window)
        == FRAME.map(i64::from)));
    assert_eq!(
        motif(&scene, &window),
        [MOTIF_DECORATIONS, 0, i64::from(border_title), 0, 0]
    );
    assert_eq!(s.run(window.get_decorations()).unwrap(), Some(border_title));
    assert!(pump_while(s, WM_WAIT, || origin(s, &window) == client));
    // Undecorated before the first map: the window maps frameless.
    let bare = s.toplevel(0, 0, 50, 50);
    s.run(bare.set_decorations(0)).unwrap();
    s.run(bare.show()).unwrap();
    assert!(wait_managed(s, &bare, ICCCM_NORMAL));
    assert_eq!(frame_extents(&scene, &bare), [0, 0, 0, 0]);
}

#[test]
fn functions_limit_the_window_manager_actions() {
    let scene = WmScene::start("functions_limit_the_actions");
    let s = &scene.session;
    let window = s.toplevel(10, 10, 100, 80);
    let functions = FUNC_MOVE | FUNC_CLOSE;
    s.run(window.set_functions(functions)).unwrap();
    assert_eq!(
        motif(&scene, &window),
        [MOTIF_FUNCTIONS, i64::from(functions), 0, 0, 0]
    );
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    let actions = scene.xprop(&window, "_NET_WM_ALLOWED_ACTIONS");
    for kept in ["_NET_WM_ACTION_MOVE", "_NET_WM_ACTION_CLOSE"] {
        assert!(actions.contains(kept), "{actions}");
    }
    for dropped in [
        "_NET_WM_ACTION_RESIZE",
        "_NET_WM_ACTION_MAXIMIZE_HORZ",
        "_NET_WM_ACTION_MINIMIZE",
    ] {
        assert!(!actions.contains(dropped), "{actions}");
    }
    assert!(s.run(window.deletable()).unwrap());
    // Decorations and functions share the Motif property without clobbering each other.
    s.run(window.set_decorations(DECOR_BORDER)).unwrap();
    s.run(window.set_functions(FUNC_ALL)).unwrap();
    assert_eq!(
        motif(&scene, &window),
        [
            MOTIF_FUNCTIONS | MOTIF_DECORATIONS,
            i64::from(FUNC_ALL),
            i64::from(DECOR_BORDER),
            0,
            0
        ]
    );
    // ALL inverts the other bits: ALL|CLOSE means everything but close.
    s.run(window.set_functions(FUNC_ALL | FUNC_CLOSE)).unwrap();
    assert!(!s.run(window.deletable()).unwrap());
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.set_functions(FUNC_ALL)),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(s.run(window.get_decorations()).is_err());
}

#[test]
fn type_hints_round_trip_and_change_how_the_window_manager_frames() {
    let scene = WmScene::start("type_hints_round_trip");
    let s = &scene.session;
    let probe = s.toplevel(0, 0, 20, 20);
    assert_eq!(
        s.run(probe.get_type_hint()).unwrap(),
        GdkWindowTypeHint::Normal
    );
    for hint in [
        GdkWindowTypeHint::Normal,
        GdkWindowTypeHint::Dialog,
        GdkWindowTypeHint::Menu,
        GdkWindowTypeHint::Toolbar,
        GdkWindowTypeHint::Splashscreen,
        GdkWindowTypeHint::Utility,
        GdkWindowTypeHint::Dock,
        GdkWindowTypeHint::Desktop,
        GdkWindowTypeHint::DropdownMenu,
        GdkWindowTypeHint::PopupMenu,
        GdkWindowTypeHint::Tooltip,
        GdkWindowTypeHint::Notification,
        GdkWindowTypeHint::Combo,
        GdkWindowTypeHint::Dnd,
    ] {
        s.run(probe.set_type_hint(hint)).unwrap();
        assert_eq!(s.run(probe.get_type_hint()).unwrap(), hint);
    }
    assert!(
        scene
            .xprop(&probe, "_NET_WM_WINDOW_TYPE")
            .contains("_NET_WM_WINDOW_TYPE_DND")
    );
    // An atom GDK does not know reads as normal.
    scene.fake.tool_ok(
        "xprop",
        &[
            "-id",
            &probe.native_window().id().to_string(),
            "-f",
            "_NET_WM_WINDOW_TYPE",
            "32a",
            "-set",
            "_NET_WM_WINDOW_TYPE",
            "_HEXTK_UNKNOWN_TYPE",
        ],
    );
    assert_eq!(
        s.run(probe.get_type_hint()).unwrap(),
        GdkWindowTypeHint::Normal
    );
    // xfwm4: a dock is frameless, sticky, kept off the taskbar and not focused on map.
    let dock = s.toplevel(10, 10, 100, 40);
    s.run(dock.set_type_hint(GdkWindowTypeHint::Dock)).unwrap();
    s.run(dock.show()).unwrap();
    assert!(wait_managed(s, &dock, ICCCM_NORMAL));
    assert_eq!(frame_extents(&scene, &dock), [0, 0, 0, 0]);
    assert_eq!(origin(s, &dock), (10, 10));
    assert!(wait_flags(
        s,
        &dock,
        GDK_WINDOW_STATE_STICKY,
        GDK_WINDOW_STATE_STICKY
    ));
    assert!(net_state(&scene, &dock).contains("_NET_WM_STATE_SKIP_TASKBAR"));
    let utility = s.toplevel(10, 10, 100, 40);
    s.run(utility.set_type_hint(GdkWindowTypeHint::Utility))
        .unwrap();
    s.run(utility.show()).unwrap();
    assert!(wait_managed(s, &utility, ICCCM_NORMAL));
    assert_eq!(frame_extents(&scene, &utility), FRAME.map(i64::from));
    s.run(utility.destroy()).unwrap();
    assert!(matches!(
        s.run(utility.set_type_hint(GdkWindowTypeHint::Normal)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn skip_hints_are_published_on_map_and_survive_hide_and_show() {
    let scene = WmScene::start("skip_hints_are_published");
    let s = &scene.session;
    let window = s.toplevel(20, 30, 100, 80);
    s.run(window.set_skip_taskbar_hint(true)).unwrap();
    s.run(window.set_skip_pager_hint(true)).unwrap();
    assert!(
        net_state(&scene, &window).contains("not found"),
        "GTK writes on map"
    );
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    let text = net_state(&scene, &window);
    assert!(
        text.contains("_NET_WM_STATE_SKIP_TASKBAR") && text.contains("_NET_WM_STATE_SKIP_PAGER")
    );
    s.run(window.set_skip_pager_hint(false)).unwrap();
    assert!(pump_while(s, WM_WAIT, || !net_state(&scene, &window)
        .contains("SKIP_PAGER")));
    s.run(window.hide()).unwrap();
    assert!(pump_while(s, WM_WAIT, || net_state(&scene, &window)
        .contains("not found")));
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(pump_while(s, WM_WAIT, || net_state(&scene, &window)
        .contains("_NET_WM_STATE_SKIP_TASKBAR")));
    assert!(!net_state(&scene, &window).contains("SKIP_PAGER"));
    s.run(window.set_skip_taskbar_hint(false)).unwrap();
    assert!(pump_while(s, WM_WAIT, || !net_state(&scene, &window)
        .contains("SKIP_TASKBAR")));
    let child = child_of(&scene, &window);
    for result in [
        s.run(child.set_skip_taskbar_hint(true)),
        s.run(child.set_skip_pager_hint(true)),
    ] {
        assert!(matches!(result, Err(GdkWindowError::WrongWindowType)));
    }
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.set_skip_pager_hint(true)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn modal_hint_is_cached_like_gtk_and_published_with_every_map() {
    let scene = WmScene::start("modal_hint_is_cached");
    let s = &scene.session;
    let parent = scene.managed(20, 30, 200, 150);
    let dialog = s.toplevel(40, 40, 80, 60);
    assert!(!s.run(dialog.get_modal_hint()).unwrap());
    s.run(dialog.set_modal_hint(true)).unwrap();
    assert!(s.run(dialog.get_modal_hint()).unwrap());
    assert!(net_state(&scene, &dialog).contains("not found"));
    s.run(dialog.set_transient_for(Some(&parent))).unwrap();
    s.run(dialog.set_type_hint(GdkWindowTypeHint::Dialog))
        .unwrap();
    s.run(dialog.show()).unwrap();
    assert!(wait_managed(s, &dialog, ICCCM_NORMAL));
    assert!(net_state(&scene, &dialog).contains("_NET_WM_STATE_MODAL"));
    // GTK keeps the cached hint while hidden, although the WM dropped _NET_WM_STATE.
    s.run(dialog.hide()).unwrap();
    assert!(pump_while(s, WM_WAIT, || net_state(&scene, &dialog)
        .contains("not found")));
    assert!(s.run(dialog.get_modal_hint()).unwrap());
    s.run(dialog.show()).unwrap();
    assert!(wait_managed(s, &dialog, ICCCM_NORMAL));
    assert!(net_state(&scene, &dialog).contains("_NET_WM_STATE_MODAL"));
    s.run(dialog.set_modal_hint(false)).unwrap();
    assert!(!s.run(dialog.get_modal_hint()).unwrap());
    assert!(pump_while(s, WM_WAIT, || !net_state(&scene, &dialog).contains("MODAL")));
    let child = child_of(&scene, &parent);
    assert!(matches!(
        s.run(child.set_modal_hint(true)),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(!s.run(child.get_modal_hint()).unwrap());
    s.run(dialog.destroy()).unwrap();
    assert!(matches!(
        s.run(dialog.get_modal_hint()),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(matches!(
        s.run(dialog.set_modal_hint(true)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn transient_for_names_the_parent_and_the_window_manager_honours_it() {
    let scene = WmScene::start("transient_for_names_the_parent");
    let s = &scene.session;
    let parent = scene.managed(20, 30, 200, 150);
    let dialog = s.toplevel(40, 40, 80, 60);
    s.run(dialog.set_transient_for(Some(&parent))).unwrap();
    assert_eq!(
        s.run(dialog.native_transient_for()).unwrap(),
        Some(parent.native_window().id())
    );
    assert_eq!(
        numbers(&scene.xprop(&dialog, "WM_TRANSIENT_FOR")),
        [id(&parent)]
    );
    s.run(dialog.show()).unwrap();
    assert!(wait_managed(s, &dialog, ICCCM_NORMAL));
    // xfwm4 keeps transients off the taskbar and stacks them above their parent.
    assert!(net_state(&scene, &dialog).contains("_NET_WM_STATE_SKIP_TASKBAR"));
    let stacking = numbers(&scene.root_xprop("_NET_CLIENT_LIST_STACKING"));
    let position = |window: &GdkWindow| stacking.iter().position(|id| *id == id_of(window));
    assert!(position(&dialog) > position(&parent), "{stacking:x?}");
    s.run(dialog.set_transient_for(None)).unwrap();
    assert_eq!(s.run(dialog.native_transient_for()).unwrap(), None);
    assert!(
        scene
            .xprop(&dialog, "WM_TRANSIENT_FOR")
            .contains("not found")
    );
    s.run(dialog.set_transient_for(None)).unwrap();
    // A parent of another display or a destroyed one is refused, leaving the hint unset.
    let other_fake = FakeX::plain();
    let other = crate::fakes::FakeSession::open(&other_fake);
    let foreign = other.toplevel(0, 0, 10, 10);
    assert!(matches!(
        s.run(dialog.set_transient_for(Some(&foreign))),
        Err(GdkWindowError::WrongDisplay)
    ));
    let gone = s.toplevel(0, 0, 10, 10);
    s.run(gone.destroy()).unwrap();
    assert!(matches!(
        s.run(dialog.set_transient_for(Some(&gone))),
        Err(GdkWindowError::Destroyed)
    ));
    assert_eq!(s.run(dialog.native_transient_for()).unwrap(), None);
    s.run(dialog.destroy()).unwrap();
    assert!(s.run(dialog.set_transient_for(Some(&parent))).is_err());
}

fn id_of(window: &GdkWindow) -> i64 {
    id(window)
}

#[test]
fn urgency_hint_sets_and_clears_the_wm_hints_flag() {
    let scene = WmScene::start("urgency_hint_sets_and_clears");
    let s = &scene.session;
    let focused = scene.managed(300, 10, 80, 60);
    let window = s.toplevel(10, 10, 80, 60);
    s.run(window.set_focus_on_map(false)).unwrap();
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert!(!s.run(window.urgency_hint()).unwrap());
    s.run(window.set_urgency_hint(true)).unwrap();
    assert!(s.run(window.urgency_hint()).unwrap());
    let hints = wm_hints(&scene, &window);
    assert_ne!(hints[0] & HINT_URGENCY, 0, "{hints:?}");
    s.run(window.set_urgency_hint(true)).unwrap();
    assert_eq!(wm_hints(&scene, &window), hints, "idempotent");
    s.run(window.set_urgency_hint(false)).unwrap();
    assert!(!s.run(window.urgency_hint()).unwrap());
    let cleared = wm_hints(&scene, &window);
    assert_eq!(cleared[0] & HINT_URGENCY, 0);
    assert_eq!(cleared[0] | HINT_URGENCY, hints[0], "other hints kept");
    // Urgency does not take the focus from the active window.
    assert_eq!(active_window(&scene), id(&focused));
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.set_urgency_hint(true)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn accept_focus_false_keeps_the_window_manager_from_focusing_it() {
    let scene = WmScene::start("accept_focus_false");
    let s = &scene.session;
    let focused = scene.managed(300, 10, 80, 60);
    assert!(pump_while(s, WM_WAIT, || active_window(&scene) == id(&focused)));
    let window = s.toplevel(10, 10, 80, 60);
    assert!(
        s.run(window.get_accept_focus()).unwrap(),
        "GTK default TRUE"
    );
    s.run(window.set_accept_focus(false)).unwrap();
    assert!(!s.run(window.get_accept_focus()).unwrap());
    let hints = wm_hints(&scene, &window);
    assert_ne!(hints[0] & HINT_INPUT, 0);
    assert_eq!(hints[1], 0, "input false");
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    pump_while(s, SETTLE, || false);
    assert_eq!(active_window(&scene), id(&focused), "not focused on map");
    s.run(window.focus(X11FocusTime::current_time())).unwrap();
    pump_while(s, SETTLE, || false);
    assert_eq!(active_window(&scene), id(&focused), "the WM refuses it");
    s.run(window.set_accept_focus(true)).unwrap();
    assert!(s.run(window.get_accept_focus()).unwrap());
    assert_eq!(wm_hints(&scene, &window)[1], 1);
    s.run(window.focus(X11FocusTime::current_time())).unwrap();
    assert!(pump_while(s, WM_WAIT, || active_window(&scene) == id(&window)));
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.get_accept_focus()),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(matches!(
        s.run(window.set_accept_focus(true)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn focus_on_map_false_maps_the_window_without_activating_it() {
    let scene = WmScene::start("focus_on_map_false");
    let s = &scene.session;
    let focused = scene.managed(300, 10, 80, 60);
    assert!(pump_while(s, WM_WAIT, || active_window(&scene) == id(&focused)));
    let window = s.toplevel(10, 10, 80, 60);
    assert!(
        s.run(window.get_focus_on_map()).unwrap(),
        "GTK default TRUE"
    );
    s.run(window.set_focus_on_map(false)).unwrap();
    s.run(window.set_focus_on_map(false)).unwrap();
    assert!(!s.run(window.get_focus_on_map()).unwrap());
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    pump_while(s, SETTLE, || false);
    assert_eq!(active_window(&scene), id(&focused));
    // GTK under xfwm4 (V/probes/gdk-fix-rest/misc_a_probe.c usertime): the time is published
    // on the _NET_WM_USER_TIME_WINDOW the window names, not on the window itself.
    let user = numbers(&scene.xprop(&window, "_NET_WM_USER_TIME_WINDOW"));
    let user = scene
        .fake
        .tool_ok("xprop", &["-id", &user[0].to_string(), "_NET_WM_USER_TIME"]);
    assert_eq!(numbers(&user), [0]);
    // A window that may take focus on map is activated by the window manager.
    let eager = s.toplevel(10, 200, 80, 60);
    s.run(eager.set_focus_on_map(true)).unwrap();
    s.run(eager.show()).unwrap();
    assert!(pump_while(s, WM_WAIT, || active_window(&scene) == id(&eager)));
    s.run(window.set_focus_on_map(true)).unwrap();
    assert!(s.run(window.get_focus_on_map()).unwrap());
    s.run(window.destroy()).unwrap();
    assert!(
        s.run(window.get_focus_on_map()).is_ok_and(|value| value),
        "cached value"
    );
    let child = child_of(&scene, &focused);
    s.run(child.set_focus_on_map(false)).unwrap();
    assert!(
        scene
            .xprop(&child, "_NET_WM_USER_TIME")
            .contains("not found")
    );
}

#[test]
fn groups_name_their_leader_in_wm_hints() {
    let scene = WmScene::start("groups_name_their_leader");
    let s = &scene.session;
    let leader = s.toplevel(0, 0, 40, 40);
    let member = s.toplevel(50, 50, 40, 40);
    assert!(member.get_group().is_none(), "GTK: NULL before set_group");
    s.run(member.set_group(Some(&leader))).unwrap();
    assert!(
        member
            .get_group()
            .is_some_and(|group| id(&group) == id(&leader))
    );
    let hints = wm_hints(&scene, &member);
    assert_ne!(hints[0] & HINT_GROUP, 0);
    assert_eq!(hints[8], id(&leader));
    // A window may lead its own group.
    s.run(leader.set_group(Some(&leader))).unwrap();
    assert!(
        leader
            .get_group()
            .is_some_and(|group| id(&group) == id(&leader))
    );
    // None selects the display's default leader, which mapping also falls back to.
    s.run(member.set_group(None)).unwrap();
    let default = s.run(s.display.get_default_group()).unwrap();
    assert!(
        member
            .get_group()
            .is_some_and(|group| id(&group) == id(&default))
    );
    assert_eq!(wm_hints(&scene, &member)[8], id(&default));
    s.run(member.show()).unwrap();
    assert!(wait_managed(s, &member, ICCCM_NORMAL));
    assert_eq!(wm_hints(&scene, &member)[8], id(&default));
    let child = child_of(&scene, &member);
    assert!(child.get_group().is_none());
    assert!(matches!(
        s.run(child.set_group(Some(&leader))),
        Err(GdkWindowError::WrongWindowType)
    ));
    // A destroyed leader is refused; a destroyed window has no group.
    let gone = s.toplevel(0, 0, 10, 10);
    s.run(gone.destroy()).unwrap();
    assert!(matches!(
        s.run(member.set_group(Some(&gone))),
        Err(GdkWindowError::Destroyed)
    ));
    s.run(member.destroy()).unwrap();
    assert!(member.get_group().is_none());
    assert!(matches!(
        s.run(member.set_group(Some(&leader))),
        Err(GdkWindowError::Destroyed)
    ));
}
