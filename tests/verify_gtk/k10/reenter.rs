//! Module: hex_toolkit.tests.verify_gtk.k10.reenter
//! Purpose: Re-entrancy scenarios of the gtk-k10 classes: handlers that mutate the emitting
//! object during its own emission, compared with GTK 3.24's emission logs and final state.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/reenter.out (V/probes/gtk-k10/reenter.c), one row per
//! scenario: the final value and the log of handler calls in order. Handlers hold weak or
//! cloned handles only, so no scenario keeps its object alive past the test.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k10_support::{KEY_FIELDS, menus};
use crate::sweep::{Phase, ProbeTable, Scene};
use hex_toolkit::accelerator::{
    AcceleratorClosure, AcceleratorFlags, AcceleratorGroup, AcceleratorKey, AcceleratorMap,
    AcceleratorPolicy, AcceleratorTarget,
};
use hex_toolkit::action::{Action, ActionEnvironment, ActionGroup};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::menu::{CheckMenuItem, Menu, MenuItem, RadioMenuItem};
use hex_toolkit::popover::Popover;
use hex_toolkit::statusbar::Statusbar;
use hex_toolkit::tool_item::{ToolEnvironment, ToolItem, Toolbar, ToolbarStyle};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/reenter.out");

fn want(key: &str) -> String {
    ProbeTable::parse(TABLE, KEY_FIELDS).want(key).to_owned()
}

fn b01(value: bool) -> u32 {
    u32::from(value)
}

#[test]
fn check_menu_item_toggled_handler_turning_it_off_again_ends_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let c = CheckMenuItem::new_with_label("c").unwrap();
        let (sink, weak) = (log.clone(), c.item().downgrade());
        c.connect_toggled(move |check| {
            sink.push(&format!("toggled {}", b01(check.get_active())));
            if check.get_active() && weak.upgrade().is_some() {
                let _ = check.set_active(false);
            }
        });
        let (sink, probe) = (log.clone(), c.clone());
        c.item().widget().connect_notify(Some("active"), move |_| {
            sink.push(&format!("n:active {}", b01(probe.get_active())));
        });
        let _ = c.set_active(true);
        let got = format!("{}|{}", b01(c.get_active()), log.take());
        assert_eq!(got, want("check|set_active reset"));
    });
}

#[test]
fn radio_menu_item_toggled_handler_activating_a_peer_ends_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let r1 = RadioMenuItem::new_with_label(None, "r1").unwrap();
        let r2 = RadioMenuItem::new_with_label_from_widget(Some(&r1), "r2").unwrap();
        let r3 = RadioMenuItem::new_with_label_from_widget(Some(&r1), "r3").unwrap();
        for (radio, name) in [(&r1, "r1"), (&r3, "r3")] {
            let sink = log.clone();
            radio.check().connect_toggled(move |c| {
                sink.push(&format!("{name} toggled {}", b01(c.get_active())))
            });
        }
        let (sink, target) = (log.clone(), r3.clone());
        r2.check().connect_toggled(move |c| {
            sink.push(&format!("r2 toggled {}", b01(c.get_active())));
            if c.get_active() {
                let _ = target.check().set_active(true);
            }
        });
        let _ = r2.check().set_active(true);
        let active = |r: &RadioMenuItem| b01(r.check().get_active());
        let got = format!(
            "{} {} {}|{}",
            active(&r1),
            active(&r2),
            active(&r3),
            log.take()
        );
        assert_eq!(got, want("radio|r2 hands to r3"));
    });
}

#[test]
fn menu_shell_insert_handler_inserting_again_nests_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let menu = Menu::new(&menus(&scene)).unwrap();
        let (log, nested) = (Log::default(), Rc::new(Cell::new(false)));
        let sink = log.clone();
        menu.shell().connect_insert(move |event| {
            let label = event.item.get_label().ok().flatten().unwrap_or_default();
            sink.push(&format!("insert {label} {}", event.position));
            if !nested.replace(true) {
                let x = MenuItem::new_with_label("x").unwrap();
                let _ = event.shell.append(&x);
            }
        });
        menu.shell()
            .append(&MenuItem::new_with_label("a").unwrap())
            .unwrap();
        let items = menu.shell().items();
        let label = |index: usize| {
            items
                .get(index)
                .and_then(|item| item.get_label().ok().flatten())
                .unwrap_or_else(|| "-".into())
        };
        let got = format!("{} {},{}|{}", items.len(), label(0), label(1), log.take());
        assert_eq!(got, want("shell|insert nests"));
        menu.widget().destroy();
    });
}

