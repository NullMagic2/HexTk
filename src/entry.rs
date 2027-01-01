//! Single-line text entry widget (GTK3.24 `GtkEntry` semantics).

use crate::accelerator::{
    ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_SHIFT, ACCEL_SUPER,
    AcceleratorPolicy, BindingArgument, BindingRegistry, BindingSignal, BindingTarget,
};
use crate::clipboard::{Clipboard, ClipboardClear, ClipboardGet, ClipboardOwner};
use crate::color::{ProfiledColor, RgbProfile};
use crate::context::{MainContext, MainLoop, RuntimeTimer, RuntimeTimingService, TaskId, WeakRuntimeTimingService};
use crate::css::{CssComputedStyle, CssIconEffect};
use crate::cursor_blink::{
    CursorBlink, CursorBlinkGate, CursorBlinkPolicy, CursorBlinkSnapshot,
    DEFAULT_CURSOR_BLINK_TIMEOUT_SECONDS, DEFAULT_CURSOR_BLINK_TIME_MS,
};
use crate::editable::{
    EditableBuffer, EditableBufferProperty, EditableChange, EditableChangeKind,
    EditableEndpointRequest, EditableModel, EditableSnapshot, MAX_EDITABLE_CHARACTERS,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ControllerError, EventController, EventControllerClass, PropagationPhase};
use crate::gdk_device::{GdkDeviceWindow, GdkInputSource};
use crate::gdk_drag::{GdkDragAction, GdkDragActions};
use crate::gdk_event::{
    GDK_BUTTON_MIDDLE, GDK_BUTTON_PRIMARY, GDK_BUTTON_SECONDARY, GdkCrossingMode, GdkEvent,
    GdkEventMask, GdkEventPayload, GdkEventPoint, GdkEventType, GdkScrollDirection,
};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use crate::gesture::{EventSequenceState, GESTURE_ANY_BUTTON, Gesture, GestureDrag, GestureMultiPress, GesturePress};
use crate::icon_set::{IconSize, IconSizes};
use crate::identity::OwnerId;
use crate::im_context::{ImContext, ImEntryBinding, ImError, ImMulticontext, ImPreedit};
use crate::image::{Image, ImageError, ImageGicon, ImageIcon, ImageIconProvider, ImageOrigin, ImageSnapshot, ImageStorageType};
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::popover::{Popover, PopoverPosition};
use crate::selection_data::{SelectionData, SelectionTarget, SharedTargetList, TEXT_ENCODING_TARGETS};
use crate::signal::{HandledSignal, HandlerId, Signal};
use crate::style_context::{StyleCapture, StyleContext};
use crate::surface::{CpuSurface, RgbaPixel};
use crate::text_attributes::{TEXT_FONT_SCALE, TextFontDescription, TextTabArray};
use crate::text_bidi::{TextBidiDirection, TextBidiParagraph};
use crate::text_boundaries::{TextCursorMap, TextWordDefaults, TextWordMap};
use crate::text_layout::{ShapedPieceLayout, ShapedTextLayout, ShapedTextLayoutOptions, ShapedTextWrapMode, TextLineCursorPixels};
use crate::text_run::{TextKerningPolicy, TextShapeDirection};
use crate::vector_path::PathPoint;
use crate::vector_render::{VectorClipRect, VectorClippedPaintFill, VectorCompositing};
use crate::widget::{
    Button, LabelAttribute, LabelAttributes, LabelWidthMetrics, PropertyChange, WidgetChange,
    WidgetDragDataContext, WidgetDragDataReceived, WidgetDragDataRequest, WidgetDragDefaults,
    WidgetDragDestinationEvent, WidgetDragLeave, WidgetDragSourceEvent, WidgetDraw,
    WidgetDrawContext, WidgetError, WidgetEvent, WidgetFocusDirection, WidgetNativeClassFuture,
    WidgetState, WidgetStateFlags, WidgetStateFlagsChange, WidgetTextRenderServices,
    WidgetTooltipQuery,
};
use crate::widget_layout::{FrameShadowType, NO_WIDGET_BASELINE, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection};
use crate::widget_object::OwnedWidget;
use crate::widget_paint::{EntryRunBase, EntryRunStyle, WidgetPaint, WidgetPaintAlignment, WidgetPaintPadding, WidgetPaintPalette, WidgetPaintSnapshot, WidgetPaintStyle, WidgetTextSelectionPolicy};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, OnceCell, RefCell};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::Arc;

mod paste;

pub const DEFAULT_ENTRY_MASK_CHARACTER: char = '\u{2022}';
const ENTRY_INVISIBLE_CANDIDATES: [char; 4] = ['\u{25CF}', '\u{2022}', '\u{2731}', '\u{273A}'];
const ENTRY_FALLBACK_INVISIBLE_CHAR: char = '*';
pub const DEFAULT_ENTRY_WIDTH: u32 = 150;
pub const DEFAULT_ENTRY_PROGRESS_PULSE_STEP: f64 = 0.1;
pub const ENTRY_PROGRESS_TRACKER_DURATION_NS: u64 = 1_000_000_000;
pub const ENTRY_PROGRESS_TIMEOUT_INTERVALS: u32 = 3;
const ENTRY_ICON_COUNT: usize = 2;
const ENTRY_POPUP_MENU_KEYVAL: u32 = 0xff67;
const ENTRY_POPUP_F10_KEYVAL: u32 = 0xffc7;
const ENTRY_READ_ONLY_STYLE_CLASS: &str = "read-only";
const ENTRY_ATTRIBUTE_INDEX_TO_END: usize = u32::MAX as usize;
const ENTRY_EMPTY_ALLOCATION: GdkRectangle = GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
const ENTRY_PLACEHOLDER_CHANNEL: f64 = 0.5;
const ENTRY_MIN_CARET_WIDTH: f64 = 1.0;
const ENTRY_LINE_PRESSES: u32 = 3;
const ENTRY_TEXT_AREA_MIN_EXTENT: i32 = 1;
const ENTRY_TEXT_CURSOR: &str = "text";
const ENTRY_TEXT_AREA_EVENTS: GdkEventMask = GdkEventMask::BUTTON_PRESS
    .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::BUTTON1_MOTION)
    .union(GdkEventMask::BUTTON3_MOTION).union(GdkEventMask::POINTER_MOTION)
    .union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY)
    .union(GdkEventMask::SCROLL).union(GdkEventMask::SMOOTH_SCROLL);

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Entry, kind, msg) }
fn err_msg(kind: ErrorKind, msg: String) -> ToolkitError { ToolkitError::message(ErrorDomain::Entry, kind, msg) }
fn nul_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "editable: embedded nul") }
fn ro_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::PermissionDenied, "editable: read only") }
fn render_err(stage: &'static str, src: impl fmt::Debug) -> ToolkitError {
    err_msg(ErrorKind::InvalidArgument, format!("entry render: {stage}: {src:?}"))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(i32)]
pub enum EntryInputPurpose {
    #[default] FreeForm = 0, Alpha = 1, Digits = 2, Number = 3, Phone = 4, Url = 5,
    Email = 6, Name = 7, Password = 8, Pin = 9, Terminal = 10,
}

impl EntryInputPurpose {
    pub fn from_raw(value: i32) -> Result<Self, ToolkitError> {
        Ok(match value {
            0 => Self::FreeForm, 1 => Self::Alpha, 2 => Self::Digits, 3 => Self::Number,
            4 => Self::Phone, 5 => Self::Url, 6 => Self::Email, 7 => Self::Name,
            8 => Self::Password, 9 => Self::Pin, 10 => Self::Terminal,
            _ => return Err(err_msg(ErrorKind::NotFound, format!("entry: unknown input purpose: {value:?}"))),
        })
    }
    pub const fn raw(self) -> i32 { self as i32 }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EntryInputHints { bits: u32 }

impl EntryInputHints {
    pub const NONE: Self = Self { bits: 0 };
    pub const SPELLCHECK: Self = Self { bits: 1 << 0 };
    pub const NO_SPELLCHECK: Self = Self { bits: 1 << 1 };
    pub const WORD_COMPLETION: Self = Self { bits: 1 << 2 };
    pub const LOWERCASE: Self = Self { bits: 1 << 3 };
    pub const UPPERCASE_CHARS: Self = Self { bits: 1 << 4 };
    pub const UPPERCASE_WORDS: Self = Self { bits: 1 << 5 };
    pub const UPPERCASE_SENTENCES: Self = Self { bits: 1 << 6 };
    pub const INHIBIT_OSK: Self = Self { bits: 1 << 7 };
    pub const VERTICAL_WRITING: Self = Self { bits: 1 << 8 };
    pub const EMOJI: Self = Self { bits: 1 << 9 };
    pub const NO_EMOJI: Self = Self { bits: 1 << 10 };
    pub const ALL_KNOWN: Self = Self { bits: (1 << 11) - 1 };

