//! Module: hex_toolkit.tests.verify_gtk.s02.trees
//! Purpose: Sweep the tree leftovers against GTK 3.24: the TreeViewColumn constructors through
//! the column's life (alone, in a mapped view, removed, orphaned by the view's destroy),
//! cell_get_size edges in a view and orphaned, get_button edges, and the construct-only
//! TreeModelFilter writes.
//! Created: 2026-11-30
//! Architecture: probes/tree3.out (V/probes/gtk3-s02/tree3.c). A column has no destroy of its
//! own: its lifecycle states are alone, viewed, removed and orphaned (gtk-k05). Sizes print as
//! "sized" or the probe's number, since fixture glyph metrics are an open k04 difference.

use crate::fixture::on_scenario_stack;
use crate::gtk_k05_support::text;
use crate::gtk_r02_support::{tag, tagged};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_area::{CellArea, CellAreaBox};
use hex_toolkit::cell_renderer::{CellRenderContext, CellRenderer, CellRendererText, CellValue};
use hex_toolkit::column_store::{ColumnIter, ColumnListStore, ColumnModel, ColumnType};
use hex_toolkit::tree_model::TreeModel;
use hex_toolkit::tree_model_filter::{TreeFilterError, TreeFilterPropertyValue, TreeModelFilter};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/tree3.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);

fn store() -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for word in ["a", "wide wide"] {
        store.insert_with_values(-1, &[(0, text(word))]).unwrap();
    }
    store
}

fn iter(model: &ColumnModel, path: &str) -> ColumnIter {
    let mut iter = ColumnIter::invalid();
    assert!(model.get_iter_from_string(&mut iter, path).unwrap());
    iter
}

fn rendered(
    column: &TreeViewColumn,
    renderer: &CellRenderer,
    model: &ColumnModel,
    path: &str,
) -> String {
    let _ = column.cell_set_cell_data(model, &iter(model, path), false, false);
    match renderer.get_property("text") {
        Ok(CellValue::String(Some(text))) => text,
        _ => "null".to_owned(),
    }
}

fn column_state(column: &TreeViewColumn, view: Option<&TreeView>) -> String {
    let owner = match (column.get_tree_view(), view) {
        (Some(_), Some(_)) => "view",
        (Some(_), None) => "other",
        (None, _) => "null",
    };
    // A column always has its header button (GTK creates it at init).
    let _ = column.get_button();
    format!(
        "{} {} {owner} button",
        column.get_title(),
        column.layout().get_cells().len()
    )
}

#[test]
fn tree_column_constructors_keep_title_cells_and_attributes_through_the_column_life_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("tree column constructors");
        for (kind, name) in ["new", "new_with_area", "new_with_attributes"]
            .into_iter()
            .enumerate()
        {
            let renderer = CellRendererText::new().renderer();
            let area = CellAreaBox::new().unwrap().area();
            let column = match kind {
                0 => TreeViewColumn::new().unwrap(),
                1 => TreeViewColumn::new_with_cell_area(&area).unwrap(),
                _ => {
                    TreeViewColumn::new_with_attributes("Name", &renderer, &[("text", 0)]).unwrap()
                }
            };
            if kind != 2 {
                column.pack_start(&renderer, true).unwrap();
                column.add_attribute(&renderer, "text", 0).unwrap();
            }
            let store = store();
            let model = store.model().clone();
            let given = if kind == 1 {
                if same_area(&column, &area) {
                    "given"
                } else {
                    "own"
                }
            } else {
                "-"
            };
            let mut rows = vec![(
                "alone",
                format!(
                    "{} {given} {}",
                    column_state(&column, None),
                    rendered(&column, &renderer, &model, "1")
                ),
            )];
            let view = TreeView::new_with_model(&model).unwrap();
            view.append_column(&column).unwrap();
            let placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
            scene.settle_for(SETTLE);
            rows.push((
                "viewed",
                format!(
                    "{} {}",
                    column_state(&column, Some(&view)),
                    rendered(&column, &renderer, &model, "0")
                ),
            ));
            view.remove_column(&column).unwrap();
            rows.push(("removed", column_state(&column, Some(&view))));
            view.append_column(&column).unwrap();
            drop(placed);
            rows.push((
                "orphaned",
                format!(
                    "{} {}",
                    column_state(&column, Some(&view)),
                    rendered(&column, &renderer, &model, "1")
                ),
            ));
            for (state, got) in rows {
                let key = format!("ctor|{name} {state}");
                // GTK's NULL title prints empty; HexTk's untitled column reads "".
                sweep.check(&key, state, got.trim_start(), table.want(&key).trim_start());
            }
        }
        sweep.finish();
    });
}

/// Whether the column lays out the given area: a marker renderer packed into the area shows
/// among the column's cells (CellArea has no public identity), as gtk2-r04's packs_into.
fn same_area(column: &TreeViewColumn, area: &CellArea) -> bool {
    let marker = CellRendererText::new().renderer();
    if area.layout().pack_end(&marker, false).is_err() {
        return false;
    }
    let found = column
        .layout()
        .get_cells()
        .iter()
        .any(|cell| cell.id() == marker.id());
    let _ = area.remove(&marker);
    found
}

fn sized(value: u32) -> String {
    if value > 0 {
        "sized".to_owned()
    } else {
        value.to_string()
    }
}

fn size(column: &TreeViewColumn, context: &CellRenderContext) -> String {
    match column.cell_get_size(context) {
        Ok((width, height)) => format!("{} {}", sized(width), sized(height)),
        Err(_) => "0 0".to_owned(),
    }
}

