//! Module: hex_toolkit::dialog
//! Purpose: Own response futures, recursive dialog waits and native action routing.

use crate::{
    accessibility::AccessibleRole, box_layout::BoxOrientation,
    button_box::{ButtonBox, ButtonBoxStyle}, context::{EventRuntime, MainLoop, NestedMainLoop},
    dialog_actions::{DialogActions, alternative_dialog_button_order, place_cancel_last, settings_alternative_button_order},
    error::{ErrorDomain, ErrorKind, ToolkitError},
    event_controller::{ClassHandlerSlot, ControllerError, EventController, EventControllerClass, PropagationPhase},
    gdk_device::GdkDeviceWindow, gdk_event::{GdkEvent, GdkEventMask, GdkEventType},
    gdk_window::GdkWindowTypeHint, header_bar::{HeaderBar, HeaderBarChildId, HeaderBarPack},
    identity::OwnerId, image::Image, localization::{GTK_COMPAT_TRANSLATION_DOMAIN, TranslationContext},
    settings::{SettingValue, Settings}, signal::{HandlerId, Signal},
    size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry}, text_attributes::{TextTagStyle, TextTagValue},
    widget::{Button, Label, LabelAttribute, LabelAttributes, WidgetChange, WidgetError, WidgetEventKind, WidgetNativeLifecycleKind, WidgetState},
    widget_box::{WidgetBox, WidgetBoxChildId, WidgetBoxPack}, widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetMargins},
    widget_object::{OwnedWidget, WidgetActivationConnection, WidgetObject},
    window::{Window, WindowChangeKind, WindowNative}, window_group::{WindowEnvironment, WindowGroup},
};
use std::{cell::{Cell, RefCell}, future::Future, pin::Pin, rc::{Rc, Weak}, sync::Arc, task::{Context, Poll, Waker}};

fn dlg_err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Dialog, kind, msg) }
fn win_err(error: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Dialog, ErrorKind::InvalidArgument, format!("dialog window: source: {:?}", format!("{error:?}")))
}
fn header_pref(widget: &WidgetState) -> Result<bool, ToolkitError> {
    match widget.bound_settings()? {
        Some(s) => match s.get("gtk-dialogs-use-header").map_err(win_err)? {
            SettingValue::Boolean(h) => Ok(h),
            _ => Err(dlg_err(ErrorKind::InvalidArgument, "dialog window: invalid value")),
        },
        None => Ok(false),
    }
}
fn check_text(text: Option<&str>) -> Result<(), ToolkitError> {
    if text.is_some_and(|t| t.contains('\0')) { Err(dlg_err(ErrorKind::InvalidArgument, "dialog window: invalid value")) } else { Ok(()) }
}

/// A response identifier preserving GTK3's signed integer response contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResponseId(i32);

impl ResponseId {
    pub const NONE: Self = Self(-1);
    pub const REJECT: Self = Self(-2);
    pub const ACCEPT: Self = Self(-3);
    pub const DELETE_EVENT: Self = Self(-4);
    pub const OK: Self = Self(-5);
    pub const CANCEL: Self = Self(-6);
    pub const CLOSE: Self = Self(-7);
    pub const YES: Self = Self(-8);
    pub const NO: Self = Self(-9);
    pub const APPLY: Self = Self(-10);
    pub const HELP: Self = Self(-11);

    pub const fn new(value: i32) -> Self { Self(value) }
    pub const fn value(self) -> i32 { self.0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DialogOutcome {
    Response(ResponseId),
    Cancelled,
    Destroyed,
}

#[derive(Default)]
struct Completion {
    outcome: Option<DialogOutcome>,
    waker: Option<Waker>,
}

fn finish(completion: &Rc<RefCell<Completion>>, outcome: DialogOutcome) {
    let waker = {
        let mut s = completion.borrow_mut();
        if s.outcome.is_some() { return; }
        s.outcome = Some(outcome);
        s.waker.take()
    };
    if let Some(w) = waker { w.wake(); }
}

struct Pending { id: u64, completion: Rc<RefCell<Completion>> }

struct State {
    destroyed: bool,
    modal: bool,
    next_request: u64,
    pending: Option<Pending>,
    actions: DialogActions,
}

#[doc(hidden)]
pub struct Inner {
    state: RefCell<State>,
    response: Signal<ResponseId>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(p) = self.state.get_mut().pending.take() {
            finish(&p.completion, DialogOutcome::Destroyed);
        }
    }
}

#[derive(Clone)]
pub struct Dialog { inner: Rc<Inner> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DialogResponseRevision { generation: u64, pending: Option<u64> }

crate::impl_rc_handle!(Dialog => Inner, inner);
pub type WeakDialog = crate::handle::WeakHandle<Dialog>;

impl Default for Dialog {
    fn default() -> Self { Self::new() }
}

impl Dialog {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(Inner {
                state: RefCell::new(State {
                    destroyed: false, modal: false, next_request: 0,
                    pending: None, actions: DialogActions::default(),
                }),
                response: Signal::new(),
            }),
        }
    }

    pub fn downgrade(&self) -> WeakDialog { crate::handle::RcHandle::downgrade(self) }
    pub fn is_destroyed(&self) -> bool { self.inner.state.borrow().destroyed }

    pub fn response_revision(&self) -> DialogResponseRevision {
        let s = self.inner.state.borrow();
        DialogResponseRevision { generation: s.next_request, pending: s.pending.as_ref().map(|p| p.id) }
    }

    pub fn set_actions(&self, actions: DialogActions) -> Result<(), ToolkitError> {
        let mut s = self.inner.state.borrow_mut();
        if s.destroyed { return Err(dlg_err(ErrorKind::Destroyed, "dialog: destroyed")); }
        s.actions = actions;
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_response(&ResponseId) => [inner.response];
        pub disconnect disconnect_response => [inner.response];
    }

    pub(crate) fn response_async(&self, modal: bool) -> Result<ResponseFuture, ToolkitError> {
        let mut s = self.inner.state.borrow_mut();
        if s.destroyed { return Err(dlg_err(ErrorKind::Destroyed, "dialog: destroyed")); }
        if s.pending.is_some() { return Err(dlg_err(ErrorKind::AlreadyAttached, "dialog: already pending")); }
        let id = s.next_request + 1;
        let completion = Rc::new(RefCell::new(Completion::default()));
        s.next_request = id;
        s.modal = modal;
        s.pending = Some(Pending { id, completion: completion.clone() });
        Ok(ResponseFuture { dialog: Rc::downgrade(&self.inner), id, completion })
    }

    pub fn respond(&self, response: ResponseId) -> Result<(), ToolkitError> {
        self.respond_inner(response, None)
    }

    fn respond_inner(&self, response: ResponseId, rev: Option<DialogResponseRevision>) -> Result<(), ToolkitError> {
        if self.is_destroyed() { return Err(dlg_err(ErrorKind::Destroyed, "dialog: destroyed")); }
        if rev.is_some_and(|r| r != self.response_revision()) {
            return Err(dlg_err(ErrorKind::Stale, "dialog: stale request"));
        }
        let pending = {
            let mut s = self.inner.state.borrow_mut();
            s.modal = false;
            s.pending.take()
        };
        if let Some(p) = pending { finish(&p.completion, DialogOutcome::Response(response)); }
        self.inner.response.emit(&response);
        Ok(())
    }

    pub fn cancel(&self) -> bool { self.end_pending(false, DialogOutcome::Cancelled) }
    pub fn destroy(&self) { self.end_pending(true, DialogOutcome::Destroyed); }

    fn end_pending(&self, destroy: bool, outcome: DialogOutcome) -> bool {
        let pending = {
            let mut s = self.inner.state.borrow_mut();
            s.destroyed |= destroy;
            s.modal = false;
            s.pending.take()
        };
        let ended = pending.is_some();
        if let Some(p) = pending { finish(&p.completion, outcome); }
        ended
    }
}

