//! Module: hex_toolkit.tests.verify_gtk.k10.palette
//! Purpose: Sweep GtkToolItemGroup and GtkToolPalette members, item and group positions,
//! packing child properties and their notify and child-notify names against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/palette.out (V/probes/gtk-k10/palette.c). Each row
//! places a fresh group (items a, b) or palette (groups x, y) in the phase, logs notify names and
//! child-notify names ("c:<child>:<property>"), runs one member and prints the state. GTK's
//! disposed group and palette take writes; terminal destroy refuses them.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::watch;
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::tool_item::{
    ToolButton, ToolEnvironment, ToolItem, ToolItemGroup, ToolPalette, ToolbarStyle,
};
use hex_toolkit::widget::{ButtonRelief, Label, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/palette.out");
const PROPS: [&str; 8] = [
    "collapsed",
    "ellipsize",
    "header-relief",
    "label",
    "label-widget",
    "icon-size",
    "icon-size-set",
    "toolbar-style",
];
const GROUP_ROWS: [&str; 17] = [
    "set_collapsed",
    "set_ellipsize",
    "set_header_relief",
    "set_label",
    "set_label null",
    "set_label_widget",
    "insert c 0",
    "insert c -1",
    "insert c 9",
    "set_item_position b 0",
    "set_item_position a -1",
    "remove a",
    "get_item_position b",
    "get_nth_item 7",
    "child expand",
    "child homogeneous",
    "getters",
];
const PAL_ROWS: [&str; 11] = [
    "set_icon_size",
    "unset_icon_size",
    "set_style",
    "unset_style",
    "set_group_position y 0",
    "set_group_position x -1",
    "get_group_position y",
    "set_exclusive",
    "set_expand",
    "add z",
    "getters",
];
const DEAD_GROUP: &str = "col=0 ell=0 relief=0 label=null lw=null items=- ";
/// GTK's disposed group takes the policy and label writes and packs c; terminal destroy refuses.
const DESTROYED_GROUP_ROWS: [&str; 9] = [
    "set_collapsed",
    "set_ellipsize",
    "set_header_relief",
    "set_label",
    "set_label null",
    "set_label_widget",
    "insert c 0",
    "insert c -1",
    "insert c 9",
];
const DEAD_PAL: &str = "size=2 style=0 groups=- ";
/// GTK's disposed palette takes the policy writes and packs z; terminal destroy refuses.
const DESTROYED_PAL_ROWS: [&str; 5] = [
    "set_icon_size",
    "unset_icon_size",
    "set_style",
    "unset_style",
    "add z",
];

fn named_item(environment: &ToolEnvironment, name: &'static str, log: &Log) -> ToolItem {
    let item = ToolButton::new(environment, None, Some(name)).unwrap();
    named(&item.item().widget(), name, log);
    item.item().clone()
}

fn named(widget: &WidgetState, name: &'static str, log: &Log) {
    widget.set_name(Some(name)).unwrap();
    widget.show().unwrap();
    let sink = log.clone();
    widget
        .connect_child_notify(move |event| sink.push(&format!("c:{name}:{}", event.property)))
        .unwrap();
}

fn ellipsize_code(mode: TextEllipsizeMode) -> i32 {
    match format!("{mode:?}").as_str() {
        "None" => 0,
        "Start" => 1,
        "Middle" => 2,
        _ => 3,
    }
}

fn relief_code(relief: ButtonRelief) -> i32 {
    match relief {
        ButtonRelief::Normal => 0,
        ButtonRelief::Half => 1,
        ButtonRelief::None => 2,
    }
}

fn items(group: &ToolItemGroup) -> String {
    let names: Vec<String> = (0..group.get_n_items())
        .filter_map(|index| group.get_nth_item(index))
        .map(|item| item.widget().get_name().to_string())
        .collect();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn group_state(group: &ToolItemGroup) -> String {
    format!(
        "col={} ell={} relief={} label={} lw={} items={}",
        u32::from(group.get_collapsed()),
        ellipsize_code(group.get_ellipsize()),
        relief_code(group.get_header_relief()),
        group.get_label().unwrap_or_else(|| "null".into()),
        if group.get_label_widget().is_some() {
            "set"
        } else {
            "null"
        },
        items(group)
    )
}

fn group_row(
    environment: &ToolEnvironment,
    g: &ToolItemGroup,
    a: &ToolItem,
    b: &ToolItem,
    name: &str,
    log: &Log,
) -> String {
    let inside = |item: &ToolItem| g.get_item_position(item).is_some();
    match name {
        "set_collapsed" => {
            let _ = g.set_collapsed(true);
            let _ = g.set_collapsed(true);
        }
        "set_ellipsize" => {
            let _ = g.set_ellipsize(TextEllipsizeMode::End);
            let _ = g.set_ellipsize(TextEllipsizeMode::End);
        }
        "set_header_relief" => {
            let _ = g.set_header_relief(ButtonRelief::None);
            let _ = g.set_header_relief(ButtonRelief::None);
        }
        "set_label" => {
            let _ = g.set_label(Some("L"));
            let _ = g.set_label(Some("L"));
        }
        "set_label null" => drop(g.set_label(None)),
        "set_label_widget" => {
            let label = OwnedWidget::new(Label::new("w"));
            let _ = g.set_label_widget(Some(label.clone()));
            let _ = g.set_label_widget(Some(label));
        }
        "insert c 0" | "insert c -1" | "insert c 9" => {
            let position = match name {
                "insert c 0" => 0,
                "insert c -1" => -1,
                _ => 9,
            };
            let _ = g.insert(&named_item(environment, "c", log), position);
        }
        "set_item_position b 0" if inside(b) => drop(g.set_item_position(b, 0)),
        "set_item_position a -1" if inside(a) => drop(g.set_item_position(a, -1)),
        "remove a" if inside(a) => drop(g.remove(a)),
        "get_item_position b" => {
            return g
                .get_item_position(b)
                .map_or_else(|| "orphan".to_owned(), |index| index.to_string());
        }
        "get_nth_item 7" => {
            return (if g.get_nth_item(7).is_some() {
                "item"
            } else {
                "null"
            })
            .to_owned();
        }
        "child expand" if inside(a) => {
            let mut packing = g.get_item_packing(a).unwrap();
            packing.expand = true;
            let _ = g.set_item_packing(a, packing);
            let expand = g.get_item_packing(a).map(|p| p.expand).unwrap_or(false);
            return format!("expand={}", u32::from(expand));
        }
        "child homogeneous" if inside(a) => {
            let before = g.get_item_homogeneous(a).unwrap_or(false);
            let _ = g.set_item_homogeneous(a, false);
            let after = g.get_item_homogeneous(a).unwrap_or(true);
            return format!("homogeneous={}>{}", u32::from(before), u32::from(after));
        }
        _ => {}
    }
    String::new()
}

#[test]
fn tool_item_group_settings_round_trip_and_notify_like_gtk_in_every_phase() {
    group_rows(
        |name| name.starts_with("set_") && !name.starts_with("set_item"),
        "group settings",
    );
}

#[test]
fn tool_item_group_items_positions_and_packing_act_like_gtk_in_every_phase() {
    group_rows(
        |name| !name.starts_with("set_") || name.starts_with("set_item"),
        "group items",
    );
}

fn group_rows(select: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = ToolEnvironment::default();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in GROUP_ROWS {
                if !select(name) {
                    continue;
                }
                let log = Log::default();
                let g = ToolItemGroup::new(Some("g"), &environment).unwrap();
                named(&g.widget(), "g", &log);
                let a = named_item(&environment, "a", &log);
                let b = named_item(&environment, "b", &log);
                g.insert(&a, -1).unwrap();
                g.insert(&b, -1).unwrap();
                let _placed = scene.place(&OwnedWidget::new(g.clone()), phase);
                watch(&g.widget(), &PROPS, &log);
                log.take();
                let extra = group_row(&environment, &g, &a, &b, name, &log);
                let got = format!("{} {extra}|{}", group_state(&g), log.take());
                let gtk = table.want(&format!("group.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed && DESTROYED_GROUP_ROWS.contains(&name) {
                    format!("{DEAD_GROUP}|[]")
                } else {
                    gtk.to_owned()
                };
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

fn pal_state(palette: &ToolPalette) -> String {
    let names: Vec<String> = palette
        .groups()
        .iter()
        .map(|group| group.widget().get_name().to_string())
        .collect();
    format!(
        "size={} style={} groups={}",
        palette.get_icon_size().0,
        palette.get_style() as i32,
        if names.is_empty() {
            "-".to_owned()
        } else {
            names.join(",")
        }
    )
}

/// GTK 3.24.52's set_group_position resets both groups' pos to their own indexes, so it never
/// reorders; HexTk moves the group as documented. Kept apart as an open question.
const NOOP_REORDER_ROWS: [&str; 2] = ["set_group_position y 0", "set_group_position x -1"];

fn palette_rows(names: &'static [&'static str], title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = ToolEnvironment::default();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for &name in names {
                let log = Log::default();
                let palette = ToolPalette::new().unwrap();
                let group = |name: &'static str| {
                    let g = ToolItemGroup::new(Some(name), &environment).unwrap();
                    named(&g.widget(), name, &log);
                    g
                };
                let (x, y) = (group("x"), group("y"));
                palette.add_group(&x).unwrap();
                palette.add_group(&y).unwrap();
                let _placed = scene.place(&OwnedWidget::new(palette.clone()), phase);
                watch(&palette.widget(), &PROPS, &log);
                log.take();
                let inside = palette.get_group_position(&y).is_some();
                let mut extra = String::new();
                match name {
                    "set_icon_size" => {
                        let _ = palette.set_icon_size(IconSize::DIALOG);
                        let _ = palette.set_icon_size(IconSize::DIALOG);
                    }
                    "unset_icon_size" => {
                        let _ = palette.set_icon_size(IconSize::DIALOG);
                        log.take();
                        let _ = palette.unset_icon_size();
                    }
                    "set_style" => {
                        let _ = palette.set_style(ToolbarStyle::Text);
                        let _ = palette.set_style(ToolbarStyle::Text);
                    }
                    "unset_style" => {
                        let _ = palette.set_style(ToolbarStyle::Text);
                        log.take();
                        let _ = palette.unset_style();
                    }
                    "set_group_position y 0" if inside => {
                        let _ = palette.set_group_position(&y, 0);
                    }
                    "set_group_position x -1" if inside => {
                        let _ = palette.set_group_position(&x, -1);
                    }
                    "get_group_position y" => {
                        extra = palette
                            .get_group_position(&y)
                            .map_or_else(|| "orphan".to_owned(), |p| p.to_string());
                    }
                    "set_exclusive" if inside => {
                        let _ = palette.set_exclusive(&x, true);
                        let value = palette.get_exclusive(&x).unwrap_or(false);
                        extra = format!("excl={}", u32::from(value));
                    }
                    "set_expand" if inside => {
                        let _ = palette.set_expand(&x, true);
                        let value = palette.get_expand(&x).unwrap_or(false);
                        extra = format!("expand={}", u32::from(value));
                    }
                    "add z" => drop(palette.add_group(&group("z"))),
                    _ => {}
                }
                let got = format!("{} {extra}|{}", pal_state(&palette), log.take());
                let gtk = table.want(&format!("pal.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed && DESTROYED_PAL_ROWS.contains(&name) {
                    format!("{DEAD_PAL}|[]")
                } else {
                    gtk.to_owned()
                };
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

#[test]
fn tool_palette_members_act_and_notify_like_gtk_in_every_phase() {
    const ROWS: [&str; 9] = [
        "set_icon_size",
        "unset_icon_size",
        "set_style",
        "unset_style",
        "get_group_position y",
        "set_exclusive",
        "set_expand",
        "add z",
        "getters",
    ];
    assert!(
        PAL_ROWS
            .iter()
            .all(|row| ROWS.contains(row) || NOOP_REORDER_ROWS.contains(row))
    );
    palette_rows(&ROWS, "tool palettes");
}

#[test]
#[ignore = "question: GTK 3.24.52 set_group_position never reorders (pos swap bug); HexTk moves"]
fn tool_palette_set_group_position_matches_gtk() {
    palette_rows(&NOOP_REORDER_ROWS, "tool palette group positions");
}

#[test]
fn tool_palette_and_group_guarded_inputs_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ToolEnvironment::default();
        let mut sweep = Sweep::new("palette boundary");
        let log = Log::default();
        let mut row = |key: &str, got: String| {
            let want = table.want(&format!("bound|{key}"));
            sweep.check(key, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let g = ToolItemGroup::new(Some("g"), &environment).unwrap();
        let stranger = ToolButton::new(&environment, None, Some("s")).unwrap();
        row(
            "group get_item_position stranger",
            g.get_item_position(stranger.item())
                .map_or(-1, |p| p as i32)
                .to_string(),
        );
        let drop_item = g.get_drop_item(0, 0).ok().flatten().is_some();
        row(
            "group get_drop_item 0 0",
            (if drop_item { "item" } else { "null" }).to_owned(),
        );
        let n = ToolItemGroup::new(Some("n"), &environment).unwrap();
        row(
            "group new null label",
            group_state(&n).trim_end().to_owned(),
        );
        let palette = ToolPalette::new().unwrap();
        row(
            "palette get_group_position stranger",
            palette
                .get_group_position(&g)
                .map_or(-1, |p| p as i32)
                .to_string(),
        );
        let drop_group = palette.get_drop_group(0, 0).ok().flatten().is_some();
        row(
            "palette get_drop_group 0 0",
            (if drop_group { "group" } else { "null" }).to_owned(),
        );
        row(
            "palette defaults",
            format!("{} drag=0", pal_state(&palette).trim_end()),
        );
        let _ = palette.set_icon_size(IconSize::INVALID);
        row("palette set_icon_size invalid", pal_state(&palette));
        sweep.finish();
    });
}