    pub fn from_bits(bits: u32) -> Result<Self, ToolkitError> {
        let unknown = bits & !Self::ALL_KNOWN.bits;
        if unknown != 0 {
            return Err(err_msg(ErrorKind::NotFound, format!("entry: unknown input hints (bits={bits:?}, unknown={unknown:?})")));
        }
        Ok(Self { bits })
    }
    pub const fn bits(self) -> u32 { self.bits }
    pub const fn contains(self, hints: Self) -> bool { self.bits & hints.bits == hints.bits }
    pub const fn union(self, hints: Self) -> Self { Self { bits: self.bits | hints.bits } }
}

impl std::ops::BitOr for EntryInputHints {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self { self.union(rhs) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryInputPolicySnapshot {
    pub purpose: EntryInputPurpose,
    pub hints: EntryInputHints,
    pub caps_lock_warning: bool,
}

impl Default for EntryInputPolicySnapshot {
    fn default() -> Self {
        Self { purpose: EntryInputPurpose::FreeForm, hints: EntryInputHints::NONE, caps_lock_warning: true }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryInputPolicyChangeKind { Purpose, Hints, CapsLockWarning }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryInputPolicyChange { pub kind: EntryInputPolicyChangeKind, pub before: EntryInputPolicySnapshot, pub after: EntryInputPolicySnapshot }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntryProgressActivity {
    pub position: f64, pub backward: bool, pub previous_pulse_ns: u64, pub latest_pulse_ns: u64,
    pub last_frame_ns: u64, pub iteration: f64, pub last_iteration: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EntryProgressSnapshot {
    pub fraction: f64, pub pulse_step: f64, pub activity: Option<EntryProgressActivity>, pub last_observed_time_ns: Option<u64>,
}
impl Default for EntryProgressSnapshot {
    fn default() -> Self { Self { fraction: 0.0, pulse_step: DEFAULT_ENTRY_PROGRESS_PULSE_STEP, activity: None, last_observed_time_ns: None } }
}

impl EntryProgressSnapshot {
    pub fn visible(&self) -> bool { self.activity.is_some() || self.fraction > 0.0 }

    pub fn geometry(&self, layout: EntryProgressLayout) -> Result<EntryProgressGeometry, ToolkitError> {
        let bad = || err(ErrorKind::InvalidGeometry, "entry: invalid progress geometry");
        check_progress_rect(layout.allocation)?;
        check_progress_rect(layout.clip)?;
        if layout.minimum_width > i32::MAX as u32 { return Err(bad()); }
        let mut progress = None;
        if self.visible() {
            let minimum = f64::from(layout.minimum_width);
            let extra = f64::from(layout.allocation.width()) - minimum;
            let (offset, width) = match self.activity {
                Some(a) => ((a.position * extra).floor(), minimum + (self.pulse_step * extra).ceil()),
                None => {
                    let w = minimum + (self.fraction * extra).round_ties_even();
                    let off = if layout.direction == WidgetLayoutDirection::RightToLeft { f64::from(layout.allocation.width()) - w } else { 0.0 };
                    (off, w)
                }
            };
            if width < 0.0 || width > f64::from(i32::MAX) { return Err(bad()); }
            let rect = PixelRect::new(layout.allocation.x() + offset as i64, layout.allocation.y(), width as u32, layout.allocation.height()).map_err(|_| bad())?;
            check_progress_rect(rect)?;
            progress = Some(rect);
        }
        Ok(EntryProgressGeometry { layout, progress })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryProgressLayout { pub allocation: PixelRect, pub clip: PixelRect, pub minimum_width: u32, pub direction: WidgetLayoutDirection }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntryProgressGeometry { layout: EntryProgressLayout, progress: Option<PixelRect> }
impl EntryProgressGeometry {
    pub const fn layout(&self) -> EntryProgressLayout { self.layout }
    pub const fn progress(&self) -> Option<PixelRect> { self.progress }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryProgressProperty { Fraction, PulseStep }

fn check_progress_rect(rect: PixelRect) -> Result<(), ToolkitError> {
    let fits = |v: i64| i32::try_from(v).is_ok();
    if rect.width() > i32::MAX as u32 || rect.height() > i32::MAX as u32
        || !fits(rect.x()) || !fits(rect.y()) || !fits(rect.right()) || !fits(rect.bottom())
    { return Err(err(ErrorKind::InvalidGeometry, "entry: invalid progress geometry")); }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct EntryDisplayPolicy {
    pub placeholder_text: Option<String>, pub xalign: f32, pub width_chars: i32, pub max_width_chars: i32, pub has_frame: bool,
}
impl Default for EntryDisplayPolicy {
    fn default() -> Self { Self { placeholder_text: None, xalign: 0.0, width_chars: -1, max_width_chars: -1, has_frame: true } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryDisplayKind { Text, Masked, Placeholder }
#[derive(Clone, Debug, PartialEq)]
pub struct EntryDisplaySnapshot {
    pub policy: EntryDisplayPolicy, pub presentation: EntryPresentation, pub kind: EntryDisplayKind,
    pub text: String, pub focused: bool, pub selection_anchor: usize, pub cursor: usize,
    pub character_count: usize, pub direction: WidgetLayoutDirection,
}

impl EntryDisplaySnapshot {
    pub fn selected_text(&self) -> Option<String> {
        if self.kind != EntryDisplayKind::Text || !self.presentation.text_visible || self.selection_anchor == self.cursor {
            return None;
        }
        let (s, e) = (self.selection_anchor.min(self.cursor), self.selection_anchor.max(self.cursor));
        Some(self.text[scalar_byte(&self.text, s)..scalar_byte(&self.text, e)].to_owned())
    }
}

fn scalar_byte(text: &str, index: usize) -> usize {
    text.char_indices().nth(index).map_or(text.len(), |(byte, _)| byte)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EntryLayoutSnapshot {
    display: EntryDisplaySnapshot,
    text: String,
    preedit: ImPreedit,
    insertion_byte: usize,
    attributes: Option<LabelAttributes>,
    tabs: Option<TextTabArray>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryLayoutSelection { pub anchor: usize, pub cursor: usize, pub character_count: usize }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryScrollGeometry {
    pub text_width: i32,
    pub viewport_width: i32,
    pub strong_cursor_x: i32,
    pub weak_cursor_x: i32,
    pub dragged_selection_bound_x: Option<i32>,
}

impl EntryLayoutSnapshot {
    pub(crate) fn standard_cursor_byte(&self) -> Result<usize, ToolkitError> {
        if self.display.kind == EntryDisplayKind::Placeholder { return Ok(0); }
        let scalar = self.display.cursor + self.preedit.cursor_characters;
        if scalar > self.text.chars().count() {
            return Err(err(ErrorKind::InvalidArgument, "entry: invalid cursor boundary"));
        }
        Ok(scalar_byte(&self.text, scalar))
    }
    pub fn display(&self) -> &EntryDisplaySnapshot { &self.display }
    pub(crate) fn paint_text(&self) -> &str { &self.text }
    pub fn tabs(&self) -> Option<&TextTabArray> { self.tabs.as_ref() }
    fn preedit_byte_range(&self) -> std::ops::Range<usize> { self.insertion_byte..self.insertion_byte + self.preedit.text.len() }

    pub fn layout_attributes(&self) -> Option<LabelAttributes> {
        let len = self.preedit.text.len();
        if len == 0 { return self.attributes.clone(); }
        let add = |i: usize, n: usize| i.saturating_add(n).min(ENTRY_ATTRIBUTE_INDEX_TO_END);
        let (ins, end) = (self.insertion_byte, add(self.insertion_byte, len));
        let mut entries: Vec<_> = self.attributes.as_ref().map_or(&[][..], LabelAttributes::entries).iter().map(|a| {
            let mut a = a.clone();
            if a.start_byte > ins { a.start_byte = add(a.start_byte, len); a.end_byte = add(a.end_byte, len); }
            else if a.end_byte > ins { a.end_byte = add(a.end_byte, len); }
            a
        }).collect();
        for a in &self.preedit.attributes {
            let (s, e) = (add(a.start_byte, ins).min(end), add(a.end_byte, ins).min(end));
            if s < e { entries.push(LabelAttribute { start_byte: s, end_byte: e, style: a.style.clone() }); }
        }
        (!entries.is_empty()).then(|| LabelAttributes::new(&entries))
    }

    pub fn selection(&self) -> EntryLayoutSelection {
        let (src, count) = (&self.display, self.preedit.text.chars().count());
        let (anchor, cursor) = if src.selection_anchor == src.cursor {
            let c = src.cursor + self.preedit.cursor_characters;
            (c, c)
        } else if src.selection_anchor > src.cursor {
            (src.selection_anchor + count, src.cursor + count)
        } else { (src.selection_anchor, src.cursor) };
        EntryLayoutSelection { anchor, cursor, character_count: src.character_count + count }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryClipboardKind { Copy, Cut }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntryHorizontalMetrics {
    pub approximate_character_width: f64, pub approximate_digit_width: f64, pub icon_width: u32, pub spin_minimum: Option<u32>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryCursorMovement { Backward, Forward, Start, End }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryPresentation { pub text_visible: bool, pub mask_character: char }
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntryActivation { pub editable: EditableSnapshot, pub presentation: EntryPresentation }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryDirectionControl { Continue, Stop }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryDeleteType {
    Characters, Words, WordEnds, DisplayLines, DisplayLineEnds, Paragraphs, ParagraphEnds, Whitespace,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntryDeleteRequest {
    pub kind: EntryDeleteType, pub count: i32, pub editable: EditableSnapshot, pub presentation: EntryPresentation,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryMovementStep {
    LogicalPositions, VisualPositions, Words, DisplayLines, DisplayLineEnds,
    Paragraphs, ParagraphEnds, Pages, BufferEnds, HorizontalPages,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntryMoveRequest {
    pub step: EntryMovementStep, pub count: i32, pub extend_selection: bool,
    pub resolved_direction: WidgetLayoutDirection, pub editable: EditableSnapshot, pub presentation: EntryPresentation,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryTextActionKind { InsertAtCursor, Backspace }
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntryTextActionRequest { pub kind: EntryTextActionKind, pub text: String, pub source: EditableSnapshot }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryPopupKind { ContextMenu, Touch }
#[derive(Clone)]
pub struct EntryPopupTrigger { pub kind: EntryPopupKind, pub event: Option<GdkEvent> }
pub type EntryPopupProvider = Rc<dyn Fn(&Entry, &EntryPopupTrigger) -> Result<Popover, ToolkitError>>;
pub struct EntryPopupRequest {
    pub entry: Entry, pub popup: OwnedWidget, pub kind: Option<EntryPopupKind>,
    pub trigger_event: Option<GdkEvent>, stopped: Cell<bool>,
}
impl EntryPopupRequest { pub fn stop_emission(&self) { self.stopped.set(true); } }

pub trait EntryClass {
    fn get_text_area_size(&self, entry: &Entry) -> Result<GdkRectangle, ToolkitError> { entry.get_text_area_size_default() }
    fn activate(&self, _entry: &Entry, _event: &EntryActivation) -> bool { false }
    fn text_minimum_width(&self, _entry: &Entry) -> Option<u32> { None }
}

crate::define_property_enum! {
    pub enum EntryProperty {
        Attributes => "attributes", Tabs => "tabs", ActivatesDefault => "activates-default",
        Buffer => "buffer", CapsLockWarning => "caps-lock-warning", CursorPosition => "cursor-position",
        Editable => "editable", ShowEmojiIcon => "show-emoji-icon",
        EnableEmojiCompletion => "enable-emoji-completion", HasFrame => "has-frame",
        InnerBorder => "inner-border", InputHints => "input-hints", InputPurpose => "input-purpose",
        ImModule => "im-module", InvisibleChar => "invisible-char", InvisibleCharSet => "invisible-char-set",
        MaxLength => "max-length", MaxWidthChars => "max-width-chars", OverwriteMode => "overwrite-mode",
        PlaceholderText => "placeholder-text", PopulateAll => "populate-all",
        ProgressFraction => "progress-fraction", ProgressPulseStep => "progress-pulse-step",
        ScrollOffset => "scroll-offset", SelectionBound => "selection-bound", ShadowType => "shadow-type",
        Text => "text", TextLength => "text-length", TruncateMultiline => "truncate-multiline",
        Visibility => "visibility", WidthChars => "width-chars", Xalign => "xalign",
    }
}

const ENTRY_NOTIFY_DETAILS: [&str; 32] = [
    "attributes", "tabs", "activates-default", "buffer", "caps-lock-warning", "cursor-position",
    "editable", "show-emoji-icon", "enable-emoji-completion", "has-frame", "inner-border",
    "input-hints", "input-purpose", "im-module", "invisible-char", "invisible-char-set",
    "max-length", "max-width-chars", "overwrite-mode", "placeholder-text", "populate-all",
    "progress-fraction", "progress-pulse-step", "scroll-offset", "selection-bound", "shadow-type",
    "text", "text-length", "truncate-multiline", "visibility", "width-chars", "xalign",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryPropertyNotification { pub property: EntryProperty }

struct FlagGuard<'a>(&'a Cell<bool>);
impl<'a> FlagGuard<'a> {
    fn enter(flag: &'a Cell<bool>) -> Option<Self> { (!flag.replace(true)).then_some(Self(flag)) }
}
impl Drop for FlagGuard<'_> {
    fn drop(&mut self) { self.0.set(false); }
}

fn emit_handled_in<T>(signal: &HandledSignal<T>, value: &T, ids: &[HandlerId], stopped: &Cell<bool>) {
    signal.emit_in(value, ids, |_, h| { if h { stopped.set(true); } h }, || stopped.get());
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState, editable: EditableModel, class: RefCell<Option<Rc<dyn EntryClass>>>,
    search_owner: RefCell<Option<crate::search_entry::WeakSearchEntry>>, allocation: EntryAllocation,
    display: RefCell<EntryDisplayPolicy>, presentation: Cell<EntryPresentation>,
    presentation_changed: Signal<PropertyChange<EntryPresentation>>,
    attributes: RefCell<Option<LabelAttributes>>, tabs: RefCell<Option<TextTabArray>>,
    shadow_type: Cell<FrameShadowType>, scroll_offset: Cell<i32>, manual_scroll: Cell<bool>,
    recompute_pending: Cell<bool>, recompute_deferrals: Cell<u32>, recompute_wanted: Cell<bool>,
    recomputing: Cell<bool>, styling: Cell<bool>, password_hint: Cell<Option<usize>>,
    password_hint_timer: RefCell<Option<RuntimeTimer>>, input_policy: Cell<EntryInputPolicySnapshot>,
    input_policy_changed: Signal<EntryInputPolicyChange>, input_method: RefCell<Option<EntryInputMethod>>,
    im_module: RefCell<Option<String>>, need_im_reset: Cell<bool>, preedit: RefCell<ImPreedit>,
    preedit_changed: Signal<String>, presentation_epoch: Cell<u64>, overwrite_mode: Cell<bool>,
    activates_default: Cell<bool>, insert_action: HandledSignal<EntryTextActionRequest>,
    delete_from_cursor: HandledSignal<EntryDeleteRequest>, move_cursor: HandledSignal<EntryMoveRequest>,
    emoji_chooser: RefCell<Option<EntryEmojiChooser>>, icon_provider: RefCell<Option<Rc<dyn ImageIconProvider>>>,
    word_defaults: OnceCell<Rc<TextWordDefaults>>, activated: Signal<EntryActivation>,
    activated_after: Signal<EntryActivation>, clipboard: EntryClipboardState,
    progress: Cell<EntryProgressSnapshot>, selecting_on_focus: Cell<bool>,
    suppress_focus_selection: Cell<bool>, grabbing_focus: Cell<bool>, disposing: Cell<bool>,
    blink: EntryCursorBlink, pointer: EntryPointer, text_area: RefCell<Option<EntryInputWindow>>,
    icon_windows: RefCell<EntryIconWindows>, icons: RefCell<EntryIcons>,
    icon_input: Signal<EntryIconEvent>, popup: EntryPopupState, render_error: RefCell<Option<ToolkitError>>,
}

#[derive(Clone)]
pub struct Entry { inner: Rc<Inner> }
crate::impl_rc_handle!(Entry => Inner, inner);
pub type WeakEntry = crate::handle::WeakHandle<Entry>;
type EntryIconAreas = [Option<GdkRectangle>; ENTRY_ICON_COUNT];

impl Entry {
    pub fn connect_input_policy_changed(&self, cb: impl Fn(&EntryInputPolicyChange) + 'static) -> HandlerId { self.inner.input_policy_changed.connect(cb) }
    pub fn disconnect_input_policy_changed(&self, id: HandlerId) -> bool { self.inner.input_policy_changed.disconnect(id) }
    pub fn connect_presentation_changed(&self, cb: impl Fn(&PropertyChange<EntryPresentation>) + 'static) -> HandlerId { self.inner.presentation_changed.connect(cb) }
    pub fn connect_delete_from_cursor(&self, cb: impl Fn(&EntryDeleteRequest) -> bool + 'static) -> HandlerId { self.inner.delete_from_cursor.connect(cb) }
    pub fn connect_move_cursor(&self, cb: impl Fn(&EntryMoveRequest) -> bool + 'static) -> HandlerId { self.inner.move_cursor.connect(cb) }
    pub fn connect_preedit_changed(&self, cb: impl Fn(&String) + 'static) -> HandlerId { self.inner.preedit_changed.connect(cb) }
    pub fn disconnect_preedit_changed(&self, id: HandlerId) -> bool { self.inner.preedit_changed.disconnect(id) }
    pub fn connect_clipboard_completed(&self, cb: impl Fn(&EntryClipboardCompletion) + 'static) -> HandlerId { self.inner.clipboard.completed.connect(cb) }
}

impl Entry {
    pub fn new(text: &str) -> Result<Self, ToolkitError> { Self::with_model_class(EditableModel::new(text)?, |c| c, false) }

    /// Numeric readouts reserve their full width and use one line of fixed font metrics.
    pub(crate) fn numeric_readout(width: i32) -> Result<Self, ToolkitError> {
        let entry = Self::with_model_class(EditableModel::new("")?, |c| c, true)?;
        entry.set_width_chars(width);
        entry.set_alignment(0.5);
        entry.set_has_frame(false);
        entry.widget().get_style_context()?.add_class("numeric-readout").map_err(|_| err(ErrorKind::Style, "entry: readout style"))?;
        Ok(entry)
    }
    pub fn new_lazy() -> Result<Self, ToolkitError> { Self::with_model_class(EditableModel::new_without_buffer(), |c| c, false) }
    pub fn new_with_buffer(buffer: &EditableBuffer) -> Result<Self, ToolkitError> {
        Self::with_model_class(EditableModel::new_with_buffer(buffer)?, |c| c, false)
    }
    // For numeric controls that already reserve the width of their entire range.
    pub(crate) fn with_fixed_metrics(
        text: &str,
        wrap: impl FnOnce(Rc<dyn crate::widget::WidgetClass>) -> Rc<dyn crate::widget::WidgetClass>,
    ) -> Result<Self, ToolkitError> { Self::with_model_class(EditableModel::new(text)?, wrap, true) }

    fn with_model_class(
        editable: EditableModel,
        wrap: impl FnOnce(Rc<dyn crate::widget::WidgetClass>) -> Rc<dyn crate::widget::WidgetClass>,
        fixed_metrics: bool,
    ) -> Result<Self, ToolkitError> {
        let entry = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(wrap(Rc::new(EntryWidgetClass(weak.clone()))), "GtkEntry", "entry"),
                editable, class: RefCell::new(None), search_owner: RefCell::new(None),
                allocation: EntryAllocation::default(), display: RefCell::new(EntryDisplayPolicy::default()),
                presentation: Cell::new(EntryPresentation { text_visible: true, mask_character: DEFAULT_ENTRY_MASK_CHARACTER }),
                presentation_changed: Signal::new(), attributes: RefCell::new(None), tabs: RefCell::new(None),
                shadow_type: Cell::new(FrameShadowType::In), scroll_offset: Cell::new(0), manual_scroll: Cell::new(false),
                recompute_pending: Cell::new(false), recompute_deferrals: Cell::new(0), recompute_wanted: Cell::new(false),
                recomputing: Cell::new(false), styling: Cell::new(false), password_hint: Cell::new(None),
                password_hint_timer: RefCell::new(None), input_policy: Cell::new(EntryInputPolicySnapshot::default()),
                input_policy_changed: Signal::new(), input_method: RefCell::new(None), im_module: RefCell::new(None),
                need_im_reset: Cell::new(false), preedit: RefCell::new(ImPreedit::default()), preedit_changed: Signal::new(),
                presentation_epoch: Cell::new(0), overwrite_mode: Cell::new(false), activates_default: Cell::new(false),
                insert_action: HandledSignal::new(), delete_from_cursor: HandledSignal::new(), move_cursor: HandledSignal::new(),
                emoji_chooser: RefCell::new(None), icon_provider: RefCell::new(None), word_defaults: OnceCell::new(),
                activated: Signal::new(), activated_after: Signal::new(), clipboard: EntryClipboardState::default(),
                progress: Cell::new(EntryProgressSnapshot::default()), selecting_on_focus: Cell::new(false),
                suppress_focus_selection: Cell::new(false), grabbing_focus: Cell::new(false), disposing: Cell::new(false),
                blink: EntryCursorBlink::default(), pointer: EntryPointer::default(), text_area: RefCell::new(None),
                icon_windows: RefCell::new(Default::default()), icons: RefCell::new(EntryIcons::default()),
                icon_input: Signal::new(), popup: EntryPopupState::default(), render_error: RefCell::new(None),
            }),
        };
        entry.editable().set_class(Some(Rc::new(EntryEditableClass(entry.downgrade()))));
        let body = entry.downgrade();
        entry.widget().set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new))?;
        entry.editable_style_context()?;
        let weak = entry.downgrade();
        entry.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(e)) = (c, weak.upgrade()) { e.destroyed(); }
        })?;
        entry.attach_editable_forwarders(fixed_metrics);
        entry.set_input_method(&ImMulticontext::default().context())?;
        let weak = entry.downgrade();
        entry.widget().connect_property_notify(move |ev| {
            if ev.name != "is-focus" || !matches!(ev.value, crate::widget::WidgetPropertyValue::Bool(true)) { return; }
            let Some(e) = weak.upgrade() else { return };
            if e.inner.suppress_focus_selection.get() || e.inner.grabbing_focus.get() { return; }
            let Some(_g) = FlagGuard::enter(&e.inner.selecting_on_focus) else { return };
            if e.widget().setting_boolean("gtk-entry-select-on-focus", true) { e.editable().select_region(0, None); }
        });
        let weak = entry.downgrade();
        entry.widget().connect_size_allocate(move |_| { if let Some(e) = weak.upgrade() { e.recompute(); } })?;
        entry.widget().set_can_focus(true)?;
        entry.install_cursor_blink()?;
        entry.install_key_bindings()?;
        entry.install_pointer_input()?;
        entry.install_drag_destination()?;
        Ok(entry)
    }

    fn destroyed(&self) {
        let _disposing = FlagGuard::enter(&self.inner.disposing);
        self.inner.clipboard.cancel();
        self.release_touch_selection();
        drop(self.inner.password_hint_timer.take());
        drop(self.inner.blink.scheduler.take());
        let mut p = self.inner.progress.get();
        p.activity = None;
        self.inner.progress.set(p);
        for pos in EntryIconPosition::ALL {
            if self.get_icon_storage_type(pos) != ImageStorageType::Empty { self.replace_icon(pos, Image::new()); }
        }
        let editable = &self.inner.editable;
        editable.retire_signal_handlers();
        let _ = editable.assign_endpoint_positions(0, 0);
        if let Ok(buffer) = EditableBuffer::new("") { let _ = editable.replace_buffer(Some(&buffer)); }
        editable.retire_owner();
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn editable(&self) -> EditableModel { self.inner.editable.clone() }
    pub fn downgrade(&self) -> WeakEntry { crate::handle::RcHandle::downgrade(self) }
    pub fn set_class(&self, class: Option<Rc<dyn EntryClass>>) { drop(self.inner.class.replace(class)); }
    fn class(&self) -> Option<Rc<dyn EntryClass>> { self.inner.class.borrow().clone() }
    fn error_bell(&self) { let _ = self.widget().request_error_bell(); }
    fn ensure_live(&self) -> Result<(), ToolkitError> { self.inner.widget.ensure_live() }
    fn ensure_interactive(&self) -> Result<(), ToolkitError> { self.inner.widget.ensure_interactive() }
    fn write_refused(&self) -> bool { self.widget().is_destroyed() && !self.inner.disposing.get() }
    fn ensure_writable(&self) -> Result<(), ToolkitError> {
        if self.write_refused() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")); }
        Ok(())
    }
    fn ensure_editing_interactive(&self) -> Result<(), ToolkitError> {
        self.ensure_interactive()?;
        self.get_buffer()?;
        self.ensure_interactive()
    }

    pub(crate) fn bind_search_owner(&self, owner: &crate::search_entry::SearchEntry) -> Result<(), ToolkitError> {
        if !self.widget().shares_state_with(&owner.widget()) {
            return Err(err(ErrorKind::InvalidProperty, "entry: invalid property"));
        }
        self.inner.search_owner.replace(Some(owner.downgrade()));
        Ok(())
    }
    pub(crate) fn search_owner(&self) -> Option<crate::search_entry::SearchEntry> {
        self.inner.search_owner.borrow().clone().and_then(|o| o.upgrade())
    }

    fn attach_editable_forwarders(&self, fixed_metrics: bool) {
        let weak = self.downgrade();
        self.editable().connect_change(move |ev| {
            let Some(e) = weak.upgrade() else { return };
            let editable_prop = e.editable().editable_property_delivery() && ev.kind == EditableChangeKind::EditableChanged;
            let (before, after) = (&ev.before, &ev.after);
            if !editable_prop {
                let _ = if !fixed_metrics && before.text != after.text { e.widget().queue_resize_and_draw() } else { e.widget().queue_draw() };
            }
            let canon = e.editable().canonical_buffer_delivery();
            for (changed, prop) in [
                (!canon && before.text != after.text, EntryProperty::Text),
                (!canon && before.character_count != after.character_count, EntryProperty::TextLength),
                (before.cursor != after.cursor, EntryProperty::CursorPosition),
                (before.selection_anchor != after.selection_anchor, EntryProperty::SelectionBound),
                (!editable_prop && before.editable != after.editable, EntryProperty::Editable),
            ] { if changed { e.notify_property(prop); } }
            match ev.kind {
                EditableChangeKind::Inserted { position, characters } => e.note_password_hint(position, characters),
                EditableChangeKind::Deleted(_) => { e.update_primary_selection(); e.clear_password_hint(); }
                _ => {}
            }
            let moved = before.cursor != after.cursor || before.selection_anchor != after.selection_anchor;
            if ev.kind == EditableChangeKind::BufferTextNotified && before.text != after.text {
                e.inner.recompute_wanted.set(true);
            } else if moved || before.text != after.text || ev.kind == EditableChangeKind::BufferReplaced {
                e.request_recompute();
            }
        });
        let weak = self.downgrade();
        self.editable().connect_buffer_notify(move |prop| {
            let Some(e) = weak.upgrade() else { return };
            match prop {
                EditableBufferProperty::Text => e.notify_property(EntryProperty::Text),
                EditableBufferProperty::Length => e.notify_property(EntryProperty::TextLength),
                EditableBufferProperty::MaxLength => {}
            }
        });
        let weak = self.downgrade();
        self.editable().connect_buffer_edited(move || { if let Some(e) = weak.upgrade() { e.flush_recompute(); } });
        let weak = self.downgrade();
        self.editable().connect_max_length_changed(move |_| { if let Some(e) = weak.upgrade() { e.notify_property(EntryProperty::MaxLength); } });
        let weak = self.downgrade();
        self.editable().connect_buffer_replaced(move |_| {
            if let Some(e) = weak.upgrade() { e.inner.clipboard.cancel(); e.notify_property(EntryProperty::Buffer); }
        });
    }

    fn notify_property(&self, property: EntryProperty) { self.widget().notify_property(property.name()); }

    pub fn connect_property_notify(&self, callback: impl Fn(&EntryPropertyNotification) + 'static) -> HandlerId {
        self.widget().connect_notify_details(&ENTRY_NOTIFY_DETAILS, move |ev| {
            if let Some(property) = EntryProperty::from_name(ev.name) { callback(&EntryPropertyNotification { property }); }
        })
    }
    pub fn disconnect_property_notify(&self, handler: HandlerId) -> bool { self.widget().disconnect_notify(handler) }

    pub fn set_shadow_type(&self, shadow: FrameShadowType) {
        if !self.write_refused() && self.inner.shadow_type.replace(shadow) != shadow {
            self.notify_property(EntryProperty::ShadowType);
        }
    }

    pub(crate) fn input_policy_snapshot(&self) -> EntryInputPolicySnapshot { self.inner.input_policy.get() }
    pub fn get_input_purpose(&self) -> EntryInputPurpose { self.inner.input_policy.get().purpose }
    pub fn get_input_hints(&self) -> EntryInputHints { self.inner.input_policy.get().hints }
    pub fn set_input_purpose(&self, purpose: EntryInputPurpose) {
        self.commit_input_policy(EntryInputPolicyChangeKind::Purpose, |p| p.purpose = purpose);
    }
    pub fn set_input_hints(&self, hints: EntryInputHints) {
        self.commit_input_policy(EntryInputPolicyChangeKind::Hints, |p| p.hints = hints);
    }

    fn commit_input_policy(&self, kind: EntryInputPolicyChangeKind, update: impl FnOnce(&mut EntryInputPolicySnapshot)) {
        if self.write_refused() { return; }
        let before = self.inner.input_policy.get();
        let mut after = before;
        update(&mut after);
        if before == after { return; }
        self.inner.input_policy.set(after);
        self.notify_property(match kind {
            EntryInputPolicyChangeKind::Purpose => EntryProperty::InputPurpose,
            EntryInputPolicyChangeKind::Hints => EntryProperty::InputHints,
            EntryInputPolicyChangeKind::CapsLockWarning => EntryProperty::CapsLockWarning,
        });
        self.inner.input_policy_changed.emit(&EntryInputPolicyChange { kind, before, after });
    }

    pub fn display_policy(&self) -> EntryDisplayPolicy { self.inner.display.borrow().clone() }
    pub fn placeholder_text(&self) -> Option<String> { self.inner.display.borrow().placeholder_text.clone() }
    pub fn alignment(&self) -> f32 { self.inner.display.borrow().xalign }
    pub fn width_chars(&self) -> i32 { self.inner.display.borrow().width_chars }
    pub fn max_width_chars(&self) -> i32 { self.inner.display.borrow().max_width_chars }
    pub fn has_frame(&self) -> bool { self.inner.display.borrow().has_frame }

    pub fn set_placeholder_text(&self, text: Option<&str>) -> Result<(), ToolkitError> {
        if text.is_some_and(|t| t.contains('\0')) { return Err(nul_err()); }
        self.commit_display(EntryProperty::PlaceholderText, |p| p.placeholder_text = text.map(str::to_owned));
        Ok(())
    }
    pub fn set_alignment(&self, alignment: f32) {
        let a = crate::widget::clamp_unit_f32(alignment);
        self.commit_display(EntryProperty::Xalign, |p| p.xalign = a);
    }
    pub fn set_width_chars(&self, width: i32) { self.commit_display(EntryProperty::WidthChars, |p| p.width_chars = width); }
    pub fn set_max_width_chars(&self, width: i32) { self.commit_display(EntryProperty::MaxWidthChars, |p| p.max_width_chars = width); }
    pub fn set_has_frame(&self, framed: bool) { self.commit_display(EntryProperty::HasFrame, |p| p.has_frame = framed); }

    fn commit_display(&self, prop: EntryProperty, edit: impl FnOnce(&mut EntryDisplayPolicy)) {
        if self.write_refused() { return; }
        let prev = self.display_policy();
        let mut cur = prev.clone();
        edit(&mut cur);
        if prev == cur { return; }
        self.inner.display.replace(cur);
        let _ = match prop {
            EntryProperty::Xalign => self.widget().queue_draw(),
            EntryProperty::WidthChars | EntryProperty::MaxWidthChars => self.widget().queue_resize(),
            _ => self.widget().queue_resize_and_draw(),
        };
        if matches!(prop, EntryProperty::Xalign | EntryProperty::PlaceholderText) { self.recompute(); }
        self.notify_property(prop);
    }

    pub fn presentation(&self) -> EntryPresentation { self.inner.presentation.get() }
    pub fn set_presentation(&self, presentation: EntryPresentation) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if presentation.mask_character == '\0' || presentation.mask_character.is_control() {
            return Err(err(ErrorKind::InvalidArgument, "entry: invalid mask"));
        }
        self.commit_presentation(presentation);
        Ok(())
    }

    fn commit_presentation(&self, current: EntryPresentation) {
        if self.write_refused() { return; }
        let previous = self.inner.presentation.replace(current);
        if previous != current { self.announce_presentation(previous, current); }
    }

    fn announce_presentation(&self, previous: EntryPresentation, current: EntryPresentation) {
        self.advance_presentation_epoch();
        if previous.text_visible != current.text_visible { self.notify_property(EntryProperty::Visibility); }
        if previous.mask_character != current.mask_character { self.notify_property(EntryProperty::InvisibleChar); }
        let _ = self.widget().queue_resize_and_draw();
        self.request_recompute();
        self.inner.presentation_changed.emit(&PropertyChange { previous, current });
    }

    pub fn display_text(&self) -> String {
        let p = self.presentation();
        if p.text_visible { self.inner.editable.text() }
        else if p.mask_character == '\0' { String::new() }
        else { self.masked_text(p.mask_character) }
    }

    fn masked_text(&self, mask: char) -> String {
        let hint = self.inner.password_hint.get();
        self.inner.editable.text().chars().enumerate().map(|(i, c)| if Some(i) == hint { c } else { mask }).collect()
    }

    fn note_password_hint(&self, position: usize, characters: usize) {
        if characters != 1 || self.presentation().text_visible { return; }
        let timeout = self.widget().setting_integer("gtk-entry-password-hint-timeout", 0);
        let (Ok(timeout @ 1..), Some(service)) = (u64::try_from(timeout), self.timing_service()) else { return };
        let weak = self.downgrade();
        if let Ok(timer) = service.timeout(timeout, move || {
            if let Some(e) = weak.upgrade() { e.inner.password_hint.set(None); e.recompute(); }
        }) {
            self.inner.password_hint.set(Some(position));
            drop(self.inner.password_hint_timer.replace(Some(timer)));
        }
    }

    fn clear_password_hint(&self) {
        if !self.presentation().text_visible {
            self.inner.password_hint.set(None);
            drop(self.inner.password_hint_timer.take());
        }
    }

    pub(crate) fn timing_service(&self) -> Option<RuntimeTimingService> {
        self.inner.blink.scheduler.borrow().as_ref().and_then(|b| b.timing_service().upgrade())
            .or_else(|| self.widget().timer_event_runtime().ok()??.timing_service()?.upgrade())
    }

    pub fn get_visibility(&self) -> bool { self.presentation().text_visible }
    pub fn set_visibility(&self, visible: bool) {
        self.commit_presentation(EntryPresentation { text_visible: visible, ..self.presentation() });
    }

    fn find_invisible_char(&self) -> Option<char> {
        let ctx = self.editable_style_context().ok()?;
        let desc = ctx.get_font_for_render(ctx.get_state()).ok()??;
        let font = self.widget().effective_font_map().ok()??.resolve(&desc).ok()?.font();
        Some(ENTRY_INVISIBLE_CANDIDATES.into_iter()
            .find(|&c| matches!(font.glyph_for_char(c), Ok(Some(_))))
            .unwrap_or(ENTRY_FALLBACK_INVISIBLE_CHAR))
    }

    fn update_cached_style_values(&self) {
        if let Some(c) = self.find_invisible_char() {
            let prev = self.presentation();
            if prev.mask_character != c {
                let cur = EntryPresentation { mask_character: c, ..prev };
                self.inner.presentation.set(cur);
                self.announce_presentation(prev, cur);
            }
        }
    }

    fn overwrite_mode(&self) -> bool { self.inner.overwrite_mode.get() }
    pub fn activates_default(&self) -> bool { self.inner.activates_default.get() }
    pub fn set_activates_default(&self, activates: bool) {
        if !self.write_refused() && self.inner.activates_default.replace(activates) != activates {
            self.notify_property(EntryProperty::ActivatesDefault);
        }
    }

    pub fn get_attributes(&self) -> Option<LabelAttributes> { self.inner.attributes.borrow().clone() }
    pub fn get_tabs(&self) -> Option<TextTabArray> { self.inner.tabs.borrow().clone() }
    pub fn set_attributes(&self, attributes: Option<&LabelAttributes>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        drop(self.inner.attributes.replace(attributes.cloned()));
        self.text_style_changed(EntryProperty::Attributes)
    }
    pub fn set_tabs(&self, tabs: Option<&TextTabArray>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        drop(self.inner.tabs.replace(tabs.cloned()));
        self.text_style_changed(EntryProperty::Tabs)
    }
    fn text_style_changed(&self, prop: EntryProperty) -> Result<(), ToolkitError> {
        self.notify_property(prop);
        self.recompute();
        self.widget().queue_resize_and_draw()
    }
}

struct EntryEditableClass(WeakEntry);
impl EntryEditableClass {
    fn endpoint(&self, model: &EditableModel, request: EditableEndpointRequest) {
        let Some(entry) = self.0.upgrade() else {
            match request {
                EditableEndpointRequest::Position(p) => { model.set_position_default(p); }
                EditableEndpointRequest::Selection { start, end } => { model.select_region_default(start, end); }
                EditableEndpointRequest::SelectionSigned { start, end } => { model.select_region_signed_default(start, end); }
            }
            return;
        };
        let _ = entry.set_positions(model, request);
    }
}

impl crate::editable::EditableClass for EntryEditableClass {
    fn set_position(&self, m: &EditableModel, p: Option<usize>) { self.endpoint(m, EditableEndpointRequest::Position(p)); }
    fn set_selection_bounds(&self, m: &EditableModel, start: usize, end: Option<usize>) { self.endpoint(m, EditableEndpointRequest::Selection { start, end }); }
    fn set_selection_bounds_signed(&self, m: &EditableModel, start: i32, end: i32) { self.endpoint(m, EditableEndpointRequest::SelectionSigned { start, end }); }
    fn set_editable(&self, m: &EditableModel, editable: bool) {
        match self.0.upgrade() { Some(e) => { let _ = e.set_editable_default(m, editable); } None => { m.set_editable_default(editable); } }
    }
    fn insert_text(&self, m: &EditableModel, position: usize, text: &str) -> Result<usize, ToolkitError> {
        let Some(e) = self.0.upgrade() else { return m.insert_text_default(position, text); };
        let end = e.buffer_phase(m, || m.insert_text_default(position, text))?;
        if end.saturating_sub(position) != text.chars().count() { e.error_bell(); }
        Ok(end)
    }
    fn delete_text(&self, m: &EditableModel, start: usize, end: Option<usize>) -> Result<(), ToolkitError> {
        match self.0.upgrade() { Some(e) => e.buffer_phase(m, || m.delete_text_default(start, end)), None => m.delete_text_default(start, end) }
    }
}

impl Entry {
    pub fn peek_buffer(&self) -> Option<EditableBuffer> { self.inner.editable.peek_buffer() }
    pub fn get_buffer(&self) -> Result<EditableBuffer, ToolkitError> {
        if let Some(b) = self.peek_buffer() { return Ok(b); }
        self.set_buffer_optional(Some(&EditableBuffer::new("")?))?;
        self.inner.editable.buffer()
    }
    pub fn set_buffer(&self, buffer: &EditableBuffer) -> Result<(), ToolkitError> { self.set_buffer_optional(Some(buffer)) }
    pub fn set_buffer_optional(&self, buffer: Option<&EditableBuffer>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.deferring_recompute(|| self.set_buffer_now(buffer))
    }

    fn set_buffer_now(&self, buffer: Option<&EditableBuffer>) -> Result<(), ToolkitError> {
        {
            let _freeze = self.widget().freeze_notify();
            for p in [
                EntryProperty::Buffer, EntryProperty::Text, EntryProperty::TextLength,
                EntryProperty::MaxLength, EntryProperty::Visibility,
                EntryProperty::InvisibleChar, EntryProperty::InvisibleCharSet,
            ] { self.notify_property(p); }
            self.inner.editable.replace_buffer_checked(buffer)?;
        }
        if self.peek_buffer().is_none() { return self.set_buffer_now(Some(&EditableBuffer::new("")?)); }
        self.inner.editable.set_position(Some(0));
        self.inner.recompute_wanted.set(true);
        Ok(())
    }

    pub fn get_text(&self) -> Result<String, ToolkitError> { Ok(self.get_buffer()?.text()) }
    pub fn get_max_length(&self) -> Result<usize, ToolkitError> { Ok(self.get_buffer()?.get_max_length()) }
    pub fn set_max_length(&self, maximum: i32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.get_buffer()?.set_max_length_clamped(maximum);
        Ok(())
    }
    pub fn connect_max_length_changed(&self, cb: impl Fn(&EditableChange) + 'static) -> HandlerId {
        self.inner.editable.connect_max_length_changed(cb)
    }
    pub fn disconnect_max_length_changed(&self, id: HandlerId) -> bool {
        self.inner.editable.disconnect_max_length_changed(id)
    }

    fn buffer_phase<T>(&self, model: &EditableModel, phase: impl FnOnce() -> Result<T, ToolkitError>) -> Result<T, ToolkitError> {
        let _changed = model.freeze_text_changed();
        let _freeze = self.widget().freeze_notify();
        let result = phase();
        self.flush_recompute();
        result
    }

    pub fn set_text(&self, text: &str) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if text.contains('\0') { return Err(nul_err()); }
        if self.get_buffer()?.text() == text { return Ok(()); }
        let _changed = self.editable().freeze_text_changed();
        let _freeze = self.widget().freeze_notify();
        self.editable().delete_text(0, None)?;
        self.editable().insert_text(0, text)?;
        Ok(())
    }

    fn set_positions(&self, model: &EditableModel, request: EditableEndpointRequest) -> Result<(), ToolkitError> {
        let len = model.buffer()?.length();
        let clamp = |v: usize| v.min(len);
        let signed = |v: i32| usize::try_from(v).map_or(len, clamp);
        let (cursor, anchor) = match request {
            EditableEndpointRequest::Position(p) => { let p = clamp(p.unwrap_or(len)); (p, p) }
            EditableEndpointRequest::Selection { start, end } => (clamp(end.unwrap_or(len)), clamp(start)),
            EditableEndpointRequest::SelectionSigned { start, end } => (signed(end), signed(start)),
        };
        let cur = model.snapshot();
        let unchanged = cur.cursor == cursor && cur.selection_anchor == anchor;
        let is_pos = matches!(request, EditableEndpointRequest::Position(_));
        if is_pos && unchanged { return Ok(()); }
        self.reset_im_context()?;
        self.deferring_recompute(|| {
            let _freeze = self.widget().freeze_notify();
            model.assign_endpoint_positions(cursor, anchor)
        })?;
        if !unchanged { self.widget().queue_draw()?; }
        if !is_pos { self.update_primary_selection(); }
        Ok(())
    }

    fn set_editable_default(&self, model: &EditableModel, editable: bool) -> Result<(), ToolkitError> {
        let _freeze = self.widget().freeze_notify();
        if model.get_editable() == editable { model.set_editable_default(editable); return Ok(()); }
        if !editable {
            self.reset_im_context()?;
            if self.widget().has_focus() { self.input_method_effect(|c| c.focus_out())?; }
            drop(self.inner.preedit.take());
        }
        let style = self.editable_style_context()?;
        if !editable { style.add_class(ENTRY_READ_ONLY_STYLE_CLASS).map_err(|_| err(ErrorKind::Style, "entry: style"))?; }
        else { style.remove_class(ENTRY_READ_ONLY_STYLE_CLASS); }
        let event = model.commit_editable(editable)?;
        let focus = if editable && self.widget().has_focus() { self.input_method_effect(|c| c.focus_in()) } else { Ok(()) };
        model.publish_editable(&event, true);
        self.notify_property(EntryProperty::Editable);
        if !self.widget().is_destroyed() { self.widget().queue_draw()?; }
        focus
    }

    pub fn insert_at_cursor(&self, text: &str) -> Result<(), ToolkitError> {
        self.ensure_editing_interactive()?;
        if text.contains('\0') { return Err(nul_err()); }
        let req = EntryTextActionRequest { kind: EntryTextActionKind::InsertAtCursor, text: text.to_owned(), source: self.editable().snapshot() };
        let stopped = Cell::new(false);
        emit_handled_in(&self.inner.insert_action, &req, &self.inner.insert_action.snapshot_ids(), &stopped);
        if stopped.get() { Ok(()) } else { self.insert_at_cursor_default(text) }
    }
    pub fn backspace(&self) -> Result<(), ToolkitError> {
        self.ensure_editing_interactive()?;
        self.backspace_default()
    }
    crate::signal_methods! { pub connect_ret connect_insert_at_cursor(&EntryTextActionRequest, bool) => [inner.insert_action]; }

    pub(crate) fn insert_at_cursor_default(&self, text: &str) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if text.contains('\0') { return Err(nul_err()); }
        let editable = self.editable();
        if !editable.get_editable() { return Ok(()); }
        let pos = editable.get_position();
        self.reset_im_context()?;
        let pos = editable.insert_text(pos, text)?;
        editable.set_position(Some(pos));
        Ok(())
    }

    pub(crate) fn backspace_default(&self) -> Result<(), ToolkitError> {
        self.ensure_editing_interactive()?;
        self.reset_im_context()?;
        let before = self.editable().snapshot();
        if !before.editable { self.error_bell(); return Err(ro_err()); }
        if !before.selection_bounds().is_empty() { return self.editable().delete_selection(); }
        let prev = self.move_logically(&before, before.cursor, -1)?;
        if prev >= before.cursor { self.error_bell(); return self.pend_cursor_blink(); }
        let mut prefix = None;
        if self.presentation().text_visible {
            let map = TextCursorMap::for_gtk_paragraph(&before.text, MAX_EDITABLE_CHARACTERS)
                .map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry: cursor boundary: {e:?}")))?;
            if map.backspace_deletes_character(before.cursor)
                .map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry: cursor boundary: {e:?}")))?
            {
                let range = scalar_byte(&before.text, prev)..scalar_byte(&before.text, before.cursor);
                let mut norm = crate::unicode_normalization::normalize(&before.text[range], crate::unicode_normalization::NormalizationForm::Nfd);
                norm.pop();
                prefix = Some(norm).filter(|p| !p.is_empty());
            }
        }
        let editable = self.editable();
        editable.delete_text(prev, Some(before.cursor))?;
        if let Some(p) = prefix {
            let pos = editable.insert_text(editable.get_position(), &p)?;
            editable.set_position(Some(pos));
        }
        self.pend_cursor_blink()
    }

    pub fn commit_text(&self, text: &str) -> Result<(), ToolkitError> {
        if text.contains('\0') { return Err(nul_err()); }
        self.ensure_editing_interactive()?;
        self.commit_text_prepared(text)
    }

    pub(crate) fn commit_input_method_text(&self, text: &str) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if text.contains('\0') { return Err(nul_err()); }
        self.get_buffer()?;
        self.commit_text_prepared(text)
    }

    fn commit_text_prepared(&self, text: &str) -> Result<(), ToolkitError> {
        let cur = self.inner.editable.snapshot();
        if !cur.editable { return Err(ro_err()); }
        self.inner.need_im_reset.set(false);
        let overwrite_end = if self.overwrite_mode() && cur.cursor == cur.selection_anchor && cur.cursor < cur.character_count {
            let end = if self.presentation().text_visible { entry_cursor_boundary(&cur, 1)? } else { cur.cursor + 1 };
            if end <= cur.cursor || end > cur.character_count {
                return Err(err(ErrorKind::InvalidArgument, "entry: invalid cursor boundary"));
            }
            Some(end)
        } else { None };
        let model = &self.inner.editable;
        let sel = cur.selection_bounds();
        if !sel.is_empty() { model.delete_text(sel.start, Some(sel.end))?; }
        else if let Some(end) = overwrite_end { model.delete_text(cur.cursor, Some(end))?; }
        let end = model.insert_text(model.get_position(), text)?;
        model.set_position(Some(end));
        Ok(())
    }

    pub fn replace_selection(&self, text: &str) -> Result<(), ToolkitError> {
        if text.contains('\0') { return Err(nul_err()); }
        self.ensure_editing_interactive()?;
        self.inner.editable.replace_selection(text)
    }
    pub fn delete_forward(&self) -> Result<(), ToolkitError> {
        self.ensure_editing_interactive()?;
        self.inner.editable.delete_forward()
    }

    pub fn move_cursor(&self, movement: EntryCursorMovement, extend: bool) -> Result<(), ToolkitError> {
        self.ensure_editing_interactive()?;
        let cur = self.inner.editable.snapshot();
        let sel = cur.selection_bounds();
        let step = |n: i64| if self.presentation().text_visible { entry_cursor_boundary(&cur, n) } else { Ok(clamp_scalar(&cur, n)) };
        let cursor = match movement {
            EntryCursorMovement::Backward if !extend && !sel.is_empty() => sel.start,
            EntryCursorMovement::Forward if !extend && !sel.is_empty() => sel.end,
            EntryCursorMovement::Backward => step(-1)?,
            EntryCursorMovement::Forward => step(1)?,
            EntryCursorMovement::Start => 0,
            EntryCursorMovement::End => cur.character_count,
        };
        self.move_endpoints(&cur, cursor, extend);
        Ok(())
    }

    fn move_endpoints(&self, cur: &EditableSnapshot, cursor: usize, extend: bool) {
        if extend { self.inner.editable.select_region(cur.selection_anchor, Some(cursor)); }
        else { self.inner.editable.set_position(Some(cursor)); }
    }

    pub fn select_all(&self) -> Result<(), ToolkitError> {
        self.ensure_editing_interactive()?;
        self.inner.editable.select_region(0, None);
        Ok(())
    }

    pub fn delete_from_cursor(&self, kind: EntryDeleteType, count: i32) -> Result<(), ToolkitError> {
        self.ensure_editing_interactive()?;
        let req = EntryDeleteRequest { kind, count, editable: self.editable().snapshot(), presentation: self.presentation() };
        if self.inner.delete_from_cursor.emit_handled(&req).is_some() { return Ok(()); }
        self.ensure_interactive()?;
        self.delete_default(kind, count)
    }

    fn delete_default(&self, kind: EntryDeleteType, count: i32) -> Result<(), ToolkitError> {
        self.reset_im_context()?;
        let before = self.inner.editable.snapshot();
        if !before.editable { self.error_bell(); return Err(ro_err()); }
        if !before.selection_bounds().is_empty() { return self.inner.editable.delete_selection(); }
        let c = before.cursor;
        let (start, end) = match kind {
            EntryDeleteType::Characters => { let e = self.move_logically(&before, c, i64::from(count))?; (c.min(e), c.max(e)) }
            EntryDeleteType::Words | EntryDeleteType::WordEnds => {
                let words = self.word_map(&before)?;
                let (mut s, mut e) = (c, c);
                if kind == EntryDeleteType::Words && count < 0 { e = words.forward(words.backward(e)); }
                else if kind == EntryDeleteType::Words && count > 0 { s = words.backward(words.forward(s)); }
                (words.repeat(s, count.min(0)), words.repeat(e, count.max(0)))
            }
            EntryDeleteType::DisplayLineEnds | EntryDeleteType::ParagraphEnds if count < 0 => (0, c),
            EntryDeleteType::DisplayLineEnds | EntryDeleteType::ParagraphEnds => (c, before.character_count),
            EntryDeleteType::DisplayLines | EntryDeleteType::Paragraphs => (0, before.character_count),
            EntryDeleteType::Whitespace => self.whitespace_around(&before),
        };
        if start != end || kind != EntryDeleteType::Whitespace { self.inner.editable.delete_text(start, Some(end))?; }
        if self.inner.editable.snapshot().text.len() == before.text.len() { self.error_bell(); }
        self.pend_cursor_blink()
    }

    pub fn move_cursor_action(
        &self, step: EntryMovementStep, count: i32, extend_selection: bool, resolved_direction: WidgetLayoutDirection,
    ) -> Result<(), ToolkitError> {
        self.ensure_editing_interactive()?;
        let req = EntryMoveRequest { step, count, extend_selection, resolved_direction, editable: self.editable().snapshot(), presentation: self.presentation() };
        if self.inner.move_cursor.emit_handled(&req).is_some() { return Ok(()); }
        self.ensure_interactive()?;
        self.move_default(step, count, extend_selection, resolved_direction)
    }

    fn move_default(
        &self, step: EntryMovementStep, count: i32, extend_selection: bool, resolved_direction: WidgetLayoutDirection,
    ) -> Result<(), ToolkitError> {
        use EntryMovementStep as S;
        self.reset_im_context()?;
        let cur = self.inner.editable.snapshot();
        let (low, high) = (cur.cursor.min(cur.selection_anchor), cur.cursor.max(cur.selection_anchor));
        let word_count = if resolved_direction == WidgetLayoutDirection::RightToLeft { -i64::from(count) } else { i64::from(count) };
        let ends = if count < 0 { 0 } else { cur.character_count };
        let mut bell = false;
        let cursor = if cur.cursor != cur.selection_anchor && !extend_selection {
            match step {
                S::VisualPositions => {
                    let (vis, rtl) = self.visual_clusters(&cur)?;
                    let (cx, bx) = (Self::visual_boundary(&vis, rtl, cur.cursor), Self::visual_boundary(&vis, rtl, cur.selection_anchor));
                    let keep = if count <= 0 { cx < bx } else { cx > bx };
                    if keep { cur.cursor } else { cur.selection_anchor }
                }
                S::Words if word_count < 0 => low,
                S::LogicalPositions if count < 0 => low,
                S::Words | S::LogicalPositions => high,
                S::DisplayLineEnds | S::ParagraphEnds | S::BufferEnds => ends,
                S::DisplayLines | S::Paragraphs | S::Pages | S::HorizontalPages => cur.cursor,
            }
        } else {
            match step {
                S::LogicalPositions => self.move_logically(&cur, cur.cursor, i64::from(count))?,
                S::VisualPositions => {
                    let c = self.move_visually(&cur, count)?;
                    if c == cur.cursor { if extend_selection { bell = true; } else { self.navigate_from_failed_move(count)?; } }
                    c
                }
                S::Words => {
                    let steps = if resolved_direction == WidgetLayoutDirection::RightToLeft { count.saturating_neg() } else { count };
                    let c = self.word_map(&cur)?.repeat(cur.cursor, steps);
                    bell = c == cur.cursor;
                    c
                }
                S::DisplayLineEnds | S::ParagraphEnds | S::BufferEnds => { bell = ends == cur.cursor; ends }
                S::DisplayLines | S::Paragraphs | S::Pages | S::HorizontalPages => cur.cursor,
            }
        };
        if bell { self.error_bell(); }
        self.move_endpoints(&cur, cursor, extend_selection);
        self.pend_cursor_blink()
    }

    pub fn toggle_overwrite(&self) -> Result<(), ToolkitError> {
        self.ensure_interactive()?;
        self.inner.overwrite_mode.set(!self.overwrite_mode());
        Ok(())
    }

    pub fn toggle_direction(&self) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let next = if self.widget().direction() == WidgetLayoutDirection::LeftToRight { WidgetLayoutDirection::RightToLeft } else { WidgetLayoutDirection::LeftToRight };
        self.widget().set_direction(Some(next))
    }

    pub fn activate(&self) -> Result<(), ToolkitError> {
        let ev = EntryActivation { editable: self.inner.editable.snapshot(), presentation: self.presentation() };
        let (n_ids, a_ids) = (self.inner.activated.snapshot_ids(), self.inner.activated_after.snapshot_ids());
        self.inner.activated.emit_in(&ev, &n_ids, |_, ()| false, || false);
        let res = if self.class().is_some_and(|c| c.activate(self, &ev)) { Ok(()) } else { self.activate_default() };
        self.inner.activated_after.emit_in(&ev, &a_ids, |_, ()| false, || false);
        res
    }

    pub(crate) fn activate_default(&self) -> Result<(), ToolkitError> {
        if !self.activates_default() { return Ok(()); }
        self.ensure_live()?;
        let Some(window) = self.widget().containing_window()? else { return Ok(()); };
        let default = window.get_default_widget();
        let is_entry = |s: &WidgetState| s.shares_state_with(&self.widget());
        let default_is_entry = default.as_ref().is_some_and(|s| is_entry(&s.widget_state()));
        let focus_is_entry = window.get_focus().is_some_and(|s| is_entry(&s.widget_state()));
        let default_sensitive = default.as_ref().is_some_and(|s| s.widget_state().is_sensitive());
        if !default_is_entry && (!focus_is_entry || default_sensitive) {
            let _ = window.activate_reported(crate::window::WindowActivationKind::Default);
        }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_activate(&EntryActivation) => [inner.activated];
        pub connect connect_activate_after(&EntryActivation) => [inner.activated_after];
    }
    pub fn disconnect_activate(&self, id: HandlerId) -> bool {
        self.inner.activated.disconnect(id) || self.inner.activated_after.disconnect(id)
    }

    pub(crate) fn progress_snapshot(&self) -> EntryProgressSnapshot { self.inner.progress.get() }
    pub fn get_progress_fraction(&self) -> f64 { self.inner.progress.get().fraction }
    pub fn get_progress_pulse_step(&self) -> f64 { self.inner.progress.get().pulse_step }

    pub fn set_progress_fraction(&self, fraction: f64) {
        if self.write_refused() { return; }
        let fraction = crate::widget::clamp_unit_f64(fraction);
        let mut s = self.inner.progress.get();
        if s.activity.is_some() || s.fraction != fraction {
            s.activity = None;
            s.fraction = fraction;
            self.inner.progress.set(s);
            let _ = self.widget().queue_allocate();
            let _ = self.widget().queue_draw();
            self.notify_property(EntryProperty::ProgressFraction);
        }
    }

    pub fn set_progress_pulse_step(&self, step: f64) {
        if self.write_refused() { return; }
        let step = crate::widget::clamp_unit_f64(step);
        let mut s = self.inner.progress.get();
        if s.pulse_step != step {
            s.pulse_step = step;
            self.inner.progress.set(s);
            self.notify_property(EntryProperty::ProgressPulseStep);
        }
    }
}

fn entry_cursor_boundary(source: &EditableSnapshot, count: i64) -> Result<usize, ToolkitError> {
    TextCursorMap::for_gtk_paragraph(&source.text, MAX_EDITABLE_CHARACTERS)
        .and_then(|m| m.move_cursor(source.cursor, count)).map(|b| b.scalar_offset)
        .map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry: cursor boundary: {e:?}")))
}

fn clamp_scalar(source: &EditableSnapshot, count: i64) -> usize {
    (source.cursor as i64 + count).clamp(0, source.character_count as i64) as usize
}

#[derive(Default)]
struct EntryCursorBlink {
    scheduler: RefCell<Option<CursorBlink>>,
    inherited: RefCell<Option<WeakRuntimeTimingService>>,
    explicit: Cell<bool>,
    hidden: Cell<bool>,
    controller: RefCell<Option<EventController>>,
}

struct EntryBlinkController(WeakEntry);
impl EventControllerClass for EntryBlinkController {
    fn set_runtime_timing(&self, _: &EventController, service: WeakRuntimeTimingService) -> Result<(), ControllerError> {
        if let Some(e) = self.0.upgrade() { let _ = e.bind_cursor_blink_service(service); }
        Ok(())
    }
}

impl Entry {
    fn install_cursor_blink(&self) -> Result<(), ToolkitError> {
        let weak = self.downgrade();
        self.widget().connect_settings_changed(move |_| { if let Some(e) = weak.upgrade() { let _ = e.refresh_cursor_blink(); } })?;
        let weak = self.downgrade();
        self.widget().connect_property_notify(move |ev| {
            if !matches!(ev.name, "has-focus" | "is-focus") { return; }
            if let Some(e) = weak.upgrade() {
                if ev.name == "has-focus" {
                    if e.widget().has_focus() { e.reset_blink_time(); } else { e.dismiss_touch_selection(); }
                }
                let _ = e.refresh_cursor_blink();
                let _ = e.widget().queue_draw();
            }
        });
        let weak = self.downgrade();
        self.editable().connect_change(move |_| { if let Some(e) = weak.upgrade() { let _ = e.refresh_cursor_blink(); } });
        let ctrl = EventController::with_class(&self.widget(), Rc::new(EntryBlinkController(self.downgrade())))
            .map_err(|_| err(ErrorKind::InvalidArgument, "entry: blink controller"))?;
        self.inner.blink.controller.replace(Some(ctrl));
        self.refresh_cursor_blink()
    }

    fn blink_callback(&self) -> impl Fn(CursorBlinkSnapshot) + 'static {
        let weak = self.downgrade();
        move |s| { if let Some(e) = weak.upgrade().filter(|e| !e.widget().is_destroyed()) { e.publish_cursor_phase(s.visible); } }
    }

    fn publish_cursor_phase(&self, visible: bool) {
        if self.inner.blink.hidden.replace(!visible) != visible { return; }
        let img = self.editable().snapshot();
        if self.widget().has_focus() && img.cursor == img.selection_anchor { let _ = self.widget().queue_draw(); }
    }

    pub fn set_cursor_blink_main_loop(&self, main_loop: Option<MainLoop>) -> Result<(), ToolkitError> {
        drop(self.inner.blink.scheduler.take());
        self.inner.blink.explicit.set(main_loop.is_some());
        match main_loop {
            Some(ml) => { self.inner.blink.scheduler.replace(Some(CursorBlink::new(ml, self.blink_callback()))); }
            None => if let Some(svc) = self.inner.blink.inherited.borrow().clone() { return self.bind_cursor_blink_service(svc); },
        }
        self.refresh_cursor_blink()
    }

    fn bind_cursor_blink_service(&self, service: WeakRuntimeTimingService) -> Result<(), ToolkitError> {
        self.inner.blink.inherited.replace(Some(service.clone()));
        if self.inner.blink.explicit.get() { return Ok(()); }
        let same = self.inner.blink.scheduler.borrow().as_ref().is_some_and(|b| b.timing_service().same_service(&service));
        if !same {
            drop(self.inner.blink.scheduler.take());
            self.inner.blink.scheduler.replace(Some(CursorBlink::with_service(service, self.blink_callback())));
        }
        self.refresh_cursor_blink()
    }

    fn refresh_cursor_blink(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let setting = |name, def: u64| u64::try_from(w.setting_integer(name, def as i64))
            .map_err(|_| err(ErrorKind::InvalidProperty, "entry: invalid property"));
        let policy = CursorBlinkPolicy {
            enabled: w.setting_boolean("gtk-cursor-blink", true),
            cycle_milliseconds: setting("gtk-cursor-blink-time", DEFAULT_CURSOR_BLINK_TIME_MS)?,
            timeout_seconds: setting("gtk-cursor-blink-timeout", DEFAULT_CURSOR_BLINK_TIMEOUT_SECONDS)?,
        };
        let img = self.editable().snapshot();
        let gate = CursorBlinkGate { visible: true, editable: w.has_focus() && img.editable && img.cursor == img.selection_anchor };
        match self.inner.blink.scheduler.borrow().clone() {
            Some(b) => b.check(policy, gate).map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry: cursor blink: {e:?}"))),
            None => { self.publish_cursor_phase(true); Ok(()) }
        }
    }

    fn reset_blink_time(&self) {
        if let Some(b) = self.inner.blink.scheduler.borrow().as_ref() { b.reset_elapsed(); }
    }

    fn pend_cursor_blink(&self) -> Result<(), ToolkitError> {
        self.refresh_cursor_blink()?;
        if let Some(b) = self.inner.blink.scheduler.borrow().clone() {
            b.pend().map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry: cursor blink: {e:?}")))?;
        }
        Ok(())
    }

    pub fn reset_cursor_blink(&self) -> Result<(), ToolkitError> { self.reset_blink_time(); self.pend_cursor_blink() }
}

struct EntryInputMethod { binding: ImEntryBinding, preedit_handler: HandlerId }
impl Drop for EntryInputMethod {
    fn drop(&mut self) {
        self.binding.context().disconnect(self.preedit_handler);
        let _ = self.binding.context().set_client_window(None);
    }
}

impl Entry {
    pub(crate) fn editable_style_context(&self) -> Result<StyleContext, ToolkitError> {
        let e = || err(ErrorKind::Style, "entry: style");
        if self.widget().is_destroyed() { self.widget().retained_style_context().ok_or_else(e) }
        else { self.widget().get_style_context().map_err(|_| e()) }
    }

    fn input_method_effect(&self, effect: impl FnOnce(&ImContext) -> Result<(), ImError>) -> Result<(), ToolkitError> {
        let im_err = || err(ErrorKind::InvalidArgument, "entry: input method");
        let ctx = self.inner.input_method.borrow().as_ref().map(|m| m.binding.context()).ok_or_else(im_err)?;
        effect(&ctx).map_err(|_| im_err())
    }

    pub fn get_im_module(&self) -> Option<String> { self.inner.im_module.borrow().clone() }
    pub fn set_im_module(&self, id: Option<&str>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if id.is_some_and(|s| s.contains('\0')) { return Err(err(ErrorKind::InvalidArgument, "entry: input method")); }
        self.inner.im_module.replace(id.map(str::to_owned));
        if let Some(m) = self.inner.input_method.borrow().as_ref().and_then(|m| m.binding.context().as_multicontext()) {
            let _ = m.set_context_id(id);
        }
        self.recompute();
        self.notify_property(EntryProperty::ImModule);
        Ok(())
    }

    pub fn set_input_method(&self, context: &ImContext) -> Result<(), ToolkitError> {
        let im_err = |_| err(ErrorKind::InvalidArgument, "entry: input method");
        self.inner.need_im_reset.set(false);
        drop(self.inner.input_method.take());
        if let (Some(multi), Some(module)) = (context.as_multicontext(), self.get_im_module()) {
            multi.set_context_id(Some(&module)).map_err(im_err)?;
        }
        let weak = self.downgrade();
        let binding = context.bind_entry_guarded(self, Rc::new(move || weak.upgrade().is_some_and(|e| !e.widget().is_destroyed()))).map_err(im_err)?;
        let (weak, weak_ctx) = (self.downgrade(), context.downgrade());
        let preedit_handler = context.connect_preedit_changed(move |_| {
            if let (Some(e), Some(c)) = (weak.upgrade(), weak_ctx.upgrade()) {
                if e.editable().get_editable() { let _ = e.refresh_preedit(&c); }
            }
        });
        self.inner.input_method.replace(Some(EntryInputMethod { binding, preedit_handler }));
        self.sync_im_client_window();
        self.refresh_preedit(context)?;
        if self.widget().get_realized() { self.recompute(); }
        Ok(())
    }

    pub fn input_method(&self) -> Result<ImContext, ToolkitError> {
        if let Some(ctx) = self.inner.input_method.borrow().as_ref().map(|m| m.binding.context()) { return Ok(ctx); }
        let ctx = ImMulticontext::default().context();
        self.set_input_method(&ctx)?;
        Ok(ctx)
    }

    pub(crate) fn uses_input_method(&self, context: &ImContext) -> bool {
        !self.widget().is_destroyed() && self.inner.input_method.borrow().as_ref().is_some_and(|m| m.binding.context().shares_context_with(context))
    }

    fn refresh_preedit(&self, context: &ImContext) -> Result<(), ToolkitError> {
        if !self.uses_input_method(context) { return Ok(()); }
        let preedit = context.get_preedit_string().map_err(|_| err(ErrorKind::InvalidArgument, "entry: input method"))?;
        if *self.inner.preedit.borrow() == preedit { return Ok(()); }
        let text = preedit.text.clone();
        self.inner.preedit.replace(preedit);
        self.widget().queue_resize_and_draw()?;
        self.recompute();
        self.inner.preedit_changed.emit(&text);
        Ok(())
    }

    pub fn preedit(&self) -> ImPreedit { self.inner.preedit.borrow().clone() }
    pub fn im_context_filter_keypress(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        self.ensure_interactive()?;
        self.input_method()?.filter_keypress(event).map_err(|_| err(ErrorKind::InvalidArgument, "entry: input method"))
    }
    pub fn reset_im_context(&self) -> Result<(), ToolkitError> {
        if !self.inner.need_im_reset.replace(false) { return Ok(()); }
        self.input_method_effect(|c| c.reset())
    }
    pub(crate) fn note_input_method_activity(&self, context: &ImContext) {
        if self.uses_input_method(context) { self.inner.need_im_reset.set(true); }
    }

    pub fn grab_focus_without_selecting(&self) -> Result<bool, ToolkitError> {
        if !self.widget().is_destroyed() && !self.widget().is_effectively_sensitive() { return Ok(false); }
        let prev = self.inner.suppress_focus_selection.replace(true);
        let res = self.widget().grab_focus_default();
        self.inner.suppress_focus_selection.set(prev);
        Ok(res?)
    }

    fn grab_focus_selecting(&self) -> Result<bool, WidgetError> {
        let prev = self.inner.grabbing_focus.replace(true);
        let res = self.widget().grab_focus_default();
        self.inner.grabbing_focus.set(prev);
        if self.editable().get_editable() && !self.inner.suppress_focus_selection.get()
            && self.widget().setting_boolean("gtk-entry-select-on-focus", true) && !self.widget().is_destroyed()
        {
            self.editable().select_region(0, None);
        }
        res
    }
}

struct EntryAllocation {
    outer: Cell<GdkRectangle>,
    baseline: Cell<i32>,
    text: Cell<Option<GdkRectangle>>,
    text_baseline: Cell<i32>,
    icons: Cell<Option<EntryIconAreas>>,
}

impl Default for EntryAllocation {
    fn default() -> Self {
        Self {
            outer: Cell::new(unallocated_rectangle()),
            baseline: Cell::new(NO_WIDGET_BASELINE),
            text: Cell::new(Some(ENTRY_EMPTY_ALLOCATION)),
            text_baseline: Cell::new(NO_WIDGET_BASELINE),
            icons: Cell::new(Some([None; ENTRY_ICON_COUNT])),
        }
    }
}

const fn unallocated_rectangle() -> GdkRectangle { GdkRectangle { width: -1, height: -1, ..ENTRY_EMPTY_ALLOCATION } }
fn pixel(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(|_| err(ErrorKind::InvalidArgument, "entry: invalid display metrics")) }

fn box_insets(css: &CssComputedStyle) -> [i64; 4] {
    let b = i64::from(css.border_width);
    [
        i64::from(css.margin.left) + b + i64::from(css.padding.left),
        i64::from(css.margin.top) + b + i64::from(css.padding.top),
        i64::from(css.margin.right) + b + i64::from(css.padding.right),
        i64::from(css.margin.bottom) + b + i64::from(css.padding.bottom),
    ]
}

fn icon_on_right(pos: EntryIconPosition, dir: WidgetLayoutDirection) -> bool {
    (dir == WidgetLayoutDirection::LeftToRight) == (pos == EntryIconPosition::Secondary)
}

impl Entry {
    pub fn get_text_area_size(&self) -> Result<GdkRectangle, ToolkitError> {
        match self.class() { Some(c) => c.get_text_area_size(self), None => self.get_text_area_size_default() }
    }

    pub(crate) fn get_text_area_size_default(&self) -> Result<GdkRectangle, ToolkitError> {
        let (mut frame, baseline) = self.frame_geometry()?;
        let w = self.widget().allocation();
        frame.x = pixel(i64::from(frame.x) - i64::from(w.x))?;
        frame.y = pixel(i64::from(frame.y) - i64::from(w.y))?;
        self.inner.allocation.text_baseline.set(baseline);
        Ok(frame)
    }

    pub fn get_icon_area(&self, pos: EntryIconPosition) -> Result<GdkRectangle, ToolkitError> {
        self.allocated_icon_area(pos)
    }

    pub fn get_allocated_text_area(&self) -> Result<GdkRectangle, ToolkitError> {
        let mut r = self.inner.allocation.text.get().ok_or_else(|| err(ErrorKind::Unavailable, "entry: allocation geometry unavailable"))?;
        let w = self.widget().allocation();
        r.x = pixel(i64::from(r.x) - i64::from(w.x))?;
        r.y = pixel(i64::from(r.y) - i64::from(w.y))?;
        Ok(r)
    }

    fn get_text_area(&self) -> Result<GdkRectangle, ToolkitError> {
        if !self.widget().get_realized() { return Ok(ENTRY_EMPTY_ALLOCATION); }
        let mut r = self.inner.allocation.text.get().ok_or_else(|| err(ErrorKind::Unavailable, "entry: allocation geometry unavailable"))?;
        let w = self.widget().allocation();
        r.x = pixel(i64::from(r.x) - i64::from(w.x))?;
        r.y = pixel(i64::from(r.y) - i64::from(w.y))?;
        Ok(r)
    }

    fn text_area_baseline(&self) -> i32 { self.inner.allocation.text_baseline.get() }
    fn style_capture(&self) -> Result<StyleCapture, ToolkitError> {
        self.widget().ensure_computed_style().map_err(|_| err(ErrorKind::Style, "entry: style"))?;
        self.editable_style_context()?.capture().map_err(|_| err(ErrorKind::Style, "entry: style"))
    }

    fn path_state(&self, sensitive: bool) -> Result<WidgetPathState, ToolkitError> {
        let mut bits = self.widget().get_state_flags().bits();
        if !sensitive { bits |= WidgetPathState::INSENSITIVE.bits(); }
        WidgetPathState::from_bits(bits).map_err(|_| err(ErrorKind::InvalidArgument, "entry: invalid display metrics"))
    }

    fn frame_geometry(&self) -> Result<(GdkRectangle, i32), ToolkitError> {
        let [l, t, r, b] = box_insets(&self.style_capture()?.computed());
        let st = &self.inner.allocation;
        let o = st.outer.get();
        let alloc = GdkRectangle {
            x: pixel(i64::from(o.x) + l)?, y: pixel(i64::from(o.y) + t)?,
            width: pixel(i64::from(o.width) - l - r)?, height: pixel(i64::from(o.height) - t - b)?,
        };
        let bl = match st.baseline.get() { bl if bl >= 0 => pixel(i64::from(bl) - t)?, _ => NO_WIDGET_BASELINE };
        Ok((alloc, bl))
    }

    fn icon_allocation_style(&self, pos: EntryIconPosition, sensitive: bool) -> Result<StyleCapture, ToolkitError> {
        let flags = self.path_state(sensitive)?;
        let mut bits = flags.bits() & !(WidgetPathState::PRELIGHT.bits() | WidgetPathState::DROP_ACTIVE.bits());
        if !flags.contains(WidgetPathState::INSENSITIVE) && self.inner.icons.borrow().prelight[pos.index()] {
            bits |= WidgetPathState::PRELIGHT.bits();
        }
        let flags = WidgetPathState::from_bits(bits).map_err(|_| err(ErrorKind::InvalidArgument, "entry: invalid display metrics"))?;
        let side = if icon_on_right(pos, self.widget().direction()) { "right" } else { "left" };
        self.style_capture()?.child("image", &[side], flags).map_err(|_| err(ErrorKind::Style, "entry: style"))
    }

    fn get_icon_at_pos(&self, x: i32, y: i32) -> Result<Option<EntryIconPosition>, ToolkitError> {
        for pos in EntryIconPosition::ALL {
            let a = self.allocated_icon_area(pos)?;
            if a.width > 0 && a.height > 0 && x >= a.x && y >= a.y
                && i64::from(x) < i64::from(a.x) + i64::from(a.width)
                && i64::from(y) < i64::from(a.y) + i64::from(a.height)
            { return Ok(Some(pos)); }
        }
        Ok(None)
    }

    fn query_allocated_icon_tooltip(&self, query: &WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        if !query.widget.shares_state_with(&self.widget()) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget tooltip: stale"));
        }
        if query.keyboard { return query.widget.query_tooltip_default(query); }
        match self.get_icon_at_pos(query.x, query.y).map_err(ToolkitError::from_source)? {
            Some(pos) => self.present_icon_tooltip(pos, &query.tooltip)
                .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget tooltip: content: {e:?}"))),
            None => query.widget.query_tooltip_default(query),
        }
    }

    fn allocated_icon_area(&self, pos: EntryIconPosition) -> Result<GdkRectangle, ToolkitError> {
        let (present, sensitive) = {
            let s = &self.inner.icons.borrow().slots[pos.index()];
            (s.created && s.image.storage_type() != ImageStorageType::Empty, s.sensitive)
        };
        if !present { return Ok(ENTRY_EMPTY_ALLOCATION); }
        let outer = self.inner.allocation.icons.get().and_then(|b| b[pos.index()])
            .ok_or_else(|| err(ErrorKind::Unavailable, "entry: allocation geometry unavailable"))?;
        let m = self.icon_allocation_style(pos, sensitive)?.computed().margin;
        let w = self.widget().allocation();
        let (l, t, r, b) = (i64::from(m.left), i64::from(m.top), i64::from(m.right), i64::from(m.bottom));
        Ok(GdkRectangle {
            x: pixel(i64::from(outer.x) + l - i64::from(w.x))?,
            y: pixel(i64::from(outer.y) + t - i64::from(w.y))?,
            width: pixel((i64::from(outer.width) - l - r).max(0))?,
            height: pixel((i64::from(outer.height) - t - b).max(0))?,
        })
    }

    fn allocate_geometry(&self, allocation: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let widget = self.widget();
        widget.set_allocation(allocation)?;
        if !widget.is_visible() { return Ok(()); }
        let st = &self.inner.allocation;
        st.outer.set(allocation);
        st.baseline.set(baseline);
        st.text_baseline.set(NO_WIDGET_BASELINE);
        match self.allocate_icons(allocation) {
            Ok((text, boxes)) => { st.icons.set(Some(boxes)); st.text.set(Some(text)); Ok(()) }
            Err(_) => {
                st.text.set(None); st.icons.set(None);
                Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))
            }
        }
    }

    fn allocate_icons(&self, allocation: GdkRectangle) -> Result<(GdkRectangle, EntryIconAreas), ToolkitError> {
        let mut text = self.get_text_area_size()?;
        text.x = pixel(i64::from(text.x) + i64::from(allocation.x))?;
        text.y = pixel(i64::from(text.y) + i64::from(allocation.y))?;
        let slots = self.inner.icons.borrow().slots.clone();
        let dir = self.widget().direction();
        let mut boxes = [None; ENTRY_ICON_COUNT];
        for pos in EntryIconPosition::ALL {
            let slot = &slots[pos.index()];
            if !slot.created || slot.image.storage_type() == ImageStorageType::Empty { continue; }
            let style = self.icon_allocation_style(pos, slot.sensitive)?;
            let [width, height] = entry_icon_natural_size(&slot.image.snapshot(), style.computed())?;
            let x = if icon_on_right(pos, dir) { pixel(i64::from(text.x) + i64::from(text.width) - i64::from(width))? }
            else { let x = text.x; text.x = pixel(i64::from(text.x) + i64::from(width))?; x };
            let y = pixel(i64::from(text.y) + (i64::from(text.height) - i64::from(height)) / 2)?;
            text.width = pixel(i64::from(text.width) - i64::from(width))?;
            boxes[pos.index()] = Some(GdkRectangle { x, y, width, height });
        }
        Ok((text, boxes))
    }

    pub fn take_render_error(&self) -> Option<ToolkitError> { self.inner.render_error.take() }
    pub fn get_scroll_offset(&self) -> i32 { self.inner.scroll_offset.get() }
    pub fn get_layout(&self) -> Result<ShapedPieceLayout, ToolkitError> {
        EntryRenderer::new(self.clone(), true)?.located_layout().map(|(l, _)| l)
    }
    pub fn get_layout_offsets(&self) -> Result<(i32, i32), ToolkitError> {
        EntryRenderer::new(self.clone(), true)?.located_layout().map(|(_, o)| o)
    }

    fn request_recompute(&self) { self.inner.recompute_wanted.set(true); self.flush_recompute(); }
    fn flush_recompute(&self) {
        if self.inner.recompute_deferrals.get() == 0 && self.inner.recompute_wanted.replace(false) { self.recompute(); }
    }
    fn deferring_recompute<T>(&self, scope: impl FnOnce() -> T) -> T {
        let d = &self.inner.recompute_deferrals;
        d.set(d.get() + 1);
        let res = scope();
        d.set(d.get() - 1);
        self.flush_recompute();
        res
    }

    fn recompute(&self) {
        self.inner.manual_scroll.set(false);
        let _ = self.refresh_cursor_blink();
        if self.widget().is_destroyed() { return; }
        if self.peek_buffer().is_none() { let _ = self.get_buffer(); }
        self.inner.recompute_pending.set(true);
        if self.inner.styling.get() { self.inner.recompute_pending.set(false); return; }
        let Some(_g) = FlagGuard::enter(&self.inner.recomputing) else { return };
        while self.inner.recompute_pending.replace(false) {
            let w = self.widget();
            if w.is_destroyed() || !w.get_realized() { return; }
            let prev = self.get_scroll_offset();
            if let Err(e) = EntryRenderer::new(self.clone(), true).and_then(|r| r.recompute()) {
                self.inner.render_error.replace(Some(e));
            }
            if self.get_scroll_offset() == prev { self.notify_property(EntryProperty::ScrollOffset); }
            let _ = w.queue_draw();
        }
    }

    fn adjust_scroll(&self, layout: &EntryLayoutSnapshot, g: EntryScrollGeometry) -> Result<i32, ToolkitError> {
        let prev = self.get_scroll_offset();
        if g.text_width < 0 || g.viewport_width < 0 { return Err(err(ErrorKind::InvalidArgument, "entry: invalid display metrics")); }
        let (w, tw) = (i64::from(g.viewport_width), i64::from(g.text_width));
        let (min, max) = if tw > w { (0, tw - w) } else {
            let a = if layout.display.direction == WidgetLayoutDirection::RightToLeft { 1.0 - layout.display.policy.xalign } else { layout.display.policy.xalign };
            let aligned = ((tw - w) as f32 * a) as i64;
            (aligned, aligned)
        };
        let mut off = i64::from(prev).clamp(min, max);
        if !self.inner.manual_scroll.get() {
            let (strong, weak) = match g.dragged_selection_bound_x {
                Some(b) => (i64::from(b), i64::from(b)),
                None => (i64::from(g.strong_cursor_x), i64::from(g.weak_cursor_x)),
            };
            let mut sv = strong - off;
            if sv < 0 { off += sv; sv = 0; } else if sv > w { off += sv - w; sv = w; }
            let wv = weak - off;
            if wv < 0 && sv - wv <= w { off += wv; } else if wv > w && sv - (wv - w) >= 0 { off += wv - w; }
        }
        let off = pixel(off)?;
        if off != prev {
            self.inner.scroll_offset.set(off);
            self.notify_property(EntryProperty::ScrollOffset);
            self.widget().queue_draw()?;
        }
        Ok(off)
    }

    fn handle_scroll_event(&self, event: &GdkEvent) -> bool {
        if !self.widget().get_realized() { return false; }
        let delta = if let Some(d) = event.get_scroll_deltas() { if d.x != 0.0 { d.x } else { d.y } }
        else if let Some(dir) = event.get_scroll_direction() {
            match dir { GdkScrollDirection::Left | GdkScrollDirection::Up => -1.0, GdkScrollDirection::Right | GdkScrollDirection::Down => 1.0, GdkScrollDirection::Smooth => 0.0 }
        } else { return false; };
        if delta == 0.0 || !delta.is_finite() { return false; }
        let Ok(r) = EntryRenderer::new(self.clone(), true) else { return false };
        let Ok((bounds, text)) = r.allocated_text_geometry() else { return false };
        let Ok(paint) = r.text_paint(bounds, text, r.style.computed().color) else { return false };
        let Ok(g) = paint.entry_scroll_geometry() else { return false };
        if g.text_width <= g.viewport_width || g.viewport_width <= 0 { return false; }
        let max_off = i64::from(g.text_width - g.viewport_width);
        let step = (f64::from(g.viewport_width) * 0.25).clamp(24.0, 96.0);
        let prev = self.get_scroll_offset();
        let next = (f64::from(prev) + delta * step).round().clamp(0.0, max_off as f64) as i32;
        if next == prev { return false; }
        self.inner.manual_scroll.set(true);
        self.inner.scroll_offset.set(next);
        self.notify_property(EntryProperty::ScrollOffset);
        let _ = self.widget().queue_draw();
        true
    }

    fn scroll_paint(&self, layout: &EntryLayoutSnapshot, paint: WidgetPaint) -> Result<WidgetPaint, ToolkitError> {
        if !self.widget().get_realized() { return Ok(paint); }
        let g = paint.entry_scroll_geometry().map_err(|e| render_err("scroll geometry", e))?;
        let off = self.adjust_scroll(layout, g).map_err(|e| render_err("entry", e))?;
        paint.with_entry_scroll_offset(off).map_err(|e| render_err("scroll translation", e))
    }

    fn display_snapshot(&self, focused: bool, direction: WidgetLayoutDirection) -> EntryDisplaySnapshot {
        let (policy, presentation, ed) = (self.display_policy(), self.presentation(), &self.inner.editable);
        let (len, cursor, b) = (ed.length(), ed.get_position(), ed.selection_bounds());
        let anchor = if cursor == b.start { b.end } else { b.start };
        let (kind, text) = match &policy.placeholder_text {
            Some(ph) if !focused && len == 0 => (EntryDisplayKind::Placeholder, ph.clone()),
            _ if presentation.text_visible => (EntryDisplayKind::Text, ed.text()),
            _ => (EntryDisplayKind::Masked, self.masked_text(if presentation.mask_character == '\0' { '*' } else { presentation.mask_character })),
        };
        EntryDisplaySnapshot { policy, presentation, kind, text, focused, direction, selection_anchor: anchor, cursor, character_count: len }
    }

    pub(crate) fn capture_layout_text(&self, focused: bool, direction: WidgetLayoutDirection) -> Result<EntryLayoutSnapshot, ToolkitError> {
        self.get_buffer()?;
        let ctx = self.input_method()?;
        self.refresh_preedit(&ctx)?;
        let display = self.display_snapshot(focused, direction);
        let preedit = if display.kind == EntryDisplayKind::Placeholder { ImPreedit::default() } else { self.preedit() };
        let (mut text, cursor) = if display.kind == EntryDisplayKind::Masked && display.presentation.mask_character == '\0' {
            (std::iter::repeat_n('*', self.inner.editable.length()).collect(), self.inner.editable.get_position())
        } else { (display.text.clone(), display.cursor) };
        let insertion_byte = scalar_byte(&text, cursor);
        text.insert_str(insertion_byte, &preedit.text);
        Ok(EntryLayoutSnapshot { display, text, preedit, insertion_byte, attributes: self.get_attributes(), tabs: self.get_tabs() })
    }

    pub fn horizontal_request(&self, m: EntryHorizontalMetrics) -> Result<RequestedSize, ToolkitError> {
        let bad = |w: f64| !w.is_finite() || w < 0.0 || w > f64::from(MAX_PIXEL_COUNT);
        if bad(m.approximate_character_width) || bad(m.approximate_digit_width)
            || m.icon_width > MAX_PIXEL_COUNT || m.spin_minimum.is_some_and(|w| w > MAX_PIXEL_COUNT)
        { return Err(err(ErrorKind::InvalidArgument, "entry: invalid display metrics")); }
        let ch = m.approximate_character_width.max(m.approximate_digit_width).ceil() as u64;
        let ovf = || err(ErrorKind::Overflow, "entry: display request overflow");
        let mul = |n: i32| ch.checked_mul(n as u64).filter(|&s| s <= u64::from(MAX_PIXEL_COUNT)).map(|s| s as u32).ok_or_else(ovf);
        let (wc, mwc) = (self.width_chars(), self.max_width_chars());
        let min = if wc < 0 { m.spin_minimum.unwrap_or(DEFAULT_ENTRY_WIDTH) } else { mul(wc)? }.max(m.icon_width);
        let nat = if mwc < 0 { min } else { mul(mwc)? }.max(min);
        RequestedSize::new(min, nat).map_err(|_| ovf())
    }
}

fn entry_icon_natural_size(image: &ImageSnapshot, css: CssComputedStyle) -> Result<[i32; 2], ToolkitError> {
    let dims = entry_icon_pixel_size(image)?;
    let [l, t, r, b] = box_insets(&css);
    Ok([pixel(dims[0].max(i64::from(css.minimum_width)) + l + r)?, pixel(dims[1].max(i64::from(css.minimum_height)) + t + b)?])
}

fn entry_icon_pixel_size(image: &ImageSnapshot) -> Result<[i64; 2], ToolkitError> {
    let menu = IconSizes::new().lookup(IconSize::MENU)
        .ok_or_else(|| err(ErrorKind::Unavailable, "entry: allocation geometry unavailable"))?;
    Ok(match image.origin.as_ref() {
        Some(ImageOrigin::Icon(ImageIcon::Name(_) | ImageIcon::Gicon(_))) => [i64::from(menu.0), i64::from(menu.1)],
        _ => image.storage.pixels().map_or([0, 0], |p| {
            let s = p.dimensions();
            [i64::from(s.width()).min(i64::from(menu.0)), i64::from(s.height()).min(i64::from(menu.1))]
        }),
    })
}

fn entry_paragraph_direction(text: &str, fallback: WidgetLayoutDirection) -> TextShapeDirection {
    match crate::text_bidi::layout_base_direction(text) {
        Some(TextBidiDirection::LeftToRight) => TextShapeDirection::LeftToRight,
        Some(TextBidiDirection::RightToLeft) => TextShapeDirection::RightToLeft,
        None => shape_direction(fallback),
    }
}

fn shape_direction(d: WidgetLayoutDirection) -> TextShapeDirection {
    match d { WidgetLayoutDirection::LeftToRight => TextShapeDirection::LeftToRight, WidgetLayoutDirection::RightToLeft => TextShapeDirection::RightToLeft }
}

#[derive(Clone, Copy, Debug)]
struct EntryHit { position: usize, grapheme: Option<usize> }

fn layout_x_to_index(layout: &ShapedTextLayout, x: f64) -> Result<(usize, usize, bool), ToolkitError> {
    let text = layout.text();
    let Some(line) = layout.lines().first() else { return Ok((0, 0, false)); };
    let run = line.run();
    let origin = run.options().baseline.x();
    let rtl = run.options().direction == TextShapeDirection::RightToLeft;
    let stops: Vec<usize> = TextCursorMap::for_gtk_text(text, usize::MAX)
        .map_err(|e| render_err("cursor boundary", e))?.boundaries().iter().map(|b| b.byte_offset).collect();
    let glyphs = run.glyphs();
    let (mut graphemes, mut idx, mut pen) = (Vec::new(), 0, 0.0f64);
    while idx < glyphs.len() {
        let (first, start_pen) = (idx, pen);
        while idx < glyphs.len() && glyphs[idx].source.byte_cluster == glyphs[first].source.byte_cluster {
            pen += run.glyph_advance(idx).map_or(0.0, |a| a[0]);
            idx += 1;
        }
        let Some(range) = line.glyph_source_range(first) else { continue };
        let (left, right) = (origin + start_pen.min(pen), origin + start_pen.max(pen));
        let mut bounds: Vec<usize> = stops.iter().copied().filter(|&s| s > range.start && s < range.end).collect();
        bounds.insert(0, range.start);
        bounds.push(range.end);
        let w = (right - left) / (bounds.len() - 1) as f64;
        for (order, pair) in bounds.windows(2).enumerate() {
            let count = text.get(pair[0]..pair[1]).map_or(0, |p| p.chars().count());
            let step = w * order as f64;
            let (low, high) = if rtl { (right - step - w, right - step) } else { (left + step, left + step + w) };
            graphemes.push((low, high, pair[0], count));
        }
    }
    graphemes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (Some(first), Some(last)) = (graphemes.first().copied(), graphemes.last().copied()) else { return Ok((0, 0, false)); };
    let edge = |(_, _, byte, count): (f64, f64, usize, usize), right: bool| (byte, if right != rtl { count } else { 0 }, false);
    if x < first.0 { return Ok(edge(first, false)); }
    if x >= last.1 { return Ok(edge(last, true)); }
    let hit = graphemes.iter().copied().find(|(lo, hi, _, _)| x >= *lo && x < *hi).unwrap_or(last);
    let trailing = if (x >= (hit.0 + hit.1) / 2.0) != rtl { hit.3 } else { 0 };
    Ok((hit.2, trailing, true))
}

fn refuse_control_glyphs(text: &str) -> Result<(), ToolkitError> {
    if text.chars().any(|c| c.is_control() && c != '\t' || matches!(c, '\u{2028}' | '\u{2029}')) {
        return Err(err(ErrorKind::Unsupported, "single-paragraph control glyph requisition"));
    }
    Ok(())
}

fn shaped_cursor_pixels(paint: &WidgetPaint, byte: usize) -> Result<TextLineCursorPixels, ToolkitError> {
    Ok(paint.shaped_cursor_positions(byte)?.scroll_pixels()?)
}

/// Style, font and text services resolved once for one measure, draw or cursor-follow pass.
struct EntryRenderer {
    entry: Entry,
    source: Option<EntryLayoutSnapshot>,
    progress: EntryProgressSnapshot,
    services: Arc<WidgetTextRenderServices>,
    context: StyleContext,
    style: StyleCapture,
    font_map: crate::font_chooser::FontMap,
    font: Arc<crate::font::Font>,
    font_description: TextFontDescription,
    font_size: f64,
    direction: TextShapeDirection,
}

impl EntryRenderer {
    fn new(entry: Entry, with_layout: bool) -> Result<Self, ToolkitError> {
        let widget = entry.widget();
        widget.ensure_computed_style().map_err(|e| render_err("style admission", e))?;
        let services = widget.effective_text_render_services().map_err(|e| render_err("text services", e))?
            .ok_or_else(|| err(ErrorKind::Unavailable, "entry render: missing services"))?;
        let context = entry.editable_style_context().map_err(|e| render_err("entry", e))?;
        let (font_description, style) = context.font_and_capture(context.get_state(), true).map_err(|e| render_err("font description", e))?;
        let font_description = font_description.ok_or_else(|| err(ErrorKind::NotFound, "entry render: missing font description"))?;
        let font_size = f64::from(font_description.size) / f64::from(TEXT_FONT_SCALE);
        if !font_description.absolute_size || !font_size.is_finite() || font_size <= 0.0 {
            return Err(err(ErrorKind::Unsupported, "unresolved logical font size"));
        }
        let font_map = widget.effective_font_map().map_err(|e| render_err("font catalog", e))?
            .ok_or_else(|| err(ErrorKind::NotFound, "entry render: missing font map"))?;
        let font = font_map.resolve(&font_description).map_err(|e| render_err("font face", e))?.font();
        let mut direction = shape_direction(widget.direction());
        let mut source = None;
        if with_layout {
            let mut layout = entry.capture_layout_text(widget.has_focus(), widget.direction()).map_err(|e| render_err("entry", e))?;
            direction = entry_paragraph_direction(layout.paint_text(), widget.direction());
            layout.display.direction = if direction == TextShapeDirection::RightToLeft { WidgetLayoutDirection::RightToLeft } else { WidgetLayoutDirection::LeftToRight };
            source = Some(layout);
        }
        Ok(Self { progress: entry.progress_snapshot(), entry, source, services, context, style, font_map, font, font_description, font_size, direction })
    }

    fn layout(&self) -> Result<&EntryLayoutSnapshot, ToolkitError> {
        self.source.as_ref().ok_or_else(|| err(ErrorKind::Unsupported, "no text layout captured"))
    }

    fn child_style(&self, name: &'static str, classes: &[&str]) -> Result<StyleCapture, ToolkitError> {
        let flags = self.entry.path_state(true).map_err(|e| render_err("entry", e))?;
        self.context.capture().and_then(|c| c.child(name, classes, flags)).map_err(|e| render_err(name, e))
    }

    fn progress_style(&self) -> Result<StyleCapture, ToolkitError> {
        self.child_style("progress", if self.progress.activity.is_some() { &["pulse"] } else { &[] })
    }

    fn width_metrics(&self) -> Result<(f64, f64), ToolkitError> {
        let explicit = self.services.width_metrics.as_ref().filter(|m| Arc::ptr_eq(&m.font, &self.font) && m.font_size == self.font_size);
        let m = match explicit {
            Some(m) => m.metrics,
            None => LabelWidthMetrics::from_font(self.font.clone(), self.font_size, &self.services.shaping, self.services.missing_glyphs)
                .map_err(|e| render_err("font width metrics", e))?,
        };
        Ok((m.approximate_character_width, m.approximate_digit_width))
    }

    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<(WidgetAxisSize, i32), ToolkitError> {
        let css = self.style.computed();
        let [l, t, r, b] = box_insets(&css);
        let (along, opposite, css_min) = match axis {
            WidgetLayoutAxis::Horizontal => (l + r, t + b, css.minimum_width),
            WidgetLayoutAxis::Vertical => (t + b, l + r, css.minimum_height),
        };
        let content_for = if for_size < 0 { -1 } else { pixel((i64::from(for_size) - opposite).max(0)).map_err(|e| render_err("entry", e))? };
        let (mut icon_w, mut icon_h) = (0i64, 0i32);
        let slots = self.entry.inner.icons.borrow().slots.clone();
        for pos in EntryIconPosition::ALL {
            let slot = &slots[pos.index()];
            if !slot.created || slot.image.storage_type() == ImageStorageType::Empty { continue; }
            let style = self.entry.icon_allocation_style(pos, slot.sensitive).map_err(|e| render_err("entry", e))?;
            let [w, h] = entry_icon_natural_size(&slot.image.snapshot(), style.computed()).map_err(|e| render_err("entry", e))?;
            icon_w += i64::from(w);
            icon_h = icon_h.max(h);
        }
        let icon_w = u32::try_from(icon_w).map_err(|e| render_err("overflow", e))?;
        let (mut min, mut nat, bl) = match axis {
            WidgetLayoutAxis::Horizontal => {
                let (wc, mwc, tmin) = (self.entry.width_chars(), self.entry.max_width_chars(), self.entry.class().and_then(|c| c.text_minimum_width(&self.entry)));
                if wc > 0 || mwc > 0 {
                    let (ch, dig) = self.width_metrics()?;
                    let sz = self.entry.horizontal_request(EntryHorizontalMetrics {
                        approximate_character_width: ch, approximate_digit_width: dig, icon_width: icon_w, spin_minimum: tmin,
                    }).map_err(|e| render_err("entry", e))?;
                    (i64::from(sz.minimum()), i64::from(sz.natural()), -1)
                } else {
                    let min = if wc < 0 { tmin.unwrap_or(DEFAULT_ENTRY_WIDTH) } else { 0 }.max(icon_w);
                    let nat = if mwc < 0 { min } else { 0 }.max(min);
                    (i64::from(min), i64::from(nat), -1)
                }
            }
            WidgetLayoutAxis::Vertical => { let (h, bl) = self.text_height(content_for, icon_h)?; (h, h, bl) }
        };
        if self.progress.visible() {
            let pcss = self.progress_style()?.computed();
            let [pl, pt, pr, pb] = box_insets(&pcss);
            let sz = match axis { WidgetLayoutAxis::Horizontal => i64::from(pcss.minimum_width) + pl + pr, WidgetLayoutAxis::Vertical => i64::from(pcss.minimum_height) + pt + pb };
            min = min.max(sz); nat = nat.max(sz);
        }
        let (fmin, fnat) = (min.max(i64::from(css_min)), nat.max(i64::from(css_min)));
        let bl = if bl < 0 { -1 } else { pixel((bl + (fmin - min) / 2 + t).max(0)).map_err(|e| render_err("entry", e))? };
        let outer = |v: i64| v.checked_add(along).filter(|v| (0..=i64::from(MAX_PIXEL_COUNT)).contains(v)).map(|v| v as i32)
            .ok_or_else(|| err(ErrorKind::InvalidArgument, "entry render: display request overflow"));
        Ok((WidgetAxisSize { minimum: outer(fmin)?, natural: outer(fnat)? }, bl))
    }

    fn text_height(&self, for_width: i32, icon_height: i32) -> Result<(i64, i64), ToolkitError> {
        let src = self.layout()?;
        let text = if src.display.kind == EntryDisplayKind::Placeholder { "" } else { src.paint_text() };
        let width = if for_width < 0 { f64::from(MAX_PIXEL_COUNT) } else { f64::from(for_width) };
        let (mut height, mut ascent, mut descent) = (0.0_f64, f64::NEG_INFINITY, f64::INFINITY);
        for piece in self.piece_layout(text, width)?.pieces() {
            let l = piece.layout();
            let m = l.line_metrics();
            height = height.max(l.height()); ascent = ascent.max(m.ascent); descent = descent.min(m.descent);
        }
        let units = i64::from(crate::text_run::TEXT_LAYOUT_UNITS);
        let px = |v: f64, nearest: bool| -> Result<i64, ToolkitError> {
            if !v.is_finite() || v.abs() > f64::from(MAX_PIXEL_COUNT) { return Err(err(ErrorKind::InvalidArgument, "entry render: invalid display metrics")); }
            let fixed = (v * units as f64 + 0.5).floor() as i64;
            Ok(if nearest { (fixed + units / 2).div_euclid(units) } else { fixed / units })
        };
        let th = (height.ceil() as i64).max(px(ascent - descent, true)?);
        let bl = px(ascent, false)? + (i64::from(icon_height) - th).max(0) / 2;
        Ok((th.max(i64::from(icon_height)), bl))
    }

    fn layout_attributes(&self) -> Result<Option<LabelAttributes>, ToolkitError> {
        Ok(crate::widget_paint::styled_label_attributes(self.style.computed().text_attributes().as_ref(), self.layout()?.layout_attributes()))
    }

    fn run_base(&self, placeholder: bool) -> EntryRunBase<'_> {
        EntryRunBase {
            description: &self.font_description, font: &self.font, font_size: self.font_size,
            configuration: &self.services.shaping, font_map: Some(&self.font_map), placeholder,
        }
    }

    fn piece_layout(&self, text: &str, width: f64) -> Result<ShapedPieceLayout, ToolkitError> {
        let src = self.layout()?;
        let ph = src.display.kind == EntryDisplayKind::Placeholder;
        let runs = if text == src.paint_text() {
            crate::widget_paint::entry_attribute_runs(self.layout_attributes()?.as_ref(), text, &self.run_base(ph))
                .map_err(|e| render_err("requisition attribute runs", e))?
        } else { None };
        let base = if runs.is_some() { None } else { Some(self.whole_run_style(text)?) };
        let runs = crate::widget_paint::entry_bidi_runs(text, runs, base.as_ref(), self.direction).map_err(|e| render_err("bidi runs", e))?;
        refuse_control_glyphs(text)?;
        let Some(runs) = runs else {
            let style = base.ok_or_else(|| err(ErrorKind::Unsupported, "uniform entry run"))?;
            return Ok(ShapedPieceLayout::single(style.layout(text, width, self.services.missing_glyphs, src.tabs()).map_err(|e| render_err("text layout", e))?));
        };
        let origin = PathPoint::new(0.0, 0.0).map_err(|e| render_err("layout origin", e))?;
        crate::widget_paint::entry_piece_layout(text, &runs, width, self.direction, self.services.missing_glyphs, src.tabs(), origin)
            .map_err(|e| render_err("text layout", e))
    }

    fn whole_run_style(&self, text: &str) -> Result<EntryRunStyle, ToolkitError> {
        let src = self.layout()?;
        let ph = src.display.kind == EntryDisplayKind::Placeholder;
        let resolved = crate::widget_paint::resolve_entry_paint_attributes(self.layout_attributes()?.as_ref(), src.paint_text(), Some(&self.font_description), ph)
            .map_err(|e| render_err("requisition attributes", e))?;
        let mut style = EntryRunStyle::resolve(0..text.len(), &resolved, &self.run_base(ph)).map_err(|e| render_err("requisition font", e))?;
        style.level = u8::from(self.direction == TextShapeDirection::RightToLeft);
        Ok(style)
    }

    fn allocated_text_geometry(&self) -> Result<(PixelRect, PixelRect), ToolkitError> {
        let m = self.style.computed().margin;
        let o = self.entry.inner.allocation.outer.get();
        let w = (i64::from(o.width) - i64::from(m.left) - i64::from(m.right)).max(0) as u32;
        let h = (i64::from(o.height) - i64::from(m.top) - i64::from(m.bottom)).max(0) as u32;
        let bounds = PixelRect::new(i64::from(o.x) + i64::from(m.left), i64::from(o.y) + i64::from(m.top), w, h).map_err(|e| render_err("paint bounds", e))?;
        let t = self.entry.inner.allocation.text.get().ok_or_else(|| err(ErrorKind::InvalidArgument, "entry render: allocation geometry unavailable"))?;
        let ext = |v: i32| u32::try_from(v).map_err(|e| render_err("text extent", e));
        let text = PixelRect::new(i64::from(t.x), i64::from(t.y), ext(t.width)?, ext(t.height)?).map_err(|e| render_err("text bounds", e))?;
        Ok((bounds, text))
    }

    fn text_paint_style(&self, bounds: PixelRect, text: PixelRect) -> Result<WidgetPaintStyle, ToolkitError> {
        let css = self.style.computed();
        css.check_uniform_border_paint().map_err(|e| render_err("border colors", e))?;
        let border = if self.entry.has_frame() { css.border_width } else { 0 };
        let inset = |v: i64| u32::try_from(v - i64::from(border)).map_err(|_| err(ErrorKind::Unsupported, "text allocation outside Entry chrome"));
        let rounded = !css.border_radii.is_right_angled();
        let clear = ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, RgbProfile::Srgb);
        let palette = WidgetPaintPalette {
            background: if rounded { clear } else { css.background },
            border: if rounded { clear } else { css.border },
            text: css.color,
        };
        Ok(WidgetPaintStyle {
            normal: palette, disabled: palette, active: palette, active_disabled: palette,
            border_width: border,
            padding: WidgetPaintPadding {
                left: inset(text.x() - bounds.x())?, top: inset(text.y() - bounds.y())?,
                right: inset(bounds.right() - text.right())?, bottom: inset(bounds.bottom() - text.bottom())?,
            },
            font_size: self.font_size,
            horizontal: WidgetPaintAlignment::Start, vertical: WidgetPaintAlignment::Center,
            missing_glyphs: self.services.missing_glyphs, kerning: TextKerningPolicy::Disabled,
        })
    }

    fn prepare_text_paint(&self, snapshot: WidgetPaintSnapshot, bounds: PixelRect, text: PixelRect, placeholder: ProfiledColor) -> Result<WidgetPaint, ToolkitError> {
        let style = self.text_paint_style(bounds, text)?;
        snapshot.with_entry_font_description(&self.font_description).map_err(|e| render_err("text base description", e))?
            .paint_entry_shaped(self.font.clone(), style, self.services.flatten, placeholder, self.direction, &self.services.shaping)
            .map_err(|e| render_err("text paint", e))
    }

    fn recompute(&self) -> Result<(), ToolkitError> {
        let src = self.layout()?;
        let (bounds, text) = self.allocated_text_geometry()?;
        let paint = self.text_paint(bounds, text, self.style.computed().color)?;
        let g = paint.entry_scroll_geometry().map_err(|e| render_err("recompute geometry", e))?;
        let off = self.entry.adjust_scroll(src, g).map_err(|e| render_err("entry", e))?;
        let area = self.entry.get_text_area().or_else(|_| self.entry.get_text_area_size_default()).map_err(|e| render_err("entry", e))?;
        let x = pixel((i64::from(g.strong_cursor_x) - i64::from(off)).clamp(0, i64::from(area.width.max(0)))).map_err(|e| render_err("entry", e))?;
        self.entry.input_method_effect(|c| c.set_cursor_location(GdkRectangle { x, y: 0, width: 0, height: area.height.max(0) }))
            .map_err(|e| render_err("entry", e))
    }

    fn text_paint(&self, bounds: PixelRect, text: PixelRect, color: ProfiledColor) -> Result<WidgetPaint, ToolkitError> {
        let mut snapshot = WidgetPaintSnapshot::capture_entry_layout(&self.entry, self.layout()?, bounds)
            .map_err(|e| render_err("paint capture", e))?.with_entry_baseline(self.entry.text_area_baseline());
        if self.progress.visible() {
            let css = self.style.computed();
            let pcss = self.progress_style()?.computed();
            if !pcss.box_shadows.is_empty() || !pcss.border_radii.is_right_angled() {
                return Err(err(ErrorKind::Unsupported, "rounded or shadowed Entry progress"));
            }
            let b = u64::from(css.border_width);
            let ext = |v: u64| u32::try_from(v).map_err(|e| render_err("progress extent", e));
            let allocation = PixelRect::new(
                bounds.x() + i64::from(css.padding.left) + i64::from(css.border_width),
                bounds.y() + i64::from(css.padding.top) + i64::from(css.border_width),
                ext(u64::from(bounds.width()).saturating_sub(u64::from(css.padding.left) + u64::from(css.padding.right) + 2 * b))?,
                ext(u64::from(bounds.height()).saturating_sub(u64::from(css.padding.top) + u64::from(css.padding.bottom) + 2 * b))?,
            ).map_err(|e| render_err("progress allocation", e))?;
            let [pl, _, pr, _] = box_insets(&pcss);
            let min_w = i64::from(pcss.minimum_width) + pl + pr;
            let geom = self.progress.geometry(EntryProgressLayout {
                allocation, clip: bounds, minimum_width: ext(min_w as u64)?, direction: self.entry.widget().direction(),
            }).map_err(|e| render_err("entry", e))?;
            snapshot = snapshot.with_entry_progress_style(geom, pcss).map_err(|e| render_err("progress capture", e))?;
        }
        self.prepare_text_paint(snapshot, bounds, text, color)
    }

    fn located_layout(&self) -> Result<(ShapedPieceLayout, (i32, i32)), ToolkitError> {
        let origin = PathPoint::new(0.0, 0.0).map_err(|e| render_err("layout origin", e))?;
        let (bounds, text) = self.allocated_text_geometry()?;
        let paint = self.text_paint(bounds, text, self.style.computed().color)?
            .with_entry_scroll_offset(self.entry.get_scroll_offset()).map_err(|e| render_err("layout position", e))?;
        if let Some(layout) = paint.into_shaped_piece_layout() {
            let dev = layout.origin();
            let fl = |v: f64| pixel(v.floor() as i64).map_err(|e| render_err("entry", e));
            return Ok((layout.positioned(origin).map_err(|e| render_err("layout origin", e))?, (fl(dev.x())?, fl(dev.y())?)));
        }
        let layout = self.piece_layout(self.layout()?.paint_text(), f64::from(MAX_PIXEL_COUNT))?;
        let x = pixel(text.x() - i64::from(self.entry.get_scroll_offset())).map_err(|e| render_err("entry", e))?;
        let y = pixel(text.y()).map_err(|e| render_err("entry", e))?;
        Ok((layout, (x, y)))
    }

    fn cursor_locations(&self) -> Result<EntryCursorLocations, ToolkitError> {
        let src = self.layout()?;
        let (bounds, text) = self.allocated_text_geometry()?;
        let paint = self.text_paint(bounds, text, self.style.computed().color)?;
        let off = self.entry.get_scroll_offset();
        let Some(txt) = paint.shaped_layout_text() else { return Ok(EntryCursorLocations { cursor: -off, bound: -off }); };
        let c_byte = src.standard_cursor_byte().map_err(|e| render_err("entry", e))?;
        let b_byte = scalar_byte(txt, src.selection().anchor);
        let x = |byte: usize| -> Result<i32, ToolkitError> {
            Ok(shaped_cursor_pixels(&paint, byte.min(txt.len())).map_err(|e| render_err("cursor location", e))?.strong_x.saturating_sub(off))
        };
        Ok(EntryCursorLocations { cursor: x(c_byte)?, bound: x(b_byte)? })
    }

    fn drag_icon(&self, text: &str) -> Result<(CpuSurface, i32), ToolkitError> {
        let src = self.layout()?;
        let (bounds, area) = self.allocated_text_geometry()?;
        let paint = self.text_paint(bounds, area, self.style.computed().color)?;
        let sel = src.selection();
        let sel_x = match paint.shaped_layout_text() {
            Some(t) => {
                let x = |s: usize| -> Result<i32, ToolkitError> {
                    Ok(shaped_cursor_pixels(&paint, scalar_byte(t, s)).map_err(|e| render_err("drag range", e))?.strong_x)
                };
                x(sel.anchor)?.min(x(sel.cursor)?)
            }
            None => 0,
        };
        let text_x = pixel(area.x() - i64::from(self.entry.widget().allocation().x)).map_err(|e| render_err("entry", e))?;
        let sel_x = text_x + sel_x - self.entry.get_scroll_offset();
        let layout = self.drag_icon_layout(text)?;
        let w = layout.lines().iter().map(|l| l.width()).fold(0.0_f64, f64::max).ceil().max(1.0);
        let h = layout.height().ceil().max(1.0);
        let dims = PixelDimensions::new(w as u32, h as u32).map_err(|e| render_err("drag icon size", e))?;
        let surf = CpuSurface::new(dims, RgbaPixel::TRANSPARENT).map_err(|e| render_err("drag icon surface", e))?;
        let target = Rc::new(RefCell::new(surf));
        let fills = layout.vector_fills(self.services.flatten, self.style.computed().color).map_err(|e| render_err("drag icon text", e))?;
        WidgetDrawContext::new(target.clone(), dims.bounds())
            .paint_vector_paints(&crate::cell_renderer::CellPaint::from_fills(fills).clipped_fills)
            .map_err(|e| render_err("drag icon paint", e))?;
        let out = target.borrow().clone();
        Ok((out, sel_x))
    }

    fn drag_icon_layout(&self, text: &str) -> Result<ShapedTextLayout, ToolkitError> {
        let build = |txt: &str, w: f64, wrap| {
            let origin = PathPoint::new(0.0, 0.0).map_err(|e| render_err("drag icon origin", e))?;
            let mut opts = ShapedTextLayoutOptions::new(origin, w, self.font_size, self.direction);
            opts.missing_glyphs = self.services.missing_glyphs;
            opts.wrap = wrap;
            ShapedTextLayout::from_text_clipped(self.font.clone(), txt, opts, &self.services.shaping).map_err(|e| render_err("drag icon layout", e))
        };
        let nat = build(text, f64::from(MAX_PIXEL_COUNT), Default::default())?;
        let w = nat.lines().iter().map(|l| l.width()).fold(0.0_f64, f64::max).min(ENTRY_DRAG_ICON_MAX_WIDTH);
        let wrap = ShapedTextWrapMode::WordCluster;
        let layout = build(text, w, wrap)?;
        let lines = layout.lines();
        if lines.len() < ENTRY_DRAG_ICON_MAX_LINES { return Ok(layout); }
        let kept = ENTRY_DRAG_ICON_MAX_LINES / 2;
        let mut lim = String::new();
        for l in &lines[..kept] { lim.push_str(text.get(l.source_range()).unwrap_or_default()); }
        lim.push_str(ENTRY_DRAG_ICON_ELLIPSIS);
        for l in &lines[lines.len() - kept..] { lim.push_str(text.get(l.source_range()).unwrap_or_default()); }
        build(&lim, w, wrap)
    }

    fn hit_test(&self, widget_x: f64) -> Result<EntryHit, ToolkitError> {
        let src = self.layout()?;
        let (layout, (off_x, _)) = self.located_layout()?;
        let x = widget_x + f64::from(self.entry.widget().allocation().x) - f64::from(off_x);
        let text = layout.text();
        let piece = layout.piece_at_x(x);
        let (local, mut trailing, on_line) = layout_x_to_index(piece.layout(), x)?;
        let mut idx = piece.bytes().start + local;
        let preedit = src.preedit_byte_range();
        let mut display = text.to_owned();
        if !preedit.is_empty() && src.display.kind != EntryDisplayKind::Placeholder && preedit.end <= text.len() {
            if idx >= preedit.end { idx -= preedit.len(); } else if idx >= preedit.start { idx = preedit.start; trailing = 0; }
            display.replace_range(preedit, "");
        }
        let grapheme = display.get(..idx.min(display.len())).unwrap_or_default().chars().count();
        Ok(EntryHit { position: grapheme + trailing, grapheme: on_line.then_some(grapheme) })
    }

    fn draw(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let src = self.layout()?;
        let css = self.style.computed();
        let placeholder = if src.display.kind == EntryDisplayKind::Placeholder {
            if !self.entry.widget().is_effectively_sensitive() {
                css.color
            } else {
                let fallback = ProfiledColor::new([ENTRY_PLACEHOLDER_CHANNEL; 3], 1.0, RgbProfile::Srgb)
                    .map_err(|e| err_msg(ErrorKind::Style, format!("entry render: color: {e:?}")))?;
                self.context.lookup_color("placeholder_text_color").map_err(|e| render_err("placeholder color", e))?.unwrap_or(fallback)
            }
        } else { css.color };
        let collapsed = src.display.selection_anchor == src.display.cursor;
        let caret = src.display.focused && self.entry.editable().get_editable() && collapsed;
        let caret_aspect = if caret || self.entry.inner.pointer.dnd_position.get().is_some() {
            match self.context.get_style_property("cursor-aspect-ratio").map_err(|e| render_err("cursor aspect", e))? {
                crate::style_values::StyleValue::Number(v) if v.is_finite() && v >= 0.0 => v,
                _ => return Err(err(ErrorKind::Unsupported, "cursor aspect value")),
            }
        } else { 0.0 };
        if !css.box_shadows.is_empty() { return Err(err(ErrorKind::Unsupported, "shadowed Entry chrome")); }
        let (bounds, text) = self.allocated_text_geometry()?;
        if bounds.is_empty() || draw.context.clip.intersection(bounds).is_none() { return Ok(()); }
        let mut painted = self.entry.scroll_paint(src, self.text_paint(bounds, text, placeholder)?)?;
        let cursor = if caret && !self.entry.inner.blink.hidden.get() {
            painted.entry_cursor_geometry().map_err(|e| render_err("cursor geometry", e))?
        } else { None };
        let dnd_cursor = match (self.entry.inner.pointer.dnd_position.get(), painted.shaped_layout_text()) {
            (Some(p), Some(t)) => Some(painted.shaped_cursor_positions(scalar_byte(t, p)).map_err(|e| render_err("drop cursor", e))?),
            _ => None,
        };
        if !collapsed && src.display.kind != EntryDisplayKind::Placeholder {
            let sel = self.child_style("selection", &[])?.computed();
            if sel.background_image.is_some() || !sel.box_shadows.is_empty() {
                return Err(err(ErrorKind::Unsupported, "selection background image or shadow"));
            }
            painted = painted.with_entry_selection(
                WidgetTextSelectionPolicy::BackgroundAndForeground { background: sel.background, foreground: sel.color },
                self.services.flatten,
            ).map_err(|e| render_err("selection paint", e))?;
        }
        let rounded = !css.border_radii.is_right_angled();
        if rounded {
            let border = if self.entry.has_frame() { css.border_width } else { 0 };
            let mut bcss = css.clone();
            bcss.border_width = border;
            if !draw.context.paint_rounded_css_box(bounds, &bcss).map_err(|e| render_err("rounded box", e))? {
                let fills = crate::css_paint::CssBoxPainter::rounded_fills(&css, bounds, draw.context.clip, border).map_err(|e| render_err("rounded frame", e))?;
                draw.context.paint_vector_paints(&fills).map_err(|e| render_err("rounded paint", e))?;
            }
        }
        let mut mixed = painted.with_background_image((!rounded).then_some(&css)).map_err(|e| render_err("background paint", e))?;
        let mut carets = Vec::new();
        for c in dnd_cursor.into_iter().chain(cursor) {
            let cw = (c.height * caret_aspect).ceil().max(ENTRY_MIN_CARET_WIDTH);
            if !cw.is_finite() || cw > f64::from(MAX_PIXEL_COUNT) || c.height > f64::from(MAX_PIXEL_COUNT) {
                return Err(err(ErrorKind::Unsupported, "cursor pixel extent"));
            }
            let clip = VectorClipRect::from_rect(text).map_err(|e| render_err("cursor clip", e))?;
            let mut stems = vec![(c.strong_x, css.caret_color)];
            if c.weak_x.round() != c.strong_x.round() { stems.push((c.weak_x, css.secondary_caret_color)); }
            for (x, color) in stems {
                let rightmost = (text.right() - cw as i64).max(text.x());
                let rect = PixelRect::new((x.round() as i64).clamp(text.x(), rightmost), c.top.floor() as i64, cw as u32, c.height.ceil() as u32)
                    .map_err(|e| render_err("cursor bounds", e))?;
                let fill = crate::widget_paint::rectangle_fill(rect, color, self.services.flatten).map_err(|e| render_err("cursor paint", e))?;
                carets.push((rect, VectorClippedPaintFill { fill: fill.into(), clip: Some(clip) }));
            }
        }
        let mut icons = self.icon_gadgets(draw.context.device_scale())?;
        for icon in &mut icons { mixed.paints.append(&mut icon.chrome); }
        let mut ctx = draw.context.clone();
        ctx.clip = ctx.clip.intersection(bounds).ok_or_else(|| err(ErrorKind::Unsupported, "empty paint clip"))?;
        ctx.paint_vector_paints_with_compositing(&mixed.paints, VectorCompositing::LinearSamples).map_err(|e| render_err("vector output", e))?;
        for (rect, caret) in carets {
            if let Some(clip) = ctx.clip.intersection(rect) {
                let mut narrow = ctx.clone();
                narrow.clip = clip;
                narrow.paint_vector_paints_with_compositing(std::slice::from_ref(&caret), VectorCompositing::LinearSamples)
                    .map_err(|e| render_err("cursor output", e))?;
            }
        }
        for icon in icons {
            if let Some(image) = icon.image { ctx.paint_image(&image, icon.content).map_err(|e| render_err("icon output", e))?; }
        }
        Ok(())
    }

    fn icon_gadgets(&self, scale: crate::scaling::ScaleFactor) -> Result<Vec<EntryIconGadget>, ToolkitError> {
        let (boxes, slots) = (self.entry.inner.allocation.icons.get(), self.entry.inner.icons.borrow().slots.clone());
        let mut gadgets = Vec::new();
        for pos in EntryIconPosition::ALL {
            let slot = &slots[pos.index()];
            let Some(outer) = boxes.and_then(|b| b[pos.index()]) else { continue };
            if !slot.created || slot.image.storage_type() == ImageStorageType::Empty || outer.width <= 0 || outer.height <= 0 { continue; }
            let css = self.entry.icon_allocation_style(pos, slot.sensitive).map_err(|e| render_err("entry", e))?.computed();
            if !css.box_shadows.is_empty() || !css.border_radii.is_right_angled() || css.background_image.is_some()
                || !css.icon_shadows.is_empty() || css.icon_transform.matrix() != Some(crate::vector_transform::VectorTransform::IDENTITY)
            { return Err(err(ErrorKind::Unsupported, "Entry icon gadget shadow, radius, image or transform")); }
            css.check_uniform_border_paint().map_err(|e| render_err("icon border colors", e))?;
            let inset = |r: PixelRect, [l, t, ri, b]: [i64; 4]| PixelRect::new(
                r.x() + l, r.y() + t, (i64::from(r.width()) - l - ri).max(0) as u32, (i64::from(r.height()) - t - b).max(0) as u32,
            ).map_err(|e| render_err("icon box", e));
            let outer = PixelRect::new(i64::from(outer.x), i64::from(outer.y), outer.width as u32, outer.height as u32).map_err(|e| render_err("icon allocation", e))?;
            let border_box = inset(outer, [css.margin.left, css.margin.top, css.margin.right, css.margin.bottom].map(i64::from))?;
            let pad_box = inset(border_box, [i64::from(css.border_width); 4])?;
            let content = inset(pad_box, [css.padding.left, css.padding.top, css.padding.right, css.padding.bottom].map(i64::from))?;
            let mut chrome = vec![self.icon_fill(border_box, css.background)?];
            if css.border_width > 0 {
                let (x, y, w, h) = (border_box.x(), border_box.y(), border_box.width(), border_box.height());
                let s = css.border_width.min(w).min(h);
                for (rx, ry, rw, rh) in [(x, y, w, s), (x, border_box.bottom() - i64::from(s), w, s), (x, y, s, h), (border_box.right() - i64::from(s), y, s, h)] {
                    chrome.push(self.icon_fill(PixelRect::new(rx, ry, rw, rh).map_err(|e| render_err("icon border", e))?, css.border)?);
                }
            }
            let image = match self.icon_snapshot(&slot.image, css.icon_effect, scale) {
                Ok(p) => p,
                Err(e) => { self.entry.inner.render_error.replace(Some(e)); None }
            };
            gadgets.push(EntryIconGadget { chrome, image, content });
        }
        Ok(gadgets)
    }

    fn icon_fill(&self, rect: PixelRect, color: ProfiledColor) -> Result<VectorClippedPaintFill, ToolkitError> {
        let fill = crate::widget_paint::rectangle_fill(rect, color, self.services.flatten).map_err(|e| render_err("icon chrome paint", e))?;
        Ok(VectorClippedPaintFill { fill: fill.into(), clip: None })
    }

    fn icon_snapshot(&self, image: &Image, effect: CssIconEffect, scale: crate::scaling::ScaleFactor) -> Result<Option<ImageSnapshot>, ToolkitError> {
        let snap = image.prepare_snapshot_at_scale(scale).map_err(|e| render_err("icon source", e))?;
        let Some(pixels) = snap.storage.pixels().cloned() else { return Ok(None); };
        let [w, h] = entry_icon_pixel_size(&snap).map_err(|e| render_err("entry", e))?;
        if w <= 0 || h <= 0 { return Ok(None); }
        let target_w = scale.snap_edge(w).unwrap_or(w).max(1) as u32;
        let target_h = scale.snap_edge(h).unwrap_or(h).max(1) as u32;
        let dims = pixels.dimensions();
        let pixels = if dims.width() == target_w && dims.height() == target_h {
            pixels
        } else {
            crate::image::scale_icon_pixels(pixels, target_w, target_h).map_err(|e| render_err("icon scale", e))?
        };
        let pixels = crate::icon_set::apply_icon_effect(pixels, effect).map_err(|e| render_err("icon effect", e))?;
        let mut out = ImageSnapshot::from_pixels(pixels);
        out.logical_dimensions = Some(PixelDimensions::new(w as u32, h as u32).map_err(|e| render_err("icon size", e))?);
        Ok(Some(out))
    }
}

struct EntryIconGadget { chrome: Vec<VectorClippedPaintFill>, image: Option<ImageSnapshot>, content: PixelRect }

struct EntryWidgetClass(Weak<Inner>);
impl EntryWidgetClass {
    fn entry(&self) -> Option<Entry> { self.0.upgrade().map(|inner| Entry { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> (WidgetAxisSize, i32) {
        let unmeasured = (WidgetAxisSize { minimum: -1, natural: -1 }, -1);
        let Some(entry) = self.entry() else { return unmeasured; };
        match EntryRenderer::new(entry.clone(), matches!(axis, WidgetLayoutAxis::Vertical)).and_then(|r| r.measure(axis, for_size)) {
            Ok(m) => m,
            Err(e) => { entry.inner.render_error.replace(Some(e)); unmeasured }
        }
    }
    fn dispatch_popup(&self, ev: &WidgetEvent) -> bool { self.entry().is_some_and(|e| e.popup_for_event(&ev.event)) }
}

impl crate::widget::WidgetClass for EntryWidgetClass {
    fn grab_focus(&self, widget: &WidgetState) -> Result<bool, WidgetError> {
        match self.entry() { Some(e) => e.grab_focus_selecting(), None => widget.grab_focus_default() }
    }
    fn mnemonic_activate(&self, widget: &WidgetState, _: bool) -> Result<bool, WidgetError> { widget.grab_focus()?; Ok(true) }
    fn realize(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        widget.realize_default()?;
        if let Some(e) = self.entry() {
            e.realize_text_area()?;
            for p in EntryIconPosition::ALL { e.realize_icon_window(p)?; }
            e.update_cursors()?;
            e.recompute();
            e.update_primary_selection();
        }
        Ok(())
    }
    fn state_flags_changed(&self, change: &WidgetStateFlagsChange) {
        let toggled = change.previous.contains(WidgetStateFlags::INSENSITIVE) != change.current.contains(WidgetStateFlags::INSENSITIVE);
        if toggled && change.widget.get_realized() { if let Some(e) = self.entry() { let _ = e.update_cursors(); } }
    }
    fn map<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = widget.map_default().await?;
            if let Some(e) = self.entry() { e.show_input_windows().await?; }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = if let Some(e) = self.entry() { e.hide_input_windows().await? } else { None };
            Ok(first.or(widget.unmap_default().await?))
        })
    }
    fn unrealize<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = if let Some(e) = self.entry() { e.unrealize_input_windows().await? } else { None };
            Ok(first.or(widget.unrealize_default().await?))
        })
    }
    fn style_updated(&self, _: &WidgetState) {
        if let Some(e) = self.entry() {
            let _g = FlagGuard::enter(&e.inner.styling);
            e.update_cached_style_values();
            e.recompute();
        }
    }
    fn scroll_event(&self, ev: &WidgetEvent) -> bool { self.entry().is_some_and(|e| e.handle_scroll_event(&ev.event)) }
    fn retire_signal_handlers(&self, _: &WidgetState) {
        if let Some(e) = self.entry() {
            let i = &e.inner;
            i.activated.disconnect_all(); i.activated_after.disconnect_all();
            i.insert_action.disconnect_all(); i.delete_from_cursor.disconnect_all(); i.move_cursor.disconnect_all();
            i.preedit_changed.disconnect_all(); i.popup.normal.disconnect_all(); i.popup.after.disconnect_all();
            i.icon_input.disconnect_all(); i.editable.retire_signal_handlers();
        }
    }
    fn query_tooltip(&self, query: &WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        self.entry().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget tooltip: stale"))?
            .query_allocated_icon_tooltip(query)
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size).0 }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { true }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, w: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let (sz, bl) = self.measure(WidgetLayoutAxis::Vertical, w);
        (sz, WidgetBaselines { minimum: bl, natural: bl })
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let e = self.entry().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        EntryRenderer::new(e, true).and_then(|r| r.draw(draw)).map(|()| false)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {e:?}")))
    }
    fn size_allocate(&self, _: &WidgetState, allocation: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let e = self.entry().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        e.allocate_geometry(allocation, baseline)?;
        e.place_input_windows().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {e:?}")))
    }
    fn drag_begin(&self, ev: &WidgetDragSourceEvent) { if let Some(e) = self.entry() { let _ = e.drag_begin_text(ev); } }
    fn drag_data_get(&self, req: &WidgetDragDataRequest) { if let Some(e) = self.entry() { let _ = e.drag_data_get_text(req); } }
    fn drag_data_delete(&self, _: &WidgetDragSourceEvent) { if let Some(e) = self.entry() { let _ = e.drag_data_delete_text(); } }
    fn drag_motion(&self, ev: &WidgetDragDestinationEvent) -> bool { if let Some(e) = self.entry() { let _ = e.drag_motion_text(ev); } true }
    fn drag_leave(&self, _: &WidgetDragLeave) { if let Some(e) = self.entry() { let _ = e.drag_leave_text(); } }
    fn drag_drop(&self, ev: &WidgetDragDestinationEvent) -> bool { if let Some(e) = self.entry() { let _ = e.drag_drop_text(ev); } true }
    fn drag_data_received(&self, ev: &WidgetDragDataReceived) { if let Some(e) = self.entry() { let _ = e.drag_data_received_text(ev); } }
    fn event(&self, ev: &WidgetEvent) -> bool { self.entry().is_some_and(|e| e.icon_window_event(&ev.event)) }
    fn enter_notify_event(&self, ev: &WidgetEvent) -> bool {
        if let Some(e) = self.entry() { e.icon_window_crossing(&ev.event, true); }
        ev.widget.button_event_default(ev)
    }
    fn leave_notify_event(&self, ev: &WidgetEvent) -> bool {
        if let Some(e) = self.entry() { e.icon_window_crossing(&ev.event, false); }
        ev.widget.button_event_default(ev)
    }
    fn button_press_event(&self, ev: &WidgetEvent) -> bool {
        let handled = ev.widget.dispatch_event_controllers(&ev.event, PropagationPhase::Bubble);
        if !handled && !ev.widget.is_destroyed() && ev.event.triggers_context_menu() { return self.dispatch_popup(ev); }
        handled
    }
    fn key_press_event(&self, ev: &WidgetEvent) -> bool {
        if let Some(e) = self.entry() { let _ = e.reset_cursor_blink(); let _ = e.selection_bubble_unset(); }
        let handled = ev.widget.key_event_default(ev);
        if handled || ev.widget.is_destroyed() { return handled; }
        let mods = ev.event.get_state().unwrap_or(0) & (ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META);
        let popup_key = matches!(ev.event.get_keyval(), Some(ENTRY_POPUP_MENU_KEYVAL) if mods == 0)
            || matches!(ev.event.get_keyval(), Some(ENTRY_POPUP_F10_KEYVAL) if mods == ACCEL_SHIFT);
        if popup_key && self.dispatch_popup(ev) { return true; }
        if ev.widget.is_destroyed() { return false; }
        self.entry().and_then(|e| e.search_owner()).is_some_and(|s| s.dispatch_binding_event(&ev.event))
    }
    fn popup_menu(&self, _: &WidgetState) -> Result<bool, WidgetError> {
        let Some(e) = self.entry() else { return Ok(false); };
        Ok(e.request_popup(EntryPopupKind::ContextMenu).is_ok())
    }
}

#[derive(Default)]
struct EntryPopupState {
    populate_all: Cell<bool>,
    normal: Signal<EntryPopupRequest>,
    after: Signal<EntryPopupRequest>,
    triggers: RefCell<Vec<GdkEvent>>,
    current: RefCell<Option<Popover>>,
    current_menu: RefCell<Option<crate::menu::Menu>>,
}

impl Drop for EntryPopupState {
    fn drop(&mut self) {
        if let Some(p) = self.current.get_mut().take() {
            if !p.widget().is_destroyed() && p.widget().is_visible() { let _ = p.popdown(); }
        }
        if let Some(m) = self.current_menu.get_mut().take() {
            if !m.widget().is_destroyed() && m.widget().is_visible() { let _ = m.popdown(); }
        }
    }
}

impl Entry {
    pub fn get_populate_all(&self) -> bool { self.inner.popup.populate_all.get() }
    pub fn set_populate_all(&self, populate: bool) {
        if !self.write_refused() && self.inner.popup.populate_all.replace(populate) != populate {
            self.notify_property(EntryProperty::PopulateAll);
        }
    }
    pub fn connect_populate_popup(&self, after: bool, cb: impl Fn(&EntryPopupRequest) + 'static) -> HandlerId {
        if after { self.inner.popup.after.connect(cb) } else { self.inner.popup.normal.connect(cb) }
    }
    pub fn disconnect_populate_popup(&self, handler: HandlerId) -> bool {
        self.inner.popup.normal.disconnect(handler) || self.inner.popup.after.disconnect(handler)
    }

