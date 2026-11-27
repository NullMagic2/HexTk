//! Module: hex_toolkit.tests.verify_v12_tree.proxy
//! Purpose: Verify filter and sort proxies over list and tree column stores.
//! Created: 2026-11-13
//! Architecture: ColumnModelFilter and ColumnModelSort wrap fixture stores; tests drive the
//! child store and compare proxy rows, conversions and forwarded row signals with GTK.

use super::common::*;
use hex_toolkit::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnModelFilter, ColumnModelSort, ColumnSortColumn,
    ColumnSortFunc, ColumnStoreError, ColumnTreeStore, ColumnType, ColumnValue, TreeSortOrder,
};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;

fn flagged_filter(store: &ColumnListStore) -> ColumnModelFilter {
    let filter = ColumnModelFilter::new(store, None).unwrap();
    filter.set_visible_column(FLAG_COLUMN).unwrap();
    filter
}

fn number(model: &ColumnModel, iter: &ColumnIter) -> i32 {
    match model.get_value(iter, NUMBER_COLUMN).unwrap() {
        ColumnValue::I32(number) => number,
        other => panic!("number column held {other:?}"),
    }
}

#[test]
fn filter_visible_column_hides_rows_and_converts_paths() {
    let store = fruit_list();
    let filter = flagged_filter(&store);
    assert_eq!(top_names(&filter), ["cherry", "apple", "elderberry"]);
    assert!(filter.get_model().same_model(&store));
    assert_eq!(filter.virtual_root(), None);
    assert_eq!(
        filter.convert_child_path_to_path(&path(&[2])).unwrap(),
        Some(path(&[2]))
    );
    assert_eq!(
        filter.convert_child_path_to_path(&path(&[3])).unwrap(),
        None
    );
    assert_eq!(
        filter.convert_child_path_to_path(&path(&[9])).unwrap(),
        None
    );
    assert_eq!(
        filter.convert_path_to_child_path(&path(&[1])).unwrap(),
        Some(path(&[1]))
    );
    assert_eq!(
        filter.convert_path_to_child_path(&path(&[3])).unwrap(),
        None
    );
    let child = iter_at(&store, &[4]);
    let mut iter = ColumnIter::invalid();
    assert!(
        !filter
            .convert_child_iter_to_iter(&mut iter, &child)
            .unwrap()
    );
    let visible_child = iter_at(&store, &[0]);
    assert!(
        filter
            .convert_child_iter_to_iter(&mut iter, &visible_child)
            .unwrap()
    );
    assert_eq!(
        filter.convert_iter_to_child_iter(&iter).unwrap(),
        visible_child
    );
    assert!(
        filter
            .convert_child_iter_to_iter(&mut iter, &ColumnIter::invalid())
            .is_err()
    );
    assert!(
        filter
            .convert_iter_to_child_iter(&ColumnIter::invalid())
            .is_err()
    );
    assert!(ColumnModelFilter::from_model(&filter).is_some());
    assert!(ColumnModelFilter::from_model(&store).is_none());
    assert!(!filter.is_sortable());
    assert_eq!(
        filter.set_sort_column_id(ColumnSortColumn::Column(0), TreeSortOrder::Ascending),
        Err(ColumnStoreError::NotSortable)
    );
    filter.clear_cache();
    assert_eq!(filter.len(), 3);
}

#[test]
fn filter_visibility_is_set_once_and_checks_column_type() {
    let store = fruit_list();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    assert_eq!(
        filter.set_visible_column(NAME_COLUMN),
        Err(ColumnStoreError::TypeMismatch)
    );
    assert!(filter.set_visible_column(9).is_err());
    filter
        .set_visible_func(|model, iter| number(model, iter) > 2)
        .unwrap();
    assert_eq!(top_names(&filter), ["cherry", "elderberry", "date"]);
    assert_eq!(
        filter.set_visible_column(FLAG_COLUMN),
        Err(ColumnStoreError::ProxyConfigured)
    );
    assert_eq!(
        filter.set_visible_func(|_, _| true),
        Err(ColumnStoreError::ProxyConfigured)
    );
    assert_eq!(
        filter.set_value(&iter_at(&filter, &[0]), NAME_COLUMN, text("x")),
        Err(ColumnStoreError::ProxyModel)
    );
}

