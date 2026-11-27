//! Module: hex_toolkit.tests.verify_deep.d06.proxies
//! Purpose: Verify TreeSortable signals, stable sorting and the sort and filter proxies.
//! Created: 2026-11-17
//! Architecture: Stores are sorted through the TreeSortable methods of ColumnModel; the
//! GtkTreeModelSort and GtkTreeModelFilter roles run on ColumnModelSort and ColumnModelFilter
//! over d06 fixture stores. Recorders log proxy and child row signals into one NameLog.

use crate::deep_d06_harness::*;
use crate::fixture::NameLog;
use hex_toolkit::column_store::{
    COLUMN_MODEL_LIST_ONLY, ColumnIter, ColumnModel, ColumnModelFilter, ColumnModelSort,
    ColumnSignalKind, ColumnSortColumn, ColumnSortFunc, ColumnType, ColumnValue,
};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn number(model: &ColumnModel, iter: &ColumnIter) -> i32 {
    match model.get_value(iter, NUMBER_COLUMN).unwrap() {
        ColumnValue::I32(value) => value,
        other => panic!("number column held {other:?}"),
    }
}

fn sort_log(model: &ColumnModel, log: &NameLog) {
    let sink = log.clone();
    model.connect_sort_column_changed(move |selection| {
        sink.push(&format!(
            "sort-column-changed:{:?}:{:?}",
            selection.column, selection.order
        ));
    });
}

#[test]
fn sort_column_changed_fires_once_per_new_selection_only() {
    let store = fruit_list();
    let log = NameLog::default();
    sort_log(&store, &log);
    record_model(&store, "store", &log);
    let by_number = ColumnSortColumn::Column(NUMBER_COLUMN);
    store
        .set_sort_column_id(by_number, TreeSortOrder::Ascending)
        .unwrap();
    assert_eq!(
        take(&log),
        [
            "sort-column-changed:Column(1):Ascending",
            "store:reordered:[1, 3, 0, 4, 2]"
        ],
        "the sortable announces the new column before it resorts"
    );
    store
        .set_sort_column_id(by_number, TreeSortOrder::Ascending)
        .unwrap();
    assert!(log.names().is_empty(), "the same selection is ignored");
    store
        .set_sort_column_id(by_number, TreeSortOrder::Descending)
        .unwrap();
    assert_eq!(
        take(&log),
        [
            "sort-column-changed:Column(1):Descending",
            "store:reordered:[4, 3, 2, 1, 0]"
        ]
    );
    assert!(!store.has_default_sort_func());
    assert!(
        store
            .set_sort_column_id(ColumnSortColumn::Default, TreeSortOrder::Ascending)
            .is_err(),
        "the default column needs a default function"
    );
    assert!(log.names().is_empty(), "a refused selection emits nothing");
    store
        .set_sort_column_id(ColumnSortColumn::Unsorted, TreeSortOrder::Ascending)
        .unwrap();
    assert_eq!(
        take(&log),
        ["sort-column-changed:Unsorted:Ascending"],
        "going unsorted keeps the current order"
    );
    assert_eq!(
        top_names(&store),
        ["elderberry", "date", "cherry", "banana", "apple"]
    );
}

#[test]
fn equal_keys_keep_their_relative_order_in_both_directions() {
    let store = named_list(&["a", "b", "c", "d", "e"]);
    for (index, key) in [2, 1, 2, 1, 2].into_iter().enumerate() {
        let row = iter_at(&store, &index.to_string());
        store
            .set_value(&row, NUMBER_COLUMN, ColumnValue::I32(key))
            .unwrap();
    }
    let by_number = ColumnSortColumn::Column(NUMBER_COLUMN);
    store
        .set_sort_column_id(by_number, TreeSortOrder::Ascending)
        .unwrap();
    assert_eq!(top_names(&store), ["b", "d", "a", "c", "e"]);
    store
        .set_sort_column_id(by_number, TreeSortOrder::Descending)
        .unwrap();
    assert_eq!(
        top_names(&store),
        ["a", "c", "e", "b", "d"],
        "descending reverses the comparison, so equal keys keep their order"
    );
}

#[test]
fn replacing_the_active_default_function_resorts_without_a_column_change() {
    let store = fruit_list();
    let log = NameLog::default();
    sort_log(&store, &log);
    record_model(&store, "store", &log);
    store
        .set_default_sort_func(Some(ColumnSortFunc::new(|model, a, b| {
            number(model, a).cmp(&number(model, b))
        })))
        .unwrap();
    assert!(
        log.names().is_empty(),
        "no resort while the default is not active"
    );
    store
        .set_sort_column_id(ColumnSortColumn::Default, TreeSortOrder::Ascending)
        .unwrap();
    assert_eq!(
        take(&log),
        [
            "sort-column-changed:Default:Ascending",
            "store:reordered:[1, 3, 0, 4, 2]"
        ]
    );
    store
        .set_default_sort_func(Some(ColumnSortFunc::new(|model, a, b| {
            number(model, b).cmp(&number(model, a))
        })))
        .unwrap();
    assert_eq!(
        take(&log),
        ["store:reordered:[4, 3, 2, 1, 0]"],
        "the active default resorts at once and the column did not change"
    );
    assert!(store.has_default_sort_func());
}

