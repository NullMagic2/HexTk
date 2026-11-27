//! Module: hex_toolkit.tests.verify_gtk.k08.reenter
//! Purpose: Prove re-entrant handlers of the button, range and simple-control classes behave as
//! GTK 3.24's (a handler that mutates the emitting widget or its handler list mid-emission), and
//! that writes after the owning toplevel was destroyed follow terminal destroy.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/reenter.out (V/probes/gtk-k08/reenter.c). Each scenario
//! runs on a mapped widget and compares "result|log" with the probe's row. Handlers capture weak
//! handles, so no scenario keeps its widget alive.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::calendar::{Calendar, CalendarDate, CalendarEventKind};
use hex_toolkit::level_bar::LevelBar;
use hex_toolkit::link_button::{LinkButton, LinkButtonClass};
use hex_toolkit::progress_bar::ProgressBar;
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::range::RangeAction;
use hex_toolkit::scale::Scale;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::spinner::Spinner;
use hex_toolkit::switch::Switch;
use hex_toolkit::widget::{Button, ToggleButton};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/reenter.out");
/// Owner-dropped rows under terminal destroy: destroying the toplevel destroys the held widget,
/// which then refuses the write and keeps its last state (GTK's disposed widgets take it).
const OWNER_ROWS: [(&str, &str); 8] = [
    ("button set_label", "Go 0|[]"),
    ("toggle set_active", "0|[]"),
    ("switch set_active", "0|[]"),
    ("progress set_fraction", "0.000|[]"),
    ("level set_value", "0.000|[]"),
    ("spinner start", "0|[]"),
    ("calendar select_day", "15|[]"),
    ("link set_visited", "0|[]"),
];

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

/// Places the widget mapped, runs the scenario and compares "result|log" with the probe.
fn scenario(name: &'static str, run: fn(&Scene, &Log) -> String) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let log = Log::default();
        let result = run(&scene, &log);
        let got = format!("{result}|{}", log.take());
        let mut sweep = Sweep::new(name);
        sweep.check(
            name,
            "reenter",
            got.as_str(),
            table.want(&format!("reenter|{name}")),
        );
        sweep.finish();
    });
}

#[test]
fn a_toggled_handler_that_turns_the_toggle_off_nests_like_gtk() {
    scenario("toggle back off", |scene, log| {
        let toggle = ToggleButton::new("Go");
        let _placed = scene.place(&OwnedWidget::new(toggle.clone()), Phase::Mapped);
        let (weak, sink) = (toggle.downgrade(), log.clone());
        toggle
            .connect_toggled(move |_| {
                let Some(toggle) = weak.upgrade() else { return };
                sink.push(&format!("toggled {}", b01(toggle.is_active())));
                if toggle.is_active() {
                    let _ = toggle.set_active(false);
                }
            })
            .unwrap();
        let _ = toggle.set_active(true);
        b01(toggle.is_active()).to_owned()
    });
}

#[test]
fn a_value_changed_handler_that_clamps_the_range_nests_like_gtk() {
    scenario("range clamp", |scene, log| {
        let scale = Scale::with_range(BoxOrientation::Horizontal, 0.0, 100.0, 1.0).unwrap();
        let _placed = scene.place(&OwnedWidget::new(scale.clone()), Phase::Mapped);
        let (weak, sink) = (scale.range().downgrade(), log.clone());
        scale.range().connect_value_changed(move |_| {
            let Some(range) = weak.upgrade() else { return };
            sink.push(&format!("value-changed {:.0}", range.get_value()));
            if range.get_value() > 50.0 {
                let _ = range.set_value(50.0);
            }
        });
        let _ = scale.range().set_value(80.0);
        format!("{:.0}", scale.value())
    });
}

#[test]
fn a_change_value_handler_that_sets_the_value_and_handles_wins_like_gtk() {
    scenario("range change-value handled", |scene, log| {
        let scale = Scale::with_range(BoxOrientation::Horizontal, 0.0, 100.0, 1.0).unwrap();
        let _placed = scene.place(&OwnedWidget::new(scale.clone()), Phase::Mapped);
        let range = scale.range();
        let (weak, sink) = (range.downgrade(), log.clone());
        range.connect_change_value(move |request| {
            sink.push(&format!("change-value {:.0}", request.value));
            if let Some(range) = weak.upgrade() {
                let _ = range.set_value(7.0);
            }
            true
        });
        let (weak, sink) = (range.downgrade(), log.clone());
        range.connect_value_changed(move |_| {
            if let Some(range) = weak.upgrade() {
                sink.push(&format!("value-changed {:.0}", range.get_value()));
            }
        });
        let _ = range.move_slider(RangeAction::PageForward);
        format!("{:.0}", range.get_value())
    });
}

