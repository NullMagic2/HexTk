//! Module: hex_toolkit.tests.verify_hex.fb.editable
//! Purpose: Verify signed-count buffer construction and mutation, the attachment cap, model
//! identity and revisions, two-phase maximum-length changes and lazy acquisition reports.
//! Created: 2026-12-02
//! Architecture: Buffers and models are driven through the public editable API; reentrant
//! observers replace buffers or exhaust revisions between phases so the committed prefix of
//! each operation is separable from the refused remainder.

use hex_toolkit::editable::{
    EditableBuffer, EditableError, EditableModel, EditableOperation, EditableRevision,
    MAX_EDITABLE_ATTACHMENTS, MAX_EDITABLE_BYTES, select_scalar_prefix,
};
use hex_toolkit::entry::Entry;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[test]
fn signed_scalar_prefixes_select_all_none_or_the_first_scalars_and_stop_at_the_prefix() {
    let text = "aé\u{1F600}z";
    assert_eq!(select_scalar_prefix(text, -1), text, "negative selects all");
    assert_eq!(select_scalar_prefix(text, i32::MIN), text);
    assert_eq!(select_scalar_prefix(text, 0), "", "zero selects nothing");
    assert_eq!(select_scalar_prefix(text, 2), "aé", "scalars, not bytes");
    assert_eq!(select_scalar_prefix(text, 3), "aé\u{1F600}");
    assert_eq!(select_scalar_prefix(text, 4), text);
    assert_eq!(
        select_scalar_prefix(text, i32::MAX),
        text,
        "past the end is all"
    );
    assert_eq!(select_scalar_prefix("", 5), "");
    let owned = String::from("keep me");
    let prefix = select_scalar_prefix(&owned, 4);
    assert!(
        std::ptr::eq(prefix.as_ptr(), owned.as_ptr()),
        "the selection borrows the caller's text without copying"
    );
    drop(owned);
}

#[test]
fn counted_construction_skips_none_validates_only_the_selection_and_runs_no_observer() {
    let empty = EditableBuffer::new_counted(None, 5).unwrap();
    assert_eq!((empty.text(), empty.length()), (String::new(), 0));
    let none_negative = EditableBuffer::new_counted(None, -1).unwrap();
    assert_eq!(
        none_negative.length(),
        0,
        "None is skipped whatever the count"
    );
    let counted = EditableBuffer::new_counted(Some("hé\0llo"), 2).unwrap();
    assert_eq!(
        counted.text(),
        "hé",
        "the unselected NUL tail is never validated"
    );
    assert_eq!(
        EditableBuffer::new_counted(Some("hé\0llo"), -1).unwrap_err(),
        EditableError::EmbeddedNul,
        "a full selection with NUL is refused"
    );
    assert_eq!(
        EditableBuffer::new_counted(Some("abc"), 0).unwrap().text(),
        ""
    );
    let long = "x".repeat(MAX_EDITABLE_BYTES + 10);
    let clipped = EditableBuffer::new_counted(Some(&long), -1).unwrap();
    assert_eq!(
        clipped.byte_length(),
        MAX_EDITABLE_BYTES,
        "the old byte cap applies"
    );
    assert_eq!(
        EditableBuffer::new("a\0b").unwrap_err(),
        EditableError::EmbeddedNul,
        "the old constructor keeps its domain"
    );
    let model = EditableModel::new_with_buffer(&counted).unwrap();
    let seen = Rc::new(Cell::new(0));
    let sink = seen.clone();
    counted.connect_property_notify(move |_| sink.set(sink.get() + 1));
    assert_eq!(seen.get(), 0, "construction emitted nothing");
    assert_eq!(model.text(), "hé");
    drop(model);
    assert_eq!(
        counted.attachment_count(),
        0,
        "a dropped model releases its slot"
    );
}

