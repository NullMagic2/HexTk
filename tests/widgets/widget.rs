//! Module: hex_toolkit.tests.widget
//! Purpose: Verify independent widget state, interaction and lifecycle contracts.
//! Created: 2026-10-05
//! Architecture: Public Rust widget APIs are observed through state snapshots,
//! callback traces and destructor probes. These tests exercise no native rendering,
//! backend input, text shaping, accessibility or complete GTK class parity.

use hex_toolkit::{Button, Label, PropertyChange, ToggleButton, WidgetChange,
    WidgetError, WidgetState};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ORIGINAL_TEXT: &str = "Original";
const NEXT_TEXT: &str = "Next";
const REENTRANT_TEXT: &str = "Reentered";
const UNICODE_TEXT: &str = "Hex Toolkit — 日本語 🦀";

#[test]
fn property_changes_have_typed_old_and_new_values_and_deduplicate() {
    {
        let widget = WidgetState::new();
        assert!(!widget.is_visible());
        assert!(widget.is_sensitive());
        assert!(!widget.is_destroyed());
    }

    let widget = WidgetState::new();
    let changes = Rc::new(RefCell::new(Vec::new()));
    let observed = changes.clone();
    widget.connect_changed(move |change| observed.borrow_mut().push(change.clone())).unwrap();
    widget.set_visible(false).unwrap();
    widget.set_visible(true).unwrap();
    widget.set_visible(true).unwrap();
    widget.set_sensitive(false).unwrap();
    widget.set_sensitive(false).unwrap();
    assert_eq!(*changes.borrow(), vec![
        WidgetChange::Visible(PropertyChange { previous: false, current: true }),
        WidgetChange::Sensitive(PropertyChange { previous: true, current: false }),
    ]);
}

#[test]
fn callbacks_see_committed_state_and_can_reenter_properties() {
    let widget = WidgetState::new();
    let weak = widget.downgrade();
    let observed = Rc::new(RefCell::new(Vec::new()));
    let trace = observed.clone();
    widget.connect_changed(move |change| {
        trace.borrow_mut().push(change.clone());
        let widget = weak.upgrade().unwrap();
        match change {
            WidgetChange::Visible(value) => {
                assert_eq!(widget.is_visible(), value.current);
                widget.set_sensitive(false).unwrap();
            }
            WidgetChange::Sensitive(value) => assert_eq!(widget.is_sensitive(), value.current),
            WidgetChange::Destroyed => panic!("unexpected destruction"),
            other => panic!("unexpected widget change in property fixture: {other:?}"),
        }
    }).unwrap();
    widget.set_visible(true).unwrap();
    assert_eq!(*observed.borrow(), vec![
        WidgetChange::Visible(PropertyChange { previous: false, current: true }),
        WidgetChange::Sensitive(PropertyChange { previous: true, current: false }),
    ]);
}

#[test]
fn explicit_destruction_hides_first_then_is_terminal_idempotent_and_observable() {
    // gtk_widget_dispose hides a visible unparented widget before destruction.
    let widget = WidgetState::new();
    widget.set_visible(true).unwrap();
    let weak = widget.downgrade();
    let changes = Rc::new(RefCell::new(Vec::new()));
    let observed = changes.clone();
    widget.connect_changed(move |change| {
        observed.borrow_mut().push(change.clone());
        if *change == WidgetChange::Destroyed {
            let widget = weak.upgrade().unwrap();
            assert!(widget.is_destroyed());
            widget.destroy();
            assert_eq!(widget.set_visible(false), Err(WidgetError::Destroyed));
        }
    }).unwrap();
    widget.destroy();
    widget.destroy();
    assert_eq!(*changes.borrow(), vec![
        WidgetChange::Visible(PropertyChange { previous: true, current: false }),
        WidgetChange::Destroyed,
    ]);
    assert!(!widget.is_visible());
    assert!(widget.is_sensitive());
    assert_eq!(widget.set_sensitive(true), Err(WidgetError::Destroyed));
    assert_eq!(widget.connect_changed(|_| {}), Err(WidgetError::Destroyed));
}

