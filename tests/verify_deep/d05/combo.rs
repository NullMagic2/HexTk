//! Module: hex_toolkit.tests.verify_deep.d05.combo
//! Purpose: Verify GTK 3.24 ComboBox and ComboBoxText dispatch: changed before notify::active
//! and notify::active-id, no emission for an unchanged row, row insertion and removal around
//! the active row, active-id lookups, entry mode (entry edits unset the active row and still
//! emit changed), format-entry-text, move-active with stops and separators, and the popup
//! and popdown signals of a mapped combo on Xvfb with keyboard selection.
//! Created: 2026-11-17
//! Architecture: Model scenarios are pure; popup scenarios open the d01 Scene holding the
//! combo and drive XTEST keys with bounded settling. Emissions go into a NameLog.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene};
use crate::deep_d05_harness::take;
use crate::fixture::{NameLog, bind_text_services, on_scenario_stack};
use hex_toolkit::column_store::ColumnValue;
use hex_toolkit::combo_box::{ComboBox, ComboBoxText, ComboProperty};
use hex_toolkit::range::RangeAction;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

/// Records changed, changed-after, notify::active and notify::active-id with the index.
fn record_combo(combo: &ComboBox, log: &NameLog) {
    let sink = log.clone();
    combo.connect_changed(move |combo| {
        sink.push(&format!("changed:{:?}", combo.get_active().unwrap()));
    });
    let sink = log.clone();
    combo.connect_changed_after(move |_| sink.push("changed-after"));
    for property in ["active", "active-id"] {
        let sink = log.clone();
        combo.widget().connect_notify(Some(property), move |event| {
            sink.push(&format!("notify::{}", event.name));
        });
    }
}

/// The position of the menu's selected item.
fn selected_index(menu: &hex_toolkit::menu::Menu) -> Option<usize> {
    let selected = menu.shell().get_selected_item()?;
    let items = menu.shell().items();
    items.iter().position(|item| item.id() == selected.id())
}

fn text_combo(labels: &[(&str, &str)]) -> ComboBoxText {
    let combo = ComboBoxText::new().unwrap();
    for (id, text) in labels {
        combo.append(Some(id), text).unwrap();
    }
    combo
}

#[test]
fn set_active_emits_changed_then_notifies_active_and_active_id() {
    let combo = text_combo(&[("a", "Alpha"), ("b", "Beta"), ("c", "Gamma")]);
    let log = NameLog::default();
    record_combo(&combo.combo_box(), &log);
    combo.set_active(Some(1)).unwrap();
    assert_eq!(
        take(&log),
        [
            "changed:Some(1)",
            "changed-after",
            "notify::active",
            "notify::active-id"
        ]
    );
    combo.set_active(Some(1)).unwrap();
    assert!(log.names().is_empty(), "an unchanged row emits nothing");
    assert_eq!(combo.get_active_text().unwrap().as_deref(), Some("Beta"));
    assert_eq!(combo.get_active_id().as_deref(), Some("b"));
    combo.set_active(None).unwrap();
    assert_eq!(
        take(&log),
        [
            "changed:None",
            "changed-after",
            "notify::active",
            "notify::active-id"
        ]
    );
    assert!(combo.get_active_text().unwrap().is_none());
}

#[test]
fn set_active_id_finds_rows_refuses_unknown_ids_and_none_unsets() {
    let combo = text_combo(&[("a", "Alpha"), ("b", "Beta")]);
    let log = NameLog::default();
    record_combo(&combo.combo_box(), &log);
    assert!(combo.set_active_id(Some("b")).unwrap());
    assert_eq!(combo.active(), Some(1));
    log.clear();
    assert!(!combo.set_active_id(Some("zzz")).unwrap());
    assert_eq!(combo.active(), Some(1), "an unknown id changes nothing");
    // GTK still notifies active-id after the search (V/probes/gtk-k06/active_id.c).
    assert_eq!(log.names(), ["notify::active-id"]);
    // gtk_combo_box_set_active_id (NULL) unsets the active row and reports TRUE.
    assert!(combo.set_active_id(None).unwrap());
    assert_eq!(combo.active(), None);
    assert_eq!(log.count("changed:None"), 1);
}

