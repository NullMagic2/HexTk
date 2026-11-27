//! Module: hex_toolkit.tests.verify_hex.h07b.models
//! Purpose: Verify row references, ownership and lifecycle of the flat list model, its
//! selection, the tree model and its sort and filter proxies.
//! Created: 2026-11-24
//! Architecture: Values count their drops (and have neither Clone nor PartialEq) so tests prove
//! when models, snapshots and events release them; observers record committed events and run
//! reentrant mutations to check nested delivery order and historical snapshots.

use crate::hex_h07_support::Log;
use hex_toolkit::list_model::{ListChangeKind, ListModel, ListModelError, ListRowReference};
use hex_toolkit::list_selection::{
    ListSelection, ListSelectionChangeKind, ListSelectionError, ListSelectionMode,
};
use hex_toolkit::tree_model::{TreeChangeKind, TreeModel, TreeModelError, TreeRowSnapshot};
use hex_toolkit::tree_model_filter::{TreeFilterError, TreeModelFilter};
use hex_toolkit::tree_model_sort::{TreeModelSort, TreeSortError, TreeSortOrder, TreeSortPolicy};
use hex_toolkit::tree_path::TreePath;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn path(indices: &[i32]) -> TreePath {
    TreePath::from_indices(indices).unwrap()
}

/// A value without Clone or equality whose drop is counted.
#[derive(Debug)]
struct Tracked {
    name: &'static str,
    drops: Rc<Cell<usize>>,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}

fn tracked(name: &'static str, drops: &Rc<Cell<usize>>) -> Tracked {
    Tracked {
        name,
        drops: drops.clone(),
    }
}

fn names(model: &ListModel<Tracked>) -> Vec<&'static str> {
    model.rows().iter().map(|row| row.value.name).collect()
}

#[test]
fn list_references_follow_their_row_and_never_revive_after_removal() {
    let drops = Rc::new(Cell::new(0));
    let model = ListModel::new();
    let a = model.append(tracked("a", &drops)).unwrap();
    let b = model.append(tracked("b", &drops)).unwrap();
    let c = model.append(tracked("c", &drops)).unwrap();
    let reference = ListRowReference::new(&model, &path(&[1])).unwrap();
    assert_eq!(reference.handle(), b);
    assert_eq!(reference.get().unwrap().value.name, "b");
    assert!(reference.valid());
    let other = ListModel::new();
    let foreign = other.append(tracked("x", &drops)).unwrap();
    for (got, want, case) in [
        (
            ListRowReference::new(&model, &path(&[1, 0])).err(),
            ListModelError::InvalidPath,
            "two-index path",
        ),
        (
            ListRowReference::new(&model, &TreePath::new()).err(),
            ListModelError::InvalidPath,
            "empty path",
        ),
        (
            ListRowReference::new(&model, &path(&[3])).err(),
            ListModelError::IndexOutOfBounds,
            "past the end",
        ),
        (
            ListRowReference::from_handle(&model, foreign).err(),
            ListModelError::ForeignHandle,
            "foreign handle",
        ),
    ] {
        assert_eq!(got, Some(want), "{case}");
    }
    model.prepend(tracked("p", &drops)).unwrap();
    assert_eq!(reference.path(), Some(path(&[2])), "insertion before it");
    model.move_row(b, 0).unwrap();
    assert_eq!(reference.path(), Some(path(&[0])), "moved row");
    model.reorder(&[3, 2, 1, 0]).unwrap();
    assert_eq!(names(&model), ["c", "a", "p", "b"]);
    assert_eq!(reference.path(), Some(path(&[3])), "permutation");
    model.swap(b, c).unwrap();
    assert_eq!(reference.path(), Some(path(&[0])), "swap");
    let copy = reference.copy().expect("a live reference copies");
    assert_eq!(copy.handle(), b);
    assert!(copy.model().revision() == model.revision());
    let removed = model.remove(b).unwrap();
    assert_eq!(removed.value.name, "b");
    assert_eq!(reference.path(), None);
    assert!(!reference.valid() && !copy.valid());
    assert_eq!(reference.get().unwrap_err(), ListModelError::StaleHandle);
    assert!(reference.copy().is_none(), "a dead reference does not copy");
    assert_eq!(
        ListRowReference::from_handle(&model, b).err(),
        Some(ListModelError::StaleHandle)
    );
    model.insert(0, tracked("b2", &drops)).unwrap();
    assert_eq!(
        reference.path(),
        None,
        "a new row at the old place does not revive it"
    );
    assert_eq!(drops.get(), 0, "the removed snapshot still owns b");
    drop(removed);
    assert_eq!(drops.get(), 1);
    let live = ListRowReference::from_handle(&model, a).unwrap();
    let weak = model.downgrade();
    drop((model, reference, copy));
    let kept = weak.upgrade().expect("a reference owns its whole model");
    assert_eq!(kept.len(), 4);
    drop(kept);
    assert_eq!(live.get().unwrap().value.name, "a");
    assert_eq!(drops.get(), 1, "no row value was cloned or dropped");
    drop(live);
    assert!(weak.upgrade().is_none());
    assert_eq!(drops.get(), 5, "the last reference released c, a, p and b2");
    drop(other);
    assert_eq!(drops.get(), 6);
}