fn switch_scenario(scene: &Scene, log: &Log, commit: bool) -> String {
    let switch = Switch::new();
    let _placed = scene.place(&OwnedWidget::new(switch.clone()), Phase::Mapped);
    let (weak, sink) = (switch.downgrade(), log.clone());
    switch.on_state_set(move |request| {
        sink.push(&format!("state-set {}", b01(request.state)));
        if let (true, Some(switch)) = (commit, weak.upgrade()) {
            let _ = switch.set_state(request.state);
        }
        true
    });
    let sink = log.clone();
    switch.widget().connect_notify(None, move |event| {
        if matches!(event.name, "state" | "active") {
            sink.push(&format!("n:{}", event.name));
        }
    });
    let _ = switch.set_active(true);
    format!("{} {}", b01(switch.is_active()), b01(switch.state()))
}

#[test]
fn a_state_set_handler_that_commits_the_state_itself_wins_like_gtk() {
    scenario("switch state-set handled", |scene, log| {
        switch_scenario(scene, log, true)
    });
}

#[test]
fn a_state_set_handler_that_refuses_leaves_the_state_like_gtk() {
    scenario("switch state-set refused", |scene, log| {
        switch_scenario(scene, log, false)
    });
}

#[test]
fn a_day_selected_handler_that_moves_the_selection_nests_like_gtk() {
    scenario("calendar day-selected moves", |scene, log| {
        let date = CalendarDate {
            year: 2024,
            month: 5,
            day: 15,
        };
        let calendar = Calendar::with_date(date, 0).unwrap();
        let _placed = scene.place(&OwnedWidget::new(calendar.clone()), Phase::Mapped);
        let (weak, sink, once) = (calendar.downgrade(), log.clone(), Cell::new(false));
        calendar.connect_event(move |event| {
            if event.kind != CalendarEventKind::DaySelected {
                return;
            }
            let Some(calendar) = weak.upgrade() else {
                return;
            };
            sink.push(&format!("day-selected {}", calendar.date().day));
            if !once.replace(true) {
                let _ = calendar.select_day(1);
            }
        });
        let _ = calendar.select_day(20);
        calendar.date().day.to_string()
    });
}

#[test]
fn a_clicked_handler_that_clicks_again_nests_the_whole_emission_like_gtk() {
    scenario("button clicked again", |scene, log| {
        let button = Button::new("Go");
        let _placed = scene.place(&OwnedWidget::new(button.clone()), Phase::Mapped);
        let (weak, sink, once) = (button.downgrade(), log.clone(), Cell::new(false));
        button
            .connect_clicked(move |_| {
                sink.push("clicked");
                if let (false, Some(button)) = (once.replace(true), weak.upgrade()) {
                    let _ = button.clicked();
                }
            })
            .unwrap();
        let sink = log.clone();
        button
            .connect_clicked(move |_| sink.push("second"))
            .unwrap();
        let _ = button.clicked();
        "-".to_owned()
    });
}

#[test]
fn a_clicked_handler_that_disconnects_a_pending_one_skips_it_like_gtk() {
    scenario("button disconnect pending", |scene, log| {
        let button = Button::new("Go");
        let _placed = scene.place(&OwnedWidget::new(button.clone()), Phase::Mapped);
        let pending: Rc<Cell<Option<HandlerId>>> = Rc::default();
        let (weak, sink, slot) = (button.downgrade(), log.clone(), pending.clone());
        button
            .connect_clicked(move |_| {
                sink.push("first");
                if let (Some(id), Some(button)) = (slot.get(), weak.upgrade()) {
                    button.disconnect_clicked(id);
                }
            })
            .unwrap();
        let sink = log.clone();
        pending.set(button.connect_clicked(move |_| sink.push("second")).ok());
        let _ = button.clicked();
        log.push("|");
        let _ = button.clicked();
        "-".to_owned()
    });
}

#[test]
fn a_toggled_handler_connected_mid_emission_runs_from_the_next_one_like_gtk() {
    scenario("toggle connect during emission", |scene, log| {
        let toggle = ToggleButton::new("Go");
        let _placed = scene.place(&OwnedWidget::new(toggle.clone()), Phase::Mapped);
        let (weak, sink, once) = (toggle.downgrade(), log.clone(), Cell::new(false));
        toggle
            .connect_toggled(move |_| {
                sink.push("adder");
                if let (false, Some(toggle)) = (once.replace(true), weak.upgrade()) {
                    let late = sink.clone();
                    let _ = toggle.connect_toggled(move |_| late.push("late"));
                }
            })
            .unwrap();
        let _ = toggle.toggled();
        log.push("|");
        let _ = toggle.toggled();
        "-".to_owned()
    });
}

#[test]
fn a_radio_toggled_handler_that_reselects_its_peer_nests_like_gtk() {
    scenario("radio reselect", |_, log| {
        let a = RadioButton::new_with_label(None, "A").unwrap();
        let b = RadioButton::new_with_label_from_widget(Some(&a), "B").unwrap();
        let (weak_a, weak_b, sink) = (a.downgrade(), b.downgrade(), log.clone());
        b.connect_toggled(move |_| {
            let Some(b) = weak_b.upgrade() else { return };
            sink.push(&format!("b toggled {}", b01(b.is_active())));
            if let (true, Some(a)) = (b.is_active(), weak_a.upgrade()) {
                let _ = a.set_active(true);
            }
        })
        .unwrap();
        let _ = b.set_active(true);
        format!("{}{}", b01(a.is_active()), b01(b.is_active()))
    });
}

