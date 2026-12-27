//! GTK3 container component (`GtkContainer`): child lifecycle, focus sorting/chain,
//! border-width/margin adjustments, CSS box extents & painting, and native child-window helpers.

use crate::accessibility::ContainerAccessible;
use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::column_store::{ColumnType, ColumnValue};
use crate::css::CssComputedStyle;
use crate::css_paint::{CssBoxPainter, paint_css_box_in_allocation};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GdkEvent, GdkEventMask};
use crate::gdk_window::{GdkWindow, GdkWindowParent};
use crate::geometry::{GdkRectangle, GeometryError, PixelRect};
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    WidgetChange, WidgetDraw, WidgetDrawContext, WidgetError, WidgetFocusDirection, WidgetState,
};
use crate::widget_box::{
    WidgetBox, WidgetBoxAllocation, WidgetBoxChildId, WidgetBoxChildRequest, WidgetBoxPack,
};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis,
    WidgetLayoutDirection,
};
use crate::widget_object::{OwnedWidget, WeakOwnedWidget, WidgetObject};
use crate::widget_path::WidgetPath;
use crate::x11::X11Request;
use crate::x11_worker::X11WorkerError;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt;
use std::rc::{Rc, Weak};

pub(crate) const CONTAINER_BORDER_EDGES: u32 = 2;

fn werr(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, kind, msg)
}
fn not_child() -> ToolkitError { werr(ErrorKind::ForeignChild, "container: not child") }
fn inv_prop() -> ToolkitError { werr(ErrorKind::InvalidProperty, "container: invalid property") }
fn inv_req() -> ToolkitError { werr(ErrorKind::InvalidArgument, "widget class: invalid request") }
fn class_error(e: ToolkitError) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("container: class: {:?}", Box::new(e)))
}
fn class_drawing(e: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)))
}

#[derive(Debug)]
pub enum ContainerDrawFailure {
    Container(Box<ToolkitError>),
    Source(Box<ToolkitError>),
    Widget(WidgetError),
    Native(Box<ToolkitError>),
    Geometry(GeometryError),
    MissingWindow,
    ScaleMismatch,
    CoordinateRange,
    Stale,
}

impl fmt::Display for ContainerDrawFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "container draw: {self:?}") }
}

impl std::error::Error for ContainerDrawFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Container(e) | Self::Source(e) | Self::Native(e) => Some(e.as_ref()),
            Self::Widget(e) => Some(e),
            Self::Geometry(e) => Some(e),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerResizeMode { Parent, Queue, Immediate }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ContainerResizeQueue { Parent, Queued, Handled }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerChildType { Widget, None }

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ContainerChildProperty { Expand, Fill, Padding, PackType, Position }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerChildValue {
    Boolean(bool),
    Padding(u16),
    PackType(WidgetBoxPack),
    Position(i32),
}

#[derive(Clone)]
pub struct ContainerChildNotification {
    pub child: OwnedWidget,
    pub property: ContainerChildProperty,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerProperty { BorderWidth, ResizeMode, Child }

#[derive(Clone)]
pub enum ContainerValue {
    BorderWidth(u16),
    ResizeMode(ContainerResizeMode),
    Child(OwnedWidget),
}

#[derive(Clone)]
pub enum ContainerEvent {
    Added(OwnedWidget),
    Removed(OwnedWidget),
    CheckResize,
    FocusChild(Option<OwnedWidget>),
}

pub trait ContainerClass {
    fn get_path_for_child(&self, c: &Container, child: &WidgetState) -> Result<WidgetPath, ToolkitError> {
        c.get_path_for_child_default(child)
    }
    fn add(&self, c: &Container, child: &OwnedWidget) -> Result<(), ToolkitError> { c.add_default(child) }
    fn remove(&self, c: &Container, child: &OwnedWidget) -> Result<(), ToolkitError> { c.remove_default(child) }
    fn forall(&self, c: &Container, _include_internals: bool) -> Result<Vec<OwnedWidget>, ToolkitError> {
        Ok(c.children_default())
    }
    fn composite_name(&self, c: &Container, child: &WidgetState) -> Result<Option<String>, ToolkitError> {
        c.child_default_composite_name(child)
    }
    fn child_type(&self, _: &Container) -> ContainerChildType { ContainerChildType::Widget }
    fn get_child_property(&self, c: &Container, child: &OwnedWidget, p: ContainerChildProperty) -> Result<ContainerChildValue, ToolkitError> {
        c.child_property_default(child, p)
    }
    fn set_child_property(&self, c: &Container, child: &OwnedWidget, p: ContainerChildProperty, v: ContainerChildValue) -> Result<(), ToolkitError> {
        c.set_child_property_default(child, p, v)
    }
    fn set_focus_child(&self, c: &Container, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        c.set_focus_child_default(child)
    }
    fn check_resize(&self, c: &Container) -> Result<(), ToolkitError> { c.check_resize_default() }
}

struct DefaultContainerClass;
impl ContainerClass for DefaultContainerClass {}

struct ContainerInner {
    body: WidgetBox,
    metadata: ContainerClassMetadata,
    class: Rc<dyn ContainerClass>,
    concrete_owner_source: RefCell<Option<Weak<dyn Any>>>,
    border_width: Cell<u16>,
    resize_mode: Cell<ContainerResizeMode>,
    resize_queued: Cell<bool>,
    reallocate_redraws: Cell<bool>,
    focus_child: RefCell<Option<OwnedWidget>>,
    focus_chain: RefCell<Option<Vec<WeakOwnedWidget>>>,
    horizontal: RefCell<Option<Adjustment>>,
    vertical: RefCell<Option<Adjustment>>,
    changed: Signal<ContainerEvent>,
    child_notify: Signal<ContainerChildNotification>,
}

fn stranger_child_value(p: ContainerChildProperty) -> ContainerChildValue {
    match p {
        ContainerChildProperty::Expand | ContainerChildProperty::Fill => ContainerChildValue::Boolean(false),
        ContainerChildProperty::Padding => ContainerChildValue::Padding(0),
        ContainerChildProperty::PackType => ContainerChildValue::PackType(WidgetBoxPack::Start),
        ContainerChildProperty::Position => ContainerChildValue::Position(-1),
    }
}

fn child_property_name(p: ContainerChildProperty) -> &'static str {
    match p {
        ContainerChildProperty::Expand => "expand",
        ContainerChildProperty::Fill => "fill",
        ContainerChildProperty::Padding => "padding",
        ContainerChildProperty::PackType => "pack-type",
        ContainerChildProperty::Position => "position",
    }
}

#[derive(Clone)]
pub struct Container {
    inner: Rc<ContainerInner>,
    body: WidgetBox,
    _concrete_owner: Option<Rc<dyn Any>>,
}

#[derive(Clone)]
pub struct WeakContainer(Weak<ContainerInner>);

impl WeakContainer {
    pub fn upgrade(&self) -> Option<Container> {
        let inner = self.0.upgrade()?;
        let concrete_owner = match inner.concrete_owner_source.borrow().clone() {
            Some(src) => Some(src.upgrade()?),
            None => None,
        };
        Some(Container { body: inner.body.clone(), inner, _concrete_owner: concrete_owner })
    }
}

