//! Module: hex_toolkit.tests.verify_smoke.s04.controls
//! Purpose: Smoke LevelBar, ProgressBar, Range, RadioButton, LinkButton, LockButton, Misc, Arrow
//! and Invisible.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle; Invisible opens the Xvfb
//! display through NativeFixture. LockButton permissions use an in-memory backend that refuses
//! every request, so no authorization service is contacted; links are never launched.

use crate::fixture::{NATIVE_TIMEOUT, NameLog, NativeFixture, OffscreenHost, on_scenario_stack};
use hex_toolkit::MainContext;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::invisible::Invisible;
use hex_toolkit::level_bar::{
    LEVEL_BAR_DEFAULT_FULL, LEVEL_BAR_DEFAULT_HIGH, LEVEL_BAR_DEFAULT_LOW, LEVEL_BAR_OFFSET_FULL,
    LEVEL_BAR_OFFSET_HIGH, LEVEL_BAR_OFFSET_LOW, LevelBar, LevelBarChange, LevelBarError,
    LevelBarMode, LevelBarPropertyValue,
};
use hex_toolkit::link_button::{
    LinkButton, LinkButtonError, LinkButtonProperty, LinkButtonPropertyValue,
};
use hex_toolkit::lock_button::{
    LockButton, LockButtonValue, Permission, PermissionAction, PermissionBackend, PermissionError,
    PermissionFuture, PermissionState,
};
use hex_toolkit::misc::{Arrow, ArrowType, ArrowValue, Misc, MiscValue};
use hex_toolkit::progress_bar::{
    DEFAULT_PROGRESS_BAR_PULSE_STEP, ProgressBar, ProgressBarEllipsize, ProgressBarError,
    ProgressBarProperty, ProgressBarValue,
};
use hex_toolkit::radio_button::{RadioButton, RadioButtonError};
use hex_toolkit::range::{
    DEFAULT_RANGE_MIN_SLIDER_SIZE, RANGE_NO_ROUNDING, RangeModel, RangeProperty,
    RangePropertyValue, RangeSensitivity,
};
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use std::cell::Cell;
use std::rc::Rc;

const LEVEL_INTERVAL: (f64, f64) = (2.0, 10.0);
const LEVEL_VALUE: f64 = 4.0;
const CUSTOM_OFFSET: &str = "custom";
const PROGRESS_FRACTION: f64 = 0.5;
const PROGRESS_STEP: f64 = 0.25;
const PULSE_TIME_NS: u64 = 1_000;
const RANGE_UPPER: f64 = 100.0;
const RANGE_FILL: f64 = 40.0;
const RANGE_DIGITS: i32 = 2;
const RANGE_SLIDER: i32 = 12;
const MISC_ALIGN: (f32, f32) = (0.25, 0.75);
const MISC_PAD: (i32, i32) = (3, 4);
const LINK_URI: &str = "https://example.invalid/";
const OTHER_URI: &str = "https://example.invalid/other";

fn shown(object: impl WidgetObject + 'static) -> OwnedWidget {
    let owned = OwnedWidget::new(object);
    owned.widget_state().show().unwrap();
    owned
}

/// A permission service that refuses every acquire and release without leaving the process.
struct RefusingBackend;

impl PermissionBackend for RefusingBackend {
    fn request(&self, _action: PermissionAction) -> PermissionFuture {
        Box::pin(async { Err(PermissionError::Unavailable) })
    }
}

