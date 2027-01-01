//! Module: hex_toolkit.list_box
//! Purpose: Own ordered row bodies, filtered headers, and selection/activation actions.

use crate::accessibility::AccessibleRole;
use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::container::{CssBoxExtents, draw_container_children, draw_css_box, realize_own_window, wait_window};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{
    ClassHandlerSlot, ControllerError, ControllerKeyEvent, EventController, EventControllerClass,
    EventControllerKey, EventControllerMotion, PropagationPhase,
};
use crate::flow_box::{SelectionMasks, selection_masks};
use crate::gdk_event::{GDK_BUTTON_PRIMARY, GdkEvent, GdkEventMask, GdkEventType};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::gesture::{Gesture, GestureMultiPress, GesturePress};
use crate::handle::{RcHandle, WeakHandle};
use crate::list_model::{ListModel, ListRowHandle};
use crate::list_selection::ListSelectionMode;
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    WidgetChange, WidgetClass, WidgetCssChildLease, WidgetCssChildrenOwner, WidgetDraw,
    WidgetError, WidgetFocusDirection, WidgetFocusRequest, WidgetNativeClassFuture, WidgetState,
    WidgetStateFlags,
};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{NO_WIDGET_BASELINE, WidgetAxisSize, WidgetLayoutAxis, WidgetRequestMode};
use crate::widget_object::{
    OwnedWidget, WidgetActivationConnection, WidgetActivationObserver, WidgetActivationReceipt,
    WidgetObject,
};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::fmt;
use std::rc::{Rc, Weak};

pub(crate) const LIST_BOX_DRAG_HIGHLIGHT_WIDTH: u32 = 1;
pub(crate) const LIST_BOX_DEFAULT_PAGE_INCREMENT: f64 = 100.0;
const LIST_BOX_NATIVE_EVENTS: GdkEventMask = GdkEventMask::ENTER_NOTIFY
    .union(GdkEventMask::LEAVE_NOTIFY)
    .union(GdkEventMask::POINTER_MOTION)
    .union(GdkEventMask::BUTTON_PRESS)
    .union(GdkEventMask::BUTTON_RELEASE);
const LIST_BOX_ACCESSIBLE_ROLE: AccessibleRole = AccessibleRole(96);
const LIST_ROW_ACCESSIBLE_ROLE: AccessibleRole = AccessibleRole(31);
const INVALID_SIZE: WidgetAxisSize = WidgetAxisSize { minimum: -1, natural: -1 };
const EMPTY_SIZE: WidgetAxisSize = WidgetAxisSize { minimum: 0, natural: 0 };

fn foreign_row() -> ToolkitError { ToolkitError::new(ErrorDomain::Model, ErrorKind::ForeignChild, "list box: foreign row") }
fn already_parented() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented") }
fn stale_native() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation") }
fn hierarchy_unavailable() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable") }
fn invalid_request() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request") }
fn accessible_error(e: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("list box: accessibility: {:?}", e.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListBoxMovementStep { BufferEnds, DisplayLines, Pages }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListBoxAction { ActivateCursorRow, ToggleCursorRow, MoveCursor }

#[derive(Clone)]
pub struct ListBoxActionRequest {
    pub list: ListBox,
    pub action: ListBoxAction,
    pub step: ListBoxMovementStep,
    pub count: i32,
    pub extend: bool,
    pub modify: bool,
}

#[derive(Clone, Copy, Default)]
struct RowBand { y: i32, height: i32 }

impl RowBand {
    fn compare(self, y: i32) -> Ordering {
        if y < self.y { Ordering::Greater }
        else if i64::from(y) >= i64::from(self.y) + i64::from(self.height) { Ordering::Less }
        else { Ordering::Equal }
    }
}

fn owning_body(w: OwnedWidget) -> Result<OwnedWidget, WidgetError> {
    if w.downcast_ref::<WidgetState>().is_some() { w.widget_state().capture_owning_body() } else { Ok(w) }
}
fn same_widget(a: &OwnedWidget, b: &OwnedWidget) -> bool { a.widget_state().shares_state_with(&b.widget_state()) }
fn shown(row: &ListBoxRow) -> bool { let w = row.widget(); w.is_visible() && w.is_child_visible() }

#[doc(hidden)]
pub struct RowInner {
    body: WidgetBox,
    child: RefCell<Option<(WidgetBoxChildId, OwnedWidget)>>,
    header: RefCell<Option<OwnedWidget>>,
    parent: RefCell<Option<WeakListBox>>,
    activatable: Cell<bool>,
    selectable: Cell<bool>,
    selected: Cell<bool>,
    activated: Signal<ListBoxRow>,
    destroy_handler: Cell<Option<HandlerId>>,
    band: Cell<RowBand>,
}

impl Drop for RowInner {
    fn drop(&mut self) { if let Some(h) = self.destroy_handler.take() { self.body.widget().disconnect_changed(h); } }
}

#[derive(Clone)]
pub struct ListBoxRow(Rc<RowInner>);

crate::impl_rc_handle!(ListBoxRow => RowInner);
pub(crate) type WeakListBoxRow = WeakHandle<ListBoxRow>;

impl WidgetObject for ListBoxRow {
    fn activation_signal(&self) -> Option<&'static str> { Some("activate") }
    fn emit_activation(&self) -> Option<WidgetActivationReceipt> { Some(WidgetActivationReceipt::new(self.activate())) }
    fn connect_action_activation(&self, cb: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
        let src = self.clone();
        let h = self.connect_activate(move |_| cb());
        Ok(Some(WidgetActivationConnection::new(self.widget(), move || { src.disconnect_activate(h); })))
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.forall_children() }
}

impl Default for ListBoxRow { fn default() -> Self { Self::new() } }

impl ListBoxRow {
    pub fn new() -> Self {
        let row = Self(Rc::new_cyclic(|weak| RowInner {
            body: WidgetBox::with_internal_widget(
                WidgetState::with_builtin_class(Rc::new(ListRowWidgetClass(weak.clone())), "GtkListBoxRow", "row"),
                BoxOrientation::Vertical, 0,
            ),
            child: RefCell::new(None), header: RefCell::new(None), parent: RefCell::new(None),
            activatable: Cell::new(true), selectable: Cell::new(true), selected: Cell::new(false),
            activated: Signal::new(), destroy_handler: Cell::new(None), band: Cell::new(RowBand::default()),
        }));
        let w = row.downgrade();
        row.widget().set_owned_body_capture(move || w.upgrade().map(OwnedWidget::new)).expect("fresh ListBoxRow body");
        row.widget().set_can_focus(true).expect("fresh row is live");
        row.widget().style_class().set_accessible_role(LIST_ROW_ACCESSIBLE_ROLE);
        row.update_style().expect("fresh row style");
        let w = row.downgrade();
        let h = row.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) {
                if let Some(r) = w.upgrade() { r.0.child.take(); r.0.header.take(); r.0.activated.disconnect_all(); }
            }
        }).expect("fresh row destruction observer");
        row.0.destroy_handler.set(Some(h));
        row
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn downgrade(&self) -> WeakListBoxRow { RcHandle::downgrade(self) }
    pub fn same_row(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn child(&self) -> Option<OwnedWidget> { self.0.child.borrow().as_ref().map(|(_, c)| c.clone()) }
    pub fn header(&self) -> Option<OwnedWidget> { self.0.header.borrow().clone() }
    pub fn list_box(&self) -> Option<ListBox> { self.0.parent.borrow().as_ref().and_then(WeakListBox::upgrade) }
    pub fn activatable(&self) -> bool { self.0.activatable.get() }
    pub fn selectable(&self) -> bool { self.0.selectable.get() }
    pub fn is_selected(&self) -> bool { self.0.selected.get() }
    fn sync_selection_flag(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        if w.is_destroyed() { return Ok(()); }
        if self.is_selected() { w.set_state_flags(WidgetStateFlags::SELECTED, false) }
        else { w.unset_state_flags(WidgetStateFlags::SELECTED) }
    }
    pub fn set_activatable(&self, v: bool) -> Result<(), ToolkitError> { self.set_flag(&self.0.activatable, "activatable", false, v) }
    pub fn set_selectable(&self, v: bool) -> Result<(), ToolkitError> { self.set_flag(&self.0.selectable, "selectable", true, v) }
    pub fn set_header(&self, header: Option<OwnedWidget>) -> Result<(), ToolkitError> { self.0.header.replace(header.map(owning_body).transpose()?); Ok(()) }
    pub fn changed(&self) -> Result<(), ToolkitError> { self.list_box().map_or(Ok(()), |l| l.row_changed(self)) }

    pub fn set_child(&self, child: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        let child = child.map(owning_body).transpose()?;
        if let Some(c) = &child {
            if self.child().is_some_and(|cur| same_widget(&cur, c)) { return Ok(()); }
            if c.widget_state().has_container_parent() { return Err(already_parented()); }
        }
        if let Some((id, _)) = self.0.child.take() { self.0.body.remove(id)?; }
        if let Some(c) = child {
            let id = self.0.body.pack_start(c.clone(), false, true, 0)?;
            self.0.child.replace(Some((id, c)));
        }
        Ok(())
    }

    pub fn focus(&self, dir: WidgetFocusDirection) -> Result<bool, WidgetError> {
        use WidgetFocusDirection as D;
        let (w, child) = (self.widget(), self.child().map(|c| c.widget_state()));
        let enter = |ok: bool| match &child { Some(c) if ok => c.child_focus(dir), _ => Ok(false) };
        let left = matches!(dir, D::Left | D::TabBackward);
        if w.has_focus() { return enter(matches!(dir, D::Right | D::TabForward)); }
        if w.get_focus_child().is_some() {
            if enter(true)? { return Ok(true); }
            if !left { return Ok(false); }
        } else if enter(left)? { return Ok(true); }
        if let Some(list) = self.list_box() { let _ = list.focus_row(self); }
        Ok(true)
    }

    pub fn index(&self) -> i32 {
        self.list_box().and_then(|l| l.rows().iter().position(|r| r.same_row(self)))
            .and_then(|i| i32::try_from(i).ok()).unwrap_or(-1)
    }

    fn set_flag(&self, slot: &Cell<bool>, name: &'static str, clear_sel: bool, val: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if slot.get() == val { return Ok(()); }
        if clear_sel && !val && self.0.selected.replace(false) { self.widget().unset_state_flags(WidgetStateFlags::SELECTED)?; }
        slot.set(val);
        self.update_style()?;
        self.widget().notify_property(name);
        Ok(())
    }

    fn update_style(&self) -> Result<(), ToolkitError> {
        let can_sel = self.list_box().is_some_and(|l| l.selection_mode() != ListSelectionMode::None);
        let ctx = self.widget().get_style_context()?;
        if self.activatable() || (self.selectable() && can_sel) { ctx.add_class("activatable")?; } else { ctx.remove_class("activatable"); }
        Ok(())
    }

    pub fn activate(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let res = self.list_box().map_or(Ok(()), |l| l.select_and_activate(self));
        self.0.activated.emit(self);
        res
    }

    crate::signal_methods! {
        pub connect connect_activate(&ListBoxRow) => [0.activated];
        pub disconnect disconnect_activate => [0.activated];
    }
}

pub(crate) type ListBoxSortCallback = dyn Fn(&ListBoxRow, &ListBoxRow) -> Ordering;
pub(crate) type ListBoxFilterCallback = dyn Fn(&ListBoxRow) -> bool;
pub(crate) type ListBoxHeaderCallback = dyn Fn(&ListBoxRow, Option<&ListBoxRow>);

struct ChildAdmission { id: WidgetBoxChildId, css: WidgetCssChildLease, object: OwnedWidget, handler: HandlerId }
impl Drop for ChildAdmission { fn drop(&mut self) { self.object.widget_state().disconnect_changed(self.handler); } }

struct RowAdmission {
    row: ListBoxRow,
    object: OwnedWidget,
    css: WidgetCssChildLease,
    body_id: WidgetBoxChildId,
    header: Option<ChildAdmission>,
    handler: HandlerId,
}
impl Drop for RowAdmission { fn drop(&mut self) { self.row.widget().disconnect_changed(self.handler); } }

trait ListModelBinding { fn refresh(&self, list: &ListBox) -> Result<(), ToolkitError>; }
struct BoundListRow<T> { handle: ListRowHandle, value: Rc<T>, row: ListBoxRow }
type ListBoxFactory<T> = dyn Fn(&Rc<T>) -> Result<OwnedWidget, ToolkitError>;
struct TypedListBinding<T> {
    model: ListModel<T>,
    factory: Box<ListBoxFactory<T>>,
    rows: RefCell<Vec<BoundListRow<T>>>,
    handler: Cell<Option<HandlerId>>,
}
impl<T> Drop for TypedListBinding<T> {
    fn drop(&mut self) { if let Some(h) = self.handler.take() { self.model.disconnect_changed(h); } }
}

impl<T: 'static> ListModelBinding for TypedListBinding<T> {
    fn refresh(&self, list: &ListBox) -> Result<(), ToolkitError> {
        let source = self.model.rows();
        let mut wanted = Vec::with_capacity(source.len());
        for item in &source {
            let reuse = self.rows.borrow().iter()
                .find(|e| e.handle == item.handle && Rc::ptr_eq(&e.value, &item.value) && list.contains(&e.row))
                .map(|e| e.row.clone());
            wanted.push(match reuse {
                Some(row) => Ok(row),
                None => {
                    let w = (self.factory)(&item.value)?;
                    if w.widget_state().has_container_parent() { return Err(already_parented()); }
                    w.widget_state().set_visible(true)?;
                    Err(w)
                }
            });
        }
        let retired: Vec<_> = self.rows.borrow().iter()
            .filter(|e| !wanted.iter().any(|r| r.as_ref().is_ok_and(|r| r.same_row(&e.row))))
            .map(|e| e.row.clone()).collect();
        for row in retired {
            if list.contains(&row) { list.remove(&row)?; }
            row.widget().destroy();
            self.rows.borrow_mut().retain(|e| !e.row.same_row(&row));
        }
        let mut order = Vec::with_capacity(source.len());
        for (idx, (item, target)) in source.iter().zip(wanted).enumerate() {
            let row = match target {
                Ok(r) => r,
                Err(w) => {
                    let row = list.insert(w, idx as i32)?;
                    self.rows.borrow_mut().push(BoundListRow { handle: item.handle, value: item.value.clone(), row: row.clone() });
                    row
                }
            };
            order.push(row);
        }
        if list.0.sort.borrow().is_none() { list.reorder_rows(&order); }
        list.refresh_css_order()?;
        list.refresh_headers()?;
        list.reorder_bodies()?;
        list.widget().queue_resize()?;
        Ok(())
    }
}

