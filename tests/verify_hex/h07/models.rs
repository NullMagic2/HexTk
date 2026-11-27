//! Module: hex_toolkit.tests.verify_hex.h07.models
//! Purpose: Verify tree paths, the flat list model and its selection, the hierarchical tree
//! model with row references, and the sort and filter proxies over it.
//! Created: 2026-11-18
//! Architecture: Models hold owned String values (no Clone needed by the API) so rejected
//! inserts prove their value comes back; observers record committed events into a Log, and
//! weak handles prove ownership direction between proxies and sources.

use crate::hex_h07_support::Log;
use hex_toolkit::list_model::{ListChangeKind, ListModel, ListModelError};
use hex_toolkit::list_selection::{
    ListSelection, ListSelectionChangeKind, ListSelectionError, ListSelectionMode,
};
use hex_toolkit::tree_model::{
    TreeChangeKind, TreeModel, TreeModelError, TreeRowHandle, TreeRowReference, TreeRowSignal,
    TreeRowSnapshot,
};
use hex_toolkit::tree_model_filter::{TreeFilterError, TreeModelFilter};
use hex_toolkit::tree_model_sort::{TreeModelSort, TreeSortError, TreeSortOrder, TreeSortPolicy};
use hex_toolkit::tree_path::{TreePath, TreePathError};
use std::cell::Cell;
use std::cmp::Ordering;
use std::rc::Rc;

fn path(indices: &[i32]) -> TreePath {
    TreePath::from_indices(indices).unwrap()
}

fn text(value: &str) -> String {
    value.to_owned()
}

#[test]
fn tree_paths_parse_colon_strings_with_safe_overflow_and_copy_independently() {
    assert_eq!(
        TreePath::from_string("3:0:12").unwrap().indices(),
        [3, 0, 12]
    );
    assert_eq!(TreePath::from_string(" +4").unwrap().indices(), [4]);
    assert_eq!(
        TreePath::from_string("1:").unwrap().indices(),
        [1, 0],
        "a trailing colon reads an empty component as zero, as strtol does"
    );
    assert_eq!(
        TreePath::from_string("4294967296").unwrap().indices(),
        [0],
        "the 64-bit value narrows to i32 like the C cast"
    );
    assert_eq!(
        TreePath::from_string("99999999999999999999999"),
        Err(TreePathError::NegativeIndex),
        "strtol saturates at i64::MAX, which narrows to -1"
    );
    assert_eq!(TreePath::from_string(""), Err(TreePathError::EmptyString));
    for bad in ["a", "1::2", ":1", "1 ", "1:x"] {
        assert_eq!(
            TreePath::from_string(bad),
            Err(TreePathError::InvalidString),
            "{bad:?}"
        );
    }
    assert_eq!(
        TreePath::from_string("-2"),
        Err(TreePathError::NegativeIndex)
    );
    assert_eq!(
        TreePath::from_indices(&[1, -1]),
        Err(TreePathError::NegativeIndex)
    );
    assert_eq!(
        TreePath::new_from_indices(&[2, -5, 3, -1, 7])
            .unwrap()
            .indices(),
        [2, 3],
        "the variadic form stops at -1 and skips other negatives"
    );
    assert_eq!(
        TreePath::new_from_indices(&[2]),
        Err(TreePathError::MissingTerminator)
    );
    assert_eq!(
        TreePath::new_from_indicesv(&[-3, 1]).unwrap().indices(),
        [-3, 1]
    );
    assert_eq!(
        TreePath::new_from_indicesv(&[]),
        Err(TreePathError::EmptyPath)
    );
    let original = path(&[1, 2]);
    let mut copy = original.clone();
    copy.append_index(9).unwrap();
    assert_eq!(copy.to_path_string().as_deref(), Some("1:2:9"));
    assert_eq!(original.depth(), 2, "copies are independent");
    assert_eq!(TreePath::new().to_path_string(), None);
    assert_eq!(TreePath::new_first().to_path_string().as_deref(), Some("0"));
    assert_eq!(copy.append_index(-1), Err(TreePathError::NegativeIndex));
    assert_eq!(copy.depth(), 3, "a refused append changes nothing");
    copy.prepend_index(-4);
    assert_eq!(copy.indices(), [-4, 1, 2, 9], "prepend keeps signed values");
}

