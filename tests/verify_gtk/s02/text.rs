//! Module: hex_toolkit.tests.verify_gtk.s02.text
//! Purpose: Sweep the text leftovers against GTK 3.24: get_iter_at_child_anchor through the
//! anchor's and buffer's life, TextChildAnchor construction edges, TextIter assign through
//! edits and copy/free, and the TextView create_buffer class handler through the view's life.
//! Created: 2026-11-30
//! Architecture: probes/text3.out (V/probes/gtk3-s02/text3.c). GTK leaves the iterator where
//! it was when it refuses an anchor (it starts two characters in); HexTk's refusal prints that
//! same starting offset. Copy and free are Rust's Copy and drop of the TextIter value.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::im_context::ImMulticontext;
use hex_toolkit::text_buffer::{TextBuffer, TextChildAnchor, TextIter, TextMarkGravity};
use hex_toolkit::text_view::{TextView, TextViewClass, TextViewError};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/text3.out");
const KEY_FIELDS: usize = 2;
/// The probe's iterator before each get_iter_at_child_anchor: two characters in.
const START: usize = 2;

fn filled() -> TextBuffer {
    let buffer = TextBuffer::new();
    buffer.set_text("abcdef").unwrap();
    buffer
}

fn at(buffer: &TextBuffer, offset: i64) -> TextIter {
    buffer.iter_at_offset(offset).unwrap()
}

/// The anchor's offset, or the untouched starting offset when the buffer refuses it.
fn anchor_offset(buffer: &TextBuffer, anchor: &TextChildAnchor) -> String {
    buffer
        .iter_at_child_anchor(anchor)
        .map_or(START, TextIter::offset)
        .to_string()
}

fn deleted(anchor: &TextChildAnchor) -> i32 {
    i32::from(anchor.get_deleted())
}

#[test]
fn get_iter_at_child_anchor_follows_the_anchor_through_views_edits_and_deletion_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("get_iter_at_child_anchor");
        let row = |sweep: &mut Sweep, case: &str, got: String| {
            sweep.check(
                case,
                "anchor",
                got.as_str(),
                table.want(&format!("anchor|{case}")),
            );
        };
        let buffer = filled();
        let anchor = buffer.create_child_anchor(at(&buffer, 4)).unwrap();
        row(
            &mut sweep,
            "inserted",
            format!("{} {}", anchor_offset(&buffer, &anchor), deleted(&anchor)),
        );
        let view = TextView::new_with_buffer(buffer.clone()).unwrap();
        let placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
        row(
            &mut sweep,
            "viewed",
            format!("{} {}", anchor_offset(&buffer, &anchor), deleted(&anchor)),
        );
        drop(placed);
        row(
            &mut sweep,
            "view destroyed",
            format!("{} {}", anchor_offset(&buffer, &anchor), deleted(&anchor)),
        );
        let _ = buffer.insert_at_cursor("xy");
        row(
            &mut sweep,
            "after insert before",
            anchor_offset(&buffer, &anchor),
        );
        let start = buffer.iter_at_child_anchor(&anchor).unwrap();
        let end = at(&buffer, start.offset() as i64 + 1);
        buffer.delete(start, end).unwrap();
        row(
            &mut sweep,
            "deleted",
            format!("{} {}", anchor_offset(&buffer, &anchor), deleted(&anchor)),
        );
        let loose = TextChildAnchor::new();
        row(
            &mut sweep,
            "never inserted",
            anchor_offset(&filled(), &loose),
        );
        let released = filled();
        let kept = released.create_child_anchor(at(&released, 3)).unwrap();
        drop(released);
        row(
            &mut sweep,
            "buffer released",
            format!("{} {}", deleted(&kept), kept.get_widgets().len()),
        );
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK answers gtk_text_buffer_get_iter_at_child_anchor with an anchor of \\
            another buffer silently (an iterator at that anchor's offset in its own buffer); \\
            HexTk refuses the foreign anchor with UnknownChildAnchor (probe text3 anchor|foreign)"]
fn get_iter_at_child_anchor_answers_a_foreign_anchor_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let (buffer, other) = (filled(), filled());
    let theirs = other.create_child_anchor(at(&other, 1)).unwrap();
    assert_eq!(
        anchor_offset(&buffer, &theirs),
        table.want("anchor|foreign")
    );
}

