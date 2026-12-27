//! Module: hex_toolkit.radio_button
//! Purpose: Own classic circular RadioButton groups, interruptible selection/hover transitions,
//! theme-resolved Classic Light/Dark/Ocaso indicator painting, and arrow-key group navigation.
//! Created: 2026-10-05
//! Architecture: Extends CheckButton with shared RadioVisualState, mutual-exclusion RadioGroup,
//! accessible RADIO_BUTTON semantics, and unified CPU/GPU vector indicator rendering.

#![deny(unsafe_code)]

use crate::accessibility::AccessibleRole;
use crate::check_button::{CheckButton, CheckButtonPresentation};
use crate::color::{ProfiledColor, RgbProfile};
use crate::css_animation::CssTiming;
use crate::effects::{EffectSettings, current_effect_settings};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame::{blend_rgba, circle_path, linear_gradient_paint, snap_thickness};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::motion::current_motion_settings;
use crate::signal::HandlerId;
use crate::surface::RgbaPixel;
use crate::theme::{Theme, ThemeVariant, current_theme};
use crate::vector_path::PathFillRule;
use crate::vector_render::{VectorClipRect, VectorClippedPaintFill, VectorPaint, VectorPaintFill};
use crate::vector_stroke::{StrokeCap, StrokeGeometry, StrokeJoin, StrokeOptions};
use crate::widget::{
    Button, ButtonClass, PropertyChange, WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext,
    WidgetError, WidgetFocusDirection, WidgetFocusRequest, WidgetState, WidgetStateFlags,
    WidgetStateFlagsChange,
};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::WidgetObject;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const RADIO_INDICATOR_DIAMETER_PX: u32 = 18;
pub const RADIO_INNER_DOT_DIAMETER_PX: u32 = 8;
pub const RADIO_INDICATOR_GAP_PX: u32 = 8;
pub const RADIO_ROW_MIN_HEIGHT_PX: u32 = 31;
pub const RADIO_TOUCH_TARGET_PX: u32 = 44;
pub const RADIO_SELECT_TRANSITION_MS: f32 = 130.0;
pub const RADIO_HOVER_TRANSITION_MS: f32 = 140.0;

const RADIO_HALO_WIDTH_PX: f64 = 3.0;
const RADIO_FOCUS_RING_WIDTH_PX: f64 = 2.0;
const RADIO_FOCUS_RING_OFFSET_PX: f64 = 2.0;
const TRANSITION_EPSILON: f32 = 1e-4;

const RADIO_NAV_MODS: u32 = crate::accelerator::ACCEL_SHIFT
    | crate::accelerator::ACCEL_CONTROL
    | crate::accelerator::ACCEL_ALT
    | crate::accelerator::ACCEL_MOD4
    | crate::accelerator::ACCEL_SUPER
    | crate::accelerator::ACCEL_HYPER
    | crate::accelerator::ACCEL_META;

const NAV_KEYS: [(&str, WidgetFocusDirection); 8] = [
    ("Left", WidgetFocusDirection::Left),
    ("KP_Left", WidgetFocusDirection::Left),
    ("Right", WidgetFocusDirection::Right),
    ("KP_Right", WidgetFocusDirection::Right),
    ("Up", WidgetFocusDirection::Up),
    ("KP_Up", WidgetFocusDirection::Up),
    ("Down", WidgetFocusDirection::Down),
    ("KP_Down", WidgetFocusDirection::Down),
];

/// Theme-resolved colors and effect switches for Classic RadioButton rendering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadioStyle {
    pub unselected_border: RgbaPixel,
    pub unselected_fill_top: RgbaPixel,
    pub unselected_fill_bottom: RgbaPixel,
    pub unselected_inset_shadow: RgbaPixel,
    pub unselected_bottom_highlight: RgbaPixel,
    pub selected_border: RgbaPixel,
    pub selected_fill_top: RgbaPixel,
    pub selected_fill_bottom: RgbaPixel,
    pub selected_top_highlight: RgbaPixel,
    pub selected_bottom_highlight: RgbaPixel,
    pub dot_color: RgbaPixel,
    pub dot_shadow: RgbaPixel,
    pub hover_border: RgbaPixel,
    pub hover_halo: RgbaPixel,
    pub focus_ring: RgbaPixel,
    pub disabled_border: RgbaPixel,
    pub disabled_fill: RgbaPixel,
    pub disabled_highlight: RgbaPixel,
    pub disabled_selected_border: RgbaPixel,
    pub disabled_selected_fill: RgbaPixel,
    pub disabled_dot: RgbaPixel,
    pub gradients_enabled: bool,
    pub shadows_enabled: bool,
    pub highlights_enabled: bool,
}

