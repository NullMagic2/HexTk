//! Module: hex_toolkit::menu
//! Purpose: Own menu items, shell selection, submenus, native popups, and menu bars.
//! Architecture: CheckButton/Button bodies share widget parent claims, vector paint and callbacks;
//! shells retain items, attachments retain Menus, reverse links are weak. A Menu owns its popup
//! toplevel; MenuNativePopup binds it (or a caller Window) and owns grab-transfer windows and
//! timers. Bound shells track ApplicationMenu levels incrementally like GtkMenuTracker.

use crate::accelerator::{AcceleratorGroup, AcceleratorLabel, AcceleratorMap, AcceleratorPolicy};
use crate::check_button::CheckButton;
use crate::css::{CssComputedStyle, CssInsets, CssNode, CssSiblingPosition};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_device::{GdkDevice, GdkDeviceWindow, GdkInputSource, GdkSeat, GdkSeatCapabilities};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventType};
use crate::gdk_window::{GdkAnchorHints, GdkGravity, GdkWindow, GdkWindowTypeHint};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::vector_path::FlattenOptions;
use crate::widget::{
    Button, WeakWidgetState, WidgetChange, WidgetDrawContext, WidgetError,
    WidgetFocusDirection, WidgetState, WidgetStateFlags,
};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::widget_path::WidgetPathState;
use crate::window::{WeakWindow, Window};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fmt;
use std::ops::Deref;
use std::rc::{Rc, Weak};

const MENU_GRAB_TRANSFER_ORIGIN: i16 = -100;
const MENU_GRAB_TRANSFER_EXTENT: u16 = 10;
const MENU_NATIVE_GRAB_CAPABILITIES: GdkSeatCapabilities = GdkSeatCapabilities::POINTER
    .union(GdkSeatCapabilities::TABLET_STYLUS)
    .union(GdkSeatCapabilities::KEYBOARD);
pub(crate) const MENU_HORIZONTAL_OFFSET_PROPERTY: &str = "horizontal-offset";
pub(crate) const MENU_VERTICAL_OFFSET_PROPERTY: &str = "vertical-offset";
pub(crate) const DEFAULT_MENU_HORIZONTAL_OFFSET: i32 = -2;
pub(crate) const DEFAULT_MENU_VERTICAL_OFFSET: i32 = 0;
pub const DEFAULT_MENU_SUBMENU_OVERLAP: i32 = 6;
const DEFAULT_MENU_ARROW_SIZE: i32 = 12;
pub(crate) const MENU_ITEM_TOGGLE_SPACING_PROPERTY: &str = "toggle-spacing";
pub(crate) const DEFAULT_MENU_ITEM_TOGGLE_SPACING: i32 = 10;
pub(crate) const MENU_ITEM_HORIZONTAL_PADDING_PROPERTY: &str = "horizontal-padding";
pub(crate) const DEFAULT_MENU_ITEM_HORIZONTAL_PADDING: i32 = 0;
const MENU_INDICATOR_DEFAULT_SIZE: u32 = crate::check_button::DEFAULT_CHECK_INDICATOR_SIZE;
const MENU_SHELL_RELEASE_GUARD_MILLISECONDS: u32 = 500;
const MENU_SUBMENU_POPDOWN_DELAY: std::time::Duration = std::time::Duration::from_millis(1_000);
const MENU_SUBMENU_STEER_WINDOW: std::time::Duration = std::time::Duration::from_millis(350);
const MENU_PLACEMENT_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

fn menu_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Menu, kind, msg)
}
fn stale_err() -> ToolkitError { menu_err(ErrorKind::Stale, "menu: stale operation") }
fn foreign_err() -> ToolkitError { menu_err(ErrorKind::ForeignChild, "menu: foreign child") }
fn prop_err() -> ToolkitError { menu_err(ErrorKind::InvalidProperty, "menu: invalid property") }
fn toggle_err() -> ToolkitError { menu_err(ErrorKind::InvalidGeometry, "menu: invalid toggle size") }

#[derive(Clone, Copy, Default)]
struct MenuPointerState {
    button: u32,
    activation_time: u32,
    activated_submenu: bool,
}

#[derive(Clone, Copy)]
struct MenuSubmenuSteer {
    origin: [f64; 2],
    last_x: f64,
    edge_x: f64,
    edge_y0: f64,
    edge_y1: f64,
    opening_right: bool,
    until: std::time::Instant,
}

impl MenuSubmenuSteer {
    fn contains_advancing(&mut self, x: f64, y: f64, now: std::time::Instant) -> bool {
        if now > self.until { return false; }
        let dx_total = self.edge_x - self.origin[0];
        if dx_total.abs() < 1.0 { return false; }
        let advancing = if self.opening_right { x >= self.last_x - 1.0 } else { x <= self.last_x + 1.0 };
        if !advancing { return false; }
        let t = ((x - self.origin[0]) / dx_total).clamp(0.0, 1.0);
        let lo = self.origin[1] + (self.edge_y0 - self.origin[1]) * t - 4.0;
        let hi = self.origin[1] + (self.edge_y1 - self.origin[1]) * t + 4.0;
        if y >= lo && y <= hi {
            self.last_x = x;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Default)]
struct MenuPopupInput {
    current_kind: Option<GdkEventType>,
    button: u32,
    activation_time: u32,
    device: Option<GdkDevice>,
    current_device: Option<GdkDevice>,
    current_source_device: Option<GdkDevice>,
    touch_first_checked: Cell<bool>,
    keyboard_mode_initialized: Cell<bool>,
    runtime: Option<crate::context::WeakEventRuntime>,
    prefer_bound_default: bool,
}

#[derive(Default)]
struct MenuArrowState {
    reserve: Cell<bool>,
    submenu: Cell<bool>,
    in_bar: Cell<bool>,
    indicator_direction: Cell<Option<WidgetLayoutDirection>>,
    gadget: Cell<Option<Option<GdkRectangle>>>,
    indicator: Cell<Option<GdkRectangle>>,
}

impl MenuArrowState {
    fn update(&self) {
        let req = self.reserve.get() || self.submenu.get() && !self.in_bar.get();
        match (req, self.gadget.get()) {
            (true, None) => self.gadget.set(Some(None)),
            (false, Some(_)) => self.gadget.set(None),
            _ => {}
        }
    }
}

#[derive(Clone)]
pub(crate) struct MenuItemWidgetTag {
    item: WeakMenuItem,
    arrow: Rc<MenuArrowState>,
}

impl MenuItemWidgetTag {
    pub(crate) fn owner(&self) -> Option<MenuItem> { self.item.upgrade() }
    pub(crate) fn parent_changed(&self, in_bar: bool) { self.arrow.in_bar.set(in_bar); self.arrow.update(); }
    pub(crate) fn direction_changed(&self, dir: WidgetLayoutDirection) { self.arrow.indicator_direction.set(Some(dir)); }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum MenuItemCssTarget { Owner, Child, Image, Arrow, Indicator }

struct MenuIndicatorNode {
    name: &'static str,
    classes: &'static [&'static str],
    bits: u32,
    radio: bool,
    checked: bool,
    inconsistent: bool,
}

struct MenuIndicatorCapture {
    style: crate::style_context::StyleCapture,
    radio: bool,
    checked: bool,
    inconsistent: bool,
}

impl MenuIndicatorCapture {
    fn size(&self) -> Result<[i32; 2], ToolkitError> {
        let style = self.style.computed();
        let insets = crate::css_paint::css_gadget_insets(style.clone()).map_err(menu_native_error)?;
        let content = |m: u32| if m > 0 { m } else { MENU_INDICATOR_DEFAULT_SIZE };
        let ext = |v: i64| i32::try_from(v.max(0)).map_err(|_| toggle_err());
        Ok([ext(i64::from(content(style.minimum_width)) + insets.horizontal())?, ext(i64::from(content(style.minimum_height)) + insets.vertical())?])
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct MenuItemCssObservation {
    pub(crate) position: Option<CssSiblingPosition>,
    pub(crate) nodes: Vec<CssNode>,
    has_child: bool,
}

impl MenuItem {
    pub(crate) fn css_child_observation(&self, child: &WidgetState) -> Result<MenuItemCssObservation, ToolkitError> {
        if self.button().get_child().is_some_and(|o| o.widget_state().shares_state_with(child)) {
            return self.css_observation(MenuItemCssTarget::Child);
        }
        if self.auxiliary_image().is_some_and(|img| img.shares_state_with(child)) {
            return self.css_observation(MenuItemCssTarget::Image);
        }
        Err(foreign_err())
    }

    fn auxiliary_image(&self) -> Option<WidgetState> {
        self.button().image_widget().map(|i| i.widget_state()).filter(|i| {
            i.container_parent().is_some_and(|p| p.shares_state_with(&self.widget()))
        })
    }

    fn css_observation(&self, target: MenuItemCssTarget) -> Result<MenuItemCssObservation, ToolkitError> {
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let child = self.button().get_child().map(|c| c.widget_state());
        let child_node = child.as_ref().filter(|c| c.is_visible() || target == MenuItemCssTarget::Child).map(WidgetState::css_sibling_node).transpose()?;
        let mut image_node = self.auxiliary_image().filter(|i| i.is_visible() || target == MenuItemCssTarget::Image).map(|i| i.css_sibling_node()).transpose()?;
        let bits = self.widget().get_state_flags().bits();
        let node = |name, classes: &[&str], bits| {
            let flags = WidgetPathState::from_bits(bits).map_err(menu_native_error)?;
            CssNode::new(name, None, classes, flags.css_state()).map_err(menu_native_error)
        };
        let mut arrow_node = self.0.arrow.gadget.get().map(|_| node("arrow", &[if rtl { "left" } else { "right" }], bits)).transpose()?;
        let ind_dir = self.0.arrow.indicator_direction.get();
        let mut ind_node = self.indicator_node().map(|i| node(i.name, i.classes, i.bits)).transpose()?;
        let (mut nodes, mut position) = (Vec::new(), None);
        let mut push = |kind: MenuItemCssTarget, n: Option<CssNode>| {
            if let Some(n) = n {
                if kind == target { position = Some(nodes.len()); }
                nodes.push(n);
            }
        };
        if rtl { push(MenuItemCssTarget::Arrow, arrow_node.take()); }
        if ind_dir != Some(WidgetLayoutDirection::RightToLeft) { push(MenuItemCssTarget::Indicator, ind_node.take()); }
        if !rtl { push(MenuItemCssTarget::Image, image_node.take()); }
        push(MenuItemCssTarget::Child, child_node);
        push(MenuItemCssTarget::Image, image_node);
        push(MenuItemCssTarget::Indicator, ind_node);
        push(MenuItemCssTarget::Arrow, arrow_node);
        let position = position.map(|i| CssSiblingPosition::new(i as u32, nodes.len() as u32).map_err(menu_native_error)).transpose()?;
        if target != MenuItemCssTarget::Owner && position.is_none() { return Err(foreign_err()); }
        Ok(MenuItemCssObservation { position, nodes, has_child: child.is_some() })
    }

    fn indicator_node(&self) -> Option<MenuIndicatorNode> {
        if self.kind() == MenuItemKind::Plain { return None; }
        let checked = self.0.body.is_active();
        let inconsistent = self.0.body.presentation().inconsistent;
        let mut bits = self.widget().get_state_flags().bits();
        if checked { bits |= WidgetPathState::CHECKED.bits(); }
        if inconsistent { bits |= WidgetPathState::INCONSISTENT.bits(); }
        let classes: &'static [&'static str] = match self.0.arrow.indicator_direction.get() {
            Some(WidgetLayoutDirection::LeftToRight) => &["left"],
            Some(WidgetLayoutDirection::RightToLeft) => &["right"],
            None => &[],
        };
        let radio = self.0.state.borrow().draw_as_radio;
        Some(MenuIndicatorNode { name: if radio { "radio" } else { "check" }, classes, bits, radio, checked, inconsistent })
    }

    fn indicator_capture(&self) -> Result<Option<MenuIndicatorCapture>, ToolkitError> {
        let Some(ind) = self.indicator_node() else { return Ok(None); };
        let css = self.css_observation(MenuItemCssTarget::Indicator)?;
        let pos = css.position.ok_or_else(stale_err)?;
        let flags = WidgetPathState::from_bits(ind.bits).map_err(menu_native_error)?;
        let style = self.widget().get_style_context().map_err(menu_native_error)?
            .capture()
            .and_then(|c| c.child(ind.name, ind.classes, flags))
            .and_then(|c| c.with_siblings(&css.nodes, pos, flags))
            .map_err(menu_native_error)?;
        Ok(Some(MenuIndicatorCapture { style, radio: ind.radio, checked: ind.checked, inconsistent: ind.inconsistent }))
    }

    fn toggle_spacing(&self) -> Result<i32, ToolkitError> { style_integer(&self.widget(), MENU_ITEM_TOGGLE_SPACING_PROPERTY) }
    fn indicator_toggle_request(&self) -> Result<i32, ToolkitError> {
        let Some(ind) = self.indicator_capture()? else { return Ok(0); };
        Ok(ind.size()?[0].saturating_add(self.toggle_spacing()?))
    }

    fn image_toggle_request(&self) -> Result<i32, ToolkitError> {
        let Some(img) = self.visible_image() else { return Ok(0); };
        let (min, _) = img.get_preferred_size().map_err(menu_native_error)?;
        let ext = if MenuItemLayoutCapture::pack_of(self).horizontal() { min.width } else { min.height };
        Ok(if ext > 0 { ext.saturating_add(self.toggle_spacing()?) } else { 0 })
    }

    fn visible_image(&self) -> Option<WidgetState> {
        self.button().image_widget().map(|i| i.widget_state()).filter(WidgetState::is_visible)
    }

    fn record_class_error(&self, error: ToolkitError) { self.0.class_error.set(Some(error)); }

    pub(crate) fn mnemonic_activate_class(&self, group_cycling: bool) -> Result<bool, WidgetError> {
        let parent = self.parent_shell();
        if let Some(p) = &parent { p.set_keyboard_mode(true); }
        let res = match parent.filter(|p| group_cycling && p.is_active()) {
            Some(p) => p.select_item(self),
            None => self.activate_item(),
        };
        match res {
            Ok(()) => Ok(true),
            Err(ref e) if e.is(ErrorKind::Destroyed) => Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")),
            Err(e) => { self.record_class_error(e); Ok(true) }
        }
    }
}

fn style_integer(widget: &WidgetState, name: &str) -> Result<i32, ToolkitError> {
    let crate::style_values::StyleValue::Number(v) = widget.style_get_property(name).map_err(menu_native_error)? else {
        return Err(menu_native_error(ToolkitError::message(ErrorDomain::Style, ErrorKind::InvalidArgument, format!("style value: type mismatch: {:?}", name.to_owned()))));
    };
    if !v.is_finite() || v.fract() != 0.0 || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v) {
        return Err(menu_native_error(ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidArgument, "style value: invalid number")));
    }
    Ok(v as i32)
}

pub(crate) struct MenuItemLayoutCapture {
    item: WeakMenuItem,
    direction: WidgetLayoutDirection,
    pack: MenuPackDirection,
    toggle: i32,
    draw_arrow: bool,
    css: MenuItemCssObservation,
    arrow: Option<crate::style_context::StyleCapture>,
    arrow_clip: Cell<Option<GdkRectangle>>,
    padding: crate::widget_paint::WidgetPaintPadding,
    insets: CssInsets,
    indicator: Option<MenuIndicatorCapture>,
    indicator_clip: Cell<Option<GdkRectangle>>,
    image: Option<WidgetState>,
}

pub(crate) struct MenuItemContentGeometry {
    pub(crate) child: GdkRectangle,
    arrow: Option<GdkRectangle>,
}

impl MenuItemLayoutCapture {
    fn pack_of(item: &MenuItem) -> MenuPackDirection {
        item.parent_shell()
            .and_then(|p| p.as_menu_bar())
            .map_or(MenuPackDirection::LeftToRight, |b| b.get_child_pack_direction())
    }

    pub(crate) fn capture(item: &MenuItem) -> Result<Self, ToolkitError> {
        let direction = item.widget().direction();
        let owns_submenu = item.get_submenu().is_some() && !item.0.arrow.in_bar.get();
        let draw_arrow = owns_submenu && !item.submenu_is_mapped();
        let has_arrow = owns_submenu || item.get_reserve_indicator();
        let css = item.css_observation(if has_arrow { MenuItemCssTarget::Arrow } else { MenuItemCssTarget::Owner })?;
        let ctx = item.widget().get_style_context().map_err(menu_native_error)?;
        let arrow = if has_arrow {
            let flags = WidgetPathState::from_bits(item.widget().get_state_flags().bits()).map_err(menu_native_error)?;
            let cls = if direction == WidgetLayoutDirection::RightToLeft { "left" } else { "right" };
            let pos = css.position.ok_or_else(stale_err)?;
            Some(ctx.capture().and_then(|c| c.child("arrow", &[cls], flags)).and_then(|c| c.with_siblings(&css.nodes, pos, flags)).map_err(menu_native_error)?)
        } else { None };
        let root = ctx.capture().map_err(menu_native_error)?.computed();
        let insets = crate::css_paint::css_gadget_insets(root.clone()).map_err(menu_native_error)?;
        let image = item.visible_image().filter(|_| item.0.class.places_image_in_toggle_area());
        Ok(Self {
            item: item.downgrade(), direction, pack: Self::pack_of(item), toggle: item.0.state.borrow().toggle_size,
            draw_arrow, css, arrow, arrow_clip: Cell::new(None), padding: root.padding, insets,
            indicator: item.indicator_capture()?, indicator_clip: Cell::new(None), image,
        })
    }

    fn arrow_size(&self) -> Result<[i32; 2], ToolkitError> {
        let Some(arrow) = self.arrow.as_ref() else { return Ok([0, 0]); };
        let s = arrow.computed();
        let ins = crate::css_paint::css_gadget_insets(s.clone()).map_err(menu_native_error)?;
        let w = if s.minimum_width > 0 { i64::from(s.minimum_width) } else { i64::from(DEFAULT_MENU_ARROW_SIZE) };
        let h = if s.minimum_height > 0 { i64::from(s.minimum_height) } else { i64::from(DEFAULT_MENU_ARROW_SIZE) };
        Ok([(w + ins.horizontal()).max(0) as i32, (h + ins.vertical()).max(0) as i32])
    }

    pub(crate) fn child_constraint(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<i32, ToolkitError> {
        Ok(if axis == WidgetLayoutAxis::Vertical && for_size >= 0 { for_size.saturating_sub(self.arrow_size()?[0]).max(0) } else { -1 })
    }

    pub fn measure(&self, axis: WidgetLayoutAxis, child: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        let [w, h] = self.arrow_size()?;
        let combine = |v: i32| if axis == WidgetLayoutAxis::Horizontal { v + w } else { v.max(h) };
        let mut size = WidgetAxisSize { minimum: combine(child.minimum), natural: combine(child.natural) };
        let across = if self.pack.horizontal() { WidgetLayoutAxis::Vertical } else { WidgetLayoutAxis::Horizontal };
        if let (Some(img), true) = (&self.image, axis == across) {
            let ext = img.preferred_axis(axis, -1).map_err(menu_native_error)?.minimum;
            let box_ext = if axis == WidgetLayoutAxis::Vertical { self.insets.vertical() } else { self.insets.horizontal() };
            let c = ext.saturating_sub(i32::try_from(box_ext).unwrap_or(i32::MAX));
            size.minimum = size.minimum.max(c);
            size.natural = size.natural.max(c);
        }
        Ok(size)
    }

    pub(crate) fn geometry(&self, mut content: GdkRectangle) -> Result<MenuItemContentGeometry, ToolkitError> {
        let ltr = self.direction == WidgetLayoutDirection::LeftToRight;
        if self.toggle < 0 { return Err(toggle_err()); }
        if self.pack.horizontal() {
            if ltr == (self.pack != MenuPackDirection::RightToLeft) { content.x += self.toggle; }
            content.width -= self.toggle;
        } else {
            if ltr == (self.pack != MenuPackDirection::BottomToTop) { content.y += self.toggle; }
            content.height -= self.toggle;
        }
        let arrow = if self.arrow.is_some() {
            let [width, height] = self.arrow_size()?;
            let x = if ltr { content.x + content.width - width } else { let left = content.x; content.x += width; left };
            let y = content.y + (content.height - height) / 2;
            content.width -= width;
            Some(GdkRectangle { x, y, width, height })
        } else { None };
        content.width = content.width.max(1);
        Ok(MenuItemContentGeometry { child: content, arrow })
    }

    pub(crate) fn allocate_arrow(&self, geometry: &MenuItemContentGeometry) -> Result<(), ToolkitError> {
        let (Some(alloc), Some(arrow)) = (geometry.arrow, self.arrow.as_ref()) else { return Ok(()); };
        let item = self.item.upgrade().ok_or_else(stale_err)?;
        if item.0.arrow.gadget.get().is_some() { item.0.arrow.gadget.set(Some(Some(alloc))); }
        let s = arrow.computed();
        let content = crate::css_paint::css_gadget_content(s.clone(), alloc).map_err(menu_native_error)?;
        let icon = crate::css_paint::css_icon_clip(s.clone(), content).map_err(menu_native_error)?;
        let clip = crate::css_paint::css_gadget_clip(s, alloc, Some(content.union(&icon).map_err(menu_native_error)?)).map_err(menu_native_error)?;
        self.arrow_clip.set(Some(clip));
        Ok(())
    }

    pub(crate) fn allocate_toggle(&self, origin: GdkRectangle, content: GdkRectangle) -> Result<(), ToolkitError> {
        let item = self.item.upgrade().ok_or_else(stale_err)?;
        let ltr = self.direction == WidgetLayoutDirection::LeftToRight;
        if let Some(ind) = &self.indicator {
            let [width, height] = ind.size()?;
            // Align with image items. The gap belongs on the caption side of the slot.
            let inset = (self.toggle - item.toggle_spacing()? - width).max(0) / 2;
            let x = if ltr { content.x + inset } else { content.x + content.width - width - inset };
            let alloc = GdkRectangle { x, y: content.y + (content.height - height) / 2, width, height };
            item.0.arrow.indicator.set(Some(alloc));
            let s = ind.style.computed();
            let inner = crate::css_paint::css_gadget_content(s.clone(), alloc).map_err(menu_native_error)?;
            let icon = crate::css_paint::css_icon_clip(s.clone(), inner).map_err(menu_native_error)?;
            self.indicator_clip.set(Some(crate::css_paint::css_gadget_clip(s, alloc, Some(icon)).map_err(menu_native_error)?));
        }
        let Some(image) = &self.image else { return Ok(()); };
        let spacing = item.toggle_spacing()?;
        let (min, _) = image.get_preferred_size().map_err(menu_native_error)?;
        let pad = |v: u32| i32::try_from(v).map_err(|_| toggle_err());
        let (l, t, r, b) = (pad(self.padding.left)?, pad(self.padding.top)?, pad(self.padding.right)?, pad(self.padding.bottom)?);
        let (x, y) = if self.pack.horizontal() {
            let c = (self.toggle - spacing - min.width) / 2;
            let x = if ltr == (self.pack == MenuPackDirection::LeftToRight) { l + c } else { origin.width - r - self.toggle + spacing + c };
            (x, (origin.height - min.height) / 2)
        } else {
            let c = (self.toggle - spacing - min.height) / 2;
            let y = if ltr == (self.pack == MenuPackDirection::TopToBottom) { t + c } else { origin.height - b - self.toggle + spacing + c };
            ((origin.width - min.width) / 2, y)
        };
        image.size_allocate(GdkRectangle { x: origin.x + x.max(0), y: origin.y + y.max(0), width: min.width, height: min.height }).map_err(menu_native_error)
    }

    pub(crate) fn root_insets(&self, style: CssComputedStyle) -> Result<CssInsets, ToolkitError> {
        crate::css_paint::css_gadget_insets(style).map_err(menu_native_error)
    }

    pub(crate) fn allocation_clip(&self, style: CssComputedStyle, alloc: GdkRectangle, child: Option<GdkRectangle>) -> Result<GdkRectangle, ToolkitError> {
        let content = if self.css.has_child {
            let empty = GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
            Some(child.unwrap_or(empty).union(&self.arrow_clip.get().unwrap_or(empty)).map_err(menu_native_error)?)
        } else { None };
        let clip = crate::css_paint::css_gadget_clip(style, alloc, content).map_err(menu_native_error)?;
        match self.indicator_clip.get() { Some(i) => clip.union(&i).map_err(menu_native_error), None => Ok(clip) }
    }

    pub(crate) fn draw(&self, context: &WidgetDrawContext, origin: GdkRectangle) -> Result<(), ToolkitError> {
        let item = self.item.upgrade().ok_or_else(stale_err)?;
        if let (true, Some(arrow)) = (self.draw_arrow, self.arrow.as_ref()) {
            let alloc = item.0.arrow.gadget.get().ok_or_else(stale_err)?.unwrap_or(origin);
            let style = arrow.computed();
            if let Some(c) = menu_draw_gadget_box(context, alloc, style.clone())? {
                if matches!(style.icon_source, Some(crate::css::CssIconSource::Image(_))) {
                    let p = menu_icon_request(context, c).paint(arrow).map_err(menu_native_error)?;
                    context.paint_vector_paints(&p.clipped_fills).map_err(menu_native_error)?;
                } else {
                    paint_submenu_arrow_triangle(context, c, self.direction == WidgetLayoutDirection::RightToLeft, style.color)?;
                }
            }
        }
        if let (Some(ind), Some(alloc)) = (&self.indicator, item.0.arrow.indicator.get()) {
            if let Some(c) = menu_draw_gadget_box(context, alloc, ind.style.computed())? {
                let p = menu_icon_request(context, c).paint_toggle_indicator(&ind.style, ind.radio, ind.checked, ind.inconsistent).map_err(menu_native_error)?;
                context.paint_vector_paints(&p.clipped_fills).map_err(menu_native_error)?;
            }
        }
        if let Some(img) = &self.image { img.draw(context).map_err(menu_native_error)?; }
        Ok(())
    }
}

fn menu_draw_gadget_box(context: &WidgetDrawContext, alloc: GdkRectangle, style: CssComputedStyle) -> Result<Option<GdkRectangle>, ToolkitError> {
    let m = style.margin;
    let (w, h) = (alloc.width - m.left - m.right, alloc.height - m.top - m.bottom);
    if w <= 0 || h <= 0 { return Ok(None); }
    let frame = PixelRect::new(i64::from(alloc.x) + i64::from(m.left), i64::from(alloc.y) + i64::from(m.top), w as u32, h as u32).map_err(menu_native_error)?;
    match menu_draw_solid_frame(context, frame, style.clone()) {
        Ok(()) => {}
        Err(ref e) if e.has_tag("menu: unsupported popup style") => {}
        Err(e) => return Err(e),
    }
    let c = crate::css_paint::css_gadget_content(style, alloc).map_err(menu_native_error)?;
    Ok((c.width > 0 && c.height > 0).then_some(c))
}

fn menu_icon_request(context: &WidgetDrawContext, c: GdkRectangle) -> crate::css_paint::CssIconPaintRequest {
    crate::css_paint::CssIconPaintRequest {
        bounds: crate::geometry::LogicalRect { x: f64::from(c.x), y: f64::from(c.y), width: f64::from(c.width), height: f64::from(c.height) },
        clip: None,
        device_scale: context.device_scale(),
        flatten: FlattenOptions::default(),
        image_resources: None,
        image_decode_options: crate::png::PngDecodeOptions { unmarked_profile: Some(crate::color::RgbProfile::Srgb), ..Default::default() },
    }
}

fn paint_submenu_arrow_triangle(
    context: &WidgetDrawContext,
    bounds: GdkRectangle,
    left: bool,
    color: crate::color::ProfiledColor,
) -> Result<(), ToolkitError> {
    if bounds.width <= 0 || bounds.height <= 0 || color.alpha() <= 0.0 { return Ok(()); }
    let cx = f64::from(bounds.x) + f64::from(bounds.width) * 0.5;
    let cy = f64::from(bounds.y) + f64::from(bounds.height) * 0.5;
    let side = f64::from(bounds.width.min(bounds.height)).clamp(6.0, 14.0);
    let half_w = (side * 0.25).clamp(2.25, 3.5);
    let half_h = (side * 0.38).clamp(3.5, 5.0);
    let pts = if left {
        [[cx + half_w, cy - half_h], [cx - half_w, cy], [cx + half_w, cy + half_h]]
    } else {
        [[cx - half_w, cy - half_h], [cx + half_w, cy], [cx - half_w, cy + half_h]]
    };
    let mut b = crate::vector_path::PathBuilder::new();
    b.push(crate::vector_path::PathCommand::Move(crate::vector_path::PathPoint::new(pts[0][0], pts[0][1])?))?;
    b.push(crate::vector_path::PathCommand::Line(crate::vector_path::PathPoint::new(pts[1][0], pts[1][1])?))?;
    b.push(crate::vector_path::PathCommand::Line(crate::vector_path::PathPoint::new(pts[2][0], pts[2][1])?))?;
    b.push(crate::vector_path::PathCommand::Close)?;
    let path = std::sync::Arc::new(b.snapshot().flatten(FlattenOptions::default())?);
    let fill = crate::vector_render::VectorClippedPaintFill {
        fill: crate::vector_render::VectorPaintFill {
            path,
            rule: crate::vector_path::PathFillRule::NonZero,
            paint: crate::vector_render::VectorPaint::Solid(color),
        },
        clip: None,
    };
    context.paint_vector_paints(&[fill]).map_err(menu_native_error)
}

/// A shared foreign failure; equality compares identity rather than native error values.
#[derive(Clone, Debug)]
pub struct MenuErrorCause(Rc<dyn std::error::Error>);
impl MenuErrorCause {
    pub fn new(error: impl std::error::Error + 'static) -> Self { Self(Rc::new(error)) }
    pub fn error(&self) -> &(dyn std::error::Error + 'static) { &*self.0 }
}
impl PartialEq for MenuErrorCause { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for MenuErrorCause {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuItemId(OwnerId);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuShellId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuItemKind { Plain, Check, Radio }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuItemProperty {
    Label, UseUnderline, RightJustified, ReserveIndicator, Submenu,
    AccelPath, Active, Inconsistent, DrawAsRadio, Group,
}

pub trait MenuItemClass {
    fn parent_changed(&self, _item: &MenuItem) -> Result<(), ToolkitError> { Ok(()) }
    fn activate(&self, item: &MenuItem) -> Result<(), ToolkitError> { item.activate_default() }
    fn activate_item(&self, item: &MenuItem) -> Result<(), ToolkitError> { item.activate_item_default() }
    fn select(&self, item: &MenuItem) -> Result<(), ToolkitError> { item.select_default() }
    fn deselect(&self, item: &MenuItem) -> Result<(), ToolkitError> { item.set_selected_raw(false) }
    fn get_label(&self, item: &MenuItem) -> Result<Option<String>, ToolkitError> {
        item.ensure_label()?;
        Ok(item.caption_label().map(|l| l.label()))
    }
    fn set_label(&self, item: &MenuItem, label: &str) -> Result<(), ToolkitError> { item.set_label_default(label) }
    fn toggle_size_request(&self, item: &MenuItem, _initial: i32) -> i32 {
        item.indicator_toggle_request().unwrap_or_else(|e| { item.record_class_error(e); 0 })
    }
    fn toggle_size_allocate(&self, item: &MenuItem, size: i32) -> Result<(), ToolkitError> {
        item.0.state.borrow_mut().toggle_size = size;
        Ok(())
    }
    fn toggled(&self, _item: &CheckMenuItem) {}
    fn places_image_in_toggle_area(&self) -> bool { false }
    fn hide_on_activate(&self) -> bool { true }
    fn group_changed(&self, _item: &RadioMenuItem) {}
}

struct StandardMenuItemClass;
impl MenuItemClass for StandardMenuItemClass {}

struct ItemState {
    selected: bool,
    right_justified: bool,
    draw_as_radio: bool,
    toggle_size: i32,
    submenu: Option<Menu>,
    shell: Weak<ShellInner>,
    accel_path: Option<String>,
    radio_group: Option<Rc<RefCell<Vec<Weak<ItemInner>>>>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum MenuSubmenuDirection { Left, Right }
impl MenuSubmenuDirection {
    fn flipped(self) -> Self { match self { Self::Left => Self::Right, Self::Right => Self::Left } }
}

struct MenuSubmenuDirectionBinding(WeakMenu, HandlerId);
impl Drop for MenuSubmenuDirectionBinding {
    fn drop(&mut self) { if let Some(m) = self.0.upgrade() { m.disconnect_popped_up(self.1); } }
}

#[doc(hidden)]
pub struct ItemInner {
    id: MenuItemId,
    kind: MenuItemKind,
    body: CheckButton,
    separator: Option<crate::separator::Separator>,
    labeled_separator: Cell<bool>,
    class: Rc<dyn MenuItemClass>,
    state: RefCell<ItemState>,
    arrow: Rc<MenuArrowState>,
    activated: Signal<MenuItem>,
    activate_item: Signal<MenuItem>,
    selected: Signal<MenuItem>,
    deselected: Signal<MenuItem>,
    toggled: Signal<CheckMenuItem>,
    click_handler: Cell<Option<HandlerId>>,
    base_handler: Cell<Option<HandlerId>>,
    class_error: Cell<Option<ToolkitError>>,
    model_kind: Cell<Option<MenuItemKind>>,
    named_presentation: RefCell<Option<Rc<MenuNamedPresentation>>>,
    submenu_timer: RefCell<Option<crate::context::RuntimeTimer>>,
    submenu_placement: Cell<MenuSubmenuPlacement>,
    submenu_direction: Cell<MenuSubmenuDirection>,
    submenu_direction_binding: RefCell<Option<MenuSubmenuDirectionBinding>>,
}

impl Drop for ItemInner {
    fn drop(&mut self) {
        self.body.widget().destroy();
        if let Some(h) = self.click_handler.take() { self.body.button().disconnect_clicked(h); }
        if let Some(h) = self.base_handler.take() { self.body.widget().disconnect_changed(h); }
        let s = self.state.get_mut();
        if let Some(g) = s.radio_group.take() { retire_menu_radio(&g, self.id); }
        if let Some(sub) = s.submenu.take() { sub.widget().destroy(); sub.detach_from_item(self.id); }
    }
}

#[derive(Clone)]
pub struct MenuItem(Rc<ItemInner>);
crate::impl_rc_handle!(MenuItem => ItemInner);
pub type WeakMenuItem = crate::handle::WeakHandle<MenuItem>;

impl fmt::Debug for MenuItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MenuItem").field("id", &self.id()).field("kind", &self.kind()).finish()
    }
}

impl WidgetObject for MenuItem {
    fn activation_signal(&self) -> Option<&'static str> { Some("activate") }
    fn emit_activation(&self) -> Option<crate::widget_object::WidgetActivationReceipt> {
        Some(crate::widget_object::WidgetActivationReceipt::new(self.activate()))
    }
    fn connect_action_activation(
        &self,
        callback: crate::widget_object::WidgetActivationObserver,
    ) -> Result<Option<crate::widget_object::WidgetActivationConnection>, ToolkitError> {
        let src = self.clone();
        let h = self.connect_activate(move |_| callback());
        Ok(Some(crate::widget_object::WidgetActivationConnection::new(self.widget(), move || { src.disconnect(h); })))
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.button().owned_image_children()) }
}

macro_rules! impl_item_wrapper_widget_object {
    ($ty:ty, $field:tt) => {
        impl WidgetObject for $ty {
            fn connect_action_activation(
                &self,
                cb: crate::widget_object::WidgetActivationObserver,
            ) -> Result<Option<crate::widget_object::WidgetActivationConnection>, ToolkitError> {
                WidgetObject::connect_action_activation(&self.$field, cb)
            }
            fn widget_state(&self) -> WidgetState { self.$field.widget() }
            fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.$field.show_all_children() }
        }
    };
}

impl MenuItem {
    pub fn new() -> Result<Self, ToolkitError> { Self::with_class(None, false, Rc::new(StandardMenuItemClass)) }
    pub fn new_with_label(label: &str) -> Result<Self, ToolkitError> { Self::with_class(Some(label), false, Rc::new(StandardMenuItemClass)) }
    pub fn new_with_mnemonic(label: &str) -> Result<Self, ToolkitError> { Self::with_class(Some(label), true, Rc::new(StandardMenuItemClass)) }
    pub fn with_class(label: Option<&str>, underline: bool, class: Rc<dyn MenuItemClass>) -> Result<Self, ToolkitError> {
        Self::construct_with_separator(label, underline, MenuItemKind::Plain, class, None)
    }

    fn construct_with_separator(
        label: Option<&str>,
        underline: bool,
        kind: MenuItemKind,
        class: Rc<dyn MenuItemClass>,
        separator: Option<crate::separator::Separator>,
    ) -> Result<Self, ToolkitError> {
        if let Some(l) = label { menu_text(l)?; }
        let text = label.unwrap_or_default();
        let body = match &separator {
            Some(sep) => CheckButton::with_widget(text, sep.widget()),
            None => CheckButton::new(text),
        };
        let widget = body.widget();
        if separator.is_some() {
            widget.set_constructed_type("GtkSeparatorMenuItem", "separator");
        } else {
            let ty = match kind { MenuItemKind::Plain => "GtkMenuItem", MenuItemKind::Check => "GtkCheckMenuItem", MenuItemKind::Radio => "GtkRadioMenuItem" };
            widget.set_constructed_type(ty, "menuitem");
        }
        body.button().set_class(None)?;
        body.button().set_builtin_input_enabled(false);
        widget.set_can_focus(false)?;
        let events = widget.get_events().union(GdkEventMask::POINTER_MOTION);
        widget.set_events(events).map_err(menu_native_error)?;
        widget.set_button_action_routing(false);
        body.button().set_use_underline(underline)?;
        if label.is_none() { body.button().clear_caption()?; }
        body.set_draw_indicator(kind != MenuItemKind::Plain)?;
        if separator.is_some() { body.button().disable_content()?; }
        let rtl = widget.direction() == WidgetLayoutDirection::RightToLeft;
        let item = Self(Rc::new(ItemInner {
            id: MenuItemId(OwnerId::new()), kind, body, separator, labeled_separator: Cell::new(false), class,
            state: RefCell::new(ItemState {
                selected: false, right_justified: false, draw_as_radio: kind == MenuItemKind::Radio,
                toggle_size: 0, submenu: None, shell: Weak::new(), accel_path: None, radio_group: None,
            }),
            arrow: Rc::default(), activated: Signal::new(), activate_item: Signal::new(),
            selected: Signal::new(), deselected: Signal::new(), toggled: Signal::new(),
            click_handler: Cell::new(None), base_handler: Cell::new(None), class_error: Cell::new(None),
            model_kind: Cell::new(None), named_presentation: RefCell::new(None),
            submenu_timer: RefCell::new(None), submenu_placement: Cell::new(MenuSubmenuPlacement::TopBottom),
            submenu_direction: Cell::new(if rtl { MenuSubmenuDirection::Left } else { MenuSubmenuDirection::Right }),
            submenu_direction_binding: RefCell::new(None),
        }));
        item.widget().tag_menu_item(MenuItemWidgetTag { item: item.downgrade(), arrow: item.0.arrow.clone() });
        let w0 = item.downgrade();
        item.widget().set_owned_body_capture(move || w0.upgrade().map(OwnedWidget::new))?;
        let ctrl = crate::event_controller::EventController::with_class_mask(
            &item.widget(), Rc::new(MenuItemCrossingController(item.downgrade())),
            GdkEventMask::ENTER_NOTIFY.union(GdkEventMask::LEAVE_NOTIFY),
        ).map_err(menu_native_error)?;
        ctrl.set_propagation_phase(crate::event_controller::PropagationPhase::Bubble).map_err(menu_native_error)?;
        ctrl.run_as_class_handler(crate::event_controller::ClassHandlerSlot::BeforeChainUp);
        if item.0.separator.is_none() { item.button().use_accelerator_caption()?; }
        let w1 = item.downgrade();
        item.0.click_handler.set(Some(item.button().connect_clicked(move |_| {
            if let Some(it) = w1.upgrade() { if let Err(e) = it.activate() { it.0.class_error.set(Some(e)); } }
        })?));
        let w2 = item.downgrade();
        item.0.base_handler.set(Some(item.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(it) = w2.upgrade() { it.retire_base(); } }
        })?));
        if kind == MenuItemKind::Plain {
            item.widget().install_action_presentation(None)?;
        } else {
            let (r, w) = (item.downgrade(), item.downgrade());
            let stale = || ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale");
            item.widget().install_action_presentation(Some(Rc::new(crate::action::WidgetActionPresentation::toggle(
                move || r.upgrade().map(|i| i.0.body.is_active()).ok_or_else(stale),
                move |active| CheckMenuItem(w.upgrade().ok_or_else(stale)?).set_active(active)
                    .map_err(|e| ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("widget action sync: source: {:?}", Some(Box::new(e))))),
            ))))?;
        }
        Ok(item)
    }

    fn retire_base(&self) {
        self.clear_submenu_direction_binding();
        self.cancel_submenu_popup();
        self.0.named_presentation.borrow_mut().take();
        let (group, submenu) = {
            let mut s = self.0.state.borrow_mut();
            s.selected = false;
            let old_group = s.radio_group.take();
            if old_group.is_some() { s.radio_group = Some(Rc::new(RefCell::new(Vec::new()))); }
            (old_group, s.submenu.take())
        };
        if let Some(group) = group {
            let live = group.borrow().iter().filter(|m| m.strong_count() != 0).count();
            retire_menu_radio(&group, self.id());
            if live > 1 { RadioMenuItem(self.clone()).emit_group_changed(); }
        }
        if let Some(sub) = submenu { sub.widget().destroy(); sub.detach_from_item(self.id()); }
        self.0.activated.disconnect_all();
        self.0.activate_item.disconnect_all();
        self.0.selected.disconnect_all();
        self.0.deselected.disconnect_all();
        self.0.toggled.disconnect_all();
    }

    pub fn id(&self) -> MenuItemId { self.0.id }
    pub fn is_separator_item(&self) -> bool { self.0.separator.is_some() || self.0.labeled_separator.get() }
    pub fn kind(&self) -> MenuItemKind { self.0.model_kind.get().unwrap_or(self.0.kind) }
    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn button(&self) -> Button { self.0.body.button() }
    pub fn downgrade(&self) -> WeakMenuItem { crate::handle::RcHandle::downgrade(self) }
    fn live(&self) -> Result<(), ToolkitError> { Ok(self.widget().ensure_live()?) }

    pub fn get_label(&self) -> Result<Option<String>, ToolkitError> { self.0.class.get_label(self) }
    pub fn set_label(&self, label: &str) -> Result<(), ToolkitError> { self.live()?; self.0.class.set_label(self, label) }

    fn caption_label(&self) -> Option<crate::widget::Label> {
        self.button().caption_label().or_else(|| {
            let child = self.button().get_child()?;
            child.downcast_ref::<crate::widget::Label>().cloned()
                .or_else(|| child.downcast_ref::<AcceleratorLabel>().map(AcceleratorLabel::label))
        })
    }

    fn ensure_label(&self) -> Result<(), ToolkitError> {
        if self.button().get_child().is_none() && self.0.separator.is_none() { self.button().set_label("")?; }
        Ok(())
    }

    fn set_label_default(&self, label: &str) -> Result<(), ToolkitError> {
        menu_text(label)?;
        self.ensure_label()?;
        if let Some(lw) = self.caption_label() {
            lw.set_label(label)?;
            self.widget().notify_property("label");
        }
        Ok(())
    }

    pub fn get_use_underline(&self) -> Result<bool, ToolkitError> {
        self.ensure_label()?;
        Ok(self.caption_label().is_some_and(|l| l.use_underline()))
    }

    pub fn set_use_underline(&self, underline: bool) -> Result<(), ToolkitError> {
        self.live()?;
        self.ensure_label()?;
        if let Some(l) = self.caption_label() {
            if l.use_underline() != underline {
                l.set_use_underline(underline)?;
                self.widget().notify_property("use-underline");
            }
        }
        Ok(())
    }

    pub fn get_right_justified(&self) -> bool { self.0.state.borrow().right_justified }
    pub fn set_right_justified(&self, justified: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if std::mem::replace(&mut self.0.state.borrow_mut().right_justified, justified) != justified {
            self.widget().queue_resize()?;
            self.widget().notify_property("right-justified");
        }
        Ok(())
    }

    pub fn get_reserve_indicator(&self) -> bool { self.0.arrow.reserve.get() }
    pub fn set_reserve_indicator(&self, reserve: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.arrow.reserve.replace(reserve) != reserve {
            self.0.arrow.update();
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    pub fn get_submenu(&self) -> Option<Menu> { self.0.state.borrow().submenu.clone() }
    pub fn set_submenu(&self, menu: Option<&Menu>) -> Result<(), ToolkitError> {
        self.live()?;
        let previous = self.get_submenu();
        if previous.as_ref().map(Menu::id) == menu.map(Menu::id) { return Ok(()); }
        if let Some(m) = menu {
            if m.contains_item(self.id())? { return Err(menu_err(ErrorKind::Cycle, "menu: cycle")); }
            m.can_attach(&self.widget())?;
        }
        self.clear_submenu_direction_binding();
        if let Some(prev) = previous.as_ref() { prev.detach()?; }
        self.0.state.borrow_mut().submenu = menu.cloned();
        self.0.arrow.submenu.set(menu.is_some());
        if let Some(m) = menu {
            if let Err(err) = m.attach_item(self) {
                let mut s = self.0.state.borrow_mut();
                if s.submenu.as_ref().is_some_and(|c| c.id() == m.id()) && !m.attached_item().is_some_and(|i| i.id() == self.id()) {
                    s.submenu = None;
                    self.0.arrow.submenu.set(false);
                }
                return Err(err);
            }
        }
        self.0.arrow.update();
        if self.widget().has_container_parent() { self.widget().queue_resize()?; }
        if let Some(parent) = self.parent_shell() { parent.refresh_slider(); }
        self.widget().notify_property("submenu");
        Ok(())
    }

    pub fn get_accel_path(&self) -> Option<String> { self.0.state.borrow().accel_path.clone() }
    pub fn set_accel_path(&self, path: Option<&str>) -> Result<(), ToolkitError> {
        self.live()?;
        if let Some(p) = path { menu_path(p)?; }
        self.0.state.borrow_mut().accel_path = path.map(str::to_owned);
        let shell = self.parent_shell();
        let map = shell.as_ref().map(|s| s.0.environment.accelerator_map()).unwrap_or_else(|| AcceleratorMap::new(AcceleratorPolicy::default()));
        self.install_accelerator_path(&map, None, None)?;
        if let Some(group) = shell.and_then(|s| s.as_menu()).and_then(|m| m.get_accel_group()) {
            self.refresh_accel_path(&map, None, Some(&group), false)?;
        }
        Ok(())
    }

    fn install_accelerator_path(&self, map: &AcceleratorMap, path: Option<&str>, group: Option<&AcceleratorGroup>) -> Result<(), ToolkitError> {
        let weak = self.downgrade();
        let cb: Rc<crate::widget::WidgetAccelPathCallback> = Rc::new(move |phase| {
            let Some(item) = weak.upgrade() else { return Ok(false); };
            if matches!(phase, crate::widget::WidgetAccelPathPhase::Query) { return item.can_activate_menu_accelerator(); }
            match item.activate() { Ok(()) => Ok(true), Err(e) => { item.0.class_error.set(Some(e)); Ok(false) } }
        });
        self.widget().set_accel_path_for_action(map, path, group, Some(cb)).map_err(|_| menu_err(ErrorKind::InvalidArgument, "menu: accelerator"))
    }

    fn can_activate_menu_accelerator(&self) -> Result<bool, WidgetError> {
        if !self.widget().is_effectively_sensitive() || !self.widget().is_visible() { return Ok(false); }
        let Some(shell) = self.parent_shell() else { return Ok(false); };
        match shell.as_menu() {
            Some(m) => match m.get_attach_widget() { Some(a) => a.can_activate_accel("activate"), None => Ok(m.widget().is_effectively_sensitive()) },
            None => shell.widget().can_activate_accel("activate"),
        }
    }

    fn refresh_accel_path(&self, map: &AcceleratorMap, prefix: Option<&str>, group: Option<&AcceleratorGroup>, group_changed: bool) -> Result<(), ToolkitError> {
        if group.is_none() { return self.install_accelerator_path(map, None, None); }
        if let Some(active) = self.widget().get_accel_path() {
            if group_changed { self.install_accelerator_path(map, Some(&active), group)?; }
            return Ok(());
        }
        let mut path = self.get_accel_path();
        if let (None, Some(prefix)) = (&path, prefix) {
            if let Some(postfix) = self.accelerator_label_text()? {
                let generated = format!("{prefix}/{postfix}");
                menu_path(&generated)?;
                self.0.state.borrow_mut().accel_path = Some(generated.clone());
                path = Some(generated);
            }
        }
        if let Some(p) = path { self.install_accelerator_path(map, Some(&p), group)?; }
        Ok(())
    }

    fn accelerator_label_text(&self) -> Result<Option<String>, ToolkitError> {
        let mut pending: Vec<_> = self.button().get_child().into_iter().collect();
        while let Some(body) = pending.pop() {
            let text = body.downcast_ref::<crate::widget::Label>().map(crate::widget::Label::text)
                .or_else(|| body.downcast_ref::<AcceleratorLabel>().map(|l| l.label().text()));
            if let Some(t) = text { if !t.is_empty() { return Ok(Some(t)); } }
            else { pending.extend(body.children().map_err(menu_native_error)?.into_iter().rev()); }
        }
        Ok(None)
    }

    pub fn parent_shell(&self) -> Option<MenuShell> { self.0.state.borrow().shell.upgrade().and_then(MenuShell::from_inner) }
    pub fn is_selected(&self) -> bool { self.0.state.borrow().selected }
    pub(crate) fn submenu_is_mapped(&self) -> bool {
        self.get_submenu().is_some_and(|s| s.widget().is_visible() && s.widget().get_mapped())
    }
    pub fn is_selectable(&self) -> bool {
        !self.is_separator_item() && (self.kind() != MenuItemKind::Plain || self.button().get_child().is_some())
            && !(self.get_submenu().is_some() && self.parent_shell().is_some_and(|s| s.slider().is_some()) && !sliding::has_menu(self))
            && self.widget().is_visible() && self.widget().is_child_visible()
            && self.widget().is_effectively_sensitive() && !self.widget().is_destroyed()
    }

    pub fn select(&self) -> Result<(), ToolkitError> { self.live()?; self.0.class.select(self)?; self.0.selected.emit(self); Ok(()) }
    pub fn deselect(&self) -> Result<(), ToolkitError> { self.live()?; self.0.class.deselect(self)?; self.0.deselected.emit(self); Ok(()) }

    fn set_selected_raw(&self, selected: bool) -> Result<(), ToolkitError> {
        self.0.state.borrow_mut().selected = selected;
        if let Some(slider) = self.parent_shell().and_then(|p| p.slider()) {
            slider.highlight(selected.then_some(self.id()))?;
        }
        let flags = WidgetStateFlags::from_bits(WidgetStateFlags::PRELIGHT.bits() | WidgetStateFlags::SELECTED.bits())
            .unwrap_or(WidgetStateFlags::PRELIGHT);
        if selected { self.widget().set_state_flags(flags, false)?; }
        else { self.popdown_submenu()?; self.widget().unset_state_flags(flags)?; }
        self.widget().queue_draw()?;
        Ok(())
    }

    fn select_default(&self) -> Result<(), ToolkitError> {
        self.set_selected_raw(true)?;
        if let Some(sub) = self.get_submenu() {
            let touch = self.widget().current_event_runtime()?.as_ref()
                .and_then(crate::context::EventRuntime::get_current_event)
                .and_then(|e| e.get_source_device())
                .is_some_and(|d| d.get_source() == GdkInputSource::Touchscreen);
            if !touch && !sub.widget().get_mapped() { self.popup_submenu(true)?; }
        }
        Ok(())
    }

    fn cancel_submenu_popup(&self) -> bool { self.0.submenu_timer.borrow_mut().take().is_some() }

    fn popup_submenu(&self, with_delay: bool) -> Result<(), ToolkitError> {
        let had_timer = self.cancel_submenu_popup();
        let delay = if with_delay && !had_timer {
            self.parent_shell().map_or(DEFAULT_MENU_POPUP_DELAY_MILLISECONDS, |p| p.get_popup_delay())
        } else { 0 };
        if delay == 0 { return self.popup_submenu_now(false, None); }
        let runtime = self.widget().timer_event_runtime()?;
        let service = runtime.as_ref().and_then(crate::context::EventRuntime::timing_service).and_then(|t| t.upgrade())
            .ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing popup timing"))?;
        let trigger = runtime.as_ref().and_then(crate::context::EventRuntime::get_current_event);
        let weak = self.downgrade();
        let timer = service.timeout(u64::from(delay), move || {
            let Some(item) = weak.upgrade() else { return; };
            item.0.submenu_timer.borrow_mut().take();
            if let Err(e) = item.popup_submenu_after_delay(trigger.as_ref()) { item.0.class_error.set(Some(e)); }
        }).map_err(menu_native_error)?;
        *self.0.submenu_timer.borrow_mut() = Some(timer);
        Ok(())
    }

    fn popup_submenu_after_delay(&self, trigger: Option<&GdkEvent>) -> Result<(), ToolkitError> {
        if !self.parent_shell().is_some_and(|p| p.is_active()) { return Ok(()); }
        self.popup_submenu_now(true, trigger)?;
        let kbd = trigger.is_some_and(|e| !matches!(e.get_event_type(), GdkEventType::ButtonPress | GdkEventType::EnterNotify));
        if let (true, Some(sub)) = (kbd, self.get_submenu()) { sub.shell().set_entry_policy(true); }
        Ok(())
    }

    fn inherited_submenu_direction(&self) -> Option<MenuSubmenuDirection> {
        let owner = self.parent_shell()?.as_menu()?.popup_parent_item()?;
        (!owner.widget().is_destroyed()).then(|| owner.0.submenu_direction.get())
    }
    fn clear_submenu_direction_binding(&self) { self.0.submenu_direction_binding.borrow_mut().take(); }

    fn bind_submenu_direction(&self, submenu: &Menu) {
        self.clear_submenu_direction_binding();
        let weak = self.downgrade();
        let h = submenu.connect_popped_up(move |ev| {
            let Some(item) = weak.upgrade() else { return; };
            if item.widget().is_destroyed() || item.get_submenu().as_ref().map(Menu::id) != Some(ev.menu.id()) { return; }
            let inherited = item.inherited_submenu_direction();
            let mut dir = inherited.unwrap_or(item.0.submenu_direction.get());
            if inherited.is_none() { item.clear_submenu_direction_binding(); }
            if ev.geometry.flipped_x { dir = dir.flipped(); }
            item.0.submenu_direction.set(dir);
        });
        *self.0.submenu_direction_binding.borrow_mut() = Some(MenuSubmenuDirectionBinding(submenu.downgrade(), h));
    }

    fn popup_submenu_now(&self, remember_time: bool, trigger: Option<&GdkEvent>) -> Result<(), ToolkitError> {
        let (Some(sub), Some(parent)) = (self.get_submenu(), self.parent_shell()) else { return Ok(self.widget().queue_draw()?); };
        if sub.widget().is_effectively_sensitive() {
            sub.shell().set_take_focus(parent.get_take_focus())?;
            sub.0.state.borrow_mut().exact_popup_time = remember_time.then(std::time::Instant::now);
            let vertical = self.0.submenu_placement.get() == MenuSubmenuPlacement::TopBottom;
            let dir = self.inherited_submenu_direction().unwrap_or(self.0.submenu_direction.get());
            if vertical { self.clear_submenu_direction_binding(); } else { self.bind_submenu_direction(&sub); }
            let flip = if vertical { GdkAnchorHints::FLIP_Y } else { GdkAnchorHints::FLIP_X };
            sub.set_property(MenuProperty::AnchorHints, MenuPropertyValue::AnchorHints(flip.union(GdkAnchorHints::SLIDE).union(GdkAnchorHints::RESIZE)))?;
            if vertical {
                let hint = if parent.as_menu_bar().is_some() { GdkWindowTypeHint::DropdownMenu } else { GdkWindowTypeHint::PopupMenu };
                sub.set_property(MenuProperty::MenuTypeHint, MenuPropertyValue::TypeHint(hint))?;
                sub.set_property(MenuProperty::RectAnchorDx, MenuPropertyValue::Integer(0))?;
                sub.set_property(MenuProperty::RectAnchorDy, MenuPropertyValue::Integer(0))?;
            } else {
                let computed = |w: WidgetState| -> Result<CssComputedStyle, ToolkitError> {
                    Ok(w.get_style_context().map_err(menu_native_error)?.capture().map_err(menu_native_error)?.computed())
                };
                let (ps, is) = (computed(parent.widget())?, computed(self.widget())?);
                let (p_left, _, p_right, _) = menu_frame_insets(&parent.widget(), &ps);
                let (h, v) = (sub.submenu_offset(MENU_HORIZONTAL_OFFSET_PROPERTY)?, sub.submenu_offset(MENU_VERTICAL_OFFSET_PROPERTY)?);
                let desired_overlap = if h == DEFAULT_MENU_HORIZONTAL_OFFSET {
                    DEFAULT_MENU_SUBMENU_OVERLAP
                } else {
                    (-h).max(0)
                };
                let (side_inset, item_side_pad) = match dir {
                    MenuSubmenuDirection::Right => (p_right, is.padding.right as i32),
                    MenuSubmenuDirection::Left => (p_left, is.padding.left as i32),
                };
                // Limit overlap to the parent's outer margin + half item padding so trailing shortcuts stay clear,
                // while keeping frames in contact without doubled borders when space is tight.
                let max_overlap = (side_inset + (item_side_pad / 2).min(2)).max(1);
                let overlap = desired_overlap.clamp(1.min(side_inset.max(1)), max_overlap);
                let x = match dir {
                    MenuSubmenuDirection::Right => p_right - overlap,
                    MenuSubmenuDirection::Left => -(p_left - overlap),
                };
                let item_h = {
                    let a = self.widget().allocation().height;
                    if a > 0 { a } else { self.widget().preferred_axis(WidgetLayoutAxis::Vertical, -1).map_or(32, |s| s.natural.max(1)) }
                };
                let (sub_top_inset, first_center) = sub.first_selectable_row_center_offset()?;
                let dy = (item_h / 2) - (sub_top_inset + first_center) + v;
                sub.set_property(MenuProperty::RectAnchorDy, MenuPropertyValue::Integer(dy))?;
                sub.set_property(MenuProperty::RectAnchorDx, MenuPropertyValue::Integer(x))?;
            }
            let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
            let left = !vertical && dir == MenuSubmenuDirection::Left;
            let (widget_anchor, menu_anchor) = if vertical {
                let trailing = parent.slider().is_some() && parent.items().iter().rev()
                    .find(|i| i.widget().is_visible()).is_some_and(|i| i.id() == self.id());
                if rtl != trailing { (GdkGravity::SouthEast, GdkGravity::NorthEast) } else { (GdkGravity::SouthWest, GdkGravity::NorthWest) }
            } else if left {
                (GdkGravity::NorthWest, GdkGravity::NorthEast)
            } else {
                (GdkGravity::NorthEast, GdkGravity::NorthWest)
            };
            sub.popup_at_widget_with_event(&self.widget(), widget_anchor, menu_anchor, trigger)?;
        }
        self.widget().queue_draw()?;
        Ok(())
    }

    fn popdown_submenu(&self) -> Result<(), ToolkitError> {
        if let Some(sub) = self.get_submenu() {
            sub.0.state.borrow_mut().exact_popup_time = None;
            if !self.cancel_submenu_popup() { sub.popdown()?; }
            self.widget().queue_draw()?;
        }
        Ok(())
    }

    pub fn activate(&self) -> Result<(), ToolkitError> {
        self.live()?;
        if let Some(slider) = self.parent_shell().and_then(|p| p.slider()) {
            slider.activated(self)?;
        }
        self.0.class.activate(self)?;
        if !self.widget().is_destroyed() { self.0.activated.emit(self); }
        Ok(())
    }

    pub fn activate_item(&self) -> Result<(), ToolkitError> {
        self.live()?; self.0.class.activate_item(self)?;
        if !self.widget().is_destroyed() { self.0.activate_item.emit(self); }
        Ok(())
    }

    fn activate_item_default(&self) -> Result<(), ToolkitError> {
        let Some(shell) = self.parent_shell() else { return Ok(()); };
        match self.get_submenu() {
            Some(sub) => { shell.select_item(self)?; self.popup_submenu(false)?; sub.shell().select_first(true) }
            None => shell.activate_item(self, true),
        }
    }

    fn toggle_check(&self) -> Result<(), ToolkitError> {
        let change = self.0.body.commit_active(!self.0.body.is_active())?;
        CheckMenuItem(self.clone()).toggled();
        if let Some(c) = change { self.0.body.emit_active(&c); }
        Ok(())
    }

    pub(crate) fn activate_default(&self) -> Result<(), ToolkitError> {
        let named = self.widget().get_action_name();
        let reporting = self.widget().is_reporting_action();
        if named.is_some() && !reporting { self.refresh_named_presentation()?; }
        match self.kind() {
            MenuItemKind::Plain => {}
            MenuItemKind::Check => self.toggle_check()?,
            MenuItemKind::Radio => RadioMenuItem(self.clone()).activate_radio()?,
        }
        if let (Some(name), false) = (named, reporting) {
            let (prefix, action) = name.split_once('.').ok_or_else(|| menu_err(ErrorKind::Io, "menu: action binding"))?;
            if let Some(group) = self.resolve_named_group(prefix)? {
                group.activate(action, self.widget().get_action_target_value().as_deref())
                    .map_err(|_| menu_err(ErrorKind::Io, "menu: action binding"))?;
            }
        }
        Ok(())
    }

    fn set_active_raw(&self, active: bool) -> Result<(), ToolkitError> { self.0.body.synchronize_active(active)?; Ok(()) }
    pub fn toggle_size_request(&self, initial: i32) -> Result<i32, ToolkitError> { self.live()?; Ok(self.0.class.toggle_size_request(self, initial)) }
    pub fn toggle_size_allocate(&self, allocation: i32) -> Result<(), ToolkitError> { self.live()?; self.0.class.toggle_size_allocate(self, allocation) }

    crate::signal_methods! {
        pub connect connect_activate(&MenuItem) => [0.activated];
        pub connect_after connect_activate_after(&MenuItem) => [0.activated];
        pub connect connect_activate_item(&MenuItem) => [0.activate_item];
        pub connect connect_select(&MenuItem) => [0.selected];
        pub connect connect_deselect(&MenuItem) => [0.deselected];
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.activated.disconnect(handler) || self.0.activate_item.disconnect(handler)
            || self.0.selected.disconnect(handler) || self.0.deselected.disconnect(handler)
            || self.0.toggled.disconnect(handler)
    }

    pub fn take_class_error(&self) -> Option<ToolkitError> { self.0.class_error.take() }
}

// --- SeparatorMenuItem, ImageMenuItem, CheckMenuItem, RadioMenuItem ---

struct SeparatorMenuItemClass;
impl MenuItemClass for SeparatorMenuItemClass {
    fn get_label(&self, _: &MenuItem) -> Result<Option<String>, ToolkitError> { Ok(Some(String::new())) }
}

#[derive(Clone)]
pub struct SeparatorMenuItem(MenuItem);
impl SeparatorMenuItem {
    pub fn new() -> Result<Self, ToolkitError> {
        Ok(Self(MenuItem::construct_with_separator(None, false, MenuItemKind::Plain, Rc::new(SeparatorMenuItemClass), Some(crate::separator::Separator::for_menu_item()))?))
    }
    pub fn menu_item(&self) -> MenuItem { self.0.clone() }
}
impl Deref for SeparatorMenuItem { type Target = MenuItem; fn deref(&self) -> &MenuItem { &self.0 } }
impl WidgetObject for SeparatorMenuItem { fn widget_state(&self) -> WidgetState { self.0.widget() } }

const IMAGE_MENU_PIXEL_SIZE: i32 = 16;

#[derive(Clone, Default)]
pub struct ImageMenuEnvironment(Option<Rc<dyn crate::image::ImageIconProvider>>);
impl ImageMenuEnvironment {
    pub fn new(provider: Option<Rc<dyn crate::image::ImageIconProvider>>) -> Self { Self(provider) }
    pub fn provider(&self) -> Option<Rc<dyn crate::image::ImageIconProvider>> { self.0.clone() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageMenuProperty { Image, AlwaysShowImage, AccelGroup }

#[derive(Clone)]
pub enum ImageMenuValue { Image(Option<crate::image::Image>), Bool(bool), AccelGroup(Option<AcceleratorGroup>) }

struct ImageMenuState {
    environment: ImageMenuEnvironment,
    label: RefCell<Option<String>>,
    always_show: Cell<bool>,
    settings_handler: Cell<Option<HandlerId>>,
    base_handler: Cell<Option<HandlerId>>,
    source: RefCell<WeakMenuItem>,
}

impl Drop for ImageMenuState {
    fn drop(&mut self) {
        if let Some(item) = self.source.get_mut().upgrade() {
            if let Some(h) = self.settings_handler.take() { item.widget().disconnect_settings_changed(h); }
            if let Some(h) = self.base_handler.take() { item.widget().disconnect_changed(h); }
        }
    }
}

impl ImageMenuState {
    fn sync_vis(&self, item: &MenuItem) -> Result<(), ToolkitError> {
        if let Some(img) = item.button().image() {
            let show = self.always_show.get() || item.widget().setting_boolean("gtk-menu-images", false);
            img.widget().set_visible(show)?;
        }
        Ok(())
    }
}

struct ImageMenuClass(Rc<ImageMenuState>);
impl MenuItemClass for ImageMenuClass {
    fn places_image_in_toggle_area(&self) -> bool { true }
    fn toggle_size_request(&self, item: &MenuItem, _: i32) -> i32 {
        item.image_toggle_request().unwrap_or_else(|e| { item.record_class_error(e); 0 })
    }
    fn get_label(&self, _: &MenuItem) -> Result<Option<String>, ToolkitError> { Ok(self.0.label.borrow().clone()) }
    fn set_label(&self, item: &MenuItem, label: &str) -> Result<(), ToolkitError> {
        menu_text(label)?;
        if self.0.label.borrow().as_deref() == Some(label) { return Ok(()); }
        self.0.label.replace(Some(label.to_owned()));
        item.set_label_default(label)?;
        self.0.sync_vis(item)
    }
}

#[derive(Clone)]
pub struct ImageMenuItem { item: MenuItem, state: Rc<ImageMenuState> }
impl_item_wrapper_widget_object!(ImageMenuItem, item);

impl ImageMenuItem {
    pub fn new() -> Result<Self, ToolkitError> { Self::construct(None, false, ImageMenuEnvironment::default()) }
    pub fn new_with_label(label: &str) -> Result<Self, ToolkitError> { Self::construct(Some(label), false, ImageMenuEnvironment::default()) }
    pub fn new_with_mnemonic(label: &str) -> Result<Self, ToolkitError> { Self::construct(Some(label), true, ImageMenuEnvironment::default()) }
    pub fn with_environment(label: Option<&str>, underline: bool, env: &ImageMenuEnvironment) -> Result<Self, ToolkitError> {
        Self::construct(label, underline, env.clone())
    }

    fn construct(label: Option<&str>, underline: bool, environment: ImageMenuEnvironment) -> Result<Self, ToolkitError> {
        let state = Rc::new(ImageMenuState {
            environment, label: RefCell::new(label.map(str::to_owned)), always_show: Cell::new(false),
            settings_handler: Cell::new(None), base_handler: Cell::new(None), source: RefCell::new(WeakMenuItem::new()),
        });
        let item = MenuItem::with_class(label, underline, Rc::new(ImageMenuClass(state.clone())))?;
        item.widget().set_constructed_type("GtkImageMenuItem", "menuitem");
        state.source.replace(item.downgrade());
        item.button().set_always_show_image(true)?;
        let (ws, wi) = (Rc::downgrade(&state), item.downgrade());
        let sync = move || { if let (Some(s), Some(i)) = (ws.upgrade(), wi.upgrade()) { let _ = s.sync_vis(&i); } };
        let s1 = sync.clone();
        state.settings_handler.set(Some(item.widget().connect_settings_changed(move |_| s1())?));
        state.base_handler.set(Some(item.widget().connect_changed(move |c| { if matches!(c, WidgetChange::Visible(_)) { sync(); } })?));
        Ok(Self { item, state })
    }

    pub fn item(&self) -> MenuItem { self.item.clone() }
    pub fn widget(&self) -> WidgetState { self.item.widget() }
    pub fn get_image(&self) -> Option<crate::image::Image> { self.item.button().image() }

    pub fn set_image(&self, image: Option<&crate::image::Image>) -> Result<(), ToolkitError> {
        self.item.live()?;
        let same = match (self.item.button().image(), image) {
            (None, None) => true,
            (Some(a), Some(b)) => a.widget().shares_state_with(&b.widget()),
            _ => false,
        };
        if same { return Ok(()); }
        self.item.button().set_auxiliary_image(image)?;
        if let Some(img) = image {
            if img.icon_provider().is_none() {
                if let Some(p) = self.state.environment.provider() { let _ = img.set_icon_provider(Some(p)); }
            }
            img.widget().set_no_show_all(true)?;
            img.set_pixel_size(IMAGE_MENU_PIXEL_SIZE).map_err(|_| menu_err(ErrorKind::Io, "menu: image resolution"))?;
        }
        self.state.sync_vis(&self.item)?;
        self.item.widget().queue_resize()?;
        self.item.widget().notify_property("image");
        Ok(())
    }

    pub fn get_always_show_image(&self) -> bool { self.state.always_show.get() }
    pub fn set_always_show_image(&self, always_show: bool) -> Result<(), ToolkitError> {
        self.item.live()?;
        if self.state.always_show.replace(always_show) != always_show {
            self.state.sync_vis(&self.item)?;
            self.item.widget().notify_property("always-show-image");
        }
        Ok(())
    }

    pub fn set_accel_group(&self, _group: Option<&AcceleratorGroup>) -> Result<(), ToolkitError> { self.item.live() }

    pub fn get_property(&self, prop: ImageMenuProperty) -> Result<ImageMenuValue, ToolkitError> {
        match prop {
            ImageMenuProperty::Image => Ok(ImageMenuValue::Image(self.get_image())),
            ImageMenuProperty::AlwaysShowImage => Ok(ImageMenuValue::Bool(self.get_always_show_image())),
            ImageMenuProperty::AccelGroup => Err(menu_err(ErrorKind::InvalidProperty, "menu: write only property")),
        }
    }

    pub fn set_property(&self, prop: ImageMenuProperty, val: ImageMenuValue) -> Result<(), ToolkitError> {
        match (prop, val) {
            (ImageMenuProperty::Image, ImageMenuValue::Image(i)) => self.set_image(i.as_ref()),
            (ImageMenuProperty::AlwaysShowImage, ImageMenuValue::Bool(v)) => self.set_always_show_image(v),
            (ImageMenuProperty::AccelGroup, ImageMenuValue::AccelGroup(g)) => self.set_accel_group(g.as_ref()),
            _ => Err(prop_err()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CheckMenuItem(MenuItem);
impl_item_wrapper_widget_object!(CheckMenuItem, 0);

impl CheckMenuItem {
    pub fn new() -> Result<Self, ToolkitError> { Self::with_class(None, false, Rc::new(StandardMenuItemClass)) }
    pub fn new_with_label(label: &str) -> Result<Self, ToolkitError> { Self::with_class(Some(label), false, Rc::new(StandardMenuItemClass)) }
    pub fn new_with_mnemonic(label: &str) -> Result<Self, ToolkitError> { Self::with_class(Some(label), true, Rc::new(StandardMenuItemClass)) }
    pub fn with_class(label: Option<&str>, underline: bool, class: Rc<dyn MenuItemClass>) -> Result<Self, ToolkitError> {
        MenuItem::construct_with_separator(label, underline, MenuItemKind::Check, class, None).map(Self)
    }
    pub fn item(&self) -> &MenuItem { &self.0 }
    pub fn get_active(&self) -> bool { self.0.0.body.is_active() }
    pub fn set_active(&self, active: bool) -> Result<(), ToolkitError> { if self.get_active() == active { Ok(()) } else { self.0.activate() } }
    pub fn get_inconsistent(&self) -> bool { self.0.0.body.presentation().inconsistent }
    pub fn set_inconsistent(&self, inc: bool) -> Result<(), ToolkitError> {
        self.0.live()?;
        if self.get_inconsistent() != inc { self.0.0.body.set_inconsistent(inc)?; }
        Ok(())
    }
    pub fn get_draw_as_radio(&self) -> bool { self.0.0.state.borrow().draw_as_radio }
    pub fn set_draw_as_radio(&self, radio: bool) -> Result<(), ToolkitError> {
        self.0.live()?;
        if std::mem::replace(&mut self.0.0.state.borrow_mut().draw_as_radio, radio) != radio {
            self.0.widget().queue_draw()?;
            self.0.widget().notify_property("draw-as-radio");
        }
        Ok(())
    }
    pub fn toggled(&self) {
        if self.0.widget().is_destroyed() { return; }
        self.0.0.class.toggled(self);
        if !self.0.widget().is_destroyed() { self.0.0.toggled.emit(self); }
    }
    crate::signal_methods! {
        pub connect connect_toggled(&CheckMenuItem) => [0.0.toggled];
        pub connect_after connect_toggled_after(&CheckMenuItem) => [0.0.toggled];
    }
}

#[derive(Clone, Debug)]
pub struct RadioMenuItem(MenuItem);
impl_item_wrapper_widget_object!(RadioMenuItem, 0);

impl RadioMenuItem {
    pub fn new(member: Option<&RadioMenuItem>) -> Result<Self, ToolkitError> { Self::with_class(member, None, false, Rc::new(StandardMenuItemClass)) }
    pub fn new_from_widget(member: Option<&RadioMenuItem>) -> Result<Self, ToolkitError> { Self::new(member) }
    pub fn new_with_label(member: Option<&RadioMenuItem>, label: &str) -> Result<Self, ToolkitError> { Self::with_class(member, Some(label), false, Rc::new(StandardMenuItemClass)) }
    pub fn new_with_label_from_widget(member: Option<&RadioMenuItem>, label: &str) -> Result<Self, ToolkitError> { Self::new_with_label(member, label) }
    pub fn new_with_mnemonic(member: Option<&RadioMenuItem>, label: &str) -> Result<Self, ToolkitError> { Self::with_class(member, Some(label), true, Rc::new(StandardMenuItemClass)) }
    pub fn new_with_mnemonic_from_widget(member: Option<&RadioMenuItem>, label: &str) -> Result<Self, ToolkitError> { Self::new_with_mnemonic(member, label) }
    pub fn with_class(member: Option<&RadioMenuItem>, label: Option<&str>, underline: bool, class: Rc<dyn MenuItemClass>) -> Result<Self, ToolkitError> {
        let item = MenuItem::construct_with_separator(label, underline, MenuItemKind::Radio, class, None)?;
        item.0.state.borrow_mut().radio_group = Some(Rc::new(RefCell::new(vec![Rc::downgrade(&item.0)])));
        let radio = Self(item);
        radio.set_group(member)?;
        Ok(radio)
    }
    pub fn item(&self) -> &MenuItem { &self.0 }
    pub fn check(&self) -> CheckMenuItem { CheckMenuItem(self.0.clone()) }
    fn storage(&self) -> Rc<RefCell<Vec<Weak<ItemInner>>>> { self.0.0.state.borrow().radio_group.clone().expect("radio owns a group") }
    pub fn get_group(&self) -> Vec<RadioMenuItem> {
        let g = self.storage();
        let ms: Vec<_> = g.borrow().iter().filter_map(Weak::upgrade).map(|i| Self(MenuItem(i))).collect();
        ms.into_iter().filter(|m| Rc::ptr_eq(&g, &m.storage()) && !m.0.widget().is_destroyed()).collect()
    }
    pub fn join_group(&self, member: Option<&RadioMenuItem>) -> Result<(), ToolkitError> { self.set_group(member) }
    pub fn set_group(&self, member: Option<&RadioMenuItem>) -> Result<(), ToolkitError> {
        self.0.live()?;
        let member = member.filter(|m| !m.0.widget().is_destroyed());
        let old = self.storage();
        let next = member.map_or_else(|| Rc::new(RefCell::new(Vec::new())), Self::storage);
        if Rc::ptr_eq(&old, &next) { return Ok(()); }
        let (old_ms, new_ms) = (self.get_group(), member.map_or_else(Vec::new, Self::get_group));
        next.borrow_mut().retain(|m| m.strong_count() != 0);
        self.0.0.state.borrow_mut().radio_group = Some(next.clone());
        old.borrow_mut().retain(|w| w.upgrade().is_some_and(|i| i.id != self.0.id()));
        next.borrow_mut().insert(0, Rc::downgrade(&self.0.0));
        self.0.set_active_raw(member.is_none())?;
        self.emit_group_changed();
        let surv: Vec<_> = old_ms.into_iter().filter(|i| i.0.id() != self.0.id() && Rc::ptr_eq(&i.storage(), &old)).collect();
        if surv.len() == 1 { surv[0].emit_group_changed(); }
        if new_ms.len() == 1 && Rc::ptr_eq(&new_ms[0].storage(), &next) { new_ms[0].emit_group_changed(); }
        Ok(())
    }
    fn emit_group_changed(&self) { self.0.0.class.group_changed(self); }
    fn activate_radio(&self) -> Result<(), ToolkitError> {
        let other = || self.get_group().into_iter().find(|m| m.0.id() != self.0.id() && m.check().get_active());
        let changed = if self.check().get_active() {
            let deact = other().is_some();
            if deact { self.0.set_active_raw(false)?; }
            deact
        } else {
            self.0.set_active_raw(true)?;
            if let Some(prev) = other() { prev.0.activate()?; }
            true
        };
        if changed { self.check().toggled(); }
        Ok(())
    }
}

fn menu_text(text: &str) -> Result<(), ToolkitError> {
    if text.contains('\0') { Err(menu_err(ErrorKind::InvalidText, "menu: invalid text")) } else { Ok(()) }
}
fn menu_path(path: &str) -> Result<(), ToolkitError> {
    menu_text(path)?;
    if crate::accelerator::accelerator_path_valid(path) { Ok(()) } else { Err(menu_err(ErrorKind::Io, "menu: invalid path")) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuDirection { Parent, Child, Next, Previous }

#[derive(Clone)]
pub struct MenuInsert { pub shell: MenuShell, pub item: MenuItem, pub position: i32 }
#[derive(Clone)]
pub struct MenuActivateCurrent { pub shell: MenuShell, pub force_hide: bool }
#[derive(Clone)]
pub struct MenuMoveCurrent { pub shell: MenuShell, pub direction: MenuDirection }
#[derive(Clone)]
pub struct MenuMoveSelected { pub shell: MenuShell, pub distance: i32 }
#[derive(Clone)]
pub struct MenuCycleFocus { pub shell: MenuShell, pub direction: WidgetFocusDirection }

/// Override individual policies and inherit the remaining shell behavior.
/// Call the matching `*_default` method to extend a policy without redispatch.
pub trait MenuShellClass {
    fn insert(&self, shell: &MenuShell, item: &MenuItem, position: i32) -> Result<(), ToolkitError> { shell.insert_default(item, position) }
    fn select_item(&self, shell: &MenuShell, item: &MenuItem) -> Result<(), ToolkitError> { shell.select_item_default(item) }
    fn deactivate(&self, shell: &MenuShell) -> Result<(), ToolkitError> { shell.deactivate_default() }
    fn cancel(&self, shell: &MenuShell) -> Result<(), ToolkitError> { shell.deselect()?; shell.deactivate()?; shell.selection_done(); Ok(()) }
    fn activate_current(&self, shell: &MenuShell, force_hide: bool) -> Result<(), ToolkitError> { shell.activate_current_default(force_hide) }
    fn move_current(&self, shell: &MenuShell, direction: MenuDirection) -> Result<(), ToolkitError> { shell.move_current_default(direction) }
    fn move_selected(&self, shell: &MenuShell, distance: i32) -> Result<bool, ToolkitError> { shell.move_selected_default(distance)?; Ok(true) }
    fn cycle_focus(&self, shell: &MenuShell, direction: WidgetFocusDirection) -> Result<(), ToolkitError> { shell.cycle_focus_default(direction) }
    fn get_popup_delay(&self, shell: &MenuShell) -> u32 { shell.0.environment.popup_delay_milliseconds() }
    fn selection_done(&self, _shell: &MenuShell) {}
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum MenuSubmenuPlacement { TopBottom, LeftRight }

struct StandardMenuShellClass;
impl MenuShellClass for StandardMenuShellClass {}

struct PopupMenuShellClass;
impl MenuShellClass for PopupMenuShellClass {
    fn deactivate(&self, shell: &MenuShell) -> Result<(), ToolkitError> {
        let parent = shell.get_parent_shell();
        let menu = shell.as_menu().ok_or_else(stale_err)?;
        menu.popdown()?;
        if let Some(parent) = parent { parent.deactivate()?; }
        Ok(())
    }

    fn select_item(&self, shell: &MenuShell, item: &MenuItem) -> Result<(), ToolkitError> {
        let menu = shell.as_menu().ok_or_else(stale_err)?;
        if menu.widget().get_realized() { menu.scroll_item_into_view(item)?; }
        shell.select_item_default(item)
    }

    fn move_current(&self, shell: &MenuShell, direction: MenuDirection) -> Result<(), ToolkitError> {
        let rtl = shell.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let dir = match direction {
            MenuDirection::Child if rtl => MenuDirection::Parent,
            MenuDirection::Parent if rtl => MenuDirection::Child,
            d => d,
        };
        let menu = shell.as_menu().ok_or_else(stale_err)?;
        if let Some(item) = menu.table_move_target(dir)? { return shell.select_item(&item); }
        shell.move_current_default(dir)
    }
}

struct MenuBarShellClass;
impl MenuShellClass for MenuBarShellClass {
    fn get_popup_delay(&self, _: &MenuShell) -> u32 { MENU_BAR_POPUP_DELAY_MILLISECONDS }
    fn move_current(&self, shell: &MenuShell, direction: MenuDirection) -> Result<(), ToolkitError> {
        use MenuDirection as D;
        use MenuPackDirection as P;
        let ltr = shell.widget().direction() != WidgetLayoutDirection::RightToLeft;
        let pack = shell.pack_direction();
        let dir = match (pack, direction) {
            (P::LeftToRight | P::RightToLeft, D::Previous) if ltr != (pack == P::LeftToRight) => D::Next,
            (P::LeftToRight | P::RightToLeft, D::Next) if ltr != (pack == P::LeftToRight) => D::Previous,
            (P::TopToBottom | P::BottomToTop, D::Parent) => if ltr == (pack == P::TopToBottom) { D::Previous } else { D::Next },
            (P::TopToBottom | P::BottomToTop, D::Child) => if ltr == (pack == P::TopToBottom) { D::Next } else { D::Previous },
            (_, d) => d,
        };
        shell.move_current_default(dir)
    }
}

struct MenuChild { item: MenuItem, token: OwnerId, handler: HandlerId }

struct MenuOrdinaryGrab { group: crate::window_group::WeakWindowGroup, token: OwnerId }
impl MenuOrdinaryGrab {
    fn retire(self) { if let Some(g) = self.group.upgrade() { g.remove_owned_grab(self.token); } }
}

struct ShellState {
    revision: u64,
    children: Vec<MenuChild>,
    selected: Option<MenuItemId>,
    active: bool,
    popup_parent: Weak<ShellInner>,
    take_focus: bool,
}

// Exactly one owner. Rows, controllers and popup ancestry use weak handles.
enum WeakShellHost { Standalone, Popup(Weak<MenuInner>), Bar(Weak<MenuBarInner>) }

struct ShellInner {
    host: WeakShellHost,
    id: MenuShellId,
    widget: WidgetState,
    owner: OwnerId,
    environment: MenuEnvironment,
    class: Rc<dyn MenuShellClass>,
    state: RefCell<ShellState>,
    inserted: Signal<MenuInsert>,
    deactivated: Signal<MenuShell>,
    cancelled: Signal<MenuShell>,
    selection_done: Signal<MenuShell>,
    activate_current: Signal<MenuActivateCurrent>,
    move_current: Signal<MenuMoveCurrent>,
    move_selected: crate::signal::HandledSignal<MenuMoveSelected>,
    cycle_focus: Signal<MenuCycleFocus>,
    take_focus_handlers: RefCell<Vec<HandlerId>>,
    ordinary_grab: RefCell<Option<MenuOrdinaryGrab>>,
    seat_grab: RefCell<Option<GdkSeat>>,
    ignore_enter: Cell<bool>,
    keyboard_mode: Cell<bool>,
    in_unselectable_item: Cell<bool>,
    delivering: Cell<bool>,
    pointer: Cell<MenuPointerState>,
    steer: Cell<Option<MenuSubmenuSteer>>,
    base_handler: Cell<Option<HandlerId>>,
    class_error: Cell<Option<ToolkitError>>,
    model_binding: RefCell<Option<Rc<MenuModelBinding>>>,
}

impl Drop for ShellInner {
    fn drop(&mut self) {
        if let Some(g) = self.ordinary_grab.get_mut().take() { g.retire(); }
        self.model_binding.get_mut().take();
        self.widget.destroy();
        for h in std::mem::take(self.take_focus_handlers.get_mut()) { self.widget.disconnect_notify(h); }
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
        for c in std::mem::take(&mut self.state.get_mut().children) {
            c.item.widget().disconnect_changed(c.handler);
            c.item.widget().release_container_parent(self.owner);
            c.item.widget().destroy();
        }
    }
}

// Keep the concrete host alive for the lifetime of a public shell handle.
#[derive(Clone)]
enum ShellHost { Standalone, Popup(Menu), Bar(MenuBar) }

/// Structural base for Menu and MenuBar. Owns the ordered rows, active selection,
/// input routing and popup ancestry. The host supplies geometry and painting.
/// Use `shell()` on a visual menu, or `with_class` for a custom host.
#[derive(Clone)]
pub struct MenuShell(Rc<ShellInner>, ShellHost);

#[derive(Clone)]
pub struct WeakMenuShell(Weak<ShellInner>);
impl WeakMenuShell {
    pub fn upgrade(&self) -> Option<MenuShell> { self.0.upgrade().and_then(MenuShell::from_inner) }
}

impl fmt::Debug for MenuShell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MenuShell").field("id", &self.id()).field("items", &self.0.state.borrow().children.len()).finish()
    }
}

impl WidgetObject for MenuShell {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.items().into_iter().map(OwnedWidget::new).collect()) }
}

impl MenuShell {
    pub fn new(environment: &MenuEnvironment) -> Self { Self::with_class(environment, Rc::new(StandardMenuShellClass)) }
    pub fn with_class(environment: &MenuEnvironment, class: Rc<dyn MenuShellClass>) -> Self {
        let inner = Self::with_widget(environment, class, WeakShellHost::Standalone,
            WidgetState::new_builtin("GtkMenuShell", "widget"));
        let shell = Self(inner, ShellHost::Standalone);
        let weak = shell.downgrade();
        shell.widget().set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new))
            .expect("fresh menu shell retains its body");
        shell
    }

    fn with_widget(
        environment: &MenuEnvironment, class: Rc<dyn MenuShellClass>, host: WeakShellHost, widget: WidgetState,
    ) -> Rc<ShellInner> {
        let inner = Rc::new(ShellInner {
            host,
            id: MenuShellId(OwnerId::new()), widget, owner: OwnerId::new(), environment: environment.clone(), class,
            state: RefCell::new(ShellState {
                revision: 0, children: Vec::new(), selected: None, active: false,
                popup_parent: Weak::new(), take_focus: true,
            }),
            inserted: Signal::new(), deactivated: Signal::new(), cancelled: Signal::new(),
            selection_done: Signal::new(), activate_current: Signal::new(), move_current: Signal::new(),
            move_selected: crate::signal::HandledSignal::new(), cycle_focus: Signal::new(),
            take_focus_handlers: RefCell::new(Vec::new()), ordinary_grab: RefCell::new(None),
            seat_grab: RefCell::new(None), ignore_enter: Cell::new(false), keyboard_mode: Cell::new(false),
            in_unselectable_item: Cell::new(false), delivering: Cell::new(false),
            pointer: Cell::new(MenuPointerState::default()), steer: Cell::new(None), base_handler: Cell::new(None),
            class_error: Cell::new(None), model_binding: RefCell::new(None),
        });
        let weak = WeakMenuShell(Rc::downgrade(&inner));
        let h = inner.widget.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) {
                if let Some(s) = weak.upgrade() { s.retire_base(); }
            }
        }).expect("fresh menu shell state is live");
        inner.base_handler.set(Some(h));
        let mask = GdkEventMask::KEY_PRESS.union(GdkEventMask::BUTTON_PRESS).union(GdkEventMask::BUTTON_RELEASE)
            .union(GdkEventMask::SCROLL).union(GdkEventMask::SMOOTH_SCROLL)
            .union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY).union(GdkEventMask::POINTER_MOTION);
        for phase in [crate::event_controller::PropagationPhase::Target, crate::event_controller::PropagationPhase::Bubble] {
            let ctrl = crate::event_controller::EventController::with_class_mask(
                &inner.widget, Rc::new(MenuShellInputController(WeakMenuShell(Rc::downgrade(&inner)))), mask,
            ).expect("fresh menu shell accepts its input controller");
            ctrl.set_propagation_phase(phase).expect("new menu shell controller is attached");
        }
        inner
    }

    fn retire_base(&self) {
        if let Some(slider) = self.slider() { slider.retire(); }
        self.0.inserted.disconnect_all();
        self.0.deactivated.disconnect_all();
        self.0.cancelled.disconnect_all();
        self.0.selection_done.disconnect_all();
        self.0.activate_current.disconnect_all();
        self.0.move_current.disconnect_all();
        self.0.move_selected.disconnect_all();
        self.0.cycle_focus.disconnect_all();
        let g = self.0.ordinary_grab.borrow_mut().take();
        if let Some(g) = g { g.retire(); }
        self.reset_input();
        self.release_seat();
        self.0.model_binding.borrow_mut().take();
        let children = {
            let mut s = self.0.state.borrow_mut();
            s.revision += 1; s.selected = None; s.active = false; s.popup_parent = Weak::new();
            std::mem::take(&mut s.children)
        };
        for c in children {
            c.item.widget().disconnect_changed(c.handler);
            c.item.widget().release_container_parent(self.0.owner);
            c.item.0.state.borrow_mut().shell = Weak::new();
            c.item.widget().destroy();
        }
        if let Some(menu) = self.as_menu() {
            menu.0.popped_up.disconnect_all();
            menu.0.popped_up_after.disconnect_all();
            menu.0.state.borrow_mut().popup_parent_item = None;
            let _ = menu.detach();
            menu.0.state.borrow_mut().grid.clear();
            menu.0.state.borrow_mut().active.take();
        }
    }

    fn from_inner(inner: Rc<ShellInner>) -> Option<Self> {
        let host = match &inner.host {
            WeakShellHost::Popup(menu) => ShellHost::Popup(Menu(menu.upgrade()?)),
            WeakShellHost::Bar(bar) => ShellHost::Bar(MenuBar(bar.upgrade()?)),
            WeakShellHost::Standalone => ShellHost::Standalone,
        };
        Some(Self(inner, host))
    }

    pub fn downgrade(&self) -> WeakMenuShell { WeakMenuShell(Rc::downgrade(&self.0)) }
    pub fn as_menu(&self) -> Option<Menu> {
        if let ShellHost::Popup(menu) = &self.1 { Some(menu.clone()) } else { None }
    }
    pub fn as_menu_bar(&self) -> Option<MenuBar> {
        if let ShellHost::Bar(bar) = &self.1 { Some(bar.clone()) } else { None }
    }
    pub fn id(&self) -> MenuShellId { self.0.id }
    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub fn revision(&self) -> u64 { self.0.state.borrow().revision }
    pub fn items(&self) -> Vec<MenuItem> { self.0.state.borrow().children.iter().map(|c| c.item.clone()).collect() }
    pub fn is_active(&self) -> bool { self.0.state.borrow().active }
    pub(crate) fn set_keyboard_mode(&self, enabled: bool) { self.0.keyboard_mode.set(enabled); }
    fn set_in_unselectable_item(&self, entered: bool) { self.0.in_unselectable_item.set(entered); }
    fn bump(&self) { self.0.state.borrow_mut().revision += 1; }

    fn update_mnemonics(&self) -> Result<(), ToolkitError> {
        let kbd = self.0.keyboard_mode.get();
        let (mut found, mut target) = (false, Some(self.clone()));
        while let Some(shell) = target {
            if kbd { shell.set_keyboard_mode(true); }
            let parent = shell.get_parent_shell();
            let selected = shell.0.state.borrow().selected.is_some() || shell.0.in_unselectable_item.get();
            let ctx_grab = shell.id() == self.id() && parent.is_none() && shell.widget().has_grab()?;
            let visible = shell.0.keyboard_mode.get() && ((selected && !found) || ctx_grab);
            let win = shell.widget().containing_window()?;
            if shell.as_menu_bar().is_some() {
                if let Some(w) = &win { w.set_mnemonics_visible(false).map_err(menu_native_error)?; }
                shell.widget().apply_label_mnemonics_visible(visible, &|| true)?;
            } else if let Some(w) = &win {
                w.set_mnemonics_visible(visible).map_err(menu_native_error)?;
            }
            found |= selected;
            target = parent;
        }
        Ok(())
    }

    pub fn get_take_focus(&self) -> bool { self.0.state.borrow().take_focus }
    pub fn property(&self, name: &str) -> Option<bool> { (name == "take-focus").then(|| self.get_take_focus()) }
    pub fn set_property(&self, name: &str, value: bool) -> Result<(), ToolkitError> {
        if name != "take-focus" { return Err(prop_err()); }
        self.set_take_focus(value)
    }
    pub fn set_take_focus(&self, focus: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if std::mem::replace(&mut self.0.state.borrow_mut().take_focus, focus) != focus {
            self.bump();
            self.widget().notify_property("take-focus");
        }
        Ok(())
    }

    pub fn get_selected_item(&self) -> Option<MenuItem> {
        let s = self.0.state.borrow();
        s.children.iter().find(|c| Some(c.item.id()) == s.selected).map(|c| c.item.clone())
    }
    pub fn get_parent_shell(&self) -> Option<MenuShell> { self.0.state.borrow().popup_parent.upgrade().and_then(MenuShell::from_inner) }

    fn set_popup_parent(&self, parent: Option<&MenuShell>) -> Result<(), ToolkitError> {
        let mut anc = parent.cloned();
        while let Some(s) = anc {
            if s.id() == self.id() { return Err(menu_err(ErrorKind::Cycle, "menu: cycle")); }
            anc = s.get_parent_shell();
        }
        self.0.state.borrow_mut().popup_parent = parent.map_or_else(Weak::new, |p| Rc::downgrade(&p.0));
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_popup_parent_for_test(&self, parent: Option<&MenuShell>) -> Result<(), ToolkitError> {
        self.set_popup_parent(parent)
    }

    pub fn get_popup_delay(&self) -> u32 { self.0.class.get_popup_delay(self) }
    pub fn append(&self, item: &MenuItem) -> Result<(), ToolkitError> { self.insert(item, -1) }
    pub fn prepend(&self, item: &MenuItem) -> Result<(), ToolkitError> { self.insert(item, 0) }
    pub fn insert(&self, item: &MenuItem, position: i32) -> Result<(), ToolkitError> {
        self.0.class.insert(self, item, position)?;
        self.0.inserted.emit(&MenuInsert { shell: self.clone(), item: item.clone(), position });
        Ok(())
    }

    pub fn insert_default(&self, item: &MenuItem, position: i32) -> Result<(), ToolkitError> {
        if item.parent_shell().is_some() || item.widget().has_container_parent() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
        }
        if let Some(sub) = item.get_submenu() {
            if sub.contains_shell(self.id())? { return Err(menu_err(ErrorKind::Cycle, "menu: cycle")); }
        }
        // The item owns the native input window under the pointer. Request
        // wheel events there so they can bubble to the sliding row.
        if self.slider().is_some() && !item.widget().get_realized() {
            let w = item.widget();
            w.set_events(w.get_events().union(GdkEventMask::SCROLL).union(GdkEventMask::SMOOTH_SCROLL))?;
        }
        let (token, weak, id) = (OwnerId::new(), Rc::downgrade(&self.0), item.id());
        let handler = item.widget().connect_changed(move |c| {
            let Some(shell) = weak.upgrade().and_then(MenuShell::from_inner) else { return; };
            if matches!(c, WidgetChange::Visible(_) | WidgetChange::ChildVisible(_) | WidgetChange::Sensitive(_)) {
                shell.refresh_slider();
            }
            let result = match c {
                WidgetChange::Destroyed => shell.remove_token(id, Some(token)).map(drop),
                WidgetChange::Sensitive(p) | WidgetChange::Visible(p) | WidgetChange::ChildVisible(p)
                    if !p.current && shell.0.state.borrow().selected == Some(id) => shell.deselect(),
                _ => return,
            };
            if let Err(err) = result { shell.0.class_error.set(Some(err)); }
        })?;
        let transition = match item.widget().prepare_parent_transition(Some(&self.widget())) {
            Ok(t) => t,
            Err(e) => { item.widget().disconnect_changed(handler); return Err(e.into()); }
        };
        if let Err(e) = item.widget().claim_container_parent(self.0.owner, &self.widget()) {
            item.widget().disconnect_changed(handler);
            return Err(e.into());
        }
        item.0.state.borrow_mut().shell = Rc::downgrade(&self.0);
        {
            let mut s = self.0.state.borrow_mut();
            let pos = usize::try_from(position).map_or(s.children.len(), |p| p.min(s.children.len()));
            s.children.insert(pos, MenuChild { item: item.clone(), token, handler });
            s.revision += 1;
        }
        if let Some(menu) = self.as_menu() && let Some(native) = menu.0.native.borrow().as_ref() {
            item.widget().set_parent_window(Some(native.bin.window.clone())).map_err(menu_native_error)?;
        }
        item.0.class.parent_changed(item)?;
        transition.publish_now()?;
        self.refresh_slider();
        self.widget().queue_resize()?;
        if let Some(menu) = self.as_menu() {
            let map = self.0.environment.accelerator_map();
            item.refresh_accel_path(&map, menu.get_accel_path().as_deref(), menu.get_accel_group().as_ref(), true)?;
        }
        item.widget().synchronize_mnemonic_subtree()?;
        Ok(())
    }

    pub fn remove(&self, item: &MenuItem) -> Result<MenuItem, ToolkitError> { self.remove_token(item.id(), None) }

    fn remove_token(&self, id: MenuItemId, token: Option<OwnerId>) -> Result<MenuItem, ToolkitError> {
        let (child, selected) = {
            let mut s = self.0.state.borrow_mut();
            let idx = s.children.iter().position(|c| c.item.id() == id && token.is_none_or(|t| t == c.token))
                .ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing child"))?;
            let child = s.children.remove(idx);
            let sel = s.selected == Some(id);
            if sel { s.selected = None; }
            s.revision += 1;
            (child, sel)
        };
        let item = child.item;
        let transition = (!item.widget().is_destroyed()).then(|| item.widget().prepare_parent_transition(None)).transpose()?;
        item.widget().disconnect_changed(child.handler);
        item.widget().release_container_parent(self.0.owner);
        item.0.state.borrow_mut().shell = Weak::new();
        let unparented = transition.map(crate::widget::WidgetParentTransition::publish_now);
        item.0.class.parent_changed(&item)?;
        if let Some(m) = self.as_menu() { m.forget_item(id); }
        self.refresh_slider();
        if !self.widget().is_destroyed() { self.widget().queue_resize()?; }
        if !item.widget().is_destroyed() {
            if selected { item.deselect()?; }
            item.widget().synchronize_mnemonic_subtree()?;
        }
        unparented.transpose()?;
        Ok(item)
    }

    fn contains(&self, item: &MenuItem) -> bool { self.0.state.borrow().children.iter().any(|c| c.item.id() == item.id()) }

    pub fn select_item(&self, item: &MenuItem) -> Result<(), ToolkitError> {
        item.refresh_named_presentation()?;
        if !self.contains(item) { return Err(foreign_err()); }
        if self.is_active() && self.get_selected_item().is_some_and(|c| c.id() == item.id()) { return Ok(()); }
        self.0.class.select_item(self, item)
    }

    pub fn select_item_default(&self, item: &MenuItem) -> Result<(), ToolkitError> {
        if !self.contains(item) { return Err(foreign_err()); }
        self.deselect_inner()?;
        // A deselect callback may select a replacement or detach the target.
        if self.get_selected_item().is_some() || !self.contains(item) { return Ok(()); }
        let selectable = item.is_selectable();
        self.set_in_unselectable_item(!selectable);
        if !selectable { return self.update_mnemonics(); }
        self.activate_shell()?;
        self.bump();
        self.0.state.borrow_mut().selected = Some(item.id());
        item.0.submenu_placement.set(match self.pack_direction() {
            MenuPackDirection::TopToBottom | MenuPackDirection::BottomToTop => MenuSubmenuPlacement::LeftRight,
            _ => self.submenu_placement(),
        });
        item.select()?;
        self.update_mnemonics()?;
        if self.0.state.borrow().selected == Some(item.id()) && item.get_submenu().is_some() {
            if let Err(e) = item.activate() { item.0.class_error.set(Some(e)); }
        }
        Ok(())
    }

    pub fn deselect(&self) -> Result<(), ToolkitError> {
        if self.0.state.borrow().selected.is_some() { self.deselect_inner()?; self.update_mnemonics()?; }
        Ok(())
    }

    fn deselect_inner(&self) -> Result<(), ToolkitError> {
        self.0.steer.set(None);
        // Publish the empty selection before calling into user code.
        if let Some(item) = self.get_selected_item() {
            self.0.state.borrow_mut().selected = None;
            self.bump();
            if !item.widget().is_destroyed() { item.deselect()?; }
        }
        Ok(())
    }

    pub fn select_first(&self, search_sensitive: bool) -> Result<(), ToolkitError> {
        match self.items().into_iter().find(|i| (!search_sensitive && i.widget().is_visible()) || i.is_selectable()) {
            Some(i) => self.select_item(&i), None => Ok(()),
        }
    }

    pub fn select_last(&self, search_sensitive: bool) -> Result<(), ToolkitError> {
        match self.items().into_iter().rev().find(|i| (!search_sensitive && i.widget().is_visible()) || i.is_selectable()) {
            Some(i) => self.select_item(&i), None => Ok(()),
        }
    }

    pub fn deactivate(&self) -> Result<(), ToolkitError> {
        if self.is_active() { self.0.class.deactivate(self)?; self.0.deactivated.emit(self); }
        Ok(())
    }

    pub fn deactivate_default(&self) -> Result<(), ToolkitError> {
        if self.is_active() {
            self.bump();
            self.0.state.borrow_mut().active = false;
            self.reset_input();
            self.deselect_inner()?;
            self.remove_ordinary_grab()?;
            self.release_seat();
            self.update_mnemonics()?;
        }
        Ok(())
    }

    async fn grab_seat(&self, input: &MenuPopupInput) -> Result<(), ToolkitError> {
        let seat = input.device.as_ref().and_then(GdkDevice::get_seat);
        let Some((win, seat)) = self.widget().get_window().zip(seat) else { return Ok(()); };
        if self.0.seat_grab.borrow().is_some() { return Ok(()); }
        menu_grab_on_window(&seat, &win).await?;
        self.0.seat_grab.replace(Some(seat));
        if !self.is_active() { self.release_seat(); }
        Ok(())
    }

    fn release_seat(&self) {
        if let Some(seat) = self.0.seat_grab.take() {
            for dev in [seat.get_pointer(), seat.get_keyboard()].into_iter().flatten() { let _ = dev.ungrab(0); }
        }
    }

    fn activate_shell(&self) -> Result<(), ToolkitError> {
        if !self.is_active() {
            self.bump();
            self.acquire_ordinary_grab()?;
            self.0.state.borrow_mut().active = true;
        }
        Ok(())
    }

    fn acquire_ordinary_grab(&self) -> Result<bool, ToolkitError> {
        let Some(group) = self.widget().input_window_group()? else { return Ok(false); };
        let existing = self.widget().ordinary_grab_id();
        let added = group.add_owned_grab(&OwnedWidget::new(self.clone())).map_err(menu_native_error)?;
        let token = added.or(existing).filter(|t| group.has_owned_grab(*t)).ok_or_else(stale_err)?;
        if let Some(old) = self.0.ordinary_grab.replace(Some(MenuOrdinaryGrab { group: group.downgrade(), token })) {
            if token != old.token || !old.group.upgrade().is_some_and(|o| o.same_group(&group)) { old.retire(); }
        }
        Ok(added.is_some())
    }

    fn remove_ordinary_grab(&self) -> Result<(), ToolkitError> {
        let grab = self.0.ordinary_grab.borrow_mut().take();
        match grab {
            Some(g) => g.retire(),
            None if self.widget().input_window_group()?.is_some() => { let _ = self.widget().grab_remove()?; }
            None => {}
        }
        Ok(())
    }

    pub fn cancel(&self) -> Result<(), ToolkitError> { self.widget().ensure_live()?; self.0.cancelled.emit(self); self.0.class.cancel(self) }
    pub fn selection_done(&self) { self.0.class.selection_done(self); if !self.widget().is_destroyed() { self.0.selection_done.emit(self); } }

    pub fn activate_item(&self, item: &MenuItem, force_deactivate: bool) -> Result<(), ToolkitError> {
        if !self.contains(item) { return Err(foreign_err()); }
        item.refresh_named_presentation()?;
        if !item.is_selectable() { return Ok(()); }
        let mut shells = Vec::new();
        if force_deactivate || item.0.class.hide_on_activate() {
            let mut cur = Some(self.clone());
            while let Some(s) = cur { cur = s.get_parent_shell(); shells.push(s); }
            for s in &shells { s.deactivate()?; }
        }
        item.activate()?;
        for s in shells { s.selection_done(); }
        Ok(())
    }

    pub fn activate_current(&self, force_hide: bool) -> Result<(), ToolkitError> {
        self.0.activate_current.emit(&MenuActivateCurrent { shell: self.clone(), force_hide });
        self.0.class.activate_current(self, force_hide)
    }

    pub fn activate_current_default(&self, force_hide: bool) -> Result<(), ToolkitError> {
        let Some(item) = self.get_selected_item().filter(MenuItem::is_selectable) else { return Ok(()); };
        match item.get_submenu() {
            Some(sub) => { item.popup_submenu(false)?; sub.shell().select_first(true) }
            None => self.activate_item(&item, force_hide),
        }
    }

    pub fn move_selected(&self, distance: i32) -> Result<bool, ToolkitError> {
        if self.0.move_selected.emit_handled(&MenuMoveSelected { shell: self.clone(), distance }).is_some() { return Ok(true); }
        self.0.class.move_selected(self, distance)
    }

    pub fn move_selected_default(&self, distance: i32) -> Result<(), ToolkitError> {
        if distance == 0 { return Ok(()); }
        let Some(selected) = self.get_selected_item() else { return Ok(()); };
        let mut items = self.items();
        // Adjacent movement is the hot path. Stop at the first eligible row.
        if distance == 1 || distance == -1 {
            let start = items.iter().position(|i| i.id() == selected.id()).ok_or_else(stale_err)?;
            for step in 1..items.len() {
                let idx = if distance > 0 { start + step } else { start + items.len() - step };
                let item = &items[idx % items.len()];
                if item.is_selectable() { return self.select_item(item); }
            }
            return Ok(());
        }
        // Count only eligible rows, with bounded work even for i32::MIN.
        items.retain(MenuItem::is_selectable);
        let Some(start) = items.iter().position(|i| i.id() == selected.id()) else { return Ok(()); };
        let index = (start as i64 + i64::from(distance)).rem_euclid(items.len() as i64);
        self.select_item(&items[index as usize])
    }

    // Escape and the parent arrow must unwind exactly the same popup level.
    fn close_submenu(&self) -> Result<(), ToolkitError> {
        self.deselect()?;
        if let Some(menu) = self.as_menu() {
            if let Some(owner) = menu.popup_parent_item().or_else(|| menu.attached_item()) {
                owner.popdown_submenu()?;
            } else {
                menu.popdown()?;
            }
        }
        Ok(())
    }

    pub fn move_current(&self, direction: MenuDirection) -> Result<(), ToolkitError> {
        self.0.move_current.emit(&MenuMoveCurrent { shell: self.clone(), direction });
        self.0.class.move_current(self, direction)
    }

    fn pack_step(&self, forward: bool) -> i32 { if (self.pack_direction() == MenuPackDirection::LeftToRight) == forward { 1 } else { -1 } }

    pub fn move_current_default(&self, direction: MenuDirection) -> Result<(), ToolkitError> {
        self.set_in_unselectable_item(false);
        let had_sel = self.get_selected_item().is_some();
        let parent = self.get_parent_shell();
        match direction {
            MenuDirection::Previous | MenuDirection::Next => {
                let prev = direction == MenuDirection::Previous;
                self.move_selected(if prev { -1 } else { 1 })?;
                if !had_sel && self.get_selected_item().is_none() {
                    if prev { self.select_last(true)?; } else { self.select_first(true)?; }
                }
            }
            MenuDirection::Parent => {
                if let Some(parent) = parent {
                    if parent.submenu_placement() == self.submenu_placement() {
                        self.close_submenu()?;
                    } else { parent.move_selected(parent.pack_step(false))?; parent.select_submenu_first()?; }
                } else if let Some(sub) = self.get_selected_item().filter(MenuItem::is_selectable).and_then(|i| i.get_submenu()) {
                    if self.submenu_placement() != sub.shell().submenu_placement() { sub.shell().select_last(true)?; }
                }
            }
            MenuDirection::Child => {
                if self.get_selected_item().is_some_and(|i| i.is_selectable()) && self.select_submenu_first()? { return Ok(()); }
                let mut p = parent;
                while let Some(cur) = p {
                    if cur.submenu_placement() != self.submenu_placement() {
                        cur.move_selected(cur.pack_step(true))?;
                        cur.select_submenu_first()?;
                        break;
                    }
                    p = cur.get_parent_shell();
                }
            }
        }
        Ok(())
    }

    fn select_submenu_first(&self) -> Result<bool, ToolkitError> {
        let Some(item) = self.get_selected_item() else { return Ok(false); };
        let Some(sub) = item.get_submenu() else { return Ok(false); };
        item.popup_submenu(false)?;
        sub.shell().select_first(true)?;
        Ok(sub.shell().get_selected_item().is_some())
    }

    fn submenu_placement(&self) -> MenuSubmenuPlacement {
        if self.as_menu().is_some() { MenuSubmenuPlacement::LeftRight } else { MenuSubmenuPlacement::TopBottom }
    }
    fn pack_direction(&self) -> MenuPackDirection {
        self.as_menu_bar().map_or(MenuPackDirection::LeftToRight, |b| b.get_pack_direction())
    }

    pub fn cycle_focus(&self, direction: WidgetFocusDirection) -> Result<(), ToolkitError> {
        self.0.cycle_focus.emit(&MenuCycleFocus { shell: self.clone(), direction });
        if !self.widget().is_destroyed() { self.0.class.cycle_focus(self, direction)?; }
        Ok(())
    }

    pub fn cycle_focus_default(&self, direction: WidgetFocusDirection) -> Result<(), ToolkitError> {
        let mut cur = Some(self.clone());
        while let Some(shell) = cur {
            let bar = shell.as_menu_bar();
            if let Some(bar) = bar { return bar.cycle_focus_default(direction); }
            cur = shell.get_parent_shell();
        }
        Ok(())
    }

    // --- Shell input handling ---

    fn reset_input(&self) {
        self.set_entry_policy(false);
        self.set_in_unselectable_item(false);
        self.set_keyboard_mode(false);
        self.0.pointer.set(MenuPointerState::default());
        self.0.steer.set(None);
    }

    fn set_entry_policy(&self, ignore: bool) { self.0.ignore_enter.set(ignore); }
    fn event_runtime(&self) -> Result<crate::context::EventRuntime, ToolkitError> {
        self.widget().current_event_runtime()?.ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing popup event runtime"))
    }

    fn pointer_event_item(&self, event: &GdkEvent) -> Result<Option<MenuItem>, ToolkitError> {
        let rt = self.event_runtime()?;
        let mut target = rt.get_event_widget(event).or_else(|| rt.current_event_target());
        while let Some(w) = target {
            if let Some(item) = w.menu_item_owner() {
                if !item.widget().shares_state_with(&w) {
                    return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: parent mismatch"));
                }
                return Ok(Some(item));
            }
            target = w.container_parent();
        }
        Ok(None)
    }

    fn hierarchy_contains_item(&self, item: &MenuItem) -> bool {
        let mut p = item.parent_shell();
        while let Some(s) = p { if s.id() == self.id() { return true; } p = s.get_parent_shell(); }
        false
    }

    fn chain_event_item(&self, event: &GdkEvent) -> Result<Option<MenuItem>, ToolkitError> {
        Ok(self.pointer_event_item(event)?.filter(|i| self.hierarchy_contains_item(i)))
    }

    fn handle_button_press(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if let Some(parent) = self.get_parent_shell() { return parent.deliver_menu_event(event); }
        let item = self.chain_event_item(event)?;
        if item.is_none() && self.is_active() { self.cancel()?; return Ok(true); }
        let selectable = item.as_ref().filter(|i| i.is_selectable());
        if let Some(it) = selectable {
            if let Some(p) = it.parent_shell() {
                if p.get_selected_item().as_ref().map(MenuItem::id) != Some(it.id()) && p.submenu_placement() != MenuSubmenuPlacement::TopBottom {
                    p.select_item(it)?;
                }
            }
        }
        let button = event.get_button().unwrap_or(0);
        if !self.is_active() || self.0.pointer.get().button == 0 {
            let was_active = self.is_active();
            let mut ptr = self.0.pointer.get();
            ptr.button = button;
            self.0.pointer.set(ptr);
            if let Some(it) = &item {
                if it.is_selectable() && self.contains(it) && self.get_selected_item().as_ref().map(MenuItem::id) != Some(it.id()) {
                    self.activate_shell()?;
                    let mut ptr = self.0.pointer.get();
                    ptr.button = button;
                    if self.submenu_placement() == MenuSubmenuPlacement::TopBottom {
                        ptr.activation_time = event.get_time();
                        self.0.pointer.set(ptr);
                        self.select_item(it)?;
                    } else { self.0.pointer.set(ptr); }
                }
            } else if !was_active { self.deactivate()?; return Ok(false); }
        } else if self.widget().current_event_runtime()?.as_ref().and_then(|r| r.get_event_widget(event)).is_some_and(|w| w.shares_state_with(&self.widget())) {
            self.deactivate()?;
            self.selection_done();
        }
        if let Some(it) = selectable {
            if let Some(sub) = it.get_submenu().filter(|m| !m.widget().is_visible()) {
                it.popup_submenu(false)?;
                let t = event.get_time();
                let mut ptr = self.0.pointer.get();
                ptr.activated_submenu = true;
                self.0.pointer.set(ptr);
                if let Some(p) = it.parent_shell() {
                    let mut pp = p.0.pointer.get();
                    pp.activated_submenu = true;
                    pp.activation_time = t;
                    p.0.pointer.set(pp);
                }
                let mut sp = sub.shell().0.pointer.get();
                sp.activation_time = t;
                sub.shell().0.pointer.set(sp);
            }
        }
        Ok(true)
    }

    fn handle_button_release(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        let parent = self.get_parent_shell();
        if let Some(p) = &parent {
            let mut ptr = p.0.pointer.get();
            if event.get_time().wrapping_sub(ptr.activation_time) < MENU_SHELL_RELEASE_GUARD_MILLISECONDS {
                ptr.activation_time = 0; p.0.pointer.set(ptr);
                return Ok(true);
            }
        }
        if !self.is_active() { return Ok(true); }
        let mut ptr = self.0.pointer.get();
        let mismatched = ptr.button != 0 && event.get_button() != Some(ptr.button);
        ptr.button = 0;
        self.0.pointer.set(ptr);
        if let (true, Some(p)) = (mismatched, &parent) { return p.deliver_menu_event(event); }
        let item = self.chain_event_item(event)?;
        let mut deactivate = true;
        let ptr = self.0.pointer.get();
        let top_bottom = self.submenu_placement() == MenuSubmenuPlacement::TopBottom;
        if event.get_time().wrapping_sub(ptr.activation_time) > MENU_SHELL_RELEASE_GUARD_MILLISECONDS {
            let sel = self.get_selected_item().as_ref().map(MenuItem::id);
            if let Some(it) = item.as_ref().filter(|i| Some(i.id()) == sel && i.is_selectable()) {
                if let Some(sub) = it.get_submenu() {
                    if !top_bottom || ptr.activated_submenu {
                        let elapsed = sub.0.state.borrow_mut().exact_popup_time.take().map(|t| t.elapsed());
                        if !ptr.activated_submenu && elapsed.is_none_or(|e| e.is_zero() || e > MENU_SUBMENU_POPDOWN_DELAY) {
                            it.popdown_submenu()?;
                        } else { it.select()?; }
                        deactivate = false;
                    }
                } else { self.activate_item(it, true)?; deactivate = false; }
            } else if item.as_ref().is_some_and(|i| !i.is_selectable()) && !top_bottom {
                deactivate = false;
            } else if let Some(p) = &parent {
                self.0.state.borrow_mut().active = true;
                p.deliver_menu_event(event)?;
                deactivate = false;
            }
            let now_sel = self.get_selected_item().as_ref().map(MenuItem::id);
            if item.is_some_and(|i| now_sel == Some(i.id())) && !top_bottom { deactivate = false; }
        } else {
            let mut p = self.0.pointer.get(); p.activation_time = 0; self.0.pointer.set(p);
            deactivate = false;
        }
        if deactivate { self.deactivate()?; self.selection_done(); }
        let mut p = self.0.pointer.get(); p.activated_submenu = false; self.0.pointer.set(p);
        Ok(true)
    }

    fn handle_crossing_event(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        use crate::gdk_event::{GdkCrossingMode, GdkEventPayload, GdkNotifyType};
        let GdkEventPayload::Crossing { pointer, mode, detail, .. } = event.payload() else { return Ok(false); };
        if [GdkCrossingMode::GtkGrab, GdkCrossingMode::GtkUngrab, GdkCrossingMode::StateChanged].iter().any(|c| *c as u32 == *mode) {
            return Ok(true);
        }
        let entering = event.get_event_type() == GdkEventType::EnterNotify;
        if entering && !self.is_active() {
            if self.as_menu_bar().is_some()
                && let Some(item) = self.pointer_event_item(event)?.filter(|i| self.contains(i) && i.is_selectable())
            {
                item.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
                item.widget().queue_draw()?;
            }
            return Ok(true);
        }
        if !entering && !self.widget().is_visible() { return Ok(true); }
        let inferior = *detail == GdkNotifyType::Inferior as u32;
        let Some(item) = self.pointer_event_item(event)? else {
            if let Some(p) = self.get_parent_shell() { p.deliver_menu_event(event)?; }
            return Ok(true);
        };
        if !entering && !self.is_active() {
            if self.as_menu_bar().is_some() && self.contains(&item) && !inferior {
                item.widget().unset_state_flags(WidgetStateFlags::PRELIGHT)?;
                item.widget().queue_draw()?;
            }
            return Ok(true);
        }
        if !item.is_selectable() { self.set_in_unselectable_item(true); return Ok(true); }
        if !self.contains(&item) {
            if let Some(p) = self.get_parent_shell() { p.deliver_menu_event(event)?; }
            return Ok(true);
        }
        let prelight = item.widget().get_state_flags().contains(WidgetStateFlags::PRELIGHT);
        if entering {
            if self.0.ignore_enter.get() || inferior { return Ok(true); }
            let already_sel = self.get_selected_item().as_ref().map(MenuItem::id) == Some(item.id());
            if !already_sel {
                if self.steer_holds_submenu(event, &item)? { return Ok(true); }
                self.select_item(&item)?;
            }
            let buttons = crate::gdk_event::GDK_BUTTON1_MASK | crate::gdk_event::GDK_BUTTON2_MASK | crate::gdk_event::GDK_BUTTON3_MASK;
            let sub = item.get_submenu();
            if pointer.state & buttons != 0 && sub.is_some() {
                let mut s = self.0.pointer.get(); s.activated_submenu = true; self.0.pointer.set(s);
                if event.get_source_device().is_some_and(|d| d.get_source() == GdkInputSource::Touchscreen) && sub.is_some_and(|m| !m.widget().is_visible()) {
                    item.popup_submenu(true)?;
                }
            }
        } else if self.get_selected_item().as_ref().map(MenuItem::id) == Some(item.id()) && item.get_submenu().is_none() {
            if !inferior && prelight { self.deselect()?; }
        } else if let Some(p) = self.get_parent_shell() { p.deliver_menu_event(event)?; }
        Ok(true)
    }

    fn steer_holds_submenu(&self, event: &GdkEvent, hovered: &MenuItem) -> Result<bool, ToolkitError> {
        let Some(sel) = self.get_selected_item() else { self.0.steer.set(None); return Ok(false); };
        if sel.id() == hovered.id() || !sel.submenu_is_mapped() {
            self.0.steer.set(None);
            return Ok(false);
        }
        let Some(mut steer) = self.0.steer.get() else { return Ok(false); };
        let Ok(rt) = self.event_runtime() else { return Ok(false); };
        let Ok(pt) = rt.event_coordinates().point(event, &self.widget()) else { return Ok(false); };
        if steer.contains_advancing(pt.x, pt.y, std::time::Instant::now()) {
            self.0.steer.set(Some(steer));
            Ok(true)
        } else {
            self.0.steer.set(None);
            Ok(false)
        }
    }

    fn handle_motion_event(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if event.get_event_type() != GdkEventType::MotionNotify || self.as_menu().is_none() { return Ok(false); }
        let Some(item) = self.pointer_event_item(event)?.filter(|i| self.contains(i)) else { return Ok(false); };
        if let Some(sel) = self.get_selected_item().filter(|s| s.submenu_is_mapped())
            && let Ok(rt) = self.event_runtime()
            && let Ok(pt) = rt.event_coordinates().point(event, &self.widget())
        {
            if sel.id() == item.id() {
                let opening_right = sel.0.submenu_direction.get() == MenuSubmenuDirection::Right;
                let menu_w = f64::from(self.widget().allocation().width.max(1));
                let sel_a = sel.widget().allocation();
                let sub_h = sel.get_submenu().map_or(160.0, |m| {
                    let ah = m.widget().allocation().height;
                    if ah > 0 { f64::from(ah) } else { f64::from(m.widget().preferred_axis(WidgetLayoutAxis::Vertical, -1).map_or(160, |s| s.natural.max(32))) }
                });
                let y0 = f64::from(sel_a.y).min(pt.y) - 16.0;
                let y1 = f64::from(sel_a.y) + sub_h + 16.0;
                self.0.steer.set(Some(MenuSubmenuSteer {
                    origin: [pt.x, pt.y],
                    last_x: pt.x,
                    edge_x: if opening_right { menu_w } else { 0.0 },
                    edge_y0: y0,
                    edge_y1: y1,
                    opening_right,
                    until: std::time::Instant::now() + MENU_SUBMENU_STEER_WINDOW,
                }));
            } else if let Some(mut steer) = self.0.steer.get() {
                if steer.contains_advancing(pt.x, pt.y, std::time::Instant::now()) {
                    self.0.steer.set(Some(steer));
                    return Ok(true);
                }
                self.0.steer.set(None);
                if item.is_selectable() { self.select_item(&item)?; }
                return Ok(true);
            }
        }
        if !item.is_selectable() { self.select_item(&item)?; return Ok(false); }
        if !self.0.ignore_enter.get() { return Ok(false); }
        let pt = self.event_runtime()?.event_coordinates().point(event, &item.widget()).map_err(menu_native_error)?;
        self.set_entry_policy(false);
        let a = item.widget().allocation();
        if pt.x < 0.0 || pt.y < 0.0 || pt.x >= f64::from(a.width) || pt.y >= f64::from(a.height) { return Ok(false); }
        self.deliver_menu_event(&event.enter_from_motion().map_err(menu_native_error)?)
    }

    fn deliver_menu_event(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        let prev = self.0.delivering.replace(true);
        let handled = self.widget().emit_event(event, false);
        self.0.delivering.set(prev);
        if handled || self.widget().is_destroyed() { return Ok(handled); }
        self.handle_input_event(event)
    }

    fn handle_input_event(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if let Some(slider) = self.slider() && slider.input(event)? { return Ok(true); }
        match event.get_event_type() {
            GdkEventType::Scroll => self.as_menu().map_or(Ok(false), |m| m.handle_scroll_event(event)),
            GdkEventType::EnterNotify | GdkEventType::LeaveNotify => self.handle_crossing_event(event),
            GdkEventType::MotionNotify => self.handle_motion_event(event),
            GdkEventType::ButtonPress => self.handle_button_press(event),
            GdkEventType::ButtonRelease => self.handle_button_release(event),
            GdkEventType::GrabBroken => { self.cancel()?; Ok(true) }
            _ => self.handle_key_event(event),
        }
    }

    pub fn handle_key_event(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if event.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        self.widget().ensure_interactive()?;
        if !self.is_active() && let Some(slider) = self.slider() && slider.key(event)? { return Ok(true); }
        self.set_keyboard_mode(true);
        let mods = event.get_state().unwrap_or(0) & crate::accelerator::ACCEL_MODIFIER_MASK & !(crate::accelerator::ACCEL_LOCK | crate::accelerator::ACCEL_MOD2);
        let Some(key) = event.get_keyval() else { return Ok(false); };
        let is_key = |names: &[&str]| names.iter().any(|n| key == crate::keysym::keyval_from_name(n));
        // Escape belongs to the innermost popup, even before its first selection.
        if mods == 0 && is_key(&["Escape"]) {
            if self.as_menu().is_some() && self.get_parent_shell().is_some_and(|p| p.submenu_placement() == self.submenu_placement()) {
                self.close_submenu()?;
            } else {
                self.cancel()?;
            }
            return Ok(true);
        }
        if self.0.state.borrow().selected.is_none() && !self.0.in_unselectable_item.get() {
            if let Some(parent) = self.get_parent_shell() {
                let rt = self.widget().current_event_runtime()?;
                let _scope = rt.as_ref().map(|r| parent.widget().scope_event_runtime(r)).transpose()?;
                return parent.deliver_menu_event(event);
            }
        }
        if is_key(&["F10"]) && mods & !crate::accelerator::ACCEL_SHIFT == 0 {
            self.cycle_focus(if mods == 0 { WidgetFocusDirection::TabForward } else { WidgetFocusDirection::TabBackward })?;
            return Ok(true);
        }
        if mods != 0 { return Ok(false); }
        if let Some(menu) = self.as_menu() {
            use crate::range::RangeAction as A;
            let action = if is_key(&["Home", "KP_Home"]) { Some(A::Start) }
                else if is_key(&["End", "KP_End"]) { Some(A::End) }
                else if is_key(&["Page_Up", "KP_Page_Up"]) { Some(A::PageUp) }
                else if is_key(&["Page_Down", "KP_Page_Down"]) { Some(A::PageDown) }
                else { None };
            if action.is_some() { menu.move_scroll_default(action)?; return Ok(true); }
        }
        if is_key(&["Home", "KP_Home"]) { self.select_first(true)?; return Ok(true); }
        if is_key(&["End", "KP_End"]) { self.select_last(true)?; return Ok(true); }
        let bar = self.as_menu_bar().is_some();
        let (v, h) = if bar { ((MenuDirection::Parent, MenuDirection::Child), (MenuDirection::Previous, MenuDirection::Next)) }
            else { ((MenuDirection::Previous, MenuDirection::Next), (MenuDirection::Parent, MenuDirection::Child)) };
        let dir = if is_key(&["Up", "KP_Up"]) { Some(v.0) } else if is_key(&["Down", "KP_Down"]) { Some(v.1) }
            else if is_key(&["Left", "KP_Left"]) { Some(h.0) } else if is_key(&["Right", "KP_Right"]) { Some(h.1) } else { None };
        if let Some(d) = dir { self.move_current(d)?; return Ok(true); }
        let force_hide = if is_key(&["Return", "ISO_Enter", "KP_Enter"]) { true }
            else if is_key(&["space", "KP_Space"]) { false }
            else {
                if !self.widget().setting_boolean("gtk-enable-mnemonics", true) { return Ok(false); }
                return self.widget().activate_mnemonic_target(key).map_err(ToolkitError::from);
            };
        self.activate_current(force_hide)?;
        Ok(true)
    }

    pub fn take_class_error(&self) -> Option<ToolkitError> { self.0.class_error.take() }

    crate::signal_methods! {
        pub connect connect_insert(&MenuInsert) => [0.inserted];
        pub connect connect_deactivate(&MenuShell) => [0.deactivated];
        pub connect connect_cancel(&MenuShell) => [0.cancelled];
        pub connect connect_selection_done(&MenuShell) => [0.selection_done];
        pub connect connect_activate_current(&MenuActivateCurrent) => [0.activate_current];
        pub connect connect_cycle_focus(&MenuCycleFocus) => [0.cycle_focus];
        pub connect connect_move_current(&MenuMoveCurrent) => [0.move_current];
        pub connect_ret connect_move_selected(&MenuMoveSelected, bool) => [0.move_selected];
    }

    pub fn connect_take_focus_changed(&self, cb: impl Fn(&MenuShell) + 'static) -> Result<HandlerId, ToolkitError> {
        let weak = self.downgrade();
        let h = self.widget().connect_notify_details(&["take-focus"], move |_| { if let Some(s) = weak.upgrade() { cb(&s); } });
        self.0.take_focus_handlers.borrow_mut().push(h);
        Ok(h)
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        let mut th = self.0.take_focus_handlers.borrow_mut();
        if let Some(idx) = th.iter().position(|h| *h == handler) { th.remove(idx); drop(th); return self.widget().disconnect_notify(handler); }
        drop(th);
        self.0.inserted.disconnect(handler) || self.0.deactivated.disconnect(handler)
            || self.0.cancelled.disconnect(handler) || self.0.selection_done.disconnect(handler)
            || self.0.activate_current.disconnect(handler) || self.0.move_current.disconnect(handler)
            || self.0.move_selected.disconnect(handler) || self.0.cycle_focus.disconnect(handler)
    }
}

fn menu_popup_input(widget: &WidgetState, trigger: Option<&GdkEvent>) -> Result<MenuPopupInput, ToolkitError> {
    let rt = widget.current_event_runtime()?;
    let ev = rt.as_ref().and_then(crate::context::EventRuntime::get_current_event);
    let src = trigger.or(ev.as_ref());
    let (dev, seat, screen) = (src.and_then(GdkEvent::get_device), src.and_then(GdkEvent::get_seat), src.and_then(GdkEvent::get_screen));
    let prefer_bound_default = src.is_some() && dev.is_none() && seat.is_none() && screen.is_none();
    let device = dev.or_else(|| match &seat {
        Some(s) => s.get_pointer(),
        None => screen.as_ref().and_then(|s| s.display().native_display()).and_then(|d| d.get_default_seat()).and_then(|s| s.get_pointer()),
    });
    Ok(MenuPopupInput {
        current_kind: ev.as_ref().map(GdkEvent::get_event_type),
        button: src.and_then(GdkEvent::get_button).unwrap_or(0),
        activation_time: src.map_or(0, GdkEvent::get_time),
        device,
        current_device: rt.as_ref().and_then(crate::context::EventRuntime::get_current_event_device),
        current_source_device: ev.as_ref().and_then(GdkEvent::get_source_device),
        touch_first_checked: Cell::new(false),
        keyboard_mode_initialized: Cell::new(false),
        runtime: rt.as_ref().map(crate::context::EventRuntime::downgrade),
        prefer_bound_default,
    })
}

struct MenuItemCrossingController(WeakMenuItem);
impl crate::event_controller::EventControllerClass for MenuItemCrossingController {
    fn handle_event(&self, _: &crate::event_controller::EventController, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        if !matches!(ev.get_event_type(), GdkEventType::EnterNotify | GdkEventType::LeaveNotify) { return Ok(false); }
        let (Some(item), Some(parent)) = (self.0.upgrade(), self.0.upgrade().and_then(|i| i.parent_shell())) else { return Ok(false); };
        parent.deliver_menu_event(ev).map_err(|e| { item.0.class_error.set(Some(e)); ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: invalid event") })
    }
}

struct MenuShellInputController(WeakMenuShell);
impl crate::event_controller::EventControllerClass for MenuShellInputController {
    fn handle_event(&self, _: &crate::event_controller::EventController, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let Some(shell) = self.0.upgrade() else { return Ok(false); };
        if shell.0.delivering.get() { return Ok(false); }
        shell.handle_input_event(ev).map_err(|e| { shell.0.class_error.set(Some(e)); ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: invalid event") })
    }
}

pub const DEFAULT_MENU_POPUP_DELAY_MILLISECONDS: u32 = 225;
const MENU_BAR_POPUP_DELAY_MILLISECONDS: u32 = 0;

struct MenuEnvironmentInner {
    accelerator_map: AcceleratorMap,
    popup_delay: Cell<u32>,
    image_provider: Option<Rc<dyn crate::image::ImageIconProvider>>,
    windows: RefCell<crate::window_group::WindowEnvironment>,
}

#[derive(Clone)]
pub struct MenuEnvironment(Rc<MenuEnvironmentInner>);
impl Default for MenuEnvironment {
    fn default() -> Self { Self::with_accelerators(&AcceleratorMap::new(AcceleratorPolicy::default()), None) }
}
impl MenuEnvironment {
    pub fn with_image_provider(provider: Rc<dyn crate::image::ImageIconProvider>) -> Self {
        Self::with_accelerators(&AcceleratorMap::new(AcceleratorPolicy::default()), Some(provider))
    }
    pub fn with_accelerators(map: &AcceleratorMap, provider: Option<Rc<dyn crate::image::ImageIconProvider>>) -> Self {
        Self(Rc::new(MenuEnvironmentInner {
            accelerator_map: map.clone(), popup_delay: Cell::new(DEFAULT_MENU_POPUP_DELAY_MILLISECONDS),
            image_provider: provider, windows: RefCell::new(crate::window_group::WindowEnvironment::new()),
        }))
    }
    pub fn window_environment(&self) -> crate::window_group::WindowEnvironment { self.0.windows.borrow().clone() }
    pub fn set_window_environment(&self, env: &crate::window_group::WindowEnvironment) { self.0.windows.replace(env.clone()); }
    pub fn accelerator_map(&self) -> AcceleratorMap { self.0.accelerator_map.clone() }
    pub fn image_provider(&self) -> Option<Rc<dyn crate::image::ImageIconProvider>> { self.0.image_provider.clone() }
    pub fn popup_delay_milliseconds(&self) -> u32 { self.0.popup_delay.get() }
    pub fn set_popup_delay_milliseconds(&self, delay: u32) { self.0.popup_delay.set(delay); }
    pub fn get_for_attach_widget(&self, widget: &WidgetState) -> Vec<Menu> { widget.attached_menus() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuProperty {
    AttachWidget, Active, AccelGroup, AccelPath, Monitor, ReserveToggleSize,
    Attachments, AnchorHints, RectAnchorDx, RectAnchorDy, MenuTypeHint,
}

#[derive(Clone)]
pub enum MenuPropertyValue {
    Widget(Option<WidgetState>),
    Group(Option<AcceleratorGroup>),
    Text(Option<String>),
    AnchorHints(GdkAnchorHints),
    Integer(i32),
    TypeHint(GdkWindowTypeHint),
    Boolean(bool),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuPopupPolicy {
    pub anchor_hints: GdkAnchorHints,
    pub rect_anchor_dx: i32,
    pub rect_anchor_dy: i32,
    pub menu_type_hint: GdkWindowTypeHint,
}

impl Default for MenuPopupPolicy {
    fn default() -> Self {
        Self {
            anchor_hints: GdkAnchorHints::FLIP.union(GdkAnchorHints::SLIDE).union(GdkAnchorHints::RESIZE),
            rect_anchor_dx: 0, rect_anchor_dy: 0, menu_type_hint: GdkWindowTypeHint::PopupMenu,
        }
    }
}

impl MenuPopupPolicy {
    pub(crate) async fn place_window(
        &self,
        window: &GdkWindow,
        screen: &crate::gdk_desktop::GdkNativeScreen,
        rect: GdkRectangle,
        rect_anchor: GdkGravity,
        menu_anchor: GdkGravity,
    ) -> Result<(), ToolkitError> {
        window.ensure_native()?;
        if window.get_display() != screen.get_display() {
            return Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidArgument, "gdk window: wrong display"));
        }
        window.set_type_hint(self.menu_type_hint).await?;
        window.move_to_rect(rect, rect_anchor, menu_anchor, self.anchor_hints, self.rect_anchor_dx, self.rect_anchor_dy).await
    }
}

#[derive(Clone)]
pub struct MenuDetach { pub menu: MenuId, pub widget: WidgetState }
pub type MenuDetacher = Rc<dyn Fn(&MenuDetach)>;

struct AttachedMenuItem { id: MenuItemId, weak: WeakMenuItem }
struct MenuAttachmentToplevel { window: WeakWindow, binding: OwnerId, handler: HandlerId }
impl Drop for MenuAttachmentToplevel {
    fn drop(&mut self) { if let Some(w) = self.window.upgrade() { w.disconnect_property_notify(self.handler); } }
}

struct MenuAttachment {
    menu: MenuId,
    identity: OwnerId,
    widget: WeakWidgetState,
    item: Option<AttachedMenuItem>,
    detacher: Option<MenuDetacher>,
    handler: HandlerId,
    toplevel: Option<MenuAttachmentToplevel>,
}
impl Drop for MenuAttachment {
    fn drop(&mut self) {
        self.toplevel.take();
        if let Some(w) = self.widget.upgrade() {
            w.disconnect_changed(self.handler);
            w.unregister_attached_menu(self.menu, self.identity);
        }
    }
}

pub(crate) fn menu_native_error(error: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Menu, ErrorKind::Native, format!("menu: native: {:?}", MenuErrorCause::new(error)))
}
fn menu_class_error(menu: &Menu, error: ToolkitError) { menu.shell().0.class_error.set(Some(error)); }

async fn menu_grab_on_window(seat: &GdkSeat, window: &GdkWindow) -> Result<(), ToolkitError> {
    seat.ensure_native_grab_window(window).map_err(menu_native_error)?;
    let status = seat.grab(window, MENU_NATIVE_GRAB_CAPABILITIES, true, None, None, None).await.map_err(menu_native_error)?;
    if status != crate::gdk_device::GdkGrabStatus::Success { return Err(menu_err(ErrorKind::Native, "menu: native rejected")); }
    Ok(())
}

struct MenuNativeRegistration { runtime: crate::context::WeakEventRuntime, window: GdkDeviceWindow, admission: OwnerId }
impl MenuNativeRegistration {
    fn new(runtime: &crate::context::EventRuntime, window: &GdkWindow) -> Result<Self, ToolkitError> {
        let win = GdkDeviceWindow::new(&window.get_display(), u64::from(window.native_window().id())).map_err(menu_native_error)?;
        let admission = runtime.event_coordinates().registration_identity(&win).map_err(menu_native_error)?;
        Ok(Self { runtime: runtime.downgrade(), window: win, admission })
    }
}
impl Drop for MenuNativeRegistration {
    fn drop(&mut self) { if let Some(rt) = self.runtime.upgrade() { rt.unregister_native_admission(&self.window, self.admission); } }
}

struct MenuGrabTransfer {
    window: GdkWindow,
    menu: WeakMenu,
    input: Rc<MenuPopupInput>,
    epoch: OwnerId,
    registered: bool,
    registration: Option<MenuNativeRegistration>,
}
impl Drop for MenuGrabTransfer {
    fn drop(&mut self) {
        self.registration.take();
        if self.registered {
            if let Some(m) = self.menu.upgrade().filter(|m| !m.widget().is_destroyed()) {
                if let Err(e) = m.widget().unregister_window(&self.window) { menu_class_error(&m, menu_native_error(e)); }
            }
        }
        let _ = self.window.destroy_queued();
    }
}

struct MenuGrabHandoff {
    window: GdkWindow,
    input: Rc<MenuPopupInput>,
    epoch: OwnerId,
    retired: Cell<bool>,
    registration: RefCell<Option<MenuNativeRegistration>>,
}
impl MenuGrabHandoff {
    fn current_for(&self, menu: &Menu, t: &MenuGrabTransfer) -> bool {
        !self.retired.get() && self.epoch == t.epoch && Rc::ptr_eq(&self.input, &t.input)
            && !self.window.is_destroyed() && menu.widget().get_window().is_some_and(|w| w.shares_object_with(&self.window))
    }
    fn retire(&self) {
        if self.retired.replace(true) { return; }
        let _ = self.window.hide_queued();
        self.registration.borrow_mut().take();
    }
}
impl Drop for MenuGrabHandoff { fn drop(&mut self) { self.retire(); } }

struct MenuGrabHandoffGuard<'a> { popup: &'a MenuNativePopup, role: Option<Rc<MenuGrabHandoff>>, committed: bool }
impl Drop for MenuGrabHandoffGuard<'_> {
    fn drop(&mut self) {
        if self.committed { return; }
        if let Some(role) = self.role.take() {
            let cur = {
                let mut slot = self.popup.0.grab_handoff.borrow_mut();
                slot.as_ref().is_some_and(|c| Rc::ptr_eq(c, &role)).then(|| slot.take()).flatten()
            };
            role.retire();
            drop(cur);
        }
    }
}

#[derive(Clone, Copy)]
pub struct MenuNativePopupAnchor {
    pub rect: GdkRectangle,
    pub rect_anchor: GdkGravity,
    pub menu_anchor: GdkGravity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuPosition { pub x: i32, pub y: i32, pub push_in: bool }
pub type MenuPositionFunc = Rc<dyn Fn(&Menu) -> MenuPosition>;

#[derive(Clone)]
enum MenuPopupPlacement {
    Rect(MenuNativePopupAnchor),
    Widget { widget: WeakWidgetState, widget_anchor: GdkGravity, menu_anchor: GdkGravity },
    Pointer,
    LegacyPointer,
    Function(MenuPositionFunc),
}

#[derive(Clone)]
pub struct MenuNativePopup(Rc<MenuNativePopupInner>);
crate::impl_rc_handle!(MenuNativePopup => MenuNativePopupInner);
pub type WeakMenuNativePopup = crate::handle::WeakHandle<MenuNativePopup>;

#[doc(hidden)]
pub struct MenuNativePopupInner {
    menu: WeakMenu,
    binding: OwnerId,
    native: crate::window::WindowNative,
    origin_parent: Option<WeakWindow>,
    context: crate::context::WeakMainContext,
    generation: Cell<OwnerId>,
    suspended: Cell<Option<OwnerId>>,
    task: Cell<Option<crate::context::TaskId>>,
    active_tasks: RefCell<BTreeSet<crate::context::TaskId>>,
    base_handler: Cell<Option<HandlerId>>,
    focus_handler: Cell<Option<HandlerId>>,
    menu_handler: Cell<Option<HandlerId>>,
    placement_handler: Cell<Option<HandlerId>>,
    scale_handler: Cell<Option<HandlerId>>,
    anchor_watch: RefCell<Option<MenuPopupAnchorWatch>>,
    anchor_epoch: Cell<OwnerId>,
    placement: RefCell<Option<MenuPopupPlacement>>,
    scroll_pending: Cell<bool>,
    input: RefCell<Option<Rc<MenuPopupInput>>>,
    grab_transfer: RefCell<Option<MenuGrabTransfer>>,
    grab_handoff: RefCell<Option<Rc<MenuGrabHandoff>>>,
    grab_epoch: Cell<OwnerId>,
    placements: Cell<u64>,
    placement_waker: RefCell<Option<std::task::Waker>>,
    applied_transient: Cell<Option<Option<u32>>>,
}

struct MenuPlacementWait { popup: Weak<MenuNativePopupInner>, from: u64 }
impl std::future::Future for MenuPlacementWait {
    type Output = ();
    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        let Some(p) = self.popup.upgrade() else { return std::task::Poll::Ready(()); };
        if p.task.get().is_none() || p.placements.get() != self.from { return std::task::Poll::Ready(()); }
        p.placement_waker.replace(Some(cx.waker().clone()));
        std::task::Poll::Pending
    }
}
fn wake_placement_wait(p: &MenuNativePopupInner) { if let Some(w) = p.placement_waker.take() { w.wake(); } }

struct MenuPopupAnchorWatch {
    widget: Option<(WeakWidgetState, HandlerId, HandlerId, HandlerId)>,
    parent_backdrop: Option<(WeakWidgetState, HandlerId)>,
    windows: Vec<(GdkWindow, HandlerId)>,
    screen: Option<(crate::gdk_desktop::GdkNativeScreen, HandlerId)>,
}
impl Drop for MenuPopupAnchorWatch {
    fn drop(&mut self) {
        if let Some((w, a, c, m)) = self.widget.take() {
            if let Some(w) = w.upgrade() { w.disconnect_size_allocate(a); w.disconnect_changed(c); w.disconnect_mapping_changed(m); }
        }
        if let Some((p, h)) = self.parent_backdrop.take() { if let Some(p) = p.upgrade() { p.disconnect_state_flags_changed(h); } }
        for (w, h) in &self.windows { w.disconnect_event(*h); }
        if let Some((s, h)) = self.screen.take() { s.disconnect(h); }
    }
}

struct MenuNativePopupRun { popup: Weak<MenuNativePopupInner>, task: crate::context::TaskId }
impl Drop for MenuNativePopupRun {
    fn drop(&mut self) {
        if let Some(p) = self.popup.upgrade() {
            if p.task.get() == Some(self.task) { p.task.set(None); }
            p.active_tasks.borrow_mut().remove(&self.task);
            wake_placement_wait(&p);
        }
    }
}

impl Drop for MenuNativePopupInner {
    fn drop(&mut self) {
        let nw = self.native.native_window();
        if let Some(h) = self.scale_handler.take() { nw.disconnect_scale_changed(h); }
        if let Some(h) = self.placement_handler.take() { nw.disconnect_moved_to_rect(h); }
        if let Some(menu) = self.menu.upgrade() {
            if menu.0.native_popup_binding.get() == Some(self.binding) {
                menu.retire_popup_attachment(self.binding);
                menu.0.native_popup_binding.set(None);
            }
            if menu.0.native_popup.borrow().as_ptr() == self as *const Self { *menu.0.native_popup.borrow_mut() = Weak::new(); }
            if let Some(h) = self.base_handler.take() { menu.widget().disconnect_changed(h); }
            if let Some(h) = self.focus_handler.take() { menu.shell().disconnect(h); }
            if let Some(h) = self.menu_handler.take() { menu.widget().disconnect_notify(h); }
        }
        if let Some(task) = self.task.take() { if let Some(cx) = self.context.upgrade() { cx.cancel(task); } }
        if let Some(ho) = self.grab_handoff.get_mut().take() { ho.retire(); }
        self.grab_transfer.get_mut().take();
    }
}

fn adopt_popup_menu(owner: &Window, menu: &Menu) -> Result<(), ToolkitError> {
    match owner.child() {
        Some(c) if !c.widget_state().shares_state_with(&menu.widget()) => Err(foreign_err()),
        Some(_) => Ok(()),
        None => { menu.leave_toplevel_for(owner)?; menu.adopt_into(owner) }
    }
}

fn observe_popup(weak: &Weak<MenuNativePopupInner>) { if let Some(p) = weak.upgrade() { MenuNativePopup(p).queue_observation(); } }

fn flip_popup_anchor(a: MenuNativePopupAnchor, rtl: bool) -> MenuNativePopupAnchor {
    if !rtl { return a; }
    MenuNativePopupAnchor { rect: a.rect, rect_anchor: a.rect_anchor.flipped_horizontal(), menu_anchor: a.menu_anchor.flipped_horizontal() }
}

fn widget_popup_anchor(widget: &WidgetState, parent: &Window, widget_anchor: GdkGravity, menu_anchor: GdkGravity) -> Result<MenuNativePopupAnchor, ToolkitError> {
    let (x, y) = widget.translate_coordinates(&parent.widget(), 0, 0)?.ok_or_else(foreign_err)?;
    let a = widget.allocation();
    let anchor = MenuNativePopupAnchor { rect: GdkRectangle { x, y, width: a.width, height: a.height }, rect_anchor: widget_anchor, menu_anchor };
    Ok(flip_popup_anchor(anchor, widget.direction() == WidgetLayoutDirection::RightToLeft))
}

impl MenuNativePopup {
    pub fn bind(menu: &Menu, native: &crate::window::WindowNative, context: &crate::context::MainContext) -> Result<Self, ToolkitError> {
        if menu.0.native_popup_binding.get().is_some() { return Err(menu_err(ErrorKind::AlreadyAttached, "menu: already attached")); }
        let owner = native.owner();
        if owner.get_window_type() != crate::window::WindowType::Popup || owner.titlebar().is_some() { return Err(prop_err()); }
        adopt_popup_menu(&owner, menu)?;
        let binding = OwnerId::new();
        let popup = Self(Rc::new(MenuNativePopupInner {
            menu: menu.downgrade(), binding, native: native.clone(),
            origin_parent: owner.transient_for().map(|p| p.downgrade()), context: context.downgrade(),
            generation: Cell::new(OwnerId::new()), suspended: Cell::new(None), task: Cell::new(None),
            active_tasks: RefCell::new(BTreeSet::new()), base_handler: Cell::new(None),
            focus_handler: Cell::new(None), menu_handler: Cell::new(None), placement_handler: Cell::new(None),
            scale_handler: Cell::new(None), anchor_watch: RefCell::new(None), anchor_epoch: Cell::new(OwnerId::new()),
            placement: RefCell::new(None), scroll_pending: Cell::new(false), input: RefCell::new(None),
            grab_transfer: RefCell::new(None), grab_handoff: RefCell::new(None), grab_epoch: Cell::new(OwnerId::new()),
            placements: Cell::new(0), placement_waker: RefCell::new(None), applied_transient: Cell::new(None),
        }));
        let (w1, w2, w3, w4, w5) = (Rc::downgrade(&popup.0), Rc::downgrade(&popup.0), Rc::downgrade(&popup.0), Rc::downgrade(&popup.0), Rc::downgrade(&popup.0));
        popup.0.base_handler.set(Some(menu.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Visible(_) | WidgetChange::Destroyed) { observe_popup(&w1); }
        })?));
        popup.0.focus_handler.set(Some(menu.shell().connect_take_focus_changed(move |_| observe_popup(&w2))?));
        popup.0.menu_handler.set(Some(menu.widget().connect_notify(Some("monitor"), move |_| observe_popup(&w3))));
        popup.0.placement_handler.set(Some(native.native_window().connect_moved_to_rect(move |ev| {
            let Some(p) = w4.upgrade().map(MenuNativePopup) else { return; };
            if !p.wants_visible() || p.check(p.0.generation.get(), true).is_err() { return; }
            if let Some(m) = p.0.menu.upgrade() {
                m.popped_up(MenuPoppedUpGeometry {
                    flipped_rect: Some(ev.flipped_rect), final_rect: Some(ev.final_rect),
                    flipped_x: ev.flipped_x, flipped_y: ev.flipped_y, request: Some(ev.request),
                });
            }
            p.0.placements.set(p.0.placements.get() + 1);
            wake_placement_wait(&p.0);
        })));
        popup.0.scale_handler.set(Some(native.native_window().connect_scale_changed(move |_| {
            if w5.upgrade().map(MenuNativePopup).is_some_and(|p| p.wants_visible()) { observe_popup(&w5); }
        })));
        menu.0.native_popup_binding.set(Some(binding));
        *menu.0.native_popup.borrow_mut() = Rc::downgrade(&popup.0);
        if let Some(id) = menu.attachment_identity() { menu.link_popup_attachment(id)?; }
        popup.request_synchronization()?;
        Ok(popup)
    }

    pub fn downgrade(&self) -> WeakMenuNativePopup { crate::handle::RcHandle::downgrade(self) }
    pub fn native(&self) -> crate::window::WindowNative { self.0.native.clone() }
    fn retire_anchor_watch(&self) { self.0.anchor_epoch.set(OwnerId::new()); self.0.anchor_watch.borrow_mut().take(); }

    fn watch_anchor(&self, parent: Option<&Window>) -> Result<(), ToolkitError> {
        self.retire_anchor_watch();
        let epoch = self.0.anchor_epoch.get();
        let (wr, wc) = (Rc::downgrade(&self.0), Rc::downgrade(&self.0));
        let reposition = Rc::new(move || {
            if let Some(p) = wr.upgrade().map(MenuNativePopup) {
                if p.0.anchor_epoch.get() == epoch && p.wants_visible() { p.queue_observation(); }
            }
        });
        let close = Rc::new(move || {
            if let Some(p) = wc.upgrade().map(MenuNativePopup) {
                if p.0.anchor_epoch.get() == epoch && p.wants_visible() {
                    if let Some(m) = p.0.menu.upgrade() {
                        let _ = m.shell().deactivate();
                        if let Err(e) = m.popdown() { menu_class_error(&m, e); }
                    }
                }
            }
        });
        let anchor = match self.0.placement.borrow().as_ref() {
            Some(MenuPopupPlacement::Widget { widget, .. }) => widget.upgrade(),
            _ => parent.map(Window::widget),
        };
        let mut wins = Vec::new();
        if let Some(w) = parent.and_then(|p| p.widget().get_window()) { wins.push(w); }
        if let Some(w) = anchor.as_ref().and_then(WidgetState::get_window) {
            if !wins.iter().any(|k| k.shares_object_with(&w)) { wins.push(w); }
        }
        let parent_nid = parent.and_then(|p| p.widget().get_window()).map(|w| w.native_window().id());
        let windows = wins.into_iter().map(|w| {
            let (cb, blur, prev, src) = (reposition.clone(), close.clone(), Cell::new(None), w.native_window().id());
            let h = w.connect_event(move |ev| match ev.kind {
                crate::x11::X11EventKind::Configure { window, geometry, .. } if window == src && prev.replace(Some(geometry)) != Some(geometry) => cb(),
                crate::x11::X11EventKind::Focus { window, focused: false, mode, .. } if parent_nid == Some(window) && window == src && !matches!(mode, 1 | 2 | 4 | 5) => blur(),
                _ => {}
            });
            (w, h)
        }).collect();
        let parent_backdrop = parent.map(|p| -> Result<_, ToolkitError> {
            let (pw, blur) = (p.widget(), close.clone());
            let h = pw.connect_state_flags_changed(move |c| {
                if c.current.contains(WidgetStateFlags::BACKDROP) && !c.previous.contains(WidgetStateFlags::BACKDROP) { blur(); }
            })?;
            Ok((pw.downgrade(), h))
        }).transpose()?;
        let widget = anchor.map(|a| -> Result<_, ToolkitError> {
            let (cb, prev, target) = (reposition.clone(), Cell::new((a.allocation(), a.get_scale_factor().ok())), a.downgrade());
            let alloc = a.connect_size_allocate(move |_| {
                if let Some(a) = target.upgrade() {
                    let cur = (a.allocation(), a.get_scale_factor().ok());
                    if prev.replace(cur) != cur { cb(); }
                }
            })?;
            let c1 = close.clone();
            let chg = a.connect_changed(move |c| {
                if matches!(c, WidgetChange::Destroyed) || matches!(c, WidgetChange::Visible(v) | WidgetChange::ChildVisible(v) if !v.current) { c1(); }
            })?;
            let map = a.connect_mapping_changed(move |c| { if !c.current { close(); } })?;
            Ok((a.downgrade(), alloc, chg, map))
        }).transpose()?;
        let screen = parent.and_then(Window::get_screen).or_else(|| self.0.native.owner().get_screen())
            .map(|s| { let h = s.connect_monitors_changed(move |_| reposition()); (s, h) });
        self.0.anchor_watch.replace(Some(MenuPopupAnchorWatch { widget, parent_backdrop, windows, screen }));
        Ok(())
    }

    fn resolve_popup_input(&self, mut input: MenuPopupInput) -> Result<Rc<MenuPopupInput>, ToolkitError> {
        let display = self.0.native.native_window().get_display();
        let def_ptr = || display.native_display().and_then(|d| d.get_default_seat()).and_then(|s| s.get_pointer());
        let missing = || menu_err(ErrorKind::NotFound, "menu: missing popup device");
        let cur = input.current_device.take();
        let dev = input.device.take()
            .or_else(|| input.prefer_bound_default.then(def_ptr).flatten())
            .or(cur).filter(|d| d.get_display() == display)
            .or_else(def_ptr).ok_or_else(missing)?;
        let ptr = if dev.get_source() == GdkInputSource::Keyboard { dev.get_associated_device().ok_or_else(missing)? } else { dev };
        if ptr.get_display() != display { return Err(menu_err(ErrorKind::InvalidArgument, "menu: wrong display")); }
        if ptr.get_source() == GdkInputSource::Keyboard { return Err(missing()); }
        input.device = Some(ptr);
        Ok(Rc::new(input))
    }

    fn origin_parent(&self) -> Result<Option<Window>, ToolkitError> {
        match &self.0.origin_parent { Some(p) => p.upgrade().map(Some).ok_or_else(stale_err), None => Ok(None) }
    }

    pub fn popup_at_rect(&self, anchor: MenuNativePopupAnchor) -> Result<(), ToolkitError> {
        if anchor.rect.width < 0 || anchor.rect.height < 0 { return Err(prop_err()); }
        let menu = self.0.menu.upgrade().ok_or_else(stale_err)?;
        let input = menu_popup_input(&menu.widget(), None)?;
        let parent = self.origin_parent()?;
        self.popup_with_input(MenuPopupPlacement::Rect(anchor), input, None, None, parent.as_ref())
    }

    fn popup_with_input(
        &self,
        placement: MenuPopupPlacement,
        input: MenuPopupInput,
        parent_shell: Option<&MenuShell>,
        parent_item: Option<&MenuItem>,
        transient_parent: Option<&Window>,
    ) -> Result<(), ToolkitError> {
        let menu = self.0.menu.upgrade().ok_or_else(stale_err)?;
        let input = self.resolve_popup_input(input)?;
        let shell = menu.shell();
        shell.bump();
        shell.set_popup_parent(parent_shell)?;
        menu.0.state.borrow_mut().popup_parent_item = parent_item.map(MenuItem::downgrade);
        self.0.placement.replace(Some(placement));
        self.0.scroll_pending.set(true);
        shell.set_entry_policy(shell.0.ignore_enter.get() || !matches!(input.current_kind, Some(GdkEventType::ButtonPress | GdkEventType::EnterNotify)));
        let mut ptr = shell.0.pointer.get();
        ptr.button = input.button; ptr.activation_time = input.activation_time;
        shell.0.pointer.set(ptr);
        shell.0.state.borrow_mut().active = true;
        self.0.input.replace(Some(input));
        self.retire_grab_transfer();
        let owner = self.0.native.owner();
        if owner.transient_for().map(|p| p.owner_id()) != transient_parent.map(Window::owner_id) {
            owner.set_transient_for(transient_parent).map_err(menu_native_error)?;
        }
        self.watch_anchor(transient_parent)?;
        menu.widget().show()?;
        self.request_synchronization()
    }

    pub fn popup_at_widget(&self, widget: &WidgetState, widget_anchor: GdkGravity, menu_anchor: GdkGravity) -> Result<(), ToolkitError> {
        self.popup_at_widget_with_event(widget, widget_anchor, menu_anchor, None)
    }

    fn popup_at_widget_with_event(&self, widget: &WidgetState, widget_anchor: GdkGravity, menu_anchor: GdkGravity, trigger: Option<&GdkEvent>) -> Result<(), ToolkitError> {
        let input = menu_popup_input(widget, trigger)?;
        let parent = match widget.containing_window()? {
            Some(p) => p,
            None => self.origin_parent()?.ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing native popup"))?,
        };
        widget_popup_anchor(widget, &parent, widget_anchor, menu_anchor)?;
        let item = widget.menu_item_owner();
        let parent_shell = item.as_ref().and_then(MenuItem::parent_shell);
        if !parent.is_focused_for_input() { return Ok(()); }
        let res = self.popup_with_input(
            MenuPopupPlacement::Widget { widget: widget.downgrade(), widget_anchor, menu_anchor },
            input, parent_shell.as_ref(), item.as_ref(), Some(&parent),
        );
        if res.is_ok() {
            if let Some(m) = self.0.menu.upgrade() {
                parent.set_active_widget_menu(Some(crate::window::ActiveWidgetMenu {
                    menu: m.downgrade(), anchor: widget.downgrade(), widget_anchor, menu_anchor,
                }));
            }
        }
        res
    }

    pub fn popup_at_pointer(&self, trigger: Option<&GdkEvent>) -> Result<(), ToolkitError> {
        let menu = self.0.menu.upgrade().ok_or_else(stale_err)?;
        let attach = menu.get_attach_widget();
        let rt = match (menu.widget().current_event_runtime()?, attach.as_ref()) {
            (Some(r), _) => Some(r), (None, Some(a)) => a.current_event_runtime()?, (None, None) => None,
        }.or_else(|| self.0.native.owner().environment().native_services().map(|s| s.events));
        let cur = rt.as_ref().and_then(crate::context::EventRuntime::get_current_event);
        let ev = trigger.or(cur.as_ref()).filter(|e| e.get_window().is_some())
            .ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing popup trigger"))?;
        let mut parent = match rt.as_ref().and_then(|r| r.get_event_widget(ev)) { Some(w) => w.containing_window()?, None => None };
        if parent.is_none() { parent = match attach.as_ref() { Some(a) => a.containing_window()?, None => None }; }
        let parent = match parent {
            Some(p) => p,
            None => self.origin_parent()?.ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing native popup"))?,
        };
        self.popup_with_input(MenuPopupPlacement::Pointer, menu_popup_input(&menu.widget(), Some(ev))?, None, None, Some(&parent))
    }

    pub fn popup_for_device(
        &self,
        device: Option<&GdkDevice>,
        parent_menu_shell: Option<&MenuShell>,
        parent_menu_item: Option<&MenuItem>,
        position: Option<MenuPositionFunc>,
        button: u32,
        activate_time: u32,
    ) -> Result<(), ToolkitError> {
        let menu = self.0.menu.upgrade().ok_or_else(stale_err)?;
        if device.is_some_and(|d| d.get_display() != self.0.native.native_window().get_display()) {
            return Err(menu_err(ErrorKind::InvalidArgument, "menu: wrong display"));
        }
        let mut input = menu_popup_input(&menu.widget(), None)?;
        if let Some(d) = device { input.device = Some(d.clone()); input.prefer_bound_default = false; }
        input.button = button; input.activation_time = activate_time;
        let explicit_screen = menu.0.state.borrow().explicit_screen.is_some();
        let mut transient = match parent_menu_shell { Some(s) => s.widget().containing_window()?, None => None };
        if transient.is_none() && parent_menu_shell.is_none() && !explicit_screen {
            transient = match menu.get_attach_widget() { Some(a) => a.containing_window()?, None => None };
        }
        if transient.is_none() { transient = self.origin_parent()?; }
        let placement = match position {
            Some(pos) => MenuPopupPlacement::Function(pos),
            None if transient.is_some() => MenuPopupPlacement::LegacyPointer,
            None => return Err(menu_err(ErrorKind::NotFound, "menu: missing native popup")),
        };
        self.popup_with_input(placement, input, parent_menu_shell, parent_menu_item, transient.as_ref())
    }

    async fn place_legacy(&self, menu: &Menu, window: &GdkWindow, pos: MenuPosition) -> Result<i32, ToolkitError> {
        let screen = self.0.native.get_screen();
        let mon_err = || menu_err(ErrorKind::InvalidArgument, "menu: invalid monitor");
        let idx = usize::try_from(menu.get_monitor()).ok().filter(|i| screen.get_monitor(*i).is_some())
            .or_else(|| screen.get_monitor_at_point(f64::from(pos.x), f64::from(pos.y))).ok_or_else(mon_err)?;
        let mon = screen.get_monitor(idx).ok_or_else(mon_err)?;
        window.apply_output_scale(mon.get_scale_factor()).map_err(menu_native_error)?;
        let area = mon.get_workarea();
        let edge = |v: f64| if v.is_finite() && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v) { Ok(v.round() as i64) } else { Err(menu_err(ErrorKind::Native, "menu: native rejected")) };
        let (left, top) = (edge(area.x)?, edge(area.y)?);
        let (right, bottom) = (left + edge(area.width)?, top + edge(area.height)?);
        let (req, _) = menu.widget().get_preferred_size().map_err(menu_native_error)?;
        let scale = window.get_scale_factor();
        let width = scale.snap_edge(i64::from(req.width)).map_err(menu_native_error)?;
        let mut height = scale.snap_edge(i64::from(req.height)).map_err(menu_native_error)?;
        let (mut x, mut y, mut scroll) = (i64::from(pos.x), i64::from(pos.y), 0);
        if pos.push_in {
            if y + height > bottom { scroll -= y + height - bottom; y = bottom - height; }
            if y < top { scroll += top - y; y = top; }
        }
        x = x.clamp(left, left.max(right - width));
        if y + height > bottom { height = bottom - y; }
        if y < top { scroll += top - y; height -= top - y; y = top; }
        let to_log = |p: i64| p as f64 * f64::from(scale.denominator()) / f64::from(scale.numerator());
        let rs = screen.get_root_scale_factor();
        window.move_resize(rs.physical_to_logical(x), rs.physical_to_logical(y), to_log(width.max(1)), to_log(height.max(1))).await.map_err(menu_native_error)?;
        i32::try_from(scale.unscale_edge(scroll).map_err(menu_native_error)?).map_err(|_| menu_err(ErrorKind::Native, "menu: native rejected"))
    }

    fn apply_legacy_scroll(menu: &Menu, offset: i32) -> Result<(), ToolkitError> {
        let border = if offset > 0 { menu.scroll_arrows()?[0].as_ref().map_or(0, |a| a.allocation.height) } else { 0 };
        menu.scroll_to(offset.saturating_add(border))
    }

    async fn sample_pointer_anchor(&self) -> Result<MenuNativePopupAnchor, ToolkitError> {
        let parent = self.0.native.owner().transient_for().and_then(|p| p.widget().get_window())
            .ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing native popup"))?;
        let dev = self.0.input.borrow().as_ref().and_then(|i| i.device.clone())
            .ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing popup device"))?;
        let pos = parent.get_device_position(&dev).await.map_err(menu_native_error)?;
        Ok(MenuNativePopupAnchor { rect: GdkRectangle { x: pos.x, y: pos.y, width: 1, height: 1 }, rect_anchor: GdkGravity::SouthEast, menu_anchor: GdkGravity::NorthWest })
    }

    pub fn popdown(&self) -> Result<(), ToolkitError> {
        let menu = self.0.menu.upgrade().ok_or_else(stale_err)?;
        menu.popdown()?;
        self.request_synchronization()
    }

    fn queue_observation(&self) {
        if let Err(e) = self.request_observation() { if let Some(m) = self.0.menu.upgrade() { menu_class_error(&m, e); } }
    }

    pub fn request_synchronization(&self) -> Result<(), ToolkitError> { self.0.suspended.set(None); self.request_observation() }

    fn reposition_now(&self) -> Result<(), ToolkitError> {
        let from = self.0.placements.get();
        self.request_observation()?;
        if self.0.task.get().is_some() {
            if let Some(cx) = self.0.context.upgrade() {
                if !self.0.active_tasks.borrow().iter().any(|t| cx.is_executing_task(*t)) {
                    let _ = cx.wait_future(MenuPlacementWait { popup: Rc::downgrade(&self.0), from }, MENU_PLACEMENT_WAIT);
                }
            }
        }
        Ok(())
    }

    fn request_observation(&self) -> Result<(), ToolkitError> {
        if self.0.suspended.get().is_some() { return Ok(()); }
        self.0.generation.set(OwnerId::new());
        if !self.wants_visible() { self.retire_anchor_watch(); self.retire_grab_transfer(); }
        if self.0.task.get().is_some() { return Ok(()); }
        let cx = self.0.context.upgrade().ok_or_else(|| menu_native_error(ToolkitError::new(ErrorDomain::Toolkit, ErrorKind::Unavailable, "context: closed")))?;
        let weak = Rc::downgrade(&self.0);
        let task = cx.spawn_local(async move {
            let Some(p) = weak.upgrade().map(MenuNativePopup) else { return; };
            let Some(task) = p.0.task.get() else { return; };
            p.0.active_tasks.borrow_mut().insert(task);
            let _run = MenuNativePopupRun { popup: weak, task };
            p.run().await;
        });
        self.0.task.set(Some(task));
        Ok(())
    }

    async fn run(&self) {
        loop {
            if self.0.suspended.get().is_some() { return; }
            let (generation, vis, inp) = (self.0.generation.get(), self.wants_visible(), self.0.input.borrow().clone());
            let res = self.synchronize(generation, vis, inp).await;
            if self.0.suspended.get().is_some() { return; }
            if self.0.generation.get() == generation {
                if let (Err(e), Some(m)) = (res, self.0.menu.upgrade()) { menu_class_error(&m, e); }
                return;
            }
        }
    }

    fn suspend_for_detach(&self, epoch: OwnerId, _closing: bool) -> Result<bool, ToolkitError> {
        let cx = self.0.context.upgrade().ok_or_else(|| menu_native_error(ToolkitError::new(ErrorDomain::Toolkit, ErrorKind::Unavailable, "context: closed")))?;
        let executing = self.0.active_tasks.borrow().iter().any(|t| cx.is_executing_task(*t));
        self.0.suspended.set(Some(epoch));
        self.retire_anchor_watch();
        self.0.generation.set(OwnerId::new());
        self.retire_grab_transfer();
        if let Some(task) = self.0.task.take() { cx.cancel(task); }
        Ok(executing)
    }

    fn retire_grab_transfer(&self) {
        self.0.grab_epoch.set(OwnerId::new());
        let (t, h) = (self.0.grab_transfer.take(), self.0.grab_handoff.take());
        if let Some(h) = h.as_ref() { h.retire(); }
        drop((h, t));
    }

    fn wants_visible(&self) -> bool {
        self.0.menu.upgrade().is_some_and(|m| !m.widget().is_destroyed() && m.widget().is_visible())
    }

    fn check(&self, generation: OwnerId, visible: bool) -> Result<(), ToolkitError> {
        if self.0.suspended.get().is_some() || self.0.generation.get() != generation
            || self.wants_visible() != visible || self.0.native.native_window().is_destroyed()
        { return Err(stale_err()); }
        let menu = self.0.menu.upgrade();
        if menu.as_ref().is_some_and(|m| m.0.native_popup_binding.get() != Some(self.0.binding)) { return Err(stale_err()); }
        let owner = self.0.native.owner();
        if owner.titlebar().is_some() { return Err(foreign_err()); }
        match (owner.child(), menu) {
            (Some(c), Some(m)) if c.widget_state().shares_state_with(&m.widget()) => Ok(()),
            (None, _) if !visible => Ok(()),
            _ => Err(foreign_err()),
        }
    }

    fn check_grab(&self, generation: OwnerId, epoch: OwnerId) -> Result<(), ToolkitError> {
        self.check(generation, true)?;
        if self.0.grab_epoch.get() != epoch { return Err(stale_err()); }
        Ok(())
    }

    fn popup_input_current(&self, src: Option<&Rc<MenuPopupInput>>) -> bool {
        match (self.0.input.borrow().as_ref(), src) { (Some(a), Some(b)) => Rc::ptr_eq(a, b), (None, None) => true, _ => false }
    }

    fn select_touch_first(&self, input: &MenuPopupInput) -> Result<(), ToolkitError> {
        if input.touch_first_checked.replace(true) || !input.current_source_device.as_ref().is_some_and(|d| d.get_source() == GdkInputSource::Touchscreen) {
            return Ok(());
        }
        let m = self.0.menu.upgrade().ok_or_else(stale_err)?;
        if m.shell().get_selected_item().is_none() { m.shell().select_first(true)?; }
        Ok(())
    }

    fn initialize_popup_keyboard(&self, input: &MenuPopupInput) -> Result<(), ToolkitError> {
        let shell = self.0.menu.upgrade().ok_or_else(stale_err)?.shell();
        if !input.keyboard_mode_initialized.replace(true) {
            if let Some(p) = shell.get_parent_shell() { shell.set_keyboard_mode(p.0.keyboard_mode.get()); }
            else if input.button == 0 { shell.set_keyboard_mode(true); }
        }
        shell.update_mnemonics()
    }

    fn rollback_popup(&self, menu: &Menu, current: bool) {
        if current { if let Err(e) = menu.popdown() { menu_class_error(menu, e); } }
    }

    async fn acquire_grab_transfer(&self, generation: OwnerId, src: Option<&Rc<MenuPopupInput>>, retained: Option<MenuGrabTransfer>) -> Result<Option<MenuGrabTransfer>, ToolkitError> {
        let Some(input) = src else { self.retire_grab_transfer(); return Ok(None); };
        let menu = self.0.menu.upgrade().ok_or_else(stale_err)?;
        let mut anc = menu.shell().get_parent_shell();
        while let Some(p) = anc {
            if p.widget().get_mapped() {
                self.retire_grab_transfer();
                if p.as_menu().is_none() { let _ = p.grab_seat(input).await; }
                return Ok(None);
            }
            anc = p.get_parent_shell();
        }
        let rt = menu.widget().current_event_runtime()?
            .or_else(|| self.0.native.owner().decoration_runtime())
            .or_else(|| input.runtime.as_ref().and_then(crate::context::WeakEventRuntime::upgrade))
            .ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing popup event runtime"))?;
        let cx = self.0.context.upgrade().ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing native popup"))?;
        if !rt.context().shares_context(&cx) { return Err(stale_err()); }
        if let Some(t) = retained {
            if t.epoch == self.0.grab_epoch.get() && Rc::ptr_eq(&t.input, input) && !t.window.is_destroyed() { return Ok(Some(t)); }
        }
        let res = self.create_grab_transfer(generation, &menu, &rt, input).await;
        if res.is_err() { self.rollback_popup(&menu, self.check(generation, true).is_ok()); }
        res.map(Some)
    }

    async fn create_grab_transfer(&self, generation: OwnerId, menu: &Menu, rt: &crate::context::EventRuntime, input: &Rc<MenuPopupInput>) -> Result<MenuGrabTransfer, ToolkitError> {
        let epoch = self.0.grab_epoch.get();
        let check = || self.check_grab(generation, epoch);
        let seat = input.device.as_ref().and_then(GdkDevice::get_seat).ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing popup device"))?;
        let src = self.0.native.native_window();
        seat.ensure_native_grab_window(&src).map_err(menu_native_error)?;
        let scale = src.get_scale_factor();
        let origin = i16::try_from(scale.snap_edge(i64::from(MENU_GRAB_TRANSFER_ORIGIN)).map_err(menu_native_error)?).map_err(menu_native_error)?;
        let extent = u16::try_from(scale.snap_edge(i64::from(MENU_GRAB_TRANSFER_EXTENT)).map_err(menu_native_error)?).map_err(menu_native_error)?.max(1);
        let events = crate::x11::X11EventMask::from_bits(0).map_err(menu_native_error)?;
        let window = src.native_display().create_input_only_with_policy(
            self.0.native.get_screen().get_root_window(),
            crate::x11::X11WindowGeometry { x: origin, y: origin, width: extent, height: extent },
            events, scale, true,
        ).await.map_err(menu_native_error)?;
        let mut transfer = MenuGrabTransfer { window, menu: menu.downgrade(), input: input.clone(), epoch, registered: false, registration: None };
        check()?;
        menu.widget().register_window(transfer.window.clone()).map_err(menu_native_error)?;
        transfer.registered = true;
        rt.register_owned_native_window(&transfer.window, &menu.widget()).await.map_err(menu_native_error)?;
        transfer.registration = Some(MenuNativeRegistration::new(rt, &transfer.window)?);
        check()?;
        transfer.window.show().await.map_err(menu_native_error)?;
        check()?;
        menu_grab_on_window(&seat, &transfer.window).await?;
        check()?;
        Ok(transfer)
    }

    async fn acquire_grab_handoff(&self, generation: OwnerId, transfer: &MenuGrabTransfer) -> Result<Rc<MenuGrabHandoff>, ToolkitError> {
        self.check_grab(generation, transfer.epoch)?;
        let menu = self.0.menu.upgrade().ok_or_else(stale_err)?;
        let rt = transfer.registration.as_ref().and_then(|r| r.runtime.upgrade())
            .ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing popup event runtime"))?;
        if let Some(prev) = self.0.grab_handoff.borrow().clone() {
            return if prev.current_for(&menu, transfer) { Ok(prev) } else { Err(stale_err()) };
        }
        let window = menu.native_ready().map_err(menu_native_error)?.outer.window.clone();
        let role = Rc::new(MenuGrabHandoff { window: window.clone(), input: transfer.input.clone(), epoch: transfer.epoch, retired: Cell::new(false), registration: RefCell::new(None) });
        self.0.grab_handoff.replace(Some(role.clone()));
        let mut guard = MenuGrabHandoffGuard { popup: self, role: Some(role.clone()), committed: false };
        let res = async {
            let dw = GdkDeviceWindow::new(&window.get_display(), u64::from(window.native_window().id())).map_err(menu_native_error)?;
            if let Some(owner) = rt.event_coordinates().window_widget(&dw) {
                if !owner.shares_state_with(&menu.widget()) { return Err(foreign_err()); }
            } else {
                rt.register_native_window(&window, &menu.widget()).await.map_err(menu_native_error)?;
                let reg = MenuNativeRegistration::new(&rt, &window)?;
                if role.retired.get() { return Err(stale_err()); }
                role.registration.replace(Some(reg));
            }
            self.check_grab(generation, role.epoch)?;
            let seat = transfer.input.device.as_ref().and_then(GdkDevice::get_seat).ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing popup device"))?;
            menu_grab_on_window(&seat, &window).await?;
            self.check_grab(generation, role.epoch)?;
            if !role.current_for(&menu, transfer) { return Err(stale_err()); }
            Ok(())
        }.await;
        if let Err(e) = res { self.rollback_popup(&menu, self.check_grab(generation, transfer.epoch).is_ok()); return Err(e); }
        guard.committed = true;
        Ok(role)
    }

    async fn synchronize_transient(&self, generation: OwnerId, visible: bool) -> Result<(), ToolkitError> {
        self.check(generation, visible)?;
        let parent = self.0.native.owner().transient_for();
        let np = parent.as_ref().and_then(|p| p.widget().get_window());
        if parent.is_some() && np.is_none() { return Err(menu_err(ErrorKind::NotFound, "menu: missing native popup")); }
        let desired = np.as_ref().map(|n| n.native_window().id());
        if self.0.applied_transient.get() == Some(desired) { return Ok(()); }
        if let Some(np) = np.as_ref() {
            if np.get_display() != self.0.native.native_window().get_display() { return Err(menu_err(ErrorKind::InvalidArgument, "menu: wrong display")); }
            let geom = np.get_geometry().await.map_err(menu_native_error)?;
            self.check(generation, visible)?;
            let cur = self.0.native.get_screen().get_root_window();
            if geom.native.root != cur {
                return Err(menu_native_error(ToolkitError::message(ErrorDomain::Window, ErrorKind::Io, format!("window native: transient screen migration required (current={cur:?}, requested={:?})", geom.native.root))));
            }
        }
        self.0.native.native_window().set_transient_for(np.as_ref()).await.map_err(menu_native_error)?;
        self.0.applied_transient.set(Some(desired));
        self.check(generation, visible)
    }

    async fn synchronize(&self, generation: OwnerId, visible: bool, source: Option<Rc<MenuPopupInput>>) -> Result<(), ToolkitError> {
        let current = || -> Result<(), ToolkitError> {
            self.check(generation, visible)?;
            if !self.popup_input_current(source.as_ref()) { return Err(stale_err()); }
            Ok(())
        };
        current()?;
        let mut handoff = MenuGrabHandoffGuard { popup: self, role: self.0.grab_handoff.borrow().clone(), committed: false };
        let owner = self.0.native.owner();
        if !visible {
            self.retire_grab_transfer();
            self.check(generation, false)?;
            owner.widget().hide()?;
            self.check(generation, false)?;
            if let Some(m) = self.0.menu.upgrade() {
                if !m.widget().is_destroyed() && m.widget().get_mapped() {
                    m.widget().unmap().await.map_err(menu_native_error)?;
                    self.check(generation, false)?;
                }
            }
            owner.widget().unmap().await.map_err(menu_native_error)?;
            self.check(generation, false)?;
            return Ok(());
        }
        self.synchronize_transient(generation, true).await?;
        current()?;
        let menu = self.0.menu.upgrade().ok_or_else(stale_err)?;
        if let Some(parent) = owner.transient_for() {
            if !self.0.native.native_window().native_display().worker().is_wayland() && !parent.is_focused_for_input() {
                let _ = menu.popdown();
                return Ok(());
            }
        }
        let placement = self.0.placement.borrow().clone();
        let (retained, grab_epoch, mut policy, window) = (self.0.grab_transfer.take(), self.0.grab_epoch.get(), menu.popup_policy(), self.0.native.native_window());
        self.0.native.set_accept_focus(menu.shell().get_take_focus()).await.map_err(menu_native_error)?;
        current()?;
        let rtl = menu.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let mut legacy_position = None;
        let mut trigger_width = 0;
        let anchor = match placement {
            Some(MenuPopupPlacement::Rect(a)) => Some(flip_popup_anchor(a, rtl)),
            Some(MenuPopupPlacement::Widget { widget, widget_anchor, menu_anchor }) => {
                let w = widget.upgrade().filter(|w| !w.is_destroyed()).ok_or_else(stale_err)?;
                let parent = owner.transient_for().ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing native popup"))?;
                use GdkGravity::*;
                let vert = (matches!(widget_anchor, SouthWest | South | SouthEast) && matches!(menu_anchor, NorthWest | North | NorthEast))
                    || (matches!(widget_anchor, NorthWest | North | NorthEast) && matches!(menu_anchor, SouthWest | South | SouthEast));
                if vert {
                    policy.anchor_hints = policy.anchor_hints.difference(GdkAnchorHints::SLIDE_Y);
                    // Match the button, even when an ancestor is the alignment anchor.
                    // Keep the measurement independent of previous popup placements.
                    if let Some(button) = menu.get_attach_widget().filter(|b| b.style_path_type().name() == "GtkMenuButton") {
                        trigger_width = button.allocation().width;
                    }
                }
                Some(widget_popup_anchor(&w, &parent, widget_anchor, menu_anchor)?)
            }
            Some(MenuPopupPlacement::Pointer) => {
                let a = self.sample_pointer_anchor().await?;
                current()?;
                self.0.placement.replace(Some(MenuPopupPlacement::Rect(a)));
                Some(flip_popup_anchor(a, rtl))
            }
            Some(MenuPopupPlacement::LegacyPointer) => {
                let a = self.sample_pointer_anchor().await?;
                current()?;
                let pwin = owner.transient_for().and_then(|p| p.widget().get_window()).ok_or_else(|| menu_err(ErrorKind::NotFound, "menu: missing native popup"))?;
                let origin = pwin.get_origin().await.map_err(menu_native_error)?;
                current()?;
                let ptr = MenuPosition { x: a.rect.x.saturating_add(origin.x.round() as i32), y: a.rect.y.saturating_add(origin.y.round() as i32), push_in: false };
                let pos: MenuPositionFunc = Rc::new(move |_| ptr);
                self.0.placement.replace(Some(MenuPopupPlacement::Function(pos.clone())));
                legacy_position = Some(pos);
                None
            }
            Some(MenuPopupPlacement::Function(pos)) => { legacy_position = Some(pos); None }
            None => None,
        };
        let mut legacy_scroll = None;
        if let Some(a) = anchor {
            let (_, nat) = owner.widget().get_preferred_size().map_err(menu_native_error)?;
            window.resize(f64::from(nat.width.max(trigger_width).max(1)), f64::from(nat.height.max(1))).await.map_err(menu_native_error)?;
            current()?;
            policy.place_window(&window, &self.0.native.get_screen(), a.rect, a.rect_anchor, a.menu_anchor).await.map_err(menu_native_error)?;
        } else {
            window.set_type_hint(policy.menu_type_hint).await.map_err(menu_native_error)?;
            if let Some(pos) = legacy_position {
                current()?;
                let req = pos(&menu);
                current()?;
                legacy_scroll = Some(self.place_legacy(&menu, &window, req).await?);
            }
        }
        current()?;
        let observed = window.get_geometry().await.map_err(menu_native_error)?;
        current()?;
        let scale = window.get_scale_factor();
        let ext = |phys: u16| scale.unscale_edge(i64::from(phys)).ok().and_then(|l| i32::try_from(l).ok()).filter(|l| *l > 0).ok_or_else(|| menu_err(ErrorKind::Native, "menu: native rejected"));
        let rect = GdkRectangle { x: 0, y: 0, width: ext(observed.native.geometry.width)?, height: ext(observed.native.geometry.height)? };
        owner.widget().set_allocation_unchecked(rect).map_err(menu_native_error)?;
        menu.widget().size_allocate_with_baseline(rect, -1).map_err(menu_native_error)?;
        current()?;
        if let Some(off) = legacy_scroll {
            if self.0.scroll_pending.replace(false) { Self::apply_legacy_scroll(&menu, off)?; current()?; }
        }
        if source.is_some() { menu.widget().realize().map_err(menu_native_error)?; self.check_grab(generation, grab_epoch)?; }
        let transfer = if window.native_display().worker().is_wayland() { None } else { self.acquire_grab_transfer(generation, source.as_ref(), retained).await? };
        let check = || { current()?; match transfer.as_ref() { Some(t) => self.check_grab(generation, t.epoch), None => Ok(()) } };
        check()?;
        if let Some(inp) = source.as_ref() { self.select_touch_first(inp)?; check()?; }
        owner.widget().show()?;
        check()?;
        owner.widget().map().await.map_err(menu_native_error)?;
        check()?;
        let mapped = menu.widget().map().await.map_err(menu_native_error)?;
        check()?;
        if mapped.is_none() && transfer.is_some() {
            menu.native_ready().map_err(menu_native_error)?.outer.window.show().await.map_err(menu_native_error)?;
            check()?;
        }
        window.mark_tree_full_damage();
        let _ = window.process_updates(true).await;
        check()?;
        if let Some(t) = transfer.as_ref() {
            let role = self.acquire_grab_handoff(generation, t).await?;
            if let Some(prev) = handoff.role.replace(role.clone()) { if !Rc::ptr_eq(&prev, &role) { prev.retire(); } }
        }
        check()?;
        window.raise().await.map_err(menu_native_error)?;
        check()?;
        menu.shell().acquire_ordinary_grab()?;
        check()?;
        if let Some(inp) = source.as_ref() { self.initialize_popup_keyboard(inp)?; check()?; }
        self.0.grab_transfer.replace(transfer);
        current()?;
        if handoff.role.as_ref().is_some_and(|r| r.retired.get()) { return Err(stale_err()); }
        handoff.committed = true;
        Ok(())
    }
}

type MenuRect = crate::geometry::GdkRectangle;
type MenuAxisSize = crate::widget_layout::WidgetAxisSize;
fn menu_rect(x: i32, y: i32, width: i32, height: i32) -> MenuRect { MenuRect { x, y, width, height } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuGridAttachment { pub item: MenuItemId, pub left: u32, pub right: u32, pub top: u32, pub bottom: u32 }

#[derive(Default)]
struct MenuState {
    revision: u64,
    attachment: Option<MenuAttachment>,
    active: Option<MenuItem>,
    popup_parent_item: Option<WeakMenuItem>,
    accel_group: Option<AcceleratorGroup>,
    accel_path: Option<String>,
    monitor: i32,
    reserve_toggle_size: bool,
    exact_popup_time: Option<std::time::Instant>,
    grid: Vec<MenuGridAttachment>,
    popup_policy: MenuPopupPolicy,
    explicit_screen: Option<crate::gdk_desktop::GdkScreen>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuPoppedUpGeometry {
    pub flipped_rect: Option<PixelRect>,
    pub final_rect: Option<PixelRect>,
    pub flipped_x: bool,
    pub flipped_y: bool,
    pub request: Option<crate::x11::X11Request>,
}

#[derive(Clone)]
pub struct MenuPoppedUp { pub menu: Menu, pub geometry: MenuPoppedUpGeometry }
#[derive(Clone)]
pub struct MenuMoveScroll { pub menu: Menu, pub action: Option<crate::range::RangeAction> }

impl Menu {
    pub fn connect_popped_up(&self, cb: impl Fn(&MenuPoppedUp) + 'static) -> HandlerId { self.0.popped_up.connect(cb) }
    pub fn connect_popped_up_after(&self, cb: impl Fn(&MenuPoppedUp) + 'static) -> HandlerId { self.0.popped_up_after.connect(cb) }
    pub fn disconnect_popped_up(&self, h: HandlerId) -> bool { self.0.popped_up.disconnect(h) || self.0.popped_up_after.disconnect(h) }

    pub(crate) fn update_scroll_offset(&self, geometry: &MenuPoppedUpGeometry) -> Result<(), ToolkitError> {
        let (Some(flipped), Some(placed)) = (geometry.flipped_rect, geometry.final_rect) else { return Ok(()); };
        let border = self.scroll_arrows()?[0].as_ref().map_or(0, |a| a.allocation.height);
        let shift = i32::try_from(placed.y() - flipped.y())
            .map_err(|_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::Native, "menu: native rejected"))?;
        self.scroll_to(border.saturating_add(shift))
    }

    pub(crate) fn popped_up(&self, geometry: MenuPoppedUpGeometry) {
        let event = MenuPoppedUp { menu: self.clone(), geometry };
        self.0.popped_up.emit(&event);
        if !self.widget().is_destroyed() { self.0.popped_up_after.emit(&event); }
    }
}

const MENU_ARROW_STEP: i32 = 8;
const MENU_WHEEL_STEP: i32 = 15;
const MENU_ARROW_STYLE_PASSES: usize = 4;
const MENU_FRAME_EDGES: u32 = 2;
const MENU_TOGGLE_COLUMNS: i32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuScrollArrow { Up, Down }

#[derive(Clone, Debug, PartialEq)]
pub struct MenuScrollArrowGeometry {
    pub arrow: MenuScrollArrow,
    pub allocation: MenuRect,
    pub content: MenuRect,
    pub sensitive: bool,
    pub state: crate::widget_path::WidgetPathState,
    pub style: crate::css::CssComputedStyle,
}

struct MenuScrollViewport { viewport: MenuRect, offset: i32, arrows: [Option<MenuScrollArrowGeometry>; 2] }

impl Menu {
    fn scroll_viewport(&self, base: MenuRect, content_height: i32) -> Result<MenuScrollViewport, ToolkitError> {
        use crate::widget_path::WidgetPathState as S;
        let desired = self.scroll_offset();
        if content_height <= base.height {
            return Ok(MenuScrollViewport { viewport: base, offset: desired.clamp(0, (content_height - base.height).max(0)), arrows: [None, None] });
        }
        let parent = self.widget().get_state_flags().bits() & !(S::PRELIGHT.bits() | S::ACTIVE.bits());
        let context = self.widget().get_style_context().map_err(menu_native_error)?;
        let hovered = self.0.hovered_arrow.get();
        let offset = desired.clamp(0, content_height - base.height);
        let mut sensitive = [offset > 0, offset < content_height - base.height];
        let kinds = [(MenuScrollArrow::Up, "top"), (MenuScrollArrow::Down, "bottom")];
        for _ in 0..MENU_ARROW_STYLE_PASSES {
            let mut styles = Vec::with_capacity(2);
            for (index, (arrow, class)) in kinds.into_iter().enumerate() {
                let mut flags = parent;
                if !sensitive[index] { flags |= S::INSENSITIVE.bits(); }
                else if hovered == Some(arrow) { flags |= S::PRELIGHT.bits(); }
                let flags = S::from_bits(flags).map_err(menu_native_error)?;
                let style = context.capture().and_then(|c| c.child("arrow", &[class], flags)).map_err(menu_native_error)?.computed();
                let height = (i64::from(style.minimum_height) + i64::from(style.padding.top) + i64::from(style.padding.bottom)
                    + style.margin.vertical() + i64::from(style.border_width * MENU_FRAME_EDGES)).max(0);
                styles.push((arrow, flags, style, height as i32));
            }
            let top_height = styles[0].3;
            let height = (base.height - top_height - styles[1].3).max(1);
            let offset = desired.clamp(0, content_height - height);
            let resolved = [offset > 0, offset < content_height - height];
            if resolved != sensitive { sensitive = resolved; continue; }
            let mut arrows = [None, None];
            for (index, (arrow, state, style, ah)) in styles.into_iter().enumerate() {
                let (pad, margin, border) = (style.padding, style.margin, style.border_width);
                let inset = |p: u32, m: i32| (i64::from(p) + i64::from(m) + i64::from(border)) as i32;
                let (l, r, t, b) = (inset(pad.left, margin.left), inset(pad.right, margin.right), inset(pad.top, margin.top), inset(pad.bottom, margin.bottom));
                let y = if index == 0 { base.y } else { base.y + base.height - ah };
                arrows[index] = Some(MenuScrollArrowGeometry {
                    arrow, allocation: menu_rect(base.x, y, base.width, ah),
                    content: menu_rect(base.x + l, y + t, (base.width - l - r).max(0), (ah - t - b).max(0)),
                    sensitive: sensitive[index] && parent & S::INSENSITIVE.bits() == 0, state, style,
                });
            }
            return Ok(MenuScrollViewport { viewport: menu_rect(base.x, base.y + top_height, base.width, height), offset, arrows });
        }
        Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Unsupported, "menu: unsupported popup style"))
    }

    pub fn scroll_arrows(&self) -> Result<[Option<MenuScrollArrowGeometry>; 2], ToolkitError> {
        Ok(self.current_scroll_geometry()?.arrows.clone())
    }

    pub fn scroll_arrow_at(&self, x: f64, y: f64) -> Result<Option<MenuScrollArrow>, ToolkitError> {
        Ok(self.scroll_arrows()?.into_iter().flatten().find(|g| {
            let (l, t) = (f64::from(g.allocation.x), f64::from(g.allocation.y));
            x >= l && x < l + f64::from(g.allocation.width) && y >= t && y < t + f64::from(g.allocation.height)
        }).map(|g| g.arrow))
    }

    pub fn set_hovered_scroll_arrow(&self, arrow: Option<MenuScrollArrow>) -> Result<(), ToolkitError> {
        if self.0.hovered_arrow.replace(arrow) == arrow { return Ok(()); }
        self.scroll_to(self.scroll_offset())
    }

    pub fn step_scroll_arrow(&self, arrow: MenuScrollArrow) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        if !self.scroll_arrows()?.into_iter().flatten().any(|g| g.arrow == arrow && g.sensitive) { return Ok(()); }
        self.scroll_to(self.scroll_offset() + if arrow == MenuScrollArrow::Up { -MENU_ARROW_STEP } else { MENU_ARROW_STEP })
    }

    fn draw_scroll_arrow(&self, draw: &crate::widget::WidgetDraw, geometry: MenuScrollArrowGeometry, origin: MenuRect) -> Result<(), ToolkitError> {
        let style = geometry.style;
        if style.icon_effect != crate::css::CssIconEffect::None {
            return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Unsupported, "menu: unsupported popup style"));
        }
        let (alloc, margin) = (geometry.allocation, style.margin);
        let (fw, fh) = (i64::from(alloc.width) - i64::from(margin.left + margin.right), i64::from(alloc.height) - i64::from(margin.top + margin.bottom));
        if fw > 0 && fh > 0 {
            let frame = PixelRect::new(i64::from(origin.x + alloc.x) + i64::from(margin.left), i64::from(origin.y + alloc.y) + i64::from(margin.top), fw as u32, fh as u32)
                .map_err(menu_native_error)?;
            menu_draw_solid_frame(&draw.context, frame, style.clone())?;
        }
        let content = geometry.content;
        if content.width <= 0 || content.height <= 0 { return Ok(()); }
        let size = content.width.min(content.height);
        let bounds = PixelRect::new(
            i64::from(origin.x + content.x + (content.width - size) / 2),
            i64::from(origin.y + content.y + (content.height - size) / 2),
            size as u32, size as u32,
        ).map_err(menu_native_error)?;
        let fill = crate::widget_paint::directional_arrow_fill(
            bounds, crate::box_layout::BoxOrientation::Vertical, geometry.arrow == MenuScrollArrow::Up, style.color, FlattenOptions::default(),
        ).map_err(menu_native_error)?;
        let clip = crate::vector_render::VectorClipRect::from_rect(bounds).map_err(menu_native_error)?;
        draw.context.paint_vector_fills(&[crate::vector_render::VectorClippedFill { fill, clip: Some(clip) }]).map_err(menu_native_error)?;
        Ok(())
    }

    pub fn scroll_offset(&self) -> i32 { self.0.scroll_offset.get() }

    pub fn scroll_to(&self, offset: i32) -> Result<(), ToolkitError> {
        self.0.scroll_offset.set(offset.max(0));
        drop(self.0.native_geometry.take());
        self.allocate(self.widget().allocation(), self.widget().allocated_baseline())
    }

    fn scroll_item_into_view(&self, item: &MenuItem) -> Result<(), ToolkitError> {
        if !self.shell().contains(item) {
            return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::ForeignChild, "menu: foreign child"));
        }
        let geometry = self.current_scroll_geometry()?;
        let Some((offset, height)) = geometry.child_row(item.id()) else { return Ok(()); };
        if offset < self.scroll_offset() { self.scroll_to(offset) }
        else if offset + height > self.scroll_offset() + geometry.viewport.height { self.scroll_to(offset + height - geometry.viewport.height) }
        else { Ok(()) }
    }

    fn geometry_key(&self) -> (u64, u64, Option<u64>) { (self.revision(), self.shell().revision(), self.widget().measurement_revision()) }

    fn cached_geometry(&self) -> Option<Rc<MenuNativeGeometry>> {
        let g = self.0.native_geometry.borrow().clone()?;
        (g.allocation == self.widget().allocation() && g.key == self.geometry_key()).then_some(g)
    }

    fn current_scroll_geometry(&self) -> Result<Rc<MenuNativeGeometry>, ToolkitError> {
        if let Some(g) = self.cached_geometry() { return Ok(g); }
        self.allocate(self.widget().allocation(), self.widget().allocated_baseline())?;
        self.cached_geometry().ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation"))
    }

    pub fn handle_scroll_event(&self, event: &crate::gdk_event::GdkEvent) -> Result<bool, ToolkitError> {
        use crate::gdk_event::{GdkEventType, GdkScrollDirection as D};
        if event.get_event_type() != GdkEventType::Scroll || event.get_pointer_emulated() { return Ok(false); }
        self.widget().ensure_interactive()?;
        let step = match event.get_scroll_direction() {
            Some(D::Up) => -MENU_WHEEL_STEP,
            Some(D::Down) => MENU_WHEEL_STEP,
            Some(_) => return Ok(false),
            None => match event.get_scroll_deltas() {
                Some(d) => (d.y * f64::from(MENU_WHEEL_STEP)) as i32,
                None => return Ok(false),
            },
        };
        self.scroll_to(self.scroll_offset().saturating_add(step))?;
        Ok(true)
    }

    pub(crate) fn move_scroll_default(&self, action: Option<crate::range::RangeAction>) -> Result<(), ToolkitError> {
        use crate::range::RangeAction as A;
        let shell = self.shell();
        let page_up = match action {
            Some(A::Start) | Some(A::End) => {
                shell.set_entry_policy(true);
                if action == Some(A::Start) { shell.select_first(true)?; } else { shell.select_last(true)?; }
                return match shell.get_selected_item() { Some(item) => self.scroll_item_into_view(&item), None => Ok(()) };
            }
            Some(A::PageUp) => true,
            Some(A::PageDown) => false,
            _ => return Ok(()),
        };
        let geometry = self.current_scroll_geometry()?;
        let items = shell.items();
        let center = shell.get_selected_item().map(|item| geometry.child_row(item.id()).map_or(0, |(o, h)| o + h / 2));
        let step = if page_up { -geometry.viewport.height } else { geometry.viewport.height };
        shell.set_entry_policy(true);
        let previous = self.scroll_offset();
        self.scroll_to((previous + step).clamp(0, (geometry.bin.height - geometry.base.height).max(0)))?;
        let Some(center) = center else { return Ok(()); };
        let moved = self.scroll_offset() - previous;
        let step = if moved == 0 { step } else { moved };
        let updated = self.current_scroll_geometry()?;
        let top_h = |g: &MenuNativeGeometry| g.arrows[0].as_ref().map_or(0, |a| a.allocation.height);
        let target = center + step - (top_h(&updated) - top_h(&geometry));
        let (lower, upper) = (self.scroll_offset(), self.scroll_offset() + updated.viewport.height);
        let (mut found, mut child_offset) = (None, 0);
        for item in &items {
            if !item.widget().is_visible() { continue; }
            let (min, _) = item.widget().get_preferred_size().map_err(menu_native_error)?;
            let end = child_offset + min.height;
            if item.is_selectable() && child_offset >= lower && end <= upper {
                found = Some(item);
                if end > target { break; }
            }
            child_offset = end;
        }
        if let Some(item) = found { shell.select_item(item)?; }
        Ok(())
    }
}

fn menu_draw_solid_frame(context: &crate::widget::WidgetDrawContext, bounds: PixelRect, computed: crate::css::CssComputedStyle) -> Result<(), ToolkitError> {
    computed.check_uniform_border_paint()
        .map_err(|err| ToolkitError::message(ErrorDomain::Menu, ErrorKind::Style, format!("menu: css: {err:?}")))?;
    crate::css_paint::paint_css_box(&computed, context, bounds).map_err(menu_native_error)
}

struct MenuGridItem { item: MenuItem, attach: MenuGridAttachment }

struct MenuGridLayout {
    items: Vec<MenuGridItem>,
    columns: i32,
    insets: (i32, i32, i32, i32),
    toggle: i32,
    reserve: i32,
    horizontal: MenuAxisSize,
    minimum_rows: Vec<i32>,
    natural_rows: Vec<i32>,
}

impl MenuGridLayout {
    fn vertical(&self) -> MenuAxisSize {
        let v = self.insets.1 + self.insets.3;
        MenuAxisSize { minimum: v + self.minimum_rows.iter().sum::<i32>(), natural: v + self.natural_rows.iter().sum::<i32>() }
    }
}

struct MenuNativeGeometry {
    key: (u64, u64, Option<u64>),
    allocation: MenuRect,
    base: MenuRect,
    viewport: MenuRect,
    bin: MenuRect,
    arrows: [Option<MenuScrollArrowGeometry>; 2],
    offsets: Vec<i32>,
    attachments: Vec<MenuGridAttachment>,
}

impl MenuNativeGeometry {
    fn child_row(&self, item: MenuItemId) -> Option<(i32, i32)> {
        let top = self.attachments.iter().find(|a| a.item == item)?.top as usize;
        let offset = *self.offsets.get(top)?;
        Some((offset, self.offsets.get(top + 1)? - offset))
    }
}

// Row layout and cascade placement share the same content origin.
fn menu_frame_insets(widget: &WidgetState, style: &CssComputedStyle) -> (i32, i32, i32, i32) {
    let border = i32::from(widget.automatic_container_border_width());
    let (p, b) = (style.padding, style.border_widths);
    (border + p.left as i32 + b.left.round() as i32,
     border + p.top as i32 + b.top.round() as i32,
     border + p.right as i32 + b.right.round() as i32,
     border + p.bottom as i32 + b.bottom.round() as i32)
}

impl Menu {
    fn capture_grid_layout(&self, for_width: i32, measure_rows: bool) -> Result<MenuGridLayout, ToolkitError> {
        use crate::widget_layout::WidgetLayoutAxis as A;
        let shell = self.shell();
        shell.refresh_model_actions()?;
        let widget = self.widget();
        widget.ensure_computed_style().map_err(menu_native_error)?;
        let style = widget.get_style_context().map_err(menu_native_error)?.capture().map_err(menu_native_error)?.computed();
        let insets = menu_frame_insets(&widget, &style);
        let items = shell.items();
        let present: BTreeSet<_> = items.iter().map(|i| i.id().0).collect();
        let explicit: std::collections::BTreeMap<_, _> = self.0.state.borrow().grid.iter()
            .filter(|a| present.contains(&a.item.0)).map(|a| (a.item.0, *a)).collect();
        let columns = explicit.values().map(|a| a.right).fold(1, u32::max);
        let explicit_rows = explicit.values().map(|a| a.bottom).fold(0, u32::max) as usize;
        let mut occupied = vec![false; explicit_rows];
        for a in explicit.values() { occupied[a.top as usize..a.bottom as usize].fill(true); }
        let mut row = 0usize;
        let mut cells = Vec::with_capacity(items.len());
        for item in items {
            let attach = explicit.get(&item.id().0).copied().unwrap_or_else(|| {
                while row < occupied.len() && occupied[row] { row += 1; }
                row += 1;
                MenuGridAttachment { item: item.id(), left: 0, right: columns, top: (row - 1) as u32, bottom: row as u32 }
            });
            cells.push(MenuGridItem { item, attach });
        }
        let rows = row.max(explicit_rows);
        let mut layout = MenuGridLayout {
            items: cells, columns: columns as i32, insets, toggle: 0, reserve: 0,
            horizontal: MenuAxisSize { minimum: 0, natural: 0 }, minimum_rows: Vec::new(), natural_rows: Vec::new(),
        };
        let (mut col_min, mut col_nat, mut accel) = (0, 0, 0);
        for cell in &layout.items {
            let child = cell.item.widget();
            if !child.is_visible() { continue; }
            let size = child.preferred_axis(A::Horizontal, -1).map_err(menu_native_error)?;
            let toggle = cell.item.toggle_size_request(0)?;
            if toggle < 0 { return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidGeometry, "menu: invalid toggle size")); }
            layout.toggle = layout.toggle.max(toggle);
            if let Some(label) = cell.item.button().get_child().as_ref().and_then(|c| c.downcast_ref::<crate::accelerator::AcceleratorLabel>()) {
                accel = accel.max(label.get_accel_width() as i32);
            }
            let span = (cell.attach.right - cell.attach.left) as i32;
            col_min = col_min.max(size.minimum / span);
            col_nat = col_nat.max(size.natural / span);
        }
        if layout.toggle == 0 && layout.columns == 1 && self.get_reserve_toggle_size() {
            layout.toggle = Self::reserved_toggle_size()?;
        }
        layout.reserve = layout.toggle * MENU_TOGGLE_COLUMNS + accel;
        let h_insets = insets.0 + insets.2;
        let content_width = |col: i32| ((col + layout.reserve) * layout.columns).max(style.minimum_width as i32);
        layout.horizontal = MenuAxisSize {
            minimum: content_width(col_min) + h_insets,
            natural: content_width(col_nat) + h_insets,
        };
        if !measure_rows { return Ok(layout); }
        let width = if for_width < 0 { layout.horizontal.minimum } else { for_width };
        let available = (width - h_insets - layout.reserve * layout.columns).max(0);
        layout.minimum_rows = vec![0; rows];
        layout.natural_rows = vec![0; rows];
        for cell in &layout.items {
            let (child, a) = (cell.item.widget(), cell.attach);
            if !child.is_visible() { continue; }
            let size = child.preferred_axis(A::Vertical, available / (a.right - a.left) as i32).map_err(menu_native_error)?;
            let toggle = cell.item.toggle_size_request(0)?;
            let (span, r) = ((a.bottom - a.top) as i32, a.top as usize);
            layout.minimum_rows[r] = layout.minimum_rows[r].max(size.minimum.max(toggle) / span);
            layout.natural_rows[r] = layout.natural_rows[r].max(size.natural.max(toggle) / span);
        }
        Ok(layout)
    }

    fn first_selectable_row_center_offset(&self) -> Result<(i32, i32), ToolkitError> {
        let layout = self.capture_grid_layout(-1, true)?;
        let top_inset = layout.insets.1;
        let target_row = layout.items.iter()
            .find(|c| c.item.is_selectable())
            .or_else(|| layout.items.iter().find(|c| c.item.widget().is_visible()))
            .map(|c| c.attach.top as usize)
            .unwrap_or(0);
        let y_off: i32 = layout.minimum_rows.iter().take(target_row).sum();
        let row_h = layout.minimum_rows.get(target_row).copied().unwrap_or(32).max(1);
        Ok((top_inset, y_off + row_h / 2))
    }

    fn reserved_toggle_size() -> Result<i32, ToolkitError> {
        let probe = CheckMenuItem::new()?.item().clone();
        let width = match probe.indicator_capture() {
            Ok(Some(ind)) => ind.size().map(|[w, _]| w),
            Ok(None) => Ok(0),
            Err(e) => Err(e),
        };
        probe.widget().destroy();
        width
    }

    fn table_move_target(&self, direction: MenuDirection) -> Result<Option<MenuItem>, ToolkitError> {
        let shell = self.shell();
        let Some(active) = shell.get_selected_item() else { return Ok(None); };
        if self.0.state.borrow().grid.is_empty() { return Ok(None); }
        let layout = self.capture_grid_layout(-1, false)?;
        let columns = u32::try_from(layout.columns).unwrap_or(1);
        let Some(current) = layout.items.iter().find(|c| c.item.id() == active.id()).map(|c| c.attach) else { return Ok(None); };
        if columns <= 1 { return Ok(None); }
        let rows = layout.items.iter().map(|c| c.attach.bottom).max().unwrap_or(0);
        let find = |l: u32, t: u32| {
            layout.items.iter()
                .find(|c| c.item.is_selectable() && l >= c.attach.left && l < c.attach.right && t >= c.attach.top && t < c.attach.bottom)
                .map(|c| c.item.clone())
        };
        let lone_parent = || shell.get_parent_shell().is_none_or(|p| p.items().len() <= 1);
        let (l, r, t, b) = (current.left, current.right, current.top, current.bottom);
        Ok(match direction {
            MenuDirection::Next => (b..rows).chain(0..t).find_map(|row| find(l, row)),
            MenuDirection::Previous => (0..t).rev().chain((b..rows).rev()).find_map(|row| find(l, row)),
            MenuDirection::Parent => l.checked_sub(1).and_then(|c| find(c, t)).or_else(|| lone_parent().then(|| active.clone())),
            MenuDirection::Child => (r < columns).then(|| find(r, t)).flatten()
                .or_else(|| (active.get_submenu().is_none() && lone_parent()).then(|| active.clone())),
        })
    }

    pub fn measure(&self, axis: crate::widget_layout::WidgetLayoutAxis, for_size: i32) -> Result<MenuAxisSize, ToolkitError> {
        if axis == crate::widget_layout::WidgetLayoutAxis::Vertical { Ok(self.capture_grid_layout(for_size, true)?.vertical()) }
        else { Ok(self.capture_grid_layout(-1, false)?.horizontal) }
    }

    pub fn allocate(&self, rectangle: MenuRect, baseline: i32) -> Result<(), ToolkitError> {
        let rectangle = menu_rect(rectangle.x, rectangle.y, rectangle.width.max(1), rectangle.height.max(1));
        let previous_geometry = self.0.native_geometry.take();
        self.widget().set_allocation_unchecked(rectangle).map_err(menu_native_error)?;
        self.widget().set_clip(rectangle).map_err(menu_native_error)?;
        let layout = self.capture_grid_layout(rectangle.width, true)?;
        let (l, t, r, b) = layout.insets;
        let base = menu_rect(l, t, (rectangle.width - l - r).max(1), (rectangle.height - t - b).max(1));
        let column = base.width / layout.columns;
        let mut offsets = vec![0];
        for size in &layout.minimum_rows { offsets.push(offsets[offsets.len() - 1] + size); }
        let bin_height = offsets[offsets.len() - 1].max(1);
        let scroll = self.scroll_viewport(base, bin_height)?;
        let rtl = self.widget().direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft;
        for cell in &layout.items {
            if !cell.item.widget().is_visible() { continue; }
            let a = cell.attach;
            let first = if rtl { layout.columns - a.right as i32 } else { a.left as i32 };
            let (top, bottom) = (offsets[a.top as usize], offsets[a.bottom as usize]);
            let child = menu_rect(first * column, top, (a.right - a.left) as i32 * column, bottom - top);
            if child.width <= 0 || child.height <= 0 { continue; }
            cell.item.toggle_size_allocate(layout.toggle)?;
            cell.item.widget().size_allocate_with_baseline(child, baseline).map_err(menu_native_error)?;
        }
        let bin = menu_rect(0, -scroll.offset, (column * layout.columns).max(1), bin_height);
        let native = self.0.native.borrow().clone();
        if let Some(native) = native {
            self.native_ready().map_err(menu_native_error)?;
            let prev = previous_geometry.as_deref();
            for (win, rect, old) in [
                (&native.outer.window, rectangle, prev.map(|g| g.allocation)),
                (&native.viewport.window, scroll.viewport, prev.map(|g| g.viewport)),
                (&native.bin.window, bin, prev.map(|g| g.bin)),
            ] {
                if old == Some(rect) { continue; }
                let resize = win.move_resize(f64::from(rect.x), f64::from(rect.y), f64::from(rect.width), f64::from(rect.height));
                win.native_display().worker().wait_native(resize).map_err(menu_native_error)?.map_err(menu_native_error)?;
            }
            self.sync_popup_corner_shape(rectangle.width.max(0) as u32, rectangle.height.max(0) as u32, &native.outer.window);
        }
        *self.0.native_geometry.borrow_mut() = Some(Rc::new(MenuNativeGeometry {
            key: self.geometry_key(), allocation: rectangle, base, viewport: scroll.viewport, bin,
            arrows: scroll.arrows, offsets, attachments: layout.items.iter().map(|c| c.attach).collect(),
        }));
        self.0.scroll_offset.set(scroll.offset);
        self.widget().queue_draw()?;
        Ok(())
    }

    fn sync_popup_corner_shape(&self, width: u32, height: u32, outer: &crate::gdk_window::GdkWindow) {
        if width == 0 || height == 0 { return; }
        let radii = self.widget().get_style_context().ok().and_then(|c| c.capture().ok()).map(|snap| {
            let css = snap.computed();
            let (w, h) = (f64::from(width), f64::from(height));
            let res = |c: crate::css::CssCornerRadius| c.x.resolve(w).min(c.y.resolve(h)).max(0.0);
            [res(css.border_radii.top_left), res(css.border_radii.top_right), res(css.border_radii.bottom_right), res(css.border_radii.bottom_left)]
        }).unwrap_or([0.0; 4]);
        let key = radii.map(|r| (r.clamp(0.0, 4096.0) * 16.0).round() as u32);
        let has_radius = key.iter().any(|&v| v > 0);
        let previous = self.0.shaped_bounds.get();
        if previous == Some((width, height, key)) || (!has_radius && previous.is_none()) { return; }
        let mut applied = outer.queue_rounded_bounding_shape(width, height, radii).is_ok();
        if let Some(tw) = self.toplevel().and_then(|t| t.widget().get_window()) {
            if tw.native_window().id() != outer.native_window().id() {
                applied |= tw.queue_rounded_bounding_shape(width, height, radii).is_ok();
            }
        }
        if applied { self.0.shaped_bounds.set(has_radius.then_some((width, height, key))); }
    }
}

const MENU_NATIVE_CORE_EVENTS: crate::gdk_event::GdkEventMask =
    crate::gdk_event::GdkEventMask::KEY_PRESS
        .union(crate::gdk_event::GdkEventMask::BUTTON_PRESS)
        .union(crate::gdk_event::GdkEventMask::SCROLL)
        .union(crate::gdk_event::GdkEventMask::SMOOTH_SCROLL)
        .union(crate::gdk_event::GdkEventMask::ENTER_NOTIFY)
        .union(crate::gdk_event::GdkEventMask::LEAVE_NOTIFY);

struct MenuNativeWindow { window: crate::gdk_window::GdkWindow }
impl Drop for MenuNativeWindow {
    fn drop(&mut self) { if !self.window.is_destroyed() { drop(self.window.destroy_queued()); } }
}

// Field order drops children first.
struct MenuNativeWindows { bin: MenuNativeWindow, viewport: MenuNativeWindow, outer: MenuNativeWindow }
struct MenuWidgetClass(Weak<MenuInner>);

impl MenuWidgetClass {
    fn menu(&self) -> Option<Menu> { self.0.upgrade().map(Menu) }
    fn measure(&self, axis: crate::widget_layout::WidgetLayoutAxis, for_size: i32) -> MenuAxisSize {
        let invalid = MenuAxisSize { minimum: -1, natural: -1 };
        let Some(menu) = self.menu() else { return invalid; };
        menu.measure(axis, for_size).unwrap_or_else(|e| { menu_class_error(&menu, e); invalid })
    }
}

impl crate::widget::WidgetClass for MenuWidgetClass {
    fn focus(&self, _: &crate::widget::WidgetFocusRequest) -> Result<bool, WidgetError> { Ok(false) }
    fn grab_focus(&self, _: &WidgetState) -> Result<bool, WidgetError> { Ok(false) }
    fn draw(&self, draw: &crate::widget::WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(menu) = self.menu() { if let Err(e) = menu.draw_menu(draw) { menu_class_error(&menu, e); } }
        Ok(false)
    }
    fn get_request_mode(&self, _: &WidgetState) -> crate::widget_layout::WidgetRequestMode { crate::widget_layout::WidgetRequestMode::HeightForWidth }
    fn preferred_size(&self, _: &WidgetState, axis: crate::widget_layout::WidgetLayoutAxis, for_size: i32) -> MenuAxisSize {
        self.measure(axis, if axis == crate::widget_layout::WidgetLayoutAxis::Vertical { for_size } else { -1 })
    }

    fn size_allocate(&self, _: &WidgetState, rect: MenuRect, baseline: i32) -> Result<(), ToolkitError> {
        let menu = self.menu().ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        menu.allocate(rect, baseline).map_err(|e| {
            menu_class_error(&menu, e);
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request")
        })
    }

    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> {
        self.menu().ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.realize_native()
    }

    fn map<'a>(&'a self, widget: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            self.menu().ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.map_native(widget).await
        })
    }

    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            self.menu().ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.unmap_native(widget).await
        })
    }

    fn unrealize<'a>(&'a self, widget: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let menu = self.menu().ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?;
            if let Some(popup) = menu.native_popup() { popup.retire_grab_transfer(); }
            let native = menu.0.native.borrow().clone();
            let result = widget.unrealize_default().await;
            if let Some(native) = native.filter(|n| result.is_ok() || n.outer.window.is_destroyed()) {
                menu.release_native_child_windows(&native.bin.window);
                let retired = {
                    let mut cur = menu.0.native.borrow_mut();
                    cur.as_ref().is_some_and(|v| Rc::ptr_eq(v, &native)).then(|| cur.take()).flatten()
                };
                drop(retired);
            }
            result
        })
    }

    fn destroy(&self, _: &WidgetState) {
        let Some(menu) = self.menu() else { return; };
        if let Err(e) = menu.detach() { menu_class_error(&menu, e); }
        let retired = menu.0.native.borrow_mut().take();
        menu.0.shaped_bounds.set(None);
        if let Some(native) = retired.as_ref() { menu.release_native_child_windows(&native.bin.window); }
        menu.destroy_toplevel();
    }
}

impl Menu {
    fn draw_menu(&self, draw: &crate::widget::WidgetDraw) -> Result<(), ToolkitError> {
        let Some(geometry) = self.0.native_geometry.borrow().clone().filter(|g| g.allocation == self.widget().allocation()) else {
            return Ok(());
        };
        let computed = self.widget().get_style_context().map_err(menu_native_error)?.capture().map_err(menu_native_error)?.computed();
        let alloc = geometry.allocation;
        let (x, y) = (i64::from(alloc.x), i64::from(alloc.y));
        let bounds = PixelRect::new(x, y, alloc.width as u32, alloc.height as u32).map_err(menu_native_error)?;
        let target = draw.context.target_window()?;
        let native = self.0.native.borrow().clone();
        let shows = |w: &MenuNativeWindow| target.as_ref().is_none_or(|t| w.window.shares_object_with(t));
        let (frame, items) = native.as_ref().map_or((true, true), |n| (shows(&n.outer), shows(&n.bin)));
        if frame {
            menu_draw_solid_frame(&draw.context, bounds, computed)?;
            for arrow in geometry.arrows.clone().into_iter().flatten() { self.draw_scroll_arrow(draw, arrow, alloc)?; }
        } else if let Some(fill_rect) = draw.context.clip.intersection(bounds) {
            let mut bg = computed;
            bg.border_width = 0;
            bg.border_widths = crate::css::CssBorderWidths::default();
            bg.border_radii = crate::css::CssBorderRadii::default();
            menu_draw_solid_frame(&draw.context, fill_rect, bg)?;
        }
        if !items { return Ok(()); }
        let vp = geometry.viewport;
        let (vx, vy) = (x + i64::from(vp.x), y + i64::from(vp.y));
        let vp_rect = PixelRect::new(vx, vy, vp.width as u32, vp.height as u32).map_err(menu_native_error)?;
        let Some(clip) = draw.context.clip.intersection(vp_rect) else { return Ok(()); };
        let mut child_ctx = draw.context.clone();
        child_ctx.clip = clip;
        let child_ctx = child_ctx.translated(vx + i64::from(geometry.bin.x), vy + i64::from(geometry.bin.y)).map_err(menu_native_error)?;
        for item in self.shell().items() {
            if item.widget().is_visible() && item.widget().is_child_visible() { item.widget().draw(&child_ctx)?; }
        }
        Ok(())
    }
}

fn menu_create_native_child(parent: &crate::gdk_window::GdkWindow, rect: MenuRect, events: crate::gdk_event::GdkEventMask) -> Result<MenuNativeWindow, ToolkitError> {
    let backend = parent.native_display();
    let created = backend.worker().wait_native(backend.create_child_logical(parent, rect, events, false))
        .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {:?}", e)))??;
    Ok(MenuNativeWindow { window: created.window })
}

impl Menu {
    fn native_ready(&self) -> Result<Rc<MenuNativeWindows>, ToolkitError> {
        let widget = self.widget();
        let native = self.0.native.borrow().clone()
            .ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let outer = &native.outer.window;
        if !widget.get_realized() || outer.is_destroyed() || !widget.get_window().is_some_and(|w| w.shares_object_with(outer)) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"));
        }
        Ok(native)
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let widget = self.widget();
        if widget.get_realized() { return self.native_ready().map(drop); }
        self.allocate(widget.allocation(), -1).map_err(|e| {
            menu_class_error(self, e);
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable")
        })?;
        let geometry = self.0.native_geometry.borrow().clone()
            .ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?;
        let parent = widget.get_parent_window()?
            .ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let events = widget.get_events().union(MENU_NATIVE_CORE_EVENTS);
        let outer = menu_create_native_child(&parent, geometry.allocation, events)?;
        let viewport = menu_create_native_child(&outer.window, geometry.viewport, events)?;
        let bin = menu_create_native_child(&viewport.window, geometry.bin, events)?;
        let native = Rc::new(MenuNativeWindows { bin, viewport, outer });
        drop(self.0.native.replace(Some(native.clone())));
        widget.set_window(Some(native.outer.window.clone()))?;
        widget.realize_adopted_window()?;
        for w in [&native.outer.window, &native.viewport.window, &native.bin.window] { widget.register_window(w.clone())?; }
        self.sync_popup_corner_shape(geometry.allocation.width.max(0) as u32, geometry.allocation.height.max(0) as u32, &native.outer.window);
        self.prepare_native_child_windows(&native)?;
        for w in [&native.bin.window, &native.viewport.window] {
            w.native_display().worker().wait_native(w.show())
                .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {:?}", e)))??;
        }
        Ok(())
    }

    fn prepare_native_child_windows(&self, native: &MenuNativeWindows) -> Result<(), ToolkitError> {
        let bin = &native.bin.window;
        for item in self.shell().items() {
            let child = item.widget();
            if !child.get_realized() { child.set_parent_window(Some(bin.clone()))?; }
            else if !child.get_parent_window()?.is_some_and(|w| w.shares_object_with(bin)) {
                return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window"));
            }
        }
        Ok(())
    }

    fn release_native_child_windows(&self, bin: &crate::gdk_window::GdkWindow) {
        for item in self.shell().items() {
            let child = item.widget();
            if !child.is_destroyed() && !child.get_realized()
                && child.get_parent_window().ok().flatten().is_some_and(|w| w.shares_object_with(bin))
            {
                drop(child.set_parent_window(None));
            }
        }
    }

    async fn map_native(&self, widget: &WidgetState) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        let native = self.native_ready()?;
        self.prepare_native_child_windows(&native)?;
        widget.set_mapped(true)?;
        if let Some(owner) = self.popup_parent_item().or_else(|| self.attached_item()) {
            let _ = owner.widget().queue_draw();
        }
        let stale = || ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation");
        for w in [&native.bin.window, &native.viewport.window] {
            w.show().await?;
            if !widget.get_mapped() { return Err(stale()); }
        }
        let mut first = None;
        for item in self.shell().items() {
            let child = item.widget();
            if child.is_visible() && child.is_child_visible() && !child.get_mapped() {
                first = first.or(child.map().await?);
                if !widget.get_mapped() { return Err(stale()); }
            }
        }
        native.outer.window.show().await?;
        if !widget.get_mapped() { return Err(stale()); }
        Ok(first)
    }

    async fn unmap_native(&self, widget: &WidgetState) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        if let Some(popup) = self.native_popup() { popup.retire_grab_transfer(); }
        let native = self.native_ready()?;
        widget.set_mapped(false)?;
        if let Some(owner) = self.popup_parent_item().or_else(|| self.attached_item()) {
            let _ = owner.widget().queue_draw();
        }
        let stale = || ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation");
        let mut first = None;
        for item in self.shell().items() {
            if item.widget().get_mapped() {
                first = first.or(item.widget().unmap().await?);
                if widget.get_mapped() { return Err(stale()); }
            }
        }
        let hidden = native.outer.window.hide().await?;
        if widget.get_mapped() { return Err(stale()); }
        widget.grab_remove()?;
        Ok(first.or(Some(hidden)))
    }
}

struct MenuToplevelBody { widget: WidgetState, menu: WeakMenu }
impl WidgetObject for MenuToplevelBody {
    fn widget_state(&self) -> WidgetState { self.widget.clone() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.menu.upgrade().map_or_else(|| Ok(Vec::new()), |m| m.show_all_children())
    }
}

struct MenuOwnPopup {
    binding: Option<MenuNativePopup>,
    adapter: crate::window::WindowNative,
    native: crate::gdk_window::GdkWindow,
    parent: Option<crate::window::WeakWindow>,
    events: crate::context::WeakEventRuntime,
}

impl Drop for MenuOwnPopup {
    fn drop(&mut self) {
        drop(self.binding.take());
        if let (Some(events), Ok(window)) = (
            self.events.upgrade(),
            crate::gdk_device::GdkDeviceWindow::new(&self.native.get_display(), u64::from(self.native.native_window().id())),
        ) {
            events.unregister_window(&window);
        }
        if !self.native.is_destroyed() { let _ = self.native.destroy_queued(); }
    }
}

impl MenuOwnPopup {
    fn has_parent(&self, parent: Option<&crate::window::Window>) -> bool {
        match (&self.parent, parent) {
            (None, None) => true,
            (Some(c), Some(p)) => c.upgrade().is_some_and(|c| c.widget().shares_state_with(&p.widget())),
            _ => false,
        }
    }
}

const MENU_TOPLEVEL_MNEMONIC_MODIFIER: u32 = 0;

impl Menu {
    fn create_toplevel(&self, environment: &MenuEnvironment) -> Result<(), ToolkitError> {
        let toplevel = crate::window::Window::with_type_environment(crate::window::WindowType::Popup, &environment.window_environment())
            .map_err(menu_native_error)?;
        toplevel.set_resizable(false);
        toplevel.request_csd();
        toplevel.set_mnemonic_modifier(MENU_TOPLEVEL_MNEMONIC_MODIFIER).map_err(menu_native_error)?;
        toplevel.widget().get_style_context().map_err(menu_native_error)?.add_class("popup").map_err(menu_native_error)?;
        let weak = self.downgrade();
        toplevel.widget().connect_changed(move |change| {
            if matches!(change, crate::widget::WidgetChange::Destroyed) {
                if let Some(menu) = weak.upgrade() {
                    let retired = (menu.0.own_popup.borrow_mut().take(), menu.0.toplevel.borrow_mut().take());
                    drop(retired);
                }
            }
        })?;
        self.0.toplevel.replace(Some(toplevel.clone()));
        toplevel.set_child(Some(&self.toplevel_body())).map_err(menu_native_error)?;
        Ok(())
    }

    fn toplevel_body(&self) -> OwnedWidget {
        OwnedWidget::new(MenuToplevelBody { widget: self.widget(), menu: self.downgrade() })
    }

    pub fn toplevel(&self) -> Option<crate::window::Window> { self.0.toplevel.borrow().clone() }

    fn is_own_toplevel(&self, window: &crate::window::Window) -> bool {
        self.toplevel().is_some_and(|t| t.widget().shares_state_with(&window.widget()))
    }

    fn adopt_into(&self, window: &crate::window::Window) -> Result<(), ToolkitError> {
        let body = if self.is_own_toplevel(window) { self.toplevel_body() } else { OwnedWidget::new(self.clone()) };
        window.set_child(Some(&body)).map_err(menu_native_error)?;
        Ok(())
    }

    fn leave_toplevel_for(&self, window: &crate::window::Window) -> Result<(), ToolkitError> {
        let Some(toplevel) = self.toplevel() else { return Ok(()); };
        if !self.is_own_toplevel(window)
            && toplevel.child().is_some_and(|c| c.widget_state().shares_state_with(&self.widget()))
        {
            toplevel.set_child(None).map_err(menu_native_error)?;
        }
        Ok(())
    }

    pub(crate) fn adopt_popup_window(&self, window: &crate::window::Window) -> Result<(), ToolkitError> {
        self.leave_toplevel_for(window)?;
        self.adopt_into(window)
    }

    fn return_to_toplevel(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() || self.widget().has_container_parent() { return Ok(()); }
        match self.toplevel() {
            Some(t) if t.child().is_none() => self.adopt_into(&t),
            _ => Ok(()),
        }
    }

    fn popup_parent_window(&self, hint: Option<&WidgetState>) -> Result<Option<crate::window::Window>, ToolkitError> {
        for widget in hint.cloned().into_iter().chain(self.get_attach_widget()) {
            if let Some(w) = widget.containing_window()? {
                if !self.is_own_toplevel(&w) { return Ok(Some(w)); }
            }
        }
        Ok(None)
    }

    fn popup_binding(&self, hint: Option<&WidgetState>) -> Result<MenuNativePopup, ToolkitError> {
        let own = self.0.own_popup.borrow().as_ref().and_then(|o| o.binding.clone());
        if let Some(popup) = self.native_popup() {
            if own.as_ref().is_none_or(|o| !Rc::ptr_eq(&o.0, &popup.0)) || self.widget().is_visible() {
                return Ok(popup);
            }
        }
        let missing = || ToolkitError::new(ErrorDomain::Menu, ErrorKind::NotFound, "menu: missing native popup");
        let toplevel = self.toplevel().ok_or_else(missing)?;
        self.return_to_toplevel()?;
        let parent = self.popup_parent_window(hint)?;
        let reusable = self.0.own_popup.borrow().as_ref().map(|o| (o.has_parent(parent.as_ref()), o.binding.clone(), o.adapter.clone()));
        if let Some((same, binding, adapter)) = reusable {
            if let (true, Some(binding)) = (same, binding) { return Ok(binding); }
            let retired = self.0.own_popup.borrow_mut().as_mut().and_then(|o| o.binding.take());
            drop(retired);
            toplevel.set_transient_for(parent.as_ref()).map_err(menu_native_error)?;
            let context = self.0.own_popup.borrow().as_ref().and_then(|o| o.events.upgrade()).ok_or_else(missing)?.context();
            let binding = MenuNativePopup::bind(self, &adapter, &context)?;
            if let Some(o) = self.0.own_popup.borrow_mut().as_mut() {
                o.binding = Some(binding.clone());
                o.parent = parent.as_ref().map(crate::window::Window::downgrade);
            }
            return Ok(binding);
        }
        self.create_own_popup(&toplevel, parent.as_ref())
    }

    fn create_own_popup(&self, toplevel: &crate::window::Window, parent: Option<&crate::window::Window>) -> Result<MenuNativePopup, ToolkitError> {
        let missing = || ToolkitError::new(ErrorDomain::Menu, ErrorKind::NotFound, "menu: missing native popup");
        let services = parent.and_then(|p| p.environment().native_services())
            .or_else(|| toplevel.environment().native_services())
            .ok_or_else(missing)?;
        toplevel.set_transient_for(parent).map_err(menu_native_error)?;
        toplevel.set_decoration_runtime(&services.events).map_err(menu_native_error)?;
        if let Some(parent) = parent {
            let src = parent.widget();
            let lrs = src.effective_label_render_services()?;
            toplevel.widget().set_label_render_services(lrs.clone())?;
            self.widget().set_label_render_services(lrs)?;
            toplevel.widget().set_font_map(src.get_font_map().as_ref())?;
            toplevel.widget().set_font_options(src.get_font_options().as_ref())?;
        }
        let bound = match parent {
            Some(p) => p.widget().bound_native_screen().map_err(menu_native_error)?,
            None => None,
        };
        let screen = bound.or_else(|| services.displays.get_default_screen()).ok_or_else(missing)?;
        let display = services.displays.list_displays().into_iter()
            .find(|d| d.identity() == screen.get_display())
            .ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidArgument, "menu: wrong display"))?;
        let windows = crate::gdk_window::GdkWindowDisplay::from_native(&display).map_err(menu_native_error)?;
        let w = self.widget().get_preferred_width().map_err(menu_native_error)?.natural.max(1);
        let h = self.widget().get_preferred_height_for_width(w).map_err(menu_native_error)?.natural.max(1);
        let scale = screen.get_root_scale_factor();
        let phys = scale.damage_rect(PixelRect::new(0, 0, w as u32, h as u32).map_err(menu_native_error)?).map_err(menu_native_error)?;
        let bad_prop = |_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidProperty, "menu: invalid property");
        let geometry = crate::x11::X11WindowGeometry { x: 0, y: 0, width: u16::try_from(phys.width()).map_err(bad_prop)?, height: u16::try_from(phys.height()).map_err(bad_prop)? };
        let visual = toplevel.enable_requested_csd(&screen).map_err(menu_native_error)?
            .unwrap_or_else(|| screen.get_system_visual()).native_description();
        let (owner, events, worker) = (toplevel.clone(), services.events.clone(), display.worker());
        let (native, adapter) = worker.wait_native(async move {
            let native = windows.create_output_with_visual(screen.get_root_window(), geometry, crate::x11::X11EventMask::DEFAULT, scale, visual, true)
                .await.map_err(menu_native_error)?.window;
            let adopted = async {
                let adapter = crate::window::WindowNative::bind(&owner, &native, &display).await.map_err(menu_native_error)?;
                native.set_follow_output_scale(true).await.map_err(menu_native_error)?;
                if display.get_monitor(0).is_some_and(|m| m.native_output().native_id() != 0) {
                    display.watch_output_changes().await.map_err(menu_native_error)?;
                }
                events.register_owned_native_window(&native, &owner.widget()).await.map_err(menu_native_error)?;
                Ok::<_, ToolkitError>(adapter)
            }.await;
            match adopted {
                Ok(adapter) => Ok((native, adapter)),
                Err(error) => { let _ = native.destroy_queued(); Err(error) }
            }
        }).map_err(menu_native_error)??;
        let mut own = MenuOwnPopup { binding: None, adapter: adapter.clone(), native, parent: parent.map(crate::window::Window::downgrade), events: services.events.downgrade() };
        let binding = MenuNativePopup::bind(self, &adapter, &services.events.context())?;
        own.binding = Some(binding.clone());
        self.0.own_popup.replace(Some(own));
        Ok(binding)
    }

    fn destroy_toplevel(&self) {
        let own = self.0.own_popup.borrow_mut().take();
        drop(own);
        let toplevel = self.0.toplevel.borrow_mut().take();
        if let Some(t) = toplevel.filter(|t| !t.widget().is_destroyed()) {
            let _ = t.set_child(None);
            t.widget().destroy();
        }
    }
}

#[derive(Clone, Copy)]
struct MenuPendingDetach { epoch: OwnerId, binding: Option<OwnerId>, closing: bool, actor_was_executing: bool, quiesced: bool }

#[doc(hidden)]
pub struct MenuInner {
    id: MenuId,
    shell: Rc<ShellInner>,
    state: RefCell<MenuState>,
    attachment_epoch: Cell<OwnerId>,
    pending_detach: Cell<Option<MenuPendingDetach>>,
    native_popup: RefCell<Weak<MenuNativePopupInner>>,
    native_popup_binding: Cell<Option<OwnerId>>,
    native: RefCell<Option<Rc<MenuNativeWindows>>>,
    native_geometry: RefCell<Option<Rc<MenuNativeGeometry>>>,
    popped_up: Signal<MenuPoppedUp>,
    popped_up_after: Signal<MenuPoppedUp>,
    scroll_offset: Cell<i32>,
    hovered_arrow: Cell<Option<MenuScrollArrow>>,
    toplevel: RefCell<Option<crate::window::Window>>,
    own_popup: RefCell<Option<MenuOwnPopup>>,
    shaped_bounds: Cell<Option<(u32, u32, [u32; 4])>>,
}

impl Drop for MenuInner {
    fn drop(&mut self) {
        drop(self.own_popup.get_mut().take());
        if let Some(t) = self.toplevel.get_mut().take().filter(|t| !t.widget().is_destroyed()) {
            let _ = t.set_child(None);
            t.widget().destroy();
        }
        let Some(mut att) = self.state.get_mut().attachment.take() else { return; };
        drop(att.toplevel.take());
        if let Some(widget) = att.widget.upgrade() {
            widget.disconnect_changed(att.handler);
            if let Some(detacher) = att.detacher.take() { detacher(&MenuDetach { menu: self.id, widget }); }
        }
    }
}

#[derive(Clone)]
pub struct Menu(Rc<MenuInner>);
crate::impl_rc_handle!(Menu => MenuInner);
pub type WeakMenu = crate::handle::WeakHandle<Menu>;

impl fmt::Debug for Menu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Menu").field("id", &self.id()).field("shell", &self.shell().id()).finish()
    }
}

impl WidgetObject for Menu {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.shell().show_all_children() }
}

impl Menu {
    pub fn new(environment: &MenuEnvironment) -> Result<Self, ToolkitError> {
        let menu = Self(Rc::new_cyclic(|weak| MenuInner {
            id: MenuId(OwnerId::new()),
            shell: MenuShell::with_widget(
                environment, Rc::new(PopupMenuShellClass), WeakShellHost::Popup(weak.clone()),
                WidgetState::with_builtin_class(Rc::new(MenuWidgetClass(weak.clone())), "GtkMenu", "menu"),
            ),
            state: RefCell::new(MenuState { monitor: -1, reserve_toggle_size: false, ..MenuState::default() }),
            attachment_epoch: Cell::new(OwnerId::new()),
            pending_detach: Cell::new(None),
            native_popup: RefCell::new(Weak::new()),
            native_popup_binding: Cell::new(None),
            native: RefCell::new(None),
            native_geometry: RefCell::new(None),
            popped_up: Signal::new(),
            popped_up_after: Signal::new(),
            scroll_offset: Cell::new(0),
            hovered_arrow: Cell::new(None),
            toplevel: RefCell::new(None),
            own_popup: RefCell::new(None),
            shaped_bounds: Cell::new(None),
        }));
        let widget = menu.widget();
        widget.set_has_window(true).map_err(menu_native_error)?;
        widget.set_events(widget.get_events().union(MENU_NATIVE_CORE_EVENTS)).map_err(menu_native_error)?;
        widget.set_action_parent(None)?;
        let weak = menu.downgrade();
        widget.set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new))?;
        menu.create_toplevel(environment)?;
        Ok(menu)
    }

    pub fn popup_at_rect(&self, anchor: MenuNativePopupAnchor) -> Result<(), ToolkitError> {
        self.popup_binding(None)?.popup_at_rect(anchor)
    }

    pub fn popup_at_widget(&self, widget: &WidgetState, widget_anchor: crate::gdk_window::GdkGravity, menu_anchor: crate::gdk_window::GdkGravity) -> Result<(), ToolkitError> {
        self.popup_at_widget_with_event(widget, widget_anchor, menu_anchor, None)
    }

    fn popup_at_widget_with_event(&self, widget: &WidgetState, widget_anchor: crate::gdk_window::GdkGravity, menu_anchor: crate::gdk_window::GdkGravity, trigger: Option<&crate::gdk_event::GdkEvent>) -> Result<(), ToolkitError> {
        if widget.get_window().is_none() && !widget.is_destroyed() {
            if let Some(parent) = widget.containing_window()? {
                if !parent.is_focused_for_input() { return Ok(()); }
                let result = self.popup_for_device(None, None, None, None, 0, 0);
                if result.is_ok() {
                    parent.set_active_widget_menu(Some(crate::window::ActiveWidgetMenu {
                        menu: self.downgrade(), anchor: widget.downgrade(), widget_anchor, menu_anchor,
                    }));
                }
                return result;
            }
            return self.popup_for_device(None, None, None, None, 0, 0);
        }
        self.popup_binding(Some(widget))?.popup_at_widget_with_event(widget, widget_anchor, menu_anchor, trigger)
    }

    pub fn popup_at_pointer(&self, trigger: Option<&crate::gdk_event::GdkEvent>) -> Result<(), ToolkitError> {
        self.popup_binding(None)?.popup_at_pointer(trigger)
    }

    pub fn popup(&self, parent_shell: Option<&MenuShell>, parent_item: Option<&MenuItem>, pos: Option<MenuPositionFunc>, button: u32, time: u32) -> Result<(), ToolkitError> {
        self.popup_for_device(None, parent_shell, parent_item, pos, button, time)
    }

    pub fn popup_for_device(&self, device: Option<&crate::gdk_device::GdkDevice>, parent_shell: Option<&MenuShell>, parent_item: Option<&MenuItem>, pos: Option<MenuPositionFunc>, button: u32, time: u32) -> Result<(), ToolkitError> {
        let hint = parent_item.map(MenuItem::widget).or_else(|| parent_shell.map(MenuShell::widget));
        self.popup_binding(hint.as_ref())?.popup_for_device(device, parent_shell, parent_item, pos, button, time)
    }

    pub fn reposition(&self) -> Result<(), ToolkitError> {
        if !self.widget().is_drawable() { return Ok(()); }
        self.native_popup().map_or(Ok(()), |p| p.reposition_now())
    }

    pub fn set_screen(&self, screen: Option<&crate::gdk_desktop::GdkScreen>) -> Result<(), ToolkitError> {
        let target = match (screen, self.get_attach_widget()) {
            (Some(s), _) => Some(s.clone()),
            (None, Some(a)) => a.bound_native_screen().map_err(menu_native_error)?.map(|s| s.identity()),
            (None, None) => None,
        };
        self.0.state.borrow_mut().explicit_screen = screen.cloned();
        target.map_or(Ok(()), |t| self.change_screen(&t))
    }

    fn change_screen(&self, screen: &crate::gdk_desktop::GdkScreen) -> Result<(), ToolkitError> {
        if self.widget().bound_native_screen().map_err(menu_native_error)?.is_some_and(|c| c.identity() != *screen) {
            return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidArgument, "menu: wrong display"));
        }
        Ok(())
    }

    pub fn native_popup(&self) -> Option<MenuNativePopup> { self.0.native_popup.borrow().upgrade().map(MenuNativePopup) }
    pub fn id(&self) -> MenuId { self.0.id }
    pub fn shell(&self) -> MenuShell { MenuShell(self.0.shell.clone(), ShellHost::Popup(self.clone())) }
    pub fn downgrade(&self) -> WeakMenu { crate::handle::RcHandle::downgrade(self) }
    pub fn widget(&self) -> WidgetState { self.0.shell.widget.clone() }
    pub fn revision(&self) -> u64 { self.0.state.borrow().revision }
    pub fn get_for_attach_widget(env: &MenuEnvironment, widget: &WidgetState) -> Vec<Menu> { env.get_for_attach_widget(widget) }
    pub fn get_attach_widget(&self) -> Option<WidgetState> { self.0.state.borrow().attachment.as_ref()?.widget.upgrade() }
    fn attached_item(&self) -> Option<MenuItem> { self.0.state.borrow().attachment.as_ref()?.item.as_ref()?.weak.upgrade() }
    fn popup_parent_item(&self) -> Option<MenuItem> { self.0.state.borrow().popup_parent_item.as_ref()?.upgrade() }
    pub(crate) fn attachment_identity(&self) -> Option<OwnerId> { self.0.state.borrow().attachment.as_ref().map(|a| a.identity) }

    pub fn attach_to_widget(&self, widget: &WidgetState, detacher: Option<MenuDetacher>) -> Result<(), ToolkitError> {
        self.attach_internal(widget, None, detacher, OwnerId::new())
    }

    fn attach_item(&self, item: &MenuItem) -> Result<(), ToolkitError> {
        self.attach_internal(&item.widget(), Some(AttachedMenuItem { id: item.id(), weak: item.downgrade() }), None, OwnerId::new())
    }

    pub(crate) fn attach_owned(&self, widget: &WidgetState, detacher: Option<MenuDetacher>, identity: OwnerId) -> Result<(), ToolkitError> {
        self.attach_internal(widget, None, detacher, identity)
    }

    fn can_attach(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        self.widget().validate_action_parent(Some(widget))?;
        if self.0.state.borrow().attachment.is_some() {
            return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::AlreadyAttached, "menu: already attached"));
        }
        Ok(())
    }

    fn attach_internal(&self, widget: &WidgetState, item: Option<AttachedMenuItem>, detacher: Option<MenuDetacher>, identity: OwnerId) -> Result<(), ToolkitError> {
        self.can_attach(widget)?;
        let weak = self.downgrade();
        let handler = widget.connect_changed(move |change| {
            if matches!(change, crate::widget::WidgetChange::Destroyed) {
                if let Some(menu) = weak.upgrade() { menu.destroy_attached(identity); }
            }
        })?;
        let attachment = MenuAttachment { menu: self.id(), identity, widget: widget.downgrade(), item, detacher, handler, toplevel: None };
        widget.register_attached_menu(self, identity)?;
        self.bump();
        self.0.attachment_epoch.set(identity);
        self.0.state.borrow_mut().attachment = Some(attachment);
        self.link_popup_attachment(identity)?;
        self.widget().set_action_parent(Some(widget))?;
        let explicit = self.0.state.borrow().explicit_screen.is_some();
        let followed = match widget.bound_native_screen().map_err(menu_native_error)?.filter(|_| !explicit) {
            Some(s) => self.change_screen(&s.identity()),
            None => Ok(()),
        };
        self.widget().notify_property("attach-widget");
        self.notify(MenuProperty::AttachWidget);
        followed
    }

    fn link_popup_attachment(&self, identity: OwnerId) -> Result<(), ToolkitError> {
        let (Some(popup), Some(widget)) = (self.native_popup(), self.get_attach_widget()) else { return Ok(()); };
        if popup.0.suspended.take().is_some() { popup.0.generation.set(OwnerId::new()); }
        let (binding, window) = (popup.0.binding, popup.0.native.owner());
        window.set_attached_to(Some(&widget)).map_err(menu_native_error)?;
        let weak = self.downgrade();
        let handler = window.connect_property_notify(move |event| {
            if event.name != "attached-to" { return; }
            let Some(menu) = weak.upgrade().filter(|m| m.attachment_identity() == Some(identity) && m.0.native_popup_binding.get() == Some(binding)) else { return; };
            if let Err(e) = menu.detach() { menu_class_error(&menu, e); }
        });
        let hook = MenuAttachmentToplevel { window: window.downgrade(), binding, handler };
        let retired = self.0.state.borrow_mut().attachment.as_mut()
            .filter(|a| a.identity == identity)
            .ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation"))?
            .toplevel.replace(hook);
        drop(retired);
        Ok(())
    }

    fn retire_popup_attachment(&self, binding: OwnerId) {
        let retired = self.0.state.borrow_mut().attachment.as_mut()
            .map(|a| &mut a.toplevel)
            .filter(|h| matches!(h, Some(old) if old.binding == binding))
            .and_then(Option::take);
        drop(retired);
    }

    fn check_detach(&self, detach: &MenuPendingDetach) -> Result<(), ToolkitError> {
        if self.0.attachment_epoch.get() != detach.epoch || self.attachment_identity().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation"));
        }
        Ok(())
    }

    fn begin_detach(&self) -> Result<Option<(MenuAttachment, MenuPendingDetach)>, ToolkitError> {
        if self.attachment_identity().is_none() { return Ok(None); }
        let (epoch, closing, binding) = (OwnerId::new(), self.widget().is_destroyed(), self.0.native_popup_binding.get());
        let actor_was_executing = self.native_popup().map_or(Ok(false), |p| p.suspend_for_detach(epoch, closing))?;
        let attachment = {
            let mut state = self.0.state.borrow_mut();
            state.revision += 1;
            state.attachment.take().ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation"))?
        };
        self.0.attachment_epoch.set(epoch);
        self.0.pending_detach.set(None);
        Ok(Some((attachment, MenuPendingDetach { epoch, binding, closing, actor_was_executing, quiesced: false })))
    }

    fn prepare_detach(&self, mut attachment: MenuAttachment) -> Result<(), ToolkitError> {
        drop(attachment.toplevel.take());
        let widget = attachment.widget.upgrade();
        if let (Some(widget), Some(popup)) = (widget.as_ref(), self.native_popup()) {
            let toplevel = popup.0.native.owner();
            if toplevel.get_attached_to().is_some_and(|c| c.shares_state_with(widget)) {
                toplevel.set_attached_to(None).map_err(menu_native_error)?;
            }
        }
        if let Some(widget) = widget.as_ref() { widget.disconnect_changed(attachment.handler); }
        if let Some(item) = attachment.item.take().and_then(|i| i.weak.upgrade()) {
            if item.0.state.borrow().submenu.as_ref().map(Menu::id) == Some(self.id()) {
                let retired = item.0.state.borrow_mut().submenu.take();
                item.0.arrow.submenu.set(false);
                item.0.arrow.gadget.set(None);
                drop(retired);
            }
        }
        if let Some(widget) = widget {
            if let Some(detacher) = attachment.detacher.take() { detacher(&MenuDetach { menu: self.id(), widget: widget.clone() }); }
            widget.unregister_attached_menu(self.id(), attachment.identity);
        }
        Ok(())
    }

    fn settle_detach(&self, detach: &mut MenuPendingDetach) -> Result<(), ToolkitError> {
        if detach.quiesced || detach.binding.is_none() || detach.actor_was_executing { return Ok(()); }
        let popup = self.native_popup().ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation"))?;
        let worker = popup.0.native.native_window().native_display().worker();
        let sync = async { worker.submit(crate::x11_worker::X11Operation::Synchronize).map_err(|e| e.error)?.detach().await };
        worker.wait_native(sync).map_err(menu_native_error)?.map_err(menu_native_error)?;
        detach.quiesced = true;
        Ok(())
    }

    fn finish_detach(&self) -> Result<(), ToolkitError> {
        if !self.widget().is_destroyed() { self.widget().set_action_parent(None)?; }
        self.widget().notify_property("attach-widget");
        self.notify(MenuProperty::AttachWidget);
        Ok(())
    }

    fn detach_with_runtime(&self, anchor: Option<&WidgetState>) -> Result<bool, ToolkitError> {
        let runtime = match (self.widget().current_event_runtime()?, anchor) {
            (Some(r), _) => Some(r),
            (None, Some(a)) => a.current_event_runtime()?,
            (None, None) => None,
        }.or_else(|| self.toplevel().and_then(|t| t.decoration_runtime()));
        let service = runtime.as_ref().and_then(crate::context::EventRuntime::timing_service).and_then(|s| s.upgrade())
            .ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidArgument, "menu: async detach required"))?;
        if let Some(popup) = self.native_popup() {
            let context = popup.0.context.upgrade()
                .ok_or_else(|| menu_native_error(ToolkitError::new(ErrorDomain::Toolkit, ErrorKind::Unavailable, "context: closed")))?;
            if !service.uses_context(&context) {
                return Err(menu_native_error(ToolkitError::new(ErrorDomain::Toolkit, ErrorKind::InvalidText, "event runtime: timing context mismatch")));
            }
        }
        let menu = self.clone();
        service.wait_owned_future(async move { menu.detach_async().await }).map_err(menu_native_error)?
    }

    pub fn detach(&self) -> Result<bool, ToolkitError> {
        let anchor = self.get_attach_widget();
        if let Some((attachment, mut detach)) = self.begin_detach()? {
            self.prepare_detach(attachment)?;
            self.settle_detach(&mut detach)?;
            if !self.widget().get_realized() || detach.closing {
                self.finish_detach()?;
                return Ok(true);
            }
            self.0.pending_detach.set(Some(detach));
        } else if self.0.pending_detach.get().is_none() {
            return Ok(false);
        }
        self.detach_with_runtime(anchor.as_ref())
    }

    pub(crate) async fn detach_async(&self) -> Result<bool, ToolkitError> {
        let mut detach = match self.begin_detach()? {
            Some((attachment, detach)) => { self.prepare_detach(attachment)?; detach }
            None => match self.0.pending_detach.take() { Some(d) => d, None => return Ok(false) },
        };
        self.check_detach(&detach)?;
        self.settle_detach(&mut detach)?;
        if self.widget().get_realized() && !detach.closing {
            self.widget().unrealize().await.map_err(menu_native_error)?;
            self.check_detach(&detach)?;
        }
        self.finish_detach()?;
        Ok(true)
    }

    pub(crate) fn destroy_attached(&self, identity: OwnerId) {
        if self.attachment_identity() != Some(identity) { return; }
        self.widget().destroy();
        if self.attachment_identity() == Some(identity) {
            if let Err(e) = self.detach() { menu_class_error(self, e); }
        }
    }

    fn detach_from_item(&self, item: MenuItemId) {
        let attached = self.0.state.borrow().attachment.as_ref().and_then(|a| Some(a.item.as_ref()?.id));
        if attached == Some(item) { let _ = self.detach(); }
    }

    pub fn get_active(&self) -> Option<MenuItem> {
        if let Some(item) = self.0.state.borrow().active.clone() { return Some(item); }
        let item = self.shell().items().into_iter().find(|i| i.button().get_child().is_some());
        self.0.state.borrow_mut().active = item.clone();
        item
    }

    pub fn set_active(&self, index: usize) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.bump();
        if let Some(item) = self.shell().items().get(index).filter(|i| i.button().get_child().is_some()) {
            let retired = self.0.state.borrow_mut().active.replace(item.clone());
            drop(retired);
        }
        self.notify(MenuProperty::Active);
        Ok(())
    }

    fn forget_item(&self, id: MenuItemId) {
        let retired = {
            let mut state = self.0.state.borrow_mut();
            state.grid.retain(|a| a.item != id);
            state.active.as_ref().is_some_and(|i| i.id() == id).then(|| state.active.take()).flatten()
        };
        drop(retired);
    }

    pub fn reorder_child(&self, item: &MenuItem, position: i32) -> Result<(), ToolkitError> {
        {
            let shell = self.shell();
            let mut state = shell.0.state.borrow_mut();
            let Some(index) = state.children.iter().position(|c| c.item.id() == item.id()) else { return Ok(()); };
            let child = state.children.remove(index);
            let len = state.children.len();
            let pos = if position < 0 { len } else { (position as usize).min(len) };
            state.children.insert(pos, child);
            state.revision += 1;
        }
        self.widget().queue_resize()?;
        Ok(())
    }

    pub fn attach(&self, item: &MenuItem, left: u32, right: u32, top: u32, bottom: u32) -> Result<(), ToolkitError> {
        if left >= right || top >= bottom {
            return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidGeometry, "menu: invalid toggle size"));
        }
        if item.parent_shell().is_some_and(|s| s.id() != self.shell().id()) {
            return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::ForeignChild, "menu: foreign child"));
        }
        if !self.shell().contains(item) { self.shell().insert_default(item, -1)?; }
        self.bump();
        let attachment = MenuGridAttachment { item: item.id(), left, right, top, bottom };
        {
            let mut state = self.0.state.borrow_mut();
            match state.grid.iter_mut().find(|e| e.item == item.id()) {
                Some(existing) => *existing = attachment,
                None => state.grid.push(attachment),
            }
        }
        self.widget().queue_resize()?;
        self.notify(MenuProperty::Attachments);
        Ok(())
    }

    pub fn attachments(&self) -> Vec<MenuGridAttachment> { self.0.state.borrow().grid.clone() }
    pub fn get_accel_group(&self) -> Option<AcceleratorGroup> { self.0.state.borrow().accel_group.clone() }

    pub fn set_accel_group(&self, group: Option<AcceleratorGroup>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if match (self.get_accel_group(), group.as_ref()) { (None, None) => true, (Some(a), Some(b)) => a.same_group(b), _ => false } {
            return Ok(());
        }
        self.bump();
        let retired = std::mem::replace(&mut self.0.state.borrow_mut().accel_group, group);
        drop(retired);
        self.refresh_accel_paths(true)
    }

    pub fn get_accel_path(&self) -> Option<String> { self.0.state.borrow().accel_path.clone() }

    pub fn set_accel_path(&self, path: Option<&str>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if let Some(path) = path { menu_path(path)?; }
        self.bump();
        self.0.state.borrow_mut().accel_path = path.map(str::to_owned);
        if path.is_some() { self.refresh_accel_paths(false)?; }
        Ok(())
    }

    fn refresh_accel_paths(&self, group_changed: bool) -> Result<(), ToolkitError> {
        let Some(prefix) = self.get_accel_path() else { return Ok(()); };
        let (shell, group) = (self.shell(), self.get_accel_group());
        let map = shell.0.environment.accelerator_map();
        for item in shell.items() { item.refresh_accel_path(&map, Some(&prefix), group.as_ref(), group_changed)?; }
        Ok(())
    }

    pub fn property(&self, property: MenuProperty) -> Result<MenuPropertyValue, ToolkitError> {
        use MenuPropertyValue as V;
        let policy = self.popup_policy();
        Ok(match property {
            MenuProperty::AttachWidget => V::Widget(self.get_attach_widget()),
            MenuProperty::AccelGroup => V::Group(self.get_accel_group()),
            MenuProperty::AccelPath => V::Text(self.get_accel_path()),
            MenuProperty::AnchorHints => V::AnchorHints(policy.anchor_hints),
            MenuProperty::RectAnchorDx => V::Integer(policy.rect_anchor_dx),
            MenuProperty::RectAnchorDy => V::Integer(policy.rect_anchor_dy),
            MenuProperty::MenuTypeHint => V::TypeHint(policy.menu_type_hint),
            MenuProperty::Monitor => V::Integer(self.get_monitor()),
            MenuProperty::ReserveToggleSize => V::Boolean(self.get_reserve_toggle_size()),
            _ => return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidProperty, "menu: invalid property")),
        })
    }

    pub fn popup_policy(&self) -> MenuPopupPolicy { self.0.state.borrow().popup_policy }
    fn submenu_offset(&self, name: &str) -> Result<i32, ToolkitError> { style_integer(&self.widget(), name) }

    pub fn set_property(&self, property: MenuProperty, value: MenuPropertyValue) -> Result<(), ToolkitError> {
        use MenuProperty as P;
        use MenuPropertyValue as V;
        self.widget().ensure_live()?;
        match (property, value) {
            (P::AttachWidget, V::Widget(widget)) => {
                if self.get_attach_widget().is_some() { self.detach()?; }
                if let Some(widget) = widget { self.attach_to_widget(&widget, None)?; }
            }
            (P::AccelGroup, V::Group(g)) => { self.set_accel_group(g)?; self.notify(property); }
            (P::AccelPath, V::Text(p)) => { self.set_accel_path(p.as_deref())?; self.notify(property); }
            (P::Monitor, V::Integer(m)) if m < -1 => return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidArgument, "menu: invalid monitor")),
            (P::Monitor, V::Integer(m)) => self.set_monitor(m)?,
            (P::ReserveToggleSize, V::Boolean(r)) => self.set_reserve_toggle_size(r)?,
            (P::AnchorHints | P::RectAnchorDx | P::RectAnchorDy | P::MenuTypeHint, value) => {
                let mut policy = self.popup_policy();
                match (property, value) {
                    (P::AnchorHints, V::AnchorHints(h)) => policy.anchor_hints = h,
                    (P::RectAnchorDx, V::Integer(dx)) => policy.rect_anchor_dx = dx,
                    (P::RectAnchorDy, V::Integer(dy)) => policy.rect_anchor_dy = dy,
                    (P::MenuTypeHint, V::TypeHint(h)) => policy.menu_type_hint = h,
                    _ => return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidProperty, "menu: invalid property")),
                }
                if policy != self.popup_policy() {
                    self.bump();
                    self.0.state.borrow_mut().popup_policy = policy;
                    self.notify(property);
                }
            }
            _ => return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidProperty, "menu: invalid property")),
        }
        Ok(())
    }

    pub fn get_monitor(&self) -> i32 { self.0.state.borrow().monitor }
    pub fn set_monitor(&self, monitor: i32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_monitor() != monitor {
            self.bump();
            self.0.state.borrow_mut().monitor = monitor;
            self.notify(MenuProperty::Monitor);
        }
        Ok(())
    }

    pub fn get_reserve_toggle_size(&self) -> bool { self.0.state.borrow().reserve_toggle_size }
    pub fn set_reserve_toggle_size(&self, reserve: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_reserve_toggle_size() != reserve {
            self.bump();
            self.0.state.borrow_mut().reserve_toggle_size = reserve;
            self.widget().queue_resize()?;
            self.notify(MenuProperty::ReserveToggleSize);
        }
        Ok(())
    }

    pub fn popdown(&self) -> Result<(), ToolkitError> {
        let shell = self.shell();
        self.bump();
        shell.bump();
        {
            let mut state = shell.0.state.borrow_mut();
            state.popup_parent = Weak::new();
            state.active = false;
        }
        shell.reset_input();
        self.0.hovered_arrow.set(None);
        let popup = self.native_popup();
        if let Some(p) = popup.as_ref() { p.retire_grab_transfer(); }
        if let Some(selected) = shell.get_selected_item() {
            let retired = self.0.state.borrow_mut().active.replace(selected);
            drop(retired);
        }
        shell.deselect()?;
        if let Some(owner) = popup.as_ref().map(|p| p.0.native.owner()) {
            owner.widget().hide()?;
            if let Some(parent) = owner.transient_for() {
                parent.clear_active_widget_menu_for(self);
                owner.set_transient_for(None).map_err(menu_native_error)?;
            }
        }
        if let Some(attach) = self.get_attach_widget() {
            if let Ok(Some(parent)) = attach.containing_window() { parent.clear_active_widget_menu_for(self); }
        }
        self.widget().set_visible(false)?;
        if let Some(owner) = self.popup_parent_item().or_else(|| self.attached_item()) {
            let _ = owner.widget().queue_draw();
        }
        shell.remove_ordinary_grab()?;
        if let Some(popup) = popup { popup.request_synchronization()?; }
        Ok(())
    }

    fn contains_item(&self, id: MenuItemId) -> Result<bool, ToolkitError> { self.walk(|m| m.shell().items().iter().any(|i| i.id() == id)) }
    fn contains_shell(&self, id: MenuShellId) -> Result<bool, ToolkitError> { self.walk(|m| m.shell().id() == id) }

    fn walk(&self, matches: impl Fn(&Menu) -> bool) -> Result<bool, ToolkitError> {
        let (mut pending, mut visited) = (vec![self.clone()], Vec::new());
        while let Some(menu) = pending.pop() {
            if visited.contains(&menu.id()) { return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Cycle, "menu: cycle")); }
            if matches(&menu) { return Ok(true); }
            visited.push(menu.id());
            pending.extend(menu.shell().items().iter().filter_map(MenuItem::get_submenu));
        }
        Ok(false)
    }

    fn bump(&self) { self.0.state.borrow_mut().revision += 1; }

    fn notify(&self, property: MenuProperty) {
        let name = match property {
            MenuProperty::Active => Some("active"),
            MenuProperty::AccelGroup => Some("accel-group"),
            MenuProperty::AccelPath => Some("accel-path"),
            MenuProperty::Monitor => Some("monitor"),
            MenuProperty::ReserveToggleSize => Some("reserve-toggle-size"),
            MenuProperty::AnchorHints => Some("anchor-hints"),
            MenuProperty::RectAnchorDx => Some("rect-anchor-dx"),
            MenuProperty::RectAnchorDy => Some("rect-anchor-dy"),
            MenuProperty::MenuTypeHint => Some("menu-type-hint"),
            MenuProperty::AttachWidget | MenuProperty::Attachments => None,
        };
        if let Some(name) = name { self.widget().notify_property(name); }
    }
}

fn retire_menu_radio(group: &Rc<RefCell<Vec<Weak<ItemInner>>>>, id: MenuItemId) {
    let remaining: Vec<_> = {
        let mut members = group.borrow_mut();
        members.retain(|m| m.upgrade().is_some_and(|i| i.id != id && !i.body.widget().is_destroyed()));
        members.iter().filter_map(Weak::upgrade).map(MenuItem).map(RadioMenuItem).collect()
    };
    if remaining.len() == 1 { remaining[0].emit_group_changed(); }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuPackDirection { LeftToRight, RightToLeft, TopToBottom, BottomToTop }

impl MenuPackDirection {
    fn horizontal(self) -> bool { matches!(self, Self::LeftToRight | Self::RightToLeft) }
    fn forward(self, rtl: bool) -> bool {
        match self { Self::LeftToRight => !rtl, Self::RightToLeft => rtl, Self::TopToBottom => true, Self::BottomToTop => false }
    }
}

struct MenuFocusBar { bar: MenuBar, allocation: crate::geometry::GdkRectangle, window_allocation: crate::geometry::GdkRectangle }

fn menu_focus_bars(window: &crate::window::Window) -> Result<Vec<MenuFocusBar>, ToolkitError> {
    let root = window.widget();
    let (mut pending, mut bars) = (vec![OwnedWidget::new(window.clone())], Vec::new());
    while let Some(body) = pending.pop() {
        let widget = body.widget_state();
        if !widget.get_mapped() { continue; }
        if let Some(bar) = body.downcast_ref::<MenuBar>()
            .or_else(|| body.downcast_ref::<SlidingController>().map(SlidingController::bar)) {
            if widget.get_realized() {
                let alloc = widget.allocation();
                let (x, y) = widget.translate_coordinates(&root, 0, 0)?
                    .ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation"))?;
                bars.push(MenuFocusBar { bar: bar.clone(), allocation: alloc, window_allocation: menu_rect(x, y, alloc.width, alloc.height) });
            }
        }
        pending.extend(body.all_children().map_err(menu_native_error)?.into_iter().rev());
    }
    Ok(bars)
}

fn menu_focus_sort(bars: &mut Vec<MenuFocusBar>, old: &MenuBar, direction: crate::widget::WidgetFocusDirection, rtl: bool) {
    use crate::widget::WidgetFocusDirection as D;
    let center = |r: MenuRect| (i64::from(r.x) + i64::from(r.width) / 2, i64::from(r.y) + i64::from(r.height) / 2);
    if matches!(direction, D::TabForward | D::TabBackward) {
        bars.sort_by(|a, b| {
            let ((ax, ay), (bx, by)) = (center(a.allocation), center(b.allocation));
            ay.cmp(&by).then_with(|| if rtl { bx.cmp(&ax) } else { ax.cmp(&bx) })
        });
        if direction == D::TabBackward { bars.reverse(); }
        return;
    }
    let is_old = |bar: &MenuFocusBar| bar.bar.shell().id() == old.shell().id();
    let Some(old_rect) = bars.iter().find(|b| is_old(b)).map(|b| b.window_allocation) else { return; };
    let edges = |r: MenuRect| { let (l, t) = (i64::from(r.x), i64::from(r.y)); (l, t, l + i64::from(r.width), t + i64::from(r.height)) };
    let (ol, ot, or, ob) = edges(old_rect);
    let (ox, oy) = ((ol + or) / 2, (ot + ob) / 2);
    bars.retain(|bar| {
        if is_old(bar) { return true; }
        let (l, t, r, b) = edges(bar.window_allocation);
        match direction {
            D::Up => r > ol && l < or && t <= ot,
            D::Down => r > ol && l < or && b >= ob,
            D::Left => b > ot && t < ob && l <= ol,
            D::Right => b > ot && t < ob && r >= or,
            _ => true,
        }
    });
    let reverse = matches!(direction, D::Up | D::Left);
    bars.sort_by(|a, b| {
        let ((ax, ay), (bx, by)) = (center(a.window_allocation), center(b.window_allocation));
        let (pri, sec) = if matches!(direction, D::Up | D::Down) {
            (ay.cmp(&by), (ax - ox).abs().cmp(&(bx - ox).abs()))
        } else {
            (ax.cmp(&bx), (ay - oy).abs().cmp(&(by - oy).abs()))
        };
        pri.then_with(|| if reverse { sec.reverse() } else { sec })
    });
    if reverse { bars.reverse(); }
}

impl MenuBar {
    fn cycle_focus_default(&self, direction: crate::widget::WidgetFocusDirection) -> Result<(), ToolkitError> {
        let mut bars = Vec::new();
        if let Some(window) = self.widget().containing_window()? {
            bars = menu_focus_bars(&window)?;
            let rtl = window.widget().direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft;
            menu_focus_sort(&mut bars, self, direction, rtl);
        }
        let target = bars.iter().position(|b| b.bar.shell().id() == self.shell().id())
            .and_then(|pos| bars.get(pos + 1))
            .and_then(|b| b.bar.shell().items().into_iter().next());
        self.shell().cancel()?;
        target.map_or(Ok(()), |item| item.activate_item())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuBarProperty { PackDirection, ChildPackDirection }

mod sliding;
pub use sliding::SlidingController;

struct MenuBarInner {
    sliding: Option<Box<sliding::State>>,
    shell: Rc<ShellInner>,
    pack: Cell<MenuPackDirection>,
    child_pack: Cell<MenuPackDirection>,
}

#[derive(Clone)]
pub struct MenuBar(Rc<MenuBarInner>);
struct MenuBarClass(Weak<MenuBarInner>);

impl crate::widget::WidgetClass for MenuBarClass {
    fn draw(&self, draw: &crate::widget::WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(slider) = self.0.upgrade().and_then(SlidingController::from_inner) {
            return slider.draw(draw);
        }
        let alloc = draw.widget.allocation();
        let style = draw.widget.get_style_context().map_err(menu_native_error)?
            .capture().map_err(menu_native_error)?.computed();
        let fx = crate::effects::current_effect_settings();
        if style.background_image.is_none()
            && fx.effective_gradients().needs_gradient_pass()
            && alloc.width > 0
            && alloc.height > 0
        {
            let rect = PixelRect::new(i64::from(alloc.x), i64::from(alloc.y), alloc.width as u32, alloc.height as u32)?;
            let base = style.background.convert(crate::color::RgbProfile::Srgb).color.to_pixel();
            let dark = crate::theme::current_theme().variant.is_dark();
            let (top, mid, bot) = if dark {
                (
                    crate::window_chrome::scale_rgb_brightness(base, 1.10),
                    base,
                    crate::window_chrome::scale_rgb_brightness(base, 0.90),
                )
            } else {
                (
                    crate::frame::blend_rgba(base, crate::surface::RgbaPixel::WHITE, 0.42),
                    base,
                    crate::window_chrome::scale_rgb_brightness(base, 0.955),
                )
            };
            let y0 = rect.y() as f64;
            let y1 = rect.bottom() as f64;
            if draw.context.fill_rounded_vertical_gradient(rect, [0.0; 4], top, mid, bot, y0, y1, 0.45)? {
                let bw = style.border_widths.bottom.round() as u32;
                if bw > 0 && style.border_colors()[2].alpha() > 0.0 {
                    let div = style.border_colors()[2].convert(crate::color::RgbProfile::Srgb).color.to_pixel();
                    let line = PixelRect::new(rect.x(), rect.bottom() - i64::from(bw), rect.width(), bw)?;
                    let _ = draw.context.fill(line, div)?;
                }
                return crate::container::draw_container_children(draw);
            }
        }
        crate::container::draw_css_box(&draw.widget, &draw.context, alloc)?;
        crate::container::draw_container_children(draw)
    }
    fn map<'a>(&'a self, widget: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> { Box::pin(widget.map_container_default()) }
    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> { Box::pin(widget.unmap_container_default()) }
    fn preferred_size(&self, _: &WidgetState, axis: crate::widget_layout::WidgetLayoutAxis, for_size: i32) -> MenuAxisSize { self.measure(axis, for_size) }

    fn size_allocate(&self, widget: &WidgetState, rect: MenuRect, baseline: i32) -> Result<(), ToolkitError> {
        let owner = MenuBar(self.0.upgrade().ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?);
        owner.allocate(rect, baseline).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))?;
        widget.set_clip(rect)
    }
}

impl MenuBarClass {
    fn measure(&self, axis: crate::widget_layout::WidgetLayoutAxis, for_size: i32) -> MenuAxisSize {
        self.0.upgrade().and_then(|inner| MenuBar(inner).measure(axis, for_size).ok())
            .unwrap_or(MenuAxisSize { minimum: 0, natural: 0 })
    }
}

impl WidgetObject for MenuBar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.shell().show_all_children() }
}

impl MenuBar {
    pub fn new(environment: &MenuEnvironment) -> Self {
        Self::build(environment, None)
    }

    fn build(environment: &MenuEnvironment, sliding: Option<Box<sliding::State>>) -> Self {
        let bar = Self(Rc::new_cyclic(|weak| MenuBarInner {
            sliding,
            shell: MenuShell::with_widget(
                environment, Rc::new(MenuBarShellClass), WeakShellHost::Bar(weak.clone()),
                WidgetState::with_builtin_class(Rc::new(MenuBarClass(weak.clone())), "GtkMenuBar", "menubar"),
            ),
            pack: Cell::new(MenuPackDirection::LeftToRight),
            child_pack: Cell::new(MenuPackDirection::LeftToRight),
        }));
        let weak = Rc::downgrade(&bar.0);
        bar.widget().set_owned_body_capture(move || weak.upgrade().map(|i| OwnedWidget::new(MenuBar(i))))
            .expect("fresh menu bar retains its real body");
        bar
    }

    pub fn new_from_model(environment: &MenuEnvironment, model: &crate::application::ApplicationMenu) -> Result<Self, ToolkitError> {
        let bar = Self::new(environment);
        bar.shell().bind_model(Some(model), None, false)?;
        Ok(bar)
    }

    pub fn shell(&self) -> MenuShell { MenuShell(self.0.shell.clone(), ShellHost::Bar(self.clone())) }
    pub fn widget(&self) -> WidgetState { self.0.shell.widget.clone() }
    pub fn get_pack_direction(&self) -> MenuPackDirection { self.0.pack.get() }
    pub fn get_child_pack_direction(&self) -> MenuPackDirection { self.0.child_pack.get() }
    pub fn property(&self, property: MenuBarProperty) -> MenuPackDirection {
        match property { MenuBarProperty::PackDirection => self.get_pack_direction(), MenuBarProperty::ChildPackDirection => self.get_child_pack_direction() }
    }
    pub fn set_pack_direction(&self, d: MenuPackDirection) -> Result<(), ToolkitError> { self.set_property(MenuBarProperty::PackDirection, d) }
    pub fn set_child_pack_direction(&self, d: MenuPackDirection) -> Result<(), ToolkitError> { self.set_property(MenuBarProperty::ChildPackDirection, d) }

    pub fn set_property(&self, property: MenuBarProperty, direction: MenuPackDirection) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let (slot, name) = match property {
            MenuBarProperty::PackDirection => (&self.0.pack, "pack-direction"),
            MenuBarProperty::ChildPackDirection => (&self.0.child_pack, "child-pack-direction"),
        };
        if slot.get() == direction { return Ok(()); }
        slot.set(direction);
        self.widget().queue_resize()?;
        for item in self.shell().items() { item.widget().queue_resize()?; }
        self.widget().notify_property(name);
        Ok(())
    }

    fn checked_toggle(item: &MenuItem) -> Result<i32, ToolkitError> {
        let toggle = item.toggle_size_request(0)?;
        if toggle < 0 { return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidGeometry, "menu: invalid toggle size")); }
        Ok(toggle)
    }

    fn gadget_box(&self) -> Result<(crate::css::CssInsets, [i32; 2]), ToolkitError> {
        let style = self.widget().get_style_context().map_err(menu_native_error)?.capture().map_err(menu_native_error)?.computed();
        let bad = |_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidGeometry, "menu: invalid toggle size");
        let sizes = [i32::try_from(style.minimum_width).map_err(bad)?, i32::try_from(style.minimum_height).map_err(bad)?];
        Ok((crate::css_paint::css_gadget_insets(style).map_err(menu_native_error)?, sizes))
    }

    pub fn measure(&self, axis: crate::widget_layout::WidgetLayoutAxis, for_size: i32) -> Result<MenuAxisSize, ToolkitError> {
        if let Some(slider) = self.slider() { return slider.measure(axis); }
        let (insets, [mw, mh]) = self.gadget_box()?;
        let (min, ext, acr) = if axis == crate::widget_layout::WidgetLayoutAxis::Horizontal {
            (mw, insets.horizontal(), insets.vertical())
        } else {
            (mh, insets.vertical(), insets.horizontal())
        };
        let bad = |_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidGeometry, "menu: invalid toggle size");
        let (ext, acr) = (i32::try_from(ext).map_err(bad)?, i32::try_from(acr).map_err(bad)?);
        let inner = if for_size < 0 { for_size } else { for_size.saturating_sub(acr).max(0) };
        let content = self.measure_items(axis, inner)?;
        Ok(MenuAxisSize { minimum: content.minimum.max(min).saturating_add(ext), natural: content.natural.max(min).saturating_add(ext) })
    }

    fn measure_items(&self, axis: crate::widget_layout::WidgetLayoutAxis, for_size: i32) -> Result<MenuAxisSize, ToolkitError> {
        self.shell().refresh_model_actions()?;
        let horiz = axis == crate::widget_layout::WidgetLayoutAxis::Horizontal;
        let mut res = MenuAxisSize { minimum: 0, natural: 0 };
        for item in self.shell().items() {
            if !item.widget().is_visible() { continue; }
            let mut size = item.widget().preferred_axis(axis, for_size).map_err(menu_native_error)?;
            if horiz == self.get_child_pack_direction().horizontal() {
                let t = Self::checked_toggle(&item)?;
                size.minimum += t;
                size.natural += t;
            }
            if horiz == self.get_pack_direction().horizontal() {
                res.minimum += size.minimum;
                res.natural += size.natural;
            } else {
                res.minimum = res.minimum.max(size.minimum);
                res.natural = res.natural.max(size.natural);
            }
        }
        Ok(res)
    }

    pub fn allocate(&self, rect: MenuRect, baseline: i32) -> Result<(), ToolkitError> {
        use crate::widget_layout::WidgetLayoutAxis as A;
        if let Some(slider) = self.slider() { return slider.allocate(rect, baseline); }
        let pack = self.get_pack_direction();
        let horiz = pack.horizontal();
        let (insets, _) = self.gadget_box()?;
        let content = menu_rect(rect.x.saturating_add(insets.left), rect.y.saturating_add(insets.top),
            (rect.width - insets.left - insets.right).max(0), (rect.height - insets.top - insets.bottom).max(0));
        let (extent, cross) = if horiz { (content.width.max(1), content.height.max(1)) } else { (content.height.max(1), content.width.max(1)) };
        let rtl = self.widget().direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft;
        let items: Vec<_> = self.shell().items().into_iter().filter(|i| i.widget().is_visible()).collect();
        let bad = |_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidGeometry, "menu: invalid toggle size");
        let (mut sizes, mut minimum) = (Vec::with_capacity(items.len()), 0_u32);
        for item in &items {
            let size = item.widget().preferred_axis(if horiz { A::Horizontal } else { A::Vertical }, cross).map_err(menu_native_error)?;
            let toggle = Self::checked_toggle(item)?;
            item.toggle_size_allocate(toggle)?;
            let min = (size.minimum + toggle) as u32;
            minimum += min;
            sizes.push(crate::layout::RequestedSize::new(min, (size.natural + toggle) as u32).map_err(bad)?);
        }
        crate::layout::distribute_natural_allocation((extent as u32).saturating_sub(minimum), &mut sizes).map_err(bad)?;
        self.widget().set_allocation_unchecked(rect).map_err(menu_native_error)?;
        let (mut position, mut remaining, mut forward) = (0_i32, extent, pack.forward(rtl));
        for (index, item) in items.iter().enumerate() {
            let size = sizes[index].minimum() as i32;
            remaining -= size;
            if index + 1 == items.len() && item.get_right_justified() { forward = !forward; }
            let origin = if forward { position += size; position - size } else { position + remaining };
            let child = if horiz { menu_rect(content.x + origin, content.y, size, cross) } else { menu_rect(content.x, content.y + origin, cross, size) };
            item.widget().size_allocate_with_baseline(child, baseline).map_err(menu_native_error)?;
        }
        Ok(())
    }
}

struct MenuModelWatch { model: crate::application::ApplicationMenu, handler: HandlerId }
impl Drop for MenuModelWatch { fn drop(&mut self) { self.model.disconnect_changed(self.handler); } }

struct MenuTrackerRow { item: MenuItem, visibility: HandlerId, inserted: Cell<bool> }
impl Drop for MenuTrackerRow { fn drop(&mut self) { self.item.widget().disconnect_changed(self.visibility); } }

enum MenuTrackerNode { Row(MenuTrackerRow), Section(Rc<MenuTrackerSection>) }
impl MenuTrackerNode {
    fn slots(&self) -> usize {
        match self { Self::Row(r) => usize::from(r.inserted.get()), Self::Section(s) => s.slots() }
    }
}

struct MenuTrackerSection {
    with_separators: bool,
    label: Option<String>,
    namespace: Option<String>,
    separator: RefCell<Option<MenuItem>>,
    nodes: RefCell<Vec<MenuTrackerNode>>,
    watch: RefCell<Option<MenuModelWatch>>,
}

impl MenuTrackerSection {
    fn slots(&self) -> usize {
        usize::from(self.separator.borrow().is_some()) + self.nodes.borrow().iter().map(MenuTrackerNode::slots).sum::<usize>()
    }

    fn offset_of(self: &Rc<Self>, target: &Rc<Self>) -> Option<usize> {
        if Rc::ptr_eq(self, target) { return Some(0); }
        let mut offset = usize::from(self.separator.borrow().is_some());
        for node in self.nodes.borrow().iter() {
            if let MenuTrackerNode::Section(section) = node {
                if let Some(inner) = section.offset_of(target) { return Some(offset + inner); }
            }
            offset += node.slots();
        }
        None
    }

    fn node_offset(&self, index: usize) -> usize {
        usize::from(self.separator.borrow().is_some()) + self.nodes.borrow().iter().take(index).map(MenuTrackerNode::slots).sum::<usize>()
    }

    fn find_row(self: &Rc<Self>, item: &MenuItem) -> Option<(Rc<Self>, usize)> {
        for (index, node) in self.nodes.borrow().iter().enumerate() {
            match node {
                MenuTrackerNode::Row(r) if r.item.id() == item.id() => return Some((self.clone(), index)),
                MenuTrackerNode::Section(n) => if let Some(found) = n.find_row(item) { return Some(found); },
                MenuTrackerNode::Row(_) => {}
            }
        }
        None
    }

    fn replace_row_inserted(&self, index: usize, inserted: bool) -> Option<bool> {
        match self.nodes.borrow().get(index) { Some(MenuTrackerNode::Row(r)) => Some(r.inserted.replace(inserted)), _ => None }
    }

    fn collect_items(&self, items: &mut Vec<MenuItem>) {
        for node in self.nodes.borrow().iter() {
            match node { MenuTrackerNode::Row(r) => items.push(r.item.clone()), MenuTrackerNode::Section(n) => n.collect_items(items) }
        }
    }
}

struct MenuModelBinding { model: crate::application::ApplicationMenu, root: RefCell<Option<Rc<MenuTrackerSection>>>, busy: Cell<bool> }
struct MenuTrackerEdit<'a>(&'a MenuModelBinding, bool);
impl Drop for MenuTrackerEdit<'_> { fn drop(&mut self) { self.0.busy.set(self.1); } }
impl MenuModelBinding { fn edit(&self) -> MenuTrackerEdit<'_> { MenuTrackerEdit(self, self.busy.replace(true)) } }

struct ModelMenuButtonClass;
impl crate::widget::ButtonClass for ModelMenuButtonClass {}
impl crate::action::Actionable for MenuItem {}

impl SeparatorMenuItem {
    fn with_section_label(label: &str) -> Result<MenuItem, ToolkitError> {
        let item = MenuItem::with_class(Some(label), false, Rc::new(StandardMenuItemClass))?;
        item.widget().set_constructed_type("GtkSeparatorMenuItem", "separator");
        item.0.labeled_separator.set(true);
        Ok(item)
    }
}

impl MenuShell {
    pub fn bound_model(&self) -> Option<crate::application::ApplicationMenu> {
        self.0.model_binding.borrow().as_ref().map(|b| b.model.clone())
    }

    pub fn bind_model(&self, model: Option<&crate::application::ApplicationMenu>, action_namespace: Option<&str>, with_separators: bool) -> Result<(), ToolkitError> {
        if let Some(ns) = action_namespace { menu_text(ns)?; }
        drop(self.0.model_binding.replace(None));
        for item in self.items() { self.remove(&item)?; }
        let Some(model) = model else { return Ok(()); };
        let binding = Rc::new(MenuModelBinding { model: model.clone(), root: RefCell::new(None), busy: Cell::new(false) });
        self.0.model_binding.replace(Some(binding.clone()));
        let root = self.tracker_section(&binding, model, with_separators, None, action_namespace.map(str::to_owned));
        binding.root.replace(Some(root.clone()));
        {
            let _edit = binding.edit();
            self.tracker_add_items(&binding, &root, model, 0, model.n_items())?;
        }
        self.sync_tracker_separators(&binding)?;
        self.widget().queue_resize()?;
        Ok(())
    }

    fn tracker_section(&self, binding: &Rc<MenuModelBinding>, model: &crate::application::ApplicationMenu, with_separators: bool, label: Option<String>, namespace: Option<String>) -> Rc<MenuTrackerSection> {
        let section = Rc::new(MenuTrackerSection { with_separators, label, namespace, separator: RefCell::new(None), nodes: RefCell::new(Vec::new()), watch: RefCell::new(None) });
        let (shell, source, weak) = (self.downgrade(), Rc::downgrade(binding), Rc::downgrade(&section));
        let handler = model.connect_changed(move |change| {
            let (Some(shell), Some(binding), Some(section)) = (shell.upgrade(), source.upgrade(), weak.upgrade()) else { return; };
            if let Err(e) = shell.tracker_items_changed(&binding, &section, change) { shell.0.class_error.set(Some(e)); }
        });
        section.watch.replace(Some(MenuModelWatch { model: model.clone(), handler }));
        section
    }

    fn is_current_binding(&self, binding: &Rc<MenuModelBinding>) -> bool {
        self.0.model_binding.borrow().as_ref().is_some_and(|b| Rc::ptr_eq(b, binding))
    }

    fn tracker_items_changed(&self, binding: &Rc<MenuModelBinding>, section: &Rc<MenuTrackerSection>, change: &crate::application::ApplicationMenuChange) -> Result<(), ToolkitError> {
        if !self.is_current_binding(binding) { return Ok(()); }
        let stale = || ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation");
        let root = binding.root.borrow().clone().ok_or_else(stale)?;
        if root.offset_of(section).is_none() { return Err(stale()); }
        {
            let _edit = binding.edit();
            let len = section.nodes.borrow().len();
            let pos = change.position.min(len);
            let rem = change.removed.min(len - pos);
            let retired: Vec<_> = section.nodes.borrow_mut().drain(pos..pos + rem).collect();
            for node in retired { self.tracker_remove_node(node); }
            self.tracker_add_items(binding, section, &change.model, pos, change.added)?;
        }
        self.sync_tracker_separators(binding)?;
        self.widget().queue_resize()?;
        Ok(())
    }

    fn tracker_remove_node(&self, node: MenuTrackerNode) {
        match node {
            MenuTrackerNode::Row(row) => { let item = row.item.clone(); drop(row); item.widget().destroy(); }
            MenuTrackerNode::Section(section) => {
                section.watch.borrow_mut().take();
                let sep = section.separator.borrow_mut().take();
                if let Some(sep) = sep { sep.widget().destroy(); }
                for node in std::mem::take(&mut *section.nodes.borrow_mut()) { self.tracker_remove_node(node); }
            }
        }
    }

    fn tracker_add_items(&self, binding: &Rc<MenuModelBinding>, section: &Rc<MenuTrackerSection>, model: &crate::application::ApplicationMenu, position: usize, count: usize) -> Result<(), ToolkitError> {
        use crate::application::ApplicationMenuEntry;
        let stale = || ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation");
        let root = binding.root.borrow().clone().ok_or_else(stale)?;
        for index in position..position + count {
            let Some(entry) = model.entry(index) else { break; };
            if let (ApplicationMenuEntry::Section { label, model }, _) = entry.presented_entry() {
                let nested = self.tracker_section(binding, model, false, label.clone(), linked_namespace(section.namespace.as_deref(), &entry));
                section.nodes.borrow_mut().insert(index, MenuTrackerNode::Section(nested.clone()));
                self.tracker_add_items(binding, &nested, model, 0, model.n_items())?;
                continue;
            }
            let item = self.build_model_item(&entry, section.namespace.as_deref())?;
            let may_disappear = item.may_disappear();
            if !may_disappear {
                let offset = root.offset_of(section).ok_or_else(stale)? + section.node_offset(index);
                let slot = i32::try_from(offset).map_err(|_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidProperty, "menu: invalid property"))?;
                if let Err(e) = self.insert(&item, slot) { item.widget().destroy(); return Err(e); }
            }
            let (shell, source) = (self.downgrade(), Rc::downgrade(binding));
            let visibility = item.widget().connect_changed(move |change| {
                if !matches!(change, crate::widget::WidgetChange::Visible(_)) { return; }
                let (Some(shell), Some(binding)) = (shell.upgrade(), source.upgrade()) else { return; };
                if binding.busy.get() || !shell.is_current_binding(&binding) { return; }
                if let Err(e) = shell.sync_tracker_separators(&binding) { shell.0.class_error.set(Some(e)); }
            })?;
            section.nodes.borrow_mut().insert(index, MenuTrackerNode::Row(MenuTrackerRow { item: item.clone(), visibility, inserted: Cell::new(!may_disappear) }));
            if may_disappear { item.set_tracker_host(self); }
            item.refresh_named_presentation()?;
        }
        Ok(())
    }

    fn tracker_row_visibility(&self, item: &MenuItem, visible: bool) -> Result<(), ToolkitError> {
        let Some(binding) = self.0.model_binding.borrow().clone() else { return Ok(()); };
        let Some(root) = binding.root.borrow().clone() else { return Ok(()); };
        let Some((section, index)) = root.find_row(item) else { return Ok(()); };
        let offset = root.offset_of(&section).ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Stale, "menu: stale operation"))? + section.node_offset(index);
        if section.replace_row_inserted(index, visible) != Some(!visible) { return Ok(()); }
        let changed = if visible {
            let slot = i32::try_from(offset).map_err(|_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidProperty, "menu: invalid property"))?;
            self.insert(item, slot)
        } else {
            self.remove(item).map(drop)
        };
        if let Err(e) = changed { section.replace_row_inserted(index, !visible); return Err(e); }
        if !binding.busy.get() {
            self.sync_tracker_separators(&binding)?;
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    fn sync_tracker_separators(&self, binding: &Rc<MenuModelBinding>) -> Result<(), ToolkitError> {
        let Some(root) = binding.root.borrow().clone() else { return Ok(()); };
        let _edit = binding.edit();
        self.sync_tracker_section(&root, 0, false)?;
        Ok(())
    }

    fn sync_tracker_section(&self, section: &Rc<MenuTrackerSection>, offset: usize, could_have_separator: bool) -> Result<(usize, usize), ToolkitError> {
        let (mut slots, mut shown) = (usize::from(section.separator.borrow().is_some()), 0);
        let nodes: Vec<_> = section.nodes.borrow().iter().map(|n| match n {
            MenuTrackerNode::Row(r) => Err((r.item.clone(), r.inserted.get())),
            MenuTrackerNode::Section(s) => Ok(s.clone()),
        }).collect();
        for node in nodes {
            match node {
                Err((item, inserted)) => {
                    slots += usize::from(inserted);
                    shown += usize::from(inserted && item.widget().is_visible());
                }
                Ok(nested) => {
                    let sep = (section.with_separators && shown > 0) || nested.label.is_some();
                    let (inner, counted) = self.sync_tracker_section(&nested, offset + slots, sep)?;
                    slots += inner;
                    shown += counted;
                }
            }
        }
        let (wanted, present) = (could_have_separator && shown != 0, section.separator.borrow().is_some());
        if wanted && !present {
            let sep = match &section.label {
                Some(label) => SeparatorMenuItem::with_section_label(label)?,
                None => SeparatorMenuItem::new()?.menu_item(),
            };
            sep.widget().set_visible(true)?;
            let slot = i32::try_from(offset).map_err(|_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidProperty, "menu: invalid property"))?;
            if let Err(e) = self.insert(&sep, slot) { sep.widget().destroy(); return Err(e); }
            section.separator.replace(Some(sep));
            slots += 1;
        } else if !wanted && present {
            let sep = section.separator.borrow_mut().take();
            if let Some(sep) = sep { sep.widget().destroy(); }
            slots -= 1;
        }
        Ok((slots, shown + usize::from(wanted)))
    }

    fn build_model_item(&self, entry: &crate::application::ApplicationMenuEntry, namespace: Option<&str>) -> Result<MenuItem, ToolkitError> {
        use crate::application::{ApplicationMenuAttribute, ApplicationMenuEntry};
        let submenu_action = entry.attribute(|a| match a { ApplicationMenuAttribute::SubmenuAction(s) => Some(s.clone()), _ => None });
        let link_ns = linked_namespace(namespace, entry);
        let (entry, icon) = entry.presented_entry();
        let (label, named, submenu) = match entry {
            ApplicationMenuEntry::Item(i) => (i.label.as_str(), None, i.submenu.as_ref()),
            ApplicationMenuEntry::NamedAction { label, action, target, submenu, hidden_when } => (label.as_str(), Some((action, target, *hidden_when)), submenu.as_ref()),
            _ => return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidProperty, "menu: invalid property")),
        };
        let namespaced = |name: &str| namespace.map_or_else(|| name.to_owned(), |ns| format!("{ns}.{name}"));
        let item = MenuItem::new_with_mnemonic(label)?;
        if let Some((name, target, hidden_when)) = named {
            item.button().set_class(Some(Rc::new(ModelMenuButtonClass)))?;
            item.widget().set_action_name(Some(&namespaced(name)))?;
            item.widget().set_action_target_value(target.clone())?;
            item.install_named_presentation(hidden_when)?;
        }
        match (submenu, icon) {
            (Some(child), _) => {
                let submenu = Menu::new(&self.0.environment)?;
                submenu.shell().bind_model(Some(child), link_ns.as_deref(), true)?;
                item.set_submenu(Some(&submenu))?;
                if let Some(action) = submenu_action { item.request_submenu_shown_on_show(&submenu, namespaced(&action))?; }
            }
            (None, Some(icon)) => {
                let image = crate::image::Image::new();
                image.set_icon_provider(self.0.environment.0.image_provider.clone()).map_err(menu_image_error)?;
                image.set_pixel_size(IMAGE_MENU_PIXEL_SIZE).map_err(menu_image_error)?;
                image.set_from_gicon(Some(icon.clone()), crate::icon_set::IconSize::MENU).map_err(menu_image_error)?;
                image.widget().set_visible(true)?;
                item.button().set_image(Some(&image))?;
                item.button().set_image_spacing(MODEL_MENU_IMAGE_SPACING);
                item.button().set_always_show_image(true)?;
            }
            (None, None) => {}
        }
        item.widget().set_visible(true)?;
        Ok(item)
    }

    pub fn refresh_model_actions(&self) -> Result<(), ToolkitError> {
        let items = match self.0.model_binding.borrow().clone().and_then(|b| b.root.borrow().clone()) {
            Some(root) => { let mut items = Vec::new(); root.collect_items(&mut items); items }
            None => self.items(),
        };
        for item in items {
            item.refresh_named_presentation()?;
            if let Some(submenu) = item.get_submenu() { submenu.shell().refresh_model_actions()?; }
        }
        Ok(())
    }
}

const MODEL_MENU_IMAGE_SPACING: u32 = 6;

pub(crate) fn linked_namespace(namespace: Option<&str>, entry: &crate::application::ApplicationMenuEntry) -> Option<String> {
    let own = entry.attribute(|a| match a { crate::application::ApplicationMenuAttribute::ActionNamespace(o) => Some(o.clone()), _ => None });
    match (namespace, own) {
        (Some(ns), Some(own)) => Some(format!("{ns}.{own}")),
        (None, Some(own)) => Some(own),
        (ns, None) => ns.map(str::to_owned),
    }
}

impl MenuItem {
    fn request_submenu_shown_on_show(&self, submenu: &Menu, action: String) -> Result<(), ToolkitError> {
        let weak = self.downgrade();
        submenu.widget().connect_changed(move |change| {
            let crate::widget::WidgetChange::Visible(shown) = change else { return; };
            if let Some(item) = weak.upgrade() {
                if let Err(e) = item.request_submenu_shown(&action, shown.current) { item.0.class_error.set(Some(e)); }
            }
        })?;
        Ok(())
    }

    pub(crate) fn request_submenu_shown(&self, action: &str, shown: bool) -> Result<(), ToolkitError> {
        let (group, name) = match action.split_once('.') { Some((p, n)) => (self.resolve_named_group(p)?, n), None => (None, action) };
        let Some(group) = group else { return Ok(()); };
        if group.action_info(name).and_then(|i| i.state).is_some_and(|s| s.value().is::<bool>()) {
            group.set_state(name, crate::action::WidgetActionState::new(shown))
                .map_err(|_| ToolkitError::new(ErrorDomain::Menu, ErrorKind::Io, "menu: action binding"))?;
        }
        Ok(())
    }
}

fn menu_image_error(error: crate::image::ImageError) -> ToolkitError {
    if error.has_tag("image: missing icon provider") {
        ToolkitError::new(ErrorDomain::Menu, ErrorKind::NotFound, "menu: missing image provider")
    } else {
        ToolkitError::new(ErrorDomain::Menu, ErrorKind::Io, "menu: image resolution")
    }
}

impl Menu {
    pub fn new_from_model(environment: &MenuEnvironment, model: &crate::application::ApplicationMenu) -> Result<Self, ToolkitError> {
        let menu = Self::new(environment)?;
        menu.shell().bind_model(Some(model), None, true)?;
        Ok(menu)
    }
}

struct MenuNamedGroupWatch { group: crate::action::WidgetActionGroup, handler: HandlerId }
impl Drop for MenuNamedGroupWatch { fn drop(&mut self) { self.group.disconnect(self.handler); } }

struct MenuNamedWidgetWatch { widget: crate::widget::WeakWidgetState, handler: HandlerId, parent: HandlerId, hierarchy: HandlerId }
impl Drop for MenuNamedWidgetWatch {
    fn drop(&mut self) {
        use crate::widget::WidgetParentLifecycleKind as K;
        if let Some(w) = self.widget.upgrade() {
            w.disconnect_action_binding_changed(self.handler);
            w.disconnect_parent_lifecycle(K::ParentSet, self.parent);
            w.disconnect_parent_lifecycle(K::HierarchyChanged, self.hierarchy);
        }
    }
}

struct MenuNamedPrimaryWatch { application: crate::application::WeakApplication, handler: HandlerId }
impl Drop for MenuNamedPrimaryWatch {
    fn drop(&mut self) { if let Some(app) = self.application.upgrade() { app.disconnect_primary_accel_changed(self.handler); } }
}

fn refresh_named_on<T>(weak: WeakMenuItem) -> impl Fn(&T) + 'static {
    move |_| {
        if let Some(item) = weak.upgrade() {
            if let Err(e) = item.refresh_named_presentation() { item.0.class_error.set(Some(e)); }
        }
    }
}

struct MenuNamedPresentation {
    hidden_when: crate::application::ApplicationMenuHideWhen,
    host: RefCell<Option<WeakMenuShell>>,
    caption: crate::accelerator::AcceleratorLabel,
    primary: RefCell<Option<MenuNamedPrimaryWatch>>,
    group: RefCell<Option<MenuNamedGroupWatch>>,
    ancestry: RefCell<Vec<MenuNamedWidgetWatch>>,
}

impl MenuItem {
    fn tracker_host(&self) -> Option<MenuShell> { self.0.named_presentation.borrow().clone()?.host.borrow().as_ref()?.upgrade() }
    fn set_tracker_host(&self, shell: &MenuShell) {
        if let Some(p) = self.0.named_presentation.borrow().as_ref() { p.host.replace(Some(shell.downgrade())); }
    }
    fn may_disappear(&self) -> bool {
        self.0.named_presentation.borrow().as_ref().is_some_and(|p| p.hidden_when != crate::application::ApplicationMenuHideWhen::Never)
    }

    fn named_roots(&self) -> Vec<WidgetState> {
        let mut roots = vec![self.widget()];
        let mut shell = self.parent_shell();
        if shell.is_none() {
            shell = self.tracker_host();
            roots.extend(shell.as_ref().map(MenuShell::widget));
        }
        while let Some(cur) = shell {
            if let Some(attached) = cur.as_menu().and_then(|m| m.get_attach_widget()) { roots.push(attached); }
            shell = cur.get_parent_shell();
        }
        roots
    }

    fn resolve_named_window(&self) -> Result<Option<crate::window::Window>, ToolkitError> {
        for root in self.named_roots() {
            if let Some(w) = root.containing_window()? { return Ok(Some(w)); }
        }
        Ok(None)
    }

    fn resolve_named_group(&self, prefix: &str) -> Result<Option<crate::action::WidgetActionGroup>, ToolkitError> {
        for root in self.named_roots() {
            if let Some(g) = root.get_action_group(prefix)? { return Ok(Some(g)); }
        }
        Ok(None)
    }

    fn install_named_presentation(&self, hidden_when: crate::application::ApplicationMenuHideWhen) -> Result<(), ToolkitError> {
        let caption = crate::accelerator::AcceleratorLabel::new(
            self.get_label()?.as_deref().unwrap_or_default(), crate::accelerator::AcceleratorPolicy::default(),
        ).map_err(|e| ToolkitError::message(ErrorDomain::Menu, ErrorKind::InvalidText, format!("menu: accelerator label: {:?}", MenuErrorCause::new(e))))?;
        caption.label().set_use_underline(self.get_use_underline()?)?;
        caption.label().set_mnemonic_widget(Some(&self.widget()))?;
        caption.widget_state().set_visible(true)?;
        self.button().set_child(Some(&OwnedWidget::new(caption.clone())))?;
        self.0.named_presentation.replace(Some(Rc::new(MenuNamedPresentation {
            hidden_when, host: RefCell::new(None), caption,
            primary: RefCell::new(None), group: RefCell::new(None), ancestry: RefCell::new(Vec::new()),
        })));
        let (read, write) = (self.downgrade(), self.downgrade());
        let stale = || ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale");
        self.widget().install_action_presentation(Some(Rc::new(crate::action::WidgetActionPresentation::toggle(
            move || read.upgrade().map(|i| i.0.body.is_active()).ok_or_else(stale),
            move |active| {
                let item = write.upgrade().ok_or_else(stale)?;
                let freeze = item.widget().freeze_notify();
                item.0.body.synchronize_active(active)
                    .map_err(|err| ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("widget action sync: widget: {err:?}")))?;
                freeze.finish();
                Ok(())
            },
        ))))?;
        Ok(())
    }

    fn refresh_named_presentation(&self) -> Result<(), ToolkitError> {
        use crate::application::ApplicationMenuHideWhen;
        let Some(p) = self.0.named_presentation.borrow().clone() else { return Ok(()); };
        let mut ancestry: Vec<WidgetState> = Vec::new();
        for root in self.named_roots() {
            let mut node = Some(root);
            while let Some(w) = node {
                if ancestry.iter().any(|e| e.shares_state_with(&w)) { break; }
                node = w.container_parent();
                ancestry.push(w);
            }
        }
        let (name, target) = (self.widget().get_action_name(), self.widget().get_action_target_value());
        let named = name.as_deref().and_then(|n| n.split_once('.'));
        let group = match named { Some((prefix, _)) => self.resolve_named_group(prefix)?, None => None };
        let app = self.resolve_named_window()?.as_ref().and_then(crate::window::Window::get_application);
        let primary = name.as_deref().and_then(|n| app.as_ref()?.primary_accel_key(n, target.as_deref()));
        let info = named.and_then(|(_, a)| group.as_ref()?.action_info(a));
        if self.widget().action_synchronization_error().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Io, "menu: action binding"));
        }
        let binding = self.widget().action_binding_snapshot()
            .ok_or(ToolkitError::new(ErrorDomain::Menu, ErrorKind::Io, "menu: action binding"))?;
        let kind = if info.is_some() && binding.can_activate {
            match binding.role {
                crate::action::WidgetActionRole::Normal => MenuItemKind::Plain,
                crate::action::WidgetActionRole::Check => MenuItemKind::Check,
                crate::action::WidgetActionRole::Radio => MenuItemKind::Radio,
            }
        } else { MenuItemKind::Plain };
        let (active, enabled) = (binding.can_activate && binding.active, binding.can_activate && binding.enabled);
        let visible = match p.hidden_when {
            ApplicationMenuHideWhen::Never => true,
            ApplicationMenuHideWhen::ActionMissing => info.is_some(),
            ApplicationMenuHideWhen::ActionDisabled => enabled,
        };
        let mut widgets = Vec::with_capacity(ancestry.len());
        for w in &ancestry {
            let lifecycle = |k| w.connect_parent_lifecycle(k, true, refresh_named_on(self.downgrade()));
            widgets.push(MenuNamedWidgetWatch {
                widget: w.downgrade(),
                handler: w.connect_action_binding_changed(refresh_named_on(self.downgrade()))?,
                parent: lifecycle(crate::widget::WidgetParentLifecycleKind::ParentSet)?,
                hierarchy: lifecycle(crate::widget::WidgetParentLifecycleKind::HierarchyChanged)?,
            });
        }
        let group_watch = match (&group, named) {
            (Some(group), Some((_, action))) => {
                let (weak, action) = (self.downgrade(), action.to_owned());
                let handler = group.connect_changed(move |changed| {
                    if changed == &action {
                        if let Some(item) = weak.upgrade() {
                            if let Err(e) = item.refresh_named_presentation() { item.0.class_error.set(Some(e)); }
                        }
                    }
                });
                Some(MenuNamedGroupWatch { group: group.clone(), handler })
            }
            _ => None,
        };
        let primary_watch = app.as_ref().map(|app| {
            let weak = self.downgrade();
            let handler = app.connect_primary_accel_changed(move |change| {
                let Some(item) = weak.upgrade() else { return; };
                if item.widget().get_action_name().as_deref() != Some(change.name.as_str()) { return; }
                let target = item.widget().get_action_target_value();
                let matches = match (target.as_deref(), change.target.as_deref()) {
                    (None, None) => true,
                    (Some(t), Some(c)) => t.downcast_ref::<crate::variant::VariantValue>().is_some_and(|v| v.text_equivalent(c)),
                    _ => false,
                };
                if matches {
                    if let Err(e) = item.refresh_named_presentation() { item.0.class_error.set(Some(e)); }
                }
            });
            MenuNamedPrimaryWatch { application: app.downgrade(), handler }
        });
        p.primary.replace(primary_watch);
        p.ancestry.replace(widgets);
        p.group.replace(group_watch);
        let radio = kind == MenuItemKind::Radio;
        if self.kind() != kind || self.0.body.is_active() != active || self.0.state.borrow().draw_as_radio != radio {
            self.0.model_kind.set(Some(kind));
            self.0.state.borrow_mut().draw_as_radio = radio;
        }
        self.0.body.set_draw_indicator(kind != MenuItemKind::Plain)?;
        let primary = primary.unwrap_or(crate::accelerator::AcceleratorKey { keyval: 0, modifiers: 0 });
        if p.caption.get_accel() != primary {
            p.caption.set_accel(primary)
                .map_err(|e| ToolkitError::message(ErrorDomain::Menu, ErrorKind::InvalidText, format!("menu: accelerator label: {:?}", MenuErrorCause::new(e))))?;
        }
        let host = p.host.borrow().as_ref().and_then(WeakMenuShell::upgrade);
        match host {
            Some(host) => host.tracker_row_visibility(self, visible)?,
            None => self.widget().set_visible(visible)?,
        }
        self.widget().queue_draw()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{EventRuntime, MainContext};
    use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GDK_BUTTON_PRIMARY};

    #[test]
    #[ignore = "requires a native display (e.g. xvfb-run)"]
    fn refreshed_combo_rows_use_the_existing_menu_bin() {
        use crate::application::ApplicationRuntime;
        use crate::toolkit_init::GtkInitialization;
        use std::time::{Duration, Instant};

        let manager = crate::GdkNativeDisplayManager::new();
        let runtime = ApplicationRuntime::with_display_manager(&manager);
        let init = GtkInitialization::new(&runtime);
        let timeout = Duration::from_secs(5);
        let mut args = vec!["combo-test".into()];
        let check = init.init_check(&mut args);
        assert!(runtime.context().wait_future(check, timeout).unwrap());
        let window = crate::Window::with_environment(&runtime.window_environment()).unwrap();
        let combo = crate::combo_box::ComboBoxText::new().unwrap();
        combo.append_text("Old").unwrap();
        window.add_child(&OwnedWidget::new(combo.clone())).unwrap();
        window.widget().show_all().unwrap();
        let wait_for = |ready: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !ready() {
                assert!(start.elapsed() < timeout);
                runtime.main_loop().main_iteration_do(false).unwrap();
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        wait_for(&|| combo.widget().get_mapped());
        let menu = combo.combo_box().popup_menu().unwrap();
        combo.combo_box().popup().unwrap();
        wait_for(&|| menu.widget().get_realized());
        combo.combo_box().popdown().unwrap();
        wait_for(&|| !menu.widget().get_mapped());

        combo.remove_all();
        combo.append_text("First").unwrap();
        combo.append_text("Second").unwrap();
        let native = menu.native_ready().unwrap();
        let rows = menu.shell().items();
        assert_eq!(rows.len(), 2);
        for row in rows {
            let parent = row.widget().get_parent_window().unwrap().unwrap();
            assert!(parent.shares_object_with(&native.bin.window));
        }
    }

    #[test]
    fn combo_popup_grabs_parent_input_until_dismissed() {
        let parent = crate::window::Window::new();
        let combo = crate::combo_box::ComboBoxText::new().unwrap();
        combo.append_text("Off").unwrap();
        combo.append_text("Automatic").unwrap();
        combo.set_active(Some(1)).unwrap();
        parent.add_child(&OwnedWidget::new(combo.clone())).unwrap();
        parent.widget().show_all().unwrap();

        let menu = combo.combo_box().popup_menu().unwrap();
        let popup = menu.toplevel().unwrap();
        let original = popup.get_group();
        popup.set_transient_for(Some(&parent)).unwrap();
        menu.widget().show_all().unwrap();
        menu.shell().select_first(false).unwrap();
        let grab = parent.get_group().get_current_grab().unwrap();
        assert!(grab.widget_state().shares_state_with(&menu.widget()));

        menu.shell().cancel().unwrap();
        assert!(parent.get_group().get_current_grab().is_none());
        assert_eq!(combo.combo_box().get_active().unwrap(), Some(1));
        popup.set_transient_for(None).unwrap();
        assert!(popup.get_group().same_group(&original));
    }

    #[test]
    fn outside_press_dismisses_nested_menu_without_waiting_for_release() {
        let env = MenuEnvironment::default();
        let bar = MenuBar::new(&env);
        let file = Menu::new(&env).unwrap();
        let recent = Menu::new(&env).unwrap();

        // Attach after selection so this headless test needs no popup timer.
        for (shell, label, submenu) in [
            (bar.shell(), "File", Some(&file)),
            (file.shell(), "Recent Files", Some(&recent)),
            (recent.shell(), "example.txt", None),
        ] {
            let item = MenuItem::new_with_label(label).unwrap();
            shell.append(&item).unwrap();
            shell.widget().show_all().unwrap();
            shell.select_item(&item).unwrap();
            if let Some(menu) = submenu {
                item.set_submenu(Some(menu)).unwrap();
                menu.shell().set_popup_parent(Some(&shell)).unwrap();
            }
        }

        let runtime = EventRuntime::new(MainContext::new());
        let outside = Button::new("Outside");
        let mut press = GdkEvent::new(GdkEventType::ButtonPress);
        press.set_payload(GdkEventPayload::Button {
            pointer: Default::default(),
            button: GDK_BUTTON_PRIMARY,
        }).unwrap();
        let _scope = bar.widget().scope_event_runtime(&runtime).unwrap();
        runtime.with_current_event(&outside.widget(), &press, || {
            assert!(recent.shell().handle_button_press(&press).unwrap());
        }).unwrap();

        for shell in [bar.shell(), file.shell(), recent.shell()] {
            assert!(!shell.is_active());
            assert!(shell.get_selected_item().is_none());
        }
        assert!(!file.widget().is_visible());
        assert!(!recent.widget().is_visible());
    }

    #[test]
    fn nested_submenu_escape_left_rtl_and_arrow_release_guard() {
        let env = MenuEnvironment::default();
        env.set_popup_delay_milliseconds(0);
        let bar = MenuBar::new(&env);
        let file = Menu::new(&env).unwrap();
        let recent = Menu::new(&env).unwrap();

        let file_h = MenuItem::new_with_label("File").unwrap();
        let recent_h = MenuItem::new_with_label("Recent files").unwrap();
        let doc1 = MenuItem::new_with_label("Draft 03.txt").unwrap();
        let hits = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let h = hits.clone();
        doc1.connect_activate(move |_| h.set(h.get() + 1));

        bar.shell().append(&file_h).unwrap();
        file.shell().append(&recent_h).unwrap();
        recent.shell().append(&doc1).unwrap();
        for s in [bar.shell(), file.shell(), recent.shell()] { s.widget().show_all().unwrap(); }
        if let Some(t) = file.toplevel() { t.widget().show_all().unwrap(); }
        if let Some(t) = recent.toplevel() { t.widget().show_all().unwrap(); }

        // Select before attaching submenus so this headless unit test needs no native display.
        bar.shell().select_item(&file_h).unwrap();
        file_h.set_submenu(Some(&file)).unwrap();
        file.shell().set_popup_parent(Some(&bar.shell())).unwrap();
        file.shell().select_item(&recent_h).unwrap();
        recent_h.set_submenu(Some(&recent)).unwrap();
        recent.shell().set_popup_parent(Some(&file.shell())).unwrap();
        recent.widget().set_visible(true).unwrap();
        recent.widget().set_mapped(true).unwrap();
        recent.shell().select_item(&doc1).unwrap();
        assert!(recent_h.submenu_is_mapped());

        let key_press = |name: &str| {
            let mut ev = GdkEvent::new(GdkEventType::KeyPress);
            ev.set_payload(GdkEventPayload::Key {
                keyval: crate::keysym::keyval_from_name(name),
                hardware_keycode: 0, group: 0, state: 0, time: 100, text: Vec::new(), is_modifier: false,
            }).unwrap();
            ev
        };

        // First Escape closes ONLY child submenu and restores arrow while keeping File active.
        assert!(recent.shell().handle_key_event(&key_press("Escape")).unwrap());
        assert!(!recent.widget().is_visible());
        assert!(!recent_h.submenu_is_mapped());
        assert!(bar.shell().is_active());
        assert_eq!(file.shell().get_selected_item().unwrap().id(), recent_h.id());

        // Left in LTR closes child submenu.
        recent.shell().set_popup_parent(Some(&file.shell())).unwrap();
        recent.widget().set_visible(true).unwrap();
        recent.widget().set_mapped(true).unwrap();
        recent.shell().select_item(&doc1).unwrap();
        assert!(recent.shell().handle_key_event(&key_press("Left")).unwrap());
        assert!(!recent.widget().is_visible());

        // Right in RTL closes child submenu.
        recent.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
        recent.shell().set_popup_parent(Some(&file.shell())).unwrap();
        recent.widget().set_visible(true).unwrap();
        recent.widget().set_mapped(true).unwrap();
        recent.shell().select_item(&doc1).unwrap();
        assert!(recent.shell().handle_key_event(&key_press("Right")).unwrap());
        assert!(!recent.widget().is_visible());

        // Second Escape dismisses File and deactivates MenuBar.
        assert!(file.shell().handle_key_event(&key_press("Escape")).unwrap());
        assert!(!bar.shell().is_active());

        // Press on parent submenu item must not activate first child on immediate release.
        file_h.set_submenu(None).unwrap();
        recent_h.set_submenu(None).unwrap();
        bar.shell().select_item(&file_h).unwrap();
        file_h.set_submenu(Some(&file)).unwrap();
        file.shell().set_popup_parent(Some(&bar.shell())).unwrap();
        file.shell().select_item(&recent_h).unwrap();
        recent_h.set_submenu(Some(&recent)).unwrap();
        recent.shell().set_popup_parent(Some(&file.shell())).unwrap();
        recent.widget().set_visible(false).unwrap();
        let rt = EventRuntime::new(MainContext::new());
        let _scope = bar.widget().scope_event_runtime(&rt).unwrap();
        let mut press = GdkEvent::new(GdkEventType::ButtonPress);
        press.set_payload(GdkEventPayload::Button { pointer: Default::default(), button: GDK_BUTTON_PRIMARY }).unwrap();
        let mut release = GdkEvent::new(GdkEventType::ButtonRelease);
        release.set_payload(GdkEventPayload::Button { pointer: Default::default(), button: GDK_BUTTON_PRIMARY }).unwrap();
        rt.with_current_event(&recent_h.widget(), &press, || {
            let _ = file.shell().handle_button_press(&press);
        }).unwrap();
        recent.shell().select_item(&doc1).unwrap();
        rt.with_current_event(&doc1.widget(), &release, || {
            let _ = recent.shell().handle_button_release(&release);
        }).unwrap();
        assert_eq!(hits.get(), 0, "release over overlapping first child must not fire activate");
    }
}
