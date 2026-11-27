//! Module: hex_toolkit.tests.verify_deep.d04.accel
//! Purpose: Verify GTK 3.24 AccelLabel accelerator text with modifiers and its closure
//! precedence, and SearchEntry search-changed debouncing and action signals.
//! Created: 2026-11-17
//! Architecture: AccelLabel scenarios read the accelerator subnode text produced by the
//! default (non-Quartz) label format; SearchEntry scenarios drive a caller clock so the 150 ms
//! debounce of gtksearchentry.c is observed without waiting.

use crate::fixture::NameLog;
use hex_toolkit::accelerator::{
    AcceleratorClosure, AcceleratorFlags, AcceleratorGroup, AcceleratorKey, AcceleratorLabel,
    AcceleratorPolicy,
};
use hex_toolkit::search_entry::{
    SEARCH_ENTRY_DELAY_NS, SearchEntry, SearchEntryActionKind, SearchEntryChangeReason,
};
use std::cell::Cell;
use std::rc::Rc;

const SHIFT: u32 = 1 << 0;
const CONTROL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
const KEY_S: u32 = 0x73;
const KEY_X: u32 = 0x78;
const KEY_SPACE: u32 = 0x20;
const KEY_F5: u32 = 0xffc2;
const KEY_PAGE_UP: u32 = 0xff55;
const CLOCK_START_NS: u64 = 1_000_000_000;
const SHORT_WAIT_NS: u64 = 100_000_000;

fn key(keyval: u32, modifiers: u32) -> AcceleratorKey {
    AcceleratorKey { keyval, modifiers }
}

fn accel_text(label: &AcceleratorLabel) -> String {
    label.accelerator_label().text()
}

#[test]
fn accel_label_text_orders_modifiers_and_names_special_keys() {
    let label = AcceleratorLabel::new("Save", AcceleratorPolicy::default()).unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    label.connect_changed(move |name| sink.push(name));
    // gtk_accel_label_class_get_accelerator_label: Shift, Ctrl, Alt in that order, joined by
    // "+", letters upper-cased, space spelled out, other keys by their keyval names.
    label.set_accel(key(KEY_S, CONTROL)).unwrap();
    assert_eq!(accel_text(&label), "Ctrl+S");
    assert_eq!(log.count("accel"), 1);
    label.set_accel(key(KEY_X, SHIFT | CONTROL | ALT)).unwrap();
    assert_eq!(accel_text(&label), "Shift+Ctrl+Alt+X");
    label.set_accel(key(KEY_SPACE, ALT)).unwrap();
    assert_eq!(accel_text(&label), "Alt+Space");
    label.set_accel(key(KEY_F5, 0)).unwrap();
    assert_eq!(accel_text(&label), "F5");
    label.set_accel(key(KEY_PAGE_UP, SHIFT)).unwrap();
    assert_eq!(accel_text(&label), "Shift+Page Up");
    assert_eq!(log.count("accel"), 5);
    assert_eq!(label.label().text(), "Save", "the main label is untouched");
}

#[test]
fn a_manual_accel_wins_over_the_closure_and_clearing_it_falls_back() {
    let policy = AcceleratorPolicy::default();
    let label = AcceleratorLabel::new("Cut", policy.clone()).unwrap();
    let group = AcceleratorGroup::new(&policy);
    let closure = AcceleratorClosure::new(|_| true);
    group
        .connect(key(KEY_X, CONTROL), AcceleratorFlags::VISIBLE, &closure)
        .unwrap();
    label.set_accel_closure(Some(closure)).unwrap();
    assert_eq!(accel_text(&label), "Ctrl+X");
    label.set_accel(key(KEY_S, ALT)).unwrap();
    assert_eq!(
        accel_text(&label),
        "Alt+S",
        "gtk_accel_label_set_accel overrides"
    );
    label.set_accel(key(0, 0)).unwrap();
    assert_eq!(
        accel_text(&label),
        "Ctrl+X",
        "keyval 0 returns to the closure"
    );
    label.set_accel_closure(None).unwrap();
    assert_eq!(accel_text(&label), "");
    assert!(!label.refetch().unwrap(), "refetch always returns FALSE");
}

#[test]
fn search_changed_is_debounced_but_immediate_for_empty_text_and_activation() {
    let now = Rc::new(Cell::new(CLOCK_START_NS));
    let clock = now.clone();
    let search = SearchEntry::new(move || clock.get()).unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    search.connect_search_changed(move |reason| {
        sink.push(match reason {
            SearchEntryChangeReason::EmptyText => "search-changed:empty",
            SearchEntryChangeReason::Deadline(_) => "search-changed:deadline",
        });
    });
    search.entry().set_text("he").unwrap();
    assert!(log.names().is_empty(), "non-empty text waits for the delay");
    let deadline = search.pending_deadline().unwrap();
    assert_eq!(
        deadline.due_ns - deadline.scheduled_ns,
        SEARCH_ENTRY_DELAY_NS
    );
    assert!(!search.advance(CLOCK_START_NS + SHORT_WAIT_NS).unwrap());
    // Another edit restarts the delay from its own time.
    now.set(CLOCK_START_NS + SHORT_WAIT_NS);
    search.entry().set_text("hel").unwrap();
    assert!(
        !search
            .advance(CLOCK_START_NS + SEARCH_ENTRY_DELAY_NS)
            .unwrap()
    );
    assert!(
        search
            .advance(CLOCK_START_NS + SHORT_WAIT_NS + SEARCH_ENTRY_DELAY_NS)
            .unwrap()
    );
    assert_eq!(log.names(), ["search-changed:deadline"]);
    log.clear();

    // Activation delivers a pending change at once; empty text never waits.
    now.set(CLOCK_START_NS + SHORT_WAIT_NS + SEARCH_ENTRY_DELAY_NS);
    search.entry().set_text("help").unwrap();
    search.entry().activate().unwrap();
    assert_eq!(log.names(), ["search-changed:deadline"]);
    assert!(search.pending_deadline().is_none());
    log.clear();
    search.entry().set_text("").unwrap();
    assert_eq!(log.names(), ["search-changed:empty"]);
}

#[test]
fn search_action_signals_run_handlers_that_may_edit_the_entry() {
    let search = SearchEntry::new(|| CLOCK_START_NS).unwrap();
    search.entry().set_text("query").unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    search.connect_next_match(move |_| sink.push("next-match"));
    let sink = log.clone();
    search.connect_previous_match(move |_| sink.push("previous-match"));
    let sink = log.clone();
    let weak = search.downgrade();
    search.connect_stop_search(move |_| {
        sink.push("stop-search");
        weak.upgrade().unwrap().entry().set_text("").unwrap();
    });
    let sink = log.clone();
    search.connect_search_changed(move |_| sink.push("search-changed"));
    search
        .emit_action(SearchEntryActionKind::NextMatch)
        .unwrap();
    search
        .emit_action(SearchEntryActionKind::PreviousMatch)
        .unwrap();
    search
        .emit_action(SearchEntryActionKind::StopSearch)
        .unwrap();
    // The stop-search handler's clearing emits search-changed inside the emission.
    assert_eq!(
        log.names(),
        [
            "next-match",
            "previous-match",
            "stop-search",
            "search-changed"
        ]
    );
    assert_eq!(search.entry().get_text().unwrap(), "");
    let fired = Rc::new(Cell::new(false));
    let flag = fired.clone();
    search.connect_next_match(move |_| flag.set(true));
    search.widget().destroy();
    assert!(
        search
            .emit_action(SearchEntryActionKind::NextMatch)
            .is_err()
    );
    assert!(!fired.get(), "a destroyed entry emits nothing");
}
