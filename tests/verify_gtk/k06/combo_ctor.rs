//! Module: hex_toolkit.tests.verify_gtk.k06.combo_ctor
//! Purpose: Check what each GtkComboBox and GtkComboBoxText constructor builds against GTK
//! 3.24: entry, model, cell area (given or own), layout cells, child kind, entry text and id
//! columns, active row, popup fixed width, button sensitivity and focus on click.
//! Created: 2026-11-23
//! Architecture: probes/combo_ctor.out (V/probes/gtk-k06/combo_ctor.c), one row per
//! constructor and member; the given model is a (text, id) list with one row.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::cell_area::{CellArea, CellAreaBox};
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::combo_box::{ComboBox, ComboBoxText, ComboButtonSensitivity};

const TABLE: &str = include_str!("probes/combo_ctor.out");
const KEY_FIELDS: usize = 2;

fn report(
    name: &str,
    combo: &ComboBox,
    given_model: &ColumnModel,
    given_area: Option<&CellArea>,
) -> Vec<(String, String)> {
    let model = match combo.get_model() {
        None => "null",
        Some(model) if model.same_model(given_model) => "given",
        Some(_) => "own",
    };
    let area = match (combo.cell_area(), given_area) {
        (None, _) => "null",
        (Some(area), Some(given)) if area == *given => "given",
        (Some(_), _) => "own",
    };
    let child = if combo.entry().is_some() {
        "entry"
    } else {
        "cellview"
    };
    let column = |value: Option<usize>| value.map_or(-1, |c| c as i64).to_string();
    let sensitivity = match combo.get_button_sensitivity() {
        ComboButtonSensitivity::Auto => 0,
        ComboButtonSensitivity::On => 1,
        ComboButtonSensitivity::Off => 2,
    };
    let active = combo.get_active().ok().flatten().map_or(-1, |i| i as i64);
    [
        ("has-entry", u8::from(combo.get_has_entry()).to_string()),
        ("model", model.to_owned()),
        ("cell-area", area.to_owned()),
        ("cells", combo.cell_layout().get_cells().len().to_string()),
        ("child", child.to_owned()),
        ("entry-text-column", column(combo.get_entry_text_column())),
        ("id-column", column(combo.get_id_column())),
        ("active", active.to_string()),
        (
            "popup-fixed-width",
            u8::from(combo.get_popup_fixed_width()).to_string(),
        ),
        ("button-sensitivity", sensitivity.to_string()),
        (
            "focus-on-click",
            u8::from(combo.get_focus_on_click()).to_string(),
        ),
    ]
    .into_iter()
    .map(|(member, value)| (format!("{name}|{member}"), value))
    .collect()
}

#[test]
fn combo_box_constructors_build_what_gtk_builds() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String]).unwrap();
        let text = |value: &str| ColumnValue::String(Some(value.to_owned()));
        store
            .insert_with_values(-1, &[(0, text("a")), (1, text("id-a"))])
            .unwrap();
        let model = store.model().clone();
        let first = CellAreaBox::new().unwrap().area();
        let second = CellAreaBox::new().unwrap().area();
        let mut rows = Vec::new();
        rows.extend(report("new", &ComboBox::new().unwrap(), &model, None));
        rows.extend(report(
            "new_with_entry",
            &ComboBox::new_with_entry().unwrap(),
            &model,
            None,
        ));
        let combo = ComboBox::new_with_model(model.clone()).unwrap();
        rows.extend(report("new_with_model", &combo, &model, None));
        let combo = ComboBox::new_with_model_and_entry(model.clone()).unwrap();
        rows.extend(report("new_with_model_and_entry", &combo, &model, None));
        let combo = ComboBox::new_with_area(first.clone()).unwrap();
        rows.extend(report("new_with_area", &combo, &model, Some(&first)));
        let combo = ComboBox::new_with_area_and_entry(second.clone()).unwrap();
        rows.extend(report(
            "new_with_area_and_entry",
            &combo,
            &model,
            Some(&second),
        ));
        let text_combo = ComboBoxText::new().unwrap();
        rows.extend(report("text new", &text_combo.combo_box(), &model, None));
        let text_combo = ComboBoxText::new_with_entry().unwrap();
        rows.extend(report(
            "text new_with_entry",
            &text_combo.combo_box(),
            &model,
            None,
        ));
        let mut sweep = Sweep::new("combo constructors");
        for (key, got) in rows {
            sweep.check(&key, "new", got.as_str(), table.want(&key));
        }
        sweep.finish();
    });
}
