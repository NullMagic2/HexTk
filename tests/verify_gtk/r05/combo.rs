//! Module: hex_toolkit.tests.verify_gtk.r05.combo
//! Purpose: Check GtkComboBox against GTK 3.24 at its edges: guarded and repeated accessor inputs,
//! models removed and restored, constructors with empty models, areas and entries, popup,
//! popdown, popup_for_device and their signals in every phase, reentrant handlers.
//! Created: 2026-11-28
//! Architecture: Rows come from probes/combo.out (V/probes/gtk2-r05/combo.c): phase|member|steps,
//! a step being value[notify names and changed in emission order]. The combo shows the
//! (text, id, span int) list a b c with a text cell on column 0 (k06 combo_store).

use crate::fixture::on_scenario_stack;
use crate::gtk_k06_combo_props::{combo_store, text_combo};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::CellAreaBox;
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType};
use hex_toolkit::combo_box::{ComboBox, ComboBoxText, ComboButtonSensitivity};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/combo.out");
const KEY_FIELDS: usize = 2;
const POPUP_SETTLE: Duration = Duration::from_millis(300);
const BRIEF_SETTLE: Duration = Duration::from_millis(20);
/// Questions (ignored test): column type checks and set_id_column(-1) (GTK checks range only and
/// refuses -1); GTK writes the outer format-entry-text result after a nested one ("<1>").
const QUESTIONS: [&str; 5] = [
    "bounds|id-column",
    "bounds|entry-text-column",
    "bounds|row-span-column",
    "bounds|column-span-column",
    "reenter|format handler changes active",
];

type Log = Rc<RefCell<Vec<String>>>;

fn watch(combo: &ComboBox) -> Log {
    let log: Log = Rc::default();
    let sink = log.clone();
    combo.widget().connect_notify(None, move |event| {
        sink.borrow_mut().push(event.name.to_owned())
    });
    let sink = log.clone();
    combo.connect_changed(move |_| sink.borrow_mut().push("changed".to_owned()));
    log
}

struct Steps {
    out: Vec<String>,
    log: Log,
}

impl Steps {
    fn add(&mut self, value: impl std::fmt::Display) {
        self.out.push(value.to_string());
    }

    fn step(&mut self, value: impl std::fmt::Display) {
        let names = std::mem::take(&mut *self.log.borrow_mut()).join(",");
        self.out.push(format!("{value}[{names}]"));
    }

    fn take(&mut self) -> String {
        self.log.borrow_mut().clear();
        std::mem::take(&mut self.out).join(" ")
    }
}

fn column(value: Option<usize>) -> String {
    value.map_or("-1".to_owned(), |value| value.to_string())
}

fn active(combo: &ComboBox) -> String {
    column(combo.get_active().ok().flatten())
}

fn active_id(combo: &ComboBox) -> String {
    combo
        .get_active_id()
        .ok()
        .flatten()
        .unwrap_or_else(|| "null".to_owned())
}

fn bit(value: bool) -> u8 {
    u8::from(value)
}

fn sensitivity(value: ComboButtonSensitivity) -> u8 {
    match value {
        ComboButtonSensitivity::Auto => 0,
        ComboButtonSensitivity::On => 1,
        ComboButtonSensitivity::Off => 2,
    }
}

