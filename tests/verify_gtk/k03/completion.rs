//! Module: hex_toolkit.tests.verify_gtk.k03.completion
//! Purpose: Sweep the GtkEntryCompletion members, properties, guarded inputs and signals against
//! GTK 3.24: alone, bound to a mapped entry, and orphaned by the entry's destroy.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh completion over {apple, apricot, banana}, text column
//! 0, popups off (probes/completion_sweep.out from V/probes/gtk-k03/completion_sweep.c). GTK
//! emits insert-prefix, match-selected and action-activated by name; HexTk's emitters
//! (insert_prefix, select_match, activate_action) need a live entry, so those rows stop at the
//! steps both reach. GTK aborts on a second cursor-on-match emission: only its live step runs.

use crate::fixture::{NameLog, on_scenario_stack};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::entry::Entry;
use hex_toolkit::entry_completion::{CompletionMatcher, EntryCompletion};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/completion_sweep.out");
const KEY_FIELDS: usize = 2;
const WORDS: [&str; 3] = ["apple", "apricot", "banana"];
/// Orphaned rows under HexTk's terminal-destroy rule: the destroyed entry refuses the typed
/// "apr", so its text stays empty, where GTK's disposed entry takes it.
const ORPHANED_ROWS: [(&str, &str); 1] = [("insert_prefix", "|[inline-completion]")];

fn model() -> ColumnModel {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for word in WORDS {
        let iter = store.append().unwrap();
        store
            .set_value(&iter, 0, ColumnValue::String(Some(word.to_owned())))
            .unwrap();
    }
    store.model().clone()
}

struct Subject {
    completion: EntryCompletion,
    entry: Option<Entry>,
    _placed: Option<Placed>,
}

fn fresh(scene: &Scene, state: &str) -> Subject {
    let completion = EntryCompletion::new().unwrap();
    completion.set_model(Some(model())).unwrap();
    completion.set_text_column(Some(0)).unwrap();
    completion.set_popup_completion(false).unwrap();
    if state == "alone" {
        return Subject {
            completion,
            entry: None,
            _placed: None,
        };
    }
    let entry = Entry::new_lazy().unwrap();
    entry.set_completion(Some(&completion)).unwrap();
    let placed = scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped);
    if state == "orphaned" {
        entry.widget().destroy();
    }
    Subject {
        completion,
        entry: Some(entry),
        _placed: Some(placed),
    }
}

fn record(completion: &EntryCompletion) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    completion.connect_property_notify(move |property| sink.push(property.name()));
    log
}

fn take(log: &NameLog) -> String {
    let names = log.names();
    log.clear();
    format!("[{}]", names.join(","))
}

fn column(completion: &EntryCompletion) -> String {
    completion
        .get_text_column()
        .map_or(-1, |column| column as i64)
        .to_string()
}