impl Default for Container {
    fn default() -> Self { Self::new(BoxOrientation::Vertical) }
}

impl WidgetObject for Container {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.add(child).map_err(ToolkitError::class) }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.remove(child).map_err(ToolkitError::class) }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.capture_children(false).map_err(|_| werr(ErrorKind::Unavailable, "widget: hierarchy unavailable"))
    }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.capture_children(true).map_err(|_| werr(ErrorKind::Unavailable, "widget: hierarchy unavailable"))
    }
}

fn focus_coordinates(container: &WidgetState, widget: &WidgetState) -> Result<Option<GdkRectangle>, ToolkitError> {
    let Some((x, y)) = widget.translate_coordinates(container, 0, 0)? else { return Ok(None) };
    Ok(Some(GdkRectangle { x, y, ..widget.allocation() }))
}
fn focus_center(r: GdkRectangle) -> (i64, i64) { (i64::from(r.x) + i64::from(r.width / 2), i64::from(r.y) + i64::from(r.height / 2)) }
fn is_tab(d: WidgetFocusDirection) -> bool { matches!(d, WidgetFocusDirection::TabForward | WidgetFocusDirection::TabBackward) }

pub(crate) fn all_focus_children(widget: &WidgetState) -> Result<Vec<WidgetState>, ToolkitError> {
    let Some(body) = widget.capture_owned_body()? else { return Ok(Vec::new()) };
    Ok(body.all_children()?.iter().map(OwnedWidget::widget_state).collect())
}

pub(crate) fn container_focus(widget: &WidgetState, mut children: Vec<WidgetState>, direction: WidgetFocusDirection) -> Result<bool, ToolkitError> {
    if widget.can_focus() {
        if widget.has_focus() { return Ok(false); }
        widget.grab_focus()?;
        return Ok(true);
    }
    let sorted = match widget.get_focus_chain() {
        Some(mut chain) if is_tab(direction) => {
            if direction == WidgetFocusDirection::TabBackward { chain.reverse(); }
            chain
        }
        Some(chain) => focus_sort(widget, chain, direction)?,
        None => { children.reverse(); focus_sort(widget, children, direction)? }
    };
    focus_move(widget, &sorted, direction)
}

fn focus_move(container: &WidgetState, children: &[WidgetState], direction: WidgetFocusDirection) -> Result<bool, ToolkitError> {
    let mut waiting = container.get_focus_child();
    for child in children {
        if child.is_destroyed() { continue; }
        if let Some(cur) = &waiting {
            if !cur.shares_state_with(child) { continue; }
            waiting = None;
        } else if !child.is_drawable() || !child.is_ancestor(container)? {
            continue;
        }
        if child.child_focus(direction)? { return Ok(true); }
    }
    Ok(false)
}

fn focus_sort(container: &WidgetState, children: Vec<WidgetState>, direction: WidgetFocusDirection) -> Result<Vec<WidgetState>, ToolkitError> {
    use WidgetFocusDirection as D;
    let mut children: Vec<WidgetState> = children.into_iter().filter(WidgetState::get_realized).collect();
    children.reverse();
    if is_tab(direction) {
        let rtl = container.direction() == WidgetLayoutDirection::RightToLeft;
        children.sort_by(|a, b| {
            let ((ax, ay), (bx, by)) = (focus_center(a.allocation()), focus_center(b.allocation()));
            ay.cmp(&by).then_with(|| if rtl { bx.cmp(&ax) } else { ax.cmp(&bx) })
        });
        if direction == D::TabBackward { children.reverse(); }
        return Ok(children);
    }
    let (reverse, vertical) = (matches!(direction, D::Up | D::Left), matches!(direction, D::Up | D::Down));
    let old = find_old_focus(container, &children);
    let old_rect = match &old { Some(o) => focus_coordinates(container, o)?, None => None };
    let center = if let Some(or) = old_rect {
        let (l, t, r_old, b_old) = (i64::from(or.x), i64::from(or.y), i64::from(or.x) + i64::from(or.width), i64::from(or.y) + i64::from(or.height));
        let mut kept = Vec::new();
        for c in children.drain(..) {
            let keep = old.as_ref().is_some_and(|o| o.shares_state_with(&c))
                || focus_coordinates(container, &c)?.is_some_and(|a| {
                    let (x, y, r, b) = (i64::from(a.x), i64::from(a.y), i64::from(a.x) + i64::from(a.width), i64::from(a.y) + i64::from(a.height));
                    match direction {
                        D::Up => r > l && x < r_old && y <= t,
                        D::Down => r > l && x < r_old && b >= b_old,
                        D::Left => b > t && y < b_old && x <= l,
                        _ => b > t && y < b_old && r >= r_old,
                    }
                });
            if keep { kept.push(c); }
        }
        children = kept;
        focus_center(or)
    } else {
        let focus = container.containing_window()?.and_then(|w| w.get_focus());
        let coords = match &focus { Some(f) => focus_coordinates(container, &f.widget_state())?, None => None };
        let alloc = container.allocation();
        let fb = if container.get_has_window() { GdkRectangle { x: 0, y: 0, ..alloc } } else { alloc };
        let (x, y) = focus_center(coords.unwrap_or(fb));
        let edge = |start: i32, sz: i32| i64::from(start) + if reverse { i64::from(sz) } else { 0 };
        if vertical { (x, edge(fb.y, fb.height)) } else { (edge(fb.x, fb.width), y) }
    };
    let mut keyed = Vec::with_capacity(children.len());
    for c in children {
        let r = focus_coordinates(container, &c)?.unwrap_or_else(|| c.allocation());
        keyed.push((focus_center(r), c));
    }
    keyed.sort_by(|((ax, ay), _), ((bx, by), _)| {
        let (pri, sec) = if vertical { (ay.cmp(by), (ax - center.0).abs().cmp(&(bx - center.0).abs())) }
            else { (ax.cmp(bx), (ay - center.1).abs().cmp(&(by - center.1).abs())) };
        pri.then_with(|| if reverse { sec.reverse() } else { sec })
    });
    if reverse { keyed.reverse(); }
    Ok(keyed.into_iter().map(|(_, c)| c).collect())
}

