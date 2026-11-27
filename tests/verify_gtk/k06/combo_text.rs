//! Module: hex_toolkit.tests.verify_gtk.k06.combo_text
//! Purpose: Sweep the GtkComboBoxText methods with and without an entry through every phase of
//! the combo: inserts at both ends, in the middle and past the end, active text and id,
//! removals of the active row, a row before it, negative and missing positions, remove_all,
//! and inserts into a foreign list store model, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/combo_text.out (V/probes/gtk-k06/combo_text.c): each step prints the
//! texts:ids of the model, the active index, the active text and the changed emissions since
//! the previous step. A destroyed combo refuses set_model (terminal destroy), so its foreign
//! store rows are named.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::combo_box::ComboBoxText;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/combo_text.out");
const KEY_FIELDS: usize = 3;
const NO_MODEL: &str = "nomodel";
/// Rows after a destroyed combo's set_model: GTK puts the foreign store in the disposed combo;
/// HexTk refuses the write and the combo keeps no model.
const DESTROYED_SET_MODEL_ROWS: [&str; 2] =
    ["append into foreign store", "remove from foreign store"];

fn cell(model: &ColumnModel, iter: &ColumnIter, column: usize) -> String {
    match model.get_value(iter, column) {
        Ok(ColumnValue::String(Some(text))) => text,
        _ => "-".to_owned(),
    }
}

fn rows(text: &ComboBoxText) -> String {
    let Some(model) = text.combo_box().get_model() else {
        return NO_MODEL.to_owned();
    };
    let (mut texts, mut ids) = (Vec::new(), Vec::new());
    let mut iter = ColumnIter::default();
    let mut more = model.get_iter_first(&mut iter).unwrap();
    while more {
        texts.push(cell(&model, &iter, 0));
        ids.push(cell(&model, &iter, 1));
        more = model.iter_next(&mut iter).unwrap();
    }
    format!("{}:{}", texts.join(" "), ids.join(" "))
}

struct Run<'a> {
    text: &'a ComboBoxText,
    changed: Rc<Cell<usize>>,
    got: Vec<(String, String)>,
}

impl Run<'_> {
    fn row(&mut self, step: &str) {
        let active = self.text.active().map_or(-1, |index| index as i64);
        let shown = match self.text.get_active_text() {
            Ok(Some(text)) => text,
            Ok(None) => "null".to_owned(),
            Err(_) => "null".to_owned(),
        };
        let value = format!(
            "{}|{active}|{shown}|{}",
            rows(self.text),
            self.changed.replace(0)
        );
        self.got.push((step.to_owned(), value));
    }
}

fn steps(run: &mut Run, phase: Phase, entry: bool) {
    let text = run.text;
    run.row("initial");
    let _ = text.append_text("a");
    run.row("append_text");
    let _ = text.append(Some("id-b"), "b");
    run.row("append");
    let _ = text.prepend_text("z");
    run.row("prepend_text");
    let _ = text.prepend(Some("id-x"), "x");
    run.row("prepend");
    let _ = text.insert(1, Some("id-y"), "y");
    run.row("insert");
    let _ = text.insert_text(-1, "end");
    run.row("insert_text end");
    let _ = text.insert(99, None, "far");
    run.row("insert past end");
    let _ = text.set_active(Some(3));
    run.row("set_active");
    let id = text.get_active_id().unwrap_or_else(|| "null".to_owned());
    run.got.push(("active id".to_owned(), id));
    let found = text.set_active_id(Some("id-b")).unwrap_or(false);
    run.row(if found {
        "set_active_id found"
    } else {
        "set_active_id missing"
    });
    let found = text.set_active_id(Some("nope")).unwrap_or(false);
    run.row(if found {
        "set_active_id nope found"
    } else {
        "set_active_id nope missing"
    });
    let _ = text.remove(0);
    run.row("remove before active");
    let _ = text.remove(-1);
    run.row("remove negative");
    let _ = text.remove(99);
    run.row("remove missing");
    let active = text.active().map_or(0, |index| index as i32);
    let _ = text.remove(active);
    run.row("remove active");
    if entry && phase != Phase::Destroyed {
        let _ = text.set_active(Some(0));
        run.changed.set(0);
        text.entry().unwrap().set_text("typed").unwrap();
        run.row("entry typed");
    }
    text.remove_all();
    run.row("remove_all");
    let other = ColumnListStore::new(&[ColumnType::String, ColumnType::String]).unwrap();
    let _ = text.combo_box().set_model(Some(other.model().clone()));
    let _ = text.append_text("o");
    run.row("append into foreign store");
    let _ = text.remove(0);
    run.row("remove from foreign store");
}

fn sweep(title: &'static str, entry: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let kind = if entry { "entry" } else { "plain" };
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            let text = if entry {
                ComboBoxText::new_with_entry().unwrap()
            } else {
                ComboBoxText::new().unwrap()
            };
            let _placed = scene.place(&OwnedWidget::new(text.clone()), phase);
            scene.settle_for(std::time::Duration::from_millis(20));
            let changed = Rc::new(Cell::new(0));
            let sink = changed.clone();
            text.connect_changed(move |_| sink.set(sink.get() + 1));
            let mut run = Run {
                text: &text,
                changed,
                got: Vec::new(),
            };
            steps(&mut run, phase, entry);
            for (step, got) in run.got {
                let key = format!("{}|{kind}|{step}", phase.label());
                let mut want = table.want(&key).to_owned();
                if phase == Phase::Destroyed && DESTROYED_SET_MODEL_ROWS.contains(&step.as_str()) {
                    want = format!("{NO_MODEL}|-1|null|0");
                }
                sweep.check(&step, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn combo_box_text_inserts_removes_and_reads_like_gtk_in_every_phase() {
    sweep("combo box text", false);
}

#[test]
fn combo_box_text_with_entry_inserts_removes_and_reads_like_gtk_in_every_phase() {
    sweep("combo box text with entry", true);
}
