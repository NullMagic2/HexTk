//! Module: hex_toolkit.tests.verify_gtk.k10.extras
//! Purpose: Tool item proxy menu items, radio tool button groups, menu tool button menus and
//! show-menu, menu attachment with a detacher and toolbar drop indexes, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/extras.out (V/probes/gtk-k10/extras.c), one row per step,
//! keyed by area and step; each test walks one area in the probe's order.

use crate::fixture::on_scenario_stack;
use crate::gtk_k10_support::{KEY_FIELDS, menus};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::menu::{Menu, MenuDetacher, MenuItem};
use hex_toolkit::tool_item::{
    MenuToolButton, RadioToolButton, SeparatorToolItem, ToolButton, ToolEnvironment, ToolItem,
    Toolbar, ToolbarStyle,
};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/extras.out");

struct Rows {
    table: ProbeTable,
    sweep: Sweep,
    area: &'static str,
}

impl Rows {
    fn new(area: &'static str) -> Self {
        Self {
            table: ProbeTable::parse(TABLE, KEY_FIELDS),
            sweep: Sweep::new(area),
            area,
        }
    }

    fn row(&mut self, step: &str, got: String) {
        let want = self.table.want(&format!("{}|{step}", self.area));
        self.sweep.check(step, self.area, got.as_str(), want);
    }
}

fn label(item: Option<MenuItem>) -> String {
    item.and_then(|item| item.get_label().ok().flatten())
        .unwrap_or_else(|| "null".into())
}

#[test]
fn tool_item_proxy_menu_items_are_created_set_and_retrieved_like_gtk() {
    on_scenario_stack(|| {
        let mut r = Rows::new("proxy");
        let environment = ToolEnvironment::default();
        let plain = ToolItem::new(&environment).unwrap();
        r.row(
            "plain retrieve",
            label(plain.retrieve_proxy_menu_item().ok().flatten()),
        );
        let button = ToolButton::new(&environment, None, Some("Btn")).unwrap();
        let item = button.item();
        r.row(
            "button retrieve",
            label(item.retrieve_proxy_menu_item().ok().flatten()),
        );
        r.row(
            "button get unknown id",
            label(item.get_proxy_menu_item("nosuch")),
        );
        let custom = MenuItem::new_with_label("set").unwrap();
        let _ = item.set_proxy_menu_item("k10", Some(&custom));
        r.row("set then get", label(item.get_proxy_menu_item("k10")));
        r.row("get other id", label(item.get_proxy_menu_item("other")));
        r.row(
            "retrieve after set",
            label(item.retrieve_proxy_menu_item().ok().flatten()),
        );
        let hooked = ToolButton::new(&environment, None, Some("H")).unwrap();
        hooked.item().connect_create_menu_proxy(|tool| {
            let mi = MenuItem::new_with_label("custom").unwrap();
            let _ = tool.set_proxy_menu_item("k10-id", Some(&mi));
            true
        });
        let got = hooked.item().retrieve_proxy_menu_item().ok().flatten();
        r.row("handler sets proxy", label(got));
        let refused = ToolButton::new(&environment, None, Some("R")).unwrap();
        refused.item().connect_create_menu_proxy(|_| false);
        let got = refused.item().retrieve_proxy_menu_item().ok().flatten();
        r.row("handler returns false", label(got));
        let separator = SeparatorToolItem::new(&environment).unwrap();
        let got = separator.item().retrieve_proxy_menu_item().ok().flatten();
        r.row(
            "separator retrieve",
            got.map_or_else(
                || "null".to_owned(),
                |item| item.widget().style_class().get_type_name(),
            ),
        );
        r.sweep.finish();
    });
}

#[test]
fn radio_tool_button_groups_join_switch_and_leave_like_gtk() {
    on_scenario_stack(|| {
        let mut r = Rows::new("radio");
        let environment = ToolEnvironment::default();
        let r1 = RadioToolButton::new(&environment, None).unwrap();
        let r2 = RadioToolButton::new_from_widget(&r1).unwrap();
        let r3 = RadioToolButton::new(&environment, None).unwrap();
        let active = |r: &RadioToolButton| u32::from(r.toggle().get_active());
        let size = |r: &RadioToolButton| r.get_group().map_or(0, |group| group.len());
        r.row(
            "new pair",
            format!("{} {} {}", active(&r1), active(&r2), size(&r1)),
        );
        let _ = r3.set_group(Some(&r1));
        r.row(
            "r3 joins",
            format!(
                "{} {} {} {}",
                active(&r1),
                active(&r3),
                size(&r1),
                size(&r3)
            ),
        );
        let _ = r3.toggle().set_active(true);
        r.row(
            "r3 active",
            format!("{} {} {}", active(&r1), active(&r2), active(&r3)),
        );
        let _ = r3.set_group(None);
        r.row("r3 leaves", format!("{} {}", size(&r1), size(&r3)));
        r.sweep.finish();
    });
}