struct ListNativeWindow(GdkWindow);
impl Drop for ListNativeWindow { fn drop(&mut self) { let _ = self.0.destroy_queued(); } }

#[derive(Default)]
struct ListControllers {
    key: RefCell<Option<EventControllerKey>>,
    drag: RefCell<Option<EventController>>,
    press: RefCell<Option<GestureMultiPress>>,
    motion: RefCell<Option<EventControllerMotion>>,
    prelight_row: RefCell<Option<WeakListBoxRow>>,
    active_row: RefCell<Option<WeakListBoxRow>>,
    active_row_active: Cell<bool>,
    in_widget: Cell<bool>,
}

#[doc(hidden)]
pub struct ListInner {
    body: WidgetBox,
    css_children: WidgetCssChildrenOwner,
    native_window: RefCell<Option<ListNativeWindow>>,
    rows: RefCell<Vec<RowAdmission>>,
    placeholder: RefCell<Option<ChildAdmission>>,
    selected_row: RefCell<Option<WeakListBoxRow>>,
    selection_mode: Cell<ListSelectionMode>,
    activate_single_click: Cell<bool>,
    sort: RefCell<Option<Rc<ListBoxSortCallback>>>,
    filter: RefCell<Option<Rc<ListBoxFilterCallback>>>,
    header: RefCell<Option<Rc<ListBoxHeaderCallback>>>,
    adjustment: RefCell<Option<Adjustment>>,
    selected: Signal<Option<ListBoxRow>>,
    selection_changed: Signal<ListBox>,
    activated: Signal<ListBoxRow>,
    select_all: Signal<ListBox>,
    unselect_all: Signal<ListBox>,
    actions: Signal<ListBoxActionRequest>,
    base_handler: Cell<Option<HandlerId>>,
    cursor: RefCell<Option<WeakListBoxRow>>,
    drag_highlight: RefCell<Option<ListBoxRow>>,
    model_binding: RefCell<Option<Rc<dyn ListModelBinding>>>,
    model_refreshing: Cell<bool>,
    model_dirty: Cell<bool>,
    input: ListControllers,
}

impl Drop for ListInner {
    fn drop(&mut self) {
        self.css_children.retire();
        if let Some(c) = self.input.drag.get_mut().take() { let _ = c.detach(); }
        if let Some(c) = self.input.key.get_mut().take() { let _ = c.controller().detach(); }
        if let Some(p) = self.input.press.get_mut().take() { let _ = p.controller().detach(); }
        if let Some(m) = self.input.motion.get_mut().take() { let _ = m.controller().detach(); }
        if let Some(h) = self.base_handler.take() { self.body.widget().disconnect_changed(h); }
        for a in self.rows.get_mut().drain(..) { a.row.0.parent.take(); }
    }
}

#[derive(Clone)]
pub struct ListBox(Rc<ListInner>);

crate::impl_rc_handle!(ListBox => ListInner);
pub(crate) type WeakListBox = WeakHandle<ListBox>;