pub(crate) struct ResponseFuture {
    dialog: Weak<Inner>,
    id: u64,
    completion: Rc<RefCell<Completion>>,
}

impl Future for ResponseFuture {
    type Output = DialogOutcome;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut s = self.completion.borrow_mut();
        if let Some(outcome) = s.outcome { return Poll::Ready(outcome); }
        if !s.waker.as_ref().is_some_and(|w| w.will_wake(cx.waker())) {
            s.waker = Some(cx.waker().clone());
        }
        Poll::Pending
    }
}

impl Drop for ResponseFuture {
    fn drop(&mut self) {
        if let Some(dialog) = self.dialog.upgrade() {
            let mut s = dialog.state.borrow_mut();
            if s.pending.as_ref().is_some_and(|p| p.id == self.id) {
                s.modal = false;
                s.pending.take();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DialogFlags {
    pub modal: bool,
    pub destroy_with_parent: bool,
    pub use_header_bar: bool,
}

pub struct DialogCloseRequest {
    pub dialog: DialogWindow,
    stopped: Cell<bool>,
}

impl DialogCloseRequest {
    pub fn stop_emission(&self) { self.stopped.set(true); }
}

struct WindowAction {
    object: OwnedWidget,
    response: ResponseId,
    _activation: Option<WidgetActivationConnection>,
}

/// Position of a dialog's footer buttons as a group.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DialogButtonAlignment {
    Left,
    #[default]
    Center,
    Right,
}

/// Optional artwork next to the dialog content, independent of the message type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialogIcon {
    Info,
    Question,
    Warning,
    Error,
}

impl DialogIcon {
    fn image(self) -> Result<OwnedWidget, ToolkitError> {
        let svg: &[u8] = match self {
            Self::Info => include_bytes!("../icons/ocaso/svg/dialog-information.svg"),
            Self::Question => include_bytes!("../icons/ocaso/svg/dialog-question.svg"),
            Self::Warning => include_bytes!("../icons/ocaso/svg/dialog-warning.svg"),
            Self::Error => include_bytes!("../icons/ocaso/svg/edit-delete-permanent.svg"),
        };
        let pixels = crate::svg::SvgDocument::parse(svg).map_err(win_err)?
            .render(96, 96, None).map_err(win_err)?;
        let image = Image::new_from_scaled_pixels(Arc::new(pixels), crate::geometry::PixelDimensions::new(48, 48)?)?;
        image.widget().set_visible(true)?;
        Ok(OwnedWidget::new(image))
    }
}

#[doc(hidden)]
pub struct DialogWindowInner {
    window: Window,
    model: Dialog,
    body: WidgetBox,
    content_row: WidgetBox,
    image: RefCell<Option<(OwnedWidget, WidgetBoxChildId)>>,
    content: WidgetBox,
    button_box: ButtonBox,
    actions: WidgetBox,
    header: Option<HeaderBar>,
    header_size_group: Option<SizeGroup>,
    items: RefCell<Vec<Rc<WindowAction>>>,
    close: Signal<DialogCloseRequest>,
    close_after: Signal<DialogCloseRequest>,
    destroy_handler: Cell<Option<HandlerId>>,
    delete_handler: Cell<Option<HandlerId>>,
    default_handler: Cell<Option<HandlerId>>,
    key_controller: RefCell<Option<EventController>>,
    response_guards: Signal<(DialogWindow, ResponseId), Option<()>>,
    response: Signal<(DialogWindow, ResponseId)>,
    error: RefCell<Option<ToolkitError>>,
}

impl Drop for DialogWindowInner {
    fn drop(&mut self) {
        let w = self.window.widget();
        if let Some(h) = self.destroy_handler.take() { w.disconnect_changed(h); }
        if let Some(h) = self.delete_handler.take() { w.disconnect_event(h); }
        if let Some(h) = self.default_handler.take() { self.window.disconnect_changed(h); }
        if let Some(c) = self.key_controller.get_mut().take() { let _ = c.detach(); }
        self.items.get_mut().clear();
        self.model.destroy();
        w.destroy();
    }
}

#[derive(Clone)]
pub struct DialogWindow(Rc<DialogWindowInner>);

crate::impl_rc_handle!(DialogWindow => DialogWindowInner);
pub(crate) type WeakDialogWindow = crate::handle::WeakHandle<DialogWindow>;

struct RunState {
    active: Cell<bool>,
    response: Cell<ResponseId>,
    hidden: Cell<bool>,
    modal_attempted: Cell<bool>,
    phase: RefCell<Option<Rc<Cell<bool>>>>,
}

impl RunState {
    fn end(&self) {
        self.active.set(false);
        if let Some(p) = self.phase.borrow().as_ref() { p.set(false); }
    }
}

struct RunObservers {
    dialog: DialogWindow,
    response: Option<HandlerId>,
    delete: Option<HandlerId>,
    base: Option<HandlerId>,
    mapping: Option<HandlerId>,
    unmap: Option<HandlerId>,
}

impl Drop for RunObservers {
    fn drop(&mut self) {
        let w = self.dialog.window().widget();
        if let Some(h) = self.response { self.dialog.disconnect(h); }
        if let Some(h) = self.delete { w.disconnect_event(h); }
        if let Some(h) = self.base { w.disconnect_changed(h); }
        if let Some(h) = self.mapping { w.disconnect_mapping_changed(h); }
        if let Some(h) = self.unmap { w.disconnect_native_lifecycle(WidgetNativeLifecycleKind::Unmap, h); }
    }
}

fn drive<T: 'static>(
    nested: &NestedMainLoop,
    run: Option<&RunState>,
    future: impl Future<Output = Result<T, ToolkitError>> + 'static,
) -> Result<Option<T>, ToolkitError> {
    if run.is_some_and(|r| !r.active.get()) { return Ok(None); }
    let mut task = nested.spawn_future(future);
    if let Some(r) = run { r.phase.replace(Some(task.active())); }
    let res = task.wait();
    if let Some(r) = run { r.phase.take(); }
    match res {
        Ok(v) => v.map(Some),
        Err(ref e) if e.has_tag("nested future: interrupted") => Ok(None),
        Err(e) => Err(win_err(e)),
    }
}

impl WidgetObject for DialogWindow {
    fn widget_state(&self) -> WidgetState { self.window().widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        WidgetObject::show_all_children(&self.0.window)
    }
}

impl DialogWindow {
    pub fn downgrade(&self) -> WeakDialogWindow { crate::handle::RcHandle::downgrade(self) }
    pub fn window(&self) -> Window { self.0.window.clone() }
    pub fn model(&self) -> Dialog { self.0.model.clone() }
    pub fn get_action_area(&self) -> WidgetBox { self.0.actions.clone() }
    pub fn get_action_button_box(&self) -> ButtonBox { self.0.button_box.clone() }
    /// Align the footer without changing response order or header bar actions.
    pub fn set_button_alignment(&self, alignment: DialogButtonAlignment) -> Result<(), ToolkitError> {
        let rtl = self.0.actions.widget().direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft;
        use DialogButtonAlignment::{Center, Left, Right};
        self.0.button_box.set_layout(match (alignment, rtl) {
            (Center, _) => ButtonBoxStyle::Center,
            (Left, false) | (Right, true) => ButtonBoxStyle::Start,
            (Right, false) | (Left, true) => ButtonBoxStyle::End,
        })
    }

    /// Set a built-in icon, or remove the icon and its spacing with `None`.
    pub fn set_icon(&self, icon: Option<DialogIcon>) -> Result<(), ToolkitError> {
        self.set_image(icon.map(DialogIcon::image).transpose()?)
    }

