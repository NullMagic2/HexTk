//! Module: hex_toolkit.tests.verify_gtk.k02.application
//! Purpose: Run GtkApplication's window list, accelerator, menu and session-property sequence
//! on an unregistered and on a registered application against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: The runner's private dbus-run-session bus hosts the registered application
//! (org.hextk.VerifyK02), as V/probes/gtk-k02/application.c does on its own private bus
//! (probes/application.out). Windows are scene toplevels w1 and w2 plus one ApplicationWindow;
//! the changed signal stands for GObject notify. Inhibition is left out (see the probe).

use crate::fixture::{on_scenario_stack, same_widget};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::application::{Application, ApplicationFlags, ApplicationMenu, ApplicationWindow};
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/application.out");
const KEY_FIELDS: usize = 2;
const APPLICATION_ID: &str = "org.hextk.VerifyK02";
const MISSING_WINDOW_ID: u32 = 999;

struct Run<'a> {
    app: Application,
    w1: &'a Window,
    w2: &'a Window,
    rows: RefCell<Vec<(String, String)>>,
    added: Rc<Cell<i32>>,
    removed: Rc<Cell<i32>>,
    notes: Rc<RefCell<Vec<&'static str>>>,
}

impl Run<'_> {
    fn row(&self, step: &str, value: impl ToString) {
        self.rows
            .borrow_mut()
            .push((step.to_owned(), value.to_string()));
    }

    fn who(&self, window: Option<&Window>) -> &'static str {
        match window {
            None => "null",
            Some(window) if same_widget(&window.widget(), &self.w1.widget()) => "w1",
            Some(window) if same_widget(&window.widget(), &self.w2.widget()) => "w2",
            Some(_) => "other",
        }
    }

    fn windows(&self) -> String {
        let names: Vec<&str> = self
            .app
            .get_windows()
            .iter()
            .map(|window| self.who(Some(window)))
            .collect();
        format!("[{}]", names.join(","))
    }

    fn active(&self) -> &'static str {
        self.who(self.app.get_active_window().as_ref())
    }

    fn notes(&self) -> String {
        let names: Vec<&str> = self
            .notes
            .take()
            .into_iter()
            .filter(|name| *name != "accelerators" && *name != "active-window")
            .collect();
        format!("[{}]", names.join(","))
    }
}

fn list(values: Vec<String>) -> String {
    format!("[{}]", values.join(","))
}

fn sequence(run: &Run) {
    let app = &run.app;
    run.row(
        "windows empty",
        format!("{} {}", run.windows(), run.active()),
    );
    let _ = app.add_window(run.w1);
    let (added, removed) = (&run.added, &run.removed);
    run.row(
        "add w1",
        format!("{} {} {}", run.windows(), run.active(), added.get()),
    );
    let _ = app.add_window(run.w1);
    run.row("add w1 again", format!("{} {}", run.windows(), added.get()));
    let _ = app.add_window(run.w2);
    run.row(
        "add w2",
        format!("{} {} {}", run.windows(), run.active(), added.get()),
    );
    let owner = run
        .w2
        .get_application()
        .is_some_and(|owner| owner.same_application(app));
    run.row("w2 application", if owner { "app" } else { "null" });
    let _ = app.remove_window(run.w2);
    run.row(
        "remove w2",
        format!("{} {} {}", run.windows(), run.active(), removed.get()),
    );
    let _ = app.remove_window(run.w2);
    run.row(
        "remove w2 again",
        format!("{} {}", run.windows(), removed.get()),
    );
    let _ = run.w2.set_application(Some(app));
    run.row(
        "set_application w2",
        format!("{} {}", run.windows(), added.get()),
    );
    let _ = run.w2.set_application(None);
    run.row(
        "set_application null",
        format!("{} {}", run.windows(), removed.get()),
    );
    match ApplicationWindow::new(app) {
        Ok(window) => {
            let id = window.get_id();
            let found = app
                .get_window_by_id(id)
                .is_some_and(|found| same_widget(&found.widget(), &window.window().widget()));
            let found = if found { "found" } else { "null" };
            run.row(
                "application window id",
                format!("{} {found}", i32::from(id > 0)),
            );
            let missing = app
                .get_window_by_id(MISSING_WINDOW_ID)
                .map_or("null", |_| "found");
            run.row("window_by_id 999", missing);
            window.window().widget().destroy();
        }
        Err(_) => {
            run.row("application window id", "0 null");
            run.row("window_by_id 999", "null");
        }
    }
    run.row(
        "destroy application window",
        format!("{} {}", run.windows(), removed.get()),
    );
    let quit = ["<Control>q".to_owned()];
    let _ = app.set_accels_for_action("app.quit", &quit);
    run.row(
        "set_accels app.quit",
        list(app.get_accels_for_action("app.quit")),
    );
    let actions = |accel: &str| list(app.get_actions_for_accel(accel).unwrap_or_default());
    run.row("actions_for_accel", actions("<Control>q"));
    run.row("actions_for_accel unused", actions("<Control>z"));
    run.row(
        "list_action_descriptions",
        list(app.list_action_descriptions()),
    );
    let _ = app.set_accels_for_action("app.quit", &[]);
    run.row(
        "set_accels empty",
        format!("{} ", list(app.get_accels_for_action("app.quit"))),
    );
    run.row(
        "descriptions after clear",
        list(app.list_action_descriptions()),
    );
    let _ = app.set_accels_for_action("app.target('x')", &quit);
    run.row(
        "set_accels with target",
        list(app.get_accels_for_action("app.target('x')")),
    );
    run.row(
        "accels unknown action",
        list(app.get_accels_for_action("app.nothing")),
    );
    let _ = app.add_accelerator("<Control>w", "app.close");
    run.row(
        "add_accelerator",
        list(app.get_accels_for_action("app.close")),
    );
    let _ = app.remove_accelerator("app.close");
    run.row(
        "remove_accelerator",
        list(app.get_accels_for_action("app.close")),
    );
    run.notes();
    let menu = |present: bool| if present { "menu" } else { "null" };
    run.row(
        "app_menu default",
        format!(
            "{} {}",
            menu(app.get_app_menu().is_some()),
            menu(app.get_menubar().is_some())
        ),
    );
    let model = ApplicationMenu::new(None, Vec::new()).expect("an empty menu builds");
    let _ = app.set_app_menu(Some(model.clone()));
    run.row(
        "set_app_menu",
        format!("{} {}", menu(app.get_app_menu().is_some()), run.notes()),
    );
    let _ = app.set_app_menu(Some(model.clone()));
    run.row(
        "set_app_menu same",
        format!("{} {}", menu(app.get_app_menu().is_some()), run.notes()),
    );
    let _ = app.set_menubar(Some(model));
    run.row(
        "set_menubar",
        format!("{} {}", menu(app.get_menubar().is_some()), run.notes()),
    );
    let _ = app.set_menubar(None);
    run.row(
        "set_menubar null",
        format!("{} {}", menu(app.get_menubar().is_some()), run.notes()),
    );
    run.row(
        "menu_by_id missing",
        menu(app.get_menu_by_id("nope").is_some()),
    );
    run.row("prefers_app_menu", i32::from(app.prefers_app_menu()));
    run.row(
        "session properties",
        format!(
            "{} {}",
            i32::from(app.get_register_session()),
            i32::from(app.get_screensaver_active())
        ),
    );
    app.set_register_session(true);
    run.row(
        "set register-session",
        format!("{} {}", i32::from(app.get_register_session()), run.notes()),
    );
    let _ = app.remove_window(run.w1);
}

