//! Module: hex_toolkit.flow_box
//! Purpose: Flow container, child wrappers, sorting/filtering, selection, and aligned-track layout.

use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::container::{
    draw_container_children, draw_css_box, realize_own_window, wait_window, Container,
    ContainerClass, ContainerClassMetadata,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{EventControllerKey, EventControllerMotion, PropagationPhase};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventPoint};
use crate::gdk_keymap::{GdkKeymap, GdkModifierIntent};
use crate::geometry::GdkRectangle;
use crate::gesture::{EventSequenceState, Gesture, GestureDrag, GestureMultiPress, GesturePress};
use crate::list_model::{ListModel, ListRowHandle};
use crate::list_selection::ListSelectionMode;
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetFocusDirection, WidgetFocusRequest,
    WidgetNativeClassFuture, WidgetState, WidgetStateFlags,
};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{
    WidgetAlignment, WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::{Rc, Weak};

pub(crate) const DEFAULT_FLOW_BOX_MAX_LINE_CHILDREN: u32 = 7;
const FLOW_BOX_NATIVE_EVENTS: GdkEventMask = GdkEventMask::ENTER_NOTIFY
    .union(GdkEventMask::LEAVE_NOTIFY)
    .union(GdkEventMask::POINTER_MOTION)
    .union(GdkEventMask::BUTTON_PRESS)
    .union(GdkEventMask::BUTTON_RELEASE);
pub(crate) const FLOW_BOX_DEFAULT_PAGE_INCREMENT: f64 = 100.0;
pub(crate) const FLOW_BOX_RUBBERBAND_START_DISTANCE: f64 = 32.0;
const NO_REQUEST: WidgetAxisSize = WidgetAxisSize { minimum: 0, natural: 0 };
const FAILED_REQUEST: WidgetAxisSize = WidgetAxisSize { minimum: -1, natural: -1 };

fn flow_err(kind: ErrorKind, detail: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, kind, detail)
}

fn accessible_error(e: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("flow box: accessibility: {:?}", e.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlowBoxMovementStep { LogicalPositions, VisualPositions, DisplayLines, Pages, BufferEnds }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlowBoxAction { ActivateCursorChild, ToggleCursorChild, MoveCursor }

const FLOW_CURSOR_ACTION_COUNT: usize = FlowBoxAction::MoveCursor as usize + 1;

#[derive(Clone)]
pub struct FlowBoxActionRequest {
    pub flow: FlowBox,
    pub action: FlowBoxAction,
    pub step: FlowBoxMovementStep,
    pub count: i32,
    pub extend: bool,
    pub modify: bool,
}

struct Rubberband {
    started: bool,
    first: Option<WeakFlowBoxChild>,
    last: Option<WeakFlowBoxChild>,
    modify: bool,
    extend: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct SelectionMasks {
    pub(crate) extend: u32,
    pub(crate) modify: u32,
    pub(crate) default: u32,
}

pub(crate) fn selection_masks(widget: &WidgetState) -> SelectionMasks {
    use crate::accelerator::{ACCEL_CONTROL, ACCEL_SHIFT, AcceleratorPolicy};
    let keymap = widget.bound_native_screen().ok().flatten().and_then(|s| s.get_prepared_keymap().ok().flatten());
    let mask = |intent, fb| keymap.as_ref().and_then(|km| widget.get_modifier_mask(km, intent).ok()).unwrap_or(fb);
    let default = match widget.containing_window() {
        Ok(Some(w)) => w.accelerator_policy().get_default_mod_mask(),
        _ => mask(GdkModifierIntent::DefaultModMask, AcceleratorPolicy::default().get_default_mod_mask()),
    };
    SelectionMasks {
        extend: mask(GdkModifierIntent::ExtendSelection, ACCEL_SHIFT),
        modify: mask(GdkModifierIntent::ModifySelection, ACCEL_CONTROL),
        default,
    }
}

fn cursor_visible(c: &FlowBoxChild) -> bool { c.widget().is_visible() && c.widget().is_child_visible() }
fn cursor_focusable(c: &FlowBoxChild) -> bool { cursor_visible(c) && c.widget().is_effectively_sensitive() }

pub trait FlowBoxClass {
    fn activate_cursor_child(&self, flow: &FlowBox) -> Result<(), ToolkitError> { flow.default_activate_cursor_child() }
    fn toggle_cursor_child(&self, flow: &FlowBox) -> Result<(), ToolkitError> { flow.default_toggle_cursor_child() }
    fn move_cursor(&self, req: &FlowBoxActionRequest) -> Result<bool, ToolkitError> { req.flow.default_move_cursor(req) }
    fn child_activated(&self, _: &FlowBox, _: &FlowBoxChild) -> Result<(), ToolkitError> { Ok(()) }
    fn selected_children_changed(&self, flow: &FlowBox) -> Result<(), ToolkitError> { flow.selected_children_changed_default() }
    fn select_all(&self, flow: &FlowBox) -> Result<(), ToolkitError> { flow.select_all() }
    fn unselect_all(&self, flow: &FlowBox) -> Result<(), ToolkitError> { flow.unselect_all() }
    fn focus(&self, flow: &FlowBox, dir: WidgetFocusDirection) -> Result<bool, ToolkitError> { flow.focus_default(dir) }
    fn size_allocate(&self, _: &FlowBox, _: GdkRectangle) -> bool { false }
    fn measure(&self, _: &FlowBox, _: WidgetLayoutAxis, _: i32) -> Option<WidgetAxisSize> { None }
    fn draw(&self, _: &FlowBox, _: &WidgetDraw) -> Option<bool> { None }
}

struct DefaultFlowBoxClass;
impl FlowBoxClass for DefaultFlowBoxClass {}

struct FlowChildContainerClass(Weak<ChildInner>);
impl ContainerClass for FlowChildContainerClass {
    fn add(&self, _: &Container, obj: &OwnedWidget) -> Result<(), ToolkitError> {
        let child = self.0.upgrade().map(FlowBoxChild).ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "container: obsolete"))?;
        if child.child().is_some() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "container: not child")); }
        child.set_child(Some(obj))
    }
    fn remove(&self, _: &Container, obj: &OwnedWidget) -> Result<(), ToolkitError> {
        let child = self.0.upgrade().map(FlowBoxChild).ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "container: obsolete"))?;
        if !child.child().is_some_and(|a| a.shares_object_with(obj)) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "container: not child"));
        }
        child.set_child(None)
    }
}

struct FlowContainerClass(Weak<FlowInner>);
impl ContainerClass for FlowContainerClass {
    fn add(&self, _: &Container, obj: &OwnedWidget) -> Result<(), ToolkitError> {
        let flow = self.0.upgrade().map(FlowBox).ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "container: obsolete"))?;
        flow.insert(obj.clone(), -1).map(drop).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("container: layout: {:?}", e.to_string())))
    }
    fn remove(&self, _: &Container, obj: &OwnedWidget) -> Result<(), ToolkitError> {
        let flow = self.0.upgrade().map(FlowBox).ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "container: obsolete"))?;
        let w = obj.widget_state();
        let child = flow.children().into_iter().find(|c| c.widget().shares_state_with(&w))
            .ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "container: not child"))?;
        flow.remove(&child).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("container: layout: {:?}", e.to_string())))
    }
}

#[doc(hidden)]
pub struct ChildInner {
    body: WidgetBox,
    container: Container,
    parent: RefCell<Option<WeakFlowBox>>,
    selected: Cell<bool>,
    activate: Signal<FlowBoxChild>,
}

#[derive(Clone)]
pub struct FlowBoxChild(Rc<ChildInner>);

crate::impl_rc_handle!(FlowBoxChild => ChildInner);
pub(crate) type WeakFlowBoxChild = crate::handle::WeakHandle<FlowBoxChild>;

impl Default for FlowBoxChild { fn default() -> Self { Self::new() } }

impl WidgetObject for FlowBoxChild {
    fn activation_signal(&self) -> Option<&'static str> { Some("activate") }
    fn emit_activation(&self) -> Option<crate::widget_object::WidgetActivationReceipt> {
        Some(crate::widget_object::WidgetActivationReceipt::new(self.activate()))
    }
    fn connect_action_activation(&self, cb: crate::widget_object::WidgetActivationObserver) -> Result<Option<crate::widget_object::WidgetActivationConnection>, ToolkitError> {
        let src = self.clone();
        let h = self.connect_activate(move |_| cb());
        Ok(Some(crate::widget_object::WidgetActivationConnection::new(self.widget(), move || { src.disconnect_activate(h); })))
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.forall_children() }
}

