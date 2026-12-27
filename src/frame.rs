//! Module: hex_toolkit.frame
//! Purpose: Own Base Frame container, relief styles, interrupted caption borders, and shared
//! rounded-rectangle vector painting helpers for Classic Light, Classic Dark, and Ocaso themes.
//! Created: 2026-10-05
//! Architecture: Extends Frame and AspectFrame with orthogonal FrameRelief, LabelAlignment caption
//! placement, independent content padding and corner radius, and unified CPU/GPU vector drawing.

#![deny(unsafe_code)]

use crate::accessibility::AccessibleRole;
use crate::color::{ProfiledColor, RgbProfile};
use crate::effects::{EffectSettings, current_effect_settings};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame_layout::{
    FrameAllocation, FrameBoxMetrics, FrameChildMeasureSpec, FrameComputedChild, FrameInsets,
    FrameLayout, FrameMeasureContext, FrameMeasureQuery,
};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::label_decoration::LabelAlignment;
use crate::scaling::ScaleFactor;
use crate::signal::{HandlerId, Signal};
use crate::surface::RgbaPixel;
use crate::theme::{Theme, ThemeVariant, current_theme};
use crate::vector_path::{
    FlattenOptions, FlattenedPath, PathBuilder, PathCommand, PathFillRule, PathPoint,
};
use crate::vector_render::{
    VectorClipRect, VectorClippedPaintFill, VectorGradientInterpolation, VectorGradientSpread,
    VectorGradientStop, VectorLinearGradient, VectorPaint, VectorPaintFill,
};
use crate::vector_stroke::{StrokeCap, StrokeGeometry, StrokeJoin, StrokeOptions};
use crate::widget::{
    Label, WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext, WidgetError,
    WidgetNativeClassFuture, WidgetState,
};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAxisSize, WidgetLayoutAxis, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const FRAME_CHILD_SLOTS: usize = 2;
pub const FRAME_CENTER_ALIGNMENT: f32 = 0.5;
pub const MIN_FRAME_ASPECT_RATIO: f64 = 0.0001;
pub const MAX_FRAME_ASPECT_RATIO: f64 = 10_000.0;
pub const DEFAULT_FRAME_ASPECT_RATIO: f32 = 1.0;

pub const FRAME_CAPTION_STYLE_CLASS: &str = "frame-caption";
pub const FRAME_CAPTION_CLEARANCE_PX: f64 = 8.0;
pub const FRAME_DEFAULT_PADDING_H_PX: i32 = 18;
pub const FRAME_DEFAULT_PADDING_V_PX: i32 = 10;
pub const FRAME_DEFAULT_CORNER_RADIUS_PX: f64 = 8.0;

const FRAME_BORDER_NODE: &str = "border";
const FRAME_FLAT_CLASS: &str = "flat";
const FRAME_VISUAL_BORDER_INSET_PX: i32 = 2;
const FRAME_SHADOW_CLIP_MARGIN_PX: i32 = 4;
const QUARTER_ARC_KAPPA: f64 = 0.552_284_749_830_793_6;

type ComputeChildResult = Result<FrameComputedChild, ToolkitError>;

fn lerr(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, kind, msg)
}

fn lmsg(kind: ErrorKind, msg: String) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Layout, kind, msg)
}

fn provider_err(e: impl fmt::Display) -> ToolkitError {
    lmsg(ErrorKind::InvalidArgument, format!("frame measure: provider rejected: {:?}", e.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameSlot {
    Content,
    Label,
}

impl FrameSlot {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Content => 0,
            Self::Label => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameChildId {
    owner: OwnerId,
    sequence: u64,
}

pub use crate::widget_layout::FrameShadowType;

/// Visual relief style of a Base Frame, independent of caption, alignment, padding, and radius.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum FrameRelief {
    None,
    #[default]
    Outline,
    Raised,
    Sunken,
    Etched,
}

impl FrameRelief {
    pub const fn to_shadow_type(self) -> FrameShadowType {
        match self {
            Self::None => FrameShadowType::None,
            Self::Outline => FrameShadowType::EtchedIn,
            Self::Raised => FrameShadowType::Out,
            Self::Sunken => FrameShadowType::In,
            Self::Etched => FrameShadowType::EtchedOut,
        }
    }

    pub const fn from_shadow_type(shadow: FrameShadowType) -> Self {
        match shadow {
            FrameShadowType::None => Self::None,
            FrameShadowType::In => Self::Sunken,
            FrameShadowType::Out => Self::Raised,
            FrameShadowType::EtchedIn | FrameShadowType::EtchedOut => Self::Etched,
        }
    }
}

/// Theme-resolved colors, radii, and effect toggles for Base Frame painting across themes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStyle {
    pub corner_radius: f64,
    pub stroke_width: f64,
    pub caption_clearance: f64,
    pub outline_border: RgbaPixel,
    pub raised_fill_top: RgbaPixel,
    pub raised_fill_bottom: RgbaPixel,
    pub raised_fill_caption: RgbaPixel,
    pub raised_highlight: RgbaPixel,
    pub raised_shadow: RgbaPixel,
    pub raised_inner_highlight: RgbaPixel,
    pub raised_inner_shadow: RgbaPixel,
    pub raised_outer_rim: RgbaPixel,
    pub raised_drop_shadow: RgbaPixel,
    pub sunken_fill_top: RgbaPixel,
    pub sunken_fill_bottom: RgbaPixel,
    pub sunken_fill_caption: RgbaPixel,
    pub sunken_shadow: RgbaPixel,
    pub sunken_highlight: RgbaPixel,
    pub sunken_inset_shadow: RgbaPixel,
    pub sunken_outer_rim: RgbaPixel,
    pub sunken_bottom_highlight: RgbaPixel,
    pub etched_groove: RgbaPixel,
    pub etched_highlight: RgbaPixel,
    pub gradients_enabled: bool,
    pub shadows_enabled: bool,
    pub highlights_enabled: bool,
}

impl FrameStyle {
    /// Resolves frame palette and effect switches for Classic Light, Classic Dark, or Ocaso themes.
    pub fn resolve(theme: &Theme, effects: &EffectSettings) -> Self {
        let is_dark = theme.variant == ThemeVariant::Dark;
        let defaults = Theme::for_variant(theme.variant);
        let custom = theme.palette.surfaces.window != defaults.palette.surfaces.window
            || theme.palette.borders.default != defaults.palette.borders.default;

        let gradients_enabled = effects.effective_gradients().needs_gradient_pass();
        let shadows_enabled = effects.effective_shadows().needs_shadow_pass();
        let highlights_enabled = effects.effective_border_highlights().needs_rim_pass();
        let corner_radius = theme.metrics.sanitized().corner_radius;
        let stroke_width = theme.metrics.sanitized().border_width.clamp(1.0, 4.0);

        let mut style = if is_dark {
            Self {
                corner_radius,
                stroke_width,
                caption_clearance: FRAME_CAPTION_CLEARANCE_PX,
                outline_border: RgbaPixel::new(0x49, 0x52, 0x64, 255),
                raised_fill_top: RgbaPixel::new(0xFF, 0xFF, 0xFF, 20),
                raised_fill_bottom: RgbaPixel::new(0xFF, 0xFF, 0xFF, 6),
                raised_fill_caption: RgbaPixel::new(0xFF, 0xFF, 0xFF, 12),
                raised_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 62),
                raised_shadow: RgbaPixel::new(0x09, 0x0B, 0x10, 200),
                raised_inner_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 28),
                raised_inner_shadow: RgbaPixel::new(0x0B, 0x0E, 0x14, 110),
                raised_outer_rim: RgbaPixel::new(0x0B, 0x0E, 0x14, 110),
                raised_drop_shadow: RgbaPixel::new(0x05, 0x07, 0x0C, 96),
                sunken_fill_top: RgbaPixel::new(0x09, 0x0C, 0x12, 86),
                sunken_fill_bottom: RgbaPixel::new(0x0E, 0x12, 0x1A, 32),
                sunken_fill_caption: RgbaPixel::new(0x0B, 0x0E, 0x16, 52),
                sunken_shadow: RgbaPixel::new(0x09, 0x0C, 0x12, 210),
                sunken_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 52),
                sunken_inset_shadow: RgbaPixel::new(0x05, 0x07, 0x0C, 110),
                sunken_outer_rim: RgbaPixel::new(0x49, 0x52, 0x64, 96),
                sunken_bottom_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 32),
                etched_groove: RgbaPixel::new(0x0A, 0x0D, 0x14, 200),
                etched_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 44),
                gradients_enabled,
                shadows_enabled,
                highlights_enabled,
            }
        } else {
            Self {
                corner_radius,
                stroke_width,
                caption_clearance: FRAME_CAPTION_CLEARANCE_PX,
                outline_border: RgbaPixel::new(0xA8, 0xB1, 0xBE, 255),
                raised_fill_top: RgbaPixel::new(0xFC, 0xFD, 0xFF, 128),
                raised_fill_bottom: RgbaPixel::new(0xE0, 0xE6, 0xEF, 96),
                raised_fill_caption: RgbaPixel::new(0xFF, 0xFF, 0xFF, 54),
                raised_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 255),
                raised_shadow: RgbaPixel::new(0x96, 0xA1, 0xB0, 255),
                raised_inner_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 166),
                raised_inner_shadow: RgbaPixel::new(0xB0, 0xBC, 0xC9, 84),
                raised_outer_rim: RgbaPixel::new(0xA1, 0xAC, 0xB7, 90),
                raised_drop_shadow: RgbaPixel::new(0x29, 0x38, 0x4D, 37),
                sunken_fill_top: RgbaPixel::new(0xD4, 0xDB, 0xE5, 134),
                sunken_fill_bottom: RgbaPixel::new(0xE5, 0xEB, 0xF1, 43),
                sunken_fill_caption: RgbaPixel::new(0xB6, 0xC4, 0xD3, 44),
                sunken_shadow: RgbaPixel::new(0x98, 0xA5, 0xB3, 255),
                sunken_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 255),
                sunken_inset_shadow: RgbaPixel::new(0x21, 0x31, 0x4C, 43),
                sunken_outer_rim: RgbaPixel::new(0xB0, 0xBF, 0xCC, 74),
                sunken_bottom_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 120),
                etched_groove: RgbaPixel::new(0x9E, 0xA9, 0xB7, 255),
                etched_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 245),
                gradients_enabled,
                shadows_enabled,
                highlights_enabled,
            }
        };

        if custom {
            let b = theme.palette.borders.default.pixel();
            let s = theme.palette.borders.strong.pixel();
            style.outline_border = b;
            style.etched_groove = s;
            style.raised_shadow = s;
            style.sunken_shadow = s;
            style.raised_outer_rim = RgbaPixel::new(b.red, b.green, b.blue, 110);
            style.sunken_outer_rim = RgbaPixel::new(b.red, b.green, b.blue, 96);
        }

        style
    }

    pub fn current() -> Self {
        Self::resolve(&current_theme(), &current_effect_settings())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameLabelAlignment {
    x: f32,
    y: f32,
}

impl Default for FrameLabelAlignment {
    fn default() -> Self {
        Self { x: 0.0, y: FRAME_CENTER_ALIGNMENT }
    }
}

impl FrameLabelAlignment {
    pub fn new(x: f32, y: f32) -> Result<Self, ToolkitError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(lerr(ErrorKind::InvalidArgument, "frame: nonfinite policy"));
        }
        Ok(Self { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0) })
    }

    pub(crate) fn clamped(x: f32, y: f32) -> Self {
        Self { x: crate::widget::clamp_unit_f32(x), y: crate::widget::clamp_unit_f32(y) }
    }

    pub const fn x(self) -> f32 {
        self.x
    }

    pub const fn y(self) -> f32 {
        self.y
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectFramePolicy {
    x: f32,
    y: f32,
    ratio: f32,
    obey_child: bool,
}

impl Default for AspectFramePolicy {
    fn default() -> Self {
        Self {
            x: FRAME_CENTER_ALIGNMENT,
            y: FRAME_CENTER_ALIGNMENT,
            ratio: DEFAULT_FRAME_ASPECT_RATIO,
            obey_child: true,
        }
    }
}

impl AspectFramePolicy {
    pub fn new(x: f32, y: f32, ratio: f32, obey_child: bool) -> Result<Self, ToolkitError> {
        if !x.is_finite() || !y.is_finite() || !ratio.is_finite() {
            return Err(lerr(ErrorKind::InvalidArgument, "frame: nonfinite policy"));
        }
        Ok(Self {
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
            ratio: ratio.clamp(MIN_FRAME_ASPECT_RATIO as f32, MAX_FRAME_ASPECT_RATIO as f32),
            obey_child,
        })
    }

    pub(crate) fn clamped(x: f32, y: f32, ratio: f32, obey_child: bool) -> Self {
        let ratio = if ratio.is_nan() {
            DEFAULT_FRAME_ASPECT_RATIO
        } else {
            ratio.clamp(MIN_FRAME_ASPECT_RATIO as f32, MAX_FRAME_ASPECT_RATIO as f32)
        };
        Self {
            x: crate::widget::clamp_unit_f32(x),
            y: crate::widget::clamp_unit_f32(y),
            ratio,
            obey_child,
        }
    }

    pub const fn x(self) -> f32 {
        self.x
    }

    pub const fn y(self) -> f32 {
        self.y
    }

    pub const fn ratio(self) -> f32 {
        self.ratio
    }

    pub const fn obey_child(self) -> bool {
        self.obey_child
    }
}

#[derive(Clone)]
pub struct FrameChildSnapshot {
    pub id: FrameChildId,
    pub slot: FrameSlot,
    pub object: OwnedWidget,
    pub widget: WidgetState,
}

#[derive(Clone)]
pub struct FrameSnapshot {
    pub children: [Option<FrameChildSnapshot>; FRAME_CHILD_SLOTS],
    pub label_alignment: FrameLabelAlignment,
    pub shadow: FrameShadowType,
    pub relief: FrameRelief,
    pub content_padding: FrameInsets,
    pub corner_radius: Option<f64>,
    pub aspect: Option<AspectFramePolicy>,
    pub allocation: Option<FrameAllocation>,
}

struct State {
    owner: OwnerId,
    next_child: u64,
    snapshot: FrameSnapshot,
    handlers: [Option<HandlerId>; FRAME_CHILD_SLOTS],
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    state: RefCell<State>,
    shadow_notify: Signal<FrameShadowType>,
    destroy_handler: Cell<Option<HandlerId>>,
    metrics: Cell<Option<FrameBoxMetrics>>,
    class_error: RefCell<Option<String>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.destroy_handler.take() {
            self.widget.disconnect_changed(h);
        }
        let s = self.state.get_mut();
        for (child, h) in s.snapshot.children.iter().zip(&mut s.handlers) {
            if let Some(child) = child {
                if let Some(h) = h.take() {
                    child.widget.disconnect_changed(h);
                }
                child.widget.release_container_parent(s.owner);
            }
        }
    }
}

