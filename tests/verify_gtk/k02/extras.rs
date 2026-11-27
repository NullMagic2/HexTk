//! Module: hex_toolkit.tests.verify_gtk.k02.extras
//! Purpose: Verify GtkApplicationWindow's menubar and help-overlay members on an unregistered
//! application, and window calls with no visible effect (same screen, startup id, wmclass,
//! user reference count), against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Rows from probes/window_extras.out (V/probes/gtk-k02/window_extras.c): the
//! value and the notify names of each step. The application is never registered, so no bus is
//! used.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::sweep::{Notes, ProbeTable, Scene, Sweep};
use hex_toolkit::application::{Application, ApplicationWindow};
use hex_toolkit::window_group::list_toplevels;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/window_extras.out");
const KEY_FIELDS: usize = 2;

#[test]
#[ignore = "open: ApplicationWindow::new refuses an application before startup; GTK creates the window (and warns that it cannot be added)"]
fn application_window_menubar_and_help_overlay_round_trip_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let app = Application::new(None, scene.runtime()).expect("the application builds");
        let window = ApplicationWindow::new(&app).expect("the application window builds");
        let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let sink = notes.clone();
        window.connect_changed(move |name| sink.borrow_mut().push(name));
        let take = || format!("[{}]", notes.take().join(","));
        let bit = |value: bool| i32::from(value);
        let overlay = |w: &ApplicationWindow| {
            if w.get_help_overlay().is_some() {
                "overlay"
            } else {
                "null"
            }
        };
        let mut rows = vec![(
            "defaults",
            format!(
                "{} {} {}|[]",
                bit(window.get_show_menubar()),
                window.get_id(),
                overlay(&window)
            ),
        )];
        let _ = window.set_show_menubar(false);
        rows.push((
            "show_menubar off",
            format!("{}|{}", bit(window.get_show_menubar()), take()),
        ));
        let _ = window.set_show_menubar(false);
        rows.push((
            "show_menubar same",
            format!("{}|{}", bit(window.get_show_menubar()), take()),
        ));
        let help = scene.window();
        let _ = window.set_help_overlay(Some(&help));
        rows.push((
            "set_help_overlay",
            format!("{}|{}", overlay(&window), take()),
        ));
        let _ = window.set_help_overlay(None);
        rows.push((
            "set_help_overlay null",
            format!("{}|{}", overlay(&window), take()),
        ));
        window.window().widget().destroy();
        rows.push((
            "destroyed",
            format!("{}|[]", bit(window.get_show_menubar())),
        ));
        help.widget().destroy();
        let mut sweep = Sweep::new("application window");
        for (case, got) in rows {
            sweep.check(
                case,
                "appwindow",
                got.as_str(),
                table.want(&format!("appwindow|{case}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn window_screen_startup_id_wmclass_and_user_reference_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = scene.runtime().window_environment();
        let screen = environment
            .default_screen()
            .expect("the scene has a screen");
        let window = scene.window();
        let notes = Notes::watch(&window.widget());
        let mut rows = Vec::new();
        let _ = wait(&scene, window.set_screen(&screen));
        let same = window
            .get_screen()
            .is_some_and(|current| current.identity() == screen.identity());
        let same = if same { "default" } else { "other" };
        rows.push(("set_screen same", format!("{same}|{}", notes.take())));
        let _ = wait(&scene, window.set_startup_id(Some("k02-id")));
        rows.push(("set_startup_id", format!("ok|{}", notes.take())));
        let _ = window.set_wmclass(Some("name"), Some("Class"));
        rows.push(("set_wmclass", format!("ok|{}", notes.take())));
        let before = list_toplevels(&environment).len() as i64;
        window.set_has_user_ref_count(false);
        let after = list_toplevels(&environment).len() as i64;
        rows.push(("set_has_user_ref_count", format!("{}|[]", after - before)));
        window.widget().destroy();
        let mut sweep = Sweep::new("window extras");
        for (case, got) in rows {
            sweep.check(
                case,
                "window",
                got.as_str(),
                table.want(&format!("window|{case}")),
            );
        }
        sweep.finish();
    });
}
