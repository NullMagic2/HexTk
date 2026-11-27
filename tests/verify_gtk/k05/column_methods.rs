//! Module: hex_toolkit.tests.verify_gtk.k05.column_methods
//! Purpose: Sweep the GtkTreeViewColumn methods (cell packing, attributes, cell data functions,
//! cell queries, button, tree view, clicked and its sort toggle) for a column alone, in a
//! mapped view and orphaned by its view's destroy, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh "Name" column holding renderer R (text from column 0)
//! over the probes' list (probes/column_methods.out from V/probes/gtk-k05/column_methods.c) and
//! prints the result then the column's changed names.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_column_props::ColumnNotes;
use crate::gtk_k05_support::{list_store, text_renderer};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{CellRenderer, CellValue};
use hex_toolkit::column_store::{ColumnIter, ColumnModel};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/column_methods.out");
const KEY_FIELDS: usize = 2;
const STATES: [&str; 3] = ["alone", "viewed", "orphaned"];

struct Subject {
    column: TreeViewColumn,
    renderer: CellRenderer,
    model: ColumnModel,
    clicks: Rc<Cell<u32>>,
    calls: Rc<Cell<u32>>,
}

impl Subject {
    fn cells(&self) -> usize {
        self.column.layout().get_cells().len()
    }

    fn row(&self, text: &str) -> ColumnIter {
        let mut iter = ColumnIter::invalid();
        assert!(self.model.get_iter_from_string(&mut iter, text).unwrap());
        iter
    }

    fn fill(&self, text: &str) {
        let iter = self.row(text);
        let _ = self
            .column
            .cell_set_cell_data(&self.model, &iter, false, false);
    }

    fn text(&self) -> String {
        match self.renderer.get_property("text") {
            Ok(CellValue::String(Some(text))) => text,
            _ => "null".to_owned(),
        }
    }
}

