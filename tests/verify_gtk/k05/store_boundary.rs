//! Module: hex_toolkit.tests.verify_gtk.k05.store_boundary
//! Purpose: Check the list and tree store inputs GTK guards (iterators of another store, rows
//! of another level, out-of-range columns) and the GValue transforms set_value applies between
//! column types, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Rows come from probes/store_boundary.out (V/probes/gtk-k05/store_boundary.c):
//! a list (string, int, double, bool) "a" "b" "c" and the probes' tree, each row on fresh
//! stores, printing the result, the contents and the row signals.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{ModelLog, contents, iter_at, text, tree_store};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::column_store::{ColumnListStore, ColumnTreeStore, ColumnType, ColumnValue};

const TABLE: &str = include_str!("probes/store_boundary.out");
const NAMES: [&str; 3] = ["a", "b", "c"];
const BAD_COLUMN: usize = 7;
const INSERT_BAD_COLUMN: usize = 5;
/// Rows GTK warns about after a partial change (k04 rule: HexTk refuses before any change): a
/// value array naming a column past the schema still set the valid cells or inserted the row.
const WARNED_ROWS: [(&str, &str); 2] = [
    ("set_valuesv bad column", "ok|a,b,c|[]"),
    ("insert_with_valuesv bad column", "ok|a,b,c|[]"),
];
/// Rows where GTK silently applies an invalid permutation (questions, the ignored test).
const PERMUTATION_ROWS: [&str; 1] = ["reorder bad"];

fn list() -> ColumnListStore {
    let types = [
        ColumnType::String,
        ColumnType::I32,
        ColumnType::F64,
        ColumnType::Bool,
    ];
    let store = ColumnListStore::new(&types).unwrap();
    for (index, name) in NAMES.iter().enumerate() {
        store
            .insert_with_values(
                -1,
                &[
                    (0, text(name)),
                    (1, ColumnValue::I32(index as i32)),
                    (2, ColumnValue::F64(0.5)),
                    (3, ColumnValue::Bool(false)),
                ],
            )
            .unwrap();
    }
    store
}

fn cell(store: &ColumnListStore, column: usize) -> String {
    match store.get_value(&iter_at(store.model(), "1"), column) {
        Ok(ColumnValue::String(value)) => value.unwrap_or_else(|| "null".to_owned()),
        Ok(ColumnValue::I32(value)) => value.to_string(),
        Ok(ColumnValue::F64(value)) => format!("{value:.3}"),
        Ok(ColumnValue::Bool(value)) => value.to_string(),
        _ => "other".to_owned(),
    }
}

fn transform(store: &ColumnListStore, column: usize, value: ColumnValue) -> String {
    let _ = store.set_value(&iter_at(store.model(), "1"), column, value);
    cell(store, column)
}

type ListMember = fn(&ColumnListStore, &ColumnListStore) -> String;
type TreeMember = fn(&ColumnTreeStore, &ColumnTreeStore) -> String;

fn list_members() -> Vec<(&'static str, ListMember)> {
    vec![
        ("iter_is_valid foreign", |s, other| {
            u8::from(s.iter_is_valid(&iter_at(other.model(), "1"))).to_string()
        }),
        ("reorder bad", |s, _| {
            let _ = s.reorder(&[0, 0, 1]);
            "ok".to_owned()
        }),
        ("set_valuesv bad column", |s, _| {
            let values = [(0, text("q")), (BAD_COLUMN, ColumnValue::I32(1))];
            let _ = s.set_valuesv(&iter_at(s.model(), "1"), &values);
            "ok".to_owned()
        }),
        ("insert_with_valuesv bad column", |s, _| {
            let _ = s.insert_with_valuesv(0, &[INSERT_BAD_COLUMN], &[text("q")]);
            "ok".to_owned()
        }),
        ("int to string", |s, _| transform(s, 0, ColumnValue::I32(5))),
        ("string to int", |s, _| transform(s, 1, text("7"))),
        ("double to int", |s, _| {
            transform(s, 1, ColumnValue::F64(2.75))
        }),
        ("bool to int", |s, _| {
            transform(s, 1, ColumnValue::Bool(true))
        }),
        ("int to bool", |s, _| transform(s, 3, ColumnValue::I32(3))),
        ("int to double", |s, _| transform(s, 2, ColumnValue::I32(4))),
        ("double to string", |s, _| {
            transform(s, 0, ColumnValue::F64(1.5))
        }),
        ("bool to string", |s, _| {
            transform(s, 0, ColumnValue::Bool(true))
        }),
        ("negative to bool", |s, _| {
            transform(s, 3, ColumnValue::I32(-1))
        }),
        ("null string", |s, _| {
            transform(s, 0, ColumnValue::String(None))
        }),
    ]
}