#[test]
fn tree_paths_navigate_compare_and_test_ancestry_without_a_model() {
    let mut row = path(&[0, 3]);
    assert!(row.prev());
    assert_eq!(row.indices(), [0, 2]);
    row.next().unwrap();
    row.down();
    assert_eq!(row.indices(), [0, 3, 0]);
    assert!(!row.prev(), "the first sibling has no previous");
    assert!(row.up() && row.up() && row.up());
    assert!(!row.up(), "an empty path has no parent");
    assert_eq!(row.next(), Err(TreePathError::EmptyPath));
    assert!(!row.prev());
    let mut last = path(&[i32::MAX]);
    assert_eq!(last.next(), Err(TreePathError::IndexOverflow));
    assert_eq!(last.indices(), [i32::MAX]);
    assert_eq!(path(&[1, 2]).compare(&path(&[1, 10])), Ok(Ordering::Less));
    assert_eq!(path(&[1]).compare(&path(&[1, 0])), Ok(Ordering::Less));
    assert_eq!(path(&[2]).compare(&path(&[1, 9])), Ok(Ordering::Greater));
    assert_eq!(path(&[4]).compare(&path(&[4])), Ok(Ordering::Equal));
    assert_eq!(
        TreePath::new().compare(&path(&[0])),
        Err(TreePathError::EmptyPath)
    );
    assert!(path(&[1]).is_ancestor(&path(&[1, 0, 5])));
    assert!(
        !path(&[1]).is_ancestor(&path(&[1])),
        "equal is not an ancestor"
    );
    assert!(!path(&[1]).is_ancestor(&path(&[10, 0])));
    assert!(TreePath::new().is_ancestor(&path(&[0])));
    assert!(path(&[3, 1]).is_descendant(&path(&[3])));
}

fn list(
    values: &[&str],
) -> (
    ListModel<String>,
    Vec<hex_toolkit::list_model::ListRowHandle>,
) {
    let model = ListModel::new();
    let handles = values
        .iter()
        .map(|value| model.append(text(value)).unwrap())
        .collect();
    (model, handles)
}

fn values(model: &ListModel<String>) -> Vec<String> {
    model
        .rows()
        .iter()
        .map(|row| row.value.as_ref().clone())
        .collect()
}

#[test]
fn list_handles_stay_stable_across_movement_and_go_stale_after_removal() {
    let (model, handles) = list(&["a", "b", "c"]);
    let (a, b, c) = (handles[0], handles[1], handles[2]);
    model.move_row(a, 2).unwrap();
    assert_eq!(values(&model), ["b", "c", "a"]);
    assert_eq!(
        model.path(a).unwrap(),
        path(&[2]),
        "the handle followed the row"
    );
    assert_eq!(model.handle_for_path(&path(&[0])).unwrap(), b);
    assert_eq!(model.first(), Some(b));
    assert_eq!(model.next_row(b).unwrap(), Some(c));
    assert_eq!(model.next_row(a).unwrap(), None);
    assert_eq!(model.previous_row(b).unwrap(), None);
    assert_eq!(model.previous_row(a).unwrap(), Some(c));
    let removed = model.remove(c).unwrap();
    assert_eq!((removed.index, removed.value.as_str()), (1, "c"));
    assert_eq!(model.get(c).unwrap_err(), ListModelError::StaleHandle);
    assert_eq!(model.next_row(c), Err(ListModelError::StaleHandle));
    let reused = model.append(text("c2")).unwrap();
    assert_ne!(reused, c, "identities are never reused");
    assert_eq!(model.path(c), Err(ListModelError::StaleHandle));
    let (other, foreign) = list(&["x"]);
    assert_eq!(
        model.get(foreign[0]).unwrap_err(),
        ListModelError::ForeignHandle
    );
    assert_eq!(other.len(), 1);
    assert_eq!(
        model.handle_for_path(&path(&[0, 1])),
        Err(ListModelError::InvalidPath)
    );
    assert_eq!(
        model.handle_for_path(&path(&[7])),
        Err(ListModelError::IndexOutOfBounds)
    );
    assert_eq!(ListModel::<String>::new().first(), None);
    let snapshot = model.get(a).unwrap();
    model.move_row(a, 0).unwrap();
    assert_eq!(
        snapshot.path().unwrap(),
        path(&[1]),
        "a snapshot keeps its captured position"
    );
    assert_eq!(model.path(a).unwrap(), path(&[0]));
}

#[test]
fn rejected_list_inserts_and_sets_return_the_callers_value() {
    let (model, handles) = list(&["a", "b"]);
    let error = model.insert(3, text("far")).unwrap_err();
    assert_eq!(
        (error.error, error.value.as_str()),
        (ListModelError::IndexOutOfBounds, "far")
    );
    let stale = model.remove(handles[1]).unwrap().handle;
    let error = model.set(stale, text("lost")).unwrap_err();
    assert_eq!(
        (error.error, error.value.as_str()),
        (ListModelError::StaleHandle, "lost")
    );
    let error = model.insert_after(Some(stale), text("kept")).unwrap_err();
    assert_eq!(error.value, "kept");
    assert_eq!(model.len(), 1, "rejections change nothing");
    let first = handles[0];
    let before = model.get(first).unwrap().value;
    model.set(first, text("A")).unwrap();
    assert_eq!(*before, "a", "an earlier snapshot keeps the old value");
    model.prepend(text("p")).unwrap();
    model.insert_before(Some(first), text("before")).unwrap();
    model.insert_after(Some(first), text("after")).unwrap();
    model.insert_before(None, text("appended")).unwrap();
    model.insert_after(None, text("prepended")).unwrap();
    assert_eq!(
        values(&model),
        ["prepended", "p", "before", "A", "after", "appended"]
    );
}

