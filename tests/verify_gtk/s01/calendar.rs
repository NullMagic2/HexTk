//! Module: hex_toolkit.tests.verify_gtk.s01.calendar
//! Purpose: Sweep the GtkCalendar leftovers against GTK 3.24: day-selected-double-click steps,
//! every class handler at month, year and cell edges, the detail function through measure,
//! replace, clear and destroy, and gtk_calendar_new in every phase.
//! Created: 2026-11-30
//! Architecture: probes/cal3.out (V/probes/gtk3-s01/cal3.c, a ProbeCalendar subclass). The
//! probe presses cells with synthesized events on the main window; HexTk's press_cell is the
//! twin of that main-window press after GTK's focus grab, so the probe's is-focus/has-focus
//! notifies of press rows are left out. Rust CalendarClass objects log the same "vf:" entries.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log, SignalCase, check_signal};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::calendar::{
    Calendar, CalendarClass, CalendarDate, CalendarDisplayOptions, CalendarEventKind,
    CalendarKeyAction,
};
use hex_toolkit::local_time::local_date_now;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/cal3.out");
const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
const CURRENT_CELL: usize = 20;
const PREVIOUS_CELL: usize = 0;
const NEXT_CELL: usize = 41;
const DOUBLE_CLICK: &str = "day-selected-double-click";
const FOCUS_NOTIFIES: [&str; 2] = ["n:is-focus", "n:has-focus"];
/// Terminal destroy: a destroyed calendar refuses the writes GTK's disposed one still takes, so
/// no class handler runs and the date stays.
const DESTROYED_SELECT: &str = "[]|2024-5-15";
/// Terminal destroy: a destroyed calendar refuses a new detail function and drops it at once;
/// GTK stores it and frees it at finalize.
const DESTROYED_DETAIL: [(&str, &str); 2] = [
    ("set after destroy", "calls=0|[free:D]"),
    ("finalized", "calls=0|[]"),
];

fn event_name(kind: CalendarEventKind) -> &'static str {
    match kind {
        CalendarEventKind::MonthChanged => "month-changed",
        CalendarEventKind::DaySelected => "day-selected",
        CalendarEventKind::DaySelectedDoubleClick => DOUBLE_CLICK,
        CalendarEventKind::PreviousMonth => "prev-month",
        CalendarEventKind::NextMonth => "next-month",
        CalendarEventKind::PreviousYear => "prev-year",
        CalendarEventKind::NextYear => "next-year",
    }
}

fn date(c: &Calendar) -> String {
    let d = c.date();
    format!("{}-{}-{}", d.year, d.month, d.day)
}

fn calendar() -> Calendar {
    let date = CalendarDate {
        year: 2024,
        month: 5,
        day: 15,
    };
    Calendar::with_date(date, 0).expect("the calendar builds")
}

struct LoggingCalendar(Log);

impl LoggingCalendar {
    fn log(&self, kind: CalendarEventKind, c: &Calendar) {
        self.0.push(&format!("vf:{}@{}", event_name(kind), date(c)));
    }
}

impl CalendarClass for LoggingCalendar {
    fn day_selected(&self, c: &Calendar) {
        self.log(CalendarEventKind::DaySelected, c);
    }

    fn day_selected_double_click(&self, c: &Calendar) {
        self.log(CalendarEventKind::DaySelectedDoubleClick, c);
    }

    fn month_changed(&self, c: &Calendar) {
        self.log(CalendarEventKind::MonthChanged, c);
    }

    fn next_month(&self, c: &Calendar) {
        self.log(CalendarEventKind::NextMonth, c);
    }

    fn next_year(&self, c: &Calendar) {
        self.log(CalendarEventKind::NextYear, c);
    }

    fn prev_month(&self, c: &Calendar) {
        self.log(CalendarEventKind::PreviousMonth, c);
    }

    fn prev_year(&self, c: &Calendar) {
        self.log(CalendarEventKind::PreviousYear, c);
    }
}

fn watch(c: &Calendar, log: &Log) {
    let sink = log.clone();
    c.widget()
        .connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
    let sink = log.clone();
    c.connect_event(move |event| sink.push(&format!("s:{}", event_name(event.kind))));
}

fn key(c: &Calendar, action: CalendarKeyAction) {
    let _ = c.key_action(action, true, LTR);
}

fn select(c: &Calendar, month: u32, year: u32, day: u32) {
    let _ = c.select_month(month, year);
    let _ = c.select_day(day);
}