#[test]
fn level_bar_defaults_offsets_and_lifecycle() {
    on_scenario_stack(|| {
        let bar = LevelBar::new();
        assert_eq!(bar.value(), 0.0);
        assert_eq!((bar.min_value(), bar.max_value()), (0.0, 1.0));
        assert_eq!(bar.mode(), LevelBarMode::Continuous);
        assert!(!bar.inverted());
        assert_eq!(
            bar.get_offset_value(Some(LEVEL_BAR_OFFSET_LOW)),
            Some(LEVEL_BAR_DEFAULT_LOW)
        );
        assert_eq!(
            bar.get_offset_value(Some(LEVEL_BAR_OFFSET_HIGH)),
            Some(LEVEL_BAR_DEFAULT_HIGH)
        );
        assert_eq!(
            bar.get_offset_value(Some(LEVEL_BAR_OFFSET_FULL)),
            Some(LEVEL_BAR_DEFAULT_FULL)
        );
        assert!(bar.get_offset_value(Some(CUSTOM_OFFSET)).is_none());

        let interval = LevelBar::new_for_interval(LEVEL_INTERVAL.0, LEVEL_INTERVAL.1).unwrap();
        assert_eq!(interval.min_value(), LEVEL_INTERVAL.0);
        assert_eq!(interval.max_value(), LEVEL_INTERVAL.1);
        assert_eq!(
            interval.value(),
            LEVEL_INTERVAL.0,
            "the value rises to the minimum"
        );
        assert!(matches!(
            LevelBar::new_for_interval(-1.0, 1.0),
            Err(LevelBarError::NegativeBound)
        ));
        assert!(LevelBar::new_for_interval(f64::NAN, 1.0).is_err());

        let log = NameLog::default();
        let sink = log.clone();
        interval.connect_changed(move |change| {
            sink.push(match change {
                LevelBarChange::Value => "value",
                LevelBarChange::Minimum => "min-value",
                LevelBarChange::Maximum => "max-value",
                LevelBarChange::Mode => "mode",
                LevelBarChange::Inverted => "inverted",
                _ => "other",
            })
        });
        for _ in 0..2 {
            interval.set_value(LEVEL_VALUE).unwrap();
            interval.set_mode(LevelBarMode::Discrete).unwrap();
            interval.set_inverted(true).unwrap();
            interval.set_min_value(1.0).unwrap();
            interval.set_max_value(LEVEL_INTERVAL.1 * 2.0).unwrap();
        }
        assert_eq!(interval.value(), LEVEL_VALUE);
        assert_eq!(interval.mode(), LevelBarMode::Discrete);
        assert!(interval.inverted());
        for name in ["value", "mode", "inverted", "min-value", "max-value"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        interval.set_max_value(LEVEL_VALUE - 1.0).unwrap();
        assert_eq!(
            interval.value(),
            LEVEL_VALUE - 1.0,
            "the value lowers to the maximum"
        );
        assert!(interval.set_value(f64::INFINITY).is_err());
        assert!(matches!(
            interval.property("mode"),
            Some(LevelBarPropertyValue::Mode(LevelBarMode::Discrete))
        ));
        assert!(interval.property("missing").is_none());
        assert!(
            interval
                .set_property("value", LevelBarPropertyValue::Boolean(true))
                .is_err()
        );

        let offsets = Rc::new(Cell::new(0));
        let counter = offsets.clone();
        bar.connect_offset_changed(move |_| counter.set(counter.get() + 1));
        for _ in 0..2 {
            bar.add_offset_value(Some(CUSTOM_OFFSET), PROGRESS_FRACTION)
                .unwrap();
        }
        assert_eq!(
            bar.get_offset_value(Some(CUSTOM_OFFSET)),
            Some(PROGRESS_FRACTION)
        );
        assert_eq!(offsets.get(), 1, "offset-changed only on a real change");
        assert!(matches!(
            bar.add_offset_value(Some(CUSTOM_OFFSET), 2.0),
            Err(LevelBarError::OffsetOutsideInterval)
        ));
        bar.remove_offset_value(Some(CUSTOM_OFFSET)).unwrap();
        bar.remove_offset_value(Some(CUSTOM_OFFSET)).unwrap();
        assert!(bar.get_offset_value(Some(CUSTOM_OFFSET)).is_none());
        assert_eq!(offsets.get(), 1, "removal does not emit offset-changed");

        bar.set_value(PROGRESS_FRACTION).unwrap();
        OffscreenHost::cycle(&shown(bar.clone()));
        assert_eq!(bar.value(), PROGRESS_FRACTION, "getters after destroy");
    });
}

#[test]
fn progress_bar_defaults_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let bar = ProgressBar::new();
        assert_eq!(bar.fraction(), 0.0);
        assert_eq!(bar.pulse_step(), DEFAULT_PROGRESS_BAR_PULSE_STEP);
        assert!(!bar.inverted() && !bar.show_text());
        assert_eq!(bar.ellipsize(), ProgressBarEllipsize::None);
        assert!(bar.text().is_none());
        assert_eq!(bar.orientation(), BoxOrientation::Horizontal);
        assert!(!bar.is_activity_mode());

        let log = NameLog::watch_widget(&bar.widget());
        for _ in 0..2 {
            bar.set_fraction(PROGRESS_FRACTION).unwrap();
            bar.set_pulse_step(PROGRESS_STEP).unwrap();
            bar.set_inverted(true).unwrap();
            bar.set_show_text(true).unwrap();
            bar.set_ellipsize(ProgressBarEllipsize::End).unwrap();
            bar.set_text(Some("Half")).unwrap();
        }
        assert_eq!(bar.fraction(), PROGRESS_FRACTION);
        assert_eq!(bar.pulse_step(), PROGRESS_STEP);
        assert!(bar.inverted() && bar.show_text());
        assert_eq!(bar.ellipsize(), ProgressBarEllipsize::End);
        assert_eq!(bar.text().as_deref(), Some("Half"));
        assert_eq!(
            log.count("fraction"),
            2,
            "GTK notifies fraction unconditionally"
        );
        assert_eq!(
            log.count("pulse-step"),
            2,
            "GTK notifies pulse-step unconditionally"
        );
        for name in ["inverted", "show-text", "ellipsize", "text"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        bar.set_fraction(2.0).unwrap();
        assert_eq!(bar.fraction(), 1.0, "fraction clamps to one");
        assert!(matches!(
            bar.set_fraction(f64::NAN),
            Err(ProgressBarError::NonFinite)
        ));
        assert!(matches!(
            bar.set_property(ProgressBarValue::PulseStep(2.0)),
            Err(ProgressBarError::InvalidPropertyValue(
                ProgressBarProperty::PulseStep
            ))
        ));
        bar.set_text(None).unwrap();
        assert!(bar.text().is_none());
        assert_eq!(
            bar.property(ProgressBarProperty::Ellipsize),
            ProgressBarValue::Ellipsize(ProgressBarEllipsize::End)
        );

        assert!(
            bar.pulse_now().is_err(),
            "no frame clock outside a hierarchy"
        );
        bar.pulse(PULSE_TIME_NS).unwrap();
        assert!(bar.is_activity_mode(), "pulse enters activity mode");
        assert!(matches!(
            bar.pulse(0),
            Err(ProgressBarError::TimeWentBackwards)
        ));
        bar.set_fraction(PROGRESS_FRACTION).unwrap();
        assert!(!bar.is_activity_mode(), "a fraction leaves activity mode");

        OffscreenHost::cycle(&shown(bar.clone()));
        assert_eq!(bar.fraction(), PROGRESS_FRACTION, "getters after destroy");
        assert!(!bar.is_activity_mode());
    });
}