#[test]
fn a_sort_proxy_reorders_before_reporting_a_moved_child_change() {
    let store = fruit_list();
    let sort = ColumnModelSort::new_with_model(&store).unwrap();
    sort.set_sort_column_id(
        ColumnSortColumn::Column(NUMBER_COLUMN),
        TreeSortOrder::Ascending,
    )
    .unwrap();
    let log = NameLog::default();
    record_model(&sort, "sort", &log);
    let cherry = iter_at(&store, "0");
    store
        .set_value(&cherry, NUMBER_COLUMN, ColumnValue::I32(9))
        .unwrap();
    assert_eq!(
        take(&log),
        ["sort:reordered:[0, 1, 3, 4, 2]", "sort:changed:4"],
        "rows-reordered, then row-changed at the new location"
    );
    store
        .set_value(&cherry, NAME_COLUMN, text("cranberry"))
        .unwrap();
    assert_eq!(
        take(&log),
        ["sort:changed:4"],
        "a change that does not move"
    );
    let mut proxy_row = ColumnIter::invalid();
    assert!(
        sort.convert_child_iter_to_iter(&mut proxy_row, &cherry)
            .unwrap()
    );
    assert_eq!(sort.get_path(&proxy_row).unwrap(), path("4"));
    assert_eq!(
        sort.convert_path_to_child_path(&path("4")).unwrap(),
        Some(path("0"))
    );
    assert_eq!(
        sort.get_flags(),
        COLUMN_MODEL_LIST_ONLY,
        "a sort proxy keeps only the child's list-only flag"
    );
}

#[test]
fn a_sort_proxy_mirrors_child_reorders_only_while_in_child_order() {
    let store = named_list(&["a", "b", "c"]);
    let sort = ColumnModelSort::new_with_model(&store).unwrap();
    let log = NameLog::default();
    record_model(&sort, "sort", &log);
    store.reorder(&[2, 0, 1]).unwrap();
    assert_eq!(take(&log), ["sort:reordered:[2, 0, 1]"]);
    assert_eq!(top_names(&sort), ["c", "a", "b"]);
    sort.set_sort_column_id(
        ColumnSortColumn::Column(NAME_COLUMN),
        TreeSortOrder::Ascending,
    )
    .unwrap();
    assert_eq!(take(&log), ["sort:reordered:[1, 2, 0]"]);
    store.reorder(&[1, 2, 0]).unwrap();
    assert!(
        log.names().is_empty(),
        "a sorted proxy ignores the child order: {:?}",
        log.names()
    );
    assert_eq!(top_names(&sort), ["a", "b", "c"]);
    let mut child_c = iter_at(&store, "2");
    assert_eq!(name_of(&store, &child_c), "c");
    store.remove(&mut child_c).unwrap();
    assert_eq!(take(&log), ["sort:deleted:2"]);
}

#[test]
fn a_tree_filter_toggles_the_parent_when_its_first_visible_child_appears() {
    let store = fruit_tree();
    let b0 = iter_at(&store, "1:0");
    store
        .set_value(&b0, FLAG_COLUMN, ColumnValue::Bool(false))
        .unwrap();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    filter.set_visible_column(FLAG_COLUMN).unwrap();
    assert!(!filter.iter_has_child(&iter_at(&filter, "1")).unwrap());
    let log = NameLog::default();
    record_model(&filter, "filter", &log);
    store
        .set_value(&b0, FLAG_COLUMN, ColumnValue::Bool(true))
        .unwrap();
    assert_eq!(
        take(&log),
        ["filter:inserted:1:0", "filter:toggled:1"],
        "the newly visible child is inserted, then its parent gains a child"
    );
    store
        .set_value(&b0, FLAG_COLUMN, ColumnValue::Bool(false))
        .unwrap();
    assert_eq!(take(&log), ["filter:deleted:1:0", "filter:toggled:1"]);
    assert_eq!(filter.get_flags(), 0, "a tree filter has no flags");
}