#[test]
fn filter_forwards_child_changes_as_insert_delete_and_change() {
    let store = fruit_list();
    let filter = flagged_filter(&store);
    let trace = record(&filter);
    let banana = iter_at(&store, &[3]);
    store
        .set_value(&banana, FLAG_COLUMN, ColumnValue::Bool(true))
        .unwrap();
    assert_eq!(take(&trace), ["inserted:3"]);
    let apple = iter_at(&store, &[1]);
    store
        .set_value(&apple, FLAG_COLUMN, ColumnValue::Bool(false))
        .unwrap();
    assert_eq!(take(&trace), ["deleted:1"]);
    store
        .set_value(&banana, NAME_COLUMN, text("plantain"))
        .unwrap();
    assert_eq!(take(&trace), ["changed:2"]);
    assert_eq!(top_names(&filter), ["cherry", "elderberry", "plantain"]);
    store
        .set_value(&apple, NAME_COLUMN, text("hidden"))
        .unwrap();
    assert!(take(&trace).is_empty());
    store
        .insert_with_values(
            0,
            &[
                (NAME_COLUMN, text("fig")),
                (FLAG_COLUMN, ColumnValue::Bool(true)),
            ],
        )
        .unwrap();
    store
        .insert_with_values(0, &[(NAME_COLUMN, text("nope"))])
        .unwrap();
    assert_eq!(take(&trace), ["inserted:0"]);
    let mut fig = iter_at(&store, &[1]);
    store.remove(&mut fig).unwrap();
    assert_eq!(take(&trace), ["deleted:0"]);
    store.reorder(&[5, 4, 3, 2, 1, 0]).unwrap();
    let reordered = take(&trace);
    assert_eq!(reordered, ["reordered:[2, 1, 0]"]);
    assert_eq!(top_names(&filter), ["plantain", "elderberry", "cherry"]);
}

#[test]
fn filter_refilter_reevaluates_func_with_changed_external_state() {
    let store = fruit_list();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let threshold = Rc::new(Cell::new(0));
    let limit = threshold.clone();
    filter
        .set_visible_func(move |model, iter| number(model, iter) > limit.get())
        .unwrap();
    assert_eq!(filter.len(), 5);
    let trace = record(&filter);
    threshold.set(3);
    assert_eq!(filter.len(), 5);
    filter.refilter().unwrap();
    assert_eq!(top_names(&filter), ["elderberry", "date"]);
    let events = take(&trace);
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("deleted"))
            .count(),
        3
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("changed"))
            .count(),
        2
    );
    threshold.set(0);
    filter.refilter().unwrap();
    assert_eq!(filter.len(), 5);
    let events = take(&trace);
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("inserted"))
            .count(),
        3
    );
}

#[test]
fn filter_over_tree_hides_subtrees_and_honours_virtual_root() {
    let store = fruit_tree();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    filter
        .set_visible_func(|model, iter| {
            let name = model.get_value(iter, NAME_COLUMN).unwrap();
            shown(&name) != "str:a1"
        })
        .unwrap();
    assert_eq!(names(&filter), ["0=a", "0:0=a0", "1=b", "1:0=b0"]);
    assert_eq!(
        filter
            .convert_child_path_to_path(&path(&[0, 1, 0]))
            .unwrap(),
        None
    );
    assert_eq!(
        filter.get_flags() & hex_toolkit::column_store::COLUMN_MODEL_LIST_ONLY,
        0
    );
    let rooted = ColumnModelFilter::new(&store, Some(&path(&[0]))).unwrap();
    assert_eq!(rooted.virtual_root(), Some(path(&[0])));
    assert_eq!(names(&rooted), ["0=a0", "1=a1", "1:0=a1x"]);
    assert_eq!(
        rooted
            .convert_child_path_to_path(&path(&[0, 1, 0]))
            .unwrap(),
        Some(path(&[1, 0]))
    );
    assert_eq!(
        rooted.convert_child_path_to_path(&path(&[1, 0])).unwrap(),
        None
    );
    assert_eq!(
        rooted.convert_path_to_child_path(&path(&[1])).unwrap(),
        Some(path(&[0, 1]))
    );
    let trace = record(&rooted);
    let a = iter_at(&store, &[0]);
    store.append(Some(&a)).unwrap();
    assert_eq!(take(&trace), ["inserted:2"]);
    let b = iter_at(&store, &[1]);
    store.append(Some(&b)).unwrap();
    assert!(take(&trace).is_empty());
    let mut root = a;
    store.remove(&mut root).unwrap();
    assert!(rooted.is_empty());
    assert_eq!(rooted.virtual_root(), None);
    assert!(ColumnModelFilter::new(&store, Some(&path(&[7]))).is_err());
    let alias = store.filter_new(None).unwrap();
    assert_eq!(alias.len(), store.len());
}

