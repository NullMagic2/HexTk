//! Module: hex_toolkit.tests.verify_hex.h05b.entry_life
//! Purpose: Prove Entry policy, presentation, progress and buffer lifecycles: live commits,
//! destroy-time disposal, and terminal refusal of every later write without any notification.
//! Created: 2026-11-24
//! Architecture: Each scenario records widget notify names and every typed Entry registry into
//! one Log, destroys the widget, then sweeps the setters of one policy group and asserts the
//! retained state and an empty log; HexTk's terminal destroy refuses where GTK's disposed
//! object would still act.

use crate::hex_h05_support::Log;
use hex_toolkit::editable::{EditableBuffer, EditableError};
use hex_toolkit::entry::{
    DEFAULT_ENTRY_PROGRESS_PULSE_STEP, Entry, EntryError, EntryHorizontalMetrics, EntryInputHints,
    EntryInputPurpose, EntryPresentation, EntryProgressLayout,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::widget::{Button, ButtonAction, WidgetError};
use hex_toolkit::widget_layout::WidgetLayoutDirection;

const DESTROYED: EntryError = EntryError::Widget(WidgetError::Destroyed);
const STAR: char = '*';
const SECOND_NS: u64 = 1_000_000_000;

fn record_all(entry: &Entry, log: &Log) {
    let sink = log.clone();
    entry.widget().connect_notify(None, move |event| {
        sink.push(format!("notify::{}", event.name))
    });
    let sink = log.clone();
    entry.connect_display_changed(move |change| sink.push(format!("display:{:?}", change.kind)));
    let sink = log.clone();
    entry.connect_input_policy_changed(move |change| sink.push(format!("input:{:?}", change.kind)));
    let sink = log.clone();
    entry.connect_progress_changed(move |change| sink.push(format!("progress:{:?}", change.kind)));
    let sink = log.clone();
    entry.connect_invisible_character_changed(move |change| {
        sink.push(format!("mask:{:?}", change.kind))
    });
    let sink = log.clone();
    entry.connect_presentation_changed(move |change| {
        sink.push(format!("presentation:{}", change.current.text_visible))
    });
    let sink = log.clone();
    entry.connect_truncate_multiline_changed(move |change| {
        sink.push(format!("truncate:{}", change.current))
    });
    let sink = log.clone();
    entry.connect_overwrite_mode_changed(move |change| {
        sink.push(format!("overwrite:{}", change.current))
    });
    let sink = log.clone();
    entry.connect_activates_default_changed(move |change| {
        sink.push(format!("activates-default:{}", change.current))
    });
    let sink = log.clone();
    entry.connect_max_length_changed(move |change| {
        sink.push(format!("max-length:{}", change.after.max_length))
    });
    let sink = log.clone();
    entry.connect_buffer_changed(move |_| sink.push("buffer-changed"));
    let sink = log.clone();
    entry
        .editable()
        .connect_text_changed(move |snapshot| sink.push(format!("changed:{}", snapshot.text)));
}

fn metrics() -> EntryHorizontalMetrics {
    EntryHorizontalMetrics {
        approximate_character_width: 7.0,
        approximate_digit_width: 8.0,
        icon_width: 0,
        spin_minimum: None,
    }
}

fn progress_layout() -> EntryProgressLayout {
    EntryProgressLayout {
        allocation: PixelRect::new(10, 0, 110, 4).unwrap(),
        clip: PixelRect::new(10, 0, 110, 4).unwrap(),
        minimum_width: 10,
        direction: WidgetLayoutDirection::LeftToRight,
    }
}

#[test]
fn destroyed_entry_keeps_display_policy_and_refuses_every_display_setter_silently() {
    let entry = Entry::new("text").unwrap();
    let log = Log::default();
    record_all(&entry, &log);
    entry.set_placeholder_text(Some("hint")).unwrap();
    entry.set_alignment(0.25).unwrap();
    entry.set_width_chars(6);
    entry.set_max_width_chars(9);
    entry.set_has_frame(false);
    assert_eq!(
        log.take(),
        [
            "notify::placeholder-text",
            "display:PlaceholderText",
            "notify::xalign",
            "display:Alignment",
            "notify::width-chars",
            "display:WidthChars",
            "notify::max-width-chars",
            "display:MaxWidthChars",
            "notify::has-frame",
            "display:HasFrame"
        ],
        "live commits notify then deliver the typed change"
    );
    let live = entry.horizontal_request(metrics()).unwrap();
    assert_eq!((live.minimum(), live.natural()), (48, 72), "8 px per digit");
    let kept = entry.display_policy();

    entry.widget().destroy();
    log.take();
    assert_eq!(entry.set_placeholder_text(Some("late")), Ok(()));
    assert_eq!(entry.set_placeholder_text(None), Ok(()));
    assert_eq!(entry.set_alignment(1.0), Ok(()));
    entry.set_width_chars(1);
    entry.set_max_width_chars(-1);
    entry.set_has_frame(true);
    assert_eq!(
        entry.display_policy(),
        kept,
        "a destroyed entry keeps its policy"
    );
    assert!(
        log.names().is_empty(),
        "nothing notifies: {:?}",
        log.names()
    );
    // Validation still runs first, so malformed input reports its own error.
    assert_eq!(
        entry.set_placeholder_text(Some("a\0b")),
        Err(EntryError::Editable(EditableError::EmbeddedNul))
    );
    assert_eq!(
        entry.set_alignment(f32::NAN),
        Err(EntryError::InvalidAlignment)
    );
    let after = entry.horizontal_request(metrics()).unwrap();
    assert_eq!(
        (after.minimum(), after.natural()),
        (48, 72),
        "measurement reads the retained selectors"
    );
    assert!(log.names().is_empty());
}

#[test]
fn destroyed_entry_freezes_mask_presentation_and_visibility_histories() {
    let entry = Entry::new("pass").unwrap();
    let log = Log::default();
    record_all(&entry, &log);
    entry.set_visibility(false);
    entry.set_invisible_char(STAR);
    assert_eq!(entry.display_text(), "****");
    assert_eq!(
        log.take(),
        [
            "notify::visibility",
            "presentation:false",
            "notify::invisible-char-set",
            "mask:Explicit",
            "mask:Character",
            "notify::invisible-char",
            "presentation:false"
        ]
    );

    entry.widget().destroy();
    log.take();
    // Dispose swapped in an empty buffer of its own; the mask policy survives it.
    assert_eq!(entry.get_text().unwrap(), "");
    assert_eq!(entry.display_text(), "", "no scalars, no masks");
    entry.set_visibility(true);
    entry.set_invisible_char('#');
    entry.unset_invisible_char_with_default('\u{25cf}');
    entry.unset_invisible_char();
    assert_eq!(
        entry.set_presentation(EntryPresentation {
            text_visible: true,
            mask_character: 'x'
        }),
        Err(DESTROYED)
    );
    assert!(!entry.get_visibility());
    assert_eq!(entry.get_invisible_char(), STAR);
    assert!(entry.get_invisible_char_set());
    assert_eq!(
        entry.presentation(),
        EntryPresentation {
            text_visible: false,
            mask_character: STAR
        }
    );
    assert!(
        log.names().is_empty(),
        "nothing notifies: {:?}",
        log.names()
    );
}

#[test]
fn destroyed_entry_keeps_input_policy_flags_and_default_selector() {
    let entry = Entry::new("").unwrap();
    let log = Log::default();
    record_all(&entry, &log);
    assert!(
        entry.get_caps_lock_warning(),
        "caps-lock warning defaults on"
    );
    assert!(!entry.activates_default());
    entry.set_input_purpose(EntryInputPurpose::Pin);
    entry.set_input_purpose(EntryInputPurpose::Pin);
    let hints = EntryInputHints::LOWERCASE | EntryInputHints::UPPERCASE_CHARS;
    entry.set_input_hints(hints);
    entry.set_caps_lock_warning(false);
    entry.set_caps_lock_warning(false);
    entry.set_activates_default(true);
    entry.set_truncate_multiline(true);
    entry.set_overwrite_mode(true);
    assert_eq!(
        log.take(),
        [
            "notify::input-purpose",
            "input:Purpose",
            "notify::input-hints",
            "input:Hints",
            "notify::caps-lock-warning",
            "input:CapsLockWarning",
            "notify::activates-default",
            "activates-default:true",
            "notify::truncate-multiline",
            "truncate:true",
            "notify::overwrite-mode",
            "overwrite:true"
        ],
        "equal writes are silent, contradictory known hints are kept"
    );
    let kept = entry.input_policy_snapshot();
    assert_eq!(kept.hints, hints);

    entry.widget().destroy();
    log.take();
    entry.set_input_purpose(EntryInputPurpose::Email);
    entry.set_input_hints(EntryInputHints::NONE);
    entry.set_caps_lock_warning(true);
    entry.set_activates_default(false);
    entry.set_truncate_multiline(false);
    entry.set_overwrite_mode(false);
    assert_eq!(entry.input_policy_snapshot(), kept);
    assert!(entry.activates_default() && entry.truncate_multiline() && entry.overwrite_mode());
    assert!(
        log.names().is_empty(),
        "nothing notifies: {:?}",
        log.names()
    );
    // The raw domains still refuse unknown values independently of any widget.
    assert_eq!(
        EntryInputPurpose::from_raw(11),
        Err(EntryError::UnknownInputPurpose(11))
    );
    assert_eq!(
        EntryInputHints::from_bits(1 << 11 | 1),
        Err(EntryError::UnknownInputHints {
            bits: 1 << 11 | 1,
            unknown: 1 << 11
        })
    );
}

#[test]
fn destroy_retires_progress_activity_and_refuses_later_fraction_pulse_and_frames() {
    let entry = Entry::new("").unwrap();
    let log = Log::default();
    record_all(&entry, &log);
    entry.set_progress_fraction(0.5).unwrap();
    entry.set_progress_pulse_step(0.25).unwrap();
    let determinate = entry
        .progress_snapshot()
        .geometry(progress_layout())
        .unwrap();
    assert_eq!(
        determinate.progress(),
        Some(PixelRect::new(10, 0, 60, 4).unwrap()),
        "10 + 0.5 * 100"
    );
    entry.progress_pulse(SECOND_NS).unwrap();
    let active = entry.progress_snapshot();
    assert!(active.activity.is_some(), "pulse enters activity");
    assert_eq!(active.fraction, 0.0, "activity resets the fraction");
    assert_eq!(
        log.take(),
        [
            "notify::progress-fraction",
            "progress:Fraction",
            "notify::progress-pulse-step",
            "progress:PulseStep",
            "progress:Pulse"
        ],
        "entering activity resets the fraction silently"
    );
    assert_eq!(
        entry.progress_pulse(SECOND_NS - 1),
        Err(EntryError::ProgressClockBackwards),
        "the caller clock never moves backward"
    );

    entry.widget().destroy();
    log.take();
    let retired = entry.progress_snapshot();
    assert_eq!(retired.activity, None, "dispose stops the activity");
    assert_eq!(retired.pulse_step, 0.25);
    assert_eq!(entry.set_progress_fraction(0.9), Err(DESTROYED));
    assert_eq!(entry.set_progress_pulse_step(0.5), Err(DESTROYED));
    assert_eq!(entry.progress_pulse(2 * SECOND_NS), Err(DESTROYED));
    assert_eq!(entry.advance_progress_frame(2 * SECOND_NS), Err(DESTROYED));
    assert_eq!(entry.progress_snapshot(), retired);
    assert!(
        log.names().is_empty(),
        "nothing notifies: {:?}",
        log.names()
    );
    let hidden = retired.geometry(progress_layout()).unwrap();
    assert_eq!(
        hidden.progress(),
        None,
        "no fraction and no activity paints nothing"
    );
    assert_eq!(DEFAULT_ENTRY_PROGRESS_PULSE_STEP, 0.1);
}

#[test]
fn shared_buffer_survives_entry_destroy_and_stops_reaching_the_destroyed_entry() {
    let shared = EditableBuffer::new("shared").unwrap();
    shared.set_max_length_clamped(10);
    let first = Entry::new_with_buffer(&shared).unwrap();
    let second = Entry::new_with_buffer(&shared).unwrap();
    assert_eq!(
        first.get_max_length().unwrap(),
        10,
        "adoption keeps the limit"
    );
    let log = Log::default();
    record_all(&first, &log);
    first.editable().set_position(Some(6));
    second.editable().set_position(Some(2));
    log.take();
    shared.insert_text(0, ">").unwrap();
    assert_eq!(first.editable().get_position(), 7, "peer endpoints shift");
    assert_eq!(second.editable().get_position(), 3);
    assert!(log.take().contains(&"changed:>shared".to_owned()));

    first.widget().destroy();
    let disposal = log.take();
    assert!(
        disposal.contains(&"buffer-changed".to_owned()),
        "dispose swaps buffers: {disposal:?}"
    );
    assert!(
        !disposal.iter().any(|name| name.starts_with("changed:")),
        "the swap emits no changed: {disposal:?}"
    );
    let own = first
        .peek_buffer()
        .expect("dispose installs an empty buffer");
    assert_ne!(own, shared);
    assert_eq!(first.editable().get_position(), 0);

    // The shared authority keeps serving the surviving peer only.
    shared.insert_text(7, "!").unwrap();
    assert_eq!(second.get_text().unwrap(), ">shared!");
    assert_eq!(first.get_text().unwrap(), "");
    assert!(
        log.names().is_empty(),
        "nothing reaches the destroyed entry"
    );
    assert_eq!(first.set_buffer(&shared), Err(DESTROYED));
    assert_eq!(first.set_buffer_optional(None), Err(DESTROYED));
    assert_eq!(first.set_max_length(3), Err(DESTROYED));
    assert_eq!(first.set_text("again"), Err(DESTROYED));
    assert_eq!(first.peek_buffer(), Some(own));
    assert_eq!(
        shared.get_max_length(),
        10,
        "refused writes never reach the old buffer"
    );
    assert!(
        log.names().is_empty(),
        "nothing notifies: {:?}",
        log.names()
    );
}

#[test]
fn default_activation_binding_is_weak_and_destroy_drops_it() {
    let entry = Entry::new("go").unwrap();
    entry.widget().show().unwrap();
    entry.set_activates_default(true);
    let button = Button::new("ok");
    button.widget().show().unwrap();
    let clicks = Log::default();
    let sink = clicks.clone();
    button
        .connect_action(ButtonAction::Activate, move |_| {
            sink.push("button-activate")
        })
        .unwrap();
    entry.bind_default_button(Some(&button)).unwrap();
    let log = Log::default();
    let sink = log.clone();
    entry.connect_activate(move |activation| {
        sink.push(format!("activate:{}", activation.editable.text))
    });
    entry.activate().unwrap();
    assert_eq!(log.take(), ["activate:go"]);
    assert_eq!(
        clicks.take(),
        ["button-activate"],
        "the bound button follows handlers"
    );

    // The binding is weak: a destroyed button is refused and an expired one is skipped.
    let dead = Button::new("dead");
    dead.widget().destroy();
    assert_eq!(entry.bind_default_button(Some(&dead)), Err(DESTROYED));
    assert!(
        entry.default_button().is_some(),
        "a refused bind keeps the old target"
    );
    let handle = button.downgrade();
    drop(button);
    assert!(
        handle.upgrade().is_none(),
        "the entry never owns its button"
    );
    assert!(entry.default_button().is_none());
    assert_eq!(
        entry.activate_default(),
        Ok(()),
        "an expired target is skipped"
    );
    assert!(clicks.names().is_empty());

    entry.widget().destroy();
    assert!(
        entry.default_button().is_none(),
        "dispose drops the binding"
    );
    assert_eq!(entry.bind_default_button(None), Err(DESTROYED));
    assert_eq!(
        entry.activate(),
        Err(DESTROYED),
        "the default refuses a destroyed source"
    );
    assert!(
        log.names().is_empty(),
        "activate handlers died with the entry"
    );
    assert!(clicks.names().is_empty());
}