impl RadioStyle {
    /// Resolves radio indicator styling for Classic Light, Classic Dark, or custom Ocaso themes.
    pub fn resolve(theme: &Theme, effects: &EffectSettings) -> Self {
        let is_dark = theme.variant == ThemeVariant::Dark;
        let defaults = Theme::for_variant(theme.variant);
        let custom_accent = theme.accent != defaults.accent;
        let gradients_enabled = effects.effective_gradients().needs_gradient_pass();
        let shadows_enabled = effects.effective_shadows().needs_shadow_pass();
        let highlights_enabled = effects.effective_border_highlights().needs_rim_pass();

        if is_dark {
            let acc = if custom_accent {
                theme.resolved_accent.base
            } else {
                crate::theme::ThemeColor::from_hex(0x4E76B8)
            };
            let top = acc.mix(crate::theme::ThemeColor::WHITE, 0.24).pixel();
            let bot = acc.pixel();
            let rim = acc.mix(crate::theme::ThemeColor::BLACK, 0.24).pixel();
            let halo = RgbaPixel::new(bot.red, bot.green, bot.blue, 52);
            let focus = theme.palette.borders.focus_ring.pixel();
            let dis_acc = acc.mix(crate::theme::ThemeColor::from_hex(0x363C49), 0.55).pixel();
            Self {
                unselected_border: RgbaPixel::new(0x55, 0x5E, 0x70, 255),
                unselected_fill_top: RgbaPixel::new(0x1B, 0x1E, 0x26, 255),
                unselected_fill_bottom: RgbaPixel::new(0x28, 0x2C, 0x36, 255),
                unselected_inset_shadow: RgbaPixel::new(0x05, 0x07, 0x0B, 96),
                unselected_bottom_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 28),
                selected_border: rim,
                selected_fill_top: top,
                selected_fill_bottom: bot,
                selected_top_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 82),
                selected_bottom_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 32),
                dot_color: RgbaPixel::WHITE,
                dot_shadow: RgbaPixel::new(0x08, 0x16, 0x36, 96),
                hover_border: bot,
                hover_halo: halo,
                focus_ring: focus,
                disabled_border: RgbaPixel::new(0x3B, 0x41, 0x4F, 255),
                disabled_fill: RgbaPixel::new(0x23, 0x27, 0x30, 255),
                disabled_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 16),
                disabled_selected_border: dis_acc,
                disabled_selected_fill: dis_acc,
                disabled_dot: RgbaPixel::new(0xC2, 0xC8, 0xD4, 255),
                gradients_enabled,
                shadows_enabled,
                highlights_enabled,
            }
        } else {
            let acc = if custom_accent {
                theme.resolved_accent.base
            } else {
                crate::theme::ThemeColor::from_hex(0x41659F)
            };
            let top = if custom_accent {
                acc.mix(crate::theme::ThemeColor::WHITE, 0.28).pixel()
            } else {
                RgbaPixel::new(0x72, 0x93, 0xC4, 255)
            };
            let bot = acc.pixel();
            let rim = if custom_accent {
                acc.mix(crate::theme::ThemeColor::BLACK, 0.20).pixel()
            } else {
                RgbaPixel::new(0x35, 0x4F, 0x7C, 255)
            };
            let halo = if custom_accent {
                RgbaPixel::new(bot.red, bot.green, bot.blue, 34)
            } else {
                RgbaPixel::new(0x4B, 0x6D, 0xA2, 32)
            };
            let focus = if custom_accent {
                theme.palette.borders.focus_ring.pixel()
            } else {
                RgbaPixel::new(0x41, 0x65, 0x9F, 255)
            };
            let dis_acc = acc.mix(crate::theme::ThemeColor::from_hex(0xD2D7E0), 0.52).pixel();
            Self {
                unselected_border: RgbaPixel::new(0x94, 0x9D, 0xA9, 255),
                unselected_fill_top: RgbaPixel::new(0xED, 0xEF, 0xF3, 255),
                unselected_fill_bottom: RgbaPixel::new(0xFF, 0xFF, 0xFF, 255),
                unselected_inset_shadow: RgbaPixel::new(0x26, 0x33, 0x44, 37),
                unselected_bottom_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 172),
                selected_border: rim,
                selected_fill_top: top,
                selected_fill_bottom: bot,
                selected_top_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 105),
                selected_bottom_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 189),
                dot_color: RgbaPixel::WHITE,
                dot_shadow: RgbaPixel::new(0x0B, 0x26, 0x5C, 85),
                hover_border: bot,
                hover_halo: halo,
                focus_ring: focus,
                disabled_border: RgbaPixel::new(0xB4, 0xBC, 0xC8, 255),
                disabled_fill: RgbaPixel::new(0xE2, 0xE6, 0xED, 255),
                disabled_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 133),
                disabled_selected_border: dis_acc,
                disabled_selected_fill: dis_acc,
                disabled_dot: RgbaPixel::new(0xF6, 0xF7, 0xFA, 255),
                gradients_enabled,
                shadows_enabled,
                highlights_enabled,
            }
        }
    }

    pub fn current() -> Self {
        Self::resolve(&current_theme(), &current_effect_settings())
    }
}

#[derive(Clone, Copy, Debug)]
struct Channel {
    current: f32,
    start: f32,
    target: f32,
    elapsed_ms: f32,
    duration_ms: f32,
}

impl Channel {
    const fn settled(value: f32, duration_ms: f32) -> Self {
        Self { current: value, start: value, target: value, elapsed_ms: duration_ms, duration_ms }
    }

    fn set_target(&mut self, target: f32, motion_enabled: bool, duration_ms: f32) -> bool {
        let target = target.clamp(0.0, 1.0);
        if (self.target - target).abs() < TRANSITION_EPSILON && (self.current - target).abs() < TRANSITION_EPSILON {
            self.current = target;
            self.target = target;
            return false;
        }
        self.target = target;
        self.duration_ms = duration_ms.max(0.0);
        if !motion_enabled || self.duration_ms <= 0.0 {
            self.current = target;
            self.start = target;
            self.elapsed_ms = self.duration_ms;
            return true;
        }
        self.start = self.current;
        self.elapsed_ms = 0.0;
        true
    }

    fn snap(&mut self) {
        self.current = self.target;
        self.start = self.target;
        self.elapsed_ms = self.duration_ms;
    }

    fn is_animating(&self) -> bool {
        (self.current - self.target).abs() >= TRANSITION_EPSILON
    }

    fn step(&mut self, dt_ms: f32, motion_enabled: bool, timing: CssTiming) -> bool {
        if !self.is_animating() {
            self.current = self.target;
            return false;
        }
        if !motion_enabled || self.duration_ms <= 0.0 {
            self.snap();
            return false;
        }
        self.elapsed_ms = (self.elapsed_ms + dt_ms.max(0.0)).min(self.duration_ms);
        let frac = f64::from(self.elapsed_ms) / f64::from(self.duration_ms);
        let eased = timing.apply(frac) as f32;
        self.current = self.start + (self.target - self.start) * eased;
        if (self.current - self.target).abs() < TRANSITION_EPSILON || self.elapsed_ms >= self.duration_ms {
            self.current = self.target;
            false
        } else {
            true
        }
    }
}

