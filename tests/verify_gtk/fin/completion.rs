//! Module: hex_toolkit.tests.verify_gtk.fin.completion
//! Purpose: GtkEntryCompletion emissions GTK accepts without a computed match set: match-selected
//! for any row on a completion without an entry, with one and after its entry was destroyed,
//! and action-activated for any index, with and without a class handler.
//! Created: 2026-12-02
//! Architecture: Rows come from probes/compl.out (V/probes/fin-gtk/compl.c): group|state|case|
//! value. A connected handler logs "handler ..." and returns FALSE; the class variant logs
//! "class ..." and chains to the default. "refused" marks GTK's warning: its default has no
//! entry to fill; HexTk's emission answers Err after the same handlers ran (GTK answers TRUE).

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::entry::Entry;
use hex_toolkit::entry_completion::{
    CompletionActionActivated, CompletionMatchRequest, EntryCompletion, EntryCompletionClass,
};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/compl.out");
const KEY_FIELDS: usize = 3;
const WORDS: [&str; 3] = ["apple", "apricot", "banana"];
const STATES: [&str; 3] = ["alone", "bound", "orphaned"];
const INDEXES: [i32; 4] = [-1, 0, 1, 99];

type Log = Rc<RefCell<Vec<String>>>;

struct LogClass(Log);

impl EntryCompletionClass for LogClass {
    fn match_selected(&self, _: &EntryCompletion, request: &CompletionMatchRequest) -> bool {
        self.0.borrow_mut().push(format!("class {}", request.text));
        false
    }

    fn action_activated(&self, _: &EntryCompletion, event: &CompletionActionActivated) {
        self.0.borrow_mut().push(format!("class {}", event.index));
    }
}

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
    model: ColumnModel,
    entry: Option<Entry>,
    log: Log,
}

fn subject(state: &str, class: bool) -> Subject {
    let completion = EntryCompletion::new().unwrap();
    let log: Log = Rc::default();
    if class {
        completion.set_class(Some(Rc::new(LogClass(log.clone()))));
    }
    let model = model();
    completion.set_model(Some(model.clone())).unwrap();
    completion.set_text_column(Some(0)).unwrap();
    let sink = log.clone();
    completion.connect_match_selected(move |request| {
        sink.borrow_mut().push(format!("handler {}", request.text));
        false
    });
    let sink = log.clone();
    completion.connect_action_activated(move |event| {
        sink.borrow_mut().push(format!("handler {}", event.index));
    });
    let entry = (state != "alone").then(|| {
        let entry = Entry::new_lazy().unwrap();
        entry.set_completion(Some(&completion)).unwrap();
        entry.set_text("a").unwrap();
        if state == "orphaned" {
            entry.widget().destroy();
        }
        entry
    });
    Subject {
        completion,
        model,
        entry,
        log,
    }
}

fn take(log: &Log) -> String {
    format!("[{}]", log.take().join(","))
}

fn match_row(subject: &Subject, row: usize) -> String {
    let mut iter = ColumnIter::invalid();
    assert!(subject.model.iter_nth_child(&mut iter, None, row).unwrap());
    subject.log.borrow_mut().clear();
    let result = subject
        .completion
        .emit_match_selected(&subject.model, &iter);
    let refused = if result.is_err() { "refused " } else { "" };
    let handled = u8::from(result.unwrap_or(true));
    let live = subject
        .entry
        .as_ref()
        .filter(|entry| !entry.widget().is_destroyed());
    let (text, position) = live.map_or(("-".to_owned(), -1), |entry| {
        (
            entry.get_text().unwrap(),
            entry.editable().get_position() as i64,
        )
    });
    format!(
        "{refused}{} {handled}|{text}|{position}",
        take(&subject.log)
    )
}

fn emissions(group: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new(&format!("entry completion {group} emissions"));
        for state in STATES {
            for class in [false, true] {
                let kind = if class { "class" } else { "plain" };
                let subject = subject(state, class);
                if group == "match" {
                    for row in [1, 2] {
                        let key = format!("match|{state}|{kind} row {row}");
                        let got = match_row(&subject, row);
                        sweep.check(&key, state, got.as_str(), table.want(&key));
                    }
                    continue;
                }
                for actions in [0, 1] {
                    if actions == 1 {
                        subject.completion.insert_action_text(0, "act").unwrap();
                    }
                    for index in INDEXES {
                        subject.log.borrow_mut().clear();
                        subject.completion.emit_action_activated(index);
                        let key = format!("action|{state}|{kind} {actions} actions index {index}");
                        let got = take(&subject.log);
                        sweep.check(&key, state, got.as_str(), table.want(&key));
                    }
                }
            }
        }
        sweep.finish();
    });
}

#[test]
fn match_selected_runs_without_an_entry_and_after_its_entry_died_like_gtk() {
    emissions("match");
}

#[test]
fn action_activated_hands_any_index_to_handlers_and_the_class_like_gtk() {
    emissions("action");
}