#[test]
fn range_model_defaults_round_trips_and_value() {
    let adjustment = Adjustment::new(0.0, 0.0, RANGE_UPPER, 1.0, 10.0, 0.0).unwrap();
    let range = RangeModel::new(adjustment.clone(), BoxOrientation::Horizontal);
    assert!(range.adjustment().same_owner(&adjustment));
    assert_eq!(range.get_value(), 0.0);
    assert_eq!(range.get_fill_level(), f64::MAX);
    assert!(!range.get_show_fill_level());
    assert!(range.get_restrict_to_fill_level());
    assert_eq!(range.get_round_digits(), RANGE_NO_ROUNDING);
    assert_eq!(
        range.get_lower_stepper_sensitivity(),
        RangeSensitivity::Auto
    );
    assert_eq!(
        range.get_upper_stepper_sensitivity(),
        RangeSensitivity::Auto
    );
    assert_eq!(range.get_min_slider_size(), DEFAULT_RANGE_MIN_SLIDER_SIZE);
    assert!(!range.get_slider_size_fixed());
    assert!(!range.get_inverted() && !range.get_flippable());

    let log = NameLog::default();
    let sink = log.clone();
    range.connect_property_notify(move |change| {
        sink.push(match change.property {
            RangeProperty::Adjustment => "adjustment",
            RangeProperty::FillLevel => "fill-level",
            RangeProperty::Inverted => "inverted",
            RangeProperty::LowerStepperSensitivity => "lower-stepper-sensitivity",
            RangeProperty::RestrictToFillLevel => "restrict-to-fill-level",
            RangeProperty::RoundDigits => "round-digits",
            RangeProperty::ShowFillLevel => "show-fill-level",
            RangeProperty::UpperStepperSensitivity => "upper-stepper-sensitivity",
        })
    });
    let values = Rc::new(Cell::new(0));
    let counter = values.clone();
    range.connect_value_changed(move |_| counter.set(counter.get() + 1));
    for _ in 0..2 {
        range.set_fill_level(RANGE_FILL).unwrap();
        range.set_show_fill_level(true);
        range.set_restrict_to_fill_level(false).unwrap();
        range.set_round_digits(RANGE_DIGITS).unwrap();
        range.set_lower_stepper_sensitivity(RangeSensitivity::Off);
        range.set_upper_stepper_sensitivity(RangeSensitivity::On);
        range.set_inverted(true);
        range.set_flippable(true);
        range.set_min_slider_size(RANGE_SLIDER).unwrap();
        range.set_slider_size_fixed(true);
    }
    for name in [
        "fill-level",
        "show-fill-level",
        "restrict-to-fill-level",
        "round-digits",
        "lower-stepper-sensitivity",
        "upper-stepper-sensitivity",
        "inverted",
    ] {
        assert_eq!(log.count(name), 1, "{name}");
    }
    assert_eq!(range.get_fill_level(), RANGE_FILL);
    assert!(range.get_show_fill_level() && !range.get_restrict_to_fill_level());
    assert_eq!(range.get_round_digits(), RANGE_DIGITS);
    assert_eq!(range.get_lower_stepper_sensitivity(), RangeSensitivity::Off);
    assert_eq!(range.get_upper_stepper_sensitivity(), RangeSensitivity::On);
    assert!(range.get_inverted() && range.get_flippable());
    assert_eq!(range.get_min_slider_size(), RANGE_SLIDER);
    assert!(range.get_slider_size_fixed());
    assert!(range.set_round_digits(RANGE_NO_ROUNDING - 1).is_err());
    assert!(range.set_min_slider_size(0).is_err());
    assert!(range.set_fill_level(f64::NAN).is_err());

    range.set_value(RANGE_FILL + 1.0).unwrap();
    assert_eq!(
        range.get_value(),
        RANGE_FILL + 1.0,
        "fill level does not restrict"
    );
    range.set_restrict_to_fill_level(true).unwrap();
    assert_eq!(
        range.get_value(),
        RANGE_FILL,
        "restricting clamps the value"
    );
    range.set_value(RANGE_UPPER * 2.0).unwrap();
    assert_eq!(range.get_value(), RANGE_FILL);
    assert!(values.get() >= 2, "value-changed per real value change");
    range.set_range(0.0, RANGE_FILL / 2.0).unwrap();
    assert_eq!(
        range.get_value(),
        RANGE_FILL / 2.0,
        "the value clamps into the range"
    );
    range.set_increments(2.0, 20.0).unwrap();
    assert_eq!(range.adjustment().snapshot().step_increment, 2.0);
    assert_eq!(range.adjustment().snapshot().page_increment, 20.0);
    assert!(
        range.get_range_rect().is_err(),
        "no geometry without a widget"
    );

    let replacement = Adjustment::new(1.0, 0.0, 2.0, 1.0, 1.0, 0.0).unwrap();
    range.set_adjustment(replacement.clone());
    assert!(range.adjustment().same_owner(&replacement));
    assert_eq!(log.count("adjustment"), 1);
    range.set_optional_adjustment(None).unwrap();
    assert_eq!(
        range.adjustment().snapshot().upper,
        0.0,
        "None installs an empty adjustment"
    );
    assert!(matches!(
        range.property(RangeProperty::RoundDigits),
        RangePropertyValue::I32(RANGE_DIGITS)
    ));
    assert!(
        range
            .set_property(RangeProperty::Inverted, RangePropertyValue::I32(1))
            .is_err()
    );
}