fn find_old_focus(container: &WidgetState, children: &[WidgetState]) -> Option<WidgetState> {
    'outer: for child in children {
        let mut cur = child.clone();
        while !cur.shares_state_with(container) {
            let Some(p) = cur.container_parent() else { continue 'outer };
            if !p.get_focus_child().is_some_and(|f| f.shares_state_with(&cur)) { continue 'outer; }
            cur = p;
        }
        return Some(child.clone());
    }
    None
}

pub(crate) fn reveal_focus_child(child: &WidgetState, h: Option<Adjustment>, v: Option<Adjustment>) -> Result<(), ToolkitError> {
    if h.is_none() && v.is_none() { return Ok(()); }
    let mut deepest = child.clone();
    while let Some(next) = deepest.get_focus_child() { deepest = next; }
    if !deepest.get_realized() || !child.get_realized() { return Ok(()); }
    let Some((x, y)) = deepest.translate_coordinates(child, 0, 0)? else { return Ok(()) };
    let (alloc, sz) = (child.allocation(), deepest.allocation());
    let (left, top) = (f64::from(x) + f64::from(alloc.x), f64::from(y) + f64::from(alloc.y));
    if let Some(v) = v { v.clamp_page(top, top + f64::from(sz.height))?; }
    if let Some(h) = h { h.clamp_page(left, left + f64::from(sz.width))?; }
    Ok(())
}

impl Container {
    pub fn new(orientation: BoxOrientation) -> Self { Self::with_class(orientation, Rc::new(DefaultContainerClass)) }
    pub fn with_class(orientation: BoxOrientation, class: Rc<dyn ContainerClass>) -> Self {
        let c = Self::with_body_component(WidgetBox::new(orientation, 0), class, ContainerClassMetadata::new(None, None, None));
        let style = c.widget().style_class();
        let a11y = ContainerAccessible::derive_type(&style.accessible_type());
        style.set_accessible_type(&a11y).expect("container accessible");
        let src = c.downgrade();
        c.widget().set_owned_body_capture(move || src.upgrade().map(OwnedWidget::new)).expect("container body");
        c
    }

    pub(crate) fn component_for_body_with_metadata<T: 'static>(
        body: &WidgetBox,
        class: Rc<dyn ContainerClass>,
        owner: Weak<T>,
        metadata: ContainerClassMetadata,
    ) -> Result<Self, ToolkitError> {
        if let Some(c) = body.widget().tagged_container() {
            return if c.class_metadata().identity() == metadata.identity() { Ok(c) } else { Err(inv_prop()) };
        }
        let c = Self::with_body_component(body.clone(), class, metadata);
        *c.inner.concrete_owner_source.borrow_mut() = Some(owner);
        Ok(c)
    }

    fn with_body_component(body: WidgetBox, class: Rc<dyn ContainerClass>, metadata: ContainerClassMetadata) -> Self {
        metadata.0.frozen.set(true);
        let mode = if body.widget().is_toplevel() { ContainerResizeMode::Queue } else { ContainerResizeMode::Parent };
        let c = Self {
            body: body.clone(),
            inner: Rc::new(ContainerInner {
                body, metadata, class,
                concrete_owner_source: RefCell::new(None),
                border_width: Cell::new(0),
                resize_mode: Cell::new(mode),
                resize_queued: Cell::new(false),
                reallocate_redraws: Cell::new(false),
                focus_child: RefCell::new(None),
                focus_chain: RefCell::new(None),
                horizontal: RefCell::new(None),
                vertical: RefCell::new(None),
                changed: Signal::new(),
                child_notify: Signal::new(),
            }),
            _concrete_owner: None,
        };
        c.widget().tag_container(c.downgrade());
        let weak = Rc::downgrade(&c.inner);
        c.widget().connect_retained_changed(move |ch| {
            if let (WidgetChange::Destroyed, Some(inner)) = (ch, weak.upgrade()) {
                inner.changed.disconnect_all();
                inner.child_notify.disconnect_all();
            }
        });
        c
    }

    pub(crate) fn with_concrete_owner<T: 'static>(&self, owner: Rc<T>) -> Self { Self { _concrete_owner: Some(owner), ..self.clone() } }
    pub fn widget(&self) -> WidgetState { self.body.widget() }
    pub fn downgrade(&self) -> WeakContainer { WeakContainer(Rc::downgrade(&self.inner)) }
    pub(crate) fn reallocate_redraws(&self) -> bool { self.inner.reallocate_redraws.get() }
    pub fn class_metadata(&self) -> ContainerClassMetadata { self.inner.metadata.clone() }
    pub fn border_width(&self) -> u16 { self.inner.border_width.get() }
    pub fn resize_mode(&self) -> ContainerResizeMode { self.inner.resize_mode.get() }
    pub fn child_type(&self) -> ContainerChildType { self.inner.class.child_type(self) }
    pub fn focus_child(&self) -> Option<OwnedWidget> { self.inner.focus_child.borrow().clone() }
    pub fn focus_hadjustment(&self) -> Option<Adjustment> { self.inner.horizontal.borrow().clone() }
    pub fn focus_vadjustment(&self) -> Option<Adjustment> { self.inner.vertical.borrow().clone() }
    pub fn set_focus_hadjustment(&self, a: Option<Adjustment>) { drop(self.inner.horizontal.replace(a)); }
    pub fn set_focus_vadjustment(&self, a: Option<Adjustment>) { drop(self.inner.vertical.replace(a)); }
    pub fn set_focus_chain(&self, chain: &[OwnedWidget]) { drop(self.inner.focus_chain.replace(Some(chain.iter().map(OwnedWidget::downgrade).collect()))); }
    pub fn unset_focus_chain(&self) { drop(self.inner.focus_chain.take()); }
    pub fn disconnect_property_changed(&self, h: HandlerId) -> bool { self.widget().disconnect_notify(h) }
    pub(crate) fn automatic_border_width(&self) -> u16 { if self.inner.metadata.0.handle_border_width.get() { self.border_width() } else { 0 } }
    pub(crate) fn retire_focus_adjustments(&self) {
        if self.widget().is_destroyed() { self.inner.horizontal.take(); self.inner.vertical.take(); }
    }

    pub fn focus_chain(&self) -> Option<Vec<OwnedWidget>> {
        self.inner.focus_chain.borrow().as_ref().map(|ch| {
            ch.iter().filter_map(WeakOwnedWidget::upgrade).filter(|c| !c.widget_state().is_destroyed()).collect()
        })
    }

    pub fn get_path_for_child(&self, child: &WidgetState) -> Result<WidgetPath, ToolkitError> {
        self.ensure_widget_child(child)?;
        let path = self.inner.class.get_path_for_child(self, child)?;
        if path.get_object_type() != Some(child.style_path_type()) {
            return Err(werr(ErrorKind::Io, "container: path type mismatch"));
        }
        Ok(path.copy())
    }

    pub(crate) fn get_path_for_child_default(&self, child: &WidgetState) -> Result<WidgetPath, ToolkitError> {
        self.ensure_widget_child(child)?;
        let path = self.widget().get_path()?.copy();
        child.append_style_path_node(&path)?;
        Ok(path)
    }

    fn ensure_widget_child(&self, child: &WidgetState) -> Result<(), ToolkitError> {
        if child.container_parent().is_some_and(|p| p.shares_state_with(&self.widget())) { Ok(()) } else { Err(not_child()) }
    }
    fn ensure_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.ensure_widget_child(&child.widget_state()) }
    fn is_stranger(&self, child: &OwnedWidget) -> bool {
        !self.widget().is_destroyed() && !child.widget_state().is_destroyed() && self.ensure_child(child).is_err()
    }

    fn notify_stranger(&self, child: &OwnedWidget, props: impl IntoIterator<Item = ContainerChildProperty>) -> Result<(), ToolkitError> {
        let mut names: Vec<Rc<str>> = Vec::new();
        for p in props {
            let n: Rc<str> = Rc::from(child_property_name(p));
            if !names.contains(&n) { names.insert(0, n); }
        }
        child.widget_state().dispatch_child_properties_changed(&names)?;
        Err(not_child())
    }

    pub fn add(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if child.widget_state().has_container_parent() { return Err(not_child()); }
        self.change_child(child, true)
    }
    pub(crate) fn add_default(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.body.add(child.clone()).map(|_| ()) }
    pub fn remove(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.ensure_child(child)?; self.change_child(child, false) }
    pub(crate) fn remove_default(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.body.remove(self.child_id(child)?) }

    fn change_child(&self, child: &OwnedWidget, added: bool) -> Result<(), ToolkitError> {
        let res = if added { self.inner.class.add(self, child) } else { self.inner.class.remove(self, child) };
        self.inner.changed.emit(&if added { ContainerEvent::Added(child.clone()) } else { ContainerEvent::Removed(child.clone()) });
        if let Some(a11y) = self.widget().peek_accessible() {
            let _ = if added { a11y.container_child_added(self, child) } else { a11y.container_child_removed(self, child) };
        }
        res
    }

    fn child_id(&self, child: &OwnedWidget) -> Result<WidgetBoxChildId, ToolkitError> {
        self.ensure_child(child)?;
        self.body.snapshot().children.iter().find(|e| e.widget.shares_state_with(&child.widget_state())).map(|e| e.id).ok_or_else(not_child)
    }

    pub fn child_composite_name(&self, child: &WidgetState) -> Result<Option<String>, ToolkitError> {
        self.ensure_widget_child(child)?;
        if !child.composite_child() { return Ok(None); }
        if let Some(name) = child.explicit_composite_name() { return Ok(Some(name.to_string())); }
        let val = self.inner.class.composite_name(self, child)?;
        if val.as_ref().is_some_and(|v| v.contains('\0')) { return Err(inv_prop()); }
        Ok(val)
    }

    pub fn child_default_composite_name(&self, child: &WidgetState) -> Result<Option<String>, ToolkitError> {
        self.ensure_widget_child(child)?;
        let idx = self.capture_children(true)?.iter().position(|e| e.widget_state().shares_state_with(child)).map_or(0, |i| i + 1);
        Ok(Some(format!("{}-{idx}", child.style_class().get_type_name())))
    }

    pub(crate) fn children_default(&self) -> Vec<OwnedWidget> {
        self.body.snapshot().children.into_iter().map(|e| e.object).collect()
    }
    pub fn children(&self) -> Result<Vec<OwnedWidget>, ToolkitError> { self.capture_children(false) }

    fn capture_children(&self, include_internals: bool) -> Result<Vec<OwnedWidget>, ToolkitError> {
        let children = self.inner.class.forall(self, include_internals)?;
        for c in &children { self.ensure_child(c)?; }
        Ok(children)
    }

    pub fn foreach(&self, cb: impl FnMut(&OwnedWidget)) -> Result<usize, ToolkitError> { self.visit(false, cb) }
    pub fn forall(&self, cb: impl FnMut(&OwnedWidget)) -> Result<usize, ToolkitError> { self.visit(true, cb) }
    fn visit(&self, internals: bool, cb: impl FnMut(&OwnedWidget)) -> Result<usize, ToolkitError> {
        let c = self.capture_children(internals)?;
        c.iter().for_each(cb);
        Ok(c.len())
    }

    pub fn child_property(&self, child: &OwnedWidget, p: ContainerChildProperty) -> Result<ContainerChildValue, ToolkitError> {
        if self.is_stranger(child) { return Ok(stranger_child_value(p)); }
        self.ensure_child(child)?;
        self.inner.class.get_child_property(self, child, p)
    }

    pub(crate) fn child_property_default(&self, child: &OwnedWidget, p: ContainerChildProperty) -> Result<ContainerChildValue, ToolkitError> {
        let id = self.child_id(child)?;
        let snap = self.body.snapshot();
        let idx = snap.children.iter().position(|e| e.id == id).ok_or_else(not_child)?;
        let pk = snap.children[idx].packing;
        Ok(match p {
            ContainerChildProperty::Expand => ContainerChildValue::Boolean(pk.expand),
            ContainerChildProperty::Fill => ContainerChildValue::Boolean(pk.fill),
            ContainerChildProperty::Padding => ContainerChildValue::Padding(pk.padding),
            ContainerChildProperty::PackType => ContainerChildValue::PackType(pk.pack),
            ContainerChildProperty::Position => ContainerChildValue::Position(idx as i32),
        })
    }

    pub fn set_child_property(&self, child: &OwnedWidget, p: ContainerChildProperty, v: ContainerChildValue) -> Result<(), ToolkitError> {
        if self.is_stranger(child) { return self.notify_stranger(child, [p]); }
        self.ensure_child(child)?;
        let w = child.widget_state();
        w.freeze_child_notify();
        let res = self.inner.class.set_child_property(self, child, p, v).and_then(|()| {
            self.inner.child_notify.emit(&ContainerChildNotification { child: child.clone(), property: p });
            w.child_notify(child_property_name(p))
        });
        let thawed = w.thaw_child_notify();
        res.and(thawed)
    }

    pub(crate) fn set_child_property_default(&self, child: &OwnedWidget, p: ContainerChildProperty, v: ContainerChildValue) -> Result<(), ToolkitError> {
        use ContainerChildProperty as P;
        use ContainerChildValue as V;
        let id = self.child_id(child)?;
        let mut pk = self.body.query_child_packing(id)?;
        match (p, v) {
            (P::Expand, V::Boolean(v)) => pk.expand = v,
            (P::Fill, V::Boolean(v)) => pk.fill = v,
            (P::Padding, V::Padding(v)) => pk.padding = v,
            (P::PackType, V::PackType(v)) => pk.pack = v,
            (P::Position, V::Position(v)) => return self.body.reorder_child(id, v),
            _ => return Err(inv_prop()),
        }
        self.body.set_child_packing(id, pk)
    }

    pub fn child_set(&self, child: &OwnedWidget, props: impl IntoIterator<Item = (ContainerChildProperty, ContainerChildValue)>) -> Result<(), ToolkitError> {
        if self.is_stranger(child) { return self.notify_stranger(child, props.into_iter().map(|(p, _)| p)); }
        self.ensure_child(child)?;
        let (mut notified, mut fail) = (Vec::new(), Ok(()));
        for (p, v) in props {
            fail = self.ensure_child(child).and_then(|()| self.inner.class.set_child_property(self, child, p, v));
            if fail.is_err() { break; }
            if !notified.contains(&p) { notified.push(p); }
        }
        for p in notified.into_iter().rev() {
            self.inner.child_notify.emit(&ContainerChildNotification { child: child.clone(), property: p });
        }
        fail
    }

    pub fn add_with_properties(&self, child: &OwnedWidget, props: impl IntoIterator<Item = (ContainerChildProperty, ContainerChildValue)>) -> Result<(), ToolkitError> {
        self.add(child)?;
        self.child_set(child, props)
    }

    crate::signal_methods! {
        pub connect connect_event(&ContainerEvent) => [inner.changed];
        pub disconnect disconnect_event => [inner.changed];
        pub connect connect_child_notify(&ContainerChildNotification) => [inner.child_notify];
        pub disconnect disconnect_child_notify => [inner.child_notify];
    }

    pub fn set_border_width(&self, value: u16) -> Result<(), ToolkitError> {
        if self.inner.border_width.replace(value) == value { return Ok(()); }
        self.widget().notify_property("border-width");
        if self.widget().get_realized() { self.widget().queue_resize()?; }
        Ok(())
    }

    pub fn set_resize_mode(&self, value: ContainerResizeMode) -> Result<(), ToolkitError> {
        let v = if self.widget().is_toplevel() && value == ContainerResizeMode::Parent { ContainerResizeMode::Queue } else { value };
        if self.inner.resize_mode.replace(v) == v { return Ok(()); }
        self.widget().queue_resize()?;
        self.widget().notify_property("resize-mode");
        Ok(())
    }

    pub(crate) fn queue_resize_handler(&self, newly_requested: bool) -> Result<ContainerResizeQueue, ToolkitError> {
        let w = self.widget();
        match self.resize_mode() {
            ContainerResizeMode::Parent => Ok(ContainerResizeQueue::Parent),
            _ if !newly_requested || !w.is_visible() || !(w.is_toplevel() || w.get_realized()) => Ok(ContainerResizeQueue::Handled),
            ContainerResizeMode::Immediate => { self.check_resize()?; Ok(ContainerResizeQueue::Handled) }
            ContainerResizeMode::Queue if w.needs_allocate() => { self.inner.resize_queued.set(true); Ok(ContainerResizeQueue::Queued) }
            ContainerResizeMode::Queue => Ok(ContainerResizeQueue::Handled),
        }
    }

    pub(crate) fn resize_frame_pending(&self) -> bool {
        self.inner.resize_queued.get() || (self.resize_mode() == ContainerResizeMode::Queue && self.widget().needs_allocate())
    }
    pub(crate) fn dispatch_resize_frame(&self) -> Result<(), ToolkitError> {
        self.inner.resize_queued.set(false);
        if self.widget().needs_allocate() { self.check_resize()?; }
        Ok(())
    }

    pub fn set_property(&self, property: ContainerProperty, value: ContainerValue) -> Result<(), ToolkitError> {
        let _freeze = self.widget().freeze_property_notify();
        match (property, value) {
            (ContainerProperty::BorderWidth, ContainerValue::BorderWidth(v)) => self.set_border_width(v),
            (ContainerProperty::ResizeMode, ContainerValue::ResizeMode(v)) => self.set_resize_mode(v),
            (ContainerProperty::Child, ContainerValue::Child(c)) => self.add(&c),
            _ => Err(inv_prop()),
        }
    }

    pub fn check_resize(&self) -> Result<(), ToolkitError> {
        self.inner.changed.emit(&ContainerEvent::CheckResize);
        self.inner.class.check_resize(self)
    }

    pub(crate) fn check_resize_default(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        if !w.own_allocation_needed() { return w.ensure_allocate().map_err(class_error); }
        let (min, _) = w.get_preferred_size().map_err(class_error)?;
        let (alloc, mut bl) = w.allocated_size();
        if min.width > alloc.width || min.height > alloc.height {
            if self.resize_mode() == ContainerResizeMode::Parent { w.queue_resize()?; return Ok(()); }
            bl = NO_WIDGET_BASELINE;
        }
        w.size_allocate_with_baseline(alloc, bl).map(drop).map_err(class_error)
    }

    pub fn allocate(&self, reqs: &[WidgetBoxChildRequest], bounds: PixelRect, baseline: Option<i32>) -> Result<WidgetBoxAllocation, ToolkitError> {
        let border = u32::from(self.border_width());
        let pad = border * CONTAINER_BORDER_EDGES;
        if bounds.width() < pad || bounds.height() < pad { return Err(werr(ErrorKind::InvalidArgument, "container: arithmetic")); }
        let children = self.body.snapshot().children;
        let alloc = self.body.capture_layout()?.allocate(reqs, bounds, border, baseline)?;
        for entry in &alloc.children {
            let c = children.iter().find(|c| c.id == entry.id).ok_or_else(|| werr(ErrorKind::InvalidArgument, "container: obsolete"))?;
            let r = GdkRectangle {
                x: i32::try_from(entry.content.x()).map_err(|_| werr(ErrorKind::InvalidArgument, "container: arithmetic"))?,
                y: i32::try_from(entry.content.y()).map_err(|_| werr(ErrorKind::InvalidArgument, "container: arithmetic"))?,
                width: i32::try_from(entry.content.width()).map_err(|_| werr(ErrorKind::InvalidArgument, "container: arithmetic"))?,
                height: i32::try_from(entry.content.height()).map_err(|_| werr(ErrorKind::InvalidArgument, "container: arithmetic"))?,
            };
            c.widget.size_allocate_with_baseline(r, entry.baseline.unwrap_or(NO_WIDGET_BASELINE))?;
        }
        Ok(alloc)
    }

    pub fn set_focus_child(&self, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        let res = self.inner.class.set_focus_child(self, child);
        self.inner.changed.emit(&ContainerEvent::FocusChild(child.cloned()));
        res
    }

    pub(crate) fn set_focus_child_default(&self, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        let same = match (self.focus_child().as_ref(), child) {
            (None, None) => true,
            (Some(a), Some(b)) => a.widget_state().shares_state_with(&b.widget_state()),
            _ => false,
        };
        if !same { drop(self.inner.focus_child.replace(child.cloned())); }
        match child {
            Some(c) => reveal_focus_child(&c.widget_state(), self.focus_hadjustment(), self.focus_vadjustment()),
            None => Ok(()),
        }
    }

    pub fn focus(&self, direction: WidgetFocusDirection) -> Result<bool, ToolkitError> {
        let children = self.capture_children(true)?.iter().map(OwnedWidget::widget_state).collect();
        container_focus(&self.widget(), children, direction)
    }

    pub fn propagate_draw(&self, child: &OwnedWidget, ctx: &WidgetDrawContext, win: Option<&GdkWindow>) -> Result<(), ContainerDrawFailure> {
        self.ensure_child(child).map_err(|e| ContainerDrawFailure::Container(Box::new(e)))?;
        propagate_child_draw(&self.widget(), child, ctx, win)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContainerPropertyFlags {
    pub readable: bool,
    pub writable: bool,
    pub construct: bool,
    pub construct_only: bool,
}

struct ContainerPropertySpecInner {
    name: String,
    value_type: ColumnType,
    #[allow(dead_code)]
    default_value: ColumnValue,
    flags: ContainerPropertyFlags,
    installation: Cell<Option<(OwnerId, u32)>>,
}

#[derive(Clone)]
pub struct ContainerPropertySpec(Rc<ContainerPropertySpecInner>);

impl ContainerPropertySpec {
    pub fn name(&self) -> &str { &self.0.name }
    pub fn value_type(&self) -> &ColumnType { &self.0.value_type }
    pub fn flags(&self) -> ContainerPropertyFlags { self.0.flags }
    pub(crate) fn installation(&self) -> Option<(OwnerId, u32)> { self.0.installation.get() }
}

pub type ContainerNamedChildGetter = Rc<dyn Fn(&Container, &OwnedWidget, u32, &ContainerPropertySpec) -> Result<ColumnValue, ToolkitError>>;
pub type ContainerNamedChildSetter = Rc<dyn Fn(&Container, &OwnedWidget, u32, &ContainerPropertySpec, &ColumnValue) -> Result<(), ToolkitError>>;

struct ContainerClassMetadataInner {
    identity: OwnerId,
    parent: Option<ContainerClassMetadata>,
    #[allow(dead_code)]
    getter: Option<ContainerNamedChildGetter>,
    #[allow(dead_code)]
    setter: Option<ContainerNamedChildSetter>,
    properties: RefCell<BTreeMap<String, ContainerPropertySpec>>,
    frozen: Cell<bool>,
    handle_border_width: Cell<bool>,
}

#[derive(Clone)]
pub struct ContainerClassMetadata(Rc<ContainerClassMetadataInner>);

impl ContainerClassMetadata {
    pub fn new(parent: Option<&Self>, getter: Option<ContainerNamedChildGetter>, setter: Option<ContainerNamedChildSetter>) -> Self {
        if let Some(p) = parent { p.0.frozen.set(true); }
        Self(Rc::new(ContainerClassMetadataInner {
            identity: OwnerId::new(),
            parent: parent.cloned(),
            getter: getter.or_else(|| parent.and_then(|p| p.0.getter.clone())),
            setter: setter.or_else(|| parent.and_then(|p| p.0.setter.clone())),
            properties: RefCell::new(BTreeMap::new()),
            frozen: Cell::new(false),
            handle_border_width: Cell::new(parent.is_some_and(|p| p.0.handle_border_width.get())),
        }))
    }
    pub(crate) fn identity(&self) -> OwnerId { self.0.identity }
    pub fn find_child_property(&self, name: &str) -> Result<Option<ContainerPropertySpec>, ToolkitError> {
        let name = container_property_name(name)?;
        Ok(std::iter::successors(Some(self.clone()), |c| c.0.parent.clone())
            .find_map(|c| c.0.properties.borrow().get(&name).cloned()))
    }
    pub fn handle_border_width(&self) -> Result<(), ToolkitError> {
        if self.0.frozen.get() { return Err(inv_prop()); }
        self.0.handle_border_width.set(true);
        Ok(())
    }
}

pub(crate) fn container_property_name(name: &str) -> Result<String, ToolkitError> {
    let mut b = name.bytes();
    if !b.next().is_some_and(|c| c.is_ascii_alphabetic()) || !b.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) {
        return Err(inv_prop());
    }
    Ok(name.replace('_', "-"))
}