impl FlowBoxChild {
    pub fn new() -> Self {
        let child = Self(Rc::new_cyclic(|weak| {
            let body = WidgetBox::with_internal_widget(
                WidgetState::with_builtin_class(Rc::new(FlowChildWidgetClass(weak.clone())), "GtkFlowBoxChild", "flowboxchild"),
                BoxOrientation::Vertical, 0,
            );
            let metadata = ContainerClassMetadata::new(None, None, None);
            metadata.handle_border_width().expect("fresh Flow container metadata");
            let container = Container::component_for_body_with_metadata(&body, Rc::new(FlowChildContainerClass(weak.clone())), weak.clone(), metadata)
                .expect("fresh Flow child container component");
            ChildInner { body, container, parent: RefCell::new(None), selected: Cell::new(false), activate: Signal::new() }
        }));
        let weak = child.downgrade();
        child.widget().set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new)).expect("fresh FlowBoxChild body");
        child.widget().set_can_focus(true).expect("fresh flow child is live");
        child.widget().style_class().set_accessible_role(crate::accessibility::AccessibleRole::TABLE_CELL);
        let weak = child.downgrade();
        child.widget().set_class_activation_callback(Some(Rc::new(move || {
            let Some(c) = weak.upgrade() else { return Ok(false); };
            c.activate().map_err(|e| e.to_widget_error())?;
            Ok(true)
        }))).expect("fresh flow child is live");
        let weak = child.downgrade();
        child.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(ch)) = (c, weak.upgrade()) { ch.0.activate.disconnect_all(); }
        }).expect("fresh flow child is live");
        child
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn container(&self) -> Container { self.0.container.with_concrete_owner(self.0.clone()) }
    pub fn downgrade(&self) -> WeakFlowBoxChild { crate::handle::RcHandle::downgrade(self) }
    pub fn same_child(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn child(&self) -> Option<OwnedWidget> { self.0.body.center_widget() }
    pub fn set_child(&self, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> { self.0.body.set_center_widget(child).map(drop) }
    pub fn flow_box(&self) -> Option<FlowBox> { self.0.parent.borrow().as_ref().and_then(WeakFlowBox::upgrade) }
    pub fn is_selected(&self) -> bool { self.0.selected.get() }

    fn focus_default(&self, dir: WidgetFocusDirection) -> Result<bool, ToolkitError> {
        use WidgetFocusDirection as D;
        self.widget().ensure_live()?;
        let (body, flow) = (self.child(), self.flow_box());
        let focus_body = || -> Result<bool, ToolkitError> {
            Ok(body.as_ref().map_or(Ok(false), |b| b.widget_state().child_focus(dir))?)
        };
        let set_focus = || -> Result<(), ToolkitError> {
            if let Some(flow) = &flow {
                if flow.current_selection_modifiers()?.unwrap_or((false, false)).1 {
                    flow.update_cursor(self)?;
                } else {
                    flow.update_selection(self, false, false)?;
                }
            }
            Ok(())
        };
        let backward = matches!(dir, D::Left | D::TabBackward);
        if !self.widget().can_focus() {
            if !focus_body()? { return Ok(false); }
            if let Some(f) = &flow { f.update_cursor(self)?; }
            return Ok(true);
        }
        if self.widget().has_focus() {
            return if matches!(dir, D::Right | D::TabForward) && body.is_some() { focus_body() } else { Ok(false) };
        }
        if self.0.container.focus_child().is_some() {
            if focus_body()? { return Ok(true); }
            if backward { set_focus()?; return Ok(true); }
            return Ok(false);
        }
        if backward && body.is_some() && focus_body()? { return Ok(true); }
        set_focus()?;
        Ok(true)
    }

    pub fn index(&self) -> i32 {
        self.flow_box()
            .and_then(|f| f.children().iter().position(|c| self.same_child(c)))
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1)
    }

    pub fn changed(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.flow_box().map_or(Ok(()), |f| f.child_changed(self))
    }

    pub fn activate(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let res = self.flow_box().map_or(Ok(()), |f| f.select_and_activate(self));
        self.widget().ensure_live()?;
        self.0.activate.emit(self);
        res
    }

    crate::signal_methods! {
        pub connect connect_activate(&FlowBoxChild) => [0.activate];
        pub disconnect disconnect_activate => [0.activate];
    }
}

pub(crate) type FlowBoxSortCallback = dyn Fn(&FlowBoxChild, &FlowBoxChild) -> Ordering;
pub(crate) type FlowBoxFilterCallback = dyn Fn(&FlowBoxChild) -> bool;
type ModelRefresh = dyn Fn(&FlowBox) -> Result<(), ToolkitError>;

struct ChildEntry {
    child: FlowBoxChild,
    css: crate::widget::WidgetCssChildId,
    body_id: Option<WidgetBoxChildId>,
    handler: HandlerId,
}

impl Drop for ChildEntry {
    fn drop(&mut self) {
        self.child.widget().disconnect_changed(self.handler);
        self.child.0.parent.borrow_mut().take();
        self.child.0.selected.set(false);
    }
}

struct BoundFlowChild<T> { handle: ListRowHandle, value: Rc<T>, child: FlowBoxChild }
type FlowFactory<T> = dyn Fn(&Rc<T>) -> Result<OwnedWidget, ToolkitError>;

struct TypedFlowBinding<T> {
    model: ListModel<T>,
    factory: Box<FlowFactory<T>>,
    rows: RefCell<Vec<BoundFlowChild<T>>>,
    handler: Cell<Option<HandlerId>>,
}

impl<T> Drop for TypedFlowBinding<T> {
    fn drop(&mut self) { if let Some(h) = self.handler.take() { self.model.disconnect_changed(h); } }
}

impl<T: 'static> TypedFlowBinding<T> {
    fn refresh(&self, flow: &FlowBox) -> Result<(), ToolkitError> {
        let source = self.model.rows();
        let mut created = Vec::with_capacity(source.len());
        for item in &source {
            let reused = self.rows.borrow().iter()
                .find(|e| e.handle == item.handle && Rc::ptr_eq(&e.value, &item.value) && flow.contains(&e.child))
                .map(|e| e.child.clone());
            let child = match reused {
                Some(c) => Ok(c),
                None => {
                    let widget = (self.factory)(&item.value)?;
                    let st = widget.widget_state();
                    if st.has_container_parent() {
                        return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
                    }
                    st.set_visible(true)?;
                    Err(widget)
                }
            };
            created.push((item, child));
        }
        let retired: Vec<_> = self.rows.borrow().iter()
            .filter(|e| !created.iter().any(|(_, c)| c.as_ref().is_ok_and(|x| x.same_child(&e.child))))
            .map(|e| e.child.clone()).collect();
        for c in retired {
            if flow.contains(&c) { flow.remove(&c)?; }
            c.widget().destroy();
            self.rows.borrow_mut().retain(|e| !e.child.same_child(&c));
        }
        let mut order = Vec::with_capacity(created.len());
        for (i, (item, ch)) in created.into_iter().enumerate() {
            let child = match ch {
                Ok(c) => c,
                Err(w) => {
                    let c = flow.insert(w, i32::try_from(i).unwrap_or(-1))?;
                    self.rows.borrow_mut().push(BoundFlowChild { handle: item.handle, value: item.value.clone(), child: c.clone() });
                    c
                }
            };
            order.push(child);
        }
        if flow.0.sort.borrow().is_none() {
            flow.0.children.borrow_mut().sort_by_key(|e| order.iter().position(|c| c.same_child(&e.child)).unwrap_or(usize::MAX));
        }
        flow.reorder()?;
        flow.widget().queue_resize()?;
        Ok(())
    }
}

struct FlowNativeWindow(crate::gdk_window::GdkWindow);
impl Drop for FlowNativeWindow { fn drop(&mut self) { let _ = self.0.destroy_queued(); } }

#[doc(hidden)]
pub struct FlowInner {
    body: WidgetBox,
    css_children: crate::widget::WidgetCssChildrenOwner,
    native_window: RefCell<Option<FlowNativeWindow>>,
    container: Container,
    children: RefCell<Vec<ChildEntry>>,
    mode: Cell<ListSelectionMode>,
    single_click: Cell<bool>,
    homogeneous: Cell<bool>,
    column_spacing: Cell<u32>,
    row_spacing: Cell<u32>,
    minimum_line: Cell<u32>,
    maximum_line: Cell<u32>,
    orientation: Cell<BoxOrientation>,
    sort: RefCell<Option<Rc<FlowBoxSortCallback>>>,
    filter: RefCell<Option<Rc<FlowBoxFilterCallback>>>,
    adjustments: RefCell<[Option<(Adjustment, HandlerId)>; 2]>,
    line_length: Cell<usize>,
    class: Rc<dyn FlowBoxClass>,
    activated: Signal<FlowBoxChild>,
    selection: Signal<FlowBox>,
    select_all: Signal<FlowBox>,
    unselect_all: Signal<FlowBox>,
    base_handler: Cell<Option<HandlerId>>,
    cursor: RefCell<Option<WeakFlowBoxChild>>,
    anchor: RefCell<Option<WeakFlowBoxChild>>,
    actions: [Signal<FlowBoxActionRequest, bool>; FLOW_CURSOR_ACTION_COUNT],
    key_controller: RefCell<Option<EventControllerKey>>,
    press: RefCell<Option<GestureMultiPress>>,
    drag: RefCell<Option<GestureDrag>>,
    motion: RefCell<Option<EventControllerMotion>>,
    active_child: RefCell<Option<WeakFlowBoxChild>>,
    active_child_active: Cell<bool>,
    prelight: RefCell<Option<WeakFlowBoxChild>>,
    rubberband: RefCell<Option<Rubberband>>,
    model_binding: RefCell<Option<Rc<ModelRefresh>>>,
    model_refreshing: Cell<bool>,
    model_dirty: Cell<bool>,
}

impl Drop for FlowInner {
    fn drop(&mut self) {
        self.css_children.retire();
        if let Some(c) = self.key_controller.get_mut().take() { let _ = c.controller().detach(); }
        for c in [
            self.press.get_mut().take().map(|p| p.controller()),
            self.drag.get_mut().take().map(|d| d.controller()),
            self.motion.get_mut().take().map(|m| m.controller()),
        ].into_iter().flatten() { let _ = c.detach(); }
        for (adj, h) in self.adjustments.get_mut().iter_mut().flat_map(Option::take) { adj.disconnect_value_changed(h); }
        if let Some(h) = self.base_handler.take() { self.body.widget().disconnect_changed(h); }
        self.children.get_mut().clear();
    }
}

#[derive(Clone)]
pub struct FlowBox(Rc<FlowInner>);

crate::impl_rc_handle!(FlowBox => FlowInner);
pub type WeakFlowBox = crate::handle::WeakHandle<FlowBox>;

impl Default for FlowBox { fn default() -> Self { Self::new() } }

impl WidgetObject for FlowBox {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        self.insert(child.clone(), -1).map(drop).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let target = child.widget_state();
        let entry = self.children().into_iter().find(|e| e.widget().shares_state_with(&target))
            .ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(&entry).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.forall_children() }
}

impl FlowBox {
    pub fn new() -> Self { Self::with_class(Rc::new(DefaultFlowBoxClass)) }