    pub fn get_image(&self) -> Option<OwnedWidget> {
        if self.0.window.widget().is_destroyed() { return None; }
        self.0.image.borrow().as_ref().map(|(image, _)| image.clone())
    }

    /// Install a custom widget in the icon slot. The dialog owns the widget
    /// and destroys it when it is replaced or removed.
    pub fn set_image(&self, image: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        let row = &self.0.content_row;
        row.widget().ensure_live()?;
        let next = if let Some(img) = image {
            let w = img.widget_state();
            if self.get_image().is_some_and(|old| old.widget_state().shares_state_with(&w)) {
                return Ok(());
            }
            let id = row.pack_start(img.clone(), false, false, 0).map_err(win_err)?;
            w.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
            w.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
            row.reorder_child(id, 0).map_err(win_err)?;
            Some((img, id))
        } else { None };
        let old = self.0.image.replace(next);
        if let Some((img, id)) = old {
            row.remove(id).map_err(win_err)?;
            img.widget_state().destroy();
        }
        Ok(())
    }

    pub fn get_vbox(&self) -> WidgetBox { self.0.body.clone() }
    pub fn get_content_area(&self) -> WidgetBox { self.0.content.clone() }
    pub fn get_header_bar(&self) -> Option<HeaderBar> { self.0.header.clone() }
    pub fn use_header_bar(&self) -> bool { self.0.header.is_some() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }

    pub fn new(title: Option<&str>, use_header_bar: bool) -> Result<Self, ToolkitError> {
        Self::with_window(title, use_header_bar, Window::new())
    }

    pub fn with_environment(title: Option<&str>, use_header_bar: bool, env: &WindowEnvironment) -> Result<Self, ToolkitError> {
        Self::with_window(title, use_header_bar, Window::with_environment(env).map_err(win_err)?)
    }

    pub fn with_settings(title: Option<&str>, use_header_bar: Option<bool>, settings: &Settings) -> Result<Self, ToolkitError> {
        Self::with_preferences(title, use_header_bar, None, Some(settings))
    }

    pub fn with_preferences(
        title: Option<&str>,
        use_header_bar: Option<bool>,
        env: Option<&WindowEnvironment>,
        settings: Option<&Settings>,
    ) -> Result<Self, ToolkitError> {
        let window = match env {
            Some(e) => Window::with_environment(e).map_err(win_err)?,
            None => Window::new(),
        };
        if let Some(s) = settings { window.widget().set_settings(Some(s.clone()))?; }
        let header = match use_header_bar { Some(h) => h, None => header_pref(&window.widget())? };
        Self::with_window(title, header, window)
    }

    pub fn new_with_buttons(title: Option<&str>, use_header_bar: bool, buttons: &[(&str, ResponseId)]) -> Result<Self, ToolkitError> {
        let dialog = Self::new(title, use_header_bar)?;
        dialog.add_buttons(buttons)?;
        Ok(dialog)
    }