fn layout_add(v: i32, d: i32) -> Result<i32, ToolkitError> {
    v.checked_add(d).ok_or(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "widget layout: arithmetic overflow"))
}
fn axis_margin_sum(w: &WidgetState, axis: WidgetLayoutAxis) -> i32 {
    let m = w.layout_properties().margins();
    match axis { WidgetLayoutAxis::Horizontal => i32::from(m.left) + i32::from(m.right), WidgetLayoutAxis::Vertical => i32::from(m.top) + i32::from(m.bottom) }
}
fn outer_constraint(w: &WidgetState, axis: WidgetLayoutAxis, fs: i32) -> i32 {
    let opp = if axis == WidgetLayoutAxis::Horizontal { WidgetLayoutAxis::Vertical } else { WidgetLayoutAxis::Horizontal };
    if fs < 0 { fs } else { fs.saturating_add(axis_margin_sum(w, opp)).max(0) }
}
fn without_margins(w: &WidgetState, axis: WidgetLayoutAxis, req: WidgetAxisSize) -> WidgetAxisSize {
    let m = axis_margin_sum(w, axis);
    WidgetAxisSize { minimum: req.minimum.saturating_sub(m).max(0), natural: req.natural.saturating_sub(m).max(0) }
}
fn grouped_content(w: &WidgetState, axis: WidgetLayoutAxis, fs: i32) -> Result<Option<WidgetAxisSize>, ToolkitError> {
    Ok(w.grouped_request(axis, outer_constraint(w, axis, fs))?.map(|g| without_margins(w, axis, g)))
}

