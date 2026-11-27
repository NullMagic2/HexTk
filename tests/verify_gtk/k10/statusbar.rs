//! Module: hex_toolkit.tests.verify_gtk.k10.statusbar
//! Purpose: Sweep GtkStatusbar context ids and message stack members, their text-pushed and
//! text-popped emissions and the shown label in every phase, guarded inputs and signal steps.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/statusbar.out (V/probes/gtk-k10/statusbar.c). Each row
//! places a fresh statusbar, takes context ids "one" and "two", runs one member and prints its
//! value, the label text and the emissions ("pushed <context> <text>"). GTK's disposed statusbar
//! has no label and still stacks messages and emits; terminal destroy refuses and emits nothing.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Log, SignalCase, check_signal};
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::statusbar::{Statusbar, StatusbarText};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/statusbar.out");
const ROWS: [&str; 11] = [
    "context ids",
    "push",
    "push two contexts",
    "pop top",
    "pop under",
    "pop empty",
    "remove top",
    "remove hidden",
    "remove_all top",
    "remove_all hidden",
    "getters",
];
/// GTK's disposed statusbar (label gone) stacks, returns ids and emits; terminal destroy refuses
/// (id 0, GTK's guarded default) and emits nothing. Context ids are lookups, kept as GTK's.
const DESTROYED_ROWS: [(&str, &str); 9] = [
    ("push", "0 label=none|[]"),
    ("push two contexts", "0 label=none|[]"),
    ("pop top", " label=none|[]"),
    ("pop under", " label=none|[]"),
    ("pop empty", " label=none|[]"),
    ("remove top", " label=none|[]"),
    ("remove hidden", " label=none|[]"),
    ("remove_all top", " label=none|[]"),
    ("remove_all hidden", " label=none|[]"),
];

fn record(bar: &Statusbar, log: &Log) {
    let entry = |name: &'static str, log: &Log| {
        let sink = log.clone();
        move |event: &StatusbarText| {
            let text = event.text.as_deref().unwrap_or("null");
            sink.push(&format!("{name} {} {text}", event.context_id));
        }
    };
    bar.connect_text_pushed(entry("pushed", log));
    bar.connect_text_popped(entry("popped", log));
}

/// The message label's text, "none" once the destroyed statusbar has no label (GTK's area).
fn label_text(bar: &Statusbar) -> String {
    if bar.widget().is_destroyed() {
        return "none".to_owned();
    }
    bar.label().text()
}

fn run(bar: &Statusbar, name: &str, log: &Log) -> String {
    let c1 = bar.get_context_id("one").unwrap_or(0);
    let c2 = bar.get_context_id("two").unwrap_or(0);
    let push = |context, text| bar.push(context, text).unwrap_or(0);
    match name {
        "context ids" => {
            return format!("{c1} {c2} {}", bar.get_context_id("one").unwrap_or(0));
        }
        "push" => return push(c1, "a").to_string(),
        "push two contexts" => {
            push(c1, "a");
            return push(c2, "b").to_string();
        }
        "pop top" | "pop under" => {
            push(c1, "a");
            push(c2, "b");
            log.take();
            let _ = bar.pop(if name == "pop top" { c2 } else { c1 });
        }
        "pop empty" => drop(bar.pop(c1)),
        "remove top" => {
            push(c1, "a");
            let message = push(c1, "b");
            log.take();
            let _ = bar.remove(c1, message);
        }
        "remove hidden" => {
            let message = push(c1, "a");
            push(c2, "b");
            log.take();
            let _ = bar.remove(c1, message);
        }
        "remove_all top" => {
            push(c2, "x");
            push(c1, "a");
            push(c1, "b");
            log.take();
            let _ = bar.remove_all(c1);
        }
        "remove_all hidden" => {
            push(c1, "a");
            push(c2, "b");
            log.take();
            let _ = bar.remove_all(c1);
        }
        _ => {}
    }
    String::new()
}

#[test]
fn statusbar_contexts_pushes_and_pops_act_and_emit_like_gtk_in_every_phase() {
    statusbar_rows(|name| !name.starts_with("remove"), "statusbar push and pop");
}

#[test]
fn statusbar_removals_act_and_emit_like_gtk_in_every_phase() {
    statusbar_rows(|name| name.starts_with("remove"), "statusbar removals");
}

fn statusbar_rows(select: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in ROWS {
                if !select(name) {
                    continue;
                }
                let bar = Statusbar::new().unwrap();
                let _placed = scene.place(&OwnedWidget::new(bar.clone()), phase);
                let log = Log::default();
                record(&bar, &log);
                let value = run(&bar, name, &log);
                let got = format!("{value} label={}|{}", label_text(&bar), log.take());
                let gtk = table.want(&format!("bar.{}|{name}", phase.label()));
                let want = match DESTROYED_ROWS.iter().find(|(row, _)| *row == name) {
                    Some((_, row)) if phase == Phase::Destroyed => row,
                    _ => gtk,
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn statusbar_guarded_inputs_and_signals_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("statusbar boundary and signals");
        let log = Log::default();
        let bar = Statusbar::new().unwrap();
        record(&bar, &log);
        let mut row = |key: &str, got: String| {
            let want = table.want(&format!("bound|{key}"));
            sweep.check(key, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        row(
            "context empty description",
            bar.get_context_id("").map_or(0, |id| id).to_string(),
        );
        let _ = bar.push(99, "foreign");
        row(
            "push unknown context",
            format!("label={}", label_text(&bar)),
        );
        let _ = bar.remove(99, 0);
        row("remove message 0", format!("label={}", label_text(&bar)));
        let _ = bar.remove(99, 12345);
        row(
            "remove unknown message",
            format!("label={}", label_text(&bar)),
        );
        let _ = bar.remove_all(7);
        row(
            "remove_all unknown context",
            format!("label={}", label_text(&bar)),
        );
        let _ = bar.push(99, "");
        row("push empty text", format!("label={}", label_text(&bar)));
        type Connect = fn(&Statusbar, Rc<dyn Fn()>) -> hex_toolkit::signal::HandlerId;
        type Trigger = fn(&Statusbar);
        let cases: [(&str, Connect, Trigger); 2] = [
            (
                "text-pushed",
                |b, h| b.connect_text_pushed(move |_| h()),
                |b| drop(b.push(1, "t")),
            ),
            (
                "text-popped",
                |b, h| b.connect_text_popped(move |_| h()),
                |b| drop(b.pop(1)),
            ),
        ];
        for (name, connect, trigger) in cases {
            let bar = Statusbar::new().unwrap();
            let _placed = scene.place(&OwnedWidget::new(bar.clone()), Phase::Mapped);
            let weak = bar.downgrade();
            let case = SignalCase {
                widget: bar.widget(),
                connect: Box::new({
                    let weak = weak.clone();
                    move |hook| weak.upgrade().map(|b| connect(&b, hook))
                }),
                disconnect: Rc::new({
                    let weak = weak.clone();
                    move |id| weak.upgrade().is_some_and(|b| b.disconnect(id))
                }),
                trigger: Box::new(move || {
                    if let Some(b) = weak.upgrade() {
                        trigger(&b);
                    }
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
        }
        sweep.finish();
    });
}
