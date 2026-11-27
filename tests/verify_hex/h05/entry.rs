//! Module: hex_toolkit.tests.verify_hex.h05.entry
//! Purpose: Prove Entry composition, masking, paste and overwrite policy, display policy,
//! horizontal requests, progress, input policy and activation without a display.
//! Created: 2026-11-18
//! Architecture: Each scenario owns hidden Entry widgets and records widget notify names and
//! typed Entry callbacks into one Log; values follow gtkentry.c 3.24 property setters, and
//! callback order is asserted where GTK documents it.

use crate::hex_h05_support::Log;
use hex_toolkit::editable::{EditableError, MAX_EDITABLE_CHARACTERS};
use hex_toolkit::entry::{
    DEFAULT_ENTRY_PROGRESS_PULSE_STEP, DEFAULT_ENTRY_WIDTH, Entry, EntryCursorMovement,
    EntryDisplayChangeKind, EntryError, EntryHorizontalMetrics, EntryInputHints,
    EntryInputPolicyChangeKind, EntryInputPurpose, EntryInvisibleCharacterChangeKind,
    EntryPresentation, EntryProgressChangeKind, EntryProgressLayout, EntryProgressProperty,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::widget::{Button, ButtonAction, WidgetError};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use std::cell::Cell;
use std::rc::Rc;

const PASSWORD: &str = "p😀é";
const STAR: char = '*';
const BULLET: char = '\u{2022}';
const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

fn watch_notify(entry: &Entry, log: &Log) {
    let sink = log.clone();
    entry.widget().connect_notify(None, move |event| {
        sink.push(format!("notify::{}", event.name))
    });
}

#[test]
fn entry_text_wrapper_keeps_endpoints_for_equal_text_and_shares_its_editable() {
    let entry = Entry::new("keep").unwrap();
    let editable = entry.editable();
    editable.select_region(1, Some(3));
    let log = Log::default();
    let sink = log.clone();
    editable.connect_text_changed(move |snapshot| sink.push(format!("changed:{}", snapshot.text)));

    entry.set_text("keep").unwrap();
    assert!(log.take().is_empty(), "equal text is a no-op");
    let bounds = editable.get_selection_bounds();
    assert_eq!((bounds.anchor, bounds.cursor), (1, 3), "endpoints survive");

    entry.set_text("other").unwrap();
    assert_eq!(log.take(), ["changed:other"], "one coalesced changed");
    assert_eq!(entry.get_text().unwrap(), "other");
    assert_eq!(entry.text_length().unwrap(), 5);
    assert!(!editable.get_selection_bounds().selected);

    assert_eq!(
        entry.set_text("x\0y"),
        Err(EntryError::Editable(EditableError::EmbeddedNul))
    );
    assert_eq!(entry.get_text().unwrap(), "other");

    // The Entry, its editable and its widget are one live object.
    let weak = entry.downgrade();
    let widget = entry.widget();
    assert!(weak.upgrade().is_some());
    widget.destroy();
    assert!(widget.is_destroyed());
    assert!(
        entry.insert_at_cursor("z").is_err(),
        "destroyed entries refuse typing"
    );
    drop(entry);
    drop(editable);
    drop(widget);
    assert!(weak.upgrade().is_none());
}

#[test]
fn obscured_display_repeats_the_mask_per_scalar_and_mask_changes_follow_gtk_order() {
    let entry = Entry::new(PASSWORD).unwrap();
    let log = Log::default();
    watch_notify(&entry, &log);
    let sink = log.clone();
    entry.connect_visibility_changed(move |change| {
        sink.push(format!(
            "visibility:{}->{}",
            change.previous, change.current
        ));
    });
    let sink = log.clone();
    entry.connect_invisible_character_changed(move |change| {
        let kind = match change.kind {
            EntryInvisibleCharacterChangeKind::Explicit => "explicit",
            EntryInvisibleCharacterChangeKind::Character => "character",
        };
        sink.push(format!(
            "{kind}:{}->{}",
            change.before.explicitly_set, change.after.explicitly_set
        ));
    });

    assert!(entry.get_visibility());
    assert_eq!(entry.display_text(), PASSWORD);
    entry.set_visibility(false);
    assert_eq!(log.take(), ["notify::visibility", "visibility:true->false"]);
    let mask = entry.get_invisible_char();
    assert!(!entry.get_invisible_char_set());
    assert_eq!(
        entry.display_text(),
        mask.to_string().repeat(3),
        "one mask per scalar, not per byte"
    );
    assert_eq!(entry.get_text().unwrap(), PASSWORD, "cleartext is retained");
    entry.set_visibility(false);
    assert!(log.take().is_empty(), "unchanged visibility is silent");

    // Set: the explicit flag change is delivered before the character change.
    entry.set_invisible_char(STAR);
    assert_eq!(entry.display_text(), "***");
    assert!(entry.get_invisible_char_set());
    let names = log.take();
    assert_eq!(
        names,
        [
            "notify::invisible-char-set",
            "explicit:false->true",
            "character:true->true",
            "notify::invisible-char"
        ]
    );
    // A zero mask is a valid named setting that blanks the display.
    entry.set_invisible_char('\0');
    assert_eq!(entry.display_text(), "");
    assert_eq!(entry.text_length().unwrap(), 3);

    // Reset: the flag clears silently, the character change follows, then the flag change.
    log.take();
    entry.unset_invisible_char_with_default(BULLET);
    assert!(!entry.get_invisible_char_set());
    assert_eq!(entry.get_invisible_char(), BULLET);
    assert_eq!(
        log.take(),
        [
            "character:false->false",
            "notify::invisible-char",
            "notify::invisible-char-set",
            "explicit:true->false"
        ]
    );
    entry.unset_invisible_char_with_default(STAR);
    assert!(log.take().is_empty(), "resetting an unset mask is a no-op");
    assert_eq!(entry.get_invisible_char(), BULLET);

    // The direct presentation setter refuses NUL and control masks unchanged.
    for mask in ['\0', '\n', '\u{7f}'] {
        let refused = entry.set_presentation(EntryPresentation {
            text_visible: false,
            mask_character: mask,
        });
        assert_eq!(refused, Err(EntryError::InvalidMask));
    }
    assert_eq!(entry.get_invisible_char(), BULLET);
    entry.set_visibility(true);
    assert_eq!(entry.display_text(), PASSWORD);
}

#[test]
fn paste_truncation_and_overwrite_typing_follow_the_entry_policies() {
    let entry = Entry::new("[]").unwrap();
    entry.widget().show().unwrap();
    entry.editable().set_position(Some(1));
    entry.paste_text("one\ntwo\u{2028}x").unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "[one\ntwo\u{2028}x]",
        "truncate-multiline is false by default"
    );
    let log = Log::default();
    let sink = log.clone();
    entry.connect_truncate_multiline_changed(move |change| {
        sink.push(format!("truncate:{}", change.current));
    });
    entry.set_truncate_multiline(true);
    entry.set_truncate_multiline(true);
    assert_eq!(log.take(), ["truncate:true"], "changed-only policy");
    entry.set_text("[]").unwrap();
    entry.editable().set_position(Some(1));
    entry.paste_text("ab\u{2028}c\r\nlost").unwrap();
    assert_eq!(entry.get_text().unwrap(), "[ab\u{2028}c]", "U+2028 is kept");
    entry.editable().select_region(1, Some(5));
    entry.paste_text("Z\rY").unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "[Z]",
        "paste replaces the selection"
    );
    assert_eq!(entry.editable().get_position(), 2);

    // Overwrite typing removes one following cursor interval, never past the end.
    entry.set_text("abc").unwrap();
    entry.editable().set_position(Some(1));
    entry.set_overwrite_mode(true);
    entry.commit_text("XY").unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "aXYc",
        "one following scalar is replaced"
    );
    entry.editable().set_position(Some(4));
    entry.commit_text("!").unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "aXYc!",
        "at the end overwrite inserts"
    );
    entry.editable().select_region(0, Some(2));
    entry.commit_text("_").unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "_Yc!",
        "a selection is replaced instead"
    );
    assert_eq!(
        entry.commit_text_with_cursor_boundary("q", 99),
        Err(EntryError::InvalidCursorBoundary)
    );
    assert_eq!(entry.get_text().unwrap(), "_Yc!");

    // The run-last toggle reads the current mode; a handled hook suppresses the default.
    let suppress = Rc::new(Cell::new(true));
    let gate = suppress.clone();
    let sink = log.clone();
    entry.connect_toggle_overwrite(move |request| {
        sink.push(format!("toggle-request:{}", request.overwrite_mode));
        gate.get()
    });
    entry.toggle_overwrite().unwrap();
    assert!(entry.overwrite_mode(), "a handled request keeps the mode");
    suppress.set(false);
    entry.toggle_overwrite().unwrap();
    assert!(!entry.overwrite_mode());
    assert_eq!(log.take(), ["toggle-request:true", "toggle-request:true"]);
    entry.editable().set_editable(false);
    entry.toggle_overwrite().unwrap();
    assert!(
        entry.overwrite_mode(),
        "read-only entries still toggle overwrite"
    );
    assert_eq!(
        entry.commit_text("x"),
        Err(EntryError::Editable(EditableError::ReadOnly))
    );
}

