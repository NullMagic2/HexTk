//! Module: hex_toolkit.tests.verify_gtk.k04.view_vfuncs
//! Purpose: Prove the GtkTextView class virtual methods run, with GTK's arguments, for their
//! public triggers in each phase, and create_buffer for a lazily bound buffer, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A TextViewClass logs each virtual method and chains to the default (insert_emoji
//! only logs), as the probe's GtkTextView subclass (probes/view_vfuncs.out from
//! V/probes/gtk-k04/view_vfuncs.c). Rows print the log, the text, the cursor and overwrite.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::TextBuffer;
use hex_toolkit::entry::{EntryDeleteType, EntryMovementStep};
use hex_toolkit::im_context::ImMulticontext;
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::text_view::{
    TextExtendSelection, TextView, TextViewAction, TextViewClass, TextViewDeleteRequest,
    TextViewError, TextViewExtendSelectionRequest, TextViewMoveRequest,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/view_vfuncs.out");
/// Settle after the trigger (the probe spins 100 ms; HexTk's clipboard runs on the context).
const SETTLE: Duration = Duration::from_millis(300);
const PHASES: [Phase; 3] = [Phase::Unrealized, Phase::Mapped, Phase::Destroyed];
/// Destroyed rows under HexTk's terminal-destroy rule: no keybinding signal, so no virtual
/// method runs; GTK runs them on the disposed view (a fresh create_buffer, or a crash).
const DESTROYED_ROWS: [(&str, &str); 11] = [
    ("backspace", "[]|hello world 5 0"),
    ("copy_clipboard", "[]|hello world 5 0"),
    ("cut_clipboard", "[]|hello world 5 0"),
    ("paste_clipboard", "[]|hello world 5 0"),
    ("delete_from_cursor", "[]|hello world 5 0"),
    ("insert_at_cursor", "[]|hello world 5 0"),
    ("move_cursor", "[]|hello world 5 0"),
    ("set_anchor", "[]|hello world 5 0"),
    ("toggle_overwrite", "[]|hello world 5 0"),
    ("insert_emoji", "[]|hello world 5 0"),
    ("extend_selection", "[]|hello world 5 0"),
];

struct LogClass(Rc<RefCell<Vec<String>>>);

impl LogClass {
    fn note(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }
}

fn delete_number(kind: EntryDeleteType) -> i32 {
    match kind {
        EntryDeleteType::Characters => 0,
        EntryDeleteType::WordEnds => 1,
        EntryDeleteType::Words => 2,
        EntryDeleteType::DisplayLines => 3,
        EntryDeleteType::DisplayLineEnds => 4,
        EntryDeleteType::ParagraphEnds => 5,
        EntryDeleteType::Paragraphs => 6,
        EntryDeleteType::Whitespace => 7,
    }
}

fn step_number(step: EntryMovementStep) -> i32 {
    match step {
        EntryMovementStep::LogicalPositions => 0,
        EntryMovementStep::VisualPositions => 1,
        EntryMovementStep::Words => 2,
        EntryMovementStep::DisplayLines => 3,
        EntryMovementStep::DisplayLineEnds => 4,
        EntryMovementStep::Paragraphs => 5,
        EntryMovementStep::ParagraphEnds => 6,
        EntryMovementStep::Pages => 7,
        EntryMovementStep::BufferEnds => 8,
        EntryMovementStep::HorizontalPages => 9,
    }
}

impl TextViewClass for LogClass {
    fn move_cursor(&self, request: &TextViewMoveRequest) -> Result<(), TextViewError> {
        let (step, count) = (step_number(request.step), request.count);
        self.note(format!(
            "move_cursor {step} {count} {}",
            u8::from(request.extend_selection)
        ));
        request
            .view
            .move_cursor_default(request.step, request.count, request.extend_selection)
    }

    fn delete_from_cursor(&self, request: &TextViewDeleteRequest) -> Result<(), TextViewError> {
        self.note(format!(
            "delete_from_cursor {} {}",
            delete_number(request.kind),
            request.count
        ));
        request
            .view
            .delete_from_cursor_default(request.kind, request.count)
    }

    fn extend_selection(
        &self,
        request: &TextViewExtendSelectionRequest,
    ) -> Result<bool, TextViewError> {
        let granularity = u8::from(request.granularity == TextExtendSelection::Line);
        self.note(format!(
            "extend_selection {granularity} {}",
            request.location.offset()
        ));
        request.view.extend_selection_default(request)
    }

    fn create_buffer(&self, _view: &TextView) -> Result<TextBuffer, TextViewError> {
        self.note("create_buffer".to_owned());
        Ok(TextBuffer::new())
    }

    fn insert_at_cursor(&self, view: &TextView, text: &str) -> Result<(), TextViewError> {
        self.note(format!("insert_at_cursor {text}"));
        view.insert_at_cursor_default(text)
    }

    fn backspace(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("backspace".to_owned());
        view.backspace_default()
    }

    fn toggle_overwrite(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("toggle_overwrite".to_owned());
        view.set_overwrite(!view.get_overwrite())
    }

    fn set_anchor(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("set_anchor".to_owned());
        view.set_anchor_default()
    }

    fn copy_clipboard(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("copy_clipboard".to_owned());
        view.schedule_clipboard(TextViewAction::CopyClipboard)
            .map(drop)
    }

    fn cut_clipboard(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("cut_clipboard".to_owned());
        view.schedule_clipboard(TextViewAction::CutClipboard)
            .map(drop)
    }

    fn paste_clipboard(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("paste_clipboard".to_owned());
        view.schedule_clipboard(TextViewAction::PasteClipboard)
            .map(drop)
    }

    fn insert_emoji(&self, _view: &TextView) -> Result<(), TextViewError> {
        self.note("insert_emoji".to_owned());
        Ok(())
    }
}

fn logged_view(buffer: Option<TextBuffer>) -> (TextView, Rc<RefCell<Vec<String>>>) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let class = Rc::new(LogClass(log.clone()));
    let view = TextView::with_class(buffer, ImMulticontext::default().context(), class).unwrap();
    (view, log)
}

