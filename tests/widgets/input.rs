//! Module: hex_toolkit.tests.input
//! Purpose: Independently verify local hit testing, capture, focus and dispatch.
//! Created: 2026-10-05
//! Architecture: Public synthetic input APIs are checked using half-open pixel
//! fixtures, callback traces and weak ownership probes. No operating-system
//! events, native focus, hierarchy, accessibility or GTK class parity is tested.

use hex_toolkit::{ActivationKey, Button, FocusDirection,
    InputError, InputOutcome, InputRouter, PixelRect, ToggleButton,
    WidgetError};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TARGET_LABEL: &str = "Target";
const ORIGIN_X: i64 = -10;
const ORIGIN_Y: i64 = -20;
const WIDTH: u32 = 20;
const HEIGHT: u32 = 30;
const INSIDE_X: i64 = 0;
const INSIDE_Y: i64 = 0;
const RIGHT_EDGE: i64 = ORIGIN_X + WIDTH as i64;
const BOTTOM_EDGE: i64 = ORIGIN_Y + HEIGHT as i64;
const MOVED_X: i64 = 100;
const MOVED_Y: i64 = 200;

fn bounds() -> PixelRect {
    PixelRect::new(ORIGIN_X, ORIGIN_Y, WIDTH, HEIGHT).unwrap()
}

fn visible_button() -> Button {
    let button = Button::new(TARGET_LABEL);
    button.widget().set_visible(true).unwrap();
    button
}

#[test]
fn empty_router_ignores_pointer_keyboard_and_focus_requests() {
    let router = InputRouter::new();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), None);
    assert_eq!(router.focused(), None);
    assert_eq!(router.captured(), None);
    assert_eq!(router.pointer_press(INSIDE_X, INSIDE_Y).unwrap(), InputOutcome::Ignored);
    assert_eq!(router.pointer_move(INSIDE_X, INSIDE_Y), InputOutcome::Ignored);
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Ignored);
    assert_eq!(router.key_activate(ActivationKey::Space), InputOutcome::Ignored);
    assert_eq!(router.focus_next(FocusDirection::Forward), None);
    assert_eq!(router.focus_next(FocusDirection::Backward), None);
    assert_eq!(router.set_focus(None), Ok(false));
}

#[test]
fn hit_tests_use_half_open_negative_origin_bounds_without_overflow() {
    let router = InputRouter::new();
    let button = visible_button();
    let target = router.register_button(&button, bounds()).unwrap();
    assert_eq!(router.hit_test(ORIGIN_X, ORIGIN_Y), Some(target));
    assert_eq!(router.hit_test(RIGHT_EDGE - 1, BOTTOM_EDGE - 1), Some(target));
    assert_eq!(router.hit_test(RIGHT_EDGE, ORIGIN_Y), None);
    assert_eq!(router.hit_test(ORIGIN_X, BOTTOM_EDGE), None);
    assert_eq!(router.hit_test(ORIGIN_X - 1, ORIGIN_Y), None);
    assert_eq!(router.hit_test(ORIGIN_X, ORIGIN_Y - 1), None);
    assert_eq!(router.hit_test(i64::MIN, i64::MIN), None);
    assert_eq!(router.hit_test(i64::MAX, i64::MAX), None);
}

#[test]
fn latest_registration_is_topmost_and_unavailable_targets_are_skipped() {
    let router = InputRouter::new();
    let bottom = visible_button();
    let upper = visible_button();
    let top = visible_button();
    let bottom_id = router.register_button(&bottom, bounds()).unwrap();
    let upper_id = router.register_button(&upper, bounds()).unwrap();
    let top_id = router.register_button(&top, bounds()).unwrap();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), Some(top_id));
    top.widget().set_visible(false).unwrap();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), Some(upper_id));
    upper.widget().set_sensitive(false).unwrap();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), Some(bottom_id));
    bottom.widget().destroy();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), None);
    upper.widget().set_sensitive(true).unwrap();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), Some(upper_id));
    drop(upper);
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), None);
}

#[test]
fn empty_bounds_receive_no_pointer_hits_but_remain_keyboard_focusable() {
    let router = InputRouter::new();
    let button = visible_button();
    let empty = PixelRect::new(ORIGIN_X, ORIGIN_Y, 0, HEIGHT).unwrap();
    let id = router.register_button(&button, empty).unwrap();
    assert_eq!(router.hit_test(ORIGIN_X, ORIGIN_Y), None);
    assert_eq!(router.pointer_press(ORIGIN_X, ORIGIN_Y).unwrap(), InputOutcome::Ignored);
    assert_eq!(router.focus_next(FocusDirection::Forward), Some(id));
    assert_eq!(router.key_activate(ActivationKey::Space), InputOutcome::Activated(id));
}

