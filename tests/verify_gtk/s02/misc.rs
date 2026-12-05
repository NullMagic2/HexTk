//! Module: hex_toolkit.tests.verify_gtk.s02.misc
//! Purpose: Verify gtk_window_set_default_icon through the life of windows mapped before and
//! after it (the _NET_WM_ICON each publishes), and GtkApplication's active-window value through
//! added, removed and destroyed windows, against GTK 3.24.
//! Created: 2026-11-30
//! Architecture: probes/misc3.out (V/probes/gtk3-s02/misc3.c) for the default icon, read back
//! with xprop on the runner's Xvfb. Probes never register a GApplication (gtk-k13 rule): the
//! active-window rows are gtk-k02's registered rows (k02/probes/application.out); GTK's active
//! window is the head of its window list, so a destroyed window's removal moves it on.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_r02_support::{pixels, tag, tagged};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::application::Application;
use hex_toolkit::window::Window;
use std::process::{Command, Stdio};
use std::time::Duration;

const TABLE: &str = include_str!("probes/misc3.out");
const K02_APPLICATION: &str = include_str!("../k02/probes/application.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(50);

/// The first icon xprop prints for the window's _NET_WM_ICON ("WxH"), none, or unrealized.
fn net_icon(window: &Window) -> String {
    let Some(native) = window.widget().get_window() else {
        return "unrealized".to_owned();
    };
    let id = native.native_window().id().to_string();
    let output = Command::new("xprop")
        .args(["-id", &id, "_NET_WM_ICON"])
        .stdin(Stdio::null())
        .output()
        .expect("xprop runs");
    let text = String::from_utf8_lossy(&output.stdout);
    let Some(start) = text.find("Icon (") else {
        return "none".to_owned();
    };
    let inner = &text[start + "Icon (".len()..];
    let end = inner.find(')').unwrap_or(inner.len());
    inner[..end].replace(' ', "")
}

fn mapped(scene: &Scene) -> Window {
    let window = scene.window();
    window.widget().show().unwrap();
    assert!(scene.settle_until(|| window.widget().get_mapped()));
    scene.settle_for(SETTLE);
    window
}

/// GTK marks a window as using the default icon only when one existed at its realize, so a
/// later default does not reach a window mapped before it (see the ignored test).
const OPEN_ICON_ROWS: [&str; 1] = ["existing windows"];

#[test]
fn default_icon_reaches_windows_realized_after_it_and_those_without_their_own_like_gtk() {
    default_icon_rows(false);
}

#[test]
fn default_icon_skips_windows_realized_without_one_like_gtk() {
    default_icon_rows(true);
}

fn default_icon_rows(open: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let environment = scene.runtime().window_environment();
        let mut sweep = Sweep::new("default icon");
        let row = |sweep: &mut Sweep, case: &str, got: String| {
            if OPEN_ICON_ROWS.contains(&case) == open {
                let key = format!("default icon|{case}");
                sweep.check(case, "default icon", got.as_str(), table.want(&key));
            }
        };
        let before = mapped(&scene);
        let own = mapped(&scene);
        let _ = wait(&scene, own.set_icon(Some(pixels(16))));
        scene.settle_for(SETTLE);
        row(
            &mut sweep,
            "before set",
            format!("{} {}", net_icon(&before), net_icon(&own)),
        );
        let _ = wait(&scene, environment.set_default_icon(pixels(24)));
        scene.settle_for(SETTLE);
        row(
            &mut sweep,
            "existing windows",
            format!("{} {}", net_icon(&before), net_icon(&own)),
        );
        let after = mapped(&scene);
        row(&mut sweep, "new window", net_icon(&after));
        let unrealized = scene.window();
        let got = format!(
            "{} {}",
            net_icon(&unrealized),
            i32::from(unrealized.get_icon().is_some())
        );
        row(&mut sweep, "unrealized window", got);
        after.widget().destroy();
        let later = mapped(&scene);
        row(&mut sweep, "after a window destroyed", net_icon(&later));
        let _ = wait(&scene, own.set_icon(None));
        scene.settle_for(SETTLE);
        row(&mut sweep, "own icon cleared", net_icon(&own));
        for window in [before, own, unrealized, later] {
            window.widget().destroy();
        }
        sweep.finish();
    });
}

#[test]
fn application_active_window_follows_the_window_list_and_destroyed_windows_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(K02_APPLICATION, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let app = Application::new(Some("org.hextk.VerifyS02c"), scene.runtime()).unwrap();
        assert!(app.register().is_ok(), "the application registers");
        let (w1, w2) = (scene.window(), scene.window());
        let (t1, t2) = (tag(&w1.widget()), tag(&w2.widget()));
        let who = |window: Option<Window>| match window {
            None => "null",
            Some(window) if tagged(&window.widget(), &t1) => "w1",
            Some(window) if tagged(&window.widget(), &t2) => "w2",
            Some(_) => "other",
        };
        // The active window is the last field of k02's rows that print it.
        let want = |step: &str, field: usize| {
            let row = table.want(&format!("registered|{step}"));
            row.split(' ').nth(field).unwrap_or_default().to_owned()
        };
        let mut sweep = Sweep::new("application active-window");
        sweep.check(
            "windows empty",
            "value",
            who(app.get_active_window()),
            want("windows empty", 1).as_str(),
        );
        let _ = app.add_window(&w1);
        sweep.check(
            "add w1",
            "value",
            who(app.get_active_window()),
            want("add w1", 1).as_str(),
        );
        let _ = app.add_window(&w2);
        sweep.check(
            "add w2",
            "value",
            who(app.get_active_window()),
            want("add w2", 1).as_str(),
        );
        let _ = app.remove_window(&w2);
        sweep.check(
            "remove w2",
            "value",
            who(app.get_active_window()),
            want("remove w2", 1).as_str(),
        );
        let _ = app.add_window(&w2);
        w2.widget().destroy();
        scene.settle_for(SETTLE);
        // k02's "destroy application window" row: the destroyed window leaves the list.
        let list = want("destroy application window", 0);
        sweep.check(
            "destroyed active window",
            "lifecycle",
            format!("[{}]", who(app.get_active_window())),
            list,
        );
        w1.widget().destroy();
        scene.settle_for(SETTLE);
        sweep.check(
            "all destroyed",
            "lifecycle",
            who(app.get_active_window()),
            "null",
        );
        sweep.finish();
    });
}
