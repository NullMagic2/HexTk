//! Filtered tree proxy over TreeModel with visibility, virtual roots, and lazy levels.

use crate::column_store::{ColumnType, ColumnValue};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::tree_model::{TreeChange, TreeChangeKind, TreeLevelCache, TreeModel, TreeRowHandle, TreeRowSignal, TreeRowSnapshot};
use crate::tree_path::TreePath;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TreeFilterRowHandle { owner: OwnerId, source: TreeRowHandle }
impl TreeFilterRowHandle { pub fn source_handle(self) -> TreeRowHandle { self.source } }

#[derive(Debug)]
pub struct TreeFilterRowSnapshot<T> {
    pub handle: TreeFilterRowHandle,
    pub path: Rc<TreePath>,
    pub parent: Option<TreeFilterRowHandle>,
    pub child_count: usize,
    pub source: TreeRowSnapshot<T>,
}
impl<T> Clone for TreeFilterRowSnapshot<T> {
    fn clone(&self) -> Self {
        Self { handle: self.handle, path: self.path.clone(), parent: self.parent, child_count: self.child_count, source: self.source.clone() }
    }
}

struct Projection<T> {
    owner: OwnerId,
    source_revision: u64,
    virtual_root: Option<TreeRowHandle>,
    root_missing: bool,
    rows: Vec<TreeFilterRowSnapshot<T>>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
    source_index: BTreeMap<TreeRowHandle, usize>,
}

pub struct TreeFilterSnapshot<T> { projection: Rc<Projection<T>> }
impl<T> Clone for TreeFilterSnapshot<T> { fn clone(&self) -> Self { Self { projection: self.projection.clone() } } }

impl<T> TreeFilterSnapshot<T> {
    pub fn virtual_root(&self) -> Option<TreeRowHandle> { self.projection.virtual_root }
    pub fn root_missing(&self) -> bool { self.projection.root_missing }
    pub fn len(&self) -> usize { self.projection.rows.len() }
    pub fn is_empty(&self) -> bool { self.projection.rows.is_empty() }
    pub fn source_revision(&self) -> u64 { self.projection.source_revision }

    fn index(&self, h: TreeFilterRowHandle) -> Result<usize, ToolkitError> {
        if h.owner != self.projection.owner { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::ForeignChild, "tree filter: foreign handle")); }
        self.projection.source_index.get(&h.source).copied().ok_or_else(|| ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree filter: not visible"))
    }
    fn siblings(&self, p: Option<TreeFilterRowHandle>) -> Result<&[usize], ToolkitError> {
        match p { Some(p) => Ok(&self.projection.children[self.index(p)?]), None => Ok(&self.projection.roots) }
    }
    pub fn get(&self, h: TreeFilterRowHandle) -> Result<TreeFilterRowSnapshot<T>, ToolkitError> { Ok(self.projection.rows[self.index(h)?].clone()) }
    pub fn path(&self, h: TreeFilterRowHandle) -> Result<Rc<TreePath>, ToolkitError> { Ok(self.projection.rows[self.index(h)?].path.clone()) }
    pub fn parent(&self, h: TreeFilterRowHandle) -> Result<Option<TreeFilterRowHandle>, ToolkitError> { Ok(self.projection.rows[self.index(h)?].parent) }
    pub fn child_count(&self, p: Option<TreeFilterRowHandle>) -> Result<usize, ToolkitError> { Ok(self.siblings(p)?.len()) }
    pub fn nth_child(&self, p: Option<TreeFilterRowHandle>, i: usize) -> Result<Option<TreeFilterRowHandle>, ToolkitError> {
        Ok(self.siblings(p)?.get(i).map(|i| self.projection.rows[*i].handle))
    }
    pub fn handle_at_path(&self, path: &TreePath) -> Option<TreeFilterRowHandle> {
        let (mut level, mut last) = (self.projection.roots.as_slice(), None);
        for &i in path.indices() {
            let idx = *level.get(usize::try_from(i).ok()?)?;
            last = Some(self.projection.rows[idx].handle);
            level = &self.projection.children[idx];
        }
        last
    }
    pub fn source_to_handle(&self, h: TreeRowHandle) -> Option<TreeFilterRowHandle> {
        self.projection.source_index.get(&h).map(|&i| self.projection.rows[i].handle)
    }
    pub fn path_to_source_path(&self, path: &TreePath) -> Option<Rc<TreePath>> {
        Some(self.projection.rows[self.index(self.handle_at_path(path)?).ok()?].source.path.clone())
    }
    pub fn source_path_to_path(&self, path: &TreePath) -> Option<Rc<TreePath>> {
        self.projection.rows.iter().find(|r| r.source.path.as_ref() == path).map(|r| r.path.clone())
    }
    pub fn export_model_snapshot<U>(&self, mut map: impl FnMut(&T) -> U) -> std::sync::Arc<crate::data_models::ModelSnapshot<U>> {
        let rows: Vec<U> = self.projection.rows.iter().map(|r| map(&r.source.value)).collect();
        std::sync::Arc::new(crate::data_models::ModelSnapshot::with_generation(rows, self.projection.source_revision))
    }
    pub fn visible_top_level_indices(&self) -> crate::data_models::ModelIndexSnapshot {
        let indices: Vec<usize> = self.projection.roots.iter()
            .filter_map(|&i| self.projection.rows[i].source.path.indices().last().copied().and_then(|v| usize::try_from(v).ok()))
            .collect();
        crate::data_models::ModelIndexSnapshot::new(indices, self.projection.source_revision)
    }
}

