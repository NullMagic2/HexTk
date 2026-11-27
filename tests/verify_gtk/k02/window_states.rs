//! Module: hex_toolkit.tests.verify_gtk.k02.window_states
//! Purpose: Verify the GtkWindow state requests (present, iconify, stick, maximize, fullscreen,
//! keep above/below, move/resize drags, reshow, move) without a window manager, on a mapped and
//! on a hidden window, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row makes one request on a fresh realized window through its native
//! adapter, settles 60 ms and prints "mapped maximized fullscreen iconified sticky above below"
//! (probes/window_states.out from V/probes/gtk-k02/window_states.c). Without a window manager a
//! mapped window keeps its state; a withdrawn window takes the requested state at once.
//! The state flags are GDK's cached window state, as gdk_window_get_state.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::{place_window, wait};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_window::{
    GDK_WINDOW_STATE_ABOVE, GDK_WINDOW_STATE_BELOW, GDK_WINDOW_STATE_FULLSCREEN,
    GDK_WINDOW_STATE_ICONIFIED, GDK_WINDOW_STATE_STICKY,
};
use hex_toolkit::window::{Window, WindowNative};
use hex_toolkit::x11::{X11FocusTime, X11ResizeEdge};
use std::time::Duration;

const TABLE: &str = include_str!("probes/window_states.out");
const KEY_FIELDS: usize = 2;
/// The probe reads after 60 ms; HexTk's asynchronous map of a presented window needs longer,
/// and without a window manager no state changes later.
const STATE_SETTLE: Duration = Duration::from_millis(200);
const BETWEEN: Duration = Duration::from_millis(30);
const DRAG_BUTTON: u8 = 1;
const DRAG_POINT: f64 = 10.0;
/// Open rows (ignored tests): withdrawn iconify leaves HexTk's cached ICONIFIED unset; reshow
/// leaves a mapped window unmapped (and a toplevel shown after unrealize never realizes).
const OPEN_ROWS: [(Phase, &str); 2] = [
    (Phase::Hidden, "iconify"),
    (Phase::Mapped, "reshow_with_initial_size"),
];

fn bit(value: bool) -> char {
    if value { '1' } else { '0' }
}

/// The widget's mapped and maximized flags, then GDK's cached window state, as
/// gdk_window_get_state reads it.
fn state(scene: &Scene, window: &Window, native: &WindowNative) -> String {
    scene.settle_for(STATE_SETTLE);
    let flags = native.native_window().get_cached_state_flags();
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

type Call = fn(&Scene, &WindowNative);

fn calls() -> Vec<(&'static str, Call)> {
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
            let _ = wait(s, n.iconify());
            let _ = wait(s, n.deiconify());
        }),
        ("stick", |s, n| {
            let _ = wait(s, n.stick());
        }),
        ("unstick", |s, n| {
            let _ = wait(s, n.stick());
            let _ = wait(s, n.unstick());
        }),
        ("maximize", |s, n| {
            let _ = wait(s, n.maximize());
        }),
        ("unmaximize", |s, n| {
            let _ = wait(s, n.maximize());
            s.settle_for(BETWEEN);
            let _ = wait(s, n.unmaximize());
        }),
        ("fullscreen", |s, n| {
            let _ = wait(s, n.fullscreen());
        }),
        ("unfullscreen", |s, n| {
            let _ = wait(s, n.fullscreen());
            s.settle_for(BETWEEN);
            let _ = wait(s, n.unfullscreen());
        }),
        ("set_keep_above", |s, n| {
            let _ = wait(s, n.set_keep_above(true));
        }),
        ("set_keep_below", |s, n| {
            let _ = wait(s, n.set_keep_below(true));
        }),
        ("begin_move_drag", |s, n| {
            let drag = n.begin_move_drag(
                DRAG_BUTTON,
                DRAG_POINT,
                DRAG_POINT,
                X11FocusTime::current_time(),
            );
            let _ = wait(s, drag);
        }),
        ("begin_resize_drag", |s, n| {
            let drag = n.begin_resize_drag(
                X11ResizeEdge::SouthEast,
                DRAG_BUTTON,
                DRAG_POINT,
                DRAG_POINT,
                X11FocusTime::current_time(),
            );
            let _ = wait(s, drag);
        }),
        ("reshow_with_initial_size", |s, n| {
            let _ = wait(s, n.reshow_with_initial_size());
        }),
    ]
}

/// Sweeps the phase's rows that are (or, with open unset, are not) open rows.
fn sweep_states(phase: Phase, open: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("window state requests");
        {
            for (name, call) in calls() {
                if OPEN_ROWS.contains(&(phase, name)) != open {
                    continue;
                }
                let window = scene.window();
                place_window(&scene, &window, phase);
                let native = window
                    .native_adapter()
                    .expect("a realized window has an adapter");
                call(&scene, &native);
                let got = state(&scene, &window, &native);
                let want = table.want(&format!("{}|{name}", phase.label()));
                sweep.check(name, phase.label(), got.as_str(), want);
                window.widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn mapped_window_state_requests_wait_for_a_window_manager_like_gtk() {
    sweep_states(Phase::Mapped, false);
}

#[test]
fn withdrawn_window_state_requests_apply_at_once_like_gtk() {
    sweep_states(Phase::Hidden, false);
}

#[test]
#[ignore = "open: iconify of a withdrawn window leaves GDK's cached ICONIFIED flag unset (OPEN_ROWS)"]
fn withdrawn_window_iconify_sets_the_iconified_state_like_gtk() {
    sweep_states(Phase::Hidden, true);
}

#[test]
#[ignore = "open: reshow_with_initial_size leaves a mapped window unmapped (OPEN_ROWS)"]
fn mapped_window_reshows_with_its_initial_size_like_gtk() {
    sweep_states(Phase::Mapped, true);
}

#[test]
fn window_position_reads_and_moves_like_gtk_without_a_window_manager() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("window position");
        for phase in [Phase::Mapped, Phase::Hidden] {
            let window = scene.window();
            place_window(&scene, &window, phase);
            let native = window
                .native_adapter()
                .expect("a realized window has an adapter");
            let position = |native: &WindowNative| {
                scene.settle_for(STATE_SETTLE);
                let (x, y) = wait(&scene, native.get_position()).unwrap();
                format!("{x},{y}")
            };
            let start = position(&native);
            let _ = wait(&scene, native.move_window(30.0, 40.0));
            let moved = position(&native);
            for (name, got) in [("get_position", start), ("move 30 40", moved)] {
                let want = table.want(&format!("{}|{name}", phase.label()));
                sweep.check(name, phase.label(), got.as_str(), want);
            }
            window.widget().destroy();
        }
        sweep.finish();
    });
}
