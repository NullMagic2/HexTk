//! Module: hex_toolkit::widget::button
//! Purpose: Concrete Button and ToggleButton widgets and their class, content and native types.
//! Created: 2026-10-05
//! Architecture: Buttons wrap a WidgetState body in ButtonInner, build caption/image children
//! through widget_object and route activation through actions and focus.

use super::*;
use crate::accessibility::AccessibleRole;
use crate::accelerator::{
    ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_SHIFT, ACCEL_SUPER,
    AcceleratorLabel, AcceleratorPolicy,
};
use crate::action::WidgetActionPresentation;
use crate::alignment::{Alignment, AlignmentValue};
use crate::box_layout::{BoxMeasurement, BoxOrientation};
use crate::check_button::CheckButtonLayout;
use crate::context::{MainContext, RuntimeTimer, TaskId, WeakMainContext};
use crate::css::{BUTTON_FLAT_CLASS, CssComputedStyle, CssInsets};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_device::{GdkDevice, GdkInputSource};
use crate::gdk_event::{GDK_BUTTON_PRIMARY, GdkEventMask};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, GeometryError, PixelRect};
use crate::icon_set::IconSize;
use crate::image::{Image, ImageAlign, ImageError, ImageIconProvider};
use crate::keysym::keyval_from_name;
use crate::menu::MenuItemLayoutCapture;
use crate::misc::{Arrow, Misc};
use crate::model_button::ModelButtonLayout;
use crate::style_values::StyleValue;
use crate::toggle_style::{
    TOGGLE_CLIP_EXPANSION_PX, TOGGLE_TOUCH_TARGET_PX, ToggleStyle, ToggleVisualState,
    paint_classic_toggle_button,
};
use crate::widget_box::{WidgetBox, WidgetBoxChangeKind};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAxisSize, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::WidgetObject;
use crate::window_group::WeakWindowGroup;
use crate::x11::X11Request;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonAlignmentAxis { X, Y }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonRelief { Normal, Half, None }

impl ButtonRelief {
    pub const fn effective(self) -> Self {
        match self { Self::Half => Self::Normal, r => r }
    }
    pub const fn is_flat(self) -> bool { matches!(self, Self::None) }
}

pub const DEFAULT_BUTTON_IMAGE_SPACING: u32 = 2;
pub(super) const BUTTON_IMAGE_SPACING_STYLE_PROPERTY: &str = "image-spacing";
pub const BUTTON_ACTIVATION_MILLISECONDS: u64 = 250;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ButtonImagePosition { #[default] Left, Right, Top, Bottom }

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ButtonAction { Activate, Enter, Leave, Pressed, Released }

struct ButtonActionSignal { ordinary: Signal<()>, after: Signal<()> }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ButtonInteraction {
    pub inside: bool,
    pub pressed: bool,
    pub activation_deadline: Option<u64>,
    pub clock_milliseconds: u64,
}

impl ButtonInteraction {
    pub fn paint_active(self) -> bool {
        self.pressed && (self.inside || self.activation_deadline.is_some())
    }
}

#[inline] fn err_unavailable() -> WidgetError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable") }
#[inline] fn err_invalid_req() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request") }
#[inline] fn err_missing_win() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window") }
#[inline] fn content_error<E>(_: E) -> WidgetError { err_unavailable() }
#[inline] fn class_error(error: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(error)))
}
#[inline] fn worker_error(e: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}"))
}
#[inline] fn is_shown(w: &WidgetState) -> bool { w.is_visible() && w.is_child_visible() && !w.is_destroyed() }
#[inline] fn set_state_flag(w: &WidgetState, f: WidgetStateFlags, on: bool) -> Result<(), WidgetError> {
    if on { w.set_state_flags(f, false) } else { w.unset_state_flags(f) }
}

fn remove_from_container(object: &OwnedWidget) -> Result<(), WidgetError> {
    let _ = object.remove_from_parent();
    if object.widget_state().has_container_parent() {
        return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
    }
    Ok(())
}

/// Places caption and image at natural size inside bounds; slots may exceed their allocation.
fn content_geometry(
    bounds: PixelRect,
    caption: BoxMeasurement,
    image: Option<BoxMeasurement>,
    caption_visible: bool,
    position: ButtonImagePosition,
    spacing: u32,
    alignment: (f32, f32),
    direction: WidgetLayoutDirection,
) -> Result<(Option<PixelRect>, Option<PixelRect>), GeometryError> {
    let spacing = if caption_visible { spacing } else { 0 };
    let cap_sz = if caption_visible { (caption.horizontal.natural(), caption.vertical.natural()) } else { (0, 0) };
    let img_sz = image.map(|i| (i.horizontal.natural(), i.vertical.natural()));
    let horiz = matches!(position, ButtonImagePosition::Left | ButtonImagePosition::Right);
    let (w, h) = match img_sz {
        None => cap_sz,
        Some((iw, ih)) if horiz => (cap_sz.0.saturating_add(iw).saturating_add(spacing), cap_sz.1.max(ih)),
        Some((iw, ih)) => (cap_sz.0.max(iw), cap_sz.1.saturating_add(ih).saturating_add(spacing)),
    };
    let rtl = direction == WidgetLayoutDirection::RightToLeft;
    let frac = |v: f32| f64::from(v.clamp(0.0, 1.0));
    let xalign = if rtl { 1.0 - frac(alignment.0) } else { frac(alignment.0) };
    let offset = |avail: u32, ext: u32, a: f64| ((f64::from(avail) - f64::from(ext)) * a).floor() as i64;
    let (x, y) = (bounds.x() + offset(bounds.width(), w, xalign), bounds.y() + offset(bounds.height(), h, frac(alignment.1)));
    let (mut cap_pos, mut img_pos) = ((x, y), (x, y));
    if let Some((iw, ih)) = img_sz {
        let leading = matches!(position, ButtonImagePosition::Left | ButtonImagePosition::Top) ^ (horiz && rtl);
        let center = |orig: i64, ext: u32, sz: u32| orig + i64::from((ext - sz) / 2);
        if horiz {
            img_pos.1 = center(y, h, ih);
            cap_pos.1 = center(y, h, cap_sz.1);
            if leading { cap_pos.0 = x + i64::from(iw) + i64::from(spacing); }
            else { img_pos.0 = x + i64::from(cap_sz.0) + i64::from(spacing); }
        } else {
            img_pos.0 = center(x, w, iw);
            cap_pos.0 = center(x, w, cap_sz.0);
            if leading { cap_pos.1 = y + i64::from(ih) + i64::from(spacing); }
            else { img_pos.1 = y + i64::from(cap_sz.1) + i64::from(spacing); }
        }
    }
    let cap = caption_visible.then(|| PixelRect::new(cap_pos.0, cap_pos.1, cap_sz.0, cap_sz.1)).transpose()?;
    let img = img_sz.map(|(iw, ih)| PixelRect::new(img_pos.0, img_pos.1, iw, ih)).transpose()?;
    Ok((cap, img))
}

struct ButtonActivationSource { _timer: RuntimeTimer }

pub(super) struct ButtonDeviceGrab {
    group: WeakWindowGroup,
    id: OwnerId,
    pub(super) device: GdkDevice,
}
impl Drop for ButtonDeviceGrab {
    fn drop(&mut self) {
        if let Some(group) = self.group.upgrade() { group.remove_owned_device_grab(self.id, &self.device); }
    }
}

const BUTTON_NATIVE_CORE_EVENTS: GdkEventMask = GdkEventMask::BUTTON_PRESS
    .union(GdkEventMask::BUTTON_RELEASE)
    .union(GdkEventMask::ENTER_NOTIFY)
    .union(GdkEventMask::LEAVE_NOTIFY);

pub(super) struct ButtonEventWindow { window: GdkWindow }
impl Drop for ButtonEventWindow {
    fn drop(&mut self) { let _ = self.window.destroy_queued(); }
}

pub(super) struct WidgetNativeTask {
    pub(super) context: WeakMainContext,
    pub(super) id: TaskId,
}
impl WidgetNativeTask {
    pub(super) fn cancel(self) -> bool { self.context.upgrade().is_some_and(|c| c.cancel(self.id)) }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ButtonCaptionKind { Label, Accelerator, Link }

struct OwnedChild { owner: OwnerId, object: OwnedWidget, handler: HandlerId }
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let w = self.object.widget_state();
        w.disconnect_changed(self.handler);
        w.release_container_parent(self.owner);
    }
}

struct ButtonCaptionChild { label: Label, child: OwnedChild, content: HandlerId }
impl Drop for ButtonCaptionChild {
    fn drop(&mut self) {
        self.label.disconnect_changed(self.content);
        self.label.clear_mnemonic_registration();
    }
}

struct ButtonImageChild { image: Option<Image>, child: OwnedChild }

struct ButtonContentTree {
    owner: OwnerId,
    root: Alignment,
    object: OwnedWidget,
    content_box: WidgetBox,
    root_handler: HandlerId,
    box_handler: HandlerId,
}
impl Drop for ButtonContentTree {
    fn drop(&mut self) {
        let root = self.root.widget();
        root.disconnect_changed(self.root_handler);
        root.release_container_parent(self.owner);
        self.content_box.disconnect_changed(self.box_handler);
    }
}

#[doc(hidden)]
pub struct ButtonInner {
    text: TextState,
    label_present: Cell<bool>,
    use_underline: Cell<bool>,
    caption_kind: Cell<ButtonCaptionKind>,
    caption: RefCell<Option<ButtonCaptionChild>>,
    custom_child: RefCell<Option<OwnedChild>>,
    content_tree: RefCell<Option<Rc<ButtonContentTree>>>,
    content_build: Cell<bool>,
    content_allowed: Cell<bool>,
    child_owner: OwnerId,
    image: RefCell<Option<ButtonImageChild>>,
    image_position: Cell<ButtonImagePosition>,
    always_show_image: Cell<bool>,
    caption_visible: Cell<bool>,
    image_spacing: Cell<u32>,
    image_spacing_override: Cell<Option<u32>>,
    clicked: Signal<()>,
    clicked_after: Signal<()>,
    action_clicked_handler: Cell<Option<HandlerId>>,
    class: RefCell<Option<Rc<dyn ButtonClass>>>,
    xalign: Cell<f32>,
    yalign: Cell<f32>,
    alignment_set: Cell<bool>,
    interaction: Cell<ButtonInteraction>,
    activation_source: RefCell<Option<ButtonActivationSource>>,
    pub(super) activation_grab: RefCell<Option<ButtonDeviceGrab>>,
    key_device: RefCell<Option<GdkDevice>>,
    builtin_input: Cell<bool>,
    pub(super) pointer_owned: Cell<bool>,
    actions: BTreeMap<ButtonAction, ButtonActionSignal>,
    pub(super) native_event_window: RefCell<Option<ButtonEventWindow>>,
    native_task: RefCell<Option<WidgetNativeTask>>,
    toggle_visual: RefCell<Option<ToggleVisualState>>,
    toggle_tick: Cell<Option<WidgetTickId>>,
    toggle_manual: Cell<bool>,
    touch_target: Cell<bool>,
}

impl Drop for ButtonInner {
    fn drop(&mut self) {
        if let Some(task) = self.native_task.get_mut().take() { task.cancel(); }
        if let Some(event) = self.native_event_window.get_mut().take() {
            let w = &self.text.widget;
            if !w.is_destroyed() && w.owns_registered_window(&event.window) {
                let _ = w.unregister_window(&event.window);
            }
        }
    }
}

/// Button with literal raw label storage and optional mnemonic interpretation; clicks need eligible
/// concrete ancestry. Class action handlers run before ordinary and after handlers.
#[derive(Clone)]
pub struct Button { pub(super) inner: Rc<ButtonInner> }

