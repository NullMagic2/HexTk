//! Inline notification bar (`InfoBar`) with revealer, content area, and response actions.

use crate::box_layout::BoxOrientation;
use crate::dialog::ResponseId;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::revealer::{Revealer, RevealerTransitionType};
use crate::signal::{HandlerId, Signal};
use crate::widget::{Button, WidgetError, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_object::{OwnedWidget, WidgetActivationConnection, WidgetObject};
use crate::window::{WeakWindow, Window};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const INFO_BAR_SPACING: i16 = 6;
pub const INFO_BAR_CONTENT_SPACING: i16 = 16;
pub const INFO_BAR_CONTENT_BORDER: i16 = 8;
pub const INFO_BAR_BUTTON_SPACING: i16 = 6;
pub const INFO_BAR_ACTION_BORDER: i16 = 5;
const NO_INFO_BAR_DEFAULT_RESPONSE: ResponseId = ResponseId::new(0);
const INFO_BAR_CLOSE_ICON: &str = "window-close-symbolic";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InfoBarMessageType { Info, Warning, Question, Error, Other }

impl InfoBarMessageType {
    fn css_class(self) -> Option<&'static str> {
        match self {
            Self::Info => Some("info"), Self::Warning => Some("warning"),
            Self::Question => Some("question"), Self::Error => Some("error"), Self::Other => None,
        }
    }
    fn accessible_name(self) -> Option<&'static str> {
        match self {
            Self::Info => Some("Information"), Self::Warning => Some("Warning"),
            Self::Question => Some("Question"), Self::Error => Some("Error"), Self::Other => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InfoBarActionId(OwnerId);

#[derive(Clone)]
pub struct InfoBarResponse {
    pub response: ResponseId,
    pub action: Option<InfoBarActionId>,
}

struct Action {
    id: InfoBarActionId,
    response: ResponseId,
    object: OwnedWidget,
    _activation: Option<WidgetActivationConnection>,
}

struct InfoBarInner {
    root: WidgetBox,
    revealer: Revealer,
    body: WidgetBox,
    content: WidgetBox,
    actions: WidgetBox,
    action_box: crate::button_box::ButtonBox,
    close_button: Button,
    close_handler: Cell<Option<HandlerId>>,
    press: crate::gesture::GestureMultiPress,
    records: RefCell<Vec<Rc<Action>>>,
    message_type: Cell<InfoBarMessageType>,
    translations: RefCell<crate::localization::TranslationContext>,
    show_close_button: Cell<bool>,
    default_response: Cell<ResponseId>,
    default_sensitive: Cell<bool>,
    default_window: RefCell<Option<WeakWindow>>,
    response: Signal<InfoBarResponse>,
    close: Signal<()>,
}

impl Drop for InfoBarInner {
    fn drop(&mut self) {
        if let Some(h) = self.close_handler.take() { self.close_button.disconnect_clicked(h); }
        let _ = self.press.controller().detach();
    }
}

#[derive(Clone)]
pub struct InfoBar(Rc<InfoBarInner>);

impl WidgetObject for InfoBar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.root.show_all_children() }
}

fn set_border(widget: &WidgetState, b: i16) {
    widget.set_margins(crate::widget_layout::WidgetMargins { left: b, right: b, top: b, bottom: b });
}

