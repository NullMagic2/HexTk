//! Module: hex_toolkit.tests.verify_gtk.r04.models
//! Purpose: Check store constructors, inserts and setters at their edges (far positions, far
//! columns, conversions, empty and repeated values), iter_depth, move_after, model flags,
//! get_valist, filters, selection user data and iterator copies against GTK 3.24.
//! Created: 2026-11-27
//! Architecture: Each row runs on the gtk-k05 tree "a" (a0, a1 (a1x)), "b" and list "a" "b" "c"
//! (probes/models.out from V/probes/gtk2-r04/models.c), with the tree alone, shown in a mapped
//! view ("viewed") or after that view's destroy ("orphaned"): a store has no destroy. Rows print
//! "name=int" trees and ins/chg/del/tog/ord signals; stale iterators crash GTK and are left out.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{text, tree_store};
use crate::gtk_r04_support::{KEY_FIELDS, Steps};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnModelFilter, ColumnModelSort, ColumnTreeStore,
    ColumnType, ColumnValue,
};
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::tree_view::{TreeSelectFunction, TreeView};
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::any::Any;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/models.out");
const STATES: [&str; 3] = ["alone", "viewed", "orphaned"];
const SETTLE: Duration = Duration::from_millis(30);
/// GTK warns ("Unable to convert from gchararray to gint") and still inserts the row with the
/// value unset; HexTk refuses the insert (k04 misuse row), so the next step lacks that row too.
const MISTYPED_INSERT_ROWS: [(&str, &str); 2] = [
    (
        "mistyped:null=0,a=0(a0=1,a1=1(a1x=2),n=7),b=0,null=0[ins:0]",
        "mistyped:a=0(a0=1,a1=1(a1x=2),n=7),b=0,null=0[]",
    ),
    (
        "convertible:null=3,null=0,a=0(a0=1,a1=1(a1x=2),n=7),b=0,null=0[ins:0]",
        "convertible:null=3,a=0(a0=1,a1=1(a1x=2),n=7),b=0,null=0[ins:0]",
    ),
];

fn name_of(value: Result<ColumnValue, impl std::fmt::Debug>) -> String {
    match value {
        Ok(ColumnValue::String(Some(name))) => name,
        _ => "null".to_owned(),
    }
}

fn int_of(value: Result<ColumnValue, impl std::fmt::Debug>) -> i32 {
    match value {
        Ok(ColumnValue::I32(n)) => n,
        _ => 0,
    }
}

/// The model as "a=0(a0=1,a1=1(a1x=2)),b=0", or "empty".
fn contents(model: &ColumnModel) -> String {
    fn level(model: &ColumnModel, parent: Option<&ColumnIter>, out: &mut Vec<String>) {
        let mut iter = ColumnIter::invalid();
        let mut more = model.iter_children(&mut iter, parent).unwrap_or(false);
        while more {
            let mut entry = format!(
                "{}={}",
                name_of(model.get_value(&iter, 0)),
                int_of(model.get_value(&iter, 1))
            );
            if model.iter_has_child(&iter).unwrap_or(false) {
                let mut children = Vec::new();
                level(model, Some(&iter), &mut children);
                entry.push_str(&format!("({})", children.join(",")));
            }
            out.push(entry);
            more = model.iter_next(&mut iter).unwrap_or(false);
        }
    }
    let mut out = Vec::new();
    level(model, None, &mut out);
    if out.is_empty() {
        "empty".to_owned()
    } else {
        out.join(",")
    }
}

fn at(model: &ColumnModel, path: &str) -> ColumnIter {
    let mut iter = ColumnIter::invalid();
    let _ = model.get_iter_from_string(&mut iter, path);
    iter
}

fn list_store() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
    for (index, name) in ["a", "b", "c"].iter().enumerate() {
        store
            .insert_with_values(-1, &[(0, text(name)), (1, ColumnValue::I32(index as i32))])
            .unwrap();
    }
    store
}

/// The model's row signals as the probe logs them: "ins:0:2", "chg:1", "del:0", "tog:0" and
/// "ord:<parent>" ("root" for the top level).
struct SignalLog(Rc<std::cell::RefCell<Vec<String>>>);

