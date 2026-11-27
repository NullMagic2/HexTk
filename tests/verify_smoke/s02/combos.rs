//! Module: hex_toolkit.tests.verify_smoke.s02.combos
//! Purpose: Smoke ComboBox and ComboBoxText.
//! Created: 2026-11-16
//! Architecture: Combos read a three-column list store (text, id, span) built here; widget
//! notify names come from the widget notify signal and popup properties from the combo's own
//! property signal. Both classes run the shared offscreen host lifecycle.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::cell_area::CellAreaBox;
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::combo_box::{
    ComboBox, ComboBoxText, ComboButtonSensitivity, ComboProperty, ComboPropertyValue,
    ComboRowSeparator,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TEXT_COLUMN: usize = 0;
const ID_COLUMN: usize = 1;
const SPAN_COLUMN: usize = 2;
const MISSING_COLUMN: usize = 9;
const ROWS: [(&str, &str); 3] = [("Apple", "apple"), ("Pear", "pear"), ("Plum", "plum")];
const WRAP_WIDTH: usize = 2;

fn store() -> ColumnModel {
    let store =
        ColumnListStore::new(&[ColumnType::String, ColumnType::String, ColumnType::I32]).unwrap();
    for (text, id) in ROWS {
        let iter = store.append().unwrap();
        store
            .set_value(
                &iter,
                TEXT_COLUMN,
                ColumnValue::String(Some(text.to_owned())),
            )
            .unwrap();
        store
            .set_value(&iter, ID_COLUMN, ColumnValue::String(Some(id.to_owned())))
            .unwrap();
        store
            .set_value(&iter, SPAN_COLUMN, ColumnValue::I32(1))
            .unwrap();
    }
    store.model().clone()
}

fn property_log(combo: &ComboBox) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    combo.connect_property_changed(move |change| {
        sink.push(match change.property {
            ComboProperty::PopupFixedWidth => "popup-fixed-width",
            ComboProperty::WrapWidth => "wrap-width",
            ComboProperty::RowSpanColumn => "row-span-column",
            ComboProperty::ColumnSpanColumn => "column-span-column",
            ComboProperty::AddTearoffs => "add-tearoffs",
            ComboProperty::TearoffTitle => "tearoff-title",
            _ => "other",
        })
    });
    log
}

#[test]
fn combo_box_constructors_and_defaults() {
    on_scenario_stack(|| {
        let combo = ComboBox::new().unwrap();
        assert!(!combo.get_has_entry());
        assert!(combo.entry().is_none());
        assert!(combo.get_model().is_none());
        assert_eq!(combo.get_active().unwrap(), None);
        assert!(combo.get_active_iter().is_none());
        assert_eq!(combo.get_active_id().unwrap(), None);
        assert_eq!(combo.get_id_column(), None);
        assert_eq!(combo.get_entry_text_column(), None);
        assert_eq!(combo.get_button_sensitivity(), ComboButtonSensitivity::Auto);
        assert!(combo.get_focus_on_click());
        assert!(combo.get_has_frame());
        assert!(combo.get_popup_fixed_width());
        assert!(!combo.get_popup_shown());
        assert_eq!(combo.get_wrap_width(), 0);
        assert_eq!(combo.get_row_span_column(), None);
        assert_eq!(combo.get_column_span_column(), None);
        assert!(!combo.get_add_tearoffs());
        assert_eq!(combo.get_title(), None);
        assert!(combo.get_row_separator_func().is_none());
        assert!(matches!(
            combo.property(ComboProperty::CellArea),
            ComboPropertyValue::CellArea(Some(_))
        ));
        assert!(
            combo
                .set_property(ComboProperty::PopupShown, ComboPropertyValue::Bool(true))
                .is_err(),
            "popup-shown is read-only"
        );
        assert!(
            combo
                .set_property(ComboProperty::CellArea, ComboPropertyValue::CellArea(None))
                .is_err(),
            "cell-area is construct-only"
        );

        let entry = ComboBox::new_with_entry().unwrap();
        assert!(entry.get_has_entry() && entry.entry().is_some());
        let with_model = ComboBox::new_with_model(store()).unwrap();
        assert!(with_model.get_model().is_some());
        assert_eq!(with_model.get_active().unwrap(), None);
        let model_entry = ComboBox::new_with_model_and_entry(store()).unwrap();
        assert!(model_entry.get_has_entry() && model_entry.get_model().is_some());
        let area = CellAreaBox::new().unwrap().area();
        let with_area = ComboBox::new_with_area(area.clone()).unwrap();
        assert!(with_area.cell_area().is_some_and(|current| current == area));
        let area_entry =
            ComboBox::new_with_area_and_entry(CellAreaBox::new().unwrap().area()).unwrap();
        assert!(area_entry.get_has_entry());

        let cell = CellRendererText::new().renderer();
        with_model.cell_layout().pack_start(&cell, true).unwrap();
        with_model
            .cell_layout()
            .add_attribute(&cell, "text", TEXT_COLUMN)
            .unwrap();
        with_model.set_active(Some(1)).unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(with_model.clone()));
        assert!(
            with_model.get_model().is_none(),
            "destroy unsets the model, as GTK's dispose does"
        );
        assert_eq!(with_model.get_active().unwrap(), None);
        assert!(with_model.set_model(None).is_err());
    });
}