pub struct TreeFilterChange<T> { pub before: TreeFilterSnapshot<T>, pub after: TreeFilterSnapshot<T> }
impl<T> Clone for TreeFilterChange<T> { fn clone(&self) -> Self { Self { before: self.before.clone(), after: self.after.clone() } } }

type ColumnModify<T> = Rc<dyn Fn(&TreeModelFilter<T>, TreeFilterRowHandle, usize) -> Result<ColumnValue, ToolkitError>>;
struct ModifySource<T> { types: Vec<ColumnType>, modify: ColumnModify<T> }

#[doc(hidden)]
pub struct Inner<T> {
    projection: RefCell<Rc<Projection<T>>>,
    source: TreeModel<T>,
    modify: RefCell<Option<ModifySource<T>>>,
    owner: OwnerId,
    virtual_root: Option<TreeRowHandle>,
    root_missing: Cell<bool>,
    visible_column: Cell<Option<usize>>,
    visible_configured: Cell<bool>,
    modify_locked: Cell<bool>,
    evaluated: Cell<bool>,
    stale: Cell<bool>,
    visible_rows: RefCell<BTreeSet<TreeRowHandle>>,
    levels: RefCell<TreeLevelCache>,
    source_handler: Cell<Option<HandlerId>>,
    predicate_depth: Cell<usize>,
    interrupted: Cell<bool>,
    changed: Signal<TreeFilterChange<T>>,
    row_signals: Signal<TreeRowSignal<TreeFilterRowHandle>>,
}

struct PredicateGuard<'a> { depth: &'a Cell<usize>, interrupted: &'a Cell<bool>, stale: &'a Cell<bool> }
impl Drop for PredicateGuard<'_> {
    fn drop(&mut self) {
        self.depth.set(self.depth.get().saturating_sub(1));
        if std::thread::panicking() { self.interrupted.set(true); self.stale.set(true); }
    }
}
impl<T> Drop for Inner<T> {
    fn drop(&mut self) { if let Some(h) = self.source_handler.take() { self.source.disconnect_changed(h); } }
}

pub struct TreeModelFilter<T> { inner: Rc<Inner<T>> }
impl<T> Clone for TreeModelFilter<T> { fn clone(&self) -> Self { Self { inner: self.inner.clone() } } }
impl<T> crate::handle::RcHandle for TreeModelFilter<T> {
    type Inner = Inner<T>;
    fn as_rc(&self) -> &Rc<Self::Inner> { &self.inner }
    fn from_rc(inner: Rc<Self::Inner>) -> Self { Self { inner } }
}
pub type WeakTreeModelFilter<T> = crate::handle::WeakHandle<TreeModelFilter<T>>;

type RowSignal = TreeRowSignal<TreeFilterRowHandle>;
fn inserted(path: TreePath, row: TreeFilterRowHandle) -> RowSignal { TreeRowSignal::RowInserted { path, row } }
fn changed(path: TreePath, row: TreeFilterRowHandle) -> RowSignal { TreeRowSignal::RowChanged { path, row } }
fn toggled(path: TreePath, row: TreeFilterRowHandle) -> RowSignal { TreeRowSignal::RowHasChildToggled { path, row } }

