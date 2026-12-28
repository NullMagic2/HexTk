//! Toggle button bound to an owned popup Menu, Popover, or ApplicationMenu model.

use crate::application::ApplicationMenu;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::identity::OwnerId;
use crate::icon_set::IconSize;
use crate::image::{Image, ImageError, ImageIcon, ImageIconProvider, ImageIconRequest, ImagePixels};
use crate::scaling::ScaleFactor;
use crate::widget::ButtonImagePosition;
use crate::menu::{Menu, MenuEnvironment, MenuId};
use crate::popover::{Popover, PopoverAllocation, PopoverPosition};
use crate::signal::HandlerId;
use crate::widget::{ToggleButton, WeakWidgetState, WidgetError, WidgetState};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MenuButtonDirection { None, Up, #[default] Down, Left, Right }
impl MenuButtonDirection {
    fn position(self) -> PopoverPosition {
        match self { Self::Up => PopoverPosition::Top, Self::Down | Self::None => PopoverPosition::Bottom, Self::Left => PopoverPosition::Left, Self::Right => PopoverPosition::Right }
    }
    fn icon_name(self) -> &'static str {
        match self { Self::None => "open-menu-symbolic", Self::Up => "pan-up-symbolic", Self::Down => "pan-down-symbolic", Self::Left => "pan-start-symbolic", Self::Right => "pan-end-symbolic" }
    }
}

fn mb_err(kind: ErrorKind, detail: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Menu, kind, detail) }

/// Symbolic icons share the current foreground and the image widget's scale cache.
struct MenuIndicator;

impl ImageIconProvider for MenuIndicator {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.load_for_scale(request, ScaleFactor::default())
    }

    fn load_for_scale(&self, request: &ImageIconRequest, scale: ScaleFactor) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Name(name) = &request.icon else { return Ok(None); };
        let path = match name.as_ref() {
            "pan-down-symbolic" => "M3 5.5 L8 10.5 L13 5.5",
            "pan-up-symbolic" => "M3 10.5 L8 5.5 L13 10.5",
            "pan-start-symbolic" => "M10.5 3 L5.5 8 L10.5 13",
            "pan-end-symbolic" => "M5.5 3 L10.5 8 L5.5 13",
            "open-menu-symbolic" => "M2 3 H14 M2 8 H14 M2 13 H14",
            _ => return Ok(None),
        };
        let size = i64::from(request.width.min(request.height).max(1));
        let px = scale.snap_edge(size).unwrap_or(size).clamp(1, 256) as u32;
        let ink = request.symbolic.as_ref()
            .map(|s| s.foreground.convert(crate::color::RgbProfile::Srgb).color.to_pixel())
            .unwrap_or_else(|| crate::toggle_style::ToggleStyle::current().off_ink);
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="{path}" fill="none" stroke="#{:02x}{:02x}{:02x}" stroke-opacity="{}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"##,
            ink.red, ink.green, ink.blue, f64::from(ink.alpha) / 255.0
        );
        let doc = crate::svg::SvgDocument::parse(svg.as_bytes())
            .map_err(|_| mb_err(ErrorKind::Render, "menu indicator path"))?;
        let pixels = doc.render(px, px, None)
            .map_err(|_| mb_err(ErrorKind::Render, "menu indicator render"))?;
        Ok(Some(Arc::new(pixels)))
    }
}

struct PopoverBinding { source: Popover, identity: OwnerId, closed: HandlerId }
impl PopoverBinding {
    fn release(self) -> Result<(), ToolkitError> { self.source.disconnect_closed(self.closed); self.source.detach_relative_owned(self.identity) }
}

struct MenuBinding { source: Menu, identity: OwnerId, visibility: HandlerId }
impl MenuBinding {
    fn release(self) -> Result<(), ToolkitError> {
        self.source.widget().disconnect_changed(self.visibility);
        if self.source.attachment_identity() == Some(self.identity) { self.source.detach()?; }
        Ok(())
    }
}

struct State {
    popup: Option<MenuBinding>,
    popover: Option<PopoverBinding>,
    direction: MenuButtonDirection,
    align: Option<WeakWidgetState>,
    arrow: Option<crate::image::Image>,
    menu_model: Option<ApplicationMenu>,
    use_popover: bool,
}

