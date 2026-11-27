//! Module: hex_toolkit.tests.verify_hex.h07.controls
//! Purpose: Verify the small controls: Switch requests and animation, CheckButton and
//! RadioButton presentation and groups, Scale rounding and marks, SpinButton arithmetic,
//! LevelBar offsets and blocks, ProgressBar fractions and pulses, Spinner clocks, LinkButton
//! activation and Separator geometry.
//! Created: 2026-11-18
//! Architecture: Each control is driven through its public API with recording observers and
//! explicit caller clocks. LinkButton activation is always handled by a test class, so no URI
//! launcher or outside service is ever reached.

use crate::hex_h07_support::{Log, pixels, show};
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::level_bar::{
    LevelBar, LevelBarChange, LevelBarError, LevelBarLayoutMetrics, LevelBarMode,
};
use hex_toolkit::link_button::{LinkButton, LinkButtonClass};
use hex_toolkit::progress_bar::{ProgressBar, ProgressBarError};
use hex_toolkit::radio_button::{RadioButton, RadioGroupChangeCause};
use hex_toolkit::range::RangeAction;
use hex_toolkit::scale::{Scale, ScalePosition};
use hex_toolkit::separator::{Separator, SeparatorError};
use hex_toolkit::spin_button::{SpinButton, SpinButtonError, SpinType};
use hex_toolkit::spinner::{Spinner, SpinnerError};
use hex_toolkit::switch::{Switch, SwitchChangeKind, SwitchError};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use std::cell::Cell;
use std::rc::Rc;

const MS: u64 = 1_000_000;

fn switch_log(switch: &Switch) -> Log {
    let log = Log::default();
    let sink = log.clone();
    switch.on_changed(move |change| {
        sink.push(format!(
            "{:?} active {} state {}",
            change.kind, change.current.active, change.current.state
        ))
    });
    log
}

#[test]
fn switch_state_set_runs_before_active_and_handled_requests_complete_later() {
    let switch = Switch::new();
    switch.widget().show().unwrap();
    let log = switch_log(&switch);
    switch.set_active(true).unwrap();
    assert_eq!(
        log.take(),
        [
            "State active true state true",
            "Active active true state false"
        ],
        "the default state-set syncs the backend before the active notification, which \
         carries the snapshot of its own earlier commit"
    );
    let pending = Rc::new(Cell::new(None));
    let slot = pending.clone();
    let handler = switch.on_state_set(move |request| {
        slot.set(Some(request.id));
        true
    });
    switch.set_active(false).unwrap();
    assert_eq!(log.take(), ["Active active false state true"]);
    let snapshot = switch.snapshot();
    assert!(
        !snapshot.active && snapshot.state,
        "handled: backend still on"
    );
    let first = pending.get().unwrap();
    assert_eq!(snapshot.pending_request, Some(first));
    switch.set_active(true).unwrap();
    let second = pending.get().unwrap();
    assert_ne!(first, second, "a later transition supersedes the request");
    assert_eq!(
        switch.complete_request(first, false),
        Err(SwitchError::StaleRequest)
    );
    log.take();
    switch.complete_request(second, true).unwrap();
    assert_eq!(
        log.take(),
        ["RequestCompleted active true state true"],
        "a completion with the current backend clears the request without a property change"
    );
    assert_eq!(switch.snapshot().pending_request, None);
    assert!(switch.disconnect(handler));
    switch.set_state(false).unwrap();
    assert_eq!(
        log.take(),
        [
            "RequestCompleted active false state false",
            "Active active false state false",
            "State active true state false"
        ],
        "a backend change synchronizes active (completing its own request) before State, \
         whose snapshot is its own earlier commit"
    );
    switch.set_state(false).unwrap();
    assert_eq!(log.len(), 0, "an unchanged backend is a no-op");
}

