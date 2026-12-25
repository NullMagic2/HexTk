//! Module: hex_toolkit.expander
//! Purpose: Own an expandable content/title pair and box-gadget geometry.

use crate::container::{
    CssBoxExtents, create_widget_child_window, destroy_widget_child_window,
    draw_container_children, draw_css_box, draw_css_outline, draw_css_style_box, wait_window,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GDK_BUTTON_PRIMARY, GdkEventMask, GdkEventPayload, GdkNotifyType};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::layout::MAX_PIXEL_COUNT;
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    Label, PropertyChange, WidgetChange, WidgetClass, WidgetDragDestinationEvent, WidgetDragLeave,
    WidgetDraw, WidgetError, WidgetEvent, WidgetFocusDirection, WidgetFocusRequest,
    WidgetNativeClassFuture, WidgetState, WidgetStateFlags, WidgetStateFlagsChange,
};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection,
    WidgetRequestMode,
};
use crate::widget_object::{
    OwnedWidget, WidgetActivationConnection, WidgetActivationObserver, WidgetActivationReceipt,
    WidgetObject,
};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub const EXPANDER_SLOT_COUNT: usize = 2;
const DEFAULT_ARROW_SIZE: u32 = 12;
const DRAG_EXPAND_TIMEOUT_MS: u64 = 500;
const TITLE_NODE: &str = "title";
const ARROW_NODE: &str = "arrow";
const ARROW_CLASS: &str = "horizontal";
const ARROW_LINE_WIDTH: f64 = 1.0;
const ARROW_MINIMUM_DIAMETER: f64 = 3.0;

#[inline]
fn invalid_req() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request")
}
#[inline]
fn overflow_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "expander: arithmetic overflow")
}
#[inline]
fn destroyed_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExpanderSlot { Content, Label }

