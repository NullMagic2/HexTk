//! Module: hex_toolkit.header_bar
//! Purpose: Own widget titlebars with side/center geometry and window control requests.
//! Provenance: GTK3.24.52 gtkheaderbar.c (GTK contributors, LGPL-2.0-or-later); independent translation.

use crate::box_layout::BoxOrientation;
use crate::container::CssBoxExtents;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use crate::identity::OwnerId;
use crate::image::{Image, ImagePixels};
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize, distribute_natural_allocation};
use crate::signal::{HandlerId, Signal};
use crate::text_layout::TextEllipsizeMode;
use crate::widget::{
    Button, Label, WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetNativeClassFuture,
    WidgetParentEvent, WidgetParentTransition, WidgetState,
};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{
    WidgetAlignment, WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::{Window, WindowChangeKind, WindowControlRequest, WindowIconSource};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const DEFAULT_HEADER_BAR_SPACING: u32 = 6;
pub const HEADER_BAR_MIN_TITLE_CHARACTERS: u32 = 5;
pub const DEFAULT_HEADER_BAR_DECORATION_LAYOUT: &str = ":minimize,maximize,close";
pub const DEFAULT_HEADER_BAR_DECORATION_LAYOUT_RTL: &str = "close,maximize,minimize:";
const TITLE_BUTTON_CLASS: &str = "titlebutton";
const TITLE_ICON_PIXEL_SIZE: u32 = 20;
const TITLE_MENU_ICON_PIXEL_SIZE: u32 = 16;
const TITLE_MENU_FALLBACK_ICON: &str = "application-x-executable-symbolic";
const DEFAULT_DECORATION_LAYOUT_SETTING: &str = "menu:minimize,maximize,close";
const TITLEBAR_WINDOW_PROPERTIES: &[&str] = &["modal", "transient-for", "icon", "icon-name", "application"];

fn hb_err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Window, kind, msg) }
fn overflow_err<E>(_: E) -> ToolkitError { hb_err(ErrorKind::Overflow, "header bar: arithmetic overflow") }
fn provider_error(error: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("header bar: provider rejected: {:?}", error.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct HeaderBarChildId { owner: OwnerId, sequence: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderBarPack { Start, End }
impl HeaderBarPack { fn index(self) -> usize { self as usize } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeaderBarDecorationContext {
    pub is_toplevel: bool,
    pub sovereign: bool,
    pub resizable: bool,
    pub deletable: bool,
    pub maximized: bool,
    pub window_icon_available: bool,
    pub application_menu_available: bool,
    pub shell_shows_application_menu: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderBarDecorationKind { Icon, Menu, Minimize, Maximize, Close }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderBarDecorationSide { Left, Right }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderBarDecorationLayoutSource { Override, CallerFallback, WindowsDefault }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeaderBarDecorationItem {
    pub kind: HeaderBarDecorationKind,
    pub pack: HeaderBarPack,
    pub side: HeaderBarDecorationSide,
    pub token_index: usize,
    pub action: Option<WindowControlRequest>,
}

#[derive(Clone)]
pub struct HeaderBarBodySnapshot {
    pub id: HeaderBarChildId,
    pub object: OwnedWidget,
    pub widget: WidgetState,
    handler: Option<HandlerId>,
}
impl HeaderBarBodySnapshot {
    fn visible(&self) -> bool { self.widget.is_visible() && self.widget.is_child_visible() && !self.widget.is_destroyed() }
}

#[derive(Clone)]
pub struct HeaderBarChildSnapshot { pub body: HeaderBarBodySnapshot, pub pack: HeaderBarPack }

#[derive(Clone)]
pub struct HeaderBarBuiltinTitle {
    pub display: HeaderBarBodySnapshot,
    pub sizing: OwnedWidget,
    labels: [Label; 4],
}

/// Presentation of application actions. Window controls follow the decoration layout.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HeaderBarVariant {
    /// Show the actions supplied through pack_start and pack_end.
    #[default]
    FlatActions,
    /// Keep only the title and window controls, retaining actions for later use.
    TitleOnly,
}

#[derive(Clone)]
pub struct HeaderBarSnapshot {
    pub children: Vec<HeaderBarChildSnapshot>,
    pub custom_title: Option<HeaderBarBodySnapshot>,
    pub builtin_title: Option<HeaderBarBuiltinTitle>,
    pub title: Option<Arc<str>>,
    pub subtitle: Option<Arc<str>>,
    pub has_subtitle: bool,
    pub variant: HeaderBarVariant,
    pub spacing: u32,
    pub show_close_button: bool,
    pub decoration_layout: Option<Arc<str>>,
    pub decoration_layout_set: bool,
    pub direction: WidgetLayoutDirection,
}

impl HeaderBarSnapshot {
    fn center(&self) -> Option<&HeaderBarBodySnapshot> {
        self.custom_title.as_ref().or_else(|| self.builtin_title.as_ref().map(|b| &b.display))
    }
    fn bodies(&self) -> impl Iterator<Item = &HeaderBarBodySnapshot> {
        self.children.iter().map(|c| &c.body).chain(self.center())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderBarChangeKind {
    Added(HeaderBarChildId), Removed(HeaderBarChildId), Packing(HeaderBarChildId),
    CustomTitle, Title, Subtitle, HasSubtitle, Variant, Spacing, ShowCloseButton,
    DecorationLayout, DecorationLayoutSet, Direction, Destroyed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeaderBarChange { pub kind: HeaderBarChangeKind }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeaderBarExpand { pub id: HeaderBarChildId, pub horizontal: bool }

pub struct HeaderBarDecorationPlan {
    context: HeaderBarDecorationContext,
    layout: Option<Arc<str>>,
    items: Vec<HeaderBarDecorationItem>,
}
impl HeaderBarDecorationPlan {
    pub const fn context(&self) -> HeaderBarDecorationContext { self.context }
    pub fn layout(&self) -> Option<&str> { self.layout.as_deref() }
    pub fn items(&self) -> &[HeaderBarDecorationItem] { &self.items }
}

crate::define_property_enum! {
    pub enum HeaderBarProperty {
        CustomTitle => "custom-title", DecorationLayout => "decoration-layout",
        DecorationLayoutSet => "decoration-layout-set", HasSubtitle => "has-subtitle",
        ShowCloseButton => "show-close-button", Spacing => "spacing",
        Title => "title", Subtitle => "subtitle", Variant => "variant",
    }
}

struct HeaderBarControl { item: HeaderBarDecorationItem, widget: OwnedWidget }

#[derive(Clone)]
enum HeaderBarIconSource { Missing, Name(Arc<str>), Pixels(Vec<Arc<ImagePixels>>) }
impl PartialEq for HeaderBarIconSource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Missing, Self::Missing) => true,
            (Self::Name(l), Self::Name(r)) => l == r,
            (Self::Pixels(l), Self::Pixels(r)) => l.len() == r.len() && l.iter().zip(r).all(|(a, b)| Arc::ptr_eq(a, b)),
            _ => false,
        }
    }
}

struct HeaderBarWindowHook { window: crate::window::WeakWindow, notify: HandlerId, changed: HandlerId }
impl HeaderBarWindowHook {
    fn release(self) {
        if let Some(w) = self.window.upgrade() {
            w.widget().disconnect_notify(self.notify);
            w.disconnect_changed(self.changed);
        }
    }
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    widget: WidgetState,
    state: RefCell<HeaderBarSnapshot>,
    next_child: Cell<u64>,
    changed: Signal<HeaderBarChange>,
    controls: RefCell<Vec<HeaderBarControl>>,
    title_boxes: RefCell<Vec<WidgetBox>>,
    control_source: RefCell<Option<(Vec<HeaderBarDecorationItem>, HeaderBarIconSource)>>,
    translations: RefCell<crate::localization::TranslationContext>,
    window_hook: RefCell<Option<HeaderBarWindowHook>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        for body in self.state.get_mut().bodies() {
            if let Some(h) = body.handler { body.widget.disconnect_changed(h); }
            body.widget.release_container_parent(self.owner);
        }
        if let Some(hook) = self.window_hook.get_mut().take() { hook.release(); }
    }
}

#[derive(Clone)]
pub struct HeaderBar { inner: Rc<Inner> }
crate::impl_rc_handle!(HeaderBar => Inner, inner);
pub type WeakHeaderBar = crate::handle::WeakHandle<HeaderBar>;

impl WidgetObject for HeaderBar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        self.pack_start(child).map(drop).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let target = child.widget_state();
        if self.inner.state.borrow().custom_title.as_ref().is_some_and(|t| t.widget.shares_state_with(&target)) {
            return self.set_custom_title(None).map_err(ToolkitError::class);
        }
        let id = self.inner.state.borrow().children.iter()
            .find(|e| e.body.widget.shares_state_with(&target)).map(|e| e.body.id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map(drop).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let s = self.inner.state.borrow();
        let side = |pack| s.children.iter().filter(move |c| c.pack == pack && !self.internal_control(&c.body.widget)).map(|c| c.body.object.clone());
        Ok(side(HeaderBarPack::Start).chain(s.custom_title.iter().map(|c| c.object.clone())).chain(side(HeaderBarPack::End)).collect())
    }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let s = self.inner.state.borrow();
        let side = |pack| s.children.iter().filter(move |c| c.pack == pack).map(|c| c.body.object.clone());
        Ok(side(HeaderBarPack::Start)
            .chain(s.custom_title.iter().map(|c| c.object.clone()))
            .chain(s.builtin_title.iter().map(|b| b.display.object.clone()))
            .chain(side(HeaderBarPack::End)).collect())
    }
}

