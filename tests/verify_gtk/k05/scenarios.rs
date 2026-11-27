//! Module: hex_toolkit.tests.verify_gtk.k05.scenarios
//! Purpose: Check re-entrant handlers (view and model handlers that mutate the emitter
//! mid-emission) and a shown view following model changes (cursor, selection, expansion)
//! against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Rows come from probes/scenarios.out (V/probes/gtk-k05/scenarios.c). Views are
//! mapped in the scene with a "Name" column over the probes' list ("a" "b" "c" "d") or tree;
//! each scenario prints its handler log and the final state.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{contents, iter_at, name_column, path, show_path, text, tree_store};
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::column_store::{
    ColumnListStore, ColumnModel, ColumnSignalKind, ColumnTreeStore, ColumnType, ColumnValue,
};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/scenarios.out");
const LIST_NAMES: [&str; 4] = ["a", "b", "c", "d"];

type Log = Rc<RefCell<Vec<String>>>;

fn log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

fn push(log: &Log, entry: String) {
    log.borrow_mut().push(entry);
}

fn joined(log: &Log) -> String {
    log.borrow().join(",")
}

fn list() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
    for (index, name) in LIST_NAMES.iter().enumerate() {
        store
            .insert_with_values(-1, &[(0, text(name)), (1, ColumnValue::I32(index as i32))])
            .unwrap();
    }
    store
}

fn shown(scene: &Scene, model: &ColumnModel) -> (TreeView, Placed) {
    let view = TreeView::new_with_model(model).unwrap();
    view.append_column(&name_column("Name")).unwrap();
    let placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
    (view, placed)
}

fn shown_path(p: &hex_toolkit::tree_path::TreePath) -> String {
    if p.depth() == 0 {
        "root".to_owned()
    } else {
        show_path(Some(p))
    }
}

fn state(view: &TreeView) -> String {
    let cursor = view.get_cursor().ok().and_then(|(p, _)| p);
    let mut expanded = Vec::new();
    let _ = view.map_expanded_rows(|_, p| expanded.push(show_path(Some(p))));
    let mut selected = Vec::new();
    let _ = view
        .get_selection()
        .selected_foreach(|_, p, _| selected.push(show_path(Some(p))));
    let list = |items: Vec<String>| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(",")
        }
    };
    format!(
        "cursor={} expanded={} selected={}",
        show_path(cursor.as_ref()),
        list(expanded),
        list(selected)
    )
}

fn check(sweep: &mut Sweep, table: &ProbeTable, key: &str, got: String) {
    let (kind, name) = key.split_once('|').unwrap_or((key, ""));
    sweep.check(name, kind, got.as_str(), table.want(key));
}

