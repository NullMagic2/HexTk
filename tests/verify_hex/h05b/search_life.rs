//! Module: hex_toolkit.tests.verify_hex.h05b.search_life
//! Purpose: Prove SearchEntry and SearchBar lifecycles: destroy retires the pending debounce and
//! every action and class closure, callback-created deadlines survive the delivery that created
//! them, and a destroyed SearchBar drops its entry binding and refuses mode and binding writes.
//! Created: 2026-11-24
//! Architecture: SearchEntry uses a shared test clock with no runtime timer outside a window, so
//! deadlines are observed only through advance. SearchBar scenarios use its real Revealer, Box and
//! close Button; bindings are observed through the entry's stop-search action.

use crate::hex_h05_support::Log;
use hex_toolkit::entry::Entry;
use hex_toolkit::search_bar::{SearchBar, SearchBarError};
use hex_toolkit::search_entry::{
    SEARCH_ENTRY_DELAY_NS, SearchEntry, SearchEntryActionKind, SearchEntryChangeReason,
    SearchEntryClass, SearchEntryError,
};
use hex_toolkit::widget::WidgetError;
use std::cell::Cell;
use std::rc::Rc;

const START_NS: u64 = 7_000_000_000;
const DESTROYED: SearchEntryError = SearchEntryError::Widget(WidgetError::Destroyed);

fn clocked() -> (SearchEntry, Rc<Cell<u64>>) {
    let now = Rc::new(Cell::new(START_NS));
    let clock = now.clone();
    (SearchEntry::new(move || clock.get()).unwrap(), now)
}

fn record(search: &SearchEntry, log: &Log) {
    let sink = log.clone();
    search.connect_search_changed(move |reason| {
        sink.push(match reason {
            SearchEntryChangeReason::EmptyText => "changed:empty".to_owned(),
            SearchEntryChangeReason::Deadline(deadline) => format!("changed:{}", deadline.due_ns),
        })
    });
    for (kind, name) in [
        (SearchEntryActionKind::NextMatch, "next"),
        (SearchEntryActionKind::PreviousMatch, "previous"),
        (SearchEntryActionKind::StopSearch, "stop"),
    ] {
        let sink = log.clone();
        let callback = move |_: &SearchEntryActionKind| sink.push(name);
        match kind {
            SearchEntryActionKind::NextMatch => search.connect_next_match(callback),
            SearchEntryActionKind::PreviousMatch => search.connect_previous_match(callback),
            SearchEntryActionKind::StopSearch => search.connect_stop_search(callback),
        };
    }
}

struct Recording(Log);

impl SearchEntryClass for Recording {
    fn search_changed(&self, _entry: &SearchEntry, _reason: &SearchEntryChangeReason) {
        self.0.push("class:changed");
    }

    fn next_match(&self, _entry: &SearchEntry) {
        self.0.push("class:next");
    }
}

#[test]
fn destroy_retires_the_pending_deadline_actions_and_class_closures() {
    let (search, now) = clocked();
    let log = Log::default();
    record(&search, &log);
    search.set_class(Some(Rc::new(Recording(log.clone()))));
    search.widget().show().unwrap();
    search.entry().set_text("query").unwrap();
    let due = START_NS + SEARCH_ENTRY_DELAY_NS;
    assert_eq!(
        search.pending_deadline().map(|deadline| deadline.due_ns),
        Some(due)
    );
    search
        .emit_action(SearchEntryActionKind::NextMatch)
        .unwrap();
    assert_eq!(
        log.take(),
        ["next", "class:next"],
        "observers precede the class closure"
    );

    search.widget().destroy();
    log.take();
    now.set(due);
    assert_eq!(search.advance(due), Err(DESTROYED));
    assert_eq!(
        search.pending_deadline(),
        None,
        "the terminal state has no pending work"
    );
    for kind in [
        SearchEntryActionKind::NextMatch,
        SearchEntryActionKind::PreviousMatch,
        SearchEntryActionKind::StopSearch,
    ] {
        assert_eq!(search.emit_action(kind), Err(DESTROYED), "{kind:?}");
        assert_eq!(search.emit_user_action(kind), Err(DESTROYED), "{kind:?}");
    }
    assert_eq!(search.clear(), Err(DESTROYED));
    assert!(
        search.entry().set_text("more").is_err(),
        "the inherited Entry is destroyed too"
    );
    assert_eq!(search.pending_deadline(), None);
    assert!(
        log.names().is_empty(),
        "nothing is delivered: {:?}",
        log.names()
    );

    let weak = search.downgrade();
    drop(search);
    assert!(
        weak.upgrade().is_none(),
        "no forwarding resurrects the body"
    );
}

