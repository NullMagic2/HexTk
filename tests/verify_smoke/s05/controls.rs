//! Module: hex_toolkit.tests.verify_smoke.s05.controls
//! Purpose: Smoke SearchBar, SearchEntry, Spinner, Switch, Statusbar, SizeGroup and
//! ShortcutsWindow.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle; SearchEntry debounce runs on
//! a caller clock; SizeGroup links two labels inside one offscreen host. ShortcutsWindow uses
//! a private event runtime and is destroyed without mapping (its toplevel is not offscreen).

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::MainContext;
use hex_toolkit::accelerator::AcceleratorPolicy;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::context::EventRuntime;
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventType};
use hex_toolkit::search_bar::{SearchBar, SearchBarProperty};
use hex_toolkit::search_entry::{
    SEARCH_ENTRY_DELAY_NS, SearchEntry, SearchEntryActionKind, SearchEntryChangeReason,
};
use hex_toolkit::shortcuts_window::{ShortcutsWindow, ShortcutsWindowProperty};
use hex_toolkit::size_group::{
    SizeGroupError, SizeGroupMode, SizeGroupProperty, SizeGroupPropertyValue, SizeGroupRegistry,
};
use hex_toolkit::spinner::Spinner;
use hex_toolkit::statusbar::{Statusbar, StatusbarError};
use hex_toolkit::switch::Switch;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const SEARCH_START_NS: u64 = 1_000;
const INTERNAL_SEARCH_PAGE: &str = "internal-search";

fn counter() -> (Rc<Cell<u32>>, impl Fn() + 'static) {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    (count, move || sink.set(sink.get() + 1))
}

#[test]
fn search_bar_defaults_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let bar = SearchBar::new().unwrap();
        assert!(!bar.search_mode() && !bar.show_close_button());
        assert!(bar.connected_entry().is_none());
        assert!(
            !bar.handle_event(&GdkEvent::new(GdkEventType::KeyPress))
                .unwrap(),
            "no connected entry propagates the event"
        );

        let log = NameLog::default();
        let sink = log.clone();
        bar.connect_property_notify(move |change| {
            sink.push(match change.property {
                SearchBarProperty::SearchModeEnabled => "search-mode-enabled",
                SearchBarProperty::ShowCloseButton => "show-close-button",
            })
        });
        for _ in 0..2 {
            bar.set_search_mode(true).unwrap();
            bar.set_show_close_button(true).unwrap();
        }
        assert!(bar.search_mode() && bar.show_close_button());
        assert!(bar.property(SearchBarProperty::SearchModeEnabled));
        assert_eq!(log.count("search-mode-enabled"), 1);
        assert_eq!(log.count("show-close-button"), 1);
        assert!(
            !bar.handle_event(&GdkEvent::new(GdkEventType::KeyPress))
                .unwrap(),
            "an enabled bar does not capture"
        );

        let entry = Entry::new("typed").unwrap();
        bar.connect_entry(Some(&entry)).unwrap();
        assert!(bar.connected_entry().is_some());
        bar.set_search_mode(false).unwrap();
        assert_eq!(
            entry.get_text().unwrap(),
            "",
            "leaving search mode clears the entry"
        );
        bar.connect_entry(None).unwrap();
        assert!(bar.connected_entry().is_none());

        let label = Label::new("Find");
        label.widget().show().unwrap();
        bar.add(&OwnedWidget::new(label.clone())).unwrap();
        bar.set_search_mode(true).unwrap();
        let owned = OwnedWidget::new(bar.clone());
        OffscreenHost::cycle(&owned);
        assert!(bar.take_class_error().is_none());
        let _ = (bar.search_mode(), bar.show_close_button());
    });
}

#[test]
fn search_entry_debounce_and_match_signals() {
    on_scenario_stack(|| {
        let now = Rc::new(Cell::new(SEARCH_START_NS));
        let clock = now.clone();
        let search = SearchEntry::new(move || clock.get()).unwrap();
        assert_eq!(&*search.widget().get_name(), "GtkSearchEntry");
        assert!(search.pending_deadline().is_none());

        let reasons = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = reasons.clone();
        search.connect_search_changed(move |reason| sink.borrow_mut().push(*reason));
        search.entry().set_text("abc").unwrap();
        let deadline = search
            .pending_deadline()
            .expect("typing schedules search-changed");
        assert_eq!(deadline.due_ns, SEARCH_START_NS + SEARCH_ENTRY_DELAY_NS);
        assert!(!search.advance(deadline.due_ns - 1).unwrap(), "not yet due");
        assert!(search.advance(deadline.due_ns).unwrap());
        assert_eq!(
            reasons.borrow().as_slice(),
            &[SearchEntryChangeReason::Deadline(deadline)]
        );
        search.entry().set_text("").unwrap();
        assert_eq!(
            reasons.borrow().last(),
            Some(&SearchEntryChangeReason::EmptyText),
            "clearing the text reports at once"
        );
        assert!(search.advance(0).is_err(), "the clock never runs backwards");

        let (next, bump_next) = counter();
        let (previous, bump_previous) = counter();
        let (stop, bump_stop) = counter();
        search.connect_next_match(move |_| bump_next());
        search.connect_previous_match(move |_| bump_previous());
        search.connect_stop_search(move |_| bump_stop());
        search
            .emit_action(SearchEntryActionKind::NextMatch)
            .unwrap();
        search
            .emit_action(SearchEntryActionKind::PreviousMatch)
            .unwrap();
        search
            .emit_action(SearchEntryActionKind::StopSearch)
            .unwrap();
        assert_eq!((next.get(), previous.get(), stop.get()), (1, 1, 1));

        let owned = OwnedWidget::new(search.clone());
        OffscreenHost::cycle(&owned);
        assert!(
            search
                .emit_action(SearchEntryActionKind::NextMatch)
                .is_err()
        );
        assert!(
            search.advance(u64::MAX).is_err(),
            "a destroyed entry refuses"
        );
    });
}

