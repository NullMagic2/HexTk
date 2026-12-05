//! Module: hex_toolkit.tests.verify_gtk.s06.cells
//! Purpose: Check re-entrant GtkCellRendererAccel::accel-cleared handlers (restart editing,
//! disconnect, write properties, connect another) and GtkCellRendererCombo::changed handlers
//! (change the active row, finish the edit, disconnect, remove a row), over two edits each.
//! Created: 2026-12-01
//! Architecture: probes/cells6.out (V/probes/gtk3-s06/cells6.c). The accel editor sits focused in
//! an active toplevel (s04 harness); BackSpace goes to that toplevel as a key GdkEvent. The
//! probe's "stop" cases use g_signal_stop_emission, which these HexTk signals do not offer.

use crate::fixture::{on_scenario_stack, presented_active};
use crate::gtk_s06_support::{Closer, Log, Rows};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{
    CellAccelClass, CellActivation, CellEditable, CellRenderContext, CellRenderer,
    CellRendererAccel, CellRendererCombo, CellRendererFlags, CellResource, CellValue,
};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/cells6.out");
const KEY_FIELDS: usize = 2;
const BACKSPACE_KEYVAL: u32 = 0xff08;
/// BackSpace's key code in the Xvfb keymap.
const BACKSPACE_KEYCODE: u16 = 22;
const KEY_Q: u32 = 0x71;
const CONTROL_MASK: u32 = 1 << 2;

struct AccelLog(Log);

impl CellAccelClass for AccelLog {
    fn accel_cleared(&self, _r: &CellRenderer, path: &str) {
        self.0.push(format!("class-cleared:{path}"));
    }
}

fn activation(path: &str) -> CellActivation {
    let area = PixelRect::new(0, 0, 100, 30).unwrap();
    CellActivation {
        event: None,
        path: path.to_owned(),
        background_area: area,
        cell_area: area,
        flags: CellRendererFlags::default(),
    }
}

struct Shown {
    editor: CellEditable,
    removed: Rc<Cell<bool>>,
    _placed: Placed,
}

fn start(
    scene: &Scene,
    renderer: &CellRenderer,
    host: &CellRenderContext,
    path: &str,
    log: &Log,
) -> Option<Shown> {
    let editor = renderer.start_editing(host, &activation(path)).ok()??;
    let removed = Rc::new(Cell::new(false));
    let (flag, sink) = (removed.clone(), log.clone());
    editor.connect_remove_widget(move |_| {
        flag.set(true);
        sink.push("remove-widget");
    });
    let placed = scene.place(&editor.object(), Phase::Mapped);
    let window = placed.window().unwrap().clone();
    let presented = Cell::new(false);
    let context = scene.runtime().context();
    assert!(
        scene.settle_until(|| presented_active(&context, &window, &presented)),
        "the editor's toplevel becomes active"
    );
    editor.entry().widget().grab_focus().unwrap();
    editor.start_editing().unwrap();
    Some(Shown {
        editor,
        removed,
        _placed: placed,
    })
}

fn backspace(scene: &Scene, shown: &Shown) {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval: BACKSPACE_KEYVAL,
            hardware_keycode: BACKSPACE_KEYCODE,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    let runtime = scene.runtime().event_runtime().expect("an event runtime");
    let _ = runtime.propagate_event(&shown.editor.entry().widget(), &event);
    assert!(
        scene.settle_until(|| shown.removed.get()),
        "BackSpace reaches the editor and finishes it"
    );
}

/// What a case's re-entrant handler does, besides logging "h:<tag>:<path>".
#[derive(Clone, Copy)]
enum AccelCase {
    Restart,
    SelfOff,
    SetKey,
    Uneditable,
    Connect,
}

