//! Module: hex_toolkit.tests.verify_gtk.k03.class_vfuncs
//! Purpose: Prove which GtkLabel, GtkEntryCompletion and GtkSearchEntry class handlers (vfuncs)
//! the public emissions run, with their arguments, in the unrealized, mapped and destroyed
//! phases, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Logging LabelClass, EntryCompletionClass and SearchEntryClass impls keep the
//! inherited defaults (probes/class_vfuncs.out from V/probes/gtk-k03/class_vfuncs.c); the label's
//! activate_link only logs, so no URI is opened in either toolkit. The completion is bound to
//! an entry placed in the phase. Movement steps print as GTK's integers.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_entry_vfuncs::movement_step;
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::entry::{Entry, EntryMovementStep};
use hex_toolkit::entry_completion::{
    CompletionActionActivated, CompletionCapture, CompletionMatchRequest, CompletionPrefixRequest,
    EntryCompletion, EntryCompletionClass,
};
use hex_toolkit::search_entry::{
    SearchEntry, SearchEntryActionKind, SearchEntryChangeReason, SearchEntryClass,
};
use hex_toolkit::widget::{Label, LabelAction, LabelClass, LabelClassError, LabelSelectionAction};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/class_vfuncs.out");
const KEY_FIELDS: usize = 2;
const PHASES: [Phase; 3] = [Phase::Unrealized, Phase::Mapped, Phase::Destroyed];
/// Destroyed rows under HexTk's terminal-destroy rule: a destroyed search entry refuses its
/// action emissions and text edits, so no class handler runs.
const DESTROYED_ROWS: [(&str, &str); 4] = [
    ("destroyed next-match", "[]|"),
    ("destroyed previous-match", "[]|"),
    ("destroyed stop-search", "[]|"),
    ("destroyed search-changed", "[]|"),
];

type Log = Rc<RefCell<Vec<String>>>;

struct LabelLog(Log);

impl LabelClass for LabelLog {
    fn activate_link(&self, _label: &Label, uri: &str) -> Result<bool, LabelClassError> {
        self.0.borrow_mut().push(format!("activate_link {uri}"));
        Ok(true)
    }

    fn copy_clipboard(&self, label: &Label) -> Result<(), LabelClassError> {
        self.0.borrow_mut().push("copy_clipboard".to_owned());
        label.copy_clipboard_default()
    }

    fn move_cursor(
        &self,
        label: &Label,
        action: LabelSelectionAction,
    ) -> Result<(), LabelClassError> {
        if let LabelSelectionAction::Cursor {
            step,
            count,
            extend,
        } = action
        {
            let (step, extend) = (movement_step(step), i32::from(extend));
            self.0
                .borrow_mut()
                .push(format!("move_cursor {step} {count} {extend}"));
        }
        Ok(label.selection_action(action)?)
    }
}

struct CompletionLog(Log);

impl EntryCompletionClass for CompletionLog {
    fn match_selected(&self, _: &EntryCompletion, _: &CompletionMatchRequest) -> bool {
        self.0.borrow_mut().push("match_selected".to_owned());
        false
    }

    fn cursor_on_match(&self, _: &EntryCompletion, _: &CompletionMatchRequest) -> bool {
        self.0.borrow_mut().push("cursor_on_match".to_owned());
        false
    }

    fn insert_prefix(&self, _: &EntryCompletion, request: &CompletionPrefixRequest) -> bool {
        let prefix = &request.prefix;
        self.0.borrow_mut().push(format!("insert_prefix {prefix}"));
        false
    }

    fn action_activated(&self, _: &EntryCompletion, event: &CompletionActionActivated) {
        let index = event.index;
        self.0
            .borrow_mut()
            .push(format!("action_activated {index}"));
    }

    fn no_matches(&self, _: &EntryCompletion, _: &CompletionCapture) {
        self.0.borrow_mut().push("no_matches".to_owned());
    }
}

struct SearchLog(Log);

impl SearchEntryClass for SearchLog {
    fn search_changed(&self, _entry: &SearchEntry, _reason: &SearchEntryChangeReason) {
        self.0.borrow_mut().push("search_changed".to_owned());
    }

    fn next_match(&self, _entry: &SearchEntry) {
        self.0.borrow_mut().push("next_match".to_owned());
    }

    fn previous_match(&self, _entry: &SearchEntry) {
        self.0.borrow_mut().push("previous_match".to_owned());
    }

    fn stop_search(&self, entry: &SearchEntry) {
        self.0.borrow_mut().push("stop_search".to_owned());
        entry.stop_search_default();
    }
}

/// One subject of a row and the trigger that runs its class handler.
enum Subject {
    Label(Label),
    Completion(EntryCompletion, Entry),
    Search(SearchEntry),
}