#[derive(Clone)]
pub struct Frame {
    inner: Rc<Inner>,
}

crate::impl_rc_handle!(Frame => Inner, inner);
pub type WeakFrame = crate::handle::WeakHandle<Frame>;

impl Default for Frame {
    fn default() -> Self {
        Self::empty(None)
    }
}

impl WidgetObject for Frame {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }

    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if self.child(FrameSlot::Content).is_some() {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::InvalidArgument,
                "widget child addition: refused",
            ));
        }
        self.set_content(Some(child.clone())).map_err(ToolkitError::class)
    }

    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let target = child.widget_state();
        let id = [FrameSlot::Content, FrameSlot::Label]
            .into_iter()
            .filter_map(|s| self.child(s))
            .find(|e| e.widget.shares_state_with(&target))
            .map(|e| e.id)
            .ok_or_else(|| {
                ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child")
            })?;
        self.remove(id).map_err(ToolkitError::class)
    }

    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        Ok(self
            .inner
            .state
            .borrow()
            .snapshot
            .children
            .iter()
            .flatten()
            .map(|c| c.object.clone())
            .collect())
    }
}

impl Frame {
    fn empty(aspect: Option<AspectFramePolicy>) -> Self {
        let name = if aspect.is_some() { "GtkAspectFrame" } else { "GtkFrame" };
        let default_padding = FrameInsets {
            left: FRAME_DEFAULT_PADDING_H_PX,
            right: FRAME_DEFAULT_PADDING_H_PX,
            top: FRAME_DEFAULT_PADDING_V_PX,
            bottom: FRAME_DEFAULT_PADDING_V_PX,
        };
        let frame = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(
                    Rc::new(FrameWidgetClass(weak.clone())),
                    name,
                    "frame",
                ),
                state: RefCell::new(State {
                    owner: OwnerId::new(),
                    next_child: 0,
                    handlers: [None; FRAME_CHILD_SLOTS],
                    snapshot: FrameSnapshot {
                        children: [None, None],
                        label_alignment: FrameLabelAlignment::default(),
                        shadow: FrameShadowType::default(),
                        relief: FrameRelief::default(),
                        content_padding: default_padding,
                        corner_radius: None,
                        aspect,
                        allocation: None,
                    },
                }),
                shadow_notify: Signal::new(),
                destroy_handler: Cell::new(None),
                metrics: Cell::new(None),
                class_error: RefCell::new(None),
            }),
        };
        let body = frame.downgrade();
        frame
            .widget()
            .set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new))
            .expect("fresh concrete body capture");
        if let Ok(acc) = frame.widget().get_accessible() {
            acc.set_role(AccessibleRole::PANEL);
        }
        let weak = frame.downgrade();
        let h = frame
            .inner
            .widget
            .connect_changed(move |c| {
                if matches!(c, WidgetChange::Destroyed)
                    && let Some(f) = weak.upgrade()
                {
                    f.destroy_children();
                }
            })
            .expect("new frame state is live");
        frame.inner.destroy_handler.set(Some(h));
        frame
    }

    pub fn new(label: Option<&str>) -> Result<Self, ToolkitError> {
        let frame = Self::default();
        if let Some(l) = label {
            frame.set_label(Some(l))?;
        }
        Ok(frame)
    }

    pub fn widget(&self) -> WidgetState {
        self.inner.widget.clone()
    }

    pub fn downgrade(&self) -> WeakFrame {
        crate::handle::RcHandle::downgrade(self)
    }

    pub fn snapshot(&self) -> FrameSnapshot {
        self.inner.state.borrow().snapshot.clone()
    }

    pub fn child(&self, slot: FrameSlot) -> Option<FrameChildSnapshot> {
        self.inner.state.borrow().snapshot.children[slot.index()].clone()
    }

    pub fn label(&self) -> Option<String> {
        self.child(FrameSlot::Label)?
            .object
            .downcast_ref::<Label>()
            .map(Label::text)
    }

    pub fn get_label_widget(&self) -> Option<OwnedWidget> {
        self.child(FrameSlot::Label).map(|c| c.object)
    }

    pub fn label_alignment(&self) -> FrameLabelAlignment {
        self.inner.state.borrow().snapshot.label_alignment
    }

    pub fn caption_alignment(&self) -> LabelAlignment {
        LabelAlignment::from_xalign(self.label_alignment().x())
    }

    pub fn set_caption_alignment(&self, alignment: LabelAlignment) {
        self.set_label_alignment(alignment.to_xalign(), self.label_alignment().y());
    }

    pub fn shadow_type(&self) -> FrameShadowType {
        self.inner.state.borrow().snapshot.shadow
    }

    pub fn relief(&self) -> FrameRelief {
        self.inner.state.borrow().snapshot.relief
    }

    pub fn content_padding(&self) -> FrameInsets {
        self.inner.state.borrow().snapshot.content_padding
    }

    pub fn corner_radius(&self) -> Option<f64> {
        self.inner.state.borrow().snapshot.corner_radius
    }

    pub fn resolved_corner_radius(&self) -> f64 {
        self.corner_radius()
            .unwrap_or_else(|| FrameStyle::current().corner_radius)
            .max(0.0)
    }

    pub(crate) fn caption_edge_inset(&self) -> i32 {
        let r = self.resolved_corner_radius().ceil() as i32;
        r.max(8) + FRAME_CAPTION_CLEARANCE_PX as i32 + 4
    }

    pub fn aspect_policy(&self) -> Option<AspectFramePolicy> {
        self.inner.state.borrow().snapshot.aspect
    }

    pub fn take_class_error(&self) -> Option<String> {
        self.inner.class_error.borrow_mut().take()
    }

    fn live(&self) -> Result<(), ToolkitError> {
        if self.inner.widget.is_destroyed() {
            Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"))
        } else {
            Ok(())
        }
    }

    pub fn set_child(&self, slot: FrameSlot, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        let widget = object.as_ref().map(OwnedWidget::widget_state);
        let old = self.child(slot);
        if match (&old, &widget) {
            (None, None) => true,
            (Some(o), Some(w)) => o.widget.shares_state_with(w),
            _ => false,
        } {
            return Ok(());
        }
        let mut transitions = Vec::with_capacity(FRAME_CHILD_SLOTS);
        if let Some(o) = old.as_ref().filter(|c| !c.widget.is_destroyed()) {
            transitions.push(o.widget.prepare_parent_transition(None)?);
        }
        if let Some(w) = &widget {
            transitions.push(w.prepare_parent_transition(Some(&self.widget()))?);
        }
        let replacement = match (object, widget) {
            (Some(o), Some(w)) => Some(self.adopt(slot, o, w)?),
            _ => None,
        };
        let resize = old.as_ref().is_some_and(|c| c.widget.is_visible())
            || replacement.as_ref().is_some_and(|(c, _)| c.widget.is_visible());
        let (rep_child, handler) = match replacement {
            Some((c, h)) => (Some(c), Some(h)),
            None => (None, None),
        };
        let old_handler = {
            let mut s = self.inner.state.borrow_mut();
            let idx = slot.index();
            if let Some(o) = &old {
                o.widget.release_container_parent(s.owner);
            }
            s.snapshot.children[idx] = rep_child;
            s.snapshot.allocation = None;
            std::mem::replace(&mut s.handlers[idx], handler)
        };
        if let (Some(o), Some(h)) = (&old, old_handler) {
            o.widget.disconnect_changed(h);
        }
        if slot == FrameSlot::Label
            && let Ok(acc) = self.widget().get_accessible()
        {
            acc.set_name(self.label().as_deref());
        }
        self.publish_slot_change(slot, transitions, resize)
    }

    fn adopt(
        &self,
        slot: FrameSlot,
        object: OwnedWidget,
        widget: WidgetState,
    ) -> Result<(FrameChildSnapshot, HandlerId), ToolkitError> {
        let id = {
            let mut s = self.inner.state.borrow_mut();
            s.next_child += 1;
            FrameChildId { owner: s.owner, sequence: s.next_child }
        };
        widget.claim_container_parent(id.owner, &self.inner.widget)?;
        let weak = self.downgrade();
        match widget.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed)
                && let Some(f) = weak.upgrade()
            {
                let _ = f.remove_inner(id, true);
            }
        }) {
            Ok(h) => Ok((FrameChildSnapshot { id, slot, object, widget }, h)),
            Err(e) => {
                widget.release_container_parent(id.owner);
                Err(e)
            }
        }
    }

    pub fn set_content(&self, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        self.set_child(FrameSlot::Content, object)
    }

    pub fn set_label_widget(&self, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        self.set_child(FrameSlot::Label, object)
    }

    pub fn set_label(&self, text: Option<&str>) -> Result<(), ToolkitError> {
        self.live()?;
        let obj = match text {
            Some(t) => {
                let l = Label::new(t);
                if let Ok(ctx) = l.widget().get_style_context() {
                    let _ = ctx.add_class(FRAME_CAPTION_STYLE_CLASS);
                }
                l.widget().set_visible(true)?;
                Some(OwnedWidget::new(l))
            }
            None => None,
        };
        self.set_label_widget(obj)
    }

    pub fn remove(&self, id: FrameChildId) -> Result<(), ToolkitError> {
        self.remove_inner(id, false)
    }

    fn remove_inner(&self, id: FrameChildId, destroyed: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let (slot, child, handler) = {
            let s = self.inner.state.borrow();
            if id.owner != s.owner {
                return Err(lerr(ErrorKind::ForeignChild, "frame: foreign child"));
            }
            let slot = s
                .snapshot
                .children
                .iter()
                .flatten()
                .find(|c| c.id == id)
                .map(|c| c.slot)
                .ok_or_else(|| lerr(ErrorKind::NotFound, "frame: missing child"))?;
            let idx = slot.index();
            (slot, s.snapshot.children[idx].clone(), s.handlers[idx])
        };
        let child = child.ok_or_else(|| lerr(ErrorKind::NotFound, "frame: missing child"))?;
        let transition = (!destroyed && !child.widget.is_destroyed())
            .then(|| child.widget.prepare_parent_transition(None))
            .transpose()?;
        {
            let mut s = self.inner.state.borrow_mut();
            child.widget.release_container_parent(s.owner);
            let idx = slot.index();
            s.handlers[idx] = None;
            s.snapshot.children[idx] = None;
            s.snapshot.allocation = None;
        }
        if let Some(h) = handler {
            child.widget.disconnect_changed(h);
        }
        self.publish_slot_change(slot, transition.into_iter().collect(), child.widget.is_visible())
    }

    fn publish_slot_change(
        &self,
        slot: FrameSlot,
        transitions: Vec<crate::widget::WidgetParentTransition>,
        resize: bool,
    ) -> Result<(), ToolkitError> {
        for t in transitions {
            t.publish_now()?;
        }
        if resize && self.widget().is_visible() {
            self.widget().queue_resize()?;
        }
        if slot == FrameSlot::Label {
            let _f = self.widget().freeze_notify();
            self.widget().notify_property("label-widget");
            self.widget().notify_property("label");
        }
        Ok(())
    }

    fn notify_changed(&self, names: &[(&'static str, bool)]) {
        let _f = self.widget().freeze_notify();
        for &(name, changed) in names {
            if changed {
                self.widget().notify_property(name);
            }
        }
    }

    fn commit(&self, resize: bool, edit: impl FnOnce(&mut FrameSnapshot)) -> Result<(), ToolkitError> {
        self.live()?;
        edit(&mut self.inner.state.borrow_mut().snapshot);
        if resize {
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    pub fn set_label_alignment(&self, x: f32, y: f32) {
        if self.widget().is_destroyed() {
            return;
        }
        let align = FrameLabelAlignment::clamped(x, y);
        let prev = self.label_alignment();
        let _ = self.commit(true, |s| {
            if s.label_alignment != align {
                s.label_alignment = align;
                s.allocation = None;
            }
        });
        let _ = self.widget().queue_draw();
        self.notify_changed(&[
            ("label-xalign", prev.x() != align.x()),
            ("label-yalign", prev.y() != align.y()),
        ]);
    }

    pub fn set_relief(&self, relief: FrameRelief) -> Result<(), ToolkitError> {
        self.live()?;
        let shadow = relief.to_shadow_type();
        let prev_relief = {
            let mut s = self.inner.state.borrow_mut();
            if s.snapshot.relief == relief && s.snapshot.shadow == shadow {
                return Ok(());
            }
            let prev = s.snapshot.relief;
            s.snapshot.relief = relief;
            s.snapshot.shadow = shadow;
            if (prev == FrameRelief::None) != (relief == FrameRelief::None) {
                s.snapshot.allocation = None;
            }
            prev
        };
        if (prev_relief == FrameRelief::None) != (relief == FrameRelief::None) {
            self.widget().queue_resize()?;
        }
        self.widget().queue_draw()?;
        self.widget().notify_property("shadow-type");
        self.inner.shadow_notify.emit(&shadow);
        Ok(())
    }

    pub fn set_shadow_type(&self, shadow: FrameShadowType) -> Result<(), ToolkitError> {
        self.live()?;
        let relief = FrameRelief::from_shadow_type(shadow);
        let prev = {
            let mut s = self.inner.state.borrow_mut();
            if s.snapshot.shadow == shadow && s.snapshot.relief == relief {
                return Ok(());
            }
            let prev = s.snapshot.shadow;
            s.snapshot.shadow = shadow;
            s.snapshot.relief = relief;
            if (prev == FrameShadowType::None) != (shadow == FrameShadowType::None) {
                s.snapshot.allocation = None;
            }
            prev
        };
        if (prev == FrameShadowType::None) != (shadow == FrameShadowType::None) {
            self.widget().queue_resize()?;
        }
        self.widget().queue_draw()?;
        self.widget().notify_property("shadow-type");
        self.inner.shadow_notify.emit(&self.shadow_type());
        Ok(())
    }

    pub fn set_padding(&self, horizontal: i32, vertical: i32) -> Result<(), ToolkitError> {
        let h = horizontal.max(0);
        let v = vertical.max(0);
        self.set_content_padding(FrameInsets { left: h, right: h, top: v, bottom: v })
    }

    pub fn set_content_padding(&self, insets: FrameInsets) -> Result<(), ToolkitError> {
        self.live()?;
        let clamped = FrameInsets {
            left: insets.left.max(0),
            right: insets.right.max(0),
            top: insets.top.max(0),
            bottom: insets.bottom.max(0),
        };
        self.commit(true, |s| {
            if s.content_padding != clamped {
                s.content_padding = clamped;
                s.allocation = None;
            }
        })
    }

    pub fn set_corner_radius(&self, radius: Option<f64>) -> Result<(), ToolkitError> {
        self.live()?;
        let next = match radius {
            Some(r) if !r.is_finite() || r < 0.0 => {
                return Err(lerr(ErrorKind::InvalidArgument, "frame: invalid corner radius"));
            }
            Some(r) => Some(r.min(crate::theme::MAX_THEME_CORNER_RADIUS_PX)),
            None => None,
        };
        self.commit(true, |s| {
            if s.corner_radius != next {
                s.corner_radius = next;
                s.allocation = None;
            }
        })?;
        self.widget().queue_draw()
    }

    /// Returns the horizontal border interruption span around the active caption, if present.
    pub fn caption_gap(&self) -> Option<(f64, f64)> {
        let alloc = self.snapshot().allocation?;
        let label_rect = alloc.label?;
        let bounds = alloc.border_box.pixel_rect().ok()?;
        let style = FrameStyle::current();
        compute_caption_gap(bounds, label_rect, self.child(FrameSlot::Label).as_ref(), style.caption_clearance)
    }

    crate::signal_methods! {
        pub connect connect_shadow_notify(&FrameShadowType) => [inner.shadow_notify];
        pub disconnect disconnect_shadow_notify => [inner.shadow_notify];
    }

    fn set_aspect(&self, policy: AspectFramePolicy) -> Result<(), ToolkitError> {
        let cur = self
            .aspect_policy()
            .ok_or_else(|| lerr(ErrorKind::InvalidArgument, "frame: not aspect frame"))?;
        let changed = cur != policy;
        self.commit(changed, |s| {
            if changed {
                s.aspect = Some(policy);
                s.allocation = None;
            }
        })?;
        self.notify_changed(&[
            ("xalign", cur.x() != policy.x()),
            ("yalign", cur.y() != policy.y()),
            ("ratio", cur.ratio() != policy.ratio()),
            ("obey-child", cur.obey_child() != policy.obey_child()),
        ]);
        Ok(())
    }

    fn destroy_children(&self) {
        let (children, handlers) = {
            let mut s = self.inner.state.borrow_mut();
            let c = std::mem::replace(&mut s.snapshot.children, [None, None]);
            let h = std::mem::replace(&mut s.handlers, [None; FRAME_CHILD_SLOTS]);
            for child in c.iter().flatten() {
                child.widget.release_container_parent(s.owner);
            }
            (c, h)
        };
        for (c, h) in children.iter().zip(handlers) {
            if let (Some(c), Some(h)) = (c, h) {
                c.widget.disconnect_changed(h);
            }
        }
        for c in children.iter().flatten() {
            c.widget.destroy();
        }
    }

    pub(crate) fn border_style(&self) -> Result<crate::css::CssComputedStyle, ToolkitError> {
        self.live()
            .map_err(|e| lmsg(ErrorKind::InvalidArgument, format!("frame border: frame: {e:?}")))?;
        let ctx = self
            .widget()
            .get_style_context()
            .map_err(|e| lmsg(ErrorKind::Style, format!("frame border: style: {e:?}")))?;
        let classes: &[&str] = if self.relief() == FrameRelief::None {
            &[FRAME_FLAT_CLASS]
        } else {
            &[]
        };
        let style = ctx
            .capture()
            .and_then(|root| root.child(FRAME_BORDER_NODE, classes, ctx.get_state()))
            .map_err(|e| lmsg(ErrorKind::InvalidText, format!("frame border: context: {e:?}")))?;
        Ok(style.computed())
    }

    fn resolved_box_metrics(&self) -> Result<FrameBoxMetrics, ToolkitError> {
        if let Some(m) = self.inner.metrics.get() {
            return Ok(m);
        }
        let css = frame_css_box_metrics(self.border_style()?)?;
        let snap = self.snapshot();
        let pad = snap.content_padding;
        let border = if snap.relief == FrameRelief::None {
            0
        } else {
            FRAME_VISUAL_BORDER_INSET_PX
        };
        Ok(FrameBoxMetrics {
            extents: FrameInsets {
                left: css.extents.left.max(pad.left + border),
                right: css.extents.right.max(pad.right + border),
                top: css.extents.top.max(pad.top + border),
                bottom: css.extents.bottom.max(pad.bottom + border),
            },
            minimum_width: css.minimum_width,
            minimum_height: css.minimum_height,
        })
    }

    pub fn draw_border(
        &self,
        context: &WidgetDrawContext,
        label_ink: Option<PixelRect>,
    ) -> Result<(), ToolkitError> {
        let snap = self.snapshot();
        let alloc = snap
            .allocation
            .ok_or_else(|| lerr(ErrorKind::NotFound, "frame border: missing allocation"))?;
        if snap.relief == FrameRelief::None {
            return Ok(());
        }
        let bounds = alloc.border_box.pixel_rect()?;
        if bounds.is_empty() {
            return Ok(());
        }
        let style = FrameStyle::current();
        let radius = snap.corner_radius.unwrap_or(style.corner_radius).max(0.0);
        let gap = match (alloc.label, label_ink) {
            (Some(l), Some(ink)) => {
                let gl = (ink.x() as f64 - style.caption_clearance).clamp(bounds.x() as f64, bounds.right() as f64);
                let gr = (ink.right() as f64 + style.caption_clearance).clamp(gl, bounds.right() as f64);
                let _ = l;
                (gr > gl).then_some((gl, gr))
            }
            (Some(l), None) => compute_caption_gap(
                bounds,
                l,
                self.child(FrameSlot::Label).as_ref(),
                style.caption_clearance,
            ),
            _ => None,
        };
        paint_classic_frame(context, bounds, snap.relief, radius, gap, &style)
    }

    pub fn set_box_metrics(&self, metrics: FrameBoxMetrics) -> Result<(), ToolkitError> {
        FrameLayout::new(
            self.label_alignment(),
            self.aspect_policy(),
            metrics,
            self.widget().direction(),
        )?;
        if self.inner.metrics.get() == Some(metrics) {
            return Ok(());
        }
        self.live()?;
        self.inner.metrics.set(Some(metrics));
        self.commit(true, |s| s.allocation = None)
    }

    pub(crate) fn dispatch_compute_child_allocation(
        &self,
        _bounds: PixelRect,
        parent: &mut dyn FnMut() -> ComputeChildResult,
    ) -> ComputeChildResult {
        self.live()?;
        parent()
    }

    fn outer_metrics(&self) -> Result<Option<FrameBoxMetrics>, ToolkitError> {
        self.live()?;
        if !self.widget().is_visible() {
            return Ok(None);
        }
        let ctx = self
            .widget()
            .get_style_context()
            .map_err(|e| provider_err(lmsg(ErrorKind::Style, format!("frame border: style: {e:?}"))))?;
        let style = ctx
            .capture()
            .map_err(|e| provider_err(lmsg(ErrorKind::InvalidText, format!("frame border: context: {e:?}"))))?;
        frame_css_box_metrics(style.computed()).map(Some).map_err(provider_err)
    }

    fn content_bounds(metrics: Option<FrameBoxMetrics>, bounds: PixelRect) -> Result<PixelRect, ToolkitError> {
        let Some(m) = metrics else {
            return PixelRect::new(0, 0, 0, 0);
        };
        let shrink = |ext: u32, axis| -> Result<u32, ToolkitError> {
            u32::try_from((i64::from(ext) - axis_extent(&m, axis)).max(0))
                .map_err(|_| lerr(ErrorKind::Overflow, "frame layout: arithmetic overflow"))
        };
        PixelRect::new(
            bounds.x() + i64::from(m.extents.left),
            bounds.y() + i64::from(m.extents.top),
            shrink(bounds.width(), WidgetLayoutAxis::Horizontal)?,
            shrink(bounds.height(), WidgetLayoutAxis::Vertical)?,
        )
    }

    pub fn compute_child_allocation(&self, bounds: PixelRect) -> ComputeChildResult {
        let content = Self::content_bounds(self.outer_metrics()?, bounds)?;
        self.measurement_context()?.compute_child_allocation(content, &mut Self::measure_query)
    }

    fn measurement_context(&self) -> Result<FrameMeasureContext, ToolkitError> {
        let snap = self.snapshot();
        let specs = snap
            .children
            .iter()
            .flatten()
            .map(|c| Ok(FrameChildMeasureSpec { id: c.id, mode: c.widget.request_mode().map_err(provider_err)? }))
            .collect::<Result<Vec<_>, ToolkitError>>()?;
        FrameMeasureContext::new(
            self,
            &specs,
            self.resolved_box_metrics().map_err(provider_err)?,
            self.widget().direction(),
        )
    }

    fn measure_query(query: &FrameMeasureQuery) -> Result<crate::layout::RequestedSize, ToolkitError> {
        let child = query
            .object
            .upgrade()
            .ok_or_else(|| lerr(ErrorKind::NotFound, "frame measure: unknown child"))?;
        let size = child
            .widget_state()
            .preferred_axis(query.axis, query.for_size.map_or(-1, |s| s as i32))
            .map_err(provider_err)?;
        crate::layout::RequestedSize::new(size.minimum as u32, size.natural as u32)
    }

    pub(crate) fn measure_body(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        if for_size < -1 {
            return Err(lerr(ErrorKind::InvalidArgument, "frame measure: invalid constraint"));
        }
        let Some(m) = self.outer_metrics()? else {
            return Ok(WidgetAxisSize { minimum: 0, natural: 0 });
        };
        let opp = match axis {
            WidgetLayoutAxis::Horizontal => WidgetLayoutAxis::Vertical,
            WidgetLayoutAxis::Vertical => WidgetLayoutAxis::Horizontal,
        };
        let constraint = (for_size >= 0).then(|| (i64::from(for_size) - axis_extent(&m, opp)).max(0) as u32);
        let measured = self.measurement_context()?.measure(axis, constraint, &mut Self::measure_query)?;
        let floor = match axis {
            WidgetLayoutAxis::Horizontal => m.minimum_width,
            WidgetLayoutAxis::Vertical => m.minimum_height,
        };
        let adj = |v: u32| {
            i32::try_from(i64::from(v.max(floor)) + axis_extent(&m, axis))
                .map_err(|_| lerr(ErrorKind::Overflow, "frame layout: arithmetic overflow"))
        };
        Ok(WidgetAxisSize { minimum: adj(measured.minimum())?, natural: adj(measured.natural())? })
    }

    pub fn allocate_body(&self, rect: GdkRectangle, _baseline: i32) -> Result<FrameAllocation, ToolkitError> {
        let (Ok(w), Ok(h)) = (u32::try_from(rect.width), u32::try_from(rect.height)) else {
            return Err(lerr(ErrorKind::InvalidArgument, "frame measure: invalid constraint"));
        };
        let bounds = PixelRect::new(i64::from(rect.x), i64::from(rect.y), w, h)
            .map_err(|_| lerr(ErrorKind::InvalidArgument, "frame measure: invalid constraint"))?;
        let content = Self::content_bounds(self.outer_metrics()?, bounds)?;
        let children = self.snapshot().children;
        let alloc = self.measurement_context()?.allocate(content, &mut Self::measure_query)?;
        self.commit(false, |s| s.allocation = Some(alloc.clone()))?;
        let mut clip = GdkRectangle {
            x: rect.x.saturating_sub(FRAME_SHADOW_CLIP_MARGIN_PX),
            y: rect.y.saturating_sub(FRAME_SHADOW_CLIP_MARGIN_PX),
            width: rect.width.saturating_add(FRAME_SHADOW_CLIP_MARGIN_PX * 2),
            height: rect.height.saturating_add(FRAME_SHADOW_CLIP_MARGIN_PX * 2),
        };
        for slot in [FrameSlot::Label, FrameSlot::Content] {
            let geom = match slot {
                FrameSlot::Content => alloc.content,
                FrameSlot::Label => alloc.label,
            };
            if let (Some(c), Some(g)) = (&children[slot.index()], geom) {
                c.widget
                    .size_allocate_with_baseline(
                        GdkRectangle { x: g.x, y: g.y, width: g.width, height: g.height },
                        NO_WIDGET_BASELINE,
                    )
                    .map_err(provider_err)?;
                if let Ok(u) = clip.union(&c.widget.clip()) {
                    clip = u;
                }
            }
        }
        let _ = self.widget().set_allocation_clip(clip);
        Ok(alloc)
    }
}

#[derive(Clone)]
pub struct AspectFrame {
    frame: Frame,
}

impl crate::handle::RcHandle for AspectFrame {
    type Inner = Inner;

    fn as_rc(&self) -> &Rc<Self::Inner> {
        &self.frame.inner
    }

    fn from_rc(inner: Rc<Self::Inner>) -> Self {
        Self { frame: Frame { inner } }
    }
}

pub type WeakAspectFrame = crate::handle::WeakHandle<AspectFrame>;

impl Default for AspectFrame {
    fn default() -> Self {
        Self { frame: Frame::empty(Some(AspectFramePolicy::default())) }
    }
}

impl WidgetObject for AspectFrame {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }

    fn add_child(&self, c: &OwnedWidget) -> Result<(), ToolkitError> {
        self.frame.add_child(c)
    }

    fn remove_child(&self, c: &OwnedWidget) -> Result<(), ToolkitError> {
        self.frame.remove_child(c)
    }

    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.frame.show_all_children()
    }
}

impl AspectFrame {
    pub fn new(label: Option<&str>, policy: AspectFramePolicy) -> Result<Self, ToolkitError> {
        let a = Self { frame: Frame::empty(Some(policy)) };
        if let Some(l) = label {
            a.frame.set_label(Some(l))?;
        }
        Ok(a)
    }

    pub fn frame(&self) -> Frame {
        self.frame.clone()
    }

    pub fn downgrade(&self) -> WeakAspectFrame {
        crate::handle::RcHandle::downgrade(self)
    }

    pub fn widget(&self) -> WidgetState {
        self.frame.widget()
    }

    pub fn policy(&self) -> AspectFramePolicy {
        self.frame.aspect_policy().expect("aspect frame retains policy")
    }

    pub fn set(&self, x: f32, y: f32, ratio: f32, obey_child: bool) {
        if !self.widget().is_destroyed() {
            let _ = self.frame.set_aspect(AspectFramePolicy::clamped(x, y, ratio, obey_child));
        }
    }
}

fn compute_caption_gap(
    bounds: PixelRect,
    label_rect: crate::frame_layout::FrameRectangle,
    label_child: Option<&FrameChildSnapshot>,
    clearance: f64,
) -> Option<(f64, f64)> {
    let bx0 = bounds.x() as f64;
    let bx1 = bounds.right() as f64;
    let (tx0, tx1) = if let Some(lbl) = label_child.and_then(|c| c.object.downcast_ref::<Label>()) {
        if let Ok(offsets) = lbl.get_layout_offsets() {
            let pref = lbl.widget().get_preferred_width().ok().map(|s| s.natural).unwrap_or(label_rect.width);
            let measured_w = f64::from(pref.min(label_rect.width).max(0));
            let x0 = f64::from(offsets.0).max(f64::from(label_rect.x));
            let x1 = (x0 + measured_w).min(f64::from(label_rect.x + label_rect.width));
            (x0, x1)
        } else {
            (f64::from(label_rect.x), f64::from(label_rect.x + label_rect.width))
        }
    } else {
        (f64::from(label_rect.x), f64::from(label_rect.x + label_rect.width))
    };
    let gl = (tx0 - clearance).clamp(bx0, bx1);
    let gr = (tx1 + clearance).clamp(gl, bx1);
    (gr > gl).then_some((gl, gr))
}

/// Paints a Base Frame with smooth rounded corners and clean caption gap interruption.
/// All five reliefs share one unified vector path pipeline for CPU and GPU backends.
pub fn paint_classic_frame(
    ctx: &WidgetDrawContext,
    bounds: PixelRect,
    relief: FrameRelief,
    corner_radius: f64,
    top_gap: Option<(f64, f64)>,
    style: &FrameStyle,
) -> Result<(), ToolkitError> {
    if relief == FrameRelief::None || bounds.is_empty() {
        return Ok(());
    }
    let expanded_clip = PixelRect::new(
        bounds.x() - i64::from(FRAME_SHADOW_CLIP_MARGIN_PX),
        bounds.y() - i64::from(FRAME_SHADOW_CLIP_MARGIN_PX),
        bounds.width() + (FRAME_SHADOW_CLIP_MARGIN_PX as u32) * 2,
        bounds.height() + (FRAME_SHADOW_CLIP_MARGIN_PX as u32) * 2,
    )?;
    let Some(visible) = ctx.clip.intersection(expanded_clip) else {
        return Ok(());
    };
    let scale = ctx.device_scale();
    let s = snap_thickness(style.stroke_width, scale);
    let x = snap_coord(bounds.x() as f64, scale);
    let y = snap_coord(bounds.y() as f64, scale);
    let w = (snap_coord(bounds.right() as f64, scale) - x).max(s * 2.0);
    let h = (snap_coord(bounds.bottom() as f64, scale) - y).max(s * 2.0);
    let r = corner_radius.clamp(0.0, (w.min(h) * 0.5).max(0.0));
    let cutout = top_gap.map(|(gl, gr)| {
        let cut_y0 = (y - f64::from(FRAME_SHADOW_CLIP_MARGIN_PX)).min(visible.y() as f64);
        let cut_y1 = y + (s * 4.0).max(5.0);
        (snap_coord(gl, scale), cut_y0, snap_coord(gr, scale), cut_y1)
    });
    let mut fills = Vec::with_capacity(16);

    match relief {
        FrameRelief::None => {}
        FrameRelief::Outline => {
            let inset = s * 0.5;
            let stroke = stroke_rounded_rect(
                x + inset,
                y + inset,
                (w - s).max(1.0),
                (h - s).max(1.0),
                [(r - inset).max(0.0); 4],
                s,
            )?;
            push_paint_with_cutout(
                &mut fills,
                Arc::new(stroke),
                VectorPaint::Solid(ProfiledColor::from_pixel(style.outline_border, RgbProfile::Srgb)),
                visible,
                cutout,
            )?;
        }
        FrameRelief::Raised => {
            if style.shadows_enabled && style.raised_drop_shadow.alpha > 0 {
                // Outward drop shadow only along the bottom-right rim (never darkens interior/caption).
                let (_, sh_br) = stroke_rounded_rect_bevel_halves(
                    x + 0.5,
                    y + 1.5,
                    (w - 1.0).max(1.0),
                    (h - 1.0).max(1.0),
                    r,
                    2.0,
                )?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(sh_br),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.raised_drop_shadow, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
            }

            let inner_path = Arc::new(rounded_rect_path(x + s, y + s, (w - s * 2.0).max(1.0), (h - s * 2.0).max(1.0), [(r - s).max(0.0); 4])?);
            let interior_paint = if top_gap.is_some() {
                let top_clear = RgbaPixel::new(style.raised_fill_caption.red, style.raised_fill_caption.green, style.raised_fill_caption.blue, 0);
                let fade_start = (2.0 / h.max(12.0)).clamp(0.01, 0.15);
                let fade_end = (14.0 / h.max(14.0)).clamp(fade_start + 0.02, 0.35);
                linear_gradient_paint(
                    x + w * 0.5,
                    y,
                    x + w * 0.5,
                    y + h,
                    &[(0.0, top_clear), (fade_start, top_clear), (fade_end, style.raised_fill_caption), (1.0, style.raised_fill_caption)],
                )?
            } else if style.gradients_enabled {
                linear_gradient_paint(
                    x + w * 0.5,
                    y,
                    x + w * 0.5,
                    y + h,
                    &[(0.0, style.raised_fill_top), (1.0, style.raised_fill_bottom)],
                )?
            } else {
                VectorPaint::Solid(ProfiledColor::from_pixel(style.raised_fill_caption, RgbProfile::Srgb))
            };
            push_paint_with_cutout(&mut fills, inner_path, interior_paint, visible, None)?;

            if style.highlights_enabled && style.raised_outer_rim.alpha > 0 {
                let outer = stroke_rounded_rect(x - s * 0.5, y - s * 0.5, w + s, h + s, [r + s * 0.5; 4], s)?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(outer),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.raised_outer_rim, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
            }

            if style.highlights_enabled {
                push_bevel_stroke_with_cutout(
                    &mut fills,
                    x + s * 0.5,
                    y + s * 0.5,
                    (w - s).max(1.0),
                    (h - s).max(1.0),
                    (r - s * 0.5).max(0.0),
                    s,
                    style.raised_highlight,
                    style.raised_shadow,
                    visible,
                    cutout,
                )?;
                if w > s * 4.0 && h > s * 4.0 {
                    push_bevel_stroke_with_cutout(
                        &mut fills,
                        x + s * 1.5,
                        y + s * 1.5,
                        (w - s * 3.0).max(1.0),
                        (h - s * 3.0).max(1.0),
                        (r - s * 1.5).max(0.0),
                        s,
                        style.raised_inner_highlight,
                        style.raised_inner_shadow,
                        visible,
                        cutout,
                    )?;
                }
            } else {
                let bevel = stroke_rounded_rect(
                    x + s * 0.5,
                    y + s * 0.5,
                    (w - s).max(1.0),
                    (h - s).max(1.0),
                    [(r - s * 0.5).max(0.0); 4],
                    s,
                )?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(bevel),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.outline_border, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
            }
        }
        FrameRelief::Sunken => {
            if style.highlights_enabled && style.sunken_outer_rim.alpha > 0 {
                let outer = stroke_rounded_rect(x - s * 0.5, y - s * 0.5, w + s, h + s, [r + s * 0.5; 4], s)?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(outer),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.sunken_outer_rim, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
            }

            let inner_path = Arc::new(rounded_rect_path(x + s, y + s, (w - s * 2.0).max(1.0), (h - s * 2.0).max(1.0), [(r - s).max(0.0); 4])?);
            let interior_paint = if top_gap.is_some() {
                let top_clear = RgbaPixel::new(style.sunken_fill_caption.red, style.sunken_fill_caption.green, style.sunken_fill_caption.blue, 0);
                let fade_start = (2.0 / h.max(12.0)).clamp(0.01, 0.15);
                let fade_end = (14.0 / h.max(14.0)).clamp(fade_start + 0.02, 0.35);
                linear_gradient_paint(
                    x + w * 0.5,
                    y,
                    x + w * 0.5,
                    y + h,
                    &[(0.0, top_clear), (fade_start, top_clear), (fade_end, style.sunken_fill_caption), (1.0, style.sunken_fill_caption)],
                )?
            } else if style.gradients_enabled {
                linear_gradient_paint(
                    x + w * 0.5,
                    y,
                    x + w * 0.5,
                    y + h,
                    &[(0.0, style.sunken_fill_top), (1.0, style.sunken_fill_bottom)],
                )?
            } else {
                VectorPaint::Solid(ProfiledColor::from_pixel(style.sunken_fill_caption, RgbProfile::Srgb))
            };
            push_paint_with_cutout(&mut fills, inner_path, interior_paint, visible, None)?;

            if style.shadows_enabled && style.sunken_inset_shadow.alpha > 0 && w > s * 4.0 && h > s * 4.0 {
                let (inset_tl, _) = stroke_rounded_rect_bevel_halves(
                    x + s * 1.5,
                    y + s * 1.5,
                    (w - s * 3.0).max(1.0),
                    (h - s * 3.0).max(1.0),
                    (r - s * 1.5).max(0.0),
                    s * 1.5,
                )?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(inset_tl),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.sunken_inset_shadow, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
            }

            if style.highlights_enabled {
                push_bevel_stroke_with_cutout(
                    &mut fills,
                    x + s * 0.5,
                    y + s * 0.5,
                    (w - s).max(1.0),
                    (h - s).max(1.0),
                    (r - s * 0.5).max(0.0),
                    s,
                    style.sunken_shadow,
                    style.sunken_highlight,
                    visible,
                    cutout,
                )?;
            } else {
                let bevel = stroke_rounded_rect(
                    x + s * 0.5,
                    y + s * 0.5,
                    (w - s).max(1.0),
                    (h - s).max(1.0),
                    [(r - s * 0.5).max(0.0); 4],
                    s,
                )?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(bevel),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.outline_border, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
            }
        }
        FrameRelief::Etched => {
            if style.highlights_enabled {
                let inset = s * 0.5;
                let ew = (w - s * 2.0).max(1.0);
                let eh = (h - s * 2.0).max(1.0);
                let er = (r - inset).max(0.0);
                // Two continuous smooth rounded strokes offset by (s, s): zero corner notch.
                let hi_stroke = stroke_rounded_rect(x + inset + s, y + inset + s, ew, eh, [er; 4], s)?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(hi_stroke),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.etched_highlight, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
                let groove_stroke = stroke_rounded_rect(x + inset, y + inset, ew, eh, [er; 4], s)?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(groove_stroke),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.etched_groove, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
            } else {
                let inset = s * 0.5;
                let stroke = stroke_rounded_rect(
                    x + inset,
                    y + inset,
                    (w - s).max(1.0),
                    (h - s).max(1.0),
                    [(r - inset).max(0.0); 4],
                    s,
                )?;
                push_paint_with_cutout(
                    &mut fills,
                    Arc::new(stroke),
                    VectorPaint::Solid(ProfiledColor::from_pixel(style.outline_border, RgbProfile::Srgb)),
                    visible,
                    cutout,
                )?;
            }
        }
    }

    if !fills.is_empty() {
        ctx.paint_vector_paints(&fills)?;
    }
    Ok(())
}

pub(crate) fn snap_coord(val: f64, scale: ScaleFactor) -> f64 {
    let sf = f64::from(scale.numerator()) / f64::from(scale.denominator().max(1));
    (val * sf).round() / sf
}

pub(crate) fn snap_thickness(val: f64, scale: ScaleFactor) -> f64 {
    let sf = f64::from(scale.numerator()) / f64::from(scale.denominator().max(1));
    (val * sf).round().max(1.0) / sf
}

pub(crate) fn blend_rgba(a: RgbaPixel, b: RgbaPixel, t: f32) -> RgbaPixel {
    let t = t.clamp(0.0, 1.0);
    let mix = |u: u8, v: u8| (f32::from(u) + (f32::from(v) - f32::from(u)) * t).round().clamp(0.0, 255.0) as u8;
    RgbaPixel::new(mix(a.red, b.red), mix(a.green, b.green), mix(a.blue, b.blue), mix(a.alpha, b.alpha))
}

pub(crate) fn linear_gradient_paint(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    stops: &[(f64, RgbaPixel)],
) -> Result<VectorPaint, ToolkitError> {
    let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "gradient point");
    let grad = VectorLinearGradient::new(
        PathPoint::new(x0, y0).map_err(pe)?,
        PathPoint::new(x1, y1).map_err(pe)?,
        VectorGradientSpread::Pad,
        stops
            .iter()
            .map(|&(offset, color)| VectorGradientStop {
                offset: offset.clamp(0.0, 1.0),
                color: ProfiledColor::from_pixel(color, RgbProfile::Srgb),
            })
            .collect(),
    )?
    .with_interpolation(VectorGradientInterpolation::EncodedSrgb)?;
    Ok(VectorPaint::LinearGradient(grad))
}

