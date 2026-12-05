//! Module: hex_toolkit.tests.verify_gtk.r03.buffer_paste
//! Purpose: Prove the GtkTextBuffer paste_done class handler runs after every paste, also into
//! a non-editable target, from an empty clipboard, and on a buffer orphaned by its view.
//! Created: 2026-11-27
//! Architecture: gtk-k04's buffer_clipboard probe rows (k04/probes/buffer_clipboard.out) log
//! "paste-done" last; here a TextBufferClass logs its paste_done class handler instead of a
//! signal handler, on the k04 bench: a placed label's CLIPBOARD and "hello world" [0,5).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::clipboard::Clipboard;
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::text_buffer::TextBufferClass;
use hex_toolkit::text_view::TextView;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{TextBuffer, TextBufferError, TextIter};
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("../k04/probes/buffer_clipboard.out");
/// The probe's spin_ms(200) before reading.
const SETTLE: Duration = Duration::from_millis(200);

type Log = Rc<RefCell<Vec<String>>>;

struct PasteLog(Log);

impl TextBufferClass for PasteLog {
    fn insert_text(
        &self,
        b: &TextBuffer,
        at: TextIter,
        text: &str,
    ) -> Result<TextIter, TextBufferError> {
        self.0
            .borrow_mut()
            .push(format!("insert-text:{text}@{}", at.offset()));
        b.insert_default(at, text)
    }

    fn delete_range(
        &self,
        b: &TextBuffer,
        s: TextIter,
        e: TextIter,
    ) -> Result<TextIter, TextBufferError> {
        self.0
            .borrow_mut()
            .push(format!("delete-range:{}-{}", s.offset(), e.offset()));
        b.delete_default(s, e)
    }

    fn paste_done(&self, _buffer: &TextBuffer, _clipboard: &Clipboard) {
        self.0.borrow_mut().push("paste-done".to_owned());
    }
}

fn run(scene: &Scene, future: impl Future + 'static) {
    let _ = scene.runtime().context().spawn_local(async move {
        let _ = future.await;
    });
}

fn subject(scene: &Scene, orphan: bool) -> (TextBuffer, Log) {
    let buffer = TextBuffer::from_text("hello world").unwrap();
    if orphan {
        let view = TextView::new_with_buffer(buffer.clone()).unwrap();
        drop(scene.place(&OwnedWidget::new(view), Phase::Destroyed));
    }
    buffer
        .select_range(
            buffer.iter_at_offset(0).unwrap(),
            buffer.iter_at_offset(5).unwrap(),
        )
        .unwrap();
    let log: Log = Rc::default();
    buffer.set_class(Some(Rc::new(PasteLog(log.clone()))));
    (buffer, log)
}

#[test]
fn text_buffer_paste_done_class_handler_ends_every_paste_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 1);
        let scene = Scene::open();
        let anchor = Label::new("anchor");
        let _placed = scene.place(&OwnedWidget::new(anchor.clone()), Phase::Mapped);
        let clipboard = anchor
            .widget()
            .get_clipboard(SelectionTarget::new("CLIPBOARD").unwrap())
            .unwrap();
        let mut sweep = Sweep::new("buffer paste_done");
        for orphan in [false, true] {
            let state = if orphan { "orphaned" } else { "viewed" };
            for (row, seed, editable) in [
                ("paste_clipboard", "seed", true),
                ("paste_clipboard not editable", "seed", false),
                ("paste_clipboard empty", "", true),
            ] {
                if seed.is_empty() {
                    run(&scene, clipboard.clear());
                }
                run(&scene, clipboard.set_text(seed));
                scene.settle_for(SETTLE);
                let (buffer, log) = subject(&scene, orphan);
                run(&scene, buffer.paste_clipboard(&clipboard, None, editable));
                scene.settle_for(SETTLE);
                let text = clipboard
                    .wait_for_text()
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "null".to_owned());
                let entries = log.borrow().join(",");
                let got = format!("{text}|{}|[{entries}]", buffer.text());
                sweep.check(row, state, got.as_str(), table.want(row));
            }
        }
        sweep.finish();
    });
}