#[test]
fn an_offset_changed_handler_that_adds_an_offset_nests_like_gtk() {
    scenario("level offset chain", |_, log| {
        let bar = LevelBar::new();
        let (weak, sink) = (bar.downgrade(), log.clone());
        bar.connect_offset_changed(move |change| {
            let name = change.name.as_deref().unwrap_or("(null)").to_owned();
            sink.push(&format!("offset-changed {name}"));
            if let (true, Some(bar)) = (name == "a", weak.upgrade()) {
                let _ = bar.add_offset_value(Some("b"), 0.6);
            }
        });
        let _ = bar.add_offset_value(Some("a"), 0.3);
        format!("{:.3}", bar.get_offset_value(Some("b")).unwrap_or(-1.0))
    });
}

struct NoLaunch;

impl LinkButtonClass for NoLaunch {
    fn activate_link(&self, _link: &LinkButton) -> bool {
        true
    }
}

#[test]
fn writes_after_the_owner_toplevel_is_destroyed_follow_terminal_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("owner dropped");
        type Row = Box<dyn Fn(&Scene, &Log) -> String>;
        let watch = |widget: &hex_toolkit::widget::WidgetState, log: &Log| {
            let sink = log.clone();
            widget.connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
        };
        let rows: Vec<(&str, Row)> = vec![
            (
                "button set_label",
                Box::new(move |scene, log| {
                    let b = Button::new("Go");
                    let _p = scene.place(&OwnedWidget::new(b.clone()), Phase::OwnerDropped);
                    watch(b.widget(), log);
                    let _ = b.set_label("Stop");
                    format!("{} 0", b.label())
                }),
            ),
            (
                "toggle set_active",
                Box::new(move |scene, log| {
                    let t = ToggleButton::new("Go");
                    let _p = scene.place(&OwnedWidget::new(t.clone()), Phase::OwnerDropped);
                    watch(t.widget(), log);
                    let _ = t.set_active(true);
                    b01(t.is_active()).to_owned()
                }),
            ),
            (
                "switch set_active",
                Box::new(move |scene, log| {
                    let s = Switch::new();
                    let _p = scene.place(&OwnedWidget::new(s.clone()), Phase::OwnerDropped);
                    watch(&s.widget(), log);
                    let _ = s.set_active(true);
                    b01(s.is_active()).to_owned()
                }),
            ),
            (
                "progress set_fraction",
                Box::new(move |scene, log| {
                    let p = ProgressBar::new();
                    let _p = scene.place(&OwnedWidget::new(p.clone()), Phase::OwnerDropped);
                    watch(&p.widget(), log);
                    let _ = p.set_fraction(0.5);
                    format!("{:.3}", p.fraction())
                }),
            ),
            (
                "level set_value",
                Box::new(move |scene, log| {
                    let l = LevelBar::new();
                    let _p = scene.place(&OwnedWidget::new(l.clone()), Phase::OwnerDropped);
                    watch(&l.widget(), log);
                    let _ = l.set_value(0.5);
                    format!("{:.3}", l.value())
                }),
            ),
            (
                "spinner start",
                Box::new(move |scene, log| {
                    let s = Spinner::new();
                    let _p = scene.place(&OwnedWidget::new(s.clone()), Phase::OwnerDropped);
                    watch(&s.widget(), log);
                    let _ = s.start();
                    b01(s.is_running()).to_owned()
                }),
            ),
            (
                "calendar select_day",
                Box::new(move |scene, log| {
                    let date = CalendarDate {
                        year: 2024,
                        month: 5,
                        day: 15,
                    };
                    let c = Calendar::with_date(date, 0).unwrap();
                    let _p = scene.place(&OwnedWidget::new(c.clone()), Phase::OwnerDropped);
                    watch(&c.widget(), log);
                    let _ = c.select_day(20);
                    c.date().day.to_string()
                }),
            ),
            (
                "link set_visited",
                Box::new(move |scene, log| {
                    let class = Rc::new(NoLaunch);
                    let l = LinkButton::with_class("https://example.invalid/a", Some("Go"), class)
                        .unwrap();
                    let owned = OwnedWidget::new(l.button().clone());
                    let _p = scene.place(&owned, Phase::OwnerDropped);
                    watch(l.widget(), log);
                    let _ = l.set_visited(true);
                    b01(l.get_visited()).to_owned()
                }),
            ),
        ];
        for (name, run) in rows {
            let log = Log::default();
            let got = format!("{}|{}", run(&scene, &log), log.take());
            let gtk = table.want(&format!("owner|{name}"));
            assert!(!gtk.is_empty(), "the probe has an owner row for {name}");
            let want = OWNER_ROWS
                .iter()
                .find(|(member, _)| *member == name)
                .map_or(gtk, |(_, row)| row);
            sweep.check(name, "owner-dropped", got.as_str(), want);
        }
        sweep.finish();
    });
}
