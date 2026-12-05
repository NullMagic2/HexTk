//! Module: hex_toolkit.tests.verify_gtk.s04.combo
//! Purpose: Check GtkComboBox against GTK 3.24: column getters after edge writes, the changed
//! and format_entry_text class methods with edge rows, active iters, the entry constructor, the
//! row separator func and move-active in every phase, reentrant format-entry-text handlers and
//! reentrant popdown handlers.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/combo4.out (V/probes/gtk3-s04/combo4.c):
//! group|state|step|value. The model has text, id and two integer columns over rows a, b and a
//! row without text. Column writes GTK refuses for their range are made with the same numbers;
//! negative columns other than -1 cannot be expressed (Option<usize>) and are left out.

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::combo_box::{ComboBox, ComboBoxClass, ComboFormatRequest};
use hex_toolkit::range::RangeAction;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/combo4.out");
const POPUP_SETTLE: Duration = Duration::from_millis(150);
/// GTK's class handler pops down the popup of a combo a popdown handler destroyed and answers
/// TRUE; HexTk's destroyed combo answers the fail-closed false (terminal destroy).
const DESTROYED_POPDOWN: &str = "[popdown-destroy] ret:0";
/// GTK stores a row separator func on a destroyed combo; HexTk refuses the write.
const DESTROYED_SEPARATOR: &str = "null";

fn store() -> ColumnListStore {
    let store = ColumnListStore::new(&[
        ColumnType::String,
        ColumnType::String,
        ColumnType::I32,
        ColumnType::I32,
    ])
    .unwrap();
    for (text, id) in [(Some("a"), "ida"), (Some("b"), "idb"), (None, "idc")] {
        let values = [
            (0, ColumnValue::String(text.map(str::to_owned))),
            (1, ColumnValue::String(Some(id.to_owned()))),
            (2, ColumnValue::I32(1)),
            (3, ColumnValue::I32(1)),
        ];
        store.insert_with_values(-1, &values).unwrap();
    }
    store
}

fn text_cell(combo: &ComboBox) {
    let cell = CellRendererText::new().renderer();
    combo.cell_layout().pack_start(&cell, true).unwrap();
    combo.cell_layout().add_attribute(&cell, "text", 0).unwrap();
}

fn column(value: Option<usize>) -> String {
    value.map_or("-1".to_owned(), |value| value.to_string())
}

fn cols(combo: &ComboBox) -> String {
    format!(
        "row-span:{} col-span:{} id:{} text:{}",
        column(combo.get_row_span_column()),
        column(combo.get_column_span_column()),
        column(combo.get_id_column()),
        column(combo.get_entry_text_column())
    )
}

fn active(combo: &ComboBox) -> String {
    combo
        .get_active()
        .ok()
        .flatten()
        .map_or("-1".to_owned(), |index| index.to_string())
}

fn entry_text(combo: &ComboBox) -> String {
    combo.entry().map_or("nochild".to_owned(), |entry| {
        if entry.widget().is_destroyed() {
            return "nochild".to_owned();
        }
        entry.get_text().unwrap_or_default()
    })
}

