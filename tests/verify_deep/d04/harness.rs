//! Module: hex_toolkit.tests.verify_deep.d04.harness
//! Purpose: Share the TextBuffer signal recorder and small text helpers of the d04 text batch.
//! Created: 2026-11-17
//! Architecture: The recorder connects every buffer signal in both phases where they exist and
//! pushes "signal:detail" names into the fixture NameLog, so scenarios compare whole emission
//! sequences. Xvfb scenes reuse the d01 Scene (gtk_init, XTEST keys, bounded settling).

use crate::fixture::NameLog;
use hex_toolkit::text_buffer::{TextBufferOperation, TextBufferOperationKind};
use hex_toolkit::{TextBuffer, TextIter, TextMark, TextUserActionKind};

/// The iterator at a scalar offset of the live buffer.
pub fn at(buffer: &TextBuffer, offset: i64) -> TextIter {
    buffer.iter_at_offset(offset).expect("offset inside buffer")
}

pub fn offset_of(buffer: &TextBuffer, mark: &TextMark) -> usize {
    buffer
        .iter_at_mark_object(mark)
        .expect("live mark")
        .offset()
}

/// "insert-text:abc@3", "delete-range:1-4", "apply-tag:0-2" and so on, from either phase.
pub fn describe_operation(operation: &TextBufferOperation) -> String {
    match &operation.kind {
        TextBufferOperationKind::InsertText { text, position } => {
            format!("insert-text:{text}@{}", position.offset())
        }
        TextBufferOperationKind::DeleteRange { start, end } => {
            format!("delete-range:{}-{}", start.offset(), end.offset())
        }
        TextBufferOperationKind::ApplyTag { start, end, .. } => {
            format!("apply-tag:{}-{}", start.offset(), end.offset())
        }
        TextBufferOperationKind::RemoveTag { start, end, .. } => {
            format!("remove-tag:{}-{}", start.offset(), end.offset())
        }
        TextBufferOperationKind::InsertChildAnchor { position, .. } => {
            format!("insert-child-anchor@{}", position.offset())
        }
        TextBufferOperationKind::InsertPixbuf { position, .. } => {
            format!("insert-pixbuf@{}", position.offset())
        }
    }
}

/// Which protected mark a notification names: "insert", "selection_bound" or the mark name.
fn mark_label(buffer: &TextBuffer, mark: &TextMark) -> String {
    if *mark == buffer.get_insert() {
        "insert".to_owned()
    } else if *mark == buffer.get_selection_bound() {
        "selection_bound".to_owned()
    } else {
        mark.get_name()
            .map_or_else(|| "anon".to_owned(), |name| name.to_string())
    }
}

/// Records every TextBuffer signal: operations in both phases (after ones end in "+after"),
/// changed, changed-after, modified-changed, mark-set, mark-deleted, user actions and notify.
pub fn record_buffer(buffer: &TextBuffer, log: &NameLog) {
    let sink = log.clone();
    buffer.connect_before_operation(move |operation| sink.push(&describe_operation(operation)));
    let sink = log.clone();
    buffer.connect_after_operation(move |operation| {
        sink.push(&format!("{}+after", describe_operation(operation)));
    });
    let sink = log.clone();
    buffer.connect_changed(move |_| sink.push("changed"));
    let sink = log.clone();
    buffer.connect_changed_after(move |_| sink.push("changed+after"));
    let sink = log.clone();
    buffer.connect_modified_changed(move |change| {
        sink.push(&format!("modified-changed:{}", change.after.modified()));
    });
    let sink = log.clone();
    let weak = buffer.downgrade();
    buffer.connect_mark_set(move |event| {
        let buffer = weak.upgrade().expect("buffer outlives emission");
        let offset = event.location.map_or(usize::MAX, TextIter::offset);
        sink.push(&format!(
            "mark-set:{}@{offset}",
            mark_label(&buffer, &event.mark)
        ));
    });
    let sink = log.clone();
    buffer.connect_mark_deleted(move |event| {
        let name = event.mark.get_name();
        sink.push(&format!(
            "mark-deleted:{}",
            name.as_deref().unwrap_or("anon")
        ));
    });
    let sink = log.clone();
    buffer.connect_user_action(move |event| {
        sink.push(match event.kind {
            TextUserActionKind::Began => "begin-user-action",
            TextUserActionKind::Ended => "end-user-action",
        });
    });
    let sink = log.clone();
    buffer.connect_property_notify(move |notification| {
        sink.push(&format!("notify::{}", notification.property.name()));
    });
}

/// The log names, then cleared.
pub fn take(log: &NameLog) -> Vec<String> {
    let names = log.names();
    log.clear();
    names
}