    pub fn with_class(class: Rc<dyn FlowBoxClass>) -> Self {
        let flow = Self(Rc::new_cyclic(|weak| {
            let body = WidgetBox::with_internal_widget(
                WidgetState::with_builtin_class(Rc::new(FlowWidgetClass(weak.clone())), "GtkFlowBox", "flowbox"),
                BoxOrientation::Horizontal, 0,
            );
            let metadata = ContainerClassMetadata::new(None, None, None);
            metadata.handle_border_width().expect("fresh Flow container metadata");
            let container = Container::component_for_body_with_metadata(&body, Rc::new(FlowContainerClass(weak.clone())), weak.clone(), metadata)
                .expect("fresh Flow container component");
            let css_children = body.widget().own_css_children().expect("fresh FlowBox CSS authority");
            FlowInner {
                body, css_children, native_window: RefCell::new(None), container,
                children: RefCell::new(Vec::new()),
                mode: Cell::new(ListSelectionMode::Single), single_click: Cell::new(true), homogeneous: Cell::new(false),
                column_spacing: Cell::new(0), row_spacing: Cell::new(0),
                minimum_line: Cell::new(0), maximum_line: Cell::new(DEFAULT_FLOW_BOX_MAX_LINE_CHILDREN),
                orientation: Cell::new(BoxOrientation::Horizontal),
                sort: RefCell::new(None), filter: RefCell::new(None),
                adjustments: RefCell::new([None, None]), line_length: Cell::new(0), class,
                activated: Signal::new(), selection: Signal::new(), select_all: Signal::new(), unselect_all: Signal::new(),
                base_handler: Cell::new(None), cursor: RefCell::new(None), anchor: RefCell::new(None),
                actions: std::array::from_fn(|_| Signal::new()),
                key_controller: RefCell::new(None), press: RefCell::new(None), drag: RefCell::new(None), motion: RefCell::new(None),
                active_child: RefCell::new(None), active_child_active: Cell::new(false),
                prelight: RefCell::new(None), rubberband: RefCell::new(None),
                model_binding: RefCell::new(None), model_refreshing: Cell::new(false), model_dirty: Cell::new(false),
            }
        }));
        flow.widget().style_class().set_accessible_role(crate::accessibility::AccessibleRole::TABLE);
        let weak = flow.downgrade();
        flow.widget().set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new)).expect("fresh FlowBox body");
        let weak = flow.downgrade();
        flow.0.base_handler.set(Some(flow.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(f) = weak.upgrade() { f.cleanup(); } }
        }).expect("fresh flow body is live")));
        let keys = EventControllerKey::new(&flow.widget()).expect("fresh flow is live");
        keys.controller().run_as_class_handler(crate::event_controller::ClassHandlerSlot::AfterChainUp);
        let weak = flow.downgrade();
        keys.connect_key_pressed(move |e| weak.upgrade().is_some_and(|f| f.route_cursor_key(e)));
        flow.0.key_controller.replace(Some(keys));
        flow.widget().set_has_window(true).expect("fresh FlowBox window policy");
        flow.install_pointer_input();
        flow
    }

    fn install_pointer_input(&self) {
        let w = self.widget();
        let press = GestureMultiPress::new(&w).expect("fresh flow press gesture");
        press.set_button(crate::gdk_event::GDK_BUTTON_PRIMARY);
        press.set_touch_only(false);
        press.controller().set_propagation_phase(PropagationPhase::Bubble).expect("fresh flow press phase");
        let wk = self.downgrade();
        press.connect_pressed(move |e| { if let Some(f) = wk.upgrade() { let _ = f.multipress_pressed(e); } });
        let wk = self.downgrade();
        press.connect_released(move |e| { if let Some(f) = wk.upgrade() { let _ = f.multipress_released(e); } });
        let wk = self.downgrade();
        press.connect_stopped(move |_| {
            if let Some(f) = wk.upgrade() { f.0.active_child.take(); f.0.active_child_active.set(false); let _ = f.widget().queue_draw(); }
        });
        self.0.press.replace(Some(press));
        let drag = GestureDrag::new(&w).expect("fresh flow drag gesture");
        drag.set_button(crate::gdk_event::GDK_BUTTON_PRIMARY);
        drag.set_touch_only(false);
        drag.controller().set_propagation_phase(PropagationPhase::Capture).expect("fresh flow drag phase");
        let wk = self.downgrade();
        drag.connect_drag_begin(move |_| { if let Some(f) = wk.upgrade() { let _ = f.rubberband_begin(); } });
        let wk = self.downgrade();
        drag.connect_drag_update(move |o| { if let Some(f) = wk.upgrade() { let _ = f.rubberband_update(*o); } });
        let wk = self.downgrade();
        drag.connect_drag_end(move |_| { if let Some(f) = wk.upgrade() { let _ = f.rubberband_end(); } });
        self.0.drag.replace(Some(drag));
        let motion = EventControllerMotion::new(&w).expect("fresh flow motion");
        motion.controller().run_as_class_handler(crate::event_controller::ClassHandlerSlot::BeforeChainUp);
        let wk = self.downgrade();
        motion.connect_enter(move |p| { if let Some(f) = wk.upgrade() { let _ = f.track_pointer(Some(*p)); } });
        let wk = self.downgrade();
        motion.connect_motion(move |p| { if let Some(f) = wk.upgrade() { let _ = f.track_pointer(Some(*p)); } });
        let wk = self.downgrade();
        motion.connect_leave(move |_| { if let Some(f) = wk.upgrade() { let _ = f.track_pointer(None); } });
        self.0.motion.replace(Some(motion));
    }

    pub(crate) fn detach_pointer_input(&self) -> Result<(), crate::event_controller::ControllerError> {
        for c in [
            self.0.press.take().map(|p| p.controller()),
            self.0.drag.take().map(|d| d.controller()),
            self.0.motion.take().map(|m| m.controller()),
        ].into_iter().flatten() { c.detach()?; }
        Ok(())
    }

    fn child_at_point(&self, p: GdkEventPoint) -> Option<FlowBoxChild> { self.child_at_pos(p.x as i32, p.y as i32) }

    fn pointer_modifiers(&self, event: Option<&GdkEvent>) -> (bool, bool) {
        let masks = selection_masks(&self.widget());
        let state = event.and_then(|e| e.get_state()).unwrap_or(0);
        let touch = event.and_then(|e| e.get_source_device())
            .is_some_and(|d| d.get_source() == crate::gdk_device::GdkInputSource::Touchscreen);
        (state & masks.extend == masks.extend, (state & masks.modify == masks.modify) != touch)
    }

    fn gesture_event(g: &Gesture) -> Option<GdkEvent> { g.get_last_event(g.get_current_sequence()) }

    fn multipress_pressed(&self, press: &GesturePress) -> Result<(), ToolkitError> {
        let Some(child) = self.child_at_point(press.position) else { return Ok(()); };
        if press.count != 1 {
            if let Some(d) = self.0.drag.borrow().as_ref().map(GestureDrag::gesture) { d.set_state(EventSequenceState::Denied)?; }
        }
        self.0.active_child.replace(Some(child.downgrade()));
        self.0.active_child_active.set(true);
        self.widget().queue_draw()?;
        if press.count == 2 && !self.activate_on_single_click() {
            self.0.activated.emit(&child);
            self.0.class.child_activated(self, &child)?;
        }
        Ok(())
    }

    fn multipress_released(&self, press: &GesturePress) -> Result<(), ToolkitError> {
        let Some(child) = self.0.active_child.borrow().as_ref().and_then(WeakFlowBoxChild::upgrade)
            .filter(|_| self.0.active_child_active.get()) else { return Ok(()); };
        if press.count == 1 && self.activate_on_single_click() { return self.select_and_activate(&child); }
        let ev = self.0.press.borrow().as_ref().map(GestureMultiPress::gesture).as_ref().and_then(Self::gesture_event);
        let (extend, modify) = self.pointer_modifiers(ev.as_ref());
        self.update_selection(&child, modify, extend)
    }

    fn track_pointer(&self, point: Option<GdkEventPoint>) -> Result<(), ToolkitError> {
        let child = point.and_then(|p| self.child_at_point(p));
        let cur = self.0.prelight.borrow().as_ref().and_then(WeakFlowBoxChild::upgrade);
        let same = |a: Option<&FlowBoxChild>, b: Option<&FlowBoxChild>| match (a, b) {
            (Some(a), Some(b)) => a.same_child(b), (None, None) => true, _ => false,
        };
        if !same(cur.as_ref(), child.as_ref()) {
            if let Some(c) = &cur { c.widget().unset_state_flags(WidgetStateFlags::PRELIGHT)?; }
            let lit = child.clone().filter(|c| c.widget().is_sensitive());
            if let Some(l) = &lit { l.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false)?; }
            self.0.prelight.replace(lit.map(|l| l.downgrade()));
            self.widget().queue_draw()?;
        }
        if let Some(active) = self.0.active_child.borrow().as_ref().and_then(WeakFlowBoxChild::upgrade) {
            let over = same(Some(&active), child.as_ref());
            if self.0.active_child_active.replace(over) != over { self.widget().queue_draw()?; }
        }
        Ok(())
    }

    fn rubberband_begin(&self) -> Result<(), ToolkitError> {
        let Some(g) = self.0.drag.borrow().as_ref().map(GestureDrag::gesture) else { return Ok(()); };
        if self.selection_mode() != ListSelectionMode::Multiple { g.set_state(EventSequenceState::Denied)?; return Ok(()); }
        let (extend, modify) = self.pointer_modifiers(Self::gesture_event(&g).as_ref());
        self.0.rubberband.replace(Some(Rubberband { started: false, first: None, last: None, modify, extend }));
        Ok(())
    }

    fn rubberband_update(&self, offset: GdkEventPoint) -> Result<(), ToolkitError> {
        let Some(g) = self.0.drag.borrow().as_ref().map(GestureDrag::gesture) else { return Ok(()); };
        let Some(start) = g.get_start_point() else { return Ok(()); };
        let d = FLOW_BOX_RUBBERBAND_START_DISTANCE;
        let starting = self.0.rubberband.borrow().as_ref().is_some_and(|b| !b.started) && offset.x * offset.x + offset.y * offset.y > d * d;
        let mut cursor = None;
        if starting {
            let first = self.child_at_point(start);
            if let Some(b) = self.0.rubberband.borrow_mut().as_mut() { b.started = true; b.first = first.as_ref().map(FlowBoxChild::downgrade); }
            cursor = first;
            g.set_state(EventSequenceState::Claimed)?;
        }
        let child = self.child_at_point(GdkEventPoint { x: start.x + offset.x, y: start.y + offset.y });
        let mut redraw = false;
        if let Some(b) = self.0.rubberband.borrow_mut().as_mut().filter(|b| b.started) {
            if b.first.as_ref().and_then(WeakFlowBoxChild::upgrade).is_none() {
                b.first = child.as_ref().map(FlowBoxChild::downgrade);
                cursor = cursor.or_else(|| child.clone());
            }
            if let Some(c) = &child { b.last = Some(c.downgrade()); }
            redraw = true;
        }
        if let Some(c) = cursor { self.update_cursor(&c)?; }
        if redraw { self.widget().queue_draw()?; }
        Ok(())
    }

    fn rubberband_end(&self) -> Result<(), ToolkitError> {
        let Some(band) = self.0.rubberband.take().filter(|b| b.started) else { return Ok(()); };
        let denied = self.0.drag.borrow().as_ref().map(GestureDrag::gesture)
            .is_some_and(|g| g.get_sequence_state(g.get_current_sequence()) == EventSequenceState::Denied);
        if !denied {
            if !band.extend && !band.modify { self.unselect_all_internal()?; }
            if let (Some(f), Some(l)) = (band.first.as_ref().and_then(WeakFlowBoxChild::upgrade), band.last.as_ref().and_then(WeakFlowBoxChild::upgrade)) {
                self.select_all_between(&f, &l, band.modify)?;
            }
            self.emit_selection_signal()?;
        }
        self.widget().queue_draw()?;
        Ok(())
    }

    pub fn stop_rubberband(&self) -> Result<bool, ToolkitError> {
        let running = self.0.rubberband.take().is_some_and(|b| b.started);
        if running { self.widget().queue_draw()?; }
        Ok(running)
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn container(&self) -> Container { self.0.container.with_concrete_owner(self.0.clone()) }
    pub fn downgrade(&self) -> WeakFlowBox { crate::handle::RcHandle::downgrade(self) }

    pub fn bind_model<T: 'static>(&self, model: &ListModel<T>, factory: impl Fn(&Rc<T>) -> Result<OwnedWidget, ToolkitError> + 'static) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let binding = Rc::new(TypedFlowBinding { model: model.clone(), factory: Box::new(factory), rows: RefCell::new(Vec::new()), handler: Cell::new(None) });
        let weak = self.downgrade();
        binding.handler.set(Some(model.connect_changed(move |_| { if let Some(f) = weak.upgrade() { let _ = f.refresh_bound_model(); } })));
        let refresh: Rc<ModelRefresh> = Rc::new(move |f| binding.refresh(f));
        drop(self.0.model_binding.replace(Some(refresh)));
        self.remove_all_destroyed()?;
        self.refresh_bound_model()
    }

    pub fn unbind_model(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        drop(self.0.model_binding.replace(None));
        self.remove_all_destroyed()
    }

    fn remove_all_destroyed(&self) -> Result<(), ToolkitError> {
        for r in self.children() { self.remove(&r)?; r.widget().destroy(); }
        Ok(())
    }

    fn refresh_bound_model(&self) -> Result<(), ToolkitError> {
        self.0.model_dirty.set(true);
        if self.0.model_refreshing.replace(true) { return Ok(()); }
        let mut res = Ok(());
        while res.is_ok() && self.0.model_dirty.replace(false) {
            let Some(refresh) = self.0.model_binding.borrow().clone() else { break; };
            res = refresh(self);
        }
        self.0.model_refreshing.set(false);
        res
    }

    fn cursor_keymap(&self) -> Result<GdkKeymap, ToolkitError> {
        self.widget().bound_native_screen()?.ok_or(flow_err(ErrorKind::NotFound, "flow box: missing keymap"))?
            .get_prepared_keymap().map_err(|e| ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("flow box: keymap: {e:?}")))?
            .ok_or(flow_err(ErrorKind::NotFound, "flow box: missing keymap"))
    }

    fn current_selection_modifiers(&self) -> Result<Option<(bool, bool)>, ToolkitError> {
        let Some(rt) = self.widget().current_event_runtime()? else { return Ok(None); };
        let Some(st) = rt.get_current_event().and_then(|e| e.get_state()) else { return Ok(Some((false, false))); };
        let km = self.cursor_keymap()?;
        let ext = self.widget().get_modifier_mask(&km, GdkModifierIntent::ExtendSelection)?;
        let mdf = self.widget().get_modifier_mask(&km, GdkModifierIntent::ModifySelection)?;
        Ok(Some((st & ext == ext, st & mdf == mdf)))
    }

    pub(crate) fn detach_cursor_keys(&self) -> Result<(), crate::event_controller::ControllerError> {
        if let Some(k) = self.0.key_controller.take() { k.controller().detach()?; }
        Ok(())
    }

    fn route_cursor_key(&self, e: &crate::event_controller::ControllerKeyEvent) -> bool {
        if self.0.rubberband.borrow().as_ref().is_some_and(|b| b.started) && e.keyval == crate::keysym::keyval_from_name("Escape") {
            let _ = self.stop_rubberband();
            return true;
        }
        self.cursor_key_action(e).unwrap_or(false)
    }

    fn cursor_key_action(&self, event: &crate::event_controller::ControllerKeyEvent) -> Result<bool, ToolkitError> {
        use crate::accelerator::{ACCEL_CONTROL, ACCEL_SHIFT};
        use FlowBoxAction as A;
        use FlowBoxMovementStep as S;
        let km = self.cursor_keymap()?;
        let ext = self.widget().get_modifier_mask(&km, GdkModifierIntent::ExtendSelection)?;
        let mdf = self.widget().get_modifier_mask(&km, GdkModifierIntent::ModifySelection)?;
        let default_mask = match self.widget().containing_window()? {
            Some(w) => w.accelerator_policy().get_default_mod_mask(),
            None => self.widget().get_modifier_mask(&km, GdkModifierIntent::DefaultModMask)?,
        };
        let state = event.state & default_mask;
        let named = |ns: &[&str]| ns.iter().any(|n| crate::keysym::keyval_from_name(n) == event.keyval);
        if crate::keysym::lower_keyval(event.keyval) == crate::keysym::keyval_from_name("a") {
            if state == ACCEL_CONTROL { self.emit_select_all()?; return Ok(true); }
            if state == ACCEL_CONTROL | ACCEL_SHIFT { self.emit_unselect_all()?; return Ok(true); }
        }
        let dir = |back: &[&str]| if named(back) { -1 } else { 1 };
        let (action, step, count) = if named(&["Return", "KP_Enter"]) && state == 0 {
            (A::ActivateCursorChild, S::LogicalPositions, 0)
        } else if named(&["space", "KP_Space"]) && state == ACCEL_CONTROL {
            (A::ToggleCursorChild, S::LogicalPositions, 0)
        } else if ![0, ext, mdf, ext | mdf].contains(&state) {
            return Ok(false);
        } else if named(&["Home", "KP_Home", "End", "KP_End"]) {
            (A::MoveCursor, S::BufferEnds, dir(&["Home", "KP_Home"]))
        } else if named(&["Page_Up", "KP_Page_Up", "Page_Down", "KP_Page_Down"]) {
            (A::MoveCursor, S::Pages, dir(&["Page_Up", "KP_Page_Up"]))
        } else if named(&["Left", "KP_Left", "Right", "KP_Right"]) {
            (A::MoveCursor, S::VisualPositions, dir(&["Left", "KP_Left"]))
        } else if named(&["Up", "KP_Up", "Down", "KP_Down"]) {
            (A::MoveCursor, S::DisplayLines, dir(&["Up", "KP_Up"]))
        } else {
            return Ok(false);
        };
        let handled = self.emit_cursor_action(action, step, count, event.state & ext == ext, event.state & mdf == mdf)?;
        Ok(action != A::MoveCursor || handled)
    }

    pub fn cursor_child(&self) -> Option<FlowBoxChild> {
        self.0.cursor.borrow().as_ref().and_then(WeakFlowBoxChild::upgrade).filter(|c| self.contains(c) && cursor_visible(c))
    }

    pub fn emit_cursor_action(&self, action: FlowBoxAction, step: FlowBoxMovementStep, count: i32, extend: bool, modify: bool) -> Result<bool, ToolkitError> {
        self.widget().ensure_live()?;
        let req = FlowBoxActionRequest { flow: self.clone(), action, step, count, extend, modify };
        let sig = &self.0.actions[action as usize];
        let ids = sig.snapshot_ids();
        sig.emit_in(&req, &ids, |_, _| false, || false);
        let mut handled = false;
        match action {
            FlowBoxAction::ActivateCursorChild => self.0.class.activate_cursor_child(self)?,
            FlowBoxAction::ToggleCursorChild => self.0.class.toggle_cursor_child(self)?,
            FlowBoxAction::MoveCursor => handled = self.0.class.move_cursor(&req)?,
        }
        Ok(action == FlowBoxAction::MoveCursor && handled)
    }

    pub fn connect_cursor_action(&self, action: FlowBoxAction, cb: impl Fn(&FlowBoxActionRequest) + 'static) -> HandlerId {
        self.0.actions[action as usize].connect(move |r| { cb(r); false })
    }

    pub fn default_activate_cursor_child(&self) -> Result<(), ToolkitError> {
        self.cursor_child().map_or(Ok(()), |c| self.select_and_activate(&c))
    }

    pub fn default_toggle_cursor_child(&self) -> Result<(), ToolkitError> {
        let Some(c) = self.cursor_child() else { return Ok(()); };
        if c.is_selected() && matches!(self.selection_mode(), ListSelectionMode::Single | ListSelectionMode::Multiple) {
            self.unselect_child(&c)
        } else {
            self.select_and_activate(&c)
        }
    }

    pub fn default_move_cursor(&self, req: &FlowBoxActionRequest) -> Result<bool, ToolkitError> {
        if !self.widget().can_focus() { return Ok(false); }
        let children = self.children();
        let current = self.0.cursor.borrow().as_ref().and_then(WeakFlowBoxChild::upgrade)
            .and_then(|cur| children.iter().position(|c| c.same_child(&cur)));
        let vertical = self.orientation() == BoxOrientation::Vertical;
        let step = match (vertical, req.step) {
            (true, FlowBoxMovementStep::VisualPositions) => FlowBoxMovementStep::DisplayLines,
            (true, FlowBoxMovementStep::DisplayLines) => FlowBoxMovementStep::VisualPositions,
            _ => req.step,
        };
        let mut count = i64::from(req.count);
        let target = match step {
            FlowBoxMovementStep::VisualPositions | FlowBoxMovementStep::DisplayLines => {
                let line = step == FlowBoxMovementStep::DisplayLines;
                if current.is_some() && !line && self.widget().direction() == WidgetLayoutDirection::RightToLeft { count = -count; }
                let mut idx = current;
                while count != 0 {
                    let Some(from) = idx else { break; };
                    idx = self.cursor_neighbor(&children, from, count > 0, line)?;
                    count += if count < 0 { 1 } else { -1 };
                }
                idx
            }
            FlowBoxMovementStep::BufferEnds if count < 0 => children.iter().position(cursor_focusable),
            FlowBoxMovementStep::BufferEnds => children.iter().rposition(cursor_focusable),
            FlowBoxMovementStep::Pages => self.page_target(&children, current, count, vertical)?,
            FlowBoxMovementStep::LogicalPositions => return Err(flow_err(ErrorKind::InvalidArgument, "flow box: invalid layout")),
        };
        let Some(target) = target.filter(|t| Some(*t) != current) else {
            return Ok(self.widget().keynav_failed(if count < 0 { WidgetFocusDirection::Up } else { WidgetFocusDirection::Down })?);
        };
        let child = &children[target];
        if !child.widget().can_focus() {
            if let Some(body) = child.child() {
                body.widget_state().child_focus(if count < 0 { WidgetFocusDirection::TabBackward } else { WidgetFocusDirection::TabForward })?;
            }
        }
        let (extend, modify) = self.current_selection_modifiers()?.unwrap_or((req.extend, req.modify));
        self.update_cursor(child)?;
        if !modify { self.update_selection(child, false, extend)?; }
        Ok(true)
    }

    fn page_target(&self, children: &[FlowBoxChild], current: Option<usize>, count: i64, vertical: bool) -> Result<Option<usize>, ToolkitError> {
        let adj = if vertical { self.hadjustment() } else { self.vadjustment() };
        let inc = adj.map_or(FLOW_BOX_DEFAULT_PAGE_INCREMENT, |a| a.snapshot().page_increment).trunc();
        if inc < f64::from(i32::MIN) || inc > f64::from(i32::MAX) { return Err(flow_err(ErrorKind::InvalidArgument, "flow box: invalid layout")); }
        let page = inc as i64;
        let Some(origin) = current else { return Ok(None); };
        let pos = |i: usize| { let r = children[i].widget().allocation(); i64::from(if vertical { r.x } else { r.y }) };
        let start = pos(origin);
        let line = self.0.line_length.get();
        if line == 0 { return Err(flow_err(ErrorKind::InvalidArgument, "flow box: invalid layout")); }
        let (mut chosen, mut cursor, mut traversed) = (origin, origin, 0usize);
        while let Some(next) = self.cursor_neighbor(children, cursor, count >= 0, false)? {
            if traversed % line == 0 {
                let p = pos(next);
                if (count < 0 && p < start - page) || (count >= 0 && p > start + page) { break; }
            }
            chosen = next; cursor = next; traversed += 1;
        }
        Ok(Some(chosen))
    }

    fn cursor_neighbor(&self, children: &[FlowBoxChild], index: usize, forward: bool, line: bool) -> Result<Option<usize>, ToolkitError> {
        let stride = if line { self.0.line_length.get() } else { 1 };
        if stride == 0 { return Err(flow_err(ErrorKind::InvalidArgument, "flow box: invalid layout")); }
        let mut cur = index;
        loop {
            let mut vis = 0;
            while vis < stride {
                let next = if forward { cur.checked_add(1) } else { cur.checked_sub(1) };
                let Some(n) = next.filter(|n| *n < children.len()) else { return Ok(None); };
                cur = n;
                if cursor_visible(&children[cur]) { vis += 1; }
            }
            let sens = if line { children[cur].widget().is_sensitive() } else { children[cur].widget().is_effectively_sensitive() };
            if sens { return Ok(Some(cur)); }
        }
    }

    fn update_cursor(&self, child: &FlowBoxChild) -> Result<(), ToolkitError> {
        self.0.cursor.replace(Some(child.downgrade()));
        child.widget().grab_focus()?;
        child.widget().queue_draw()?;
        let acc = self.widget().get_accessible().map_err(accessible_error)?;
        let desc = child.widget().get_accessible().map_err(accessible_error)?;
        acc.notify_active_descendant(Some(&desc));
        Ok(())
    }

    fn set_selected(&self, child: &FlowBoxChild, value: bool) -> Result<(), ToolkitError> {
        if child.0.selected.replace(value) == value { return Ok(()); }
        if value { child.widget().set_state_flags(WidgetStateFlags::SELECTED, false)?; }
        else { child.widget().unset_state_flags(WidgetStateFlags::SELECTED)?; }
        Ok(())
    }

    fn update_selection(&self, child: &FlowBoxChild, modify: bool, extend: bool) -> Result<(), ToolkitError> {
        self.update_cursor(child)?;
        let anchor = self.0.anchor.borrow().as_ref().and_then(WeakFlowBoxChild::upgrade);
        match self.selection_mode() {
            ListSelectionMode::None => return Ok(()),
            ListSelectionMode::Browse | ListSelectionMode::Multiple if !extend && !modify => {
                self.unselect_all_internal()?;
                self.set_selected(child, true)?;
                self.0.anchor.replace(Some(child.downgrade()));
            }
            ListSelectionMode::Browse => {
                self.unselect_all_internal()?;
                self.set_selected(child, true)?;
                self.0.anchor.replace(Some(child.downgrade()));
            }
            ListSelectionMode::Single => {
                let was = child.is_selected();
                self.unselect_all_internal()?;
                let sel = !modify || !was;
                self.set_selected(child, sel)?;
                self.0.anchor.replace(sel.then(|| child.downgrade()));
            }
            ListSelectionMode::Multiple if extend => {
                self.unselect_all_internal()?;
                match anchor {
                    Some(a) => self.select_all_between(&a, child, false)?,
                    None => { self.set_selected(child, true)?; self.0.anchor.replace(Some(child.downgrade())); }
                }
            }
            ListSelectionMode::Multiple => self.set_selected(child, !child.is_selected())?,
        }
        self.emit_selection_signal()
    }

    fn unselect_all_internal(&self) -> Result<(), ToolkitError> {
        for c in self.children() { self.set_selected(&c, false)?; }
        Ok(())
    }

    fn select_all_between(&self, first: &FlowBoxChild, last: &FlowBoxChild, modify: bool) -> Result<(), ToolkitError> {
        let children = self.children();
        let pos = |t: &FlowBoxChild| children.iter().position(|c| c.same_child(t));
        let (Some(a), Some(b)) = (pos(first), pos(last)) else { return Err(flow_err(ErrorKind::ForeignChild, "flow box: foreign child")); };
        for c in &children[a.min(b)..=a.max(b)] {
            if cursor_visible(c) { self.set_selected(c, !modify || !c.is_selected())?; }
        }
        Ok(())
    }

    fn focus_default(&self, dir: WidgetFocusDirection) -> Result<bool, ToolkitError> {
        use WidgetFocusDirection as D;
        self.widget().ensure_live()?;
        if !self.widget().can_focus() { return Ok(self.0.container.focus(dir)?); }
        let children = self.children();
        let target = if let Some(focused) = self.0.container.focus_child() {
            let w = focused.widget_state();
            let idx = children.iter().position(|c| c.widget().shares_state_with(&w))
                .ok_or(flow_err(ErrorKind::ForeignChild, "flow box: foreign child"))?;
            if w.child_focus(dir)? { return Ok(true); }
            let (fwd, line) = match dir {
                D::Left | D::TabBackward => (false, false), D::Right | D::TabForward => (true, false),
                D::Up => (false, true), D::Down => (true, true),
            };
            self.cursor_neighbor(&children, idx, fwd, line)?
        } else if let Some(anchor) = self.0.anchor.borrow().as_ref().and_then(WeakFlowBoxChild::upgrade) {
            Some(children.iter().position(|c| c.same_child(&anchor)).ok_or(flow_err(ErrorKind::ForeignChild, "flow box: foreign child"))?)
        } else if matches!(dir, D::Up | D::TabBackward) {
            children.iter().rposition(cursor_focusable)
        } else {
            children.iter().position(cursor_focusable)
        };
        let Some(target) = target else {
            return if matches!(dir, D::Up | D::Down | D::Left | D::Right) { Ok(self.widget().keynav_failed(dir)?) } else { Ok(false) };
        };
        children[target].widget().child_focus(dir)?;
        Ok(true)
    }

    fn contains(&self, child: &FlowBoxChild) -> bool { self.0.children.borrow().iter().any(|e| e.child.same_child(child)) }
    pub fn children(&self) -> Vec<FlowBoxChild> { self.0.children.borrow().iter().map(|e| e.child.clone()).collect() }
    pub fn child_at_index(&self, index: i32) -> Option<FlowBoxChild> {
        usize::try_from(index).ok().and_then(|i| self.0.children.borrow().get(i).map(|e| e.child.clone()))
    }

    pub fn child_at_pos(&self, x: i32, y: i32) -> Option<FlowBoxChild> {
        self.children().into_iter().find(|c| {
            let r = c.widget().allocation();
            cursor_visible(c)
                && i64::from(x) >= i64::from(r.x) && i64::from(x) < i64::from(r.x) + i64::from(r.width)
                && i64::from(y) >= i64::from(r.y) && i64::from(y) < i64::from(r.y) + i64::from(r.height)
        })
    }

    pub fn insert(&self, object: OwnedWidget, position: i32) -> Result<FlowBoxChild, ToolkitError> {
        self.widget().ensure_live()?;
        let object = if object.downcast_ref::<WidgetState>().is_some() { object.widget_state().capture_owning_body()? } else { object };
        let projected = if object.downcast_ref::<FlowBoxChild>().is_some() { None } else { object.widget_state().capture_typed_owned_body::<FlowBoxChild>()? };
        let supplied = object.downcast_ref::<FlowBoxChild>()
            .or_else(|| projected.as_ref().and_then(|b| b.downcast_ref::<FlowBoxChild>())).cloned();
        let (child, owner) = match supplied {
            Some(c) => (c, object),
            None => {
                let c = FlowBoxChild::new();
                c.set_child(Some(&object))?;
                c.widget().set_visible(true)?;
                let o = OwnedWidget::new(c.clone());
                (c, o)
            }
        };
        child.widget().ensure_live()?;
        if child.flow_box().is_some() || child.widget().has_container_parent() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
        }
        let index = self.insertion_position(&child, position);
        let prev_css = index.checked_sub(1).map(|i| self.0.children.borrow()[i].css);
        let css = match prev_css {
            Some(p) => self.0.css_children.insert_after(&child.widget(), Some(p))?,
            None => self.0.css_children.append(&child.widget())?,
        };
        let (weak, weak_c) = (self.downgrade(), child.downgrade());
        let handler = match child.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) {
                if let (Some(f), Some(ch)) = (weak.upgrade(), weak_c.upgrade()) { let _ = f.remove_entry(&ch); }
            }
        }) {
            Ok(h) => h,
            Err(e) => { self.0.css_children.remove(css); return Err(e.into()); }
        };
        child.0.parent.replace(Some(self.downgrade()));
        child.0.selected.set(false);
        self.0.children.borrow_mut().insert(index, ChildEntry { child: child.clone(), css, body_id: None, handler });
        let body_id = match self.0.body.pack_start(owner, false, true, 0) {
            Ok(id) => id,
            Err(e) => { let _ = self.remove_entry(&child); return Err(e.into()); }
        };
        if let Some(e) = self.0.children.borrow_mut().iter_mut().find(|e| e.child.same_child(&child)) { e.body_id = Some(body_id); }
        self.reorder()?;
        self.apply_filter(&child)?;
        self.widget().queue_resize()?;
        Ok(child)
    }

    pub fn remove(&self, child: &FlowBoxChild) -> Result<(), ToolkitError> {
        if !self.contains(child) { return Err(flow_err(ErrorKind::ForeignChild, "flow box: foreign child")); }
        self.remove_entry(child)
    }

    fn remove_entry(&self, child: &FlowBoxChild) -> Result<(), ToolkitError> {
        let entry = {
            let mut ch = self.0.children.borrow_mut();
            let Some(i) = ch.iter().position(|e| e.child.same_child(child)) else { return Ok(()); };
            ch.remove(i)
        };
        self.0.css_children.remove(entry.css);
        for slot in [&self.0.cursor, &self.0.anchor] {
            let mut cur = slot.borrow_mut();
            if cur.as_ref().is_some_and(|c| c.ptr_eq(&child.downgrade())) { cur.take(); }
        }
        let (selected, body_id) = (child.is_selected(), entry.body_id);
        drop(entry);
        if let Some(id) = body_id { self.0.body.remove(id)?; }
        if selected && !self.widget().is_destroyed() && !self.widget().is_in_destruction() { self.emit_selection()?; }
        Ok(())
    }

    fn cleanup(&self) {
        self.0.css_children.retire();
        self.0.native_window.take();
        self.0.line_length.set(0);
        self.0.cursor.replace(None);
        self.0.anchor.replace(None);
        drop(self.0.model_binding.replace(None));
        drop(self.0.children.replace(Vec::new()));
        self.0.activated.disconnect_all();
        self.0.selection.disconnect_all();
        self.0.select_all.disconnect_all();
        self.0.unselect_all.disconnect_all();
        for s in &self.0.actions { s.disconnect_all(); }
    }

    pub fn selected_children(&self) -> Vec<FlowBoxChild> { self.children().into_iter().filter(FlowBoxChild::is_selected).collect() }
    pub fn selection_mode(&self) -> ListSelectionMode { self.0.mode.get() }
    pub(crate) fn commit_selection_mode(&self, mode: ListSelectionMode) { self.0.mode.set(mode); }
    pub fn activate_on_single_click(&self) -> bool { self.0.single_click.get() }
    pub(crate) fn commit_activate_on_single_click(&self, v: bool) { self.0.single_click.set(v); }
    pub fn homogeneous(&self) -> bool { self.0.homogeneous.get() }
    pub fn column_spacing(&self) -> u32 { self.0.column_spacing.get() }
    pub fn row_spacing(&self) -> u32 { self.0.row_spacing.get() }
    pub fn min_children_per_line(&self) -> u32 { self.0.minimum_line.get() }
    pub fn max_children_per_line(&self) -> u32 { self.0.maximum_line.get() }
    pub fn orientation(&self) -> BoxOrientation { self.0.orientation.get() }
    pub fn hadjustment(&self) -> Option<Adjustment> { self.0.adjustments.borrow()[0].as_ref().map(|(a, _)| a.clone()) }
    pub fn vadjustment(&self) -> Option<Adjustment> { self.0.adjustments.borrow()[1].as_ref().map(|(a, _)| a.clone()) }

    fn clear_selection(&self) -> bool { self.children().iter().fold(false, |d, c| d | c.0.selected.replace(false)) }

    fn emit_selection(&self) -> Result<(), ToolkitError> {
        for c in self.children() {
            if c.is_selected() { c.widget().set_state_flags(WidgetStateFlags::SELECTED, false)?; }
            else { c.widget().unset_state_flags(WidgetStateFlags::SELECTED)?; }
        }
        self.emit_selection_signal()
    }

    fn emit_selection_signal(&self) -> Result<(), ToolkitError> {
        let res = self.0.class.selected_children_changed(self);
        self.widget().ensure_live()?;
        self.0.selection.emit(self);
        res
    }

    pub(crate) fn selected_children_changed_default(&self) -> Result<(), ToolkitError> {
        self.widget().get_accessible().map_err(accessible_error)?.notify_selection_changed();
        Ok(())
    }

    pub fn select_child(&self, child: &FlowBoxChild) -> Result<(), ToolkitError> {
        if !self.contains(child) { return Err(flow_err(ErrorKind::ForeignChild, "flow box: foreign child")); }
        child.widget().ensure_live()?;
        let mode = self.selection_mode();
        if mode == ListSelectionMode::None || child.is_selected() { return Ok(()); }
        if mode != ListSelectionMode::Multiple { self.unselect_all_internal()?; }
        self.set_selected(child, true)?;
        self.0.anchor.replace(Some(child.downgrade()));
        self.emit_selection_signal()
    }

    pub fn unselect_child(&self, child: &FlowBoxChild) -> Result<(), ToolkitError> {
        if !self.contains(child) { return Err(flow_err(ErrorKind::ForeignChild, "flow box: foreign child")); }
        if !child.is_selected() || self.selection_mode() == ListSelectionMode::None { return Ok(()); }
        if self.selection_mode() == ListSelectionMode::Multiple { child.0.selected.set(false); } else { self.clear_selection(); }
        self.emit_selection()
    }

    pub fn select_all(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.selection_mode() != ListSelectionMode::Multiple || self.0.children.borrow().is_empty() { return Ok(()); }
        for c in self.children().iter().filter(|c| cursor_visible(c)) { c.0.selected.set(true); }
        self.emit_selection()
    }

    pub fn unselect_all(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.selection_mode() != ListSelectionMode::Browse && self.clear_selection() { self.emit_selection()?; }
        Ok(())
    }

    pub fn selected_foreach(&self, mut cb: impl FnMut(&FlowBox, &FlowBoxChild)) {
        for c in self.selected_children() { cb(self, &c); }
    }

    pub fn set_selection_mode(&self, mode: ListSelectionMode) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let prev = self.selection_mode();
        if prev == mode { return Ok(()); }
        self.commit_selection_mode(mode);
        let dirty = (mode == ListSelectionMode::None || prev == ListSelectionMode::Multiple) && self.clear_selection();
        self.widget().notify_property("selection-mode");
        if dirty { self.emit_selection()?; }
        Ok(())
    }

    pub fn set_activate_on_single_click(&self, value: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.single_click.replace(value) != value { self.widget().notify_property("activate-on-single-click"); }
        Ok(())
    }

    pub fn select_and_activate(&self, child: &FlowBoxChild) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.select_child(child)?;
        self.update_cursor(child)?;
        self.0.activated.emit(child);
        self.0.class.child_activated(self, child)
    }

    pub fn click_child(&self, child: &FlowBoxChild, click_count: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        child.widget().ensure_interactive()?;
        let single = self.activate_on_single_click();
        if (click_count == 1 && single) || (click_count == 2 && !single) { self.select_and_activate(child) }
        else if click_count == 1 { self.select_child(child) }
        else { Ok(()) }
    }

    pub fn emit_select_all(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.select_all.emit(self);
        self.0.class.select_all(self)
    }

    pub fn emit_unselect_all(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.unselect_all.emit(self);
        self.0.class.unselect_all(self)
    }

    pub fn set_sort_func(&self, cb: Option<Rc<FlowBoxSortCallback>>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        drop(self.0.sort.replace(cb));
        self.invalidate_sort()
    }

    pub fn set_filter_func(&self, cb: Option<Rc<FlowBoxFilterCallback>>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        drop(self.0.filter.replace(cb));
        self.refresh_filter()
    }

    pub fn invalidate_sort(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.refresh_sort() { self.refresh_css_order()?; }
        self.reorder()
    }

    pub fn invalidate_filter(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.refresh_filter()
    }

    fn child_changed(&self, child: &FlowBoxChild) -> Result<(), ToolkitError> {
        if !self.contains(child) { return Err(flow_err(ErrorKind::ForeignChild, "flow box: foreign child")); }
        self.widget().ensure_live()?;
        self.refresh_sort();
        self.refresh_filter()?;
        self.reorder()
    }

    fn insertion_position(&self, child: &FlowBoxChild, position: i32) -> usize {
        let len = self.0.children.borrow().len();
        let idx = match self.0.sort.borrow().clone() {
            Some(sort) => self.children().partition_point(|e| sort(e, child) != Ordering::Greater),
            None => usize::try_from(position).unwrap_or(len),
        };
        idx.min(self.0.children.borrow().len())
    }

    fn apply_filter(&self, child: &FlowBoxChild) -> Result<(), ToolkitError> {
        let vis = self.0.filter.borrow().clone().is_none_or(|f| f(child));
        Ok(child.widget().set_child_visible(vis)?)
    }

    fn refresh_sort(&self) -> bool {
        let Some(sort) = self.0.sort.borrow().clone() else { return false; };
        let mut order = self.children();
        order.sort_by(|l, r| sort(l, r));
        self.0.children.borrow_mut().sort_by_key(|e| order.iter().position(|c| c.same_child(&e.child)).unwrap_or(usize::MAX));
        true
    }

    fn refresh_css_order(&self) -> Result<(), ToolkitError> {
        let order: Vec<_> = self.0.children.borrow().iter().map(|e| e.css).collect();
        for p in order.windows(2) { self.0.css_children.move_after(p[1], Some(p[0]))?; }
        Ok(())
    }

    fn refresh_filter(&self) -> Result<(), ToolkitError> {
        for c in self.children() { self.apply_filter(&c)?; }
        Ok(())
    }

    fn reorder(&self) -> Result<(), ToolkitError> {
        let order: Vec<_> = self.0.children.borrow().iter().filter_map(|e| e.body_id).collect();
        for (pos, id) in order.into_iter().enumerate() {
            self.0.body.reorder_child(id, i32::try_from(pos).unwrap_or(i32::MAX))?;
        }
        Ok(())
    }

    fn set_layout_prop<T: Copy + PartialEq>(&self, slot: &Cell<T>, value: T, prop: &'static str) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if slot.replace(value) != value {
            self.widget().queue_resize()?;
            self.widget().notify_property(prop);
        }
        Ok(())
    }

    pub fn set_homogeneous(&self, v: bool) -> Result<(), ToolkitError> { self.set_layout_prop(&self.0.homogeneous, v, "homogeneous") }
    pub fn set_column_spacing(&self, v: u32) { let _ = self.set_layout_prop(&self.0.column_spacing, v, "column-spacing"); }
    pub fn set_row_spacing(&self, v: u32) { let _ = self.set_layout_prop(&self.0.row_spacing, v, "row-spacing"); }
    pub fn set_min_children_per_line(&self, v: u32) { let _ = self.set_layout_prop(&self.0.minimum_line, v, "min-children-per-line"); }
    pub fn set_max_children_per_line(&self, v: u32) { let _ = self.set_layout_prop(&self.0.maximum_line, v.max(1), "max-children-per-line"); }
    pub fn set_orientation(&self, o: BoxOrientation) -> Result<(), ToolkitError> { self.set_layout_prop(&self.0.orientation, o, "orientation") }
    pub fn set_hadjustment(&self, a: Option<Adjustment>) -> Result<(), ToolkitError> { self.set_adjustment(0, a) }
    pub fn set_vadjustment(&self, a: Option<Adjustment>) -> Result<(), ToolkitError> { self.set_adjustment(1, a) }

    fn set_adjustment(&self, axis: usize, adj: Option<Adjustment>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let installed = adj.clone().map(|a| {
            let weak = self.downgrade();
            let h = a.connect_value_changed(move |_| { if let Some(f) = weak.upgrade() { let _ = f.widget().queue_allocate(); } });
            (a, h)
        });
        if let Some((old, h)) = std::mem::replace(&mut self.0.adjustments.borrow_mut()[axis], installed) {
            old.disconnect_value_changed(h);
        }
        if axis == 0 { self.0.container.set_focus_hadjustment(adj); } else { self.0.container.set_focus_vadjustment(adj); }
        Ok(self.widget().queue_allocate()?)
    }

    pub(crate) fn retire_scroll_adjustments(&self) {
        if !self.widget().is_destroyed() { return; }
        for (a, h) in std::mem::take(&mut *self.0.adjustments.borrow_mut()).into_iter().flatten() { a.disconnect_value_changed(h); }
        self.0.container.retire_focus_adjustments();
    }

    pub(crate) fn allocate_explicit(&self, allocation: GdkRectangle, cells: &[(FlowBoxChild, GdkRectangle)], line_length: usize) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if cells.iter().any(|(c, _)| !self.contains(c)) { return Err(flow_err(ErrorKind::ForeignChild, "flow box: foreign child")); }
        let alloc_err = |e| ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidGeometry, format!("flow box: allocation: {e:?}"));
        self.widget().set_allocation_unchecked(allocation).map_err(alloc_err)?;
        self.0.line_length.set(line_length);
        for (c, r) in cells { c.widget().set_allocation_unchecked(*r).map_err(alloc_err)?; }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_child_activated(&FlowBoxChild) => [0.activated];
        pub connect connect_selected_children_changed(&FlowBox) => [0.selection];
        pub connect connect_select_all(&FlowBox) => [0.select_all];
        pub connect connect_unselect_all(&FlowBox) => [0.unselect_all];
    }

    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.activated.disconnect(h) || self.0.selection.disconnect(h) || self.0.select_all.disconnect(h)
            || self.0.unselect_all.disconnect(h) || self.0.actions.iter().any(|s| s.disconnect(h))
    }
}

