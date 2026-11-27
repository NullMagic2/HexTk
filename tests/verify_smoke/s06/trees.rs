//! Module: hex_toolkit.tests.verify_smoke.s06.trees
//! Purpose: Smoke TreePath, TreeRowReference, TreeModelFilter and TreeModelSort.
//! Created: 2026-11-16
//! Architecture: Every proxy runs on one typed TreeModel of fruit names with a child under the
//! second row; filters and sorts are checked through their path and handle conversions.

use hex_toolkit::column_store::{ColumnType, ColumnValue};
use hex_toolkit::tree_model::{
    TreeModel, TreeModelError, TreeRowHandle, TreeRowReference, TreeRowReferenceProxy,
    TreeRowSnapshot,
};
use hex_toolkit::tree_model_filter::{
    TreeFilterError, TreeFilterPropertyValue, TreeFilterRowHandle, TreeModelFilter,
    TreeModelFilterClass,
};
use hex_toolkit::tree_model_sort::{TreeModelSort, TreeSortOrder, TreeSortPolicy};
use hex_toolkit::tree_path::{TreePath, TreePathError};
use std::cmp::Ordering;
use std::rc::Rc;

const FRUITS: [&str; 3] = ["apple", "banana", "cherry"];
const CHILD_FRUIT: &str = "berry";
const MODIFIED: &str = "modified";

/// The three fruits at the top level and one child under banana.
fn fruit_model() -> (TreeModel<String>, Vec<TreeRowHandle>) {
    let model = TreeModel::new();
    let rows: Vec<_> = FRUITS
        .iter()
        .map(|fruit| model.append(None, (*fruit).to_owned()).unwrap())
        .collect();
    model.append(Some(rows[1]), CHILD_FRUIT.to_owned()).unwrap();
    (model, rows)
}

fn path(text: &str) -> TreePath {
    TreePath::from_string(text).unwrap()
}

fn not_c(row: &TreeRowSnapshot<String>) -> bool {
    !row.value.starts_with('c')
}

struct HideAndRename;

impl TreeModelFilterClass<String> for HideAndRename {
    fn visible(&self, _: &TreeModelFilter<String>, row: &TreeRowSnapshot<String>) -> bool {
        row.value.as_str() != FRUITS[0]
    }

    fn modify(
        &self,
        _: &TreeModelFilter<String>,
        _: TreeFilterRowHandle,
        _: usize,
    ) -> Result<ColumnValue, TreeFilterError> {
        Ok(ColumnValue::String(Some(MODIFIED.to_owned())))
    }
}

#[test]
fn tree_path_constructors_and_navigation() {
    let empty = TreePath::new();
    assert_eq!(empty.depth(), 0);
    assert!(empty.to_path_string().is_none());
    assert_eq!(TreePath::new_first().to_path_string().as_deref(), Some("0"));
    assert_eq!(path("1:2:3").indices(), &[1, 2, 3]);
    assert_eq!(
        path("1:").indices(),
        &[1, 0],
        "a trailing colon reads as zero"
    );
    assert_eq!(
        TreePath::from_string("1:x"),
        Err(TreePathError::InvalidString)
    );
    assert_eq!(
        TreePath::from_string("-1"),
        Err(TreePathError::NegativeIndex)
    );
    let _ = TreePath::from_string("");
    assert_eq!(
        TreePath::new_from_indices(&[4, 5, -1, 6])
            .unwrap()
            .indices(),
        &[4, 5],
        "the variadic form stops at -1"
    );
    assert_eq!(
        TreePath::new_from_indices(&[4]),
        Err(TreePathError::MissingTerminator)
    );
    assert_eq!(
        TreePath::new_from_indicesv(&[7, 8]).unwrap().indices(),
        &[7, 8]
    );
    assert_eq!(
        TreePath::new_from_indicesv(&[]),
        Err(TreePathError::EmptyPath)
    );

    let mut walker = path("2");
    walker.append_index(1).unwrap();
    assert_eq!(walker.append_index(-1), Err(TreePathError::NegativeIndex));
    walker.prepend_index(9);
    assert_eq!(walker.to_path_string().as_deref(), Some("9:2:1"));
    assert_eq!((walker.indices(), walker.depth()), (&[9, 2, 1][..], 3));
    walker.next().unwrap();
    assert_eq!(walker.indices(), &[9, 2, 2]);
    assert!(walker.prev());
    walker.down();
    assert_eq!(walker.indices(), &[9, 2, 1, 0]);
    assert!(!walker.prev(), "the first sibling has no previous one");
    assert!(walker.up());
    assert_eq!(walker.indices(), &[9, 2, 1]);
    let mut root = TreePath::new();
    assert!(!root.up() && !root.prev());
    assert_eq!(root.next(), Err(TreePathError::EmptyPath));

    let copy = walker.clone();
    assert_eq!(copy, walker);
    assert_eq!(path("1").compare(&path("1:0")), Ok(Ordering::Less));
    assert_eq!(path("2").compare(&path("1:5")), Ok(Ordering::Greater));
    assert_eq!(path("3").compare(&path("3")), Ok(Ordering::Equal));
    assert_eq!(
        path("3").compare(&TreePath::new()),
        Err(TreePathError::EmptyPath)
    );
    assert!(path("1").is_ancestor(&path("1:0:2")));
    assert!(!path("1").is_ancestor(&path("1")));
    assert!(path("1:0").is_descendant(&path("1")));
    assert!(!path("2:0").is_descendant(&path("1")));
    drop(copy);
}

