//! Module: hex_toolkit.tests.verify_gtk.r02.application_more
//! Purpose: Verify GtkApplication's query-end handlers, the release of handlers at the last
//! reference, the refusal of windows before registration, the window_added/window_removed class
//! handlers, and GtkApplicationWindow's menubar, help overlay and id through destroy.
//! Created: 2026-11-26
//! Architecture: Probes never register a GApplication (gtk-k13 rule): registered rows come from
//! gtk-k02's application.out and window_extras.out, unregistered ones from probes/app_more.out
//! (V/probes/gtk2-r02/app_more.c). HexTk applications here are NON_UNIQUE on the runner's
//! private no-activation bus and own no name.

use crate::fixture::on_scenario_stack;
use crate::gtk_r02_support::{tag, tagged};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::AcceleratorPolicy;
use hex_toolkit::application::{
    Application, ApplicationClass, ApplicationError, ApplicationFlags, ApplicationWindow,
};
use hex_toolkit::shortcuts_window::ShortcutsWindow;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const APP_MORE: &str = include_str!("probes/app_more.out");
const K02_APPLICATION: &str = include_str!("../k02/probes/application.out");
const K02_EXTRAS: &str = include_str!("../k02/probes/window_extras.out");
const KEY_FIELDS: usize = 2;
const APPLICATION_ID: &str = "org.hextk.VerifyR02";

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    format!("[{}]", log.take().join(","))
}

/// Counts its own drops: each handler closure owns one.
struct Released(Rc<Cell<u32>>);

impl Drop for Released {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[test]
fn query_end_handlers_run_in_order_disconnect_themselves_and_connect_others_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(APP_MORE, KEY_FIELDS);
        let scene = Scene::open();
        let app = Application::new(Some(APPLICATION_ID), scene.runtime()).unwrap();
        let log: Log = Rc::default();
        let mut rows = Vec::new();
        let named = |name: &'static str, log: &Log| {
            let sink = log.clone();
            move |_: &()| sink.borrow_mut().push(name.to_owned())
        };
        let a = app.connect_query_end(named("a", &log));
        let b = app.connect_query_end(named("b", &log));
        app.query_end();
        rows.push(("order", take(&log)));
        app.disconnect(a);
        app.disconnect(b);
        let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
        let (sink, slot, weak) = (log.clone(), own.clone(), app.downgrade());
        let id = app.connect_query_end(move |_| {
            sink.borrow_mut().push("self".to_owned());
            if let (Some(id), Some(app)) = (slot.get(), weak.upgrade()) {
                app.disconnect(id);
            }
        });
        own.set(Some(id));
        let a = app.connect_query_end(named("a", &log));
        app.query_end();
        rows.push(("self-off first", take(&log)));
        app.query_end();
        rows.push(("self-off second", take(&log)));
        app.disconnect(a);
        let connected = Rc::new(Cell::new(false));
        let (sink, flag, weak, extra) =
            (log.clone(), connected.clone(), app.downgrade(), log.clone());
        app.connect_query_end(move |_| {
            sink.borrow_mut().push("connector".to_owned());
            if !flag.replace(true) {
                if let Some(app) = weak.upgrade() {
                    let extra = extra.clone();
                    app.connect_query_end(move |_| extra.borrow_mut().push("b".to_owned()));
                }
            }
        });
        app.query_end();
        rows.push(("connect in handler first", take(&log)));
        app.query_end();
        rows.push(("connect in handler second", take(&log)));
        drop(app);

        let other = Application::new(Some("org.hextk.VerifyR02b"), scene.runtime()).unwrap();
        let released = Rc::new(Cell::new(0));
        let guard = Released(released.clone());
        other.connect_query_end(move |_| {
            let _ = &guard;
        });
        let guard = Released(released.clone());
        other.connect_window_added(move |_| {
            let _ = &guard;
        });
        let guard = Released(released.clone());
        other.connect_window_removed(move |_| {
            let _ = &guard;
        });
        drop(other);
        let mut sweep = Sweep::new("query-end");
        for (step, got) in rows {
            sweep.check(
                step,
                "query-end",
                got.as_str(),
                table.want(&format!("query-end|{step}")),
            );
        }
        sweep.check(
            "unref",
            "release",
            released.get().to_string().as_str(),
            table.want("release|unref"),
        );
        sweep.finish();
    });
}