#[test]
fn deliveries_consume_their_deadline_first_so_callback_edits_schedule_new_work() {
    let (search, now) = clocked();
    let log = Log::default();
    record(&search, &log);
    let weak = search.downgrade();
    let edits = Rc::new(Cell::new(0));
    let counter = edits.clone();
    search.connect_search_changed(move |reason| {
        if matches!(reason, SearchEntryChangeReason::Deadline(_)) && counter.get() == 0 {
            counter.set(1);
            weak.upgrade().unwrap().entry().set_text("refined").unwrap();
        }
    });
    search.entry().set_text("first").unwrap();
    let first_due = START_NS + SEARCH_ENTRY_DELAY_NS;
    now.set(first_due);
    assert!(!search.advance(first_due - 1).unwrap(), "not due yet");
    assert!(search.advance(first_due).unwrap());
    assert_eq!(log.take(), [format!("changed:{first_due}")]);
    let renewed = search
        .pending_deadline()
        .expect("the callback edit scheduled new work");
    assert_eq!(
        renewed.scheduled_ns, first_due,
        "the edit read the clock outside borrows"
    );
    assert_eq!(renewed.due_ns, first_due + SEARCH_ENTRY_DELAY_NS);
    assert_eq!(
        search.advance(first_due - 2),
        Err(SearchEntryError::ClockBackwards)
    );
    assert_eq!(
        search.pending_deadline(),
        Some(renewed),
        "a refused time changes nothing"
    );

    // Empty text retires the pending deadline and notifies at once.
    search.entry().set_text("").unwrap();
    assert_eq!(log.take(), ["changed:empty"]);
    assert_eq!(search.pending_deadline(), None);
    assert!(
        !search.advance(renewed.due_ns).unwrap(),
        "the retired deadline never fires"
    );

    // A clock at the end of time schedules nothing instead of wrapping.
    now.set(u64::MAX);
    search.entry().set_text("late").unwrap();
    assert_eq!(search.pending_deadline(), None);
    assert!(log.names().is_empty());
}

#[test]
fn a_destroyed_search_bar_drops_its_binding_and_refuses_mode_and_binding_writes() {
    let bar = SearchBar::new().unwrap();
    let (search, _) = clocked();
    let log = Log::default();
    let sink = log.clone();
    bar.connect_changed(move |change| sink.push(format!("bar:{:?}", change.kind)));
    bar.connect_search_entry(Some(&search)).unwrap();
    assert!(bar.connected_entry().is_some());
    bar.set_search_mode(true).unwrap();
    assert!(bar.search_mode());
    search
        .emit_action(SearchEntryActionKind::StopSearch)
        .unwrap();
    assert!(!bar.search_mode(), "stop-search closes the bar");
    assert_eq!(
        log.take(),
        ["bar:EntryConnection", "bar:SearchMode", "bar:SearchMode"]
    );

    bar.set_search_mode(true).unwrap();
    bar.widget().destroy();
    assert!(bar.connected_entry().is_none(), "destroy drops the binding");
    assert!(!bar.search_mode());
    let names = log.take();
    assert!(names.contains(&"bar:Destroyed".to_owned()), "{names:?}");
    assert!(bar.set_search_mode(true).is_err());
    assert!(bar.set_show_close_button(true).is_err());
    let plain = Entry::new("").unwrap();
    assert!(
        bar.connect_entry(Some(&plain)).is_err(),
        "a destroyed bar adopts no entry"
    );
    assert!(bar.connect_search_entry(Some(&search)).is_err());
    assert!(bar.connected_entry().is_none());
    search
        .emit_action(SearchEntryActionKind::StopSearch)
        .unwrap();
    assert!(!bar.search_mode());
    assert!(
        log.names().is_empty(),
        "nothing is delivered: {:?}",
        log.names()
    );
    assert!(
        !search.widget().is_destroyed(),
        "an explicit connection never owned the entry"
    );
}

#[test]
fn rebinding_retires_the_old_entry_hooks_and_a_destroyed_entry_disconnects_itself() {
    let bar = SearchBar::new().unwrap();
    let (first, _) = clocked();
    let (second, _) = clocked();
    bar.connect_search_entry(Some(&first)).unwrap();
    bar.connect_search_entry(Some(&second)).unwrap();
    bar.set_search_mode(true).unwrap();
    first
        .emit_action(SearchEntryActionKind::StopSearch)
        .unwrap();
    assert!(
        bar.search_mode(),
        "the replaced entry's stop hook was retired"
    );
    second
        .emit_action(SearchEntryActionKind::StopSearch)
        .unwrap();
    assert!(!bar.search_mode());

    let log = Log::default();
    let sink = log.clone();
    bar.connect_changed(move |change| sink.push(format!("{:?}", change.kind)));
    second.widget().destroy();
    assert!(bar.connected_entry().is_none());
    assert_eq!(
        log.take(),
        ["EntryConnection"],
        "the terminal hook disconnects once"
    );
    first.widget().destroy();
    assert!(
        log.names().is_empty(),
        "the retired binding no longer observes its old entry"
    );
    assert_eq!(bar.connect_entry(None).map_err(|_| ()), Ok(()));
    assert_eq!(log.take(), ["EntryConnection"]);
    assert!(matches!(bar.escape(), Err(SearchBarError::NoEntry)));
}
