//! Typed flat list model with stable handles and committed change events.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::signal::Signal;
use crate::tree_path::TreePath;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ListRowHandle { owner: OwnerId, id: u64 }

#[derive(Debug)]
pub struct ListRowSnapshot<T> { pub handle: ListRowHandle, pub index: usize, pub value: Rc<T> }
impl<T> Clone for ListRowSnapshot<T> {
    fn clone(&self) -> Self { Self { handle: self.handle, index: self.index, value: self.value.clone() } }
}
impl<T> ListRowSnapshot<T> {
    pub fn path(&self) -> Result<TreePath, ToolkitError> {
        let i = i32::try_from(self.index).map_err(|_| ToolkitError::new(ErrorDomain::Model, ErrorKind::Overflow, "tree path: index overflow"))?;
        TreePath::from_indices(&[i])
    }
}

#[derive(Debug)]
pub enum ListChangeKind<T> {
    Inserted(ListRowSnapshot<T>),
    Removed(ListRowSnapshot<T>),
    Updated { before: ListRowSnapshot<T>, after: ListRowSnapshot<T> },
    Moved { handle: ListRowHandle, from: usize, to: usize },
    Reordered { order: Vec<ListRowHandle>, old_positions: Vec<usize> },
    Cleared(Vec<ListRowSnapshot<T>>),
}
impl<T> Clone for ListChangeKind<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Inserted(r) => Self::Inserted(r.clone()),
            Self::Removed(r) => Self::Removed(r.clone()),
            Self::Updated { before, after } => Self::Updated { before: before.clone(), after: after.clone() },
            Self::Moved { handle, from, to } => Self::Moved { handle: *handle, from: *from, to: *to },
            Self::Reordered { order, old_positions } => Self::Reordered { order: order.clone(), old_positions: old_positions.clone() },
            Self::Cleared(r) => Self::Cleared(r.clone()),
        }
    }
}

#[derive(Debug)]
pub struct ListChange<T> { pub revision: u64, pub kind: ListChangeKind<T> }
impl<T> Clone for ListChange<T> {
    fn clone(&self) -> Self { Self { revision: self.revision, kind: self.kind.clone() } }
}

#[derive(Debug)]
pub struct ListInsertError<T> { pub error: ToolkitError, pub value: T }
#[derive(Debug)]
pub struct ListSetError<T> { pub error: ToolkitError, pub value: T }

struct State<T> { owner: OwnerId, revision: u64, next_id: u64, rows: Vec<(u64, Rc<T>)> }
impl<T> State<T> {
    fn handle(&self, i: usize) -> ListRowHandle { ListRowHandle { owner: self.owner, id: self.rows[i].0 } }
    fn locate(&self, h: ListRowHandle) -> Result<usize, ToolkitError> {
        if h.owner != self.owner { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::ForeignChild, "list model: foreign handle")); }
        self.rows.iter().position(|(id, _)| *id == h.id).ok_or_else(|| ToolkitError::new(ErrorDomain::Model, ErrorKind::Stale, "list model: stale handle"))
    }
    fn row(&self, i: usize) -> ListRowSnapshot<T> { ListRowSnapshot { handle: self.handle(i), index: i, value: self.rows[i].1.clone() } }
    fn all_rows(&self) -> Vec<ListRowSnapshot<T>> { (0..self.rows.len()).map(|i| self.row(i)).collect() }
    fn bump(&mut self) -> u64 { self.revision += 1; self.revision }
}

#[doc(hidden)]
pub struct Inner<T> { state: RefCell<State<T>>, changed: Signal<ListChange<T>> }

pub struct ListModel<T> { inner: Rc<Inner<T>> }
impl<T> Clone for ListModel<T> { fn clone(&self) -> Self { Self { inner: self.inner.clone() } } }
impl<T> Default for ListModel<T> { fn default() -> Self { Self::new() } }
impl<T> crate::handle::RcHandle for ListModel<T> {
    type Inner = Inner<T>;
    fn as_rc(&self) -> &Rc<Self::Inner> { &self.inner }
    fn from_rc(inner: Rc<Self::Inner>) -> Self { Self { inner } }
}
pub type WeakListModel<T> = crate::handle::WeakHandle<ListModel<T>>;

