//! Module: hex_toolkit.tests.verify_gtk.k08.calendar
//! Purpose: Sweep GtkCalendar properties, members, keyboard navigation, guarded inputs and
//! signals in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/calendar.out (V/probes/gtk-k08/calendar.c, LC_ALL=C, so
//! weeks start on Sunday). Each row runs on a fresh calendar showing 15 June 2024 (month is
//! zero-based); the log interleaves notify names ("n:month") with the calendar signals. Key rows
//! use the caller-routed key_action, the twin of a key press on a mapped calendar.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log, SignalCase, check_signal, destroyed_or, refused};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::calendar::{
    Calendar, CalendarDate, CalendarDisplayOptions, CalendarEventKind, CalendarKeyAction,
    CalendarPropertyValue,
};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/calendar.out");
const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
/// Destroyed rows under terminal destroy: a destroyed calendar refuses every write and emits no
/// signal (GTK's disposed calendar takes the writes and runs handlers connected after dispose).
const DESTROYED_ROWS: [(&str, &str); 9] = [
    ("select_month", "2024 5 15|[]"),
    ("select_day", "2024 5 15|[]"),
    ("select_day zero", "2024 5 15|[]"),
    ("mark_day", "0 0|[]"),
    ("unmark_day", "0|[]"),
    ("clear_marks", "0 0|[]"),
    ("set_display_options", "0x23|[]"),
    ("set_detail_width_chars", "0|[]"),
    ("set_detail_height_rows", "0|[]"),
];

fn event_name(kind: CalendarEventKind) -> &'static str {
    match kind {
        CalendarEventKind::MonthChanged => "month-changed",
        CalendarEventKind::DaySelected => "day-selected",
        CalendarEventKind::DaySelectedDoubleClick => "day-selected-double-click",
        CalendarEventKind::PreviousMonth => "prev-month",
        CalendarEventKind::NextMonth => "next-month",
        CalendarEventKind::PreviousYear => "prev-year",
        CalendarEventKind::NextYear => "next-year",
    }
}

fn calendar() -> Calendar {
    let date = CalendarDate {
        year: 2024,
        month: 5,
        day: 15,
    };
    Calendar::with_date(date, 0).expect("the calendar builds")
}

fn watch(c: &Calendar, log: &Log) {
    let sink = log.clone();
    c.widget()
        .connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
    let sink = log.clone();
    c.connect_event(move |event| sink.push(event_name(event.kind)));
}

fn date(c: &Calendar) -> String {
    let d = c.date();
    format!("{} {} {}", d.year, d.month, d.day)
}

fn marked(c: &Calendar, day: u32) -> u8 {
    u8::from(c.day_is_marked(day))
}

fn key(c: &Calendar, action: CalendarKeyAction, control: bool) -> String {
    let handled = c.key_action(action, control, LTR).unwrap_or(false);
    format!("{} {}", u8::from(handled), date(c))
}