    fn emit_popup_population(&self, popup: &OwnedWidget, kind: Option<EntryPopupKind>) -> Result<(), ToolkitError> {
        popup.widget_state().ensure_live()?;
        let st = &self.inner.popup;
        let (n_ids, a_ids) = (st.normal.snapshot_ids(), st.after.snapshot_ids());
        let req = EntryPopupRequest {
            entry: self.clone(), popup: popup.clone(), kind,
            trigger_event: st.triggers.borrow().last().cloned(), stopped: Cell::new(false),
        };
        let stop = || req.stopped.get() || self.widget().is_destroyed() || popup.widget_state().is_destroyed();
        st.normal.emit_in(&req, &n_ids, |_, ()| false, stop);
        if !stop() { st.after.emit_in(&req, &a_ids, |_, ()| false, stop); }
        Ok(())
    }

    pub fn request_popup(&self, kind: EntryPopupKind) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if kind == EntryPopupKind::Touch {
            return self.show_selection_bubble();
        }
        let editable = self.editable().get_editable();
        let visible_text = self.get_visibility();
        let sel = self.editable().selection_bounds();
        let has_sel = sel.start != sel.end;
        let has_text = !self.editable().text().is_empty();
        let env = crate::menu::MenuEnvironment::for_widget(&self.widget());
        let menu = crate::menu::Menu::new(&env)?;
        let items: [(&str, bool, fn(&Entry)); 5] = [
            ("Cu_t", editable && has_sel && visible_text, |e| { let _ = e.cut_clipboard(); }),
            ("_Copy", has_sel && visible_text, |e| { let _ = e.copy_clipboard(); }),
            ("_Paste", editable, |e| { let _ = e.paste_clipboard(); }),
            ("_Delete", editable && has_sel, |e| { let _ = e.editable().delete_selection(); }),
            ("Select _All", has_text, |e| { let _ = e.select_all(); }),
        ];
        for (idx, (label, sensitive, action)) in items.into_iter().enumerate() {
            if idx == 4 {
                let sep = crate::menu::MenuItem::new()?;
                sep.widget().show()?;
                menu.shell().append(&sep)?;
            }
            let item = crate::menu::MenuItem::new_with_mnemonic(label)?;
            item.widget().set_sensitive(sensitive)?;
            let weak = self.downgrade();
            item.connect_activate(move |_| {
                if let Some(e) = weak.upgrade() { action(&e); }
            });
            item.widget().show()?;
            menu.shell().append(&item)?;
        }
        menu.attach_to_widget(&self.widget(), None)?;
        if let Some(old) = self.inner.popup.current.take()
            && !old.widget().is_destroyed() && old.widget().is_visible()
        {
            let _ = old.popdown();
        }
        if let Some(old) = self.inner.popup.current_menu.replace(Some(menu.clone()))
            && !old.widget().is_destroyed() && old.widget().is_visible()
        {
            let _ = old.popdown();
        }
        self.emit_popup_population(&OwnedWidget::new(menu.clone()), Some(kind))?;
        if self.widget().is_destroyed() || menu.widget().is_destroyed() {
            return Ok(());
        }
        let trigger = self.inner.popup.triggers.borrow().last().cloned();
        crate::menu::present_context_menu(&menu, &self.widget(), trigger.as_ref())
    }

