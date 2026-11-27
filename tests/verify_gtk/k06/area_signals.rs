//! Module: hex_toolkit.tests.verify_gtk.k06.area_signals
//! Purpose: Replay re-entrant GtkCellArea signal handlers against GTK 3.24: focus-changed
//! handlers moving the focus again (nested emission order), apply-attributes handlers that
//! override an attribute, disconnect themselves or stop the emission, and an add-editable
//! handler cancelling the editing it is told about.
//! Created: 2026-11-23
//! Architecture: probes/area_signals.out (V/probes/gtk-k06/area_signals.c). Area: t (editable
//! text, attribute text on column 0) then g (toggle), over a one-row list "row".

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{CellArea, CellAreaBox};
use hex_toolkit::cell_renderer::{
    CellRenderContext, CellRenderer, CellRendererFlags, CellRendererText, CellRendererToggle,
    CellValue,
};
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/area_signals.out");
const KEY_FIELDS: usize = 1;

type Log = Rc<RefCell<Vec<String>>>;

struct Cells {
    area: CellArea,
    t: CellRenderer,
    g: CellRenderer,
}

fn cells() -> Cells {
    let boxed = CellAreaBox::new().unwrap();
    let text = CellRendererText::new();
    text.set_editable(true).unwrap();
    let (t, g) = (text.renderer(), CellRendererToggle::new().renderer());
    boxed.pack_start(&t, true, false, true).unwrap();
    boxed.pack_start(&g, false, false, true).unwrap();
    let area = boxed.area();
    area.attribute_connect(&t, "text", 0).unwrap();
    Cells { area, t, g }
}

fn name(cells: &Cells, renderer: Option<&CellRenderer>) -> &'static str {
    match renderer {
        None => "null",
        Some(r) if r.id() == cells.t.id() => "t",
        Some(r) if r.id() == cells.g.id() => "g",
        Some(_) => "?",
    }
}

fn text_of(renderer: &CellRenderer) -> String {
    match renderer.get_property("text") {
        Ok(CellValue::String(Some(text))) => text,
        _ => "null".to_owned(),
    }
}

