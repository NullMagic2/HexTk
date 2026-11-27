//! Module: hex_toolkit.tests.verify_v08_text.buffer
//! Purpose: Verify TextBuffer editing, marks, iterators, tags and signal order against GTK 3.24.
//! Created: 2026-11-13
//! Architecture: Scenarios drive the public buffer API and record handler sequences through the
//! shared event log; expectations follow gtktextbuffer.c and gtktextiter.c semantics.

use crate::support::EventLog;
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_buffer::{TextBufferClass, TextBufferOperationKind, TextSearchFlags};
use hex_toolkit::{
    TextBuffer, TextBufferChangeKind, TextBufferError, TextChildAnchor, TextIter, TextMark,
    TextMarkGravity, TextTagProperties, TextUserActionKind,
};
use std::cell::Cell;
use std::rc::Rc;

const TWO_LINES: &str = "Hello\nWorld";
const MULTIBYTE_LINE: &str = "añb\r\nz";
const SEARCH_TEXT: &str = "one Two one two";

fn at(buffer: &TextBuffer, offset: i64) -> TextIter {
    buffer.iter_at_offset(offset).expect("offset inside buffer")
}

fn offset_of(buffer: &TextBuffer, mark: &TextMark) -> usize {
    buffer
        .iter_at_mark_object(mark)
        .expect("live mark")
        .offset()
}

fn record_buffer_signals(buffer: &TextBuffer, log: &EventLog) {
    let events = log.clone();
    buffer.connect_before_operation(move |operation| {
        events.push(match &operation.kind {
            TextBufferOperationKind::InsertText { text, .. } => format!("insert-text:{text}"),
            TextBufferOperationKind::DeleteRange { start, end } => {
                format!("delete-range:{}-{}", start.offset(), end.offset())
            }
            TextBufferOperationKind::ApplyTag { .. } => "apply-tag".to_owned(),
            TextBufferOperationKind::RemoveTag { .. } => "remove-tag".to_owned(),
            TextBufferOperationKind::InsertChildAnchor { .. } => "insert-child-anchor".to_owned(),
            TextBufferOperationKind::InsertPixbuf { .. } => "insert-pixbuf".to_owned(),
        });
    });
    let events = log.clone();
    buffer.connect_changed(move |_| events.push("changed"));
    let events = log.clone();
    buffer.connect_changed_after(move |_| events.push("changed-after"));
    let events = log.clone();
    buffer.connect_modified_changed(move |change| {
        events.push(format!("modified-changed:{}", change.after.modified()));
    });
    let events = log.clone();
    let weak = buffer.downgrade();
    buffer.connect_mark_set(move |event| {
        let buffer = weak.upgrade().expect("buffer outlives emission");
        let name = if event.mark == buffer.get_insert() {
            "insert"
        } else if event.mark == buffer.get_selection_bound() {
            "selection_bound"
        } else {
            "other"
        };
        events.push(format!("mark-set:{name}"));
    });
    let events = log.clone();
    buffer.connect_property_notify(move |notification| {
        events.push(format!("notify::{}", notification.property.name()));
    });
}

mod v08_buffer {
    use super::*;

    #[test]
    fn new_buffer_inserts_deletes_and_counts_lines() {
        let buffer = TextBuffer::new();
        assert_eq!(buffer.character_count(), 0);
        assert_eq!(buffer.line_count(), 1);
        assert!(!buffer.modified());
        assert!(!buffer.has_selection());
        let (start, end) = buffer.bounds();
        assert_eq!((start.offset(), end.offset()), (0, 0));
        assert_eq!(buffer.get_text(start, end, true).unwrap(), "");

        let end = buffer.insert(buffer.start_iter(), TWO_LINES).unwrap();
        assert_eq!(end.offset(), TWO_LINES.chars().count());
        assert_eq!(buffer.character_count(), 11);
        assert_eq!(buffer.line_count(), 2);
        assert!(buffer.modified(), "changed default handler sets modified");
        assert_eq!(buffer.iter_at_line(1).offset(), 6);
        assert_eq!(buffer.end_iter().offset(), 11);
        let (start, end) = buffer.bounds();
        assert_eq!(buffer.get_text(start, end, true).unwrap(), TWO_LINES);

        // Reversed endpoints are ordered, as gtk_text_buffer_delete does.
        let collapsed = buffer.delete(at(&buffer, 8), at(&buffer, 3)).unwrap();
        assert_eq!(collapsed.offset(), 3);
        assert_eq!(buffer.text(), "Helrld");
        assert_eq!(buffer.line_count(), 1);

        buffer.set_text("replaced").unwrap();
        assert_eq!(buffer.text(), "replaced");
        assert_eq!(
            buffer.cursor_position(),
            8,
            "right-gravity insert mark follows the text"
        );
        buffer.set_text("").unwrap();
        assert_eq!(buffer.character_count(), 0);
        assert_eq!(buffer.line_count(), 1);
    }