#[test]
fn filter_tree_child_toggle_and_has_child_forwarding() {
    let store = fruit_tree();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let trace = record(&filter);
    let b = iter_at(&store, &[1]);
    // GTK reports rows only in built levels: asking for b's children builds its level.
    let filtered_b = iter_at(&filter, &[1]);
    let mut child = ColumnIter::invalid();
    assert!(filter.iter_children(&mut child, Some(&filtered_b)).unwrap());
    let mut b0 = iter_at(&store, &[1, 0]);
    store.remove(&mut b0).unwrap();
    let events = take(&trace);
    assert_eq!(events[0], "deleted:1:0");
    assert!(events.contains(&"toggled:1".to_owned()));
    store.append(Some(&b)).unwrap();
    let events = take(&trace);
    assert_eq!(
        events,
        ["toggled:1"],
        "the emptied level was freed: the new child is announced by has-child-toggled only"
    );
    assert!(filter.iter_has_child(&filtered_b).unwrap());
    assert!(filter.iter_children(&mut child, Some(&filtered_b)).unwrap());
}

#[test]
fn filter_modify_func_supplies_columns() {
    let store = fruit_list();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let calls = Rc::new(Cell::new(0));
    let counted = calls.clone();
    filter
        .set_modify_func(
            &[ColumnType::String, ColumnType::I32],
            move |model, iter, column| {
                counted.set(counted.get() + 1);
                let filter = ColumnModelFilter::from_model(model).unwrap();
                let child = filter.convert_iter_to_child_iter(iter).unwrap();
                let child_model = filter.get_model();
                match column {
                    0 => match child_model.get_value(&child, NAME_COLUMN).unwrap() {
                        ColumnValue::String(name) => {
                            ColumnValue::String(name.map(|name| name.to_uppercase()))
                        }
                        other => other,
                    },
                    _ => ColumnValue::I32(number(&child_model, &child) * 10),
                }
            },
        )
        .unwrap();
    assert_eq!(filter.get_n_columns(), 2);
    let iter = iter_at(&filter, &[1]);
    assert_eq!(shown(&filter.get_value(&iter, 0).unwrap()), "str:APPLE");
    assert_eq!(shown(&filter.get_value(&iter, 1).unwrap()), "i32:10");
    assert!(calls.get() >= 2);
    assert!(filter.get_value(&iter, 2).is_err());
    assert_eq!(
        filter.set_modify_func(&[ColumnType::Bool], |_, _, _| ColumnValue::Bool(true)),
        Err(ColumnStoreError::ProxyConfigured)
    );
    let other = ColumnModelFilter::new(&store, None).unwrap();
    assert_eq!(
        other.set_modify_func(&[], |_, _, _| ColumnValue::Bool(true)),
        Err(ColumnStoreError::InvalidColumns)
    );
}

#[test]
fn filter_drop_disconnects_from_child() {
    let store = fruit_list();
    let filter = flagged_filter(&store);
    let weak_len = Rc::new(RefCell::new(Vec::new()));
    let sink = weak_len.clone();
    let clone = filter.clone();
    filter.connect(
        hex_toolkit::column_store::ColumnSignalKind::RowInserted,
        move |_| sink.borrow_mut().push(()),
    );
    drop(filter);
    store
        .insert_with_values(0, &[(FLAG_COLUMN, ColumnValue::Bool(true))])
        .unwrap();
    assert_eq!(weak_len.borrow().len(), 1);
    drop(clone);
    store
        .insert_with_values(0, &[(FLAG_COLUMN, ColumnValue::Bool(true))])
        .unwrap();
    assert_eq!(weak_len.borrow().len(), 1);
    assert_eq!(store.len(), 7);
}

