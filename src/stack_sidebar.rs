//! Scrolling sidebar (`StackSidebar`) bound to a `Stack`.

use crate::css::CssState;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::list_box::{ListBox, ListBoxRow};
use crate::list_selection::ListSelectionMode;
use crate::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use crate::signal::{HandlerId, Signal};
use crate::stack::{Stack, StackChildId};
use crate::style_context::StyleContext;
use crate::widget::{Label, WidgetChange, WidgetError, WidgetState};
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

fn source(error: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("stack sidebar: source: {:?}", error.to_string()))
}

struct PageRow { row: ListBoxRow, label: Label, style: StyleContext }

struct Binding { stack: Stack, changed: HandlerId, child: HandlerId }
impl Drop for Binding {
    fn drop(&mut self) {
        self.stack.disconnect_changed(self.changed);
        self.stack.disconnect_child_property_notified(self.child);
    }
}

struct Inner {
    body: ScrolledWindow,
    list: ListBox,
    style: StyleContext,
    binding: RefCell<Option<Binding>>,
    rows: RefCell<BTreeMap<StackChildId, PageRow>>,
    syncing: Cell<bool>,
    selecting: Cell<bool>,
    pending: Cell<bool>,
    changed: Signal<StackSidebar>,
    handlers: Cell<[Option<HandlerId>; 2]>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let [selected, destroyed] = self.handlers.take();
        if let Some(h) = selected { self.list.disconnect(h); }
        if let Some(h) = destroyed { self.body.widget().disconnect_changed(h); }
    }
}

#[derive(Clone)]
pub struct StackSidebar(Rc<Inner>);

impl WidgetObject for StackSidebar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.forall_children() }
}

impl StackSidebar {
    pub fn new() -> Result<Self, ToolkitError> {
        let list = ListBox::new();
        list.set_selection_mode(ListSelectionMode::Single).map_err(source)?;
        list.widget().set_visible(true).map_err(source)?;
        let body = ScrolledWindow::new().map_err(source)?;
        body.widget().set_constructed_type("GtkStackSidebar", "stacksidebar");
        body.set_policies(ScrolledWindowPolicies { horizontal: ScrolledWindowPolicy::Never, vertical: ScrolledWindowPolicy::Automatic }).map_err(source)?;
        body.set_child(Some(OwnedWidget::new(list.clone()))).map_err(source)?;
        let style = StyleContext::new(&body.widget(), "stacksidebar", None, &["sidebar"], CssState::default()).map_err(source)?;
        let sidebar = Self(Rc::new(Inner {
            body, list, style,
            binding: RefCell::new(None), rows: RefCell::new(BTreeMap::new()),
            syncing: Cell::new(false), selecting: Cell::new(false), pending: Cell::new(false),
            changed: Signal::new(), handlers: Cell::new([None; 2]),
        }));
        let weak = Rc::downgrade(&sidebar.0);
        let selected = sidebar.0.list.connect_row_selected(move |sel| {
            if let Some(inner) = weak.upgrade().filter(|i| !i.selecting.get()) {
                let _ = StackSidebar(inner).row_selected(sel.as_ref());
            }
        });
        let weak = Rc::downgrade(&sidebar.0);
        let destroyed = sidebar.widget().connect_changed(move |change| {
            if let (WidgetChange::Destroyed, Some(inner)) = (change, weak.upgrade()) {
                drop(inner.binding.borrow_mut().take());
                drop(std::mem::take(&mut *inner.rows.borrow_mut()));
            }
        }).map_err(|err| ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("stack sidebar: widget: {err:?}")))?;
        sidebar.0.handlers.set([Some(selected), Some(destroyed)]);
        Ok(sidebar)
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn body(&self) -> ScrolledWindow { self.0.body.clone() }
    pub fn list(&self) -> ListBox { self.0.list.clone() }
    pub fn style_context(&self) -> StyleContext { self.0.style.clone() }
    pub fn get_stack(&self) -> Option<Stack> { self.0.binding.borrow().as_ref().map(|b| b.stack.clone()) }