#[test]
fn registration_bounds_and_removed_handles_are_checked() {
    let router = InputRouter::new();
    let foreign_router = InputRouter::new();
    let button = visible_button();
    let local = router.register_button(&button, bounds()).unwrap();
    let foreign = foreign_router.register_button(&button, bounds()).unwrap();
    assert_ne!(local, foreign);
    assert!(!router.unregister(foreign));
    assert_eq!(router.set_bounds(foreign, bounds()), Err(InputError::UnknownTarget));
    assert_eq!(router.set_focus(Some(foreign)), Err(InputError::UnknownTarget));
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), Some(local));
    assert!(router.unregister(local));
    assert!(!router.unregister(local));
    assert_eq!(router.set_bounds(local, bounds()), Err(InputError::UnknownTarget));
    assert_eq!(router.set_focus(Some(local)), Err(InputError::UnknownTarget));
    let replacement = router.register_button(&button, bounds()).unwrap();
    assert_ne!(local, replacement);
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), Some(replacement));
}

#[test]
fn pointer_press_focuses_without_clicking_and_release_activates_exactly_once() {
    {
        let router = InputRouter::new();
        let button = visible_button();
        let id = router.register_button(&button, bounds()).unwrap();
        router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
        assert_eq!(router.pointer_press(RIGHT_EDGE, BOTTOM_EDGE), Err(InputError::CaptureAlreadyActive));
        assert_eq!(router.captured(), Some(id));
        assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Activated(id));
    }

    let router = InputRouter::new();
    let button = visible_button();
    let count = Rc::new(Cell::new(0));
    let observed = count.clone();
    button.connect_clicked(move |_| observed.set(observed.get() + 1)).unwrap();
    let id = router.register_button(&button, bounds()).unwrap();
    assert_eq!(router.pointer_press(INSIDE_X, INSIDE_Y).unwrap(), InputOutcome::Captured(id));
    assert_eq!(router.focused(), Some(id));
    assert_eq!(router.captured(), Some(id));
    assert_eq!(count.get(), 0);
    assert_eq!(router.pointer_move(INSIDE_X, INSIDE_Y), InputOutcome::CaptureContinues(id));
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Activated(id));
    assert_eq!(router.captured(), None);
    assert_eq!(count.get(), 1);
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Ignored);
    assert_eq!(count.get(), 1);
}

#[test]
fn drag_out_cancels_permanently_even_when_pointer_reenters() {
    let router = InputRouter::new();
    let button = visible_button();
    button.connect_clicked(|_| panic!("cancelled capture must not click")).unwrap();
    let id = router.register_button(&button, bounds()).unwrap();
    router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
    assert_eq!(router.pointer_move(RIGHT_EDGE, INSIDE_Y), InputOutcome::Cancelled(id));
    assert_eq!(router.captured(), None);
    assert_eq!(router.focused(), Some(id));
    assert_eq!(router.pointer_move(INSIDE_X, INSIDE_Y), InputOutcome::Ignored);
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Ignored);
    assert_eq!(router.pointer_press(INSIDE_X, INSIDE_Y).unwrap(), InputOutcome::Captured(id));
    assert_eq!(router.pointer_release(INSIDE_X, BOTTOM_EDGE), InputOutcome::Cancelled(id));
    assert_eq!(router.captured(), None);
}

#[test]
fn release_routes_to_original_capture_even_if_another_target_becomes_topmost() {
    let router = InputRouter::new();
    let original = visible_button();
    let later = visible_button();
    let original_id = router.register_button(&original, bounds()).unwrap();
    router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
    let later_id = router.register_button(&later, bounds()).unwrap();
    later.connect_clicked(|_| panic!("new topmost target must not steal capture")).unwrap();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), Some(later_id));
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Activated(original_id));
}

#[test]
fn changed_bounds_apply_to_hit_tests_and_existing_capture_without_reordering() {
    let router = InputRouter::new();
    let button = visible_button();
    let id = router.register_button(&button, bounds()).unwrap();
    router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
    let moved = PixelRect::new(MOVED_X, MOVED_Y, WIDTH, HEIGHT).unwrap();
    router.set_bounds(id, moved).unwrap();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), None);
    assert_eq!(router.hit_test(MOVED_X, MOVED_Y), Some(id));
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Cancelled(id));
    assert_eq!(router.pointer_press(MOVED_X, MOVED_Y).unwrap(), InputOutcome::Captured(id));
    assert_eq!(router.pointer_release(MOVED_X, MOVED_Y), InputOutcome::Activated(id));
}

