//! Module: hex_toolkit.tests.verify_gtk.k10.ownerdrop
//! Purpose: Destroying the toplevel destroys every k10 widget inside it once and leaves it
//! without a parent (GTK 3.24); afterwards each widget's writes follow terminal destroy.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/ownerdrop.out (V/probes/gtk-k10/ownerdrop.c): the destroy
//! count and the parent state after the owner toplevel is destroyed. The write after the drop is
//! HexTk's terminal destroy rule (refused, no change, no notify), checked per class.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{AcceleratorPolicy, ShortcutsShortcut, ShortcutsShortcutValue};
use hex_toolkit::menu::{CheckMenuItem, MenuBar, MenuEnvironment, MenuItem, MenuPackDirection};
use hex_toolkit::statusbar::Statusbar;
use hex_toolkit::tool_item::{
    ToolButton, ToolEnvironment, ToolItemGroup, ToolPalette, Toolbar, ToolbarStyle,
};
use hex_toolkit::widget::{WidgetChange, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/ownerdrop.out");

/// One class: the widget, its object, and a write that must be refused after the drop
/// (returns whether the state still reads as before).
struct Case {
    name: &'static str,
    object: OwnedWidget,
    write_refused: Box<dyn Fn() -> bool>,
}

fn cases() -> Vec<Case> {
    let tools = ToolEnvironment::default();
    let menus = MenuEnvironment::default();
    let item = MenuItem::new_with_label("i").unwrap();
    let check = CheckMenuItem::new_with_label("c").unwrap();
    let bar = MenuBar::new(&menus);
    let toolbar = Toolbar::new(&tools);
    let button = ToolButton::new(&tools, None, Some("t")).unwrap();
    let status = Statusbar::new().unwrap();
    let group = ToolItemGroup::new(Some("g"), &tools).unwrap();
    let palette = ToolPalette::new().unwrap();
    let shortcut = ShortcutsShortcut::new(None, "s", AcceleratorPolicy::default()).unwrap();
    vec![
        Case {
            name: "menu item",
            object: OwnedWidget::new(item.clone()),
            write_refused: Box::new(move || {
                item.set_right_justified(true).is_err() && !item.get_right_justified()
            }),
        },
        Case {
            name: "check menu item",
            object: OwnedWidget::new(check.clone()),
            write_refused: Box::new(move || check.set_active(true).is_err() && !check.get_active()),
        },
        Case {
            name: "menu bar",
            object: OwnedWidget::new(bar.clone()),
            write_refused: Box::new(move || {
                bar.set_pack_direction(MenuPackDirection::RightToLeft)
                    .is_err()
                    && bar.get_pack_direction() == MenuPackDirection::LeftToRight
            }),
        },
        Case {
            name: "toolbar",
            object: OwnedWidget::new(toolbar.clone()),
            write_refused: Box::new(move || {
                toolbar.set_style(ToolbarStyle::Text).is_err()
                    && toolbar.get_style() != ToolbarStyle::Text
            }),
        },
        Case {
            name: "tool button",
            object: OwnedWidget::new(button.clone()),
            write_refused: Box::new(move || {
                button.set_label(Some("x")).is_err() && button.get_label().as_deref() == Some("t")
            }),
        },
        Case {
            name: "statusbar",
            object: OwnedWidget::new(status.clone()),
            write_refused: Box::new(move || status.push(1, "m").is_err()),
        },
        Case {
            name: "tool item group",
            object: OwnedWidget::new(group.clone()),
            write_refused: Box::new(move || {
                group.set_collapsed(true).is_err() && !group.get_collapsed()
            }),
        },
        Case {
            name: "tool palette",
            object: OwnedWidget::new(palette.clone()),
            write_refused: Box::new(move || {
                palette.set_style(ToolbarStyle::Text).is_err()
                    && palette.get_style() != ToolbarStyle::Text
            }),
        },
        Case {
            name: "shortcuts shortcut",
            object: OwnedWidget::new(shortcut.clone()),
            write_refused: Box::new(move || {
                shortcut
                    .set_property("title", ShortcutsShortcutValue::Title("x".into()))
                    .is_err()
            }),
        },
    ]
}

fn destroy_counter(widget: &WidgetState) -> Rc<Cell<u32>> {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    let _ = widget.connect_changed(move |change| {
        if matches!(change, WidgetChange::Destroyed) {
            sink.set(sink.get() + 1);
        }
    });
    count
}

#[test]
fn k10_widgets_die_with_their_owner_toplevel_and_then_refuse_writes() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("owner drop");
        for case in cases() {
            let widget = case.object.widget_state();
            let destroyed = destroy_counter(&widget);
            let notes = Log::default();
            let sink = notes.clone();
            widget.connect_notify(None, move |event| sink.push(event.name));
            let _placed = scene.place(&case.object, Phase::OwnerDropped);
            notes.take();
            let parent = if widget.container_parent().is_some() {
                "parented"
            } else {
                "orphan"
            };
            let got = format!("{} {parent}", destroyed.get());
            sweep.check(
                case.name,
                "owner-dropped",
                got.as_str(),
                table.want(&format!("owner|{}", case.name)),
            );
            sweep.check(case.name, "write after drop", (case.write_refused)(), true);
            sweep.check(
                case.name,
                "notify after drop",
                notes.take(),
                "[]".to_owned(),
            );
        }
        sweep.finish();
    });
}
