//! GTK3-style tabbed Notebook widget: page/tab ownership, CSS gadget layout, input, and painting.

use crate::context::{RuntimeTimer, WeakRuntimeTimingService};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventType};
use crate::gdk_window::{GdkWindow, GdkWindowError};
use crate::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use crate::identity::OwnerId;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::signal::{HandlerId, Signal};
use crate::style_context::StyleContext;
use crate::widget::{Label, PropertyChange, WidgetChange, WidgetClass, WidgetError, WidgetFocusDirection, WidgetState};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WeakOwnedWidget, WidgetObject};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

const NOTEBOOK_ARROW_COUNT: usize = 4;
pub const NOTEBOOK_STEPPER_PROPERTIES: [(&str, bool); NOTEBOOK_ARROW_COUNT] = [
    ("has-backward-stepper", true), ("has-secondary-forward-stepper", false),
    ("has-secondary-backward-stepper", false), ("has-forward-stepper", true),
];
pub const NOTEBOOK_SCROLL_ARROW_HLENGTH_PROPERTY: &str = "scroll-arrow-hlength";
pub const NOTEBOOK_SCROLL_ARROW_VLENGTH_PROPERTY: &str = "scroll-arrow-vlength";
pub const DEFAULT_NOTEBOOK_SCROLL_ARROW_LENGTH: u32 = 16;
const NOTEBOOK_TIMEOUT_INITIAL_MS: u64 = 500;
const NOTEBOOK_TIMEOUT_REPEAT_MS: u64 = 250;
const NOTEBOOK_SCROLL_THRESHOLD: u32 = 12;
const NOTEBOOK_INACTIVE_TAB_RECESS_PX: u32 = 3;
const NOTEBOOK_TAB_RADIUS_PX: f64 = 3.0;
const NOTEBOOK_PAGE_RADIUS_PX: f64 = 8.0;
const NOTEBOOK_ACCENT_RIM_PX: f64 = 2.0;
const NOTEBOOK_MIN_TAB_LABEL_PX: u32 = 48;
const NOTEBOOK_HEADER_EVENTS: GdkEventMask = GdkEventMask::BUTTON_PRESS
    .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::POINTER_MOTION)
    .union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY).union(GdkEventMask::SCROLL);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct NotebookPageId { owner: OwnerId, sequence: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotebookTabPosition { Top, Bottom, Left, Right }

impl NotebookTabPosition {
    fn effective(self, dir: WidgetLayoutDirection) -> Self {
        match (self, dir) {
            (Self::Left, WidgetLayoutDirection::RightToLeft) => Self::Right,
            (Self::Right, WidgetLayoutDirection::RightToLeft) => Self::Left,
            _ => self,
        }
    }
    fn horizontal(self) -> bool { matches!(self, Self::Top | Self::Bottom) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotebookSlot { Content, Tab }

#[derive(Clone)]
pub struct NotebookBodySnapshot {
    pub object: OwnedWidget,
    pub widget: WidgetState,
    pub visible: bool,
    pub child_visible: bool,
    handler: HandlerId,
}

impl NotebookBodySnapshot {
    fn refresh(&mut self) {
        self.visible = self.widget.is_visible() && !self.widget.is_destroyed();
        self.child_visible = self.widget.is_child_visible();
    }
    fn release(&self, owner: OwnerId) {
        self.widget.disconnect_changed(self.handler);
        self.widget.release_container_parent(owner);
    }
}

#[derive(Clone)]
pub struct NotebookPageSnapshot {
    pub id: NotebookPageId,
    pub content: NotebookBodySnapshot,
    pub tab: NotebookBodySnapshot,
    pub tab_expand: bool,
    pub tab_fill: bool,
}

impl NotebookPageSnapshot {
    fn body(&self, slot: NotebookSlot) -> &NotebookBodySnapshot {
        match slot { NotebookSlot::Content => &self.content, NotebookSlot::Tab => &self.tab }
    }
}

#[derive(Clone)]
pub struct NotebookSnapshot {
    pub pages: Vec<NotebookPageSnapshot>,
    pub current: Option<NotebookPageId>,
    pub show_tabs: bool,
    pub show_border: bool,
    pub scrollable: bool,
    pub tab_position: NotebookTabPosition,
    pub direction: WidgetLayoutDirection,
    pub border_width: u16,
    pub destroyed: bool,
}

impl NotebookSnapshot {
    pub fn selected(&self) -> Option<&NotebookPageSnapshot> { self.pages.iter().find(|p| Some(p.id) == self.current) }
    pub fn current_page(&self) -> Option<usize> { self.pages.iter().position(|p| Some(p.id) == self.current) }
    fn body(&self, (id, slot): (NotebookPageId, NotebookSlot)) -> Option<&NotebookBodySnapshot> {
        self.pages.iter().find(|p| p.id == id).map(|p| p.body(slot))
    }
    fn bodies(&self) -> impl Iterator<Item = &NotebookBodySnapshot> { self.pages.iter().flat_map(|p| [&p.content, &p.tab]) }
    fn refresh(&mut self) { for p in &mut self.pages { p.content.refresh(); p.tab.refresh(); } }
    fn step_exists(&self, forward: bool) -> bool {
        let Some(i) = self.current_page() else { return true; };
        if forward { self.pages[i + 1..].iter().any(|p| p.content.visible) }
        else { self.pages[..i].iter().any(|p| p.content.visible) }
    }
    fn adjacent_visible(&self, i: usize) -> Option<NotebookPageId> {
        self.pages[i + 1..].iter().chain(self.pages[..i].iter().rev()).find(|p| p.content.visible).map(|p| p.id)
    }
}

crate::define_property_enum! {
    pub enum NotebookProperty {
        Page => "page", ShowTabs => "show-tabs", ShowBorder => "show-border",
        Scrollable => "scrollable", TabPosition => "tab-pos", GroupName => "group-name", EnablePopup => "enable-popup",
    }
}

#[derive(Clone)]
pub struct NotebookSwitchRequest { pub page: OwnedWidget, pub id: NotebookPageId, pub index: usize }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotebookPageEventKind { Added, Removed, Reordered }

#[derive(Clone)]
pub struct NotebookPageEvent { pub kind: NotebookPageEventKind, pub id: NotebookPageId, pub page: OwnedWidget, pub index: usize }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotebookAction {
    ChangeCurrentPage(i32), FocusTab { last: bool }, SelectPage { move_focus: bool },
    ReorderTab { forward: bool, to_end: bool }, MoveFocusOut(WidgetFocusDirection),
}

#[derive(Clone)]
pub enum NotebookTabLabel { Automatic, Widget(OwnedWidget) }
impl From<&OwnedWidget> for NotebookTabLabel { fn from(o: &OwnedWidget) -> Self { Self::Widget(o.clone()) } }
impl From<Option<&OwnedWidget>> for NotebookTabLabel { fn from(o: Option<&OwnedWidget>) -> Self { o.map_or(Self::Automatic, |o| Self::Widget(o.clone())) } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotebookArrow { LeftBefore, RightBefore, LeftAfter, RightAfter }

impl NotebookArrow {
    pub const ALL: [Self; NOTEBOOK_ARROW_COUNT] = [Self::LeftBefore, Self::RightBefore, Self::LeftAfter, Self::RightAfter];
    fn index(self) -> usize { match self { Self::LeftBefore => 0, Self::RightBefore => 1, Self::LeftAfter => 2, Self::RightAfter => 3 } }
    fn points_left(self) -> bool { matches!(self, Self::LeftBefore | Self::LeftAfter) }
    pub fn before(self) -> bool { matches!(self, Self::LeftBefore | Self::RightBefore) }
    pub fn forward(self, rtl: bool) -> bool { self.points_left() == rtl }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NotebookGadgetBox {
    pub margin: crate::css::CssInsets,
    pub inner: crate::widget_paint::WidgetPaintPadding,
    pub min_width: u32,
    pub min_height: u32,
}

impl NotebookGadgetBox {
    fn from_style(style: &crate::css::CssComputedStyle) -> Self {
        let b = |w: f64| if w.is_finite() && w > 0.0 { (w.round() as u32).min(MAX_PIXEL_COUNT) } else { 0 };
        let (bw, p) = (style.border_widths, style.padding);
        Self {
            margin: style.margin,
            inner: crate::widget_paint::WidgetPaintPadding {
                left: p.left.saturating_add(b(bw.left)), top: p.top.saturating_add(b(bw.top)),
                right: p.right.saturating_add(b(bw.right)), bottom: p.bottom.saturating_add(b(bw.bottom)),
            },
            min_width: style.minimum_width, min_height: style.minimum_height,
        }
    }
    fn extra(&self, h: bool) -> u32 {
        let total = if h { self.margin.horizontal() + i64::from(self.inner.left) + i64::from(self.inner.right) }
        else { self.margin.vertical() + i64::from(self.inner.top) + i64::from(self.inner.bottom) };
        u32::try_from(total.max(0)).unwrap_or(u32::MAX)
    }
    fn wrap(&self, h: bool, content: u32) -> Result<u32, ToolkitError> {
        add_extent(content.max(if h { self.min_width } else { self.min_height }), self.extra(h))
    }
    fn wrap_size(&self, (w, h): (u32, u32)) -> Result<(u32, u32), ToolkitError> { Ok((self.wrap(true, w)?, self.wrap(false, h)?)) }
    fn shrink(rect: PixelRect, s: crate::widget_paint::WidgetPaintPadding) -> Result<PixelRect, ToolkitError> {
        Ok(PixelRect::new(
            add_coord(rect.x(), s.left.min(rect.width()))?, add_coord(rect.y(), s.top.min(rect.height()))?,
            rect.width().saturating_sub(s.left.saturating_add(s.right)),
            rect.height().saturating_sub(s.top.saturating_add(s.bottom)),
        )?)
    }
    pub fn border_box(&self, rect: PixelRect) -> Result<PixelRect, ToolkitError> { Ok(self.margin.inner_box(rect)?) }
    pub fn content_box(&self, rect: PixelRect) -> Result<PixelRect, ToolkitError> { Self::shrink(self.margin.inner_box(rect)?, self.inner) }
}

#[derive(Clone, Debug, Default)]
pub struct NotebookGadgetBoxes {
    pub notebook: NotebookGadgetBox,
    pub header: NotebookGadgetBox,
    pub tabs: NotebookGadgetBox,
    pub stack: NotebookGadgetBox,
    pub tab: BTreeMap<NotebookPageId, NotebookGadgetBox>,
    pub arrow_boxes: [NotebookGadgetBox; NOTEBOOK_ARROW_COUNT],
    pub arrows: [Option<(u32, u32)>; NOTEBOOK_ARROW_COUNT],
}

impl NotebookGadgetBoxes {
    fn tab_box(&self, id: NotebookPageId) -> NotebookGadgetBox { self.tab.get(&id).copied().unwrap_or_default() }
}

#[derive(Clone, Copy, Debug)]
struct TabAlloc { id: NotebookPageId, slot: PixelRect, label: PixelRect, selected: bool }

#[derive(Clone, Copy, Debug)]
struct ArrowAlloc { arrow: NotebookArrow, bounds: PixelRect }

#[derive(Clone, Debug)]
struct NotebookGeometry {
    bounds: PixelRect, header: Option<PixelRect>, stack: PixelRect,
    pages: Vec<(NotebookPageId, PixelRect)>, tabs: Vec<TabAlloc>, scroll_arrows: Vec<ArrowAlloc>, boxes: NotebookGadgetBoxes,
}

impl NotebookGeometry {
    fn tab_at(&self, x: i64, y: i64) -> Option<NotebookPageId> { self.tabs.iter().find(|t| contains(t.slot, x, y)).map(|t| t.id) }
    fn arrow_at(&self, x: i64, y: i64) -> Option<NotebookArrow> { self.scroll_arrows.iter().find(|a| contains(a.bounds, x, y)).map(|a| a.arrow) }
}

#[derive(Clone, Default)]
struct PagePolicy { reorderable: bool, automatic_tab: bool, last_focus: Option<WeakOwnedWidget> }

#[derive(Clone, Copy, Default)]
struct NotebookPointer {
    in_arrow: Option<NotebookArrow>, click_arrow: Option<NotebookArrow>, button: Option<u32>,
    prelight: Option<NotebookPageId>, press: Option<TabPress>,
}

#[derive(Clone, Copy)]
struct TabPress { id: NotebookPageId, index: usize, start: (i64, i64), offset: i64, position: i64, dragging: bool }

struct NotebookNodes {
    owner: WidgetState, header: StyleContext, tabs: StyleContext, stack: StyleContext,
    arrows: [StyleContext; NOTEBOOK_ARROW_COUNT], pages: RefCell<BTreeMap<NotebookPageId, StyleContext>>,
}

impl NotebookNodes {
    fn new(widget: &WidgetState) -> Result<Self, ToolkitError> {
        let root = widget.get_style_context().map_err(rejected)?;
        let owner = WidgetState::new();
        let header = gadget_node(&owner, "header", &root)?;
        let tabs = gadget_node(&owner, "tabs", &header)?;
        let stack = gadget_node(&owner, "stack", &root)?;
        let arrows = [gadget_node(&owner, "arrow", &tabs)?, gadget_node(&owner, "arrow", &tabs)?, gadget_node(&owner, "arrow", &tabs)?, gadget_node(&owner, "arrow", &tabs)?];
        Ok(Self { owner, header, tabs, stack, arrows, pages: RefCell::new(BTreeMap::new()) })
    }
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId, widget: WidgetState, snapshot: RefCell<Arc<NotebookSnapshot>>, next_page: Cell<u64>,
    error: RefCell<Option<ToolkitError>>, base_handler: Cell<Option<HandlerId>>,
    page_policy: RefCell<BTreeMap<NotebookPageId, PagePolicy>>, renumbering: Cell<bool>, renumber_again: Cell<bool>,
    moving_focus_out: Cell<bool>, nodes: NotebookNodes, pointer: Cell<NotebookPointer>,
    timer: RefCell<Option<RuntimeTimer>>, drag_timer: RefCell<Option<RuntimeTimer>>, drag_scrolled: Cell<bool>,
    event_window: RefCell<Option<GdkWindow>>, event_window_state: Cell<Option<(Option<GdkRectangle>, bool)>>,
    geometry: RefCell<Option<Arc<NotebookGeometry>>>,
    defer_reorder_event: Cell<bool>, scroll_origin: Cell<Option<NotebookPageId>>,
    scroll_window: RefCell<Option<Vec<NotebookPageId>>>, applying_scroll_visibility: Cell<bool>,
    page_events: Signal<NotebookPageEvent>, switch_requested: Signal<NotebookSwitchRequest>,
    action_requested: Signal<NotebookAction, bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
        for b in self.snapshot.get_mut().bodies() { b.release(self.owner); }
    }
}

#[derive(Clone)]
pub struct Notebook { inner: Rc<Inner> }
crate::impl_rc_handle!(Notebook => Inner, inner);
pub type WeakNotebook = crate::handle::WeakHandle<Notebook>;
impl Default for Notebook { fn default() -> Self { Self::new() } }

impl WidgetObject for Notebook {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        self.insert_page(child, NotebookTabLabel::Automatic, -1).map(drop).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let target = child.widget_state();
        let id = self.inner.snapshot.borrow().pages.iter().find(|p| p.content.widget.shares_state_with(&target)).map(|p| p.id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove_page(id).map(drop).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        crate::widget_object::collect_show_all_children(self.inner.snapshot.borrow().pages.iter().map(|p| &p.content.object))
    }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        crate::widget_object::collect_show_all_children(self.inner.snapshot.borrow().bodies().map(|b| &b.object))
    }
}

enum CommitKind { Added(NotebookPageId), Removed(NotebookPageId), Reordered(NotebookPageId), Current, ChildState(NotebookSlot), Other }

impl Notebook {
    pub fn new() -> Self {
        let nb = Self {
            inner: Rc::new_cyclic(|weak| {
                let widget = WidgetState::with_builtin_class(Rc::new(NotebookWidgetClass(weak.clone())), "GtkNotebook", "notebook");
                let nodes = NotebookNodes::new(&widget).expect("fresh Notebook CSS nodes");
                Inner {
                    owner: OwnerId::new(),
                    snapshot: RefCell::new(Arc::new(NotebookSnapshot {
                        pages: Vec::new(), current: None, show_tabs: true, show_border: true, scrollable: false,
                        tab_position: NotebookTabPosition::Top, direction: widget.direction(), border_width: 0, destroyed: false,
                    })),
                    widget, next_page: Cell::new(0), error: RefCell::new(None), base_handler: Cell::new(None),
                    page_policy: RefCell::new(BTreeMap::new()), renumbering: Cell::new(false), renumber_again: Cell::new(false),
                    moving_focus_out: Cell::new(false), nodes, pointer: Cell::new(NotebookPointer::default()),
                    timer: RefCell::new(None), drag_timer: RefCell::new(None), drag_scrolled: Cell::new(false),
                    event_window: RefCell::new(None), event_window_state: Cell::new(None), geometry: RefCell::new(None), defer_reorder_event: Cell::new(false),
                    scroll_origin: Cell::new(None), scroll_window: RefCell::new(None), applying_scroll_visibility: Cell::new(false),
                    page_events: Signal::new(), switch_requested: Signal::new(), action_requested: Signal::new(),
                }
            }),
        };
        let w = nb.widget();
        w.set_has_window(false).expect("fresh windowless Notebook");
        w.get_style_context().expect("fresh Notebook style").add_class("frame").expect("fixed Notebook frame class");
        let weak = nb.downgrade();
        w.set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new)).expect("fresh Notebook body");
        let weak = nb.downgrade();
        let h = w.connect_changed(move |c| if let Some(n) = weak.upgrade() {
            if matches!(c, WidgetChange::Destroyed) { n.destroy_pages(); } else { n.observe(None); }
        }).expect("new Notebook base is live");
        nb.inner.base_handler.set(Some(h));
        w.set_can_focus(true).expect("fresh Notebook is live");
        nb.sync_nodes();
        nb
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakNotebook { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> Arc<NotebookSnapshot> { self.inner.snapshot.borrow().clone() }
    pub fn n_pages(&self) -> usize { self.snapshot().pages.len() }
    pub fn current_page(&self) -> i32 { self.snapshot().current_page().map_or(-1, |i| i as i32) }
    pub fn nth_page(&self, index: i32) -> Option<NotebookPageSnapshot> {
        let snap = self.snapshot();
        let i = usize::try_from(index).unwrap_or_else(|_| snap.pages.len().wrapping_sub(1));
        snap.pages.get(i).cloned()
    }
    pub fn page_num(&self, id: NotebookPageId) -> Result<usize, ToolkitError> { self.index(&self.snapshot(), id) }
    pub fn show_tabs(&self) -> bool { self.snapshot().show_tabs }
    pub fn direction(&self) -> WidgetLayoutDirection { self.snapshot().direction }
    pub fn border_width(&self) -> u16 { self.snapshot().border_width }
    pub fn take_error(&self) -> Option<ToolkitError> { self.inner.error.borrow_mut().take() }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.take_error() }

    crate::signal_methods! {
        pub connect connect_page_event(&NotebookPageEvent) => [inner.page_events];
        pub disconnect disconnect_page_event => [inner.page_events];
        pub connect connect_switch_page(&NotebookSwitchRequest) => [inner.switch_requested];
        pub disconnect disconnect_switch_page => [inner.switch_requested];
        pub connect_ret connect_action(&NotebookAction, bool) => [inner.action_requested];
        pub disconnect disconnect_action => [inner.action_requested];
    }

    fn retain<E: Into<ToolkitError>>(&self, result: Result<(), E>) {
        if let Err(e) = result { self.inner.error.replace(Some(e.into())); }
    }
    fn live(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }
    fn index(&self, snap: &NotebookSnapshot, id: NotebookPageId) -> Result<usize, ToolkitError> {
        if id.owner != self.inner.owner { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::ForeignChild, "notebook: foreign page")); }
        snap.pages.iter().position(|p| p.id == id).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "notebook: missing page"))
    }

    fn adopt(&self, object: &OwnedWidget, key: (NotebookPageId, NotebookSlot)) -> Result<NotebookBodySnapshot, ToolkitError> {
        let widget = object.widget_state();
        widget.claim_container_parent(self.inner.owner, &self.widget())?;
        let (weak, src) = (self.downgrade(), widget.downgrade());
        let handler = match widget.connect_changed(move |c| {
            if let (Some(nb), Some(s)) = (weak.upgrade(), src.upgrade()) { nb.body_changed(key, &s, c); }
        }) {
            Ok(h) => h,
            Err(e) => { widget.release_container_parent(self.inner.owner); return Err(e.into()); }
        };
        let mut body = NotebookBodySnapshot { object: object.clone(), visible: false, child_visible: false, widget, handler };
        body.refresh();
        Ok(body)
    }

    fn body_changed(&self, key: (NotebookPageId, NotebookSlot), source: &WidgetState, change: &WidgetChange) {
        let snap = self.snapshot();
        let Some(b) = snap.body(key).filter(|b| b.widget.shares_state_with(source)) else { return; };
        if matches!(change, WidgetChange::ChildVisible(_)) && b.child_visible == source.is_child_visible() { return; }
        let res = if matches!(change, WidgetChange::Destroyed) { self.remove_page(key.0).map(drop) } else { self.observe(Some(key)); Ok(()) };
        self.retain(res);
    }

    fn gate(&self, widget: &WidgetState, visible: bool, events: &mut Vec<(WidgetState, PropertyChange<bool>)>) {
        if let Ok(Some(c)) = widget.commit_child_visible_for_parent(self.inner.owner, visible) { events.push((widget.clone(), c)); }
    }

    fn install(&self, mut after: NotebookSnapshot) -> (Arc<NotebookSnapshot>, Vec<(WidgetState, PropertyChange<bool>)>) {
        after.refresh();
        let (mut events, vp, show_tabs, current) = (Vec::new(), self.inner.scroll_window.borrow().clone(), after.show_tabs, after.current);
        for p in &mut after.pages {
            let tab_shown = show_tabs && p.content.visible && vp.as_ref().is_none_or(|v| v.contains(&p.id));
            for (b, vis) in [(&mut p.content, Some(p.id) == current), (&mut p.tab, tab_shown)] {
                self.gate(&b.widget, vis, &mut events);
                b.refresh();
            }
        }
        let after = Arc::new(after);
        self.inner.snapshot.replace(after.clone());
        (after, events)
    }

    fn publish(&self, kind: CommitKind, before: Arc<NotebookSnapshot>, after: Arc<NotebookSnapshot>, events: Vec<(WidgetState, PropertyChange<bool>)>) {
        for (w, c) in events { w.emit_child_visible_change(c); }
        if !after.destroyed {
            let w = self.widget();
            if before.show_tabs != after.show_tabs { self.retain(w.set_can_focus(after.show_tabs)); }
            self.retain(self.update_automatic_labels());
            self.sync_nodes();
            self.retain(w.queue_resize());
            self.retain(w.queue_draw());
        }
        match kind {
            CommitKind::Added(id) => self.emit_page_event(NotebookPageEventKind::Added, &after, id),
            CommitKind::Reordered(id) if !self.inner.defer_reorder_event.get() => self.emit_page_event(NotebookPageEventKind::Reordered, &after, id),
            CommitKind::Removed(id) => self.emit_page_event(NotebookPageEventKind::Removed, &before, id),
            _ => {}
        }
        let w = self.widget();
        if matches!(kind, CommitKind::Current | CommitKind::ChildState(_) | CommitKind::Other) && before.current != after.current {
            w.notify_property(NotebookProperty::Page.name());
        }
        if before.show_tabs != after.show_tabs { w.notify_property(NotebookProperty::ShowTabs.name()); }
        if before.show_border != after.show_border { w.notify_property(NotebookProperty::ShowBorder.name()); }
        if before.scrollable != after.scrollable { w.notify_property(NotebookProperty::Scrollable.name()); }
        if before.tab_position != after.tab_position { w.notify_property(NotebookProperty::TabPosition.name()); }
    }

    fn commit(&self, kind: CommitKind, before: Arc<NotebookSnapshot>, after: NotebookSnapshot) {
        if !(self.inner.applying_scroll_visibility.get() && matches!(kind, CommitKind::ChildState(NotebookSlot::Tab))) {
            self.inner.scroll_window.take();
        }
        let (after, events) = self.install(after);
        self.publish(kind, before, after, events);
    }

    pub fn append_page(&self, content: &OwnedWidget, tab: impl Into<NotebookTabLabel>) -> Result<NotebookPageId, ToolkitError> { self.insert_page(content, tab, -1) }
    pub fn prepend_page(&self, content: &OwnedWidget, tab: impl Into<NotebookTabLabel>) -> Result<NotebookPageId, ToolkitError> { self.insert_page(content, tab, 0) }

    pub fn insert_page(&self, content: &OwnedWidget, tab: impl Into<NotebookTabLabel>, position: i32) -> Result<NotebookPageId, ToolkitError> {
        self.live()?;
        let tab = tab.into();
        let automatic = matches!(tab, NotebookTabLabel::Automatic);
        let tab = match tab {
            NotebookTabLabel::Widget(o) => o,
            NotebookTabLabel::Automatic => {
                let l = Label::new(format!("Page {}", clamp_pos(position, self.n_pages()) + 1));
                l.widget().show()?;
                OwnedWidget::new(l)
            }
        };
        configure_tab_labels(&tab);
        let before = self.snapshot();
        let id = NotebookPageId { owner: self.inner.owner, sequence: self.inner.next_page.get() + 1 };
        let transitions: Vec<_> = [content, &tab].into_iter().map(|b| b.widget_state().prepare_parent_transition(Some(&self.widget()))).collect::<Result<_, _>>()?;
        let content_body = self.adopt(content, (id, NotebookSlot::Content))?;
        let tab_body = match self.adopt(&tab, (id, NotebookSlot::Tab)) {
            Ok(b) => b,
            Err(e) => { content_body.release(self.inner.owner); return Err(e); }
        };
        self.inner.next_page.set(id.sequence);
        self.inner.page_policy.borrow_mut().insert(id, PagePolicy { automatic_tab: automatic, ..PagePolicy::default() });
        let mut after = (*before).clone();
        let pos = clamp_pos(position, before.pages.len());
        after.pages.insert(pos, NotebookPageSnapshot { id, content: content_body, tab: tab_body, tab_expand: false, tab_fill: true });
        self.inner.scroll_window.take();
        let (after, events) = self.install(after);
        for t in transitions { self.retain(t.publish_now()); }
        let cw = content.widget_state();
        cw.freeze_child_notify();
        self.publish(CommitKind::Added(id), before, after, events);
        let cur = self.snapshot();
        if !self.widget().is_destroyed() && !cur.selected().is_some_and(|p| p.content.visible) && cur.pages.iter().any(|p| p.id == id && p.content.widget.is_visible()) {
            self.retain(self.set_current(id));
        }
        for prop in ["tab-expand", "tab-fill", "tab-label", "menu-label"] { self.retain(cw.child_notify(prop)); }
        let snap = self.snapshot();
        if snap.pages.iter().any(|p| p.id == id) { for p in snap.pages.iter().skip(pos) { self.retain(p.content.widget.child_notify("position")); } }
        self.retain(cw.thaw_child_notify());
        Ok(id)
    }

    pub fn remove_page(&self, id: NotebookPageId) -> Result<NotebookPageSnapshot, ToolkitError> {
        self.live()?;
        let before = self.snapshot();
        let index = self.index(&before, id)?;
        let focus_in_page = before.current == Some(id) && self.remember_page_focus(&before)?;
        let page = &before.pages[index];
        let transitions: Vec<_> = [&page.content.widget, &page.tab.widget].into_iter().filter(|w| !w.is_destroyed()).map(|w| w.prepare_parent_transition(None)).collect::<Result<_, _>>()?;
        let mut after = (*before).clone();
        after.refresh();
        let next = if after.current == Some(id) { after.current = None; after.adjacent_visible(index) } else { None };
        let removed = after.pages.remove(index);
        let (_, events) = self.install(after);
        removed.content.release(self.inner.owner);
        removed.tab.release(self.inner.owner);
        for t in transitions { self.retain(t.publish().map(drop)); }
        self.inner.page_policy.borrow_mut().remove(&id);
        for (w, c) in events { w.emit_child_visible_change(c); }
        if let Some(next) = next.filter(|_| !self.widget().is_in_destruction()) {
            self.retain(self.set_current(next));
            if focus_in_page { self.retain(self.restore_page_focus(next)); }
        }
        let after = self.snapshot();
        for p in after.pages.iter().skip(index) { self.retain(p.content.widget.child_notify("position")); }
        self.publish(CommitKind::Removed(id), before, after, Vec::new());
        Ok(removed)
    }

    fn move_page(&self, id: NotebookPageId, position: i32) -> Result<Option<(usize, usize)>, ToolkitError> {
        self.live()?;
        let before = self.snapshot();
        let index = self.index(&before, id)?;
        let target = clamp_pos(position, before.pages.len() - 1);
        if index == target { return Ok(None); }
        let mut after = (*before).clone();
        let page = after.pages.remove(index);
        after.pages.insert(target, page);
        let deferred = self.inner.defer_reorder_event.replace(true);
        self.commit(CommitKind::Reordered(id), before, after);
        self.inner.defer_reorder_event.set(deferred);
        Ok(Some((index, target)))
    }

    fn finish_reorder(&self, id: NotebookPageId, from: usize, to: usize) -> Result<(), ToolkitError> {
        let snap = self.snapshot();
        let end = from.max(to).min(snap.pages.len().saturating_sub(1));
        let moved: Vec<_> = snap.pages[from.min(to).min(end)..=end].iter().map(|p| p.content.widget.clone()).collect();
        let frozen = snap.pages.iter().find(|p| p.id == id).map(|p| p.content.widget.clone());
        if let Some(w) = &frozen { w.freeze_child_notify(); }
        let res = moved.iter().try_for_each(|w| w.child_notify("position"));
        if let Some(w) = &frozen { w.thaw_child_notify()?; }
        res?;
        self.emit_page_event(NotebookPageEventKind::Reordered, &self.snapshot(), id);
        Ok(())
    }

    pub fn set_current(&self, id: NotebookPageId) -> Result<(), ToolkitError> {
        self.live()?;
        let snap = self.snapshot();
        let index = self.index(&snap, id)?;
        if snap.current == Some(id) { return Ok(()); }
        let req = NotebookSwitchRequest { page: snap.pages[index].content.object.clone(), id, index };
        self.inner.switch_requested.emit(&req);
        self.live()?;
        let before = self.snapshot();
        let index = self.index(&before, req.id)?;
        if before.current == Some(req.id) || !before.pages[index].content.widget.is_visible() { return Ok(()); }
        let focus_in_page = self.remember_page_focus(&before)?;
        let mut after = (*before).clone();
        after.current = Some(req.id);
        let (after, events) = self.install(after);
        for (w, c) in events { w.emit_child_visible_change(c); }
        let prev = before.current.and_then(|old| before.pages.iter().find(|p| p.id == old));
        for p in std::iter::once(&before.pages[index]).chain(prev) { self.retain(p.content.widget.finish_child_visibility()); }
        if focus_in_page { self.retain(self.restore_page_focus(req.id)); }
        self.publish(CommitKind::Current, before, after, Vec::new());
        Ok(())
    }

    pub fn set_current_page(&self, index: i32) -> Result<(), ToolkitError> {
        self.live()?;
        let res = match self.nth_page(index) { Some(p) => self.set_current(p.id), None => Ok(()) };
        self.widget().notify_property(NotebookProperty::Page.name());
        res
    }

    pub fn next_page(&self) -> Result<(), ToolkitError> { self.step_current(true) }
    pub fn prev_page(&self) -> Result<(), ToolkitError> { self.step_current(false) }

    fn step_current(&self, forward: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let snap = self.snapshot();
        let Some(i) = snap.current_page() else { return Ok(()); };
        let page = if forward { snap.pages[i + 1..].iter().find(|p| p.content.widget.is_visible()) }
        else { snap.pages[..i].iter().rev().find(|p| p.content.widget.is_visible()) };
        match page { Some(p) => self.set_current(p.id), None => Ok(()) }
    }

    pub fn tab_label(&self, id: NotebookPageId) -> Result<OwnedWidget, ToolkitError> {
        let s = self.snapshot(); Ok(s.pages[self.index(&s, id)?].tab.object.clone())
    }
    pub fn get_tab_label(&self, id: NotebookPageId) -> Result<Option<OwnedWidget>, ToolkitError> {
        let l = self.tab_label(id)?;
        Ok((!self.inner.page_policy.borrow().get(&id).is_some_and(|p| p.automatic_tab)).then_some(l))
    }

    pub fn set_tab_packing(&self, id: NotebookPageId, expand: bool, fill: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let before = self.snapshot();
        let i = self.index(&before, id)?;
        if before.pages[i].tab_expand == expand && before.pages[i].tab_fill == fill { return Ok(()); }
        let mut after = (*before).clone();
        after.pages[i].tab_expand = expand;
        after.pages[i].tab_fill = fill;
        self.commit(CommitKind::Other, before, after);
        Ok(())
    }

    fn set_field<T: Copy + PartialEq>(&self, val: T, field: fn(&mut NotebookSnapshot) -> &mut T) -> Result<(), ToolkitError> {
        self.live()?;
        let before = self.snapshot();
        let mut after = (*before).clone();
        let slot = field(&mut after);
        if *slot != val { *slot = val; self.commit(CommitKind::Other, before, after); }
        Ok(())
    }

    pub fn set_show_tabs(&self, v: bool) -> Result<(), ToolkitError> { self.set_field(v, |s| &mut s.show_tabs) }
    pub fn set_show_border(&self, v: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.snapshot().show_border == v { return Ok(()); }
        let ctx = self.widget().get_style_context().map_err(rejected)?;
        if v { ctx.add_class("frame").map_err(rejected)?; } else { ctx.remove_class("frame"); }
        self.set_field(v, |s| &mut s.show_border)
    }
    pub fn set_scrollable(&self, v: bool) -> Result<(), ToolkitError> {
        if self.snapshot().scrollable != v { self.inner.scroll_origin.set(None); }
        self.set_field(v, |s| &mut s.scrollable)
    }
    pub fn set_tab_position(&self, v: NotebookTabPosition) -> Result<(), ToolkitError> { self.set_field(v, |s| &mut s.tab_position) }
    pub fn set_direction(&self, v: WidgetLayoutDirection) -> Result<(), ToolkitError> { self.set_field(v, |s| &mut s.direction) }
    pub fn set_border_width(&self, v: u16) { let _ = self.set_field(v, |s| &mut s.border_width); }

    pub fn set_tab_reorderable(&self, id: NotebookPageId, value: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let snap = self.snapshot();
        let page = &snap.pages[self.index(&snap, id)?];
        {
            let mut pol = self.inner.page_policy.borrow_mut();
            let slot = &mut pol.entry(id).or_default().reorderable;
            if *slot == value { return Ok(()); }
            *slot = value;
        }
        self.sync_nodes();
        page.content.widget.child_notify("reorderable")?;
        Ok(())
    }

    fn observe(&self, child: Option<(NotebookPageId, NotebookSlot)>) {
        let before = self.snapshot();
        if before.destroyed || self.widget().is_destroyed() { return; }
        let mut after = (*before).clone();
        after.refresh();
        if let Some(i) = after.current_page() {
            if !after.pages[i].content.visible { if let Some(n) = after.adjacent_visible(i) { after.current = Some(n); } }
        }
        if !after.selected().is_some_and(|p| p.content.visible) {
            if let Some((id, NotebookSlot::Content)) = child {
                if after.pages.iter().any(|p| p.id == id && p.content.visible) { after.current = Some(id); }
            }
        }
        let kind = child.map_or(CommitKind::Other, |(_, slot)| CommitKind::ChildState(slot));
        self.commit(kind, before, after);
    }

    fn destroy_pages(&self) {
        let before = self.snapshot();
        if before.destroyed { return; }
        let mut after = (*before).clone();
        after.pages.clear(); after.current = None; after.destroyed = true;
        let after = Arc::new(after);
        self.inner.snapshot.replace(after.clone());
        for b in before.bodies() { b.release(self.inner.owner); }
        self.stop_scrolling();
        self.inner.pointer.take();
        self.inner.page_policy.take();
        for b in before.bodies() { b.widget.destroy(); }
        self.publish(CommitKind::Other, before, after, Vec::new());
        self.inner.page_events.disconnect_all();
        self.inner.switch_requested.disconnect_all();
        self.inner.action_requested.disconnect_all();
    }

    fn emit_page_event(&self, kind: NotebookPageEventKind, snap: &NotebookSnapshot, id: NotebookPageId) {
        if let Some(index) = snap.pages.iter().position(|p| p.id == id) {
            self.inner.page_events.emit(&NotebookPageEvent { kind, id, page: snap.pages[index].content.object.clone(), index });
        }
    }

    pub fn activate_action(&self, action: NotebookAction) -> Result<bool, ToolkitError> {
        self.live()?;
        self.inner.action_requested.emit_all(&action);
        match action {
            NotebookAction::ChangeCurrentPage(off) => self.change_current_page_default(off),
            NotebookAction::FocusTab { last } => self.focus_tab_default(last),
            NotebookAction::SelectPage { move_focus } => self.select_page_default(move_focus),
            NotebookAction::ReorderTab { forward, to_end } => self.reorder_tab_default(forward, to_end),
            NotebookAction::MoveFocusOut(dir) => { self.move_focus_out_default(dir)?; Ok(false) }
        }
    }

    fn visible_indices(snap: &NotebookSnapshot) -> Vec<usize> {
        snap.pages.iter().enumerate().filter(|(_, p)| p.content.widget.is_visible()).map(|(i, _)| i).collect()
    }

    pub(crate) fn change_current_page_default(&self, offset: i32) -> Result<bool, ToolkitError> {
        self.live()?;
        let snap = self.snapshot();
        if !snap.show_tabs { return Ok(false); }
        let cur = snap.current_page();
        let target = if offset == 0 { cur } else {
            let vis = Self::visible_indices(&snap);
            (!vis.is_empty()).then(|| {
                let first = if offset > 0 { cur.and_then(|c| vis.iter().position(|&i| i > c)).unwrap_or(0) }
                else { cur.and_then(|c| vis.iter().rposition(|&i| i < c)).unwrap_or(vis.len() - 1) };
                vis[(first as i64 + i64::from(offset) - i64::from(offset.signum())).rem_euclid(vis.len() as i64) as usize]
            })
        };
        match target {
            Some(t) => self.set_current(snap.pages[t].id)?,
            None => { self.widget().request_error_bell().map_err(debug_rejected)?; }
        }
        Ok(true)
    }

    fn focus_object(&self) -> Result<Option<OwnedWidget>, ToolkitError> {
        Ok(self.widget().containing_window()?.and_then(|w| w.get_focus()))
    }
    fn has_focus(&self) -> Result<bool, ToolkitError> {
        Ok(self.focus_object()?.is_some_and(|o| o.widget_state().shares_state_with(&self.widget())))
    }

    fn focus_tab_default(&self, last: bool) -> Result<bool, ToolkitError> {
        self.live()?;
        if !self.has_focus()? || !self.show_tabs() { return Ok(false); }
        let snap = self.snapshot();
        let page = if last { snap.pages.iter().rev().find(|p| p.content.widget.is_visible()) }
        else { snap.pages.iter().find(|p| p.content.widget.is_visible()) };
        if let Some(p) = page { self.set_current(p.id)?; }
        Ok(true)
    }

    fn select_page_default(&self, move_focus: bool) -> Result<bool, ToolkitError> {
        self.live()?;
        if !self.has_focus()? || !self.show_tabs() { return Ok(false); }
        let snap = self.snapshot();
        if let Some(page) = snap.selected() {
            self.set_current(page.id)?;
            if move_focus && self.snapshot().current == Some(page.id) {
                let dir = match snap.tab_position.effective(snap.direction) {
                    NotebookTabPosition::Top => WidgetFocusDirection::Down, NotebookTabPosition::Bottom => WidgetFocusDirection::Up,
                    NotebookTabPosition::Left => WidgetFocusDirection::Right, NotebookTabPosition::Right => WidgetFocusDirection::Left,
                };
                page.content.widget.child_focus(dir)?;
            }
        }
        Ok(true)
    }

    fn reorder_tab_default(&self, forward: bool, to_end: bool) -> Result<bool, ToolkitError> {
        self.live()?;
        let snap = self.snapshot();
        let Some(cur) = snap.current.filter(|_| self.show_tabs()) else { return Ok(false); };
        if !self.has_focus()? || !self.inner.page_policy.borrow().get(&cur).is_some_and(|p| p.reorderable) { return Ok(false); }
        let index = self.index(&snap, cur)?;
        let vis = Self::visible_indices(&snap);
        let fwd = forward != (snap.direction == WidgetLayoutDirection::RightToLeft && snap.tab_position.horizontal());
        let target = if fwd {
            if to_end { vis.last().copied() } else { vis.iter().copied().find(|&c| c > index) }
        } else if to_end { vis.first().copied() } else { vis.iter().rev().copied().find(|&c| c < index) };
        match target {
            Some(t) if t != index => { if let Some((f, t)) = self.move_page(cur, t as i32)? { self.finish_reorder(cur, f, t)?; } Ok(true) }
            _ => Ok(false),
        }
    }

    fn update_automatic_labels(&self) -> Result<(), ToolkitError> {
        if self.inner.renumbering.replace(true) { self.inner.renumber_again.set(true); return Ok(()); }
        let res = (|| {
            loop {
                self.inner.renumber_again.set(false);
                let snap = self.snapshot();
                for (i, p) in snap.pages.iter().enumerate() {
                    if self.inner.renumber_again.get() || self.widget().is_destroyed() { break; }
                    let auto = self.inner.page_policy.borrow().get(&p.id).is_some_and(|pol| pol.automatic_tab);
                    if let Some(l) = p.tab.object.downcast_ref::<Label>().filter(|_| auto) { l.set_text(format!("Page {}", i + 1))?; }
                    p.tab.widget.set_visible(snap.show_tabs && p.content.widget.is_visible())?;
                }
                if !self.inner.renumber_again.get() { return Ok(()); }
            }
        })();
        self.inner.renumbering.set(false);
        res
    }

    fn remember_page_focus(&self, snap: &NotebookSnapshot) -> Result<bool, ToolkitError> {
        let (Some(page), Some(focus)) = (snap.selected(), self.focus_object()?) else { return Ok(false); };
        if !within(&focus.widget_state(), &page.content.widget)? { return Ok(false); }
        self.inner.page_policy.borrow_mut().entry(page.id).or_default().last_focus = Some(focus.downgrade());
        Ok(true)
    }

    fn restore_page_focus(&self, id: NotebookPageId) -> Result<(), ToolkitError> {
        let snap = self.snapshot();
        let page = &snap.pages[self.index(&snap, id)?];
        let prev = self.inner.page_policy.borrow().get(&id).and_then(|p| p.last_focus.as_ref()).and_then(WeakOwnedWidget::upgrade);
        if let Some(prev) = prev {
            let w = prev.widget_state();
            if within(&w, &page.content.widget)? && w.ensure_interactive().is_ok() && w.grab_focus()? { return Ok(()); }
        }
        if !page.content.widget.child_focus(WidgetFocusDirection::TabForward)? { self.widget().grab_focus()?; }
        Ok(())
    }

    fn effective_focus_direction(&self, dir: WidgetFocusDirection) -> WidgetFocusDirection {
        use NotebookTabPosition as P;
        use WidgetFocusDirection::{Down, Left, Right, TabBackward, TabForward, Up};
        let rtl = self.direction() == WidgetLayoutDirection::RightToLeft;
        let table = match (self.snapshot().tab_position, rtl) {
            (P::Left, false) | (P::Right, true) => [TabForward, TabBackward, Left, Right, Up, Down],
            (P::Right, false) | (P::Left, true) => [TabBackward, TabForward, Left, Right, Down, Up],
            (P::Top, false) => [TabForward, TabBackward, Up, Down, Left, Right],
            (P::Top, true) => [TabForward, TabBackward, Up, Down, Right, Left],
            (P::Bottom, false) => [TabBackward, TabForward, Down, Up, Left, Right],
            (P::Bottom, true) => [TabBackward, TabForward, Down, Up, Right, Left],
        };
        table[match dir { TabForward => 0, TabBackward => 1, Up => 2, Down => 3, Left => 4, Right => 5 }]
    }

    pub fn focus(&self, direction: WidgetFocusDirection) -> Result<bool, ToolkitError> {
        use WidgetFocusDirection as D;
        if self.inner.moving_focus_out.get() || self.widget().ensure_interactive().is_err() { return Ok(false); }
        let snap = self.snapshot();
        let eff = self.effective_focus_direction(direction);
        let focus = self.focus_object()?.map(|f| f.widget_state());
        let old_content = match (focus.as_ref(), snap.selected()) { (Some(f), Some(p)) => within(f, &p.content.widget)?, _ => false };
        let child = |d| match snap.selected() { Some(p) => Ok::<bool, ToolkitError>(p.content.widget.child_focus(d)?), None => Ok(false) };
        let tabs = || if !snap.show_tabs || snap.current.is_none() { Ok::<bool, ToolkitError>(false) } else { Ok(self.widget().grab_focus()?) };
        if old_content {
            if child(direction)? { return Ok(true); }
            return match eff { D::TabBackward | D::Up => tabs(), _ => Ok(false) };
        }
        if self.has_focus()? {
            return match eff {
                D::TabForward | D::Down => child(D::TabForward),
                D::Left => self.change_current_page_default(-1),
                D::Right => self.change_current_page_default(1),
                _ => Ok(false),
            };
        }
        match eff { D::TabForward | D::Down => Ok(tabs()? || child(direction)?), D::TabBackward => Ok(child(direction)? || tabs()?), _ => child(direction) }
    }

    fn move_focus_out_default(&self, direction: WidgetFocusDirection) -> Result<(), ToolkitError> {
        self.live()?;
        let eff = self.effective_focus_direction(direction);
        let focus_in_page = self.remember_page_focus(&self.snapshot())?;
        if eff == WidgetFocusDirection::Up && focus_in_page && self.show_tabs() && self.widget().grab_focus()? { return Ok(()); }
        if eff == WidgetFocusDirection::Down && self.has_focus()? {
            if let Some(c) = self.snapshot().selected().map(|p| p.content.widget.clone()) {
                if c.child_focus(WidgetFocusDirection::TabForward)? { return Ok(()); }
            }
        }
        let Some(win) = self.widget().containing_window()? else { return Ok(()); };
        if self.inner.moving_focus_out.replace(true) { return Ok(()); }
        let moved = win.widget().move_focus(direction);
        self.inner.moving_focus_out.set(false);
        Ok(moved?)
    }

    fn style_length(&self, name: &str) -> u32 {
        match self.widget().style_get_property(name) {
            Ok(crate::style_values::StyleValue::Number(v)) if v.is_finite() && v >= 0.0 => (v as u32).min(MAX_PIXEL_COUNT),
            _ => DEFAULT_NOTEBOOK_SCROLL_ARROW_LENGTH,
        }
    }
    fn style_flag(&self, name: &str, default: bool) -> bool {
        match self.widget().style_get_property(name) { Ok(crate::style_values::StyleValue::Bool(v)) => v, _ => default }
    }

    fn gadget_boxes(&self) -> Result<NotebookGadgetBoxes, ToolkitError> {
        let root = self.widget().get_style_context().map_err(rejected)?;
        let (screen, env) = (root.get_screen(), root.get_style_environment());
        let computed = |ctx: &StyleContext| -> Result<NotebookGadgetBox, ToolkitError> {
            ctx.set_screen(screen.as_ref(), env.as_ref());
            Ok(NotebookGadgetBox::from_style(&ctx.capture().map_err(rejected)?.computed()))
        };
        let nodes = &self.inner.nodes;
        let len = self.style_length(if self.snapshot().tab_position.horizontal() { NOTEBOOK_SCROLL_ARROW_HLENGTH_PROPERTY } else { NOTEBOOK_SCROLL_ARROW_VLENGTH_PROPERTY });
        let (mut arrow_boxes, mut arrows) = ([NotebookGadgetBox::default(); NOTEBOOK_ARROW_COUNT], [None; NOTEBOOK_ARROW_COUNT]);
        for (i, (prop, def)) in NOTEBOOK_STEPPER_PROPERTIES.into_iter().enumerate() {
            arrow_boxes[i] = computed(&nodes.arrows[i])?;
            if self.style_flag(prop, def) { arrows[i] = Some(arrow_boxes[i].wrap_size((len, len))?); }
        }
        let mut tab = BTreeMap::new();
        for (id, ctx) in &nodes.pages.borrow().clone() { tab.insert(*id, computed(ctx)?); }
        Ok(NotebookGadgetBoxes {
            notebook: computed(&root)?, header: computed(&nodes.header)?, tabs: computed(&nodes.tabs)?,
            stack: computed(&nodes.stack)?, tab, arrow_boxes, arrows,
        })
    }

    fn drag_position(&self) -> Option<(NotebookPageId, i64)> {
        self.inner.pointer.get().press.filter(|p| p.dragging).map(|p| (p.id, p.position - p.offset))
    }

    fn header_rtl(&self, snap: &NotebookSnapshot) -> bool {
        snap.tab_position.horizontal() && snap.direction == WidgetLayoutDirection::RightToLeft
    }

    fn sync_nodes(&self) {
        let (snap, w) = (self.snapshot(), self.widget());
        if snap.destroyed || w.is_destroyed() { return; }
        let (nodes, base, horiz) = (&self.inner.nodes, gadget_base(&w), snap.tab_position.horizontal());
        let pos = match snap.tab_position.effective(w.direction()) {
            NotebookTabPosition::Top => "top", NotebookTabPosition::Bottom => "bottom",
            NotebookTabPosition::Left => "left", NotebookTabPosition::Right => "right",
        };
        self.retain(nodes.header.set_identity("header", None, &[pos]).map_err(rejected));
        for n in [&nodes.header, &nodes.tabs, &nodes.stack] { n.set_state_flags(base); }
        let (rtl, ptr) = (self.header_rtl(&snap), self.inner.pointer.get());
        for arrow in NotebookArrow::ALL {
            let cls = match (horiz, arrow.points_left()) { (true, true) => "left", (true, false) => "right", (false, true) => "up", (false, false) => "down" };
            let ctx = &nodes.arrows[arrow.index()];
            self.retain(ctx.set_identity("arrow", None, &[cls]).map_err(rejected));
            let st = if !snap.step_exists(arrow.forward(rtl)) { with_flag(base, WidgetPathState::INSENSITIVE, true) }
            else if ptr.in_arrow == Some(arrow) { with_flag(with_flag(base, WidgetPathState::PRELIGHT, true), WidgetPathState::ACTIVE, ptr.click_arrow == Some(arrow)) }
            else { base };
            ctx.set_state_flags(st);
        }
        {
            let mut pages = nodes.pages.borrow_mut();
            pages.retain(|id, _| snap.pages.iter().any(|p| p.id == *id));
        }
        for p in &snap.pages {
            let existing = nodes.pages.borrow().get(&p.id).cloned();
            let ctx = match existing {
                Some(c) => c,
                None => match gadget_node(&nodes.owner, "tab", &nodes.tabs) {
                    Ok(c) => { nodes.pages.borrow_mut().insert(p.id, c.clone()); c }
                    Err(e) => { self.retain::<ToolkitError>(Err(e)); continue; }
                },
            };
            let classes: &[&str] = if self.inner.page_policy.borrow().get(&p.id).is_some_and(|pol| pol.reorderable) { &["reorderable-page"] } else { &[] };
            self.retain(ctx.set_identity("tab", None, classes).map_err(rejected));
            let was_checked = ctx.get_state().contains(WidgetPathState::CHECKED);
            let now_checked = snap.current == Some(p.id);
            let st = with_flag(with_flag(base, WidgetPathState::CHECKED, now_checked), WidgetPathState::PRELIGHT, ptr.prelight == Some(p.id));
            ctx.set_state_flags(st);
            self.retain(adopt_tab_style(&p.tab.widget, &ctx));
            if was_checked != now_checked && !p.tab.widget.is_destroyed() {
                invalidate_tab_resize(&p.tab.object);
            }
        }
    }

    fn set_pointer(&self, f: impl FnOnce(&mut NotebookPointer)) { let mut p = self.inner.pointer.get(); f(&mut p); self.inner.pointer.set(p); }

    fn measure_header(&self, snap: &NotebookSnapshot, boxes: &NotebookGadgetBoxes) -> Result<(Vec<(usize, u32, u32, u32, u32, (u32, u32))>, Option<[Option<(u32, u32)>; 4]>, u32, u32, u32, u32), ToolkitError> {
        let h = snap.tab_position.horizontal();
        let mut tabs = Vec::new();
        if snap.show_tabs {
            for (i, p) in snap.pages.iter().enumerate() {
                if !p.content.visible || !p.tab.visible { continue; }
                let w = child_pref(&p.tab.widget, WidgetLayoutAxis::Horizontal, None)?;
                let nat_w = w.natural();
                // Reserve bold + rounding headroom so active bold labels never clip or jump.
                let label_w = if nat_w == 0 {
                    0
                } else if snap.current == Some(p.id) {
                    nat_w.saturating_add(2)
                } else {
                    nat_w.saturating_add((nat_w + 9) / 10 + 4)
                };
                let min_label_w = if p.tab.object.downcast_ref::<Label>().is_some() {
                    w.minimum().max(NOTEBOOK_MIN_TAB_LABEL_PX).min(label_w)
                } else {
                    w.minimum().saturating_add(NOTEBOOK_MIN_TAB_LABEL_PX).min(label_w)
                };
                let ht = child_pref(&p.tab.widget, WidgetLayoutAxis::Vertical, Some(label_w))?;
                let label = (label_w, ht.natural());
                let tbox = boxes.tab_box(p.id);
                let (tw, th) = tbox.wrap_size(label)?;
                let (min_tw, min_th) = tbox.wrap_size((min_label_w, ht.natural()))?;
                tabs.push((i, tw, th, min_tw, min_th, label));
            }
        }
        let arrows = (snap.scrollable && !tabs.is_empty()).then_some(boxes.arrows);
        let strip = tabs.iter().try_fold((0u32, 0u32), |(w, ht), &(_, nw, nh, ..)| Ok::<_, ToolkitError>(
            if h { (add_extent(w, nw)?, ht.max(nh)) } else { (w.max(nw), add_extent(ht, nh)?) }
        ))?;
        let min_strip = tabs.iter().try_fold((0u32, 0u32), |(w, ht), &(_, _, _, mw, mh, _)| Ok::<_, ToolkitError>(
            if h { (add_extent(w, mw)?, ht.max(mh)) } else { (w.max(mw), add_extent(ht, mh)?) }
        ))?;
        let (mut main, mut cross) = (along(h, strip), along(!h, strip));
        let (mut min_main, mut min_cross) = (along(h, min_strip), along(!h, min_strip));
        if let Some(arr) = arrows {
            let am = extent_sum(arr.iter().flatten().map(|&a| along(h, a)))?;
            for &a in arr.iter().flatten() {
                let ac = along(!h, a);
                cross = cross.max(ac);
                min_cross = min_cross.max(ac);
            }
            let single = tabs.iter().map(|&(_, _, _, mw, mh, _)| along(h, (mw, mh))).max().unwrap_or(0);
            min_main = add_extent(single, am)?.min(main);
            main = main.max(min_main);
        }
        let wrap = |m: u32, c: u32| -> Result<(u32, u32), ToolkitError> {
            Ok((boxes.header.wrap(h, boxes.tabs.wrap(h, m)?)?, boxes.header.wrap(!h, boxes.tabs.wrap(!h, c)?)?))
        };
        let (hm, hc) = wrap(main, cross)?;
        let (mm, mc) = wrap(min_main, min_cross)?;
        let (w, ht) = if h { (hm, hc) } else { (hc, hm) };
        Ok((tabs, arrows, w, ht, mm, mc))
    }

    fn measure_class(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<RequestedSize, ToolkitError> {
        self.live()?;
        let mut snap = (*self.snapshot()).clone(); snap.refresh();
        let boxes = self.gadget_boxes()?;
        let (h, mw) = (snap.tab_position.horizontal(), matches!(axis, WidgetLayoutAxis::Horizontal));
        let (tabs, _, hw, hh, min_main, min_cross) = self.measure_header(&snap, &boxes)?;
        let (border, hp) = (u32::from(snap.border_width) * 2, snap.show_tabs && !tabs.is_empty());
        let constraint = u32::try_from(for_size).ok().map(|s| {
            let opp = !mw;
            let mut s = s.saturating_sub(border).saturating_sub(boxes.notebook.extra(opp)).saturating_sub(boxes.stack.extra(opp));
            if hp && opp != h { s = s.saturating_sub(if h { hh } else { hw }); }
            s
        });
        let (mut min, mut nat) = (0u32, 0u32);
        let has_active = snap.current.is_some();
        for p in snap.pages.iter().filter(|p| p.content.visible && (!has_active || p.content.widget.is_child_visible())) {
            let r = child_pref(&p.content.widget, axis, constraint)?;
            min = min.max(r.minimum()); nat = nat.max(r.natural());
        }
        (min, nat) = (boxes.stack.wrap(mw, min)?, boxes.stack.wrap(mw, nat)?);
        if hp {
            if mw == h { min = min.max(min_main); nat = nat.max(if h { hw } else { hh }); }
            else { let c = if h { hh } else { hw }; min = add_extent(min, min_cross)?; nat = add_extent(nat, c)?; }
        }
        let fin = |v| add_extent(boxes.notebook.wrap(mw, v)?, border);
        Ok(RequestedSize::new(fin(min)?, fin(nat)?)?)
    }

    fn allocate_class(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        self.live()?;
        let bounds = PixelRect::new(allocation.x.into(), allocation.y.into(), pixels(allocation.width)?, pixels(allocation.height)?)?;
        if bounds.width() > MAX_PIXEL_COUNT || bounds.height() > MAX_PIXEL_COUNT || [bounds.x(), bounds.y(), bounds.right(), bounds.bottom()].into_iter().any(|v| i32::try_from(v).is_err()) {
            return Err(overflow_err());
        }
        let mut snap = (*self.snapshot()).clone(); snap.refresh();
        let boxes = self.gadget_boxes()?;
        let border = u32::from(snap.border_width);
        let pad = crate::widget_paint::WidgetPaintPadding { left: border, top: border, right: border, bottom: border };
        let main = boxes.notebook.content_box(NotebookGadgetBox::shrink(bounds, pad)?)?;
        let (h, rtl) = (snap.tab_position.horizontal(), self.header_rtl(&snap));
        let (htabs, arrows, hw, hh, _, _) = self.measure_header(&snap, &boxes)?;
        let (header_rect, stack) = if snap.show_tabs && !htabs.is_empty() {
            let total = along_rect(!h, main);
            let sz = along(!h, (hw, hh)).min(total);
            let leading = matches!(snap.tab_position.effective(snap.direction), NotebookTabPosition::Top | NotebookTabPosition::Left);
            let (ho, so) = if leading { (0, sz) } else { (total - sz, 0) };
            (Some(span(main, !h, ho, sz)?), span(main, !h, so, total - sz)?)
        } else { (None, main) };
        let content = boxes.stack.content_box(stack)?;
        let pages: Vec<_> = snap.pages.iter()
            .filter(|p| p.content.visible && p.content.widget.is_child_visible())
            .map(|p| (p.id, content))
            .collect();
        let (mut tabs, mut scroll_arrows, mut tabs_area) = (Vec::new(), Vec::new(), None);
        if let Some(hr) = header_rect {
            let area = boxes.header.content_box(hr)?;
            tabs_area = Some(area);
            let mut strip = boxes.tabs.content_box(area)?;
            let mut avail = along_rect(h, strip);
            let mut admitted = htabs.as_slice();
            let total_req = extent_sum(admitted.iter().map(|&(_, w, ht, ..)| along(h, (w, ht))))?;
            if let Some(arr) = arrows.filter(|_| total_req > avail) {
                let ext = |slots: &[usize]| extent_sum(slots.iter().filter_map(|&s| arr[s]).map(|a| along(h, a)));
                let (b_ext, a_ext) = (ext(&[0, 1])?, ext(&[2, 3])?);
                let tab_ext = avail.saturating_sub(add_extent(b_ext, a_ext)?);
                let (first, end) = self.calc_viewport(&snap, &htabs, h, tab_ext)?;
                admitted = &htabs[first..end];
                let (mut off, mut a_off) = (0u32, avail.saturating_sub(a_ext));
                for arrow in NotebookArrow::ALL {
                    let Some(req) = arr[arrow.index()] else { continue; };
                    let sz = along(h, req).min(avail);
                    let pos = if arrow.before() { &mut off } else { &mut a_off };
                    scroll_arrows.push(ArrowAlloc { arrow, bounds: span(strip, h, (*pos).min(avail - sz), sz)? });
                    *pos = pos.saturating_add(sz);
                }
                strip = span(strip, h, b_ext.min(avail), tab_ext)?;
                avail = tab_ext;
            }
            let req = extent_sum(admitted.iter().map(|&(_, w, ht, ..)| along(h, (w, ht))))?;
            let fitted = (req > avail).then(|| fit_tab_extents(admitted, h, avail));
            let mut rem = avail.saturating_sub(req);
            let mut exp = admitted.iter().filter(|&&(idx, ..)| snap.pages[idx].tab_expand).count() as u32;
            let (mut off, drag) = (0u32, self.drag_position());
            for (pos_i, &(idx, tw, th, _, _, label_sz)) in admitted.iter().enumerate() {
                let p = &snap.pages[idx];
                let ext = if let Some(exts) = &fitted {
                    exts[pos_i]
                } else {
                    let extra = if p.tab_expand { let e = rem / exp; rem -= e; exp -= 1; e } else { 0 };
                    add_extent(along(h, (tw, th)), extra)?
                };
                let mut phys = if rtl { i64::from(avail) - i64::from(off) - i64::from(ext) } else { i64::from(off) };
                if let Some((_, pos)) = drag.filter(|(id, _)| *id == p.id) {
                    phys = (pos - along_origin(h, strip)).clamp(0, i64::from(avail) - i64::from(ext));
                }
                let slot = span(strip_origin(strip, h, phys)?, h, 0, ext)?;
                let selected = Some(p.id) == snap.current;
                let visual_slot = if selected {
                    slot
                } else {
                    recess_outer_edge(slot, snap.tab_position.effective(snap.direction), NOTEBOOK_INACTIVE_TAB_RECESS_PX)
                };
                let mut inner = boxes.tab_box(p.id).content_box(visual_slot)?;
                let want_w = label_sz.0.min(NOTEBOOK_MIN_TAB_LABEL_PX);
                if inner.width() < want_w && visual_slot.width() > inner.width() {
                    let min_side = 6u32.min(visual_slot.width() / 4);
                    let w = visual_slot.width().saturating_sub(min_side * 2).min(want_w).max(inner.width());
                    let side = (visual_slot.width() - w) / 2;
                    inner = PixelRect::new(add_coord(visual_slot.x(), side)?, inner.y(), w, inner.height())?;
                }
                if !selected {
                    // Inactive tabs recess by 3px; keep full label height/width inside visual_slot so text is never clipped.
                    let need_cross = along(!h, label_sz).min(along_rect(!h, visual_slot));
                    if along_rect(!h, inner) < need_cross {
                        let pad_cross = (along_rect(!h, visual_slot) - need_cross) / 2;
                        inner = if h {
                            PixelRect::new(inner.x(), add_coord(visual_slot.y(), pad_cross)?, inner.width(), need_cross)?
                        } else {
                            PixelRect::new(add_coord(visual_slot.x(), pad_cross)?, inner.y(), need_cross, inner.height())?
                        };
                    }
                }
                let label = if p.tab_fill { inner } else {
                    let la = along(h, label_sz).min(along_rect(h, inner));
                    span(inner, h, (along_rect(h, inner) - la) / 2, la)?
                };
                tabs.push(TabAlloc { id: p.id, slot, label, selected });
                off = add_extent(off, ext)?;
            }
        }
        let _ = tabs_area;
        let geom = Arc::new(NotebookGeometry { bounds, header: header_rect, stack, pages, tabs, scroll_arrows, boxes });
        self.inner.geometry.replace(Some(geom.clone()));
        self.inner.scroll_window.replace(Some(geom.tabs.iter().map(|t| t.id).collect()));
        let mut events = Vec::new();
        for p in &snap.pages { self.gate(&p.tab.widget, geom.tabs.iter().any(|t| t.id == p.id), &mut events); }
        if !geom.scroll_arrows.is_empty() { self.inner.scroll_origin.set(geom.tabs.first().map(|t| t.id)); }
        let was = self.inner.applying_scroll_visibility.replace(true);
        for (w, c) in events { w.emit_child_visible_change(c); }
        self.inner.applying_scroll_visibility.set(was);
        for &(id, rect) in &geom.pages {
            if let Some(b) = snap.pages.iter().find(|b| b.id == id) { b.content.widget.size_allocate(gdk_rect(rect)?).map_err(rejected)?; }
        }
        for t in &geom.tabs {
            if let Some(b) = snap.pages.iter().find(|b| b.id == t.id) { b.tab.widget.size_allocate(gdk_rect(t.label)?).map_err(rejected)?; }
        }
        if self.widget().get_realized() { self.configure_event_window().map_err(debug_rejected)?; }
        Ok(())
    }

    fn calc_viewport(&self, snap: &NotebookSnapshot, tabs: &[(usize, u32, u32, u32, u32, (u32, u32))], h: bool, tab_ext: u32) -> Result<(usize, usize), ToolkitError> {
        let pos = |id: Option<NotebookPageId>| id.and_then(|id| tabs.iter().position(|&(i, ..)| snap.pages[i].id == id));
        let cur = pos(snap.current);
        let mut first = pos(self.inner.scroll_origin.get()).or(cur).unwrap_or(0);
        if let Some(c) = cur.filter(|&c| c < first) { first = c; }
        let fit = |f: usize| -> Result<(usize, u32), ToolkitError> {
            let (mut end, mut ext) = (f, 0);
            while end < tabs.len() {
                let next = along(h, (tabs[end].1, tabs[end].2));
                if next > tab_ext.saturating_sub(ext) && end > f { break; }
                ext = add_extent(ext, next)?; end += 1;
            }
            Ok((end, ext))
        };
        let (mut end, mut ext) = fit(first)?;
        while cur.is_some_and(|c| c >= end && first < c) { first += 1; (end, ext) = fit(first)?; }
        if end == tabs.len() {
            while first > 0 {
                let prev = along(h, (tabs[first - 1].1, tabs[first - 1].2));
                if prev > tab_ext.saturating_sub(ext) { break; }
                first -= 1; ext = add_extent(ext, prev)?;
            }
        }
        Ok((first, end))
    }

    fn event_window_rect(&self) -> Option<GdkRectangle> {
        let g = self.inner.geometry.borrow().clone()?;
        gdk_rect(g.boxes.header.border_box(g.header?).ok()?).ok().filter(|r| r.width > 0 && r.height > 0)
    }

    fn realize_event_window(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let a = w.allocation();
        let geom = self.event_window_rect().unwrap_or(GdkRectangle { x: a.x, y: a.y, width: 1, height: 1 });
        let parent = w.get_parent_window()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let backend = parent.native_display();
        let created = backend.worker().wait_native(backend.create_child_logical(&parent, geom, w.get_events().union(NOTEBOOK_HEADER_EVENTS), true))
            .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")))??;
        w.register_window(created.window.clone())?;
        self.inner.event_window.replace(Some(created.window));
        self.inner.event_window_state.set(Some((Some(geom), false)));
        Ok(())
    }

    fn configure_event_window(&self) -> Result<(), ToolkitError> {
        let Some(win) = self.inner.event_window.borrow().clone() else { return Ok(()); };
        let target_rect = self.event_window_rect();
        let target_mapped = target_rect.is_some() && self.widget().get_mapped();
        let next = (target_rect, target_mapped);
        let prev = self.inner.event_window_state.get();
        if prev == Some(next) {
            return Ok(());
        }
        let (prev_rect, prev_mapped) = prev.unwrap_or((None, false));
        match target_rect {
            Some(r) => {
                if prev_rect != Some(r) {
                    run_native(&win, win.move_resize(f64::from(r.x), f64::from(r.y), f64::from(r.width), f64::from(r.height)))?;
                }
                if target_mapped && !prev_mapped {
                    run_native(&win, win.show_unraised())?;
                }
            }
            None => {
                if prev_mapped || prev.is_none() {
                    run_native(&win, win.hide())?;
                }
            }
        }
        self.inner.event_window_state.set(Some(next));
        Ok(())
    }

    fn event_point(&self, event: &GdkEvent) -> Option<(i64, i64)> {
        let pt = event.get_coords()?;
        if !pt.x.is_finite() || !pt.y.is_finite() { return None; }
        let (x, y) = (pt.x.floor() as i64, pt.y.floor() as i64);
        let Some(src) = event.get_native_window_owner() else {
            let a = self.widget().allocation();
            return Some((x + i64::from(a.x), y + i64::from(a.y)));
        };
        if self.inner.event_window.borrow().as_ref().is_some_and(|w| w.shares_object_with(&src)) {
            let r = self.event_window_rect()?;
            return Some((x + i64::from(r.x), y + i64::from(r.y)));
        }
        Some((x, y))
    }

    fn do_arrow(&self, arrow: NotebookArrow) -> Result<(), ToolkitError> {
        let snap = self.snapshot();
        let fwd = arrow.forward(self.header_rtl(&snap));
        if snap.step_exists(fwd) {
            self.change_current_page_default(if fwd { 1 } else { -1 })?;
            self.widget().grab_focus()?;
        }
        Ok(())
    }

    fn arrow_press(&self, arrow: NotebookArrow, button: u32) -> Result<(), ToolkitError> {
        let w = self.widget();
        if !w.has_focus() { w.grab_focus()?; }
        self.set_pointer(|p| { p.button = Some(button); p.click_arrow = Some(arrow); });
        let res = match button {
            1 => { let r = self.do_arrow(arrow); self.start_scroll_timer(); r }
            2 => self.select_page_default(true).map(drop),
            3 => {
                let snap = self.snapshot();
                let page = if arrow.points_left() { snap.pages.iter().find(|p| p.content.widget.is_visible()) }
                else { snap.pages.iter().rev().find(|p| p.content.widget.is_visible()) };
                page.map_or(Ok(()), |p| self.set_current(p.id))
            }
            _ => Ok(()),
        };
        self.sync_nodes();
        self.retain(w.queue_draw());
        res
    }

    fn start_scroll_timer(&self) {
        if self.inner.timer.borrow().is_some() { return; }
        if let Some(svc) = self.widget().timer_event_runtime().ok().flatten().and_then(|r| r.timing_service()) {
            self.arm_timer(svc, NOTEBOOK_TIMEOUT_INITIAL_MS);
        }
    }

    fn arm_timer(&self, svc: WeakRuntimeTimingService, ms: u64) {
        let Some(timing) = svc.upgrade() else { return; };
        let weak = self.downgrade();
        let timer = timing.timeout_full(crate::context::DEFAULT_IDLE_PRIORITY, ms, move || {
            if let Some(nb) = weak.upgrade() {
                drop(nb.inner.timer.take());
                if let Some(arrow) = nb.inner.pointer.get().click_arrow {
                    nb.retain(nb.do_arrow(arrow));
                    if nb.inner.pointer.get().click_arrow.is_some() && nb.inner.timer.borrow().is_none() {
                        nb.arm_timer(svc.clone(), NOTEBOOK_TIMEOUT_REPEAT_MS);
                    }
                }
            }
        });
        self.inner.timer.replace(timer.ok());
    }

    fn stop_scrolling(&self) {
        drop(self.inner.timer.take());
        let pressed = self.inner.pointer.get().click_arrow.is_some();
        self.set_pointer(|p| { p.click_arrow = None; p.button = None; });
        if pressed && !self.widget().is_destroyed() { self.sync_nodes(); self.queue_header_draw(); }
    }

    fn queue_header_draw(&self) {
        let w = self.widget();
        if let Some(geom) = self.inner.geometry.borrow().as_ref()
            && let Some(hr) = geom.header
        {
            let x = (hr.x() - geom.bounds.x()).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            let y = (hr.y() - geom.bounds.y()).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            let width = hr.width().min(i32::MAX as u32) as i32;
            let height = hr.height().min(i32::MAX as u32) as i32;
            self.retain(w.queue_draw_area(x, y, width, height));
            return;
        }
        self.retain(w.queue_draw());
    }

    fn button_press(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if event.get_event_type() != GdkEventType::ButtonPress || self.snapshot().pages.is_empty() { return Ok(false); }
        let (Some(pt), Some(geom)) = (self.event_point(event), self.inner.geometry.borrow().clone()) else { return Ok(false); };
        if !geom.header.is_some_and(|h| geom.boxes.header.border_box(h).is_ok_and(|r| contains(r, pt.0, pt.1))) { return Ok(false); }
        let button = event.get_button().unwrap_or(0);
        if let Some(arrow) = geom.arrow_at(pt.0, pt.1) { self.arrow_press(arrow, button)?; return Ok(true); }
        if button != 1 { return Ok(false); }
        self.set_pointer(|p| p.button = Some(button));
        let Some(id) = geom.tab_at(pt.0, pt.1) else { return Ok(true); };
        let (had_focus, changed) = (self.has_focus()?, self.snapshot().current != Some(id));
        self.set_current(id)?;
        if self.snapshot().current == Some(id) {
            self.widget().grab_focus()?;
            if changed && !had_focus {
                if let Some(c) = self.snapshot().selected().map(|p| p.content.widget.clone()) { c.child_focus(WidgetFocusDirection::TabForward)?; }
            }
        }
        let reorderable = self.inner.page_policy.borrow().get(&id).is_some_and(|p| p.reorderable);
        let index = self.index(&self.snapshot(), id)?;
        if let Some(slot) = geom.tabs.iter().find(|t| t.id == id).map(|t| t.slot).filter(|_| reorderable) {
            let h = self.snapshot().tab_position.horizontal();
            let pos = if h { pt.0 } else { pt.1 };
            self.set_pointer(|p| p.press = Some(TabPress { id, index, start: pt, offset: pos - along_origin(h, slot), position: pos, dragging: false }));
        }
        Ok(true)
    }

    fn motion(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if self.snapshot().current.is_none() { return Ok(false); }
        if event.get_state().unwrap_or(0) & crate::gdk_event::GDK_BUTTON1_MASK == 0 && self.inner.pointer.get().press.is_some() {
            self.stop_reorder()?; self.stop_scrolling();
        }
        let (Some(pt), Some(geom)) = (self.event_point(event), self.inner.geometry.borrow().clone()) else { return Ok(false); };
        let (arrow, prelight, ptr) = (geom.arrow_at(pt.0, pt.1), geom.tab_at(pt.0, pt.1), self.inner.pointer.get());
        if ptr.in_arrow != arrow || ptr.prelight != prelight {
            self.set_pointer(|p| { p.in_arrow = arrow; p.prelight = prelight; });
            self.sync_nodes(); self.queue_header_draw();
        }
        let Some(mut press) = ptr.press else { return Ok(false); };
        if self.snapshot().current != Some(press.id) || !self.inner.page_policy.borrow().get(&press.id).is_some_and(|p| p.reorderable) { return Ok(true); }
        let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        if press.dragging || self.widget().drag_check_threshold(clamp(press.start.0), clamp(press.start.1), clamp(pt.0), clamp(pt.1))? {
            press.dragging = true;
            press.position = if self.snapshot().tab_position.horizontal() { pt.0 } else { pt.1 };
            self.set_pointer(|p| p.press = Some(press));
            self.update_drag_scroll(&geom, press.position);
            self.retain(self.widget().queue_allocate());
        }
        Ok(true)
    }

    fn drag_scroll_dir(&self, geom: &NotebookGeometry, pos: i64) -> Option<bool> {
        if geom.scroll_arrows.is_empty() { return None; }
        let hr = geom.boxes.header.border_box(geom.header?).ok()?;
        let snap = self.snapshot();
        let (h, rtl) = (snap.tab_position.horizontal(), self.header_rtl(&snap));
        let off = pos - along_origin(h, hr);
        let t = i64::from(NOTEBOOK_SCROLL_THRESHOLD);
        if off > i64::from(along_rect(h, hr)) - t { Some(!rtl) } else if off < t { Some(rtl) } else { None }
    }

    fn update_drag_scroll(&self, geom: &NotebookGeometry, pos: i64) {
        if self.drag_scroll_dir(geom, pos).is_none() { drop(self.inner.drag_timer.take()); return; }
        if self.inner.drag_timer.borrow().is_some() { return; }
        let Some(timing) = self.widget().timer_event_runtime().ok().flatten().and_then(|r| r.timing_service()).and_then(|s| s.upgrade()) else { return; };
        let weak = self.downgrade();
        let timer = timing.timeout_full(crate::context::DEFAULT_IDLE_PRIORITY, NOTEBOOK_TIMEOUT_REPEAT_MS, move || {
            if let Some(nb) = weak.upgrade() { let r = nb.drag_scroll_tick(); nb.retain(r); }
        });
        self.inner.drag_timer.replace(timer.ok());
    }

    fn drag_scroll_tick(&self) -> Result<(), ToolkitError> {
        let Some(press) = self.inner.pointer.get().press.filter(|p| p.dragging) else { drop(self.inner.drag_timer.take()); return Ok(()); };
        let Some(geom) = self.inner.geometry.borrow().clone() else { return Ok(()); };
        let Some(fwd) = self.drag_scroll_dir(&geom, press.position) else { return Ok(()); };
        let pos = self.drop_position(&geom, press)?;
        self.move_page(press.id, pos as i32)?;
        self.inner.drag_scrolled.set(true);
        let snap = self.snapshot();
        let tabs: Vec<_> = snap.pages.iter().filter(|p| p.content.visible && p.tab.visible).map(|p| p.id).collect();
        let first = self.inner.scroll_origin.get().and_then(|id| tabs.iter().position(|t| *t == id)).unwrap_or(0);
        if let Some(next) = if fwd { (first + 1 < tabs.len()).then_some(first + 1) } else { first.checked_sub(1) } {
            self.inner.scroll_origin.set(Some(tabs[next]));
        }
        self.widget().queue_allocate()?;
        Ok(())
    }

    fn drop_position(&self, geom: &NotebookGeometry, press: TabPress) -> Result<usize, ToolkitError> {
        let snap = self.snapshot();
        let (rtl, h) = (self.header_rtl(&snap), snap.tab_position.horizontal());
        let target = geom.tabs.iter().filter(|t| t.id != press.id).find(|t| {
            let mid = along_origin(h, t.slot) + i64::from(along_rect(h, t.slot) / 2);
            if rtl { press.position > mid } else { press.position < mid }
        }).map(|t| t.id);
        let dragged = self.index(&snap, press.id)?;
        Ok(match target { Some(t) => { let ti = self.index(&snap, t)?; if dragged < ti { ti - 1 } else { ti } } None => snap.pages.len() - 1 })
    }

    fn stop_reorder(&self) -> Result<(), ToolkitError> {
        let Some(press) = self.inner.pointer.get().press else { return Ok(()); };
        self.set_pointer(|p| p.press = None);
        drop(self.inner.drag_timer.take());
        let scrolled = self.inner.drag_scrolled.replace(false);
        if !press.dragging { return Ok(()); }
        if let Some(geom) = self.inner.geometry.borrow().clone() {
            let pos = self.drop_position(&geom, press)?;
            self.move_page(press.id, pos as i32)?;
        }
        let index = self.index(&self.snapshot(), press.id)?;
        if scrolled || index != press.index { self.finish_reorder(press.id, press.index, index)?; }
        self.widget().queue_resize()?;
        Ok(())
    }

    fn button_release(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if event.get_event_type() != GdkEventType::ButtonRelease { return Ok(false); }
        let (btn, ptr) = (event.get_button().unwrap_or(0), self.inner.pointer.get());
        if btn == 1 && ptr.press.is_some() { self.stop_reorder()?; }
        if ptr.button == Some(btn) { self.stop_scrolling(); return Ok(true); }
        Ok(false)
    }

    fn leave(&self) {
        let ptr = self.inner.pointer.get();
        if ptr.in_arrow.is_some() || ptr.prelight.is_some() {
            self.set_pointer(|p| { p.in_arrow = None; p.prelight = None; });
            self.sync_nodes(); self.queue_header_draw();
        }
    }

    fn key_press(&self, event: &GdkEvent) -> Result<Option<bool>, ToolkitError> {
        use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_SHIFT};
        let Some(name) = event.get_keyval().and_then(crate::keysym::keyval_name) else { return Ok(None); };
        let mods = event.get_state().unwrap_or(0) & (ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT);
        let key = name.strip_prefix("KP_").unwrap_or(&name);
        let h = self.snapshot().tab_position.horizontal();
        let (action, sig) = match (key, mods) {
            ("space" | "Space", 0) => (Some(NotebookAction::SelectPage { move_focus: false }), true),
            ("Home", 0) => (Some(NotebookAction::FocusTab { last: false }), true),
            ("End", 0) => (Some(NotebookAction::FocusTab { last: true }), true),
            ("Page_Up", m) if m == ACCEL_CONTROL || m == ACCEL_CONTROL | ACCEL_ALT => (Some(NotebookAction::ChangeCurrentPage(-1)), true),
            ("Page_Down", m) if m == ACCEL_CONTROL || m == ACCEL_CONTROL | ACCEL_ALT => (Some(NotebookAction::ChangeCurrentPage(1)), true),
            ("Up" | "Down" | "Left" | "Right", ACCEL_CONTROL) => (Some(NotebookAction::MoveFocusOut(match key {
                "Up" => WidgetFocusDirection::Up, "Down" => WidgetFocusDirection::Down,
                "Left" => WidgetFocusDirection::Left, _ => WidgetFocusDirection::Right,
            })), false),
            ("Tab", ACCEL_CONTROL) => (Some(NotebookAction::MoveFocusOut(WidgetFocusDirection::TabForward)), false),
            ("Tab" | "ISO_Left_Tab", m) if m == ACCEL_CONTROL | ACCEL_SHIFT => (Some(NotebookAction::MoveFocusOut(WidgetFocusDirection::TabBackward)), false),
            ("Up" | "Left", ACCEL_ALT) => (((key == "Left") == h).then_some(NotebookAction::ReorderTab { forward: false, to_end: false }), true),
            ("Down" | "Right", ACCEL_ALT) => (((key == "Right") == h).then_some(NotebookAction::ReorderTab { forward: true, to_end: false }), true),
            ("Home", ACCEL_ALT) => (Some(NotebookAction::ReorderTab { forward: false, to_end: true }), true),
            ("End", ACCEL_ALT) => (Some(NotebookAction::ReorderTab { forward: true, to_end: true }), true),
            _ => return Ok(None),
        };
        let Some(action) = action else { return Ok(Some(false)); };
        Ok(Some(self.activate_action(action)? || !sig))
    }

    fn paint(&self, draw: &crate::widget::WidgetDraw) -> Result<(), ToolkitError> {
        let Some(geom) = self.inner.geometry.borrow().clone() else { return Ok(()); };
        let Some(vis) = draw.context.clip.intersection(geom.bounds) else { return Ok(()); };
        let w = self.widget();
        let (boxes, nodes, snap) = (&geom.boxes, &self.inner.nodes, self.snapshot());
        let pos = snap.tab_position.effective(w.direction());
        let scale = draw.context.device_scale();
        let fx = crate::effects::current_effect_settings();
        let corners_on = fx.effective_corners().enabled;
        let gradients_on = fx.effective_gradients().needs_gradient_pass();
        let theme = crate::theme::current_theme();
        let dark = theme.variant.is_dark();

        let stack_computed = nodes.stack.capture().map_err(debug_rejected)?.computed();
        let page_bg = {
            let c = stack_computed.background.convert(crate::color::RgbProfile::Srgb).color.to_pixel();
            if c.alpha > 0 { c } else { theme.palette.surfaces.card.0 }
        };
        let border_col = {
            let c = stack_computed.border.convert(crate::color::RgbProfile::Srgb).color.to_pixel();
            if c.alpha > 0 { c } else { theme.palette.borders.default.0 }
        };
        let accent_col = if dark {
            theme.resolved_accent.hover.0
        } else {
            theme.resolved_accent.base.0
        };
        let s = crate::frame::snap_thickness(1.0, scale);
        let tab_r = if corners_on { NOTEBOOK_TAB_RADIUS_PX } else { 0.0 };
        let page_r = if corners_on { NOTEBOOK_PAGE_RADIUS_PX } else { 0.0 };
        let tab_radii = match pos {
            NotebookTabPosition::Top => [tab_r, tab_r, 0.0, 0.0],
            NotebookTabPosition::Bottom => [0.0, 0.0, tab_r, tab_r],
            NotebookTabPosition::Left => [tab_r, 0.0, 0.0, tab_r],
            NotebookTabPosition::Right => [0.0, tab_r, tab_r, 0.0],
        };

        let selected_tab = geom.tabs.iter().find(|t| t.selected);
        let tab_bw = if snap.show_border { s } else { 0.0 };
        let tab_bc = if snap.show_border { border_col } else { crate::surface::RgbaPixel::TRANSPARENT };

        // 1. Page container (pure GPU SDF RoundedBox; skipped completely when only header is damaged).
        // Any corner directly beneath a flush tab stays square so tab and page borders close cleanly.
        let stack_rect = boxes.stack.border_box(geom.stack)?;
        if vis.intersection(stack_rect).is_some() {
            let mut page_radii = [page_r; 4];
            for t in &geom.tabs {
                match pos {
                    NotebookTabPosition::Top => {
                        if t.slot.x() <= stack_rect.x() + 1 { page_radii[0] = 0.0; }
                        if t.slot.right() >= stack_rect.right() - 1 { page_radii[1] = 0.0; }
                    }
                    NotebookTabPosition::Bottom => {
                        if t.slot.x() <= stack_rect.x() + 1 { page_radii[3] = 0.0; }
                        if t.slot.right() >= stack_rect.right() - 1 { page_radii[2] = 0.0; }
                    }
                    NotebookTabPosition::Left => {
                        if t.slot.y() <= stack_rect.y() + 1 { page_radii[0] = 0.0; }
                        if t.slot.bottom() >= stack_rect.bottom() - 1 { page_radii[3] = 0.0; }
                    }
                    NotebookTabPosition::Right => {
                        if t.slot.y() <= stack_rect.y() + 1 { page_radii[1] = 0.0; }
                        if t.slot.bottom() >= stack_rect.bottom() - 1 { page_radii[2] = 0.0; }
                    }
                }
            }
            let _ = draw.context.fill_rounded_box_radii(stack_rect, page_radii, page_bg, tab_bw, tab_bc).map_err(debug_rejected)?;
        }

        // 2. Selected raised tab (open inner edge merged seamlessly into the page + slim outer accent rim).
        // Painted before inactive tabs so neighboring inactive tabs can curve smoothly with 3 px outer
        // corners into the selected tab's paper surface along the page seam.
        let focus = w.has_visible_focus()?;
        if let Some(sel) = selected_tab {
            let sel_clip = extend_inner_edge(sel.slot, pos, 1);
            let sel_ext = extend_inner_edge(sel.slot, pos, 8);
            if let Some(tab_vis) = vis.intersection(sel_clip) {
                let mut tab_ctx = draw.context.clone();
                tab_ctx.clip = tab_vis;
                let _ = tab_ctx.fill_rounded_box_radii(sel_ext, tab_radii, page_bg, tab_bw, tab_bc).map_err(debug_rejected)?;
                let extra_join = s.ceil() as u32;
                if extra_join > 1 && sel.slot.width() > 2 && sel.slot.height() > 2 {
                    let bridge = match pos {
                        NotebookTabPosition::Top => PixelRect::new(sel.slot.x() + 1, sel.slot.bottom(), sel.slot.width() - 2, extra_join),
                        NotebookTabPosition::Bottom => PixelRect::new(sel.slot.x() + 1, sel.slot.y() - i64::from(extra_join), sel.slot.width() - 2, extra_join),
                        NotebookTabPosition::Left => PixelRect::new(sel.slot.right(), sel.slot.y() + 1, extra_join, sel.slot.height() - 2),
                        NotebookTabPosition::Right => PixelRect::new(sel.slot.x() - i64::from(extra_join), sel.slot.y() + 1, extra_join, sel.slot.height() - 2),
                    };
                    if let Ok(br) = bridge {
                        let _ = draw.context.fill_rounded_box_radii(br, [0.0; 4], page_bg, 0.0, crate::surface::RgbaPixel::TRANSPARENT).map_err(debug_rejected)?;
                    }
                }
                let accent_s = crate::frame::snap_thickness(NOTEBOOK_ACCENT_RIM_PX, scale);
                let accent_h = (tab_r.ceil() as u32).max(accent_s.ceil() as u32);
                let accent_band = match pos {
                    NotebookTabPosition::Top => PixelRect::new(sel.slot.x(), sel.slot.y(), sel.slot.width(), accent_h.min(sel.slot.height())),
                    NotebookTabPosition::Bottom => {
                        let h = accent_h.min(sel.slot.height());
                        PixelRect::new(sel.slot.x(), sel.slot.bottom() - i64::from(h), sel.slot.width(), h)
                    }
                    NotebookTabPosition::Left => PixelRect::new(sel.slot.x(), sel.slot.y(), accent_h.min(sel.slot.width()), sel.slot.height()),
                    NotebookTabPosition::Right => {
                        let w = accent_h.min(sel.slot.width());
                        PixelRect::new(sel.slot.right() - i64::from(w), sel.slot.y(), w, sel.slot.height())
                    }
                };
                if let Some(ac_vis) = accent_band.ok().and_then(|r| vis.intersection(r)) {
                    let mut ac_ctx = draw.context.clone();
                    ac_ctx.clip = ac_vis;
                    let _ = ac_ctx.fill_rounded_box_radii(
                        sel_ext, tab_radii, crate::surface::RgbaPixel::TRANSPARENT, accent_s, accent_col,
                    ).map_err(debug_rejected)?;
                }
                if focus {
                    let fx0 = (sel.label.x() - 3).max(sel.slot.x() + 2);
                    let fy0 = (sel.label.y() - 2).max(sel.slot.y() + 3);
                    let fx1 = (sel.label.right() + 3).min(sel.slot.right() - 2);
                    let fy1 = (sel.label.bottom() + 2).min(sel.slot.bottom() - 2);
                    if fx1 > fx0 && fy1 > fy0
                        && let Ok(fr) = PixelRect::new(fx0, fy0, (fx1 - fx0) as u32, (fy1 - fy0) as u32)
                    {
                        let fr_r = if corners_on { 3.0 } else { 0.0 };
                        let _ = draw.context.fill_rounded_box_radii(
                            fr, [fr_r; 4], crate::surface::RgbaPixel::TRANSPARENT,
                            s, theme.palette.borders.focus_ring.0,
                        ).map_err(debug_rejected)?;
                    }
                }
            }
        }

        // 3. Inactive tabs (recessed 3 px on the outer edge, sharing 1 px dividers, with 3 px
        // rounded outer corners where an inactive tab joins the selected tab along the page edge).
        let (inact_top, inact_mid, inact_bot) = if dark {
            (
                crate::surface::RgbaPixel::new(0x34, 0x3C, 0x52, 255),
                crate::surface::RgbaPixel::new(0x2B, 0x32, 0x46, 255),
                crate::surface::RgbaPixel::new(0x23, 0x29, 0x3B, 255),
            )
        } else {
            (
                crate::surface::RgbaPixel::new(0xEF, 0xF2, 0xF7, 255),
                crate::surface::RgbaPixel::new(0xE6, 0xEA, 0xF1, 255),
                crate::surface::RgbaPixel::new(0xDA, 0xE0, 0xEA, 255),
            )
        };
        let hover_tint = theme.resolved_accent.soft_hover.0;
        let ptr_prelight = self.inner.pointer.get().prelight;
        let corner_patch = (tab_r.ceil() as u32).saturating_add(1);

        for t in geom.tabs.iter().filter(|t| !t.selected) {
            let mut rect = extend_inner_edge(recess_outer_edge(t.slot, pos, NOTEBOOK_INACTIVE_TAB_RECESS_PX), pos, 1);
            let touches_sel_before = selected_tab.is_some_and(|sel| match pos {
                NotebookTabPosition::Top | NotebookTabPosition::Bottom => sel.slot.right() == t.slot.x(),
                NotebookTabPosition::Left | NotebookTabPosition::Right => sel.slot.bottom() == t.slot.y(),
            });
            let touches_sel_after = selected_tab.is_some_and(|sel| match pos {
                NotebookTabPosition::Top | NotebookTabPosition::Bottom => t.slot.right() == sel.slot.x(),
                NotebookTabPosition::Left | NotebookTabPosition::Right => t.slot.bottom() == sel.slot.y(),
            });
            let touches_prev = geom.tabs.iter().any(|o| match pos {
                NotebookTabPosition::Top | NotebookTabPosition::Bottom => o.slot.right() == t.slot.x(),
                NotebookTabPosition::Left | NotebookTabPosition::Right => o.slot.bottom() == t.slot.y(),
            });
            if touches_prev {
                rect = match pos {
                    NotebookTabPosition::Top | NotebookTabPosition::Bottom => {
                        PixelRect::new(rect.x() - 1, rect.y(), rect.width() + 1, rect.height()).unwrap_or(rect)
                    }
                    NotebookTabPosition::Left | NotebookTabPosition::Right => {
                        PixelRect::new(rect.x(), rect.y() - 1, rect.width(), rect.height() + 1).unwrap_or(rect)
                    }
                };
            }
            if touches_sel_after {
                rect = match pos {
                    NotebookTabPosition::Top | NotebookTabPosition::Bottom => {
                        PixelRect::new(rect.x(), rect.y(), rect.width() + 1, rect.height()).unwrap_or(rect)
                    }
                    NotebookTabPosition::Left | NotebookTabPosition::Right => {
                        PixelRect::new(rect.x(), rect.y(), rect.width(), rect.height() + 1).unwrap_or(rect)
                    }
                };
            }
            let Some(tab_vis) = vis.intersection(rect) else { continue; };
            let mut radii = tab_radii;
            if corners_on {
                if touches_sel_before {
                    match pos {
                        NotebookTabPosition::Top => radii[3] = tab_r,
                        NotebookTabPosition::Bottom => radii[0] = tab_r,
                        NotebookTabPosition::Left => radii[1] = tab_r,
                        NotebookTabPosition::Right => radii[0] = tab_r,
                    }
                    let patch = match pos {
                        NotebookTabPosition::Top => PixelRect::new(rect.x(), rect.bottom() - i64::from(corner_patch), corner_patch, corner_patch),
                        NotebookTabPosition::Bottom => PixelRect::new(rect.x(), rect.y(), corner_patch, corner_patch),
                        NotebookTabPosition::Left => PixelRect::new(rect.right() - i64::from(corner_patch), rect.y(), corner_patch, corner_patch),
                        NotebookTabPosition::Right => PixelRect::new(rect.x(), rect.y(), corner_patch, corner_patch),
                    };
                    if let Ok(pr) = patch {
                        let _ = draw.context.fill_rounded_box_radii(pr, [0.0; 4], page_bg, 0.0, crate::surface::RgbaPixel::TRANSPARENT).map_err(debug_rejected)?;
                    }
                }
                if touches_sel_after {
                    match pos {
                        NotebookTabPosition::Top => radii[2] = tab_r,
                        NotebookTabPosition::Bottom => radii[1] = tab_r,
                        NotebookTabPosition::Left => radii[2] = tab_r,
                        NotebookTabPosition::Right => radii[3] = tab_r,
                    }
                    let patch = match pos {
                        NotebookTabPosition::Top => PixelRect::new(rect.right() - i64::from(corner_patch), rect.bottom() - i64::from(corner_patch), corner_patch, corner_patch),
                        NotebookTabPosition::Bottom => PixelRect::new(rect.right() - i64::from(corner_patch), rect.y(), corner_patch, corner_patch),
                        NotebookTabPosition::Left => PixelRect::new(rect.right() - i64::from(corner_patch), rect.bottom() - i64::from(corner_patch), corner_patch, corner_patch),
                        NotebookTabPosition::Right => PixelRect::new(rect.x(), rect.bottom() - i64::from(corner_patch), corner_patch, corner_patch),
                    };
                    if let Ok(pr) = patch {
                        let _ = draw.context.fill_rounded_box_radii(pr, [0.0; 4], page_bg, 0.0, crate::surface::RgbaPixel::TRANSPARENT).map_err(debug_rejected)?;
                    }
                }
            }
            let hovered = ptr_prelight == Some(t.id);
            let (top, mid, bot) = if hovered {
                (
                    crate::frame::blend_rgba(inact_top, hover_tint, 0.45),
                    crate::frame::blend_rgba(inact_mid, hover_tint, 0.45),
                    crate::frame::blend_rgba(inact_bot, hover_tint, 0.35),
                )
            } else {
                (inact_top, inact_mid, inact_bot)
            };
            let mut tab_ctx = draw.context.clone();
            tab_ctx.clip = tab_vis;
            if gradients_on {
                let _ = tab_ctx.fill_rounded_vertical_gradient(
                    rect, radii, top, mid, bot, rect.y() as f64, rect.bottom() as f64, 0.5,
                ).map_err(debug_rejected)?;
                if tab_bw > 0.0 {
                    let _ = tab_ctx.fill_rounded_box_radii(
                        rect, radii, crate::surface::RgbaPixel::TRANSPARENT, tab_bw, tab_bc,
                    ).map_err(debug_rejected)?;
                }
            } else {
                let _ = tab_ctx.fill_rounded_box_radii(
                    rect, radii, mid, tab_bw, tab_bc,
                ).map_err(debug_rejected)?;
            }
        }

        // 4. Scroll arrows when tabs overflow (pure GPU hover box + cached shared chevron texture).
        if !geom.scroll_arrows.is_empty() {
            let ptr = self.inner.pointer.get();
            let rtl = self.header_rtl(&snap);
            let active_col = theme.palette.text.primary.0;
            let disabled_col = theme.palette.text.disabled.0;
            for a in &geom.scroll_arrows {
                let i = a.arrow.index();
                let ab = boxes.arrow_boxes[i];
                let rect = ab.border_box(a.bounds)?;
                let Some(area) = vis.intersection(rect) else { continue; };
                let enabled = snap.step_exists(a.arrow.forward(rtl));
                if enabled && ptr.in_arrow == Some(a.arrow) {
                    let bg = if ptr.click_arrow == Some(a.arrow) {
                        theme.resolved_accent.soft.0
                    } else {
                        hover_tint
                    };
                    let mut local = draw.context.clone();
                    local.clip = area;
                    let r = if corners_on { 4.0 } else { 0.0 };
                    let _ = local.fill_rounded_box_radii(
                        rect, [r; 4], bg, 0.0, crate::surface::RgbaPixel::TRANSPARENT,
                    ).map_err(debug_rejected)?;
                }
                let arrow_rect = ab.content_box(a.bounds)?;
                if !arrow_rect.is_empty() && vis.intersection(arrow_rect).is_some() {
                    let dir = match (snap.tab_position.horizontal(), a.arrow.points_left()) {
                        (true, true) => 0u8,
                        (true, false) => 1u8,
                        (false, true) => 2u8,
                        (false, false) => 3u8,
                    };
                    let col = if enabled { active_col } else { disabled_col };
                    if let Ok(dims) = PixelDimensions::new(arrow_rect.width(), arrow_rect.height())
                        && let Ok(pixels) = cached_notebook_arrow_pixels(dims, scale, dir, col)
                    {
                        let mut img = crate::image::ImageSnapshot::from_pixels(pixels);
                        img.logical_dimensions = Some(dims);
                        let _ = draw.context.paint_image(&img, arrow_rect).map_err(debug_rejected)?;
                    }
                }
            }
        }
        Ok(())
    }
}

