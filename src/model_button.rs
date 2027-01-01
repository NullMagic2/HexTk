//! Model-menu button with class-drawn check, radio, or submenu-arrow indicator gadget.

use crate::box_layout::BoxOrientation;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, LogicalRect};
use crate::icon_set::IconSize;
use crate::image::{Image, ImageGicon, ImageIconProvider, ImagePixels, ImageStorageType};
use crate::popover::{Popover, PopoverMenu, WeakPopover};
use crate::signal::HandlerId;
use crate::stack::{Stack, WeakStack};
use crate::style_context::StyleCapture;
use crate::widget::{Button, ButtonRelief, Label, WidgetDrawContext, WidgetError, WidgetState, WidgetStateFlags};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{WidgetAlignment, WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const MODEL_BUTTON_CONTENT_GAP: u32 = 6;
const INDICATOR_DEFAULT_SIZE: u32 = 16;
const NOTIFY_DETAILS: &[&str] = &["role", "icon", "text", "use-markup", "active", "menu-name", "inverted", "centered", "iconic"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelButtonRole { Normal, Check, Radio }

#[derive(Clone)]
pub enum ModelButtonValue { Bool(bool), Text(Option<String>), Role(ModelButtonRole), Icon(Option<Arc<ImageGicon>>) }

fn source(e: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Menu, ErrorKind::InvalidArgument, format!("model button: source: {:?}", e.to_string()))
}
fn class_error(e: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)))
}

#[derive(Clone)]
struct State { role: ModelButtonRole, active: bool, centered: bool, iconic: bool, inverted: bool, menu_name: Option<String> }
impl State {
    fn needs_indicator(&self) -> bool { self.role != ModelButtonRole::Normal || self.menu_name.is_some() }
    fn indicator_checked(&self) -> bool { self.role != ModelButtonRole::Normal && self.active && self.menu_name.is_none() }
    fn indicator_node(&self) -> (&'static str, bool) {
        if self.menu_name.is_some() { return ("arrow", !self.iconic); }
        let (name, vis) = match self.role {
            ModelButtonRole::Normal => ("check", false),
            ModelButtonRole::Check => ("check", true),
            ModelButtonRole::Radio => ("radio", true),
        };
        (name, vis && !self.iconic)
    }
}

#[doc(hidden)]
pub struct Inner {
    button: Button,
    content: WidgetBox,
    label: Label,
    image: Image,
    state: RefCell<State>,
    indicator_allocation: Cell<Option<GdkRectangle>>,
    hosts: RefCell<(Option<WeakStack>, Option<WeakPopover>)>,
    clicked: Cell<Option<HandlerId>>,
    error: RefCell<Option<ToolkitError>>,
    notify_handlers: RefCell<Vec<HandlerId>>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.clicked.take() { self.button.disconnect_clicked(h); }
        for h in self.notify_handlers.get_mut().drain(..) { self.button.widget().disconnect_notify(h); }
    }
}

#[derive(Clone)]
pub struct ModelButton(Rc<Inner>);
crate::impl_rc_handle!(ModelButton => Inner);
pub type WeakModelButton = crate::handle::WeakHandle<ModelButton>;

impl WidgetObject for ModelButton {
    fn connect_action_activation(&self, cb: crate::widget_object::WidgetActivationObserver) -> Result<Option<crate::widget_object::WidgetActivationConnection>, ToolkitError> {
        crate::widget_object::WidgetActivationConnection::for_button(&self.0.button, cb).map(Some)
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.button.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.button.forall_children() }
}