    fn with_window(title: Option<&str>, use_header_bar: bool, window: Window) -> Result<Self, ToolkitError> {
        window.widget().set_constructed_type("GtkDialog", "window");
        window.set_title(title).map_err(win_err)?;
        // Both action placements share Window's title, controls and final corner clip.
        let chrome = window.install_base_header_bar(title, true)?;
        let body = WidgetBox::new(BoxOrientation::Vertical, 18);
        body.widget().set_margins(WidgetMargins { left: 20, right: 20, top: 18, bottom: 18 });
        let content_row = WidgetBox::new(BoxOrientation::Horizontal, 16);
        let content = WidgetBox::new(BoxOrientation::Vertical, 0);
        let button_box = ButtonBox::horizontal();
        button_box.set_layout(ButtonBoxStyle::Center)?;
        let actions = button_box.body();
        actions.set_spacing(10);
        body.pack_start(OwnedWidget::new(content_row.clone()), true, true, 0).map_err(win_err)?;
        content_row.pack_start(OwnedWidget::new(content.clone()), true, true, 0).map_err(win_err)?;
        body.pack_end(OwnedWidget::new(button_box.clone()), false, true, 0).map_err(win_err)?;
        for w in [body.widget(), content_row.widget(), content.widget(), actions.widget()] { w.set_visible(true)?; }
        actions.widget().set_no_show_all(use_header_bar)?;
        actions.widget().set_visible(!use_header_bar)?;
        window.set_child(Some(&OwnedWidget::new(body.clone()))).map_err(win_err)?;
        window.set_dialog_action_area(&actions.widget());
        let (header, header_size_group) = if use_header_bar {
            let g = SizeGroupRegistry::new().create_group(SizeGroupMode::Horizontal).map_err(win_err)?;
            (Some(chrome), Some(g))
        } else {
            (None, None)
        };
        let owner = Self(Rc::new(DialogWindowInner {
            window, model: Dialog::new(), body, content_row, image: RefCell::new(None), content, button_box, actions,
            header, header_size_group, items: RefCell::new(Vec::new()),
            close: Signal::new(), close_after: Signal::new(),
            destroy_handler: Cell::new(None), delete_handler: Cell::new(None),
            default_handler: Cell::new(None), key_controller: RefCell::new(None),
            response_guards: Signal::new(), response: Signal::new(), error: RefCell::new(None),
        }));
        let weak = Rc::downgrade(&owner.0);
        let dh = owner.window().widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(inner)) = (c, weak.upgrade()) {
                inner.model.destroy();
                inner.response.disconnect_all();
                inner.close.disconnect_all();
                inner.close_after.disconnect_all();
            }
        })?;
        owner.0.destroy_handler.set(Some(dh));
        if use_header_bar {
            let weak = Rc::downgrade(&owner.0);
            let h = owner.window().connect_changed(move |c| {
                if c.kind == WindowChangeKind::DefaultButton {
                    if let Some(inner) = weak.upgrade() {
                        let d = DialogWindow(inner);
                        d.record(d.update_suggested_actions());
                    }
                }
            });
            owner.0.default_handler.set(Some(h));
        }
        let weak = Rc::downgrade(&owner.0);
        let del = owner.window().widget().connect_specific_event(WidgetEventKind::Delete, move |_| {
            let Some(inner) = weak.upgrade() else { return false };
            let d = DialogWindow(inner);
            let res = d.response(ResponseId::DELETE_EVENT);
            let failed = res.is_err();
            d.record(res);
            failed
        })?;
        owner.0.delete_handler.set(Some(del));
        let ctrl = EventController::with_class(&owner.window().widget(), Rc::new(DialogCloseKeys(Rc::downgrade(&owner.0))))
            .map_err(win_err)?;
        owner.0.key_controller.replace(Some(ctrl.clone()));
        ctrl.set_event_mask(GdkEventMask::KEY_PRESS);
        ctrl.set_propagation_phase(PropagationPhase::Bubble).map_err(win_err)?;
        ctrl.run_as_class_handler(ClassHandlerSlot::AfterChainUp);
        Ok(owner)
    }

    fn record(&self, result: Result<(), ToolkitError>) {
        if let Err(err) = result { self.0.error.replace(Some(err)); }
    }

    fn action_parent(&self) -> WidgetState {
        self.0.header.as_ref().map_or_else(|| self.0.actions.widget(), HeaderBar::widget)
    }

    fn admitted_items(&self) -> Vec<Rc<WindowAction>> {
        let parent = self.action_parent();
        self.0.items.borrow().iter().filter(|i| {
            let w = i.object.widget_state();
            !w.is_destroyed() && w.container_parent().is_some_and(|c| c.shares_state_with(&parent))
        }).cloned().collect()
    }

    pub fn add_action_widget(&self, object: OwnedWidget, response: ResponseId) -> Result<(), ToolkitError> {
        let admitted = self.admitted_items();
        *self.0.items.borrow_mut() = admitted;
        let widget = object.widget_state();
        if widget.has_container_parent() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
        }
        let (weak, target) = (Rc::downgrade(&self.0), widget.downgrade());
        let act = object.connect_action_activation(Rc::new(move || {
            let (Some(inner), Some(t)) = (weak.upgrade(), target.upgrade()) else { return };
            let d = DialogWindow(inner);
            if let Some(r) = d.get_response_for_widget(&t) { d.record(d.response(r)); }
        })).map_err(win_err)?;
        widget.set_alignment(
            WidgetLayoutAxis::Vertical,
            if self.use_header_bar() { WidgetAlignment::Center } else { WidgetAlignment::Baseline },
        );
        self.0.items.borrow_mut().push(Rc::new(WindowAction { object: object.clone(), response, _activation: act }));
        if let (Some(header), Some(group)) = (&self.0.header, &self.0.header_size_group) {
            let child = header.pack_end(&object).map_err(win_err)?;
            group.add_widget(&widget).map_err(win_err)?;
            self.position_header_action(header, child, response)?;
        } else {
            let child = self.0.actions.pack_start(object, false, true, 0).map_err(win_err)?;
            if response == ResponseId::HELP {
                self.0.button_box.set_child_secondary(child, true).map_err(win_err)?;
            }
            self.order_action_area()?;
        }
        Ok(())
    }

    fn position_header_action(&self, header: &HeaderBar, child: HeaderBarChildId, response: ResponseId) -> Result<(), ToolkitError> {
        if response == ResponseId::HELP {
            header.set_child_pack(child, HeaderBarPack::Start).map_err(win_err)?;
        } else if response == ResponseId::CANCEL {
            header.set_child_pack(child, HeaderBarPack::End).map_err(win_err)?;
            header.reorder_child(child, 0).map_err(win_err)?;
        }
        if matches!(response, ResponseId::CANCEL | ResponseId::CLOSE) {
            header.set_show_close_button(false);
        }
        self.update_suggested_actions()
    }

    fn order_action_area(&self) -> Result<(), ToolkitError> {
        let items = self.admitted_items();
        place_cancel_last(&self.0.actions, |w| {
            items.iter().any(|i| i.response == ResponseId::CANCEL && i.object.widget_state().shares_state_with(w))
        }).map_err(win_err)
    }

    pub fn add_button(&self, label: &str, response: ResponseId) -> Result<Button, ToolkitError> {
        check_text(Some(label))?;
        let button = Button::new_with_mnemonic(label);
        if !self.use_header_bar() { button.widget().set_size_request(104, 36); }
        button.widget().set_can_default(true)?;
        button.widget().show()?;
        self.add_action_widget(OwnedWidget::new(button.clone()), response)?;
        Ok(button)
    }

    pub fn add_buttons(&self, buttons: &[(&str, ResponseId)]) -> Result<Vec<Button>, ToolkitError> {
        buttons.iter().map(|(l, r)| self.add_button(l, *r)).collect()
    }

    pub fn set_alternative_button_order(&self, responses: &[ResponseId]) -> Result<(), ToolkitError> {
        if self.use_header_bar() || !self.alternative_button_order()? { return Ok(()); }
        let end = responses.iter().position(|r| *r == ResponseId::NONE).unwrap_or(responses.len());
        for (pos, resp) in responses[..end].iter().copied().enumerate() {
            let widgets: Vec<WidgetState> = self.admitted_items().iter()
                .filter(|i| i.response == resp).map(|i| i.object.widget_state()).collect();
            let snap = self.0.actions.snapshot();
            let is_c = |c: &crate::widget_box::WidgetBoxChildSnapshot| Some(c.id) == snap.center;
            let ordered = snap.children.iter().filter(|c| !is_c(c) && c.packing.pack == WidgetBoxPack::Start)
                .chain(snap.children.iter().rev().filter(|c| !is_c(c) && c.packing.pack == WidgetBoxPack::End))
                .chain(snap.children.iter().filter(|c| is_c(c)));
            if let Some(child) = ordered.into_iter().find(|c| widgets.iter().any(|w| c.widget.shares_state_with(w))).map(|c| c.id) {
                self.0.actions.reorder_child(child, pos as i32).map_err(win_err)?;
            }
        }
        self.order_action_area()
    }

    fn alternative_button_order(&self) -> Result<bool, ToolkitError> {
        let w = self.0.window.widget();
        if let Some(s) = w.bound_settings()? { return Ok(settings_alternative_button_order(&s)); }
        let screen = w.bound_native_screen().map_err(win_err)?.or_else(|| self.0.window.environment().default_screen());
        Ok(alternative_dialog_button_order(screen.as_ref()))
    }

    fn update_suggested_actions(&self) -> Result<(), ToolkitError> {
        let Some(header) = &self.0.header else { return Ok(()) };
        let parent = header.widget();
        for child in &header.snapshot().children {
            let w = &child.body.widget;
            if w.is_destroyed() || !w.container_parent().is_some_and(|c| c.shares_state_with(&parent)) { continue; }
            let ctx = w.get_style_context().map_err(win_err)?;
            if w.has_default() || ctx.has_class("default") {
                ctx.add_class("suggested-action").map_err(win_err)?;
            } else {
                ctx.remove_class("suggested-action");
            }
        }
        Ok(())
    }

    pub fn get_response_for_widget(&self, widget: &WidgetState) -> Option<ResponseId> {
        self.admitted_items().iter().find(|i| i.object.widget_state().shares_state_with(widget)).map(|i| i.response)
    }

    pub fn get_widget_for_response(&self, response: ResponseId) -> Option<OwnedWidget> {
        let items = self.admitted_items();
        if self.0.header.is_none() {
            return self.0.actions.snapshot().children.iter().find_map(|c| {
                items.iter().find(|i| i.response == response && i.object.widget_state().shares_state_with(&c.widget))
                    .map(|i| i.object.clone())
            });
        }
        items.iter().find(|i| i.response == response).map(|i| i.object.clone())
    }

    pub fn set_response_sensitive(&self, response: ResponseId, sensitive: bool) -> Result<(), ToolkitError> {
        for item in self.admitted_items() {
            if item.response == response { item.object.widget_state().set_sensitive(sensitive)?; }
        }
        Ok(())
    }

    pub fn set_default_response(&self, response: ResponseId) -> Result<(), ToolkitError> {
        if let Some(obj) = self.get_widget_for_response(response) {
            self.0.window.set_default_widget(Some(&obj)).map_err(win_err)?;
        }
        self.update_suggested_actions()
    }

    pub fn response(&self, response: ResponseId) -> Result<(), ToolkitError> {
        self.response_inner(response, None)
    }

    pub(crate) fn response_if_revision(&self, response: ResponseId, req: DialogResponseRevision) -> Result<(), ToolkitError> {
        self.response_inner(response, Some(req))
    }

    fn response_inner(&self, response: ResponseId, req: Option<DialogResponseRevision>) -> Result<(), ToolkitError> {
        let cur = self.0.model.response_revision();
        if req.is_some_and(|r| r != cur) { return Err(dlg_err(ErrorKind::Stale, "dialog: stale request")); }
        let event = (self.clone(), response);
        if self.0.response_guards.emit_first_some(&event).is_some() { return Ok(()); }
        if self.window().widget().is_destroyed() { return Err(dlg_err(ErrorKind::Stale, "dialog window: stale")); }
        self.0.model.respond_inner(response, Some(cur))?;
        self.0.response.emit(&event);
        Ok(())
    }

    pub fn close(&self) -> Result<(), ToolkitError> {
        let (ordinary, after) = (self.0.close.snapshot_ids(), self.0.close_after.snapshot_ids());
        let req = DialogCloseRequest { dialog: self.clone(), stopped: Cell::new(false) };
        let stopped = || req.stopped.get() || self.window().widget().is_destroyed();
        self.0.close.emit_in(&req, &ordinary, |_, ()| false, stopped);
        if !stopped() { self.close_default()?; }
        if !stopped() { self.0.close_after.emit_in(&req, &after, |_, ()| false, stopped); }
        Ok(())
    }

    pub(crate) fn close_default(&self) -> Result<(), ToolkitError> {
        self.window().close_attached().map(drop).map_err(win_err)
    }

    fn check_run_native(&self, native: &WindowNative) -> Result<(), ToolkitError> {
        let win = self.window();
        win.widget().ensure_live()?;
        let exp = native.native_window();
        if native.owner().owner_id() != win.owner_id() || exp.is_destroyed()
            || win.widget().get_window().is_none_or(|c| c.native_window() != exp.native_window() || c.get_display() != exp.get_display())
        {
            return Err(dlg_err(ErrorKind::Stale, "dialog window: stale"));
        }
        Ok(())
    }

    fn install_run_observers(&self, state: &Rc<RunState>) -> Result<RunObservers, ToolkitError> {
        let w = self.window().widget();
        let (r1, r2, r3, r4, r5) = (state.clone(), state.clone(), state.clone(), state.clone(), state.clone());
        Ok(RunObservers {
            dialog: self.clone(),
            response: Some(self.connect_response(move |(_, v)| { r1.response.set(*v); r1.end(); })),
            delete: Some(w.connect_specific_event(WidgetEventKind::Delete, move |_| { r2.end(); true })?),
            base: Some(w.connect_changed(move |c| match c {
                WidgetChange::Destroyed => r3.end(),
                WidgetChange::Visible(v) if !v.current => { r3.hidden.set(true); r3.end(); }
                _ => {}
            })?),
            mapping: Some(w.connect_mapping_changed(move |c| { if !c.current { r4.end(); } })?),
            unmap: Some(w.connect_native_lifecycle(WidgetNativeLifecycleKind::Unmap, false, move |_| r5.end())?),
        })
    }

    pub fn run(&self, native: &WindowNative, events: &EventRuntime, main_loop: &MainLoop) -> Result<ResponseId, ToolkitError> {
        self.check_run_native(native)?;
        if !main_loop.context().shares_context(&events.context()) {
            return Err(dlg_err(ErrorKind::InvalidArgument, "dialog window: invalid value"));
        }
        let nested = main_loop.enter_nested().map_err(win_err)?;
        let state = Rc::new(RunState {
            active: Cell::new(true), response: Cell::new(ResponseId::NONE),
            hidden: Cell::new(false), modal_attempted: Cell::new(false), phase: RefCell::new(None),
        });
        let result = self.run_phases(native, events, &nested, &state).and_then(|()| {
            if self.window().widget().is_destroyed() { return Ok(()); }
            let obs = self.install_run_observers(&state)?;
            let looped = nested.run_while(&state.active).map_err(win_err);
            drop(obs);
            looped
        });
        let w = self.window().widget();
        let mut cleanup = Ok(None);
        if !w.is_destroyed() && state.hidden.get() && !w.is_visible() && w.get_mapped() {
            let wc = w.clone();
            cleanup = drive(&nested, None, async move { wc.unmap().await.map(drop).map_err(win_err) });
        }
        if !w.is_destroyed() && state.modal_attempted.get() {
            let a = native.clone();
            cleanup = cleanup.and(drive(&nested, None, async move { a.set_modal(false).await.map_err(win_err) }));
        }
        result?;
        cleanup?;
        Ok(state.response.get())
    }

    fn run_phases(&self, native: &WindowNative, events: &EventRuntime, nested: &NestedMainLoop, state: &Rc<RunState>) -> Result<(), ToolkitError> {
        let a = native.clone();
        let Some(modal_before) = drive(nested, Some(state), async move { a.get_modal().await.map_err(win_err) })? else { return Ok(()); };
        self.check_run_native(native)?;
        self.window().widget().realize().map_err(win_err)?;
        let (owner, src, rt) = (self.window(), native.native_window(), events.clone());
        let reg = drive(nested, Some(state), async move {
            let id = GdkDeviceWindow::new(&src.get_display(), u64::from(src.native_window().id())).map_err(win_err)?;
            match rt.event_coordinates().window_widget(&id) {
                Some(w) if w.shares_state_with(&owner.widget()) => {
                    owner.set_decoration_runtime(&rt).map_err(win_err)?;
                    Ok(())
                }
                Some(_) => Err(dlg_err(ErrorKind::Stale, "dialog window: stale")),
                None => rt.register_native_window(&src, &owner.widget()).await.map_err(win_err),
            }
        })?;
        if reg.is_none() || !state.active.get() { return Ok(()); }
        self.check_run_native(native)?;
        if !modal_before {
            let (a, att) = (native.clone(), state.clone());
            let w = drive(nested, Some(state), async move { att.modal_attempted.set(true); a.set_modal(true).await.map_err(win_err) })?;
            if w.is_none() || !state.active.get() { return Ok(()); }
            self.check_run_native(native)?;
        }
        if !self.window().widget().is_visible() {
            self.window().widget().show()?;
            if !state.active.get() { return Ok(()); }
            self.check_run_native(native)?;
            let w = self.window().widget();
            let m = drive(nested, Some(state), async move { w.map().await.map(drop).map_err(win_err) })?;
            if m.is_none() || !state.active.get() { return Ok(()); }
            self.check_run_native(native)?;
        }
        let w = self.window().widget();
        if w.get_mapped() && w.is_effectively_sensitive() && !self.window().get_group().has_grab(&w) {
            return Err(win_err("modal input grab was not established"));
        }
        Ok(())
    }

    pub fn run_default(&self) -> Result<ResponseId, ToolkitError> {
        let win = self.window();
        let svc = win.environment().native_services().ok_or_else(|| dlg_err(ErrorKind::InvalidArgument, "dialog window: invalid value"))?;
        win.widget().realize().map_err(win_err)?;
        let native = win.native_adapter().ok_or_else(|| dlg_err(ErrorKind::Stale, "dialog window: stale"))?;
        self.run(&native, &svc.events, &MainLoop::new(svc.events.context()))
    }

    pub(crate) fn response_async(&self, modal: bool) -> Result<ResponseFuture, ToolkitError> {
        self.0.model.response_async(modal)
    }

    pub(crate) fn connect_response_guard(&self, cb: impl Fn(&(DialogWindow, ResponseId)) -> bool + 'static) -> HandlerId {
        self.0.response_guards.connect(move |req| cb(req).then_some(()))
    }

    crate::signal_methods! {
        pub connect connect_response(&(DialogWindow, ResponseId)) => [0.response];
    }

    pub fn connect_close(&self, cb: impl Fn(&DialogWindow) + 'static) -> HandlerId {
        self.0.close.connect(move |req| cb(&req.dialog))
    }

    pub fn connect_close_phase(&self, after: bool, cb: impl Fn(&DialogCloseRequest) + 'static) -> HandlerId {
        if after { self.0.close_after.connect(cb) } else { self.0.close.connect(cb) }
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.response_guards.disconnect(handler) || self.0.response.disconnect(handler)
            || self.0.close.disconnect(handler) || self.0.close_after.disconnect(handler)
    }
}

