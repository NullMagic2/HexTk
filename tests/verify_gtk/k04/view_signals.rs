//! Module: hex_toolkit.tests.verify_gtk.k04.view_signals
//! Purpose: Sweep the GtkTextView keybinding signals through the signal steps (live, a handler
//! that disconnects itself, a handler that destroys the view before a second handler, and
//! emission after destroy) with the class handler's effect, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a mapped view of "hello world" with the cursor at 5 (a
//! selection [2,5) for copy and cut, "clip" on the CLIPBOARD; probes/view_signals.out from
//! V/probes/gtk-k04/view_signals.c); the state is text|cursor|bound|overwrite|cursor-visible|
//! handler calls, read after a 100 ms settle.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::TextBuffer;
use hex_toolkit::entry::{EntryDeleteType, EntryMovementStep};
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::text_view::{TextView, TextViewAction, TextViewScrollStep, WeakTextView};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/view_signals.out");
/// Settle after the clipboard preset and the emissions (the probe spins 100 ms; HexTk's
/// clipboard round trips run on the main context).
const SETTLE: Duration = Duration::from_millis(300);
const MODES: [&str; 4] = [
    "live",
    "self-disconnect",
    "destroy-in-handler",
    "after-destroy",
];

/// Destroyed rows under HexTk's terminal-destroy rule: no later handler or class handler runs
/// once the view is destroyed; GTK's class handler still toggles the disposed view or crashes.
const DESTROYED_ROWS: [(&str, &str); 6] = [
    ("move-cursor destroy-in-handler", "hello world|5|5|0|1|1 0"),
    (
        "toggle-cursor-visible destroy-in-handler",
        "hello world|5|5|0|1|1 0",
    ),
    (
        "toggle-cursor-visible after-destroy",
        "hello world|5|5|0|1|0 0",
    ),
    (
        "toggle-overwrite destroy-in-handler",
        "hello world|5|5|0|1|1 0",
    ),
    ("toggle-overwrite after-destroy", "hello world|5|5|0|1|0 0"),
    ("move-cursor after-destroy", "hello world|5|5|0|1|0 0"),
];

#[derive(Clone, Default)]
struct Probe {
    calls: Rc<Cell<u32>>,
    later: Rc<Cell<u32>>,
    id: Rc<Cell<Option<HandlerId>>>,
    view: Rc<RefCell<Option<WeakTextView>>>,
    mode: Rc<RefCell<String>>,
}

impl Probe {
    fn handler(&self) {
        self.calls.set(self.calls.get() + 1);
        let view = self.view.borrow().as_ref().and_then(WeakTextView::upgrade);
        let Some(view) = view else {
            return;
        };
        match self.mode.borrow().as_str() {
            "self-disconnect" => {
                if let Some(id) = self.id.take() {
                    view.disconnect(id);
                }
            }
            "destroy-in-handler" => view.widget().destroy(),
            _ => {}
        }
    }

    fn later(&self) {
        self.later.set(self.later.get() + 1);
    }
}

fn action(signal: &str) -> Option<TextViewAction> {
    Some(match signal {
        "backspace" => TextViewAction::Backspace,
        "copy-clipboard" => TextViewAction::CopyClipboard,
        "cut-clipboard" => TextViewAction::CutClipboard,
        "paste-clipboard" => TextViewAction::PasteClipboard,
        "select-all" => TextViewAction::SelectAll,
        "set-anchor" => TextViewAction::SetAnchor,
        "toggle-cursor-visible" => TextViewAction::ToggleCursorVisible,
        "toggle-overwrite" => TextViewAction::ToggleOverwrite,
        _ => return None,
    })
}

fn connect(view: &TextView, signal: &str, probe: &Probe, first: bool) -> HandlerId {
    let p = probe.clone();
    let run = move || if first { p.handler() } else { p.later() };
    if let Some(action) = action(signal) {
        return view.connect_action(action, move |_| run());
    }
    match signal {
        "insert-at-cursor" => view.connect_insert_at_cursor(move |_| run()),
        "move-cursor" => view.connect_move_cursor(false, move |_| run()),
        "delete-from-cursor" => view.connect_delete_from_cursor(false, move |_| run()),
        "move-viewport" => view.connect_move_viewport(move |_| run()),
        other => panic!("no signal {other}"),
    }
}

