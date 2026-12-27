//! Module: hex_toolkit::cell_renderer
//! Purpose: Own reusable cell classes, contextual measurement, clipped paint, and editing.

use crate::color::{GdkRgba, ProfiledColor, RgbProfile};
use crate::column_store::{ColumnIter, ColumnModel, ColumnValue};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::font::Font;
use crate::gdk_values::GdkColor;
use crate::geometry::PixelRect;
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::text_attributes::{
    TextAttributeFontProvider, TextAttributeKey, TextAttributeWrap, TextAttributesValues,
    TextDecorationMetrics, TextFontDescription, TextFontDescriptionValue, TextFontStretch,
    TextFontStyle, TextFontVariant, TextJustification, TextTagStyle, TextTagValue, TextUnderline,
};
use crate::text_layout::{
    ShapedTextLayout, ShapedTextLayoutOptions, TextEllipsisOptions, TextEllipsizeMode, TextLayout,
    TextLayoutOptions, TextLineAlignment, TextWrapMode,
};
use crate::text_run::TextShapeDirection;
use crate::vector_path::{FlattenOptions, PathFillRule, PathPoint};
use crate::vector_render::{VectorClipRect, VectorClippedPaintFill, VectorFill, VectorPaintFill};
use crate::widget::WidgetState;
use crate::widget_layout::WidgetLayoutDirection;
use crate::widget_paint::{
    WidgetIndicatorKind, WidgetIndicatorMetrics, WidgetPaintSnapshot, WidgetPaintStyle,
};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

const DEFAULT_CELL_ALIGNMENT: f32 = 0.5;
const DEFAULT_CELL_PADDING: u16 = 2;
const DEFAULT_CELL_EDIT_WIDTH: i32 = 5;
const DEFAULT_CELL_INDICATOR_SIZE: u32 = 16;
const CELL_STYLE_CLASS: &str = "cell";
const ELLIPSIS_MINIMUM_CHARACTERS: i32 = 3;
const CELL_APPROXIMATE_WIDTH_SAMPLE: &str = "The quick brown fox jumps over the lazy dog.";
const POINTS_PER_INCH: f64 = 72.0;
const DEFAULT_LOGICAL_DPI: f64 = 96.0;
const CELL_PLACEHOLDER_COLOR_NAME: &str = "placeholder_text_color";
const DEFAULT_CELL_PLACEHOLDER_CHANNEL: f64 = 0.5;
const CELL_PARAGRAPH_SEPARATORS: [char; 4] = ['\r', '\n', '\u{2028}', '\u{2029}'];
const PANGO_SCALE: f64 = 1024.0;
const MAX_CELL_LAYOUT_WIDTH: f64 = 1.0e9;
const CELL_PERCENT_MAX: i32 = 100;
const CELL_SPINNER_CYCLE_STEPS: u64 = 12;
const CELL_KEY_ESCAPE: u32 = 0xff1b;
const CELL_KEY_UP: u32 = 0xff52;
const CELL_KEY_DOWN: u32 = 0xff54;
const CELL_KEY_BACKSPACE: u32 = 0xff08;
const CELL_FIRST_MODIFIER_KEY: u32 = 0xffe1;
const CELL_LAST_MODIFIER_KEY: u32 = 0xffee;

fn invalid_value() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "cell renderer: invalid value")
}

fn invalid_metrics() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "cell renderer: invalid metrics")
}

fn unsupported(msg: &str) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Render, ErrorKind::Unsupported, format!("cell renderer: unsupported: {msg:?}"))
}

fn source(error: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, format!("cell renderer: source: {:?}", error.to_string()))
}

fn debug_source(error: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, format!("cell renderer: source: {:?}", format!("{error:?}")))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CellRendererId(OwnerId);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CellRendererMode {
    #[default]
    Inert,
    Activatable,
    Editable,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CellRequestMode {
    #[default]
    HeightForWidth,
    WidthForHeight,
    ConstantSize,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CellRendererFlags(u32);

impl CellRendererFlags {
    pub const SELECTED: Self = Self(1 << 0);
    pub const PRELIT: Self = Self(1 << 1);
    pub const INSENSITIVE: Self = Self(1 << 2);
    pub const SORTED: Self = Self(1 << 3);
    pub const FOCUSED: Self = Self(1 << 4);
    pub const EXPANDABLE: Self = Self(1 << 5);
    pub const EXPANDED: Self = Self(1 << 6);

    pub fn from_bits(bits: u32) -> Result<Self, ToolkitError> {
        if bits & !Self::all().0 != 0 {
            return Err(invalid_value());
        }
        Ok(Self(bits))
    }

    pub const fn all() -> Self {
        Self(
            Self::SELECTED.0 | Self::PRELIT.0 | Self::INSENSITIVE.0 | Self::SORTED.0
                | Self::FOCUSED.0 | Self::EXPANDABLE.0 | Self::EXPANDED.0,
        )
    }

    pub const fn bits(self) -> u32 { self.0 }
    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
}

#[derive(Clone)]
pub enum CellResource {
    Model(Option<ColumnModel>),
    Adjustment(Option<crate::adjustment::Adjustment>),
    Pixels(Option<Arc<crate::image::ImagePixels>>),
    Gicon(Option<Arc<crate::image::ImageGicon>>),
    Surface(Option<Arc<crate::surface::CpuSurface>>),
}

impl fmt::Debug for CellResource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Model(_) => "CellResource::Model",
            Self::Adjustment(_) => "CellResource::Adjustment",
            Self::Pixels(_) => "CellResource::Pixels",
            Self::Gicon(_) => "CellResource::Gicon",
            Self::Surface(_) => "CellResource::Surface",
        })
    }
}

fn cell_option_same<T>(a: &Option<T>, b: &Option<T>, same: impl FnOnce(&T, &T) -> bool) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same(a, b),
        _ => false,
    }
}