#[test]
fn refilter_removes_and_adds_rows_in_child_order() {
    let store = fruit_list();
    let threshold = Rc::new(Cell::new(3));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let (limit, seen, child) = (threshold.clone(), calls.clone(), store.model().clone());
    filter
        .set_visible_func(move |model, iter| {
            assert!(
                model.same_model(&child),
                "the visible func gets the child model"
            );
            seen.borrow_mut().push(name_of(model, iter));
            number(model, iter) <= limit.get()
        })
        .unwrap();
    assert_eq!(top_names(&filter), ["cherry", "apple", "banana"]);
    assert!(calls.borrow().len() >= FRUITS.len());
    let log = NameLog::default();
    record_model(&filter, "filter", &log);
    threshold.set(2);
    calls.borrow_mut().clear();
    filter.refilter().unwrap();
    let events: Vec<String> = take(&log)
        .into_iter()
        .filter(|event| !event.starts_with("filter:changed"))
        .collect();
    assert_eq!(events, ["filter:deleted:0"], "cherry leaves");
    assert_eq!(
        calls.borrow().len(),
        FRUITS.len(),
        "every child row is asked once"
    );
    threshold.set(5);
    filter.refilter().unwrap();
    let events: Vec<String> = take(&log)
        .into_iter()
        .filter(|event| !event.starts_with("filter:changed"))
        .collect();
    assert_eq!(
        events,
        [
            "filter:inserted:0",
            "filter:inserted:2",
            "filter:inserted:4"
        ],
        "cherry, elderberry and date come back at their filter positions"
    );
    assert_eq!(top_names(&filter), top_names(&store));
}

#[test]
fn a_filter_handler_that_hides_the_inserted_row_nests_its_deletion() {
    let store = fruit_list();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    filter.set_visible_column(FLAG_COLUMN).unwrap();
    let log = NameLog::default();
    record_model(&filter, "filter", &log);
    let (writer, child) = (store.clone(), filter.clone());
    filter.connect(ColumnSignalKind::RowInserted, move |event| {
        let iter = event.iter.expect("row-inserted carries its iter");
        let child_iter = child.convert_iter_to_child_iter(&iter).unwrap();
        writer
            .set_value(&child_iter, FLAG_COLUMN, ColumnValue::Bool(false))
            .unwrap();
    });
    let banana = iter_at(&store, "3");
    store
        .set_value(&banana, FLAG_COLUMN, ColumnValue::Bool(true))
        .unwrap();
    assert_eq!(take(&log), ["filter:inserted:3", "filter:deleted:3"]);
    assert_eq!(top_names(&filter), ["cherry", "apple", "elderberry"]);
}

#[test]
fn a_modify_func_supplies_typed_cells_for_each_filter_row() {
    let store = fruit_list();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let sink = asked.clone();
    filter
        .set_modify_func(
            &[ColumnType::String, ColumnType::I32],
            move |model, iter, column| {
                let path = model.get_path(iter).unwrap();
                sink.borrow_mut()
                    .push(format!("{}:{column}", path_text(&path)));
                match column {
                    0 => text(&format!("row {}", path_text(&path))),
                    _ => ColumnValue::I32(column as i32 * 10),
                }
            },
        )
        .unwrap();
    assert_eq!(filter.get_n_columns(), 2);
    assert_eq!(filter.get_column_type(1).unwrap(), ColumnType::I32);
    let second = iter_at(&filter, "1");
    assert_eq!(name_of(&filter, &second), "row 1");
    assert!(matches!(
        filter.get_value(&second, 1).unwrap(),
        ColumnValue::I32(10)
    ));
    assert_eq!(asked.borrow().as_slice(), ["1:0", "1:1"]);
    assert!(
        filter
            .set_modify_func(&[ColumnType::String], |_, _, _| text("x"))
            .is_err(),
        "the modify function is set once"
    );
}

#[test]
fn a_virtual_root_scopes_paths_signals_and_conversions() {
    let store = fruit_tree();
    let filter = ColumnModelFilter::new(&store, Some(&path("0"))).unwrap();
    assert_eq!(filter.virtual_root(), Some(path("0")));
    assert_eq!(top_names(&filter), ["a0", "a1"]);
    let log = NameLog::default();
    record_model(&filter, "filter", &log);
    let a = iter_at(&store, "0");
    store
        .insert_with_values(Some(&a), 0, &[(NAME_COLUMN, text("a-first"))])
        .unwrap();
    assert_eq!(take(&log), ["filter:inserted:0"]);
    let b = iter_at(&store, "1");
    store
        .insert_with_values(Some(&b), 0, &[(NAME_COLUMN, text("b-first"))])
        .unwrap();
    assert!(log.names().is_empty(), "rows outside the root are not seen");
    assert_eq!(
        filter.convert_child_path_to_path(&path("0:2:0")).unwrap(),
        Some(path("2:0"))
    );
    assert_eq!(
        filter.convert_path_to_child_path(&path("2:0")).unwrap(),
        Some(path("0:2:0"))
    );
    assert_eq!(
        filter.convert_child_path_to_path(&path("1:0")).unwrap(),
        None,
        "a child path outside the root has no filter path"
    );
    let mut iter = ColumnIter::invalid();
    assert!(!filter.convert_child_iter_to_iter(&mut iter, &b).unwrap());
}