pub trait ButtonClass {
    /// Return true when the subclass supplies its own face, keeping Button's layout and input.
    fn draw_face(&self, _button: &Button, _ctx: &WidgetDrawContext, _frame: PixelRect) -> Result<bool, ToolkitError> {
        Ok(false)
    }
    fn clicked(&self, _button: &Button) {}
    fn activate(&self, button: &Button) { let _ = button.begin_activation(); }
    fn enter(&self, button: &Button) { let _ = button.widget().queue_draw(); }
    fn leave(&self, button: &Button) { let _ = button.widget().queue_draw(); }
    fn pressed(&self, button: &Button) { button.pressed_default(); }
    fn released(&self, button: &Button) { let _ = button.released_default(); }
}

crate::impl_rc_handle!(Button => ButtonInner, inner);
pub type WeakButton = crate::handle::WeakHandle<Button>;

const BUTTON_CROSSING_INFERIOR: u32 = 2;
const BUTTON_INPUT_MODIFIERS: u32 =
    ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META;

impl Button {
    pub fn new(label: impl Into<String>) -> Self { Self::with_optional_label(Some(label.into()), None) }
    pub fn new_empty() -> Self { Self::with_optional_label(None, None) }
    pub fn new_with_label(label: impl Into<String>) -> Self { Self::new(label) }

    pub fn new_with_mnemonic(label: impl Into<String>) -> Self {
        let button = Self::new(label);
        button.set_use_underline(true).expect("fresh Button mnemonic caption");
        button
    }

    pub fn new_from_icon_name(
        name: Option<&str>,
        size: IconSize,
        provider: Rc<dyn ImageIconProvider>,
    ) -> Result<Self, ImageError> {
        let image = Image::new_from_icon_name(name, size, provider)?;
        let button = Self::new_empty();
        button.set_image(Some(&image))?;
        Ok(button)
    }

    pub(crate) fn with_widget(label: impl Into<String>, widget: WidgetState) -> Self {
        Self::with_optional_label(Some(label.into()), Some(widget))
    }

    pub(crate) fn with_class_wrapper(
        label: impl Into<String>,
        wrap: impl FnOnce(Rc<dyn WidgetClass>) -> Rc<dyn WidgetClass>,
    ) -> Self {
        Self::construct(Some(label.into()), |weak| {
            WidgetState::with_builtin_class(wrap(Rc::new(ButtonWidgetClass(weak))), "GtkButton", "button")
        })
    }

    fn with_optional_label(label: Option<String>, widget: Option<WidgetState>) -> Self {
        Self::construct(label, |weak| {
            widget.unwrap_or_else(|| {
                WidgetState::with_builtin_class(Rc::new(ButtonWidgetClass(weak)), "GtkButton", "button")
            })
        })
    }

    fn construct(label: Option<String>, widget: impl FnOnce(Weak<ButtonInner>) -> WidgetState) -> Self {
        let label_present = label.is_some();
        let inner = Rc::new_cyclic(|weak: &Weak<ButtonInner>| ButtonInner {
            text: TextState { widget: widget(weak.clone()), text: RefCell::new(label.unwrap_or_default()), changed: Signal::new() },
            label_present: Cell::new(label_present), use_underline: Cell::new(false),
            caption_kind: Cell::new(ButtonCaptionKind::Label), caption: RefCell::new(None),
            custom_child: RefCell::new(None), content_tree: RefCell::new(None),
            content_build: Cell::new(false), content_allowed: Cell::new(true), child_owner: OwnerId::new(),
            image: RefCell::new(None), image_position: Cell::new(ButtonImagePosition::Left),
            always_show_image: Cell::new(false), caption_visible: Cell::new(label_present),
            image_spacing: Cell::new(DEFAULT_BUTTON_IMAGE_SPACING), image_spacing_override: Cell::new(None),
            clicked: Signal::new(), clicked_after: Signal::new(), action_clicked_handler: Cell::new(None),
            class: RefCell::new(None), xalign: Cell::new(BUTTON_CENTER_ALIGNMENT),
            yalign: Cell::new(BUTTON_CENTER_ALIGNMENT), alignment_set: Cell::new(false),
            interaction: Cell::new(ButtonInteraction::default()), activation_source: RefCell::new(None),
            activation_grab: RefCell::new(None), key_device: RefCell::new(None),
            builtin_input: Cell::new(true), pointer_owned: Cell::new(false),
            actions: [ButtonAction::Activate, ButtonAction::Enter, ButtonAction::Leave, ButtonAction::Pressed, ButtonAction::Released]
                .into_iter().map(|k| (k, ButtonActionSignal { ordinary: Signal::new(), after: Signal::new() })).collect(),
            native_event_window: RefCell::new(None), native_task: RefCell::new(None),
            toggle_visual: RefCell::new(None), toggle_tick: Cell::new(None),
            toggle_manual: Cell::new(false), touch_target: Cell::new(false),
        });
        let button = Self { inner };
        let w = button.widget();
        w.inner.receives_default.set(true);
        w.inner.can_focus.set(true);
        *w.inner.styling.button.borrow_mut() = Some(button.downgrade());
        w.set_button_action_routing(true);
        w.install_button_subtype_metadata(ButtonSubtype::Button);

        let weak = button.downgrade();
        let w2 = weak.clone();
        w.connect_settings_changed(move |_| { if let Some(b) = w2.upgrade() { let _ = b.update_image_visibility(); } }).expect("fresh Button is live");
        let w2 = weak.clone();
        w.set_owned_body_capture(move || w2.upgrade().map(OwnedWidget::new)).expect("fresh Button is live");
        let w2 = weak.clone();
        w.connect_style_updated(move |_| { if let Some(b) = w2.upgrade() { b.refresh_style_image_spacing(); } }).expect("fresh Button is live");
        let w2 = weak.clone();
        w.set_class_activation_callback(Some(Rc::new(move || {
            let Some(b) = w2.upgrade() else { return Ok(false); };
            b.emit_action(ButtonAction::Activate)?;
            Ok(true)
        }))).expect("fresh Button is live");
        w.connect_changed(move |c| { if let Some(b) = weak.upgrade() { b.widget_changed(c); } }).expect("fresh Button is live");

        if label_present { button.install_caption_child().expect("fresh Button caption child"); }
        button
    }

    fn widget_changed(&self, change: &WidgetChange) {
        if matches!(
            change,
            WidgetChange::Destroyed
                | WidgetChange::Visible(PropertyChange { current: false, .. })
                | WidgetChange::ChildVisible(PropertyChange { current: false, .. })
                | WidgetChange::Sensitive(PropertyChange { current: false, .. })
        ) {
            self.cancel_activation();
        }
        if !matches!(change, WidgetChange::Destroyed) { return; }
        if let Some(task) = self.inner.native_task.take() { task.cancel(); }
        drop(self.inner.native_event_window.take());
        self.inner.interaction.set(ButtonInteraction::default());
        let (caption, custom, tree, image) = (
            self.inner.caption.take(), self.inner.custom_child.take(),
            self.inner.content_tree.take(), self.inner.image.take(),
        );
        let objects: Vec<OwnedWidget> = [
            caption.as_ref().map(|c| c.child.object.clone()),
            custom.as_ref().map(|c| c.object.clone()),
            tree.as_ref().map(|t| t.object.clone()),
            image.as_ref().map(|i| i.child.object.clone()),
        ].into_iter().flatten().collect();
        drop((caption, custom, tree, image));
        for object in objects { object.widget_state().destroy(); }
    }

    pub fn widget(&self) -> &WidgetState { &self.inner.text.widget }
    pub fn downgrade(&self) -> WeakButton { crate::handle::RcHandle::downgrade(self) }
    pub fn label(&self) -> String { self.inner.text.get() }
    pub fn label_option(&self) -> Option<String> { self.inner.label_present.get().then(|| self.label()) }
    pub fn use_underline(&self) -> bool { self.inner.use_underline.get() }

