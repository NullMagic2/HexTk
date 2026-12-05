//! Module: hex_toolkit.tests.verify_gtk.r05.editors
//! Purpose: Check cell editors against GTK 3.24: GtkCellRendererAccel key capture with handlers
//! and accel_edited/accel_cleared class methods, alone and orphaned; the GtkCellEditable of a
//! text renderer: editing-canceled notify, reentrant editing-done and remove-widget, destroy.
//! Created: 2026-11-28
//! Architecture: Rows come from probes/editors.out (V/probes/gtk2-r05/editors.c):
//! group|state|step|value. Keys go to the editor in its own toplevel on the runner's Xvfb (GTK's
//! accel grab stays on the probe's own Xvfb); key codes print as "kc" (keymaps differ).

use crate::fixture::on_scenario_stack;
use crate::gtk_k06_support::place_renderer;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{
    CellAccelClass, CellAccelEdited, CellActivation, CellEditable, CellRenderContext, CellRenderer,
    CellRendererAccel, CellRendererFlags, CellRendererText, CellValue,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/editors.out");
const KEY_FIELDS: usize = 3;
const STATES: [&str; 2] = ["alone", "orphaned"];
const KEY_A: u32 = 0x61;
const KEY_B: u32 = 0x62;
const KEY_SHIFT_L: u32 = 0xffe1;
const KEY_BACKSPACE: u32 = 0xff08;
const KEY_ESCAPE: u32 = 0xff1b;
const KEY_F5: u32 = 0xffc2;
const CONTROL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
/// Any non-zero hardware key code: the rows only print whether one was reported.
const KEYCODE: u16 = 38;
/// Question (ignored test): GTK ignores editing_done on a destroyed editor; HexTk cancels the
/// renderer's edit by design ("a destroyed editor counts as canceled").
const DESTROYED_DONE: &str = "editing-done after destroy";

type Log = Rc<RefCell<Vec<String>>>;

fn note(log: &Log, entry: String) {
    log.borrow_mut().push(entry);
}

fn take(log: &Log) -> String {
    format!("[{}]", std::mem::take(&mut *log.borrow_mut()).join(","))
}

fn edited_text(tag: &str, e: &CellAccelEdited) -> String {
    let kc = if e.keycode != 0 { "kc" } else { "0" };
    format!(
        "{tag}-edited:{}:{:#x}:{:#x}:{kc}",
        e.path, e.keyval, e.modifiers
    )
}

struct AccelLog(Log);

impl CellAccelClass for AccelLog {
    fn accel_edited(&self, _r: &CellRenderer, e: &CellAccelEdited) {
        note(&self.0, edited_text("class", e));
    }

    fn accel_cleared(&self, _r: &CellRenderer, path: &str) {
        note(&self.0, format!("class-cleared:{path}"));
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

/// Delivers a key press as gtk_propagate_event does: to the editor's toplevel, then to the
/// focused entry through its capture-phase key controller.
fn key(scene: &Scene, editor: &CellEditable, keyval: u32, state: u32) {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state,
            keyval,
            hardware_keycode: KEYCODE,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    let entry = editor.entry().widget();
    let _ = entry.grab_focus();
    let runtime = scene
        .runtime()
        .event_runtime()
        .expect("the scene has an event runtime");
    let _ = runtime.propagate_event(&entry, &event);
}

fn accel_rows(scene: &Scene, host: &CellRenderContext, state: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |step: &str, value: String| rows.push((format!("accel|{state}|{step}"), value));
    let log: Log = Rc::default();
    let accel = CellRendererAccel::new();
    accel.set_class(Some(Rc::new(AccelLog(log.clone()))));
    let renderer = accel.renderer();
    let _placed = place_renderer(scene, &renderer, state);
    let sink = log.clone();
    accel.connect_accel_edited(move |e| note(&sink, edited_text("plain", e)));
    let sink = log.clone();
    accel.connect_accel_cleared(move |path| note(&sink, format!("plain-cleared:{path}")));
    // As the probe, each editor sits in a mapped toplevel of its own (the view's role).
    let shown_editor: RefCell<Option<crate::sweep::Placed>> = RefCell::new(None);
    let start = |path: &str| {
        let editor = renderer
            .start_editing(host, &activation(path))
            .ok()
            .flatten();
        if let Some(editor) = &editor {
            shown_editor.replace(None);
            shown_editor.replace(Some(scene.place(&editor.object(), Phase::Mapped)));
            let _ = editor.start_editing();
        }
        editor
    };
    let shown = |e: &Option<CellEditable>| if e.is_some() { "editable" } else { "null" };
    row("start not editable", shown(&start("0")).to_owned());
    renderer
        .set_property("editable", CellValue::Bool(true))
        .unwrap();
    let editor = start("1");
    row("start", shown(&editor).to_owned());
    let editor = editor.unwrap();
    key(scene, &editor, KEY_A, CONTROL);
    row("ctrl+a", take(&log));
    let editor = start("2").unwrap();
    key(scene, &editor, KEY_SHIFT_L, 0);
    row("lone shift", take(&log));
    key(scene, &editor, KEY_BACKSPACE, 0);
    row("backspace", take(&log));
    let editor = start("3").unwrap();
    key(scene, &editor, KEY_ESCAPE, 0);
    row("escape", take(&log));
    let editor = start("4").unwrap();
    key(scene, &editor, KEY_F5, 0);
    row("f5", take(&log));
    let value = |name: &str| match renderer.get_property(name) {
        Ok(CellValue::U32(v)) => format!("{v:#x}"),
        other => format!("{other:?}"),
    };
    row(
        "properties after",
        format!("{} {}", value("accel-key"), value("accel-mods")),
    );
    let hook = Rc::new(RefCell::new(Some((renderer.clone(), host.clone()))));
    let target = hook.clone();
    let sink = log.clone();
    let handler = accel.connect_accel_edited(move |e| {
        note(&sink, format!("restart-edited:{}", e.path));
        let pair = target.borrow().clone();
        if let Some((renderer, host)) = pair {
            let again = renderer
                .start_editing(&host, &activation("9"))
                .ok()
                .flatten();
            let shown = if again.is_some() { "editable" } else { "null" };
            note(&sink, format!("restarted:{shown}"));
        }
    });
    let editor = start("5").unwrap();
    key(scene, &editor, KEY_B, ALT);
    row("restarting handler", take(&log));
    hook.replace(None);
    accel.disconnect(handler);
    shown_editor.replace(None);
    drop(row);
    rows
}

fn editable_rows(scene: &Scene, host: &CellRenderContext, state: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |step: &str, value: String| {
        rows.push((format!("editable|{state}|{step}"), value));
    };
    let log: Log = Rc::default();
    let text = CellRendererText::new();
    let renderer = text.renderer();
    let _placed = place_renderer(scene, &renderer, state);
    text.set_editable(true).unwrap();
    text.set_text(Some("old")).unwrap();
    let sink = log.clone();
    text.connect_edited(move |e| note(&sink, format!("edited:{}:{}", e.path, e.new_text)));
    let sink = log.clone();
    renderer.connect_editing_canceled(move |()| note(&sink, "canceled".to_owned()));
    let editor = renderer
        .start_editing(host, &activation("1"))
        .unwrap()
        .unwrap();
    let notes = Notes::watch(&editor.widget());
    let mut out = vec![u8::from(editor.editing_canceled()).to_string()];
    for value in [true, true, false, false] {
        editor.set_editing_canceled(value);
        let names = notes.take();
        let names = if names.contains("editing-canceled") {
            "[editing-canceled]"
        } else {
            "[]"
        };
        out.push(format!("{}{names}", u8::from(editor.editing_canceled())));
    }
    row("editing-canceled", out.join(" "));
    let done = Rc::new(Cell::new(0));
    let count = done.clone();
    let sink = log.clone();
    editor.connect_editing_done(move |e| {
        count.set(count.get() + 1);
        note(&sink, format!("done:{}", count.get()));
        if count.get() == 1 {
            e.editing_done();
        }
    });
    let removes = Rc::new(Cell::new(0));
    let count = removes.clone();
    let sink = log.clone();
    editor.connect_remove_widget(move |e| {
        note(&sink, "remove".to_owned());
        count.set(count.get() + 1);
        if count.get() == 1 {
            e.remove_widget();
        }
    });
    editor.entry().set_text("new").unwrap();
    log.borrow_mut().clear();
    editor.editing_done();
    row("reentrant editing-done", take(&log));
    editor.remove_widget();
    row("reentrant remove-widget", take(&log));
    let second = renderer
        .start_editing(host, &activation("2"))
        .unwrap()
        .unwrap();
    let _ = second.start_editing();
    row("start_editing null event", take(&log));
    second.widget().destroy();
    second.editing_done();
    row("editing-done after destroy", take(&log));
    drop(row);
    rows
}

fn sweep(title: &'static str, group: &'static str) {
    sweep_rows(title, group, false);
}

fn sweep_rows(title: &'static str, group: &'static str, questions: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            let rows = if group == "accel" {
                accel_rows(&scene, &host, state)
            } else {
                editable_rows(&scene, &host, state)
            };
            for (key, got) in rows {
                if key.ends_with(DESTROYED_DONE) != questions {
                    continue;
                }
                sweep.check(&key, state, got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}

#[test]
fn accel_renderer_captures_keys_and_dispatches_edited_and_cleared_like_gtk() {
    sweep("accel renderer", "accel");
}

#[test]
fn cell_editable_notifies_cancel_and_takes_reentrant_handlers_like_gtk() {
    sweep("cell editable", "editable");
}

#[test]
#[ignore = "question: GTK ignores editing_done on a destroyed editor; HexTk cancels the \
            renderer's edit (emits editing-canceled) by design"]
fn destroyed_cell_editable_editing_done_does_nothing_like_gtk() {
    sweep_rows("destroyed editor", "editable", true);
}