fn recess_outer_edge(r: PixelRect, pos: NotebookTabPosition, px: u32) -> PixelRect {
    let d = px.min(match pos {
        NotebookTabPosition::Top | NotebookTabPosition::Bottom => r.height().saturating_sub(1),
        NotebookTabPosition::Left | NotebookTabPosition::Right => r.width().saturating_sub(1),
    });
    match pos {
        NotebookTabPosition::Top => PixelRect::new(r.x(), r.y() + i64::from(d), r.width(), r.height() - d).unwrap_or(r),
        NotebookTabPosition::Bottom => PixelRect::new(r.x(), r.y(), r.width(), r.height() - d).unwrap_or(r),
        NotebookTabPosition::Left => PixelRect::new(r.x() + i64::from(d), r.y(), r.width() - d, r.height()).unwrap_or(r),
        NotebookTabPosition::Right => PixelRect::new(r.x(), r.y(), r.width() - d, r.height()).unwrap_or(r),
    }
}

fn extend_inner_edge(r: PixelRect, pos: NotebookTabPosition, px: u32) -> PixelRect {
    match pos {
        NotebookTabPosition::Top => PixelRect::new(r.x(), r.y(), r.width(), r.height() + px).unwrap_or(r),
        NotebookTabPosition::Bottom => PixelRect::new(r.x(), r.y() - i64::from(px), r.width(), r.height() + px).unwrap_or(r),
        NotebookTabPosition::Left => PixelRect::new(r.x(), r.y(), r.width() + px, r.height()).unwrap_or(r),
        NotebookTabPosition::Right => PixelRect::new(r.x() - i64::from(px), r.y(), r.width() + px, r.height()).unwrap_or(r),
    }
}

