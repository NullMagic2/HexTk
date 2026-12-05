//! Module: hex_toolkit.tests.verify_gtk.r03.misc_more
//! Purpose: Cover the small classes of the gtk-k03 cluster at their edges against GTK 3.24:
//! GtkSpinButton class handlers for limit, wrap, garbage and zero-increment emissions and its
//! getters without an adjustment, GtkAccelLabel and GtkSearchBar repeated writes, and the
//! GtkEditable clipboard calls without a selection, read-only and after destroy.
//! Created: 2026-11-27
//! Architecture: Rows come from V/probes/gtk2-r03/misc_more.c (probes/misc_more.out). The
//! spin button rows use gtk-k03's logging SpinButtonClass shape (input and output unhandled);
//! clipboard rows preset CLIPBOARD to "seed" on the runner's display.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{AcceleratorLabel, AcceleratorPolicy};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::entry::Entry;
use hex_toolkit::range::RangeAction;
use hex_toolkit::search_bar::SearchBar;
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::spin_button::{
    SpinButton, SpinButtonChangeValue, SpinButtonClass, SpinButtonError, SpinButtonInput,
    SpinButtonInputQuery, SpinButtonOutput, SpinButtonOutputQuery, SpinButtonSnapshot,
    SpinButtonUpdatePolicy, SpinType,
};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/misc_more.out");
const UPPER: f64 = 100.0;
const SETTLE: Duration = Duration::from_millis(20);
const CLIPBOARD_SETTLE: Duration = Duration::from_millis(300);
const ACCEL_PROPERTIES: [&str; 2] = ["accel-widget", "accel-closure"];

type Log = Rc<RefCell<Vec<String>>>;

fn scroll_type(action: RangeAction) -> i32 {
    match action {
        RangeAction::None => 0,
        RangeAction::Jump => 1,
        RangeAction::StepBackward => 2,
        RangeAction::StepForward => 3,
        RangeAction::PageBackward => 4,
        RangeAction::PageForward => 5,
        RangeAction::StepUp => 6,
        RangeAction::StepDown => 7,
        RangeAction::PageUp => 8,
        RangeAction::PageDown => 9,
        RangeAction::StepLeft => 10,
        RangeAction::StepRight => 11,
        RangeAction::PageLeft => 12,
        RangeAction::PageRight => 13,
        RangeAction::Start => 14,
        RangeAction::End => 15,
    }
}

struct SpinLog(Log);

impl SpinButtonClass for SpinLog {
    fn input(&self, _spin: &SpinButton, _query: &SpinButtonInputQuery) -> Option<SpinButtonInput> {
        self.0.borrow_mut().push("input".to_owned());
        None
    }

    fn output(&self, _spin: &SpinButton, _query: &SpinButtonOutputQuery) -> SpinButtonOutput {
        self.0.borrow_mut().push("output".to_owned());
        SpinButtonOutput::Unhandled
    }

    fn value_changed(&self, _spin: &SpinButton, _source: &SpinButtonSnapshot) {
        self.0.borrow_mut().push("value_changed".to_owned());
    }

    fn wrapped(&self, _spin: &SpinButton, _source: &SpinButtonSnapshot) {
        self.0.borrow_mut().push("wrapped".to_owned());
    }

    fn change_value(
        &self,
        spin: &SpinButton,
        event: &SpinButtonChangeValue,
    ) -> Result<(), SpinButtonError> {
        let kind = scroll_type(event.action);
        self.0.borrow_mut().push(format!("change_value {kind}"));
        spin.change_value_default(event.action)
    }
}

const SPIN_ROWS: [&str; 9] = [
    "step up at upper no wrap",
    "step up at upper",
    "end",
    "start at upper",
    "garbage update",
    "same value",
    "wraps backward",
    "zero increment",
    "user defined",
];