#[test]
fn counted_insertion_and_replacement_pass_the_existing_gates_and_own_only_the_selection() {
    let buffer = EditableBuffer::new("abc").unwrap();
    let inserted = Rc::new(RefCell::new(Vec::new()));
    let sink = inserted.clone();
    buffer.connect_inserted_text(move |event| sink.borrow_mut().push(event.text.clone()));
    assert_eq!(buffer.insert_text_counted(1, "XYZ\0tail", 2).unwrap(), 2);
    assert_eq!(buffer.text(), "aXYbc");
    assert_eq!(buffer.insert_text_counted(0, "ignored", 0).unwrap(), 0);
    assert_eq!(
        buffer.insert_text_counted(0, "q\0", -1).unwrap_err(),
        EditableError::EmbeddedNul
    );
    buffer.set_max_length_clamped(7);
    assert_eq!(
        buffer.insert_text_counted(99, "12345", 4).unwrap(),
        2,
        "the maximum-length gate admits only the room left, at the clipped end"
    );
    assert_eq!(buffer.text(), "aXYbc12");
    assert_eq!(
        *inserted.borrow(),
        vec!["XY".to_owned(), "12".to_owned()],
        "observers see only admitted prefixes; an empty selection emits nothing"
    );
    let notified = Rc::new(RefCell::new(Vec::new()));
    let sink = notified.clone();
    buffer.connect_property_notify(move |property| sink.borrow_mut().push(*property));
    let report = buffer.set_text_counted("hello world", 9).unwrap();
    assert_eq!(
        report.requested, "hello wor",
        "only the selected text is retained"
    );
    assert_eq!((report.deleted, report.inserted), (7, 7));
    assert_eq!(buffer.text(), "hello w");
    assert_eq!(
        notified.borrow().len(),
        2,
        "text and length notify once each after both phases"
    );
    let refused = buffer.set_text_counted("bad\0", -1).unwrap_err();
    assert_eq!(refused, EditableError::EmbeddedNul);
    assert_eq!(
        buffer.text(),
        "hello w",
        "a refused selection changes nothing"
    );
    let model = EditableModel::new_with_buffer(&buffer).unwrap();
    drop(buffer);
    let buffer = model.peek_buffer().unwrap();
    assert_eq!(buffer.set_text_counted("zz", -1).unwrap().inserted, 2);
    assert_eq!(
        model.text(),
        "zz",
        "the model keeps the buffer alive and follows it"
    );
}

#[test]
fn a_buffer_admits_256_live_models_and_prunes_dropped_retired_or_detached_ones_first() {
    let buffer = EditableBuffer::new("shared").unwrap();
    let mut models: Vec<EditableModel> = (0..MAX_EDITABLE_ATTACHMENTS)
        .map(|_| EditableModel::new_with_buffer(&buffer).unwrap())
        .collect();
    assert_eq!(buffer.attachment_count(), MAX_EDITABLE_ATTACHMENTS);
    let extra = EditableModel::new_without_buffer();
    assert_eq!(
        EditableModel::new_with_buffer(&buffer).err(),
        Some(EditableError::AttachmentLimit)
    );
    assert_eq!(
        extra.set_buffer_optional(Some(&buffer)),
        Err(EditableError::AttachmentLimit)
    );
    let refusal = extra.take_refusal().expect("the refusal is retained");
    assert_eq!(refusal.operation, EditableOperation::BufferReplacement);
    assert!(
        extra.peek_buffer().is_none(),
        "the refused model stays unattached"
    );
    assert_eq!(
        buffer.insert_text(0, ">").unwrap(),
        1,
        "direct edits take no slot"
    );
    assert_eq!(buffer.attachment_count(), MAX_EDITABLE_ATTACHMENTS);
    drop(models.pop());
    extra.set_buffer_optional(Some(&buffer)).unwrap();
    assert_eq!(extra.text(), ">shared");
    let other = EditableBuffer::new("").unwrap();
    models[0].set_buffer_optional(Some(&other)).unwrap();
    let late = EditableModel::new_with_buffer(&buffer).unwrap();
    assert_eq!(buffer.attachment_count(), MAX_EDITABLE_ATTACHMENTS);
    assert_eq!(other.attachment_count(), 1);
    let entry = Entry::new_with_buffer(&other).unwrap();
    assert_eq!(other.attachment_count(), 2);
    entry.widget().destroy();
    assert_eq!(
        other.attachment_count(),
        1,
        "a destroyed entry's model is pruned"
    );
    drop(late);
}

