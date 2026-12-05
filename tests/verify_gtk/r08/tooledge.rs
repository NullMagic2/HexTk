//! Module: hex_toolkit.tests.verify_gtk.r08.tooledge
//! Purpose: Sweep the tool shell getters as a plain tool item reads them in every shell (toolbar,
//! vertical toolbar, tool item group, plain box, none) and shell phase, GtkToolItem equal writes
//! and guarded inputs, toolbar edges (indexes, unset policies, drop index, drop highlight) and the
//! toolbar orientation/style/popup class methods, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/tooledge.out (V/probes/gtk2-r08/tooledge.c). Shell rows place the shell
//! (the palette holding the group) in a phase and print the item's shell getters in the probe's
//! numeric notation; edge rows log notify names and signals as the probe does.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::watch;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::menu::MenuItem;
use hex_toolkit::tool_item::{
    ToolButton, ToolEnvironment, ToolItem, ToolItemGroup, ToolPalette, Toolbar, ToolbarClass,
    ToolbarPopupRequest, ToolbarStyle,
};
use hex_toolkit::widget::ButtonRelief;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/tooledge.out");
const KEY_FIELDS: usize = 2;
const SHELLS: [&str; 5] = ["toolbar", "vtoolbar", "group", "box", "none"];
const PHASES: [Phase; 4] = [
    Phase::Unrealized,
    Phase::Mapped,
    Phase::Hidden,
    Phase::Destroyed,
];
const ITEM_PROPS: [&str; 6] = [
    "expand",
    "homogeneous",
    "is-important",
    "visible-horizontal",
    "visible-vertical",
    "use-drag-window",
];
/// Terminal destroy: GTK's disposed toolbar still runs its style class method on a write
/// ("[class style 1]"); a destroyed HexTk toolbar refuses the write and emits nothing.
const DESTROYED_STYLE: &str = "[]";
const BAR_PROPS: [&str; 4] = ["toolbar-style", "icon-size", "icon-size-set", "orientation"];

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

fn relief_code(relief: ButtonRelief) -> i32 {
    match relief {
        ButtonRelief::Normal => 0,
        ButtonRelief::Half => 1,
        ButtonRelief::None => 2,
    }
}

fn ellipsize_code(item: &ToolItem) -> i32 {
    match format!("{:?}", item.get_ellipsize_mode()).as_str() {
        "None" => 0,
        "Start" => 1,
        "Middle" => 2,
        _ => 3,
    }
}

fn style_code(style: ToolbarStyle) -> i32 {
    style as i32
}

fn item_shell(item: &ToolItem) -> String {
    format!(
        "orient={} style={} size={} relief={} torient={} align={:.2} ell={} sg={}",
        item.get_orientation() as i32,
        style_code(item.get_toolbar_style()),
        item.get_icon_size().0,
        relief_code(item.get_relief_style()),
        item.get_text_orientation() as i32,
        item.get_text_alignment(),
        ellipsize_code(item),
        if item.get_text_size_group().is_some() {
            "group"
        } else {
            "null"
        }
    )
}

fn shell_row(scene: &Scene, shell: usize, phase: Phase) -> String {
    let environment = ToolEnvironment::default();
    let item = ToolItem::new(&environment).unwrap();
    item.widget().show().unwrap();
    let top: Option<OwnedWidget> = match shell {
        0 | 1 => {
            let bar = Toolbar::new(&environment);
            if shell == 1 {
                bar.set_orientation(BoxOrientation::Vertical).unwrap();
                bar.set_style(ToolbarStyle::Both).unwrap();
                bar.set_icon_size(IconSize::SMALL_TOOLBAR).unwrap();
            }
            bar.insert(&item, -1).unwrap();
            Some(OwnedWidget::new(bar))
        }
        2 => {
            let group = ToolItemGroup::new(Some("G"), &environment).unwrap();
            group.insert(&item, -1).unwrap();
            let palette = ToolPalette::new().unwrap();
            palette.add_group(&group).unwrap();
            Some(OwnedWidget::new(palette))
        }
        3 => {
            let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
            row.pack_start(OwnedWidget::new(item.clone()), false, false, 0)
                .unwrap();
            Some(OwnedWidget::new(row))
        }
        _ => None,
    };
    let target = top.unwrap_or_else(|| OwnedWidget::new(item.clone()));
    let _placed = scene.place(&target, phase);
    item_shell(&item)
}

