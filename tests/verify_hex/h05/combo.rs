//! Module: hex_toolkit.tests.verify_hex.h05.combo
//! Purpose: Prove the typed ComboBoxModel: stable active rows, Clear and FirstAvailable
//! removal, model replacement, user selection and activation, observers, and the adopted
//! optional Entry with its parent claim, text changes and forwarded activation.
//! Created: 2026-11-18
//! Architecture: ListModel<&str> rows give stable handles; positions are checked after
//! removals and reorders. Changes and activations record into one Log.

use crate::hex_h05_support::Log;
use hex_toolkit::combo_box::{
    ComboBoxChangeKind, ComboBoxError, ComboBoxModel, ComboRemovalPolicy,
};
use hex_toolkit::entry::Entry;
use hex_toolkit::list_model::{ListModel, ListModelError};
use hex_toolkit::list_selection::ListSelectionError;
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::widget::WidgetError;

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
        let kind = match change.kind {
            ComboBoxChangeKind::ActiveChanged => "active",
            ComboBoxChangeKind::ModelChanged => "model",
            ComboBoxChangeKind::ModelReplaced => "replaced",
            ComboBoxChangeKind::RemovalPolicyChanged => "policy",
            ComboBoxChangeKind::EntryTextChanged => "entry-text",
        };
        let active = change.active.as_ref().map_or("-", |row| *row.value);
        sink.push(format!("{kind}:{active}"));
    });
}

#[test]
fn active_rows_keep_stable_handles_and_follow_the_removal_policy() {
    let rows = model(&["red", "green", "blue"]);
    let combo = ComboBoxModel::new(rows.clone()).unwrap();
    let log = Log::default();
    record(&combo, &log);
    assert_eq!(combo.removal_policy(), ComboRemovalPolicy::Clear);
    assert_eq!(combo.active_index(), None);
    combo.set_active_index(Some(1)).unwrap();
    let green = combo.active_handle().unwrap();
    assert_eq!(
        combo.active_path().unwrap(),
        Some(TreePath::from_indices(&[1]).unwrap())
    );
    assert_eq!(log.take(), ["active:green"]);

    // Removing an earlier row moves the index but keeps the handle.
    let red = rows.handle_at(0).unwrap();
    rows.remove(red).unwrap();
    assert_eq!(combo.active_handle(), Some(green));
    assert_eq!(combo.active_index(), Some(0));
    assert_eq!(
        combo.set_active_handle(Some(red)),
        Err(ComboBoxError::Selection(ListSelectionError::Model(
            ListModelError::StaleHandle
        )))
    );
    assert_eq!(
        combo.active_handle(),
        Some(green),
        "a refused selection changes nothing"
    );
    assert_eq!(
        combo.set_active_index(Some(9)),
        Err(ComboBoxError::Model(ListModelError::IndexOutOfBounds))
    );
    log.take();

    // Clear policy: removing the active row leaves none.
    rows.remove(green).unwrap();
    assert_eq!(combo.active_row().map(|row| *row.value), None);
    assert!(log.take().contains(&"model:-".to_owned()));

    // FirstAvailable: an explicit clear or removal falls back to the first current row.
    combo
        .set_removal_policy(ComboRemovalPolicy::FirstAvailable)
        .unwrap();
    assert_eq!(combo.active_row().map(|row| *row.value), Some("blue"));
    rows.append("cyan").ok().unwrap();
    combo.set_active_index(Some(1)).unwrap();
    combo.set_active_handle(None).unwrap();
    assert_eq!(combo.active_row().map(|row| *row.value), Some("blue"));
    let blue = combo.active_handle().unwrap();
    rows.remove(blue).unwrap();
    assert_eq!(combo.active_row().map(|row| *row.value), Some("cyan"));
    combo.set_removal_policy(ComboRemovalPolicy::Clear).unwrap();
    assert_eq!(
        combo.active_row().map(|row| *row.value),
        Some("cyan"),
        "switching to Clear keeps the current row"
    );
    let foreign = model(&["x"]).handle_at(0).unwrap();
    assert_eq!(
        combo.set_active_handle(Some(foreign)),
        Err(ComboBoxError::Selection(ListSelectionError::Model(
            ListModelError::ForeignHandle
        )))
    );
}