#[test]
fn list_model_events_keep_removed_values_alive_through_reentrant_callbacks() {
    let drops = Rc::new(Cell::new(0));
    let model = ListModel::new();
    let a = model.append(tracked("a", &drops)).unwrap();
    model.append(tracked("b", &drops)).unwrap();
    let log = Log::default();
    let (sink, weak, counter) = (log.clone(), model.downgrade(), drops.clone());
    let handler = model.connect_changed(move |change| {
        let model = weak.upgrade().unwrap();
        match &change.kind {
            ListChangeKind::Cleared(rows) => {
                sink.push(format!(
                    "cleared r{} {} rows, drops {}",
                    change.revision,
                    rows.len(),
                    counter.get()
                ));
                if model.is_empty() {
                    model.append(tracked("late", &counter)).unwrap();
                }
                sink.push(format!("after reentry drops {}", counter.get()));
            }
            ListChangeKind::Inserted(row) => {
                sink.push(format!("inserted r{} {}", change.revision, row.value.name))
            }
            ListChangeKind::Updated { before, after } => sink.push(format!(
                "updated r{} {}->{}",
                change.revision, before.value.name, after.value.name
            )),
            ListChangeKind::Removed(row) => {
                sink.push(format!("removed r{} {}", change.revision, row.value.name))
            }
            _ => {}
        }
    });
    model.set(a, tracked("A", &drops)).unwrap();
    assert_eq!(drops.get(), 1, "the old value drops after delivery");
    model.clear();
    assert_eq!(
        log.take(),
        [
            "updated r3 a->A",
            "cleared r4 2 rows, drops 1",
            "inserted r5 late",
            "after reentry drops 1",
        ],
        "the nested insert is delivered inside the clear callback"
    );
    assert_eq!(drops.get(), 3, "A and b drop once the Cleared event ends");
    assert_eq!(names(&model), ["late"]);
    assert_eq!(model.revision(), 5);
    assert!(model.disconnect_changed(handler));
    assert!(!model.disconnect_changed(handler), "second disconnect");
    let other = ListModel::<Tracked>::new();
    let foreign = other.connect_changed(|_| {});
    assert!(
        !model.disconnect_changed(foreign),
        "a foreign handler id is refused"
    );
    let late = model.first().unwrap();
    model.remove(late).unwrap();
    assert!(log.names().is_empty(), "nothing after disconnection");
    assert_eq!(model.get(late).unwrap_err(), ListModelError::StaleHandle);
    assert_eq!(model.path(late), Err(ListModelError::StaleHandle));
    assert_eq!(model.previous_row(late), Err(ListModelError::StaleHandle));
    assert_eq!(drops.get(), 4);
    let weak = model.downgrade();
    drop(model);
    assert!(weak.upgrade().is_none());
}