pub(crate) fn adjust_container_size_request(w: &WidgetState, axis: WidgetLayoutAxis, req: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
    let p = i32::from(w.layout_container_border_width()) * CONTAINER_BORDER_EDGES as i32;
    w.layout_properties().adjust_size_request(axis, WidgetAxisSize { minimum: layout_add(req.minimum, p)?, natural: layout_add(req.natural, p)? })
}

pub(crate) fn adjust_container_size_allocation(w: &WidgetState, axis: WidgetLayoutAxis, a: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> {
    let b = i32::from(w.layout_container_border_width());
    let p = b * CONTAINER_BORDER_EDGES as i32;
    let adj = WidgetAxisAllocation {
        request: WidgetAxisSize { minimum: layout_add(a.request.minimum, -p)?, natural: layout_add(a.request.natural, -p)? },
        position: layout_add(a.position, b)?,
        size: layout_add(a.size, -p)?,
    };
    w.layout_properties().adjust_size_allocation(axis, w.direction(), adj)
}

pub(crate) fn bordered_content_axis(w: &WidgetState, axis: WidgetLayoutAxis, fs: i32) -> Result<WidgetAxisSize, ToolkitError> {
    if let Some(g) = grouped_content(w, axis, fs)? { return Ok(g); }
    Ok(without_margins(w, axis, w.preferred_axis(axis, outer_constraint(w, axis, fs))?))
}

pub(crate) fn bordered_content_height_and_baseline(w: &WidgetState, width: i32) -> Result<(WidgetAxisSize, WidgetBaselines), ToolkitError> {
    if let Some(g) = grouped_content(w, WidgetLayoutAxis::Vertical, width)? {
        return Ok((g, WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE }));
    }
    let (req, bl) = w.preferred_height_and_baseline_for_width(outer_constraint(w, WidgetLayoutAxis::Vertical, width))?;
    let top = i32::from(w.layout_properties().margins().top);
    let shift = |b: i32| if b >= 0 { (b - top).max(0) } else { b };
    Ok((without_margins(w, WidgetLayoutAxis::Vertical, req), WidgetBaselines { minimum: shift(bl.minimum), natural: shift(bl.natural) }))
}