#[test]
fn focus_traversal_wraps_and_skips_hidden_insensitive_destroyed_and_dropped_targets() {
    let router = InputRouter::new();
    let first = visible_button();
    let hidden = Button::new(TARGET_LABEL);
    let insensitive = visible_button();
    insensitive.widget().set_sensitive(false).unwrap();
    let destroyed = visible_button();
    let dropped = visible_button();
    let last = visible_button();
    let first_id = router.register_button(&first, bounds()).unwrap();
    router.register_button(&hidden, bounds()).unwrap();
    router.register_button(&insensitive, bounds()).unwrap();
    router.register_button(&destroyed, bounds()).unwrap();
    router.register_button(&dropped, bounds()).unwrap();
    let last_id = router.register_button(&last, bounds()).unwrap();
    destroyed.widget().destroy();
    drop(dropped);
    assert_eq!(router.focus_next(FocusDirection::Forward), Some(first_id));
    assert_eq!(router.focus_next(FocusDirection::Forward), Some(last_id));
    assert_eq!(router.focus_next(FocusDirection::Forward), Some(first_id));
    assert_eq!(router.focus_next(FocusDirection::Backward), Some(last_id));
    assert_eq!(router.set_focus(None), Ok(true));
    assert_eq!(router.focus_next(FocusDirection::Backward), Some(last_id));
}

#[test]
fn explicit_focus_deduplicates_and_refusal_preserves_valid_focus() {
    let router = InputRouter::new();
    let first = visible_button();
    let second = Button::new(TARGET_LABEL);
    let first_id = router.register_button(&first, bounds()).unwrap();
    let second_id = router.register_button(&second, bounds()).unwrap();
    assert_eq!(router.set_focus(Some(first_id)), Ok(true));
    assert_eq!(router.set_focus(Some(first_id)), Ok(false));
    assert_eq!(router.set_focus(Some(second_id)), Err(InputError::UnavailableTarget));
    assert_eq!(router.focused(), Some(first_id));
    second.widget().set_visible(true).unwrap();
    assert_eq!(router.set_focus(Some(second_id)), Ok(true));
    assert_eq!(router.set_focus(None), Ok(true));
    assert_eq!(router.set_focus(None), Ok(false));
}

#[test]
fn space_and_enter_activate_only_the_focused_target_once_per_call() {
    let router = InputRouter::new();
    let focused = visible_button();
    let other = visible_button();
    let trace = Rc::new(RefCell::new(Vec::new()));
    let observed = trace.clone();
    focused.connect_clicked(move |_| observed.borrow_mut().push("focused")).unwrap();
    other.connect_clicked(|_| panic!("unfocused widget must not activate")).unwrap();
    let focused_id = router.register_button(&focused, bounds()).unwrap();
    router.register_button(&other, bounds()).unwrap();
    router.set_focus(Some(focused_id)).unwrap();
    assert_eq!(router.key_activate(ActivationKey::Space), InputOutcome::Activated(focused_id));
    assert_eq!(router.key_activate(ActivationKey::Enter), InputOutcome::Activated(focused_id));
    assert_eq!(*trace.borrow(), vec!["focused", "focused"]);
    router.set_focus(None).unwrap();
    assert_eq!(router.key_activate(ActivationKey::Enter), InputOutcome::Ignored);
}

#[test]
fn hidden_insensitive_and_destroyed_targets_clear_stale_focus_and_capture() {
    for reason in [WidgetError::Hidden, WidgetError::Insensitive, WidgetError::Destroyed] {
        let router = InputRouter::new();
        let button = visible_button();
        button.connect_clicked(|_| panic!("unavailable target must not click")).unwrap();
        router.register_button(&button, bounds()).unwrap();
        router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
        match reason {
            WidgetError::Hidden => { button.widget().set_visible(false).unwrap(); }
            WidgetError::Insensitive => { button.widget().set_sensitive(false).unwrap(); }
            WidgetError::Destroyed => { button.widget().destroy(); }
            other => panic!("unexpected input interruption fixture: {other:?}"),
        }
        assert_eq!(router.focused(), None);
        assert_eq!(router.captured(), None);
        assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Ignored);
        assert_eq!(router.key_activate(ActivationKey::Space), InputOutcome::Ignored);
    }
}

#[test]
fn registration_never_keeps_targets_alive_and_drop_clears_stale_state() {
    let router = InputRouter::new();
    let button = visible_button();
    let weak = button.downgrade();
    let id = router.register_button(&button, bounds()).unwrap();
    router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
    drop(button);
    assert!(weak.upgrade().is_none());
    assert_eq!(router.focused(), None);
    assert_eq!(router.captured(), None);
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Ignored);
    assert_eq!(router.set_focus(Some(id)), Err(InputError::UnavailableTarget));
    assert!(router.unregister(id));
}

#[test]
fn removal_clears_capture_focus_and_makes_release_harmless() {
    let router = InputRouter::new();
    let button = visible_button();
    button.connect_clicked(|_| panic!("removed target must not click")).unwrap();
    let id = router.register_button(&button, bounds()).unwrap();
    router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
    assert!(router.unregister(id));
    assert_eq!(router.focused(), None);
    assert_eq!(router.captured(), None);
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Ignored);
}