/// Shared animated visual state for one RadioButton (selection 130 ms, hover 140 ms, touch target).
#[derive(Clone, Copy, Debug)]
pub(crate) struct RadioVisualState {
    pub(crate) touch_target: bool,
    pub(crate) hovered: bool,
    pub(crate) pressed: bool,
    selection: Channel,
    hover: Channel,
}

impl RadioVisualState {
    pub(crate) fn new(selected: bool) -> Self {
        let initial = if selected { 1.0 } else { 0.0 };
        Self {
            touch_target: false,
            hovered: false,
            pressed: false,
            selection: Channel::settled(initial, RADIO_SELECT_TRANSITION_MS),
            hover: Channel::settled(0.0, RADIO_HOVER_TRANSITION_MS),
        }
    }

    pub(crate) fn set_selected(&mut self, selected: bool) -> bool {
        let motion = current_motion_settings();
        let dur = motion.scale_duration_ms(RADIO_SELECT_TRANSITION_MS);
        self.selection.set_target(if selected { 1.0 } else { 0.0 }, motion.effective_motion_enabled(), dur)
    }

    pub(crate) fn set_hovered(&mut self, hovered: bool) -> bool {
        self.hovered = hovered;
        let motion = current_motion_settings();
        let dur = motion.scale_duration_ms(RADIO_HOVER_TRANSITION_MS);
        self.hover.set_target(if hovered { 1.0 } else { 0.0 }, motion.effective_motion_enabled(), dur)
    }

    pub(crate) fn set_disabled(&mut self) {
        self.hovered = false;
        self.pressed = false;
        self.hover.set_target(0.0, false, 0.0);
        self.selection.snap();
    }

    pub(crate) fn is_animating(&self) -> bool {
        self.selection.is_animating() || self.hover.is_animating()
    }

    pub(crate) fn selection_value(&self) -> f32 {
        self.selection.current
    }

    pub(crate) fn hover_value(&self) -> f32 {
        self.hover.current
    }

    pub(crate) fn selection_has_progressed(&self) -> bool {
        self.selection.elapsed_ms > 0.0
    }

    pub(crate) fn hover_has_progressed(&self) -> bool {
        self.hover.elapsed_ms > 0.0
    }

    pub(crate) fn step(&mut self, dt_ms: f32) -> bool {
        let enabled = current_motion_settings().effective_motion_enabled();
        let sel_ease = CssTiming::Bezier([0.0, 0.0, 0.58, 1.0]);
        let hov_ease = CssTiming::Bezier([0.25, 0.1, 0.25, 1.0]);
        let a = self.selection.step(dt_ms, enabled, sel_ease);
        let b = self.hover.step(dt_ms, enabled, hov_ease);
        a || b
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadioButtonId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadioGroupId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RadioGroupChangeCause {
    Membership,
    SingletonBoundary,
    Destroyed,
}

struct Group {
    id: RadioGroupId,
    members: RefCell<Vec<WeakRadioButton>>,
}

impl Group {
    fn new() -> Rc<Self> {
        Rc::new(Self { id: RadioGroupId(OwnerId::new()), members: RefCell::new(Vec::new()) })
    }

    fn live_members(&self) -> Vec<RadioButton> {
        self.members
            .borrow()
            .clone()
            .iter()
            .filter_map(WeakRadioButton::upgrade)
            .filter(|m| !m.widget().is_destroyed() && m.inner.group.borrow().as_ref().is_some_and(|g| g.id == self.id))
            .collect()
    }

    fn remove(&self, id: RadioButtonId) {
        self.members.borrow_mut().retain(|m| m.id != id);
    }
}

#[derive(Clone)]
pub struct RadioButtonGroup {
    group: Weak<Group>,
    id: RadioGroupId,
}

impl RadioButtonGroup {
    pub fn id(&self) -> RadioGroupId {
        self.id
    }

    pub fn members(&self) -> Result<Vec<WeakRadioButton>, ToolkitError> {
        let g = self
            .group
            .upgrade()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "radio button: group unavailable"))?;
        Ok(g.live_members().iter().map(RadioButton::downgrade).collect())
    }
}

struct Inner {
    key_controller: RefCell<Option<crate::event_controller::EventControllerKey>>,
    id: RadioButtonId,
    check: CheckButton,
    visual: Rc<RefCell<RadioVisualState>>,
    tick_active: Cell<bool>,
    group: RefCell<Option<Rc<Group>>>,
    base_handler: Cell<Option<HandlerId>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() {
            self.check.widget().disconnect_changed(h);
        }
        if let Some(g) = self.group.get_mut().take() {
            g.remove(self.id);
        }
    }
}

#[derive(Clone)]
pub struct RadioButton {
    inner: Rc<Inner>,
}

#[derive(Clone)]
pub struct WeakRadioButton {
    inner: Weak<Inner>,
    id: RadioButtonId,
}

impl WeakRadioButton {
    pub fn id(&self) -> RadioButtonId {
        self.id
    }

    pub fn upgrade(&self) -> Option<RadioButton> {
        self.inner.upgrade().map(|inner| RadioButton { inner })
    }
}