#[test]
fn placeholder_alignment_and_width_selectors_commit_changed_only_display_policy() {
    let entry = Entry::new("").unwrap();
    let log = Log::default();
    watch_notify(&entry, &log);
    let sink = log.clone();
    entry.connect_display_changed(move |change| {
        let kind = match change.kind {
            EntryDisplayChangeKind::PlaceholderText => "placeholder",
            EntryDisplayChangeKind::Alignment => "xalign",
            EntryDisplayChangeKind::WidthChars => "width-chars",
            EntryDisplayChangeKind::MaxWidthChars => "max-width-chars",
            EntryDisplayChangeKind::HasFrame => "has-frame",
        };
        sink.push(format!("display:{kind}"));
    });
    let defaults = entry.display_policy();
    assert_eq!(defaults.placeholder_text, None);
    assert_eq!((defaults.width_chars, defaults.max_width_chars), (-1, -1));
    assert_eq!(defaults.xalign, 0.0);
    assert!(defaults.has_frame);

    entry.set_placeholder_text(Some("")).unwrap();
    assert_eq!(
        entry.placeholder_text(),
        Some(String::new()),
        "empty differs from None"
    );
    entry.set_placeholder_text(Some("")).unwrap();
    entry.set_placeholder_text(None).unwrap();
    assert_eq!(entry.placeholder_text(), None);
    assert_eq!(
        entry.set_placeholder_text(Some("a\0")),
        Err(EntryError::Editable(EditableError::EmbeddedNul))
    );
    assert_eq!(
        log.take(),
        [
            "notify::placeholder-text",
            "display:placeholder",
            "notify::placeholder-text",
            "display:placeholder"
        ]
    );
    assert_eq!(
        entry.get_text().unwrap(),
        "",
        "placeholders never edit text"
    );

    entry.set_alignment(1.5).unwrap();
    assert_eq!(entry.alignment(), 1.0, "finite alignment clamps");
    entry.set_alignment(-3.0).unwrap();
    assert_eq!(entry.alignment(), 0.0);
    assert_eq!(
        entry.set_alignment(f32::NAN),
        Err(EntryError::InvalidAlignment)
    );
    assert_eq!(
        entry.set_alignment(f32::INFINITY),
        Err(EntryError::InvalidAlignment)
    );
    entry.set_width_chars(-7);
    assert_eq!(
        entry.width_chars(),
        -7,
        "negative selectors are stored as given"
    );
    entry.set_max_width_chars(12);
    entry.set_max_width_chars(12);
    entry.set_has_frame(false);
    assert!(!entry.has_frame());
    assert_eq!(
        log.take(),
        [
            "notify::xalign",
            "display:xalign",
            "notify::xalign",
            "display:xalign",
            "notify::width-chars",
            "display:width-chars",
            "notify::max-width-chars",
            "display:max-width-chars",
            "notify::has-frame",
            "display:has-frame"
        ]
    );
}

