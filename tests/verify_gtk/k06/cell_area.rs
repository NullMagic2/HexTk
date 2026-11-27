//! Module: hex_toolkit.tests.verify_gtk.k06.cell_area
//! Purpose: Sweep the GtkCellArea, GtkCellAreaBox and GtkCellAreaContext methods (packing and
//! cell properties, attributes, focus cells and siblings, focus movement, cell activation and
//! editing, contexts) with GTK's guarded inputs, alone, in a mapped cell view and orphaned by
//! that view's destroy, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/cell_area.out (V/probes/gtk-k06/cell_area.c). Cells: t (text "abc",
//! editable, start, expand), g (toggle, start), p (pixbuf, end); f is a foreign text renderer.
//! Each row is state|step|value|area notifies|area signals; one scenario per area.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{
    CellArea, CellAreaBox, CellAreaContext, CellAreaError, CellContextProperty, CellFocusDirection,
    CellPackType, CellPackingProperty as K, CellPackingValue as PV, CellView,
};
use hex_toolkit::cell_renderer::{
    CellRenderContext, CellRenderer, CellRendererFlags, CellRendererPixbuf, CellRendererText,
    CellRendererToggle, CellRequestMode, CellValue,
};
use hex_toolkit::column_store::{ColumnIter, ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/cell_area.out");
const KEY_FIELDS: usize = 2;
const STATES: [&str; 3] = ["alone", "viewed", "orphaned"];
const SPACING: i32 = 4;
/// An unadopted editor: GTK warns "fired in the dark", clears the edit state, returns TRUE;
/// HexTk clears it alike and reports EditorNotAdopted, printed "1" in these rows.
const EDITOR_NOT_ADOPTED_ROWS: [&str; 2] = ["activate_cell text", "stop_editing done"];

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    format!("[{}]", std::mem::take(&mut *log.borrow_mut()).join(","))
}

fn bit(value: bool) -> u8 {
    u8::from(value)
}

/// One scene of the probe: the area with t, g, p packed and the foreign f, placed in a state.
struct AreaScene {
    area: CellArea,
    boxed: CellAreaBox,
    t: CellRenderer,
    g: CellRenderer,
    p: CellRenderer,
    f: CellRenderer,
    notes: Log,
    signals: Log,
    _placed: Option<Placed>,
}

impl AreaScene {
    fn name(&self, renderer: Option<&CellRenderer>) -> &'static str {
        let Some(renderer) = renderer else {
            return "null";
        };
        let id = renderer.id();
        if id == self.t.id() {
            "t"
        } else if id == self.g.id() {
            "g"
        } else if id == self.p.id() {
            "p"
        } else if id == self.f.id() {
            "f"
        } else {
            "other"
        }
    }

    fn cells(&self) -> String {
        let names: Vec<&str> = self
            .area
            .layout()
            .get_cells()
            .iter()
            .map(|cell| self.name(Some(cell)))
            .collect();
        names.join(" ")
    }
}

fn editable_text() -> CellRenderer {
    let text = CellRendererText::new();
    text.set_text(Some("abc")).unwrap();
    text.set_editable(true).unwrap();
    text.renderer()
}