impl WidgetObject for ListBox {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, c: &OwnedWidget) -> Result<(), ToolkitError> { self.insert(c.clone(), -1).map(drop).map_err(ToolkitError::class) }
    fn remove_child(&self, c: &OwnedWidget) -> Result<(), ToolkitError> {
        let t = c.widget_state();
        let row = self.rows().into_iter().find(|r| r.widget().shares_state_with(&t))
            .ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(&row).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.0.rows.borrow().iter().map(|e| e.object.clone()).collect()) }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let mut out = Vec::new();
        if let Some(p) = self.0.placeholder.borrow().as_ref() { out.push(p.object.clone()); }
        for e in self.0.rows.borrow().iter() {
            if let Some(h) = e.header.as_ref() { out.push(h.object.clone()); }
            out.push(e.object.clone());
        }
        Ok(out)
    }
}

impl Default for ListBox { fn default() -> Self { Self::new() } }

#[derive(Clone, Copy)]
enum PointerChange { Enter(f64), Motion(f64), Leave }
enum ListKeyBinding { Cursor(ListBoxAction, ListBoxMovementStep, i32), SelectAll, UnselectAll }

fn key_binding(event: &ControllerKeyEvent, masks: SelectionMasks) -> Option<ListKeyBinding> {
    use crate::accelerator::{ACCEL_CONTROL, ACCEL_SHIFT};
    use ListBoxAction::{ActivateCursorRow, MoveCursor, ToggleCursorRow};
    use ListBoxMovementStep::{BufferEnds, DisplayLines, Pages};
    let st = event.state & masks.default;
    let is = |ns: &[&str]| ns.iter().any(|n| crate::keysym::keyval_from_name(n) == event.keyval);
    if crate::keysym::lower_keyval(event.keyval) == crate::keysym::keyval_from_name("a") {
        if st == ACCEL_CONTROL { return Some(ListKeyBinding::SelectAll); }
        if st == ACCEL_CONTROL | ACCEL_SHIFT { return Some(ListKeyBinding::UnselectAll); }
    }
    if is(&["space", "KP_Space"]) && st == ACCEL_CONTROL { return Some(ListKeyBinding::Cursor(ToggleCursorRow, DisplayLines, 0)); }
    if is(&["Return", "ISO_Enter", "KP_Enter", "space", "KP_Space"]) && st == 0 { return Some(ListKeyBinding::Cursor(ActivateCursorRow, DisplayLines, 0)); }
    if ![0, masks.extend, masks.modify, masks.extend | masks.modify].contains(&st) { return None; }
    let (step, count) = if is(&["Up", "KP_Up"]) { (DisplayLines, -1) }
        else if is(&["Down", "KP_Down"]) { (DisplayLines, 1) }
        else if is(&["Home", "KP_Home"]) { (BufferEnds, -1) }
        else if is(&["End", "KP_End"]) { (BufferEnds, 1) }
        else if is(&["Page_Up", "KP_Page_Up"]) { (Pages, -1) }
        else if is(&["Page_Down", "KP_Page_Down"]) { (Pages, 1) }
        else { return None; };
    Some(ListKeyBinding::Cursor(MoveCursor, step, count))
}

impl ListBox {
    pub fn new() -> Self {
        let list = Self(Rc::new_cyclic(|weak| {
            let body = WidgetBox::with_internal_widget(
                WidgetState::with_builtin_class(Rc::new(ListWidgetClass(weak.clone())), "GtkListBox", "list"),
                BoxOrientation::Vertical, 0,
            );
            let css_children = body.widget().own_css_children().expect("fresh ListBox CSS authority");
            ListInner {
                body, css_children,
                native_window: RefCell::new(None), rows: RefCell::new(Vec::new()), placeholder: RefCell::new(None),
                selected_row: RefCell::new(None), selection_mode: Cell::new(ListSelectionMode::Single),
                activate_single_click: Cell::new(true), sort: RefCell::new(None), filter: RefCell::new(None),
                header: RefCell::new(None), adjustment: RefCell::new(None),
                selected: Signal::new(), selection_changed: Signal::new(), activated: Signal::new(),
                select_all: Signal::new(), unselect_all: Signal::new(), actions: Signal::new(),
                base_handler: Cell::new(None), cursor: RefCell::new(None), drag_highlight: RefCell::new(None),
                model_binding: RefCell::new(None), model_refreshing: Cell::new(false), model_dirty: Cell::new(false),
                input: ListControllers::default(),
            }
        }));
        let w = list.widget();
        w.set_has_window(true).expect("fresh ListBox window policy");
        let wk = list.downgrade();
        w.set_owned_body_capture(move || wk.upgrade().map(OwnedWidget::new)).expect("fresh ListBox body");
        let wk = list.downgrade();
        list.0.base_handler.set(Some(w.connect_changed(move |c| {
            if let Some(l) = wk.upgrade() {
                if matches!(c, WidgetChange::Destroyed) { l.cleanup(); }
                else if matches!(c, WidgetChange::Visible(_)) { let _ = l.invalidate_headers(); }
            }
        }).expect("fresh list box is live")));
        w.style_class().set_accessible_role(LIST_BOX_ACCESSIBLE_ROLE);
        let key = EventControllerKey::new(&w).expect("fresh list is live");
        key.controller().run_as_class_handler(ClassHandlerSlot::AfterChainUp);
        let wk = list.downgrade();
        key.connect_key_pressed(move |ev| wk.upgrade().is_some_and(|l| l.route_key(ev)));
        *list.0.input.key.borrow_mut() = Some(key);
        list.install_pointer_controllers();
        let drag = EventController::with_class(&w, Rc::new(ListDragLifecycle(list.downgrade()))).expect("fresh list drag controller");
        drag.set_propagation_phase(PropagationPhase::Target).expect("fresh list drag target phase");
        list.0.input.drag.replace(Some(drag));
        list
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn downgrade(&self) -> WeakListBox { RcHandle::downgrade(self) }
    pub fn rows(&self) -> Vec<ListBoxRow> { self.0.rows.borrow().iter().map(|e| e.row.clone()).collect() }
    pub fn selected_row(&self) -> Option<ListBoxRow> { self.0.selected_row.borrow().as_ref().and_then(WeakListBoxRow::upgrade) }
    pub fn selected_rows(&self) -> Vec<ListBoxRow> { self.rows().into_iter().filter(ListBoxRow::is_selected).collect() }
    pub fn selection_mode(&self) -> ListSelectionMode { self.0.selection_mode.get() }
    pub fn activate_on_single_click(&self) -> bool { self.0.activate_single_click.get() }
    pub fn adjustment(&self) -> Option<Adjustment> { self.0.adjustment.borrow().clone() }
    pub fn prepend(&self, child: OwnedWidget) -> Result<ListBoxRow, ToolkitError> { self.insert(child, 0) }
    pub fn remove(&self, row: &ListBoxRow) -> Result<(), ToolkitError> { self.remove_inner(row, false) }
    pub fn select_and_activate(&self, row: &ListBoxRow) -> Result<(), ToolkitError> { self.select_and_activate_full(row, true) }
    pub fn set_adjustment(&self, adj: Option<Adjustment>) { if !self.widget().is_destroyed() { self.0.adjustment.replace(adj); } }
    pub fn set_sort_func(&self, cb: Option<Rc<ListBoxSortCallback>>) -> Result<(), ToolkitError> { self.0.sort.replace(cb); self.invalidate_sort() }
    pub fn set_filter_func(&self, cb: Option<Rc<ListBoxFilterCallback>>) -> Result<(), ToolkitError> { self.0.filter.replace(cb); self.invalidate_filter() }
    pub fn set_header_func(&self, cb: Option<Rc<ListBoxHeaderCallback>>) -> Result<(), ToolkitError> { self.0.header.replace(cb); self.invalidate_headers() }
    pub fn invalidate_sort(&self) -> Result<(), ToolkitError> { if self.refresh_sort() { self.refresh_css_order()?; } self.invalidate_headers() }
    pub fn invalidate_filter(&self) -> Result<(), ToolkitError> { self.refresh_filter()?; self.invalidate_headers() }
    pub fn invalidate_headers(&self) -> Result<(), ToolkitError> { self.refresh_headers()?; self.reorder_bodies() }
    pub fn unbind_model(&self) -> Result<(), ToolkitError> { self.0.model_binding.replace(None); self.clear_rows() }
    pub fn row_at_index(&self, i: i32) -> Option<ListBoxRow> { self.0.rows.borrow().get(usize::try_from(i).ok()?).map(|e| e.row.clone()) }
    pub fn row_at_y(&self, y: i32) -> Option<ListBoxRow> {
        let rows = self.0.rows.borrow();
        rows.binary_search_by(|e| e.row.0.band.get().compare(y)).ok().map(|i| rows[i].row.clone())
    }
    pub fn cursor_row(&self) -> Option<ListBoxRow> {
        self.0.cursor.borrow().as_ref().and_then(WeakListBoxRow::upgrade).filter(|r| self.contains(r) && shown(r))
    }
    fn contains(&self, row: &ListBoxRow) -> bool { row.list_box().is_some_and(|l| Rc::ptr_eq(&l.0, &self.0)) }
    fn admitted(&self, row: &ListBoxRow) -> Result<(), ToolkitError> { if self.contains(row) { Ok(()) } else { Err(foreign_row()) } }
    fn active_row(&self) -> Option<ListBoxRow> { self.0.input.active_row.borrow().as_ref().and_then(WeakListBoxRow::upgrade) }

    pub fn bind_model<T: 'static>(&self, model: &ListModel<T>, factory: impl Fn(&Rc<T>) -> Result<OwnedWidget, ToolkitError> + 'static) -> Result<(), ToolkitError> {
        let b = Rc::new(TypedListBinding { model: model.clone(), factory: Box::new(factory), rows: RefCell::new(Vec::new()), handler: Cell::new(None) });
        let w = self.downgrade();
        b.handler.set(Some(model.connect_changed(move |_| { if let Some(l) = w.upgrade() { let _ = l.refresh_bound_model(); } })));
        self.0.model_binding.replace(Some(b));
        self.clear_rows()?;
        self.refresh_bound_model()
    }