    pub fn show_popup(&self, popup: &Popover, kind: EntryPopupKind) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let invalid = || err(ErrorKind::InvalidArgument, "entry popup: invalid popup");
        let child = popup.child().ok_or_else(invalid)?;
        let anchored = |p: &Popover| p.get_relative_to().is_some_and(|a| a.shares_state_with(&self.widget()));
        if popup.widget().is_destroyed() || popup.widget().is_visible() || child.widget_state().is_destroyed()
            || (kind == EntryPopupKind::ContextMenu && child.downcast_ref::<crate::menu::Menu>().is_none()) || !anchored(popup)
        { return Err(invalid()); }
        if let Some(old) = self.inner.popup.current_menu.take()
            && !old.widget().is_destroyed() && old.widget().is_visible()
        {
            let _ = old.popdown();
        }
        if let Some(old) = self.inner.popup.current.replace(Some(popup.clone())) {
            if !old.widget().shares_state_with(&popup.widget()) && !old.widget().is_destroyed() && old.widget().is_visible() {
                old.popdown()?;
            }
        }
        let ok = || !self.widget().is_destroyed() && !popup.widget().is_destroyed() && !child.widget_state().is_destroyed() && anchored(popup);
        if ok() && (kind == EntryPopupKind::ContextMenu || self.get_populate_all()) { self.emit_popup_population(&child, Some(kind))?; }
        if ok() { popup.popup()?; }
        Ok(())
    }

