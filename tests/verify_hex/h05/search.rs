//! Module: hex_toolkit.tests.verify_hex.h05.search
//! Purpose: Prove the SearchEntry caller-clock debounce, empty-text immediacy, actions and
//! lifetime, and the SearchBar's mode forwarding, entry binding, close button and teardown.
//! Created: 2026-11-18
//! Architecture: SearchEntry takes a test clock (a shared nanosecond cell) and has no runtime
//! timer outside a window, so deadlines are observed only through advance; gtksearchentry.c
//! supplies the 150 ms delay. SearchBar scenarios use its real Revealer, Box and Button bodies.

use crate::hex_h05_support::Log;
use hex_toolkit::entry::{Entry, EntryIconPosition};
use hex_toolkit::search_bar::{SearchBar, SearchBarChangeKind, SearchBarError, SearchBarProperty};
use hex_toolkit::search_entry::{
    SEARCH_ENTRY_DELAY_NS, SearchEntry, SearchEntryActionKind, SearchEntryChangeReason,
    SearchEntryClass, SearchEntryDeadline, SearchEntryError,
};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const START_NS: u64 = 5_000_000_000;

fn clocked() -> (SearchEntry, Rc<Cell<u64>>) {
    let now = Rc::new(Cell::new(START_NS));
    let clock = now.clone();
    let search = SearchEntry::new(move || clock.get()).unwrap();
    (search, now)
}

fn record(search: &SearchEntry, log: &Log) {
    let sink = log.clone();
    search.connect_search_changed(move |reason| {
        sink.push(match reason {
            SearchEntryChangeReason::EmptyText => "changed:empty".to_owned(),
            SearchEntryChangeReason::Deadline(deadline) => {
                format!("changed:{}", deadline.scheduled_ns)
            }
        });
    });
}

struct LoggingClass(Log);

impl SearchEntryClass for LoggingClass {
    fn next_match(&self, _entry: &SearchEntry) {
        self.0.push("class:next");
    }

    fn stop_search(&self, entry: &SearchEntry) {
        self.0.push("class:stop");
        entry.stop_search_default();
    }
}

#[test]
fn nonempty_edits_schedule_one_150ms_deadline_and_empty_text_notifies_at_once() {
    let (search, now) = clocked();
    let log = Log::default();
    record(&search, &log);
    assert_eq!(
        search.pending_deadline(),
        None,
        "construction schedules nothing"
    );
    search.entry().set_text("a").unwrap();
    let first = SearchEntryDeadline {
        scheduled_ns: START_NS,
        due_ns: START_NS + SEARCH_ENTRY_DELAY_NS,
    };
    assert_eq!(search.pending_deadline(), Some(first));
    assert_eq!(
        search
            .entry()
            .get_icon_name(EntryIconPosition::Secondary)
            .as_deref(),
        Some("edit-clear-symbolic")
    );
    assert!(
        search
            .entry()
            .get_icon_sensitive(EntryIconPosition::Secondary)
    );

    // A newer edit replaces the pending deadline; only the newest is delivered.
    now.set(START_NS + 100_000_000);
    search.entry().set_text("ab").unwrap();
    let second = search.pending_deadline().unwrap();
    assert_eq!(
        second.due_ns,
        START_NS + 100_000_000 + SEARCH_ENTRY_DELAY_NS
    );
    assert!(
        !search.advance(first.due_ns).unwrap(),
        "the replaced deadline is gone"
    );
    assert!(log.take().is_empty());
    assert!(search.advance(second.due_ns).unwrap());
    assert_eq!(log.take(), [format!("changed:{}", second.scheduled_ns)]);
    assert!(
        !search.advance(second.due_ns + 1).unwrap(),
        "delivered at most once"
    );
    assert_eq!(
        search.advance(second.due_ns - 1),
        Err(SearchEntryError::ClockBackwards)
    );

    // Empty text retires the deadline and notifies immediately; activation flushes.
    now.set(second.due_ns + 10);
    search.entry().set_text("abc").unwrap();
    search.entry().set_text("").unwrap();
    assert_eq!(search.pending_deadline(), None);
    assert_eq!(log.take(), ["changed:empty"]);
    assert_eq!(
        search.entry().get_icon_name(EntryIconPosition::Secondary),
        None
    );
    search.entry().set_text("x").unwrap();
    search.entry().activate().unwrap();
    assert_eq!(search.pending_deadline(), None);
    assert_eq!(
        log.take().len(),
        1,
        "activate delivers the pending search at once"
    );
}