    #[test]
    fn empty_and_invalid_edits_change_nothing() {
        let buffer = TextBuffer::from_text(TWO_LINES).unwrap();
        let revision = buffer.revision();
        let log = EventLog::new();
        record_buffer_signals(&buffer, &log);
        let start = buffer.start_iter();
        assert_eq!(buffer.insert(start, "").unwrap(), start);
        assert_eq!(
            buffer
                .delete(at(&buffer, 4), at(&buffer, 4))
                .unwrap()
                .offset(),
            4
        );
        assert_eq!(buffer.revision(), revision);
        assert!(log.take().is_empty(), "empty edits emit nothing");

        assert_eq!(
            buffer.insert(start, "nul\0inside"),
            Err(TextBufferError::EmbeddedNul)
        );
        assert_eq!(
            buffer.iter_at_offset(-2),
            Err(TextBufferError::InvalidOffset)
        );
        assert_eq!(buffer.iter_at_offset(-1).unwrap().offset(), 11);
        assert_eq!(buffer.iter_at_offset(500).unwrap().offset(), 11);

        // Every text edit invalidates earlier iterators; a stale one is refused untouched.
        let stale = buffer.start_iter();
        buffer.insert(stale, ">").unwrap();
        log.take();
        assert_eq!(buffer.insert(stale, "x"), Err(TextBufferError::StaleIter));
        assert_eq!(
            buffer.delete(stale, buffer.end_iter()),
            Err(TextBufferError::StaleIter)
        );
        assert!(log.take().is_empty());
        assert_eq!(buffer.text(), ">Hello\nWorld");

        let other = TextBuffer::from_text(TWO_LINES).unwrap();
        assert_eq!(
            buffer.insert(other.start_iter(), "x"),
            Err(TextBufferError::ForeignHandle)
        );
    }

    #[test]
    fn insert_emits_insert_text_changed_modified_then_cursor_notify() {
        let buffer = TextBuffer::new();
        let log = EventLog::new();
        record_buffer_signals(&buffer, &log);
        let observed_modified = Rc::new(Cell::new(None));
        let seen = observed_modified.clone();
        let weak = buffer.downgrade();
        buffer.connect_changed_after(move |_| {
            seen.set(weak.upgrade().map(|buffer| buffer.modified()));
        });

        buffer.insert_at_cursor("abc").unwrap();
        // changed is RUN_LAST: its class handler sets modified before after-handlers run.
        assert_eq!(
            log.take(),
            [
                "insert-text:abc",
                "changed",
                "modified-changed:true",
                "changed-after",
                "notify::cursor-position",
            ]
        );
        assert_eq!(observed_modified.get(), Some(true));
        assert_eq!(buffer.cursor_position(), 3);

        // A second edit leaves modified alone, so no modified-changed.
        buffer.insert(buffer.start_iter(), "_").unwrap();
        assert_eq!(
            log.take(),
            [
                "insert-text:_",
                "changed",
                "changed-after",
                "notify::cursor-position"
            ]
        );
        assert_eq!(buffer.cursor_position(), 4, "insert mark has right gravity");

        buffer.set_modified(false);
        assert_eq!(log.take(), ["modified-changed:false"]);
        buffer.set_modified(false);
        assert!(log.take().is_empty(), "unchanged modified flag is silent");
    }

