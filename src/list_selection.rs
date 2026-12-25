//! Stable-handle flat-list selection policy and committed change events.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::list_model::{ListModel, ListRowHandle, ListRowSnapshot};
use crate::signal::{HandlerId, Signal};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListSelectionMode { None, Single, Browse, Multiple }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListSelectionChangeKind { SelectionChanged, ModeChanged, ModelChanged, ModelReplaced }

#[derive(Debug)]
pub struct ListSelectionChange<T> {
    pub kind: ListSelectionChangeKind,
    pub before: Vec<ListRowHandle>,
    pub rows: Vec<ListRowSnapshot<T>>,
}
impl<T> Clone for ListSelectionChange<T> {
    fn clone(&self) -> Self { Self { kind: self.kind, before: self.before.clone(), rows: self.rows.clone() } }
}

struct State<T> {
    model: ListModel<T>,
    source_handler: Option<HandlerId>,
    mode: ListSelectionMode,
    selected: BTreeSet<ListRowHandle>,
    order: Vec<ListRowHandle>,
}

#[doc(hidden)]
pub struct Inner<T> { state: RefCell<State<T>>, changed: Signal<ListSelectionChange<T>> }
impl<T> Drop for Inner<T> {
    fn drop(&mut self) {
        let s = self.state.get_mut();
        if let Some(h) = s.source_handler.take() { s.model.disconnect_changed(h); }
    }
}

fn normalize<T>(rows: Vec<ListRowSnapshot<T>>, mode: ListSelectionMode, selected: &mut BTreeSet<ListRowHandle>) -> Vec<ListRowSnapshot<T>> {
    let fallback = (mode == ListSelectionMode::Browse).then(|| rows.first().cloned()).flatten();
    let mut res = Vec::new();
    for row in rows {
        let ok = selected.contains(&row.handle) && match mode {
            ListSelectionMode::None => false,
            ListSelectionMode::Single | ListSelectionMode::Browse => res.is_empty(),
            ListSelectionMode::Multiple => true,
        };
        if ok { res.push(row); }
    }
    if res.is_empty() { res.extend(fallback); }
    *selected = res.iter().map(|r| r.handle).collect();
    res
}

pub struct ListSelection<T> { inner: Rc<Inner<T>> }
impl<T> Clone for ListSelection<T> { fn clone(&self) -> Self { Self { inner: self.inner.clone() } } }
impl<T> crate::handle::RcHandle for ListSelection<T> {
    type Inner = Inner<T>;
    fn as_rc(&self) -> &Rc<Self::Inner> { &self.inner }
    fn from_rc(inner: Rc<Self::Inner>) -> Self { Self { inner } }
}
pub type WeakListSelection<T> = crate::handle::WeakHandle<ListSelection<T>>;

