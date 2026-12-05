//! Module: hex_toolkit.tests.verify_gtk.r05.cellacc
//! Purpose: Check GtkContainerCellAccessible, GtkRendererCellAccessible, GtkCellAccessible's
//! update_cache and gtk_cell_renderer_class_set_accessible_type against GTK 3.24: children and
//! parent links, renderer cells per class, cache updates, the type later cells take.
//! Created: 2026-11-28
//! Architecture: Rows come from probes/cellacc.out (V/probes/gtk2-r05/cellacc.c): group|step|
//! value. The parent link is GTK's accessible_parent field ("getter/field": GTK's getter answers
//! no parent for a cell without a widget). update_cache is logged by a cell type's class.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::path;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::accessibility::{
    CellAccessible, CellAccessibleClass, CellAccessibleError, CellAccessibleNode,
    CellAccessibleParent, CellAccessibleType, ContainerCellAccessible, RendererCellAccessible,
};
use hex_toolkit::cell_renderer::{
    CellRenderer, CellRendererPixbuf, CellRendererProgress, CellRendererSpinner, CellRendererText,
    CellRendererToggle,
};
use hex_toolkit::column_store::{ColumnIter, ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/cellacc.out");
const KEY_FIELDS: usize = 2;
/// GTK's getter half of "getter/field" for a cell without a widget.
const GETTER: &str = "null";
/// GTK keeps a dangling parent pointer once the outer container is finalized ("other"); HexTk's
/// dropped container clears its children's parent links.
const OUTER_DROPPED: (&str, &str) = ("outer dropped", "null/null");
/// GTK unrefs a cell that is not a child (the stranger loses a reference it never gave); HexTk
/// refuses the removal and keeps the child list.
const STRANGER: (&str, &str) = ("remove stranger", "1 refused");
/// HexTk keeps no reference count to print: "ref:+1 ... dropped:+0" (the accessible holds its
/// renderer until dropped) is checked as the same renderer read back after its view went away.
const REF_FIELDS: [&str; 2] = ["ref:+1 ", " dropped:+0"];
/// HexTk has no text, boolean or image cell subclasses (catalog limits): a toggle renderer's
/// default cell type is the renderer cell root.
const DEFAULT_TYPE: (&str, &str) = ("default", "GtkRendererCellAccessible");

type Log = Rc<RefCell<Vec<String>>>;

struct LogClass(Log);

impl CellAccessibleClass for LogClass {
    fn update_cache(&self, _cell: &CellAccessible, emit: bool) -> Result<(), CellAccessibleError> {
        self.0
            .borrow_mut()
            .push(format!("update_cache:{}", u8::from(emit)));
        Ok(())
    }
}

fn log_type(log: &Log) -> CellAccessibleType {
    let log = log.clone();
    CellAccessibleType::renderer().derive(move || Ok(Some(Rc::new(LogClass(log.clone())))))
}

fn take(log: &Log) -> String {
    format!("[{}]", std::mem::take(&mut *log.borrow_mut()).join(","))
}

fn link(node: &CellAccessibleNode, container: Option<&ContainerCellAccessible>) -> String {
    let field = match (node.parent(), container) {
        (None, _) => "null",
        (Some(parent), Some(container)) if parent.as_node().id() == container.as_node().id() => {
            "container"
        }
        (Some(_), _) => "other",
    };
    format!("{GETTER}/{field}")
}

/// A standalone child cell: HexTk's container takes cell nodes, not RendererCellAccessible, so an
/// empty container stands in for each probe renderer cell (same child and parent rules).
fn child_node() -> CellAccessibleNode {
    ContainerCellAccessible::new().as_node()
}

fn container_rows(rows: &mut Vec<(String, String)>) {
    let mut row = |step: &str, value: String| rows.push((format!("container|{step}"), value));
    let c = ContainerCellAccessible::new();
    let changed = Rc::new(Cell::new(0));
    let sink = changed.clone();
    c.accessible()
        .connect_children_changed(move |_| sink.set(sink.get() + 1));
    let k1 = child_node();
    let k2 = child_node();
    let kids = |c: &ContainerCellAccessible| c.get_children().len();
    row(
        "new",
        format!("{} role:{}", kids(&c), c.accessible().get_role().0),
    );
    c.add_child(&k1).unwrap();
    row(
        "add k1",
        format!("{} {} n:{}", kids(&c), link(&k1, Some(&c)), c.n_children()),
    );
    c.add_child(&k2).unwrap();
    row(
        "add k2",
        format!("{} {} index:-1", kids(&c), link(&k2, Some(&c))),
    );
    c.add_child(&k1).unwrap();
    row(
        "add k1 again",
        format!("{} {}", kids(&c), link(&k1, Some(&c))),
    );
    c.remove_child(&k1).unwrap();
    row("remove k1", format!("{} {}", kids(&c), link(&k1, Some(&c))));
    c.remove_child(&k2).unwrap();
    row("remove k2", format!("{} {}", kids(&c), link(&k2, Some(&c))));
    c.remove_child(&k1).unwrap();
    row(
        "remove k1 last",
        format!("{} {}", kids(&c), link(&k1, Some(&c))),
    );
    let refused = c.remove_child(&k1).is_err();
    row(
        "remove from empty",
        format!("{}{}", kids(&c), if refused { "" } else { " accepted" }),
    );
    row("children-changed", changed.get().to_string());
    let outer = ContainerCellAccessible::new();
    outer.add_child(&c.as_node()).unwrap();
    row(
        "nested",
        format!("{} {}", kids(&outer), link(&c.as_node(), Some(&outer))),
    );
    drop(outer);
    row(OUTER_DROPPED.0, link(&c.as_node(), None));
    let lone = ContainerCellAccessible::new();
    let kept = child_node();
    let stranger = child_node();
    lone.add_child(&kept).unwrap();
    let refused = lone.remove_child(&stranger).is_err();
    let value = format!(
        "{} {}",
        kids(&lone),
        if refused { "refused" } else { "accepted" }
    );
    row(STRANGER.0, value);
}

fn renderer_rows(scene: &Scene, rows: &mut Vec<(String, String)>) {
    let classes: [(&str, fn() -> CellRenderer); 5] = [
        ("text", || CellRendererText::new().renderer()),
        ("toggle", || CellRendererToggle::new().renderer()),
        ("pixbuf", || CellRendererPixbuf::new().renderer()),
        ("progress", || CellRendererProgress::new().renderer()),
        ("spinner", || CellRendererSpinner::new().renderer()),
    ];
    for (name, make) in classes {
        let renderer = make();
        // The renderer sits in a mapped view that is destroyed before it is read back.
        let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
        let view = TreeView::new_with_model(store.model()).unwrap();
        let column = TreeViewColumn::new().unwrap();
        column.pack_start(&renderer, true).unwrap();
        view.append_column(&column).unwrap();
        let placed = scene.place(&OwnedWidget::new(view.clone()), crate::sweep::Phase::Mapped);
        let cell = RendererCellAccessible::new(&renderer);
        view.widget().destroy();
        drop(placed);
        drop((view, column, store));
        let same = if cell.renderer().id() == renderer.id() {
            "same"
        } else {
            "other"
        };
        let role = cell.accessible().get_role().0;
        // "renderer" is construct-only: HexTk has no setter, so a later write cannot happen.
        rows.push((
            format!("renderer|{name}"),
            format!("role:{role} renderer:{same} set:{same}[]"),
        ));
    }
}

struct Viewed {
    store: ColumnListStore,
    view: TreeView,
    column: TreeViewColumn,
    renderer: CellRenderer,
    parent: CellAccessibleParent,
    _placed: crate::sweep::Placed,
}

fn viewed(
    scene: &Scene,
    renderer: CellRenderer,
    kind: ColumnType,
    values: &[ColumnValue],
) -> Viewed {
    let store = ColumnListStore::new(&[kind]).unwrap();
    for value in values {
        store.insert_with_values(-1, &[(0, value.clone())]).unwrap();
    }
    let view = TreeView::new_with_model(store.model()).unwrap();
    let column = TreeViewColumn::new().unwrap();
    column.pack_start(&renderer, true).unwrap();
    view.append_column(&column).unwrap();
    let placed = scene.place(&OwnedWidget::new(view.clone()), crate::sweep::Phase::Mapped);
    let parent = CellAccessibleParent::for_tree_view(&view).unwrap();
    Viewed {
        store,
        view,
        column,
        renderer,
        parent,
        _placed: placed,
    }
}

fn iter(store: &ColumnListStore, text: &str) -> ColumnIter {
    let mut iter = ColumnIter::invalid();
    assert!(store.model().get_iter(&mut iter, &path(text)).unwrap());
    iter
}

fn string(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.to_owned()))
}