#[test]
fn sort_proxy_sorts_without_touching_child_and_maps_paths() {
    let store = fruit_list();
    let sort = ColumnModelSort::new_with_model(&store).unwrap();
    assert_eq!(top_names(&sort), FRUITS);
    assert!(sort.get_model().same_model(&store));
    assert!(sort.is_sortable());
    let changes = Rc::new(Cell::new(0));
    let counted = changes.clone();
    sort.connect_sort_column_changed(move |_| counted.set(counted.get() + 1));
    let trace = record(&sort);
    sort.set_sort_column_id(
        ColumnSortColumn::Column(NAME_COLUMN),
        TreeSortOrder::Ascending,
    )
    .unwrap();
    assert_eq!(changes.get(), 1);
    assert_eq!(
        top_names(&sort),
        ["apple", "banana", "cherry", "date", "elderberry"]
    );
    assert_eq!(top_names(&store), FRUITS);
    assert_eq!(take(&trace), ["reordered:[1, 3, 0, 4, 2]"]);
    assert_eq!(
        sort.convert_child_path_to_path(&path(&[0])).unwrap(),
        Some(path(&[2]))
    );
    assert_eq!(
        sort.convert_path_to_child_path(&path(&[0])).unwrap(),
        Some(path(&[1]))
    );
    assert_eq!(sort.convert_path_to_child_path(&path(&[8])).unwrap(), None);
    assert_eq!(sort.convert_child_path_to_path(&path(&[8])).unwrap(), None);
    let child = iter_at(&store, &[2]);
    let mut iter = ColumnIter::invalid();
    assert!(sort.convert_child_iter_to_iter(&mut iter, &child).unwrap());
    assert_eq!(sort.get_path(&iter).unwrap(), path(&[4]));
    assert_eq!(sort.convert_iter_to_child_iter(&iter).unwrap(), child);
    assert!(sort.iter_is_valid(&iter));
    assert!(
        sort.convert_child_iter_to_iter(&mut iter, &ColumnIter::invalid())
            .is_err()
    );
    assert!(ColumnModelSort::from_model(&sort).is_some());
    assert!(ColumnModelSort::from_model(&store).is_none());
    sort.clear_cache();
    let mut doomed = child;
    store.remove(&mut doomed).unwrap();
    assert!(!sort.iter_is_valid(&iter));
    assert_eq!(take(&trace), ["deleted:4"]);
}

#[test]
fn sort_proxy_places_child_inserts_and_changes() {
    let store = fruit_list();
    let sort = ColumnModelSort::new_with_model(&store).unwrap();
    sort.set_sort_column_id(
        ColumnSortColumn::Column(NUMBER_COLUMN),
        TreeSortOrder::Descending,
    )
    .unwrap();
    assert_eq!(
        top_names(&sort),
        ["elderberry", "date", "cherry", "banana", "apple"]
    );
    let trace = record(&sort);
    store
        .insert_with_values(
            -1,
            &[
                (NAME_COLUMN, text("mango")),
                (NUMBER_COLUMN, ColumnValue::I32(4)),
            ],
        )
        .unwrap();
    let events = take(&trace);
    assert_eq!(events, ["inserted:2"]);
    let apple = iter_at(&store, &[1]);
    store
        .set_value(&apple, NUMBER_COLUMN, ColumnValue::I32(9))
        .unwrap();
    assert_eq!(top_names(&sort)[0], "apple");
    let events = take(&trace);
    assert!(events.iter().any(|event| event.starts_with("reordered:")));
    assert!(events.iter().any(|event| event == "changed:0"));
    sort.reset_default_sort_func().unwrap();
    assert_eq!(sort.get_sort_column_id().column, ColumnSortColumn::Default);
    assert!(!sort.has_default_sort_func());
}