/// Logs the class handlers and chains up to the defaults.
struct LogClass(Log);

impl ApplicationClass for LogClass {
    fn window_added(
        &self,
        application: &Application,
        window: &Window,
    ) -> Result<(), ApplicationError> {
        self.0.borrow_mut().push("class:added".to_owned());
        application.window_added_default(window)
    }

    fn window_removed(
        &self,
        application: &Application,
        window: &Window,
    ) -> Result<(), ApplicationError> {
        self.0.borrow_mut().push("class:removed".to_owned());
        application.window_removed_default(window)
    }
}

#[test]
fn an_unregistered_application_refuses_windows_without_running_its_class_handlers_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(APP_MORE, KEY_FIELDS);
        let scene = Scene::open();
        let log: Log = Rc::default();
        let app = Application::with_class(
            Some(APPLICATION_ID),
            scene.runtime(),
            Rc::new(LogClass(log.clone())),
        )
        .unwrap();
        let window = scene.window();
        let _ = app.add_window(&window);
        let owner = if window.get_application().is_some() {
            "app"
        } else {
            "null"
        };
        let mut sweep = Sweep::new("unregistered application windows");
        sweep.check(
            "add_window",
            "unregistered",
            format!("{} {owner}", app.get_windows().len()).as_str(),
            table.want("unregistered|add_window"),
        );
        let _ = app.remove_window(&window);
        sweep.check(
            "remove_window stranger",
            "unregistered",
            app.get_windows().len().to_string().as_str(),
            table.want("unregistered|remove_window stranger"),
        );
        sweep.check("class handlers", "unregistered", take(&log).as_str(), "[]");
        window.widget().destroy();
        sweep.finish();
    });
}