fn rejected(e: impl fmt::Display) -> ToolkitError { ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("notebook: provider rejected: {:?}", e.to_string())) }
fn debug_rejected(e: impl fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("notebook: provider rejected: {:?}", format!("{e:?}"))) }
fn overflow_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "notebook: arithmetic overflow") }
fn clamp_pos(pos: i32, last: usize) -> usize { usize::try_from(pos).map_or(last, |p| p.min(last)) }
fn within(focus: &WidgetState, w: &WidgetState) -> Result<bool, WidgetError> { Ok(focus.shares_state_with(w) || focus.is_ancestor(w)?) }
fn along(h: bool, (w, ht): (u32, u32)) -> u32 { if h { w } else { ht } }
fn along_rect(h: bool, r: PixelRect) -> u32 { along(h, (r.width(), r.height())) }
fn along_origin(h: bool, r: PixelRect) -> i64 { if h { r.x() } else { r.y() } }
fn contains(r: PixelRect, x: i64, y: i64) -> bool { x >= r.x() && x < r.right() && y >= r.y() && y < r.bottom() }
fn pixels(v: i32) -> Result<u32, ToolkitError> { u32::try_from(v).map_err(|_| overflow_err()) }
fn add_extent(l: u32, r: u32) -> Result<u32, ToolkitError> { l.checked_add(r).filter(|&e| e <= MAX_PIXEL_COUNT).ok_or_else(overflow_err) }
fn extent_sum(vs: impl IntoIterator<Item = u32>) -> Result<u32, ToolkitError> { vs.into_iter().try_fold(0, add_extent) }
fn add_coord(o: i64, d: u32) -> Result<i64, ToolkitError> { o.checked_add(i64::from(d)).ok_or_else(overflow_err) }

