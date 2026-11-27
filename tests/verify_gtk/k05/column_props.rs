//! Module: hex_toolkit.tests.verify_gtk.k05.column_props
//! Purpose: Sweep the GtkTreeViewColumn properties (default, round trip, notify on a change and
//! on an equal write), the writes their paramspecs refuse and the direct width, sort and title
//! setters, for a column alone, in a mapped view and orphaned by its view's destroy.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh "Name" column (probes/column_props.out from
//! V/probes/gtk-k05/column_props.c); notifications come from the column's changed signal,
//! printed under GTK's property names.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{list_store, name_column};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::{
    TreeColumnProperty as P, TreeColumnSizing, TreeColumnValue as V, TreeViewColumn,
};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/column_props.out");
const KEY_FIELDS: usize = 2;
const STATES: [&str; 3] = ["alone", "viewed", "orphaned"];

pub fn property_name(property: P) -> &'static str {
    match property {
        P::Alignment => "alignment",
        P::Clickable => "clickable",
        P::Expand => "expand",
        P::FixedWidth => "fixed-width",
        P::MaxWidth => "max-width",
        P::MinWidth => "min-width",
        P::Reorderable => "reorderable",
        P::Resizable => "resizable",
        P::Sizing => "sizing",
        P::SortColumnId => "sort-column-id",
        P::SortIndicator => "sort-indicator",
        P::SortOrder => "sort-order",
        P::Spacing => "spacing",
        P::Title => "title",
        P::Visible => "visible",
        P::Widget => "widget",
        P::Width => "width",
        P::XOffset => "x-offset",
        P::CellArea => "cell-area",
    }
}

fn show(value: V) -> String {
    match value {
        V::Bool(value) => value.to_string(),
        V::I32(value) => value.to_string(),
        V::F32(value) => format!("{value:.3}"),
        V::String(value) => value,
        V::NullableString(value) => value.unwrap_or_else(|| "null".to_owned()),
        V::Sizing(sizing) => match sizing {
            TreeColumnSizing::GrowOnly => "grow-only",
            TreeColumnSizing::Autosize => "autosize",
            TreeColumnSizing::Fixed => "fixed",
        }
        .to_owned(),
        V::SortOrder(order) => match order {
            TreeSortOrder::Ascending => "ascending",
            TreeSortOrder::Descending => "descending",
        }
        .to_owned(),
        V::Widget(widget) => if widget.is_some() { "object" } else { "null" }.to_owned(),
        V::CellArea(_) => "object".to_owned(),
    }
}

fn sample(property: P, label: &OwnedWidget) -> V {
    match property {
        P::Alignment => V::F32(0.5),
        P::FixedWidth => V::I32(40),
        P::MaxWidth => V::I32(90),
        P::MinWidth => V::I32(20),
        P::Sizing => V::Sizing(TreeColumnSizing::Fixed),
        P::SortColumnId => V::I32(1),
        P::SortOrder => V::SortOrder(TreeSortOrder::Descending),
        P::Spacing => V::I32(3),
        P::Title => V::String("T".to_owned()),
        P::Widget => V::Widget(Some(label.clone())),
        P::Visible => V::Bool(false),
        _ => V::Bool(true),
    }
}