fn area_scene(scene: &Scene, state: &str) -> Rc<AreaScene> {
    let boxed = CellAreaBox::new().unwrap();
    let area = boxed.area();
    let (t, g, p) = (
        editable_text(),
        CellRendererToggle::new().renderer(),
        CellRendererPixbuf::new().renderer(),
    );
    boxed.pack_start(&t, true, false, true).unwrap();
    boxed.pack_start(&g, false, false, true).unwrap();
    boxed.pack_end(&p, false, false, true).unwrap();
    let placed = (state != "alone").then(|| {
        let view = CellView::new_with_context(&area, None).unwrap();
        let phase = if state == "viewed" {
            Phase::Mapped
        } else {
            Phase::Destroyed
        };
        scene.place(&OwnedWidget::new(view), phase)
    });
    let shared = Rc::new_cyclic(|weak: &std::rc::Weak<AreaScene>| {
        let notes: Log = Rc::default();
        let signals: Log = Rc::default();
        let sink = notes.clone();
        area.connect_notify(None, move |notify| {
            sink.borrow_mut().push(notify.name.to_owned())
        });
        let (sink, names) = (signals.clone(), weak.clone());
        area.connect_focus_changed(move |change| {
            let name = names
                .upgrade()
                .map_or("other", |s| s.name(change.renderer.as_ref()));
            let path = change.path.clone().unwrap_or_else(|| "null".to_owned());
            sink.borrow_mut()
                .push(format!("focus-changed:{name}:{path}"));
        });
        let sink = signals.clone();
        area.connect_apply_attributes(move |apply| {
            sink.borrow_mut().push(format!(
                "apply-attributes:{}:{}:{}",
                apply.path,
                bit(apply.is_expander),
                bit(apply.is_expanded)
            ));
        });
        let (sink, names) = (signals.clone(), weak.clone());
        area.connect_add_editable(move |add| {
            let name = names
                .upgrade()
                .map_or("other", |s| s.name(add.renderer.as_ref()));
            let cell = add.cell;
            sink.borrow_mut().push(format!(
                "add-editable:{name}:{}:{},{},{},{}",
                add.path.clone().unwrap_or_else(|| "null".to_owned()),
                cell.x(),
                cell.y(),
                cell.width(),
                cell.height()
            ));
        });
        let (sink, names) = (signals.clone(), weak.clone());
        area.connect_remove_editable(move |change| {
            let name = names
                .upgrade()
                .map_or("other", |s| s.name(Some(&change.renderer)));
            sink.borrow_mut().push(format!("remove-editable:{name}"));
        });
        AreaScene {
            area: area.clone(),
            boxed,
            t,
            g,
            p,
            f: CellRendererText::new().renderer(),
            notes,
            signals,
            _placed: placed,
        }
    });
    take(&shared.notes);
    take(&shared.signals);
    shared
}

struct Rows {
    rows: Vec<(String, String)>,
}

impl Rows {
    fn row(&mut self, s: &AreaScene, step: &str, value: String) {
        let line = format!("{value}|{}|{}", take(&s.notes), take(&s.signals));
        self.rows.push((step.to_owned(), line));
    }
}

fn packing_value(value: Result<PV, impl std::fmt::Debug>) -> String {
    match value {
        Ok(PV::Bool(value)) => bit(value).to_string(),
        Ok(PV::PackType(CellPackType::Start)) => "0".to_owned(),
        Ok(PV::PackType(CellPackType::End)) => "1".to_owned(),
        Err(error) => format!("error {error:?}"),
    }
}

fn packing(rows: &mut Rows, s: &AreaScene) {
    let area = &s.area;
    rows.row(s, "cells", s.cells());
    let has = format!(
        "{},{}",
        bit(area.has_renderer(&s.t)),
        bit(area.has_renderer(&s.f))
    );
    rows.row(s, "has_renderer", has);
    let _ = area.add(&s.t);
    rows.row(s, "add again", s.cells());
    let _ = area.remove(&s.f);
    rows.row(s, "remove foreign", s.cells());
    let all = |r: &CellRenderer| {
        [K::Expand, K::Align, K::FixedSize, K::PackType]
            .map(|key| packing_value(area.cell_get_property(r, key)))
            .join(",")
    };
    rows.row(s, "cell_get t", all(&s.t));
    rows.row(s, "cell_get p", all(&s.p));
    let _ = area.cell_set(
        &s.t,
        &[(K::Align, PV::Bool(true)), (K::Expand, PV::Bool(false))],
    );
    let two = format!(
        "{},{}",
        packing_value(area.cell_get_property(&s.t, K::Expand)),
        packing_value(area.cell_get_property(&s.t, K::Align))
    );
    rows.row(s, "cell_set t", two);
    let fixed = packing_value(area.cell_get_property_named(&s.g, "fixed-size"));
    rows.row(s, "cell_get_property g fixed-size", fixed);
    let _ = area.cell_set_property_named(&s.g, "fixed-size", PV::Bool(false));
    let fixed = packing_value(area.cell_get_property_named(&s.g, "fixed-size"));
    rows.row(s, "cell_set_property g fixed-size", fixed);
    let _ = area.add_with_properties(
        &s.f,
        &[
            (K::Expand, PV::Bool(true)),
            (K::PackType, PV::PackType(CellPackType::End)),
        ],
    );
    let value = format!(
        "{}:{},{}",
        s.cells(),
        packing_value(area.cell_get_property(&s.f, K::Expand)),
        packing_value(area.cell_get_property(&s.f, K::PackType))
    );
    rows.row(s, "add_with_properties f", value);
    let _ = area.remove(&s.f);
    rows.row(s, "remove f", s.cells());
    for step in ["box set_spacing", "box set_spacing same"] {
        s.boxed.set_spacing(SPACING);
        rows.row(s, step, s.boxed.get_spacing().to_string());
    }
    let _ = s.boxed.pack_start(&s.t, false, false, false);
    rows.row(s, "box pack_start again", s.cells());
    let mut visited = 0;
    area.foreach(|_| {
        visited += 1;
        visited == 2
    });
    rows.row(s, "foreach stop at 2", visited.to_string());
    let _ = area.remove(&s.t);
    rows.row(s, "remove t", s.cells());
}

