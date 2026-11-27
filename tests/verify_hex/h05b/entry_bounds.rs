//! Module: hex_toolkit.tests.verify_hex.h05b.entry_bounds
//! Purpose: Prove Entry boundary behaviour around histories: activation handlers that rebind or
//! destroy the bound Button, selection collapse by signed counts and caller direction, progress
//! and mask edge cases with reentrant callbacks, and clamped length limits on a shared buffer.
//! Created: 2026-11-24
//! Architecture: Hidden or shown Entries with typed callbacks recorded into one Log; values follow
//! gtkentry.c 3.24 and the HexTk terminal-destroy design.

use crate::hex_h05_support::Log;
use hex_toolkit::editable::{EditableBuffer, MAX_EDITABLE_CHARACTERS};
use hex_toolkit::entry::{
    Entry, EntryError, EntryInputPurpose, EntryMovementStep, EntryProgressChangeKind,
};
use hex_toolkit::widget::{Button, ButtonAction, WidgetError};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use std::cell::Cell;
use std::rc::Rc;

const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
const RTL: WidgetLayoutDirection = WidgetLayoutDirection::RightToLeft;

fn endpoints(entry: &Entry) -> (usize, usize) {
    let bounds = entry.editable().get_selection_bounds();
    (bounds.anchor, bounds.cursor)
}

fn activation_target(name: &'static str, log: &Log) -> Button {
    let button = Button::new(name);
    button.widget().show().unwrap();
    let sink = log.clone();
    button
        .connect_action(ButtonAction::Activate, move |_| sink.push(name))
        .unwrap();
    button
}

#[test]
fn activation_reads_the_bound_button_after_handlers_rebind_or_destroy_it() {
    let entry = Entry::new("go").unwrap();
    let log = Log::default();
    let first = activation_target("first", &log);
    let second = activation_target("second", &log);
    entry.set_activates_default(true);
    entry.set_activates_default(true);
    entry.bind_default_button(Some(&first)).unwrap();
    let weak = entry.downgrade();
    let rebind = second.clone();
    let rebinder = entry.connect_activate(move |_| {
        weak.upgrade()
            .unwrap()
            .bind_default_button(Some(&rebind))
            .unwrap();
    });
    entry.activate().unwrap();
    assert_eq!(
        log.take(),
        ["second"],
        "the default reads the binding after handlers"
    );
    assert!(entry.disconnect_activate(rebinder));

    let doomed = second.clone();
    let destroyer = entry.connect_activate(move |_| doomed.widget().destroy());
    assert_eq!(
        entry.activate(),
        Err(EntryError::Widget(WidgetError::Insensitive)),
        "a target destroyed by a handler is refused, never replaced"
    );
    assert!(log.names().is_empty());
    assert!(entry.disconnect_activate(destroyer));

    // A handler that clears the selector skips the default entirely.
    entry.bind_default_button(Some(&first)).unwrap();
    let weak = entry.downgrade();
    entry.connect_activate(move |_| weak.upgrade().unwrap().set_activates_default(false));
    entry.activate().unwrap();
    assert!(
        log.names().is_empty(),
        "the selector is read after handlers"
    );
    assert!(!entry.activates_default());
}

#[test]
fn nonextending_moves_collapse_selections_by_count_sign_and_caller_direction() {
    let entry = Entry::new("one two three").unwrap();
    entry.widget().show().unwrap();
    let cases = [
        (EntryMovementStep::LogicalPositions, -1, LTR, 2),
        (EntryMovementStep::LogicalPositions, 0, LTR, 6),
        (EntryMovementStep::LogicalPositions, 3, LTR, 6),
        (EntryMovementStep::Words, -1, LTR, 2),
        (EntryMovementStep::Words, 1, RTL, 2),
        (EntryMovementStep::Words, -1, RTL, 6),
        (EntryMovementStep::Words, 0, LTR, 6),
    ];
    for (step, count, direction, expected) in cases {
        entry.editable().select_region(6, Some(2));
        entry
            .move_cursor_action(step, count, false, direction)
            .unwrap();
        assert_eq!(
            endpoints(&entry),
            (expected, expected),
            "{step:?} count {count} {direction:?}"
        );
    }
    entry.editable().select_region(6, Some(2));
    entry
        .move_cursor_action(EntryMovementStep::LogicalPositions, 1, true, LTR)
        .unwrap();
    assert_eq!(endpoints(&entry), (6, 3), "extension moves only the cursor");
    entry.widget().destroy();
    assert_eq!(
        entry.move_cursor_action(EntryMovementStep::Words, 1, false, LTR),
        Err(EntryError::Widget(WidgetError::Destroyed))
    );
}

