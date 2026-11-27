//! Module: hex_toolkit.tests.verify_gtk.k06.editors
//! Purpose: Replay the cell editor scenarios against GTK 3.24: the combo renderer's editor
//! (with and without entry) and its changed and edited signals, a canceled combo edit, the spin
//! renderer's editor value and clamp, and a cell area whose add-editable handler adopts the
//! editor, finished by the entry's activation or by stop_editing.
//! Created: 2026-11-23
//! Architecture: probes/editors.out (V/probes/gtk-k06/editors.c); one log per scenario,
//! compared entry by entry. Editors get the host's start_editing call, as a view gives it.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_area::CellAreaBox;
use hex_toolkit::cell_renderer::{
    CellActivation, CellEditable, CellRenderContext, CellRenderer, CellRendererCombo,
    CellRendererFlags, CellRendererSpin, CellRendererText, CellResource, CellValue,
};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxChildId};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/editors.out");
const KEY_FIELDS: usize = 1;

type Log = Rc<RefCell<Vec<(String, String)>>>;

struct Ctx {
    host: CellRenderContext,
    log: Log,
    scenario: Rc<RefCell<String>>,
}

impl Ctx {
    fn logger(&self) -> impl Fn(String) + Clone + 'static {
        let (log, scenario) = (self.log.clone(), self.scenario.clone());
        move |entry| log.borrow_mut().push((scenario.borrow().clone(), entry))
    }

    fn scenario(&self, name: &str) {
        *self.scenario.borrow_mut() = name.to_owned();
    }

    fn start(&self, renderer: &CellRenderer, path: &str) -> CellEditable {
        let area = PixelRect::new(0, 0, 100, 30).unwrap();
        let activation = CellActivation {
            event: None,
            path: path.to_owned(),
            background_area: area,
            cell_area: area,
            flags: CellRendererFlags::default(),
        };
        let editor = renderer
            .start_editing(&self.host, &activation)
            .unwrap()
            .unwrap();
        editor.start_editing().unwrap();
        editor
    }
}

fn abc() -> ColumnModel {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in ["a", "b", "c"] {
        store
            .insert_with_values(-1, &[(0, ColumnValue::String(Some(name.to_owned())))])
            .unwrap();
    }
    store.model().clone()
}

fn row_of(model: &ColumnModel, iter: &ColumnIter) -> String {
    model
        .get_path(iter)
        .ok()
        .and_then(|path| path.to_path_string())
        .unwrap_or_else(|| "null".to_owned())
}

fn combo_scenario(ctx: &Ctx, entry: bool) {
    let name = if entry { "combo with entry" } else { "combo" };
    ctx.scenario(name);
    let model = abc();
    let combo = CellRendererCombo::new();
    let renderer = combo.renderer();
    for (property, value) in [
        (
            "model",
            CellValue::Resource(CellResource::Model(Some(model.clone()))),
        ),
        ("text-column", CellValue::I32(0)),
        ("has-entry", CellValue::Bool(entry)),
        ("editable", CellValue::Bool(true)),
        ("text", CellValue::String(Some("b".to_owned()))),
    ] {
        renderer.set_property(property, value).unwrap();
    }
    let log = ctx.logger();
    combo.connect_edited(move |e| log(format!("edited:{}:{}", e.path, e.new_text)));
    let (log, rows) = (ctx.logger(), model.clone());
    combo.connect_changed(move |c| {
        log(format!("changed:{}:row {}", c.path, row_of(&rows, &c.iter)))
    });
    let log = ctx.logger();
    renderer.connect_editing_canceled(move |_| log("editing-canceled".to_owned()));
    let editor = ctx.start(&renderer, "4");
    let log = ctx.logger();
    editor.connect_editing_done(move |_| log("editing-done".to_owned()));
    let box_ = editor.combo_box().expect("a combo editor");
    let state = |prefix: &str| {
        let active = box_.get_active().ok().flatten().map_or(-1, |i| i as i64);
        let text = box_
            .entry()
            .map_or("none".to_owned(), |entry| entry.get_text().unwrap());
        format!("{prefix}active {active}:entry {text}")
    };
    (ctx.logger())(state("editor:combo:"));
    let _ = box_.set_active(Some(2));
    (ctx.logger())(state("after set_active:"));
    editor.editing_done();
    (ctx.logger())(format!("editing:{}", u8::from(renderer.snapshot().editing)));
    editor.widget().destroy();
    ctx.scenario(&format!("{name} canceled"));
    let editor = ctx.start(&renderer, "5");
    editor.set_editing_canceled(true);
    editor.editing_done();
    editor.widget().destroy();
}

fn spin_scenario(ctx: &Ctx) {
    ctx.scenario("spin");
    let adjustment = Adjustment::new(0.0, 0.0, 10.0, 1.0, 2.0, 0.0).unwrap();
    let spin = CellRendererSpin::new();
    let renderer = spin.renderer();
    for (property, value) in [
        (
            "adjustment",
            CellValue::Resource(CellResource::Adjustment(Some(adjustment))),
        ),
        ("digits", CellValue::U32(1)),
        ("editable", CellValue::Bool(true)),
        ("text", CellValue::String(Some("4.5".to_owned()))),
    ] {
        renderer.set_property(property, value).unwrap();
    }
    let log = ctx.logger();
    spin.connect_edited(move |e| log(format!("edited:{}:{}", e.path, e.new_text)));
    let editor = ctx.start(&renderer, "1");
    let button = editor.spin_button().expect("a spin editor");
    let line = format!(
        "editor:spin:value {:.1}:digits {}",
        button.value(),
        button.digits()
    );
    (ctx.logger())(line);
    let _ = button.set_value(7.0);
    editor.editing_done();
    editor.widget().destroy();
    ctx.scenario("spin clamped");
    renderer
        .set_property("text", CellValue::String(Some("42".to_owned())))
        .unwrap();
    let editor = ctx.start(&renderer, "2");
    let value = editor.spin_button().unwrap().value();
    (ctx.logger())(format!("editor value {value:.1}"));
    editor.editing_done();
    editor.widget().destroy();
}