#[test]
fn horizontal_request_ceils_character_metrics_then_applies_icons_and_selectors() {
    let entry = Entry::new("").unwrap();
    let metrics = EntryHorizontalMetrics {
        approximate_character_width: 7.2,
        approximate_digit_width: 8.01,
        icon_width: 0,
        spin_minimum: None,
    };
    let fallback = entry.horizontal_request(metrics).unwrap();
    assert_eq!(
        (fallback.minimum(), fallback.natural()),
        (DEFAULT_ENTRY_WIDTH, DEFAULT_ENTRY_WIDTH)
    );
    entry.set_width_chars(10);
    let sized = entry.horizontal_request(metrics).unwrap();
    assert_eq!(
        (sized.minimum(), sized.natural()),
        (90, 90),
        "ceil(8.01) = 9 per char"
    );
    entry.set_max_width_chars(20);
    let natural = entry.horizontal_request(metrics).unwrap();
    assert_eq!((natural.minimum(), natural.natural()), (90, 180));
    entry.set_max_width_chars(5);
    let raised = entry.horizontal_request(metrics).unwrap();
    assert_eq!(
        (raised.minimum(), raised.natural()),
        (90, 90),
        "the natural width never falls below the minimum"
    );
    let with_icons = entry
        .horizontal_request(EntryHorizontalMetrics {
            icon_width: 120,
            ..metrics
        })
        .unwrap();
    assert_eq!((with_icons.minimum(), with_icons.natural()), (120, 120));
    entry.set_width_chars(-1);
    let spin = entry
        .horizontal_request(EntryHorizontalMetrics {
            spin_minimum: Some(33),
            ..metrics
        })
        .unwrap();
    assert_eq!(
        spin.minimum(),
        33,
        "a spin minimum replaces the fallback width"
    );

    for invalid in [f64::NAN, -1.0, f64::INFINITY] {
        let refused = entry.horizontal_request(EntryHorizontalMetrics {
            approximate_character_width: invalid,
            ..metrics
        });
        assert_eq!(refused.err(), Some(EntryError::InvalidDisplayMetrics));
    }
    entry.set_width_chars(i32::MAX);
    assert_eq!(
        entry.horizontal_request(metrics).err(),
        Some(EntryError::DisplayRequestOverflow)
    );
}