#[test]
fn tool_items_read_every_shell_getter_like_gtk_in_each_shell_phase() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool shell getters");
        for (shell, name) in SHELLS.iter().enumerate() {
            for phase in PHASES {
                let got = shell_row(&scene, shell, phase);
                let want = table.want(&format!("shell|{name} {}", phase.label()));
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn tool_item_equal_writes_and_guarded_inputs_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool item edges");
        let environment = ToolEnvironment::default();
        let log = Log::default();
        let t = ToolItem::new(&environment).unwrap();
        watch(&t.widget(), &ITEM_PROPS, &log);
        let sink = log.clone();
        t.connect_toolbar_reconfigured(move |_| sink.push("toolbar-reconfigured"));
        log.take();
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("item|{step}"));
            sweep.check(step, "edge", format!("{got}|{}", log.take()).as_str(), want);
        };
        t.set_expand(false).unwrap();
        row("set_expand same", b01(t.get_expand()).into(), &log);
        t.set_expand(true).unwrap();
        row("set_expand unparented", b01(t.get_expand()).into(), &log);
        t.set_homogeneous(false).unwrap();
        row(
            "set_homogeneous same",
            b01(t.get_homogeneous()).into(),
            &log,
        );
        t.set_homogeneous(true).unwrap();
        row(
            "set_homogeneous unparented",
            b01(t.get_homogeneous()).into(),
            &log,
        );
        t.set_is_important(false).unwrap();
        row(
            "set_is_important same",
            b01(t.get_is_important()).into(),
            &log,
        );
        t.set_is_important(true).unwrap();
        row(
            "set_is_important unparented",
            b01(t.get_is_important()).into(),
            &log,
        );
        t.set_visible_horizontal(true).unwrap();
        row(
            "set_visible_horizontal same",
            b01(t.get_visible_horizontal()).into(),
            &log,
        );
        t.set_visible_vertical(true).unwrap();
        row(
            "set_visible_vertical same",
            b01(t.get_visible_vertical()).into(),
            &log,
        );
        t.set_visible_vertical(false).unwrap();
        row(
            "set_visible_vertical unparented",
            b01(t.get_visible_vertical()).into(),
            &log,
        );
        t.set_use_drag_window(false).unwrap();
        row(
            "set_use_drag_window same",
            b01(t.get_use_drag_window()).into(),
            &log,
        );
        t.set_use_drag_window(true).unwrap();
        row(
            "set_use_drag_window unrealized",
            b01(t.get_use_drag_window()).into(),
            &log,
        );
        t.set_use_drag_window(true).unwrap();
        row(
            "set_use_drag_window again",
            b01(t.get_use_drag_window()).into(),
            &log,
        );
        let markup = |t: &ToolItem| text(t.widget().get_tooltip_markup());
        let both = |t: &ToolItem| {
            format!(
                "{} {}",
                text(t.widget().get_tooltip_markup()),
                text(t.widget().get_tooltip_text())
            )
        };
        t.set_tooltip_markup(None).unwrap();
        row("set_tooltip_markup null", markup(&t), &log);
        t.set_tooltip_markup(Some("")).unwrap();
        row("set_tooltip_markup empty", both(&t), &log);
        t.set_tooltip_markup(Some("<b>bold</b>")).unwrap();
        row("set_tooltip_markup bold", both(&t), &log);
        t.set_tooltip_markup(Some("<b>bold</b>")).unwrap();
        row("set_tooltip_markup same", markup(&t), &log);
        t.toolbar_reconfigured().unwrap();
        row("toolbar_reconfigured unparented", "-".into(), &log);
        t.rebuild_menu().unwrap();
        row("rebuild_menu unparented", "-".into(), &log);
        let shown =
            |item: Option<MenuItem>| (if item.is_some() { "item" } else { "null" }).to_owned();
        row(
            "get_proxy_menu_item unset",
            shown(t.get_proxy_menu_item("id")),
            &log,
        );
        row(
            "retrieve_proxy_menu_item plain",
            shown(t.retrieve_proxy_menu_item().ok().flatten()),
            &log,
        );
        let mi = MenuItem::new_with_label("P").unwrap();
        t.set_proxy_menu_item("id", Some(&mi)).unwrap();
        row(
            "get_proxy_menu_item other id",
            shown(t.get_proxy_menu_item("other")),
            &log,
        );
        t.set_proxy_menu_item("id", None).unwrap();
        row(
            "set_proxy_menu_item null",
            shown(t.get_proxy_menu_item("id")),
            &log,
        );
        t.widget().destroy();
        log.take();
        let p = MenuItem::new_with_label("Q").unwrap();
        let _ = t.set_proxy_menu_item("id", Some(&p));
        row(
            "set_proxy_menu_item destroyed",
            shown(t.get_proxy_menu_item("id")),
            &log,
        );
        row(
            "retrieve_proxy_menu_item destroyed",
            shown(t.retrieve_proxy_menu_item().ok().flatten()),
            &log,
        );
        let _ = t.rebuild_menu();
        row("rebuild_menu destroyed", "-".into(), &log);
        let group = t.get_text_size_group().is_some();
        row(
            "get_text_size_group destroyed",
            (if group { "group" } else { "null" }).into(),
            &log,
        );
        let _ = t.set_tooltip_markup(Some("<i>late</i>"));
        row("set_tooltip_markup destroyed", markup(&t), &log);
        sweep.finish();
    });
}

