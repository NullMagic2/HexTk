//! Module: hex_toolkit.tests.verify_gtk.k04.buffer_signals
//! Purpose: Prove GtkTextBuffer signal dispatch with a handler that stops the emission before
//! the class handler, and re-entrancy with after handlers that edit the buffer once, against
//! GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh buffer "abc\ndef" (tags t and u, mark m at 2) with the
//! buffer sweep's logging class (probes/buffer_signals.out from
//! V/probes/gtk-k04/buffer_signals.c); rows print text, the modified flag and the log.

use crate::gtk_k04_buffer::{Log, LoggingClass, pixels};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::text_buffer::{
    TextBufferChange, TextBufferClass, TextBufferOperation, TextBufferOperationKind,
    TextChildAnchor,
};
use hex_toolkit::{
    TextBuffer, TextBufferError, TextIter, TextMarkGravity, TextMarkNotification,
    TextMarkNotificationKind, TextTagHandle, TextUserActionEvent, TextUserActionKind,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/buffer_signals.out");
/// The begin-user-action handler's edit stales the iterator insert_interactive took before the
/// action began: GTK warns and inserts anyway, HexTk refuses the stale insertion.
const STALE_ROWS: [(&str, &str); 1] = [(
    "begin-user-action",
    "abc/def! 1|[begin-user-action,insert-text:!@7,changed,modified-changed,end-user-action]",
)];

/// The logging class, except that mark and user-action signals are logged by handlers connected
/// first (the probe's handlers run before the class handlers and before the re-entrant one).
struct HandlerLoggedClass(LoggingClass);

impl TextBufferClass for HandlerLoggedClass {
    fn insert_text(
        &self,
        b: &TextBuffer,
        at: TextIter,
        text: &str,
    ) -> Result<TextIter, TextBufferError> {
        self.0.insert_text(b, at, text)
    }

    fn delete_range(
        &self,
        b: &TextBuffer,
        s: TextIter,
        e: TextIter,
    ) -> Result<TextIter, TextBufferError> {
        self.0.delete_range(b, s, e)
    }

    fn apply_tag(
        &self,
        b: &TextBuffer,
        t: TextTagHandle,
        s: TextIter,
        e: TextIter,
    ) -> Result<(), TextBufferError> {
        self.0.apply_tag(b, t, s, e)
    }

    fn remove_tag(
        &self,
        b: &TextBuffer,
        t: TextTagHandle,
        s: TextIter,
        e: TextIter,
    ) -> Result<(), TextBufferError> {
        self.0.remove_tag(b, t, s, e)
    }

    fn insert_child_anchor(
        &self,
        b: &TextBuffer,
        at: TextIter,
        a: &TextChildAnchor,
    ) -> Result<TextIter, TextBufferError> {
        self.0.insert_child_anchor(b, at, a)
    }

    fn insert_pixbuf(
        &self,
        b: &TextBuffer,
        at: TextIter,
        p: Arc<ImagePixels>,
    ) -> Result<TextIter, TextBufferError> {
        self.0.insert_pixbuf(b, at, p)
    }

    fn changed(&self, b: &TextBuffer, change: &TextBufferChange) {
        self.0.changed(b, change)
    }

    fn modified_changed(&self, b: &TextBuffer, change: &TextBufferChange) {
        self.0.modified_changed(b, change)
    }

    fn mark_set(&self, b: &TextBuffer, event: &TextMarkNotification) {
        b.mark_set_default(event);
    }

    fn mark_deleted(&self, _b: &TextBuffer, _event: &TextMarkNotification) {}

    fn begin_user_action(&self, _b: &TextBuffer, _event: &TextUserActionEvent) {}

    fn end_user_action(&self, _b: &TextBuffer, _event: &TextUserActionEvent) {}
}

fn mark_label(event: &TextMarkNotification) -> String {
    event
        .mark
        .get_name()
        .map_or("anon".to_owned(), |n| n.to_string())
}

struct Fixture {
    buffer: TextBuffer,
    t: TextTagHandle,
    u: TextTagHandle,
    log: Log,
    once: Rc<Cell<bool>>,
}

impl Fixture {
    fn new() -> Self {
        let buffer = TextBuffer::from_text("abc\ndef").unwrap();
        let t = buffer.create_tag_with_values(Some("t"), &[]).unwrap();
        let u = buffer.create_tag_with_values(Some("u"), &[]).unwrap();
        buffer
            .create_mark(
                Some("m"),
                buffer.iter_at_offset(2).unwrap(),
                TextMarkGravity::Left,
            )
            .unwrap();
        buffer.set_modified(false);
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let class = HandlerLoggedClass(LoggingClass { log: log.clone() });
        buffer.set_class(Some(Rc::new(class)));
        let l = log.clone();
        buffer.connect_mark_set(move |e| {
            l.borrow_mut()
                .push(format!("mark-set:{}@{}", mark_label(e), e.placement.offset))
        });
        let l = log.clone();
        buffer.connect_mark_deleted(move |e| {
            l.borrow_mut()
                .push(format!("mark-deleted:{}", mark_label(e)))
        });
        let l = log.clone();
        buffer.connect_user_action(move |e| {
            let name = match e.kind {
                TextUserActionKind::Began => "begin-user-action",
                TextUserActionKind::Ended => "end-user-action",
            };
            l.borrow_mut().push(name.to_owned());
        });
        Self {
            buffer,
            t: t.admission().unwrap(),
            u: u.admission().unwrap(),
            log,
            once: Rc::new(Cell::new(false)),
        }
    }

    fn first(&self) -> bool {
        !self.once.replace(true)
    }

    fn row(&self) -> String {
        let image = self.buffer.snapshot();
        let (start, end) = (
            image.iter_at_offset(0).unwrap(),
            image.iter_at_offset(-1).unwrap(),
        );
        let text = start.get_slice(end, &image).unwrap().replace('\n', "/");
        let log = self
            .log
            .borrow_mut()
            .drain(..)
            .collect::<Vec<_>>()
            .join(",");
        format!("{} {}|[{log}]", text, u8::from(self.buffer.modified()))
    }
}

fn operation_name(kind: &TextBufferOperationKind) -> &'static str {
    match kind {
        TextBufferOperationKind::InsertText { .. } => "insert-text",
        TextBufferOperationKind::DeleteRange { .. } => "delete-range",
        TextBufferOperationKind::ApplyTag { .. } => "apply-tag",
        TextBufferOperationKind::RemoveTag { .. } => "remove-tag",
        TextBufferOperationKind::InsertChildAnchor { .. } => "insert-child-anchor",
        TextBufferOperationKind::InsertPixbuf { .. } => "insert-pixbuf",
    }
}

