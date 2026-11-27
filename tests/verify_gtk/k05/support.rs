//! Module: hex_toolkit.tests.verify_gtk.k05.support
//! Purpose: Share the gtk-k05 models, views and value printers of the tree, model and icon view
//! sweeps.
//! Created: 2026-11-22
//! Architecture: The models are the C probes' fixtures (V/probes/gtk-k05/*.c): a list of
//! (string, int) rows "a" "b" "c" holding 0 1 2, and a tree "a" (children "a0", "a1" with
//! "a1x") then "b". Views carry a "Name" text column on column 0 plus an "Extra" column. Values
//! print as the probes print them: paths as "0:1", "null" for none, "true"/"false".

use hex_toolkit::cell_renderer::{CellRenderer, CellRendererText};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnTreeStore, ColumnType, ColumnValue,
};
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;

pub const NAME_COLUMN: usize = 0;
pub const NUMBER_COLUMN: usize = 1;
pub const LIST_NAMES: [&str; 3] = ["a", "b", "c"];

pub fn text(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.to_owned()))
}

pub fn path(text: &str) -> TreePath {
    TreePath::from_string(text).expect("a valid path string")
}

/// A path as the probes print it ("0:1"), or "null".
pub fn show_path(path: Option<&TreePath>) -> String {
    path.and_then(TreePath::to_path_string)
        .unwrap_or_else(|| "null".to_owned())
}

/// The probes' list store: (string, int) rows "a" 0, "b" 1, "c" 2 (rows of them).
pub fn list_store(rows: usize) -> ColumnListStore {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
    for (index, name) in LIST_NAMES.iter().take(rows).enumerate() {
        store
            .insert_with_values(
                -1,
                &[
                    (NAME_COLUMN, text(name)),
                    (NUMBER_COLUMN, ColumnValue::I32(index as i32)),
                ],
            )
            .unwrap();
    }
    store
}

/// The probes' tree store: "a" (children "a0", "a1" with child "a1x") then "b"; the int column
/// holds each row's depth.
pub fn tree_store() -> ColumnTreeStore {
    let store = ColumnTreeStore::new(&[ColumnType::String, ColumnType::I32]).unwrap();
    let row = |parent: Option<&ColumnIter>, name: &str, depth: i32| {
        store
            .insert_with_values(
                parent,
                -1,
                &[
                    (NAME_COLUMN, text(name)),
                    (NUMBER_COLUMN, ColumnValue::I32(depth)),
                ],
            )
            .unwrap()
    };
    let a = row(None, "a", 0);
    row(Some(&a), "a0", 1);
    let a1 = row(Some(&a), "a1", 1);
    row(Some(&a1), "a1x", 2);
    row(None, "b", 0);
    store
}

pub fn text_renderer() -> CellRenderer {
    CellRendererText::new().renderer()
}

pub fn name_column(title: &str) -> TreeViewColumn {
    TreeViewColumn::new_with_attributes(title, &text_renderer(), &[("text", NAME_COLUMN)]).unwrap()
}

/// The probes' view: the model with a "Name" column then an "Extra" column, both on column 0.
pub fn view_with(model: &ColumnModel) -> (TreeView, TreeViewColumn) {
    let view = TreeView::new_with_model(model).unwrap();
    view.append_column(&name_column("Name")).unwrap();
    let extra = name_column("Extra");
    view.append_column(&extra).unwrap();
    (view, extra)
}

/// A string cell of the row, or "null".
pub fn name_at(model: &ColumnModel, iter: &ColumnIter) -> String {
    match model.get_value(iter, NAME_COLUMN) {
        Ok(ColumnValue::String(Some(name))) => name,
        _ => "null".to_owned(),
    }
}

/// The model's row signals in emission order, printed as the probes print them: "ins:path",
/// "chg:path", "del:path", "tog:path" and "ord:parent:new-order" ("root" for the top level).
pub struct ModelLog(std::rc::Rc<std::cell::RefCell<Vec<String>>>);

impl ModelLog {
    pub fn watch(model: &ColumnModel) -> Self {
        use hex_toolkit::column_store::ColumnSignalKind as K;
        let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        for kind in [
            K::RowInserted,
            K::RowChanged,
            K::RowDeleted,
            K::RowHasChildToggled,
            K::RowsReordered,
        ] {
            let sink = log.clone();
            model.connect(kind, move |event| {
                let place = if event.path.depth() == 0 {
                    "root".to_owned()
                } else {
                    show_path(Some(&event.path))
                };
                let name = match event.kind {
                    K::RowInserted => "ins",
                    K::RowChanged => "chg",
                    K::RowDeleted => "del",
                    K::RowHasChildToggled => "tog",
                    K::RowsReordered => "ord",
                };
                let mut entry = format!("{name}:{place}");
                if let Some(order) = &event.old_positions {
                    let order: Vec<String> = order.iter().map(usize::to_string).collect();
                    entry.push_str(&format!(":{}", order.join(" ")));
                }
                sink.borrow_mut().push(entry);
            });
        }
        Self(log)
    }

    /// Also logs "sc" per sort-column-changed, in order with the row signals.
    pub fn watch_sort(&self, model: &ColumnModel) {
        let sink = self.0.clone();
        model.connect_sort_column_changed(move |_| sink.borrow_mut().push("sc".to_owned()));
    }

    pub fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

/// The model's rows as "a(a0,a1(a1x)),b" (string column 0), or "empty".
pub fn contents(model: &ColumnModel) -> String {
    fn level(model: &ColumnModel, parent: Option<&ColumnIter>, out: &mut String) {
        let mut iter = ColumnIter::invalid();
        let mut more = model.iter_children(&mut iter, parent).unwrap_or(false);
        let mut first = true;
        while more {
            if !first {
                out.push(',');
            }
            first = false;
            out.push_str(&name_at(model, &iter));
            if model.iter_has_child(&iter).unwrap_or(false) {
                out.push('(');
                level(model, Some(&iter), out);
                out.push(')');
            }
            more = model.iter_next(&mut iter).unwrap_or(false);
        }
    }
    let mut out = String::new();
    level(model, None, &mut out);
    if out.is_empty() {
        "empty".to_owned()
    } else {
        out
    }
}

/// The iterator of a path string, or an invalid iterator.
pub fn iter_at(model: &ColumnModel, text: &str) -> ColumnIter {
    let mut iter = ColumnIter::invalid();
    let _ = model.get_iter_from_string(&mut iter, text);
    iter
}

/// An iterator's path string, or "null".
pub fn iter_path(model: &ColumnModel, iter: &ColumnIter) -> String {
    model
        .get_string_from_iter(iter)
        .unwrap_or_else(|_| "null".to_owned())
}