#[test]
fn list_order_changes_are_atomic_checked_and_deduplicated() {
    let (model, handles) = list(&["a", "b", "c", "d"]);
    let log = Log::default();
    let sink = log.clone();
    model.connect_changed(move |change| {
        sink.push(match &change.kind {
            ListChangeKind::Moved { from, to, .. } => format!("moved {from}->{to}"),
            ListChangeKind::Reordered { old_positions, .. } => {
                format!("reordered {old_positions:?}")
            }
            _ => "other".to_owned(),
        })
    });
    let revision = model.revision();
    assert_eq!(
        model.reorder(&[0, 0, 1, 2]),
        Err(ListModelError::InvalidPermutation)
    );
    assert_eq!(
        model.reorder(&[0, 1]),
        Err(ListModelError::InvalidPermutation)
    );
    assert_eq!(
        model.reorder(&[0, 1, 2, 9]),
        Err(ListModelError::InvalidPermutation)
    );
    model.reorder(&[0, 1, 2, 3]).unwrap();
    model.move_row(handles[1], 1).unwrap();
    assert_eq!(
        model.move_row(handles[1], 4),
        Err(ListModelError::IndexOutOfBounds)
    );
    assert_eq!(
        model.revision(),
        revision,
        "rejections and no-ops keep the revision"
    );
    assert_eq!(log.len(), 0);
    model.reorder(&[3, 0, 1, 2]).unwrap();
    assert_eq!(values(&model), ["d", "a", "b", "c"]);
    // move_before/after compensate for the removed slot; self and adjacent moves are no-ops.
    model.move_before(handles[3], Some(handles[2])).unwrap();
    assert_eq!(values(&model), ["a", "b", "d", "c"]);
    model.move_after(handles[0], Some(handles[0])).unwrap();
    model.move_before(handles[0], Some(handles[1])).unwrap();
    model.move_after(handles[2], None).unwrap();
    assert_eq!(values(&model), ["c", "a", "b", "d"]);
    model.move_before(handles[2], None).unwrap();
    assert_eq!(values(&model), ["a", "b", "d", "c"]);
    model.swap(handles[0], handles[2]).unwrap();
    assert_eq!(values(&model), ["c", "b", "d", "a"]);
    assert_eq!(model.path(handles[0]).unwrap(), path(&[3]));
    assert_eq!(
        log.take(),
        [
            "reordered [3, 0, 1, 2]",
            "moved 0->2",
            "moved 3->0",
            "moved 0->3",
            "reordered [3, 1, 2, 0]"
        ]
    );
    assert_eq!(model.revision(), revision + 5);
}

#[test]
fn list_clear_publishes_one_event_with_every_old_row_and_invalidates_handles() {
    let (model, handles) = list(&["a", "b"]);
    let log = Log::default();
    let (sink, weak) = (log.clone(), model.downgrade());
    model.connect_changed(move |change| {
        let model = weak.upgrade().unwrap();
        match &change.kind {
            ListChangeKind::Cleared(rows) => {
                let old: Vec<_> = rows.iter().map(|row| row.value.as_str()).collect();
                sink.push(format!("cleared r{} {old:?}", change.revision));
                // Reentry from the callback commits a later revision.
                model.append(text("after")).unwrap();
            }
            ListChangeKind::Inserted(row) => {
                sink.push(format!("inserted r{} {}", change.revision, row.value))
            }
            _ => {}
        }
    });
    let revision = model.revision();
    model.clear();
    assert_eq!(
        log.take(),
        [
            format!("cleared r{} [\"a\", \"b\"]", revision + 1),
            format!("inserted r{} after", revision + 2)
        ]
    );
    for handle in handles {
        assert_eq!(model.get(handle).unwrap_err(), ListModelError::StaleHandle);
    }
    assert_eq!(values(&model), ["after"]);
    let empty = ListModel::<String>::new();
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    empty.connect_changed(move |_| counter.set(counter.get() + 1));
    empty.clear();
    assert_eq!(
        (empty.revision(), calls.get()),
        (0, 0),
        "an empty clear is silent"
    );
    let weak = model.downgrade();
    drop(model);
    assert!(
        weak.upgrade().is_none(),
        "observers capture the model weakly"
    );
}

