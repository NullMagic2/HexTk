//! Module: hex_toolkit.tests.verify_gtk.k06.cell_layout
//! Purpose: Sweep GtkCellLayout on each implementor (cell area box, tree view column, combo
//! box, cell view), live and after its owner's destroy: packing order, a cell packed twice,
//! reorder in range, past the end and of a foreign cell, attributes, clear and packing after
//! clear, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/cell_layout.out (V/probes/gtk-k06/cell_layout.c; GTK's destroyed rows
//! ran each in its own process). Cells: a text, b toggle, c pixbuf, f foreign. Attribute
//! columns read through the layout's area; -9 means the area does not hold the cell.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{CellAreaBox, CellView};
use hex_toolkit::cell_renderer::{
    CellAttribute, CellLayout, CellRenderer, CellRendererPixbuf, CellRendererText,
    CellRendererToggle,
};
use hex_toolkit::combo_box::ComboBox;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/cell_layout.out");
const KEY_FIELDS: usize = 3;
const NOT_HELD: i64 = -9;

struct Cells {
    a: CellRenderer,
    b: CellRenderer,
    c: CellRenderer,
    f: CellRenderer,
}

impl Cells {
    fn new() -> Self {
        Self {
            a: CellRendererText::new().renderer(),
            b: CellRendererToggle::new().renderer(),
            c: CellRendererPixbuf::new().renderer(),
            f: CellRendererText::new().renderer(),
        }
    }

    fn name(&self, renderer: &CellRenderer) -> &'static str {
        let id = renderer.id();
        [
            (&self.a, "a"),
            (&self.b, "b"),
            (&self.c, "c"),
            (&self.f, "f"),
        ]
        .into_iter()
        .find(|(cell, _)| cell.id() == id)
        .map_or("?", |(_, name)| name)
    }

    fn list(&self, layout: &CellLayout) -> String {
        let names: Vec<&str> = layout
            .get_cells()
            .iter()
            .map(|cell| self.name(cell))
            .collect();
        if names.is_empty() {
            "-".to_owned()
        } else {
            names.join(" ")
        }
    }
}

fn column_of(layout: &CellLayout, renderer: &CellRenderer, property: &str) -> i64 {
    match layout.get_area() {
        Some(area) if area.has_renderer(renderer) => area
            .attribute_get_column(renderer, property)
            .ok()
            .flatten()
            .map_or(-1, |column| column as i64),
        _ => NOT_HELD,
    }
}

/// The host's layout in its state; the returned guards keep the scene windows alive.
fn layout_of(scene: &Scene, host: &str, state: &str) -> (CellLayout, Vec<Box<dyn std::any::Any>>) {
    let destroyed = state == "destroyed";
    let phase = Phase::Destroyed;
    let mut keep: Vec<Box<dyn std::any::Any>> = Vec::new();
    let layout = match host {
        "area" => {
            let area = CellAreaBox::new().unwrap().area();
            keep.push(Box::new(area.clone()));
            area.layout()
        }
        "column" => {
            let column = TreeViewColumn::new().unwrap();
            if destroyed {
                let view = TreeView::new().unwrap();
                view.append_column(&column).unwrap();
                let placed: Placed = scene.place(&OwnedWidget::new(view), phase);
                keep.push(Box::new(placed));
            }
            keep.push(Box::new(column.clone()));
            column.layout()
        }
        "combo" => {
            let combo = ComboBox::new().unwrap();
            if destroyed {
                keep.push(Box::new(
                    scene.place(&OwnedWidget::new(combo.clone()), phase),
                ));
            }
            keep.push(Box::new(combo.clone()));
            combo.cell_layout()
        }
        _ => {
            let view = CellView::new().unwrap();
            if destroyed {
                keep.push(Box::new(
                    scene.place(&OwnedWidget::new(view.clone()), phase),
                ));
            }
            keep.push(Box::new(view.clone()));
            view.area().layout()
        }
    };
    (layout, keep)
}

fn steps(layout: &CellLayout, cells: &Cells) -> Vec<(&'static str, String)> {
    let mut rows = vec![("initial", cells.list(layout))];
    let area = if layout.get_area().is_some() {
        "object"
    } else {
        "null"
    };
    rows.push(("area", area.to_owned()));
    let _ = layout.pack_start(&cells.a, true);
    let _ = layout.pack_end(&cells.b, false);
    let _ = layout.pack_start(&cells.c, false);
    rows.push(("packed", cells.list(layout)));
    let _ = layout.pack_start(&cells.a, false);
    rows.push(("pack again", cells.list(layout)));
    for (step, cell, position) in [
        ("reorder c 0", &cells.c, 0),
        ("reorder a 99", &cells.a, 99),
        ("reorder foreign", &cells.f, 0),
    ] {
        let _ = layout.reorder(cell, position);
        rows.push((step, cells.list(layout)));
    }
    let _ = layout.add_attribute(&cells.a, "text", 0);
    rows.push((
        "add_attribute",
        column_of(layout, &cells.a, "text").to_string(),
    ));
    let attributes = [("visible", 1), ("sensitive", 2)].map(|(property, column)| CellAttribute {
        property: property.to_owned(),
        column,
    });
    let _ = layout.set_attributes(&cells.a, &attributes);
    let value = format!(
        "{},{},{}",
        column_of(layout, &cells.a, "text"),
        column_of(layout, &cells.a, "visible"),
        column_of(layout, &cells.a, "sensitive")
    );
    rows.push(("set_attributes", value));
    let _ = layout.clear_attributes(&cells.a);
    let value = format!(
        "{},{}",
        column_of(layout, &cells.a, "visible"),
        column_of(layout, &cells.a, "sensitive")
    );
    rows.push(("clear_attributes", value));
    let _ = layout.clear();
    rows.push(("clear", cells.list(layout)));
    let _ = layout.pack_start(&cells.f, true);
    rows.push(("pack after clear", cells.list(layout)));
    rows
}

fn sweep_hosts(title: &'static str, hosts: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for host in hosts {
            for state in ["live", "destroyed"] {
                if *host == "area" && state == "destroyed" {
                    continue;
                }
                let cells = Cells::new();
                let (layout, _keep) = layout_of(&scene, host, state);
                for (step, got) in steps(&layout, &cells) {
                    let want = table.want(&format!("{host}|{state}|{step}"));
                    sweep.check(&format!("{host} {step}"), state, got.as_str(), want);
                }
            }
        }
        sweep.finish();
    });
}

#[test]
fn cell_area_and_tree_column_layouts_pack_reorder_and_clear_like_gtk() {
    sweep_hosts("area and column layouts", &["area", "column"]);
}

#[test]
fn combo_box_and_cell_view_layouts_pack_reorder_and_clear_like_gtk() {
    sweep_hosts("combo and view layouts", &["combo", "view"]);
}
