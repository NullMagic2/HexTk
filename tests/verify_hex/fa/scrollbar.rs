//! Module: hex_toolkit.tests.verify_hex.fa.scrollbar
//! Purpose: Verify Scrollbar keyboard commands, drag lifecycles, reentrant and stale input
//! outcomes, shared Adjustment ownership, stepper policies and geometry lifecycles.
//! Created: 2026-12-02
//! Architecture: Each scenario drives a vertical Scrollbar through ScrollbarInputAdapter over
//! the caller frame used by the h07 tests: a 10x120 widget, a 100 pixel trough between two
//! 10 pixel steppers and an 8 pixel minimum slider. Values come from one shared Adjustment.

use crate::hex_h07_support::{Log, pixels, show};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::range::{RangeSensitivity, RangeTextDirection};
use hex_toolkit::scrollbar::{
    Scrollbar, ScrollbarError, ScrollbarInputAdapter, ScrollbarInputApplicationKind as Kind,
    ScrollbarInputKey as Key, ScrollbarInputOutcome as Outcome, ScrollbarLayoutInput,
    ScrollbarLayoutMetrics, ScrollbarStepper, ScrollbarSteppers, ScrollbarTroughAction,
};
use hex_toolkit::widget::WidgetError;

const PAGE: ScrollbarTroughAction = ScrollbarTroughAction::Page;
/// A point inside the thumb at value zero (thumb 10..35 on the vertical axis).
const THUMB_Y: i64 = 15;
/// The forward trailing stepper box (y 110..120).
const STEPPER_Y: i64 = 115;
const X: i64 = 5;

/// Value 0 of 100 with step 1, page increment 10 and page size 25.
fn source() -> Adjustment {
    Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 25.0).unwrap()
}

fn frame() -> (ScrollbarLayoutInput, ScrollbarLayoutMetrics) {
    let input = ScrollbarLayoutInput {
        widget: pixels(0, 0, 10, 120),
        contents_margin: pixels(0, 0, 10, 120),
        trough: pixels(0, 10, 10, 100),
        steppers: [
            Some(pixels(0, 0, 10, 10)),
            None,
            None,
            Some(pixels(0, 110, 10, 10)),
        ],
    };
    let metrics = ScrollbarLayoutMetrics {
        slider: BoxMeasurement {
            horizontal: RequestedSize::new(6, 6).unwrap(),
            vertical: RequestedSize::new(8, 8).unwrap(),
        },
    };
    (input, metrics)
}

/// All four A/B/C/D slots with distinct boxes inside the contents.
fn four_stepper_frame() -> ScrollbarLayoutInput {
    let (mut input, _) = frame();
    input.trough = pixels(0, 20, 10, 80);
    input.steppers = [
        Some(pixels(0, 0, 10, 10)),
        Some(pixels(0, 10, 10, 10)),
        Some(pixels(0, 100, 10, 10)),
        Some(pixels(0, 110, 10, 10)),
    ];
    input
}

/// A shown scrollbar with its adapter and installed frame.
fn live(adjustment: &Adjustment) -> (Scrollbar, ScrollbarInputAdapter) {
    let scrollbar = Scrollbar::vertical(Some(adjustment.clone())).unwrap();
    scrollbar.widget().show().unwrap();
    let adapter = ScrollbarInputAdapter::new(&scrollbar);
    let (input, metrics) = frame();
    adapter.install_frame(input, metrics).unwrap();
    (scrollbar, adapter)
}

fn thumb(scrollbar: &Scrollbar) -> String {
    let (input, metrics) = frame();
    show(scrollbar.snapshot().geometry(input, metrics).unwrap().thumb)
}

