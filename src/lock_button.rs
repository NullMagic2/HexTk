//! Asynchronous authorization button (`Permission` and `LockButton`).

use crate::context::{MainContext, TaskId};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::image::{Image, ImageGicon, ImageIconProvider};
use crate::signal::{HandlerId, Signal};
use crate::widget::{Button, Label, WidgetError, WidgetState};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::Arc;

const LOCK_TEXT_COUNT: usize = 5;
const TEXT_LOCK: usize = 0;
const TEXT_UNLOCK: usize = 1;
const TOOLTIP_LOCK: usize = 2;
const TOOLTIP_UNAVAILABLE: usize = 3;
const TOOLTIP_UNLOCK: usize = 4;
const LOCK_CONTENT_SPACING: i16 = 6;
const LOCK_TEXT_MESSAGES: [&str; LOCK_TEXT_COUNT] = [
    "Lock",
    "Unlock",
    "Dialog is unlocked.\nClick to prevent further changes",
    "System policy prevents changes.\nContact your system administrator",
    "Dialog is locked.\nClick to make changes",
];
const TEXT_PROPERTIES: [&str; LOCK_TEXT_COUNT] = [
    "text-lock", "text-unlock", "tooltip-lock", "tooltip-not-authorized", "tooltip-unlock",
];
const LOCK_PAGE: &str = "lock";
const UNLOCK_PAGE: &str = "unlock";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PermissionState {
    pub allowed: bool,
    pub can_acquire: bool,
    pub can_release: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionAction { Acquire, Release }

pub type PermissionFuture = Pin<Box<dyn Future<Output = Result<PermissionState, ToolkitError>>>>;

pub trait PermissionBackend {
    fn request(&self, action: PermissionAction) -> PermissionFuture;
}

struct PermissionInner {
    state: Cell<PermissionState>,
    revision: Cell<u64>,
    busy: Cell<bool>,
    backend: Rc<dyn PermissionBackend>,
    changed: Signal<PermissionState>,
}

#[derive(Clone)]
pub struct Permission(Rc<PermissionInner>);

impl Permission {
    pub fn new(state: PermissionState, backend: Rc<dyn PermissionBackend>) -> Self {
        Self(Rc::new(PermissionInner {
            state: Cell::new(state), revision: Cell::new(0), busy: Cell::new(false),
            backend, changed: Signal::new(),
        }))
    }
    pub fn state(&self) -> PermissionState { self.0.state.get() }
    pub fn is_busy(&self) -> bool { self.0.busy.get() }
    pub fn same_object(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    pub fn update(&self, state: PermissionState) -> bool {
        if self.state() == state { return false; }
        self.0.revision.set(self.0.revision.get() + 1);
        self.0.state.set(state);
        self.0.changed.emit(&state);
        true
    }

    crate::signal_methods! {
        pub connect connect_changed(&PermissionState) => [0.changed];
        pub disconnect disconnect => [0.changed];
    }

    pub async fn request(&self, action: PermissionAction) -> Result<PermissionState, ToolkitError> {
        self.request_cancellable(action, Rc::new(Cell::new(false))).await
    }

    async fn request_cancellable(&self, action: PermissionAction, cancelled: Rc<Cell<bool>>) -> Result<PermissionState, ToolkitError> {
        if cancelled.get() { return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Stale, "permission: stale")); }
        let state = self.state();
        let available = match action {
            PermissionAction::Acquire => state.can_acquire,
            PermissionAction::Release => state.can_release,
        };
        if !available { return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "permission: unavailable")); }
        if self.0.busy.replace(true) { return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Busy, "permission: busy")); }
        let _busy = Busy(&self.0.busy);
        let revision = self.0.revision.get();
        let next = self.0.backend.request(action).await?;
        if cancelled.get() || self.0.revision.get() != revision {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Stale, "permission: stale"));
        }
        self.update(next);
        Ok(next)
    }
}

struct Busy<'a>(&'a Cell<bool>);
impl Drop for Busy<'_> { fn drop(&mut self) { self.0.set(false); } }

struct PermissionBinding { permission: Permission, handler: HandlerId }
impl Drop for PermissionBinding { fn drop(&mut self) { self.permission.disconnect(self.handler); } }

