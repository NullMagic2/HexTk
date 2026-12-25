//! Concrete Rust widget body ownership (`OwnedWidget`, `WidgetObject`, `Bin`).

use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::link_button::LinkButton;
use crate::scale::Scale;
use crate::search_entry::SearchEntry;
use crate::spin_button::SpinButton;
use crate::widget::{Button, Label, ToggleButton, WeakWidgetState, WidgetError, WidgetState};
use std::any::Any;
use std::rc::{Rc, Weak};

mod ancestry;
pub(crate) use ancestry::*;

pub(crate) type WidgetActivationObserver = Rc<dyn Fn()>;

pub struct WidgetActivationReceipt(Box<dyn Any>);

impl WidgetActivationReceipt {
    pub fn new<T: 'static>(result: T) -> Self { Self(Box::new(result)) }
    pub fn result<T: 'static>(&self) -> Option<&T> { self.0.downcast_ref() }
}

impl std::fmt::Debug for WidgetActivationReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WidgetActivationReceipt { .. }")
    }
}

#[derive(Clone, Default)]
pub struct WidgetValueInterfaces {
    pub label: Option<Label>,
    pub editable: Option<crate::editable::EditableModel>,
    pub slider: Option<crate::adjustment::Adjustment>,
    pub text_buffer: Option<crate::text_buffer::TextBuffer>,
}

pub struct WidgetActivationConnection {
    widget: WidgetState,
    disconnect: Option<Box<dyn FnOnce()>>,
}

impl WidgetActivationConnection {
    pub fn new(widget: WidgetState, disconnect: impl FnOnce() + 'static) -> Self {
        Self { widget, disconnect: Some(Box::new(disconnect)) }
    }
    pub fn widget_state(&self) -> WidgetState { self.widget.clone() }
    pub fn disconnect(&mut self) -> bool {
        let Some(f) = self.disconnect.take() else { return false; };
        f();
        true
    }
    pub(crate) fn for_button(button: &Button, callback: WidgetActivationObserver) -> Result<Self, ToolkitError> {
        let source = button.clone();
        let id = button.connect_clicked(move |_| callback())?;
        Ok(Self::new(button.widget().clone(), move || { source.disconnect_clicked(id); }))
    }
    pub(crate) fn for_entry(entry: &Entry, callback: WidgetActivationObserver) -> Result<Self, ToolkitError> {
        let source = entry.clone();
        let id = entry.connect_activate(move |_| callback());
        Ok(Self::new(entry.widget(), move || { source.disconnect_activate(id); }))
    }
}

impl Drop for WidgetActivationConnection {
    fn drop(&mut self) { self.disconnect(); }
}

pub trait WidgetObject: 'static {
    fn widget_state(&self) -> WidgetState;
    fn emit_activation(&self) -> Option<WidgetActivationReceipt> { None }
    fn activation_signal(&self) -> Option<&'static str> { None }
    fn parent_instance(&self) -> Option<OwnedWidget> { None }
    fn value_interfaces(&self) -> WidgetValueInterfaces { WidgetValueInterfaces::default() }
    fn connect_action_activation(&self, _callback: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> { Ok(None) }
    fn add_child(&self, _child: &OwnedWidget) -> Result<(), ToolkitError> {
        Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unsupported, "widget child addition: unsupported"))
    }
    fn remove_child(&self, _child: &OwnedWidget) -> Result<(), ToolkitError> {
        Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "widget child removal: unsupported"))
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(Vec::new()) }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.show_all_children() }
    fn scrollable(&self) -> Option<&dyn crate::viewport::Scrollable> { None }
}

trait ErasedWidget: WidgetObject {
    fn as_any(&self) -> &dyn Any;
}
impl<T: WidgetObject> ErasedWidget for T {
    fn as_any(&self) -> &dyn Any { self }
}

#[derive(Clone)]
pub struct OwnedWidget {
    body: Rc<dyn ErasedWidget>,
    state: WidgetState,
}

#[derive(Clone)]
pub struct WeakOwnedWidget {
    body: Weak<dyn ErasedWidget>,
    state: WeakWidgetState,
}

fn is_child_of(child: &OwnedWidget, parent: &WidgetState) -> bool {
    child.state.container_parent().is_some_and(|actual| actual.shares_state_with(parent))
}

fn removal_widget_err(err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget child removal: widget: {err:?}"))
}