type Member = fn(&Calendar, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("get_date", |c, _| date(c)),
        ("select_month", |c, _| {
            let _ = c.select_month(1, 2025);
            let _ = c.select_month(1, 2025);
            date(c)
        }),
        ("select_day", |c, _| {
            let _ = c.select_day(20);
            let _ = c.select_day(20);
            date(c)
        }),
        ("select_day zero", |c, _| {
            let _ = c.select_day(0);
            date(c)
        }),
        ("mark_day", |c, _| {
            let _ = c.mark_day(3);
            let _ = c.mark_day(3);
            format!("{} {}", marked(c, 3), marked(c, 4))
        }),
        ("unmark_day", |c, log| {
            let _ = c.mark_day(3);
            log.take();
            let _ = c.unmark_day(3);
            let _ = c.unmark_day(3);
            marked(c, 3).to_string()
        }),
        ("clear_marks", |c, log| {
            let _ = c.mark_day(3);
            let _ = c.mark_day(9);
            log.take();
            let _ = c.clear_marks();
            format!("{} {}", marked(c, 3), marked(c, 9))
        }),
        ("set_display_options", |c, _| {
            let options = CalendarDisplayOptions::from_bits_retain(
                CalendarDisplayOptions::SHOW_HEADING.bits()
                    | CalendarDisplayOptions::SHOW_WEEK_NUMBERS.bits(),
            );
            let _ = c.set_display_options(options);
            let _ = c.set_display_options(options);
            format!("{:#x}", c.display_options().bits())
        }),
        ("set_detail_width_chars", |c, _| {
            let _ = c.set_detail_width_chars(5);
            let _ = c.set_detail_width_chars(5);
            c.detail_width_chars().to_string()
        }),
        ("set_detail_height_rows", |c, _| {
            let _ = c.set_detail_height_rows(3);
            let _ = c.set_detail_height_rows(3);
            c.detail_height_rows().to_string()
        }),
        ("getters", |c, _| {
            format!(
                "{} {:#x} {} {} {}",
                date(c),
                c.display_options().bits(),
                c.detail_width_chars(),
                c.detail_height_rows(),
                marked(c, 15)
            )
        }),
        ("key next month", |c, _| {
            key(c, CalendarKeyAction::Right, true)
        }),
        ("key prev month", |c, _| {
            key(c, CalendarKeyAction::Left, true)
        }),
        ("key prev year", |c, _| key(c, CalendarKeyAction::Up, true)),
        ("key next year", |c, _| {
            key(c, CalendarKeyAction::Down, true)
        }),
        ("key no month change", |c, log| {
            let bits = c.display_options().bits() | CalendarDisplayOptions::NO_MONTH_CHANGE.bits();
            let _ = c.set_display_options(CalendarDisplayOptions::from_bits_retain(bits));
            log.take();
            key(c, CalendarKeyAction::Right, true)
        }),
        ("key space", |c, log| {
            let _ = c.key_action(CalendarKeyAction::Right, false, LTR);
            log.take();
            key(c, CalendarKeyAction::Space, false)
        }),
        ("key day overflow", |c, log| {
            let _ = c.select_month(0, 2024);
            let _ = c.select_day(31);
            log.take();
            key(c, CalendarKeyAction::Right, true)
        }),
    ]
}