    fn clear_rows(&self) -> Result<(), ToolkitError> {
        for r in self.rows() { self.remove(&r)?; r.widget().destroy(); }
        Ok(())
    }

    fn refresh_bound_model(&self) -> Result<(), ToolkitError> {
        self.0.model_dirty.set(true);
        if self.0.model_refreshing.replace(true) { return Ok(()); }
        let res = loop {
            self.0.model_dirty.set(false);
            let Some(b) = self.0.model_binding.borrow().clone() else { break Ok(()); };
            let r = b.refresh(self);
            if !self.0.model_dirty.get() { break r; }
        };
        self.0.model_refreshing.set(false);
        res
    }

    pub fn insert(&self, child: OwnedWidget, position: i32) -> Result<ListBoxRow, ToolkitError> {
        let child = owning_body(child)?;
        let supplied = match child.downcast_ref::<ListBoxRow>() {
            Some(r) => Some(r.clone()),
            None => child.widget_state().capture_typed_owned_body::<ListBoxRow>()?.and_then(|b| b.downcast_ref::<ListBoxRow>().cloned()),
        };
        let (row, object) = match supplied {
            Some(r) => (r, child),
            None => { let r = ListBoxRow::new(); r.set_child(Some(child))?; r.widget().set_visible(true)?; (r.clone(), OwnedWidget::new(r)) }
        };
        if row.list_box().is_some() || row.widget().has_container_parent() { return Err(already_parented()); }
        // A reused row must not bring a selection from a different list.
        if row.0.selected.replace(false) { row.sync_selection_flag()?; }
        let pos = self.insertion_position(&row, position);
        let prev_css = pos.checked_sub(1).and_then(|i| Some(self.0.rows.borrow().get(i)?.css.id()));
        let (wl, wr) = (self.downgrade(), row.downgrade());
        let handler = row.widget().connect_changed(move |c| {
            if let (Some(l), Some(r)) = (wl.upgrade(), wr.upgrade()) {
                if matches!(c, WidgetChange::Destroyed) { let _ = l.remove_inner(&r, true); }
                else if matches!(c, WidgetChange::Visible(_)) { let _ = l.invalidate_headers(); }
            }
        })?;
        let admitted = self.0.css_children.admit_after(&row.widget(), prev_css).map_err(ToolkitError::from)
            .and_then(|css| match self.0.body.pack_start(object.clone(), false, true, 0) {
                Ok(id) => Ok((id, css)), Err(e) => { css.retire(); Err(e.into()) }
            });
        let (body_id, css) = match admitted { Ok(p) => p, Err(e) => { row.widget().disconnect_changed(handler); return Err(e); } };
        row.0.parent.replace(Some(self.downgrade()));
        {
            let mut rows = self.0.rows.borrow_mut();
            let idx = pos.min(rows.len());
            rows.insert(idx, RowAdmission { row: row.clone(), object, css, body_id, header: None, handler });
        }
        self.reorder_bodies()?;
        self.apply_row_filter(&row)?;
        row.update_style()?;
        self.update_placeholder()?;
        if self.widget().is_visible() {
            let cb = self.0.header.borrow().clone();
            self.update_header(&row, cb.as_ref())?;
            if let Some(next) = self.next_visible_row(&row) { self.update_header(&next, cb.as_ref())?; }
            self.reorder_bodies()?;
        }
        self.widget().queue_resize()?;
        Ok(row)
    }

    fn remove_inner(&self, row: &ListBoxRow, destroyed: bool) -> Result<(), ToolkitError> {
        let Some(index) = self.0.rows.borrow().iter().position(|e| e.row.same_row(row)) else {
            return if destroyed { Ok(()) } else { Err(foreign_row()) };
        };
        let adm = self.0.rows.borrow_mut().remove(index);
        adm.css.retire();
        row.0.parent.take();
        if self.selected_row().is_some_and(|s| s.same_row(row)) { self.0.selected_row.take(); }
        self.retire_pointer_row(row)?;
        if let Some(h) = adm.header.as_ref() { h.css.retire(); let _ = self.0.body.remove(h.id); }
        let _ = self.0.body.remove(adm.body_id);
        row.0.header.take();
        drop(adm);
        if self.widget().is_destroyed() || self.widget().is_in_destruction() { return Ok(()); }
        if !destroyed { self.refresh_headers()?; self.reorder_bodies()?; }
        if row.is_selected() { self.emit_selection(None) } else { Ok(()) }
    }

    fn cleanup(&self) {
        self.0.css_children.retire();
        self.0.native_window.take();
        let _ = self.drag_unhighlight_row();
        self.0.model_binding.take();
        let rows = self.0.rows.take();
        self.0.selected_row.take();
        drop(self.0.placeholder.take());
        for a in rows { a.row.0.parent.take(); a.row.0.header.take(); }
        self.0.selected.disconnect_all(); self.0.selection_changed.disconnect_all();
        self.0.activated.disconnect_all(); self.0.select_all.disconnect_all();
        self.0.unselect_all.disconnect_all(); self.0.actions.disconnect_all();
    }

    fn clear_selection(&self) -> bool {
        if self.selection_mode() == ListSelectionMode::None { return false; }
        let mut dirty = false;
        for r in self.rows() { if r.selectable() { dirty |= r.0.selected.replace(false); } }
        self.0.selected_row.take();
        dirty
    }

    fn emit_selection(&self, sel: Option<ListBoxRow>) -> Result<(), ToolkitError> {
        self.synchronize_selection_flags()?;
        self.notify_selection(sel);
        Ok(())
    }

    fn notify_selection(&self, sel: Option<ListBoxRow>) {
        self.0.selected.emit(&sel);
        self.0.selection_changed.emit(self);
    }

    fn set_multiple_row(&self, row: &ListBoxRow, selected: bool) -> Result<(), ToolkitError> {
        row.0.selected.set(selected);
        row.sync_selection_flag()?;
        self.notify_selection(selected.then(|| row.clone()));
        Ok(())
    }

    // Commit both rows before publishing flags so observers see the new selection.
    fn replace_single_selection(&self, row: Option<&ListBoxRow>) -> Result<(), ToolkitError> {
        let old = self.0.selected_row.replace(row.map(ListBoxRow::downgrade)).and_then(|w| w.upgrade());
        if let Some(prev) = &old { prev.0.selected.set(false); }
        if let Some(next) = row { next.0.selected.set(true); }
        if let Some(prev) = old { prev.sync_selection_flag()?; }
        if let Some(next) = row { next.sync_selection_flag()?; }
        self.notify_selection(row.cloned());
        Ok(())
    }

    fn emit_selection_changed(&self) -> Result<(), ToolkitError> {
        self.synchronize_selection_flags()?;
        self.0.selection_changed.emit(self);
        Ok(())
    }

    fn synchronize_selection_flags(&self) -> Result<(), ToolkitError> {
        for r in self.rows() { r.sync_selection_flag()?; }
        Ok(())
    }

    pub fn select_row(&self, row: Option<&ListBoxRow>) -> Result<(), ToolkitError> {
        let Some(row) = row else {
            if self.selection_mode() == ListSelectionMode::Multiple {
                if self.clear_selection() { self.emit_selection(None)?; }
            } else if self.selected_row().is_some_and(|r| r.is_selected()) {
                self.replace_single_selection(None)?;
            }
            return Ok(());
        };
        self.admitted(row)?;
        if !row.selectable() || row.is_selected() || self.selection_mode() == ListSelectionMode::None { return Ok(()); }
        if self.selection_mode() != ListSelectionMode::Multiple { return self.replace_single_selection(Some(row)); }
        self.0.selected_row.replace(Some(row.downgrade()));
        self.set_multiple_row(row, true)
    }

    pub fn unselect_row(&self, row: &ListBoxRow) -> Result<(), ToolkitError> {
        self.admitted(row)?;
        if !row.is_selected() || self.selection_mode() == ListSelectionMode::None { return Ok(()); }
        if self.selection_mode() != ListSelectionMode::Multiple { return self.replace_single_selection(None); }
        self.set_multiple_row(row, false)
    }