impl ExpanderSlot {
    fn index(self) -> usize { match self { Self::Content => 0, Self::Label => 1 } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ChangeKind {
    Slot(ExpanderSlot), Expanded, Spacing, LabelFill, ResizeToplevel, UseUnderline, UseMarkup, Direction,
}

crate::define_property_enum! {
    pub enum ExpanderProperty {
        Expanded => "expanded",
        Label => "label",
        LabelWidget => "label-widget",
        LabelFill => "label-fill",
        ResizeToplevel => "resize-toplevel",
        Spacing => "spacing",
        UseUnderline => "use-underline",
        UseMarkup => "use-markup",
    }
}

#[derive(Clone)]
pub struct ExpanderActivation { pub expander: Expander }

struct Child { object: OwnedWidget, handler: HandlerId }
impl Child { fn widget(&self) -> WidgetState { self.object.widget_state() } }

struct State {
    children: [Option<Child>; EXPANDER_SLOT_COUNT],
    expanded: bool,
    use_underline: bool,
    use_markup: bool,
    spacing: u32,
    label_fill: bool,
    resize_toplevel: bool,
    direction: WidgetLayoutDirection,
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    activated: Signal<ExpanderActivation>,
    widget: WidgetState,
    state: RefCell<State>,
    base_handler: RefCell<Option<HandlerId>>,
    event_window: RefCell<Option<GdkWindow>>,
    title_border: Cell<GdkRectangle>,
    prelight: Cell<bool>,
    press: RefCell<Option<crate::gesture::Gesture>>,
    expand_timer: RefCell<Option<crate::context::RuntimeTimer>>,
    class_error: RefCell<Option<ToolkitError>>,
}

impl Inner {
    fn release(&self, child: Child, destroy: bool) {
        let w = child.widget();
        w.disconnect_changed(child.handler);
        w.release_container_parent(self.owner);
        if destroy { w.destroy(); }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.get_mut().take() { self.widget.disconnect_changed(h); }
        if let Some(p) = self.press.get_mut().take() { let _ = p.controller().detach(); }
        for c in std::mem::take(&mut self.state.get_mut().children).into_iter().flatten() {
            self.release(c, false);
        }
    }
}

#[derive(Clone)]
pub struct Expander { inner: Rc<Inner> }

crate::impl_rc_handle!(Expander => Inner, inner);
pub type WeakExpander = crate::handle::WeakHandle<Expander>;

impl Default for Expander { fn default() -> Self { Self::with_class() } }

impl WidgetObject for Expander {
    fn activation_signal(&self) -> Option<&'static str> { Some("activate") }
    fn emit_activation(&self) -> Option<WidgetActivationReceipt> {
        Some(WidgetActivationReceipt::new(self.activate()))
    }
    fn connect_action_activation(&self, cb: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
        let src = self.clone();
        let h = self.connect_activate(move |_| cb());
        Ok(Some(WidgetActivationConnection::new(self.widget(), move || { src.disconnect_activate(h); })))
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if self.child(ExpanderSlot::Content).is_some() {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget child addition: refused"));
        }
        self.set_child(ExpanderSlot::Content, Some(child.clone())).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let target = child.widget_state();
        let slot = [ExpanderSlot::Content, ExpanderSlot::Label].into_iter()
            .find(|s| self.child(*s).is_some_and(|e| e.widget_state().shares_state_with(&target)))
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.set_child(slot, None).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        Ok(self.inner.state.borrow().children.iter().flatten().map(|c| c.object.clone()).collect())
    }
}

fn notified_properties(kind: ChangeKind) -> &'static [ExpanderProperty] {
    match kind {
        ChangeKind::Expanded => &[ExpanderProperty::Expanded],
        ChangeKind::Spacing => &[ExpanderProperty::Spacing],
        ChangeKind::LabelFill => &[ExpanderProperty::LabelFill],
        ChangeKind::ResizeToplevel => &[ExpanderProperty::ResizeToplevel],
        ChangeKind::UseUnderline => &[ExpanderProperty::UseUnderline],
        ChangeKind::UseMarkup => &[ExpanderProperty::UseMarkup],
        ChangeKind::Slot(ExpanderSlot::Label) => &[ExpanderProperty::Label, ExpanderProperty::LabelWidget],
        ChangeKind::Slot(ExpanderSlot::Content) | ChangeKind::Direction => &[],
    }
}

impl Expander {
    fn with_class() -> Self {
        let exp = Self {
            inner: Rc::new_cyclic(|weak| {
                let widget = WidgetState::with_builtin_class(Rc::new(ExpanderWidgetClass(weak.clone())), "GtkExpander", "expander");
                let direction = widget.direction();
                Inner {
                    owner: OwnerId::new(), activated: Signal::new(), widget,
                    state: RefCell::new(State {
                        children: [None, None], expanded: false, use_underline: false,
                        use_markup: false, spacing: 0, label_fill: false, resize_toplevel: false, direction,
                    }),
                    base_handler: RefCell::new(None), event_window: RefCell::new(None),
                    title_border: Cell::new(GdkRectangle::default()), prelight: Cell::new(false),
                    press: RefCell::new(None), expand_timer: RefCell::new(None), class_error: RefCell::new(None),
                }
            }),
        };
        let w = exp.widget();
        w.set_can_focus(true).expect("fresh focusable expander");
        w.drag_dest_set(crate::widget::WidgetDragDefaults::new(0).expect("empty drag defaults"), None, crate::gdk_drag::GdkDragActions::new([]))
            .expect("fresh expander drag destination");
        w.drag_dest_set_track_motion(true).expect("fresh expander drag motion");
        exp.install_press_gesture().expect("fresh expander title gesture");
        let body_src = exp.downgrade();
        w.set_owned_body_capture(move || body_src.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let weak = exp.downgrade();
        let h = w.connect_changed(move |c| {
            let Some(e) = weak.upgrade() else { return; };
            if matches!(c, WidgetChange::Destroyed) { e.destroy_children(); } else {
                let _ = e.widget().queue_resize();
                let _ = e.widget().queue_draw();
            }
        }).expect("new expander state is live");
        exp.inner.base_handler.replace(Some(h));
        exp
    }

    pub fn new(label: Option<&str>) -> Result<Self, ToolkitError> {
        let e = Self::default();
        if let Some(label) = label { e.set_label(Some(label))?; }
        Ok(e)
    }
    pub fn new_with_mnemonic(label: Option<&str>) -> Result<Self, ToolkitError> {
        let e = Self::new(label)?;
        e.set_use_underline(true)?;
        Ok(e)
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakExpander { crate::handle::RcHandle::downgrade(self) }
    pub fn child(&self, slot: ExpanderSlot) -> Option<OwnedWidget> {
        self.inner.state.borrow().children[slot.index()].as_ref().map(|c| c.object.clone())
    }
    pub fn label(&self) -> Option<String> {
        self.child(ExpanderSlot::Label)?.downcast_ref::<Label>().map(Label::label)
    }
    pub fn label_widget(&self) -> Option<OwnedWidget> { self.child(ExpanderSlot::Label) }
    pub fn expanded(&self) -> bool { self.inner.state.borrow().expanded }
    pub fn spacing(&self) -> u32 { self.inner.state.borrow().spacing }
    pub fn label_fill(&self) -> bool { self.inner.state.borrow().label_fill }
    pub fn resize_toplevel(&self) -> bool { self.inner.state.borrow().resize_toplevel }
    pub fn use_underline(&self) -> bool { self.inner.state.borrow().use_underline }
    pub fn use_markup(&self) -> bool { self.inner.state.borrow().use_markup }
    pub fn direction(&self) -> WidgetLayoutDirection { self.inner.state.borrow().direction }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }

    fn publish(&self, kind: ChangeKind, resize: bool, visibility: Option<(WidgetState, PropertyChange<bool>)>) {
        if resize { let _ = self.widget().queue_resize(); }
        if !matches!(kind, ChangeKind::UseMarkup | ChangeKind::UseUnderline | ChangeKind::ResizeToplevel) {
            let _ = self.widget().queue_draw();
        }
        if kind == ChangeKind::Expanded { self.request_toplevel_resize(); }
        if let Some((w, change)) = visibility { w.emit_child_visible_change(change); }
        let _freeze = self.widget().freeze_notify();
        for p in notified_properties(kind).iter().rev() { self.widget().notify_property(p.name()); }
    }

    fn update(&self, kind: ChangeKind, edit: impl FnOnce(&mut State) -> bool) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Err(destroyed_err()); }
        let (resize, visibility) = {
            let mut st = self.inner.state.borrow_mut();
            if !edit(&mut st) { return Ok(()); }
            let content = st.children[ExpanderSlot::Content.index()].as_ref().map(Child::widget);
            let label_present = st.children[ExpanderSlot::Label.index()].is_some();
            let vis = match (&content, kind) {
                (Some(w), ChangeKind::Expanded) => w.commit_child_visible_for_parent(self.inner.owner, st.expanded)?.map(|c| (w.clone(), c)),
                _ => None,
            };
            let resize = match kind {
                ChangeKind::ResizeToplevel | ChangeKind::UseMarkup | ChangeKind::UseUnderline => false,
                ChangeKind::Expanded => content.is_some(),
                ChangeKind::LabelFill => label_present,
                _ => true,
            };
            (resize, vis)
        };
        self.publish(kind, resize, visibility);
        Ok(())
    }

    pub fn set_use_underline(&self, enabled: bool) -> Result<(), ToolkitError> { self.set_label_policy(enabled, false) }
    pub fn set_use_markup(&self, enabled: bool) -> Result<(), ToolkitError> { self.set_label_policy(enabled, true) }

    fn set_label_policy(&self, enabled: bool, markup: bool) -> Result<(), ToolkitError> {
        if (if markup { self.use_markup() } else { self.use_underline() }) == enabled { return Ok(()); }
        if let Some(l) = self.child(ExpanderSlot::Label).as_ref().and_then(|l| l.downcast_ref::<Label>()) {
            if markup { l.set_use_markup(enabled)?; } else { l.set_use_underline(enabled)?; }
        }
        if markup {
            self.update(ChangeKind::UseMarkup, |s| std::mem::replace(&mut s.use_markup, enabled) != enabled)
        } else {
            self.update(ChangeKind::UseUnderline, |s| std::mem::replace(&mut s.use_underline, enabled) != enabled)
        }
    }