type Member = fn(&Subject, &ColumnNotes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("pack_start", |s, _| {
            let _ = s.column.pack_start(&text_renderer(), true);
            s.cells().to_string()
        }),
        ("pack_end", |s, _| {
            let _ = s.column.pack_end(&text_renderer(), false);
            s.cells().to_string()
        }),
        ("clear", |s, _| {
            let _ = s.column.clear();
            s.cells().to_string()
        }),
        ("cell_set_cell_data", |s, _| {
            s.fill("1");
            s.text()
        }),
        ("add_attribute", |s, _| {
            let _ = s.column.add_attribute(&s.renderer, "visible", 1);
            s.fill("0");
            let visible = matches!(
                s.renderer.get_property("visible"),
                Ok(CellValue::Bool(true))
            );
            format!("{} {}", s.text(), u8::from(visible))
        }),
        ("clear_attributes", |s, _| {
            let _ = s.column.clear_attributes(&s.renderer);
            s.fill("1");
            s.text()
        }),
        ("set_attributes", |s, _| {
            let _ = s.column.set_attributes(&s.renderer, &[("text", 0)]);
            s.fill("2");
            s.text()
        }),
        ("set_cell_data_func", |s, _| {
            s.calls.set(0);
            let calls = s.calls.clone();
            let function: Rc<dyn Fn(&_, &_, &_, &_)> =
                Rc::new(move |_, _, _, _| calls.set(calls.get() + 1));
            let _ = s.column.set_cell_data_func(&s.renderer, Some(function));
            s.fill("1");
            format!("{} {}", s.calls.get(), s.text())
        }),
        ("set_cell_data_func unset", |s, _| {
            let calls = s.calls.clone();
            let function: Rc<dyn Fn(&_, &_, &_, &_)> =
                Rc::new(move |_, _, _, _| calls.set(calls.get() + 1));
            let _ = s.column.set_cell_data_func(&s.renderer, Some(function));
            let _ = s.column.set_cell_data_func(&s.renderer, None);
            s.calls.set(0);
            s.fill("1");
            format!("{} {}", s.calls.get(), s.text())
        }),
        ("cell_is_visible", |s, _| {
            let before = s.column.cell_is_visible();
            let _ = s.renderer.set_property("visible", CellValue::Bool(false));
            format!(
                "{} {}",
                u8::from(before),
                u8::from(s.column.cell_is_visible())
            )
        }),
        ("cell_get_position", |s, _| {
            let found = matches!(s.column.cell_get_position(&s.renderer), Ok(Some(_)));
            u8::from(found).to_string()
        }),
        ("cell_get_position foreign", |s, _| {
            let found = matches!(s.column.cell_get_position(&text_renderer()), Ok(Some(_)));
            u8::from(found).to_string()
        }),
        ("get_button", |s, _| {
            let _ = s.column.get_button();
            "object".to_owned()
        }),
        ("get_tree_view", |s, _| {
            if s.column.get_tree_view().is_some() {
                "view"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("clicked", |s, notes| {
            s.clicks.set(0);
            let _ = s.column.clicked();
            s.column.set_clickable(true);
            notes.take();
            let _ = s.column.clicked();
            s.clicks.get().to_string()
        }),
        ("clicked sort", |s, notes| {
            let _ = s.column.set_sort_column_id(0);
            notes.take();
            s.clicks.set(0);
            let _ = s.column.clicked();
            let order = match s.column.get_sort_order() {
                TreeSortOrder::Ascending => 0,
                TreeSortOrder::Descending => 1,
            };
            format!(
                "{} {order} {}",
                u8::from(s.column.get_sort_indicator()),
                s.clicks.get()
            )
        }),
        ("queue_resize", |s, _| {
            let _ = s.column.queue_resize();
            s.cells().to_string()
        }),
        ("get_x_offset", |s, _| s.column.get_x_offset().to_string()),
        ("focus_cell", |s, _| {
            let _ = s.column.focus_cell(&s.renderer);
            s.cells().to_string()
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let renderer = text_renderer();
                let column =
                    TreeViewColumn::new_with_attributes("Name", &renderer, &[("text", 0)]).unwrap();
                let clicks = Rc::new(Cell::new(0));
                let counter = clicks.clone();
                column.connect_clicked(move |_| counter.set(counter.get() + 1));
                let store = list_store(3);
                let model = store.model().clone();
                let mut _placed = None;
                if state != "alone" {
                    let view = TreeView::new_with_model(&model).unwrap();
                    view.append_column(&column).unwrap();
                    let phase = if state == "viewed" {
                        Phase::Mapped
                    } else {
                        Phase::Destroyed
                    };
                    _placed = Some(scene.place(&OwnedWidget::new(view), phase));
                }
                let notes = ColumnNotes::watch(&column);
                let subject = Subject {
                    column,
                    renderer,
                    model,
                    clicks,
                    calls: Rc::new(Cell::new(0)),
                };
                let result = run(&subject, &notes);
                let got = format!("{result}|{}", notes.take());
                sweep.check(
                    name,
                    state,
                    got.as_str(),
                    table.want(&format!("{state}|{name}")),
                );
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_column_cell_packing_and_attribute_members_act_like_gtk_alone_viewed_and_orphaned() {
    sweep_members(
        "column cells",
        &[
            "pack_start",
            "pack_end",
            "clear",
            "cell_set_cell_data",
            "add_attribute",
            "clear_attributes",
            "set_attributes",
            "set_cell_data_func",
            "set_cell_data_func unset",
        ],
    );
}

#[test]
fn tree_column_query_and_click_members_act_like_gtk_alone_viewed_and_orphaned() {
    sweep_members(
        "column queries and clicks",
        &[
            "cell_is_visible",
            "cell_get_position",
            "cell_get_position foreign",
            "get_button",
            "get_tree_view",
            "clicked",
            "clicked sort",
            "queue_resize",
            "get_x_offset",
            "focus_cell",
        ],
    );
}