impl HeaderBar {
    pub fn new() -> Result<Self, ToolkitError> {
        let class = Rc::new(HeaderBarWidgetClass(RefCell::new(Weak::new())));
        let bar = Self {
            inner: Rc::new(Inner {
                owner: OwnerId::new(),
                widget: WidgetState::with_builtin_class(class.clone(), "GtkHeaderBar", "headerbar"),
                state: RefCell::new(HeaderBarSnapshot {
                    children: Vec::new(), custom_title: None, builtin_title: None,
                    title: None, subtitle: None, has_subtitle: false, variant: HeaderBarVariant::default(),
                    spacing: DEFAULT_HEADER_BAR_SPACING, show_close_button: false,
                    decoration_layout: None, decoration_layout_set: false,
                    direction: WidgetLayoutDirection::LeftToRight,
                }),
                next_child: Cell::new(0), changed: Signal::new(),
                controls: RefCell::new(Vec::new()), title_boxes: RefCell::new(Vec::new()),
                control_source: RefCell::new(None),
                translations: RefCell::new(crate::localization::TranslationContext::new()),
                window_hook: RefCell::new(None),
            }),
        };
        *class.0.borrow_mut() = Rc::downgrade(&bar.inner);
        let (builtin, transition) = bar.make_builtin()?;
        bar.inner.state.borrow_mut().builtin_title = Some(builtin);
        bar.publish_parent(transition)?;
        let src = bar.downgrade();
        bar.widget().set_owned_body_capture(move || src.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let w1 = bar.downgrade();
        bar.widget().connect_changed(move |c| if let (Some(b), WidgetChange::Destroyed) = (w1.upgrade(), c) { b.destroy_bodies(); })?;
        let w2 = bar.downgrade();
        bar.widget().connect_settings_changed(move |_| if let Some(b) = w2.upgrade() { let _ = b.update_window_buttons(); })?;
        Ok(bar)
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakHeaderBar { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> HeaderBarSnapshot { self.inner.state.borrow().clone() }
    pub fn title(&self) -> Option<Arc<str>> { self.inner.state.borrow().title.clone() }
    pub fn subtitle(&self) -> Option<Arc<str>> { self.inner.state.borrow().subtitle.clone() }
    pub fn spacing(&self) -> u32 { self.inner.state.borrow().spacing }
    pub fn show_close_button(&self) -> bool { self.inner.state.borrow().show_close_button }
    pub fn decoration_layout(&self) -> Option<Arc<str>> { self.inner.state.borrow().decoration_layout.clone() }

    fn live(&self) -> Result<(), ToolkitError> { Ok(self.widget().ensure_live()?) }

    fn publish(&self, kind: HeaderBarChangeKind, properties: &[HeaderBarProperty], resize: bool) {
        if resize && !self.widget().is_destroyed() {
            let _ = self.widget().queue_resize().and_then(|()| self.widget().queue_draw());
        }
        self.inner.changed.emit(&HeaderBarChange { kind });
        for p in properties { self.widget().notify_property(p.name()); }
    }

    fn detach(&self, body: &HeaderBarBodySnapshot) {
        if let Some(h) = body.handler { body.widget.disconnect_changed(h); }
        body.widget.release_container_parent(self.inner.owner);
    }

    fn unparent_body(&self, body: &HeaderBarBodySnapshot) -> Result<(), ToolkitError> {
        let tr = (!body.widget.is_destroyed()).then(|| body.widget.prepare_parent_transition(None)).transpose()?;
        self.detach(body);
        tr.map_or(Ok(()), |t| self.publish_parent(t))
    }

    fn publish_parent(&self, tr: WidgetParentTransition) -> Result<(), ToolkitError> {
        tr.publish_now().map_err(|e| ToolkitError::from(e.into_widget_error()))
    }

    fn admit(&self, object: &OwnedWidget) -> Result<(HeaderBarBodySnapshot, WidgetParentTransition), ToolkitError> {
        let seq = self.inner.next_child.get() + 1;
        let id = HeaderBarChildId { owner: self.inner.owner, sequence: seq };
        let widget = object.widget_state();
        let tr = widget.prepare_parent_transition(Some(&self.widget()))?;
        widget.claim_container_parent(self.inner.owner, &self.widget())?;
        let weak = self.downgrade();
        let handler = match widget.connect_changed(move |c| {
            if let WidgetChange::Destroyed = c && let Some(bar) = weak.upgrade() {
                let _ = bar.remove_body(id);
            }
        }) {
            Ok(h) => h,
            Err(e) => { widget.release_container_parent(self.inner.owner); return Err(e.into()); }
        };
        self.inner.next_child.set(seq);
        Ok((HeaderBarBodySnapshot { id, object: object.clone(), widget, handler: Some(handler) }, tr))
    }

    fn make_builtin(&self) -> Result<(HeaderBarBuiltinTitle, WidgetParentTransition), ToolkitError> {
        let labels: [Label; 4] = std::array::from_fn(|_| Label::new(""));
        let (display_box, sizing_box) = (WidgetBox::new(BoxOrientation::Vertical, 0), WidgetBox::new(BoxOrientation::Vertical, 0));
        for (i, label) in labels.iter().enumerate() {
            label.set_line_wrap(false)?;
            label.set_single_line_mode(true)?;
            label.set_ellipsize(TextEllipsizeMode::End)?;
            add_style_class(&label.widget(), if i % 2 == 0 { "title" } else { "subtitle" })?;
            if i % 2 == 0 { label.set_width_chars(HEADER_BAR_MIN_TITLE_CHARACTERS as i32); }
            if i == 1 { label.widget().set_no_show_all(true)?; }
            (if i < 2 { &display_box } else { &sizing_box }).pack_start(OwnedWidget::new(label.clone()), false, false, 0)?;
        }
        display_box.widget().set_visible(true)?;
        sizing_box.widget().set_visible(true)?;
        display_box.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        let (display, tr) = self.admit(&OwnedWidget::new(display_box))?;
        let bundle = HeaderBarBuiltinTitle { display, sizing: OwnedWidget::new(sizing_box), labels };
        sync_builtin(&bundle, &self.inner.state.borrow().clone())?;
        Ok((bundle, tr))
    }

    pub fn pack_start(&self, object: &OwnedWidget) -> Result<HeaderBarChildId, ToolkitError> { self.pack(object, HeaderBarPack::Start) }
    pub fn pack_end(&self, object: &OwnedWidget) -> Result<HeaderBarChildId, ToolkitError> { self.pack(object, HeaderBarPack::End) }

    fn pack(&self, object: &OwnedWidget, pack: HeaderBarPack) -> Result<HeaderBarChildId, ToolkitError> {
        self.live()?;
        let (body, tr) = self.admit(object)?;
        let (id, widget) = (body.id, body.widget.clone());
        self.inner.state.borrow_mut().children.push(HeaderBarChildSnapshot { body, pack });
        if self.variant() == HeaderBarVariant::TitleOnly && !self.internal_control(&widget) {
            widget.set_child_visible(false)?;
        }
        let published = self.publish_parent(tr);
        self.publish(HeaderBarChangeKind::Added(id), &[], true);
        published?;
        if self.side_index(id).is_ok() {
            widget.child_notify("position")?;
            if self.side_index(id).is_ok() { widget.child_notify("pack-type")?; }
        }
        Ok(id)
    }

    pub fn set_custom_title(&self, object: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        {
            let s = self.inner.state.borrow();
            let same = match (&s.custom_title, object) {
                (Some(o), Some(n)) => o.widget.shares_state_with(&n.widget_state()),
                (None, None) => s.builtin_title.is_some(),
                _ => false,
            };
            if same { return Ok(()); }
        }
        let (custom, builtin, tr) = match object {
            Some(obj) => {
                let (b, tr) = self.admit(obj)?;
                b.widget.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
                (Some(b), None, tr)
            }
            None => { let (b, tr) = self.make_builtin()?; (None, Some(b), tr) }
        };
        let (old_c, old_b) = {
            let mut s = self.inner.state.borrow_mut();
            (std::mem::replace(&mut s.custom_title, custom), std::mem::replace(&mut s.builtin_title, builtin))
        };
        let removed = old_c.as_ref().or(old_b.as_ref().map(|b| &b.display)).map(|o| self.unparent_body(o)).transpose();
        let added = self.publish_parent(tr);
        self.publish(HeaderBarChangeKind::CustomTitle, &[HeaderBarProperty::CustomTitle], true);
        removed?;
        added
    }

    pub fn set_title(&self, text: Option<&str>) -> Result<(), ToolkitError> { self.set_text(text, false) }
    pub fn set_subtitle(&self, text: Option<&str>) -> Result<(), ToolkitError> { self.set_text(text, true) }

    fn set_text(&self, text: Option<&str>, subtitle: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let current = if subtitle { self.subtitle() } else { self.title() };
        if current.as_deref() == text { return Ok(()); }
        let text = text.map(Arc::from);
        let (kind, prop) = if subtitle {
            self.inner.state.borrow_mut().subtitle = text;
            (HeaderBarChangeKind::Subtitle, HeaderBarProperty::Subtitle)
        } else {
            self.inner.state.borrow_mut().title = text;
            (HeaderBarChangeKind::Title, HeaderBarProperty::Title)
        };
        let affects_layout = (!subtitle || self.variant() == HeaderBarVariant::FlatActions) && self.sync_builtin()?;
        self.publish(kind, &[prop], affects_layout);
        Ok(())
    }

    fn sync_builtin(&self) -> Result<bool, ToolkitError> {
        let s = self.inner.state.borrow().clone();
        match &s.builtin_title { Some(b) => sync_builtin(b, &s).map(|()| true), None => Ok(false) }
    }

    pub fn variant(&self) -> HeaderBarVariant { self.inner.state.borrow().variant }

    /// Switch presentation without changing app visibility, pack order or signal connections.
    pub fn set_variant(&self, variant: HeaderBarVariant) -> Result<(), ToolkitError> {
        self.live()?;
        if self.variant() == variant { return Ok(()); }
        self.inner.state.borrow_mut().variant = variant;
        let actions: Vec<_> = self.inner.state.borrow().children.iter()
            .filter(|c| !self.internal_control(&c.body.widget))
            .map(|c| c.body.widget.clone()).collect();
        for action in actions {
            action.set_child_visible(variant == HeaderBarVariant::FlatActions)?;
        }
        self.sync_builtin()?;
        self.publish(HeaderBarChangeKind::Variant, &[HeaderBarProperty::Variant], true);
        Ok(())
    }

    pub fn set_has_subtitle(&self, has_subtitle: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.inner.state.borrow().has_subtitle != has_subtitle {
            self.inner.state.borrow_mut().has_subtitle = has_subtitle;
            self.sync_builtin()?;
            self.publish(HeaderBarChangeKind::HasSubtitle, &[HeaderBarProperty::HasSubtitle], true);
        }
        Ok(())
    }

    pub fn set_spacing(&self, spacing: u32) {
        if self.widget().is_destroyed() { return; }
        let spacing = spacing.min(MAX_PIXEL_COUNT);
        if self.spacing() != spacing {
            self.inner.state.borrow_mut().spacing = spacing;
            self.publish(HeaderBarChangeKind::Spacing, &[HeaderBarProperty::Spacing], true);
        }
    }

    pub fn set_show_close_button(&self, show: bool) {
        if self.inner.widget.is_destroyed() || self.show_close_button() == show { return; }
        self.inner.state.borrow_mut().show_close_button = show;
        let _ = self.update_window_buttons();
        self.publish(HeaderBarChangeKind::ShowCloseButton, &[HeaderBarProperty::ShowCloseButton], true);
    }

    pub fn set_direction(&self, direction: WidgetLayoutDirection) {
        if self.inner.state.borrow().direction != direction {
            self.inner.state.borrow_mut().direction = direction;
            self.publish(HeaderBarChangeKind::Direction, &[], true);
        }
    }

    pub fn reorder_child(&self, id: HeaderBarChildId, position: i32) -> Result<(), ToolkitError> {
        self.live()?;
        let index = self.side_index(id)?;
        let widget = {
            let mut s = self.inner.state.borrow_mut();
            let target = usize::try_from(position).unwrap_or(usize::MAX).min(s.children.len() - 1);
            let w = s.children[index].body.widget.clone();
            if index == target { drop(s); w.child_notify("position")?; return Ok(()); }
            let child = s.children.remove(index);
            s.children.insert(target, child);
            w
        };
        self.publish(HeaderBarChangeKind::Packing(id), &[], true);
        widget.child_notify("position")?;
        Ok(())
    }

    pub fn set_child_pack(&self, id: HeaderBarChildId, pack: HeaderBarPack) -> Result<(), ToolkitError> {
        self.live()?;
        let idx = self.side_index(id)?;
        let w = self.inner.state.borrow().children[idx].body.widget.clone();
        if self.inner.state.borrow().children[idx].pack != pack {
            self.inner.state.borrow_mut().children[idx].pack = pack;
            self.publish(HeaderBarChangeKind::Packing(id), &[], true);
        }
        w.child_notify("pack-type")?;
        Ok(())
    }

    fn side_index(&self, id: HeaderBarChildId) -> Result<usize, ToolkitError> {
        self.inner.state.borrow().children.iter().position(|c| c.body.id == id)
            .ok_or_else(|| hb_err(ErrorKind::NotFound, "header bar: missing child"))
    }

    pub fn remove(&self, id: HeaderBarChildId) -> Result<OwnedWidget, ToolkitError> {
        self.live()?;
        self.remove_body(id)
    }

    fn remove_body(&self, id: HeaderBarChildId) -> Result<OwnedWidget, ToolkitError> {
        let (body, custom) = {
            let mut s = self.inner.state.borrow_mut();
            let body = s.bodies().find(|b| b.id == id).cloned()
                .ok_or_else(|| hb_err(ErrorKind::NotFound, "header bar: missing child"))?;
            let custom = match s.children.iter().position(|c| c.body.id == id) {
                Some(i) => { s.children.remove(i); false }
                None => { s.builtin_title = None; s.custom_title.take().is_some() }
            };
            (body, custom)
        };
        let unp = self.unparent_body(&body);
        let props: &[HeaderBarProperty] = if custom { &[HeaderBarProperty::CustomTitle] } else { &[] };
        self.publish(HeaderBarChangeKind::Removed(id), props, true);
        unp?;
        Ok(body.object)
    }

    fn destroy_bodies(&self) {
        let bodies: Vec<_> = {
            let mut s = self.inner.state.borrow_mut();
            let bodies = s.bodies().cloned().collect();
            s.children.clear();
            s.custom_title = None;
            s.builtin_title = None;
            bodies
        };
        for b in &bodies { self.detach(b); }
        for b in &bodies { b.widget.destroy(); }
        self.publish(HeaderBarChangeKind::Destroyed, &[], false);
    }

    crate::signal_methods! {
        pub connect connect_changed(&HeaderBarChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }

    fn emit_window_request(&self, action: WindowControlRequest, toggle_maximized: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        if let Some(w) = self.widget().containing_window()? { w.run_title_button(action, toggle_maximized); }
        Ok(())
    }

    fn bind_sizing_services(&self) {
        let Some(sizing) = self.inner.state.borrow().builtin_title.as_ref().map(|b| b.sizing.widget_state()) else { return };
        let w = self.widget();
        if let Ok(Some(map)) = w.effective_font_map() { let _ = sizing.set_font_map(Some(&map)); }
        if let Ok(Some(svc)) = w.effective_label_render_services() { let _ = sizing.set_label_render_services(Some(svc)); }
    }

    fn internal_control(&self, w: &WidgetState) -> bool {
        self.inner.title_boxes.borrow().iter().any(|s| s.widget().shares_state_with(w))
    }

    pub fn window_controls(&self) -> Vec<(HeaderBarDecorationItem, Button)> {
        self.inner.controls.borrow().iter()
            .filter_map(|c| Some((c.item, c.widget.downcast_ref::<Button>()?.clone()))).collect()
    }

    pub fn set_translation_context(&self, translations: &crate::localization::TranslationContext) {
        self.inner.translations.replace(translations.clone());
        self.inner.control_source.replace(None);
    }

    pub fn update_window_buttons(&self) -> Result<(), ToolkitError> {
        let Some(w) = self.widget().containing_window()? else { return Ok(()) };
        let ctx = HeaderBarDecorationContext {
            is_toplevel: true,
            sovereign: !w.get_modal() && w.transient_for().is_none()
                && w.requested_type_hint() == crate::gdk_window::GdkWindowTypeHint::Normal,
            resizable: w.resizable(), deletable: w.deletable(), maximized: w.is_maximized(),
            window_icon_available: false, application_menu_available: false, shell_shows_application_menu: false,
        };
        let layout = match self.widget().bound_settings()?.and_then(|s| s.get("gtk-decoration-layout").ok()) {
            Some(crate::settings::SettingValue::Text(v)) => v.as_deref().unwrap_or("").to_owned(),
            _ => DEFAULT_DECORATION_LAYOUT_SETTING.to_owned(),
        };
        self.synchronize_window_controls(ctx, Some(&layout))
    }

    fn toplevel_changed(&self) -> Result<(), ToolkitError> {
        if let Some(h) = self.inner.window_hook.borrow_mut().take() { h.release(); }
        if let Some(w) = self.widget().containing_window()? {
            let (w1, w2) = (self.downgrade(), self.downgrade());
            let notify = w.widget().connect_notify(None, move |ev| {
                if let Some(bar) = w1.upgrade()
                    && (ev.name == "is-maximized" || (TITLEBAR_WINDOW_PROPERTIES.contains(&ev.name) && bar.is_window_titlebar()))
                {
                    let _ = bar.update_window_buttons();
                }
            });
            let changed = w.connect_changed(move |c| {
                if matches!(c.kind, WindowChangeKind::Resizable | WindowChangeKind::Deletable)
                    && let Some(bar) = w2.upgrade().filter(|b| b.is_window_titlebar())
                {
                    let _ = bar.update_window_buttons();
                }
            });
            self.inner.window_hook.replace(Some(HeaderBarWindowHook { window: w.downgrade(), notify, changed }));
        }
        self.update_window_buttons()
    }

    fn is_window_titlebar(&self) -> bool {
        self.widget().containing_window().ok().flatten().is_some_and(|w| {
            w.snapshot().titlebar.as_ref().is_some_and(|c| c.widget.shares_state_with(&self.widget()))
        })
    }

    pub fn synchronize_window_controls(&self, mut ctx: HeaderBarDecorationContext, fallback: Option<&str>) -> Result<(), ToolkitError> {
        self.set_direction(self.widget().direction());
        let window = self.widget().containing_window()?;
        let icon_src = window.as_ref().map_or(HeaderBarIconSource::Missing, window_icon_source);
        let menu = window.as_ref().and_then(Window::get_application).and_then(|a| a.get_app_menu());
        ctx.window_icon_available |= window.as_ref()
            .map(|w| window_icon_pixels(w, &icon_src, TITLE_ICON_PIXEL_SIZE)).transpose()?.flatten().is_some();
        ctx.application_menu_available |= menu.is_some();
        ctx.shell_shows_application_menu |= self.widget().bound_settings()?.is_some_and(|s| {
            matches!(s.get("gtk-shell-shows-app-menu"), Ok(crate::settings::SettingValue::Boolean(true)))
        });
        let items = {
            let s = self.inner.state.borrow();
            let layout: Option<Arc<str>> = if s.decoration_layout_set { s.decoration_layout.clone() }
                else if let Some(fb) = fallback { Some(Arc::from(fb)) }
                else {
                    Some(Arc::from(if s.direction == WidgetLayoutDirection::RightToLeft {
                        DEFAULT_HEADER_BAR_DECORATION_LAYOUT_RTL
                    } else { DEFAULT_HEADER_BAR_DECORATION_LAYOUT }))
                };
            decoration_items(&s, layout.as_deref(), ctx)
        };
        // Maximizing only changes the glyph and accessible name of one button.
        let current = self.inner.control_source.borrow().as_ref().is_some_and(|(old, icon)| {
            *icon == icon_src && old.len() == items.len() && old.iter().zip(&items)
                .all(|(a, b)| HeaderBarDecorationItem { action: b.action, ..*a } == *b)
        }) && self.inner.title_boxes.borrow().iter().all(|s| {
            let w = s.widget();
            !w.is_destroyed() && self.inner.state.borrow().children.iter().any(|c| c.body.widget.shares_state_with(&w))
        });
        if current {
            if self.inner.control_source.borrow().as_ref().is_some_and(|(old, _)| *old == items) { return Ok(()); }
            self.inner.control_source.replace(Some((items, icon_src)));
            let action = if ctx.maximized { WindowControlRequest::Restore } else { WindowControlRequest::Maximize };
            let kind = crate::window_chrome::WindowControlKind::from_request(action);
            let buttons: Vec<_> = self.inner.controls.borrow_mut().iter_mut()
                .filter(|c| c.item.kind == HeaderBarDecorationKind::Maximize)
                .filter_map(|c| {
                    c.item.action = Some(action);
                    c.widget.downcast_ref::<Button>().cloned()
                }).collect();
            for btn in buttons {
                if let Some(image) = btn.image() {
                    image.set_from_icon_name(Some(kind.icon_name()), crate::icon_set::IconSize::MENU).map_err(provider_error)?;
                }
                self.set_accessible_name(&btn.widget(), kind.accessible_name())?;
            }
            return Ok(());
        }
        self.clear_window_controls()?;
        self.inner.control_source.replace(Some((items.clone(), icon_src.clone())));
        let is_default_deco = self
            .widget()
            .get_style_context()
            .is_ok_and(|st| st.has_class("default-decoration"));
        let spacing = if is_default_deco {
            i16::try_from(crate::window_chrome::CLASSIC_BUTTON_GAP_PX).map_err(overflow_err)?
        } else {
            i16::try_from(self.spacing()).map_err(overflow_err)?
        };
        for (group, pack) in [HeaderBarPack::Start, HeaderBarPack::End].into_iter().enumerate() {
            let mut side_items: Vec<_> = items.iter().copied().filter(|i| i.pack == pack).collect();
            side_items.sort_by_key(|i| i.token_index);
            let body = WidgetBox::new(BoxOrientation::Horizontal, spacing);
            if is_default_deco {
                let _ = body.set_direction(WidgetLayoutDirection::LeftToRight);
            }
            add_style_class(&body.widget(), if group == 0 { "left" } else { "right" })?;
            let mut count = 0;
            for item in side_items {
                let Some(w) = self.title_control(item, window.as_ref(), &icon_src, menu.as_ref())? else { continue };
                body.pack_start(w.clone(), false, false, 0)?;
                self.inner.controls.borrow_mut().push(HeaderBarControl { item, widget: w });
                count += 1;
            }
            if count == 0 { body.widget().destroy(); continue; }
            body.widget().set_visible(true)?;
            self.inner.title_boxes.borrow_mut().push(body.clone());
            let id = self.pack(&OwnedWidget::new(body), pack)?;
            self.reorder_child(id, 0)?;
        }
        Ok(())
    }

    pub(crate) fn shows_app_menu(&self) -> bool {
        self.inner.controls.borrow().iter().any(|c| c.item.kind == HeaderBarDecorationKind::Menu)
    }

    fn clear_window_controls(&self) -> Result<(), ToolkitError> {
        self.inner.controls.borrow_mut().clear();
        let title_boxes = std::mem::take(&mut *self.inner.title_boxes.borrow_mut());
        for side in title_boxes.into_iter().rev() {
            let w = side.widget();
            let id = self.inner.state.borrow().children.iter().find(|c| c.body.widget.shares_state_with(&w)).map(|c| c.body.id);
            if let Some(id) = id { self.remove(id)?; }
            w.destroy();
        }
        Ok(())
    }

    fn title_control(
        &self,
        item: HeaderBarDecorationItem,
        window: Option<&Window>,
        icon_src: &HeaderBarIconSource,
        menu: Option<&crate::application::ApplicationMenu>,
    ) -> Result<Option<OwnedWidget>, ToolkitError> {
        let icon = |sz| window.map(|w| window_icon_pixels(w, icon_src, sz)).transpose().map(Option::flatten);
        let style_ctrl = |w: &WidgetState, cls: &str| -> Result<(), ToolkitError> {
            w.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
            add_style_class(w, TITLE_BUTTON_CLASS)?;
            add_style_class(w, cls)?;
            w.set_visible(true)?;
            Ok(())
        };
        let widget = match item.kind {
            HeaderBarDecorationKind::Icon => {
                let Some(px) = icon(TITLE_ICON_PIXEL_SIZE)? else { return Ok(None) };
                let img = Image::new_from_pixels(px);
                style_ctrl(&img.widget(), "icon")?;
                img.widget().set_size_request(TITLE_ICON_PIXEL_SIZE as i32, TITLE_ICON_PIXEL_SIZE as i32);
                OwnedWidget::new(img)
            }
            HeaderBarDecorationKind::Menu => {
                let btn = crate::menu_button::MenuButton::new();
                btn.set_menu_model(menu).map_err(provider_error)?;
                btn.set_use_popover(true).map_err(provider_error)?;
                let img = match icon(TITLE_MENU_ICON_PIXEL_SIZE)? {
                    Some(px) => Image::new_from_pixels(px),
                    None => Image::new_from_named_resource(TITLE_MENU_FALLBACK_ICON, crate::icon_set::IconSize::MENU, None).map_err(provider_error)?,
                };
                img.widget().set_visible(true)?;
                btn.body().button().set_image(Some(&img))?;
                let w = btn.widget();
                style_ctrl(&w, "appmenu")?;
                w.set_can_focus(false)?;
                self.set_accessible_name(&w, "Application menu")?;
                OwnedWidget::new(btn)
            }
            kind => {
                let action = item.action.ok_or_else(|| hb_err(ErrorKind::Io, "header bar: decoration has no window action"))?;
                let control = crate::window_chrome::WindowControlKind::from_request(action);
                let (cls, icon_name, name) = (control.css_class(), control.icon_name(), control.accessible_name());
                let is_default_deco = self
                    .widget()
                    .get_style_context()
                    .is_ok_and(|st| st.has_class("default-decoration"));
                let btn = Button::new_empty();
                let img = Image::new_from_icon_name(
                    Some(icon_name),
                    crate::icon_set::IconSize::MENU,
                    Rc::new(crate::window_chrome::WindowControlIconProvider),
                ).map_err(provider_error)?;
                img.set_pixel_size(crate::window_chrome::CLASSIC_CONTROL_ICON_PX as i32).map_err(provider_error)?;
                img.set_use_fallback(true).map_err(provider_error)?;
                img.widget().set_visible(true)?;
                btn.set_image(Some(&img))?;
                let w = btn.widget();
                style_ctrl(&w, cls)?;
                if is_default_deco {
                    let d = crate::window_chrome::CLASSIC_BUTTON_DIAMETER_PX as i32;
                    w.set_size_request(d, d);
                }
                w.set_can_focus(false)?;
                btn.set_focus_on_click(false)?;
                self.set_accessible_name(&w, name)?;
                let (weak, src) = (self.downgrade(), w.downgrade());
                btn.connect_clicked(move |_| {
                    if let (Some(bar), Some(w)) = (weak.upgrade(), src.upgrade())
                        && bar.inner.controls.borrow().iter().any(|c| c.widget.widget_state().shares_state_with(&w))
                    {
                        let _ = bar.emit_window_request(action, kind == HeaderBarDecorationKind::Maximize);
                    }
                })?;
                OwnedWidget::new(btn)
            }
        };
        Ok(Some(widget))
    }

    fn set_accessible_name(&self, w: &WidgetState, msg: &str) -> Result<(), ToolkitError> {
        let name = self.inner.translations.borrow()
            .translate(Some(crate::localization::GTK_COMPAT_TRANSLATION_DOMAIN), msg).map_err(provider_error)?;
        w.get_accessible().map_err(provider_error)?.set_name(Some(&name));
        Ok(())
    }

    fn measure_children(&self, axis: WidgetLayoutAxis, constraint: i32) -> WidgetAxisSize {
        self.bind_sizing_services();
        let s = self.inner.state.borrow().clone();
        let for_size = u32::try_from(constraint).ok();
        let res = (|| -> Result<WidgetAxisSize, ToolkitError> {
            if for_size.is_some_and(|x| x > MAX_PIXEL_COUNT) { return Err(overflow_err(())); }
            if axis == WidgetLayoutAxis::Vertical && for_size.is_some() {
                return Err(hb_err(ErrorKind::Unsupported, "header bar: unsupported contextual measure"));
            }
            let (mut min, mut nat, mut vis) = (0i64, 0i64, 0i64);
            let mut acc = |req: RequestedSize| {
                if axis == WidgetLayoutAxis::Horizontal { min += i64::from(req.minimum()); nat += i64::from(req.natural()); }
                else { min = min.max(i64::from(req.minimum())); nat = nat.max(i64::from(req.natural())); }
            };
            for c in s.children.iter().filter(|c| c.body.visible()) {
                acc(widget_request(&c.body.object, axis, for_size)?);
                vis += 1;
            }
            if let Some(center) = s.center().filter(|c| c.visible()) {
                let obj = match &s.builtin_title {
                    Some(b) if for_size.is_some() || axis == WidgetLayoutAxis::Vertical => &b.sizing,
                    _ => &center.object,
                };
                acc(widget_request(obj, axis, None)?);
                vis += 1;
            }
            if axis == WidgetLayoutAxis::Horizontal {
                let edges = if vis > 0 { 2 * i64::from(crate::window_chrome::CLASSIC_BUTTON_TRAILING_INSET_PX) } else { 0 };
                let gaps = (vis - 1).max(0) * i64::from(s.spacing) + edges;
                min += gaps;
                nat += gaps;
            }
            Ok(WidgetAxisSize { minimum: narrow(min)?, natural: narrow(nat)? })
        })();
        res.unwrap_or(WidgetAxisSize { minimum: 0, natural: 0 })
    }

    fn allocate_widget_children(&self, raw: GdkRectangle) -> Result<(), ToolkitError> {
        self.bind_sizing_services();
        let s = self.inner.state.borrow().clone();
        let mut latch = crate::widget_object::WidgetChangeLatch::new();
        if let Some(b) = &s.builtin_title { for label in &b.labels { latch.watch_label(label); } }
        let bounds = PixelRect::new(
            i64::from(raw.x), i64::from(raw.y),
            u32::try_from(raw.width).map_err(overflow_err)?, u32::try_from(raw.height).map_err(overflow_err)?,
        )?;
        check_bounds(bounds)?;
        let visible: Vec<_> = s.children.iter().filter(|c| c.body.visible()).collect();
        let style = self.widget().get_style_context()?;
        let is_default_deco = style.has_class("default-decoration");
        if is_default_deco {
            let compact = bounds.width() <= crate::window_chrome::CLASSIC_COMPACT_BREAKPOINT_PX;
            if compact != style.has_class("compact") {
                if compact { style.add_class("compact")?; } else { style.remove_class("compact"); }
            }
        }
        let pure_default_deco = is_default_deco
            && s.custom_title.is_none()
            && visible.len() <= 1
            && visible.iter().all(|c| self.internal_control(&c.body.widget));
        if pure_default_deco {
            let rtl = s.direction == WidgetLayoutDirection::RightToLeft
                || self.widget().direction() == WidgetLayoutDirection::RightToLeft;
            let win = self.widget().containing_window().ok().flatten();
            let maximized = win.as_ref().is_some_and(Window::is_maximized);
            let fullscreen = win.as_ref().is_some_and(Window::is_fullscreen);
            let scale = win
                .as_ref()
                .and_then(|w| w.widget().get_window())
                .map(|n| n.get_scale_factor())
                .unwrap_or_default();
            let kinds: Vec<crate::window_chrome::WindowControlKind> = self
                .inner
                .controls
                .borrow()
                .iter()
                .filter_map(|c| c.item.action.map(crate::window_chrome::WindowControlKind::from_request))
                .collect();
            let metrics = crate::window_chrome::WindowChromeMetrics::classic();
            let layout = crate::window_chrome::WindowChromeLayout::compute(
                metrics,
                bounds.width(),
                bounds.height().saturating_add(metrics.divider_height),
                scale,
                &kinds,
                rtl,
                maximized,
                fullscreen,
            );
            if let Some(b) = &s.builtin_title {
                let target_xalign = if layout.title_centered { 0.5 } else { 0.0 };
                b.labels[0].set_xalign(target_xalign);
                b.labels[1].set_xalign(target_xalign);
                b.display.widget.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
            }
            if let (Some(ctrl_box), Some(first_slot), Some(last_slot)) =
                (visible.first(), layout.buttons.first(), layout.buttons.last())
            {
                let min_x = first_slot.logical_rect.x.min(last_slot.logical_rect.x);
                let max_right = (first_slot.logical_rect.x + first_slot.logical_rect.width)
                    .max(last_slot.logical_rect.x + last_slot.logical_rect.width);
                let btn_d = metrics.button_diameter as i32;
                let bx = narrow(bounds.x() + i64::from(min_x))?;
                let by = narrow(bounds.y() + i64::from(((bounds.height() as i32) - btn_d).max(0) / 2))?;
                ctrl_box.body.widget.size_allocate(GdkRectangle {
                    x: bx,
                    y: by,
                    width: (max_right - min_x).max(0),
                    height: btn_d.min(bounds.height() as i32),
                }).map_err(provider_error)?;
            }
            if let Some(center) = s.center().filter(|c| c.visible()) {
                let tx = narrow(bounds.x() + i64::from(layout.title_rect.x))?;
                let ty = narrow(bounds.y())?;
                center.widget.size_allocate(GdkRectangle {
                    x: tx,
                    y: ty,
                    width: layout.title_rect.width.max(0),
                    height: i32::try_from(bounds.height()).map_err(overflow_err)?,
                }).map_err(provider_error)?;
            }
            return Ok(());
        }
        if let Some(b) = &s.builtin_title {
            for label in &b.labels[..2] { label.set_xalign(0.5); }
        }
        let expand_map: Vec<_> = s.bodies().filter(|b| b.visible())
            .map(|b| Ok((b.id, b.widget.compute_expand(WidgetLayoutAxis::Horizontal).map_err(provider_error)?)))
            .collect::<Result<_, ToolkitError>>()?;
        let expands = |id| expand_map.iter().find(|(k, _)| *k == id).is_some_and(|(_, v)| *v);
        let (mut sizes, mut counts) = (Vec::with_capacity(visible.len()), [0i64; 2]);
        for c in &visible {
            sizes.push(widget_request(&c.body.object, WidgetLayoutAxis::Horizontal, Some(bounds.height()))?);
            if expands(c.body.id) { counts[c.pack.index()] += 1; }
        }
        let center = s.center().filter(|c| c.visible());
        let title_nat = match center {
            Some(c) => i64::from(widget_request(&c.object, WidgetLayoutAxis::Horizontal, Some(bounds.height()))?.natural()),
            None => 0,
        };
        let inset = i64::from(crate::window_chrome::CLASSIC_BUTTON_TRAILING_INSET_PX.min(bounds.width() / 2));
        let (spacing, width) = (i64::from(s.spacing), i64::from(bounds.width()) - 2 * inset);
        let mut extra = width - visible.len() as i64 * spacing - title_nat;
        for sz in &sizes { extra -= i64::from(sz.minimum()); }
        let mut remaining = i64::from(distribute_natural_allocation(u32::try_from(extra.max(0)).map_err(overflow_err)?, &mut sizes)?);
        let mut side = [0i64; 2];
        for (c, sz) in visible.iter().zip(&sizes) { side[c.pack.index()] += i64::from(sz.minimum()) + spacing; }
        let title_expands = center.is_some_and(|c| expands(c.id));
        let (mut bonus, mut left) = ([0i64; 2], [0i64; 2]);
        for i in 0..2 {
            let mut free = width / 2 - title_nat / 2 - side[i];
            if free > 0 && counts[i] > 0 {
                remaining -= free;
                if title_expands { free -= free / 2; }
                side[i] += free;
                bonus[i] = free / counts[i];
                left[i] = free % counts[i];
            }
        }
        let rtl = s.direction == WidgetLayoutDirection::RightToLeft;
        let place = |body: &HeaderBarBodySnapshot, x: i64, w: i64| -> Result<(), ToolkitError> {
            let r = place_rect(bounds, rtl, x + inset, w)?;
            let height = if is_default_deco && self.internal_control(&body.widget) {
                crate::window_chrome::CLASSIC_BUTTON_DIAMETER_PX.min(r.height())
            } else if body.widget.style_class().get_css_name() == "button" {
                widget_request(&body.object, WidgetLayoutAxis::Vertical, None)?.natural().min(r.height())
            } else { r.height() };
            body.widget.size_allocate(GdkRectangle {
                x: narrow(r.x())?, y: narrow(r.y() + i64::from((r.height() - height) / 2))?,
                width: narrow(i64::from(r.width()))?, height: narrow(i64::from(height))?,
            }).map_err(provider_error)
        };
        let mut pos = [0i64, width];
        for (c, sz) in visible.iter().zip(&sizes) {
            if latch.is_latched() { return Ok(()); }
            let i = c.pack.index();
            let mut cw = i64::from(sz.minimum());
            if expands(c.body.id) { cw += bonus[i]; if left[i] > 0 { cw += 1; left[i] -= 1; } }
            let x = if i == 0 { let x = pos[0]; pos[0] += cw + spacing; x }
                else { pos[1] -= cw; let x = pos[1]; pos[1] -= spacing; x };
            place(&c.body, x, cw)?;
        }
        let insuff = || hb_err(ErrorKind::InvalidArgument, "header bar: insufficient space");
        match center {
            Some(c) => {
                let mut tw = (width - side[0] - side[1]).min(title_nat);
                if tw < 0 { return Err(insuff()); }
                let mut x = (width - tw) / 2;
                if title_expands && remaining > 0 { tw += remaining; x -= remaining / 2; }
                if side[0] > x { x = side[0]; } else if width - side[1] < x + tw { x = width - side[1] - tw; }
                if x < side[0] || x + tw > width - side[1] { return Err(insuff()); }
                place(c, x, tw)?;
            }
            None if side[0] + side[1] > width => return Err(insuff()),
            None => {}
        }
        Ok(())
    }
}

fn sync_builtin(bundle: &HeaderBarBuiltinTitle, s: &HeaderBarSnapshot) -> Result<(), ToolkitError> {
    let allow_subtitle = s.variant == HeaderBarVariant::FlatActions;
    let has_text = allow_subtitle && s.subtitle.as_deref().is_some_and(|t| !t.is_empty());
    let [title, subtitle, sizing_title, sizing_subtitle] = &bundle.labels;
    title.set_text(s.title.as_deref().unwrap_or(""))?;
    subtitle.set_text(s.subtitle.as_deref().unwrap_or(""))?;
    subtitle.widget().set_visible(has_text)?;
    title.widget().set_visible(true)?;
    sizing_title.widget().set_visible(true)?;
    sizing_subtitle.widget().set_visible(allow_subtitle && (s.has_subtitle || has_text))?;
    Ok(())
}

fn decoration_items(source: &HeaderBarSnapshot, layout: Option<&str>, ctx: HeaderBarDecorationContext) -> Vec<HeaderBarDecorationItem> {
    let mut items = Vec::new();
    let Some(layout) = layout.filter(|_| source.show_close_button && ctx.is_toplevel) else { return items };
    let mut split = layout.splitn(2, ':');
    let rtl = source.direction == WidgetLayoutDirection::RightToLeft;
    for (gi, group) in [split.next(), split.next()].into_iter().enumerate() {
        let Some(group) = group.filter(|g| !g.is_empty()) else { continue };
        let pack = if gi == 0 { HeaderBarPack::Start } else { HeaderBarPack::End };
        let side = if (pack == HeaderBarPack::Start) != rtl { HeaderBarDecorationSide::Left } else { HeaderBarDecorationSide::Right };
        for (token_index, token) in group.split(',').enumerate() {
            let (kind, action) = match token {
                "icon" if ctx.sovereign && ctx.window_icon_available => (HeaderBarDecorationKind::Icon, None),
                "menu" if ctx.sovereign && ctx.application_menu_available && !ctx.shell_shows_application_menu => (HeaderBarDecorationKind::Menu, None),
                "minimize" if ctx.sovereign => (HeaderBarDecorationKind::Minimize, Some(WindowControlRequest::Minimize)),
                "maximize" if ctx.sovereign && ctx.resizable => (
                    HeaderBarDecorationKind::Maximize,
                    Some(if ctx.maximized { WindowControlRequest::Restore } else { WindowControlRequest::Maximize }),
                ),
                "close" if ctx.deletable => (HeaderBarDecorationKind::Close, Some(WindowControlRequest::Close)),
                _ => continue,
            };
            items.push(HeaderBarDecorationItem { kind, pack, side, token_index, action });
        }
    }
    if rtl { items.reverse(); }
    items
}

fn place_rect(bounds: PixelRect, rtl: bool, mut x: i64, width: i64) -> Result<PixelRect, ToolkitError> {
    if width < 0 || x < 0 || x + width > i64::from(bounds.width()) {
        return Err(hb_err(ErrorKind::InvalidArgument, "header bar: insufficient space"));
    }
    if rtl { x = i64::from(bounds.width()) - x - width; }
    let r = PixelRect::new(
        bounds.x().checked_add(x).ok_or_else(|| overflow_err(()))?, bounds.y(),
        u32::try_from(width).map_err(overflow_err)?, bounds.height(),
    )?;
    check_bounds(r)?;
    Ok(r)
}

fn narrow(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(overflow_err) }
fn check_bounds(b: PixelRect) -> Result<(), ToolkitError> {
    if b.width() > MAX_PIXEL_COUNT || b.height() > MAX_PIXEL_COUNT { return Err(overflow_err(())); }
    narrow(b.x())?; narrow(b.y())?; narrow(b.right())?; narrow(b.bottom())?;
    Ok(())
}

struct HeaderBarWidgetClass(RefCell<Weak<Inner>>);
impl HeaderBarWidgetClass {
    fn owner(&self) -> Option<HeaderBar> { self.0.borrow().upgrade().map(|inner| HeaderBar { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis, c: i32) -> WidgetAxisSize {
        let Some(o) = self.owner() else { return WidgetAxisSize { minimum: 0, natural: 0 } };
        CssBoxExtents::measure_around(&o.widget(), axis, c, |c| o.measure_children(axis, c))
    }
}

impl WidgetClass for HeaderBarWidgetClass {
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let is_default_deco = draw
            .widget
            .get_style_context()
            .is_ok_and(|s| s.has_class("default-decoration"));
        let bar_alloc = draw.widget.allocation();
        if is_default_deco {
            let chrome_style = crate::window_chrome::WindowChromeStyle::current();
            let maximized = draw.widget.container_parent().is_some_and(|p| {
                p.get_style_context()
                    .is_ok_and(|s| s.has_class("maximized") || s.has_class("fullscreen"))
            });
            let r = if maximized { 0.0 } else { chrome_style.metrics.corner_radius };
            let backdrop = draw
                .widget
                .get_state_flags()
                .contains(crate::widget::WidgetStateFlags::BACKDROP);
            crate::window_chrome::paint_window_chrome_titlebar(
                &draw.context,
                bar_alloc,
                [r, r, 0.0, 0.0],
                backdrop,
                &chrome_style,
            )?;
        } else {
            crate::container::draw_css_box(&draw.widget, &draw.context, bar_alloc)?;
        }
        let drawn = crate::container::draw_container_children(draw)?;
        if let Some(owner) = self.owner() && is_default_deco {
            let chrome_style = crate::window_chrome::WindowChromeStyle::current();
            for (_, btn) in owner.window_controls() {
                let bw = btn.widget();
                if bw.is_visible() && bw.has_visible_focus()? {
                    crate::window_chrome::paint_control_focus_ring(
                        &draw.context,
                        bw.allocation(),
                        bar_alloc,
                        &chrome_style,
                    )?;
                }
            }
        }
        Ok(drawn)
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { WidgetRequestMode::WidthForHeight }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        self.measure(axis, if axis == WidgetLayoutAxis::Horizontal { for_size } else { -1 })
    }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(a)?;
        let inv = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request");
        self.owner().ok_or_else(inv)?.allocate_widget_children(CssBoxExtents::of(w)?.content_box(a)).map_err(|_| inv())
    }
    fn direction_changed(&self, _: &WidgetState, _: WidgetLayoutDirection) {
        if let Some(o) = self.owner() { o.set_direction(o.widget().direction()); let _ = o.update_window_buttons(); }
    }
    fn hierarchy_changed(&self, _: &WidgetParentEvent) {
        if let Some(o) = self.owner() { let _ = o.toplevel_changed(); }
    }
}

fn widget_request(obj: &OwnedWidget, axis: WidgetLayoutAxis, for_size: Option<u32>) -> Result<RequestedSize, ToolkitError> {
    let w = obj.widget_state();
    let sz = match (axis, for_size) {
        (WidgetLayoutAxis::Horizontal, None) => w.get_preferred_width(),
        (WidgetLayoutAxis::Vertical, None) => w.get_preferred_height(),
        (WidgetLayoutAxis::Horizontal, Some(s)) => w.get_preferred_width_for_height(s as i32),
        (WidgetLayoutAxis::Vertical, Some(s)) => w.get_preferred_height_for_width(s as i32),
    }.map_err(provider_error)?;
    Ok(RequestedSize::new(u32::try_from(sz.minimum).map_err(overflow_err)?, u32::try_from(sz.natural).map_err(overflow_err)?)?)
}

fn add_style_class(w: &WidgetState, class: &str) -> Result<(), ToolkitError> {
    w.get_style_context().map_err(provider_error)?.add_class(class).map_err(provider_error)
}

fn window_icon_source(w: &Window) -> HeaderBarIconSource {
    if let Some(n) = w.get_icon_name() { return HeaderBarIconSource::Name(n); }
    let list = w.get_icon_list();
    if !list.is_empty() { return HeaderBarIconSource::Pixels(list); }
    match w.environment().default_icon_source() {
        WindowIconSource::Name(n) => HeaderBarIconSource::Name(n),
        WindowIconSource::Pixels(l) if !l.is_empty() => HeaderBarIconSource::Pixels(l),
        _ => HeaderBarIconSource::Missing,
    }
}

fn window_icon_pixels(w: &Window, src: &HeaderBarIconSource, size: u32) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
    match src {
        HeaderBarIconSource::Missing => Ok(None),
        HeaderBarIconSource::Name(n) => Ok(w.environment().icon_theme().load_icon(n, size, crate::icon_theme::IconLookupFlags { force_size: true, ..Default::default() }).ok()),
        HeaderBarIconSource::Pixels(list) => {
            if list[0].dimensions().width() <= size { return Ok(Some(list[0].clone())); }
            scale_icon_pixels(&list[0], size).map(|p| Some(Arc::new(p)))
        }
    }
}

fn scale_icon_pixels(source: &ImagePixels, size: u32) -> Result<ImagePixels, ToolkitError> {
    use crate::surface::{CpuSurface, RgbaPixel};
    let dims = source.dimensions();
    let mut surface = CpuSurface::new(PixelDimensions::new(size, size)?, RgbaPixel { red: 0, green: 0, blue: 0, alpha: 0 }).map_err(provider_error)?;
    let axis = |pos: u32, ext: u32| {
        let c = ((f64::from(pos) + 0.5) * f64::from(ext) / f64::from(size) - 0.5).clamp(0.0, f64::from(ext - 1));
        let lo = c.floor() as u32;
        (lo, (lo + 1).min(ext - 1), c - f64::from(lo))
    };
    for y in 0..size {
        let (y0, y1, fy) = axis(y, dims.height());
        for x in 0..size {
            let (x0, x1, fx) = axis(x, dims.width());
            let (mut alpha, mut color) = (0.0, [0.0; 3]);
            for (sx, sy, w) in [(x0, y0, (1.0 - fx) * (1.0 - fy)), (x1, y0, fx * (1.0 - fy)), (x0, y1, (1.0 - fx) * fy), (x1, y1, fx * fy)] {
                let p = source.surface().pixel(sx, sy).ok_or_else(|| overflow_err(()))?;
                let wa = w * f64::from(p.alpha);
                alpha += wa;
                for (t, ch) in color.iter_mut().zip([p.red, p.green, p.blue]) { *t += wa * f64::from(ch); }
            }
            let ch = |t: f64| if alpha == 0.0 { 0 } else { (t / alpha).round().clamp(0.0, 255.0) as u8 };
            surface.set_pixel(x, y, RgbaPixel { red: ch(color[0]), green: ch(color[1]), blue: ch(color[2]), alpha: alpha.round().clamp(0.0, 255.0) as u8 }).map_err(provider_error)?;
        }
    }
    Ok(ImagePixels::new(surface, source.profile()))
}