fn opposite_axis(a: WidgetLayoutAxis) -> WidgetLayoutAxis {
    if a == WidgetLayoutAxis::Horizontal { WidgetLayoutAxis::Vertical } else { WidgetLayoutAxis::Horizontal }
}

struct FlowChildWidgetClass(Weak<ChildInner>);

impl FlowChildWidgetClass {
    fn request_mode(&self) -> WidgetRequestMode {
        if self.0.upgrade().and_then(|i| FlowBoxChild(i).flow_box()).is_some_and(|f| f.orientation() == BoxOrientation::Vertical) {
            WidgetRequestMode::WidthForHeight
        } else { WidgetRequestMode::HeightForWidth }
    }

    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(body) = self.0.upgrade().and_then(|i| FlowBoxChild(i).child()) else { return NO_REQUEST; };
        let w = body.widget_state();
        if !w.is_visible() { return NO_REQUEST; }
        let ctx = matches!((axis, self.request_mode()),
            (WidgetLayoutAxis::Vertical, WidgetRequestMode::HeightForWidth) | (WidgetLayoutAxis::Horizontal, WidgetRequestMode::WidthForHeight));
        (|| {
            let c = match (ctx, for_size < 0) {
                (true, true) => w.preferred_axis(opposite_axis(axis), -1)?.natural,
                (true, false) => for_size,
                (false, _) => -1,
            };
            w.preferred_axis(axis, c)
        })().unwrap_or(FAILED_REQUEST)
    }
}