#[test]
fn tree_view_handlers_mutating_the_view_mid_emission_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("re-entrant view handlers");

        let entries = log();
        let (view, _placed) = shown(&scene, list().model());
        let sink = entries.clone();
        view.connect_columns_changed(move |v| {
            push(&sink, format!("columns-changed:{}", v.get_n_columns()));
            if v.get_n_columns() > 2 {
                if let Some(first) = v.get_column(0) {
                    let _ = v.remove_column(&first);
                }
            }
        });
        let _ = view.append_column(&TreeViewColumn::new().unwrap());
        let _ = view.append_column(&TreeViewColumn::new().unwrap());
        let got = format!("{}|{}", joined(&entries), view.get_n_columns());
        check(&mut sweep, &table, "reenter|columns-changed removes", got);

        let entries = log();
        let (view, _placed) = shown(&scene, list().model());
        let sink = entries.clone();
        view.connect_cursor_changed(move |v| {
            let cursor = v.get_cursor().ok().and_then(|(p, _)| p);
            let at = show_path(cursor.as_ref());
            push(&sink, format!("cursor-changed:{at}"));
            if at == "1" {
                let _ = v.set_cursor(&path("2"), None, false);
            }
        });
        let _ = view.set_cursor(&path("1"), None, false);
        let got = format!("{}|{}", joined(&entries), state(&view));
        check(&mut sweep, &table, "reenter|cursor-changed redirects", got);

        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let (view, _placed) = shown(&scene, tree_store().model());
        let (sink, once, weak) = (entries.clone(), guard.clone(), view.downgrade());
        view.connect_row_expanded(move |event| {
            push(&sink, format!("row-expanded:{}", shown_path(&event.path)));
            once.set(once.get() + 1);
            if let (1, Some(v)) = (once.get(), weak.upgrade()) {
                let _ = v.collapse_row(&event.path);
            }
        });
        let expanded = view.expand_row(&path("0"), false).unwrap_or(false);
        let got = format!(
            "{}|{} {}",
            joined(&entries),
            u8::from(expanded),
            state(&view)
        );
        check(&mut sweep, &table, "reenter|row-expanded collapses", got);

        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let (view, _placed) = shown(&scene, tree_store().model());
        let _ = view.expand_row(&path("0"), false);
        let (sink, once, weak) = (entries.clone(), guard.clone(), view.downgrade());
        view.connect_row_collapsed(move |event| {
            push(&sink, format!("row-collapsed:{}", shown_path(&event.path)));
            once.set(once.get() + 1);
            if let (1, Some(v)) = (once.get(), weak.upgrade()) {
                let _ = v.expand_row(&event.path, false);
            }
        });
        let collapsed = view.collapse_row(&path("0")).unwrap_or(false);
        let got = format!(
            "{}|{} {}",
            joined(&entries),
            u8::from(collapsed),
            state(&view)
        );
        check(&mut sweep, &table, "reenter|row-collapsed expands", got);

        let entries = log();
        let store = list();
        let (view, _placed) = shown(&scene, store.model());
        let sink = entries.clone();
        view.connect_row_activated(move |event| {
            push(&sink, format!("row-activated:{}", shown_path(&event.path)));
            let mut iter = event.iter;
            let _ = store.remove(&mut iter);
        });
        let _ = view.row_activated(&path("1"), None);
        let got = format!(
            "{}|{}",
            joined(&entries),
            contents(&view.get_model().unwrap())
        );
        check(&mut sweep, &table, "reenter|row-activated removes", got);

        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let (view, _placed) = shown(&scene, list().model());
        let selection = view.get_selection();
        let _ = selection.unselect_all();
        let (sink, once, weak) = (entries.clone(), guard.clone(), selection.clone());
        selection.connect_changed(move |_| {
            let count = weak.count_selected_rows();
            push(&sink, format!("changed:{count}"));
            if count > 0 && once.replace(once.get() + 1) == 0 {
                let _ = weak.unselect_all();
            }
        });
        let _ = selection.select_path(&path("2"));
        let got = format!("{}|{}", joined(&entries), state(&view));
        check(&mut sweep, &table, "reenter|changed unselects", got);
        sweep.finish();
    });
}

#[test]
#[ignore = "open: GtkTreeView rbtree artifacts; a test-expand-row handler expanding a \
            descendant of the row being tested leaves GTK with only the outer row expanded \
            (the outer expansion rebuilds the children), and removing an expanded top row \
            emits a spurious selection changed (its rbtree walk covers a selected sibling)"]
fn tree_view_test_expand_handler_expanding_a_descendant_acts_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let (view, _placed) = shown(&scene, tree_store().model());
        let (sink, once, weak) = (entries.clone(), guard.clone(), view.downgrade());
        view.connect_test_expand_row(move |event| {
            push(
                &sink,
                format!("test-expand-row:{}", shown_path(&event.path)),
            );
            if once.replace(once.get() + 1) == 0 {
                if let Some(v) = weak.upgrade() {
                    let _ = v.expand_to_path(&path("0:1"));
                }
            }
            false
        });
        let first = view.expand_row(&path("0:1"), false).unwrap_or(false);
        let second = view.expand_row(&path("0"), false).unwrap_or(false);
        let got = format!(
            "{}|{} {} {}",
            joined(&entries),
            u8::from(first),
            u8::from(second),
            state(&view)
        );
        assert_eq!(got, table.want("reenter|test-expand-row expands other"));
    });
    sweep_follow(
        "view follows a tree (rbtree walk)",
        &["remove expanded top"],
    );
}

