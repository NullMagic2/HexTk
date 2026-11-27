//! Module: hex_toolkit.tests.verify_gtk.k02.dialog
//! Purpose: Sweep the GtkDialog members through every dialog phase and its response and close
//! signals through the k01 signal steps, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each member row runs on a fresh DialogWindow placed like the probe's dialog
//! (probes/dialog_sweep.out from V/probes/gtk-k02/dialog_sweep.c). A destroyed area prints
//! "null" (GTK's areas are gone after destroy) and the action count of a destroyed area -1.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_k02_support::place_window;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::{DialogWindow, ResponseId};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/dialog_sweep.out");
const KEY_FIELDS: usize = 2;
const CLOSE_IDLE: Duration = Duration::from_millis(50);
const A: ResponseId = ResponseId::new(1);
const B: ResponseId = ResponseId::new(2);
const W: ResponseId = ResponseId::new(3);
const RESPONSE: ResponseId = ResponseId::new(5);
const MISSING: ResponseId = ResponseId::new(99);
/// The probe's "no widget" marker for a failed add.
const NO_RESPONSE: i32 = -99;
/// Destroyed-dialog rows under HexTk's terminal-destroy rule: adding action widgets and
/// emitting a response are refused (GTK packs into the disposed areas and emits response).
const DESTROYED_ROWS: [(&str, &str); 5] = [
    ("add_button", "null -1"),
    ("add_action_widget", "-1 -1"),
    ("get_response_for_widget", "-99 -1"),
    ("set_response_sensitive", "null"),
    ("response", "0 0"),
];

fn new_dialog(scene: &Scene) -> DialogWindow {
    let environment = scene.runtime().window_environment();
    let dialog = DialogWindow::with_environment(None, false, &environment).unwrap();
    dialog.window().set_default_size(100, 80).unwrap();
    dialog
}

fn actions(dialog: &DialogWindow) -> i32 {
    let area = dialog.get_action_area();
    if area.widget().is_destroyed() {
        return -1;
    }
    area.snapshot().children.len() as i32
}

fn response_of(dialog: &DialogWindow, button: &Button) -> i32 {
    dialog
        .get_response_for_widget(button.widget())
        .unwrap_or(ResponseId::NONE)
        .value()
}

/// Counts response emissions and keeps the last id.
fn count_responses(dialog: &DialogWindow) -> (Rc<Cell<i32>>, Rc<Cell<i32>>) {
    let (count, last) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (sink, id) = (count.clone(), last.clone());
    dialog.connect_response(move |(_, response)| {
        sink.set(sink.get() + 1);
        id.set(response.value());
    });
    (count, last)
}

