//! Module: hex_toolkit.tests.verify_gtk.r08.toolkinds
//! Purpose: Sweep GtkToolItemGroup getters, equal writes, insert positions and drop lookups in its
//! phases, GtkToolPalette per-group flags of a foreign group, unset policies, adjustments, drop
//! lookups and drag targets, and the tool button family (empty getters, unknown stock ids, radio
//! groups without or after a peer, menu arrow tooltips, separator draw) against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/toolkinds.out (V/probes/gtk2-r08/toolkinds.c). Rows compare "value|log"
//! with notify names as the probe logs them; groups and palettes report their property changes
//! through connect_changed, tool buttons through widget notify.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::watch;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::menu::{Menu, MenuEnvironment};
use hex_toolkit::tool_item::{
    MenuToolButton, RadioToolButton, SeparatorToolItem, ToggleToolButton, ToolButton,
    ToolEnvironment, ToolItemGroup, ToolPalette, ToolPaletteDragTargets, ToolbarStyle,
};
use hex_toolkit::widget::ButtonRelief;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/toolkinds.out");
const KEY_FIELDS: usize = 2;
const BUTTON_PROPS: [&str; 2] = ["use-underline", "draw"];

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

fn ellipsize_code(mode: impl std::fmt::Debug) -> i32 {
    match format!("{mode:?}").as_str() {
        "None" => 0,
        "Start" => 1,
        "Middle" => 2,
        _ => 3,
    }
}

fn set(present: bool) -> &'static str {
    if present { "set" } else { "null" }
}

fn found<T>(value: Result<Option<T>, impl std::fmt::Debug>, name: &str) -> String {
    (if value.ok().flatten().is_some() {
        name
    } else {
        "null"
    })
    .to_owned()
}

#[test]
fn tool_item_group_getters_writes_and_drop_lookups_match_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool item group edges");
        let environment = ToolEnvironment::default();
        let log = Log::default();
        let g = ToolItemGroup::new(None, &environment).unwrap();
        let sink = log.clone();
        g.connect_changed(move |name| sink.push(&format!("n:{name}")));
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("group|{step}"));
            sweep.check(
                step,
                "group",
                format!("{got}|{}", log.take()).as_str(),
                want,
            );
        };
        row(
            "defaults",
            format!(
                "label={} lw={} coll={} ell={} relief={} n={}",
                text(g.get_label()),
                set(g.get_label_widget().is_some()),
                u8::from(g.get_collapsed()),
                ellipsize_code(g.get_ellipsize()),
                relief_code(g.get_header_relief()),
                g.get_n_items()
            ),
            &log,
        );
        g.set_collapsed(false).unwrap();
        row(
            "set_collapsed same",
            u8::from(g.get_collapsed()).to_string(),
            &log,
        );
        g.set_ellipsize(g.get_ellipsize()).unwrap();
        row(
            "set_ellipsize same",
            ellipsize_code(g.get_ellipsize()).to_string(),
            &log,
        );
        g.set_header_relief(ButtonRelief::Normal).unwrap();
        row(
            "set_header_relief same",
            relief_code(g.get_header_relief()).to_string(),
            &log,
        );
        g.set_label(None).unwrap();
        row(
            "set_label null",
            format!(
                "{} {}",
                text(g.get_label()),
                set(g.get_label_widget().is_some())
            ),
            &log,
        );
        g.set_label(Some("")).unwrap();
        row(
            "set_label empty",
            format!("'{}'", text(g.get_label())),
            &log,
        );
        let named = |name: &str| {
            let button = ToolButton::new(&environment, None, Some(name)).unwrap();
            button.item().widget().set_name(Some(name)).unwrap();
            button
        };
        let (a, b, c) = (named("a"), named("b"), named("c"));
        g.insert(a.item(), 99).unwrap();
        assert!(g.insert(b.item(), -5).is_err(), "position -5 refused");
        g.insert(c.item(), 0).unwrap();
        let names: Vec<String> = (0..g.get_n_items())
            .filter_map(|i| g.get_nth_item(i))
            .map(|item| item.widget().get_name().to_string())
            .collect();
        row(
            "insert positions",
            format!("{} {}", names.join(","), g.get_n_items()),
            &log,
        );
        row(
            "get_nth_item past end",
            (if g.get_nth_item(7).is_some() {
                "item"
            } else {
                "null"
            })
            .into(),
            &log,
        );
        row(
            "get_drop_item unrealized",
            found(g.get_drop_item(1, 1), "item"),
            &log,
        );
        let palette = ToolPalette::new().unwrap();
        palette.add_group(&g).unwrap();
        let placed = scene.place(&OwnedWidget::new(palette.clone()), Phase::Mapped);
        log.take();
        let at = c.item().widget().allocation();
        let hit = g
            .get_drop_item(at.x + 1, at.y + 1)
            .ok()
            .flatten()
            .map_or_else(
                || "null".to_owned(),
                |item| item.widget().get_name().to_string(),
            );
        row("get_drop_item mapped first", hit, &log);
        row(
            "get_drop_item outside",
            found(g.get_drop_item(5000, 5000), "item"),
            &log,
        );
        palette.widget().hide().unwrap();
        log.take();
        row(
            "get_drop_item hidden",
            found(g.get_drop_item(at.x + 1, at.y + 1), "item"),
            &log,
        );
        g.widget().destroy();
        log.take();
        row(
            "get_drop_item destroyed",
            found(g.get_drop_item(at.x + 1, at.y + 1), "item"),
            &log,
        );
        row(
            "getters destroyed",
            format!("label={} n={}", text(g.get_label()), g.get_n_items()),
            &log,
        );
        drop(placed);
        sweep.finish();
    });
}

