//! Module: hex_toolkit.tests.verify_smoke.s05.ranges
//! Purpose: Smoke Scale, HScale, VScale, ScaleButton, VolumeButton and SpinButton.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle; Scale notifications come from
//! its property-notify signal, ScaleButton from its property-changed names and SpinButton from
//! widget notify. Scale buttons resolve no icon theme (no provider), so no files are read.

use crate::fixture::{
    NameLog, NativeFixture, OffscreenHost, bind_text_services, on_scenario_stack,
};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::scale::{
    DEFAULT_SCALE_DIGITS, MAX_SCALE_DIGITS, SCALE_NO_ROUNDING, Scale, ScaleError, ScalePosition,
    ScaleProperty, ScalePropertyValue,
};
use hex_toolkit::scale_button::{ScaleButton, ScaleButtonError, ScaleButtonValue, VolumeButton};
use hex_toolkit::spin_button::{
    MAX_SPIN_BUTTON_DIGITS, SpinButton, SpinButtonError, SpinButtonPanel, SpinButtonProperty,
    SpinButtonPropertyValue, SpinButtonUpdatePolicy, SpinType,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const RANGE_MIN: f64 = 0.0;
const RANGE_MAX: f64 = 100.0;
const FINE_STEP: f64 = 0.05;
const FINE_DIGITS: i32 = 2;
const MARK_VALUE: f64 = 25.0;
const SCALE_VALUE: f64 = 42.0;
const SCALE_DIGITS: i32 = 3;
const BUTTON_STEP: f64 = 2.0;
const BUTTON_VALUE: f64 = 10.0;
const SPIN_VALUE: f64 = 7.0;
const SPIN_CLIMB: f64 = 0.5;
const SPIN_DIGITS: u32 = 2;
const SPIN_STEP: f64 = 1.0;
const SPIN_PAGE: f64 = 10.0;

fn icon_names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn scale_log(scale: &Scale) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    scale.connect_property_notify(move |change| {
        sink.push(match change.property {
            ScaleProperty::Digits => "digits",
            ScaleProperty::DrawValue => "draw-value",
            ScaleProperty::HasOrigin => "has-origin",
            ScaleProperty::ValuePosition => "value-pos",
        })
    });
    log
}

#[test]
fn scale_constructors_defaults_and_marks() {
    on_scenario_stack(|| {
        let scale = Scale::new(BoxOrientation::Horizontal, None).unwrap();
        assert_eq!(scale.digits(), DEFAULT_SCALE_DIGITS);
        assert!(scale.draw_value() && scale.has_origin());
        assert_eq!(scale.value_position(), ScalePosition::Top);
        assert!(scale.marks().is_empty());
        assert_eq!(
            scale.adjustment().get_upper(),
            0.0,
            "NULL gives a zero adjustment"
        );
        assert_eq!(&*scale.widget().get_name(), "GtkScale");
        assert_eq!(scale.format_value(SCALE_VALUE), "42.0");

        let horizontal = Scale::horizontal(Some(
            Adjustment::new(SCALE_VALUE, RANGE_MIN, RANGE_MAX, 1.0, SPIN_PAGE, 0.0).unwrap(),
        ))
        .unwrap();
        assert_eq!(&*horizontal.widget().get_name(), "GtkHScale");
        assert_eq!(horizontal.value(), SCALE_VALUE);
        let vertical = Scale::vertical(None).unwrap();
        assert_eq!(vertical.range().get_orientation(), BoxOrientation::Vertical);
        assert_eq!(&*vertical.widget().get_name(), "GtkVScale");

        let fine =
            Scale::with_range(BoxOrientation::Horizontal, RANGE_MIN, RANGE_MAX, FINE_STEP).unwrap();
        assert_eq!(
            fine.digits(),
            FINE_DIGITS,
            "digits follow log10 of the step"
        );
        assert_eq!(fine.value(), RANGE_MIN);
        assert_eq!(fine.adjustment().get_page_increment(), FINE_STEP * 10.0);
        let whole = Scale::horizontal_with_range(RANGE_MIN, RANGE_MAX, 1.0).unwrap();
        assert_eq!(whole.digits(), 0);
        assert_eq!(&*whole.widget().get_name(), "GtkHScale");
        let tall = Scale::vertical_with_range(RANGE_MIN, RANGE_MAX, 1.0).unwrap();
        assert_eq!(&*tall.widget().get_name(), "GtkVScale");
        assert!(matches!(
            Scale::with_range(BoxOrientation::Horizontal, RANGE_MAX, RANGE_MIN, 1.0),
            Err(ScaleError::InvalidRange)
        ));
        assert!(matches!(
            Scale::horizontal_with_range(RANGE_MIN, RANGE_MAX, 0.0),
            Err(ScaleError::ZeroStep)
        ));
        assert!(Scale::vertical_with_range(f64::NAN, RANGE_MAX, 1.0).is_err());

        let first = whole.add_mark(MARK_VALUE, ScalePosition::Bottom, Some("<b>q</b>"));
        whole
            .add_mark(RANGE_MAX * 2.0, ScalePosition::Top, None)
            .unwrap();
        let first = first.unwrap();
        assert_eq!(whole.marks().len(), 2, "out of range marks are kept");
        assert_eq!(whole.marks()[0].id, first);
        assert!(
            whole
                .add_mark(f64::INFINITY, ScalePosition::Top, None)
                .is_err()
        );
        whole.clear_marks();
        assert!(whole.marks().is_empty());
        whole.clear_marks();

        for scale in [&scale, &horizontal, &vertical, &fine] {
            let owned = OwnedWidget::new(scale.clone());
            OffscreenHost::cycle(&owned);
            assert!(scale.take_render_error().is_none());
            let _ = (scale.digits(), scale.value());
        }
    });
}