impl SignalLog {
    fn watch(model: &ColumnModel) -> Self {
        use hex_toolkit::column_store::ColumnSignalKind as K;
        let log = Rc::new(std::cell::RefCell::new(Vec::new()));
        for kind in [
            K::RowInserted,
            K::RowChanged,
            K::RowDeleted,
            K::RowHasChildToggled,
            K::RowsReordered,
        ] {
            let sink = log.clone();
            model.connect(kind, move |event| {
                let path = event
                    .path
                    .to_path_string()
                    .unwrap_or_else(|| "root".to_owned());
                let entry = match event.kind {
                    K::RowInserted => format!("ins:{path}"),
                    K::RowChanged => format!("chg:{path}"),
                    K::RowDeleted => format!("del:{path}"),
                    K::RowHasChildToggled => format!("tog:{path}"),
                    K::RowsReordered if event.path.depth() == 0 => "ord:root".to_owned(),
                    K::RowsReordered => format!("ord:{path}"),
                };
                sink.borrow_mut().push(entry);
            });
        }
        Self(log)
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

struct Row {
    tree: ColumnTreeStore,
    list: ColumnListStore,
    log: SignalLog,
    steps: Steps,
}

impl Row {
    fn model(&self) -> &ColumnModel {
        self.tree.model()
    }

    /// A value followed by the model signals since the last step, as the probe's step().
    fn step(&mut self, value: impl std::fmt::Display) {
        let log = self.log.take();
        self.steps.add(format!("{value}{log}"));
    }
}

type Member = fn(&mut Row);

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("ts.insert_with_valuesv", |row| {
            let a = at(row.model(), "0");
            let values = [text("n"), ColumnValue::I32(7)];
            let _ = row.tree.insert_with_valuesv(Some(&a), 99, &[0, 1], &values);
            let now = format!("child-far:{}", contents(row.model()));
            row.step(now);
            let _ = row.tree.insert_with_valuesv(None, -5, &[], &[]);
            let now = format!("no-values:{}", contents(row.model()));
            row.step(now);
            let _ = row.tree.insert_with_valuesv(None, 0, &[1], &[text("x")]);
            let now = format!("mistyped:{}", contents(row.model()));
            row.step(now);
            let _ = row
                .tree
                .insert_with_valuesv(None, 0, &[1], &[ColumnValue::F64(3.75)]);
            let now = format!("convertible:{}", contents(row.model()));
            row.step(now);
        }),
        ("ts.iter_depth", |row| {
            let depth = |path| {
                row.tree
                    .iter_depth(&at(row.model(), path))
                    .map_or(-1, |depth| depth as i64)
            };
            let value = format!("{}/{}", depth("1"), depth("0:1:0"));
            row.steps.add(value);
            row.step("");
        }),
        ("ts.move_after", |row| {
            let model = row.model().clone();
            let _ = row
                .tree
                .move_after(&at(&model, "0:0"), Some(&at(&model, "0:1")));
            let now = format!("sibling:{}", contents(&model));
            row.step(now);
            let _ = row.tree.move_after(&at(&model, "0:1"), None);
            let now = format!("null:{}", contents(&model));
            row.step(now);
            let _ = row
                .tree
                .move_after(&at(&model, "0:0"), Some(&at(&model, "1")));
            let now = format!("other-parent:{}", contents(&model));
            row.step(now);
            let b = at(&model, "1");
            let _ = row.tree.move_after(&b, Some(&b));
            let now = format!("self:{}", contents(&model));
            row.step(now);
        }),
        ("ts.set", |row| {
            let model = row.model().clone();
            let b = at(&model, "1");
            let _ = model.set(&b, &[(0, text("B")), (1, ColumnValue::I32(5))]);
            let now = format!("both:{}", contents(&model));
            row.step(now);
            let _ = model.set(&b, &[]);
            let now = format!("none:{}", contents(&model));
            row.step(now);
            let _ = model.set(&b, &[(0, text("B"))]);
            let now = format!("equal:{}", contents(&model));
            row.step(now);
        }),
        ("ts.set_value", |row| {
            let model = row.model().clone();
            let b = at(&model, "1");
            let _ = model.set_value(&b, 1, ColumnValue::I32(4));
            let now = format!("int:{}", contents(&model));
            row.step(now);
            let _ = model.set_value(&b, 9, ColumnValue::I32(4));
            let now = format!("far-column:{}", contents(&model));
            row.step(now);
            let _ = model.set_value(&b, 1, text("x"));
            let now = format!("mistyped:{}", contents(&model));
            row.step(now);
            let _ = model.set_value(&b, 1, ColumnValue::F64(2.5));
            let now = format!("convertible:{}", contents(&model));
            row.step(now);
        }),
        ("ts.set_valuesv", |row| {
            let model = row.model().clone();
            let b = at(&model, "1");
            let _ = model.set_valuesv(&b, &[(1, ColumnValue::I32(8)), (0, text("V"))]);
            let now = format!("two:{}", contents(&model));
            row.step(now);
            let _ = model.set_valuesv(&b, &[]);
            let now = format!("zero:{}", contents(&model));
            row.step(now);
            let _ = model.set_valuesv(&b, &[(1, ColumnValue::I32(1)), (1, ColumnValue::I32(2))]);
            let now = format!("repeated-column:{}", contents(&model));
            row.step(now);
        }),
        ("ts.set_valist", |row| {
            let model = row.model().clone();
            let a1 = at(&model, "0:1");
            let _ = model.set_valist(&a1, &[(0, text("A1")), (1, ColumnValue::I32(11))]);
            let now = format!("normal:{}", contents(&model));
            row.step(now);
            let _ = model.set_valist(&a1, &[]);
            let now = format!("empty:{}", contents(&model));
            row.step(now);
        }),
        ("ts.newv", |row| {
            let types = [ColumnType::String, ColumnType::I32];
            let tree = ColumnTreeStore::newv(&types).unwrap();
            let list = ColumnListStore::newv(&types).unwrap();
            let single = ColumnListStore::new(&[ColumnType::Bool]).unwrap();
            let values = [
                format!("two:{}/{}", tree.get_n_columns(), tree.get_flags()),
                format!("list:{}/{}", list.get_n_columns(), list.get_flags()),
                format!("list-new:{}", single.get_n_columns()),
            ];
            for value in values {
                row.steps.add(value);
            }
            row.step("");
        }),
        ("tm.flags", |row| {
            let tree = row.model().clone();
            let list = row.list.model().clone();
            let filter = ColumnModelFilter::new(&tree, None).unwrap();
            let filter_list = ColumnModelFilter::new(&list, None).unwrap();
            let sort = ColumnModelSort::new_with_model(&tree).unwrap();
            let sort_list = ColumnModelSort::new_with_model(&list).unwrap();
            let value = format!(
                "flags:{},{},{},{},{},{}",
                tree.get_flags(),
                list.get_flags(),
                filter.get_flags(),
                filter_list.get_flags(),
                sort.get_flags(),
                sort_list.get_flags()
            );
            row.steps.add(value);
            let value = format!(
                "columns:{},{},{},{}",
                tree.get_n_columns(),
                list.get_n_columns(),
                filter.get_n_columns(),
                sort.get_n_columns()
            );
            row.steps.add(value);
            row.step("");
        }),
        ("tm.get_valist", |row| {
            let model = row.model().clone();
            let b = at(&model, "1");
            let values = model.get_valist(&b, &[0, 1]).unwrap_or_default();
            let name = match values.first() {
                Some(ColumnValue::String(Some(name))) => name.clone(),
                _ => "null".to_owned(),
            };
            let number = match values.get(1) {
                Some(ColumnValue::I32(n)) => *n,
                _ => -9,
            };
            row.steps.add(format!("both:{name},{number}"));
            let _ = model.get_valist(&b, &[]);
            row.steps.add("none");
            row.step("");
        }),
        ("tm.filter_new", |row| {
            let tree = row.model().clone();
            let path = |text: &str| TreePath::from_string(text).unwrap();
            let rooted = |text: &str| tree.filter_new(Some(&path(text))).unwrap();
            let leaf = rooted("1");
            let values = [
                format!("root:{}", contents(&rooted("0"))),
                format!("deep-root:{}", contents(&rooted("0:1"))),
                format!(
                    "leaf-root:{}/{}",
                    contents(&leaf),
                    leaf.iter_n_children(None).unwrap_or(9)
                ),
                format!(
                    "list:{}",
                    contents(&row.list.model().filter_new(None).unwrap())
                ),
            ];
            for value in values {
                row.steps.add(value);
            }
            let filter = rooted("0");
            let child = if filter.get_model().same_model(&tree) {
                "tree"
            } else {
                "other"
            };
            let root = filter
                .virtual_root()
                .and_then(|p| p.to_path_string())
                .unwrap_or_else(|| "null".to_owned());
            row.steps.add(format!("props:{child},{root}"));
            row.step("");
        }),
        ("tm.filter_modify", |row| {
            let list = row.list.model().clone();
            let filter = ColumnModelFilter::new(&list, None).unwrap();
            let modify = |_: &ColumnModel, _: &ColumnIter, column: usize| {
                if column == 0 {
                    text("m")
                } else {
                    ColumnValue::I32(100 + column as i32)
                }
            };
            let _ = filter.set_modify_func(&[ColumnType::String, ColumnType::I32], modify);
            row.steps.add(format!(
                "modified:{}/{}",
                contents(&filter),
                filter.get_n_columns()
            ));
            let narrow = ColumnModelFilter::new(&list, None).unwrap();
            let _ = narrow.set_modify_func(&[ColumnType::I32], modify);
            let first = at(&narrow, "0");
            let value = int_of(narrow.get_value(&first, 0));
            row.steps
                .add(format!("narrow:{value}/{}", narrow.get_n_columns()));
            row.step("");
        }),
        ("sel.user_data", |row| {
            let view = TreeView::new_with_model(row.list.model()).unwrap();
            let selection = view.get_selection();
            let show = |data: Option<Rc<dyn Any>>, token: &Rc<dyn Any>| match data {
                Some(data) if Rc::ptr_eq(&data, token) => "token",
                Some(_) => "data",
                None => "null",
            };
            let token: Rc<dyn Any> = Rc::new(0_u8);
            row.steps.add(format!(
                "default:{}",
                show(selection.get_user_data(), &token)
            ));
            let function: TreeSelectFunction = Rc::new(|_, _, _, _, _| true);
            let _ = selection.set_select_function(Some(function.clone()), Some(token.clone()));
            row.steps
                .add(format!("set:{}", show(selection.get_user_data(), &token)));
            let _ = selection.set_select_function(None, None);
            row.steps
                .add(format!("unset:{}", show(selection.get_user_data(), &token)));
            let _ = selection.set_select_function(Some(function), Some(token.clone()));
            view.widget().destroy();
            row.steps.add(format!(
                "view-destroyed:{}",
                show(selection.get_user_data(), &token)
            ));
            row.step("");
        }),
        ("ti.copy", |row| {
            // ColumnIter is Copy: a copy is GTK's gtk_tree_iter_copy, dropping it the free.
            let list = row.list.model().clone();
            let b = at(&list, "1");
            let copy = b;
            let path_of = |iter: &ColumnIter| {
                list.get_path(iter)
                    .ok()
                    .and_then(|p| p.to_path_string())
                    .unwrap_or_else(|| "null".to_owned())
            };
            row.steps.add(format!(
                "copy:{}/{}",
                u8::from(list.iter_is_valid(&copy)),
                path_of(&copy)
            ));
            let mut first = at(&list, "0");
            let _ = row.list.remove(&mut first);
            row.steps.add(format!(
                "other-removed:{}/{}",
                u8::from(list.iter_is_valid(&copy)),
                path_of(&copy)
            ));
            let mut removed = b;
            let _ = row.list.remove(&mut removed);
            row.steps.add(format!(
                "row-removed:{}",
                u8::from(list.iter_is_valid(&copy))
            ));
            let unset = ColumnIter::invalid();
            let blank = unset;
            row.steps
                .add(format!("unset:{}", u8::from(list.iter_is_valid(&blank))));
            row.steps.add("free-null");
            row.step("");
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (state, label) in STATES.iter().enumerate() {
            for (name, member) in members() {
                if !names.contains(&name) {
                    continue;
                }
                let tree = tree_store();
                let mut placed = None;
                if state > 0 {
                    let view = TreeView::new_with_model(tree.model()).unwrap();
                    let column = TreeViewColumn::new_with_attributes(
                        "Name",
                        &CellRendererText::new().renderer(),
                        &[("text", 0)],
                    )
                    .unwrap();
                    view.append_column(&column).unwrap();
                    let _ = view.expand_all();
                    let window = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
                    scene.settle_for(SETTLE);
                    if state == 2 {
                        drop(window);
                    } else {
                        placed = Some(window);
                    }
                }
                let mut row = Row {
                    log: SignalLog::watch(tree.model()),
                    tree,
                    list: list_store(),
                    steps: Steps::new(None),
                };
                member(&mut row);
                let got = std::mem::replace(&mut row.steps, Steps::new(None)).finish();
                drop(placed);
                let mut want = table.want(&format!("{label}|{name}")).to_owned();
                for (gtk, named) in MISTYPED_INSERT_ROWS {
                    want = want.replace(gtk, named);
                }
                sweep.check(name, label, got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn tree_store_inserts_take_far_positions_empty_and_mistyped_values_like_gtk() {
    sweep_members(
        "tree store inserts",
        &["ts.insert_with_valuesv", "ts.iter_depth", "ts.move_after"],
    );
}

#[test]
fn tree_store_setters_take_far_columns_conversions_and_repeats_like_gtk() {
    sweep_members(
        "tree store setters",
        &[
            "ts.set",
            "ts.set_value",
            "ts.set_valuesv",
            "ts.set_valist",
            "ts.newv",
        ],
    );
}

#[test]
fn tree_model_flags_values_and_filters_answer_edges_like_gtk() {
    sweep_members(
        "tree model flags, values and filters",
        &[
            "tm.flags",
            "tm.get_valist",
            "tm.filter_new",
            "tm.filter_modify",
        ],
    );
}

#[test]
fn tree_selection_user_data_follows_its_select_function_like_gtk() {
    sweep_members("tree selection user data", &["sel.user_data"]);
}

#[test]
fn tree_iter_copies_follow_their_row_until_it_is_removed_like_gtk() {
    sweep_members("tree iter copies", &["ti.copy"]);
}
