//! Module: hex_toolkit.tests.verify_gtk.s01.controls
//! Purpose: Sweep simple-control leftovers against GTK 3.24: Button class handlers for clicks,
//! presses, releases and crossings of insensitive, hidden or repeated buttons; CheckButton's
//! draw_indicator over a redraw; separator constructors; LevelBar offset-changed by phase;
//! ListBox insert positions and get_row_at_index; distribute_natural_allocation applied again.
//! Created: 2026-11-30
//! Architecture: probes/controls3.out (V/probes/gtk3-s01/controls3.c, ProbeButton and ProbeCheck
//! subclasses that log and chain up). Rust class objects log the same entries; HexTk's LevelBar
//! has no class hook, so its offset-changed emission stands for the offset_changed closure.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::{CheckButton, CheckButtonClass, CheckIndicatorDrawError};
use hex_toolkit::layout::{RequestedSize, distribute_natural_allocation};
use hex_toolkit::level_bar::LevelBar;
use hex_toolkit::list_box::{ListBox, ListBoxRow};
use hex_toolkit::separator::{HSeparator, Separator, VSeparator};
use hex_toolkit::widget::{Button, ButtonClass, Label, WidgetState, WidgetStateFlags};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/controls3.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(50);
const OFFSET_NAME: &str = "s01";
/// Terminal destroy: a destroyed level bar refuses a new offset, so offset-changed does not run;
/// GTK's disposed bar still stores it and runs the class closure.
const DESTROYED_LEVEL: &str = "[]|0 -1.000";

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

struct ProbeButton(Log);

impl ButtonClass for ProbeButton {
    fn clicked(&self, _button: &Button) {
        self.0.push("vf:clicked".to_owned());
    }

    fn pressed(&self, button: &Button) {
        self.0.push("vf:pressed".to_owned());
        button.pressed_default();
    }

    fn released(&self, button: &Button) {
        self.0.push("vf:released".to_owned());
        let _ = button.released_default();
    }

    fn enter(&self, button: &Button) {
        self.0.push("vf:enter".to_owned());
        let _ = button.widget().queue_draw();
    }

    fn leave(&self, button: &Button) {
        self.0.push("vf:leave".to_owned());
        let _ = button.widget().queue_draw();
    }
}

fn flags(widget: &WidgetState) -> u32 {
    let mask = WidgetStateFlags::ACTIVE.bits()
        | WidgetStateFlags::PRELIGHT.bits()
        | WidgetStateFlags::INSENSITIVE.bits();
    widget.get_state_flags().bits() & mask
}

type ButtonCase = fn(&Button, &Log);

fn button_cases() -> Vec<(&'static str, ButtonCase)> {
    vec![
        ("clicked insensitive", |b, log| {
            b.widget().set_sensitive(false).unwrap();
            log.take();
            let _ = b.clicked();
        }),
        ("clicked hidden", |b, log| {
            b.widget().hide().unwrap();
            log.take();
            let _ = b.clicked();
        }),
        ("pressed twice", |b, _| {
            let _ = b.pressed();
            let _ = b.pressed();
        }),
        ("released unpressed", |b, _| {
            let _ = b.released();
        }),
        ("press release outside", |b, _| {
            let _ = b.pressed();
            let _ = b.released();
        }),
        ("press release inside", |b, _| {
            let _ = b.enter();
            let _ = b.pressed();
            let _ = b.released();
        }),
        ("enter twice", |b, _| {
            let _ = b.enter();
            let _ = b.enter();
        }),
        ("leave unentered", |b, _| {
            let _ = b.leave();
        }),
        ("pressed insensitive", |b, log| {
            b.widget().set_sensitive(false).unwrap();
            log.take();
            let _ = b.pressed();
        }),
        ("enter insensitive", |b, log| {
            b.widget().set_sensitive(false).unwrap();
            log.take();
            let _ = b.enter();
        }),
    ]
}

#[test]
fn button_class_handlers_take_repeated_and_insensitive_actions_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("button class handlers at their limits");
        for (name, run) in button_cases() {
            let log = Log::default();
            let button = Button::new("B");
            button
                .set_class(Some(Rc::new(ProbeButton(log.clone()))))
                .unwrap();
            let _placed = scene.place(&OwnedWidget::new(button.clone()), Phase::Mapped);
            log.take();
            run(&button, &log);
            let got = format!("{}|{}", log.take(), flags(&button.widget()));
            sweep.check(
                name,
                "mapped",
                got.as_str(),
                table.want(&format!("button|{name}")),
            );
        }
        sweep.finish();
    });
}

struct ProbeCheck(Rc<Cell<u32>>);

impl CheckButtonClass for ProbeCheck {
    fn draw_indicator(
        &self,
        _button: &CheckButton,
        _context: &hex_toolkit::gdk_cairo::GdkRasterContext,
    ) -> Result<(), CheckIndicatorDrawError> {
        self.0.set(self.0.get() + 1);
        Ok(())
    }
}

#[test]
fn check_button_redraws_never_reach_draw_indicator_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("check button draw_indicator over a redraw");
        for mode in [true, false] {
            let calls = Rc::new(Cell::new(0));
            let check = CheckButton::new("C");
            check.set_class(Some(Rc::new(ProbeCheck(calls.clone()))));
            check.set_draw_indicator(mode).unwrap();
            let _placed = scene.place(&OwnedWidget::new(check.clone()), Phase::Mapped);
            scene.settle_for(SETTLE);
            calls.set(0);
            check.widget().queue_draw().unwrap();
            scene.settle_for(SETTLE);
            let key = format!("check|redraw draw-indicator {}", u8::from(mode));
            sweep.check(
                &key,
                "mapped",
                calls.get().to_string().as_str(),
                table.want(&key),
            );
        }
        sweep.finish();
    });
}