#[doc(hidden)]
pub struct Inner {
    body: ToggleButton,
    state: RefCell<State>,
    last_error: RefCell<Option<ToolkitError>>,
    environment: MenuEnvironment,
    base_handler: Cell<Option<HandlerId>>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.body.widget().disconnect_changed(h); }
        let s = self.state.get_mut();
        if let Some(b) = s.popover.take() { let _ = b.release(); }
        if let Some(b) = s.popup.take() { let _ = b.release(); }
    }
}

#[derive(Clone)]
pub struct MenuButton(Rc<Inner>);
crate::impl_rc_handle!(MenuButton => Inner);
pub(crate) type WeakMenuButton = crate::handle::WeakHandle<MenuButton>;
impl Default for MenuButton { fn default() -> Self { Self::new() } }

impl WidgetObject for MenuButton {
    fn connect_action_activation(&self, cb: crate::widget_object::WidgetActivationObserver) -> Result<Option<crate::widget_object::WidgetActivationConnection>, ToolkitError> {
        crate::widget_object::WidgetActivationConnection::for_button(&self.0.body.button(), cb).map(Some)
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.body.forall_children() }
}

impl MenuButton {
    pub fn new() -> Self {
        let btn = Self(Rc::new(Inner {
            body: ToggleButton::new_empty(),
            state: RefCell::new(State { popup: None, popover: None, direction: MenuButtonDirection::Down, align: None, arrow: None, menu_model: None, use_popover: true }),
            last_error: RefCell::new(None),
            environment: MenuEnvironment::default(),
            base_handler: Cell::new(None),
        }));
        btn.widget().set_sensitive(false).expect("fresh menu button is live");
        btn.widget().set_constructed_type("GtkMenuButton", "button");
        btn.add_arrow().expect("fresh menu button accepts its arrow");
        btn.0.body.button().set_focus_on_click(false).expect("fresh menu button is live");
        btn.widget().get_style_context().expect("fresh menu button style is live").add_class("popup").expect("fresh menu button style accepts its class");
        let weak = btn.downgrade();
        btn.0.body.connect_toggled(move |c| {
            if let Some(b) = weak.upgrade() {
                if let Err(e) = b.toggle_popup(c.current).and_then(|_| b.update_arrow()) {
                    if c.current { let _ = b.0.body.set_active(false); }
                    b.0.last_error.replace(Some(e));
                }
            }
        }).expect("fresh toggle is live");
        let weak = btn.downgrade();
        let h = btn.widget().connect_changed(move |c| {
            if matches!(c, crate::widget::WidgetChange::Destroyed) { if let Some(b) = weak.upgrade() { b.cleanup_terminal(); } }
        }).expect("fresh menu button is live");
        btn.0.base_handler.set(Some(h));
        btn
    }