#[test]
fn model_replacement_detaches_the_old_source_and_reapplies_the_policy() {
    let old = model(&["a", "b"]);
    let combo = ComboBoxModel::new(old.clone()).unwrap();
    combo
        .set_removal_policy(ComboRemovalPolicy::FirstAvailable)
        .unwrap();
    assert_eq!(combo.active_row().map(|row| *row.value), Some("a"));
    let log = Log::default();
    record(&combo, &log);
    let fresh = model(&["x", "y"]);
    combo.set_model(fresh.clone()).unwrap();
    assert_eq!(combo.active_row().map(|row| *row.value), Some("x"));
    let names = log.take();
    assert!(names.contains(&"replaced:x".to_owned()), "{names:?}");
    // The old model no longer drives the combo; the new one does.
    old.remove(old.handle_at(0).unwrap()).unwrap();
    assert!(log.take().is_empty());
    fresh.insert(0, "w").ok().unwrap();
    assert_eq!(combo.active_index(), Some(1), "the active row moved down");
    assert_eq!(combo.model_rows().len(), 3);

    // Observers are weak: dropping the combo leaves the model usable.
    let weak = combo.downgrade();
    drop(combo);
    assert!(weak.upgrade().is_none());
    fresh.append("z").ok().unwrap();
    assert_eq!(fresh.len(), 4);
}

#[test]
fn user_selection_and_activation_require_an_eligible_widget() {
    let rows = model(&["one", "two"]);
    let combo = ComboBoxModel::new(rows.clone()).unwrap();
    let log = Log::default();
    let sink = log.clone();
    combo.connect_activate(move |active| {
        sink.push(format!(
            "activate:{}",
            active.as_ref().map_or("-", |row| *row.value)
        ));
    });
    let two = rows.handle_at(1).unwrap();
    assert_eq!(
        combo.select_user(two),
        Err(ComboBoxError::Widget(WidgetError::Hidden))
    );
    assert_eq!(
        combo.activate(),
        Err(ComboBoxError::Widget(WidgetError::Hidden))
    );
    assert_eq!(
        combo.active_handle(),
        None,
        "a refused user choice changes nothing"
    );
    combo.set_active_handle(Some(two)).unwrap();
    assert_eq!(
        combo.active_handle(),
        Some(two),
        "programmatic changes bypass eligibility"
    );
    combo.widget().show().unwrap();
    combo.activate().unwrap();
    combo.select_user(rows.handle_at(0).unwrap()).unwrap();
    combo.activate().unwrap();
    assert_eq!(log.take(), ["activate:two", "activate:one"]);
    combo.widget().set_sensitive(false).unwrap();
    assert_eq!(
        combo.select_user(two),
        Err(ComboBoxError::Widget(WidgetError::Insensitive))
    );

    // A changed observer may change the selection reentrantly.
    let reentrant = ComboBoxModel::new(model(&["p", "q"])).unwrap();
    let weak = reentrant.downgrade();
    reentrant.connect_changed(move |change| {
        if change.active.as_ref().is_some_and(|row| *row.value == "p") {
            weak.upgrade().unwrap().set_active_index(Some(1)).unwrap();
        }
    });
    reentrant.set_active_index(Some(0)).unwrap();
    assert_eq!(reentrant.active_row().map(|row| *row.value), Some("q"));
}

#[test]
fn an_adopted_entry_reports_text_changes_and_forwards_eligible_activation() {
    let rows = model(&["alpha", "beta"]);
    let entry = Entry::new("typed").unwrap();
    let combo = ComboBoxModel::new_with_entry(rows.clone(), entry.clone()).unwrap();
    assert!(
        entry.widget().has_container_parent(),
        "the combo claims its Entry"
    );
    assert_eq!(
        entry.get_text().unwrap(),
        "typed",
        "adoption keeps the text"
    );
    assert!(
        ComboBoxModel::new_with_entry(model(&[]), entry.clone()).is_err(),
        "a parented Entry cannot be adopted twice"
    );
    let log = Log::default();
    record(&combo, &log);
    combo.set_active_index(Some(1)).unwrap();
    entry.set_text("free text").unwrap();
    assert_eq!(log.take(), ["active:beta", "entry-text:beta"]);
    assert_eq!(
        combo.active_row().map(|row| *row.value),
        Some("beta"),
        "row labels are never inferred from Entry text"
    );

    let activations = Log::default();
    let sink = activations.clone();
    combo.connect_activate(move |active| {
        sink.push(format!(
            "activate:{}",
            active.as_ref().map_or("-", |row| *row.value)
        ));
    });
    entry.activate().unwrap();
    assert!(
        activations.take().is_empty(),
        "a hidden combo does not forward"
    );
    assert_eq!(
        combo.take_source_error(),
        Some(ComboBoxError::Widget(WidgetError::Hidden))
    );
    combo.widget().show().unwrap();
    entry.widget().show().unwrap();
    entry.activate().unwrap();
    assert_eq!(activations.take(), ["activate:beta"]);
    assert_eq!(combo.take_source_error(), None);

    // Dropping the combo releases exactly its claim; the Entry survives.
    drop(combo);
    assert!(!entry.widget().has_container_parent());
    assert_eq!(entry.get_text().unwrap(), "free text");
    let destroyed = Entry::new("").unwrap();
    destroyed.widget().destroy();
    assert!(ComboBoxModel::new_with_entry(rows, destroyed).is_err());
}
