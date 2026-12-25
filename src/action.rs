//! Typed widget action groups, detailed action names, and Actionable bindings.

use crate::check_button::CheckButton;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::signal::{HandlerId, Signal};
use crate::variant::VariantValue;
use crate::widget::{Button, WidgetError, WidgetState};
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

pub type WidgetActionTarget = Rc<dyn Any>;
pub type WidgetActionCallback = dyn Fn(Option<&dyn Any>) -> Result<(), ToolkitError>;

const ACTION_TARGET_SEPARATOR: char = '|';
const ACTIONABLE_PROPERTY_DETAILS: [&str; 2] = ["action-name", "action-target"];

fn fmt_err(offset: usize) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidText, format!("detailed action name: invalid format (offset={offset:?})"))
}
fn target_err(err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("detailed action name: target: {err:?}"))
}
fn invalid_name() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Action, ErrorKind::InvalidText, "action: invalid name")
}
fn invalid_target() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Action, ErrorKind::InvalidArgument, "action: invalid target")
}
fn sync_widget_err(err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("widget action sync: widget: {err:?}"))
}
fn sync_action_err(err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Action, ErrorKind::Io, format!("widget action sync: action: {err:?}"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct DetailedActionName {
    pub name: String,
    pub target: Option<Rc<VariantValue>>,
}

pub fn action_name_is_valid(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

impl DetailedActionName {
    pub fn with_target(name: &str, target: Option<&VariantValue>) -> Result<Self, ToolkitError> {
        let mut parsed = parse_detailed_action_name(name)?;
        if parsed.target.is_some() { return Err(fmt_err(parsed.name.len())); }
        if let Some(t) = target {
            t.checked_type().map_err(target_err)?;
            parsed.target = Some(Rc::new(t.clone()));
        }
        Ok(parsed)
    }

    pub fn to_text(&self) -> Result<String, ToolkitError> {
        if !action_name_is_valid(&self.name) {
            let pos = self.name.bytes().position(|b| !b.is_ascii_alphanumeric() && !matches!(b, b'.' | b'-')).unwrap_or(0);
            return Err(fmt_err(pos));
        }
        let Some(target) = &self.target else { return Ok(self.name.clone()); };
        target.checked_type().map_err(target_err)?;
        Ok(match target.as_ref() {
            VariantValue::String(text) if action_name_is_valid(text) => format!("{}::{text}", self.name),
            value => format!("{}({})", self.name, value.to_canonical_text().map_err(target_err)?),
        })
    }

    pub(crate) fn normalized_key(&self) -> Result<String, ToolkitError> {
        if let Some(offset) = self.name.find(ACTION_TARGET_SEPARATOR) {
            return Err(fmt_err(offset));
        }
        let value = self.target.as_ref()
            .map(|v| v.to_canonical_text().map_err(target_err))
            .transpose()?
            .unwrap_or_default();
        Ok(format!("{value}{ACTION_TARGET_SEPARATOR}{}", self.name))
    }
}

pub fn parse_detailed_action_name(text: &str) -> Result<DetailedActionName, ToolkitError> {
    if text.is_empty() || text.starts_with(' ') { return Err(fmt_err(0)); }
    let split = text.bytes().position(|b| b": ()".contains(&b)).unwrap_or(text.len());
    let suffix = &text[split..];
    let target = if suffix.is_empty() {
        None
    } else if let Some(t) = suffix.strip_prefix("::") {
        Some(Rc::new(VariantValue::String(t.to_owned())))
    } else if let Some(t) = suffix.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        Some(Rc::new(VariantValue::parse(t).map_err(|mut e| { e.offset += split + 1; target_err(e) })?))
    } else {
        return Err(fmt_err(split));
    };
    Ok(DetailedActionName { name: text[..split].to_owned(), target })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VariantActionType {
    bytes: [u8; crate::variant::MAX_VARIANT_TYPE_BYTES],
    length: u8,
}

impl VariantActionType {
    pub fn parse(signature: &str) -> Result<Self, crate::variant::VariantTextError> {
        crate::variant::VariantType::parse(signature)?;
        let mut bytes = [0; crate::variant::MAX_VARIANT_TYPE_BYTES];
        bytes[..signature.len()].copy_from_slice(signature.as_bytes());
        Ok(Self { bytes, length: signature.len() as u8 })
    }

    pub fn signature(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.length)]).unwrap_or("")
    }

    fn accepts(self, value: &VariantValue) -> bool {
        value.checked_type().is_ok_and(|k| k.signature().as_bytes() == &self.bytes[..usize::from(self.length)])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetActionParameter { Any, None, Typed(TypeId), Variant(VariantActionType) }

impl WidgetActionParameter {
    pub fn of<T: 'static>() -> Self { Self::Typed(TypeId::of::<T>()) }

    pub(crate) fn accepts(self, target: Option<&dyn Any>) -> bool {
        match self {
            Self::Any => true,
            Self::None => target.is_none(),
            Self::Typed(ty) => target.is_some_and(|t| t.type_id() == ty),
            Self::Variant(kind) => target.and_then(|t| t.downcast_ref::<VariantValue>()).is_some_and(|t| kind.accepts(t)),
        }
    }
}

struct WidgetActionStateInner {
    value: Rc<dyn Any>,
    equal: Rc<dyn Fn(&dyn Any, &dyn Any) -> bool>,
    type_: TypeId,
}

#[derive(Clone)]
pub struct WidgetActionState(Rc<WidgetActionStateInner>);

impl WidgetActionState {
    pub fn new<T: PartialEq + 'static>(value: T) -> Self {
        Self(Rc::new(WidgetActionStateInner {
            value: Rc::new(value),
            equal: Rc::new(|a, b| a.downcast_ref::<T>().zip(b.downcast_ref::<T>()).is_some_and(|(a, b)| a == b)),
            type_: TypeId::of::<T>(),
        }))
    }

    pub fn value(&self) -> &dyn Any { self.0.value.as_ref() }

    pub fn matches(&self, target: &dyn Any) -> Result<bool, ToolkitError> {
        if self.0.type_ != target.type_id() { return Ok(false); }
        if let (Some(c), Some(t)) = (self.value().downcast_ref::<VariantValue>(), target.downcast_ref::<VariantValue>()) {
            return Ok(c.equivalent(t));
        }
        Ok((self.0.equal)(self.value(), target))
    }
}

#[derive(Clone)]
pub struct WidgetActionInfo {
    pub enabled: bool,
    pub parameter: WidgetActionParameter,
    pub state: Option<WidgetActionState>,
}

struct WidgetActionRecord {
    enabled: Cell<bool>,
    parameter: WidgetActionParameter,
    state: RefCell<Option<WidgetActionState>>,
    callback: Rc<WidgetActionCallback>,
}

#[doc(hidden)]
pub struct WidgetActionGroupInner {
    actions: RefCell<BTreeMap<String, Rc<WidgetActionRecord>>>,
    changed: Signal<String>,
    updates: Signal<WidgetActionUpdate>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetActionUpdateKind { Added, Removed, Enabled, State }

#[derive(Clone)]
pub struct WidgetActionUpdate { pub name: String, pub kind: WidgetActionUpdateKind }

#[derive(Clone)]
pub struct WidgetActionGroup(Rc<WidgetActionGroupInner>);

crate::impl_rc_handle!(WidgetActionGroup => WidgetActionGroupInner);
pub type WeakWidgetActionGroup = crate::handle::WeakHandle<WidgetActionGroup>;

impl Default for WidgetActionGroup {
    fn default() -> Self { Self::new() }
}

impl WidgetActionGroup {
    pub fn new() -> Self {
        Self(Rc::new(WidgetActionGroupInner {
            actions: RefCell::new(BTreeMap::new()),
            changed: Signal::new(),
            updates: Signal::new(),
        }))
    }

    pub fn same_group(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn downgrade(&self) -> WeakWidgetActionGroup { crate::handle::RcHandle::downgrade(self) }

    pub fn action_info(&self, name: &str) -> Option<WidgetActionInfo> {
        self.0.actions.borrow().get(name).map(|r| WidgetActionInfo {
            enabled: r.enabled.get(), parameter: r.parameter, state: r.state.borrow().clone(),
        })
    }

    fn record(&self, name: &str) -> Result<Rc<WidgetActionRecord>, ToolkitError> {
        self.0.actions.borrow().get(name).cloned().ok_or_else(invalid_name)
    }

    pub fn add_action(&self, name: &str, enabled: bool, callback: Rc<WidgetActionCallback>) -> Result<(), ToolkitError> {
        self.add_action_with_state(name, enabled, WidgetActionParameter::Any, None, callback)
    }

    pub fn add_action_with_state(
        &self, name: &str, enabled: bool, parameter: WidgetActionParameter,
        state: Option<WidgetActionState>, callback: Rc<WidgetActionCallback>,
    ) -> Result<(), ToolkitError> {
        if !action_name_is_valid(name) { return Err(invalid_name()); }
        if self.0.actions.borrow_mut().remove(name).is_some() {
            self.emit_update(name, WidgetActionUpdateKind::Removed);
        }
        self.0.actions.borrow_mut().insert(name.to_owned(), Rc::new(WidgetActionRecord {
            enabled: Cell::new(enabled), parameter, state: RefCell::new(state), callback,
        }));
        self.emit_update(name, WidgetActionUpdateKind::Added);
        Ok(())
    }

    pub fn set_state(&self, name: &str, state: WidgetActionState) -> Result<(), ToolkitError> {
        let record = self.record(name)?;
        let prev = record.state.borrow().clone().ok_or_else(invalid_target)?;
        if prev.0.type_ != state.0.type_ { return Err(invalid_target()); }
        if let (Some(b), Some(a)) = (prev.value().downcast_ref::<VariantValue>(), state.value().downcast_ref::<VariantValue>()) {
            if b.checked_type().map_err(|_| invalid_target())? != a.checked_type().map_err(|_| invalid_target())? {
                return Err(invalid_target());
            }
        }
        if !prev.matches(state.value())? {
            drop(record.state.replace(Some(state)));
            self.emit_update(name, WidgetActionUpdateKind::State);
        }
        Ok(())
    }

    pub fn list_actions(&self) -> Vec<String> { self.0.actions.borrow().keys().cloned().collect() }

    pub fn remove_action(&self, name: &str) -> bool {
        let removed = self.0.actions.borrow_mut().remove(name).is_some();
        if removed { self.emit_update(name, WidgetActionUpdateKind::Removed); }
        removed
    }

    pub fn enabled(&self, name: &str) -> bool {
        self.0.actions.borrow().get(name).is_some_and(|r| r.enabled.get())
    }

    pub fn set_enabled(&self, name: &str, enabled: bool) -> Result<(), ToolkitError> {
        if self.record(name)?.enabled.replace(enabled) != enabled {
            self.emit_update(name, WidgetActionUpdateKind::Enabled);
        }
        Ok(())
    }

    pub fn activate(&self, name: &str, target: Option<&dyn Any>) -> Result<bool, ToolkitError> {
        let Some(rec) = self.0.actions.borrow().get(name).cloned() else { return Ok(false); };
        if !rec.enabled.get() { return Ok(false); }
        if !rec.parameter.accepts(target) { return Err(invalid_target()); }
        (rec.callback)(target)?;
        Ok(true)
    }

    fn emit_update(&self, name: &str, kind: WidgetActionUpdateKind) {
        let ev = WidgetActionUpdate { name: name.to_owned(), kind };
        self.0.updates.emit(&ev);
        self.0.changed.emit(&ev.name);
    }

    crate::signal_methods! {
        pub connect connect_updates(&WidgetActionUpdate) => [0.updates];
        pub disconnect disconnect_updates => [0.updates];
        pub connect connect_changed(&String) => [0.changed];
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool { self.0.changed.disconnect(handler) }
}

crate::define_property_enum! {
    pub enum ActionableProperty {
        ActionName => "action-name",
        ActionTarget => "action-target",
    }
}

#[derive(Clone)]
pub enum ActionablePropertyValue {
    Name(Option<String>),
    Target(Option<WidgetActionTarget>),
}

pub trait Actionable: crate::widget_object::WidgetObject {
    fn get_action_name(&self) -> Option<String> { self.widget_state().get_action_name() }
    fn get_action_target_value(&self) -> Option<WidgetActionTarget> { self.widget_state().get_action_target_value() }
    fn set_action_name(&self, name: Option<&str>) -> Result<(), WidgetError> { self.widget_state().set_action_name(name) }
    fn set_action_target_value(&self, value: Option<WidgetActionTarget>) -> Result<(), WidgetError> {
        self.widget_state().set_action_target_value(value)
    }

    fn action_property(&self, property: ActionableProperty) -> ActionablePropertyValue {
        match property {
            ActionableProperty::ActionName => ActionablePropertyValue::Name(self.get_action_name()),
            ActionableProperty::ActionTarget => ActionablePropertyValue::Target(self.get_action_target_value()),
        }
    }

    fn set_action_property(&self, property: ActionableProperty, value: ActionablePropertyValue) -> Result<(), ToolkitError> {
        let widget = self.widget_state();
        let _freeze = widget.freeze_property_notify();
        let res = match (property, value) {
            (ActionableProperty::ActionName, ActionablePropertyValue::Name(v)) => self.set_action_name(v.as_deref()),
            (ActionableProperty::ActionTarget, ActionablePropertyValue::Target(v)) => self.set_action_target_value(v),
            _ => return Err(ToolkitError::new(ErrorDomain::Action, ErrorKind::InvalidArgument, "actionable property: wrong value")),
        };
        res.map_err(|e| ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("actionable property: widget: {e:?}")))?;
        widget.notify_property(property.name());
        Ok(())
    }

    fn connect_action_property_notify(&self, callback: impl Fn(ActionableProperty) + 'static) -> HandlerId where Self: Sized {
        self.widget_state().connect_notify_details(&ACTIONABLE_PROPERTY_DETAILS, move |ev| match ev.name {
            "action-name" => callback(ActionableProperty::ActionName),
            "action-target" => callback(ActionableProperty::ActionTarget),
            _ => {}
        })
    }

    fn disconnect_action_property_notify(&self, handler: HandlerId) -> bool {
        self.widget_state().disconnect_notify(handler)
    }

    fn set_detailed_action_name(&self, text: Option<&str>) -> Result<(), ToolkitError> {
        let parsed = text.map(parse_detailed_action_name).transpose()?;
        let werr = |e: WidgetError| ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("detailed action name: widget: {e:?}"));
        self.set_action_name(parsed.as_ref().map(|p| p.name.as_str())).map_err(werr)?;
        self.set_action_target_value(parsed.and_then(|p| p.target).map(|t| t as WidgetActionTarget)).map_err(werr)
    }
}

macro_rules! impl_actionable { ($($ty:ty),* $(,)?) => { $(impl Actionable for $ty {})* }; }

impl_actionable!(
    Button, CheckButton, crate::menu_button::MenuButton, crate::link_button::LinkButton,
    crate::widget::ToggleButton, crate::radio_button::RadioButton, crate::model_button::ModelButton,
    crate::switch::Switch, crate::menu::CheckMenuItem, crate::menu::RadioMenuItem,
    crate::menu::ImageMenuItem, crate::color_chooser::ColorButton, crate::font_chooser::FontButton,
    crate::lock_button::LockButton, crate::scale_button::ScaleButton, crate::scale_button::VolumeButton,
    crate::list_box::ListBoxRow,
);

macro_rules! tool_button_actionable {
    ($($name:ty),* $(,)?) => {
        $(impl Actionable for $name {
            fn get_action_name(&self) -> Option<String> { self.item().control_button()?.widget().get_action_name() }
            fn get_action_target_value(&self) -> Option<WidgetActionTarget> { self.item().control_button()?.widget().get_action_target_value() }
            fn set_action_name(&self, name: Option<&str>) -> Result<(), WidgetError> {
                self.item().control_button()
                    .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?
                    .widget().set_action_name(name)
            }
            fn set_action_target_value(&self, value: Option<WidgetActionTarget>) -> Result<(), WidgetError> {
                self.item().control_button()
                    .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?
                    .widget().set_action_target_value(value)
            }
        })*
    };
}

tool_button_actionable!(
    crate::tool_item::ToolButton, crate::tool_item::ToggleToolButton,
    crate::tool_item::RadioToolButton, crate::tool_item::MenuToolButton,
);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WidgetActionRole { #[default] Normal, Check, Radio }

type ActionActiveRead = dyn Fn() -> Result<bool, ToolkitError>;
type ActionActiveWrite = dyn Fn(bool) -> Result<(), ToolkitError>;
type ActionRoleWrite = dyn Fn(WidgetActionRole) -> Result<(), ToolkitError>;

#[derive(Default)]
pub struct WidgetActionPresentation {
    read: Option<Rc<ActionActiveRead>>,
    active: Option<Rc<ActionActiveWrite>>,
    role: Option<Rc<ActionRoleWrite>>,
}

impl WidgetActionPresentation {
    pub fn toggle(
        read: impl Fn() -> Result<bool, ToolkitError> + 'static,
        write: impl Fn(bool) -> Result<(), ToolkitError> + 'static,
    ) -> Self {
        Self { read: Some(Rc::new(read)), active: Some(Rc::new(write)), role: None }
    }

    pub fn with_role(mut self, write: impl Fn(WidgetActionRole) -> Result<(), ToolkitError> + 'static) -> Self {
        self.role = Some(Rc::new(write));
        self
    }

    fn read(&self) -> Result<Option<bool>, ToolkitError> { self.read.as_ref().map(|r| r()).transpose() }
    fn write_active(&self, active: bool) -> Result<(), ToolkitError> {
        self.active.as_ref().map_or(Ok(()), |w| w(active))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct WidgetActionBindingSnapshot {
    pub can_activate: bool,
    pub enabled: bool,
    pub active: bool,
    pub role: WidgetActionRole,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetActionSyncKind { Name, Target, Context, Presentation, Group(WidgetActionUpdateKind) }

struct ActionAncestorWatch { widget: crate::widget::WeakWidgetState, handler: HandlerId }
impl Drop for ActionAncestorWatch {
    fn drop(&mut self) {
        if let Some(w) = self.widget.upgrade() { w.disconnect_action_binding_changed(self.handler); }
    }
}

struct ActionGroupWatch { group: WidgetActionGroup, handler: HandlerId }
impl Drop for ActionGroupWatch {
    fn drop(&mut self) { self.group.disconnect_updates(self.handler); }
}

struct WidgetActionHelperInner {
    widget: crate::widget::WeakWidgetState,
    state: Cell<WidgetActionBindingSnapshot>,
    name: RefCell<Option<String>>,
    reporting: Cell<usize>,
    ancestors: RefCell<Vec<ActionAncestorWatch>>,
    group: RefCell<Option<ActionGroupWatch>>,
    destroy_handler: Cell<Option<HandlerId>>,
}

impl Drop for WidgetActionHelperInner {
    fn drop(&mut self) {
        if let (Some(w), Some(h)) = (self.widget.upgrade(), self.destroy_handler.take()) {
            w.disconnect_changed(h);
        }
    }
}

#[derive(Clone)]
pub(crate) struct WidgetActionHelper(Rc<WidgetActionHelperInner>);

struct ActionReporting<'a>(&'a Cell<usize>);
impl<'a> ActionReporting<'a> {
    fn enter(count: &'a Cell<usize>) -> Self { count.set(count.get() + 1); Self(count) }
}
impl Drop for ActionReporting<'_> {
    fn drop(&mut self) { self.0.set(self.0.get() - 1); }
}

impl WidgetActionHelper {
    pub fn new(widget: &WidgetState) -> Result<Self, ToolkitError> {
        let active = widget.action_presentation().map_or(Ok(None), |p| p.read())?.unwrap_or(false);
        let helper = Self(Rc::new(WidgetActionHelperInner {
            widget: widget.downgrade(),
            state: Cell::new(WidgetActionBindingSnapshot { enabled: widget.is_sensitive(), active, ..Default::default() }),
            name: RefCell::new(None),
            reporting: Cell::new(0),
            ancestors: RefCell::new(Vec::new()),
            group: RefCell::new(None),
            destroy_handler: Cell::new(None),
        }));
        let weak = Rc::downgrade(&helper.0);
        let handler = widget.connect_changed(move |change| {
            if matches!(change, crate::widget::WidgetChange::Destroyed) {
                if let Some(inner) = weak.upgrade() { Self(inner).disconnect(); }
            }
        }).map_err(sync_widget_err)?;
        helper.0.destroy_handler.set(Some(handler));
        Ok(helper)
    }

    pub fn snapshot(&self) -> WidgetActionBindingSnapshot { self.0.state.get() }
    pub(crate) fn reporting(&self) -> bool { self.0.reporting.get() != 0 }

    fn disconnect(&self) {
        let old = (std::mem::take(&mut *self.0.ancestors.borrow_mut()), self.0.group.borrow_mut().take());
        drop(old);
    }

    fn rebind(&self, widget: &WidgetState) -> Result<Option<WidgetActionGroup>, ToolkitError> {
        let source = widget.action_ancestors().map_err(sync_widget_err)?;
        let group = match widget.get_action_name().as_deref().and_then(|n| n.split_once('.')) {
            Some((prefix, _)) => widget.get_action_group(prefix).map_err(sync_widget_err)?,
            None => None,
        };
        let mut ancestors = Vec::with_capacity(source.len());
        for anc in source {
            let weak = Rc::downgrade(&self.0);
            let handler = anc.connect_action_binding_changed(move |ch| {
                if *ch == crate::widget::WidgetActionChange::Groups {
                    if let Some(inner) = weak.upgrade() { Self(inner).synchronize(WidgetActionSyncKind::Context); }
                }
            }).map_err(sync_widget_err)?;
            ancestors.push(ActionAncestorWatch { widget: anc.downgrade(), handler });
        }
        let watch = group.as_ref().map(|g| {
            let (weak, orig) = (Rc::downgrade(&self.0), g.downgrade());
            let handler = g.connect_updates(move |ev| {
                let (Some(inner), Some(g)) = (weak.upgrade(), orig.upgrade()) else { return; };
                let helper = Self(inner);
                let Some(w) = helper.0.widget.upgrade() else { return; };
                let matches = w.get_action_name().as_deref().and_then(|n| n.split_once('.')).is_some_and(|(_, n)| n == ev.name);
                let selected = helper.0.group.borrow().as_ref().is_some_and(|wa| wa.group.same_group(&g));
                if matches && selected { helper.synchronize(WidgetActionSyncKind::Group(ev.kind)); }
            });
            ActionGroupWatch { group: g.clone(), handler }
        });
        drop((self.0.ancestors.replace(ancestors), self.0.group.replace(watch)));
        Ok(group)
    }

    fn added(state: &mut WidgetActionBindingSnapshot, info: &WidgetActionInfo, target: Option<&dyn Any>) -> Result<(), ToolkitError> {
        state.can_activate = info.parameter.accepts(target);
        if !state.can_activate { return Ok(()); }
        state.enabled = info.enabled;
        if let (Some(t), Some(v)) = (target, &info.state) {
            state.active = v.matches(t).map_err(sync_action_err)?;
            state.role = WidgetActionRole::Radio;
        } else if let Some(v) = info.state.as_ref().and_then(|s| action_boolean(s.value())) {
            state.active = v;
            state.role = WidgetActionRole::Check;
        } else {
            state.role = WidgetActionRole::Normal;
        }
        Ok(())
    }

    fn removed(state: &mut WidgetActionBindingSnapshot) {
        if state.can_activate {
            state.can_activate = false;
            state.enabled = false;
            state.active = false;
        }
    }

    pub(crate) fn synchronize(&self, kind: WidgetActionSyncKind) {
        let _ = self.synchronize_inner(kind);
    }

    fn synchronize_inner(&self, kind: WidgetActionSyncKind) -> Result<(), ToolkitError> {
        let _reporting = ActionReporting::enter(&self.0.reporting);
        let widget = self.0.widget.upgrade().ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale")
        })?;
        let old_group = self.0.group.borrow().as_ref().map(|w| w.group.clone());
        let group = if matches!(kind, WidgetActionSyncKind::Group(_)) { old_group.clone() } else { self.rebind(&widget)? };
        let name = widget.get_action_name();
        let target_rc = widget.get_action_target_value();
        let target = target_rc.as_deref();
        let old_name = self.0.name.borrow().clone();
        let info = group.as_ref().and_then(|g| {
            name.as_deref().and_then(|n| n.split_once('.')).and_then(|(_, n)| g.action_info(n))
        });
        let pres = widget.action_presentation().unwrap_or_default();
        let orig = self.snapshot();
        let ctx_changed = kind == WidgetActionSyncKind::Context && match (&old_group, &group) {
            (None, None) => false,
            (Some(o), Some(n)) => !o.same_group(n),
            _ => true,
        };
        if ctx_changed && old_name.is_some() {
            let mut rem = orig;
            Self::removed(&mut rem);
            self.0.state.set(rem);
            if orig.enabled != rem.enabled { widget.set_sensitive(rem.enabled).map_err(sync_widget_err)?; }
            if orig.active != rem.active { pres.write_active(rem.active)?; }
        }
        let before = self.snapshot();
        let mut next = before;
        match kind {
            WidgetActionSyncKind::Name | WidgetActionSyncKind::Presentation => {
                if old_name.is_some() { Self::removed(&mut next); }
                if name.is_some() {
                    match &info { Some(i) => Self::added(&mut next, i, target)?, None => next.enabled = false }
                }
            }
            WidgetActionSyncKind::Context => if name.is_some() {
                if let Some(i) = &info { Self::added(&mut next, i, target)?; } else if !ctx_changed { Self::removed(&mut next); }
            },
            WidgetActionSyncKind::Target => {
                if name.is_none() { return Ok(()); }
                (next.can_activate, next.enabled, next.active) = (false, false, false);
                if let Some(i) = &info { Self::added(&mut next, i, target)?; }
            }
            WidgetActionSyncKind::Group(u) => match u {
                WidgetActionUpdateKind::Added => if let Some(i) = &info { Self::added(&mut next, i, target)?; },
                WidgetActionUpdateKind::Removed => Self::removed(&mut next),
                WidgetActionUpdateKind::Enabled => if let (true, Some(i)) = (next.can_activate, &info) { next.enabled = i.enabled; },
                WidgetActionUpdateKind::State => if next.can_activate {
                    next.active = match (info.as_ref().and_then(|i| i.state.as_ref()), target) {
                        (Some(s), Some(t)) => s.matches(t).map_err(sync_action_err)?,
                        (Some(s), None) => action_boolean(s.value()).unwrap_or(false),
                        (None, _) => false,
                    };
                },
            },
        }
        self.0.state.set(next);
        *self.0.name.borrow_mut() = name;
        let added = matches!(kind, WidgetActionSyncKind::Group(WidgetActionUpdateKind::Added)) || (ctx_changed && info.is_some());
        let force = kind == WidgetActionSyncKind::Presentation;
        let do_role = force || added || (kind == WidgetActionSyncKind::Context && before.role != next.role);
        let do_en = force || if added { next.can_activate && next.enabled } else { before.enabled != next.enabled };
        let do_act = force || if added { next.can_activate && next.active } else { before.active != next.active };
        if do_en { widget.set_sensitive(next.enabled).map_err(sync_widget_err)?; }
        if do_act { pres.write_active(next.active)?; }
        if let (true, Some(write)) = (do_role && next.can_activate, &pres.role) { write(next.role)?; }
        Ok(())
    }
}

fn action_boolean(value: &dyn Any) -> Option<bool> {
    value.downcast_ref::<bool>().copied().or_else(|| match value.downcast_ref::<VariantValue>() {
        Some(VariantValue::Boolean(v)) => Some(*v),
        _ => None,
    })
}
