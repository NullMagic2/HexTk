//! Module: hex_toolkit.tests.verify_gtk.s06.app
//! Purpose: Check GtkApplication's active-window notifications while windows are added,
//! activated, removed and destroyed, and GtkToplevelAccessible children for unshown, popup,
//! transient, re-shown and destroyed windows, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: probes/app6.out (V/probes/gtk3-s06/app6.c). The probe's application registers
//! with no D-Bus connection at all (nothing exported or activated); here it registers on the
//! runner's private no-activation bus. GTK's window focus-in becomes Application::
//! window_activated, the native adapter's report. The probe reads atk_get_root(); here a
//! ToplevelAccessible of the scene's window environment.

use crate::fixture::on_scenario_stack;
use crate::gtk_s06_support::{Closer, Log, Rows};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::accessibility::ToplevelAccessible;
use hex_toolkit::application::Application;
use hex_toolkit::window::{Window, WindowType};
use std::time::Duration;

const TABLE: &str = include_str!("probes/app6.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);

fn title(window: &Window) -> String {
    window
        .title()
        .map_or("null".to_owned(), |title| title.to_string())
}

#[test]
fn application_notifies_active_window_on_each_add_activation_and_loss_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("application active-window notify");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let app = Application::new(Some("org.hextk.VerifyS06a"), scene.runtime()).unwrap();
        assert!(app.register().is_ok(), "the application registers");
        let log = Log::default();
        let sink = log.clone();
        app.connect_changed(move |name| sink.push(format!("n:{name}")));
        let (w1, w2) = (scene.window(), scene.window());
        w1.set_title(Some("w1")).unwrap();
        w2.set_title(Some("w2")).unwrap();
        let active = || {
            app.get_active_window()
                .map_or("null".to_owned(), |w| title(&w))
        };
        let row = |step: &str, rows: &mut Rows| {
            rows.check(
                &format!("app|{step}"),
                format!("{}|{}", log.take(), active()),
            );
        };
        let _ = app.add_window(&w1);
        row("add first", &mut rows);
        let _ = app.add_window(&w2);
        row("add second", &mut rows);
        let _ = app.add_window(&w2);
        row("add second again", &mut rows);
        w1.widget().show().unwrap();
        w2.widget().show().unwrap();
        assert!(scene.settle_until(|| w2.widget().get_mapped()));
        scene.settle_for(SETTLE);
        log.take();
        let _ = app.window_activated(&w1);
        row("focus first", &mut rows);
        let _ = app.window_activated(&w1);
        row("focus first again", &mut rows);
        // GTK's focus-out changes nothing.
        row("focus out first", &mut rows);
        let _ = app.remove_window(&w2);
        row("remove inactive second", &mut rows);
        let _ = app.remove_window(&w2);
        row("remove second again", &mut rows);
        let _ = app.add_window(&w2);
        row("add second back", &mut rows);
        w2.widget().destroy();
        scene.settle_for(SETTLE);
        row("destroy active second", &mut rows);
        w1.widget().destroy();
        scene.settle_for(SETTLE);
        row("destroy last", &mut rows);
        sweep.finish();
    });
}

fn titled(scene: &Scene, kind: WindowType, title: &str) -> Window {
    let environment = scene.runtime().window_environment();
    let window = Window::with_type_environment(kind, &environment).unwrap();
    window.set_title(Some(title)).unwrap();
    window
}

fn children(top: &ToplevelAccessible) -> String {
    let names: Vec<String> = top
        .get_children()
        .iter()
        .map(|window| {
            window
                .title()
                .map_or("untitled".to_owned(), |title| title.to_string())
        })
        .collect();
    format!(
        "{}|[{}]|n_children={}",
        names.len(),
        names.join(","),
        top.n_children()
    )
}

#[test]
fn toplevel_accessible_children_follow_edge_windows_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("toplevel accessible children");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let environment = scene.runtime().window_environment();
        let top = ToplevelAccessible::new(&environment, "s06").unwrap();
        let settle = || scene.settle_for(SETTLE);
        rows.check("top|start", children(&top));
        let a = titled(&scene, WindowType::Toplevel, "a");
        rows.check("top|unshown toplevel", children(&top));
        a.widget().show().unwrap();
        settle();
        rows.check("top|shown toplevel", children(&top));
        let popup = titled(&scene, WindowType::Popup, "popup");
        popup.widget().show().unwrap();
        settle();
        rows.check("top|shown popup", children(&top));
        let b = titled(&scene, WindowType::Toplevel, "b");
        b.set_transient_for(Some(&a)).unwrap();
        b.widget().show().unwrap();
        settle();
        rows.check("top|shown transient", children(&top));
        // The probe's tooltip-hinted popup: GTK lists it like any popup.
        let tip = titled(&scene, WindowType::Popup, "tip");
        tip.widget().show().unwrap();
        settle();
        rows.check("top|shown tooltip hint", children(&top));
        a.widget().show().unwrap();
        settle();
        rows.check("top|shown twice", children(&top));
        a.widget().hide().unwrap();
        settle();
        rows.check("top|hidden toplevel", children(&top));
        a.widget().show().unwrap();
        settle();
        rows.check("top|shown again", children(&top));
        b.widget().destroy();
        settle();
        rows.check("top|destroyed transient", children(&top));
        for window in [&a, &popup, &tip] {
            window.widget().destroy();
        }
        settle();
        rows.check("top|all destroyed", children(&top));
        sweep.finish();
    });
}