fn no_month_change(c: &Calendar) {
    let bits = c.display_options().bits() | CalendarDisplayOptions::NO_MONTH_CHANGE.bits();
    let _ = c.set_display_options(CalendarDisplayOptions::from_bits_retain(bits));
}

fn marked(c: &Calendar, log: &Log) {
    log.push(&format!("m3={}", u8::from(c.day_is_marked(3))));
}

type Case = fn(&Calendar, &Log);

fn cases() -> Vec<(&'static str, Case)> {
    vec![
        ("dbl current", |c, _| {
            let _ = c.press_cell(CURRENT_CELL, true);
        }),
        ("dbl prev cell", |c, _| {
            let _ = c.press_cell(PREVIOUS_CELL, true);
        }),
        ("dbl next cell", |c, _| {
            let _ = c.press_cell(NEXT_CELL, true);
        }),
        ("single prev cell", |c, _| {
            let _ = c.press_cell(PREVIOUS_CELL, false);
        }),
        ("single next cell", |c, _| {
            let _ = c.press_cell(NEXT_CELL, false);
        }),
        ("prev month january", |c, log| {
            select(c, 0, 2024, 31);
            log.take();
            key(c, CalendarKeyAction::Left);
        }),
        ("prev month march 31", |c, log| {
            select(c, 2, 2024, 31);
            log.take();
            key(c, CalendarKeyAction::Left);
        }),
        ("next month december", |c, log| {
            select(c, 11, 2023, 31);
            log.take();
            key(c, CalendarKeyAction::Right);
        }),
        ("next year feb 29", |c, log| {
            select(c, 1, 2024, 29);
            log.take();
            key(c, CalendarKeyAction::Down);
        }),
        ("prev year feb 29", |c, log| {
            select(c, 1, 2024, 29);
            log.take();
            key(c, CalendarKeyAction::Up);
        }),
        ("next year unselected", |c, log| {
            let _ = c.select_day(0);
            log.take();
            key(c, CalendarKeyAction::Down);
        }),
        ("prev month unselected", |c, log| {
            let _ = c.select_day(0);
            log.take();
            key(c, CalendarKeyAction::Left);
        }),
        ("no month change prev", |c, log| {
            no_month_change(c);
            log.take();
            key(c, CalendarKeyAction::Left);
        }),
        ("no month change next year", |c, log| {
            no_month_change(c);
            log.take();
            key(c, CalendarKeyAction::Down);
        }),
        ("no month change prev cell", |c, log| {
            no_month_change(c);
            log.take();
            let _ = c.press_cell(PREVIOUS_CELL, false);
        }),
        ("select_day 32", |c, _| {
            let _ = c.select_day(32);
        }),
        ("select_day 0", |c, _| {
            let _ = c.select_day(0);
        }),
        ("select_month 12", |c, _| {
            let _ = c.select_month(12, 2024);
        }),
        ("select_month same", |c, _| {
            let _ = c.select_month(5, 2024);
        }),
        ("clear_marks none", |c, _| {
            let _ = c.clear_marks();
        }),
        ("clear_marks twice", |c, log| {
            let _ = c.mark_day(3);
            log.take();
            let _ = c.clear_marks();
            let _ = c.clear_marks();
            marked(c, log);
        }),
        ("clear_marks after month", |c, log| {
            let _ = c.mark_day(3);
            let _ = c.select_month(6, 2024);
            log.take();
            marked(c, log);
            let _ = c.clear_marks();
            marked(c, log);
        }),
    ]
}

/// The GTK row without the focus notifies of its main-window press.
fn without_focus(row: &str) -> String {
    let (log, rest) = row.split_once("]|").unwrap_or((row, ""));
    let entries: Vec<&str> = log
        .trim_start_matches('[')
        .split(',')
        .filter(|entry| !entry.is_empty() && !FOCUS_NOTIFIES.contains(entry))
        .collect();
    format!("[{}]|{rest}", entries.join(","))
}

fn probe_calendar(log: &Log) -> Calendar {
    let c = calendar();
    c.set_class(Some(Rc::new(LoggingCalendar(log.clone()))));
    c
}

