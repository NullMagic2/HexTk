//! Check/radio indicator button (`CheckButton`) and indicator gadget layout/drawing.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, LogicalRect};
use crate::signal::{HandlerId, Signal};
use crate::style_context::StyleCapture;
use crate::widget::{
    Button, PropertyChange, ToggleButton, WidgetClass, WidgetDrawContext, WidgetError, WidgetState,
    WidgetStateFlags,
};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection};
use crate::widget_object::WidgetObject;
use crate::widget_path::WidgetPathState;
use std::cell::Cell;
use std::rc::Rc;

pub const DEFAULT_CHECK_INDICATOR_SIZE: u32 = 16;
pub const DEFAULT_CHECK_INDICATOR_GAP: u32 = 4;
const CHECK_INDICATOR_NODE: &str = "check";
const RADIO_INDICATOR_NODE: &str = "radio";
const INDICATORLESS_NODE: &str = "button";
const CHECK_BUTTON_TYPE: &str = "GtkCheckButton";
const RADIO_BUTTON_TYPE: &str = "GtkRadioButton";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckIndicatorKind { Check, Radio }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckButtonPresentation {
    pub draw_indicator: bool,
    pub inconsistent: bool,
    pub direction: WidgetLayoutDirection,
}

impl Default for CheckButtonPresentation {
    fn default() -> Self {
        Self { draw_indicator: true, inconsistent: false, direction: WidgetLayoutDirection::LeftToRight }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckButtonSnapshot {
    pub active: bool,
    pub presentation: CheckButtonPresentation,
}

#[doc(hidden)]
pub struct Inner {
    toggle: ToggleButton,
    presentation: Cell<CheckButtonPresentation>,
    indicator_kind: Cell<CheckIndicatorKind>,
    indicator_allocation: Cell<Option<GdkRectangle>>,
    changed: Signal<PropertyChange<CheckButtonPresentation>>,
}

#[derive(Clone)]
pub struct CheckButton { inner: Rc<Inner> }

crate::impl_rc_handle!(CheckButton => Inner, inner);
pub type WeakCheckButton = crate::handle::WeakHandle<CheckButton>;

impl WidgetObject for CheckButton {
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

impl CheckButton {
    pub fn new(label: impl Into<String>) -> Self { Self::with_toggle(ToggleButton::new(label)) }
    pub(crate) fn with_widget(label: impl Into<String>, widget: WidgetState) -> Self { Self::with_toggle(ToggleButton::with_widget(label, widget)) }
    pub(crate) fn with_class_wrapper(label: impl Into<String>, wrap: impl FnOnce(Rc<dyn WidgetClass>) -> Rc<dyn WidgetClass>) -> Self {
        Self::with_toggle(ToggleButton::with_class_wrapper(label, wrap))
    }

    fn with_toggle(toggle: ToggleButton) -> Self {
        toggle.widget().install_button_subtype_metadata(crate::widget::ButtonSubtype::Check);
        toggle.set_mode(true).expect("fresh check indicator policy");
        toggle.widget().set_receives_default(false).expect("fresh check default policy");
        let check = Self {
            inner: Rc::new(Inner {
                toggle,
                presentation: Cell::new(CheckButtonPresentation::default()),
                indicator_kind: Cell::new(CheckIndicatorKind::Check),
                indicator_allocation: Cell::new(None),
                changed: Signal::new(),
            }),
        };
        check.widget().tag_check_button(check.downgrade());
        check
    }

    pub fn new_empty() -> Self {
        let check = Self::new("");
        check.button().clear_caption().expect("fresh empty check caption");
        check
    }
    pub fn new_with_label(label: impl Into<String>) -> Self { Self::new(label) }
    pub fn new_with_mnemonic(label: impl Into<String>) -> Self {
        let check = Self::new(label);
        check.button().set_use_underline(true).expect("fresh check mnemonic policy");
        check
    }

    pub fn widget(&self) -> WidgetState { self.inner.toggle.widget().clone() }
    pub fn button(&self) -> Button { self.inner.toggle.button() }
    pub fn downgrade(&self) -> WeakCheckButton { crate::handle::RcHandle::downgrade(self) }
    pub fn label(&self) -> String { self.inner.toggle.label() }
    pub fn set_label(&self, label: impl Into<String>) -> Result<(), WidgetError> { self.inner.toggle.set_label(label) }
    pub fn is_active(&self) -> bool { self.inner.toggle.is_active() }
    pub fn set_active(&self, active: bool) -> Result<(), WidgetError> { self.inner.toggle.set_active(active) }
    pub fn activate(&self) -> Result<(), WidgetError> { self.inner.toggle.activate() }
    pub(crate) fn indicator_kind(&self) -> CheckIndicatorKind { self.inner.indicator_kind.get() }
    pub(crate) fn synchronize_active(&self, active: bool) -> Result<(), WidgetError> { self.inner.toggle.synchronize_active(active) }
    pub(crate) fn commit_active(&self, active: bool) -> Result<Option<PropertyChange<bool>>, WidgetError> { self.inner.toggle.commit_active(active) }
    pub(crate) fn notify_active(&self) { self.inner.toggle.notify_active() }
    pub(crate) fn emit_active(&self, change: &PropertyChange<bool>) { self.inner.toggle.emit_active(change) }

    pub fn draw_indicator(&self, context: &crate::gdk_cairo::GdkRasterContext) -> Result<bool, ToolkitError> {
        self.widget().ensure_live()?;
        if !context.is_valid() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidText, "check indicator draw: invalid context"));
        }
        Ok(false)
    }