impl ModelButton {
    pub fn new() -> Result<Self, ToolkitError> {
        let button = Button::new("");
        button.widget().set_constructed_type("GtkModelButton", "modelbutton");
        button.set_relief(ButtonRelief::None).map_err(source)?;
        let content = WidgetBox::new(BoxOrientation::Horizontal, MODEL_BUTTON_CONTENT_GAP as i16);
        content.widget().set_visible(true).map_err(source)?;
        let label = Label::new("");
        label.set_xalign(0.0);
        label.set_mnemonic_widget(Some(button.widget())).map_err(source)?;
        let image = Image::new();
        // synchronize() owns the two faces. A parent show_all must not reveal an empty icon.
        image.widget().set_no_show_all(true)?;
        label.widget().set_no_show_all(true)?;
        content.pack_start(OwnedWidget::new(image.clone()), false, true, 0).map_err(source)?;
        content.pack_start(OwnedWidget::new(label.clone()), false, true, 0).map_err(source)?;
        button.set_child(Some(&OwnedWidget::new(content.clone()))).map_err(source)?;
        let val = Self(Rc::new(Inner {
            button, content, label, image, indicator_allocation: Cell::new(None),
            state: RefCell::new(State { role: ModelButtonRole::Normal, active: false, centered: false, iconic: false, inverted: false, menu_name: None }),
            hosts: RefCell::new((None, None)), clicked: Cell::new(None), error: RefCell::new(None), notify_handlers: RefCell::new(Vec::new()),
        }));
        let weak = Rc::downgrade(&val.0);
        let h = val.button().connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() { let v = ModelButton(inner); if let Err(e) = v.clicked_default() { v.0.error.replace(Some(e)); } }
        }).map_err(source)?;
        val.0.clicked.set(Some(h));
        val.widget().tag_model_button(val.downgrade());
        val.widget().install_action_presentation(Some(Rc::new(val.action_presentation()))).map_err(source)?;
        Ok(val)
    }

    fn action_presentation(&self) -> crate::action::WidgetActionPresentation {
        use crate::action::WidgetActionRole;
        let up = |w: &std::rc::Weak<Inner>| w.upgrade().map(ModelButton).ok_or_else(|| ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale"));
        let err = |e: ToolkitError| ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("widget action sync: source: {:?}", Some(Box::new(e))));
        let (r, w, rl) = (Rc::downgrade(&self.0), Rc::downgrade(&self.0), Rc::downgrade(&self.0));
        crate::action::WidgetActionPresentation::toggle(
            move || Ok(up(&r)?.0.state.borrow().active),
            move |active| up(&w)?.set_property("active", ModelButtonValue::Bool(active)).map_err(err),
        ).with_role(move |rv| {
            let rv = match rv { WidgetActionRole::Normal => ModelButtonRole::Normal, WidgetActionRole::Check => ModelButtonRole::Check, WidgetActionRole::Radio => ModelButtonRole::Radio };
            up(&rl)?.set_property("role", ModelButtonValue::Role(rv)).map_err(err)
        })
    }

    pub fn widget(&self) -> WidgetState { self.0.button.widget().clone() }
    pub fn downgrade(&self) -> WeakModelButton { crate::handle::RcHandle::downgrade(self) }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn content(&self) -> WidgetBox { self.0.content.clone() }
    pub fn label(&self) -> Label { self.0.label.clone() }
    pub fn image(&self) -> Image { self.0.image.clone() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }

    fn synchronize(&self) -> Result<(), ToolkitError> {
        let s = self.0.state.borrow().clone();
        let w = self.widget();
        self.button().set_relief(if s.iconic { ButtonRelief::Normal } else { ButtonRelief::None }).map_err(source)?;
        w.set_css_node_name(s.iconic.then_some("button")).map_err(source)?;
        let ctx = w.get_style_context().map_err(source)?;
        for cls in ["model", "image-button"] { if s.iconic { ctx.add_class(cls).map_err(source)?; } else { ctx.remove_class(cls); } }
        if s.iconic && s.indicator_checked() { w.set_state_flags(WidgetStateFlags::CHECKED, false).map_err(source)?; }
        else { w.unset_state_flags(WidgetStateFlags::CHECKED).map_err(source)?; }
        self.content().widget().set_alignment(WidgetLayoutAxis::Horizontal, if s.centered { WidgetAlignment::Center } else { WidgetAlignment::Fill });
        let (has_icon, has_text) = (self.image().storage_type() != ImageStorageType::Empty, !self.label().text().is_empty());
        self.image().widget().set_visible(has_icon && (s.iconic || !has_text)).map_err(source)?;
        self.label().widget().set_visible(has_text && (!s.iconic || !has_icon)).map_err(source)
    }

    fn set_markup_property(&self, enabled: bool) -> Result<(), ToolkitError> {
        let before = self.label().use_markup();
        if before == enabled { return Ok(()); }
        let res = self.label().set_use_markup(enabled);
        self.synchronize()?;
        if res.is_ok() || self.label().use_markup() != before || res.as_ref().is_err_and(|e| e.has_tag("widget: invalid markup") || e.is(ErrorKind::InvalidText)) {
            self.widget().notify_property("use-markup");
        }
        res.map_err(|e| ToolkitError::message(ErrorDomain::Menu, ErrorKind::InvalidArgument, format!("model button: widget: {e:?}")))
    }

    pub fn set_property(&self, name: &str, value: ModelButtonValue) -> Result<(), ToolkitError> {
        self.widget().ensure_live().map_err(|e| ToolkitError::message(ErrorDomain::Menu, ErrorKind::InvalidArgument, format!("model button: widget: {e:?}")))?;
        let prop = match (name, value) {
            ("text", ModelButtonValue::Text(v)) => { self.label().set_text_with_mnemonic(v.unwrap_or_default()).map_err(source)?; "text" }
            ("icon", ModelButtonValue::Icon(v)) => { self.image().set_from_gicon(v, IconSize::MENU).map_err(|e| ToolkitError::message(ErrorDomain::Menu, ErrorKind::Render, format!("model button: image: {e:?}")))?; "icon" }
            ("use-markup", ModelButtonValue::Bool(v)) => return self.set_markup_property(v),
            (name, value) => {
                let mut s = self.0.state.borrow_mut();
                let (p, ch) = match (name, value) {
                    ("role", ModelButtonValue::Role(v)) => ("role", std::mem::replace(&mut s.role, v) != v),
                    ("active", ModelButtonValue::Bool(v)) => ("active", std::mem::replace(&mut s.active, v) != v),
                    ("centered", ModelButtonValue::Bool(v)) => ("centered", std::mem::replace(&mut s.centered, v) != v),
                    ("iconic", ModelButtonValue::Bool(v)) => ("iconic", std::mem::replace(&mut s.iconic, v) != v),
                    ("inverted", ModelButtonValue::Bool(v)) => ("inverted", std::mem::replace(&mut s.inverted, v) != v),
                    ("menu-name", ModelButtonValue::Text(v)) => { s.menu_name = v; ("menu-name", true) }
                    _ => return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidArgument, "model button: invalid value")),
                };
                if !ch { return Ok(()); }
                p
            }
        };
        self.synchronize()?;
        if prop == "active" { self.widget().queue_draw().map_err(source)?; } else { self.widget().queue_resize_and_draw().map_err(source)?; }
        self.widget().notify_property(prop);
        Ok(())
    }

    pub fn get_property(&self, name: &str) -> Result<ModelButtonValue, ToolkitError> {
        let s = self.0.state.borrow().clone();
        Ok(match name {
            "role" => ModelButtonValue::Role(s.role), "active" => ModelButtonValue::Bool(s.active),
            "centered" => ModelButtonValue::Bool(s.centered), "iconic" => ModelButtonValue::Bool(s.iconic),
            "inverted" => ModelButtonValue::Bool(s.inverted), "menu-name" => ModelButtonValue::Text(s.menu_name),
            "text" => ModelButtonValue::Text(Some(self.label().text())), "icon" => ModelButtonValue::Icon(self.image().get_gicon().0),
            "use-markup" => ModelButtonValue::Bool(self.label().use_markup()),
            _ => return Err(ToolkitError::new(ErrorDomain::Menu, ErrorKind::InvalidArgument, "model button: invalid value")),
        })
    }

    pub fn set_icon_provider(&self, p: Option<Rc<dyn ImageIconProvider>>) -> Result<(), ToolkitError> { self.image().set_icon_provider(p).map_err(source)?; self.synchronize() }
    pub fn set_pixels(&self, px: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        if let Some(p) = px { self.image().set_from_pixels(Some(p)).map_err(source)?; } else { self.image().clear().map_err(source)?; }
        self.synchronize()
    }
    pub fn set_menu_hosts(&self, stack: Option<&Stack>, popover: Option<&Popover>) {
        self.0.hosts.replace((stack.map(Stack::downgrade), popover.map(Popover::downgrade)));
    }

    fn has_ancestor(&self, expected: &WidgetState) -> bool {
        let mut cur = self.widget().container_parent();
        while let Some(w) = cur { if w.shares_state_with(expected) { return true; } cur = w.container_parent(); }
        false
    }
    fn find_ancestor<R>(&self, mut probe: impl FnMut(&WidgetState) -> Result<Option<R>, ToolkitError>) -> Result<Option<R>, ToolkitError> {
        let mut cur = self.widget().checked_container_parent().map_err(source)?;
        while let Some(w) = cur { if let Some(f) = probe(&w)? { return Ok(Some(f)); } cur = w.checked_container_parent().map_err(source)?; }
        Ok(None)
    }

    fn clicked_default(&self) -> Result<(), ToolkitError> {
        let (menu_name, role) = { let s = self.0.state.borrow(); (s.menu_name.clone(), s.role) };
        let (es, ep) = self.0.hosts.borrow().clone();
        if let Some(name) = menu_name {
            let stack = self.find_ancestor(|w| typed_body(w, Stack::clone))?
                .or_else(|| es.and_then(|s| s.upgrade()).filter(|s| self.has_ancestor(&s.widget())));
            if let Some(stack) = stack { if stack.child_by_name(&name).is_some() { stack.set_visible_child_name(&name).map_err(source)?; } }
        } else if role == ModelButtonRole::Normal {
            let pop = self.find_ancestor(|w| Ok(typed_body(w, Popover::clone)?.or(typed_body(w, |m: &PopoverMenu| Popover::clone(m))?)))?
                .or_else(|| ep.and_then(|p| p.upgrade()).filter(|p| self.has_ancestor(&p.widget())));
            if let Some(p) = pop { p.popdown().map_err(source)?; }
        }
        Ok(())
    }

    pub fn connect_changed(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId {
        let h = self.widget().connect_notify_details(NOTIFY_DETAILS, move |ev| cb(&ev.name));
        self.0.notify_handlers.borrow_mut().push(h);
        h
    }
    pub fn disconnect_changed(&self, h: HandlerId) -> bool {
        let rem = { let mut hs = self.0.notify_handlers.borrow_mut(); hs.iter().position(|k| *k == h).map(|i| hs.remove(i)) };
        rem.is_some_and(|h| self.widget().disconnect_notify(h))
    }
}