#[test]
fn focused_keys_map_through_move_slider_and_unfocused_keys_are_ignored() {
    let adjustment = source();
    let (scrollbar, adapter) = live(&adjustment);
    let keyboard = Ok(Outcome::Applied(Kind::Keyboard));
    assert_eq!(adapter.key(Key::Down, false), Ok(Outcome::Ignored));
    assert_eq!(
        adjustment.get_value(),
        0.0,
        "an unfocused adapter moves nothing"
    );
    let log = Log::default();
    let sink = log.clone();
    scrollbar
        .range()
        .connect_move_slider(move |action| sink.push(format!("{action:?}")));
    adapter.set_focus(true);
    let steps = [
        (Key::Down, false, 1.0),
        (Key::Down, true, 11.0),
        (Key::PageDown, false, 21.0),
        (Key::Up, false, 20.0),
        (Key::PageUp, false, 10.0),
        (Key::Plus, false, 11.0),
        (Key::Minus, true, 1.0),
        (Key::End, false, 75.0),
        (Key::Home, false, 0.0),
    ];
    for (key, control, value) in steps {
        assert_eq!(adapter.key(key, control), keyboard, "{key:?} {control}");
        assert_eq!(adjustment.get_value(), value, "{key:?} control {control}");
    }
    assert_eq!(
        log.take(),
        [
            "StepDown",
            "PageDown",
            "PageDown",
            "StepUp",
            "PageUp",
            "StepForward",
            "PageBackward",
            "End",
            "Start"
        ],
        "keys reuse the shared RangeAction vocabulary through move-slider"
    );
    scrollbar.set_value(50.0).unwrap();
    scrollbar.set_inverted(true);
    assert_eq!(adapter.key(Key::Down, false), keyboard);
    assert_eq!(
        adjustment.get_value(),
        49.0,
        "an inverted vertical bar steps backward on Down"
    );
    scrollbar.widget().destroy();
}

#[test]
fn keys_without_actions_frames_or_room_are_refused_or_inert() {
    let adjustment = source();
    let (scrollbar, adapter) = live(&adjustment);
    adapter.set_focus(true);
    for key in [Key::Home, Key::End] {
        assert_eq!(
            adapter.key(key, true),
            Ok(Outcome::Ignored),
            "control {key:?} has no move-slider action"
        );
    }
    assert_eq!(adapter.key(Key::Escape, false), Ok(Outcome::Ignored));
    scrollbar.set_value(75.0).unwrap();
    assert_eq!(
        adapter.key(Key::Down, false),
        Ok(Outcome::Applied(Kind::Keyboard))
    );
    assert_eq!(
        adjustment.get_value(),
        75.0,
        "the upper end clamps the step"
    );
    let frameless = ScrollbarInputAdapter::new(&scrollbar);
    assert_eq!(
        frameless.key(Key::Down, false),
        Ok(Outcome::Ignored),
        "focus is checked before the frame"
    );
    frameless.set_focus(true);
    assert_eq!(
        frameless.key(Key::Down, false),
        Err(ScrollbarError::MissingFrame)
    );
    scrollbar.widget().set_sensitive(false).unwrap();
    assert_eq!(
        adapter.key(Key::Up, false),
        Err(ScrollbarError::Widget(WidgetError::Insensitive))
    );
    assert_eq!(adjustment.get_value(), 75.0, "refusals leave the value");
    scrollbar.widget().destroy();
}

#[test]
fn keyboard_movement_focus_loss_and_escape_end_drags_and_dead_targets_refuse() {
    let adjustment = source();
    let (scrollbar, adapter) = live(&adjustment);
    let twin = adapter.clone();
    twin.set_focus(true);
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Ok(Outcome::Captured)
    );
    assert_eq!(
        adapter.key(Key::Down, false),
        Ok(Outcome::Applied(Kind::Keyboard)),
        "clones share focus"
    );
    assert!(!twin.is_capturing(), "keyboard movement ends the drag");
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Ok(Outcome::Captured)
    );
    assert_eq!(adapter.key(Key::Escape, false), Ok(Outcome::Cancelled));
    assert_eq!(adapter.key(Key::Escape, false), Ok(Outcome::Ignored));
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Ok(Outcome::Captured)
    );
    adapter.set_focus(false);
    assert!(!adapter.is_capturing(), "losing focus ends the drag");
    assert_eq!(adapter.key(Key::Down, false), Ok(Outcome::Ignored));
    adapter.set_focus(true);
    scrollbar.widget().destroy();
    assert_eq!(
        adapter.key(Key::Down, false),
        Err(ScrollbarError::Widget(WidgetError::Destroyed))
    );
    let fresh = source();
    let (other, adapter) = live(&fresh);
    adapter.set_focus(true);
    other.widget().destroy();
    drop(other);
    assert_eq!(
        adapter.key(Key::Down, false),
        Err(ScrollbarError::TargetDropped)
    );
    assert_eq!(
        adapter.key(Key::Escape, false),
        Ok(Outcome::Ignored),
        "Escape needs no target"
    );
    assert_eq!(fresh.get_value(), 0.0);
}