    #[test]
    fn select_range_and_delete_selection_follow_gtk_order() {
        let buffer = TextBuffer::from_text(TWO_LINES).unwrap();
        let log = EventLog::new();
        record_buffer_signals(&buffer, &log);

        buffer.select_range(at(&buffer, 5), at(&buffer, 1)).unwrap();
        assert_eq!(
            log.take(),
            [
                "mark-set:insert",
                "notify::has-selection",
                "notify::cursor-position",
                "mark-set:selection_bound",
            ]
        );
        assert!(buffer.has_selection());
        let bounds = buffer.get_selection_bounds();
        assert!(bounds.selected);
        assert_eq!((bounds.start.offset(), bounds.end.offset()), (1, 5));
        assert_eq!(buffer.cursor_position(), 5);

        assert!(buffer.delete_selection(true, true).unwrap());
        let events = log.take();
        let delete_at = events.iter().position(|event| event == "delete-range:1-5");
        let selection_at = events
            .iter()
            .position(|event| event == "notify::has-selection");
        let changed_at = events.iter().position(|event| event == "changed");
        assert!(
            delete_at < selection_at && selection_at < changed_at,
            "{events:?}"
        );
        assert_eq!(
            events.last().map(String::as_str),
            Some("notify::cursor-position")
        );
        assert!(!buffer.has_selection());
        assert_eq!(buffer.text(), "H\nWorld");
        assert!(
            !buffer.delete_selection(true, true).unwrap(),
            "no selection left"
        );

        buffer.place_cursor(at(&buffer, 2)).unwrap();
        assert_eq!(
            log.take(),
            [
                "mark-set:insert",
                "notify::cursor-position",
                "mark-set:selection_bound"
            ]
        );
    }

    #[test]
    fn stopped_insert_and_class_override_control_the_default_handler() {
        struct Uppercase;

        impl TextBufferClass for Uppercase {
            fn insert_text(
                &self,
                buffer: &TextBuffer,
                position: TextIter,
                text: &str,
            ) -> Result<TextIter, TextBufferError> {
                buffer.insert_default(position, &text.to_uppercase())
            }
        }

        let buffer = TextBuffer::new();
        let handler = buffer.connect_before_operation(|operation| {
            if let TextBufferOperationKind::InsertText { text, .. } = &operation.kind {
                if text.contains("block") {
                    operation.stop_emission();
                }
            }
        });
        let start = buffer.start_iter();
        assert_eq!(buffer.insert(start, "block me").unwrap(), start);
        assert_eq!(
            buffer.text(),
            "",
            "stopped emission skips the class handler"
        );

        buffer.set_class(Some(Rc::new(Uppercase)));
        buffer.insert(buffer.start_iter(), "quiet").unwrap();
        assert_eq!(buffer.text(), "QUIET");
        buffer.set_class(None);
        buffer.insert(buffer.end_iter(), " calm").unwrap();
        assert_eq!(buffer.text(), "QUIET calm");
        assert!(buffer.disconnect_before_operation(handler));
        assert!(!buffer.disconnect_before_operation(handler));
        buffer.insert(buffer.start_iter(), "block ").unwrap();
        assert_eq!(buffer.text(), "block QUIET calm");
    }

    #[test]
    fn changed_handler_may_edit_the_buffer_again() {
        let buffer = TextBuffer::new();
        let depth = Rc::new(Cell::new(0));
        let weak = buffer.downgrade();
        let nesting = depth.clone();
        buffer.connect_changed(move |change| {
            let TextBufferChangeKind::TextEdited { inserted, .. } = change.kind else {
                return;
            };
            if inserted == 0 || nesting.get() > 0 {
                return;
            }
            nesting.set(1);
            let buffer = weak.upgrade().unwrap();
            buffer.insert(buffer.end_iter(), "!").unwrap();
            nesting.set(0);
        });
        buffer.insert(buffer.start_iter(), "hi").unwrap();
        assert_eq!(buffer.text(), "hi!");
        assert_eq!(buffer.cursor_position(), 3);
        buffer.insert(buffer.start_iter(), "oh ").unwrap();
        assert_eq!(buffer.text(), "oh hi!!");
    }

