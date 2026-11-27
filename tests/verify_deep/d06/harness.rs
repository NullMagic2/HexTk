//! Module: hex_toolkit.tests.verify_deep.d06.harness
//! Purpose: Share stores, row signal recorders and the Xvfb tree scene of the d06 trees batch.
//! Created: 2026-11-17
//! Architecture: Small column stores (names, numbers, flags) feed models, proxies and views;
//! recorders push "kind:path" names into one fixture NameLog so scenarios assert whole
//! emission orders. A TreeScene wraps the d01 Scene (gtk_init on Xvfb, XTEST input) around a
//! TreeView and turns row and header positions into toplevel points for real clicks.

use crate::deep_d01_harness::{PRIMARY_BUTTON, Scene, xdotool};
use crate::fixture::NameLog;
use hex_toolkit::cell_renderer::{CellRenderer, CellRendererText};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnSignalKind, ColumnTreeStore, ColumnType,
    ColumnValue,
};
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

pub const NAME_COLUMN: usize = 0;
pub const NUMBER_COLUMN: usize = 1;
pub const FLAG_COLUMN: usize = 2;
/// Fruit rows with their numbers; odd numbers carry the flag.
pub const FRUITS: [(&str, i32); 5] = [
    ("cherry", 3),
    ("apple", 1),
    ("elderberry", 5),
    ("banana", 2),
    ("date", 4),
];
/// Halves an extent to find a center.
const CENTER_DIVISOR: i32 = 2;
/// Lets the X server deliver queued input before a scenario checks for its absence.
pub const INPUT_SETTLE: Duration = Duration::from_millis(150);

pub fn schema() -> Vec<ColumnType> {
    vec![ColumnType::String, ColumnType::I32, ColumnType::Bool]
}

pub fn text(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.to_owned()))
}

pub fn path(text: &str) -> TreePath {
    TreePath::from_string(text).unwrap()
}

pub fn path_text(path: &TreePath) -> String {
    path.to_path_string().unwrap_or_default()
}

/// The fruit rows in FRUITS order.
pub fn fruit_list() -> ColumnListStore {
    let store = ColumnListStore::new(&schema()).unwrap();
    for (name, number) in FRUITS {
        store
            .insert_with_values(
                -1,
                &[
                    (NAME_COLUMN, text(name)),
                    (NUMBER_COLUMN, ColumnValue::I32(number)),
                    (FLAG_COLUMN, ColumnValue::Bool(number % 2 == 1)),
                ],
            )
            .unwrap();
    }
    store
}

/// A list of plain named rows (numbers count from zero, every flag set).
pub fn named_list(names: &[&str]) -> ColumnListStore {
    let store = ColumnListStore::new(&schema()).unwrap();
    for (index, name) in names.iter().enumerate() {
        store
            .insert_with_values(
                -1,
                &[
                    (NAME_COLUMN, text(name)),
                    (NUMBER_COLUMN, ColumnValue::I32(index as i32)),
                    (FLAG_COLUMN, ColumnValue::Bool(true)),
                ],
            )
            .unwrap();
    }
    store
}

/// Parents "a" (children a0 and a1, a1 holding a1x) and "b" (child b0).
pub fn fruit_tree() -> ColumnTreeStore {
    let store = ColumnTreeStore::new(&schema()).unwrap();
    let row = |parent: Option<&ColumnIter>, name: &str, number: i32| {
        store
            .insert_with_values(
                parent,
                -1,
                &[
                    (NAME_COLUMN, text(name)),
                    (NUMBER_COLUMN, ColumnValue::I32(number)),
                    (FLAG_COLUMN, ColumnValue::Bool(true)),
                ],
            )
            .unwrap()
    };
    let a = row(None, "a", 1);
    row(Some(&a), "a0", 2);
    let a1 = row(Some(&a), "a1", 3);
    row(Some(&a1), "a1x", 4);
    let b = row(None, "b", 5);
    row(Some(&b), "b0", 6);
    store
}

pub fn kind_name(kind: ColumnSignalKind) -> &'static str {
    match kind {
        ColumnSignalKind::RowChanged => "changed",
        ColumnSignalKind::RowDeleted => "deleted",
        ColumnSignalKind::RowHasChildToggled => "toggled",
        ColumnSignalKind::RowInserted => "inserted",
        ColumnSignalKind::RowsReordered => "reordered",
    }
}

pub const ALL_KINDS: [ColumnSignalKind; 5] = [
    ColumnSignalKind::RowInserted,
    ColumnSignalKind::RowChanged,
    ColumnSignalKind::RowDeleted,
    ColumnSignalKind::RowHasChildToggled,
    ColumnSignalKind::RowsReordered,
];

