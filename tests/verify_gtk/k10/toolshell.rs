//! Module: hex_toolkit.tests.verify_gtk.k10.toolshell
//! Purpose: Prove what a tool item reads from its GtkToolShell (orientation, style, icon size,
//! relief, text orientation, alignment, ellipsize, text size group) with no shell, in toolbars
//! and in a tool item group alone and inside a palette, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/toolshell.out (V/probes/gtk-k10/toolshell.c). HexTk's
//! ToolPalette has no orientation setter (GtkOrientable), so the probe's last row (a horizontal
//! palette) has no twin here and is reported as missing API.

use crate::fixture::on_scenario_stack;
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::tool_item::{
    ToolButton, ToolEnvironment, ToolItem, ToolItemGroup, ToolPalette, Toolbar, ToolbarStyle,
};
use hex_toolkit::widget::ButtonRelief;

const TABLE: &str = include_str!("probes/toolshell.out");

fn query(item: &ToolItem) -> String {
    let relief = match item.get_relief_style() {
        ButtonRelief::Normal => 0,
        ButtonRelief::Half => 1,
        ButtonRelief::None => 2,
    };
    let ellipsize = match format!("{:?}", item.get_ellipsize_mode()).as_str() {
        "None" => 0,
        "Start" => 1,
        "Middle" => 2,
        _ => 3,
    };
    format!(
        "orient={} style={} size={} relief={relief} torient={} align={:.2} ell={ellipsize} \
         group={}",
        item.get_orientation() as i32,
        item.get_toolbar_style() as i32,
        item.get_icon_size().0,
        item.get_text_orientation() as i32,
        item.get_text_alignment(),
        if item.get_text_size_group().is_some() {
            "set"
        } else {
            "null"
        }
    )
}

#[test]
fn tool_items_read_their_shell_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool shells");
        let mut row = |key: &str, got: String| {
            sweep.check(
                key,
                "shell",
                got.as_str(),
                table.want(&format!("shell|{key}")),
            );
        };
        let environment = ToolEnvironment::default();
        let free = ToolButton::new(&environment, None, Some("f")).unwrap();
        row("none default", query(free.item()));
        let bar = Toolbar::new(&environment);
        let a = ToolButton::new(&environment, None, Some("a")).unwrap();
        bar.insert(a.item(), -1).unwrap();
        row("toolbar default", query(a.item()));
        bar.set_style(ToolbarStyle::Icons).unwrap();
        bar.set_icon_size(IconSize::MENU).unwrap();
        row("toolbar icons menu", query(a.item()));
        bar.set_orientation(BoxOrientation::Vertical).unwrap();
        row("toolbar vertical", query(a.item()));
        let group = ToolItemGroup::new(Some("g"), &environment).unwrap();
        let b = ToolButton::new(&environment, None, Some("b")).unwrap();
        group.insert(b.item(), -1).unwrap();
        row("group default", query(b.item()));
        group.set_ellipsize(TextEllipsizeMode::Middle).unwrap();
        row("group ellipsize middle", query(b.item()));
        let palette = ToolPalette::new().unwrap();
        palette.add_group(&group).unwrap();
        row("group in palette", query(b.item()));
        palette.set_style(ToolbarStyle::Both).unwrap();
        palette.set_icon_size(IconSize::DRAG_AND_DROP).unwrap();
        row("group palette both dnd", query(b.item()));
        sweep.finish();
    });
}