type Member = fn(&Scene, &DialogWindow) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("add_button", |_, d| {
            let added = d.add_button("A", A).is_ok();
            format!("{} {}", if added { "button" } else { "null" }, actions(d))
        }),
        ("add_buttons", |_, d| {
            let _ = d.add_buttons(&[("A", A), ("B", B)]);
            actions(d).to_string()
        }),
        ("add_action_widget", |_, d| {
            let button = Button::new("W");
            let _ = d.add_action_widget(OwnedWidget::new(button.clone()), W);
            format!("{} {}", actions(d), response_of(d, &button))
        }),
        ("get_response_for_widget", |_, d| {
            let added = d.add_button("A", A).ok();
            let stranger = Button::new("s");
            let first = added.map_or(NO_RESPONSE, |button| response_of(d, &button));
            format!("{first} {}", response_of(d, &stranger))
        }),
        ("get_widget_for_response", |_, d| {
            let _ = d.add_button("A", A);
            let name = |id| d.get_widget_for_response(id).map_or("null", |_| "button");
            format!("{} {}", name(A), name(MISSING))
        }),
        ("set_default_response", |_, d| {
            let added = d.add_button("A", A).ok();
            let _ = d.set_default_response(A);
            match (d.window().get_default_button(), added) {
                (None, _) => "null",
                (Some(default), Some(button)) if same_widget(default.widget(), button.widget()) => {
                    "button"
                }
                _ => "other",
            }
            .to_owned()
        }),
        ("set_response_sensitive", |_, d| {
            let added = d.add_button("A", A).ok();
            let _ = d.set_response_sensitive(A, false);
            added.map_or("null".to_owned(), |b| b.widget().is_sensitive().to_string())
        }),
        ("get_content_area", |_, d| {
            let destroyed = d.get_content_area().widget().is_destroyed();
            if destroyed { "null" } else { "box" }.to_owned()
        }),
        ("get_action_area", |_, d| {
            let destroyed = d.get_action_area().widget().is_destroyed();
            if destroyed { "null" } else { "box" }.to_owned()
        }),
        ("get_header_bar", |_, d| {
            if d.get_header_bar().is_some() {
                "bar"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("response", |_, d| {
            let (count, last) = count_responses(d);
            let _ = d.response(RESPONSE);
            format!("{} {}", count.get(), last.get())
        }),
        ("close", |scene, d| {
            let (count, last) = count_responses(d);
            let _ = d.close();
            let now = count.get();
            scene.settle_for(CLOSE_IDLE);
            format!("{now} {} {}", count.get(), last.get())
        }),
        ("set_alternative_button_order", |_, d| {
            let buttons = d.add_buttons(&[("A", A), ("B", B)]).unwrap_or_default();
            let _ = d.set_alternative_button_order_from_array(&[B, A]);
            let area = d.get_action_area();
            if area.widget().is_destroyed() || buttons.is_empty() {
                return NO_RESPONSE.to_string();
            }
            let first = area
                .snapshot()
                .children
                .first()
                .map(|entry| entry.widget.clone());
            first
                .map_or(NO_RESPONSE, |widget| {
                    d.get_response_for_widget(&widget)
                        .unwrap_or(ResponseId::NONE)
                        .value()
                })
                .to_string()
        }),
        ("use-header-bar", |_, d| {
            i32::from(d.use_header_bar()).to_string()
        }),
    ]
}

/// Sweeps the named members through every dialog phase.
fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let dialog = new_dialog(&scene);
                place_window(&scene, &dialog.window(), phase);
                let got = run(&scene, &dialog);
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) =
                        DESTROYED_ROWS.iter().find(|(member, _)| *member == name)
                    {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
                dialog.window().widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn dialog_action_widgets_pack_and_order_like_gtk_in_every_phase() {
    sweep_members(
        "dialog action widgets",
        &[
            "add_button",
            "add_buttons",
            "add_action_widget",
            "set_alternative_button_order",
        ],
    );
}

#[test]
fn dialog_response_lookups_defaults_and_sensitivity_like_gtk() {
    sweep_members(
        "dialog response lookups",
        &[
            "get_response_for_widget",
            "get_widget_for_response",
            "set_default_response",
            "set_response_sensitive",
        ],
    );
}

#[test]
fn dialog_response_and_close_emit_like_gtk_in_every_phase() {
    sweep_members("dialog emissions", &["response", "close"]);
}

#[test]
fn dialog_areas_and_header_bar_answer_like_gtk_in_every_phase() {
    sweep_members(
        "dialog areas",
        &[
            "get_content_area",
            "get_action_area",
            "get_header_bar",
            "use-header-bar",
        ],
    );
}

type Trigger = fn(&DialogWindow);

#[test]
fn dialog_response_and_close_signals_dispatch_and_die_with_the_dialog_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("dialog signals");
        let signals: [(&str, Trigger); 2] = [
            ("response", |d| {
                let _ = d.response(RESPONSE);
            }),
            ("close", |d| {
                let _ = d.close();
            }),
        ];
        for (name, trigger) in signals {
            let dialog = new_dialog(&scene);
            place_window(&scene, &dialog.window(), Phase::Mapped);
            let connect = |dialog: &DialogWindow, action: Rc<dyn Fn(&DialogWindow)>| {
                if name == "response" {
                    dialog.connect_response(move |(d, _)| action(d))
                } else {
                    dialog.connect_close(move |d| action(d))
                }
            };
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&dialog, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&dialog);
            let mut rows = vec![("live", runs.get().to_string())];
            dialog.disconnect(id);
            runs.set(0);
            let own: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &dialog,
                Rc::new(move |d| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        d.disconnect(id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&dialog);
            trigger(&dialog);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let second = Rc::new(Cell::new(0));
            let sink = runs.clone();
            connect(
                &dialog,
                Rc::new(move |d| {
                    sink.set(sink.get() + 1);
                    d.window().widget().destroy();
                }),
            );
            let sink = second.clone();
            connect(&dialog, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&dialog);
            rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
            runs.set(0);
            second.set(0);
            trigger(&dialog);
            rows.push(("after", format!("{},{}", runs.get(), second.get())));
            for (step, got) in rows {
                let want = table.want(&format!("signal|{name} {step}"));
                sweep.check(name, step, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