#[test]
fn menu_tool_button_menus_attach_detach_and_show_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let mut r = Rows::new("menubutton");
        let environment = ToolEnvironment::default();
        let button = MenuToolButton::new(&environment, None, Some("M")).unwrap();
        let shown = Rc::new(Cell::new(0));
        let sink = shown.clone();
        button.connect_show_menu(move |_| sink.set(sink.get() + 1));
        let attached = |menu: &Menu| {
            (if menu.get_attach_widget().is_some() {
                "attached"
            } else {
                "free"
            })
            .to_owned()
        };
        let m1 = Menu::new(environment.menus()).unwrap();
        let _ = button.set_menu(Some(&m1));
        r.row("set_menu attaches", attached(&m1));
        let m2 = Menu::new(environment.menus()).unwrap();
        let _ = button.set_menu(Some(&m2));
        r.row(
            "replace detaches old",
            format!("{} {}", attached(&m1), attached(&m2)),
        );
        let _ = button.set_menu(None);
        let menu = if button.get_menu().is_some() {
            "menu"
        } else {
            "null"
        };
        r.row("unset", format!("{} {menu}", attached(&m2)));
        shown.set(0);
        let _ = button.show_menu();
        r.row("show-menu emits", shown.get().to_string());
        drop(scene);
        r.sweep.finish();
    });
}

#[test]
fn menu_attachment_runs_the_detacher_and_follows_the_host_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let mut r = Rows::new("attach");
        let environment = menus(&scene);
        let host = Button::new("host");
        let a = Menu::new(&environment).unwrap();
        let b = Menu::new(&environment).unwrap();
        let detached = Rc::new(Cell::new(0));
        let detacher = || -> MenuDetacher {
            let sink = detached.clone();
            Rc::new(move |_| sink.set(sink.get() + 1))
        };
        let _ = a.attach_to_widget(&host.widget(), Some(detacher()));
        let _ = b.attach_to_widget(&host.widget(), None);
        let count = || Menu::get_for_attach_widget(&environment, &host.widget()).len();
        r.row("two menus", count().to_string());
        detached.set(0);
        let _ = a.detach();
        r.row(
            "detach runs detacher",
            format!("{} {}", detached.get(), count()),
        );
        detached.set(0);
        let _ = a.attach_to_widget(&host.widget(), Some(detacher()));
        host.widget().destroy();
        let attached = |menu: &Menu| {
            if menu.get_attach_widget().is_some() {
                "attached"
            } else {
                "free"
            }
        };
        r.row(
            "host destroyed detaches",
            format!("{} {} {}", detached.get(), attached(&a), attached(&b)),
        );
        r.sweep.finish();
    });
}

#[test]
fn mapped_toolbar_drop_indexes_follow_the_items_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let mut r = Rows::new("drop");
        let environment = ToolEnvironment::default();
        let bar = Toolbar::new(&environment);
        bar.set_style(ToolbarStyle::Text).unwrap();
        let mut first = None;
        for _ in 0..3 {
            let item = ToolButton::new(&environment, None, Some("item")).unwrap();
            item.item().widget().show().unwrap();
            bar.insert(item.item(), -1).unwrap();
            first.get_or_insert(item);
        }
        let window = scene.window();
        window.set_default_size(300, 60).unwrap();
        window
            .set_child(Some(&OwnedWidget::new(bar.clone())))
            .unwrap();
        bar.widget().show().unwrap();
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| bar.widget().get_mapped()));
        scene.settle_for(std::time::Duration::from_millis(100));
        let first = first.unwrap().item().widget().allocation();
        let index = |x: i32| {
            bar.get_drop_index(x, 5)
                .map_or_else(|_| "error".to_owned(), |i| i.to_string())
        };
        r.row("toolbar far left", index(0));
        r.row("toolbar far right", index(299));
        r.row("toolbar after first", index(first.x + first.width - 1));
        window.widget().destroy();
        r.sweep.finish();
    });
}