    #[test]
    fn marks_follow_gravity_and_report_deletion() {
        let buffer = TextBuffer::from_text(TWO_LINES).unwrap();
        let left = buffer
            .create_mark_object(Some("left"), at(&buffer, 5), TextMarkGravity::Left)
            .unwrap();
        let right = buffer
            .create_mark_object(None, at(&buffer, 5), TextMarkGravity::Right)
            .unwrap();
        assert_eq!(left.get_name().as_deref(), Some("left"));
        assert!(left.get_left_gravity());
        assert!(!right.get_left_gravity());
        assert_eq!(right.get_name(), None);
        assert!(!left.get_deleted());
        assert!(left.get_buffer().unwrap().same_buffer(&buffer));
        assert_eq!(buffer.get_mark("left"), Some(left.clone()));

        buffer.insert(at(&buffer, 5), "XY").unwrap();
        assert_eq!(offset_of(&buffer, &left), 5);
        assert_eq!(offset_of(&buffer, &right), 7);

        buffer.delete(at(&buffer, 2), at(&buffer, 9)).unwrap();
        assert_eq!(
            offset_of(&buffer, &left),
            2,
            "marks inside a deletion collapse"
        );
        assert_eq!(offset_of(&buffer, &right), 2);

        // create_mark with an existing name moves that mark and keeps its gravity.
        let handle = left.admission().unwrap();
        let reused = buffer
            .create_mark(Some("left"), at(&buffer, 4), TextMarkGravity::Right)
            .unwrap();
        assert_eq!(reused, handle);
        assert!(left.get_left_gravity());
        assert_eq!(offset_of(&buffer, &left), 4);

        let deleted = EventLog::new();
        let events = deleted.clone();
        buffer.connect_mark_deleted(move |event| {
            events.push(format!(
                "{}@{}",
                event.mark.get_name().as_deref().unwrap_or("-"),
                event.placement.offset
            ));
        });
        buffer.delete_mark_by_name("left").unwrap();
        assert_eq!(deleted.take(), ["left@4"]);
        assert!(left.get_deleted());
        assert!(left.get_buffer().is_none());
        assert_eq!(
            left.get_name().as_deref(),
            Some("left"),
            "body stays readable"
        );
        assert_eq!(buffer.get_mark("left"), None);
        assert_eq!(buffer.delete_mark(handle), Err(TextBufferError::StaleMark));
        assert_eq!(
            buffer.delete_mark_by_name("left"),
            Err(TextBufferError::UnknownMarkName)
        );
        assert_eq!(
            buffer.delete_mark(buffer.insert_mark()),
            Err(TextBufferError::ProtectedMark)
        );

        // A deleted body may be re-added with a fresh identity.
        let readded = buffer.add_mark(&left, at(&buffer, 1)).unwrap();
        assert_ne!(readded, handle);
        assert_eq!(offset_of(&buffer, &left), 1);
        assert_eq!(
            buffer.add_mark(&left, at(&buffer, 1)),
            Err(TextBufferError::MarkAlreadyAttached)
        );
        let clash = TextMark::new(Some("left"), false);
        assert_eq!(
            buffer.add_mark(&clash, at(&buffer, 0)),
            Err(TextBufferError::DuplicateMarkName)
        );

        assert!(!left.get_visible());
        left.set_visible(true).unwrap();
        assert!(buffer.mark(readded).unwrap().visible);

        drop(buffer);
        assert!(
            left.get_deleted(),
            "marks outliving their buffer are deleted"
        );
        assert!(right.get_buffer().is_none());
    }

    #[test]
    fn user_actions_nest_and_only_outer_boundaries_emit() {
        let buffer = TextBuffer::new();
        let log = EventLog::new();
        let events = log.clone();
        buffer.connect_user_action(move |event| {
            events.push(match event.kind {
                TextUserActionKind::Began => "begin",
                TextUserActionKind::Ended => "end",
            });
        });
        buffer.begin_user_action();
        buffer.begin_user_action();
        assert_eq!(buffer.user_action_depth(), 2);
        buffer.insert(buffer.start_iter(), "a").unwrap();
        buffer.end_user_action().unwrap();
        assert_eq!(log.snapshot(), ["begin"]);
        buffer.end_user_action().unwrap();
        assert_eq!(log.take(), ["begin", "end"]);
        assert_eq!(
            buffer.end_user_action(),
            Err(TextBufferError::UnbalancedUserAction)
        );

        // Interactive operations wrap themselves in one user action.
        assert!(buffer.insert_interactive_at_cursor("b", true).unwrap());
        assert_eq!(log.take(), ["begin", "end"]);
        assert!(
            !buffer
                .insert_interactive(buffer.start_iter(), "c", false)
                .unwrap()
        );
        assert_eq!(buffer.text(), "ab");
        assert!(
            log.take().is_empty(),
            "refused insertion opens no user action"
        );
    }

