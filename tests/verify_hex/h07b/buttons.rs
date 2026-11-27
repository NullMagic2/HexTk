//! Module: hex_toolkit.tests.verify_hex.h07b.buttons
//! Purpose: Verify switches (reentrant state-set, class failures, animation stops, handle paint
//! geometry, destroy), radio group transactions and notifications, check button presentation
//! across destroy, and link buttons with handled activation and weak click forwarding.
//! Created: 2026-11-24
//! Architecture: Widgets are standalone; animations use explicit caller frame times. Link
//! buttons always use a handling class or handler, so no URI launcher is ever reached.

use crate::hex_h07_support::{Log, pixels, show};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::link_button::{LinkButton, LinkButtonClass, LinkButtonError};
use hex_toolkit::radio_button::{RadioButton, RadioButtonError};
use hex_toolkit::switch::{Switch, SwitchClass, SwitchError, SwitchSnapshot};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use std::cell::Cell;
use std::rc::Rc;

const MS: u64 = 1_000_000;

fn switch_log(switch: &Switch) -> Log {
    let log = Log::default();
    let sink = log.clone();
    switch.on_changed(move |change| {
        sink.push(format!(
            "{:?} {}->{} state {}",
            change.kind, change.previous.active, change.current.active, change.current.state
        ))
    });
    log
}

/// Defers the backend for every request, as an asynchronous backend would.
struct Deferring;

impl SwitchClass for Deferring {
    fn state_set(&self, _switch: &Switch, _active: bool) -> Result<bool, SwitchError> {
        Ok(false)
    }
}

/// A backend that fails every request.
struct Failing;

impl SwitchClass for Failing {
    fn state_set(&self, _switch: &Switch, _active: bool) -> Result<bool, SwitchError> {
        Err(SwitchError::NonMonotonicTime)
    }
}

#[test]
fn switch_reentrant_state_set_supersedes_and_destroy_clears_requests_and_handlers() {
    let switch = Switch::new();
    switch.widget().show().unwrap();
    let log = switch_log(&switch);
    let (weak, nested, seen) = (
        switch.downgrade(),
        Rc::new(Cell::new(false)),
        Log::default(),
    );
    let (flag, sink) = (nested.clone(), seen.clone());
    let handler = switch.on_state_set(move |request| {
        sink.push(format!("state-set {}", request.state));
        if !flag.replace(true) {
            // A superseding request from inside the handler.
            weak.upgrade().unwrap().set_active(false).unwrap();
        }
        true
    });
    switch.set_active(true).unwrap();
    assert_eq!(seen.take(), ["state-set true", "state-set false"]);
    assert_eq!(
        log.take(),
        [
            "Active true->false state false",
            "Active false->true state false"
        ],
        "the nested commit is delivered first; the outer event keeps its own snapshot"
    );
    let snapshot = switch.snapshot();
    assert!(
        !snapshot.active && !snapshot.state,
        "the superseding request wins"
    );
    let pending = snapshot
        .pending_request
        .expect("handled requests stay pending");
    assert!(switch.disconnect(handler));
    switch.set_class(Some(Rc::new(Failing)));
    assert_eq!(
        switch.set_active(true),
        Err(SwitchError::NonMonotonicTime),
        "the class error is returned"
    );
    assert_eq!(
        log.take(),
        ["Active false->true state false"],
        "the committed active change is still announced"
    );
    let failed = switch.snapshot().pending_request.unwrap();
    assert_ne!(
        failed, pending,
        "the failed request superseded the older one"
    );
    assert_eq!(
        switch.complete_request(pending, true),
        Err(SwitchError::StaleRequest)
    );
    switch.set_class(Some(Rc::new(Deferring)));
    switch.set_active(false).unwrap();
    let deferred = switch.snapshot().pending_request.unwrap();
    let activated = switch.on_activated(|_| {});
    let state_set = switch.on_state_set(|_| false);
    log.take();
    switch.widget().destroy();
    assert_eq!(
        log.take(),
        ["Destroyed false->false state false"],
        "destroy announces itself once"
    );
    let snapshot = switch.snapshot();
    assert_eq!(
        (snapshot.pending_request, snapshot.animating),
        (None, false),
        "requests and animation stop"
    );
    assert_eq!(
        switch.complete_request(deferred, true),
        Err(SwitchError::StaleRequest)
    );
    let destroyed = Err(SwitchError::Widget(WidgetError::Destroyed));
    assert_eq!(
        switch.set_active(true),
        destroyed,
        "set_active after destroy"
    );
    assert_eq!(switch.set_state(true), destroyed, "set_state after destroy");
    assert_eq!(
        switch.activate_default(),
        destroyed,
        "activate_default after destroy"
    );
    assert!(
        !switch.disconnect(activated) && !switch.disconnect(state_set),
        "destroy released them"
    );
    assert!(
        !switch.is_active() && !switch.state(),
        "terminal reads keep the last state"
    );
    assert!(log.names().is_empty());
    let weak = switch.downgrade();
    drop(switch);
    assert!(
        weak.upgrade().is_none(),
        "no ownership cycle keeps the switch"
    );
}