fn strip_origin(s: PixelRect, h: bool, off: i64) -> Result<PixelRect, ToolkitError> {
    let st = along_origin(h, s).checked_add(off).ok_or_else(overflow_err)?;
    Ok(if h { PixelRect::new(st, s.y(), s.width(), s.height())? } else { PixelRect::new(s.x(), st, s.width(), s.height())? })
}

fn span(r: PixelRect, h: bool, off: u32, ext: u32) -> Result<PixelRect, ToolkitError> {
    Ok(if h { PixelRect::new(add_coord(r.x(), off)?, r.y(), ext, r.height())? } else { PixelRect::new(r.x(), add_coord(r.y(), off)?, r.width(), ext)? })
}

fn gdk_rect(b: PixelRect) -> Result<GdkRectangle, ToolkitError> {
    let c = |v: i64| i32::try_from(v).map_err(|_| overflow_err());
    Ok(GdkRectangle { x: c(b.x())?, y: c(b.y())?, width: c(i64::from(b.width()))?, height: c(i64::from(b.height()))? })
}

fn child_pref(w: &WidgetState, axis: WidgetLayoutAxis, for_size: Option<u32>) -> Result<RequestedSize, ToolkitError> {
    let sz = w.preferred_axis(axis, for_size.and_then(|s| i32::try_from(s).ok()).unwrap_or(-1)).map_err(rejected)?;
    let min = pixels(sz.minimum.max(0))?;
    Ok(RequestedSize::new(min, pixels(sz.natural.max(0))?.max(min))?)
}

