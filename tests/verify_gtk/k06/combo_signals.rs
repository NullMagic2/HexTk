//! Module: hex_toolkit.tests.verify_gtk.k06.combo_signals
//! Purpose: Replay the GtkComboBox signal scenarios: changed live (with after handlers, equal
//! and out-of-range writes), a self-disconnecting handler, a handler destroying the combo, a
//! write after destroy; move-active with every scroll kind and without a model; the
//! format-entry-text first-wins accumulator, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/combo_signals.out (V/probes/gtk-k06/combo_signals.c); each scenario
//! runs on a fresh mapped combo over a list a/b/c and its log is compared entry by entry.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::combo_box::ComboBox;
use hex_toolkit::range::RangeAction;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/combo_signals.out");
const KEY_FIELDS: usize = 1;

type Log = Rc<RefCell<Vec<String>>>;

/// GtkScrollType values the probe prints, with HexTk's scroll actions.
const SCROLLS: [(i32, RangeAction); 11] = [
    (0, RangeAction::None),
    (6, RangeAction::StepUp),
    (7, RangeAction::StepDown),
    (8, RangeAction::PageUp),
    (9, RangeAction::PageDown),
    (10, RangeAction::StepLeft),
    (11, RangeAction::StepRight),
    (14, RangeAction::Start),
    (15, RangeAction::End),
    (4, RangeAction::PageBackward),
    (5, RangeAction::PageForward),
];

fn scroll_number(scroll: Option<RangeAction>) -> i32 {
    SCROLLS
        .iter()
        .find(|(_, action)| Some(*action) == scroll)
        .map_or(-1, |(number, _)| *number)
}

fn active(combo: &ComboBox) -> i64 {
    combo
        .get_active()
        .ok()
        .flatten()
        .map_or(-1, |index| index as i64)
}

fn combo(scene: &Scene, entry: bool, model: bool) -> (ComboBox, Placed) {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in ["a", "b", "c"] {
        let value = ColumnValue::String(Some(name.to_owned()));
        store.insert_with_values(-1, &[(0, value)]).unwrap();
    }
    let combo = if entry {
        ComboBox::new_with_model_and_entry(store.model().clone()).unwrap()
    } else {
        ComboBox::new_with_model(store.model().clone()).unwrap()
    };
    if !model {
        combo.set_model(None).unwrap();
    }
    if entry {
        combo.set_entry_text_column(Some(0)).unwrap();
    } else {
        let cell = CellRendererText::new().renderer();
        combo.cell_layout().pack_start(&cell, true).unwrap();
        combo.cell_layout().add_attribute(&cell, "text", 0).unwrap();
    }
    let placed = scene.place(&OwnedWidget::new(combo.clone()), Phase::Mapped);
    scene.settle_for(std::time::Duration::from_millis(20));
    (combo, placed)
}

fn log_changed(combo: &ComboBox, log: &Log, tag: &'static str) -> HandlerId {
    let log = log.clone();
    combo.connect_changed(move |combo| {
        log.borrow_mut()
            .push(format!("changed{tag}:{}", active(combo)))
    })
}