struct DialogCloseKeys(Weak<DialogWindowInner>);

impl EventControllerClass for DialogCloseKeys {
    fn handle_event(&self, _: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        if event.get_event_type() != GdkEventType::KeyPress
            || event.get_keyval() != Some(crate::keysym::keyval_from_name("Escape"))
        {
            return Ok(false);
        }
        let mods = event.get_state().unwrap_or(0)
            & crate::accelerator::ACCEL_MODIFIER_MASK
            & !(crate::accelerator::ACCEL_LOCK | crate::accelerator::ACCEL_MOD2);
        if mods != 0 { return Ok(false); }
        let Some(inner) = self.0.upgrade() else { return Ok(false) };
        let d = DialogWindow(inner);
        d.record(d.close());
        Ok(true)
    }
}

pub trait NativeDialogClass {
    fn show(&self, dialog: &NativeDialog) -> Result<(), ToolkitError> { dialog.window().widget().set_visible(true) }
    fn hide(&self, dialog: &NativeDialog) -> Result<(), ToolkitError> { dialog.window().widget().set_visible(false) }
    fn response(&self, _dialog: &NativeDialog, _response: ResponseId) -> Result<(), ToolkitError> { Ok(()) }
}

struct DefaultNativeDialogClass;
impl NativeDialogClass for DefaultNativeDialogClass {}