fn gadget_node(w: &WidgetState, name: &str, parent: &StyleContext) -> Result<StyleContext, ToolkitError> {
    let ctx = StyleContext::new(w, name, None, &[], crate::css::CssState::default()).map_err(rejected)?;
    ctx.set_suppress_owner_redraw(true);
    ctx.set_parent(Some(parent)).map_err(rejected)?;
    Ok(ctx)
}

fn path_state(w: &WidgetState) -> WidgetPathState { WidgetPathState::from_bits(w.get_state_flags().bits()).unwrap_or_default() }
fn with_flag(base: WidgetPathState, flag: WidgetPathState, set: bool) -> WidgetPathState {
    WidgetPathState::from_bits(if set { base.bits() | flag.bits() } else { base.bits() & !flag.bits() }).unwrap_or(base)
}
fn gadget_base(w: &WidgetState) -> WidgetPathState {
    [WidgetPathState::PRELIGHT, WidgetPathState::ACTIVE, WidgetPathState::FOCUSED, WidgetPathState::CHECKED, WidgetPathState::SELECTED]
        .into_iter().fold(path_state(w), |s, f| with_flag(s, f, false))
}

fn run_native<T>(win: &GdkWindow, req: impl std::future::Future<Output = Result<T, GdkWindowError>>) -> Result<T, ToolkitError> {
    Ok(win.native_display().worker().wait_native(req).map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")))??)
}

fn configure_tab_labels(obj: &OwnedWidget) {
    if let Some(label) = obj.downcast_ref::<Label>() {
        if !label.snapshot().wrap && label.ellipsize() == crate::text_layout::TextEllipsizeMode::None {
            let _ = label.set_ellipsize(crate::text_layout::TextEllipsizeMode::End);
        }
    }
    if let Ok(children) = obj.all_children() {
        for child in children {
            configure_tab_labels(&child);
        }
    }
}

fn invalidate_tab_resize(obj: &OwnedWidget) {
    let w = obj.widget_state();
    if !w.is_destroyed() {
        let _ = w.queue_resize();
    }
    if let Ok(children) = obj.all_children() {
        for child in children {
            invalidate_tab_resize(&child);
        }
    }
}

fn fit_tab_extents(admitted: &[(usize, u32, u32, u32, u32, (u32, u32))], h: bool, avail: u32) -> Vec<u32> {
    let n = admitted.len();
    if n == 0 { return Vec::new(); }
    let nats: Vec<u32> = admitted.iter().map(|&(_, tw, th, ..)| along(h, (tw, th))).collect();
    let mins: Vec<u32> = admitted.iter().map(|&(_, _, _, mw, mh, _)| along(h, (mw, mh))).collect();
    let min_sum: u64 = mins.iter().map(|&v| u64::from(v)).sum();
    if min_sum >= u64::from(avail) {
        if min_sum == 0 { return vec![0; n]; }
        let mut exts: Vec<u32> = mins.iter().map(|&m| ((u64::from(m) * u64::from(avail)) / min_sum) as u32).collect();
        let used: u32 = exts.iter().sum();
        for i in 0..(avail.saturating_sub(used) as usize).min(n) { exts[i] += 1; }
        return exts;
    }
    let mut exts = mins;
    let mut rem = avail - min_sum as u32;
    while rem > 0 {
        let Some(floor) = (0..n).filter(|&i| exts[i] < nats[i]).map(|i| exts[i]).min() else { break };
        let lowest: Vec<usize> = (0..n).filter(|&i| exts[i] < nats[i] && exts[i] == floor).collect();
        let next_cap = (0..n)
            .filter(|&i| exts[i] < nats[i])
            .map(|i| if exts[i] > floor { exts[i] } else { nats[i] })
            .min()
            .unwrap_or(floor);
        let step = next_cap.saturating_sub(floor).min(rem / lowest.len() as u32);
        if step > 0 {
            for &i in &lowest { exts[i] += step; }
            rem -= step * lowest.len() as u32;
        } else {
            for &i in lowest.iter().take(rem as usize) { exts[i] += 1; }
            rem = 0;
        }
    }
    exts
}

fn adopt_tab_style(label: &WidgetState, tab: &StyleContext) -> Result<(), ToolkitError> {
    if label.is_destroyed() { return Ok(()); }
    let style = label.get_style_context().map_err(rejected)?;
    if style.get_parent().map(|p| p.id()) != Some(tab.id()) {
        style.capture().map_err(rejected)?;
        style.set_parent(Some(tab)).map_err(rejected)?;
        let _ = label.queue_resize();
    }
    Ok(())
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { ((px - ax) * dx + (py - ay) * dy) / len2 } else { 0.0 }.clamp(0.0, 1.0);
    let (cx, cy) = (ax + dx * t, ay + dy * t);
    ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt()
}

fn cached_notebook_arrow_pixels(
    logical: PixelDimensions,
    scale: crate::scaling::ScaleFactor,
    dir: u8,
    color: crate::surface::RgbaPixel,
) -> Result<Arc<crate::image::ImagePixels>, ToolkitError> {
    let sf = f64::from(scale.numerator()) / f64::from(scale.denominator().max(1));
    let pw = ((f64::from(logical.width()) * sf).round() as u32).max(1);
    let ph = ((f64::from(logical.height()) * sf).round() as u32).max(1);
    let key = (pw, ph, dir, [color.red, color.green, color.blue, color.alpha]);
    thread_local! {
        static ARROW_CACHE: RefCell<HashMap<(u32, u32, u8, [u8; 4]), Arc<crate::image::ImagePixels>>> = RefCell::new(HashMap::new());
    }
    if let Some(hit) = ARROW_CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return Ok(hit);
    }
    let dims = PixelDimensions::new(pw, ph).map_err(debug_rejected)?;
    let (cx, cy) = (pw as f32 * 0.5, ph as f32 * 0.5);
    let arm = (pw.min(ph) as f32 * 0.24).max(2.0);
    let half_stroke = (sf as f32 * 0.8).max(0.75);
    let (p0, p1, p2) = match dir {
        0 => ((cx + arm * 0.55, cy - arm), (cx - arm * 0.55, cy), (cx + arm * 0.55, cy + arm)),
        1 => ((cx - arm * 0.55, cy - arm), (cx + arm * 0.55, cy), (cx - arm * 0.55, cy + arm)),
        2 => ((cx - arm, cy + arm * 0.55), (cx, cy - arm * 0.55), (cx + arm, cy + arm * 0.55)),
        _ => ((cx - arm, cy - arm * 0.55), (cx, cy + arm * 0.55), (cx + arm, cy - arm * 0.55)),
    };
    let mut pixels = vec![crate::surface::RgbaPixel::TRANSPARENT; (pw as usize) * (ph as usize)];
    for y in 0..ph {
        let fy = y as f32 + 0.5;
        for x in 0..pw {
            let fx = x as f32 + 0.5;
            let d = dist_to_segment(fx, fy, p0.0, p0.1, p1.0, p1.1)
                .min(dist_to_segment(fx, fy, p1.0, p1.1, p2.0, p2.1));
            let cov = (half_stroke + 0.6 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = (f32::from(color.alpha) * cov).round().clamp(0.0, 255.0) as u8;
                pixels[(y as usize) * (pw as usize) + (x as usize)] =
                    crate::surface::RgbaPixel::new(color.red, color.green, color.blue, a);
            }
        }
    }
    let surf = crate::surface::CpuSurface::from_pixels(dims, pixels).map_err(debug_rejected)?;
    let img = Arc::new(crate::image::ImagePixels::new(surf, crate::color::RgbProfile::Srgb));
    ARROW_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= 32 { map.clear(); }
        map.insert(key, img.clone());
    });
    Ok(img)
}