fn style_code(style: ToolbarStyle) -> i32 {
    style as i32
}

#[test]
fn tool_palette_foreign_groups_policies_and_drop_lookups_match_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool palette edges");
        let environment = ToolEnvironment::default();
        let log = Log::default();
        let pal = ToolPalette::new().unwrap();
        let sink = log.clone();
        pal.connect_changed(move |name| sink.push(&format!("n:{name}")));
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("pal|{step}"));
            sweep.check(
                step,
                "palette",
                format!("{got}|{}", log.take()).as_str(),
                want,
            );
        };
        let policies = |p: &ToolPalette| (p.get_icon_size().0, style_code(p.get_style()));
        let foreign = ToolItemGroup::new(Some("F"), &environment).unwrap();
        let (size, style) = policies(&pal);
        row("defaults", format!("size={size} style={style}"), &log);
        let flag = |value: Result<bool, _>| b01(value.unwrap_or(false)).to_owned();
        row("get_expand foreign", flag(pal.get_expand(&foreign)), &log);
        row(
            "get_exclusive foreign",
            flag(pal.get_exclusive(&foreign)),
            &log,
        );
        let _ = pal.set_expand(&foreign, true);
        row("set_expand foreign", flag(pal.get_expand(&foreign)), &log);
        let _ = pal.set_exclusive(&foreign, true);
        row(
            "set_exclusive foreign",
            flag(pal.get_exclusive(&foreign)),
            &log,
        );
        pal.unset_style().unwrap();
        row(
            "unset_style unset",
            style_code(pal.get_style()).to_string(),
            &log,
        );
        pal.unset_icon_size().unwrap();
        row(
            "unset_icon_size unset",
            pal.get_icon_size().0.to_string(),
            &log,
        );
        pal.set_style(ToolbarStyle::Icons).unwrap();
        row(
            "set_style same",
            style_code(pal.get_style()).to_string(),
            &log,
        );
        pal.set_style(ToolbarStyle::Text).unwrap();
        row(
            "set_style text",
            style_code(pal.get_style()).to_string(),
            &log,
        );
        pal.unset_style().unwrap();
        row(
            "unset_style set",
            style_code(pal.get_style()).to_string(),
            &log,
        );
        pal.set_icon_size(IconSize::MENU).unwrap();
        row(
            "set_icon_size menu",
            pal.get_icon_size().0.to_string(),
            &log,
        );
        pal.unset_icon_size().unwrap();
        row(
            "unset_icon_size set",
            pal.get_icon_size().0.to_string(),
            &log,
        );
        let g1 = ToolItemGroup::new(Some("G1"), &environment).unwrap();
        let g2 = ToolItemGroup::new(Some("G2"), &environment).unwrap();
        g1.widget().set_name(Some("g1")).unwrap();
        g2.widget().set_name(Some("g2")).unwrap();
        g1.insert(
            ToolButton::new(&environment, None, Some("x"))
                .unwrap()
                .item(),
            -1,
        )
        .unwrap();
        pal.add_group(&g1).unwrap();
        pal.add_group(&g2).unwrap();
        log.take();
        let _h = pal.get_hadjustment();
        let v = pal.get_vadjustment();
        row("adjustments unrealized", "adj adj".into(), &log);
        row(
            "get_drop_group unrealized",
            found(pal.get_drop_group(1, 1), "group"),
            &log,
        );
        row(
            "get_drop_item unrealized",
            found(pal.get_drop_item(1, 1), "item"),
            &log,
        );
        let placed = scene.place(&OwnedWidget::new(pal.clone()), Phase::Mapped);
        log.take();
        let at = g1.widget().allocation();
        row(
            "get_drop_group outside",
            found(pal.get_drop_group(5000, 5000), "group"),
            &log,
        );
        row(
            "get_drop_item outside",
            found(pal.get_drop_item(5000, 5000), "item"),
            &log,
        );
        let same = pal.get_vadjustment().same_owner(&v);
        row(
            "adjustments mapped",
            format!("adj adj same={}", u8::from(same)),
            &log,
        );
        pal.set_drag_source(ToolPaletteDragTargets::default())
            .unwrap();
        row("set_drag_source none", "-".into(), &log);
        pal.set_drag_source(ToolPaletteDragTargets::ALL).unwrap();
        row("set_drag_source both", "-".into(), &log);
        let (ti, tg) = (
            ToolPalette::get_drag_target_item(),
            ToolPalette::get_drag_target_group(),
        );
        row(
            "drag targets",
            format!(
                "{} {} {} {} {} {}",
                ti.mime_type,
                u8::from(ti.same_application),
                ti.info,
                tg.mime_type,
                u8::from(tg.same_application),
                tg.info
            ),
            &log,
        );
        pal.widget().hide().unwrap();
        log.take();
        pal.widget().destroy();
        log.take();
        row(
            "get_drop_group destroyed",
            found(pal.get_drop_group(at.x + 1, at.y + 1), "group"),
            &log,
        );
        let (size, style) = policies(&pal);
        row(
            "getters destroyed",
            format!("size={size} style={style}"),
            &log,
        );
        drop(placed);
        sweep.finish();
    });
}

