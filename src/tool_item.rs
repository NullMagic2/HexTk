//! Module: hex_toolkit::tool_item
//! Purpose: Toolbar items, concrete controls, overflow proxies, and toolbar shell policies.

use crate::box_layout::BoxOrientation;
use crate::container::{create_widget_child_window, destroy_widget_child_window, draw_css_box, wait_window, CssBoxExtents};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventType};
use crate::gdk_window::{GdkGravity, GdkWindow};
use crate::geometry::GdkRectangle;
use crate::icon_set::IconSize;
use crate::image::{Image, ImageIconProvider, ImageStorageType};
use crate::menu::{CheckMenuItem, ImageMenuEnvironment, ImageMenuItem, Menu, MenuDetacher, MenuEnvironment, MenuId, MenuItem, SeparatorMenuItem};
use crate::radio_button::RadioButton;
use crate::signal::{HandlerId, Signal};
use crate::size_group::{SizeGroup, SizeGroupWidgetId};
use crate::text_layout::TextEllipsizeMode;
use crate::widget::{
    Button, ButtonRelief, Label, PropertyChange, ToggleButton, WidgetChange, WidgetClass,
    WidgetDraw, WidgetError, WidgetEvent, WidgetEventKind, WidgetFocusDirection,
    WidgetFocusRequest, WidgetNativeClassFuture, WidgetState,
};
use crate::widget_box::{WidgetBox, WidgetBoxChangeKind, WidgetBoxChildId};
use crate::widget_layout::{
    Requisition, WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines,
    WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject, collect_show_all_children};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

const TOOL_BUTTON_PROXY_ID: &str = "gtk-tool-button-menu-id";
const TOGGLE_TOOL_BUTTON_PROXY_ID: &str = "gtk-toggle-tool-button-menu-id";
const TOOL_SEPARATOR_PROXY_ID: &str = "gtk-separator-menu-item";
const SEPARATOR_MENU_ITEM_TYPE: &str = "GtkSeparatorMenuItem";
const MENU_TOOL_BUTTON_STYLE_CLASS: &str = "menu-tool-button";
const SEPARATOR_INVISIBLE_STYLE_CLASS: &str = "invisible";
const TOOLBAR_ARROW_ICON_HORIZONTAL: &str = "pan-down-symbolic";
const TOOLBAR_ARROW_ICON_VERTICAL: &str = "pan-end-symbolic";
pub(crate) const TOOLBAR_MAX_CHILD_EXPAND_PROPERTY: &str = "max-child-expand";
pub(crate) const DEFAULT_TOOLBAR_MAX_CHILD_EXPAND: i32 = i32::MAX;
pub(crate) const TOOL_ICON_SPACING_PROPERTY: &str = "icon-spacing";
pub(crate) const DEFAULT_TOOL_ICON_SPACING: i32 = 3;
pub(crate) const TOOL_GROUP_EXPANDER_SIZE_PROPERTY: &str = "expander-size";
pub(crate) const DEFAULT_TOOL_GROUP_EXPANDER_SIZE: i32 = 16;
pub(crate) const TOOL_GROUP_HEADER_SPACING_PROPERTY: &str = "header-spacing";
pub(crate) const DEFAULT_TOOL_GROUP_HEADER_SPACING: i32 = 2;
const PRIMARY_BUTTON: u32 = 1;
const TOOLBAR_CONTEXT_BUTTON: u32 = 3;
const TOOLBAR_SHIFT_MASK: u32 = 1;
const TOOLBAR_LOCK_MASK: u32 = 1 << 1;
const TOOLBAR_CONTROL_MASK: u32 = 1 << 2;
const TOOL_TEXT_ALIGNMENT: f32 = 0.5;
const TOOL_VERTICAL_LABEL_ANGLE: f64 = 90.0;
const TOOLBAR_HOMOGENEOUS_CHARACTERS: u32 = 13;
const UNMEASURED: WidgetAxisSize = WidgetAxisSize { minimum: -1, natural: -1 };
const EMPTY_REQUEST: WidgetAxisSize = WidgetAxisSize { minimum: 0, natural: 0 };

fn tool_err(kind: ErrorKind, detail: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, kind, detail)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolbarStyle { Icons, Text, Both, BothHorizontal }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolItemKind { Plain, Button, Toggle, Radio, Menu, Separator }

struct EnvironmentInner {
    menus: MenuEnvironment,
    default_style: Cell<ToolbarStyle>,
    default_icon_size: Cell<IconSize>,
    icon_provider: RefCell<Option<Rc<dyn ImageIconProvider>>>,
}

#[derive(Clone)]
pub struct ToolEnvironment(Rc<EnvironmentInner>);

impl Default for ToolEnvironment {
    fn default() -> Self { Self::new() }
}

impl ToolEnvironment {
    pub fn new() -> Self {
        Self(Rc::new(EnvironmentInner {
            menus: MenuEnvironment::default(),
            default_style: Cell::new(ToolbarStyle::BothHorizontal),
            default_icon_size: Cell::new(IconSize::LARGE_TOOLBAR),
            icon_provider: RefCell::new(None),
        }))
    }
    pub fn set_icon_provider(&self, provider: Option<Rc<dyn ImageIconProvider>>) {
        drop(self.0.icon_provider.replace(provider));
    }
    pub fn menus(&self) -> &MenuEnvironment { &self.0.menus }
    pub fn set_defaults(&self, style: ToolbarStyle, size: IconSize) -> Result<(), ToolkitError> {
        if size == IconSize::INVALID { return Err(tool_err(ErrorKind::InvalidGeometry, "invalid tool item size")); }
        self.0.default_style.set(style);
        self.0.default_icon_size.set(size);
        Ok(())
    }
}

enum Control { Plain, Button(Button), Toggle(ToggleButton), Radio(RadioButton) }

impl Control {
    fn button(&self) -> Option<Button> {
        match self {
            Self::Button(b) => Some(b.clone()),
            Self::Toggle(b) => Some(b.button()),
            Self::Radio(b) => Some(b.button()),
            Self::Plain => None,
        }
    }
    fn owned(&self) -> Option<OwnedWidget> {
        match self {
            Self::Plain => None,
            Self::Button(b) => Some(OwnedWidget::new(b.clone())),
            Self::Toggle(b) => Some(OwnedWidget::new(b.clone())),
            Self::Radio(b) => Some(OwnedWidget::new(b.clone())),
        }
    }
    fn active(&self) -> bool {
        match self { Self::Toggle(b) => b.is_active(), Self::Radio(b) => b.is_active(), _ => false }
    }
}

type TextGroup = (SizeGroup, SizeGroupWidgetId, WidgetState);

#[derive(Default)]
struct ToolState {
    expand: bool,
    homogeneous: bool,
    important: bool,
    visible_horizontal: bool,
    visible_vertical: bool,
    tooltip: Option<(String, bool)>,
    arrow_tooltip: Option<(String, bool)>,
    label: Option<String>,
    use_underline: bool,
    icon_name: Option<String>,
    icon_widget: Option<OwnedWidget>,
    label_widget: Option<OwnedWidget>,
    child: Option<(OwnedWidget, WidgetBoxChildId)>,
    proxy: Option<(String, MenuItem)>,
    proxy_active_handler: Option<HandlerId>,
    proxy_check: Option<CheckMenuItem>,
    toolbar: Weak<ToolbarInner>,
    menu: Option<Menu>,
    menu_handler: Option<HandlerId>,
    menu_deactivate: Option<HandlerId>,
    draw: bool,
    text_group: Option<TextGroup>,
}

impl ToolState {
    fn clear_bindings(&mut self, destroy_menu: bool) {
        if let Some((g, id, _)) = self.text_group.take() { let _ = g.remove_widget(id); }
        if let Some(menu) = self.menu.take() {
            if let Some(h) = self.menu_handler.take() { menu.widget().disconnect_changed(h); }
            if let Some(h) = self.menu_deactivate.take() { menu.shell().disconnect(h); }
            if destroy_menu { menu.widget().destroy(); } else { let _ = menu.detach(); }
        }
        if let (Some((_, p)), Some(h)) = (self.proxy.take(), self.proxy_active_handler.take()) { p.disconnect(h); }
        drop((self.proxy_check.take(), self.icon_widget.take(), self.label_widget.take(), self.child.take()));
    }
}

#[doc(hidden)]
pub struct ToolInner {
    kind: ToolItemKind,
    environment: ToolEnvironment,
    body: WidgetBox,
    menu_content: Option<WidgetBox>,
    control: Control,
    arrow: Option<(ToggleButton, Image)>,
    state: RefCell<ToolState>,
    create_proxy: Signal<ToolItem, bool>,
    reconfigured: Signal<ToolItem>,
    clicked: Signal<ToolButton>,
    toggled: Signal<ToggleToolButton>,
    show_menu: Signal<MenuToolButton>,
    button_handler: Cell<Option<HandlerId>>,
    toggle_handler: Cell<Option<HandlerId>>,
    proxy_sync: Cell<bool>,
    base_handler: Cell<Option<HandlerId>>,
    arrow_handlers: Cell<Option<(HandlerId, HandlerId)>>,
    body_handler: Cell<Option<HandlerId>>,
    style_handler: Cell<Option<HandlerId>>,
    contents_invalid: Cell<bool>,
    drag_window: RefCell<Option<GdkWindow>>,
}

impl Drop for ToolInner {
    fn drop(&mut self) {
        if let (Some(b), Some(h)) = (self.control.button(), self.button_handler.take()) { b.disconnect_clicked(h); }
        if let Some(h) = self.toggle_handler.take() {
            match &self.control { Control::Toggle(b) => { b.disconnect_toggled(h); } Control::Radio(b) => { b.disconnect(h); } _ => {} }
        }
        if let Some(h) = self.base_handler.take() { self.body.widget().disconnect_changed(h); }
        if let Some(h) = self.body_handler.take() { self.body.disconnect_changed(h); }
        if let Some(h) = self.style_handler.take() { self.body.widget().disconnect_style(h); }
        if let (Some((a, _)), Some((p, t))) = (&self.arrow, self.arrow_handlers.take()) {
            a.widget().disconnect_event(p);
            a.disconnect_toggled(t);
        }
        self.state.get_mut().clear_bindings(false);
    }
}

#[derive(Clone)]
pub struct ToolItem(Rc<ToolInner>);

crate::impl_rc_handle!(ToolItem => ToolInner);
pub type WeakToolItem = crate::handle::WeakHandle<ToolItem>;

impl WidgetObject for ToolItem {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
}

fn alignment_for(alignment: f32, vertical: bool, reversed: bool) -> WidgetAlignment {
    let (low, high) = if vertical != reversed { (WidgetAlignment::End, WidgetAlignment::Start) } else { (WidgetAlignment::Start, WidgetAlignment::End) };
    if alignment < 0.4 { low } else if alignment > 0.6 { high } else { WidgetAlignment::Center }
}

fn layout_axis(vertical: bool) -> WidgetLayoutAxis {
    if vertical { WidgetLayoutAxis::Vertical } else { WidgetLayoutAxis::Horizontal }
}

fn drag_geometry(a: GdkRectangle) -> GdkRectangle {
    GdkRectangle { width: a.width.max(1), height: a.height.max(1), ..a }
}

fn move_resize_child_window(w: &GdkWindow, bounds: GdkRectangle) -> Result<(), ToolkitError> {
    let g = drag_geometry(bounds);
    wait_window(w, w.move_resize(f64::from(g.x), f64::from(g.y), f64::from(g.width), f64::from(g.height)))
        .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", e)))?;
    Ok(())
}