fn store_rows(rows: &[(&str, bool)]) -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::Bool]).unwrap();
    for (text, flag) in rows {
        store
            .insert_with_values(
                -1,
                &[
                    (0, ColumnValue::String(Some((*text).to_owned()))),
                    (1, ColumnValue::Bool(*flag)),
                ],
            )
            .unwrap();
    }
    store
}

fn nth(model: &hex_toolkit::column_store::ColumnModel, index: usize) -> ColumnIter {
    let mut iter = ColumnIter::default();
    assert!(model.iter_nth_child(&mut iter, None, index).unwrap());
    iter
}

fn cell_text(renderer: &CellRenderer) -> String {
    match renderer.get_property("text") {
        Ok(CellValue::String(Some(text))) => text,
        _ => "null".to_owned(),
    }
}

fn cell_flag(renderer: &CellRenderer, name: &str) -> u8 {
    bit(matches!(
        renderer.get_property(name),
        Ok(CellValue::Bool(true))
    ))
}

fn attributes(rows: &mut Rows, s: &AreaScene) {
    let area = &s.area;
    let store = store_rows(&[("row0", true), ("row1", false)]);
    let model = store.model();
    let column = |r: &CellRenderer, name: &str| {
        area.attribute_get_column(r, name)
            .ok()
            .flatten()
            .map_or(-1, |column| column as i64)
    };
    let _ = area.attribute_connect(&s.t, "text", 0);
    let _ = area.attribute_connect(&s.g, "active", 1);
    let value = format!(
        "{},{},{}",
        column(&s.t, "text"),
        column(&s.g, "active"),
        column(&s.t, "markup")
    );
    rows.row(s, "attribute_get_column", value);
    let _ = area.attribute_connect(&s.f, "text", 0);
    rows.row(
        s,
        "attribute_connect foreign",
        column(&s.f, "text").to_string(),
    );
    let path = |area: &CellArea| {
        area.get_current_path_string()
            .unwrap_or_else(|| "null".to_owned())
    };
    rows.row(s, "current path before", path(area));
    let second = nth(model, 1);
    let _ = area.apply_attributes(model, &second, true, false);
    let value = format!(
        "{},{},{}",
        cell_text(&s.t),
        cell_flag(&s.g, "active"),
        path(area)
    );
    rows.row(s, "apply_attributes row1", value);
    rows.row(
        s,
        "apply_attributes expander",
        cell_flag(&s.t, "is-expander").to_string(),
    );
    let _ = area.attribute_disconnect(&s.t, "text");
    let _ = area.attribute_disconnect(&s.t, "markup");
    rows.row(s, "attribute_disconnect", column(&s.t, "text").to_string());
    let first = nth(model, 0);
    let _ = area.apply_attributes(model, &first, false, false);
    let value = format!(
        "{},{},{}",
        cell_text(&s.t),
        cell_flag(&s.g, "active"),
        path(area)
    );
    rows.row(s, "apply_attributes row0", value);
    let _ = area.layout().clear_attributes(&s.g);
    rows.row(s, "clear_attributes g", column(&s.g, "active").to_string());
}