fn sweep_members(title: &'static str, keys: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members() {
                if name.starts_with("key") != keys || (keys && phase != Phase::Mapped) {
                    continue;
                }
                let c = calendar();
                let _placed = scene.place(&OwnedWidget::new(c.clone()), phase);
                let log = Log::default();
                watch(&c, &log);
                let result = run(&c, &log);
                let got = format!("{result}|{}", log.take());
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    want = destroyed_or(&DESTROYED_ROWS, name, want);
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn calendar_members_act_like_gtk_in_every_phase() {
    sweep_members("calendar members", false);
}

#[test]
fn calendar_keys_move_months_years_and_selection_like_gtk() {
    sweep_members("calendar keys", true);
}

const PROPERTIES: [(&str, CalendarPropertyValue); 10] = [
    ("year", CalendarPropertyValue::Number(2030)),
    ("month", CalendarPropertyValue::Number(2)),
    ("day", CalendarPropertyValue::Number(3)),
    ("detail-width-chars", CalendarPropertyValue::Number(4)),
    ("detail-height-rows", CalendarPropertyValue::Number(2)),
    ("no-month-change", CalendarPropertyValue::Bool(true)),
    ("show-day-names", CalendarPropertyValue::Bool(false)),
    ("show-details", CalendarPropertyValue::Bool(false)),
    ("show-heading", CalendarPropertyValue::Bool(false)),
    ("show-week-numbers", CalendarPropertyValue::Bool(true)),
];

fn show(c: &Calendar, name: &str) -> String {
    match c.property(name) {
        Some(CalendarPropertyValue::Number(value)) => value.to_string(),
        Some(CalendarPropertyValue::Bool(value)) => value.to_string(),
        None => "<none>".to_owned(),
    }
}

#[test]
fn calendar_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("calendar properties");
        for phase in Phase::ALL {
            for (name, value) in PROPERTIES {
                let c = calendar();
                let _placed = scene.place(&OwnedWidget::new(c.clone()), phase);
                let log = Log::default();
                watch(&c, &log);
                let default = show(&c, name);
                let _ = c.set_property(name, value);
                let after = show(&c, name);
                let first = log.take();
                let _ = c.set_property(name, value);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let mut want = table
                    .want(&format!("{}|prop:{name}", phase.label()))
                    .to_owned();
                if phase == Phase::Destroyed {
                    want = refused(&want);
                }
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

type Boundary = fn(&Calendar) -> String;

fn boundaries() -> Vec<(&'static str, Boundary)> {
    vec![
        ("select_month 12", |c| {
            let _ = c.select_month(12, 2024);
            date(c)
        }),
        ("select_day 32", |c| {
            let _ = c.select_day(32);
            date(c)
        }),
        ("mark_day out of range", |c| {
            let _ = c.mark_day(0);
            let _ = c.mark_day(40);
            format!("{} {}", marked(c, 0), marked(c, 40))
        }),
        ("unmark unmarked", |c| {
            let _ = c.unmark_day(5);
            "-".to_owned()
        }),
        ("detail width negative", |c| {
            let _ = c.set_detail_width_chars(-3);
            c.detail_width_chars().to_string()
        }),
        ("detail height negative", |c| {
            let _ = c.set_detail_height_rows(-3);
            c.detail_height_rows().to_string()
        }),
        ("detail width prop out of range", |c| {
            let _ = c.set_property("detail-width-chars", CalendarPropertyValue::Number(500));
            c.detail_width_chars().to_string()
        }),
        ("day 31 in february", |c| {
            let _ = c.select_month(1, 2024);
            let _ = c.select_day(31);
            date(c)
        }),
        ("month prop out of range", |c| {
            let _ = c.set_property("month", CalendarPropertyValue::Number(12));
            date(c)
        }),
        ("unknown display bit", |c| {
            let bits = 0x40 | CalendarDisplayOptions::SHOW_HEADING.bits();
            let _ = c.set_display_options(CalendarDisplayOptions::from_bits_retain(bits));
            format!("{:#x}", c.display_options().bits())
        }),
    ]
}

#[test]
fn calendar_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("calendar boundaries");
        for (name, run) in boundaries() {
            let c = calendar();
            let log = Log::default();
            watch(&c, &log);
            let got = format!("{}|{}", run(&c), log.take());
            sweep.check(
                name,
                "boundary",
                got.as_str(),
                table.want(&format!("boundary|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn calendar_signals_dispatch_and_die_with_the_calendar_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("calendar signals");
        let signals = [
            ("month-changed", CalendarEventKind::MonthChanged),
            ("day-selected", CalendarEventKind::DaySelected),
            ("next-month", CalendarEventKind::NextMonth),
            ("prev-month", CalendarEventKind::PreviousMonth),
            ("next-year", CalendarEventKind::NextYear),
            ("prev-year", CalendarEventKind::PreviousYear),
        ];
        for (name, kind) in signals {
            let c = calendar();
            let _placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
            let (connect, off, trigger) = (c.downgrade(), c.downgrade(), c.downgrade());
            let case = SignalCase {
                widget: c.widget(),
                connect: Box::new(move |hook| {
                    let c = connect.upgrade()?;
                    if c.widget().is_destroyed() {
                        return None;
                    }
                    Some(c.connect_event(move |event| {
                        if event.kind == kind {
                            hook();
                        }
                    }))
                }),
                disconnect: Rc::new(move |id| {
                    off.upgrade().is_some_and(|c| c.disconnect_event(id))
                }),
                trigger: Box::new(move || {
                    let Some(c) = trigger.upgrade() else {
                        return;
                    };
                    let _ = match kind {
                        CalendarEventKind::MonthChanged => c.select_month(3, 2024),
                        CalendarEventKind::DaySelected => c.select_day(4),
                        CalendarEventKind::NextMonth => {
                            c.key_action(CalendarKeyAction::Right, true, LTR).map(drop)
                        }
                        CalendarEventKind::PreviousMonth => {
                            c.key_action(CalendarKeyAction::Left, true, LTR).map(drop)
                        }
                        CalendarEventKind::NextYear => {
                            c.key_action(CalendarKeyAction::Down, true, LTR).map(drop)
                        }
                        _ => c.key_action(CalendarKeyAction::Up, true, LTR).map(drop),
                    };
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
        }
        sweep.finish();
    });
}