fn tree_members() -> Vec<(&'static str, TreeMember)> {
    vec![
        ("iter_is_valid foreign", |s, other| {
            u8::from(s.iter_is_valid(&iter_at(other.model(), "0:1"))).to_string()
        }),
        ("reorder bad", |s, _| {
            let _ = s.reorder(Some(&iter_at(s.model(), "0")), &[1, 1]);
            "ok".to_owned()
        }),
        ("move_before other parent", |s, _| {
            let _ = s.move_before(&iter_at(s.model(), "0:0"), Some(&iter_at(s.model(), "1")));
            "ok".to_owned()
        }),
        ("swap other parent", |s, _| {
            let _ = s.swap(&iter_at(s.model(), "0:0"), &iter_at(s.model(), "1"));
            "ok".to_owned()
        }),
        ("insert_before wrong parent", |s, _| {
            let parent = iter_at(s.model(), "1");
            let _ = s.insert_before(Some(&parent), Some(&iter_at(s.model(), "0:0")));
            "ok".to_owned()
        }),
        ("is_ancestor self", |s, _| {
            let a = iter_at(s.model(), "0");
            u8::from(s.is_ancestor(&a, &a).unwrap_or(false)).to_string()
        }),
    ]
}

fn sweep(title: &'static str, selected: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new(title);
        for (name, run) in list_members().into_iter().filter(|(n, _)| selected(n)) {
            let (store, other) = (list(), list());
            let log = ModelLog::watch(store.model());
            let result = run(&store, &other);
            let got = format!("{result}|{}|{}", contents(store.model()), log.take());
            let mut want = table.want(&format!("list|{name}"));
            if let Some((_, row)) = WARNED_ROWS.iter().find(|(m, _)| *m == name) {
                want = row;
            }
            sweep.check(name, "list", got.as_str(), want);
        }
        for (name, run) in tree_members().into_iter().filter(|(n, _)| selected(n)) {
            let (store, other) = (tree_store(), tree_store());
            let log = ModelLog::watch(store.model());
            let result = run(&store, &other);
            let got = format!("{result}|{}|{}", contents(store.model()), log.take());
            sweep.check(
                name,
                "tree",
                got.as_str(),
                table.want(&format!("tree|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn stores_refuse_foreign_iterators_and_other_levels_like_gtk() {
    sweep("store boundary", |name| {
        !PERMUTATION_ROWS.contains(&name) && !name.contains(" to ") && name != "null string"
    });
}

#[test]
fn list_store_set_value_transforms_column_types_like_gtk() {
    sweep("store transforms", |name| {
        name.contains(" to ") || name == "null string"
    });
}

#[test]
#[ignore = "question: GTK's list and tree store reorder apply a permutation with repeated \
            indices without a warning (garbled rows or a bare rows-reordered), HexTk refuses it \
            with InvalidPermutation"]
fn stores_apply_invalid_permutations_like_gtk() {
    sweep("store permutations", |name| {
        PERMUTATION_ROWS.contains(&name)
    });
}