#[test]
fn switch_handles_travel_half_width_and_same_active_stops_keep_the_handle() {
    let mut snapshot = Switch::new().snapshot();
    let content = pixels(10, 4, 41, 20);
    for (position, expected) in [
        (0.0, "10,4 20x20"),
        (1.0, "31,4 20x20"),
        (0.5, "21,4 20x20"),
    ] {
        snapshot.handle_position = position;
        assert_eq!(
            show(snapshot.handle_bounds(content).unwrap()),
            expected,
            "position {position}"
        );
    }
    for invalid in [f64::NAN, -0.1, 1.5] {
        snapshot.handle_position = invalid;
        assert_eq!(
            snapshot.handle_bounds(content),
            Err(SwitchError::InvalidHandlePosition)
        );
    }
    let switch = Switch::new();
    switch.widget().show().unwrap();
    let log = switch_log(&switch);
    switch.activate().unwrap();
    assert!(switch.snapshot().animating);
    switch.advance_frame(0).unwrap();
    switch.advance_frame(50 * MS).unwrap();
    let midway: SwitchSnapshot = switch.snapshot();
    assert_eq!(midway.handle_position, 0.875, "ease-out cubic at half time");
    assert_eq!(
        switch.advance_frame(40 * MS),
        Err(SwitchError::NonMonotonicTime)
    );
    assert_eq!(
        switch.snapshot(),
        midway,
        "a backward frame changes nothing"
    );
    switch.set_active(false).unwrap();
    let stopped = switch.snapshot();
    assert!(!stopped.animating && !stopped.active);
    assert_eq!(
        stopped.handle_position, 0.875,
        "a same-active stop keeps the handle where it is"
    );
    assert_eq!(stopped.pending_request, None);
    assert_eq!(
        log.take().last().map(String::as_str),
        Some("Visual false->false state false"),
        "the stop is visual only"
    );
    switch.advance_frame(60 * MS).unwrap();
    assert_eq!(
        switch.snapshot(),
        stopped,
        "frames after the stop do nothing"
    );
    switch.activate().unwrap();
    switch.advance_frame(100 * MS).unwrap();
    switch.advance_frame(200 * MS).unwrap();
    assert_eq!(
        switch.snapshot().handle_position,
        1.0,
        "100 ms is not yet past the end"
    );
    assert!(
        !switch.is_active(),
        "active changes only strictly after the duration"
    );
    switch.advance_frame(201 * MS).unwrap();
    assert!(switch.is_active() && !switch.snapshot().animating);
    let mut off = switch.snapshot();
    off.state = false;
    assert_eq!(
        show(off.handle_bounds(content).unwrap()),
        "31,4 20x20",
        "the handle follows position, not state"
    );
    switch.activate().unwrap();
    switch.advance_frame(300 * MS).unwrap();
    switch.widget().destroy();
    let dead = switch.snapshot();
    assert!(!dead.animating);
    switch.advance_frame(400 * MS).unwrap();
    assert_eq!(
        switch.snapshot(),
        dead,
        "a destroyed switch takes no frames"
    );
}