#[test]
fn switch_activation_eases_over_100ms_of_caller_frames_and_commits_strictly_after() {
    let switch = Switch::new();
    switch.widget().show().unwrap();
    let activations = Rc::new(Cell::new(0));
    let counter = activations.clone();
    switch.on_activated(move |_| counter.set(counter.get() + 1));
    switch.activate().unwrap();
    assert_eq!(activations.get(), 1);
    assert!(switch.snapshot().animating && !switch.is_active());
    switch.advance_frame(1_000 * MS).unwrap();
    assert_eq!(
        switch.snapshot().handle_position,
        0.0,
        "the first frame anchors"
    );
    switch.advance_frame(1_050 * MS).unwrap();
    assert_eq!(
        switch.snapshot().handle_position,
        0.875,
        "ease-out cubic at half time"
    );
    assert_eq!(
        switch.advance_frame(1_040 * MS),
        Err(SwitchError::NonMonotonicTime)
    );
    switch.advance_frame(1_100 * MS).unwrap();
    assert_eq!(switch.snapshot().handle_position, 1.0);
    assert!(!switch.is_active(), "exactly 100 ms does not commit yet");
    switch.advance_frame(1_101 * MS).unwrap();
    let snapshot = switch.snapshot();
    assert!(snapshot.active && snapshot.state && !snapshot.animating);
    switch.activate().unwrap();
    switch.advance_frame(2_000 * MS).unwrap();
    switch.advance_frame(2_050 * MS).unwrap();
    assert_eq!(
        switch.snapshot().handle_position,
        0.125,
        "travel runs backward from on"
    );
    switch.set_active(true).unwrap();
    let stopped = switch.snapshot();
    assert!(
        !stopped.animating && stopped.active,
        "the same value stops the animation"
    );
    assert_eq!(
        stopped.handle_position, 0.125,
        "and keeps the handle where it was"
    );
    switch.set_animations_enabled(false);
    switch.activate().unwrap();
    assert!(!switch.is_active(), "disabled animations toggle at once");
    switch.widget().set_sensitive(false).unwrap();
    // GTK 3.24 (gtk-k08 swexp probe): gtk_widget_activate toggles an insensitive switch too.
    switch.activate().unwrap();
    assert!(switch.is_active(), "insensitive switches still activate");
    let log = switch_log(&switch);
    switch.widget().destroy();
    assert!(
        log.names()
            .iter()
            .any(|entry| entry.starts_with("Destroyed"))
    );
    assert!(!switch.snapshot().animating);
}

#[test]
fn check_buttons_keep_mixed_presentation_independent_of_toggling() {
    let check = CheckButton::new("Check");
    check.widget().show().unwrap();
    let log = Log::default();
    let sink = log.clone();
    check
        .connect_presentation_changed(move |change| {
            sink.push(format!(
                "presentation inconsistent {} indicator {}",
                change.current.inconsistent, change.current.draw_indicator
            ))
        })
        .unwrap();
    let sink = log.clone();
    check
        .connect_toggled(move |change| sink.push(format!("toggled {}", change.current)))
        .unwrap();
    check.set_inconsistent(true).unwrap();
    check.set_inconsistent(true).unwrap();
    assert_eq!(
        log.take(),
        ["presentation inconsistent true indicator true"]
    );
    check.activate().unwrap();
    assert!(check.is_active());
    assert!(
        check.presentation().inconsistent,
        "activation keeps the mixed presentation"
    );
    assert_eq!(log.take(), ["toggled true"]);
    check.set_draw_indicator(false).unwrap();
    check
        .set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    let snapshot = check.snapshot();
    assert!(snapshot.active && !snapshot.presentation.draw_indicator);
    assert_eq!(
        snapshot.presentation.direction,
        WidgetLayoutDirection::RightToLeft
    );
    check.widget().set_sensitive(false).unwrap();
    assert!(check.activate().is_err(), "inherited input gating applies");
    assert!(check.is_active());
    check.widget().destroy();
    assert!(check.set_inconsistent(false).is_err());
}

