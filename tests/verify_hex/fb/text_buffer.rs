//! Module: hex_toolkit.tests.verify_hex.fb.text_buffer
//! Purpose: Verify user-action identities on committed TextBuffer changes, automatic action
//! leases under reentrant close/reopen and deep nesting, and bounded char-find reports.
//! Created: 2026-12-02
//! Architecture: Committed-change and user-action observers record identities; interactive
//! edits run automatic actions while callbacks end, reopen or nest user actions.

use hex_toolkit::text_buffer::{MAX_AUTOMATIC_USER_ACTIONS, TextUserActionKind};
use hex_toolkit::{TextBuffer, TextBufferError};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[test]
fn committed_changes_carry_the_exact_open_user_action_identity() {
    let buffer = TextBuffer::new();
    let actions = Rc::new(RefCell::new(Vec::new()));
    let sink = actions.clone();
    buffer.connect_user_action(move |event| sink.borrow_mut().push((event.kind, event.action)));
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    buffer.connect_committed(move |change| sink.borrow_mut().push(change.user_action));
    buffer.insert_at_cursor("outside").unwrap();
    let outside = changes.borrow().len();
    assert!(outside >= 1);
    assert!(
        changes.borrow().iter().all(Option::is_none),
        "no open action, no identity"
    );
    buffer.begin_user_action();
    buffer.begin_user_action();
    buffer.insert(buffer.start_iter(), "a").unwrap();
    buffer.end_user_action().unwrap();
    buffer.insert(buffer.start_iter(), "b").unwrap();
    buffer.end_user_action().unwrap();
    let first = actions.borrow()[0].1;
    assert_eq!(
        *actions.borrow(),
        [
            (TextUserActionKind::Began, first),
            (TextUserActionKind::Ended, first)
        ],
        "only the outer boundary emits, with one identity"
    );
    assert!(
        changes.borrow()[outside..]
            .iter()
            .all(|id| *id == Some(first)),
        "nested edits belong to the outer action: {:?}",
        changes.borrow()
    );
    let edits = changes.borrow().len();
    buffer
        .insert_interactive(buffer.start_iter(), "c", true)
        .unwrap();
    let second = actions.borrow()[2].1;
    assert_ne!(second, first, "every outer action gets a new identity");
    assert!(
        changes.borrow()[edits..]
            .iter()
            .all(|id| *id == Some(second))
    );
    assert_eq!(
        buffer.end_user_action(),
        Err(TextBufferError::UnbalancedUserAction)
    );
    buffer.insert_at_cursor("d").unwrap();
    assert_eq!(
        changes.borrow().last(),
        Some(&None),
        "closed actions are not reused"
    );
}

#[test]
fn a_callback_that_closes_and_reopens_the_automatic_action_keeps_its_own_open_action() {
    let buffer = TextBuffer::new();
    let weak = buffer.downgrade();
    let armed = Rc::new(Cell::new(true));
    let gate = armed.clone();
    buffer.connect_committed(move |_| {
        if let (true, Some(buffer)) = (gate.replace(false), weak.upgrade()) {
            buffer.end_user_action().unwrap();
            buffer.begin_user_action();
        }
    });
    let ended = Rc::new(Cell::new(0));
    let sink = ended.clone();
    buffer.connect_user_action(move |event| {
        if event.kind == TextUserActionKind::Ended {
            sink.set(sink.get() + 1);
        }
    });
    assert!(
        buffer
            .insert_interactive(buffer.start_iter(), "x", true)
            .unwrap()
    );
    assert_eq!(
        buffer.user_action_depth(),
        1,
        "the reopened action (ABA) is not closed by the automatic end"
    );
    assert_eq!(ended.get(), 1);
    buffer.end_user_action().unwrap();
    assert_eq!(
        buffer.automatic_action_leases().0,
        0,
        "the lease slot was released"
    );

    buffer.begin_user_action();
    let weak = buffer.downgrade();
    let armed = Rc::new(Cell::new(true));
    let gate = armed.clone();
    buffer.connect_committed(move |_| {
        if let (true, Some(buffer)) = (gate.replace(false), weak.upgrade()) {
            buffer.end_user_action().unwrap();
        }
    });
    buffer
        .insert_interactive(buffer.start_iter(), "y", true)
        .unwrap();
    assert_eq!(
        buffer.user_action_depth(),
        1,
        "the caller's enclosing action survives a callback closing the inner level"
    );
    buffer.end_user_action().unwrap();
}

