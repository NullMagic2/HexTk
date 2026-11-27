//! Module: hex_toolkit.tests.verify_v12_tree.common
//! Purpose: Share model fixtures and signal recorders between v12-tree scenarios.
//! Created: 2026-11-13
//! Architecture: Recorders subscribe to public model signals and keep a readable trace of
//! kind, path and reorder permutation so tests can assert GTK's emission order.

use hex_toolkit::column_store::ColumnSignalKind;
use hex_toolkit::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnTreeStore, ColumnType, ColumnValue, TreePath,
};
use std::cell::RefCell;
use std::rc::Rc;

pub const NAME_COLUMN: usize = 0;
pub const NUMBER_COLUMN: usize = 1;
pub const FLAG_COLUMN: usize = 2;
pub const FRUITS: [&str; 5] = ["cherry", "apple", "elderberry", "banana", "date"];
pub const FRUIT_NUMBERS: [i32; 5] = [3, 1, 5, 2, 4];

pub type Trace = Rc<RefCell<Vec<String>>>;

pub fn schema() -> Vec<ColumnType> {
    vec![ColumnType::String, ColumnType::I32, ColumnType::Bool]
}

pub fn text(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.to_owned()))
}

pub fn path(indices: &[i32]) -> TreePath {
    TreePath::from_indices(indices).unwrap()
}

pub fn path_text(path: &TreePath) -> String {
    path.to_path_string().unwrap_or_default()
}

fn kind_name(kind: ColumnSignalKind) -> &'static str {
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

/// Records every row signal as "kind:path" plus the permutation for reorders.
pub fn record(model: &ColumnModel) -> Trace {
    let trace: Trace = Rc::default();
    for kind in ALL_KINDS {
        let sink = trace.clone();
        model.connect(kind, move |event| {
            let mut entry = format!("{}:{}", kind_name(event.kind), path_text(&event.path));
            if let Some(order) = &event.old_positions {
                entry.push_str(&format!("{order:?}"));
            }
            sink.borrow_mut().push(entry);
        });
    }
    trace
}

pub fn take(trace: &Trace) -> Vec<String> {
    std::mem::take(&mut *trace.borrow_mut())
}

pub fn fruit_list() -> ColumnListStore {
    let store = ColumnListStore::new(&schema()).unwrap();
    for (name, number) in FRUITS.iter().zip(FRUIT_NUMBERS) {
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

/// Two parents "a" and "b" with children a0, a1 and b0; a1 has grandchild a1x.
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

pub fn name_at(model: &ColumnModel, indices: &[i32]) -> Option<String> {
    let mut iter = ColumnIter::invalid();
    if !model.get_iter(&mut iter, &path(indices)).ok()? {
        return None;
    }
    match model.get_value(&iter, NAME_COLUMN).ok()? {
        ColumnValue::String(name) => name,
        _ => None,
    }
}

pub fn names(model: &ColumnModel) -> Vec<String> {
    let mut out = Vec::new();
    model
        .foreach(|model, path, iter| {
            let name = match model.get_value(iter, NAME_COLUMN).unwrap() {
                ColumnValue::String(name) => name.unwrap_or_default(),
                _ => String::new(),
            };
            out.push(format!("{}={}", path_text(path), name));
            false
        })
        .unwrap();
    out
}

pub fn top_names(model: &ColumnModel) -> Vec<String> {
    let count = model.iter_n_children(None).unwrap();
    (0..count)
        .map(|index| name_at(model, &[index as i32]).unwrap_or_default())
        .collect()
}

pub fn iter_at(model: &ColumnModel, indices: &[i32]) -> ColumnIter {
    let mut iter = ColumnIter::invalid();
    assert!(model.get_iter(&mut iter, &path(indices)).unwrap());
    iter
}

/// Readable form of a cell value for assertions; ColumnValue has no equality because object
/// and boxed cells compare by identity, so tests compare the plain variants they store.
pub fn shown(value: &ColumnValue) -> String {
    match value {
        ColumnValue::Bool(value) => format!("bool:{value}"),
        ColumnValue::U8(value) => format!("u8:{value}"),
        ColumnValue::I32(value) => format!("i32:{value}"),
        ColumnValue::U32(value) => format!("u32:{value}"),
        ColumnValue::I64(value) => format!("i64:{value}"),
        ColumnValue::F32(value) => format!("f32:{value}"),
        ColumnValue::F64(value) => format!("f64:{value}"),
        ColumnValue::String(Some(value)) => format!("str:{value}"),
        ColumnValue::String(None) => "str:<none>".to_owned(),
        ColumnValue::Bytes(value) => format!("bytes:{value:?}"),
        other => format!("other:{other:?}"),
    }
}

pub fn shown_all(values: &[ColumnValue]) -> Vec<String> {
    values.iter().map(shown).collect()
}