#[test]
fn clones_share_properties_but_weak_handles_do_not_keep_them_alive() {
    let widget = WidgetState::new();
    let weak = widget.downgrade();
    let clone = widget.clone();
    clone.set_visible(true).unwrap();
    assert!(widget.is_visible());
    drop(widget);
    assert!(weak.upgrade().is_some());
    drop(clone);
    assert!(weak.upgrade().is_none());
}

#[test]
fn label_owns_unicode_text_and_deduplicates_changes() {
    let mut source = UNICODE_TEXT.to_owned();
    let label = Label::new(source.clone());
    source.clear();
    assert_eq!(label.text(), UNICODE_TEXT);
    let observed = Rc::new(RefCell::new(Vec::new()));
    let trace = observed.clone();
    label.connect_text_changed(move |change| trace.borrow_mut().push(change.clone()));
    label.set_text(UNICODE_TEXT).unwrap();
    label.set_text(NEXT_TEXT).unwrap();
    label.set_text(NEXT_TEXT.to_owned()).unwrap();
    assert_eq!(*observed.borrow(), vec![PropertyChange {
        previous: UNICODE_TEXT.to_owned(), current: NEXT_TEXT.to_owned(),
    }]);
    let mut snapshot = label.text();
    snapshot.clear();
    assert_eq!(label.text(), NEXT_TEXT);
}

#[test]
fn label_callback_reentry_keeps_independent_transition_snapshots() {
    let label = Label::new(ORIGINAL_TEXT);
    let weak = label.downgrade();
    let observed = Rc::new(RefCell::new(Vec::new()));
    let trace = observed.clone();
    label.connect_text_changed(move |change| {
        trace.borrow_mut().push(change.clone());
        if change.current == NEXT_TEXT {
            let label = weak.upgrade().unwrap();
            assert_eq!(label.text(), NEXT_TEXT);
            label.set_text(REENTRANT_TEXT).unwrap();
        }
    });
    label.set_text(NEXT_TEXT).unwrap();
    assert_eq!(label.text(), REENTRANT_TEXT);
    assert_eq!(*observed.borrow(), vec![
        PropertyChange { previous: ORIGINAL_TEXT.to_owned(), current: NEXT_TEXT.to_owned() },
        PropertyChange { previous: NEXT_TEXT.to_owned(), current: REENTRANT_TEXT.to_owned() },
    ]);
}

#[test]
fn destruction_prevents_label_mutation_but_keeps_snapshot() {
    let label = Label::new(ORIGINAL_TEXT);
    label.widget().destroy();
    assert_eq!(label.set_text(NEXT_TEXT), Err(WidgetError::Destroyed));
    assert_eq!(label.set_text(ORIGINAL_TEXT), Err(WidgetError::Destroyed));
    assert_eq!(label.text(), ORIGINAL_TEXT);
}

#[test]
fn button_refuses_hidden_insensitive_and_destroyed_activation() {
    let button = Button::new(ORIGINAL_TEXT);
    let calls = Rc::new(Cell::new(0));
    let observed = calls.clone();
    button.connect_clicked(move |_| observed.set(observed.get() + 1)).unwrap();
    assert_eq!(button.activate(), Err(WidgetError::Hidden));
    button.widget().set_visible(true).unwrap();
    button.widget().set_sensitive(false).unwrap();
    assert_eq!(button.activate(), Err(WidgetError::Insensitive));
    button.widget().set_sensitive(true).unwrap();
    button.activate().unwrap();
    button.widget().destroy();
    assert_eq!(button.activate(), Err(WidgetError::Destroyed));
    assert_eq!(calls.get(), 1);
}