impl<T> ListModel<T> {
    pub fn new() -> Self {
        Self { inner: Rc::new(Inner { state: RefCell::new(State { owner: OwnerId::new(), revision: 0, next_id: 0, rows: Vec::new() }), changed: Signal::new() }) }
    }
    pub fn len(&self) -> usize { self.inner.state.borrow().rows.len() }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
    pub fn revision(&self) -> u64 { self.inner.state.borrow().revision }
    pub fn downgrade(&self) -> WeakListModel<T> { crate::handle::RcHandle::downgrade(self) }

    pub fn handle_at(&self, index: usize) -> Result<ListRowHandle, ToolkitError> {
        let s = self.inner.state.borrow();
        if index >= s.rows.len() { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Overflow, "list model: index out of bounds")); }
        Ok(s.handle(index))
    }
    pub fn first(&self) -> Option<ListRowHandle> { self.handle_at(0).ok() }
    pub fn next_row(&self, h: ListRowHandle) -> Result<Option<ListRowHandle>, ToolkitError> {
        let s = self.inner.state.borrow();
        let next = s.locate(h)? + 1;
        Ok((next < s.rows.len()).then(|| s.handle(next)))
    }
    pub fn previous_row(&self, h: ListRowHandle) -> Result<Option<ListRowHandle>, ToolkitError> {
        let s = self.inner.state.borrow();
        Ok(s.locate(h)?.checked_sub(1).map(|p| s.handle(p)))
    }
    pub fn handle_for_path(&self, path: &TreePath) -> Result<ListRowHandle, ToolkitError> {
        if path.depth() != 1 { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Io, "list model: invalid path")); }
        self.handle_at(path.indices()[0] as usize)
    }
    pub fn path(&self, h: ListRowHandle) -> Result<TreePath, ToolkitError> {
        self.get(h)?.path().map_err(|err| ToolkitError::message(ErrorDomain::Model, ErrorKind::Io, format!("list model: path: {err:?}")))
    }
    pub fn get(&self, h: ListRowHandle) -> Result<ListRowSnapshot<T>, ToolkitError> {
        let s = self.inner.state.borrow();
        Ok(s.row(s.locate(h)?))
    }
    pub fn rows(&self) -> Vec<ListRowSnapshot<T>> { self.inner.state.borrow().all_rows() }
    fn publish(&self, revision: u64, kind: ListChangeKind<T>) { self.inner.changed.emit(&ListChange { revision, kind }); }

    pub fn insert(&self, index: usize, value: T) -> Result<ListRowHandle, ListInsertError<T>> {
        let (row, rev) = {
            let mut s = self.inner.state.borrow_mut();
            if index > s.rows.len() {
                return Err(ListInsertError { error: ToolkitError::new(ErrorDomain::Model, ErrorKind::Overflow, "list model: index out of bounds"), value });
            }
            s.next_id += 1;
            let id = s.next_id;
            s.rows.insert(index, (id, Rc::new(value)));
            (s.row(index), s.bump())
        };
        let handle = row.handle;
        self.publish(rev, ListChangeKind::Inserted(row));
        Ok(handle)
    }
    pub fn append(&self, value: T) -> Result<ListRowHandle, ListInsertError<T>> { self.insert(self.len(), value) }
    pub fn prepend(&self, value: T) -> Result<ListRowHandle, ListInsertError<T>> { self.insert(0, value) }

    fn insert_relative(&self, sibling: Option<ListRowHandle>, after: bool, value: T) -> Result<ListRowHandle, ListInsertError<T>> {
        let idx = match sibling {
            Some(sib) => match self.inner.state.borrow().locate(sib) {
                Ok(i) => i + usize::from(after),
                Err(error) => return Err(ListInsertError { error, value }),
            },
            None if after => 0,
            None => self.len(),
        };
        self.insert(idx, value)
    }
    pub fn insert_before(&self, sibling: Option<ListRowHandle>, value: T) -> Result<ListRowHandle, ListInsertError<T>> { self.insert_relative(sibling, false, value) }
    pub fn insert_after(&self, sibling: Option<ListRowHandle>, value: T) -> Result<ListRowHandle, ListInsertError<T>> { self.insert_relative(sibling, true, value) }

    pub fn clear(&self) {
        let (rows, rev) = {
            let mut s = self.inner.state.borrow_mut();
            if s.rows.is_empty() { return; }
            let rows = s.all_rows();
            s.rows.clear();
            (rows, s.bump())
        };
        self.publish(rev, ListChangeKind::Cleared(rows));
    }

    pub fn remove(&self, handle: ListRowHandle) -> Result<ListRowSnapshot<T>, ToolkitError> {
        let (row, rev) = {
            let mut s = self.inner.state.borrow_mut();
            let i = s.locate(handle)?;
            let row = s.row(i);
            s.rows.remove(i);
            (row, s.bump())
        };
        self.publish(rev, ListChangeKind::Removed(row.clone()));
        Ok(row)
    }

    pub fn set(&self, handle: ListRowHandle, value: T) -> Result<(), ListSetError<T>> {
        let (before, after, rev) = {
            let mut s = self.inner.state.borrow_mut();
            let i = match s.locate(handle) { Ok(i) => i, Err(error) => return Err(ListSetError { error, value }) };
            let before = s.row(i);
            s.rows[i].1 = Rc::new(value);
            (before, s.row(i), s.bump())
        };
        self.publish(rev, ListChangeKind::Updated { before, after });
        Ok(())
    }

    pub fn move_row(&self, handle: ListRowHandle, to: usize) -> Result<(), ToolkitError> {
        let (from, rev) = {
            let mut s = self.inner.state.borrow_mut();
            let from = s.locate(handle)?;
            if to >= s.rows.len() { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Overflow, "list model: index out of bounds")); }
            if from == to { return Ok(()); }
            let row = s.rows.remove(from);
            s.rows.insert(to, row);
            (from, s.bump())
        };
        self.publish(rev, ListChangeKind::Moved { handle, from, to });
        Ok(())
    }

    fn move_relative(&self, handle: ListRowHandle, sibling: Option<ListRowHandle>, after: bool) -> Result<(), ToolkitError> {
        let to = {
            let s = self.inner.state.borrow();
            let from = s.locate(handle)?;
            match sibling {
                Some(sib) => {
                    let si = s.locate(sib)?;
                    if from == si { return Ok(()); }
                    si - usize::from(from < si) + usize::from(after)
                }
                None if after => 0,
                None => s.rows.len() - 1,
            }
        };
        self.move_row(handle, to)
    }
    pub fn move_before(&self, handle: ListRowHandle, sibling: Option<ListRowHandle>) -> Result<(), ToolkitError> { self.move_relative(handle, sibling, false) }
    pub fn move_after(&self, handle: ListRowHandle, sibling: Option<ListRowHandle>) -> Result<(), ToolkitError> { self.move_relative(handle, sibling, true) }

    pub fn swap(&self, first: ListRowHandle, second: ListRowHandle) -> Result<(), ToolkitError> {
        let positions = {
            let s = self.inner.state.borrow();
            let (a, b) = (s.locate(first)?, s.locate(second)?);
            let mut p: Vec<usize> = (0..s.rows.len()).collect();
            p.swap(a, b);
            p
        };
        self.reorder(&positions)
    }

    pub fn reorder(&self, old_positions: &[usize]) -> Result<(), ToolkitError> {
        let (order, rev) = {
            let mut s = self.inner.state.borrow_mut();
            let n = s.rows.len();
            if old_positions.len() != n { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Io, "list model: invalid permutation")); }
            if old_positions.iter().enumerate().all(|(new, old)| new == *old) { return Ok(()); }
            let mut seen = vec![false; n];
            for &old in old_positions {
                if old >= n || seen[old] { return Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::Io, "list model: invalid permutation")); }
                seen[old] = true;
            }
            s.rows = old_positions.iter().map(|&old| s.rows[old].clone()).collect();
            ((0..n).map(|i| s.handle(i)).collect(), s.bump())
        };
        self.publish(rev, ListChangeKind::Reordered { order, old_positions: old_positions.to_vec() });
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_changed(&ListChange<T>) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }
}
