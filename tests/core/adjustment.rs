//! Module: hex_toolkit::tests::adjustment
//! Purpose: Verify numeric fixtures, signal sequencing and local adjustment ownership.
//! Created: 2026-10-05
//! Architecture: Pure Rust acceptance fixtures exercise the numeric adjustment
//! contract independently of GObject, rendering, native widgets or animation.

use hex_toolkit::{Adjustment, AdjustmentError, AdjustmentSnapshot};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
enum Event {
    Changed(AdjustmentSnapshot),
    Value(AdjustmentSnapshot),
}

fn observe(adjustment: &Adjustment) -> Rc<RefCell<Vec<Event>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let changed = events.clone();
    adjustment.connect_changed(move |snapshot| changed.borrow_mut().push(Event::Changed(*snapshot)));
    let value = events.clone();
    adjustment.connect_value_changed(move |snapshot| value.borrow_mut().push(Event::Value(*snapshot)));
    events
}

fn scroll_fixture() -> Adjustment {
    // A visible ten-unit page initially covering [20, 30] in a hundred-unit range.
    Adjustment::new(20.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap()
}

#[test]
fn constructor_getters_snapshot_and_clone_preserve_owned_numeric_properties() {
    let adjustment = Adjustment::new(37.5, -10.0, 100.0, -2.0, 7.0, 12.0).unwrap();
    let expected = AdjustmentSnapshot {
        value: 37.5, lower: -10.0, upper: 100.0,
        step_increment: -2.0, page_increment: 7.0, page_size: 12.0,
    };
    assert_eq!(adjustment.snapshot(), expected);
    assert_eq!(adjustment.get_value(), 37.5);
    assert_eq!(adjustment.get_lower(), -10.0);
    assert_eq!(adjustment.get_upper(), 100.0);
    assert_eq!(adjustment.get_step_increment(), -2.0);
    assert_eq!(adjustment.get_page_increment(), 7.0);
    assert_eq!(adjustment.get_page_size(), 12.0);
    let clone = adjustment.clone();
    clone.set_value(40.0).unwrap();
    assert_eq!(adjustment.get_value(), 40.0);
    assert_eq!(expected.value, 37.5);
}

#[test]
fn constructor_clamps_to_page_adjusted_range_and_oversized_page_collapses_to_lower() {
    // Values below/within/above the effective [10, 75] range.
    for (input, expected) in [(-50.0, 10.0), (30.0, 30.0), (1000.0, 75.0)] {
        let adjustment = Adjustment::new(input, 10.0, 100.0, 1.0, 10.0, 25.0).unwrap();
        assert_eq!(adjustment.get_value(), expected);
    }
    let oversized = Adjustment::new(50.0, 10.0, 20.0, 0.0, 0.0, 100.0).unwrap();
    assert_eq!(oversized.get_value(), 10.0);
    let collapsed = Adjustment::new(-100.0, 5.0, 5.0, 1.0, 2.0, 0.0).unwrap();
    assert_eq!(collapsed.get_value(), 5.0);
}

#[test]
fn set_value_emits_only_after_a_distinct_clamped_value_is_committed() {
    let adjustment = scroll_fixture();
    let events = observe(&adjustment);
    adjustment.set_value(-5.0).unwrap();
    assert_eq!(adjustment.get_value(), 0.0);
    adjustment.set_value(-100.0).unwrap();
    assert_eq!(events.borrow().len(), 1);
    adjustment.set_value(100.0).unwrap();
    assert_eq!(adjustment.get_value(), 90.0);
    let values: Vec<_> = events.borrow().iter().map(|event| match event {
        Event::Value(snapshot) => snapshot.value,
        Event::Changed(_) => panic!("set_value must not emit changed"),
    }).collect();
    assert_eq!(values, [0.0, 90.0]);
}

#[test]
fn individual_bounds_and_page_setters_do_not_reclamp_an_existing_value() {
    // Equal assignments must retain state and emit neither callback registry.
    let adjustment = scroll_fixture();
    let events = observe(&adjustment);
    adjustment.set_lower(0.0).unwrap();
    adjustment.set_upper(100.0).unwrap();
    adjustment.set_step_increment(1.0).unwrap();
    adjustment.set_page_increment(10.0).unwrap();
    adjustment.set_page_size(10.0).unwrap();
    assert!(events.borrow().is_empty());

    let adjustment = Adjustment::new(80.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
    let events = observe(&adjustment);
    adjustment.set_upper(40.0).unwrap();
    adjustment.set_lower(30.0).unwrap();
    adjustment.set_page_size(100.0).unwrap();
    adjustment.set_step_increment(-4.0).unwrap();
    adjustment.set_page_increment(-9.0).unwrap();
    assert_eq!(adjustment.get_value(), 80.0);
    assert_eq!(events.borrow().len(), 5);
    assert!(events.borrow().iter().all(|event| matches!(event, Event::Changed(snapshot) if snapshot.value == 80.0)));
    adjustment.set_value(80.0).unwrap();
    assert_eq!(adjustment.get_value(), 30.0);
    assert_eq!(events.borrow().len(), 6);
    assert!(matches!(events.borrow()[5], Event::Value(snapshot) if snapshot.value == 30.0));
}

#[test]
fn configure_batches_committed_properties_before_changed_then_value_changed() {
    let adjustment = scroll_fixture();
    let events = observe(&adjustment);
    let weak = adjustment.downgrade();
    adjustment.connect_changed(move |payload| assert_eq!(weak.upgrade().unwrap().snapshot(), *payload));
    adjustment.configure(100.0, 10.0, 90.0, -2.0, 7.0, 20.0).unwrap();
    let expected = AdjustmentSnapshot {
        value: 70.0, lower: 10.0, upper: 90.0,
        step_increment: -2.0, page_increment: 7.0, page_size: 20.0,
    };
    assert_eq!(adjustment.snapshot(), expected);
    assert_eq!(*events.borrow(), [Event::Changed(expected), Event::Value(expected)]);
}

#[test]
fn configure_identical_or_only_value_arguments_still_emit_changed() {
    let adjustment = scroll_fixture();
    let events = observe(&adjustment);
    let original = adjustment.snapshot();
    adjustment.configure(20.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
    assert_eq!(*events.borrow(), [Event::Changed(original)]);
    events.borrow_mut().clear();
    adjustment.configure(30.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
    let updated = adjustment.snapshot();
    assert_eq!(*events.borrow(), [Event::Changed(updated), Event::Value(updated)]);
}

#[test]
fn clamp_page_fixture_covers_visible_left_right_oversized_and_clipped_requests() {
    for (lower, upper, expected, emitted) in [
        (22.0, 27.0, 20.0, false),
        (35.0, 40.0, 30.0, true),
        (12.0, 18.0, 12.0, true),
        (15.0, 50.0, 15.0, true),
        (-100.0, -50.0, 0.0, true),
        (150.0, 200.0, 90.0, true),
    ] {
        let adjustment = scroll_fixture();
        let events = observe(&adjustment);
        adjustment.clamp_page(lower, upper).unwrap();
        assert_eq!(adjustment.get_value(), expected);
        assert_eq!(events.borrow().len(), usize::from(emitted));
        assert!(events.borrow().iter().all(|event| matches!(event, Event::Value(_))));
    }
}

#[test]
fn clamp_page_emits_when_two_moves_restore_the_original_value() {
    let adjustment = scroll_fixture();
    let events = observe(&adjustment);
    let original = adjustment.snapshot();
    // Page end moves value to 40, then page start moves it back to 20.
    adjustment.clamp_page(20.0, 50.0).unwrap();
    assert_eq!(adjustment.snapshot(), original);
    assert_eq!(*events.borrow(), [Event::Value(original)]);
}

#[test]
fn zero_and_oversized_pages_have_explicit_clamp_page_fixtures() {
    let scalar = Adjustment::new(20.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    let events = observe(&scalar);
    scalar.clamp_page(30.0, 40.0).unwrap();
    assert_eq!(scalar.get_value(), 30.0);
    assert_eq!(events.borrow().len(), 1);
    let oversized = Adjustment::new(50.0, 0.0, 100.0, 1.0, 10.0, 200.0).unwrap();
    assert_eq!(oversized.get_value(), 0.0);
    let events = observe(&oversized);
    oversized.clamp_page(50.0, 90.0).unwrap();
    assert!(events.borrow().is_empty());
    assert_eq!(oversized.get_value(), 0.0);
}

#[test]
fn minimum_increment_preserves_sign_ignores_zero_and_breaks_ties_with_page() {
    for (step, page, expected) in [
        (-2.0, 7.0, -2.0), (-9.0, 3.0, 3.0),
        (4.0, -4.0, -4.0), (-4.0, 4.0, 4.0),
        (0.0, -3.0, -3.0), (-5.0, 0.0, -5.0), (0.0, 0.0, 0.0),
    ] {
        let adjustment = Adjustment::new(0.0, 0.0, 1.0, step, page, 0.0).unwrap();
        assert_eq!(adjustment.get_minimum_increment(), expected);
    }
    let zero = Adjustment::new(0.0, -1.0, 1.0, -0.0, -0.0, 0.0).unwrap();
    assert_eq!(zero.get_minimum_increment().to_bits(), 0.0f64.to_bits());
}

#[test]
fn finite_extremes_and_equal_signed_zero_never_store_nonfinite_or_spurious_changes() {
    let negative = Adjustment::new(0.0, -f64::MAX, -f64::MAX / 2.0, 1.0, 2.0, f64::MAX).unwrap();
    assert_eq!(negative.get_value(), -f64::MAX);
    negative.set_value(f64::MAX).unwrap();
    assert_eq!(negative.get_value(), -f64::MAX);
    let events = observe(&negative);
    negative.clamp_page(-f64::MAX, -f64::MAX / 2.0).unwrap();
    assert!(events.borrow().is_empty());
    let large = Adjustment::new(f64::MAX / 2.0, 0.0, f64::MAX, 1.0, 2.0, 0.0).unwrap();
    large.set_page_size(f64::MAX).unwrap();
    let events = observe(&large);
    large.clamp_page(f64::MAX / 2.0, f64::MAX).unwrap();
    assert!(events.borrow().is_empty());
    assert!(large.get_value().is_finite());
    // GTK's CLAMP keeps a negative zero; it compares equal to zero and never signals.
    let zero = Adjustment::new(-0.0, -1.0, 1.0, -0.0, 0.0, 0.0).unwrap();
    assert_eq!(zero.get_value(), 0.0);
    let events = observe(&zero);
    zero.set_value(-0.0).unwrap();
    assert!(events.borrow().is_empty());
    zero.configure(-0.0, -1.0, 1.0, -0.0, 0.0, 0.0).unwrap();
    assert_eq!(zero.get_value(), 0.0);
}

#[test]
fn invalid_constructor_and_configure_inputs_are_rejected_atomically() {
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(Adjustment::new(invalid, 0.0, 100.0, 1.0, 10.0, 10.0), Err(AdjustmentError::NonFinite)));
    }
    // Like gtk_adjustment_new, crossed bounds and a negative page size are stored raw; the
    // initial value clamps to the upper limit first, then to lower.
    let crossed = Adjustment::new(0.0, 10.0, 0.0, 1.0, 10.0, 0.0).unwrap();
    assert_eq!((crossed.get_lower(), crossed.get_upper(), crossed.get_value()), (10.0, 0.0, 10.0));
    let negative_page = Adjustment::new(0.0, 0.0, 10.0, 1.0, 10.0, -1.0).unwrap();
    assert_eq!(negative_page.get_page_size(), -1.0);
    let adjustment = scroll_fixture();
    let original = adjustment.snapshot();
    let events = observe(&adjustment);
    for field in 0..6 {
        let mut inputs = [30.0, 0.0, 100.0, 1.0, 10.0, 10.0];
        inputs[field] = f64::NAN;
        assert_eq!(adjustment.configure(inputs[0], inputs[1], inputs[2], inputs[3], inputs[4], inputs[5]).unwrap_err(), AdjustmentError::NonFinite);
        assert_eq!(adjustment.snapshot(), original);
    }
    assert_eq!(adjustment.snapshot(), original);
    assert!(events.borrow().is_empty());
    adjustment.configure(30.0, 50.0, 40.0, 1.0, 10.0, -1.0).unwrap();
    assert_eq!((adjustment.get_lower(), adjustment.get_upper()), (50.0, 40.0));
    assert_eq!(adjustment.get_page_size(), -1.0);
    assert_eq!(adjustment.get_value(), 50.0);
}

#[test]
fn invalid_setter_and_page_inputs_leave_out_of_range_state_and_events_untouched() {
    let adjustment = scroll_fixture();
    adjustment.set_upper(10.0).unwrap();
    let original = adjustment.snapshot();
    let events = observe(&adjustment);
    for result in [
        adjustment.set_value(f64::NAN),
        adjustment.set_lower(f64::NEG_INFINITY),
        adjustment.set_upper(f64::INFINITY),
        adjustment.set_step_increment(f64::NAN),
        adjustment.set_page_increment(f64::INFINITY),
        adjustment.set_page_size(f64::NAN),
        adjustment.clamp_page(f64::NAN, 5.0),
        adjustment.clamp_page(0.0, f64::INFINITY),
    ] {
        assert_eq!(result.unwrap_err(), AdjustmentError::NonFinite);
    }
    assert_eq!(adjustment.clamp_page(5.0, 4.0).unwrap_err(), AdjustmentError::InvertedPage);
    assert_eq!(adjustment.snapshot(), original);
    assert!(events.borrow().is_empty());
    // Finite crossed bounds and negative page sizes are stored raw, as GTK's setters do,
    // without moving the existing value.
    adjustment.set_lower(11.0).unwrap();
    adjustment.set_upper(-1.0).unwrap();
    adjustment.set_page_size(-1.0).unwrap();
    assert_eq!((adjustment.get_lower(), adjustment.get_upper()), (11.0, -1.0));
    assert_eq!(adjustment.get_page_size(), -1.0);
    assert_eq!(adjustment.get_value(), original.value);
}

#[test]
fn manual_signals_deliver_current_snapshots_without_mutating_values() {
    let adjustment = scroll_fixture();
    let events = observe(&adjustment);
    let expected = adjustment.snapshot();
    adjustment.changed();
    adjustment.value_changed();
    assert_eq!(adjustment.snapshot(), expected);
    assert_eq!(*events.borrow(), [Event::Changed(expected), Event::Value(expected)]);
}

#[test]
fn changed_callback_reentry_is_safe_and_outer_value_signal_observes_current_state() {
    let adjustment = scroll_fixture();
    let events = observe(&adjustment);
    let weak = adjustment.downgrade();
    adjustment.connect_changed(move |snapshot| {
        assert_eq!(snapshot.value, 40.0);
        weak.upgrade().unwrap().set_value(50.0).unwrap();
    });
    adjustment.configure(40.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
    let final_state = adjustment.snapshot();
    let mut initial_state = final_state;
    initial_state.value = 40.0;
    assert_eq!(final_state.value, 50.0);
    assert_eq!(*events.borrow(), [Event::Changed(initial_state), Event::Value(final_state), Event::Value(final_state)]);
}

#[test]
fn value_callback_reentry_does_not_borrow_panic_or_restore_a_stale_value() {
    let adjustment = scroll_fixture();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let values = seen.clone();
    let weak = adjustment.downgrade();
    adjustment.connect_value_changed(move |snapshot| {
        values.borrow_mut().push(snapshot.value);
        if snapshot.value == 30.0 {
            weak.upgrade().unwrap().set_value(40.0).unwrap();
        }
    });
    adjustment.set_value(30.0).unwrap();
    assert_eq!(adjustment.get_value(), 40.0);
    assert_eq!(*seen.borrow(), [30.0, 40.0]);
}

#[test]
fn foreign_cross_signal_and_removed_handler_ids_cannot_disconnect_other_observers() {
    let adjustment = scroll_fixture();
    let other = scroll_fixture();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let trace = calls.clone();
    let changed = adjustment.connect_changed(move |_| trace.borrow_mut().push("changed"));
    let trace = calls.clone();
    let value = adjustment.connect_value_changed(move |_| trace.borrow_mut().push("value"));
    let trace = calls.clone();
    let foreign = other.connect_changed(move |_| trace.borrow_mut().push("foreign"));
    assert!(!adjustment.disconnect_changed(value));
    assert!(!adjustment.disconnect_value_changed(changed));
    assert!(!adjustment.disconnect_changed(foreign));
    adjustment.changed();
    adjustment.value_changed();
    assert!(adjustment.disconnect_changed(changed));
    assert!(!adjustment.disconnect_changed(changed));
    assert!(adjustment.disconnect_value_changed(value));
    adjustment.changed();
    other.changed();
    assert_eq!(*calls.borrow(), ["changed", "value", "foreign"]);
}

struct DropCounter(Rc<Cell<usize>>);

impl Drop for DropCounter {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[test]
fn weak_handles_do_not_keep_models_alive_and_last_owner_releases_callback_captures() {
    let drops = Rc::new(Cell::new(0));
    let weak;
    {
        let adjustment = scroll_fixture();
        weak = adjustment.downgrade();
        let captured = DropCounter(drops.clone());
        let weak_capture = weak.clone();
        adjustment.connect_changed(move |_| {
            let _capture = &captured;
            assert!(weak_capture.upgrade().is_some());
        });
        let clone = adjustment.clone();
        drop(adjustment);
        assert!(weak.upgrade().is_some());
        clone.changed();
        assert_eq!(drops.get(), 0);
    }
    assert!(weak.upgrade().is_none());
    assert_eq!(drops.get(), 1);
}