#[test]
fn list_relative_edits_on_stale_or_foreign_rows_change_nothing() {
    let drops = Rc::new(Cell::new(0));
    let model = ListModel::new();
    let a = model.append(tracked("a", &drops)).unwrap();
    let b = model.append(tracked("b", &drops)).unwrap();
    let c = model.append(tracked("c", &drops)).unwrap();
    let other = ListModel::new();
    let foreign = other.append(tracked("x", &drops)).unwrap();
    model.remove(c).unwrap();
    assert_eq!(drops.get(), 1);
    let revision = model.revision();
    let events = Rc::new(Cell::new(0));
    let counter = events.clone();
    model.connect_changed(move |_| counter.set(counter.get() + 1));
    let refused = model
        .insert_before(Some(c), tracked("y", &drops))
        .unwrap_err();
    assert_eq!(
        (refused.error, refused.value.name),
        (ListModelError::StaleHandle, "y")
    );
    drop(refused);
    let refused = model
        .insert_after(Some(foreign), tracked("z", &drops))
        .unwrap_err();
    assert_eq!(refused.error, ListModelError::ForeignHandle);
    drop(refused);
    assert_eq!(
        model.move_before(a, Some(c)),
        Err(ListModelError::StaleHandle)
    );
    assert_eq!(
        model.move_after(c, Some(a)),
        Err(ListModelError::StaleHandle)
    );
    assert_eq!(
        model.move_before(a, Some(foreign)),
        Err(ListModelError::ForeignHandle)
    );
    assert_eq!(model.swap(a, c), Err(ListModelError::StaleHandle));
    assert_eq!(model.swap(foreign, a), Err(ListModelError::ForeignHandle));
    assert_eq!(model.next_row(foreign), Err(ListModelError::ForeignHandle));
    assert_eq!(model.move_row(c, 0), Err(ListModelError::StaleHandle));
    assert_eq!(
        (model.revision(), events.get(), names(&model)),
        (revision, 0, vec!["a", "b"]),
        "refusals keep revision, events and order"
    );
    // No-op moves keep everything too; swapping a row with itself is an identity order.
    model.move_after(a, None).unwrap();
    model.move_before(b, None).unwrap();
    model.move_before(a, Some(b)).unwrap();
    model.swap(b, b).unwrap();
    assert_eq!((model.revision(), events.get()), (revision, 0));
    model.swap(a, b).unwrap();
    assert_eq!(names(&model), ["b", "a"]);
    assert_eq!((model.revision(), events.get()), (revision + 1, 1));
    model.clear();
    assert_eq!(model.first(), None);
    assert_eq!(model.next_row(a), Err(ListModelError::StaleHandle));
    model.clear();
    assert_eq!(
        (model.revision(), events.get()),
        (revision + 2, 2),
        "the second clear of an empty model is silent"
    );
    assert_eq!(drops.get(), 5, "y, z, a and b dropped; x remains");
}

#[test]
fn list_selection_survives_model_edits_and_delivers_nested_events_in_order() {
    let model: ListModel<&'static str> = ListModel::new();
    let selection = ListSelection::new(model.clone(), ListSelectionMode::Browse);
    assert!(selection.selected_rows().is_empty(), "empty Browse model");
    let log = Log::default();
    let (sink, weak) = (log.clone(), selection.downgrade());
    selection.connect_changed(move |change| {
        let selected: Vec<String> = change
            .rows
            .iter()
            .map(|row| row.value.to_string())
            .collect();
        sink.push(format!("{:?} {selected:?}", change.kind));
        let selection = weak.upgrade().unwrap();
        if change.kind == ListSelectionChangeKind::ModeChanged
            && selection.mode() == ListSelectionMode::Multiple
        {
            selection.select_all().unwrap();
            sink.push("select_all returned".to_owned());
        }
    });
    let a = model.append("a").unwrap();
    assert_eq!(
        log.take(),
        ["ModelChanged [\"a\"]"],
        "Browse adopts the first row"
    );
    model.append("b").unwrap();
    let c = model.append("c").unwrap();
    selection.select(c).unwrap();
    model.move_row(c, 0).unwrap();
    assert_eq!(
        selection.is_selected(c),
        Ok(true),
        "membership follows the row"
    );
    assert_eq!(selection.selected_rows()[0].index, 0);
    log.take();
    model.remove(c).unwrap();
    assert_eq!(
        log.take(),
        ["ModelChanged [\"a\"]"],
        "removing the selected row falls back to the first row"
    );
    assert_eq!(
        selection.select(c),
        Err(ListSelectionError::Model(ListModelError::StaleHandle))
    );
    assert_eq!(
        selection.unselect_range(a, c),
        Err(ListSelectionError::Model(ListModelError::StaleHandle))
    );
    selection.set_mode(ListSelectionMode::Multiple);
    assert_eq!(
        log.take(),
        [
            "ModeChanged [\"a\"]",
            "SelectionChanged [\"a\", \"b\"]",
            "select_all returned"
        ],
        "a nested change is delivered before the outer handler returns"
    );
    model.clear();
    assert_eq!(log.take(), ["ModelChanged []"]);
    assert_eq!(
        selection.is_selected(a),
        Err(ListSelectionError::Model(ListModelError::StaleHandle))
    );
    selection.set_mode(ListSelectionMode::Browse);
    let d = model.append("d").unwrap();
    assert_eq!(log.take(), ["ModeChanged []", "ModelChanged [\"d\"]"]);
    assert_eq!(selection.is_selected(d), Ok(true));
    let weak_selection = selection.downgrade();
    drop(selection);
    assert!(
        weak_selection.upgrade().is_none(),
        "the model does not own the selection"
    );
    model.append("e").unwrap();
    assert!(log.names().is_empty(), "a dropped selection hears nothing");
}