#[test]
fn scale_round_trips_notify_and_layout() {
    on_scenario_stack(|| {
        let scale = Scale::horizontal_with_range(RANGE_MIN, RANGE_MAX, 1.0).unwrap();
        let log = scale_log(&scale);
        for _ in 0..2 {
            scale.set_digits(SCALE_DIGITS).unwrap();
            scale.set_has_origin(false);
            scale.set_value_position(ScalePosition::Left);
            scale.set_draw_value(false).unwrap();
        }
        assert_eq!(scale.digits(), SCALE_DIGITS);
        assert!(!scale.has_origin() && !scale.draw_value());
        assert_eq!(scale.value_position(), ScalePosition::Left);
        for name in ["digits", "has-origin", "value-pos", "draw-value"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(
            scale.property(ScaleProperty::Digits),
            ScalePropertyValue::I32(SCALE_DIGITS)
        );
        scale.set_digits(MAX_SCALE_DIGITS + 10).unwrap();
        assert_eq!(scale.digits(), MAX_SCALE_DIGITS, "digits clamp to 64");
        scale.set_digits(-5).unwrap();
        assert_eq!(scale.digits(), SCALE_NO_ROUNDING, "digits clamp to -1");
        assert!(
            scale
                .set_property(ScaleProperty::Digits, ScalePropertyValue::Bool(true))
                .is_err()
        );
        assert!(
            scale.get_layout().unwrap().is_none(),
            "no layout without a value"
        );

        scale.set_digits(1).unwrap();
        scale.set_draw_value(true).unwrap();
        let formatted = Rc::new(Cell::new(0));
        let counter = formatted.clone();
        scale.connect_format_value(move |_| {
            counter.set(counter.get() + 1);
            None
        });
        assert_eq!(scale.format_value(SCALE_VALUE), "42.0");
        assert!(formatted.get() >= 1, "format-value runs its handlers");

        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(scale.clone());
        host.map(&owned);
        let layout = scale.get_layout().unwrap();
        assert!(
            layout.is_some(),
            "a drawn value has a layout in a hierarchy"
        );
        let offsets = scale.get_layout_offsets();
        assert_eq!(offsets, scale.get_layout_offsets_default());
        host.unmap_and_destroy(&owned);
        let _ = scale.get_layout_offsets();
    });
}

#[test]
fn scale_button_and_volume_button_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let icons = icon_names(&["low", "high"]);
        let button = ScaleButton::new(
            IconSize::BUTTON.0,
            RANGE_MIN,
            RANGE_MAX,
            BUTTON_STEP,
            &icons,
            None,
        )
        .unwrap();
        assert_eq!(button.get_value(), RANGE_MIN);
        assert_eq!(button.get_adjustment().get_step_increment(), BUTTON_STEP);
        assert_eq!(button.get_adjustment().get_upper(), RANGE_MAX);
        assert_eq!(button.get_orientation(), BoxOrientation::Vertical);
        assert_eq!(button.get_icon_size(), IconSize::BUTTON);
        assert!(matches!(
            button.get_property("icons"),
            Ok(ScaleButtonValue::Icons(names)) if names == icons
        ));
        let _ = (
            button.get_plus_button(),
            button.get_minus_button(),
            button.get_popup(),
        );
        assert!(matches!(
            ScaleButton::new(99, RANGE_MIN, RANGE_MAX, 1.0, &icons, None),
            Err(ScaleButtonError::InvalidSize)
        ));

        let names = NameLog::default();
        let sink = names.clone();
        button.connect_property_changed(move |name| sink.push(name));
        let values = Rc::new(Cell::new(0));
        let counter = values.clone();
        button.connect_value_changed(move |_| counter.set(counter.get() + 1));
        button.set_value(BUTTON_VALUE).unwrap();
        button.set_value(BUTTON_VALUE).unwrap();
        assert_eq!(button.get_value(), BUTTON_VALUE);
        assert_eq!(values.get(), 1, "value-changed only on a real change");
        assert!(names.count("value") >= 1);
        button.set_value(RANGE_MAX * 2.0).unwrap();
        assert_eq!(button.get_value(), RANGE_MAX, "the value clamps");

        let other = Adjustment::new(1.0, 0.0, 2.0, 1.0, 1.0, 0.0).unwrap();
        button.set_adjustment(Some(other.clone())).unwrap();
        button.set_adjustment(Some(other.clone())).unwrap();
        assert!(button.get_adjustment().same_owner(&other));
        assert_eq!(names.count("adjustment"), 1);
        let replaced = icon_names(&["one"]);
        button.set_icons(&replaced).unwrap();
        assert!(matches!(
            button.get_property("icons"),
            Ok(ScaleButtonValue::Icons(names)) if names == replaced
        ));
        assert!(matches!(
            button.set_property("size", ScaleButtonValue::Size(IconSize::DIALOG.0)),
            Ok(())
        ));
        assert_eq!(button.get_icon_size(), IconSize::DIALOG);
        assert!(
            button
                .set_property("missing", ScaleButtonValue::Size(1))
                .is_err()
        );
        OffscreenHost::cycle(&OwnedWidget::new(button.clone()));
        let _ = button.get_value();

        let volume = VolumeButton::new(None).unwrap();
        let inner = volume.scale_button();
        assert!(volume.use_symbolic(), "GTK 3.24 defaults to symbolic icons");
        assert_eq!(inner.get_adjustment().get_upper(), 1.0);
        assert_eq!(inner.get_icon_size(), IconSize::SMALL_TOOLBAR);
        assert_eq!(&*volume.widget().get_name(), "GtkVolumeButton");
        let volume_names = NameLog::default();
        let sink = volume_names.clone();
        inner.connect_property_changed(move |name| sink.push(name));
        volume.set_use_symbolic(false).unwrap();
        volume.set_use_symbolic(false).unwrap();
        assert!(!volume.use_symbolic());
        assert_eq!(volume_names.count("use-symbolic"), 1);
        OffscreenHost::cycle(&OwnedWidget::new(volume.clone()));
        let _ = volume.use_symbolic();
    });
}