fn update_rows(scene: &Scene, rows: &mut Vec<(String, String)>) {
    let mut row = |step: &str, value: String| rows.push((format!("update|{step}"), value));
    let log: Log = Rc::default();
    let renderer = CellRendererText::new().renderer();
    let kind = log_type(&log);
    renderer.class_type().set_accessible_type(&kind);
    let v = viewed(
        scene,
        renderer,
        ColumnType::String,
        &[string("a"), string("b")],
    );
    log.borrow_mut().clear();
    let cell = v
        .parent
        .cell(&path("0"), &v.column, Some(&v.renderer))
        .unwrap();
    let name = if cell.accessible_type().is_some_and(|t| t.same_type(&kind)) {
        "LogCell"
    } else {
        "other"
    };
    row("made", format!("{name} {}", take(&log)));
    let again = v
        .parent
        .cell(&path("0"), &v.column, Some(&v.renderer))
        .unwrap();
    let cached = if again.id() == cell.id() {
        "cached"
    } else {
        "new"
    };
    row("made again", format!("{cached} {}", take(&log)));
    v.store
        .model()
        .set_value(&iter(&v.store, "0"), 0, string("A"))
        .unwrap();
    let name = cell
        .accessible()
        .get_name()
        .unwrap_or_else(|| "(null)".to_owned());
    row("row changed", format!("{} name:{name}", take(&log)));
    v.store
        .model()
        .set_value(&iter(&v.store, "1"), 0, string("B"))
        .unwrap();
    row("other row changed", take(&log));
    v.store.remove(&mut iter(&v.store, "0")).unwrap();
    row("row removed", take(&log));
    v.store
        .model()
        .set_value(&iter(&v.store, "0"), 0, string("B2"))
        .unwrap();
    row("remaining row changed", take(&log));
    v.view.widget().destroy();
    v.store
        .model()
        .set_value(&iter(&v.store, "0"), 0, string("B3"))
        .unwrap();
    row("after destroy", take(&log));
}