    pub(crate) fn current_popup(&self) -> Option<Popover> { self.inner.popup.current.borrow().clone() }
}

#[derive(Clone)]
pub struct EntryClipboardServices { pub clipboard: Clipboard, pub context: MainContext }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryClipboardRequestId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryClipboardOperation { Copy, Cut, Paste, PastePrimary { position: usize } }

impl From<EntryClipboardKind> for EntryClipboardOperation {
    fn from(v: EntryClipboardKind) -> Self {
        match v { EntryClipboardKind::Copy => Self::Copy, EntryClipboardKind::Cut => Self::Cut }
    }
}

#[derive(Debug)]
pub struct EntryClipboardCompletion {
    pub request: EntryClipboardRequestId,
    pub operation: EntryClipboardOperation,
    pub result: Result<bool, ToolkitError>,
}

struct EntryClipboardTask { request: EntryClipboardRequestId, context: MainContext, task: TaskId, armed: bool }
impl Drop for EntryClipboardTask {
    fn drop(&mut self) { if self.armed { self.context.cancel(self.task); } }
}

#[derive(Default)]
struct EntryClipboardState {
    services: RefCell<Option<Rc<EntryClipboardServices>>>,
    primary_owner: RefCell<Option<ClipboardOwner>>,
    primary_busy: Cell<bool>, primary_dirty: Cell<bool>, primary_releasing: Cell<bool>,
    tasks: RefCell<Vec<EntryClipboardTask>>,
    completed: Signal<EntryClipboardCompletion>,
}
impl EntryClipboardState { fn cancel(&self) { drop(self.tasks.take()); } }

enum EntryClipboardTransportResult { Ownership(bool), Text(Option<String>) }
type EntryClipboardFuture = Pin<Box<dyn Future<Output = Result<EntryClipboardTransportResult, ToolkitError>>>>;

impl Entry {
    pub fn set_clipboard_services(&self, services: Option<EntryClipboardServices>) -> Result<(), ToolkitError> {
        if let Some(s) = &services {
            let display = s.clipboard.get_display();
            if display.is_closed() { return Err(err(ErrorKind::Unavailable, "entry: clipboard unavailable")); }
            let same = match self.widget().get_display() {
                Ok(cur) => cur == display,
                Err(ref e) if format!("{e:?}").to_ascii_lowercase().contains("missing") => true,
                Err(_) => false,
            };
            if s.clipboard.get_selection().name() != "CLIPBOARD" || !same {
                return Err(err(ErrorKind::InvalidArgument, "entry: clipboard display mismatch"));
            }
        }
        self.inner.clipboard.cancel();
        drop(self.inner.clipboard.services.replace(services.map(Rc::new)));
        Ok(())
    }