    pub fn set_use_underline(&self, enabled: bool) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if self.use_underline() == enabled { return Ok(()); }
        self.inner.use_underline.set(enabled);
        self.install_caption_child()?;
        self.widget().notify_property("use-underline");
        Ok(())
    }

    pub fn focus_on_click(&self) -> bool { self.widget().focus_on_click() }
    pub fn set_focus_on_click(&self, focus_on_click: bool) -> Result<(), WidgetError> {
        self.widget().set_focus_on_click(focus_on_click)?;
        Ok(())
    }

    pub fn relief(&self) -> ButtonRelief {
        match self.widget().get_style_context() {
            Ok(ctx) if ctx.has_class(BUTTON_FLAT_CLASS) => ButtonRelief::None,
            _ => ButtonRelief::Normal,
        }
    }

    pub fn set_relief(&self, requested: ButtonRelief) -> Result<(), WidgetError> {
        let ctx = self.widget().get_style_context().map_err(content_error)?;
        if self.relief() == requested { return Ok(()); }
        if requested.is_flat() { ctx.add_class(BUTTON_FLAT_CLASS).map_err(content_error)?; }
        else { ctx.remove_class(BUTTON_FLAT_CLASS); }
        self.widget().notify_property("relief");
        Ok(())
    }

    fn default_alignment(&self) -> (f32, f32) {
        let indicator_mode = self
            .widget()
            .check_button_owner()
            .is_some_and(|check| check.presentation().draw_indicator);
        if indicator_mode {
            (0.0, 0.5)
        } else {
            (BUTTON_CENTER_ALIGNMENT, BUTTON_CENTER_ALIGNMENT)
        }
    }

    pub fn alignment(&self) -> (f32, f32) {
        if self.inner.alignment_set.get() {
            (self.inner.xalign.get(), self.inner.yalign.get())
        } else {
            self.default_alignment()
        }
    }
    pub fn xalign(&self) -> f32 { self.alignment().0 }
    pub fn yalign(&self) -> f32 { self.alignment().1 }

    pub(crate) fn refresh_default_alignment(&self) {
        if self.widget().is_destroyed() || self.inner.alignment_set.get() {
            return;
        }
        if self.inner.caption_kind.get() == ButtonCaptionKind::Accelerator {
            return;
        }
        let (x, y) = self.default_alignment();
        if let Some(tree) = self.inner.content_tree.borrow().as_ref() {
            tree.root.set(x, y, 0.0, 0.0);
        } else if self.inner.custom_child.borrow().is_none()
            && let Some(label) = self.caption_label()
        {
            label.set_xalign(x);
            label.set_yalign(y);
        }
        let _ = self.widget().queue_resize();
    }

    pub fn set_alignment(&self, xalign: f32, yalign: f32) {
        if self.widget().is_destroyed() { return; }
        self.inner.xalign.set(clamp_unit_f32(xalign));
        self.inner.yalign.set(clamp_unit_f32(yalign));
        self.inner.alignment_set.set(true);
        if let Some(child) = self.get_child() { let _ = self.apply_child_alignment(&child); }
        // gtk_button_set_alignment notifies xalign then yalign inside its own freeze, so yalign emits first.
        let freeze = self.widget().freeze_property_notify();
        self.widget().notify_property("xalign");
        self.widget().notify_property("yalign");
        drop(freeze);
    }

    pub fn set_xalign(&self, xalign: f32) { self.set_alignment(clamp_unit_f32(xalign), self.yalign()); }
    pub fn set_yalign(&self, yalign: f32) { self.set_alignment(self.xalign(), clamp_unit_f32(yalign)); }

    pub fn set_label(&self, label: impl Into<String>) -> Result<(), WidgetError> { self.set_label_value(Some(label.into())) }
    pub fn set_label_option(&self, label: Option<&str>) -> Result<(), WidgetError> { self.set_label_value(label.map(str::to_owned)) }

    fn set_label_value(&self, label: Option<String>) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if label.is_some() && !self.inner.content_allowed.get() { return Err(err_unavailable()); }
        self.inner.label_present.set(label.is_some());
        let current = label.unwrap_or_default();
        let previous = self.inner.text.text.replace(current.clone());
        // Plain captions retain their theme and image layout. Links and accelerators
        // rebuild text-dependent attributes (e.g. the underline byte range).
        if self.inner.caption_kind.get() == ButtonCaptionKind::Label
            && self.inner.label_present.get() && self.inner.caption_visible.get()
            && let Some(caption) = self.caption_label()
        {
            caption.set_label(&current)?;
        } else {
            self.install_caption_child()?;
        }
        self.widget().notify_property("label");
        self.inner.text.changed.emit(&PropertyChange { previous, current });
        Ok(())
    }

    pub fn connect_label_changed(&self, cb: impl Fn(&PropertyChange<String>) + 'static) -> Result<HandlerId, WidgetError> {
        self.widget().connect_live(&self.inner.text.changed, cb)
    }
    pub fn disconnect_label_changed(&self, id: HandlerId) -> bool { self.inner.text.changed.disconnect(id) }

    pub fn connect_clicked(&self, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> {
        self.widget().connect_live(&self.inner.clicked, cb)
    }
    pub fn connect_clicked_after(&self, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> {
        self.widget().connect_live(&self.inner.clicked_after, cb)
    }
    pub fn disconnect_clicked(&self, id: HandlerId) -> bool {
        self.inner.clicked.disconnect(id) || self.inner.clicked_after.disconnect(id)
    }

    pub(crate) fn configure_action_clicked(&self, enabled: bool) {
        if let Some(h) = self.inner.action_clicked_handler.take() { self.inner.clicked_after.disconnect(h); }
        if enabled {
            let weak = self.downgrade();
            let h = self.inner.clicked_after.connect(move |_| {
                if let Some(b) = weak.upgrade() && !b.widget().is_destroyed() {
                    let _ = b.widget().activate_bound_action();
                }
            });
            self.inner.action_clicked_handler.set(Some(h));
        }
    }

    pub fn activate(&self) -> Result<(), WidgetError> {
        self.widget().ensure_interactive()?;
        self.clicked()
    }

    pub fn clicked(&self) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        let normal = self.inner.clicked.snapshot_ids();
        let after = self.inner.clicked_after.snapshot_ids();
        if let Some(class) = self.inner.class.borrow().clone() { class.clicked(self); }
        self.inner.clicked.emit_in(&(), &normal, |_, _| false, || false);
        self.inner.clicked_after.emit_in(&(), &after, |_, _| false, || false);
        Ok(())
    }

    pub fn set_class(&self, class: Option<Rc<dyn ButtonClass>>) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        self.inner.class.replace(class);
        Ok(())
    }

    pub fn disconnect_property_notify(&self, handler: HandlerId) -> bool {
        self.widget().disconnect_notify(handler)
    }

    // --- Interaction & Actions ---

    pub fn interaction(&self) -> ButtonInteraction { self.inner.interaction.get() }

    pub(super) fn interaction_changed(&self, state: ButtonInteraction) {
        if self.inner.interaction.replace(state) == state { return; }
        self.sync_interaction_state_flags(state);
        if !self.widget().is_destroyed() { let _ = self.widget().queue_draw(); }
    }

    fn sync_interaction_state_flags(&self, state: ButtonInteraction) {
        let w = self.widget();
        if w.is_destroyed() || w.menu_item_owner().is_some() { return; }
        let cur = w.get_state_flags();
        let active = (state.pressed && state.inside) || state.activation_deadline.is_some();
        if state.inside != cur.contains(WidgetStateFlags::PRELIGHT) {
            let _ = set_state_flag(w, WidgetStateFlags::PRELIGHT, state.inside);
        }
        if active != cur.contains(WidgetStateFlags::ACTIVE) {
            let _ = set_state_flag(w, WidgetStateFlags::ACTIVE, active);
        }
    }

    pub fn pointer_inside(&self, inside: bool) -> Result<(), WidgetError> {
        let mut state = self.interaction();
        if state.inside != inside {
            state.inside = inside;
            self.interaction_changed(state);
        }
        self.emit_action(if inside { ButtonAction::Enter } else { ButtonAction::Leave })
    }

    pub(crate) fn pressed_default(&self) {
        let mut state = self.interaction();
        if state.activation_deadline.is_none() {
            state.pressed = true;
            self.interaction_changed(state);
        }
    }

    pub(crate) fn released_default(&self) -> Result<(), WidgetError> {
        let mut state = self.interaction();
        if !state.pressed { return Ok(()); }
        state.pressed = false;
        let click = state.inside && self.widget().is_effectively_sensitive() && state.activation_deadline.is_none();
        self.interaction_changed(state);
        if click && !self.widget().is_destroyed() { self.clicked()?; }
        Ok(())
    }

    fn cancel_activation(&self) {
        self.inner.pointer_owned.set(false);
        let (source, grab) = (self.inner.activation_source.take(), self.inner.activation_grab.take());
        let mut state = self.interaction();
        state.activation_deadline = None;
        state.pressed = false;
        self.inner.interaction.set(state);
        self.sync_interaction_state_flags(state);
        drop((source, grab));
        if !self.widget().is_destroyed() { let _ = self.widget().queue_draw(); }
    }

    pub(super) fn finish_activation(&self, click: bool) {
        if self.interaction().activation_deadline.is_none() { return; }
        let (source, grab) = (self.inner.activation_source.take(), self.inner.activation_grab.take());
        let mut state = self.interaction();
        state.activation_deadline = None;
        state.pressed = false;
        drop((source, grab));
        self.interaction_changed(state);
        if click && !self.widget().is_destroyed() { let _ = self.clicked(); }
    }

    pub fn begin_activation(&self) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if !self.widget().get_realized() || self.interaction().activation_deadline.is_some() { return Ok(()); }
        let result = self.start_activation();
        if result.is_err() { self.cancel_activation(); }
        result
    }

    fn start_activation(&self) -> Result<(), WidgetError> {
        let w = self.widget();
        let runtime = w.timer_event_runtime()?;
        let device = runtime.as_ref().and_then(|r| r.get_current_event_device())
            .or_else(|| self.inner.key_device.borrow().clone());
        let keyboard = device.and_then(|d| {
            if d.get_source() == GdkInputSource::Keyboard { Some(d) }
            else { d.get_associated_device().filter(|d| d.get_source() == GdkInputSource::Keyboard) }
        });
        if let Some(device) = keyboard {
            let body = w.capture_owned_body()?.ok_or_else(err_unavailable)?;
            let group = w.input_window_group()?.ok_or_else(err_unavailable)?;
            let id = group.add_owned_device_grab(&body, &device, true).ok().flatten().ok_or_else(err_unavailable)?;
            self.inner.activation_grab.replace(Some(ButtonDeviceGrab { group: group.downgrade(), id, device }));
        }
        let weak = self.downgrade();
        let source = runtime.as_ref()
            .and_then(|r| r.timing_service())
            .and_then(|s| s.upgrade())
            .map(|timing| {
                timing.timeout(BUTTON_ACTIVATION_MILLISECONDS, move || {
                    if let Some(b) = weak.upgrade() { b.finish_activation(true); }
                }).map(|_timer| ButtonActivationSource { _timer }).map_err(content_error)
            })
            .transpose()?;
        self.inner.activation_source.replace(source);
        let mut state = self.interaction();
        state.activation_deadline = Some(state.clock_milliseconds.saturating_add(BUTTON_ACTIVATION_MILLISECONDS));
        state.pressed = true;
        self.interaction_changed(state);
        Ok(())
    }

    pub fn emit_action(&self, action: ButtonAction) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        let signal = &self.inner.actions[&action];
        let (ordinary, after) = (signal.ordinary.snapshot_ids(), signal.after.snapshot_ids());
        match self.inner.class.borrow().clone() {
            Some(class) => match action {
                ButtonAction::Activate => class.activate(self),
                ButtonAction::Enter => class.enter(self),
                ButtonAction::Leave => class.leave(self),
                ButtonAction::Pressed => class.pressed(self),
                ButtonAction::Released => class.released(self),
            },
            None => match action {
                ButtonAction::Activate => { let _ = self.begin_activation(); }
                ButtonAction::Pressed => self.pressed_default(),
                ButtonAction::Released => { let _ = self.released_default(); }
                ButtonAction::Enter | ButtonAction::Leave => {}
            },
        }
        signal.ordinary.emit_in(&(), &ordinary, |_, _| false, || false);
        signal.after.emit_in(&(), &after, |_, _| false, || false);
        Ok(())
    }

    pub fn enter(&self) -> Result<(), WidgetError> { self.emit_action(ButtonAction::Enter) }
    pub fn leave(&self) -> Result<(), WidgetError> { self.emit_action(ButtonAction::Leave) }
    pub fn pressed(&self) -> Result<(), WidgetError> { self.emit_action(ButtonAction::Pressed) }
    pub fn released(&self) -> Result<(), WidgetError> { self.emit_action(ButtonAction::Released) }

    pub fn connect_action(&self, action: ButtonAction, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> {
        self.widget().connect_live(&self.inner.actions[&action].ordinary, cb)
    }
    pub fn connect_action_after(&self, action: ButtonAction, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> {
        self.widget().connect_live(&self.inner.actions[&action].after, cb)
    }
    pub fn disconnect_action(&self, handler: HandlerId) -> bool {
        self.inner.actions.values().any(|s| s.ordinary.disconnect(handler) || s.after.disconnect(handler))
    }

    pub(super) fn retire_action_handlers(&self) {
        self.inner.clicked.disconnect_all();
        self.inner.clicked_after.disconnect_all();
        self.inner.action_clicked_handler.set(None);
        for s in self.inner.actions.values() {
            s.ordinary.disconnect_all();
            s.after.disconnect_all();
        }
    }

    pub(crate) fn set_builtin_input_enabled(&self, enabled: bool) { self.inner.builtin_input.set(enabled); }

    pub(super) fn handle_input(&self, event: &GdkEvent) -> bool {
        if self.widget().is_destroyed() || !self.inner.builtin_input.get() { return false; }
        self.handle_input_event(event).unwrap_or(true)
    }

    fn window_is_focused_for_input(&self) -> bool {
        self.widget().containing_window().ok().flatten().is_none_or(|w| w.is_focused_for_input())
    }

    fn handle_input_event(&self, event: &GdkEvent) -> Result<bool, WidgetError> {
        let w = self.widget();
        let primary = event.get_button() == Some(GDK_BUTTON_PRIMARY);
        match event.get_event_type() {
            GdkEventType::ButtonPress if primary => {
                if !self.window_is_focused_for_input() { return Ok(false); }
                w.ensure_interactive()?;
                if w.focus_on_click() && !w.has_focus() { w.grab_focus()?; }
                w.ensure_interactive()?;
                self.inner.pointer_owned.set(true);
                let mut state = self.interaction();
                state.inside = true;
                self.interaction_changed(state);
                self.emit_action(ButtonAction::Pressed)?;
                Ok(true)
            }
            GdkEventType::ButtonRelease if primary && self.inner.pointer_owned.replace(false) => {
                self.track_pointer(event);
                self.emit_action(ButtonAction::Released)?;
                Ok(true)
            }
            GdkEventType::MotionNotify if self.inner.pointer_owned.get() => {
                self.track_pointer(event);
                Ok(true)
            }
            GdkEventType::EnterNotify | GdkEventType::LeaveNotify => {
                let entering = event.get_event_type() == GdkEventType::EnterNotify;
                if entering && !self.window_is_focused_for_input() { return Ok(false); }
                if matches!(event.payload(), GdkEventPayload::Crossing { detail, .. } if *detail != BUTTON_CROSSING_INFERIOR) {
                    self.pointer_inside(entering)?;
                }
                Ok(false)
            }
            GdkEventType::GrabBroken => {
                self.inner.pointer_owned.set(false);
                let mut state = self.interaction();
                state.pressed = false;
                self.interaction_changed(state);
                Ok(true)
            }
            GdkEventType::KeyPress
                if event.get_state().unwrap_or(0) & BUTTON_INPUT_MODIFIERS == 0
                    && event.get_keyval().is_some_and(|k| k == keyval_from_name("space") || k == keyval_from_name("KP_Space")) =>
            {
                if !self.window_is_focused_for_input() { return Ok(false); }
                w.ensure_interactive()?;
                let prev = self.inner.key_device.replace(event.get_device());
                let res = self.emit_action(ButtonAction::Activate);
                self.inner.key_device.replace(prev);
                res?;
                Ok(true)
            }
            GdkEventType::KeyRelease if self.interaction().activation_deadline.is_some() => {
                self.finish_activation(true);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn track_pointer(&self, event: &GdkEvent) {
        if let Some(p) = event.get_coords() {
            let w = self.widget();
            let mut state = self.interaction();
            state.inside = p.x >= 0.0 && p.y >= 0.0
                && p.x < f64::from(w.allocated_width()) && p.y < f64::from(w.allocated_height());
            self.interaction_changed(state);
        }
    }

    // --- Image & Managed Content ---

    pub fn image(&self) -> Option<Image> { self.inner.image.borrow().as_ref().and_then(|c| c.image.clone()) }
    pub fn image_widget(&self) -> Option<OwnedWidget> { self.inner.image.borrow().as_ref().map(|c| c.child.object.clone()) }
    pub fn get_image(&self) -> Option<OwnedWidget> { self.image_widget() }
    pub fn image_position(&self) -> ButtonImagePosition { self.inner.image_position.get() }
    pub fn always_show_image(&self) -> bool { self.inner.always_show_image.get() }
    pub fn image_spacing(&self) -> u32 { self.inner.image_spacing.get() }

    fn desktop_show_images(&self) -> bool { self.widget().setting_boolean("gtk-button-images", false) }
    fn is_direct_child(&self, w: &WidgetState) -> bool { w.container_parent().is_some_and(|p| p.shares_state_with(self.widget())) }
    fn owns_image_widget(&self, w: &WidgetState) -> bool {
        let mut cur = w.container_parent();
        while let Some(p) = cur {
            if p.shares_state_with(self.widget()) { return true; }
            cur = p.container_parent();
        }
        false
    }

    pub(crate) fn owned_image_children(&self) -> Vec<OwnedWidget> {
        let mut children: Vec<OwnedWidget> = self.get_child().into_iter().collect();
        if !self.inner.content_build.get() && self.inner.content_tree.borrow().is_none()
            && let Some(image) = self.image_widget()
        {
            let st = image.widget_state();
            if self.is_direct_child(&st) && !children.iter().any(|c| c.widget_state().shares_state_with(&st)) {
                children.push(image);
            }
        }
        children
    }

    pub fn set_image(&self, image: Option<&Image>) -> Result<(), WidgetError> {
        self.set_image_widget_content(image.map(|i| OwnedWidget::new(i.clone())).as_ref(), true)
    }
    pub(crate) fn set_auxiliary_image(&self, image: Option<&Image>) -> Result<(), WidgetError> {
        self.set_image_widget_content(image.map(|i| OwnedWidget::new(i.clone())).as_ref(), false)
    }

    fn set_image_widget_content(&self, image: Option<&OwnedWidget>, reconstruct: bool) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if image.is_some() && !self.inner.content_allowed.get() { return Err(err_unavailable()); }
        if let Some(img) = image { img.widget_state().ensure_live()?; }
        let existing = self.image_widget();
        let same = match (&existing, image) {
            (Some(old), Some(new)) => old.widget_state().shares_state_with(&new.widget_state()),
            (None, None) => true,
            _ => false,
        };
        if let Some(old) = &existing {
            let st = old.widget_state();
            if st.has_container_parent() && !self.is_direct_child(&st) { remove_from_container(old)?; }
        }
        if let Some(new) = image {
            let st = new.widget_state();
            if st.has_container_parent() && (!same || !self.owns_image_widget(&st)) { remove_from_container(new)?; }
        }
        let direct = !reconstruct && !self.inner.content_build.get() && !same;
        let removed = direct.then(|| existing.as_ref().map(|o| o.widget_state().prepare_parent_transition(None))).flatten().transpose()?;
        let admitted = direct.then(|| image.map(|n| n.widget_state().prepare_parent_transition(Some(self.widget())))).flatten().transpose()?;
        if reconstruct { self.detach_managed_content(image.is_none() && !self.inner.label_present.get())?; }
        if !same && image.is_some() && self.inner.custom_child.borrow().is_some() {
            self.set_child_content(None)?;
            if self.inner.label_present.get() { self.install_caption_child()?; }
        }
        if !same {
            let child = image.map(|o| self.admit_image(o)).transpose()?;
            drop(self.inner.image.replace(child));
        }
        if reconstruct { self.install_caption_child()?; } else { self.update_image_visibility()?; }
        if let Some(t) = removed { t.publish_now().map_err(content_error)?; }
        if let Some(t) = admitted { t.publish_now().map_err(content_error)?; }
        self.widget().queue_resize_and_draw()?;
        if reconstruct { self.widget().notify_property("image"); }
        Ok(())
    }

    fn admit_owned_child(&self, object: &OwnedWidget, on_change: impl Fn(&Button, &WidgetChange) + 'static) -> Result<OwnedChild, WidgetError> {
        let w = object.widget_state();
        let owner = self.inner.child_owner;
        w.claim_container_parent(owner, self.widget())?;
        let weak = self.downgrade();
        let handler = w.connect_changed(move |c| { if let Some(b) = weak.upgrade() { on_change(&b, c); } })
            .inspect_err(|_| w.release_container_parent(owner))?;
        Ok(OwnedChild { owner, object: object.clone(), handler })
    }

    fn admit_image(&self, object: &OwnedWidget) -> Result<ButtonImageChild, WidgetError> {
        let child = self.admit_owned_child(object, |b, c| {
            if matches!(c, WidgetChange::Destroyed) { drop(b.inner.image.take()); b.widget().notify_property("image"); }
        })?;
        Ok(ButtonImageChild { image: object.downcast_ref::<Image>().cloned(), child })
    }

    pub fn set_image_position(&self, position: ButtonImagePosition) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if self.image_position() == position { return Ok(()); }
        self.inner.image_position.set(position);
        self.install_caption_child()?;
        self.widget().notify_property("image-position");
        Ok(())
    }

    pub fn set_always_show_image(&self, always: bool) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if self.always_show_image() == always { return Ok(()); }
        self.inner.always_show_image.set(always);
        if let Some(img) = self.image_widget() {
            let show = !self.inner.label_present.get() || always || self.desktop_show_images();
            img.widget_state().set_visible(show)?;
        }
        self.widget().notify_property("always-show-image");
        Ok(())
    }

    pub fn set_image_spacing(&self, spacing: u32) {
        if self.widget().is_destroyed() { return; }
        let spacing = spacing.min(i16::MAX as u32);
        self.inner.image_spacing_override.set(Some(spacing));
        self.apply_image_spacing(spacing);
    }

    fn apply_image_spacing(&self, spacing: u32) {
        let stored = spacing.min(i16::MAX as u32) as i32;
        let tree = self.inner.content_tree.borrow().clone();
        let box_differs = tree.as_ref().is_some_and(|t| t.content_box.spacing() != stored as i16);
        if self.image_spacing() == spacing && !box_differs { return; }
        self.inner.image_spacing.set(spacing);
        if let Some(tree) = tree { tree.content_box.set_spacing_raw(stored); }
    }

    fn refresh_style_image_spacing(&self) {
        let spacing = match self.inner.image_spacing_override.get() {
            Some(s) => s,
            None => match self.widget().style_get_property(BUTTON_IMAGE_SPACING_STYLE_PROPERTY) {
                Ok(StyleValue::Number(v)) if (0.0..=f64::from(i32::MAX)).contains(&v) && v.fract() == 0.0 => v as u32,
                _ => return,
            },
        };
        self.apply_image_spacing(spacing);
    }

    fn update_image_visibility(&self) -> Result<(), WidgetError> {
        let Some(image) = self.image_widget() else { return Ok(()); };
        let w = image.widget_state();
        let show = !self.inner.label_present.get() || self.always_show_image() || self.desktop_show_images();
        let freeze = w.freeze_notify();
        w.set_visible(show)?;
        w.set_no_show_all(true)?;
        drop(freeze);
        Ok(())
    }

    // --- Child & Caption Construction ---

    pub fn get_child(&self) -> Option<OwnedWidget> {
        if self.inner.content_build.get() { return None; }
        if let Some(tree) = self.inner.content_tree.borrow().clone() {
            return Some(tree.object.clone()).filter(|r| self.is_direct_child(&r.widget_state()));
        }
        self.inner.custom_child.borrow().as_ref().map(|c| c.object.clone())
            .or_else(|| self.caption_object().filter(|c| self.is_direct_child(&c.widget_state())))
    }

    pub fn set_child(&self, object: Option<&OwnedWidget>) -> Result<Option<OwnedWidget>, WidgetError> {
        self.widget().ensure_live()?;
        self.inner.content_build.set(false);
        let retired = self.set_child_content(object)?;
        self.schedule_native_content();
        Ok(retired)
    }

    fn set_child_content(&self, object: Option<&OwnedWidget>) -> Result<Option<OwnedWidget>, WidgetError> {
        self.widget().ensure_live()?;
        if object.is_some() && !self.inner.content_allowed.get() { return Err(err_unavailable()); }
        if self.get_child().as_ref().zip(object).is_some_and(|(o, n)| o.widget_state().shares_state_with(&n.widget_state())) {
            return Ok(None);
        }
        if object.is_some_and(|o| o.widget_state().has_container_parent()) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
        }
        let retired_root = self.inner.content_tree.borrow().as_ref().map(|t| t.object.clone());
        self.detach_managed_content(false)?;
        let transition = match object {
            Some(o) => {
                self.apply_child_alignment(o)?;
                Some(o.widget_state().prepare_parent_transition(Some(self.widget()))?)
            }
            None => None,
        };
        let admission = object.map(|o| self.admit_custom_child(o)).transpose()?;
        let retired_caption = self.inner.caption.take();
        let retired = self.inner.custom_child.replace(admission);
        let returned = retired_root
            .or_else(|| retired.as_ref().map(|c| c.object.clone()))
            .or_else(|| retired_caption.as_ref().map(|c| c.child.object.clone()));
        if object.is_some() {
            drop(self.inner.image.take());
            self.inner.caption_visible.set(false);
        }
        drop((retired, retired_caption));
        if let Some(t) = transition { t.publish_now().map_err(content_error)?; }
        Ok(returned)
    }

    fn admit_custom_child(&self, object: &OwnedWidget) -> Result<OwnedChild, WidgetError> {
        self.admit_owned_child(object, |b, c| {
            if matches!(c, WidgetChange::Destroyed) { drop(b.inner.custom_child.take()); }
        })
    }

    pub fn allocate_child(&self, allocation: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        if let Some(child) = self.get_child() {
            let w = child.widget_state();
            if w.is_visible() { w.size_allocate_with_baseline(allocation, baseline)?; }
        }
        Ok(())
    }

    pub(crate) fn disable_content(&self) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if self.get_child().is_some() || self.image_widget().is_some() || self.inner.label_present.get() {
            return Err(err_unavailable());
        }
        self.inner.content_allowed.set(false);
        Ok(())
    }

    pub(crate) fn clear_caption(&self) -> Result<(), WidgetError> {
        let retired = self.set_child(None)?;
        self.inner.caption_visible.set(false);
        self.inner.label_present.set(false);
        self.inner.text.text.borrow_mut().clear();
        drop(retired);
        self.widget().queue_resize_and_draw()
    }

    pub(crate) fn use_link_caption(&self, caption: &str) -> Result<(), WidgetError> {
        self.inner.caption_kind.set(ButtonCaptionKind::Link);
        self.set_label(caption)
    }

    pub(crate) fn use_accelerator_caption(&self) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if self.inner.caption_kind.get() != ButtonCaptionKind::Accelerator {
            self.inner.caption_kind.set(ButtonCaptionKind::Accelerator);
            self.install_caption_child()?;
        }
        Ok(())
    }

    pub(crate) fn caption_object(&self) -> Option<OwnedWidget> { self.inner.caption.borrow().as_ref().map(|c| c.child.object.clone()) }
    pub fn caption_label(&self) -> Option<Label> { self.inner.caption.borrow().as_ref().map(|c| c.label.clone()) }
    fn caption_is_visible(&self) -> bool {
        self.inner.caption_visible.get()
            && self.caption_object().is_some_and(|o| is_shown(&o.widget_state()))
            && self.caption_label().is_some_and(|l| is_shown(l.widget()))
    }

    fn bind_content_direction(&self, widget: &WidgetState) -> Result<(), WidgetError> {
        let defaults = self.widget().inner.direction_defaults.borrow().clone();
        widget.bind_direction_defaults(defaults.as_ref())?;
        widget.set_direction(self.widget().inner.direction.get())
    }

    fn apply_child_alignment(&self, object: &OwnedWidget) -> Result<(), WidgetError> {
        if !self.inner.alignment_set.get() { return Ok(()); }
        let (x, y) = self.alignment();
        let align_label = |label: &Label| -> Result<(), WidgetError> { label.set_xalign(x); label.set_yalign(y); Ok(()) };
        let mut class = Some(object.widget_state().style_class());
        while let Some(meta) = class {
            match meta.get_type_name().as_str() {
                "GtkLabel" => return with_alignment_body::<Label>(object, align_label),
                "GtkAccelLabel" => return with_alignment_body::<AcceleratorLabel>(object, |c| align_label(&c.label())),
                "GtkImage" => return with_alignment_body::<Image>(object, |img| {
                    let h = ImageAlign::from_fraction(x).map_err(content_error)?;
                    let v = ImageAlign::from_fraction(y).map_err(content_error)?;
                    img.set_alignment(h, v).map(drop).map_err(content_error)
                }),
                "GtkAlignment" => return with_alignment_body::<Alignment>(object, |al| {
                    let scale = |n| match al.get_property(n) {
                        Ok(AlignmentValue::Fraction(v)) => Ok(v),
                        _ => Err(err_unavailable()),
                    };
                    al.set(x, y, scale("xscale")?, scale("yscale")?);
                    Ok(())
                }),
                "GtkArrow" => return with_alignment_body::<Arrow>(object, |a| { a.misc().set_alignment(x, y); Ok(()) }),
                "GtkMisc" => return with_alignment_body::<Misc>(object, |m| { m.set_alignment(x, y); Ok(()) }),
                _ => class = meta.0.parent.clone(),
            }
        }
        Ok(())
    }

    fn install_caption_child(&self) -> Result<(), WidgetError> {
        self.try_install_caption_child().map_err(|e| e.to_widget_error())
    }

    fn try_install_caption_child(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let has_content = self.inner.label_present.get() || self.inner.image.borrow().is_some();
        if !self.inner.content_allowed.get() {
            return if has_content { Err(err_unavailable()) } else { Ok(()) };
        }
        if !has_content { return self.install_managed_content(); }
        self.inner.content_build.set(true);
        let result = self.build_caption();
        self.inner.content_build.set(false);
        result
    }

    fn build_caption(&self) -> Result<(), ToolkitError> {
        self.detach_managed_content(false)?;
        if self.inner.custom_child.borrow().is_some() { self.set_child_content(None)?; }
        let text = self.label();
        let has_image = self.inner.image.borrow().is_some();
        if !self.inner.label_present.get() && has_image {
            drop(self.inner.caption.take());
            self.inner.caption_visible.set(false);
            self.update_image_visibility()?;
            self.install_managed_content()?;
            self.widget().queue_resize_and_draw()?;
            return Ok(());
        }
        let underline = self.use_underline();
        let accelerator = self.inner.caption_kind.get() == ButtonCaptionKind::Accelerator;
        if accelerator {
            let existing = self.caption_object();
            if let (Some(object), Some(caption)) = (&existing, existing.as_ref().and_then(|o| o.downcast_ref::<AcceleratorLabel>())) {
                let label = caption.label();
                if label.label() != text { label.set_label(&text)?; }
                if label.use_underline() != underline { label.set_use_underline(underline)?; }
                let pres = object.widget_state();
                let transition = match pres.container_parent() {
                    None => {
                        let t = (!has_image).then(|| pres.prepare_parent_transition(Some(self.widget()))).transpose()?;
                        pres.claim_container_parent(self.inner.child_owner, self.widget())?;
                        t
                    }
                    Some(p) if p.shares_state_with(self.widget()) => None,
                    Some(_) => return Err(err_unavailable()),
                };
                self.inner.caption_visible.set(true);
                if let Some(t) = transition { t.publish_now().map_err(content_error)?; }
                return self.finish_caption_install();
            }
        }
        let (label, object) = if accelerator {
            let caption = AcceleratorLabel::new(&text, AcceleratorPolicy::default()).map_err(content_error)?;
            caption.set_accel_widget(Some(self.widget())).map_err(content_error)?;
            (caption.label(), OwnedWidget::new(caption))
        } else {
            let label = Label::new(text);
            (label.clone(), OwnedWidget::new(label))
        };
        let pres = object.widget_state();
        if accelerator {
            label.set_xalign(0.0);
            label.set_yalign(0.5);
            pres.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
        }
        self.bind_content_direction(&pres)?;
        if !has_image {
            if self.inner.alignment_set.get() {
                self.apply_child_alignment(&object)?;
            } else if !accelerator {
                let (x, y) = self.default_alignment();
                label.set_xalign(x);
                label.set_yalign(y);
            }
        }
        label.set_use_underline(underline)?;
        if self.inner.caption_kind.get() == ButtonCaptionKind::Link {
            crate::link_button::style_caption(&label)?;
        }
        label.set_mnemonic_widget(Some(self.widget()))?;
        pres.set_alignment(WidgetLayoutAxis::Vertical, if accelerator { WidgetAlignment::Center } else { WidgetAlignment::Baseline });
        pres.set_visible(true)?;
        let transition = (!has_image).then(|| pres.prepare_parent_transition(Some(self.widget()))).transpose()?;
        let weak = self.downgrade();
        let content = label.connect_changed(move |_| { if let Some(b) = weak.upgrade() { b.caption_label_changed(); } });
        let child = self.admit_owned_child(&object, |b, c| b.caption_widget_changed(matches!(c, WidgetChange::Destroyed)))
            .inspect_err(|_| { label.disconnect_changed(content); })?;
        let retired_custom = self.inner.custom_child.take();
        let retired = self.inner.caption.replace(Some(ButtonCaptionChild { label, child, content }));
        self.inner.caption_visible.set(true);
        if let Some(t) = transition { t.publish_now().map_err(content_error)?; }
        drop((retired, retired_custom));
        self.finish_caption_install()
    }

    fn finish_caption_install(&self) -> Result<(), ToolkitError> {
        if let Some(caption) = self.caption_label() { caption.synchronize_mnemonic_registration()?; }
        self.update_image_visibility()?;
        self.install_managed_content()?;
        self.widget().queue_resize_and_draw()?;
        Ok(())
    }

    fn caption_label_changed(&self) {
        if self.inner.caption_kind.get() == ButtonCaptionKind::Accelerator
            && let Some(label) = self.caption_label()
        {
            *self.inner.text.text.borrow_mut() = label.label();
            self.inner.use_underline.set(label.use_underline());
        }
        let _ = self.widget().queue_resize();
    }

    fn caption_widget_changed(&self, destroyed: bool) {
        if destroyed {
            self.inner.caption_visible.set(false);
            drop(self.inner.caption.take());
        }
        if !self.widget().is_destroyed() { let _ = self.widget().queue_resize(); }
    }

    fn detach_managed_content(&self, keep_root: bool) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if let Some(img) = self.image_widget() {
            let st = img.widget_state();
            if st.has_container_parent() && !self.is_direct_child(&st) { remove_from_container(&img)?; }
        }
        let Some(tree) = self.inner.content_tree.borrow().clone().filter(|_| !keep_root) else { return Ok(()); };
        if self.inner.caption_kind.get() == ButtonCaptionKind::Accelerator
            && let Some(cap) = self.caption_object()
        {
            let st = cap.widget_state();
            if st.has_container_parent() && !self.is_direct_child(&st) { remove_from_container(&cap)?; }
        }
        drop(self.inner.content_tree.take());
        let root = tree.root.widget();
        if self.is_direct_child(&root) {
            let t = root.prepare_parent_transition(None)?;
            root.release_container_parent(tree.owner);
            t.publish_now().map_err(content_error)?;
        }
        Ok(())
    }

    fn install_managed_content(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let image = self.image_widget();
        if image.is_some() { self.refresh_style_image_spacing(); }
        let ctx = self.widget().get_style_context().map_err(content_error)?;
        ctx.remove_class("image-button");
        ctx.remove_class("text-button");
        let Some(image) = image else {
            self.inner.content_build.set(false);
            if self.inner.label_present.get() { ctx.add_class("text-button").map_err(content_error)?; }
            self.schedule_native_content();
            return Ok(());
        };
        let pos = self.image_position();
        let orientation = if matches!(pos, ButtonImagePosition::Left | ButtonImagePosition::Right) {
            BoxOrientation::Horizontal
        } else {
            BoxOrientation::Vertical
        };
        let spacing = i32::try_from(self.image_spacing()).map_err(content_error)?;
        let content_box = WidgetBox::new_with_spacing(orientation, spacing).map_err(content_error)?;
        let (x, y) = self.alignment();
        let root = Alignment::new(x, y, 0.0, 0.0).map_err(content_error)?;
        let root_w = root.widget();
        self.bind_content_direction(&root_w)?;
        self.bind_content_direction(&content_box.widget())?;
        root_w.hide()?;
        content_box.widget().hide()?;
        let weak = self.downgrade();
        let box_handler = content_box.connect_changed(move |c| {
            if !matches!(c.kind, WidgetBoxChangeKind::Allocated) && let Some(b) = weak.upgrade() {
                let _ = b.widget().queue_resize();
            }
        });
        let weak = self.downgrade();
        let root_handler = root_w.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) && let Some(b) = weak.upgrade() {
                drop(b.inner.content_tree.take());
            }
        }).inspect_err(|_| { content_box.disconnect_changed(box_handler); })?;
        let owner = OwnerId::new();
        let tree = Rc::new(ButtonContentTree {
            owner, object: OwnedWidget::new(root.clone()), root, content_box, root_handler, box_handler,
        });
        drop(self.inner.content_tree.replace(Some(tree.clone())));
        let t = root_w.prepare_parent_transition(Some(self.widget()))?;
        root_w.claim_container_parent(owner, self.widget())?;
        t.publish_now().map_err(content_error)?;
        tree.root.set_child(Some(OwnedWidget::new(tree.content_box.clone()))).map_err(content_error)?;
        let baseline = |w: &WidgetState| w.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Baseline);
        baseline(&image.widget_state());
        baseline(&tree.content_box.widget());
        baseline(&root_w);
        let leading = matches!(pos, ButtonImagePosition::Left | ButtonImagePosition::Top);
        let pack = |obj: &OwnedWidget, start: bool| -> Result<(), WidgetError> {
            obj.widget_state().release_container_parent(self.inner.child_owner);
            if start { tree.content_box.pack_start(obj.clone(), false, false, 0) }
            else { tree.content_box.pack_end(obj.clone(), false, false, 0) }
            .map(drop).map_err(content_error)
        };
        pack(&image, leading)?;
        match self.caption_object() {
            Some(cap) => { baseline(&cap.widget_state()); pack(&cap, !leading)?; }
            None => { ctx.add_class("image-button").map_err(content_error)?; }
        }
        self.inner.content_build.set(false);
        root_w.show_all()?;
        self.schedule_native_content();
        Ok(())
    }

    // --- Native Event Window & Lifecycle ---

    fn native_content_context(&self) -> Option<MainContext> {
        if let Ok(Some(r)) = self.widget().current_event_runtime() { return Some(r.context()); }
        self.widget().containing_window().ok().flatten().and_then(|w| w.widget_work_context())
    }

    fn schedule_native_content(&self) {
        if self.widget().is_destroyed() || !self.widget().get_mapped() { return; }
        let children: Vec<OwnedWidget> = self.owned_image_children().into_iter().filter(|c| {
            let w = c.widget_state();
            is_shown(&w) && !w.get_mapped()
        }).collect();
        if children.is_empty() { return; }
        let Some(context) = self.native_content_context() else { return; };
        if let Some(task) = self.inner.native_task.take() { task.cancel(); }
        let weak = self.downgrade();
        let id = context.spawn_local(async move {
            for child in children {
                if !weak.upgrade().is_some_and(|b| b.widget().get_mapped()) { return; }
                let _ = child.widget_state().map().await;
            }
        });
        self.inner.native_task.replace(Some(WidgetNativeTask { context: context.downgrade(), id }));
    }

    pub fn get_event_window(&self) -> Option<GdkWindow> {
        self.inner.native_event_window.borrow().as_ref().map(|e| e.window.clone())
    }

    fn event_window(&self) -> Result<GdkWindow, ToolkitError> {
        self.get_event_window().ok_or_else(err_missing_win)
    }

    pub(super) fn realize_event_window(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        w.ensure_live()?;
        if w.get_has_window() || self.inner.native_event_window.borrow().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window"));
        }
        let parent = w.get_parent_window()?.ok_or_else(err_missing_win)?;
        w.set_realized(true)?;
        let res = w.set_window(Some(parent.clone())).and_then(|()| {
            let events = w.get_events().union(BUTTON_NATIVE_CORE_EVENTS);
            let backend = parent.native_display();
            let created = backend.worker()
                .wait_native(backend.create_child_logical(&parent, w.allocation(), events, true))
                .map_err(worker_error)??;
            self.inner.native_event_window.replace(Some(ButtonEventWindow { window: created.window.clone() }));
            w.register_window(created.window)
        });
        if res.is_err() {
            drop(self.inner.native_event_window.take());
            let _ = w.set_window(None);
            let _ = w.set_realized(false);
        }
        res
    }

    pub(super) async fn map_event_window(&self) -> Result<Option<X11Request>, ToolkitError> {
        let window = self.event_window()?;
        self.widget().set_mapped(true)?;
        let mut first = None;
        for child in self.owned_image_children() {
            let c = child.widget_state();
            if c.is_visible() && c.is_child_visible() && !c.get_mapped() {
                first = first.or(c.map().await?);
            }
        }
        window.show().await?;
        Ok(first)
    }

    pub(super) async fn unmap_event_window(&self) -> Result<Option<X11Request>, ToolkitError> {
        let window = self.event_window()?;
        if let Some(task) = self.inner.native_task.take() { task.cancel(); }
        let request = window.hide().await?;
        let mut state = self.interaction();
        state.inside = false;
        state.pressed = false;
        self.inner.interaction.set(state);
        self.sync_interaction_state_flags(state);
        self.widget().set_mapped(false)?;
        for child in self.owned_image_children() { child.widget_state().unmap().await?; }
        Ok(Some(request))
    }

    pub(super) async fn unrealize_event_window(&self) -> Result<Option<X11Request>, ToolkitError> {
        let window = self.event_window()?;
        self.finish_activation(false);
        let w = self.widget();
        if w.owns_registered_window(&window) { w.unregister_window(&window)?; }
        let destroyed = window.destroy().await?;
        drop(self.inner.native_event_window.take());
        let request = w.unrealize_window_default().await?;
        Ok(destroyed.or(request))
    }

    fn configure_event_window(&self, g: GdkRectangle) -> Result<(), ToolkitError> {
        let window = self.event_window()?;
        window.native_display().worker()
            .wait_native(window.move_resize(f64::from(g.x), f64::from(g.y), f64::from(g.width), f64::from(g.height)))
            .map_err(worker_error)??;
        Ok(())
    }

    fn face_style(&self) -> Result<CssComputedStyle, ToolkitError> {
        let style = self.widget().get_style_context()
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {:?}", Box::new(e))))?
            .capture().map_err(class_error)?.computed();
        Ok(style)
    }

    // Composite controls supply their own content (e.g. a combo cell and
    // chevron). Reuse a captured layout style when one is already available.
    pub(crate) fn paint_face(
        &self, ctx: &WidgetDrawContext, frame: PixelRect, captured: Option<&CssComputedStyle>,
    ) -> Result<(), ToolkitError> {
        let resolved;
        let style = match captured {
            Some(style) => style,
            None => {
                resolved = self.face_style()?;
                &resolved
            }
        };
        let w = self.widget();
        if w.get_state_flags().contains(WidgetStateFlags::SELECTED)
            && (self.image_widget().is_some() || w.name().as_deref() == Some("placeRow") || w.get_style_context()?.has_class("app-row"))
            && w.paint_object_selection(ctx, frame)? { return Ok(()); }
        crate::css_paint::paint_css_box(style, ctx, frame).map_err(class_error)
    }

    fn layout(&self) -> Result<ButtonLayout, ToolkitError> {
        let child = self.get_child();
        let managed = self.inner.content_tree.borrow().is_some();
        let style = self.face_style()?;
        let custom = self.inner.custom_child.borrow().is_some();
        let child_visible = child.as_ref().is_some_and(|c| {
            let w = c.widget_state();
            w.is_visible() && w.is_child_visible() && (managed || custom || self.caption_is_visible())
        });
        let image = self.image_widget().filter(|i| {
            let w = i.widget_state();
            !managed && is_shown(&w) && self.owns_image_widget(&w)
        });
        let menu_item = self.widget().menu_item_owner().as_ref().map(MenuItemLayoutCapture::capture).transpose()?;
        let model = self.widget().model_button_owner().as_ref().map(ModelButtonLayout::capture).transpose()?.flatten();
        let check = match (&menu_item, &model, self.widget().check_button_owner()) {
            (None, None, Some(owner)) => CheckButtonLayout::capture(&owner)?,
            _ => None,
        };
        let classic_toggle = menu_item.is_none()
            && model.is_none()
            && check.is_none()
            && self.uses_classic_toggle_chrome();
        Ok(ButtonLayout {
            child, child_visible, image, managed, style, menu_item, model, check,
            position: self.image_position(), spacing: self.image_spacing(),
            classic_toggle, touch_target: self.inner.touch_target.get(),
        })
    }

    pub(crate) fn is_classic_toggle_owner(&self) -> bool {
        self.inner.toggle_visual.borrow().is_some()
    }

    pub(crate) fn disable_classic_toggle_chrome(&self) {
        self.inner.toggle_visual.replace(None);
    }

    pub(crate) fn uses_classic_toggle_chrome(&self) -> bool {
        if self.inner.toggle_visual.borrow().is_none() || self.relief() == ButtonRelief::None {
            return false;
        }
        if let Ok(ctx) = self.widget().get_style_context() {
            for cls in [
                BUTTON_FLAT_CLASS,
                "titlebutton",
                "suggested-action",
                "warning-action",
                "destructive-action",
            ] {
                if ctx.has_class(cls) {
                    return false;
                }
            }
        }
        true
    }

    fn sync_toggle_visual(&self, allow_animation: bool) {
        let mut slot = self.inner.toggle_visual.borrow_mut();
        let Some(visual) = slot.as_mut() else { return; };
        let flags = self.widget().get_state_flags();
        let changed = visual.sync_flags(flags, allow_animation);
        let animating = visual.is_animating();
        drop(slot);
        if changed {
            let _ = self.widget().queue_draw();
        }
        self.inner.toggle_manual.set(false);
        if !animating {
            if let Some(id) = self.inner.toggle_tick.take() {
                self.widget().remove_tick_callback(id);
            }
            return;
        }
        // The toplevel normally owns the frame clock. Reuse our callback when
        // a hover, press or reversal arrives during the checked transition.
        if self.inner.toggle_tick.get().is_none()
            && matches!(self.widget().bound_frame_clock(), Ok(Some(_)))
        {
            let weak = self.downgrade();
            let last_ms = Cell::new(None::<u64>);
            let id = self.widget().add_tick_callback(move |tick| {
                let Some(btn) = weak.upgrade() else { return false; };
                let now_ms = (tick.clock.get_frame_time().unwrap_or(0).max(0) as u64) / 1000;
                let dt = match last_ms.replace(Some(now_ms)) {
                    Some(prev) => now_ms.saturating_sub(prev).clamp(1, 100) as f32,
                    None => 16.0,
                };
                let still = {
                    let mut slot = btn.inner.toggle_visual.borrow_mut();
                    slot.as_mut().is_some_and(|v| v.step(dt))
                };
                if !still { btn.inner.toggle_tick.set(None); }
                let _ = btn.widget().queue_draw();
                still
            });
            self.inner.toggle_tick.set(id.ok());
        }
    }
}

