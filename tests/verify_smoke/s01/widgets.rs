//! Module: hex_toolkit.tests.verify_smoke.s01.widgets
//! Purpose: Smoke ActionBar, Adjustment, Alignment, Orientable, Buildable, ButtonBox, Calendar.
//! Created: 2026-11-13
//! Architecture: Each class is constructed through its public constructors, its GTK 3.24
//! defaults and property round trips are read back with notify counts, and widgets go through
//! the shared offscreen host lifecycle before getters run on the destroyed object.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::action_bar::ActionBar;
use hex_toolkit::adjustment::{Adjustment, AdjustmentProperty};
use hex_toolkit::alignment::{Alignment, AlignmentValue};
use hex_toolkit::box_layout::{BoxOrientation, Orientable};
use hex_toolkit::builder::{Buildable, Builder};
use hex_toolkit::button_box::{ButtonBox, ButtonBoxStyle};
use hex_toolkit::calendar::{
    Calendar, CalendarDate, CalendarDisplayOptions, CalendarPropertyValue,
};
use hex_toolkit::separator::Separator;
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

/// A scrollbar-like range: value 10 in 0..100 with steps 1 and 10 and no page.
const RANGE: [f64; 6] = [10.0, 0.0, 100.0, 1.0, 10.0, 0.0];
const SMOKE_DATE: CalendarDate = CalendarDate {
    year: 2024,
    month: 1,
    day: 15,
};
const MONDAY_WEEK_START: u32 = 1;
const PAST_LAST_DAY: u32 = 32;

fn adjustment() -> Adjustment {
    let [value, lower, upper, step, page, size] = RANGE;
    Adjustment::new(value, lower, upper, step, page, size).unwrap()
}

/// Records every Adjustment property notification by name.
fn adjustment_log(adjustment: &Adjustment) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    adjustment.connect_property_notify(move |event| sink.push(event.property.name()));
    log
}

#[test]
fn action_bar_packs_children_and_maps() {
    on_scenario_stack(|| {
        let bar = ActionBar::new().unwrap();
        assert!(bar.get_center_widget().is_none());
        let start = Button::new("start");
        let end = Button::new("end");
        let center = Label::new("center");
        bar.pack_start(OwnedWidget::new(start.clone())).unwrap();
        bar.pack_end(OwnedWidget::new(end.clone())).unwrap();
        bar.set_center_widget(Some(&OwnedWidget::new(center.clone())))
            .unwrap();
        let current = bar.get_center_widget().expect("center widget");
        assert!(same_widget(&current.widget_state(), &center.widget()));
        bar.set_center_widget(None).unwrap();
        assert!(bar.get_center_widget().is_none());

        let owned = OwnedWidget::new(bar.clone());
        start.widget().show().unwrap();
        end.widget().show().unwrap();
        OffscreenHost::cycle(&owned);
        assert!(bar.get_center_widget().is_none());
    });
}

#[test]
fn adjustment_constructor_defaults_and_boundaries() {
    let adjustment = adjustment();
    assert_eq!(adjustment.get_value(), 10.0);
    assert_eq!(adjustment.get_lower(), 0.0);
    assert_eq!(adjustment.get_upper(), 100.0);
    assert_eq!(adjustment.get_step_increment(), 1.0);
    assert_eq!(adjustment.get_page_increment(), 10.0);
    assert_eq!(adjustment.get_page_size(), 0.0);
    assert_eq!(adjustment.get_minimum_increment(), 1.0);

    let clamped = Adjustment::new(500.0, 0.0, 100.0, 1.0, 10.0, 20.0).unwrap();
    assert_eq!(
        clamped.get_value(),
        80.0,
        "value clamps to upper - page_size"
    );
    let crossed = Adjustment::new(5.0, 10.0, 0.0, 0.0, 0.0, 0.0).unwrap();
    assert_eq!(
        crossed.get_value(),
        10.0,
        "crossed bounds collapse to lower"
    );
    assert_eq!(crossed.get_minimum_increment(), 0.0);
    assert!(Adjustment::new(f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0).is_err());
}