fn emit(view: &TextView, signal: &str) {
    let _ = match signal {
        "insert-at-cursor" => view.insert_at_cursor("Z"),
        "move-cursor" => view.move_cursor(EntryMovementStep::VisualPositions, 1, false),
        "delete-from-cursor" => view.delete_from_cursor(EntryDeleteType::Characters, 1),
        "move-viewport" => view.move_viewport(TextViewScrollStep::Steps, 1),
        "select-all" => view.emit_action(TextViewAction::SelectAll, true),
        other => view.emit_action(action(other).unwrap(), false),
    };
}

fn state(view: &TextView, buffer: &TextBuffer, probe: &Probe) -> String {
    let (insert, bound) = (
        buffer
            .iter_at_mark_object(&buffer.get_insert())
            .unwrap()
            .offset(),
        buffer
            .iter_at_mark_object(&buffer.get_selection_bound())
            .unwrap()
            .offset(),
    );
    format!(
        "{}|{insert}|{bound}|{}|{}|{} {}",
        buffer.text(),
        u8::from(view.get_overwrite()),
        u8::from(view.get_cursor_visible()),
        probe.calls.get(),
        probe.later.get()
    )
}

fn preset_clipboard(scene: &Scene, view: &TextView) {
    let target = SelectionTarget::new("CLIPBOARD").unwrap();
    let clipboard = view.widget().get_clipboard(target).unwrap();
    let future = clipboard.set_text("clip");
    let _ = scene.runtime().context().spawn_local(async move {
        let _ = future.await;
    });
}

fn sweep_signals(title: &'static str, signals: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for signal in signals {
            for mode in MODES {
                let buffer = TextBuffer::from_text("hello world").unwrap();
                let view = TextView::new_with_buffer(buffer.clone()).unwrap();
                let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
                preset_clipboard(&scene, &view);
                scene.settle_for(SETTLE);
                let selection = matches!(*signal, "copy-clipboard" | "cut-clipboard");
                let bound = if selection { 2 } else { 5 };
                buffer
                    .select_range(
                        buffer.iter_at_offset(5).unwrap(),
                        buffer.iter_at_offset(bound).unwrap(),
                    )
                    .unwrap();
                let probe = Probe::default();
                probe.view.replace(Some(view.downgrade()));
                probe.mode.replace(mode.to_owned());
                probe.id.set(Some(connect(&view, signal, &probe, true)));
                connect(&view, signal, &probe, false);
                if mode == "after-destroy" {
                    view.widget().destroy();
                }
                emit(&view, signal);
                if mode == "self-disconnect" {
                    emit(&view, signal);
                }
                scene.settle_for(SETTLE);
                let got = state(&view, &buffer, &probe);
                let key = format!("{signal} {mode}");
                let mut want = table.want(&format!("{signal}|{mode}"));
                if let Some((_, named)) = DESTROYED_ROWS.iter().find(|(k, _)| *k == key) {
                    want = named;
                }
                sweep.check(signal, mode, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_view_editing_signals_dispatch_and_survive_reentrancy_like_gtk() {
    sweep_signals(
        "view editing signals",
        &[
            "backspace",
            "delete-from-cursor",
            "insert-at-cursor",
            "set-anchor",
        ],
    );
}

#[test]
fn text_view_clipboard_signals_dispatch_and_survive_reentrancy_like_gtk() {
    sweep_signals(
        "view clipboard signals",
        &[
            "copy-clipboard",
            "cut-clipboard",
            "paste-clipboard",
            "select-all",
        ],
    );
}

#[test]
fn text_view_motion_and_toggle_signals_dispatch_and_survive_reentrancy_like_gtk() {
    sweep_signals(
        "view motion signals",
        &[
            "move-cursor",
            "move-viewport",
            "toggle-cursor-visible",
            "toggle-overwrite",
        ],
    );
}