macro_rules! fwd_box_and_child_window {
    ($get_win:expr, $take_win:expr) => {
        fn map<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
            Box::pin(async move {
                let first = self.parent.map(widget).await?;
                if let Some(w) = ($get_win)(self) { w.show().await?; }
                Ok(first)
            })
        }
        fn unmap<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
            Box::pin(async move {
                let hidden = match ($get_win)(self) { Some(w) => Some(w.hide().await?), None => None };
                Ok(hidden.or(self.parent.unmap(widget).await?))
            })
        }
        fn unrealize<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
            Box::pin(async move {
                let first = match ($take_win)(self) { Some(w) => destroy_widget_child_window(widget, &w).await?, None => None };
                Ok(first.or(self.parent.unrealize(widget).await?))
            })
        }
        fn direction_changed(&self, w: &WidgetState, p: WidgetLayoutDirection) { self.parent.direction_changed(w, p) }
        fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> { self.parent.adjust_size_request(w, a, r) }
        fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> { self.parent.adjust_size_allocation(w, a, al) }
        fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> { self.parent.adjust_baseline_request(w, b) }
        fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> { self.parent.adjust_baseline_allocation(w, b) }
    };
}

struct ToolItemWidgetClass { owner: Rc<OnceCell<Weak<ToolInner>>>, parent: Rc<dyn WidgetClass> }

impl ToolItemWidgetClass {
    fn item(&self) -> Option<ToolItem> { self.owner.get().and_then(Weak::upgrade).map(ToolItem) }
    fn separator(&self) -> Option<ToolItem> { self.item().filter(|i| i.kind() == ToolItemKind::Separator) }
    fn sep_ev(&self) -> Option<bool> { self.separator().map(|i| i.0.state.borrow().draw) }
    fn sep_req(&self, w: &WidgetState, a: WidgetLayoutAxis) -> WidgetAxisSize {
        CssBoxExtents::of(w).and_then(|e| e.request(a, EMPTY_REQUEST)).unwrap_or(UNMEASURED)
    }
}

impl WidgetClass for ToolItemWidgetClass {
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(item) = self.separator() {
            if item.0.state.borrow().draw { draw_css_box(&draw.widget, &draw.context, draw.widget.allocation())?; }
            return Ok(false);
        }
        self.parent.draw_checked(draw)
    }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        self.parent.realize(w)?;
        if let Some(i) = self.separator() { i.create_drag_window()?; }
        Ok(())
    }
    fn button_press_event(&self, e: &WidgetEvent) -> bool { self.sep_ev().unwrap_or_else(|| self.parent.button_press_event(e)) }
    fn button_release_event(&self, e: &WidgetEvent) -> bool { self.sep_ev().unwrap_or_else(|| self.parent.button_release_event(e)) }
    fn motion_notify_event(&self, e: &WidgetEvent) -> bool { self.sep_ev().unwrap_or_else(|| self.parent.motion_notify_event(e)) }
    fn size_allocate(&self, w: &WidgetState, b: GdkRectangle, bl: i32) -> Result<(), ToolkitError> {
        self.parent.size_allocate(w, b, bl)?;
        if let Some(dw) = self.item().and_then(|i| i.drag_window()) { move_resize_child_window(&dw, b)?; }
        Ok(())
    }
    fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode {
        if self.separator().is_some() { WidgetRequestMode::ConstantSize } else { self.parent.get_request_mode(w) }
    }
    fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize {
        if self.separator().is_some() { self.sep_req(w, WidgetLayoutAxis::Horizontal) } else { self.parent.get_preferred_width(w) }
    }
    fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize {
        if self.separator().is_some() { self.sep_req(w, WidgetLayoutAxis::Vertical) } else { self.parent.get_preferred_height(w) }
    }
    fn get_preferred_width_for_height(&self, w: &WidgetState, h: i32) -> WidgetAxisSize {
        if self.separator().is_some() { self.sep_req(w, WidgetLayoutAxis::Horizontal) } else { self.parent.get_preferred_width_for_height(w, h) }
    }
    fn get_preferred_height_for_width(&self, w: &WidgetState, width: i32) -> WidgetAxisSize {
        if self.separator().is_some() { self.sep_req(w, WidgetLayoutAxis::Vertical) } else { self.parent.get_preferred_height_for_width(w, width) }
    }
    fn has_baseline_support(&self, w: &WidgetState) -> bool { self.parent.has_baseline_support(w) }
    fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, width: i32) -> (WidgetAxisSize, WidgetBaselines) {
        self.parent.get_preferred_height_and_baseline_for_width(w, width)
    }
    fwd_box_and_child_window!(
        |s: &Self| s.item().and_then(|i| i.drag_window()),
        |s: &Self| s.item().and_then(|i| i.0.drag_window.borrow_mut().take())
    );
}

impl ToolItem {
    pub(crate) fn control_button(&self) -> Option<Button> { self.0.control.button() }
    pub fn new(environment: &ToolEnvironment) -> Result<Self, ToolkitError> { Self::construct(environment, ToolItemKind::Plain, None) }