pub(crate) fn adjust_container_baseline_request(w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> {
    let bw = i32::from(w.layout_container_border_width());
    w.layout_properties().adjust_baseline_request(WidgetBaselines { minimum: layout_add(b.minimum, bw)?, natural: layout_add(b.natural, bw)? })
}

pub(crate) fn adjust_container_baseline_allocation(w: &WidgetState, b: i32) -> Result<i32, ToolkitError> {
    let b = if b >= 0 { layout_add(b, -i32::from(w.layout_container_border_width()))? } else { b };
    w.layout_properties().adjust_baseline_allocation(b)
}

pub(crate) fn propagate_bin_draw(parent: &WidgetState, child: &OwnedWidget, ctx: &WidgetDrawContext) -> Result<(), ContainerDrawFailure> {
    propagate_child_draw(parent, child, ctx, None)
}
fn native_failure(e: ToolkitError) -> ContainerDrawFailure { ContainerDrawFailure::Native(Box::new(e)) }
fn worker_failure(e: X11WorkerError) -> ContainerDrawFailure {
    native_failure(ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")))
}

fn propagate_child_draw(parent: &WidgetState, child: &OwnedWidget, ctx: &WidgetDrawContext, win: Option<&GdkWindow>) -> Result<(), ContainerDrawFailure> {
    let frame_win = ctx.target_window().map_err(ContainerDrawFailure::Widget)?;
    if let (Some(f), Some(s)) = (&frame_win, win) && !same_draw_window(f, s) { return Err(ContainerDrawFailure::Stale); }
    let draw_win = frame_win.as_ref().or(win);
    let w = child.widget_state();
    if !w.is_drawable() { return Ok(()); }
    if !w.container_parent().is_some_and(|p| p.shares_state_with(parent)) {
        return Err(ContainerDrawFailure::Widget(werr(ErrorKind::InvalidArgument, "widget: parent mismatch")));
    }
    if draw_win.is_none() && parent.get_window().is_none() {
        let child_ctx = if parent.get_has_window() {
            let pa = parent.allocation();
            if pa.x != 0 || pa.y != 0 {
                ctx.translated(i64::from(pa.x), i64::from(pa.y)).map_err(ContainerDrawFailure::Geometry)?
            } else {
                ctx.clone()
            }
        } else {
            ctx.clone()
        };
        return draw_raster_child(&w, &child_ctx);
    }
    let (pwin, cwin) = (parent.get_window().ok_or(ContainerDrawFailure::MissingWindow)?, w.get_window().ok_or(ContainerDrawFailure::MissingWindow)?);
    let scale = pwin.get_scale_factor();
    if cwin.get_scale_factor() != scale { return Err(ContainerDrawFailure::ScaleMismatch); }
    let has_win = w.get_has_window();
    if !has_win && draw_win.is_some_and(|t| !same_draw_window(t, &cwin)) { return Ok(()); }
    let obs = if !has_win && pwin.shares_object_with(&cwin) {
        Some(([0, 0], true))
    } else {
        pwin.native_display().worker().wait_native(native_draw_offset(&pwin, &cwin, has_win, draw_win)).map_err(worker_failure)??
    };
    let Some((off, common)) = obs else { return Ok(()) };
    let (pa, ca) = (parent.allocation(), w.allocation());
    let mut canvas = if common && !parent.get_has_window() { (0, 0) } else { (i64::from(pa.x), i64::from(pa.y)) };
    if has_win { canvas.0 -= i64::from(ca.x); canvas.1 -= i64::from(ca.y); }
    let translated = ctx.translated_native(off[0], off[1], scale)
        .and_then(|c| c.translated(canvas.0, canvas.1))
        .map_err(ContainerDrawFailure::Geometry)?;
    draw_raster_child(&w, &translated)
}

pub(crate) fn draw_raster_child(w: &WidgetState, ctx: &WidgetDrawContext) -> Result<(), ContainerDrawFailure> {
    let cl = w.clip();
    let ext = |v: i32| u32::try_from(v).map_err(|_| ContainerDrawFailure::CoordinateRange);
    let rect = PixelRect::new(i64::from(cl.x), i64::from(cl.y), ext(cl.width)?, ext(cl.height)?).map_err(ContainerDrawFailure::Geometry)?;
    let Some(clip) = ctx.clip.intersection(rect) else { return Ok(()) };
    let mut clipped = ctx.clone();
    clipped.clip = clip;
    w.draw_checked(&clipped).map_err(|e| ContainerDrawFailure::Source(Box::new(e)))?;
    Ok(())
}

pub(crate) fn draw_container_children(draw: &WidgetDraw) -> Result<bool, ToolkitError> {
    let res = (|| -> Result<(), ContainerDrawFailure> {
        let children = draw.widget.capture_owning_body().map_err(ContainerDrawFailure::Widget)?.all_children().map_err(ContainerDrawFailure::Widget)?;
        if !children.iter().any(|c| c.widget_state().is_drawable()) { return Ok(()); }
        let draw_win = draw.context.target_window().map_err(ContainerDrawFailure::Widget)?;
        let Some(win) = draw.widget.get_window() else {
            if draw_win.is_some() { return Err(ContainerDrawFailure::MissingWindow); }
            let child_ctx = if draw.widget.get_has_window() {
                let pa = draw.widget.allocation();
                if pa.x != 0 || pa.y != 0 {
                    draw.context.translated(i64::from(pa.x), i64::from(pa.y)).map_err(ContainerDrawFailure::Geometry)?
                } else {
                    draw.context.clone()
                }
            } else {
                draw.context.clone()
            };
            for c in &children { let w = c.widget_state(); if w.is_drawable() { draw_raster_child(&w, &child_ctx)?; } }
            return Ok(());
        };
        let (mut order, mut stacked) = (Vec::with_capacity(children.len()), false);
        for c in children {
            let w = c.widget_state();
            if !w.is_drawable() { continue; }
            let native = w.get_window().ok_or(ContainerDrawFailure::MissingWindow)?;
            let depth = if same_draw_window(&native, &win) {
                i32::MAX
            } else {
                stacked = true;
                let sibs = win.native_display().worker().wait_native(async {
                    match native.get_parent().await?.and_then(|p| p.as_window()) {
                        Some(p) => p.get_children().await,
                        None => Ok(Vec::new()),
                    }
                }).map_err(worker_failure)?.map_err(native_failure)?;
                sibs.iter().position(|o| same_draw_window(o, &native)).map_or(-1, |i| i as i32)
            };
            order.push((c, depth));
        }
        if stacked { order.sort_by(|a, b| b.1.cmp(&a.1)); }
        for (c, _) in order { propagate_child_draw(&draw.widget, &c, &draw.context, draw_win.as_ref())?; }
        Ok(())
    })();
    res.map(|()| false).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: container draw: {:?}", Box::new(e))))
}

fn same_draw_window(a: &GdkWindow, b: &GdkWindow) -> bool {
    a.native_window() == b.native_window() && a.get_display() == b.get_display()
        && a.native_display().worker().shares_connection_with(&b.native_display().worker())
}

async fn native_draw_offset(parent: &GdkWindow, child: &GdkWindow, has_win: bool, draw_win: Option<&GdkWindow>) -> Result<Option<([i64; 2], bool)>, ContainerDrawFailure> {
    let in_win = if has_win { child.get_parent().await.map_err(native_failure)? } else { Some(GdkWindowParent::Window(child.clone())) }
        .ok_or(ContainerDrawFailure::MissingWindow)?;
    if draw_win.is_some_and(|w| in_win.native_id() != w.native_window().id() || in_win.get_display() != w.get_display()) {
        return Ok(None);
    }
    let off = child.drawing_offset_to(parent).await.map_err(native_failure)?;
    Ok(Some((off.unwrap_or([0, 0]), off.is_some())))
}

fn widget_css_style(w: &WidgetState) -> Result<CssComputedStyle, ToolkitError> {
    Ok(w.get_style_context()?.capture()?.computed())
}
fn css_length(v: f64) -> Result<i32, ToolkitError> {
    if !v.is_finite() || v < 0.0 || v > f64::from(i32::MAX) { return Err(inv_req()); }
    Ok(if v < 1.0 { v.ceil() } else { v.floor() } as i32)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CssBoxExtents {
    pub(crate) left: i32,
    pub(crate) right: i32,
    pub(crate) top: i32,
    pub(crate) bottom: i32,
    pub(crate) min_width: i32,
    pub(crate) min_height: i32,
}

impl CssBoxExtents {
    pub(crate) fn of(w: &WidgetState) -> Result<Self, ToolkitError> { Self::of_style(&widget_css_style(w)?) }
    pub(crate) fn of_style(s: &CssComputedStyle) -> Result<Self, ToolkitError> {
        let len = |v: u32| i32::try_from(v).map_err(|_| inv_req());
        let edge = |m: i32, b: f64, p: u32| m.checked_add(css_length(b)?).and_then(|s| s.checked_add(len(p).ok()?)).ok_or_else(inv_req);
        let (m, p, b) = (s.margin, s.padding, s.border_widths);
        Ok(Self {
            left: edge(m.left, b.left, p.left)?, right: edge(m.right, b.right, p.right)?,
            top: edge(m.top, b.top, p.top)?, bottom: edge(m.bottom, b.bottom, p.bottom)?,
            min_width: len(s.minimum_width)?, min_height: len(s.minimum_height)?,
        })
    }
    fn extra(&self, axis: WidgetLayoutAxis) -> i32 {
        match axis { WidgetLayoutAxis::Horizontal => self.left.saturating_add(self.right), WidgetLayoutAxis::Vertical => self.top.saturating_add(self.bottom) }
    }
    pub(crate) fn content_constraint(&self, axis: WidgetLayoutAxis, fs: i32) -> i32 { if fs < 0 { fs } else { (fs - self.extra(axis)).max(0) } }
    pub(crate) fn request(&self, axis: WidgetLayoutAxis, content: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        let min = if axis == WidgetLayoutAxis::Horizontal { self.min_width } else { self.min_height };
        let out = |v: i32| v.max(min).checked_add(self.extra(axis)).ok_or_else(inv_req);
        Ok(WidgetAxisSize { minimum: out(content.minimum)?, natural: out(content.natural)? })
    }
    pub(crate) fn measure_around(w: &WidgetState, axis: WidgetLayoutAxis, fs: i32, content: impl FnOnce(i32) -> WidgetAxisSize) -> WidgetAxisSize {
        let opp = if axis == WidgetLayoutAxis::Horizontal { WidgetLayoutAxis::Vertical } else { WidgetLayoutAxis::Horizontal };
        Self::of(w).and_then(|e| {
            let sz = content(e.content_constraint(opp, fs));
            if sz.minimum < 0 { Ok(sz) } else { e.request(axis, sz) }
        }).unwrap_or(WidgetAxisSize { minimum: -1, natural: -1 })
    }
    pub(crate) fn outer_baseline(&self, b: i32) -> i32 { if b < 0 { b } else { b.saturating_add(self.top) } }
    pub(crate) fn content_baseline(&self, b: i32) -> i32 { if b < 0 { b } else { (b - self.top).max(0) } }
    pub(crate) fn content_box(&self, a: GdkRectangle) -> GdkRectangle {
        GdkRectangle {
            x: a.x.saturating_add(self.left), y: a.y.saturating_add(self.top),
            width: (a.width - self.extra(WidgetLayoutAxis::Horizontal)).max(0),
            height: (a.height - self.extra(WidgetLayoutAxis::Vertical)).max(0),
        }
    }
}

pub(crate) fn draw_css_box(w: &WidgetState, ctx: &WidgetDrawContext, alloc: GdkRectangle) -> Result<(), ToolkitError> {
    draw_css_style_box(widget_css_style(w)?, ctx, alloc)
}
pub(crate) fn draw_css_style_box(style: CssComputedStyle, ctx: &WidgetDrawContext, alloc: GdkRectangle) -> Result<(), ToolkitError> {
    paint_css_box_in_allocation(&style, ctx, alloc).map_err(class_drawing)
}
pub(crate) fn draw_css_outline(style: &CssComputedStyle, ctx: &WidgetDrawContext, a: GdkRectangle) -> Result<(), ToolkitError> {
    if a.width <= 0 || a.height <= 0 { return Ok(()); }
    let bounds = PixelRect::new(a.x.into(), a.y.into(), a.width as u32, a.height as u32).map_err(class_drawing)?;
    let mut painter = CssBoxPainter::new(ctx.clip, Default::default()).map_err(class_drawing)?;
    painter.paint_outline(style, bounds).map_err(class_drawing)?;
    ctx.paint_vector_paints(&painter.into_fills()).map_err(class_drawing)
}

pub(crate) fn create_widget_child_window(w: &WidgetState, parent: &GdkWindow, geom: GdkRectangle, extra: GdkEventMask, input_only: bool) -> Result<GdkWindow, ToolkitError> {
    let backend = parent.native_display();
    let created = wait_window(parent, async { backend.create_child_logical(parent, geom, w.get_events().union(extra), input_only).await.map_err(ToolkitError::from) })?;
    w.register_window(created.window.clone())?;
    Ok(created.window)
}

pub(crate) fn realize_own_window(w: &WidgetState, extra: GdkEventMask) -> Result<GdkWindow, ToolkitError> {
    w.ensure_live()?;
    if w.get_realized() { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already realized")); }
    if !w.get_has_window() { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window")); }
    let parent = w.get_parent_window()?.ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
    let win = create_widget_child_window(w, &parent, w.allocation(), extra, false)?;
    if let Err(e) = w.set_realized(true).and_then(|()| w.set_window(Some(win.clone()))) {
        let _ = w.unregister_window(&win);
        let _ = w.set_window(None);
        let _ = w.set_realized(false);
        return Err(e);
    }
    Ok(win)
}

pub(crate) async fn destroy_widget_child_window(w: &WidgetState, win: &GdkWindow) -> Result<Option<X11Request>, ToolkitError> {
    if w.owns_registered_window(win) { w.unregister_window(win)?; }
    Ok(win.destroy().await?)
}

pub(crate) fn wait_window<T>(win: &GdkWindow, op: impl std::future::Future<Output = Result<T, ToolkitError>>) -> Result<T, ToolkitError> {
    win.native_display().worker().wait_native(op)
        .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")))?
}

pub(crate) fn send_configure(w: &WidgetState, win: &GdkWindow) -> Result<bool, ToolkitError> {
    Ok(w.emit_event(&GdkEvent::native_configure(win, w.allocation())?, true))
}