#[derive(Clone)]
pub enum NativeDialogValue {
    Text(Option<String>),
    Bool(bool),
    Window(Option<Window>),
}

struct NativeDialogRun { active: Cell<bool>, response: Cell<ResponseId> }

struct NativeInner {
    window: Window,
    model: Dialog,
    class: Rc<dyn NativeDialogClass>,
    visible: Cell<bool>,
    modal: Cell<bool>,
    modal_grab: RefCell<Option<(WindowGroup, OwnerId)>>,
    error: RefCell<Option<ToolkitError>>,
    destroyed: Cell<bool>,
    run: RefCell<Option<Rc<NativeDialogRun>>>,
    base_hook: Cell<Option<HandlerId>>,
    response: Signal<(NativeDialog, ResponseId)>,
    notify: Signal<&'static str>,
}

impl Drop for NativeInner {
    fn drop(&mut self) {
        if let Some(h) = self.base_hook.take() { self.window.widget().disconnect_changed(h); }
        if let Some((g, tok)) = self.modal_grab.get_mut().take() { g.remove_owned_grab(tok); }
        self.model.destroy();
    }
}

#[derive(Clone)]
pub struct NativeDialog(Rc<NativeInner>);

impl NativeDialog {
    pub fn new(window: Window) -> Self { Self::with_class(window, Rc::new(DefaultNativeDialogClass)) }

    pub fn with_class(window: Window, class: Rc<dyn NativeDialogClass>) -> Self {
        let dialog = Self(Rc::new(NativeInner {
            window, model: Dialog::new(), class, visible: Cell::new(false), modal: Cell::new(false),
            modal_grab: RefCell::new(None), error: RefCell::new(None), destroyed: Cell::new(false),
            run: RefCell::new(None), base_hook: Cell::new(None), response: Signal::new(), notify: Signal::new(),
        }));
        let weak = Rc::downgrade(&dialog.0);
        match dialog.window().widget().connect_changed(move |change| {
            let Some(owner) = weak.upgrade() else { return };
            let d = NativeDialog(owner);
            match change {
                WidgetChange::Destroyed => {
                    d.end_run();
                    d.0.destroyed.set(true);
                    d.0.visible.set(false);
                    d.retire_modal_grab();
                    d.0.model.destroy();
                }
                WidgetChange::Visible(_) => {
                    if let Err(err) = d.synchronize_modal_grab() { d.0.error.replace(Some(err)); }
                }
                _ => {}
            }
        }) {
            Ok(h) => dialog.0.base_hook.set(Some(h)),
            Err(_) => { dialog.0.destroyed.set(true); dialog.0.model.destroy(); }
        }
        dialog
    }

    pub fn window(&self) -> Window { self.0.window.clone() }
    pub fn get_title(&self) -> Option<Arc<str>> { self.window().title() }
    pub fn get_modal(&self) -> bool { self.0.modal.get() }
    pub fn get_visible(&self) -> bool { self.0.visible.get() }
    pub fn get_transient_for(&self) -> Option<Window> { self.window().transient_for() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }
    pub fn show(&self) -> Result<(), ToolkitError> { self.set_visible(true) }
    pub fn hide(&self) -> Result<(), ToolkitError> { self.set_visible(false) }

    fn end_run(&self) { if let Some(s) = self.0.run.borrow().as_ref() { s.active.set(false); } }
    fn live(&self) -> Result<(), ToolkitError> {
        if self.0.destroyed.get() { Err(dlg_err(ErrorKind::Destroyed, "dialog: destroyed")) } else { Ok(()) }
    }
    fn retire_modal_grab(&self) {
        if let Some((g, tok)) = self.0.modal_grab.borrow_mut().take() { g.remove_owned_grab(tok); }
    }
    fn wants_modal_grab(&self) -> bool {
        let w = self.window().widget();
        self.0.modal.get() && self.0.visible.get() && !self.0.destroyed.get() && w.is_visible() && !w.is_destroyed()
    }

    pub fn set_title(&self, title: Option<&str>) -> Result<(), ToolkitError> {
        self.live()?;
        self.window().set_title(title).map_err(win_err)?;
        self.0.notify.emit(&"title");
        Ok(())
    }

    pub fn set_modal(&self, modal: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.modal.replace(modal) == modal { return Ok(()); }
        self.synchronize_modal_grab()?;
        self.0.notify.emit(&"modal");
        Ok(())
    }

    pub fn synchronize_modal_grab(&self) -> Result<(), ToolkitError> {
        if !self.wants_modal_grab() { self.retire_modal_grab(); return Ok(()); }
        let group = self.window().get_group();
        if self.0.modal_grab.borrow().as_ref().is_some_and(|(g, t)| g.same_group(&group) && g.has_owned_grab(*t)) {
            return Ok(());
        }
        self.retire_modal_grab();
        let Some(tok) = group.add_owned_grab(&OwnedWidget::new(self.window()))
            .map_err(|e| ToolkitError::message(ErrorDomain::Dialog, ErrorKind::InvalidArgument, format!("dialog window: group: {e:?}")))?
        else { return Ok(()); };
        if !self.wants_modal_grab() || self.0.modal_grab.borrow().is_some() {
            group.remove_owned_grab(tok);
        } else {
            *self.0.modal_grab.borrow_mut() = Some((group, tok));
        }
        Ok(())
    }

    pub fn get_property(&self, name: &str) -> Result<NativeDialogValue, ToolkitError> {
        match name {
            "title" => Ok(NativeDialogValue::Text(self.get_title().map(|t| t.to_string()))),
            "modal" => Ok(NativeDialogValue::Bool(self.get_modal())),
            "visible" => Ok(NativeDialogValue::Bool(self.get_visible())),
            "transient-for" => Ok(NativeDialogValue::Window(self.get_transient_for())),
            _ => Err(dlg_err(ErrorKind::InvalidArgument, "dialog window: invalid value")),
        }
    }

    pub fn set_property(&self, name: &str, value: NativeDialogValue) -> Result<(), ToolkitError> {
        match (name, value) {
            ("title", NativeDialogValue::Text(t)) => self.set_title(t.as_deref()),
            ("modal", NativeDialogValue::Bool(m)) => self.set_modal(m),
            ("visible", NativeDialogValue::Bool(v)) => self.set_visible(v),
            ("transient-for", NativeDialogValue::Window(p)) => self.set_transient_for(p.as_ref()),
            _ => Err(dlg_err(ErrorKind::InvalidArgument, "dialog window: invalid value")),
        }
    }

    pub fn set_transient_for(&self, parent: Option<&Window>) -> Result<(), ToolkitError> {
        self.live()?;
        let same = match (self.get_transient_for(), parent) {
            (None, None) => true,
            (Some(c), Some(p)) => c.widget().shares_state_with(&p.widget()),
            _ => false,
        };
        if same { return Ok(()); }
        self.window().set_transient_for(parent).map_err(win_err)?;
        self.0.notify.emit(&"transient-for");
        Ok(())
    }