    fn construct(environment: &ToolEnvironment, kind: ToolItemKind, label: Option<&str>) -> Result<Self, ToolkitError> {
        let owner = Rc::new(OnceCell::new());
        let class_owner = owner.clone();
        let body = WidgetBox::with_class_wrapper(BoxOrientation::Horizontal, 0, move |parent| {
            Rc::new(ToolItemWidgetClass { owner: class_owner, parent })
        });
        let (name, css) = match kind {
            ToolItemKind::Plain => ("GtkToolItem", "widget"),
            ToolItemKind::Button => ("GtkToolButton", "toolbutton"),
            ToolItemKind::Toggle => ("GtkToggleToolButton", "togglebutton"),
            ToolItemKind::Radio => ("GtkRadioToolButton", "toolbutton"),
            ToolItemKind::Menu => ("GtkMenuToolButton", "toolbutton"),
            ToolItemKind::Separator => ("GtkSeparatorToolItem", "separator"),
        };
        body.widget().set_constructed_type(name, css);
        let menu_content = if kind == ToolItemKind::Menu {
            let c = WidgetBox::new(BoxOrientation::Horizontal, 0);
            c.widget().set_visible(true)?;
            body.pack_start(OwnedWidget::new(c.clone()), true, true, 0)?;
            Some(c)
        } else { None };
        let contents = menu_content.as_ref().unwrap_or(&body);
        let control = match kind {
            ToolItemKind::Toggle => Control::Toggle(ToggleButton::new("")),
            ToolItemKind::Radio => { let r = RadioButton::new(""); r.set_draw_indicator(false)?; Control::Radio(r) }
            ToolItemKind::Plain | ToolItemKind::Separator => Control::Plain,
            _ => Control::Button(Button::new("")),
        };
        if let Some(obj) = control.owned() {
            obj.widget_state().set_visible(true)?;
            contents.pack_start(obj, true, true, 0)?;
        }
        let arrow = if kind == ToolItemKind::Menu {
            let btn = ToggleButton::new("");
            let img = Image::new();
            img.set_icon_provider(environment.0.icon_provider.borrow().clone())?;
            img.set_from_icon_name(Some(TOOLBAR_ARROW_ICON_HORIZONTAL), IconSize::BUTTON)?;
            img.widget().set_visible(true)?;
            drop(btn.button().set_child(Some(&OwnedWidget::new(img.clone())))?);
            btn.widget().set_visible(true)?;
            btn.widget().set_sensitive(false)?;
            contents.pack_end(OwnedWidget::new(btn.clone()), false, true, 0)?;
            Some((btn, img))
        } else { None };
        let item = Self(Rc::new(ToolInner {
            kind, environment: environment.clone(), body, menu_content, control, arrow,
            state: RefCell::new(ToolState {
                homogeneous: !matches!(kind, ToolItemKind::Plain | ToolItemKind::Separator | ToolItemKind::Menu),
                visible_horizontal: true, visible_vertical: true, draw: true,
                label: label.map(str::to_owned),
                ..ToolState::default()
            }),
            create_proxy: Signal::new(), reconfigured: Signal::new(), clicked: Signal::new(),
            toggled: Signal::new(), show_menu: Signal::new(),
            button_handler: Cell::new(None), toggle_handler: Cell::new(None), proxy_sync: Cell::new(false),
            base_handler: Cell::new(None), arrow_handlers: Cell::new(None), body_handler: Cell::new(None),
            style_handler: Cell::new(None), contents_invalid: Cell::new(false), drag_window: RefCell::new(None),
        }));
        let _ = owner.set(Rc::downgrade(&item.0));
        let src = item.downgrade();
        item.widget().set_owned_body_capture(move || src.upgrade().map(OwnedWidget::new))?;
        if let Some(btn) = item.0.control.button() {
            if !matches!(item.0.control, Control::Radio(_)) { btn.set_class(None)?; }
            btn.set_focus_on_click(false)?;
            let w = item.downgrade();
            item.0.button_handler.set(Some(btn.connect_clicked(move |_| {
                if let Some(i) = w.upgrade() { let _ = i.clicked_default(); }
            })?));
        }
        let w = item.downgrade();
        let active_fwd = move |_: &PropertyChange<bool>| { if let Some(i) = w.upgrade() { let _ = i.active_changed(); } };
        item.0.toggle_handler.set(match &item.0.control {
            Control::Toggle(b) => Some(b.connect_toggled(active_fwd)?),
            Control::Radio(b) => Some(b.connect_toggled(active_fwd)?),
            _ => None,
        });
        if let Some((arrow, _)) = &item.0.arrow {
            item.widget().get_style_context()?.add_class(MENU_TOOL_BUTTON_STYLE_CLASS)?;
            let w = item.downgrade();
            let press = arrow.widget().connect_specific_event(WidgetEventKind::ButtonPress, move |e| {
                let Some(i) = w.upgrade() else { return false; };
                if e.event.get_button() != Some(PRIMARY_BUTTON) { return false; }
                let b = MenuToolButton(i);
                let _ = b.popup_menu_under_arrow();
                let _ = b.arrow_button().set_active(true);
                true
            })?;
            let w = item.downgrade();
            let tog = arrow.connect_toggled(move |_| { if let Some(i) = w.upgrade() { let _ = MenuToolButton(i).arrow_toggled(); } })?;
            item.0.arrow_handlers.set(Some((press, tog)));
        }
        let w = item.downgrade();
        item.0.base_handler.set(Some(item.widget().connect_changed(move |c| { if let Some(i) = w.upgrade() { i.base_changed(c); } })?));
        let w = item.downgrade();
        item.0.body_handler.set(Some(item.0.body.connect_changed(move |c| {
            if let WidgetBoxChangeKind::Removed(id) = c.kind { if let Some(i) = w.upgrade() { i.retire_owned(id); } }
        })));
        if item.0.control.button().is_some() {
            let w = item.downgrade();
            item.widget().set_notify_class(Some(Rc::new(move |e| { if let Some(i) = w.upgrade() { let _ = i.notify_contents(e.name); } })))?;
            let w = item.downgrade();
            item.0.style_handler.set(Some(item.widget().connect_style_updated(move |_| { if let Some(i) = w.upgrade() { let _ = i.refresh_icon_spacing(); } })?));
        }
        if let Control::Radio(r) = &item.0.control { r.button().widget().tag_tool_item(item.downgrade()); }
        if let Some(l) = label { item.update_accessible_label(l)?; }
        item.refresh_contents()?;
        Ok(item)
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn kind(&self) -> ToolItemKind { self.0.kind }
    fn same_item(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn downgrade(&self) -> WeakToolItem { crate::handle::RcHandle::downgrade(self) }
    pub(crate) fn toolbar(&self) -> Option<Toolbar> { self.0.state.borrow().toolbar.upgrade().map(Toolbar) }
    pub fn get_expand(&self) -> bool { self.0.state.borrow().expand }
    pub fn get_homogeneous(&self) -> bool { self.0.state.borrow().homogeneous }
    pub fn get_is_important(&self) -> bool { self.0.state.borrow().important }
    pub fn get_visible_horizontal(&self) -> bool { self.0.state.borrow().visible_horizontal }
    pub fn get_visible_vertical(&self) -> bool { self.0.state.borrow().visible_vertical }
    pub fn get_orientation(&self) -> BoxOrientation { self.toolbar().map_or(BoxOrientation::Horizontal, |b| b.0.class.get_orientation(&b)) }
    pub fn get_toolbar_style(&self) -> ToolbarStyle { self.toolbar().map_or(ToolbarStyle::Icons, |b| b.0.class.get_style(&b)) }
    pub fn get_icon_size(&self) -> IconSize { self.toolbar().map_or(IconSize::LARGE_TOOLBAR, |b| b.0.class.get_icon_size(&b)) }
    pub fn get_relief_style(&self) -> ButtonRelief { self.toolbar().map_or(ButtonRelief::None, |b| b.0.class.get_relief_style(&b)) }
    pub fn get_text_orientation(&self) -> BoxOrientation { self.toolbar().map_or(BoxOrientation::Horizontal, |b| b.0.class.get_text_orientation(&b)) }
    pub fn get_text_alignment(&self) -> f32 { self.toolbar().map_or(TOOL_TEXT_ALIGNMENT, |b| b.0.class.get_text_alignment(&b)) }
    pub fn get_ellipsize_mode(&self) -> TextEllipsizeMode { self.toolbar().map_or(TextEllipsizeMode::None, |b| b.0.class.get_ellipsize_mode(&b)) }
    pub fn get_text_size_group(&self) -> Option<SizeGroup> { self.toolbar().and_then(|b| b.0.class.get_text_size_group(&b)) }
    pub fn drag_window(&self) -> Option<GdkWindow> { self.0.drag_window.borrow().clone() }
    pub fn tooltip(&self) -> Option<(String, bool)> { self.0.state.borrow().tooltip.clone() }
    pub fn set_expand(&self, v: bool) -> Result<(), ToolkitError> { self.set_packing_flag(true, v) }
    pub fn set_homogeneous(&self, v: bool) -> Result<(), ToolkitError> { self.set_packing_flag(false, v) }
    pub fn set_is_important(&self, v: bool) -> Result<(), ToolkitError> { self.set_flag("is-important", true, v, |s| &mut s.important) }
    pub fn set_visible_horizontal(&self, v: bool) -> Result<(), ToolkitError> { self.set_flag("visible-horizontal", false, v, |s| &mut s.visible_horizontal) }
    pub fn set_visible_vertical(&self, v: bool) -> Result<(), ToolkitError> { self.set_flag("visible-vertical", false, v, |s| &mut s.visible_vertical) }

    fn change(&self, name: &'static str, content: bool, update: impl FnOnce(&mut ToolState)) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        update(&mut self.0.state.borrow_mut());
        if content {
            let label = (name == "label").then(|| self.0.state.borrow().label.clone()).flatten();
            self.0.contents_invalid.set(true);
            let acc = label.map_or(Ok(()), |l| self.update_accessible_label(&l));
            let res = if name == "is-important" { self.widget().queue_resize() } else { Ok(()) };
            self.widget().notify_property(name);
            acc?;
            res?;
        } else {
            self.refresh_contents()?;
            self.widget().notify_property(name);
        }
        Ok(())
    }

    fn update_accessible_label(&self, label: &str) -> Result<(), ToolkitError> {
        if let Some(b) = self.0.control.button() { b.widget().get_accessible()?.set_name(Some(&elide_underscores(label))); }
        Ok(())
    }

    fn set_packing_flag(&self, expand: bool, value: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let name = {
            let mut s = self.0.state.borrow_mut();
            let (name, slot) = if expand { ("expand", &mut s.expand) } else { ("homogeneous", &mut s.homogeneous) };
            if std::mem::replace(slot, value) == value { return Ok(()); }
            name
        };
        let (notified, resized) = (self.widget().child_notify(name), self.widget().queue_resize());
        notified?;
        Ok(resized?)
    }

    fn set_flag(&self, name: &'static str, content: bool, value: bool, slot: impl Fn(&mut ToolState) -> &mut bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if *slot(&mut self.0.state.borrow_mut()) == value { return Ok(()); }
        self.change(name, content, |s| *slot(s) = value)
    }

    fn create_drag_window(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let parent = w.get_parent_window()?.ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let mut events = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE);
        if self.kind() == ToolItemKind::Separator { events = events.union(GdkEventMask::POINTER_MOTION); }
        *self.0.drag_window.borrow_mut() = Some(create_widget_child_window(&w, &parent, drag_geometry(w.allocation()), events, true)?);
        Ok(())
    }

    pub fn set_tooltip_text(&self, text: Option<&str>) -> Result<(), ToolkitError> { self.widget().ensure_live()?; self.set_tooltip(text, false, false) }
    pub fn set_tooltip_markup(&self, text: Option<&str>) -> Result<(), ToolkitError> { self.widget().ensure_live()?; self.set_tooltip(text, true, false) }

    fn set_tooltip(&self, text: Option<&str>, markup: bool, arrow: bool) -> Result<(), ToolkitError> {
        let target = if arrow {
            self.0.arrow.as_ref().map(|(a, _)| a.widget().clone())
        } else if let Some(c) = &self.0.menu_content {
            Some(c.widget())
        } else {
            match self.kind() {
                ToolItemKind::Plain => self.0.state.borrow().child.as_ref().map(|(c, _)| c.widget_state()),
                ToolItemKind::Separator => None,
                _ => self.0.control.owned().map(|c| c.widget_state()),
            }
        };
        {
            let mut s = self.0.state.borrow_mut();
            *(if arrow { &mut s.arrow_tooltip } else { &mut s.tooltip }) = text.map(|t| (t.to_owned(), markup));
        }
        if let Some(t) = target {
            if markup { t.set_tooltip_markup(text)?; } else { t.set_tooltip_text(text)?; }
        }
        Ok(())
    }

    pub fn set_child(&self, child: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        if self.kind() != ToolItemKind::Plain { return Err(tool_err(ErrorKind::InvalidArgument, "wrong tool item kind")); }
        self.set_owned(child, false)
    }

    fn remove_content_widget(&self, object: &OwnedWidget) -> Result<(), ToolkitError> {
        let w = object.widget_state();
        if !w.has_container_parent() { return Ok(()); }
        if let Some(b) = self.0.control.button() {
            if b.get_child().is_some_and(|c| c.widget_state().shares_state_with(&w)) {
                drop(b.set_child(None)?);
                return Ok(());
            }
        }
        object.remove_from_parent().map_err(ToolkitError::from)
    }

    fn set_owned(&self, object: Option<OwnedWidget>, is_icon: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let plain = self.kind() == ToolItemKind::Plain;
        let prev = {
            let s = self.0.state.borrow();
            if is_icon { s.icon_widget.clone() } else if !plain { s.label_widget.clone() } else { s.child.as_ref().map(|(o, _)| o.clone()) }
        };
        let same = match (&prev, &object) {
            (None, None) => true,
            (Some(a), Some(b)) => a.widget_state().shares_state_with(&b.widget_state()),
            _ => false,
        };
        if same { return Ok(()); }
        if let Some(o) = &object { o.widget_state().ensure_live()?; }
        if let Some(p) = &prev { self.remove_content_widget(p)?; }
        let admitted = match (&object, plain) {
            (Some(o), true) => Some((o.clone(), self.0.body.pack_start(o.clone(), true, true, 0)?)),
            _ => None,
        };
        let retired = {
            let mut s = self.0.state.borrow_mut();
            if is_icon { std::mem::replace(&mut s.icon_widget, object) }
            else if !plain { std::mem::replace(&mut s.label_widget, object) }
            else { std::mem::replace(&mut s.child, admitted).map(|(o, _)| o) }
        };
        drop(retired);
        if plain {
            self.refresh_contents()?;
        } else {
            self.0.contents_invalid.set(true);
            self.widget().notify_property(if is_icon { "icon-widget" } else { "label-widget" });
        }
        Ok(())
    }

    pub fn get_proxy_menu_item(&self, id: &str) -> Option<MenuItem> {
        self.0.state.borrow().proxy.as_ref().filter(|(s, _)| s == id).map(|(_, i)| i.clone())
    }

    pub fn set_proxy_menu_item(&self, id: &str, proxy: Option<&MenuItem>) -> Result<(), ToolkitError> {
        if let Some(p) = proxy { p.widget().set_sensitive(self.widget().is_sensitive())?; }
        let (old, handler, old_check) = {
            let mut s = self.0.state.borrow_mut();
            (std::mem::replace(&mut s.proxy, proxy.map(|p| (id.to_owned(), p.clone()))), s.proxy_active_handler.take(), s.proxy_check.take())
        };
        if let (Some((_, p)), Some(h)) = (&old, handler) { p.disconnect(h); }
        drop((old, old_check));
        Ok(())
    }

    pub fn retrieve_proxy_menu_item(&self) -> Result<Option<MenuItem>, ToolkitError> {
        if !self.widget().is_destroyed() && self.0.create_proxy.emit_handled(self).is_none() {
            self.create_menu_proxy_default()?;
        }
        Ok(self.0.state.borrow().proxy.as_ref().map(|(_, i)| i.clone()))
    }

    pub(crate) fn create_menu_proxy_default(&self) -> Result<bool, ToolkitError> {
        if self.kind() == ToolItemKind::Separator {
            self.set_proxy_menu_item(TOOL_SEPARATOR_PROXY_ID, Some(&SeparatorMenuItem::new()?.menu_item()))?;
            return Ok(true);
        }
        if self.kind() == ToolItemKind::Plain { return Ok(false); }
        let button = ToolButton(self.clone());
        let (label, use_mnemonic) = button.proxy_label();
        let mut proxy_check = None;
        let (id, proxy) = if matches!(self.kind(), ToolItemKind::Toggle | ToolItemKind::Radio) {
            let check = CheckMenuItem::new_with_label(&label)?;
            check.set_draw_as_radio(self.kind() == ToolItemKind::Radio)?;
            check.set_active(self.0.control.active())?;
            let item = check.item().clone();
            proxy_check = Some(check);
            (TOGGLE_TOOL_BUTTON_PROXY_ID, item)
        } else {
            let env = ImageMenuEnvironment::new(self.0.environment.0.icon_provider.borrow().clone());
            let item = ImageMenuItem::with_environment(Some(&label), use_mnemonic, &env)?;
            if let Some(img) = button.proxy_image()? { item.set_image(Some(&img))?; }
            (TOOL_BUTTON_PROXY_ID, item.item())
        };
        proxy.set_use_underline(use_mnemonic)?;
        let weak = self.downgrade();
        let handler = proxy.connect_activate(move |_| {
            if let Some(i) = weak.upgrade().filter(|i| !i.0.proxy_sync.get()) {
                if let Some(b) = i.0.control.button() { let _ = b.clicked(); }
            }
        });
        self.set_proxy_menu_item(id, Some(&proxy))?;
        let mut s = self.0.state.borrow_mut();
        s.proxy_active_handler = Some(handler);
        s.proxy_check = proxy_check;
        Ok(true)
    }

    pub fn rebuild_menu(&self) -> Result<(), ToolkitError> {
        self.toolbar().map_or(Ok(()), |t| t.0.class.rebuild_menu(&t))
    }

    pub fn toolbar_reconfigured(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.reconfigured.emit(self);
        self.refresh_contents()?;
        Ok(self.0.body.invalidate_layout()?)
    }

    fn retire_owned(&self, id: WidgetBoxChildId) {
        let retired = {
            let mut s = self.0.state.borrow_mut();
            s.child.as_ref().is_some_and(|(_, a)| *a == id).then(|| s.child.take()).flatten()
        };
        drop(retired);
    }

    fn update_text_group(&self, group: Option<SizeGroup>, widget: Option<WidgetState>) -> Result<(), ToolkitError> {
        let desired = group.zip(widget);
        if let (Some((og, oid, ow)), Some((g, w))) = (&self.0.state.borrow().text_group, &desired) {
            if og.id() == g.id() && ow.shares_state_with(w) && og.members()?.contains(oid) { return Ok(()); }
        }
        if let Some((group, id, _)) = self.0.state.borrow_mut().text_group.take() {
            match group.remove_widget(id) {
                Ok(()) => {}
                Err(ref e) if e.has_tag("size group: not member") || e.has_tag("size group: unknown group") || e.has_tag("size group: unknown widget") => {}
                Err(e) => return Err(e),
            }
        }
        if let Some((group, widget)) = desired {
            let id = group.add_widget(&widget)?;
            self.0.state.borrow_mut().text_group = Some((group, id, widget));
        }
        Ok(())
    }

    fn notify_contents(&self, prop: &str) -> Result<(), ToolkitError> {
        if prop == "is-important" { self.0.contents_invalid.set(true); }
        if self.0.contents_invalid.get() { self.refresh_contents()?; }
        Ok(())
    }

    fn resolve_icon(&self, icon_name: Option<&str>) -> Result<Option<Image>, ToolkitError> {
        let Some(name) = icon_name else { return Ok(None); };
        let img = Image::new();
        img.set_icon_provider(self.0.environment.0.icon_provider.borrow().clone())?;
        img.set_from_icon_name(Some(name), self.get_icon_size())?;
        Ok(Some(img))
    }

    fn refresh_contents(&self) -> Result<(), ToolkitError> {
        self.0.contents_invalid.set(false);
        let orientation = self.get_orientation();
        let (important, label, underline, icon_name, icon_widget, label_widget) = {
            let s = self.0.state.borrow();
            (s.important, s.label.clone(), s.use_underline, s.icon_name.clone(), s.icon_widget.clone(), s.label_widget.clone())
        };
        if self.toolbar().is_none() { self.widget().set_child_visible(true)?; }
        if let Some(button) = self.0.control.button() {
            let resolved = if icon_widget.is_none() { self.resolve_icon(icon_name.as_deref())? } else { None };
            let text_ori = self.get_text_orientation();
            let mut style = self.get_toolbar_style();
            let mut show_icon = style != ToolbarStyle::Text;
            let mut show_label = matches!(style, ToolbarStyle::Text | ToolbarStyle::Both)
                || (style == ToolbarStyle::BothHorizontal
                    && (important || orientation == BoxOrientation::Vertical || text_ori == BoxOrientation::Vertical));
            if style != ToolbarStyle::Text && icon_widget.is_none() && icon_name.is_none() {
                (show_icon, show_label, style) = (false, true, ToolbarStyle::Text);
            }
            if style == ToolbarStyle::Text && label.is_none() && label_widget.is_none() {
                (show_icon, show_label, style) = (true, false, ToolbarStyle::Icons);
            }
            for c in [&icon_widget, &label_widget].into_iter().flatten() { self.remove_content_widget(c)?; }
            if let Some(root) = button.set_child(None)? { root.widget_state().destroy(); }
            let label = if !show_label { None }
                else if let Some(lw) = label_widget { Some(lw) }
                else {
                    let t = label.unwrap_or_default();
                    let l = Label::new(if underline { elide_underscores(&t) } else { t });
                    l.widget().set_visible(true)?;
                    Some(OwnedWidget::new(l))
                };
            let align = self.get_text_alignment();
            let mut content_ori = BoxOrientation::Horizontal;
            if let Some(lbl) = label.as_ref().and_then(|l| l.downcast_ref::<Label>()) {
                content_ori = text_ori;
                let vert = text_ori == BoxOrientation::Vertical;
                lbl.set_ellipsize(if vert { TextEllipsizeMode::None } else { self.get_ellipsize_mode() })?;
                lbl.set_angle(match (vert, self.widget().direction()) {
                    (false, _) => 0.0,
                    (true, WidgetLayoutDirection::RightToLeft) => -TOOL_VERTICAL_LABEL_ANGLE,
                    (true, _) => TOOL_VERTICAL_LABEL_ANGLE,
                });
                lbl.widget().set_alignment(layout_axis(vert), alignment_for(align, vert, false));
            }
            let gen_icon = icon_widget.is_none();
            let icon = if show_icon { icon_widget.or_else(|| resolved.map(OwnedWidget::new)) } else { None };
            if let Some(ic) = &icon {
                if let Some(img) = ic.downcast_ref::<Image>() { img.set_icon_size(self.get_icon_size())?; }
                let vert = content_ori == BoxOrientation::Vertical;
                ic.widget_state().set_alignment(layout_axis(vert), alignment_for(align, vert, true));
                if gen_icon { ic.widget_state().set_visible(true)?; }
            }
            self.update_text_group(self.get_text_size_group(), icon.as_ref().map(OwnedWidget::widget_state))?;
            let root = match style {
                ToolbarStyle::Icons => icon,
                ToolbarStyle::Text => label,
                ToolbarStyle::Both | ToolbarStyle::BothHorizontal => Some(self.pack_contents(style, content_ori, icon, label)?),
            };
            drop(button.set_child(root.as_ref())?);
            let ctx = button.widget().get_style_context()?;
            for (cls, on) in [("image-button", style != ToolbarStyle::Text), ("text-button", style != ToolbarStyle::Icons)] {
                if on { ctx.add_class(cls)?; } else { ctx.remove_class(cls); }
            }
            button.set_relief(self.get_relief_style())?;
            if let Some(c) = &self.0.menu_content { c.set_orientation(orientation)?; }
            if let Some((_, img)) = &self.0.arrow { img.set_from_icon_name(Some(arrow_icon(orientation)), IconSize::BUTTON)?; }
        }
        self.rebuild_menu()?;
        Ok(self.widget().queue_resize()?)
    }

    fn pack_contents(&self, style: ToolbarStyle, ori: BoxOrientation, icon: Option<OwnedWidget>, label: Option<OwnedWidget>) -> Result<OwnedWidget, ToolkitError> {
        let horiz = ori == BoxOrientation::Horizontal;
        let box_ori = if (style == ToolbarStyle::Both) == horiz { BoxOrientation::Vertical } else { BoxOrientation::Horizontal };
        let stacked = style == ToolbarStyle::BothHorizontal && !horiz;
        let box_w = WidgetBox::new(box_ori, 0);
        box_w.set_spacing_raw(self.icon_spacing()?);
        let has_lbl = label.is_some();
        if let Some(ic) = icon {
            if stacked { box_w.pack_end(ic, !has_lbl, true, 0)?; } else { box_w.pack_start(ic, style == ToolbarStyle::Both || !has_lbl, true, 0)?; }
        }
        if let Some(lbl) = label {
            if stacked { box_w.pack_start(lbl, true, true, 0)?; } else { box_w.pack_end(lbl, style == ToolbarStyle::BothHorizontal, true, 0)?; }
        }
        box_w.widget().set_visible(true)?;
        Ok(OwnedWidget::new(box_w))
    }

    fn icon_spacing(&self) -> Result<i32, ToolkitError> {
        match self.widget().style_get_property(TOOL_ICON_SPACING_PROPERTY)? {
            crate::style_values::StyleValue::Number(v) if v.is_finite() && v >= 0.0 && v <= f64::from(i32::MAX) && v.fract() == 0.0 => Ok(v as i32),
            _ => Err(tool_err(ErrorKind::InvalidGeometry, "invalid tool item size")),
        }
    }

    fn refresh_icon_spacing(&self) -> Result<(), ToolkitError> {
        if let Some(c) = self.0.control.button().and_then(|b| b.get_child()).as_ref().and_then(|r| r.downcast_ref::<WidgetBox>()) {
            c.set_spacing_raw(self.icon_spacing()?);
        }
        Ok(())
    }

    fn clicked_default(&self) -> Result<(), ToolkitError> {
        if let Control::Toggle(b) = &self.0.control { b.synchronize_active(!b.is_active())?; }
        self.synchronize_proxy()?;
        self.0.clicked.emit(&ToolButton(self.clone()));
        Ok(())
    }

    fn synchronize_proxy(&self) -> Result<(), ToolkitError> {
        if self.0.proxy_sync.replace(true) { return Ok(()); }
        let res = match self.0.state.borrow().proxy_check.clone() {
            Some(p) if p.get_active() != self.0.control.active() => p.set_active(self.0.control.active()),
            _ => Ok(()),
        };
        self.0.proxy_sync.set(false);
        Ok(res?)
    }

    fn active_changed(&self) -> Result<(), ToolkitError> {
        self.synchronize_proxy()?;
        self.widget().notify_property("active");
        self.0.toggled.emit(&ToggleToolButton(self.clone()));
        Ok(())
    }

    fn base_changed(&self, change: &WidgetChange) {
        if let Some(p) = self.0.state.borrow().proxy.as_ref().map(|(_, p)| p.clone()) {
            let _ = p.widget().set_sensitive(self.widget().is_sensitive());
        }
        if matches!(change, WidgetChange::Destroyed) {
            self.0.create_proxy.disconnect_all();
            self.0.reconfigured.disconnect_all();
            self.0.clicked.disconnect_all();
            self.0.toggled.disconnect_all();
            self.0.show_menu.disconnect_all();
            let tb = self.toolbar();
            self.0.state.borrow_mut().clear_bindings(true);
            if let Some(tb) = tb { tb.retire_destroyed(self); }
        }
    }

    crate::signal_methods! {
        pub connect_ret connect_create_menu_proxy(&ToolItem, bool) => [0.create_proxy];
        pub connect connect_toolbar_reconfigured(&ToolItem) => [0.reconfigured];
    }

    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.create_proxy.disconnect(h) || self.0.reconfigured.disconnect(h)
            || self.0.clicked.disconnect(h) || self.0.toggled.disconnect(h) || self.0.show_menu.disconnect(h)
    }
}