#[test]
fn calendar_class_handlers_run_first_at_month_year_and_cell_edges_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("calendar class handlers at their edges");
        for (name, run) in cases() {
            let log = Log::default();
            let c = probe_calendar(&log);
            let _placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
            watch(&c, &log);
            log.take();
            run(&c, &log);
            let got = format!("{}|{}", log.take(), date(&c));
            let want = without_focus(table.want(&format!("vf|{name}")));
            sweep.check(name, "mapped", got, want);
        }
        sweep.finish();
    });
}

#[test]
fn calendar_class_handlers_stop_with_the_calendar_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("calendar class handlers in hidden and destroyed calendars");
        for phase in [Phase::Hidden, Phase::Destroyed] {
            let log = Log::default();
            let c = probe_calendar(&log);
            let _placed = scene.place(&OwnedWidget::new(c.clone()), phase);
            watch(&c, &log);
            log.take();
            let _ = c.select_month(1, 2025);
            let _ = c.select_day(2);
            let got = format!("{}|{}", log.take(), date(&c));
            let mut want = table.want(&format!("vf|{} select", phase.label()));
            if phase == Phase::Destroyed {
                want = DESTROYED_SELECT;
            }
            sweep.check("select", phase.label(), got.as_str(), want);
            let _ = c.press_cell(CURRENT_CELL, true);
            let want = table.want(&format!("vf|{} dbl", phase.label()));
            let want_log = want.split('|').next().unwrap_or_default();
            sweep.check("double press", phase.label(), log.take().as_str(), want_log);
        }
        sweep.finish();
    });
}

#[test]
fn day_selected_double_click_dispatches_and_dies_with_the_calendar_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("day-selected-double-click signal");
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
                    if event.kind == CalendarEventKind::DaySelectedDoubleClick {
                        hook();
                    }
                }))
            }),
            disconnect: Rc::new(move |id| off.upgrade().is_some_and(|c| c.disconnect_event(id))),
            trigger: Box::new(move || {
                if let Some(c) = trigger.upgrade() {
                    let _ = c.press_cell(CURRENT_CELL, true);
                }
            }),
        };
        check_signal(&mut sweep, &table, DOUBLE_CLICK, &case);
        sweep.finish();
    });
}