#[test]
fn combo_box_active_model_and_ids_notify() {
    on_scenario_stack(|| {
        let combo = ComboBox::new().unwrap();
        let log = NameLog::watch_widget(&combo.widget());
        let changed = Rc::new(Cell::new(0));
        let counter = changed.clone();
        combo.connect_changed(move |_| counter.set(counter.get() + 1));

        combo.set_active(Some(1)).unwrap();
        assert_eq!(
            combo.get_active().unwrap(),
            None,
            "kept until a model is set"
        );
        let model = store();
        combo.set_model(Some(model.clone())).unwrap();
        combo.set_model(Some(model.clone())).unwrap();
        assert!(
            combo
                .get_model()
                .is_some_and(|current| current.same_model(&model))
        );
        assert_eq!(log.count("model"), 1);
        assert_eq!(
            combo.get_active().unwrap(),
            Some(1),
            "the pending index applies"
        );
        assert_eq!(changed.get(), 1);
        assert_eq!(log.count("active"), 1);

        combo.set_id_column(Some(ID_COLUMN)).unwrap();
        combo.set_id_column(Some(ID_COLUMN)).unwrap();
        assert_eq!(combo.get_id_column(), Some(ID_COLUMN));
        assert_eq!(log.count("id-column"), 1);
        assert_eq!(combo.get_active_id().unwrap().as_deref(), Some("pear"));
        assert!(combo.set_active_id(Some("plum")).unwrap());
        assert_eq!(combo.get_active().unwrap(), Some(2));
        assert_eq!(log.count("active"), 2);
        assert!(log.count("active-id") >= 2);
        assert!(!combo.set_active_id(Some("missing")).unwrap());
        assert_eq!(combo.get_active().unwrap(), Some(2));
        assert!(
            combo.set_id_column(Some(SPAN_COLUMN)).is_err(),
            "not a string"
        );
        assert!(combo.set_id_column(Some(MISSING_COLUMN)).is_err());

        let mut iter = hex_toolkit::column_store::ColumnIter::invalid();
        assert!(model.iter_nth_child(&mut iter, None, 0).unwrap());
        combo.set_active_iter(Some(iter)).unwrap();
        assert_eq!(combo.get_active_iter(), Some(iter));
        combo.set_active(None).unwrap();
        assert_eq!(combo.get_active().unwrap(), None);
        assert_eq!(log.count("active"), 4);
        assert!(
            combo
                .set_active_iter(Some(hex_toolkit::column_store::ColumnIter::invalid()))
                .is_err()
        );

        combo.set_entry_text_column(Some(TEXT_COLUMN)).unwrap();
        assert_eq!(combo.get_entry_text_column(), Some(TEXT_COLUMN));
        assert_eq!(log.count("entry-text-column"), 1);
        assert!(combo.set_entry_text_column(Some(SPAN_COLUMN)).is_err());
    });
}

