//! Module: hex_toolkit.tests.verify_gtk.k05.paths_refs
//! Purpose: Check GtkTreePath value operations, GtkTreeRowReference tracking (ordinary and
//! proxy references) and the GtkTreeDragSource/GtkTreeDragDest row drag helpers of the list and
//! tree stores against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Rows come from probes/paths_refs.out (V/probes/gtk-k05/paths_refs.c). Paths
//! print as strings ("null" for none, "root" for depth 0). Row references run on HexTk's typed
//! TreeModel holding the probes' tree names; drag helpers on the column stores.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::{contents, list_store, path, show_path, tree_store};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::column_store::{
    ColumnModel, TREE_MODEL_ROW_TARGET, TreeDragSelectionData, tree_get_row_drag_data,
    tree_set_row_drag_data,
};
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::tree_model::{TreeModel, TreeRowReference, TreeRowReferenceProxy};
use hex_toolkit::tree_path::TreePath;
use std::cmp::Ordering;

const TABLE: &str = include_str!("probes/paths_refs.out");
const STRINGS: [&str; 13] = [
    "1:2",
    "",
    "-1",
    "a",
    "0:",
    " 1",
    "+2",
    "1 ",
    "1::2",
    ":1",
    "4294967296",
    "2147483648",
    "0:-0",
];
const COMPARED: [(&str, &str); 5] = [
    ("1:2", "1:3"),
    ("1", "1:0"),
    ("1:0", "1"),
    ("2", "2"),
    ("3", "2:9"),
];

fn shown(path: &TreePath) -> String {
    if path.depth() == 0 {
        "root".to_owned()
    } else {
        show_path(Some(path))
    }
}

fn order(value: Result<Ordering, impl std::fmt::Debug>) -> i32 {
    match value {
        Ok(Ordering::Less) => -1,
        Ok(Ordering::Greater) => 1,
        _ => 0,
    }
}

fn path_rows() -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |key: &str, value: String| rows.push((format!("path|{key}"), value));
    let empty = TreePath::new();
    row("new", format!("{} {}", shown(&empty), empty.depth()));
    row("new_first", shown(&TreePath::new_first()));
    let indices = TreePath::new_from_indices(&[1, 2, -1]).map_or("null".to_owned(), |p| shown(&p));
    row("new_from_indices", indices);
    let vector = TreePath::new_from_indicesv(&[3, 4, 5]).map_or("null".to_owned(), |p| shown(&p));
    row("new_from_indicesv", vector);
    for (index, text) in STRINGS.iter().enumerate() {
        let parsed = TreePath::from_string(text).map_or("null".to_owned(), |p| shown(&p));
        row(&format!("from_string {index}"), parsed);
    }
    let mut appended = path("1:2");
    let _ = appended.append_index(5);
    let _ = appended.append_index(-3);
    row(
        "append_index",
        format!("{} {}", shown(&appended), appended.depth()),
    );
    let mut prepended = path("1");
    prepended.prepend_index(7);
    row("prepend_index", shown(&prepended));
    let mut next = path("1:2");
    let _ = next.next();
    row("next", shown(&next));
    let mut next_empty = TreePath::new();
    let _ = next_empty.next();
    row("next empty", shown(&next_empty));
    let mut first = path("1:0");
    let moved = first.prev();
    row(
        "prev first",
        format!("{} {}", u8::from(moved), shown(&first)),
    );
    let mut previous = path("1:2");
    let moved = previous.prev();
    row("prev", format!("{} {}", u8::from(moved), shown(&previous)));
    for (key, text) in [("up", "1:2"), ("up top", "0")] {
        let mut up = path(text);
        let moved = up.up();
        row(key, format!("{} {}", u8::from(moved), shown(&up)));
    }
    let mut up_empty = TreePath::new();
    let moved = up_empty.up();
    row(
        "up empty",
        format!("{} {}", u8::from(moved), shown(&up_empty)),
    );
    let mut down = path("1:2");
    down.down();
    row("down", shown(&down));
    for (a, b) in COMPARED {
        let (left, right) = (path(a), path(b));
        let value = format!(
            "{} {} {}",
            order(left.compare(&right)),
            u8::from(left.is_ancestor(&right)),
            u8::from(left.is_descendant(&right))
        );
        row(&format!("compare {a} {b}"), value);
    }
    let one = path("1");
    let value = format!(
        "{} {} {}",
        order(empty.compare(&one)),
        u8::from(empty.is_ancestor(&one)),
        u8::from(one.is_descendant(&empty))
    );
    row("compare empty", value);
    let deep = path("4:0:2");
    let ix = deep.indices();
    row(
        "indices",
        format!(
            "{} {} {} {} {}",
            deep.depth(),
            ix.len(),
            ix[0],
            ix[1],
            ix[2]
        ),
    );
    let copy = deep.clone();
    row(
        "copy",
        format!("{} {}", shown(&copy), order(deep.compare(&copy))),
    );
    let none = if empty.indices().is_empty() {
        "null"
    } else {
        "array"
    };
    row("indices empty", none.to_owned());
    rows
}