#[test]
fn list_selection_modes_apply_single_browse_and_multiple_policies() {
    let (model, handles) = list(&["a", "b", "c", "d"]);
    let selected = |selection: &ListSelection<String>| -> Vec<String> {
        selection
            .selected_rows()
            .iter()
            .map(|row| row.value.as_ref().clone())
            .collect()
    };
    let browse = ListSelection::new(model.clone(), ListSelectionMode::Browse);
    assert_eq!(selected(&browse), ["a"], "Browse starts on the first row");
    browse.unselect(handles[0]).unwrap();
    assert_eq!(selected(&browse), ["a"], "Browse keeps one row");
    browse.select(handles[2]).unwrap();
    assert_eq!(selected(&browse), ["c"]);
    let single = ListSelection::new(model.clone(), ListSelectionMode::Single);
    assert!(selected(&single).is_empty());
    single.select(handles[1]).unwrap();
    single.select(handles[3]).unwrap();
    assert_eq!(selected(&single), ["d"]);
    assert_eq!(
        single.select_range(handles[0], handles[1]),
        Err(ListSelectionError::MultipleRequired)
    );
    assert_eq!(
        single.select_all(),
        Err(ListSelectionError::MultipleRequired)
    );
    assert_eq!(selected(&single), ["d"], "refusals commit nothing");
    let multiple = ListSelection::new(model.clone(), ListSelectionMode::Multiple);
    multiple.select_range(handles[3], handles[1]).unwrap();
    assert_eq!(
        selected(&multiple),
        ["b", "c", "d"],
        "ranges work in either order"
    );
    multiple.unselect_range(handles[2], handles[2]).unwrap();
    multiple.select(handles[0]).unwrap();
    assert_eq!(selected(&multiple), ["a", "b", "d"]);
    multiple.select_all().unwrap();
    assert_eq!(selected(&multiple).len(), 4);
    multiple.set_mode(ListSelectionMode::Single);
    assert_eq!(
        selected(&multiple),
        ["a"],
        "Single keeps the first selected row"
    );
    multiple.set_mode(ListSelectionMode::None);
    assert!(selected(&multiple).is_empty());
    assert_eq!(
        multiple.select(handles[0]),
        Err(ListSelectionError::SelectionDisabled)
    );
    let (_, foreign) = list(&["x"]);
    assert_eq!(
        browse.select(foreign[0]),
        Err(ListSelectionError::Model(ListModelError::ForeignHandle))
    );
    assert_eq!(
        browse.is_selected(foreign[0]),
        Err(ListSelectionError::Model(ListModelError::ForeignHandle))
    );
}

#[test]
fn selections_follow_stable_rows_and_replace_their_model_with_owned_events() {
    let (model, handles) = list(&["a", "b", "c"]);
    let selection = ListSelection::new(model.clone(), ListSelectionMode::Multiple);
    let log = Log::default();
    let (sink, weak) = (log.clone(), selection.downgrade());
    let nested = Rc::new(Cell::new(false));
    let once = nested.clone();
    selection.connect_changed(move |change| {
        let rows: Vec<_> = change
            .rows
            .iter()
            .map(|row| format!("{}@{}", row.value, row.index))
            .collect();
        sink.push(format!("{:?} {rows:?}", change.kind));
        if change.kind == ListSelectionChangeKind::SelectionChanged && !once.replace(true) {
            let selection = weak.upgrade().unwrap();
            let first = selection.model().first().unwrap();
            selection.unselect(first).unwrap();
        }
    });
    selection.select(handles[0]).unwrap();
    assert_eq!(
        log.take(),
        ["SelectionChanged [\"a@0\"]", "SelectionChanged []"],
        "a nested change is delivered after the committed outer one"
    );
    selection.select_range(handles[1], handles[2]).unwrap();
    log.take();
    model.move_row(handles[2], 0).unwrap();
    assert_eq!(
        log.take(),
        ["ModelChanged [\"c@0\", \"b@2\"]"],
        "membership stays with the rows and reports current positions"
    );
    model.remove(handles[1]).unwrap();
    assert_eq!(log.take(), ["ModelChanged [\"c@0\"]"], "removed rows leave");
    selection.unselect(handles[0]).unwrap();
    assert_eq!(log.len(), 0, "an unchanged selection emits nothing");
    let (replacement, _) = list(&["x", "y"]);
    selection.set_model(replacement.clone());
    assert_eq!(log.take(), ["ModelReplaced []"]);
    model.append(text("ignored")).unwrap();
    assert_eq!(log.len(), 0, "the old model no longer forwards");
    replacement.append(text("z")).unwrap();
    assert_eq!(log.take(), ["ModelChanged []"], "model changes always emit");
    assert!(
        selection.is_selected(handles[2]).is_err(),
        "old handles are foreign now"
    );
    let weak = selection.downgrade();
    drop(selection);
    assert!(
        weak.upgrade().is_none(),
        "the model holds the selection weakly"
    );
    replacement.append(text("after drop")).unwrap();
}

/// A tree: r0 [c0 [g0], c1], r1.
fn tree() -> (TreeModel<String>, [TreeRowHandle; 5]) {
    let model = TreeModel::new();
    let r0 = model.append(None, text("r0")).unwrap();
    let r1 = model.append(None, text("r1")).unwrap();
    let c0 = model.append(Some(r0), text("c0")).unwrap();
    let c1 = model.append(Some(r0), text("c1")).unwrap();
    let g0 = model.append(Some(c0), text("g0")).unwrap();
    (model, [r0, r1, c0, c1, g0])
}

fn names(rows: &[TreeRowSnapshot<String>]) -> Vec<String> {
    rows.iter().map(|row| row.value.as_ref().clone()).collect()
}