fn scenarios(scene: &Scene, logs: &mut Vec<(String, Log)>) {
    let mut start = |name: &str| {
        let log: Log = Rc::default();
        logs.push((name.to_owned(), log.clone()));
        log
    };

    let log = start("changed live");
    let (c, _placed) = combo(scene, false, true);
    log_changed(&c, &log, "");
    let sink = log.clone();
    c.connect_changed_after(move |c| {
        sink.borrow_mut()
            .push(format!("changed:after:{}", active(c)))
    });
    for index in [Some(1), Some(1), None, Some(7)] {
        let _ = c.set_active(index);
    }
    log.borrow_mut().push(format!("active:{}", active(&c)));

    let log = start("changed once");
    let (c, _placed) = combo(scene, false, true);
    let once: Rc<Cell<Option<HandlerId>>> = Rc::default();
    let (sink, handle, weak) = (log.clone(), once.clone(), c.clone());
    once.set(Some(c.connect_changed(move |combo| {
        sink.borrow_mut()
            .push(format!("changed-once:{}", active(combo)));
        if let Some(id) = handle.take() {
            weak.disconnect_changed(id);
        }
    })));
    log_changed(&c, &log, ":second");
    let _ = c.set_active(Some(2));
    let _ = c.set_active(Some(0));

    let log = start("changed destroy in handler");
    let (c, _placed) = combo(scene, false, true);
    let sink = log.clone();
    c.connect_changed(move |combo| {
        sink.borrow_mut()
            .push(format!("changed-destroy:{}", active(combo)));
        combo.widget().destroy();
    });
    log_changed(&c, &log, ":second");
    let _ = c.set_active(Some(1));
    log.borrow_mut()
        .push(format!("destroyed active:{}", active(&c)));
    let _ = c.set_active(Some(2));
    log.borrow_mut()
        .push(format!("after active:{}", active(&c)));

    let log = start("changed after destroy");
    let (c, _placed) = combo(scene, false, true);
    let _ = c.set_active(Some(1));
    log_changed(&c, &log, "");
    c.widget().destroy();
    let _ = c.set_active(Some(2));
    log.borrow_mut().push(format!("active:{}", active(&c)));

    let moves: [(&str, RangeAction, Option<usize>); 13] = [
        ("step down", RangeAction::StepDown, Some(0)),
        ("step up", RangeAction::StepUp, Some(1)),
        ("step up at start", RangeAction::StepUp, Some(0)),
        ("step down at end", RangeAction::StepDown, Some(2)),
        ("step down unset", RangeAction::StepDown, None),
        ("step up unset", RangeAction::StepUp, None),
        ("page down", RangeAction::PageDown, Some(0)),
        ("page up", RangeAction::PageUp, Some(2)),
        ("start", RangeAction::Start, Some(2)),
        ("end", RangeAction::End, Some(0)),
        ("step right", RangeAction::StepRight, Some(0)),
        ("step left", RangeAction::StepLeft, Some(2)),
        ("none", RangeAction::None, Some(1)),
    ];
    for (name, scroll, from) in moves {
        let log = start(&format!("move {name}"));
        let (c, _placed) = combo(scene, false, true);
        let _ = c.set_active(from);
        let sink = log.clone();
        c.connect_move_active(move |request| {
            let line = format!(
                "move-active:{}:from {}",
                scroll_number(request.scroll),
                active(&request.combo)
            );
            sink.borrow_mut().push(line);
        });
        log_changed(&c, &log, "");
        let _ = c.move_active(scroll);
        log.borrow_mut().push(format!("active:{}", active(&c)));
    }
    let log = start("move no model");
    let (c, _placed) = combo(scene, false, false);
    let sink = log.clone();
    c.connect_move_active(move |request| {
        let line = format!(
            "move-active:{}:from {}",
            scroll_number(request.scroll),
            active(&request.combo)
        );
        sink.borrow_mut().push(line);
    });
    log_changed(&c, &log, "");
    let _ = c.move_active(RangeAction::StepDown);
    log.borrow_mut().push(format!("active:{}", active(&c)));

    for (name, results) in [
        ("format entry text", &[None, Some("X"), Some("Y")][..]),
        ("format entry text default", &[None][..]),
    ] {
        let log = start(name);
        let (c, _placed) = combo(scene, true, true);
        for result in results {
            let (sink, result) = (log.clone(), result.map(str::to_owned));
            c.connect_format_entry_text(move |request| {
                sink.borrow_mut()
                    .push(format!("format-entry-text:{}", request.path));
                result
                    .as_ref()
                    .map(|prefix| format!("{prefix}:{}", request.path))
            });
        }
        let entry_text = |c: &ComboBox| c.entry().unwrap().get_text().unwrap();
        if results.len() > 1 {
            log_changed(&c, &log, "");
            let _ = c.set_active(Some(1));
            log.borrow_mut().push(format!("entry:{}", entry_text(&c)));
            let _ = c.set_active(None);
            log.borrow_mut()
                .push(format!("entry unset:{}", entry_text(&c)));
        } else {
            let _ = c.set_active(Some(2));
            log.borrow_mut().push(format!("entry:{}", entry_text(&c)));
        }
    }
}

/// Runs every scenario and checks those whose name starts with the prefix.
fn check_scenarios(title: &'static str, prefix: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut logs = Vec::new();
        scenarios(&scene, &mut logs);
        let mut sweep = Sweep::new(title);
        for (name, log) in logs
            .into_iter()
            .filter(|(name, _)| name.starts_with(prefix))
        {
            let got = log.borrow().clone();
            sweep.check_scenario(&name, &got, &table.values(&name));
        }
        sweep.finish();
    });
}

#[test]
fn combo_box_changed_handlers_disconnect_destroy_and_stop_like_gtk() {
    check_scenarios("combo changed", "changed");
}

#[test]
fn combo_box_move_active_moves_through_rows_for_every_scroll_like_gtk() {
    check_scenarios("combo move-active", "move");
}

#[test]
fn combo_box_format_entry_text_uses_the_first_handler_result_like_gtk() {
    check_scenarios("combo format-entry-text", "format");
}