crate::define_property_enum! {
    pub enum ToolButtonProperty {
        Label => "label", UseUnderline => "use-underline", IconName => "icon-name",
        IconWidget => "icon-widget", LabelWidget => "label-widget",
    }
}

#[derive(Clone)]
pub enum ToolButtonValue { Text(Option<String>), Boolean(bool), Widget(Option<OwnedWidget>) }

macro_rules! tool_item_wrapper {
    ($($name:ident),*) => {
        $(#[derive(Clone)]
        pub struct $name(ToolItem);
        impl WidgetObject for $name {
            fn widget_state(&self) -> WidgetState { self.0.widget() }
            fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.show_all_children() }
        }
        impl $name { pub fn item(&self) -> &ToolItem { &self.0 } })*
    };
}

tool_item_wrapper!(ToolButton, ToggleToolButton, RadioToolButton, MenuToolButton, SeparatorToolItem);

impl ToolButton {
    pub fn property(&self, prop: ToolButtonProperty) -> ToolButtonValue {
        use ToolButtonProperty as P;
        match prop {
            P::Label => ToolButtonValue::Text(self.get_label()),
            P::UseUnderline => ToolButtonValue::Boolean(self.get_use_underline()),
            P::IconName => ToolButtonValue::Text(self.get_icon_name()),
            P::IconWidget => ToolButtonValue::Widget(self.get_icon_widget()),
            P::LabelWidget => ToolButtonValue::Widget(self.get_label_widget()),
        }
    }

    pub fn set_property(&self, prop: ToolButtonProperty, val: ToolButtonValue) -> Result<(), ToolkitError> {
        use ToolButtonProperty as P;
        match (prop, val) {
            (P::Label, ToolButtonValue::Text(v)) => self.set_label(v.as_deref()),
            (P::UseUnderline, ToolButtonValue::Boolean(v)) => self.set_use_underline(v),
            (P::IconName, ToolButtonValue::Text(v)) => self.set_icon_name(v.as_deref()),
            (P::IconWidget, ToolButtonValue::Widget(v)) => self.set_icon_widget(v),
            (P::LabelWidget, ToolButtonValue::Widget(v)) => self.set_label_widget(v),
            _ => Err(tool_err(ErrorKind::InvalidProperty, "wrong tool item property value")),
        }
    }

    pub fn new(env: &ToolEnvironment, icon: Option<OwnedWidget>, label: Option<&str>) -> Result<Self, ToolkitError> {
        let btn = Self(ToolItem::construct(env, ToolItemKind::Button, label)?);
        if icon.is_some() { btn.set_icon_widget(icon)?; }
        Ok(btn)
    }