#[test]
fn combo_column_getters_keep_their_values_through_refused_writes_and_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("combo column getters");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let c = ComboBox::new_with_entry().unwrap();
        let notes = Notes::watch(&c.widget());
        rows.check("cols", "nomodel", "fresh", cols(&c));
        let _ = c.set_row_span_column(Some(2));
        let got = format!("{} {}", cols(&c), notes.take());
        rows.check("cols", "nomodel", "row span 2", got);
        let _ = c.set_column_span_column(Some(2));
        let got = format!("{} {}", cols(&c), notes.take());
        rows.check("cols", "nomodel", "column span 2", got);
        let _ = c.set_id_column(Some(1));
        rows.check(
            "cols",
            "nomodel",
            "id 1",
            format!("{} {}", cols(&c), notes.take()),
        );
        let _ = c.set_entry_text_column(Some(1));
        let got = format!("{} {}", cols(&c), notes.take());
        rows.check("cols", "nomodel", "text 1", got);

        let s = store();
        let c = ComboBox::new_with_model_and_entry(s.model().clone()).unwrap();
        let placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
        let notes = Notes::watch(&c.widget());
        for span in [3, 4, 100, 2] {
            let _ = c.set_row_span_column(Some(span));
            let got = format!("{} {}", cols(&c), notes.take());
            rows.check("cols", "model", &format!("row span {span}"), got);
        }
        for span in [3, 4, 100, 2] {
            let _ = c.set_column_span_column(Some(span));
            let got = format!("{} {}", cols(&c), notes.take());
            rows.check("cols", "model", &format!("column span {span}"), got);
        }
        for id in [1, 4, 100, 0] {
            let _ = c.set_id_column(Some(id));
            let got = format!("{} {}", cols(&c), notes.take());
            rows.check("cols", "model", &format!("id {id}"), got);
        }
        for text in [1, 4, 100, 0] {
            let _ = c.set_entry_text_column(Some(text));
            let got = format!("{} {}", cols(&c), notes.take());
            rows.check("cols", "model", &format!("text {text}"), got);
        }
        let _ = c.set_row_span_column(None);
        let _ = c.set_column_span_column(None);
        let got = format!("{} {}", cols(&c), notes.take());
        rows.check("cols", "model", "spans reset", got);
        c.widget().destroy();
        let want = table
            .want("cols|model|spans reset")
            .split(' ')
            .take(4)
            .collect::<Vec<_>>();
        rows.sweep
            .check("cols|destroyed", "getters kept", cols(&c), want.join(" "));
        drop(placed);
        sweep.finish();
    });
}

#[test]
#[ignore = "deviation: GTK takes any model and keeps stale column numbers (span 3 on a one-column \
            model, span 0 then accepted); HexTk's set_model refuses a model its id/text/span \
            columns do not fit (combo_box.rs set_model), so the swap rows keep the old model"]
fn combo_model_swap_keeps_stale_columns_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("combo model swap");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let s = store();
        let c = ComboBox::new_with_model_and_entry(s.model().clone()).unwrap();
        let placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
        let notes = Notes::watch(&c.widget());
        c.set_row_span_column(Some(3)).unwrap();
        c.set_column_span_column(Some(2)).unwrap();
        c.set_id_column(Some(1)).unwrap();
        c.set_entry_text_column(Some(1)).unwrap();
        notes.take();
        let one = ColumnListStore::new(&[ColumnType::String]).unwrap();
        let _ = c.set_model(Some(one.model().clone()));
        let got = format!("{} {}", cols(&c), notes.take());
        rows.check("cols", "swap", "one-column model", got);
        let _ = c.set_row_span_column(Some(0));
        let got = format!("{} {}", cols(&c), notes.take());
        rows.check("cols", "swap", "row span 0 on one column", got);
        let _ = c.set_model(None);
        let got = format!("{} {}", cols(&c), notes.take());
        rows.check("cols", "swap", "no model", got);
        c.widget().destroy();
        rows.check("cols", "destroyed", "getters", cols(&c));
        drop(placed);
        sweep.finish();
    });
}

/// combo4.c LogCombo: the changed and format_entry_text class methods log.
struct LogCombo(Log);

impl ComboBoxClass for LogCombo {
    fn changed(&self, combo: &ComboBox) {
        self.0.push(format!("class-changed:{}", active(combo)));
    }

    fn format_entry_text(&self, _combo: &ComboBox, request: &ComboFormatRequest) -> Option<String> {
        // As the probe's class: column 0 of the row, whatever the entry text column.
        let text = match request.model.get_value(&request.iter, 0) {
            Ok(ColumnValue::String(Some(text))) => text,
            _ => "null".to_owned(),
        };
        let path = request.path.to_path_string().unwrap_or_default();
        self.0.push(format!("class-format:{path}:{text}"));
        Some(format!("<{text}>"))
    }
}

fn nth(store: &ColumnListStore, index: usize) -> ColumnIter {
    let mut iter = ColumnIter::invalid();
    assert!(
        store
            .model()
            .iter_nth_child(&mut iter, None, index)
            .unwrap()
    );
    iter
}