fn prefix(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

type Member = fn(&Subject) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("get_entry", |s| {
            if s.completion.get_entry().is_some() {
                "entry"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("set_model", |s| {
            let model = model();
            let _ = s.completion.set_model(Some(model.clone()));
            let _ = s.completion.set_model(Some(model.clone()));
            let same = s
                .completion
                .get_model()
                .is_some_and(|current| current.same_model(&model));
            if same { "same" } else { "other" }.to_owned()
        }),
        ("set_model null", |s| {
            let _ = s.completion.set_model(None);
            let model = if s.completion.get_model().is_some() {
                "model"
            } else {
                "null"
            };
            format!("{model} {}", column(&s.completion))
        }),
        ("get_text_column", |s| column(&s.completion)),
        ("set_minimum_key_length", |s| {
            let before = s.completion.get_minimum_key_length();
            s.completion.set_minimum_key_length(3);
            s.completion.set_minimum_key_length(3);
            format!("{before} {}", s.completion.get_minimum_key_length())
        }),
        ("set_inline_completion", |s| {
            let before = s.completion.get_inline_completion();
            s.completion.set_inline_completion(true);
            s.completion.set_inline_completion(true);
            format!("{before} {}", s.completion.get_inline_completion())
        }),
        ("set_inline_selection", |s| {
            let before = s.completion.get_inline_selection();
            s.completion.set_inline_selection(true);
            s.completion.set_inline_selection(true);
            format!("{before} {}", s.completion.get_inline_selection())
        }),
        ("set_popup_completion", |s| {
            let before = s.completion.get_popup_completion();
            let _ = s.completion.set_popup_completion(true);
            let _ = s.completion.set_popup_completion(true);
            let after = s.completion.get_popup_completion();
            let _ = s.completion.set_popup_completion(false);
            format!("{before} {after}")
        }),
        ("set_popup_set_width", |s| {
            let before = s.completion.get_popup_set_width();
            s.completion.set_popup_set_width(false);
            s.completion.set_popup_set_width(false);
            format!("{before} {}", s.completion.get_popup_set_width())
        }),
        ("set_popup_single_match", |s| {
            let before = s.completion.get_popup_single_match();
            let _ = s.completion.set_popup_single_match(false);
            let _ = s.completion.set_popup_single_match(false);
            format!("{before} {}", s.completion.get_popup_single_match())
        }),
        ("compute_prefix", |s| {
            ["ap", "b", "x"]
                .map(|key| prefix(s.completion.compute_prefix(key).ok().flatten()))
                .join(" ")
        }),
        ("get_completion_prefix", |s| {
            prefix(s.completion.get_completion_prefix())
        }),
        ("complete", |s| {
            if let Some(entry) = s.entry.as_ref().filter(|e| !e.widget().is_destroyed()) {
                let _ = entry.set_text("ap");
            }
            let _ = s.completion.complete();
            prefix(s.completion.get_completion_prefix())
        }),
        ("insert_prefix", |s| {
            s.completion.set_inline_completion(true);
            if let Some(entry) = &s.entry {
                let _ = entry.set_text("apr");
                entry.editable().set_position(None);
            }
            let _ = s.completion.complete();
            let _ = s.completion.insert_prefix();
            s.entry.as_ref().map_or("none".to_owned(), |entry| {
                entry.get_text().unwrap_or_else(|_| "error".to_owned())
            })
        }),
        ("set_match_func", |s| {
            let matcher: CompletionMatcher = Rc::new(|_| true);
            s.completion.set_match_func(Some(matcher));
            prefix(s.completion.compute_prefix("zz").ok().flatten())
        }),
    ]
}

fn boundaries() -> Vec<(&'static str, Member)> {
    vec![
        ("set_text_column negative", |s| {
            let _ = s.completion.set_text_column(None);
            column(&s.completion)
        }),
        ("compute_prefix empty", |s| {
            prefix(s.completion.compute_prefix("").ok().flatten())
        }),
        ("compute_prefix no model", |s| {
            let _ = s.completion.set_model(None);
            prefix(s.completion.compute_prefix("ap").ok().flatten())
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in ["alone", "bound", "orphaned"] {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let subject = fresh(&scene, state);
                let log = record(&subject.completion);
                let got = format!("{}|{}", run(&subject), take(&log));
                let mut want = table.want(&format!("{state}|{name}"));
                if state == "orphaned" {
                    if let Some((_, row)) = ORPHANED_ROWS.iter().find(|(m, _)| *m == name) {
                        want = row;
                    }
                }
                sweep.check(name, state, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn entry_completion_properties_act_like_gtk_alone_bound_and_orphaned() {
    sweep_members(
        "entry completion properties",
        &[
            "get_entry",
            "set_model",
            "set_model null",
            "get_text_column",
            "set_minimum_key_length",
            "set_inline_completion",
            "set_inline_selection",
            "set_popup_completion",
            "set_popup_set_width",
            "set_popup_single_match",
        ],
    );
}

#[test]
fn entry_completion_matching_members_act_like_gtk_alone_bound_and_orphaned() {
    sweep_members(
        "entry completion matching",
        &[
            "compute_prefix",
            "get_completion_prefix",
            "complete",
            "insert_prefix",
            "set_match_func",
        ],
    );
}

#[test]
fn entry_completion_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry completion boundaries");
        for (name, run) in boundaries() {
            let subject = fresh(&scene, "alone");
            let log = record(&subject.completion);
            let got = format!("{}|{}", run(&subject), take(&log));
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        }
        sweep.finish();
    });
}

type Action = Rc<dyn Fn()>;
type Connect = fn(&EntryCompletion, Action) -> HandlerId;
type Trigger = fn(&Subject);

fn type_and_complete(subject: &Subject, text: &str) {
    if let Some(entry) = subject
        .entry
        .as_ref()
        .filter(|e| !e.widget().is_destroyed())
    {
        let _ = entry.set_text(text);
    }
}

fn signals() -> Vec<(&'static str, &'static [&'static str], Connect, Trigger)> {
    vec![
        (
            "no-matches",
            &["live", "self-off", "destroy", "after"],
            |c, a| c.connect_no_matches(move |_| a()),
            |s| {
                type_and_complete(s, "zz");
                let _ = s.completion.complete();
            },
        ),
        (
            "insert-prefix",
            &["live", "self-off"],
            |c, a| {
                c.connect_insert_prefix(move |_| {
                    a();
                    false
                })
            },
            |s| {
                type_and_complete(s, "ap");
                let _ = s.completion.complete();
                let _ = s.completion.insert_prefix();
            },
        ),
        (
            "match-selected",
            &["live", "self-off", "destroy"],
            |c, a| {
                c.connect_match_selected(move |_| {
                    a();
                    false
                })
            },
            |s| {
                type_and_complete(s, "ap");
                if let Ok(capture) = s.completion.complete() {
                    let _ = s.completion.select_match(&capture, 0);
                }
            },
        ),
        (
            "cursor-on-match",
            &["live"],
            |c, a| {
                c.connect_cursor_on_match(move |_| {
                    a();
                    false
                })
            },
            |s| {
                type_and_complete(s, "ap");
                if let Ok(capture) = s.completion.complete() {
                    let _ = s.completion.cursor_on_match(&capture, 0);
                }
            },
        ),
        (
            "action-activated",
            &["live", "self-off", "destroy", "after"],
            |c, a| c.connect_action_activated(move |_| a()),
            |s| {
                let _ = s.completion.activate_action(0);
            },
        ),
    ]
}

#[test]
fn entry_completion_signals_dispatch_and_outlive_the_entry_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry completion signals");
        for (name, steps, connect, trigger) in signals() {
            let subject = fresh(&scene, "bound");
            let _ = subject.completion.insert_action_text(0, "act");
            let completion = subject.completion.clone();
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&completion, Rc::new(move || sink.set(sink.get() + 1)));
            trigger(&subject);
            let mut rows = vec![("live", runs.get().to_string())];
            completion.disconnect(id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot, weak) = (runs.clone(), own.clone(), completion.clone());
            let id = connect(
                &completion,
                Rc::new(move || {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        weak.disconnect(id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&subject);
            trigger(&subject);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let second = Rc::new(Cell::new(0));
            let (sink, entry) = (runs.clone(), subject.entry.clone());
            connect(
                &completion,
                Rc::new(move || {
                    sink.set(sink.get() + 1);
                    if let Some(entry) = &entry {
                        entry.widget().destroy();
                    }
                }),
            );
            let sink = second.clone();
            connect(&completion, Rc::new(move || sink.set(sink.get() + 1)));
            trigger(&subject);
            rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
            runs.set(0);
            second.set(0);
            trigger(&subject);
            rows.push(("after", format!("{},{}", runs.get(), second.get())));
            for (step, got) in rows.into_iter().filter(|(step, _)| steps.contains(step)) {
                let want = table.want(&format!("signal|{name} {step}"));
                sweep.check(name, step, format!("{got}|").as_str(), want);
            }
        }
        sweep.finish();
    });
}