#[test]
fn radio_groups_select_exclusively_and_leave_no_invented_fallback() {
    let a = RadioButton::new("a");
    let b = RadioButton::new_from("b", &a).unwrap();
    let c = RadioButton::new_from("c", &a).unwrap();
    for radio in [&a, &b, &c] {
        radio.widget().show().unwrap();
    }
    assert!(a.is_active(), "the first member starts active");
    let members = a.group_snapshot().unwrap().members;
    assert_eq!(members.len(), 3);
    assert_eq!(
        members.iter().filter(|member| member.active).count(),
        1,
        "exactly one member is active"
    );
    let log = Log::default();
    for (radio, name) in [(&a, "a"), (&b, "b"), (&c, "c")] {
        let sink = log.clone();
        radio
            .connect_toggled(move |change| sink.push(format!("{name} {}", change.current)))
            .unwrap();
    }
    c.set_active(true).unwrap();
    assert_eq!(
        log.take(),
        ["a false", "c true"],
        "the old member is released first"
    );
    c.set_active(false).unwrap();
    assert!(c.is_active(), "the sole selected member cannot be unset");
    assert_eq!(log.len(), 0);
    b.activate().unwrap();
    assert!(b.is_active() && !c.is_active());
    log.take();
    let changes = Log::default();
    let sink = changes.clone();
    a.connect_group_changed(move |change| sink.push(format!("{:?}", change.cause)));
    c.join_group(None).unwrap();
    assert_eq!(
        c.group_snapshot().unwrap().members.len(),
        1,
        "c split into a singleton"
    );
    assert!(c.is_active(), "a singleton's only member becomes active");
    assert_ne!(c.get_group().unwrap().id(), a.get_group().unwrap().id());
    b.widget().destroy();
    let remaining = a.group_snapshot().unwrap();
    assert_eq!(remaining.members.len(), 1);
    assert!(
        remaining.members.iter().all(|member| !member.active),
        "destroying the active member leaves no selected member"
    );
    let causes = changes.names();
    assert!(
        causes.contains(&format!("{:?}", RadioGroupChangeCause::SingletonBoundary))
            || causes.contains(&format!("{:?}", RadioGroupChangeCause::Destroyed)),
        "{causes:?}"
    );
    let weak = c.downgrade();
    drop(c);
    assert!(
        weak.upgrade().is_none(),
        "last-owner drop releases the radio"
    );
}

#[test]
fn scales_round_input_keep_raw_writes_and_stop_actions_at_crossed_marks() {
    let scale = Scale::horizontal_with_range(0.0, 100.0, 1.0).unwrap();
    scale.widget().show().unwrap();
    assert!(Scale::horizontal_with_range(5.0, 5.0, 1.0).is_err());
    assert!(Scale::horizontal_with_range(0.0, 1.0, 0.0).is_err());
    scale.set_digits(1).unwrap();
    assert_eq!(scale.digits(), 1);
    scale.input_value(3.14159).unwrap();
    assert!(
        (scale.value() - 3.1).abs() < 1e-12,
        "input rounds to one digit"
    );
    scale.set_value(3.14159).unwrap();
    assert_eq!(scale.value(), 3.14159, "application writes stay raw");
    scale.input_value(250.0).unwrap();
    assert_eq!(scale.value(), 100.0, "input clamps");
    scale.set_digits(99).unwrap();
    assert_eq!(scale.digits(), 64, "digits clamp to GTK's range");
    let low = scale
        .add_mark(25.0, ScalePosition::Top, Some("quarter"))
        .unwrap();
    let duplicate = scale.add_mark(25.0, ScalePosition::Bottom, None).unwrap();
    let outside = scale
        .add_mark(150.0, ScalePosition::Bottom, Some(""))
        .unwrap();
    assert_ne!(low, duplicate);
    let marks = scale.marks();
    assert_eq!(marks.len(), 3, "duplicates and out-of-range marks are kept");
    assert_eq!(
        marks
            .iter()
            .find(|mark| mark.id == outside)
            .unwrap()
            .label
            .as_deref(),
        Some(""),
        "empty labels stay distinct from none"
    );
    scale.set_digits(0).unwrap();
    scale.set_value(20.0).unwrap();
    scale.apply(RangeAction::PageForward).unwrap();
    assert_eq!(
        scale.value(),
        25.0,
        "a page action stops at the crossed mark"
    );
    scale.remove_mark(low).unwrap();
    assert!(scale.remove_mark(low).is_err(), "removed marks are unknown");
    let other = Scale::vertical_with_range(0.0, 1.0, 0.1).unwrap();
    assert!(
        other.remove_mark(duplicate).is_err(),
        "foreign marks are refused"
    );
    scale.clear_marks();
    assert!(scale.marks().is_empty());
    scale.widget().set_sensitive(false).unwrap();
    assert!(scale.user_input_value(50.0).is_err());
    assert!(scale.user_apply(RangeAction::StepForward).is_err());
    scale.apply(RangeAction::StepForward).unwrap();
    assert_eq!(
        scale.value(),
        26.0,
        "application actions ignore sensitivity"
    );
    scale.widget().destroy();
}