    fn adopt(&self, slot: ExpanderSlot, object: &OwnedWidget) -> Result<(Child, Option<PropertyChange<bool>>), ToolkitError> {
        let w = object.widget_state();
        w.claim_container_parent(self.inner.owner, &self.widget())?;
        let weak = self.downgrade();
        let handler = match w.connect_changed(move |c| { if let Some(e) = weak.upgrade() { e.child_changed(slot, c); } }) {
            Ok(h) => h,
            Err(e) => { w.release_container_parent(self.inner.owner); return Err(e); }
        };
        let child = Child { object: object.clone(), handler };
        if slot != ExpanderSlot::Content { return Ok((child, None)); }
        match w.commit_child_visible_for_parent(self.inner.owner, self.expanded()) {
            Ok(c) => Ok((child, c)),
            Err(e) => { self.inner.release(child, false); Err(e) }
        }
    }

    fn child_changed(&self, slot: ExpanderSlot, change: &WidgetChange) {
        if matches!(change, WidgetChange::Destroyed) { let _ = self.set_child(slot, None); return; }
        let vis = self.child(ExpanderSlot::Content).filter(|_| slot == ExpanderSlot::Content).and_then(|c| {
            let w = c.widget_state();
            w.commit_child_visible_for_parent(self.inner.owner, self.expanded()).ok()?.map(|ch| (w, ch))
        });
        let _ = self.widget().queue_resize();
        let _ = self.widget().queue_draw();
        if let Some((w, ch)) = vis { w.emit_child_visible_change(ch); }
    }

    pub fn set_child(&self, slot: ExpanderSlot, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        let same = match (self.child(slot), &object) {
            (None, None) => true,
            (Some(old), Some(new)) => old.widget_state().shares_state_with(&new.widget_state()),
            _ => false,
        };
        if same { return Ok(()); }
        let mut transitions = Vec::new();
        if let Some(old) = self.child(slot).map(|o| o.widget_state()).filter(|o| !o.is_destroyed()) {
            transitions.push(old.prepare_parent_transition(None)?);
        }
        if let Some(obj) = &object {
            transitions.push(obj.widget_state().prepare_parent_transition(Some(&self.widget()))?);
        }
        let (replacement, vis) = match &object {
            Some(obj) => {
                let (c, v) = self.adopt(slot, obj)?;
                (Some(c), v.map(|ch| (obj.widget_state(), ch)))
            }
            None => (None, None),
        };
        let retired = std::mem::replace(&mut self.inner.state.borrow_mut().children[slot.index()], replacement);
        if let Some(c) = retired { self.inner.release(c, false); }
        let published: Vec<_> = transitions.into_iter().map(|t| t.publish_now()).collect();
        self.publish(ChangeKind::Slot(slot), true, vis);
        for r in published { r.map_err(ToolkitError::into_widget_error)?; }
        Ok(())
    }

    pub fn set_label_widget(&self, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        self.set_child(ExpanderSlot::Label, object)
    }

    pub fn set_label(&self, text: Option<&str>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let obj = match text {
            Some(text) => {
                let l = Label::new(text);
                l.set_use_underline(self.use_underline())?;
                l.set_use_markup(self.use_markup())?;
                l.widget().set_visible(true)?;
                Some(OwnedWidget::new(l))
            }
            None => None,
        };
        self.set_label_widget(obj)?;
        self.widget().notify_property(ExpanderProperty::Label.name());
        Ok(())
    }