/// Pushes "free:<tag>" when dropped: the Rust twin of the detail function's destroy notify.
struct FreeTag(Log, &'static str);

impl Drop for FreeTag {
    fn drop(&mut self) {
        self.0.push(&format!("free:{}", self.1));
    }
}

#[derive(Clone, Default)]
struct Calls(Rc<RefCell<Vec<String>>>);

impl Calls {
    /// The probe's summary: the count, the first two and the last two dates.
    fn take(&self) -> String {
        let seen = std::mem::take(&mut *self.0.borrow_mut());
        match seen.len() {
            0 => "calls=0".to_owned(),
            n => format!(
                "calls={n} {} {} .. {} {}",
                seen[0],
                seen.get(1).map_or("-", String::as_str),
                seen.get(n.wrapping_sub(2)).map_or("-", String::as_str),
                seen[n - 1]
            ),
        }
    }
}

fn install(c: &Calendar, calls: &Calls, log: &Log, tag: &'static str) {
    let (calls, guard) = (calls.clone(), FreeTag(log.clone(), tag));
    let _ = c.set_detail_func(Some(Box::new(move |_, d: CalendarDate| {
        let _keep = &guard;
        calls
            .0
            .borrow_mut()
            .push(format!("d:{}-{}-{}", d.year, d.month, d.day));
        (d.day == 15).then(|| "x".to_owned())
    })));
}

fn measure(c: &Calendar) {
    let _ = c.widget().get_preferred_width();
}

fn only_frees(log: &str) -> String {
    let entries: Vec<&str> = log
        .trim_matches(['[', ']'])
        .split(',')
        .filter(|entry| entry.starts_with("free:"))
        .collect();
    format!("[{}]", entries.join(","))
}

#[test]
fn calendar_detail_function_measures_replaces_and_dies_with_the_calendar_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("calendar detail function");
        let (calls, log) = (Calls::default(), Log::default());
        let mut row = |name: &str, got: String| {
            let mut want = table.want(&format!("detail|{name}")).to_owned();
            if let Some((_, named)) = DESTROYED_DETAIL.iter().find(|(key, _)| *key == name) {
                want = (*named).to_owned();
            }
            if name == "destroy" {
                let (counts, rest) = want.split_once('|').unwrap_or_default();
                want = format!("{counts}|{}", only_frees(rest));
            }
            sweep.check(name, "detail", got, want);
        };
        let tooltip = |c: &Calendar| format!("tooltip={}", u8::from(c.widget().get_has_tooltip()));
        let c = calendar();
        let placed = scene.place(&OwnedWidget::new(c.clone()), Phase::Mapped);
        let sink = log.clone();
        c.widget()
            .connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
        install(&c, &calls, &log, "A");
        row(
            "install",
            format!("{}|{}|{}", calls.take(), log.take(), tooltip(&c)),
        );
        for name in ["measure", "measure again"] {
            measure(&c);
            row(name, format!("{}|{}", calls.take(), log.take()));
        }
        let _ = c.set_detail_width_chars(2);
        let _ = c.set_detail_height_rows(1);
        log.take();
        measure(&c);
        row("measure sized", format!("{}|{}", calls.take(), log.take()));
        let _ = c.set_detail_width_chars(0);
        let _ = c.set_detail_height_rows(0);
        let shown = CalendarDisplayOptions::SHOW_HEADING.bits()
            | CalendarDisplayOptions::SHOW_DAY_NAMES.bits();
        let _ = c.set_display_options(CalendarDisplayOptions::from_bits_retain(shown));
        log.take();
        measure(&c);
        let name = "measure hidden details";
        row(name, format!("{}|{}", calls.take(), log.take()));
        let details = shown | CalendarDisplayOptions::SHOW_DETAILS.bits();
        let _ = c.set_display_options(CalendarDisplayOptions::from_bits_retain(details));
        for (name, month, year) in [("measure january", 0, 2024), ("measure december", 11, 2023)] {
            let _ = c.select_month(month, year);
            log.take();
            calls.take();
            measure(&c);
            row(name, format!("{}|{}", calls.take(), log.take()));
        }
        install(&c, &calls, &log, "B");
        row(
            "replace",
            format!("{}|{}|{}", calls.take(), log.take(), tooltip(&c)),
        );
        for name in ["clear", "clear again"] {
            let _ = c.set_detail_func(None);
            row(
                name,
                format!("{}|{}|{}", calls.take(), log.take(), tooltip(&c)),
            );
        }
        measure(&c);
        row(
            "measure cleared",
            format!("{}|{}", calls.take(), log.take()),
        );
        install(&c, &calls, &log, "C");
        log.take();
        calls.take();
        c.widget().destroy();
        row(
            "destroy",
            format!("{}|{}", calls.take(), only_frees(&log.take())),
        );
        install(&c, &calls, &log, "D");
        row(
            "set after destroy",
            format!("{}|{}", calls.take(), log.take()),
        );
        drop(placed);
        drop(c);
        row("finalized", format!("{}|{}", calls.take(), log.take()));
        let c = calendar();
        install(&c, &calls, &log, "E");
        measure(&c);
        row(
            "unrealized measure",
            format!("{}|{}", calls.take(), log.take()),
        );
        drop(c);
        row(
            "unrealized dropped",
            format!("{}|{}", calls.take(), log.take()),
        );
        sweep.finish();
    });
}

fn constructed(c: &Calendar) -> String {
    let today = local_date_now();
    let d = c.date();
    let is_today =
        i64::from(d.year) == today.year && d.month + 1 == today.month && d.day == today.day;
    format!(
        "today={} {:#x} {} {} {}",
        u8::from(is_today),
        c.display_options().bits(),
        c.detail_width_chars(),
        c.detail_height_rows(),
        u8::from(c.day_is_marked(15))
    )
}

#[test]
fn calendar_new_selects_today_and_keeps_its_defaults_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("gtk_calendar_new");
        for phase in Phase::ALL {
            let c = Calendar::new().expect("today's calendar builds");
            let _placed = scene.place(&OwnedWidget::new(c.clone()), phase);
            let want = table.want(&format!("new|{}", phase.label()));
            sweep.check("new", phase.label(), constructed(&c).as_str(), want);
        }
        let (a, b) = (Calendar::new().unwrap(), Calendar::new().unwrap());
        select(&a, 1, 2001, 3);
        let _ = a.mark_day(9);
        let fresh = constructed(&b);
        let got = format!(
            "{}marked9={}",
            fresh.split(' ').next().unwrap_or_default().to_owned() + " ",
            u8::from(b.day_is_marked(9))
        );
        sweep.check(
            "new",
            "independent",
            got.as_str(),
            table.want("new|independent"),
        );
        sweep.finish();
    });
}
