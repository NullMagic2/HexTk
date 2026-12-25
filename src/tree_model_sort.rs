//! Hierarchical sibling-sort proxy over TreeModel with immutable snapshots and lazy levels.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::tree_model::{TreeChange, TreeChangeKind, TreeLevelCache, TreeModel, TreeRowHandle, TreeRowSignal, TreeRowSnapshot};
use crate::tree_path::TreePath;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TreeSortOrder { #[default] Ascending, Descending }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TreeSortSelection { Default, Explicit }

type Compare<T> = Rc<dyn Fn(&TreeRowSnapshot<T>, &TreeRowSnapshot<T>) -> Ordering>;

pub enum TreeSortPolicy<T> {
    SourceOrder(TreeSortOrder),
    Compared { order: TreeSortOrder, compare: Compare<T> },
}
impl<T> Clone for TreeSortPolicy<T> {
    fn clone(&self) -> Self {
        match self {
            Self::SourceOrder(o) => Self::SourceOrder(*o),
            Self::Compared { order, compare } => Self::Compared { order: *order, compare: compare.clone() },
        }
    }
}
impl<T> Default for TreeSortPolicy<T> { fn default() -> Self { Self::SourceOrder(TreeSortOrder::Ascending) } }
impl<T> TreeSortPolicy<T> {
    pub fn order(&self) -> TreeSortOrder { match self { Self::SourceOrder(o) | Self::Compared { order: o, .. } => *o } }
    fn with_order(&self, order: TreeSortOrder) -> Self {
        match self { Self::SourceOrder(_) => Self::SourceOrder(order), Self::Compared { compare, .. } => Self::Compared { order, compare: compare.clone() } }
    }
    fn same_policy(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::SourceOrder(a), Self::SourceOrder(b)) => a == b,
            (Self::Compared { order: a, compare: l }, Self::Compared { order: b, compare: r }) => a == b && Rc::ptr_eq(l, r),
            _ => false,
        }
    }
    fn sort(&self, rows: &mut [TreeRowSnapshot<T>]) {
        match self {
            Self::SourceOrder(TreeSortOrder::Ascending) => {}
            Self::SourceOrder(TreeSortOrder::Descending) => rows.reverse(),
            Self::Compared { order, compare } => rows.sort_by(|l, r| {
                let ord = compare(l, r);
                if *order == TreeSortOrder::Descending { ord.reverse() } else { ord }
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TreeSortRowHandle { owner: OwnerId, source: TreeRowHandle }

pub struct TreeSortRowSnapshot<T> {
    pub handle: TreeSortRowHandle,
    pub path: Rc<TreePath>,
    pub source: TreeRowSnapshot<T>,
    pub parent: Option<TreeSortRowHandle>,
}
impl<T> Clone for TreeSortRowSnapshot<T> {
    fn clone(&self) -> Self { Self { handle: self.handle, path: self.path.clone(), source: self.source.clone(), parent: self.parent } }
}

pub struct TreeSortSnapshot<T> {
    owner: OwnerId,
    source_revision: u64,
    rows: Vec<TreeSortRowSnapshot<T>>,
    indices: BTreeMap<TreeRowHandle, usize>,
    levels: BTreeMap<Option<TreeRowHandle>, Vec<TreeRowHandle>>,
}
impl<T> TreeSortSnapshot<T> {
    fn index(&self, h: TreeSortRowHandle) -> Result<usize, ToolkitError> {
        if h.owner != self.owner { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::ForeignChild, "tree sort: foreign handle")); }
        self.indices.get(&h.source).copied().ok_or_else(|| ToolkitError::new(ErrorDomain::Model, ErrorKind::Stale, "tree sort: stale handle"))
    }
    pub fn get(&self, h: TreeSortRowHandle) -> Result<TreeSortRowSnapshot<T>, ToolkitError> { Ok(self.rows[self.index(h)?].clone()) }
    pub fn resolve_path(&self, path: &TreePath) -> Result<TreeSortRowHandle, ToolkitError> {
        let inv = || ToolkitError::new(ErrorDomain::Model, ErrorKind::Io, "tree sort: invalid path");
        let mut parent = None;
        for &i in path.indices() {
            let level = self.levels.get(&parent).ok_or_else(inv)?;
            parent = Some(*level.get(usize::try_from(i).map_err(|_| inv())?).ok_or_else(inv)?);
        }
        Ok(TreeSortRowHandle { owner: self.owner, source: parent.ok_or_else(inv)? })
    }
    pub fn source_revision(&self) -> u64 { self.source_revision }
    pub fn len(&self) -> usize { self.rows.len() }
    pub fn is_empty(&self) -> bool { self.rows.is_empty() }
    pub fn export_model_snapshot<U>(&self, mut map: impl FnMut(&T) -> U) -> std::sync::Arc<crate::data_models::ModelSnapshot<U>> {
        let rows: Vec<U> = self.rows.iter().map(|r| map(&r.source.value)).collect();
        std::sync::Arc::new(crate::data_models::ModelSnapshot::with_generation(rows, self.source_revision))
    }
}

pub struct TreeSortChange<T> { pub policy_changed: bool, pub before: Rc<TreeSortSnapshot<T>>, pub after: Rc<TreeSortSnapshot<T>> }

struct State<T> {
    dirty: bool,
    busy: bool,
    policy: TreeSortPolicy<T>,
    default_policy: TreeSortPolicy<T>,
    selection: TreeSortSelection,
    image: Rc<TreeSortSnapshot<T>>,
}

#[doc(hidden)]
pub struct Inner<T> {
    owner: OwnerId,
    source: TreeModel<T>,
    source_handler: Cell<Option<HandlerId>>,
    state: RefCell<State<T>>,
    levels: RefCell<TreeLevelCache>,
    changed: Signal<TreeSortChange<T>>,
    row_signals: Signal<TreeRowSignal<TreeSortRowHandle>>,
    notify: Signal<&'static str>,
}
impl<T> Drop for Inner<T> {
    fn drop(&mut self) { if let Some(h) = self.source_handler.take() { self.source.disconnect_changed(h); } }
}

pub struct TreeModelSort<T> { inner: Rc<Inner<T>> }
impl<T> Clone for TreeModelSort<T> { fn clone(&self) -> Self { Self { inner: self.inner.clone() } } }
impl<T> crate::handle::RcHandle for TreeModelSort<T> {
    type Inner = Inner<T>;
    fn as_rc(&self) -> &Rc<Self::Inner> { &self.inner }
    fn from_rc(inner: Rc<Self::Inner>) -> Self { Self { inner } }
}
pub type WeakTreeModelSort<T> = crate::handle::WeakHandle<TreeModelSort<T>>;

fn build<T>(inner: &Inner<T>, policy: &TreeSortPolicy<T>, prev: &TreeSortSnapshot<T>, moved: Option<TreeRowHandle>) -> Result<TreeSortSnapshot<T>, ToolkitError> {
    let source = &inner.source;
    let built = inner.levels.borrow().built();
    let rev = source.revision();
    let (mut pending, mut nodes, mut levels) = (vec![None], BTreeMap::new(), BTreeMap::new());
    while let Some(parent) = pending.pop() {
        let mut children = source.children(parent)?;
        for r in &children { pending.push(Some(r.handle)); nodes.insert(r.handle, r.clone()); }
        let ranked = matches!(policy, TreeSortPolicy::Compared { .. }) && built.contains(&parent);
        if let Some(old) = prev.levels.get(&parent).filter(|_| ranked) {
            let rank: BTreeMap<_, _> = old.iter().enumerate().map(|(i, r)| (*r, i)).collect();
            children.sort_by_key(|r| rank.get(&r.handle).filter(|_| Some(r.handle) != moved).copied().unwrap_or(usize::MAX));
        }
        policy.sort(&mut children);
        if source.revision() != rev {
            return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree sort: obsolete snapshot"));
        }
        levels.insert(parent, children.iter().map(|r| r.handle).collect::<Vec<_>>());
    }
    let proxy = |source| TreeSortRowHandle { owner: inner.owner, source };
    let (mut rows, mut indices, mut stack) = (Vec::with_capacity(nodes.len()), BTreeMap::new(), Vec::new());
    for (i, h) in levels[&None].iter().enumerate().rev() { stack.push((*h, vec![i as i32])); }
    while let Some((h, path)) = stack.pop() {
        let sr = &nodes[&h];
        for (i, c) in levels[&Some(h)].iter().enumerate().rev() { let mut cp = path.clone(); cp.push(i as i32); stack.push((*c, cp)); }
        indices.insert(h, rows.len());
        rows.push(TreeSortRowSnapshot { handle: proxy(h), path: Rc::new(TreePath::from_indices(&path)?), source: sr.clone(), parent: sr.parent.map(proxy) });
    }
    Ok(TreeSortSnapshot { owner: inner.owner, source_revision: rev, rows, indices, levels })
}

fn level_order<T>(before: &TreeSortSnapshot<T>, after: &TreeSortSnapshot<T>, level: Option<TreeRowHandle>) -> Option<Vec<usize>> {
    let old = before.levels.get(&level)?;
    after.levels.get(&level)?.iter().map(|r| old.iter().position(|k| k == r)).collect()
}
fn is_identity(order: &[usize]) -> bool { order.iter().enumerate().all(|(n, o)| n == *o) }

impl<T: 'static> TreeModelSort<T> {
    pub fn new(source: TreeModel<T>) -> Result<Self, ToolkitError> {
        let owner = OwnerId::new();
        let image = Rc::new(TreeSortSnapshot { owner, source_revision: source.revision(), rows: Vec::new(), indices: BTreeMap::new(), levels: BTreeMap::new() });
        let model = Self {
            inner: Rc::new(Inner {
                owner, source, source_handler: Cell::new(None),
                state: RefCell::new(State { dirty: true, busy: false, policy: TreeSortPolicy::default(), default_policy: TreeSortPolicy::default(), selection: TreeSortSelection::Default, image }),
                levels: RefCell::new(TreeLevelCache::default()),
                changed: Signal::new(), row_signals: Signal::new(), notify: Signal::new(),
            }),
        };
        let weak = model.downgrade();
        let h = model.inner.source.connect_changed(move |c| { if let Some(m) = weak.upgrade() { m.source_changed(c); } });
        model.inner.source_handler.set(Some(h));
        model.refresh()?;
        Ok(model)
    }

    pub fn new_with_model(source: TreeModel<T>) -> Result<Self, ToolkitError> { Self::new(source) }
    pub fn source(&self) -> TreeModel<T> { self.inner.source.clone() }
    pub fn downgrade(&self) -> WeakTreeModelSort<T> { crate::handle::RcHandle::downgrade(self) }
    pub fn same_proxy(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub fn policy(&self) -> TreeSortPolicy<T> { self.inner.state.borrow().policy.clone() }
    pub fn default_policy(&self) -> TreeSortPolicy<T> { self.inner.state.borrow().default_policy.clone() }
    pub fn selection(&self) -> TreeSortSelection { self.inner.state.borrow().selection }

    pub fn snapshot(&self) -> Result<Rc<TreeSortSnapshot<T>>, ToolkitError> {
        let s = self.inner.state.borrow();
        if s.dirty || s.image.source_revision != self.inner.source.revision() {
            return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree sort: dirty"));
        }
        Ok(s.image.clone())
    }
    pub fn export_model_snapshot<U>(&self, map: impl FnMut(&T) -> U) -> Result<std::sync::Arc<crate::data_models::ModelSnapshot<U>>, ToolkitError> {
        Ok(self.snapshot()?.export_model_snapshot(map))
    }
    pub fn install_snapshot(&self, image: Rc<TreeSortSnapshot<T>>) -> Result<bool, ToolkitError> {
        if image.owner != self.inner.owner { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::ForeignChild, "tree sort: foreign snapshot")); }
        if image.source_revision != self.inner.source.revision() { return Ok(false); }
        let before = {
            let mut s = self.inner.state.borrow_mut();
            if s.busy { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Busy, "tree sort: busy")); }
            s.dirty = false;
            std::mem::replace(&mut s.image, image.clone())
        };
        let change = TreeSortChange { policy_changed: false, before, after: image };
        self.emit_level_reorders(&change, false);
        self.inner.changed.emit(&change);
        Ok(true)
    }

    fn source_changed(&self, change: &TreeChange<T>) {
        { let mut s = self.inner.state.borrow_mut(); s.dirty = true; if s.busy { return; } }
        let moved = match &change.kind { TreeChangeKind::Updated { after, .. } => Some(after.handle), _ => None };
        let Ok(Some(commit)) = self.rebuild(None, None, moved) else { return; };
        self.translate(change, &commit.before, &commit.after);
        self.inner.changed.emit(&commit);
    }

    fn translate(&self, change: &TreeChange<T>, before: &TreeSortSnapshot<T>, after: &TreeSortSnapshot<T>) {
        match &change.kind {
            TreeChangeKind::Inserted(row) => self.row_inserted(row, after),
            TreeChangeKind::Removed { rows, .. } => self.row_deleted(rows, before),
            TreeChangeKind::Updated { after: row, .. } if self.is_built(row.parent) => {
                if let Some(o) = level_order(before, after, row.parent).filter(|o| !is_identity(o)) { self.emit_reordered(after, row.parent, o); }
                self.emit_row(after, row.handle, |path, row| TreeRowSignal::RowChanged { path, row });
            }
            TreeChangeKind::Reordered { parent, .. } if self.is_built(*parent) => {
                let unsorted = matches!(self.policy(), TreeSortPolicy::SourceOrder(_));
                if let Some(o) = level_order(before, after, *parent).filter(|o| !o.is_empty() && (unsorted || !is_identity(o))) {
                    self.emit_reordered(after, *parent, o);
                }
            }
            _ => {}
        }
        if let Some(p) = &change.parent_child_toggled {
            if self.is_built(p.parent) { self.emit_row(after, p.handle, |path, row| TreeRowSignal::RowHasChildToggled { path, row }); }
        }
    }

    fn row_inserted(&self, row: &TreeRowSnapshot<T>, after: &TreeSortSnapshot<T>) {
        if !self.is_built(None) { self.inner.levels.borrow_mut().build(None); }
        else if row.parent.is_some() && self.is_built(row.parent) && self.inner.levels.borrow().level_refs(row.parent) == 0 {
            self.free_level(row.parent);
            return;
        }
        if self.is_built(row.parent) { self.emit_row(after, row.handle, |path, row| TreeRowSignal::RowInserted { path, row }); }
    }

    fn row_deleted(&self, rows: &[TreeRowSnapshot<T>], before: &TreeSortSnapshot<T>) {
        let Some(removed) = rows.first() else { return; };
        let built = self.is_built(removed.parent);
        { let mut lv = self.inner.levels.borrow_mut(); for r in rows { lv.forget(r.parent, r.handle); } }
        if let Some(path) = before.indices.get(&removed.handle).map(|i| before.rows[*i].path.as_ref().clone()).filter(|_| built) {
            self.inner.row_signals.emit(&TreeRowSignal::RowDeleted { path });
        }
    }

    fn free_level(&self, level: Option<TreeRowHandle>) {
        let Some(parent) = level else { return; };
        let sub = self.inner.source.subtree(parent).unwrap_or_default();
        let mut lv = self.inner.levels.borrow_mut();
        for r in sub.iter().skip(1) { lv.forget(r.parent, r.handle); }
        lv.free(level);
    }

    fn is_built(&self, level: Option<TreeRowHandle>) -> bool { self.inner.levels.borrow().is_built(level) }
    fn build_level(&self, level: Option<TreeRowHandle>) -> Result<(), ToolkitError> {
        if self.is_built(level) { return Ok(()); }
        if let Some(row) = level { self.build_level(self.inner.source.parent(row)?)?; }
        self.inner.levels.borrow_mut().build(level);
        Ok(())
    }

    fn emit_row(&self, image: &TreeSortSnapshot<T>, src: TreeRowHandle, sig: impl Fn(TreePath, TreeSortRowHandle) -> TreeRowSignal<TreeSortRowHandle>) {
        if let Some(&i) = image.indices.get(&src) {
            let r = &image.rows[i];
            self.inner.row_signals.emit(&sig(r.path.as_ref().clone(), r.handle));
        }
    }
    fn emit_reordered(&self, image: &TreeSortSnapshot<T>, level: Option<TreeRowHandle>, old_positions: Vec<usize>) {
        let (path, parent) = match level.and_then(|r| image.indices.get(&r)) {
            Some(&i) => (image.rows[i].path.as_ref().clone(), Some(image.rows[i].handle)),
            None if level.is_none() => (TreePath::new(), None),
            None => return,
        };
        self.inner.row_signals.emit(&TreeRowSignal::RowsReordered { path, parent, old_positions });
    }
    fn emit_level_reorders(&self, change: &TreeSortChange<T>, all: bool) {
        let after = &change.after;
        for level in std::iter::once(None).chain(after.rows.iter().map(|r| Some(r.source.handle))) {
            if !self.is_built(level) { continue; }
            if let Some(o) = level_order(&change.before, after, level).filter(|o| !o.is_empty() && (all || !is_identity(o))) {
                self.emit_reordered(after, level, o);
            }
        }
    }

    pub fn refresh(&self) -> Result<(), ToolkitError> {
        if let Some(c) = self.rebuild(None, None, None)? { self.emit_level_reorders(&c, false); self.inner.changed.emit(&c); }
        Ok(())
    }
    fn resort(&self, cand: Option<TreeSortPolicy<T>>, sel: Option<TreeSortSelection>) -> Result<(), ToolkitError> {
        if let Some(c) = self.rebuild(cand, sel, None)? { self.emit_level_reorders(&c, true); self.inner.changed.emit(&c); }
        Ok(())
    }
    pub fn set_policy(&self, policy: TreeSortPolicy<T>) -> Result<(), ToolkitError> { self.resort(Some(policy), Some(TreeSortSelection::Explicit)) }
    pub fn reset(&self) -> Result<(), ToolkitError> { self.set_policy(TreeSortPolicy::default()) }
    pub fn set_default_policy(&self, policy: TreeSortPolicy<T>) -> Result<(), ToolkitError> { self.replace_default(policy, false) }
    pub fn use_default_policy(&self, order: TreeSortOrder) -> Result<(), ToolkitError> {
        let p = self.inner.state.borrow().default_policy.with_order(order);
        self.resort(Some(p), Some(TreeSortSelection::Default))
    }
    pub fn reset_default_sort_func(&self) -> Result<(), ToolkitError> {
        let order = self.inner.state.borrow().policy.order();
        self.replace_default(TreeSortPolicy::SourceOrder(order), true)
    }

    fn replace_default(&self, policy: TreeSortPolicy<T>, select_default: bool) -> Result<(), ToolkitError> {
        let (active, retired) = {
            let mut s = self.inner.state.borrow_mut();
            if s.busy { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Busy, "tree sort: busy")); }
            let active = s.selection == TreeSortSelection::Default;
            let order = s.policy.order();
            let rd = std::mem::replace(&mut s.default_policy, policy.clone());
            let ra = (active || select_default).then(|| std::mem::replace(&mut s.policy, policy.with_order(order)));
            if select_default { s.selection = TreeSortSelection::Default; }
            s.dirty |= active;
            (active, (rd, ra))
        };
        drop(retired);
        if active { self.resort(None, None) } else { Ok(()) }
    }

    fn rebuild(&self, cand: Option<TreeSortPolicy<T>>, sel: Option<TreeSortSelection>, moved: Option<TreeRowHandle>) -> Result<Option<TreeSortChange<T>>, ToolkitError> {
        let (policy, policy_changed, prev) = {
            let mut s = self.inner.state.borrow_mut();
            if s.busy { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Busy, "tree sort: busy")); }
            let changed = cand.as_ref().is_some_and(|p| !s.policy.same_policy(p)) || sel.is_some_and(|v| v != s.selection);
            if cand.is_some() && !changed && !s.dirty && s.image.source_revision == self.inner.source.revision() { return Ok(None); }
            s.busy = true;
            (cand.clone().unwrap_or_else(|| s.policy.clone()), changed, s.image.clone())
        };
        let built = build(&self.inner, &policy, &prev, moved);
        let mut s = self.inner.state.borrow_mut();
        s.busy = false;
        let image = Rc::new(built?);
        let before = std::mem::replace(&mut s.image, image.clone());
        let old_policy = cand.map(|p| std::mem::replace(&mut s.policy, p));
        if let Some(sel) = sel { s.selection = sel; }
        s.dirty = false;
        drop(s);
        drop(old_policy);
        Ok(Some(TreeSortChange { policy_changed, before, after: image }))
    }

    pub fn get(&self, h: TreeSortRowHandle) -> Result<TreeSortRowSnapshot<T>, ToolkitError> {
        let r = self.snapshot()?.get(h)?;
        self.build_level(r.source.parent)?;
        Ok(r)
    }
    pub fn iter_is_valid(&self, h: TreeSortRowHandle) -> bool { self.snapshot().is_ok_and(|s| s.get(h).is_ok()) }
    pub fn resolve_path(&self, path: &TreePath) -> Result<TreeSortRowHandle, ToolkitError> {
        let h = self.snapshot()?.resolve_path(path)?;
        self.get(h)?;
        Ok(h)
    }
    pub fn path(&self, h: TreeSortRowHandle) -> Result<TreePath, ToolkitError> { Ok(self.get(h)?.path.as_ref().clone()) }
    pub fn from_source_handle(&self, source: TreeRowHandle) -> Result<TreeSortRowHandle, ToolkitError> {
        self.inner.source.validate(source)?;
        let h = TreeSortRowHandle { owner: self.inner.owner, source };
        self.get(h)?;
        Ok(h)
    }
    pub fn to_source_handle(&self, h: TreeSortRowHandle) -> Result<TreeRowHandle, ToolkitError> { self.get(h)?; Ok(h.source) }
    pub fn convert_child_path_to_path(&self, path: &TreePath) -> Result<TreePath, ToolkitError> {
        self.path(self.from_source_handle(self.inner.source.resolve_path(path)?)?)
    }
    pub fn convert_path_to_child_path(&self, path: &TreePath) -> Result<TreePath, ToolkitError> {
        Ok(self.get(self.resolve_path(path)?)?.source.path.as_ref().clone())
    }
    pub fn ref_node(&self, h: TreeSortRowHandle) -> Result<(), ToolkitError> {
        let r = self.get(h)?;
        self.inner.levels.borrow_mut().reference(r.source.parent, h.source);
        Ok(())
    }
    pub fn unref_node(&self, h: TreeSortRowHandle) -> Result<(), ToolkitError> {
        let r = self.get(h)?;
        if self.inner.levels.borrow_mut().unreference(r.source.parent, h.source) { Ok(()) }
        else { Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree sort: not referenced")) }
    }
    pub fn clear_cache(&self) { self.inner.levels.borrow_mut().release(&self.inner.source, |_, _| false); }

    pub fn connect_notify(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId { self.inner.notify.connect(cb) }
    pub fn disconnect_notify(&self, id: HandlerId) -> bool { self.inner.notify.disconnect(id) }

    crate::signal_methods! {
        pub connect connect_changed(&TreeSortChange<T>) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_row_signal(&TreeRowSignal<TreeSortRowHandle>) => [inner.row_signals];
        pub disconnect disconnect_row_signal => [inner.row_signals];
    }
}