/// Pushes an aspect-ratio-independent 3D rounded-rect bevel split cleanly at the 45-degree
/// diagonals of the top-right and bottom-left corners, with a continuous seam undercoat.
#[allow(clippy::too_many_arguments)]
fn push_bevel_stroke_with_cutout(
    out: &mut Vec<VectorClippedPaintFill>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    r: f64,
    stroke_width: f64,
    tl: RgbaPixel,
    br: RgbaPixel,
    visible: PixelRect,
    cutout: Option<(f64, f64, f64, f64)>,
) -> Result<(), ToolkitError> {
    let mid = blend_rgba(tl, br, 0.5);
    if mid.alpha > 0 {
        let base = stroke_rounded_rect(x, y, w, h, [r; 4], stroke_width)?;
        push_paint_with_cutout(
            out,
            Arc::new(base),
            VectorPaint::Solid(ProfiledColor::from_pixel(mid, RgbProfile::Srgb)),
            visible,
            cutout,
        )?;
    }
    let (tl_path, br_path) = stroke_rounded_rect_bevel_halves(x, y, w, h, r, stroke_width)?;
    if tl.alpha > 0 {
        push_paint_with_cutout(
            out,
            Arc::new(tl_path),
            VectorPaint::Solid(ProfiledColor::from_pixel(tl, RgbProfile::Srgb)),
            visible,
            cutout,
        )?;
    }
    if br.alpha > 0 {
        push_paint_with_cutout(
            out,
            Arc::new(br_path),
            VectorPaint::Solid(ProfiledColor::from_pixel(br, RgbProfile::Srgb)),
            visible,
            cutout,
        )?;
    }
    Ok(())
}