fn default_event(e: &crate::widget::WidgetEvent) -> bool {
    !e.widget.is_destroyed() && e.widget.dispatch_event_controllers(&e.event, crate::event_controller::PropagationPhase::Bubble)
}

struct NotebookWidgetClass(Weak<Inner>);
impl NotebookWidgetClass {
    fn owner(&self) -> Option<Notebook> { self.0.upgrade().map(|inner| Notebook { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(o) = self.owner() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        match o.measure_class(axis, for_size) {
            Ok(s) => WidgetAxisSize { minimum: s.minimum() as i32, natural: s.natural() as i32 },
            Err(e) => { o.retain::<ToolkitError>(Err(e)); WidgetAxisSize { minimum: 0, natural: 0 } }
        }
    }
    fn handled(&self, res: Option<Result<bool, ToolkitError>>) -> bool {
        match (res, self.owner()) { (Some(Ok(h)), _) => h, (Some(Err(e)), Some(o)) => { o.retain::<ToolkitError>(Err(e)); true } _ => false }
    }
}

impl WidgetClass for NotebookWidgetClass {
    fn focus(&self, req: &crate::widget::WidgetFocusRequest) -> Result<bool, WidgetError> { Ok(self.owner().is_some_and(|o| o.focus(req.direction).unwrap_or(false))) }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> { w.realize_default()?; match self.owner() { Some(o) => o.realize_event_window(), None => Ok(()) } }
    fn map<'a>(&'a self, w: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = w.map_container_default().await?;
            if let Some(o) = self.owner() {
                if let Some(win) = o.inner.event_window.borrow().clone().filter(|_| o.event_window_rect().is_some()) {
                    win.show_unraised().await?;
                    o.inner.event_window_state.set(Some((o.event_window_rect(), true)));
                }
            }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let mut first = None;
            if let Some(o) = self.owner() {
                o.stop_scrolling();
                if let Some(win) = o.inner.event_window.borrow().clone() {
                    first = Some(win.hide().await?);
                    let prev_rect = o.inner.event_window_state.get().and_then(|(r, _)| r);
                    o.inner.event_window_state.set(Some((prev_rect, false)));
                }
            }
            Ok(first.or(w.unmap_container_default().await?))
        })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let mut first = None;
            if let Some(o) = self.owner() {
                o.inner.event_window_state.set(None);
                if let Some(win) = o.inner.event_window.take() {
                    if w.owns_registered_window(&win) { w.unregister_window(&win)?; }
                    first = win.destroy().await?;
                }
            }
            Ok(first.or(w.unrealize_default().await?))
        })
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        let Some(o) = self.owner() else { return WidgetRequestMode::ConstantSize; };
        let (mut hfw, mut wfh) = (0, 0);
        for b in o.snapshot().bodies().filter(|b| b.visible) {
            match b.widget.request_mode() { Ok(WidgetRequestMode::HeightForWidth) => hfw += 1, Ok(WidgetRequestMode::WidthForHeight) => wfh += 1, _ => {} }
        }
        if hfw == 0 && wfh == 0 { WidgetRequestMode::ConstantSize } else if wfh > hfw { WidgetRequestMode::WidthForHeight } else { WidgetRequestMode::HeightForWidth }
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size) }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?; w.set_clip(alloc)?;
        match self.owner() { Some(o) => o.allocate_class(alloc).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)))), None => Ok(()) }
    }
    fn draw(&self, draw: &crate::widget::WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(o) = self.owner() { o.paint(draw).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))?; }
        crate::container::draw_container_children(draw)
    }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Some(o) = self.owner() { o.retain(o.set_direction(w.direction())); }
        let _ = w.queue_resize();
    }
    fn state_flags_changed(&self, change: &crate::widget::WidgetStateFlagsChange) {
        if let Some(o) = self.owner() { if !change.widget.is_sensitive() { o.stop_scrolling(); } o.sync_nodes(); }
    }
    fn grab_notify(&self, _: &WidgetState, was_shadowed: bool) {
        if let Some(o) = self.owner().filter(|_| !was_shadowed) { o.retain(o.stop_reorder()); o.stop_scrolling(); }
    }
    fn button_press_event(&self, e: &crate::widget::WidgetEvent) -> bool { self.handled(self.owner().map(|o| o.button_press(&e.event))) || default_event(e) }
    fn button_release_event(&self, e: &crate::widget::WidgetEvent) -> bool { self.handled(self.owner().map(|o| o.button_release(&e.event))) || default_event(e) }
    fn motion_notify_event(&self, e: &crate::widget::WidgetEvent) -> bool { self.handled(self.owner().map(|o| o.motion(&e.event))) || default_event(e) }
    fn leave_notify_event(&self, e: &crate::widget::WidgetEvent) -> bool { if let Some(o) = self.owner() { o.leave(); } default_event(e) }
    fn key_press_event(&self, e: &crate::widget::WidgetEvent) -> bool {
        match self.owner().and_then(|o| o.key_press(&e.event).transpose()) {
            Some(r) => self.handled(Some(r)),
            None => !e.widget.is_destroyed() && e.widget.key_event_default(e),
        }
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    use crate::gdk_desktop::{GdkDisplay, GdkScreen};
    use crate::style_context::StyleEnvironment;
    use crate::widget::Label;

    #[test]
    fn tab_gadgets_follow_the_screen_and_the_selected_page() {
        let book = Notebook::new();
        let page = |name: &str| {
            let content = Label::new(name);
            content.widget().show().unwrap();
            book.append_page(&OwnedWidget::new(content), &OwnedWidget::new(Label::new(name))).unwrap()
        };
        let first = page("one");
        let second = page("two");
        let display = GdkDisplay::new(":99").unwrap();
        let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
        let environment = StyleEnvironment::new();
        book.widget().get_style_context().unwrap().set_screen(Some(&screen), Some(&environment));
        book.gadget_boxes().unwrap();
        let style = |id| book.inner.nodes.pages.borrow().get(&id).unwrap().capture().unwrap().computed();
        let active = style(first);
        let inactive = style(second);
        assert!(inactive.background.to_pixel().red < active.background.to_pixel().red);
        assert!(!inactive.border_radii.is_right_angled());
        assert_ne!(inactive.border_radii.top_left, inactive.border_radii.bottom_left);
        book.set_current_page(1).unwrap();
        assert_eq!(style(second).background, active.background);
        assert_eq!(style(first).background, inactive.background);
    }
}