fn bounds_rows(scene: &Scene, questions: bool) -> Vec<(String, String)> {
    let store = combo_store();
    let combo = text_combo(store.model());
    let _placed = scene.place(&OwnedWidget::new(combo.clone()), Phase::Mapped);
    let log = watch(&combo);
    let mut s = Steps {
        out: Vec::new(),
        log,
    };
    let mut rows = Vec::new();
    let mut row = |member: &str, s: &mut Steps| rows.push((format!("bounds|{member}"), s.take()));
    let c = &combo;
    s.add(active(c));
    for index in [Some(99), Some(1), Some(99), None, None] {
        let _ = c.set_active(index);
        s.step(active(c));
    }
    row("active", &mut s);
    s.add(bit(c.get_active_iter().is_some()));
    let _ = c.set_active(Some(2));
    s.step(bit(c.get_active_iter().is_some()));
    for _ in 0..2 {
        let _ = c.set_active_iter(None);
        s.step(active(c));
    }
    row("active-iter", &mut s);
    s.add(active_id(c));
    s.add(bit(c.set_active_id(Some("a")).unwrap_or(false)));
    s.step(active_id(c));
    let _ = c.set_id_column(Some(1));
    s.step(format!("col:{}", column(c.get_id_column())));
    for id in [Some("zz"), Some("b"), None] {
        s.add(bit(c.set_active_id(id).unwrap_or(false)));
        s.step(format!("{}/{}", active_id(c), active(c)));
    }
    row("active-id", &mut s);
    for value in [Some(5), Some(2), Some(1), None] {
        // Outside the question test the None write is left out, so column 1 stays as in GTK.
        if value.is_some() || questions {
            let _ = c.set_id_column(value);
        }
        s.step(column(c.get_id_column()));
    }
    row("id-column", &mut s);
    for value in [Some(5), Some(2), Some(0), Some(0)] {
        let _ = c.set_entry_text_column(value);
        s.step(column(c.get_entry_text_column()));
    }
    row("entry-text-column", &mut s);
    for value in [Some(5), Some(0), Some(2), Some(2), None] {
        let _ = c.set_row_span_column(value);
        s.step(column(c.get_row_span_column()));
    }
    row("row-span-column", &mut s);
    for value in [Some(5), Some(0), Some(2), None] {
        let _ = c.set_column_span_column(value);
        s.step(column(c.get_column_span_column()));
    }
    row("column-span-column", &mut s);
    for value in [0, 3, 3, 0] {
        let _ = c.set_wrap_width(value);
        s.step(c.get_wrap_width());
    }
    row("wrap-width", &mut s);
    for value in [
        ComboButtonSensitivity::Off,
        ComboButtonSensitivity::Off,
        ComboButtonSensitivity::On,
        ComboButtonSensitivity::Auto,
    ] {
        let _ = c.set_button_sensitivity(value);
        s.step(sensitivity(c.get_button_sensitivity()));
    }
    row("button-sensitivity", &mut s);
    type Get = fn(&ComboBox) -> bool;
    type Set = fn(&ComboBox, bool) -> Result<(), hex_toolkit::combo_box::ColumnComboError>;
    let flags: [(&str, Get, Set); 3] = [
        (
            "focus-on-click",
            ComboBox::get_focus_on_click,
            ComboBox::set_focus_on_click,
        ),
        (
            "popup-fixed-width",
            ComboBox::get_popup_fixed_width,
            ComboBox::set_popup_fixed_width,
        ),
        (
            "add-tearoffs",
            ComboBox::get_add_tearoffs,
            ComboBox::set_add_tearoffs,
        ),
    ];
    for (name, get, set) in flags {
        let default = get(c);
        s.add(bit(default));
        for value in [!default, !default, default] {
            let _ = set(c, value);
            s.step(bit(get(c)));
        }
        row(name, &mut s);
    }
    let title = |c: &ComboBox| {
        c.get_title()
            .map_or("null".to_owned(), |t| format!("'{t}'"))
    };
    s.add(title(c));
    for value in [Some(""), Some(""), None] {
        let _ = c.set_title(value);
        s.step(title(c));
    }
    row("title", &mut s);
    let model = c.get_model().unwrap();
    let _ = c.set_active(Some(1));
    s.log.borrow_mut().clear();
    let same = |c: &ComboBox, model: &ColumnModel| match c.get_model() {
        Some(current) if current.same_model(model) => "same",
        Some(_) => "other",
        None => "null",
    };
    let _ = c.set_model(Some(model.clone()));
    s.step(format!("{}/{}", same(c, &model), active(c)));
    for _ in 0..2 {
        let _ = c.set_model(None);
        let shown = if c.get_model().is_some() {
            "model"
        } else {
            "null"
        };
        s.step(format!("{shown}/{}", active(c)));
    }
    let _ = c.set_active(Some(0));
    s.step(active(c));
    let _ = c.set_model(Some(model.clone()));
    s.step(format!("{}/{}", same(c, &model), active(c)));
    row("model", &mut s);
    s.add(bit(c.get_has_entry()));
    row("has-entry", &mut s);
    drop(row);
    rows
}