    pub fn set_expanded(&self, v: bool) -> Result<(), ToolkitError> {
        self.update(ChangeKind::Expanded, |s| std::mem::replace(&mut s.expanded, v) != v)
    }
    pub fn set_spacing(&self, spacing: u32) {
        let v = spacing.min(MAX_PIXEL_COUNT);
        let _ = self.update(ChangeKind::Spacing, |s| std::mem::replace(&mut s.spacing, v) != v);
    }
    pub fn set_label_fill(&self, v: bool) -> Result<(), ToolkitError> {
        self.update(ChangeKind::LabelFill, |s| std::mem::replace(&mut s.label_fill, v) != v)
    }
    pub fn set_resize_toplevel(&self, v: bool) -> Result<(), ToolkitError> {
        self.update(ChangeKind::ResizeToplevel, |s| std::mem::replace(&mut s.resize_toplevel, v) != v)
    }
    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), ToolkitError> {
        self.update(ChangeKind::Direction, |s| std::mem::replace(&mut s.direction, d) != d)
    }

    pub fn activate(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        self.emit_activate()
    }
    pub fn emit_activate(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Err(destroyed_err()); }
        self.inner.activated.emit(&ExpanderActivation { expander: self.clone() });
        if self.widget().is_destroyed() { return Err(destroyed_err()); }
        self.set_expanded(!self.expanded())
    }

    crate::signal_methods! {
        pub connect connect_activate(&ExpanderActivation) => [inner.activated];
        pub disconnect disconnect_activate => [inner.activated];
    }

    fn destroy_children(&self) {
        let children = std::mem::take(&mut self.inner.state.borrow_mut().children);
        for c in children.into_iter().flatten() { self.inner.release(c, true); }
        self.inner.activated.disconnect_all();
    }

    fn request_toplevel_resize(&self) {
        let Some(content) = self.child(ExpanderSlot::Content) else { return; };
        if !self.resize_toplevel() || !self.widget().get_realized() { return; }
        let Ok(Some(win)) = self.widget().containing_window() else { return; };
        if !win.widget().get_realized() { return; }
        let cw = content.widget_state();
        let alloc = cw.allocation();
        let expanded = self.expanded();
        let delta = if expanded {
            let Ok(r) = cw.preferred_axis(WidgetLayoutAxis::Vertical, alloc.width) else { return; };
            r.minimum
        } else { alloc.height.saturating_neg() };
        let (Some(ctx), Some(native)) = (win.widget_work_context(), win.native_adapter()) else { return; };
        let weak = self.downgrade();
        ctx.spawn_local(async move {
            let Ok((w, h)) = native.get_size().await else { return; };
            if weak.upgrade().is_some_and(|e| e.expanded() == expanded && e.widget().get_realized()) {
                let _ = native.resize(w, h + f64::from(delta)).await;
            }
        });
    }

    fn install_press_gesture(&self) -> Result<(), crate::event_controller::ControllerError> {
        let press = crate::gesture::GestureMultiPress::new(&self.widget())?.gesture();
        press.set_button(GDK_BUTTON_PRIMARY);
        press.set_touch_only(false);
        press.controller().set_propagation_phase(crate::event_controller::PropagationPhase::Bubble)?;
        let weak = self.downgrade();
        press.connect_released(move |_| {
            if let Some(e) = weak.upgrade().filter(|e| e.inner.prelight.get()) {
                let _ = e.widget().activate();
            }
        });
        self.inner.press.replace(Some(press));
        Ok(())
    }

    fn node_styles(&self) -> Result<ExpanderStyles, ToolkitError> {
        let se = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {e:?}"));
        let w = self.widget();
        w.ensure_computed_style().map_err(se)?;
        let ctx = w.get_style_context().map_err(se)?;
        let flags = w.get_state_flags().bits();
        let pre = WidgetStateFlags::PRELIGHT.bits();
        let t_bits = if self.inner.prelight.get() { flags | pre } else { flags & !pre };
        let chk = WidgetStateFlags::CHECKED.bits();
        let a_bits = if self.expanded() { t_bits | chk } else { t_bits & !chk };
        let tf = WidgetPathState::from_bits(t_bits).map_err(|_| invalid_req())?;
        let af = WidgetPathState::from_bits(a_bits).map_err(|_| invalid_req())?;
        let title = ctx.capture().and_then(|c| c.child(TITLE_NODE, &[], tf)).map_err(se)?.computed();
        let arrow = ctx.capture().and_then(|c| c.child(TITLE_NODE, &[], tf))
            .and_then(|c| c.child(ARROW_NODE, &[ARROW_CLASS], af)).map_err(se)?.computed();
        Ok(ExpanderStyles { title, arrow })
    }

    fn class_operation(&self) -> Result<(Operation, ExpanderStyles), ToolkitError> {
        let styles = self.node_styles()?;
        let ext = CssBoxExtents::of_style(&styles.arrow)?;
        let arrow_req = |axis, min: u32| -> Result<Req, ToolkitError> {
            let sz = if min > 0 { min } else { DEFAULT_ARROW_SIZE } as i32;
            let o = ext.request(axis, WidgetAxisSize { minimum: sz, natural: sz })?;
            Ok(Req { minimum: o.minimum.max(0) as u32, natural: o.natural.max(0) as u32, baselines: None, expand: false })
        };
        let op = Operation {
            children: [self.child(ExpanderSlot::Content), self.child(ExpanderSlot::Label)],
            expanded: self.expanded(),
            direction: self.direction(),
            arrow_h: arrow_req(WidgetLayoutAxis::Horizontal, styles.arrow.minimum_width)?,
            arrow_v: arrow_req(WidgetLayoutAxis::Vertical, styles.arrow.minimum_height)?,
            title_box: CssBoxExtents::of_style(&styles.title)?,
            cache: Vec::new(),
        };
        Ok((op, styles))
    }

    fn measure_class(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<(WidgetAxisSize, Option<WidgetBaselines>), ToolkitError> {
        let root = CssBoxExtents::of(&self.widget())?;
        let counter = match axis { WidgetLayoutAxis::Horizontal => WidgetLayoutAxis::Vertical, WidgetLayoutAxis::Vertical => WidgetLayoutAxis::Horizontal };
        let inner = root.content_constraint(counter, for_size);
        let (mut op, _) = self.class_operation()?;
        let req = op.query(Node::Root, axis, (inner >= 0).then_some(inner as u32)).map_err(|_| invalid_req())?;
        let size = root.request(axis, WidgetAxisSize { minimum: req.minimum as i32, natural: req.natural as i32 })?;
        let baselines = req.baselines.map(|b| WidgetBaselines { minimum: root.outer_baseline(b.minimum), natural: root.outer_baseline(b.natural) });
        Ok((size, baselines))
    }

    fn class_geometry(&self, allocation: GdkRectangle) -> Result<(Geometry, ExpanderStyles), ToolkitError> {
        let content = CssBoxExtents::of(&self.widget())?.content_box(allocation);
        let de = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)));
        let bounds = PixelRect::new(i64::from(content.x), i64::from(content.y), content.width.max(0) as u32, content.height.max(0) as u32).map_err(de)?;
        let (mut op, styles) = self.class_operation()?;
        Ok((op.geometry(bounds).map_err(de)?, styles))
    }

    fn allocate_class(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        self.widget().set_allocation(allocation)?;
        let (geom, styles) = self.class_geometry(allocation)?;
        for (slot, placed) in [(ExpanderSlot::Label, geom.label), (ExpanderSlot::Content, geom.content)] {
            if let (Some(c), Some(b)) = (self.child(slot), placed) {
                c.widget_state().size_allocate_with_baseline(gdk_rect(b)?, -1)?;
            }
        }
        let m = styles.title.margin;
        let t = gdk_rect(geom.title)?;
        let border = GdkRectangle {
            x: t.x.saturating_add(m.left as i32),
            y: t.y.saturating_add(m.top as i32),
            width: (t.width - m.left as i32 - m.right as i32).max(0),
            height: (t.height - m.top as i32 - m.bottom as i32).max(0),
        };
        self.inner.title_border.set(border);
        let win = self.inner.event_window.borrow().clone();
        if let Some(w) = win {
            wait_window(&w, w.move_resize(f64::from(border.x), f64::from(border.y), f64::from(border.width), f64::from(border.height)))
                .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        }
        Ok(())
    }

    fn draw_class(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let w = self.widget();
        let alloc = w.allocation();
        draw_css_box(&w, &draw.context, alloc)?;
        let (geom, styles) = self.class_geometry(alloc)?;
        let title = gdk_rect(geom.title)?;
        draw_css_style_box(styles.title.clone(), &draw.context, title)?;
        let arrow = gdk_rect(geom.arrow)?;
        draw_css_style_box(styles.arrow.clone(), &draw.context, arrow)?;
        let content = CssBoxExtents::of_style(&styles.arrow)?.content_box(arrow);
        self.draw_arrow(draw, content, styles.arrow.color)?;
        let handled = draw_container_children(draw)?;
        if w.has_visible_focus()? { draw_css_outline(&styles.title, &draw.context, title)?; }
        Ok(handled)
    }

    fn draw_arrow(&self, draw: &WidgetDraw, area: GdkRectangle, color: crate::color::ProfiledColor) -> Result<(), ToolkitError> {
        if area.width <= 0 || area.height <= 0 { return Ok(()); }
        let (w, h) = (f64::from(area.width), f64::from(area.height));
        let prog = if self.expanded() { 1.0 } else { 0.0 };
        let rtl = self.direction() == WidgetLayoutDirection::RightToLeft;
        let q = std::f64::consts::FRAC_PI_2;
        let angle = if rtl { std::f64::consts::PI - q * prog } else { q * prog };
        let overshoot = (0.5 + ARROW_LINE_WIDTH / 2.0 / (std::f64::consts::PI / 8.0).tan()).ceil() - 0.5;
        let mut diam = (w - 2.0 * overshoot).max(ARROW_MINIMUM_DIAMETER).trunc();
        diam -= 1.0 - (diam + ARROW_LINE_WIDTH) % 2.0;
        let r = diam / 2.0;
        let vx = (w / 2.0 - (r + ARROW_LINE_WIDTH) / 2.0).floor() + (r + ARROW_LINE_WIDTH) / 2.0;
        let vy = h / 2.0 - 0.5;
        let hx = w / 2.0 - 0.5;
        let hy = (h / 2.0 - (r + ARROW_LINE_WIDTH) / 2.0).floor() + (r + ARROW_LINE_WIDTH) / 2.0;
        let (cx, cy) = (vx * (1.0 - prog) + hx * prog, vy * (1.0 - prog) + hy * prog);
        let (sin, cos) = angle.sin_cos();
        let grown = grow_triangle([(-r / 2.0, -r), (r / 2.0, 0.0), (-r / 2.0, r)], ARROW_LINE_WIDTH / 2.0);
        let pts = grown.map(|(x, y)| (f64::from(area.x) + cx + x * cos - y * sin, f64::from(area.y) + cy + x * sin + y * cos));
        let de = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)));
        let fill = crate::widget_paint::polygon_fill(&pts, color, crate::vector_path::FlattenOptions::default()).map_err(de)?;
        draw.context.paint_vector_fills(&[crate::vector_render::VectorClippedFill { fill, clip: None }]).map_err(de)
    }

    fn realize_class(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        widget.realize_default()?;
        let parent = widget.get_parent_window()?
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let events = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE)
            .union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY);
        let win = create_widget_child_window(widget, &parent, self.inner.title_border.get(), events, true)?;
        self.inner.event_window.replace(Some(win));
        Ok(())
    }

    fn crossing(&self, event: &WidgetEvent, entered: bool) {
        let inferior = matches!(event.event.payload(), GdkEventPayload::Crossing { detail, .. } if *detail == GdkNotifyType::Inferior as u32);
        let matches_win = match (self.inner.event_window.borrow().as_ref(), event.event.get_window()) {
            (Some(w), Some(t)) => t.native_id() == u64::from(w.native_window().id()),
            _ => false,
        };
        if !matches_win || inferior { return; }
        self.inner.prelight.set(entered);
        if let Some(l) = self.child(ExpanderSlot::Label) {
            let lw = l.widget_state();
            let _ = if entered { lw.set_state_flags(WidgetStateFlags::PRELIGHT, false) } else { lw.unset_state_flags(WidgetStateFlags::PRELIGHT) };
        }
        let _ = self.widget().queue_draw();
    }

    fn focus_class(&self, dir: WidgetFocusDirection) -> Result<bool, WidgetError> {
        let w = self.widget();
        let owner_for = |s: FocusSite| match s {
            FocusSite::Label => self.child(ExpanderSlot::Label).map(|c| c.widget_state()),
            FocusSite::Child => self.child(ExpanderSlot::Content).map(|c| c.widget_state()),
            _ => None,
        };
        let focused = w.containing_window()?.and_then(|win| win.get_focus()).map(|f| f.widget_state());
        let mut site = FocusSite::None;
        if let Some(f) = focused {
            for cand in [FocusSite::Label, FocusSite::Child] {
                if let Some(o) = owner_for(cand) {
                    if o.shares_state_with(&f) || f.is_ancestor(&o)? {
                        if o.child_focus(dir)? { return Ok(true); }
                        site = cand;
                    }
                }
            }
            if site == FocusSite::None && f.shares_state_with(&w) { site = FocusSite::Widget; }
        }
        let ltr = w.direction() != WidgetLayoutDirection::RightToLeft;
        loop {
            site = next_focus_site(site, dir, ltr);
            let ok = match site {
                FocusSite::None => return Ok(false),
                FocusSite::Widget => { w.grab_focus()?; true }
                FocusSite::Label => owner_for(site).map_or(Ok(false), |l| l.child_focus(dir))?,
                FocusSite::Child => owner_for(site).filter(|c| c.is_child_visible()).map_or(Ok(false), |c| c.child_focus(dir))?,
            };
            if ok { return Ok(true); }
        }
    }
}