#[test]
fn tree_rows_keep_identity_paths_and_strong_references_through_sibling_changes() {
    let (model, [r0, r1, c0, c1, g0]) = tree();
    assert_eq!(model.path(g0).unwrap(), path(&[0, 0, 0]));
    assert_eq!(model.depth(g0).unwrap(), 2);
    assert_eq!(model.ancestors(g0).unwrap(), [c0, r0]);
    assert!(model.is_ancestor(r0, g0).unwrap());
    assert!(!model.is_ancestor(g0, g0).unwrap());
    assert_eq!(model.parent(c1).unwrap(), Some(r0));
    assert_eq!(model.next(c0).unwrap(), Some(c1));
    assert_eq!(model.previous(c0).unwrap(), None);
    assert_eq!(model.nth_child(Some(r0), 1).unwrap(), Some(c1));
    assert_eq!(model.nth_child(Some(r0), 2).unwrap(), None);
    assert_eq!(
        names(&model.subtree(r0).unwrap()),
        ["r0", "c0", "g0", "c1"],
        "preorder"
    );
    let reference = TreeRowReference::from_handle(&model, c1).unwrap();
    let by_path = TreeRowReference::new(&model, &path(&[0, 1])).unwrap();
    assert_eq!(by_path.handle(), c1);
    model.swap(c0, c1).unwrap();
    assert_eq!(
        reference.path(),
        Some(path(&[0, 0])),
        "the reference follows the row"
    );
    assert_eq!(
        model.path(g0).unwrap(),
        path(&[0, 1, 0]),
        "subtrees move along"
    );
    let copy = reference.copy().unwrap();
    model.remove(c1).unwrap();
    assert!(!reference.valid() && !copy.valid());
    assert_eq!(
        reference.copy().map(|_| ()),
        None,
        "a dead reference cannot copy"
    );
    assert_eq!(reference.get().unwrap_err(), TreeModelError::StaleHandle);
    let reused = model.append(Some(r1), text("reuse")).unwrap();
    assert_ne!(reused, c1, "a reused slot is a new generation");
    assert_eq!(model.get(c1).unwrap_err(), TreeModelError::StaleHandle);
    let other = TreeModel::<String>::new();
    assert_eq!(other.validate(r0), Err(TreeModelError::ForeignHandle));
    assert_eq!(
        model.resolve_path(&path(&[5])),
        Err(TreeModelError::IndexOutOfBounds)
    );
    let weak = model.downgrade();
    let held = TreeRowReference::from_handle(&model, r1).unwrap();
    drop(model);
    assert!(
        weak.upgrade().is_some(),
        "a reference keeps its model alive"
    );
    assert_eq!(held.get().unwrap().value.as_str(), "r1");
    drop(held);
    drop(copy);
    drop(reference);
    drop(by_path);
    assert!(weak.upgrade().is_none());
}

#[test]
fn tree_insertion_honours_positions_sibling_conventions_and_rejected_values() {
    let (model, [r0, r1, c0, c1, _]) = tree();
    let error = model.insert(None, -2, text("bad")).unwrap_err();
    assert_eq!(
        (error.error, error.value.as_str()),
        (TreeModelError::InvalidPosition, "bad")
    );
    model.insert(None, 99, text("end")).unwrap();
    model.insert(None, -1, text("end2")).unwrap();
    model.prepend(Some(r0), text("first")).unwrap();
    model
        .insert_before(None, Some(c1), text("before c1"))
        .unwrap();
    model
        .insert_after(None, Some(c0), text("after c0"))
        .unwrap();
    model
        .insert_before(Some(r1), None, text("r1 tail"))
        .unwrap();
    model.insert_after(Some(r1), None, text("r1 head")).unwrap();
    let error = model
        .insert_before(Some(r1), Some(c0), text("mismatch"))
        .unwrap_err();
    assert_eq!(
        (error.error, error.value.as_str()),
        (TreeModelError::ParentMismatch, "mismatch")
    );
    assert_eq!(
        names(&model.children(None).unwrap()),
        ["r0", "r1", "end", "end2"]
    );
    assert_eq!(
        names(&model.children(Some(r0)).unwrap()),
        ["first", "c0", "after c0", "before c1", "c1"]
    );
    assert_eq!(
        names(&model.children(Some(r1)).unwrap()),
        ["r1 head", "r1 tail"]
    );
    let stale = model.remove(c0).unwrap();
    assert_eq!(
        model.get(stale.unwrap()).unwrap().value.as_str(),
        "after c0"
    );
    let error = model.append(Some(c0), text("orphan")).unwrap_err();
    assert_eq!(
        (error.error, error.value.as_str()),
        (TreeModelError::StaleHandle, "orphan")
    );
}