impl OwnedWidget {
    pub fn parent_instance(&self) -> Option<OwnedWidget> { self.body.parent_instance() }
    pub fn scrollable(&self) -> Option<&dyn crate::viewport::Scrollable> { self.body.scrollable() }
    pub fn new<T: WidgetObject>(widget: T) -> Self { Self::from_rc(Rc::new(widget)) }
    pub fn from_rc<T: WidgetObject>(widget: Rc<T>) -> Self {
        let state = widget.widget_state();
        let owned = Self { body: widget, state };
        owned.state.register_owned_body(owned.downgrade());
        owned
    }
    pub fn widget_state(&self) -> WidgetState { self.state.clone() }
    pub fn downcast_ref<T: WidgetObject>(&self) -> Option<&T> { self.body.as_any().downcast_ref() }
    pub fn downgrade(&self) -> WeakOwnedWidget {
        WeakOwnedWidget { body: Rc::downgrade(&self.body), state: self.state.downgrade() }
    }
    pub(crate) fn shares_object_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.body, &other.body) }

    pub(crate) fn activation_signal(&self) -> Result<Option<&'static str>, ToolkitError> {
        self.state.ensure_live()?;
        Ok(self.body.activation_signal())
    }

    pub(crate) fn emit_activation(&self) -> Result<Option<WidgetActivationReceipt>, ToolkitError> {
        if self.activation_signal()?.is_none() { return Ok(None); }
        self.body.emit_activation().map(Some).ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget activation: declared activation signal has no class emitter")
        })
    }

    pub(crate) fn connect_action_activation(&self, callback: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
        self.state.ensure_live()?;
        let conn = self.body.connect_action_activation(callback)?;
        if conn.as_ref().is_some_and(|c| !c.widget.shares_state_with(&self.state)) {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget activation: wrong widget"));
        }
        Ok(conn)
    }

    pub(crate) fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        child.state.validate_container_parent(&self.state)
            .map_err(|err| ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("widget child addition: widget: {err:?}")))?;
        self.body.add_child(child)?;
        let wrapped = child.state.container_parent()
            .and_then(|w| w.container_parent())
            .is_some_and(|owner| owner.shares_state_with(&self.state));
        if is_child_of(child, &self.state) || wrapped {
            Ok(())
        } else {
            Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget child addition: parent changed"))
        }
    }

    pub fn remove_from_parent(&self) -> Result<(), ToolkitError> {
        let source = &self.state;
        source.ensure_live().map_err(removal_widget_err)?;
        let Some(parent) = source.checked_container_parent().map_err(removal_widget_err)? else { return Ok(()); };
        let parent = parent.capture_container_body().map_err(removal_widget_err)?
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "widget child removal: unsupported"))?;
        parent.body.remove_child(self)?;
        match source.checked_container_parent() {
            Ok(None) => Ok(()),
            Ok(Some(_)) => Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget child removal: parent changed")),
            Err(error) => Err(removal_widget_err(error)),
        }
    }

    pub fn show_all(&self) -> Result<(), WidgetError> { show_owned(self, false) }
    pub(crate) fn show_all_default(&self) -> Result<(), WidgetError> { show_owned(self, true) }
    pub fn children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.children_with_policy(WidgetChildrenPolicy::Public) }
    pub fn all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.children_with_policy(WidgetChildrenPolicy::All) }

    pub(crate) fn children_with_policy(&self, policy: WidgetChildrenPolicy) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.state.ensure_live()?;
        match policy {
            WidgetChildrenPolicy::Public => self.body.show_all_children(),
            WidgetChildrenPolicy::All => self.body.forall_children(),
        }
    }

    pub fn foreach(&self, mut callback: impl FnMut(&OwnedWidget)) -> Result<(), WidgetError> {
        for child in &self.children_with_policy(WidgetChildrenPolicy::Public)? {
            if is_child_of(child, &self.state) { callback(child); }
        }
        Ok(())
    }
}