#[test]
fn adjustment_round_trips_notify_once_per_change() {
    let adjustment = adjustment();
    let log = adjustment_log(&adjustment);
    let value_changes = Rc::new(Cell::new(0));
    let changes = Rc::new(Cell::new(0));
    let counter = value_changes.clone();
    adjustment.connect_value_changed(move |_| counter.set(counter.get() + 1));
    let counter = changes.clone();
    adjustment.connect_changed(move |_| counter.set(counter.get() + 1));

    adjustment.set_value(150.0).unwrap();
    assert_eq!(adjustment.get_value(), 100.0);
    adjustment.set_value(100.0).unwrap();
    assert_eq!(log.count("value"), 1);
    assert_eq!(value_changes.get(), 1);

    for (property, value) in [
        (AdjustmentProperty::Lower, 5.0),
        (AdjustmentProperty::Upper, 200.0),
        (AdjustmentProperty::StepIncrement, 2.0),
        (AdjustmentProperty::PageIncrement, 20.0),
        (AdjustmentProperty::PageSize, 4.0),
    ] {
        adjustment.set_numeric_property(property, value).unwrap();
        assert_eq!(adjustment.property(property), value);
        assert_eq!(log.count(property.name()), 1, "{}", property.name());
    }
    adjustment.set_lower(5.0).unwrap();
    assert_eq!(log.count("lower"), 1, "an equal lower stays quiet");
    assert_eq!(changes.get(), 5);
    assert_eq!(adjustment.get_minimum_increment(), 2.0);
}

#[test]
fn adjustment_configure_and_clamp_page() {
    let adjustment = adjustment();
    let changes = Rc::new(Cell::new(0));
    let counter = changes.clone();
    adjustment.connect_changed(move |_| counter.set(counter.get() + 1));
    adjustment
        .configure(40.0, 0.0, 50.0, 5.0, 25.0, 10.0)
        .unwrap();
    assert_eq!(adjustment.get_value(), 40.0);
    assert_eq!(adjustment.get_upper(), 50.0);
    assert_eq!(adjustment.get_page_size(), 10.0);
    assert_eq!(changes.get(), 1, "configure emits changed once");

    adjustment.clamp_page(5.0, 8.0).unwrap();
    assert_eq!(
        adjustment.get_value(),
        5.0,
        "page moves to show the range start"
    );
    adjustment.clamp_page(20.0, 45.0).unwrap();
    assert_eq!(adjustment.get_value(), 20.0);
    assert!(adjustment.clamp_page(9.0, 1.0).is_err());
    assert!(adjustment.set_value(f64::INFINITY).is_err());
    assert_eq!(adjustment.get_value(), 20.0);
}

#[test]
fn alignment_defaults_round_trip_and_clamp() {
    let alignment = Alignment::new(0.5, 0.5, 1.0, 1.0).unwrap();
    for (name, value) in [
        ("xalign", 0.5),
        ("yalign", 0.5),
        ("xscale", 1.0),
        ("yscale", 1.0),
    ] {
        assert_eq!(
            alignment.get_property(name).unwrap(),
            AlignmentValue::Fraction(value)
        );
    }
    assert_eq!(alignment.get_padding(), [0; 4]);

    let clamped = Alignment::new(-1.0, 2.0, 0.25, 0.75).unwrap();
    assert_eq!(
        clamped.get_property("xalign").unwrap(),
        AlignmentValue::Fraction(0.0)
    );
    assert_eq!(
        clamped.get_property("yalign").unwrap(),
        AlignmentValue::Fraction(1.0)
    );
    assert!(Alignment::new(f32::NAN, 0.0, 0.0, 0.0).is_err());

    let log = NameLog::default();
    let sink = log.clone();
    alignment.connect_changed(move |name| sink.push(name));
    alignment.set(0.0, 0.5, 1.0, 0.5).unwrap();
    alignment.set(0.0, 0.5, 1.0, 0.5).unwrap();
    assert_eq!(log.count("xalign"), 1);
    assert_eq!(log.count("yscale"), 1);
    assert_eq!(log.len(), 2, "unchanged fields stay quiet");

    log.clear();
    alignment.set_padding(1, 2, 3, 4).unwrap();
    alignment.set_padding(1, 2, 3, 4).unwrap();
    assert_eq!(alignment.get_padding(), [1, 2, 3, 4]);
    for name in [
        "top-padding",
        "bottom-padding",
        "left-padding",
        "right-padding",
    ] {
        assert_eq!(log.count(name), 1, "{name}");
    }
    alignment
        .set_property("right-padding", AlignmentValue::Padding(9))
        .unwrap();
    assert_eq!(alignment.get_padding(), [1, 2, 3, 9]);
    assert!(alignment.get_property("no-such-property").is_err());
}