#[test]
fn drags_survive_unchanged_frames_and_end_on_new_frames_destroy_and_drop() {
    let adjustment = source();
    let (scrollbar, adapter) = live(&adjustment);
    let (input, metrics) = frame();
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Ok(Outcome::Captured)
    );
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Err(ScrollbarError::CaptureAlreadyActive)
    );
    adapter.install_frame(input, metrics).unwrap();
    assert!(adapter.is_capturing(), "an identical frame keeps the drag");
    let mut moved = input;
    moved.widget = pixels(0, 0, 10, 121);
    moved.contents_margin = moved.widget;
    adapter.install_frame(moved, metrics).unwrap();
    assert!(!adapter.is_capturing(), "changed boxes end the drag");
    assert_eq!(adapter.pointer_motion(X, 60), Ok(Outcome::Ignored));
    adapter.install_frame(input, metrics).unwrap();
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Ok(Outcome::Captured)
    );
    adapter.clear_frame();
    assert!(!adapter.is_capturing(), "clearing the frame ends the drag");
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Err(ScrollbarError::MissingFrame)
    );
    adapter.install_frame(input, metrics).unwrap();
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Ok(Outcome::Captured)
    );
    scrollbar.widget().destroy();
    assert_eq!(
        adapter.pointer_motion(X, 60),
        Err(ScrollbarError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(adapter.primary_release(), Outcome::Released);
    assert_eq!(adapter.primary_release(), Outcome::Ignored);
    assert_eq!(
        adjustment.get_value(),
        0.0,
        "the refused motion moved nothing"
    );

    let (other, adapter) = live(&adjustment);
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Ok(Outcome::Captured)
    );
    other.widget().destroy();
    drop(other);
    assert_eq!(
        adapter.pointer_motion(X, 60),
        Err(ScrollbarError::TargetDropped)
    );
    assert_eq!(adapter.primary_release(), Outcome::Released);
    assert_eq!(
        adapter.install_frame(input, metrics),
        Err(ScrollbarError::TargetDropped)
    );
}

