//! Module: hex_toolkit.tests.verify_deep.d04.spin
//! Purpose: Verify GTK 3.24 SpinButton value flow: output before value-changed and notify,
//! clamping, digits, wrap, snap-to-ticks, update policies, numeric filtering, input/output
//! handlers, steps and pages and re-entrant value-changed handlers.
//! Created: 2026-11-17
//! Architecture: Scenarios log output, the entry's changed, value-changed, wrapped and widget
//! notify names into one NameLog; expectations follow gtkspinbutton.c (value_changed runs the
//! output signal, then emits value-changed, then notifies value).

use crate::fixture::NameLog;
use hex_toolkit::range::RangeAction;
use hex_toolkit::spin_button::{
    SpinButton, SpinButtonInput, SpinButtonOutput, SpinButtonUpdatePolicy, SpinType,
};
use std::cell::Cell;
use std::rc::Rc;

const LOWER: f64 = 0.0;
const UPPER: f64 = 10.0;
const STEP: f64 = 0.5;
/// with_range sets the page to ten steps.
const PAGE: f64 = 5.0;

fn spin() -> SpinButton {
    SpinButton::with_range(LOWER, UPPER, STEP).unwrap()
}

fn text(spin: &SpinButton) -> String {
    spin.entry().get_text().unwrap()
}

/// Records "output", "changed" (entry), "value-changed:<v>", "wrapped" and "notify::<name>".
fn record(spin: &SpinButton, log: &NameLog) {
    let sink = log.clone();
    spin.connect_output(move |_| {
        sink.push("output");
        SpinButtonOutput::Unhandled
    });
    let sink = log.clone();
    spin.entry()
        .editable()
        .connect_text_changed(move |_| sink.push("changed"));
    let sink = log.clone();
    spin.connect_value_changed(move |snapshot| {
        sink.push(&format!("value-changed:{}", snapshot.adjustment.value));
    });
    let sink = log.clone();
    spin.connect_wrapped(move |_| sink.push("wrapped"));
    let sink = log.clone();
    spin.widget().connect_notify(None, move |event| {
        if event.name == "value" || event.name == "digits" {
            sink.push(&format!("notify::{}", event.name));
        }
    });
}

fn take(log: &NameLog) -> Vec<String> {
    let names = log.names();
    log.clear();
    names
}

#[test]
fn a_value_change_runs_output_then_value_changed_then_notify_value() {
    let spin = spin();
    let log = NameLog::default();
    record(&spin, &log);
    spin.set_value(2.5).unwrap();
    assert_eq!(
        take(&log),
        ["output", "changed", "value-changed:2.5", "notify::value"]
    );
    assert_eq!(text(&spin), "2.5");

    // An equal value only reformats: output runs, no value-changed.
    spin.entry().set_text("junk").unwrap();
    log.clear();
    spin.set_value(2.5).unwrap();
    assert_eq!(take(&log), ["output", "changed"]);
    assert_eq!(text(&spin), "2.5");
}

#[test]
fn values_clamp_to_the_range_and_digits_reformat_the_text() {
    let spin = spin();
    let log = NameLog::default();
    record(&spin, &log);
    spin.set_value(99.0).unwrap();
    assert_eq!(spin.value(), UPPER);
    assert_eq!(text(&spin), "10.0");
    spin.set_value(-3.0).unwrap();
    assert_eq!(spin.value(), LOWER);
    log.clear();
    spin.set_digits(3).unwrap();
    let names = take(&log);
    assert!(names.contains(&"notify::digits".to_owned()), "{names:?}");
    assert_eq!(text(&spin), "0.000");
    spin.set_digits(3).unwrap();
    assert!(
        !take(&log).contains(&"notify::digits".to_owned()),
        "an equal value is ignored"
    );

    // A narrower range clamps the current value and reports it.
    spin.set_value(8.0).unwrap();
    log.clear();
    spin.set_range(2.0, 4.0).unwrap();
    assert_eq!(spin.value(), 4.0);
    assert!(take(&log).contains(&"value-changed:4".to_owned()));
    assert_eq!(spin.range(), (2.0, 4.0));
    assert!(spin.set_value(f64::NAN).is_err());
    assert_eq!(spin.value_as_int().unwrap(), 4);
}