fn with_alignment_body<T: WidgetObject>(
    object: &OwnedWidget,
    op: impl FnOnce(&T) -> Result<(), WidgetError>,
) -> Result<(), WidgetError> {
    if let Some(typed) = object.downcast_ref::<T>() { return op(typed); }
    let body = object.widget_state().capture_typed_owned_body::<T>()?.ok_or_else(err_unavailable)?;
    op(body.downcast_ref::<T>().ok_or_else(err_unavailable)?)
}

// --- Default Button WidgetClass (measure / allocate / draw) ---

struct ButtonWidgetClass(Weak<ButtonInner>);

struct ButtonLayout {
    child: Option<OwnedWidget>,
    child_visible: bool,
    image: Option<OwnedWidget>,
    managed: bool,
    style: CssComputedStyle,
    menu_item: Option<MenuItemLayoutCapture>,
    model: Option<ModelButtonLayout>,
    check: Option<CheckButtonLayout>,
    position: ButtonImagePosition,
    spacing: u32,
    classic_toggle: bool,
    touch_target: bool,
}

fn pixel_rect(r: GdkRectangle) -> Result<PixelRect, ToolkitError> {
    let ext = |v: i32| u32::try_from(v).map_err(|_| err_invalid_req());
    PixelRect::new(i64::from(r.x), i64::from(r.y), ext(r.width)?, ext(r.height)?).map_err(class_error)
}