#[test]
fn tree_changes_publish_removed_subtrees_child_toggles_and_values_outside_borrows() {
    let (model, [r0, _r1, c0, c1, g0]) = tree();
    let log = Log::default();
    let (sink, weak) = (log.clone(), model.downgrade());
    model.connect_changed(move |change| {
        let model = weak.upgrade().unwrap();
        let toggled = change
            .parent_child_toggled
            .as_ref()
            .map(|row| format!(" toggled {}", row.value))
            .unwrap_or_default();
        let entry = match &change.kind {
            TreeChangeKind::Inserted(row) => format!("inserted {}", row.value),
            TreeChangeKind::Removed { rows, next_sibling } => {
                let paths: Vec<_> = rows
                    .iter()
                    .map(|row| format!("{}@{}", row.value, row.path.to_path_string().unwrap()))
                    .collect();
                format!("removed {paths:?} next {}", next_sibling.is_some())
            }
            TreeChangeKind::Updated { before, after } => {
                // The model is not borrowed while observers run.
                format!(
                    "updated {}->{} len {}",
                    before.value,
                    after.value,
                    model.len()
                )
            }
            TreeChangeKind::Reordered { old_positions, .. } => {
                format!("reordered {old_positions:?}")
            }
        };
        sink.push(format!("r{} {entry}{toggled}", change.revision));
    });
    let revision = model.revision();
    model.set(g0, text("G0")).unwrap();
    model.remove(c0).unwrap();
    model.remove(c1).unwrap();
    model.append(Some(r0), text("again")).unwrap();
    let r = revision;
    assert_eq!(
        log.take(),
        [
            format!("r{} updated g0->G0 len 5", r + 1),
            format!("r{} removed [\"c0@0:0\", \"G0@0:0:0\"] next true", r + 2),
            format!("r{} removed [\"c1@0:0\"] next false toggled r0", r + 3),
            format!("r{} inserted again toggled r0", r + 4),
        ]
    );
    assert_eq!(model.len(), 3);
    let error = model.set(c0, text("gone")).unwrap_err();
    assert_eq!(error.value, "gone");
}

#[test]
fn tree_permutations_and_moves_are_sibling_only_and_atomic() {
    let model = TreeModel::new();
    let parent = model.append(None, text("p")).unwrap();
    let other = model.append(None, text("q")).unwrap();
    let kids: Vec<_> = ["a", "b", "c"]
        .iter()
        .map(|name| model.append(Some(parent), text(name)).unwrap())
        .collect();
    let grandchild = model.append(Some(kids[0]), text("a-child")).unwrap();
    let revision = model.revision();
    assert_eq!(
        model.reorder(Some(parent), &[0, 0, 1]),
        Err(TreeModelError::InvalidPermutation)
    );
    assert_eq!(
        model.reorder(Some(parent), &[1, 0]),
        Err(TreeModelError::InvalidPermutation)
    );
    model.reorder(Some(parent), &[0, 1, 2]).unwrap();
    model.reorder(Some(other), &[]).unwrap();
    assert_eq!(
        model.revision(),
        revision,
        "identity orders keep the revision"
    );
    model.reorder(Some(parent), &[2, 0, 1]).unwrap();
    assert_eq!(
        names(&model.children(Some(parent)).unwrap()),
        ["c", "a", "b"]
    );
    assert_eq!(model.path(grandchild).unwrap(), path(&[0, 1, 0]));
    assert_eq!(model.swap(kids[0], other), Err(TreeModelError::NotSiblings));
    assert_eq!(
        model.move_before(kids[0], Some(other)),
        Err(TreeModelError::NotSiblings)
    );
    model.move_before(kids[2], None).unwrap();
    assert_eq!(
        names(&model.children(Some(parent)).unwrap()),
        ["a", "b", "c"]
    );
    model.move_after(kids[2], None).unwrap();
    model.move_after(kids[0], Some(kids[1])).unwrap();
    assert_eq!(
        names(&model.children(Some(parent)).unwrap()),
        ["c", "b", "a"]
    );
    model.move_before(kids[1], Some(kids[1])).unwrap();
    assert_eq!(model.path(grandchild).unwrap(), path(&[0, 2, 0]));
    assert_eq!(model.revision(), revision + 4);
}

/// A sort proxy comparing values alphabetically, plus a call counter.
fn alphabetical(order: TreeSortOrder) -> (TreeSortPolicy<String>, Rc<Cell<u32>>) {
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    let policy = TreeSortPolicy::compared(order, move |left: &TreeRowSnapshot<String>, right| {
        counter.set(counter.get() + 1);
        left.value.cmp(&right.value)
    });
    (policy, calls)
}

fn sorted_names(sort: &TreeModelSort<String>, parent: Option<TreeRowHandle>) -> Vec<String> {
    let parent = parent.map(|handle| sort.from_source_handle(handle).unwrap());
    sort.children(parent)
        .unwrap()
        .iter()
        .map(|row| row.source.value.as_ref().clone())
        .collect()
}