#[test]
fn tree_row_reference_follows_rows_and_proxies() {
    let (model, rows) = fruit_model();
    let reference = TreeRowReference::new(&model, &path("1")).unwrap();
    assert!(reference.valid());
    assert!(reference.model().same_model(&model));
    assert_eq!(reference.get().unwrap().value.as_str(), "banana");
    model.prepend(None, "apricot".to_owned()).unwrap();
    assert_eq!(
        reference.path(),
        Some(path("2")),
        "inserts shift the reference"
    );
    let copy = reference.copy().expect("a valid reference copies");
    model.remove(rows[1]).unwrap();
    assert!(!reference.valid() && reference.path().is_none());
    assert!(!copy.valid());
    assert!(
        reference.copy().is_none(),
        "an invalid reference does not copy"
    );
    assert!(TreeRowReference::new(&model, &path("9")).is_err());
    drop(copy);

    let proxy = TreeRowReferenceProxy::new();
    let tracked = TreeRowReference::new_proxy(&proxy, &model, &path("2")).unwrap();
    assert!(tracked.valid());
    TreeRowReference::<String>::inserted(&proxy, &path("0")).unwrap();
    assert_eq!(tracked.path(), Some(path("3")));
    TreeRowReference::<String>::reordered(&proxy, &TreePath::new(), &[3, 0, 1, 2]).unwrap();
    assert_eq!(tracked.path(), Some(path("0")), "new order maps old 3 to 0");
    assert_eq!(
        TreeRowReference::<String>::reordered(&proxy, &TreePath::new(), &[0, 0]),
        Err(TreeModelError::InvalidPermutation)
    );
    TreeRowReference::<String>::deleted(&proxy, &path("1")).unwrap();
    assert_eq!(
        tracked.path(),
        Some(path("0")),
        "a later sibling deletion is ignored"
    );
    TreeRowReference::<String>::deleted(&proxy, &path("0")).unwrap();
    assert!(
        !tracked.valid(),
        "deleting the row invalidates the proxy reference"
    );
    assert!(TreeRowReference::<String>::inserted(&proxy, &TreePath::new()).is_err());
}

#[test]
fn tree_model_filter_visibility_conversions_and_properties() {
    let (model, rows) = fruit_model();
    let filter = TreeModelFilter::new(&model, None, not_c).unwrap();
    assert!(filter.source().same_model(&model));
    assert_eq!(filter.child_count(None).unwrap(), 2);
    assert_eq!(
        filter.source_path_to_path(&path("1")).unwrap().as_deref(),
        Some(&path("1"))
    );
    assert!(
        filter.source_path_to_path(&path("2")).unwrap().is_none(),
        "hidden rows have no filter path"
    );
    assert_eq!(
        filter.path_to_source_path(&path("0")).unwrap().as_deref(),
        Some(&path("0"))
    );
    assert!(filter.path_to_source_path(&path("5")).unwrap().is_none());
    let banana = filter
        .source_to_handle(rows[1])
        .unwrap()
        .expect("visible row");
    assert_eq!(filter.to_source_handle(banana).unwrap(), rows[1]);
    assert!(filter.source_to_handle(rows[2]).unwrap().is_none());
    assert_eq!(filter.child_count(Some(banana)).unwrap(), 1);

    model.set(rows[2], "date".to_owned()).unwrap();
    assert_eq!(
        filter.child_count(None).unwrap(),
        3,
        "source edits refilter the row"
    );
    filter.clear_cache();
    filter.refilter().unwrap();
    assert_eq!(filter.child_count(None).unwrap(), 3);
    assert!(
        filter.set_visible_func(not_c).is_err(),
        "the policy is one-shot"
    );

    match filter.property("child-model").unwrap() {
        TreeFilterPropertyValue::ChildModel(child) => assert!(child.same_model(&model)),
        TreeFilterPropertyValue::VirtualRoot(_) => panic!("child-model reads the child model"),
    }
    assert!(matches!(
        filter.property("virtual-root").unwrap(),
        TreeFilterPropertyValue::VirtualRoot(None)
    ));
    assert_eq!(
        filter
            .set_property("virtual-root", TreeFilterPropertyValue::VirtualRoot(None))
            .err(),
        Some(TreeFilterError::ConstructOnly)
    );
    assert_eq!(
        filter.property("missing").err(),
        Some(TreeFilterError::UnknownProperty)
    );

    let rooted = model.filter_new(Some(&path("1"))).unwrap();
    assert_eq!(
        rooted.child_count(None).unwrap(),
        1,
        "the virtual root's children"
    );
    assert_eq!(
        rooted.path_to_source_path(&path("0")).unwrap().as_deref(),
        Some(&path("1:0"))
    );
    match rooted.property("virtual-root").unwrap() {
        TreeFilterPropertyValue::VirtualRoot(root) => assert_eq!(root.as_deref(), Some(&path("1"))),
        TreeFilterPropertyValue::ChildModel(_) => panic!("virtual-root reads the root path"),
    }
}

