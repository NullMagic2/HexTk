//! Module: hex_toolkit.check_button
//! Purpose: Own Classic CheckButton (unchecked, checked, mixed/inconsistent), optional leading
//! icon + label single hit target, interruptible transitions, and shared check/radio indicator
//! layout and CPU/GPU vector painting.
//! Created: 2026-10-05
//! Architecture: Reuses RadioStyle theme tokens, RadioVisualState transition timing, Frame vector
//! primitives, and ComboIcon folder rendering for Classic Light, Classic Dark, and Ocaso themes.

#![deny(unsafe_code)]

use crate::accessibility::AccessibleRole;
use crate::color::{ProfiledColor, RgbProfile};
use crate::combo_box::{COMBO_ICON_HEIGHT_PX, COMBO_ICON_WIDTH_PX, ComboIcon, push_combo_icon};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame::{
    blend_rgba, linear_gradient_paint, rounded_rect_path, snap_coord, snap_thickness,
    stroke_rounded_rect,
};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::image::ImageSnapshot;
use crate::radio_button::{RadioStyle, RadioVisualState};
use crate::signal::{HandlerId, Signal};
use crate::surface::RgbaPixel;
use crate::theme::{ThemeColor, ThemeVariant, current_theme};
use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{
    VectorClipRect, VectorClippedPaintFill, VectorCompositing, VectorPaint, VectorPaintFill,
};
use crate::vector_stroke::{StrokeCap, StrokeGeometry, StrokeJoin, StrokeOptions};
use crate::widget::{
    Button, ButtonClass, PropertyChange, ToggleButton, WidgetClass, WidgetDrawContext, WidgetError,
    WidgetState, WidgetStateFlags,
};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection};
use crate::widget_object::WidgetObject;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const DEFAULT_CHECK_INDICATOR_SIZE: u32 = 16;
pub const DEFAULT_CHECK_INDICATOR_GAP: u32 = 4;
pub const CHECK_INDICATOR_SIZE_PX: u32 = 18;
pub const CHECK_CORNER_RADIUS_PX: f64 = 4.0;
pub const CHECK_INDICATOR_GAP_PX: u32 = 8;
pub const CHECK_ICON_TEXT_GAP_PX: u32 = 8;
pub const CHECK_ROW_MIN_HEIGHT_PX: u32 = 33;
pub const CHECK_TOUCH_TARGET_PX: u32 = 44;