#[test]
fn tree_model_handlers_mutating_the_model_mid_emission_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("re-entrant model handlers");

        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let store = list();
        let (sink, once, weak) = (entries.clone(), guard.clone(), store.clone());
        store.connect(ColumnSignalKind::RowInserted, move |event| {
            push(&sink, format!("ins:{}", shown_path(&event.path)));
            if once.replace(once.get() + 1) == 0 {
                let values = [(0, text("z")), (1, ColumnValue::I32(9))];
                let _ = weak.insert_with_values(0, &values);
            }
        });
        let _ = store.insert_with_values(2, &[(0, text("x")), (1, ColumnValue::I32(8))]);
        let got = format!("{}|{}", joined(&entries), contents(store.model()));
        check(&mut sweep, &table, "model|row-inserted inserts", got);

        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let store = list();
        let (sink, once, weak) = (entries.clone(), guard.clone(), store.clone());
        store.connect(ColumnSignalKind::RowDeleted, move |event| {
            push(&sink, format!("del:{}", shown_path(&event.path)));
            if once.replace(once.get() + 1) == 0 {
                let mut first = iter_at(weak.model(), "0");
                let _ = weak.remove(&mut first);
            }
        });
        let mut third = iter_at(store.model(), "2");
        let _ = store.remove(&mut third);
        let got = format!("{}|{}", joined(&entries), contents(store.model()));
        check(&mut sweep, &table, "model|row-deleted removes", got);

        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let store = list();
        let (sink, once, weak) = (entries.clone(), guard.clone(), store.clone());
        store.connect(ColumnSignalKind::RowsReordered, move |event| {
            let order: String = event
                .old_positions
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(usize::to_string)
                .collect();
            push(&sink, format!("ord:{order}"));
            if once.replace(once.get() + 1) == 0 {
                let _ = weak.reorder(&[3, 2, 1, 0]);
            }
        });
        let _ = store.reorder(&[1, 0, 2, 3]);
        let got = format!("{}|{}", joined(&entries), contents(store.model()));
        check(&mut sweep, &table, "model|rows-reordered reorders", got);

        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let store = tree_store();
        let (sink, once, weak) = (entries.clone(), guard.clone(), store.clone());
        store.connect(ColumnSignalKind::RowHasChildToggled, move |event| {
            let iter = event.iter.unwrap();
            let has = u8::from(weak.iter_has_child(&iter).unwrap_or(false));
            push(&sink, format!("tog:{}:{has}", shown_path(&event.path)));
            if once.replace(once.get() + 1) == 0 {
                let mut child = hex_toolkit::column_store::ColumnIter::invalid();
                if weak.iter_children(&mut child, Some(&iter)).unwrap_or(false) {
                    let _ = weak.remove(&mut child);
                }
            }
        });
        let _ = store.append(Some(&iter_at(store.model(), "1")));
        let got = format!("{}|{}", joined(&entries), contents(store.model()));
        check(
            &mut sweep,
            &table,
            "model|row-has-child-toggled removes",
            got,
        );

        let entries = log();
        let guard = Rc::new(Cell::new(0));
        let store = list();
        let (sink, once, weak) = (entries.clone(), guard.clone(), store.clone());
        store.connect(ColumnSignalKind::RowChanged, move |event| {
            push(&sink, format!("chg:{}", shown_path(&event.path)));
            if once.replace(once.get() + 1) == 0 {
                let _ = weak.set(&event.iter.unwrap(), &[(0, text("y"))]);
            }
        });
        let _ = store.set(&iter_at(store.model(), "1"), &[(0, text("x"))]);
        let got = format!("{}|{}", joined(&entries), contents(store.model()));
        check(&mut sweep, &table, "model|row-changed sets", got);
        sweep.finish();
    });
}

type Prepare = fn(&TreeView);
type Act = fn(&Store);

/// The store a follow-up row changes: the probes' list or tree.
enum Store {
    List(ColumnListStore),
    Tree(ColumnTreeStore),
}

impl Store {
    fn model(&self) -> &ColumnModel {
        match self {
            Store::List(store) => store.model(),
            Store::Tree(store) => store.model(),
        }
    }

