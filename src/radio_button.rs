//! Weak radio button groups with mutually exclusive selection and arrow-key focus navigation.

use crate::check_button::{CheckButton, CheckButtonPresentation};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::GdkRectangle;
use crate::identity::OwnerId;
use crate::signal::HandlerId;
use crate::widget::{
    Button, ButtonClass, PropertyChange, WidgetChange, WidgetClass, WidgetDraw, WidgetError,
    WidgetFocusDirection, WidgetFocusRequest, WidgetState,
};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::WidgetObject;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const RADIO_NAV_MODS: u32 = crate::accelerator::ACCEL_SHIFT
    | crate::accelerator::ACCEL_CONTROL
    | crate::accelerator::ACCEL_ALT
    | crate::accelerator::ACCEL_MOD4
    | crate::accelerator::ACCEL_SUPER
    | crate::accelerator::ACCEL_HYPER
    | crate::accelerator::ACCEL_META;

const NAV_KEYS: [(&str, WidgetFocusDirection); 8] = [
    ("Left", WidgetFocusDirection::Left), ("KP_Left", WidgetFocusDirection::Left),
    ("Right", WidgetFocusDirection::Right), ("KP_Right", WidgetFocusDirection::Right),
    ("Up", WidgetFocusDirection::Up), ("KP_Up", WidgetFocusDirection::Up),
    ("Down", WidgetFocusDirection::Down), ("KP_Down", WidgetFocusDirection::Down),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadioButtonId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadioGroupId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RadioGroupChangeCause { Membership, SingletonBoundary, Destroyed }

struct Group { id: RadioGroupId, members: RefCell<Vec<WeakRadioButton>> }
impl Group {
    fn new() -> Rc<Self> { Rc::new(Self { id: RadioGroupId(OwnerId::new()), members: RefCell::new(Vec::new()) }) }
    fn live_members(&self) -> Vec<RadioButton> {
        self.members.borrow().clone().iter().filter_map(WeakRadioButton::upgrade)
            .filter(|m| !m.widget().is_destroyed() && m.inner.group.borrow().as_ref().is_some_and(|g| g.id == self.id))
            .collect()
    }
    fn remove(&self, id: RadioButtonId) { self.members.borrow_mut().retain(|m| m.id != id); }
}

#[derive(Clone)]
pub struct RadioButtonGroup { group: Weak<Group>, id: RadioGroupId }
impl RadioButtonGroup {
    pub fn id(&self) -> RadioGroupId { self.id }
    pub fn members(&self) -> Result<Vec<WeakRadioButton>, ToolkitError> {
        let g = self.group.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "radio button: group unavailable"))?;
        Ok(g.live_members().iter().map(RadioButton::downgrade).collect())
    }
}

struct Inner {
    key_controller: RefCell<Option<crate::event_controller::EventControllerKey>>,
    id: RadioButtonId,
    check: CheckButton,
    group: RefCell<Option<Rc<Group>>>,
    base_handler: Cell<Option<HandlerId>>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.check.widget().disconnect_changed(h); }
        if let Some(g) = self.group.get_mut().take() { g.remove(self.id); }
    }
}

#[derive(Clone)]
pub struct RadioButton { inner: Rc<Inner> }

#[derive(Clone)]
pub struct WeakRadioButton { inner: Weak<Inner>, id: RadioButtonId }
impl WeakRadioButton {
    pub fn id(&self) -> RadioButtonId { self.id }
    pub fn upgrade(&self) -> Option<RadioButton> { self.inner.upgrade().map(|inner| RadioButton { inner }) }
}

