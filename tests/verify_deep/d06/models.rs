//! Module: hex_toolkit.tests.verify_deep.d06.models
//! Purpose: Verify row signal order, handler-visible state and re-entrant model edits.
//! Created: 2026-11-17
//! Architecture: ListStore/TreeStore scenarios run on ColumnListStore and ColumnTreeStore with
//! the d06 recorders; row references and their proxies run on the generic TreeModel, as
//! GtkTreeRowReference does. Handlers read the model while it emits to prove commit order.

use crate::deep_d06_harness::*;
use crate::fixture::NameLog;
use hex_toolkit::column_store::{
    COLUMN_MODEL_ITERS_PERSIST, ColumnListStore, ColumnSignalKind, ColumnSortColumn, ColumnValue,
};
use hex_toolkit::tree_model::{TreeModel, TreeRowReference, TreeRowReferenceProxy};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_path::TreePath;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;

#[test]
fn one_set_over_three_columns_emits_one_row_changed_with_every_value_committed() {
    let store = fruit_list();
    let log = NameLog::default();
    record_model(&store, "store", &log);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (sink, model) = (seen.clone(), store.model().clone());
    store.connect(ColumnSignalKind::RowChanged, move |event| {
        let iter = event.iter.expect("row-changed carries its iter");
        let values = model
            .get(&iter, &[NAME_COLUMN, NUMBER_COLUMN, FLAG_COLUMN])
            .unwrap();
        sink.borrow_mut().push(format!("{values:?}"));
    });
    let row = iter_at(&store, "3");
    store
        .set(
            &row,
            &[
                (NAME_COLUMN, text("kiwi")),
                (NUMBER_COLUMN, ColumnValue::I32(9)),
                (FLAG_COLUMN, ColumnValue::Bool(true)),
            ],
        )
        .unwrap();
    assert_eq!(take(&log), ["store:changed:3"]);
    assert_eq!(seen.borrow().len(), 1, "one row-changed for the whole set");
    let committed = &seen.borrow()[0];
    assert!(
        committed.contains("kiwi") && committed.contains("I32(9)") && committed.contains("true"),
        "the handler reads every new value: {committed}"
    );

    store
        .insert_with_values(
            1,
            &[
                (NAME_COLUMN, text("fig")),
                (NUMBER_COLUMN, ColumnValue::I32(6)),
            ],
        )
        .unwrap();
    assert_eq!(
        take(&log),
        ["store:inserted:1"],
        "insert_with_values emits row-inserted alone, never row-changed"
    );
}

#[test]
fn has_child_toggled_follows_the_committed_first_insert_and_last_removal() {
    let store = fruit_tree();
    let log = NameLog::default();
    record_model(&store, "tree", &log);
    let model = store.model().clone();
    let states = Rc::new(RefCell::new(Vec::new()));
    let sink = states.clone();
    let observed = model.clone();
    store.connect(ColumnSignalKind::RowHasChildToggled, move |event| {
        let iter = event.iter.expect("toggled carries the parent iter");
        sink.borrow_mut().push(format!(
            "toggled:{}:has-child={}",
            path_text(&event.path),
            observed.iter_has_child(&iter).unwrap()
        ));
    });
    let sink = states.clone();
    let observed = model.clone();
    store.connect(ColumnSignalKind::RowDeleted, move |event| {
        let parent = iter_at(&observed, "1");
        sink.borrow_mut().push(format!(
            "deleted:{}:siblings={}",
            path_text(&event.path),
            observed.iter_n_children(Some(&parent)).unwrap()
        ));
    });

    let leaf = iter_at(&model, "1:0");
    let child = store.append(Some(&leaf)).unwrap();
    assert_eq!(take(&log), ["tree:inserted:1:0:0", "tree:toggled:1:0"]);
    let mut doomed = child;
    assert!(!store.remove(&mut doomed).unwrap(), "no next sibling");
    assert!(!model.iter_is_valid(&child));
    assert_eq!(take(&log), ["tree:deleted:1:0:0", "tree:toggled:1:0"]);
    let mut last = iter_at(&model, "1:0");
    store.remove(&mut last).unwrap();
    assert_eq!(take(&log), ["tree:deleted:1:0", "tree:toggled:1"]);
    assert_eq!(
        states.borrow().as_slice(),
        [
            "toggled:1:0:has-child=true",
            "deleted:1:0:0:siblings=1",
            "toggled:1:0:has-child=false",
            "deleted:1:0:siblings=0",
            "toggled:1:has-child=false",
        ],
        "every handler sees the committed tree"
    );
}

