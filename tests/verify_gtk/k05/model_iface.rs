//! Module: hex_toolkit.tests.verify_gtk.k05.model_iface
//! Purpose: Sweep the GtkTreeModel interface (flags, column types, iterator lookup and walking,
//! values, foreach and the row signal emitters) on a list and a tree store against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh probe store (probes/model_iface.out from
//! V/probes/gtk-k05/model_iface.c) and prints the result then the row signals. GTK's negative
//! iter_nth_child index has no HexTk form (the index is unsigned), so that row is not swept.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{ModelLog, iter_at, iter_path, list_store, name_at, path, tree_store};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::column_store::{ColumnIter, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::tree_path::TreePath;

const TABLE: &str = include_str!("probes/model_iface.out");
const KEY_FIELDS: usize = 2;
const LOOKUPS: [&str; 6] = ["0:1:0", "", "a", "-1", "0:", "1:0"];
const FOREACH_STOP_LENGTH: usize = 3;

fn type_name(model: &ColumnModel, column: usize) -> &'static str {
    match model.get_column_type(column) {
        Ok(ColumnType::String) => "gchararray",
        Ok(ColumnType::I32) => "gint",
        Ok(_) => "other",
        Err(_) => "invalid",
    }
}

fn found(model: &ColumnModel, ok: bool, iter: &ColumnIter) -> String {
    if ok {
        iter_path(model, iter)
    } else {
        "null".to_owned()
    }
}

fn bit(value: Result<bool, impl std::fmt::Debug>) -> u8 {
    u8::from(value.unwrap_or(false))
}

fn visited(model: &ColumnModel, stop: bool) -> String {
    let mut paths: Vec<String> = Vec::new();
    let _ = model.foreach(|_, path, _| {
        paths.push(path.to_path_string().unwrap_or_default());
        stop && paths.join(",").len() >= FOREACH_STOP_LENGTH
    });
    paths.join(",")
}