#[test]
fn radio_button_constructors_groups_and_lifecycle() {
    on_scenario_stack(|| {
        let first = RadioButton::new("First");
        assert!(first.is_active(), "a singleton starts active");
        assert_eq!(first.label(), "First");
        assert_eq!(first.members().unwrap().len(), 1);
        let second = RadioButton::new_with_label_from_widget(Some(&first), "Second").unwrap();
        assert!(
            !second.is_active(),
            "joining a group deactivates the newcomer"
        );
        assert_eq!(
            second.get_group().unwrap().id(),
            first.get_group().unwrap().id()
        );
        let third = RadioButton::new_with_mnemonic_from_widget(Some(&first), "_Third").unwrap();
        let fourth = RadioButton::new_from_widget(Some(&first)).unwrap();
        assert_eq!(fourth.label(), "", "new_from_widget has no caption");
        let group = first.get_group().unwrap();
        let fifth = RadioButton::new_with_label(Some(&group), "Fifth").unwrap();
        let sixth = RadioButton::new_with_mnemonic(Some(&group), "_Sixth").unwrap();
        assert!(!fifth.is_active() && !sixth.is_active());
        assert_eq!(group.members().unwrap().len(), 6);
        let lone = RadioButton::new_from_widget(None).unwrap();
        assert!(lone.is_active() && lone.members().unwrap().len() == 1);
        let lone_label = RadioButton::new_with_label(None, "Alone").unwrap();
        assert!(lone_label.is_active());

        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        third.connect_group_changed(move |_| counter.set(counter.get() + 1));
        third.set_active(true).unwrap();
        assert!(
            third.is_active() && !first.is_active(),
            "one active member per group"
        );
        third.join_group(None).unwrap();
        assert!(
            third.is_active(),
            "a split member becomes an active singleton"
        );
        assert_ne!(third.get_group().unwrap().id(), group.id());
        assert_eq!(changes.get(), 1);
        third.set_group(Some(&group)).unwrap();
        assert!(
            third.is_active(),
            "GTK keeps the only active member active when its group has none"
        );
        assert!(!first.is_active() && !second.is_active());
        assert_eq!(changes.get(), 2);
        third.join_group(Some(&first)).unwrap();
        assert_eq!(changes.get(), 2, "joining the same group changes nothing");

        OffscreenHost::cycle(&shown(second.clone()));
        assert!(matches!(
            second.get_group(),
            Err(RadioButtonError::Widget(_))
        ));
        assert!(!second.is_active(), "getters after destroy");
        assert_eq!(
            first.members().unwrap().len(),
            5,
            "destroy leaves the group"
        );
    });
}