#[test]
fn toolbar_style_handler_inserting_an_item_runs_after_the_class_handler_like_gtk() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let bar = Toolbar::new(&environment);
        let log = Log::default();
        let (sink, env) = (log.clone(), environment.clone());
        bar.connect_style_changed(move |change| {
            let t = &change.toolbar;
            sink.push(&format!(
                "style-changed {} n={}",
                change.value as i32,
                t.get_n_items()
            ));
            if t.get_n_items() == 0 {
                let _ = t.insert(&ToolItem::new(&env).unwrap(), -1);
            }
        });
        let sink = log.clone();
        bar.widget()
            .connect_notify(Some("toolbar-style"), move |_| sink.push("n:toolbar-style"));
        let _ = bar.set_style(ToolbarStyle::Text);
        let got = format!(
            "{} n={}|{}",
            bar.get_style() as i32,
            bar.get_n_items(),
            log.take()
        );
        assert_eq!(got, want("toolbar|style inserts"));
    });
}

#[test]
fn toolbar_orientation_handler_setting_the_style_notifies_like_gtk() {
    on_scenario_stack(|| {
        let bar = Toolbar::new(&ToolEnvironment::default());
        let log = Log::default();
        let sink = log.clone();
        bar.connect_orientation_changed(move |change| {
            let code = match change.value {
                BoxOrientation::Horizontal => 0,
                BoxOrientation::Vertical => 1,
            };
            sink.push(&format!("orientation-changed {code}"));
            let _ = change.toolbar.set_style(ToolbarStyle::Icons);
        });
        for name in ["toolbar-style", "orientation"] {
            let sink = log.clone();
            bar.widget()
                .connect_notify(Some(name), move |_| sink.push(&format!("n:{name}")));
        }
        let _ = bar.set_orientation(BoxOrientation::Vertical);
        let orientation = match bar.orientation() {
            BoxOrientation::Horizontal => 0,
            BoxOrientation::Vertical => 1,
        };
        let got = format!("{orientation} {}|{}", bar.get_style() as i32, log.take());
        assert_eq!(got, want("toolbar|orientation sets style"));
    });
}

#[test]
fn popover_closed_handler_popping_it_up_again_ends_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let anchor = Button::new("anchor");
        let _placed = scene.place(&OwnedWidget::new(anchor.clone()), Phase::Mapped);
        let popover = Popover::new(Some(&anchor.widget())).unwrap();
        let label = Label::new("content");
        label.widget().show().unwrap();
        popover
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        popover.set_transitions_enabled(false).unwrap();
        popover.popup().unwrap();
        scene.settle_for(Duration::from_millis(100));
        let log = Log::default();
        let sink = log.clone();
        let id = popover.connect_closed(move |p| {
            sink.push(&format!("closed vis={}", b01(p.widget().is_visible())));
            let _ = p.popup();
            sink.push(&format!("reopened vis={}", b01(p.widget().is_visible())));
        });
        let _ = popover.popdown();
        let got = format!("vis={}|{}", b01(popover.widget().is_visible()), log.take());
        popover.disconnect_closed(id);
        popover.widget().destroy();
        assert_eq!(got, want("popover|closed reopens"));
    });
}

#[test]
fn statusbar_pushed_handler_pushing_again_leaves_the_outer_text_like_gtk() {
    on_scenario_stack(|| {
        let bar = Statusbar::new().unwrap();
        let log = Log::default();
        let (sink, weak) = (log.clone(), bar.downgrade());
        bar.connect_text_pushed(move |event| {
            let text = event.text.clone().unwrap_or_default();
            sink.push(&format!("pushed {} {text}", event.context_id));
            if let (Some(bar), "a") = (weak.upgrade(), text.as_str()) {
                let _ = bar.push(event.context_id, "b");
            }
        });
        let context = bar.get_context_id("c").unwrap();
        let id = bar.push(context, "a").unwrap();
        let got = format!("id={id} label={}|{}", bar.label().text(), log.take());
        assert_eq!(got, want("statusbar|pushed pushes"));
    });
}

