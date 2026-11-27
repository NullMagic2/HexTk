//! Module: hex_toolkit.tests.verify_gtk.k05.columns
//! Purpose: Check GtkTreeView column bookkeeping against GTK 3.24: the expander column fallback
//! for list and tree models and hidden columns, and which column operations emit
//! columns-changed.
//! Created: 2026-11-22
//! Architecture: Rows come from probes/columns.out (V/probes/gtk-k05/columns.c); each model kind
//! runs one view through the probe's steps in order with columns "A" "B" "C" (and "D").

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::name_column;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnTreeStore, ColumnType};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/columns.out");

fn title(column: Option<TreeViewColumn>) -> String {
    column.map_or("null".to_owned(), |c| c.get_title())
}

fn steps(kind: &str, model: &ColumnModel) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let view = TreeView::new_with_model(model).unwrap();
    let (a, b, c) = (name_column("A"), name_column("B"), name_column("C"));
    let expander = |rows: &mut Vec<(String, String)>, step: &str, v: &TreeView| {
        rows.push((
            format!("expander|{kind} {step}"),
            title(v.get_expander_column()),
        ));
    };
    expander(&mut rows, "empty", &view);
    let changes = Rc::new(Cell::new(0));
    let sink = changes.clone();
    view.connect_columns_changed(move |_| sink.set(sink.get() + 1));
    let changed = |rows: &mut Vec<(String, String)>, step: &str| {
        rows.push((
            format!("changed|{kind} {step}"),
            changes.replace(0).to_string(),
        ));
    };
    let _ = view.append_column(&a);
    changed(&mut rows, "append");
    let _ = view.append_column(&b);
    let _ = view.append_column(&c);
    changes.set(0);
    expander(&mut rows, "default", &view);
    a.set_visible(false);
    changed(&mut rows, "hide");
    expander(&mut rows, "first hidden", &view);
    a.set_visible(true);
    changes.set(0);
    let _ = view.set_expander_column(Some(&c));
    changed(&mut rows, "set_expander");
    expander(&mut rows, "explicit", &view);
    c.set_visible(false);
    changes.set(0);
    expander(&mut rows, "explicit hidden", &view);
    c.set_visible(true);
    let _ = view.set_expander_column(None);
    changes.set(0);
    expander(&mut rows, "unset", &view);
    let _ = view.move_column_after(&a, Some(&c));
    changed(&mut rows, "move");
    expander(&mut rows, "after move", &view);
    let _ = b.set_title("Bee");
    changed(&mut rows, "title");
    let _ = view.insert_column(&name_column("D"), 0);
    changed(&mut rows, "insert");
    let _ = view.remove_column(&b);
    changed(&mut rows, "remove");
    let _ = view.set_model(None);
    changed(&mut rows, "set_model none");
    expander(&mut rows, "no model", &view);
    rows
}

#[test]
fn tree_view_expander_column_and_columns_changed_follow_gtk_for_lists_and_trees() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("column bookkeeping");
        let list = ColumnListStore::new(&[ColumnType::String]).unwrap();
        let tree = ColumnTreeStore::new(&[ColumnType::String]).unwrap();
        for (kind, model) in [
            ("list", list.model().clone()),
            ("tree", tree.model().clone()),
        ] {
            for (key, got) in steps(kind, &model) {
                let (member, step) = key.split_once('|').unwrap_or((&key, ""));
                sweep.check(member, step, got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}