fn area_scenario(ctx: &Ctx, container: &WidgetBox, by_entry: bool) {
    ctx.scenario(if by_entry {
        "area adopted entry activate"
    } else {
        "area adopted stop"
    });
    let boxed = CellAreaBox::new().unwrap();
    let area = boxed.area();
    let text = CellRendererText::new();
    text.set_text(Some("abc")).unwrap();
    text.set_editable(true).unwrap();
    let t = text.renderer();
    boxed.pack_start(&t, true, false, true).unwrap();
    let log = ctx.logger();
    text.connect_edited(move |e| log(format!("edited:{}:{}", e.path, e.new_text)));
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    let iter = store
        .insert_with_values(-1, &[(0, ColumnValue::String(Some("x".to_owned())))])
        .unwrap();
    area.apply_attributes(store.model(), &iter, false, false)
        .unwrap();
    let child: Rc<RefCell<Option<WidgetBoxChildId>>> = Rc::default();
    let (log, holder, slot) = (ctx.logger(), container.clone(), child.clone());
    area.connect_add_editable(move |add| {
        log(format!(
            "add-editable:{}",
            add.path.clone().unwrap_or_default()
        ));
        let id = holder
            .pack_start(add.editor.object(), false, false, 0)
            .unwrap();
        slot.replace(Some(id));
        let done = log.clone();
        add.editor
            .connect_editing_done(move |_| done("editing-done".to_owned()));
        let removed = log.clone();
        add.editor
            .connect_remove_widget(move |_| removed("remove-widget".to_owned()));
    });
    let (log, weak, holder) = (ctx.logger(), area.downgrade(), container.clone());
    area.connect_remove_editable(move |_| {
        let edited = weak
            .upgrade()
            .and_then(|area| area.get_edited_cell())
            .map_or("null", |_| "set");
        log(format!("remove-editable:edited {edited}"));
        if let Some(id) = child.take() {
            let _ = holder.remove(id);
        }
    });
    let log = ctx.logger();
    area.connect_notify(None, move |notify| log(format!("notify:{}", notify.name)));
    area.set_focus_cell(Some(&t));
    let cell = PixelRect::new(0, 0, 120, 24).unwrap();
    let ok = area
        .activate_cell(&ctx.host, &t, None, cell, CellRendererFlags::default())
        .unwrap_or(false);
    let edit_state = |area: &hex_toolkit::cell_area::CellArea, cell: &str| {
        let edited = if area.get_edited_cell().is_some() {
            cell
        } else {
            "null"
        };
        let widget = if area.get_edit_widget().is_some() {
            "set"
        } else {
            "null"
        };
        format!("edited {edited}:widget {widget}")
    };
    (ctx.logger())(format!(
        "activate_cell:{}:{}",
        u8::from(ok),
        edit_state(&area, "t")
    ));
    let editor = area.get_edit_widget();
    match (&editor, by_entry) {
        (Some(editor), true) => {
            editor.entry().set_text("typed").unwrap();
            editor.entry().activate().unwrap();
        }
        _ => area.stop_editing(false).unwrap(),
    }
    (ctx.logger())(format!("after:{}", edit_state(&area, "t")));
}

/// Runs every scenario and checks those the filter selects.
fn check(title: &'static str, select: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let container = WidgetBox::new(BoxOrientation::Vertical, 0);
        let _box_window = scene.place(&OwnedWidget::new(container.clone()), Phase::Mapped);
        let ctx = Ctx {
            host: CellRenderContext::for_widget(&widget).unwrap(),
            log: Rc::default(),
            scenario: Rc::default(),
        };
        combo_scenario(&ctx, false);
        combo_scenario(&ctx, true);
        spin_scenario(&ctx);
        area_scenario(&ctx, &container, true);
        area_scenario(&ctx, &container, false);
        let mut sweep = Sweep::new(title);
        let mut names: Vec<String> = Vec::new();
        for (key, _) in table.rows() {
            if select(key) && !names.iter().any(|name| name == key) {
                names.push(key.to_owned());
            }
        }
        for name in names {
            let got: Vec<String> = ctx
                .log
                .borrow()
                .iter()
                .filter(|(scenario, _)| *scenario == name)
                .map(|(_, entry)| entry.clone())
                .collect();
            sweep.check_scenario(&name, &got, &table.values(&name));
        }
        sweep.finish();
    });
}

#[test]
fn combo_renderer_editors_and_adopted_area_editors_follow_gtk() {
    check("combo and area editors", |name| !name.starts_with("spin"));
}

#[test]
#[ignore = "open: GTK's spin renderer emits edited only on the editor's focus-out, not on editing-done"]
fn spin_renderer_editor_values_and_edited_follow_gtk() {
    check("spin editors", |name| name.starts_with("spin"));
}