#[test]
fn sort_proxies_order_each_level_stably_without_touching_the_source() {
    let source = TreeModel::new();
    let top: Vec<_> = ["pear", "apple", "fig", "apple"]
        .iter()
        .map(|name| source.append(None, text(name)).unwrap())
        .collect();
    for name in ["z", "m", "a"] {
        source.append(Some(top[2]), text(name)).unwrap();
    }
    let sort = TreeModelSort::new(source.clone()).unwrap();
    assert_eq!(sorted_names(&sort, None), ["pear", "apple", "fig", "apple"]);
    let (ascending, calls) = alphabetical(TreeSortOrder::Ascending);
    sort.set_policy(ascending.clone()).unwrap();
    assert!(calls.get() > 0);
    assert_eq!(sorted_names(&sort, None), ["apple", "apple", "fig", "pear"]);
    assert_eq!(sorted_names(&sort, Some(top[2])), ["a", "m", "z"]);
    let first_apple = sort.from_source_handle(top[1]).unwrap();
    assert_eq!(
        sort.path(first_apple).unwrap(),
        path(&[0]),
        "equal keys keep source order"
    );
    assert_eq!(
        sort.path(sort.from_source_handle(top[3]).unwrap()).unwrap(),
        path(&[1])
    );
    let made = calls.get();
    sort.set_policy(ascending).unwrap();
    assert_eq!(calls.get(), made, "the same policy is a no-op");
    sort.set_policy(alphabetical(TreeSortOrder::Descending).0)
        .unwrap();
    assert_eq!(sorted_names(&sort, None), ["pear", "fig", "apple", "apple"]);
    assert_eq!(
        sort.convert_child_path_to_path(&path(&[2, 0])).unwrap(),
        path(&[1, 0]),
        "z sorts first under fig"
    );
    assert_eq!(
        sort.convert_path_to_child_path(&path(&[0])).unwrap(),
        path(&[0])
    );
    let source_names: Vec<_> = source
        .children(None)
        .unwrap()
        .iter()
        .map(|row| row.value.as_ref().clone())
        .collect();
    assert_eq!(
        source_names,
        ["pear", "apple", "fig", "apple"],
        "the source is untouched"
    );
    sort.reset().unwrap();
    assert_eq!(sorted_names(&sort, None), ["pear", "apple", "fig", "apple"]);
    sort.set_policy(TreeSortPolicy::SourceOrder(TreeSortOrder::Descending))
        .unwrap();
    assert_eq!(sorted_names(&sort, None), ["apple", "fig", "apple", "pear"]);
}

#[test]
fn sort_proxies_map_handles_keep_history_and_own_their_source() {
    let source = TreeModel::new();
    let b = source.append(None, text("b")).unwrap();
    let a = source.append(None, text("a")).unwrap();
    let sort = TreeModelSort::new(source.clone()).unwrap();
    sort.set_policy(alphabetical(TreeSortOrder::Ascending).0)
        .unwrap();
    let log = Log::default();
    let sink = log.clone();
    sort.connect_changed(move |change| {
        sink.push(format!(
            "change {} -> {} policy {}",
            change.before.len(),
            change.after.len(),
            change.policy_changed
        ))
    });
    let sink = log.clone();
    sort.connect_row_signal(move |signal| {
        sink.push(match signal {
            TreeRowSignal::RowInserted { path, .. } => format!("inserted {path:?}"),
            TreeRowSignal::RowDeleted { path } => format!("deleted {path:?}"),
            TreeRowSignal::RowChanged { path, .. } => format!("changed {path:?}"),
            TreeRowSignal::RowsReordered { .. } => "reordered".to_owned(),
            TreeRowSignal::RowHasChildToggled { .. } => "toggled".to_owned(),
        })
    });
    let handle_b = sort.from_source_handle(b).unwrap();
    assert_eq!(sort.to_source_handle(handle_b).unwrap(), b);
    let history = sort.historical_snapshot();
    source.append(None, text("0")).unwrap();
    assert_eq!(
        sort.path(handle_b).unwrap(),
        path(&[2]),
        "identity survives resorting"
    );
    assert_eq!(history.len(), 2, "an old image stays owned and unchanged");
    assert_eq!(history.get(handle_b).unwrap().path.as_ref(), &path(&[1]));
    let entries = log.take();
    assert!(
        entries.contains(&"change 2 -> 3 policy false".to_owned()),
        "{entries:?}"
    );
    source.remove(a).unwrap();
    assert_eq!(
        sort.from_source_handle(a),
        Err(TreeSortError::Source(TreeModelError::StaleHandle))
    );
    let other = TreeModelSort::new(TreeModel::<String>::new()).unwrap();
    assert_eq!(
        other.get(handle_b).err(),
        Some(TreeSortError::ForeignHandle)
    );
    assert!(!other.iter_is_valid(handle_b));
    let weak_sort = sort.downgrade();
    let weak_source = source.downgrade();
    drop(source);
    assert!(weak_source.upgrade().is_some(), "the proxy owns its source");
    let live_source = sort.source();
    drop(sort);
    assert!(
        weak_sort.upgrade().is_none(),
        "the source does not keep the proxy"
    );
    live_source.append(None, text("after")).unwrap();
}

/// Source: fruit [apple, kiwi [seed]], veg [leek], nut.
fn produce() -> (TreeModel<String>, [TreeRowHandle; 7]) {
    let source = TreeModel::new();
    let fruit = source.append(None, text("fruit")).unwrap();
    let apple = source.append(Some(fruit), text("apple")).unwrap();
    let kiwi = source.append(Some(fruit), text("kiwi")).unwrap();
    let seed = source.append(Some(kiwi), text("seed")).unwrap();
    let veg = source.append(None, text("veg")).unwrap();
    let leek = source.append(Some(veg), text("leek")).unwrap();
    let nut = source.append(None, text("nut")).unwrap();
    (source, [fruit, apple, kiwi, seed, veg, leek, nut])
}