/// Builds the top-left and bottom-right half-perimeter strokes of a rounded rectangle meeting
/// tangentially at the exact 45-degree midpoints of the top-right and bottom-left arcs.
fn stroke_rounded_rect_bevel_halves(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
    stroke_width: f64,
) -> Result<(FlattenedPath, FlattenedPath), ToolkitError> {
    const EIGHTH_ARC_KAPPA: f64 = 0.265216489839544;
    let r = radius.clamp(0.0, (w.min(h) * 0.5).max(0.0));
    let pt = |px, py| {
        PathPoint::new(px, py)
            .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "bevel point"))
    };
    let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "bevel cmd");
    let arc_cubic = |b: &mut PathBuilder, cx: f64, cy: f64, rad: f64, a0: f64, a1: f64, k: f64| -> Result<(), ToolkitError> {
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();
        let p0x = cx + rad * c0;
        let p0y = cy + rad * s0;
        let p3x = cx + rad * c1;
        let p3y = cy + rad * s1;
        let c1x = p0x + k * rad * (-s0);
        let c1y = p0y + k * rad * c0;
        let c2x = p3x - k * rad * (-s1);
        let c2y = p3y - k * rad * c1;
        b.push(PathCommand::Cubic {
            control_one: pt(c1x, c1y)?,
            control_two: pt(c2x, c2y)?,
            end: pt(p3x, p3y)?,
        })
        .map_err(pe)
    };

    let d45 = r * std::f64::consts::FRAC_1_SQRT_2;
    let bl_cx = x + r;
    let bl_cy = y + h - r;
    let tl_cx = x + r;
    let tl_cy = y + r;
    let tr_cx = x + w - r;
    let tr_cy = y + r;
    let br_cx = x + w - r;
    let br_cy = y + h - r;

    // Top-left half: BL 135 deg -> left edge -> TL arc -> top edge -> TR 315 deg.
    let mut tl_b = PathBuilder::new();
    if r > 0.0 {
        tl_b.push(PathCommand::Move(pt(bl_cx - d45, bl_cy + d45)?)).map_err(pe)?;
        arc_cubic(
            &mut tl_b,
            bl_cx,
            bl_cy,
            r,
            3.0 * std::f64::consts::FRAC_PI_4,
            std::f64::consts::PI,
            EIGHTH_ARC_KAPPA,
        )?;
        tl_b.push(PathCommand::Line(pt(x, y + r)?)).map_err(pe)?;
        arc_cubic(
            &mut tl_b,
            tl_cx,
            tl_cy,
            r,
            std::f64::consts::PI,
            1.5 * std::f64::consts::PI,
            QUARTER_ARC_KAPPA,
        )?;
        tl_b.push(PathCommand::Line(pt(x + w - r, y)?)).map_err(pe)?;
        arc_cubic(
            &mut tl_b,
            tr_cx,
            tr_cy,
            r,
            1.5 * std::f64::consts::PI,
            1.75 * std::f64::consts::PI,
            EIGHTH_ARC_KAPPA,
        )?;
    } else {
        tl_b.push(PathCommand::Move(pt(x, y + h)?)).map_err(pe)?;
        tl_b.push(PathCommand::Line(pt(x, y)?)).map_err(pe)?;
        tl_b.push(PathCommand::Line(pt(x + w, y)?)).map_err(pe)?;
    }

    // Bottom-right half: TR 315 deg -> right edge -> BR arc -> bottom edge -> BL 135 deg.
    let mut br_b = PathBuilder::new();
    if r > 0.0 {
        br_b.push(PathCommand::Move(pt(tr_cx + d45, tr_cy - d45)?)).map_err(pe)?;
        arc_cubic(
            &mut br_b,
            tr_cx,
            tr_cy,
            r,
            1.75 * std::f64::consts::PI,
            2.0 * std::f64::consts::PI,
            EIGHTH_ARC_KAPPA,
        )?;
        br_b.push(PathCommand::Line(pt(x + w, y + h - r)?)).map_err(pe)?;
        arc_cubic(
            &mut br_b,
            br_cx,
            br_cy,
            r,
            0.0,
            std::f64::consts::FRAC_PI_2,
            QUARTER_ARC_KAPPA,
        )?;
        br_b.push(PathCommand::Line(pt(x + r, y + h)?)).map_err(pe)?;
        arc_cubic(
            &mut br_b,
            bl_cx,
            bl_cy,
            r,
            std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_4,
            EIGHTH_ARC_KAPPA,
        )?;
    } else {
        br_b.push(PathCommand::Move(pt(x + w, y)?)).map_err(pe)?;
        br_b.push(PathCommand::Line(pt(x + w, y + h)?)).map_err(pe)?;
        br_b.push(PathCommand::Line(pt(x, y + h)?)).map_err(pe)?;
    }

    let opts = StrokeOptions {
        width: stroke_width.max(0.25),
        cap: StrokeCap::Butt,
        join: StrokeJoin::Round,
        ..StrokeOptions::default()
    };
    let tl_flat = tl_b
        .snapshot()
        .flatten(FlattenOptions::default())
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "bevel tl flatten"))?;
    let br_flat = br_b
        .snapshot()
        .flatten(FlattenOptions::default())
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "bevel br flatten"))?;
    let tl_stroke = StrokeGeometry::prepare(&tl_flat, &opts)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "bevel tl stroke"))?;
    let br_stroke = StrokeGeometry::prepare(&br_flat, &opts)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "bevel br stroke"))?;
    Ok((tl_stroke.into_flattened(), br_stroke.into_flattened()))
}