impl PartialEq for CellResource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Model(a), Self::Model(b)) => cell_option_same(a, b, ColumnModel::same_model),
            (Self::Adjustment(a), Self::Adjustment(b)) => cell_option_same(a, b, crate::adjustment::Adjustment::same_owner),
            (Self::Pixels(a), Self::Pixels(b)) => cell_option_same(a, b, Arc::ptr_eq),
            (Self::Gicon(a), Self::Gicon(b)) => cell_option_same(a, b, |a, b| a == b),
            (Self::Surface(a), Self::Surface(b)) => cell_option_same(a, b, Arc::ptr_eq),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CellValue {
    Resource(CellResource),
    TextStyle(TextTagValue),
    TextRuns(Option<Rc<Vec<crate::text_markup::TextMarkupRun>>>),
    FontDescription(Option<TextFontDescriptionValue>),
    Bool(bool),
    I32(i32),
    U32(u32),
    F32(f32),
    F64(f64),
    String(Option<String>),
    Rgba(Option<GdkRgba>),
    Color(Option<GdkColor>),
    Mode(CellRendererMode),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CellRendererSnapshot {
    pub id: CellRendererId,
    pub revision: u64,
    pub xalign: f32,
    pub yalign: f32,
    pub xpad: u16,
    pub ypad: u16,
    pub width: i32,
    pub height: i32,
    pub visible: bool,
    pub sensitive: bool,
    pub mode: CellRendererMode,
    pub is_expander: bool,
    pub is_expanded: bool,
    pub editing: bool,
    pub background: GdkRgba,
    pub background_set: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CellRequisition {
    pub minimum: u32,
    pub natural: u32,
}

impl CellRequisition {
    pub const fn fixed(value: u32) -> Self {
        Self { minimum: value, natural: value }
    }

    fn validate(self) -> Result<Self, ToolkitError> {
        if self.minimum > self.natural || self.natural > i32::MAX as u32 {
            return Err(invalid_metrics());
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CellDimensions {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CellPreferredSize {
    pub minimum: CellDimensions,
    pub natural: CellDimensions,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CellSize {
    pub x_offset: i32,
    pub y_offset: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone)]
pub struct CellRenderContext {
    pub widget: WidgetState,
    pub state: WidgetPathState,
    pub has_focus: bool,
    pub direction: WidgetLayoutDirection,
    pub font: Arc<Font>,
    pub style: WidgetPaintStyle,
    pub flatten: FlattenOptions,
    pub indicator: WidgetIndicatorMetrics,
}

impl CellRenderContext {
    pub fn for_widget(widget: &WidgetState) -> Result<Self, ToolkitError> {
        let services = widget.effective_label_render_services().map_err(debug_source)?.ok_or_else(|| unsupported("missing label render services"))?;
        let map = widget.effective_font_map().map_err(debug_source)?.ok_or_else(|| unsupported("missing font map"))?;
        let state = WidgetPathState::from_bits(widget.get_state_flags().bits()).map_err(source)?;
        let style = widget.get_style_context().map_err(debug_source)?;
        let (description, capture) = style.font_and_capture(state, true).map_err(debug_source)?;
        let description = description.ok_or_else(|| unsupported("missing font description"))?;
        let size = f64::from(description.size) / f64::from(crate::text_attributes::TEXT_FONT_SCALE);
        let font = map.resolve(&description).map_err(debug_source)?.font();
        let palette = |flags: WidgetPathState| {
            let computed = capture.computed_for_state_classes(flags, &[], &[]).map_err(debug_source)?;
            Ok::<_, ToolkitError>(crate::widget_paint::WidgetPaintPalette {
                background: computed.background,
                border: computed.border,
                text: computed.color,
            })
        };
        let (ins, sel) = (WidgetPathState::INSENSITIVE, WidgetPathState::SELECTED);
        Ok(Self {
            widget: widget.clone(),
            state,
            has_focus: widget.has_focus(),
            direction: widget.direction(),
            font,
            style: WidgetPaintStyle {
                normal: palette(state)?,
                disabled: palette(state.union(ins))?,
                active: palette(state.union(sel))?,
                active_disabled: palette(state.union(sel).union(ins))?,
                border_width: 0,
                padding: Default::default(),
                font_size: size,
                horizontal: crate::widget_paint::WidgetPaintAlignment::Start,
                vertical: crate::widget_paint::WidgetPaintAlignment::Start,
                missing_glyphs: services.missing_glyphs,
                kerning: crate::text_run::TextKerningPolicy::Disabled,
            },
            flatten: services.flatten,
            indicator: Default::default(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct CellPaint {
    pub clipped_fills: Vec<VectorClippedPaintFill>,
}

impl CellPaint {
    pub fn from_fills(fills: Vec<VectorFill>) -> Self {
        Self { clipped_fills: fills.into_iter().map(|f| f.unclipped().into()).collect() }
    }

    pub fn from_paints(fills: Vec<VectorPaintFill>) -> Self {
        Self { clipped_fills: fills.into_iter().map(VectorPaintFill::unclipped).collect() }
    }

    fn clipped(mut self, clip: VectorClipRect) -> Self {
        for fill in &mut self.clipped_fills {
            fill.clip = Some(fill.clip.map_or(clip, |prev| prev.intersection(clip)));
        }
        self
    }
}

#[derive(Clone)]
pub struct CellPropertyChange {
    pub renderer: CellRenderer,
    pub properties: Vec<&'static str>,
}

#[derive(Clone)]
pub struct CellActivation {
    pub event: Option<crate::gdk_event::GdkEvent>,
    pub path: String,
    pub background_area: PixelRect,
    pub cell_area: PixelRect,
    pub flags: CellRendererFlags,
}

#[derive(Clone)]
pub struct CellEditingStarted {
    pub editor: CellEditable,
    pub path: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellLeadingIconMetrics {
    pub slot_width: u32,
    pub graphic_width: u32,
    pub graphic_height: u32,
    pub graphic_start: u32,
    pub center_offset: f64,
}

pub trait CellRendererClass {
    fn get_request_mode(&self, _renderer: &CellRenderer) -> CellRequestMode {
        CellRequestMode::HeightForWidth
    }

    fn is_collapsed_empty(&self, _renderer: &CellRenderer) -> bool {
        false
    }

    fn leading_icon_metrics(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
    ) -> Result<Option<CellLeadingIconMetrics>, ToolkitError> {
        Ok(None)
    }

    fn get_size(&self, _renderer: &CellRenderer, _context: &CellRenderContext) -> Result<CellDimensions, ToolkitError> {
        Ok(CellDimensions::default())
    }

    fn get_preferred_width(&self, renderer: &CellRenderer, context: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        Ok(CellRequisition::fixed(self.get_size(renderer, context)?.width))
    }

    fn get_preferred_height(&self, renderer: &CellRenderer, context: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        Ok(CellRequisition::fixed(self.get_size(renderer, context)?.height))
    }

    fn get_preferred_height_for_width(&self, renderer: &CellRenderer, context: &CellRenderContext, _width: u32) -> Result<CellRequisition, ToolkitError> {
        self.get_preferred_height(renderer, context)
    }

    fn get_preferred_width_for_height(&self, renderer: &CellRenderer, context: &CellRenderContext, _height: u32) -> Result<CellRequisition, ToolkitError> {
        self.get_preferred_width(renderer, context)
    }

    fn get_aligned_area(&self, renderer: &CellRenderer, context: &CellRenderContext, _flags: CellRendererFlags, area: PixelRect) -> Result<PixelRect, ToolkitError> {
        renderer.default_aligned_area(context, area)
    }

    fn render(&self, renderer: &CellRenderer, context: &CellRenderContext, activation: &CellActivation) -> Result<CellPaint, ToolkitError>;

    fn activate(&self, _renderer: &CellRenderer, _context: &CellRenderContext, _activation: &CellActivation) -> Result<bool, ToolkitError> {
        Ok(false)
    }

    fn start_editing(&self, _renderer: &CellRenderer, _context: &CellRenderContext, _activation: &CellActivation) -> Result<Option<CellEditable>, ToolkitError> {
        Ok(None)
    }

    fn editing_started(&self, _renderer: &CellRenderer, _event: &CellEditingStarted) {}
    fn editing_canceled(&self, _renderer: &CellRenderer) {}
    fn edited(&self, _renderer: &CellRenderer, _event: CellEdited) {}

    fn get_property(&self, _name: &str) -> Result<Option<CellValue>, ToolkitError> {
        Ok(None)
    }

    fn set_property(&self, _renderer: &CellRenderer, _name: &str, _value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        Ok(None)
    }
}

#[derive(Default)]
struct CellNotificationQueue {
    depth: usize,
    properties: Vec<&'static str>,
}

pub(crate) struct CellNotificationFreeze {
    renderer: CellRenderer,
    active: bool,
}

impl CellNotificationFreeze {
    pub(crate) fn finish(&mut self) {
        if !std::mem::replace(&mut self.active, false) {
            return;
        }
        let properties = {
            let mut q = self.renderer.inner.notifications.borrow_mut();
            q.depth -= 1;
            if q.depth != 0 {
                return;
            }
            std::mem::take(&mut q.properties)
        };
        self.renderer.emit_changed(properties);
    }
}

impl Drop for CellNotificationFreeze {
    fn drop(&mut self) {
        self.finish();
    }
}

struct RendererClassTypeInner {
    implementation: Rc<dyn CellRendererClass>,
    accessible: RefCell<crate::accessibility::CellAccessibleType>,
}

#[derive(Clone)]
pub struct CellRendererClassType(Rc<RendererClassTypeInner>);

impl CellRendererClassType {
    pub fn new(implementation: Rc<dyn CellRendererClass>) -> Self {
        Self(Rc::new(RendererClassTypeInner {
            implementation,
            accessible: RefCell::new(crate::accessibility::CellAccessibleType::renderer()),
        }))
    }

    pub fn same_class(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn accessible_type(&self) -> crate::accessibility::CellAccessibleType { self.0.accessible.borrow().clone() }
    pub fn set_accessible_type(&self, accessible: &crate::accessibility::CellAccessibleType) {
        self.0.accessible.replace(accessible.clone());
    }
}

struct RendererInner {
    state: RefCell<CellRendererSnapshot>,
    class: Rc<dyn CellRendererClass>,
    class_type: CellRendererClassType,
    changed: Signal<CellPropertyChange>,
    notify: crate::signal::NotifySignal,
    notifications: RefCell<CellNotificationQueue>,
    editing_started: Signal<CellEditingStarted>,
    editing_canceled: Signal<()>,
    editor: RefCell<Option<CellEditable>>,
    session: RefCell<Weak<EditableInner>>,
}

#[derive(Clone)]
pub struct CellRenderer {
    inner: Rc<RendererInner>,
}

impl CellRenderer {
    pub fn new(class: Rc<dyn CellRendererClass>) -> Self {
        Self::new_for_class(&CellRendererClassType::new(class))
    }

    pub fn new_for_class(class_type: &CellRendererClassType) -> Self {
        Self {
            inner: Rc::new(RendererInner {
                state: RefCell::new(CellRendererSnapshot {
                    id: CellRendererId(OwnerId::new()),
                    revision: 0,
                    xalign: DEFAULT_CELL_ALIGNMENT,
                    yalign: DEFAULT_CELL_ALIGNMENT,
                    xpad: 0,
                    ypad: 0,
                    width: -1,
                    height: -1,
                    visible: true,
                    sensitive: true,
                    mode: CellRendererMode::Inert,
                    is_expander: false,
                    is_expanded: false,
                    editing: false,
                    background: GdkRgba::new(0.0, 0.0, 0.0, 0.0),
                    background_set: false,
                }),
                class: class_type.0.implementation.clone(),
                class_type: class_type.clone(),
                changed: Signal::new(),
                notify: crate::signal::NotifySignal::new(),
                notifications: RefCell::new(CellNotificationQueue::default()),
                editing_started: Signal::new(),
                editing_canceled: Signal::new(),
                editor: RefCell::new(None),
                session: RefCell::new(Weak::new()),
            }),
        }
    }

    pub fn class_type(&self) -> CellRendererClassType { self.inner.class_type.clone() }
    pub fn id(&self) -> CellRendererId { self.inner.state.borrow().id }
    pub fn snapshot(&self) -> CellRendererSnapshot { self.inner.state.borrow().clone() }

    crate::signal_methods! {
        pub connect connect_changed(&CellPropertyChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub disconnect disconnect_notify => [inner.notify];
        pub connect connect_editing_started(&CellEditingStarted) => [inner.editing_started];
        pub disconnect disconnect_editing_started => [inner.editing_started];
        pub connect connect_editing_canceled(&()) => [inner.editing_canceled];
        pub disconnect disconnect_editing_canceled => [inner.editing_canceled];
    }

    pub fn connect_notify(&self, detail: Option<&str>, callback: impl Fn(&crate::signal::PropertyNotify) + 'static) -> HandlerId {
        self.inner.notify.connect(detail, callback)
    }

    fn mutate(&self, edit: impl FnOnce(&mut CellRendererSnapshot) -> Result<Vec<&'static str>, ToolkitError>) -> Result<(), ToolkitError> {
        let properties = {
            let mut state = self.inner.state.borrow_mut();
            let mut next = state.clone();
            let properties = edit(&mut next)?;
            if properties.is_empty() {
                return Ok(());
            }
            *state = next;
            properties
        };
        let _frozen = self.freeze_notifications();
        self.notify(properties);
        Ok(())
    }

    pub(crate) fn freeze_notifications(&self) -> CellNotificationFreeze {
        self.inner.notifications.borrow_mut().depth += 1;
        CellNotificationFreeze { renderer: self.clone(), active: true }
    }

    fn notify(&self, properties: Vec<&'static str>) {
        if properties.is_empty() {
            return;
        }
        {
            let mut state = self.inner.state.borrow_mut();
            state.revision = state.revision.wrapping_add(1);
        }
        {
            let mut q = self.inner.notifications.borrow_mut();
            if q.depth != 0 {
                for prop in properties {
                    if !q.properties.contains(&prop) {
                        q.properties.insert(0, prop);
                    }
                }
                return;
            }
        }
        self.emit_changed(properties);
    }

    fn emit_changed(&self, properties: Vec<&'static str>) {
        for prop in &properties {
            self.inner.notify.emit(prop);
        }
        if !properties.is_empty() {
            self.inner.changed.emit(&CellPropertyChange { renderer: self.clone(), properties });
        }
    }

    fn is_session(&self, editor: &CellEditable) -> bool {
        self.inner.session.borrow().ptr_eq(&Rc::downgrade(&editor.inner))
    }

    pub fn get_alignment(&self) -> (f32, f32) {
        let s = self.inner.state.borrow();
        (s.xalign, s.yalign)
    }

    pub fn set_alignment(&self, x: f32, y: f32) -> Result<(), ToolkitError> {
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            return Err(invalid_value());
        }
        self.mutate(|s| {
            let mut props = update(&mut s.xalign, x, "xalign");
            props.extend(update(&mut s.yalign, y, "yalign"));
            Ok(props)
        })
    }

    pub fn get_fixed_size(&self) -> (i32, i32) {
        let s = self.inner.state.borrow();
        (s.width, s.height)
    }

    pub fn set_fixed_size(&self, width: i32, height: i32) -> Result<(), ToolkitError> {
        if width < -1 || height < -1 {
            return Err(invalid_value());
        }
        self.mutate(|s| {
            let mut props = update(&mut s.width, width, "width");
            props.extend(update(&mut s.height, height, "height"));
            Ok(props)
        })
    }

    pub fn get_padding(&self) -> (u16, u16) {
        let s = self.inner.state.borrow();
        (s.xpad, s.ypad)
    }

    pub fn set_padding(&self, x: i32, y: i32) -> Result<(), ToolkitError> {
        if x < 0 || y < 0 {
            return Err(invalid_value());
        }
        self.mutate(|s| {
            let mut props = update(&mut s.xpad, x as u16, "xpad");
            props.extend(update(&mut s.ypad, y as u16, "ypad"));
            Ok(props)
        })
    }

    pub fn get_visible(&self) -> bool { self.inner.state.borrow().visible }
    pub fn set_visible(&self, value: bool) -> Result<(), ToolkitError> { self.set_property("visible", CellValue::Bool(value)) }
    pub fn get_sensitive(&self) -> bool { self.inner.state.borrow().sensitive }
    pub fn set_sensitive(&self, value: bool) -> Result<(), ToolkitError> { self.set_property("sensitive", CellValue::Bool(value)) }

    pub fn is_activatable(&self) -> bool {
        let s = self.inner.state.borrow();
        s.visible && s.mode != CellRendererMode::Inert
    }

    pub fn get_state(&self, context: &CellRenderContext, flags: CellRendererFlags) -> WidgetPathState {
        Self::state_for_host(context, flags, self.get_sensitive())
    }

    pub(crate) fn host_state(context: &CellRenderContext, flags: CellRendererFlags) -> WidgetPathState {
        Self::state_for_host(context, flags, true)
    }

    fn state_for_host(context: &CellRenderContext, flags: CellRendererFlags, sensitive: bool) -> WidgetPathState {
        let clear = WidgetPathState::FOCUSED.bits()
            | WidgetPathState::PRELIGHT.bits()
            | WidgetPathState::SELECTED.bits()
            | WidgetPathState::DROP_ACTIVE.bits();
        let mut state = context.state.bits() & !clear;
        let insensitive = !context.widget.is_effectively_sensitive()
            || !sensitive
            || flags.contains(CellRendererFlags::INSENSITIVE)
            || context.state.contains(WidgetPathState::INSENSITIVE);
        if insensitive {
            state |= WidgetPathState::INSENSITIVE.bits();
        } else {
            if context.has_focus && flags.contains(CellRendererFlags::FOCUSED) {
                state |= WidgetPathState::FOCUSED.bits();
            }
            if flags.contains(CellRendererFlags::PRELIT) {
                state |= WidgetPathState::PRELIGHT.bits();
            }
        }
        if flags.contains(CellRendererFlags::SELECTED) {
            state |= WidgetPathState::SELECTED.bits();
        }
        WidgetPathState::from_bits(state).expect("preserved validated widget state")
    }

    pub fn get_request_mode(&self) -> CellRequestMode {
        self.inner.class.get_request_mode(self)
    }

    pub(crate) fn is_effectively_visible(&self) -> bool {
        self.get_visible() && !self.inner.class.is_collapsed_empty(self)
    }

    pub(crate) fn leading_icon_metrics(
        &self,
        context: &CellRenderContext,
    ) -> Result<Option<CellLeadingIconMetrics>, ToolkitError> {
        if !self.is_effectively_visible() {
            return Ok(None);
        }
        self.inner.class.leading_icon_metrics(self, context)
    }

    pub fn get_preferred_width(&self, context: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        if !self.is_effectively_visible() {
            return Ok(CellRequisition::default());
        }
        let w = self.get_fixed_size().0;
        if w >= 0 { return Ok(CellRequisition::fixed(w as u32)); }
        self.inner.class.get_preferred_width(self, context)?.validate()
    }

    pub fn get_preferred_height(&self, context: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        if !self.is_effectively_visible() {
            return Ok(CellRequisition::default());
        }
        let h = self.get_fixed_size().1;
        if h >= 0 { return Ok(CellRequisition::fixed(h as u32)); }
        self.inner.class.get_preferred_height(self, context)?.validate()
    }

    pub fn get_preferred_height_for_width(&self, context: &CellRenderContext, width: u32) -> Result<CellRequisition, ToolkitError> {
        if !self.is_effectively_visible() {
            return Ok(CellRequisition::default());
        }
        let h = self.get_fixed_size().1;
        if h >= 0 { return Ok(CellRequisition::fixed(h as u32)); }
        self.inner.class.get_preferred_height_for_width(self, context, width)?.validate()
    }

    pub fn get_preferred_width_for_height(&self, context: &CellRenderContext, height: u32) -> Result<CellRequisition, ToolkitError> {
        if !self.is_effectively_visible() {
            return Ok(CellRequisition::default());
        }
        let w = self.get_fixed_size().0;
        if w >= 0 { return Ok(CellRequisition::fixed(w as u32)); }
        self.inner.class.get_preferred_width_for_height(self, context, height)?.validate()
    }

    pub fn get_preferred_size(&self, context: &CellRenderContext) -> Result<CellPreferredSize, ToolkitError> {
        if self.get_request_mode() == CellRequestMode::HeightForWidth {
            let w = self.get_preferred_width(context)?;
            let min_h = self.get_preferred_height_for_width(context, w.minimum)?.minimum;
            let nat_h = self.get_preferred_height_for_width(context, w.natural)?.natural;
            Ok(CellPreferredSize {
                minimum: CellDimensions { width: w.minimum, height: min_h },
                natural: CellDimensions { width: w.natural, height: nat_h },
            })
        } else {
            let h = self.get_preferred_height(context)?;
            let min_w = self.get_preferred_width_for_height(context, h.minimum)?.minimum;
            let nat_w = self.get_preferred_width_for_height(context, h.natural)?.natural;
            Ok(CellPreferredSize {
                minimum: CellDimensions { width: min_w, height: h.minimum },
                natural: CellDimensions { width: nat_w, height: h.natural },
            })
        }
    }

    pub fn get_size(&self, context: &CellRenderContext, area: Option<PixelRect>) -> Result<CellSize, ToolkitError> {
        let size = if self.get_request_mode() == CellRequestMode::HeightForWidth {
            let width = self.get_preferred_width(context)?.minimum;
            CellDimensions { width, height: self.get_preferred_height_for_width(context, width)?.minimum }
        } else {
            let height = self.get_preferred_height(context)?.minimum;
            CellDimensions { width: self.get_preferred_width_for_height(context, height)?.minimum, height }
        };
        let (x_offset, y_offset) = area.map_or((0, 0), |a| offsets(&self.snapshot(), context.direction, a, size));
        Ok(CellSize { x_offset, y_offset, width: size.width, height: size.height })
    }

    pub fn get_aligned_area(&self, context: &CellRenderContext, flags: CellRendererFlags, area: PixelRect) -> Result<PixelRect, ToolkitError> {
        let res = self.inner.class.get_aligned_area(self, context, flags, area)?;
        if res.x() < area.x() || res.y() < area.y() || res.right() > area.right() || res.bottom() > area.bottom() {
            return Err(invalid_metrics());
        }
        Ok(res)
    }

    fn default_aligned_area(&self, context: &CellRenderContext, area: PixelRect) -> Result<PixelRect, ToolkitError> {
        let size = if self.get_request_mode() == CellRequestMode::HeightForWidth {
            let width = area.width().min(self.get_preferred_width(context)?.natural);
            CellDimensions { width, height: area.height().min(self.get_preferred_height_for_width(context, width)?.natural) }
        } else {
            let height = area.width().min(self.get_preferred_height(context)?.natural);
            CellDimensions { width: area.width().min(self.get_preferred_width_for_height(context, height)?.natural), height }
        };
        let (x, y) = offsets(&self.snapshot(), context.direction, area, size);
        PixelRect::new(area.x() + i64::from(x), area.y() + i64::from(y), size.width, size.height).map_err(source)
    }

    pub fn render(&self, context: &CellRenderContext, background: PixelRect, cell: PixelRect, flags: CellRendererFlags) -> Result<CellPaint, ToolkitError> {
        let snapshot = self.snapshot();
        if !snapshot.visible || self.inner.class.is_collapsed_empty(self) {
            return Ok(CellPaint::default());
        }
        let clip = VectorClipRect::from_rect(background).map_err(source)?;
        let request = CellActivation { event: None, path: String::new(), background_area: background, cell_area: cell, flags };
        let mut render_context = context.clone();
        render_context.state = self.get_state(context, flags);
        let style = context.widget.get_style_context().map_err(source)?;
        style.save();
        let rendered = style.add_class(CELL_STYLE_CLASS).map_err(source).and_then(|()| {
            style.set_state_flags(render_context.state);
            self.inner.class.render(self, &render_context, &request)
        });
        let restored = style.restore().map_err(source);
        let body = rendered?.clipped(clip);
        restored?;
        let mut result = CellPaint::default();
        if snapshot.background_set && !flags.contains(CellRendererFlags::SELECTED) && !background.is_empty() {
            let bg = snapshot.background.to_profiled(RgbProfile::Srgb).map_err(source)?;
            result.clipped_fills.push(rectangle_fill(background, bg, context.flatten)?.with_clip(clip).into());
        }
        result.clipped_fills.extend(body.clipped_fills);
        Ok(result)
    }

    pub fn activate(&self, context: &CellRenderContext, activation: &CellActivation) -> Result<bool, ToolkitError> {
        if self.snapshot().mode != CellRendererMode::Activatable {
            return Ok(false);
        }
        self.inner.class.activate(self, context, activation)
    }

    pub fn start_editing(&self, context: &CellRenderContext, activation: &CellActivation) -> Result<Option<CellEditable>, ToolkitError> {
        if self.snapshot().mode != CellRendererMode::Editable {
            return Ok(None);
        }
        let Some(editor) = self.inner.class.start_editing(self, context, activation)? else {
            return Ok(None);
        };
        if editor.inner.completed.get() || editor.inner.removed.get() || editor.widget().is_destroyed() || editor.inner.renderer.borrow().is_some() {
            return Err(invalid_value());
        }
        editor.widget().get_style_context().map_err(source)?.add_class(CELL_STYLE_CLASS).map_err(source)?;
        *editor.inner.renderer.borrow_mut() = Some(Rc::downgrade(&self.inner));
        self.inner.session.replace(Rc::downgrade(&editor.inner));
        self.inner.editor.replace(Some(editor.clone()));
        let event = CellEditingStarted { editor: editor.clone(), path: activation.path.clone() };
        let handlers = self.inner.editing_started.snapshot_ids();
        self.inner.class.editing_started(self, &event);
        self.inner.editing_started.emit_in(&event, &handlers, |_, ()| false, || false);
        self.inner.state.borrow_mut().editing = true;
        Ok(Some(editor))
    }

    pub fn stop_editing(&self, canceled: bool) {
        if !std::mem::replace(&mut self.inner.state.borrow_mut().editing, false) {
            return;
        }
        self.inner.editor.borrow_mut().take();
        if canceled {
            self.inner.class.editing_canceled(self);
            self.inner.editing_canceled.emit(&());
        }
    }

    pub fn get_property(&self, name: &str) -> Result<CellValue, ToolkitError> {
        let s = self.snapshot();
        Ok(match name {
            "xalign" => CellValue::F32(s.xalign),
            "yalign" => CellValue::F32(s.yalign),
            "xpad" => CellValue::U32(u32::from(s.xpad)),
            "ypad" => CellValue::U32(u32::from(s.ypad)),
            "width" => CellValue::I32(s.width),
            "height" => CellValue::I32(s.height),
            "visible" => CellValue::Bool(s.visible),
            "sensitive" => CellValue::Bool(s.sensitive),
            "mode" => CellValue::Mode(s.mode),
            "is-expander" => CellValue::Bool(s.is_expander),
            "is-expanded" => CellValue::Bool(s.is_expanded),
            "editing" => CellValue::Bool(s.editing),
            "cell-background-set" => CellValue::Bool(s.background_set),
            "cell-background-rgba" => CellValue::Rgba(Some(s.background)),
            "cell-background-gdk" => CellValue::Color(Some(rgba_color(s.background))),
            "cell-background" => {
                return Err(ToolkitError::message(ErrorDomain::Render, ErrorKind::PermissionDenied, "cell renderer: read only property: \"write-only cell-background\""));
            }
            _ => self.inner.class.get_property(name)?.ok_or_else(|| {
                ToolkitError::message(ErrorDomain::Render, ErrorKind::NotFound, format!("cell renderer: unknown property: {name:?}"))
            })?,
        })
    }

    fn model_property_value(&self, name: &str, value: &CellValue) -> Result<CellValue, ToolkitError> {
        if matches!(name, "cell-background" | "foreground" | "background" | "markup") {
            return if matches!(value, CellValue::String(_)) { Ok(value.clone()) } else { Err(unsupported("model value requires text conversion")) };
        }
        let expected = self.get_property(name)?;
        if std::mem::discriminant(&expected) == std::mem::discriminant(value) {
            return Ok(value.clone());
        }
        let number = match value {
            CellValue::Bool(v) => f64::from(u8::from(*v)),
            CellValue::I32(v) => f64::from(*v),
            CellValue::U32(v) => f64::from(*v),
            CellValue::F32(v) => f64::from(*v),
            CellValue::F64(v) => *v,
            _ => return Ok(value.clone()),
        };
        if !number.is_finite() {
            return Err(invalid_value());
        }
        Ok(match expected {
            CellValue::Bool(_) => CellValue::Bool(number != 0.0),
            CellValue::I32(_) if number >= f64::from(i32::MIN) && number <= f64::from(i32::MAX) => CellValue::I32(number as i32),
            CellValue::U32(_) if number >= 0.0 && number <= f64::from(u32::MAX) => CellValue::U32(number as u32),
            CellValue::F32(_) if number >= -f64::from(f32::MAX) && number <= f64::from(f32::MAX) => CellValue::F32(number as f32),
            CellValue::F64(_) => CellValue::F64(number),
            CellValue::Mode(_) => match number as i64 {
                0 => CellValue::Mode(CellRendererMode::Inert),
                1 => CellValue::Mode(CellRendererMode::Activatable),
                2 => CellValue::Mode(CellRendererMode::Editable),
                _ => return Err(invalid_value()),
            },
            CellValue::I32(_) | CellValue::U32(_) | CellValue::F32(_) => return Err(invalid_value()),
            _ => value.clone(),
        })
    }

    pub fn set_property(&self, name: &str, value: CellValue) -> Result<(), ToolkitError> {
        let _frozen = self.freeze_notifications();
        match (name, value) {
            ("xalign", CellValue::F32(v)) => self.set_alignment(v, self.get_alignment().1),
            ("yalign", CellValue::F32(v)) => self.set_alignment(self.get_alignment().0, v),
            (name @ ("xpad" | "ypad"), CellValue::U32(v)) => {
                let v = u16::try_from(v).map_err(|_| invalid_value())?;
                self.mutate(|s| Ok(if name == "xpad" { update(&mut s.xpad, v, "xpad") } else { update(&mut s.ypad, v, "ypad") }))
            }
            ("width", CellValue::I32(v)) => self.set_fixed_size(v, self.get_fixed_size().1),
            ("height", CellValue::I32(v)) => self.set_fixed_size(self.get_fixed_size().0, v),
            ("editing", _) => Err(ToolkitError::message(ErrorDomain::Render, ErrorKind::PermissionDenied, format!("cell renderer: read only property: {name:?}"))),
            ("cell-background", CellValue::String(v)) => self.set_background(v.as_deref().map(GdkRgba::parse).transpose().map_err(source)?, None),
            ("cell-background-rgba", CellValue::Rgba(v)) => self.set_background(v, None),
            ("cell-background-gdk", CellValue::Color(v)) => self.set_background(v.map(color_rgba), Some("cell-background-gdk")),
            ("mode", CellValue::Mode(v)) => self.mutate(|s| Ok(update(&mut s.mode, v, "mode"))),
            (name @ ("visible" | "sensitive" | "is-expander" | "is-expanded" | "cell-background-set"), CellValue::Bool(v)) => {
                self.mutate(|s| Ok(match name {
                    "visible" => update(&mut s.visible, v, "visible"),
                    "sensitive" => update(&mut s.sensitive, v, "sensitive"),
                    "is-expander" => update(&mut s.is_expander, v, "is-expander"),
                    "is-expanded" => update(&mut s.is_expanded, v, "is-expanded"),
                    _ => update(&mut s.background_set, v, "cell-background-set"),
                }))
            }
            (name, value) => {
                let _frozen = self.freeze_notifications();
                let Some(props) = self.inner.class.set_property(self, name, value)? else {
                    return Err(ToolkitError::message(ErrorDomain::Render, ErrorKind::NotFound, format!("cell renderer: unknown property: {name:?}")));
                };
                self.notify(props);
                Ok(())
            }
        }
    }

    fn set_background(&self, value: Option<GdkRgba>, requested: Option<&'static str>) -> Result<(), ToolkitError> {
        self.mutate(|s| {
            let mut props = update(&mut s.background_set, value.is_some(), "cell-background-set");
            if let Some(v) = value {
                s.background = v;
            }
            props.push("cell-background-rgba");
            props.extend(requested);
            Ok(props)
        })
    }
}

fn offsets(state: &CellRendererSnapshot, dir: WidgetLayoutDirection, area: PixelRect, size: CellDimensions) -> (i32, i32) {
    let xalign = if dir == WidgetLayoutDirection::RightToLeft { 1.0 - f64::from(state.xalign) } else { f64::from(state.xalign) };
    let x = (xalign * (f64::from(area.width()) - f64::from(size.width))).clamp(0.0, f64::from(i32::MAX)) as i32;
    let y = (f64::from(state.yalign) * (f64::from(area.height()) - f64::from(size.height))).clamp(0.0, f64::from(i32::MAX)) as i32;
    (x, y)
}

fn update<T: PartialEq>(field: &mut T, value: T, property: &'static str) -> Vec<&'static str> {
    if *field == value { Vec::new() } else { *field = value; vec![property] }
}

fn color_rgba(c: GdkColor) -> GdkRgba {
    let s = f64::from(u16::MAX);
    GdkRgba::new(f64::from(c.red) / s, f64::from(c.green) / s, f64::from(c.blue) / s, 1.0)
}

fn rgba_color(c: GdkRgba) -> GdkColor {
    let s = f64::from(u16::MAX);
    GdkColor { pixel: 0, red: (c.red * s) as u16, green: (c.green * s) as u16, blue: (c.blue * s) as u16 }
}

fn rectangle_fill(rect: PixelRect, color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    crate::widget_paint::rectangle_fill(rect, color, flatten).map_err(source)
}

fn cell_offset_origin(origin: i64, offset: i64, padding: u16) -> Result<i64, ToolkitError> {
    origin.checked_add(offset).and_then(|v| v.checked_add(i64::from(padding))).ok_or_else(invalid_metrics)
}

fn cell_content_bounds(renderer: &CellRenderer, area: PixelRect) -> Result<PixelRect, ToolkitError> {
    let (xpad, ypad) = renderer.get_padding();
    PixelRect::new(
        area.x().checked_add(i64::from(xpad)).ok_or_else(invalid_metrics)?,
        area.y().checked_add(i64::from(ypad)).ok_or_else(invalid_metrics)?,
        area.width().saturating_sub(u32::from(xpad) * 2),
        area.height().saturating_sub(u32::from(ypad) * 2),
    )
    .map_err(source)
}

fn checked_extent(value: f64) -> Result<u32, ToolkitError> {
    if !value.is_finite() || value < 0.0 || value.ceil() > f64::from(i32::MAX) {
        return Err(invalid_metrics());
    }
    Ok(value.ceil() as u32)
}

macro_rules! cell_wrapper {
    ($name:ident, $class:ty) => {
        #[derive(Clone)]
        pub struct $name {
            renderer: CellRenderer,
            #[allow(dead_code)]
            class: Rc<$class>,
        }
        impl Default for $name {
            fn default() -> Self { Self::new() }
        }
        impl $name {
            pub fn renderer(&self) -> CellRenderer { self.renderer.clone() }
        }
    };
}

// --- CellEditable ---

enum CellEditorControl {
    Entry,
    Combo(crate::combo_box::ComboBox),
    Spin(crate::spin_button::SpinButton),
}

struct EditableInner {
    entry: Entry,
    body: crate::widget_object::OwnedWidget,
    control: CellEditorControl,
    path: String,
    canceled: Cell<bool>,
    completed: Cell<bool>,
    removed: Cell<bool>,
    renderer: RefCell<Option<Weak<RendererInner>>>,
    done: Signal<CellEditable>,
    remove: Signal<CellEditable>,
}

#[derive(Clone)]
pub struct CellEditable {
    inner: Rc<EditableInner>,
}

impl CellEditable {
    pub fn new(entry: Entry, path: &str) -> Self {
        let body = crate::widget_object::OwnedWidget::new(entry.clone());
        Self::with_control(entry, body, CellEditorControl::Entry, path)
    }

    fn with_control(entry: Entry, body: crate::widget_object::OwnedWidget, control: CellEditorControl, path: &str) -> Self {
        Self {
            inner: Rc::new(EditableInner {
                entry,
                body,
                control,
                path: path.to_owned(),
                canceled: Cell::new(false),
                completed: Cell::new(false),
                removed: Cell::new(false),
                renderer: RefCell::new(None),
                done: Signal::new(),
                remove: Signal::new(),
            }),
        }
    }

    fn listen(&self) {
        let weak = Rc::downgrade(&self.inner);
        self.inner.entry.connect_activate(move |_| {
            if let Some(inner) = weak.upgrade() {
                let ed = CellEditable { inner };
                ed.editing_done();
                ed.remove_widget();
            }
        });
        let weak = Rc::downgrade(&self.inner);
        let _ = self.inner.entry.widget().connect_specific_event(crate::widget::WidgetEventKind::KeyPress, move |event| {
            weak.upgrade().is_some_and(|inner| CellEditable { inner }.key_press(event.event.get_keyval()))
        });
    }

    fn key_press(&self, keyval: Option<u32>) -> bool {
        let finishing = match keyval {
            Some(CELL_KEY_ESCAPE) => { self.inner.canceled.set(true); true }
            Some(CELL_KEY_UP | CELL_KEY_DOWN) => matches!(self.inner.control, CellEditorControl::Entry),
            _ => false,
        };
        if finishing {
            self.editing_done();
            self.remove_widget();
        }
        finishing
    }

    pub fn entry(&self) -> Entry { self.inner.entry.clone() }
    pub fn widget(&self) -> WidgetState { self.inner.body.widget_state() }
    pub fn object(&self) -> crate::widget_object::OwnedWidget { self.inner.body.clone() }
    pub fn path(&self) -> &str { &self.inner.path }
    pub fn editing_canceled(&self) -> bool { self.inner.canceled.get() }

    pub fn combo_box(&self) -> Option<crate::combo_box::ComboBox> {
        match &self.inner.control { CellEditorControl::Combo(c) => Some(c.clone()), _ => None }
    }

    pub fn spin_button(&self) -> Option<crate::spin_button::SpinButton> {
        match &self.inner.control { CellEditorControl::Spin(s) => Some(s.clone()), _ => None }
    }

    pub fn set_editing_canceled(&self, canceled: bool) {
        if self.inner.canceled.replace(canceled) != canceled {
            self.widget().notify_property("editing-canceled");
        }
    }

    pub fn start_editing(&self) -> Result<(), ToolkitError> { self.start_editing_with_event(None) }

    pub fn start_editing_with_event(&self, _event: Option<&crate::gdk_event::GdkEvent>) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() {
            return Err(invalid_value());
        }
        self.listen();
        self.inner.entry.editable().select_region_signed(0, -1);
        Ok(())
    }

    pub fn editing_done(&self) {
        self.inner.completed.set(true);
        let destroyed = self.widget().is_destroyed();
        if let Some(renderer) = self.inner.renderer.borrow().as_ref().and_then(Weak::upgrade) {
            CellRenderer { inner: renderer }.stop_editing(self.inner.canceled.get() || destroyed);
        }
        if !destroyed {
            self.inner.done.emit(self);
        }
    }

    pub fn remove_widget(&self) {
        self.inner.removed.set(true);
        if !self.widget().is_destroyed() {
            self.inner.remove.emit(self);
        }
    }

    crate::signal_methods! {
        pub connect connect_editing_done(&CellEditable) => [inner.done];
        pub disconnect disconnect_editing_done => [inner.done];
        pub connect connect_remove_widget(&CellEditable) => [inner.remove];
        pub disconnect disconnect_remove_widget => [inner.remove];
    }
}

// --- CellRendererToggle ---

#[derive(Clone, Copy, Debug, PartialEq)]
struct CellToggleState {
    active: bool,
    activatable: bool,
    inconsistent: bool,
    radio: bool,
    indicator_size: u32,
}

#[derive(Clone, Debug)]
pub struct CellToggled {
    pub path: String,
}

struct ToggleClass {
    state: RefCell<CellToggleState>,
    toggled: Signal<CellToggled>,
}

cell_wrapper!(CellRendererToggle, ToggleClass);

impl CellRendererToggle {
    pub fn new() -> Self {
        let class = Rc::new(ToggleClass {
            state: RefCell::new(CellToggleState {
                active: false, activatable: true, inconsistent: false, radio: false, indicator_size: 0,
            }),
            toggled: Signal::new(),
        });
        let renderer = CellRenderer::new(class.clone());
        {
            let mut s = renderer.inner.state.borrow_mut();
            s.mode = CellRendererMode::Activatable;
            s.xpad = DEFAULT_CELL_PADDING;
            s.ypad = DEFAULT_CELL_PADDING;
        }
        Self { renderer, class }
    }

    pub fn get_active(&self) -> bool { self.class.state.borrow().active }
    pub fn get_activatable(&self) -> bool { self.class.state.borrow().activatable }
    pub fn get_radio(&self) -> bool { self.class.state.borrow().radio }
    pub fn set_active(&self, value: bool) -> Result<(), ToolkitError> { self.renderer.set_property("active", CellValue::Bool(value)) }
    pub fn set_activatable(&self, value: bool) -> Result<(), ToolkitError> { self.renderer.set_property("activatable", CellValue::Bool(value)) }
    pub fn set_radio(&self, value: bool) -> Result<(), ToolkitError> { self.class.state.borrow_mut().radio = value; Ok(()) }

    crate::signal_methods! {
        pub connect connect_toggled(&CellToggled) => [class.toggled];
        pub connect_after connect_toggled_after(&CellToggled) => [class.toggled];
        pub disconnect disconnect_toggled => [class.toggled];
    }
}

impl ToggleClass {
    fn style(&self, context: &CellRenderContext, flags: Option<WidgetPathState>) -> Result<crate::style_context::StyleCapture, ToolkitError> {
        let style = context.widget.get_style_context().map_err(source)?;
        style
            .capture_named(if self.state.borrow().radio { "radio" } else { "check" }, flags.unwrap_or_else(|| style.get_state()))
            .map_err(source)
    }

    fn dimensions(&self, base: &CellRendererSnapshot, capture: &crate::style_context::StyleCapture) -> Result<CellDimensions, ToolkitError> {
        let ind = self.state.borrow().indicator_size;
        let css = capture.computed();
        let (w, h) = if ind == 0 {
            (
                if css.minimum_width == 0 { DEFAULT_CELL_INDICATOR_SIZE } else { css.minimum_width },
                if css.minimum_height == 0 { DEFAULT_CELL_INDICATOR_SIZE } else { css.minimum_height },
            )
        } else {
            (ind, ind)
        };
        let w = u64::from(w) + u64::from(base.xpad) * 2 + u64::from(css.padding.left) + u64::from(css.padding.right) + u64::from(css.border_width) * 2;
        let h = u64::from(h) + u64::from(base.ypad) * 2 + u64::from(css.padding.top) + u64::from(css.padding.bottom) + u64::from(css.border_width) * 2;
        if w > i32::MAX as u64 || h > i32::MAX as u64 {
            return Err(invalid_metrics());
        }
        Ok(CellDimensions { width: w as u32, height: h as u32 })
    }
}

impl CellRendererClass for ToggleClass {
    fn get_size(&self, renderer: &CellRenderer, context: &CellRenderContext) -> Result<CellDimensions, ToolkitError> {
        self.dimensions(&renderer.snapshot(), &self.style(context, None)?)
    }

    fn render(&self, renderer: &CellRenderer, context: &CellRenderContext, activation: &CellActivation) -> Result<CellPaint, ToolkitError> {
        if activation.cell_area.is_empty() {
            return Ok(CellPaint::default());
        }
        let snap = *self.state.borrow();
        let base = renderer.snapshot();
        let size = self.dimensions(&base, &self.style(context, None)?)?;
        let w = size.width.saturating_sub(u32::from(base.xpad) * 2);
        let h = size.height.saturating_sub(u32::from(base.ypad) * 2);
        if w == 0 || h == 0 {
            return Ok(CellPaint::default());
        }
        let (x, y) = offsets(&base, context.direction, activation.cell_area, size);
        let bounds = PixelRect::new(
            cell_offset_origin(activation.cell_area.x(), i64::from(x), base.xpad)?,
            cell_offset_origin(activation.cell_area.y(), i64::from(y), base.ypad)?,
            w,
            h,
        ).map_err(source)?;
        let mut flags = renderer.get_state(context, activation.flags).bits()
            & !(WidgetPathState::CHECKED.bits() | WidgetPathState::INCONSISTENT.bits());
        if !snap.activatable { flags |= WidgetPathState::INSENSITIVE.bits(); }
        if snap.inconsistent { flags |= WidgetPathState::INCONSISTENT.bits(); }
        else if snap.active { flags |= WidgetPathState::CHECKED.bits(); }
        let paint = self.style(context, Some(WidgetPathState::from_bits(flags).map_err(source)?))?;
        let style = paint.paint_style(context.style).map_err(source)?;
        let fills = crate::widget_paint::paint_cell_indicator(
            bounds,
            crate::widget_paint::CellIndicatorPaint {
                kind: if snap.radio { WidgetIndicatorKind::Radio } else { WidgetIndicatorKind::Check },
                active: snap.active,
                inconsistent: snap.inconsistent,
                metrics: context.indicator,
            },
            style,
            context.flatten,
        ).map_err(source)?;
        Ok(CellPaint::from_fills(fills).clipped(VectorClipRect::from_rect(activation.cell_area).map_err(source)?))
    }

    fn activate(&self, _renderer: &CellRenderer, _context: &CellRenderContext, activation: &CellActivation) -> Result<bool, ToolkitError> {
        if !self.state.borrow().activatable { return Ok(false); }
        self.toggled.emit(&CellToggled { path: activation.path.clone() });
        Ok(true)
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        let s = self.state.borrow();
        Ok(match name {
            "active" => Some(CellValue::Bool(s.active)),
            "activatable" => Some(CellValue::Bool(s.activatable)),
            "radio" => Some(CellValue::Bool(s.radio)),
            "inconsistent" => Some(CellValue::Bool(s.inconsistent)),
            "indicator-size" => Some(CellValue::I32(s.indicator_size as i32)),
            _ => None,
        })
    }

    fn set_property(&self, _renderer: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        let s = &mut *self.state.borrow_mut();
        Ok(Some(match (name, value) {
            ("active", CellValue::Bool(v)) => update(&mut s.active, v, "active"),
            ("activatable", CellValue::Bool(v)) => update(&mut s.activatable, v, "activatable"),
            ("radio", CellValue::Bool(v)) => update(&mut s.radio, v, "radio"),
            ("inconsistent", CellValue::Bool(v)) => update(&mut s.inconsistent, v, "inconsistent"),
            ("indicator-size", CellValue::I32(v)) if v >= 0 => update(&mut s.indicator_size, v as u32, "indicator-size"),
            ("active" | "activatable" | "radio" | "inconsistent" | "indicator-size", _) => return Err(invalid_value()),
            _ => return Ok(None),
        }))
    }
}

// --- CellRendererText ---

#[derive(Clone, Debug, PartialEq)]
pub struct CellTextSnapshot {
    pub rich_style: TextTagStyle,
    pub text: Option<String>,
    pub attributes: Option<Rc<Vec<crate::text_markup::TextMarkupRun>>>,
    pub markup_set: bool,
    pub editable: bool,
    pub editable_set: bool,
    pub placeholder_text: Option<String>,
    pub foreground: GdkRgba,
    pub foreground_set: bool,
    pub background: GdkRgba,
    pub background_set: bool,
    pub font_size_points: Option<f64>,
    pub scale: f64,
    pub scale_set: bool,
    pub rise: i32,
    pub rise_set: bool,
    pub ellipsize: TextEllipsizeMode,
    pub ellipsize_set: bool,
    pub alignment: TextLineAlignment,
    pub align_set: bool,
    pub wrap_mode: TextWrapMode,
    pub wrap_width: i32,
    pub width_chars: i32,
    pub max_width_chars: i32,
    pub single_paragraph_mode: bool,
    pub fixed_height_rows: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct CellEdited {
    pub path: String,
    pub new_text: String,
}

#[derive(Clone)]
struct CellFixedHeightSource {
    font: Arc<Font>,
    description: TextFontDescriptionValue,
    points: Option<f64>,
    context_size: f64,
    scale: f64,
    padding: (u16, u16),
    rows: u32,
}

impl CellFixedHeightSource {
    fn same_source(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.font, &o.font) && self.description == o.description && self.points == o.points
            && self.context_size == o.context_size && self.scale == o.scale && self.padding == o.padding && self.rows == o.rows
    }
}

struct TextClass {
    state: RefCell<CellTextSnapshot>,
    services: RefCell<Option<CellTextServices>>,
    fixed_height_source: RefCell<Option<CellFixedHeightSource>>,
    edited: Signal<CellEdited>,
}

cell_wrapper!(CellRendererText, TextClass);

impl CellRendererText {
    pub fn new() -> Self {
        let class = Rc::new(TextClass {
            state: RefCell::new(CellTextSnapshot {
                rich_style: TextTagStyle::default(),
                text: None,
                attributes: None,
                markup_set: false,
                editable: false,
                editable_set: false,
                placeholder_text: None,
                foreground: GdkRgba::new(0.0, 0.0, 0.0, 0.0),
                foreground_set: false,
                background: GdkRgba::new(0.0, 0.0, 0.0, 0.0),
                background_set: false,
                font_size_points: None,
                scale: 1.0,
                scale_set: false,
                rise: 0,
                rise_set: false,
                ellipsize: TextEllipsizeMode::None,
                ellipsize_set: false,
                alignment: TextLineAlignment::Start,
                align_set: false,
                wrap_mode: TextWrapMode::Character,
                wrap_width: -1,
                width_chars: -1,
                max_width_chars: -1,
                single_paragraph_mode: false,
                fixed_height_rows: None,
            }),
            services: RefCell::new(None),
            fixed_height_source: RefCell::new(None),
            edited: Signal::new(),
        });
        let renderer = CellRenderer::new(class.clone());
        apply_text_cell_defaults(&renderer);
        Self { renderer, class }
    }

    pub fn snapshot(&self) -> CellTextSnapshot { self.class.state.borrow().clone() }

    pub fn set_text_services(&self, services: Option<CellTextServices>) {
        self.class.services.replace(services);
        self.class.fixed_height_source.replace(None);
        self.renderer.notify(vec!["font-desc", "language"]);
    }

    pub fn set_markup(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        self.renderer.set_property("markup", CellValue::String(value.map(str::to_owned)))
    }

    pub fn set_attributes(&self, attributes: Option<Rc<Vec<crate::text_markup::TextMarkupRun>>>) -> Result<(), ToolkitError> {
        self.renderer.set_property("attributes", CellValue::TextRuns(attributes))
    }

    pub fn set_text(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        self.renderer.set_property("text", CellValue::String(value.map(str::to_owned)))
    }

    pub fn set_editable(&self, value: bool) -> Result<(), ToolkitError> {
        self.renderer.set_property("editable", CellValue::Bool(value))
    }

    crate::signal_methods! {
        pub connect connect_edited(&CellEdited) => [class.edited];
        pub connect_after connect_edited_after(&CellEdited) => [class.edited];
        pub disconnect disconnect_edited => [class.edited];
    }

    pub fn set_fixed_height_from_font(&self, rows: i32) -> Result<(), ToolkitError> {
        self.class.fixed_height_source.replace(None);
        if rows == -1 {
            self.class.state.borrow_mut().fixed_height_rows = None;
            self.renderer.set_fixed_size(self.renderer.get_fixed_size().0, -1)?;
        } else if rows > 0 {
            self.class.state.borrow_mut().fixed_height_rows = Some(rows as u32);
        } else {
            return Err(invalid_value());
        }
        Ok(())
    }
}

fn apply_text_cell_defaults(renderer: &CellRenderer) {
    let mut s = renderer.inner.state.borrow_mut();
    s.xalign = 0.0;
    s.xpad = DEFAULT_CELL_PADDING;
    s.ypad = DEFAULT_CELL_PADDING;
}

fn cell_font_size_at_dpi(state: &CellTextSnapshot, context: &CellRenderContext, dpi: f64) -> Result<f64, ToolkitError> {
    let points = if state.rich_style.is_set(TextAttributeKey::Size) {
        let configured = state.font_size_points.unwrap_or(0.0);
        if state.rich_style.values.font.as_ref().is_some_and(|f| f.absolute_size) {
            configured
        } else {
            configured * dpi / POINTS_PER_INCH
        }
    } else {
        context.style.font_size
    };
    let size = points * if state.scale_set { state.scale } else { 1.0 };
    if !size.is_finite() || size < 0.0 {
        return Err(invalid_metrics());
    }
    Ok(size)
}

fn cell_shows_placeholder(state: &CellTextSnapshot) -> bool {
    state.editable && state.placeholder_text.is_some() && state.text.as_deref().is_none_or(str::is_empty)
}

fn cell_placeholder_color(context: &CellRenderContext) -> Result<ProfiledColor, ToolkitError> {
    let color = context
        .widget
        .get_style_context()
        .map_err(source)?
        .lookup_color(CELL_PLACEHOLDER_COLOR_NAME)
        .map_err(source)?
        .unwrap_or(
            GdkRgba::new(DEFAULT_CELL_PLACEHOLDER_CHANNEL, DEFAULT_CELL_PLACEHOLDER_CHANNEL, DEFAULT_CELL_PLACEHOLDER_CHANNEL, 1.0)
                .to_profiled(RgbProfile::Srgb)
                .map_err(source)?,
        );
    let unit = f64::from(u16::MAX);
    let q = |v: f64| (v * unit).round().clamp(0.0, unit) / unit;
    ProfiledColor::new(color.channels().map(q), q(color.alpha()), RgbProfile::Srgb).map_err(source)
}

fn cell_wrap_mode(state: &CellTextSnapshot) -> TextWrapMode {
    if state.wrap_width >= 0 { state.wrap_mode } else { TextWrapMode::Character }
}

fn needs_glyph_fallback(context: &CellRenderContext, text: &str) -> Result<bool, ToolkitError> {
    if !text.chars().any(|c| matches!(context.font.glyph_for_char(c), Ok(None))) {
        return Ok(false);
    }
    let map = context.widget.effective_font_map().map_err(debug_source)?;
    Ok(map.is_some_and(|m| m.glyph_fallback().is_some()))
}

fn displayed_text(state: &CellTextSnapshot, placeholder: bool) -> String {
    let raw = if placeholder {
        state.placeholder_text.as_deref().unwrap_or("")
    } else {
        state.text.as_deref().unwrap_or("")
    };
    if state.single_paragraph_mode && raw.contains(CELL_PARAGRAPH_SEPARATORS) {
        raw.chars().map(|c| if CELL_PARAGRAPH_SEPARATORS.contains(&c) { ' ' } else { c }).collect()
    } else {
        raw.to_owned()
    }
}

enum CellTextLayout {
    Empty,
    Scalar(TextLayout),
    Shaped {
        layout: ShapedTextLayout,
        values: TextAttributesValues,
        decorations: Option<TextDecorationMetrics>,
    },
}

impl CellTextLayout {
    fn width(&self) -> f64 {
        match self {
            Self::Empty => 0.0,
            Self::Scalar(l) => l.lines().iter().map(|line| line.run().advance()).fold(0.0, f64::max),
            Self::Shaped { layout, .. } => layout.lines().iter().map(|line| line.width()).fold(0.0, f64::max),
        }
    }

    fn height(&self) -> f64 {
        match self {
            Self::Empty => 0.0,
            Self::Scalar(l) => l.height(),
            Self::Shaped { layout, .. } => layout.height(),
        }
    }

    fn positioned(self, origin: PathPoint, width: f64, alignment: TextLineAlignment) -> Result<Self, ToolkitError> {
        Ok(match self {
            Self::Empty => Self::Empty,
            Self::Scalar(l) => Self::Scalar(l.positioned_with_line_alignment(origin, width, alignment).map_err(source)?),
            Self::Shaped { layout, values, decorations } => Self::Shaped {
                layout: layout.positioned_with_line_alignment(origin, width, alignment).map_err(source)?,
                values,
                decorations,
            },
        })
    }

    fn vector_fills(&self, flatten: FlattenOptions, color: ProfiledColor, override_fg: bool) -> Result<Vec<VectorFill>, ToolkitError> {
        match self {
            Self::Empty => Ok(Vec::new()),
            Self::Scalar(l) => l.vector_fills(flatten, color).map_err(source),
            Self::Shaped { layout, values, decorations } => {
                let mut values = values.clone();
                if override_fg { values.foreground = None; }
                let color = values.foreground.unwrap_or(color);
                if values.underline == TextUnderline::None && !values.strikethrough && !values.draw_background {
                    return layout.vector_fills(flatten, color).map_err(source);
                }
                let metrics = decorations.ok_or_else(|| unsupported("explicit cell text decoration metrics required"))?;
                values.paragraph_fills(layout, flatten, color, metrics).map_err(source)
            }
        }
    }
}

struct CellFontRecording<'a> {
    provider: &'a dyn TextAttributeFontProvider,
    resolved: RefCell<Option<Arc<Font>>>,
}

impl TextAttributeFontProvider for CellFontRecording<'_> {
    fn font(&self, desc: Option<&TextFontDescription>, lang: Option<&str>, fallback: bool) -> Result<Arc<Font>, ToolkitError> {
        let font = self.provider.font(desc, lang, fallback)?;
        self.resolved.replace(Some(font.clone()));
        Ok(font)
    }

    fn glyph_fallback(&self) -> Option<crate::text_run::TextFontFallback> {
        self.provider.glyph_fallback()
    }
}

impl TextClass {
    fn resolve_fixed_height(&self, renderer: &CellRenderer, context: &CellRenderContext) -> Result<(), ToolkitError> {
        let state = self.state.borrow().clone();
        let Some(rows) = state.fixed_height_rows else { return Ok(()) };
        let src = CellFixedHeightSource {
            font: context.font.clone(),
            description: state.rich_style.font_description_value(),
            points: state.font_size_points,
            context_size: context.style.font_size,
            scale: if state.scale_set { state.scale } else { 1.0 },
            padding: renderer.get_padding(),
            rows,
        };
        if self.fixed_height_source.borrow().as_ref().is_some_and(|old| old.same_source(&src)) {
            return Ok(());
        }
        let mut sample = state.clone();
        sample.text = Some("M".to_owned());
        sample.attributes = None;
        sample.wrap_width = -1;
        sample.ellipsize_set = false;
        let row_h = self.layout(&sample, context, None, false)?.height().round();
        let height = checked_extent(row_h * f64::from(rows) + f64::from(renderer.get_padding().1) * 2.0)?;
        renderer.set_fixed_size(renderer.get_fixed_size().0, height as i32)?;
        self.fixed_height_source.replace(Some(src));
        Ok(())
    }

    fn layout(&self, state: &CellTextSnapshot, context: &CellRenderContext, width: Option<f64>, placeholder: bool) -> Result<CellTextLayout, ToolkitError> {
        let text = displayed_text(state, placeholder);
        let services = self.services.borrow().clone();
        let dpi = services.as_ref().map_or(DEFAULT_LOGICAL_DPI, |s| s.dpi);
        let font_size = cell_font_size_at_dpi(state, context, dpi)?;
        if font_size == 0.0 {
            return Ok(CellTextLayout::Empty);
        }
        let rich_keys = [
            TextAttributeKey::Family, TextAttributeKey::Style, TextAttributeKey::Variant,
            TextAttributeKey::Weight, TextAttributeKey::Stretch, TextAttributeKey::Language,
            TextAttributeKey::FontGravity, TextAttributeKey::FontVariations,
            TextAttributeKey::FontDescriptionFeatures, TextAttributeKey::Underline, TextAttributeKey::Strikethrough,
        ];
        let has_attrs = state.attributes.as_ref().is_some_and(|r| !r.is_empty());
        let services = match services {
            Some(s) => s,
            None if has_attrs || rich_keys.iter().any(|k| state.rich_style.is_set(*k)) || needs_glyph_fallback(context, &text)? => {
                CellTextServices::for_widget(&context.widget)?
            }
            None => {
                let mut opts = TextLayoutOptions::new(PathPoint::new(0.0, 0.0).map_err(source)?, width.unwrap_or(MAX_CELL_LAYOUT_WIDTH), font_size);
                opts.missing_glyphs = context.style.missing_glyphs;
                opts.kerning = context.style.kerning;
                opts.alignment = if state.align_set { state.alignment } else { TextLineAlignment::Start };
                if width.is_some() { opts.wrap = cell_wrap_mode(state); }
                let layout = if width.is_some() && state.ellipsize_set && state.ellipsize != TextEllipsizeMode::None {
                    TextLayout::from_text_ellipsized_clipped(context.font.clone(), &text, opts, TextEllipsisOptions { mode: state.ellipsize, maximum_lines_per_paragraph: Some(1) })
                } else {
                    TextLayout::from_text_clipped(context.font.clone(), &text, opts)
                }
                .map_err(source)?;
                return Ok(CellTextLayout::Scalar(layout));
            }
        };

        let mut base_font = services.base_description.clone();
        if let Some(f) = &mut base_font { f.size = 0; }
        let base_vals = TextAttributesValues { font: base_font, ..TextAttributesValues::default() };
        let mut style_chain = Vec::new();
        if let Some(runs) = state.attributes.as_ref() {
            if let Some(first) = runs.first() {
                style_chain.push(first.style.clone());
            }
        }
        style_chain.push(Rc::new(state.rich_style.clone()));
        let mut values = crate::text_attributes::resolve_text_attributes(&base_vals, &style_chain).map_err(source)?;
        if let Some(f) = &mut values.font { f.size = 0; }
        values.justification = if state.align_set {
            match state.alignment {
                TextLineAlignment::Start => TextJustification::Left,
                TextLineAlignment::Center => TextJustification::Center,
                TextLineAlignment::End => TextJustification::Right,
            }
        } else {
            TextJustification::Left
        };
        if width.is_some() {
            values.wrap_mode = match cell_wrap_mode(state) {
                TextWrapMode::None => TextAttributeWrap::None,
                TextWrapMode::Character => TextAttributeWrap::Character,
                TextWrapMode::Word => TextAttributeWrap::Word,
                TextWrapMode::WordCharacter => TextAttributeWrap::WordCharacter,
            };
        }
        let dir = if context.direction == WidgetLayoutDirection::RightToLeft {
            TextShapeDirection::RightToLeft
        } else {
            TextShapeDirection::LeftToRight
        };
        let mut opts = ShapedTextLayoutOptions::new(PathPoint::new(0.0, 0.0).map_err(source)?, width.unwrap_or(MAX_CELL_LAYOUT_WIDTH), font_size, dir);
        opts.missing_glyphs = context.style.missing_glyphs;
        let recorder = CellFontRecording { provider: &*services.provider, resolved: RefCell::new(None) };
        let layout = values
            .shape_paragraph_with_raster(&text, &recorder, opts, services.script, services.dpi, context.widget.font_raster_options())
            .map_err(source)?;
        let layout = if width.is_some() && state.ellipsize_set && state.ellipsize != TextEllipsizeMode::None {
            let font = recorder.resolved.borrow_mut().take().ok_or_else(invalid_metrics)?;
            ShapedTextLayout::from_text_ellipsized_clipped(
                font,
                &text,
                layout.options(),
                layout.shaping_configuration(),
                TextEllipsisOptions { mode: state.ellipsize, maximum_lines_per_paragraph: Some(1) },
            ).map_err(source)?
        } else {
            layout
        };
        Ok(CellTextLayout::Shaped { layout, values, decorations: services.decorations })
    }
}

impl CellRendererClass for TextClass {
    fn edited(&self, _renderer: &CellRenderer, event: CellEdited) {
        self.edited.emit(&event);
    }

    fn get_preferred_width(&self, renderer: &CellRenderer, context: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        self.resolve_fixed_height(renderer, context)?;
        let state = self.state.borrow().clone();
        let full = self.layout(&state, context, None, cell_shows_placeholder(&state))?.width().ceil();
        let mut sample = state.clone();
        sample.text = Some(CELL_APPROXIMATE_WIDTH_SAMPLE.to_owned());
        sample.attributes = None;
        let char_w = (self.layout(&sample, context, None, false)?.width() / CELL_APPROXIMATE_WIDTH_SAMPLE.chars().count() as f64).round();
        let pad = f64::from(renderer.get_padding().0) * 2.0;
        let ellipsis = state.ellipsize_set && state.ellipsize != TextEllipsizeMode::None;
        let mut min_w = if ellipsis || state.width_chars > 0 {
            full.min(char_w * f64::from(state.width_chars.max(if ellipsis { ELLIPSIS_MINIMUM_CHARACTERS } else { 0 })))
        } else if state.wrap_width >= 0 {
            full.min(f64::from(state.wrap_width))
        } else {
            full
        };
        let mut nat_w = if state.width_chars > 0 { full.max(char_w * f64::from(state.width_chars)) } else { full };
        if state.max_width_chars > 0 {
            let max_w = char_w * f64::from(state.max_width_chars);
            min_w = min_w.min(max_w);
            nat_w = nat_w.min(max_w);
        }
        let minimum = checked_extent(min_w + pad)?;
        Ok(CellRequisition { minimum, natural: checked_extent(nat_w + pad)?.max(minimum) })
    }

    fn get_preferred_height(&self, renderer: &CellRenderer, context: &CellRenderContext) -> Result<CellRequisition, ToolkitError> {
        let min_w = self.get_preferred_width(renderer, context)?.minimum;
        self.get_preferred_height_for_width(renderer, context, min_w)
    }

    fn get_preferred_height_for_width(&self, renderer: &CellRenderer, context: &CellRenderContext, width: u32) -> Result<CellRequisition, ToolkitError> {
        self.resolve_fixed_height(renderer, context)?;
        let fixed = renderer.get_fixed_size().1;
        if fixed >= 0 { return Ok(CellRequisition::fixed(fixed as u32)); }
        let state = self.state.borrow().clone();
        let (xpad, ypad) = renderer.get_padding();
        let avail = f64::from(width.saturating_sub(u32::from(xpad) * 2));
        let h = self.layout(&state, context, Some(avail), cell_shows_placeholder(&state))?.height();
        Ok(CellRequisition::fixed(checked_extent(h + f64::from(ypad) * 2.0)?))
    }

    fn render(&self, renderer: &CellRenderer, context: &CellRenderContext, activation: &CellActivation) -> Result<CellPaint, ToolkitError> {
        let state = self.state.borrow().clone();
        let base = renderer.snapshot();
        let width = activation.cell_area.width().saturating_sub(u32::from(base.xpad) * 2);
        if width == 0 || activation.cell_area.height() == 0 {
            return Ok(CellPaint::default());
        }
        let placeholder = cell_shows_placeholder(&state);
        let unwrapped = self.layout(&state, context, None, placeholder)?;
        let measured = if state.wrap_width >= 0 {
            self.layout(&state, context, Some(f64::from(width).min(unwrapped.width())), placeholder)?
        } else {
            unwrapped
        };
        let cell_h = activation.cell_area.height().saturating_sub(u32::from(base.ypad) * 2);
        let size = CellDimensions {
            width: checked_extent(measured.width())?.min(width).saturating_add(u32::from(base.xpad) * 2),
            height: checked_extent(measured.height())?.min(cell_h).saturating_add(u32::from(base.ypad) * 2),
        };
        let (x, y) = offsets(&base, context.direction, activation.cell_area, size);
        let layout = if state.ellipsize_set && state.ellipsize != TextEllipsizeMode::None {
            let avail = f64::from(width.saturating_sub(x.max(0) as u32));
            self.layout(&state, context, Some(avail), placeholder)?
        } else {
            measured
        };
        let align_w = layout.width();
        let align = if state.align_set {
            state.alignment
        } else if context.direction == WidgetLayoutDirection::RightToLeft {
            TextLineAlignment::End
        } else {
            TextLineAlignment::Start
        };
        let origin = PathPoint::new(
            activation.cell_area.x() as f64 + f64::from(x) + f64::from(base.xpad),
            activation.cell_area.y() as f64 + f64::from(y) + f64::from(base.ypad),
        ).map_err(source)?;
        let layout = layout.positioned(origin, align_w, align)?;
        let disabled = renderer.get_state(context, activation.flags).contains(WidgetPathState::INSENSITIVE);
        let selected = activation.flags.contains(CellRendererFlags::SELECTED);
        let color = if placeholder {
            cell_placeholder_color(context)?
        } else if state.foreground_set && !selected {
            state.foreground.to_profiled(RgbProfile::Srgb).map_err(source)?
        } else if disabled {
            context.style.disabled.text
        } else if selected {
            context.style.active.text
        } else {
            context.style.normal.text
        };
        let mut result = CellPaint::default();
        if state.background_set && !selected && !activation.background_area.is_empty() {
            let bg = state.background.to_profiled(RgbProfile::Srgb).map_err(source)?;
            let clip = VectorClipRect::from_rect(activation.background_area).map_err(source)?;
            result.clipped_fills.push(rectangle_fill(activation.background_area, bg, context.flatten)?.with_clip(clip).into());
        }
        let fg = CellPaint::from_fills(layout.vector_fills(context.flatten, color, placeholder || (state.foreground_set && !selected))?)
            .clipped(VectorClipRect::from_rect(activation.cell_area).map_err(source)?);
        result.clipped_fills.extend(fg.clipped_fills);
        Ok(result)
    }

    fn start_editing(&self, renderer: &CellRenderer, _context: &CellRenderContext, activation: &CellActivation) -> Result<Option<CellEditable>, ToolkitError> {
        let state = self.state.borrow().clone();
        if !state.editable { return Ok(None); }
        let entry = Entry::new(state.text.as_deref().unwrap_or("")).map_err(source)?;
        entry.set_has_frame(false);
        entry.set_alignment(renderer.get_alignment().0);
        entry.set_width_chars(DEFAULT_CELL_EDIT_WIDTH);
        entry.editable().select_region_signed(0, -1);
        entry.widget().set_visible(true).map_err(source)?;
        let editor = CellEditable::new(entry, &activation.path);
        connect_cell_text_completion(&editor, renderer);
        Ok(Some(editor))
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        let s = self.state.borrow();
        if name == "font-desc" {
            return Ok(Some(CellValue::FontDescription(Some(s.rich_style.font_description_value()))));
        }
        if name == "font" {
            return Ok(Some(CellValue::String(Some(s.rich_style.font_description_value().to_description_string()))));
        }
        if cell_rich_property(name).is_some() {
            return Ok(Some(cell_rich_result(s.rich_style.get_property(name).map_err(source)?)));
        }
        Ok(match name {
            "text" => Some(CellValue::String(s.text.clone())),
            "attributes" => Some(CellValue::TextRuns(s.attributes.clone())),
            "placeholder-text" => Some(CellValue::String(s.placeholder_text.clone())),
            "editable" => Some(CellValue::Bool(s.editable)),
            "editable-set" => Some(CellValue::Bool(s.editable_set)),
            "foreground-rgba" => Some(CellValue::Rgba(Some(s.foreground))),
            "foreground-gdk" => Some(CellValue::Color(Some(rgba_color(s.foreground)))),
            "foreground-set" => Some(CellValue::Bool(s.foreground_set)),
            "background-rgba" => Some(CellValue::Rgba(Some(s.background))),
            "background-gdk" => Some(CellValue::Color(Some(rgba_color(s.background)))),
            "background-set" => Some(CellValue::Bool(s.background_set)),
            "size" => Some(CellValue::I32((s.font_size_points.unwrap_or(0.0) * PANGO_SCALE) as i32)),
            "size-points" => Some(CellValue::F64(s.font_size_points.unwrap_or(0.0))),
            "size-set" => Some(CellValue::Bool(s.rich_style.is_set(TextAttributeKey::Size))),
            "scale" => Some(CellValue::F64(s.scale)),
            "scale-set" => Some(CellValue::Bool(s.scale_set)),
            "rise" => Some(CellValue::I32(s.rise)),
            "rise-set" => Some(CellValue::Bool(s.rise_set)),
            "alignment" => Some(CellValue::I32(match s.alignment { TextLineAlignment::Start => 0, TextLineAlignment::Center => 1, TextLineAlignment::End => 2 })),
            "align-set" => Some(CellValue::Bool(s.align_set)),
            "ellipsize" => Some(CellValue::I32(match s.ellipsize { TextEllipsizeMode::None => 0, TextEllipsizeMode::Start => 1, TextEllipsizeMode::Middle => 2, TextEllipsizeMode::End => 3 })),
            "ellipsize-set" => Some(CellValue::Bool(s.ellipsize_set)),
            "width-chars" => Some(CellValue::I32(s.width_chars)),
            "max-width-chars" => Some(CellValue::I32(s.max_width_chars)),
            "wrap-width" => Some(CellValue::I32(s.wrap_width)),
            "wrap-mode" => Some(CellValue::I32(match s.wrap_mode { TextWrapMode::Word => 0, TextWrapMode::WordCharacter => 2, _ => 1 })),
            "single-paragraph-mode" => Some(CellValue::Bool(s.single_paragraph_mode)),
            _ => None,
        })
    }

    fn set_property(&self, renderer: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        let mut next = self.state.borrow().clone();
        let mut props = Vec::new();
        if let Some((key, prop, flag)) = cell_rich_property(name) {
            let mut val = cell_rich_value(name, value)?;
            if name == "language" {
                if let TextTagValue::Text(Some(lang)) = &mut val {
                    *lang = cell_language_tag(lang);
                }
            }
            next.rich_style.set_property(name, val).map_err(source)?;
            if name.ends_with("-set") && matches!(key, TextAttributeKey::Family | TextAttributeKey::Style | TextAttributeKey::Variant | TextAttributeKey::Weight | TextAttributeKey::Stretch) {
                let enabled = next.rich_style.is_set(key);
                let font = next.rich_style.values.font.get_or_insert_with(Default::default);
                if !enabled {
                    let def = TextFontDescription::default();
                    match key {
                        TextAttributeKey::Family => font.family = def.family,
                        TextAttributeKey::Style => font.style = def.style,
                        TextAttributeKey::Variant => font.variant = def.variant,
                        TextAttributeKey::Weight => font.weight = def.weight,
                        TextAttributeKey::Stretch => font.stretch = def.stretch,
                        _ => {}
                    }
                } else if key == TextAttributeKey::Family && font.family.is_none() {
                    font.family = Some("sans".to_owned());
                }
            }
            props.push(if name.ends_with("-set") { flag } else { prop });
            if !name.ends_with("-set") { props.push(flag); }
            self.state.replace(next);
            return Ok(Some(props));
        }
        if matches!(name, "font" | "font-desc") {
            let desc = match (name, value) {
                ("font", CellValue::String(v)) => v.as_deref().map(TextFontDescriptionValue::from_string).transpose().map_err(source)?,
                ("font-desc", CellValue::FontDescription(v)) | ("font-desc", CellValue::TextStyle(TextTagValue::FontDescription(v))) => v,
                ("font-desc", CellValue::TextStyle(TextTagValue::Font(v))) => v.map(TextFontDescriptionValue::from_description).transpose().map_err(source)?,
                _ => return Err(invalid_value()),
            };
            next.rich_style.set_font_description_value(desc.as_ref()).map_err(source)?;
            next.font_size_points = next.rich_style.values.font.as_ref().map(|f| f64::from(f.size) / PANGO_SCALE);
            let recalc = next.fixed_height_rows.is_some();
            self.state.replace(next);
            if recalc { self.fixed_height_source.replace(None); }
            return Ok(Some(vec!["font-desc", "font"]));
        }
        match (name, value) {
            ("text", CellValue::String(v)) => {
                next.text = v;
                if next.markup_set { next.attributes = None; next.markup_set = false; }
                props.push("text");
            }
            ("markup", CellValue::String(v)) => {
                let markup = v.as_deref().map(crate::text_markup::TextMarkup::parse).transpose().map_err(source)?;
                next.text = markup.as_ref().map(|m| m.text().to_owned());
                next.attributes = markup.as_ref().map(|m| Rc::new(m.runs().to_vec()));
                next.markup_set = true;
                props.push("text");
            }
            ("attributes", CellValue::TextRuns(v)) => {
                if v.as_ref().is_some_and(|runs| runs.iter().any(|r| r.bytes.start > r.bytes.end)) {
                    return Err(invalid_value());
                }
                next.attributes = v;
                props.push("attributes");
            }
            ("placeholder-text", CellValue::String(v)) => { next.placeholder_text = v; props.push("placeholder-text"); }
            ("editable", CellValue::Bool(v)) => { next.editable = v; next.editable_set = true; props.extend(["editable", "editable-set"]); }
            ("editable-set", CellValue::Bool(v)) => { next.editable_set = v; props.push("editable-set"); }
            (n @ ("foreground" | "foreground-rgba" | "foreground-gdk" | "background" | "background-rgba" | "background-gdk"), val) => {
                let color = match val {
                    CellValue::String(v) if !n.contains('-') => v.map(|s| GdkRgba::parse(&s)).transpose().map_err(source)?,
                    CellValue::Rgba(v) if n.ends_with("-rgba") => { if let Some(c) = v { c.to_profiled(RgbProfile::Srgb).map_err(source)?; } v }
                    CellValue::Color(v) if n.ends_with("-gdk") => v.map(color_rgba),
                    _ => return Err(invalid_value()),
                };
                let fg = n.starts_with("foreground");
                let (rgba, set) = if fg { (&mut next.foreground, &mut next.foreground_set) } else { (&mut next.background, &mut next.background_set) };
                *set = color.is_some();
                if let Some(c) = color { *rgba = c; }
                props.extend(if fg { ["foreground-rgba", "foreground-set"] } else { ["background-rgba", "background-set"] });
            }
            ("foreground-set", CellValue::Bool(v)) => { next.foreground_set = v; props.push("foreground-set"); }
            ("background-set", CellValue::Bool(v)) => { next.background_set = v; props.push("background-set"); }
            ("size-points", CellValue::F64(v)) if v.is_finite() && v >= 0.0 && v * PANGO_SCALE <= f64::from(i32::MAX) => {
                set_cell_font_size(&mut next, (v * PANGO_SCALE) as i32)?;
                props.extend(["size-points", "size-set"]);
            }
            ("size", CellValue::I32(v)) if v >= 0 => {
                set_cell_font_size(&mut next, v)?;
                props.extend(["size", "size-set"]);
            }
            ("size-set", CellValue::Bool(v)) => {
                if v && next.font_size_points.unwrap_or(0.0) <= 0.0 {
                    set_cell_font_size(&mut next, 10 * crate::text_attributes::TEXT_FONT_SCALE)?;
                }
                let font = next.rich_style.values.font.get_or_insert_with(Default::default);
                font.absolute_size = false;
                if !v { next.font_size_points = None; font.size = 0; }
                next.rich_style.set_enabled(TextAttributeKey::Size, v);
                props.push("size-set");
            }
            ("scale", CellValue::F64(v)) if v.is_finite() && v >= 0.0 => { next.scale = v; next.scale_set = true; props.extend(["scale", "scale-set"]); }
            ("scale-set", CellValue::Bool(v)) => { next.scale_set = v; props.push("scale-set"); }
            ("rise", CellValue::I32(v)) => { next.rise = v; next.rise_set = true; props.extend(["rise", "rise-set"]); }
            ("rise-set", CellValue::Bool(v)) => { next.rise_set = v; props.push("rise-set"); }
            ("alignment", CellValue::I32(v @ 0..=2)) => {
                next.alignment = match v { 1 => TextLineAlignment::Center, 2 => TextLineAlignment::End, _ => TextLineAlignment::Start };
                next.align_set = true;
                props.extend(["alignment", "align-set"]);
            }
            ("align-set", CellValue::Bool(v)) => { next.align_set = v; props.push("align-set"); }
            ("ellipsize", CellValue::I32(v @ 0..=3)) => {
                next.ellipsize = match v { 1 => TextEllipsizeMode::Start, 2 => TextEllipsizeMode::Middle, 3 => TextEllipsizeMode::End, _ => TextEllipsizeMode::None };
                next.ellipsize_set = true;
                props.push("ellipsize-set");
            }
            ("ellipsize-set", CellValue::Bool(v)) => { next.ellipsize_set = v; props.push("ellipsize-set"); }
            ("width-chars", CellValue::I32(v)) if v >= -1 => props.extend(update(&mut next.width_chars, v, "width-chars")),
            ("max-width-chars", CellValue::I32(v)) if v >= -1 => props.extend(update(&mut next.max_width_chars, v, "max-width-chars")),
            ("wrap-width", CellValue::I32(v)) if v >= -1 => props.extend(update(&mut next.wrap_width, v, "wrap-width")),
            ("wrap-mode", CellValue::I32(v @ 0..=2)) => {
                let mode = match v { 0 => TextWrapMode::Word, 2 => TextWrapMode::WordCharacter, _ => TextWrapMode::Character };
                props.extend(update(&mut next.wrap_mode, mode, "wrap-mode"));
            }
            ("single-paragraph-mode", CellValue::Bool(v)) => props.extend(update(&mut next.single_paragraph_mode, v, "single-paragraph-mode")),
            ("attributes" | "markup" | "font" | "font-desc" | "family" | "family-set" | "language" | "language-set"
             | "stretch" | "stretch-set" | "style" | "style-set" | "variant" | "variant-set" | "weight" | "weight-set"
             | "strikethrough" | "strikethrough-set" | "underline" | "underline-set", _) => {
                return Err(unsupported("Pango font/attribute/decorated text property"));
            }
            _ => return Ok(None),
        }
        let editable = (name == "editable").then_some(next.editable);
        *self.state.borrow_mut() = next;
        if let Some(ed) = editable {
            renderer.set_property("mode", CellValue::Mode(if ed { CellRendererMode::Editable } else { CellRendererMode::Inert }))?;
        }
        Ok(Some(props))
    }
}

fn set_cell_font_size(state: &mut CellTextSnapshot, size: i32) -> Result<(), ToolkitError> {
    state.font_size_points = Some(f64::from(size) / PANGO_SCALE);
    state.rich_style.set_property("size", TextTagValue::I32(size)).map_err(source)?;
    if let Some(font) = state.rich_style.values.font.as_mut() {
        font.absolute_size = false;
    }
    Ok(())
}

fn cell_rich_property(name: &str) -> Option<(TextAttributeKey, &'static str, &'static str)> {
    Some(match name {
        "family" | "family-set" => (TextAttributeKey::Family, "family", "family-set"),
        "style" | "style-set" => (TextAttributeKey::Style, "style", "style-set"),
        "variant" | "variant-set" => (TextAttributeKey::Variant, "variant", "variant-set"),
        "weight" | "weight-set" => (TextAttributeKey::Weight, "weight", "weight-set"),
        "stretch" | "stretch-set" => (TextAttributeKey::Stretch, "stretch", "stretch-set"),
        "language" | "language-set" => (TextAttributeKey::Language, "language", "language-set"),
        "underline" | "underline-set" => (TextAttributeKey::Underline, "underline", "underline-set"),
        "strikethrough" | "strikethrough-set" => (TextAttributeKey::Strikethrough, "strikethrough", "strikethrough-set"),
        _ => return None,
    })
}

fn cell_language_tag(value: &str) -> String {
    value
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'@'))
        .map(|b| if matches!(b, b'_' | b'@') { '-' } else { char::from(b.to_ascii_lowercase()) })
        .collect()
}

fn cell_rich_result(value: TextTagValue) -> CellValue {
    match value {
        TextTagValue::Bool(v) => CellValue::Bool(v),
        TextTagValue::I32(v) => CellValue::I32(v),
        TextTagValue::F64(v) => CellValue::F64(v),
        TextTagValue::Text(v) => CellValue::String(v),
        other => CellValue::TextStyle(other),
    }
}

fn cell_rich_value(name: &str, value: CellValue) -> Result<TextTagValue, ToolkitError> {
    match (name, value) {
        ("style", CellValue::I32(v @ 0..=2)) => Ok(TextTagValue::Style(match v {
            1 => TextFontStyle::Oblique, 2 => TextFontStyle::Italic, _ => TextFontStyle::Normal,
        })),
        ("variant", CellValue::I32(v @ 0..=6)) => Ok(TextTagValue::Variant(match v {
            1 => TextFontVariant::SmallCaps, 2 => TextFontVariant::AllSmallCaps, 3 => TextFontVariant::PetiteCaps,
            4 => TextFontVariant::AllPetiteCaps, 5 => TextFontVariant::Unicase, 6 => TextFontVariant::TitleCaps, _ => TextFontVariant::Normal,
        })),
        ("stretch", CellValue::I32(v @ 0..=8)) => Ok(TextTagValue::Stretch(match v {
            0 => TextFontStretch::UltraCondensed, 1 => TextFontStretch::ExtraCondensed, 2 => TextFontStretch::Condensed,
            3 => TextFontStretch::SemiCondensed, 5 => TextFontStretch::SemiExpanded, 6 => TextFontStretch::Expanded,
            7 => TextFontStretch::ExtraExpanded, 8 => TextFontStretch::UltraExpanded, _ => TextFontStretch::Normal,
        })),
        ("underline", CellValue::I32(v @ 0..=7)) => Ok(TextTagValue::Underline(match v {
            1 => TextUnderline::Single, 2 => TextUnderline::Double, 3 => TextUnderline::Low, 4 => TextUnderline::Error,
            5 => TextUnderline::SingleLine, 6 => TextUnderline::DoubleLine, 7 => TextUnderline::ErrorLine, _ => TextUnderline::None,
        })),
        (_, CellValue::TextStyle(v)) => Ok(v),
        (_, CellValue::Bool(v)) => Ok(TextTagValue::Bool(v)),
        (_, CellValue::I32(v)) => Ok(TextTagValue::I32(v)),
        (_, CellValue::String(v)) => Ok(TextTagValue::Text(v)),
        _ => Err(invalid_value()),
    }
}

// --- CellLayout ---

#[derive(Clone)]
pub struct CellPacking {
    pub renderer: CellRenderer,
    pub expand: bool,
    pub pack_end: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CellAttribute {
    pub property: String,
    pub column: usize,
}

pub type CellDataFunc = Rc<dyn Fn(&CellLayout, &CellRenderer, &ColumnModel, &ColumnIter)>;

#[derive(Clone)]
struct LayoutEntry {
    packing: CellPacking,
    attributes: Vec<CellAttribute>,
    data: Option<CellDataFunc>,
}

struct LayoutState {
    area: Option<crate::cell_area::WeakCellArea>,
    revision: u64,
    entries: Vec<LayoutEntry>,
}

#[derive(Clone)]
pub struct CellLayout {
    state: Rc<RefCell<LayoutState>>,
}

impl Default for CellLayout {
    fn default() -> Self { Self::new() }
}

impl CellLayout {
    pub fn new() -> Self {
        Self { state: Rc::new(RefCell::new(LayoutState { area: None, revision: 0, entries: Vec::new() })) }
    }

    pub(crate) fn shares_layout_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.state, &other.state) }

    pub fn get_area(&self) -> Option<crate::cell_area::CellArea> {
        self.state.borrow().area.as_ref().and_then(crate::cell_area::WeakCellArea::upgrade)
    }

    pub(crate) fn bind_area(&self, area: crate::cell_area::WeakCellArea) -> Result<(), ToolkitError> {
        if self.get_area().is_some() { return Err(invalid_value()); }
        self.state.borrow_mut().area = Some(area);
        Ok(())
    }

    pub(crate) fn remove_renderer(&self, renderer: &CellRenderer) -> Result<(), ToolkitError> {
        let retired = {
            let mut s = self.state.borrow_mut();
            let idx = s.entries.iter().position(|e| e.packing.renderer.id() == renderer.id()).ok_or_else(invalid_value)?;
            s.revision = s.revision.wrapping_add(1);
            s.entries.remove(idx)
        };
        drop(retired);
        self.area_layout_changed()
    }

    fn area_layout_changed(&self) -> Result<(), ToolkitError> {
        if let Some(area) = self.get_area() { area.layout_changed().map_err(source)?; }
        Ok(())
    }

    pub fn get_cells(&self) -> Vec<CellRenderer> {
        self.state.borrow().entries.iter().map(|e| e.packing.renderer.clone()).collect()
    }

    pub fn pack_start(&self, renderer: &CellRenderer, expand: bool) -> Result<(), ToolkitError> { self.pack(renderer, expand, false) }
    pub fn pack_end(&self, renderer: &CellRenderer, expand: bool) -> Result<(), ToolkitError> { self.pack(renderer, expand, true) }

    fn pack(&self, renderer: &CellRenderer, expand: bool, pack_end: bool) -> Result<(), ToolkitError> {
        {
            let mut s = self.state.borrow_mut();
            if s.entries.iter().any(|e| e.packing.renderer.id() == renderer.id()) {
                return Err(invalid_value());
            }
            s.revision = s.revision.wrapping_add(1);
            s.entries.push(LayoutEntry {
                packing: CellPacking { renderer: renderer.clone(), expand, pack_end },
                attributes: Vec::new(),
                data: None,
            });
        }
        self.area_layout_changed()
    }

    pub fn clear(&self) -> Result<(), ToolkitError> {
        let prev = {
            let mut s = self.state.borrow_mut();
            if s.entries.is_empty() { return Ok(()); }
            s.revision = s.revision.wrapping_add(1);
            std::mem::take(&mut s.entries)
        };
        drop(prev);
        self.area_layout_changed()
    }

    pub fn reorder(&self, renderer: &CellRenderer, position: usize) -> Result<(), ToolkitError> {
        {
            let mut s = self.state.borrow_mut();
            let old = s.entries.iter().position(|e| e.packing.renderer.id() == renderer.id()).ok_or_else(invalid_value)?;
            let pos = position.min(s.entries.len() - 1);
            if pos == old { return Ok(()); }
            s.revision = s.revision.wrapping_add(1);
            let entry = s.entries.remove(old);
            s.entries.insert(pos, entry);
        }
        self.area_layout_changed()
    }

    pub fn add_attribute(&self, renderer: &CellRenderer, property: &str, column: usize) -> Result<(), ToolkitError> {
        validate_attribute(renderer, property)?;
        self.edit_entry(renderer, |e| e.attributes.push(CellAttribute { property: property.to_owned(), column }))
    }

    pub fn clear_attributes(&self, renderer: &CellRenderer) -> Result<(), ToolkitError> {
        self.edit_entry(renderer, |e| e.attributes.clear())
    }

    pub fn set_attributes(&self, renderer: &CellRenderer, attributes: &[CellAttribute]) -> Result<(), ToolkitError> {
        for a in attributes { validate_attribute(renderer, &a.property)?; }
        self.edit_entry(renderer, |e| e.attributes = attributes.to_vec())
    }

    pub fn set_cell_data_func(&self, renderer: &CellRenderer, callback: Option<CellDataFunc>) -> Result<(), ToolkitError> {
        let mut prev = None;
        self.edit_entry(renderer, |e| prev = std::mem::replace(&mut e.data, callback))?;
        drop(prev);
        Ok(())
    }

    pub fn revision(&self) -> u64 { self.state.borrow().revision }
    pub fn entries(&self) -> Vec<CellPacking> { self.state.borrow().entries.iter().map(|e| e.packing.clone()).collect() }

    pub fn attributes(&self, renderer: &CellRenderer) -> Result<Vec<CellAttribute>, ToolkitError> {
        Ok(self.state.borrow().entries.iter().find(|e| e.packing.renderer.id() == renderer.id()).ok_or_else(invalid_value)?.attributes.clone())
    }

    fn edit_entry(&self, renderer: &CellRenderer, edit: impl FnOnce(&mut LayoutEntry)) -> Result<(), ToolkitError> {
        let mut s = self.state.borrow_mut();
        let entry = s.entries.iter_mut().find(|e| e.packing.renderer.id() == renderer.id()).ok_or_else(invalid_value)?;
        edit(entry);
        s.revision = s.revision.wrapping_add(1);
        Ok(())
    }

    pub fn apply_attributes(&self, model: &ColumnModel, iter: &ColumnIter, is_expander: bool, is_expanded: bool) -> Result<(), ToolkitError> {
        let entries = self.state.borrow().entries.clone();
        let mut rows = Vec::with_capacity(entries.len());
        for entry in &entries {
            let mut row = Vec::with_capacity(entry.attributes.len());
            for attr in &entry.attributes {
                let raw = model.get_value(iter, attr.column).map_err(source)?;
                row.push((attr.property.as_str(), column_value(raw.clone())?, raw));
            }
            rows.push(row);
        }
        for (entry, row) in entries.iter().zip(rows) {
            let renderer = &entry.packing.renderer;
            let _frozen = renderer.freeze_notifications();
            renderer.set_property("is-expander", CellValue::Bool(is_expander))?;
            renderer.set_property("is-expanded", CellValue::Bool(is_expanded))?;
            for (prop, value, raw) in row {
                let value = match (&value, renderer.get_property(prop)) {
                    (CellValue::String(_), _) => value,
                    (_, Ok(CellValue::String(_))) => model.transform_to_string(&raw).map_or(value, CellValue::String),
                    _ => value,
                };
                let value = renderer.model_property_value(prop, &value)?;
                renderer.set_property(prop, value)?;
            }
            if let Some(cb) = &entry.data {
                cb(self, renderer, model, iter);
            }
        }
        Ok(())
    }
}

fn validate_attribute(renderer: &CellRenderer, property: &str) -> Result<(), ToolkitError> {
    if property.is_empty() || property == "editing" { return Err(invalid_value()); }
    if matches!(property, "cell-background" | "foreground" | "background" | "markup") { return Ok(()); }
    renderer.get_property(property)?;
    Ok(())
}

fn column_value(value: ColumnValue) -> Result<CellValue, ToolkitError> {
    use std::any::TypeId;
    Ok(match value {
        ColumnValue::Bool(v) => CellValue::Bool(v),
        ColumnValue::I32(v) => CellValue::I32(v),
        ColumnValue::U32(v) => CellValue::U32(v),
        ColumnValue::I8(v) => CellValue::I32(i32::from(v)),
        ColumnValue::U8(v) => CellValue::U32(u32::from(v)),
        ColumnValue::F32(v) => CellValue::F32(v),
        ColumnValue::F64(v) => CellValue::F64(v),
        ColumnValue::String(v) => CellValue::String(v),
        ColumnValue::Enumeration { value, .. } => CellValue::I32(value),
        ColumnValue::Boxed { value: Some(v), .. } => {
            if let Some(c) = v.downcast_ref::<GdkRgba>() { CellValue::Rgba(Some(*c)) }
            else if let Some(c) = v.downcast_ref::<GdkColor>() { CellValue::Color(Some(*c)) }
            else if let Some(f) = v.downcast_ref::<TextFontDescriptionValue>() { CellValue::FontDescription(Some(f.clone())) }
            else if let Some(f) = v.downcast_ref::<TextFontDescription>() { CellValue::TextStyle(TextTagValue::Font(Some(f.clone()))) }
            else if let Some(cv) = v.downcast_ref::<CellValue>() { cv.clone() }
            else if let Some(p) = v.downcast_ref::<Arc<crate::image::ImagePixels>>() { CellValue::Resource(CellResource::Pixels(Some(p.clone()))) }
            else { return Err(unsupported("boxed cell model attribute")); }
        }
        ColumnValue::Object { type_, value } if type_ == Some(TypeId::of::<Arc<crate::image::ImageGicon>>())
            || value.as_ref().is_some_and(|v| v.downcast_ref::<Arc<crate::image::ImageGicon>>().is_some()) =>
        {
            let icon = value.as_ref().map(|v| v.downcast_ref::<Arc<crate::image::ImageGicon>>().cloned().ok_or_else(|| unsupported("non-icon object cell attribute"))).transpose()?;
            CellValue::Resource(CellResource::Gicon(icon))
        }
        ColumnValue::Object { value, .. } => {
            let pixels = value.as_ref().map(|v| v.downcast_ref::<Arc<crate::image::ImagePixels>>().cloned().ok_or_else(|| unsupported("non-pixel object cell attribute"))).transpose()?;
            CellValue::Resource(CellResource::Pixels(pixels))
        }
        ColumnValue::Boxed { type_, value: None } if type_ == TypeId::of::<TextFontDescriptionValue>() => CellValue::FontDescription(None),
        ColumnValue::Boxed { type_, value: None } if type_ == TypeId::of::<TextFontDescription>() => CellValue::TextStyle(TextTagValue::Font(None)),
        ColumnValue::Boxed { type_, value: None } if type_ == TypeId::of::<Arc<crate::image::ImagePixels>>() => CellValue::Resource(CellResource::Pixels(None)),
        _ => return Err(unsupported("cell model value conversion")),
    })
}

// --- CellRendererProgress ---

#[derive(Clone, Debug, PartialEq)]
struct CellProgressState {
    value: i32,
    pulse: i32,
    text: Option<String>,
    label: Option<String>,
    text_xalign: f32,
    text_yalign: f32,
    inverted: bool,
    orientation: crate::box_layout::BoxOrientation,
}

struct ProgressClass(RefCell<CellProgressState>);

cell_wrapper!(CellRendererProgress, ProgressClass);

impl CellRendererProgress {
    pub fn new() -> Self {
        let class = Rc::new(ProgressClass(RefCell::new(CellProgressState {
            value: 0, pulse: -1, text: None, label: None,
            text_xalign: DEFAULT_CELL_ALIGNMENT, text_yalign: DEFAULT_CELL_ALIGNMENT,
            inverted: false, orientation: crate::box_layout::BoxOrientation::Horizontal,
        })));
        Self { renderer: CellRenderer::new(class.clone()), class }
    }
}

fn cell_plain_text(text: &str, xalign: f32, yalign: f32) -> Result<CellRendererText, ToolkitError> {
    let tc = CellRendererText::new();
    tc.set_text(Some(text))?;
    tc.renderer.set_padding(0, 0)?;
    tc.renderer.set_alignment(xalign, yalign)?;
    Ok(tc)
}

impl CellRendererClass for ProgressClass {
    fn get_size(&self, renderer: &CellRenderer, context: &CellRenderContext) -> Result<CellDimensions, ToolkitError> {
        let s = self.0.borrow().clone();
        let cur = cell_plain_text(s.label.as_deref().unwrap_or(""), s.text_xalign, s.text_yalign)?;
        let max_l = cell_plain_text(&format!("{CELL_PERCENT_MAX}\u{200a}%"), s.text_xalign, s.text_yalign)?;
        let w = cur.class.get_preferred_width(&cur.renderer, context)?.natural.max(max_l.class.get_preferred_width(&max_l.renderer, context)?.natural);
        let h = cur.class.get_preferred_height(&cur.renderer, context)?.natural.max(max_l.class.get_preferred_height(&max_l.renderer, context)?.natural);
        let (xpad, ypad) = renderer.get_padding();
        Ok(CellDimensions {
            width: w.checked_add(u32::from(xpad) * 2).ok_or_else(invalid_metrics)?,
            height: h.checked_add(u32::from(ypad) * 2).ok_or_else(invalid_metrics)?,
        })
    }

    fn render(&self, renderer: &CellRenderer, context: &CellRenderContext, activation: &CellActivation) -> Result<CellPaint, ToolkitError> {
        let s = self.0.borrow().clone();
        let area = cell_content_bounds(renderer, activation.cell_area)?;
        if area.is_empty() { return Ok(CellPaint::default()); }
        let sensitive = !context.state.contains(WidgetPathState::INSENSITIVE);
        let normal = if sensitive { context.style.normal } else { context.style.disabled };
        let active = if sensitive { context.style.active } else { context.style.active_disabled };
        let mut paint = CellPaint::from_fills(vec![rectangle_fill(area, normal.background, context.flatten)?]);
        let horiz = s.orientation == crate::box_layout::BoxOrientation::Horizontal;
        let full = i64::from(if horiz { area.width() } else { area.height() });
        let rev = if horiz { s.inverted ^ (context.direction == WidgetLayoutDirection::RightToLeft) } else { s.inverted };
        let size = match s.pulse {
            -1 => full * i64::from(s.value) / i64::from(CELL_PERCENT_MAX),
            0 => 0,
            i32::MAX => full,
            _ => (full / 5).max(2),
        };
        let pos = if s.pulse <= 0 || s.pulse == i32::MAX {
            if rev { full - size } else { 0 }
        } else {
            let o = (i64::from(s.pulse) + if rev { 12 } else { 0 }) % 24;
            full * if o > 12 { 24 - o } else { o } / 15
        };
        let bar = if horiz {
            PixelRect::new(area.x().checked_add(pos).ok_or_else(invalid_metrics)?, area.y(), size as u32, area.height())
        } else {
            PixelRect::new(area.x(), area.y().checked_add(pos).ok_or_else(invalid_metrics)?, area.width(), size as u32)
        }.map_err(source)?;
        if !bar.is_empty() {
            paint.clipped_fills.push(rectangle_fill(bar, active.background, context.flatten)?.with_clip(VectorClipRect::from_rect(area).map_err(source)?).into());
        }
        if let Some(label) = s.label.as_deref() {
            let tc = cell_plain_text(label, s.text_xalign, s.text_yalign)?;
            let req = CellActivation { event: activation.event.clone(), path: activation.path.clone(), background_area: area, cell_area: area, flags: activation.flags };
            let with_text_color = |color: ProfiledColor| {
                let mut c = context.clone();
                c.style.normal.text = color; c.style.disabled.text = color; c.style.active.text = color; c.style.active_disabled.text = color;
                c
            };
            let text = tc.class.render(&tc.renderer, &with_text_color(normal.text), &req)?;
            if let Some(bc) = bar.intersection(area) {
                let parts = if horiz {
                    [PixelRect::new(area.x(), area.y(), (bc.x() - area.x()) as u32, area.height()),
                     PixelRect::new(bc.right(), area.y(), (area.right() - bc.right()) as u32, area.height())]
                } else {
                    [PixelRect::new(area.x(), area.y(), area.width(), (bc.y() - area.y()) as u32),
                     PixelRect::new(area.x(), bc.bottom(), area.width(), (area.bottom() - bc.bottom()) as u32)]
                };
                for clip in parts {
                    let clip = clip.map_err(source)?;
                    if !clip.is_empty() {
                        paint.clipped_fills.extend(text.clone().clipped(VectorClipRect::from_rect(clip).map_err(source)?).clipped_fills);
                    }
                }
                let active_text = tc.class.render(&tc.renderer, &with_text_color(active.text), &req)?;
                paint.clipped_fills.extend(active_text.clipped(VectorClipRect::from_rect(bc).map_err(source)?).clipped_fills);
            } else {
                paint.clipped_fills.extend(text.clipped_fills);
            }
        }
        Ok(paint.clipped(VectorClipRect::from_rect(area).map_err(source)?))
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        let s = self.0.borrow();
        Ok(match name {
            "value" => Some(CellValue::I32(s.value)),
            "pulse" => Some(CellValue::I32(s.pulse)),
            "text" => Some(CellValue::String(s.text.clone())),
            "text-xalign" => Some(CellValue::F32(s.text_xalign)),
            "text-yalign" => Some(CellValue::F32(s.text_yalign)),
            "inverted" => Some(CellValue::Bool(s.inverted)),
            "orientation" => Some(CellValue::I32(if s.orientation == crate::box_layout::BoxOrientation::Horizontal { 0 } else { 1 })),
            _ => None,
        })
    }

    fn set_property(&self, _renderer: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        let s = &mut *self.0.borrow_mut();
        let props = match (name, value) {
            ("value", CellValue::I32(v)) if (0..=CELL_PERCENT_MAX).contains(&v) => update(&mut s.value, v, "value"),
            ("pulse", CellValue::I32(v)) if v >= -1 => update(&mut s.pulse, v, "pulse"),
            ("text", CellValue::String(v)) => { s.text = v; vec!["text"] }
            ("text-xalign", CellValue::F32(v)) if v.is_finite() && (0.0..=1.0).contains(&v) => { s.text_xalign = v; vec!["text-xalign"] }
            ("text-yalign", CellValue::F32(v)) if v.is_finite() && (0.0..=1.0).contains(&v) => { s.text_yalign = v; vec!["text-yalign"] }
            ("inverted", CellValue::Bool(v)) => update(&mut s.inverted, v, "inverted"),
            ("orientation", CellValue::I32(v @ 0..=1)) => {
                let o = if v == 0 { crate::box_layout::BoxOrientation::Horizontal } else { crate::box_layout::BoxOrientation::Vertical };
                update(&mut s.orientation, o, "orientation")
            }
            ("value" | "pulse" | "text" | "text-xalign" | "text-yalign" | "inverted" | "orientation", _) => return Err(invalid_value()),
            _ => return Ok(None),
        };
        s.label = s.text.clone().or_else(|| (s.pulse < 0).then(|| format!("{}\u{200a}%", s.value)));
        Ok(Some(props))
    }
}

// --- CellRendererSpinner ---

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CellSpinnerState {
    active: bool,
    pulse: u32,
    size: crate::icon_set::IconSize,
}

struct SpinnerCellClass {
    state: Cell<CellSpinnerState>,
    sizes: crate::icon_set::IconSizes,
}

cell_wrapper!(CellRendererSpinner, SpinnerCellClass);

impl CellRendererSpinner {
    pub fn new() -> Self {
        let class = Rc::new(SpinnerCellClass {
            state: Cell::new(CellSpinnerState { active: false, pulse: 0, size: crate::icon_set::IconSize::MENU }),
            sizes: crate::icon_set::IconSizes::new(),
        });
        Self { renderer: CellRenderer::new(class.clone()), class }
    }

    pub fn icon_sizes(&self) -> crate::icon_set::IconSizes { self.class.sizes.clone() }
}

impl CellRendererClass for SpinnerCellClass {
    fn get_size(&self, renderer: &CellRenderer, _context: &CellRenderContext) -> Result<CellDimensions, ToolkitError> {
        let (w, h) = self.sizes.lookup(self.state.get().size).ok_or_else(invalid_metrics)?;
        let (xpad, ypad) = renderer.get_padding();
        Ok(CellDimensions { width: w.max(0) as u32 + u32::from(xpad) * 2, height: h.max(0) as u32 + u32::from(ypad) * 2 })
    }

    fn render(&self, renderer: &CellRenderer, context: &CellRenderContext, activation: &CellActivation) -> Result<CellPaint, ToolkitError> {
        let s = self.state.get();
        if !s.active { return Ok(CellPaint::default()); }
        let size = self.get_size(renderer, context)?;
        let (x, y) = offsets(&renderer.snapshot(), context.direction, activation.cell_area, size);
        let (xpad, ypad) = renderer.get_padding();
        let bounds = PixelRect::new(
            cell_offset_origin(activation.cell_area.x(), i64::from(x), xpad)?,
            cell_offset_origin(activation.cell_area.y(), i64::from(y), ypad)?,
            size.width.saturating_sub(u32::from(xpad) * 2),
            size.height.saturating_sub(u32::from(ypad) * 2),
        ).map_err(source)?;
        let spinner = crate::spinner::Spinner::new();
        spinner.widget().set_visible(true).map_err(source)?;
        spinner.start().map_err(source)?;
        let id = spinner.animation_id().ok_or_else(invalid_metrics)?;
        spinner.advance_frame(id, 0).map_err(source)?;
        spinner.advance_frame(id, (u64::from(s.pulse) % CELL_SPINNER_CYCLE_STEPS) * crate::spinner::DEFAULT_SPINNER_PERIOD_NS / CELL_SPINNER_CYCLE_STEPS).map_err(source)?;
        let geom = spinner.allocate(bounds, crate::spinner::SpinnerLayoutMetrics::unstyled()).map_err(source)?;
        let color = if context.state.contains(WidgetPathState::INSENSITIVE) { context.style.disabled.text } else { context.style.normal.text };
        let fills = geom.primitives(context.flatten).map_err(source)?.into_iter().map(|p| {
            Ok(VectorFill {
                path: p.path,
                color: ProfiledColor::new(color.channels(), color.alpha() * p.opacity, color.profile()).map_err(source)?,
                rule: PathFillRule::NonZero,
            })
        }).collect::<Result<Vec<_>, ToolkitError>>()?;
        Ok(CellPaint::from_fills(fills))
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        let s = self.state.get();
        Ok(match name {
            "active" => Some(CellValue::Bool(s.active)),
            "pulse" => Some(CellValue::U32(s.pulse)),
            "size" => Some(CellValue::I32(s.size.0)),
            _ => None,
        })
    }

    fn set_property(&self, _renderer: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        let mut s = self.state.get();
        let props = match (name, value) {
            ("active", CellValue::Bool(v)) => update(&mut s.active, v, "active"),
            ("pulse", CellValue::U32(v)) => update(&mut s.pulse, v, "pulse"),
            ("size", CellValue::I32(v)) if v >= 0 => update(&mut s.size, crate::icon_set::IconSize(v), "size"),
            ("active" | "pulse" | "size", _) => return Err(invalid_value()),
            _ => return Ok(None),
        };
        self.state.set(s);
        Ok(Some(props))
    }
}

// --- Shared text-subclass delegation ---

macro_rules! text_cell_delegates {
    () => {
        fn get_preferred_width(&self, r: &CellRenderer, c: &CellRenderContext) -> Result<CellRequisition, ToolkitError> { self.text.class.get_preferred_width(r, c) }
        fn get_preferred_height(&self, r: &CellRenderer, c: &CellRenderContext) -> Result<CellRequisition, ToolkitError> { self.text.class.get_preferred_height(r, c) }
        fn get_preferred_height_for_width(&self, r: &CellRenderer, c: &CellRenderContext, w: u32) -> Result<CellRequisition, ToolkitError> { self.text.class.get_preferred_height_for_width(r, c, w) }
        fn render(&self, r: &CellRenderer, c: &CellRenderContext, a: &CellActivation) -> Result<CellPaint, ToolkitError> { self.text.class.render(r, c, a) }
        fn edited(&self, r: &CellRenderer, e: CellEdited) { self.text.class.edited(r, e) }
    };
}

fn connect_cell_text_completion(editor: &CellEditable, renderer: &CellRenderer) {
    let weak = Rc::downgrade(&renderer.inner);
    editor.connect_editing_done(move |editor| {
        if editor.editing_canceled() { return; }
        let Some(renderer) = weak.upgrade().map(|inner| CellRenderer { inner }) else { return };
        if editor.spin_button().is_some_and(|spin| spin.update().is_err()) {
            editor.set_editing_canceled(true);
            return;
        }
        if let Ok(text) = editor.entry().get_text() {
            renderer.inner.class.edited(&renderer, CellEdited { path: editor.path().to_owned(), new_text: text });
        }
    });
}

// --- CellRendererAccel ---

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CellAccelMode {
    #[default]
    Gtk,
    Other,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct CellAccelState {
    keyval: u32,
    modifiers: u32,
    keycode: u32,
    mode: CellAccelMode,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CellAccelEdited {
    pub path: String,
    pub keyval: u32,
    pub modifiers: u32,
    pub keycode: u32,
}

struct AccelClass {
    state: Cell<CellAccelState>,
    text: CellRendererText,
    edited: Signal<CellAccelEdited>,
    cleared: Signal<String>,
    weak: Weak<AccelClass>,
    keymap_environment: RefCell<Option<crate::gdk_desktop::GdkNativeDisplayManager>>,
}

cell_wrapper!(CellRendererAccel, AccelClass);

impl CellRendererAccel {
    pub fn new() -> Self {
        let class = Rc::new_cyclic(|weak| AccelClass {
            state: Cell::new(CellAccelState::default()),
            text: CellRendererText::new(),
            edited: Signal::new(),
            cleared: Signal::new(),
            weak: weak.clone(),
            keymap_environment: RefCell::new(None),
        });
        let _ = class.text.set_text(Some("Disabled"));
        let renderer = CellRenderer::new(class.clone());
        apply_text_cell_defaults(&renderer);
        Self { renderer, class }
    }

    pub fn set_keymap_environment(&self, environment: Option<&crate::gdk_desktop::GdkNativeDisplayManager>) {
        self.class.keymap_environment.replace(environment.cloned());
    }

    crate::signal_methods! {
        pub connect connect_accel_edited(&CellAccelEdited) => [class.edited];
        pub connect connect_accel_cleared(&String) => [class.cleared];
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.class.edited.disconnect(handler) || self.class.cleared.disconnect(handler)
    }
}

impl AccelClass {
    fn label(&self, state: CellAccelState) -> Result<String, ToolkitError> {
        if state.keyval == 0 && state.keycode == 0 { return Ok("Disabled".to_owned()); }
        let key = crate::accelerator::AcceleratorKey { keyval: state.keyval, modifiers: state.modifiers };
        if state.mode == CellAccelMode::Gtk {
            return Ok(if crate::accelerator::accelerator_valid(key) {
                crate::accelerator::accelerator_get_label(key)
            } else {
                "Invalid".to_owned()
            });
        }
        let env = self.keymap_environment.borrow().clone();
        let display = env.as_ref().and_then(|e| e.get_default_display()).ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "cell renderer: keymap: no default display")
        })?;
        let keymap = display.get_prepared_keymap().map_err(debug_source)?.ok_or_else(|| unsupported("default keymap has not been prepared"))?;
        Ok(crate::accelerator::accelerator_get_label_with_keycode(key, state.keycode, &keymap))
    }

    fn capture(&self, renderer: &CellRenderer, editor: &CellEditable, key: &crate::event_controller::ControllerKeyEvent) -> bool {
        if editor.inner.completed.get() || editor.inner.removed.get() { return false; }
        if !renderer.is_session(editor) || (CELL_FIRST_MODIFIER_KEY..=CELL_LAST_MODIFIER_KEY).contains(&key.keyval) { return true; }
        let mods = key.state & crate::accelerator::AcceleratorPolicy::default().get_default_mod_mask();
        let cancel = mods == 0 && key.keyval == CELL_KEY_ESCAPE;
        let clear = mods == 0 && key.keyval == CELL_KEY_BACKSPACE;
        if !cancel && !clear && self.state.get().mode == CellAccelMode::Gtk
            && !crate::accelerator::accelerator_valid(crate::accelerator::AcceleratorKey { keyval: key.keyval, modifiers: mods })
        {
            return true;
        }
        let event = CellAccelEdited { path: editor.path().to_owned(), keyval: key.keyval, modifiers: mods, keycode: u32::from(key.keycode) };
        editor.inner.canceled.set(cancel);
        editor.editing_done();
        editor.remove_widget();
        if clear { self.cleared.emit(&event.path); } else if !cancel { self.edited.emit(&event); }
        true
    }
}

impl CellRendererClass for AccelClass {
    text_cell_delegates!();

    fn start_editing(&self, renderer: &CellRenderer, _context: &CellRenderContext, activation: &CellActivation) -> Result<Option<CellEditable>, ToolkitError> {
        if !self.text.snapshot().editable { return Ok(None); }
        let editor = CellEditable::new(Entry::new("New accelerator…").map_err(source)?, &activation.path);
        editor.entry().set_has_frame(false);
        editor.entry().widget().set_visible(true).map_err(source)?;
        let ctrl = crate::event_controller::EventControllerKey::new(&editor.entry().widget()).map_err(source)?;
        ctrl.controller().set_propagation_phase(crate::event_controller::PropagationPhase::Target).map_err(source)?;
        let (weak, ed_w, ren_w) = (self.weak.clone(), Rc::downgrade(&editor.inner), Rc::downgrade(&renderer.inner));
        ctrl.connect_key_pressed(move |event| {
            let (Some(cls), Some(ed), Some(ren)) = (weak.upgrade(), ed_w.upgrade(), ren_w.upgrade()) else { return false };
            cls.capture(&CellRenderer { inner: ren }, &CellEditable { inner: ed }, event)
        });
        Ok(Some(editor))
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        let s = self.state.get();
        Ok(match name {
            "accel-key" => Some(CellValue::U32(s.keyval)),
            "accel-mods" => Some(CellValue::U32(s.modifiers)),
            "keycode" => Some(CellValue::U32(s.keycode)),
            "accel-mode" => Some(CellValue::I32(if s.mode == CellAccelMode::Gtk { 0 } else { 1 })),
            _ => return self.text.class.get_property(name),
        })
    }

    fn set_property(&self, renderer: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        let mut s = self.state.get();
        let prop = match (name, value) {
            ("accel-key", CellValue::U32(v)) if v <= i32::MAX as u32 => { s.keyval = v; "accel-key" }
            ("keycode", CellValue::U32(v)) if v <= i32::MAX as u32 => { s.keycode = v; "keycode" }
            ("accel-mods", CellValue::U32(v)) if v <= i32::MAX as u32 => { s.modifiers = v; "accel-mods" }
            ("accel-mode", CellValue::I32(v @ 0..=1)) => { s.mode = if v == 0 { CellAccelMode::Gtk } else { CellAccelMode::Other }; "accel-mode" }
            ("accel-key" | "keycode" | "accel-mods" | "accel-mode", _) => return Err(invalid_value()),
            (n, v) => return self.text.class.set_property(renderer, n, v),
        };
        if self.state.get() == s { return Ok(Some(Vec::new())); }
        let mut props = vec![prop];
        if prop != "accel-mode" {
            let _ = self.text.class.set_property(renderer, "text", CellValue::String(Some(self.label(s)?)))?;
            props.push("text");
        }
        self.state.set(s);
        Ok(Some(props))
    }
}

// --- CellRendererCombo ---

#[derive(Clone)]
pub struct CellComboChanged {
    pub path: String,
    pub iter: ColumnIter,
}

struct ComboCellClass {
    text: CellRendererText,
    model: RefCell<Option<ColumnModel>>,
    text_column: Cell<i32>,
    has_entry: Cell<bool>,
    changed: Signal<CellComboChanged>,
    weak: Weak<ComboCellClass>,
}

cell_wrapper!(CellRendererCombo, ComboCellClass);

impl CellRendererCombo {
    pub fn new() -> Self {
        let class = Rc::new_cyclic(|weak| ComboCellClass {
            text: CellRendererText::new(),
            model: RefCell::new(None),
            text_column: Cell::new(-1),
            has_entry: Cell::new(true),
            changed: Signal::new(),
            weak: weak.clone(),
        });
        let renderer = CellRenderer::new(class.clone());
        apply_text_cell_defaults(&renderer);
        Self { renderer, class }
    }

    pub fn connect_changed(&self, callback: impl Fn(&CellComboChanged) + 'static) -> HandlerId { self.class.changed.connect(callback) }
    pub fn connect_edited(&self, callback: impl Fn(&CellEdited) + 'static) -> HandlerId { self.class.text.connect_edited(callback) }
    pub fn connect_edited_after(&self, callback: impl Fn(&CellEdited) + 'static) -> HandlerId { self.class.text.connect_edited_after(callback) }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.class.changed.disconnect(id) || self.class.text.disconnect_edited(id) }
}

fn combo_find_text(model: &ColumnModel, column: usize, text: &str) -> Result<Option<ColumnIter>, ToolkitError> {
    let mut pending = Vec::new();
    let mut iter = ColumnIter::invalid();
    let mut more = model.iter_children(&mut iter, None)?;
    loop {
        while more {
            if let ColumnValue::String(Some(val)) = model.get_value(&iter, column)? {
                if val == text { return Ok(Some(iter)); }
            }
            let mut child = ColumnIter::invalid();
            if model.iter_children(&mut child, Some(&iter))? {
                pending.push(iter);
                iter = child;
                continue;
            }
            more = model.iter_next(&mut iter)?;
        }
        let Some(parent) = pending.pop() else { return Ok(None) };
        iter = parent;
        more = model.iter_next(&mut iter)?;
    }
}

impl CellRendererClass for ComboCellClass {
    text_cell_delegates!();

    fn start_editing(&self, renderer: &CellRenderer, _context: &CellRenderContext, activation: &CellActivation) -> Result<Option<CellEditable>, ToolkitError> {
        if !self.text.snapshot().editable { return Ok(None); }
        let Some(model) = self.model.borrow().clone() else { return Ok(None) };
        let col = self.text_column.get();
        if col < 0 { return Ok(None); }
        if model.get_column_type(col as usize).map_err(source)? != crate::column_store::ColumnType::String {
            return Err(invalid_value());
        }
        let combo = if self.has_entry.get() {
            crate::combo_box::ComboBox::new_with_model_and_entry(model.clone())
        } else {
            crate::combo_box::ComboBox::new_with_model(model.clone())
        }.map_err(debug_source)?;
        combo.set_entry_text_column(Some(col as usize)).map_err(debug_source)?;
        let text = self.text.snapshot().text.unwrap_or_default();
        let entry = match combo.entry() { Some(e) => e, None => Entry::new(&text).map_err(source)? };
        entry.set_text(&text).map_err(source)?;
        entry.set_has_frame(false);
        if combo.entry().is_none() {
            if let Some(iter) = combo_find_text(&model, col as usize, &text).map_err(source)? {
                combo.set_active_iter(Some(iter)).map_err(debug_source)?;
            }
        }
        let editor = CellEditable::with_control(entry, crate::widget_object::OwnedWidget::new(combo.clone()), CellEditorControl::Combo(combo.clone()), &activation.path);
        let (weak, ed_w) = (self.weak.clone(), Rc::downgrade(&editor.inner));
        combo.connect_changed(move |combo| {
            let (Some(cls), Some(inner)) = (weak.upgrade(), ed_w.upgrade()) else { return };
            let ed = CellEditable { inner };
            if ed.inner.completed.get() || ed.editing_canceled() { return; }
            let active = combo.get_active_iter();
            if let (None, Some(m), Some(it)) = (combo.entry(), combo.get_model(), active) {
                if let Ok(ColumnValue::String(t)) = m.get_value(&it, col as usize) {
                    let _ = ed.entry().set_text(t.as_deref().unwrap_or(""));
                }
            }
            if ed.inner.completed.get() || ed.inner.removed.get() || ed.editing_canceled() { return; }
            if let Some(iter) = active {
                cls.changed.emit(&CellComboChanged { path: ed.path().to_owned(), iter });
            }
        });
        connect_cell_text_completion(&editor, renderer);
        editor.widget().set_visible(true).map_err(source)?;
        if let Some(e) = combo.entry() { e.widget().set_visible(true).map_err(source)?; }
        Ok(Some(editor))
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        Ok(match name {
            "model" => Some(CellValue::Resource(CellResource::Model(self.model.borrow().clone()))),
            "has-entry" => Some(CellValue::Bool(self.has_entry.get())),
            "text-column" => Some(CellValue::I32(self.text_column.get())),
            _ => return self.text.class.get_property(name),
        })
    }

    fn set_property(&self, renderer: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        match (name, value) {
            ("model", CellValue::Resource(CellResource::Model(m))) => {
                if cell_option_same(&self.model.borrow(), &m, ColumnModel::same_model) { return Ok(Some(Vec::new())); }
                self.model.replace(m);
                Ok(Some(vec!["model"]))
            }
            ("has-entry", CellValue::Bool(v)) => Ok(Some(if self.has_entry.replace(v) == v { Vec::new() } else { vec!["has-entry"] })),
            ("text-column", CellValue::I32(v)) if v >= -1 => Ok(Some(if self.text_column.replace(v) == v { Vec::new() } else { vec!["text-column"] })),
            ("model" | "has-entry" | "text-column", _) => Err(invalid_value()),
            (n, v) => self.text.class.set_property(renderer, n, v),
        }
    }
}

// --- CellRendererSpin ---

struct SpinCellClass {
    text: CellRendererText,
    adjustment: RefCell<Option<crate::adjustment::Adjustment>>,
    climb_rate: Cell<f64>,
    digits: Cell<u32>,
}

cell_wrapper!(CellRendererSpin, SpinCellClass);

impl CellRendererSpin {
    pub fn new() -> Self {
        let class = Rc::new(SpinCellClass {
            text: CellRendererText::new(),
            adjustment: RefCell::new(None),
            climb_rate: Cell::new(0.0),
            digits: Cell::new(0),
        });
        let renderer = CellRenderer::new(class.clone());
        apply_text_cell_defaults(&renderer);
        Self { renderer, class }
    }

    pub fn connect_edited(&self, callback: impl Fn(&CellEdited) + 'static) -> HandlerId { self.class.text.connect_edited(callback) }
    pub fn connect_edited_after(&self, callback: impl Fn(&CellEdited) + 'static) -> HandlerId { self.class.text.connect_edited_after(callback) }
    pub fn disconnect_edited(&self, id: HandlerId) -> bool { self.class.text.disconnect_edited(id) }
}

impl CellRendererClass for SpinCellClass {
    text_cell_delegates!();

    fn start_editing(&self, renderer: &CellRenderer, _context: &CellRenderContext, activation: &CellActivation) -> Result<Option<CellEditable>, ToolkitError> {
        if !self.text.snapshot().editable { return Ok(None); }
        let Some(adj) = self.adjustment.borrow().clone() else { return Ok(None) };
        let spin = crate::spin_button::SpinButton::new(Some(adj), self.climb_rate.get(), self.digits.get()).map_err(source)?;
        let val = self.text.snapshot().text.unwrap_or_default().parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0);
        spin.set_value(val).map_err(source)?;
        spin.entry().set_has_frame(false);
        spin.widget().set_visible(true).map_err(source)?;
        let editor = CellEditable::with_control(spin.entry(), crate::widget_object::OwnedWidget::new(spin.clone()), CellEditorControl::Spin(spin), &activation.path);
        connect_cell_text_completion(&editor, renderer);
        Ok(Some(editor))
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        Ok(match name {
            "adjustment" => Some(CellValue::Resource(CellResource::Adjustment(self.adjustment.borrow().clone()))),
            "climb-rate" => Some(CellValue::F64(self.climb_rate.get())),
            "digits" => Some(CellValue::U32(self.digits.get())),
            _ => return self.text.class.get_property(name),
        })
    }

    fn set_property(&self, renderer: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        match (name, value) {
            ("adjustment", CellValue::Resource(CellResource::Adjustment(v))) => {
                if cell_option_same(&self.adjustment.borrow(), &v, crate::adjustment::Adjustment::same_owner) { return Ok(Some(Vec::new())); }
                self.adjustment.replace(v);
                Ok(Some(vec!["adjustment"]))
            }
            ("climb-rate", CellValue::F64(v)) if v.is_finite() && v >= 0.0 => { self.climb_rate.set(v); Ok(Some(vec!["climb-rate"])) }
            ("digits", CellValue::U32(v)) if v <= crate::spin_button::MAX_SPIN_BUTTON_DIGITS => {
                Ok(Some(if self.digits.replace(v) == v { Vec::new() } else { vec!["digits"] }))
            }
            ("adjustment" | "climb-rate" | "digits", _) => Err(invalid_value()),
            (n, v) => self.text.class.set_property(renderer, n, v),
        }
    }
}

// --- CellRendererPixbuf ---

#[derive(Clone, Debug)]
pub enum CellPixbufSource {
    Empty,
    Pixels(Arc<crate::image::ImagePixels>),
    IconName(String),
    Gicon(Arc<crate::image::ImageGicon>),
    Surface(Arc<crate::surface::CpuSurface>),
}

impl CellPixbufSource {
    fn property_name(&self) -> Option<&'static str> {
        match self {
            Self::Empty => None,
            Self::Pixels(_) => Some("pixbuf"),
            Self::IconName(_) => Some("icon-name"),
            Self::Gicon(_) => Some("gicon"),
            Self::Surface(_) => Some("surface"),
        }
    }
}

const CELL_PIXBUF_PROPERTIES: [&str; 10] = [
    "pixbuf",
    "pixbuf-expander-open",
    "pixbuf-expander-closed",
    "icon-name",
    "gicon",
    "surface",
    "stock-size",
    "follow-state",
    "pixel-size",
    "collapse-when-empty",
];

const CELL_PIXBUF_UNSET_PIXEL_SIZE: i32 = -1;
const CELL_PIXBUF_MAX_PIXEL_SIZE: i32 = 512;
const CELL_PIXBUF_SCALED_CACHE_LIMIT: usize = 64;

#[derive(Clone, Debug)]
struct CellPixbufState {
    source: CellPixbufSource,
    expander_open: Option<Arc<crate::image::ImagePixels>>,
    expander_closed: Option<Arc<crate::image::ImagePixels>>,
    stock_size: u32,
    follow_state: bool,
    pixel_size: i32,
    collapse_when_empty: bool,
}

struct ScaledPixbufCacheEntry {
    source: std::sync::Weak<crate::image::ImagePixels>,
    target_px: u32,
    scaled: Arc<crate::image::ImagePixels>,
}

struct PixbufCellClass {
    state: RefCell<CellPixbufState>,
    provider: RefCell<Option<Rc<dyn crate::image::ImageIconProvider>>>,
    scaled_cache: RefCell<Vec<ScaledPixbufCacheEntry>>,
}

cell_wrapper!(CellRendererPixbuf, PixbufCellClass);

impl CellRendererPixbuf {
    pub const ICON_SIZE_COMPACT: u32 = 16;
    pub const ICON_SIZE_STANDARD: u32 = 24;
    pub const ICON_SIZE_SPACIOUS: u32 = 32;
    pub const ICON_SIZE_DETAILED: u32 = 48;
    pub const STANDARD_ICON_SIZES: [u32; 4] = [
        Self::ICON_SIZE_COMPACT,
        Self::ICON_SIZE_STANDARD,
        Self::ICON_SIZE_SPACIOUS,
        Self::ICON_SIZE_DETAILED,
    ];

    pub fn new() -> Self {
        let class = Rc::new(PixbufCellClass {
            state: RefCell::new(CellPixbufState {
                source: CellPixbufSource::Empty,
                expander_open: None,
                expander_closed: None,
                stock_size: crate::icon_set::IconSize::MENU.0 as u32,
                follow_state: true,
                pixel_size: CELL_PIXBUF_UNSET_PIXEL_SIZE,
                collapse_when_empty: false,
            }),
            provider: RefCell::new(None),
            scaled_cache: RefCell::new(Vec::new()),
        });
        Self { renderer: CellRenderer::new(class.clone()), class }
    }

    pub fn set_icon_provider(&self, provider: Option<Rc<dyn crate::image::ImageIconProvider>>) {
        let retired = self.class.provider.replace(provider);
        self.renderer.notify(vec!["icon-name", "gicon"]);
        drop(retired);
    }

    pub fn set_pixel_size(&self, pixel_size: i32) -> Result<(), ToolkitError> {
        self.renderer.set_property("pixel-size", CellValue::I32(pixel_size))
    }

    pub fn get_pixel_size(&self) -> i32 {
        self.class.state.borrow().pixel_size
    }

    pub fn set_standard_size(&self, size_px: u32) -> Result<(), ToolkitError> {
        if !Self::STANDARD_ICON_SIZES.contains(&size_px) {
            return Err(invalid_value());
        }
        self.set_pixel_size(size_px as i32)
    }

    pub fn set_collapse_when_empty(&self, collapse: bool) -> Result<(), ToolkitError> {
        self.renderer.set_property("collapse-when-empty", CellValue::Bool(collapse))
    }

    pub fn get_collapse_when_empty(&self) -> bool {
        self.class.state.borrow().collapse_when_empty
    }

    pub fn scaled_cache_len(&self) -> usize {
        self.class.scaled_cache.borrow().len()
    }

    pub fn set_pixbuf(&self, pixels: Option<Arc<crate::image::ImagePixels>>) -> Result<(), ToolkitError> {
        self.renderer
            .set_property("pixbuf", CellValue::Resource(CellResource::Pixels(pixels)))
    }
}

fn aspect_fit_dimensions(src_w: u32, src_h: u32, target: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 || target == 0 {
        return (0, 0);
    }
    if src_w >= src_h {
        let h = ((u64::from(src_h) * u64::from(target) + u64::from(src_w) / 2) / u64::from(src_w)).max(1) as u32;
        (target, h)
    } else {
        let w = ((u64::from(src_w) * u64::from(target) + u64::from(src_h) / 2) / u64::from(src_h)).max(1) as u32;
        (w, target)
    }
}

fn scale_image_pixels(
    pixels: &Arc<crate::image::ImagePixels>,
    target: u32,
) -> Result<Arc<crate::image::ImagePixels>, ToolkitError> {
    let dims = pixels.dimensions();
    let (sw, sh) = (dims.width(), dims.height());
    let (tw, th) = aspect_fit_dimensions(sw, sh, target);
    if tw == 0 || th == 0 || (sw == tw && sh == th) {
        return Ok(pixels.clone());
    }
    let out_dims = crate::geometry::PixelDimensions::new(tw, th).map_err(source)?;
    let mut out = crate::surface::CpuSurface::new(out_dims, crate::surface::RgbaPixel::TRANSPARENT).map_err(source)?;
    let profile = pixels.profile();
    let downscale = tw < sw || th < sh;
    let scale_x = f64::from(sw) / f64::from(tw);
    let scale_y = f64::from(sh) / f64::from(th);
    for dy in 0..th {
        for dx in 0..tw {
            let px = if downscale {
                let (sx0, sx1) = (f64::from(dx) * scale_x, f64::from(dx + 1) * scale_x);
                let (sy0, sy1) = (f64::from(dy) * scale_y, f64::from(dy + 1) * scale_y);
                let (y_start, y_end) = (sy0.floor() as u32, (sy1.ceil() as u32).min(sh));
                let (x_start, x_end) = (sx0.floor() as u32, (sx1.ceil() as u32).min(sw));
                let mut accum_rgb = [0.0_f64; 3];
                let (mut accum_a, mut total_w) = (0.0_f64, 0.0_f64);
                for py in y_start..y_end {
                    let wy = (f64::from(py + 1).min(sy1) - f64::from(py).max(sy0)).max(0.0);
                    if wy <= 0.0 { continue; }
                    for px_i in x_start..x_end {
                        let wx = (f64::from(px_i + 1).min(sx1) - f64::from(px_i).max(sx0)).max(0.0);
                        let w = wx * wy;
                        if w <= 0.0 { continue; }
                        total_w += w;
                        let Some(sample) = pixels.surface().pixel(px_i, py) else { continue; };
                        if sample.alpha == 0 { continue; }
                        let a = f64::from(sample.alpha) / 255.0;
                        let lin = ProfiledColor::linear_pixel(sample);
                        accum_a += a * w;
                        for (dst, val) in accum_rgb.iter_mut().zip(lin) {
                            *dst += val * a * w;
                        }
                    }
                }
                let alpha = if total_w > 0.0 { (accum_a / total_w).clamp(0.0, 1.0) } else { 0.0 };
                if alpha <= 1.0e-6 || accum_a <= 1.0e-12 {
                    crate::surface::RgbaPixel::TRANSPARENT
                } else {
                    let lin = [
                        (accum_rgb[0] / accum_a).clamp(0.0, 1.0),
                        (accum_rgb[1] / accum_a).clamp(0.0, 1.0),
                        (accum_rgb[2] / accum_a).clamp(0.0, 1.0),
                    ];
                    ProfiledColor::encode_output(lin, alpha, profile).color.to_pixel()
                }
            } else {
                let sample = pixels
                    .sample_linear((f64::from(dx) + 0.5) * scale_x, (f64::from(dy) + 0.5) * scale_y, profile)
                    .map_err(source)?;
                if sample.alpha <= 1.0e-6 {
                    crate::surface::RgbaPixel::TRANSPARENT
                } else {
                    let lin = [
                        (sample.premultiplied[0] / sample.alpha).clamp(0.0, 1.0),
                        (sample.premultiplied[1] / sample.alpha).clamp(0.0, 1.0),
                        (sample.premultiplied[2] / sample.alpha).clamp(0.0, 1.0),
                    ];
                    ProfiledColor::encode_output(lin, sample.alpha.clamp(0.0, 1.0), profile).color.to_pixel()
                }
            };
            out.set_pixel(dx, dy, px).map_err(source)?;
        }
    }
    Ok(Arc::new(crate::image::ImagePixels::new(out, profile)))
}

impl PixbufCellClass {
    fn scaled_pixels(&self, pixels: &Arc<crate::image::ImagePixels>, pixel_size: i32) -> Result<Arc<crate::image::ImagePixels>, ToolkitError> {
        if pixel_size <= 0 {
            return Ok(pixels.clone());
        }
        let target = pixel_size as u32;
        let dims = pixels.dimensions();
        let (tw, th) = aspect_fit_dimensions(dims.width(), dims.height(), target);
        if tw == dims.width() && th == dims.height() {
            return Ok(pixels.clone());
        }
        {
            let cache = self.scaled_cache.borrow();
            if let Some(hit) = cache.iter().find(|e| {
                e.target_px == target && e.source.upgrade().is_some_and(|s| Arc::ptr_eq(&s, pixels))
            }) {
                return Ok(hit.scaled.clone());
            }
        }
        let scaled = scale_image_pixels(pixels, target)?;
        let mut cache = self.scaled_cache.borrow_mut();
        cache.retain(|e| e.source.strong_count() > 0);
        if cache.len() >= CELL_PIXBUF_SCALED_CACHE_LIMIT {
            cache.remove(0);
        }
        cache.push(ScaledPixbufCacheEntry {
            source: Arc::downgrade(pixels),
            target_px: target,
            scaled: scaled.clone(),
        });
        Ok(scaled)
    }

    fn has_active_source(&self, base: &CellRendererSnapshot, s: &CellPixbufState) -> bool {
        if s.pixel_size == 0 {
            return false;
        }
        let has_expander = base.is_expander
            && if base.is_expanded { s.expander_open.is_some() } else { s.expander_closed.is_some() };
        has_expander || !matches!(s.source, CellPixbufSource::Empty)
    }

    fn image(&self, renderer: &CellRenderer, context: &CellRenderContext, use_expander: bool) -> Result<crate::image::Image, ToolkitError> {
        let s = self.state.borrow().clone();
        let base = renderer.snapshot();
        let expander = (use_expander && base.is_expander).then(|| {
            if base.is_expanded { s.expander_open.clone() } else { s.expander_closed.clone() }
        }).flatten();
        let image = crate::image::Image::new();
        image.widget().set_direction(Some(context.direction)).map_err(source)?;
        image.widget().set_sensitive(!context.state.contains(WidgetPathState::INSENSITIVE) && context.widget.is_effectively_sensitive() && base.sensitive).map_err(source)?;
        image.set_use_fallback(true).map_err(source)?;
        let provider = match self.provider.borrow().clone() {
            Some(p) => Some(p),
            None => context.widget.containing_window().map_err(source)?.map(|w| Rc::new(w.environment().icon_theme()) as Rc<dyn crate::image::ImageIconProvider>),
        };
        image.set_icon_provider(provider).map_err(source)?;
        if s.pixel_size == 0 {
            image.set_pixel_size(0).map_err(source)?;
        } else if let Some(pixels) = expander {
            let resolved = self.scaled_pixels(&pixels, s.pixel_size)?;
            image.set_from_pixels(Some(resolved)).map_err(source)?;
        } else {
            let size = crate::icon_set::IconSize(i32::try_from(s.stock_size).map_err(|_| invalid_value())?);
            match &s.source {
                CellPixbufSource::Empty => {}
                CellPixbufSource::Pixels(p) => {
                    let resolved = self.scaled_pixels(p, s.pixel_size)?;
                    image.set_from_pixels(Some(resolved)).map_err(source)?;
                }
                CellPixbufSource::IconName(n) => {
                    image.set_from_icon_name(Some(n), size).map_err(source)?;
                    if s.pixel_size > 0 {
                        image.set_pixel_size(s.pixel_size).map_err(source)?;
                    }
                }
                CellPixbufSource::Gicon(g) => {
                    image.set_from_gicon(Some(g.clone()), size).map_err(source)?;
                    if s.pixel_size > 0 {
                        image.set_pixel_size(s.pixel_size).map_err(source)?;
                    }
                }
                CellPixbufSource::Surface(surf) => {
                    let copy = crate::surface::CpuSurface::from_pixels(surf.dimensions(), surf.pixels().to_vec()).map_err(source)?;
                    let wrapped = Arc::new(crate::image::ImagePixels::new(copy, RgbProfile::Srgb));
                    let resolved = self.scaled_pixels(&wrapped, s.pixel_size)?;
                    image.set_from_pixels(Some(resolved)).map_err(source)?;
                }
            }
        }
        image.set_alignment(crate::image::ImageAlign::Start, crate::image::ImageAlign::Start).map_err(source)?;
        image.widget().set_visible(true).map_err(source)?;
        Ok(image)
    }
}

impl CellRendererClass for PixbufCellClass {
    fn is_collapsed_empty(&self, renderer: &CellRenderer) -> bool {
        let s = self.state.borrow();
        let base = renderer.snapshot();
        !base.visible || (s.collapse_when_empty && !self.has_active_source(&base, &s))
    }

    fn leading_icon_metrics(
        &self,
        renderer: &CellRenderer,
        context: &CellRenderContext,
    ) -> Result<Option<CellLeadingIconMetrics>, ToolkitError> {
        let base = renderer.snapshot();
        if !base.visible {
            return Ok(None);
        }
        let s = self.state.borrow().clone();
        if !self.has_active_source(&base, &s) {
            return Ok(None);
        }
        let image = self.image(renderer, context, true)?;
        let req = image.snapshot().measure().map_err(source)?;
        let (gw, gh) = (req.horizontal.natural(), req.vertical.natural());
        if gw == 0 || gh == 0 {
            return Ok(None);
        }
        let (xpad, _) = renderer.get_padding();
        let fixed_w = base.width;
        let slot_width = if fixed_w >= 0 {
            fixed_w as u32
        } else {
            self.get_size(renderer, context)?.width
        };
        let inner_w = slot_width.saturating_sub(u32::from(xpad) * 2);
        let align_pad = (f64::from(inner_w.saturating_sub(gw)) * f64::from(base.xalign)).round() as u32;
        let graphic_start = u32::from(xpad).saturating_add(align_pad);
        let center_offset = f64::from(graphic_start) + f64::from(gw) * 0.5;
        Ok(Some(CellLeadingIconMetrics {
            slot_width,
            graphic_width: gw,
            graphic_height: gh,
            graphic_start,
            center_offset,
        }))
    }

    fn get_size(&self, renderer: &CellRenderer, context: &CellRenderContext) -> Result<CellDimensions, ToolkitError> {
        if self.is_collapsed_empty(renderer) {
            return Ok(CellDimensions::default());
        }
        let req = self.image(renderer, context, false)?.snapshot().measure().map_err(source)?;
        let s = self.state.borrow().clone();
        let (mut w, mut h) = (req.horizontal.natural(), req.vertical.natural());
        for p in [&s.expander_open, &s.expander_closed].into_iter().flatten() {
            let (ew, eh) = if s.pixel_size > 0 {
                aspect_fit_dimensions(p.dimensions().width(), p.dimensions().height(), s.pixel_size as u32)
            } else {
                (p.dimensions().width(), p.dimensions().height())
            };
            w = w.max(ew);
            h = h.max(eh);
        }
        let (xpad, ypad) = renderer.get_padding();
        Ok(CellDimensions {
            width: w.checked_add(u32::from(xpad) * 2).ok_or_else(invalid_metrics)?,
            height: h.checked_add(u32::from(ypad) * 2).ok_or_else(invalid_metrics)?,
        })
    }

    fn render(&self, renderer: &CellRenderer, context: &CellRenderContext, activation: &CellActivation) -> Result<CellPaint, ToolkitError> {
        if self.is_collapsed_empty(renderer) {
            return Ok(CellPaint::default());
        }
        let size = self.get_size(renderer, context)?;
        let image = self.image(renderer, context, true)?;
        let req = image.snapshot().measure().map_err(source)?;
        let (w, h) = (req.horizontal.natural(), req.vertical.natural());
        if w == 0 || h == 0 { return Ok(CellPaint::default()); }
        let (xpad, ypad) = renderer.get_padding();
        let snap = renderer.snapshot();
        let (x, y) = offsets(&snap, context.direction, activation.cell_area, size);
        let inner_w = size.width.saturating_sub(u32::from(xpad) * 2);
        let inner_h = size.height.saturating_sub(u32::from(ypad) * 2);
        let xalign = if context.direction == WidgetLayoutDirection::RightToLeft { 1.0 - snap.xalign } else { snap.xalign };
        let extra_x = (f64::from(inner_w.saturating_sub(w)) * f64::from(xalign)).round() as i64;
        let extra_y = (f64::from(inner_h.saturating_sub(h)) * f64::from(snap.yalign)).round() as i64;
        let bounds = PixelRect::new(
            cell_offset_origin(activation.cell_area.x(), i64::from(x) + extra_x, xpad)?,
            cell_offset_origin(activation.cell_area.y(), i64::from(y) + extra_y, ypad)?,
            w,
            h,
        ).map_err(source)?;
        let paint = WidgetPaintSnapshot::capture_image(&image, bounds).map_err(source)?.paint_image_clipped(activation.cell_area, context.flatten).map_err(source)?;
        let fills = paint.fills().iter().enumerate().map(|(i, fill)| VectorClippedPaintFill {
            fill: fill.clone().into(),
            clip: paint.clips().and_then(|c| c.get(i)).copied().flatten(),
        }).collect();
        Ok(CellPaint { clipped_fills: fills })
    }

    fn get_property(&self, name: &str) -> Result<Option<CellValue>, ToolkitError> {
        let s = self.state.borrow();
        Ok(match name {
            "pixbuf" => Some(CellValue::Resource(CellResource::Pixels(match &s.source { CellPixbufSource::Pixels(p) => Some(p.clone()), _ => None }))),
            "pixbuf-expander-open" => Some(CellValue::Resource(CellResource::Pixels(s.expander_open.clone()))),
            "pixbuf-expander-closed" => Some(CellValue::Resource(CellResource::Pixels(s.expander_closed.clone()))),
            "icon-name" => Some(CellValue::String(match &s.source { CellPixbufSource::IconName(n) => Some(n.clone()), _ => None })),
            "gicon" => Some(CellValue::Resource(CellResource::Gicon(match &s.source { CellPixbufSource::Gicon(g) => Some(g.clone()), _ => None }))),
            "surface" => Some(CellValue::Resource(CellResource::Surface(match &s.source { CellPixbufSource::Surface(sf) => Some(sf.clone()), _ => None }))),
            "stock-size" => Some(CellValue::U32(s.stock_size)),
            "follow-state" => Some(CellValue::Bool(s.follow_state)),
            "pixel-size" => Some(CellValue::I32(s.pixel_size)),
            "collapse-when-empty" => Some(CellValue::Bool(s.collapse_when_empty)),
            _ => None,
        })
    }

    fn set_property(&self, _renderer: &CellRenderer, name: &str, value: CellValue) -> Result<Option<Vec<&'static str>>, ToolkitError> {
        let mut s = self.state.borrow_mut();
        let old = s.source.property_name();
        let prop = match (name, value) {
            ("pixbuf", CellValue::Resource(CellResource::Pixels(p))) => { s.source = p.map_or(CellPixbufSource::Empty, CellPixbufSource::Pixels); "pixbuf" }
            ("pixbuf-expander-open", CellValue::Resource(CellResource::Pixels(p))) => { s.expander_open = p; "pixbuf-expander-open" }
            ("pixbuf-expander-closed", CellValue::Resource(CellResource::Pixels(p))) => { s.expander_closed = p; "pixbuf-expander-closed" }
            ("icon-name", CellValue::String(n)) => { s.source = n.map_or(CellPixbufSource::Empty, CellPixbufSource::IconName); "icon-name" }
            ("gicon", CellValue::Resource(CellResource::Gicon(g))) => { s.source = g.map_or(CellPixbufSource::Empty, CellPixbufSource::Gicon); "gicon" }
            ("surface", CellValue::Resource(CellResource::Surface(sf))) => { s.source = sf.map_or(CellPixbufSource::Empty, CellPixbufSource::Surface); "surface" }
            ("stock-size", CellValue::U32(sz)) => { s.stock_size = sz; "stock-size" }
            ("follow-state", CellValue::Bool(v)) => { s.follow_state = v; "follow-state" }
            ("pixel-size", CellValue::I32(v)) if (CELL_PIXBUF_UNSET_PIXEL_SIZE..=CELL_PIXBUF_MAX_PIXEL_SIZE).contains(&v) => {
                s.pixel_size = v;
                "pixel-size"
            }
            ("collapse-when-empty", CellValue::Bool(v)) => { s.collapse_when_empty = v; "collapse-when-empty" }
            (n, _) if CELL_PIXBUF_PROPERTIES.contains(&n) => return Err(invalid_value()),
            _ => return Ok(None),
        };
        let mut props = Vec::new();
        if matches!(prop, "pixbuf" | "icon-name" | "gicon" | "surface") && old != s.source.property_name() {
            if let Some(o) = old.filter(|o| *o != prop) { props.push(o); }
        }
        props.push(prop);
        Ok(Some(props))
    }
}

// --- CellTextServices ---

#[derive(Clone)]
pub struct CellTextServices {
    provider: Rc<dyn TextAttributeFontProvider>,
    script: [u8; 4],
    dpi: f64,
    decorations: Option<TextDecorationMetrics>,
    base_description: Option<TextFontDescription>,
}

impl CellTextServices {
    pub fn for_widget(widget: &WidgetState) -> Result<Self, ToolkitError> {
        let services = widget.effective_label_render_services().map_err(debug_source)?.ok_or_else(|| unsupported("missing label render services"))?;
        let map = widget.effective_font_map().map_err(debug_source)?.ok_or_else(|| unsupported("missing font map"))?;
        let style = widget.get_style_context().map_err(debug_source)?;
        let base = style.get_font_for_render(style.get_state()).map_err(debug_source)?.ok_or_else(|| unsupported("missing font description"))?;
        let size = f64::from(base.size) / f64::from(crate::text_attributes::TEXT_FONT_SCALE);
        let decorations = TextDecorationMetrics::pango_fallback(size).map_err(source)?;
        let provider = crate::font_chooser::FontMapTextProvider { map, base: base.clone() };
        Self::new(Rc::new(provider), services.shaping.script, DEFAULT_LOGICAL_DPI, Some(decorations))?.with_base_description(Some(base))
    }

    pub fn new(provider: Rc<dyn TextAttributeFontProvider>, script: [u8; 4], dpi: f64, decorations: Option<TextDecorationMetrics>) -> Result<Self, ToolkitError> {
        if !dpi.is_finite() || dpi <= 0.0 || script.iter().any(|b| !b.is_ascii_graphic() && *b != b' ') {
            return Err(invalid_value());
        }
        if let Some(m) = decorations {
            TextDecorationMetrics::new(m.underline_top, m.underline_thickness, m.strikethrough_top, m.strikethrough_thickness).map_err(source)?;
        }
        Ok(Self { provider, script, dpi, decorations, base_description: None })
    }

    pub fn with_base_description(mut self, description: Option<TextFontDescription>) -> Result<Self, ToolkitError> {
        let mut validated = TextTagStyle::default();
        validated.set_property("font-desc", TextTagValue::Font(description.clone())).map_err(source)?;
        self.base_description = description;
        Ok(self)
    }
}

#[cfg(test)]
mod pixbuf_unit_tests {
    use super::*;
    use crate::geometry::PixelDimensions;
    use crate::image::ImagePixels;
    use crate::surface::{CpuSurface, RgbaPixel};

    #[test]
    fn standard_sizes_aspect_fit_transparency_and_cache_reuse() {
        assert_eq!(CellRendererPixbuf::STANDARD_ICON_SIZES, [16, 24, 32, 48]);
        assert_eq!(aspect_fit_dimensions(48, 24, 24), (24, 12));
        assert_eq!(aspect_fit_dimensions(24, 48, 32), (16, 32));
        assert_eq!(aspect_fit_dimensions(48, 48, 16), (16, 16));

        let mut surface = CpuSurface::new(
            PixelDimensions::new(48, 24).unwrap(),
            RgbaPixel::TRANSPARENT,
        )
        .unwrap();
        for y in 4..20 {
            for x in 8..40 {
                surface.set_pixel(x, y, RgbaPixel::new(40, 120, 220, 255)).unwrap();
            }
        }
        let img = Arc::new(ImagePixels::new(surface, RgbProfile::Srgb));

        let renderer = CellRendererPixbuf::new();
        renderer.set_pixbuf(Some(img.clone())).unwrap();
        renderer.set_standard_size(CellRendererPixbuf::ICON_SIZE_STANDARD).unwrap();
        assert_eq!(renderer.get_pixel_size(), 24);

        let scaled_a = scale_image_pixels(&img, 24).unwrap();
        assert_eq!(scaled_a.dimensions(), PixelDimensions::new(24, 12).unwrap());
        assert_eq!(scaled_a.surface().pixel(0, 0).unwrap().alpha, 0);
        assert!(scaled_a.surface().pixel(12, 6).unwrap().alpha > 240);

        let scaled_first = renderer.class.scaled_pixels(&img, 24).unwrap();
        let scaled_second = renderer.class.scaled_pixels(&img, 24).unwrap();
        assert!(Arc::ptr_eq(&scaled_first, &scaled_second));
        assert_eq!(renderer.scaled_cache_len(), 1);
    }

    #[test]
    fn hidden_or_collapsed_empty_pixbuf_reserves_zero_size() {
        let renderer = CellRendererPixbuf::new();
        renderer.set_standard_size(CellRendererPixbuf::ICON_SIZE_STANDARD).unwrap();
        renderer.renderer().set_padding(7, 4).unwrap();
        renderer.renderer().set_visible(false).unwrap();
        assert!(!renderer.renderer().is_effectively_visible());

        renderer.renderer().set_visible(true).unwrap();
        renderer.set_collapse_when_empty(true).unwrap();
        assert!(!renderer.renderer().is_effectively_visible());
    }
}