type Member = fn(&ColumnModel) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("get_flags", |m| format!("0x{:x}", m.get_flags())),
        ("columns", |m| {
            format!(
                "{} {} {}",
                m.get_n_columns(),
                type_name(m, 0),
                type_name(m, 1)
            )
        }),
        ("get_iter", |m| {
            let mut iter = ColumnIter::invalid();
            let ok = m.get_iter(&mut iter, &path("0:1")).unwrap_or(false);
            let name = if ok {
                name_at(m, &iter)
            } else {
                "null".to_owned()
            };
            format!("{} {name}", u8::from(ok))
        }),
        ("get_iter far", |m| {
            bit(m.get_iter(&mut ColumnIter::invalid(), &path("9"))).to_string()
        }),
        ("get_iter deep", |m| {
            bit(m.get_iter(&mut ColumnIter::invalid(), &path("1:0"))).to_string()
        }),
        ("get_iter_first", |m| {
            let mut iter = ColumnIter::invalid();
            let ok = m.get_iter_first(&mut iter).unwrap_or(false);
            let name = if ok {
                name_at(m, &iter)
            } else {
                "null".to_owned()
            };
            format!("{} {name}", u8::from(ok))
        }),
        ("get_iter_from_string", |m| {
            LOOKUPS
                .iter()
                .map(|text| {
                    bit(m.get_iter_from_string(&mut ColumnIter::invalid(), text)).to_string()
                })
                .collect::<Vec<_>>()
                .join(" ")
        }),
        ("get_path", |m| {
            let iter = iter_at(m, "1");
            let path = m
                .get_path(&iter)
                .ok()
                .and_then(|path| path.to_path_string())
                .unwrap_or_default();
            format!("{path} {}", iter_path(m, &iter))
        }),
        ("get_value", |m| {
            let iter = iter_at(m, "0");
            let number = match m.get_value(&iter, 1) {
                Ok(ColumnValue::I32(number)) => number.to_string(),
                _ => "null".to_owned(),
            };
            format!("{} {number}", name_at(m, &iter))
        }),
        ("iter_next", |m| {
            let mut iter = iter_at(m, "0");
            let ok = m.iter_next(&mut iter).unwrap_or(false);
            let mut last = iter_at(m, "1");
            let again = bit(m.iter_next(&mut last));
            format!("{} {} {again}", u8::from(ok), found(m, ok, &iter))
        }),
        ("iter_previous", |m| {
            let mut iter = iter_at(m, "1");
            let ok = m.iter_previous(&mut iter).unwrap_or(false);
            let mut first = iter_at(m, "0");
            let again = bit(m.iter_previous(&mut first));
            format!("{} {} {again}", u8::from(ok), found(m, ok, &iter))
        }),
        ("iter_children", |m| {
            let mut child = ColumnIter::invalid();
            let a = m
                .iter_children(&mut child, Some(&iter_at(m, "0")))
                .unwrap_or(false);
            let first = found(m, a, &child);
            let b = bit(m.iter_children(&mut child, Some(&iter_at(m, "1"))));
            let mut top = ColumnIter::invalid();
            let d = m.iter_children(&mut top, None).unwrap_or(false);
            format!(
                "{} {first} {b} {} {}",
                u8::from(a),
                u8::from(d),
                found(m, d, &top)
            )
        }),
        ("iter_has_child", |m| {
            format!(
                "{} {}",
                bit(m.iter_has_child(&iter_at(m, "0"))),
                bit(m.iter_has_child(&iter_at(m, "1")))
            )
        }),
        ("iter_n_children", |m| {
            let count = |parent: Option<ColumnIter>| {
                m.iter_n_children(parent.as_ref()).map_or(-1, |n| n as i64)
            };
            format!(
                "{} {} {}",
                count(None),
                count(Some(iter_at(m, "0"))),
                count(Some(iter_at(m, "1")))
            )
        }),
        ("iter_nth_child", |m| {
            let mut child = ColumnIter::invalid();
            let a = m.iter_nth_child(&mut child, None, 1).unwrap_or(false);
            let first = found(m, a, &child);
            let parent = iter_at(m, "0");
            let b = m
                .iter_nth_child(&mut child, Some(&parent), 1)
                .unwrap_or(false);
            let second = found(m, b, &child);
            let d = bit(m.iter_nth_child(&mut child, Some(&parent), 5));
            format!("{} {first} {} {second} {d}", u8::from(a), u8::from(b))
        }),
        ("iter_parent", |m| {
            let mut parent = ColumnIter::invalid();
            let a = m
                .iter_parent(&mut parent, &iter_at(m, "0:1"))
                .unwrap_or(false);
            let first = found(m, a, &parent);
            let b = bit(m.iter_parent(&mut parent, &iter_at(m, "0")));
            format!("{} {first} {b}", u8::from(a))
        }),
        ("ref_node", |m| {
            let iter = iter_at(m, "0");
            let _ = m.ref_node(&iter);
            let _ = m.unref_node(&iter);
            iter_path(m, &iter)
        }),
        ("foreach", |m| visited(m, false)),
        ("foreach stop", |m| visited(m, true)),
        ("row_changed", |m| {
            let iter = iter_at(m, "1");
            let _ = m.row_changed(&path("1"), &iter);
            "ok".to_owned()
        }),
        ("row_inserted", |m| {
            let iter = iter_at(m, "1");
            let _ = m.row_inserted(&path("1"), &iter);
            "ok".to_owned()
        }),
        ("row_has_child_toggled", |m| {
            let iter = iter_at(m, "0");
            let _ = m.row_has_child_toggled(&path("0"), &iter);
            "ok".to_owned()
        }),
        ("row_deleted", |m| {
            let _ = m.row_deleted(&path("1"));
            "ok".to_owned()
        }),
        ("rows_reordered", |m| {
            let count = m.iter_n_children(None).unwrap_or(0);
            let mut order = vec![1, 0];
            order.extend(2..count);
            let _ = m.rows_reordered_with_length(&TreePath::default(), None, &order, count);
            count.to_string()
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new(title);
        for kind in ["list", "tree"] {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let model = if kind == "list" {
                    list_store(3).model().clone()
                } else {
                    tree_store().model().clone()
                };
                let log = ModelLog::watch(&model);
                let got = format!("{}|{}", run(&model), log.take());
                sweep.check(
                    name,
                    kind,
                    got.as_str(),
                    table.want(&format!("{kind}|{name}")),
                );
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_model_flags_types_and_lookups_act_like_gtk_on_lists_and_trees() {
    sweep_members(
        "model lookups",
        &[
            "get_flags",
            "columns",
            "get_iter",
            "get_iter far",
            "get_iter deep",
            "get_iter_first",
            "get_iter_from_string",
            "get_path",
            "get_value",
        ],
    );
}

#[test]
fn tree_model_iterator_walks_act_like_gtk_on_lists_and_trees() {
    sweep_members(
        "model walks",
        &[
            "iter_next",
            "iter_previous",
            "iter_children",
            "iter_has_child",
            "iter_n_children",
            "iter_nth_child",
            "iter_parent",
            "ref_node",
            "foreach",
            "foreach stop",
        ],
    );
}

#[test]
fn tree_model_row_signal_emitters_act_like_gtk_on_lists_and_trees() {
    sweep_members(
        "model emitters",
        &[
            "row_changed",
            "row_inserted",
            "row_has_child_toggled",
            "row_deleted",
            "rows_reordered",
        ],
    );
}
