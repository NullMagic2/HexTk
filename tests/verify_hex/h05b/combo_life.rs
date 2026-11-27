//! Module: hex_toolkit.tests.verify_hex.h05b.combo_life
//! Purpose: Prove the typed ComboBoxModel lifecycle: its adopted Entry follows recursive showing
//! and the combo's destruction, user actions inherit the combo's eligibility, and a destroyed
//! combo keeps its active row, refuses every selection write and delivers nothing.
//! Created: 2026-11-24
//! Architecture: ListModel<&str> rows give stable handles; changes and activations record into one
//! Log. Destroy follows GTK's container rule: the adopted child dies with its combo.

use crate::hex_h05_support::Log;
use hex_toolkit::combo_box::{ComboBoxError, ComboBoxModel, ComboRemovalPolicy};
use hex_toolkit::entry::{Entry, EntryError};
use hex_toolkit::list_model::ListModel;
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::widget::WidgetError;

const DESTROYED: ComboBoxError = ComboBoxError::Widget(WidgetError::Destroyed);

fn model(values: &[&'static str]) -> ListModel<&'static str> {
    let model = ListModel::new();
    for value in values {
        model.append(*value).ok().unwrap();
    }
    model
}

fn record(combo: &ComboBoxModel<&'static str>, log: &Log) {
    let sink = log.clone();
    combo.connect_changed(move |change| {
        let active = change.active.as_ref().map_or("-", |row| *row.value);
        sink.push(format!("{:?}:{active}", change.kind));
    });
    let sink = log.clone();
    combo.connect_activate(move |active| {
        sink.push(format!(
            "activate:{}",
            active.as_ref().map_or("-", |row| *row.value)
        ));
    });
}

#[test]
fn the_adopted_entry_follows_recursive_showing_and_combo_eligibility() {
    let rows = model(&["one", "two"]);
    let entry = Entry::new("typed").unwrap();
    let combo = ComboBoxModel::new_with_entry(rows.clone(), entry.clone()).unwrap();
    let adopted = combo.entry().expect("the combo exposes its Entry");
    adopted.set_text("shared").unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "shared",
        "the same Entry state, not a copy"
    );
    combo.widget().show_all().unwrap();
    assert!(
        entry.widget().is_visible(),
        "show_all reaches the adopted Entry"
    );
    let log = Log::default();
    record(&combo, &log);
    entry.activate().unwrap();
    assert_eq!(log.take(), ["activate:-"], "forwarded with no active row");

    // The Entry is live but the combo is not eligible: forwarding refuses and records why.
    combo.widget().set_sensitive(false).unwrap();
    entry.activate().unwrap();
    assert!(log.names().is_empty());
    assert_eq!(
        combo.take_source_error(),
        Some(ComboBoxError::Widget(WidgetError::Insensitive))
    );
    assert_eq!(
        entry.commit_text("x"),
        Err(EntryError::Widget(WidgetError::Insensitive)),
        "the Entry inherits its combo's sensitivity"
    );
    combo.widget().set_sensitive(true).unwrap();
    entry.widget().hide().unwrap();
    entry.activate().unwrap();
    assert_eq!(
        combo.take_source_error(),
        Some(ComboBoxError::Entry(EntryError::Widget(
            WidgetError::Hidden
        )))
    );
    assert!(log.names().is_empty());
    // Programmatic edits stay allowed on a hidden adopted Entry.
    entry.set_text("programmatic").unwrap();
    assert_eq!(log.take(), ["EntryTextChanged:-"]);
}

#[test]
fn a_destroyed_combo_destroys_its_entry_and_refuses_selection_writes() {
    let rows = model(&["red", "green", "blue"]);
    let entry = Entry::new("").unwrap();
    let combo = ComboBoxModel::new_with_entry(rows.clone(), entry.clone()).unwrap();
    combo.widget().show_all().unwrap();
    combo.set_active_index(Some(1)).unwrap();
    let green = combo.active_handle().unwrap();
    let log = Log::default();
    record(&combo, &log);

    combo.widget().destroy();
    assert!(
        entry.widget().is_destroyed(),
        "the adopted child dies with its combo"
    );
    log.take();
    let writes: [(&str, Result<(), ComboBoxError>); 6] = [
        ("set_active_index", combo.set_active_index(Some(2))),
        ("set_active_handle", combo.set_active_handle(None)),
        (
            "set_active_path",
            combo.set_active_path(Some(&TreePath::from_indices(&[0]).unwrap())),
        ),
        ("set_model", combo.set_model(model(&["x"]))),
        (
            "set_removal_policy",
            combo.set_removal_policy(ComboRemovalPolicy::FirstAvailable),
        ),
        ("select_user", combo.select_user(green)),
    ];
    for (name, result) in writes {
        assert_eq!(result, Err(DESTROYED), "{name} after destroy");
    }
    assert_eq!(combo.activate(), Err(DESTROYED));
    assert_eq!(combo.active_handle(), Some(green), "the active row is kept");
    assert_eq!(combo.removal_policy(), ComboRemovalPolicy::Clear);
    assert_eq!(combo.model_rows().len(), 3);

    // Source edits after destroy reach no observer.
    rows.remove(green).unwrap();
    rows.append("cyan").ok().unwrap();
    assert!(
        log.names().is_empty(),
        "nothing is delivered: {:?}",
        log.names()
    );
    let weak = combo.downgrade();
    drop(combo);
    assert!(weak.upgrade().is_none());
    assert_eq!(rows.len(), 3, "the model outlives its combo");
}