impl WidgetObject for RadioButton {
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

impl RadioButton {
    pub fn new(label: impl Into<String>) -> Self {
        let label_text = label.into();
        let group = Group::new();
        let class_radio = Rc::new(RefCell::new(None));
        let slot = class_radio.clone();
        let check = CheckButton::with_class_wrapper(label_text.clone(), move |parent| {
            Rc::new(RadioWidgetClass { parent, radio: slot })
        });
        check.widget().install_button_subtype_metadata(crate::widget::ButtonSubtype::Radio);
        check.button().set_class(None).expect("fresh radio composite click policy");
        check.commit_active(true).expect("fresh radio base is live");
        check.widget().set_receives_default(false).expect("fresh radio default policy");
        let visual = Rc::new(RefCell::new(RadioVisualState::new(true)));
        check.install_radio_visual(visual.clone());
        if let Ok(acc) = check.widget().get_accessible() {
            acc.set_role(AccessibleRole::RADIO_BUTTON);
            if !label_text.is_empty() {
                acc.set_name(Some(&label_text));
            }
        }
        let radio = Self {
            inner: Rc::new(Inner {
                key_controller: RefCell::new(None),
                id: RadioButtonId(OwnerId::new()),
                check,
                visual,
                tick_active: Cell::new(false),
                group: RefCell::new(Some(group.clone())),
                base_handler: Cell::new(None),
            }),
        };
        let (read, write) = (radio.downgrade(), radio.downgrade());
        radio
            .widget()
            .install_action_presentation(Some(Rc::new(crate::action::WidgetActionPresentation::toggle(
                move || {
                    read.upgrade()
                        .map(|r| r.is_active())
                        .ok_or_else(|| ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale"))
                },
                move |active| {
                    write
                        .upgrade()
                        .ok_or_else(|| ToolkitError::new(ErrorDomain::Action, ErrorKind::Stale, "widget action sync: stale"))?
                        .set_active(active)
                        .map_err(|e| {
                            ToolkitError::message(
                                ErrorDomain::Action,
                                ErrorKind::InvalidArgument,
                                format!("widget action sync: source: {:?}", Some(Box::new(e))),
                            )
                        })
                },
            ))))
            .expect("fresh RadioButton action projection");
        *class_radio.borrow_mut() = Some(radio.downgrade());
        group.members.borrow_mut().push(radio.downgrade());
        radio
            .button()
            .set_class(Some(Rc::new(RadioClickClass(radio.downgrade()))))
            .expect("fresh radio click class");
        let weak = radio.downgrade();
        let h = radio
            .widget()
            .connect_changed(move |c| {
                if matches!(c, WidgetChange::Destroyed)
                    && let Some(r) = weak.upgrade()
                    && let Some(g) = r.inner.group.borrow_mut().take()
                {
                    g.remove(r.id());
                }
            })
            .expect("fresh radio base is live");
        radio.inner.base_handler.set(Some(h));
        let weak = radio.downgrade();
        radio
            .widget()
            .set_class_activation_callback(Some(Rc::new(move || {
                let Some(r) = weak.upgrade() else { return Ok(false); };
                r.button().emit_action(crate::widget::ButtonAction::Activate)?;
                Ok(true)
            })))
            .expect("fresh radio activation binding");
        let weak = radio.downgrade();
        radio
            .widget()
            .set_accelerator_action(
                "clicked",
                Some(Rc::new(move || {
                    let Some(r) = weak.upgrade() else { return Ok(false); };
                    r.activate().map_err(|e| e.to_widget_error())?;
                    Ok(true)
                })),
            )
            .expect("fresh radio clicked accelerator action");
        let ctrl = crate::event_controller::EventControllerKey::new(&radio.widget()).expect("fresh radio key controller");
        ctrl.controller().run_as_class_handler(crate::event_controller::ClassHandlerSlot::AfterChainUp);
        let weak = radio.downgrade();
        ctrl.connect_key_pressed(move |ev| {
            if ev.state & RADIO_NAV_MODS != 0 {
                return false;
            }
            let dir = NAV_KEYS
                .into_iter()
                .find_map(|(n, d)| (ev.keyval == crate::keysym::keyval_from_name(n)).then_some(d));
            match (dir, weak.upgrade()) {
                (Some(d), Some(r)) => r.widget().child_focus(d).unwrap_or(false),
                _ => false,
            }
        });
        *radio.inner.key_controller.borrow_mut() = Some(ctrl);
        radio
    }

    pub fn new_from(label: impl Into<String>, source: &RadioButton) -> Result<Self, ToolkitError> {
        let r = Self::new(label);
        r.join_group(Some(source))?;
        Ok(r)
    }

    pub fn new_in_group(group: Option<&RadioButtonGroup>) -> Result<Self, ToolkitError> {
        let r = Self::new("");
        r.button().clear_caption()?;
        if group.is_some() {
            r.set_group(group)?;
        }
        Ok(r)
    }

    pub fn new_with_label(group: Option<&RadioButtonGroup>, label: impl Into<String>) -> Result<Self, ToolkitError> {
        let r = Self::new(label);
        if group.is_some() {
            r.set_group(group)?;
        }
        Ok(r)
    }

    pub fn new_with_mnemonic(group: Option<&RadioButtonGroup>, label: impl Into<String>) -> Result<Self, ToolkitError> {
        let r = Self::new(label);
        r.button().set_use_underline(true)?;
        if group.is_some() {
            r.set_group(group)?;
        }
        Ok(r)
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
        let Some(group) = group else {
            return self.join_group(None);
        };
        let g = group
            .group
            .upgrade()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "radio button: group unavailable"))?;
        let src = g
            .live_members()
            .into_iter()
            .next()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "radio button: group unavailable"))?;
        self.join_group(Some(&src))
    }

    pub fn id(&self) -> RadioButtonId {
        self.inner.id
    }

    pub fn widget(&self) -> WidgetState {
        self.inner.check.widget()
    }

    pub fn button(&self) -> Button {
        self.inner.check.button()
    }

    pub fn indicator_allocation(&self) -> Option<GdkRectangle> {
        self.inner.check.indicator_allocation()
    }

    pub fn draw_indicator(&self, ctx: &crate::gdk_cairo::GdkRasterContext) -> Result<bool, ToolkitError> {
        self.inner.check.draw_indicator(ctx)
    }

    pub fn downgrade(&self) -> WeakRadioButton {
        WeakRadioButton { inner: Rc::downgrade(&self.inner), id: self.id() }
    }

    pub fn is_active(&self) -> bool {
        self.inner.check.is_active()
    }

    pub fn label(&self) -> String {
        self.inner.check.label()
    }

    pub fn set_label(&self, label: impl Into<String>) -> Result<(), WidgetError> {
        let text = label.into();
        self.inner.check.set_label(text.clone())?;
        if let Ok(acc) = self.widget().get_accessible() {
            acc.set_name(if text.is_empty() { None } else { Some(text.as_str()) });
        }
        Ok(())
    }

    pub fn presentation(&self) -> CheckButtonPresentation {
        self.inner.check.presentation()
    }

    pub fn set_inconsistent(&self, mixed: bool) -> Result<(), WidgetError> {
        self.inner.check.set_inconsistent(mixed)
    }

    pub fn set_draw_indicator(&self, draw: bool) -> Result<(), WidgetError> {
        self.inner.check.set_draw_indicator(draw)
    }

    pub fn set_direction(&self, dir: WidgetLayoutDirection) -> Result<(), WidgetError> {
        self.inner.check.set_direction(dir)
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

    pub fn is_animating(&self) -> bool {
        self.inner.visual.borrow().is_animating()
    }

    pub fn selection_progress(&self) -> f32 {
        self.inner.visual.borrow().selection.current
    }

    pub fn hover_progress(&self) -> f32 {
        self.inner.visual.borrow().hover.current
    }

    /// Advances active selection/hover transitions by dt_ms; returns true while still animating.
    pub fn step_transitions(&self, dt_ms: f32) -> bool {
        let active = self.inner.visual.borrow_mut().step(dt_ms);
        let _ = self.widget().queue_draw();
        active
    }

    /// Sets hover state explicitly and starts or reverses the 140 ms hover halo transition.
    pub fn set_hovered(&self, hovered: bool) {
        let effective = hovered && self.widget().is_effectively_sensitive();
        if effective {
            let _ = self.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false);
        } else {
            let _ = self.widget().unset_state_flags(WidgetStateFlags::PRELIGHT);
        }
        if self.inner.visual.borrow_mut().set_hovered(effective) {
            self.schedule_transition_tick();
            let _ = self.widget().queue_draw();
        }
    }

    /// Sets pressed state with immediate visual feedback while sensitive.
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

    fn sync_selection_visual(&self, active: bool) {
        if self.inner.visual.borrow_mut().set_selected(active) {
            self.schedule_transition_tick();
        }
        if let Ok(acc) = self.widget().get_accessible() {
            acc.notify_selected(active);
        }
    }

    fn schedule_transition_tick(&self) {
        if !self.is_animating() || self.inner.tick_active.get() {
            return;
        }
        if self.widget().attached_frame_clock().is_none() {
            return;
        }
        self.inner.tick_active.set(true);
        let weak = self.downgrade();
        let last_us = Rc::new(Cell::new(None::<i64>));
        let _ = self.widget().add_tick_callback(move |tick| {
            let Some(radio) = weak.upgrade() else { return false; };
            let now = tick.clock.get_frame_time().unwrap_or(0);
            let dt_ms = last_us.replace(Some(now)).map_or(16.0, |prev| (now - prev).max(0) as f32 * 0.001);
            let still_running = radio.step_transitions(dt_ms);
            if !still_running {
                radio.inner.tick_active.set(false);
            }
            still_running
        });
    }

    fn live_group(&self) -> Result<Rc<Group>, ToolkitError> {
        if self.widget().is_destroyed() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"));
        }
        self.inner
            .group
            .borrow()
            .clone()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "radio button: group unavailable"))
    }

    pub fn members(&self) -> Result<Vec<WeakRadioButton>, ToolkitError> {
        Ok(self.live_group()?.live_members().iter().map(RadioButton::downgrade).collect())
    }

    pub fn connect_toggled(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> {
        self.inner.check.connect_toggled(cb)
    }

    pub fn connect_toggled_after(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> {
        self.inner.check.connect_toggled_after(cb)
    }

    pub fn connect_clicked(&self, cb: impl Fn(&()) + 'static) -> Result<HandlerId, WidgetError> {
        self.button().connect_clicked(cb)
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.button().disconnect_clicked(id) || self.inner.check.disconnect(id)
    }

    pub fn join_group(&self, source: Option<&RadioButton>) -> Result<(), ToolkitError> {
        let old = self.live_group()?;
        let dst = match source {
            Some(s) => s.live_group()?,
            None => Group::new(),
        };
        if Rc::ptr_eq(&old, &dst) {
            return Ok(());
        }
        old.remove(self.id());
        dst.members.borrow_mut().insert(0, self.downgrade());
        *self.inner.group.borrow_mut() = Some(dst);
        let active = source.is_none();
        self.set_active(active)?;
        // Snap initial membership state without running a spurious startup animation.
        {
            let mut v = self.inner.visual.borrow_mut();
            v.selection.set_target(if active { 1.0 } else { 0.0 }, false, 0.0);
        }
        Ok(())
    }

    pub fn set_active(&self, active: bool) -> Result<(), ToolkitError> {
        self.live_group()?;
        if self.is_active() == active {
            return Ok(());
        }
        self.click()?;
        self.inner.check.notify_active();
        Ok(())
    }

    pub fn activate(&self) -> Result<(), ToolkitError> {
        self.live_group()?;
        if !self.widget().is_effectively_sensitive() {
            return Ok(());
        }
        Ok(self.button().activate()?)
    }

    fn click(&self) -> Result<(), ToolkitError> {
        self.live_group()?;
        Ok(self.button().clicked()?)
    }

    fn clicked_default(&self) -> Result<(), ToolkitError> {
        let group = self.live_group()?;
        let was_active = self.is_active();
        let peer = group.live_members().into_iter().find(|m| m.id() != self.id() && m.is_active());
        if was_active && peer.is_none() {
            self.widget().queue_draw()?;
            return Ok(());
        }
        let change = self.inner.check.commit_active(!was_active)?;
        self.sync_selection_visual(!was_active);
        let peer_click = match peer.filter(|_| !was_active) {
            Some(p) => p.click(),
            None => Ok(()),
        };
        if let Some(c) = change {
            self.inner.check.emit_active(&c);
        }
        self.widget().queue_draw()?;
        peer_click
    }

    pub fn set_group_property(&self, source: Option<&RadioButton>) -> Result<(), ToolkitError> {
        let _freeze = self.widget().freeze_notify();
        self.join_group(source)
    }

    pub(crate) fn focus_default(&self, direction: WidgetFocusDirection) -> Result<bool, ToolkitError> {
        let group = self.live_group()?;
        if !self.presentation().draw_indicator {
            return Ok(self.widget().focus_default()?);
        }
        let members = group.live_members();
        if !self.widget().is_focus() {
            if members
                .iter()
                .rfind(|m| m.is_active() && m.widget().is_visible())
                .is_some_and(|m| m.id() != self.id())
            {
                return Ok(false);
            }
            self.widget().grab_focus()?;
            return Ok(true);
        }
        if matches!(direction, WidgetFocusDirection::TabForward | WidgetFocusDirection::TabBackward) {
            return Ok(false);
        }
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
            if !wid.get_realized() {
                continue;
            }
            let Some((cx, cy)) = wid.translate_coordinates(&root, 0, 0)? else { continue; };
            let a = wid.allocation();
            let (cx, cy, cw, ch) = (i64::from(cx), i64::from(cy), i64::from(a.width), i64::from(a.height));
            let rej = if vert {
                cx + cw <= x
                    || cx >= x + w
                    || (direction == WidgetFocusDirection::Down && cy + ch < y + h)
                    || (direction == WidgetFocusDirection::Up && cy > y)
            } else {
                cy + ch <= y
                    || cy >= y + h
                    || (direction == WidgetFocusDirection::Right && cx + cw < x + w)
                    || (direction == WidgetFocusDirection::Left && cx > x)
            };
            if radio.id() == self.id() || !rej {
                cands.push((radio, cx, cy, cw, ch));
            }
        }
        cands.sort_by(|a, b| {
            let (ma, mb, ca, cb, cross) = if vert {
                (a.2 + a.4 / 2, b.2 + b.4 / 2, a.1 + a.3 / 2, b.1 + b.3 / 2, x + w / 2)
            } else {
                (a.1 + a.3 / 2, b.1 + b.3 / 2, a.2 + a.4 / 2, b.2 + b.4 / 2, y + h / 2)
            };
            ma.cmp(&mb).then_with(|| {
                let d = (ca - cross).abs().cmp(&(cb - cross).abs());
                if rev { d.reverse() } else { d }
            })
        });
        if rev {
            cands.reverse();
        }
        let ok = |c: &&(RadioButton, i64, i64, i64, i64)| c.0.widget().get_mapped() && c.0.widget().is_effectively_sensitive();
        let next = cands
            .iter()
            .position(|c| c.0.id() == self.id())
            .and_then(|p| cands.iter().skip(p + 1).find(ok))
            .or_else(|| cands.iter().find(ok));
        if let Some((next, ..)) = next {
            next.widget().grab_focus()?;
            next.set_active(true)?;
        }
        Ok(true)
    }
}