impl WidgetClass for FlowChildWidgetClass {
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let c = self.0.upgrade().map(FlowBoxChild).ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?;
        c.focus_default(req.direction).map_err(|e| e.to_widget_error())
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { self.request_mode() }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1) }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h) }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?;
        if let Some(b) = self.0.upgrade().and_then(|i| FlowBoxChild(i).child()).map(|b| b.widget_state()) {
            if b.is_visible() && b.is_child_visible() { b.size_allocate_with_baseline(alloc, baseline)?; }
        }
        Ok(())
    }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> { draw_container_children(draw) }
}

struct FlowWidgetClass(Weak<FlowInner>);
struct FlowGeometry { cells: Vec<(FlowBoxChild, GdkRectangle)>, main: i64, cross: i64, line_length: usize }
#[derive(Clone, Copy, Default)]
struct FlowRequest { minimum: i64, natural: i64 }
impl FlowRequest { fn max(self, o: Self) -> Self { Self { minimum: self.minimum.max(o.minimum), natural: self.natural.max(o.natural) } } }
struct FlowItem { child: FlowBoxChild, main: FlowRequest }

fn invalid_req() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request") }

fn flow_request(s: WidgetAxisSize) -> Result<FlowRequest, ToolkitError> {
    if s.minimum < 0 || s.natural < s.minimum { return Err(invalid_req()); }
    Ok(FlowRequest { minimum: i64::from(s.minimum), natural: i64::from(s.natural) })
}