#[derive(Clone, Copy)]
struct Req { minimum: u32, natural: u32, baselines: Option<WidgetBaselines>, expand: bool }
impl Req { const ZERO: Self = Self { minimum: 0, natural: 0, baselines: None, expand: false }; }

struct Geometry { title: PixelRect, arrow: PixelRect, label: Option<PixelRect>, content: Option<PixelRect> }
struct ExpanderStyles { title: crate::css::CssComputedStyle, arrow: crate::css::CssComputedStyle }

#[derive(Clone, Copy, Eq, PartialEq)]
enum Node { Root, Title, Arrow, Child(ExpanderSlot) }

struct Operation {
    children: [Option<OwnedWidget>; EXPANDER_SLOT_COUNT],
    expanded: bool,
    direction: WidgetLayoutDirection,
    arrow_h: Req,
    arrow_v: Req,
    title_box: CssBoxExtents,
    cache: Vec<((Node, WidgetLayoutAxis, Option<u32>), Req)>,
}

fn checked_extent(v: i64) -> Result<u32, ToolkitError> {
    if !(0..=i64::from(MAX_PIXEL_COUNT)).contains(&v) { Err(overflow_err()) } else { Ok(v as u32) }
}
fn add_origin(o: i64, off: u32) -> Result<i64, ToolkitError> {
    o.checked_add(i64::from(off)).ok_or_else(overflow_err)
}