    fn cleanup_terminal(&self) {
        let (model, popover, menu) = {
            let mut s = self.0.state.borrow_mut();
            s.align = None;
            (s.menu_model.take(), s.popover.take(), s.popup.take())
        };
        let (pe, me) = (popover.and_then(|b| b.release().err()), menu.and_then(|b| b.release().err()));
        if pe.is_some() || me.is_some() {
            self.0.last_error.replace(Some(ToolkitError::message(ErrorDomain::Menu, ErrorKind::InvalidArgument, format!("menu button cleanup failed: popover={pe:?}, menu={me:?}"))));
        }
        drop(model);
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget().clone() }
    pub fn body(&self) -> ToggleButton { self.0.body.clone() }
    pub fn downgrade(&self) -> WeakMenuButton { crate::handle::RcHandle::downgrade(self) }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.last_error.borrow_mut().take() }
    fn update_sensitive(&self) -> Result<(), WidgetError> {
        let has = { let s = self.0.state.borrow(); s.popover.is_some() || s.popup.is_some() };
        self.widget().set_sensitive(has)
    }

    pub fn get_menu_model(&self) -> Option<ApplicationMenu> { (!self.widget().is_destroyed()).then(|| self.0.state.borrow().menu_model.clone()).flatten() }
    pub fn get_use_popover(&self) -> bool { self.0.state.borrow().use_popover }
    pub fn get_popover(&self) -> Option<Popover> { self.0.state.borrow().popover.as_ref().map(|b| b.source.clone()) }
    pub fn get_popup(&self) -> Option<Menu> { self.0.state.borrow().popup.as_ref().map(|b| b.source.clone()) }
    pub fn get_direction(&self) -> MenuButtonDirection { self.0.state.borrow().direction }
    pub fn get_align_widget(&self) -> Option<WidgetState> {
        self.0.state.borrow().align.as_ref().and_then(WeakWidgetState::upgrade).filter(|w| !w.is_destroyed())
    }

    pub fn set_use_popover(&self, value: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_use_popover() == value { return Ok(()); }
        self.0.state.borrow_mut().use_popover = value;
        match self.get_menu_model() { Some(m) => self.set_menu_model(Some(&m)), None => Ok(()) }
    }

    pub fn set_menu_model(&self, model: Option<&ApplicationMenu>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let w = self.widget();
        let _f = w.freeze_notify();
        match model {
            Some(m) if self.get_use_popover() => {
                let p = Popover::new(None)?;
                p.bind_model_with_icons(Some(m), None, self.0.environment.image_provider())?;
                drop(self.0.state.borrow_mut().menu_model.take());
                self.set_popover_source(Some(&p))?;
                p.refresh_model_actions()?;
            }
            Some(m) => {
                let menu = m.create_menu(&self.0.environment).map_err(|e| ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, e.to_string()))?;
                OwnedWidget::new(menu.clone()).show_all()?;
                drop(self.0.state.borrow_mut().menu_model.take());
                self.set_popup_source(Some(&menu))?;
            }
            None => {
                drop(self.0.state.borrow_mut().menu_model.take());
                self.set_popup_source(None)?;
                self.set_popover_source(None)?;
            }
        }
        self.0.state.borrow_mut().menu_model = model.cloned();
        Ok(())
    }

    fn indicator_name(&self) -> &'static str {
        use MenuButtonDirection::*;
        let dir = self.get_direction();
        if !self.0.body.is_active() { return dir.icon_name(); }
        match dir { Down => Up, Up => Down, Left => Right, Right => Left, None => None }.icon_name()
    }

    fn indicator(&self) -> Result<Image, ToolkitError> {
        let img = Image::new_from_icon_name(Some(self.indicator_name()), IconSize::BUTTON, Rc::new(MenuIndicator))?;
        img.set_pixel_size(16)?;
        img.widget().show()?;
        Ok(img)
    }

    fn update_arrow(&self) -> Result<(), ToolkitError> {
        if let Some(img) = self.arrow_image() {
            img.set_from_icon_name(Some(self.indicator_name()), IconSize::BUTTON)?;
        }
        Ok(())
    }

    fn add_arrow(&self) -> Result<(), ToolkitError> {
        let img = self.indicator()?;
        self.set_child(Some(&OwnedWidget::new(img.clone())))?;
        self.0.state.borrow_mut().arrow = Some(img);
        Ok(())
    }

    pub fn arrow_image(&self) -> Option<Image> {
        let arrow = self.0.state.borrow().arrow.clone()?;
        let button = self.0.body.button();
        let matches = button.image().is_some_and(|img| img.widget().shares_state_with(&arrow.widget()))
            || button.get_child().is_some_and(|child| child.widget_state().shares_state_with(&arrow.widget()));
        matches.then_some(arrow)
    }

    pub fn set_child(&self, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        let button = self.0.body.button();
        if button.image().is_some() && self.arrow_image().is_some() { button.set_image(None)?; }
        button.set_child(child)?;
        self.0.state.borrow_mut().arrow = None;
        Ok(())
    }

    /// A labeled menu button has one hit target. The image follows the caption
    /// using Button's normal layout, including its text direction and baseline.
    pub fn set_caption(&self, caption: &str) -> Result<(), ToolkitError> {
        let button = self.0.body.button();
        self.0.body.set_label(caption)?;
        button.set_image_position(ButtonImagePosition::Right)?;
        button.set_image_spacing(9);
        button.set_always_show_image(true)?;
        let img = self.indicator()?;
        button.set_image(Some(&img))?;
        self.0.state.borrow_mut().arrow = Some(img);
        Ok(())
    }
    pub fn reset_caption(&self) -> Result<(), ToolkitError> { self.add_arrow() }

    pub fn set_direction(&self, dir: MenuButtonDirection) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_direction() == dir { return Ok(()); }
        self.0.state.borrow_mut().direction = dir;
        self.update_arrow()?;
        if let Some(p) = self.get_popover() { p.set_position(dir.position())?; }
        Ok(())
    }

    pub fn set_align_widget(&self, widget: Option<&WidgetState>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if let Some(w) = widget {
            if !self.widget().is_ancestor(w)? { return Err(mb_err(ErrorKind::InvalidArgument, "invalid menu button alignment")); }
        }
        self.0.state.borrow_mut().align = widget.map(WidgetState::downgrade);
        Ok(())
    }

    fn retire_sources(&self) -> Result<(), ToolkitError> {
        let (popover, menu) = { let mut s = self.0.state.borrow_mut(); (s.popover.take(), s.popup.take()) };
        let mut res = Ok(());
        if let Some(b) = popover { res = b.release(); }
        if let Some(b) = menu { res = res.and(b.source.popdown().and(b.release())); }
        let deact = self.0.body.set_active(false);
        let sens = self.update_sensitive();
        res.and(deact.and(sens).map_err(ToolkitError::from))
    }

    pub fn set_popover(&self, popover: Option<&Popover>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        drop(self.0.state.borrow_mut().menu_model.take());
        self.set_popover_source(popover)
    }

    fn set_popover_source(&self, popover: Option<&Popover>) -> Result<(), ToolkitError> {
        let same = match (self.get_popover(), popover) {
            (None, None) => true,
            (Some(a), Some(b)) => a.widget().shares_state_with(&b.widget()),
            _ => false,
        };
        if same { return Ok(()); }
        self.retire_sources()?;
        if let Some(p) = popover {
            let (id, weak) = (OwnerId::new(), self.downgrade());
            let closed = p.connect_closed(move |_| {
                if let Some(btn) = weak.upgrade() {
                    if btn.0.state.borrow().popover.as_ref().is_some_and(|b| b.identity == id) { let _ = btn.0.body.set_active(false); }
                }
            });
            let binding = PopoverBinding { source: p.clone(), identity: id, closed };
            if let Err(e) = p.set_relative_owned(Some(&self.widget()), id, true).and_then(|()| p.set_position(self.get_direction().position())) {
                let _ = binding.release();
                return Err(e);
            }
            self.0.state.borrow_mut().popover = Some(binding);
        }
        self.update_sensitive()?;
        Ok(())
    }

    pub fn set_popup(&self, menu: Option<&Menu>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        drop(self.0.state.borrow_mut().menu_model.take());
        self.set_popup_source(menu)
    }

    fn set_popup_source(&self, menu: Option<&Menu>) -> Result<(), ToolkitError> {
        let same = match (self.get_popup(), menu) { (None, None) => true, (Some(a), Some(b)) => a.id() == b.id(), _ => false };
        if same { return Ok(()); }
        if menu.is_some_and(|m| m.get_attach_widget().is_some()) { return Err(mb_err(ErrorKind::AlreadyAttached, "menu: already attached")); }
        self.retire_sources()?;
        if let Some(m) = menu {
            let (weak, id, identity) = (self.downgrade(), m.id(), OwnerId::new());
            let det = Rc::new(move |_: &_| { if let Some(b) = weak.upgrade() { b.source_detached(id, identity); } });
            m.attach_owned(&self.widget(), Some(det), identity)?;
            let weak = self.downgrade();
            // Both shell dismissal and direct Menu::popdown hide the popup.
            let visibility = m.widget().connect_changed(move |change| {
                if let crate::widget::WidgetChange::Visible(c) = change && !c.current
                    && let Some(b) = weak.upgrade()
                    && let Err(e) = b.0.body.set_active(false)
                {
                    b.0.last_error.replace(Some(e));
                }
            })?;
            let binding = MenuBinding { source: m.clone(), identity, visibility };
            if let Err(e) = m.widget().hide() { let _ = binding.release(); return Err(e.into()); }
            self.0.state.borrow_mut().popup = Some(binding);
        }
        self.update_sensitive()?;
        Ok(())
    }

    fn source_detached(&self, src: MenuId, id: OwnerId) {
        let retired = {
            let mut s = self.0.state.borrow_mut();
            if !s.popup.as_ref().is_some_and(|b| b.source.id() == src && b.identity == id) { return; }
            s.popup.take()
        };
        drop(retired);
        let _ = self.0.body.set_active(false);
        let _ = self.update_sensitive();
    }

    fn toggle_popup(&self, active: bool) -> Result<(), ToolkitError> {
        if let Some(p) = self.get_popover() {
            if active { p.popup()?; } else { p.popdown()?; }
        } else if let Some(m) = self.get_popup() {
            let vis = m.widget().is_visible();
            if active && !vis {
                let ev = self.widget().current_event_runtime()?.as_ref().and_then(crate::context::EventRuntime::get_current_event);
                self.popup_menu(&m)?;
                let kb = ev.as_ref().is_none_or(|e| matches!(e.get_event_type(), crate::gdk_event::GdkEventType::KeyPress | crate::gdk_event::GdkEventType::KeyRelease));
                if kb { m.shell().select_first(false)?; }
            } else if !active && vis { m.popdown()?; }
        } else if active {
            self.0.body.set_active(false)?;
            return Err(mb_err(ErrorKind::NotFound, "missing menu button popup"));
        }
        Ok(())
    }

    fn popup_menu(&self, menu: &Menu) -> Result<(), ToolkitError> {
        use crate::gdk_window::{GdkAnchorHints as H, GdkGravity as G};
        use crate::menu::{MenuProperty, MenuPropertyValue};
        use crate::widget_layout::WidgetAlignment as A;
        let dir = self.get_direction();
        let (ha, va, c) = (menu.widget().horizontal_alignment(), menu.widget().vertical_alignment(), H::SLIDE.union(H::RESIZE));
        let (hints, anchors) = match dir {
            MenuButtonDirection::Up => (Some(H::FLIP_Y.union(c)), match ha { A::End => (G::NorthEast, G::SouthEast), A::Center => (G::North, G::South), _ => (G::NorthWest, G::SouthWest) }),
            MenuButtonDirection::Down => (Some(H::FLIP_Y.union(c)), match ha { A::End => (G::SouthEast, G::NorthEast), A::Center => (G::South, G::North), _ => (G::SouthWest, G::NorthWest) }),
            MenuButtonDirection::Left => (Some(H::FLIP_X.union(c)), match va { A::End => (G::SouthWest, G::SouthEast), A::Center => (G::West, G::East), _ => (G::NorthWest, G::NorthEast) }),
            MenuButtonDirection::Right => (Some(H::FLIP_X.union(c)), match va { A::End => (G::SouthEast, G::SouthWest), A::Center => (G::East, G::West), _ => (G::NorthEast, G::NorthWest) }),
            MenuButtonDirection::None => (None, (G::SouthWest, G::NorthWest)),
        };
        if let Some(h) = hints { menu.set_property(MenuProperty::AnchorHints, MenuPropertyValue::AnchorHints(h))?; }
        if dir == MenuButtonDirection::Down { menu.set_property(MenuProperty::MenuTypeHint, MenuPropertyValue::TypeHint(crate::gdk_window::GdkWindowTypeHint::DropdownMenu))?; }
        let anchor = self.get_align_widget().unwrap_or_else(|| self.widget());
        match menu.popup_at_widget(&anchor, anchors.0, anchors.1) {
            Err(ref e) if e.has_tag("menu: missing native popup") => menu.widget().show()?,
            res => res?,
        }
        Ok(())
    }

    pub fn allocate_popover(&self, btn: PixelRect, align: Option<PixelRect>, win: PixelRect, w: u32, h: u32) -> Result<PopoverAllocation, ToolkitError> {
        let p = self.get_popover().ok_or_else(|| mb_err(ErrorKind::NotFound, "missing menu button popup"))?;
        let anchor = if self.get_align_widget().is_some() { align.ok_or_else(|| mb_err(ErrorKind::InvalidArgument, "invalid menu button alignment"))? } else { btn };
        p.allocate(anchor, win, w, h)
    }
}