fn focus(rows: &mut Rows, s: &AreaScene) {
    let area = &s.area;
    let focus_name = || s.name(area.get_focus_cell().as_ref());
    rows.row(s, "is_activatable", bit(area.is_activatable()).to_string());
    rows.row(s, "focus cell initial", focus_name().to_owned());
    area.set_focus_cell(Some(&s.g));
    rows.row(s, "set_focus_cell g", focus_name().to_owned());
    area.set_focus_cell(Some(&s.g));
    rows.row(s, "set_focus_cell g same", focus_name().to_owned());
    area.set_focus_cell(Some(&s.f));
    rows.row(s, "set_focus_cell foreign", focus_name().to_owned());
    area.set_focus_cell(None);
    rows.row(s, "set_focus_cell null", focus_name().to_owned());
    let _ = area.add_focus_sibling(&s.t, &s.p);
    let value = format!(
        "{},{},{}",
        bit(area.is_focus_sibling(&s.t, &s.p)),
        area.get_focus_siblings(&s.t).len(),
        s.name(area.get_focus_from_sibling(&s.p).as_ref())
    );
    rows.row(s, "add_focus_sibling", value);
    for (step, sibling) in [
        ("add_focus_sibling self", &s.t),
        ("add_focus_sibling foreign", &s.f),
        ("add_focus_sibling again", &s.p),
    ] {
        let _ = area.add_focus_sibling(&s.t, sibling);
        rows.row(s, step, area.get_focus_siblings(&s.t).len().to_string());
    }
    let from = s.name(area.get_focus_from_sibling(&s.t).as_ref());
    rows.row(s, "focus_from_sibling t", from.to_owned());
    area.set_focus_cell(Some(&s.p));
    rows.row(s, "set_focus_cell sibling", focus_name().to_owned());
    let _ = area.remove_focus_sibling(&s.t, &s.p);
    let value = format!(
        "{},{}",
        bit(area.is_focus_sibling(&s.t, &s.p)),
        area.get_focus_siblings(&s.t).len()
    );
    rows.row(s, "remove_focus_sibling", value);
    let _ = area.remove_focus_sibling(&s.t, &s.p);
    rows.row(
        s,
        "remove_focus_sibling again",
        area.get_focus_siblings(&s.t).len().to_string(),
    );
    area.set_focus_cell(None);
    take(&s.notes);
    take(&s.signals);
    for (step, direction) in [
        ("focus tab forward", CellFocusDirection::TabForward),
        ("focus tab forward 2", CellFocusDirection::TabForward),
        ("focus tab backward", CellFocusDirection::TabBackward),
        ("focus right", CellFocusDirection::Right),
        ("focus up", CellFocusDirection::Up),
    ] {
        let moved = area.focus(direction).unwrap_or(false);
        rows.row(s, step, format!("{},{}", bit(moved), focus_name()));
    }
}

fn editing(rows: &mut Rows, s: &AreaScene, host: &CellRenderContext) {
    let area = &s.area;
    let store = store_rows(&[("row0", false)]);
    let first = nth(store.model(), 0);
    let _ = area.apply_attributes(store.model(), &first, false, false);
    take(&s.notes);
    take(&s.signals);
    let edit_state = || {
        let widget = if area.get_edit_widget().is_some() {
            "widget"
        } else {
            "null"
        };
        format!("{},{widget}", s.name(area.get_edited_cell().as_ref()))
    };
    rows.row(s, "edited cell initial", edit_state());
    let _ = area.stop_editing(true);
    rows.row(
        s,
        "stop_editing idle",
        s.name(area.get_edited_cell().as_ref()).to_owned(),
    );
    let cell = PixelRect::new(0, 0, 120, 24).unwrap();
    let flags = CellRendererFlags::default();
    let activated = |r: &CellRenderer| match area.activate_cell(host, r, None, cell, flags) {
        Ok(value) => bit(value).to_string(),
        Err(CellAreaError::EditorNotAdopted) => "dark".to_owned(),
        Err(error) => format!("error {error:?}"),
    };
    let activate = |r: &CellRenderer| activated(r) == "1";
    let ok = activate(&s.g);
    rows.row(
        s,
        "activate_cell toggle",
        format!("{},{}", bit(ok), cell_flag(&s.g, "active")),
    );
    let ok = activated(&s.t);
    rows.row(s, "activate_cell text", format!("{ok},{}", edit_state()));
    let _ = area.stop_editing(true);
    rows.row(s, "stop_editing canceled", edit_state());
    let ok = activated(&s.t);
    let editor = area.get_edit_widget();
    take(&s.notes);
    take(&s.signals);
    let _ = area.stop_editing(false);
    let value = format!("{ok},{}", s.name(area.get_edited_cell().as_ref()));
    rows.row(s, "stop_editing done", value);
    if let Some(editor) = editor {
        editor.widget().destroy();
    }
    rows.row(s, "activate_cell inert", bit(activate(&s.p)).to_string());
}

fn context_name(property: CellContextProperty) -> &'static str {
    match property {
        CellContextProperty::MinimumWidth => "minimum-width",
        CellContextProperty::NaturalWidth => "natural-width",
        CellContextProperty::MinimumHeight => "minimum-height",
        CellContextProperty::NaturalHeight => "natural-height",
    }
}