#[test]
fn progress_fraction_and_pulse_step_clamp_and_announce_only_real_changes() {
    let entry = Entry::new("").unwrap();
    let log = Log::default();
    watch_notify(&entry, &log);
    let sink = log.clone();
    entry.connect_progress_changed(move |change| {
        let kind = match change.kind {
            EntryProgressChangeKind::Fraction => "fraction",
            EntryProgressChangeKind::PulseStep => "pulse-step",
            EntryProgressChangeKind::Pulse => "pulse",
            EntryProgressChangeKind::Frame => "frame",
        };
        let notified = match change.notified {
            Some(EntryProgressProperty::Fraction) => "+fraction",
            Some(EntryProgressProperty::PulseStep) => "+step",
            None => "",
        };
        sink.push(format!("progress:{kind}{notified}"));
    });
    assert_eq!(
        entry.get_progress_pulse_step(),
        DEFAULT_ENTRY_PROGRESS_PULSE_STEP
    );
    assert!(!entry.progress_snapshot().visible());

    entry.set_progress_fraction(1.7).unwrap();
    assert_eq!(entry.get_progress_fraction(), 1.0);
    entry.set_progress_fraction(1.0).unwrap();
    assert_eq!(
        entry.set_progress_fraction(f64::NAN),
        Err(EntryError::InvalidProgressValue)
    );
    entry.set_progress_pulse_step(-0.5).unwrap();
    assert_eq!(entry.get_progress_pulse_step(), 0.0);
    assert_eq!(
        entry.set_progress_pulse_step(f64::INFINITY),
        Err(EntryError::InvalidProgressValue)
    );
    entry.set_progress_pulse_step(0.25).unwrap();
    assert_eq!(
        log.take(),
        [
            "notify::progress-fraction",
            "progress:fraction+fraction",
            "notify::progress-pulse-step",
            "progress:pulse-step+step",
            "notify::progress-pulse-step",
            "progress:pulse-step+step"
        ]
    );

    // A pulse enters activity at zero and resets the fraction silently.
    entry.progress_pulse(NANOSECONDS_PER_SECOND).unwrap();
    let pulsing = entry.progress_snapshot();
    assert_eq!(pulsing.fraction, 0.0);
    let activity = pulsing.activity.expect("activity mode");
    assert_eq!((activity.position, activity.backward), (0.0, false));
    assert_eq!(log.take(), ["progress:pulse"]);
    assert_eq!(
        entry.progress_pulse(NANOSECONDS_PER_SECOND - 1),
        Err(EntryError::ProgressClockBackwards)
    );
    // Leaving activity always notifies, even for an equal fraction.
    entry.set_progress_fraction(0.0).unwrap();
    assert!(entry.progress_snapshot().activity.is_none());
    assert_eq!(
        log.take(),
        ["notify::progress-fraction", "progress:fraction+fraction"]
    );
    assert_eq!(
        entry.advance_progress_frame(2 * NANOSECONDS_PER_SECOND),
        Err(EntryError::ProgressInactive)
    );
}