fn bar_watch(bar: &Toolbar, log: &Log) {
    watch(&bar.widget(), &BAR_PROPS, log);
    let sink = log.clone();
    bar.connect_style_changed(move |change| {
        sink.push(&format!("style-changed {}", style_code(change.value)));
    });
    let sink = log.clone();
    bar.connect_orientation_changed(move |change| {
        sink.push(&format!("orientation-changed {}", change.value as i32));
    });
}

fn bar_policies(bar: &Toolbar) -> String {
    format!(
        "style={} size={} arrow={} relief={}",
        style_code(bar.get_style()),
        bar.get_icon_size().0,
        b01(bar.get_show_arrow()),
        relief_code(bar.get_relief_style())
    )
}

#[test]
fn toolbar_indexes_policies_and_drop_targets_match_gtk_at_their_edges() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("toolbar edges");
        let environment = ToolEnvironment::default();
        let log = Log::default();
        let bar = Toolbar::new(&environment);
        bar_watch(&bar, &log);
        log.take();
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("bar|{step}"));
            sweep.check(step, "edge", format!("{got}|{}", log.take()).as_str(), want);
        };
        let nth = |bar: &Toolbar, index: i32| {
            let item = usize::try_from(index)
                .ok()
                .and_then(|index| bar.get_nth_item(index));
            (if item.is_some() { "item" } else { "null" }).to_owned()
        };
        row("get_n_items empty", bar.get_n_items().to_string(), &log);
        row("get_nth_item -1 empty", nth(&bar, -1), &log);
        row("defaults", bar_policies(&bar), &log);
        bar.unset_style().unwrap();
        row(
            "unset_style unset",
            style_code(bar.get_style()).to_string(),
            &log,
        );
        bar.unset_icon_size().unwrap();
        row(
            "unset_icon_size unset",
            bar.get_icon_size().0.to_string(),
            &log,
        );
        bar.set_show_arrow(true).unwrap();
        row(
            "set_show_arrow same",
            b01(bar.get_show_arrow()).into(),
            &log,
        );
        bar.set_style(bar.get_style()).unwrap();
        row(
            "set_style same",
            style_code(bar.get_style()).to_string(),
            &log,
        );
        bar.set_icon_size(bar.get_icon_size()).unwrap();
        row(
            "set_icon_size same",
            bar.get_icon_size().0.to_string(),
            &log,
        );
        let _ = bar.set_icon_size(IconSize::INVALID);
        row(
            "set_icon_size invalid",
            bar.get_icon_size().0.to_string(),
            &log,
        );
        bar.set_style(ToolbarStyle::Text).unwrap();
        log.take();
        bar.unset_style().unwrap();
        row(
            "unset_style set",
            style_code(bar.get_style()).to_string(),
            &log,
        );
        bar.set_icon_size(IconSize::MENU).unwrap();
        log.take();
        bar.unset_icon_size().unwrap();
        row(
            "unset_icon_size set",
            bar.get_icon_size().0.to_string(),
            &log,
        );
        let a = ToolButton::new(&environment, None, Some("a")).unwrap();
        let b = ToolButton::new(&environment, None, Some("b")).unwrap();
        bar.insert(a.item(), -1).unwrap();
        bar.insert(b.item(), -1).unwrap();
        log.take();
        row("get_n_items two", bar.get_n_items().to_string(), &log);
        row("get_nth_item -1", nth(&bar, -1), &log);
        row("get_nth_item 2", nth(&bar, 2), &log);
        let foreign = ToolButton::new(&environment, None, Some("f")).unwrap();
        let index = bar
            .get_item_index(foreign.item())
            .map_or(-1, |index| index as i64);
        row("get_item_index foreign", index.to_string(), &log);
        let _ = bar.set_drop_highlight_item(None, 0);
        row(
            "set_drop_highlight_item null",
            bar.get_n_items().to_string(),
            &log,
        );
        let drop_at = |bar: &Toolbar| {
            bar.get_drop_index(5000, 5000)
                .map_or(-1, |i| i as i64)
                .to_string()
        };
        let start = |bar: &Toolbar| {
            bar.get_drop_index(-10, -10)
                .map_or(-1, |i| i as i64)
                .to_string()
        };
        let unrealized = bar.get_drop_index(5, 5).map_or(-1, |i| i as i64);
        row("get_drop_index unrealized", unrealized.to_string(), &log);
        let placed = scene.place(&OwnedWidget::new(bar.clone()), Phase::Mapped);
        log.take();
        row("get_drop_index start", start(&bar), &log);
        row("get_drop_index end", drop_at(&bar), &log);
        let _ = bar.set_drop_highlight_item(Some(foreign.item()), 1);
        row(
            "set_drop_highlight_item mapped",
            bar.get_n_items().to_string(),
            &log,
        );
        row("get_drop_index highlighted", drop_at(&bar), &log);
        let _ = bar.set_drop_highlight_item(Some(foreign.item()), 99);
        row(
            "set_drop_highlight_item past end",
            bar.get_n_items().to_string(),
            &log,
        );
        let _ = bar.set_drop_highlight_item(None, 0);
        row(
            "set_drop_highlight_item cleared",
            bar.get_n_items().to_string(),
            &log,
        );
        bar.widget().hide().unwrap();
        log.take();
        row("get_drop_index hidden", drop_at(&bar), &log);
        bar.widget().destroy();
        log.take();
        row("get_n_items destroyed", bar.get_n_items().to_string(), &log);
        row("get_drop_index destroyed", drop_at(&bar), &log);
        row("getters destroyed", bar_policies(&bar), &log);
        drop(placed);
        sweep.finish();
    });
}