/// Records every row signal of a model as "label:kind:path", with the new order of reorders.
pub fn record_model(model: &ColumnModel, label: &str, log: &NameLog) {
    for kind in ALL_KINDS {
        let (sink, name) = (log.clone(), label.to_owned());
        model.connect(kind, move |event| {
            let mut entry = format!("{name}:{}:{}", kind_name(kind), path_text(&event.path));
            if let Some(order) = &event.old_positions {
                entry.push_str(&format!("{order:?}"));
            }
            sink.push(&entry);
        });
    }
}

/// The log names, then cleared.
pub fn take(log: &NameLog) -> Vec<String> {
    let names = log.names();
    log.clear();
    names
}

pub fn iter_at(model: &ColumnModel, at: &str) -> ColumnIter {
    let mut iter = ColumnIter::invalid();
    assert!(model.get_iter(&mut iter, &path(at)).unwrap(), "row {at}");
    iter
}

pub fn name_of(model: &ColumnModel, iter: &ColumnIter) -> String {
    match model.get_value(iter, NAME_COLUMN).unwrap() {
        ColumnValue::String(name) => name.unwrap_or_default(),
        other => panic!("name column held {other:?}"),
    }
}

/// The names of the top-level rows in model order.
pub fn top_names(model: &ColumnModel) -> Vec<String> {
    let count = model.iter_n_children(None).unwrap();
    (0..count)
        .map(|index| name_of(model, &iter_at(model, &index.to_string())))
        .collect()
}

/// A text column showing the name column.
pub fn name_column(title: &str) -> (TreeViewColumn, CellRenderer) {
    let cell = CellRendererText::new().renderer();
    let column =
        TreeViewColumn::new_with_attributes(title, &cell, &[("text", NAME_COLUMN)]).unwrap();
    (column, cell)
}

/// A view over the model with one "Name" text column.
pub fn name_view(model: &ColumnModel) -> (TreeView, TreeViewColumn) {
    let view = TreeView::new_with_model(model).unwrap();
    let (column, _) = name_column("Name");
    view.append_column(&column).unwrap();
    (view, column)
}

/// The view's selected rows as path strings.
pub fn selected(view: &TreeView) -> Vec<String> {
    let (_, rows) = view.get_selection().get_selected_rows().unwrap();
    rows.iter().map(path_text).collect()
}

pub fn cursor(view: &TreeView) -> Option<String> {
    view.get_cursor().unwrap().0.as_ref().map(path_text)
}

/// A shown TreeView as the child of a fresh Xvfb toplevel, laid out at its natural size.
pub struct TreeScene {
    pub scene: Scene,
    pub view: TreeView,
}

impl TreeScene {
    pub fn open(view: &TreeView) -> Self {
        let scene = Scene::open(&OwnedWidget::new(view.clone()));
        let tree = Self {
            scene,
            view: view.clone(),
        };
        assert!(
            tree.scene.settle_until(|| tree.view.allocation().is_ok()
                && tree
                    .view
                    .get_bin_window()
                    .is_some_and(|bin| bin.is_logically_viewable().unwrap_or(false))),
            "the view lays out its rows on a viewable bin window"
        );
        tree
    }

    /// The center of a row's cell in a column, in toplevel coordinates.
    pub fn cell_point(&self, at: &str, column: &TreeViewColumn) -> (i32, i32) {
        assert!(
            self.scene.settle_until(|| self.view.allocation().is_ok()),
            "the view lays its rows out again"
        );
        let area = self
            .view
            .get_background_area(Some(&path(at)), Some(column))
            .unwrap();
        let (x, y) = self
            .view
            .convert_bin_window_to_widget_coords(
                i64::from(area.x + area.width / CENTER_DIVISOR),
                i64::from(area.y + area.height / CENTER_DIVISOR),
            )
            .unwrap();
        self.scene.point_in(&self.view.widget(), x as i32, y as i32)
    }

    /// One primary click on a row with the given xdotool modifier keys held.
    pub fn click_row(&self, at: &str, column: &TreeViewColumn, modifiers: &[&str]) {
        let point = self.cell_point(at, column);
        self.scene.move_to(point);
        for key in modifiers {
            xdotool(&["keydown", key]);
        }
        xdotool(&["click", &PRIMARY_BUTTON.to_string()]);
        for key in modifiers {
            xdotool(&["keyup", key]);
        }
    }

    /// Two primary clicks in quick succession on a row (a double click).
    pub fn double_click_row(&self, at: &str, column: &TreeViewColumn) {
        let point = self.cell_point(at, column);
        self.scene.move_to(point);
        let button = PRIMARY_BUTTON.to_string();
        xdotool(&["click", "--repeat", "2", "--delay", "40", &button]);
    }

    /// Gives the toplevel the X focus and the view the keyboard focus.
    pub fn focus_view(&self) {
        self.scene.focus_native();
        self.view.widget().grab_focus().unwrap();
        assert!(self.scene.settle_until(|| self.view.widget().has_focus()));
    }
}
