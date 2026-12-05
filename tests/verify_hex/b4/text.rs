//! Module: hex_toolkit.tests.verify_hex.b4.text
//! Purpose: Verify visible-line motion boundaries against GTK 3.24.52, live and historical image
//! admission of visible motion and repositioning, and interactive edits whose user-action
//! begin callback changes the buffer.
//! Created: 2026-11-29
//! Architecture: The motion table is V/probes/hex4-b/visfwd.out (forward and backward visible
//! line motion from every offset of four buffers with invisible tags); each row is replayed
//! through TextIter::move_by against one immutable snapshot.

use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_buffer::{TextBufferSnapshot, TextIterMoveKind, TextIterPositionRequest};
use hex_toolkit::text_tag::TextTagProperties;
use hex_toolkit::{TextBuffer, TextBufferError, TextIter};
use std::cell::RefCell;
use std::rc::Rc;

fn hidden(text: &str, start: i64, end: i64) -> TextBuffer {
    let buffer = TextBuffer::from_text(text).unwrap();
    let tag = buffer
        .create_tag(
            Some("hide"),
            TextTagProperties {
                invisible: Some(true),
                ..TextTagProperties::default()
            },
        )
        .unwrap()
        .admission()
        .unwrap();
    let (first, last) = (
        buffer.iter_at_offset(start).unwrap(),
        buffer.iter_at_offset(end).unwrap(),
    );
    buffer.apply_tag(tag, first, last).unwrap();
    buffer
}

fn moved(image: &TextBufferSnapshot, from: i64, kind: TextIterMoveKind, count: i32) -> String {
    let mut position = image.iter_at_offset(from).unwrap();
    let returned = position.move_by(image, kind, count).unwrap();
    format!("{}/{}", position.offset(), u8::from(returned))
}