    #[test]
    fn interactive_edits_respect_non_editable_tags() {
        let buffer = TextBuffer::from_text("abcdef").unwrap();
        let locked = buffer
            .create_tag(
                Some("locked"),
                TextTagProperties {
                    editable: Some(false),
                    ..TextTagProperties::default()
                },
            )
            .unwrap();
        let handle = locked.admission().unwrap();
        buffer
            .apply_tag(handle, at(&buffer, 2), at(&buffer, 4))
            .unwrap();
        let image = buffer.snapshot();
        assert!(!at(&buffer, 3).editable(true, &image).unwrap());
        assert!(at(&buffer, 1).editable(true, &image).unwrap());
        assert!(!buffer.can_insert(at(&buffer, 3), true).unwrap());
        assert!(
            buffer.can_insert(at(&buffer, 2), true).unwrap(),
            "start of tag is outside"
        );

        assert!(
            !buffer
                .insert_interactive(at(&buffer, 3), "X", true)
                .unwrap()
        );
        assert!(
            buffer
                .insert_interactive(at(&buffer, 1), "X", true)
                .unwrap()
        );
        assert_eq!(buffer.text(), "aXbcdef");

        // Only editable runs around the locked "cd" are removed.
        assert!(
            buffer
                .delete_interactive(buffer.start_iter(), buffer.end_iter(), true)
                .unwrap()
        );
        assert_eq!(buffer.text(), "cd");
        assert!(
            !buffer
                .delete_interactive(buffer.start_iter(), buffer.end_iter(), true)
                .unwrap()
        );

        // Plain deletion ignores editability.
        buffer
            .delete(buffer.start_iter(), buffer.end_iter())
            .unwrap();
        assert_eq!(buffer.text(), "");
    }

    #[test]
    fn backspace_deletes_one_cursor_cluster() {
        let buffer = TextBuffer::from_text("ab\r\nc").unwrap();
        assert!(buffer.backspace(at(&buffer, 4), true, true).unwrap());
        assert_eq!(buffer.text(), "abc", "CRLF goes together");
        assert!(!buffer.backspace(buffer.start_iter(), true, true).unwrap());
        assert!(buffer.backspace(buffer.end_iter(), false, true).unwrap());
        assert_eq!(buffer.text(), "ab");
    }

