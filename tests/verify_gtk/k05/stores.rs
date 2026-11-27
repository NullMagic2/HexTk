//! Module: hex_toolkit.tests.verify_gtk.k05.stores
//! Purpose: Sweep the GtkListStore and GtkTreeStore members (insertions, writes, removals,
//! clears, reorders, swaps, moves, ancestry, depth, stale iterators) alone and shown in a
//! mapped view, comparing results, contents and row signals with GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh probe store (probes/store_sweep.out from
//! V/probes/gtk-k05/store_sweep.c) and prints the result, the contents and the row signals.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{
    ModelLog, contents, iter_at, iter_path, list_store, name_column, text, tree_store,
};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnTreeStore, ColumnValue};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/store_sweep.out");
const KEY_FIELDS: usize = 3;
const STATES: [&str; 2] = ["alone", "viewed"];
const FAR_POSITION: i32 = 99;
const NEGATIVE_POSITION: i32 = -5;
const BAD_COLUMN: usize = 5;

type ListMember = fn(&ColumnListStore) -> String;
type TreeMember = fn(&ColumnTreeStore) -> String;

fn at(model: &ColumnModel, path: &str) -> hex_toolkit::column_store::ColumnIter {
    iter_at(model, path)
}

fn placed(
    result: Result<hex_toolkit::column_store::ColumnIter, impl std::fmt::Debug>,
    model: &ColumnModel,
) -> String {
    result.map_or("null".to_owned(), |iter| iter_path(model, &iter))
}

fn list_members() -> Vec<(&'static str, ListMember)> {
    vec![
        ("append", |s| placed(s.append(), s)),
        ("prepend", |s| placed(s.prepend(), s)),
        ("insert", |s| placed(s.insert(1), s)),
        ("insert far", |s| placed(s.insert(FAR_POSITION), s)),
        ("insert negative", |s| {
            placed(s.insert(NEGATIVE_POSITION), s)
        }),
        ("insert_before", |s| {
            placed(s.insert_before(Some(&at(s, "1"))), s)
        }),
        ("insert_before null", |s| placed(s.insert_before(None), s)),
        ("insert_after", |s| {
            placed(s.insert_after(Some(&at(s, "1"))), s)
        }),
        ("insert_after null", |s| placed(s.insert_after(None), s)),
        ("insert_with_values", |s| {
            placed(
                s.insert_with_values(1, &[(0, text("x")), (1, ColumnValue::I32(7))]),
                s,
            )
        }),
        ("insert_with_valuesv", |s| {
            placed(s.insert_with_valuesv(-1, &[0], &[text("y")]), s)
        }),
        ("set", |s| {
            let _ = s.set(&at(s, "1"), &[(0, text("z"))]);
            "ok".to_owned()
        }),
        ("set same", |s| {
            let _ = s.set(&at(s, "1"), &[(0, text("b"))]);
            "ok".to_owned()
        }),
        ("set_valuesv", |s| {
            let _ = s.set_valuesv(&at(s, "2"), &[(0, text("w")), (1, ColumnValue::I32(9))]);
            "ok".to_owned()
        }),
        ("set_value transform", |s| {
            let _ = s.set_value(&at(s, "1"), 0, ColumnValue::I32(5));
            "ok".to_owned()
        }),
        ("set_value bad column", |s| {
            let _ = s.set_value(&at(s, "1"), BAD_COLUMN, text("q"));
            "ok".to_owned()
        }),
        ("remove", |s| {
            let mut iter = at(s, "1");
            match s.remove(&mut iter) {
                Ok(true) => format!("1 {}", iter_path(s, &iter)),
                _ => "0 null".to_owned(),
            }
        }),
        ("remove last", |s| {
            let mut iter = at(s, "2");
            u8::from(s.remove(&mut iter).unwrap_or(false)).to_string()
        }),
        ("iter_is_valid stale", |s| {
            let mut iter = at(s, "1");
            let kept = iter;
            let _ = s.remove(&mut iter);
            format!(
                "{} {}",
                u8::from(s.iter_is_valid(&kept)),
                u8::from(s.iter_is_valid(&iter))
            )
        }),
        ("clear", |s| {
            let _ = s.clear();
            "ok".to_owned()
        }),
        ("reorder", |s| {
            let _ = s.reorder(&[2, 0, 1]);
            "ok".to_owned()
        }),
        ("swap", |s| {
            let a = at(s, "0");
            let _ = s.swap(&a, &at(s, "2"));
            iter_path(s, &a)
        }),
        ("swap same", |s| {
            let _ = s.swap(&at(s, "1"), &at(s, "1"));
            "ok".to_owned()
        }),
        ("move_before", |s| {
            let a = at(s, "2");
            let _ = s.move_before(&a, Some(&at(s, "0")));
            iter_path(s, &a)
        }),
        ("move_before null", |s| {
            let a = at(s, "0");
            let _ = s.move_before(&a, None);
            iter_path(s, &a)
        }),
        ("move_after", |s| {
            let a = at(s, "0");
            let _ = s.move_after(&a, Some(&at(s, "2")));
            iter_path(s, &a)
        }),
        ("move_after null", |s| {
            let a = at(s, "2");
            let _ = s.move_after(&a, None);
            iter_path(s, &a)
        }),
        ("move_after self", |s| {
            let a = at(s, "1");
            let _ = s.move_after(&a, Some(&at(s, "1")));
            iter_path(s, &a)
        }),
        ("reorder identity", |s| {
            let _ = s.reorder(&[0, 1, 2]);
            "ok".to_owned()
        }),
        ("move_before null last", |s| {
            let a = at(s, "2");
            let _ = s.move_before(&a, None);
            iter_path(s, &a)
        }),
        ("move_after null first", |s| {
            let a = at(s, "0");
            let _ = s.move_after(&a, None);
            iter_path(s, &a)
        }),
        ("move_before self", |s| {
            let a = at(s, "1");
            let _ = s.move_before(&a, Some(&at(s, "1")));
            iter_path(s, &a)
        }),
    ]
}