#[test]
fn spinner_and_switch_defaults_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let spinner = Spinner::new();
        assert!(!spinner.is_running() && !spinner.active_property());
        let actives = Rc::new(Cell::new(0));
        let sink = actives.clone();
        spinner.connect_active_notify(move |_| sink.set(sink.get() + 1));
        spinner.start().unwrap();
        spinner.start().unwrap();
        assert!(spinner.is_running());
        assert_eq!(actives.get(), 1, "notify::active only on a change");
        spinner.stop().unwrap();
        assert!(!spinner.is_running());
        spinner.set_active_property(true).unwrap();
        assert!(spinner.active_property());
        OffscreenHost::cycle(&OwnedWidget::new(spinner.clone()));
        let _ = spinner.is_running();

        let switch = Switch::new();
        assert!(!switch.is_active() && !switch.state());
        let log = NameLog::default();
        let sink = log.clone();
        switch.connect_property_notify(move |change| sink.push(change.name));
        let (requests, bump) = counter();
        switch.on_state_set(move |_| {
            bump();
            false
        });
        switch.set_active(true).unwrap();
        switch.set_active(true).unwrap();
        assert!(switch.is_active());
        assert!(
            switch.state(),
            "the default state-set handler follows active"
        );
        assert_eq!(requests.get(), 1, "state-set once per real change");
        assert_eq!((log.count("active"), log.count("state")), (1, 1));
        switch.set_state(false).unwrap();
        assert!(
            !switch.state() && !switch.is_active(),
            "state drives active"
        );
        assert_eq!(switch.property("state"), Some(false));
        assert_eq!(switch.property("missing"), None);
        switch.set_animations_enabled(false);
        // GTK 3.24 (gtk-k08 controls probe): a hidden, unrealized switch still activates.
        switch.activate().unwrap();
        assert!(switch.is_active(), "a hidden switch activates");
        switch.activate().unwrap();
        let owned = OwnedWidget::new(switch.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        switch.activate().unwrap();
        assert!(switch.is_active(), "activate toggles without animation");
        host.unmap_and_destroy(&owned);
        assert!(switch.take_class_error().is_none());
        let _ = (switch.is_active(), switch.state());
    });
}

#[test]
fn statusbar_stack_of_messages_and_lifecycle() {
    on_scenario_stack(|| {
        let bar = Statusbar::new().unwrap();
        assert!(bar.messages().is_empty());
        let first = bar.get_context_id("files").unwrap();
        assert_eq!(first, 1, "context ids start at one");
        assert_eq!(bar.get_context_id("files").unwrap(), first);
        let second = bar.get_context_id("network").unwrap();
        assert_ne!(first, second);
        let _ = bar.get_message_area();

        let pushed = NameLog::default();
        let popped = NameLog::default();
        let sink = pushed.clone();
        bar.connect_text_pushed(move |event| sink.push(event.text.as_deref().unwrap_or("")));
        let sink = popped.clone();
        bar.connect_text_popped(move |event| sink.push(event.text.as_deref().unwrap_or("-")));
        let saved = bar.push(first, "Saved").unwrap();
        assert_eq!(saved, 1, "message ids start at one");
        let online = bar.push(second, "Online").unwrap();
        bar.push(first, "Loaded").unwrap();
        assert_eq!(bar.messages().len(), 3);
        assert_eq!(pushed.count("Online"), 1);

        bar.remove(second, online).unwrap();
        assert_eq!(bar.messages().len(), 2);
        assert_eq!(popped.len(), 0, "removing a hidden message emits nothing");
        bar.pop(first).unwrap();
        assert_eq!(popped.count("Saved"), 1, "pop reports the new top");
        bar.remove_all(first).unwrap();
        assert!(bar.messages().is_empty());
        assert_eq!(popped.count("-"), 1, "an empty bar reports no text");
        assert!(matches!(
            bar.remove(first, 0),
            Err(StatusbarError::InvalidMessageId)
        ));
        bar.pop(second).unwrap();

        bar.push(first, "Ready").unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(bar.clone()));
        assert!(
            bar.messages().is_empty(),
            "destroy frees the messages as GTK does"
        );
    });
}