    #[test]
    fn iterators_navigate_lines_and_characters() {
        let buffer = TextBuffer::from_text(MULTIBYTE_LINE).unwrap();
        let image = buffer.snapshot();
        assert_eq!(buffer.line_count(), 2);
        let mut iter = image.iter_at_offset(2).unwrap();
        assert_eq!(iter.get_char(&image).unwrap(), 'b');
        assert_eq!(iter.get_line(&image).unwrap(), 0);
        assert_eq!(iter.get_line_offset(&image).unwrap(), 2);
        assert_eq!(
            iter.get_line_index(&image).unwrap(),
            3,
            "ñ is two UTF-8 bytes"
        );
        assert_eq!(
            iter.get_chars_in_line(&image).unwrap(),
            5,
            "delimiter included"
        );
        assert_eq!(iter.get_bytes_in_line(&image).unwrap(), 6);
        assert!(!iter.ends_line(&image).unwrap());
        assert!(iter.forward_char(&image).unwrap());
        assert!(iter.ends_line(&image).unwrap(), "CR starts the delimiter");

        assert!(iter.forward_line(&image).unwrap());
        assert_eq!(iter.offset(), 5);
        assert!(iter.starts_line(&image).unwrap());
        assert!(
            !iter.forward_line(&image).unwrap(),
            "last line moves to end"
        );
        assert!(iter.is_end(&image).unwrap());
        assert_eq!(iter.get_char(&image).unwrap(), '\0');
        assert!(!iter.forward_char(&image).unwrap());

        assert!(iter.backward_chars(&image, 3).unwrap());
        assert_eq!(iter.offset(), 3);
        assert!(
            iter.backward_chars(&image, 10).unwrap(),
            "clamped move to start"
        );
        assert!(iter.is_start(&image).unwrap());
        assert!(!iter.backward_char(&image).unwrap());

        iter.set_line(&image, 1).unwrap();
        assert_eq!(iter.offset(), 5);
        iter.set_line(&image, 99).unwrap();
        assert_eq!(iter.offset(), 5, "invalid lines select the last line start");
        iter.set_offset(&image, -1).unwrap();
        assert_eq!(iter.offset(), 6);
        iter.set_line(&image, 0).unwrap();
        iter.set_line_index(&image, 3).unwrap();
        assert_eq!(iter.offset(), 2);
        assert!(
            iter.set_line_index(&image, 2).is_err(),
            "inside a UTF-8 scalar"
        );
        iter.set_line_offset(&image, 1).unwrap();
        assert_eq!(iter.offset(), 1);
        assert!(iter.forward_to_line_end(&image).unwrap());
        assert_eq!(iter.offset(), 3);
        iter.forward_to_end(&image).unwrap();
        assert!(iter.is_end(&image).unwrap());

        let a = image.iter_at_offset(1).unwrap();
        let b = image.iter_at_offset(4).unwrap();
        assert_eq!(a.compare(b, &image).unwrap(), std::cmp::Ordering::Less);
        assert!(a.equal(a, &image).unwrap());
        assert!(
            image
                .iter_at_offset(2)
                .unwrap()
                .in_range(a, b, &image)
                .unwrap()
        );
        assert!(!b.in_range(a, b, &image).unwrap(), "range end is exclusive");
        let (mut first, mut second) = (b, a);
        first.order(&mut second, &image).unwrap();
        assert_eq!((first.offset(), second.offset()), (1, 4));
        assert_eq!(a.get_text(b, &image).unwrap(), "ñb\r");
        assert_eq!(
            b.get_text(a, &image).unwrap(),
            "ñb\r",
            "endpoints are ordered"
        );
    }

    #[test]
    fn search_and_find_char_honour_flags_and_limits() {
        let buffer = TextBuffer::from_text(SEARCH_TEXT).unwrap();
        let image = buffer.snapshot();
        let start = buffer.start_iter();
        let found = start
            .forward_search(&image, "two", TextSearchFlags::ALL, None)
            .unwrap()
            .unwrap();
        assert_eq!((found.start.offset(), found.end.offset()), (12, 15));
        let folded = start
            .forward_search(&image, "two", TextSearchFlags::CASE_INSENSITIVE, None)
            .unwrap()
            .unwrap();
        assert_eq!(folded.start.offset(), 4);
        let limit = image.iter_at_offset(10).unwrap();
        assert!(
            start
                .forward_search(&image, "two", TextSearchFlags::ALL, Some(limit))
                .unwrap()
                .is_none()
        );
        let back = buffer
            .end_iter()
            .backward_search(&image, "one", TextSearchFlags::ALL, None)
            .unwrap()
            .unwrap();
        assert_eq!(back.start.offset(), 8);
        assert!(
            start
                .forward_search(&image, "absent", TextSearchFlags::ALL, None)
                .unwrap()
                .is_none()
        );

        let mut iter = start;
        assert!(
            iter.forward_find_char(&image, |c| c.is_uppercase(), None)
                .unwrap()
        );
        assert_eq!(iter.offset(), 4);
        assert!(
            !iter
                .forward_find_char(&image, |c| c == 'z', Some(limit))
                .unwrap()
        );
        assert_eq!(iter.offset(), 10, "a failed search stops at the limit");
        assert!(iter.backward_find_char(&image, |c| c == ' ', None).unwrap());
        assert_eq!(iter.offset(), 7);
    }