#[test]
fn reentrant_value_handlers_keep_the_applied_outcome_and_their_own_effects() {
    let adjustment = source();
    let (scrollbar, adapter) = live(&adjustment);
    assert_eq!(
        adapter.primary_press(X, THUMB_Y, PAGE),
        Ok(Outcome::Captured)
    );
    let canceller = adapter.clone();
    let id = scrollbar.connect_value_changed(move |_| {
        canceller.cancel_capture();
    });
    assert_eq!(
        adapter.pointer_motion(X, THUMB_Y + 30),
        Ok(Outcome::Applied(Kind::Drag))
    );
    assert_eq!(
        adjustment.get_value(),
        30.0,
        "30 of 75 pixels move 30 units"
    );
    assert!(
        !adapter.is_capturing(),
        "the handler's cancellation survives the dispatch"
    );
    assert!(
        !adapter.cancel_capture(),
        "cancellation is exact and once-only"
    );
    assert!(scrollbar.disconnect_value_changed(id));

    let weak = scrollbar.downgrade();
    let id = scrollbar.connect_value_changed(move |value| {
        if *value > 30.0 {
            weak.upgrade().unwrap().set_value(5.0).unwrap();
        }
    });
    assert_eq!(
        adapter.primary_press(X, STEPPER_Y, PAGE),
        Ok(Outcome::Applied(Kind::Stepper(
            ScrollbarStepper::ForwardTrailing
        )))
    );
    assert_eq!(
        adjustment.get_value(),
        5.0,
        "the post-callback value is kept, not the stepped 31"
    );
    assert!(scrollbar.disconnect_value_changed(id));

    let doomed = scrollbar.downgrade();
    scrollbar.connect_value_changed(move |_| {
        if let Some(scrollbar) = doomed.upgrade() {
            scrollbar.widget().destroy();
        }
    });
    assert_eq!(
        adapter.primary_press(X, STEPPER_Y, PAGE),
        Ok(Outcome::Applied(Kind::Stepper(
            ScrollbarStepper::ForwardTrailing
        ))),
        "destruction inside the emission keeps the committed outcome"
    );
    assert_eq!(adjustment.get_value(), 6.0);
    assert!(scrollbar.widget().is_destroyed());
    assert_eq!(
        adapter.primary_press(X, STEPPER_Y, PAGE),
        Err(ScrollbarError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(adjustment.get_value(), 6.0);
}

#[test]
fn shared_adjustments_forward_weakly_and_replacement_or_drop_ends_forwarding() {
    let adjustment = source();
    let first = Scrollbar::vertical(Some(adjustment.clone())).unwrap();
    let second = Scrollbar::horizontal(Some(adjustment.clone())).unwrap();
    assert!(first.adjustment().same_owner(&second.adjustment()));
    let log = Log::default();
    for (name, scrollbar) in [("first", &first), ("second", &second)] {
        let sink = log.clone();
        scrollbar.connect_value_changed(move |value| sink.push(format!("{name} {value}")));
    }
    adjustment.set_value(30.0).unwrap();
    assert_eq!(log.take(), ["first 30", "second 30"]);
    second.set_adjustment(None).unwrap();
    let zero = second.adjustment();
    assert!(
        !zero.same_owner(&adjustment),
        "None installs a fresh zero source"
    );
    assert_eq!((zero.get_lower(), zero.get_upper()), (0.0, 0.0));
    adjustment.set_value(40.0).unwrap();
    assert_eq!(
        log.take(),
        ["first 40"],
        "the replaced source no longer forwards"
    );
    let (input, metrics) = frame();
    let mut horizontal = input;
    horizontal.widget = pixels(0, 0, 120, 10);
    horizontal.contents_margin = horizontal.widget;
    horizontal.trough = pixels(10, 0, 100, 10);
    horizontal.steppers = [
        Some(pixels(0, 0, 10, 10)),
        None,
        None,
        Some(pixels(110, 0, 10, 10)),
    ];
    assert_eq!(
        show(
            second
                .snapshot()
                .geometry(horizontal, metrics)
                .unwrap()
                .thumb
        ),
        "10,1 6x8",
        "an empty source uses the minimum slider length"
    );
    let weak = first.downgrade();
    drop(first);
    assert!(
        weak.upgrade().is_none(),
        "the Adjustment holds no strong owner"
    );
    adjustment.set_value(50.0).unwrap();
    assert!(log.take().is_empty());
    assert_eq!(adjustment.get_value(), 50.0, "the source stays usable");
    assert!(
        matches!(Adjustment::new(0.0, 0.0, f64::NAN, 1.0, 1.0, 1.0), Err(_)),
        "a non-finite source is refused before a scrollbar can share it"
    );
    second.widget().destroy();
}

#[test]
fn stepper_slots_require_matching_boxes_and_endpoint_policies_override_sensitivity() {
    let adjustment = source();
    let scrollbar = Scrollbar::vertical(Some(adjustment.clone())).unwrap();
    let (input, metrics) = frame();
    let log = Log::default();
    let sink = log.clone();
    scrollbar.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    let all = ScrollbarSteppers {
        backward_leading: true,
        forward_leading: true,
        backward_trailing: true,
        forward_trailing: true,
    };
    scrollbar.set_steppers(all);
    scrollbar.set_steppers(all);
    assert_eq!(
        log.take(),
        ["StylePolicy"],
        "an equal policy commits nothing"
    );
    assert_eq!(
        scrollbar.snapshot().geometry(input, metrics),
        Err(ScrollbarError::InvalidBoxes),
        "B and C slots need their boxes"
    );
    let four = four_stepper_frame();
    let geometry = scrollbar.snapshot().geometry(four, metrics).unwrap();
    let sensitive: Vec<bool> = geometry
        .steppers
        .iter()
        .map(|slot| slot.unwrap().sensitive)
        .collect();
    assert_eq!(
        sensitive,
        [false, true, false, true],
        "value 0: backward off"
    );
    let mut outside = four;
    outside.steppers[1] = Some(pixels(0, 115, 10, 10));
    assert_eq!(
        scrollbar.snapshot().geometry(outside, metrics),
        Err(ScrollbarError::InvalidBoxes),
        "a stepper box must lie in the contents"
    );
    scrollbar.set_sensitivity(RangeSensitivity::On, RangeSensitivity::Off);
    let geometry = scrollbar.snapshot().geometry(four, metrics).unwrap();
    let sensitive: Vec<bool> = geometry
        .steppers
        .iter()
        .map(|slot| slot.unwrap().sensitive)
        .collect();
    assert_eq!(sensitive, [true, false, true, false], "On and Off win");
    let snapshot = scrollbar.snapshot();
    assert_eq!(
        (snapshot.lower_sensitivity, snapshot.upper_sensitivity),
        (RangeSensitivity::On, RangeSensitivity::Off)
    );
    scrollbar.set_steppers(ScrollbarSteppers::default());
    scrollbar.set_sensitivity(RangeSensitivity::Auto, RangeSensitivity::Auto);
    scrollbar.set_fixed_slider_length(true);
    assert_eq!(thumb(&scrollbar), "2,10 6x8");
    let mut tiny = metrics;
    tiny.slider.vertical = RequestedSize::new(200, 200).unwrap();
    assert_eq!(
        show(scrollbar.snapshot().geometry(input, tiny).unwrap().thumb),
        "2,10 6x100",
        "a fixed slider larger than the trough is cut to the trough"
    );
    scrollbar.widget().destroy();
}

#[test]
fn explicit_inversion_drives_steppers_while_rtl_flipping_moves_only_the_thumb() {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 25.0).unwrap();
    let scrollbar = Scrollbar::horizontal(Some(adjustment.clone())).unwrap();
    let (_, metrics) = frame();
    let input = ScrollbarLayoutInput {
        widget: pixels(0, 0, 120, 10),
        contents_margin: pixels(0, 0, 120, 10),
        trough: pixels(10, 0, 100, 10),
        steppers: [
            Some(pixels(0, 0, 10, 10)),
            None,
            None,
            Some(pixels(110, 0, 10, 10)),
        ],
    };
    let geometry = |scrollbar: &Scrollbar| scrollbar.snapshot().geometry(input, metrics).unwrap();
    scrollbar.set_text_direction(RangeTextDirection::RightToLeft);
    assert!(
        !scrollbar.snapshot().range.effective_inverted,
        "not flippable"
    );
    assert_eq!(show(geometry(&scrollbar).thumb), "10,1 25x8");
    scrollbar.set_flippable(true);
    let snapshot = scrollbar.snapshot();
    assert!(snapshot.range.effective_inverted && !snapshot.range.inverted);
    let flipped = geometry(&scrollbar);
    assert_eq!(
        show(flipped.thumb),
        "85,1 25x8",
        "RTL flipping mirrors the thumb"
    );
    assert!(
        !flipped.steppers[0].unwrap().sensitive && flipped.steppers[3].unwrap().sensitive,
        "stepper state follows the explicit, not the effective, inversion"
    );
    scrollbar.set_inverted(true);
    let snapshot = scrollbar.snapshot();
    assert!(!snapshot.range.effective_inverted, "both inversions cancel");
    let both = geometry(&scrollbar);
    assert_eq!(show(both.thumb), "10,1 25x8");
    assert!(both.steppers[0].unwrap().sensitive && !both.steppers[3].unwrap().sensitive);
    scrollbar.set_orientation(BoxOrientation::Vertical);
    assert!(
        scrollbar.snapshot().range.effective_inverted,
        "vertical ranges ignore direction flipping"
    );
    scrollbar.widget().destroy();
}

#[test]
fn geometry_snapshots_are_owned_values_that_follow_sources_until_the_bar_dies() {
    let adjustment = source();
    let scrollbar = Scrollbar::vertical(Some(adjustment.clone())).unwrap();
    let (input, metrics) = frame();
    let before = scrollbar.snapshot();
    adjustment.set_value(30.0).unwrap();
    assert_eq!(
        show(before.geometry(input, metrics).unwrap().thumb),
        "2,10 6x25"
    );
    assert_eq!(
        thumb(&scrollbar),
        "2,40 6x25",
        "a new snapshot reads the value"
    );
    adjustment
        .configure(0.0, 0.0, 200.0, 1.0, 10.0, 50.0)
        .unwrap();
    assert_eq!(
        thumb(&scrollbar),
        "2,10 6x25",
        "configure resizes the thumb"
    );
    let replacement = Adjustment::new(10.0, 0.0, 20.0, 1.0, 1.0, 10.0).unwrap();
    scrollbar.set_adjustment(Some(replacement.clone())).unwrap();
    assert_eq!(thumb(&scrollbar), "2,60 6x50");
    let live = scrollbar.snapshot();
    let geometry = live.geometry(input, metrics).unwrap();
    scrollbar.widget().destroy();
    assert_eq!(
        scrollbar.snapshot().geometry(input, metrics).unwrap(),
        geometry,
        "destroyed bars still compute their last geometry"
    );
    let weak = scrollbar.downgrade();
    drop(scrollbar);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        live.geometry(input, metrics).unwrap(),
        geometry,
        "snapshots outlive the scrollbar"
    );
    replacement.set_value(0.0).unwrap();
    assert_eq!(live.geometry(input, metrics).unwrap(), geometry);
}