/// Paints the Classic 18x18 circular radio indicator with all 8 interactive states on CPU and GPU.
pub(crate) fn paint_classic_radio_indicator(
    button: &CheckButton,
    ctx: &WidgetDrawContext,
    rect: GdkRectangle,
    checked: bool,
) -> Result<(), ToolkitError> {
    if rect.width <= 0 || rect.height <= 0 {
        return Ok(());
    }
    let widget = button.widget();
    let flags = widget.get_state_flags();
    let sensitive = !flags.contains(WidgetStateFlags::INSENSITIVE) && widget.is_effectively_sensitive();
    let focused = sensitive && (flags.contains(WidgetStateFlags::FOCUSED) || widget.is_focus());
    let style = RadioStyle::current();
    let scale = ctx.device_scale();
    let stroke_w = snap_thickness(1.0, scale);

    let checked = checked || button.is_active();
    let has_clock = widget.attached_frame_clock().is_some();
    let (sel_t, hover_t, pressed) = match button.radio_visual() {
        Some(v) => {
            let state = *v.borrow();
            let sel = if !sensitive {
                if checked { 1.0 } else { 0.0 }
            } else if state.is_animating() && (has_clock || state.selection_has_progressed()) {
                state.selection.current
            } else if checked {
                1.0
            } else {
                0.0
            };
            let hov = if sensitive {
                if state.hover.is_animating() && (has_clock || state.hover_has_progressed()) {
                    state.hover.current
                } else if state.hovered || flags.contains(WidgetStateFlags::PRELIGHT) {
                    1.0
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let pr = sensitive && (state.pressed || flags.contains(WidgetStateFlags::ACTIVE));
            (sel, hov, pr)
        }
        None => (
            if checked { 1.0 } else { 0.0 },
            if sensitive && flags.contains(WidgetStateFlags::PRELIGHT) { 1.0 } else { 0.0 },
            sensitive && flags.contains(WidgetStateFlags::ACTIVE),
        ),
    };

    let d = f64::from(rect.width.min(rect.height));
    let r = d * 0.5;
    let cx = f64::from(rect.x) + f64::from(rect.width) * 0.5;
    let cy = f64::from(rect.y) + f64::from(rect.height) * 0.5;

    // Native GPU SDF RoundedBox fast path (zero CPU ImageQuad fallback for standard radios).
    if ctx.records_gpu_commands() {
        let darken_gpu = |c: RgbaPixel| {
            if pressed { crate::window_chrome::scale_rgb_brightness(c, 0.91) } else { c }
        };
        if sensitive && hover_t > 0.01 && style.hover_halo.alpha > 0 {
            let ha = (f32::from(style.hover_halo.alpha) * hover_t).round().clamp(0.0, 255.0) as u8;
            let hc = RgbaPixel::new(style.hover_halo.red, style.hover_halo.green, style.hover_halo.blue, ha);
            let hw = RADIO_HALO_WIDTH_PX.round() as i32;
            let hr = PixelRect::new(
                i64::from(rect.x - hw),
                i64::from(rect.y - hw),
                (rect.width + hw * 2).max(1) as u32,
                (rect.height + hw * 2).max(1) as u32,
            )?;
            let _ = ctx.fill_rounded_box(hr, r + RADIO_HALO_WIDTH_PX, hc, 0, RgbaPixel::TRANSPARENT);
        }
        let face_col = if !sensitive {
            blend_rgba(style.disabled_fill, style.disabled_selected_fill, sel_t)
        } else {
            let unsel = blend_rgba(style.unselected_fill_top, style.unselected_fill_bottom, 0.5);
            let sel = blend_rgba(style.selected_fill_top, style.selected_fill_bottom, 0.5);
            darken_gpu(blend_rgba(unsel, sel, sel_t))
        };
        let rim_col = if !sensitive {
            blend_rgba(style.disabled_border, style.disabled_selected_border, sel_t)
        } else {
            let base = blend_rgba(style.unselected_border, style.selected_border, sel_t);
            let hov = blend_rgba(base, style.hover_border, hover_t);
            if pressed { crate::window_chrome::scale_rgb_brightness(hov, 0.88) } else { hov }
        };
        let box_rect = PixelRect::new(i64::from(rect.x), i64::from(rect.y), rect.width as u32, rect.height as u32)?;
        let _ = ctx.fill_rounded_box(box_rect, r, face_col, 1, rim_col);
        if sel_t > 0.02 {
            let dot_d = (f64::from(RADIO_INNER_DOT_DIAMETER_PX) * f64::from(sel_t)).round().max(1.0) as u32;
            let dx = (cx - f64::from(dot_d) * 0.5).round() as i64;
            let dy = (cy - f64::from(dot_d) * 0.5).round() as i64;
            let dot_col = if sensitive { style.dot_color } else { style.disabled_dot };
            let dr = PixelRect::new(dx, dy, dot_d, dot_d)?;
            let _ = ctx.fill_rounded_box(dr, f64::from(dot_d) * 0.5, dot_col, 0, RgbaPixel::TRANSPARENT);
        }
        if focused && style.focus_ring.alpha > 0 {
            let pad_f = (RADIO_FOCUS_RING_OFFSET_PX + RADIO_FOCUS_RING_WIDTH_PX).round() as i32;
            let fr = PixelRect::new(
                i64::from(rect.x - pad_f),
                i64::from(rect.y - pad_f),
                (rect.width + pad_f * 2).max(1) as u32,
                (rect.height + pad_f * 2).max(1) as u32,
            )?;
            let _ = ctx.fill_rounded_box(
                fr,
                r + f64::from(pad_f),
                RgbaPixel::TRANSPARENT,
                RADIO_FOCUS_RING_WIDTH_PX.round() as u32,
                style.focus_ring,
            );
        }
        return Ok(());
    }
    let pad = 8;
    let expanded = PixelRect::new(
        i64::from(rect.x) - pad,
        i64::from(rect.y) - pad,
        rect.width as u32 + (pad as u32) * 2,
        rect.height as u32 + (pad as u32) * 2,
    )?;
    let Some(visible) = ctx.clip.intersection(expanded) else {
        return Ok(());
    };
    let clip = Some(VectorClipRect::from_rect(visible)?);
    let mut fills = Vec::with_capacity(8);

    // 1. Discreet outer hover halo (3 px soft accent ring, animated over 140 ms).
    if sensitive && hover_t > 0.01 && style.hover_halo.alpha > 0 {
        let halo_alpha = (f32::from(style.hover_halo.alpha) * hover_t).round().clamp(0.0, 255.0) as u8;
        let halo_col = RgbaPixel::new(style.hover_halo.red, style.hover_halo.green, style.hover_halo.blue, halo_alpha);
        let halo_path = circle_path(cx, cy, r + RADIO_HALO_WIDTH_PX)?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(halo_path),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(halo_col, RgbProfile::Srgb)),
            },
            clip,
        });
    }

    // 2. Subtle bottom outer white highlight (gives crisp Classic inset lift).
    if sensitive && style.highlights_enabled {
        let hi_col = blend_rgba(style.unselected_bottom_highlight, style.selected_bottom_highlight, sel_t);
        if hi_col.alpha > 0 {
            let hi_path = circle_path(cx, cy + 0.9, r)?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(hi_path),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(hi_col, RgbProfile::Srgb)),
                },
                clip,
            });
        }
    }

    // 3. Outer circular fill (blends unselected pale face -> selected blue gradient).
    let face_path = Arc::new(circle_path(cx, cy, (r - stroke_w * 0.5).max(1.0))?);
    let darken = |c: RgbaPixel| {
        if pressed {
            crate::window_chrome::scale_rgb_brightness(c, 0.91)
        } else {
            c
        }
    };
    let face_paint = if !sensitive {
        let col = blend_rgba(style.disabled_fill, style.disabled_selected_fill, sel_t);
        VectorPaint::Solid(ProfiledColor::from_pixel(col, RgbProfile::Srgb))
    } else if style.gradients_enabled {
        let top = darken(blend_rgba(style.unselected_fill_top, style.selected_fill_top, sel_t));
        let bot = darken(blend_rgba(style.unselected_fill_bottom, style.selected_fill_bottom, sel_t));
        let stop_mid = if sel_t > 0.5 { 0.75 } else { 0.65 };
        linear_gradient_paint(cx, cy - r, cx, cy + r, &[(0.0, top), (stop_mid, bot), (1.0, bot)])?
    } else {
        let solid = darken(blend_rgba(style.unselected_fill_bottom, style.selected_fill_bottom, sel_t));
        VectorPaint::Solid(ProfiledColor::from_pixel(solid, RgbProfile::Srgb))
    };
    fills.push(VectorClippedPaintFill {
        fill: VectorPaintFill { path: face_path, rule: PathFillRule::NonZero, paint: face_paint },
        clip,
    });

    // 4. Inner subtle shading/highlight ring.
    if style.highlights_enabled || style.shadows_enabled {
        let inner_ring = stroke_circle(cx, cy, (r - stroke_w * 1.4).max(1.0), stroke_w)?;
        let inner_top = if !sensitive {
            style.disabled_highlight
        } else {
            blend_rgba(style.unselected_inset_shadow, style.selected_top_highlight, sel_t)
        };
        let inner_bot = RgbaPixel::new(inner_top.red, inner_top.green, inner_top.blue, 0);
        if inner_top.alpha > 0 {
            let paint = linear_gradient_paint(cx, cy - r, cx, cy + r, &[(0.0, inner_top), (0.55, inner_bot), (1.0, inner_bot)])?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill { path: Arc::new(inner_ring), rule: PathFillRule::NonZero, paint },
                clip,
            });
        }
    }

    // 5. Outer rim border.
    let rim_color = if !sensitive {
        blend_rgba(style.disabled_border, style.disabled_selected_border, sel_t)
    } else {
        let base_rim = blend_rgba(style.unselected_border, style.selected_border, sel_t);
        let hovered_rim = blend_rgba(base_rim, style.hover_border, hover_t);
        if pressed {
            crate::window_chrome::scale_rgb_brightness(hovered_rim, 0.88)
        } else {
            hovered_rim
        }
    };
    let rim_stroke = stroke_circle(cx, cy, (r - stroke_w * 0.5).max(1.0), stroke_w)?;
    fills.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(rim_stroke),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(rim_color, RgbProfile::Srgb)),
        },
        clip,
    });

    // 6. Centered 8x8 white inner dot (scaled smoothly by selection progress).
    if sel_t > 0.02 {
        let dot_r = (f64::from(RADIO_INNER_DOT_DIAMETER_PX) * 0.5) * f64::from(sel_t);
        if sensitive && style.shadows_enabled && style.dot_shadow.alpha > 0 {
            let shadow_path = circle_path(cx, cy + 0.85, dot_r + 0.35)?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(shadow_path),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.dot_shadow, RgbProfile::Srgb)),
                },
                clip,
            });
        }
        let dot_col = if sensitive { style.dot_color } else { style.disabled_dot };
        let dot_path = circle_path(cx, cy, dot_r)?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(dot_path),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(dot_col, RgbProfile::Srgb)),
            },
            clip,
        });
    }

    // 7. Distinct keyboard focus ring outside the indicator (never clipped).
    if focused && style.focus_ring.alpha > 0 {
        let focus_r = r + RADIO_FOCUS_RING_OFFSET_PX + RADIO_FOCUS_RING_WIDTH_PX * 0.5;
        let focus_stroke = stroke_circle(cx, cy, focus_r, RADIO_FOCUS_RING_WIDTH_PX)?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(focus_stroke),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.focus_ring, RgbProfile::Srgb)),
            },
            clip,
        });
    }

    ctx.paint_vector_paints(&fills)
}