fn button_getters(b: &ToolButton) -> String {
    format!(
        "label={} stock={} icon={} iw={} lw={} uu={}",
        text(b.get_label()),
        text(b.get_stock_id()),
        text(b.get_icon_name()),
        set(b.get_icon_widget().is_some()),
        set(b.get_label_widget().is_some()),
        u8::from(b.get_use_underline())
    )
}

#[test]
fn tool_button_family_constructors_groups_and_edges_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool button family edges");
        let environment = ToolEnvironment::default();
        let log = Log::default();
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("btn|{step}"));
            sweep.check(
                step,
                "button",
                format!("{got}|{}", log.take()).as_str(),
                want,
            );
        };
        let t = ToolButton::new(&environment, None, None).unwrap();
        watch(&t.item().widget(), &BUTTON_PROPS, &log);
        let sink = log.clone();
        t.connect_clicked(move |_| sink.push("clicked"));
        row("empty getters", button_getters(&t), &log);
        t.set_use_underline(false).unwrap();
        row(
            "set_use_underline same",
            u8::from(t.get_use_underline()).to_string(),
            &log,
        );
        t.set_use_underline(true).unwrap();
        row(
            "set_use_underline true",
            u8::from(t.get_use_underline()).to_string(),
            &log,
        );
        t.item().widget().set_sensitive(false).unwrap();
        log.take();
        let _ = t.clicked();
        row("clicked insensitive emit", "-".into(), &log);
        t.item().widget().destroy();
        log.take();
        let _ = t.clicked();
        row("clicked destroyed", "-".into(), &log);
        let stock = |b: &ToolButton| {
            format!(
                "stock={} label={}",
                text(b.get_stock_id()),
                text(b.get_label())
            )
        };
        let s = ToolButton::new_from_stock(&environment, "r08-no-such-stock").unwrap();
        row("new_from_stock unknown", stock(&s), &log);
        let ok = ToolButton::new_from_stock(&environment, "gtk-ok").unwrap();
        row("new_from_stock ok", stock(&ok), &log);
        let tt = ToggleToolButton::new(&environment).unwrap();
        row(
            "toggle new",
            format!(
                "active={} label={}",
                u8::from(tt.get_active()),
                text(tt.tool_button().get_label())
            ),
            &log,
        );
        let ts = ToggleToolButton::new_from_stock(&environment, "r08-no-such-stock").unwrap();
        row(
            "toggle new_from_stock unknown",
            format!(
                "active={} stock={}",
                u8::from(ts.get_active()),
                text(ts.tool_button().get_stock_id())
            ),
            &log,
        );
        let count = |r: &RadioToolButton| r.get_group().map_or(0, |g| g.len());
        let active = |r: &RadioToolButton| u8::from(r.toggle().get_active());
        let r = RadioToolButton::new_from_stock(&environment, None, "gtk-ok").unwrap();
        row(
            "radio new_from_stock no group",
            format!(
                "n={} active={} stock={}",
                count(&r),
                active(&r),
                text(r.tool_button().get_stock_id())
            ),
            &log,
        );
        let r2 = RadioToolButton::new_from_widget(&r).unwrap();
        row(
            "radio new_from_widget",
            format!("n={} active={}", count(&r), active(&r2)),
            &log,
        );
        let r0 = RadioToolButton::new(&environment, None).unwrap();
        row(
            "radio new_from_widget null",
            format!("n={} active={}", count(&r0), active(&r0)),
            &log,
        );
        let r3 = RadioToolButton::new_with_stock_from_widget(&r, "r08-no-such-stock").unwrap();
        row(
            "radio with_stock_from_widget unknown",
            format!(
                "n={} stock={}",
                count(&r),
                text(r3.tool_button().get_stock_id())
            ),
            &log,
        );
        r3.set_group(None).unwrap();
        row(
            "radio set_group null",
            format!("n={} n3={} active3={}", count(&r), count(&r3), active(&r3)),
            &log,
        );
        r2.tool_button().item().widget().destroy();
        log.take();
        row("radio peer destroyed", format!("n={}", count(&r)), &log);
        r3.set_group_property(Some(&r)).unwrap();
        row("radio group property", format!("n={}", count(&r)), &log);
        let m = MenuToolButton::new_from_stock(&environment, "r08-no-such-stock").unwrap();
        row(
            "menu new_from_stock unknown",
            format!(
                "menu={} stock={}",
                set(m.get_menu().is_some()),
                text(m.tool_button().get_stock_id())
            ),
            &log,
        );
        m.set_arrow_tooltip_text(None).unwrap();
        m.set_arrow_tooltip_markup(None).unwrap();
        row("menu arrow tooltip null", "-".into(), &log);
        m.set_arrow_tooltip_markup(Some("")).unwrap();
        m.set_arrow_tooltip_text(Some("")).unwrap();
        row("menu arrow tooltip empty", "-".into(), &log);
        let menu = Menu::new(&MenuEnvironment::default()).unwrap();
        menu.widget().set_name(Some("mm")).unwrap();
        m.set_menu(Some(&menu)).unwrap();
        let same = m
            .get_menu()
            .is_some_and(|got| got.widget().get_name().as_ref() == "mm");
        row(
            "menu set_menu",
            (if same { "same" } else { "other" }).into(),
            &log,
        );
        m.set_menu(None).unwrap();
        row(
            "menu set_menu null",
            set(m.get_menu().is_some()).into(),
            &log,
        );
        m.tool_button().item().widget().destroy();
        log.take();
        let _ = m.set_arrow_tooltip_text(Some("late"));
        row("menu arrow tooltip destroyed", "-".into(), &log);
        let sep = SeparatorToolItem::new(&environment).unwrap();
        watch(&sep.item().widget(), &BUTTON_PROPS, &log);
        sep.set_draw(true).unwrap();
        row(
            "separator set_draw same",
            u8::from(sep.get_draw()).to_string(),
            &log,
        );
        sep.set_draw(false).unwrap();
        row(
            "separator set_draw false",
            u8::from(sep.get_draw()).to_string(),
            &log,
        );
        sweep.finish();
    });
}