pub(crate) fn rounded_rect_path(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radii: [f64; 4],
) -> Result<FlattenedPath, ToolkitError> {
    let max_r = (w.min(h) * 0.5).max(0.0);
    let [tl, tr, br, bl] = radii.map(|r| r.clamp(0.0, max_r));
    let pt = |px, py| {
        PathPoint::new(px, py)
            .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "path point"))
    };
    let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "path cmd");
    let mut b = PathBuilder::new();
    b.push(PathCommand::Move(pt(x + tl, y)?)).map_err(pe)?;
    b.push(PathCommand::Line(pt(x + w - tr, y)?)).map_err(pe)?;
    if tr > 0.0 {
        let k = tr * QUARTER_ARC_KAPPA;
        b.push(PathCommand::Cubic {
            control_one: pt(x + w - tr + k, y)?,
            control_two: pt(x + w, y + tr - k)?,
            end: pt(x + w, y + tr)?,
        })
        .map_err(pe)?;
    }
    b.push(PathCommand::Line(pt(x + w, y + h - br)?)).map_err(pe)?;
    if br > 0.0 {
        let k = br * QUARTER_ARC_KAPPA;
        b.push(PathCommand::Cubic {
            control_one: pt(x + w, y + h - br + k)?,
            control_two: pt(x + w - br + k, y + h)?,
            end: pt(x + w - br, y + h)?,
        })
        .map_err(pe)?;
    }
    b.push(PathCommand::Line(pt(x + bl, y + h)?)).map_err(pe)?;
    if bl > 0.0 {
        let k = bl * QUARTER_ARC_KAPPA;
        b.push(PathCommand::Cubic {
            control_one: pt(x + bl - k, y + h)?,
            control_two: pt(x, y + h - bl + k)?,
            end: pt(x, y + h - bl)?,
        })
        .map_err(pe)?;
    }
    b.push(PathCommand::Line(pt(x, y + tl)?)).map_err(pe)?;
    if tl > 0.0 {
        let k = tl * QUARTER_ARC_KAPPA;
        b.push(PathCommand::Cubic {
            control_one: pt(x, y + tl - k)?,
            control_two: pt(x + tl - k, y)?,
            end: pt(x + tl, y)?,
        })
        .map_err(pe)?;
    }
    b.push(PathCommand::Close).map_err(pe)?;
    b.snapshot()
        .flatten(FlattenOptions::default())
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "path flatten"))
}