fn event_window_geometry(r: GdkRectangle, m: CssInsets) -> Result<GdkRectangle, ToolkitError> {
    (|| {
        Some(GdkRectangle {
            x: r.x.checked_add(m.left)?,
            y: r.y.checked_add(m.top)?,
            width: r.width.checked_sub(m.left)?.checked_sub(m.right).filter(|w| *w > 0)?,
            height: r.height.checked_sub(m.top)?.checked_sub(m.bottom).filter(|h| *h > 0)?,
        })
    })().ok_or_else(err_invalid_req)
}

impl ButtonLayout {
    fn insets(&self) -> Result<[i32; 4], ToolkitError> {
        let s = &self.style;
        let edges = match &self.menu_item {
            Some(mi) => { let i = mi.root_insets(s.clone())?; [i.left, i.top, i.right, i.bottom].map(i64::from) }
            None => [(s.padding.left, s.margin.left), (s.padding.top, s.margin.top),
                     (s.padding.right, s.margin.right), (s.padding.bottom, s.margin.bottom)]
                .map(|(p, m)| i64::from(p) + i64::from(m) + i64::from(s.border_width)),
        };
        let mut out = [0; 4];
        for (dst, v) in out.iter_mut().zip(edges) { *dst = i32::try_from(v).map_err(|_| err_invalid_req())?; }
        Ok(out)
    }

