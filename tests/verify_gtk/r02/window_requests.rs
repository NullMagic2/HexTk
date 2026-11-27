//! Module: hex_toolkit.tests.verify_gtk.r02.window_requests
//! Purpose: Verify GtkWindow state requests without a window manager on a destroyed window,
//! fullscreen_on_monitor with valid and missing monitors, and moves to extreme positions.
//! Created: 2026-11-26
//! Architecture: Each row makes one request on a fresh window and prints "mapped maximized
//! fullscreen iconified sticky above below" from GDK's cached state (probes/window_requests.out
//! from V/probes/gtk2-r02/window_requests.c), or the position for moves. Requests use the
//! realized window's adapter as in gtk-k02; a destroyed window has none (DESTROYED). Missing
//! monitors use usize::MAX for GTK's -1 (HexTk takes an unsigned index).

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_r02_support::{WindowState, new_window, place};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_desktop::GdkNativeScreen;
use hex_toolkit::gdk_window::{
    GDK_WINDOW_STATE_ABOVE, GDK_WINDOW_STATE_BELOW, GDK_WINDOW_STATE_FULLSCREEN,
    GDK_WINDOW_STATE_ICONIFIED, GDK_WINDOW_STATE_STICKY,
};
use hex_toolkit::window::{Window, WindowNative, WindowType};
use hex_toolkit::x11::X11FocusTime;
use std::time::Duration;

const TABLE: &str = include_str!("probes/window_requests.out");
const KEY_FIELDS: usize = 2;
/// The probe reads after 60 ms; HexTk's asynchronous map of a presented window needs longer
/// (as in gtk-k02), and without a window manager no state changes later.
const STATE_SETTLE: Duration = Duration::from_millis(200);
const MISSING_MONITOR: usize = 7;
/// Terminal destroy: present and present_with_time do not show a destroyed window (GTK maps
/// the disposed window again); its stored position cannot be moved or read (no adapter).
const DESTROYED: [(&str, &str); 5] = [
    ("present", "0000000"),
    ("present_with_time", "0000000"),
    ("move -50 -60", "error"),
    ("move 30000 30000", "error"),
    ("move 0 0", "error"),
];

fn bit(value: bool) -> char {
    if value { '1' } else { '0' }
}

fn state(scene: &Scene, window: &Window) -> String {
    scene.settle_for(STATE_SETTLE);
    let flags = window
        .native_adapter()
        .map_or(0, |native| native.native_window().get_cached_state_flags());
    let has = |flag: u32| flags & flag != 0;
    [
        window.widget().get_mapped(),
        window.is_maximized(),
        has(GDK_WINDOW_STATE_FULLSCREEN),
        has(GDK_WINDOW_STATE_ICONIFIED),
        has(GDK_WINDOW_STATE_STICKY),
        has(GDK_WINDOW_STATE_ABOVE),
        has(GDK_WINDOW_STATE_BELOW),
    ]
    .into_iter()
    .map(bit)
    .collect()
}

type Request = fn(&Scene, &WindowNative);

fn requests() -> Vec<(&'static str, Request)> {
    vec![
        ("none", |_, _| {}),
        ("present", |s, n| {
            let _ = wait(s, n.present());
        }),
        ("present_with_time", |s, n| {
            let _ = wait(s, n.present_with_time(X11FocusTime::current_time()));
        }),
        ("iconify", |s, n| {
            let _ = wait(s, n.iconify());
        }),
        ("deiconify", |s, n| {
            let _ = wait(s, n.deiconify());
        }),
        ("stick", |s, n| {
            let _ = wait(s, n.stick());
        }),
        ("unstick", |s, n| {
            let _ = wait(s, n.unstick());
        }),
        ("maximize", |s, n| {
            let _ = wait(s, n.maximize());
        }),
        ("unmaximize", |s, n| {
            let _ = wait(s, n.unmaximize());
        }),
        ("fullscreen", |s, n| {
            let _ = wait(s, n.fullscreen());
        }),
        ("unfullscreen", |s, n| {
            let _ = wait(s, n.unfullscreen());
        }),
        ("set_keep_above", |s, n| {
            let _ = wait(s, n.set_keep_above(true));
        }),
        ("set_keep_below", |s, n| {
            let _ = wait(s, n.set_keep_below(true));
        }),
    ]
}