    #[test]
    fn tags_apply_toggle_and_resolve_by_priority() {
        let buffer = TextBuffer::from_text("0123456789").unwrap();
        let low = buffer
            .create_tag(
                Some("low"),
                TextTagProperties {
                    font_weight: Some(400),
                    underline: Some(true),
                    ..TextTagProperties::default()
                },
            )
            .unwrap();
        let high = buffer
            .create_tag(
                Some("high"),
                TextTagProperties {
                    font_weight: Some(700),
                    ..TextTagProperties::default()
                },
            )
            .unwrap();
        assert_eq!((low.get_priority(), high.get_priority()), (0, 1));
        let (low_handle, high_handle) = (low.admission().unwrap(), high.admission().unwrap());

        let log = EventLog::new();
        record_buffer_signals(&buffer, &log);
        buffer
            .apply_tag_by_name("low", at(&buffer, 2), at(&buffer, 6))
            .unwrap();
        buffer
            .apply_tag(high_handle, at(&buffer, 4), at(&buffer, 8))
            .unwrap();
        assert_eq!(log.take(), ["apply-tag", "apply-tag"]);
        assert_eq!(
            buffer.apply_tag_by_name("missing", at(&buffer, 0), at(&buffer, 1)),
            Err(TextBufferError::UnknownTagName)
        );

        let image = buffer.snapshot();
        let iter = at(&buffer, 5);
        let tags: Vec<_> = iter
            .get_tags(&image)
            .unwrap()
            .iter()
            .map(|entry| entry.tag.name.as_deref().unwrap_or("").to_owned())
            .collect();
        assert_eq!(tags, ["low", "high"], "ascending priority");
        let effective = buffer.effective_properties(iter).unwrap();
        assert_eq!(effective.font_weight, Some(700));
        assert_eq!(effective.underline, Some(true));
        assert!(at(&buffer, 2).starts_tag(Some(low_handle), &image).unwrap());
        assert!(at(&buffer, 6).ends_tag(Some(low_handle), &image).unwrap());
        assert!(at(&buffer, 4).toggles_tag(None, &image).unwrap());
        assert!(!at(&buffer, 5).toggles_tag(None, &image).unwrap());
        assert!(!at(&buffer, 6).has_tag(low_handle, &image).unwrap());

        let mut cursor = buffer.start_iter();
        let mut toggles = Vec::new();
        while cursor.forward_to_tag_toggle(&image, None).unwrap() {
            toggles.push(cursor.offset());
        }
        assert_eq!(toggles, [2, 4, 6, 8]);
        assert!(cursor.is_end(&image).unwrap());
        assert!(
            cursor
                .backward_to_tag_toggle(&image, Some(low_handle))
                .unwrap()
        );
        assert_eq!(cursor.offset(), 6);

        // Raising low above high makes its weight win.
        low.set_priority(1).unwrap();
        assert_eq!((low.get_priority(), high.get_priority()), (1, 0));
        buffer.synchronize_tags();
        assert_eq!(
            buffer
                .effective_properties(at(&buffer, 5))
                .unwrap()
                .font_weight,
            Some(400)
        );

        buffer
            .remove_all_tags(at(&buffer, 3), at(&buffer, 7))
            .unwrap();
        assert_eq!(log.take(), ["remove-tag", "remove-tag"]);
        let image = buffer.snapshot();
        assert!(at(&buffer, 2).has_tag(low_handle, &image).unwrap());
        assert!(!at(&buffer, 5).has_tag(low_handle, &image).unwrap());
        assert!(at(&buffer, 7).has_tag(high_handle, &image).unwrap());

        let end = buffer
            .insert_with_tags_by_name(buffer.end_iter(), "ab", &["high"])
            .unwrap();
        let image = buffer.snapshot();
        assert_eq!(end.offset(), 12);
        assert!(at(&buffer, 10).has_tag(high_handle, &image).unwrap());

        // Removing a tag from the table purges its ranges from the buffer.
        buffer.tag_table().remove(high_handle).unwrap();
        buffer.synchronize_tags();
        assert!(
            at(&buffer, 7)
                .get_tags(&buffer.snapshot())
                .unwrap()
                .is_empty()
        );
        assert_eq!(high.get_priority(), 1, "removed tags keep the top priority");
    }