fn typed_body<T: WidgetObject, R>(w: &WidgetState, map: impl FnOnce(&T) -> R) -> Result<Option<R>, ToolkitError> {
    Ok(w.capture_typed_owned_body::<T>().map_err(source)?.as_ref().and_then(|b| b.downcast_ref::<T>()).map(map))
}

pub(crate) struct ModelButtonLayout { button: ModelButton, indicator: Option<StyleCapture>, state: State, left: bool }

impl ModelButtonLayout {
    pub(crate) fn capture(button: &ModelButton) -> Result<Option<Self>, ToolkitError> {
        let state = button.0.state.borrow().clone();
        if state.iconic { return Ok(None); }
        let w = button.widget();
        let left = state.inverted ^ (w.direction() == WidgetLayoutDirection::RightToLeft);
        let (name, vis) = state.indicator_node();
        let indicator = if vis {
            let ch = WidgetPathState::CHECKED.bits();
            let bits = (w.get_state_flags().bits() & !ch) | if state.indicator_checked() { ch } else { 0 };
            let flags = WidgetPathState::from_bits(bits).map_err(class_error)?;
            let ctx = w.get_style_context().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {:?}", Box::new(e))))?;
            Some(ctx.capture().and_then(|c| c.child(name, &[], flags)).map_err(class_error)?)
        } else { None };
        Ok(Some(Self { button: button.clone(), indicator, state, left }))
    }