#[derive(Clone)]
pub enum LockButtonValue {
    Permission(Option<Permission>),
    Text(Option<String>),
}

#[derive(Clone)]
pub struct LockButtonNotification {
    pub name: &'static str,
    pub value: LockButtonValue,
}

struct PendingRequest { task: TaskId, cancelled: Rc<Cell<bool>> }

struct LockInner {
    button: Button,
    content: LockContent,
    context: MainContext,
    permission: RefCell<Option<PermissionBinding>>,
    pending: RefCell<Option<PendingRequest>>,
    text: RefCell<[Option<String>; LOCK_TEXT_COUNT]>,
    changed: Signal<LockButtonNotification>,
    clicked: Cell<Option<HandlerId>>,
    last_error: RefCell<Option<ToolkitError>>,
}

impl LockInner {
    fn cancel_pending(&self) {
        if let Some(pending) = self.pending.borrow_mut().take() {
            pending.cancelled.set(true);
            self.context.cancel(pending.task);
        }
    }
}

impl Drop for LockInner {
    fn drop(&mut self) {
        self.cancel_pending();
        if let Some(h) = self.clicked.take() { self.button.disconnect_clicked(h); }
    }
}

struct LockContent {
    container: crate::widget_box::WidgetBox,
    image: Image,
    stack: crate::stack::Stack,
    labels: [Label; 2],
    icons: [Arc<ImageGicon>; 2],
}

impl LockContent {
    fn new(provider: Option<Rc<dyn ImageIconProvider>>) -> Result<Self, ToolkitError> {
        let container = crate::widget_box::WidgetBox::new(crate::box_layout::BoxOrientation::Horizontal, LOCK_CONTENT_SPACING);
        for axis in [crate::widget_layout::WidgetLayoutAxis::Horizontal, crate::widget_layout::WidgetLayoutAxis::Vertical] {
            container.widget().set_alignment(axis, crate::widget_layout::WidgetAlignment::Center);
        }
        let image = Image::new();
        image.set_icon_provider(provider).map_err(presentation_error)?;
        let stack = crate::stack::Stack::new();
        let labels = [Label::new(LOCK_TEXT_MESSAGES[TEXT_LOCK]), Label::new(LOCK_TEXT_MESSAGES[TEXT_UNLOCK])];
        for (label, name) in labels.iter().zip([LOCK_PAGE, UNLOCK_PAGE]) {
            label.set_xalign(0.0);
            label.widget().set_visible(true)?;
            stack.add_named(OwnedWidget::new(label.clone()), name.to_owned()).map_err(presentation_error)?;
        }
        image.widget().set_visible(true)?;
        stack.widget().set_visible(true)?;
        container.pack_start(OwnedWidget::new(image.clone()), false, false, 0).map_err(presentation_error)?;
        container.pack_start(OwnedWidget::new(stack.clone()), false, true, 0).map_err(presentation_error)?;
        container.widget().set_visible(true)?;
        let themed = |names: [&str; 2]| Arc::new(ImageGicon::Themed(names.map(Arc::<str>::from).to_vec().into()));
        Ok(Self {
            container, image, stack, labels,
            icons: [themed(["changes-prevent-symbolic", "changes-prevent"]), themed(["changes-allow-symbolic", "changes-allow"])],
        })
    }
}

fn presentation_error(error: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("permission: service: {:?}", error.to_string()))
}

struct LockAccessibleClass(Weak<LockInner>);

impl crate::accessibility::AccessibleClass for LockAccessibleClass {
    fn get_name(&self, accessible: &crate::accessibility::Accessible) -> Result<Option<String>, ToolkitError> {
        let Some(button) = self.0.upgrade() else { return Ok(None); };
        if !accessible.get_widget().is_some_and(|w| w.shares_state_with(button.button.widget()) && !w.is_destroyed()) {
            return Ok(None);
        }
        let label = match button.content.stack.visible_child_name().as_deref() {
            Some(LOCK_PAGE) => &button.content.labels[TEXT_LOCK],
            Some(UNLOCK_PAGE) => &button.content.labels[TEXT_UNLOCK],
            _ => return Ok(None),
        };
        Ok(Some(label.text()))
    }
}

#[derive(Clone)]
pub struct LockButton(Rc<LockInner>);

