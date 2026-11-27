//! Module: hex_toolkit.tests.verify_hex.h05.calendar
//! Purpose: Prove the Calendar's Gregorian cells, selectors, marks, display flags, navigation,
//! caller-resolved geometry, keyboard focus and selection, detail queries and detail sizes.
//! Created: 2026-11-18
//! Architecture: Calendars are built with explicit dates and week starts (with_date), so cells
//! are independent of the host clock. November 2026 starts on a Sunday, February 2024 has 29
//! days; expectations follow gtkcalendar.c (forced preceding week, unchanged selections still
//! emit day-selected and month-changed).

use crate::hex_h05_support::Log;
use hex_toolkit::calendar::{
    CALENDAR_CELLS, CALENDAR_COLUMNS, Calendar, CalendarDate, CalendarDisplayOptions,
    CalendarError, CalendarEventKind, CalendarGridMetrics, CalendarKeyAction,
    CalendarMonthRelation, CalendarNavigation, CalendarPropertyValue,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use std::cell::RefCell;
use std::rc::Rc;

const NOVEMBER: u32 = 10;
const FEBRUARY: u32 = 1;
const JANUARY: u32 = 0;
const SUNDAY: u32 = 0;
const MONDAY: u32 = 1;

fn calendar(year: u32, month: u32, day: u32, week_start: u32) -> Calendar {
    Calendar::with_date(CalendarDate { year, month, day }, week_start).unwrap()
}

fn record(calendar: &Calendar, log: &Log) {
    let sink = log.clone();
    calendar.connect_event(move |event| {
        sink.push(match event.kind {
            CalendarEventKind::MonthChanged => "month-changed",
            CalendarEventKind::DaySelected => "day-selected",
            CalendarEventKind::DaySelectedDoubleClick => "day-double",
            CalendarEventKind::PreviousMonth => "prev-month",
            CalendarEventKind::NextMonth => "next-month",
            CalendarEventKind::PreviousYear => "prev-year",
            CalendarEventKind::NextYear => "next-year",
        });
    });
}

fn days(calendar: &Calendar, range: std::ops::Range<usize>) -> Vec<(u32, CalendarMonthRelation)> {
    calendar.snapshot().cells[range]
        .iter()
        .map(|cell| (cell.day, cell.relation))
        .collect()
}

/// A shown calendar, which admits user navigation and key actions.
fn shown(year: u32, month: u32, day: u32) -> Calendar {
    let calendar = calendar(year, month, day, SUNDAY);
    calendar.widget().show().unwrap();
    calendar
}

#[test]
fn gregorian_cells_follow_the_week_start_with_a_forced_preceding_week() {
    use CalendarMonthRelation::{Current, Next, Previous};
    let sunday = calendar(2026, NOVEMBER, 18, SUNDAY);
    // November 1st 2026 is a Sunday: the first row is forced to show October's last week.
    assert_eq!(days(&sunday, 0..2), [(25, Previous), (26, Previous)]);
    assert_eq!(days(&sunday, 6..8), [(31, Previous), (1, Current)]);
    assert_eq!(days(&sunday, 36..38), [(30, Current), (1, Next)]);
    assert_eq!(days(&sunday, 41..42), [(5, Next)]);
    let cells = sunday.snapshot().cells;
    let selected: Vec<usize> = (0..CALENDAR_CELLS)
        .filter(|index| cells[*index].selected)
        .collect();
    assert_eq!(selected, [24], "only the current 18th is selected");

    let monday = calendar(2026, NOVEMBER, 18, MONDAY);
    assert_eq!(days(&monday, 5..7), [(31, Previous), (1, Current)]);
    let leap = calendar(2024, FEBRUARY, 29, MONDAY);
    let current = leap
        .snapshot()
        .cells
        .iter()
        .filter(|cell| cell.relation == Current)
        .count();
    assert_eq!(current, 29, "2024 is a leap year");
    let century = calendar(1900, FEBRUARY, 1, MONDAY);
    let current = century
        .snapshot()
        .cells
        .iter()
        .filter(|cell| cell.relation == Current)
        .count();
    assert_eq!(current, 28, "1900 is not");
    assert_eq!(
        Calendar::with_date(
            CalendarDate {
                year: 2026,
                month: 0,
                day: 1
            },
            7
        )
        .err(),
        Some(CalendarError::WeekStartOutOfRange(7))
    );
}

#[test]
fn selectors_retain_impossible_days_and_unchanged_assignments_still_emit() {
    let calendar = calendar(2026, NOVEMBER, 18, SUNDAY);
    let log = Log::default();
    record(&calendar, &log);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    calendar.connect_changed(move |change| sink.borrow_mut().push(change.kind));
    let notified = Log::default();
    let sink = notified.clone();
    calendar
        .widget()
        .connect_notify(None, move |event| sink.push(event.name));

    calendar.select_day(31).unwrap();
    assert_eq!(calendar.date().day, 31, "November 31 stays a selector");
    assert!(calendar.snapshot().cells.iter().all(|cell| !cell.selected));
    calendar.select_day(31).unwrap();
    assert_eq!(
        log.take(),
        ["day-selected", "day-selected"],
        "unchanged still emits"
    );
    assert_eq!(changes.borrow().len(), 1, "but commits once");
    assert_eq!(notified.take(), ["day"]);

    calendar.select_month(JANUARY, 2027).unwrap();
    assert_eq!(
        calendar.date(),
        CalendarDate {
            year: 2027,
            month: JANUARY,
            day: 31
        }
    );
    assert_eq!(log.take(), ["month-changed"]);
    let mut names = notified.take();
    names.sort();
    assert_eq!(names, ["month", "year"]);
    calendar.select_month(JANUARY, 2027).unwrap();
    assert_eq!(log.take(), ["month-changed"]);
    assert!(notified.take().is_empty());

    for refused in [
        calendar.select_day(32),
        calendar.select_month(12, 2026),
        calendar.select_month(0, 0),
        calendar.select_month(0, 10_000),
    ] {
        assert!(refused.is_err());
    }
    assert_eq!(
        calendar.select_day(32),
        Err(CalendarError::DayOutOfRange(32))
    );
    assert_eq!(
        calendar.date(),
        CalendarDate {
            year: 2027,
            month: JANUARY,
            day: 31
        }
    );
    calendar.select_day(0).unwrap();
    assert_eq!(calendar.date().day, 0, "day zero clears the selection");
    assert_eq!(
        calendar.property("day"),
        Some(CalendarPropertyValue::Number(0))
    );
}

#[test]
fn marks_persist_across_months_and_display_flags_refuse_unknown_bits() {
    let calendar = calendar(2026, NOVEMBER, 1, SUNDAY);
    let count = Rc::new(std::cell::Cell::new(0));
    let sink = count.clone();
    calendar.connect_changed(move |_| sink.set(sink.get() + 1));
    calendar.mark_day(5).unwrap();
    calendar.mark_day(5).unwrap();
    calendar.mark_day(0).unwrap();
    calendar.mark_day(32).unwrap();
    assert_eq!(count.get(), 1, "duplicate and invalid marks are no-ops");
    assert!(calendar.day_is_marked(5));
    assert!(!calendar.day_is_marked(0) && !calendar.day_is_marked(40));
    let marked: Vec<u32> = calendar
        .snapshot()
        .cells
        .iter()
        .filter(|cell| cell.marked)
        .map(|cell| cell.day)
        .collect();
    assert_eq!(marked, [5], "adjacent-month fives are not marked");
    calendar.select_month(FEBRUARY, 2027).unwrap();
    assert!(calendar.day_is_marked(5), "marks persist across months");
    calendar.unmark_day(5).unwrap();
    calendar.mark_day(31).unwrap();
    assert_eq!(calendar.snapshot().marks, 1 << 30);
    calendar.clear_marks().unwrap();
    assert_eq!(calendar.snapshot().marks, 0);

    let defaults = calendar.display_options();
    assert!(defaults.contains(CalendarDisplayOptions::SHOW_HEADING));
    assert!(defaults.contains(CalendarDisplayOptions::SHOW_DAY_NAMES));
    assert_eq!(
        CalendarDisplayOptions::from_bits(1 << 4),
        Err(CalendarError::UnknownDisplayBits(1 << 4))
    );
    let retained = CalendarDisplayOptions::from_bits_retain(1 << 4 | 1);
    assert_eq!(retained.bits(), 1 << 4 | 1);
    let week_numbers =
        CalendarDisplayOptions::from_bits(CalendarDisplayOptions::SHOW_WEEK_NUMBERS.bits())
            .unwrap();
    calendar.set_display_options(week_numbers).unwrap();
    assert_eq!(
        calendar.property("show-week-numbers"),
        Some(CalendarPropertyValue::Bool(true))
    );
    assert_eq!(
        calendar.property("show-heading"),
        Some(CalendarPropertyValue::Bool(false))
    );
    calendar
        .set_property("show-details", CalendarPropertyValue::Bool(true))
        .unwrap();
    assert!(
        calendar
            .display_options()
            .contains(CalendarDisplayOptions::SHOW_DETAILS)
    );
    assert!(
        calendar
            .set_property("bogus", CalendarPropertyValue::Bool(true))
            .is_err()
    );
}

#[test]
fn navigation_moves_months_and_years_then_reselects_a_clamped_day() {
    let hidden = calendar(2024, JANUARY, 31, SUNDAY);
    assert_eq!(
        hidden.navigate(CalendarNavigation::NextMonth),
        Err(CalendarError::Widget(WidgetError::Hidden)),
        "navigation is a user action"
    );
    let calendar = shown(2024, JANUARY, 31);
    let log = Log::default();
    record(&calendar, &log);
    calendar.navigate(CalendarNavigation::NextMonth).unwrap();
    assert_eq!(
        calendar.date(),
        CalendarDate {
            year: 2024,
            month: FEBRUARY,
            day: 29
        }
    );
    assert_eq!(log.take(), ["next-month", "month-changed", "day-selected"]);
    calendar.navigate(CalendarNavigation::NextYear).unwrap();
    assert_eq!(
        calendar.date(),
        CalendarDate {
            year: 2025,
            month: FEBRUARY,
            day: 28
        },
        "the leap day clamps in a common year"
    );
    assert_eq!(log.take(), ["next-year", "month-changed", "day-selected"]);
    calendar
        .navigate(CalendarNavigation::PreviousMonth)
        .unwrap();
    assert_eq!(calendar.date().month, JANUARY);
    assert_eq!(calendar.date().day, 28, "the clamped day is kept");
    log.take();

    // NO_MONTH_CHANGE blocks month steps but not the year helpers.
    calendar
        .set_display_options(CalendarDisplayOptions::NO_MONTH_CHANGE)
        .unwrap();
    calendar
        .navigate(CalendarNavigation::PreviousMonth)
        .unwrap();
    assert_eq!(calendar.date().month, JANUARY);
    assert!(log.take().is_empty());
    calendar.navigate(CalendarNavigation::PreviousYear).unwrap();
    assert_eq!(calendar.date().year, 2024);

    let first = shown(1, JANUARY, 1);
    assert_eq!(
        first.navigate(CalendarNavigation::PreviousYear),
        Err(CalendarError::YearOutOfRange(0))
    );
    assert_eq!(
        first.navigate(CalendarNavigation::PreviousMonth),
        Err(CalendarError::YearOutOfRange(0))
    );
    assert_eq!(
        first.date(),
        CalendarDate {
            year: 1,
            month: JANUARY,
            day: 1
        }
    );
}

#[test]
fn caller_metrics_resolve_day_rectangles_and_mirror_columns_for_rtl() {
    let calendar = calendar(2026, NOVEMBER, 18, SUNDAY);
    let metrics = CalendarGridMetrics {
        day_width: 20,
        row_height: 15,
        header_height: 30,
        day_names_height: 12,
        week_width: 25,
        padding_left: 2,
        padding_top: 3,
        inner_border: 4,
        x_separator: 1,
    };
    let bounds = PixelRect::new(100, 50, 200, 160).unwrap();
    let geometry = calendar.grid_geometry(bounds, metrics, false).unwrap();
    // Week numbers are hidden: left = padding 2 + border 4; top = 30 + 12 + 3 + 4.
    let first = geometry.cells[0];
    assert_eq!(
        (first.x(), first.y(), first.width(), first.height()),
        (106, 99, 20, 15)
    );
    let last = geometry.cells[CALENDAR_CELLS - 1];
    assert_eq!((last.x(), last.y()), (106 + 6 * 20, 99 + 5 * 15));
    assert_eq!(geometry.cell_at(106, 99), Some(0));
    assert_eq!(
        geometry.cell_at(125, 113),
        Some(0),
        "half-open right and bottom edges"
    );
    assert_eq!(geometry.cell_at(126, 99), Some(1));
    assert_eq!(geometry.cell_at(105, 99), None, "padding is not a cell");

    let rtl = calendar.grid_geometry(bounds, metrics, true).unwrap();
    assert_eq!(
        rtl.cells[0].x(),
        100 + 6 * 20,
        "row-major cell 0 is the rightmost column"
    );
    assert_eq!(rtl.cells[CALENDAR_COLUMNS - 1].x(), 100);

    calendar
        .set_display_options(CalendarDisplayOptions::SHOW_WEEK_NUMBERS)
        .unwrap();
    let numbered = calendar.grid_geometry(bounds, metrics, false).unwrap();
    assert_eq!(numbered.cells[0].x(), 100 + 25 + 2 + 4 + 1);
    assert_eq!(
        numbered.cells[0].y(),
        50 + 3 + 4,
        "hidden heading and names take no rows"
    );
    let too_small = PixelRect::new(0, 0, 100, 100).unwrap();
    assert_eq!(
        calendar.grid_geometry(too_small, metrics, false),
        Err(CalendarError::InvalidGeometry)
    );
    let zero = CalendarGridMetrics {
        day_width: 0,
        ..metrics
    };
    assert_eq!(
        calendar.grid_geometry(bounds, zero, false),
        Err(CalendarError::InvalidGeometry)
    );
}

#[test]
fn keyboard_focus_moves_clamps_reverses_for_rtl_and_space_selects() {
    let calendar = shown(2026, NOVEMBER, 18);
    let ltr = WidgetLayoutDirection::LeftToRight;
    let rtl = WidgetLayoutDirection::RightToLeft;
    assert_eq!(calendar.focus_cell(), None);
    assert!(
        !calendar
            .key_action(CalendarKeyAction::Space, false, ltr)
            .unwrap()
    );
    assert!(
        calendar
            .key_action(CalendarKeyAction::Right, false, ltr)
            .unwrap()
    );
    assert_eq!(calendar.focus_cell(), Some(0));
    calendar
        .key_action(CalendarKeyAction::Left, false, ltr)
        .unwrap();
    assert_eq!(calendar.focus_cell(), Some(0), "edges clamp");
    calendar
        .key_action(CalendarKeyAction::Left, false, rtl)
        .unwrap();
    assert_eq!(
        calendar.focus_cell(),
        Some(1),
        "RTL reverses horizontal arrows"
    );
    calendar
        .key_action(CalendarKeyAction::Down, false, ltr)
        .unwrap();
    assert_eq!(calendar.focus_cell(), Some(8));
    calendar
        .key_action(CalendarKeyAction::Up, false, ltr)
        .unwrap();
    calendar
        .key_action(CalendarKeyAction::Up, false, ltr)
        .unwrap();
    assert_eq!(calendar.focus_cell(), Some(1));
    assert_eq!(
        calendar.date().day,
        18,
        "focus is independent of the selection"
    );

    // Space on cell 1 (October 26th): navigate back, then select the original day number.
    let log = Log::default();
    record(&calendar, &log);
    calendar
        .key_action(CalendarKeyAction::Space, false, ltr)
        .unwrap();
    assert_eq!(
        calendar.date(),
        CalendarDate {
            year: 2026,
            month: 9,
            day: 26
        }
    );
    let focus = calendar.focus_cell().unwrap();
    let cell = calendar.snapshot().cells[focus];
    assert_eq!(
        (cell.day, cell.relation),
        (26, CalendarMonthRelation::Current)
    );
    // GTK 3.24 (gtk-k08 calexp probe): the Space month change emits no day-selected of its own;
    // only the selected cell does.
    assert_eq!(log.take(), ["prev-month", "month-changed", "day-selected"]);

    // Control arrows step months and years without RTL reversal.
    calendar
        .key_action(CalendarKeyAction::Right, true, rtl)
        .unwrap();
    assert_eq!(calendar.date().month, NOVEMBER);
    calendar
        .key_action(CalendarKeyAction::Up, true, ltr)
        .unwrap();
    assert_eq!(calendar.date().year, 2025);

    // Pointer presses: a double click reports only for current-month cells.
    log.take();
    calendar.press_cell(10, true).unwrap();
    calendar.press_cell(0, true).unwrap();
    assert_eq!(log.take(), ["day-double"]);
    assert_eq!(
        calendar.press_cell(CALENDAR_CELLS, false),
        Err(CalendarError::InvalidCell)
    );
    calendar.widget().hide().unwrap();
    assert!(
        calendar
            .key_action(CalendarKeyAction::Right, false, ltr)
            .is_err()
    );
}

#[test]
fn detail_queries_map_adjacent_cells_and_detail_sizes_commit_changed_only() {
    let calendar = calendar(2026, JANUARY, 15, SUNDAY);
    assert_eq!(
        calendar.query_detail(0).unwrap(),
        None,
        "no provider, no detail"
    );
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    calendar
        .set_detail_func(Some(Box::new(move |_, date| {
            sink.borrow_mut().push(date);
            (date.day == 1).then(|| format!("<b>{}-{}</b>", date.year, date.month + 1))
        })))
        .unwrap();
    // January 1st 2026 is a Thursday: cells 0..3 are December 2025.
    assert_eq!(
        calendar.query_detail(4).unwrap(),
        Some("<b>2026-1</b>".to_owned())
    );
    assert_eq!(calendar.query_detail(0).unwrap(), None);
    assert_eq!(
        calendar.query_detail(35).unwrap(),
        Some("<b>2026-2</b>".to_owned())
    );
    assert_eq!(
        *seen.borrow(),
        [
            CalendarDate {
                year: 2026,
                month: 0,
                day: 1
            },
            CalendarDate {
                year: 2025,
                month: 11,
                day: 28
            },
            CalendarDate {
                year: 2026,
                month: 1,
                day: 1
            },
        ]
    );
    assert_eq!(
        calendar.query_detail(CALENDAR_CELLS),
        Err(CalendarError::InvalidCell)
    );
    assert!(
        calendar.widget().get_has_tooltip(),
        "a provider enables tooltips"
    );
    calendar.set_detail_func(None).unwrap();
    assert_eq!(calendar.query_detail(4).unwrap(), None);
    assert!(!calendar.widget().get_has_tooltip());
    let early = Calendar::with_date(
        CalendarDate {
            year: 1,
            month: 0,
            day: 1,
        },
        SUNDAY,
    )
    .unwrap();
    early
        .set_detail_func(Some(Box::new(|_, _| Some(String::new()))))
        .unwrap();
    assert_eq!(
        early.query_detail(0),
        Err(CalendarError::YearOutOfRange(0)),
        "a cell before year 1 refuses"
    );

    let notified = Log::default();
    let sink = notified.clone();
    calendar
        .widget()
        .connect_notify(None, move |event| sink.push(event.name));
    assert_eq!(
        (calendar.detail_width_chars(), calendar.detail_height_rows()),
        (0, 0)
    );
    calendar.set_detail_width_chars(-4).unwrap();
    calendar.set_detail_width_chars(-4).unwrap();
    calendar.set_detail_height_rows(300).unwrap();
    assert_eq!(
        (calendar.detail_width_chars(), calendar.detail_height_rows()),
        (-4, 300)
    );
    assert_eq!(
        notified.take(),
        ["detail-width-chars", "detail-height-rows"]
    );
    assert!(
        calendar
            .set_property("detail-width-chars", CalendarPropertyValue::Number(128))
            .is_err(),
        "the property admits only 0..127"
    );
    calendar
        .set_property("detail-width-chars", CalendarPropertyValue::Number(127))
        .unwrap();
    assert_eq!(calendar.detail_width_chars(), 127);
}