#[test]
fn link_button_uri_visited_and_activate_link() {
    on_scenario_stack(|| {
        let link = LinkButton::new(LINK_URI).unwrap();
        assert_eq!(&*link.get_uri(), LINK_URI);
        assert!(!link.get_visited());
        assert_eq!(link.button().label(), LINK_URI, "the URI is the caption");
        let labelled = LinkButton::new_with_label(LINK_URI, Some("Example")).unwrap();
        assert_eq!(labelled.button().label(), "Example");
        let unlabelled = LinkButton::new_with_label(LINK_URI, None).unwrap();
        assert_eq!(unlabelled.button().label(), LINK_URI);

        let log = NameLog::watch_widget(link.widget());
        for _ in 0..2 {
            link.set_visited(true).unwrap();
        }
        assert!(link.get_visited());
        assert_eq!(log.count("visited"), 1);
        link.set_uri(OTHER_URI).unwrap();
        link.set_uri(OTHER_URI).unwrap();
        assert_eq!(&*link.get_uri(), OTHER_URI);
        assert_eq!(log.count("uri"), 2, "GTK notifies uri on every set");
        assert!(!link.get_visited(), "a new uri resets visited");
        assert!(matches!(
            link.set_property(LinkButtonProperty::Uri, LinkButtonPropertyValue::Uri(None)),
            Err(LinkButtonError::InvalidUri)
        ));
        assert_eq!(
            link.get_property(LinkButtonProperty::Visited),
            LinkButtonPropertyValue::Visited(false)
        );

        let handled = Rc::new(Cell::new(0));
        let counter = handled.clone();
        link.connect_activate_link(move |_| {
            counter.set(counter.get() + 1);
            true
        });
        let host = OffscreenHost::new();
        let owned = shown(link.clone());
        host.map(&owned);
        assert!(
            link.activate_link().unwrap(),
            "a handler that returns true handles it"
        );
        assert_eq!(handled.get(), 1);
        assert!(!link.get_visited(), "the default launcher did not run");
        host.unmap_and_destroy(&owned);
        assert_eq!(&*link.get_uri(), OTHER_URI, "getters after destroy");
        assert!(link.activate_link().is_err());
    });
}