#[test]
fn progress_frames_bounce_inside_the_track_and_geometry_follows_direction() {
    let entry = Entry::new("").unwrap();
    entry.set_progress_pulse_step(0.25).unwrap();
    let second = NANOSECONDS_PER_SECOND;
    entry.progress_pulse(second).unwrap();
    entry.progress_pulse(2 * second).unwrap();
    let activity = entry.progress_snapshot().activity.unwrap();
    assert_eq!(
        (activity.previous_pulse_ns, activity.latest_pulse_ns),
        (second, 2 * second)
    );
    // The first frame anchors the tracker; later frames move by step times elapsed pulses.
    entry.advance_progress_frame(2 * second).unwrap();
    assert_eq!(entry.progress_snapshot().activity.unwrap().position, 0.0);
    entry
        .advance_progress_frame(2 * second + second / 2)
        .unwrap();
    let moved = entry.progress_snapshot().activity.unwrap();
    // pulse interval 1 s, elapsed 1.5 s since the previous pulse: 0.25 * 0.5 / 1.5.
    assert!(
        (moved.position - 0.25 * 0.5 / 1.5).abs() < 1e-12,
        "{moved:?}"
    );
    for step in 1..=6 {
        let now = 2 * second + second / 2 + step * second / 4;
        entry.advance_progress_frame(now).unwrap();
    }
    let bounced = entry.progress_snapshot().activity.unwrap();
    assert!(
        bounced.position <= 0.75 && bounced.position >= 0.0,
        "{bounced:?}"
    );

    // Geometry: determinate widths round ties to even and grow from the right in RTL.
    let layout = |direction| EntryProgressLayout {
        allocation: PixelRect::new(10, 4, 101, 20).unwrap(),
        clip: PixelRect::new(10, 4, 101, 20).unwrap(),
        minimum_width: 1,
        direction,
    };
    entry.set_progress_fraction(0.125).unwrap();
    let ltr = entry
        .progress_snapshot()
        .geometry(layout(WidgetLayoutDirection::LeftToRight))
        .unwrap()
        .progress()
        .unwrap();
    // extra 100 * 0.125 = 12.5 rounds to 12 (even): width 13 from the left edge.
    assert_eq!(
        (ltr.x(), ltr.y(), ltr.width(), ltr.height()),
        (10, 4, 13, 20)
    );
    let rtl = entry
        .progress_snapshot()
        .geometry(layout(WidgetLayoutDirection::RightToLeft))
        .unwrap()
        .progress()
        .unwrap();
    assert_eq!((rtl.x(), rtl.width()), (10 + 101 - 13, 13));
    entry.set_progress_fraction(0.0).unwrap();
    let hidden = entry
        .progress_snapshot()
        .geometry(layout(WidgetLayoutDirection::LeftToRight))
        .unwrap();
    assert!(
        hidden.progress().is_none(),
        "zero fraction hides the gadget"
    );
    let huge = EntryProgressLayout {
        minimum_width: u32::MAX,
        ..layout(WidgetLayoutDirection::LeftToRight)
    };
    assert_eq!(
        entry.progress_snapshot().geometry(huge).err(),
        Some(EntryError::InvalidProgressGeometry)
    );
}