#[test]
fn list_selection_model_replacement_keeps_only_handles_of_the_new_model() {
    let first = ListModel::new();
    let a = first.append(1).unwrap();
    let b = first.append(2).unwrap();
    let selection = ListSelection::new(first.clone(), ListSelectionMode::Multiple);
    selection.select_all().unwrap();
    let kinds = Rc::new(RefCell::new(Vec::new()));
    let sink = kinds.clone();
    let observer = selection.connect_changed(move |change| {
        sink.borrow_mut()
            .push((change.kind, change.before.len(), change.rows.len()));
    });
    let second = ListModel::new();
    let x = second.append(10).unwrap();
    selection.set_model(second.clone());
    assert_eq!(
        kinds.take(),
        [(ListSelectionChangeKind::ModelReplaced, 2, 0)],
        "the old handles are reported and none survives"
    );
    assert!(selection.model().len() == 1);
    assert_eq!(
        selection.select(a),
        Err(ListSelectionError::Model(ListModelError::ForeignHandle))
    );
    first.remove(b).unwrap();
    assert!(kinds.borrow().is_empty(), "the old model is detached");
    selection.select(x).unwrap();
    selection.set_model(second.clone());
    assert_eq!(
        kinds.take(),
        [
            (ListSelectionChangeKind::SelectionChanged, 0, 1),
            (ListSelectionChangeKind::ModelReplaced, 1, 1)
        ],
        "replacing with the same model always emits and keeps its rows"
    );
    selection.select(x).unwrap();
    assert!(
        kinds.borrow().is_empty(),
        "an unchanged selection is silent"
    );
    assert!(selection.disconnect_changed(observer));
    assert!(!selection.disconnect_changed(observer));
    let weak_first = first.downgrade();
    drop(first);
    assert!(
        weak_first.upgrade().is_none(),
        "the replaced model is released"
    );
}

fn tree_names(
    model: &TreeModel<&'static str>,
    parent: Option<hex_toolkit::tree_model::TreeRowHandle>,
) -> Vec<&'static str> {
    model
        .children(parent)
        .unwrap()
        .iter()
        .map(|row| *row.value)
        .collect()
}