#[test]
fn spin_buttons_clamp_then_wrap_only_at_an_endpoint_and_convert_to_int() {
    let spin = SpinButton::with_range(0.0, 10.0, 2.0).unwrap();
    spin.widget().show().unwrap();
    assert!(matches!(
        SpinButton::with_range(0.0, 10.0, 0.0),
        Err(SpinButtonError::ZeroStep)
    ));
    assert!(matches!(
        SpinButton::new(None, f64::NAN, 0),
        Err(SpinButtonError::NonFinite)
    ));
    assert_eq!(spin.increments(), (2.0, 20.0), "pages are ten steps");
    spin.set_wrap(true).unwrap();
    spin.set_value(9.0).unwrap();
    spin.spin(SpinType::StepForward, 0.0).unwrap();
    assert_eq!(
        spin.value(),
        10.0,
        "an overshoot first clamps to the endpoint"
    );
    spin.spin(SpinType::StepForward, 0.0).unwrap();
    assert_eq!(spin.value(), 0.0, "only an endpoint value wraps");
    spin.spin(SpinType::PageBackward, 0.0).unwrap();
    assert_eq!(
        spin.value(),
        10.0,
        "a backward page from the lower endpoint wraps up"
    );
    spin.set_wrap(false).unwrap();
    spin.spin(SpinType::StepForward, 0.0).unwrap();
    assert_eq!(spin.value(), 10.0, "without wrap the endpoint holds");
    spin.spin(SpinType::UserDefined, -3.5).unwrap();
    assert_eq!(spin.value(), 6.5);
    spin.spin(SpinType::Home, 0.0).unwrap();
    assert_eq!(spin.value(), 0.0);
    spin.set_value(2.5).unwrap();
    assert_eq!(spin.value_as_int().unwrap(), 3, "a half rounds up");
    spin.set_range(-1e12, 1e12).unwrap();
    spin.set_value(5e9).unwrap();
    assert!(
        spin.value_as_int().is_err(),
        "values beyond i32 are refused"
    );
    assert!(spin.set_value(f64::NAN).is_err());
    assert_eq!(spin.value(), 5e9, "a refused value changes nothing");
    let values = Log::default();
    let sink = values.clone();
    spin.connect_value_changed(move |_| sink.push("value-changed"));
    spin.set_value(5e9).unwrap();
    assert_eq!(values.len(), 0, "an equal value emits nothing");
    spin.widget().destroy();
}