#[test]
fn search_actions_reach_observers_then_the_class_and_respect_lifetime() {
    let (search, _) = clocked();
    let log = Log::default();
    record(&search, &log);
    search.set_class(Some(Rc::new(LoggingClass(log.clone()))));
    let sink = log.clone();
    search.connect_next_match(move |_| sink.push("next"));
    let sink = log.clone();
    search.connect_previous_match(move |_| sink.push("previous"));
    let sink = log.clone();
    let stop = search.connect_stop_search(move |_| sink.push("stop"));
    for kind in [
        SearchEntryActionKind::NextMatch,
        SearchEntryActionKind::PreviousMatch,
        SearchEntryActionKind::StopSearch,
    ] {
        search.emit_action(kind).unwrap();
    }
    assert_eq!(
        log.take(),
        ["next", "class:next", "previous", "stop", "class:stop"],
        "observers precede the run-last class handler"
    );
    assert_eq!(
        search.emit_user_action(SearchEntryActionKind::NextMatch),
        Err(SearchEntryError::Widget(WidgetError::Hidden)),
        "user actions need a visible entry"
    );
    assert_eq!(
        search.clear(),
        Err(SearchEntryError::Widget(WidgetError::Hidden))
    );
    search.widget().show().unwrap();
    search.entry().set_text("query").unwrap();
    search.clear().unwrap();
    assert_eq!(search.entry().get_text().unwrap(), "");
    assert_eq!(log.take(), ["changed:empty"]);
    assert!(search.disconnect_stop_search(stop));
    assert!(!search.disconnect_stop_search(stop));

    // Destruction retires pending work and refuses later actions.
    search.entry().set_text("late").unwrap();
    assert!(search.pending_deadline().is_some());
    let weak = search.downgrade();
    search.widget().destroy();
    assert_eq!(
        search.advance(u64::MAX),
        Err(SearchEntryError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(search.pending_deadline(), None);
    assert_eq!(
        search.emit_action(SearchEntryActionKind::NextMatch),
        Err(SearchEntryError::Widget(WidgetError::Destroyed))
    );
    assert!(log.take().is_empty());
    drop(search);
    assert!(
        weak.upgrade().is_none(),
        "no body resurrection after the owner drops"
    );
}

#[test]
fn search_bar_mode_focuses_or_clears_the_bound_entry_and_stop_search_closes_it() {
    let bar = SearchBar::new().unwrap();
    let log = Log::default();
    let sink = log.clone();
    bar.connect_changed(move |change| {
        sink.push(match change.kind {
            SearchBarChangeKind::SearchMode => "mode",
            SearchBarChangeKind::ShowCloseButton => "close-button",
            SearchBarChangeKind::EntryConnection => "connection",
            SearchBarChangeKind::Destroyed => "destroyed",
        });
    });
    let sink = log.clone();
    bar.connect_property_notify(move |notification| {
        sink.push(format!(
            "notify:{:?}={}",
            notification.property, notification.value
        ));
    });
    assert!(!bar.search_mode());
    assert!(!bar.show_close_button());
    assert!(matches!(bar.escape(), Err(SearchBarError::NoEntry)));

    let (search, _) = clocked();
    bar.add(&OwnedWidget::new(search.clone())).unwrap();
    assert!(
        bar.connected_entry().is_some(),
        "a SearchEntry child connects itself"
    );
    assert_eq!(log.take(), ["connection"]);

    bar.set_search_mode(true).unwrap();
    assert!(bar.search_mode());
    assert!(bar.revealer().reveal_child());
    assert_eq!(log.take(), ["notify:SearchModeEnabled=true", "mode"]);
    bar.set_search_mode(true).unwrap();
    assert!(log.take().is_empty(), "an unchanged mode is silent");

    search.entry().set_text("pending query").unwrap();
    search
        .emit_action(SearchEntryActionKind::StopSearch)
        .unwrap();
    assert!(!bar.search_mode(), "stop-search closes the bar");
    assert_eq!(
        search.entry().get_text().unwrap(),
        "",
        "closing clears the entry"
    );
    assert_eq!(log.take(), ["notify:SearchModeEnabled=false", "mode"]);

    bar.set_show_close_button(true).unwrap();
    bar.set_show_close_button(true).unwrap();
    assert!(bar.property(SearchBarProperty::ShowCloseButton));
    // The Button visibility commit reports first; the property notification follows it.
    assert_eq!(log.take(), ["close-button", "notify:ShowCloseButton=true"]);
    bar.set_property(SearchBarProperty::SearchModeEnabled, true)
        .unwrap();
    assert!(bar.search_mode());
}

#[test]
fn search_bar_rebinding_retires_old_hooks_and_destroyed_entries_disconnect() {
    let bar = SearchBar::new().unwrap();
    let (search, _) = clocked();
    bar.connect_search_entry(Some(&search)).unwrap();
    let plain = Entry::new("plain body").unwrap();
    bar.connect_entry(Some(&plain)).unwrap();
    assert_eq!(
        bar.connected_entry().map(|entry| entry.get_text().unwrap()),
        Some("plain body".to_owned()),
        "the plain Entry replaced the SearchEntry"
    );
    bar.set_search_mode(true).unwrap();
    search
        .emit_action(SearchEntryActionKind::StopSearch)
        .unwrap();
    assert!(
        bar.search_mode(),
        "the replaced SearchEntry no longer closes the bar"
    );

    let log = Log::default();
    let sink = log.clone();
    bar.connect_changed(move |change| {
        if change.kind == SearchBarChangeKind::EntryConnection {
            sink.push("connection");
        }
    });
    plain.widget().destroy();
    assert!(
        bar.connected_entry().is_none(),
        "destruction retires the weak binding"
    );
    assert_eq!(log.take(), ["connection"]);
    bar.connect_entry(None).unwrap();
    assert_eq!(log.take(), ["connection"]);
    assert!(matches!(bar.escape(), Err(SearchBarError::NoEntry)));

    // Escape conceals only through an eligible connected Entry.
    let shown = Entry::new("text").unwrap();
    bar.connect_entry(Some(&shown)).unwrap();
    assert!(matches!(
        bar.escape(),
        Err(SearchBarError::Widget(WidgetError::Hidden))
    ));
    shown.widget().show().unwrap();
    bar.escape().unwrap();
    assert!(!bar.search_mode());
    assert_eq!(shown.get_text().unwrap(), "");
    let weak = bar.downgrade();
    bar.widget().destroy();
    drop(bar);
    assert!(weak.upgrade().is_none());
}