#[test]
fn identity_is_sealed_per_model_and_revisions_follow_only_effective_state_changes() {
    let buffer = EditableBuffer::new("abc").unwrap();
    let first = EditableModel::new_with_buffer(&buffer).unwrap();
    let second = EditableModel::new_with_buffer(&buffer).unwrap();
    let start = first.identity();
    assert_ne!(
        start.owner,
        second.identity().owner,
        "owners are never shared"
    );
    assert_eq!(start.revision, EditableRevision::INITIAL);
    first.set_position(Some(0));
    first.set_editable(true);
    first.select_region(0, Some(0));
    assert_eq!(
        first.identity(),
        start,
        "effective no-ops keep the revision"
    );
    first.set_position(Some(2));
    let moved = first.identity().revision;
    assert_eq!(moved.value(), 1);
    first.set_editable(false);
    assert_eq!(
        first.identity().revision.value(),
        2,
        "editing policy counts"
    );
    first.set_max_length(10).unwrap();
    assert_eq!(
        first.identity().revision.value(),
        3,
        "maximum length counts"
    );
    second.insert_text(0, "zz").unwrap();
    assert!(
        first.identity().revision.value() > 3,
        "text and shifted endpoints relayed from the shared buffer count"
    );
    assert_eq!(
        first.identity().owner,
        start.owner,
        "the owner never changes"
    );
    let unchanged = second.identity();
    second.set_max_length(10).unwrap();
    assert_eq!(second.identity(), unchanged, "an equal limit is a no-op");
    let replacement = EditableBuffer::new(&buffer.text()).unwrap();
    replacement.set_max_length_clamped(10);
    second.replace_buffer_checked(Some(&replacement)).unwrap();
    assert_eq!(
        second.identity(),
        unchanged,
        "buffer identity is not model state: equal text keeps the revision"
    );
    let entry = Entry::new("").unwrap();
    let identity = entry.editable().identity();
    entry.widget().destroy();
    assert_eq!(entry.editable().identity().owner, identity.owner);
    assert_eq!(
        entry.editable().insert_text(0, "x").unwrap_err(),
        EditableError::Destroyed
    );
}

#[test]
fn exhausted_revisions_refuse_commits_before_publication_and_keep_typed_refusals() {
    let model = EditableModel::new("abc").unwrap();
    let changes = Rc::new(Cell::new(0));
    let sink = changes.clone();
    model.connect_change(move |_| sink.set(sink.get() + 1));
    assert_eq!(
        model.continue_revisions(EditableRevision::INITIAL),
        Ok(()),
        "an equal revision continues"
    );
    model
        .continue_revisions(EditableRevision::MAX)
        .expect("forward");
    assert_eq!(
        model.continue_revisions(EditableRevision::INITIAL),
        Err(EditableError::RevisionRegression)
    );
    model.set_position(Some(2));
    assert_eq!(
        model.get_position(),
        0,
        "the infallible setter changed nothing"
    );
    let refusal = model.take_refusal().expect("typed refusal retained");
    assert_eq!(refusal.operation, EditableOperation::Endpoints);
    assert_eq!(refusal.error, EditableError::RevisionExhausted);
    assert_eq!(refusal.identity.revision, EditableRevision::MAX);
    assert!(model.take_refusal().is_none(), "taking clears it");
    model.set_editable(false);
    assert!(model.get_editable());
    assert_eq!(
        model.take_refusal().unwrap().operation,
        EditableOperation::EditingPolicy
    );
    assert_eq!(
        model.insert_text(0, "x").unwrap_err(),
        EditableError::RevisionExhausted
    );
    assert_eq!(model.text(), "abc", "the edit never reached the buffer");
    assert_eq!(
        model.take_refusal().unwrap().operation,
        EditableOperation::Text
    );
    assert_eq!(changes.get(), 0, "no callback ran for any refused commit");
    model.set_position(Some(0));
    assert!(model.take_refusal().is_none(), "a no-op needs no revision");
    let buffer = model.peek_buffer().unwrap();
    buffer.insert_text(3, "d").unwrap();
    assert_eq!(
        buffer.text(),
        "abcd",
        "the shared buffer stays the authority"
    );
    assert_eq!(
        model.snapshot().text,
        "abc",
        "the exhausted model did not mirror it"
    );
    assert_eq!(
        model.take_refusal().unwrap().operation,
        EditableOperation::BufferMirror
    );
    let fresh = EditableModel::new("abc").unwrap();
    fresh
        .continue_revisions(EditableRevision::MAX)
        .expect("forward");
    let other = EditableBuffer::new("other").unwrap();
    assert_eq!(
        fresh.replace_buffer_checked(Some(&other)).err(),
        Some(EditableError::RevisionExhausted)
    );
    assert_eq!(
        other.attachment_count(),
        0,
        "a refused replacement takes no slot"
    );
    let equal = EditableBuffer::new("abc").unwrap();
    assert!(
        fresh.replace_buffer_checked(Some(&equal)).is_ok(),
        "an effectively equal replacement needs no revision"
    );
}

