//! Module: hex_toolkit.tests.verify_gtk.s04.accel
//! Purpose: Check GtkCellRendererAccel key capture with real XTEST keys on the runner's Xvfb
//! (handlers and class methods for Ctrl+a, a lone Shift, BackSpace, Escape, F5, a restarting
//! handler), the renderer alone and orphaned by its view's destroy, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from r05/probes/editors.out (V/probes/gtk2-r05/editors.c). Each
//! editor sits focused in an active toplevel of its own; xdotool types through the X server, so
//! keys take the real focus path; each outcome's remove-widget is the barrier (the lone Shift
//! is read behind the next key). F5 goes through the toplevel as a GdkEvent (xdotool adds Alt).

use crate::fixture::{on_scenario_stack, presented_active};
use crate::gtk_k06_support::place_renderer;
use crate::gtk_s04_support::{Closer, Log};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{
    CellAccelClass, CellAccelEdited, CellActivation, CellEditable, CellRenderContext, CellRenderer,
    CellRendererAccel, CellRendererFlags, CellValue,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("../r05/probes/editors.out");
const KEY_FIELDS: usize = 3;
const STATES: [&str; 2] = ["alone", "orphaned"];
const F5_KEYVAL: u32 = 0xffc2;
/// F5's key code in the Xvfb keymap (xmodmap -pke).
const F5_KEYCODE: u16 = 71;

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
        self.0.push(edited_text("class", e));
    }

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

fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool on the runner's Xvfb");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

/// An editor focused in an active toplevel of its own, with its removal flag.
struct Shown {
    editor: CellEditable,
    removed: Rc<Cell<bool>>,
    _placed: Placed,
}

fn start(scene: &Scene, renderer: &CellRenderer, host: &CellRenderContext, path: &str) -> Shown {
    let editor = renderer
        .start_editing(host, &activation(path))
        .unwrap()
        .expect("an editable accel renderer starts an editor");
    let removed = Rc::new(Cell::new(false));
    let flag = removed.clone();
    editor.connect_remove_widget(move |_| flag.set(true));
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
    Shown {
        editor,
        removed,
        _placed: placed,
    }
}

/// Types the chord and waits for the editor's removal.
fn press(scene: &Scene, shown: &Shown, chord: &str) {
    xdotool(&["key", chord]);
    assert!(
        scene.settle_until(|| shown.removed.get()),
        "{chord} reaches the editor and finishes it"
    );
}

/// An unmodified key press delivered to the editor's toplevel (gtk_propagate_event), which
/// passes it to its focus widget; waits for the editor's removal.
fn plain_key(scene: &Scene, shown: &Shown, keyval: u32, keycode: u16) {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: keycode,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    let runtime = scene.runtime().event_runtime().expect("an event runtime");
    let _ = runtime.propagate_event(&shown.editor.entry().widget(), &event);
    assert!(
        scene.settle_until(|| shown.removed.get()),
        "the plain key reaches the editor and finishes it"
    );
}

fn rows(scene: &Scene, host: &CellRenderContext, state: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |step: &str, value: String| rows.push((format!("accel|{state}|{step}"), value));
    let log = Log::default();
    let accel = CellRendererAccel::new();
    accel.set_class(Some(Rc::new(AccelLog(log.clone()))));
    let renderer = accel.renderer();
    let _view = place_renderer(scene, &renderer, state);
    let sink = log.clone();
    accel.connect_accel_edited(move |e| sink.push(edited_text("plain", e)));
    let sink = log.clone();
    accel.connect_accel_cleared(move |path| sink.push(format!("plain-cleared:{path}")));
    let none = renderer.start_editing(host, &activation("0")).unwrap();
    row(
        "start not editable",
        if none.is_some() { "editable" } else { "null" }.to_owned(),
    );
    renderer
        .set_property("editable", CellValue::Bool(true))
        .unwrap();
    let shown = start(scene, &renderer, host, "1");
    row("start", "editable".to_owned());
    press(scene, &shown, "ctrl+a");
    row("ctrl+a", log.take());
    drop(shown);
    let shown = start(scene, &renderer, host, "2");
    xdotool(&["key", "Shift_L"]);
    press(scene, &shown, "BackSpace");
    let entries = log.take();
    let (shift, backspace) = match entries.find("plain-cleared") {
        Some(at) => (
            entries[..at].trim_end_matches(',').to_owned() + "]",
            format!("[{}", &entries[at..]),
        ),
        None => (entries.clone(), "[]".to_owned()),
    };
    row("lone shift", shift);
    row("backspace", backspace);
    drop(shown);
    let shown = start(scene, &renderer, host, "3");
    press(scene, &shown, "Escape");
    row("escape", log.take());
    drop(shown);
    let shown = start(scene, &renderer, host, "4");
    // xdotool 3.20160805 types F5 as Alt_L+F5 (xev on the runner's Xvfb), so the plain F5
    // takes the window's own key path as a GdkEvent: toplevel, then the focused editor.
    plain_key(scene, &shown, F5_KEYVAL, F5_KEYCODE);
    row("f5", log.take());
    drop(shown);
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
        sink.push(format!("restart-edited:{}", e.path));
        let pair = target.borrow().clone();
        if let Some((renderer, host)) = pair {
            let again = renderer
                .start_editing(&host, &activation("9"))
                .ok()
                .flatten();
            let shown = if again.is_some() { "editable" } else { "null" };
            sink.push(format!("restarted:{shown}"));
        }
    });
    let shown = start(scene, &renderer, host, "5");
    press(scene, &shown, "alt+b");
    row("restarting handler", log.take());
    hook.replace(None);
    accel.disconnect(handler);
    drop(shown);
    drop(row);
    rows
}

#[test]
fn accel_renderer_captures_real_keys_and_dispatches_edited_and_cleared_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let mut sweep = Sweep::new("accel renderer with XTEST keys");
        for state in STATES {
            for (key, got) in rows(&scene, &host, state) {
                sweep.check(&key, state, got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}
