//! Hyperlink button (`LinkButton`) wrapping `Button` with URI, visited state, and URI launcher.

use crate::accessibility::AccessibleRole;
use crate::error::ToolkitError;
use crate::icon_set::IconSize;
use crate::image::{ButtonSymbol, Image};
use crate::text_attributes::{TextAttributeKey, TextTagStyle, TextUnderline};
use crate::text_layout::TextEllipsizeMode;
use crate::widget::{ButtonImagePosition, Label, LabelAttribute, LabelAttributes};
use crate::widget_object::OwnedWidget;
use crate::signal::{HandledSignal, HandlerId};
use crate::uri_launcher::UriLaunchFuture;
use crate::widget::{Button, ButtonRelief, WidgetError, WidgetState, WidgetStateFlags};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const LINK_BUTTON_DRAG_TARGETS: [&str; 2] = ["text/uri-list", "_NETSCAPE_URL"];
const LINK_BUTTON_DRAG_LINE_END: &str = "\r\n";

// Apply to every caption rebuilt by Button, including after a label or image change.
// Keep URI text literal and let the label's font metrics place the underline.
pub(crate) fn style_caption(label: &Label) -> Result<(), WidgetError> {
    let mut style = TextTagStyle::default();
    style.values.underline = TextUnderline::Single;
    style.set_enabled(TextAttributeKey::Underline, true);
    label.set_ellipsize(TextEllipsizeMode::End)?;
    label.set_attributes(Some(&LabelAttributes::new(&[LabelAttribute {
        start_byte: 0, end_byte: label.text().len(), style,
    }])))
}

#[doc(hidden)]
pub struct Inner {
    button: Button,
    uri: RefCell<Arc<str>>,
    visited: Cell<bool>,
    launch: RefCell<Option<UriLaunchFuture>>,
    open_error: RefCell<Option<ToolkitError>>,
    activate_link: HandledSignal<LinkButton>,
    click_handler: Cell<Option<HandlerId>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.click_handler.take() { self.button.disconnect_clicked(h); }
    }
}

#[derive(Clone)]
pub struct LinkButton { inner: Rc<Inner> }

crate::impl_rc_handle!(LinkButton => Inner, inner);
pub type WeakLinkButton = crate::handle::WeakHandle<LinkButton>;

impl LinkButton {
    pub fn new(uri: &str) -> Result<Self, ToolkitError> { Self::new_with_label(uri, None) }