impl<T: 'static> TreeModelFilter<T> {
    pub fn new_all(source: &TreeModel<T>, virtual_root: Option<TreeRowHandle>) -> Result<Self, ToolkitError> {
        if let Some(root) = virtual_root { source.path(root)?; }
        let owner = OwnerId::new();
        let filter = Self {
            inner: Rc::new(Inner {
                projection: RefCell::new(Rc::new(Projection {
                    owner, source_revision: source.revision(), virtual_root, root_missing: false,
                    rows: Vec::new(), children: Vec::new(), roots: Vec::new(), source_index: BTreeMap::new(),
                })),
                source: source.clone(), modify: RefCell::new(None), owner, virtual_root,
                root_missing: Cell::new(false), visible_column: Cell::new(None), visible_configured: Cell::new(false),
                modify_locked: Cell::new(false), evaluated: Cell::new(false), stale: Cell::new(true),
                visible_rows: RefCell::new(BTreeSet::new()), levels: RefCell::new(TreeLevelCache::default()),
                source_handler: Cell::new(None), predicate_depth: Cell::new(0), interrupted: Cell::new(false),
                changed: Signal::new(), row_signals: Signal::new(),
            }),
        };
        let weak = filter.downgrade();
        let h = source.connect_changed(move |c| { if let Some(f) = weak.upgrade() { f.observe_tree_change(c); } });
        filter.inner.source_handler.set(Some(h));
        Ok(filter)
    }

    fn observe_tree_change(&self, change: &TreeChange<T>) {
        if !self.inner.evaluated.get() { return; }
        let run = |res: Result<(), ToolkitError>| {
            let before = self.inner.projection.borrow().clone();
            if self.commit(before, res).is_err() { self.inner.stale.set(true); }
        };
        let res = match &change.kind {
            TreeChangeKind::Inserted(r) => self.row_inserted(r.handle),
            TreeChangeKind::Updated { after, .. } => self.row_changed(after.handle),
            TreeChangeKind::Removed { rows, .. } => self.row_deleted(rows),
            TreeChangeKind::Reordered { parent, old_positions, .. } => self.rows_reordered(*parent, old_positions),
        };
        run(res);
        if let Some(p) = &change.parent_child_toggled { run(self.row_has_child_toggled(p.handle)); }
    }

    pub fn set_visible_column(&self, column: usize) -> Result<(), ToolkitError> {
        if self.inner.visible_configured.get() { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::AlreadyAttached, "tree filter: already configured")); }
        if column > i32::MAX as usize { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree filter: invalid column")); }
        self.inner.visible_column.set(Some(column));
        self.inner.visible_configured.set(true);
        Ok(())
    }

    pub(crate) fn visible_default(&self, row: &TreeRowSnapshot<T>) -> bool {
        self.inner.source.get(row.handle).is_ok() && self.inner.visible_column.get().is_none()
    }
    pub fn visible(&self, row: &TreeRowSnapshot<T>) -> bool { self.visible_default(row) }

    pub fn set_modify_func(
        &self, types: &[ColumnType],
        modify: impl Fn(&Self, TreeFilterRowHandle, usize) -> Result<ColumnValue, ToolkitError> + 'static,
    ) -> Result<(), ToolkitError> {
        if self.inner.modify_locked.replace(true) {
            return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::AlreadyAttached, "tree filter: already configured"));
        }
        *self.inner.modify.borrow_mut() = Some(ModifySource { types: types.to_vec(), modify: Rc::new(modify) });
        Ok(())
    }

    pub fn get_n_columns(&self) -> Result<usize, ToolkitError> {
        self.inner.modify_locked.set(true);
        self.inner.modify.borrow().as_ref().filter(|s| !s.types.is_empty()).map(|s| s.types.len())
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Model, ErrorKind::NotFound, "tree filter: missing columns"))
    }
    pub fn get_column_type(&self, col: usize) -> Result<ColumnType, ToolkitError> { self.inner.modify_locked.set(true); self.column_type(col) }
    fn column_type(&self, col: usize) -> Result<ColumnType, ToolkitError> {
        let borrow = self.inner.modify.borrow();
        let src = borrow.as_ref().ok_or_else(|| ToolkitError::new(ErrorDomain::Model, ErrorKind::NotFound, "tree filter: missing columns"))?;
        src.types.get(col).cloned().ok_or_else(|| ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree filter: invalid column"))
    }
    fn checked_value(&self, col: usize, val: Result<ColumnValue, ToolkitError>) -> Result<ColumnValue, ToolkitError> {
        let val = val?;
        if !self.column_type(col)?.accepts(&val) { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree filter: wrong column type")); }
        Ok(val)
    }
    pub(crate) fn modify_default(&self, handle: TreeFilterRowHandle, col: usize) -> Result<ColumnValue, ToolkitError> {
        self.column_type(col)?;
        self.get(handle)?;
        let modify = self.inner.modify.borrow().as_ref().map(|s| s.modify.clone())
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Model, ErrorKind::NotFound, "tree filter: missing columns"))?;
        self.checked_value(col, modify(self, handle, col))
    }
    pub fn get_value(&self, handle: TreeFilterRowHandle, col: usize) -> Result<ColumnValue, ToolkitError> {
        self.get(handle)?;
        self.column_type(col)?;
        let v = self.modify_default(handle, col);
        self.checked_value(col, v)
    }

    pub fn same_filter(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub fn downgrade(&self) -> WeakTreeModelFilter<T> { crate::handle::RcHandle::downgrade(self) }
    pub fn source(&self) -> &TreeModel<T> { &self.inner.source }
    pub fn virtual_root(&self) -> Option<TreeRowHandle> { self.inner.virtual_root }
    pub fn is_current(&self) -> bool {
        !self.inner.stale.get() && !self.inner.interrupted.get() && self.inner.projection.borrow().source_revision == self.inner.source.revision()
    }
    pub fn is_interrupted(&self) -> bool { self.inner.interrupted.get() }

    fn admit_projection(&self) -> Result<(), ToolkitError> {
        if self.inner.predicate_depth.get() > 0 { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Busy, "tree filter: reentrant")); }
        if self.inner.interrupted.get() { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree filter: interrupted")); }
        Ok(())
    }

    fn evaluate_row(&self, row: &TreeRowSnapshot<T>) -> Result<bool, ToolkitError> {
        self.inner.predicate_depth.set(self.inner.predicate_depth.get() + 1);
        let guard = PredicateGuard { depth: &self.inner.predicate_depth, interrupted: &self.inner.interrupted, stale: &self.inner.stale };
        let vis = self.visible(row);
        drop(guard);
        if !self.inner.source.get(row.handle).is_ok_and(|c| Rc::ptr_eq(&c.value, &row.value)) {
            self.inner.interrupted.set(true);
            self.inner.stale.set(true);
        }
        if self.inner.interrupted.get() { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree filter: interrupted")); }
        Ok(vis)
    }

    pub fn snapshot(&self) -> Result<TreeFilterSnapshot<T>, ToolkitError> {
        self.admit_projection()?;
        if !self.inner.evaluated.get() { self.evaluate()?; }
        self.build_level(self.inner.virtual_root)?;
        Ok(TreeFilterSnapshot { projection: self.current_projection()? })
    }
    pub fn export_model_snapshot<U>(&self, map: impl FnMut(&T) -> U) -> Result<std::sync::Arc<crate::data_models::ModelSnapshot<U>>, ToolkitError> {
        Ok(self.snapshot()?.export_model_snapshot(map))
    }
    pub fn swap_snapshot(&self, next: TreeFilterSnapshot<T>) -> Result<bool, ToolkitError> {
        self.admit_projection()?;
        if next.projection.owner != self.inner.owner { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::ForeignChild, "tree filter: foreign snapshot")); }
        if next.projection.source_revision != self.inner.source.revision() { return Ok(false); }
        let before = TreeFilterSnapshot { projection: std::mem::replace(&mut *self.inner.projection.borrow_mut(), next.projection.clone()) };
        self.inner.evaluated.set(true);
        self.inner.stale.set(false);
        self.inner.changed.emit(&TreeFilterChange { before, after: next });
        Ok(true)
    }

    pub fn get(&self, handle: TreeFilterRowHandle) -> Result<TreeFilterRowSnapshot<T>, ToolkitError> {
        let snap = self.snapshot()?;
        if handle.owner != self.inner.owner { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::ForeignChild, "tree filter: foreign handle")); }
        self.inner.source.validate(handle.source)?;
        let row = snap.get(handle)?;
        self.build_level(row.source.parent)?;
        Ok(row)
    }
    fn level_snapshot(&self, parent: Option<TreeFilterRowHandle>) -> Result<TreeFilterSnapshot<T>, ToolkitError> {
        let snap = self.snapshot()?;
        if let Some(p) = parent { self.get(p)?; self.build_level(Some(p.source))?; }
        Ok(snap)
    }
    pub fn child_count(&self, p: Option<TreeFilterRowHandle>) -> Result<usize, ToolkitError> { self.level_snapshot(p)?.child_count(p) }
    pub fn nth_child(&self, p: Option<TreeFilterRowHandle>, i: usize) -> Result<Option<TreeFilterRowHandle>, ToolkitError> { self.level_snapshot(p)?.nth_child(p, i) }
    pub fn handle_at_path(&self, path: &TreePath) -> Result<Option<TreeFilterRowHandle>, ToolkitError> {
        let h = self.snapshot()?.handle_at_path(path);
        if let Some(h) = h { self.get(h)?; }
        Ok(h)
    }
    pub fn source_to_handle(&self, handle: TreeRowHandle) -> Result<Option<TreeFilterRowHandle>, ToolkitError> {
        let snap = self.snapshot()?;
        self.inner.source.validate(handle)?;
        let m = snap.source_to_handle(handle);
        if let Some(m) = m { self.get(m)?; }
        Ok(m)
    }
    pub fn to_source_handle(&self, h: TreeFilterRowHandle) -> Result<TreeRowHandle, ToolkitError> { Ok(self.get(h)?.source.handle) }
    pub fn source_path_to_path(&self, path: &TreePath) -> Result<Option<Rc<TreePath>>, ToolkitError> {
        let h = self.inner.source.resolve_path(path)?;
        self.source_to_handle(h)?.map(|h| Ok(self.get(h)?.path)).transpose()
    }
    pub fn path_to_source_path(&self, path: &TreePath) -> Result<Option<Rc<TreePath>>, ToolkitError> {
        self.handle_at_path(path)?.map(|h| Ok(self.get(h)?.source.path)).transpose()
    }
    pub fn ref_node(&self, h: TreeFilterRowHandle) -> Result<(), ToolkitError> {
        let r = self.get(h)?;
        self.inner.levels.borrow_mut().reference(r.source.parent, h.source);
        Ok(())
    }
    pub fn unref_node(&self, h: TreeFilterRowHandle) -> Result<(), ToolkitError> {
        let r = self.get(h)?;
        if self.inner.levels.borrow_mut().unreference(r.source.parent, h.source) { Ok(()) }
        else { Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree filter: not referenced")) }
    }
    pub fn clear_cache(&self) {
        let (root, src) = (self.inner.virtual_root, &self.inner.source);
        self.inner.levels.borrow_mut().release(src, |lv, r| {
            let l = src.parent(r).ok().flatten();
            Some(r) == root || l == root || lv.row_refs(l, r) > 0
        });
    }

    pub fn refilter(&self) -> Result<(), ToolkitError> {
        if self.inner.predicate_depth.get() > 0 { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Busy, "tree filter: reentrant")); }
        self.inner.interrupted.set(false);
        let before = self.inner.projection.borrow().clone();
        self.inner.evaluated.set(true);
        let res = if self.inner.root_missing.get() { Ok(()) } else { self.refilter_level(self.inner.virtual_root) };
        self.commit(before, res)
    }
    fn refilter_level(&self, parent: Option<TreeRowHandle>) -> Result<(), ToolkitError> {
        for r in self.inner.source.children(parent)?.into_iter().map(|r| r.handle) {
            if self.inner.source.validate(r).is_err() { continue; }
            self.row_changed(r)?;
            self.refilter_level(Some(r))?;
        }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_changed(&TreeFilterChange<T>) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_row_signal(&TreeRowSignal<TreeFilterRowHandle>) => [inner.row_signals];
        pub disconnect disconnect_row_signal => [inner.row_signals];
    }

    fn commit(&self, before: Rc<Projection<T>>, res: Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        res?;
        let after = self.current_projection()?;
        if !Rc::ptr_eq(&before, &after) {
            self.inner.changed.emit(&TreeFilterChange { before: TreeFilterSnapshot { projection: before }, after: TreeFilterSnapshot { projection: after } });
        }
        Ok(())
    }

    fn evaluate(&self) -> Result<(), ToolkitError> {
        self.inner.evaluated.set(true);
        let root = self.inner.virtual_root;
        if root.is_some_and(|r| self.inner.source.validate(r).is_err()) { self.inner.root_missing.set(true); return Ok(()); }
        let mut pending = vec![root];
        while let Some(p) = pending.pop() {
            for r in self.inner.source.children(p)? {
                let v = self.evaluate_row(&r)?;
                self.set_visible(r.handle, v);
                pending.push(Some(r.handle));
            }
        }
        Ok(())
    }

    fn current_projection(&self) -> Result<Rc<Projection<T>>, ToolkitError> {
        if self.is_current() { return Ok(self.inner.projection.borrow().clone()); }
        let proj = Rc::new(self.build_projection()?);
        *self.inner.projection.borrow_mut() = proj.clone();
        self.inner.stale.set(false);
        Ok(proj)
    }

    fn set_visible(&self, row: TreeRowHandle, vis: bool) {
        let mut rows = self.inner.visible_rows.borrow_mut();
        if if vis { rows.insert(row) } else { rows.remove(&row) } { self.inner.stale.set(true); }
    }
    fn is_visible_row(&self, row: TreeRowHandle) -> bool { self.inner.visible_rows.borrow().contains(&row) }
    fn is_built(&self, lv: Option<TreeRowHandle>) -> bool { self.inner.levels.borrow().is_built(lv) }
    fn level_refs(&self, lv: Option<TreeRowHandle>) -> usize { self.inner.levels.borrow().level_refs(lv) }
    fn row_refs(&self, lv: Option<TreeRowHandle>, r: TreeRowHandle) -> usize { self.inner.levels.borrow().row_refs(lv, r) }
    fn build_level(&self, lv: Option<TreeRowHandle>) -> Result<(), ToolkitError> {
        if self.inner.root_missing.get() || self.is_built(lv) { return Ok(()); }
        if let Some(r) = lv.filter(|r| Some(*r) != self.inner.virtual_root) { self.build_level(self.inner.source.parent(r)?)?; }
        self.inner.levels.borrow_mut().build(lv);
        Ok(())
    }
    fn proxy_handle(&self, source: TreeRowHandle) -> TreeFilterRowHandle { TreeFilterRowHandle { owner: self.inner.owner, source } }
    fn ancestors_below_root(&self, row: TreeRowHandle) -> Result<Vec<TreeRowHandle>, ToolkitError> {
        let mut anc = self.inner.source.ancestors(row)?;
        if let Some(root) = self.inner.virtual_root { anc.truncate(anc.iter().position(|a| *a == root).unwrap_or(0)); }
        anc.reverse();
        Ok(anc)
    }
    fn under_root(&self, row: TreeRowHandle) -> bool {
        match self.inner.virtual_root { Some(r) => self.inner.source.is_ancestor(r, row).unwrap_or(false), None => self.inner.source.validate(row).is_ok() }
    }
    fn in_target(&self, row: TreeRowHandle) -> bool {
        if self.inner.root_missing.get() || !self.under_root(row) { return false; }
        let Ok(anc) = self.ancestors_below_root(row) else { return false; };
        let rows = self.inner.visible_rows.borrow();
        rows.contains(&row) && anc.iter().all(|a| rows.contains(a))
    }
    fn visible_count(&self, lv: Option<TreeRowHandle>) -> Result<usize, ToolkitError> {
        let rows = self.inner.visible_rows.borrow();
        Ok(self.inner.source.children(lv)?.iter().filter(|r| rows.contains(&r.handle)).count())
    }
    fn visible_before(&self, lv: Option<TreeRowHandle>, count: usize) -> Result<i32, ToolkitError> {
        let rows = self.inner.visible_rows.borrow();
        Ok(self.inner.source.children(lv)?.iter().take(count).filter(|r| rows.contains(&r.handle)).count() as i32)
    }
    fn proxy_path(&self, row: TreeRowHandle) -> Result<TreePath, ToolkitError> {
        let mut chain = self.ancestors_below_root(row)?;
        chain.push(row);
        let mut idx = Vec::with_capacity(chain.len());
        for r in chain {
            let lv = self.inner.source.parent(r)?;
            let i = usize::try_from(self.inner.source.path(r)?.indices().last().copied().unwrap_or(0)).unwrap_or(0);
            idx.push(self.visible_before(lv, i)?);
        }
        TreePath::from_indices(&idx)
    }
    fn level_path(&self, lv: Option<TreeRowHandle>) -> Result<TreePath, ToolkitError> {
        match lv.filter(|r| Some(*r) != self.inner.virtual_root) { Some(r) => self.proxy_path(r), None => Ok(TreePath::new()) }
    }
    fn emit(&self, sig: RowSignal) { self.inner.row_signals.emit(&sig); }
    fn emit_row(&self, row: TreeRowHandle, sig: fn(TreePath, TreeFilterRowHandle) -> RowSignal) {
        if let Ok(path) = self.proxy_path(row) { self.emit(sig(path, self.proxy_handle(row))); }
    }

    fn build_root(&self, emit: bool) -> Result<bool, ToolkitError> {
        let root = self.inner.virtual_root;
        self.inner.levels.borrow_mut().build(root);
        let mut any = false;
        for r in self.inner.source.children(root)? {
            let vis = self.evaluate_row(&r)?;
            self.set_visible(r.handle, vis);
            if !vis { continue; }
            any = true;
            if emit {
                self.emit_row(r.handle, inserted);
                if r.child_count > 0 { self.update_children(r.handle, root)?; }
            }
        }
        Ok(any)
    }

    fn update_children(&self, row: TreeRowHandle, lv: Option<TreeRowHandle>) -> Result<(), ToolkitError> {
        if !self.is_visible_row(row) { return Ok(()); }
        let parent_ref = match lv.filter(|r| Some(*r) != self.inner.virtual_root) {
            Some(p) => self.level_refs(self.inner.source.parent(p)?) > 0,
            None => true,
        };
        if parent_ref && self.inner.source.child_count(Some(row))? > 0 { self.emit_row(row, toggled); }
        Ok(())
    }

    fn emit_row_inserted_for(&self, row: TreeRowHandle) -> Result<(), ToolkitError> {
        let root = self.inner.virtual_root;
        let emitted = !self.is_built(root) && self.build_root(true)?;
        let lv = self.inner.source.parent(row)?;
        if !self.is_built(lv) || !self.in_target(row) { return Ok(()); }
        let top = lv == root;
        if !emitted && (top || self.level_refs(lv) > 0) { self.emit_row(row, inserted); }
        if let Some(p) = lv.filter(|_| !top) {
            if self.row_refs(self.inner.source.parent(p)?, p) > 0 && self.visible_count(lv)? == 1 { self.emit_row(p, toggled); }
        }
        if !emitted && self.inner.source.child_count(Some(row))? > 0 { self.update_children(row, lv)?; }
        Ok(())
    }

    fn remove_elt(&self, row: TreeRowHandle, lv: Option<TreeRowHandle>) -> Result<(), ToolkitError> {
        let path = (lv == self.inner.virtual_root || self.level_refs(lv) > 0).then(|| self.proxy_path(row)).transpose()?;
        self.set_visible(row, false);
        let sub = self.inner.source.subtree(row)?;
        { let mut levels = self.inner.levels.borrow_mut(); for d in &sub { levels.forget(d.parent, d.handle); } }
        self.finish_removal(lv, path)
    }

    fn finish_removal(&self, lv: Option<TreeRowHandle>, path: Option<TreePath>) -> Result<(), ToolkitError> {
        let parent = lv.filter(|r| Some(*r) != self.inner.virtual_root);
        let emit_toggled = parent.is_some_and(|p| self.is_visible_row(p)) && self.visible_count(lv)? == 0;
        if let Some(path) = path { self.emit(TreeRowSignal::RowDeleted { path }); }
        if let Some(p) = parent.filter(|_| emit_toggled) {
            if self.row_refs(self.inner.source.parent(p)?, p) > 0 { self.emit_row(p, toggled); }
        }
        Ok(())
    }

    fn check_ancestors(&self, row: TreeRowHandle) -> Result<(), ToolkitError> {
        if !self.is_built(self.inner.virtual_root) { return Ok(()); }
        for anc in self.ancestors_below_root(row)? {
            let snap = self.inner.source.get(anc)?;
            match (self.is_visible_row(anc), self.evaluate_row(&snap)?) {
                (false, false) => return Ok(()),
                (false, true) => { self.set_visible(anc, true); return self.emit_row_inserted_for(anc); }
                (true, false) => return self.remove_elt(anc, snap.parent),
                (true, true) => {}
            }
            if !self.is_built(Some(anc)) { break; }
        }
        Ok(())
    }

    fn row_changed(&self, row: TreeRowHandle) -> Result<(), ToolkitError> {
        if self.inner.root_missing.get() || !self.under_root(row) { return Ok(()); }
        let snap = self.inner.source.get(row)?;
        let (req, lv) = (self.evaluate_row(&snap)?, snap.parent);
        match (self.is_built(lv) && self.is_visible_row(row), req) {
            (false, false) => self.set_visible(row, false),
            (true, false) => self.remove_elt(row, lv)?,
            (true, true) => if self.in_target(row) {
                if self.level_refs(lv) > 0 { self.emit_row(row, changed); }
                if snap.child_count > 0 { self.update_children(row, lv)?; }
            },
            (false, true) => {
                self.set_visible(row, true);
                if self.is_built(self.inner.virtual_root) { self.emit_row_inserted_for(row)?; } else { self.build_root(true)?; }
            }
        }
        self.check_ancestors(row)
    }

    fn row_inserted(&self, row: TreeRowHandle) -> Result<(), ToolkitError> {
        if self.inner.root_missing.get() || !self.under_root(row) { return Ok(()); }
        let snap = self.inner.source.get(row)?;
        let vis = self.evaluate_row(&snap)?;
        self.set_visible(row, vis);
        let root = self.inner.virtual_root;
        let emit = if self.is_built(root) { vis && self.is_built(snap.parent) }
            else if root.is_some() || vis { self.inner.levels.borrow_mut().build(root); vis && self.visible_count(root)? > 0 }
            else { false };
        self.check_ancestors(row)?;
        if emit { self.emit_row_inserted_for(row)?; }
        Ok(())
    }

    fn row_has_child_toggled(&self, row: TreeRowHandle) -> Result<(), ToolkitError> {
        if self.inner.root_missing.get() { return Ok(()); }
        let root = self.inner.virtual_root;
        if Some(row) == root { if !self.is_built(root) { self.build_root(true)?; } return Ok(()); }
        if !self.under_root(row) { return Ok(()); }
        let snap = self.inner.source.get(row)?;
        if !self.is_built(snap.parent) { return Ok(()); }
        match (self.is_visible_row(row), self.evaluate_row(&snap)?) {
            (false, false) => return Ok(()),
            (true, false) => return self.remove_elt(row, snap.parent),
            (false, true) => { self.set_visible(row, true); if self.in_target(row) { self.emit_row(row, inserted); } }
            (true, true) => {}
        }
        if self.row_refs(snap.parent, row) > 0 && snap.child_count > 0 { self.build_level(Some(row))?; }
        if self.in_target(row) { self.emit_row(row, toggled); }
        Ok(())
    }

    fn row_deleted(&self, rows: &[TreeRowSnapshot<T>]) -> Result<(), ToolkitError> {
        let Some(removed) = rows.first() else { return Ok(()); };
        let root = self.inner.virtual_root;
        if root.is_some_and(|r| rows.iter().any(|row| row.handle == r)) { return self.virtual_root_deleted(rows); }
        let lv = removed.parent;
        let in_proxy = !self.inner.root_missing.get() && self.is_built(lv) && self.is_visible_row(removed.handle)
            && (lv == root || lv.is_some_and(|p| self.in_target(p)));
        let path = if in_proxy && (lv == root || self.level_refs(lv) > 0) {
            let i = usize::try_from(removed.path.indices().last().copied().unwrap_or(0)).unwrap_or(0);
            let mut p = self.level_path(lv)?;
            p.append_index(self.visible_before(lv, i)?)?;
            Some(p)
        } else { None };
        {
            let mut levels = self.inner.levels.borrow_mut();
            let mut vis = self.inner.visible_rows.borrow_mut();
            for r in rows { levels.forget(r.parent, r.handle); if vis.remove(&r.handle) { self.inner.stale.set(true); } }
        }
        if in_proxy { self.finish_removal(lv, path)?; }
        Ok(())
    }

    fn virtual_root_deleted(&self, rows: &[TreeRowSnapshot<T>]) -> Result<(), ToolkitError> {
        let root = self.inner.virtual_root;
        let visible = if self.is_built(root) { rows.iter().filter(|r| r.parent == root && self.is_visible_row(r.handle)).count() } else { 0 };
        self.inner.root_missing.set(true);
        self.inner.levels.borrow_mut().clear();
        self.inner.visible_rows.borrow_mut().clear();
        self.inner.stale.set(true);
        let first = TreePath::new_first();
        for _ in 0..visible { self.emit(TreeRowSignal::RowDeleted { path: first.clone() }); }
        Ok(())
    }

    fn rows_reordered(&self, parent: Option<TreeRowHandle>, old_positions: &[usize]) -> Result<(), ToolkitError> {
        let root = self.inner.virtual_root;
        if self.inner.root_missing.get() || !self.is_built(parent) || parent.is_some_and(|r| Some(r) != root && !self.in_target(r)) {
            return Ok(());
        }
        let current: Vec<_> = self.inner.source.children(parent)?.into_iter().map(|r| r.handle).collect();
        let mut previous = vec![None; current.len()];
        for (new, &old) in old_positions.iter().enumerate() {
            if let (Some(slot), Some(&row)) = (previous.get_mut(old), current.get(new)) { *slot = Some(row); }
        }
        let order: Vec<usize> = {
            let rows = self.inner.visible_rows.borrow();
            let prev: Vec<_> = previous.into_iter().flatten().filter(|r| rows.contains(r)).collect();
            current.iter().filter(|r| rows.contains(r)).filter_map(|r| prev.iter().position(|o| o == r)).collect()
        };
        if order.is_empty() { return Ok(()); }
        let path = self.level_path(parent)?;
        let parent = parent.filter(|r| Some(*r) != root).map(|r| self.proxy_handle(r));
        self.emit(TreeRowSignal::RowsReordered { path, parent, old_positions: order });
        Ok(())
    }

    fn build_projection(&self) -> Result<Projection<T>, ToolkitError> {
        let root_missing = self.inner.root_missing.get();
        let mut proj = Projection {
            owner: self.inner.owner, source_revision: self.inner.source.revision(), virtual_root: self.inner.virtual_root,
            root_missing, rows: Vec::new(), children: Vec::new(), roots: Vec::new(), source_index: BTreeMap::new(),
        };
        if !root_missing { self.project_level(&mut proj, self.inner.virtual_root, None, &[])?; }
        Ok(proj)
    }

    fn project_level(&self, proj: &mut Projection<T>, src_parent: Option<TreeRowHandle>, parent: Option<usize>, prefix: &[i32]) -> Result<(), ToolkitError> {
        for source in self.inner.source.children(src_parent)? {
            if !self.is_visible_row(source.handle) { continue; }
            let index = proj.rows.len();
            let siblings = match parent { Some(p) => &mut proj.children[p], None => &mut proj.roots };
            let mut indices = prefix.to_vec();
            indices.push(siblings.len() as i32);
            siblings.push(index);
            let parent_handle = parent.map(|p| { proj.rows[p].child_count += 1; proj.rows[p].handle });
            let handle = self.proxy_handle(source.handle);
            proj.rows.push(TreeFilterRowSnapshot { handle, path: Rc::new(TreePath::from_indices(&indices)?), parent: parent_handle, child_count: 0, source });
            proj.children.push(Vec::new());
            proj.source_index.insert(handle.source, index);
            self.project_level(proj, Some(handle.source), Some(index), &indices)?;
        }
        Ok(())
    }
}