    pub fn select_all(&self) -> Result<(), ToolkitError> {
        if self.selection_mode() != ListSelectionMode::Multiple || self.0.rows.borrow().is_empty() { return Ok(()); }
        for r in self.rows() { if r.selectable() && shown(&r) { r.0.selected.set(true); } }
        self.emit_selection_changed()
    }

    pub fn unselect_all(&self) -> Result<(), ToolkitError> {
        if self.selection_mode() == ListSelectionMode::Browse { return Ok(()); }
        self.select_row(None)
    }

    pub fn selected_foreach(&self, mut cb: impl FnMut(&ListBox, &ListBoxRow)) -> usize {
        let mut count = 0;
        for r in self.rows() { if self.contains(&r) && r.is_selected() { cb(self, &r); count += 1; } }
        count
    }

    pub fn set_selection_mode(&self, mode: ListSelectionMode) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let prev = self.selection_mode();
        if prev == mode { return Ok(()); }
        let dirty = (mode == ListSelectionMode::None || prev == ListSelectionMode::Multiple) && self.clear_selection();
        self.0.selection_mode.set(mode);
        for r in self.rows() { r.update_style()?; }
        self.widget().notify_property("selection-mode");
        if dirty { self.emit_selection(None)?; }
        Ok(())
    }

    pub fn set_activate_on_single_click(&self, v: bool) {
        if !self.widget().is_destroyed() && self.0.activate_single_click.replace(v) != v {
            self.widget().notify_property("activate-on-single-click");
        }
    }

    pub fn click_row(&self, row: &ListBoxRow, clicks: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        row.widget().ensure_interactive()?;
        self.admitted(row)?;
        self.0.input.active_row.take();
        self.press_row(row, clicks)?;
        self.release_row(clicks, false, false)
    }

    pub fn emit_select_all(&self) -> Result<(), ToolkitError> { self.widget().ensure_live()?; self.0.select_all.emit(self); self.select_all() }
    pub fn emit_unselect_all(&self) -> Result<(), ToolkitError> { self.widget().ensure_live()?; self.0.unselect_all.emit(self); self.unselect_all() }

    pub fn emit_cursor_action(&self, action: ListBoxAction, step: ListBoxMovementStep, count: i32, extend: bool, modify: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let req = ListBoxActionRequest { list: self.clone(), action, step, count, extend, modify };
        self.0.actions.emit(&req);
        match action {
            ListBoxAction::ActivateCursorRow => self.default_activate_cursor_row(),
            ListBoxAction::ToggleCursorRow => self.default_toggle_cursor_row(),
            ListBoxAction::MoveCursor => self.default_move_cursor(&req),
        }
    }

    pub fn default_activate_cursor_row(&self) -> Result<(), ToolkitError> {
        self.cursor_row().map_or(Ok(()), |r| self.select_and_activate(&r))
    }

    pub fn default_toggle_cursor_row(&self) -> Result<(), ToolkitError> {
        let Some(row) = self.cursor_row() else { return Ok(()); };
        if row.is_selected() && matches!(self.selection_mode(), ListSelectionMode::Single | ListSelectionMode::Multiple) {
            self.unselect_row(&row)
        } else { self.select_and_activate(&row) }
    }

    pub fn default_move_cursor(&self, req: &ListBoxActionRequest) -> Result<(), ToolkitError> {
        let (rows, cursor, count) = (self.rows(), self.cursor_row(), req.count);
        let idx = cursor.as_ref().and_then(|c| rows.iter().position(|r| r.same_row(c)));
        let foc = |r: &ListBoxRow| shown(r) && r.widget().is_effectively_sensitive();
        let target = match req.step {
            ListBoxMovementStep::BufferEnds if count < 0 => rows.iter().find(|r| foc(r)),
            ListBoxMovementStep::BufferEnds => rows.iter().rev().find(|r| foc(r)),
            ListBoxMovementStep::DisplayLines => idx.and_then(|mut i| {
                for _ in count..0 { i = rows[..i].iter().rposition(foc)?; }
                for _ in 0..count { i += 1 + rows[i + 1..].iter().position(foc)?; }
                rows.get(i)
            }),
            ListBoxMovementStep::Pages => idx.and_then(|i| self.page_target(&rows, i, count)),
        }.filter(|r| !cursor.as_ref().is_some_and(|c| c.same_row(r))).cloned();
        let Some(row) = target else {
            let (dir, tab) = if count < 0 { (WidgetFocusDirection::Up, WidgetFocusDirection::TabBackward) }
                else { (WidgetFocusDirection::Down, WidgetFocusDirection::TabForward) };
            if !self.widget().keynav_failed(dir)? { self.widget().get_toplevel()?.child_focus(tab)?; }
            return Ok(());
        };
        let (modify, extend) = self.current_selection_modifiers()?.unwrap_or((req.modify, req.extend));
        self.update_cursor(&row, true)?;
        if !modify { self.update_selection_full(&row, false, extend, true)?; }
        Ok(())
    }

    fn page_target<'a>(&self, rows: &'a [ListBoxRow], idx: usize, count: i32) -> Option<&'a ListBoxRow> {
        let page = self.adjustment().map_or(LIST_BOX_DEFAULT_PAGE_INCREMENT, |a| a.get_page_increment())
            .trunc().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i64;
        let last_y = i64::from(self.widget().allocation().height) - 1;
        let wanted = i64::from(rows[idx].0.band.get().y) + page * i64::from(count);
        let end = if wanted > last_y { last_y } else { wanted.max(0) };
        let hit = match i32::try_from(end).ok().and_then(|y| self.row_at_y(y)) {
            Some(h) => rows.iter().find(|r| r.same_row(&h)),
            None if count > 0 => rows[idx..].iter().rev().find(|r| shown(r)),
            None => rows.first(),
        }?;
        if !hit.same_row(&rows[idx]) { return Some(hit); }
        rows.get(if count < 0 { idx.saturating_sub(1) } else { idx + 1 }).or(Some(hit))
    }

    fn current_selection_modifiers(&self) -> Result<Option<(bool, bool)>, ToolkitError> {
        let Some(rt) = self.widget().current_event_runtime()? else { return Ok(None); };
        let Some(st) = rt.get_current_event_state() else { return Ok(Some((false, false))); };
        let m = selection_masks(&self.widget());
        Ok(Some((st & m.modify == m.modify, st & m.extend == m.extend)))
    }

    pub fn focus(&self, dir: WidgetFocusDirection) -> Result<bool, WidgetError> {
        use WidgetFocusDirection as D;
        let rows = self.rows();
        let foc = |r: &&ListBoxRow| shown(r) && r.widget().is_sensitive();
        let hdr = |r: &ListBoxRow| r.header().map(|h| h.widget_state());
        let (back, fwd) = (matches!(dir, D::Up | D::TabBackward), matches!(dir, D::Down | D::TabForward));
        let next = if let Some(focus) = self.widget().get_focus_child() {
            if focus.child_focus(dir)? { return Ok(true); }
            let ri = rows.iter().position(|r| r.widget().shares_state_with(&focus));
            let hi = rows.iter().position(|r| hdr(r).is_some_and(|h| h.shares_state_with(&focus)));
            if back {
                if let Some(o) = ri.and_then(|i| hdr(&rows[i])) { if o.child_focus(dir)? { return Ok(true); } }
                ri.or(hi).and_then(|i| rows[..i].iter().rev().find(foc))
            } else if fwd {
                ri.map(|i| i + 1).or(hi).and_then(|s| rows[s..].iter().find(foc))
            } else { None }.cloned()
        } else if back {
            self.selected_row().or_else(|| rows.iter().rev().find(foc).cloned())
        } else {
            self.selected_row().or_else(|| rows.iter().find(foc).cloned())
        };
        let Some(row) = next else { return Ok(matches!(dir, D::Up | D::Down) && self.widget().keynav_failed(dir)?); };
        if fwd { if let Some(h) = hdr(&row) { if h.child_focus(dir)? { return Ok(true); } } }
        row.widget().child_focus(dir)
    }

    fn focus_row(&self, row: &ListBoxRow) -> Result<(), ToolkitError> {
        if self.current_selection_modifiers()?.unwrap_or_default().0 { self.update_cursor(row, true) }
        else { self.update_selection_full(row, false, false, true) }
    }

    fn route_key(&self, ev: &ControllerKeyEvent) -> bool {
        let m = selection_masks(&self.widget());
        let Some(b) = key_binding(ev, m) else { return false; };
        let _ = match b {
            ListKeyBinding::Cursor(a, s, c) => self.emit_cursor_action(a, s, c, ev.state & m.extend == m.extend, ev.state & m.modify == m.modify),
            ListKeyBinding::SelectAll => self.emit_select_all(),
            ListKeyBinding::UnselectAll => self.emit_unselect_all(),
        };
        true
    }

    fn update_cursor(&self, row: &ListBoxRow, grab: bool) -> Result<(), ToolkitError> {
        self.0.cursor.replace(Some(row.downgrade()));
        if let Some(adj) = self.adjustment() {
            let a = row.widget().allocation();
            let (mut y, mut h) = (a.y, a.height);
            if let Some(hdr) = row.header().map(|x| x.widget_state()).filter(WidgetState::is_drawable) {
                let ha = hdr.allocation();
                y = ha.y; h = h.saturating_add(ha.height);
            }
            adj.clamp_page(f64::from(y), f64::from(y) + f64::from(h))
                .map_err(|e| ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("list box: adjustment: {e:?}")))?;
        }
        if grab { row.widget().grab_focus()?; }
        self.widget().get_accessible().map_err(accessible_error)?
            .notify_active_descendant(Some(&row.widget().get_accessible().map_err(accessible_error)?));
        Ok(())
    }

    fn update_selection_full(&self, row: &ListBoxRow, modify: bool, extend: bool, grab: bool) -> Result<(), ToolkitError> {
        self.update_cursor(row, grab)?;
        let mode = self.selection_mode();
        if mode == ListSelectionMode::None || !row.selectable() { return Ok(()); }
        match mode {
            ListSelectionMode::Multiple if extend => {
                let anchor = self.selected_row();
                self.clear_selection();
                let Some(anchor) = anchor else {
                    row.0.selected.set(true);
                    self.0.selected_row.replace(Some(row.downgrade()));
                    return self.emit_selection(Some(row.clone()));
                };
                self.select_all_between(&anchor, row);
                self.0.selected_row.replace(Some(anchor.downgrade()));
                self.emit_selection_changed()
            }
            ListSelectionMode::Multiple if modify => self.set_multiple_row(row, !row.is_selected()),
            ListSelectionMode::Single if modify && row.is_selected() => self.replace_single_selection(None),
            ListSelectionMode::Single | ListSelectionMode::Browse => self.replace_single_selection(Some(row)),
            _ => {
                self.clear_selection();
                row.0.selected.set(true);
                self.0.selected_row.replace(Some(row.downgrade()));
                self.emit_selection(Some(row.clone()))
            }
        }
    }

    fn select_all_between(&self, first: &ListBoxRow, last: &ListBoxRow) {
        let rows = self.rows();
        let pos = |t: &ListBoxRow| rows.iter().position(|r| r.same_row(t));
        let (Some(a), Some(b)) = (pos(first), pos(last)) else { return; };
        for r in &rows[a.min(b)..=a.max(b)] { if shown(r) && r.selectable() { r.0.selected.set(true); } }
    }

    fn activate_row(&self, row: &ListBoxRow) -> Result<(), ToolkitError> {
        if !row.activatable() { return Ok(()); }
        let w = row.widget_state();
        if w.action_binding_snapshot().is_some() { let _ = w.activate_bound_action(); return Ok(()); }
        self.0.activated.emit(row);
        Ok(())
    }

    fn select_and_activate_full(&self, row: &ListBoxRow, grab: bool) -> Result<(), ToolkitError> {
        self.admitted(row)?;
        self.select_row(Some(row))?;
        self.update_cursor(row, grab)?;
        self.activate_row(row)
    }

    fn install_pointer_controllers(&self) {
        let press = GestureMultiPress::new(&self.widget()).expect("fresh list press gesture");
        press.set_button(GDK_BUTTON_PRIMARY);
        press.set_touch_only(false);
        press.controller().set_propagation_phase(PropagationPhase::Bubble).expect("fresh list press phase");
        let w = self.downgrade();
        press.connect_pressed(move |ev| { if let Some(l) = w.upgrade() { let _ = l.multipress_pressed(ev); } });
        let w = self.downgrade();
        press.connect_released(move |ev| {
            if let Some(l) = w.upgrade() {
                if let Some(g) = l.0.input.press.borrow().as_ref().map(GestureMultiPress::gesture) {
                    let _ = l.multipress_released(&g, ev);
                }
            }
        });
        self.0.input.press.replace(Some(press));
        let motion = EventControllerMotion::new(&self.widget()).expect("fresh list motion");
        motion.controller().run_as_class_handler(ClassHandlerSlot::BeforeChainUp);
        let track = |l: &WeakListBox, c: PointerChange| { if let Some(l) = l.upgrade() { let _ = l.track_pointer(c); } };
        let (w1, w2, w3) = (self.downgrade(), self.downgrade(), self.downgrade());
        motion.connect_enter(move |p| track(&w1, PointerChange::Enter(p.y)));
        motion.connect_motion(move |p| track(&w2, PointerChange::Motion(p.y)));
        motion.connect_leave(move |_| track(&w3, PointerChange::Leave));
        self.0.input.motion.replace(Some(motion));
    }

    fn track_pointer(&self, change: PointerChange) -> Result<(), ToolkitError> {
        let y = match change {
            PointerChange::Enter(y) => { self.0.input.in_widget.set(true); Some(y) }
            PointerChange::Motion(y) if self.0.input.in_widget.get() => Some(y),
            PointerChange::Motion(_) => return Ok(()),
            PointerChange::Leave => { self.0.input.in_widget.set(false); None }
        };
        let row = y.and_then(|y| self.row_at_y(y as i32));
        self.update_prelight(row.as_ref())?;
        self.update_active(row.as_ref())
    }

    fn update_prelight(&self, row: Option<&ListBoxRow>) -> Result<(), ToolkitError> {
        let cur = self.0.input.prelight_row.borrow().as_ref().and_then(WeakListBoxRow::upgrade);
        let row = row.filter(|r| r.widget().is_effectively_sensitive());
        if match (&cur, row) { (None, None) => true, (Some(a), Some(b)) => a.same_row(b), _ => false } { return Ok(()); }
        if let Some(c) = cur { c.widget().unset_state_flags(WidgetStateFlags::PRELIGHT)?; }
        self.0.input.prelight_row.replace(row.map(ListBoxRow::downgrade));
        if let Some(r) = row { r.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false)?; }
        Ok(())
    }

    fn update_active(&self, row: Option<&ListBoxRow>) -> Result<(), ToolkitError> {
        let Some(active) = self.active_row() else { return Ok(()); };
        let val = row.is_some_and(|r| r.same_row(&active));
        if self.0.input.active_row_active.replace(val) == val { return Ok(()); }
        if val { active.widget().set_state_flags(WidgetStateFlags::ACTIVE, false)?; }
        else { active.widget().unset_state_flags(WidgetStateFlags::ACTIVE)?; }
        Ok(())
    }

    fn retire_pointer_row(&self, row: &ListBoxRow) -> Result<(), ToolkitError> {
        let eq = |s: &RefCell<Option<WeakListBoxRow>>| s.borrow().as_ref().and_then(WeakListBoxRow::upgrade).is_some_and(|c| c.same_row(row));
        if eq(&self.0.cursor) { self.0.cursor.take(); }
        if eq(&self.0.input.prelight_row) { self.0.input.prelight_row.take(); row.widget().unset_state_flags(WidgetStateFlags::PRELIGHT)?; }
        if eq(&self.0.input.active_row) { self.0.input.active_row.take(); row.widget().unset_state_flags(WidgetStateFlags::ACTIVE)?; }
        Ok(())
    }

    fn multipress_pressed(&self, p: &GesturePress) -> Result<(), ToolkitError> {
        self.0.input.active_row.take();
        self.row_at_y(p.position.y as i32).map_or(Ok(()), |r| self.press_row(&r, p.count))
    }

    fn press_row(&self, row: &ListBoxRow, count: u32) -> Result<(), ToolkitError> {
        if !row.widget().is_effectively_sensitive() { return Ok(()); }
        self.0.input.active_row.replace(Some(row.downgrade()));
        self.0.input.active_row_active.set(true);
        row.widget().set_state_flags(WidgetStateFlags::ACTIVE, false)?;
        if count == 2 && !self.activate_on_single_click() { self.activate_row(row)?; }
        Ok(())
    }

    fn multipress_released(&self, g: &Gesture, p: &GesturePress) -> Result<(), ToolkitError> {
        let ev = g.get_last_event(g.get_current_sequence());
        let st = ev.as_ref().and_then(|e| e.get_state()).unwrap_or(0);
        let touch = ev.and_then(|e| e.get_source_device()).is_some_and(|d| d.get_source() == crate::gdk_device::GdkInputSource::Touchscreen);
        let m = selection_masks(&self.widget());
        self.release_row(p.count, (st & m.modify == m.modify) != touch, st & m.extend == m.extend)
    }

    fn release_row(&self, count: u32, modify: bool, extend: bool) -> Result<(), ToolkitError> {
        let active = self.active_row().filter(|_| self.0.input.active_row_active.get());
        let res = match &active {
            Some(row) => {
                row.widget().unset_state_flags(WidgetStateFlags::ACTIVE)?;
                let grab = row.widget().focus_on_click();
                if count == 1 && self.activate_on_single_click() { self.select_and_activate_full(row, grab) }
                else { self.update_selection_full(row, modify, extend, grab) }
            }
            None => Ok(()),
        };
        if let Some(r) = self.0.input.active_row.take().and_then(|r| r.upgrade()) {
            if self.0.input.active_row_active.replace(false) { r.widget().unset_state_flags(WidgetStateFlags::ACTIVE)?; }
        }
        res
    }

    pub fn connect_cursor_action(&self, action: ListBoxAction, cb: impl Fn(&ListBoxActionRequest) + 'static) -> HandlerId {
        self.0.actions.connect(move |r| { if r.action == action { cb(r); } })
    }

    pub fn drag_highlight_row(&self, row: &ListBoxRow) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.admitted(row)?;
        if self.0.drag_highlight.borrow().as_ref().is_some_and(|c| c.same_row(row)) { return Ok(()); }
        self.drag_unhighlight_row()?;
        self.0.drag_highlight.replace(Some(row.clone()));
        row.widget().set_state_flags(WidgetStateFlags::DROP_ACTIVE, false)?;
        row.widget().queue_draw()?;
        Ok(())
    }

    pub fn drag_unhighlight_row(&self) -> Result<(), ToolkitError> {
        if let Some(r) = self.0.drag_highlight.take() {
            if !r.widget().is_destroyed() {
                r.widget().unset_state_flags(WidgetStateFlags::DROP_ACTIVE)?;
                r.widget().queue_draw()?;
            }
        }
        Ok(())
    }

    fn row_changed(&self, row: &ListBoxRow) -> Result<(), ToolkitError> {
        self.admitted(row)?;
        self.refresh_sort();
        self.refresh_filter()?;
        self.invalidate_headers()?;
        self.widget().queue_resize()?;
        Ok(())
    }

    fn insertion_position(&self, row: &ListBoxRow, pos: i32) -> usize {
        let rows = self.rows();
        match self.0.sort.borrow().clone() {
            Some(s) => rows.partition_point(|e| s(e, row) != Ordering::Greater),
            None => usize::try_from(pos).ok().filter(|i| *i <= rows.len()).unwrap_or(rows.len()),
        }
    }

    fn apply_row_filter(&self, row: &ListBoxRow) -> Result<(), ToolkitError> {
        row.widget().set_child_visible(self.0.filter.borrow().clone().is_none_or(|f| f(row)))?;
        Ok(())
    }

    fn next_visible_row(&self, row: &ListBoxRow) -> Option<ListBoxRow> {
        let rows = self.rows();
        let pos = rows.iter().position(|e| e.same_row(row))?;
        rows[pos + 1..].iter().find(|e| !e.widget().is_destroyed() && shown(e)).cloned()
    }

    fn reorder_rows(&self, order: &[ListBoxRow]) {
        self.0.rows.borrow_mut().sort_by_key(|e| order.iter().position(|r| r.same_row(&e.row)).unwrap_or(usize::MAX));
    }

    fn refresh_sort(&self) -> bool {
        let Some(sort) = self.0.sort.borrow().clone() else { return false; };
        let mut sorted: Vec<ListBoxRow> = Vec::new();
        for row in self.rows() {
            let idx = sorted.partition_point(|e| sort(e, &row) != Ordering::Greater);
            sorted.insert(idx, row);
        }
        self.reorder_rows(&sorted);
        true
    }

    fn refresh_css_order(&self) -> Result<(), ToolkitError> {
        let order: Vec<_> = self.0.rows.borrow().iter().map(|e| e.css.id()).collect();
        for p in order.windows(2) { self.0.css_children.move_after(p[1], Some(p[0]))?; }
        Ok(())
    }

    fn refresh_filter(&self) -> Result<(), ToolkitError> {
        for r in self.rows() { self.apply_row_filter(&r)?; }
        self.update_placeholder()
    }

    fn admit_child(&self, object: OwnedWidget, on_destroyed: impl Fn(&ListBox, WidgetBoxChildId) + 'static) -> Result<ChildAdmission, ToolkitError> {
        let css = self.0.css_children.admit_append(&object.widget_state())?;
        let id = self.0.body.pack_start(object.clone(), false, true, 0)?;
        let w = self.downgrade();
        match object.widget_state().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(l) = w.upgrade() { on_destroyed(&l, id); } }
        }) {
            Ok(handler) => Ok(ChildAdmission { id, css, object, handler }),
            Err(e) => { let _ = self.0.body.remove(id); Err(e.into()) }
        }
    }

    fn refresh_headers(&self) -> Result<(), ToolkitError> {
        if self.widget().is_visible() {
            let cb = self.0.header.borrow().clone();
            for r in self.rows() { self.update_header(&r, cb.as_ref())?; }
        }
        self.update_placeholder()
    }

    fn with_entry<R>(&self, row: &ListBoxRow, f: impl FnOnce(&mut RowAdmission) -> R) -> Result<R, ToolkitError> {
        Ok(f(self.0.rows.borrow_mut().iter_mut().find(|e| e.row.same_row(row)).ok_or_else(foreign_row)?))
    }

    fn update_header(&self, row: &ListBoxRow, cb: Option<&Rc<ListBoxHeaderCallback>>) -> Result<(), ToolkitError> {
        let prev = {
            let rows = self.rows();
            let pos = rows.iter().position(|e| e.same_row(row)).ok_or_else(foreign_row)?;
            rows[..pos].iter().rev().find(|e| !e.widget().is_destroyed() && shown(e)).cloned()
        };
        let before = row.header();
        let cb = cb.filter(|_| shown(row));
        match cb { Some(cb) => cb(row, prev.as_ref()), None => row.set_header(None)? }
        let desired = row.header();
        if cb.is_some() && match (&before, &desired) { (None, None) => true, (Some(a), Some(b)) => same_widget(a, b), _ => false } {
            return Ok(());
        }
        if let Some(old) = self.with_entry(row, |e| e.header.take())? {
            if desired.as_ref().is_some_and(|d| same_widget(&old.object, d)) {
                self.with_entry(row, |e| e.header = Some(old))?;
                return Ok(());
            }
            old.css.retire();
            self.0.body.remove(old.id)?;
        }
        let Some(header) = desired else { return Ok(()); };
        let reused = self.0.rows.borrow_mut().iter_mut()
            .find(|e| e.header.as_ref().is_some_and(|c| same_widget(&c.object, &header)))
            .and_then(|e| e.header.take());
        let admission = match reused {
            Some(a) => a,
            None => self.admit_child(header.clone(), |list, id| {
                let ret = list.0.rows.borrow_mut().iter_mut()
                    .find(|e| e.header.as_ref().is_some_and(|h| h.id == id))
                    .and_then(|e| Some((e.row.clone(), e.header.take()?)));
                if let Some((row, hdr)) = ret {
                    if row.header().is_some_and(|d| same_widget(&d, &hdr.object)) { row.0.header.take(); }
                    hdr.css.retire();
                    let _ = list.0.body.remove(id);
                }
            })?,
        };
        let id = admission.id;
        if self.with_entry(row, |e| e.header = Some(admission)).is_err() {
            let _ = self.0.body.remove(id);
            return Err(foreign_row());
        }
        header.widget_state().set_visible(true)?;
        Ok(())
    }

    fn reorder_bodies(&self) -> Result<(), ToolkitError> {
        let mut order = Vec::new();
        if let Some(p) = self.0.placeholder.borrow().as_ref() { order.push(p.id); }
        for r in self.0.rows.borrow().iter() {
            if let Some(h) = r.header.as_ref() { order.push(h.id); }
            order.push(r.body_id);
        }
        for (pos, id) in order.into_iter().enumerate() { self.0.body.reorder_child(id, pos as i32)?; }
        Ok(())
    }

    pub fn set_placeholder(&self, placeholder: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        let placeholder = placeholder.map(owning_body).transpose()?;
        if let Some(old) = self.0.placeholder.take() { old.css.retire(); self.0.body.remove(old.id)?; }
        if let Some(p) = placeholder {
            let adm = self.admit_child(p, |list, id| {
                let ret = { let mut s = list.0.placeholder.borrow_mut(); s.as_ref().is_some_and(|a| a.id == id).then(|| s.take()).flatten() };
                if let Some(r) = ret { r.css.retire(); let _ = list.0.body.remove(id); }
            })?;
            self.0.placeholder.replace(Some(adm));
        }
        self.update_placeholder()?;
        self.reorder_bodies()
    }

    fn update_placeholder(&self) -> Result<(), ToolkitError> {
        if let Some(p) = self.0.placeholder.borrow().as_ref().map(|p| p.object.clone()) {
            p.widget_state().set_child_visible(!self.rows().iter().any(shown))?;
        }
        Ok(())
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        if self.0.native_window.borrow().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already realized"));
        }
        let win = realize_own_window(&self.widget(), LIST_BOX_NATIVE_EVENTS)?;
        self.0.native_window.replace(Some(ListNativeWindow(win)));
        Ok(())
    }

    fn configure_native(&self) -> Result<(), ToolkitError> {
        let win = self.0.native_window.borrow().as_ref().map(|n| n.0.clone())
            .ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let a = self.widget().allocation();
        wait_window(&win, win.move_resize(f64::from(a.x), f64::from(a.y), f64::from(a.width), f64::from(a.height)))?;
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_select_all(&ListBox) => [0.select_all];
        pub connect connect_unselect_all(&ListBox) => [0.unselect_all];
        pub connect connect_row_selected(&Option<ListBoxRow>) => [0.selected];
        pub connect connect_selected_rows_changed(&ListBox) => [0.selection_changed];
        pub connect connect_row_activated(&ListBoxRow) => [0.activated];
        pub connect_after connect_row_activated_after(&ListBoxRow) => [0.activated];
    }

    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.selected.disconnect(h) || self.0.selection_changed.disconnect(h)
            || self.0.activated.disconnect(h) || self.0.actions.disconnect(h)
            || self.0.select_all.disconnect(h) || self.0.unselect_all.disconnect(h)
    }
}