impl InfoBar {
    pub fn new() -> Result<Self, ToolkitError> {
        let root = WidgetBox::new(BoxOrientation::Horizontal, 0);
        root.widget().set_constructed_type("GtkInfoBar", "infobar");
        let revealer = Revealer::new();
        revealer.set_transition_type(RevealerTransitionType::SlideDown)?;
        revealer.widget().set_visible(true)?;
        let body = WidgetBox::new(BoxOrientation::Horizontal, INFO_BAR_SPACING);
        let content = WidgetBox::new(BoxOrientation::Horizontal, INFO_BAR_CONTENT_SPACING);
        set_border(&content.widget(), INFO_BAR_CONTENT_BORDER);
        let action_box = crate::button_box::ButtonBox::vertical();
        action_box.set_layout(crate::button_box::ButtonBoxStyle::End)?;
        let actions = action_box.body();
        actions.set_spacing(INFO_BAR_BUTTON_SPACING);
        set_border(&actions.widget(), INFO_BAR_ACTION_BORDER);
        let close_button = Button::new_empty();
        let close_image = crate::image::Image::new_from_named_resource(INFO_BAR_CLOSE_ICON, crate::icon_set::IconSize::MENU, None)?;
        close_image.widget().set_visible(true)?;
        close_button.set_image(Some(&close_image))?;
        close_button.set_relief(crate::widget::ButtonRelief::None)?;
        let close = close_button.widget();
        close.set_alignment(crate::widget_layout::WidgetLayoutAxis::Vertical, crate::widget_layout::WidgetAlignment::Center);
        close.set_receives_default(true)?;
        close.set_no_show_all(true)?;
        for w in [&body, &content, &actions] { w.widget().set_visible(true)?; }
        body.pack_start(OwnedWidget::new(content.clone()), true, true, 0)?;
        body.pack_start(OwnedWidget::new(action_box.clone()), false, true, 0)?;
        body.pack_start(OwnedWidget::new(close_button.clone()), false, true, 0)?;
        revealer.set_child(Some(OwnedWidget::new(body.clone())))?;
        revealer.set_reveal_child(true)?;
        root.pack_start(OwnedWidget::new(revealer.clone()), true, true, 0)?;
        let press = crate::gesture::GestureMultiPress::new(&root.widget())?;
        press.set_button(crate::gdk_event::GDK_BUTTON_PRIMARY);
        let result = Self(Rc::new(InfoBarInner {
            root, revealer, body, content, actions, action_box, close_button,
            close_handler: Cell::new(None), press,
            records: RefCell::new(Vec::new()),
            message_type: Cell::new(InfoBarMessageType::Other),
            translations: RefCell::new(crate::localization::TranslationContext::new()),
            default_response: Cell::new(NO_INFO_BAR_DEFAULT_RESPONSE),
            default_sensitive: Cell::new(false),
            show_close_button: Cell::new(false),
            default_window: RefCell::new(None),
            response: Signal::new(), close: Signal::new(),
        }));
        let weak = Rc::downgrade(&result.0);
        let handler = result.0.close_button.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                let _ = InfoBar(inner).emit_response(InfoBarResponse { response: ResponseId::CLOSE, action: None }, true);
            }
        })?;
        result.0.close_handler.set(Some(handler));
        let weak = Rc::downgrade(&result.0);
        result.widget().connect_changed(move |change| {
            if let (crate::widget::WidgetChange::Destroyed, Some(inner)) = (change, weak.upgrade()) {
                inner.response.disconnect_all();
                inner.close.disconnect_all();
            }
        })?;
        let weak = Rc::downgrade(&result.0);
        result.0.press.connect_pressed(move |_| {
            if let Some(inner) = weak.upgrade() { let _ = InfoBar(inner).activate_default_response(); }
        });
        result.set_message_type(InfoBarMessageType::Info)?;
        Ok(result)
    }

    pub fn new_with_buttons(buttons: &[(&str, ResponseId)]) -> Result<Self, ToolkitError> {
        let bar = Self::new()?;
        bar.add_buttons(buttons)?;
        Ok(bar)
    }

    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn revealer(&self) -> Revealer { self.0.revealer.clone() }
    pub fn body(&self) -> WidgetBox { self.0.body.clone() }
    pub fn close_button(&self) -> Button { self.0.close_button.clone() }
    pub fn get_content_area(&self) -> WidgetBox { self.0.content.clone() }
    pub fn get_action_area(&self) -> WidgetBox { self.0.actions.clone() }
    pub fn action_button_box(&self) -> crate::button_box::ButtonBox { self.0.action_box.clone() }
    pub fn get_message_type(&self) -> InfoBarMessageType { self.0.message_type.get() }
    pub fn get_show_close_button(&self) -> bool { self.0.show_close_button.get() }
    pub fn get_revealed(&self) -> bool { !self.widget().is_destroyed() && self.0.revealer.reveal_child() }
    pub fn get_default_response(&self) -> ResponseId { self.0.default_response.get() }
    pub fn bind_default_window(&self, window: Option<&Window>) { self.0.default_window.replace(window.map(Window::downgrade)); }

    pub fn set_message_type(&self, message: InfoBarMessageType) -> Result<(), ToolkitError> {
        let previous = self.0.message_type.replace(message);
        if previous == message { return Ok(()); }
        let context = self.widget().get_style_context()?;
        if let Some(class) = previous.css_class() { context.remove_class(class); }
        self.widget().queue_draw()?;
        self.refresh_message_accessible()?;
        if let Some(class) = message.css_class() { context.add_class(class)?; }
        self.widget().notify_property("message-type");
        Ok(())
    }

    fn refresh_message_accessible(&self) -> Result<(), ToolkitError> {
        let name = self.0.message_type.get().accessible_name().map(|n| {
            self.0.translations.borrow().translate(Some(crate::localization::GTK_COMPAT_TRANSLATION_DOMAIN), n)
        }).transpose()?;
        let accessible = self.widget().get_accessible()?;
        accessible.set_role(crate::accessibility::AccessibleRole::INFO_BAR);
        if let Some(name) = name { accessible.set_name(Some(&name)); }
        Ok(())
    }

    pub fn set_translation_context(&self, translations: &crate::localization::TranslationContext) -> Result<(), ToolkitError> {
        self.0.translations.replace(translations.clone());
        self.refresh_message_accessible()
    }

    pub fn set_show_close_button(&self, show: bool) -> Result<(), ToolkitError> {
        if self.0.show_close_button.replace(show) == show { return Ok(()); }
        let close = self.0.close_button.widget();
        let vis = if close.is_destroyed() { Ok(()) } else { close.set_visible(show) };
        self.widget().notify_property("show-close-button");
        vis
    }

    pub fn set_revealed(&self, reveal: bool) -> Result<(), ToolkitError> {
        if self.get_revealed() == reveal { return Ok(()); }
        self.0.revealer.set_reveal_child(reveal)?;
        self.widget().notify_property("revealed");
        Ok(())
    }

    fn attached_actions(&self) -> Vec<(Rc<Action>, WidgetBoxChildId)> {
        let children = self.0.actions.snapshot().children;
        self.0.records.borrow().iter().filter_map(|action| {
            let widget = action.object.widget_state();
            children.iter().find(|c| c.widget.shares_state_with(&widget)).map(|c| (action.clone(), c.id))
        }).collect()
    }

    fn attached(&self, id: InfoBarActionId) -> Option<Rc<Action>> {
        self.attached_actions().into_iter().find_map(|(a, _)| (a.id == id).then_some(a))
    }

    pub fn add_action_widget(&self, object: OwnedWidget, response: ResponseId) -> Result<InfoBarActionId, ToolkitError> {
        let child = self.0.actions.pack_start(object.clone(), false, false, 0)?;
        if response == ResponseId::HELP { self.0.action_box.set_child_secondary(child, true)?; }
        let kept: Vec<_> = self.attached_actions().into_iter().map(|(a, _)| a).collect();
        drop(self.0.records.replace(kept));
        let id = InfoBarActionId(OwnerId::new());
        let weak = Rc::downgrade(&self.0);
        let activation = object.connect_action_activation(Rc::new(move || {
            if let Some(bar) = weak.upgrade().map(InfoBar) {
                if let Some(action) = bar.attached(id) {
                    let _ = bar.emit_response(InfoBarResponse { response: action.response, action: Some(id) }, false);
                }
            }
        }))?;
        self.0.records.borrow_mut().push(Rc::new(Action { id, response, object, _activation: activation }));
        if response == ResponseId::CANCEL { self.0.actions.set_orientation(BoxOrientation::Horizontal)?; }
        let actions = self.attached_actions();
        crate::dialog_actions::place_cancel_last(&self.0.actions, |w| {
            actions.iter().any(|(a, _)| a.response == ResponseId::CANCEL && a.object.widget_state().shares_state_with(w))
        })?;
        Ok(id)
    }

    pub fn action_widgets(&self) -> Vec<(InfoBarActionId, ResponseId, OwnedWidget)> {
        self.attached_actions().into_iter().map(|(a, _)| (a.id, a.response, a.object.clone())).collect()
    }

    pub fn add_button(&self, label: &str, response: ResponseId) -> Result<(InfoBarActionId, Button), ToolkitError> {
        if label.contains('\0') {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidText, "invalid info bar text"));
        }
        let button = Button::new_with_mnemonic(label);
        button.widget().set_can_default(true)?;
        button.widget().set_visible(true)?;
        let id = self.add_action_widget(OwnedWidget::new(button.clone()), response)?;
        Ok((id, button))
    }

    pub fn add_buttons(&self, buttons: &[(&str, ResponseId)]) -> Result<Vec<(InfoBarActionId, Button)>, ToolkitError> {
        buttons.iter().map(|(label, resp)| self.add_button(label, *resp)).collect()
    }

    pub fn set_response_sensitive(&self, response: ResponseId, sensitive: bool) -> Result<(), ToolkitError> {
        for (action, _) in self.attached_actions() {
            if action.response == response { action.object.widget_state().set_sensitive(sensitive)?; }
        }
        if self.0.default_response.get() == response {
            self.0.default_sensitive.set(sensitive);
            self.sync_default_style()?;
        }
        Ok(())
    }

    pub fn set_default_response(&self, response: ResponseId) -> Result<(), ToolkitError> {
        let explicit = self.0.default_window.borrow().as_ref().and_then(WeakWindow::upgrade);
        let window = match explicit { Some(w) => Some(w), None => self.widget().containing_window()? };
        let records = self.0.records.borrow().clone();
        let mut sensitive = true;
        for child in self.0.actions.snapshot().children {
            let Some(action) = records.iter().find(|a| a.response == response && child.widget.shares_state_with(&a.object.widget_state())) else { continue; };
            if let Some(window) = window.as_ref().filter(|_| child.widget.can_default()) {
                window.set_default_widget(Some(&action.object))?;
            }
            sensitive = child.widget.is_sensitive();
        }
        self.0.default_response.set(response);
        self.0.default_sensitive.set(sensitive);
        self.sync_default_style()
    }

    fn sync_default_style(&self) -> Result<(), ToolkitError> {
        let context = self.widget().get_style_context()?;
        if self.0.default_response.get() != NO_INFO_BAR_DEFAULT_RESPONSE && self.0.default_sensitive.get() {
            context.add_class("action")?;
        } else {
            context.remove_class("action");
        }
        Ok(())
    }

    pub fn activate_default_response(&self) -> Result<(), ToolkitError> {
        let response = self.0.default_response.get();
        if response == NO_INFO_BAR_DEFAULT_RESPONSE || !self.0.default_sensitive.get() { return Ok(()); }
        self.emit_response(InfoBarResponse { response, action: None }, true)
    }

    pub fn response(&self, response: ResponseId) -> Result<(), ToolkitError> {
        self.emit_response(InfoBarResponse { response, action: None }, false)
    }

    fn emit_response(&self, response: InfoBarResponse, user: bool) -> Result<(), ToolkitError> {
        if user { self.widget().ensure_interactive()?; }
        self.0.response.emit(&response);
        Ok(())
    }

    pub fn close(&self) -> Result<(), ToolkitError> {
        self.0.close.emit(&());
        let has_cancel = self.attached_actions().iter().any(|(a, _)| a.response == ResponseId::CANCEL);
        if self.get_show_close_button() || has_cancel { self.response(ResponseId::CANCEL)?; }
        Ok(())
    }

    pub fn close_user(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        self.close()
    }

    crate::signal_methods! {
        pub connect connect_response(&InfoBarResponse) => [0.response];
        pub connect connect_close(&()) => [0.close];
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.response.disconnect(handler) || self.0.close.disconnect(handler)
    }
}