fn act(f: &Fixture, signal: &str) {
    let b = &f.buffer;
    let at = |offset| b.iter_at_offset(offset).unwrap();
    let _ = match signal {
        "insert-text" | "changed" => b.insert(at(1), "X").map(drop),
        "delete-range" => b.delete(at(1), at(3)).map(drop),
        "apply-tag" => b.apply_tag(f.t, at(1), at(3)),
        "remove-tag" => {
            b.apply_tag(f.t, at(0), at(7)).unwrap();
            f.log.borrow_mut().clear();
            b.remove_tag(f.t, at(1), at(3))
        }
        "modified-changed" => {
            b.set_modified(true);
            Ok(())
        }
        "mark-set" => b.move_mark_by_name("m", at(5)),
        "mark-deleted" => b.delete_mark_by_name("m"),
        "begin-user-action" | "end-user-action" => b.insert_interactive(at(0), "U", true).map(drop),
        "insert-pixbuf" => b.insert_pixbuf(at(1), pixels()).map(drop),
        "insert-child-anchor" => b.create_child_anchor(at(1)).map(drop),
        other => panic!("no signal {other}"),
    };
}

fn bang(buffer: &TextBuffer) {
    let _ = buffer.insert(buffer.end_iter(), "!");
}

/// The probe's after handler for each signal: insert "!" at the end, or the listed counterpart.
fn reenter(f: &Rc<Fixture>, signal: &'static str) {
    let b = &f.buffer;
    let weak = Rc::downgrade(f);
    match signal {
        "insert-text"
        | "delete-range"
        | "apply-tag"
        | "remove-tag"
        | "insert-pixbuf"
        | "insert-child-anchor" => {
            b.connect_after_operation(move |op: &TextBufferOperation| {
                let Some(f) = weak.upgrade() else { return };
                if operation_name(&op.kind) != signal || !f.first() {
                    return;
                }
                let b = &f.buffer;
                let _ = match &op.kind {
                    TextBufferOperationKind::ApplyTag { tag, start, end } => {
                        b.remove_tag(*tag, *start, *end)
                    }
                    TextBufferOperationKind::RemoveTag { start, end, .. } => {
                        b.apply_tag(f.u, *start, *end)
                    }
                    _ => {
                        bang(b);
                        Ok(())
                    }
                };
            });
        }
        "changed" => {
            b.connect_changed_after(move |_| {
                if let Some(f) = weak.upgrade().filter(|f| f.first()) {
                    bang(&f.buffer);
                }
            });
        }
        "modified-changed" => {
            b.connect_modified_changed(move |_| {
                if let Some(f) = weak.upgrade().filter(|f| f.first()) {
                    f.buffer.set_modified(false);
                }
            });
        }
        "mark-set" => {
            b.connect_mark_set(move |event| {
                let named_m = event.mark.get_name().as_deref() == Some("m");
                if event.kind != TextMarkNotificationKind::Set || !named_m {
                    return;
                }
                if let Some(f) = weak.upgrade().filter(|f| f.first()) {
                    let at = f.buffer.iter_at_offset(6).unwrap();
                    let _ = f.buffer.create_mark(Some("n"), at, TextMarkGravity::Left);
                }
            });
        }
        "mark-deleted" => {
            b.connect_mark_deleted(move |_| {
                if let Some(f) = weak.upgrade().filter(|f| f.first()) {
                    let at = f.buffer.iter_at_offset(1).unwrap();
                    let _ = f.buffer.create_mark(Some("z"), at, TextMarkGravity::Left);
                }
            });
        }
        "begin-user-action" | "end-user-action" => {
            let kind = if signal == "begin-user-action" {
                TextUserActionKind::Began
            } else {
                TextUserActionKind::Ended
            };
            b.connect_user_action(move |event| {
                if event.kind != kind {
                    return;
                }
                if let Some(f) = weak.upgrade().filter(|f| f.first()) {
                    bang(&f.buffer);
                }
            });
        }
        other => panic!("no signal {other}"),
    }
}