impl WidgetObject for RadioButton {
    fn activation_signal(&self) -> Option<&'static str> { Some("activate") }
    fn emit_activation(&self) -> Option<crate::widget_object::WidgetActivationReceipt> {
        Some(crate::widget_object::WidgetActivationReceipt::new(self.button().emit_action(crate::widget::ButtonAction::Activate)))
    }
    fn connect_action_activation(&self, cb: crate::widget_object::WidgetActivationObserver) -> Result<Option<crate::widget_object::WidgetActivationConnection>, ToolkitError> {
        crate::widget_object::WidgetActivationConnection::for_button(&self.button(), cb).map(Some)
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<crate::widget_object::OwnedWidget>, WidgetError> { Ok(self.button().owned_image_children()) }
}

impl RadioButton {
    pub fn new(label: impl Into<String>) -> Self {
        let group = Group::new();
        let class_radio = Rc::new(RefCell::new(None));
        let slot = class_radio.clone();
        let check = CheckButton::with_class_wrapper(label, move |parent| Rc::new(RadioWidgetClass { parent, radio: slot }));
        check.widget().install_button_subtype_metadata(crate::widget::ButtonSubtype::Radio);
        check.button().set_class(None).expect("fresh radio composite click policy");
        check.commit_active(true).expect("fresh radio base is live");
        check.widget().set_receives_default(false).expect("fresh radio default policy");
        let radio = Self {
            inner: Rc::new(Inner {
                key_controller: RefCell::new(None),
                id: RadioButtonId(OwnerId::new()),
                check,
                group: RefCell::new(Some(group.clone())),
                base_handler: Cell::new(None),
            }),
        };
        let (read, write) = (radio.downgrade(), radio.downgrade());
        radio.widget().install_action_presentation(Some(Rc::new(crate::action::WidgetActionPresentation::toggle(
            move || read.upgrade().map(|r| r.is_active()).ok_or_else(|| ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale")),
            move |active| write.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale"))?
                .set_active(active).map_err(|e| ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("widget action sync: source: {:?}", Some(Box::new(e))))),
        )))).expect("fresh RadioButton action projection");
        *class_radio.borrow_mut() = Some(radio.downgrade());
        group.members.borrow_mut().push(radio.downgrade());
        radio.button().set_class(Some(Rc::new(RadioClickClass(radio.downgrade())))).expect("fresh radio click class");
        let weak = radio.downgrade();
        let h = radio.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) {
                if let Some(r) = weak.upgrade() {
                    if let Some(g) = r.inner.group.borrow_mut().take() { g.remove(r.id()); }
                }
            }
        }).expect("fresh radio base is live");
        radio.inner.base_handler.set(Some(h));
        let weak = radio.downgrade();
        radio.widget().set_class_activation_callback(Some(Rc::new(move || {
            let Some(r) = weak.upgrade() else { return Ok(false); };
            r.button().emit_action(crate::widget::ButtonAction::Activate)?;
            Ok(true)
        }))).expect("fresh radio activation binding");
        let weak = radio.downgrade();
        radio.widget().set_accelerator_action("clicked", Some(Rc::new(move || {
            let Some(r) = weak.upgrade() else { return Ok(false); };
            r.activate().map_err(|e| e.to_widget_error())?;
            Ok(true)
        }))).expect("fresh radio clicked accelerator action");
        let ctrl = crate::event_controller::EventControllerKey::new(&radio.widget()).expect("fresh radio key controller");
        ctrl.controller().run_as_class_handler(crate::event_controller::ClassHandlerSlot::AfterChainUp);
        let weak = radio.downgrade();
        ctrl.connect_key_pressed(move |ev| {
            if ev.state & RADIO_NAV_MODS != 0 { return false; }
            let dir = NAV_KEYS.into_iter().find_map(|(n, d)| (ev.keyval == crate::keysym::keyval_from_name(n)).then_some(d));
            match (dir, weak.upgrade()) { (Some(d), Some(r)) => r.widget().child_focus(d).unwrap_or(false), _ => false }
        });
        *radio.inner.key_controller.borrow_mut() = Some(ctrl);
        radio
    }

    pub fn new_from(label: impl Into<String>, source: &RadioButton) -> Result<Self, ToolkitError> {
        let r = Self::new(label); r.join_group(Some(source))?; Ok(r)
    }
    pub fn new_in_group(group: Option<&RadioButtonGroup>) -> Result<Self, ToolkitError> {
        let r = Self::new(""); r.button().clear_caption()?; if group.is_some() { r.set_group(group)?; } Ok(r)
    }
    pub fn new_with_label(group: Option<&RadioButtonGroup>, label: impl Into<String>) -> Result<Self, ToolkitError> {
        let r = Self::new(label); if group.is_some() { r.set_group(group)?; } Ok(r)
    }
    pub fn new_with_mnemonic(group: Option<&RadioButtonGroup>, label: impl Into<String>) -> Result<Self, ToolkitError> {
        let r = Self::new(label); r.button().set_use_underline(true)?; if group.is_some() { r.set_group(group)?; } Ok(r)
    }
    pub fn new_from_widget(source: Option<&RadioButton>) -> Result<Self, ToolkitError> {
        Self::new_in_group(source.map(RadioButton::get_group).transpose()?.as_ref())
    }
    pub fn new_with_label_from_widget(source: Option<&RadioButton>, label: impl Into<String>) -> Result<Self, ToolkitError> {
        Self::new_with_label(source.map(RadioButton::get_group).transpose()?.as_ref(), label)
    }
    pub fn new_with_mnemonic_from_widget(source: Option<&RadioButton>, label: impl Into<String>) -> Result<Self, ToolkitError> {
        Self::new_with_mnemonic(source.map(RadioButton::get_group).transpose()?.as_ref(), label)
    }

    pub fn get_group(&self) -> Result<RadioButtonGroup, ToolkitError> {
        let g = self.live_group()?;
        Ok(RadioButtonGroup { group: Rc::downgrade(&g), id: g.id })
    }
    pub fn set_group(&self, group: Option<&RadioButtonGroup>) -> Result<(), ToolkitError> {
        let Some(group) = group else { return self.join_group(None); };
        let g = group.group.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "radio button: group unavailable"))?;
        let src = g.live_members().into_iter().next().ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "radio button: group unavailable"))?;
        self.join_group(Some(&src))
    }

    pub fn id(&self) -> RadioButtonId { self.inner.id }
    pub fn widget(&self) -> WidgetState { self.inner.check.widget() }
    pub fn button(&self) -> Button { self.inner.check.button() }
    pub fn draw_indicator(&self, ctx: &crate::gdk_cairo::GdkRasterContext) -> Result<bool, ToolkitError> { self.inner.check.draw_indicator(ctx) }
    pub fn downgrade(&self) -> WeakRadioButton { WeakRadioButton { inner: Rc::downgrade(&self.inner), id: self.id() } }
    pub fn is_active(&self) -> bool { self.inner.check.is_active() }
    pub fn label(&self) -> String { self.inner.check.label() }
    pub fn set_label(&self, label: impl Into<String>) -> Result<(), WidgetError> { self.inner.check.set_label(label) }
    pub fn presentation(&self) -> CheckButtonPresentation { self.inner.check.presentation() }
    pub fn set_inconsistent(&self, mixed: bool) -> Result<(), WidgetError> { self.inner.check.set_inconsistent(mixed) }
    pub fn set_draw_indicator(&self, draw: bool) -> Result<(), WidgetError> { self.inner.check.set_draw_indicator(draw) }
    pub fn set_direction(&self, dir: WidgetLayoutDirection) -> Result<(), WidgetError> { self.inner.check.set_direction(dir) }

    fn live_group(&self) -> Result<Rc<Group>, ToolkitError> {
        if self.widget().is_destroyed() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")); }
        self.inner.group.borrow().clone().ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "radio button: group unavailable"))
    }
    pub fn members(&self) -> Result<Vec<WeakRadioButton>, ToolkitError> {
        Ok(self.live_group()?.live_members().iter().map(RadioButton::downgrade).collect())
    }
    pub fn connect_toggled(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> { self.inner.check.connect_toggled(cb) }
    pub fn connect_toggled_after(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> { self.inner.check.connect_toggled_after(cb) }
    pub fn connect_clicked(&self, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> { self.button().connect_clicked(cb) }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.button().disconnect_clicked(id) || self.inner.check.disconnect(id) }

    pub fn join_group(&self, source: Option<&RadioButton>) -> Result<(), ToolkitError> {
        let old = self.live_group()?;
        let dst = match source { Some(s) => s.live_group()?, None => Group::new() };
        if Rc::ptr_eq(&old, &dst) { return Ok(()); }
        old.remove(self.id());
        dst.members.borrow_mut().insert(0, self.downgrade());
        *self.inner.group.borrow_mut() = Some(dst);
        self.set_active(source.is_none())
    }
    pub fn set_active(&self, active: bool) -> Result<(), ToolkitError> {
        self.live_group()?;
        if self.is_active() == active { return Ok(()); }
        self.click()?;
        self.inner.check.notify_active();
        Ok(())
    }
    pub fn activate(&self) -> Result<(), ToolkitError> { self.live_group()?; Ok(self.button().activate()?) }
    fn click(&self) -> Result<(), ToolkitError> { self.live_group()?; Ok(self.button().clicked()?) }

    fn clicked_default(&self) -> Result<(), ToolkitError> {
        let group = self.live_group()?;
        let was_active = self.is_active();
        let peer = group.live_members().into_iter().find(|m| m.id() != self.id() && m.is_active());
        if was_active && peer.is_none() { self.widget().queue_draw()?; return Ok(()); }
        let change = self.inner.check.commit_active(!was_active)?;
        let peer_click = match peer.filter(|_| !was_active) { Some(p) => p.click(), None => Ok(()) };
        if let Some(c) = change { self.inner.check.emit_active(&c); }
        self.widget().queue_draw()?;
        peer_click
    }

    pub fn set_group_property(&self, source: Option<&RadioButton>) -> Result<(), ToolkitError> {
        let _freeze = self.widget().freeze_notify();
        self.join_group(source)
    }

    pub(crate) fn focus_default(&self, direction: WidgetFocusDirection) -> Result<bool, ToolkitError> {
        let group = self.live_group()?;
        if !self.presentation().draw_indicator { return Ok(self.widget().focus_default()?); }
        let members = group.live_members();
        if !self.widget().is_focus() {
            if members.iter().rfind(|m| m.is_active() && m.widget().is_visible()).is_some_and(|m| m.id() != self.id()) { return Ok(false); }
            self.widget().grab_focus()?;
            return Ok(true);
        }
        if matches!(direction, WidgetFocusDirection::TabForward | WidgetFocusDirection::TabBackward) { return Ok(false); }
        let root = self.widget().get_toplevel()?;
        let alloc = self.widget().allocation();
        let Some((x, y)) = self.widget().translate_coordinates(&root, 0, 0)? else {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"));
        };
        let (x, y, w, h) = (i64::from(x), i64::from(y), i64::from(alloc.width), i64::from(alloc.height));
        let vert = matches!(direction, WidgetFocusDirection::Up | WidgetFocusDirection::Down);
        let rev = matches!(direction, WidgetFocusDirection::Up | WidgetFocusDirection::Left);
        let mut cands = Vec::new();
        for radio in members {
            let wid = radio.widget();
            if !wid.get_realized() { continue; }
            let Some((cx, cy)) = wid.translate_coordinates(&root, 0, 0)? else { continue; };
            let a = wid.allocation();
            let (cx, cy, cw, ch) = (i64::from(cx), i64::from(cy), i64::from(a.width), i64::from(a.height));
            let rej = if vert {
                cx + cw <= x || cx >= x + w || (direction == WidgetFocusDirection::Down && cy + ch < y + h) || (direction == WidgetFocusDirection::Up && cy > y)
            } else {
                cy + ch <= y || cy >= y + h || (direction == WidgetFocusDirection::Right && cx + cw < x + w) || (direction == WidgetFocusDirection::Left && cx > x)
            };
            if radio.id() == self.id() || !rej { cands.push((radio, cx, cy, cw, ch)); }
        }
        cands.sort_by(|a, b| {
            let (ma, mb, ca, cb, cross) = if vert {
                (a.2 + a.4 / 2, b.2 + b.4 / 2, a.1 + a.3 / 2, b.1 + b.3 / 2, x + w / 2)
            } else {
                (a.1 + a.3 / 2, b.1 + b.3 / 2, a.2 + a.4 / 2, b.2 + b.4 / 2, y + h / 2)
            };
            ma.cmp(&mb).then_with(|| { let d = (ca - cross).abs().cmp(&(cb - cross).abs()); if rev { d.reverse() } else { d } })
        });
        if rev { cands.reverse(); }
        let ok = |c: &&(RadioButton, i64, i64, i64, i64)| c.0.widget().get_mapped() && c.0.widget().is_effectively_sensitive();
        let next = cands.iter().position(|c| c.0.id() == self.id()).and_then(|p| cands.iter().skip(p + 1).find(ok)).or_else(|| cands.iter().find(ok));
        if let Some((next, ..)) = next { next.widget().grab_focus()?; next.set_active(true)?; }
        Ok(true)
    }
}

struct RadioClickClass(WeakRadioButton);
impl ButtonClass for RadioClickClass {
    fn clicked(&self, _: &Button) { if let Some(r) = self.0.upgrade() { let _ = r.clicked_default(); } }
}

struct RadioWidgetClass { parent: Rc<dyn WidgetClass>, radio: Rc<RefCell<Option<WeakRadioButton>>> }
impl WidgetClass for RadioWidgetClass {
    fn can_draw_directly(&self) -> bool { true }
    fn direction_changed(&self, w: &WidgetState, p: WidgetLayoutDirection) { self.parent.direction_changed(w, p) }
    fn draw(&self, d: &WidgetDraw) -> bool { self.parent.draw(d) }
    fn draw_checked(&self, d: &WidgetDraw) -> Result<bool, ToolkitError> { self.parent.draw_checked(d) }
    fn mnemonic_activate(&self, w: &WidgetState, g: bool) -> Result<bool, WidgetError> { self.parent.mnemonic_activate(w, g) }
    fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode { self.parent.get_request_mode(w) }
    fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize { self.parent.get_preferred_width(w) }
    fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize { self.parent.get_preferred_height(w) }
    fn get_preferred_width_for_height(&self, w: &WidgetState, h: i32) -> WidgetAxisSize { self.parent.get_preferred_width_for_height(w, h) }
    fn get_preferred_height_for_width(&self, w: &WidgetState, wi: i32) -> WidgetAxisSize { self.parent.get_preferred_height_for_width(w, wi) }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, b: i32) -> Result<(), ToolkitError> { self.parent.size_allocate(w, a, b) }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let Some(r) = self.radio.borrow().as_ref().and_then(WeakRadioButton::upgrade) else { return Ok(false); };
        r.focus_default(req.direction).map_err(|e| e.to_widget_error())
    }
}