    pub fn new_with_label(uri: &str, label: Option<&str>) -> Result<Self, ToolkitError> {
        let link = Self {
            inner: Rc::new(Inner {
                button: Button::new_empty(),
                uri: RefCell::new(Arc::from(uri)),
                visited: Cell::new(false),
                launch: RefCell::new(None),
                open_error: RefCell::new(None),
                activate_link: HandledSignal::new(),
                click_handler: Cell::new(None),
            }),
        };
        link.widget().set_constructed_type("GtkLinkButton", "button");
        link.button().set_relief(ButtonRelief::None)?;
        link.widget().set_state_flags(WidgetStateFlags::LINK, false)?;
        link.widget().get_style_context()?.add_class("link")?;
        let button = link.button();
        button.set_image_position(ButtonImagePosition::Right)?;
        button.set_image_spacing(7);
        button.set_always_show_image(true)?;
        button.use_link_caption(label.unwrap_or(uri))?;
        let icon = Image::new_from_icon_name(Some("external-link-symbolic"), IconSize::BUTTON, Rc::new(ButtonSymbol))?;
        icon.set_pixel_size(14)?;
        button.set_image(Some(&icon))?;

        link.widget().style_class().set_accessible_role(AccessibleRole::LINK);
        let accessible = link.widget().get_accessible()?;
        accessible.set_role(AccessibleRole::LINK);
        accessible.set_name(Some(&button.label()));
        button.connect_label_changed(move |change| accessible.set_name(Some(&change.current)))?;
        let weak = link.downgrade();
        link.widget().set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new))?;
        let weak = link.downgrade();
        let handler = link.button().connect_clicked(move |_| {
            if let Some(link) = weak.upgrade() { let _ = link.activate_link(); }
        })?;
        link.inner.click_handler.set(Some(handler));
        link.install_uri_tooltip()?;
        link.install_uri_drag_source()?;
        Ok(link)
    }

    fn install_uri_tooltip(&self) -> Result<(), ToolkitError> {
        self.widget().set_has_tooltip(true)?;
        let weak = self.downgrade();
        self.widget().connect_query_tooltip(move |query| {
            let Some(link) = weak.upgrade() else { return false; };
            let widget = link.widget();
            let label = link.button().label_option().unwrap_or_default();
            let uri = link.get_uri();
            if widget.get_tooltip_text().is_some() || widget.get_tooltip_markup().is_some() || label.is_empty() || label == *uri {
                return false;
            }
            query.tooltip.set_text(Some(&uri)).is_ok()
        })?;
        Ok(())
    }

    fn install_uri_drag_source(&self) -> Result<(), ToolkitError> {
        let targets = LINK_BUTTON_DRAG_TARGETS.iter().map(|name| {
            crate::selection_data::SelectionTargetEntry::new(name, crate::selection_data::SelectionTargetFlags::default(), 0)
        }).collect::<Result<Vec<_>, _>>()?;
        self.widget().drag_source_set(
            crate::gdk_event::GDK_BUTTON1_MASK, &targets,
            crate::gdk_drag::GdkDragActions::new([crate::gdk_drag::GdkDragAction::Copy]),
        )?;
        let weak = self.downgrade();
        self.widget().connect_drag_data_get(move |req| {
            let Some(link) = weak.upgrade() else { return; };
            let Ok(mut data) = req.data() else { return; };
            let payload = format!("{}{LINK_BUTTON_DRAG_LINE_END}", link.get_uri());
            let target = data.target().clone();
            data.set(target, crate::selection_data::SelectionFormat::Bits8, payload.as_bytes());
            let _ = req.set_data(data);
        })?;
        Ok(())
    }

    pub fn button(&self) -> &Button { &self.inner.button }
    pub fn widget(&self) -> &WidgetState { self.button().widget() }
    pub fn downgrade(&self) -> WeakLinkButton { crate::handle::RcHandle::downgrade(self) }
    pub fn get_uri(&self) -> Arc<str> { self.inner.uri.borrow().clone() }
    pub fn get_visited(&self) -> bool { self.inner.visited.get() }
    pub fn disconnect_property_notify(&self, handler: HandlerId) -> bool { self.widget().disconnect_notify(handler) }
    pub fn activate(&self) -> Result<(), WidgetError> { self.button().activate() }

    pub fn set_uri(&self, uri: &str) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        *self.inner.uri.borrow_mut() = Arc::from(uri);
        self.widget().notify_property("uri");
        self.set_visited(false)
    }

    pub fn set_visited(&self, visited: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.inner.visited.replace(visited) == visited { return Ok(()); }
        let (unset, set) = if visited { (WidgetStateFlags::LINK, WidgetStateFlags::VISITED) } else { (WidgetStateFlags::VISITED, WidgetStateFlags::LINK) };
        self.widget().unset_state_flags(unset)?;
        self.widget().set_state_flags(set, false)?;
        self.widget().notify_property("visited");
        Ok(())
    }

    crate::signal_methods! {
        pub connect_ret connect_activate_link(&LinkButton, bool) => [inner.activate_link];
        pub disconnect disconnect_activate_link => [inner.activate_link];
    }

    pub fn activate_link(&self) -> Result<bool, ToolkitError> {
        self.widget().ensure_live()?;
        if self.inner.activate_link.emit_handled(self).is_some() { return Ok(true); }
        self.widget().ensure_live()?;
        Ok(self.activate_link_default())
    }

    pub(crate) fn activate_link_default(&self) -> bool {
        let parent = self.widget().containing_window().ok().flatten();
        let launch = match crate::uri_launcher::show_uri_on_window(parent.as_ref(), &self.get_uri(), crate::gdk_desktop::GDK_CURRENT_TIME) {
            Ok(launch) => launch,
            Err(error) => { self.inner.open_error.replace(Some(error)); return false; }
        };
        match self.widget().native_work_context().ok().flatten() {
            Some(ctx) => { ctx.spawn_local(async move { let _ = launch.await; }); }
            None => { self.inner.launch.replace(Some(launch)); }
        }
        let _ = self.set_visited(true);
        true
    }
}
