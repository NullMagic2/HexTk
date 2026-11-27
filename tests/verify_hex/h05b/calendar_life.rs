//! Module: hex_toolkit.tests.verify_hex.h05b.calendar_life
//! Purpose: Prove Calendar lifecycles: the detail provider is released on replacement and at
//! destroy, a destroyed Calendar refuses every selector, mark, display, detail, navigation and key
//! write with its last state kept, and nothing is delivered after destroy.
//! Created: 2026-11-24
//! Architecture: Calendars use explicit dates and week starts; observers record committed changes
//! and source events into one Log; provider lifetime is observed through Rc counts.

use crate::hex_h05_support::Log;
use hex_toolkit::calendar::{
    CALENDAR_CELLS, Calendar, CalendarDate, CalendarDisplayOptions, CalendarError,
    CalendarGridMetrics, CalendarKeyAction, CalendarMonthRelation, CalendarNavigation,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use std::rc::Rc;

const DESTROYED: CalendarError = CalendarError::Widget(WidgetError::Destroyed);
const FEBRUARY: u32 = 1;
const MARCH: u32 = 2;
const SUNDAY: u32 = 0;
const MONDAY: u32 = 1;
const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;

fn shown(year: u32, month: u32, day: u32, week_start: u32) -> Calendar {
    let calendar = Calendar::with_date(CalendarDate { year, month, day }, week_start).unwrap();
    calendar.widget().show().unwrap();
    calendar
}

fn record(calendar: &Calendar, log: &Log) {
    let sink = log.clone();
    calendar.connect_changed(move |change| sink.push(format!("changed:{:?}", change.kind)));
    let sink = log.clone();
    calendar.connect_event(move |event| sink.push(format!("event:{:?}", event.kind)));
    let sink = log.clone();
    calendar.connect_property_notify(move |event| sink.push(format!("notify:{}", event.name)));
}

fn metrics() -> CalendarGridMetrics {
    CalendarGridMetrics {
        day_width: 20,
        row_height: 10,
        header_height: 15,
        day_names_height: 12,
        week_width: 18,
        padding_left: 1,
        padding_top: 2,
        inner_border: 3,
        x_separator: 4,
    }
}

#[test]
fn detail_providers_are_replaced_queried_and_released_at_destroy() {
    let calendar = shown(2026, FEBRUARY, 10, MONDAY);
    let probe = Rc::new(());
    let held = probe.clone();
    calendar
        .set_detail_func(Some(Box::new(move |_, date| {
            let _ = &held;
            Some(format!("{}-{}-{}", date.year, date.month + 1, date.day))
        })))
        .unwrap();
    assert_eq!(Rc::strong_count(&probe), 2);
    // February 2026 starts on Sunday; with Monday first, cell 0 is January 26th.
    assert_eq!(
        calendar.query_detail(0).unwrap().as_deref(),
        Some("2026-1-26")
    );
    assert_eq!(
        calendar.query_detail(6).unwrap().as_deref(),
        Some("2026-2-1")
    );
    assert_eq!(
        calendar.query_detail(CALENDAR_CELLS),
        Err(CalendarError::InvalidCell)
    );

    // Replacement releases the old provider before the new one answers, even with empty text.
    let second = Rc::new(());
    let held = second.clone();
    calendar
        .set_detail_func(Some(Box::new(move |_, _| {
            let _ = &held;
            Some(String::new())
        })))
        .unwrap();
    assert_eq!(
        Rc::strong_count(&probe),
        1,
        "the replaced provider is released"
    );
    assert_eq!(
        calendar.query_detail(10).unwrap(),
        Some(String::new()),
        "empty is not None"
    );
    calendar.set_detail_func(None).unwrap();
    assert_eq!(Rc::strong_count(&second), 1, "clearing releases it too");
    assert_eq!(calendar.query_detail(10).unwrap(), None);

    let third = Rc::new(());
    let held = third.clone();
    calendar
        .set_detail_func(Some(Box::new(move |_, _| {
            let _ = &held;
            Some("x".to_owned())
        })))
        .unwrap();
    calendar.widget().destroy();
    assert_eq!(Rc::strong_count(&third), 1, "destroy releases the provider");
    assert_eq!(calendar.query_detail(10).unwrap(), None);

    // A destroyed calendar must not adopt a new provider.
    let late = Rc::new(());
    let held = late.clone();
    let refused = calendar.set_detail_func(Some(Box::new(move |_, _| {
        let _ = &held;
        Some("late".to_owned())
    })));
    assert_eq!(refused, Err(DESTROYED));
    assert_eq!(
        Rc::strong_count(&late),
        1,
        "the refused provider is not retained"
    );
    assert_eq!(calendar.query_detail(10).unwrap(), None);
}

#[test]
fn a_destroyed_calendar_keeps_its_state_and_refuses_every_write_silently() {
    let calendar = shown(2024, FEBRUARY, 29, SUNDAY);
    let log = Log::default();
    record(&calendar, &log);
    calendar.mark_day(29).unwrap();
    calendar.set_detail_width_chars(-3).unwrap();
    calendar.set_detail_height_rows(4).unwrap();
    calendar
        .key_action(CalendarKeyAction::Down, false, LTR)
        .unwrap();
    let names = log.take();
    assert_eq!(
        names,
        [
            "changed:Marks",
            "notify:detail-width-chars",
            "changed:DetailWidth",
            "notify:detail-height-rows",
            "changed:DetailHeight",
            "changed:FocusCell"
        ],
        "signed detail selectors are stored as given"
    );
    let kept = calendar.snapshot();
    assert_eq!(kept.detail_width_chars, -3);

    calendar.widget().destroy();
    log.take();
    let writes: [(&str, Result<(), CalendarError>); 9] = [
        ("select_month", calendar.select_month(MARCH, 2025)),
        ("select_day", calendar.select_day(1)),
        ("mark_day", calendar.mark_day(3)),
        ("unmark_day", calendar.unmark_day(29)),
        ("clear_marks", calendar.clear_marks()),
        (
            "set_display_options",
            calendar.set_display_options(CalendarDisplayOptions::default()),
        ),
        ("set_detail_width_chars", calendar.set_detail_width_chars(9)),
        ("set_detail_height_rows", calendar.set_detail_height_rows(9)),
        ("navigate", calendar.navigate(CalendarNavigation::NextYear)),
    ];
    for (name, result) in writes {
        assert_eq!(result, Err(DESTROYED), "{name} after destroy");
    }
    assert_eq!(calendar.press_cell(10, false), Err(DESTROYED));
    assert_eq!(
        calendar.key_action(CalendarKeyAction::Space, false, LTR),
        Err(DESTROYED)
    );
    assert_eq!(
        calendar.snapshot(),
        kept,
        "every selector keeps its last value"
    );
    assert!(calendar.day_is_marked(29));
    assert!(
        log.names().is_empty(),
        "nothing is delivered: {:?}",
        log.names()
    );
    // Pure geometry needs no live widget and keeps working on the retained flags.
    let bounds = PixelRect::new(0, 0, 300, 200).unwrap();
    assert!(calendar.grid_geometry(bounds, metrics(), false).is_ok());
}

#[test]
fn marks_and_focus_survive_month_changes_and_unchanged_selectors_still_emit() {
    let calendar = shown(2026, FEBRUARY, 31, SUNDAY);
    assert_eq!(calendar.date().day, 31, "an impossible day is retained");
    let log = Log::default();
    record(&calendar, &log);
    calendar.mark_day(31).unwrap();
    calendar.mark_day(31).unwrap();
    calendar.mark_day(0).unwrap();
    calendar.mark_day(32).unwrap();
    assert_eq!(
        log.take(),
        ["changed:Marks"],
        "duplicates and invalid days are no-ops"
    );
    calendar
        .key_action(CalendarKeyAction::Right, false, LTR)
        .unwrap();
    let focus = calendar.focus_cell();
    log.take();

    calendar.select_month(MARCH, 2026).unwrap();
    assert!(calendar.day_is_marked(31), "marks persist across months");
    let march_31 = calendar
        .snapshot()
        .cells
        .iter()
        .find(|cell| cell.day == 31 && cell.relation == CalendarMonthRelation::Current)
        .copied()
        .unwrap();
    assert!(march_31.marked && march_31.selected);
    assert_eq!(
        calendar.focus_cell(),
        focus,
        "focus is not reset by programmatic months"
    );
    assert_eq!(
        log.take(),
        ["notify:month", "changed:Month", "event:MonthChanged"]
    );
    calendar.select_month(MARCH, 2026).unwrap();
    calendar.select_day(31).unwrap();
    assert_eq!(
        log.take(),
        ["event:MonthChanged", "event:DaySelected"],
        "unchanged selectors still emit their source events"
    );
    assert_eq!(
        calendar.select_day(32),
        Err(CalendarError::DayOutOfRange(32))
    );
    assert_eq!(
        calendar.select_month(12, 2026),
        Err(CalendarError::MonthOutOfRange(12))
    );
    assert_eq!(
        calendar.select_month(0, 10_000),
        Err(CalendarError::YearOutOfRange(10_000))
    );
    assert!(matches!(
        CalendarDisplayOptions::from_bits(1 << 20),
        Err(CalendarError::UnknownDisplayBits(_))
    ));
    assert!(log.names().is_empty());

    // Handlers that destroy the calendar stop later handlers of the same emission.
    let weak = calendar.downgrade();
    let sink = log.clone();
    calendar.connect_event(move |_| {
        sink.push("destroying");
        weak.upgrade().unwrap().widget().destroy();
    });
    let sink = log.clone();
    calendar.connect_event(move |_| sink.push("late"));
    log.take();
    calendar.select_day(1).unwrap();
    let names = log.take();
    assert!(names.contains(&"destroying".to_owned()), "{names:?}");
    assert!(
        !names.contains(&"late".to_owned()),
        "pending handlers died: {names:?}"
    );
}
