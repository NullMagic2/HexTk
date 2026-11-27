//! Module: hex_toolkit.tests.verify_gtk.k02.functions
//! Purpose: Verify the core Gtk functions (main loop levels, pending events, iterations, quit
//! outside and inside nested loops, current event outside a dispatch, event widget, versions,
//! debug flags) against GTK 3.24. gtk_true/gtk_false have no HexTk function (a callback's bool
//! return plays them), so the probe's row is not compared.
//! Created: 2026-11-22
//! Architecture: GTK's process-wide main loop is a HexTk MainLoop (a fresh one, as quiet as the
//! probe's) and its event state the scene runtime's EventRuntime. Rows come from
//! probes/functions.out (V/probes/gtk-k02/functions.c). Nested loops run inside idle callbacks
//! with every wait bounded by the callbacks' own quits.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::application::{
    check_version, get_binary_age, get_interface_age, get_major_version, get_micro_version,
    get_minor_version,
};
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventType};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/functions.out");
const KEY_FIELDS: usize = 2;
/// Upper bound on draining iterations before the sweep starts.
const MAX_DRAIN: usize = 1000;

fn drain(main_loop: &MainLoop) {
    for _ in 0..MAX_DRAIN {
        if !main_loop.events_pending() {
            return;
        }
        let _ = main_loop.main_iteration_do(false);
    }
}

fn bit(value: bool) -> i32 {
    i32::from(value)
}

/// Runs the main-loop sequence and checks the cases that start with one of the prefixes.
fn sweep_main(title: &'static str, prefixes: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        // GTK's default loop has nothing else to dispatch in the probe; a fresh context keeps
        // display traffic from taking the iteration ahead of the idle.
        let main_loop = MainLoop::new(MainContext::new());
        let mut rows: Vec<(&str, String)> = Vec::new();
        drain(&main_loop);
        rows.push(("main_level outside", main_loop.main_level().to_string()));
        rows.push((
            "events_pending idle",
            bit(main_loop.events_pending()).to_string(),
        ));
        let runs = Rc::new(Cell::new(0));
        let sink = runs.clone();
        main_loop
            .idle_add(move || {
                sink.set(sink.get() + 1);
                false
            })
            .unwrap();
        rows.push((
            "events_pending queued",
            bit(main_loop.events_pending()).to_string(),
        ));
        let quit = main_loop.main_iteration_do(false).unwrap_or(false);
        rows.push((
            "main_iteration_do queued",
            format!("{} {}", bit(quit), runs.get()),
        ));
        let quit = main_loop.main_iteration_do(false).unwrap_or(false);
        rows.push((
            "main_iteration_do empty",
            format!("{} {}", bit(quit), runs.get()),
        ));
        main_loop.main_quit();
        rows.push(("main_quit outside", main_loop.main_level().to_string()));
        let levels: Rc<RefCell<Vec<usize>>> = Rc::default();
        let (outer_loop, outer_levels) = (main_loop.clone(), levels.clone());
        main_loop
            .idle_add(move || {
                outer_levels.borrow_mut().push(outer_loop.main_level());
                let (inner_loop, inner_levels) = (outer_loop.clone(), outer_levels.clone());
                let _ = outer_loop.idle_add(move || {
                    inner_levels.borrow_mut().push(inner_loop.main_level());
                    inner_loop.main_quit();
                    false
                });
                let _ = outer_loop.main();
                outer_levels.borrow_mut().push(outer_loop.main_level());
                outer_loop.main_quit();
                false
            })
            .unwrap();
        main_loop.main().unwrap();
        levels.borrow_mut().push(main_loop.main_level());
        let levels: Vec<String> = levels.take().iter().map(usize::to_string).collect();
        rows.push(("nested levels", levels.join(" ")));
        runs.set(0);
        let result = Rc::new(Cell::new(false));
        let (inner_loop, sink, counter) = (main_loop.clone(), result.clone(), runs.clone());
        main_loop
            .idle_add(move || {
                inner_loop.main_quit();
                let counter = counter.clone();
                let _ = inner_loop.idle_add(move || {
                    counter.set(counter.get() + 1);
                    false
                });
                sink.set(inner_loop.main_iteration_do(false).unwrap_or(false));
                false
            })
            .unwrap();
        main_loop.main().unwrap();
        rows.push((
            "main_iteration_do after quit",
            format!("{} {}", bit(result.get()), runs.get()),
        ));
        let mut sweep = Sweep::new(title);
        for (case, got) in rows {
            if !prefixes.iter().any(|prefix| case.starts_with(prefix)) {
                continue;
            }
            sweep.check(
                case,
                "main",
                got.as_str(),
                table.want(&format!("main|{case}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn main_loop_levels_and_quits_outside_and_inside_nested_loops_like_gtk() {
    sweep_main("main loop levels", &["main_level", "main_quit", "nested"]);
}

#[test]
fn main_loop_pending_events_and_iterations_answer_like_gtk() {
    sweep_main(
        "main loop iterations",
        &["events_pending", "main_iteration_do"],
    );
}

#[test]
fn current_event_queries_versions_and_debug_flags_answer_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let runtime = scene.runtime();
        let events = runtime
            .event_runtime()
            .expect("the scene has an event runtime");
        let current = if events.get_current_event().is_some() {
            "event"
        } else {
            "null"
        };
        let device = if events.get_current_event_device().is_some() {
            "device"
        } else {
            "null"
        };
        let state = bit(events.get_current_event_state().is_some());
        let time = events.get_current_event_time();
        let windowless = GdkEvent::new(GdkEventType::KeyPress);
        let widget = events
            .get_event_widget(&windowless)
            .map_or("null", |_| "widget");
        let check = |major, minor, micro| check_version(major, minor, micro).unwrap_or("null");
        let rows = [
            (
                "event|current outside",
                format!("{current} {time} {state} {device}"),
            ),
            ("event|event_widget windowless", widget.to_owned()),
            (
                "version|numbers",
                format!(
                    "{} {} {} {} {}",
                    get_major_version(),
                    get_minor_version(),
                    get_micro_version(),
                    get_binary_age(),
                    get_interface_age()
                ),
            ),
            ("version|check 3.0.0", check(3, 0, 0).to_owned()),
            ("version|check 3.24.52", check(3, 24, 52).to_owned()),
            ("version|check 3.24.99", check(3, 24, 99).to_owned()),
            ("version|check 3.99.0", check(3, 99, 0).to_owned()),
            ("version|check 2.0.0", check(2, 0, 0).to_owned()),
            ("version|check 4.0.0", check(4, 0, 0).to_owned()),
            (
                "debug|get_debug_flags",
                runtime.get_debug_flags().to_string(),
            ),
        ];
        let mut sweep = Sweep::new("core functions");
        for (key, got) in rows {
            sweep.check(key, "function", got.as_str(), table.want(key));
        }
        sweep.finish();
    });
}