fn separator_state(separator: &Separator) -> String {
    let orientation = match separator.orientation() {
        BoxOrientation::Horizontal => 0,
        BoxOrientation::Vertical => 1,
    };
    let widget = separator.widget();
    format!(
        "o={orientation} visible={} hexpand={}",
        u8::from(widget.is_visible()),
        u8::from(widget.horizontal_expand())
    )
}

#[test]
fn separator_constructors_build_independent_separators_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("separator constructors");
        let (h, v) = (HSeparator::new(), VSeparator::new());
        sweep.check(
            "HSeparator",
            "new",
            separator_state(&h),
            table.want("ctor|HSeparator").to_owned(),
        );
        sweep.check(
            "VSeparator",
            "new",
            separator_state(&v),
            table.want("ctor|VSeparator").to_owned(),
        );
        let h2 = HSeparator::new();
        h.set_orientation(BoxOrientation::Vertical).unwrap();
        let want = table.want("ctor|HSeparator independent").to_owned();
        sweep.check("HSeparator", "independent", separator_state(&h2), want);
        let v2 = VSeparator::new();
        v.set_orientation(BoxOrientation::Horizontal).unwrap();
        let want = table.want("ctor|VSeparator independent").to_owned();
        sweep.check("VSeparator", "independent", separator_state(&v2), want);
        sweep.finish();
    });
}

#[test]
fn level_bar_offset_changed_runs_for_a_new_offset_in_every_live_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("level bar offset-changed by phase");
        for phase in Phase::ALL {
            let bar = LevelBar::new();
            let _placed = scene.place(&OwnedWidget::new(bar.clone()), phase);
            let log = Log::default();
            let sink = log.clone();
            bar.connect_offset_changed(move |change| {
                sink.push(format!(
                    "offset-changed:{}",
                    change.name.as_deref().unwrap_or("")
                ))
            });
            let _ = bar.add_offset_value(Some(OFFSET_NAME), 0.5);
            let value = bar.get_offset_value(Some(OFFSET_NAME));
            let got = format!(
                "{}|{} {:.3}",
                log.take(),
                u8::from(value.is_some()),
                value.unwrap_or(-1.0)
            );
            let mut want = table.want(&format!("level|{}", phase.label()));
            if phase == Phase::Destroyed {
                want = DESTROYED_LEVEL;
            }
            sweep.check("offset-changed", phase.label(), got.as_str(), want);
        }
        sweep.finish();
    });
}

fn named(name: &str) -> OwnedWidget {
    let label = Label::new(name);
    label.widget().set_name(Some(name)).unwrap();
    OwnedWidget::new(label)
}

fn row_name(row: &ListBoxRow) -> String {
    row.child().map_or_else(String::new, |child| {
        child.widget_state().get_name().to_string()
    })
}

fn names(list: &ListBox) -> String {
    let mut text = String::new();
    let mut index = 0;
    while let Some(row) = list.row_at_index(index) {
        text.push_str(&row_name(&row));
        text.push(',');
        index += 1;
    }
    text
}

#[test]
fn list_box_insert_positions_and_row_lookup_follow_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("list box insert and get_row_at_index");
        let list = ListBox::new();
        for (name, position) in [("a", 0), ("b", -1), ("c", 1), ("d", 99), ("e", 0)] {
            list.insert(named(name), position).unwrap();
        }
        sweep.check(
            "inserts",
            "names",
            names(&list),
            table.want("list|after inserts").to_owned(),
        );
        let row = list.row_at_index(2).unwrap();
        let got = format!("{} {}", row_name(&row), row.index());
        sweep.check("row 2", "lookup", got.as_str(), table.want("list|row 2"));
        for (key, index) in [("list|row -1", -1), ("list|row 5", 5)] {
            let got = if list.row_at_index(index).is_some() {
                "row"
            } else {
                "null"
            };
            sweep.check(key, "lookup", got, table.want(key));
        }
        let explicit = ListBoxRow::new();
        explicit.set_child(Some(named("f"))).unwrap();
        list.insert(OwnedWidget::new(explicit.clone()), 2).unwrap();
        let got = format!("{} {}", names(&list), explicit.index());
        sweep.check(
            "row inserted as row",
            "names",
            got.as_str(),
            table.want("list|row inserted as row"),
        );
        sweep.finish();
    });
}

#[test]
fn distribute_natural_allocation_continues_from_the_sizes_it_updated_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("distribute_natural_allocation applied again");
        let mut sizes = [
            RequestedSize::new(10, 30).unwrap(),
            RequestedSize::new(20, 25).unwrap(),
            RequestedSize::new(5, 50).unwrap(),
        ];
        for step in ["first", "again", "natural reached"] {
            let remaining = distribute_natural_allocation(40, &mut sizes).unwrap();
            let minimums: Vec<String> = sizes.iter().map(|s| s.minimum().to_string()).collect();
            let got = format!("{remaining}|{}", minimums.join(" "));
            sweep.check(
                step,
                "dist",
                got.as_str(),
                table.want(&format!("dist|{step}")),
            );
        }
        let remaining = distribute_natural_allocation(7, &mut []).unwrap();
        sweep.check(
            "empty",
            "dist",
            format!("{remaining}|-").as_str(),
            table.want("dist|empty"),
        );
        sweep.finish();
    });
}