#[test]
fn spin_button_class_handlers_take_limit_wrap_garbage_and_zero_step_emissions_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "spin"), 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("spin button class handler edges");
        for name in SPIN_ROWS {
            let log: Log = Rc::default();
            let adjustment = Adjustment::new(0.0, 0.0, UPPER, 1.0, 10.0, 0.0).unwrap();
            let spin = SpinButton::new(Some(adjustment), 1.0, 0).unwrap();
            let _ = spin.set_class(Some(Rc::new(SpinLog(log.clone()))));
            let _ = spin.set_wrap(!name.contains("no wrap"));
            let _placed = scene.place(&OwnedWidget::new(spin.clone()), Phase::Mapped);
            scene.settle_for(SETTLE);
            if name.contains("at upper") {
                let _ = spin.set_value(UPPER);
            }
            if name.contains("garbage") {
                let _ = spin.entry().set_text("abc");
            }
            log.borrow_mut().clear();
            let _ = match name {
                n if n.contains("step up") => spin.change_value(RangeAction::StepUp),
                "end" => spin.change_value(RangeAction::End),
                n if n.contains("start") => spin.change_value(RangeAction::Start),
                "garbage update" => spin.update(),
                "same value" => spin.set_value(0.0).and_then(|()| spin.set_value(0.0)),
                "wraps backward" => spin.spin(SpinType::StepBackward, 1.0),
                "zero increment" => spin.spin(SpinType::StepForward, 0.0),
                "user defined" => spin.spin(SpinType::UserDefined, 7.5),
                other => panic!("no row {other}"),
            };
            let text = spin
                .entry()
                .get_text()
                .unwrap_or_else(|_| "error".to_owned());
            let got = format!("[{}]|{:.3} {text}", log.borrow().join(","), spin.value());
            sweep.check(
                name,
                "mapped",
                got.as_str(),
                table.want(&format!("spin|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn spin_button_getters_answer_like_gtk_without_an_adjustment_and_after_repeated_writes() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "spin"), 2);
        let mut sweep = Sweep::new("spin button getter edges");
        let spin = SpinButton::new(None, 0.0, 0).unwrap();
        let policy = |s: &SpinButton| match s.update_policy() {
            SpinButtonUpdatePolicy::Always => 0,
            SpinButtonUpdatePolicy::IfValid => 1,
        };
        let got = format!(
            "{} {} {} {} {} {:.3}|-",
            u8::from(spin.numeric()),
            u8::from(spin.snap_to_ticks()),
            policy(&spin),
            u8::from(spin.wrap()),
            spin.digits(),
            spin.value()
        );
        let want = table.want("spin|reads unconfigured");
        sweep.check("reads", "unconfigured", got.as_str(), want);
        let notes = Notes::watch(&spin.widget());
        for _ in 0..2 {
            let _ = spin.set_numeric(true);
        }
        for _ in 0..2 {
            let _ = spin.set_snap_to_ticks(true);
        }
        for _ in 0..2 {
            let _ = spin.set_update_policy(SpinButtonUpdatePolicy::IfValid);
        }
        for _ in 0..2 {
            let _ = spin.set_wrap(true);
        }
        let got = format!(
            "{} {} {} {}|{}",
            u8::from(spin.numeric()),
            u8::from(spin.snap_to_ticks()),
            policy(&spin),
            u8::from(spin.wrap()),
            notes.take()
        );
        let want = table.want("spin|reads after writes");
        sweep.check("reads", "after writes", got.as_str(), want);
        sweep.finish();
    });
}

#[test]
fn accel_label_and_search_bar_take_empty_null_and_repeated_writes_like_gtk() {
    on_scenario_stack(|| {
        let accel_table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "accel"), 2);
        let bar_table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "bar"), 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("accel label and search bar edges");
        let accel = AcceleratorLabel::new("", AcceleratorPolicy::default()).unwrap();
        let _placed = scene.place(&OwnedWidget::new(accel.clone()), Phase::Mapped);
        scene.settle_for(SETTLE);
        let present = |w: Option<_>| if w.is_some() { "widget" } else { "null" };
        let got = format!(
            "[{}] {} {}|-",
            accel.label().label(),
            present(accel.get_accel_widget()),
            accel.get_accel_width()
        );
        sweep.check(
            "new",
            "accel",
            got.as_str(),
            accel_table.want("accel|new empty"),
        );
        let names: Log = Rc::default();
        let sink = names.clone();
        accel.connect_changed(move |name| {
            if ACCEL_PROPERTIES.contains(name) {
                sink.borrow_mut().push((*name).to_owned());
            }
        });
        let take = |names: &Log| {
            format!(
                "[{}]",
                names.borrow_mut().drain(..).collect::<Vec<_>>().join(",")
            )
        };
        let _ = accel.set_accel_widget(None);
        let _ = accel.set_accel_widget(None);
        let got = format!("{}|{}", present(accel.get_accel_widget()), take(&names));
        let want = accel_table.want("accel|widget null twice");
        sweep.check("widget null twice", "accel", got.as_str(), want);
        let plain = Button::new("p");
        let _ = accel.set_accel_widget(Some(&plain.widget()));
        let _ = accel.set_accel_widget(Some(&plain.widget()));
        let same = accel
            .get_accel_widget()
            .is_some_and(|widget| same_widget(&widget, &plain.widget()));
        let got = format!(
            "{} {}|{}",
            if same { "same" } else { "other" },
            accel.get_accel_width(),
            take(&names)
        );
        let want = accel_table.want("accel|widget without accelerators");
        sweep.check("widget without accelerators", "accel", got.as_str(), want);
        let _ = accel.set_accel_widget(None);
        let bar = SearchBar::new().unwrap();
        let _placed = scene.place(&OwnedWidget::new(bar.clone()), Phase::Mapped);
        scene.settle_for(SETTLE);
        let got = format!(
            "{} {}|-",
            u8::from(bar.search_mode()),
            u8::from(bar.show_close_button())
        );
        sweep.check("new", "bar", got.as_str(), bar_table.want("bar|new"));
        let notes = Notes::watch(&bar.widget());
        let _ = bar.set_search_mode(false);
        let _ = bar.set_search_mode(true);
        let _ = bar.set_search_mode(true);
        let got = format!("{}|{}", u8::from(bar.search_mode()), notes.take());
        sweep.check(
            "mode twice",
            "bar",
            got.as_str(),
            bar_table.want("bar|mode twice"),
        );
        let _ = bar.set_show_close_button(false);
        let _ = bar.set_show_close_button(true);
        let _ = bar.set_show_close_button(true);
        let got = format!("{}|{}", u8::from(bar.show_close_button()), notes.take());
        sweep.check(
            "close twice",
            "bar",
            got.as_str(),
            bar_table.want("bar|close twice"),
        );
        sweep.finish();
    });
}