fn stroke_circle(cx: f64, cy: f64, radius: f64, stroke_width: f64) -> Result<crate::vector_path::FlattenedPath, ToolkitError> {
    let base = circle_path(cx, cy, radius)?;
    let opts = StrokeOptions {
        width: stroke_width.max(0.25),
        cap: StrokeCap::Round,
        join: StrokeJoin::Round,
        ..StrokeOptions::default()
    };
    let geom = StrokeGeometry::prepare(&base, &opts)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "radio stroke"))?;
    Ok(geom.into_flattened())
}

struct RadioClickClass(WeakRadioButton);

impl ButtonClass for RadioClickClass {
    fn clicked(&self, _: &Button) {
        if let Some(r) = self.0.upgrade() {
            let _ = r.clicked_default();
        }
    }
}

struct RadioWidgetClass {
    parent: Rc<dyn WidgetClass>,
    radio: Rc<RefCell<Option<WeakRadioButton>>>,
}

impl WidgetClass for RadioWidgetClass {
    fn can_draw_directly(&self) -> bool {
        true
    }

    fn direction_changed(&self, w: &WidgetState, p: WidgetLayoutDirection) {
        self.parent.direction_changed(w, p);
    }

    fn state_flags_changed(&self, change: &WidgetStateFlagsChange) {
        self.parent.state_flags_changed(change);
        let Some(r) = self.radio.borrow().as_ref().and_then(WeakRadioButton::upgrade) else {
            return;
        };
        let cur = change.current;
        if cur.contains(WidgetStateFlags::INSENSITIVE) {
            r.inner.visual.borrow_mut().set_disabled();
            return;
        }
        let hovered = cur.contains(WidgetStateFlags::PRELIGHT);
        let pressed = cur.contains(WidgetStateFlags::ACTIVE);
        let changed = {
            let mut v = r.inner.visual.borrow_mut();
            v.pressed = pressed;
            v.set_hovered(hovered)
        };
        if changed {
            r.schedule_transition_tick();
            let _ = r.widget().queue_draw();
        }
    }