#[test]
fn rows_inserted_before_the_active_row_shift_it_and_removing_it_emits_changed() {
    let combo = text_combo(&[("a", "Alpha"), ("b", "Beta")]);
    combo.set_active(Some(1)).unwrap();
    let log = NameLog::default();
    record_combo(&combo.combo_box(), &log);
    combo.prepend(Some("z"), "Zeta").unwrap();
    combo.insert(1, Some("y"), "Ypsilon").unwrap();
    assert_eq!(
        combo.active(),
        Some(3),
        "the active row reference follows the row"
    );
    assert_eq!(combo.get_active_text().unwrap().as_deref(), Some("Beta"));
    assert!(
        log.names().iter().all(|name| !name.starts_with("changed")),
        "{:?}",
        log.names()
    );
    log.clear();
    assert!(combo.remove(0).unwrap());
    assert!(log.names().iter().all(|name| !name.starts_with("changed")));
    assert_eq!(combo.active(), Some(2));
    log.clear();
    // gtk_combo_box_model_row_deleted: losing the active row emits changed.
    assert!(combo.remove(2).unwrap());
    assert_eq!(log.count("changed:None"), 1, "{:?}", log.names());
    assert_eq!(combo.active(), None);
    assert!(
        !combo.remove(9).unwrap(),
        "an out-of-range position is refused"
    );
    log.clear();
    combo.remove_all();
    // gtk_combo_box_model_row_deleted emits changed for each deletion that leaves no valid
    // active row, an empty one included (gtk-k06 combo_text.c): two rows, two emissions.
    assert_eq!(
        log.count("changed:None"),
        2,
        "each deletion without an active row reports: {:?}",
        log.names()
    );
}

#[test]
fn entry_edits_unset_the_active_row_and_always_emit_changed() {
    let combo = ComboBoxText::new_with_entry().unwrap();
    combo.append_text("Alpha").unwrap();
    combo.append_text("Beta").unwrap();
    let entry = combo.entry().expect("entry mode has an entry");
    let log = NameLog::default();
    record_combo(&combo.combo_box(), &log);
    combo.set_active(Some(1)).unwrap();
    assert_eq!(entry.get_text().unwrap(), "Beta");
    assert_eq!(log.count("changed:Some(1)"), 1, "{:?}", log.names());
    assert_eq!(
        log.names()
            .iter()
            .filter(|name| name.starts_with("changed:"))
            .count(),
        1,
        "the entry update is blocked from re-emitting: {:?}",
        log.names()
    );
    log.clear();
    entry.set_text("typed").unwrap();
    assert_eq!(combo.active(), None);
    assert_eq!(log.count("changed:None"), 1, "{:?}", log.names());
    log.clear();
    // Already unset: gtk_combo_box_entry_contents_changed emits changed itself.
    entry.set_text("typed more").unwrap();
    assert_eq!(log.count("changed:None"), 1, "{:?}", log.names());
    assert_eq!(
        combo.get_active_text().unwrap().as_deref(),
        Some("typed more"),
        "entry mode reports the entry text"
    );
}

#[test]
fn format_entry_text_handlers_set_the_entry_text() {
    let combo = ComboBoxText::new_with_entry().unwrap();
    combo.append_text("Alpha").unwrap();
    combo.append_text("Beta").unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    combo.combo_box().connect_format_entry_text(move |event| {
        sink.push(&format!("format:{}", event.path));
        Some(format!("<{}>", event.path))
    });
    combo.set_active(Some(1)).unwrap();
    assert_eq!(take(&log), ["format:1"]);
    assert_eq!(combo.entry().unwrap().get_text().unwrap(), "<1>");
}