#[test]
fn tree_paths_construct_parse_walk_and_compare_like_gtk() {
    let table = ProbeTable::parse(TABLE, 2);
    let mut sweep = Sweep::new("tree paths");
    for (key, got) in path_rows() {
        let member = key.trim_start_matches("path|");
        sweep.check(member, "path", got.as_str(), table.want(&key));
    }
    sweep.finish();
}

/// The probes' tree as a typed model: "a" (children "a0", "a1" with "a1x") then "b".
fn typed_tree() -> TreeModel<&'static str> {
    let model = TreeModel::new();
    let a = model.append(None, "a").ok().unwrap();
    model.append(Some(a), "a0").ok().unwrap();
    let a1 = model.append(Some(a), "a1").ok().unwrap();
    model.append(Some(a1), "a1x").ok().unwrap();
    model.append(None, "b").ok().unwrap();
    model
}

fn reference(reference: Option<&TreeRowReference<&'static str>>) -> String {
    match reference {
        None => "none".to_owned(),
        Some(reference) => reference.path().map_or("invalid".to_owned(), |p| shown(&p)),
    }
}

fn handle(model: &TreeModel<&'static str>, text: &str) -> hex_toolkit::tree_model::TreeRowHandle {
    model.resolve_path(&path(text)).unwrap()
}

#[test]
fn tree_row_references_follow_insertions_reorders_and_removals_like_gtk() {
    let table = ProbeTable::parse(TABLE, 2);
    let mut sweep = Sweep::new("row references");
    let mut check = |key: &str, got: String| sweep.check(key, "ref", got.as_str(), table.want(key));
    let model = typed_tree();
    let r = TreeRowReference::new(&model, &path("0:1:0")).unwrap();
    check("ref|new", reference(Some(&r)));
    model.prepend(None, "new").ok().unwrap();
    check("ref|root prepend", reference(Some(&r)));
    model
        .prepend(Some(handle(&model, "1:1")), "new")
        .ok()
        .unwrap();
    check("ref|sibling level prepend", reference(Some(&r)));
    let _ = model.reorder(Some(handle(&model, "1")), &[1, 0]);
    check("ref|parent reorder", reference(Some(&r)));
    let copy = r.copy();
    check("ref|copy", reference(copy.as_ref()));
    let _ = model.remove(handle(&model, "1:0"));
    check(
        "ref|ancestor removed",
        format!("{} {}", reference(Some(&r)), reference(copy.as_ref())),
    );
    let same = if r.model().same_model(&model) {
        "same"
    } else {
        "other"
    };
    check("ref|model", same.to_owned());
    let invalid = TreeRowReference::new(&model, &path("9")).ok();
    check("ref|new invalid", reference(invalid.as_ref()));
    let list: TreeModel<&'static str> = TreeModel::new();
    for name in ["a", "b", "c"] {
        list.append(None, name).ok().unwrap();
    }
    let lr = TreeRowReference::new(&list, &path("1")).unwrap();
    let _ = list.reorder(None, &[2, 0, 1]);
    check("ref|list reorder", reference(Some(&lr)));
    let _ = list.remove(handle(&list, "0"));
    check("ref|list earlier removed", reference(Some(&lr)));
    let _ = list.remove(handle(&list, "1"));
    check("ref|list row removed", reference(Some(&lr)));
    sweep.finish();
}

#[test]
fn tree_row_reference_proxies_move_only_on_their_notifications_like_gtk() {
    let table = ProbeTable::parse(TABLE, 2);
    let mut sweep = Sweep::new("proxy row references");
    let mut check =
        |key: &str, got: String| sweep.check(key, "proxy", got.as_str(), table.want(key));
    let proxy = TreeRowReferenceProxy::new();
    let model = typed_tree();
    let r = TreeRowReference::new_proxy(&proxy, &model, &path("0:1")).unwrap();
    check("proxy|new", reference(Some(&r)));
    let _ = TreeRowReference::<&'static str>::inserted(&proxy, &path("0:0"));
    check("proxy|inserted before", reference(Some(&r)));
    let _ = TreeRowReference::<&'static str>::inserted(&proxy, &path("0:5"));
    check("proxy|inserted after", reference(Some(&r)));
    let _ = TreeRowReference::<&'static str>::reordered(&proxy, &path("0"), &[1, 0]);
    check("proxy|reordered", reference(Some(&r)));
    let _ = TreeRowReference::<&'static str>::deleted(&proxy, &path("0:0"));
    check("proxy|deleted before", reference(Some(&r)));
    let _ = TreeRowReference::<&'static str>::deleted(&proxy, &path("0:0"));
    check("proxy|deleted self", reference(Some(&r)));
    let real = model.prepend(None, "real").ok().unwrap();
    let r2 = TreeRowReference::new_proxy(&proxy, &model, &path("0")).unwrap();
    let _ = model.remove(real);
    check("proxy|model change ignored", reference(Some(&r2)));
    sweep.finish();
}