#[test]
fn lock_button_texts_permission_and_lifecycle() {
    on_scenario_stack(|| {
        let context = MainContext::new();
        let button = LockButton::new(&context, None).unwrap();
        assert!(button.get_permission().is_none());
        assert!(
            !button.widget().is_visible(),
            "no permission hides the button"
        );
        let texts = [
            ("text-lock", "Lock"),
            ("text-unlock", "Unlock"),
            (
                "tooltip-lock",
                "Dialog is unlocked.\nClick to prevent further changes",
            ),
            (
                "tooltip-not-authorized",
                "System policy prevents changes.\nContact your system administrator",
            ),
            ("tooltip-unlock", "Dialog is locked.\nClick to make changes"),
        ];
        for (name, text) in texts {
            assert!(
                matches!(button.property(name), Some(LockButtonValue::Text(Some(value))) if value == text),
                "{name}"
            );
        }
        assert!(button.property("missing").is_none());

        let log = NameLog::default();
        let sink = log.clone();
        button.connect_notify(move |change| sink.push(change.name));
        for (name, _) in texts {
            for _ in 0..2 {
                button
                    .set_property(name, LockButtonValue::Text(Some(format!("{name}!"))))
                    .unwrap();
            }
            // GTK 3.24 (gtk-k08 buttons2 probe): the text properties have no explicit notify, so
            // the equal second write notifies too.
            assert_eq!(log.count(name), 2, "{name}");
        }

        let locked = PermissionState {
            allowed: false,
            can_acquire: true,
            can_release: false,
        };
        let permission = Permission::new(locked, Rc::new(RefusingBackend));
        for _ in 0..2 {
            button.set_permission(Some(&permission)).unwrap();
        }
        assert_eq!(log.count("permission"), 1);
        assert!(
            button
                .get_permission()
                .is_some_and(|current| current.same_object(&permission))
        );
        assert!(button.widget().is_visible() && button.widget().is_sensitive());
        permission.update(PermissionState {
            allowed: false,
            can_acquire: false,
            can_release: false,
        });
        assert!(!button.widget().is_sensitive(), "nothing to acquire");
        permission.update(locked);
        assert!(
            button
                .set_property("permission", LockButtonValue::Text(None))
                .is_err()
        );

        OffscreenHost::cycle(&OwnedWidget::new(button.clone()));
        assert!(button.get_permission().is_some(), "getters after destroy");
        button.set_permission(None).ok();
        assert!(button.take_error().is_none());
    });
}