#[test]
fn spinning_past_the_upper_bound_wraps_after_value_changed() {
    let spin = spin();
    spin.set_wrap(true).unwrap();
    spin.set_value(UPPER).unwrap();
    let log = NameLog::default();
    record(&spin, &log);
    spin.spin(SpinType::StepForward, 0.0).unwrap();
    assert_eq!(spin.value(), LOWER);
    let names = take(&log);
    assert_eq!(
        names.last().map(String::as_str),
        Some("wrapped"),
        "{names:?}"
    );
    assert!(names.contains(&"value-changed:0".to_owned()));
    spin.spin(SpinType::StepBackward, 0.0).unwrap();
    assert_eq!(
        spin.value(),
        UPPER,
        "backward from the lower bound wraps too"
    );
    assert!(take(&log).contains(&"wrapped".to_owned()));

    // Without wrap the value clamps at the bound and an unchanged value emits nothing.
    spin.set_wrap(false).unwrap();
    log.clear();
    spin.spin(SpinType::StepForward, 0.0).unwrap();
    assert_eq!(spin.value(), UPPER);
    assert!(log.names().is_empty(), "{:?}", log.names());
    // An overshoot first clamps to the bound without wrapping, even with wrap on.
    spin.set_wrap(true).unwrap();
    spin.set_value(UPPER - 0.25).unwrap();
    spin.spin(SpinType::StepForward, 0.0).unwrap();
    assert_eq!(spin.value(), UPPER);
}

#[test]
fn steps_pages_home_end_and_user_increments_move_the_value() {
    let spin = spin();
    spin.spin(SpinType::PageForward, 0.0).unwrap();
    assert_eq!(spin.value(), PAGE);
    spin.spin(SpinType::StepBackward, 0.0).unwrap();
    assert_eq!(spin.value(), PAGE - STEP);
    spin.spin(SpinType::End, 0.0).unwrap();
    assert_eq!(spin.value(), UPPER);
    spin.spin(SpinType::PageBackward, 0.0).unwrap();
    assert_eq!(spin.value(), UPPER - PAGE);
    spin.spin(SpinType::Home, 0.0).unwrap();
    assert_eq!(spin.value(), LOWER);
    spin.spin(SpinType::UserDefined, 1.25).unwrap();
    assert_eq!(spin.value(), 1.25);
    // A step with its own increment becomes a user-defined move.
    spin.spin(SpinType::StepBackward, 0.25).unwrap();
    assert_eq!(spin.value(), 1.0);
    assert!(spin.spin(SpinType::UserDefined, f64::INFINITY).is_err());

    // change-value (the key binding signal) spins by the step, after its handlers.
    let seen = Rc::new(Cell::new(0));
    let count = seen.clone();
    spin.connect_change_value(move |_| count.set(count.get() + 1));
    spin.change_value(RangeAction::StepUp).unwrap();
    assert_eq!(seen.get(), 1);
    assert_eq!(spin.value(), 1.0 + STEP);
}

#[test]
fn snap_to_ticks_rounds_updates_to_the_step_lattice_with_ties_up() {
    let spin = spin();
    // Two digits, so the numeric filter admits the typed texts.
    spin.set_digits(2).unwrap();
    spin.set_snap_to_ticks(true).unwrap();
    for (typed, snapped) in [("3.3", 3.5), ("3.2", 3.0), ("3.25", 3.5), ("9.9", 10.0)] {
        spin.entry().set_text(typed).unwrap();
        spin.update().unwrap();
        assert_eq!(spin.value(), snapped, "{typed}");
    }
}