pub(crate) fn stroke_rounded_rect(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radii: [f64; 4],
    stroke_width: f64,
) -> Result<FlattenedPath, ToolkitError> {
    let base = rounded_rect_path(x, y, w, h, radii)?;
    let opts = StrokeOptions {
        width: stroke_width.max(0.25),
        cap: StrokeCap::Round,
        join: StrokeJoin::Round,
        ..StrokeOptions::default()
    };
    let geom = StrokeGeometry::prepare(&base, &opts)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "path stroke"))?;
    Ok(geom.into_flattened())
}

pub(crate) fn circle_path(cx: f64, cy: f64, radius: f64) -> Result<FlattenedPath, ToolkitError> {
    let r = radius.max(0.1);
    let k = r * QUARTER_ARC_KAPPA;
    let pt = |px, py| {
        PathPoint::new(px, py)
            .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "circle point"))
    };
    let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "circle cmd");
    let mut b = PathBuilder::new();
    b.push(PathCommand::Move(pt(cx, cy - r)?)).map_err(pe)?;
    b.push(PathCommand::Cubic {
        control_one: pt(cx + k, cy - r)?,
        control_two: pt(cx + r, cy - k)?,
        end: pt(cx + r, cy)?,
    })
    .map_err(pe)?;
    b.push(PathCommand::Cubic {
        control_one: pt(cx + r, cy + k)?,
        control_two: pt(cx + k, cy + r)?,
        end: pt(cx, cy + r)?,
    })
    .map_err(pe)?;
    b.push(PathCommand::Cubic {
        control_one: pt(cx - k, cy + r)?,
        control_two: pt(cx - r, cy + k)?,
        end: pt(cx - r, cy)?,
    })
    .map_err(pe)?;
    b.push(PathCommand::Cubic {
        control_one: pt(cx - r, cy - k)?,
        control_two: pt(cx - k, cy - r)?,
        end: pt(cx, cy - r)?,
    })
    .map_err(pe)?;
    b.push(PathCommand::Close).map_err(pe)?;
    b.snapshot()
        .flatten(FlattenOptions::default())
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "circle flatten"))
}