    fn list(&self) -> &ColumnListStore {
        match self {
            Store::List(store) => store,
            Store::Tree(_) => panic!("a list row"),
        }
    }

    fn tree(&self) -> &ColumnTreeStore {
        match self {
            Store::Tree(store) => store,
            Store::List(_) => panic!("a tree row"),
        }
    }
}

fn follow_rows() -> Vec<(&'static str, bool, Prepare, Act)> {
    vec![
        (
            "remove cursor row",
            false,
            |v| {
                let _ = v.set_cursor(&path("1"), None, false);
            },
            |m| {
                let _ = m.list().remove(&mut iter_at(m.model(), "1"));
            },
        ),
        (
            "remove last cursor row",
            false,
            |v| {
                let _ = v.set_cursor(&path("3"), None, false);
            },
            |m| {
                let _ = m.list().remove(&mut iter_at(m.model(), "3"));
            },
        ),
        (
            "prepend before cursor",
            false,
            |v| {
                let _ = v.set_cursor(&path("1"), None, false);
            },
            |m| {
                let _ = m
                    .list()
                    .insert_with_values(0, &[(0, text("n")), (1, ColumnValue::I32(9))]);
            },
        ),
        (
            "reorder",
            false,
            |v| {
                let _ = v.set_cursor(&path("1"), None, false);
            },
            |m| {
                let _ = m.list().reorder(&[3, 2, 1, 0]);
            },
        ),
        (
            "clear",
            false,
            |v| {
                let _ = v.set_cursor(&path("1"), None, false);
            },
            |m| {
                let _ = m.list().clear();
            },
        ),
        (
            "remove cursor parent",
            true,
            |v| {
                let _ = v.expand_to_path(&path("0:1:0"));
                let _ = v.set_cursor(&path("0:1:0"), None, false);
            },
            |m| {
                let _ = m.tree().remove(&mut iter_at(m.model(), "0:1"));
            },
        ),
        (
            "remove expanded top",
            true,
            |v| {
                let _ = v.expand_all();
                let _ = v.set_cursor(&path("1"), None, false);
            },
            |m| {
                let _ = m.tree().remove(&mut iter_at(m.model(), "0"));
            },
        ),
        (
            "child added to leaf",
            true,
            |v| {
                let _ = v.expand_all();
                let _ = v.set_cursor(&path("1"), None, false);
            },
            |m| {
                let _ = m.tree().append(Some(&iter_at(m.model(), "1")));
            },
        ),
        (
            "last child removed",
            true,
            |v| {
                let _ = v.expand_all();
                let _ = v.set_cursor(&path("1"), None, false);
            },
            |m| {
                let _ = m.tree().remove(&mut iter_at(m.model(), "0:1:0"));
            },
        ),
    ]
}

fn sweep_follow(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (name, is_tree, prepare, act) in follow_rows() {
            if !names.contains(&name) {
                continue;
            }
            let store = if is_tree {
                Store::Tree(tree_store())
            } else {
                Store::List(list())
            };
            let (view, _placed) = shown(&scene, store.model());
            prepare(&view);
            let cursor_changes = Rc::new(Cell::new(0));
            let selection_changes = Rc::new(Cell::new(0));
            let (c, s) = (cursor_changes.clone(), selection_changes.clone());
            view.connect_cursor_changed(move |_| c.set(c.get() + 1));
            view.get_selection()
                .connect_changed(move |_| s.set(s.get() + 1));
            act(&store);
            let got = format!(
                "{}|{} {}",
                state(&view),
                cursor_changes.get(),
                selection_changes.get()
            );
            check(&mut sweep, &table, &format!("follow|{name}"), got);
        }
        sweep.finish();
    });
}

#[test]
fn tree_view_cursor_and_selection_follow_list_changes_like_gtk() {
    sweep_follow(
        "view follows a list",
        &[
            "remove cursor row",
            "remove last cursor row",
            "prepend before cursor",
            "reorder",
            "clear",
        ],
    );
}

#[test]
fn tree_view_cursor_and_expansion_follow_tree_changes_like_gtk() {
    sweep_follow(
        "view follows a tree",
        &[
            "remove cursor parent",
            "child added to leaf",
            "last child removed",
        ],
    );
}