#[test]
fn alignment_child_and_lifecycle() {
    on_scenario_stack(|| {
        let alignment = Alignment::new(0.5, 0.5, 1.0, 1.0).unwrap();
        let label = Label::new("child");
        alignment
            .set_child(Some(OwnedWidget::new(label.clone())))
            .unwrap();
        let child = alignment.child().expect("child");
        assert!(same_widget(&child.widget_state(), &label.widget()));
        alignment.set_child(None).unwrap();
        assert!(alignment.child().is_none());

        alignment
            .set_child(Some(OwnedWidget::new(label.clone())))
            .unwrap();
        label.widget().show().unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(alignment.clone()));
        assert!(alignment.child().is_none(), "destroy releases the child");
        assert_eq!(alignment.get_padding(), [0; 4]);
    });
}

#[test]
fn orientable_box_and_separator_round_trip() {
    let column = WidgetBox::new(BoxOrientation::Horizontal, 0);
    assert_eq!(
        Orientable::get_orientation(&column),
        BoxOrientation::Horizontal
    );
    let log = NameLog::watch_widget(&column.widget());
    Orientable::set_orientation(&column, BoxOrientation::Vertical).unwrap();
    Orientable::set_orientation(&column, BoxOrientation::Vertical).unwrap();
    assert_eq!(
        Orientable::get_orientation(&column),
        BoxOrientation::Vertical
    );
    assert_eq!(log.count("orientation"), 1);

    let separator = Separator::new(BoxOrientation::Horizontal);
    let log = NameLog::watch_widget(&separator.widget());
    Orientable::set_orientation(&separator, BoxOrientation::Vertical).unwrap();
    assert_eq!(
        Orientable::get_orientation(&separator),
        BoxOrientation::Vertical
    );
    assert_eq!(log.count("orientation"), 1);
}

#[test]
fn buildable_name_property_and_child() {
    let builder = Builder::new();
    let label = Label::new("plain");
    let buildable = Buildable::new(OwnedWidget::new(label.clone()));
    assert!(buildable.get_name().is_none());
    buildable.set_name("smoke-label").unwrap();
    assert_eq!(buildable.get_name().as_deref(), Some("smoke-label"));
    buildable
        .set_buildable_property(&builder, "label", "Built")
        .unwrap();
    assert_eq!(label.label(), "Built");
    assert!(
        buildable
            .set_buildable_property(&builder, "no-such-property", "1")
            .is_err()
    );
    assert!(
        buildable
            .get_internal_child(&builder, "missing")
            .unwrap()
            .is_none()
    );
    buildable.parser_finished(&builder).unwrap();

    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let parent = Buildable::new(OwnedWidget::new(column.clone()));
    parent
        .add_child(&builder, &OwnedWidget::new(Label::new("added")), None)
        .unwrap();
    assert_eq!(column.snapshot().children.len(), 1);
}

#[test]
fn button_box_constructors_layout_and_child_policies() {
    on_scenario_stack(|| {
        let horizontal = ButtonBox::new_hbutton_box();
        let vertical = ButtonBox::new_vbutton_box();
        assert_eq!(horizontal.get_layout(), ButtonBoxStyle::Edge);
        assert_eq!(vertical.get_layout(), ButtonBoxStyle::Edge);
        assert_eq!(
            Orientable::get_orientation(&horizontal.body()),
            BoxOrientation::Horizontal
        );
        assert_eq!(
            Orientable::get_orientation(&vertical.body()),
            BoxOrientation::Vertical
        );

        let buttons = ButtonBox::new(BoxOrientation::Horizontal);
        assert_eq!(
            buttons.get_property("layout-style").unwrap(),
            ButtonBoxStyle::Edge
        );
        let log = NameLog::watch_widget(&buttons.widget());
        buttons.set_layout(ButtonBoxStyle::Center).unwrap();
        buttons.set_layout(ButtonBoxStyle::Center).unwrap();
        assert_eq!(buttons.get_layout(), ButtonBoxStyle::Center);
        assert_eq!(log.count("layout-style"), 1);
        assert!(buttons.get_property("spacing-style").is_err());

        let button = Button::new("ok");
        let child = buttons.add(OwnedWidget::new(button.clone())).unwrap();
        assert!(!buttons.get_child_secondary(child).unwrap());
        assert!(!buttons.get_child_non_homogeneous(child).unwrap());
        buttons.set_child_secondary(child, true).unwrap();
        buttons.set_child_non_homogeneous(child, true).unwrap();
        assert!(buttons.get_child_secondary(child).unwrap());
        assert!(buttons.get_child_non_homogeneous(child).unwrap());

        button.widget().show().unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(buttons.clone()));
        assert_eq!(buttons.get_layout(), ButtonBoxStyle::Center);
    });
}