    fn primary_owner(&self) -> ClipboardOwner {
        self.inner.clipboard.primary_owner.borrow_mut().get_or_insert_with(|| ClipboardOwner::new(self.downgrade())).clone()
    }

    fn update_primary_selection(&self) {
        if !self.widget().get_realized() { return; }
        let Some(services) = self.selection_services(true) else { return };
        let state = &self.inner.clipboard;
        if state.primary_busy.get() { state.primary_dirty.set(true); return; }
        let (clipboard, owner, bounds, weak) = (services.clipboard.clone(), self.primary_owner(), self.editable().selection_bounds(), self.downgrade());
        let work: Pin<Box<dyn Future<Output = ()>>> = if bounds.start != bounds.end {
            let Ok(targets) = TEXT_ENCODING_TARGETS.iter().map(|n| SelectionTarget::new(n)).collect::<Result<Vec<_>, _>>() else { return };
            let src = weak.clone();
            let get: ClipboardGet = Rc::new(move |cb, target, _| {
                let entry = src.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: closed"))?;
                let d = entry.display_snapshot(true, WidgetLayoutDirection::LeftToRight);
                let (s, e) = (d.selection_anchor.min(d.cursor), d.selection_anchor.max(d.cursor));
                if s == e || d.kind == EntryDisplayKind::Placeholder {
                    return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: unavailable"));
                }
                let mut data = SelectionData::new(cb.get_selection(), target.clone());
                data.set_text(&d.text[scalar_byte(&d.text, s)..scalar_byte(&d.text, e)])
                    .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("clipboard: codec: {e:?}")))?;
                Ok(data)
            });
            let src = weak.clone();
            let clear: ClipboardClear = Rc::new(move |_| {
                if let Some(e) = src.upgrade().filter(|e| {
                    let (st, b) = (&e.inner.clipboard, e.editable().selection_bounds());
                    !st.primary_releasing.get() && !(st.primary_busy.get() && b.start != b.end)
                }) { e.deselect_at_cursor(); }
            });
            let claim = clipboard.set_with_owner(targets, get, Some(clear), &owner);
            let src = weak.clone();
            Box::pin(async move { if let (Ok(false), Some(e)) = (claim.await, src.upgrade()) { e.deselect_at_cursor(); } })
        } else {
            let req = clipboard.request_owner();
            Box::pin(async move {
                let ours = req.await.ok().flatten().is_some_and(|c| c.downcast_ref::<WeakEntry>().is_some_and(|e| e.ptr_eq(&weak)));
                if ours {
                    if let Some(e) = weak.upgrade() { e.inner.clipboard.primary_releasing.set(true); }
                    let _ = clipboard.clear().await;
                    if let Some(e) = weak.upgrade() { e.inner.clipboard.primary_releasing.set(false); }
                }
            })
        };
        state.primary_busy.set(true);
        let src = self.downgrade();
        services.context.spawn_local(async move {
            work.await;
            if let Some(e) = src.upgrade() {
                e.inner.clipboard.primary_busy.set(false);
                if e.inner.clipboard.primary_dirty.replace(false) { e.update_primary_selection(); }
            }
        });
    }

    pub(crate) fn deselect_at_cursor(&self) {
        let m = self.editable();
        if !m.selection_bounds().is_empty() { let c = m.get_position(); m.select_region(c, Some(c)); }
    }

    fn selection_services(&self, primary: bool) -> Option<Rc<EntryClipboardServices>> {
        if !primary { if let Some(s) = self.inner.clipboard.services.borrow().clone() { return Some(s); } }
        let sel = SelectionTarget::new(if primary { "PRIMARY" } else { "CLIPBOARD" }).ok()?;
        let clipboard = self.widget().get_clipboard(sel).ok()?;
        Some(Rc::new(EntryClipboardServices { context: clipboard.main_context(), clipboard }))
    }

    pub fn paste_primary_at(&self, position: usize) -> Result<Option<EntryClipboardRequestId>, ToolkitError> {
        self.ensure_interactive()?;
        if !self.widget().setting_boolean(crate::settings::ENABLE_PRIMARY_PASTE_SETTING, crate::settings::DEFAULT_ENABLE_PRIMARY_PASTE) {
            return Ok(None);
        }
        self.ensure_editing_interactive()?;
        if !self.editable().get_editable() { self.error_bell(); return Err(ro_err()); }
        let pos = position.min(self.editable().length());
        self.schedule_clipboard(EntryClipboardOperation::PastePrimary { position: pos }, None).map(Some)
    }

    fn schedule_clipboard(&self, op: EntryClipboardOperation, text: Option<&str>) -> Result<EntryClipboardRequestId, ToolkitError> {
        let unavail = || err(ErrorKind::Unavailable, "entry: clipboard unavailable");
        let services = self.selection_services(matches!(op, EntryClipboardOperation::PastePrimary { .. })).ok_or_else(unavail)?;
        let future: EntryClipboardFuture = match op {
            EntryClipboardOperation::Copy | EntryClipboardOperation::Cut => {
                let f = services.clipboard.set_text(text.ok_or_else(unavail)?);
                Box::pin(async move { f.await.map(EntryClipboardTransportResult::Ownership) })
            }
            EntryClipboardOperation::Paste | EntryClipboardOperation::PastePrimary { .. } => {
                let f = services.clipboard.request_text();
                Box::pin(async move { f.await.map(EntryClipboardTransportResult::Text) })
            }
        };
        let request = EntryClipboardRequestId(OwnerId::new());
        let weak = self.downgrade();
        let task = services.context.spawn_local(async move {
            let res = future.await;
            let Some(e) = weak.upgrade() else { return };
            let pending = {
                let mut tasks = e.inner.clipboard.tasks.borrow_mut();
                tasks.iter().position(|t| t.request == request).map(|i| tasks.remove(i))
            };
            let Some(mut p) = pending else { return };
            p.armed = false;
            drop(p);
            if !e.widget().is_destroyed() { e.finish_clipboard(request, op, res); }
        });
        self.inner.clipboard.tasks.borrow_mut().push(EntryClipboardTask { request, context: services.context.clone(), task, armed: true });
        Ok(request)
    }

    fn finish_clipboard(&self, request: EntryClipboardRequestId, op: EntryClipboardOperation, res: Result<EntryClipboardTransportResult, ToolkitError>) {
        let result = match res {
            Err(e) => Err(err_msg(ErrorKind::InvalidArgument, format!("entry clipboard: transport: {e:?}"))),
            Ok(EntryClipboardTransportResult::Ownership(claimed)) => Ok(claimed),
            Ok(EntryClipboardTransportResult::Text(text)) => {
                let pasted = match (op, text.as_deref()) {
                    (EntryClipboardOperation::PastePrimary { position }, t) => self.receive_primary(t, position),
                    (_, Some(t)) => self.receive_paste(t),
                    (_, None) => Ok(()),
                };
                pasted.map(|()| text.is_some()).map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry clipboard: entry: {e:?}")))
            }
        };
        self.inner.clipboard.completed.emit(&EntryClipboardCompletion { request, operation: op, result });
    }

    fn receive_primary(&self, text: Option<&str>, position: usize) -> Result<(), ToolkitError> {
        let b = self.editable().get_selection_bounds().bounds;
        if !(b.start.min(b.end)..=b.start.max(b.end)).contains(&position) {
            self.editable().select_region(position, Some(position));
        }
        match text { Some(t) => self.receive_paste(t), None => Ok(()) }
    }

    fn receive_paste(&self, text: &str) -> Result<(), ToolkitError> {
        let text = text.split('\0').next().unwrap_or("");
        let ed = self.editable();
        let (_b, _f) = (ed.freeze_text_changed(), self.widget().freeze_notify());
        let sel = ed.get_selection_bounds();
        if sel.selected { ed.delete_text(sel.bounds.start, Some(sel.bounds.end))?; }
        let pos = ed.insert_text(ed.get_position(), text)?;
        ed.set_position(Some(pos));
        Ok(())
    }

    pub fn copy_clipboard(&self) -> Result<(), ToolkitError> { self.clipboard_default(EntryClipboardKind::Copy) }
    pub fn cut_clipboard(&self) -> Result<(), ToolkitError> { self.clipboard_default(EntryClipboardKind::Cut) }

    fn clipboard_default(&self, kind: EntryClipboardKind) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Ok(()); }
        let d = self.display_snapshot(true, WidgetLayoutDirection::LeftToRight);
        let selected = d.selection_anchor != d.cursor;
        if let Some(text) = d.selected_text() { let _ = self.schedule_clipboard(kind.into(), Some(&text)); }
        let obscured = !d.presentation.text_visible || d.kind != EntryDisplayKind::Text;
        match kind {
            EntryClipboardKind::Copy => if selected && obscured { self.error_bell(); },
            EntryClipboardKind::Cut if !d.presentation.text_visible => self.error_bell(),
            EntryClipboardKind::Cut if !self.inner.editable.get_editable() => { self.error_bell(); return Err(ro_err()); }
            EntryClipboardKind::Cut if selected => {
                self.inner.editable.delete_text(d.selection_anchor.min(d.cursor), Some(d.selection_anchor.max(d.cursor)))?;
            }
            EntryClipboardKind::Cut => {}
        }
        Ok(())
    }

    pub fn paste_clipboard(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Ok(()); }
        if self.editable().get_editable() { self.schedule_clipboard(EntryClipboardOperation::Paste, None).map(drop) }
        else { self.error_bell(); Err(ro_err()) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryIconPosition { Primary, Secondary }
impl EntryIconPosition {
    const ALL: [Self; ENTRY_ICON_COUNT] = [Self::Primary, Self::Secondary];
    fn index(self) -> usize { self as usize }
}

#[derive(Clone)]
struct EntryIcon { created: bool, image: Image, sensitive: bool, activatable: bool, tooltip_markup: Option<String> }
impl Default for EntryIcon {
    fn default() -> Self { Self { created: false, image: Image::new(), sensitive: true, activatable: true, tooltip_markup: None } }
}

#[derive(Default)]
struct EntryIcons { slots: [EntryIcon; ENTRY_ICON_COUNT], window_press: [bool; ENTRY_ICON_COUNT], prelight: [bool; ENTRY_ICON_COUNT] }

#[derive(Clone)]
pub struct EntryIconEvent { pub position: EntryIconPosition, pub pressed: bool, pub event: GdkEvent }

const ENTRY_ICON_PROPERTIES: [&str; 9] = ["activatable", "sensitive", "name", "stock", "pixbuf", "gicon", "storage-type", "tooltip-text", "tooltip-markup"];
const ENTRY_ICON_NOTIFY_DETAILS: [&str; 18] = [
    "primary-icon-activatable", "primary-icon-sensitive", "primary-icon-name", "primary-icon-stock",
    "primary-icon-pixbuf", "primary-icon-gicon", "primary-icon-storage-type", "primary-icon-tooltip-text", "primary-icon-tooltip-markup",
    "secondary-icon-activatable", "secondary-icon-sensitive", "secondary-icon-name", "secondary-icon-stock",
    "secondary-icon-pixbuf", "secondary-icon-gicon", "secondary-icon-storage-type", "secondary-icon-tooltip-text", "secondary-icon-tooltip-markup",
];

fn icon_storage_property(s: ImageStorageType) -> Option<&'static str> {
    match s { ImageStorageType::Empty => None, ImageStorageType::IconName => Some("name"), ImageStorageType::Gicon => Some("gicon"), _ => Some("pixbuf") }
}

impl Entry {
    fn ensure_icon_slot(&self, pos: EntryIconPosition) {
        {
            let mut icons = self.inner.icons.borrow_mut();
            if icons.slots[pos.index()].created { return; }
            icons.slots[pos.index()].created = true;
        }
        if let Some(mut boxes) = self.inner.allocation.icons.get() {
            boxes[pos.index()] = Some(unallocated_rectangle());
            self.inner.allocation.icons.set(Some(boxes));
        }
        let _ = self.sync_icon_window(pos);
    }

    fn icon_image(&self, pos: EntryIconPosition) -> Image { self.inner.icons.borrow().slots[pos.index()].image.clone() }

    fn replace_icon(&self, pos: EntryIconPosition, image: Image) {
        if self.write_refused() { return; }
        self.ensure_icon_slot(pos);
        let _freeze = self.widget().freeze_notify();
        let added = icon_storage_property(image.storage_type());
        let prev = std::mem::replace(&mut self.inner.icons.borrow_mut().slots[pos.index()].image, image);
        let removed = icon_storage_property(prev.storage_type());
        drop(prev);
        for p in [removed, added].into_iter().flatten() { self.emit_icon_change(pos, p); self.emit_icon_change(pos, "storage-type"); }
        let _ = self.sync_icon_window(pos);
        if self.widget().is_visible() { let _ = self.widget().queue_resize_and_draw(); }
    }

    fn replace_icon_with(&self, pos: EntryIconPosition, provider: Option<Rc<dyn ImageIconProvider>>, cfg: impl FnOnce(&Image) -> Result<(), ImageError>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let image = Image::new();
        image.set_icon_provider(provider.or_else(|| self.icon_provider()))?;
        cfg(&image)?;
        self.replace_icon(pos, image);
        Ok(())
    }