#[test]
fn input_purpose_hints_and_caps_lock_policy_validate_and_commit_changed_only() {
    let entry = Entry::new("text").unwrap();
    entry.editable().select_region(1, Some(3));
    let log = Log::default();
    watch_notify(&entry, &log);
    let sink = log.clone();
    entry.connect_input_policy_changed(move |change| {
        let kind = match change.kind {
            EntryInputPolicyChangeKind::Purpose => "purpose",
            EntryInputPolicyChangeKind::Hints => "hints",
            EntryInputPolicyChangeKind::CapsLockWarning => "caps",
        };
        sink.push(format!("policy:{kind}"));
    });
    let defaults = entry.input_policy_snapshot();
    assert_eq!(defaults.purpose, EntryInputPurpose::FreeForm);
    assert_eq!(defaults.hints, EntryInputHints::NONE);
    assert!(defaults.caps_lock_warning, "caps-lock warning defaults on");

    assert_eq!(
        EntryInputPurpose::from_raw(8).unwrap(),
        EntryInputPurpose::Password
    );
    assert_eq!(EntryInputPurpose::Terminal.raw(), 10);
    assert_eq!(
        EntryInputPurpose::from_raw(11),
        Err(EntryError::UnknownInputPurpose(11))
    );
    assert_eq!(
        EntryInputPurpose::from_raw(-1),
        Err(EntryError::UnknownInputPurpose(-1))
    );
    let contradictory = EntryInputHints::SPELLCHECK | EntryInputHints::NO_SPELLCHECK;
    assert_eq!(
        EntryInputHints::from_bits(contradictory.bits()).unwrap(),
        contradictory,
        "contradictory known hints are kept"
    );
    assert_eq!(
        EntryInputHints::from_bits(1 << 11 | 1),
        Err(EntryError::UnknownInputHints {
            bits: 1 << 11 | 1,
            unknown: 1 << 11
        })
    );
    assert_eq!(EntryInputHints::ALL_KNOWN.bits(), (1 << 11) - 1);

    entry.set_input_purpose(EntryInputPurpose::Pin);
    entry.set_input_purpose(EntryInputPurpose::Pin);
    entry.set_input_hints(contradictory);
    entry.set_caps_lock_warning(false);
    entry.set_caps_lock_warning(false);
    assert_eq!(
        log.take(),
        [
            "notify::input-purpose",
            "policy:purpose",
            "notify::input-hints",
            "policy:hints",
            "notify::caps-lock-warning",
            "policy:caps"
        ]
    );
    assert_eq!(entry.get_input_purpose(), EntryInputPurpose::Pin);
    assert!(
        entry
            .get_input_hints()
            .contains(EntryInputHints::SPELLCHECK)
    );
    assert!(!entry.get_caps_lock_warning());
    // Policy never touches text, endpoints or masking.
    assert_eq!(entry.get_text().unwrap(), "text");
    let bounds = entry.editable().get_selection_bounds();
    assert_eq!((bounds.anchor, bounds.cursor), (1, 3));
    assert!(entry.get_visibility());
}