#[test]
fn level_bars_keep_literal_values_ordered_offsets_and_exact_block_geometry() {
    let bar = LevelBar::new();
    bar.widget().show().unwrap();
    assert_eq!((bar.min_value(), bar.max_value()), (0.0, 1.0));
    assert_eq!(bar.offsets().len(), 3, "GTK's low, high and full offsets");
    let log = Log::default();
    let sink = log.clone();
    bar.connect_changed(move |change| sink.push(format!("{change:?}")));
    bar.set_value(1.5).unwrap();
    assert_eq!(bar.value(), 1.5, "direct values are not clamped");
    bar.set_max_value(1.2).unwrap();
    assert_eq!(bar.value(), 1.2);
    assert_eq!(
        log.take(),
        ["Value", "Value", "Maximum"],
        "the value change precedes the bound"
    );
    assert_eq!(bar.set_min_value(-1.0), Err(LevelBarError::NegativeBound));
    assert_eq!(bar.set_value(f64::NAN), Err(LevelBarError::NonFinite));
    assert_eq!(
        bar.add_offset_value(Some("over"), 5.0),
        Err(LevelBarError::OffsetOutsideInterval)
    );
    bar.add_offset_value(Some("mid"), 0.5).unwrap();
    bar.add_offset_value(None, 0.5).unwrap();
    let names: Vec<_> = bar
        .offsets()
        .iter()
        .filter(|offset| offset.value == 0.5)
        .map(|offset| offset.name.as_deref().map(str::to_owned))
        .collect();
    assert_eq!(
        names,
        [None, Some("mid".to_owned())],
        "equal thresholds newest first"
    );
    log.take();
    bar.add_offset_value(Some("mid"), 0.5).unwrap();
    assert_eq!(log.len(), 0, "an unchanged threshold emits nothing");
    assert_eq!(bar.get_offset_value(Some("mid")), Some(0.5));
    bar.remove_offset_value(Some("absent")).unwrap();
    bar.set_max_value(1.0).unwrap();
    bar.set_value(0.5).unwrap();
    let metrics = LevelBarLayoutMetrics::unstyled(&bar);
    let geometry = bar.allocate(pixels(0, 0, 100, 10), &metrics).unwrap();
    let filled: Vec<_> = geometry
        .blocks
        .iter()
        .filter(|block| block.filled)
        .map(|block| show(block.bounds))
        .collect();
    assert_eq!(filled, ["0,0 50x10"], "half the trough fills from the left");
    bar.set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    let mirrored = bar.allocate(pixels(0, 0, 100, 10), &metrics).unwrap();
    let filled = mirrored.blocks.iter().find(|block| block.filled).unwrap();
    assert_eq!(
        show(filled.bounds),
        "50,0 50x10",
        "horizontal RTL inverts the fill"
    );
    bar.set_direction(WidgetLayoutDirection::LeftToRight)
        .unwrap();
    bar.set_mode(LevelBarMode::Discrete).unwrap();
    bar.set_max_value(5.0).unwrap();
    bar.set_value(2.0).unwrap();
    let metrics = LevelBarLayoutMetrics::unstyled(&bar);
    assert_eq!(bar.num_blocks(), 5);
    let geometry = bar.allocate(pixels(0, 0, 103, 10), &metrics).unwrap();
    let blocks: Vec<_> = geometry
        .blocks
        .iter()
        .map(|block| format!("{} {}", show(block.bounds), block.filled))
        .collect();
    assert_eq!(
        blocks,
        [
            "0,0 20x10 true",
            "20,0 20x10 true",
            "40,0 20x10 false",
            "60,0 20x10 false",
            "80,0 20x10 false"
        ],
        "discrete blocks divide evenly and leave trailing pixels"
    );
    bar.set_value(0.0).unwrap();
    bar.set_mode(LevelBarMode::Continuous).unwrap();
    let empty = bar
        .allocate(
            pixels(0, 0, 100, 10),
            &LevelBarLayoutMetrics::unstyled(&bar),
        )
        .unwrap();
    assert!(
        empty.blocks.iter().all(|block| !block.filled),
        "zero suppresses the fill"
    );
    assert!(matches!(
        LevelBarChange::Value.property_name(),
        Some("value")
    ));
    bar.widget().destroy();
}