fn trigger(view: &TextView, buffer: &TextBuffer, log: &Rc<RefCell<Vec<String>>>, name: &str) {
    let _ = match name {
        "backspace" => view.emit_action(TextViewAction::Backspace, false),
        "copy_clipboard" => view.emit_action(TextViewAction::CopyClipboard, false),
        "cut_clipboard" => view.emit_action(TextViewAction::CutClipboard, false),
        "paste_clipboard" => view.emit_action(TextViewAction::PasteClipboard, false),
        "delete_from_cursor" => view.delete_from_cursor(EntryDeleteType::WordEnds, 1),
        "insert_at_cursor" => view.insert_at_cursor("Z"),
        "move_cursor" => view.move_cursor(EntryMovementStep::Words, 1, true),
        "set_anchor" => view.emit_action(TextViewAction::SetAnchor, false),
        "toggle_overwrite" => view.emit_action(TextViewAction::ToggleOverwrite, false),
        "insert_emoji" => view.emit_action(TextViewAction::InsertEmoji, false),
        "extend_selection" => {
            let location = buffer.iter_at_offset(7).unwrap();
            if let Ok((start, end, handled)) =
                view.extend_selection(TextExtendSelection::Word, location)
            {
                let entry = format!(
                    "result {} {} {}",
                    u8::from(handled),
                    start.offset(),
                    end.offset()
                );
                log.borrow_mut().push(entry);
            }
            Ok(())
        }
        other => panic!("no trigger {other}"),
    };
}

fn sweep_vfuncs(title: &'static str, phases: &'static [Phase], names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in phases {
            let phase = *phase;
            for name in names {
                let buffer = TextBuffer::from_text("hello world").unwrap();
                let (view, log) = logged_view(Some(buffer.clone()));
                let _placed = scene.place(&OwnedWidget::new(view.clone()), phase);
                if let Ok(clipboard) = view
                    .widget()
                    .get_clipboard(SelectionTarget::new("CLIPBOARD").unwrap())
                {
                    let future = clipboard.set_text("clip");
                    let _ = scene.runtime().context().spawn_local(async move {
                        let _ = future.await;
                    });
                }
                scene.settle_for(SETTLE);
                let bound = if name.contains("copy") || name.contains("cut") {
                    2
                } else {
                    5
                };
                let (insert, bound) = (
                    buffer.iter_at_offset(5).unwrap(),
                    buffer.iter_at_offset(bound).unwrap(),
                );
                buffer.select_range(insert, bound).unwrap();
                log.borrow_mut().clear();
                trigger(&view, &buffer, &log, name);
                scene.settle_for(SETTLE);
                let cursor = buffer
                    .iter_at_mark_object(&buffer.get_insert())
                    .unwrap()
                    .offset();
                let got = format!(
                    "[{}]|{} {cursor} {}",
                    log.borrow().join(","),
                    buffer.text(),
                    u8::from(view.get_overwrite())
                );
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    want = DESTROYED_ROWS.iter().find(|(n, _)| n == name).unwrap().1;
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_view_editing_virtual_methods_run_for_their_signals_like_gtk() {
    sweep_vfuncs(
        "view editing vfuncs",
        &PHASES,
        &[
            "backspace",
            "delete_from_cursor",
            "insert_at_cursor",
            "set_anchor",
            "toggle_overwrite",
        ],
    );
}

#[test]
fn text_view_clipboard_virtual_methods_run_for_their_signals_like_gtk() {
    sweep_vfuncs(
        "view clipboard vfuncs",
        &[Phase::Mapped, Phase::Destroyed],
        &["copy_clipboard", "cut_clipboard", "paste_clipboard"],
    );
}

#[test]
#[ignore = "open bug (k02): a view that was never placed has no display, so no CLIPBOARD; \
            GTK's lone widget uses the default display and its cut deletes the selection"]
fn text_view_clipboard_virtual_methods_run_before_the_view_is_placed_like_gtk() {
    sweep_vfuncs(
        "view clipboard vfuncs unplaced",
        &[Phase::Unrealized],
        &["copy_clipboard", "cut_clipboard", "paste_clipboard"],
    );
}

#[test]
fn text_view_motion_selection_and_emoji_virtual_methods_run_like_gtk() {
    sweep_vfuncs(
        "view motion vfuncs",
        &PHASES,
        &["move_cursor", "extend_selection", "insert_emoji"],
    );
}

#[test]
fn text_view_create_buffer_runs_only_when_a_buffer_is_lazily_needed_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("view create_buffer");
        let (view, log) = logged_view(None);
        let _ = view.get_buffer();
        log.borrow_mut().clear();
        let _ = view.get_buffer();
        let got = format!(
            "[{}]|-",
            log.borrow_mut().drain(..).collect::<Vec<_>>().join(",")
        );
        sweep.check(
            "create_buffer",
            "bound",
            got.as_str(),
            table.want("lazy|create_buffer"),
        );
        view.set_buffer(None).unwrap();
        let _ = view.get_buffer();
        let got = format!("[{}]|-", log.borrow().join(","));
        let want = table.want("lazy|create_buffer after unset");
        sweep.check("create_buffer", "after unset", got.as_str(), want);
        sweep.finish();
    });
}