#[test]
fn text_buffer_operation_signals_stopped_before_the_class_handler_change_nothing_like_gtk() {
    let table = ProbeTable::parse(TABLE, 2);
    let mut sweep = Sweep::new("buffer stopped signals");
    for (key, want) in table.rows() {
        let Some(signal) = key.strip_suffix("|stop") else {
            continue;
        };
        let f = Fixture::new();
        let name = signal.to_owned();
        f.buffer.connect_before_operation(move |op| {
            if operation_name(&op.kind) == name {
                op.stop_emission();
            }
        });
        f.log.borrow_mut().clear();
        act(&f, signal);
        sweep.check(signal, "stop", f.row().as_str(), want);
    }
    sweep.finish();
}

#[test]
fn text_buffer_signal_handlers_that_edit_the_buffer_reenter_like_gtk() {
    let table = ProbeTable::parse(TABLE, 2);
    let mut sweep = Sweep::new("buffer reentrant signals");
    for (key, want) in table.rows() {
        let Some(signal) = key.strip_suffix("|reenter") else {
            continue;
        };
        let signal: &'static str = Box::leak(signal.to_owned().into_boxed_str());
        let f = Rc::new(Fixture::new());
        reenter(&f, signal);
        f.log.borrow_mut().clear();
        act(&f, signal);
        let want = STALE_ROWS
            .iter()
            .find(|(n, _)| *n == signal)
            .map_or(want, |(_, w)| *w);
        sweep.check(signal, "reenter", f.row().as_str(), want);
    }
    sweep.finish();
}