struct ListRowWidgetClass(Weak<RowInner>);

impl ListRowWidgetClass {
    fn row(&self) -> Option<ListBoxRow> { self.0.upgrade().map(ListBoxRow) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(row) = self.row() else { return EMPTY_SIZE; };
        CssBoxExtents::measure_around(&row.widget(), axis, for_size, |fs| {
            let Some(st) = row.child().map(|c| c.widget_state()).filter(|s| s.is_visible() && s.is_child_visible()) else {
                return EMPTY_SIZE;
            };
            st.preferred_axis(axis, fs).unwrap_or(INVALID_SIZE)
        })
    }
}

fn draw_drag_highlight(row: &ListBoxRow, draw: &WidgetDraw) -> Result<(), WidgetError> {
    let rect = row.widget().allocation();
    let (w, h) = (u32::try_from(rect.width).map_err(|_| hierarchy_unavailable())?, u32::try_from(rect.height).map_err(|_| hierarchy_unavailable())?);
    let t = LIST_BOX_DRAG_HIGHLIGHT_WIDTH.min(w).min(h);
    if t == 0 { return Ok(()); }
    let color = row.widget().get_style_context().map_err(|_| hierarchy_unavailable())?
        .get_color(crate::widget_path::WidgetPathState::SELECTED).map_err(|_| hierarchy_unavailable())?
        .convert(crate::color::RgbProfile::Srgb).color.to_pixel();
    let (x, y, mid) = (i64::from(rect.x), i64::from(rect.y), h.saturating_sub(t * 2));
    let mut rects = vec![(x, y, w, t)];
    if h > t { rects.push((x, y + i64::from(h - t), w, t.min(h - t))); }
    if mid > 0 {
        rects.push((x, y + i64::from(t), t, mid));
        if w > t { rects.push((x + i64::from(w - t), y + i64::from(t), t.min(w - t), mid)); }
    }
    for (rx, ry, rw, rh) in rects {
        draw.context.fill(PixelRect::new(rx, ry, rw, rh).map_err(|_| hierarchy_unavailable())?, color)?;
    }
    Ok(())
}

