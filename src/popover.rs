//! Module: hex_toolkit.popover
//! Purpose: Own anchored popup content, logical placement, tail/shape geometry and dismissal.
//! Architecture: A WidgetBox owns content; the anchor is weak and parent claims connect it to
//! the Window group. Menu models are tracked incrementally as Stack pages with ModelButton rows;
//! PopoverMenu owns named pages and submenu forwarding.

use crate::action::{WidgetActionGroup, WidgetActionState};
use crate::application::{ApplicationMenu, ApplicationMenuAttribute, ApplicationMenuChange, ApplicationMenuEntry, ApplicationMenuHideWhen};
use crate::box_layout::BoxOrientation;
use crate::css::{CssComputedStyle, CssInsets};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventType};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::image::{ImageGicon, ImageIconProvider};
use crate::model_button::{ModelButton, ModelButtonRole, ModelButtonValue};
use crate::signal::{HandlerId, Signal};
use crate::stack::{Stack, StackChildId, StackProperty, StackTransitionType};
use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{VectorClipRect, VectorClippedPaintFill, VectorPaint, VectorPaintFill};
use crate::widget::{WeakWidgetState, WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetEvent, WidgetFocusDirection, WidgetNativeClassFuture, WidgetParentLifecycleKind, WidgetParentTransition, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection, WidgetMargins, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::{WeakWindow, Window, WindowDefaultTarget};
use crate::window_group::WindowGroup;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

const POPOVER_MAIN_PAGE: &str = "main";
const POPOVER_SECTION_MARGIN: i16 = 10;
const POPOVER_SEPARATOR_MARGIN: i16 = 3;
const POPOVER_TAIL_GAP_WIDTH: i32 = 24;
const POPOVER_TAIL_HEIGHT: i32 = 12;
const POPOVER_RADIUS_REFERENCE: f64 = 100.0;
const POPOVER_PIXEL_CENTER: f64 = 0.5;
const POPOVER_POSITIONS: [PopoverPosition; 4] = [PopoverPosition::Left, PopoverPosition::Right, PopoverPosition::Top, PopoverPosition::Bottom];
const POPOVER_WINDOW_EVENTS: GdkEventMask = GdkEventMask::EXPOSURE
    .union(GdkEventMask::BUTTON_PRESS)
    .union(GdkEventMask::BUTTON_RELEASE)
    .union(GdkEventMask::BUTTON_MOTION)
    .union(GdkEventMask::ENTER_NOTIFY)
    .union(GdkEventMask::LEAVE_NOTIFY);

fn pop_err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Menu, kind, msg) }
fn style_err(error: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(error)))
}
fn native_err(error: ToolkitError) -> ToolkitError {
    ToolkitError::from(Box::new(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget class: popover: {:?}", Box::new(error)))))
}
fn placement_err(error: ToolkitError) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Menu, ErrorKind::InvalidArgument, format!("popover: placement: {:?}", Box::new(error)))
}
fn invalid_geom<E>(_: E) -> ToolkitError { pop_err(ErrorKind::InvalidGeometry, "popover: invalid geometry") }
fn publish_parent(t: WidgetParentTransition) -> Result<(), ToolkitError> { t.publish_now().map_err(|e| ToolkitError::from(e.into_widget_error())) }
fn vertical_position(p: PopoverPosition) -> bool { matches!(p, PopoverPosition::Top | PopoverPosition::Bottom) }
fn opposite_position(p: PopoverPosition) -> PopoverPosition {
    match p { PopoverPosition::Top => PopoverPosition::Bottom, PopoverPosition::Bottom => PopoverPosition::Top, PopoverPosition::Left => PopoverPosition::Right, PopoverPosition::Right => PopoverPosition::Left }
}
fn gtk_clamp(v: i32, low: i32, high: i32) -> i32 { if v > high { high } else if v < low { low } else { v } }

fn make_menu_stack() -> Result<Stack, ToolkitError> {
    let s = Stack::new();
    s.set_axis_homogeneous(WidgetLayoutAxis::Vertical, false)?;
    s.set_transition_type(StackTransitionType::SlideLeftRight)?;
    s.set_interpolate_size(true)?;
    s.widget().show()?;
    Ok(s)
}

// --- Model binding (GtkMenuSectionBox pages inside a Stack) ---

struct ModelWatch(ApplicationMenu, HandlerId);
impl Drop for ModelWatch {
    fn drop(&mut self) { self.0.disconnect_changed(self.1); }
}

struct ModelItem {
    button: ModelButton,
    hidden_when: ApplicationMenuHideWhen,
    submenu: bool,
}

enum ModelNode {
    Row { item: Rc<ModelItem>, child: WidgetBoxChildId, page: Option<(Rc<ModelSection>, StackChildId)> },
    Section { section: Rc<ModelSection>, child: WidgetBoxChildId },
}
impl ModelNode {
    fn child(&self) -> WidgetBoxChildId {
        match self { Self::Row { child, .. } | Self::Section { child, .. } => *child }
    }
}

struct ModelSection {
    outer: WidgetBox,
    item_box: WidgetBox,
    namespace: Option<String>,
    collapsible: bool,
    separator: Option<OwnedWidget>,
    separator_child: Cell<Option<WidgetBoxChildId>>,
    labeled: bool,
    depth: usize,
    iconic: bool,
    page_name: String,
    nodes: RefCell<Vec<ModelNode>>,
    watch: RefCell<Option<ModelWatch>>,
}

impl ModelSection {
    fn new(
        page_name: &str,
        depth: usize,
        iconic: bool,
        separator: Option<(OwnedWidget, bool)>,
        namespace: Option<String>,
    ) -> Result<Rc<Self>, ToolkitError> {
        let (outer, item_box) = (WidgetBox::new(BoxOrientation::Vertical, 0), WidgetBox::new(BoxOrientation::Vertical, 0));
        outer.pack_end(OwnedWidget::new(item_box.clone()), false, false, 0)?;
        item_box.widget().show()?;
        outer.widget().show()?;
        let labeled = separator.as_ref().is_some_and(|(_, l)| *l);
        Ok(Rc::new(Self {
            outer, item_box, namespace, collapsible: depth > 0 || page_name == POPOVER_MAIN_PAGE,
            separator: separator.map(|(w, _)| w), separator_child: Cell::new(None), labeled, depth,
            iconic, page_name: page_name.to_owned(), nodes: RefCell::new(Vec::new()), watch: RefCell::new(None),
        }))
    }

    fn new_page(page_name: &str, namespace: Option<String>) -> Result<Rc<Self>, ToolkitError> {
        let page = Self::new(page_name, 0, false, None, namespace)?;
        let m = POPOVER_SECTION_MARGIN;
        page.outer.widget().set_margins(WidgetMargins { left: m, right: m, top: m, bottom: m });
        Ok(page)
    }

    fn pack_node(&self, child: OwnedWidget) -> Result<WidgetBoxChildId, ToolkitError> {
        if self.iconic { Ok(self.item_box.pack_start(child, true, true, 0)?) } else { Ok(self.item_box.add(child)?) }
    }

    fn collect(&self, items: &mut Vec<Rc<ModelItem>>, pages: &mut Vec<Rc<ModelSection>>) {
        for node in self.nodes.borrow().iter() {
            match node {
                ModelNode::Row { item, page, .. } => {
                    items.push(item.clone());
                    if let Some((sec, _)) = page { pages.push(sec.clone()); sec.collect(items, pages); }
                }
                ModelNode::Section { section, .. } => section.collect(items, pages),
            }
        }
    }

    fn sync_separators(&self, counted: &mut usize) -> Result<(), ToolkitError> {
        let before = *counted;
        let nodes: Vec<_> = self.nodes.borrow().iter().map(|n| match n {
            ModelNode::Row { item, .. } => Err(item.button.widget()),
            ModelNode::Section { section, .. } => Ok(section.clone()),
        }).collect();
        for node in nodes {
            match node { Err(w) => *counted += usize::from(w.is_visible()), Ok(s) => s.sync_separators(counted)? }
        }
        let filled = *counted > before;
        if self.collapsible && self.outer.widget().is_visible() != filled {
            self.outer.widget().set_visible(filled)?;
        }
        let Some(sep) = &self.separator else { return Ok(()); };
        let wanted = (self.labeled || (before > 0 && self.depth <= 1)) && filled;
        let top = if !wanted && (self.depth <= 1 || self.iconic) && before > 0 && filled { POPOVER_SECTION_MARGIN } else { 0 };
        if self.item_box.widget().margin_top() != top { self.item_box.widget().set_margin_top(top); }
        match (wanted, self.separator_child.get()) {
            (true, None) => self.separator_child.set(Some(self.outer.pack_start(sep.clone(), false, false, 0)?)),
            (false, Some(id)) => { self.outer.remove(id)?; self.separator_child.set(None); }
            _ => {}
        }
        Ok(())
    }

    fn retire(&self, stack: Option<&Stack>) -> Result<(), ToolkitError> {
        self.watch.borrow_mut().take();
        for node in std::mem::take(&mut *self.nodes.borrow_mut()) {
            self.retire_node(stack, node)?;
        }
        self.outer.widget().destroy();
        Ok(())
    }

    fn retire_node(&self, stack: Option<&Stack>, node: ModelNode) -> Result<(), ToolkitError> {
        self.item_box.remove(node.child())?;
        match node {
            ModelNode::Row { item, page, .. } => {
                item.button.widget().destroy();
                if let Some((sec, child_id)) = page {
                    sec.retire(stack)?;
                    if let Some(stack) = stack { stack.remove(child_id)?; }
                }
            }
            ModelNode::Section { section, .. } => section.retire(stack)?,
        }
        Ok(())
    }
}

struct ModelBinding {
    model: ApplicationMenu,
    namespace: Option<String>,
    icon_provider: Option<Rc<dyn ImageIconProvider>>,
    stack: RefCell<Option<Stack>>,
    main: RefCell<Option<Rc<ModelSection>>>,
    widget_watches: RefCell<Vec<(WeakWidgetState, HandlerId, HandlerId, HandlerId)>>,
    group_watches: RefCell<Vec<(WidgetActionGroup, HandlerId)>>,
    refreshing_actions: Cell<bool>,
    actions_dirty: Cell<bool>,
    separator_sync: RefCell<Option<crate::context::RuntimeTimer>>,
}

impl Drop for ModelBinding {
    fn drop(&mut self) { self.clear_action_watches(); self.separator_sync.borrow_mut().take(); }
}

impl ModelBinding {
    fn clear_action_watches(&self) {
        for (w, b, p, h) in self.widget_watches.borrow_mut().drain(..) {
            if let Some(w) = w.upgrade() {
                w.disconnect_action_binding_changed(b);
                w.disconnect_parent_lifecycle(WidgetParentLifecycleKind::ParentSet, p);
                w.disconnect_parent_lifecycle(WidgetParentLifecycleKind::HierarchyChanged, h);
            }
        }
        for (g, h) in self.group_watches.borrow_mut().drain(..) { g.disconnect(h); }
    }

    fn collect(&self) -> (Vec<Rc<ModelItem>>, Vec<Rc<ModelSection>>) {
        let (mut items, mut pages) = (Vec::new(), Vec::new());
        if let Some(main) = self.main.borrow().as_ref() {
            pages.push(main.clone());
            main.collect(&mut items, &mut pages);
        }
        (items, pages)
    }
}