    fn set_visible(&self, visible: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.visible.replace(visible) == visible { return Ok(()); }
        let res = if visible { self.0.class.show(self) } else { self.0.class.hide(self) };
        if self.0.destroyed.get() { return res; }
        if let Err(err) = res {
            self.0.visible.set(!visible);
            self.retire_modal_grab();
            return Err(err);
        }
        if !visible { self.end_run(); }
        self.synchronize_modal_grab()?;
        self.0.notify.emit(&"visible");
        Ok(())
    }

    pub fn response(&self, response: ResponseId) -> Result<(), ToolkitError> {
        self.live()?;
        self.hide()?;
        self.0.model.respond(response)?;
        self.0.response.emit(&(self.clone(), response));
        self.0.class.response(self, response)
    }

    pub fn run(&self, main_loop: &MainLoop) -> Result<ResponseId, ToolkitError> {
        if self.0.destroyed.get() || self.window().widget().is_destroyed() {
            return Err(dlg_err(ErrorKind::Destroyed, "dialog: destroyed"));
        }
        if self.get_visible() || self.0.run.borrow().is_some() {
            return Err(dlg_err(ErrorKind::AlreadyAttached, "dialog: already pending"));
        }
        let nested = main_loop.enter_nested().map_err(win_err)?;
        let state = Rc::new(NativeDialogRun { active: Cell::new(true), response: Cell::new(ResponseId::NONE) });
        self.0.run.replace(Some(state.clone()));
        let restore_modal = !self.get_modal();
        let comp = state.clone();
        let h = self.connect_response(move |(_, r)| { comp.response.set(*r); comp.active.set(false); });
        let result = (|| {
            self.set_modal(true)?;
            if self.0.destroyed.get() { return Ok(ResponseId::NONE); }
            self.show()?;
            nested.run_while(&state.active).map_err(win_err)?;
            Ok(state.response.get())
        })();
        state.active.set(false);
        self.disconnect(h);
        let owned = self.0.run.borrow().as_ref().is_some_and(|c| Rc::ptr_eq(c, &state));
        if owned { self.0.run.take(); }
        let cleanup = if owned && restore_modal && !self.0.destroyed.get() { self.set_modal(false) } else { Ok(()) };
        match (result, cleanup) {
            (Ok(r), c) => c.map(|()| r),
            (Err(e), c) => { if let Err(ce) = c { self.0.error.replace(Some(ce)); } Err(e) }
        }
    }

    pub fn destroy(&self) -> Result<(), ToolkitError> {
        if self.0.destroyed.replace(true) { return Ok(()); }
        self.end_run();
        self.retire_modal_grab();
        self.0.response.disconnect_all();
        self.0.notify.disconnect_all();
        let vis = self.0.visible.replace(false);
        self.0.model.destroy();
        let res = if vis { self.0.class.hide(self) } else { Ok(()) };
        self.window().widget().destroy();
        res
    }

    crate::signal_methods! {
        pub connect connect_response(&(NativeDialog, ResponseId)) => [0.response];
    }
    pub fn connect_notify(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId { self.0.notify.connect(cb) }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.response.disconnect(handler) || self.0.notify.disconnect(handler)
    }
}

pub use crate::info_bar::InfoBarMessageType as MessageType;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageButtons { None, Ok, Close, Cancel, YesNo, OkCancel }

#[derive(Clone)]
pub enum MessageValue {
    Text(Option<String>),
    Bool(bool),
    Type(MessageType),
    Buttons(MessageButtons),
    Image(Option<OwnedWidget>),
    Area(WidgetBox),
}

struct MessageState {
    has_primary_markup: bool,
    has_secondary_text: bool,
    kind: MessageType,
}

struct MessageInner {
    dialog: DialogWindow,
    area: WidgetBox,
    primary: Label,
    secondary: Label,
    buttons: MessageButtons,
    state: RefCell<MessageState>,
}

#[derive(Clone)]
pub struct MessageDialog(Rc<MessageInner>);

impl WidgetObject for MessageDialog {
    fn widget_state(&self) -> WidgetState { self.0.dialog.window().widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        WidgetObject::show_all_children(&self.0.dialog)
    }
}

impl MessageDialog {
    /// A modal deletion prompt. Only an explicit Delete returns OK. The application
    /// owns the data and decides what to remove in its response handler.
    pub fn confirm_delete(parent: Option<&Window>, question: &str, explanation: &str) -> Result<Self, ToolkitError> {
        let msg = Self::with_flags(
            parent, DialogFlags { modal: true, destroy_with_parent: true, ..Default::default() },
            MessageType::Warning, MessageButtons::None, question,
        )?;
        msg.set_secondary_text(Some(explanation))?;
        let dialog = msg.dialog();
        let tr = TranslationContext::new();
        let translated = |s: &str| tr.translate(Some(GTK_COMPAT_TRANSLATION_DOMAIN), s).unwrap_or_else(|_| s.to_owned());
        dialog.add_button(&translated("_Delete"), ResponseId::OK)?;
        let cancel = dialog.add_button(&translated("_Cancel"), ResponseId::CANCEL)?;
        dialog.set_default_response(ResponseId::CANCEL)?;
        dialog.window().set_focus(Some(&OwnedWidget::new(cancel)))?;
        Ok(msg)
    }

    pub fn new(parent: Option<&Window>, kind: MessageType, buttons: MessageButtons, text: &str) -> Result<Self, ToolkitError> {
        Self::with_flags(parent, DialogFlags::default(), kind, buttons, text)
    }

    pub fn with_flags(
        parent: Option<&Window>,
        flags: DialogFlags,
        kind: MessageType,
        buttons: MessageButtons,
        text: &str,
    ) -> Result<Self, ToolkitError> {
        let dialog = Self::with_settings(parent, kind, buttons, text, None)?;
        let win = dialog.dialog().window();
        if flags.modal { win.set_modal(true).map_err(win_err)?; }
        if flags.destroy_with_parent { win.set_destroy_with_parent(true); }
        Ok(dialog)
    }