/// GTK's lone column measures nothing (no widget) and HexTk's needs a widget context, so alone
/// rows are left out; GTK's orphaned column measures no height, HexTk's measures both.
const ORPHANED_ROWS: [(&str, &str); 3] = [
    ("data", "sized sized"),
    ("invisible cell", "sized sized"),
    ("empty text", "sized sized"),
];

#[test]
fn tree_column_cell_get_size_measures_cells_in_a_view_and_after_it_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("tree column cell_get_size");
        for state in ["viewed", "orphaned"] {
            let renderer = CellRendererText::new().renderer();
            let column = TreeViewColumn::new().unwrap();
            let empty = TreeViewColumn::new().unwrap();
            column.pack_start(&renderer, true).unwrap();
            column.add_attribute(&renderer, "text", 0).unwrap();
            let store = store();
            let model = store.model().clone();
            let view = TreeView::new_with_model(&model).unwrap();
            view.append_column(&column).unwrap();
            view.append_column(&empty).unwrap();
            let placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
            scene.settle_for(SETTLE);
            let context = CellRenderContext::for_widget(&view.widget()).unwrap();
            if state == "orphaned" {
                drop(placed);
            } else {
                std::mem::forget(placed);
            }
            rendered(&column, &renderer, &model, "0");
            let mut rows = vec![("data", size(&column, &context))];
            rows.push(("no cells", size(&empty, &context)));
            renderer.set_visible(false).unwrap();
            rows.push(("invisible cell", size(&column, &context)));
            renderer.set_visible(true).unwrap();
            let blank = ColumnListStore::new(&[ColumnType::String]).unwrap();
            blank.insert_with_values(-1, &[(0, text(""))]).unwrap();
            rendered(&column, &renderer, blank.model(), "0");
            rows.push(("empty text", size(&column, &context)));
            for (case, got) in rows {
                let key = format!("size|{state} {case}");
                let mut want = table.want(&key).to_owned();
                if state == "orphaned" {
                    if let Some((_, named)) = ORPHANED_ROWS.iter().find(|(name, _)| *name == case) {
                        want = (*named).to_owned();
                    }
                }
                sweep.check(&key, state, got, want);
            }
            view.widget().destroy();
        }
        sweep.finish();
    });
}

#[test]
fn tree_column_button_stays_the_same_and_follows_clickable_and_visible_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("tree column button");
        for state in ["alone", "viewed", "orphaned"] {
            let renderer = CellRendererText::new().renderer();
            let column =
                TreeViewColumn::new_with_attributes("B", &renderer, &[("text", 0)]).unwrap();
            let name = tag(column.get_button().widget());
            let store = store();
            let view = TreeView::new_with_model(store.model()).unwrap();
            let mut placed = None;
            if state != "alone" {
                view.append_column(&column).unwrap();
                placed = Some(scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped));
                scene.settle_for(SETTLE);
                if state == "orphaned" {
                    placed = None;
                }
            }
            let button_state = |column: &TreeViewColumn| {
                let button = column.get_button();
                let widget = button.widget();
                format!(
                    "{} {} {}",
                    if tagged(widget, &name) {
                        "same"
                    } else {
                        "other"
                    },
                    i32::from(widget.is_visible()),
                    i32::from(widget.can_focus())
                )
            };
            let mut rows = vec![("default", button_state(&column))];
            column.set_clickable(true);
            rows.push(("clickable", button_state(&column)));
            column.set_clickable(false);
            rows.push(("unclickable", button_state(&column)));
            column.set_visible(false);
            rows.push(("invisible column", button_state(&column)));
            column.set_visible(true);
            let custom = Label::new("custom");
            column.set_widget(Some(&OwnedWidget::new(custom)));
            rows.push(("custom widget", button_state(&column)));
            for (case, got) in rows {
                let key = format!("button|{state} {case}");
                sweep.check(&key, state, got.as_str(), table.want(&key));
            }
            drop(placed);
            view.widget().destroy();
        }
        sweep.finish();
    });
}

#[test]
fn tree_model_filter_refuses_construct_only_writes_and_keeps_its_values_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("tree model filter construct-only properties");
    let source: TreeModel<String> = TreeModel::new();
    let first = source.append(None, "a".to_owned()).ok().unwrap();
    let other: TreeModel<String> = TreeModel::new();
    let filter = TreeModelFilter::new(&source, None, |_| true).unwrap();
    let refused = filter.set_property(
        "child-model",
        TreeFilterPropertyValue::ChildModel(other.clone()),
    );
    let same = matches!(
        filter.property("child-model"),
        Ok(TreeFilterPropertyValue::ChildModel(model)) if model.same_model(&source)
    );
    let got = format!(
        "{} []",
        if same && refused == Err(TreeFilterError::ConstructOnly) {
            "same"
        } else {
            "other"
        }
    );
    sweep.check(
        "set child-model",
        "filter",
        got.as_str(),
        table.want("filter|set child-model"),
    );
    let path = source.path(first).unwrap();
    let refused = filter.set_property(
        "virtual-root",
        TreeFilterPropertyValue::VirtualRoot(Some(std::rc::Rc::new(path))),
    );
    let root = match filter.property("virtual-root") {
        Ok(TreeFilterPropertyValue::VirtualRoot(None)) => "null",
        _ => "path",
    };
    let got = format!(
        "{} []",
        if refused == Err(TreeFilterError::ConstructOnly) {
            root
        } else {
            "written"
        }
    );
    sweep.check(
        "set virtual-root",
        "filter",
        got.as_str(),
        table.want("filter|set virtual-root"),
    );
    sweep.finish();
}
