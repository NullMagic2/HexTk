//! Typed hierarchical tree model, stable row handles, level cache, and row references.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::signal::Signal;
use crate::tree_path::TreePath;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TreeRowHandle { owner: OwnerId, slot: usize, generation: u64 }

#[derive(Debug)]
pub struct TreeRowSnapshot<T> {
    pub handle: TreeRowHandle,
    pub path: Rc<TreePath>,
    pub parent: Option<TreeRowHandle>,
    pub child_count: usize,
    pub value: Rc<T>,
}
impl<T> Clone for TreeRowSnapshot<T> {
    fn clone(&self) -> Self {
        Self { handle: self.handle, path: self.path.clone(), parent: self.parent, child_count: self.child_count, value: self.value.clone() }
    }
}

#[derive(Debug)]
pub enum TreeChangeKind<T> {
    Inserted(TreeRowSnapshot<T>),
    Removed { rows: Vec<TreeRowSnapshot<T>>, next_sibling: Option<TreeRowHandle> },
    Updated { before: TreeRowSnapshot<T>, after: TreeRowSnapshot<T> },
    Reordered { parent: Option<TreeRowHandle>, order: Vec<TreeRowHandle>, old_positions: Vec<usize> },
}
impl<T> Clone for TreeChangeKind<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Inserted(r) => Self::Inserted(r.clone()),
            Self::Removed { rows, next_sibling } => Self::Removed { rows: rows.clone(), next_sibling: *next_sibling },
            Self::Updated { before, after } => Self::Updated { before: before.clone(), after: after.clone() },
            Self::Reordered { parent, order, old_positions } => Self::Reordered { parent: *parent, order: order.clone(), old_positions: old_positions.clone() },
        }
    }
}

#[derive(Debug)]
pub struct TreeChange<T> { pub revision: u64, pub kind: TreeChangeKind<T>, pub parent_child_toggled: Option<TreeRowSnapshot<T>> }
impl<T> Clone for TreeChange<T> {
    fn clone(&self) -> Self { Self { revision: self.revision, kind: self.kind.clone(), parent_child_toggled: self.parent_child_toggled.clone() } }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TreeRowSignal<H> {
    RowChanged { path: TreePath, row: H },
    RowInserted { path: TreePath, row: H },
    RowHasChildToggled { path: TreePath, row: H },
    RowDeleted { path: TreePath },
    RowsReordered { path: TreePath, parent: Option<H>, old_positions: Vec<usize> },
}

#[derive(Debug, Default)]
pub(crate) struct TreeLevelCache { levels: BTreeMap<Option<TreeRowHandle>, BTreeMap<TreeRowHandle, usize>> }

impl TreeLevelCache {
    pub(crate) fn is_built(&self, level: Option<TreeRowHandle>) -> bool { self.levels.contains_key(&level) }
    pub(crate) fn build(&mut self, level: Option<TreeRowHandle>) { self.levels.entry(level).or_default(); }
    pub(crate) fn built(&self) -> Vec<Option<TreeRowHandle>> { self.levels.keys().copied().collect() }
    pub(crate) fn level_refs(&self, level: Option<TreeRowHandle>) -> usize { self.levels.get(&level).map_or(0, |r| r.values().sum()) }
    pub(crate) fn row_refs(&self, level: Option<TreeRowHandle>, row: TreeRowHandle) -> usize {
        self.levels.get(&level).and_then(|r| r.get(&row)).copied().unwrap_or(0)
    }
    pub(crate) fn reference(&mut self, level: Option<TreeRowHandle>, row: TreeRowHandle) {
        *self.levels.entry(level).or_default().entry(row).or_default() += 1;
    }
    pub(crate) fn unreference(&mut self, level: Option<TreeRowHandle>, row: TreeRowHandle) -> bool {
        let Some(c) = self.levels.get_mut(&level).and_then(|r| r.get_mut(&row)) else { return false; };
        *c -= 1;
        if *c == 0 { self.levels.get_mut(&level).map(|r| r.remove(&row)); }
        true
    }
    pub(crate) fn forget(&mut self, level: Option<TreeRowHandle>, row: TreeRowHandle) {
        if let Some(r) = self.levels.get_mut(&level) { r.remove(&row); }
        self.levels.remove(&Some(row));
    }
    pub(crate) fn free(&mut self, level: Option<TreeRowHandle>) { self.levels.remove(&level); }
    pub(crate) fn clear(&mut self) { self.levels.clear(); }
    pub(crate) fn release<T>(&mut self, source: &TreeModel<T>, retain: impl Fn(&Self, TreeRowHandle) -> bool) {
        let mut rows: Vec<_> = self.levels.keys().flatten().map(|r| (source.depth(*r).unwrap_or(0), *r)).collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, row) in rows {
            let has_child = self.levels.keys().flatten().any(|c| source.parent(*c).ok().flatten() == Some(row));
            if !has_child && self.level_refs(Some(row)) == 0 && !retain(self, row) { self.levels.remove(&Some(row)); }
        }
    }
}