#[test]
fn tree_model_filter_columns_modify_and_class_overrides() {
    let (model, _) = fruit_model();
    let filter = TreeModelFilter::new_all(&model, None).unwrap();
    filter
        .bind_columns(&[ColumnType::String, ColumnType::Bool], |row, column| {
            Ok(match column {
                0 => ColumnValue::String(Some(row.value.to_string())),
                _ => ColumnValue::Bool(row.value.contains('e')),
            })
        })
        .unwrap();
    filter.set_visible_column(1).unwrap();
    assert_eq!(
        filter.set_visible_column(0),
        Err(TreeFilterError::AlreadyConfigured)
    );
    assert_eq!(
        filter.child_count(None).unwrap(),
        2,
        "the boolean column hides banana"
    );
    filter
        .set_modify_func(&[ColumnType::String], |filter, row, _| {
            let value = filter.get(row)?.source.value.to_uppercase();
            Ok(ColumnValue::String(Some(value)))
        })
        .unwrap();
    assert_eq!(filter.get_n_columns().unwrap(), 1);
    let first = filter.nth_child(None, 0).unwrap().expect("first row");
    assert!(matches!(
        filter.get_value(first, 0),
        Ok(ColumnValue::String(Some(value))) if value == "APPLE"
    ));
    assert_eq!(
        filter.set_modify_func(&[], |_, _, _| Ok(ColumnValue::Bool(true))),
        Err(TreeFilterError::AlreadyConfigured),
        "querying columns locks the modify function"
    );
    assert!(matches!(
        filter.get_value(first, 3),
        Err(TreeFilterError::InvalidColumn)
    ));

    filter.set_class(Some(Rc::new(HideAndRename)));
    filter.refilter().unwrap();
    assert_eq!(
        filter.child_count(None).unwrap(),
        2,
        "the class hides apple only"
    );
    let first = filter.nth_child(None, 0).unwrap().expect("first row");
    assert_eq!(filter.get(first).unwrap().source.value.as_str(), "banana");
    assert!(matches!(
        filter.get_value(first, 0),
        Ok(ColumnValue::String(Some(value))) if value == MODIFIED
    ));
    filter.set_class(None);
    filter.refilter().unwrap();
    assert_eq!(filter.child_count(None).unwrap(), 2);
}

#[test]
fn tree_model_sort_orders_converts_and_validates() {
    let (model, rows) = fruit_model();
    let sort = TreeModelSort::new_with_model(model.clone()).unwrap();
    assert!(sort.source().same_model(&model));
    let order = |sort: &TreeModelSort<String>| -> Vec<String> {
        sort.children(None)
            .unwrap()
            .iter()
            .map(|row| row.source.value.to_string())
            .collect()
    };
    assert_eq!(order(&sort), FRUITS, "unsorted proxies keep source order");
    sort.set_policy(TreeSortPolicy::compared(
        TreeSortOrder::Descending,
        |left: &TreeRowSnapshot<String>, right| left.value.cmp(&right.value),
    ))
    .unwrap();
    assert_eq!(order(&sort), ["cherry", "banana", "apple"]);
    assert_eq!(
        sort.convert_child_path_to_path(&path("0")).unwrap(),
        path("2")
    );
    assert_eq!(
        sort.convert_path_to_child_path(&path("0")).unwrap(),
        path("2")
    );
    assert_eq!(
        sort.convert_child_path_to_path(&path("1:0")).unwrap(),
        path("1:0")
    );
    assert!(sort.convert_child_path_to_path(&path("7")).is_err());

    let cherry = sort.from_source_handle(rows[2]).unwrap();
    assert_eq!(sort.to_source_handle(cherry).unwrap(), rows[2]);
    assert!(sort.iter_is_valid(cherry));
    let other = TreeModelSort::new_with_model(model.clone()).unwrap();
    let foreign = other.from_source_handle(rows[2]).unwrap();
    assert!(
        !sort.iter_is_valid(foreign),
        "another proxy's handle is invalid"
    );
    sort.clear_cache();
    assert_eq!(order(&sort), ["cherry", "banana", "apple"]);

    sort.reset_default_sort_func().unwrap();
    sort.use_default_policy(TreeSortOrder::Ascending).unwrap();
    assert_eq!(
        order(&sort),
        FRUITS,
        "the reset default sorts by source order"
    );
    model.remove(rows[2]).unwrap();
    assert!(!sort.iter_is_valid(cherry), "removed rows are invalid");
    assert!(sort.to_source_handle(cherry).is_err());
}