fn completion_subject(log: &Log) -> (Subject, OwnedWidget) {
    let completion = EntryCompletion::new().unwrap();
    completion.set_class(Some(Rc::new(CompletionLog(log.clone()))));
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for word in ["apple", "apricot", "banana"] {
        let iter = store.append().unwrap();
        store
            .set_value(&iter, 0, ColumnValue::String(Some(word.to_owned())))
            .unwrap();
    }
    completion.set_model(Some(store.model().clone())).unwrap();
    completion.set_text_column(Some(0)).unwrap();
    completion.set_popup_completion(false).unwrap();
    completion.set_inline_completion(true);
    let _ = completion.insert_action_text(0, "act");
    let entry = Entry::new_lazy().unwrap();
    entry.set_completion(Some(&completion)).unwrap();
    (
        Subject::Completion(completion, entry.clone()),
        OwnedWidget::new(entry),
    )
}

fn make(class: &str, log: &Log) -> (Subject, OwnedWidget) {
    match class {
        "label" => {
            let label = Label::with_class("", Rc::new(LabelLog(log.clone())), None);
            let _ = label.set_markup("<a href=\"http://x\">x</a> text");
            let _ = label.set_selectable(true);
            (Subject::Label(label.clone()), OwnedWidget::new(label))
        }
        "completion" => completion_subject(log),
        _ => {
            let search = SearchEntry::new(|| 0).unwrap();
            search.set_class(Some(Rc::new(SearchLog(log.clone()))));
            let entry = search.entry().clone();
            (Subject::Search(search), OwnedWidget::new(entry))
        }
    }
}

fn type_in(entry: &Entry, text: &str) {
    if !entry.widget().is_destroyed() {
        let _ = entry.set_text(text);
    }
}

fn trigger(subject: &Subject, name: &str, log: &Log) {
    match (subject, name) {
        (Subject::Label(label), "activate-link") => {
            let _ = label.activate_link("http://x");
        }
        (Subject::Label(label), "copy-clipboard") => {
            let _ = label.emit_label_action(LabelAction::CopyClipboard);
        }
        (Subject::Label(label), _) => {
            let step = LabelSelectionAction::Cursor {
                step: EntryMovementStep::Words,
                count: 2,
                extend: true,
            };
            let _ = label.emit_label_action(LabelAction::MoveCursor(step));
        }
        (Subject::Completion(completion, entry), "no-matches") => {
            type_in(entry, "zz");
            log.borrow_mut().clear();
            let _ = completion.complete();
        }
        (Subject::Completion(completion, entry), "insert-prefix") => {
            type_in(entry, "ap");
            log.borrow_mut().clear();
            let _ = completion.complete();
            let _ = completion.insert_prefix();
        }
        (Subject::Completion(completion, _), _) => {
            let _ = completion.activate_action(0);
        }
        (Subject::Search(search), "search-changed") => {
            type_in(search.entry(), "a");
            let _ = search.advance(u64::MAX);
            log.borrow_mut().clear();
            type_in(search.entry(), "");
        }
        (Subject::Search(search), name) => {
            let kind = match name {
                "next-match" => SearchEntryActionKind::NextMatch,
                "previous-match" => SearchEntryActionKind::PreviousMatch,
                _ => SearchEntryActionKind::StopSearch,
            };
            let _ = search.emit_action(kind);
        }
    }
}

const ROWS: [(&str, &str); 10] = [
    ("label", "activate-link"),
    ("label", "copy-clipboard"),
    ("label", "move-cursor"),
    ("completion", "no-matches"),
    ("completion", "insert-prefix"),
    ("completion", "action-activated"),
    ("search", "next-match"),
    ("search", "previous-match"),
    ("search", "stop-search"),
    ("search", "search-changed"),
];

fn sweep_classes(title: &'static str, classes: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in PHASES {
            for (class, name) in ROWS.iter().filter(|(c, _)| classes.contains(c)) {
                let log: Log = Rc::default();
                let (subject, owned) = make(class, &log);
                let _placed: Placed = scene.place(&owned, phase);
                log.borrow_mut().clear();
                trigger(&subject, name, &log);
                let got = format!("[{}]|", log.borrow().join(","));
                let key = format!("{} {name}", phase.label());
                let mut want = table.want(&format!("{class}|{key}"));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(m, _)| *m == key) {
                        want = row;
                    }
                }
                sweep.check(
                    &format!("{class} {name}"),
                    phase.label(),
                    got.as_str(),
                    want,
                );
            }
        }
        sweep.finish();
    });
}

#[test]
fn label_class_handlers_run_for_their_emissions_like_gtk() {
    sweep_classes("label vfuncs", &["label"]);
}

#[test]
fn entry_completion_class_handlers_run_for_their_emissions_like_gtk() {
    sweep_classes("completion vfuncs", &["completion"]);
}

#[test]
fn search_entry_class_handlers_run_for_their_emissions_like_gtk() {
    sweep_classes("search entry vfuncs", &["search"]);
}