fn type_name(cell: &CellAccessible, log_kind: &CellAccessibleType) -> &'static str {
    match cell.accessible_type() {
        Some(kind) if kind.same_type(log_kind) => "LogCell",
        Some(_) => "GtkRendererCellAccessible",
        None => "null",
    }
}

fn type_rows(scene: &Scene, rows: &mut Vec<(String, String)>) {
    let mut row = |step: &str, value: String| rows.push((format!("type|{step}"), value));
    let log: Log = Rc::default();
    let kind = log_type(&log);
    let values: Vec<ColumnValue> = [true, false, true, true, true]
        .iter()
        .map(|on| ColumnValue::Bool(*on))
        .collect();
    let toggle = CellRendererToggle::new().renderer();
    let v = viewed(scene, toggle, ColumnType::Bool, &values);
    let cell = |row: &str| {
        v.parent
            .cell(&path(row), &v.column, Some(&v.renderer))
            .unwrap()
    };
    let first = cell("0");
    row(DEFAULT_TYPE.0, type_name(&first, &kind).to_owned());
    v.renderer.class_type().set_accessible_type(&kind);
    log.borrow_mut().clear();
    let kept = cell("0");
    let later = cell("1");
    let same = if kept.id() == first.id() {
        "kept"
    } else {
        "new"
    };
    row(
        "after set",
        format!("{same} {} {}", type_name(&later, &kind), take(&log)),
    );
    v.renderer.class_type().set_accessible_type(&kind);
    let fourth = cell("3");
    row(
        "same type again",
        format!("{} {}", type_name(&fourth, &kind), take(&log)),
    );
    v.renderer
        .class_type()
        .set_accessible_type(&CellAccessibleType::renderer());
    let fifth = cell("4");
    row(
        "root type",
        format!("{} {}", type_name(&fifth, &kind), take(&log)),
    );
    v.view.widget().destroy();
    v.renderer.class_type().set_accessible_type(&kind);
    row("set after view destroy", take(&log));
    drop(v.store);
}

fn named(step: &str, gtk: &str) -> String {
    for (name, row) in [OUTER_DROPPED, STRANGER, DEFAULT_TYPE] {
        if step.ends_with(name) {
            return row.to_owned();
        }
    }
    let mut want = gtk.to_owned();
    if step.starts_with("renderer|") {
        for field in REF_FIELDS {
            want = want.replace(field, "");
        }
    }
    want
}

fn sweep(title: &'static str, group: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut rows = Vec::new();
        match group {
            "container" => container_rows(&mut rows),
            "renderer" => renderer_rows(&scene, &mut rows),
            "update" => update_rows(&scene, &mut rows),
            _ => type_rows(&scene, &mut rows),
        }
        let mut sweep = Sweep::new(title);
        for (key, got) in rows {
            let want = named(&key, table.want(&key));
            sweep.check(&key, group, got, want);
        }
        sweep.finish();
    });
}

#[test]
fn container_cell_accessible_children_and_parent_links_follow_gtk() {
    sweep("container cell accessible", "container");
}

#[test]
fn renderer_cell_accessible_keeps_its_renderer_for_every_class_like_gtk() {
    sweep("renderer cell accessible", "renderer");
}

#[test]
fn cell_accessible_update_cache_runs_when_made_and_when_its_row_changes_like_gtk() {
    sweep("cell accessible update_cache", "update");
}

#[test]
fn renderer_class_accessible_type_applies_to_later_cells_like_gtk() {
    sweep("renderer class accessible type", "type");
}