#[test]
fn progress_and_mask_edges_refuse_cleanly_and_reentrant_callbacks_nest() {
    let entry = Entry::new("pw").unwrap();
    assert_eq!(
        entry.advance_progress_frame(10),
        Err(EntryError::ProgressInactive)
    );
    assert_eq!(
        entry.set_progress_fraction(f64::NAN),
        Err(EntryError::InvalidProgressValue)
    );
    assert_eq!(
        entry.set_progress_pulse_step(f64::INFINITY),
        Err(EntryError::InvalidProgressValue)
    );
    entry.set_progress_fraction(7.0).unwrap();
    assert_eq!(entry.get_progress_fraction(), 1.0, "finite fractions clamp");
    let log = Log::default();
    let weak = entry.downgrade();
    let sink = log.clone();
    let nested = Rc::new(Cell::new(false));
    let once = nested.clone();
    entry.connect_progress_changed(move |change| {
        sink.push(format!("{:?}:{}", change.kind, change.after.fraction));
        if change.kind == EntryProgressChangeKind::Fraction && !once.replace(true) {
            weak.upgrade().unwrap().set_progress_fraction(0.25).unwrap();
        }
    });
    entry.set_progress_fraction(0.5).unwrap();
    assert_eq!(
        log.take(),
        ["Fraction:0.5", "Fraction:0.25"],
        "the nested commit is separate"
    );
    assert_eq!(entry.get_progress_fraction(), 0.25);
    entry.progress_pulse(100).unwrap();
    entry.advance_progress_frame(100).unwrap();
    assert_eq!(
        entry.advance_progress_frame(99),
        Err(EntryError::ProgressClockBackwards)
    );
    log.take();

    // Mask edges: resetting an unset mask is silent; an equal explicit character sets the flag.
    let sink = log.clone();
    entry.connect_invisible_character_changed(move |change| {
        sink.push(format!("mask:{:?}", change.kind))
    });
    entry.unset_invisible_char_with_default('#');
    assert!(log.names().is_empty(), "nothing explicit to reset");
    let current = entry.get_invisible_char();
    entry.set_invisible_char(current);
    assert_eq!(
        log.take(),
        ["mask:Explicit"],
        "an equal character changes only the flag"
    );
    entry.set_invisible_char(current);
    assert!(log.names().is_empty(), "an equal explicit write is silent");

    // Input policy: a reentrant callback commits its own change after the outer one.
    let weak = entry.downgrade();
    let sink = log.clone();
    entry.connect_input_policy_changed(move |change| {
        sink.push(format!("policy:{:?}", change.after.purpose));
        if change.after.purpose == EntryInputPurpose::Pin {
            weak.upgrade()
                .unwrap()
                .set_input_purpose(EntryInputPurpose::Digits);
        }
    });
    entry.set_input_purpose(EntryInputPurpose::Pin);
    assert_eq!(log.take(), ["policy:Pin", "policy:Digits"]);
    assert_eq!(entry.get_input_purpose(), EntryInputPurpose::Digits);
}

#[test]
fn entry_limits_clamp_signed_requests_and_shared_limits_skip_destroyed_peers() {
    let shared = EditableBuffer::new("abcdef").unwrap();
    let entry = Entry::new_with_buffer(&shared).unwrap();
    let peer = Entry::new_with_buffer(&shared).unwrap();
    let log = Log::default();
    for (name, target) in [("entry", &entry), ("peer", &peer)] {
        let sink = log.clone();
        target.connect_max_length_changed(move |change| {
            sink.push(format!(
                "{name}:{}->{}",
                change.before.max_length, change.after.max_length
            ))
        });
    }
    entry.set_max_length(-5).unwrap();
    assert!(
        log.names().is_empty(),
        "a negative limit clamps to the current zero"
    );
    entry.set_max_length(i32::MAX).unwrap();
    assert_eq!(entry.get_max_length().unwrap(), MAX_EDITABLE_CHARACTERS);
    assert_eq!(log.take(), ["entry:0->65535", "peer:0->65535"]);
    peer.set_max_length(4).unwrap();
    assert_eq!(
        shared.text(),
        "abcd",
        "excess is deleted before the limit is assigned"
    );
    assert_eq!(log.take(), ["entry:65535->4", "peer:65535->4"]);

    entry.widget().destroy();
    assert_eq!(
        log.take(),
        ["entry:4->0"],
        "dispose swaps in an unlimited buffer of its own"
    );
    peer.set_max_length(2).unwrap();
    assert_eq!(
        log.take(),
        ["peer:4->2"],
        "the destroyed entry receives nothing"
    );
    assert_eq!(
        entry.set_max_length(9),
        Err(EntryError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(shared.get_max_length(), 2);
}