fn to_i32(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(|_| invalid_req()) }

fn flow_distribute(available: i64, sizes: &mut [FlowRequest]) -> Result<i64, ToolkitError> {
    let min: i64 = sizes.iter().map(|s| s.minimum).sum();
    let extra = u32::try_from((available - min).max(0)).map_err(|_| invalid_req())?;
    let mut reqs = sizes.iter().map(|s| {
        crate::layout::RequestedSize::new(u32::try_from(s.minimum).map_err(|_| invalid_req())?, u32::try_from(s.natural).map_err(|_| invalid_req())?)
            .map_err(|_| invalid_req())
    }).collect::<Result<Vec<_>, _>>()?;
    let left = crate::layout::distribute_natural_allocation(extra, &mut reqs).map_err(|_| invalid_req())?;
    for (s, r) in sizes.iter_mut().zip(reqs) { s.minimum = i64::from(r.minimum()); }
    Ok(i64::from(left))
}

fn flow_offset(align: WidgetAlignment, extra: i64) -> i64 {
    match align { WidgetAlignment::Center => extra / 2, WidgetAlignment::End => extra, _ => 0 }
}

fn fill_tracks(tracks: &mut [FlowRequest], extra: i64) {
    let count = tracks.len() as i64;
    for (i, t) in tracks.iter_mut().enumerate() { t.minimum += extra / count + i64::from((i as i64) < extra % count); }
}