impl<T: 'static> ListSelection<T> {
    pub fn new(model: ListModel<T>, mode: ListSelectionMode) -> Self {
        let mut selected = BTreeSet::new();
        let order = normalize(model.rows(), mode, &mut selected).iter().map(|r| r.handle).collect();
        let sel = Self {
            inner: Rc::new(Inner {
                state: RefCell::new(State { model, source_handler: None, mode, selected, order }),
                changed: Signal::new(),
            }),
        };
        sel.attach_source();
        sel
    }

    fn attach_source(&self) {
        let weak = Rc::downgrade(&self.inner);
        let h = self.model().connect_changed(move |_| {
            if let Some(inner) = weak.upgrade() {
                let s = Self { inner };
                let mode = s.mode();
                s.update(mode, |_| {}, ListSelectionChangeKind::ModelChanged, true);
            }
        });
        self.inner.state.borrow_mut().source_handler = Some(h);
    }

    fn update(&self, mode: ListSelectionMode, edit: impl FnOnce(&mut BTreeSet<ListRowHandle>), kind: ListSelectionChangeKind, force: bool) {
        let (before, rows) = {
            let mut s = self.inner.state.borrow_mut();
            let mut selected = std::mem::take(&mut s.selected);
            edit(&mut selected);
            let rows = normalize(s.model.rows(), mode, &mut selected);
            let order: Vec<_> = rows.iter().map(|r| r.handle).collect();
            let changed = s.mode != mode || s.order != order;
            s.selected = selected;
            s.mode = mode;
            let before = std::mem::replace(&mut s.order, order);
            if !force && !changed { return; }
            (before, rows)
        };
        self.inner.changed.emit(&ListSelectionChange { kind, before, rows });
    }

    pub fn model(&self) -> ListModel<T> { self.inner.state.borrow().model.clone() }

    pub fn set_model(&self, model: ListModel<T>) {
        let (old, h) = {
            let mut s = self.inner.state.borrow_mut();
            (std::mem::replace(&mut s.model, model), s.source_handler.take())
        };
        if let Some(h) = h { old.disconnect_changed(h); }
        drop(old);
        self.attach_source();
        let mode = self.mode();
        self.update(mode, |_| {}, ListSelectionChangeKind::ModelReplaced, true);
    }

    pub fn selected_rows(&self) -> Vec<ListRowSnapshot<T>> {
        let s = self.inner.state.borrow();
        let mut selected = s.selected.clone();
        normalize(s.model.rows(), s.mode, &mut selected)
    }
    pub fn is_selected(&self, h: ListRowHandle) -> Result<bool, ToolkitError> {
        self.model().get(h)?;
        Ok(self.selected_rows().iter().any(|r| r.handle == h))
    }
    pub fn mode(&self) -> ListSelectionMode { self.inner.state.borrow().mode }
    pub fn set_mode(&self, mode: ListSelectionMode) { self.update(mode, |_| {}, ListSelectionChangeKind::ModeChanged, false); }
    fn change(&self, edit: impl FnOnce(&mut BTreeSet<ListRowHandle>)) {
        let mode = self.mode();
        self.update(mode, edit, ListSelectionChangeKind::SelectionChanged, false);
    }

    pub fn select(&self, h: ListRowHandle) -> Result<(), ToolkitError> {
        self.model().get(h)?;
        let mode = self.mode();
        if mode == ListSelectionMode::None { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "list selection: selection disabled")); }
        self.change(|sel| { if mode != ListSelectionMode::Multiple { sel.clear(); } sel.insert(h); });
        Ok(())
    }
    pub fn unselect(&self, h: ListRowHandle) -> Result<(), ToolkitError> {
        self.model().get(h)?;
        self.change(|sel| { sel.remove(&h); });
        Ok(())
    }

    fn range(&self, first: ListRowHandle, last: ListRowHandle) -> Result<Vec<ListRowHandle>, ToolkitError> {
        let model = self.model();
        let (a, b) = (model.get(first)?.index, model.get(last)?.index);
        Ok(model.rows()[a.min(b)..=a.max(b)].iter().map(|r| r.handle).collect())
    }
    pub fn select_range(&self, first: ListRowHandle, last: ListRowHandle) -> Result<(), ToolkitError> {
        let range = self.range(first, last)?;
        if self.mode() != ListSelectionMode::Multiple { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "list selection: multiple required")); }
        self.change(|sel| sel.extend(range));
        Ok(())
    }
    pub fn unselect_range(&self, first: ListRowHandle, last: ListRowHandle) -> Result<(), ToolkitError> {
        let range = self.range(first, last)?;
        self.change(|sel| { for h in &range { sel.remove(h); } });
        Ok(())
    }
    pub fn select_all(&self) -> Result<(), ToolkitError> {
        if self.mode() != ListSelectionMode::Multiple { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "list selection: multiple required")); }
        let rows = self.model().rows();
        self.change(|sel| sel.extend(rows.iter().map(|r| r.handle)));
        Ok(())
    }
    pub fn unselect_all(&self) { self.change(BTreeSet::clear); }
    pub fn downgrade(&self) -> WeakListSelection<T> { crate::handle::RcHandle::downgrade(self) }

    crate::signal_methods! {
        pub connect connect_changed(&ListSelectionChange<T>) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }
}