impl WidgetObject for LockButton {
    fn connect_action_activation(&self, cb: crate::widget_object::WidgetActivationObserver) -> Result<Option<crate::widget_object::WidgetActivationConnection>, ToolkitError> {
        crate::widget_object::WidgetActivationConnection::for_button(&self.button(), cb).map(Some)
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.0.button.owned_image_children()) }
}

impl LockButton {
    pub fn new(context: &MainContext, permission: Option<&Permission>) -> Result<Self, ToolkitError> {
        Self::with_services(context, permission, None, None)
    }

    pub fn with_services(
        context: &MainContext,
        permission: Option<&Permission>,
        translations: Option<&crate::localization::TranslationContext>,
        icon_provider: Option<Rc<dyn ImageIconProvider>>,
    ) -> Result<Self, ToolkitError> {
        let mut text = LOCK_TEXT_MESSAGES.map(|m| Some(m.to_owned()));
        if let Some(t) = translations {
            for (slot, msg) in text.iter_mut().zip(LOCK_TEXT_MESSAGES) {
                *slot = Some(t.translate(Some(crate::localization::GTK_COMPAT_TRANSLATION_DOMAIN), msg).map_err(presentation_error)?);
            }
        }
        let result = Self(Rc::new(LockInner {
            button: Button::new_empty(),
            content: LockContent::new(icon_provider)?,
            context: context.clone(),
            permission: RefCell::new(None),
            pending: RefCell::new(None),
            text: RefCell::new(text),
            changed: Signal::new(),
            clicked: Cell::new(None),
            last_error: RefCell::new(None),
        }));
        let widget = result.widget();
        widget.set_constructed_type("GtkLockButton", "button");
        let weak = Rc::downgrade(&result.0);
        widget.set_owned_body_capture(move || weak.upgrade().map(|i| OwnedWidget::new(LockButton(i))))?;
        result.button().set_child(Some(&OwnedWidget::new(result.0.content.container.clone())))?;
        widget.get_style_context().map_err(presentation_error)?.add_class("lock").map_err(presentation_error)?;
        let weak = Rc::downgrade(&result.0);
        let class = widget.style_class();
        let accessible_type = class.accessible_type().derive(move || {
            Ok(crate::accessibility::Accessible::with_class(Rc::new(LockAccessibleClass(weak.clone()))))
        });
        class.set_accessible_type(&accessible_type).map_err(presentation_error)?;
        class.set_accessible_role(crate::accessibility::AccessibleRole::PUSH_BUTTON);
        let weak = Rc::downgrade(&result.0);
        let handler = result.0.button.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                let button = LockButton(inner);
                let outcome = button.schedule_permission_request();
                button.record(outcome);
            }
        })?;
        result.0.clicked.set(Some(handler));
        result.set_permission(permission)?;
        result.synchronize()?;
        Ok(result)
    }

    pub fn widget(&self) -> WidgetState { self.0.button.widget().clone() }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn image(&self) -> Image { self.0.content.image.clone() }
    pub fn get_permission(&self) -> Option<Permission> { self.0.permission.borrow().as_ref().map(|b| b.permission.clone()) }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.last_error.borrow_mut().take() }
    fn record(&self, outcome: Result<(), ToolkitError>) { if let Err(e) = outcome { *self.0.last_error.borrow_mut() = Some(e); } }

    crate::signal_methods! {
        pub connect connect_notify(&LockButtonNotification) => [0.changed];
        pub disconnect disconnect => [0.changed];
    }

    pub fn set_permission(&self, permission: Option<&Permission>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if match (self.get_permission(), permission) { (None, None) => true, (Some(a), Some(b)) => a.same_object(b), _ => false } {
            return Ok(());
        }
        let binding = permission.map(|p| {
            let weak = Rc::downgrade(&self.0);
            let handler = p.connect_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    let button = LockButton(inner);
                    let outcome = button.synchronize();
                    button.record(outcome);
                }
            });
            PermissionBinding { permission: p.clone(), handler }
        });
        self.0.cancel_pending();
        drop(self.0.permission.replace(binding));
        self.synchronize()?;
        self.0.changed.emit(&LockButtonNotification { name: "permission", value: LockButtonValue::Permission(permission.cloned()) });
        Ok(())
    }

    pub fn property(&self, name: &str) -> Option<LockButtonValue> {
        if name == "permission" { return Some(LockButtonValue::Permission(self.get_permission())); }
        let i = TEXT_PROPERTIES.iter().position(|p| *p == name)?;
        Some(LockButtonValue::Text(self.0.text.borrow()[i].clone()))
    }

    pub fn set_property(&self, name: &str, value: LockButtonValue) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if name == "permission" {
            let LockButtonValue::Permission(permission) = value else {
                return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "permission: unavailable"));
            };
            let changed = match (self.get_permission(), permission.as_ref()) {
                (None, None) => false, (Some(a), Some(b)) => !a.same_object(b), _ => true,
            };
            self.set_permission(permission.as_ref())?;
            if !changed {
                self.0.changed.emit(&LockButtonNotification { name: "permission", value: LockButtonValue::Permission(permission) });
            }
            return Ok(());
        }
        let (Some(i), LockButtonValue::Text(text)) = (TEXT_PROPERTIES.iter().position(|p| *p == name), value) else {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "permission: unavailable"));
        };
        if self.0.text.borrow()[i] != text {
            self.0.text.borrow_mut()[i] = text.clone();
            self.synchronize()?;
        }
        self.0.changed.emit(&LockButtonNotification { name: TEXT_PROPERTIES[i], value: LockButtonValue::Text(text) });
        Ok(())
    }

    fn synchronize(&self) -> Result<(), ToolkitError> {
        let state = self.get_permission().map_or(
            PermissionState { allowed: true, can_acquire: false, can_release: false },
            |p| p.state(),
        );
        let text = self.0.text.borrow().clone();
        let (label, tooltip) = if state.allowed { (TEXT_LOCK, TOOLTIP_LOCK) }
            else if state.can_acquire { (TEXT_UNLOCK, TOOLTIP_UNLOCK) }
            else { (TEXT_UNLOCK, TOOLTIP_UNAVAILABLE) };
        let content = &self.0.content;
        content.image.set_from_gicon(Some(content.icons[label].clone()), crate::icon_set::IconSize::MENU).map_err(presentation_error)?;
        for i in [TEXT_LOCK, TEXT_UNLOCK] {
            content.labels[i].set_text(text[i].as_deref().unwrap_or_default())?;
        }
        content.stack.set_visible_child_name(if state.allowed { LOCK_PAGE } else { UNLOCK_PAGE }).map_err(presentation_error)?;
        if let Some(a) = self.widget().peek_accessible() { a.notify_name_changed(); }
        let widget = self.widget();
        widget.set_tooltip_markup(text[tooltip].as_deref())?;
        widget.set_sensitive(state.allowed || state.can_acquire)?;
        widget.set_visible(!(state.allowed && !state.can_release))?;
        widget.queue_resize()?;
        Ok(())
    }

    fn schedule_permission_request(&self) -> Result<(), ToolkitError> {
        if self.0.pending.borrow().is_some() { return Ok(()); }
        let Some(permission) = self.get_permission() else { return Ok(()); };
        let state = permission.state();
        let (action, possible) = if state.allowed {
            (PermissionAction::Release, state.can_release)
        } else {
            (PermissionAction::Acquire, state.can_acquire)
        };
        if !possible { return Ok(()); }
        let cancelled = Rc::new(Cell::new(false));
        let guard = PendingGuard { button: Rc::downgrade(&self.0), cancelled: cancelled.clone() };
        let task = self.0.context.spawn_local(async move {
            let result = permission.request_cancellable(action, guard.cancelled.clone()).await;
            if let (Err(error), Some(inner)) = (result, guard.button.upgrade()) {
                if !guard.cancelled.get() { *inner.last_error.borrow_mut() = Some(error); }
            }
        });
        *self.0.pending.borrow_mut() = Some(PendingRequest { task, cancelled });
        Ok(())
    }
}

struct PendingGuard { button: Weak<LockInner>, cancelled: Rc<Cell<bool>> }

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if self.cancelled.get() { return; }
        if let Some(inner) = self.button.upgrade() {
            inner.pending.borrow_mut().take();
            let button = LockButton(inner);
            if !button.widget().is_destroyed() {
                let outcome = button.synchronize();
                button.record(outcome);
            }
        }
    }
}
