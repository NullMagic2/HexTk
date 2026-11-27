//! Module: hex_toolkit.tests.verify_gtk.k02.info_bar
//! Purpose: Sweep the GtkInfoBar members through every child phase and its response and close
//! signals through the k01 signal steps, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each member runs on a fresh info bar placed as a scene child, recording the
//! result and the bar's notify names (probes/info_bar.out from V/probes/gtk-k02/info_bar.c).
//! A destroyed area prints "null" and its action count -1, as GTK's areas are gone.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::ResponseId;
use hex_toolkit::info_bar::{InfoBar, InfoBarMessageType};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/info_bar.out");
const KEY_FIELDS: usize = 2;
const A: ResponseId = ResponseId::new(1);
const B: ResponseId = ResponseId::new(2);
const W: ResponseId = ResponseId::new(3);
const RESPONSE: ResponseId = ResponseId::new(5);
/// Destroyed-bar rows under HexTk's terminal-destroy rule: a destroyed widget takes no new
/// notify handler (so no notification is seen) and refuses new action widgets.
const DESTROYED_ROWS: [(&str, &str); 3] = [
    ("set_message_type", "warning|[]"),
    ("add_button", "null -1|[]"),
    ("set_response_sensitive", "null|[]"),
];

fn nick(kind: InfoBarMessageType) -> &'static str {
    match kind {
        InfoBarMessageType::Info => "info",
        InfoBarMessageType::Warning => "warning",
        InfoBarMessageType::Question => "question",
        InfoBarMessageType::Error => "error",
        InfoBarMessageType::Other => "other",
    }
}

fn actions(bar: &InfoBar) -> i32 {
    let area = bar.get_action_area();
    if area.widget().is_destroyed() {
        return -1;
    }
    area.snapshot().children.len() as i32
}

fn responses(bar: &InfoBar) -> (Rc<Cell<i32>>, Rc<Cell<i32>>) {
    let (count, last) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (sink, id) = (count.clone(), last.clone());
    bar.connect_response(move |event| {
        sink.set(sink.get() + 1);
        id.set(event.response.value());
    });
    (count, last)
}

type Member = fn(&InfoBar) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("defaults", |b| {
            let flags = (b.get_show_close_button(), b.get_revealed());
            let (close, revealed) = (i32::from(flags.0), i32::from(flags.1));
            format!("{} {close} {revealed}", nick(b.get_message_type()))
        }),
        ("set_message_type", |b| {
            let _ = b.set_message_type(InfoBarMessageType::Warning);
            let _ = b.set_message_type(InfoBarMessageType::Warning);
            nick(b.get_message_type()).to_owned()
        }),
        ("set_show_close_button", |b| {
            let _ = b.set_show_close_button(true);
            let _ = b.set_show_close_button(true);
            b.get_show_close_button().to_string()
        }),
        ("set_revealed", |b| {
            let _ = b.set_revealed(false);
            let _ = b.set_revealed(false);
            b.get_revealed().to_string()
        }),
        ("add_button", |b| {
            let added = b.add_button("A", A).is_ok();
            format!("{} {}", if added { "button" } else { "null" }, actions(b))
        }),
        ("add_buttons", |b| {
            let _ = b.add_buttons(&[("A", A), ("B", B)]);
            actions(b).to_string()
        }),
        ("add_action_widget", |b| {
            let _ = b.add_action_widget(OwnedWidget::new(Button::new("W")), W);
            actions(b).to_string()
        }),
        ("set_response_sensitive", |b| {
            let added = b.add_button("A", A).ok();
            let _ = b.set_response_sensitive(A, false);
            added.map_or("null".to_owned(), |(_, button)| {
                button.widget().is_sensitive().to_string()
            })
        }),
        ("response", |b| {
            let (count, last) = responses(b);
            let _ = b.response(RESPONSE);
            format!("{} {}", count.get(), last.get())
        }),
        ("close without cancel", |b| {
            let (count, last) = responses(b);
            let _ = b.close();
            format!("{} {}", count.get(), last.get())
        }),
        ("close with cancel", |b| {
            let _ = b.add_button("C", ResponseId::CANCEL);
            let (count, last) = responses(b);
            let _ = b.close();
            format!("{} {}", count.get(), last.get())
        }),
        ("areas", |b| {
            let area = |destroyed: bool| if destroyed { "null" } else { "box" };
            let content = area(b.get_content_area().widget().is_destroyed());
            let action = area(b.get_action_area().widget().is_destroyed());
            format!("{content} {action}")
        }),
    ]
}

/// Sweeps the named members through every child phase.
fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let bar = InfoBar::new().expect("the info bar builds");
                let _placed = scene.place(&OwnedWidget::new(bar.clone()), phase);
                let notes = Notes::watch(&bar.widget());
                let got = format!("{}|{}", run(&bar), notes.take());
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) =
                        DESTROYED_ROWS.iter().find(|(member, _)| *member == name)
                    {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn info_bar_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_members(
        "info bar properties",
        &[
            "defaults",
            "set_message_type",
            "set_show_close_button",
            "set_revealed",
        ],
    );
}

#[test]
fn info_bar_action_widgets_pack_like_gtk_in_every_phase() {
    sweep_members(
        "info bar action widgets",
        &[
            "add_button",
            "add_buttons",
            "add_action_widget",
            "set_response_sensitive",
            "areas",
        ],
    );
}

#[test]
fn info_bar_response_and_close_emit_like_gtk_in_every_phase() {
    sweep_members(
        "info bar emissions",
        &["response", "close without cancel", "close with cancel"],
    );
}

type Connect = fn(&InfoBar, Rc<dyn Fn(&InfoBar)>) -> HandlerId;
type Trigger = fn(&InfoBar);

#[test]
fn info_bar_response_and_close_signals_dispatch_and_die_with_the_bar_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("info bar signals");
        let signals: [(&str, Connect, Trigger); 2] = [
            (
                "response",
                |bar, action| {
                    let owner = bar.clone();
                    bar.connect_response(move |_| action(&owner))
                },
                |bar| {
                    let _ = bar.response(RESPONSE);
                },
            ),
            (
                "close",
                |bar, action| {
                    let owner = bar.clone();
                    bar.connect_close(move |_| action(&owner))
                },
                |bar| {
                    let _ = bar.close();
                },
            ),
        ];
        for (name, connect, trigger) in signals {
            let bar = InfoBar::new().expect("the info bar builds");
            let _ = bar.add_button("C", ResponseId::CANCEL);
            let _placed = scene.place(&OwnedWidget::new(bar.clone()), Phase::Mapped);
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&bar, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&bar);
            let mut rows = vec![("live", runs.get().to_string())];
            bar.disconnect(id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &bar,
                Rc::new(move |b| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        b.disconnect(id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&bar);
            trigger(&bar);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let second = Rc::new(Cell::new(0));
            let sink = runs.clone();
            connect(
                &bar,
                Rc::new(move |b| {
                    sink.set(sink.get() + 1);
                    b.widget().destroy();
                }),
            );
            let sink = second.clone();
            connect(&bar, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&bar);
            rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
            runs.set(0);
            second.set(0);
            trigger(&bar);
            rows.push(("after", format!("{},{}", runs.get(), second.get())));
            for (step, got) in rows {
                let want = table.want(&format!("signal|{name} {step}"));
                sweep.check(name, step, format!("{got}|").as_str(), want);
            }
        }
        sweep.finish();
    });
}