// --- Core Popover types ---

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PopoverPosition {
    Left,
    Right,
    #[default]
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PopoverConstraint {
    None,
    #[default]
    Window,
}

#[derive(Clone, Debug)]
pub struct PopoverAllocation {
    pub bounds: PixelRect,
    pub pointing_to: PixelRect,
    pub effective_position: PopoverPosition,
}

struct Anchor {
    identity: OwnerId,
    widget: WeakWidgetState,
    observers: Option<(HandlerId, HandlerId, HandlerId, HandlerId)>,
}

impl Drop for Anchor {
    fn drop(&mut self) {
        if let (Some(w), Some((h, hier, map, alloc))) = (self.widget.upgrade(), self.observers) {
            w.disconnect_changed(h);
            w.disconnect_parent_lifecycle(WidgetParentLifecycleKind::HierarchyChanged, hier);
            w.disconnect_mapping_changed(map);
            w.disconnect_size_allocate(alloc);
        }
    }
}

struct WindowWatch {
    window: WeakWindow,
    relative: Option<WeakWidgetState>,
    set_focus: HandlerId,
    active: HandlerId,
    grab_notify: Option<HandlerId>,
}

impl Drop for WindowWatch {
    fn drop(&mut self) {
        if let Some(w) = self.window.upgrade() {
            w.disconnect_set_focus(self.set_focus);
            w.widget().disconnect_notify(self.active);
        }
        if let (Some(r), Some(h)) = (self.relative.as_ref().and_then(WeakWidgetState::upgrade), self.grab_notify) {
            r.disconnect_grab_notify(h);
        }
    }
}

struct ScrollWatch {
    scrollable: WeakWidgetState,
    adjustments: Vec<(crate::adjustment::Adjustment, HandlerId)>,
}
impl Drop for ScrollWatch {
    fn drop(&mut self) {
        for (adj, h) in self.adjustments.drain(..) { adj.disconnect_value_changed(h); }
    }
}

#[derive(Default)]
struct State {
    relative: Option<Anchor>,
    home: Option<WeakWindow>,
    pointing: Option<GdkRectangle>,
    position: PopoverPosition,
    constraint: PopoverConstraint,
    modal: bool,
    transitions: bool,
    child: Option<(WidgetBoxChildId, OwnedWidget)>,
    default: Option<OwnedWidget>,
    previous_default: Option<(WeakWindow, Option<WindowDefaultTarget>)>,
    group: Option<WindowGroup>,
    allocation: Option<PopoverAllocation>,
    previous_focus: Option<Option<WeakWidgetState>>,
    open: bool,
    final_position: Option<PopoverPosition>,
    scrollable: Option<ScrollWatch>,
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    body: WidgetBox,
    body_object: OwnedWidget,
    state: RefCell<State>,
    base_handler: Cell<Option<HandlerId>>,
    closed: Signal<Popover>,
    last_error: RefCell<Option<ToolkitError>>,
    button_pressed: Cell<bool>,
    model_binding: RefCell<Option<Rc<ModelBinding>>>,
    window_watch: RefCell<Option<WindowWatch>>,
    map_changed: Signal<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.body.widget().disconnect_changed(h); }
        self.window_watch.get_mut().take();
        let s = self.state.get_mut();
        let default = s.default.take();
        let _ = restore_popover_default(s.previous_default.take(), default.as_ref());
        if let Some(g) = s.group.take() { g.remove_grab(&self.body.widget()); }
        let widget = self.body.widget();
        if widget.get_realized() && widget.get_has_window() {
            if let Some(win) = widget.get_window() { drop(win.destroy_queued()); }
        }
        widget.release_container_parent(self.owner);
        if let Some(win) = s.home.take().and_then(|w| w.upgrade()) { win.remove_popover(&widget); }
    }
}

#[derive(Clone)]
pub struct Popover(Rc<Inner>);

crate::impl_rc_handle!(Popover => Inner);
pub type WeakPopover = crate::handle::WeakHandle<Popover>;

impl WidgetObject for Popover {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.forall_children() }
}

// --- Frame, tail and shape geometry ---

#[derive(Clone, Copy, Debug, Default)]
struct FrameStyle {
    margin: CssInsets,
    border: CssInsets,
    frame: CssInsets,
    radius: i32,
}

impl FrameStyle {
    fn capture(widget: &WidgetState) -> Result<(Self, CssComputedStyle), ToolkitError> {
        let css = widget
            .get_style_context()
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {:?}", Box::new(e))))?
            .capture()
            .map_err(style_err)?
            .computed();
        let px = |v: f64| if v.is_finite() && v > 0.0 { v.round() as i32 } else { 0 };
        let pad = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
        let bw = &css.border_widths;
        let border = CssInsets { left: px(bw.left), top: px(bw.top), right: px(bw.right), bottom: px(bw.bottom) };
        let frame = CssInsets {
            left: border.left.saturating_add(pad(css.padding.left)),
            top: border.top.saturating_add(pad(css.padding.top)),
            right: border.right.saturating_add(pad(css.padding.right)),
            bottom: border.bottom.saturating_add(pad(css.padding.bottom)),
        };
        let radius = px(css.border_radii.top_left.x.resolve(POPOVER_RADIUS_REFERENCE));
        Ok((Self { margin: css.margin, border, frame, radius }, css))
    }

    fn axis_extras(&self, axis: WidgetLayoutAxis, pos: PopoverPosition) -> (i32, i32) {
        let (frame, margin, tail) = match axis {
            WidgetLayoutAxis::Horizontal => (self.frame.left + self.frame.right, self.margin.left + self.margin.right, !vertical_position(pos)),
            WidgetLayoutAxis::Vertical => (self.frame.top + self.frame.bottom, self.margin.top + self.margin.bottom, vertical_position(pos)),
        };
        (frame, margin + if tail { POPOVER_TAIL_HEIGHT } else { 0 })
    }

    fn minimal_size(&self, axis: WidgetLayoutAxis, preferred: PopoverPosition) -> i32 {
        let across = vertical_position(preferred) == (axis == WidgetLayoutAxis::Horizontal);
        2 * self.radius + if across { POPOVER_TAIL_GAP_WIDTH } else { 0 }
    }

    fn rect(&self, width: i32, height: i32, pos: PopoverPosition) -> GdkRectangle {
        let mut r = GdkRectangle {
            x: self.margin.left,
            y: self.margin.top,
            width: width - self.margin.left - self.margin.right,
            height: height - self.margin.top - self.margin.bottom,
        };
        match pos {
            PopoverPosition::Top => r.height -= POPOVER_TAIL_HEIGHT,
            PopoverPosition::Bottom => { r.y += POPOVER_TAIL_HEIGHT; r.height -= POPOVER_TAIL_HEIGHT; }
            PopoverPosition::Left => r.width -= POPOVER_TAIL_HEIGHT,
            PopoverPosition::Right => { r.x += POPOVER_TAIL_HEIGHT; r.width -= POPOVER_TAIL_HEIGHT; }
        }
        r
    }

    fn tail(&self, width: i32, height: i32, pointing: GdkRectangle, pos: PopoverPosition) -> Tail {
        let (base, tip) = match pos {
            PopoverPosition::Bottom => (self.margin.top + POPOVER_TAIL_HEIGHT + self.border.top, 0),
            PopoverPosition::Right => (self.margin.left + POPOVER_TAIL_HEIGHT + self.border.left, 0),
            PopoverPosition::Top => (height - self.margin.bottom - POPOVER_TAIL_HEIGHT - self.border.bottom, height),
            PopoverPosition::Left => (width - self.margin.right - POPOVER_TAIL_HEIGHT - self.border.right, width),
        };
        let half = POPOVER_TAIL_GAP_WIDTH / 2;
        let along = |center: i32, start_m: i32, end_m: i32, ext: i32| {
            let low = self.radius + start_m + POPOVER_TAIL_HEIGHT;
            let high = ext - end_m - self.radius - POPOVER_TAIL_HEIGHT;
            (
                gtk_clamp(center - half, low, (high - POPOVER_TAIL_GAP_WIDTH).max(0)),
                gtk_clamp(center, 0, ext),
                gtk_clamp(center + half, low + POPOVER_TAIL_GAP_WIDTH, high.max(0)),
            )
        };
        if vertical_position(pos) {
            let (a, t, b) = along(pointing.x + pointing.width / 2, self.margin.left, self.margin.right, width);
            Tail { initial: (a, base), tip: (t, tip), last: (b, base), position: pos }
        } else {
            let (a, t, b) = along(pointing.y + pointing.height / 2, self.margin.top, self.margin.bottom, height);
            Tail { initial: (base, a), tip: (tip, t), last: (base, b), position: pos }
        }
    }
}

#[derive(Clone, Copy)]
struct Tail {
    initial: (i32, i32),
    tip: (i32, i32),
    last: (i32, i32),
    position: PopoverPosition,
}

impl Tail {
    fn points(&self, off: (i32, i32)) -> [(f64, f64); 3] {
        let at = |p: (i32, i32)| (f64::from(p.0 + off.0), f64::from(p.1 + off.1));
        [at(self.initial), at(self.tip), at(self.last)]
    }

    fn gap(&self, r: GdkRectangle) -> (PopoverPosition, i32, i32) {
        let side = opposite_position(self.position);
        if vertical_position(side) { (side, self.initial.0 - r.x, self.last.0 - r.x) }
        else { (side, self.initial.1 - r.y, self.last.1 - r.y) }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        let [a, b, c] = self.points((0, 0));
        let cross = |p: (f64, f64), q: (f64, f64)| (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0);
        let (f, s, t) = (cross(a, b), cross(b, c), cross(c, a));
        !((f < 0.0 || s < 0.0 || t < 0.0) && (f > 0.0 || s > 0.0 || t > 0.0))
    }

    fn border_ring(&self, off: (i32, i32), width: f64) -> Vec<(f64, f64)> {
        let [initial, tip, last] = self.points(off);
        let inset = width / 2.0;
        let shift = |a: (f64, f64), b: (f64, f64), toward: (f64, f64)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.hypot(dy);
            if len == 0.0 { return (a, b); }
            let mut n = (-dy / len, dx / len);
            if (toward.0 - a.0) * n.0 + (toward.1 - a.1) * n.1 < 0.0 { n = (-n.0, -n.1); }
            ((a.0 + n.0 * inset, a.1 + n.1 * inset), (b.0 + n.0 * inset, b.1 + n.1 * inset))
        };
        let intersect = |a: ((f64, f64), (f64, f64)), b: ((f64, f64), (f64, f64))| {
            let (p, r, q, s) = (a.0, (a.1.0 - a.0.0, a.1.1 - a.0.1), b.0, (b.1.0 - b.0.0, b.1.1 - b.0.1));
            let d = r.0 * s.1 - r.1 * s.0;
            (d != 0.0).then(|| {
                let t = ((q.0 - p.0) * s.1 - (q.1 - p.1) * s.0) / d;
                (p.0 + t * r.0, p.1 + t * r.1)
            })
        };
        let (e1, e2, base) = (shift(initial, tip, last), shift(tip, last, initial), (initial, last));
        let mut ring = vec![initial, tip, last];
        if let [Some(a), Some(b), Some(c)] = [intersect(e1, base), intersect(e1, e2), intersect(e2, base)] {
            if self.contains(b.0 - f64::from(off.0), b.1 - f64::from(off.1)) {
                ring.extend([a, b, c]);
            }
        }
        ring
    }
}

struct RoundedBox {
    rect: GdkRectangle,
    radii: [(f64, f64); 4],
}