#[test]
fn update_policies_restore_or_clamp_out_of_range_text() {
    let spin = spin();
    spin.set_value(4.0).unwrap();
    let log = NameLog::default();
    record(&spin, &log);
    spin.set_update_policy(SpinButtonUpdatePolicy::IfValid)
        .unwrap();
    spin.entry().set_text("200").unwrap();
    log.clear();
    spin.update().unwrap();
    assert_eq!(spin.value(), 4.0, "IfValid keeps the value");
    assert_eq!(text(&spin), "4.0", "and restores the text");
    // gtk_spin_button_update restores through gtk_spin_button_value_changed, which emits
    // value-changed and notifies value although the value is the same.
    let names = take(&log);
    assert_eq!(
        names[names.len() - 2..],
        ["value-changed:4", "notify::value"]
    );

    spin.set_update_policy(SpinButtonUpdatePolicy::Always)
        .unwrap();
    spin.entry().set_text("200").unwrap();
    spin.update().unwrap();
    assert_eq!(spin.value(), UPPER, "Always clamps");
    // A numeric button would refuse the letters before update ever saw them.
    spin.set_numeric(false).unwrap();
    spin.entry().set_text("7.5abc").unwrap();
    spin.update().unwrap();
    assert_eq!(spin.value(), 7.5, "Always uses the parsed prefix");
}

#[test]
fn input_and_output_handlers_replace_parsing_and_formatting() {
    let spin = SpinButton::with_range(0.0, 100.0, 1.0).unwrap();
    spin.set_numeric(false).unwrap();
    spin.connect_input(|query| match query.snapshot.editable.text.as_str() {
        "ten" => SpinButtonInput::Value(10.0),
        "nonsense" => SpinButtonInput::Invalid(0.0),
        _ => SpinButtonInput::Unhandled,
    });
    spin.connect_output(|query| {
        SpinButtonOutput::Text(format!("{} items", query.snapshot.adjustment.value))
    });
    spin.set_value(3.0).unwrap();
    assert_eq!(text(&spin), "3 items");
    spin.entry().set_text("ten").unwrap();
    spin.update().unwrap();
    assert_eq!(spin.value(), 10.0);
    assert_eq!(text(&spin), "10 items");
    spin.set_update_policy(SpinButtonUpdatePolicy::IfValid)
        .unwrap();
    spin.entry().set_text("nonsense").unwrap();
    spin.update().unwrap();
    assert_eq!(
        spin.value(),
        10.0,
        "an invalid input under IfValid restores"
    );
    assert_eq!(text(&spin), "10 items");
    spin.entry().set_text("42").unwrap();
    spin.update().unwrap();
    assert_eq!(spin.value(), 42.0, "unhandled input falls back to parsing");
}

#[test]
fn a_numeric_spin_button_rejects_non_numeric_insertions() {
    let spin = spin();
    spin.set_value(1.0).unwrap();
    let editable = spin.entry().editable();
    // gtk_spin_button_insert_text filters every Editable insertion of a numeric button.
    let _ = editable.insert_text(0, "abc");
    assert_eq!(text(&spin), "1.0");
    let _ = editable.insert_text(4, "5");
    assert_eq!(text(&spin), "1.0", "more decimals than digits are refused");
    editable.insert_text(0, "-2").unwrap();
    assert_eq!(text(&spin), "-21.0", "a leading sign and digits pass");
    let _ = editable.insert_text(1, "+");
    assert_eq!(text(&spin), "-21.0", "a second sign is refused");
    spin.set_numeric(false).unwrap();
    editable.insert_text(0, "x").unwrap();
    assert_eq!(text(&spin), "x-21.0");
}

#[test]
fn a_value_changed_handler_may_set_the_value_again() {
    let spin = SpinButton::with_range(0.0, 100.0, 1.0).unwrap();
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    let weak = spin.downgrade();
    spin.connect_value_changed(move |snapshot| {
        count.set(count.get() + 1);
        let even = (snapshot.adjustment.value / 2.0).round() * 2.0;
        if even != snapshot.adjustment.value {
            weak.upgrade().unwrap().set_value(even).unwrap();
        }
    });
    let after = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = after.clone();
    let weak = spin.downgrade();
    spin.connect_value_changed_after(move |_| {
        seen.borrow_mut().push(weak.upgrade().unwrap().value());
    });
    spin.set_value(7.0).unwrap();
    assert_eq!(spin.value(), 8.0);
    assert_eq!(
        calls.get(),
        2,
        "the nested set emits value-changed once more"
    );
    assert_eq!(text(&spin), "8");
    // The nested emission's after phase runs first; the outer one's follows and both read
    // the final value.
    assert_eq!(*after.borrow(), [8.0, 8.0]);
}