impl Operation {
    fn title_extra(&self, axis: WidgetLayoutAxis) -> u32 {
        match axis { WidgetLayoutAxis::Horizontal => self.title_box.left + self.title_box.right, WidgetLayoutAxis::Vertical => self.title_box.top + self.title_box.bottom }.max(0) as u32
    }
    fn rtl(&self) -> bool { self.direction == WidgetLayoutDirection::RightToLeft }
    fn visible(&self, slot: ExpanderSlot) -> bool {
        self.children[slot.index()].as_ref().is_some_and(|c| {
            let w = c.widget_state();
            w.is_visible() && w.is_child_visible() && !w.is_destroyed()
        })
    }
    fn nodes(&self, node: Node) -> (Vec<Node>, WidgetLayoutAxis) {
        if node == Node::Root {
            let mut n = vec![Node::Title];
            if self.expanded && self.visible(ExpanderSlot::Content) { n.push(Node::Child(ExpanderSlot::Content)); }
            (n, WidgetLayoutAxis::Vertical)
        } else {
            let lbl = Node::Child(ExpanderSlot::Label);
            let n = match (self.visible(ExpanderSlot::Label), self.rtl()) {
                (false, _) => vec![Node::Arrow],
                (true, false) => vec![Node::Arrow, lbl],
                (true, true) => vec![lbl, Node::Arrow],
            };
            (n, WidgetLayoutAxis::Horizontal)
        }
    }

    fn query(&mut self, node: Node, axis: WidgetLayoutAxis, for_size: Option<u32>) -> Result<Req, ToolkitError> {
        let key = (node, axis, for_size);
        if let Some(&(_, r)) = self.cache.iter().find(|(k, _)| *k == key) { return Ok(r); }
        let res = match node {
            Node::Arrow => if axis == WidgetLayoutAxis::Horizontal { self.arrow_h } else { self.arrow_v },
            Node::Child(slot) => match &self.children[slot.index()] {
                Some(child) if self.visible(slot) => {
                    let w = child.widget_state();
                    let fs = for_size.map_or(-1, |s| s as i32);
                    let (sz, baselines) = match axis {
                        WidgetLayoutAxis::Horizontal => (w.preferred_axis(axis, fs).map_err(|_| invalid_req())?, None),
                        WidgetLayoutAxis::Vertical => {
                            let (sz, b) = w.get_preferred_height_and_baseline_for_width(fs).map_err(|_| invalid_req())?;
                            (sz, (b.minimum >= 0).then_some(b))
                        }
                    };
                    let expand = w.layout_properties().expansion(axis).resolve(w.compute_expand(axis).map_err(|_| invalid_req())?);
                    Req { minimum: sz.minimum.max(0) as u32, natural: sz.natural.max(sz.minimum).max(0) as u32, baselines, expand }
                }
                _ => Req::ZERO,
            },
            Node::Root => self.aggregate(node, axis, for_size)?,
            Node::Title => {
                let counter = match axis { WidgetLayoutAxis::Horizontal => WidgetLayoutAxis::Vertical, WidgetLayoutAxis::Vertical => WidgetLayoutAxis::Horizontal };
                let content = self.aggregate(node, axis, for_size.map(|s| s.saturating_sub(self.title_extra(counter))))?;
                let min_css = match axis { WidgetLayoutAxis::Horizontal => self.title_box.min_width, WidgetLayoutAxis::Vertical => self.title_box.min_height }.max(0) as u32;
                let extra = i64::from(self.title_extra(axis));
                let top = self.title_box.top.max(0);
                Req {
                    minimum: checked_extent(i64::from(content.minimum.max(min_css)) + extra)?,
                    natural: checked_extent(i64::from(content.natural.max(min_css)) + extra)?,
                    baselines: content.baselines.map(|b| WidgetBaselines { minimum: b.minimum.saturating_add(top), natural: b.natural.saturating_add(top) }),
                    expand: content.expand,
                }
            }
        };
        self.cache.push((key, res));
        Ok(res)
    }