#[test]
fn signed_maximum_length_phases_keep_the_committed_deletion_when_the_policy_phase_refuses() {
    let model = EditableModel::new("abcdef").unwrap();
    let history = model.set_max_length_signed(-3).unwrap();
    assert_eq!(
        (history.limit, history.policy),
        (0, Ok(false)),
        "clamped equal"
    );
    let history = model.set_max_length_signed(i32::MAX).unwrap();
    assert_eq!(
        history.limit, 65_535,
        "GTK clamps to the unsigned-short cap"
    );
    assert_eq!(history.policy, Ok(true));
    assert_eq!(history.deleted, None);
    let history = model.set_max_length_signed(4).unwrap();
    let deleted = history.deleted.expect("truncation phase");
    assert_eq!((deleted.position, deleted.characters), (4, 2));
    assert_eq!((history.previous, history.policy), (65_535, Ok(true)));
    assert_eq!(
        (model.text(), model.get_max_length()),
        ("abcd".to_owned(), 4)
    );
    assert_eq!(history.ending, model.identity());

    let exhausted = EditableModel::new("abcdef").unwrap();
    let buffer = exhausted.peek_buffer().unwrap();
    let weak = exhausted.downgrade();
    let reentered = Rc::new(Cell::new(false));
    let flag = reentered.clone();
    buffer.connect_deleted_text(move |_| {
        if let Some(model) = weak.upgrade() {
            flag.set(true);
            model
                .continue_revisions(EditableRevision::MAX)
                .expect("forward");
        }
    });
    let history = exhausted.set_max_length_signed(2).unwrap();
    assert!(reentered.get());
    assert_eq!(history.deleted.map(|d| d.characters), Some(4));
    assert_eq!(history.policy, Err(EditableError::RevisionExhausted));
    assert_eq!(buffer.text(), "ab", "the committed deletion stays");
    assert_eq!(
        buffer.get_max_length(),
        0,
        "the refused policy was never assigned"
    );
    assert_eq!(history.ending.revision, EditableRevision::MAX);
    assert_eq!(
        exhausted.set_max_length(3),
        Err(EditableError::RevisionExhausted)
    );
}