impl WeakOwnedWidget {
    pub(crate) fn base_state(&self) -> Option<WidgetState> { self.state.upgrade() }
    pub(crate) fn is_alive(&self) -> bool { self.body.strong_count() != 0 }
    pub fn upgrade(&self) -> Option<OwnedWidget> {
        Some(OwnedWidget { body: self.body.upgrade()?, state: self.state.upgrade()? })
    }
    pub(crate) fn capture_current_body(&self) -> Result<Option<OwnedWidget>, WidgetError> {
        if let Some(body) = self.upgrade() { return Ok(Some(body)); }
        let Some(state) = self.state.upgrade() else { return Ok(None); };
        if state.is_destroyed() { state.capture_retained_owning_body().map(Some) } else { state.capture_owning_body().map(Some) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WidgetChildrenPolicy { Public, All }

pub(crate) fn collect_show_all_children<'a>(children: impl IntoIterator<Item = &'a OwnedWidget>) -> Result<Vec<OwnedWidget>, WidgetError> {
    Ok(children.into_iter().cloned().collect())
}

fn show_owned(object: &OwnedWidget, skip_class: bool) -> Result<(), WidgetError> {
    let widget = &object.state;
    widget.ensure_live()?;
    if !skip_class && (widget.no_show_all() || widget.dispatch_show_all_override()?) { return Ok(()); }
    for child in object.body.show_all_children()? {
        if is_child_of(&child, widget) { show_owned(&child, false)?; }
    }
    widget.show()
}

impl WidgetObject for WidgetState {
    fn widget_state(&self) -> WidgetState { self.clone() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.direct_children() }
}

macro_rules! impl_button_widget_object {
    ($ty:ty, |$s:ident| $btn:expr) => {
        impl WidgetObject for $ty {
            fn activation_signal(&self) -> Option<&'static str> { Some("activate") }
            fn emit_activation(&self) -> Option<WidgetActivationReceipt> {
                let $s = self;
                Some(WidgetActivationReceipt::new(($btn).emit_action(crate::widget::ButtonAction::Activate)))
            }
            fn connect_action_activation(&self, callback: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
                let $s = self;
                WidgetActivationConnection::for_button(&($btn), callback).map(Some)
            }
            fn widget_state(&self) -> WidgetState { self.widget().clone() }
            fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
                let $s = self;
                Ok(($btn).owned_image_children())
            }
        }
    };
}
impl_button_widget_object!(Button, |s| s);
impl_button_widget_object!(LinkButton, |s| s.button());
impl_button_widget_object!(ToggleButton, |s| s.button());

macro_rules! impl_entry_widget_object {
    ($ty:ty, |$s:ident| $entry:expr, $activate:expr, $slider:expr) => {
        impl WidgetObject for $ty {
            fn activation_signal(&self) -> Option<&'static str> { Some("activate") }
            fn emit_activation(&self) -> Option<WidgetActivationReceipt> {
                let $s = self;
                Some(WidgetActivationReceipt::new($activate))
            }
            fn value_interfaces(&self) -> WidgetValueInterfaces {
                let $s = self;
                WidgetValueInterfaces { editable: Some(($entry).editable()), slider: $slider, ..Default::default() }
            }
            fn connect_action_activation(&self, callback: WidgetActivationObserver) -> Result<Option<WidgetActivationConnection>, ToolkitError> {
                let $s = self;
                WidgetActivationConnection::for_entry(&($entry), callback).map(Some)
            }
            fn widget_state(&self) -> WidgetState { self.widget() }
        }
    };
}
impl_entry_widget_object!(Entry, |s| s, s.activate(), None);
impl_entry_widget_object!(SearchEntry, |s| s.entry(), s.entry().activate(), None);
impl_entry_widget_object!(SpinButton, |s| s.entry(), s.activate(), Some(s.adjustment()));

impl WidgetObject for Label {
    fn value_interfaces(&self) -> WidgetValueInterfaces {
        WidgetValueInterfaces { label: Some(self.clone()), ..Default::default() }
    }
    fn widget_state(&self) -> WidgetState { self.widget().clone() }
}

impl WidgetObject for Scale {
    fn value_interfaces(&self) -> WidgetValueInterfaces {
        WidgetValueInterfaces { slider: Some(self.adjustment()), ..Default::default() }
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
}

pub trait Bin: WidgetObject {
    fn get_child(&self) -> Option<OwnedWidget>;
}

macro_rules! impl_bin_child {
    ($($ty:path),+) => {$(
        impl Bin for $ty {
            fn get_child(&self) -> Option<OwnedWidget> { self.child() }
        }
    )+};
}
impl_bin_child!(crate::alignment::Alignment, crate::viewport::Viewport, crate::event_box::EventBox);

impl Bin for crate::frame::Frame {
    fn get_child(&self) -> Option<OwnedWidget> {
        self.child(crate::frame::FrameSlot::Content).map(|c| c.object)
    }
}