#[test]
fn combo_changed_class_handler_follows_edge_indexes_removals_and_model_resets_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("combo changed class handler");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let s = store();
        let c = ComboBox::new_with_model(s.model().clone()).unwrap();
        let log = Log::default();
        c.set_class(Some(Rc::new(LogCombo(log.clone()))));
        text_cell(&c);
        let sink = log.clone();
        c.connect_changed(move |c| sink.push(format!("changed:{}", active(c))));
        let _placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
        log.clear();
        let steps = [
            ("active -1 when none", None),
            ("active 5 when none", Some(5)),
            ("active 1", Some(1)),
            ("active 1 again", Some(1)),
            ("active 5 when 1", Some(5)),
            ("active 0", Some(0)),
        ];
        for (step, index) in steps {
            let _ = c.set_active(index);
            let got = format!("{} {}", log.take(), active(&c));
            rows.check("changed", "mapped", step, got);
        }
        for step in ["active iter null", "active iter null again"] {
            let _ = c.set_active_iter(None);
            let got = format!("{} {}", log.take(), active(&c));
            rows.check("changed", "mapped", step, got);
        }
        c.set_active(Some(1)).unwrap();
        log.clear();
        s.remove(&mut nth(&s, 0)).unwrap();
        let got = format!("{} {}", log.take(), active(&c));
        rows.check("changed", "mapped", "remove row before active", got);
        s.remove(&mut nth(&s, 0)).unwrap();
        let got = format!("{} {}", log.take(), active(&c));
        rows.check("changed", "mapped", "remove active row", got);
        c.set_active(Some(0)).unwrap();
        log.clear();
        for step in ["model null", "model null again"] {
            let _ = c.set_model(None);
            let got = format!("{} {}", log.take(), active(&c));
            rows.check("changed", "mapped", step, got);
        }
        sweep.finish();
    });
}

#[test]
fn combo_format_entry_text_class_method_takes_edge_rows_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("combo format_entry_text class method");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in Phase::ALL {
            let state = phase.label();
            let s = store();
            let c = ComboBox::new_with_model_and_entry(s.model().clone()).unwrap();
            let log = Log::default();
            c.set_class(Some(Rc::new(LogCombo(log.clone()))));
            let _placed = scene.place(&OwnedWidget::new(c.clone()), phase);
            log.clear();
            let _ = c.set_active(Some(0));
            let got = format!("{} {} text:{}", log.take(), active(&c), entry_text(&c));
            rows.check("format", state, "no text column", got);
            let _ = c.set_entry_text_column(Some(0));
            for (step, index) in [
                ("row 1", Some(1)),
                ("null text row", Some(2)),
                ("no row", None),
            ] {
                let _ = c.set_active(index);
                let got = format!("{} {} text:{}", log.take(), active(&c), entry_text(&c));
                rows.check("format", state, step, got);
            }
        }
        sweep.finish();
    });
}