#[test]
fn size_group_defaults_round_trips_and_linking() {
    on_scenario_stack(|| {
        let registry = SizeGroupRegistry::new();
        let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        assert_eq!(group.mode().unwrap(), SizeGroupMode::Horizontal);
        assert!(!group.ignore_hidden().unwrap());
        assert!(group.get_widgets().unwrap().is_empty());

        let log = NameLog::default();
        let sink = log.clone();
        group
            .connect_property_notified(move |change| sink.push(change.property.name()))
            .unwrap();
        for _ in 0..2 {
            group.set_mode(SizeGroupMode::Both).unwrap();
            group.set_ignore_hidden(true).unwrap();
        }
        assert_eq!(group.mode().unwrap(), SizeGroupMode::Both);
        assert!(group.ignore_hidden().unwrap());
        assert_eq!((log.count("mode"), log.count("ignore-hidden")), (1, 1));
        assert!(matches!(
            group.set_property(
                SizeGroupProperty::Mode,
                SizeGroupPropertyValue::Boolean(true)
            ),
            Err(SizeGroupError::PropertyTypeMismatch(
                SizeGroupProperty::Mode
            ))
        ));
        group.set_mode(SizeGroupMode::Horizontal).unwrap();

        let short = Label::new("a");
        let long = Label::new("a much longer label");
        let body = WidgetBox::new(BoxOrientation::Vertical, 0);
        for label in [&short, &long] {
            label.widget().show().unwrap();
            body.add(OwnedWidget::new(label.clone())).unwrap();
        }
        let short_id = group.add_widget(&short.widget()).unwrap();
        let long_id = group.add_widget(&long.widget()).unwrap();
        assert_eq!(group.add_widget(&short.widget()).unwrap(), short_id);
        assert_eq!(
            group.members().unwrap(),
            vec![long_id, short_id],
            "newest first"
        );

        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(body.clone());
        host.map(&owned);
        let width = |label: &Label| label.widget().get_preferred_width().unwrap();
        assert_eq!(width(&short), width(&long), "grouped widths match");
        assert_eq!(
            short.widget().allocation().width,
            long.widget().allocation().width
        );
        group.remove_widget(short_id).unwrap();
        assert!(matches!(
            group.remove_widget(short_id),
            Err(SizeGroupError::NotMember)
        ));
        assert!(
            width(&short).natural < width(&long).natural,
            "a removed widget stands alone"
        );
        host.unmap_and_destroy(&owned);
        assert!(
            group.get_widgets().unwrap().is_empty(),
            "destroyed members are skipped"
        );
        assert!(
            group.add_widget(&long.widget()).is_err(),
            "destroyed widgets are refused"
        );
    });
}

#[test]
fn shortcuts_window_names_and_keybinding_signals() {
    on_scenario_stack(|| {
        let runtime = EventRuntime::new(MainContext::new());
        let window =
            ShortcutsWindow::new(&runtime, AcceleratorPolicy::default(), || SEARCH_START_NS)
                .unwrap();
        assert_eq!(
            window.section_name().as_deref(),
            Some(INTERNAL_SEARCH_PAGE),
            "the internal search page is the first stack page"
        );
        assert!(window.view_name().is_none());
        assert!(window.sections().is_empty());

        let log = NameLog::default();
        let sink = log.clone();
        window.connect_notify(move |change| {
            sink.push(match change.property {
                ShortcutsWindowProperty::SectionName => "section-name",
                ShortcutsWindowProperty::ViewName => "view-name",
            })
        });
        window.set_view_name(Some("editor")).unwrap();
        assert_eq!(window.view_name().as_deref(), Some("editor"));
        assert_eq!(
            window
                .property(ShortcutsWindowProperty::ViewName)
                .as_deref(),
            Some("editor")
        );
        window.set_section_name(Some("missing")).unwrap();
        assert_eq!(
            window.section_name().as_deref(),
            Some(INTERNAL_SEARCH_PAGE),
            "an unknown section selects nothing"
        );
        assert_eq!((log.count("view-name"), log.count("section-name")), (1, 1));
        window.set_view_name(None).unwrap();
        assert!(window.view_name().is_none());

        let (searches, bump) = counter();
        window.connect_search(move |_| bump());
        window.search().unwrap();
        assert_eq!(searches.get(), 1);
        assert!(
            window.search_bar().search_mode(),
            "search opens the search bar"
        );

        window.window().widget().destroy();
        assert!(window.widget().is_destroyed());
        let _ = (window.view_name(), window.sections());
    });
}