#[test]
fn combo_box_appearance_round_trips() {
    on_scenario_stack(|| {
        let combo = ComboBox::new_with_model(store()).unwrap();
        let log = NameLog::watch_widget(&combo.widget());
        let properties = property_log(&combo);
        for _ in 0..2 {
            combo
                .set_button_sensitivity(ComboButtonSensitivity::Off)
                .unwrap();
            combo.set_has_frame(false).unwrap();
            combo.set_popup_fixed_width(false).unwrap();
            combo.set_wrap_width(WRAP_WIDTH).unwrap();
            combo.set_row_span_column(Some(SPAN_COLUMN)).unwrap();
            combo.set_column_span_column(Some(SPAN_COLUMN)).unwrap();
            combo.set_add_tearoffs(true).unwrap();
            combo.set_title(Some("Fruit")).unwrap();
        }
        combo.set_focus_on_click(false).unwrap();
        assert_eq!(combo.get_button_sensitivity(), ComboButtonSensitivity::Off);
        assert!(!combo.get_has_frame());
        assert!(!combo.get_popup_fixed_width());
        assert_eq!(combo.get_wrap_width(), WRAP_WIDTH);
        assert_eq!(combo.get_row_span_column(), Some(SPAN_COLUMN));
        assert_eq!(combo.get_column_span_column(), Some(SPAN_COLUMN));
        assert!(combo.get_add_tearoffs());
        assert_eq!(combo.get_title().as_deref(), Some("Fruit"));
        assert!(!combo.get_focus_on_click());
        assert_eq!(log.count("button-sensitivity"), 1);
        assert_eq!(log.count("has-frame"), 1);
        for name in [
            "popup-fixed-width",
            "wrap-width",
            "row-span-column",
            "column-span-column",
            "add-tearoffs",
            "tearoff-title",
        ] {
            assert_eq!(properties.count(name), 1, "{name}");
        }
        assert_eq!(
            combo.property(ComboProperty::TearoffTitle),
            ComboPropertyValue::Text(Some("Fruit".to_owned()))
        );
        assert!(
            combo.set_row_span_column(Some(TEXT_COLUMN)).is_err(),
            "not an integer"
        );
        assert!(combo.set_title(Some("bad\0title")).is_err());
        let unmodelled = ComboBox::new().unwrap();
        assert!(unmodelled.set_row_span_column(Some(SPAN_COLUMN)).is_err());

        let separator: ComboRowSeparator = Rc::new(|_, _| false);
        combo.set_row_separator_func(Some(separator)).unwrap();
        assert!(combo.get_row_separator_func().is_some());
        combo.set_row_separator_func(None).unwrap();
        assert!(combo.get_row_separator_func().is_none());
    });
}

#[test]
fn combo_box_popup_and_entry_text() {
    on_scenario_stack(|| {
        let combo = ComboBox::new_with_model_and_entry(store()).unwrap();
        combo.set_entry_text_column(Some(TEXT_COLUMN)).unwrap();
        assert_eq!(
            combo.format_entry_text("1").unwrap().as_deref(),
            Some("Pear"),
            "the default formatter reads the entry text column"
        );
        combo.set_active(Some(2)).unwrap();
        assert_eq!(combo.entry().unwrap().get_text().unwrap(), "Plum");

        combo.popdown().unwrap();
        assert!(!combo.get_popup_shown());
        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(combo.clone());
        host.map(&owned);
        combo.popdown().unwrap();
        assert!(!combo.get_popup_shown());
        host.unmap_and_destroy(&owned);
        assert!(!combo.get_popup_shown());
    });
}

#[test]
fn combo_box_text_items_and_lifecycle() {
    on_scenario_stack(|| {
        let combo = ComboBoxText::new().unwrap();
        assert!(combo.entry().is_none());
        assert_eq!(combo.combo_box().get_entry_text_column(), Some(TEXT_COLUMN));
        assert_eq!(combo.combo_box().get_id_column(), Some(ID_COLUMN));
        assert_eq!(combo.get_active_text().unwrap(), None);

        combo.append(Some("b"), "Banana").unwrap();
        combo.append_text("Cherry").unwrap();
        combo.prepend(Some("a"), "Apple").unwrap();
        combo.prepend_text("Apricot").unwrap();
        combo.insert(1, Some("x"), "Blackberry").unwrap();
        combo.insert_text(-1, "Date").unwrap();
        let model = combo.combo_box().get_model().unwrap();
        assert_eq!(model.len(), 6);

        combo.set_active(Some(1)).unwrap();
        assert_eq!(
            combo.get_active_text().unwrap().as_deref(),
            Some("Blackberry")
        );
        assert_eq!(combo.get_active_id().as_deref(), Some("x"));
        assert!(combo.set_active_id(Some("b")).unwrap());
        assert_eq!(combo.get_active_text().unwrap().as_deref(), Some("Banana"));

        assert!(combo.remove(0).unwrap());
        assert_eq!(model.len(), 5);
        assert!(
            !combo.remove(MISSING_COLUMN as i32).unwrap(),
            "out of range"
        );
        combo.remove_all();
        assert_eq!(model.len(), 0);
        assert_eq!(combo.get_active_text().unwrap(), None);

        let entry = ComboBoxText::new_with_entry().unwrap();
        assert!(entry.entry().is_some());
        entry.append_text("Typed").unwrap();
        entry.set_active(Some(0)).unwrap();
        assert_eq!(entry.get_active_text().unwrap().as_deref(), Some("Typed"));
        entry.entry().unwrap().set_text("Free text").unwrap();
        assert_eq!(
            entry.get_active_text().unwrap().as_deref(),
            Some("Free text"),
            "an entry combo reads the entry text"
        );

        combo.append_text("Elderberry").unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(combo.clone()));
        assert_eq!(model.len(), 1, "getters stay safe after destroy");
    });
}

#[test]
fn combo_box_without_cells_maps_offscreen() {
    on_scenario_stack(|| {
        let combo = ComboBox::new().unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(combo.clone()));
        assert!(combo.take_source_error().is_none());
    });
}