#[test]
fn combo_active_iter_move_active_separator_and_entry_constructor_follow_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("combo phases");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in Phase::ALL {
            let state = phase.label();
            let s = store();
            let c = ComboBox::new_with_model(s.model().clone()).unwrap();
            text_cell(&c);
            let log = Log::default();
            let sink = log.clone();
            c.connect_changed(move |c| sink.push(format!("changed:{}", active(c))));
            let placed = scene.place(&OwnedWidget::new(c.clone()), phase);
            log.clear();
            let _ = c.set_active_iter(Some(nth(&s, 2)));
            let has = u8::from(c.get_active_iter().is_some());
            let got = format!("{} get:{has} {}", log.take(), active(&c));
            rows.check("iter", state, "set row 2", got);
            let _ = c.set_active_iter(None);
            let has = u8::from(c.get_active_iter().is_some());
            let got = format!("{} get:{has} {}", log.take(), active(&c));
            rows.check("iter", state, "set null", got);
            let _ = c.set_active(Some(0));
            log.clear();
            for (step, scroll) in [
                ("step down", RangeAction::StepDown),
                ("end", RangeAction::End),
                ("step up", RangeAction::StepUp),
            ] {
                let _ = c.move_active(scroll);
                let got = format!("{} {}", log.take(), active(&c));
                rows.check("move", state, step, got);
            }
            let _ =
                c.set_row_separator_func(Some(Rc::new(|_: &ColumnModel, _: &ColumnIter| false)));
            let got = if c.get_row_separator_func().is_some() {
                "func"
            } else {
                "null"
            };
            if phase == Phase::Destroyed {
                rows.check_named("sep", state, "set", got, DESTROYED_SEPARATOR);
            } else {
                rows.check("sep", state, "set", got);
            }
            let _ = c.set_row_separator_func(None);
            let got = if c.get_row_separator_func().is_some() {
                "func"
            } else {
                "null"
            };
            rows.check("sep", state, "unset", got);
            drop(placed);

            let c = ComboBox::new_with_model_and_entry(store().model().clone()).unwrap();
            let placed = scene.place(&OwnedWidget::new(c.clone()), phase);
            let child = match c.entry() {
                Some(entry) if !entry.widget().is_destroyed() => "entry",
                _ => "null",
            };
            let got = format!(
                "entry:{} child:{child} text-column:{} model:{} active:{}",
                u8::from(c.get_has_entry()),
                column(c.get_entry_text_column()),
                if c.get_model().is_some() {
                    "object"
                } else {
                    "null"
                },
                active(&c)
            );
            rows.check("entryctor", state, "state", got);
            let _ = c.set_entry_text_column(Some(0));
            let _ = c.set_active(Some(1));
            let got = format!("{} text:{}", active(&c), entry_text(&c));
            rows.check("entryctor", state, "text column 0 active 1", got);
            drop(placed);
        }
        sweep.finish();
    });
}

#[test]
fn combo_format_entry_text_handlers_disconnect_move_columns_and_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("combo reentrant format-entry-text");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let entry_combo = || {
            let c = ComboBox::new_with_model_and_entry(store().model().clone()).unwrap();
            c.set_entry_text_column(Some(0)).unwrap();
            c
        };
        let two = |log: &Log| {
            let sink = log.clone();
            move |event: &hex_toolkit::combo_box::ComboFormatEntryText| {
                sink.push(format!("two:{}", event.path));
                Some("two".to_owned())
            }
        };
        let log = Log::default();
        let c = entry_combo();
        let _placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
        let id = Rc::new(std::cell::Cell::new(None));
        let (sink, slot, weak) = (log.clone(), id.clone(), c.clone());
        let handler = c.connect_format_entry_text(move |event| {
            sink.push(format!("self:{}", event.path));
            if let Some(handler) = slot.take() {
                weak.disconnect_format_entry_text(handler);
            }
            None
        });
        id.set(Some(handler));
        c.connect_format_entry_text(two(&log));
        let _ = c.set_active(Some(0));
        let got = format!("{} text:{}", log.take(), entry_text(&c));
        rows.check("fmtre", "mapped", "self disconnect", got);
        let _ = c.set_active(Some(1));
        let got = format!("{} text:{}", log.take(), entry_text(&c));
        rows.check("fmtre", "mapped", "after self disconnect", got);

        let c = entry_combo();
        let _placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
        let (sink, target) = (log.clone(), c.clone());
        c.connect_format_entry_text(move |event| {
            sink.push(format!("unset:{}", event.path));
            let _ = target.set_entry_text_column(Some(1));
            None
        });
        c.connect_format_entry_text(two(&log));
        let _ = c.set_active(Some(0));
        let got = format!(
            "{} text:{} column:{}",
            log.take(),
            entry_text(&c),
            column(c.get_entry_text_column())
        );
        rows.check("fmtre", "mapped", "handler moves text column", got);

        let c = entry_combo();
        let _placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
        let (sink, target) = (log.clone(), c.clone());
        c.connect_format_entry_text(move |event| {
            sink.push(format!("destroy:{}", event.path));
            target.widget().destroy();
            None
        });
        c.connect_format_entry_text(two(&log));
        let _ = c.set_active(Some(0));
        let child = match c.entry() {
            Some(entry) if !entry.widget().is_destroyed() => "entry",
            _ => "null",
        };
        let got = format!("{} active:{} child:{child}", log.take(), active(&c));
        rows.check("fmtre", "mapped", "handler destroys", got);
        sweep.finish();
    });
}