    fn aggregate(&mut self, node: Node, axis: WidgetLayoutAxis, for_size: Option<u32>) -> Result<Req, ToolkitError> {
        let (nodes, orient) = self.nodes(node);
        if axis == orient {
            let (mut min, mut nat) = (0_i64, 0_i64);
            for c in nodes {
                let r = self.query(c, axis, for_size)?;
                min += i64::from(r.minimum);
                nat += i64::from(r.natural);
            }
            return Ok(Req { minimum: checked_extent(min)?, natural: checked_extent(nat)?, baselines: None, expand: false });
        }
        let sizes = match for_size { Some(s) => Some(self.distribute(node, None, s)?), None => None };
        let (mut tmin, mut tnat) = (0_i64, 0_i64);
        let mut above_min = None::<i64>;
        let (mut below_min, mut above_nat, mut below_nat) = (0_i64, 0_i64, 0_i64);
        for (i, c) in nodes.into_iter().enumerate() {
            let r = self.query(c, axis, sizes.as_ref().map(|s| s[i]))?;
            let (mn, nt) = (i64::from(r.minimum), i64::from(r.natural));
            if let Some(b) = r.baselines {
                let (bm, bn) = (i64::from(b.minimum), i64::from(b.natural));
                above_min = Some(above_min.unwrap_or(0).max(bm));
                below_min = below_min.max(mn - bm);
                above_nat = above_nat.max(bn);
                below_nat = below_nat.max(nt - bn);
            } else {
                tmin = tmin.max(mn);
                tnat = tnat.max(nt);
            }
        }
        let baselines = match above_min {
            Some(am) => {
                tmin = tmin.max(am + below_min);
                tnat = tnat.max(above_nat + below_nat);
                Some(WidgetBaselines {
                    minimum: checked_extent(am + (tmin - am - below_min) / 2)? as i32,
                    natural: checked_extent(above_nat + (tnat - above_nat - below_nat) / 2)? as i32,
                })
            }
            None => None,
        };
        Ok(Req { minimum: checked_extent(tmin)?, natural: checked_extent(tnat)?, baselines, expand: false })
    }

    fn distribute(&mut self, node: Node, for_size: Option<u32>, size: u32) -> Result<Vec<u32>, ToolkitError> {
        let (nodes, orient) = self.nodes(node);
        let (for_size, size) = if node == Node::Title {
            (for_size.map(|s| s.saturating_sub(self.title_extra(WidgetLayoutAxis::Vertical))), size.saturating_sub(self.title_extra(WidgetLayoutAxis::Horizontal)))
        } else { (for_size, size) };
        let count = nodes.len();
        let mut reqs = Vec::with_capacity(count);
        let mut alloc = Vec::with_capacity(count);
        let mut rem = i64::from(size);
        for c in nodes {
            let r = self.query(c, orient, for_size)?;
            alloc.push(i64::from(r.minimum));
            rem -= i64::from(r.minimum);
            reqs.push(r);
        }
        if rem >= 0 {
            let mut order: Vec<usize> = (0..count).collect();
            order.sort_by_key(|&i| (i64::from(reqs[i].natural) - alloc[i]).max(0));
            for (pos, i) in order.into_iter().enumerate() {
                if rem <= 0 { break; }
                let unv = (count - pos) as i64;
                let extra = ((rem + unv - 1) / unv).min(i64::from(reqs[i].natural) - alloc[i]);
                alloc[i] += extra;
                rem -= extra;
            }
            let mut exp = reqs.iter().filter(|r| r.expand).count() as i64;
            for (i, r) in reqs.iter().enumerate() {
                if rem <= 0 || exp == 0 { break; }
                if r.expand {
                    let sh = rem / exp;
                    alloc[i] += sh;
                    rem -= sh;
                    exp -= 1;
                }
            }
        }
        alloc.into_iter().map(checked_extent).collect()
    }