    pub fn set_icon_from_pixbuf(&self, pos: EntryIconPosition, pixels: Option<Arc<crate::image::ImagePixels>>) {
        self.replace_icon(pos, Image::new_from_pixbuf(pixels));
    }
    pub fn set_icon_from_icon_name(&self, pos: EntryIconPosition, name: Option<&str>, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<(), ToolkitError> {
        self.replace_icon_with(pos, provider, |img| { img.set_from_icon_name(name, IconSize::MENU)?; Ok(()) })
    }
    pub fn set_icon_from_gicon(&self, pos: EntryIconPosition, icon: Option<Arc<ImageGicon>>, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<(), ToolkitError> {
        self.replace_icon_with(pos, provider, |img| { img.set_from_gicon(icon, IconSize::MENU)?; Ok(()) })
    }

    fn get_icon_storage_type(&self, pos: EntryIconPosition) -> ImageStorageType { self.icon_image(pos).storage_type() }
    pub fn get_icon_pixbuf(&self, pos: EntryIconPosition) -> Option<Arc<crate::image::ImagePixels>> { self.icon_image(pos).pixels() }
    pub fn get_icon_name(&self, pos: EntryIconPosition) -> Option<Arc<str>> { self.icon_image(pos).get_icon_name().0 }
    pub fn set_icon_sensitive(&self, pos: EntryIconPosition, value: bool) { self.icon_flag(pos, "sensitive", value, |s| &mut s.sensitive); }
    pub fn set_icon_activatable(&self, pos: EntryIconPosition, value: bool) { self.icon_flag(pos, "activatable", value, |s| &mut s.activatable); }

    fn icon_flag(&self, pos: EntryIconPosition, prop: &'static str, value: bool, flag: impl FnOnce(&mut EntryIcon) -> &mut bool) {
        if self.write_refused() { return; }
        self.ensure_icon_slot(pos);
        {
            let mut icons = self.inner.icons.borrow_mut();
            if std::mem::replace(flag(&mut icons.slots[pos.index()]), value) == value { return; }
            if prop == "sensitive" { icons.window_press[pos.index()] = false; icons.prelight[pos.index()] = false; }
        }
        if prop == "sensitive" { let _ = self.widget().queue_draw(); }
        if self.widget().get_realized() { let _ = self.update_cursors(); }
        self.emit_icon_change(pos, prop);
    }

    pub fn set_icon_tooltip_text(&self, pos: EntryIconPosition, text: Option<&str>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if text.is_some_and(|v| v.contains('\0')) { return Err(err(ErrorKind::InvalidArgument, "entry icon: invalid tooltip")); }
        self.ensure_icon_slot(pos);
        let markup = text.filter(|v| !v.is_empty()).map(crate::text_markup::escape_text);
        let enabled = {
            let mut icons = self.inner.icons.borrow_mut();
            icons.slots[pos.index()].tooltip_markup = markup;
            icons.slots.iter().any(|i| i.tooltip_markup.is_some())
        };
        self.widget().set_has_tooltip(enabled || self.widget().get_tooltip_text().is_some())?;
        self.emit_icon_change(pos, "tooltip-text");
        Ok(())
    }

    pub fn get_icon_tooltip_markup(&self, pos: EntryIconPosition) -> Option<String> {
        self.inner.icons.borrow().slots[pos.index()].tooltip_markup.clone()
    }
    fn present_icon_tooltip(&self, pos: EntryIconPosition, tooltip: &crate::tooltip::Tooltip) -> Result<bool, ToolkitError> {
        match self.get_icon_tooltip_markup(pos) { Some(m) => tooltip.set_markup(Some(&m)).map(|_| true), None => Ok(false) }
    }
    fn emit_icon_event(&self, position: EntryIconPosition, pressed: bool, event: &GdkEvent) {
        self.inner.icon_input.emit(&EntryIconEvent { position, pressed, event: event.clone() });
    }
    fn emit_icon_change(&self, pos: EntryIconPosition, prop: &str) {
        self.ensure_icon_slot(pos);
        let idx = ENTRY_ICON_PROPERTIES.iter().position(|&k| k == prop).expect("known Entry icon property");
        self.widget().notify_property(ENTRY_ICON_NOTIFY_DETAILS[pos.index() * ENTRY_ICON_PROPERTIES.len() + idx]);
    }
    pub fn connect_icon_button(&self, cb: impl Fn(&EntryIconEvent) + 'static) -> HandlerId { self.inner.icon_input.connect(cb) }
    pub fn disconnect_icon_handler(&self, id: HandlerId) -> bool { self.widget().disconnect_notify(id) || self.inner.icon_input.disconnect(id) }
}

#[derive(Clone)]
pub struct EntryEmojiChooser { pub root: WidgetState, pub present: Rc<dyn Fn(&EntryEmojiRequest) -> Result<(), ToolkitError>> }

pub struct EntryEmojiRequest { pub entry: WeakEntry, pub pointing_to: Option<GdkRectangle> }
impl EntryEmojiRequest {
    pub fn pick(&self, text: &str) -> Result<(), ToolkitError> {
        self.entry.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"))?
            .insert_picked_emoji(text)
    }
}

impl Entry {
    pub fn set_emoji_chooser(&self, chooser: Option<EntryEmojiChooser>) { drop(self.inner.emoji_chooser.replace(chooser)); }
    pub fn emoji_chooser(&self) -> Option<EntryEmojiChooser> { self.inner.emoji_chooser.borrow().clone() }
    pub fn set_icon_provider(&self, provider: Option<Rc<dyn ImageIconProvider>>) { drop(self.inner.icon_provider.replace(provider)); }
    pub fn icon_provider(&self) -> Option<Rc<dyn ImageIconProvider>> { self.inner.icon_provider.borrow().clone() }

    pub fn insert_emoji(&self) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.insert_emoji_default()
    }
    pub(crate) fn insert_emoji_default(&self) -> Result<(), ToolkitError> {
        let chooser = self.emoji_chooser().ok_or_else(|| err(ErrorKind::Unavailable, "entry: emoji chooser unavailable"))?;
        if self.widget().is_ancestor(&chooser.root)? { return Ok(()); }
        (chooser.present)(&EntryEmojiRequest { entry: self.downgrade(), pointing_to: None })
    }
    fn insert_picked_emoji(&self, text: &str) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if text.contains('\0') { return Err(nul_err()); }
        let ed = self.editable();
        let (_b, _f) = (ed.freeze_text_changed(), self.widget().freeze_notify());
        let sel = ed.selection_bounds();
        if !sel.is_empty() { ed.delete_text(sel.start, Some(sel.end))?; }
        let pos = ed.insert_text(ed.get_position(), text)?;
        ed.set_position(Some(pos));
        Ok(())
    }
}

struct EntryWords { map: Option<TextWordMap>, length: usize, white: Vec<bool> }
impl EntryWords {
    fn flags(&self, map: &TextWordMap, offset: usize) -> (bool, bool) { map.flags_at(offset).map_or((false, false), |f| (f.start, f.end)) }
    fn forward(&self, start: usize) -> usize { self.forward_stopping(start, false) }
    fn backward(&self, start: usize) -> usize { self.backward_stopping(start, false) }
    fn forward_stopping(&self, start: usize, ws: bool) -> usize {
        let Some(map) = &self.map else { return self.length; };
        if start >= self.length { return start; }
        let mut p = start + 1;
        while p < self.length && !self.flags(map, p).1 && !(ws && self.white.get(p) == Some(&true)) { p += 1; }
        p
    }
    fn backward_stopping(&self, start: usize, ws: bool) -> usize {
        let Some(map) = &self.map else { return 0; };
        if start == 0 { return 0; }
        let mut p = start - 1;
        while p > 0 && !self.flags(map, p).0 && !(ws && self.white.get(p) == Some(&true)) { p -= 1; }
        p
    }
    fn repeat(&self, start: usize, count: i32) -> usize {
        let mut p = start;
        for _ in 0..count.unsigned_abs() {
            let next = if count > 0 { self.forward(p) } else { self.backward(p) };
            if next == p { break; }
            p = next;
        }
        p
    }
}

fn entry_is_white(c: char) -> bool { c.is_whitespace() && !matches!(c, '\u{b}' | '\u{85}') }

impl Entry {
    fn layout_scalars(&self, src: &EditableSnapshot) -> Vec<char> {
        let p = self.presentation();
        if p.text_visible { src.text.chars().collect() }
        else { vec![if p.mask_character == '\0' { '*' } else { p.mask_character }; src.character_count] }
    }

    fn move_logically(&self, src: &EditableSnapshot, start: usize, count: i64) -> Result<usize, ToolkitError> {
        if !self.presentation().text_visible {
            return Ok((start as i64).saturating_add(count).clamp(0, src.character_count as i64) as usize);
        }
        TextCursorMap::for_gtk_paragraph(&src.text, MAX_EDITABLE_CHARACTERS)
            .and_then(|m| m.move_cursor(start, count)).map(|b| b.scalar_offset)
            .map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry: cursor boundary: {e:?}")))
    }

    fn word_map(&self, src: &EditableSnapshot) -> Result<EntryWords, ToolkitError> {
        if !self.presentation().text_visible { return Ok(EntryWords { map: None, length: src.character_count, white: Vec::new() }); }
        let defaults = self.inner.word_defaults.get_or_init(|| Rc::new(TextWordDefaults::from_environment())).clone();
        let map = TextWordMap::for_gtk_paragraph_starts_with_defaults(&src.text, MAX_EDITABLE_CHARACTERS, &[0], &[None], None, &defaults)
            .map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry: cursor boundary: {e:?}")))?;
        Ok(EntryWords { map: Some(map), length: src.character_count, white: src.text.chars().map(entry_is_white).collect() })
    }

    fn whitespace_around(&self, src: &EditableSnapshot) -> (usize, usize) {
        let scalars = self.layout_scalars(src);
        let white = |i: usize| scalars.get(i).copied().is_some_and(entry_is_white);
        let (mut s, mut e) = (src.cursor, src.cursor);
        while s > 0 && white(s - 1) { s -= 1; }
        while e < scalars.len() && white(e) { e += 1; }
        (s, e)
    }

    fn bidi_paragraph(&self, text: &str) -> Result<TextBidiParagraph, ToolkitError> {
        let fb = if self.widget().direction() == WidgetLayoutDirection::RightToLeft { TextBidiDirection::RightToLeft } else { TextBidiDirection::LeftToRight };
        let base = crate::text_bidi::layout_base_direction(text).unwrap_or(fb);
        TextBidiParagraph::resolve(text, Some(base)).map_err(|_| err(ErrorKind::InvalidArgument, "entry: visual layout required"))
    }

    fn move_visually(&self, src: &EditableSnapshot, count: i32) -> Result<usize, ToolkitError> {
        let text: String = self.layout_scalars(src).into_iter().collect();
        if let Ok(para) = self.bidi_paragraph(&text) {
            let rtl = para.paragraph_direction() == TextBidiDirection::RightToLeft;
            if !para.levels().iter().flatten().any(|l| (l % 2 == 1) != rtl) {
                return self.move_logically(src, src.cursor, if rtl { -i64::from(count) } else { i64::from(count) });
            }
        }
        if let Some(pos) = self.move_by_strong_cursors(src, count) { return Ok(pos); }
        let (visual, rtl) = self.visual_clusters(src)?;
        let target = (Self::visual_boundary(&visual, rtl, src.cursor) as i64 + i64::from(count)).clamp(0, visual.len() as i64) as usize;
        Ok(if let Some(&(s, e, r)) = visual.get(target) { if r { e } else { s } }
           else if let Some(&(s, e, r)) = visual.last() { if r { s } else { e } } else { 0 })
    }

    fn visual_clusters(&self, src: &EditableSnapshot) -> Result<(Vec<(usize, usize, bool)>, bool), ToolkitError> {
        let text: String = self.layout_scalars(src).into_iter().collect();
        let para = self.bidi_paragraph(&text)?;
        let runs = para.visual_runs(0..text.chars().count()).map_err(|_| err(ErrorKind::InvalidArgument, "entry: visual layout required"))?;
        let stops: Vec<usize> = TextCursorMap::for_gtk_text(&text, usize::MAX)
            .map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("entry: cursor boundary: {e:?}")))?
            .boundaries().iter().map(|b| b.scalar_offset).collect();
        let mut visual = Vec::with_capacity(stops.len());
        for run in &runs {
            let rtl = run.direction() == TextBidiDirection::RightToLeft;
            let mut clusters: Vec<_> = stops.windows(2).filter_map(|p| {
                let (s, e) = (p[0].max(run.scalars.start), p[1].min(run.scalars.end));
                (s < e).then_some((s, e, rtl))
            }).collect();
            if rtl { clusters.reverse(); }
            visual.append(&mut clusters);
        }
        Ok((visual, para.paragraph_direction() == TextBidiDirection::RightToLeft))
    }

    fn visual_boundary(visual: &[(usize, usize, bool)], rtl: bool, pos: usize) -> usize {
        match visual.iter().position(|(s, _, _)| *s == pos) {
            Some(i) if visual[i].2 => i + 1,
            Some(i) => i,
            None if rtl => 0,
            None => visual.len(),
        }
    }

    fn move_by_strong_cursors(&self, src: &EditableSnapshot, count: i32) -> Option<usize> {
        let layout = self.get_layout().ok()?;
        let text = layout.text();
        if text.chars().count() != src.text.chars().count() { return None; }
        let map = TextCursorMap::for_gtk_text(text, usize::MAX).ok()?;
        let mut stops = Vec::with_capacity(map.boundaries().len());
        for b in map.boundaries() { stops.push((layout.line_cursor_positions(b.byte_offset).ok()?.strong_x, b.scalar_offset)); }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let cur = stops.iter().position(|(_, s)| *s == src.cursor)?;
        Some(stops[(cur as i64 + i64::from(count)).clamp(0, stops.len() as i64 - 1) as usize].1)
    }

    fn navigate_from_failed_move(&self, count: i32) -> Result<(), ToolkitError> {
        let dir = if count > 0 { WidgetFocusDirection::Right } else { WidgetFocusDirection::Left };
        if !self.widget().keynav_failed(dir)? { self.widget().get_toplevel()?.child_focus(dir)?; }
        Ok(())
    }
}

struct EntryInputWindow { window: GdkWindow }
impl Drop for EntryInputWindow { fn drop(&mut self) { let _ = self.window.destroy_queued(); } }
type EntryIconWindows = [Option<EntryInputWindow>; ENTRY_ICON_COUNT];

fn move_input_window(window: &GdkWindow, g: GdkRectangle) -> Result<(), ToolkitError> {
    window.native_display().worker()
        .wait_native(window.move_resize(f64::from(g.x), f64::from(g.y), f64::from(g.width), f64::from(g.height)))
        .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")))??;
    Ok(())
}

impl Entry {
    pub(crate) fn text_area_window(&self) -> Option<GdkWindow> { self.inner.text_area.borrow().as_ref().map(|a| a.window.clone()) }
    pub(crate) fn icon_window(&self, pos: EntryIconPosition) -> Option<GdkWindow> { self.inner.icon_windows.borrow()[pos.index()].as_ref().map(|i| i.window.clone()) }

    fn text_area_geometry(&self) -> GdkRectangle {
        let t = self.inner.allocation.text.get().unwrap_or(ENTRY_EMPTY_ALLOCATION);
        GdkRectangle { width: t.width.max(ENTRY_TEXT_AREA_MIN_EXTENT), height: t.height.max(ENTRY_TEXT_AREA_MIN_EXTENT), ..t }
    }
    fn icon_window_geometry(&self, pos: EntryIconPosition) -> GdkRectangle {
        let (a, o) = (self.allocated_icon_area(pos).unwrap_or(ENTRY_EMPTY_ALLOCATION), self.widget().allocation());
        GdkRectangle {
            x: a.x.saturating_add(o.x), y: a.y.saturating_add(o.y),
            width: a.width.max(ENTRY_TEXT_AREA_MIN_EXTENT), height: a.height.max(ENTRY_TEXT_AREA_MIN_EXTENT),
        }
    }

    fn create_input_window(&self, g: GdkRectangle) -> Result<Option<EntryInputWindow>, ToolkitError> {
        let w = self.widget();
        let Some(parent) = w.get_window() else { return Ok(None); };
        let backend = parent.native_display();
        let created = backend.worker().wait_native(backend.create_child_logical(&parent, g, w.get_events().union(ENTRY_TEXT_AREA_EVENTS), true))
            .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")))??;
        let input = EntryInputWindow { window: created.window };
        w.register_window(input.window.clone())?;
        Ok(Some(input))
    }

    fn sync_im_client_window(&self) {
        let Some(ctx) = self.inner.input_method.borrow().as_ref().map(|m| m.binding.context()) else { return };
        let client = self.text_area_window().and_then(|w| GdkDeviceWindow::new(&w.get_display(), u64::from(w.native_window().id())).ok());
        let _ = ctx.set_client_window(client.as_ref());
    }

    fn realize_text_area(&self) -> Result<(), ToolkitError> {
        if self.inner.text_area.borrow().is_some() { return Ok(()); }
        self.inner.text_area.replace(self.create_input_window(self.text_area_geometry())?);
        self.sync_im_client_window();
        Ok(())
    }

    fn realize_icon_window(&self, pos: EntryIconPosition) -> Result<bool, ToolkitError> {
        if !self.inner.icons.borrow().slots[pos.index()].created || !self.widget().get_realized() || self.icon_window(pos).is_some() {
            return Ok(false);
        }
        let win = self.create_input_window(self.icon_window_geometry(pos))?;
        let ok = win.is_some();
        self.inner.icon_windows.borrow_mut()[pos.index()] = win;
        Ok(ok)
    }

    fn update_cursors(&self) -> Result<(), ToolkitError> {
        let sens = self.widget().is_effectively_sensitive();
        let mut windows = Vec::new();
        if let Some(w) = self.text_area_window() { windows.push((w, sens)); }
        for pos in EntryIconPosition::ALL {
            if let Some(w) = self.icon_window(pos) {
                let s = &self.inner.icons.borrow().slots[pos.index()];
                windows.push((w, sens && (!s.sensitive || !s.activatable)));
            }
        }
        let theme = crate::gdk_desktop::GdkCursorTheme::default();
        for (w, text) in windows {
            let cursor = text.then(|| crate::gdk_desktop::GdkCursor::new_from_name(&w.get_display(), ENTRY_TEXT_CURSOR, &theme).ok()).flatten();
            w.native_display().worker().wait_native(w.set_cursor(cursor.as_ref()))
                .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")))??;
        }
        Ok(())
    }

    fn place_input_windows(&self) -> Result<(), ToolkitError> {
        if !self.widget().is_visible() { return Ok(()); }
        if let Some(w) = self.text_area_window() { move_input_window(&w, self.text_area_geometry())?; }
        for pos in EntryIconPosition::ALL {
            if let Some(w) = self.icon_window(pos) { move_input_window(&w, self.icon_window_geometry(pos))?; }
        }
        Ok(())
    }

    fn icon_shows_image(&self, pos: EntryIconPosition) -> bool {
        self.inner.icons.borrow().slots[pos.index()].image.storage_type() != ImageStorageType::Empty
    }
    async fn show_input_windows(&self) -> Result<(), ToolkitError> {
        if let Some(w) = self.text_area_window() { w.show_unraised().await?; }
        for pos in EntryIconPosition::ALL {
            if let Some(w) = self.icon_window(pos).filter(|_| self.icon_shows_image(pos)) { w.show_unraised().await?; }
        }
        Ok(())
    }
    async fn hide_input_windows(&self) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        let mut first = None;
        let wins: Vec<_> = EntryIconPosition::ALL.into_iter().filter_map(|p| self.icon_window(p)).chain(self.text_area_window()).collect();
        for w in wins { first.get_or_insert(w.hide().await?); }
        Ok(first)
    }
    async fn unrealize_input_windows(&self) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        if let Some(ctx) = self.inner.input_method.borrow().as_ref().map(|m| m.binding.context()) { let _ = ctx.set_client_window(None); }
        let icons = std::mem::take(&mut *self.inner.icon_windows.borrow_mut());
        let retired: Vec<_> = icons.into_iter().flatten().chain(self.inner.text_area.take()).collect();
        let (w, mut first) = (self.widget(), None);
        for inp in retired {
            if w.owns_registered_window(&inp.window) { w.unregister_window(&inp.window)?; }
            first = first.or(inp.window.destroy().await?);
        }
        Ok(first)
    }

    fn sync_icon_window(&self, pos: EntryIconPosition) -> Result<(), ToolkitError> {
        let icon_err = |_| err(ErrorKind::Native, "entry: icon window");
        if self.realize_icon_window(pos).map_err(icon_err)? { self.widget().queue_resize()?; }
        let Some(w) = self.icon_window(pos) else { return Ok(()); };
        let worker = w.native_display().worker();
        let res = if !self.icon_shows_image(pos) { worker.wait_native(w.hide()).map(|r| r.map(drop)) }
        else if self.widget().get_mapped() { worker.wait_native(w.show_unraised()).map(|r| r.map(drop)) }
        else { return Ok(()); };
        res.map_err(icon_err)?.map_err(icon_err)
    }

    fn icon_for_event(&self, ev: &GdkEvent) -> Option<EntryIconPosition> {
        if let Some(src) = ev.get_native_window_owner() {
            if let Some(pos) = EntryIconPosition::ALL.into_iter().find(|&p| self.icon_window(p).is_some_and(|w| w.shares_object_with(&src))) {
                return Some(pos);
            }
        }
        let pt = ev.get_coords()?;
        if !pt.x.is_finite() || !pt.y.is_finite() { return None; }
        self.get_icon_at_pos(pt.x.floor() as i32, pt.y.floor() as i32).ok().flatten()
    }
    fn icon_should_prelight(&self, pos: EntryIconPosition) -> bool {
        let icons = self.inner.icons.borrow();
        let s = &icons.slots[pos.index()];
        self.widget().is_effectively_sensitive() && s.created && s.activatable && !icons.window_press[pos.index()]
    }
    fn set_icon_prelight(&self, pos: EntryIconPosition, prelight: bool) {
        if std::mem::replace(&mut self.inner.icons.borrow_mut().prelight[pos.index()], prelight) != prelight {
            let _ = self.widget().queue_draw();
        }
    }
    fn icon_window_crossing(&self, ev: &GdkEvent, entered: bool) {
        let Some(pos) = self.icon_for_event(ev) else { return };
        if let GdkEventPayload::Crossing { mode, .. } = ev.payload() {
            if !entered && matches!(*mode, m if m == GdkCrossingMode::Grab as u32 || m == GdkCrossingMode::GtkGrab as u32) {
                self.inner.icons.borrow_mut().window_press[pos.index()] = false;
            }
        }
        if self.icon_should_prelight(pos) { self.set_icon_prelight(pos, entered); }
    }
    fn icon_window_event(&self, ev: &GdkEvent) -> bool {
        let Some(pos) = self.icon_for_event(ev) else { return false; };
        let (sens, act) = { let s = &self.inner.icons.borrow().slots[pos.index()]; (s.sensitive, s.activatable) };
        if !self.widget().is_effectively_sensitive() || !sens { return true; }
        let pt = ev.get_coords().map_or([0.0; 2], |p| [p.x, p.y]);
        match ev.get_event_type() {
            GdkEventType::ButtonPress | GdkEventType::DoubleButtonPress | GdkEventType::TripleButtonPress | GdkEventType::TouchBegin => {
                if ev.get_event_type() == GdkEventType::TouchBegin && self.inner.icons.borrow().window_press[pos.index()] { return true; }
                if self.icon_should_prelight(pos) { self.set_icon_prelight(pos, false); }
                self.inner.icons.borrow_mut().window_press[pos.index()] = true;
                if act { self.emit_icon_event(pos, true, ev); }
            }
            GdkEventType::MotionNotify | GdkEventType::TouchUpdate => {}
            GdkEventType::ButtonRelease | GdkEventType::TouchEnd => {
                self.inner.icons.borrow_mut().window_press[pos.index()] = false;
                let from_native = ev.get_native_window_owner().is_some_and(|src| {
                    self.icon_window(pos).is_some_and(|w| w.shares_object_with(&src))
                });
                let inside = if from_native {
                    let ext = self.icon_window_geometry(pos);
                    pt[0] >= 0.0 && pt[1] >= 0.0 && pt[0] < f64::from(ext.width) && pt[1] < f64::from(ext.height)
                } else {
                    self.allocated_icon_area(pos).ok().is_some_and(|a| {
                        pt[0] >= f64::from(a.x) && pt[1] >= f64::from(a.y)
                            && pt[0] < f64::from(a.x) + f64::from(a.width)
                            && pt[1] < f64::from(a.y) + f64::from(a.height)
                    })
                };
                if inside && self.icon_should_prelight(pos) {
                    self.set_icon_prelight(pos, true);
                }
                if act { self.emit_icon_event(pos, false, ev); }
            }
            _ => return false,
        }
        true
    }
}

#[derive(Default)]
struct EntryPointer {
    gestures: RefCell<Vec<Gesture>>,
    in_drag: Cell<bool>,
    drag_start_x: Cell<f64>,
    drag_start_y: Cell<f64>,
    select_words: Cell<bool>,
    select_lines: Cell<bool>,
    dnd_position: Cell<Option<usize>>,
    drop_position: Cell<Option<usize>>,
    bubble: RefCell<Option<Popover>>,
    bubble_timer: RefCell<Option<RuntimeTimer>>,
}

impl Entry {
    fn install_pointer_input(&self) -> Result<(), ToolkitError> {
        let gerr = |_| err(ErrorKind::InvalidArgument, "entry: pointer gesture");
        let drag = GestureDrag::new(&self.widget()).map_err(gerr)?;
        drag.set_exclusive(true);
        let (w, g) = (self.downgrade(), drag.downgrade());
        drag.connect_drag_update(move |off| { if let (Some(e), Some(g)) = (w.upgrade(), g.upgrade()) { let _ = e.pointer_drag_update(&g, off); } });
        let (w, g) = (self.downgrade(), drag.downgrade());
        drag.connect_drag_end(move |_| { if let (Some(e), Some(g)) = (w.upgrade(), g.upgrade()) { let _ = e.pointer_drag_end(&g); } });
        let press = GestureMultiPress::new(&self.widget()).map_err(gerr)?;
        press.set_button(GESTURE_ANY_BUTTON);
        press.set_exclusive(true);
        let (w, g) = (self.downgrade(), press.downgrade());
        press.connect_pressed(move |ev| { if let (Some(e), Some(g)) = (w.upgrade(), g.upgrade()) { let _ = e.pointer_pressed(&g, ev); } });
        self.inner.pointer.gestures.replace(vec![press.gesture(), drag.gesture()]);
        Ok(())
    }

    fn hit_test(&self, widget_x: f64) -> Result<EntryHit, ToolkitError> {
        EntryRenderer::new(self.clone(), true).and_then(|r| r.hit_test(widget_x)).map_err(|e| {
            self.inner.render_error.replace(Some(e));
            err(ErrorKind::Unavailable, "entry: allocation geometry unavailable")
        })
    }

    fn pointer_pressed(&self, gesture: &Gesture, press: &GesturePress) -> Result<(), ToolkitError> {
        let btn = gesture.get_current_button();
        if ![GDK_BUTTON_PRIMARY, GDK_BUTTON_MIDDLE, GDK_BUTTON_SECONDARY].contains(&btn) { return Ok(()); }
        let seq = gesture.get_current_sequence();
        let Some(ev) = gesture.get_last_event(seq) else { return Ok(()); };
        if self.get_icon_at_pos(press.position.x.floor() as i32, press.position.y.floor() as i32).ok().flatten().is_some() { return Ok(()); }
        gesture.set_sequence_state(seq, EventSequenceState::Claimed).map_err(|_| err(ErrorKind::InvalidArgument, "entry: pointer gesture"))?;
        if btn == GDK_BUTTON_PRIMARY && !ev.triggers_context_menu() { self.widget().deselect_previous_text(); }
        if !self.widget().has_focus() { self.grab_focus_without_selecting()?; }
        let (touch, p) = (entry_touch_event(&ev), &self.inner.pointer);
        p.in_drag.set(false); p.select_words.set(false); p.select_lines.set(false);
        if ev.triggers_context_menu() { self.popup_for_event(&ev); return Ok(()); }
        let hit = self.hit_test(press.position.x)?;
        if press.count == 1 && btn == GDK_BUTTON_MIDDLE {
            if self.widget().setting_boolean(crate::settings::ENABLE_PRIMARY_PASTE_SETTING, crate::settings::DEFAULT_ENABLE_PRIMARY_PASTE) {
                self.paste_primary_at(hit.position)?;
            }
        } else if btn == GDK_BUTTON_PRIMARY {
            let shift = ev.get_state().unwrap_or(0) & ACCEL_SHIFT != 0;
            self.primary_press(hit, press, shift, touch)?;
            self.reset_cursor_blink()?;
        }
        if press.count >= ENTRY_LINE_PRESSES {
            gesture.controller().reset().map_err(|_| err(ErrorKind::InvalidArgument, "entry: pointer gesture"))?;
        }
        Ok(())
    }

    fn primary_press(&self, hit: EntryHit, press: &GesturePress, extend: bool, touch: bool) -> Result<(), ToolkitError> {
        let (ptr, model) = (&self.inner.pointer, self.editable());
        let cur = model.snapshot();
        let pos = hit.position.min(cur.character_count);
        let (mut start, mut end) = (cur.cursor.min(cur.selection_anchor), cur.cursor.max(cur.selection_anchor));
        let inside = hit.grapheme.is_some_and(|i| (start..end).contains(&i));
        if press.count == 1 && inside && touch {
            if self.selection_bubble_visible() { self.selection_bubble_unset()?; } else { self.selection_bubble_set(); }
            return Ok(());
        }
        if press.count == 1 && !inside { self.selection_bubble_unset()?; }
        if !extend {
            match press.count {
                1 if inside => { ptr.in_drag.set(true); ptr.drag_start_x.set(press.position.x); ptr.drag_start_y.set(press.position.y); }
                2 if hit.grapheme.is_some() => { ptr.select_words.set(true); self.select_word()?; }
                ENTRY_LINE_PRESSES if hit.grapheme.is_some() => { ptr.select_lines.set(true); model.select_region(0, None); }
                _ => model.set_position(Some(pos)),
            }
            return Ok(());
        }
        self.reset_im_context()?;
        if start == end { (start, end) = (cur.cursor, cur.cursor); }
        if pos > start && pos < end {
            model.select_region(if pos - start > end - pos { end } else { start }, Some(pos));
            return Ok(());
        }
        let (u_start, u_end) = match press.count {
            2 => { self.select_word()?; let s = model.snapshot(); (s.cursor, s.selection_anchor) }
            ENTRY_LINE_PRESSES => { model.select_region(0, None); let s = model.snapshot(); (s.cursor, s.selection_anchor) }
            _ => (pos, pos),
        };
        let to_left = if pos <= start { true } else if pos >= end { false } else { cur.cursor == start };
        if to_left { model.select_region(end, Some(u_start)); } else { model.select_region(start, Some(u_end)); }
        Ok(())
    }