    pub fn set_stack(&self, stack: Option<&Stack>) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Err(source("destroyed sidebar")); }
        if match (self.get_stack(), stack) { (None, None) => true, (Some(a), Some(b)) => a.widget().shares_state_with(&b.widget()), _ => false } {
            return Ok(());
        }
        drop(self.0.binding.borrow_mut().take());
        let rows = std::mem::take(&mut *self.0.rows.borrow_mut());
        let selecting = self.0.selecting.replace(true);
        let removed = rows.values().try_for_each(|e| self.remove_row(&e.row));
        self.0.selecting.set(selecting);
        removed?;
        if let Some(stack) = stack {
            let w1 = Rc::downgrade(&self.0);
            let changed = stack.connect_changed(move |_| { if let Some(i) = w1.upgrade() { let _ = StackSidebar(i).synchronize(); } });
            let w2 = Rc::downgrade(&self.0);
            let child = stack.connect_child_property_notified(move |_| { if let Some(i) = w2.upgrade() { let _ = StackSidebar(i).synchronize(); } });
            self.0.binding.replace(Some(Binding { stack: stack.clone(), changed, child }));
        }
        self.synchronize()?;
        self.widget().notify_property("stack");
        self.0.changed.emit(self);
        Ok(())
    }

    pub fn get_property(&self, name: &str) -> Result<Option<Stack>, ToolkitError> {
        if name == "stack" { Ok(self.get_stack()) } else { Err(source("unknown sidebar property")) }
    }
    pub fn set_property(&self, name: &str, value: Option<&Stack>) -> Result<(), ToolkitError> {
        if name == "stack" { self.set_stack(value) } else { Err(source("unknown sidebar property")) }
    }

    crate::signal_methods! {
        pub connect connect_changed(&StackSidebar) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
    }

    fn row_selected(&self, row: Option<&ListBoxRow>) -> Result<(), ToolkitError> {
        let Some(row) = row else { return Ok(()); };
        let page = self.0.rows.borrow().iter().find(|(_, e)| e.row.same_row(row)).map(|(id, _)| *id);
        if let (Some(stack), Some(page)) = (self.get_stack(), page) {
            stack.set_visible_child(page).map_err(source)?;
        }
        Ok(())
    }

    fn remove_row(&self, row: &ListBoxRow) -> Result<(), ToolkitError> {
        if self.0.list.rows().iter().any(|o| o.same_row(row)) { self.0.list.remove(row).map_err(source)?; }
        Ok(())
    }

    pub fn synchronize(&self) -> Result<(), ToolkitError> {
        if self.0.syncing.replace(true) { self.0.pending.set(true); return Ok(()); }
        let selecting = self.0.selecting.replace(true);
        let result = loop {
            self.0.pending.set(false);
            let r = self.synchronize_once();
            if r.is_err() || !self.0.pending.get() { break r; }
        };
        self.0.selecting.set(selecting);
        self.0.syncing.set(false);
        result
    }

    fn synchronize_once(&self) -> Result<(), ToolkitError> {
        let Some(stack) = self.get_stack() else { return Ok(()); };
        let snapshot = stack.snapshot();
        let obsolete: Vec<_> = self.0.rows.borrow().keys()
            .filter(|id| !snapshot.children.iter().any(|c| c.id == **id)).copied().collect();
        for id in obsolete {
            let entry = self.0.rows.borrow_mut().remove(&id);
            if let Some(e) = entry { self.remove_row(&e.row)?; }
        }
        let mut order = Vec::new();
        for (pos, page) in snapshot.children.iter().enumerate() {
            let existing = self.0.rows.borrow().get(&page.id).map(|e| (e.row.clone(), e.label.clone(), e.style.clone()));
            let (row, label, style) = match existing {
                Some(e) => e,
                None => {
                    let label = Label::new("");
                    label.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
                    label.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
                    label.widget().set_visible(true).map_err(source)?;
                    let row = self.0.list.insert(OwnedWidget::new(label.clone()), pos as i32).map_err(source)?;
                    let style = StyleContext::new(&row.widget(), "row", None, &[], CssState::default()).map_err(source)?;
                    self.0.rows.borrow_mut().insert(page.id, PageRow { row: row.clone(), label: label.clone(), style: style.clone() });
                    (row, label, style)
                }
            };
            label.set_text(page.title.as_deref().unwrap_or("")).map_err(source)?;
            row.widget().set_visible(page.public_visible && page.title.is_some()).map_err(source)?;
            if page.needs_attention { style.add_class("needs-attention").map_err(source)?; } else { style.remove_class("needs-attention"); }
            order.push((row.downgrade(), pos));
        }
        self.0.list.set_sort_func(Some(Rc::new(move |left, right| {
            let pos = |r: &ListBoxRow| order.iter().find(|(o, _)| o.upgrade().is_some_and(|o| o.same_row(r))).map_or(usize::MAX, |(_, p)| *p);
            pos(left).cmp(&pos(right))
        }))).map_err(source)?;
        let row = snapshot.visible_child.and_then(|id| self.0.rows.borrow().get(&id).map(|e| e.row.clone()));
        self.0.list.select_row(row.as_ref()).map_err(source)
    }
}