#[test]
fn an_interrupted_limit_change_refuses_a_reassigned_or_reattached_buffer_for_its_second_phase() {
    let model = EditableModel::new("abcdef").unwrap();
    let original = model.peek_buffer().unwrap();
    let unrelated = EditableBuffer::new("unrelated text").unwrap();
    let weak = model.downgrade();
    let target = unrelated.clone();
    let once = Rc::new(Cell::new(true));
    let gate = once.clone();
    original.connect_deleted_text(move |_| {
        if let (true, Some(model)) = (gate.replace(false), weak.upgrade()) {
            model.set_buffer_optional(Some(&target)).unwrap();
        }
    });
    let history = model.set_max_length_signed(3).unwrap();
    assert_eq!(history.policy, Err(EditableError::AttachmentChanged));
    assert_eq!(original.text(), "abc", "phase one stays committed");
    assert_eq!(original.get_max_length(), 0);
    assert_eq!(
        unrelated.get_max_length(),
        0,
        "never applied to the new authority"
    );
    assert_eq!(model.text(), "unrelated text");
    assert_eq!(
        model.take_refusal().unwrap().operation,
        EditableOperation::MaximumLength
    );

    let aba = EditableModel::new("abcdef").unwrap();
    let buffer = aba.peek_buffer().unwrap();
    let generation = aba.attachment_generation();
    let weak = aba.downgrade();
    let same = buffer.clone();
    let once = Rc::new(Cell::new(true));
    buffer.connect_deleted_text(move |_| {
        if let (true, Some(model)) = (once.replace(false), weak.upgrade()) {
            model.set_buffer_optional(None).unwrap();
            model.set_buffer_optional(Some(&same)).unwrap();
        }
    });
    let history = aba.set_max_length_signed(2).unwrap();
    assert_eq!(
        aba.peek_buffer().as_ref(),
        Some(&buffer),
        "the same buffer is back"
    );
    assert!(aba.attachment_generation() > generation);
    assert_eq!(
        history.policy,
        Err(EditableError::AttachmentChanged),
        "ABA refused"
    );
    assert_eq!(buffer.get_max_length(), 0);

    let entry = Entry::new("").unwrap();
    entry.set_text("abcdef").unwrap();
    let editable = entry.editable();
    let widget = entry.widget();
    let buffer = editable.peek_buffer().unwrap();
    buffer.connect_deleted_text(move |_| widget.destroy());
    let history = editable.set_max_length_signed(2).unwrap();
    assert_eq!(history.policy, Err(EditableError::Destroyed));
    assert_eq!(buffer.text(), "ab");
    assert_eq!(
        editable.set_max_length_signed(1).unwrap_err(),
        EditableError::Destroyed
    );
}

#[test]
fn lazy_acquisition_reports_requested_owners_nested_cursor_acquisitions_and_the_ending() {
    let model = EditableModel::new_without_buffer();
    let report = model.acquire_buffer();
    let created = report.installed.clone().expect("lazily created");
    assert!(report.requested.is_none() && report.previous.is_none());
    assert_eq!(report.ending.as_ref(), Some(&created));
    assert_eq!(report.outcome, Ok(()));
    let again = model.acquire_buffer();
    assert!(
        again.installed.is_none(),
        "an existing buffer is not replaced"
    );
    assert_eq!(again.ending.as_ref(), Some(&created));
    assert_eq!(again.nested, 0);

    let explicit = EditableBuffer::new("next").unwrap();
    let report = model.set_buffer_reported(Some(&explicit));
    assert_eq!(report.requested.as_ref(), Some(&explicit));
    assert_eq!(report.previous.as_ref(), Some(&created));
    assert!(
        report.nested >= 1,
        "the cursor reset acquires the buffer again"
    );

    let hijack = EditableBuffer::new("hijack").unwrap();
    let weak = model.downgrade();
    let target = hijack.clone();
    let once = Rc::new(Cell::new(true));
    model.connect_buffer_replaced(move |change| {
        if change.current.is_none() && once.replace(false) {
            if let Some(model) = weak.upgrade() {
                model.replace_buffer(Some(&target));
            }
        }
    });
    let report = model.set_buffer_reported(None);
    assert!(report.requested.is_none(), "the original request was None");
    assert_eq!(report.previous.as_ref(), Some(&explicit));
    assert_eq!(
        report.ending.as_ref(),
        Some(&hijack),
        "the nonforcing ending shows the reentrant replacement"
    );
    assert_eq!(report.outcome, Ok(()));

    let entry = Entry::new("").unwrap();
    let editable = entry.editable();
    entry.widget().destroy();
    let report = editable.set_buffer_reported(Some(&explicit));
    assert_eq!(report.outcome, Err(EditableError::Destroyed));
    assert!(report.installed.is_none());
    assert!(
        report.ending.is_some(),
        "the destroyed entry keeps its private buffer"
    );
}