    #[test]
    fn invisible_text_is_skipped_by_visible_queries() {
        let buffer = TextBuffer::from_text("abcdef").unwrap();
        let hidden = buffer
            .create_tag(
                None,
                TextTagProperties {
                    invisible: Some(true),
                    ..TextTagProperties::default()
                },
            )
            .unwrap();
        buffer
            .apply_tag(hidden.admission().unwrap(), at(&buffer, 1), at(&buffer, 3))
            .unwrap();
        let (start, end) = buffer.bounds();
        assert_eq!(buffer.get_text(start, end, false).unwrap(), "adef");
        assert_eq!(buffer.get_text(start, end, true).unwrap(), "abcdef");
        let image = buffer.snapshot();
        let iter = at(&buffer, 4);
        assert_eq!(iter.get_visible_line_offset(&image).unwrap(), 2);
        assert_eq!(iter.get_line_offset(&image).unwrap(), 4);
    }

    #[test]
    fn child_anchors_and_images_occupy_one_replacement_character() {
        let buffer = TextBuffer::from_text("ab").unwrap();
        let fresh = TextChildAnchor::new();
        assert!(
            fresh.get_deleted(),
            "an anchor outside a buffer reports deleted"
        );
        assert!(fresh.get_widgets().is_empty());

        let log = EventLog::new();
        record_buffer_signals(&buffer, &log);
        buffer.insert_child_anchor(at(&buffer, 1), &fresh).unwrap();
        assert_eq!(log.take()[0], "insert-child-anchor");
        assert!(!fresh.get_deleted());
        assert!(fresh.get_buffer().unwrap().same_buffer(&buffer));
        assert_eq!(buffer.character_count(), 3);
        assert_eq!(buffer.iter_at_child_anchor(&fresh).unwrap().offset(), 1);
        let image = buffer.snapshot();
        let (start, end) = buffer.bounds();
        assert_eq!(start.get_slice(end, &image).unwrap(), "a\u{fffc}b");
        assert_eq!(
            start.get_text(end, &image).unwrap(),
            "ab",
            "get_text skips anchors"
        );
        assert!(at(&buffer, 1).get_child_anchor(&image).unwrap().is_some());
        assert!(at(&buffer, 0).get_child_anchor(&image).unwrap().is_none());
        assert_eq!(
            buffer.insert_child_anchor(buffer.start_iter(), &fresh),
            Err(TextBufferError::AnchorAlreadyUsed)
        );

        let created = buffer.create_child_anchor(buffer.end_iter()).unwrap();
        assert_eq!(buffer.iter_at_child_anchor(&created).unwrap().offset(), 3);

        buffer.delete(at(&buffer, 1), at(&buffer, 2)).unwrap();
        assert!(
            fresh.get_deleted(),
            "deleting its character deletes the anchor"
        );
        assert_eq!(
            buffer.iter_at_child_anchor(&fresh),
            Err(TextBufferError::UnknownChildAnchor)
        );
        drop(buffer);
        assert!(created.get_deleted());
    }

    #[test]
    fn insert_markup_tags_each_attribute_run() {
        let buffer = TextBuffer::from_text("[]").unwrap();
        let end = buffer
            .insert_markup(at(&buffer, 1), "<b>bold</b> plain")
            .unwrap();
        assert_eq!(buffer.text(), "[bold plain]");
        assert_eq!(end.offset(), 11);
        let image = buffer.snapshot();
        let bold = at(&buffer, 2).get_tags(&image).unwrap();
        assert_eq!(bold.len(), 1);
        let tag = buffer.tag_table().tag(bold[0].handle).unwrap();
        assert!(tag.name().is_none(), "markup tags are anonymous");
        assert!(matches!(
            tag.get_property("weight").unwrap(),
            TextTagValue::I32(700)
        ));
        assert!(matches!(
            tag.get_property("weight-set").unwrap(),
            TextTagValue::Bool(true)
        ));
        assert!(at(&buffer, 0).get_tags(&image).unwrap().is_empty());

        let before = buffer.text();
        assert!(
            buffer
                .insert_markup(buffer.start_iter(), "<b>open")
                .is_err()
        );
        assert_eq!(buffer.text(), before, "malformed markup inserts nothing");
    }
}