impl RoundedBox {
    fn new(rect: GdkRectangle, css: &CssComputedStyle) -> Self {
        let (w, h) = (f64::from(rect.width.max(0)), f64::from(rect.height.max(0)));
        let r = &css.border_radii;
        let corner = |c: crate::css::CssCornerRadius| (c.x.resolve(w).max(0.0), c.y.resolve(h).max(0.0));
        let mut corners = [corner(r.top_left), corner(r.top_right), corner(r.bottom_right), corner(r.bottom_left)];
        let ratio = |ext: f64, sum: f64| if sum > ext { ext / sum } else { 1.0 };
        let k = ratio(w, corners[0].0 + corners[1].0)
            .min(ratio(w, corners[3].0 + corners[2].0))
            .min(ratio(h, corners[0].1 + corners[3].1))
            .min(ratio(h, corners[1].1 + corners[2].1));
        for c in &mut corners { *c = (c.0 * k, c.1 * k); }
        Self { rect, radii: corners }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        let (l, t) = (f64::from(self.rect.x), f64::from(self.rect.y));
        let (r, b) = (l + f64::from(self.rect.width), t + f64::from(self.rect.height));
        if x < l || x >= r || y < t || y >= b { return false; }
        let centers = [(l, t, 1.0, 1.0), (r, t, -1.0, 1.0), (r, b, -1.0, -1.0), (l, b, 1.0, -1.0)];
        self.radii.iter().zip(centers).all(|(&(rx, ry), (cx, cy, sx, sy))| {
            if rx <= 0.0 || ry <= 0.0 { return true; }
            let (ox, oy) = (cx + sx * rx, cy + sy * ry);
            if (x - ox) * sx >= 0.0 || (y - oy) * sy >= 0.0 { return true; }
            let (nx, ny) = ((x - ox) / rx, (y - oy) / ry);
            nx * nx + ny * ny <= 1.0
        })
    }
}

fn shape_region(width: i32, height: i32, tail: Option<&Tail>, frame: &RoundedBox) -> Vec<PixelRect> {
    let mut rows: Vec<(i32, i32, Vec<(i32, i32)>)> = Vec::new();
    for y in 0..height.max(0) {
        let cy = f64::from(y) + POPOVER_PIXEL_CENTER;
        let (mut runs, mut start) = (Vec::new(), None);
        for x in 0..=width.max(0) {
            let inside = x < width && {
                let cx = f64::from(x) + POPOVER_PIXEL_CENTER;
                frame.contains(cx, cy) || tail.is_some_and(|t| t.contains(cx, cy))
            };
            match (inside, start) {
                (true, None) => start = Some(x),
                (false, Some(first)) => { runs.push((first, x - first)); start = None; }
                _ => {}
            }
        }
        match rows.last_mut() {
            Some((_, h, last)) if *last == runs => *h += 1,
            _ => rows.push((y, 1, runs)),
        }
    }
    rows.into_iter()
        .flat_map(|(y, h, runs)| {
            runs.into_iter().filter_map(move |(x, run)| {
                PixelRect::new(i64::from(x), i64::from(y), u32::try_from(run).ok()?, u32::try_from(h).ok()?).ok()
            })
        })
        .collect()
}

fn popover_polygons(
    contours: &[&[(f64, f64)]],
    color: crate::color::ProfiledColor,
    rule: PathFillRule,
) -> Result<VectorPaintFill, ToolkitError> {
    let mut builder = PathBuilder::new();
    for contour in contours.iter().filter(|c| !c.is_empty()) {
        for (i, &(x, y)) in contour.iter().enumerate() {
            let pt = PathPoint::new(x, y).map_err(style_err)?;
            builder.push(if i == 0 { PathCommand::Move(pt) } else { PathCommand::Line(pt) }).map_err(style_err)?;
        }
        builder.push(PathCommand::Close).map_err(style_err)?;
    }
    let path = builder.snapshot().flatten(FlattenOptions::default()).map_err(style_err)?;
    Ok(VectorPaintFill { path: Arc::new(path), paint: VectorPaint::Solid(color), rule })
}

// --- WidgetClass wrapper ---

struct PopoverWidgetClass {
    owner: Weak<Inner>,
    parent: Rc<dyn WidgetClass>,
}

impl PopoverWidgetClass {
    fn owner(&self) -> Result<Popover, ToolkitError> {
        self.owner.upgrade().map(Popover).ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))
    }

    fn measure(&self, widget: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let style = FrameStyle::capture(widget).map(|(s, _)| s).unwrap_or_default();
        let owner = self.owner.upgrade().map(Popover);
        let (final_pos, pref) = owner.as_ref().map_or((PopoverPosition::Top, PopoverPosition::Top), |o| {
            (o.final_position(), o.effective_position(o.get_position()))
        });
        let (frame, extra) = style.axis_extras(axis, final_pos);
        let child = match (axis, for_size) {
            (WidgetLayoutAxis::Horizontal, -1) => self.parent.get_preferred_width(widget),
            (WidgetLayoutAxis::Vertical, -1) => self.parent.get_preferred_height(widget),
            (WidgetLayoutAxis::Horizontal, h) => {
                let (f, e) = style.axis_extras(WidgetLayoutAxis::Vertical, final_pos);
                self.parent.get_preferred_width_for_height(widget, (h - f - e).max(0))
            }
            (WidgetLayoutAxis::Vertical, w) => {
                let (f, e) = style.axis_extras(WidgetLayoutAxis::Horizontal, final_pos);
                self.parent.get_preferred_height_for_width(widget, (w - f - e).max(0))
            }
        };
        let min = style.minimal_size(axis, pref);
        let size = |v: i32| v.max(min).saturating_add(frame + extra);
        WidgetAxisSize { minimum: size(child.minimum), natural: size(child.natural) }
    }
}

impl WidgetClass for PopoverWidgetClass {
    fn realize(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        crate::container::realize_own_window(widget, POPOVER_WINDOW_EVENTS).map(drop)
    }

    fn map<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let owner = self.owner()?;
            owner.capture_previous_default().map_err(native_err)?;
            if let Some(window) = owner.home_window() {
                owner.place_in_window(&window).map_err(native_err)?;
            }
            let req = self.parent.map(widget).await?;
            if let Some(win) = widget.get_window().filter(|_| widget.get_has_window()) {
                win.raise().await?;
            }
            owner.install_default().map_err(native_err)?;
            owner.focus_modal_child().map_err(native_err)?;
            owner.0.map_changed.emit(&true);
            Ok(req)
        })
    }

    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let owner = self.owner()?;
            owner.0.map_changed.emit(&false);
            let req = self.parent.unmap(widget).await;
            if !widget.get_mapped() || widget.is_destroyed() {
                owner.restore_default().map_err(native_err)?;
            }
            req
        })
    }

    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(owner) = self.owner.upgrade().map(Popover) { owner.draw_frame(draw)?; }
        self.parent.draw_checked(draw)
    }

    fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        self.parent.adjust_size_request(w, a, r)
    }
    fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> {
        self.parent.adjust_size_allocation(w, a, al)
    }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> {
        self.parent.adjust_baseline_request(w, b)
    }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> {
        self.parent.adjust_baseline_allocation(w, b)
    }
    fn direction_changed(&self, w: &WidgetState, prev: WidgetLayoutDirection) { self.parent.direction_changed(w, prev); }
    fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode { self.parent.get_request_mode(w) }
    fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize { self.measure(w, WidgetLayoutAxis::Horizontal, -1) }
    fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize { self.measure(w, WidgetLayoutAxis::Vertical, -1) }
    fn get_preferred_width_for_height(&self, w: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(w, WidgetLayoutAxis::Horizontal, h) }
    fn get_preferred_height_for_width(&self, w: &WidgetState, width: i32) -> WidgetAxisSize { self.measure(w, WidgetLayoutAxis::Vertical, width) }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { false }
    fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, width: i32) -> (WidgetAxisSize, WidgetBaselines) {
        (
            self.measure(w, WidgetLayoutAxis::Vertical, width),
            WidgetBaselines { minimum: crate::widget_layout::NO_WIDGET_BASELINE, natural: crate::widget_layout::NO_WIDGET_BASELINE },
        )
    }

    fn size_allocate(&self, widget: &WidgetState, allocation: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let owner = self.owner.upgrade().map(Popover);
        let pos = owner.as_ref().map_or(PopoverPosition::Top, Popover::effective_final_position);
        let (style, _) = FrameStyle::capture(widget)?;
        let content = style.frame.inner_rectangle(style.rect(allocation.width, allocation.height, pos));
        self.parent.size_allocate(widget, content, baseline)?;
        widget.size_allocate_default(allocation)?;
        match owner { Some(o) => o.update_shape(), None => Ok(()) }
    }

    fn button_press_event(&self, event: &WidgetEvent) -> bool {
        let handled = self.parent.button_press_event(event);
        if event.event.get_event_type() == GdkEventType::ButtonPress {
            if let Some(owner) = self.owner.upgrade() { owner.button_pressed.set(true); }
        }
        handled
    }

    fn button_release_event(&self, event: &WidgetEvent) -> bool {
        let handled = self.parent.button_release_event(event);
        if let Some(p) = self.owner.upgrade().map(Popover) {
            p.keep_err(p.release_outside(&event.event));
        }
        handled
    }

    fn key_press_event(&self, event: &WidgetEvent) -> bool {
        let Some(p) = self.owner.upgrade().map(Popover) else { return self.parent.key_press_event(event); };
        if event.event.get_keyval() == Some(crate::keysym::keyval_from_name("Escape")) {
            p.keep_err(p.popdown());
            return true;
        }
        if p.get_modal() && event.target {
            match p.forward_key(&event.event) {
                Ok(Some(handled)) => return handled,
                Ok(None) => {}
                Err(e) => { p.0.last_error.replace(Some(e)); }
            }
        }
        self.parent.key_press_event(event)
    }
}

fn restore_popover_default(
    previous: Option<(WeakWindow, Option<WindowDefaultTarget>)>,
    default: Option<&OwnedWidget>,
) -> Result<(), ToolkitError> {
    let Some((window, previous)) = previous else { return Ok(()); };
    let Some(window) = window.upgrade().filter(|w| !w.widget().is_destroyed()) else { return Ok(()); };
    let same = match (window.get_default_widget(), default) {
        (None, None) => true,
        (Some(cur), Some(def)) => cur.widget_state().shares_state_with(&def.widget_state()),
        _ => false,
    };
    if !same { return Ok(()); }
    match previous {
        Some(WindowDefaultTarget::Widget(o)) => window.set_default_widget(Some(&o))?,
        Some(WindowDefaultTarget::Button(b)) => window.set_default_button(Some(&b))?,
        None => window.set_default_widget(None)?,
    }
    Ok(())
}

// --- Popover implementation ---

impl Popover {
    pub fn new(relative: Option<&WidgetState>) -> Result<Self, ToolkitError> {
        let popover = Self(Rc::new_cyclic(|owner: &Weak<Inner>| {
            let body = WidgetBox::with_internal_class_wrapper(BoxOrientation::Vertical, 0, |parent| {
                Rc::new(PopoverWidgetClass { owner: owner.clone(), parent })
            });
            body.widget().set_constructed_type("GtkPopover", "popover");
            body.widget().set_has_window(true).expect("a fresh popover is unrealized");
            Inner {
                owner: OwnerId::new(), body_object: OwnedWidget::new(body.clone()), body,
                state: RefCell::new(State { modal: true, transitions: true, ..State::default() }),
                base_handler: Cell::new(None), closed: Signal::new(), last_error: RefCell::new(None),
                button_pressed: Cell::new(false), model_binding: RefCell::new(None),
                window_watch: RefCell::new(None), map_changed: Signal::new(),
            }
        }));
        let body = popover.downgrade();
        popover.widget().set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh body capture");
        let weak = popover.downgrade();
        let handler = popover.widget().connect_changed(move |change| {
            let Some(p) = weak.upgrade() else { return; };
            match change {
                WidgetChange::Destroyed => p.cleanup_terminal(),
                WidgetChange::Visible(v) => { p.keep_err(if v.current { p.shown() } else { p.hidden() }); let _ = p.reset_model_page(); }
                _ => {}
            }
        })?;
        popover.0.base_handler.set(Some(handler));
        popover.set_relative_to(relative)?;
        Ok(popover)
    }