impl FlowBox {
    fn layout_items(&self) -> Result<Vec<FlowItem>, ToolkitError> {
        let axis = if self.orientation() == BoxOrientation::Horizontal { WidgetLayoutAxis::Horizontal } else { WidgetLayoutAxis::Vertical };
        self.children().into_iter().filter(cursor_visible)
            .map(|child| Ok(FlowItem { main: flow_request(child.widget().preferred_axis(axis, -1)?)?, child }))
            .collect()
    }

    fn main_request(&self, items: &[FlowItem]) -> Result<FlowRequest, ToolkitError> {
        let sp = i64::from(if self.orientation() == BoxOrientation::Horizontal { self.column_spacing() } else { self.row_spacing() });
        let low = self.min_children_per_line().max(1) as usize;
        let high = self.max_children_per_line().max(self.min_children_per_line()).max(1) as usize;
        let max = items.iter().fold(FlowRequest::default(), |m, i| m.max(i.main));
        let span = |s: i64, n: usize| i64::try_from(i128::from(s) * n as i128 + i128::from(sp) * (n as i128 - 1)).map_err(|_| invalid_req());
        if self.homogeneous() { return Ok(FlowRequest { minimum: span(max.minimum, low)?, natural: span(max.natural, high)? }); }
        if low == 1 { return Ok(max); }
        let sum = |n: usize| {
            let t = Self::aligned_tracks(items, n, false);
            let g = sp * (n as i64 - 1);
            FlowRequest { minimum: t.iter().map(|s| s.minimum).sum::<i64>() + g, natural: t.iter().map(|s| s.natural).sum::<i64>() + g }
        };
        let mut size = sum(low);
        if high > low { size.natural = sum(high).natural; }
        Ok(size)
    }

    fn aligned_tracks(items: &[FlowItem], count: usize, trailing: bool) -> Vec<FlowRequest> {
        let mut tracks = vec![FlowRequest::default(); count];
        let extra = items.len() % count;
        for (i, item) in items.iter().enumerate() {
            let mut pos = i % count;
            if trailing && extra > 0 && i >= items.len() - extra { pos += count - extra; }
            tracks[pos] = tracks[pos].max(item.main);
        }
        tracks
    }