pub(crate) fn push_paint_with_cutout(
    out: &mut Vec<VectorClippedPaintFill>,
    path: Arc<FlattenedPath>,
    paint: VectorPaint,
    visible: PixelRect,
    cutout: Option<(f64, f64, f64, f64)>,
) -> Result<(), ToolkitError> {
    let vx0 = visible.x() as f64;
    let vy0 = visible.y() as f64;
    let vx1 = visible.right() as f64;
    let vy1 = visible.bottom() as f64;
    let Some((cx0, cy0, cx1, cy1)) = cutout else {
        out.push(VectorClippedPaintFill {
            fill: VectorPaintFill { path, rule: PathFillRule::NonZero, paint },
            clip: Some(VectorClipRect::new(vx0, vy0, vx1, vy1)?),
        });
        return Ok(());
    };
    let ix0 = cx0.clamp(vx0, vx1);
    let iy0 = cy0.clamp(vy0, vy1);
    let ix1 = cx1.clamp(ix0, vx1);
    let iy1 = cy1.clamp(iy0, vy1);
    if ix1 <= ix0 || iy1 <= iy0 {
        out.push(VectorClippedPaintFill {
            fill: VectorPaintFill { path, rule: PathFillRule::NonZero, paint },
            clip: Some(VectorClipRect::new(vx0, vy0, vx1, vy1)?),
        });
        return Ok(());
    }
    let slices = [
        (vx0, vy0, vx1, iy0),
        (vx0, iy0, ix0, iy1),
        (ix1, iy0, vx1, iy1),
        (vx0, iy1, vx1, vy1),
    ];
    for (ax0, ay0, ax1, ay1) in slices {
        if ax1 > ax0 && ay1 > ay0 {
            out.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::clone(&path),
                    rule: PathFillRule::NonZero,
                    paint: paint.clone(),
                },
                clip: Some(VectorClipRect::new(ax0, ay0, ax1, ay1)?),
            });
        }
    }
    Ok(())
}

