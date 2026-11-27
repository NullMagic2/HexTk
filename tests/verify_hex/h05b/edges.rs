//! Module: hex_toolkit.tests.verify_hex.h05b.edges
//! Purpose: Prove routed-action refusals (read-only deletion, hidden targets, failing numeric Spin
//! activation), handled and stopped clipboard hooks, calendar keyboard guards at the first year,
//! and a SearchEntry body whose owner was dropped while its Entry lives on.
//! Created: 2026-11-24
//! Architecture: Each scenario asserts the typed result and the state left behind; widgets are
//! shown with fixed router bounds or used offscreen.

use crate::hex_h05_support::Log;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::calendar::{
    Calendar, CalendarDate, CalendarError, CalendarKeyAction, CalendarMonthRelation,
};
use hex_toolkit::editable::EditableError;
use hex_toolkit::entry::{Entry, EntryDeleteType, EntryError, EntryMovementStep};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::input::{ActivationKey, InputError, InputOutcome, InputRouter, InputTextAction};
use hex_toolkit::search_entry::SearchEntry;
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;

fn bounds(y: i64) -> PixelRect {
    PixelRect::new(0, y, 60, 20).unwrap()
}

#[test]
fn routed_actions_report_typed_widget_refusals_and_spin_activation_counts_failures() {
    let router = InputRouter::new();
    let entry = Entry::new("fixed").unwrap();
    entry.widget().show().unwrap();
    entry.editable().set_editable(false);
    let id = router.register_entry(&entry, bounds(0)).unwrap();
    router.set_focus(Some(id)).unwrap();
    let delete = InputTextAction::DeleteFromCursor {
        kind: EntryDeleteType::Characters,
        count: -1,
    };
    assert_eq!(
        router.text_action(id, delete),
        Err(InputError::Entry(EntryError::Editable(
            EditableError::ReadOnly
        )))
    );
    let movement = InputTextAction::MoveCursor {
        step: EntryMovementStep::BufferEnds,
        count: -1,
        extend_selection: false,
        resolved_direction: WidgetLayoutDirection::LeftToRight,
    };
    router.text_action(id, movement).unwrap();
    assert_eq!(
        entry.editable().get_position(),
        0,
        "read-only text still moves"
    );
    assert_eq!(entry.get_text().unwrap(), "fixed");
    assert_eq!(
        router.key_activate(ActivationKey::Space),
        InputOutcome::Ignored
    );
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Activated(id)
    );
    entry.widget().hide().unwrap();
    assert_eq!(
        router.text_action(id, movement),
        Err(InputError::UnavailableTarget)
    );
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Ignored
    );

    let adjustment = Adjustment::new(3.0, 0.0, 10.0, 1.0, 1.0, 0.0).unwrap();
    let spin = SpinButton::new(Some(adjustment.clone()), 1.0, 0).unwrap();
    spin.widget().show().unwrap();
    spin.entry().set_text("not a number").unwrap();
    let s = router.register_spin(&spin, bounds(30)).unwrap();
    router.set_focus(Some(s)).unwrap();
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Activated(s),
        "a Spin activation counts even when its numeric update fails"
    );
    // GTK 3.24 (hex2-h05 spinact probe): the always-update policy parses junk as 0, text "0".
    assert_eq!(adjustment.get_value(), 0.0);
    assert_eq!(spin.entry().get_text().unwrap(), "0");
}

#[test]
fn handled_and_stopped_clipboard_hooks_suppress_later_phases() {
    let entry = Entry::new("text").unwrap();
    let log = Log::default();
    let weak = entry.downgrade();
    let sink = log.clone();
    let stopper = entry.connect_copy_clipboard(move |_| {
        sink.push("stopper");
        weak.upgrade().unwrap().stop_clipboard_action();
        false
    });
    let sink = log.clone();
    entry.connect_copy_clipboard(move |_| {
        sink.push("late");
        false
    });
    let sink = log.clone();
    entry.connect_clipboard_after(move |operation| sink.push(format!("after:{operation:?}")));
    entry.editable().select_region(0, None);
    entry.copy_clipboard().unwrap();
    assert_eq!(
        log.take(),
        ["stopper"],
        "a stopped emission runs nothing else"
    );
    assert_eq!(
        entry.take_runtime_error(),
        None,
        "no default transport was attempted"
    );
    assert!(entry.disconnect_copy_clipboard(stopper));
    entry.connect_copy_clipboard(|_| true);
    entry.copy_clipboard().unwrap();
    assert_eq!(log.take(), ["late"], "a handled hook ends the emission");
    assert_eq!(entry.take_runtime_error(), None);
    assert!(!entry.stop_clipboard_action(), "no emission is running");
}

#[test]
fn calendar_keys_need_an_interactive_ancestry_and_refuse_dates_before_year_one() {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let calendar = Calendar::with_date(
        CalendarDate {
            year: 1,
            month: 0,
            day: 5,
        },
        0,
    )
    .unwrap();
    column.add(OwnedWidget::new(calendar.clone())).unwrap();
    column.widget().show_all().unwrap();
    column.widget().set_sensitive(false).unwrap();
    let ltr = WidgetLayoutDirection::LeftToRight;
    assert_eq!(
        calendar.key_action(CalendarKeyAction::Right, false, ltr),
        Err(CalendarError::Widget(WidgetError::Insensitive)),
        "an insensitive ancestor refuses keys"
    );
    column.widget().set_sensitive(true).unwrap();
    assert!(
        calendar
            .key_action(CalendarKeyAction::Right, false, ltr)
            .unwrap()
    );
    assert_eq!(calendar.focus_cell(), Some(0));
    let cell = calendar.snapshot().cells[0];
    let before = calendar.snapshot();
    assert_eq!(
        cell.relation,
        CalendarMonthRelation::Previous,
        "31 December of year 0"
    );
    assert_eq!(
        calendar.key_action(CalendarKeyAction::Space, false, ltr),
        Err(CalendarError::YearOutOfRange(0)),
        "no date before year 1"
    );
    assert_eq!(calendar.snapshot(), before, "a refused key changes nothing");
}

#[test]
fn a_search_entry_body_dropped_while_its_entry_lives_forwards_nothing() {
    let search = SearchEntry::new(|| 0).unwrap();
    let entry = search.entry().clone();
    let log = Log::default();
    let sink = log.clone();
    search.connect_search_changed(move |_| sink.push("changed"));
    let weak = search.downgrade();
    drop(search);
    assert!(
        weak.upgrade().is_none(),
        "the inherited Entry never owns its derived body"
    );
    entry.set_text("still editable").unwrap();
    entry.set_text("").unwrap();
    assert_eq!(entry.get_text().unwrap(), "");
    assert!(
        log.names().is_empty(),
        "no search notification without the body"
    );
    entry.widget().destroy();
    assert_eq!(
        entry.set_text("x"),
        Err(EntryError::Widget(WidgetError::Destroyed))
    );
}