#[test]
fn tree_model_edits_on_removed_rows_refuse_and_reused_slots_stay_distinct() {
    let model = TreeModel::new();
    let a = model.append(None, "a").unwrap();
    let a1 = model.append(Some(a), "a1").unwrap();
    let a2 = model.append(Some(a), "a2").unwrap();
    let b = model.append(None, "b").unwrap();
    let removed = model.subtree(a).unwrap();
    assert_eq!(
        model.remove(a).unwrap(),
        Some(b),
        "the next sibling is returned"
    );
    let revision = model.revision();
    for (got, case) in [
        (model.validate(a), "root"),
        (model.validate(a1), "child"),
        (model.validate(a2), "second child"),
    ] {
        assert_eq!(got, Err(TreeModelError::StaleHandle), "{case}");
    }
    let refused = model.append(Some(a), "orphan").unwrap_err();
    assert_eq!(
        (refused.error, refused.value),
        (TreeModelError::StaleHandle, "orphan")
    );
    let refused = model.insert(None, -2, "negative").unwrap_err();
    assert_eq!(refused.error, TreeModelError::InvalidPosition);
    let refused = model
        .insert_after(Some(b), Some(a1), "mismatch")
        .unwrap_err();
    assert_eq!(refused.error, TreeModelError::StaleHandle);
    assert_eq!(model.set(a1, "x").unwrap_err().value, "x");
    assert_eq!(model.remove(a), Err(TreeModelError::StaleHandle));
    assert_eq!(model.swap(a, b), Err(TreeModelError::StaleHandle));
    assert_eq!(
        model.move_before(b, Some(a)),
        Err(TreeModelError::StaleHandle)
    );
    assert_eq!(
        model.reorder(Some(a), &[]),
        Err(TreeModelError::StaleHandle)
    );
    assert_eq!(model.path(a2), Err(TreeModelError::StaleHandle));
    assert_eq!(model.revision(), revision, "refusals commit nothing");
    // New rows reuse freed slots under new generations.
    let c = model.append(None, "c").unwrap();
    let c1 = model.append(Some(c), "c1").unwrap();
    let c2 = model.append(Some(c), "c2").unwrap();
    for old in [a, a1, a2] {
        assert!(![c, c1, c2].contains(&old));
        assert_eq!(model.validate(old), Err(TreeModelError::StaleHandle));
    }
    assert_eq!(model.len(), 4);
    assert_eq!(
        removed
            .iter()
            .map(|row| (row.path.indices().to_vec(), *row.value))
            .collect::<Vec<_>>(),
        [(vec![0], "a"), (vec![0, 0], "a1"), (vec![0, 1], "a2")],
        "the earlier subtree snapshot keeps its old paths"
    );
    // Moves stay within a level; identity orders keep the revision.
    let revision = model.revision();
    assert_eq!(model.swap(b, c1), Err(TreeModelError::NotSiblings));
    assert_eq!(
        model.move_after(c1, Some(b)),
        Err(TreeModelError::NotSiblings)
    );
    model.reorder(Some(c), &[0, 1]).unwrap();
    model.reorder(Some(c1), &[]).unwrap();
    assert_eq!(model.revision(), revision);
    model.move_before(c, Some(b)).unwrap();
    assert_eq!(tree_names(&model, None), ["c", "b"]);
    assert_eq!(
        model.path(c2).unwrap(),
        path(&[0, 1]),
        "children move with c"
    );
    assert_eq!(tree_names(&model, Some(c)), ["c1", "c2"]);
    assert_eq!(model.revision(), revision + 1);
}

#[test]
fn tree_model_observers_get_bundled_toggles_and_values_drop_after_delivery() {
    let drops = Rc::new(Cell::new(0));
    let model: TreeModel<Tracked> = TreeModel::new();
    let log = Log::default();
    let (sink, weak, counter) = (log.clone(), model.downgrade(), drops.clone());
    let handler = model.connect_changed(move |change| {
        let toggled = change
            .parent_child_toggled
            .as_ref()
            .map(|row| format!(" toggled {}({})", row.value.name, row.child_count))
            .unwrap_or_default();
        let model = weak.upgrade().unwrap();
        let what = match &change.kind {
            TreeChangeKind::Inserted(row) => format!("inserted {}", row.value.name),
            TreeChangeKind::Removed { rows, .. } => {
                let names: Vec<_> = rows.iter().map(|row| row.value.name).collect();
                format!("removed {names:?} drops {}", counter.get())
            }
            TreeChangeKind::Updated { before, after } => {
                format!("updated {}->{}", before.value.name, after.value.name)
            }
            TreeChangeKind::Reordered { old_positions, .. } => {
                format!("reordered {old_positions:?}")
            }
        };
        sink.push(format!(
            "r{} {what}{toggled} live {}",
            change.revision,
            model.len()
        ));
    });
    let root = model.append(None, tracked("root", &drops)).unwrap();
    let child = model.append(Some(root), tracked("child", &drops)).unwrap();
    model.append(Some(child), tracked("leaf", &drops)).unwrap();
    model.set(root, tracked("ROOT", &drops)).unwrap();
    assert_eq!(drops.get(), 1, "the replaced value dropped after its event");
    model.remove(child).unwrap();
    assert_eq!(
        log.take(),
        [
            "r1 inserted root live 1",
            "r2 inserted child toggled root(1) live 2",
            "r3 inserted leaf toggled child(1) live 3",
            "r4 updated root->ROOT live 3",
            "r5 removed [\"child\", \"leaf\"] drops 1 toggled ROOT(0) live 1",
        ],
        "first-child and last-child changes carry the committed parent"
    );
    assert_eq!(drops.get(), 3, "removed values outlive the callback only");
    assert!(model.disconnect_changed(handler));
    assert!(!model.disconnect_changed(handler));
    let weak = model.downgrade();
    drop(model);
    assert!(
        weak.upgrade().is_none(),
        "the observer held the model weakly"
    );
    assert_eq!(drops.get(), 4);
}

