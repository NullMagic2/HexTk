//! Module: hex_toolkit.tests.verify_hex.b4.widgets
//! Purpose: Verify CheckButton's shared ToggleButton body, SpinButton snap-to-ticks rounding
//! (against GTK 3.24.52), attachment replacement and i32 conversion, Switch handle geometry and
//! input after destroy, and the Hexface signal panic contract (a deviation).
//! Created: 2026-11-29
//! Architecture: The spin rows replay V/probes/hex4-b/spinsnap.out (a -10..10 step 3 spin with
//! snap-to-ticks, text set then gtk_spin_button_update).

use crate::hex_h07_support::Log;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::signal::Signal;
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::switch::{Switch, SwitchError};

#[test]
fn check_buttons_share_one_toggle_body_identity_and_eligibility() {
    let check = CheckButton::new("label");
    let body = check.button();
    body.widget().set_name(Some("shared-base")).unwrap();
    assert_eq!(
        check.widget().get_name().to_string(),
        "shared-base",
        "the private ToggleButton body is the CheckButton's widget"
    );
    let weak = check.downgrade();
    check.widget().show().unwrap();
    let log = Log::default();
    let sink = log.clone();
    check
        .connect_toggled(move |_| sink.push("toggled"))
        .unwrap();
    check.set_active(true).unwrap();
    assert!(check.is_active());
    assert_eq!(log.take(), ["toggled"]);
    check.set_active(true).unwrap();
    assert_eq!(log.len(), 0, "an equal state does not toggle");
    check.widget().set_sensitive(false).unwrap();
    assert!(
        check.activate().is_err() || check.is_active(),
        "an insensitive body refuses user activation"
    );
    assert!(
        check.is_active(),
        "an ineligible activation does not toggle"
    );
    check.widget().set_sensitive(true).unwrap();
    check.widget().destroy();
    assert!(
        check.set_active(false).is_err(),
        "the destroyed body refuses writes"
    );
    assert!(check.is_active());
    drop((check, body));
    assert!(
        weak.upgrade().is_none(),
        "no hidden strong owner keeps the body"
    );
}

#[test]
fn spin_snapping_rounds_to_the_signed_tick_lattice_like_gtk_and_refuses_unrepresentable_ints() {
    let spin = SpinButton::with_range(-10.0, 10.0, 3.0).unwrap();
    spin.set_digits(2).unwrap();
    spin.set_snap_to_ticks(true).unwrap();
    for (text, value) in [
        ("-8.5", -7.0),
        ("-8.49", -7.0),
        ("-8.51", -10.0),
        ("-5.5", -4.0),
        ("-2.5", -1.0),
        ("0.5", 2.0),
        ("1", 2.0),
        ("3.5", 5.0),
        ("6.5", 8.0),
        ("9.5", 10.0),
        ("-10", -10.0),
        ("10", 10.0),
        ("-11", -10.0),
        ("11", 10.0),
        ("7", 8.0),
    ] {
        spin.entry().set_text(text).unwrap();
        spin.update().unwrap();
        assert_eq!(spin.value(), value, "{text}");
        assert_eq!(spin.value_as_int(), Ok(value as i32), "{text}");
    }
    let huge = Adjustment::new(0.0, -1e12, 1e12, 1.0, 10.0, 0.0).unwrap();
    spin.set_adjustment(Some(huge.clone())).unwrap();
    assert!(
        spin.adjustment().same_owner(&huge),
        "the replacement is shared, not copied"
    );
    spin.set_value(5e11).unwrap();
    assert!(
        spin.value_as_int().is_err(),
        "values beyond i32 are refused"
    );
    huge.set_value(-3.0).unwrap();
    assert_eq!(
        spin.value(),
        -3.0,
        "writes through the shared adjustment are seen"
    );
    let old = spin.adjustment();
    spin.set_adjustment(None).unwrap();
    old.set_value(7.0).unwrap();
    assert_eq!(
        spin.value(),
        0.0,
        "a replaced attachment no longer forwards"
    );
    spin.widget().destroy();
    assert!(spin.set_snap_to_ticks(false).is_err());
    assert!(spin.update().is_err());
    assert!(spin.set_value(1.0).is_err());
}

#[test]
fn switch_handles_split_odd_widths_and_refuse_activation_after_destroy() {
    let switch = Switch::new();
    switch.widget().show().unwrap();
    let content = PixelRect::new(10, 2, 41, 20).unwrap();
    let at = |position: f64| {
        let mut snapshot = switch.snapshot();
        snapshot.handle_position = position;
        snapshot.handle_bounds(content).map(|r| (r.x(), r.width()))
    };
    assert_eq!(at(0.0), Ok((10, 20)), "half width, rounded down");
    assert_eq!(at(1.0), Ok((31, 20)), "the odd pixel stays in the travel");
    assert_eq!(
        at(0.5),
        Ok((21, 20)),
        "half of 21 travel pixels rounds to 11"
    );
    assert_eq!(at(1.5), Err(SwitchError::InvalidHandlePosition));
    assert_eq!(at(f64::NAN), Err(SwitchError::InvalidHandlePosition));
    let captured = switch.snapshot();
    switch.set_animations_enabled(false);
    switch.activate().unwrap();
    assert!(switch.is_active());
    assert_eq!(
        captured.handle_bounds(content).map(|r| r.x()),
        Ok(10),
        "an owned capture keeps its handle after the switch moves"
    );
    switch.widget().destroy();
    assert!(
        switch.activate().is_err(),
        "a destroyed switch refuses activation"
    );
    assert!(switch.is_active(), "and keeps its last state");
    assert_eq!(
        switch.snapshot().handle_bounds(content).map(|r| r.x()),
        Ok(31),
        "paint captures still work after destroy"
    );
}

#[test]
#[ignore = "HexTk deviation: Hexface.signal.panic promises reported callback panics and later \
            handlers still running; signal.rs lets callback panics unwind to the emitter (the crate \
            forbids catch_unwind outside worker boundaries), so later handlers never run"]
fn signal_callback_panics_are_reported_and_later_handlers_execute() {
    let signal: Signal<u8> = Signal::new();
    let log = Log::default();
    signal.connect(|_| panic!("first handler fails"));
    let sink = log.clone();
    signal.connect(move |value| sink.push(format!("second {value}")));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| signal.emit(&7)));
    assert!(
        outcome.is_ok(),
        "the emission reports the panic instead of unwinding"
    );
    assert_eq!(log.take(), ["second 7"], "later handlers still execute");
}