impl WidgetClass for ListRowWidgetClass {
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(row) = self.row() else { return Ok(false); };
        fn contains_icon(child: &OwnedWidget) -> bool {
            let w = child.widget_state();
            w.has_style_type("GtkImage") || (w.has_style_type("GtkBox") && child.children().is_ok_and(|v| v.iter().any(contains_icon)))
        }
        let object = row.is_selected() && row.child().as_ref().is_some_and(contains_icon);
        if !object || !draw.widget.paint_selected_row(&draw.context)? {
            draw_css_box(&draw.widget, &draw.context, draw.widget.allocation())?;
        }
        draw_container_children(draw)?;
        if !row.widget().get_state_flags().contains(WidgetStateFlags::DROP_ACTIVE) { return Ok(false); }
        let _ = draw_drag_highlight(&row, draw);
        Ok(true)
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        self.row().and_then(|r| r.child()).and_then(|c| c.widget_state().request_mode().ok()).unwrap_or_default()
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size) }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?;
        if let Some(st) = self.row().and_then(|r| r.child()).map(|c| c.widget_state()).filter(WidgetState::is_visible) {
            st.size_allocate_with_baseline(CssBoxExtents::of(w)?.content_box(alloc), NO_WIDGET_BASELINE)?;
        }
        Ok(())
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        self.row().map_or_else(|| req.widget.focus_class_default(req.direction), |r| r.focus(req.direction))
    }
    fn grab_focus(&self, w: &WidgetState) -> Result<bool, WidgetError> {
        let focused = w.grab_focus_default()?;
        if focused {
            if let Some(row) = self.row() {
                if let Some(list) = row.list_box() { list.0.cursor.replace(Some(row.downgrade())); }
            }
        }
        Ok(focused)
    }
}