#[test]
fn move_active_steps_skip_separators_and_a_stop_prevents_the_move() {
    let combo = text_combo(&[("a", "Alpha"), ("-", "-"), ("c", "Gamma")]);
    let inner = combo.combo_box();
    inner
        .set_row_separator_func(Some(Rc::new(|model, iter| {
            model.get_value(iter, 0).ok().is_some_and(
                |value| matches!(value, ColumnValue::String(Some(text)) if text == "-"),
            )
        })))
        .unwrap();
    combo.set_active(Some(0)).unwrap();
    let log = NameLog::default();
    record_combo(&inner, &log);
    let sink = log.clone();
    inner.connect_move_active(move |request| {
        sink.push(&format!("move-active:{:?}", request.scroll));
    });
    inner.move_active(RangeAction::StepDown).unwrap();
    assert_eq!(combo.active(), Some(2), "the separator row is skipped");
    let names = take(&log);
    assert_eq!(names[0], "move-active:Some(StepDown)");
    assert!(names.contains(&"changed:Some(2)".to_owned()), "{names:?}");
    let weak = inner.clone();
    let handler = inner.connect_move_active(move |_| {
        weak.stop_move_active_emission();
    });
    inner.move_active(RangeAction::StepUp).unwrap();
    assert_eq!(
        combo.active(),
        Some(2),
        "a stopped emission skips the class handler"
    );
    inner.disconnect_move_active(handler);
    inner.move_active(RangeAction::Start).unwrap();
    assert_eq!(combo.active(), Some(0));
}

#[test]
fn a_mapped_combo_pops_up_on_click_and_selects_with_keys() {
    on_scenario_stack(|| {
        let combo = text_combo(&[("a", "Alpha"), ("b", "Beta"), ("c", "Gamma")]);
        combo.set_active(Some(0)).unwrap();
        let inner = combo.combo_box();
        // popup is ignored until the combo is mapped (gtk_combo_box_popup).
        let log = NameLog::default();
        let sink = log.clone();
        inner.connect_popup(move |_| sink.push("popup"));
        let sink = log.clone();
        inner.connect_popdown(move |_| {
            sink.push("popdown");
            false
        });
        inner.popup().unwrap();
        assert!(log.names().is_empty());
        let scene = Scene::open(&OwnedWidget::new(combo.clone()));
        bind_text_services(&inner.popup_menu().unwrap().toplevel().unwrap().widget());
        scene.focus_native();
        let sink = log.clone();
        inner.connect_property_changed(move |notification| {
            if notification.property == ComboProperty::PopupShown {
                sink.push(&format!("notify::popup-shown:{:?}", notification.value));
            }
        });
        record_combo(&inner, &log);
        // Keep the pointer away from where the menu opens over the combo.
        crate::deep_d01_harness::xdotool(&["mousemove", "1270", "1010"]);
        scene.click_at(
            scene.center_of(&combo.widget()),
            crate::deep_d01_harness::PRIMARY_BUTTON,
        );
        crate::deep_d01_harness::xdotool(&["mousemove", "1270", "1010"]);
        assert!(
            scene.settle_until(|| inner.get_popup_shown()),
            "a click on the button pops the menu up: {:?}",
            inner.take_source_error()
        );
        let menu = inner.popup_menu().unwrap();
        assert!(
            scene.settle_until(
                || menu.widget().get_mapped() && menu.widget().has_grab().unwrap_or(false)
            ),
            "the popup finishes with the menu grab"
        );
        assert_eq!(
            selected_index(&menu),
            Some(0),
            "the active row's item starts selected"
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(take(&log), ["popup", "notify::popup-shown:Bool(true)"]);
        scene.key("Down");
        assert!(scene.settle_until(|| selected_index(&menu) == Some(1)));
        scene.key("Return");
        scene.settle_for(QUIET_PERIOD);
        assert!(scene.settle_until(|| !inner.get_popup_shown()));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            combo.active(),
            Some(1),
            "Down then Return picks the next row"
        );
        let names = take(&log);
        assert!(names.contains(&"changed:Some(1)".to_owned()), "{names:?}");
        assert!(
            names.contains(&"notify::popup-shown:Bool(false)".to_owned()),
            "{names:?}"
        );
        // emit_popdown on a hidden popup runs handlers but reports nothing closed.
        assert!(!inner.emit_popdown().unwrap());
        assert_eq!(take(&log), ["popdown"]);
    });
}