    fn horizontal_image(&self) -> bool {
        matches!(self.position, ButtonImagePosition::Left | ButtonImagePosition::Right)
    }

    fn child_measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        match &self.child {
            Some(c) if self.child_visible => c.widget_state().preferred_axis(axis, for_size),
            _ => Ok(WidgetAxisSize { minimum: 0, natural: 0 }),
        }
    }

    fn image_measurement(&self) -> Result<Option<BoxMeasurement>, ToolkitError> {
        let Some(img) = &self.image else { return Ok(None); };
        let (min, nat) = img.widget_state().get_preferred_size()?;
        let req = |a: i32, b: i32| {
            RequestedSize::new(u32::try_from(a).map_err(|_| err_invalid_req())?, u32::try_from(b).map_err(|_| err_invalid_req())?)
                .map_err(|_| err_invalid_req())
        };
        Ok(Some(BoxMeasurement { horizontal: req(min.width, nat.width)?, vertical: req(min.height, nat.height)? }))
    }

    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        if for_size < -1 { return Err(err_invalid_req()); }
        let [left, top, right, bottom] = self.insets()?;
        let h_in = left.checked_add(right).ok_or_else(err_invalid_req)?;
        let v_in = top.checked_add(bottom).ok_or_else(err_invalid_req)?;
        let (along, across, css_min) = match axis {
            WidgetLayoutAxis::Horizontal => (h_in, v_in, self.style.minimum_width),
            WidgetLayoutAxis::Vertical => (v_in, h_in, self.style.minimum_height),
        };
        let css_min = i32::try_from(css_min).map_err(|_| err_invalid_req())?;
        let finish = |v: i32| v.max(css_min).checked_add(along).ok_or_else(err_invalid_req);
        let finish_pair = |c: WidgetAxisSize| Ok(WidgetAxisSize { minimum: finish(c.minimum)?, natural: finish(c.natural)? });
        let inner_size = |occ: i32| if for_size < 0 { -1 } else { for_size.saturating_sub(across).saturating_sub(occ).max(0) };

        if let Some(mi) = &self.menu_item {
            let child = self.child_measure(axis, mi.child_constraint(axis, inner_size(0))?)?;
            return finish_pair(if self.child_visible { mi.measure(axis, child)? } else { child });
        }
        if let Some(model) = &self.model {
            return finish_pair(model.measure(axis, inner_size(0), self.child_visible, |s| self.child_measure(axis, s))?);
        }
        if let Some(check) = &self.check {
            return finish_pair(check.measure(axis, inner_size(0), self.child_visible, |s| self.child_measure(axis, s))?);
        }
        let image = self.image_measurement()?;
        let sum_axis = self.horizontal_image() == (axis == WidgetLayoutAxis::Horizontal);
        let gap = if image.is_some() && self.child_visible { i32::try_from(self.spacing).map_err(|_| err_invalid_req())? } else { 0 };
        let img_axis = image.as_ref().map(|i| match axis {
            WidgetLayoutAxis::Horizontal => i.horizontal,
            WidgetLayoutAxis::Vertical => i.vertical,
        });
        let occupied = match &image {
            Some(i) if !sum_axis => {
                let cross = match axis { WidgetLayoutAxis::Horizontal => i.vertical.natural(), WidgetLayoutAxis::Vertical => i.horizontal.natural() };
                i32::try_from(cross).ok().and_then(|c| c.checked_add(gap)).ok_or_else(err_invalid_req)?
            }
            _ => 0,
        };
        let child = self.child_measure(axis, inner_size(occupied))?;
        let combine = |c: i32, img: u32| -> Result<i32, ToolkitError> {
            let img = i32::try_from(img).map_err(|_| err_invalid_req())?;
            let v = if sum_axis && img_axis.is_some() { c.checked_add(img).and_then(|v| v.checked_add(gap)) } else { Some(c.max(img)) };
            finish(v.ok_or_else(err_invalid_req)?)
        };
        let touch_min = if self.classic_toggle && self.touch_target {
            i32::try_from(TOGGLE_TOUCH_TARGET_PX).map_err(|_| err_invalid_req())?
        } else {
            0
        };
        Ok(WidgetAxisSize {
            minimum: combine(child.minimum, img_axis.map_or(0, |s| s.minimum()))?.max(touch_min),
            natural: combine(child.natural, img_axis.map_or(0, |s| s.natural()))?.max(touch_min),
        })
    }

    fn allocate(&self, button: &Button, rect: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let [left, top, right, bottom] = self.insets()?;
        let inner = GdkRectangle {
            x: rect.x.checked_add(left).ok_or_else(err_invalid_req)?,
            y: rect.y.checked_add(top).ok_or_else(err_invalid_req)?,
            width: rect.width.saturating_sub(left).saturating_sub(right).max(0),
            height: rect.height.saturating_sub(top).saturating_sub(bottom).max(0),
        };
        let visible_child = self.child.as_ref().filter(|_| self.child_visible).map(OwnedWidget::widget_state);
        if let Some(mi) = &self.menu_item {
            if let Some(child) = &self.child {
                let geom = mi.geometry(inner)?;
                mi.allocate_arrow(&geom)?;
                child.widget_state().size_allocate_with_baseline(geom.child, baseline)?;
            }
            mi.allocate_toggle(rect, inner)?;
            let clip = mi.allocation_clip(self.style.clone(), rect, visible_child.as_ref().map(WidgetState::clip))?;
            button.widget().set_allocation_clip(clip)?;
            return Ok(());
        }
        if let Some(model) = &self.model {
            return model.allocate(button.widget(), rect, inner, baseline, visible_child.as_ref());
        }
        if let Some(check) = &self.check {
            return check.allocate(button.widget(), rect, inner, baseline, visible_child.as_ref());
        }
        let fill_child = self.image.is_none()
            && !button.inner.alignment_set.get()
            && button.inner.custom_child.borrow().is_some()
            && self.child.as_ref().is_some_and(|c| c.widget_state().horizontal_expand());
        if self.managed || fill_child {
            if let Some(c) = visible_child { c.size_allocate_with_baseline(inner, baseline)?; }
            return Ok(());
        }
        let image = self.image_measurement()?;
        let horiz = self.child_measure(WidgetLayoutAxis::Horizontal, -1)?;
        let occupied = match &image {
            Some(i) if self.horizontal_image() => {
                let gap = if self.child_visible { self.spacing } else { 0 };
                i32::try_from(i.horizontal.natural().saturating_add(gap)).map_err(|_| err_invalid_req())?
            }
            _ => 0,
        };
        let vert = self.child_measure(WidgetLayoutAxis::Vertical, inner.width.saturating_sub(occupied).max(0))?;
        let req = |s: WidgetAxisSize| RequestedSize::new(s.minimum as u32, s.natural as u32).map_err(|_| err_invalid_req());
        let caption = BoxMeasurement { horizontal: req(horiz)?, vertical: req(vert)? };
        let cap_vis = if button.inner.custom_child.borrow().is_some() {
            self.child.as_ref().is_some_and(|c| { let w = c.widget_state(); w.is_visible() && w.is_child_visible() })
        } else {
            button.caption_is_visible()
        };
        let (cap_rect, img_rect) = content_geometry(
            pixel_rect(inner)?, caption, image, cap_vis, self.position, self.spacing, button.alignment(), button.widget().direction(),
        ).map_err(class_error)?;
        let alloc = |w: &WidgetState, pr: PixelRect, bl: i32| -> Result<(), ToolkitError> {
            let r = GdkRectangle {
                x: i32::try_from(pr.x()).map_err(|_| err_invalid_req())?,
                y: i32::try_from(pr.y()).map_err(|_| err_invalid_req())?,
                width: i32::try_from(pr.width().max(1)).map_err(|_| err_invalid_req())?,
                height: i32::try_from(pr.height().max(1)).map_err(|_| err_invalid_req())?,
            };
            w.size_allocate_with_baseline(r, bl).map(drop)
        };
        if let (Some(img), Some(r)) = (&self.image, img_rect) {
            alloc(&img.widget_state(), r, NO_WIDGET_BASELINE)?;
        }
        if let (Some(child), Some(r)) = (&self.child, cap_rect.filter(|_| self.child_visible)) {
            let bl = if baseline < 0 {
                baseline
            } else {
                baseline.saturating_sub(i32::try_from(r.y() - i64::from(rect.y)).map_err(|_| err_invalid_req())?)
            };
            alloc(&child.widget_state(), r, bl)?;
        }
        if self.classic_toggle {
            let pad = TOGGLE_CLIP_EXPANSION_PX;
            let expanded = GdkRectangle {
                x: rect.x.saturating_sub(pad),
                y: rect.y.saturating_sub(pad),
                width: rect.width.saturating_add(pad * 2),
                height: rect.height.saturating_add(pad * 2),
            };
            button.widget().set_allocation_clip(expanded)?;
        }
        Ok(())
    }

    fn draw(&self, button: &Button, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let alloc = button.widget().allocation();
        let bounds = pixel_rect(alloc)?;
        let clip_bounds = if self.menu_item.is_some() || self.check.is_some() || self.classic_toggle {
            pixel_rect(button.widget().clip())?
        } else {
            bounds
        };
        let Some(clip) = draw.context.clip.intersection(clip_bounds) else { return Ok(()); };
        if bounds.is_empty() { return Ok(()); }
        let ctx = WidgetDrawContext { clip, ..draw.context.clone() };
        let mut content_dy = 0_i64;
        if let Some(frame) = event_window_geometry(alloc, self.style.margin).ok().map(pixel_rect).transpose()? {
            let special_face = self.classic_toggle.then(|| {
                let flags = button.widget().get_state_flags();
                let visual = {
                    let mut slot = button.inner.toggle_visual.borrow_mut();
                    let v = slot.get_or_insert_with(|| ToggleVisualState::new(flags.contains(WidgetStateFlags::CHECKED)));
                    // A static render has no next tick. Show the requested face
                    // immediately unless the caller explicitly stepped the animation.
                    if !v.is_animating() || (!button.inner.toggle_manual.get()
                        && (button.inner.toggle_tick.get().is_none()
                            || !matches!(button.widget().bound_frame_clock(), Ok(Some(_)))))
                    {
                        v.sync_flags(flags, false);
                    }
                    *v
                };
                // MenuButton and ToggleButton use the ordinary Button at rest.
                // Preserve the animated painter until the last transition frame.
                (visual.is_animating() || visual.checked_progress() > 0.0
                    || visual.hover_progress() > 0.0 || visual.press_progress() > 0.0
                    || flags.contains(WidgetStateFlags::FOCUSED))
                    .then_some((flags, visual))
            }).flatten();
            if let Some((flags, visual)) = special_face {
                content_dy = paint_classic_toggle_button(&ctx, frame, flags, &visual, &ToggleStyle::current())?;
            } else {
                let class = button.inner.class.borrow().clone();
                if !class.map(|c| c.draw_face(button, &ctx, frame)).transpose()?.unwrap_or(false) {
                    button.paint_face(&ctx, frame, Some(&self.style))?;
                }
            }
        }
        let content_ctx = if content_dy != 0 {
            ctx.translated(0, content_dy).map_err(class_error)?
        } else {
            ctx
        };
        if let Some(mi) = &self.menu_item { mi.draw(&content_ctx, alloc)?; }
        else if let Some(model) = &self.model { model.draw(&content_ctx)?; }
        else if let Some(check) = &self.check { check.draw(&content_ctx)?; }
        else if let Some(img) = &self.image { img.widget_state().draw(&content_ctx)?; }
        if let Some(child) = self.child.as_ref().filter(|_| self.child_visible) {
            child.widget_state().draw(&content_ctx)?;
        }
        Ok(())
    }
}