/// Column changed names in emission order, taken in batches like the probes' notify lists.
pub struct ColumnNotes(Rc<RefCell<Vec<&'static str>>>);

impl ColumnNotes {
    pub fn watch(column: &TreeViewColumn) -> Self {
        let names = Rc::new(RefCell::new(Vec::new()));
        let sink = names.clone();
        column.connect_changed(move |property| sink.borrow_mut().push(property_name(*property)));
        Self(names)
    }

    pub fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

/// The column in its state: alone, appended to a view over the probes' list and mapped, or
/// appended, mapped and orphaned by the view's destroy.
pub fn placed_column(scene: &Scene, state: &str) -> (TreeViewColumn, Option<Placed>) {
    let column = name_column("Name");
    if state == "alone" {
        return (column, None);
    }
    let view = TreeView::new_with_model(list_store(1).model()).unwrap();
    view.append_column(&column).unwrap();
    let phase = if state == "viewed" {
        Phase::Mapped
    } else {
        Phase::Destroyed
    };
    let placed = scene.place(&OwnedWidget::new(view), phase);
    (column, Some(placed))
}

fn sweep_properties(title: &'static str, properties: &'static [P]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for property in properties {
                let (column, _placed) = placed_column(&scene, state);
                let label = OwnedWidget::new(Label::new("L"));
                let default = show(column.get_property(*property));
                let notes = ColumnNotes::watch(&column);
                let _ = column.set_property(*property, sample(*property, &label));
                let after = show(column.get_property(*property));
                let first = notes.take();
                let _ = column.set_property(*property, sample(*property, &label));
                let got = format!("{default}|{after}|{first}|{}", notes.take());
                let name = property_name(*property);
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
fn tree_column_layout_properties_round_trip_and_notify_like_gtk_alone_viewed_and_orphaned() {
    sweep_properties(
        "column layout properties",
        &[
            P::Alignment,
            P::Expand,
            P::FixedWidth,
            P::MaxWidth,
            P::MinWidth,
            P::Sizing,
            P::Spacing,
            P::Visible,
        ],
    );
}

#[test]
fn tree_column_header_properties_round_trip_and_notify_like_gtk_alone_viewed_and_orphaned() {
    sweep_properties(
        "column header properties",
        &[
            P::Clickable,
            P::Reorderable,
            P::Resizable,
            P::SortColumnId,
            P::SortIndicator,
            P::SortOrder,
            P::Title,
            P::Widget,
        ],
    );
}

#[test]
fn tree_column_out_of_range_writes_are_refused_like_gtk_alone_viewed_and_orphaned() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("column refused writes");
        let refused = [
            (P::MinWidth, V::I32(-2)),
            (P::MaxWidth, V::I32(-2)),
            (P::FixedWidth, V::I32(-2)),
            (P::Spacing, V::I32(-1)),
            (P::SortColumnId, V::I32(-2)),
            (P::Alignment, V::F32(1.5)),
        ];
        for state in STATES {
            for (property, value) in refused.clone() {
                let (column, _placed) = placed_column(&scene, state);
                let notes = ColumnNotes::watch(&column);
                let error = column.set_property(property, value).is_err();
                let name = property_name(property);
                let got = format!("{}|{}", show(column.get_property(property)), notes.take());
                let key = format!("{state}|bad:{name}");
                sweep.check(name, state, got.as_str(), table.want(&key));
                sweep.check(name, "typed refusal", error, true);
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_column_direct_width_sort_and_title_setters_act_like_gtk_alone_viewed_and_orphaned() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("column direct setters");
        for state in STATES {
            let (column, _placed) = placed_column(&scene, state);
            let notes = ColumnNotes::watch(&column);
            let widths =
                |c: &TreeViewColumn| format!("{} {}", c.get_min_width(), c.get_max_width());
            let sort = |c: &TreeViewColumn| {
                format!("{} {}", c.get_sort_column_id(), u8::from(c.get_clickable()))
            };
            let _ = column.set_max_width(50);
            notes.take();
            let mut rows = Vec::new();
            let _ = column.set_min_width(80);
            rows.push(("min above max", widths(&column), notes.take()));
            let _ = column.set_max_width(30);
            rows.push(("max below min", widths(&column), notes.take()));
            let _ = column.set_fixed_width(-1);
            let fixed = column.get_fixed_width().to_string();
            rows.push(("fixed width -1", fixed, notes.take()));
            let _ = column.set_fixed_width(0);
            let fixed = column.get_fixed_width().to_string();
            rows.push(("fixed width 0", fixed, notes.take()));
            let _ = column.set_sort_column_id(0);
            rows.push(("sort column id", sort(&column), notes.take()));
            let _ = column.set_sort_column_id(-1);
            rows.push(("sort column unset", sort(&column), notes.take()));
            let _ = column.set_title_value(None);
            let title = column
                .get_title_value()
                .unwrap_or_else(|| "null".to_owned());
            rows.push(("title null", title, notes.take()));
            for (member, result, names) in rows {
                let got = format!("{result}|{names}");
                sweep.check(
                    member,
                    state,
                    got.as_str(),
                    table.want(&format!("{state}|{member}")),
                );
            }
        }
        sweep.finish();
    });
}