type Row = TreeRowSnapshot<&'static str>;

fn sort_names(sort: &TreeModelSort<&'static str>) -> Vec<&'static str> {
    sort.snapshot()
        .unwrap()
        .rows()
        .iter()
        .map(|row| *row.source.value)
        .collect()
}

#[test]
fn tree_sort_rejects_source_changes_and_recursion_during_comparison() {
    let source = TreeModel::new();
    let b = source.append(None, "b").unwrap();
    source.append(None, "a").unwrap();
    source.append(None, "c").unwrap();
    let sort = TreeModelSort::new(source.clone()).unwrap();
    assert_eq!(sort.children(None).unwrap().len(), 3);
    let commits = Rc::new(Cell::new(0));
    let counter = commits.clone();
    sort.connect_changed(move |_| counter.set(counter.get() + 1));
    // A comparator that edits the source makes the candidate obsolete.
    let mutated = Rc::new(Cell::new(false));
    let (flag, editor) = (mutated.clone(), source.clone());
    let editing =
        TreeSortPolicy::compared(TreeSortOrder::Ascending, move |left: &Row, right: &Row| {
            if !flag.replace(true) {
                editor.set(b, "b!").unwrap();
            }
            left.value.cmp(&right.value)
        });
    assert_eq!(
        sort.set_policy(editing),
        Err(TreeSortError::ObsoleteSnapshot)
    );
    assert!(matches!(
        sort.policy(),
        TreeSortPolicy::SourceOrder(TreeSortOrder::Ascending)
    ));
    assert_eq!(
        sort.snapshot().err(),
        Some(TreeSortError::Dirty),
        "the image is stale"
    );
    assert_eq!(
        sort.historical_snapshot()
            .rows()
            .iter()
            .map(|row| *row.source.value)
            .collect::<Vec<_>>(),
        ["b", "a", "c"],
        "the historical image is kept"
    );
    assert_eq!(commits.get(), 0);
    sort.refresh().unwrap();
    assert_eq!(sort_names(&sort), ["b!", "a", "c"]);
    assert_eq!(commits.get(), 1);
    // A comparator that refreshes the proxy is refused as busy, then the outer pass succeeds.
    let weak = sort.downgrade();
    let nested = Rc::new(RefCell::new(None));
    let seen = nested.clone();
    let recursive =
        TreeSortPolicy::compared(TreeSortOrder::Ascending, move |left: &Row, right: &Row| {
            if seen.borrow().is_none() {
                let sort = weak.upgrade().unwrap();
                let outcome = sort.refresh();
                *seen.borrow_mut() = Some(outcome);
            }
            left.value.cmp(&right.value)
        });
    sort.set_policy(recursive).unwrap();
    assert_eq!(*nested.borrow(), Some(Err(TreeSortError::Busy)));
    assert_eq!(sort_names(&sort), ["a", "b!", "c"]);
    assert_eq!(commits.get(), 2);
    assert!(sort.snapshot().is_ok());
    // A source mutation from a commit observer installs a newer image after delivery.
    let (editor, armed) = (source.clone(), Rc::new(Cell::new(true)));
    let arm = armed.clone();
    sort.connect_changed(move |_| {
        if arm.replace(false) {
            editor.append(None, "0").unwrap();
        }
    });
    sort.set_policy(TreeSortPolicy::compared(
        TreeSortOrder::Descending,
        |l: &Row, r: &Row| l.value.cmp(&r.value),
    ))
    .unwrap();
    assert_eq!(sort_names(&sort), ["c", "b!", "a", "0"]);
    assert_eq!(
        commits.get(),
        4,
        "policy commit plus the nested source commit"
    );
}

#[test]
fn tree_sort_proxies_release_their_source_observer_and_reject_removed_rows() {
    let source = TreeModel::new();
    let x = source.append(None, "x").unwrap();
    let x1 = source.append(Some(x), "x1").unwrap();
    let sort = TreeModelSort::new(source.clone()).unwrap();
    let proxy_x1 = sort.from_source_handle(x1).unwrap();
    assert_eq!(sort.path(proxy_x1).unwrap(), path(&[0, 0]));
    let signals = Log::default();
    let sink = signals.clone();
    sort.connect_row_signal(move |signal| {
        sink.push(format!("{signal:?}").split(' ').next().unwrap().to_owned())
    });
    let image = sort.historical_snapshot();
    source.remove(x).unwrap();
    assert_eq!(signals.take(), ["RowDeleted"]);
    assert_eq!(sort.get(proxy_x1).err(), Some(TreeSortError::StaleHandle));
    assert!(!sort.iter_is_valid(proxy_x1));
    assert_eq!(
        sort.from_source_handle(x1).err(),
        Some(TreeSortError::Source(TreeModelError::StaleHandle))
    );
    assert_eq!(
        image.get(proxy_x1).unwrap().source.value.to_string(),
        "x1",
        "an earlier image keeps the removed row"
    );
    let other = TreeModelSort::new(source.clone()).unwrap();
    let y = source.append(None, "y").unwrap();
    let foreign = other.from_source_handle(y).unwrap();
    assert_eq!(
        signals.take(),
        ["RowInserted"],
        "the built top level announces y"
    );
    assert_eq!(sort.get(foreign).err(), Some(TreeSortError::ForeignHandle));
    assert_eq!(
        sort.unref_node(sort.from_source_handle(y).unwrap()),
        Err(TreeSortError::NotReferenced)
    );
    let weak = sort.downgrade();
    drop(sort);
    assert!(
        weak.upgrade().is_none(),
        "the source does not own its proxy"
    );
    source.append(None, "z").unwrap();
    assert!(
        signals.names().is_empty(),
        "a dropped proxy translates nothing"
    );
    drop(other);
    let weak_source = source.downgrade();
    drop(source);
    assert!(weak_source.upgrade().is_none());
}

fn visible_names(filter: &TreeModelFilter<&'static str>) -> Vec<String> {
    filter
        .snapshot()
        .unwrap()
        .rows()
        .iter()
        .map(|row| {
            format!(
                "{}@{}",
                row.source.value,
                row.path.to_path_string().unwrap()
            )
        })
        .collect()
}

#[test]
fn tree_filters_hide_whole_subtrees_and_keep_identities_across_refilters() {
    let source = TreeModel::new();
    let a = source.append(None, "a").unwrap();
    let a1 = source.append(Some(a), "a1").unwrap();
    let b = source.append(None, "b").unwrap();
    let b1 = source.append(Some(b), "b1").unwrap();
    let hidden = Rc::new(RefCell::new(vec!["a"]));
    let rule = hidden.clone();
    let evaluated = Rc::new(RefCell::new(Vec::new()));
    let seen = evaluated.clone();
    let filter = TreeModelFilter::new(&source, None, move |row: &TreeRowSnapshot<&'static str>| {
        seen.borrow_mut().push(*row.value);
        !rule.borrow().contains(&*row.value)
    })
    .unwrap();
    assert_eq!(visible_names(&filter), ["b@0", "b1@0:0"], "a hides a1 too");
    let proxy_b1 = filter.source_to_handle(b1).unwrap().unwrap();
    assert_eq!(filter.source_to_handle(a1), Ok(None));
    assert_eq!(
        filter.source_path_to_path(&path(&[0, 0])),
        Ok(None),
        "hidden subtree"
    );
    assert_eq!(
        filter.source_path_to_path(&path(&[5])).err(),
        Some(TreeFilterError::Source(TreeModelError::IndexOutOfBounds))
    );
    assert_eq!(
        filter
            .path_to_source_path(&path(&[0, 0]))
            .unwrap()
            .as_deref(),
        Some(&path(&[1, 0]))
    );
    assert_eq!(filter.path_to_source_path(&path(&[3])), Ok(None));
    let before = filter.cached_snapshot();
    let changes = Rc::new(Cell::new(0));
    let changed = changes.clone();
    filter.connect_changed(move |_| changed.set(changed.get() + 1));
    *hidden.borrow_mut() = vec!["b1"];
    assert!(
        filter.is_current(),
        "a predicate change needs an explicit refilter"
    );
    filter.refilter().unwrap();
    assert_eq!(visible_names(&filter), ["a@0", "a1@0:0", "b@1"]);
    assert_eq!(changes.get(), 1);
    assert_eq!(
        filter.get(proxy_b1).err(),
        Some(TreeFilterError::NotVisible)
    );
    assert_eq!(
        before.path(proxy_b1).unwrap().indices(),
        [0, 0],
        "the earlier projection keeps its mapping"
    );
    *hidden.borrow_mut() = Vec::new();
    filter.refilter().unwrap();
    assert_eq!(
        filter.source_to_handle(b1).unwrap(),
        Some(proxy_b1),
        "a reshown row keeps its identity"
    );
    assert_eq!(filter.get(proxy_b1).unwrap().path.indices(), [1, 0]);
    evaluated.borrow_mut().clear();
    filter.refilter().unwrap();
    let mut seen = evaluated.take();
    seen.sort();
    seen.dedup();
    assert_eq!(
        seen,
        ["a", "a1", "b", "b1"],
        "refilter evaluates every source row"
    );
    source.remove(b).unwrap();
    assert_eq!(
        filter.get(proxy_b1).err(),
        Some(TreeFilterError::Source(TreeModelError::StaleHandle))
    );
    assert_eq!(visible_names(&filter), ["a@0", "a1@0:0"]);
    let weak = filter.downgrade();
    drop(filter);
    assert!(weak.upgrade().is_none());
    source.append(None, "c").unwrap();
    assert_eq!(
        source.len(),
        3,
        "the source keeps working without its proxy"
    );
}