#[test]
fn a_row_inserted_handler_that_inserts_nests_the_emission() {
    let store = ColumnListStore::new(&schema()).unwrap();
    let log = NameLog::default();
    let model = store.model().clone();
    let reentered = Rc::new(Cell::new(false));
    let (flag, writer) = (reentered.clone(), store.clone());
    store.connect(ColumnSignalKind::RowInserted, move |_| {
        if !flag.replace(true) {
            writer
                .insert_with_values(0, &[(NAME_COLUMN, text("nested"))])
                .unwrap();
        }
    });
    let (sink, observed) = (log.clone(), model.clone());
    store.connect(ColumnSignalKind::RowInserted, move |event| {
        let iter = event.iter.expect("row-inserted carries its iter");
        sink.push(&format!(
            "inserted:{}:{}",
            path_text(&event.path),
            name_of(&observed, &iter)
        ));
    });
    store
        .insert_with_values(-1, &[(NAME_COLUMN, text("outer"))])
        .unwrap();
    assert_eq!(
        log.names(),
        ["inserted:0:nested", "inserted:0:outer"],
        "the nested emission completes first; the outer one keeps its own path and iter"
    );
    assert_eq!(top_names(&model), ["nested", "outer"]);
    assert_eq!(
        store.get_flags() & COLUMN_MODEL_ITERS_PERSIST,
        COLUMN_MODEL_ITERS_PERSIST
    );
}

#[test]
fn a_row_deleted_handler_that_removes_again_sees_consistent_paths() {
    let store = named_list(&["a", "b", "c", "d"]);
    let model = store.model().clone();
    let log = NameLog::default();
    let (sink, writer) = (log.clone(), store.clone());
    store.connect(ColumnSignalKind::RowDeleted, move |event| {
        sink.push(&format!(
            "deleted:{}:left={:?}",
            path_text(&event.path),
            top_names(writer.model())
        ));
        if writer.len() == 3 {
            let mut first = iter_at(writer.model(), "0");
            writer.remove(&mut first).unwrap();
        }
    });
    let mut second = iter_at(&model, "1");
    assert!(store.remove(&mut second).unwrap());
    assert_eq!(
        log.names(),
        [
            "deleted:1:left=[\"a\", \"c\", \"d\"]",
            "deleted:0:left=[\"c\", \"d\"]"
        ]
    );
    assert_eq!(top_names(&model), ["c", "d"]);
    assert!(
        model.iter_is_valid(&second),
        "remove moved the iter to the next row, which survived"
    );
    assert_eq!(name_of(&model, &second), "c");
}

#[test]
fn rows_reordered_handlers_read_the_new_order_and_iters_persist() {
    let store = named_list(&["a", "b", "c"]);
    let model = store.model().clone();
    let c = iter_at(&model, "2");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (sink, observed) = (seen.clone(), model.clone());
    store.connect(ColumnSignalKind::RowsReordered, move |event| {
        sink.borrow_mut().push(format!(
            "{}:{:?}:{:?}",
            path_text(&event.path),
            event.old_positions.as_deref().unwrap_or_default(),
            top_names(&observed)
        ));
    });
    store.reorder(&[2, 0, 1]).unwrap();
    assert_eq!(
        seen.borrow().as_slice(),
        [":[2, 0, 1]:[\"c\", \"a\", \"b\"]"],
        "new_order[new] = old, delivered after the rows moved"
    );
    assert!(
        model.iter_is_valid(&c),
        "list iters persist across reorders"
    );
    assert_eq!(model.get_path(&c).unwrap(), path("0"));
    store.reorder(&[0, 1, 2]).unwrap();
    // GTK 3.24.52 signals an identity reorder too (V/probes/gtk-k05/store_sweep.out).
    assert_eq!(
        seen.borrow().len(),
        2,
        "an identity reorder is still signalled"
    );
}