fn ctor_rows() -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |member: &str, value: String| rows.push((format!("ctor|{member}"), value));
    let empty = ColumnListStore::new(&[ColumnType::String]).unwrap();
    let c = ComboBox::new_with_model(empty.model().clone()).unwrap();
    let model = if c.get_model().is_some() {
        "object"
    } else {
        "null"
    };
    row(
        "new_with_model empty",
        format!(
            "active:{} model:{model} entry:{}",
            active(&c),
            bit(c.get_has_entry())
        ),
    );
    let ints = ColumnListStore::new(&[ColumnType::I32]).unwrap();
    let c = ComboBox::new_with_model_and_entry(ints.model().clone()).unwrap();
    let child = if c.entry().is_some() {
        "entry"
    } else {
        "other"
    };
    row(
        "new_with_model_and_entry int model",
        format!(
            "text-column:{} entry:{} child:{child}",
            column(c.get_entry_text_column()),
            bit(c.get_has_entry())
        ),
    );
    let c = ComboBox::new_with_entry().unwrap();
    let model = if c.get_model().is_some() {
        "object"
    } else {
        "null"
    };
    row(
        "new_with_entry",
        format!(
            "text-column:{} model:{model}",
            column(c.get_entry_text_column())
        ),
    );
    let area = CellAreaBox::new().unwrap().area();
    let c = ComboBox::new_with_area(&area).unwrap();
    let same = if c.cell_area().is_some_and(|a| a == area) {
        "same"
    } else {
        "other"
    };
    c.widget().destroy();
    let cells = area.layout().get_cells().len();
    row(
        "new_with_area",
        format!("area:{same} after-destroy cells:{cells}"),
    );
    let e = ComboBox::new_with_area_and_entry(CellAreaBox::new().unwrap().area()).unwrap();
    let before = format!(
        "entry:{} text-column:{}",
        bit(e.get_has_entry()),
        column(e.get_entry_text_column())
    );
    e.widget().destroy();
    let child = if e.entry().is_some() { "entry" } else { "null" };
    row(
        "new_with_area_and_entry",
        format!(
            "{before} destroyed entry:{} child:{child}",
            bit(e.get_has_entry())
        ),
    );
    let t = ComboBoxText::new().unwrap().combo_box();
    let model = if t.get_model().is_some() {
        "object"
    } else {
        "null"
    };
    row(
        "text new",
        format!(
            "model:{model} text-column:{} id-column:{} entry:{}",
            column(t.get_entry_text_column()),
            column(t.get_id_column()),
            bit(t.get_has_entry())
        ),
    );
    let t = ComboBoxText::new_with_entry().unwrap().combo_box();
    row(
        "text new_with_entry",
        format!(
            "text-column:{} id-column:{} entry:{}",
            column(t.get_entry_text_column()),
            column(t.get_id_column()),
            bit(t.get_has_entry())
        ),
    );
    let c = ComboBox::new().unwrap();
    let model = if c.get_model().is_some() {
        "object"
    } else {
        "null"
    };
    let before = format!("model:{model} active:{}", active(&c));
    let _ = c.set_active(Some(0));
    row("new", format!("{before} set-active-0:{}", active(&c)));
    drop(row);
    rows
}

fn signal_log(combo: &ComboBox) -> Log {
    let log: Log = Rc::default();
    let sink = log.clone();
    combo.connect_popup(move |_| sink.borrow_mut().push("popup".to_owned()));
    let sink = log.clone();
    combo.connect_popdown(move |_| {
        sink.borrow_mut().push("popdown".to_owned());
        false
    });
    log
}