#[test]
fn progress_bars_clamp_fractions_label_percentages_and_pulse_on_caller_time() {
    let bar = ProgressBar::new();
    bar.widget().show().unwrap();
    let notes = Log::default();
    let sink = notes.clone();
    bar.connect_property_notify(move |note| sink.push(format!("{:?}", note.property)));
    bar.set_fraction(1.7).unwrap();
    assert_eq!(bar.fraction(), 1.0);
    bar.set_fraction(0.5).unwrap();
    assert_eq!(bar.set_fraction(f64::NAN), Err(ProgressBarError::NonFinite));
    bar.set_pulse_step(-0.25).unwrap();
    bar.set_pulse_step(-0.25).unwrap();
    assert_eq!(bar.pulse_step(), -0.25, "pulse steps are kept literally");
    assert_eq!(
        notes.take(),
        ["Fraction", "Fraction", "PulseStep", "PulseStep"],
        "fraction and pulse-step notify every accepted write"
    );
    assert_eq!(
        bar.snapshot().display_text(),
        None,
        "no text without show-text"
    );
    bar.set_show_text(true).unwrap();
    assert_eq!(
        bar.snapshot().display_text().as_deref(),
        Some("50\u{200a}%")
    );
    bar.set_text(Some("")).unwrap();
    assert_eq!(bar.snapshot().display_text().as_deref(), Some(""));
    bar.set_text(None).unwrap();
    assert!(bar.set_text(Some("a\0b")).is_err());
    assert!(!bar.is_activity_mode());
    bar.set_pulse_step(0.1).unwrap();
    bar.pulse(1_000 * MS).unwrap();
    assert!(bar.is_activity_mode(), "a pulse enters activity mode");
    assert!(bar.snapshot().activity.is_some());
    assert!(bar.pulse(500 * MS).is_err(), "backward pulses fail");
    assert!(bar.is_activity_mode(), "but activity stays entered");
    bar.set_fraction(0.25).unwrap();
    assert!(!bar.is_activity_mode(), "a fraction leaves activity mode");
    bar.set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    assert!(bar.snapshot().effective_inverted());
    bar.set_orientation(BoxOrientation::Vertical).unwrap();
    assert!(
        !bar.snapshot().effective_inverted(),
        "RTL only flips horizontal bars"
    );
    bar.widget().destroy();
}

#[test]
fn spinners_advance_integer_phases_on_their_current_animation_identity() {
    let spinner = Spinner::new();
    spinner.widget().show().unwrap();
    assert!(!spinner.is_running() && spinner.animation_id().is_none());
    spinner.start().unwrap();
    spinner.start().unwrap();
    let id = spinner.animation_id().unwrap();
    spinner.set_period_ns(800 * MS).unwrap();
    let restarted = spinner.animation_id().unwrap();
    assert_ne!(
        restarted, id,
        "a period change retires the running identity"
    );
    assert_eq!(
        spinner.advance_frame(id, 10 * MS),
        Err(SpinnerError::StaleAnimation)
    );
    spinner.advance_frame(restarted, 10 * MS).unwrap();
    spinner.advance_frame(restarted, 2_260 * MS).unwrap();
    assert_eq!(
        spinner.snapshot().phase_ns,
        650 * MS,
        "2250 ms modulo the 800 ms period, without catch-up"
    );
    assert_eq!(
        spinner.advance_frame(restarted, 2_000 * MS),
        Err(SpinnerError::NonMonotonicTime)
    );
    assert_eq!(spinner.set_period_ns(0), Err(SpinnerError::InvalidClock));
    assert!(matches!(
        spinner.reset_clock(),
        Err(SpinnerError::AlreadyRunning)
    ));
    spinner.stop().unwrap();
    assert_eq!(spinner.animation_id(), None);
    assert_eq!(
        spinner.advance_frame(restarted, 3_000 * MS),
        Err(SpinnerError::NotRunning)
    );
    spinner.reset_clock().unwrap();
    spinner.start().unwrap();
    spinner.set_animations_enabled(false).unwrap();
    let id = spinner.animation_id().unwrap();
    assert_eq!(
        spinner.advance_frame(id, 0),
        Err(SpinnerError::AnimationsDisabled)
    );
    spinner.widget().destroy();
    assert!(
        spinner.advance_frame(id, 1).is_err(),
        "destroyed spinners take no frames"
    );
    assert!(!spinner.needs_frame());
}

struct HandledLinks(Log);