/// Logs the orientation, style and popup class methods and chains to the defaults.
struct BarClass(Log);

impl ToolbarClass for BarClass {
    fn orientation_changed(
        &self,
        toolbar: &Toolbar,
        orientation: BoxOrientation,
    ) -> Result<(), hex_toolkit::tool_item::ToolError> {
        self.0
            .push(&format!("class orientation {}", orientation as i32));
        toolbar.orientation_default(orientation)
    }

    fn style_changed(
        &self,
        toolbar: &Toolbar,
        style: ToolbarStyle,
    ) -> Result<(), hex_toolkit::tool_item::ToolError> {
        self.0.push(&format!("class style {}", style_code(style)));
        toolbar.style_default(style)
    }

    fn popup_context_menu(&self, request: &ToolbarPopupRequest) -> bool {
        self.0.push(&format!(
            "class popup {} {} {}",
            request.x, request.y, request.button
        ));
        false
    }
}

#[test]
fn toolbar_class_methods_run_like_gtk_for_equal_and_new_policies() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("toolbar class methods");
        let environment = ToolEnvironment::default();
        let log = Log::default();
        let bar = Toolbar::with_class(&environment, Rc::new(BarClass(log.clone())));
        bar_watch(&bar, &log);
        log.take();
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("vfunc|{step}"));
            sweep.check(step, "class", got.as_str(), want);
        };
        bar.set_orientation(BoxOrientation::Horizontal).unwrap();
        row("orientation same", log.take());
        bar.set_orientation(BoxOrientation::Vertical).unwrap();
        row("orientation vertical", log.take());
        bar.set_style(bar.get_style()).unwrap();
        row("style same", log.take());
        bar.set_style(ToolbarStyle::BothHorizontal).unwrap();
        row("style both-horiz", log.take());
        bar.unset_style().unwrap();
        row("unset_style", log.take());
        let handled = bar.popup_context_menu(-5, -6, -1);
        row(
            "popup negative",
            format!("{}|{}", u8::from(handled), log.take()),
        );
        let sink = log.clone();
        let id = bar.connect_popup_context_menu(move |r| {
            sink.push(&format!("popup-context-menu {} {} {}", r.x, r.y, r.button));
            true
        });
        let handled = bar.popup_context_menu(3, 4, 3);
        row(
            "popup handled",
            format!("{}|{}", u8::from(handled), log.take()),
        );
        bar.disconnect(id);
        let sink = log.clone();
        bar.connect_popup_context_menu(move |r| {
            sink.push(&format!("popup-context-menu {} {} {}", r.x, r.y, r.button));
            false
        });
        let handled = bar.popup_context_menu(3, 4, 3);
        row(
            "popup unhandled",
            format!("{}|{}", u8::from(handled), log.take()),
        );
        bar.widget().destroy();
        log.take();
        let _ = bar.set_style(ToolbarStyle::Text);
        let gtk = table.want("vfunc|style destroyed");
        sweep.check("style destroyed", gtk, log.take().as_str(), DESTROYED_STYLE);
        sweep.finish();
    });
}