    fn geometry(&mut self, bounds: PixelRect) -> Result<Geometry, ToolkitError> {
        let heights = self.distribute(Node::Root, Some(bounds.width()), bounds.height())?;
        let th = heights[0];
        let tw = self.query(Node::Title, WidgetLayoutAxis::Horizontal, Some(th))?.natural.min(bounds.width());
        let tx = if self.rtl() { add_origin(bounds.x(), bounds.width() - tw)? } else { bounds.x() };
        let outer = PixelRect::new(tx, bounds.y(), tw, th)?;
        let widths = self.distribute(Node::Title, Some(outer.height()), outer.width())?;
        let title = PixelRect::new(
            add_origin(outer.x(), self.title_box.left.max(0) as u32)?,
            add_origin(outer.y(), self.title_box.top.max(0) as u32)?,
            outer.width().saturating_sub(self.title_extra(WidgetLayoutAxis::Horizontal)),
            outer.height().saturating_sub(self.title_extra(WidgetLayoutAxis::Vertical)),
        )?;
        let mut arrow = PixelRect::new(title.x(), title.y(), 0, 0)?;
        let mut label = None;
        let rtl = self.rtl();
        let mut x = if rtl { title.right() } else { title.x() };
        let mut placed: Vec<_> = self.nodes(Node::Title).0.into_iter().zip(widths).collect();
        if rtl { placed.reverse(); }
        for (node, w) in placed {
            if rtl { x = x.checked_sub(i64::from(w)).ok_or_else(overflow_err)?; }
            if node == Node::Arrow {
                let ah = self.query(Node::Arrow, WidgetLayoutAxis::Vertical, Some(w))?.natural.min(title.height());
                arrow = PixelRect::new(x, add_origin(title.y(), (title.height() - ah) / 2)?, w, ah)?;
            } else {
                label = Some(PixelRect::new(x, title.y(), w, title.height())?);
            }
            if !rtl { x = add_origin(x, w)?; }
        }
        let content = heights.get(1).map(|&h| PixelRect::new(bounds.x(), add_origin(bounds.y(), th)?, bounds.width(), h)).transpose()?;
        Ok(Geometry { title: outer, arrow, label, content })
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum FocusSite { None, Widget, Label, Child }

fn next_focus_site(site: FocusSite, dir: WidgetFocusDirection, ltr: bool) -> FocusSite {
    use {FocusSite as S, WidgetFocusDirection as D};
    match (site, dir) {
        (S::None, D::TabBackward | D::Left | D::Up) => S::Child,
        (S::None, D::TabForward | D::Down | D::Right) => S::Widget,
        (S::Widget, D::TabBackward | D::Up) => S::None,
        (S::Widget, D::Left) => if ltr { S::None } else { S::Label },
        (S::Widget, D::TabForward | D::Down) => S::Label,
        (S::Widget, D::Right) => if ltr { S::Label } else { S::None },
        (S::Label, D::TabBackward | D::Up) => S::Widget,
        (S::Label, D::Left) => if ltr { S::Widget } else { S::Child },
        (S::Label, D::TabForward | D::Down) => S::Child,
        (S::Label, D::Right) => if ltr { S::Child } else { S::Widget },
        (S::Child, D::TabBackward | D::Left | D::Up) => S::Label,
        (S::Child, D::TabForward | D::Down | D::Right) => S::None,
    }
}

fn gdk_rect(b: PixelRect) -> Result<GdkRectangle, ToolkitError> {
    let n = |v: i64| i32::try_from(v).map_err(|_| invalid_req());
    Ok(GdkRectangle { x: n(b.x())?, y: n(b.y())?, width: n(i64::from(b.width()))?, height: n(i64::from(b.height()))? })
}

fn grow_triangle(corners: [(f64, f64); 3], dist: f64) -> [(f64, f64); 3] {
    let (cx, cy) = ((corners[0].0 + corners[1].0 + corners[2].0) / 3.0, (corners[0].1 + corners[1].1 + corners[2].1) / 3.0);
    let unit = |(x, y): (f64, f64)| { let l = x.hypot(y); (x / l, y / l) };
    let mut out = corners;
    for (i, c) in corners.iter().enumerate() {
        let (p, n) = (corners[(i + 2) % 3], corners[(i + 1) % 3]);
        let (a, b) = (unit((p.0 - c.0, p.1 - c.1)), unit((n.0 - c.0, n.1 - c.1)));
        let half = (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0).acos() / 2.0;
        let out_dir = unit((c.0 - cx, c.1 - cy));
        let reach = dist / half.sin();
        out[i] = (c.0 + out_dir.0 * reach, c.1 + out_dir.1 * reach);
    }
    out
}

struct ExpanderWidgetClass(Weak<Inner>);
impl ExpanderWidgetClass {
    fn owner(&self) -> Option<Expander> { self.0.upgrade().map(|inner| Expander { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let unset = WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE };
        let zero = WidgetAxisSize { minimum: 0, natural: 0 };
        let Some(e) = self.owner() else { return (zero, unset); };
        match e.measure_class(axis, for_size) {
            Ok((sz, b)) => (sz, b.unwrap_or(unset)),
            Err(err) => { e.inner.class_error.replace(Some(err)); (zero, unset) }
        }
    }
}

impl WidgetClass for ExpanderWidgetClass {
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        let Some(e) = self.owner() else { return WidgetRequestMode::ConstantSize; };
        let (mut hfw, mut wfh) = (0, 0);
        for slot in [ExpanderSlot::Content, ExpanderSlot::Label] {
            if let Some(c) = e.child(slot) {
                match c.widget_state().request_mode() {
                    Ok(WidgetRequestMode::HeightForWidth) => hfw += 1,
                    Ok(WidgetRequestMode::WidthForHeight) => wfh += 1,
                    _ => {}
                }
            }
        }
        if hfw == 0 && wfh == 0 { WidgetRequestMode::ConstantSize }
        else if wfh > hfw { WidgetRequestMode::WidthForHeight }
        else { WidgetRequestMode::HeightForWidth }
    }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1).0 }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1).0 }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h).0 }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w).0 }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { true }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, w: i32) -> (WidgetAxisSize, WidgetBaselines) {
        self.measure(WidgetLayoutAxis::Vertical, w)
    }
    fn size_allocate(&self, _: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?.allocate_class(alloc)
    }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?.draw_class(draw)
    }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.realize_class(w)
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = w.map_container_default().await?;
            if let Some(win) = self.owner().and_then(|e| e.inner.event_window.borrow().clone()) { win.show().await?; }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let win = self.owner().and_then(|e| e.inner.event_window.borrow().clone());
            let hidden = match win { Some(win) => Some(win.hide().await?), None => None };
            Ok(hidden.or(w.unmap_container_default().await?))
        })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let retired = self.owner().and_then(|e| e.inner.event_window.borrow_mut().take());
            let first = match retired { Some(win) => destroy_widget_child_window(w, &win).await?, None => None };
            Ok(first.or(w.unrealize_default().await?))
        })
    }
    fn enter_notify_event(&self, e: &WidgetEvent) -> bool {
        if let Some(exp) = self.owner() { exp.crossing(e, true); }
        e.widget.button_event_default(e)
    }
    fn leave_notify_event(&self, e: &WidgetEvent) -> bool {
        if let Some(exp) = self.owner() { exp.crossing(e, false); }
        e.widget.button_event_default(e)
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        self.owner().map_or(Ok(false), |e| e.focus_class(req.direction))
    }
    fn state_flags_changed(&self, c: &WidgetStateFlagsChange) { let _ = c.widget.queue_draw(); }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Some(e) = self.owner() { let _ = e.set_direction(w.direction()); }
        let _ = w.queue_resize();
    }
    fn drag_motion(&self, event: &WidgetDragDestinationEvent) -> bool {
        let Some(exp) = self.owner() else { return false; };
        if exp.expanded() || exp.inner.expand_timer.borrow().is_some() { return true; }
        let weak = exp.downgrade();
        let timer = event.widget.timer_event_runtime().ok().flatten()
            .and_then(|rt| rt.timing_service()).and_then(|t| t.upgrade())
            .and_then(|t| t.timeout(DRAG_EXPAND_TIMEOUT_MS, move || {
                if let Some(e) = weak.upgrade() {
                    drop(e.inner.expand_timer.borrow_mut().take());
                    let _ = e.set_expanded(true);
                }
            }).ok());
        exp.inner.expand_timer.replace(timer);
        true
    }
    fn drag_leave(&self, _: &WidgetDragLeave) {
        if let Some(e) = self.owner() { drop(e.inner.expand_timer.borrow_mut().take()); }
    }
}