    pub fn button(&self) -> Button { self.0.0.control.button().expect("tool button has concrete button") }
    pub fn get_label(&self) -> Option<String> { self.0.0.state.borrow().label.clone() }
    pub fn get_icon_name(&self) -> Option<String> { self.0.0.state.borrow().icon_name.clone() }
    pub fn get_use_underline(&self) -> bool { self.0.0.state.borrow().use_underline }
    pub fn get_icon_widget(&self) -> Option<OwnedWidget> { self.0.0.state.borrow().icon_widget.clone() }
    pub fn get_label_widget(&self) -> Option<OwnedWidget> { self.0.0.state.borrow().label_widget.clone() }
    pub fn set_label(&self, l: Option<&str>) -> Result<(), ToolkitError> { self.0.change("label", true, |s| s.label = l.map(str::to_owned)) }
    pub fn set_icon_name(&self, n: Option<&str>) -> Result<(), ToolkitError> { self.0.change("icon-name", true, |s| s.icon_name = n.map(str::to_owned)) }
    pub fn set_use_underline(&self, v: bool) -> Result<(), ToolkitError> { self.0.set_flag("use-underline", true, v, |s| &mut s.use_underline) }
    pub fn set_icon_widget(&self, o: Option<OwnedWidget>) -> Result<(), ToolkitError> { self.0.set_owned(o, true) }
    pub fn set_label_widget(&self, o: Option<OwnedWidget>) -> Result<(), ToolkitError> { self.0.set_owned(o, false) }
    pub fn clicked(&self) -> Result<(), ToolkitError> { self.0.widget().ensure_live()?; Ok(self.button().clicked()?) }
    pub fn activate(&self) -> Result<(), ToolkitError> { Ok(self.button().activate()?) }

    fn proxy_label(&self) -> (String, bool) {
        if let Some(l) = self.get_label_widget().as_ref().and_then(|w| w.downcast_ref::<Label>()) {
            return (l.label(), l.use_underline());
        }
        self.get_label().map_or_else(|| (String::new(), true), |l| (l, self.get_use_underline()))
    }

    fn proxy_image(&self) -> Result<Option<Image>, ToolkitError> {
        let iw = self.get_icon_widget();
        let Some(src) = iw.as_ref().and_then(|w| w.downcast_ref::<Image>()) else { return Ok(None); };
        let img = Image::new();
        img.set_icon_provider(src.icon_provider().or_else(|| self.0.0.environment.0.icon_provider.borrow().clone()))?;
        match src.storage_type() {
            ImageStorageType::IconName => img.set_from_icon_name(src.get_icon_name().0.as_deref(), IconSize::MENU)?,
            ImageStorageType::Gicon => img.set_from_gicon(src.get_gicon().0, IconSize::MENU)?,
            _ => return Ok(None),
        }
        Ok(Some(img))
    }

    crate::signal_methods! {
        pub connect connect_clicked(&ToolButton) => [0.0.clicked];
        pub connect_after connect_clicked_after(&ToolButton) => [0.0.clicked];
    }
}

impl ToggleToolButton {
    pub fn new(env: &ToolEnvironment) -> Result<Self, ToolkitError> { Ok(Self(ToolItem::construct(env, ToolItemKind::Toggle, None)?)) }
    pub fn tool_button(&self) -> ToolButton { ToolButton(self.0.clone()) }
    pub fn get_active(&self) -> bool { self.0.0.control.active() }
    pub fn set_active(&self, value: bool) -> Result<(), ToolkitError> {
        self.0.widget().ensure_live()?;
        if self.get_active() == value { return Ok(()); }
        self.tool_button().clicked()?;
        self.0.widget().notify_property("active");
        Ok(())
    }
    pub fn toggled(&self) -> Result<(), ToolkitError> { self.0.widget().ensure_live()?; self.0.0.toggled.emit(self); Ok(()) }
    crate::signal_methods! {
        pub connect connect_toggled(&ToggleToolButton) => [0.0.toggled];
        pub connect_after connect_toggled_after(&ToggleToolButton) => [0.0.toggled];
    }
}

impl RadioToolButton {
    pub fn new(env: &ToolEnvironment, member: Option<&Self>) -> Result<Self, ToolkitError> {
        let radio = Self(ToolItem::construct(env, ToolItemKind::Radio, None)?);
        if member.is_some() { radio.set_group(member)?; }
        Ok(radio)
    }
    pub fn new_from_widget(member: &Self) -> Result<Self, ToolkitError> { Self::new(&member.0.0.environment, Some(member)) }
    pub fn tool_button(&self) -> ToolButton { ToolButton(self.0.clone()) }
    pub fn toggle(&self) -> ToggleToolButton { ToggleToolButton(self.0.clone()) }
    fn radio(&self) -> &RadioButton { match &self.0.0.control { Control::Radio(r) => r, _ => unreachable!("radio body") } }

    pub fn get_group(&self) -> Result<Vec<RadioToolButton>, ToolkitError> {
        let mut out = Vec::new();
        for m in self.radio().members()?.iter().filter_map(|w| w.upgrade()) {
            if let Some(item) = m.widget().tool_item_owner() {
                if matches!(&item.0.control, Control::Radio(r) if r.id() == m.id()) { out.push(Self(item)); }
            }
        }
        Ok(out)
    }
    pub fn set_group(&self, member: Option<&Self>) -> Result<(), ToolkitError> { Ok(self.radio().join_group(member.map(Self::radio))?) }
    pub fn set_group_property(&self, member: Option<&Self>) -> Result<(), ToolkitError> {
        self.set_group(member)?;
        self.0.widget().notify_property("group");
        Ok(())
    }
}

impl MenuToolButton {
    pub fn new(env: &ToolEnvironment, icon: Option<OwnedWidget>, label: Option<&str>) -> Result<Self, ToolkitError> {
        let btn = Self(ToolItem::construct(env, ToolItemKind::Menu, label)?);
        if icon.is_some() { btn.tool_button().set_icon_widget(icon)?; }
        Ok(btn)
    }
    pub fn tool_button(&self) -> ToolButton { ToolButton(self.0.clone()) }
    pub fn arrow_button(&self) -> ToggleButton { self.0.0.arrow.as_ref().expect("menu arrow").0.clone() }
    pub fn get_menu(&self) -> Option<Menu> { self.0.0.state.borrow().menu.clone() }
    pub fn set_arrow_tooltip_text(&self, t: Option<&str>) -> Result<(), ToolkitError> { self.0.set_tooltip(t, false, true) }
    pub fn set_arrow_tooltip_markup(&self, t: Option<&str>) -> Result<(), ToolkitError> { self.0.set_tooltip(t, true, true) }
    pub fn arrow_tooltip(&self) -> Option<(String, bool)> { self.0.0.state.borrow().arrow_tooltip.clone() }
    pub fn connect_show_menu(&self, cb: impl Fn(&MenuToolButton) + 'static) -> HandlerId { self.0.0.show_menu.connect(cb) }

    pub fn set_menu(&self, menu: Option<&Menu>) -> Result<(), ToolkitError> {
        let current = self.get_menu();
        let same = match (&current, menu) { (None, None) => true, (Some(a), Some(b)) => a.id() == b.id(), _ => false };
        if !same {
            if let Some(old) = &current {
                if old.widget().is_visible() { old.shell().deactivate()?; }
                let (h1, h2) = { let mut s = self.0.0.state.borrow_mut(); (s.menu_handler.take(), s.menu_deactivate.take()) };
                if let Some(h) = h1 { old.widget().disconnect_changed(h); }
                if let Some(h) = h2 { old.shell().disconnect(h); }
                old.detach()?;
                self.0.0.state.borrow_mut().menu = None;
            }
            match menu {
                Some(m) => self.attach_menu(m)?,
                None => self.arrow_button().widget().set_sensitive(false)?,
            }
        }
        self.0.widget().notify_property("menu");
        Ok(())
    }

    fn attach_menu(&self, menu: &Menu) -> Result<(), ToolkitError> {
        let src = menu.id();
        let w = self.0.downgrade();
        let det: MenuDetacher = Rc::new(move |d| { if let Some(i) = w.upgrade() { MenuToolButton(i).retire_menu(d.menu); } });
        menu.attach_to_widget(&self.0.widget(), Some(det))?;
        let w = self.0.downgrade();
        let destroyed = menu.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(i) = w.upgrade() { MenuToolButton(i).retire_menu(src); } }
        })?;
        let w = self.0.downgrade();
        let deact = menu.shell().connect_deactivate(move |_| {
            if let Some(i) = w.upgrade() { let _ = MenuToolButton(i).arrow_button().set_active(false); }
        });
        {
            let mut s = self.0.0.state.borrow_mut();
            s.menu = Some(menu.clone()); s.menu_handler = Some(destroyed); s.menu_deactivate = Some(deact);
        }
        Ok(self.arrow_button().widget().set_sensitive(true)?)
    }

    fn retire_menu(&self, src: MenuId) {
        let ret = {
            let mut s = self.0.0.state.borrow_mut();
            if !s.menu.as_ref().is_some_and(|m| m.id() == src) { return; }
            (s.menu.take(), s.menu_handler.take(), s.menu_deactivate.take())
        };
        if let Some(m) = &ret.0 {
            if let Some(h) = ret.1 { m.widget().disconnect_changed(h); }
            if let Some(h) = ret.2 { m.shell().disconnect(h); }
        }
    }

    pub fn show_menu(&self) -> Result<Option<Menu>, ToolkitError> {
        self.0.widget().ensure_live()?;
        self.0.0.show_menu.emit(self);
        Ok(self.get_menu().filter(|m| !m.widget().is_destroyed()))
    }

    pub fn popup_menu_under_arrow(&self) -> Result<(), ToolkitError> {
        let Some(menu) = self.show_menu()? else { return Ok(()); };
        let anchor = if self.0.get_orientation() == BoxOrientation::Horizontal { GdkGravity::SouthWest } else { GdkGravity::NorthEast };
        menu.popup_at_widget(self.arrow_button().widget(), anchor, GdkGravity::NorthWest)
    }

    fn arrow_toggled(&self) -> Result<(), ToolkitError> {
        let Some(menu) = self.get_menu() else { return Ok(()); };
        if self.arrow_button().is_active() && !menu.widget().is_visible() {
            self.popup_menu_under_arrow()?;
            menu.shell().select_first(false)?;
        }
        Ok(())
    }
}

impl SeparatorToolItem {
    pub fn new(env: &ToolEnvironment) -> Result<Self, ToolkitError> { Ok(Self(ToolItem::construct(env, ToolItemKind::Separator, None)?)) }
    pub fn get_draw(&self) -> bool { self.0.0.state.borrow().draw }
    pub fn set_draw(&self, draw: bool) -> Result<(), ToolkitError> {
        self.0.widget().ensure_live()?;
        if std::mem::replace(&mut self.0.0.state.borrow_mut().draw, draw) == draw { return Ok(()); }
        let w = self.0.widget();
        let ctx = w.get_style_context()?;
        let styled = if draw { ctx.remove_class(SEPARATOR_INVISIBLE_STYLE_CLASS); Ok(()) } else { ctx.add_class(SEPARATOR_INVISIBLE_STYLE_CLASS) };
        let queued = w.queue_draw();
        w.notify_property("draw");
        styled?;
        Ok(queued?)
    }
}

#[derive(Clone)]
pub struct ToolbarPopupRequest { pub toolbar: Toolbar, pub x: i32, pub y: i32, pub button: i32 }

pub trait ToolbarClass {
    fn get_icon_size(&self, tb: &Toolbar) -> IconSize { tb.get_icon_size() }
    fn get_orientation(&self, tb: &Toolbar) -> BoxOrientation { tb.orientation() }
    fn get_style(&self, tb: &Toolbar) -> ToolbarStyle { tb.get_style() }
    fn get_relief_style(&self, tb: &Toolbar) -> ButtonRelief { tb.get_relief_style() }
    fn get_text_orientation(&self, _: &Toolbar) -> BoxOrientation { BoxOrientation::Horizontal }
    fn get_text_alignment(&self, _: &Toolbar) -> f32 { TOOL_TEXT_ALIGNMENT }
    fn get_ellipsize_mode(&self, _: &Toolbar) -> TextEllipsizeMode { TextEllipsizeMode::None }
    fn get_text_size_group(&self, _: &Toolbar) -> Option<SizeGroup> { None }
    fn rebuild_menu(&self, tb: &Toolbar) -> Result<(), ToolkitError> { tb.rebuild_menu_default() }
    fn orientation_changed(&self, tb: &Toolbar, o: BoxOrientation) -> Result<(), ToolkitError> { tb.orientation_default(o) }
    fn style_changed(&self, tb: &Toolbar, s: ToolbarStyle) -> Result<(), ToolkitError> { tb.style_default(s) }
    fn popup_context_menu(&self, _: &ToolbarPopupRequest) -> bool { false }
}

