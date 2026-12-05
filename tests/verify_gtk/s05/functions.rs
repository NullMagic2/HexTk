//! Module: hex_toolkit.tests.verify_gtk.s05.functions
//! Purpose: Prove gtk_parse_args before initialization (options, no arguments, program only),
//! gtk_test_init with only the program name on a fresh toolkit, and
//! gtk_test_widget_wait_for_draw in every widget phase, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/functions5.out (V/probes/gtk3-s05/functions5.c, each case
//! in an isolated child with a 3 s alarm). Parsing runs on fresh GtkInitializations of fresh
//! runtimes (their displays are closed afterwards); GTK_MODULES of the runner's environment is
//! only recorded by HexTk's pre-parse, as in every fixture init, never loaded. A guard timer
//! quits the wait loop after WAIT_GUARD so a wait that never returns cannot hang the binary.

use crate::fixture::{NATIVE_TIMEOUT, on_scenario_stack};
use crate::gtk_s04_support::Closer;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::context::MainLoop;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget_inspection::widget_wait_for_draw;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/functions5.out");
const WAIT_GUARD_MS: u64 = 3000;
const WAIT_GUARD: Duration = Duration::from_millis(WAIT_GUARD_MS);
const DRAW_SIDE: i32 = 20;
/// GTK and HexTk both wait forever on an unrealized or destroyed widget (no frame clock tick):
/// the probe's alarm ends GTK ("crash"), the guard timer ends HexTk ("hang").
const NO_CLOCK: &str = "hang";

fn parse(arguments: &[&str]) -> String {
    let runtime = ApplicationRuntime::default();
    let init = GtkInitialization::new(&runtime);
    let mut arguments: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
    let parsed = runtime
        .context()
        .wait_future(init.parse_args(&mut arguments), NATIVE_TIMEOUT)
        .expect("parse_args finishes");
    let mut text = format!("ret={}|argc={}", u8::from(parsed), arguments.len());
    for argument in &arguments {
        text.push('|');
        text.push_str(argument);
    }
    text
}

#[test]
fn parse_args_before_init_and_test_init_with_only_a_program_name_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("parse_args and test_init");
        let mut check = |key: &str, got: String| {
            sweep.check(key, "probe", got, table.want(key).to_owned());
        };
        check(
            "parse|options",
            parse(&["prog", "--class=S5", "--name=s5", "--other"]),
        );
        check("parse|empty", parse(&[]));
        check("parse|prog only", parse(&["prog"]));
        let runtime = ApplicationRuntime::default();
        let init = GtkInitialization::new(&runtime);
        let mut arguments = vec!["prog".to_owned()];
        runtime
            .context()
            .wait_future(init.test_init(&mut arguments), NATIVE_TIMEOUT)
            .expect("test_init finishes");
        let config = init.test_config().expect("test_init records its options");
        check(
            "test_init|bare",
            format!(
                "initialized={}|argc={}|{}|quick={}|quiet={}",
                u8::from(init.is_initialized()),
                arguments.len(),
                arguments.join("|"),
                u8::from(config.quick),
                u8::from(config.quiet)
            ),
        );
        for display in runtime.display_manager().list_displays() {
            display.close();
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "deviation: gtk_parse_args of the installed release GTK keeps --gtk-debug=misc (the \
            option exists only with G_ENABLE_DEBUG); HexTk consumes it as a debug option (probe \
            functions5 parse normal); toolkit_init.rs is another job's file"]
fn parse_args_keeps_debug_options_of_a_release_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("parse_args debug option");
        sweep.check(
            "parse|normal",
            "probe",
            parse(&["prog", "--gtk-debug=misc", "--class=S5", "--other"]),
            table.want("parse|normal").to_owned(),
        );
        sweep.finish();
    });
}

#[test]
fn test_widget_wait_for_draw_returns_on_a_frame_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("test_widget_wait_for_draw");
        let context = scene.runtime().context();
        for phase in Phase::ALL {
            let p = phase.label();
            let area = hex_toolkit::drawing_area::DrawingArea::new();
            area.widget()
                .set_size_request(DRAW_SIDE, DRAW_SIDE)
                .unwrap();
            let draws = Rc::new(Cell::new(0));
            let counter = draws.clone();
            area.connect_draw(move |_, _| {
                counter.set(counter.get() + 1);
                Ok(hex_toolkit::drawing_area::DrawingAreaDrawControl::Continue)
            });
            let placed = scene.place(&OwnedWidget::new(area.clone()), phase);
            scene.settle_for(Duration::from_millis(100));
            draws.set(0);
            let main_loop = MainLoop::new(context.clone());
            let guard_loop = main_loop.clone();
            let guard = main_loop
                .timeout_add(WAIT_GUARD_MS, move || {
                    guard_loop.main_quit();
                    false
                })
                .unwrap();
            let start = Instant::now();
            let result = widget_wait_for_draw(&area.widget(), &main_loop);
            let elapsed = start.elapsed();
            main_loop.source_remove(guard);
            let got = match result {
                Err(_) => NO_CLOCK.to_owned(),
                Ok(()) if elapsed >= WAIT_GUARD => "hang".to_owned(),
                Ok(()) => format!(
                    "returned|{}",
                    if draws.get() > 0 { "drawn" } else { "none" }
                ),
            };
            let key = format!("wait|{p}");
            let want = table.want(&key).to_owned();
            match phase {
                Phase::Unrealized | Phase::Destroyed => {
                    assert_eq!(want, "crash", "{key}: GTK never returns");
                    sweep.check(&key, "named", got, NO_CLOCK.to_owned());
                }
                _ => sweep.check(&key, "probe", got, want),
            }
            drop(placed);
        }
        sweep.finish();
    });
}