impl ButtonWidgetClass {
    fn button(&self) -> Option<Button> { self.0.upgrade().map(|inner| Button { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(b) = self.button() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        b.layout().and_then(|l| l.measure(axis, for_size)).unwrap_or(WidgetAxisSize { minimum: -1, natural: -1 })
    }
}

impl WidgetClass for ButtonWidgetClass {

    fn direction_changed(&self, widget: &WidgetState, _previous: WidgetLayoutDirection) {
        if let Some(item) = widget.inner.menu_item.borrow().as_ref() { item.direction_changed(widget.direction()); }
        if let Some(b) = self.button() && b.inner.custom_child.borrow().is_none() {
            // The managed box owns the order of the label and trailing symbol.
            let tree = b.inner.content_tree.borrow().clone();
            if let Some(tree) = tree {
                let _ = b.bind_content_direction(&tree.root.widget());
                let _ = b.bind_content_direction(&tree.content_box.widget());
            }
            if let Some(label) = b.caption_label() {
                let _ = b.bind_content_direction(label.widget());
            }
        }
        let _ = widget.queue_resize();
    }

    fn state_flags_changed(&self, change: &WidgetStateFlagsChange) {
        let Some(b) = self.button() else { return; };
        if change.current.contains(WidgetStateFlags::BACKDROP)
            && !change.previous.contains(WidgetStateFlags::BACKDROP)
        {
            b.inner.pointer_owned.set(false);
            let mut s = b.interaction();
            if s.inside || s.pressed {
                s.inside = false;
                s.pressed = false;
                b.interaction_changed(s);
            }
        }
        if b.is_classic_toggle_owner() {
            let visual_mask = WidgetStateFlags::CHECKED.bits()
                | WidgetStateFlags::INCONSISTENT.bits()
                | WidgetStateFlags::PRELIGHT.bits()
                | WidgetStateFlags::ACTIVE.bits()
                | WidgetStateFlags::INSENSITIVE.bits();
            if (change.previous.bits() & visual_mask) != (change.current.bits() & visual_mask) {
                let allow_anim = b.widget().is_visible();
                b.sync_toggle_visual(allow_anim);
            }
        }
    }

    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(b) = self.button() { b.layout()?.draw(&b, draw)?; }
        Ok(false)
    }

    fn mnemonic_activate(&self, widget: &WidgetState, group_cycling: bool) -> Result<bool, WidgetError> {
        match widget.menu_item_owner() {
            Some(item) => item.mnemonic_activate_class(group_cycling),
            None => widget.mnemonic_activate_default(group_cycling),
        }
    }

    fn get_request_mode(&self, _widget: &WidgetState) -> WidgetRequestMode {
        self.button()
            .and_then(|b| b.get_child())
            .and_then(|c| c.widget_state().request_mode().ok())
            .unwrap_or(WidgetRequestMode::ConstantSize)
    }

    fn preferred_size(&self, _w: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size) }