#[test]
fn child_anchors_start_deleted_and_enter_only_one_buffer_once_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("TextChildAnchor construction");
    let (a, b) = (TextChildAnchor::new(), TextChildAnchor::new());
    let got = format!(
        "{} {} {}",
        deleted(&a),
        a.get_widgets().len(),
        if a.id() != b.id() { "distinct" } else { "same" }
    );
    sweep.check("fresh", "new", got.as_str(), table.want("anchor new|fresh"));
    let buffer = filled();
    let _ = buffer.insert_child_anchor(at(&buffer, 2), &a);
    let got = format!("{} {}", deleted(&a), buffer.character_count());
    sweep.check(
        "inserted",
        "new",
        got.as_str(),
        table.want("anchor new|inserted"),
    );
    let _ = buffer.insert_child_anchor(at(&buffer, 5), &a);
    let got = format!(
        "{} {}",
        buffer.character_count(),
        anchor_offset(&buffer, &a)
    );
    sweep.check(
        "inserted twice",
        "new",
        got.as_str(),
        table.want("anchor new|inserted twice"),
    );
    let other = filled();
    let _ = other.insert_child_anchor(at(&other, 1), &a);
    let got = format!(
        "{} {} {}",
        buffer.character_count(),
        other.character_count(),
        anchor_offset(&buffer, &a)
    );
    sweep.check(
        "other buffer",
        "new",
        got.as_str(),
        table.want("anchor new|other buffer"),
    );
    sweep.finish();
}

/// GTK reads a stale iterator's offset as 0 after its warning; HexTk refuses the stale
/// iterator (StaleIter, k04 misuse rule), so the copy keeps the stale position unread.
const STALE_ROW: &str = "refused";

#[test]
fn text_iter_assign_and_copies_keep_their_position_and_staleness_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("TextIter assign and free");
    let buffer = filled();
    let source = at(&buffer, 3);
    let mut target = buffer.start_iter();
    target.assign(source);
    let image = buffer.snapshot();
    let got = format!(
        "{} {}",
        target.get_offset(&image).unwrap(),
        i32::from(target == source)
    );
    sweep.check(
        "assign",
        "live",
        got.as_str(),
        table.want("iter|assign live"),
    );
    {
        // A copy freed at the end of its scope, as gtk_text_iter_copy then free.
        let copy = source;
        assert_eq!(copy, source);
    }
    let got = source.get_offset(&buffer.snapshot()).unwrap().to_string();
    sweep.check("free", "copy", got.as_str(), table.want("iter|free copy"));
    let nothing: Option<TextIter> = None;
    assert!(nothing.is_none());
    sweep.check("free", "null", "ok", table.want("iter|free null"));
    let mark = buffer
        .create_mark(Some("m"), source, TextMarkGravity::Right)
        .unwrap();
    let _ = buffer.move_mark(mark, source);
    target.assign(source);
    let got = target.get_offset(&buffer.snapshot()).unwrap().to_string();
    sweep.check(
        "assign",
        "after mark move",
        got.as_str(),
        table.want("iter|assign after mark move"),
    );
    let _ = buffer.insert_at_cursor("zz");
    target.assign(source);
    let got = target
        .get_offset(&buffer.snapshot())
        .map_or(STALE_ROW.to_owned(), |offset| offset.to_string());
    sweep.check("assign", "stale", got.as_str(), STALE_ROW);
    sweep.finish();
}

struct CountClass(Rc<Cell<u32>>);

impl TextViewClass for CountClass {
    fn create_buffer(&self, _view: &TextView) -> Result<TextBuffer, TextViewError> {
        self.0.set(self.0.get() + 1);
        Ok(TextBuffer::new())
    }
}

/// Terminal destroy: a destroyed view creates no buffer when asked again (GTK's disposed view
/// runs create_buffer a second time).
const DESTROYED_CREATE_ROW: &str = "1 1 1";

#[test]
fn create_buffer_class_handler_runs_at_construction_and_after_unset_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("TextView create_buffer");
        for phase in Phase::ALL {
            let count = Rc::new(Cell::new(0));
            let class = Rc::new(CountClass(count.clone()));
            let view = TextView::with_class(None, ImMulticontext::default().context(), class)
                .expect("a text view");
            let after_new = count.get();
            let _ = view.get_buffer();
            let after_get = count.get();
            let placed = scene.place(&OwnedWidget::new(view.clone()), phase);
            let _ = view.set_buffer(None);
            let _ = view.get_buffer();
            let got = format!("{after_new} {after_get} {}", count.get());
            let gtk = table.want(&format!("create|{}", phase.label()));
            // The probe's last column compares buffer pointers, which GTK may reuse; not compared.
            let mut want = gtk.rsplitn(2, ' ').nth(1).unwrap_or_default().to_owned();
            if phase == Phase::Destroyed {
                want = DESTROYED_CREATE_ROW.to_owned();
            }
            sweep.check("create_buffer", phase.label(), got, want);
            drop(placed);
        }
        sweep.finish();
    });
}