#[test]
fn editable_clipboard_calls_copy_and_paste_like_gtk_mapped_and_end_with_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "editable"), 3);
        let scene = Scene::open();
        let mut sweep = Sweep::new("editable clipboard edges");
        let rows = [
            "copy no selection",
            "copy selected",
            "paste read-only",
            "paste",
        ];
        for phase in [Phase::Mapped, Phase::Destroyed] {
            for name in rows {
                let entry = Entry::new_lazy().unwrap();
                entry.set_text("abcd").unwrap();
                if name.contains("read-only") {
                    entry.editable().set_editable(false);
                }
                let placed = scene.place(&OwnedWidget::new(entry.clone()), phase);
                let anchor = placed
                    .window()
                    .map(|w| w.widget())
                    .unwrap_or_else(|| entry.widget());
                let clipboard = anchor
                    .get_clipboard(SelectionTarget::new("CLIPBOARD").unwrap())
                    .unwrap();
                let seed = clipboard.set_text("seed");
                let _ = scene.runtime().context().spawn_local(async move {
                    let _ = seed.await;
                });
                scene.settle_for(CLIPBOARD_SETTLE);
                if phase == Phase::Mapped {
                    entry.editable().set_position(Some(2));
                    if name.contains("selected") {
                        entry.editable().select_region(0, Some(2));
                    }
                }
                if name.starts_with("copy") {
                    let _ = entry.copy_clipboard();
                } else {
                    let _ = entry.paste_clipboard();
                }
                scene.settle_for(CLIPBOARD_SETTLE);
                let clip = clipboard
                    .wait_for_text()
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "null".to_owned());
                let text = entry.get_text().unwrap_or_default();
                let got = format!("{text} {clip}");
                let want = table.want(&format!("editable|{}|{name}", phase.label()));
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