fn frame_css_box_metrics(s: crate::css::CssComputedStyle) -> Result<FrameBoxMetrics, ToolkitError> {
    let ext = |p: u32, m: i32| {
        i32::try_from(i64::from(s.border_width) + i64::from(p) + i64::from(m))
            .map_err(|_| lerr(ErrorKind::Overflow, "frame layout: arithmetic overflow"))
    };
    Ok(FrameBoxMetrics {
        extents: FrameInsets {
            left: ext(s.padding.left, s.margin.left)?,
            right: ext(s.padding.right, s.margin.right)?,
            top: ext(s.padding.top, s.margin.top)?,
            bottom: ext(s.padding.bottom, s.margin.bottom)?,
        },
        minimum_width: s.minimum_width,
        minimum_height: s.minimum_height,
    })
}

fn axis_extent(m: &FrameBoxMetrics, axis: WidgetLayoutAxis) -> i64 {
    match axis {
        WidgetLayoutAxis::Horizontal => i64::from(m.extents.left) + i64::from(m.extents.right),
        WidgetLayoutAxis::Vertical => i64::from(m.extents.top) + i64::from(m.extents.bottom),
    }
}

struct FrameWidgetClass(Weak<Inner>);

impl FrameWidgetClass {
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(inner) = self.0.upgrade() else {
            return WidgetAxisSize { minimum: 0, natural: 0 };
        };
        let frame = Frame { inner };
        frame.measure_body(axis, for_size).unwrap_or_else(|e| {
            frame.inner.class_error.replace(Some(e.to_string()));
            WidgetAxisSize { minimum: -1, natural: -1 }
        })
    }
}

impl WidgetClass for FrameWidgetClass {
    fn can_draw_directly(&self) -> bool {
        true
    }

    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(w.map_container_default())
    }

    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(w.unmap_container_default())
    }

    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        self.draw(draw);
        crate::container::draw_container_children(draw)
    }

    fn draw(&self, draw: &WidgetDraw) -> bool {
        if let Some(inner) = self.0.upgrade() {
            let frame = Frame { inner };
            if let Err(e) = frame.draw_border(&draw.context, None) {
                frame.inner.class_error.replace(Some(e.to_string()));
            }
        }
        false
    }

    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        WidgetRequestMode::HeightForWidth
    }

    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize {
        self.measure(WidgetLayoutAxis::Horizontal, -1)
    }

    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize {
        self.measure(WidgetLayoutAxis::Vertical, -1)
    }

    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize {
        self.measure(WidgetLayoutAxis::Horizontal, h)
    }

    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize {
        self.measure(WidgetLayoutAxis::Vertical, w)
    }

    fn size_allocate(&self, w: &WidgetState, rect: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let inner = self
            .0
            .upgrade()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        let frame = Frame { inner };
        w.set_allocation(rect)?;
        if !w.is_visible() {
            return w.set_clip(GdkRectangle { x: 0, y: 0, width: 0, height: 0 });
        }
        frame.allocate_body(rect, baseline).map(drop).map_err(|e| {
            frame.inner.class_error.replace(Some(e.to_string()));
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request")
        })
    }
}