#[test]
fn routed_callbacks_can_remove_target_and_start_another_capture_without_borrow_failure() {
    let router = InputRouter::new();
    let first = visible_button();
    let second = visible_button();
    let first_id = router.register_button(&first, bounds()).unwrap();
    let second_bounds = PixelRect::new(MOVED_X, MOVED_Y, WIDTH, HEIGHT).unwrap();
    let second_id = router.register_button(&second, second_bounds).unwrap();
    let captured_router = router.clone();
    first.connect_clicked(move |_| {
        assert_eq!(captured_router.captured(), None);
        assert!(captured_router.unregister(first_id));
        assert_eq!(captured_router.pointer_press(MOVED_X, MOVED_Y).unwrap(),
            InputOutcome::Captured(second_id));
    }).unwrap();
    router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Activated(first_id));
    assert_eq!(router.focused(), Some(second_id));
    assert_eq!(router.captured(), Some(second_id));
    assert_eq!(router.pointer_release(MOVED_X, MOVED_Y), InputOutcome::Activated(second_id));
}

#[test]
fn callback_destruction_clears_focus_after_keyboard_activation() {
    let router = InputRouter::new();
    let button = visible_button();
    let weak = button.downgrade();
    let id = router.register_button(&button, bounds()).unwrap();
    button.connect_clicked(move |_| { weak.upgrade().unwrap().widget().destroy(); }).unwrap();
    router.set_focus(Some(id)).unwrap();
    assert_eq!(router.key_activate(ActivationKey::Enter), InputOutcome::Activated(id));
    assert_eq!(router.focused(), None);
    assert_eq!(router.key_activate(ActivationKey::Enter), InputOutcome::Ignored);
}

#[test]
fn pointer_and_keyboard_route_toggle_state_before_click_callbacks() {
    let router = InputRouter::new();
    let toggle = ToggleButton::new(TARGET_LABEL);
    toggle.widget().set_visible(true).unwrap();
    let id = router.register_toggle(&toggle, bounds()).unwrap();
    let trace = Rc::new(RefCell::new(Vec::new()));
    let observed = trace.clone();
    toggle.connect_toggled(move |change| observed.borrow_mut().push(("toggled", change.current))).unwrap();
    let observed = trace.clone();
    let weak = toggle.downgrade();
    toggle.connect_clicked(move |_| observed.borrow_mut().push(("clicked", weak.upgrade().unwrap().is_active()))).unwrap();
    router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
    assert_eq!(router.pointer_release(INSIDE_X, INSIDE_Y), InputOutcome::Activated(id));
    assert!(toggle.is_active());
    assert_eq!(router.key_activate(ActivationKey::Space), InputOutcome::Activated(id));
    assert!(!toggle.is_active());
    assert_eq!(*trace.borrow(), vec![
        ("toggled", true), ("clicked", true), ("toggled", false), ("clicked", false),
    ]);
}

#[test]
fn toggle_destroyed_by_toggled_callback_clears_router_state() {
    let router = InputRouter::new();
    let toggle = ToggleButton::new(TARGET_LABEL);
    toggle.widget().set_visible(true).unwrap();
    router.register_toggle(&toggle, bounds()).unwrap();
    let weak = toggle.downgrade();
    toggle.connect_toggled(move |_| { weak.upgrade().unwrap().widget().destroy(); }).unwrap();
    router.pointer_press(INSIDE_X, INSIDE_Y).unwrap();
    router.pointer_release(INSIDE_X, INSIDE_Y);
    assert!(toggle.is_active());
    assert_eq!(router.focused(), None);
    assert_eq!(router.captured(), None);
    assert_eq!(router.register_toggle(&toggle, bounds()), Err(InputError::UnavailableTarget));
}

#[test]
fn router_clones_share_state_and_do_not_own_registered_toggle() {
    let router = InputRouter::new();
    let clone = router.clone();
    let toggle = ToggleButton::new(TARGET_LABEL);
    toggle.widget().set_visible(true).unwrap();
    let weak = toggle.downgrade();
    let id = clone.register_toggle(&toggle, bounds()).unwrap();
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), Some(id));
    assert_eq!(clone.set_focus(Some(id)), Ok(true));
    assert_eq!(router.focused(), Some(id));
    drop(toggle);
    assert!(weak.upgrade().is_none());
    assert_eq!(clone.focused(), None);
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), None);
}

#[test]
fn destroyed_button_registration_fails_without_creating_a_target() {
    let router = InputRouter::new();
    let button = visible_button();
    button.widget().destroy();
    assert_eq!(router.register_button(&button, bounds()), Err(InputError::UnavailableTarget));
    assert_eq!(router.hit_test(INSIDE_X, INSIDE_Y), None);
    assert_eq!(router.focus_next(FocusDirection::Forward), None);
}