#[derive(Debug)]
pub struct TreeInsertError<T> { pub error: ToolkitError, pub value: T }
#[derive(Debug)]
pub struct TreeSetError<T> { pub error: ToolkitError, pub value: T }

struct Node<T> { value: Rc<T>, parent: Option<usize>, sibling_index: usize, children: Vec<usize> }
struct Slot<T> { generation: u64, node: Option<Node<T>> }
struct State<T> { owner: OwnerId, revision: u64, live: usize, slots: Vec<Slot<T>>, roots: Vec<usize>, free: Vec<usize> }

impl<T> State<T> {
    fn handle(&self, slot: usize) -> TreeRowHandle { TreeRowHandle { owner: self.owner, slot, generation: self.slots[slot].generation } }
    fn locate(&self, h: TreeRowHandle) -> Result<usize, ToolkitError> {
        if h.owner != self.owner { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::ForeignChild, "tree model: foreign handle")); }
        match self.slots.get(h.slot) {
            Some(s) if s.generation == h.generation && s.node.is_some() => Ok(h.slot),
            _ => Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Stale, "tree model: stale handle")),
        }
    }
    fn node(&self, slot: usize) -> &Node<T> { self.slots[slot].node.as_ref().expect("live tree slot") }
    fn node_mut(&mut self, slot: usize) -> &mut Node<T> { self.slots[slot].node.as_mut().expect("live tree slot") }
    fn siblings(&self, p: Option<usize>) -> &[usize] { match p { Some(s) => &self.node(s).children, None => &self.roots } }
    fn siblings_mut(&mut self, p: Option<usize>) -> &mut Vec<usize> { match p { Some(s) => &mut self.node_mut(s).children, None => &mut self.roots } }
    fn parent_slot(&self, p: Option<TreeRowHandle>) -> Result<Option<usize>, ToolkitError> { p.map(|h| self.locate(h)).transpose() }
    fn index(&self, slot: usize) -> usize { self.node(slot).sibling_index }
    fn refresh_indices(&mut self, p: Option<usize>) {
        for i in 0..self.siblings(p).len() { let s = self.siblings(p)[i]; self.node_mut(s).sibling_index = i; }
    }
    fn path(&self, slot: usize) -> TreePath {
        let (mut idx, mut cur) = (Vec::new(), Some(slot));
        while let Some(r) = cur { idx.push(self.index(r) as i32); cur = self.node(r).parent; }
        idx.reverse();
        TreePath::from_indices(&idx).expect("sibling indices are nonnegative")
    }
    fn snapshot(&self, slot: usize) -> TreeRowSnapshot<T> {
        let n = self.node(slot);
        TreeRowSnapshot { handle: self.handle(slot), path: Rc::new(self.path(slot)), parent: n.parent.map(|p| self.handle(p)), child_count: n.children.len(), value: n.value.clone() }
    }
    fn relative_insert(&self, parent: Option<TreeRowHandle>, sibling: Option<TreeRowHandle>, before: bool) -> Result<(Option<TreeRowHandle>, i32), ToolkitError> {
        let sp = self.parent_slot(parent)?;
        let Some(sib) = sibling else { return Ok((parent, if before { -1 } else { 0 })); };
        let slot = self.locate(sib)?;
        let ap = self.node(slot).parent;
        if parent.is_some() && sp != ap { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree model: parent mismatch")); }
        Ok((ap.map(|r| self.handle(r)), (self.index(slot) + usize::from(!before)) as i32))
    }
    fn subtree(&self, root: usize) -> Vec<usize> {
        let (mut rows, mut pending) = (Vec::new(), vec![root]);
        while let Some(s) = pending.pop() { rows.push(s); pending.extend(self.node(s).children.iter().rev().copied()); }
        rows
    }
}

#[doc(hidden)]
pub struct Inner<T> { state: RefCell<State<T>>, changed: Signal<TreeChange<T>> }