const CHECK_INDICATOR_NODE: &str = "check";
const RADIO_INDICATOR_NODE: &str = "radio";
const INDICATORLESS_NODE: &str = "button";
const CHECK_BUTTON_TYPE: &str = "GtkCheckButton";
const RADIO_BUTTON_TYPE: &str = "GtkRadioButton";
const INDICATOR_FOCUS_CLIP_MARGIN: i32 = 6;
const CHECK_HALO_WIDTH_PX: f64 = 3.0;
const CHECK_FOCUS_RING_WIDTH_PX: f64 = 2.0;
const CHECK_FOCUS_RING_OFFSET_PX: f64 = 2.0;
const CHECK_MARK_STROKE_PX: f64 = 2.25;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckIndicatorKind {
    Check,
    Radio,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckButtonPresentation {
    pub draw_indicator: bool,
    pub inconsistent: bool,
    pub direction: WidgetLayoutDirection,
}

impl Default for CheckButtonPresentation {
    fn default() -> Self {
        Self {
            draw_indicator: true,
            inconsistent: false,
            direction: WidgetLayoutDirection::LeftToRight,
        }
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
    icon_allocation: Cell<Option<GdkRectangle>>,
    icon: RefCell<Option<ComboIcon>>,
    visual: Rc<RefCell<RadioVisualState>>,
    radio_visual: RefCell<Option<Rc<RefCell<RadioVisualState>>>>,
    changed: Signal<PropertyChange<CheckButtonPresentation>>,
}

#[derive(Clone)]
pub struct CheckButton {
    inner: Rc<Inner>,
}

crate::impl_rc_handle!(CheckButton => Inner, inner);
pub type WeakCheckButton = crate::handle::WeakHandle<CheckButton>;

impl WidgetObject for CheckButton {
    fn activation_signal(&self) -> Option<&'static str> {
        Some("activate")
    }

    fn emit_activation(&self) -> Option<crate::widget_object::WidgetActivationReceipt> {
        Some(crate::widget_object::WidgetActivationReceipt::new(
            self.button().emit_action(crate::widget::ButtonAction::Activate),
        ))
    }

    fn connect_action_activation(
        &self,
        cb: crate::widget_object::WidgetActivationObserver,
    ) -> Result<Option<crate::widget_object::WidgetActivationConnection>, ToolkitError> {
        crate::widget_object::WidgetActivationConnection::for_button(&self.button(), cb).map(Some)
    }

    fn widget_state(&self) -> WidgetState {
        self.widget()
    }

    fn show_all_children(&self) -> Result<Vec<crate::widget_object::OwnedWidget>, WidgetError> {
        Ok(self.button().owned_image_children())
    }
}

struct CheckClickClass(WeakCheckButton);

impl ButtonClass for CheckClickClass {
    fn clicked(&self, _button: &Button) {
        if let Some(check) = self.0.upgrade() {
            let _ = check.clicked_default();
        }
    }
}

impl CheckButton {
    pub fn new(label: impl Into<String>) -> Self {
        Self::with_toggle(ToggleButton::new(label), true)
    }

    pub(crate) fn with_widget(label: impl Into<String>, widget: WidgetState) -> Self {
        Self::with_toggle(ToggleButton::with_widget(label, widget), true)
    }

    pub(crate) fn with_class_wrapper(
        label: impl Into<String>,
        wrap: impl FnOnce(Rc<dyn WidgetClass>) -> Rc<dyn WidgetClass>,
    ) -> Self {
        Self::with_toggle(ToggleButton::with_class_wrapper(label, wrap), false)
    }

    fn with_toggle(toggle: ToggleButton, install_check_click: bool) -> Self {
        toggle.widget().install_button_subtype_metadata(crate::widget::ButtonSubtype::Check);
        toggle.button().disable_classic_toggle_chrome();
        toggle.set_mode(true).expect("fresh check indicator policy");
        toggle.widget().set_receives_default(false).expect("fresh check default policy");
        let label_text = toggle.label();
        let visual = Rc::new(RefCell::new(RadioVisualState::new(toggle.is_active())));
        let check = Self {
            inner: Rc::new(Inner {
                toggle,
                presentation: Cell::new(CheckButtonPresentation::default()),
                indicator_kind: Cell::new(CheckIndicatorKind::Check),
                indicator_allocation: Cell::new(None),
                icon_allocation: Cell::new(None),
                icon: RefCell::new(None),
                visual,
                radio_visual: RefCell::new(None),
                changed: Signal::new(),
            }),
        };
        check.widget().tag_check_button(check.downgrade());
        check.button().refresh_default_alignment();
        if install_check_click {
            let _ = check.button().set_class(Some(Rc::new(CheckClickClass(check.downgrade()))));
            if let Ok(acc) = check.widget().get_accessible() {
                acc.set_role(AccessibleRole::CHECK_BOX);
                if !label_text.is_empty() {
                    acc.set_name(Some(&label_text));
                }
                acc.set_value(Some("unchecked"));
            }
        }
        check
    }

    pub fn new_empty() -> Self {
        let check = Self::new("");
        check.button().clear_caption().expect("fresh empty check caption");
        check
    }

    pub fn new_with_label(label: impl Into<String>) -> Self {
        Self::new(label)
    }

    pub fn new_with_mnemonic(label: impl Into<String>) -> Self {
        let check = Self::new(label);
        check.button().set_use_underline(true).expect("fresh check mnemonic policy");
        check
    }

    pub fn widget(&self) -> WidgetState {
        self.inner.toggle.widget().clone()
    }

    pub fn button(&self) -> Button {
        self.inner.toggle.button()
    }

    pub fn downgrade(&self) -> WeakCheckButton {
        crate::handle::RcHandle::downgrade(self)
    }

    pub fn label(&self) -> String {
        self.inner.toggle.label()
    }

    pub fn set_label(&self, label: impl Into<String>) -> Result<(), WidgetError> {
        let text = label.into();
        self.inner.toggle.set_label(text.clone())?;
        if let Ok(acc) = self.widget().get_accessible() {
            acc.set_name(if text.is_empty() { None } else { Some(text.as_str()) });
        }
        Ok(())
    }

    pub fn is_active(&self) -> bool {
        self.inner.toggle.is_active()
    }

    pub fn is_inconsistent(&self) -> bool {
        self.inner.toggle.get_inconsistent()
    }

    pub fn set_active(&self, active: bool) -> Result<(), WidgetError> {
        let res = self.inner.toggle.set_active(active);
        let filled = self.is_active() || self.is_inconsistent();
        self.inner.visual.borrow_mut().set_selected(filled);
        self.sync_accessible_value();
        res
    }

    pub fn activate(&self) -> Result<(), WidgetError> {
        if !self.widget().is_effectively_sensitive() {
            return Ok(());
        }
        self.inner.toggle.activate()
    }

    /// Resolves mixed state directly to checked on activation, and toggles two states normally.
    fn clicked_default(&self) -> Result<(), WidgetError> {
        if !self.widget().is_effectively_sensitive() {
            return Ok(());
        }
        if self.is_inconsistent() {
            let mut p = self.presentation();
            p.inconsistent = false;
            self.inner.presentation.set(p);
            self.inner.toggle.set_inconsistent(false)?;
            let change = self.inner.toggle.commit_active(true)?;
            self.inner.visual.borrow_mut().set_selected(true);
            self.sync_accessible_value();
            if let Some(c) = change {
                self.inner.toggle.emit_active(&c);
            } else {
                // Active was already true while inconsistent; still notify value resolution once.
                self.inner.toggle.emit_active(&PropertyChange { previous: false, current: true });
            }
            let _ = self.widget().queue_draw();
            return Ok(());
        }
        let next = !self.is_active();
        if let Some(c) = self.inner.toggle.commit_active(next)? {
            self.inner.visual.borrow_mut().set_selected(next);
            self.sync_accessible_value();
            self.inner.toggle.emit_active(&c);
        }
        let _ = self.widget().queue_draw();
        Ok(())
    }

    pub fn icon(&self) -> Option<ComboIcon> {
        self.inner.icon.borrow().clone()
    }

    pub fn indicator_allocation(&self) -> Option<GdkRectangle> {
        self.inner.indicator_allocation.get()
    }

    pub fn set_icon(&self, icon: Option<ComboIcon>) {
        if *self.inner.icon.borrow() != icon {
            self.inner.icon.replace(icon);
            let _ = self.widget().queue_resize();
            let _ = self.widget().queue_draw();
        }
    }

    pub fn touch_target(&self) -> bool {
        self.inner.visual.borrow().touch_target
    }

    pub fn set_touch_target(&self, enabled: bool) {
        let changed = {
            let mut v = self.inner.visual.borrow_mut();
            let prev = v.touch_target;
            v.touch_target = enabled;
            prev != enabled
        };
        if changed {
            let _ = self.widget().queue_resize();
        }
    }

    pub fn set_hovered(&self, hovered: bool) {
        let effective = hovered && self.widget().is_effectively_sensitive();
        if effective {
            let _ = self.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false);
        } else {
            let _ = self.widget().unset_state_flags(WidgetStateFlags::PRELIGHT);
        }
        if self.inner.visual.borrow_mut().set_hovered(effective) {
            let _ = self.widget().queue_draw();
        }
    }

    pub fn set_pressed(&self, pressed: bool) {
        let effective = pressed && self.widget().is_effectively_sensitive();
        if effective {
            let _ = self.widget().set_state_flags(WidgetStateFlags::ACTIVE, false);
        } else {
            let _ = self.widget().unset_state_flags(WidgetStateFlags::ACTIVE);
        }
        self.inner.visual.borrow_mut().pressed = effective;
        let _ = self.widget().queue_draw();
    }

    pub fn is_animating(&self) -> bool {
        self.inner.visual.borrow().is_animating()
    }

    pub fn selection_progress(&self) -> f32 {
        self.inner.visual.borrow().selection_value()
    }

    pub fn hover_progress(&self) -> f32 {
        self.inner.visual.borrow().hover_value()
    }

    pub fn step_transitions(&self, dt_ms: f32) -> bool {
        let active = self.inner.visual.borrow_mut().step(dt_ms);
        let _ = self.widget().queue_draw();
        active
    }

    fn sync_accessible_value(&self) {
        if self.indicator_kind() != CheckIndicatorKind::Check {
            return;
        }
        if let Ok(acc) = self.widget().get_accessible() {
            let val = if self.is_inconsistent() {
                "mixed"
            } else if self.is_active() {
                "checked"
            } else {
                "unchecked"
            };
            acc.set_value(Some(val));
            acc.notify_selected(self.is_active() && !self.is_inconsistent());
        }
    }

    pub(crate) fn indicator_kind(&self) -> CheckIndicatorKind {
        self.inner.indicator_kind.get()
    }

    pub(crate) fn install_radio_visual(&self, state: Rc<RefCell<RadioVisualState>>) {
        self.inner.indicator_kind.set(CheckIndicatorKind::Radio);
        self.inner.radio_visual.replace(Some(state));
    }

    pub(crate) fn radio_visual(&self) -> Option<Rc<RefCell<RadioVisualState>>> {
        self.inner.radio_visual.borrow().clone()
    }

    pub(crate) fn synchronize_active(&self, active: bool) -> Result<(), WidgetError> {
        self.inner.toggle.synchronize_active(active)
    }

    pub(crate) fn commit_active(&self, active: bool) -> Result<Option<PropertyChange<bool>>, WidgetError> {
        self.inner.toggle.commit_active(active)
    }

    pub(crate) fn notify_active(&self) {
        self.inner.toggle.notify_active()
    }

    pub(crate) fn emit_active(&self, change: &PropertyChange<bool>) {
        self.inner.toggle.emit_active(change)
    }

    pub fn draw_indicator(&self, context: &crate::gdk_cairo::GdkRasterContext) -> Result<bool, ToolkitError> {
        self.widget().ensure_live()?;
        if !context.is_valid() {
            return Err(ToolkitError::new(
                ErrorDomain::Widget,
                ErrorKind::InvalidText,
                "check indicator draw: invalid context",
            ));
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
        CheckButtonSnapshot {
            active: self.is_active(),
            presentation: self.presentation(),
        }
    }

    fn update_presentation(&self, f: impl FnOnce(&mut CheckButtonPresentation)) -> Result<(), WidgetError> {
        let mut p = self.presentation();
        f(&mut p);
        self.set_presentation(p)
    }

    pub fn set_inconsistent(&self, v: bool) -> Result<(), WidgetError> {
        self.update_presentation(|p| p.inconsistent = v)
    }

    pub fn set_draw_indicator(&self, v: bool) -> Result<(), WidgetError> {
        self.update_presentation(|p| p.draw_indicator = v)
    }

    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), WidgetError> {
        self.update_presentation(|p| p.direction = d)
    }

    fn set_presentation(&self, current: CheckButtonPresentation) -> Result<(), WidgetError> {
        if self.widget().is_destroyed() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"));
        }
        let previous = self.presentation();
        if previous == current {
            return Ok(());
        }
        self.inner.presentation.set(current);
        self.inner.toggle.set_mode(current.draw_indicator)?;
        if previous.draw_indicator != current.draw_indicator {
            self.synchronize_indicator_node()?;
        }
        self.inner.toggle.set_inconsistent(current.inconsistent)?;
        let filled = self.is_active() || current.inconsistent;
        self.inner.visual.borrow_mut().set_selected(filled);
        self.sync_accessible_value();
        self.widget().queue_draw()?;
        self.inner.changed.emit(&PropertyChange { previous, current });
        Ok(())
    }

    fn synchronize_indicator_node(&self) -> Result<(), WidgetError> {
        let widget = self.widget();
        if !widget.has_style_type(CHECK_BUTTON_TYPE) {
            return Ok(());
        }
        let class = if widget.has_style_type(RADIO_BUTTON_TYPE) {
            RADIO_INDICATOR_NODE
        } else {
            CHECK_INDICATOR_NODE
        };
        let draw = self.presentation().draw_indicator;
        widget.set_css_node_name((!draw).then_some(INDICATORLESS_NODE))?;
        let unavail = |_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable");
        let context = widget.get_style_context().map_err(unavail)?;
        if draw {
            context.remove_class(class);
        } else {
            context.add_class(class).map_err(unavail)?;
        }
        Ok(())
    }

    crate::signal_methods! {
        pub connect_live_widget connect_presentation_changed(&PropertyChange<CheckButtonPresentation>) => [inner.changed];
    }

    pub fn connect_toggled(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> {
        self.inner.toggle.connect_toggled(cb)
    }

    pub fn connect_toggled_after(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> {
        self.inner.toggle.connect_toggled_after(cb)
    }

    pub fn connect_clicked(&self, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> {
        self.inner.toggle.connect_clicked(cb)
    }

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
    radio: bool,
    checked: bool,
    inconsistent: bool,
    leading_left: bool,
    gap: i32,
}

fn resolve_indicator_gap(widget: &WidgetState, radio: bool, leading_left: bool) -> i32 {
    let default_gap = if radio {
        crate::radio_button::RADIO_INDICATOR_GAP_PX as i32
    } else {
        CHECK_INDICATOR_GAP_PX as i32
    };
    let node = if radio { RADIO_INDICATOR_NODE } else { CHECK_INDICATOR_NODE };
    let Ok(flags) = crate::widget_path::WidgetPathState::from_bits(widget.get_state_flags().bits()) else {
        return default_gap;
    };
    let Ok(ctx) = widget.get_style_context() else {
        return default_gap;
    };
    let Ok(style) = ctx.capture().and_then(|c| c.child(node, &[], flags)) else {
        return default_gap;
    };
    let margin = style.computed().margin;
    let css_gap = if leading_left {
        margin.right
    } else if margin.left > 0 {
        margin.left
    } else {
        margin.right
    };
    if css_gap > 0 { css_gap } else { default_gap }
}

impl CheckButtonLayout {
    pub(crate) fn capture(button: &CheckButton) -> Result<Option<Self>, ToolkitError> {
        if !button.presentation().draw_indicator {
            return Ok(None);
        }
        let widget = button.widget();
        let radio = button.indicator_kind() == CheckIndicatorKind::Radio || widget.has_style_type(RADIO_BUTTON_TYPE);
        let state = widget.get_state_flags();
        let leading_left = widget.direction() != WidgetLayoutDirection::RightToLeft;
        let gap = resolve_indicator_gap(&widget, radio, leading_left);
        Ok(Some(Self {
            button: button.clone(),
            radio,
            checked: state.contains(WidgetStateFlags::CHECKED),
            inconsistent: state.contains(WidgetStateFlags::INCONSISTENT),
            leading_left,
            gap,
        }))
    }

    fn has_visible_caption(&self, child_visible: bool) -> bool {
        if !child_visible {
            return false;
        }
        let btn = self.button.button();
        if let Some(label) = btn.caption_label()
            && btn.get_child().is_some_and(|c| c.widget_state().shares_state_with(label.widget()))
        {
            return !label.label().is_empty();
        }
        true
    }

    fn leading_span(&self, has_caption: bool) -> (i32, i32, i32) {
        if self.radio {
            let diam = crate::radio_button::RADIO_INDICATOR_DIAMETER_PX as i32;
            let lead = if has_caption { diam + self.gap } else { diam };
            return (diam, 0, lead);
        }
        let box_sz = CHECK_INDICATOR_SIZE_PX as i32;
        let has_icon = self.button.icon().is_some();
        let (icon_span, total_lead) = match (has_icon, has_caption) {
            (true, true) => {
                let ispan = COMBO_ICON_WIDTH_PX + CHECK_ICON_TEXT_GAP_PX as i32;
                (ispan, box_sz + self.gap + ispan)
            }
            (true, false) => (COMBO_ICON_WIDTH_PX, box_sz + self.gap + COMBO_ICON_WIDTH_PX),
            (false, true) => (0, box_sz + self.gap),
            (false, false) => (0, box_sz),
        };
        (box_sz, icon_span, total_lead)
    }

    fn min_row_height(&self) -> i32 {
        let theme_hit = current_theme().metrics.sanitized().min_hit_target;
        if self.radio {
            let touch = self.button.radio_visual().is_some_and(|v| v.borrow().touch_target);
            if touch || theme_hit >= crate::radio_button::RADIO_TOUCH_TARGET_PX as i32 {
                crate::radio_button::RADIO_TOUCH_TARGET_PX as i32
            } else {
                crate::radio_button::RADIO_ROW_MIN_HEIGHT_PX as i32
            }
        } else if self.button.touch_target() || theme_hit >= CHECK_TOUCH_TARGET_PX as i32 {
            CHECK_TOUCH_TARGET_PX as i32
        } else {
            CHECK_ROW_MIN_HEIGHT_PX as i32
        }
    }

    pub(crate) fn measure(
        &self,
        axis: WidgetLayoutAxis,
        for_size: i32,
        child_visible: bool,
        measure_child: impl Fn(i32) -> Result<WidgetAxisSize, ToolkitError>,
    ) -> Result<WidgetAxisSize, ToolkitError> {
        let has_caption = self.has_visible_caption(child_visible);
        let (box_sz, _, total_lead) = self.leading_span(has_caption);
        let zero = WidgetAxisSize { minimum: 0, natural: 0 };
        if axis == WidgetLayoutAxis::Horizontal {
            let child = if has_caption { measure_child(for_size)? } else { zero };
            return Ok(WidgetAxisSize {
                minimum: child.minimum.saturating_add(total_lead),
                natural: child.natural.saturating_add(total_lead),
            });
        }
        let child = if has_caption {
            measure_child(if for_size > -1 { for_size.saturating_sub(total_lead).max(0) } else { for_size })?
        } else {
            zero
        };
        let floor = box_sz.max(self.min_row_height());
        Ok(WidgetAxisSize {
            minimum: child.minimum.max(floor),
            natural: child.natural.max(floor),
        })
    }

    pub(crate) fn allocate(
        &self,
        widget: &WidgetState,
        rectangle: GdkRectangle,
        inner: GdkRectangle,
        baseline: i32,
        child: Option<&WidgetState>,
    ) -> Result<(), ToolkitError> {
        let has_caption = self.has_visible_caption(child.is_some());
        let (box_sz, icon_span, total_lead) = self.leading_span(has_caption);
        let indicator = GdkRectangle {
            x: if self.leading_left {
                inner.x
            } else {
                inner.x.saturating_add(inner.width).saturating_sub(box_sz)
            },
            y: inner.y.saturating_add((inner.height - box_sz) / 2),
            width: box_sz,
            height: box_sz,
        };
        self.button.inner.indicator_allocation.set(Some(indicator));

        if !self.radio && icon_span > 0 {
            let iw = COMBO_ICON_WIDTH_PX;
            let ih = COMBO_ICON_HEIGHT_PX;
            let ix = if self.leading_left {
                indicator.x.saturating_add(box_sz + self.gap)
            } else {
                indicator.x.saturating_sub(self.gap + iw)
            };
            let iy = inner.y.saturating_add((inner.height - ih) / 2);
            self.button.inner.icon_allocation.set(Some(GdkRectangle { x: ix, y: iy, width: iw, height: ih }));
        } else {
            self.button.inner.icon_allocation.set(None);
        }

        let mut clip = rectangle;
        if let Some(child) = child {
            let area = GdkRectangle {
                x: if self.leading_left { inner.x.saturating_add(total_lead) } else { inner.x },
                y: inner.y,
                width: inner.width.saturating_sub(total_lead).max(0),
                height: inner.height,
            };
            child.size_allocate_with_baseline(area, baseline)?;
            clip = clip.union(&child.clip()).map_err(class_error)?;
        }
        let gadget = GdkRectangle {
            x: indicator.x.saturating_sub(INDICATOR_FOCUS_CLIP_MARGIN),
            y: indicator.y.saturating_sub(INDICATOR_FOCUS_CLIP_MARGIN),
            width: indicator.width.saturating_add(INDICATOR_FOCUS_CLIP_MARGIN * 2),
            height: indicator.height.saturating_add(INDICATOR_FOCUS_CLIP_MARGIN * 2),
        };
        widget.set_allocation_clip(clip.union(&gadget).map_err(class_error)?)
    }

    pub(crate) fn draw(&self, context: &WidgetDrawContext) -> Result<(), ToolkitError> {
        let Some(allocation) = self.button.inner.indicator_allocation.get() else {
            return Ok(());
        };
        if self.radio {
            return crate::radio_button::paint_classic_radio_indicator(
                &self.button,
                context,
                allocation,
                self.checked,
            );
        }
        paint_classic_check_indicator(&self.button, context, allocation, self.checked, self.inconsistent)
    }
}

/// Paints the Classic 18x18 rounded-square CheckButton indicator (unchecked, checked, or mixed)
/// plus optional leading ComboIcon on both CPU and GPU backends.
fn paint_classic_check_indicator(
    button: &CheckButton,
    ctx: &WidgetDrawContext,
    rect: GdkRectangle,
    checked: bool,
    inconsistent: bool,
) -> Result<(), ToolkitError> {
    if rect.width <= 0 || rect.height <= 0 {
        return Ok(());
    }
    let widget = button.widget();
    let flags = widget.get_state_flags();
    let sensitive = !flags.contains(WidgetStateFlags::INSENSITIVE) && widget.is_effectively_sensitive();
    let focused = sensitive && (flags.contains(WidgetStateFlags::FOCUSED) || widget.is_focus());
    let theme = current_theme();
    let style = RadioStyle::current();
    let is_dark = theme.variant == ThemeVariant::Dark;
    let scale = ctx.device_scale();
    let s = snap_thickness(1.0, scale);
    let corner_r = if theme.metrics.sanitized().corner_radius <= 0.0 {
        0.0
    } else {
        CHECK_CORNER_RADIUS_PX
    };

    let checked = checked || button.is_active();
    let inconsistent = inconsistent || button.is_inconsistent();
    let filled_state = checked || inconsistent;
    let has_clock = widget.attached_frame_clock().is_some();
    let vis = *button.inner.visual.borrow();
    let sel_t = if !sensitive {
        if filled_state { 1.0 } else { 0.0 }
    } else if vis.is_animating() && (has_clock || vis.selection_has_progressed()) {
        vis.selection_value()
    } else if filled_state {
        1.0
    } else {
        0.0
    };
    let hover_t = if sensitive {
        if vis.is_animating() && (has_clock || vis.hover_has_progressed()) {
            vis.hover_value()
        } else if vis.hovered || flags.contains(WidgetStateFlags::PRELIGHT) {
            1.0
        } else {
            0.0
        }
    } else {
        0.0
    };
    let pressed = sensitive && (vis.pressed || flags.contains(WidgetStateFlags::ACTIVE));

    let x = snap_coord(f64::from(rect.x), scale);
    let y = snap_coord(f64::from(rect.y), scale);
    let w = f64::from(rect.width);
    let h = f64::from(rect.height);

    // Native GPU SDF RoundedBox fast path when no checkmark polyline or custom vector icon is needed.
    if ctx.records_gpu_commands() && !(checked && !inconsistent && sel_t > 0.02) && button.icon().is_none() {
        let darken_gpu = |c: RgbaPixel| {
            if pressed { crate::window_chrome::scale_rgb_brightness(c, 0.91) } else { c }
        };
        if sensitive && hover_t > 0.01 && style.hover_halo.alpha > 0 {
            let a = (f32::from(style.hover_halo.alpha.max(38)) * hover_t).round().clamp(0.0, 255.0) as u8;
            let hc = RgbaPixel::new(style.hover_halo.red, style.hover_halo.green, style.hover_halo.blue, a);
            let hw = CHECK_HALO_WIDTH_PX.round() as i32;
            let hr = PixelRect::new(
                i64::from(rect.x - hw),
                i64::from(rect.y - hw),
                (rect.width + hw * 2).max(1) as u32,
                (rect.height + hw * 2).max(1) as u32,
            )?;
            let halo_r = if corner_r <= 0.0 { 0.0 } else { corner_r + 2.0 };
            let _ = ctx.fill_rounded_box(hr, halo_r, hc, 0, RgbaPixel::TRANSPARENT);
        }
        let face_col = if !sensitive {
            if filled_state {
                if is_dark { style.disabled_selected_fill } else { RgbaPixel::new(0x9E, 0xAF, 0xC4, 255) }
            } else if is_dark {
                style.disabled_fill
            } else {
                RgbaPixel::new(0xE5, 0xE9, 0xEF, 255)
            }
        } else {
            let unsel = if is_dark { style.unselected_fill_bottom } else { RgbaPixel::new(0xF6, 0xF8, 0xFA, 255) };
            darken_gpu(blend_rgba(unsel, style.selected_fill_bottom, sel_t))
        };
        let rim_col = if !sensitive {
            if filled_state {
                if is_dark { style.disabled_selected_border } else { RgbaPixel::new(0x90, 0x9F, 0xB2, 255) }
            } else if is_dark {
                style.disabled_border
            } else {
                RgbaPixel::new(0xB4, 0xBD, 0xCA, 255)
            }
        } else {
            let empty_rim = if is_dark { style.unselected_border } else { RgbaPixel::new(0x92, 0x9E, 0xAE, 255) };
            let sel_rim = ThemeColor::from_pixel(style.selected_fill_bottom)
                .mix(ThemeColor::from_hex(0x122540), 0.36)
                .pixel();
            blend_rgba(blend_rgba(empty_rim, sel_rim, sel_t), style.hover_border, hover_t)
        };
        let box_rect = PixelRect::new(i64::from(rect.x), i64::from(rect.y), rect.width as u32, rect.height as u32)?;
        let _ = ctx.fill_rounded_box(box_rect, corner_r, face_col, 1, rim_col);
        if inconsistent && sel_t > 0.02 {
            let dw = (10.0 * f64::from(sel_t)).round().max(2.0) as u32;
            let dh = 3u32;
            let dx = i64::from(rect.x) + (i64::from(rect.width) - i64::from(dw)) / 2;
            let dy = i64::from(rect.y) + (i64::from(rect.height) - i64::from(dh)) / 2;
            let mark_col = if sensitive { style.dot_color } else { style.disabled_dot };
            let _ = ctx.fill_rounded_box(PixelRect::new(dx, dy, dw, dh)?, 1.5, mark_col, 0, RgbaPixel::TRANSPARENT);
        }
        if focused && style.focus_ring.alpha > 0 {
            let pad_f = (CHECK_FOCUS_RING_OFFSET_PX + CHECK_FOCUS_RING_WIDTH_PX).round() as i32;
            let fr = PixelRect::new(
                i64::from(rect.x - pad_f),
                i64::from(rect.y - pad_f),
                (rect.width + pad_f * 2).max(1) as u32,
                (rect.height + pad_f * 2).max(1) as u32,
            )?;
            let focus_r = if corner_r <= 0.0 { 0.0 } else { corner_r + f64::from(pad_f) };
            let _ = ctx.fill_rounded_box(
                fr,
                focus_r,
                RgbaPixel::TRANSPARENT,
                CHECK_FOCUS_RING_WIDTH_PX.round() as u32,
                style.focus_ring,
            );
        }
        return Ok(());
    }

    let pad = 8;
    let expanded = PixelRect::new(
        i64::from(rect.x - pad),
        i64::from(rect.y - pad),
        (rect.width + pad * 2) as u32,
        (rect.height + pad * 2) as u32,
    )?;
    let Some(visible) = ctx.clip.intersection(expanded) else {
        return Ok(());
    };
    let clip = Some(VectorClipRect::from_rect(visible)?);
    let mut fills = Vec::with_capacity(12);

    // 1. Discreet 3 px outer hover halo at 15% accent opacity.
    if sensitive && hover_t > 0.01 && style.hover_halo.alpha > 0 {
        let a = (f32::from(style.hover_halo.alpha.max(38)) * hover_t).round().clamp(0.0, 255.0) as u8;
        let halo_col = RgbaPixel::new(style.hover_halo.red, style.hover_halo.green, style.hover_halo.blue, a);
        let halo_r = if corner_r <= 0.0 { 0.0 } else { corner_r + 2.0 };
        let halo = rounded_rect_path(
            x - CHECK_HALO_WIDTH_PX,
            y - CHECK_HALO_WIDTH_PX,
            w + CHECK_HALO_WIDTH_PX * 2.0,
            h + CHECK_HALO_WIDTH_PX * 2.0,
            [halo_r; 4],
        )?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(halo),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(halo_col, RgbProfile::Srgb)),
            },
            clip,
        });
    }

    // 2. Subtle 1 px bottom outer highlight.
    if style.highlights_enabled {
        let bot_hi = if is_dark {
            RgbaPixel::new(0xFF, 0xFF, 0xFF, 22)
        } else {
            RgbaPixel::new(0xFF, 0xFF, 0xFF, 153)
        };
        let hi_path = rounded_rect_path(x, y + 1.0, w, h, [corner_r; 4])?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(hi_path),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(bot_hi, RgbProfile::Srgb)),
            },
            clip,
        });
    }

    // 3. Box face fill (unchecked pale inset -> checked/mixed accent sheen gradient; disabled muted).
    let darken = |c: RgbaPixel| {
        if pressed {
            crate::window_chrome::scale_rgb_brightness(c, 0.91)
        } else {
            c
        }
    };
    let face_path = Arc::new(rounded_rect_path(
        x + s * 0.5,
        y + s * 0.5,
        (w - s).max(1.0),
        (h - s).max(1.0),
        [(corner_r - s * 0.5).max(0.0); 4],
    )?);
    let face_paint = if !sensitive {
        if filled_state {
            let (dt, db) = if is_dark {
                (style.disabled_selected_fill, style.disabled_selected_border)
            } else {
                (RgbaPixel::new(0xAE, 0xBC, 0xCC, 255), RgbaPixel::new(0x94, 0xA4, 0xBC, 255))
            };
            if style.gradients_enabled {
                linear_gradient_paint(x, y, x, y + h, &[(0.0, dt), (1.0, db)])?
            } else {
                VectorPaint::Solid(ProfiledColor::from_pixel(db, RgbProfile::Srgb))
            }
        } else {
            let empty_dis = if is_dark { style.disabled_fill } else { RgbaPixel::new(0xE5, 0xE9, 0xEF, 255) };
            VectorPaint::Solid(ProfiledColor::from_pixel(empty_dis, RgbProfile::Srgb))
        }
    } else if style.gradients_enabled {
        let empty_top = if is_dark { style.unselected_fill_top } else { RgbaPixel::new(0xEC, 0xEF, 0xF4, 255) };
        let empty_bot = style.unselected_fill_bottom;
        let sel_top = ThemeColor::from_pixel(style.selected_fill_bottom)
            .mix(ThemeColor::WHITE, 0.27)
            .pixel();
        let top = darken(blend_rgba(empty_top, sel_top, sel_t));
        let bot = darken(blend_rgba(empty_bot, style.selected_fill_bottom, sel_t));
        let mid_stop = if sel_t > 0.5 { 0.81 } else { 0.67 };
        linear_gradient_paint(x, y, x, y + h, &[(0.0, top), (mid_stop, bot), (1.0, bot)])?
    } else {
        let solid = darken(blend_rgba(style.unselected_fill_bottom, style.selected_fill_bottom, sel_t));
        VectorPaint::Solid(ProfiledColor::from_pixel(solid, RgbProfile::Srgb))
    };
    fills.push(VectorClippedPaintFill {
        fill: VectorPaintFill { path: face_path, rule: PathFillRule::NonZero, paint: face_paint },
        clip,
    });

    // 4. Inner subtle top inset highlight/shadow.
    if style.highlights_enabled || style.shadows_enabled {
        let top_col = if !sensitive {
            RgbaPixel::new(0xFF, 0xFF, 0xFF, 115)
        } else if filled_state {
            RgbaPixel::new(0xFF, 0xFF, 0xFF, 112)
        } else if is_dark {
            style.unselected_inset_shadow
        } else {
            RgbaPixel::new(0x20, 0x2E, 0x47, 36)
        };
        let top_strip = rounded_rect_path(x + s, y + s, (w - s * 2.0).max(1.0), s * 1.2, [0.0; 4])?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(top_strip),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(top_col, RgbProfile::Srgb)),
            },
            clip,
        });
    }

    // 5. Outer 1 px rounded-square border.
    let rim_col = if !sensitive {
        if filled_state {
            if is_dark { style.disabled_selected_border } else { RgbaPixel::new(0x90, 0x9F, 0xB2, 255) }
        } else if is_dark {
            style.disabled_border
        } else {
            RgbaPixel::new(0xB4, 0xBD, 0xCA, 255)
        }
    } else {
        let empty_rim = if is_dark { style.unselected_border } else { RgbaPixel::new(0x92, 0x9E, 0xAE, 255) };
        let sel_rim = ThemeColor::from_pixel(style.selected_fill_bottom)
            .mix(ThemeColor::from_hex(0x122540), 0.36)
            .pixel();
        let base_rim = blend_rgba(empty_rim, sel_rim, sel_t);
        blend_rgba(base_rim, style.hover_border, hover_t)
    };
    let rim = stroke_rounded_rect(
        x + s * 0.5,
        y + s * 0.5,
        (w - s).max(1.0),
        (h - s).max(1.0),
        [(corner_r - s * 0.5).max(0.0); 4],
        s,
    )?;
    fills.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(rim),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(rim_col, RgbProfile::Srgb)),
        },
        clip,
    });

    // 6. Checkmark OR mixed dash (strictly mutually exclusive; vector paths scaled around center).
    if sel_t > 0.02 {
        let mark_col = if sensitive { style.dot_color } else { style.disabled_dot };
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let m_scale = 0.64 + 0.36 * f64::from(sel_t);
        let sx = w / f64::from(CHECK_INDICATOR_SIZE_PX);
        let sy = h / f64::from(CHECK_INDICATOR_SIZE_PX);
        let map_pt = |px: f64, py: f64| -> Result<PathPoint, ToolkitError> {
            let ux = cx + (px - 9.0) * sx * m_scale;
            let uy = cy + (py - 9.0) * sy * m_scale;
            PathPoint::new(ux, uy)
                .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "check mark point"))
        };
        if inconsistent {
            // Centered white horizontal rounded dash (~10 x 2.5 px).
            let dw = 10.0 * sx * m_scale;
            let dh = 2.5 * sy * m_scale;
            let dash = rounded_rect_path(cx - dw * 0.5, cy - dh * 0.5, dw, dh, [dh * 0.5; 4])?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(dash),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(mark_col, RgbProfile::Srgb)),
                },
                clip,
            });
        } else if checked {
            // Crisp white check: (4, 9.1) -> (7.4, 12.5) -> (14, 5.4), 2.25 px round cap & join.
            let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "check mark cmd");
            let mut b = PathBuilder::new();
            b.push(PathCommand::Move(map_pt(4.0, 9.1)?)).map_err(pe)?;
            b.push(PathCommand::Line(map_pt(7.4, 12.5)?)).map_err(pe)?;
            b.push(PathCommand::Line(map_pt(14.0, 5.4)?)).map_err(pe)?;
            let flat = b
                .snapshot()
                .flatten(FlattenOptions::default())
                .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "check mark flatten"))?;
            let opts = StrokeOptions {
                width: CHECK_MARK_STROKE_PX * m_scale,
                cap: StrokeCap::Round,
                join: StrokeJoin::Round,
                ..StrokeOptions::default()
            };
            let geom = StrokeGeometry::prepare(&flat, &opts)
                .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "check mark stroke"))?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(geom.into_flattened()),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(mark_col, RgbProfile::Srgb)),
                },
                clip,
            });
        }
    }

    // 7. Distinct 2 px keyboard focus outline with 2 px gap around the indicator.
    if focused && style.focus_ring.alpha > 0 {
        let expand = CHECK_FOCUS_RING_OFFSET_PX + CHECK_FOCUS_RING_WIDTH_PX * 0.5;
        let fr = if corner_r <= 0.0 { 0.0 } else { corner_r + expand };
        let focus = stroke_rounded_rect(
            x - expand,
            y - expand,
            w + expand * 2.0,
            h + expand * 2.0,
            [fr; 4],
            CHECK_FOCUS_RING_WIDTH_PX,
        )?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(focus),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.focus_ring, RgbProfile::Srgb)),
            },
            clip,
        });
    }

    // 8. Optional leading icon inside the unified hit target (reuses ComboIcon painter).
    let mut custom_image = None;
    if let (Some(icon), Some(ia)) = (button.icon(), button.inner.icon_allocation.get()) {
        let icon_bounds = PixelRect::new(i64::from(ia.x), i64::from(ia.y), ia.width.max(1) as u32, ia.height.max(1) as u32)?;
        if let Some(icon_vis) = ctx.clip.intersection(icon_bounds) {
            let icon_clip = Some(VectorClipRect::from_rect(icon_vis)?);
            if let ComboIcon::Pixels(px) = icon {
                custom_image = Some((px, icon_bounds));
            } else {
                push_combo_icon(
                    &mut fills,
                    &icon,
                    f64::from(ia.x),
                    f64::from(ia.y),
                    style.gradients_enabled,
                    style.shadows_enabled,
                    !sensitive,
                    icon_clip,
                )?;
            }
        }
    }

    ctx.paint_vector_paints_with_compositing(&fills, VectorCompositing::LinearSamples)?;
    if let Some((px, ir)) = custom_image {
        let snap = ImageSnapshot::from_pixels(px);
        let _ = ctx.paint_image(&snap, ir);
    }
    Ok(())
}