#[test]
fn activation_runs_handlers_then_the_bound_button_unless_stopped_or_disabled() {
    let entry = Entry::new("go").unwrap();
    let button = Button::new("Default");
    let log = Log::default();
    let sink = log.clone();
    entry.connect_activate(move |activation| {
        sink.push(format!("activate:{}", activation.editable.text));
    });
    let sink = log.clone();
    entry.connect_activate_after(move |_| sink.push("activate-after"));
    let sink = log.clone();
    button
        .connect_action(ButtonAction::Activate, move |_| {
            sink.push("button-activate");
        })
        .unwrap();
    let sink = log.clone();
    entry.connect_activates_default_changed(move |change| {
        sink.push(format!("activates-default:{}", change.current));
    });

    // Default-false selector: activation alone never reaches the bound button.
    assert!(!entry.activates_default());
    entry.bind_default_button(Some(&button)).unwrap();
    entry.activate().unwrap();
    assert_eq!(log.take(), ["activate:go", "activate-after"]);

    entry.set_activates_default(true);
    entry.set_activates_default(true);
    entry.activate().unwrap();
    assert_eq!(
        log.take(),
        [
            "activates-default:true",
            "activate:go",
            "button-activate",
            "activate-after"
        ]
    );
    assert!(entry.default_button().is_some());
    assert!(
        !button.widget().has_container_parent(),
        "binding does not reparent"
    );

    // A stopping handler ends the emission before the default and after handlers.
    let weak = entry.downgrade();
    let stopper = entry.connect_activate(move |_| {
        weak.upgrade().unwrap().stop_activate();
    });
    entry.activate().unwrap();
    assert_eq!(log.take(), ["activate:go"]);
    assert!(entry.disconnect_activate(stopper));

    // An insensitive bound button refuses; a destroyed one cannot be bound.
    button.widget().set_sensitive(false).unwrap();
    assert!(entry.activate().is_err());
    assert_eq!(
        log.take(),
        ["activate:go", "activate-after"],
        "the refused default does not stop the after handlers"
    );
    button.widget().destroy();
    assert!(
        entry.activate().is_err(),
        "a destroyed target is never activated"
    );
    assert_eq!(log.take(), ["activate:go", "activate-after"]);
    assert_eq!(
        entry.bind_default_button(Some(&button)),
        Err(EntryError::Widget(WidgetError::Destroyed))
    );
    drop(button);
    assert!(entry.default_button().is_none(), "the binding is weak");
    entry.activate().unwrap();
    assert_eq!(log.take(), ["activate:go", "activate-after"]);
}