#[test]
fn sorted_store_set_value_reports_the_row_before_and_after_the_resort() {
    let store = fruit_list();
    store
        .set_sort_column_id(
            ColumnSortColumn::Column(NUMBER_COLUMN),
            TreeSortOrder::Ascending,
        )
        .unwrap();
    assert_eq!(
        top_names(&store),
        ["apple", "banana", "cherry", "date", "elderberry"]
    );
    let log = NameLog::default();
    record_model(&store, "store", &log);
    let apple = iter_at(&store, "0");
    store
        .set_value(&apple, NUMBER_COLUMN, ColumnValue::I32(7))
        .unwrap();
    // gtk_list_store_sort_iter_changed announces the row where it was before moving it;
    // gtk_list_store_set_value then reports it again where it landed.
    assert_eq!(
        take(&log),
        [
            "store:changed:0",
            "store:reordered:[1, 2, 3, 4, 0]",
            "store:changed:4"
        ]
    );
    assert!(store.iter_is_valid(&apple));
    assert_eq!(store.get_path(&apple).unwrap(), path("4"));
    store
        .insert_with_values(
            -1,
            &[
                (NAME_COLUMN, text("fig")),
                (NUMBER_COLUMN, ColumnValue::I32(0)),
            ],
        )
        .unwrap();
    assert_eq!(
        take(&log),
        ["store:inserted:0"],
        "insert_with_values places the row by the sort key with one row-inserted"
    );
}

#[test]
fn row_references_follow_inserts_reorders_and_die_with_their_row() {
    let model: TreeModel<String> = TreeModel::new();
    let a = model.append(None, "a".to_owned()).unwrap();
    let b = model.append(None, "b".to_owned()).unwrap();
    let b0 = model.append(Some(b), "b0".to_owned()).unwrap();
    let reference = TreeRowReference::new(&model, &path("1:0")).unwrap();
    let copy = reference.copy().expect("a valid reference copies");
    assert_eq!(reference.path(), Some(path("1:0")));
    model.prepend(None, "first".to_owned()).unwrap();
    assert_eq!(reference.path(), Some(path("2:0")), "inserts shift it");
    model.reorder(None, &[2, 0, 1]).unwrap();
    assert_eq!(reference.path(), Some(path("0:0")), "reorders carry it");
    assert_eq!(*reference.get().unwrap().value, "b0");
    model.remove(a).unwrap();
    assert_eq!(copy.path(), Some(path("0:0")), "copies move independently");
    model.remove(b).unwrap();
    assert!(
        !reference.valid() && !copy.valid(),
        "removing the parent kills the row"
    );
    assert_eq!(reference.path(), None);
    assert!(reference.get().is_err());
    assert!(
        reference.copy().is_none(),
        "an invalid reference copies to NULL"
    );
    assert!(model.validate(b0).is_err());
    assert!(TreeRowReference::new(&model, &path("5")).is_err());
}

#[test]
fn proxy_references_change_only_through_the_proxy_notifications() {
    let model: TreeModel<String> = TreeModel::new();
    for name in ["a", "b", "c"] {
        model.append(None, name.to_owned()).unwrap();
    }
    let b = model.resolve_path(&path("1")).unwrap();
    model.append(Some(b), "b0".to_owned()).unwrap();
    let proxy = TreeRowReferenceProxy::new();
    let row = TreeRowReference::new_proxy(&proxy, &model, &path("1:0")).unwrap();
    let sibling = TreeRowReference::new_proxy(&proxy, &model, &path("2")).unwrap();
    model.prepend(None, "z".to_owned()).unwrap();
    assert_eq!(
        row.path(),
        Some(path("1:0")),
        "proxy references ignore the model itself"
    );
    TreeRowReference::<String>::inserted(&proxy, &path("0")).unwrap();
    assert_eq!(row.path(), Some(path("2:0")));
    assert_eq!(sibling.path(), Some(path("3")));
    TreeRowReference::<String>::reordered(&proxy, &TreePath::new(), &[3, 2, 1, 0]).unwrap();
    assert_eq!(row.path(), Some(path("1:0")), "new_order[new] = old");
    assert_eq!(sibling.path(), Some(path("0")));
    TreeRowReference::<String>::deleted(&proxy, &path("1")).unwrap();
    assert!(!row.valid(), "deleting an ancestor invalidates it");
    assert_eq!(sibling.path(), Some(path("0")));
    TreeRowReference::<String>::deleted(&proxy, &path("0")).unwrap();
    assert!(!sibling.valid());
    assert!(TreeRowReference::<String>::reordered(&proxy, &TreePath::new(), &[0, 0]).is_err());
    assert!(TreeRowReference::<String>::inserted(&proxy, &TreePath::new()).is_err());
}