struct StandardToolbarClass;
impl ToolbarClass for StandardToolbarClass {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolbarItemPlacement { Unallocated, Normal, Hidden, Overflown }

struct ToolAdmission {
    item: ToolItem,
    id: WidgetBoxChildId,
    has_menu: Cell<Option<bool>>,
    placement: Rc<Cell<ToolbarItemPlacement>>,
}

struct ToolRequest { item: ToolItem, placement: Rc<Cell<ToolbarItemPlacement>>, visible: bool, req: Requisition, homogeneous: bool }

struct ToolbarRequests { entries: Vec<ToolRequest>, button_max: [i32; 2], child_max: [i32; 2], arrow: Option<Requisition> }

impl ToolbarRequests {
    fn item_size(&self, e: &ToolRequest, horiz: bool) -> i64 {
        i64::from(if e.homogeneous { self.button_max[usize::from(!horiz)] } else if horiz { e.req.width } else { e.req.height })
    }
}

struct ToolbarWidgetClass { owner: Weak<ToolbarInner>, parent: Rc<dyn WidgetClass> }

impl ToolbarWidgetClass {
    fn toolbar(&self) -> Option<Toolbar> { self.owner.upgrade().map(Toolbar) }
    fn measure(&self, w: &WidgetState, a: WidgetLayoutAxis) -> WidgetAxisSize {
        self.toolbar().and_then(|tb| tb.measure_axis(a).and_then(|c| CssBoxExtents::of(w)?.request(a, c)).ok()).unwrap_or(UNMEASURED)
    }
}

impl WidgetClass for ToolbarWidgetClass {
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        draw_css_box(&draw.widget, &draw.context, draw.widget.allocation())?;
        self.parent.draw_checked(draw)
    }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        self.parent.realize(w)?;
        let Some(tb) = self.toolbar() else { return Ok(()); };
        let parent = w.get_parent_window()?.ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let events = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE)
            .union(GdkEventMask::POINTER_MOTION).union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY);
        *tb.0.event_window.borrow_mut() = Some(create_widget_child_window(w, &parent, drag_geometry(w.allocation()), events, true)?);
        Ok(())
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { WidgetRequestMode::ConstantSize }
    fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize { self.measure(w, WidgetLayoutAxis::Horizontal) }
    fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize { self.measure(w, WidgetLayoutAxis::Vertical) }
    fn get_preferred_width_for_height(&self, w: &WidgetState, _: i32) -> WidgetAxisSize { self.measure(w, WidgetLayoutAxis::Horizontal) }
    fn get_preferred_height_for_width(&self, w: &WidgetState, _: i32) -> WidgetAxisSize { self.measure(w, WidgetLayoutAxis::Vertical) }
    fwd_box_and_child_window!(
        |s: &Self| s.toolbar().and_then(|tb| tb.0.event_window.borrow().clone()),
        |s: &Self| s.toolbar().and_then(|tb| tb.0.event_window.borrow_mut().take())
    );
    fn size_allocate(&self, w: &WidgetState, bounds: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(bounds)?;
        let owner = self.toolbar().ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        if let Some(ew) = owner.0.event_window.borrow().clone() { move_resize_child_window(&ew, bounds)?; }
        owner.allocate_layout(CssBoxExtents::of(w)?.content_box(bounds))
            .map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> { self.toolbar().map_or(Ok(false), |tb| tb.focus_default(req.direction)) }
    fn key_press_event(&self, e: &WidgetEvent) -> bool { self.toolbar().is_some_and(|tb| tb.key_action(&e.event)) || self.parent.key_press_event(e) }
    fn button_press_event(&self, e: &WidgetEvent) -> bool {
        let ctx = e.event.get_event_type() == GdkEventType::ButtonPress && e.event.get_button() == Some(TOOLBAR_CONTEXT_BUTTON);
        match self.toolbar() {
            Some(tb) if ctx => {
                let (x, y) = e.event.get_root_coords().map_or((0.0, 0.0), |p| (p.x, p.y));
                tb.popup_context_menu(x as i32, y as i32, TOOLBAR_CONTEXT_BUTTON as i32)
            }
            _ => self.parent.button_press_event(e),
        }
    }
    fn move_focus(&self, req: &WidgetFocusRequest) -> Result<(), WidgetError> { self.toolbar().map_or(Ok(()), |tb| tb.move_focus_default(req.direction)) }
    fn popup_menu(&self, _: &WidgetState) -> Result<bool, WidgetError> { Ok(self.toolbar().is_some_and(|tb| tb.popup_context_menu(-1, -1, -1))) }
}

struct ToolbarState {
    items: Vec<ToolAdmission>,
    style: ToolbarStyle,
    style_set: bool,
    icon_size: IconSize,
    icon_size_set: bool,
    show_arrow: bool,
    relief: ButtonRelief,
}

struct ToolbarInner {
    body: WidgetBox,
    environment: ToolEnvironment,
    state: RefCell<ToolbarState>,
    class: Rc<dyn ToolbarClass>,
    arrow: ToggleButton,
    arrow_image: Image,
    arrow_handlers: Cell<Option<(HandlerId, HandlerId)>>,
    menu_dirty: Cell<bool>,
    overflow_menu: RefCell<Option<(Menu, HandlerId)>>,
    popup: Signal<ToolbarPopupRequest, bool>,
    base_handler: Cell<Option<HandlerId>>,
    event_window: RefCell<Option<GdkWindow>>,
}

impl Drop for ToolbarInner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.body.widget().disconnect_changed(h); }
        if let Some((p, c)) = self.arrow_handlers.take() { self.arrow.widget().disconnect_event(p); self.arrow.disconnect_clicked(c); }
        if let Some((m, h)) = self.overflow_menu.get_mut().take() { m.shell().disconnect(h); }
        for a in &self.state.get_mut().items { a.item.0.state.borrow_mut().toolbar = Weak::new(); }
    }
}

crate::define_property_enum! {
    pub enum ToolbarProperty {
        Orientation => "orientation", ToolbarStyle => "toolbar-style",
        ShowArrow => "show-arrow", IconSize => "icon-size", IconSizeSet => "icon-size-set",
    }
}

#[derive(Clone)]
pub struct Toolbar(Rc<ToolbarInner>);

impl WidgetObject for Toolbar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        collect_show_all_children(&self.items().into_iter().map(OwnedWidget::new).collect::<Vec<_>>())
    }
}

fn arrow_icon(o: BoxOrientation) -> &'static str {
    if o == BoxOrientation::Horizontal { TOOLBAR_ARROW_ICON_HORIZONTAL } else { TOOLBAR_ARROW_ICON_VERTICAL }
}

fn is_separator_proxy(item: &MenuItem) -> bool {
    item.widget().style_class().get_type_name() == SEPARATOR_MENU_ITEM_TYPE
}

impl Toolbar {
    pub fn new(environment: &ToolEnvironment) -> Self { Self::with_class(environment, Rc::new(StandardToolbarClass)) }

