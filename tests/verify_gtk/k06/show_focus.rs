//! Module: hex_toolkit.tests.verify_gtk.k06.show_focus
//! Purpose: Prove that showing a toplevel never takes the X input focus without a window
//! manager, and that only a present of a shown window does, as GTK 3.24 does.
//! Created: 2026-11-23
//! Architecture: Replays the k02 hint sweep (probes/show_focus.out from
//! V/probes/gtk-k06/show_focus.c): fresh toplevels shown, their hints set twice, then read
//! late; each row prints the X focus owner (xdotool on the xvfb-run display), is-active and
//! the focus notifies. The present rows show that a present of a hidden window only shows it.

use crate::fixture::{NameLog, on_scenario_stack};
use crate::gtk_k02_support::wait;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_window::{GdkGravity, GdkWindowTypeHint};
use hex_toolkit::window::Window;
use std::process::Command;
use std::time::Duration;

const TABLE: &str = include_str!("probes/show_focus.out");
const KEY_FIELDS: usize = 3;
const ROUNDS: usize = 3;
const MEMBERS: [&str; 4] = ["gravity", "type-hint", "role", "urgency"];
/// The probe's spin_ms(20) after a map or a hint write, and spin_ms(200) before a late read.
const STEP_SETTLE: Duration = Duration::from_millis(20);
const LATE_SETTLE: Duration = Duration::from_millis(200);
/// XGetInputFocus answers PointerRoot as window 1 and None as window 0.
const POINTER_ROOT: u32 = 1;
const NO_FOCUS: u32 = 0;
const FOCUS_NOTIFIES: [&str; 2] = ["has-toplevel-focus", "is-active"];

/// The X focus window (XGetInputFocus), read with xdotool from the test's display.
fn focus_window() -> u32 {
    let output = Command::new("xdotool")
        .args(["getwindowfocus", "-f"])
        .output()
        .expect("xdotool runs on the xvfb-run display");
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("xdotool prints the focus window id")
}

/// The root window's id, from xwininfo on the test's display.
fn root_window() -> u32 {
    let output = Command::new("xwininfo")
        .arg("-root")
        .output()
        .expect("xwininfo runs on the xvfb-run display");
    let text = String::from_utf8_lossy(&output.stdout);
    let hex = text
        .split("Window id: 0x")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .expect("xwininfo prints the root window id");
    u32::from_str_radix(hex, 16).expect("a hexadecimal window id")
}

/// The focus owner as the probe names it: PointerRoot (fresh server) or the root (after an
/// earlier test's focused window reverted to it) both print "pointer-root": no client focus.
fn focus_owner(window: &Window, root: u32) -> String {
    let own = window
        .widget()
        .get_window()
        .map(|native| native.native_window().id());
    match focus_window() {
        id if Some(id) == own => "window",
        id if id == root || id == POINTER_ROOT => "pointer-root",
        NO_FOCUS => "none",
        _ => "other",
    }
    .to_owned()
}

struct Rows<'a> {
    scene: &'a Scene,
    root: u32,
    sweep: Sweep,
    table: ProbeTable,
}

impl Rows<'_> {
    fn row(&mut self, key: &str, window: &Window, log: &NameLog) {
        let notes: Vec<String> = log
            .names()
            .into_iter()
            .filter(|name| FOCUS_NOTIFIES.contains(&name.as_str()))
            .collect();
        log.clear();
        let got = format!(
            "{}|{}|[{}]",
            focus_owner(window, self.root),
            window.is_active(),
            notes.join(",")
        );
        let want = self.table.want(key).to_owned();
        self.sweep.check(key, "focus", got, want);
    }

    fn shown(&self) -> (Window, NameLog) {
        let window = self.scene.window();
        let log = NameLog::watch_widget(&window.widget());
        window.widget().show().unwrap();
        let widget = window.widget();
        assert!(self.scene.settle_until(|| widget.get_mapped()));
        (window, log)
    }
}

fn set_hint(scene: &Scene, window: &Window, member: &str) {
    let native = window
        .native_adapter()
        .expect("a mapped window has an adapter");
    let _ = match member {
        "gravity" => wait(scene, native.set_gravity(GdkGravity::SouthEast)),
        "type-hint" => wait(scene, native.set_type_hint(GdkWindowTypeHint::Dialog)),
        "role" => wait(scene, native.set_role(Some("r1"))),
        _ => wait(scene, native.set_urgency_hint(true)),
    };
}

#[test]
fn showing_toplevels_never_takes_the_x_focus_without_a_window_manager_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let mut rows = Rows {
            scene: &scene,
            root: root_window(),
            sweep: Sweep::new("show focus"),
            table: ProbeTable::parse(TABLE, KEY_FIELDS),
        };
        for round in 0..ROUNDS {
            for member in MEMBERS {
                let (window, log) = rows.shown();
                scene.settle_for(STEP_SETTLE);
                rows.row(&format!("show|r{round} {member}|mapped"), &window, &log);
                for step in ["set", "same"] {
                    set_hint(&scene, &window, member);
                    scene.settle_for(STEP_SETTLE);
                    rows.row(&format!("show|r{round} {member}|{step}"), &window, &log);
                }
                scene.settle_for(LATE_SETTLE);
                rows.row(&format!("show|r{round} {member}|late"), &window, &log);
                window.widget().destroy();
            }
        }
        rows.sweep.finish();
    });
}

#[test]
fn present_shows_a_hidden_window_and_focuses_only_a_shown_one_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let mut rows = Rows {
            scene: &scene,
            root: root_window(),
            sweep: Sweep::new("present focus"),
            table: ProbeTable::parse(TABLE, KEY_FIELDS),
        };
        // gtk_window_present of a never shown window: HexTk's adapter exists once realized.
        let first = scene.window();
        let log = NameLog::watch_widget(&first.widget());
        first.widget().realize().unwrap();
        let native = first
            .native_adapter()
            .expect("a realized window has an adapter");
        wait(&scene, native.present()).unwrap();
        let widget = first.widget();
        assert!(scene.settle_until(|| widget.get_mapped()));
        scene.settle_for(LATE_SETTLE);
        rows.row("present|first|mapped", &first, &log);
        first.widget().destroy();
        scene.settle_for(Duration::from_millis(50));
        let (next, log) = rows.shown();
        scene.settle_for(LATE_SETTLE);
        rows.row("present|show after destroy|mapped", &next, &log);
        let native = next
            .native_adapter()
            .expect("a mapped window has an adapter");
        wait(&scene, native.present()).unwrap();
        scene.settle_for(LATE_SETTLE);
        rows.row("present|present shown|mapped", &next, &log);
        next.widget().destroy();
        rows.sweep.finish();
    });
}