#[test]
fn button_label_changes_do_not_click_and_callbacks_can_reenter() {
    let button = Button::new(ORIGINAL_TEXT);
    let weak = button.downgrade();
    let changes = Rc::new(RefCell::new(Vec::new()));
    let trace = changes.clone();
    button.connect_label_changed(move |change| {
        trace.borrow_mut().push(change.clone());
        if change.current == NEXT_TEXT {
            weak.upgrade().unwrap().set_label(REENTRANT_TEXT).unwrap();
        }
    }).unwrap();
    button.connect_clicked(|_| panic!("label mutation must not click")).unwrap();
    button.set_label(NEXT_TEXT).unwrap();
    assert_eq!(button.label(), REENTRANT_TEXT);
    assert_eq!(*changes.borrow(), vec![
        PropertyChange { previous: ORIGINAL_TEXT.to_owned(), current: NEXT_TEXT.to_owned() },
        PropertyChange { previous: NEXT_TEXT.to_owned(), current: REENTRANT_TEXT.to_owned() },
    ]);
    // gtk_button_set_label notifies on every write, including an equal label.
    button.set_label(REENTRANT_TEXT).unwrap();
    assert_eq!(changes.borrow().len(), 3);
    assert_eq!(changes.borrow()[2], PropertyChange {
        previous: REENTRANT_TEXT.to_owned(), current: REENTRANT_TEXT.to_owned() });
}

#[test]
fn accepted_button_click_finishes_observers_after_reentrant_destruction() {
    let button = Button::new(ORIGINAL_TEXT);
    button.widget().set_visible(true).unwrap();
    let weak = button.downgrade();
    let trace = Rc::new(RefCell::new(Vec::new()));
    let first = trace.clone();
    button.connect_clicked(move |_| {
        first.borrow_mut().push("destroy");
        let button = weak.upgrade().unwrap();
        button.widget().destroy();
        assert_eq!(button.activate(), Err(WidgetError::Destroyed));
    }).unwrap();
    let second = trace.clone();
    button.connect_clicked(move |_| second.borrow_mut().push("later observer")).unwrap();
    button.activate().unwrap();
    // GTK 3.24 (gtk-k08 probe): dispose destroys every handler, so the pending later observer
    // of the running emission no longer runs.
    assert_eq!(*trace.borrow(), vec!["destroy"]);
}

#[test]
fn direct_active_changes_deduplicate_and_click_hidden_insensitive_toggle() {
    // gtk_toggle_button_set_active emits clicked for each real change, even when insensitive.
    let toggle = ToggleButton::new(ORIGINAL_TEXT);
    toggle.widget().set_sensitive(false).unwrap();
    let clicks = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    toggle.connect_clicked(move |_| counted.set(counted.get() + 1)).unwrap();
    let transitions = Rc::new(RefCell::new(Vec::new()));
    let observed = transitions.clone();
    toggle.connect_toggled(move |change| observed.borrow_mut().push(change.clone())).unwrap();
    toggle.set_active(false).unwrap();
    toggle.set_active(true).unwrap();
    toggle.set_active(true).unwrap();
    toggle.set_active(false).unwrap();
    assert_eq!(*transitions.borrow(), vec![
        PropertyChange { previous: false, current: true },
        PropertyChange { previous: true, current: false },
    ]);
    assert_eq!(clicks.get(), 2);
}

#[test]
fn toggle_activation_notifies_all_active_observers_before_clicks() {
    let toggle = ToggleButton::new(ORIGINAL_TEXT);
    toggle.widget().set_visible(true).unwrap();
    let trace = Rc::new(RefCell::new(Vec::new()));
    for name in ["toggle first", "toggle second"] {
        let trace = trace.clone();
        let weak = toggle.downgrade();
        toggle.connect_toggled(move |change| {
            assert!(change.current);
            assert!(weak.upgrade().unwrap().is_active());
            trace.borrow_mut().push(name);
        }).unwrap();
    }
    for name in ["click first", "click second"] {
        let trace = trace.clone();
        toggle.connect_clicked(move |_| trace.borrow_mut().push(name)).unwrap();
    }
    toggle.activate().unwrap();
    assert_eq!(*trace.borrow(), vec![
        "toggle first", "toggle second", "click first", "click second",
    ]);
}