#[test]
fn calendar_defaults_and_display_properties() {
    let calendar = Calendar::with_date(SMOKE_DATE, MONDAY_WEEK_START).unwrap();
    assert_eq!(calendar.date(), SMOKE_DATE);
    assert_eq!(
        calendar.display_options(),
        CalendarDisplayOptions::default()
    );
    let defaults = calendar.display_options();
    assert!(defaults.contains(CalendarDisplayOptions::SHOW_HEADING));
    assert!(defaults.contains(CalendarDisplayOptions::SHOW_DAY_NAMES));
    assert!(defaults.contains(CalendarDisplayOptions::SHOW_DETAILS));
    assert!(!defaults.contains(CalendarDisplayOptions::SHOW_WEEK_NUMBERS));
    for (name, value) in [
        ("show-heading", true),
        ("show-day-names", true),
        ("no-month-change", false),
        ("show-week-numbers", false),
        ("show-details", true),
    ] {
        assert_eq!(
            calendar.property(name),
            Some(CalendarPropertyValue::Bool(value)),
            "{name}"
        );
    }
    assert_eq!(calendar.detail_width_chars(), 0);
    assert_eq!(calendar.detail_height_rows(), 0);
    assert_eq!(
        calendar.property("year"),
        Some(CalendarPropertyValue::Number(2024))
    );

    let log = NameLog::watch_widget(&calendar.widget());
    calendar
        .set_property("show-week-numbers", CalendarPropertyValue::Bool(true))
        .unwrap();
    calendar
        .set_property("show-week-numbers", CalendarPropertyValue::Bool(true))
        .unwrap();
    assert_eq!(log.count("show-week-numbers"), 1);
    calendar.set_detail_width_chars(4).unwrap();
    calendar.set_detail_width_chars(4).unwrap();
    calendar.set_detail_height_rows(2).unwrap();
    assert_eq!(calendar.detail_width_chars(), 4);
    assert_eq!(calendar.detail_height_rows(), 2);
    assert_eq!(log.count("detail-width-chars"), 1);
    assert_eq!(log.count("detail-height-rows"), 1);
    assert!(
        calendar
            .set_property("no-such-property", CalendarPropertyValue::Bool(true))
            .is_err()
    );
}

#[test]
fn calendar_selection_marks_and_lifecycle() {
    on_scenario_stack(|| {
        let calendar = Calendar::with_date(SMOKE_DATE, MONDAY_WEEK_START).unwrap();
        let log = NameLog::watch_widget(&calendar.widget());
        calendar.select_month(5, 2025).unwrap();
        assert_eq!(calendar.date().month, 5);
        assert_eq!(calendar.date().year, 2025);
        assert_eq!(log.count("month"), 1);
        assert_eq!(log.count("year"), 1);
        calendar.select_day(3).unwrap();
        assert_eq!(calendar.date().day, 3);
        assert_eq!(log.count("day"), 1);
        calendar.select_day(0).unwrap();
        assert_eq!(calendar.date().day, 0, "day 0 clears the selection");
        assert!(calendar.select_day(PAST_LAST_DAY).is_err());

        calendar.mark_day(7).unwrap();
        assert!(calendar.day_is_marked(7));
        calendar.unmark_day(7).unwrap();
        assert!(!calendar.day_is_marked(7));
        calendar.mark_day(9).unwrap();
        calendar.clear_marks().unwrap();
        assert!(!calendar.day_is_marked(9));
        assert!(!calendar.day_is_marked(PAST_LAST_DAY));

        OffscreenHost::cycle(&OwnedWidget::new(calendar.clone()));
        assert_eq!(calendar.date().year, 2025);
    });
}

#[test]
fn calendar_new_selects_today() {
    let calendar = Calendar::new().unwrap();
    let date = calendar.date();
    assert!((1..=31).contains(&date.day));
    assert!(date.month < 12);
}