#[test]
fn radio_groups_commit_membership_before_notifications_and_forget_destroyed_members() {
    let a = RadioButton::new("a");
    let b = RadioButton::new_from("b", &a).unwrap();
    let c = RadioButton::new_from("c", &a).unwrap();
    let log = Log::default();
    for (radio, name) in [(&a, "a"), (&b, "b"), (&c, "c")] {
        radio.widget().show().unwrap();
        let (sink, weak) = (log.clone(), radio.downgrade());
        radio.connect_group_changed(move |change| {
            let count = |snapshot: &Option<hex_toolkit::radio_button::RadioGroupSnapshot>| {
                snapshot.as_ref().map(|group| group.members.len())
            };
            // Membership is committed before the callback runs.
            let live = weak
                .upgrade()
                .and_then(|radio| radio.group_snapshot().ok())
                .map(|group| group.members.len());
            sink.push(format!(
                "{name} {:?} {:?}->{:?} live {:?}",
                change.cause,
                count(&change.previous),
                count(&change.current),
                live
            ));
        });
    }
    b.join_group(None).unwrap();
    assert_eq!(log.take(), ["b Membership Some(3)->Some(1) live Some(1)"]);
    assert!(b.is_active(), "a fresh singleton's member is active");
    c.join_group(Some(&b)).unwrap();
    assert_eq!(
        log.take(),
        [
            "c Membership Some(2)->Some(2) live Some(2)",
            "a SingletonBoundary Some(2)->Some(1) live Some(1)",
            "b SingletonBoundary Some(1)->Some(2) live Some(2)"
        ]
    );
    let group = c.group_snapshot().unwrap();
    assert_eq!(
        group
            .members
            .iter()
            .map(|member| member.id)
            .collect::<Vec<_>>(),
        [c.id(), b.id()],
        "head first"
    );
    assert!(
        b.is_active() && !c.is_active(),
        "joining an existing group does not steal the selection"
    );
    let revision = b.group_snapshot().unwrap();
    c.join_group(Some(&b)).unwrap();
    assert_eq!(
        b.group_snapshot().unwrap(),
        revision,
        "joining the same group is a no-op"
    );
    assert!(log.names().is_empty());
    b.set_active(false).unwrap();
    assert!(b.is_active(), "the sole selected member stays selected");
    b.widget().destroy();
    assert_eq!(
        log.take(),
        [
            "c Destroyed Some(2)->Some(1) live Some(1)",
            "b Destroyed Some(2)->None live None"
        ],
        "as gtk_radio_button_destroy: the surviving singleton, then the destroyed member itself"
    );
    let survivors = c.group_snapshot().unwrap();
    assert!(
        survivors.members.iter().all(|member| !member.active),
        "no fallback selection"
    );
    assert_eq!(
        b.group_snapshot(),
        Err(RadioButtonError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(
        b.set_active(true),
        Err(RadioButtonError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(
        c.join_group(Some(&b)),
        Err(RadioButtonError::Widget(WidgetError::Destroyed))
    );
    assert!(b.is_active(), "the destroyed member keeps its last state");
    let weak = a.downgrade();
    drop(a);
    assert!(weak.upgrade().is_none());
    assert!(log.names().is_empty(), "a last-owner drop emits nothing");
    c.set_active(true).unwrap();
    assert!(c.is_active());
}

#[test]
fn check_presentation_commits_before_callbacks_and_freezes_at_destroy() {
    let check = CheckButton::new("Check");
    check.widget().show().unwrap();
    let log = Log::default();
    let (sink, weak) = (log.clone(), check.downgrade());
    check
        .connect_presentation_changed(move |change| {
            let live = weak.upgrade().unwrap().presentation();
            sink.push(format!(
                "{:?}->{:?} live {:?}",
                change.previous.direction, change.current.direction, live.direction
            ));
            if change.current.direction == WidgetLayoutDirection::RightToLeft && !live.inconsistent
            {
                weak.upgrade().unwrap().set_inconsistent(true).unwrap();
            }
        })
        .unwrap();
    check
        .set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    assert_eq!(
        log.take(),
        [
            "LeftToRight->RightToLeft live RightToLeft",
            "RightToLeft->RightToLeft live RightToLeft"
        ],
        "the nested inconsistent change is a separate later commit"
    );
    assert!(check.presentation().inconsistent);
    check.set_active(true).unwrap();
    check.widget().destroy();
    assert!(check.set_inconsistent(false).is_err());
    assert!(check.set_draw_indicator(false).is_err());
    assert!(
        check
            .set_direction(WidgetLayoutDirection::LeftToRight)
            .is_err()
    );
    assert!(check.set_active(false).is_err());
    assert!(check.connect_presentation_changed(|_| {}).is_err());
    let snapshot = check.snapshot();
    assert!(
        snapshot.active
            && snapshot.presentation.inconsistent
            && snapshot.presentation.draw_indicator
    );
    assert!(log.names().is_empty());
}

/// Records each class activation and the URI it reads at that moment.
struct RecordingLinks(Log);

impl LinkButtonClass for RecordingLinks {
    fn activate_link(&self, link: &LinkButton) -> bool {
        self.0.push(format!("class {}", link.get_uri()));
        true
    }
}

#[test]
fn link_activation_rereads_the_uri_after_handlers_and_click_forwarding_is_weak() {
    let log = Log::default();
    let link = LinkButton::with_class(
        "https://example.invalid/a",
        None,
        Rc::new(RecordingLinks(log.clone())),
    )
    .unwrap();
    link.widget().show().unwrap();
    let sink = log.clone();
    let handler = link.connect_activate_link(move |link| {
        sink.push(format!("handler {}", link.get_uri()));
        link.set_uri("https://example.invalid/b").unwrap();
        false
    });
    assert!(link.activate_link().unwrap());
    assert_eq!(
        log.take(),
        [
            "handler https://example.invalid/a",
            "class https://example.invalid/b"
        ],
        "the class reads the URI a handler changed"
    );
    assert!(link.disconnect_activate_link(handler));
    link.button().clicked().unwrap();
    assert_eq!(
        log.take(),
        ["class https://example.invalid/b"],
        "Button clicks forward to activate-link"
    );
    let sink = log.clone();
    link.connect_activate_link(move |link| {
        sink.push("destroying".to_owned());
        link.widget().destroy();
        false
    });
    assert!(matches!(
        link.activate_link(),
        Err(LinkButtonError::Widget(WidgetError::Destroyed))
    ));
    assert_eq!(
        log.take(),
        ["destroying"],
        "a link destroyed by a handler skips the class"
    );
    assert!(matches!(
        link.set_uri("https://example.invalid/c"),
        Err(LinkButtonError::Widget(WidgetError::Destroyed))
    ));
    assert!(matches!(
        link.set_visited(true),
        Err(LinkButtonError::Widget(WidgetError::Destroyed))
    ));
    assert_eq!(&*link.get_uri(), "https://example.invalid/b");
    // A Button clone does not keep the link: clicks after the link drops reach no class.
    let other = LinkButton::with_class(
        "https://example.invalid/x",
        Some("X"),
        Rc::new(RecordingLinks(log.clone())),
    )
    .unwrap();
    other.widget().show().unwrap();
    let button = other.button().clone();
    let weak = other.downgrade();
    drop(other);
    assert!(weak.upgrade().is_none(), "the button does not own its link");
    button.clicked().unwrap();
    assert!(log.names().is_empty());
}