fn accel_rows(
    scene: &Scene,
    host: &CellRenderContext,
    case: AccelCase,
    name: &str,
) -> Vec<(String, String)> {
    let log = Log::default();
    let accel = CellRendererAccel::new();
    accel.set_class(Some(Rc::new(AccelLog(log.clone()))));
    let renderer = accel.renderer();
    renderer
        .set_property("editable", CellValue::Bool(true))
        .unwrap();
    let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
    // The handler reaches its renderer through this slot, emptied when the case ends.
    let slot: Rc<RefCell<Option<CellRendererAccel>>> = Rc::new(RefCell::new(Some(accel.clone())));
    let (sink, target, me) = (log.clone(), slot.clone(), own.clone());
    let host_for_restart = host.clone();
    let id = accel.connect_accel_cleared(move |path| {
        let Some(accel) = target.borrow().clone() else {
            return;
        };
        let renderer = accel.renderer();
        match case {
            AccelCase::Restart => {
                sink.push(format!("h:restart:{path}"));
                let again = renderer
                    .start_editing(&host_for_restart, &activation("9"))
                    .ok()
                    .flatten();
                let shown = if again.is_some() { "editable" } else { "null" };
                sink.push(format!("h:restarted:{shown}"));
            }
            AccelCase::SelfOff => {
                sink.push(format!("h:off:{path}"));
                if let Some(id) = me.get() {
                    accel.disconnect(id);
                }
            }
            AccelCase::SetKey => {
                sink.push(format!("h:set-key:{path}"));
                let _ = renderer.set_property("accel-key", CellValue::U32(KEY_Q));
                let _ = renderer.set_property("accel-mods", CellValue::U32(CONTROL_MASK));
            }
            AccelCase::Uneditable => {
                sink.push(format!("h:uneditable:{path}"));
                let _ = renderer.set_property("editable", CellValue::Bool(false));
            }
            AccelCase::Connect => {
                sink.push(format!("h:connect:{path}"));
                let late = sink.clone();
                accel.connect_accel_cleared(move |path| late.push(format!("plain-cleared:{path}")));
            }
        }
    });
    own.set(Some(id));
    let sink = log.clone();
    accel.connect_accel_cleared(move |path| sink.push(format!("plain-cleared:{path}")));
    let value = |name: &str| match renderer.get_property(name) {
        Ok(CellValue::U32(v)) => format!("{v:#x}"),
        Ok(CellValue::Bool(v)) => u8::from(v).to_string(),
        other => format!("{other:?}"),
    };
    let mut rows = Vec::new();
    for (round, path) in [("first", "1"), ("second", "2")] {
        let key = format!("accel|{name} {round}");
        let Some(shown) = start(scene, &renderer, host, path, &log) else {
            rows.push((key, "not editable|-".to_owned()));
            continue;
        };
        log.take();
        backspace(scene, &shown);
        let got = format!(
            "{}|{} {} {}",
            log.take(),
            value("accel-key"),
            value("accel-mods"),
            value("editable")
        );
        rows.push((key, got));
    }
    slot.replace(None);
    rows
}

#[test]
fn reentrant_accel_cleared_handlers_restart_disconnect_and_write_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut sweep = Sweep::new("re-entrant accel-cleared handlers");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let cases = [
            (AccelCase::Restart, "restart"),
            (AccelCase::SelfOff, "self off"),
            (AccelCase::SetKey, "set key"),
            (AccelCase::Uneditable, "uneditable"),
            (AccelCase::Connect, "connect"),
        ];
        for (case, name) in cases {
            for (key, got) in accel_rows(&scene, &host, case, name) {
                rows.check(&key, got);
            }
        }
        sweep.finish();
    });
}

/// What a combo case's re-entrant handler does, besides logging "h:<tag>:<path>:row <n>".
#[derive(Clone, Copy)]
enum ComboCase {
    Reset,
    Done,
    SelfOff,
    RemoveRow,
}

fn abc() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for name in ["a", "b", "c"] {
        store
            .insert_with_values(-1, &[(0, ColumnValue::String(Some(name.to_owned())))])
            .unwrap();
    }
    store
}

fn row_of(model: &ColumnModel, iter: &ColumnIter) -> String {
    model
        .get_path(iter)
        .ok()
        .and_then(|path| path.to_path_string())
        .unwrap_or_else(|| "null".to_owned())
}