fn tree_members() -> Vec<(&'static str, TreeMember)> {
    vec![
        ("append root", |s| placed(s.append(None), s)),
        ("append leaf", |s| placed(s.append(Some(&at(s, "1"))), s)),
        ("prepend", |s| placed(s.prepend(Some(&at(s, "0"))), s)),
        ("insert", |s| placed(s.insert(Some(&at(s, "0")), 1), s)),
        ("insert_before", |s| {
            placed(s.insert_before(Some(&at(s, "0")), Some(&at(s, "0:1"))), s)
        }),
        ("insert_before sibling", |s| {
            placed(s.insert_before(None, Some(&at(s, "0:1"))), s)
        }),
        ("insert_after", |s| {
            placed(s.insert_after(Some(&at(s, "0")), Some(&at(s, "0:0"))), s)
        }),
        ("insert_after null", |s| {
            placed(s.insert_after(Some(&at(s, "0")), None), s)
        }),
        ("insert_with_values", |s| {
            let values = [(0, text("x")), (1, ColumnValue::I32(1))];
            placed(s.insert_with_values(Some(&at(s, "1")), 0, &values), s)
        }),
        ("set", |s| {
            let _ = s.set(&at(s, "0:1:0"), &[(0, text("z"))]);
            "ok".to_owned()
        }),
        ("set_valuesv", |s| {
            let _ = s.set_valuesv(&at(s, "0:0"), &[(0, text("w"))]);
            "ok".to_owned()
        }),
        ("remove", |s| {
            let mut iter = at(s, "0:1");
            u8::from(s.remove(&mut iter).unwrap_or(false)).to_string()
        }),
        ("remove first", |s| {
            let mut iter = at(s, "0:0");
            match s.remove(&mut iter) {
                Ok(true) => format!("1 {}", iter_path(s, &iter)),
                _ => "0 null".to_owned(),
            }
        }),
        ("remove only child", |s| {
            let mut iter = at(s, "0:1:0");
            u8::from(s.remove(&mut iter).unwrap_or(false)).to_string()
        }),
        ("remove parent", |s| {
            let mut iter = at(s, "0");
            match s.remove(&mut iter) {
                Ok(true) => format!("1 {}", iter_path(s, &iter)),
                _ => "0 null".to_owned(),
            }
        }),
        ("clear", |s| {
            let _ = s.clear();
            "ok".to_owned()
        }),
        ("reorder", |s| {
            let _ = s.reorder(Some(&at(s, "0")), &[1, 0]);
            "ok".to_owned()
        }),
        ("reorder root", |s| {
            let _ = s.reorder(None, &[1, 0]);
            "ok".to_owned()
        }),
        ("swap", |s| {
            let a = at(s, "0:0");
            let _ = s.swap(&a, &at(s, "0:1"));
            iter_path(s, &a)
        }),
        ("move_before", |s| {
            let a = at(s, "0:1");
            let _ = s.move_before(&a, Some(&at(s, "0:0")));
            iter_path(s, &a)
        }),
        ("move_after null", |s| {
            let a = at(s, "0:1");
            let _ = s.move_after(&a, None);
            iter_path(s, &a)
        }),
        ("is_ancestor", |s| {
            let is =
                |a: &str, d: &str| u8::from(s.is_ancestor(&at(s, a), &at(s, d)).unwrap_or(false));
            format!(
                "{} {} {}",
                is("0", "0:1:0"),
                is("0:0", "0:1"),
                is("0:1:0", "0")
            )
        }),
        ("iter_depth", |s| {
            let depth = |p: &str| s.iter_depth(&at(s, p)).map_or(-1, |d| d as i64);
            format!("{} {} {}", depth("0"), depth("0:1"), depth("0:1:0"))
        }),
        ("iter_is_valid stale", |s| {
            let mut iter = at(s, "0:1");
            let child = at(s, "0:1:0");
            let _ = s.remove(&mut iter);
            format!(
                "{} {}",
                u8::from(s.iter_is_valid(&child)),
                u8::from(s.iter_is_valid(&iter))
            )
        }),
        ("reorder identity", |s| {
            let _ = s.reorder(Some(&at(s, "0")), &[0, 1]);
            "ok".to_owned()
        }),
        ("move_before self", |s| {
            let a = at(s, "0:1");
            let _ = s.move_before(&a, Some(&at(s, "0:1")));
            iter_path(s, &a)
        }),
        ("move_after self", |s| {
            let a = at(s, "0:0");
            let _ = s.move_after(&a, Some(&at(s, "0:0")));
            iter_path(s, &a)
        }),
        ("swap same", |s| {
            let _ = s.swap(&at(s, "0:0"), &at(s, "0:0"));
            "ok".to_owned()
        }),
        ("move_before null last", |s| {
            let a = at(s, "0:1");
            let _ = s.move_before(&a, None);
            iter_path(s, &a)
        }),
    ]
}

