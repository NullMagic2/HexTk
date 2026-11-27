//! Module: hex_toolkit.tests.verify_v12_tree.store
//! Purpose: Verify ListStore/TreeStore rows, values, iterators and row signal order.
//! Created: 2026-11-13
//! Architecture: Stores are driven through ColumnListStore and ColumnTreeStore; recorders
//! compare emitted row-inserted/changed/deleted/has-child-toggled/reordered traces with GTK.

use super::common::*;
use hex_toolkit::column_store::{
    COLUMN_MODEL_ITERS_PERSIST, COLUMN_MODEL_LIST_ONLY, ColumnSignalKind,
};
use hex_toolkit::{
    ColumnIter, ColumnListStore, ColumnSortColumn, ColumnSortFunc, ColumnStoreError,
    ColumnTreeStore, ColumnType, ColumnValue, TreeSortOrder,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[test]
fn list_constructors_validate_schema_and_report_columns() {
    let store = ColumnListStore::new(&schema()).unwrap();
    assert_eq!(store.get_n_columns(), 3);
    assert_eq!(
        store.get_column_type(NUMBER_COLUMN).unwrap(),
        ColumnType::I32
    );
    assert_eq!(
        store.get_column_type(9),
        Err(ColumnStoreError::InvalidColumn)
    );
    assert_eq!(
        store.get_flags(),
        COLUMN_MODEL_ITERS_PERSIST | COLUMN_MODEL_LIST_ONLY
    );
    assert!(store.is_empty());
    let other = ColumnListStore::newv(&[ColumnType::F64]).unwrap();
    assert_eq!(other.get_n_columns(), 1);
    assert!(matches!(
        ColumnListStore::new(&[]),
        Err(ColumnStoreError::InvalidColumns)
    ));
    assert!(matches!(
        ColumnListStore::newv(&[]),
        Err(ColumnStoreError::InvalidColumns)
    ));
    let tree = ColumnTreeStore::new(&schema()).unwrap();
    assert_eq!(tree.get_flags(), COLUMN_MODEL_ITERS_PERSIST);
    assert!(ColumnTreeStore::newv(&[ColumnType::String]).is_ok());
    assert!(ColumnTreeStore::new(&[]).is_err());
    drop(store);
    drop(tree);
}

#[test]
fn set_column_types_only_before_rows_or_use() {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    store
        .set_column_types(&[ColumnType::I32, ColumnType::Bool])
        .unwrap();
    assert_eq!(
        store.set_column_types(&[]),
        Err(ColumnStoreError::InvalidColumns)
    );
    store.append().unwrap();
    assert_eq!(
        store.set_column_types(&[ColumnType::String]),
        Err(ColumnStoreError::SchemaFrozen)
    );
    let tree = ColumnTreeStore::new(&[ColumnType::String]).unwrap();
    tree.set_column_types(&[ColumnType::U64]).unwrap();
    assert_eq!(tree.get_column_type(0).unwrap(), ColumnType::U64);
    let _ = tree.get_n_columns();
    assert_eq!(
        tree.set_column_types(&[ColumnType::String]),
        Err(ColumnStoreError::SchemaFrozen)
    );
}

#[test]
fn list_append_prepend_insert_emit_inserted_at_final_position() {
    let store = ColumnListStore::new(&schema()).unwrap();
    let trace = record(&store);
    let first = store.append().unwrap();
    store.set_value(&first, NAME_COLUMN, text("b")).unwrap();
    let front = store.prepend().unwrap();
    store.set_value(&front, NAME_COLUMN, text("a")).unwrap();
    let huge = store.insert(1000).unwrap();
    store.set_value(&huge, NAME_COLUMN, text("d")).unwrap();
    let middle = store.insert(2).unwrap();
    store.set_value(&middle, NAME_COLUMN, text("c")).unwrap();
    let negative = store.insert(-7).unwrap();
    store.set_value(&negative, NAME_COLUMN, text("e")).unwrap();
    assert_eq!(top_names(&store), ["a", "b", "c", "d", "e"]);
    assert_eq!(
        take(&trace),
        [
            "inserted:0",
            "changed:0",
            "inserted:0",
            "changed:0",
            "inserted:2",
            "changed:2",
            "inserted:2",
            "changed:2",
            "inserted:4",
            "changed:4"
        ]
    );
    let new_row = store.append().unwrap();
    assert_eq!(
        shown_all(
            &store
                .get(&new_row, &[NAME_COLUMN, NUMBER_COLUMN, FLAG_COLUMN])
                .unwrap()
        ),
        ["str:<none>", "i32:0", "bool:false"]
    );
}

#[test]
fn insert_with_values_emits_only_row_inserted() {
    let store = ColumnListStore::new(&schema()).unwrap();
    let trace = record(&store);
    let iter = store
        .insert_with_values(
            0,
            &[
                (NAME_COLUMN, text("x")),
                (NUMBER_COLUMN, ColumnValue::I32(7)),
            ],
        )
        .unwrap();
    let iter_v = store
        .insert_with_valuesv(
            5,
            &[NUMBER_COLUMN, NAME_COLUMN],
            &[ColumnValue::I32(9), text("y")],
        )
        .unwrap();
    assert_eq!(take(&trace), ["inserted:0", "inserted:1"]);
    assert_eq!(
        shown(&store.get_value(&iter, NUMBER_COLUMN).unwrap()),
        "i32:7"
    );
    assert_eq!(
        shown_all(&store.get(&iter_v, &[NAME_COLUMN, NUMBER_COLUMN]).unwrap()),
        ["str:y", "i32:9"]
    );
    assert!(
        store
            .insert_with_valuesv(0, &[NAME_COLUMN], &[text("a"), text("b")])
            .is_err()
    );
    assert_eq!(
        store
            .insert_with_values(0, &[(7, text("bad"))])
            .unwrap_err(),
        ColumnStoreError::InvalidColumn
    );
    assert_eq!(
        store
            .insert_with_values(0, &[(FLAG_COLUMN, text("true"))])
            .unwrap_err(),
        ColumnStoreError::TypeMismatch
    );
    assert_eq!(store.len(), 2);
    assert!(take(&trace).is_empty());
    let converted = store
        .insert_with_values(-1, &[(NAME_COLUMN, ColumnValue::Bool(true))])
        .unwrap();
    assert_eq!(
        shown(&store.get_value(&converted, NAME_COLUMN).unwrap()),
        "str:TRUE"
    );
    assert_eq!(take(&trace), ["inserted:2"]);
}

#[test]
fn list_insert_before_and_after_follow_sibling_rules() {
    let store = fruit_list();
    let trace = record(&store);
    let second = iter_at(&store, &[1]);
    let before = store.insert_before(Some(&second)).unwrap();
    assert_eq!(store.get_path(&before).unwrap(), path(&[1]));
    let after = store.insert_after(Some(&second)).unwrap();
    assert_eq!(store.get_path(&after).unwrap(), path(&[3]));
    let tail = store.insert_before(None).unwrap();
    assert_eq!(store.get_path(&tail).unwrap(), path(&[7]));
    let head = store.insert_after(None).unwrap();
    assert_eq!(store.get_path(&head).unwrap(), path(&[0]));
    assert_eq!(
        take(&trace),
        ["inserted:1", "inserted:3", "inserted:7", "inserted:0"]
    );
    let foreign = fruit_list();
    let alien = iter_at(&foreign, &[0]);
    assert!(store.insert_before(Some(&ColumnIter::invalid())).is_err());
    assert!(store.insert_after(Some(&alien)).is_err());
    assert_eq!(store.len(), 9);
}

#[test]
fn set_value_set_and_valuesv_emit_one_changed_and_convert() {
    let store = fruit_list();
    let trace = record(&store);
    let iter = iter_at(&store, &[2]);
    store.set_value(&iter, NAME_COLUMN, text("fig")).unwrap();
    store
        .set(
            &iter,
            &[
                (NAME_COLUMN, text("grape")),
                (NUMBER_COLUMN, ColumnValue::I32(8)),
            ],
        )
        .unwrap();
    store
        .set_valuesv(&iter, &[(FLAG_COLUMN, ColumnValue::Bool(false))])
        .unwrap();
    store
        .set_valist(&iter, &[(NUMBER_COLUMN, ColumnValue::U8(12))])
        .unwrap();
    assert_eq!(
        take(&trace),
        ["changed:2", "changed:2", "changed:2", "changed:2"]
    );
    assert_eq!(
        shown(&store.get_value(&iter, NUMBER_COLUMN).unwrap()),
        "i32:12"
    );
    assert_eq!(
        shown(&store.get_value(&iter, NAME_COLUMN).unwrap()),
        "str:grape"
    );
    assert_eq!(
        shown_all(&store.get_valist(&iter, &[FLAG_COLUMN]).unwrap()),
        ["bool:false"]
    );
    assert_eq!(
        store.set_value(&iter, 3, text("x")),
        Err(ColumnStoreError::InvalidColumn)
    );
    assert_eq!(
        store.set_value(&iter, FLAG_COLUMN, text("x")),
        Err(ColumnStoreError::TypeMismatch)
    );
    assert_eq!(
        store.set_value(&ColumnIter::invalid(), NAME_COLUMN, text("x")),
        Err(ColumnStoreError::InvalidIter)
    );
    assert!(store.get_value(&iter, 3).is_err());
    assert!(take(&trace).is_empty());
}

#[test]
fn list_remove_advances_iter_and_invalidates_removed_row() {
    let store = fruit_list();
    let trace = record(&store);
    let mut iter = iter_at(&store, &[1]);
    let removed = iter;
    assert!(store.remove(&mut iter).unwrap());
    assert_eq!(store.get_path(&iter).unwrap(), path(&[1]));
    assert!(!store.iter_is_valid(&removed));
    let mut last = iter_at(&store, &[3]);
    assert!(!store.remove(&mut last).unwrap());
    assert!(!store.iter_is_valid(&last));
    assert_eq!(take(&trace), ["deleted:1", "deleted:3"]);
    assert_eq!(top_names(&store), ["cherry", "elderberry", "banana"]);
    let mut stale = removed;
    assert!(store.remove(&mut stale).is_err());
    assert!(store.get_path(&removed).is_err());
    assert!(take(&trace).is_empty());
}

#[test]
fn list_clear_emits_deleted_from_front_per_row() {
    let store = fruit_list();
    let trace = record(&store);
    let held = iter_at(&store, &[4]);
    store.clear().unwrap();
    assert_eq!(take(&trace), ["deleted:0"; 5]);
    assert!(store.is_empty());
    assert!(!store.iter_is_valid(&held));
    store.clear().unwrap();
    assert!(take(&trace).is_empty());
}

#[test]
fn list_reorder_swap_and_moves_emit_rows_reordered_new_order() {
    let store = fruit_list();
    let trace = record(&store);
    store.reorder(&[4, 3, 2, 1, 0]).unwrap();
    assert_eq!(
        top_names(&store),
        ["date", "banana", "elderberry", "apple", "cherry"]
    );
    assert_eq!(take(&trace), ["reordered:[4, 3, 2, 1, 0]"]);
    let first = iter_at(&store, &[0]);
    let third = iter_at(&store, &[2]);
    store.swap(&first, &third).unwrap();
    assert_eq!(top_names(&store)[..3], ["elderberry", "banana", "date"]);
    assert_eq!(take(&trace), ["reordered:[2, 1, 0, 3, 4]"]);
    store.swap(&first, &first).unwrap();
    assert!(take(&trace).is_empty());
    let last = iter_at(&store, &[4]);
    store
        .move_before(&last, Some(&iter_at(&store, &[0])))
        .unwrap();
    assert_eq!(take(&trace), ["reordered:[4, 0, 1, 2, 3]"]);
    let head = iter_at(&store, &[0]);
    store.move_after(&head, None).unwrap();
    // GTK signals a move in place too (V/probes/gtk-k05/store_sweep.out).
    assert_eq!(take(&trace), ["reordered:[0, 1, 2, 3, 4]"]);
    store.move_before(&head, None).unwrap();
    assert_eq!(top_names(&store)[4], "cherry");
    assert_eq!(take(&trace), ["reordered:[1, 2, 3, 4, 0]"]);
    store.move_after(&head, None).unwrap();
    assert_eq!(top_names(&store)[0], "cherry");
    assert_eq!(take(&trace), ["reordered:[4, 0, 1, 2, 3]"]);
    store.move_after(&head, Some(&head)).unwrap();
    assert_eq!(take(&trace), ["reordered:[0, 1, 2, 3, 4]"]);
    let before = top_names(&store);
    assert!(store.reorder(&[0, 0, 1, 2, 3]).is_err());
    assert!(store.reorder(&[0, 1]).is_err());
    assert!(store.reorder(&[0, 1, 2, 3, 5]).is_err());
    assert_eq!(top_names(&store), before);
    assert!(take(&trace).is_empty());
    assert!(store.swap(&ColumnIter::invalid(), &first).is_err());
}

#[test]
fn iterators_walk_list_and_reject_foreign_or_stale_iters() {
    let store = fruit_list();
    let mut iter = ColumnIter::invalid();
    assert!(store.get_iter_first(&mut iter).unwrap());
    let mut count = 1;
    while store.iter_next(&mut iter).unwrap() {
        count += 1;
    }
    assert_eq!(count, 5);
    assert!(!store.iter_is_valid(&iter));
    let mut back = iter_at(&store, &[4]);
    assert!(store.iter_previous(&mut back).unwrap());
    assert_eq!(store.get_string_from_iter(&back).unwrap(), "3");
    let mut first = iter_at(&store, &[0]);
    assert!(!store.iter_previous(&mut first).unwrap());
    let mut child = ColumnIter::invalid();
    let row = iter_at(&store, &[0]);
    assert!(!store.iter_children(&mut child, Some(&row)).unwrap());
    assert!(!store.iter_has_child(&row).unwrap());
    assert_eq!(store.iter_n_children(Some(&row)).unwrap(), 0);
    assert_eq!(store.iter_n_children(None).unwrap(), 5);
    assert!(store.iter_nth_child(&mut child, None, 4).unwrap());
    assert!(!store.iter_nth_child(&mut child, None, 5).unwrap());
    let mut parent = ColumnIter::invalid();
    assert!(!store.iter_parent(&mut parent, &row).unwrap());
    assert!(store.get_iter_from_string(&mut child, "2").unwrap());
    assert_eq!(name_at(&store, &[2]).unwrap(), "elderberry");
    assert!(!store.get_iter_from_string(&mut child, "9").unwrap());
    assert!(store.get_iter_from_string(&mut child, "x:1").is_err());
    // gtk_list_store_get_iter reads the first index only (V/probes/gtk-k05/model_iface.out).
    assert!(store.get_iter(&mut child, &path(&[0, 1])).unwrap());
    store.ref_node(&row).unwrap();
    store.unref_node(&row).unwrap();
    assert!(store.ref_node(&ColumnIter::invalid()).is_err());
    let tree = fruit_tree();
    let tree_row = iter_at(&tree, &[0]);
    assert_eq!(
        store.get_path(&tree_row),
        Err(ColumnStoreError::ForeignIter)
    );
    let mut invalid = ColumnIter::invalid();
    assert!(store.iter_next(&mut invalid).is_err());
}

#[test]
fn foreach_visits_depth_first_and_stops_on_true() {
    let tree = fruit_tree();
    assert_eq!(
        names(&tree),
        ["0=a", "0:0=a0", "0:1=a1", "0:1:0=a1x", "1=b", "1:0=b0"]
    );
    let visited = Cell::new(0);
    tree.foreach(|_, path, _| {
        visited.set(visited.get() + 1);
        path_text(path) == "0:1"
    })
    .unwrap();
    assert_eq!(visited.get(), 3);
    let empty = ColumnListStore::new(&schema()).unwrap();
    empty.foreach(|_, _, _| panic!("no rows")).unwrap();
}

#[test]
fn tree_first_child_and_last_removal_toggle_parent() {
    let store = ColumnTreeStore::new(&schema()).unwrap();
    let trace = record(&store);
    let parent = store.append(None).unwrap();
    let child = store.append(Some(&parent)).unwrap();
    let second = store.prepend(Some(&parent)).unwrap();
    assert_eq!(
        take(&trace),
        ["inserted:0", "inserted:0:0", "toggled:0", "inserted:0:0"]
    );
    assert!(store.iter_has_child(&parent).unwrap());
    assert_eq!(store.iter_depth(&child).unwrap(), 1);
    assert!(store.is_ancestor(&parent, &child).unwrap());
    assert!(!store.is_ancestor(&child, &parent).unwrap());
    let mut remove = second;
    assert!(store.remove(&mut remove).unwrap());
    assert_eq!(remove, child);
    let mut remove = child;
    assert!(!store.remove(&mut remove).unwrap());
    assert_eq!(take(&trace), ["deleted:0:0", "deleted:0:0", "toggled:0"]);
    assert!(!store.iter_has_child(&parent).unwrap());
}

#[test]
fn tree_remove_parent_drops_subtree_and_reports_one_deletion() {
    let store = fruit_tree();
    let trace = record(&store);
    let grandchild = iter_at(&store, &[0, 1, 0]);
    let mut parent = iter_at(&store, &[0]);
    assert!(store.remove(&mut parent).unwrap());
    assert_eq!(store.get_path(&parent).unwrap(), path(&[0]));
    assert!(!store.iter_is_valid(&grandchild));
    assert_eq!(take(&trace), ["deleted:0"]);
    assert_eq!(names(&store), ["0=b", "0:0=b0"]);
}

#[test]
fn tree_clear_removes_children_first_with_toggles() {
    let store = fruit_tree();
    let trace = record(&store);
    store.clear().unwrap();
    assert!(store.is_empty());
    assert_eq!(
        take(&trace),
        [
            "deleted:0:0",
            "deleted:0:0:0",
            "toggled:0:0",
            "deleted:0:0",
            "toggled:0",
            "deleted:0",
            "deleted:0:0",
            "toggled:0",
            "deleted:0"
        ]
    );
}

#[test]
fn tree_insert_variants_with_parent_and_sibling() {
    let store = fruit_tree();
    let trace = record(&store);
    let parent = iter_at(&store, &[1]);
    let sibling = iter_at(&store, &[1, 0]);
    let before = store.insert_before(Some(&parent), Some(&sibling)).unwrap();
    assert_eq!(store.get_path(&before).unwrap(), path(&[1, 0]));
    let after = store.insert_after(None, Some(&sibling)).unwrap();
    assert_eq!(store.get_path(&after).unwrap(), path(&[1, 2]));
    let appended = store.insert_before(Some(&parent), None).unwrap();
    assert_eq!(store.get_path(&appended).unwrap(), path(&[1, 3]));
    let prepended = store.insert_after(Some(&parent), None).unwrap();
    assert_eq!(store.get_path(&prepended).unwrap(), path(&[1, 0]));
    let with_values = store
        .insert_with_valuesv(Some(&parent), 1, &[NAME_COLUMN], &[text("mid")])
        .unwrap();
    assert_eq!(store.get_path(&with_values).unwrap(), path(&[1, 1]));
    let positioned = store.insert(Some(&parent), 99).unwrap();
    assert_eq!(store.get_path(&positioned).unwrap(), path(&[1, 6]));
    assert_eq!(
        take(&trace),
        [
            "inserted:1:0",
            "inserted:1:2",
            "inserted:1:3",
            "inserted:1:0",
            "inserted:1:1",
            "inserted:1:6"
        ]
    );
    let other_parent = iter_at(&store, &[0]);
    assert!(
        store
            .insert_before(Some(&other_parent), Some(&sibling))
            .is_err()
    );
    assert!(store.insert(Some(&ColumnIter::invalid()), 0).is_err());
    assert!(take(&trace).is_empty());
}

#[test]
fn tree_reorder_swap_move_emit_reordered_with_parent_path() {
    let store = fruit_tree();
    let a = iter_at(&store, &[0]);
    store.append(Some(&a)).unwrap();
    let trace = record(&store);
    store.reorder(Some(&a), &[2, 0, 1]).unwrap();
    assert_eq!(take(&trace), ["reordered:0[2, 0, 1]"]);
    assert_eq!(name_at(&store, &[0, 1]).unwrap(), "a0");
    let first = iter_at(&store, &[0, 0]);
    let third = iter_at(&store, &[0, 2]);
    store.swap(&first, &third).unwrap();
    assert_eq!(take(&trace), ["reordered:0[2, 1, 0]"]);
    store.move_after(&first, None).unwrap();
    assert_eq!(store.get_path(&first).unwrap(), path(&[0, 0]));
    take(&trace);
    store.move_before(&first, None).unwrap();
    assert_eq!(store.get_path(&first).unwrap(), path(&[0, 2]));
    assert_eq!(take(&trace), ["reordered:0[1, 2, 0]"]);
    store.reorder(None, &[1, 0]).unwrap();
    assert_eq!(take(&trace), ["reordered:[1, 0]"]);
    let b0 = iter_at(&store, &[0, 0]);
    let a_child = iter_at(&store, &[1, 0]);
    assert!(store.swap(&b0, &a_child).is_err());
    assert!(store.move_before(&b0, Some(&a_child)).is_err());
    assert!(store.reorder(Some(&a), &[0]).is_err());
    assert!(take(&trace).is_empty());
}

#[test]
fn sorted_list_places_rows_and_emits_sort_column_changed() {
    let store = fruit_list();
    let trace = record(&store);
    let sort_events = Rc::new(RefCell::new(Vec::new()));
    let sink = sort_events.clone();
    store.connect_sort_column_changed(move |selection| sink.borrow_mut().push(*selection));
    assert_eq!(
        store.get_sort_column_id().column,
        ColumnSortColumn::Unsorted
    );
    store
        .set_sort_column_id(
            ColumnSortColumn::Column(NAME_COLUMN),
            TreeSortOrder::Ascending,
        )
        .unwrap();
    assert_eq!(
        top_names(&store),
        ["apple", "banana", "cherry", "date", "elderberry"]
    );
    assert_eq!(take(&trace), ["reordered:[1, 3, 0, 4, 2]"]);
    assert_eq!(sort_events.borrow().len(), 1);
    store
        .set_sort_column_id(
            ColumnSortColumn::Column(NAME_COLUMN),
            TreeSortOrder::Ascending,
        )
        .unwrap();
    assert_eq!(sort_events.borrow().len(), 1);
    store
        .insert_with_values(0, &[(NAME_COLUMN, text("blueberry"))])
        .unwrap();
    assert_eq!(take(&trace), ["inserted:2"]);
    let twin = store
        .insert_with_values(0, &[(NAME_COLUMN, text("banana"))])
        .unwrap();
    assert_eq!(store.get_path(&twin).unwrap(), path(&[2]));
    assert_eq!(take(&trace), ["inserted:2"]);
    let mut twin = twin;
    store.remove(&mut twin).unwrap();
    take(&trace);
    let iter = iter_at(&store, &[0]);
    store
        .set_value(&iter, NAME_COLUMN, text("zucchini"))
        .unwrap();
    assert_eq!(store.get_path(&iter).unwrap(), path(&[5]));
    let after = take(&trace);
    assert_eq!(after[0], "changed:0");
    assert!(after[1].starts_with("reordered:"));
    assert_eq!(
        store.reorder(&[0, 1, 2, 3, 4, 5]),
        Err(ColumnStoreError::SortedStore)
    );
    store
        .set_sort_column_id(
            ColumnSortColumn::Column(NAME_COLUMN),
            TreeSortOrder::Descending,
        )
        .unwrap();
    assert_eq!(top_names(&store)[0], "zucchini");
    assert_eq!(sort_events.borrow().len(), 2);
    assert_eq!(sort_events.borrow()[1].order, TreeSortOrder::Descending);
    assert!(
        store
            .set_sort_column_id(ColumnSortColumn::Column(7), TreeSortOrder::Ascending)
            .is_err()
    );
}

#[test]
fn custom_sort_func_and_default_sort_func() {
    let store = fruit_list();
    let calls = Rc::new(Cell::new(0));
    let counted = calls.clone();
    store
        .set_sort_func(
            NUMBER_COLUMN,
            ColumnSortFunc::new(move |model, a, b| {
                counted.set(counted.get() + 1);
                let value = |iter| match model.get_value(iter, NUMBER_COLUMN).unwrap() {
                    ColumnValue::I32(number) => number,
                    _ => 0,
                };
                value(b).cmp(&value(a))
            }),
        )
        .unwrap();
    assert_eq!(calls.get(), 0);
    store
        .set_sort_column_id(
            ColumnSortColumn::Column(NUMBER_COLUMN),
            TreeSortOrder::Ascending,
        )
        .unwrap();
    assert!(calls.get() > 0);
    assert_eq!(
        top_names(&store),
        ["elderberry", "date", "cherry", "banana", "apple"]
    );
    assert!(
        store
            .set_sort_func(9, ColumnSortFunc::new(|_, _, _| std::cmp::Ordering::Equal))
            .is_err()
    );
    assert!(!store.has_default_sort_func());
    assert_eq!(
        store.set_sort_column_id(ColumnSortColumn::Default, TreeSortOrder::Ascending),
        Err(ColumnStoreError::MissingSortFunction)
    );
    store
        .set_default_sort_func(Some(ColumnSortFunc::new(|model, a, b| {
            let name = |iter| shown(&model.get_value(iter, NAME_COLUMN).unwrap());
            name(a).len().cmp(&name(b).len())
        })))
        .unwrap();
    assert!(store.has_default_sort_func());
    store
        .set_sort_column_id(ColumnSortColumn::Default, TreeSortOrder::Ascending)
        .unwrap();
    assert_eq!(top_names(&store)[0], "date");
    store.set_default_sort_func(None).unwrap();
    assert!(!store.has_default_sort_func());
}

#[test]
fn sort_column_changed_handler_may_reenter_and_disconnect() {
    let store = fruit_list();
    let model = store.model().clone();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    let handler = Rc::new(Cell::new(None));
    let own = handler.clone();
    let id = store.connect_sort_column_changed(move |selection| {
        sink.borrow_mut().push(selection.column);
        if let Some(id) = own.take() {
            assert!(model.disconnect_sort_column_changed(id));
        }
        let _ = model.get_sort_column_id();
    });
    handler.set(Some(id));
    store.sort_column_changed();
    store.sort_column_changed();
    assert_eq!(*seen.borrow(), [ColumnSortColumn::Unsorted]);
    assert!(!store.disconnect_sort_column_changed(id));
}

#[test]
fn row_handlers_reenter_store_and_disconnect_during_emission() {
    let store = fruit_list();
    let model = store.model().clone();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    store.connect(ColumnSignalKind::RowInserted, move |event| {
        let iter = event.iter.expect("inserted row iter");
        assert!(model.iter_is_valid(&iter));
        sink.borrow_mut().push(path_text(&event.path));
        if model.len() < 8 {
            let list = ColumnListStore::new(&schema()).unwrap();
            drop(list);
        }
    });
    let reentrant = store.clone();
    let deleting = Rc::new(Cell::new(false));
    let guard = deleting.clone();
    let deleted = store.connect(ColumnSignalKind::RowChanged, move |event| {
        if guard.replace(true) {
            return;
        }
        let mut iter = event.iter.unwrap();
        assert!(reentrant.remove(&mut iter).is_ok());
    });
    let iter = store.append().unwrap();
    store.set_value(&iter, NAME_COLUMN, text("kiwi")).unwrap();
    assert_eq!(*seen.borrow(), ["5"]);
    assert!(!store.iter_is_valid(&iter));
    assert_eq!(store.len(), 5);
    assert!(store.disconnect(ColumnSignalKind::RowChanged, deleted));
    assert!(!store.disconnect(ColumnSignalKind::RowChanged, deleted));
}

#[test]
fn manual_row_signal_emitters_validate_inputs() {
    let store = fruit_list();
    let trace = record(&store);
    let iter = iter_at(&store, &[1]);
    store.row_changed(&path(&[1]), &iter).unwrap();
    store.row_inserted(&path(&[1]), &iter).unwrap();
    store.row_has_child_toggled(&path(&[1]), &iter).unwrap();
    store.row_deleted(&path(&[3])).unwrap();
    store
        .rows_reordered(&path(&[]), None, &[1, 0, 2, 3, 4])
        .unwrap();
    store
        .rows_reordered_with_length(&path(&[]), None, &[0, 1, 2, 3, 4], 5)
        .unwrap();
    assert_eq!(
        take(&trace),
        [
            "changed:1",
            "inserted:1",
            "toggled:1",
            "deleted:3",
            "reordered:[1, 0, 2, 3, 4]",
            "reordered:[0, 1, 2, 3, 4]"
        ]
    );
    assert!(store.row_changed(&path(&[2]), &iter).is_err());
    assert!(store.row_deleted(&path(&[])).is_err());
    assert_eq!(
        store.rows_reordered(&path(&[]), None, &[0, 0, 1, 2, 3]),
        Err(ColumnStoreError::InvalidPermutation)
    );
    assert!(
        store
            .rows_reordered_with_length(&path(&[]), None, &[0, 1, 2, 3, 4], 4)
            .is_err()
    );
    assert!(take(&trace).is_empty());
}

#[test]
fn value_types_round_trip_and_transform() {
    let store = ColumnListStore::new(&[
        ColumnType::I64,
        ColumnType::F64,
        ColumnType::String,
        ColumnType::U32,
        ColumnType::Bytes,
    ])
    .unwrap();
    let iter = store.append().unwrap();
    store.set_value(&iter, 0, ColumnValue::I32(-5)).unwrap();
    assert_eq!(shown(&store.get_value(&iter, 0).unwrap()), "i64:-5");
    store.set_value(&iter, 1, ColumnValue::F32(1.5)).unwrap();
    assert_eq!(shown(&store.get_value(&iter, 1).unwrap()), "f64:1.5");
    store
        .set_value(&iter, 4, ColumnValue::Bytes(Some(vec![1, 2])))
        .unwrap();
    assert_eq!(
        shown(&store.get_value(&iter, 4).unwrap()),
        "bytes:Some([1, 2])"
    );
    assert_eq!(
        store.transform_to_string(&ColumnValue::I32(42)).unwrap(),
        Some("42".into())
    );
    assert!(store.can_transform_to_string(&ColumnType::I32));
    store.register_coercion(ColumnType::Bool, ColumnType::String, |value| {
        Ok(text(if matches!(value, ColumnValue::Bool(true)) {
            "yes"
        } else {
            "no"
        }))
    });
    store.set_value(&iter, 2, ColumnValue::Bool(true)).unwrap();
    assert_eq!(shown(&store.get_value(&iter, 2).unwrap()), "str:yes");
    store.set_value(&iter, 3, ColumnValue::I32(-1)).unwrap();
    assert_eq!(shown(&store.get_value(&iter, 3).unwrap()), "u32:4294967295");
    assert!(store.set_value(&iter, 0, text("12")).is_err());
    assert!(store.set_value(&iter, 3, text("nope")).is_err());
}

#[test]
fn store_drop_with_live_handlers_and_iters_is_safe() {
    let trace;
    let iter;
    {
        let store = fruit_tree();
        trace = record(&store);
        iter = iter_at(&store, &[0, 1]);
        let clone = store.clone();
        drop(store);
        assert!(clone.iter_is_valid(&iter));
        let mut it = iter;
        clone.remove(&mut it).unwrap();
    }
    assert_eq!(take(&trace), ["deleted:0:1"]);
    let replacement = fruit_tree();
    let _ = replacement.iter_is_valid(&iter);
}