#[test]
fn filters_hide_whole_subtrees_and_expose_only_virtual_root_children() {
    let (source, [fruit, apple, kiwi, seed, veg, _leek, nut]) = produce();
    let filter = TreeModelFilter::new(&source, None, |row| !row.value.starts_with('k')).unwrap();
    let snapshot = filter.snapshot().unwrap();
    let visible: Vec<_> = snapshot
        .rows()
        .iter()
        .map(|row| row.source.value.as_ref().clone())
        .collect();
    assert_eq!(
        visible,
        ["fruit", "apple", "veg", "leek", "nut"],
        "seed hides with kiwi"
    );
    assert_eq!(filter.source_to_handle(seed).unwrap(), None);
    let apple_row = filter.source_to_handle(apple).unwrap().unwrap();
    assert_eq!(apple_row.source_handle(), apple);
    assert_eq!(
        filter
            .source_path_to_path(&path(&[2]))
            .unwrap()
            .map(|path| path.as_ref().clone()),
        Some(path(&[2]))
    );
    assert_eq!(filter.source_path_to_path(&path(&[0, 1])).unwrap(), None);
    let rooted = TreeModelFilter::new(&source, Some(fruit), |_| true).unwrap();
    let names: Vec<_> = rooted
        .children(None)
        .unwrap()
        .iter()
        .map(|row| row.source.value.as_ref().clone())
        .collect();
    assert_eq!(
        names,
        ["apple", "kiwi"],
        "the virtual root itself is not a row"
    );
    let kiwi_row = rooted.source_to_handle(kiwi).unwrap().unwrap();
    assert_eq!(
        rooted.snapshot().unwrap().path(kiwi_row).unwrap().as_ref(),
        &path(&[1])
    );
    assert_eq!(
        rooted
            .path_to_source_path(&path(&[1, 0]))
            .unwrap()
            .map(|path| path.as_ref().clone()),
        Some(path(&[0, 1, 0]))
    );
    assert_eq!(
        rooted.source_to_handle(nut).unwrap(),
        None,
        "outside the root"
    );
    source.remove(fruit).unwrap();
    assert!(
        rooted.snapshot().unwrap().root_missing(),
        "root deletion is reported"
    );
    assert_eq!(
        filter
            .source_to_handle(veg)
            .unwrap()
            .unwrap()
            .source_handle(),
        veg,
        "the rest keeps its identity after the removal"
    );
    assert_eq!(
        filter.get(apple_row).unwrap_err(),
        TreeFilterError::Source(TreeModelError::StaleHandle)
    );
}

#[test]
fn filters_refilter_atomically_and_deliver_owned_changes() {
    let (source, [_, apple, kiwi, _, _, _, _]) = produce();
    let threshold = Rc::new(Cell::new(4usize));
    let limit = threshold.clone();
    let filter =
        TreeModelFilter::new(&source, None, move |row| row.value.len() <= limit.get()).unwrap();
    filter.snapshot().unwrap();
    let log = Log::default();
    let sink = log.clone();
    filter.connect_changed(move |change| {
        sink.push(format!(
            "change {} -> {}",
            change.before.len(),
            change.after.len()
        ))
    });
    let visible = |filter: &TreeModelFilter<String>| -> Vec<String> {
        filter
            .snapshot()
            .unwrap()
            .rows()
            .iter()
            .map(|row| row.source.value.as_ref().clone())
            .collect()
    };
    assert_eq!(
        visible(&filter),
        ["veg", "leek", "nut"],
        "a hidden parent hides its whole subtree"
    );
    let before = filter.cached_snapshot();
    threshold.set(5);
    assert_eq!(
        visible(&filter).len(),
        3,
        "predicate state needs an explicit refilter"
    );
    filter.refilter().unwrap();
    assert_eq!(
        visible(&filter),
        ["fruit", "apple", "kiwi", "seed", "veg", "leek", "nut"]
    );
    assert_eq!(before.len(), 3, "an old projection stays owned");
    assert!(log.take().contains(&"change 3 -> 7".to_owned()));
    source.set(apple, text("pineapple")).unwrap();
    assert_eq!(
        filter.source_to_handle(apple).unwrap(),
        None,
        "source edits refilter"
    );
    let kiwi_row = filter.source_to_handle(kiwi).unwrap().unwrap();
    assert_eq!(filter.to_source_handle(kiwi_row).unwrap(), kiwi);
    let foreign = TreeModelFilter::new_all(&TreeModel::<String>::new(), None).unwrap();
    assert_eq!(
        foreign.get(kiwi_row).unwrap_err(),
        TreeFilterError::ForeignHandle
    );
    assert_eq!(
        filter.set_visible_func(|_| true),
        Err(TreeFilterError::AlreadyConfigured)
    );
    let weak_filter = filter.downgrade();
    let weak_source = source.downgrade();
    drop(source);
    assert!(
        weak_source.upgrade().is_some(),
        "the filter owns its source"
    );
    drop(filter);
    assert!(weak_filter.upgrade().is_none());
    assert!(
        weak_source.upgrade().is_none(),
        "no callback cycle keeps either alive"
    );
}