const WINDOW_STEPS: [&str; 8] = [
    "windows",
    "add w",
    "w2",
    "remove w2",
    "set_application",
    "application window",
    "window_by_id",
    "destroy application window",
];
const ACCEL_STEPS: [&str; 7] = [
    "set_accels",
    "actions_for_accel",
    "list_action",
    "descriptions",
    "accels unknown",
    "add_accelerator",
    "remove_accelerator",
];
const MENU_STEPS: [&str; 7] = [
    "app_menu",
    "set_app_menu",
    "set_menubar",
    "menu_by_id",
    "prefers",
    "session",
    "set register",
];

fn run_phase(scene: &Scene, phase: &str, steps: &[&str], sweep: &mut Sweep, table: &ProbeTable) {
    let runtime = scene.runtime();
    let app = if phase == "registered" {
        let app =
            Application::with_flags(Some(APPLICATION_ID), ApplicationFlags::NON_UNIQUE, runtime)
                .expect("the application builds");
        let registered = app.register().is_ok() && app.is_registered();
        let want = table.want("registered|register");
        sweep.check(
            "register",
            phase,
            i32::from(registered).to_string().as_str(),
            want,
        );
        app
    } else {
        Application::new(None, runtime).expect("the application builds")
    };
    let (w1, w2) = (scene.window(), scene.window());
    let run = Run {
        app,
        w1: &w1,
        w2: &w2,
        rows: RefCell::default(),
        added: Rc::default(),
        removed: Rc::default(),
        notes: Rc::default(),
    };
    let sink = run.added.clone();
    run.app
        .connect_window_added(move |_| sink.set(sink.get() + 1));
    let sink = run.removed.clone();
    run.app
        .connect_window_removed(move |_| sink.set(sink.get() + 1));
    let sink = run.notes.clone();
    run.app
        .connect_changed(move |name| sink.borrow_mut().push(name));
    sequence(&run);
    for (step, got) in run.rows.take() {
        if !steps.iter().any(|prefix| step.starts_with(prefix)) {
            continue;
        }
        let want = table.want(&format!("{phase}|{step}"));
        sweep.check(&step, phase, got.as_str(), want);
    }
    w1.widget().destroy();
    w2.widget().destroy();
}

fn sweep_phase(title: &'static str, phase: &'static str, steps: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        run_phase(&scene, phase, steps, &mut sweep, &table);
        sweep.finish();
    });
}

#[test]
fn unregistered_application_refuses_windows_like_gtk() {
    sweep_phase("unregistered windows", "unregistered", &WINDOW_STEPS);
}

#[test]
fn unregistered_application_keeps_accelerators_like_gtk() {
    sweep_phase("unregistered accelerators", "unregistered", &ACCEL_STEPS);
}

#[test]
fn unregistered_application_refuses_menus_like_gtk() {
    sweep_phase("unregistered menus", "unregistered", &MENU_STEPS);
}

#[test]
fn registered_application_tracks_windows_like_gtk() {
    sweep_phase("registered windows", "registered", &WINDOW_STEPS);
}

#[test]
fn registered_application_maps_accelerators_like_gtk() {
    sweep_phase("registered accelerators", "registered", &ACCEL_STEPS);
}

#[test]
fn registered_application_menus_and_session_properties_notify_like_gtk() {
    sweep_phase("registered menus", "registered", &MENU_STEPS);
}