    pub fn new_from_model(relative: Option<&WidgetState>, model: &ApplicationMenu) -> Result<Self, ToolkitError> {
        let p = Self::new(relative)?;
        p.bind_model(Some(model), None)?;
        Ok(p)
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn downgrade(&self) -> WeakPopover { crate::handle::RcHandle::downgrade(self) }
    fn live(&self) -> Result<(), ToolkitError> { Ok(self.widget().ensure_live()?) }
    fn keep_err(&self, r: Result<(), ToolkitError>) { if let Err(e) = r { self.0.last_error.replace(Some(e)); } }
    fn release_grab(&self) {
        let g = self.0.state.borrow_mut().group.take();
        if let Some(g) = g { g.remove_grab(&self.widget()); }
    }
    fn notify(&self, property: &'static str) {
        self.0.state.borrow_mut().allocation = None;
        self.widget().notify_property(property);
    }

    crate::signal_methods! {
        pub connect connect_closed(&Popover) => [0.closed];
        pub disconnect disconnect_closed => [0.closed];
    }

    pub fn take_error(&self) -> Option<ToolkitError> { self.0.last_error.borrow_mut().take() }

    fn cleanup_terminal(&self) {
        self.0.closed.disconnect_all();
        self.0.model_binding.borrow_mut().take();
        self.0.window_watch.borrow_mut().take();
        let (relative, default) = {
            let mut s = self.0.state.borrow_mut();
            s.child = None;
            s.scrollable.take();
            (s.relative.take(), s.default.take())
        };
        self.release_grab();
        self.keep_err(self.restore_default_for(default.as_ref()));
        self.widget().release_container_parent(self.0.owner);
        let win = self.0.state.borrow_mut().home.take().and_then(|w| w.upgrade());
        if let Some(win) = win { win.remove_popover(&self.widget()); }
        drop(relative);
    }

    // --- Anchor and window parenting ---

    pub fn get_relative_to(&self) -> Option<WidgetState> {
        self.0.state.borrow().relative.as_ref()?.widget.upgrade()
    }
    fn live_relative(&self) -> Option<WidgetState> { self.get_relative_to().filter(|w| !w.is_destroyed()) }
    pub fn set_relative_to(&self, relative: Option<&WidgetState>) -> Result<(), ToolkitError> {
        self.set_relative_owned(relative, OwnerId::new(), false)
    }
    fn anchor_identity(&self) -> Option<OwnerId> { self.0.state.borrow().relative.as_ref().map(|a| a.identity) }

    pub(crate) fn set_relative_owned(
        &self,
        relative: Option<&WidgetState>,
        identity: OwnerId,
        transfer: bool,
    ) -> Result<(), ToolkitError> {
        self.live()?;
        let unchanged = match (self.get_relative_to(), relative) {
            (None, None) => self.0.state.borrow().relative.is_none(),
            (Some(old), Some(new)) => old.shares_state_with(new),
            _ => false,
        };
        if unchanged {
            if let (true, Some(a)) = (transfer, self.0.state.borrow_mut().relative.as_mut()) { a.identity = identity; }
            return Ok(());
        }
        if let Some(r) = relative.filter(|r| !r.is_destroyed()) {
            if r.shares_state_with(&self.widget()) || r.is_ancestor(&self.widget())? {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Cycle, "widget: parent cycle"));
            }
        }
        let had_anchor = self.0.state.borrow().relative.is_some();
        self.0.window_watch.borrow_mut().take();
        self.apply_modality(false)?;
        self.restore_default()?;
        let removed = self.leave_window()?;
        self.0.state.borrow_mut().relative.take();
        let mut published = removed.map(publish_parent).transpose().map(drop);
        match relative {
            Some(r) if r.is_destroyed() => {
                self.0.state.borrow_mut().relative = Some(Anchor { identity, widget: r.downgrade(), observers: None });
                self.update_scrollable();
                self.widget().set_action_parent(None)?;
            }
            Some(r) => {
                let anchor = self.connect_anchor(r, identity)?;
                self.0.state.borrow_mut().relative = Some(anchor);
                self.widget().set_action_parent(Some(r))?;
                published = published.and(self.enter_window(r));
            }
            None => {
                self.update_scrollable();
                self.widget().set_action_parent(None)?;
            }
        }
        if self.widget().is_visible() {
            self.watch_window()?;
            if self.get_modal() && self.0.state.borrow().open {
                published = published.and(self.apply_modality(true));
            }
        }
        self.notify("relative-to");
        if had_anchor { self.notify("relative-to"); }
        published
    }

    fn connect_anchor(&self, relative: &WidgetState, identity: OwnerId) -> Result<Anchor, ToolkitError> {
        let w1 = self.downgrade();
        let h = relative.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(p)) = (c, w1.upgrade()) { p.keep_err(p.relative_destroyed()); }
        });
        let w2 = self.downgrade();
        let hier = relative.connect_parent_lifecycle(WidgetParentLifecycleKind::HierarchyChanged, false, move |_| {
            if let Some(p) = w2.upgrade() { p.keep_err(p.relative_hierarchy_changed()); }
        });
        let w3 = self.downgrade();
        let map = relative.connect_mapping_changed(move |c| {
            if let (false, Some(p)) = (c.current, w3.upgrade()) {
                if p.0.state.borrow().open { p.keep_err(p.popdown()); }
            }
        });
        let w4 = self.downgrade();
        let alloc = relative.connect_size_allocate(move |_| {
            if let Some(p) = w4.upgrade() {
                if let Some(win) = p.home_window().filter(|w| !w.allocating_popovers() && p.widget().is_visible()) {
                    p.keep_err(p.place_in_window(&win));
                }
            }
        });
        if let (Ok(h), Ok(hier), Ok(map), Ok(alloc)) = (&h, &hier, &map, &alloc) {
            return Ok(Anchor { identity, widget: relative.downgrade(), observers: Some((*h, *hier, *map, *alloc)) });
        }
        if let Ok(id) = h { relative.disconnect_changed(id); }
        if let Ok(id) = hier { relative.disconnect_parent_lifecycle(WidgetParentLifecycleKind::HierarchyChanged, id); }
        if let Ok(id) = map { relative.disconnect_mapping_changed(id); }
        if let Ok(id) = alloc { relative.disconnect_size_allocate(id); }
        Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))
    }

    fn home_window(&self) -> Option<Window> { self.0.state.borrow().home.clone().and_then(|w| w.upgrade()) }
    fn window(&self) -> Result<Window, ToolkitError> {
        self.widget().nearest_window()?.ok_or(pop_err(ErrorKind::NotFound, "popover: missing window"))
    }

    fn enter_window(&self, relative: &WidgetState) -> Result<(), ToolkitError> {
        self.update_scrollable();
        let Some(window) = relative.nearest_window()? else { return Ok(()); };
        let parent = window.widget();
        let transition = self.widget().prepare_parent_transition(Some(&parent))?;
        self.widget().claim_container_parent(self.0.owner, &parent)?;
        window.add_popover(self, true);
        self.0.state.borrow_mut().home = Some(window.downgrade());
        publish_parent(transition)
    }

    fn leave_window(&self) -> Result<Option<WidgetParentTransition>, ToolkitError> {
        let w = self.widget();
        let removed = if matches!(w.checked_container_parent(), Ok(Some(_))) && !w.is_destroyed() {
            Some(w.prepare_parent_transition(None)?)
        } else {
            None
        };
        let home = self.0.state.borrow_mut().home.take();
        w.release_container_parent(self.0.owner);
        if let Some(win) = home.and_then(|w| w.upgrade()) { win.remove_popover(&w); }
        Ok(removed)
    }

    fn relative_hierarchy_changed(&self) -> Result<(), ToolkitError> {
        let Some(relative) = self.live_relative() else { return Ok(()); };
        self.update_scrollable();
        let target = relative.nearest_window()?;
        let same = match (self.home_window(), &target) {
            (None, None) => true,
            (Some(a), Some(b)) => a.widget().shares_state_with(&b.widget()),
            _ => false,
        };
        if same { return Ok(()); }
        self.release_grab();
        if let Some(t) = self.leave_window()? { publish_parent(t)?; }
        self.enter_window(&relative)
    }

    fn relative_destroyed(&self) -> Result<(), ToolkitError> {
        if self.0.state.borrow().relative.is_none() { return Ok(()); }
        self.release_grab();
        let previous = self.0.state.borrow_mut().previous_focus.take();
        let hidden = self.widget().hide().map_err(ToolkitError::from);
        if std::mem::replace(&mut self.0.state.borrow_mut().open, false) { self.0.closed.emit(self); }
        let removed = self.leave_window();
        self.update_scrollable();
        let unparented = removed.and_then(|r| r.map(publish_parent).transpose());
        let refocus = previous
            .flatten()
            .and_then(|w| w.upgrade())
            .filter(WidgetState::is_drawable)
            .map_or(Ok(()), |w| w.grab_focus().map(drop));
        let detached = self.widget().set_action_parent(None);
        hidden.and(unparented.map(drop)).and(refocus.map_err(ToolkitError::from)).and(detached.map_err(ToolkitError::from))
    }

    pub(crate) fn detach_relative_owned(&self, identity: OwnerId) -> Result<(), ToolkitError> {
        if self.anchor_identity() != Some(identity) { return Ok(()); }
        let closing = self.popdown();
        let restoration = self.restore_default();
        if self.anchor_identity() != Some(identity) { return closing.and(restoration); }
        let removed = self.leave_window();
        let retired = self.0.state.borrow_mut().relative.take();
        let unparented = removed.and_then(|r| r.map(publish_parent).transpose());
        self.release_grab();
        drop(retired);
        let detached = self.widget().set_action_parent(None);
        self.notify("relative-to");
        closing.and(restoration).and(unparented.map(drop)).and(detached.map_err(ToolkitError::from))
    }

    // --- Properties and child ---

    pub fn get_pointing_to(&self) -> Option<GdkRectangle> { self.0.state.borrow().pointing }
    pub fn set_pointing_to(&self, rect: Option<GdkRectangle>) -> Result<(), ToolkitError> {
        self.live()?; self.0.state.borrow_mut().pointing = rect; self.notify("pointing-to"); Ok(())
    }
    pub fn get_position(&self) -> PopoverPosition { self.0.state.borrow().position }
    pub fn set_position(&self, v: PopoverPosition) -> Result<(), ToolkitError> {
        self.live()?; if std::mem::replace(&mut self.0.state.borrow_mut().position, v) != v { self.notify("position"); } Ok(())
    }
    pub fn get_constrain_to(&self) -> PopoverConstraint { self.0.state.borrow().constraint }
    pub fn set_constrain_to(&self, v: PopoverConstraint) -> Result<(), ToolkitError> {
        self.live()?; if std::mem::replace(&mut self.0.state.borrow_mut().constraint, v) != v { self.notify("constrain-to"); } Ok(())
    }
    pub fn get_modal(&self) -> bool { self.0.state.borrow().modal }
    pub fn set_modal(&self, v: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if std::mem::replace(&mut self.0.state.borrow_mut().modal, v) == v { return Ok(()); }
        if self.widget().is_visible() { self.apply_modality(v)?; }
        self.notify("modal"); Ok(())
    }
    pub fn get_transitions_enabled(&self) -> bool { self.0.state.borrow().transitions }
    pub fn set_transitions_enabled(&self, v: bool) -> Result<(), ToolkitError> {
        self.live()?; if std::mem::replace(&mut self.0.state.borrow_mut().transitions, v) != v { self.notify("transitions-enabled"); } Ok(())
    }

    pub fn child(&self) -> Option<OwnedWidget> { self.0.state.borrow().child.as_ref().map(|(_, c)| c.clone()) }
    pub fn set_child(&self, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        if !self.is_child(child) { self.0.model_binding.borrow_mut().take(); }
        self.set_child_body(child)
    }

    fn is_child(&self, child: Option<&OwnedWidget>) -> bool {
        match (self.child(), child) {
            (None, None) => true,
            (Some(old), Some(new)) => old.shares_object_with(new),
            _ => false,
        }
    }

    fn set_child_body(&self, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        if self.is_child(child) { return Ok(()); }
        if let Some(c) = child {
            c.widget_state().ensure_live()?;
            if c.widget_state().has_container_parent() {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
            }
        }
        let old = self.0.state.borrow_mut().child.take();
        self.0.state.borrow_mut().allocation = None;
        if let Some((id, obj)) = old {
            if let Err(e) = self.0.body.remove(id) {
                self.0.state.borrow_mut().child = Some((id, obj));
                return Err(e.into());
            }
        }
        if let Some(c) = child {
            let id = self.0.body.add(c.clone())?;
            self.0.state.borrow_mut().child = Some((id, c.clone()));
        }
        Ok(())
    }

    pub fn get_default_widget(&self) -> Option<OwnedWidget> { self.0.state.borrow().default.clone() }
    pub fn set_default_widget(&self, object: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        if object.is_some_and(|o| !o.widget_state().can_default()) {
            return Err(pop_err(ErrorKind::InvalidArgument, "popover: invalid default"));
        }
        let same = match (self.0.state.borrow().default.as_ref(), object) {
            (None, None) => true,
            (Some(a), Some(b)) => a.widget_state().shares_state_with(&b.widget_state()),
            _ => false,
        };
        if same { return Ok(()); }
        self.0.state.borrow_mut().default = object.cloned();
        if self.widget().get_mapped() { self.install_default()?; }
        Ok(())
    }

    fn install_default(&self) -> Result<(), ToolkitError> {
        let win = self.window()?;
        if self.0.state.borrow().previous_default.is_none() { self.capture_previous_default()?; }
        win.set_default_widget(self.get_default_widget().as_ref())?;
        Ok(())
    }

    fn capture_previous_default(&self) -> Result<(), ToolkitError> {
        let win = self.window()?;
        self.0.state.borrow_mut().previous_default = Some((win.downgrade(), win.get_default_widget()));
        Ok(())
    }

    fn restore_default(&self) -> Result<(), ToolkitError> { self.restore_default_for(self.get_default_widget().as_ref()) }
    fn restore_default_for(&self, def: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        restore_popover_default(self.0.state.borrow_mut().previous_default.take(), def)
    }

    // --- Modality, input and show/hide ---

    pub fn popup(&self) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.state.borrow().open { return Ok(()); }
        let earlier = self.0.last_error.take();
        self.widget().show()?;
        if let Some(error) = self.0.last_error.replace(earlier) {
            let _ = self.widget().hide();
            return Err(error);
        }
        Ok(())
    }

    pub fn popdown(&self) -> Result<(), ToolkitError> {
        self.live()?;
        if !self.0.state.borrow().open { return Ok(()); }
        let closed = self.hide_internal();
        self.widget().hide()?;
        closed
    }

    fn shown(&self) -> Result<(), ToolkitError> {
        self.0.state.borrow_mut().open = true;
        self.watch_window()?;
        if self.get_modal() { self.apply_modality(true) } else { self.reconcile_grab() }
    }

    fn hidden(&self) -> Result<(), ToolkitError> {
        let closed = self.hide_internal();
        self.0.button_pressed.set(false);
        self.0.window_watch.borrow_mut().take();
        self.release_grab();
        if !self.widget().get_mapped() { self.restore_default()?; }
        closed
    }

    fn hide_internal(&self) -> Result<(), ToolkitError> {
        if !std::mem::replace(&mut self.0.state.borrow_mut().open, false) { return Ok(()); }
        self.0.closed.emit(self);
        if self.get_modal() { self.apply_modality(false)?; }
        Ok(())
    }

    fn release_outside(&self, event: &GdkEvent) -> Result<(), ToolkitError> {
        if !self.0.button_pressed.get() { return Ok(()); }
        let widget = self.widget();
        let runtime = widget.current_event_runtime()?;
        let source = runtime.as_ref().and_then(|r| r.get_event_widget(event));
        let outside = match (source, self.child()) {
            (Some(src), Some(child)) if src.shares_state_with(&widget) => {
                let cw = child.widget_state();
                let pt = runtime.as_ref().map(|r| r.event_coordinates().point(event, &cw)).transpose().map_err(invalid_geom)?;
                let a = cw.allocation();
                pt.is_some_and(|p| p.x < 0.0 || p.y < 0.0 || p.x > f64::from(a.width) || p.y > f64::from(a.height))
            }
            (Some(src), _) => !src.is_ancestor(&widget)?,
            (None, _) => true,
        };
        if outside { self.popdown()?; }
        Ok(())
    }

    fn forward_key(&self, event: &GdkEvent) -> Result<Option<bool>, ToolkitError> {
        let win = self.window()?;
        let Some(focus) = win.get_focus().map(|f| f.widget_state()) else { return Ok(None); };
        if !focus.is_ancestor(&self.widget())? { return Ok(None); }
        let Some(runtime) = self.widget().current_event_runtime()? else { return Ok(None); };
        let handled = runtime.widget_event(&focus, event).map_err(|_| pop_err(ErrorKind::NotFound, "popover: missing window"))?;
        Ok(Some(handled))
    }

    fn apply_modality(&self, modal: bool) -> Result<(), ToolkitError> {
        let Ok(window) = self.window() else { return Ok(()); };
        if modal {
            let prev = window.get_focus().map(|f| f.widget_state().downgrade());
            self.0.state.borrow_mut().previous_focus = Some(prev);
            self.reconcile_grab()?;
            window.set_focus(None)?;
            self.widget().child_focus(WidgetFocusDirection::TabForward)?;
            return Ok(());
        }
        self.release_grab();
        let Some(prev) = self.0.state.borrow_mut().previous_focus.take() else { return Ok(()); };
        match prev.and_then(|w| w.upgrade()).filter(WidgetState::is_drawable) {
            Some(w) => { w.grab_focus()?; }
            None => { window.widget().grab_focus()?; }
        }
        Ok(())
    }

    fn focus_modal_child(&self) -> Result<(), ToolkitError> {
        if self.get_modal() && self.0.state.borrow().open && self.window()?.get_focus().is_none() {
            self.widget().child_focus(WidgetFocusDirection::TabForward)?;
        }
        Ok(())
    }

    fn reconcile_grab(&self) -> Result<(), ToolkitError> {
        self.release_grab();
        if self.get_modal() && self.widget().is_visible() {
            let group = self.window()?.get_group();
            group.add_grab(&self.0.body_object).map_err(|_| pop_err(ErrorKind::NotFound, "popover: missing window"))?;
            self.0.state.borrow_mut().group = Some(group);
        }
        Ok(())
    }

    fn watch_window(&self) -> Result<(), ToolkitError> {
        if self.0.window_watch.borrow().is_some() { return Ok(()); }
        let Ok(window) = self.window() else { return Ok(()); };
        let w1 = self.downgrade();
        let set_focus = window.connect_set_focus(false, move |req| {
            let (Some(p), Some(target)) = (w1.upgrade(), req.target.as_ref().map(OwnedWidget::widget_state)) else { return; };
            let w = p.widget();
            if p.get_modal() && w.is_drawable() && !target.shares_state_with(&w) && !target.is_ancestor(&w).unwrap_or(false) {
                p.0.state.borrow_mut().previous_focus = None;
                p.keep_err(w.hide().map_err(ToolkitError::from));
            }
        });
        let blocked = Rc::new(Cell::new(false));
        let (w2, f2) = (self.downgrade(), blocked.clone());
        let active = window.widget().connect_notify(Some("is-active"), move |_| {
            if let Some(p) = w2.upgrade() { p.window_active_changed(&f2); }
        });
        let relative = self.live_relative();
        let grab_notify = match &relative {
            Some(rel) => {
                let (w3, f3) = (self.downgrade(), blocked);
                Some(rel.connect_grab_notify(false, move |_| {
                    if let (Some(p), false) = (w3.upgrade(), f3.get()) { p.parent_grab_notify(); }
                })?)
            }
            None => None,
        };
        self.0.window_watch.replace(Some(WindowWatch {
            window: window.downgrade(),
            relative: relative.as_ref().map(WidgetState::downgrade),
            set_focus,
            active,
            grab_notify,
        }));
        Ok(())
    }

    fn window_active_changed(&self, blocked: &Cell<bool>) {
        if !self.get_modal() || !self.widget().is_drawable() { return; }
        let res = (|| -> Result<(), ToolkitError> {
            let win = self.window()?;
            if win.is_active() {
                self.reconcile_grab()?;
                let w = self.widget();
                if !win.get_focus().is_some_and(|f| f.widget_state().is_ancestor(&w).unwrap_or(false)) {
                    w.grab_focus()?;
                }
                blocked.set(false);
            } else {
                blocked.set(true);
                self.release_grab();
            }
            Ok(())
        })();
        self.keep_err(res);
    }

    fn parent_grab_notify(&self) {
        if !self.get_modal() || !self.widget().is_visible() { return; }
        let Ok(win) = self.window() else { return; };
        let group = win.get_group();
        if group.has_grab(&self.widget()) { return; }
        let popover_grab = group.get_current_grab().is_some_and(|g| g.widget_state().style_class().get_css_name() == "popover");
        if !popover_grab { self.keep_err(self.popdown()); }
    }

    // --- Placement, drawing, shape and scroll clipping ---

    pub fn allocation(&self) -> Option<PopoverAllocation> { self.0.state.borrow().allocation.clone() }

    fn effective_position(&self, pos: PopoverPosition) -> PopoverPosition {
        if self.widget().direction() == WidgetLayoutDirection::RightToLeft {
            match pos {
                PopoverPosition::Left => PopoverPosition::Right,
                PopoverPosition::Right => PopoverPosition::Left,
                other => other,
            }
        } else {
            pos
        }
    }

    fn final_position(&self) -> PopoverPosition {
        let s = self.0.state.borrow();
        s.final_position.unwrap_or(s.position)
    }
    fn effective_final_position(&self) -> PopoverPosition { self.effective_position(self.final_position()) }
    fn set_final_position(&self, pos: PopoverPosition) {
        let prev = self.final_position();
        self.0.state.borrow_mut().final_position = Some(pos);
        if vertical_position(prev) != vertical_position(pos) { self.widget().discard_request_cache(); }
    }

    pub fn allocate(
        &self,
        anchor_bounds: PixelRect,
        window_bounds: PixelRect,
        width: u32,
        height: u32,
    ) -> Result<PopoverAllocation, ToolkitError> {
        self.live()?;
        self.live_relative().ok_or(pop_err(ErrorKind::NotFound, "popover: missing anchor"))?;
        if width == 0 || height == 0 { return Err(invalid_geom(())); }
        let (pointing, requested, constraint) = {
            let s = self.0.state.borrow();
            (s.pointing, s.position, s.constraint)
        };
        let pointing = match pointing {
            Some(r) => PixelRect::new(
                anchor_bounds.x().checked_add(i64::from(r.x)).ok_or(invalid_geom(()))?,
                anchor_bounds.y().checked_add(i64::from(r.y)).ok_or(invalid_geom(()))?,
                r.width as u32,
                r.height as u32,
            ).map_err(invalid_geom)?,
            None => anchor_bounds,
        };
        let (w64, h64) = (i64::from(width), i64::from(height));
        let fits = |p| match p {
            PopoverPosition::Top => pointing.y() - window_bounds.y() >= h64,
            PopoverPosition::Bottom => window_bounds.bottom() - pointing.bottom() >= h64,
            PopoverPosition::Left => pointing.x() - window_bounds.x() >= w64,
            PopoverPosition::Right => window_bounds.right() - pointing.right() >= w64,
        };
        let constrained = constraint == PopoverConstraint::Window;
        let opp = opposite_position(requested);
        let pos = if constrained && !fits(requested) && fits(opp) { opp } else { requested };
        let cx = pointing.x().checked_add((i64::from(pointing.width()) - w64) / 2);
        let cy = pointing.y().checked_add((i64::from(pointing.height()) - h64) / 2);
        let (x, y) = match pos {
            PopoverPosition::Top => (cx, pointing.y().checked_sub(h64)),
            PopoverPosition::Bottom => (cx, Some(pointing.bottom())),
            PopoverPosition::Left => (pointing.x().checked_sub(w64), cy),
            PopoverPosition::Right => (Some(pointing.right()), cy),
        };
        let (mut x, mut y) = (x.ok_or(invalid_geom(()))?, y.ok_or(invalid_geom(()))?);
        if constrained {
            if width > window_bounds.width() || height > window_bounds.height() { return Err(invalid_geom(())); }
            x = x.clamp(window_bounds.x(), window_bounds.right() - w64);
            y = y.clamp(window_bounds.y(), window_bounds.bottom() - h64);
        }
        let bounds = PixelRect::new(x, y, width, height).map_err(invalid_geom)?;
        let narrow = |v: i64| i32::try_from(v).map_err(invalid_geom);
        let (w32, h32) = (narrow(w64)?, narrow(h64)?);
        self.widget().size_allocate(GdkRectangle { x: narrow(x)?, y: narrow(y)?, width: w32, height: h32 }).map_err(invalid_geom)?;
        if let Some(child) = self.child() {
            child.widget_state().size_allocate(GdkRectangle { x: 0, y: 0, width: w32, height: h32 }).map_err(invalid_geom)?;
        }
        let allocation = PopoverAllocation { bounds, pointing_to: pointing, effective_position: pos };
        self.0.state.borrow_mut().allocation = Some(allocation.clone());
        Ok(allocation)
    }

    pub(crate) fn place_in_window(&self, window: &Window) -> Result<(), ToolkitError> {
        let widget = self.widget();
        if !widget.is_visible() || !window.has_popover(&widget) { return Ok(()); }
        let Some(relative) = self.live_relative() else { return Ok(()); };
        self.set_final_position(self.get_position());
        let (_, req) = widget.get_preferred_size().map_err(placement_err)?;
        let area = window.widget().allocation();
        let mut pointing = self.get_pointing_to().unwrap_or_else(|| {
            let a = relative.allocation();
            GdkRectangle { x: 0, y: 0, width: a.width, height: a.height }
        });
        if let Some((x, y)) = relative.translate_coordinates(&window.widget(), pointing.x, pointing.y)? {
            pointing.x = x;
            pointing.y = y;
        }
        let overshoot = |side| match side {
            PopoverPosition::Top => req.height - pointing.y,
            PopoverPosition::Bottom => pointing.y + pointing.height + req.height - area.height,
            PopoverPosition::Left => req.width - pointing.x,
            PopoverPosition::Right => pointing.x + pointing.width + req.width - area.width,
        };
        let pref = self.get_position();
        let side = self.effective_position(pref);
        let chosen = if overshoot(side) <= 0 {
            pref
        } else if overshoot(opposite_position(side)) <= 0 {
            opposite_position(pref)
        } else {
            POPOVER_POSITIONS.into_iter().min_by_key(|p| overshoot(self.effective_position(*p))).unwrap_or(pref)
        };
        self.set_final_position(chosen);
        self.update_child_visible()?;
        window.set_popover_position(&widget, chosen, pointing);
        let rect = window.popover_rect(&widget).map_err(placement_err)?;
        let unchanged = widget.allocation() == rect;
        widget.size_allocate(rect).map_err(placement_err)?;
        if unchanged {
            self.update_shape().map_err(placement_err)?;
            widget.queue_draw()?;
        }
        let to_px = |r: GdkRectangle| -> Result<PixelRect, ToolkitError> {
            PixelRect::new(i64::from(r.x), i64::from(r.y), u32::try_from(r.width.max(0)).map_err(invalid_geom)?, u32::try_from(r.height.max(0)).map_err(invalid_geom)?).map_err(invalid_geom)
        };
        self.0.state.borrow_mut().allocation = Some(PopoverAllocation {
            bounds: to_px(rect)?,
            pointing_to: to_px(pointing)?,
            effective_position: chosen,
        });
        Ok(())
    }

    pub(crate) fn place_in_window_keeping_error(&self, window: &Window) {
        self.keep_err(self.place_in_window(window));
    }

    fn pointing_in_popover(&self) -> Option<GdkRectangle> {
        let (rel, win) = (self.live_relative()?, self.home_window()?);
        let a = rel.allocation();
        let mut r = self.get_pointing_to().unwrap_or(GdkRectangle { x: 0, y: 0, width: a.width, height: a.height });
        let (x, y) = rel.translate_coordinates(&win.widget(), r.x, r.y).ok()??;
        let own = self.widget().allocation();
        r.x = x - own.x;
        r.y = y - own.y;
        Some(r)
    }

    fn frame_geometry(&self, style: &FrameStyle, w: i32, h: i32) -> (GdkRectangle, Option<Tail>) {
        let pos = self.effective_final_position();
        (style.rect(w, h, pos), self.pointing_in_popover().map(|p| style.tail(w, h, p, pos)))
    }

    fn draw_frame(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let w = self.widget();
        let a = w.allocation();
        let (style, css) = FrameStyle::capture(&w)?;
        let (rect, tail) = self.frame_geometry(&style, a.width, a.height);
        let off = (a.x, a.y);
        let clip = VectorClipRect::from_rect(draw.context.clip).map_err(style_err)?;
        let clipped = |fill: VectorPaintFill| VectorClippedPaintFill { fill, clip: Some(clip) };
        let px = |x: i32, y: i32, rw: i32, rh: i32| {
            let rw = u32::try_from(rw).ok().filter(|v| *v > 0)?;
            let rh = u32::try_from(rh).ok().filter(|v| *v > 0)?;
            PixelRect::new(i64::from(x + off.0), i64::from(y + off.1), rw, rh).ok()
        };
        let mut paints = Vec::new();
        if let Some(frame) = px(rect.x, rect.y, rect.width, rect.height) {
            paints.extend(css.background_fills(frame, Some(clip)).map_err(style_err)?);
        }
        let b = style.border;
        let mid = rect.height - b.top - b.bottom;
        let sides = [
            (PopoverPosition::Top, rect.x, rect.y, rect.width, b.top, css.border),
            (PopoverPosition::Bottom, rect.x, rect.y + rect.height - b.bottom, rect.width, b.bottom, css.border_bottom),
            (PopoverPosition::Left, rect.x, rect.y + b.top, b.left, mid, css.border_left),
            (PopoverPosition::Right, rect.x + rect.width - b.right, rect.y + b.top, b.right, mid, css.border_right),
        ];
        let gap = tail.map(|t| t.gap(rect));
        for (side, x, y, sw, sh, color) in sides {
            let pieces = match gap.filter(|g| g.0 == side) {
                Some((_, s, e)) if vertical_position(side) => {
                    let s = (rect.x + s).clamp(x, x + sw);
                    let e = (rect.x + e).clamp(s, x + sw);
                    vec![(x, y, s - x, sh), (e, y, x + sw - e, sh)]
                }
                Some((_, s, e)) => {
                    let s = (rect.y + s).clamp(y, y + sh);
                    let e = (rect.y + e).clamp(s, y + sh);
                    vec![(x, y, sw, s - y), (x, e, sw, y + sh - e)]
                }
                None => vec![(x, y, sw, sh)],
            };
            for (px0, py0, pw, ph) in pieces {
                if let Some(r) = px(px0, py0, pw, ph) {
                    let fill = crate::widget_paint::rectangle_fill(r, color, FlattenOptions::default()).map_err(style_err)?;
                    paints.push(clipped(fill.into()));
                }
            }
        }
        if let Some(tail) = tail {
            let pts = tail.points(off);
            paints.push(clipped(popover_polygons(&[&pts], css.background, PathFillRule::NonZero)?));
            if b.bottom > 0 {
                let ring = tail.border_ring(off, f64::from(b.bottom + 1));
                let (outer, inner) = ring.split_at(ring.len().min(pts.len()));
                paints.push(clipped(popover_polygons(&[outer, inner], css.border, PathFillRule::EvenOdd)?));
            }
        }
        draw.context.paint_vector_paints(&paints).map_err(style_err)
    }

    fn update_shape(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        if !w.get_realized() || !w.get_has_window() { return Ok(()); }
        let Some(win) = w.get_window() else { return Ok(()); };
        let a = w.allocation();
        let (style, css) = FrameStyle::capture(&w)?;
        let (rect, tail) = self.frame_geometry(&style, a.width, a.height);
        let region = shape_region(a.width, a.height, tail.as_ref(), &RoundedBox::new(rect, &css));
        win.queue_shape(crate::x11::X11ShapeKind::Bounding, Some(&region), 0.0, 0.0)
            .map(drop)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(ToolkitError::from(e)))))
    }

    fn update_scrollable(&self) {
        let found = self.live_relative().and_then(|rel| {
            let mut cur = Some(rel);
            while let Some(w) = cur {
                if let Some(adjs) = w.owned_body().and_then(|b| {
                    b.scrollable().map(|s| [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical].map(|a| s.scroll_adjustment(a)))
                }) {
                    return Some((w, adjs));
                }
                cur = w.checked_container_parent().ok().flatten();
            }
            None
        });
        let unchanged = match (&self.0.state.borrow().scrollable, &found) {
            (Some(watch), Some((w, _))) => watch.scrollable.upgrade().is_some_and(|c| c.shares_state_with(w)),
            (None, None) => true,
            _ => false,
        };
        if unchanged { return; }
        let watch = found.map(|(w, adjs)| ScrollWatch {
            scrollable: w.downgrade(),
            adjustments: adjs
                .into_iter()
                .map(|adj| {
                    let weak = self.downgrade();
                    let h = adj.connect_value_changed(move |_| {
                        if let Some(p) = weak.upgrade() {
                            if let Some(win) = p.home_window() { p.keep_err(p.place_in_window(&win)); }
                        }
                    });
                    (adj, h)
                })
                .collect(),
        });
        let retired = std::mem::replace(&mut self.0.state.borrow_mut().scrollable, watch);
        drop(retired);
    }

    fn update_child_visible(&self) -> Result<(), ToolkitError> {
        let scrollable = self.0.state.borrow().scrollable.as_ref().and_then(|s| s.scrollable.upgrade());
        let parent = scrollable.and_then(|w| w.checked_container_parent().ok().flatten());
        let visible = match (parent, self.live_relative()) {
            (Some(parent), Some(rel)) => {
                let a = rel.allocation();
                let r = self.get_pointing_to().unwrap_or(GdkRectangle { x: 0, y: 0, width: a.width, height: a.height });
                match rel.translate_coordinates_exact(&parent, f64::from(r.x), f64::from(r.y))? {
                    Some((x, y)) => {
                        let pa = parent.allocation();
                        !(x + f64::from(r.width) < 0.0 || x > f64::from(pa.width) || y + f64::from(r.height) < 0.0 || y > f64::from(pa.height))
                    }
                    None => true,
                }
            }
            _ => true,
        };
        let w = self.widget();
        if w.is_child_visible() != visible { w.set_child_visible(visible)?; }
        Ok(())
    }

    // --- Menu model binding ---

    fn model_binding(&self) -> Option<Rc<ModelBinding>> { self.0.model_binding.borrow().clone() }

    fn model_stack(&self) -> Option<Stack> {
        let stack = self.model_binding()?.stack.borrow().clone()?;
        self.child()?.widget_state().shares_state_with(&stack.widget()).then_some(stack)
    }

    pub fn bind_model(&self, model: Option<&ApplicationMenu>, ns: Option<&str>) -> Result<(), ToolkitError> {
        self.bind_model_with_icons(model, ns, None)
    }

    pub fn bind_model_with_icons(
        &self,
        model: Option<&ApplicationMenu>,
        action_namespace: Option<&str>,
        icon_provider: Option<Rc<dyn ImageIconProvider>>,
    ) -> Result<(), ToolkitError> {
        self.live()?;
        if action_namespace.is_some_and(|ns| ns.is_empty() || !ns.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))) {
            return Err(pop_err(ErrorKind::InvalidText, "popover model: invalid namespace"));
        }
        let binding = model.map(|m| Rc::new(ModelBinding {
            model: m.clone(), namespace: action_namespace.map(str::to_owned), icon_provider,
            stack: RefCell::new(None), main: RefCell::new(None),
            widget_watches: RefCell::new(Vec::new()), group_watches: RefCell::new(Vec::new()),
            refreshing_actions: Cell::new(false), actions_dirty: Cell::new(false), separator_sync: RefCell::new(None),
        }));
        drop(self.0.model_binding.replace(binding));
        self.refresh_model()
    }

    pub fn refresh_model(&self) -> Result<(), ToolkitError> {
        self.live()?;
        let prev = self.child();
        self.set_child_body(None)?;
        if let Some(p) = prev { p.widget_state().destroy(); }
        let ctx = self.widget().get_style_context()?;
        let Some(binding) = self.model_binding() else { ctx.remove_class("menu"); return Ok(()); };
        binding.main.borrow_mut().take();
        let stack = make_menu_stack()?;
        self.set_child_body(Some(&OwnedWidget::new(stack.clone())))?;
        binding.stack.replace(Some(stack.clone()));
        let main = ModelSection::new_page(POPOVER_MAIN_PAGE, binding.namespace.clone())?;
        stack.add_named(OwnedWidget::new(main.outer.clone()), POPOVER_MAIN_PAGE.to_owned())?;
        binding.main.replace(Some(main.clone()));
        self.track_section(&binding, &main, &binding.model);
        self.add_model_items(&binding, &main, &binding.model, 0, binding.model.n_items())?;
        stack.set_visible_child_name(POPOVER_MAIN_PAGE)?;
        ctx.add_class("menu")?;
        self.refresh_model_actions()?;
        self.widget().queue_resize()?;
        Ok(())
    }

    fn reset_model_page(&self) -> Result<(), ToolkitError> {
        if let Some(stack) = self.model_stack() { stack.set_visible_child_name(POPOVER_MAIN_PAGE)?; }
        Ok(())
    }

    fn track_section(&self, binding: &Rc<ModelBinding>, section: &Rc<ModelSection>, model: &ApplicationMenu) {
        let (weak, src, tracked) = (self.downgrade(), Rc::downgrade(binding), Rc::downgrade(section));
        let h = model.connect_changed(move |change| {
            let (Some(p), Some(b), Some(s)) = (weak.upgrade(), src.upgrade(), tracked.upgrade()) else { return; };
            if p.model_binding().is_some_and(|cur| Rc::ptr_eq(&cur, &b)) {
                let _ = p.model_items_changed(&b, &s, change);
            }
        });
        section.watch.replace(Some(ModelWatch(model.clone(), h)));
    }

    fn model_items_changed(&self, binding: &Rc<ModelBinding>, section: &Rc<ModelSection>, change: &ApplicationMenuChange) -> Result<(), ToolkitError> {
        let stack = binding.stack.borrow().clone();
        let len = section.nodes.borrow().len();
        let pos = change.position.min(len);
        let rem = change.removed.min(len - pos);
        let retired: Vec<_> = section.nodes.borrow_mut().drain(pos..pos + rem).collect();
        for node in retired { section.retire_node(stack.as_ref(), node)?; }
        self.add_model_items(binding, section, &change.model, pos, change.added)?;
        self.refresh_model_actions()?;
        self.widget().queue_resize()?;
        Ok(())
    }

    fn add_model_items(&self, binding: &Rc<ModelBinding>, section: &Rc<ModelSection>, model: &ApplicationMenu, position: usize, count: usize) -> Result<(), ToolkitError> {
        for idx in position..position + count {
            let Some(entry) = model.entry(idx) else { break; };
            let node = self.build_model_node(binding, section, &entry)?;
            let slot = i32::try_from(idx).map_err(|_| pop_err(ErrorKind::Stale, "popover model: detached stack"))?;
            section.item_box.reorder_child(node.child(), slot)?;
            section.nodes.borrow_mut().insert(idx, node);
        }
        Ok(())
    }

    fn build_model_node(&self, binding: &Rc<ModelBinding>, section: &Rc<ModelSection>, entry: &ApplicationMenuEntry) -> Result<ModelNode, ToolkitError> {
        let (inner, icon) = entry.presented_entry();
        if let ApplicationMenuEntry::Section { label, model } = inner {
            let iconic = entry.attribute(|a| match a { ApplicationMenuAttribute::DisplayHint(h) => Some(h == "horizontal-buttons"), _ => None }).unwrap_or(false);
            let dir = entry.attribute(|a| match a { ApplicationMenuAttribute::TextDirection(d) => Some(*d), _ => None });
            let sep_widget = match label.as_deref() {
                Some(text) => {
                    let (heading, title, line) = (WidgetBox::new(BoxOrientation::Horizontal, 0), crate::widget::Label::new(text), crate::separator::Separator::new(BoxOrientation::Horizontal));
                    title.widget().get_style_context()?.add_class("separator")?;
                    title.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
                    line.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
                    heading.pack_start(OwnedWidget::new(title.clone()), false, false, 0)?;
                    heading.pack_start(OwnedWidget::new(line.clone()), true, true, 0)?;
                    for w in [title.widget(), &line.widget(), &heading.widget()] { w.show()?; }
                    OwnedWidget::new(heading)
                }
                None => {
                    let line = crate::separator::Separator::new(BoxOrientation::Horizontal);
                    line.widget().set_margin_top(POPOVER_SEPARATOR_MARGIN);
                    line.widget().set_margin_bottom(POPOVER_SEPARATOR_MARGIN);
                    line.widget().show()?;
                    OwnedWidget::new(line)
                }
            };
            let ns = crate::menu::linked_namespace(section.namespace.as_deref(), entry);
            let nested = ModelSection::new(&section.page_name, section.depth + 1, iconic, Some((sep_widget, label.is_some())), ns)?;
            if iconic {
                nested.item_box.set_orientation(BoxOrientation::Horizontal)?;
                nested.item_box.widget().get_style_context()?.add_class("linked")?;
                if let Some(d) = dir { nested.item_box.widget().set_direction(d)?; }
            }
            self.track_section(binding, &nested, model);
            self.add_model_items(binding, &nested, model, 0, model.n_items())?;
            let child = section.pack_node(OwnedWidget::new(nested.outer.clone()))?;
            return Ok(ModelNode::Section { section: nested, child });
        }
        let (label, named, target, submenu, hidden_when) = match inner {
            ApplicationMenuEntry::Item(i) => (i.label.as_str(), None, None, i.submenu.as_ref(), ApplicationMenuHideWhen::Never),
            ApplicationMenuEntry::NamedAction { label, action, target, submenu, hidden_when } => {
                (label.as_str(), Some(action.as_str()), target.clone(), submenu.as_ref(), *hidden_when)
            }
            _ => return Err(pop_err(ErrorKind::Stale, "popover model: detached stack")),
        };
        let namespaced = |n: &str| match &section.namespace { Some(ns) => format!("{ns}.{n}"), None => n.to_owned() };
        let stack = binding.stack.borrow().clone().ok_or(pop_err(ErrorKind::Stale, "popover model: detached stack"))?;
        let button = ModelButton::new()?;
        button.set_property("text", ModelButtonValue::Text(Some(label.to_owned())))?;
        button.set_menu_hosts(Some(&stack), Some(self));
        button.set_icon_provider(binding.icon_provider.clone())?;
        let iconic = section.iconic && submenu.is_none();
        let shown_icon = if iconic {
            entry.attribute(|a| match a { ApplicationMenuAttribute::VerbIcon(i) => Some(i.clone()), _ => None })
        } else { icon.cloned() };
        if let Some(i) = shown_icon { button.set_property("icon", ModelButtonValue::Icon(Some(i)))?; }
        if iconic {
            button.set_property("iconic", ModelButtonValue::Bool(true))?;
            button.set_property("centered", ModelButtonValue::Bool(true))?;
        }
        if let Some(name) = named {
            let activate = submenu.is_none();
            let w = button.widget();
            w.set_action_activation_guard(Rc::new(move || activate));
            w.set_action_name(Some(&namespaced(name)))?;
            w.set_action_target_value(target)?;
        }
        let page = match submenu {
            Some(model) => {
                button.set_property("menu-name", ModelButtonValue::Text(Some(label.to_owned())))?;
                let sub_action = entry.attribute(|a| match a { ApplicationMenuAttribute::SubmenuAction(s) => Some(namespaced(s)), _ => None });
                let ns = crate::menu::linked_namespace(section.namespace.as_deref(), entry);
                Some(self.build_submenu_page(binding, &stack, section, &button, label, icon, model, sub_action, ns)?)
            }
            None => None,
        };
        button.widget().show()?;
        let child = section.pack_node(OwnedWidget::new(button.clone()))?;
        Ok(ModelNode::Row { item: Rc::new(ModelItem { button, hidden_when, submenu: submenu.is_some() }), child, page })
    }

    #[allow(clippy::too_many_arguments)]
    fn build_submenu_page(
        &self,
        binding: &Rc<ModelBinding>,
        stack: &Stack,
        parent: &ModelSection,
        opener: &ModelButton,
        label: &str,
        icon: Option<&Arc<ImageGicon>>,
        model: &ApplicationMenu,
        submenu_action: Option<String>,
        namespace: Option<String>,
    ) -> Result<(Rc<ModelSection>, StackChildId), ToolkitError> {
        let sec = ModelSection::new_page(label, namespace)?;
        let back = ModelButton::new()?;
        back.set_property("text", ModelButtonValue::Text(Some(label.to_owned())))?;
        back.set_property("menu-name", ModelButtonValue::Text(Some(parent.page_name.clone())))?;
        back.set_property("inverted", ModelButtonValue::Bool(true))?;
        back.set_property("centered", ModelButtonValue::Bool(true))?;
        back.set_icon_provider(binding.icon_provider.clone())?;
        if let Some(i) = icon { back.set_property("icon", ModelButtonValue::Icon(Some(i.clone())))?; }
        back.set_menu_hosts(Some(stack), Some(self));
        back.widget().show()?;
        sec.outer.pack_start(OwnedWidget::new(back.clone()), false, false, 0)?;
        let child = stack.add_named(OwnedWidget::new(sec.outer.clone()), label.to_owned())?;
        for (from, to, shown) in [(opener, &back, true), (&back, opener, false)] {
            let (src, focus, act) = (from.widget().downgrade(), to.widget().downgrade(), submenu_action.clone());
            from.button().connect_clicked(move |_| {
                if let (Some(src), Some(focus)) = (src.upgrade(), focus.upgrade()) {
                    if let Some((prefix, name)) = act.as_deref().and_then(|a| a.split_once('.')) {
                        if let Ok(Some(g)) = src.get_action_group(prefix) {
                            if g.action_info(name).and_then(|i| i.state).is_some_and(|s| s.value().is::<bool>()) {
                                let _ = g.set_state(name, WidgetActionState::new(shown));
                            }
                        }
                    }
                    let _ = focus.grab_focus();
                }
            })?;
        }
        self.track_section(binding, &sec, model);
        self.add_model_items(binding, &sec, model, 0, model.n_items())?;
        Ok((sec, child))
    }

    pub fn refresh_model_actions(&self) -> Result<(), ToolkitError> {
        self.live()?;
        let Some(binding) = self.model_binding() else { return Ok(()); };
        binding.actions_dirty.set(true);
        if binding.refreshing_actions.replace(true) { return Ok(()); }
        let mut res = Ok(());
        while res.is_ok() && binding.actions_dirty.replace(false) {
            res = self.refresh_model_actions_once(&binding);
        }
        binding.refreshing_actions.set(false);
        res
    }

    fn refresh_model_actions_once(&self, binding: &Rc<ModelBinding>) -> Result<(), ToolkitError> {
        if self.model_stack().is_none() { return Err(pop_err(ErrorKind::Stale, "popover model: detached stack")); }
        let (items, pages) = binding.collect();
        let mut resolved = Vec::with_capacity(items.len());
        let (mut w_watches, mut g_watches) = (Vec::<(WeakWidgetState, HandlerId, HandlerId, HandlerId)>::new(), Vec::<(WidgetActionGroup, HandlerId)>::new());
        for item in &items {
            let w = item.button.widget();
            let (mut ancestry, mut cur) = (Vec::new(), Some(w.clone()));
            while let Some(node) = cur { cur = node.checked_container_parent()?; ancestry.push(node); }
            let name = w.get_action_name();
            let group = match name.as_deref().and_then(|n| n.split_once('.')) {
                Some((p, _)) => w.get_action_group(p)?,
                None => None,
            };
            for anc in &ancestry {
                if w_watches.iter().any(|x| x.0.upgrade().is_some_and(|e| e.shares_state_with(anc))) { continue; }
                let (w1, w2, w3) = (self.downgrade(), self.downgrade(), self.downgrade());
                w_watches.push((
                    anc.downgrade(),
                    anc.connect_action_binding_changed(move |_| { if let Some(p) = w1.upgrade() { let _ = p.refresh_model_actions(); } })?,
                    anc.connect_parent_lifecycle(WidgetParentLifecycleKind::ParentSet, true, move |_| { if let Some(p) = w2.upgrade() { let _ = p.refresh_model_actions(); } })?,
                    anc.connect_parent_lifecycle(WidgetParentLifecycleKind::HierarchyChanged, true, move |_| { if let Some(p) = w3.upgrade() { let _ = p.refresh_model_actions(); } })?,
                ));
            }
            if let Some(g) = &group {
                if !g_watches.iter().any(|(old, _)| old.same_group(g)) {
                    let weak = self.downgrade();
                    g_watches.push((g.clone(), g.connect_changed(move |_| { if let Some(p) = weak.upgrade() { let _ = p.refresh_model_actions(); } })));
                }
            }
            resolved.push((item, name, w.get_action_target_value(), group));
        }
        binding.clear_action_watches();
        *binding.widget_watches.borrow_mut() = w_watches;
        *binding.group_watches.borrow_mut() = g_watches;
        for (item, name, target, group) in resolved {
            let named = name.as_deref().and_then(|n| n.split_once('.'));
            let info = named.and_then(|(_, n)| group.as_ref()?.action_info(n));
            let state = info.as_ref().and_then(|i| i.state.as_ref());
            let (role, active) = match (state, target.as_deref()) {
                (Some(s), None) if s.value().is::<bool>() => (ModelButtonRole::Check, s.value().downcast_ref::<bool>() == Some(&true)),
                (Some(s), Some(t)) => (ModelButtonRole::Radio, s.matches(t)?),
                _ => (ModelButtonRole::Normal, false),
            };
            let enabled = named.is_none() || info.as_ref().is_some_and(|i| i.enabled && i.parameter.accepts(target.as_deref()));
            let visible = match item.hidden_when {
                ApplicationMenuHideWhen::Never => true,
                ApplicationMenuHideWhen::ActionMissing => info.is_some(),
                ApplicationMenuHideWhen::ActionDisabled => enabled,
            };
            if !item.submenu {
                item.button.set_property("role", ModelButtonValue::Role(role))?;
                item.button.set_property("active", ModelButtonValue::Bool(active))?;
            }
            let w = item.button.widget();
            w.set_sensitive(enabled)?;
            w.set_visible(visible)?;
        }
        for page in pages {
            let mut counted = 0;
            page.sync_separators(&mut counted)?;
        }
        self.schedule_separator_sync(binding);
        Ok(())
    }

    fn schedule_separator_sync(&self, binding: &Rc<ModelBinding>) {
        if binding.separator_sync.borrow().is_some() { return; }
        let Some(svc) = self.widget().current_event_runtime().ok().flatten().and_then(|rt| rt.timing_service().and_then(|s| s.upgrade())) else { return; };
        let (weak, src_binding) = (self.downgrade(), Rc::downgrade(binding));
        if let Ok(timer) = svc.idle_full(crate::context::HIGH_IDLE_PRIORITY, move || {
            if let (Some(p), Some(b)) = (weak.upgrade(), src_binding.upgrade()) {
                b.separator_sync.borrow_mut().take();
                if p.model_binding().is_some_and(|cur| Rc::ptr_eq(&cur, &b)) {
                    for page in b.collect().1 { let mut c = 0; let _ = page.sync_separators(&mut c); }
                }
            }
        }) {
            binding.separator_sync.replace(Some(timer));
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PopoverMenuValue { VisibleSubmenu(Option<String>) }

struct PopoverMenuInner { popover: Popover, stack: Stack, suppress_notify: Cell<usize>, stack_handler: Cell<Option<HandlerId>>, base_handler: Cell<Option<HandlerId>> }
impl Drop for PopoverMenuInner {
    fn drop(&mut self) {
        if let Some(h) = self.stack_handler.take() { self.stack.disconnect_property_notified(h); }
        if let Some(h) = self.base_handler.take() { self.popover.0.map_changed.disconnect(h); }
    }
}

#[derive(Clone)]
pub struct PopoverMenu(Rc<PopoverMenuInner>);
impl std::ops::Deref for PopoverMenu { type Target = Popover; fn deref(&self) -> &Popover { &self.0.popover } }
impl WidgetObject for PopoverMenu {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.stack.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let mut children = vec![OwnedWidget::new(self.0.stack.clone())];
        children.extend(self.0.stack.forall_children()?);
        Ok(children)
    }
}

impl PopoverMenu {
    pub fn new() -> Result<Self, ToolkitError> {
        let popover = Popover::new(None)?;
        popover.widget().set_constructed_type("GtkPopoverMenu", "popover");
        let stack = make_menu_stack()?;
        popover.set_child(Some(&OwnedWidget::new(stack.clone())))?;
        popover.widget().get_style_context()?.add_class("menu")?;
        let menu = Self(Rc::new(PopoverMenuInner {
            popover, stack, suppress_notify: Cell::new(0), stack_handler: Cell::new(None), base_handler: Cell::new(None),
        }));
        let (w0, w1, w2) = (Rc::downgrade(&menu.0), Rc::downgrade(&menu.0), Rc::downgrade(&menu.0));
        menu.widget().set_owned_body_capture(move || w0.upgrade().map(|i| OwnedWidget::new(PopoverMenu(i))))?;
        menu.0.stack_handler.set(Some(menu.0.stack.connect_property_notified(move |c| {
            if c.property == StackProperty::VisibleChildName {
                if let Some(m) = w1.upgrade().map(PopoverMenu) {
                    if m.0.suppress_notify.get() == 0 && m.menu_live().is_ok() { m.widget().notify_property("visible-submenu"); }
                }
            }
        })));
        menu.0.base_handler.set(Some(menu.0.popover.0.map_changed.connect(move |_| {
            if let Some(m) = w2.upgrade().map(PopoverMenu) { let _ = m.open_submenu(POPOVER_MAIN_PAGE); }
        })));
        Ok(menu)
    }

    fn menu_live(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if !self.0.popover.child().is_some_and(|c| c.widget_state().shares_state_with(&self.0.stack.widget())) {
            return Err(pop_err(ErrorKind::Stale, "popover menu: detached stack"));
        }
        Ok(())
    }

    pub fn stack(&self) -> Stack { self.0.stack.clone() }
    pub fn visible_submenu(&self) -> Option<String> { self.0.stack.visible_child_name() }
    pub fn property(&self) -> PopoverMenuValue { PopoverMenuValue::VisibleSubmenu(self.visible_submenu()) }
    pub fn set_property(&self, value: PopoverMenuValue) -> Result<(), ToolkitError> {
        match value { PopoverMenuValue::VisibleSubmenu(name) => self.set_visible_submenu(name.as_deref()) }
    }
    pub fn open_submenu(&self, name: &str) -> Result<(), ToolkitError> {
        self.menu_live()?;
        if name.contains('\0') { return Err(pop_err(ErrorKind::InvalidText, "popover menu: invalid name")); }
        if self.0.stack.child_by_name(name).is_some() { self.0.stack.set_visible_child_name(name)?; }
        Ok(())
    }
    pub fn set_visible_submenu(&self, name: Option<&str>) -> Result<(), ToolkitError> {
        self.menu_live()?;
        let s = &self.0.suppress_notify;
        s.set(s.get() + 1);
        let res = name.map_or(Ok(()), |n| self.open_submenu(n));
        s.set(s.get() - 1);
        if s.get() == 0 { self.menu_live()?; self.widget().notify_property("visible-submenu"); }
        res
    }
    pub fn add(&self, child: OwnedWidget) -> Result<StackChildId, ToolkitError> {
        self.menu_live()?;
        let name = if self.0.stack.child_by_name(POPOVER_MAIN_PAGE).is_some() { "submenu" } else { POPOVER_MAIN_PAGE };
        Ok(self.0.stack.add_named(child, name.to_owned())?)
    }
    pub fn remove_page(&self, page: StackChildId) -> Result<(), ToolkitError> { self.menu_live()?; self.0.stack.remove(page)?; Ok(()) }
    pub fn set_page_submenu(&self, page: StackChildId, name: Option<&str>) -> Result<(), ToolkitError> { self.menu_live()?; self.0.stack.set_child_name(page, name.map(str::to_owned))?; Ok(()) }
    pub fn set_page_position(&self, page: StackChildId, pos: i32) -> Result<(), ToolkitError> { self.menu_live()?; self.0.stack.set_child_position(page, pos)?; Ok(()) }
}