    fn draw(&self, d: &WidgetDraw) -> bool {
        self.parent.draw(d)
    }

    fn draw_checked(&self, d: &WidgetDraw) -> Result<bool, ToolkitError> {
        self.parent.draw_checked(d)
    }

    fn mnemonic_activate(&self, w: &WidgetState, g: bool) -> Result<bool, WidgetError> {
        self.parent.mnemonic_activate(w, g)
    }

    fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode {
        self.parent.get_request_mode(w)
    }

    fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize {
        self.parent.get_preferred_width(w)
    }

    fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize {
        self.parent.get_preferred_height(w)
    }

    fn get_preferred_width_for_height(&self, w: &WidgetState, h: i32) -> WidgetAxisSize {
        self.parent.get_preferred_width_for_height(w, h)
    }

    fn get_preferred_height_for_width(&self, w: &WidgetState, wi: i32) -> WidgetAxisSize {
        self.parent.get_preferred_height_for_width(w, wi)
    }

    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, b: i32) -> Result<(), ToolkitError> {
        self.parent.size_allocate(w, a, b)
    }

    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let Some(r) = self.radio.borrow().as_ref().and_then(WeakRadioButton::upgrade) else {
            return Ok(false);
        };
        r.focus_default(req.direction).map_err(|e| e.to_widget_error())
    }
}