    pub fn presentation(&self) -> CheckButtonPresentation {
        CheckButtonPresentation {
            draw_indicator: self.inner.toggle.get_mode(),
            inconsistent: self.inner.toggle.get_inconsistent(),
            ..self.inner.presentation.get()
        }
    }

    pub fn snapshot(&self) -> CheckButtonSnapshot {
        CheckButtonSnapshot { active: self.is_active(), presentation: self.presentation() }
    }

    fn update_presentation(&self, f: impl FnOnce(&mut CheckButtonPresentation)) -> Result<(), WidgetError> {
        let mut p = self.presentation();
        f(&mut p);
        self.set_presentation(p)
    }
    pub fn set_inconsistent(&self, v: bool) -> Result<(), WidgetError> { self.update_presentation(|p| p.inconsistent = v) }
    pub fn set_draw_indicator(&self, v: bool) -> Result<(), WidgetError> { self.update_presentation(|p| p.draw_indicator = v) }
    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), WidgetError> { self.update_presentation(|p| p.direction = d) }

    fn set_presentation(&self, current: CheckButtonPresentation) -> Result<(), WidgetError> {
        if self.widget().is_destroyed() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"));
        }
        let previous = self.presentation();
        if previous == current { return Ok(()); }
        self.inner.presentation.set(current);
        self.inner.toggle.set_mode(current.draw_indicator)?;
        if previous.draw_indicator != current.draw_indicator { self.synchronize_indicator_node()?; }
        self.inner.toggle.set_inconsistent(current.inconsistent)?;
        self.widget().queue_draw()?;
        self.inner.changed.emit(&PropertyChange { previous, current });
        Ok(())
    }

    fn synchronize_indicator_node(&self) -> Result<(), WidgetError> {
        let widget = self.widget();
        if !widget.has_style_type(CHECK_BUTTON_TYPE) { return Ok(()); }
        let class = if widget.has_style_type(RADIO_BUTTON_TYPE) { RADIO_INDICATOR_NODE } else { CHECK_INDICATOR_NODE };
        let draw = self.presentation().draw_indicator;
        widget.set_css_node_name((!draw).then_some(INDICATORLESS_NODE))?;
        let unavail = |_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable");
        let context = widget.get_style_context().map_err(unavail)?;
        if draw { context.remove_class(class); } else { context.add_class(class).map_err(unavail)?; }
        Ok(())
    }

    crate::signal_methods! {
        pub connect_live_widget connect_presentation_changed(&PropertyChange<CheckButtonPresentation>) => [inner.changed];
    }

    pub fn connect_toggled(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> { self.inner.toggle.connect_toggled(cb) }
    pub fn connect_toggled_after(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> { self.inner.toggle.connect_toggled_after(cb) }
    pub fn connect_clicked(&self, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> { self.inner.toggle.connect_clicked(cb) }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.inner.changed.disconnect(id)
            || self.inner.toggle.disconnect_toggled(id)
            || self.inner.toggle.disconnect_clicked(id)
            || self.inner.toggle.disconnect_label_changed(id)
    }
}

fn class_error(error: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(error)))
}

pub(crate) struct CheckButtonLayout {
    button: CheckButton,
    indicator: StyleCapture,
    radio: bool,
    checked: bool,
    inconsistent: bool,
    leading_left: bool,
}

impl CheckButtonLayout {
    pub(crate) fn capture(button: &CheckButton) -> Result<Option<Self>, ToolkitError> {
        if !button.presentation().draw_indicator { return Ok(None); }
        let widget = button.widget();
        let radio = button.indicator_kind() == CheckIndicatorKind::Radio || widget.has_style_type(RADIO_BUTTON_TYPE);
        let state = widget.get_state_flags();
        let flags = WidgetPathState::from_bits(state.bits()).map_err(class_error)?;
        let node = if radio { RADIO_INDICATOR_NODE } else { CHECK_INDICATOR_NODE };
        let indicator = widget.get_style_context()
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {:?}", Box::new(e))))?
            .capture()
            .and_then(|c| c.child(node, &[], flags))
            .map_err(class_error)?;
        Ok(Some(Self {
            button: button.clone(), indicator, radio,
            checked: state.contains(WidgetStateFlags::CHECKED),
            inconsistent: state.contains(WidgetStateFlags::INCONSISTENT),
            leading_left: widget.direction() != WidgetLayoutDirection::RightToLeft,
        }))
    }