#[test]
fn logical_cursor_movement_extends_or_collapses_and_obscured_text_moves_per_scalar() {
    let entry = Entry::new("ab😀cd").unwrap();
    assert_eq!(
        entry.move_cursor(EntryCursorMovement::Forward, false),
        Err(EntryError::Widget(WidgetError::Hidden)),
        "user movement needs a visible entry"
    );
    entry.widget().show().unwrap();
    entry.editable().set_position(Some(1));
    entry
        .move_cursor(EntryCursorMovement::Forward, true)
        .unwrap();
    entry
        .move_cursor(EntryCursorMovement::Forward, true)
        .unwrap();
    let bounds = entry.editable().get_selection_bounds();
    assert_eq!((bounds.anchor, bounds.cursor), (1, 3), "the anchor is kept");
    entry
        .move_cursor(EntryCursorMovement::Backward, false)
        .unwrap();
    assert_eq!(
        entry.editable().get_position(),
        1,
        "collapse to the start edge"
    );
    assert!(!entry.editable().get_selection_bounds().selected);
    entry.move_cursor(EntryCursorMovement::End, true).unwrap();
    assert_eq!(
        entry.editable().get_selection_bounds().bounds.end,
        5,
        "the end is the scalar count"
    );
    entry
        .move_cursor(EntryCursorMovement::Start, false)
        .unwrap();
    entry
        .move_cursor(EntryCursorMovement::Backward, false)
        .unwrap();
    assert_eq!(
        entry.editable().get_position(),
        0,
        "movement clamps at the start"
    );
    entry.select_all().unwrap();
    assert_eq!(entry.editable().get_selection_bounds().bounds.end, 5);

    entry.set_visibility(false);
    entry.editable().set_position(Some(5));
    entry
        .move_cursor(EntryCursorMovement::Forward, false)
        .unwrap();
    assert_eq!(entry.editable().get_position(), 5);
    entry
        .move_cursor(EntryCursorMovement::Backward, false)
        .unwrap();
    assert_eq!(entry.editable().get_position(), 4);
    assert!(MAX_EDITABLE_CHARACTERS > entry.text_length().unwrap());
}

#[test]
fn clipboard_requests_capture_display_text_without_cleartext_for_obscured_entries() {
    let entry = Entry::new("secret").unwrap();
    let log = Log::default();
    let sink = log.clone();
    entry.connect_copy_clipboard(move |request| {
        let display = &request.display;
        sink.push(format!(
            "copy:{:?}:{}:{:?}:{}-{}/{}",
            display.kind,
            display.text,
            display.selected_text(),
            display.selection_anchor,
            display.cursor,
            display.character_count
        ));
        false
    });
    entry.editable().select_region(1, Some(4));
    entry.copy_clipboard().unwrap();
    assert_eq!(log.take(), ["copy:Text:secret:Some(\"ecr\"):1-4/6"]);
    assert_eq!(
        entry.take_runtime_error(),
        Some(EntryError::ClipboardUnavailable),
        "without a display the transport is unavailable, recorded not thrown"
    );

    // Obscured: the request carries masks only and no transport is attempted.
    entry.set_visibility(false);
    entry.set_invisible_char(STAR);
    entry.copy_clipboard().unwrap();
    assert_eq!(log.take(), ["copy:Masked:******:None:1-4/6"]);
    assert_eq!(entry.take_runtime_error(), None);
    entry.cut_clipboard().unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "secret",
        "an obscured cut deletes nothing"
    );
    // A zero mask blanks the capture, endpoints included.
    entry.set_invisible_char('\0');
    entry.copy_clipboard().unwrap();
    assert_eq!(log.take(), ["copy:Masked::None:0-0/0"]);
    assert_eq!(
        entry.text_length().unwrap(),
        6,
        "the buffer still holds six scalars"
    );

    // Visible cut: read-only refuses; editable deletes even without a transport.
    entry.set_visibility(true);
    entry.editable().set_editable(false);
    assert_eq!(
        entry.cut_clipboard(),
        Err(EntryError::Editable(EditableError::ReadOnly))
    );
    assert_eq!(entry.get_text().unwrap(), "secret");
    entry.editable().set_editable(true);
    entry.cut_clipboard().unwrap();
    assert_eq!(entry.get_text().unwrap(), "set");
    assert_eq!(
        entry.take_runtime_error(),
        Some(EntryError::ClipboardUnavailable)
    );
    // A handled cut hook suppresses the default deletion.
    let handled = entry.connect_cut_clipboard(|_| true);
    entry.editable().select_region(0, None);
    entry.cut_clipboard().unwrap();
    assert_eq!(entry.get_text().unwrap(), "set");
    assert!(entry.disconnect_cut_clipboard(handled));
}