#[test]
fn tree_paths_keep_gtk_arithmetic_at_the_boundaries() {
    let mut first = TreePath::new_first();
    assert!(!first.prev(), "no row before the first");
    assert_eq!(first, path("0"));
    assert!(first.up(), "up from depth one leaves the empty path");
    assert_eq!(first.depth(), 0);
    assert!(!first.up(), "the empty path cannot go up");
    assert_eq!(first.to_path_string(), None);
    assert!(first.next().is_err(), "next needs a depth");
    first.down();
    assert_eq!(first, path("0"));
    let mut deep = path("3:4");
    deep.prepend_index(1);
    assert_eq!(path_text(&deep), "1:3:4");
    let mut max = TreePath::from_indices(&[i32::MAX]).unwrap();
    assert!(max.next().is_err(), "next refuses to overflow");
    assert_eq!(max.indices(), [i32::MAX]);

    assert_eq!(path("1").compare(&path("1:0")).unwrap(), Ordering::Less);
    assert_eq!(path("1:0").compare(&path("2")).unwrap(), Ordering::Less);
    assert_eq!(path("2:5").compare(&path("2:5")).unwrap(), Ordering::Equal);
    assert!(path("1").compare(&TreePath::new()).is_err());
    assert!(path("1").is_ancestor(&path("1:0:2")));
    assert!(
        !path("1").is_ancestor(&path("1")),
        "a path is not its own ancestor"
    );
    assert!(!path("1").is_ancestor(&path("10:0")));
    assert!(path("1:0:2").is_descendant(&path("1")));
    for bad in ["", "a", "1:-2", "1::2", "1 :2"] {
        assert!(TreePath::from_string(bad).is_err(), "{bad:?} is rejected");
    }
    assert_eq!(
        TreePath::new_from_indices(&[2, -5, 3, -1, 9]).unwrap(),
        path("2:3"),
        "the variadic form stops at -1"
    );
    assert!(TreePath::new_from_indices(&[2, 3]).is_err());
}

#[test]
fn handlers_removed_or_blocked_inside_an_emission_are_skipped() {
    let store = named_list(&["a"]);
    let log = NameLog::default();
    let later = Rc::new(Cell::new(None));
    let (sink, writer, target) = (log.clone(), store.clone(), later.clone());
    store.connect(ColumnSignalKind::RowChanged, move |_| {
        sink.push("first");
        if let Some(handler) = target.take() {
            assert!(writer.disconnect(ColumnSignalKind::RowChanged, handler));
            let sink = sink.clone();
            writer.connect(ColumnSignalKind::RowChanged, move |_| sink.push("added"));
        }
    });
    let sink = log.clone();
    later.set(Some(
        store.connect(ColumnSignalKind::RowChanged, move |_| sink.push("second")),
    ));
    let row = iter_at(&store, "0");
    store.set_value(&row, NAME_COLUMN, text("b")).unwrap();
    assert_eq!(
        take(&log),
        ["first"],
        "the removed handler is skipped and the new one waits for the next emission"
    );
    store.set_value(&row, NAME_COLUMN, text("c")).unwrap();
    assert_eq!(take(&log), ["first", "added"]);
}