impl LinkButtonClass for HandledLinks {
    fn activate_link(&self, link: &LinkButton) -> bool {
        self.0.push(format!("class {}", link.get_uri()));
        true
    }
}

#[test]
fn link_buttons_notify_uri_always_reset_visited_and_stop_at_handled_links() {
    let log = Log::default();
    let link = LinkButton::with_class(
        "https://example.invalid/a",
        Some("Link"),
        Rc::new(HandledLinks(log.clone())),
    )
    .unwrap();
    link.widget().show().unwrap();
    let notes = Log::default();
    let sink = notes.clone();
    link.widget().connect_notify(None, move |event| {
        if event.name == "uri" || event.name == "visited" {
            sink.push(event.name)
        }
    });
    link.set_visited(true).unwrap();
    link.set_visited(true).unwrap();
    assert_eq!(notes.take(), ["visited"], "visited notifies only changes");
    link.set_uri("https://example.invalid/a").unwrap();
    assert_eq!(
        notes.take(),
        ["uri", "visited"],
        "an equal URI still notifies and resets visited"
    );
    assert!(!link.get_visited());
    assert!(link.activate_link().unwrap());
    assert_eq!(log.take(), ["class https://example.invalid/a"]);
    let sink = log.clone();
    let handler = link.connect_activate_link(move |link| {
        sink.push(format!("handler {}", link.get_uri()));
        true
    });
    assert!(link.activate_link().unwrap());
    assert_eq!(
        log.take(),
        ["handler https://example.invalid/a"],
        "a handled link skips the class"
    );
    assert!(link.disconnect_activate_link(handler));
    link.widget().set_sensitive(false).unwrap();
    // GTK 3.24 (gtk-k08 buttons2 and button probes): activate-link needs only a live link.
    assert!(
        link.activate_link().unwrap(),
        "insensitive links still activate"
    );
    assert_eq!(log.take(), ["class https://example.invalid/a"]);
    link.widget().destroy();
}

#[test]
fn separators_commit_orientation_before_callbacks_and_reject_undersized_geometry() {
    let separator = Separator::new(BoxOrientation::Horizontal);
    let log = Log::default();
    let (sink, weak) = (log.clone(), separator.downgrade());
    separator
        .connect_changed(move |change| {
            let current = weak.upgrade().unwrap().orientation();
            sink.push(format!("{:?} now {current:?}", change.orientation))
        })
        .unwrap();
    separator
        .set_orientation(BoxOrientation::Horizontal)
        .unwrap();
    separator.set_orientation(BoxOrientation::Vertical).unwrap();
    assert_eq!(
        log.take(),
        ["Vertical now Vertical"],
        "unchanged orientation is a no-op"
    );
    let requests = BoxMeasurement {
        horizontal: RequestedSize::new(1, 1).unwrap(),
        vertical: RequestedSize::new(10, 10).unwrap(),
    };
    let geometry = separator.geometry(pixels(5, 5, 1, 40), requests).unwrap();
    assert_eq!(show(geometry.bounds), "5,5 1x40");
    assert_eq!(geometry.orientation, BoxOrientation::Vertical);
    assert_eq!(
        separator.geometry(pixels(5, 5, 1, 9), requests),
        Err(SeparatorError::BelowMinimum)
    );
    separator.widget().destroy();
    assert!(separator.connect_changed(|_| {}).is_err());
}

#[test]
fn switch_changes_are_typed_for_every_property_transition() {
    let switch = Switch::new();
    let kinds = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = kinds.clone();
    switch.on_changed(move |change| sink.borrow_mut().push(change.kind));
    switch.set_active(true).unwrap();
    switch.set_animations_enabled(false);
    assert_eq!(
        *kinds.borrow(),
        [
            SwitchChangeKind::State,
            SwitchChangeKind::Active,
            SwitchChangeKind::Visual
        ]
    );
    assert_eq!(switch.property("active"), Some(true));
    assert_eq!(switch.property("state"), Some(true));
    assert_eq!(switch.property("missing"), None);
    switch.widget().destroy();
}