fn combo_rows(host: &CellRenderContext, case: ComboCase, name: &str) -> Vec<(String, String)> {
    let log = Log::default();
    let store = abc();
    let model = store.model().clone();
    let combo = CellRendererCombo::new();
    let renderer = combo.renderer();
    for (property, value) in [
        (
            "model",
            CellValue::Resource(CellResource::Model(Some(model.clone()))),
        ),
        ("text-column", CellValue::I32(0)),
        ("has-entry", CellValue::Bool(false)),
        ("editable", CellValue::Bool(true)),
        ("text", CellValue::String(Some("b".to_owned()))),
    ] {
        renderer.set_property(property, value).unwrap();
    }
    let current: Rc<RefCell<Option<CellEditable>>> = Rc::default();
    let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
    let nest = Rc::new(Cell::new(0));
    let slot: Rc<RefCell<Option<CellRendererCombo>>> = Rc::new(RefCell::new(Some(combo.clone())));
    let (sink, editor, me, rows_model, target) = (
        log.clone(),
        current.clone(),
        own.clone(),
        model.clone(),
        slot.clone(),
    );
    let store_for_remove = store.clone();
    let id = combo.connect_changed(move |changed| {
        let row = row_of(&rows_model, &changed.iter);
        let path = &changed.path;
        let editor = editor.borrow().clone();
        match case {
            ComboCase::Reset => {
                sink.push(format!("h:reset:{path}:row {row}"));
                let depth = nest.get();
                nest.set(depth + 1);
                if depth == 0 {
                    if let Some(box_) = editor.as_ref().and_then(CellEditable::combo_box) {
                        let _ = box_.set_active(Some(0));
                    }
                }
            }
            ComboCase::Done => {
                sink.push(format!("h:done:{path}:row {row}"));
                if let Some(editor) = editor {
                    editor.editing_done();
                }
            }
            ComboCase::SelfOff => {
                sink.push(format!("h:off:{path}:row {row}"));
                if let (Some(combo), Some(id)) = (target.borrow().clone(), me.get()) {
                    combo.disconnect(id);
                }
            }
            ComboCase::RemoveRow => {
                sink.push(format!("h:remove:{path}:row {row}"));
                let mut first = ColumnIter::default();
                if store_for_remove
                    .model()
                    .get_iter_first(&mut first)
                    .unwrap_or(false)
                {
                    let _ = store_for_remove.remove(&mut first);
                }
            }
        }
    });
    own.set(Some(id));
    let (sink, rows_model) = (log.clone(), model.clone());
    combo.connect_changed(move |changed| {
        sink.push(format!(
            "changed:{}:row {}",
            changed.path,
            row_of(&rows_model, &changed.iter)
        ))
    });
    let sink = log.clone();
    combo.connect_edited(move |e| sink.push(format!("edited:{}:{}", e.path, e.new_text)));
    let mut rows = Vec::new();
    for round in ["first", "second"] {
        let editor = renderer
            .start_editing(host, &activation("4"))
            .unwrap()
            .expect("an editable combo renderer starts an editor");
        editor.start_editing().unwrap();
        current.replace(Some(editor.clone()));
        log.take();
        let box_ = editor.combo_box().expect("a combo editor");
        let _ = box_.set_active(Some(2));
        let active = box_.get_active().ok().flatten().map_or(-1, |i| i as i64);
        rows.push((
            format!("combo|{name} {round}"),
            format!("{}|active {active}", log.take()),
        ));
        current.replace(None);
        editor.widget().destroy();
    }
    slot.replace(None);
    rows
}

#[test]
fn reentrant_combo_changed_handlers_reset_finish_disconnect_and_edit_the_model_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut sweep = Sweep::new("re-entrant combo changed handlers");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let cases = [
            (ComboCase::Reset, "reset"),
            (ComboCase::Done, "done"),
            (ComboCase::SelfOff, "self off"),
            (ComboCase::RemoveRow, "remove row"),
        ];
        for (case, name) in cases {
            for (key, got) in combo_rows(&host, case, name) {
                rows.check(&key, got);
            }
        }
        sweep.finish();
    });
}