    pub fn with_class(environment: &ToolEnvironment, class: Rc<dyn ToolbarClass>) -> Self {
        let toolbar = Self(Rc::new_cyclic(|weak: &Weak<ToolbarInner>| ToolbarInner {
            body: WidgetBox::with_internal_class_wrapper(BoxOrientation::Horizontal, 0, |parent| {
                Rc::new(ToolbarWidgetClass { owner: weak.clone(), parent })
            }),
            environment: environment.clone(), class,
            arrow: ToggleButton::new(""), arrow_image: Image::new(),
            arrow_handlers: Cell::new(None),
            state: RefCell::new(ToolbarState {
                items: Vec::new(), style: environment.0.default_style.get(), style_set: false,
                icon_size: environment.0.default_icon_size.get(), icon_size_set: false,
                show_arrow: true, relief: ButtonRelief::None,
            }),
            menu_dirty: Cell::new(true), overflow_menu: RefCell::new(None), popup: Signal::new(),
            base_handler: Cell::new(None), event_window: RefCell::new(None),
        }));
        toolbar.widget().set_constructed_type("GtkToolbar", "toolbar");
        toolbar.build_arrow().expect("fresh toolbar arrow");
        let w = Rc::downgrade(&toolbar.0);
        let h = toolbar.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) {
                if let Some(i) = w.upgrade() {
                    i.popup.disconnect_all();
                    for a in std::mem::take(&mut i.state.borrow_mut().items) { a.item.0.state.borrow_mut().toolbar = Weak::new(); }
                }
            }
        }).expect("fresh toolbar body");
        toolbar.0.base_handler.set(Some(h));
        toolbar
    }

    fn build_arrow(&self) -> Result<(), ToolkitError> {
        let (arrow, img) = (&self.0.arrow, &self.0.arrow_image);
        arrow.button().set_focus_on_click(false)?;
        arrow.button().set_relief(self.get_relief_style())?;
        img.set_icon_provider(self.0.environment.0.icon_provider.borrow().clone())?;
        img.set_from_icon_name(Some(arrow_icon(self.orientation())), IconSize::BUTTON)?;
        img.widget().set_visible(true)?;
        drop(arrow.button().set_child(Some(&OwnedWidget::new(img.clone())))?);
        self.0.body.pack_end(OwnedWidget::new(arrow.clone()), false, false, 0)?;
        let w = Rc::downgrade(&self.0);
        let press = arrow.widget().connect_specific_event(WidgetEventKind::ButtonPress, move |e| {
            let Some(tb) = w.upgrade().map(Toolbar) else { return false; };
            let _ = tb.show_overflow_menu();
            let _ = tb.0.arrow.set_active(true);
            e.target
        })?;
        let w = Rc::downgrade(&self.0);
        let clicked = arrow.connect_clicked(move |_| { if let Some(tb) = w.upgrade().map(Toolbar) { let _ = tb.arrow_clicked(); } })?;
        self.0.arrow_handlers.set(Some((press, clicked)));
        Ok(())
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn arrow_button(&self) -> ToggleButton { self.0.arrow.clone() }
    pub fn orientation(&self) -> BoxOrientation { self.0.body.orientation() }
    pub fn get_style(&self) -> ToolbarStyle { self.0.state.borrow().style }
    pub fn get_icon_size(&self) -> IconSize { self.0.state.borrow().icon_size }
    pub fn icon_size_set(&self) -> bool { self.0.state.borrow().icon_size_set }
    pub fn get_show_arrow(&self) -> bool { self.0.state.borrow().show_arrow }
    pub fn get_relief_style(&self) -> ButtonRelief { self.0.state.borrow().relief }
    pub fn needs_menu_rebuild(&self) -> bool { self.0.menu_dirty.get() }
    pub fn get_n_items(&self) -> usize { self.0.state.borrow().items.len() }
    pub fn get_nth_item(&self, i: usize) -> Option<ToolItem> { self.0.state.borrow().items.get(i).map(|e| e.item.clone()) }
    pub fn get_item_index(&self, item: &ToolItem) -> Option<usize> { self.0.state.borrow().items.iter().position(|e| e.item.same_item(item)) }
    pub fn items(&self) -> Vec<ToolItem> { self.0.state.borrow().items.iter().map(|e| e.item.clone()).collect() }
    pub fn overflow_menu(&self) -> Option<Menu> { self.0.overflow_menu.borrow().as_ref().map(|(m, _)| m.clone()) }
    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), ToolkitError> { Ok(self.0.body.set_direction(d)?) }
    pub fn item_placement(&self, item: &ToolItem) -> Option<ToolbarItemPlacement> {
        self.0.state.borrow().items.iter().find(|a| a.item.same_item(item)).map(|a| a.placement.get())
    }

    fn max_homogeneous_pixels(&self) -> Result<i32, ToolkitError> {
        let miss = || tool_err(ErrorKind::Unavailable, "missing tool item font metrics");
        let w = self.widget();
        let svc = w.effective_text_render_services()?.ok_or_else(miss)?;
        let fm = w.effective_font_map()?.ok_or_else(miss)?;
        w.ensure_computed_style()?;
        let ctx = w.get_style_context()?;
        let desc = ctx.get_font_for_render(ctx.get_state())?.ok_or_else(miss)?;
        let face = fm.resolve(&desc).map_err(|_| miss())?;
        let scale = f64::from(crate::text_attributes::TEXT_FONT_SCALE);
        let (size, font) = (f64::from(desc.size) / scale, face.font());
        let metrics = match svc.width_metrics.as_ref().filter(|m| std::sync::Arc::ptr_eq(&m.font, &font) && m.font_size == size) {
            Some(m) => m.metrics,
            None => crate::widget::LabelWidthMetrics::from_font(font, size, &svc.shaping, svc.missing_glyphs).map_err(|_| miss())?,
        };
        let width = metrics.approximate_character_width * scale;
        if !width.is_finite() || width < 0.0 || width > f64::from(i32::MAX) {
            return Err(tool_err(ErrorKind::InvalidGeometry, "invalid tool item size"));
        }
        let su = crate::text_attributes::TEXT_FONT_SCALE as u32;
        (width.round() as u32).checked_mul(TOOLBAR_HOMOGENEOUS_CHARACTERS)
            .and_then(|v| v.checked_add(su / 2)).map(|v| v / su)
            .filter(|v| *v <= crate::layout::MAX_PIXEL_COUNT).and_then(|v| i32::try_from(v).ok())
            .ok_or(tool_err(ErrorKind::InvalidGeometry, "invalid tool item size"))
    }

    fn max_child_expand(&self) -> Result<i64, ToolkitError> {
        match self.widget().style_get_property(TOOLBAR_MAX_CHILD_EXPAND_PROPERTY)? {
            crate::style_values::StyleValue::Number(v) if v.is_finite() && v >= 0.0 && v <= f64::from(i32::MAX) => Ok(v as i64),
            _ => Err(tool_err(ErrorKind::InvalidGeometry, "invalid tool item size")),
        }
    }

    fn contents(&self) -> Vec<(ToolItem, Rc<Cell<ToolbarItemPlacement>>)> {
        self.0.state.borrow().items.iter().map(|a| (a.item.clone(), a.placement.clone())).collect()
    }

    fn content_visible(&self, item: &ToolItem) -> bool {
        item.widget().is_visible() && match self.orientation() {
            BoxOrientation::Horizontal => item.get_visible_horizontal(),
            BoxOrientation::Vertical => item.get_visible_vertical(),
        }
    }

    fn layout_requests(&self) -> Result<ToolbarRequests, ToolkitError> {
        let horiz = self.orientation() == BoxOrientation::Horizontal;
        let style = self.get_style();
        let mut limit = None;
        let mut reqs = ToolbarRequests { entries: Vec::new(), button_max: [0; 2], child_max: [0; 2], arrow: None };
        for (item, placement) in self.contents() {
            let visible = self.content_visible(&item);
            let req = if visible { item.widget().get_requisition()? } else { Requisition::default() };
            let elig = visible && item.get_homogeneous() && item.kind() != ToolItemKind::Separator
                && !(item.get_is_important() && style == ToolbarStyle::BothHorizontal && horiz);
            let homogeneous = elig && req.width <= match limit { Some(l) => l, None => *limit.insert(self.max_homogeneous_pixels()?) };
            if visible {
                for (ax, sz) in [req.width, req.height].into_iter().enumerate() {
                    reqs.child_max[ax] = reqs.child_max[ax].max(sz);
                    if homogeneous { reqs.button_max[ax] = reqs.button_max[ax].max(sz); }
                }
            }
            reqs.entries.push(ToolRequest { item, placement, visible, req, homogeneous });
        }
        if self.get_show_arrow() {
            let a = self.0.arrow.widget().get_requisition()?;
            reqs.child_max = [reqs.child_max[0].max(a.width), reqs.child_max[1].max(a.height)];
            reqs.arrow = Some(a);
        }
        Ok(reqs)
    }

    pub fn measure_axis(&self, axis: WidgetLayoutAxis) -> Result<WidgetAxisSize, ToolkitError> {
        let reqs = self.layout_requests()?;
        let horiz = self.orientation() == BoxOrientation::Horizontal;
        let main = matches!((axis, horiz), (WidgetLayoutAxis::Horizontal, true) | (WidgetLayoutAxis::Vertical, false));
        let sz = if main {
            let front: i64 = reqs.entries.iter().filter(|e| e.visible).map(|e| reqs.item_size(e, horiz)).sum();
            reqs.arrow.map_or(front, |a| front.min(i64::from(if horiz { a.width } else { a.height })))
        } else {
            i64::from(reqs.child_max[usize::from(horiz)])
        };
        let s = i32::try_from(sz).map_err(|_| tool_err(ErrorKind::InvalidGeometry, "invalid tool item size"))?;
        Ok(WidgetAxisSize { minimum: s, natural: s })
    }

    pub fn allocate_layout(&self, bounds: GdkRectangle) -> Result<(), ToolkitError> {
        if bounds.width < 0 || bounds.height < 0 { return Err(tool_err(ErrorKind::InvalidGeometry, "invalid tool item size")); }
        let reqs = self.layout_requests()?;
        let horiz = self.orientation() == BoxOrientation::Horizontal;
        let (avail, short) = if horiz { (i64::from(bounds.width), i64::from(bounds.height)) } else { (i64::from(bounds.height), i64::from(bounds.width)) };
        let arrow_sz = reqs.arrow.map_or(0, |a| i64::from(if horiz { a.width } else { a.height }));
        let (mut needed, mut need_arrow) = (0, false);
        for e in reqs.entries.iter().filter(|e| e.visible) {
            needed += reqs.item_size(e, horiz);
            if needed > avail && !need_arrow && reqs.arrow.is_some()
                && self.has_proxy_menu_item(&e.item)? && e.item.kind() != ToolItemKind::Separator
            { need_arrow = true; }
        }
        let mut size = if need_arrow { avail - arrow_sz } else { avail };
        let mut overflowing = false;
        let mut slots = Vec::with_capacity(reqs.entries.len());
        for e in &reqs.entries {
            if !e.visible { slots.push((ToolbarItemPlacement::Hidden, 0)); continue; }
            let isz = reqs.item_size(e, horiz);
            if isz <= size && !overflowing { size -= isz; slots.push((ToolbarItemPlacement::Normal, isz)); }
            else { overflowing = true; slots.push((ToolbarItemPlacement::Overflown, isz)); }
        }
        if !overflowing {
            let max_exp = self.max_child_expand()?;
            let exp = |e: &ToolRequest, p| p == ToolbarItemPlacement::Normal && e.item.get_expand();
            let mut rem = reqs.entries.iter().zip(&slots).filter(|(e, (p, _))| exp(e, *p)).count() as i64;
            for (e, slot) in reqs.entries.iter().zip(&mut slots) {
                if exp(e, slot.0) {
                    let extra = (size / rem + i64::from(size % rem != 0)).min(max_exp);
                    slot.1 += extra; size -= extra; rem -= 1;
                }
            }
        }
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let place = |pos: i64, ext: i64, cross: i64| -> Result<GdkRectangle, ToolkitError> {
            let start = if horiz && rtl { avail - ext - pos } else { pos };
            let n = |v: i64| i32::try_from(v).map_err(|_| tool_err(ErrorKind::InvalidGeometry, "invalid tool item size"));
            Ok(if horiz { GdkRectangle { x: n(i64::from(bounds.x) + start)?, y: bounds.y, width: n(ext)?, height: n(cross)? } }
               else { GdkRectangle { x: bounds.x, y: n(i64::from(bounds.y) + start)?, width: n(cross)?, height: n(ext)? } })
        };
        let (mut pos, mut rects) = (0, Vec::with_capacity(slots.len()));
        for (p, ext) in &slots {
            if *p == ToolbarItemPlacement::Hidden { rects.push(None); } else { rects.push(Some(place(pos, *ext, short)?)); pos += ext; }
        }
        let arrow_rect = need_arrow.then(|| place(avail - arrow_sz, arrow_sz, short.max(1))).transpose()?;
        for ((e, (p, _)), rect) in reqs.entries.iter().zip(&slots).zip(rects) {
            e.placement.set(*p);
            let w = e.item.widget();
            match rect {
                Some(r) if r.width > 0 && r.height > 0 => { w.set_child_visible(*p == ToolbarItemPlacement::Normal)?; w.size_allocate(r)?; }
                _ => w.set_child_visible(false)?,
            }
        }
        if self.overflow_menu().is_some() && self.0.menu_dirty.get() { self.rebuild_overflow_menu()?; }
        let arrow = self.0.arrow.widget();
        match arrow_rect {
            Some(r) => { arrow.size_allocate(r)?; if !arrow.is_visible() { arrow.set_visible(true)?; } }
            None => {
                if arrow.is_visible() { arrow.set_visible(false)?; }
                if let Some(m) = self.overflow_menu().filter(|m| m.widget().is_visible()) { m.shell().deactivate()?; }
            }
        }
        Ok(())
    }

    pub fn set_button_relief(&self, relief: ButtonRelief) -> Result<(), ToolkitError> {
        let eff = relief.effective();
        if self.get_relief_style() == eff { return Ok(()); }
        self.0.state.borrow_mut().relief = eff;
        self.0.arrow.button().set_relief(eff)?;
        self.reconfigure()
    }

    pub(crate) fn rebuild_menu_default(&self) -> Result<(), ToolkitError> {
        self.0.menu_dirty.set(true);
        for c in &self.0.state.borrow().items { c.has_menu.set(None); }
        Ok(self.widget().queue_resize()?)
    }

    pub fn has_proxy_menu_item(&self, item: &ToolItem) -> Result<bool, ToolkitError> {
        let cached = self.0.state.borrow().items.iter().find(|c| c.item.same_item(item))
            .ok_or(tool_err(ErrorKind::NotFound, "missing tool item"))?.has_menu.get();
        if let Some(c) = cached { return Ok(c); }
        let avail = !item.widget().is_destroyed() && item.retrieve_proxy_menu_item()?.is_some();
        if let Some(c) = self.0.state.borrow().items.iter().find(|c| c.item.same_item(item)) { c.has_menu.set(Some(avail)); }
        Ok(avail)
    }

    fn ensure_overflow_menu(&self) -> Result<Menu, ToolkitError> {
        if let Some(m) = self.overflow_menu() { return Ok(m); }
        let menu = Menu::new(self.0.environment.menus())?;
        let (w, src) = (Rc::downgrade(&self.0), menu.id());
        let det: MenuDetacher = Rc::new(move |d| {
            if let Some(i) = w.upgrade().filter(|_| d.menu == src) {
                if let Some((m, h)) = i.overflow_menu.borrow_mut().take() { m.shell().disconnect(h); }
            }
        });
        menu.attach_to_widget(&self.widget(), Some(det))?;
        let w = Rc::downgrade(&self.0);
        let h = menu.shell().connect_deactivate(move |_| { if let Some(i) = w.upgrade() { let _ = i.arrow.set_active(false); } });
        *self.0.overflow_menu.borrow_mut() = Some((menu.clone(), h));
        Ok(menu)
    }

    pub fn rebuild_overflow_menu(&self) -> Result<Menu, ToolkitError> {
        let menu = self.ensure_overflow_menu()?;
        let shell = menu.shell();
        for old in shell.items() { shell.remove(&old)?; }
        for (item, placement) in self.contents() {
            if placement.get() != ToolbarItemPlacement::Overflown || item.widget().is_destroyed() { continue; }
            if let Some(proxy) = item.retrieve_proxy_menu_item()? { shell.append(&proxy)?; }
        }
        while let Some(f) = shell.items().first().filter(|i| is_separator_proxy(i)) { shell.remove(f)?; }
        while let Some(l) = shell.items().last().filter(|i| is_separator_proxy(i)) { shell.remove(l)?; }
        self.0.menu_dirty.set(false);
        Ok(menu)
    }

    pub fn show_overflow_menu(&self) -> Result<(), ToolkitError> {
        let menu = self.rebuild_overflow_menu()?;
        menu.widget().show_all()?;
        let anchor = if self.orientation() == BoxOrientation::Horizontal { GdkGravity::SouthWest } else { GdkGravity::NorthEast };
        menu.popup_at_widget(self.0.arrow.widget(), anchor, GdkGravity::NorthWest)
    }

    fn arrow_clicked(&self) -> Result<(), ToolkitError> {
        if self.0.arrow.is_active() && !self.overflow_menu().is_some_and(|m| m.widget().is_visible()) {
            self.show_overflow_menu()?;
            if let Some(m) = self.overflow_menu() { m.shell().select_first(false)?; }
        }
        Ok(())
    }

    fn place_content(&self, id: WidgetBoxChildId, before: Option<WidgetBoxChildId>) -> Result<(), ToolkitError> {
        let Some(before) = before else { return Ok(()); };
        let pos = self.0.body.snapshot().children.iter().position(|c| c.id == before)
            .ok_or(tool_err(ErrorKind::NotFound, "missing tool item"))?;
        let pos = i32::try_from(pos).map_err(|_| tool_err(ErrorKind::InvalidGeometry, "invalid tool item size"))?;
        Ok(self.0.body.reorder_child(id, pos)?)
    }

    pub fn insert(&self, item: &ToolItem, position: i32) -> Result<(), ToolkitError> {
        if item.toolbar().is_some() || item.widget().has_container_parent() {
            return Err(tool_err(ErrorKind::AlreadyAttached, "tool item already parented"));
        }
        let id = self.0.body.pack_start(OwnedWidget::new(item.clone()), false, true, 0)?;
        let count = self.get_n_items();
        let index = usize::try_from(position).map_or(count, |p| p.min(count));
        let before = self.0.state.borrow().items.get(index).map(|e| e.id);
        if let Err(err) = self.place_content(id, before) { let _ = self.0.body.remove(id); return Err(err); }
        item.0.state.borrow_mut().toolbar = Rc::downgrade(&self.0);
        self.0.state.borrow_mut().items.insert(index, ToolAdmission {
            item: item.clone(), id, has_menu: Cell::new(None), placement: Rc::new(Cell::new(ToolbarItemPlacement::Unallocated)),
        });
        item.toolbar_reconfigured()
    }

    pub fn reorder_item(&self, item: &ToolItem, position: usize) -> Result<(), ToolkitError> {
        let current = self.get_item_index(item).ok_or(tool_err(ErrorKind::NotFound, "missing tool item"))?;
        let position = position.min(self.get_n_items() - 1);
        if current == position { return Ok(()); }
        let adm = self.0.state.borrow_mut().items.remove(current);
        let id = adm.id;
        let before = self.0.state.borrow().items.get(position).map(|e| e.id);
        self.0.state.borrow_mut().items.insert(position, adm);
        match before {
            Some(b) => self.place_content(id, Some(b))?,
            None => {
                let end = i32::try_from(self.0.body.snapshot().children.len().saturating_sub(1))
                    .map_err(|_| tool_err(ErrorKind::InvalidGeometry, "invalid tool item size"))?;
                self.0.body.reorder_child(id, end)?;
            }
        }
        Ok(self.widget().queue_resize()?)
    }

    pub fn remove(&self, item: &ToolItem) -> Result<ToolItem, ToolkitError> {
        let idx = self.get_item_index(item).ok_or(tool_err(ErrorKind::NotFound, "missing tool item"))?;
        let adm = self.0.state.borrow_mut().items.remove(idx);
        adm.item.0.state.borrow_mut().toolbar = Weak::new();
        self.0.body.remove(adm.id)?;
        Ok(adm.item)
    }

    fn retire_destroyed(&self, item: &ToolItem) {
        let ret = { let mut s = self.0.state.borrow_mut(); s.items.iter().position(|e| e.item.same_item(item)).map(|i| s.items.remove(i)) };
        if let Some(a) = ret { a.item.0.state.borrow_mut().toolbar = Weak::new(); let _ = self.0.body.remove(a.id); }
    }

    fn reconfigure(&self) -> Result<(), ToolkitError> {
        for item in self.items() {
            if self.get_item_index(&item).is_some() && !item.widget().is_destroyed() { item.toolbar_reconfigured()?; }
        }
        Ok(())
    }

    pub fn set_orientation(&self, o: BoxOrientation) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let f = self.widget().freeze_notify();
        let r = self.0.class.orientation_changed(self, o);
        f.finish();
        r
    }

    pub(crate) fn orientation_default(&self, o: BoxOrientation) -> Result<(), ToolkitError> {
        if self.orientation() == o { return Ok(()); }
        self.0.body.set_orientation(o)?;
        self.0.arrow_image.set_from_icon_name(Some(arrow_icon(o)), IconSize::BUTTON)?;
        self.reconfigure()?;
        Ok(self.widget().queue_resize()?)
    }

    pub fn set_style(&self, s: ToolbarStyle) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.state.borrow_mut().style_set = true;
        self.0.class.style_changed(self, s)
    }

    pub(crate) fn style_default(&self, s: ToolbarStyle) -> Result<(), ToolkitError> {
        if self.get_style() == s { return Ok(()); }
        self.0.state.borrow_mut().style = s;
        let (re, rs) = (self.reconfigure(), self.widget().queue_resize());
        self.widget().notify_property(ToolbarProperty::ToolbarStyle.name());
        re?;
        Ok(rs?)
    }

    pub fn unset_style(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if !self.0.state.borrow().style_set { return Ok(()); }
        let s = self.0.environment.0.default_style.get();
        if s != self.get_style() { self.0.class.style_changed(self, s)?; }
        self.0.state.borrow_mut().style_set = false;
        Ok(())
    }

    pub fn set_icon_size(&self, size: IconSize) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if size == IconSize::INVALID { return Err(tool_err(ErrorKind::InvalidGeometry, "invalid tool item size")); }
        if !std::mem::replace(&mut self.0.state.borrow_mut().icon_size_set, true) {
            self.widget().notify_property(ToolbarProperty::IconSizeSet.name());
        }
        if self.get_icon_size() == size { return Ok(()); }
        self.0.state.borrow_mut().icon_size = size;
        self.widget().notify_property(ToolbarProperty::IconSize.name());
        self.reconfigure()?;
        Ok(self.widget().queue_resize()?)
    }

    pub fn unset_icon_size(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if !self.icon_size_set() { return Ok(()); }
        let size = self.0.environment.0.default_icon_size.get();
        if size != self.get_icon_size() {
            self.set_icon_size(size)?;
            self.widget().notify_property(ToolbarProperty::IconSize.name());
        }
        self.0.state.borrow_mut().icon_size_set = false;
        self.widget().notify_property(ToolbarProperty::IconSizeSet.name());
        Ok(())
    }

    pub fn set_show_arrow(&self, show: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if std::mem::replace(&mut self.0.state.borrow_mut().show_arrow, show) == show { return Ok(()); }
        let hidden = if show { Ok(()) } else { self.0.arrow.widget().set_visible(false) };
        let resized = self.widget().queue_resize();
        self.widget().notify_property(ToolbarProperty::ShowArrow.name());
        hidden?;
        Ok(resized?)
    }

    pub fn popup_context_menu(&self, x: i32, y: i32, button: i32) -> bool {
        let req = ToolbarPopupRequest { toolbar: self.clone(), x, y, button };
        self.0.popup.emit_handled(&req).is_some() || self.0.class.popup_context_menu(&req)
    }

    pub fn focus_home_or_end(&self, first: bool) -> Result<bool, ToolkitError> { self.focus_home_or_end_default(first)?; Ok(true) }

    fn children_in_focus_order(&self, dir: WidgetFocusDirection) -> Vec<WidgetState> {
        let mut ch: Vec<_> = self.contents().iter().rev().map(|(i, _)| i.widget()).collect();
        ch.insert(0, self.0.arrow.widget().clone());
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        use WidgetFocusDirection as D;
        if dir == D::TabForward || (rtl && matches!(dir, D::Up | D::Left)) || (!rtl && matches!(dir, D::Down | D::Right)) { ch.reverse(); }
        ch
    }

    fn focus_child(&self) -> Option<WidgetState> {
        let focus = self.widget().containing_window().ok().flatten()?.get_focus()?.widget_state();
        self.children_in_focus_order(WidgetFocusDirection::TabForward)
            .into_iter().find(|c| c.shares_state_with(&focus) || focus.is_ancestor(c).unwrap_or(false))
    }

    pub(crate) fn focus_home_or_end_default(&self, first: bool) -> Result<(), ToolkitError> {
        let mut dir = if first { WidgetFocusDirection::Right } else { WidgetFocusDirection::Left };
        let mut children = self.children_in_focus_order(dir);
        if self.widget().direction() == WidgetLayoutDirection::RightToLeft {
            children.reverse();
            dir = if first { WidgetFocusDirection::Left } else { WidgetFocusDirection::Right };
        }
        let focused = self.focus_child();
        for c in children {
            if focused.as_ref().is_some_and(|f| f.shares_state_with(&c)) { break; }
            if c.get_mapped() && c.child_focus(dir)? { break; }
        }
        Ok(())
    }

    pub(crate) fn focus_default(&self, dir: WidgetFocusDirection) -> Result<bool, WidgetError> {
        if self.focus_child().is_some() { return Ok(false); }
        for c in self.children_in_focus_order(dir) { if c.get_mapped() && c.child_focus(dir)? { return Ok(true); } }
        Ok(false)
    }

    fn key_action(&self, event: &GdkEvent) -> bool {
        let Some(key) = event.get_keyval() else { return false; };
        let mods = event.get_state().unwrap_or(0) & !TOOLBAR_LOCK_MASK;
        let named = |ns: &[&str]| ns.iter().any(|n| key == crate::keysym::keyval_from_name(n));
        use WidgetFocusDirection as D;
        let dir = if mods == 0 && named(&["Left", "KP_Left"]) { Some(D::Left) }
            else if mods == 0 && named(&["Right", "KP_Right"]) { Some(D::Right) }
            else if mods == 0 && named(&["Up", "KP_Up"]) { Some(D::Up) }
            else if mods == 0 && named(&["Down", "KP_Down"]) { Some(D::Down) }
            else if mods == TOOLBAR_CONTROL_MASK && named(&["Tab", "KP_Tab"]) { Some(D::TabForward) }
            else if mods == TOOLBAR_CONTROL_MASK | TOOLBAR_SHIFT_MASK && named(&["Tab", "KP_Tab", "ISO_Left_Tab"]) { Some(D::TabBackward) }
            else { None };
        if let Some(d) = dir { let _ = self.widget().move_focus(d); return true; }
        if mods != 0 { false }
        else if named(&["Home", "KP_Home"]) { self.focus_home_or_end(true).unwrap_or(false) }
        else if named(&["End", "KP_End"]) { self.focus_home_or_end(false).unwrap_or(false) }
        else { false }
    }

    pub(crate) fn move_focus_default(&self, dir: WidgetFocusDirection) -> Result<(), WidgetError> {
        let focused = self.focus_child();
        if let Some(f) = &focused { if f.child_focus(dir)? { return Ok(()); } }
        let mut try_next = false;
        for c in self.children_in_focus_order(dir) {
            if try_next && c.get_mapped() && c.child_focus(dir)? { break; }
            if focused.as_ref().is_some_and(|f| f.shares_state_with(&c)) { try_next = true; }
        }
        Ok(())
    }

    crate::signal_methods! { pub connect_ret connect_popup_context_menu(&ToolbarPopupRequest, bool) => [0.popup]; }
    pub fn disconnect(&self, h: HandlerId) -> bool { self.0.popup.disconnect(h) }
}

fn elide_underscores(value: &str) -> String {
    let (src, mut out, mut prev_us, mut i) = (value.as_bytes(), Vec::with_capacity(value.len()), false, 0);
    while i < src.len() {
        let b = src[i];
        if !prev_us && b == b'_' { prev_us = true; }
        else {
            prev_us = false;
            if i >= 2 && src[i - 2] == b'(' && src[i - 1] == b'_' && b != b'_' && src.get(i + 1) == Some(&b')') {
                out.pop(); i += 1;
            } else { out.push(b); }
        }
        i += 1;
    }
    if prev_us { out.push(b'_'); }
    String::from_utf8(out).expect("ASCII mnemonic elision preserves UTF-8")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ToolDragTarget { pub mime_type: &'static str, pub same_application: bool, pub info: u32 }