#[test]
fn tree_filter_virtual_roots_expose_only_children_and_report_root_deletion() {
    let source = TreeModel::new();
    let top = source.append(None, "top").unwrap();
    let root = source.append(None, "root").unwrap();
    let r1 = source.append(Some(root), "r1").unwrap();
    source.append(Some(r1), "r1a").unwrap();
    let filter = TreeModelFilter::new(&source, Some(root), |_: &TreeRowSnapshot<&'static str>| {
        true
    })
    .unwrap();
    assert_eq!(filter.virtual_root(), Some(root));
    assert_eq!(visible_names(&filter), ["r1@0", "r1a@0:0"]);
    assert_eq!(
        filter.source_to_handle(root),
        Ok(None),
        "the root itself is hidden"
    );
    assert_eq!(
        filter.source_to_handle(top),
        Ok(None),
        "rows outside the root"
    );
    assert_eq!(
        filter
            .path_to_source_path(&path(&[0, 0]))
            .unwrap()
            .as_deref(),
        Some(&path(&[1, 0, 0]))
    );
    source.move_before(root, Some(top)).unwrap();
    assert_eq!(
        filter.path_to_source_path(&path(&[0])).unwrap().as_deref(),
        Some(&path(&[0, 0])),
        "the root moved but proxy paths stay"
    );
    let snapshot = filter.snapshot().unwrap();
    assert!(!snapshot.root_missing());
    source.remove(root).unwrap();
    let after = filter.cached_snapshot();
    assert!(after.root_missing(), "root deletion is reported");
    assert!(after.is_empty());
    assert_eq!(
        snapshot.len(),
        2,
        "the historical projection keeps its rows"
    );
    filter.refilter().unwrap();
    assert!(filter.snapshot().unwrap().is_empty());
    let dead = source.append(None, "x").unwrap();
    source.remove(dead).unwrap();
    assert_eq!(
        TreeModelFilter::new(&source, Some(dead), |_: &TreeRowSnapshot<&'static str>| {
            true
        })
        .err(),
        Some(TreeFilterError::Source(TreeModelError::StaleHandle)),
        "a removed virtual root is refused"
    );
}

#[test]
fn tree_paths_copy_independently_and_outlive_the_rows_they_name() {
    let model = ListModel::new();
    let row = model.append("v").unwrap();
    let mut owned = model.path(row).unwrap();
    let parsed = TreePath::from_string(&owned.to_path_string().unwrap()).unwrap();
    model.remove(row).unwrap();
    assert_eq!(parsed, owned, "paths are values independent of rows");
    owned.down();
    owned.next().unwrap();
    assert_eq!(owned.indices(), [0, 1]);
    assert!(parsed.is_ancestor(&owned) && owned.is_descendant(&parsed));
    assert_eq!(parsed.indices(), [0], "the parsed copy is untouched");
    let copy = owned.clone();
    drop(owned);
    assert_eq!(copy.to_path_string().as_deref(), Some("0:1"));
    assert_eq!(copy.depth(), 2);
    let mut empty = TreePath::new();
    assert!(!empty.up());
    empty.down();
    assert_eq!(
        empty.indices(),
        [0],
        "down on an empty path makes the first row"
    );
    assert_eq!(
        model.handle_for_path(&copy),
        Err(ListModelError::InvalidPath)
    );
}