pub struct TreeModel<T> { inner: Rc<Inner<T>> }
impl<T> Clone for TreeModel<T> { fn clone(&self) -> Self { Self { inner: self.inner.clone() } } }
impl<T> Default for TreeModel<T> { fn default() -> Self { Self::new() } }
impl<T> crate::handle::RcHandle for TreeModel<T> {
    type Inner = Inner<T>;
    fn as_rc(&self) -> &Rc<Self::Inner> { &self.inner }
    fn from_rc(inner: Rc<Self::Inner>) -> Self { Self { inner } }
}
pub type WeakTreeModel<T> = crate::handle::WeakHandle<TreeModel<T>>;

impl<T: 'static> TreeModel<T> {
    pub fn filter_new(&self, root: Option<&TreePath>) -> Result<crate::tree_model_filter::TreeModelFilter<T>, ToolkitError> {
        crate::tree_model_filter::TreeModelFilter::new_all(self, root.map(|p| self.resolve_path(p)).transpose()?)
    }
}

impl<T> TreeModel<T> {
    pub fn new() -> Self {
        Self { inner: Rc::new(Inner { state: RefCell::new(State { owner: OwnerId::new(), revision: 0, live: 0, slots: Vec::new(), roots: Vec::new(), free: Vec::new() }), changed: Signal::new() }) }
    }
    pub fn downgrade(&self) -> WeakTreeModel<T> { crate::handle::RcHandle::downgrade(self) }
    pub fn same_model(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub fn len(&self) -> usize { self.inner.state.borrow().live }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
    pub fn revision(&self) -> u64 { self.inner.state.borrow().revision }
    pub fn validate(&self, handle: TreeRowHandle) -> Result<(), ToolkitError> { self.inner.state.borrow().locate(handle).map(|_| ()) }

    pub fn resolve_path(&self, path: &TreePath) -> Result<TreeRowHandle, ToolkitError> {
        if path.depth() == 0 { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Io, "tree model: invalid path")); }
        let s = self.inner.state.borrow();
        let mut parent = None;
        for &i in path.indices() {
            let idx = usize::try_from(i).map_err(|_| ToolkitError::new(ErrorDomain::Model, ErrorKind::Io, "tree model: invalid path"))?;
            parent = Some(*s.siblings(parent).get(idx).ok_or_else(|| ToolkitError::new(ErrorDomain::Model, ErrorKind::Overflow, "tree model: index out of bounds"))?);
        }
        Ok(s.handle(parent.expect("nonempty path")))
    }

    pub fn path(&self, h: TreeRowHandle) -> Result<TreePath, ToolkitError> { let s = self.inner.state.borrow(); Ok(s.path(s.locate(h)?)) }
    pub fn get(&self, h: TreeRowHandle) -> Result<TreeRowSnapshot<T>, ToolkitError> { let s = self.inner.state.borrow(); Ok(s.snapshot(s.locate(h)?)) }
    pub fn children(&self, p: Option<TreeRowHandle>) -> Result<Vec<TreeRowSnapshot<T>>, ToolkitError> {
        let s = self.inner.state.borrow();
        Ok(s.siblings(s.parent_slot(p)?).iter().map(|slot| s.snapshot(*slot)).collect())
    }
    pub fn child_count(&self, p: Option<TreeRowHandle>) -> Result<usize, ToolkitError> { let s = self.inner.state.borrow(); Ok(s.siblings(s.parent_slot(p)?).len()) }
    pub fn nth_child(&self, p: Option<TreeRowHandle>, i: usize) -> Result<Option<TreeRowHandle>, ToolkitError> {
        let s = self.inner.state.borrow();
        Ok(s.siblings(s.parent_slot(p)?).get(i).map(|slot| s.handle(*slot)))
    }
    pub fn parent(&self, h: TreeRowHandle) -> Result<Option<TreeRowHandle>, ToolkitError> {
        let s = self.inner.state.borrow();
        Ok(s.node(s.locate(h)?).parent.map(|slot| s.handle(slot)))
    }
    fn adjacent(&self, h: TreeRowHandle, next: bool) -> Result<Option<TreeRowHandle>, ToolkitError> {
        let s = self.inner.state.borrow();
        let slot = s.locate(h)?;
        let target = if next { s.index(slot).checked_add(1) } else { s.index(slot).checked_sub(1) };
        Ok(target.and_then(|i| s.siblings(s.node(slot).parent).get(i)).map(|sl| s.handle(*sl)))
    }
    pub fn next(&self, h: TreeRowHandle) -> Result<Option<TreeRowHandle>, ToolkitError> { self.adjacent(h, true) }
    pub fn previous(&self, h: TreeRowHandle) -> Result<Option<TreeRowHandle>, ToolkitError> { self.adjacent(h, false) }
    pub fn depth(&self, h: TreeRowHandle) -> Result<usize, ToolkitError> { Ok(self.ancestors(h)?.len()) }
    pub fn ancestors(&self, h: TreeRowHandle) -> Result<Vec<TreeRowHandle>, ToolkitError> {
        let s = self.inner.state.borrow();
        let (mut cur, mut out) = (s.node(s.locate(h)?).parent, Vec::new());
        while let Some(sl) = cur { out.push(s.handle(sl)); cur = s.node(sl).parent; }
        Ok(out)
    }
    pub fn is_ancestor(&self, anc: TreeRowHandle, desc: TreeRowHandle) -> Result<bool, ToolkitError> {
        self.validate(anc)?;
        Ok(self.ancestors(desc)?.contains(&anc))
    }
    pub fn subtree(&self, h: TreeRowHandle) -> Result<Vec<TreeRowSnapshot<T>>, ToolkitError> {
        let s = self.inner.state.borrow();
        Ok(s.subtree(s.locate(h)?).into_iter().map(|sl| s.snapshot(sl)).collect())
    }
    fn publish(&self, kind: TreeChangeKind<T>, parent_child_toggled: Option<TreeRowSnapshot<T>>) {
        self.inner.changed.emit(&TreeChange { revision: self.revision(), kind, parent_child_toggled });
    }

    pub fn insert(&self, parent: Option<TreeRowHandle>, position: i32, value: T) -> Result<TreeRowHandle, TreeInsertError<T>> {
        let mut s = self.inner.state.borrow_mut();
        let parent = match s.parent_slot(parent) {
            Ok(p) if position >= -1 => p,
            Ok(_) => return Err(TreeInsertError { error: ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidGeometry, "tree model: invalid position"), value }),
            Err(error) => return Err(TreeInsertError { error, value }),
        };
        let count = s.siblings(parent).len();
        let index = usize::try_from(position).map_or(count, |p| p.min(count));
        let node = Node { value: Rc::new(value), parent, sibling_index: index, children: Vec::new() };
        let slot = match s.free.pop() {
            Some(sl) => { s.slots[sl].generation += 1; s.slots[sl].node = Some(node); sl }
            None => { s.slots.push(Slot { generation: 1, node: Some(node) }); s.slots.len() - 1 }
        };
        s.siblings_mut(parent).insert(index, slot);
        s.refresh_indices(parent);
        s.live += 1;
        s.revision += 1;
        let row = s.snapshot(slot);
        let toggled = (count == 0).then(|| parent.map(|p| s.snapshot(p))).flatten();
        drop(s);
        let handle = row.handle;
        self.publish(TreeChangeKind::Inserted(row), toggled);
        Ok(handle)
    }
    pub fn append(&self, parent: Option<TreeRowHandle>, value: T) -> Result<TreeRowHandle, TreeInsertError<T>> { self.insert(parent, -1, value) }
    pub fn prepend(&self, parent: Option<TreeRowHandle>, value: T) -> Result<TreeRowHandle, TreeInsertError<T>> { self.insert(parent, 0, value) }
    fn insert_relative(&self, parent: Option<TreeRowHandle>, sibling: Option<TreeRowHandle>, value: T, before: bool) -> Result<TreeRowHandle, TreeInsertError<T>> {
        match self.inner.state.borrow().relative_insert(parent, sibling, before) {
            Ok((p, pos)) => self.insert(p, pos, value),
            Err(error) => Err(TreeInsertError { error, value }),
        }
    }
    pub fn insert_before(&self, p: Option<TreeRowHandle>, sib: Option<TreeRowHandle>, v: T) -> Result<TreeRowHandle, TreeInsertError<T>> { self.insert_relative(p, sib, v, true) }
    pub fn insert_after(&self, p: Option<TreeRowHandle>, sib: Option<TreeRowHandle>, v: T) -> Result<TreeRowHandle, TreeInsertError<T>> { self.insert_relative(p, sib, v, false) }

    pub fn set(&self, handle: TreeRowHandle, value: T) -> Result<(), TreeSetError<T>> {
        let mut s = self.inner.state.borrow_mut();
        let slot = match s.locate(handle) { Ok(sl) => sl, Err(error) => return Err(TreeSetError { error, value }) };
        let before = s.snapshot(slot);
        s.node_mut(slot).value = Rc::new(value);
        s.revision += 1;
        let after = s.snapshot(slot);
        drop(s);
        self.publish(TreeChangeKind::Updated { before, after }, None);
        Ok(())
    }

    pub fn remove(&self, handle: TreeRowHandle) -> Result<Option<TreeRowHandle>, ToolkitError> {
        let mut s = self.inner.state.borrow_mut();
        let root = s.locate(handle)?;
        let (parent, index) = (s.node(root).parent, s.index(root));
        let next_sibling = s.siblings(parent).get(index + 1).map(|sl| s.handle(*sl));
        let slots = s.subtree(root);
        let rows: Vec<_> = slots.iter().map(|sl| s.snapshot(*sl)).collect();
        s.siblings_mut(parent).remove(index);
        s.refresh_indices(parent);
        let removed: Vec<_> = slots.into_iter().map(|sl| { s.free.push(sl); s.slots[sl].node.take() }).collect();
        s.live -= rows.len();
        s.revision += 1;
        let toggled = parent.filter(|&p| s.siblings(Some(p)).is_empty()).map(|p| s.snapshot(p));
        drop(s);
        self.publish(TreeChangeKind::Removed { rows, next_sibling }, toggled);
        drop(removed);
        Ok(next_sibling)
    }

    fn reorder_slots(&self, parent: Option<usize>, old_positions: &[usize]) -> Result<(), ToolkitError> {
        let mut s = self.inner.state.borrow_mut();
        let old = s.siblings(parent);
        if old_positions.len() != old.len() { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Io, "tree model: invalid permutation")); }
        let mut seen = vec![false; old.len()];
        for &pos in old_positions {
            match seen.get_mut(pos) {
                Some(v) if !*v => *v = true,
                _ => return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Io, "tree model: invalid permutation")),
            }
        }
        if old_positions.iter().enumerate().all(|(i, o)| i == *o) { return Ok(()); }
        let order: Vec<_> = old_positions.iter().map(|p| old[*p]).collect();
        let handles = order.iter().map(|sl| s.handle(*sl)).collect();
        let parent_handle = parent.map(|sl| s.handle(sl));
        *s.siblings_mut(parent) = order;
        s.refresh_indices(parent);
        s.revision += 1;
        drop(s);
        self.publish(TreeChangeKind::Reordered { parent: parent_handle, order: handles, old_positions: old_positions.to_vec() }, None);
        Ok(())
    }

    pub fn reorder(&self, parent: Option<TreeRowHandle>, old_positions: &[usize]) -> Result<(), ToolkitError> {
        let p = self.inner.state.borrow().parent_slot(parent)?;
        self.reorder_slots(p, old_positions)
    }
    pub fn swap(&self, first: TreeRowHandle, second: TreeRowHandle) -> Result<(), ToolkitError> {
        let (p, pos) = {
            let s = self.inner.state.borrow();
            let (a, b) = (s.locate(first)?, s.locate(second)?);
            let p = s.node(a).parent;
            if s.node(b).parent != p { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree model: not siblings")); }
            let mut pos: Vec<usize> = (0..s.siblings(p).len()).collect();
            pos.swap(s.index(a), s.index(b));
            (p, pos)
        };
        self.reorder_slots(p, &pos)
    }
    fn move_relative(&self, handle: TreeRowHandle, sibling: Option<TreeRowHandle>, before: bool) -> Result<(), ToolkitError> {
        let (p, pos) = {
            let s = self.inner.state.borrow();
            let slot = s.locate(handle)?;
            let p = s.node(slot).parent;
            let (count, from) = (s.siblings(p).len(), s.index(slot));
            let mut target = match sibling {
                Some(sib) => {
                    let sl = s.locate(sib)?;
                    if s.node(sl).parent != p { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "tree model: not siblings")); }
                    if sl == slot { return Ok(()); }
                    s.index(sl) + usize::from(!before)
                }
                None if before => count,
                None => 0,
            };
            if target > from { target -= 1; }
            let mut pos: Vec<usize> = (0..count).collect();
            let moved = pos.remove(from);
            pos.insert(target, moved);
            (p, pos)
        };
        self.reorder_slots(p, &pos)
    }
    pub fn move_before(&self, h: TreeRowHandle, sib: Option<TreeRowHandle>) -> Result<(), ToolkitError> { self.move_relative(h, sib, true) }
    pub fn move_after(&self, h: TreeRowHandle, sib: Option<TreeRowHandle>) -> Result<(), ToolkitError> { self.move_relative(h, sib, false) }

    crate::signal_methods! {
        pub connect connect_changed(&TreeChange<T>) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }
}