/// Shows the model in a mapped view with every row expanded, as the probe's "viewed" state.
fn show(scene: &Scene, model: &ColumnModel) -> crate::sweep::Placed {
    let view = TreeView::new_with_model(model).unwrap();
    view.append_column(&name_column("Name")).unwrap();
    let _ = view.expand_all();
    scene.place(&OwnedWidget::new(view), Phase::Mapped)
}

fn check_row(sweep: &mut Sweep, table: &ProbeTable, key: &str, got: String) {
    let (member, state) = key
        .rsplit_once('|')
        .map_or((key, ""), |(rest, member)| (member, rest));
    sweep.check(member, state, got.as_str(), table.want(key));
}

fn sweep_list(title: &'static str, selected: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for (name, run) in list_members().into_iter().filter(|(n, _)| selected(n)) {
                let store = list_store(3);
                let _placed = (state == "viewed").then(|| show(&scene, store.model()));
                let log = ModelLog::watch(store.model());
                let result = run(&store);
                let got = format!("{result}|{}|{}", contents(store.model()), log.take());
                check_row(&mut sweep, &table, &format!("list|{state}|{name}"), got);
            }
        }
        sweep.finish();
    });
}

fn sweep_tree(title: &'static str, selected: fn(&str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for (name, run) in tree_members().into_iter().filter(|(n, _)| selected(n)) {
                let store = tree_store();
                let _placed = (state == "viewed").then(|| show(&scene, store.model()));
                let log = ModelLog::watch(store.model());
                let result = run(&store);
                let got = format!("{result}|{}|{}", contents(store.model()), log.take());
                check_row(&mut sweep, &table, &format!("tree|{state}|{name}"), got);
            }
        }
        sweep.finish();
    });
}

fn inserting(name: &str) -> bool {
    name.starts_with("insert") || name.starts_with("append") || name.starts_with("prepend")
}

fn writing(name: &str) -> bool {
    name.starts_with("set")
}

fn removing(name: &str) -> bool {
    name.starts_with("remove") || name == "clear" || name.starts_with("iter_is_valid")
}

fn ordering(name: &str) -> bool {
    !inserting(name) && !writing(name) && !removing(name)
}

#[test]
fn list_store_insertions_act_like_gtk_alone_and_viewed() {
    sweep_list("list store insertions", inserting);
}

#[test]
fn list_store_writes_and_transforms_act_like_gtk_alone_and_viewed() {
    sweep_list("list store writes", writing);
}

#[test]
fn list_store_removals_and_stale_iterators_act_like_gtk_alone_and_viewed() {
    sweep_list("list store removals", removing);
}

#[test]
fn list_store_reorders_swaps_and_moves_act_like_gtk_alone_and_viewed() {
    sweep_list("list store ordering", ordering);
}

#[test]
fn tree_store_insertions_act_like_gtk_alone_and_viewed() {
    sweep_tree("tree store insertions", inserting);
}

#[test]
fn tree_store_writes_act_like_gtk_alone_and_viewed() {
    sweep_tree("tree store writes", writing);
}

#[test]
fn tree_store_removals_and_stale_iterators_act_like_gtk_alone_and_viewed() {
    sweep_tree("tree store removals", removing);
}

#[test]
fn tree_store_ordering_ancestry_and_depth_act_like_gtk_alone_and_viewed() {
    sweep_tree("tree store ordering", ordering);
}