#[test]
fn action_activate_handler_removing_it_from_its_group_still_posts_like_gtk() {
    on_scenario_stack(|| {
        let environment = ActionEnvironment::default();
        let group = ActionGroup::new(&environment, "g");
        let action = Action::new(&environment, "a", Some("A"), None, None).unwrap();
        group.add_action(&action).unwrap();
        let log = Log::default();
        let (sink, g) = (log.clone(), group.clone());
        action.connect_activate(move |a| {
            sink.push("activate");
            g.remove_action(a);
            sink.push(&format!("group n={}", g.list_actions().len()));
        });
        for name in ["pre-activate", "post-activate"] {
            let sink = log.clone();
            let hook = move |a: &Action| sink.push(&format!("{name} {}", a.get_name()));
            if name == "pre-activate" {
                group.connect_pre_activate(hook);
            } else {
                group.connect_post_activate(hook);
            }
        }
        let _ = action.activate();
        let got = format!("n={}|{}", group.list_actions().len(), log.take());
        assert_eq!(got, want("action|activate removes"));
    });
}

#[test]
fn accel_closure_disconnecting_a_later_one_stops_it_like_gtk() {
    on_scenario_stack(|| {
        let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
        let log = Log::default();
        let second_slot: Rc<std::cell::RefCell<Option<AcceleratorClosure>>> = Rc::default();
        let (sink, slot, g) = (log.clone(), second_slot.clone(), group.downgrade());
        let first = AcceleratorClosure::new(move |_| {
            sink.push("first");
            if let (Some(group), Some(second)) = (g.upgrade(), slot.borrow().as_ref()) {
                group.disconnect(Some(second));
            }
            false
        });
        let sink = log.clone();
        let second = AcceleratorClosure::new(move |_| {
            sink.push("second");
            true
        });
        *second_slot.borrow_mut() = Some(second.clone());
        let key = AcceleratorKey {
            keyval: 'a' as u32,
            modifiers: 0,
        };
        let none = AcceleratorFlags::from_bits(0).unwrap();
        group.connect(key, none, &first).unwrap();
        group.connect(key, none, &second).unwrap();
        let handled = group.activate(&AcceleratorTarget::new(()), key);
        let got = format!(
            "{} n={}|{}",
            b01(handled),
            group.query(key).len(),
            log.take()
        );
        assert_eq!(got, want("accel|first disconnects second"));
    });
}

#[test]
fn accel_map_changed_handler_changing_another_entry_nests_like_gtk() {
    on_scenario_stack(|| {
        let map = AcceleratorMap::new(AcceleratorPolicy::default());
        let key = |c: char| AcceleratorKey {
            keyval: c as u32,
            modifiers: 0,
        };
        map.add_entry("<k10>/a", key('a')).unwrap();
        map.add_entry("<k10>/b", key('b')).unwrap();
        let log = Log::default();
        let (sink, other) = (log.clone(), map.clone());
        map.connect_changed(move |entry| {
            let name = char::from_u32(entry.key.keyval)
                .filter(char::is_ascii_alphabetic)
                .map_or("0".to_owned(), |c| c.to_string());
            sink.push(&format!("changed {} {name}", entry.path));
            if entry.path == "<k10>/a" {
                let _ = other.change_entry("<k10>/b", key('q'), true);
            }
        });
        let _ = map.change_entry("<k10>/a", key('z'), true);
        let b = map.lookup_entry("<k10>/b").unwrap().unwrap();
        let got = format!(
            "{}|{}",
            char::from_u32(b.key.keyval).unwrap_or('?'),
            log.take()
        );
        assert_eq!(got, want("map|changed changes other"));
    });
}

#[test]
fn menu_item_activate_handler_destroying_its_menu_stops_the_shell_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let menu = Menu::new(&menus(&scene)).unwrap();
        let item = MenuItem::new_with_label("i").unwrap();
        item.widget().show().unwrap();
        menu.shell().append(&item).unwrap();
        let log = Log::default();
        let (sink, target) = (log.clone(), menu.downgrade());
        item.connect_activate(move |i| {
            let label = i.get_label().ok().flatten().unwrap_or_default();
            sink.push(&format!("activate {label}"));
            if let Some(menu) = target.upgrade() {
                menu.widget().destroy();
            }
        });
        let sink = log.clone();
        menu.shell()
            .connect_deactivate(move |_| sink.push("deactivate"));
        let sink = log.clone();
        menu.shell()
            .connect_selection_done(move |_| sink.push("selection-done"));
        let _ = menu.shell().activate_item(&item, true);
        let got = format!("kids={}|{}", menu.shell().items().len(), log.take());
        assert_eq!(got, want("menu|activate destroys menu"));
    });
}
