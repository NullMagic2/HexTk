//! Module: hex_toolkit.tests.verify_gtk.k06.row_refs
//! Purpose: Prove the row references behind a cell view's displayed row and a combo box's
//! active row follow model changes like GTK 3.24 (inserts before and after, a change, a
//! reorder, deleting another row, deleting the row itself, clear), and that a combo with a
//! row separator function skips separators on move-active, plain and wrapped.
//! Created: 2026-11-23
//! Architecture: probes/row_refs.out (V/probes/gtk-k06/row_refs.c); each step runs on the same
//! model in sequence and prints the referenced row and the changed emissions it caused.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::cell_area::CellView;
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::combo_box::ComboBox;
use hex_toolkit::range::RangeAction;
use hex_toolkit::tree_path::TreePath;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/row_refs.out");
const KEY_FIELDS: usize = 2;
const STEPS: [&str; 7] = [
    "insert before",
    "insert after",
    "change row",
    "reorder",
    "delete other",
    "delete self",
    "clear",
];
const REVERSED: [usize; 5] = [4, 3, 2, 1, 0];

fn text(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.to_owned()))
}

fn store(names: &[&str]) -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in names {
        store.insert_with_values(-1, &[(0, text(name))]).unwrap();
    }
    store
}

fn nth(store: &ColumnListStore, index: usize) -> ColumnIter {
    let mut iter = ColumnIter::default();
    assert!(store.iter_nth_child(&mut iter, None, index).unwrap());
    iter
}

fn apply(store: &ColumnListStore, step: &str) {
    match step {
        "insert before" => drop(store.insert_with_values(0, &[(0, text("n"))]).unwrap()),
        "insert after" => drop(store.insert_with_values(-1, &[(0, text("z"))]).unwrap()),
        "change row" => store.set_value(&nth(store, 2), 0, text("B")).unwrap(),
        "reorder" => store.reorder(&REVERSED).unwrap(),
        "delete other" => drop(store.remove(&mut nth(store, 0)).unwrap()),
        "delete self" => drop(store.remove(&mut nth(store, 1)).unwrap()),
        _ => store.clear().unwrap(),
    }
}

fn text_combo(model: &ColumnModel) -> ComboBox {
    let combo = ComboBox::new_with_model(model.clone()).unwrap();
    let cell = CellRendererText::new().renderer();
    combo.cell_layout().pack_start(&cell, true).unwrap();
    combo.cell_layout().add_attribute(&cell, "text", 0).unwrap();
    combo
}

fn combo_row(combo: &ComboBox) -> String {
    let index = combo.get_active().ok().flatten().map_or(-1, |i| i as i64);
    let shown = combo
        .get_active_iter()
        .and_then(|iter| combo.get_model()?.get_value(&iter, 0).ok())
        .and_then(|value| match value {
            ColumnValue::String(text) => text,
            _ => None,
        })
        .unwrap_or_else(|| "-".to_owned());
    format!("{index}:{shown}")
}

type Log = Rc<RefCell<Vec<String>>>;

fn watch(combo: &ComboBox) -> Log {
    let log: Log = Rc::default();
    let sink = log.clone();
    combo.connect_changed(move |combo| {
        let index = combo.get_active().ok().flatten().map_or(-1, |i| i as i64);
        sink.borrow_mut().push(format!("changed:{index}"));
    });
    log
}

fn take(log: &Log) -> String {
    format!("[{}]", std::mem::take(&mut *log.borrow_mut()).join(","))
}

#[test]
fn cell_view_displayed_row_follows_model_changes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("cell view row reference");
        let store = store(&["a", "b", "c"]);
        let view = CellView::new().unwrap();
        view.set_model(Some(store.model())).unwrap();
        view.set_displayed_row(Some(&TreePath::from_string("1").unwrap()))
            .unwrap();
        for step in STEPS {
            apply(&store, step);
            let row = view
                .get_displayed_row()
                .ok()
                .flatten()
                .and_then(|path| path.to_path_string())
                .unwrap_or_else(|| "null".to_owned());
            sweep.check(
                step,
                "view",
                format!("{row}|[]"),
                table.want(&format!("view|{step}")).to_owned(),
            );
        }
        sweep.finish();
    });
}

#[test]
fn combo_box_active_row_follows_model_changes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("combo active row reference");
        let store = store(&["a", "b", "c"]);
        let combo = text_combo(store.model());
        combo.set_active(Some(1)).unwrap();
        let log = watch(&combo);
        for step in STEPS {
            apply(&store, step);
            let got = format!("{}|{}", combo_row(&combo), take(&log));
            sweep.check(
                step,
                "combo",
                got,
                table.want(&format!("combo|{step}")).to_owned(),
            );
        }
        sweep.finish();
    });
}

#[test]
fn combo_box_move_active_skips_separator_rows_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("combo separators");
        let store = store(&["a", "s", "b", "s", "c"]);
        let combo = text_combo(store.model());
        combo
            .set_row_separator_func(Some(Rc::new(|model: &ColumnModel, iter: &ColumnIter| {
                matches!(model.get_value(iter, 0), Ok(ColumnValue::String(Some(t))) if t == "s")
            })))
            .unwrap();
        let log = watch(&combo);
        let mut check = |step: &str, combo: &ComboBox| {
            let got = format!("{}|{}", combo_row(combo), take(&log));
            sweep.check(
                step,
                "separators",
                got,
                table.want(&format!("separators|{step}")).to_owned(),
            );
        };
        let _ = combo.set_active(Some(1));
        check("set_active separator", &combo);
        combo.set_active(Some(0)).unwrap();
        take(&log);
        for (step, scroll) in [
            ("step down", RangeAction::StepDown),
            ("step down 2", RangeAction::StepDown),
            ("step down 3", RangeAction::StepDown),
            ("step up", RangeAction::StepUp),
            ("end", RangeAction::End),
            ("start", RangeAction::Start),
            ("page down", RangeAction::PageDown),
        ] {
            let _ = combo.move_active(scroll);
            check(step, &combo);
        }
        combo.set_wrap_width(2).unwrap();
        combo.set_active(Some(0)).unwrap();
        take(&log);
        for index in 1..=3 {
            let _ = combo.move_active(RangeAction::StepDown);
            check(&format!("wrapped step down {index}"), &combo);
        }
        sweep.finish();
    });
}