/// k02's registered rows give the window-added and window-removed counts after each step;
/// the class handlers run exactly once per emission, before the handlers (RUN_FIRST).
#[test]
fn registered_window_added_and_removed_class_handlers_run_once_per_emission_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(K02_APPLICATION, KEY_FIELDS);
        let scene = Scene::open();
        let log: Log = Rc::default();
        let app = Application::with_class(
            Some(APPLICATION_ID),
            scene.runtime(),
            Rc::new(LogClass(log.clone())),
        )
        .unwrap();
        let _ = app.set_flags(ApplicationFlags::NON_UNIQUE);
        assert!(
            app.register().is_ok() && app.is_registered(),
            "the application registers"
        );
        let sink = log.clone();
        app.connect_window_added(move |_| sink.borrow_mut().push("handler:added".to_owned()));
        let sink = log.clone();
        app.connect_window_removed(move |_| sink.borrow_mut().push("handler:removed".to_owned()));
        let (w1, w2) = (scene.window(), scene.window());
        let count =
            |log: &Log, entry: &str| log.borrow().iter().filter(|e| e.as_str() == entry).count();
        let last = |row: &str| -> String {
            table
                .want(&format!("registered|{row}"))
                .rsplit(' ')
                .next()
                .unwrap()
                .to_owned()
        };
        let mut sweep = Sweep::new("registered window class handlers");
        let check = |sweep: &mut Sweep, step: &str, entry: &str| {
            sweep.check(
                step,
                "registered",
                count(&log, entry).to_string(),
                last(step),
            );
        };
        let _ = app.add_window(&w1);
        check(&mut sweep, "add w1", "class:added");
        let _ = app.add_window(&w1);
        check(&mut sweep, "add w1 again", "class:added");
        let _ = app.add_window(&w2);
        check(&mut sweep, "add w2", "class:added");
        let _ = app.remove_window(&w2);
        check(&mut sweep, "remove w2", "class:removed");
        let _ = app.remove_window(&w2);
        check(&mut sweep, "remove w2 again", "class:removed");
        let order: Vec<String> = log.borrow().iter().take(2).cloned().collect();
        sweep.check(
            "order",
            "registered",
            order.join(","),
            "class:added,handler:added".to_owned(),
        );
        // A destroyed member leaves the application through window-removed (lifecycle).
        log.take();
        w1.widget().destroy();
        sweep.check(
            "destroyed member",
            "registered",
            take(&log),
            "[class:removed,handler:removed]".to_owned(),
        );
        sweep.check(
            "windows after destroy",
            "registered",
            app.get_windows().len(),
            0,
        );
        w2.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn application_window_menubar_help_overlay_and_id_follow_gtk_through_destroy() {
    on_scenario_stack(|| {
        let extras = ProbeTable::parse(K02_EXTRAS, KEY_FIELDS);
        let registered = ProbeTable::parse(K02_APPLICATION, KEY_FIELDS);
        let scene = Scene::open();
        let app = Application::with_flags(
            Some(APPLICATION_ID),
            ApplicationFlags::NON_UNIQUE,
            scene.runtime(),
        )
        .unwrap();
        assert!(app.register().is_ok(), "the application registers");
        let window = ApplicationWindow::new(&app).expect("a started application takes windows");
        let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let sink = notes.clone();
        window.connect_changed(move |name| sink.borrow_mut().push(name));
        let take_notes = || format!("[{}]", notes.take().join(","));
        let bit = |value: bool| i32::from(value);
        let overlay = |w: &ApplicationWindow| {
            if w.get_help_overlay().is_some() {
                "overlay"
            } else {
                "null"
            }
        };
        // GTK's unregistered window reads id 0; a registered one has an id (k02's registered
        // "application window id" row: 1 = an id was given and finds the window).
        let id_given = registered
            .want("registered|application window id")
            .split(' ')
            .next()
            .unwrap()
            .to_owned();
        let default_menubar = extras
            .want("appwindow|defaults")
            .split(' ')
            .next()
            .unwrap()
            .to_owned();
        let mut sweep = Sweep::new("application window");
        sweep.check(
            "defaults",
            "registered",
            format!(
                "{} {} {}",
                bit(window.get_show_menubar()),
                bit(window.get_id() > 0),
                overlay(&window)
            ),
            format!("{default_menubar} {id_given} null"),
        );
        let window_tag = tag(&window.window().widget());
        let found = app
            .get_window_by_id(window.get_id())
            .is_some_and(|found| tagged(&found.widget(), &window_tag));
        sweep.check("window_by_id", "registered", found, true);
        take_notes();
        let mut rows = Vec::new();
        let _ = window.set_show_menubar(false);
        rows.push((
            "show_menubar off",
            format!("{}|{}", bit(window.get_show_menubar()), take_notes()),
        ));
        let _ = window.set_show_menubar(false);
        rows.push((
            "show_menubar same",
            format!("{}|{}", bit(window.get_show_menubar()), take_notes()),
        ));
        // The probe's overlay is a GtkShortcutsWindow, as set_help_overlay requires.
        let runtime = scene
            .runtime()
            .event_runtime()
            .expect("the scene has native services");
        let shortcuts = ShortcutsWindow::new(&runtime, AcceleratorPolicy::default(), || 0).unwrap();
        let help = shortcuts.window();
        let _ = window.set_help_overlay(Some(&help));
        rows.push((
            "set_help_overlay",
            format!("{}|{}", overlay(&window), take_notes()),
        ));
        let _ = window.set_help_overlay(None);
        rows.push((
            "set_help_overlay null",
            format!("{}|{}", overlay(&window), take_notes()),
        ));
        window.window().widget().destroy();
        rows.push((
            "destroyed",
            format!("{}|{}", bit(window.get_show_menubar()), take_notes()),
        ));
        for (case, got) in rows {
            sweep.check(
                case,
                "registered",
                got.as_str(),
                extras.want(&format!("appwindow|{case}")),
            );
        }
        // Terminal destroy: the destroyed window leaves the application and refuses a write.
        sweep.check(
            "windows after destroy",
            "registered",
            app.get_windows().len(),
            0,
        );
        let refused = window.set_show_menubar(true).is_err() || !window.get_show_menubar();
        sweep.check("show_menubar after destroy", "registered", refused, true);
        help.widget().destroy();
        sweep.finish();
    });
}