    fn indicator_size(&self) -> Result<[i32; 2], ToolkitError> {
        let style = self.indicator.computed();
        let insets = crate::css_paint::css_gadget_insets(style.clone()).map_err(class_error)?;
        let extent = |min: u32, start: i32, end: i32| {
            let base = if min > 0 { min } else { DEFAULT_CHECK_INDICATOR_SIZE };
            let total = i64::from(base) + i64::from(start) + i64::from(end);
            i32::try_from(total.max(0)).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))
        };
        Ok([extent(style.minimum_width, insets.left, insets.right)?, extent(style.minimum_height, insets.top, insets.bottom)?])
    }

    pub(crate) fn measure(
        &self,
        axis: WidgetLayoutAxis,
        for_size: i32,
        child_visible: bool,
        measure_child: impl Fn(i32) -> Result<WidgetAxisSize, ToolkitError>,
    ) -> Result<WidgetAxisSize, ToolkitError> {
        let [width, height] = self.indicator_size()?;
        let zero = WidgetAxisSize { minimum: 0, natural: 0 };
        if axis == WidgetLayoutAxis::Horizontal {
            let child = if child_visible { measure_child(for_size)? } else { zero };
            return Ok(WidgetAxisSize { minimum: child.minimum.saturating_add(width), natural: child.natural.saturating_add(width) });
        }
        let child = if child_visible {
            measure_child(if for_size > -1 { for_size.saturating_sub(width).max(0) } else { for_size })?
        } else { zero };
        Ok(WidgetAxisSize { minimum: child.minimum.max(height), natural: child.natural.max(height) })
    }

    pub(crate) fn allocate(&self, widget: &WidgetState, rectangle: GdkRectangle, inner: GdkRectangle, baseline: i32, child: Option<&WidgetState>) -> Result<(), ToolkitError> {
        let [width, height] = self.indicator_size()?;
        let indicator = GdkRectangle {
            x: if self.leading_left { inner.x } else { inner.x.saturating_add(inner.width).saturating_sub(width) },
            y: inner.y.saturating_add((inner.height - height) / 2),
            width, height,
        };
        self.button.inner.indicator_allocation.set(Some(indicator));
        let mut clip = rectangle;
        if let Some(child) = child {
            let area = GdkRectangle {
                x: if self.leading_left { inner.x.saturating_add(width) } else { inner.x },
                y: inner.y,
                width: inner.width.saturating_sub(width).max(0),
                height: inner.height,
            };
            child.size_allocate_with_baseline(area, baseline)?;
            clip = clip.union(&child.clip()).map_err(class_error)?;
        }
        let gadget = crate::css_paint::css_gadget_clip(self.indicator.computed(), indicator, None).map_err(class_error)?;
        widget.set_allocation_clip(clip.union(&gadget).map_err(class_error)?)
    }

    pub(crate) fn draw(&self, context: &WidgetDrawContext) -> Result<(), ToolkitError> {
        let Some(allocation) = self.button.inner.indicator_allocation.get() else { return Ok(()); };
        let computed = self.indicator.computed();
        let skip = !self.checked && !self.inconsistent && matches!(computed.icon_source, Some(crate::css::CssIconSource::Builtin { .. }));
        crate::container::draw_css_style_box(computed.clone(), context, allocation)?;
        if skip { return Ok(()); }
        let content = crate::css_paint::css_gadget_content(computed.clone(), allocation).map_err(class_error)?;
        if content.width <= 0 || content.height <= 0 { return Ok(()); }
        if self.radio && self.checked && !self.inconsistent {
            if let Some((dot_rect, radius, color)) = crate::css_paint::builtin_option_dot(&computed, content) {
                if context.fill_rounded_box(dot_rect, radius, color, 0, crate::surface::RgbaPixel::TRANSPARENT).map_err(class_error)? {
                    return Ok(());
                }
            }
        }
        let request = crate::css_paint::CssIconPaintRequest {
            bounds: LogicalRect { x: f64::from(content.x), y: f64::from(content.y), width: f64::from(content.width), height: f64::from(content.height) },
            clip: None,
            device_scale: context.device_scale(),
            flatten: crate::vector_path::FlattenOptions::default(),
            image_resources: None,
            image_decode_options: crate::png::PngDecodeOptions { unmarked_profile: Some(crate::color::RgbProfile::Srgb), ..Default::default() },
        };
        let paint = request.paint_toggle_indicator(&self.indicator, self.radio, self.checked, self.inconsistent).map_err(class_error)?;
        context.paint_vector_paints(&paint.clipped_fills).map_err(class_error)
    }
}