    fn size_allocate(&self, widget: &WidgetState, rect: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let button = self.button().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        let layout = button.layout()?;
        widget.set_allocation(rect)?;
        layout.allocate(&button, rect, baseline)?;
        if widget.get_realized() && button.inner.native_event_window.borrow().is_some() {
            let geom = match layout.menu_item {
                Some(_) => rect,
                None => event_window_geometry(rect, layout.style.margin)?,
            };
            button.configure_event_window(geom)
                .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        }
        Ok(())
    }
}

// --- ToggleButton ---

#[doc(hidden)]
pub struct ToggleInner {
    button: Button,
    active: Cell<bool>,
    inconsistent: Cell<bool>,
    draw_indicator: Cell<bool>,
    toggled: Signal<PropertyChange<bool>>,
}

#[derive(Clone)]
pub struct ToggleButton { pub(super) inner: Rc<ToggleInner> }

crate::impl_rc_handle!(ToggleButton => ToggleInner, inner);
pub type WeakToggleButton = crate::handle::WeakHandle<ToggleButton>;

struct ToggleClickClass(WeakToggleButton);
impl ButtonClass for ToggleClickClass {
    fn clicked(&self, _button: &Button) {
        if let Some(t) = self.0.upgrade() && let Ok(Some(c)) = t.commit_active(!t.is_active()) {
            t.emit_active(&c);
        }
    }
}

impl ToggleButton {
    pub fn new(label: impl Into<String>) -> Self { Self::with_button(Button::new(label)) }
    pub(crate) fn with_widget(label: impl Into<String>, widget: WidgetState) -> Self { Self::with_button(Button::with_widget(label, widget)) }
    pub(crate) fn with_class_wrapper(label: impl Into<String>, wrap: impl FnOnce(Rc<dyn WidgetClass>) -> Rc<dyn WidgetClass>) -> Self {
        Self::with_button(Button::with_class_wrapper(label, wrap))
    }

    fn with_button(button: Button) -> Self {
        let toggle = Self {
            inner: Rc::new(ToggleInner {
                button,
                active: Cell::new(false),
                inconsistent: Cell::new(false),
                draw_indicator: Cell::new(false),
                toggled: Signal::new(),
            }),
        };
        toggle.inner.button.set_class(Some(Rc::new(ToggleClickClass(toggle.downgrade())))).expect("fresh ToggleButton is live");
        toggle.widget().install_button_subtype_metadata(ButtonSubtype::Toggle);
        toggle.inner.button.inner.toggle_visual.replace(Some(ToggleVisualState::new(false)));
        toggle.widget().style_class().set_accessible_role(AccessibleRole::TOGGLE_BUTTON);
        if let Ok(acc) = toggle.widget().get_accessible() {
            acc.set_role(AccessibleRole::TOGGLE_BUTTON);
            let label_text = toggle.label();
            if !label_text.is_empty() {
                acc.set_name(Some(&label_text));
            }
            acc.set_value(Some("unpressed"));
        }
        let weak = toggle.downgrade();
        toggle.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(t)) = (c, weak.upgrade()) { t.inner.toggled.disconnect_all(); }
        }).expect("fresh ToggleButton is live");
        let (read, write) = (toggle.downgrade(), toggle.downgrade());
        let stale = || ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale");
        toggle.widget().install_action_presentation(Some(Rc::new(WidgetActionPresentation::toggle(
            move || read.upgrade().map(|t| t.is_active()).ok_or_else(stale),
            move |active| {
                write.upgrade().ok_or_else(stale)?.set_active(active)
                    .map_err(|e| ToolkitError::message(ErrorDomain::Action, ErrorKind::InvalidArgument, format!("widget action sync: widget: {e:?}")))
            },
        )))).expect("fresh ToggleButton action projection");
        toggle
    }

    pub fn new_empty() -> Self {
        let t = Self::new("");
        t.button().clear_caption().expect("fresh empty toggle caption");
        t
    }
    pub fn new_with_label(label: impl Into<String>) -> Self { Self::new(label) }
    pub fn new_with_mnemonic(label: impl Into<String>) -> Self {
        let t = Self::new(label);
        t.button().set_use_underline(true).expect("fresh toggle mnemonic policy");
        t
    }

    pub fn widget(&self) -> &WidgetState { self.inner.button.widget() }
    pub fn button(&self) -> Button { self.inner.button.clone() }
    pub fn downgrade(&self) -> WeakToggleButton { crate::handle::RcHandle::downgrade(self) }
    pub fn label(&self) -> String { self.inner.button.label() }
    pub fn set_label(&self, label: impl Into<String>) -> Result<(), WidgetError> {
        let text = label.into();
        self.inner.button.set_label(text.clone())?;
        if self.inner.button.is_classic_toggle_owner()
            && let Ok(acc) = self.widget().get_accessible()
        {
            acc.set_name(if text.is_empty() { None } else { Some(text.as_str()) });
        }
        Ok(())
    }
    pub fn connect_label_changed(&self, cb: impl Fn(&PropertyChange<String>) + 'static) -> Result<HandlerId, WidgetError> {
        self.inner.button.connect_label_changed(cb)
    }
    pub fn disconnect_label_changed(&self, id: HandlerId) -> bool { self.inner.button.disconnect_label_changed(id) }
    pub fn is_active(&self) -> bool { self.inner.active.get() }

    pub fn set_active(&self, active: bool) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if self.is_active() != active {
            self.inner.button.clicked()?;
            self.notify_active();
        }
        Ok(())
    }

    pub(crate) fn synchronize_active(&self, active: bool) -> Result<(), WidgetError> {
        if let Some(c) = self.commit_active(active)? { self.emit_active(&c); }
        Ok(())
    }

    pub(crate) fn commit_active(&self, active: bool) -> Result<Option<PropertyChange<bool>>, WidgetError> {
        self.widget().ensure_live()?;
        let previous = self.inner.active.replace(active);
        set_state_flag(self.widget(), WidgetStateFlags::CHECKED, active)?;
        self.sync_toggle_accessible_value();
        Ok((previous != active).then_some(PropertyChange { previous, current: active }))
    }

    fn sync_toggle_accessible_value(&self) {
        if !self.inner.button.is_classic_toggle_owner() {
            return;
        }
        if let Ok(acc) = self.widget().get_accessible() {
            let val = if self.inner.inconsistent.get() {
                "mixed"
            } else if self.inner.active.get() {
                "pressed"
            } else {
                "unpressed"
            };
            acc.set_value(Some(val));
        }
    }

    pub(crate) fn notify_active(&self) { self.widget().notify_property("active"); }
    pub(crate) fn emit_active(&self, change: &PropertyChange<bool>) {
        self.inner.toggled.emit(change);
        self.widget().notify_property("active");
    }

    pub fn toggled(&self) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        let active = self.is_active();
        self.inner.toggled.emit(&PropertyChange { previous: active, current: active });
        Ok(())
    }

    pub fn connect_toggled(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> {
        self.widget().connect_live(&self.inner.toggled, cb)
    }
    pub fn disconnect_toggled(&self, id: HandlerId) -> bool { self.inner.toggled.disconnect(id) }
    pub fn connect_toggled_after(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> {
        self.widget().ensure_live()?;
        Ok(self.inner.toggled.connect_after(cb))
    }
    pub fn connect_clicked(&self, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> {
        self.inner.button.connect_clicked(cb)
    }
    pub fn disconnect_clicked(&self, id: HandlerId) -> bool { self.inner.button.disconnect_clicked(id) }

    pub fn activate(&self) -> Result<(), WidgetError> {
        self.widget().ensure_interactive()?;
        self.inner.button.clicked()
    }

    pub fn get_inconsistent(&self) -> bool { self.inner.inconsistent.get() }
    pub fn get_mode(&self) -> bool { self.inner.draw_indicator.get() }

    pub fn set_inconsistent(&self, value: bool) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if self.inner.inconsistent.replace(value) == value { return Ok(()); }
        set_state_flag(self.widget(), WidgetStateFlags::INCONSISTENT, value)?;
        self.sync_toggle_accessible_value();
        self.widget().queue_draw()?;
        self.widget().notify_property("inconsistent");
        Ok(())
    }

    pub fn set_touch_target(&self, enabled: bool) {
        if self.inner.button.inner.touch_target.replace(enabled) != enabled {
            let _ = self.widget().queue_resize();
        }
    }

    pub fn touch_target(&self) -> bool {
        self.inner.button.inner.touch_target.get()
    }

    pub fn step_transitions(&self, dt_ms: f32) -> bool {
        let still = {
            let mut slot = self.inner.button.inner.toggle_visual.borrow_mut();
            slot.as_mut().is_some_and(|v| v.step(dt_ms))
        };
        self.inner.button.inner.toggle_manual.set(still);
        let _ = self.widget().queue_draw();
        still
    }

    pub fn is_animating(&self) -> bool {
        self.inner
            .button
            .inner
            .toggle_visual
            .borrow()
            .as_ref()
            .is_some_and(ToggleVisualState::is_animating)
    }

    pub fn visual_checked_progress(&self) -> f32 {
        self.inner
            .button
            .inner
            .toggle_visual
            .borrow()
            .as_ref()
            .map_or(if self.is_active() { 1.0 } else { 0.0 }, ToggleVisualState::checked_progress)
    }

    pub fn set_mode(&self, value: bool) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        if self.inner.draw_indicator.replace(value) == value { return Ok(()); }
        self.inner.button.refresh_default_alignment();
        self.widget().queue_resize()?;
        self.widget().queue_draw()?;
        self.widget().notify_property("draw-indicator");
        Ok(())
    }
}