#[test]
fn sort_proxy_comparator_receives_child_model_rows() {
    let store = fruit_list();
    let sort = ColumnModelSort::new_with_model(&store).unwrap();
    let child_model = store.model().clone();
    let saw_child = Rc::new(Cell::new(true));
    let flag = saw_child.clone();
    sort.set_sort_func(
        NAME_COLUMN,
        ColumnSortFunc::new(move |model, a, b| {
            flag.set(flag.get() && model.same_model(&child_model) && model.iter_is_valid(a));
            let len = |iter| shown(&model.get_value(iter, NAME_COLUMN).unwrap()).len();
            len(a).cmp(&len(b)).then(Ordering::Equal)
        }),
    )
    .unwrap();
    sort.set_sort_column_id(
        ColumnSortColumn::Column(NAME_COLUMN),
        TreeSortOrder::Ascending,
    )
    .unwrap();
    assert!(saw_child.get());
    assert_eq!(
        top_names(&sort),
        ["date", "apple", "cherry", "banana", "elderberry"]
    );
    sort.set_default_sort_func(Some(ColumnSortFunc::new(|_, _, _| Ordering::Equal)))
        .unwrap();
    assert!(sort.has_default_sort_func());
    sort.reset_default_sort_func().unwrap();
    assert!(!sort.has_default_sort_func());
}

#[test]
fn sort_proxy_over_tree_sorts_every_level() {
    let store = fruit_tree();
    let sort = ColumnModelSort::new_with_model(&store).unwrap();
    sort.set_sort_column_id(
        ColumnSortColumn::Column(NAME_COLUMN),
        TreeSortOrder::Descending,
    )
    .unwrap();
    assert_eq!(
        names(&sort),
        ["0=b", "0:0=b0", "1=a", "1:0=a1", "1:0:0=a1x", "1:1=a0"]
    );
    assert_eq!(
        sort.convert_child_path_to_path(&path(&[0, 1, 0])).unwrap(),
        Some(path(&[1, 0, 0]))
    );
    assert_eq!(
        sort.convert_path_to_child_path(&path(&[1, 1])).unwrap(),
        Some(path(&[0, 0]))
    );
    let a = iter_at(&store, &[0]);
    let trace = record(&sort);
    store
        .insert_with_values(Some(&a), 0, &[(NAME_COLUMN, text("a9"))])
        .unwrap();
    assert_eq!(take(&trace), ["inserted:1:0"]);
}

#[test]
fn proxies_stack_filter_over_sort_and_drop_safely() {
    let store = fruit_list();
    let sort = ColumnModelSort::new_with_model(&store).unwrap();
    sort.set_sort_column_id(
        ColumnSortColumn::Column(NAME_COLUMN),
        TreeSortOrder::Ascending,
    )
    .unwrap();
    let filter = ColumnModelFilter::new(&sort, None).unwrap();
    filter.set_visible_column(FLAG_COLUMN).unwrap();
    assert_eq!(top_names(&filter), ["apple", "cherry", "elderberry"]);
    let banana = iter_at(&store, &[3]);
    store
        .set_value(&banana, FLAG_COLUMN, ColumnValue::Bool(true))
        .unwrap();
    assert_eq!(
        top_names(&filter),
        ["apple", "banana", "cherry", "elderberry"]
    );
    drop(sort);
    store
        .insert_with_values(
            0,
            &[
                (NAME_COLUMN, text("aaa")),
                (FLAG_COLUMN, ColumnValue::Bool(true)),
            ],
        )
        .unwrap();
    assert_eq!(top_names(&filter)[0], "aaa");
    drop(store);
    assert_eq!(filter.len(), 5);
}

#[test]
fn sort_proxy_construction_and_setters_reject_bad_input() {
    let empty = ColumnListStore::new(&[ColumnType::String]).unwrap();
    let sort = ColumnModelSort::new_with_model(&empty).unwrap();
    assert!(sort.is_empty());
    assert!(
        sort.set_sort_func(3, ColumnSortFunc::new(|_, _, _| Ordering::Equal))
            .is_err()
    );
    assert_eq!(
        sort.set_value(&ColumnIter::invalid(), 0, text("x")),
        Err(ColumnStoreError::ProxyModel)
    );
    let tree = ColumnTreeStore::new(&[ColumnType::String]).unwrap();
    let sort_tree = ColumnModelSort::new_with_model(&tree).unwrap();
    assert_eq!(sort_tree.get_flags(), 0);
}