fn scenarios(host: &CellRenderContext, logs: &mut Vec<(&'static str, Log)>) {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    let row = ColumnValue::String(Some("row".to_owned()));
    let iter = store.insert_with_values(-1, &[(0, row)]).unwrap();
    let model = store.model();
    let mut start = |name: &'static str| {
        let log: Log = Rc::default();
        logs.push((name, log.clone()));
        log
    };

    let log = start("focus moved in handler");
    let c = Rc::new(cells());
    let (sink, weak) = (log.clone(), Rc::downgrade(&c));
    c.area.connect_focus_changed(move |change| {
        let Some(c) = weak.upgrade() else { return };
        sink.borrow_mut().push(format!(
            "focus-changed:{}",
            name(&c, change.renderer.as_ref())
        ));
        if change.renderer.as_ref().is_some_and(|r| r.id() == c.t.id()) {
            c.area.set_focus_cell(Some(&c.g));
        }
    });
    let (sink, weak) = (log.clone(), Rc::downgrade(&c));
    c.area.connect_focus_changed(move |change| {
        let Some(c) = weak.upgrade() else { return };
        let focus = c.area.get_focus_cell();
        sink.borrow_mut().push(format!(
            "focus-changed-2:{}:focus {}",
            name(&c, change.renderer.as_ref()),
            name(&c, focus.as_ref())
        ));
    });
    c.area.set_focus_cell(Some(&c.t));
    let focus = c.area.get_focus_cell();
    log.borrow_mut()
        .push(format!("final:{}", name(&c, focus.as_ref())));

    let log = start("apply override");
    let c = cells();
    let (sink, t) = (log.clone(), c.t.clone());
    c.area.connect_apply_attributes(move |_| {
        sink.borrow_mut()
            .push(format!("apply:text {}", text_of(&t)));
        t.set_property("text", CellValue::String(Some("override".to_owned())))
            .unwrap();
    });
    c.area.apply_attributes(model, &iter, false, false).unwrap();
    log.borrow_mut()
        .push(format!("final text {}", text_of(&c.t)));

    let log = start("apply once");
    let c = cells();
    let once: Rc<Cell<Option<HandlerId>>> = Rc::default();
    let (sink, handle, area) = (log.clone(), once.clone(), c.area.downgrade());
    once.set(Some(c.area.connect_apply_attributes(move |_| {
        sink.borrow_mut().push("apply-once".to_owned());
        if let (Some(id), Some(area)) = (handle.take(), area.upgrade()) {
            area.disconnect_apply_attributes(id);
        }
    })));
    let sink = log.clone();
    c.area
        .connect_apply_attributes(move |_| sink.borrow_mut().push("apply-second".to_owned()));
    for _ in 0..2 {
        c.area.apply_attributes(model, &iter, false, false).unwrap();
    }

    let log = start("apply stop");
    let c = cells();
    c.t.set_property("text", CellValue::String(Some("pre".to_owned())))
        .unwrap();
    let sink = log.clone();
    c.area.connect_apply_attributes(move |apply| {
        sink.borrow_mut().push("apply-stop".to_owned());
        apply.stop_emission();
    });
    let sink = log.clone();
    c.area
        .connect_apply_attributes(move |_| sink.borrow_mut().push("apply-second".to_owned()));
    let sink = log.clone();
    c.area
        .connect_apply_attributes_after(move |_| sink.borrow_mut().push("apply-after".to_owned()));
    c.area.apply_attributes(model, &iter, false, false).unwrap();
    log.borrow_mut()
        .push(format!("final text {}", text_of(&c.t)));

    let log = start("add editable cancels");
    let c = Rc::new(cells());
    c.area.apply_attributes(model, &iter, false, false).unwrap();
    c.area.set_focus_cell(Some(&c.t));
    let (sink, weak) = (log.clone(), Rc::downgrade(&c));
    c.area.connect_add_editable(move |_| {
        let Some(c) = weak.upgrade() else { return };
        let edited = c.area.get_edited_cell();
        sink.borrow_mut()
            .push(format!("add-editable:edited {}", name(&c, edited.as_ref())));
        c.area.stop_editing(true).unwrap();
        let edited = c.area.get_edited_cell();
        let widget = if c.area.get_edit_widget().is_some() {
            "set"
        } else {
            "null"
        };
        sink.borrow_mut().push(format!(
            "after stop:edited {}:widget {widget}",
            name(&c, edited.as_ref())
        ));
    });
    let (sink, weak) = (log.clone(), Rc::downgrade(&c));
    c.area.connect_remove_editable(move |change| {
        let Some(c) = weak.upgrade() else { return };
        let edited = c.area.get_edited_cell();
        sink.borrow_mut().push(format!(
            "remove-editable:{}:edited {}",
            name(&c, Some(&change.renderer)),
            name(&c, edited.as_ref())
        ));
    });
    let sink = log.clone();
    c.t.connect_editing_canceled(move |_| sink.borrow_mut().push("editing-canceled".to_owned()));
    let cell = PixelRect::new(0, 0, 120, 24).unwrap();
    let ok = c
        .area
        .activate_cell(host, &c.t, None, cell, CellRendererFlags::default());
    // GTK returns TRUE here after warning "fired in the dark" (the editor was never adopted);
    // HexTk reports the same unadopted editor as EditorNotAdopted.
    let ok = matches!(
        ok,
        Ok(true) | Err(hex_toolkit::cell_area::CellAreaError::EditorNotAdopted)
    );
    let edited = c.area.get_edited_cell();
    let widget = if c.area.get_edit_widget().is_some() {
        "set"
    } else {
        "null"
    };
    log.borrow_mut().push(format!(
        "activate_cell:{}:edited {}:widget {widget}",
        u8::from(ok),
        name(&c, edited.as_ref())
    ));
}

/// Runs every scenario and checks those whose name starts with the prefix.
fn check(title: &'static str, prefix: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut logs = Vec::new();
        scenarios(&host, &mut logs);
        let mut sweep = Sweep::new(title);
        for (name, log) in logs
            .into_iter()
            .filter(|(name, _)| name.starts_with(prefix))
        {
            let got = log.borrow().clone();
            sweep.check_scenario(name, &got, &table.values(name));
        }
        sweep.finish();
    });
}

#[test]
fn cell_area_focus_changed_handler_moving_focus_nests_like_gtk() {
    check("cell area re-entrant focus", "focus");
}

#[test]
fn cell_area_apply_attributes_handlers_override_disconnect_and_stop_like_gtk() {
    check("cell area re-entrant apply-attributes", "apply");
}

#[test]
fn cell_area_add_editable_handler_cancelling_the_edit_follows_gtk() {
    check("cell area re-entrant add-editable", "add editable");
}