#[test]
fn refused_toggle_activation_never_mutates_active_or_notifies() {
    let toggle = ToggleButton::new(ORIGINAL_TEXT);
    toggle.connect_toggled(|_| panic!("refused activation must not toggle")).unwrap();
    toggle.connect_clicked(|_| panic!("refused activation must not click")).unwrap();
    assert_eq!(toggle.activate(), Err(WidgetError::Hidden));
    assert!(!toggle.is_active());
    toggle.widget().set_visible(true).unwrap();
    toggle.widget().set_sensitive(false).unwrap();
    assert_eq!(toggle.activate(), Err(WidgetError::Insensitive));
    assert!(!toggle.is_active());
    toggle.widget().destroy();
    assert_eq!(toggle.activate(), Err(WidgetError::Destroyed));
    assert_eq!(toggle.set_active(true), Err(WidgetError::Destroyed));
    assert!(!toggle.is_active());
}

#[test]
fn active_callback_reentry_is_depth_first_and_click_observes_latest_state() {
    let toggle = ToggleButton::new(ORIGINAL_TEXT);
    toggle.widget().set_visible(true).unwrap();
    let weak = toggle.downgrade();
    let observed = Rc::new(RefCell::new(Vec::new()));
    let trace = observed.clone();
    toggle.connect_toggled(move |change| {
        trace.borrow_mut().push(change.clone());
        if change.current {
            weak.upgrade().unwrap().set_active(false).unwrap();
        }
    }).unwrap();
    let weak = toggle.downgrade();
    toggle.connect_clicked(move |_| assert!(!weak.upgrade().unwrap().is_active())).unwrap();
    toggle.activate().unwrap();
    assert!(!toggle.is_active());
    assert_eq!(*observed.borrow(), vec![
        PropertyChange { previous: false, current: true },
        PropertyChange { previous: true, current: false },
    ]);
}

#[test]
fn text_click_and_toggle_disconnections_report_missing_handlers() {
    {
        let widget = WidgetState::new();
        let handler = widget.connect_changed(|_| panic!("disconnected")).unwrap();
        assert!(widget.disconnect_changed(handler));
        assert!(!widget.disconnect_changed(handler));
        widget.set_visible(true).unwrap();
    }

    let label = Label::new(ORIGINAL_TEXT);
    let label_id = label.connect_text_changed(|_| panic!("disconnected"));
    assert!(label.disconnect_text_changed(label_id));
    assert!(!label.disconnect_text_changed(label_id));
    label.set_text(NEXT_TEXT).unwrap();

    let button = Button::new(ORIGINAL_TEXT);
    let text_id = button.connect_label_changed(|_| panic!("disconnected")).unwrap();
    assert!(button.disconnect_label_changed(text_id));
    assert!(!button.disconnect_label_changed(text_id));
    let click_id = button.connect_clicked(|_| panic!("disconnected")).unwrap();
    assert!(button.disconnect_clicked(click_id));
    assert!(!button.disconnect_clicked(click_id));
    button.widget().set_visible(true).unwrap();
    button.set_label(NEXT_TEXT).unwrap();
    button.activate().unwrap();

    let toggle = ToggleButton::new(ORIGINAL_TEXT);
    let text_id = toggle.connect_label_changed(|_| {}).unwrap();
    assert!(toggle.disconnect_label_changed(text_id));
    assert!(!toggle.disconnect_label_changed(text_id));
    let active_id = toggle.connect_toggled(|_| panic!("disconnected")).unwrap();
    assert!(toggle.disconnect_toggled(active_id));
    assert!(!toggle.disconnect_toggled(active_id));
    let click_id = toggle.connect_clicked(|_| panic!("disconnected")).unwrap();
    assert!(toggle.disconnect_clicked(click_id));
    assert!(!toggle.disconnect_clicked(click_id));
    toggle.set_active(true).unwrap();
}