#[test]
fn misc_and_arrow_properties_and_lifecycle() {
    on_scenario_stack(|| {
        let misc = Misc::new();
        assert_eq!(misc.get_alignment(), (0.5, 0.5));
        assert_eq!(misc.get_padding(), (0, 0));
        let log = NameLog::default();
        let sink = log.clone();
        misc.connect_changed(move |name| sink.push(name));
        for _ in 0..2 {
            misc.set_alignment(MISC_ALIGN.0, MISC_ALIGN.1).unwrap();
            misc.set_padding(MISC_PAD.0, MISC_PAD.1);
        }
        assert_eq!(misc.get_alignment(), MISC_ALIGN);
        assert_eq!(misc.get_padding(), MISC_PAD);
        for name in ["xalign", "yalign", "xpad", "ypad"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        misc.set_alignment(-1.0, 2.0).unwrap();
        assert_eq!(misc.get_alignment(), (0.0, 1.0), "alignment clamps");
        misc.set_padding(-5, -5);
        assert_eq!(
            misc.get_padding(),
            (0, 0),
            "negative padding clamps to zero"
        );
        assert!(misc.set_alignment(f32::NAN, 0.0).is_err());
        assert_eq!(misc.get_property("xpad").unwrap(), MiscValue::Pixels(0));
        misc.set_property("ypad", MiscValue::Pixels(MISC_PAD.1))
            .unwrap();
        assert_eq!(misc.get_padding().1, MISC_PAD.1);
        assert!(misc.get_property("missing").is_err());
        OffscreenHost::cycle(&shown(misc.clone()));
        assert_eq!(misc.get_padding().1, MISC_PAD.1, "getters after destroy");

        let arrow = Arrow::new(ArrowType::Up, FrameShadowType::In);
        assert_eq!(arrow.arrow_type(), ArrowType::Up);
        assert_eq!(arrow.shadow_type(), FrameShadowType::In);
        assert_eq!(arrow.widget().style_class().get_type_name(), "GtkArrow");
        let arrow_log = NameLog::default();
        let sink = arrow_log.clone();
        arrow.misc().connect_changed(move |name| sink.push(name));
        for _ in 0..2 {
            arrow.set(ArrowType::Left, FrameShadowType::EtchedOut);
        }
        assert_eq!(arrow.arrow_type(), ArrowType::Left);
        assert_eq!(arrow.shadow_type(), FrameShadowType::EtchedOut);
        assert_eq!(arrow_log.count("arrow-type"), 1);
        assert_eq!(arrow_log.count("shadow-type"), 1);
        arrow
            .set_property("arrow-type", ArrowValue::Direction(ArrowType::None))
            .unwrap();
        assert_eq!(
            arrow.get_property("arrow-type").unwrap(),
            ArrowValue::Direction(ArrowType::None)
        );
        assert!(
            arrow
                .set_property("arrow-type", ArrowValue::Shadow(FrameShadowType::In))
                .is_err()
        );
        OffscreenHost::cycle(&shown(arrow.clone()));
        assert_eq!(
            arrow.shadow_type(),
            FrameShadowType::EtchedOut,
            "getters after destroy"
        );
    });
}

#[test]
fn invisible_screen_and_native_lifecycle() {
    let fixture = NativeFixture::open();
    let display = fixture.display();
    let invisible = fixture
        .context
        .wait_future(Invisible::new(display), NATIVE_TIMEOUT)
        .expect("finishes")
        .expect("invisible realizes on Xvfb");
    let widget = invisible.widget();
    assert!(
        widget.get_realized(),
        "GtkInvisible realizes at construction"
    );
    assert!(widget.get_window().is_some());
    assert_eq!(widget.style_class().get_type_name(), "GtkInvisible");
    let screen = display.get_default_screen();
    assert_eq!(invisible.get_screen().get_number(), screen.get_number());
    let explicit = fixture
        .context
        .wait_future(Invisible::new_for_screen(display, &screen), NATIVE_TIMEOUT)
        .expect("finishes")
        .expect("explicit screen");
    assert_eq!(explicit.property_screen().get_number(), screen.get_number());

    let log = NameLog::watch_widget(&widget);
    let changes = Rc::new(Cell::new(0));
    let counter = changes.clone();
    invisible.connect_screen_notify(move |_| counter.set(counter.get() + 1));
    let same = fixture
        .context
        .wait_future(invisible.set_screen(&screen), NATIVE_TIMEOUT)
        .expect("finishes")
        .expect("same screen");
    assert!(same.is_none(), "setting the same screen does nothing");
    assert_eq!(log.count("screen"), 0);
    fixture
        .context
        .wait_future(invisible.set_property_screen(&screen), NATIVE_TIMEOUT)
        .expect("finishes")
        .expect("property set");
    assert_eq!(
        log.count("screen"),
        1,
        "the property setter notifies an equal value"
    );
    assert_eq!(changes.get(), 1);

    fixture
        .context
        .wait_future(invisible.show(), NATIVE_TIMEOUT)
        .expect("finishes")
        .expect("invisible maps");
    assert!(widget.get_mapped());
    fixture
        .context
        .wait_future(invisible.hide(), NATIVE_TIMEOUT)
        .expect("finishes")
        .expect("invisible unmaps");
    assert!(!widget.get_mapped());
    fixture
        .context
        .wait_future(invisible.destroy(), NATIVE_TIMEOUT)
        .expect("finishes")
        .expect("invisible destroys");
    assert!(widget.is_destroyed());
    assert_eq!(
        invisible.get_screen().get_number(),
        screen.get_number(),
        "after destroy"
    );
    assert!(
        fixture
            .context
            .wait_future(invisible.realize(), NATIVE_TIMEOUT)
            .expect("finishes")
            .is_err()
    );
    let _ = fixture
        .context
        .wait_future(explicit.destroy(), NATIVE_TIMEOUT);
}
