//! Module: hex_toolkit.tests.verify_hex.fb.calendar
//! Purpose: Verify Calendar detail text limits, recursion admission, captured detail frames and
//! detail-size revisions.
//! Created: 2026-12-02
//! Architecture: A calendar with a recording detail provider; frames are captured, the calendar
//! is changed (also inside the provider) and the reports compared with the returned text.

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::calendar::{Calendar, CalendarError, MAX_CALENDAR_DETAIL_BYTES};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SAMPLE_CELL: usize = 10;

fn with_detail(text: impl Fn() -> Option<String> + 'static) -> Calendar {
    let calendar = Calendar::new().unwrap();
    calendar
        .set_detail_func(Some(Box::new(move |_, _| text())))
        .unwrap();
    calendar
}

#[test]
fn detail_text_is_nul_free_capped_at_sixteen_kib_and_keeps_empty_and_markup() {
    let exact = "é".repeat(MAX_CALENDAR_DETAIL_BYTES / 2);
    assert_eq!(exact.len(), MAX_CALENDAR_DETAIL_BYTES);
    let shared = exact.clone();
    let calendar = with_detail(move || Some(shared.clone()));
    assert_eq!(calendar.query_detail(SAMPLE_CELL).unwrap(), Some(exact));
    let calendar = with_detail(|| Some("x".repeat(MAX_CALENDAR_DETAIL_BYTES + 1)));
    assert_eq!(
        calendar.query_detail(SAMPLE_CELL),
        Err(CalendarError::DetailTooLong(MAX_CALENDAR_DETAIL_BYTES + 1))
    );
    let calendar = with_detail(|| Some("a\0b".to_owned()));
    assert_eq!(
        calendar.query_detail(SAMPLE_CELL),
        Err(CalendarError::DetailContainsNul)
    );
    let calendar = with_detail(|| Some(String::new()));
    assert_eq!(calendar.query_detail(SAMPLE_CELL), Ok(Some(String::new())));
    let calendar = with_detail(|| None);
    assert_eq!(
        calendar.query_detail(SAMPLE_CELL),
        Ok(None),
        "None stays distinct"
    );
    let calendar = with_detail(|| Some("<b>bold</b> &amp;".to_owned()));
    assert_eq!(
        calendar.query_detail(SAMPLE_CELL).unwrap().as_deref(),
        Some("<b>bold</b> &amp;"),
        "markup is returned raw"
    );
    assert_eq!(calendar.query_detail(99), Err(CalendarError::InvalidCell));
}

#[test]
fn nested_detail_queries_are_refused_and_the_outer_one_completes() {
    let calendar = Calendar::new().unwrap();
    let nested = Rc::new(RefCell::new(None));
    let sink = nested.clone();
    calendar
        .set_detail_func(Some(Box::new(move |calendar, _| {
            *sink.borrow_mut() = Some(calendar.query_detail(SAMPLE_CELL));
            Some("outer".to_owned())
        })))
        .unwrap();
    assert_eq!(
        calendar.query_detail(SAMPLE_CELL).unwrap().as_deref(),
        Some("outer")
    );
    assert_eq!(
        *nested.borrow(),
        Some(Err(CalendarError::RecursiveDetailQuery))
    );
    assert_eq!(
        calendar.query_detail(SAMPLE_CELL).unwrap().as_deref(),
        Some("outer"),
        "admission is released after each query"
    );
}