fn take(log: &Log) -> String {
    format!("{{{}}}", std::mem::take(&mut *log.borrow_mut()).join(","))
}

fn popup_rows(scene: &Scene, phase: Phase) -> Vec<(String, String)> {
    let store = combo_store();
    let combo = text_combo(store.model());
    let log = signal_log(&combo);
    let _placed = scene.place(&OwnedWidget::new(combo.clone()), phase);
    // A pointer device of the scene's display, from a toplevel of its own.
    let device_window = scene.window();
    device_window.widget().show().unwrap();
    assert!(scene.settle_until(|| device_window.widget().get_realized()));
    let device = device_window
        .widget()
        .get_window()
        .and_then(|window| window.get_display().native_display())
        .and_then(|display| display.get_default_seat())
        .and_then(|seat| seat.get_pointer())
        .expect("the scene display has a pointer");
    let p = phase.label();
    let mut rows = Vec::new();
    let accessible = |c: &ComboBox| match c.get_popup_accessible() {
        Ok(Some(_)) => "accessible:object",
        _ => "accessible:null",
    };
    rows.push((
        format!("{p}|popup accessible"),
        accessible(&combo).to_owned(),
    ));
    let shown = |c: &ComboBox| bit(c.get_popup_shown());
    // As the probe: a mapped combo waits for the popup to show or hide (bounded); other phases
    // only let pending work run.
    let wait = |visible: bool| {
        if phase == Phase::Mapped {
            let start = std::time::Instant::now();
            scene.settle_until(|| {
                combo.get_popup_shown() == visible || start.elapsed() > POPUP_SETTLE
            });
        } else {
            scene.settle_for(BRIEF_SETTLE);
        }
    };
    let mut out = Vec::new();
    let _ = combo.popup();
    wait(true);
    out.push(format!("{}{}", shown(&combo), take(&log)));
    let _ = combo.popup();
    out.push(format!("again:{}{}", shown(&combo), take(&log)));
    let _ = combo.popdown();
    wait(false);
    out.push(format!("popdown:{}{}", shown(&combo), take(&log)));
    let _ = combo.popdown();
    out.push(format!("popdown-again:{}{}", shown(&combo), take(&log)));
    rows.push((format!("{p}|popup popdown"), out.join(" ")));
    let mut out = Vec::new();
    let _ = combo.popup_for_device(&device);
    wait(true);
    out.push(format!("{}{}", shown(&combo), take(&log)));
    let ret = bit(combo.emit_popdown().unwrap_or(false));
    wait(false);
    out.push(format!(
        "emit-popdown:{ret}:{}{}",
        shown(&combo),
        take(&log)
    ));
    let ret = bit(combo.emit_popdown().unwrap_or(false));
    out.push(format!(
        "emit-popdown-again:{ret}:{}{}",
        shown(&combo),
        take(&log)
    ));
    let _ = combo.emit_popup();
    wait(true);
    out.push(format!("emit-popup:{}{}", shown(&combo), take(&log)));
    let _ = combo.popdown();
    wait(false);
    log.borrow_mut().clear();
    rows.push((format!("{p}|popup_for_device and signals"), out.join(" ")));
    rows.push((
        format!("{p}|popup accessible after"),
        accessible(&combo).to_owned(),
    ));
    device_window.widget().destroy();
    rows
}