fn rows() -> Vec<(&'static str, i64, &'static str)> {
    vec![
        (
            "hidline",
            0,
            "f0=0/0 f1=7/1 f2=10/0 f99=10/0 f-1=0/0 f-2=0/0 f1000=10/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "hidline",
            1,
            "f0=1/0 f1=7/1 f2=10/0 f99=10/0 f-1=0/1 f-2=0/0 f1000=10/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "hidline",
            2,
            "f0=2/0 f1=7/1 f2=10/0 f99=10/0 f-1=0/1 f-2=0/0 f1000=10/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "hidline",
            3,
            "f0=3/0 f1=7/1 f2=10/0 f99=10/0 f-1=0/1 f-2=0/0 f1000=10/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "hidline",
            4,
            "f0=4/0 f1=7/1 f2=10/0 f99=10/0 f-1=0/1 f-2=0/0 f1000=10/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "hidline",
            5,
            "f0=5/0 f1=7/1 f2=10/0 f99=10/0 f-1=0/1 f-2=0/0 f1000=10/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "hidline",
            6,
            "f0=6/0 f1=7/1 f2=10/0 f99=10/0 f-1=0/1 f-2=0/0 f1000=10/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "hidline",
            7,
            "f0=7/0 f1=10/0 f2=10/0 f99=10/0 f-1=2/1 f-2=0/1 f1000=10/0 f-1000=0/0 b1=2/1 b2=0/1",
        ),
        (
            "hidline",
            8,
            "f0=8/0 f1=10/0 f2=10/0 f99=10/0 f-1=2/1 f-2=0/1 f1000=10/0 f-1000=0/0 b1=2/1 b2=0/1",
        ),
        (
            "hidline",
            9,
            "f0=9/0 f1=10/0 f2=10/0 f99=10/0 f-1=2/1 f-2=0/1 f1000=10/0 f-1000=0/0 b1=2/1 b2=0/1",
        ),
        (
            "hidline",
            10,
            "f0=10/0 f1=10/0 f2=10/0 f99=10/0 f-1=7/1 f-2=0/1 f1000=10/0 f-1000=0/0 b1=7/1 b2=0/1",
        ),
        (
            "prefix",
            0,
            "f0=0/0 f1=4/1 f2=7/1 f99=7/0 f-1=0/0 f-2=0/0 f1000=7/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "prefix",
            1,
            "f0=1/0 f1=4/1 f2=7/1 f99=7/0 f-1=0/1 f-2=0/0 f1000=7/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "prefix",
            2,
            "f0=2/0 f1=4/1 f2=7/1 f99=7/0 f-1=0/1 f-2=0/0 f1000=7/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "prefix",
            3,
            "f0=3/0 f1=6/1 f2=7/0 f99=7/0 f-1=0/1 f-2=0/0 f1000=7/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "prefix",
            4,
            "f0=4/0 f1=6/1 f2=7/0 f99=7/0 f-1=0/1 f-2=0/0 f1000=7/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "prefix",
            5,
            "f0=5/0 f1=6/1 f2=7/0 f99=7/0 f-1=0/1 f-2=0/0 f1000=7/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "prefix",
            6,
            "f0=6/0 f1=7/0 f2=7/0 f99=7/0 f-1=2/1 f-2=0/1 f1000=7/0 f-1000=0/0 b1=2/1 b2=0/1",
        ),
        (
            "prefix",
            7,
            "f0=7/0 f1=7/0 f2=7/0 f99=7/0 f-1=2/1 f-2=0/1 f1000=7/0 f-1000=0/0 b1=2/1 b2=0/1",
        ),
        (
            "allhidden",
            0,
            "f0=0/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/0 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "allhidden",
            1,
            "f0=1/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/0 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "allhidden",
            2,
            "f0=2/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/0 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "allhidden",
            3,
            "f0=3/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/0 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "allhidden",
            4,
            "f0=4/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/0 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "allhidden",
            5,
            "f0=5/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/0 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "tailhidden",
            0,
            "f0=0/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/0 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/0 b2=0/0",
        ),
        (
            "tailhidden",
            1,
            "f0=1/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/1 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "tailhidden",
            2,
            "f0=2/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/1 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "tailhidden",
            3,
            "f0=3/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/1 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "tailhidden",
            4,
            "f0=4/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/1 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
        (
            "tailhidden",
            5,
            "f0=5/0 f1=5/0 f2=5/0 f99=5/0 f-1=0/1 f-2=0/0 f1000=5/0 f-1000=0/0 b1=0/1 b2=0/0",
        ),
    ]
}

#[test]
fn visible_line_motion_boundaries_match_gtk_for_hidden_lines_prefixes_and_counts() {
    let buffers = [
        ("hidline", hidden("ab\nhid\ncd\n", 3, 7)),
        ("prefix", hidden("xy\n#z\nw", 3, 4)),
        ("allhidden", hidden("ab\ncd", 0, 5)),
        ("tailhidden", hidden("ab\ncd", 2, 5)),
    ];
    use TextIterMoveKind::{BackwardVisibleLines, ForwardVisibleLines};
    let counts = [
        ("0", 0),
        ("1", 1),
        ("2", 2),
        ("99", 99),
        ("-1", -1),
        ("-2", -2),
        ("1000", i32::MAX),
        ("-1000", i32::MIN + 1),
    ];
    for (tag, from, expected) in rows() {
        let image = buffers
            .iter()
            .find(|(name, _)| *name == tag)
            .unwrap()
            .1
            .snapshot();
        let mut seen: Vec<String> = counts
            .iter()
            .map(|(name, count)| {
                format!(
                    "f{name}={}",
                    moved(&image, from, ForwardVisibleLines, *count)
                )
            })
            .collect();
        for count in [1, 2] {
            seen.push(format!(
                "b{count}={}",
                moved(&image, from, BackwardVisibleLines, count)
            ));
        }
        assert_eq!(seen.join(" "), expected, "{tag} from {from}");
    }
}

#[test]
fn visible_motion_admits_only_its_own_image_and_historical_images_keep_their_invisibility() {
    let buffer = hidden("ab\nhid\ncd\n", 3, 7);
    let historical = buffer.snapshot();
    let position = historical.iter_at_offset(1).unwrap();
    buffer
        .insert(buffer.iter_at_offset(0).unwrap(), "Z")
        .unwrap();
    let live = buffer.snapshot();
    let mut stale = position;
    assert_eq!(
        stale.move_by(&live, TextIterMoveKind::ForwardVisibleLines, 1),
        Err(TextBufferError::StaleIter),
        "an iterator of an older text generation is refused by the live image"
    );
    assert_eq!(
        stale, position,
        "a refused move leaves the iterator untouched"
    );
    assert_eq!(
        stale.move_by(&historical, TextIterMoveKind::ForwardVisibleLines, 1),
        Ok(true),
        "the historical image still admits its own iterator"
    );
    assert_eq!(stale.offset(), 7);
    let other = TextBuffer::from_text("ab\nhid\ncd\n").unwrap();
    let mut foreign = other.snapshot().iter_at_offset(1).unwrap();
    assert!(matches!(
        foreign.move_by(&historical, TextIterMoveKind::ForwardVisibleLines, 1),
        Err(TextBufferError::ForeignHandle | TextBufferError::StaleIter)
    ));
    let table = buffer.tag_table();
    let tag = table.tag(table.lookup("hide").unwrap()).unwrap();
    tag.set_property("invisible", TextTagValue::Bool(false))
        .unwrap();
    let shown = buffer.snapshot();
    let mut on_shown = shown.iter_at_offset(2).unwrap();
    on_shown
        .move_by(&shown, TextIterMoveKind::ForwardVisibleLines, 1)
        .unwrap();
    assert_eq!(
        on_shown.offset(),
        4,
        "with the tag visible the next line starts at 4"
    );
    let mut on_live = live.iter_at_offset(2).unwrap();
    on_live
        .move_by(&live, TextIterMoveKind::ForwardVisibleLines, 1)
        .unwrap();
    assert_eq!(
        on_live.offset(),
        8,
        "the earlier image keeps the invisibility it was captured with"
    );
    let mut reposition = historical.iter_at_offset(0).unwrap();
    reposition.set_visible_line_offset(&historical, 1).unwrap();
    assert_eq!(reposition.offset(), 1);
    let mut refused = historical.iter_at_offset(0).unwrap();
    assert_eq!(
        refused.set_visible_line_offset(&shown, 1),
        Err(TextBufferError::StaleIter),
        "a historical iterator is not repositioned on the current image"
    );
    assert_eq!(
        historical
            .reposition_iter(
                historical.iter_at_offset(4).unwrap(),
                TextIterPositionRequest::VisibleLineOffset(1)
            )
            .map(TextIter::offset),
        Ok(7),
        "a hidden line keeps no visible scalar: the quota passes the whole hidden span"
    );
}

#[test]
fn interactive_edits_revalidate_after_a_mutating_begin_and_still_close_their_group() {
    let buffer = TextBuffer::from_text("abc").unwrap();
    let log = Rc::new(RefCell::new(Vec::new()));
    let (sink, editor) = (log.clone(), buffer.clone());
    buffer.connect_user_action(move |event| {
        sink.borrow_mut()
            .push(format!("{:?} {}", event.kind, editor.user_action_depth()));
        if format!("{:?}", event.kind) == "Began" && editor.text() == "abc" {
            editor
                .insert(editor.iter_at_offset(0).unwrap(), "X")
                .unwrap();
        }
    });
    let position = buffer.iter_at_offset(3).unwrap();
    let result = buffer.insert_interactive(position, "!", true);
    assert_eq!(
        result,
        Err(TextBufferError::StaleIter),
        "the position captured before the group is revalidated against the edited buffer"
    );
    assert_eq!(
        buffer.text(),
        "Xabc",
        "the begin callback's committed edit survives"
    );
    assert_eq!(
        buffer.user_action_depth(),
        0,
        "the group is closed after the failure"
    );
    assert_eq!(
        log.borrow().as_slice(),
        ["Began 1", "Ended 0"],
        "the outer boundary pair is delivered even though the staged edit failed"
    );
    log.borrow_mut().clear();
    let fresh = buffer.iter_at_offset(4).unwrap();
    assert_eq!(buffer.insert_interactive(fresh, "!", true), Ok(true));
    assert_eq!(buffer.text(), "Xabc!");
    assert_eq!(
        buffer.insert_interactive(buffer.iter_at_offset(0).unwrap(), "?", false),
        Ok(false),
        "a non-editable default refuses without opening a group"
    );
    assert_eq!(
        log.borrow().len(),
        2,
        "only the successful edit opened a group"
    );
    assert_eq!(
        buffer.insert_interactive(buffer.iter_at_offset(0).unwrap(), "a\0b", true),
        Err(TextBufferError::EmbeddedNul)
    );
    let deleted = buffer.delete_interactive(
        buffer.iter_at_offset(0).unwrap(),
        buffer.iter_at_offset(1).unwrap(),
        true,
    );
    assert_eq!(deleted, Ok(true));
    assert_eq!(buffer.text(), "abc!");
    let old = buffer.snapshot().iter_at_offset(1).unwrap();
    buffer.set_text("zz").unwrap();
    assert_eq!(
        buffer.delete_interactive(old, buffer.iter_at_offset(0).unwrap(), true),
        Err(TextBufferError::StaleIter),
        "a historical iterator never retargets onto the replaced text"
    );
    assert_eq!(buffer.text(), "zz");
}