fn sizes(rows: &mut Rows, s: &AreaScene) {
    let area = &s.area;
    let context = area.create_context();
    let mode = match area.get_request_mode() {
        CellRequestMode::HeightForWidth => 0,
        CellRequestMode::WidthForHeight => 1,
        CellRequestMode::ConstantSize => 2,
    };
    rows.row(s, "request mode", mode.to_string());
    let same = if context.get_area() == *area {
        "same"
    } else {
        "other"
    };
    rows.row(s, "context area", same.to_owned());
    let sink = s.notes.clone();
    context.connect_changed(move |change| {
        sink.borrow_mut().extend(
            change
                .properties
                .iter()
                .map(|p| context_name(*p).to_owned()),
        );
    });
    let pair = |value: (i32, i32)| format!("{},{}", value.0, value.1);
    rows.row(
        s,
        "context width initial",
        pair(context.get_preferred_width()),
    );
    context.push_preferred_width(30, 50);
    rows.row(
        s,
        "push_preferred_width",
        pair(context.get_preferred_width()),
    );
    context.push_preferred_width(30, 50);
    rows.row(
        s,
        "push_preferred_width same",
        pair(context.get_preferred_width()),
    );
    context.push_preferred_height(10, 12);
    rows.row(
        s,
        "push_preferred_height",
        pair(context.get_preferred_height()),
    );
    context.reset();
    rows.row(s, "reset", pair(context.get_preferred_width()));
    context.reset();
    rows.row(s, "reset again", pair(context.get_preferred_width()));
    context.allocate(80, 20);
    rows.row(s, "allocate", pair(context.get_allocation()));
    context.allocate(-1, -1);
    rows.row(s, "allocate unset", pair(context.get_allocation()));
    let requisition = |value: Result<hex_toolkit::cell_renderer::CellRequisition, _>| {
        value.map_or("error".to_owned(), |r| {
            format!("{},{}", r.minimum, r.natural)
        })
    };
    let value = requisition(context.get_preferred_height_for_width(40));
    rows.row(s, "context height for width", value);
    let value = requisition(context.get_preferred_width_for_height(40));
    rows.row(s, "context width for height", value);
    take(&s.notes);
    let copy: Option<CellAreaContext> = area.copy_context(&context).ok();
    let value = copy.map_or("error".to_owned(), |copy| {
        let fresh = if copy != context { "new" } else { "same" };
        let owner = if copy.get_area() == *area {
            "same"
        } else {
            "other"
        };
        format!("{fresh},{owner}")
    });
    rows.row(s, "copy_context", value);
}

type Part = fn(&mut Rows, &AreaScene, &CellRenderContext);

fn sweep_parts(title: &'static str, parts: &'static [Part]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host_window = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for part in parts {
                let mut rows = Rows { rows: Vec::new() };
                let s = area_scene(&scene, state);
                part(&mut rows, &s, &host);
                for (step, mut got) in rows.rows {
                    if EDITOR_NOT_ADOPTED_ROWS.contains(&step.as_str()) && got.starts_with("dark") {
                        got = got.replacen("dark", "1", 1);
                    }
                    let want = table.want(&format!("{state}|{step}"));
                    sweep.check(&step, state, got.as_str(), want);
                }
            }
        }
        sweep.finish();
    });
}

#[test]
fn cell_area_packing_and_cell_properties_behave_like_gtk_alone_viewed_and_orphaned() {
    sweep_parts("cell area packing", &[|rows, s, _| packing(rows, s)]);
}

#[test]
fn cell_area_attributes_apply_like_gtk_alone_viewed_and_orphaned() {
    sweep_parts("cell area attributes", &[|rows, s, _| attributes(rows, s)]);
}

#[test]
fn cell_area_focus_cells_siblings_and_focus_moves_behave_like_gtk() {
    sweep_parts("cell area focus", &[|rows, s, _| focus(rows, s)]);
}

#[test]
fn cell_area_activation_and_editing_behave_like_gtk_alone_viewed_and_orphaned() {
    sweep_parts("cell area editing", &[editing]);
}

#[test]
fn cell_area_contexts_push_reset_allocate_and_copy_like_gtk() {
    sweep_parts("cell area contexts", &[|rows, s, _| sizes(rows, s)]);
}