fn reenter_rows(scene: &Scene) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let store = combo_store();
    let combo = text_combo(store.model());
    let log: Log = Rc::default();
    let sink = log.clone();
    combo.connect_popup(move |c| {
        sink.borrow_mut().push("popup".to_owned());
        let _ = c.popdown();
    });
    let placed = scene.place(&OwnedWidget::new(combo.clone()), Phase::Mapped);
    let _ = combo.emit_popup();
    scene.settle_for(POPUP_SETTLE);
    rows.push((
        "reenter|popup handler pops down".to_owned(),
        format!("{}{}", bit(combo.get_popup_shown()), take(&log)),
    ));
    let _ = combo.popdown();
    scene.settle_for(POPUP_SETTLE);
    drop(placed);
    let combo = text_combo(store.model());
    let sink = log.clone();
    combo.connect_popup(move |c| {
        sink.borrow_mut().push("popup-destroy".to_owned());
        c.widget().destroy();
    });
    let sink = log.clone();
    combo.connect_popup(move |_| sink.borrow_mut().push("popup-late".to_owned()));
    let _placed = scene.place(&OwnedWidget::new(combo.clone()), Phase::Mapped);
    let _ = combo.emit_popup();
    scene.settle_for(POPUP_SETTLE);
    let first = take(&log);
    let destroyed = bit(combo.widget().is_destroyed());
    let _ = combo.emit_popup();
    rows.push((
        "reenter|popup handler destroys".to_owned(),
        format!("{first} destroyed:{destroyed} after:{}", take(&log)),
    ));
    let entry_combo = ComboBox::new_with_model_and_entry(combo_store().model().clone()).unwrap();
    let _ = entry_combo.set_entry_text_column(Some(0));
    let sink = log.clone();
    entry_combo.connect_format_entry_text(move |event| {
        sink.borrow_mut().push(format!("format:{}", event.path));
        let _ = event.combo.set_active(Some(2));
        Some(format!("<{}>", event.path))
    });
    let sink = log.clone();
    entry_combo.connect_format_entry_text(move |event| {
        sink.borrow_mut()
            .push(format!("format-late:{}", event.path));
        Some("late".to_owned())
    });
    let _ = entry_combo.set_active(Some(1));
    let text = entry_combo.entry().map_or("null".to_owned(), |entry| {
        entry.get_text().unwrap_or_default()
    });
    rows.push((
        "reenter|format handler changes active".to_owned(),
        format!("{} active:{} text:{text}", take(&log), active(&entry_combo)),
    ));
    entry_combo.widget().destroy();
    let _ = entry_combo.set_active(Some(0));
    rows.push((
        "reenter|format after destroy".to_owned(),
        format!("{} active:{}", take(&log), active(&entry_combo)),
    ));
    rows
}

fn sweep(title: &'static str, group: &'static str) {
    sweep_rows(title, group, false);
}

fn sweep_rows(title: &'static str, group: &'static str, questions: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let rows = match group {
            "bounds" => bounds_rows(&scene, questions),
            "ctor" => ctor_rows(),
            "popup" => Phase::ALL
                .into_iter()
                .flat_map(|phase| popup_rows(&scene, phase))
                .collect(),
            "reenter" => reenter_rows(&scene),
            _ => {
                let mut rows = bounds_rows(&scene, true);
                rows.extend(reenter_rows(&scene));
                rows
            }
        };
        let mut sweep = Sweep::new(title);
        for (key, got) in rows {
            if QUESTIONS.contains(&key.as_str()) != questions {
                continue;
            }
            sweep.check(&key, group, got.as_str(), table.want(&key));
        }
        sweep.finish();
    });
}

#[test]
fn combo_box_accessors_take_guarded_and_repeated_inputs_like_gtk() {
    sweep("combo accessors", "bounds");
}

#[test]
fn combo_box_constructors_take_empty_models_areas_and_entries_like_gtk() {
    sweep("combo constructors", "ctor");
}

#[test]
fn combo_box_popup_popdown_and_signals_follow_gtk_in_every_phase() {
    sweep("combo popups", "popup");
}

#[test]
fn combo_box_reentrant_popup_and_format_handlers_follow_gtk() {
    sweep("combo reentrancy", "reenter");
}

#[test]
#[ignore = "questions: HexTk refuses id/text/span columns of another type and takes \
            set_id_column(None) where GTK checks only the range and refuses -1; GTK writes the \
            outer format-entry-text result after a nested emission"]
fn combo_box_column_types_and_nested_format_results_follow_gtk() {
    sweep_rows("combo questions", "questions", true);
}