#[test]
fn balanced_deeper_nesting_keeps_the_lease_and_slots_are_bounded_and_reused() {
    let buffer = TextBuffer::new();
    let weak = buffer.downgrade();
    buffer.connect_committed(move |_| {
        if let Some(buffer) = weak.upgrade() {
            buffer.begin_user_action();
            buffer.end_user_action().unwrap();
        }
    });
    buffer
        .insert_interactive(buffer.start_iter(), "x", true)
        .unwrap();
    assert_eq!(
        buffer.user_action_depth(),
        0,
        "balanced nesting is closed normally"
    );
    for _ in 0..5 {
        buffer
            .insert_interactive(buffer.start_iter(), "y", true)
            .unwrap();
    }
    assert_eq!(buffer.automatic_action_leases(), (0, 1), "one slot reused");

    let deep = TextBuffer::new();
    let weak = deep.downgrade();
    let depth = Rc::new(Cell::new(0usize));
    let refusal = Rc::new(RefCell::new(None));
    let (counter, sink) = (depth.clone(), refusal.clone());
    deep.connect_committed(move |_| {
        let Some(buffer) = weak.upgrade() else { return };
        if counter.get() > MAX_AUTOMATIC_USER_ACTIONS {
            return;
        }
        counter.set(counter.get() + 1);
        if let Err(error) = buffer.insert_interactive(buffer.start_iter(), "z", true) {
            *sink.borrow_mut() = Some(error);
        }
    });
    deep.insert_interactive(deep.start_iter(), "z", true)
        .unwrap();
    assert_eq!(
        *refusal.borrow(),
        Some(TextBufferError::AutomaticActionLimit),
        "the 65th nested automatic action is refused before it begins"
    );
    assert_eq!(deep.text().chars().count(), MAX_AUTOMATIC_USER_ACTIONS);
    assert_eq!(deep.user_action_depth(), 0, "every admitted level closed");
    assert_eq!(
        deep.automatic_action_leases(),
        (0, MAX_AUTOMATIC_USER_ACTIONS)
    );
}

#[test]
fn char_find_reports_keep_the_last_query_call_count_and_the_provider_error() {
    let buffer = TextBuffer::new();
    buffer.set_text("ab1cd2").unwrap();
    let image = buffer.snapshot();
    let mut iter = buffer.start_iter();
    let report = iter
        .forward_find_char_report(&image, |c| Ok::<_, ()>(c.is_ascii_digit()), None)
        .unwrap();
    assert!(report.matched);
    assert_eq!(
        (report.start, report.last_queried, report.calls),
        (0, Some(2), 2)
    );
    assert_eq!(iter.offset(), 2, "GTK moves onto the matched character");
    let report = iter
        .forward_find_char_report(&image, |c| Ok::<_, ()>(c == 'q'), None)
        .unwrap();
    assert!(!report.matched);
    assert_eq!(
        report.calls, 3,
        "c, d and 2: the end position is never queried"
    );
    assert_eq!(iter.offset(), 6);
    let mut iter = buffer.start_iter();
    let mut seen = 0;
    let report = iter
        .forward_find_char_report(
            &image,
            |c| {
                seen += 1;
                if c == '1' {
                    Err("provider failed")
                } else {
                    Ok(false)
                }
            },
            None,
        )
        .unwrap();
    assert_eq!(report.error, Some("provider failed"));
    assert_eq!((report.calls, report.last_queried, seen), (2, Some(2), 2));
    assert_eq!(
        iter.offset(),
        0,
        "an error leaves the iterator at its start"
    );
    let mut back = image.iter_at_offset(6).unwrap();
    let limit = image.iter_at_offset(4).unwrap();
    let report = back
        .backward_find_char_report(&image, |_| Ok::<_, ()>(false), Some(limit))
        .unwrap();
    assert_eq!(
        (report.calls, back.offset()),
        (2, 4),
        "the limit is eligible"
    );
    let mut at_limit = limit;
    let report = at_limit
        .forward_find_char_report(&image, |_| Ok::<_, ()>(true), Some(limit))
        .unwrap();
    assert_eq!(
        (report.calls, report.matched),
        (0, false),
        "empty range queries nothing"
    );
    buffer.set_text("changed").unwrap();
    let mut stale = image.iter_at_offset(1).unwrap();
    assert!(
        stale
            .forward_find_char_report(&buffer.snapshot(), |_| Ok::<_, ()>(true), None)
            .is_err(),
        "an iterator of an older image is refused"
    );
    let mut old = image.iter_at_offset(1).unwrap();
    let report = old
        .forward_find_char_report(&image, |c| Ok::<_, ()>(c == 'd'), None)
        .unwrap();
    assert_eq!(
        report.position.offset(),
        4,
        "the retained old image stays searchable"
    );
}