    fn indicator_size(&self) -> Result<[i32; 2], ToolkitError> {
        let Some(ind) = &self.indicator else { return Ok([0, 0]); };
        let st = ind.computed();
        let ins = crate::css_paint::css_gadget_insets(st.clone()).map_err(class_error)?;
        let ext = |min: u32, s: i32, e: i32| {
            let c = if min > 0 { min } else { INDICATOR_DEFAULT_SIZE };
            i32::try_from((i64::from(c) + i64::from(s) + i64::from(e)).max(0))
                .map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))
        };
        Ok([ext(st.minimum_width, ins.left, ins.right)?, ext(st.minimum_height, ins.top, ins.bottom)?])
    }

    fn reservation(&self, w: i32) -> (i32, i32) {
        if !self.state.needs_indicator() { return (0, 0); }
        let space = w.saturating_add(MODEL_BUTTON_CONTENT_GAP as i32);
        if self.state.centered { (space, space) } else if self.left { (space, 0) } else { (0, space) }
    }

    pub(crate) fn measure(&self, axis: WidgetLayoutAxis, for_size: i32, child_vis: bool, measure_child: impl Fn(i32) -> Result<WidgetAxisSize, ToolkitError>) -> Result<WidgetAxisSize, ToolkitError> {
        let [w, h] = self.indicator_size()?;
        let (l, r) = self.reservation(w);
        let res = l.saturating_add(r);
        let empty = WidgetAxisSize { minimum: 0, natural: 0 };
        if axis == WidgetLayoutAxis::Horizontal {
            let c = if child_vis { measure_child(for_size)? } else { empty };
            return Ok(WidgetAxisSize { minimum: c.minimum.saturating_add(res), natural: c.natural.saturating_add(res) });
        }
        let c = if child_vis { measure_child(if for_size > -1 { for_size.saturating_sub(res).max(0) } else { for_size })? } else { empty };
        let floor = if self.state.centered || self.state.needs_indicator() { h } else { 0 };
        Ok(WidgetAxisSize { minimum: c.minimum.max(floor), natural: c.natural.max(floor) })
    }

    pub(crate) fn allocate(&self, widget: &WidgetState, rect: GdkRectangle, inner: GdkRectangle, baseline: i32, child: Option<&WidgetState>) -> Result<(), ToolkitError> {
        let [w, h] = self.indicator_size()?;
        let ind = GdkRectangle {
            x: if self.left { inner.x } else { inner.x.saturating_add(inner.width).saturating_sub(w) },
            y: inner.y.saturating_add((inner.height - h) / 2), width: w, height: h,
        };
        self.button.0.indicator_allocation.set(Some(ind));
        let mut clip = rect;
        if let Some(child) = child {
            let (l, r) = self.reservation(w);
            child.size_allocate_with_baseline(GdkRectangle { x: inner.x.saturating_add(l), y: inner.y, width: inner.width.saturating_sub(l).saturating_sub(r).max(0), height: inner.height }, baseline)?;
            clip = clip.union(&child.clip()).map_err(class_error)?;
        }
        if let Some(st) = &self.indicator {
            clip = clip.union(&crate::css_paint::css_gadget_clip(st.computed(), ind, None).map_err(class_error)?).map_err(class_error)?;
        }
        widget.set_allocation_clip(clip)
    }

    pub(crate) fn draw(&self, ctx: &WidgetDrawContext) -> Result<(), ToolkitError> {
        let (Some(st), Some(alloc)) = (&self.indicator, self.button.0.indicator_allocation.get()) else { return Ok(()); };
        let comp = st.computed();
        crate::container::draw_css_style_box(comp.clone(), ctx, alloc)?;
        let content = crate::css_paint::css_gadget_content(comp, alloc).map_err(class_error)?;
        if content.width <= 0 || content.height <= 0 { return Ok(()); }
        let req = crate::css_paint::CssIconPaintRequest {
            bounds: LogicalRect { x: f64::from(content.x), y: f64::from(content.y), width: f64::from(content.width), height: f64::from(content.height) },
            clip: None, device_scale: ctx.device_scale(), flatten: crate::vector_path::FlattenOptions::default(), image_resources: None,
            image_decode_options: crate::png::PngDecodeOptions { unmarked_profile: Some(crate::color::RgbProfile::Srgb), ..Default::default() },
        };
        let paint = if self.state.menu_name.is_some() {
            req.paint_arrow_indicator(st, if self.left { 3.0 * std::f64::consts::FRAC_PI_2 } else { std::f64::consts::FRAC_PI_2 })
        } else {
            req.paint_toggle_indicator(st, self.state.role == ModelButtonRole::Radio, self.state.indicator_checked(), false)
        }.map_err(class_error)?;
        ctx.paint_vector_paints(&paint.clipped_fills).map_err(class_error)
    }
}