fn selection(target: &str) -> TreeDragSelectionData {
    TreeDragSelectionData::new(SelectionTarget::new(target).unwrap())
}

fn drag_rows(kind: &str, fresh: fn() -> ColumnModel) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |member: &str, value: String| rows.push((format!("drag|{kind}|{member}"), value));
    let model = fresh();
    let source = path(if kind == "tree" { "0:1" } else { "1" });
    let mut data = selection(TREE_MODEL_ROW_TARGET);
    let mut text = selection("text/plain");
    let set = tree_set_row_drag_data(&mut data, &model, &source).unwrap_or(false);
    let set_text = tree_set_row_drag_data(&mut text, &model, &source).unwrap_or(false);
    row(
        "set_row_drag_data",
        format!("{} {}", u8::from(set), u8::from(set_text)),
    );
    let got = match tree_get_row_drag_data(&data) {
        Ok(Some((owner, p))) => {
            let same = if owner.same_model(&model) {
                "same"
            } else {
                "other"
            };
            format!("1 {same} {}", shown(&p))
        }
        _ => "0 other null".to_owned(),
    };
    row("get_row_drag_data", got);
    let text_row = match tree_get_row_drag_data(&text) {
        Ok(Some((_, p))) => format!("1 {}", shown(&p)),
        _ => "0 null".to_owned(),
    };
    row("get_row_drag_data text", text_row);
    let draggable = |p: &TreePath| u8::from(model.row_draggable(p).unwrap_or(false));
    row(
        "row_draggable",
        format!("{} {}", draggable(&source), draggable(&path("9"))),
    );
    let mut fetched = selection(TREE_MODEL_ROW_TARGET);
    let ok = model.drag_data_get(&source, &mut fetched).unwrap_or(false);
    let fetched_path = tree_get_row_drag_data(&fetched)
        .ok()
        .flatten()
        .map_or("null".to_owned(), |(_, p)| shown(&p));
    row("drag_data_get", format!("{} {fetched_path}", u8::from(ok)));
    for dest in ["0", "3", "9", "0:0", "0:1:0", "1:0"] {
        let possible = model.row_drop_possible(&path(dest), &data).unwrap_or(false);
        row(
            &format!("row_drop_possible {dest}"),
            u8::from(possible).to_string(),
        );
    }
    let received = model.drag_data_received(&path("0"), &data).unwrap_or(false);
    row(
        "drag_data_received 0",
        format!("{} {}", u8::from(received), contents(&model)),
    );
    let other = fresh();
    let dest = path(if kind == "tree" { "1:0" } else { "3" });
    let received = other.drag_data_received(&dest, &data).unwrap_or(false);
    row(
        "drag_data_received other",
        format!("{} {}", u8::from(received), contents(&other)),
    );
    let third = fresh();
    let deleted = third.drag_data_delete(&source).unwrap_or(false);
    let far = third.drag_data_delete(&path("9")).unwrap_or(false);
    row(
        "drag_data_delete",
        format!(
            "{} {} {}",
            u8::from(deleted),
            u8::from(far),
            contents(&third)
        ),
    );
    rows
}

fn sweep_drags(kind: &'static str, fresh: fn() -> ColumnModel) {
    on_scenario_stack(move || {
        let drags = crate::gtk_k04_support::section(TABLE, "drag");
        let table = ProbeTable::parse(&drags, 3);
        let mut sweep = Sweep::new("row drags");
        for (key, got) in drag_rows(kind, fresh) {
            let member = key.rsplit('|').next().unwrap_or_default().to_owned();
            sweep.check(&member, kind, got.as_str(), table.want(&key));
        }
        sweep.finish();
    });
}

#[test]
fn list_store_row_drags_act_like_gtk() {
    sweep_drags("list", || list_store(3).model().clone());
}

#[test]
fn tree_store_row_drags_act_like_gtk() {
    sweep_drags("tree", || tree_store().model().clone());
}