struct DropProbe(Rc<Cell<bool>>);

impl Drop for DropProbe {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

#[test]
fn dropping_last_label_owner_destroys_once_and_releases_callbacks() {
    // Like the last g_object_unref, only the final owner disposes and emits destroy.
    let label = Label::new(ORIGINAL_TEXT);
    let weak = label.downgrade();
    let clone = label.clone();
    let released = Rc::new(Cell::new(false));
    let probe = DropProbe(released.clone());
    label.connect_text_changed(move |_| { let _keep_alive = &probe; });
    let changes = Rc::new(RefCell::new(Vec::new()));
    let observed = changes.clone();
    label.widget().connect_changed(move |change| observed.borrow_mut().push(change.clone())).unwrap();
    drop(label);
    assert!(changes.borrow().is_empty());
    assert!(!released.get());
    assert!(weak.upgrade().is_some());
    drop(clone);
    assert_eq!(*changes.borrow(), vec![WidgetChange::Destroyed]);
    assert!(released.get());
    assert!(weak.upgrade().is_none());
}

#[test]
fn explicit_destruction_releases_callbacks_and_refuses_new_ones() {
    let button = Button::new(ORIGINAL_TEXT);
    let weak = button.downgrade();
    let released = Rc::new(Cell::new(false));
    let probe = DropProbe(released.clone());
    let id = button.connect_clicked(move |_| { let _keep_alive = &probe; }).unwrap();
    button.widget().destroy();
    // GTK 3.24 (gtk-k08 probe): dispose destroys the clicked handlers, so the callback is
    // released at destroy and its id is no longer connected.
    assert!(released.get());
    assert!(!button.disconnect_clicked(id));
    assert_eq!(button.connect_clicked(|_| {}), Err(WidgetError::Destroyed));
    assert_eq!(button.connect_label_changed(|_| {}), Err(WidgetError::Destroyed));
    assert_eq!(button.set_label(NEXT_TEXT), Err(WidgetError::Destroyed));
    drop(button);
    assert!(weak.upgrade().is_none());
}

#[test]
fn toggle_clone_and_weak_callback_ownership_release_on_last_drop() {
    let toggle = ToggleButton::new(ORIGINAL_TEXT);
    let weak = toggle.downgrade();
    let captured = weak.clone();
    toggle.connect_toggled(move |_| assert!(captured.upgrade().is_some())).unwrap();
    let clone = toggle.clone();
    clone.set_label(NEXT_TEXT).unwrap();
    clone.set_active(true).unwrap();
    assert_eq!(toggle.label(), NEXT_TEXT);
    assert!(toggle.is_active());
    drop(toggle);
    assert!(weak.upgrade().is_some());
    drop(clone);
    assert!(weak.upgrade().is_none());
}

#[test]
fn widget_handler_ids_cannot_disconnect_other_signal_registries() {
    let button = Button::new(ORIGINAL_TEXT);
    let trace = Rc::new(RefCell::new(Vec::new()));
    let observed = trace.clone();
    let text_id = button.connect_label_changed(move |_| observed.borrow_mut().push("label"))
        .unwrap();
    let observed = trace.clone();
    let click_id = button.connect_clicked(move |_| observed.borrow_mut().push("click")).unwrap();
    assert!(!button.disconnect_clicked(text_id));
    assert!(!button.disconnect_label_changed(click_id));
    button.set_label(NEXT_TEXT).unwrap();
    button.widget().set_visible(true).unwrap();
    button.activate().unwrap();
    assert_eq!(*trace.borrow(), vec!["label", "click"]);
    assert!(button.disconnect_label_changed(text_id));
    assert!(button.disconnect_clicked(click_id));
}