fn mapped_combo(scene: &Scene) -> (ComboBox, crate::sweep::Placed) {
    let c = ComboBox::new_with_model(store().model().clone()).unwrap();
    text_cell(&c);
    let placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
    (c, placed)
}

fn popped(scene: &Scene, c: &ComboBox) {
    let _ = c.popup();
    assert!(
        scene.settle_until(|| c.get_popup_shown()),
        "the popup shows"
    );
    scene.settle_for(POPUP_SETTLE);
}

#[test]
fn combo_popdown_handlers_pop_down_disconnect_pop_up_and_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("combo reentrant popdown");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let shown = |c: &ComboBox| u8::from(c.get_popup_shown());
        let late = |log: &Log| {
            let sink = log.clone();
            move |c: &ComboBox| {
                sink.push(format!("popdown-late:{}", u8::from(c.get_popup_shown())));
                false
            }
        };
        let log = Log::default();
        let (c, placed) = mapped_combo(&scene);
        let sink = log.clone();
        c.connect_popdown(move |c| {
            sink.push("popdown-self");
            let _ = c.popdown();
            false
        });
        c.connect_popdown(late(&log));
        popped(&scene, &c);
        let before = shown(&c);
        let ret = c.emit_popdown().map_or(-1, i32::from);
        scene.settle_for(POPUP_SETTLE);
        let got = format!("{before} {} ret:{ret} shown:{}", log.take(), shown(&c));
        rows.check("popre", "mapped", "handler pops down", got);
        drop(placed);

        let (c, placed) = mapped_combo(&scene);
        let id = Rc::new(std::cell::Cell::new(None));
        let (sink, slot) = (log.clone(), id.clone());
        let handler = c.connect_popdown(move |c| {
            sink.push("popdown-once");
            if let Some(handler) = slot.take() {
                c.disconnect_popup_signal(handler);
            }
            true
        });
        id.set(Some(handler));
        c.connect_popdown(late(&log));
        popped(&scene, &c);
        let ret = c.emit_popdown().map_or(-1, i32::from);
        scene.settle_for(POPUP_SETTLE);
        let got = format!("{} ret:{ret} shown:{}", log.take(), shown(&c));
        rows.check("popre", "mapped", "handler disconnects itself", got);
        let ret = c.emit_popdown().map_or(-1, i32::from);
        let got = format!("{} ret:{ret} shown:{}", log.take(), shown(&c));
        rows.check("popre", "mapped", "after self disconnect", got);
        drop(placed);

        let (c, placed) = mapped_combo(&scene);
        let sink = log.clone();
        c.connect_popdown(move |c| {
            sink.push(format!("popdown-popup:{}", u8::from(c.get_popup_shown())));
            let _ = c.popup();
            false
        });
        c.connect_popdown(late(&log));
        popped(&scene, &c);
        let ret = c.emit_popdown().map_or(-1, i32::from);
        scene.settle_for(POPUP_SETTLE);
        let got = format!("{} ret:{ret} shown:{}", log.take(), shown(&c));
        rows.check("popre", "mapped", "handler pops up again", got);
        let _ = c.popdown();
        scene.settle_for(POPUP_SETTLE);
        drop(placed);

        let (c, placed) = mapped_combo(&scene);
        let sink = log.clone();
        c.connect_popdown(move |c| {
            sink.push("popdown-destroy");
            c.widget().destroy();
            false
        });
        c.connect_popdown(late(&log));
        popped(&scene, &c);
        let ret = c.emit_popdown().map_or(-1, i32::from);
        scene.settle_for(POPUP_SETTLE);
        let got = format!("{} ret:{ret}", log.take());
        rows.check_named(
            "popre",
            "mapped",
            "handler destroys",
            &got,
            DESTROYED_POPDOWN,
        );
        drop(placed);
        scene.settle_for(POPUP_SETTLE);
        sweep.finish();
    });
}
