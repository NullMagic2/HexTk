//! Module: hex_toolkit.tests.verify_gtk.k04.buffer_clipboard
//! Purpose: Prove the GtkTextBuffer clipboard members on the runner's Xvfb display: selection
//! clipboard registration, copy, cut, paste (at the cursor, at an override location, refused
//! when not editable, of empty text) and a re-entrant paste-done handler, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on "hello world" with [0,5) selected (probes/buffer_clipboard.out
//! from V/probes/gtk-k04/buffer_clipboard.c); clipboards come from a mapped widget of the scene
//! and futures run on the scene's context. Rows print clipboard text, buffer text and the log.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::clipboard::Clipboard;
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::text_buffer::TextBufferClass;
use hex_toolkit::text_view::TextView;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{TextBuffer, TextBufferError, TextIter};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/buffer_clipboard.out");
/// The probe's spin_ms(200) before reading.
const SETTLE: Duration = Duration::from_millis(200);

type Log = Rc<RefCell<Vec<String>>>;

struct EditLog(Log);

impl TextBufferClass for EditLog {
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
}

struct Bench<'a> {
    scene: &'a Scene,
    /// Each buffer is first shown in a view that is then destroyed (the buffer outlives it).
    orphan: bool,
    clipboard: Clipboard,
    primary: Clipboard,
}

impl Bench<'_> {
    fn run(&self, future: impl Future + 'static) {
        let _ = self.scene.runtime().context().spawn_local(async move {
            let _ = future.await;
        });
    }

    fn seed(&self, text: &str) {
        self.run(self.clipboard.set_text(text));
        self.scene.settle_for(SETTLE);
    }

    fn subject(&self, reenter: bool) -> (TextBuffer, Log) {
        let buffer = TextBuffer::from_text("hello world").unwrap();
        if self.orphan {
            let view = TextView::new_with_buffer(buffer.clone()).unwrap();
            drop(self.scene.place(&OwnedWidget::new(view), Phase::Destroyed));
        }
        buffer
            .select_range(
                buffer.iter_at_offset(0).unwrap(),
                buffer.iter_at_offset(5).unwrap(),
            )
            .unwrap();
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        buffer.set_class(Some(Rc::new(EditLog(log.clone()))));
        let l = log.clone();
        let pending = Rc::new(Cell::new(reenter));
        let weak = buffer.downgrade();
        buffer.connect_paste_done(move |_| {
            l.borrow_mut().push("paste-done".to_owned());
            if pending.replace(false) {
                if let Some(b) = weak.upgrade() {
                    let _ = b.insert(b.end_iter(), "!");
                }
            }
        });
        (buffer, log)
    }

    fn row(&self, buffer: &TextBuffer, log: &Log, clipboard: &Clipboard) -> String {
        self.scene.settle_for(SETTLE);
        let text = clipboard
            .wait_for_text()
            .ok()
            .flatten()
            .unwrap_or_else(|| "null".to_owned());
        let entries = log.borrow_mut().drain(..).collect::<Vec<_>>().join(",");
        format!("{text}|{}|[{entries}]", buffer.text())
    }
}

fn rows(bench: &Bench) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let (clip, primary) = (&bench.clipboard, &bench.primary);
    bench.seed("seed");
    let (b, log) = bench.subject(false);
    b.add_selection_clipboard(primary);
    rows.push(("add_selection_clipboard", bench.row(&b, &log, primary)));
    let (b, log) = bench.subject(false);
    b.add_selection_clipboard(primary);
    b.remove_selection_clipboard(primary).unwrap();
    let bounds = b.get_selection_bounds();
    log.borrow_mut()
        .push(format!("{}-{}", bounds.start.offset(), bounds.end.offset()));
    rows.push(("remove_selection_clipboard", bench.row(&b, &log, primary)));
    bench.seed("seed");
    let (b, log) = bench.subject(false);
    bench.run(b.copy_clipboard(clip));
    rows.push(("copy_clipboard", bench.row(&b, &log, clip)));
    let (b, log) = bench.subject(false);
    bench.run(b.cut_clipboard(clip, true));
    rows.push(("cut_clipboard", bench.row(&b, &log, clip)));
    bench.seed("seed");
    let (b, log) = bench.subject(false);
    bench.run(b.cut_clipboard(clip, false));
    rows.push(("cut_clipboard not editable", bench.row(&b, &log, clip)));
    bench.seed("seed");
    let (b, log) = bench.subject(false);
    bench.run(b.paste_clipboard(clip, None, true));
    rows.push(("paste_clipboard", bench.row(&b, &log, clip)));
    bench.seed("seed");
    let (b, log) = bench.subject(false);
    bench.run(b.paste_clipboard(clip, Some(b.iter_at_offset(11).unwrap()), true));
    rows.push(("paste_clipboard override", bench.row(&b, &log, clip)));
    bench.seed("seed");
    let (b, log) = bench.subject(false);
    bench.run(b.paste_clipboard(clip, None, false));
    rows.push(("paste_clipboard not editable", bench.row(&b, &log, clip)));
    bench.seed("seed");
    let (b, log) = bench.subject(true);
    bench.run(b.paste_clipboard(clip, None, true));
    rows.push((
        "paste_clipboard reentrant paste-done",
        bench.row(&b, &log, clip),
    ));
    bench.run(clip.clear());
    bench.seed("");
    let (b, log) = bench.subject(false);
    bench.run(b.paste_clipboard(clip, None, true));
    rows.push(("paste_clipboard empty", bench.row(&b, &log, clip)));
    rows
}

fn sweep_clipboard(title: &'static str, orphan: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 1);
        let scene = Scene::open();
        let anchor = Label::new("anchor");
        let _placed = scene.place(&OwnedWidget::new(anchor.clone()), Phase::Mapped);
        let get = |name| {
            anchor
                .widget()
                .get_clipboard(SelectionTarget::new(name).unwrap())
                .unwrap()
        };
        let bench = Bench {
            scene: &scene,
            orphan,
            clipboard: get("CLIPBOARD"),
            primary: get("PRIMARY"),
        };
        let mut sweep = Sweep::new(title);
        let got = rows(&bench);
        let probe: Vec<_> = table.rows().collect();
        assert_eq!(probe.len(), got.len(), "one row per probe row");
        for ((key, want), (name, got)) in probe.into_iter().zip(got) {
            assert_eq!(key, name, "row order");
            sweep.check(name, "mapped", got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn text_buffer_clipboard_members_copy_cut_and_paste_like_gtk() {
    sweep_clipboard("buffer clipboard", false);
}

#[test]
fn text_buffer_clipboard_members_work_on_a_buffer_orphaned_by_its_view() {
    sweep_clipboard("orphaned buffer clipboard", true);
}