#[test]
fn detail_frames_refuse_foreign_or_changed_calendars_and_keep_returned_text() {
    let calendar = with_detail(|| Some("note".to_owned()));
    let frame = calendar.capture_detail_frame().unwrap();
    let report = frame.query(&calendar, SAMPLE_CELL).unwrap();
    assert_eq!(report.detail.as_deref(), Some("note"));
    assert_eq!(report.current_after, Ok(()));
    assert_eq!(report.date.year, frame.state().date.year);
    let other = with_detail(|| Some("note".to_owned()));
    assert_eq!(
        frame.query(&other, SAMPLE_CELL),
        Err(CalendarError::ForeignDetailFrame)
    );
    calendar.mark_day(3).unwrap();
    calendar.unmark_day(3).unwrap();
    assert_eq!(
        frame.query(&calendar, SAMPLE_CELL).err(),
        None,
        "a reverted state compares equal; marks do not change identity"
    );
    calendar.select_day(5).unwrap();
    assert_eq!(
        frame.query(&calendar, SAMPLE_CELL),
        Err(CalendarError::StaleDetailFrame)
    );
    let frame = calendar.capture_detail_frame().unwrap();
    calendar
        .set_detail_func(Some(Box::new(|_, _| Some("note".to_owned()))))
        .unwrap();
    assert_eq!(
        frame.query(&calendar, SAMPLE_CELL),
        Err(CalendarError::StaleDetailFrame),
        "a replaced provider makes the frame stale"
    );

    let changing = Calendar::new().unwrap();
    let weak = Rc::new(RefCell::new(None::<hex_toolkit::widget::WidgetState>));
    let target = weak.clone();
    changing
        .set_detail_func(Some(Box::new(move |calendar, _| {
            calendar.select_day(9).unwrap();
            if let Some(widget) = target.borrow().as_ref() {
                widget.destroy();
            }
            Some("returned".to_owned())
        })))
        .unwrap();
    let frame = changing.capture_detail_frame().unwrap();
    let report = frame.query(&changing, SAMPLE_CELL).unwrap();
    assert_eq!(report.detail.as_deref(), Some("returned"));
    assert_eq!(report.current_after, Err(CalendarError::StaleDetailFrame));
    let frame = changing.capture_detail_frame().unwrap();
    *weak.borrow_mut() = Some(changing.widget());
    let report = frame.query(&changing, SAMPLE_CELL).unwrap();
    assert_eq!(
        report.detail.as_deref(),
        Some("returned"),
        "the returned detail survives destruction in the callback"
    );
    assert!(report.current_after.is_err());
    assert!(
        frame.query(&changing, SAMPLE_CELL).is_err(),
        "destroyed is terminal"
    );
}

#[test]
fn detail_size_revisions_invalidate_frames_and_destruction_keeps_the_committed_value() {
    let calendar = with_detail(|| Some("x".to_owned()));
    let start = calendar.detail_size_revision();
    calendar.set_detail_width_chars(0).unwrap();
    assert_eq!(
        calendar.detail_size_revision(),
        start,
        "an equal value is a no-op"
    );
    let frame = calendar.capture_detail_frame().unwrap();
    calendar.set_detail_width_chars(4).unwrap();
    assert_eq!(calendar.detail_size_revision(), start + 1);
    calendar.set_detail_width_chars(0).unwrap();
    assert_eq!(
        frame.query(&calendar, SAMPLE_CELL),
        Err(CalendarError::StaleDetailFrame),
        "a reverted size still advanced the revision"
    );
    calendar.set_detail_height_rows(2).unwrap();
    assert_eq!(calendar.detail_size_revision(), start + 3);

    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let doomed = Calendar::new().unwrap();
    column
        .pack_start(OwnedWidget::new(doomed.clone()), false, false, 0)
        .unwrap();
    let frame = doomed.capture_detail_frame().unwrap();
    let widget = doomed.widget();
    let fired = Rc::new(Cell::new(0));
    let sink = fired.clone();
    doomed.connect_changed(move |_| {
        sink.set(sink.get() + 1);
        widget.destroy();
    });
    let result = doomed.set_detail_width_chars(7);
    assert_eq!(fired.get(), 1);
    assert_eq!(doomed.detail_width_chars(), 7, "the committed prefix stays");
    assert_eq!(result, Ok(()), "the setter's own commit is not rolled back");
    assert!(frame.query(&doomed, SAMPLE_CELL).is_err());
    assert_eq!(
        doomed.set_detail_height_rows(3),
        Err(CalendarError::Widget(
            hex_toolkit::widget::WidgetError::Destroyed
        ))
    );
}