struct ListWidgetClass(Weak<ListInner>);

impl ListWidgetClass {
    fn list(&self) -> Option<ListBox> { self.0.upgrade().map(ListBox) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(list) = self.list() else { return EMPTY_SIZE; };
        CssBoxExtents::measure_around(&list.widget(), axis, for_size, |fs| Self::measure_rows(&list, axis, fs))
    }
    fn measure_rows(list: &ListBox, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let vert = axis == WidgetLayoutAxis::Vertical;
        let fs = if vert && for_size < 0 {
            let w = Self::measure_rows(list, WidgetLayoutAxis::Horizontal, -1);
            if w.minimum < 0 { return w; }
            w.natural
        } else { for_size };
        let placeholder = list.0.placeholder.borrow().as_ref().map(|e| e.id);
        let mut total = EMPTY_SIZE;
        for c in list.0.body.snapshot().children.iter().filter(|c| c.visible && (c.child_visible || (!vert && Some(c.id) != placeholder))) {
            let Ok(req) = c.widget.preferred_axis(axis, if vert { fs } else { -1 }) else { return INVALID_SIZE; };
            if vert {
                let Some(min) = total.minimum.checked_add(req.minimum) else { return INVALID_SIZE; };
                total = WidgetAxisSize { minimum: min, natural: min };
            } else {
                total.minimum = total.minimum.max(req.minimum);
                total.natural = total.natural.max(req.natural);
            }
        }
        total
    }
}

impl WidgetClass for ListWidgetClass {
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        self.list().map_or_else(|| req.widget.focus_class_default(req.direction), |l| l.focus(req.direction))
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> { self.list().ok_or_else(stale_native)?.realize_native() }
    fn unrealize<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let list = self.list().ok_or_else(stale_native)?;
            let req = list.widget().unrealize_default().await?;
            list.0.native_window.take();
            Ok(req)
        })
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        if self.list().is_none() { return Ok(false); }
        draw_css_box(&draw.widget, &draw.context, draw.widget.allocation())?;
        draw_container_children(draw)
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { WidgetRequestMode::HeightForWidth }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        self.measure(axis, if axis == WidgetLayoutAxis::Vertical { for_size } else { -1 })
    }

    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?;
        let Some(list) = self.list() else { return Ok(()); };
        if w.get_realized() {
            list.configure_native().map_err(|e| {
                ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e)))
            })?;
        }
        let content = CssBoxExtents::of(w)?.content_box(GdkRectangle { x: 0, y: 0, ..alloc });
        let req = |st: &WidgetState| -> Result<i32, ToolkitError> {
            let s = st.preferred_axis(WidgetLayoutAxis::Vertical, content.width)?;
            if s.minimum < 0 { Err(invalid_request()) } else { Ok(s.minimum) }
        };
        let put = |st: &WidgetState, y: i32, height: i32| {
            st.size_allocate_with_baseline(GdkRectangle { x: content.x, y, width: content.width, height }, NO_WIDGET_BASELINE)
        };
        let adv = |y: i32, h: i32| y.checked_add(h).ok_or_else(invalid_request);
        let placeholder = list.0.placeholder.borrow().as_ref().map(|e| e.object.widget_state());
        let rows: Vec<_> = list.0.rows.borrow().iter()
            .map(|e| (e.row.clone(), e.header.as_ref().map(|h| h.object.widget_state()))).collect();
        let mut y = content.y;
        if let Some(st) = placeholder.filter(WidgetState::is_child_visible) {
            let min = req(&st)?; put(&st, y, content.height)?; y = adv(y, min)?;
        }
        for (row, header) in rows {
            if !shown(&row) { row.0.band.set(RowBand { y, height: 0 }); continue; }
            if let Some(st) = header { let min = req(&st)?; put(&st, y, min)?; y = adv(y, min)?; }
            let st = row.widget();
            let min = req(&st)?;
            row.0.band.set(RowBand { y, height: min });
            put(&st, y, min)?;
            y = adv(y, min)?;
        }
        Ok(())
    }
}

struct ListDragLifecycle(WeakListBox);

impl EventControllerClass for ListDragLifecycle {
    fn handle_event(&self, _: &EventController, ev: &GdkEvent) -> Result<bool, ControllerError> {
        if ev.get_event_type() == GdkEventType::DragLeave {
            if let Some(l) = self.0.upgrade() { let _ = l.drag_unhighlight_row(); }
        }
        Ok(false)
    }
    fn reset(&self, _: &EventController) -> Result<(), ControllerError> {
        if let Some(l) = self.0.upgrade() { let _ = l.drag_unhighlight_row(); }
        Ok(())
    }
}