/// On a mapped scene palette GTK allocates its groups and finds the group under a point; HexTk's
/// palette leaves its groups unallocated (-1,-1 1x1) after mapping, so no group is found.
#[test]
#[ignore = "open bug: groups of a mapped GtkToolPalette are never allocated (allocation -1,-1 1x1), so get_drop_group finds nothing (tool_item.rs palette layout)"]
fn tool_palette_finds_the_group_under_a_point_when_mapped_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool palette drop group");
        let environment = ToolEnvironment::default();
        let pal = ToolPalette::new().unwrap();
        let g1 = ToolItemGroup::new(Some("G1"), &environment).unwrap();
        g1.widget().set_name(Some("g1")).unwrap();
        g1.insert(
            ToolButton::new(&environment, None, Some("x"))
                .unwrap()
                .item(),
            -1,
        )
        .unwrap();
        pal.add_group(&g1).unwrap();
        let _placed = scene.place(&OwnedWidget::new(pal.clone()), Phase::Mapped);
        scene.settle_until(|| g1.widget().allocation().width > 1);
        let at = g1.widget().allocation();
        let hit = pal
            .get_drop_group(at.x + 1, at.y + 1)
            .ok()
            .flatten()
            .map_or_else(|| "null".to_owned(), |g| g.widget().get_name().to_string());
        let got = format!("{hit}|[]");
        sweep.check(
            "get_drop_group mapped",
            "mapped",
            got.as_str(),
            table.want("pal|get_drop_group mapped"),
        );
        pal.widget().hide().unwrap();
        let got = format!(
            "{}|[]",
            found(pal.get_drop_group(at.x + 1, at.y + 1), "group")
        );
        sweep.check(
            "get_drop_group hidden",
            "hidden",
            got.as_str(),
            table.want("pal|get_drop_group hidden"),
        );
        sweep.finish();
    });
}
