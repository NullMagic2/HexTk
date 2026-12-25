//! Module: hex_toolkit::column_store
//! Purpose: Provide typed dynamic columns and list/tree model dispatch over stable Rust rows.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::list_model::{ListChange, ListChangeKind, ListModel, ListRowHandle, ListRowSnapshot};
use crate::localization::RuntimeCollation;
use crate::selection_data::SelectionTarget;
use crate::signal::{HandlerId, Signal};
use crate::tree_model::{TreeChange, TreeChangeKind, TreeModel, TreeRowHandle};
use crate::tree_model_sort::TreeSortOrder;
use crate::tree_path::TreePath;
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Deref;
use std::rc::Rc;

const COLUMN_FLOAT_PRINT_PRECISION: usize = 6;
pub(crate) const COLUMN_MODEL_ITERS_PERSIST: u32 = 1 << 0;
pub const COLUMN_MODEL_LIST_ONLY: u32 = 1 << 1;
pub const TREE_MODEL_ROW_TARGET: &str = "GTK_TREE_MODEL_ROW";

fn col_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Model, kind, msg)
}

fn list_level_path(path: &TreePath) -> TreePath {
    match path.indices().first() {
        Some(i) if path.depth() > 1 => TreePath::from_indices(&[*i]).unwrap_or_else(|_| path.clone()),
        _ => path.clone(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ColumnType {
    Bool, I8, U8, I32, U32, I64, U64, Isize, Usize, F32, F64, String, Bytes,
    Object(Option<TypeId>),
    Boxed(TypeId),
    Enumeration(ColumnEnumType),
    Flags(ColumnFlagsType),
}

#[derive(Debug)]
struct ColumnDomain<V> { name: String, values: Vec<(V, String)> }

fn new_domain<V: Copy>(name: &str, members: &[(V, &str)]) -> Result<Rc<ColumnDomain<V>>, ToolkitError> {
    let valid = |s: &str| !s.is_empty() && !s.contains('\0');
    if !valid(name) || members.iter().any(|(_, m)| !valid(m)) {
        return Err(col_err(ErrorKind::InvalidText, "column store: invalid string"));
    }
    Ok(Rc::new(ColumnDomain {
        name: name.to_owned(),
        values: members.iter().map(|(v, m)| (*v, (*m).to_owned())).collect(),
    }))
}

#[derive(Clone, Debug)]
pub struct ColumnEnumType(Rc<ColumnDomain<i32>>);
impl PartialEq for ColumnEnumType { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for ColumnEnumType {}

impl ColumnEnumType {
    pub fn new(name: &str, members: &[(i32, &str)]) -> Result<Self, ToolkitError> { new_domain(name, members).map(Self) }
    pub fn name(&self) -> &str { &self.0.name }
    pub fn values(&self) -> &[(i32, String)] { &self.0.values }
    pub fn value_name(&self, value: i32) -> Option<&str> {
        self.0.values.iter().find(|(n, _)| *n == value).map(|(_, s)| s.as_str())
    }
}

#[derive(Clone, Debug)]
pub struct ColumnFlagsType(Rc<ColumnDomain<u32>>);
impl PartialEq for ColumnFlagsType { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for ColumnFlagsType {}

impl ColumnFlagsType {
    pub fn new(name: &str, members: &[(u32, &str)]) -> Result<Self, ToolkitError> { new_domain(name, members).map(Self) }
    pub fn name(&self) -> &str { &self.0.name }
    pub fn values(&self) -> &[(u32, String)] { &self.0.values }

    pub fn first_value(&self, value: u32) -> Option<(u32, &str)> {
        self.0.values.iter()
            .find(|(b, _)| if value == 0 { *b == 0 } else { *b != 0 && value & b == *b })
            .map(|(b, s)| (*b, s.as_str()))
    }

    pub fn format_value(&self, value: u32) -> String {
        let Some(mut m) = self.first_value(value) else { return value.to_string(); };
        let (mut rem, mut text) = (value, String::new());
        loop {
            rem &= !m.0;
            if !text.is_empty() { text.push_str(" | "); }
            text.push_str(m.1);
            if rem == 0 { break; }
            let Some(next) = self.first_value(rem) else {
                text.push_str(" | ");
                text.push_str(&rem.to_string());
                break;
            };
            m = next;
        }
        text
    }
}

pub struct ColumnBoxed {
    value: Rc<dyn Any>,
    copy: fn(&dyn Any) -> Rc<dyn Any>,
}

impl ColumnBoxed {
    pub fn new<T: Clone + Any>(value: T) -> Self {
        Self { value: Rc::new(value), copy: |v| Rc::new(v.downcast_ref::<T>().expect("boxed copy").clone()) }
    }
    pub fn type_id(&self) -> TypeId { self.value.as_ref().type_id() }
    pub fn downcast_ref<T: Any>(&self) -> Option<&T> { self.value.downcast_ref() }
}

impl Clone for ColumnBoxed {
    fn clone(&self) -> Self { Self { value: (self.copy)(self.value.as_ref()), copy: self.copy } }
}
impl fmt::Debug for ColumnBoxed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.debug_tuple("ColumnBoxed").field(&self.type_id()).finish() }
}

#[derive(Clone)]
pub struct ColumnObject(Rc<dyn Any>);

impl ColumnObject {
    pub fn new<T: Any>(value: T) -> Self { Self(Rc::new(value)) }
    pub fn type_id(&self) -> TypeId { self.0.as_ref().type_id() }
    pub fn downcast_ref<T: Any>(&self) -> Option<&T> { self.0.downcast_ref() }
    pub fn same_object(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
}
impl fmt::Debug for ColumnObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.debug_tuple("ColumnObject").field(&self.type_id()).finish() }
}

#[derive(Clone, Debug)]
pub enum ColumnValue {
    Enumeration { type_: ColumnEnumType, value: i32 },
    Flags { type_: ColumnFlagsType, value: u32 },
    Boxed { type_: TypeId, value: Option<ColumnBoxed> },
    Bool(bool), I8(i8), U8(u8), I32(i32), U32(u32), I64(i64), U64(u64),
    Isize(isize), Usize(usize), F32(f32), F64(f64),
    String(Option<String>),
    Bytes(Option<Vec<u8>>),
    Object { type_: Option<TypeId>, value: Option<ColumnObject> },
}

impl ColumnType {
    pub fn default_value(&self) -> ColumnValue {
        match self {
            Self::Bool => ColumnValue::Bool(false), Self::I8 => ColumnValue::I8(0),
            Self::U8 => ColumnValue::U8(0), Self::I32 => ColumnValue::I32(0),
            Self::U32 => ColumnValue::U32(0), Self::I64 => ColumnValue::I64(0),
            Self::U64 => ColumnValue::U64(0), Self::Isize => ColumnValue::Isize(0),
            Self::Usize => ColumnValue::Usize(0), Self::F32 => ColumnValue::F32(0.0),
            Self::F64 => ColumnValue::F64(0.0), Self::String => ColumnValue::String(None),
            Self::Bytes => ColumnValue::Bytes(None),
            Self::Object(type_) => ColumnValue::Object { type_: *type_, value: None },
            Self::Boxed(type_) => ColumnValue::Boxed { type_: *type_, value: None },
            Self::Enumeration(type_) => ColumnValue::Enumeration { type_: type_.clone(), value: 0 },
            Self::Flags(type_) => ColumnValue::Flags { type_: type_.clone(), value: 0 },
        }
    }

    pub fn accepts(&self, value: &ColumnValue) -> bool {
        match (self, value) {
            (Self::Object(exp), ColumnValue::Object { type_, value }) => {
                (exp.is_none() || exp == type_)
                    && value.as_ref().is_none_or(|v| type_.is_none() || Some(v.type_id()) == *type_)
            }
            (Self::Boxed(exp), ColumnValue::Boxed { type_, value }) => {
                exp == type_ && value.as_ref().is_none_or(|v| v.type_id() == *exp)
            }
            _ => *self == value.column_type(),
        }
    }

    fn integer_bits(&self) -> Option<(u32, bool)> {
        Some(match self {
            Self::I8 => (i8::BITS, true), Self::U8 => (u8::BITS, false),
            Self::I32 => (i32::BITS, true), Self::U32 => (u32::BITS, false),
            Self::I64 => (i64::BITS, true), Self::U64 => (u64::BITS, false),
            Self::Isize => (isize::BITS, true), Self::Usize => (usize::BITS, false),
            _ => return None,
        })
    }
}

impl ColumnValue {
    pub fn column_type(&self) -> ColumnType {
        match self {
            Self::Enumeration { type_, .. } => ColumnType::Enumeration(type_.clone()),
            Self::Flags { type_, .. } => ColumnType::Flags(type_.clone()),
            Self::Boxed { type_, .. } => ColumnType::Boxed(*type_),
            Self::Bool(_) => ColumnType::Bool, Self::I8(_) => ColumnType::I8,
            Self::U8(_) => ColumnType::U8, Self::I32(_) => ColumnType::I32,
            Self::U32(_) => ColumnType::U32, Self::I64(_) => ColumnType::I64,
            Self::U64(_) => ColumnType::U64, Self::Isize(_) => ColumnType::Isize,
            Self::Usize(_) => ColumnType::Usize, Self::F32(_) => ColumnType::F32,
            Self::F64(_) => ColumnType::F64, Self::String(_) => ColumnType::String,
            Self::Bytes(_) => ColumnType::Bytes,
            Self::Object { type_, .. } => ColumnType::Object(*type_),
        }
    }

    pub fn object<T: Any>(value: T) -> Self {
        Self::Object { type_: Some(TypeId::of::<T>()), value: Some(ColumnObject::new(value)) }
    }
    pub fn boxed<T: Clone + Any>(value: T) -> Self {
        Self::Boxed { type_: TypeId::of::<T>(), value: Some(ColumnBoxed::new(value)) }
    }

    fn validate(&self) -> Result<(), ToolkitError> {
        match self {
            Self::String(Some(t)) if t.contains('\0') => Err(col_err(ErrorKind::InvalidText, "column store: invalid string")),
            _ => Ok(()),
        }
    }

    fn integer(&self) -> Option<i128> {
        Some(match *self {
            Self::I8(v) => v.into(), Self::U8(v) => v.into(), Self::I32(v) => v.into(),
            Self::U32(v) => v.into(), Self::I64(v) => v.into(), Self::U64(v) => v.into(),
            Self::Isize(v) => v as i128, Self::Usize(v) => v as i128,
            _ => return None,
        })
    }

    fn from_integer(v: i128, target: &ColumnType) -> Result<Self, ToolkitError> {
        Ok(match target {
            ColumnType::I8 => Self::I8(v as i8), ColumnType::U8 => Self::U8(v as u8),
            ColumnType::I32 => Self::I32(v as i32), ColumnType::U32 => Self::U32(v as u32),
            ColumnType::I64 => Self::I64(v as i64), ColumnType::U64 => Self::U64(v as u64),
            ColumnType::Isize => Self::Isize(v as isize), ColumnType::Usize => Self::Usize(v as usize),
            ColumnType::F32 => Self::F32(v as f32), ColumnType::F64 => Self::F64(v as f64),
            ColumnType::Bool => Self::Bool(v != 0),
            ColumnType::String => Self::String(Some(v.to_string())),
            _ => return Err(col_err(ErrorKind::InvalidArgument, "column store: type mismatch")),
        })
    }

    fn from_float(v: f64, target: &ColumnType) -> Result<Self, ToolkitError> {
        match target {
            ColumnType::F32 => return Ok(Self::F32(v as f32)),
            ColumnType::F64 => return Ok(Self::F64(v)),
            ColumnType::String => {
                let s = if v.is_nan() { if v.is_sign_negative() { "-nan" } else { "nan" }.to_owned() }
                else { format!("{v:.COLUMN_FLOAT_PRINT_PRECISION$}") };
                return Ok(Self::String(Some(s)));
            }
            _ => {}
        }
        let (bits, signed) = target.integer_bits().ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: type mismatch"))?;
        let half = 2f64.powi(bits as i32 - 1);
        let (low, limit) = if signed { (-half, half) } else { (0.0, 2.0 * half) };
        let trunc = v.trunc();
        if !v.is_finite() || trunc < low || trunc >= limit {
            return Err(col_err(ErrorKind::InvalidArgument, "column store: type mismatch"));
        }
        Self::from_integer(trunc as i128, target)
    }

    fn numeric_transform(&self, target: &ColumnType) -> Result<Self, ToolkitError> {
        use ColumnType as T;
        if matches!(
            (self, target),
            (Self::Enumeration { .. }, T::Bool | T::F32 | T::F64)
                | (Self::Flags { .. }, T::Bool | T::Enumeration(_) | T::F32 | T::F64)
                | (Self::F32(_) | Self::F64(_), T::Enumeration(_) | T::Flags(_))
        ) {
            return Err(col_err(ErrorKind::InvalidArgument, "column store: type mismatch"));
        }
        match target {
            T::Enumeration(type_) => {
                let Self::I32(value) = self.numeric_transform(&T::I32)? else { unreachable!() };
                return Ok(Self::Enumeration { type_: type_.clone(), value });
            }
            T::Flags(type_) => {
                let Self::U32(value) = self.numeric_transform(&T::U32)? else { unreachable!() };
                return Ok(Self::Flags { type_: type_.clone(), value });
            }
            _ => {}
        }
        match self {
            Self::Enumeration { type_, value } if *target == T::String => {
                Ok(Self::String(Some(type_.value_name(*value).map(str::to_owned).unwrap_or_else(|| value.to_string()))))
            }
            Self::Enumeration { value, .. } => Self::from_integer((*value).into(), target),
            Self::Flags { type_, value } if *target == T::String => Ok(Self::String(Some(type_.format_value(*value)))),
            Self::Flags { value, .. } => Self::from_integer((*value).into(), target),
            Self::Bool(v) => match target {
                T::String => Ok(Self::String(Some(if *v { "TRUE" } else { "FALSE" }.to_owned()))),
                T::F32 | T::F64 => Err(col_err(ErrorKind::InvalidArgument, "column store: type mismatch")),
                _ => Self::from_integer((*v).into(), target),
            },
            Self::F32(v) => Self::from_float(f64::from(*v), target),
            Self::F64(v) => Self::from_float(*v, target),
            _ => self.integer().map_or_else(
                || Err(col_err(ErrorKind::InvalidArgument, "column store: type mismatch")),
                |v| Self::from_integer(v, target),
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ColumnRow {
    values: Vec<ColumnValue>,
    sort_on_change: bool,
    child: Option<ColumnIter>,
}
impl ColumnRow { pub fn values(&self) -> &[ColumnValue] { &self.values } }

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum RowId { List(ListRowHandle), Tree(TreeRowHandle) }

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct ColumnIter { row: Option<RowId> }
impl ColumnIter {
    pub fn invalid() -> Self { Self::default() }
    pub fn invalidate(&mut self) { self.row = None; }
    fn at(row: RowId) -> Self { Self { row: Some(row) } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColumnSignalKind { RowChanged, RowDeleted, RowHasChildToggled, RowInserted, RowsReordered }

#[derive(Clone, Debug)]
pub struct ColumnModelEvent {
    pub kind: ColumnSignalKind,
    pub path: Rc<TreePath>,
    pub iter: Option<ColumnIter>,
    pub value: Option<Rc<ColumnRow>>,
    pub old_positions: Option<Rc<[usize]>>,
}
impl ColumnModelEvent {
    fn new(kind: ColumnSignalKind, path: Rc<TreePath>) -> Self {
        Self { kind, path, iter: None, value: None, old_positions: None }
    }
    fn row(mut self, iter: Option<ColumnIter>, value: Option<Rc<ColumnRow>>) -> Self {
        self.iter = iter; self.value = value; self
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColumnSortColumn { #[default] Unsorted, Default, Column(usize) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColumnSortSelection { pub column: ColumnSortColumn, pub order: TreeSortOrder }
impl ColumnSortSelection {
    pub fn has_column(&self) -> bool { matches!(self.column, ColumnSortColumn::Column(_)) }
}

#[derive(Clone)]
pub struct ColumnSortFunc(Rc<dyn Fn(&ColumnModel, &ColumnIter, &ColumnIter) -> Ordering>);
impl ColumnSortFunc {
    pub fn new(compare: impl Fn(&ColumnModel, &ColumnIter, &ColumnIter) -> Ordering + 'static) -> Self { Self(Rc::new(compare)) }
}

struct ColumnSortState {
    selection: ColumnSortSelection,
    comparators: Vec<(usize, ColumnSortFunc)>,
    default: Option<ColumnSortFunc>,
}

#[derive(Clone)]
struct ColumnSortRow { iter: ColumnIter, value: Rc<ColumnRow>, old_index: usize }

enum ColumnComparison { Builtin(usize), Locale(usize), Unordered, Custom(ColumnSortFunc), ChildOrder }

struct ColumnSortRun {
    model: ColumnModel,
    order: TreeSortOrder,
    comparison: ColumnComparison,
    locale: RefCell<Option<RuntimeCollation>>,
}

impl ColumnSortRun {
    fn compare(&self, left: &ColumnSortRow, right: &ColumnSortRow) -> Result<Ordering, ToolkitError> {
        let ord = match &self.comparison {
            ColumnComparison::Builtin(c) => compare_column_values(&left.value.values[*c], &right.value.values[*c])?,
            ColumnComparison::Locale(c) => {
                let (ColumnValue::String(l), ColumnValue::String(r)) = (&left.value.values[*c], &right.value.values[*c])
                else { return Err(col_err(ErrorKind::InvalidArgument, "column store: type mismatch")); };
                let mut loc = self.locale.borrow_mut();
                if loc.is_none() {
                    *loc = Some(RuntimeCollation::capture().map_err(|e| ToolkitError::message(ErrorDomain::Model, ErrorKind::Io, format!("column store: collation: {e:?}")))?);
                }
                loc.as_ref().expect("locale").compare(l.as_deref().unwrap_or(""), r.as_deref().unwrap_or(""))
                    .map_err(|e| ToolkitError::message(ErrorDomain::Model, ErrorKind::Io, format!("column store: collation: {e:?}")))?
            }
            ColumnComparison::Custom(f) => match (self.model.proxy(), left.value.child) {
                (Some(p), Some(l)) => (f.0)(&p.child, &l, &right.value.child.ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid iter"))?),
                _ => (f.0)(&self.model, &left.iter, &right.iter),
            },
            ColumnComparison::ChildOrder => {
                let p = self.model.proxy().ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: proxy model"))?;
                p.child_index(&left.value)?.cmp(&p.child_index(&right.value)?)
            }
            ColumnComparison::Unordered => Ordering::Equal,
        };
        Ok(if self.order == TreeSortOrder::Descending { ord.reverse() } else { ord })
    }
}

fn stable_sort<T: Clone, E>(rows: &mut Vec<T>, mut cmp: impl FnMut(&T, &T) -> Result<Ordering, E>) -> Result<(), E> {
    let mut width = 1;
    while width < rows.len() {
        let mut merged = Vec::with_capacity(rows.len());
        for start in (0..rows.len()).step_by(2 * width) {
            let mid = (start + width).min(rows.len());
            let end = (mid + width).min(rows.len());
            let (mut l, mut r) = (start, mid);
            while l < mid && r < end {
                if cmp(&rows[l], &rows[r])? == Ordering::Greater { merged.push(rows[r].clone()); r += 1; }
                else { merged.push(rows[l].clone()); l += 1; }
            }
            merged.extend_from_slice(&rows[l..mid]);
            merged.extend_from_slice(&rows[r..end]);
        }
        *rows = merged;
        width *= 2;
    }
    Ok(())
}

fn compare_column_values(left: &ColumnValue, right: &ColumnValue) -> Result<Ordering, ToolkitError> {
    use ColumnValue as V;
    Ok(match (left, right) {
        (V::Bool(a), V::Bool(b)) => a.cmp(b),
        (V::F32(a), V::F32(b)) => a.partial_cmp(b).unwrap_or(Ordering::Greater),
        (V::F64(a), V::F64(b)) => a.partial_cmp(b).unwrap_or(Ordering::Greater),
        (V::Enumeration { type_: ta, value: a }, V::Enumeration { type_: tb, value: b }) if ta == tb => a.cmp(b),
        (V::Flags { type_: ta, value: a }, V::Flags { type_: tb, value: b }) if ta == tb => a.cmp(b),
        _ if left.column_type() == right.column_type() => match (left.integer(), right.integer()) {
            (Some(a), Some(b)) => a.cmp(&b),
            _ => return Err(col_err(ErrorKind::Unsupported, "column store: unsupported sort type")),
        },
        _ => return Err(col_err(ErrorKind::Unsupported, "column store: unsupported sort type")),
    })
}

struct ColumnSignals {
    changed: Signal<ColumnModelEvent>,
    deleted: Signal<ColumnModelEvent>,
    toggled: Signal<ColumnModelEvent>,
    inserted: Signal<ColumnModelEvent>,
    reordered: Signal<ColumnModelEvent>,
}

impl ColumnSignals {
    fn new() -> Self {
        Self { changed: Signal::new(), deleted: Signal::new(), toggled: Signal::new(), inserted: Signal::new(), reordered: Signal::new() }
    }
    fn get(&self, kind: ColumnSignalKind) -> &Signal<ColumnModelEvent> {
        match kind {
            ColumnSignalKind::RowChanged => &self.changed,
            ColumnSignalKind::RowDeleted => &self.deleted,
            ColumnSignalKind::RowHasChildToggled => &self.toggled,
            ColumnSignalKind::RowInserted => &self.inserted,
            ColumnSignalKind::RowsReordered => &self.reordered,
        }
    }
}

struct Schema { types: Vec<ColumnType>, frozen: bool }
enum RowStorage { List(ListModel<ColumnRow>), Tree(TreeModel<ColumnRow>) }

struct ColumnInner {
    source: RowStorage,
    schema: RefCell<Schema>,
    signals: ColumnSignals,
    sort: RefCell<ColumnSortState>,
    sort_changed: Signal<ColumnSortSelection>,
    suppress_sort_reorder: Cell<bool>,
    forward_error: Cell<Option<ToolkitError>>,
    proxy: Option<ColumnProxy>,
}

#[derive(Clone)]
pub struct ColumnModel(Rc<ColumnInner>);

type ColumnVisibleFunc = Rc<dyn Fn(&ColumnModel, &ColumnIter) -> bool>;
type ColumnModifyFunc = Rc<dyn Fn(&ColumnModel, &ColumnIter, usize) -> ColumnValue>;

#[derive(Clone)]
enum ColumnVisibility { All, Column(usize), Func(ColumnVisibleFunc) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ColumnProxyKind { Filter, Sort }

struct ColumnProxy {
    kind: ColumnProxyKind,
    child: ColumnModel,
    virtual_root: Option<ColumnIter>,
    visibility: RefCell<ColumnVisibility>,
    visibility_set: Cell<bool>,
    modify: RefCell<Option<ColumnModifyFunc>>,
    rows: RefCell<BTreeMap<ColumnIter, TreeRowHandle>>,
    built: RefCell<BTreeSet<ColumnIter>>,
    building: Cell<bool>,
    observers: RefCell<Vec<(ColumnSignalKind, HandlerId)>>,
}

impl Drop for ColumnProxy {
    fn drop(&mut self) {
        for (k, h) in self.observers.get_mut().drain(..) { self.child.disconnect(k, h); }
    }
}

const ALL_SIGNALS: [ColumnSignalKind; 5] = [
    ColumnSignalKind::RowChanged, ColumnSignalKind::RowDeleted, ColumnSignalKind::RowHasChildToggled,
    ColumnSignalKind::RowInserted, ColumnSignalKind::RowsReordered,
];

impl ColumnModel {
    pub fn same_model(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    fn new(types: &[ColumnType], tree: bool) -> Result<Self, ToolkitError> {
        if types.is_empty() { return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid columns")); }
        Ok(Self::with_storage(types, tree, None))
    }

    fn with_storage(types: &[ColumnType], tree: bool, proxy: Option<ColumnProxy>) -> Self {
        let initial_sort = if proxy.as_ref().is_some_and(|p| p.kind == ColumnProxyKind::Sort) {
            ColumnSortColumn::Default
        } else { ColumnSortColumn::Unsorted };
        let source = if tree { RowStorage::Tree(TreeModel::new()) } else { RowStorage::List(ListModel::new()) };
        let model = Self(Rc::new(ColumnInner {
            source,
            schema: RefCell::new(Schema { types: types.to_vec(), frozen: false }),
            signals: ColumnSignals::new(),
            sort: RefCell::new(ColumnSortState {
                selection: ColumnSortSelection { column: initial_sort, order: TreeSortOrder::Ascending },
                comparators: Vec::new(), default: None,
            }),
            sort_changed: Signal::new(),
            suppress_sort_reorder: Cell::new(false),
            forward_error: Cell::new(None),
            proxy,
        }));
        let weak = Rc::downgrade(&model.0);
        match &model.0.source {
            RowStorage::List(s) => s.connect_changed(move |c| { if let Some(i) = weak.upgrade() { ColumnModel(i).forward_list(c); } }),
            RowStorage::Tree(s) => s.connect_changed(move |c| { if let Some(i) = weak.upgrade() { ColumnModel(i).forward_tree(c); } }),
        };
        model
    }

    fn list(&self) -> &ListModel<ColumnRow> { match &self.0.source { RowStorage::List(s) => s, _ => unreachable!() } }
    fn tree(&self) -> &TreeModel<ColumnRow> { match &self.0.source { RowStorage::Tree(s) => s, _ => unreachable!() } }
    fn proxy(&self) -> Option<&ColumnProxy> { self.0.proxy.as_ref() }
    fn freeze(&self) { self.0.schema.borrow_mut().frozen = true; }
    fn finish<T>(&self, value: T) -> Result<T, ToolkitError> { self.0.forward_error.take().map_or(Ok(value), Err) }
    fn record_forward_error(&self, res: Result<(), ToolkitError>) { if let Err(e) = res { self.0.forward_error.set(Some(e)); } }
    fn is_sorted(&self) -> bool { self.get_sort_column_id().column != ColumnSortColumn::Unsorted }

    pub fn get_sort_column_id(&self) -> ColumnSortSelection { self.0.sort.borrow().selection }
    pub fn has_default_sort_func(&self) -> bool { self.0.sort.borrow().default.is_some() }
    pub fn sort_column_changed(&self) { self.0.sort_changed.emit(&self.get_sort_column_id()); }
    pub fn is_sortable(&self) -> bool { self.proxy().is_none_or(|p| p.kind == ColumnProxyKind::Sort) }

    crate::signal_methods! {
        pub connect connect_sort_column_changed(&ColumnSortSelection) => [0.sort_changed];
        pub disconnect disconnect_sort_column_changed => [0.sort_changed];
    }

    fn require_sortable(&self) -> Result<(), ToolkitError> {
        if self.is_sortable() { Ok(()) } else { Err(col_err(ErrorKind::InvalidArgument, "column store: not sortable")) }
    }
    fn require_unsorted(&self) -> Result<(), ToolkitError> {
        if self.is_sorted() { Err(col_err(ErrorKind::InvalidArgument, "column store: sorted store")) } else { Ok(()) }
    }

    pub fn set_sort_column_id(&self, column: ColumnSortColumn, order: TreeSortOrder) -> Result<(), ToolkitError> {
        self.require_sortable()?;
        self.freeze();
        let sel = ColumnSortSelection { column, order };
        if self.get_sort_column_id() == sel { return Ok(()); }
        self.comparison_for(sel)?;
        self.0.sort.borrow_mut().selection = sel;
        self.sort_column_changed();
        self.resort()
    }

    pub fn set_sort_func(&self, column: usize, compare: ColumnSortFunc) -> Result<(), ToolkitError> {
        self.require_sortable()?;
        self.freeze();
        if column >= self.get_n_columns() { return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid column")); }
        let (retired, active) = {
            let mut s = self.0.sort.borrow_mut();
            let ret = match s.comparators.iter_mut().find(|(k, _)| *k == column) {
                Some((_, cur)) => Some(std::mem::replace(cur, compare)),
                None => { s.comparators.push((column, compare)); None }
            };
            (ret, s.selection.column == ColumnSortColumn::Column(column))
        };
        drop(retired);
        if active { self.resort() } else { Ok(()) }
    }

    pub fn set_default_sort_func(&self, compare: Option<ColumnSortFunc>) -> Result<(), ToolkitError> {
        self.require_sortable()?;
        self.freeze();
        let resort = compare.is_some();
        drop(std::mem::replace(&mut self.0.sort.borrow_mut().default, compare));
        if resort && self.get_sort_column_id().column == ColumnSortColumn::Default { self.resort() } else { Ok(()) }
    }

    pub fn resort(&self) -> Result<(), ToolkitError> {
        let Some(run) = self.sort_run()? else { return Ok(()); };
        let mut pending = vec![None];
        while let Some(parent) = pending.pop() {
            let mut rows = self.sort_rows(parent)?;
            stable_sort(&mut rows, |a, b| run.compare(a, b))?;
            self.commit_sort_level(parent, &rows, false, true)?;
            if let RowStorage::Tree(src) = &self.0.source {
                for row in rows.iter().rev() {
                    if let Some(RowId::Tree(h)) = row.iter.row {
                        if src.child_count(Some(h))? != 0 { pending.push(Some(h)); }
                    }
                }
            }
        }
        Ok(())
    }

    fn comparison_for(&self, sel: ColumnSortSelection) -> Result<Option<ColumnComparison>, ToolkitError> {
        let col = match sel.column {
            ColumnSortColumn::Unsorted => return Ok(None),
            ColumnSortColumn::Default => {
                return match (self.0.sort.borrow().default.clone(), self.proxy()) {
                    (Some(d), _) => Ok(Some(ColumnComparison::Custom(d))),
                    (None, Some(_)) => Ok(Some(ColumnComparison::ChildOrder)),
                    (None, None) => Err(col_err(ErrorKind::NotFound, "column store: missing sort function")),
                };
            }
            ColumnSortColumn::Column(c) => c,
        };
        let ty = self.get_column_type(col)?;
        if let Some((_, cmp)) = self.0.sort.borrow().comparators.iter().find(|(k, _)| *k == col) {
            return Ok(Some(ColumnComparison::Custom(cmp.clone())));
        }
        Ok(Some(match ty {
            ColumnType::String => ColumnComparison::Locale(col),
            ColumnType::Bytes | ColumnType::Object(_) | ColumnType::Boxed(_) => ColumnComparison::Unordered,
            _ => ColumnComparison::Builtin(col),
        }))
    }

    fn sort_run(&self) -> Result<Option<ColumnSortRun>, ToolkitError> {
        let sel = self.get_sort_column_id();
        Ok(self.comparison_for(sel)?.map(|comparison| ColumnSortRun {
            model: self.clone(), order: sel.order, comparison, locale: RefCell::new(None),
        }))
    }

    fn sort_rows(&self, parent: Option<TreeRowHandle>) -> Result<Vec<ColumnSortRow>, ToolkitError> {
        Ok(match &self.0.source {
            RowStorage::List(s) => s.rows().into_iter().map(|r| ColumnSortRow {
                iter: ColumnIter::at(RowId::List(r.handle)), value: r.value, old_index: r.index,
            }).collect(),
            RowStorage::Tree(s) => s.children(parent)?.into_iter().enumerate().map(|(i, r)| ColumnSortRow {
                iter: ColumnIter::at(RowId::Tree(r.handle)), value: r.value, old_index: i,
            }).collect(),
        })
    }

    fn commit_sort_level(&self, parent: Option<TreeRowHandle>, rows: &[ColumnSortRow], suppress: bool, notify_id: bool) -> Result<(), ToolkitError> {
        let order: Vec<usize> = rows.iter().map(|r| r.old_index).collect();
        if order.iter().enumerate().all(|(n, o)| n == *o) {
            if notify_id && rows.len() > 1 {
                let iter = parent.map(|r| ColumnIter::at(RowId::Tree(r)));
                let path = iter.map(|i| self.get_path(&i)).transpose()?.unwrap_or_default();
                let value = iter.map(|i| self.row_value(&i)).transpose()?;
                let mut ev = ColumnModelEvent::new(ColumnSignalKind::RowsReordered, Rc::new(path)).row(iter, value);
                ev.old_positions = Some(Rc::from(order));
                self.deliver(&ev);
            }
            return Ok(());
        }
        self.0.suppress_sort_reorder.set(suppress);
        let res = match &self.0.source {
            RowStorage::List(s) => s.reorder(&order).map(drop),
            RowStorage::Tree(s) => s.reorder(parent, &order).map(drop),
        };
        self.0.suppress_sort_reorder.set(false);
        res
    }

    fn sort_changed_row(&self, row: RowId, suppress: bool) -> Result<(), ToolkitError> {
        let Some(run) = self.sort_run()? else { return Ok(()); };
        let parent = match (&self.0.source, row) {
            (RowStorage::List(_), RowId::List(_)) => None,
            (RowStorage::Tree(s), RowId::Tree(h)) => s.parent(h)?,
            _ => return Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        };
        let mut rows = self.sort_rows(parent)?;
        let idx = rows.iter().position(|r| r.iter.row == Some(row))
            .ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid iter"))?;
        if !(suppress && self.proxy().is_some()) {
            let before = idx > 0 && run.compare(&rows[idx - 1], &rows[idx])? == Ordering::Equal;
            let after = idx + 1 < rows.len() && run.compare(&rows[idx], &rows[idx + 1])? == Ordering::Equal;
            if before || after { return Ok(()); }
        }
        let changed = rows.remove(idx);
        let mut target = 0;
        while target < rows.len() && run.compare(&changed, &rows[target])? != Ordering::Less { target += 1; }
        if target == idx { return Ok(()); }
        rows.insert(target, changed);
        self.commit_sort_level(parent, &rows, suppress, false)
    }

    fn should_sort_values(&self, values: &[(usize, ColumnValue)]) -> bool {
        let s = self.0.sort.borrow();
        match s.selection.column {
            ColumnSortColumn::Unsorted => false,
            ColumnSortColumn::Default => true,
            ColumnSortColumn::Column(c) => s.comparators.iter().any(|(k, _)| *k == c) || values.iter().any(|(k, _)| *k == c),
        }
    }

    pub fn revision(&self) -> u64 {
        match &self.0.source { RowStorage::List(s) => s.revision(), RowStorage::Tree(s) => s.revision() }
    }

    pub fn len(&self) -> usize {
        if self.proxy().is_some_and(ColumnProxy::lazy) {
            let mut count = 0;
            let _ = self.foreach(|_, _, _| { count += 1; false });
            return count;
        }
        match &self.0.source { RowStorage::List(s) => s.len(), RowStorage::Tree(s) => s.len() }
    }

    pub fn is_empty(&self) -> bool { self.len() == 0 }

    pub fn get_flags(&self) -> u32 {
        if let Some(p) = self.proxy() { return p.child.get_flags() & COLUMN_MODEL_LIST_ONLY; }
        match self.0.source {
            RowStorage::List(_) => COLUMN_MODEL_ITERS_PERSIST | COLUMN_MODEL_LIST_ONLY,
            RowStorage::Tree(_) => COLUMN_MODEL_ITERS_PERSIST,
        }
    }

    pub fn get_n_columns(&self) -> usize { self.freeze(); self.0.schema.borrow().types.len() }

    pub fn get_column_type(&self, col: usize) -> Result<ColumnType, ToolkitError> {
        self.freeze();
        self.0.schema.borrow().types.get(col).cloned()
            .ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid column"))
    }

    pub fn set_column_types(&self, types: &[ColumnType]) -> Result<(), ToolkitError> {
        if types.is_empty() { return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid columns")); }
        let mut s = self.0.schema.borrow_mut();
        if s.frozen || !self.is_empty() { return Err(col_err(ErrorKind::InvalidArgument, "column store: schema frozen")); }
        s.types = types.to_vec();
        Ok(())
    }

    pub fn iter_is_valid(&self, iter: &ColumnIter) -> bool { self.validate_iter(iter).is_ok() }

    pub fn get_iter(&self, iter: &mut ColumnIter, path: &TreePath) -> Result<bool, ToolkitError> {
        self.freeze();
        if self.proxy().is_some_and(ColumnProxy::lazy) { return self.proxy_lazy_iter(iter, path); }
        iter.row = match &self.0.source {
            RowStorage::List(s) => match s.handle_for_path(&list_level_path(path)) {
                Ok(r) => Some(RowId::List(r)),
                Err(ref e) if e.has_tag("list model: index out of bounds") || e.has_tag("list model: invalid path") => None,
                Err(e) => return Err(e),
            },
            RowStorage::Tree(s) => match s.resolve_path(path) {
                Ok(r) => Some(RowId::Tree(r)),
                Err(ref e) if e.has_tag("tree model: index out of bounds") || e.has_tag("tree model: invalid path") => None,
                Err(e) => return Err(e),
            },
        };
        Ok(iter.row.is_some())
    }

    pub fn get_iter_first(&self, iter: &mut ColumnIter) -> Result<bool, ToolkitError> { self.iter_nth_child(iter, None, 0) }
    pub fn get_iter_from_string(&self, iter: &mut ColumnIter, text: &str) -> Result<bool, ToolkitError> {
        iter.invalidate();
        self.get_iter(iter, &TreePath::from_string(text)?)
    }

    pub fn get_path(&self, iter: &ColumnIter) -> Result<TreePath, ToolkitError> {
        self.freeze();
        match (&self.0.source, self.validate_iter(iter)?) {
            (RowStorage::List(s), RowId::List(r)) => s.path(r),
            (RowStorage::Tree(s), RowId::Tree(r)) => s.path(r),
            _ => Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        }
    }

    pub fn get_string_from_iter(&self, iter: &ColumnIter) -> Result<String, ToolkitError> {
        self.get_path(iter)?.to_path_string().ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid iter"))
    }

    pub fn get_value(&self, iter: &ColumnIter, column: usize) -> Result<ColumnValue, ToolkitError> {
        self.get(iter, &[column])?.pop().ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid column"))
    }

    pub fn get(&self, iter: &ColumnIter, columns: &[usize]) -> Result<Vec<ColumnValue>, ToolkitError> {
        let stored = self.stored_row(iter)?;
        let modify = self.proxy().and_then(|p| p.modify.borrow().clone());
        let types = self.0.schema.borrow().types.clone();
        columns.iter().map(|&col| match &modify {
            Some(m) => {
                let ty = types.get(col).ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid column"))?;
                self.transform_value(&m(self, iter, col), ty)
            }
            None => stored.values.get(col).cloned().ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid column")),
        }).collect()
    }

    pub fn iter_children(&self, iter: &mut ColumnIter, parent: Option<&ColumnIter>) -> Result<bool, ToolkitError> {
        self.iter_nth_child(iter, parent, 0)
    }
    pub fn iter_has_child(&self, iter: &ColumnIter) -> Result<bool, ToolkitError> { Ok(self.iter_n_children(Some(iter))? != 0) }

    pub fn iter_n_children(&self, parent: Option<&ColumnIter>) -> Result<usize, ToolkitError> {
        self.freeze();
        self.build_proxy_level(parent)?;
        let p = parent.map(|i| self.validate_iter(i)).transpose()?;
        match (&self.0.source, p) {
            (RowStorage::List(s), None) => Ok(s.len()),
            (RowStorage::List(_), Some(RowId::List(_))) => Ok(0),
            (RowStorage::Tree(s), None) => s.child_count(None),
            (RowStorage::Tree(s), Some(RowId::Tree(r))) => s.child_count(Some(r)),
            _ => Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        }
    }

    pub fn iter_nth_child(&self, iter: &mut ColumnIter, parent: Option<&ColumnIter>, index: usize) -> Result<bool, ToolkitError> {
        self.freeze();
        iter.invalidate();
        self.build_proxy_level(parent)?;
        let p = parent.map(|i| self.validate_iter(i)).transpose()?;
        iter.row = match (&self.0.source, p) {
            (RowStorage::List(s), None) if index < s.len() => Some(RowId::List(s.handle_at(index)?)),
            (RowStorage::List(_), None | Some(RowId::List(_))) => None,
            (RowStorage::Tree(s), None) => s.nth_child(None, index)?.map(RowId::Tree),
            (RowStorage::Tree(s), Some(RowId::Tree(r))) => s.nth_child(Some(r), index)?.map(RowId::Tree),
            _ => return Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        };
        Ok(iter.row.is_some())
    }

    fn build_proxy_level(&self, parent: Option<&ColumnIter>) -> Result<(), ToolkitError> {
        if let Some(p) = parent { if self.proxy().is_some_and(ColumnProxy::lazy) { return self.proxy_build_level(p); } }
        Ok(())
    }

    pub fn iter_next(&self, iter: &mut ColumnIter) -> Result<bool, ToolkitError> { self.adjacent(iter, true) }
    pub fn iter_previous(&self, iter: &mut ColumnIter) -> Result<bool, ToolkitError> { self.adjacent(iter, false) }

    pub fn iter_parent(&self, iter: &mut ColumnIter, child: &ColumnIter) -> Result<bool, ToolkitError> {
        self.freeze();
        iter.invalidate();
        iter.row = match (&self.0.source, self.validate_iter(child)?) {
            (RowStorage::List(_), RowId::List(_)) => None,
            (RowStorage::Tree(s), RowId::Tree(r)) => s.parent(r)?.map(RowId::Tree),
            _ => return Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        };
        Ok(iter.row.is_some())
    }

    pub fn ref_node(&self, iter: &ColumnIter) -> Result<(), ToolkitError> { self.freeze(); self.validate_iter(iter).map(drop) }
    pub fn unref_node(&self, iter: &ColumnIter) -> Result<(), ToolkitError> { self.ref_node(iter) }

    pub fn foreach(&self, mut cb: impl FnMut(&ColumnModel, &TreePath, &ColumnIter) -> bool) -> Result<(), ToolkitError> {
        let mut iter = ColumnIter::invalid();
        if !self.get_iter_first(&mut iter)? { return Ok(()); }
        loop {
            if cb(self, &self.get_path(&iter)?, &iter) { return Ok(()); }
            let mut child = ColumnIter::invalid();
            if self.iter_children(&mut child, Some(&iter))? { iter = child; continue; }
            loop {
                let mut sib = iter;
                if self.iter_next(&mut sib)? { iter = sib; break; }
                let mut parent = ColumnIter::invalid();
                if !self.iter_parent(&mut parent, &iter)? { return Ok(()); }
                iter = parent;
            }
        }
    }

    pub fn filter_new(&self, virtual_root: Option<&TreePath>) -> Result<ColumnModelFilter, ToolkitError> {
        ColumnModelFilter::new(self, virtual_root)
    }

    pub fn set_value(&self, iter: &ColumnIter, column: usize, value: ColumnValue) -> Result<(), ToolkitError> {
        self.set_values_internal(iter, &[(column, value)], true)
    }
    pub fn set(&self, iter: &ColumnIter, values: &[(usize, ColumnValue)]) -> Result<(), ToolkitError> {
        self.set_values_internal(iter, values, false)
    }

    fn set_values_internal(&self, iter: &ColumnIter, values: &[(usize, ColumnValue)], single: bool) -> Result<(), ToolkitError> {
        if self.proxy().is_some() { return Err(col_err(ErrorKind::InvalidArgument, "column store: proxy model")); }
        self.freeze();
        let row_id = self.validate_iter(iter)?;
        if values.is_empty() {
            if !self.should_sort_values(&[]) { return Ok(()); }
            if matches!(row_id, RowId::List(_)) { self.row_changed(&self.get_path(iter)?, iter)?; }
            return self.sort_changed_row(row_id, false);
        }
        let mut row = self.row_value(iter)?.as_ref().clone();
        self.apply_values(&mut row, values)?;
        if single && matches!(row_id, RowId::List(_)) && self.is_sorted() { row.sort_on_change = true; }
        match (&self.0.source, row_id) {
            (RowStorage::List(s), RowId::List(r)) => s.set(r, row).map_err(|e| e.error)?,
            (RowStorage::Tree(s), RowId::Tree(r)) => s.set(r, row).map_err(|e| e.error)?,
            _ => return Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        }
        self.finish(())
    }

    pub fn can_transform_to_string(&self, source: &ColumnType) -> bool {
        *source == ColumnType::String || source.default_value().numeric_transform(&ColumnType::String).is_ok()
    }

    pub fn transform_value(&self, value: &ColumnValue, target: &ColumnType) -> Result<ColumnValue, ToolkitError> {
        let converted = if target.accepts(value) { value.clone() } else { value.numeric_transform(target)? };
        if !target.accepts(&converted) { return Err(col_err(ErrorKind::InvalidArgument, "column store: type mismatch")); }
        converted.validate()?;
        Ok(converted)
    }

    pub fn transform_to_string(&self, value: &ColumnValue) -> Result<Option<String>, ToolkitError> {
        match self.transform_value(value, &ColumnType::String)? {
            ColumnValue::String(t) => Ok(t),
            _ => unreachable!(),
        }
    }

    pub fn connect(&self, kind: ColumnSignalKind, cb: impl Fn(&ColumnModelEvent) + 'static) -> HandlerId {
        self.0.signals.get(kind).connect(cb)
    }
    pub fn disconnect(&self, kind: ColumnSignalKind, handler: HandlerId) -> bool {
        self.0.signals.get(kind).disconnect(handler)
    }

    pub fn row_changed(&self, path: &TreePath, iter: &ColumnIter) -> Result<(), ToolkitError> { self.emit_row(ColumnSignalKind::RowChanged, path, iter) }
    pub fn row_inserted(&self, path: &TreePath, iter: &ColumnIter) -> Result<(), ToolkitError> { self.emit_row(ColumnSignalKind::RowInserted, path, iter) }
    pub fn row_has_child_toggled(&self, path: &TreePath, iter: &ColumnIter) -> Result<(), ToolkitError> { self.emit_row(ColumnSignalKind::RowHasChildToggled, path, iter) }

    pub fn row_deleted(&self, path: &TreePath) -> Result<(), ToolkitError> {
        if path.depth() == 0 { return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid iter")); }
        self.deliver(&ColumnModelEvent::new(ColumnSignalKind::RowDeleted, Rc::new(path.clone())));
        Ok(())
    }

    pub fn rows_reordered(&self, path: &TreePath, parent: Option<&ColumnIter>, old_positions: &[usize]) -> Result<(), ToolkitError> {
        let count = self.iter_n_children(parent)?;
        let mut seen = vec![false; count];
        if old_positions.len() != count || old_positions.iter().any(|&i| i >= count || std::mem::replace(&mut seen[i], true)) {
            return Err(col_err(ErrorKind::Io, "column store: invalid permutation"));
        }
        let parent_path = parent.map(|p| self.get_path(p)).transpose()?;
        if parent_path.unwrap_or_default() != *path {
            return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid iter"));
        }
        let value = parent.map(|i| self.row_value(i)).transpose()?;
        let mut ev = ColumnModelEvent::new(ColumnSignalKind::RowsReordered, Rc::new(path.clone())).row(parent.copied(), value);
        ev.old_positions = Some(Rc::from(old_positions));
        self.deliver(&ev);
        Ok(())
    }

    fn emit_identity_reorder(&self, revision: u64, parent: Option<&ColumnIter>) -> Result<(), ToolkitError> {
        if self.revision() != revision { return Ok(()); }
        let count = self.iter_n_children(parent)?;
        let path = parent.map(|p| self.get_path(p)).transpose()?.unwrap_or_default();
        self.rows_reordered(&path, parent, &(0..count).collect::<Vec<_>>())
    }

    fn row_value(&self, iter: &ColumnIter) -> Result<Rc<ColumnRow>, ToolkitError> {
        let stored = self.stored_row(iter)?;
        let Some(modify) = self.proxy().and_then(|p| p.modify.borrow().clone()) else { return Ok(stored); };
        let types = self.0.schema.borrow().types.clone();
        let values = types.iter().enumerate()
            .map(|(c, ty)| self.transform_value(&modify(self, iter, c), ty))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Rc::new(ColumnRow { values, sort_on_change: false, child: stored.child }))
    }

    fn stored_row(&self, iter: &ColumnIter) -> Result<Rc<ColumnRow>, ToolkitError> {
        self.freeze();
        match (&self.0.source, self.validate_iter(iter)?) {
            (RowStorage::List(s), RowId::List(r)) => Ok(s.get(r)?.value),
            (RowStorage::Tree(s), RowId::Tree(r)) => Ok(s.get(r)?.value),
            _ => Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        }
    }

    fn validate_iter(&self, iter: &ColumnIter) -> Result<RowId, ToolkitError> {
        let row = iter.row.ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid iter"))?;
        match (&self.0.source, row) {
            (RowStorage::List(s), RowId::List(h)) => { s.get(h)?; }
            (RowStorage::Tree(s), RowId::Tree(h)) => s.validate(h)?,
            _ => return Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        }
        Ok(row)
    }

    fn adjacent(&self, iter: &mut ColumnIter, forward: bool) -> Result<bool, ToolkitError> {
        self.freeze();
        let cur = self.validate_iter(iter)?;
        iter.invalidate();
        iter.row = match (&self.0.source, cur) {
            (RowStorage::List(s), RowId::List(r)) => (if forward { s.next_row(r)? } else { s.previous_row(r)? }).map(RowId::List),
            (RowStorage::Tree(s), RowId::Tree(r)) => (if forward { s.next(r)? } else { s.previous(r)? }).map(RowId::Tree),
            _ => return Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        };
        Ok(iter.row.is_some())
    }

    fn empty_row(&self) -> ColumnRow {
        ColumnRow { values: self.0.schema.borrow().types.iter().map(ColumnType::default_value).collect(), sort_on_change: false, child: None }
    }

    fn apply_values(&self, row: &mut ColumnRow, values: &[(usize, ColumnValue)]) -> Result<(), ToolkitError> {
        let types = self.0.schema.borrow().types.clone();
        let mut converted = Vec::with_capacity(values.len());
        for (col, val) in values {
            let target = types.get(*col).ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid column"))?;
            let mut val = self.transform_value(val, target)?;
            if let (ColumnType::Object(ty), ColumnValue::Object { type_: cur, .. }) = (target, &mut val) { *cur = *ty; }
            converted.push((*col, val));
        }
        for (col, val) in converted { row.values[col] = val; }
        row.sort_on_change = self.should_sort_values(values);
        Ok(())
    }

    fn emit_row(&self, kind: ColumnSignalKind, path: &TreePath, iter: &ColumnIter) -> Result<(), ToolkitError> {
        if self.get_path(iter)? != *path { return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid iter")); }
        self.deliver(&ColumnModelEvent::new(kind, Rc::new(path.clone())).row(Some(*iter), Some(self.row_value(iter)?)));
        Ok(())
    }

    fn deliver(&self, event: &ColumnModelEvent) { self.0.signals.get(event.kind).emit(event); }

    fn event_row(&self, iter: &ColumnIter, stored: Rc<ColumnRow>) -> Result<Rc<ColumnRow>, ToolkitError> {
        if self.proxy().is_some_and(|p| p.modify.borrow().is_some()) { self.row_value(iter) } else { Ok(stored) }
    }

    fn forward_inserted(&self, row: RowId, mut path: Rc<TreePath>, value: Rc<ColumnRow>) -> Result<(), ToolkitError> {
        let iter = ColumnIter::at(row);
        if value.sort_on_change && self.is_sorted() {
            self.sort_changed_row(row, true)?;
            path = Rc::new(self.get_path(&iter)?);
        }
        let val = self.event_row(&iter, value)?;
        self.deliver(&ColumnModelEvent::new(ColumnSignalKind::RowInserted, path).row(Some(iter), Some(val)));
        Ok(())
    }

    fn forward_updated(&self, row: RowId, mut path: Rc<TreePath>, value: Rc<ColumnRow>) -> Result<(), ToolkitError> {
        let iter = ColumnIter::at(row);
        if value.sort_on_change && self.is_sorted() {
            if matches!(row, RowId::List(_)) {
                self.deliver(&ColumnModelEvent::new(ColumnSignalKind::RowChanged, path.clone()).row(Some(iter), Some(value.clone())));
            }
            self.sort_changed_row(row, false)?;
            path = Rc::new(self.get_path(&iter)?);
        }
        let val = self.event_row(&iter, value)?;
        self.deliver(&ColumnModelEvent::new(ColumnSignalKind::RowChanged, path).row(Some(iter), Some(val)));
        Ok(())
    }

    fn deliver_reordered(&self, old_positions: &[usize]) {
        let mut ev = ColumnModelEvent::new(ColumnSignalKind::RowsReordered, Rc::new(TreePath::new()));
        ev.old_positions = Some(Rc::from(old_positions));
        self.deliver(&ev);
    }

    fn forward_list(&self, change: &ListChange<ColumnRow>) {
        if matches!(&change.kind, ListChangeKind::Reordered { .. }) && self.0.suppress_sort_reorder.replace(false) { return; }
        let deleted = |row: &ListRowSnapshot<ColumnRow>| -> Result<(), ToolkitError> {
            self.deliver(&ColumnModelEvent::new(ColumnSignalKind::RowDeleted, Rc::new(row.path()?)).row(None, Some(row.value.clone())));
            Ok(())
        };
        let res = match &change.kind {
            ListChangeKind::Inserted(r) => r.path().and_then(|p| self.forward_inserted(RowId::List(r.handle), Rc::new(p), r.value.clone())),
            ListChangeKind::Updated { after, .. } => after.path().and_then(|p| self.forward_updated(RowId::List(after.handle), Rc::new(p), after.value.clone())),
            ListChangeKind::Removed(r) => deleted(r),
            ListChangeKind::Reordered { old_positions, .. } => { self.deliver_reordered(old_positions); Ok(()) }
            ListChangeKind::Moved { from, to, .. } => {
                let mut order: Vec<_> = (0..self.len()).collect();
                let m = order.remove(*from);
                order.insert(*to, m);
                self.deliver_reordered(&order);
                Ok(())
            }
            ListChangeKind::Cleared(rows) => rows.iter().rev().try_for_each(deleted),
        };
        self.record_forward_error(res);
    }

    fn forward_tree(&self, change: &TreeChange<ColumnRow>) {
        if matches!(&change.kind, TreeChangeKind::Reordered { .. }) && self.0.suppress_sort_reorder.replace(false) { return; }
        let res = self.forward_tree_change(change);
        self.record_forward_error(res);
    }

    fn forward_tree_change(&self, change: &TreeChange<ColumnRow>) -> Result<(), ToolkitError> {
        let toggled = match &change.kind {
            TreeChangeKind::Inserted(row) => {
                if let (Some(proxy), Some(child)) = (self.proxy(), row.value.child) {
                    proxy.rows.borrow_mut().insert(child, row.handle);
                    if proxy.building.get() { return Ok(()); }
                }
                self.forward_inserted(RowId::Tree(row.handle), row.path.clone(), row.value.clone())?;
                row.parent.map(|p| (p, Some(row.handle)))
            }
            TreeChangeKind::Updated { after, .. } => {
                self.forward_updated(RowId::Tree(after.handle), after.path.clone(), after.value.clone())?;
                None
            }
            TreeChangeKind::Removed { rows, .. } => {
                let Some(row) = rows.first() else { return Ok(()); };
                self.deliver(&ColumnModelEvent::new(ColumnSignalKind::RowDeleted, row.path.clone()).row(None, Some(row.value.clone())));
                row.parent.map(|p| (p, None))
            }
            TreeChangeKind::Reordered { parent, old_positions, .. } => {
                let iter = parent.map(|r| ColumnIter::at(RowId::Tree(r)));
                let path = iter.map(|i| self.get_path(&i)).transpose()?.unwrap_or_default();
                let value = iter.map(|i| self.row_value(&i)).transpose()?;
                let mut ev = ColumnModelEvent::new(ColumnSignalKind::RowsReordered, Rc::new(path)).row(iter, value);
                ev.old_positions = Some(Rc::from(old_positions.as_slice()));
                self.deliver(&ev);
                None
            }
        };
        let Some((parent, inserted)) = toggled else { return Ok(()); };
        let src = self.tree();
        let Ok(cur) = src.get(parent) else { return Ok(()); };
        let toggle = match inserted {
            Some(ins) => src.validate(ins).is_ok() && src.parent(ins)? == Some(parent) && cur.child_count == 1,
            None => cur.child_count == 0,
        };
        if toggle {
            self.deliver(&ColumnModelEvent::new(ColumnSignalKind::RowHasChildToggled, cur.path)
                .row(Some(ColumnIter::at(RowId::Tree(parent))), Some(cur.value)));
        }
        Ok(())
    }
}

macro_rules! impl_column_model_wrapper {
    ($($Ty:ident),+ $(,)?) => {
        $(
            #[derive(Clone)]
            pub struct $Ty(ColumnModel);
            impl Deref for $Ty {
                type Target = ColumnModel;
                fn deref(&self) -> &Self::Target { &self.0 }
            }
            impl $Ty {
                pub fn model(&self) -> &ColumnModel { &self.0 }
            }
        )+
    };
}

impl_column_model_wrapper!(ColumnListStore, ColumnTreeStore, ColumnModelFilter, ColumnModelSort);

impl ColumnListStore {
    pub fn new(types: &[ColumnType]) -> Result<Self, ToolkitError> { ColumnModel::new(types, false).map(Self) }
    pub fn from_model(model: &ColumnModel) -> Option<Self> {
        (matches!(model.0.source, RowStorage::List(_)) && model.proxy().is_none()).then(|| Self(model.clone()))
    }
    pub fn append(&self) -> Result<ColumnIter, ToolkitError> { self.insert(-1) }
    pub fn prepend(&self) -> Result<ColumnIter, ToolkitError> { self.insert(0) }
    pub fn insert(&self, position: i32) -> Result<ColumnIter, ToolkitError> { self.insert_row(position, &[], false) }
    pub fn insert_with_values(&self, position: i32, values: &[(usize, ColumnValue)]) -> Result<ColumnIter, ToolkitError> {
        self.insert_row(position, values, true)
    }
    pub fn insert_before(&self, sibling: Option<&ColumnIter>) -> Result<ColumnIter, ToolkitError> { self.insert_relative(sibling, false) }
    pub fn insert_after(&self, sibling: Option<&ColumnIter>) -> Result<ColumnIter, ToolkitError> { self.insert_relative(sibling, true) }
    pub fn move_before(&self, iter: &ColumnIter, pos: Option<&ColumnIter>) -> Result<(), ToolkitError> { self.move_relative(iter, pos, false) }
    pub fn move_after(&self, iter: &ColumnIter, pos: Option<&ColumnIter>) -> Result<(), ToolkitError> { self.move_relative(iter, pos, true) }

    fn list_handle(&self, iter: &ColumnIter) -> Result<ListRowHandle, ToolkitError> {
        match self.validate_iter(iter)? {
            RowId::List(r) => Ok(r),
            RowId::Tree(_) => Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        }
    }

    fn insert_row(&self, pos: i32, values: &[(usize, ColumnValue)], populated: bool) -> Result<ColumnIter, ToolkitError> {
        self.freeze();
        let mut row = self.empty_row();
        self.apply_values(&mut row, values)?;
        row.sort_on_change &= populated;
        let src = self.list();
        let idx = usize::try_from(pos).map_or(src.len(), |p| p.min(src.len()));
        let h = src.insert(idx, row).map_err(|e| e.error)?;
        self.finish(ColumnIter::at(RowId::List(h)))
    }

    pub fn remove(&self, iter: &mut ColumnIter) -> Result<bool, ToolkitError> {
        let h = self.list_handle(iter)?;
        let src = self.list();
        let next = src.next_row(h)?;
        src.remove(h)?;
        iter.row = next.filter(|n| src.get(*n).is_ok()).map(RowId::List);
        self.finish(iter.row.is_some())
    }

    pub fn clear(&self) -> Result<(), ToolkitError> {
        let src = self.list();
        while let Some(first) = src.first() { src.remove(first)?; }
        self.finish(())
    }

    pub fn reorder(&self, order: &[usize]) -> Result<(), ToolkitError> {
        self.require_unsorted()?;
        let rev = self.revision();
        self.list().reorder(order)?;
        self.emit_identity_reorder(rev, None)?;
        self.finish(())
    }

    pub fn swap(&self, first: &ColumnIter, second: &ColumnIter) -> Result<(), ToolkitError> {
        self.require_unsorted()?;
        self.list().swap(self.list_handle(first)?, self.list_handle(second)?)?;
        self.finish(())
    }

    fn insert_relative(&self, sibling: Option<&ColumnIter>, after: bool) -> Result<ColumnIter, ToolkitError> {
        self.freeze();
        let sib = sibling.map(|i| self.list_handle(i)).transpose()?;
        let row = self.empty_row();
        let h = (if after { self.list().insert_after(sib, row) } else { self.list().insert_before(sib, row) })
            .map_err(|e| e.error)?;
        self.finish(ColumnIter::at(RowId::List(h)))
    }

    fn move_relative(&self, iter: &ColumnIter, pos: Option<&ColumnIter>, after: bool) -> Result<(), ToolkitError> {
        self.require_unsorted()?;
        let (row, pos, rev) = (self.list_handle(iter)?, pos.map(|i| self.list_handle(i)).transpose()?, self.revision());
        if after { self.list().move_after(row, pos)?; } else { self.list().move_before(row, pos)?; }
        self.emit_identity_reorder(rev, None)?;
        self.finish(())
    }

    /// Exports all rows in current order into an immutable ModelSnapshot stamped with revision.
    pub fn export_snapshot<T, F>(
        &self,
        mut map_row: F,
    ) -> std::sync::Arc<crate::data_models::ModelSnapshot<T>>
    where
        F: FnMut(&[ColumnValue]) -> T,
    {
        let revision = self.revision();
        let rows: Vec<T> = self
            .list()
            .rows()
            .into_iter()
            .map(|row| map_row(row.value.values()))
            .collect();
        std::sync::Arc::new(crate::data_models::ModelSnapshot::with_generation(
            rows, revision,
        ))
    }

    /// Applies an off-thread ModelIndexSnapshot permutation when its source generation still matches.
    /// Returns Ok(false) cleanly if newer model edits superseded the index snapshot.
    pub fn apply_order_snapshot(
        &self,
        order: &crate::data_models::ModelIndexSnapshot,
    ) -> Result<bool, ToolkitError> {
        if order.source_generation() != self.revision() {
            return Ok(false);
        }
        self.reorder(order.indices())?;
        Ok(true)
    }
}

impl ColumnTreeStore {
    pub fn new(types: &[ColumnType]) -> Result<Self, ToolkitError> { ColumnModel::new(types, true).map(Self) }
    pub fn append(&self, parent: Option<&ColumnIter>) -> Result<ColumnIter, ToolkitError> { self.insert(parent, -1) }
    pub fn prepend(&self, parent: Option<&ColumnIter>) -> Result<ColumnIter, ToolkitError> { self.insert(parent, 0) }
    pub fn insert(&self, parent: Option<&ColumnIter>, pos: i32) -> Result<ColumnIter, ToolkitError> { self.insert_row(parent, pos, &[], false) }
    pub fn insert_with_values(&self, parent: Option<&ColumnIter>, pos: i32, values: &[(usize, ColumnValue)]) -> Result<ColumnIter, ToolkitError> {
        self.insert_row(parent, pos, values, true)
    }
    pub fn insert_before(&self, parent: Option<&ColumnIter>, sib: Option<&ColumnIter>) -> Result<ColumnIter, ToolkitError> { self.insert_relative(parent, sib, false) }
    pub fn insert_after(&self, parent: Option<&ColumnIter>, sib: Option<&ColumnIter>) -> Result<ColumnIter, ToolkitError> { self.insert_relative(parent, sib, true) }
    pub fn move_before(&self, iter: &ColumnIter, pos: Option<&ColumnIter>) -> Result<(), ToolkitError> { self.move_relative(iter, pos, false) }
    pub fn move_after(&self, iter: &ColumnIter, pos: Option<&ColumnIter>) -> Result<(), ToolkitError> { self.move_relative(iter, pos, true) }
    pub fn is_ancestor(&self, anc: &ColumnIter, desc: &ColumnIter) -> Result<bool, ToolkitError> {
        self.tree().is_ancestor(self.tree_handle(anc)?, self.tree_handle(desc)?)
    }
    pub fn iter_depth(&self, iter: &ColumnIter) -> Result<usize, ToolkitError> { self.tree().depth(self.tree_handle(iter)?) }
    pub fn clear(&self) -> Result<(), ToolkitError> { self.clear_children(None) }

    fn tree_handle(&self, iter: &ColumnIter) -> Result<TreeRowHandle, ToolkitError> {
        match self.validate_iter(iter)? {
            RowId::Tree(r) => Ok(r),
            RowId::List(_) => Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")),
        }
    }

    fn insert_row(&self, parent: Option<&ColumnIter>, pos: i32, values: &[(usize, ColumnValue)], populated: bool) -> Result<ColumnIter, ToolkitError> {
        self.freeze();
        let p = parent.map(|i| self.tree_handle(i)).transpose()?;
        let mut row = self.empty_row();
        self.apply_values(&mut row, values)?;
        row.sort_on_change &= populated;
        let h = self.tree().insert(p, pos.max(-1), row).map_err(|e| e.error)?;
        self.finish(ColumnIter::at(RowId::Tree(h)))
    }

    pub fn remove(&self, iter: &mut ColumnIter) -> Result<bool, ToolkitError> {
        let h = self.tree_handle(iter)?;
        let src = self.tree();
        let next = src.next(h)?;
        src.remove(h)?;
        iter.row = next.filter(|r| src.validate(*r).is_ok()).map(RowId::Tree);
        self.finish(iter.row.is_some())
    }

    fn clear_children(&self, parent: Option<&ColumnIter>) -> Result<(), ToolkitError> {
        let mut child = ColumnIter::invalid();
        while self.iter_children(&mut child, parent)? {
            self.clear_children(Some(&child))?;
            self.remove(&mut child)?;
        }
        Ok(())
    }

    pub fn reorder(&self, parent: Option<&ColumnIter>, order: &[usize]) -> Result<(), ToolkitError> {
        self.require_unsorted()?;
        let (p_iter, p, rev) = (parent.copied(), parent.map(|i| self.tree_handle(i)).transpose()?, self.revision());
        self.tree().reorder(p, order)?;
        self.emit_identity_reorder(rev, p_iter.as_ref())?;
        self.finish(())
    }

    pub fn swap(&self, first: &ColumnIter, second: &ColumnIter) -> Result<(), ToolkitError> {
        self.require_unsorted()?;
        self.tree().swap(self.tree_handle(first)?, self.tree_handle(second)?)?;
        self.finish(())
    }

    fn insert_relative(&self, parent: Option<&ColumnIter>, sib: Option<&ColumnIter>, after: bool) -> Result<ColumnIter, ToolkitError> {
        self.freeze();
        let (p, s) = (parent.map(|i| self.tree_handle(i)).transpose()?, sib.map(|i| self.tree_handle(i)).transpose()?);
        let row = self.empty_row();
        let h = (if after { self.tree().insert_after(p, s, row) } else { self.tree().insert_before(p, s, row) })
            .map_err(|e| e.error)?;
        self.finish(ColumnIter::at(RowId::Tree(h)))
    }

    fn move_relative(&self, iter: &ColumnIter, pos: Option<&ColumnIter>, after: bool) -> Result<(), ToolkitError> {
        self.require_unsorted()?;
        let (row, in_place, p, rev) = (self.tree_handle(iter)?, pos == Some(iter), pos.map(|i| self.tree_handle(i)).transpose()?, self.revision());
        if after { self.tree().move_after(row, p)?; } else { self.tree().move_before(row, p)?; }
        if !in_place {
            let mut parent = ColumnIter::invalid();
            let parent = self.iter_parent(&mut parent, iter)?.then_some(parent);
            self.emit_identity_reorder(rev, parent.as_ref())?;
        }
        self.finish(())
    }
}

impl ColumnProxy {
    fn child_iter_index(&self, iter: &ColumnIter) -> Result<i32, ToolkitError> {
        Ok(self.child.get_path(iter)?.indices().last().copied().unwrap_or_default())
    }
    fn child_index(&self, row: &ColumnRow) -> Result<i32, ToolkitError> {
        self.child_iter_index(&row.child.ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: invalid iter"))?)
    }
    fn child_rows(&self, parent: Option<&ColumnIter>) -> Result<Vec<ColumnIter>, ToolkitError> {
        let (mut rows, mut iter) = (Vec::new(), ColumnIter::invalid());
        let mut more = self.child.iter_children(&mut iter, parent)?;
        while more { rows.push(iter); more = self.child.iter_next(&mut iter)?; }
        Ok(rows)
    }
    fn visible(&self, iter: &ColumnIter) -> Result<bool, ToolkitError> {
        Ok(match self.visibility.borrow().clone() {
            ColumnVisibility::All => true,
            ColumnVisibility::Column(c) => matches!(self.child.get_value(iter, c)?, ColumnValue::Bool(true)),
            ColumnVisibility::Func(f) => f(&self.child, iter),
        })
    }
    fn mirror_row(&self, iter: &ColumnIter) -> Option<TreeRowHandle> { self.rows.borrow().get(iter).copied() }
    fn lazy(&self) -> bool { self.kind == ColumnProxyKind::Filter }
    fn is_built(&self, parent: &ColumnIter) -> bool { !self.lazy() || self.built.borrow().contains(parent) }
    fn level(&self, parent: Option<&ColumnIter>) -> Option<Option<TreeRowHandle>> {
        if parent == self.virtual_root.as_ref() { return Some(None); }
        self.mirror_row(parent.filter(|p| self.is_built(p))?).map(Some)
    }
}

impl ColumnModel {
    fn new_proxy(child: &ColumnModel, kind: ColumnProxyKind, virtual_root: Option<&TreePath>) -> Result<Self, ToolkitError> {
        let virtual_root = match virtual_root {
            Some(path) => {
                let mut root = ColumnIter::invalid();
                if !child.get_iter(&mut root, path)? { return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid iter")); }
                Some(root)
            }
            None => None,
        };
        let types = (0..child.get_n_columns()).map(|c| child.get_column_type(c)).collect::<Result<Vec<_>, _>>()?;
        let proxy = ColumnProxy {
            kind, child: child.clone(), virtual_root,
            visibility: RefCell::new(ColumnVisibility::All), visibility_set: Cell::new(false),
            modify: RefCell::new(None), rows: RefCell::new(BTreeMap::new()),
            built: RefCell::new(BTreeSet::new()), building: Cell::new(false), observers: RefCell::new(Vec::new()),
        };
        let model = Self::with_storage(&types, true, Some(proxy));
        model.freeze();
        let handlers = ALL_SIGNALS.into_iter().map(|k| {
            let weak = Rc::downgrade(&model.0);
            (k, child.connect(k, move |ev| { if let Some(i) = weak.upgrade() { ColumnModel(i).proxy_observe(ev); } }))
        }).collect();
        if let Some(p) = model.proxy() { *p.observers.borrow_mut() = handlers; }
        model.proxy_insert_children(None, virtual_root.as_ref(), false)?;
        model.finish(())?;
        Ok(model)
    }

    fn proxy_row(&self, proxy: &ColumnProxy, iter: &ColumnIter, sorted: bool) -> Result<ColumnRow, ToolkitError> {
        let cols: Vec<usize> = (0..proxy.child.get_n_columns()).collect();
        Ok(ColumnRow { values: proxy.child.get(iter, &cols)?, sort_on_change: sorted && self.is_sorted(), child: Some(*iter) })
    }

    fn proxy_position(&self, proxy: &ColumnProxy, level: Option<TreeRowHandle>, iter: &ColumnIter) -> Result<i32, ToolkitError> {
        let idx = proxy.child_iter_index(iter)?;
        let before = self.tree().children(level)?.iter().filter(|r| proxy.child_index(&r.value).is_ok_and(|o| o < idx)).count();
        Ok(i32::try_from(before).unwrap_or(-1))
    }

    fn proxy_insert(&self, level: Option<TreeRowHandle>, iter: &ColumnIter, pos: i32, sorted: bool) -> Result<(), ToolkitError> {
        let Some(proxy) = self.proxy() else { return Ok(()); };
        let h = self.tree().insert(level, pos, self.proxy_row(proxy, iter, sorted)?).map_err(|e| e.error)?;
        if self.tree().validate(h).is_err() { return Ok(()); }
        proxy.rows.borrow_mut().insert(*iter, h);
        if proxy.lazy() { Ok(()) } else { self.proxy_insert_children(Some(h), Some(iter), sorted) }
    }

    fn proxy_build_level(&self, parent: &ColumnIter) -> Result<(), ToolkitError> {
        let Some(proxy) = self.proxy() else { return Ok(()); };
        let child = self.proxy_child_iter(parent)?;
        let RowId::Tree(h) = self.validate_iter(parent)? else { return Err(col_err(ErrorKind::ForeignChild, "column store: foreign iter")); };
        if proxy.is_built(&child) || !proxy.child.iter_has_child(&child)? { return Ok(()); }
        proxy.built.borrow_mut().insert(child);
        let prev = proxy.building.replace(true);
        let res = self.proxy_insert_children(Some(h), Some(&child), false);
        proxy.building.set(prev);
        res
    }

    fn proxy_lazy_iter(&self, iter: &mut ColumnIter, path: &TreePath) -> Result<bool, ToolkitError> {
        iter.invalidate();
        let mut cur: Option<ColumnIter> = None;
        for &idx in path.indices() {
            let Ok(idx) = usize::try_from(idx) else { return Ok(false); };
            let mut next = ColumnIter::invalid();
            if !self.iter_nth_child(&mut next, cur.as_ref(), idx)? { return Ok(false); }
            cur = Some(next);
        }
        if let Some(found) = cur { *iter = found; }
        Ok(cur.is_some())
    }

    fn proxy_build_levels_to(&self, proxy: &ColumnProxy, child_iter: &ColumnIter) -> Result<bool, ToolkitError> {
        let (mut ancestors, mut cur, mut reached) = (Vec::new(), *child_iter, proxy.virtual_root.is_none());
        loop {
            let mut p = ColumnIter::invalid();
            if !proxy.child.iter_parent(&mut p, &cur)? { break; }
            if Some(&p) == proxy.virtual_root.as_ref() { reached = true; break; }
            ancestors.push(p);
            cur = p;
        }
        if !reached { return Ok(false); }
        for anc in ancestors.iter().rev() {
            let Some(row) = proxy.mirror_row(anc) else { return Ok(false); };
            self.proxy_build_level(&ColumnIter::at(RowId::Tree(row)))?;
        }
        Ok(true)
    }

    fn proxy_insert_children(&self, level: Option<TreeRowHandle>, parent: Option<&ColumnIter>, sorted: bool) -> Result<(), ToolkitError> {
        let Some(proxy) = self.proxy() else { return Ok(()); };
        for iter in proxy.child_rows(parent)? {
            if proxy.visible(&iter)? { self.proxy_insert(level, &iter, -1, sorted)?; }
        }
        Ok(())
    }

    fn proxy_remove(&self, proxy: &ColumnProxy, row: TreeRowHandle) -> Result<(), ToolkitError> {
        let removed = self.tree().subtree(row)?;
        {
            let (mut rows, mut built) = (proxy.rows.borrow_mut(), proxy.built.borrow_mut());
            for snap in &removed {
                if let Some(c) = snap.value.child { rows.remove(&c); built.remove(&c); }
            }
        }
        self.tree().remove(row).map(drop)
    }

    fn proxy_sync(&self, iter: &ColumnIter, changed: bool) -> Result<bool, ToolkitError> {
        let Some(proxy) = self.proxy() else { return Ok(false); };
        let mut p = ColumnIter::invalid();
        let parent = proxy.child.iter_parent(&mut p, iter)?.then_some(p);
        let Some(level) = proxy.level(parent.as_ref()) else { return Ok(false); };
        match (proxy.mirror_row(iter), proxy.visible(iter)?) {
            (Some(row), true) => {
                if changed {
                    self.tree().set(row, self.proxy_row(proxy, iter, true)?).map_err(|e| e.error)?;
                    if proxy.lazy() && proxy.child.iter_has_child(iter)? { self.proxy_emit_toggled(row)?; }
                }
                Ok(true)
            }
            (Some(row), false) => self.proxy_remove(proxy, row).map(|()| false),
            (None, true) => {
                let pos = self.proxy_position(proxy, level, iter)?;
                self.proxy_insert(level, iter, pos, true)?;
                if let Some(row) = proxy.mirror_row(iter).filter(|_| proxy.lazy()) {
                    if proxy.child.iter_has_child(iter)? { self.proxy_emit_toggled(row)?; }
                }
                Ok(false)
            }
            (None, false) => Ok(false),
        }
    }

    fn proxy_deleted(&self, path: &TreePath) -> Result<(), ToolkitError> {
        let Some(proxy) = self.proxy() else { return Ok(()); };
        let root_lost = proxy.virtual_root.is_some_and(|r| !proxy.child.iter_is_valid(&r));
        let mut parent = None;
        let level = if root_lost { Some(None) } else {
            let mut pp = path.clone();
            pp.up();
            let mut pi = ColumnIter::invalid();
            if pp.depth() == 0 { proxy.level(None) }
            else if proxy.child.get_iter(&mut pi, &pp)? { parent = Some(pi); proxy.level(Some(&pi)) }
            else { None }
        };
        let Some(level) = level else { return Ok(()); };
        for row in self.tree().children(level)? {
            if !row.value.child.is_some_and(|c| proxy.child.iter_is_valid(&c)) {
                self.proxy_remove(proxy, row.handle)?;
            }
        }
        if let Some(p) = parent.filter(|_| proxy.lazy()) {
            if !proxy.child.iter_has_child(&p)? { proxy.built.borrow_mut().remove(&p); }
        }
        Ok(())
    }

    fn proxy_reordered(&self, parent: Option<ColumnIter>) -> Result<(), ToolkitError> {
        let Some(proxy) = self.proxy() else { return Ok(()); };
        let run = match proxy.kind {
            ColumnProxyKind::Filter => None,
            ColumnProxyKind::Sort => {
                let s = self.0.sort.borrow();
                if s.selection.column == ColumnSortColumn::Default && s.default.is_none() { drop(s); self.sort_run()? }
                else { return Ok(()); }
            }
        };
        let Some(level) = proxy.level(parent.as_ref()) else { return Ok(()); };
        let mut rows = self.sort_rows(level)?;
        stable_sort(&mut rows, |l, r| match &run {
            Some(run) => run.compare(l, r),
            None => Ok(proxy.child_index(&l.value)?.cmp(&proxy.child_index(&r.value)?)),
        })?;
        self.commit_sort_level(level, &rows, false, true)
    }

    fn proxy_observe(&self, ev: &ColumnModelEvent) {
        let filter = self.proxy().is_some_and(|p| p.kind == ColumnProxyKind::Filter);
        let res = match (ev.kind, ev.iter) {
            (ColumnSignalKind::RowDeleted, _) => self.proxy_deleted(&ev.path),
            (ColumnSignalKind::RowsReordered, p) => self.proxy_reordered(p),
            (ColumnSignalKind::RowChanged, Some(it)) => self.proxy_sync(&it, true).map(drop),
            (ColumnSignalKind::RowInserted, Some(it)) => self.proxy_sync(&it, false).map(drop),
            (ColumnSignalKind::RowHasChildToggled, Some(it)) if filter => (|| {
                if let Some(p) = self.proxy() {
                    if self.proxy_sync(&it, false)? && !p.built.borrow().contains(&it) {
                        if let Some(r) = p.mirror_row(&it) { self.proxy_emit_toggled(r)?; }
                    }
                }
                Ok(())
            })(),
            _ => Ok(()),
        };
        self.record_forward_error(res);
    }

    fn proxy_emit_toggled(&self, row: TreeRowHandle) -> Result<(), ToolkitError> {
        let iter = ColumnIter::at(RowId::Tree(row));
        self.emit_row(ColumnSignalKind::RowHasChildToggled, &self.get_path(&iter)?, &iter)
    }

    fn proxy_refilter(&self, changed: bool) -> Result<(), ToolkitError> {
        let Some(proxy) = self.proxy() else { return Ok(()); };
        if proxy.virtual_root.is_some_and(|r| !proxy.child.iter_is_valid(&r)) { return Ok(()); }
        let mut pending = proxy.child_rows(proxy.virtual_root.as_ref())?;
        pending.reverse();
        while let Some(iter) = pending.pop() {
            if self.proxy_sync(&iter, changed)? && proxy.is_built(&iter) {
                let mut ch = proxy.child_rows(Some(&iter))?;
                ch.reverse();
                pending.extend(ch);
            }
        }
        self.finish(())
    }

    fn proxy_child_iter(&self, iter: &ColumnIter) -> Result<ColumnIter, ToolkitError> {
        self.stored_row(iter)?.child.ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: proxy model"))
    }

    fn proxy_child_path(&self, path: &TreePath) -> Result<Option<TreePath>, ToolkitError> {
        let Some(proxy) = self.proxy() else { return Ok(None); };
        let mut iter = ColumnIter::invalid();
        if !self.get_iter(&mut iter, path)? { return Ok(None); }
        Ok(Some(proxy.child.get_path(&self.proxy_child_iter(&iter)?)?))
    }

    fn proxy_iter_for_child(&self, iter: &mut ColumnIter, child_iter: &ColumnIter) -> Result<bool, ToolkitError> {
        iter.invalidate();
        let proxy = self.proxy().ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: proxy model"))?;
        if !proxy.child.iter_is_valid(child_iter) { return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid iter")); }
        if proxy.lazy() && !self.proxy_build_levels_to(proxy, child_iter)? { return Ok(false); }
        iter.row = proxy.mirror_row(child_iter).map(RowId::Tree);
        Ok(iter.row.is_some())
    }

    fn proxy_path_for_child(&self, child_path: &TreePath) -> Result<Option<TreePath>, ToolkitError> {
        let proxy = self.proxy().ok_or_else(|| col_err(ErrorKind::InvalidArgument, "column store: proxy model"))?;
        let (mut ci, mut it) = (ColumnIter::invalid(), ColumnIter::invalid());
        if !proxy.child.get_iter(&mut ci, child_path)? || !self.proxy_iter_for_child(&mut it, &ci)? { return Ok(None); }
        Ok(Some(self.get_path(&it)?))
    }
}

macro_rules! impl_column_proxy_common {
    ($Ty:ident, $kind:path) => {
        impl $Ty {
            pub fn from_model(model: &ColumnModel) -> Option<Self> {
                model.proxy().filter(|p| p.kind == $kind).map(|_| Self(model.clone()))
            }
            pub fn get_model(&self) -> ColumnModel { self.0.proxy().expect("proxy").child.clone() }
            pub fn clear_cache(&self) {}
            pub fn convert_child_iter_to_iter(&self, iter: &mut ColumnIter, ci: &ColumnIter) -> Result<bool, ToolkitError> {
                self.0.proxy_iter_for_child(iter, ci)
            }
            pub fn convert_iter_to_child_iter(&self, iter: &ColumnIter) -> Result<ColumnIter, ToolkitError> {
                self.0.proxy_child_iter(iter)
            }
            pub fn convert_child_path_to_path(&self, cp: &TreePath) -> Result<Option<TreePath>, ToolkitError> {
                self.0.proxy_path_for_child(cp)
            }
            pub fn convert_path_to_child_path(&self, p: &TreePath) -> Result<Option<TreePath>, ToolkitError> {
                self.0.proxy_child_path(p)
            }
        }
    };
}

impl_column_proxy_common!(ColumnModelFilter, ColumnProxyKind::Filter);
impl_column_proxy_common!(ColumnModelSort, ColumnProxyKind::Sort);

impl ColumnModelFilter {
    pub fn new(child: &ColumnModel, virtual_root: Option<&TreePath>) -> Result<Self, ToolkitError> {
        ColumnModel::new_proxy(child, ColumnProxyKind::Filter, virtual_root).map(Self)
    }
    fn state(&self) -> &ColumnProxy { self.0.proxy().expect("filter proxy") }
    pub fn virtual_root(&self) -> Option<TreePath> {
        let s = self.state();
        s.child.get_path(&s.virtual_root?).ok()
    }
    pub fn set_visible_func(&self, visible: impl Fn(&ColumnModel, &ColumnIter) -> bool + 'static) -> Result<(), ToolkitError> {
        self.set_visibility(ColumnVisibility::Func(Rc::new(visible)))
    }
    pub fn set_visible_column(&self, column: usize) -> Result<(), ToolkitError> {
        if self.state().child.get_column_type(column)? != ColumnType::Bool {
            return Err(col_err(ErrorKind::InvalidArgument, "column store: type mismatch"));
        }
        self.set_visibility(ColumnVisibility::Column(column))
    }
    fn set_visibility(&self, vis: ColumnVisibility) -> Result<(), ToolkitError> {
        let s = self.state();
        if s.visibility_set.replace(true) { return Err(col_err(ErrorKind::InvalidArgument, "column store: proxy configured")); }
        drop(s.visibility.replace(vis));
        self.0.proxy_refilter(false)
    }
    pub fn set_modify_func(
        &self,
        types: &[ColumnType],
        modify: impl Fn(&ColumnModel, &ColumnIter, usize) -> ColumnValue + 'static,
    ) -> Result<(), ToolkitError> {
        if types.is_empty() { return Err(col_err(ErrorKind::InvalidArgument, "column store: invalid columns")); }
        let s = self.state();
        if s.modify.borrow().is_some() { return Err(col_err(ErrorKind::InvalidArgument, "column store: proxy configured")); }
        self.0.0.schema.borrow_mut().types = types.to_vec();
        *s.modify.borrow_mut() = Some(Rc::new(modify));
        Ok(())
    }
    pub fn refilter(&self) -> Result<(), ToolkitError> { self.0.proxy_refilter(true) }
}

impl ColumnModelSort {
    pub fn new_with_model(child: &ColumnModel) -> Result<Self, ToolkitError> {
        ColumnModel::new_proxy(child, ColumnProxyKind::Sort, None).map(Self)
    }
    pub fn reset_default_sort_func(&self) -> Result<(), ToolkitError> {
        drop(self.0.0.sort.borrow_mut().default.take());
        let was_default = self.get_sort_column_id().column == ColumnSortColumn::Default;
        self.0.0.sort.borrow_mut().selection.column = ColumnSortColumn::Default;
        if was_default { self.0.resort() } else { Ok(()) }
    }
}

#[derive(Clone)]
struct TreeRowDragData { model: ColumnModel, path: Rc<TreePath> }

#[derive(Clone)]
pub struct TreeDragSelectionData { target: SelectionTarget, row: Option<TreeRowDragData> }

impl TreeDragSelectionData {
    pub fn new(target: SelectionTarget) -> Self { Self { target, row: None } }
    pub fn target(&self) -> &SelectionTarget { &self.target }
    pub fn clear(&mut self) { self.row = None; }
}

pub fn tree_set_row_drag_data(selection: &mut TreeDragSelectionData, model: &ColumnModel, path: &TreePath) -> Result<bool, ToolkitError> {
    if selection.target.name() != TREE_MODEL_ROW_TARGET { return Ok(false); }
    selection.row = Some(TreeRowDragData { model: model.clone(), path: Rc::new(path.clone()) });
    Ok(true)
}

pub fn tree_get_row_drag_data(selection: &TreeDragSelectionData) -> Result<Option<(ColumnModel, TreePath)>, ToolkitError> {
    if selection.target.name() != TREE_MODEL_ROW_TARGET { return Ok(None); }
    Ok(selection.row.as_ref().map(|r| (r.model.clone(), TreePath::clone(&r.path))))
}

struct DragCapturedRow { parent: Option<usize>, values: Vec<(usize, ColumnValue)> }

impl ColumnModel {
    pub fn row_draggable(&self, path: &TreePath) -> Result<bool, ToolkitError> {
        match self.proxy() {
            Some(p) => match self.proxy_child_path(path)? { Some(cp) => p.child.row_draggable(&cp), None => Ok(false) },
            None => Ok(true),
        }
    }

    pub fn drag_data_get(&self, path: &TreePath, sel: &mut TreeDragSelectionData) -> Result<bool, ToolkitError> {
        match self.proxy() {
            Some(p) => match self.proxy_child_path(path)? { Some(cp) => p.child.drag_data_get(&cp, sel), None => Ok(false) },
            None => tree_set_row_drag_data(sel, self, path),
        }
    }

    pub fn drag_data_delete(&self, path: &TreePath) -> Result<bool, ToolkitError> {
        if let Some(p) = self.proxy() {
            return match self.proxy_child_path(path)? { Some(cp) => p.child.drag_data_delete(&cp), None => Ok(false) };
        }
        let mut iter = ColumnIter::default();
        if !self.get_iter(&mut iter, path)? { return Ok(false); }
        match &self.0.source {
            RowStorage::List(_) => ColumnListStore(self.clone()).remove(&mut iter)?,
            RowStorage::Tree(_) => ColumnTreeStore(self.clone()).remove(&mut iter)?,
        };
        Ok(true)
    }

    fn drag_drop_position(&self, path: &TreePath) -> Result<Option<(Option<ColumnIter>, i32)>, ToolkitError> {
        let idx = path.indices();
        let Some(&pos) = idx.last() else { return Ok(None); };
        if idx.len() == 1 { return Ok(Some((None, pos))); }
        if matches!(&self.0.source, RowStorage::List(_)) { return Ok(None); }
        let mut parent = ColumnIter::default();
        if !self.get_iter(&mut parent, &TreePath::from_indices(&idx[..idx.len() - 1])?)? { return Ok(None); }
        Ok(Some((Some(parent), pos)))
    }

    pub fn row_drop_possible(&self, path: &TreePath, sel: &TreeDragSelectionData) -> Result<bool, ToolkitError> {
        if self.is_sorted() || self.proxy().is_some() { return Ok(false); }
        let Some((src, src_path)) = tree_get_row_drag_data(sel)? else { return Ok(false); };
        if !self.same_model(&src) { return Ok(false); }
        if matches!(&self.0.source, RowStorage::Tree(_))
            && path.indices().len() > src_path.indices().len()
            && path.indices().starts_with(src_path.indices())
        {
            return Ok(false);
        }
        if let RowStorage::List(rows) = &self.0.source {
            if path.indices().first().is_some_and(|i| usize::try_from(*i).map_or(true, |n| n > rows.len())) {
                return Ok(false);
            }
        }
        Ok(self.drag_drop_position(path)?.is_some())
    }

    fn capture_drag_rows(&self, source: ColumnIter) -> Result<Vec<DragCapturedRow>, ToolkitError> {
        let (cols, mut rows, mut pending) = (self.get_n_columns(), Vec::new(), vec![(None, source)]);
        while let Some((parent, iter)) = pending.pop() {
            let values = (0..cols).map(|c| Ok((c, self.get_value(&iter, c)?))).collect::<Result<_, ToolkitError>>()?;
            let idx = rows.len();
            rows.push(DragCapturedRow { parent, values });
            for ci in (0..self.iter_n_children(Some(&iter))?).rev() {
                let mut child = ColumnIter::default();
                if self.iter_nth_child(&mut child, Some(&iter), ci)? { pending.push((Some(idx), child)); }
            }
        }
        Ok(rows)
    }

    pub fn drag_data_received(&self, path: &TreePath, sel: &TreeDragSelectionData) -> Result<bool, ToolkitError> {
        if !self.row_drop_possible(path, sel)? { return Ok(false); }
        let Some((src, src_path)) = tree_get_row_drag_data(sel)? else { return Ok(false); };
        let mut src_iter = ColumnIter::default();
        if !src.get_iter(&mut src_iter, &src_path)? { return Ok(false); }
        let Some((parent, pos)) = self.drag_drop_position(path)? else { return Ok(false); };
        if !usize::try_from(pos).is_ok_and(|p| p <= self.iter_n_children(parent.as_ref()).unwrap_or(0)) {
            return Ok(false);
        }
        let rows = src.capture_drag_rows(src_iter)?;
        let mut inserted = Vec::with_capacity(rows.len());
        for row in rows {
            let iter = match &self.0.source {
                RowStorage::List(_) => ColumnListStore(self.clone()).insert(pos)?,
                RowStorage::Tree(_) => {
                    let tp = row.parent.map(|i| inserted[i]).or(parent);
                    ColumnTreeStore(self.clone()).insert(tp.as_ref(), if row.parent.is_some() { -1 } else { pos })?
                }
            };
            inserted.push(iter);
            self.set(&iter, &row.values)?;
        }
        Ok(true)
    }
}