    fn flow_layout(&self, items: &[FlowItem], extent: i32, cross_extent: Option<i32>) -> Result<(FlowGeometry, FlowRequest), ToolkitError> {
        let horiz = self.orientation() == BoxOrientation::Horizontal;
        let (sp, csp, ma, ca) = if horiz {
            (i64::from(self.column_spacing()), i64::from(self.row_spacing()), self.widget().horizontal_alignment(), self.widget().vertical_alignment())
        } else {
            (i64::from(self.row_spacing()), i64::from(self.column_spacing()), self.widget().vertical_alignment(), self.widget().horizontal_alignment())
        };
        let natural = items.iter().map(|i| i.main.natural).max().unwrap_or(0);
        if natural <= 0 {
            return Ok((FlowGeometry { cells: Vec::new(), main: 0, cross: 0, line_length: 0 }, FlowRequest::default()));
        }
        let hom = self.homogeneous();
        let avail = i64::from(extent).max(0);
        let mut cnt = avail / (natural + sp);
        if cnt * sp + (cnt + 1) * natural <= avail { cnt += 1; }
        let mut count = usize::try_from(cnt.max(i64::from(self.min_children_per_line().max(1))).min(i64::from(self.max_children_per_line()))).map_err(|_| invalid_req())?;
        if count == 0 { return Err(invalid_req()); }
        let trailing = ma == WidgetAlignment::End;
        let mut tracks = Self::aligned_tracks(items, count, trailing);
        if !hom {
            let max_l = self.max_children_per_line() as usize;
            let mut ln = tracks.iter().map(|s| s.natural).sum::<i64>() + sp * (count as i64 - 1);
            while ln < avail && count < max_l {
                let cand = Self::aligned_tracks(items, count + 1, trailing);
                ln = cand.iter().map(|s| s.natural).sum::<i64>() + sp * count as i64;
                if ln > avail { break; }
                count += 1; tracks = cand;
            }
        }
        let lines = items.len().div_ceil(count);
        let main_space = avail - sp * (count as i64 - 1);
        let mut extra = if hom {
            let mut sz = main_space / count as i64;
            if ma != WidgetAlignment::Fill { sz = sz.min(natural); }
            if sz < 0 { return Err(invalid_req()); }
            tracks.fill(FlowRequest { minimum: sz, natural: sz });
            main_space - sz * count as i64
        } else {
            let req_sp = if cross_extent.is_none() && !horiz { csp } else { sp };
            flow_distribute(avail - req_sp * (count as i64 - 1), &mut tracks)?
        };
        let cross_axis = if horiz { WidgetLayoutAxis::Vertical } else { WidgetLayoutAxis::Horizontal };
        let mut line_sizes = vec![FlowRequest::default(); lines];
        if hom {
            let mut m = FlowRequest::default();
            for item in items { m = m.max(flow_request(item.child.widget().preferred_axis(cross_axis, to_i32(tracks[0].minimum)?)?)?); }
            line_sizes.fill(m);
        } else {
            for (i, item) in items.iter().enumerate() {
                let p = i % count;
                let w = tracks[p].minimum + i64::from(ma == WidgetAlignment::Fill && (p as i64) < extra);
                let r = flow_request(item.child.widget().preferred_axis(cross_axis, to_i32(w)?)?)?;
                line_sizes[i / count] = line_sizes[i / count].max(r);
            }
        }
        let (mut meas, mut vis_lines) = (FlowRequest::default(), 0);
        for l in line_sizes.iter().filter(|l| l.natural > 0) {
            if vis_lines > 0 { meas.minimum += csp; meas.natural += csp; }
            meas.minimum += l.minimum; meas.natural += l.natural;
            vis_lines += 1;
        }
        let line_gaps = csp * (lines as i64 - 1);
        if hom {
            meas.minimum = line_sizes[0].minimum * lines as i64 + line_gaps;
            meas.natural = line_sizes[0].natural * lines as i64 + line_gaps;
        }
        let cross_avail = cross_extent.map_or(meas.natural, i64::from);
        let mut cross_extra = if hom {
            let mut sz = (cross_avail - line_gaps) / lines as i64;
            if ca != WidgetAlignment::Fill { sz = sz.min(line_sizes[0].natural); }
            if sz < 0 { return Err(invalid_req()); }
            line_sizes.fill(FlowRequest { minimum: sz, natural: sz });
            cross_avail - line_gaps - sz * lines as i64
        } else {
            flow_distribute(cross_avail - csp * (vis_lines as i64 - 1).max(0), &mut line_sizes)?
        };
        let (main_off, cross_off) = (flow_offset(ma, extra), flow_offset(ca, cross_extra));
        if ma == WidgetAlignment::Fill { fill_tracks(&mut tracks, extra); extra = 0; }
        if ca == WidgetAlignment::Fill && !hom { fill_tracks(&mut line_sizes, cross_extra); cross_extra = 0; }
        let main = tracks.iter().map(|s| s.minimum).sum::<i64>() + sp * (count as i64 - 1) + extra;
        let cross = line_sizes.iter().map(|s| s.minimum).sum::<i64>() + line_gaps + cross_extra;
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let full_w = if horiz { avail } else { cross_avail };
        let mut cells = Vec::with_capacity(items.len());
        let mut line_off = cross_off;
        for (line, chs) in items.chunks(count).enumerate() {
            let leading = if trailing && chs.len() < count { count - chs.len() } else { 0 };
            let mut item_off = main_off + tracks.iter().take(leading).map(|s| s.minimum + sp).sum::<i64>();
            for (col, item) in chs.iter().enumerate() {
                let (along, across) = (tracks[leading + col].minimum, line_sizes[line].minimum);
                let (mut x, y, w, h) = if horiz { (item_off, line_off, along, across) } else { (line_off, item_off, across, along) };
                if rtl { x = full_w - x - w; }
                cells.push((item.child.clone(), GdkRectangle { x: to_i32(x)?, y: to_i32(y)?, width: to_i32(w)?, height: to_i32(h)? }));
                item_off += along + sp;
            }
            line_off += line_sizes[line].minimum + csp;
        }
        Ok((FlowGeometry { cells, main, cross, line_length: count }, meas))
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        if self.0.native_window.borrow().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already realized"));
        }
        let win = realize_own_window(&w, FLOW_BOX_NATIVE_EVENTS)?;
        self.0.native_window.replace(Some(FlowNativeWindow(win)));
        Ok(())
    }

    fn configure_native(&self) -> Result<(), ToolkitError> {
        let Some(win) = self.0.native_window.borrow().as_ref().map(|n| n.0.clone()) else { return Ok(()); };
        let a = self.widget().allocation();
        wait_window(&win, win.move_resize(f64::from(a.x), f64::from(a.y), f64::from(a.width), f64::from(a.height)))?;
        Ok(())
    }
}

impl FlowWidgetClass {
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(flow) = self.0.upgrade().map(FlowBox) else { return NO_REQUEST; };
        if let Some(r) = flow.0.class.clone().measure(&flow, axis, for_size) { return r; }
        (|| {
            let items = flow.layout_items()?;
            let mr = flow.main_request(&items)?;
            let main = (axis == WidgetLayoutAxis::Horizontal) == (flow.orientation() == BoxOrientation::Horizontal);
            let r = if main { mr } else { flow.flow_layout(&items, to_i32(i64::from(for_size).max(mr.minimum))?, None)?.1 };
            Ok::<_, ToolkitError>(WidgetAxisSize { minimum: to_i32(r.minimum)?, natural: to_i32(r.natural)? })
        })().unwrap_or(FAILED_REQUEST)
    }
}

impl WidgetClass for FlowWidgetClass {
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> {
        self.0.upgrade().map(FlowBox).ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.realize_native()
    }
    fn unrealize<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let f = self.0.upgrade().map(FlowBox).ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?;
            let req = f.widget().unrealize_default().await?;
            f.0.native_window.take();
            Ok(req)
        })
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let f = self.0.upgrade().map(FlowBox).ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?;
        f.0.class.clone().focus(&f, req.direction).map_err(|e| e.to_widget_error())
    }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(f) = self.0.upgrade().map(FlowBox) else { return Ok(false); };
        if let Some(h) = f.0.class.clone().draw(&f, draw) { return Ok(h); }
        draw_css_box(&draw.widget, &draw.context, draw.widget.allocation())?;
        draw_container_children(draw)
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        if self.0.upgrade().is_some_and(|i| i.orientation.get() == BoxOrientation::Vertical) { WidgetRequestMode::WidthForHeight } else { WidgetRequestMode::HeightForWidth }
    }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1) }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h) }

    fn size_allocate(&self, widget: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        widget.set_allocation(alloc)?;
        let Some(flow) = self.0.upgrade().map(FlowBox) else { return Ok(()); };
        if widget.get_realized() {
            flow.configure_native().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        }
        if flow.0.class.clone().size_allocate(&flow, alloc) { return Ok(()); }
        let horiz = flow.orientation() == BoxOrientation::Horizontal;
        let (ext, crs) = if horiz { (alloc.width, alloc.height) } else { (alloc.height, alloc.width) };
        let items = flow.layout_items()?;
        let (geom, _) = flow.flow_layout(&items, ext, Some(crs))?;
        let (w, h) = if horiz { (geom.main, geom.cross) } else { (geom.cross, geom.main) };
        if geom.line_length > 0 { flow.0.line_length.set(geom.line_length); }
        for (adj, ext, page) in [(flow.hadjustment(), w, alloc.width), (flow.vadjustment(), h, alloc.height)] {
            if let Some(a) = adj {
                let p = f64::from(page);
                a.configure(a.snapshot().value, 0.0, ext.max(i64::from(page)) as f64, 1.0, p, p).map_err(|_| invalid_req())?;
            }
        }
        let scroll = |a: Option<Adjustment>| a.map_or(0, |a| a.snapshot().value.floor() as i64);
        let (l, t) = if widget.get_has_window() { (0, 0) } else { (i64::from(alloc.x), i64::from(alloc.y)) };
        let (x, y) = (l - scroll(flow.hadjustment()), t - scroll(flow.vadjustment()));
        for (child, mut rect) in geom.cells {
            rect.x = to_i32(x + i64::from(rect.x))?;
            rect.y = to_i32(y + i64::from(rect.y))?;
            child.widget().size_allocate_with_baseline(rect, -1)?;
        }
        Ok(())
    }
}