const MONITORS: [(&str, usize); 3] = [
    ("fullscreen_on_monitor 0", 0),
    ("fullscreen_on_monitor -1", usize::MAX),
    ("fullscreen_on_monitor 7", MISSING_MONITOR),
];
const MOVES: [(&str, f64, f64); 3] = [
    ("move -50 -60", -50.0, -60.0),
    ("move 30000 30000", 30000.0, 30000.0),
    ("move 0 0", 0.0, 0.0),
];

fn screen_of(scene: &Scene) -> GdkNativeScreen {
    let probe = scene.window();
    probe.widget().realize().unwrap();
    let screen = probe.get_screen().expect("a realized window has a screen");
    probe.widget().destroy();
    screen
}

fn want_for(table: &ProbeTable, label: &str, name: &str, state: WindowState) -> String {
    let want = table.want(&format!("{label}|{name}"));
    if state.destroyed() {
        if let Some((_, row)) = DESTROYED.iter().find(|(member, _)| *member == name) {
            return (*row).to_owned();
        }
    }
    want.to_owned()
}

/// The probe's popup rows need a shown popup to map by itself, which HexTk popups do not
/// (window_reads::shown_popup_maps_by_itself_like_gtk), so they are not compared.
const REQUEST_STATES: [(&str, WindowType, WindowState); 1] =
    [("destroyed", WindowType::Toplevel, WindowState::Destroyed)];

#[test]
fn destroyed_window_state_requests_change_nothing_and_never_remap_it() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("destroyed window state requests");
        for (label, window_type, window_state) in REQUEST_STATES {
            for (name, request) in requests() {
                let window = new_window(&scene, window_type);
                place(&scene, &window, window_state);
                if let Some(native) = window.native_adapter() {
                    request(&scene, &native);
                }
                let want = want_for(&table, label, name, window_state);
                sweep.check(name, label, state(&scene, &window).as_str(), want.as_str());
                window.widget().destroy();
            }
        }
        sweep.finish();
    });
}

const MONITOR_STATES: [(&str, WindowType, WindowState); 3] = [
    ("mapped", WindowType::Toplevel, WindowState::Mapped),
    ("hidden", WindowType::Toplevel, WindowState::Hidden),
    ("destroyed", WindowType::Toplevel, WindowState::Destroyed),
];

#[test]
fn fullscreen_on_monitor_requires_an_existing_monitor_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let screen = screen_of(&scene);
        let mut sweep = Sweep::new("fullscreen on monitor");
        for (label, window_type, window_state) in MONITOR_STATES {
            for (name, monitor) in MONITORS {
                let window = new_window(&scene, window_type);
                place(&scene, &window, window_state);
                let _ = wait(&scene, window.fullscreen_on_monitor(&screen, monitor));
                let want = want_for(&table, label, name, window_state);
                sweep.check(name, label, state(&scene, &window).as_str(), want.as_str());
                window.widget().destroy();
            }
        }
        sweep.finish();
    });
}

const MOVE_STATES: [(&str, WindowType, WindowState); 3] = [
    ("mapped", WindowType::Toplevel, WindowState::Mapped),
    ("hidden", WindowType::Toplevel, WindowState::Hidden),
    ("destroyed", WindowType::Toplevel, WindowState::Destroyed),
];

#[test]
fn window_moves_keep_extreme_positions_like_gtk_without_a_window_manager() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("window moves");
        for (label, window_type, window_state) in MOVE_STATES {
            for (name, x, y) in MOVES {
                let window = new_window(&scene, window_type);
                place(&scene, &window, window_state);
                let got = match window.native_adapter() {
                    Some(native) => {
                        let _ = wait(&scene, native.move_window(x, y));
                        scene.settle_for(STATE_SETTLE);
                        wait(&scene, native.get_position()).map_or("error".to_owned(), |p| {
                            format!("{},{}", p.0 as i32, p.1 as i32)
                        })
                    }
                    None => "error".to_owned(),
                };
                let want = want_for(&table, label, name, window_state);
                sweep.check(name, label, got.as_str(), want.as_str());
                window.widget().destroy();
            }
        }
        sweep.finish();
    });
}