    fn select_word(&self) -> Result<(), ToolkitError> {
        let cur = self.editable().snapshot();
        let w = self.word_map(&cur)?;
        self.editable().select_region(w.backward_stopping(cur.cursor, true), Some(w.forward_stopping(cur.cursor, true)));
        Ok(())
    }

    fn pointer_drag_update(&self, gesture: &Gesture, offset: &GdkEventPoint) -> Result<(), ToolkitError> {
        let ptr = &self.inner.pointer;
        let Some(start) = gesture.get_start_point() else { return Ok(()); };
        if ptr.select_lines.get() { return Ok(()); }
        let (x, y) = (start.x + offset.x, start.y + offset.y);
        if ptr.in_drag.get() {
            if self.get_visibility() && self.widget().drag_check_threshold(start.x.round() as i32, start.y.round() as i32, x.round() as i32, y.round() as i32)? {
                self.begin_selection_drag(gesture);
                ptr.in_drag.set(false);
            }
            return Ok(());
        }
        let (model, area) = (self.editable(), self.get_text_area_size()?);
        let cur = model.snapshot();
        let pos = if y < 0.0 { 0 } else if y >= f64::from(area.height) { cur.character_count } else { self.hit_test(x)?.position.min(cur.character_count) };
        if !ptr.select_words.get() { model.select_region(cur.selection_anchor, Some(pos)); return Ok(()); }
        let w = self.word_map(&cur)?;
        let (min, max) = (w.backward_stopping(pos, true), w.forward_stopping(pos, true));
        let (omin, omax) = (cur.cursor.min(cur.selection_anchor), cur.cursor.max(cur.selection_anchor));
        let (mut cursor, mut bound) = (cur.cursor, cur.selection_anchor);
        if min < omin { (cursor, bound) = (min, omax); }
        else if omax < max { (cursor, bound) = (max, omin); }
        else if cursor == omin { if cur.cursor != min { cursor = max; } }
        else if cur.cursor != max { cursor = min; }
        model.select_region(bound, Some(cursor));
        Ok(())
    }

    fn pointer_drag_end(&self, gesture: &Gesture) -> Result<(), ToolkitError> {
        let ptr = &self.inner.pointer;
        let in_drag = ptr.in_drag.replace(false);
        if !gesture.handles_sequence(gesture.get_current_sequence()) { return Ok(()); }
        if in_drag { self.editable().set_position(Some(self.hit_test(ptr.drag_start_x.get())?.position)); }
        self.update_primary_selection();
        Ok(())
    }

    fn popup_for_event(&self, ev: &GdkEvent) -> bool {
        self.inner.popup.triggers.borrow_mut().push(ev.clone());
        let res = self.widget().popup_menu();
        drop(self.inner.popup.triggers.borrow_mut().pop());
        res.unwrap_or(true)
    }
}

const ENTRY_DRAG_ICON_MAX_WIDTH: f64 = 250.0;
const ENTRY_DRAG_ICON_MAX_LINES: usize = 7;
const ENTRY_DRAG_ICON_ELLIPSIS: &str = "\u{2026}";
const ENTRY_BUBBLE_DELAY_MS: u64 = 50;
const ENTRY_BUBBLE_SPACING: i16 = 5;
const ENTRY_BUBBLE_MARGIN: i16 = 10;
const ENTRY_BUBBLE_POINTING_PADDING: i32 = 5;

#[derive(Clone, Copy)]
enum EntryBubbleAction { SelectAll, Cut, Copy, Paste }
impl EntryBubbleAction {
    fn label(self) -> &'static str { match self { Self::SelectAll => "Select all", Self::Cut => "Cut", Self::Copy => "Copy", Self::Paste => "Paste" } }
    fn icon(self) -> &'static str {
        match self { Self::SelectAll => "edit-select-all-symbolic", Self::Cut => "edit-cut-symbolic", Self::Copy => "edit-copy-symbolic", Self::Paste => "edit-paste-symbolic" }
    }
}

fn entry_touch_event(ev: &GdkEvent) -> bool {
    std::env::var("GTK_DEBUG").is_ok_and(|f| f.split([':', ',', ' ', ';']).any(|s| s == "touchscreen" || s == "all"))
        || ev.get_source_device().is_some_and(|d| d.get_source() == GdkInputSource::Touchscreen)
}

fn drag_actions(ctx: &WidgetDragDataContext) -> GdkDragActions {
    match ctx { WidgetDragDataContext::Source(s) => s.native().get_actions(), WidgetDragDataContext::Destination(d) => d.get_actions() }
}

impl Entry {
    fn install_drag_destination(&self) -> Result<(), ToolkitError> {
        let d_err = |_| err(ErrorKind::InvalidArgument, "entry: drag and drop");
        let w = self.widget();
        w.drag_dest_set(WidgetDragDefaults::HIGHLIGHT, None, GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move])).map_err(d_err)?;
        w.drag_dest_add_text_targets(None).map_err(d_err)
    }

    fn spawn_interaction(&self, task: impl Future<Output = ()> + 'static) {
        if let Ok(Some(rt)) = self.widget().current_event_runtime() { let _ = rt.context().spawn_local(task); }
    }

    fn begin_selection_drag(&self, gesture: &Gesture) {
        let targets = SharedTargetList::new(&[]);
        if targets.add_text_targets(0, None).is_err() { return; }
        let actions = if self.editable().get_editable() { GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move]) } else { GdkDragActions::new([GdkDragAction::Copy]) };
        let (ev, btn, w) = (gesture.get_last_event(gesture.get_current_sequence()), gesture.get_current_button(), self.widget());
        let (x, y) = (self.inner.pointer.drag_start_x.get().round() as i32, self.inner.pointer.drag_start_y.get().round() as i32);
        self.spawn_interaction(async move { let _ = w.drag_begin_with_coordinates(Some(&targets), actions, btn, ev.as_ref(), x, y).await; });
    }

    fn drag_begin_text(&self, ev: &WidgetDragSourceEvent) -> Result<(), ToolkitError> {
        let m = self.editable();
        let b = m.get_selection_bounds();
        if !b.selected { return Ok(()); }
        let text = m.get_chars(b.bounds.start, Some(b.bounds.end))?;
        let (surface, sel_x) = EntryRenderer::new(self.clone(), true).and_then(|r| r.drag_icon(&text)).map_err(|e| {
            self.inner.render_error.replace(Some(e));
            err(ErrorKind::Unavailable, "entry: allocation geometry unavailable")
        })?;
        let area = self.get_text_area()?;
        let p = &self.inner.pointer;
        let offset = (-(p.drag_start_x.get() - f64::from(sel_x)), -(p.drag_start_y.get() - f64::from(area.y)));
        let ctx = ev.context.native().clone();
        self.spawn_interaction(async move { let _ = crate::widget::drag_set_icon_surface(&ctx, &surface, offset).await; });
        Ok(())
    }

    fn drag_data_get_text(&self, req: &WidgetDragDataRequest) -> Result<(), ToolkitError> {
        let d_err = |_| err(ErrorKind::InvalidArgument, "entry: drag and drop");
        let b = self.editable().get_selection_bounds();
        if !b.selected { return Ok(()); }
        let text: String = self.display_text().chars().skip(b.bounds.start).take(b.bounds.end - b.bounds.start).collect();
        let mut data = req.data().map_err(d_err)?;
        data.set_text(&text).map_err(d_err)?;
        req.set_data(data).map_err(d_err)
    }

    fn drag_data_delete_text(&self) -> Result<(), ToolkitError> {
        let (m, b) = (self.editable(), self.editable().get_selection_bounds());
        if m.get_editable() && b.selected { m.delete_text(b.bounds.start, Some(b.bounds.end))?; }
        Ok(())
    }

    fn drag_motion_text(&self, ev: &WidgetDragDestinationEvent) -> Result<(), ToolkitError> {
        let (w, ptr) = (self.widget(), &self.inner.pointer);
        let old = ptr.dnd_position.get();
        let target = w.drag_dest_find_target(&ev.context, None).map_err(|_| err(ErrorKind::InvalidArgument, "entry: drag and drop"))?;
        let mut suggested = ev.context.get_suggested_action();
        let own = ev.context.source().and_then(|s| s.source_widget()).is_some_and(|s| s.shares_state_with(&w));
        if self.editable().get_editable() && target.is_some() {
            let pos = self.hit_test(ev.position.x)?.position;
            let b = self.editable().get_selection_bounds();
            if !b.selected || pos < b.bounds.start || pos > b.bounds.end {
                if own && drag_actions(&ev.context).contains(GdkDragAction::Move) { suggested = Some(GdkDragAction::Move); }
                ptr.dnd_position.set(Some(pos));
            } else { if own { suggested = None; } ptr.dnd_position.set(None); }
        } else { suggested = None; ptr.dnd_position.set(None); }
        if let WidgetDragDataContext::Destination(drop) = &ev.context {
            let (drop, time) = (drop.clone(), ev.time);
            self.spawn_interaction(async move { let _ = drop.drag_status(suggested, time).await; });
        }
        if suggested.is_none() { w.drag_unhighlight()?; } else { w.drag_highlight()?; }
        if ptr.dnd_position.get() != old { w.queue_draw()?; }
        Ok(())
    }

    fn drag_leave_text(&self) -> Result<(), ToolkitError> {
        self.inner.pointer.dnd_position.set(None);
        self.widget().drag_unhighlight()?;
        self.widget().queue_draw()
    }

    fn drag_drop_text(&self, ev: &WidgetDragDestinationEvent) -> Result<(), ToolkitError> {
        let d_err = |_| err(ErrorKind::InvalidArgument, "entry: drag and drop");
        let w = self.widget();
        let target = if self.editable().get_editable() { w.drag_dest_find_target(&ev.context, None).map_err(d_err)? } else { None };
        let pos = self.hit_test(ev.position.x).map(|h| h.position);
        self.inner.pointer.drop_position.set(pos.as_ref().ok().copied());
        let WidgetDragDataContext::Destination(drop) = &ev.context else { return pos.map(drop); };
        let svc = w.drop_selection_service(drop).ok_or_else(|| err(ErrorKind::InvalidArgument, "entry: drag and drop"))?;
        let (drop, time) = (drop.clone(), ev.time);
        match target {
            Some(entry) => {
                let transfer = w.drag_get_data(&drop, &svc, entry.target, ev.position, time).map_err(d_err)?;
                self.spawn_interaction(async move { let _ = transfer.await; });
            }
            None => self.spawn_interaction(async move { let _ = drop.finish(&svc, false, false, time).await; }),
        }
        pos.map(|_| ())
    }

    fn drag_data_received_text(&self, ev: &WidgetDragDataReceived) -> Result<(), ToolkitError> {
        let m = self.editable();
        let text = ev.data().ok().and_then(|d| d.text().ok()).filter(|_| m.get_editable());
        let inserted = match &text { Some(t) => self.insert_dropped_text(t, ev.event.position.x), None => Ok(()) };
        let ok = text.is_some() && inserted.is_ok();
        if let WidgetDragDataContext::Destination(drop) = &ev.event.context {
            let svc = self.widget().drop_selection_service(drop).ok_or_else(|| err(ErrorKind::InvalidArgument, "entry: drag and drop"))?;
            let del = ok && drop.get_selected_action() == Some(GdkDragAction::Move);
            let (drop, time) = (drop.clone(), ev.event.time);
            self.spawn_interaction(async move { let _ = drop.finish(&svc, ok, del, time).await; });
        }
        inserted
    }

    fn insert_dropped_text(&self, text: &str, x: f64) -> Result<(), ToolkitError> {
        let (m, pos) = (self.editable(), self.hit_test(x)?.position);
        let b = m.get_selection_bounds();
        let (s, e) = (b.bounds.start, b.bounds.end);
        if !b.selected || pos < s || pos > e { m.insert_text(pos, text)?; }
        else { let _c = m.freeze_text_changed(); m.delete_text(s, Some(e))?; m.insert_text(s, text)?; }
        Ok(())
    }

    fn cursor_locations(&self) -> Result<EntryCursorLocations, ToolkitError> {
        EntryRenderer::new(self.clone(), true).and_then(|r| r.cursor_locations()).map_err(|e| {
            self.inner.render_error.replace(Some(e));
            err(ErrorKind::Unavailable, "entry: allocation geometry unavailable")
        })
    }

    fn selection_bubble_set(&self) {
        let Some(svc) = self.timing_service() else { let _ = self.show_selection_bubble(); return; };
        let weak = self.downgrade();
        if let Ok(t) = svc.timeout(ENTRY_BUBBLE_DELAY_MS, move || { if let Some(e) = weak.upgrade() { let _ = e.show_selection_bubble(); } }) {
            drop(self.inner.pointer.bubble_timer.replace(Some(t)));
        }
    }

    fn selection_bubble_unset(&self) -> Result<(), ToolkitError> {
        drop(self.inner.pointer.bubble_timer.take());
        if let Some(b) = self.inner.pointer.bubble.borrow().clone() { b.widget().hide()?; }
        Ok(())
    }

    fn selection_bubble_visible(&self) -> bool {
        self.inner.pointer.bubble.borrow().as_ref().is_some_and(|b| b.widget().is_visible())
    }

    fn show_selection_bubble(&self) -> Result<(), ToolkitError> {
        use crate::box_layout::BoxOrientation;
        let terr = |_| err(ErrorKind::Io, "entry: touch selection");
        drop(self.inner.pointer.bubble_timer.take());
        let (m, b, editable) = (self.editable(), self.editable().get_selection_bounds(), self.editable().get_editable());
        if !b.selected && !editable { return Ok(()); }
        if let Some(old) = self.inner.pointer.bubble.take() { old.widget().destroy(); }
        let pop = Popover::new(Some(&self.widget())).map_err(terr)?;
        pop.widget().get_style_context().map_err(terr)?.add_class("touch-selection").map_err(terr)?;
        pop.set_position(PopoverPosition::Bottom).map_err(terr)?;
        pop.set_modal(false).map_err(terr)?;
        let content = crate::widget_box::WidgetBox::new(BoxOrientation::Vertical, ENTRY_BUBBLE_SPACING);
        content.widget().set_margins(crate::widget_layout::WidgetMargins {
            left: ENTRY_BUBBLE_MARGIN, right: ENTRY_BUBBLE_MARGIN, top: ENTRY_BUBBLE_MARGIN, bottom: ENTRY_BUBBLE_MARGIN,
        });
        content.widget().show()?;
        let toolbar = crate::widget_box::WidgetBox::new(BoxOrientation::Horizontal, ENTRY_BUBBLE_SPACING);
        toolbar.widget().show()?;
        pop.set_child(Some(&OwnedWidget::new(content.clone()))).map_err(terr)?;
        content.add(OwnedWidget::new(toolbar.clone())).map_err(terr)?;
        let (all_sel, vis) = (b.bounds.start == 0 && b.bounds.end == m.text().len(), self.get_visibility());
        let tr = crate::localization::TranslationContext::new();
        for (show, act) in [
            (!all_sel && m.length() > 0, EntryBubbleAction::SelectAll),
            (editable && b.selected && vis, EntryBubbleAction::Cut),
            (b.selected && vis, EntryBubbleAction::Copy),
            (editable, EntryBubbleAction::Paste),
        ] { if show { self.append_bubble_action(&toolbar, act, &tr)?; } }
        if self.get_populate_all() { self.emit_popup_population(&OwnedWidget::new(content), Some(EntryPopupKind::Touch))?; }
        let (area, locs) = (self.get_text_area()?, self.cursor_locations()?);
        let sx = locs.cursor.clamp(0, area.width.max(0));
        let (mut rx, mut rw) = (area.x + sx, 0);
        if b.selected { let ex = locs.bound.clamp(0, area.width.max(0)); rx = area.x + sx.min(ex); rw = (ex - sx).abs(); }
        pop.set_pointing_to(Some(GdkRectangle {
            x: rx - ENTRY_BUBBLE_POINTING_PADDING, y: area.y - ENTRY_BUBBLE_POINTING_PADDING,
            width: rw + 2 * ENTRY_BUBBLE_POINTING_PADDING, height: area.height + 2 * ENTRY_BUBBLE_POINTING_PADDING,
        })).map_err(terr)?;
        self.inner.pointer.bubble.replace(Some(pop.clone()));
        pop.widget().show()
    }

    fn append_bubble_action(&self, toolbar: &crate::widget_box::WidgetBox, act: EntryBubbleAction, tr: &crate::localization::TranslationContext) -> Result<(), ToolkitError> {
        let terr = |_| err(ErrorKind::Io, "entry: touch selection");
        let img = Image::new();
        img.set_from_icon_name(Some(act.icon()), IconSize::MENU).map_err(terr)?;
        img.widget().show()?;
        let btn = Button::new_empty();
        btn.set_image(Some(&img))?;
        btn.set_focus_on_click(false)?;
        let label = tr.translate(Some(crate::localization::GTK_COMPAT_TRANSLATION_DOMAIN), act.label()).unwrap_or_else(|_| act.label().to_owned());
        btn.widget().set_tooltip_text(Some(&label))?;
        btn.widget().get_style_context().map_err(terr)?.add_class("image-button").map_err(terr)?;
        let weak = self.downgrade();
        btn.connect_clicked(move |_| {
            if let Some(e) = weak.upgrade() {
                if let Some(b) = e.inner.pointer.bubble.borrow().clone() { let _ = b.widget().hide(); }
                let _ = match act {
                    EntryBubbleAction::SelectAll => e.select_all(),
                    EntryBubbleAction::Cut => e.cut_clipboard(),
                    EntryBubbleAction::Copy => e.copy_clipboard(),
                    EntryBubbleAction::Paste => e.paste_clipboard(),
                };
            }
        })?;
        btn.widget().show()?;
        toolbar.add(OwnedWidget::new(btn)).map_err(terr)?;
        Ok(())
    }

    fn dismiss_touch_selection(&self) { let _ = self.selection_bubble_unset(); }
    fn release_touch_selection(&self) {
        drop(self.inner.pointer.bubble_timer.take());
        if let Some(b) = self.inner.pointer.bubble.take() { b.widget().destroy(); }
    }
}

#[derive(Clone, Copy, Debug)]
struct EntryCursorLocations { cursor: i32, bound: i32 }

const ENTRY_BINDING_SET: &str = "GtkEntry";
const ENTRY_MOVEMENT_NICKS: [(EntryMovementStep, &str); 10] = [
    (EntryMovementStep::LogicalPositions, "logical-positions"), (EntryMovementStep::VisualPositions, "visual-positions"),
    (EntryMovementStep::Words, "words"), (EntryMovementStep::DisplayLines, "display-lines"),
    (EntryMovementStep::DisplayLineEnds, "display-line-ends"), (EntryMovementStep::Paragraphs, "paragraphs"),
    (EntryMovementStep::ParagraphEnds, "paragraph-ends"), (EntryMovementStep::Pages, "pages"),
    (EntryMovementStep::BufferEnds, "buffer-ends"), (EntryMovementStep::HorizontalPages, "horizontal-pages"),
];
const ENTRY_DELETE_NICKS: [(EntryDeleteType, &str); 8] = [
    (EntryDeleteType::Characters, "chars"), (EntryDeleteType::WordEnds, "word-ends"),
    (EntryDeleteType::Words, "words"), (EntryDeleteType::DisplayLines, "display-lines"),
    (EntryDeleteType::DisplayLineEnds, "display-line-ends"), (EntryDeleteType::ParagraphEnds, "paragraph-ends"),
    (EntryDeleteType::Paragraphs, "paragraphs"), (EntryDeleteType::Whitespace, "whitespace"),
];

const ENTRY_MOVE_BINDINGS: [(&str, u32, EntryMovementStep, i64); 20] = [
    ("Right", 0, EntryMovementStep::VisualPositions, 1), ("Left", 0, EntryMovementStep::VisualPositions, -1),
    ("KP_Right", 0, EntryMovementStep::VisualPositions, 1), ("KP_Left", 0, EntryMovementStep::VisualPositions, -1),
    ("Right", ACCEL_CONTROL, EntryMovementStep::Words, 1), ("Left", ACCEL_CONTROL, EntryMovementStep::Words, -1),
    ("KP_Right", ACCEL_CONTROL, EntryMovementStep::Words, 1), ("KP_Left", ACCEL_CONTROL, EntryMovementStep::Words, -1),
    ("Right", ACCEL_ALT, EntryMovementStep::Words, 1), ("Left", ACCEL_ALT, EntryMovementStep::Words, -1),
    ("KP_Right", ACCEL_ALT, EntryMovementStep::Words, 1), ("KP_Left", ACCEL_ALT, EntryMovementStep::Words, -1),
    ("Home", 0, EntryMovementStep::DisplayLineEnds, -1), ("End", 0, EntryMovementStep::DisplayLineEnds, 1),
    ("KP_Home", 0, EntryMovementStep::DisplayLineEnds, -1), ("KP_End", 0, EntryMovementStep::DisplayLineEnds, 1),
    ("Home", ACCEL_CONTROL, EntryMovementStep::BufferEnds, -1), ("End", ACCEL_CONTROL, EntryMovementStep::BufferEnds, 1),
    ("KP_Home", ACCEL_CONTROL, EntryMovementStep::BufferEnds, -1), ("KP_End", ACCEL_CONTROL, EntryMovementStep::BufferEnds, 1),
];
const ENTRY_ACTION_BINDINGS: [(&str, u32, &str); 19] = [
    ("Return", 0, "activate"), ("ISO_Enter", 0, "activate"), ("KP_Enter", 0, "activate"),
    ("BackSpace", 0, "backspace"), ("BackSpace", ACCEL_SHIFT, "backspace"),
    ("x", ACCEL_CONTROL, "cut-clipboard"), ("c", ACCEL_CONTROL, "copy-clipboard"), ("v", ACCEL_CONTROL, "paste-clipboard"),
    ("Delete", ACCEL_SHIFT, "cut-clipboard"), ("Insert", ACCEL_CONTROL, "copy-clipboard"), ("Insert", ACCEL_SHIFT, "paste-clipboard"),
    ("KP_Delete", ACCEL_SHIFT, "cut-clipboard"), ("KP_Insert", ACCEL_CONTROL, "copy-clipboard"), ("KP_Insert", ACCEL_SHIFT, "paste-clipboard"),
    ("Insert", 0, "toggle-overwrite"), ("KP_Insert", 0, "toggle-overwrite"),
    ("period", ACCEL_CONTROL, "insert-emoji"), ("semicolon", ACCEL_CONTROL, "insert-emoji"), ("a", ACCEL_CONTROL | ACCEL_SHIFT, "unselect-all"),
];
const ENTRY_DELETE_BINDINGS: [(&str, u32, EntryDeleteType, i64); 5] = [
    ("Delete", 0, EntryDeleteType::Characters, 1), ("KP_Delete", 0, EntryDeleteType::Characters, 1),
    ("Delete", ACCEL_CONTROL, EntryDeleteType::WordEnds, 1), ("KP_Delete", ACCEL_CONTROL, EntryDeleteType::WordEnds, 1),
    ("BackSpace", ACCEL_CONTROL, EntryDeleteType::WordEnds, -1),
];

fn binding_enum<T: Copy>(table: &[(T, &str)], prefix: &str, arg: &BindingArgument) -> Option<T> {
    match arg {
        BindingArgument::Integer(i) => table.get(usize::try_from(*i).ok()?).map(|(v, _)| *v),
        BindingArgument::Identifier(s) | BindingArgument::String(s) => {
            let nick = s.strip_prefix(prefix).map_or_else(|| s.clone(), |r| r.to_ascii_lowercase().replace('_', "-"));
            table.iter().find(|(_, c)| *c == nick).map(|(v, _)| *v)
        }
        _ => None,
    }
}

struct EntryBindingTarget(WeakEntry);
impl BindingTarget for EntryBindingTarget {
    fn emit_binding_action(&self, signal: &BindingSignal) -> Result<bool, ToolkitError> {
        let entry = self.0.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Action, ErrorKind::Destroyed, "binding: destroyed"))?;
        Ok(entry.emit_binding_signal(signal).is_some())
    }
    fn binding_sets(&self) -> Vec<String> { vec![ENTRY_BINDING_SET.to_owned()] }
}

impl Entry {
    fn install_key_bindings(&self) -> Result<(), ToolkitError> {
        let registry = BindingRegistry::new(AcceleratorPolicy::default());
        let set = registry.new_set(ENTRY_BINDING_SET).map_err(|_| err(ErrorKind::InvalidProperty, "entry: invalid property"))?;
        let key = crate::keysym::keyval_from_name;
        let movement = |step: EntryMovementStep, count: i64, extend: bool| {
            let nick = ENTRY_MOVEMENT_NICKS.iter().find(|(c, _)| *c == step).map_or("", |(_, n)| *n);
            [BindingArgument::Identifier(nick.to_owned()), BindingArgument::Integer(count), BindingArgument::Boolean(extend)]
        };
        for (name, mods, step, count) in ENTRY_MOVE_BINDINGS {
            set.add_signal(key(name), mods, "move-cursor", &movement(step, count, false));
            set.add_signal(key(name), mods | ACCEL_SHIFT, "move-cursor", &movement(step, count, true));
        }
        for name in ["a", "slash"] {
            set.add_signal(key(name), ACCEL_CONTROL, "move-cursor", &movement(EntryMovementStep::BufferEnds, -1, false));
            set.add_signal(key(name), ACCEL_CONTROL, "move-cursor", &movement(EntryMovementStep::BufferEnds, 1, true));
        }
        let unselect = movement(EntryMovementStep::VisualPositions, 0, false);
        set.add_signal(key("backslash"), ACCEL_CONTROL, "move-cursor", &unselect);
        for (name, mods, sig) in ENTRY_ACTION_BINDINGS {
            if sig == "unselect-all" { set.add_signal(key(name), mods, "move-cursor", &unselect); }
            else { set.add_signal(key(name), mods, sig, &[]); }
        }
        for (name, mods, kind, count) in ENTRY_DELETE_BINDINGS {
            let nick = ENTRY_DELETE_NICKS.iter().find(|(c, _)| *c == kind).map_or("", |(_, n)| *n);
            set.add_signal(key(name), mods, "delete-from-cursor", &[BindingArgument::Identifier(nick.to_owned()), BindingArgument::Integer(count)]);
        }
        self.widget().set_key_bindings(Some((registry, Rc::new(EntryBindingTarget(self.downgrade())))))
    }

    fn emit_binding_signal(&self, signal: &BindingSignal) -> Option<Result<(), ToolkitError>> {
        let int = |a: &BindingArgument| match a { BindingArgument::Integer(v) => i32::try_from(*v).ok(), _ => None };
        let bool_ = |a: &BindingArgument| match a { BindingArgument::Boolean(v) => Some(*v), BindingArgument::Integer(v) => Some(*v != 0), _ => None };
        Some(match (signal.name.as_str(), signal.arguments.as_slice()) {
            ("move-cursor", [s, c, e]) => self.move_cursor_action(binding_enum(&ENTRY_MOVEMENT_NICKS, "GTK_MOVEMENT_", s)?, int(c)?, bool_(e)?, self.widget().direction()),
            ("delete-from-cursor", [k, c]) => self.delete_from_cursor(binding_enum(&ENTRY_DELETE_NICKS, "GTK_DELETE_", k)?, int(c)?),
            ("insert-at-cursor", [BindingArgument::String(t)]) => self.insert_at_cursor(t),
            ("backspace", []) => self.backspace(),
            ("activate", []) => self.activate(),
            ("cut-clipboard", []) => self.cut_clipboard(),
            ("copy-clipboard", []) => self.copy_clipboard(),
            ("paste-clipboard", []) => self.paste_clipboard(),
            ("toggle-overwrite", []) => self.toggle_overwrite(),
            ("insert-emoji", []) => self.insert_emoji(),
            _ => return None,
        })
    }
}