    pub fn with_settings(
        parent: Option<&Window>,
        kind: MessageType,
        buttons: MessageButtons,
        text: &str,
        settings: Option<&Settings>,
    ) -> Result<Self, ToolkitError> {
        check_text(Some(text))?;
        let settings = match settings {
            Some(s) => Some(s.clone()),
            None => parent.map(|p| p.widget().bound_settings()).transpose()?.flatten(),
        };
        let env = parent.map(Window::environment);
        let dialog = DialogWindow::with_preferences(None, Some(false), env.as_ref(), settings.as_ref())?;
        let win = dialog.window();
        win.widget().set_constructed_type("GtkMessageDialog", "messagedialog");
        win.set_resizable(false);
        win.request_initial_hints(Some(GdkWindowTypeHint::Dialog), Some(true));
        win.widget().get_style_context().map_err(win_err)?.add_class("message-dialog").map_err(win_err)?;
        win.set_transient_for(parent).map_err(win_err)?;
        let area = WidgetBox::new(BoxOrientation::Vertical, 8);
        area.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        let (primary, secondary) = (Label::new(text), Label::new(""));
        for l in [&primary, &secondary] {
            l.set_line_wrap(true)?;
            l.set_selectable(true)?;
            l.set_max_width_chars(60);
            l.set_xalign(0.0);
            l.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Start);
        }
        secondary.widget().set_no_show_all(true)?;
        area.pack_start(OwnedWidget::new(primary.clone()), false, true, 0).map_err(win_err)?;
        area.pack_start(OwnedWidget::new(secondary.clone()), false, true, 0).map_err(win_err)?;
        dialog.get_content_area().pack_start(OwnedWidget::new(area.clone()), true, true, 0).map_err(win_err)?;
        for w in [primary.widget().clone(), area.widget()] { w.set_visible(true)?; }
        let actions: &[(&str, ResponseId)] = match buttons {
            MessageButtons::None => &[],
            MessageButtons::Ok => &[("_OK", ResponseId::OK)],
            MessageButtons::Close => &[("_Close", ResponseId::CLOSE)],
            MessageButtons::Cancel => &[("_Cancel", ResponseId::CANCEL)],
            MessageButtons::YesNo => &[("_No", ResponseId::NO), ("_Yes", ResponseId::YES)],
            MessageButtons::OkCancel => &[("_Cancel", ResponseId::CANCEL), ("_OK", ResponseId::OK)],
        };
        let tr = TranslationContext::new();
        for (lbl, resp) in actions {
            let text = tr.translate(Some(GTK_COMPAT_TRANSLATION_DOMAIN), lbl).unwrap_or_else(|_| (*lbl).to_owned());
            dialog.add_button(&text, *resp)?;
        }
        match buttons {
            MessageButtons::YesNo => dialog.set_alternative_button_order(&[ResponseId::YES, ResponseId::NO])?,
            MessageButtons::OkCancel => dialog.set_alternative_button_order(&[ResponseId::OK, ResponseId::CANCEL])?,
            _ => {}
        }
        // An empty placeholder must never take up an icon column after show_all().
        let image = OwnedWidget::new(Image::new());
        image.widget_state().set_no_show_all(true)?;
        dialog.set_image(Some(image))?;
        let msg = Self(Rc::new(MessageInner {
            dialog, area, primary, secondary, buttons,
            state: RefCell::new(MessageState {
                has_primary_markup: false, has_secondary_text: false,
                kind: MessageType::Other,
            }),
        }));
        msg.set_message_type(kind)?;
        msg.setup_primary_label_font()?;
        Ok(msg)
    }

    pub fn dialog(&self) -> DialogWindow { self.0.dialog.clone() }
    pub fn get_message_area(&self) -> WidgetBox { self.0.area.clone() }
    pub fn get_image(&self) -> Option<OwnedWidget> {
        self.0.dialog.get_image()
    }
    fn is_destroyed(&self) -> bool { self.0.dialog.window().widget().is_destroyed() }
    fn live(&self) -> Result<(), ToolkitError> {
        if self.is_destroyed() { Err(dlg_err(ErrorKind::Stale, "dialog window: stale")) } else { Ok(()) }
    }

    fn setup_primary_label_font(&self) -> Result<(), ToolkitError> {
        let (markup, sec) = { let s = self.0.state.borrow(); (s.has_primary_markup, s.has_secondary_text) };
        if markup { return self.0.primary.set_attributes(None); }
        let mut style = TextTagStyle::default();
        style.set_property("weight", TextTagValue::I32(700)).map_err(win_err)?;
        if sec { style.set_property("scale", TextTagValue::F64(1.2)).map_err(win_err)?; }
        self.0.primary.set_attributes(Some(&LabelAttributes::new(&[LabelAttribute { start_byte: 0, end_byte: usize::MAX, style }])))
    }

    pub fn set_text(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        check_text(value)?;
        if self.0.primary.widget().is_destroyed() { return Err(dlg_err(ErrorKind::Stale, "dialog window: stale")); }
        if self.0.state.borrow().has_primary_markup { self.0.primary.set_markup(value.unwrap_or("")) }
        else { self.0.primary.set_text(value.unwrap_or("")) }
    }

    pub fn set_markup(&self, markup: &str) -> Result<(), ToolkitError> {
        check_text(Some(markup))?;
        self.live()?;
        self.0.state.borrow_mut().has_primary_markup = true;
        self.0.primary.set_markup(markup)
    }

    pub fn set_use_markup(&self, enabled: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.state.borrow().has_primary_markup != enabled {
            self.0.state.borrow_mut().has_primary_markup = enabled;
            self.0.primary.set_use_markup(enabled)?;
        }
        self.setup_primary_label_font()
    }

    pub fn format_secondary_text(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        check_text(value)?;
        self.live()?;
        self.0.state.borrow_mut().has_secondary_text = value.is_some();
        self.0.secondary.widget().set_visible(value.is_some())?;
        if let Some(t) = value { self.0.secondary.set_text(t)?; }
        self.setup_primary_label_font()
    }

    pub fn set_secondary_text(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        check_text(value)?;
        self.live()?;
        if self.0.secondary.use_markup() { self.0.secondary.set_markup(value.unwrap_or(""))?; }
        else { self.0.secondary.set_text(value.unwrap_or(""))?; }
        self.0.state.borrow_mut().has_secondary_text = value.is_some();
        self.0.secondary.widget().set_visible(value.is_some())?;
        self.setup_primary_label_font()
    }

    pub fn set_image(&self, image: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        self.0.dialog.set_image(image)?;
        self.0.state.borrow_mut().kind = MessageType::Other;
        Ok(())
    }

    /// Change the artwork without changing the title or message type.
    pub fn set_icon(&self, icon: Option<DialogIcon>) -> Result<(), ToolkitError> {
        self.0.dialog.set_icon(icon)
    }

    pub fn set_button_alignment(&self, alignment: DialogButtonAlignment) -> Result<(), ToolkitError> {
        self.0.dialog.set_button_alignment(alignment)
    }

    pub fn set_message_type(&self, kind: MessageType) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.state.borrow().kind == kind { return Ok(()); }
        self.0.state.borrow_mut().kind = kind;
        let name = match kind {
            MessageType::Info => Some("Information"),
            MessageType::Question => Some("Question"),
            MessageType::Warning => Some("Warning"),
            MessageType::Error => Some("Error"),
            MessageType::Other => None,
        };
        let win = self.0.dialog.window();
        if win.snapshot().title.is_none() { win.set_title(name)?; }
        if let Ok(acc) = win.widget().get_accessible() {
            acc.set_role(AccessibleRole(2));
            if let Some(n) = name { acc.set_name(Some(n)); }
        }
        Ok(())
    }

    pub fn set_property(&self, name: &str, value: MessageValue) -> Result<(), ToolkitError> {
        match (name, value) {
            ("message-type", MessageValue::Type(k)) => self.set_message_type(k),
            ("text", MessageValue::Text(v)) => self.set_text(v.as_deref()),
            ("secondary-text", MessageValue::Text(v)) => self.set_secondary_text(v.as_deref()),
            ("use-markup", MessageValue::Bool(e)) => self.set_use_markup(e),
            ("secondary-use-markup", MessageValue::Bool(e)) => { self.live()?; self.0.secondary.set_use_markup(e) }
            ("image", MessageValue::Image(i)) => self.set_image(i),
            _ => Err(dlg_err(ErrorKind::InvalidArgument, "dialog window: invalid value")),
        }
    }

    pub fn property(&self, name: &str) -> Option<MessageValue> {
        let s = self.0.state.borrow();
        Some(match name {
            "text" => MessageValue::Text((!self.0.primary.widget().is_destroyed()).then(|| self.0.primary.label())),
            "secondary-text" => MessageValue::Text(s.has_secondary_text.then(|| self.0.secondary.label())),
            "use-markup" => MessageValue::Bool(s.has_primary_markup),
            "secondary-use-markup" => MessageValue::Bool(s.has_secondary_text && self.0.secondary.use_markup()),
            "message-type" => MessageValue::Type(s.kind),
            "buttons" => MessageValue::Buttons(self.0.buttons),
            "image" => MessageValue::Image(self.get_image()),
            "message-area" => MessageValue::Area(self.get_message_area()),
            _ => return None,
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/dialog_action_order.rs"]
mod action_order_tests;
