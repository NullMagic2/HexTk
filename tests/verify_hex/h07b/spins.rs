//! Module: hex_toolkit.tests.verify_hex.h07b.spins
//! Purpose: Verify spin-button text: Always versus IfValid updates, typed input/output hooks,
//! numeric filtering, read-only and insensitive user gating, reentrant value callbacks and
//! terminal destroy.
//! Created: 2026-11-24
//! Architecture: A standalone 0..100 spin button with zero digits; text arrives through its
//! Entry as an application would set it, and update() commits it.

use crate::hex_h07_support::Log;
use hex_toolkit::spin_button::{
    SpinButton, SpinButtonError, SpinButtonInput, SpinButtonOutput, SpinButtonUpdatePolicy,
    SpinType,
};
use hex_toolkit::widget::WidgetError;

fn text(spin: &SpinButton) -> String {
    spin.entry().editable().snapshot().text.to_string()
}

/// Replaces the whole text as a user edit would.
fn type_text(spin: &SpinButton, value: &str) {
    spin.entry().editable().select_region(0, None);
    spin.replace_selection(value).unwrap();
    assert_eq!(text(spin), value);
}

#[test]
fn spin_text_updates_follow_the_policy_and_typed_hooks() {
    let spin = SpinButton::with_range(0.0, 100.0, 1.0).unwrap();
    spin.widget().show().unwrap();
    assert!(
        spin.numeric(),
        "new_with_range makes the spin button numeric, as GTK does"
    );
    spin.set_numeric(false).unwrap();
    type_text(&spin, "42abc");
    spin.update().unwrap();
    assert_eq!(
        (spin.value(), text(&spin)),
        (42.0, "42".to_owned()),
        "Always takes the decimal prefix"
    );
    type_text(&spin, "250");
    spin.update().unwrap();
    assert_eq!(spin.value(), 100.0, "Always clamps to the bounds");
    spin.set_update_policy(SpinButtonUpdatePolicy::IfValid)
        .unwrap();
    spin.set_value(42.0).unwrap();
    for rejected in ["250", "x1", "-3"] {
        type_text(&spin, rejected);
        spin.update().unwrap();
        assert_eq!(
            (spin.value(), text(&spin)),
            (42.0, "42".to_owned()),
            "IfValid restores the output for {rejected:?}"
        );
    }
    type_text(&spin, "");
    spin.update().unwrap();
    assert_eq!(spin.value(), 0.0, "empty text means zero");
    spin.set_output_hook(|query| {
        SpinButtonOutput::Text(format!("{} units", query.snapshot.adjustment.value))
    })
    .unwrap();
    spin.set_value(5.0).unwrap();
    assert_eq!(text(&spin), "5 units");
    spin.set_input_hook(|query| {
        let text = query.snapshot.editable.text.to_string();
        match text
            .strip_suffix(" units")
            .and_then(|number| number.parse::<f64>().ok())
        {
            Some(value) => SpinButtonInput::Value(value),
            None => SpinButtonInput::Invalid(f64::NAN),
        }
    })
    .unwrap();
    type_text(&spin, "17 units");
    spin.update().unwrap();
    assert_eq!(spin.value(), 17.0, "the input hook parses its own format");
    type_text(&spin, "junk");
    spin.update().unwrap();
    assert_eq!(
        (spin.value(), text(&spin)),
        (17.0, "17 units".to_owned()),
        "an invalid hook result restores output"
    );
    spin.clear_input_hook().unwrap();
    spin.clear_output_hook().unwrap();
    spin.set_value(18.0).unwrap();
    assert_eq!(text(&spin), "18", "default formatting returns");
    spin.widget().destroy();
    let destroyed = |result: Result<(), SpinButtonError>| {
        matches!(result, Err(SpinButtonError::Widget(WidgetError::Destroyed)))
    };
    assert!(destroyed(spin.update()), "update after destroy");
    assert!(
        destroyed(spin.set_output_hook(|_| SpinButtonOutput::Unhandled)),
        "set_output_hook after destroy"
    );
    assert!(
        destroyed(spin.set_input_hook(|_| SpinButtonInput::Unhandled)),
        "set_input_hook after destroy"
    );
    assert!(destroyed(spin.set_value(3.0)), "set_value after destroy");
    assert!(
        destroyed(spin.spin(SpinType::StepForward, 0.0)),
        "spin after destroy"
    );
    assert_eq!(spin.value(), 18.0);
}

#[test]
fn spin_user_input_filters_numeric_text_and_respects_read_only_and_sensitivity() {
    let spin = SpinButton::with_range(0.0, 100.0, 1.0).unwrap();
    spin.widget().show().unwrap();
    spin.set_numeric(true).unwrap();
    spin.set_value(4.0).unwrap();
    let editable = spin.entry().editable();
    editable.set_position(Some(1));
    assert!(matches!(
        spin.replace_selection("a"),
        Err(SpinButtonError::NumericTextRejected)
    ));
    assert!(
        matches!(
            spin.replace_selection("."),
            Err(SpinButtonError::NumericTextRejected)
        ),
        "zero digits: no point"
    );
    assert_eq!(text(&spin), "4", "rejected text changes nothing");
    spin.replace_selection("2").unwrap();
    assert_eq!(
        (text(&spin), spin.value()),
        ("42".to_owned(), 4.0),
        "typing does not commit yet"
    );
    let log = Log::default();
    let (sink, weak) = (log.clone(), spin.downgrade());
    spin.connect_value_changed(move |snapshot| {
        sink.push(format!("value {}", snapshot.adjustment.value));
        if snapshot.adjustment.value == 43.0 {
            weak.upgrade().unwrap().set_value(50.0).unwrap();
        }
    });
    spin.user_spin(SpinType::StepForward, 0.0).unwrap();
    assert_eq!(
        log.take(),
        ["value 42", "value 43", "value 50"],
        "user spins commit the pending text first; a reentrant write is a later delivery"
    );
    assert_eq!((spin.value(), text(&spin)), (50.0, "50".to_owned()));
    editable.set_editable(false);
    assert!(
        spin.replace_selection("1").is_err(),
        "read-only text refuses typing"
    );
    assert!(
        spin.user_spin(SpinType::StepForward, 0.0).is_err(),
        "and user spins"
    );
    spin.spin(SpinType::StepForward, 0.0).unwrap();
    assert_eq!(spin.value(), 51.0, "application spins ignore read-only");
    editable.set_editable(true);
    spin.widget().set_sensitive(false).unwrap();
    assert!(
        spin.user_spin(SpinType::StepBackward, 0.0).is_err(),
        "insensitive spin buttons refuse users"
    );
    assert_eq!(spin.value(), 51.0);
    spin.widget().set_sensitive(true).unwrap();
    spin.set_numeric(false).unwrap();
    editable.set_position(None);
    spin.replace_selection("x").unwrap();
    assert_eq!(
        text(&spin),
        "51x",
        "non-numeric spin buttons accept any text"
    );
    spin.update().unwrap();
    assert_eq!(
        spin.value(),
        51.0,
        "the prefix parses back to the same value"
    );
    let weak = spin.downgrade();
    spin.widget().destroy();
    assert!(spin.replace_selection("1").is_err());
    drop(spin);
    assert!(
        weak.upgrade().is_none(),
        "callbacks capture the spin button weakly"
    );
}