#[test]
fn spin_button_defaults_round_trips_and_spin() {
    on_scenario_stack(|| {
        let spin = SpinButton::new(None, 0.0, 0).unwrap();
        assert_eq!(spin.value(), 0.0);
        assert_eq!(spin.digits(), 0);
        assert_eq!(spin.climb_rate(), 0.0);
        assert!(!spin.numeric() && !spin.wrap() && !spin.snap_to_ticks());
        assert_eq!(spin.update_policy(), SpinButtonUpdatePolicy::Always);
        assert_eq!(spin.range(), (0.0, 0.0));
        assert_eq!(&*spin.widget().get_name(), "GtkSpinButton");
        assert!(matches!(
            SpinButton::new(None, 0.0, MAX_SPIN_BUTTON_DIGITS + 1),
            Err(SpinButtonError::TooManyDigits)
        ));
        assert!(SpinButton::new(None, f64::NAN, 0).is_err());

        let ranged = SpinButton::with_range(RANGE_MIN, RANGE_MAX, FINE_STEP).unwrap();
        assert!(ranged.numeric(), "new_with_range is numeric");
        assert_eq!(ranged.digits(), FINE_DIGITS as u32);
        assert_eq!(ranged.climb_rate(), FINE_STEP);
        assert_eq!(ranged.increments(), (FINE_STEP, FINE_STEP * 10.0));
        assert!(matches!(
            SpinButton::with_range(RANGE_MIN, RANGE_MAX, 0.0),
            Err(SpinButtonError::ZeroStep)
        ));

        let log = NameLog::watch_widget(&spin.widget());
        let values = Rc::new(Cell::new(0));
        let counter = values.clone();
        spin.connect_value_changed(move |_| counter.set(counter.get() + 1));
        spin.set_range(RANGE_MIN, RANGE_MAX).unwrap();
        spin.set_increments(SPIN_STEP, SPIN_PAGE).unwrap();
        for _ in 0..2 {
            spin.set_value(SPIN_VALUE).unwrap();
            spin.set_digits(SPIN_DIGITS).unwrap();
            spin.set_numeric(true).unwrap();
            spin.set_wrap(true).unwrap();
            spin.set_snap_to_ticks(true).unwrap();
            spin.set_update_policy(SpinButtonUpdatePolicy::IfValid)
                .unwrap();
        }
        assert_eq!(spin.value(), SPIN_VALUE);
        assert_eq!(spin.value_as_int().unwrap(), SPIN_VALUE as i32);
        assert_eq!(spin.digits(), SPIN_DIGITS);
        assert!(spin.numeric() && spin.wrap() && spin.snap_to_ticks());
        assert_eq!(spin.update_policy(), SpinButtonUpdatePolicy::IfValid);
        assert_eq!(spin.increments(), (SPIN_STEP, SPIN_PAGE));
        assert_eq!(spin.range(), (RANGE_MIN, RANGE_MAX));
        // GTK's set_digits reruns gtk_spin_button_value_changed: value-changed and notify::value
        // follow the real value change and the digits change, never the repeated sets.
        assert_eq!(
            values.get(),
            2,
            "value-changed for the value and the digits change"
        );
        assert_eq!(spin.entry().get_text().unwrap(), "7.00");
        for name in [
            "digits",
            "numeric",
            "wrap",
            "snap-to-ticks",
            "update-policy",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(log.count("value"), 2);

        spin.set_property(SpinButtonPropertyValue::ClimbRate(SPIN_CLIMB))
            .unwrap();
        assert_eq!(spin.climb_rate(), SPIN_CLIMB);
        assert_eq!(log.count("climb-rate"), 1);
        assert!(matches!(
            spin.property(SpinButtonProperty::Wrap),
            SpinButtonPropertyValue::Wrap(true)
        ));
        let source = Adjustment::new(1.0, 0.0, 5.0, 1.0, 1.0, 0.0).unwrap();
        spin.configure(Some(source.clone()), SPIN_CLIMB, 0).unwrap();
        assert!(spin.adjustment().same_owner(&source));
        assert_eq!(log.count("adjustment"), 1);
        spin.set_adjustment(Some(source.clone())).unwrap();
        assert_eq!(
            log.count("adjustment"),
            1,
            "the same adjustment is no change"
        );

        spin.spin(SpinType::StepForward, 0.0).unwrap();
        assert_eq!(spin.value(), 2.0);
        spin.spin(SpinType::End, 0.0).unwrap();
        assert_eq!(spin.value(), 5.0);
        spin.spin(SpinType::StepForward, 0.0).unwrap();
        assert_eq!(spin.value(), 0.0, "wrap jumps to the lower bound");
        spin.spin(SpinType::Home, 0.0).unwrap();
        assert_eq!(spin.value(), 0.0);
        assert!(spin.spin(SpinType::UserDefined, f64::INFINITY).is_err());
        spin.entry().set_text("3").unwrap();
        spin.update().unwrap();
        assert_eq!(spin.value(), 3.0, "update parses the text");
        assert!(spin.set_value(f64::NAN).is_err());
        // GTK keeps crossed bounds (gtk-k03 probe spin_sweep: set_range 20 10 reads 20 10).
        spin.set_range(RANGE_MAX, RANGE_MIN).unwrap();
        assert_eq!(spin.range(), (RANGE_MAX, RANGE_MIN));

        // The offscreen host has no native parent for the panel input windows; they are
        // exercised in the Xvfb test below.
        OffscreenHost::cycle(&OwnedWidget::new(spin.clone()));
        let _ = (spin.value(), spin.digits(), spin.take_class_error());
    });
}

#[test]
fn spin_button_realizes_panel_windows_natively() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let window = fixture.window();
        bind_text_services(&window.widget());
        let spin = SpinButton::with_range(RANGE_MIN, RANGE_MAX, SPIN_STEP).unwrap();
        spin.widget().show().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(spin.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(fixture.pump_until(|| spin.widget().get_mapped()));
        assert!(spin.take_class_error().is_none(), "panel windows realize");
        for panel in [SpinButtonPanel::Down, SpinButtonPanel::Up] {
            let bounds = spin.panel_allocation(panel).expect("allocated panel");
            assert!(bounds.width > 0 && bounds.height > 0);
        }
        assert!(
            spin.panel_at_limit(SpinButtonPanel::Down),
            "the value starts at the minimum"
        );
        window.widget().destroy();
        assert!(spin.widget().is_destroyed());
        let _ = spin.value();
    });
}
