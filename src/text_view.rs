//! Module: hex_toolkit.text_view
//! Purpose: Own a buffer-backed text view with editable actions and shaped layout.
//! Architecture: The buffer and IM context drive run-last editable actions; the display body
//! shapes text spans with explicit services or ones derived from the inherited text environment.
//! Realized views own a widget window with text and border child windows holding the children;
//! bidi feeds Pango-style cursor geometry; GtkScrollable adjustments scroll the text window.
//!
//! Text wraps at words by default, breaking long tokens at character boundaries.
//! Use `set_wrap_mode(TextAttributeWrap::None)` for unwrapped text. Add the view to
//! a `ScrolledWindow` for automatic bars, or set each axis to `Always` with `set_policies`.

use crate::adjustment::Adjustment;
use crate::alignment::Alignment;
use crate::clipboard::Clipboard;
use crate::context::{MainContext, TaskId};
use crate::entry::{EntryDeleteType, EntryInputHints, EntryInputPurpose, EntryMovementStep};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::EventControllerKey;
use crate::gdk_event::{GdkEvent, GdkEventMask};
use crate::gdk_window::GdkWindow;
use crate::geometry::GdkRectangle;
use crate::identity::OwnerId;
use crate::im_context::{ImContext, ImProperty};
use crate::signal::{HandlerId, Signal};
use crate::text_attributes::{
    TextAttributeFontProvider, TextAttributeWrap, TextAttributesValues, TextFontDescription,
    TextJustification, TextTabArray,
};
use crate::text_buffer::{
    TextBuffer, TextBufferClipboardRequest, TextChildAnchor, TextEmbeddedObject, TextIter,
    TextMarkGravity, TextMarkHandle,
};
use crate::text_layout::{
    ShapedTextLayout, ShapedTextLayoutOptions, TEXT_TAB_DEFAULT_SPACES, TextTabStops,
};
use crate::viewport::ViewportScrollPolicy;
use crate::widget::{WidgetChange, WidgetError, WidgetState};
use crate::widget_layout::WidgetLayoutAxis;
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

const TAB_KEYVAL: u32 = 0xff09;
const TEXT_VIEW_PIXEL_ROUND_OFFSET: f64 = 0.5;
const TEXT_VIEW_SPACE_FOR_CURSOR: f64 = 1.0;
const TEXT_VIEW_MENU_KEYVAL: u32 = 0xff67;
const TEXT_VIEW_F7_KEYVAL: u32 = 0xffc4;
const TEXT_VIEW_F10_KEYVAL: u32 = 0xffc7;
const TEXT_VIEW_POPUP_IGNORED_MODIFIERS: u32 =
    crate::accelerator::ACCEL_LOCK | crate::accelerator::ACCEL_MOD2;
const TEXT_VIEW_NOTIFY_DETAILS: &[&str] = &[
    "buffer", "im-module", "populate-all", "accepts-tab", "cursor-visible", "editable", "overwrite",
    "monospace", "zoom", "wrap-mode", "justification", "tabs", "input-purpose", "input-hints",
    "top-margin", "bottom-margin", "left-margin", "right-margin", "indent", "pixels-above-lines",
    "pixels-below-lines", "pixels-inside-wrap", "hadjustment", "vadjustment", "hscroll-policy",
    "vscroll-policy",
];

fn source(error: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text view: source: {:?}", format!("{error:?}")))
}
fn invalid() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text view: invalid value")
}
fn stale() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Text, ErrorKind::Stale, "text view: stale operation")
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum TextViewAction {
    Backspace, CopyClipboard, CutClipboard, PasteClipboard, InsertEmoji, PopulatePopup, SetAnchor,
    ToggleOverwrite, ToggleCursorVisible, SelectAll,
}

#[derive(Clone)]
pub struct TextViewActionRequest { pub view: TextView, pub select: bool }

#[derive(Clone)]
pub enum TextViewPropertyValue {
    #[allow(dead_code)] Buffer(Option<TextBuffer>),
    Bool(bool),
    Number(i32),
    Wrap(TextAttributeWrap),
    Justification(TextJustification),
    #[allow(dead_code)] Tabs(Option<TextTabArray>),
    Purpose(EntryInputPurpose),
    Hints(EntryInputHints),
    #[allow(dead_code)] ImModule(Option<String>),
    #[allow(dead_code)] Adjustment(Option<Adjustment>),
    #[allow(dead_code)] ScrollPolicy(ViewportScrollPolicy),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextViewLayer { Below, Above, BelowText, AboveText }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextViewScrollStep { Steps, Pages, Ends, HorizontalSteps, HorizontalPages, HorizontalEnds }

#[derive(Clone)]
pub struct TextViewViewportRequest { pub view: TextView, pub step: TextViewScrollStep, pub count: i32 }

/// Run-last action signal: ordinary handlers, class default, then after handlers.
struct ActionSignal<T> {
    before: Signal<T>,
    after: Signal<T>,
    stops: RefCell<Vec<Rc<Cell<bool>>>>,
}

impl<T> ActionSignal<T> {
    fn new() -> Self { Self { before: Signal::new(), after: Signal::new(), stops: RefCell::new(Vec::new()) } }
    fn stop(&self) -> bool { self.stops.borrow().last().is_some_and(|s| { s.set(true); true }) }
    fn run(&self, value: &T, default: impl FnOnce() -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        self.run_with(value, Rc::new(Cell::new(false)), default)
    }
    fn run_with(&self, value: &T, stopped: Rc<Cell<bool>>, default: impl FnOnce() -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        self.stops.borrow_mut().push(stopped.clone());
        let (after, before) = (self.after.snapshot_ids(), self.before.snapshot_ids());
        self.before.emit_in(value, &before, |_, ()| false, || stopped.get());
        let result = if stopped.get() { Ok(()) } else { default() };
        if !stopped.get() { self.after.emit_in(value, &after, |_, ()| false, || stopped.get()); }
        self.stops.borrow_mut().pop();
        result
    }
    fn connect(&self, after: bool, cb: impl Fn(&T) + 'static) -> HandlerId {
        if after { self.after.connect(cb) } else { self.before.connect(cb) }
    }
    fn disconnect(&self, handler: HandlerId) -> bool { self.before.disconnect(handler) || self.after.disconnect(handler) }
    fn disconnect_all(&self) { self.before.disconnect_all(); self.after.disconnect_all(); }
}

pub trait TextViewClass {
    fn focus_affects_layers(&self) -> bool { true }
    fn scrolls_with_text(&self) -> bool { false }
    fn move_viewport(&self, r: &TextViewViewportRequest) -> Result<(), ToolkitError> { r.view.move_viewport_default(r.step, r.count) }
    fn move_cursor(&self, r: &TextViewMoveRequest) -> Result<(), ToolkitError> { r.view.move_cursor_default(r.step, r.count, r.extend_selection) }
    fn delete_from_cursor(&self, r: &TextViewDeleteRequest) -> Result<(), ToolkitError> { r.view.delete_from_cursor_default(r.kind, r.count) }
    fn extend_selection(&self, r: &TextViewExtendSelectionRequest) -> Result<bool, ToolkitError> { r.view.extend_selection_default(r) }
    fn draw_layer(&self, _v: &TextView, _l: TextViewLayer, _ly: &TextViewStyledLayout, _f: &mut Vec<crate::vector_render::VectorFill>) -> Result<(), ToolkitError> { Ok(()) }
    fn create_buffer(&self, _view: &TextView) -> Result<TextBuffer, ToolkitError> { Ok(TextBuffer::new()) }
    fn insert_at_cursor(&self, view: &TextView, text: &str) -> Result<(), ToolkitError> { view.insert_at_cursor_default(text) }
    fn backspace(&self, view: &TextView) -> Result<(), ToolkitError> { view.backspace_default() }
    fn toggle_overwrite(&self, view: &TextView) -> Result<(), ToolkitError> { view.set_overwrite(!view.get_overwrite()) }
    fn set_anchor(&self, view: &TextView) -> Result<(), ToolkitError> { view.set_anchor_default() }
    fn copy_clipboard(&self, view: &TextView) -> Result<(), ToolkitError> { view.schedule_clipboard(TextViewAction::CopyClipboard).map(|_| ()) }
    fn cut_clipboard(&self, view: &TextView) -> Result<(), ToolkitError> { view.schedule_clipboard(TextViewAction::CutClipboard).map(|_| ()) }
    fn paste_clipboard(&self, view: &TextView) -> Result<(), ToolkitError> { view.schedule_clipboard(TextViewAction::PasteClipboard).map(|_| ()) }
    fn insert_emoji(&self, view: &TextView) -> Result<(), ToolkitError> { view.insert_emoji_default() }
    fn populate_popup(&self, _view: &TextView) -> Result<(), ToolkitError> { Ok(()) }
    fn populate_popup_content(&self, request: &TextViewPopupRequest) -> Result<(), ToolkitError> { self.populate_popup(&request.view) }
}

struct DefaultTextViewClass;
impl TextViewClass for DefaultTextViewClass {
    fn focus_affects_layers(&self) -> bool { false }
    fn scrolls_with_text(&self) -> bool { true }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextViewWindowType { Private, Widget, Text, Left, Right, Top, Bottom }

const BORDER_LEFT: usize = 0;
const BORDER_RIGHT: usize = 1;
const BORDER_TOP: usize = 2;
const BORDER_BOTTOM: usize = 3;
const TEXT_WINDOW_INITIAL_SIZE: i32 = 200;
const UNALLOCATED_SIZE: (i32, i32) = (1, 1);
const TEXT_VIEW_WINDOW_QDATA: &str = "gtk-text-view-text-window";
const TEXT_VIEW_TEXT_CURSOR: &str = "text";
const TEXT_VIEW_CLIPBOARD_SELECTION: &str = "CLIPBOARD";
const TEXT_VIEW_PRIMARY_SELECTION: &str = "PRIMARY";
const TEXT_VIEW_NATIVE_KINDS: [TextViewWindowType; 5] = [
    TextViewWindowType::Text, TextViewWindowType::Left, TextViewWindowType::Right,
    TextViewWindowType::Top, TextViewWindowType::Bottom,
];

fn axis_slot(axis: WidgetLayoutAxis) -> usize {
    match axis { WidgetLayoutAxis::Horizontal => 0, WidgetLayoutAxis::Vertical => 1 }
}

impl TextViewWindowType {
    fn border(self) -> Option<usize> {
        match self {
            Self::Left => Some(BORDER_LEFT), Self::Right => Some(BORDER_RIGHT),
            Self::Top => Some(BORDER_TOP), Self::Bottom => Some(BORDER_BOTTOM),
            _ => None,
        }
    }
    fn scrolls(self) -> (bool, bool) {
        (matches!(self, Self::Text | Self::Top | Self::Bottom), matches!(self, Self::Text | Self::Left | Self::Right))
    }
}

#[derive(Clone)]
enum TextViewChildPosition {
    Anchor(TextChildAnchor),
    Window { window: TextViewWindowType, x: i32, y: i32 },
}

struct TextViewChild {
    body: OwnedWidget,
    state: WidgetState,
    owner: OwnerId,
    position: RefCell<TextViewChildPosition>,
    handler: Cell<Option<HandlerId>>,
}

impl TextViewChild {
    fn window_type(&self) -> TextViewWindowType {
        match &*self.position.borrow() {
            TextViewChildPosition::Anchor(_) => TextViewWindowType::Text,
            TextViewChildPosition::Window { window, .. } => *window,
        }
    }
    fn is_anchored(&self) -> bool { matches!(&*self.position.borrow(), TextViewChildPosition::Anchor(_)) }
    fn has_anchor(&self, anchor: &TextChildAnchor) -> bool {
        matches!(&*self.position.borrow(), TextViewChildPosition::Anchor(cur) if cur.id() == anchor.id())
    }
    fn detach(&self) {
        if let Some(h) = self.handler.take() { self.state.disconnect_changed(h); }
        if let TextViewChildPosition::Anchor(anchor) = &*self.position.borrow() { anchor.unregister_widget(self.owner); }
        self.state.release_container_parent(self.owner);
    }
}

impl Drop for TextViewChild { fn drop(&mut self) { self.detach(); } }

struct TextViewWidgetClass(RefCell<WeakTextView>);

impl TextViewWidgetClass {
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> crate::widget_layout::WidgetAxisSize {
        let Some(view) = self.0.borrow().upgrade() else {
            return crate::widget_layout::WidgetAxisSize { minimum: 0, natural: 0 };
        };
        let b = view.0.state.borrow().borders;
        let (along, across) = match axis {
            WidgetLayoutAxis::Horizontal => (b[BORDER_LEFT] + b[BORDER_RIGHT], b[BORDER_TOP] + b[BORDER_BOTTOM]),
            WidgetLayoutAxis::Vertical => (b[BORDER_TOP] + b[BORDER_BOTTOM], b[BORDER_LEFT] + b[BORDER_RIGHT]),
        };
        let for_size = if for_size < 0 { for_size } else { (for_size - across).max(0) };
        match view.0.alignment.widget().preferred_axis(axis, for_size) {
            Ok(s) if s.minimum >= 0 && s.natural >= 0 => crate::widget_layout::WidgetAxisSize {
                minimum: s.minimum.saturating_add(along),
                natural: s.natural.saturating_add(along),
            },
            Ok(s) => s,
            Err(_) => crate::widget_layout::WidgetAxisSize { minimum: -1, natural: -1 },
        }
    }
}

impl crate::widget::WidgetClass for TextViewWidgetClass {
    fn queue_focus_draw(&self, widget: &WidgetState) -> Result<(), WidgetError> {
        if let Some(view) = self.0.borrow().upgrade()
            && !view.0.class.focus_affects_layers()
            && view.queue_gpu_caret_draw()
        { return Ok(()); }
        widget.queue_draw()
    }
    fn retire_signal_handlers(&self, _: &WidgetState) {
        if let Some(view) = self.0.borrow().upgrade() {
            let i = &view.0;
            i.insert.disconnect_all(); i.move_viewport.disconnect_all();
            i.move_cursor.disconnect_all(); i.delete_cursor.disconnect_all();
            i.extend_selection.disconnect_all(); i.preedit_changed.disconnect_all();
            i.populate_popup.disconnect_all();
            for s in i.actions.values() { s.disconnect_all(); }
        }
    }
    fn get_request_mode(&self, _: &WidgetState) -> crate::widget_layout::WidgetRequestMode { crate::widget_layout::WidgetRequestMode::HeightForWidth }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> crate::widget_layout::WidgetAxisSize {
        self.measure(axis, if axis == WidgetLayoutAxis::Vertical { for_size } else { -1 })
    }
    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> {
        self.0.borrow().upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.realize_native()
    }
    fn map<'a>(&'a self, _: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            self.0.borrow().upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.widget().map_container_default().await
        })
    }
    fn raster_child_window_origin(&self, _: &WidgetState, child: &WidgetState) -> Option<crate::widget::WidgetWindowOrigin> {
        let view = self.0.borrow().upgrade()?;
        let area = view.window_area(view.child_window_type(child)).ok()?;
        Some(crate::widget::WidgetWindowOrigin { x: area.x, y: area.y })
    }
    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        if let Some(view) = self.0.borrow().upgrade() { view.0.paragraph_cache.take(); }
        Box::pin(widget.unmap_container_default())
    }
    fn style_updated(&self, _widget: &WidgetState) {
        if let Some(view) = self.0.borrow().upgrade() { view.0.derived_services.take(); }
    }
    fn state_flags_changed(&self, change: &crate::widget::WidgetStateFlagsChange) {
        if let Some(view) = self.0.borrow().upgrade() {
            view.0.derived_services.take();
            let ins = crate::widget::WidgetStateFlags::INSENSITIVE;
            if change.previous.contains(ins) != change.current.contains(ins) && change.widget.get_realized() {
                let _ = view.sync_text_cursor();
            }
        }
    }
    fn unrealize<'a>(&'a self, widget: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            match self.0.borrow().upgrade() { Some(view) => view.unrealize_native().await, None => widget.unrealize_default().await }
        })
    }
    fn size_allocate(&self, widget: &WidgetState, allocation: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        let Some(view) = self.0.borrow().upgrade() else { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation")); };
        widget.size_allocate_default(allocation)?;
        view.configure_natives().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        let failed = |_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request");
        let text = view.window_area(TextViewWindowType::Text).map_err(failed)?;
        view.0.alignment.widget().size_allocate_with_baseline(GdkRectangle { x: 0, y: 0, ..text }, -1)?;
        view.allocate_children().map_err(failed)
    }
    fn draw(&self, draw: &crate::widget::WidgetDraw) -> Result<bool, ToolkitError> { Ok(self.0.borrow().upgrade().is_some_and(|v| v.draw_children(draw).is_ok())) }
    fn scroll_event(&self, event: &crate::widget::WidgetEvent) -> bool { self.0.borrow().upgrade().is_some_and(|v| v.handle_standalone_scroll(&event.event)) }
}

struct TextViewSelectionClipboard { buffer: Option<TextBuffer>, clipboard: Clipboard }
impl Drop for TextViewSelectionClipboard { fn drop(&mut self) { if let Some(b) = &self.buffer { let _ = b.remove_selection_clipboard(&self.clipboard); } } }
struct TextViewPrimaryInput { gesture: crate::gesture::GestureMultiPress, handler: HandlerId }
impl Drop for TextViewPrimaryInput { fn drop(&mut self) { self.gesture.disconnect(self.handler); let _ = self.gesture.controller().detach(); } }
struct BufferBinding { buffer: TextBuffer, handler: HandlerId }
impl Drop for BufferBinding { fn drop(&mut self) { self.buffer.disconnect_changed(self.handler); } }
struct TextViewScrollAxis { adjustment: Adjustment, handler: HandlerId }
impl Drop for TextViewScrollAxis { fn drop(&mut self) { self.adjustment.disconnect_value_changed(self.handler); } }
struct TextViewNativeWindow { kind: TextViewWindowType, outer: GdkWindow, bin: GdkWindow }

struct State {
    buffer: Option<BufferBinding>, attributes: TextAttributesValues,
    margins: [i32; 2], borders: [i32; 4],
    accepts_tab: bool, cursor_visible: bool, overwrite: bool, monospace: bool,
    im_module: Option<String>, populate_all: bool,
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState, child_owner: OwnerId, children: RefCell<Vec<Rc<TextViewChild>>>,
    alignment: Alignment, context: ImContext, im_handlers: RefCell<Vec<HandlerId>>, im_cursor_updating: Cell<bool>,
    state: RefCell<State>, class: Rc<dyn TextViewClass>,
    insert: ActionSignal<String>, move_viewport: ActionSignal<TextViewViewportRequest>,
    move_cursor: ActionSignal<TextViewMoveRequest>, delete_cursor: ActionSignal<TextViewDeleteRequest>,
    extend_selection: Signal<TextViewExtendSelectionRequest, bool>,
    actions: std::collections::BTreeMap<TextViewAction, ActionSignal<TextViewActionRequest>>,
    preedit_changed: Signal<String>, virtual_cursor: Cell<Option<(TextIter, [Option<f64>; 2])>>,
    scroll_axes: RefCell<[Option<TextViewScrollAxis>; 2]>, scroll_policies: crate::viewport::ScrollablePolicies,
    content_size: Cell<[f64; 2]>, native: RefCell<Vec<TextViewNativeWindow>>,
    key_controller: RefCell<Option<EventControllerKey>>, primary_input: RefCell<Option<TextViewPrimaryInput>>,
    display: WidgetState, render_services: RefCell<Option<Rc<TextViewRenderServices>>>,
    derived_services: RefCell<Option<DerivedServicesCache>>,
    styled_layout: RefCell<Option<Rc<TextViewStyledLayout>>>,
    clipboard_services: RefCell<Option<TextViewClipboardServices>>,
    selection_clipboard: RefCell<Option<TextViewSelectionClipboard>>, realized_primary: Cell<bool>,
    clipboard_tasks: RefCell<Vec<TextViewClipboardTask>>, clipboard_completed: Signal<TextViewClipboardCompletion>,
    lifecycle_handler: Cell<Option<HandlerId>>, viewport_only: Cell<bool>, layout_epoch: Cell<u64>,
    dirty_offset: Cell<Option<usize>>,
    paragraph_cache: RefCell<ParagraphCache>, last_frame: RefCell<Option<TextFrame>>,
    gpu_frame: RefCell<Option<GpuTextFrame>>, rows_tick: Cell<bool>, text_window_size: Cell<(i32, i32)>,
    first_validated: Cell<bool>, blink: RefCell<Option<crate::cursor_blink::CursorBlink>>,
    blink_explicit: Cell<bool>, blink_settings_handler: Cell<Option<HandlerId>>,
    popup_cancel: RefCell<Rc<Cell<bool>>>, popup_task: RefCell<Option<TextViewPopupTask>>,
    popup: RefCell<Option<Rc<TextViewPopup>>>, populate_popup: ActionSignal<TextViewPopupRequest>,
    pending_scroll: RefCell<Option<TextViewPendingScroll>>, emoji_chooser: RefCell<Option<TextViewEmojiChooser>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.lifecycle_handler.take() { self.widget.disconnect_changed(h); }
        if let Some(h) = self.blink_settings_handler.take() { self.widget.disconnect_settings_changed(h); }
        if let Some(c) = self.key_controller.get_mut().take() { let _ = c.controller().detach(); }
        for h in self.im_handlers.get_mut().drain(..) { self.context.disconnect(h); }
        self.alignment.widget().release_container_parent(self.child_owner);
        self.alignment.widget().destroy();
        self.widget.destroy();
    }
}

#[derive(Clone)]
pub struct TextView(Rc<Inner>);

crate::impl_rc_handle!(TextView => Inner);
pub type WeakTextView = crate::handle::WeakHandle<TextView>;

struct TextViewBlinkController(WeakTextView);
impl crate::event_controller::EventControllerClass for TextViewBlinkController {
    fn set_runtime_timing(
        &self,
        _: &crate::event_controller::EventController,
        service: crate::context::WeakRuntimeTimingService,
    ) -> Result<(), crate::event_controller::ControllerError> {
        if let Some(view) = self.0.upgrade() { let _ = view.bind_cursor_blink_service(service); }
        Ok(())
    }
}

impl WidgetObject for TextView {
    fn value_interfaces(&self) -> crate::widget_object::WidgetValueInterfaces {
        crate::widget_object::WidgetValueInterfaces { text_buffer: Some(self.get_buffer()), ..Default::default() }
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        Ok(self.0.children.borrow().iter().rev().map(|c| c.body.clone()).collect())
    }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let mut children = self.show_all_children()?;
        children.push(OwnedWidget::new(self.0.alignment.clone()));
        Ok(children)
    }
    fn scrollable(&self) -> Option<&dyn crate::viewport::Scrollable> { Some(self) }
}

impl crate::viewport::Scrollable for TextView {
    fn scroll_adjustment(&self, axis: WidgetLayoutAxis) -> Adjustment { self.adjustment(axis) }
    fn set_scroll_adjustment(&self, axis: WidgetLayoutAxis, adj: Option<Adjustment>) -> Result<(), Box<dyn std::error::Error>> {
        Ok(self.set_adjustment(axis, adj)?)
    }
    fn scroll_policy(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy { self.0.scroll_policies.get(axis) }
    fn scroll_border(&self) -> Option<crate::widget_paint::WidgetPaintPadding> {
        let b = self.0.state.borrow().borders;
        Some(crate::widget_paint::WidgetPaintPadding {
            left: b[BORDER_LEFT].max(0) as u32, top: b[BORDER_TOP].max(0) as u32,
            right: b[BORDER_RIGHT].max(0) as u32, bottom: b[BORDER_BOTTOM].max(0) as u32,
        })
    }
}

fn replace_if_changed<T: PartialEq>(slot: &mut T, value: T) -> bool {
    if *slot == value { false } else { *slot = value; true }
}

macro_rules! clamped_prop_accessors {
    ($($get:ident, $set:ident => $prop:literal, $($field:ident).+ $([$idx:literal])?;)*) => {
        impl TextView {
            $(
                pub fn $get(&self) -> i32 { self.0.state.borrow().$($field).+ $([$idx])? }
                pub fn $set(&self, value: i32) {
                    let _ = self.assign_property($prop, TextViewPropertyValue::Number(value.max(0)), false);
                }
            )*
        }
    };
}

clamped_prop_accessors! {
    get_top_margin, set_top_margin => "top-margin", margins[0];
    get_bottom_margin, set_bottom_margin => "bottom-margin", margins[1];
    get_left_margin, set_left_margin => "left-margin", attributes.left_margin;
    get_right_margin, set_right_margin => "right-margin", attributes.right_margin;
    get_pixels_above_lines, set_pixels_above_lines => "pixels-above-lines", attributes.pixels_above_lines;
    get_pixels_below_lines, set_pixels_below_lines => "pixels-below-lines", attributes.pixels_below_lines;
    get_pixels_inside_wrap, set_pixels_inside_wrap => "pixels-inside-wrap", attributes.pixels_inside_wrap;
}

macro_rules! clipboard_intercept_methods {
    ($($name:ident => $action:ident;)*) => {
        impl TextView {
            $(
                pub fn $name(&self, callback: impl Fn(&TextView) -> bool + 'static) -> HandlerId {
                    self.connect_action(TextViewAction::$action, move |r| {
                        if callback(&r.view) { r.view.stop_action_emission(TextViewAction::$action); }
                    })
                }
            )*
        }
    };
}

clipboard_intercept_methods! {
    connect_before_paste_clipboard => PasteClipboard;
    connect_before_copy_clipboard => CopyClipboard;
    connect_before_cut_clipboard => CutClipboard;
}

impl TextView {
    pub fn new() -> Result<Self, ToolkitError> {
        Self::with_class(None, crate::im_context::ImMulticontext::default().context(), Rc::new(DefaultTextViewClass))
    }

    pub fn new_with_buffer(buffer: TextBuffer) -> Result<Self, ToolkitError> {
        Self::with_class(Some(buffer), crate::im_context::ImMulticontext::default().context(), Rc::new(DefaultTextViewClass))
    }

    pub fn with_input_registry(buffer: Option<TextBuffer>, registry: &crate::im_context::ImModuleRegistry) -> Result<Self, ToolkitError> {
        Self::with_class(buffer, crate::im_context::ImMulticontext::new(registry.clone()).context(), Rc::new(DefaultTextViewClass))
    }

    pub fn with_class(buffer: Option<TextBuffer>, context: ImContext, class: Rc<dyn TextViewClass>) -> Result<Self, ToolkitError> {
        let display_class = Rc::new(TextViewDisplayClass(RefCell::new(WeakTextView::new())));
        let display = WidgetState::with_class(display_class.clone());
        display.set_visible(true)?;
        let alignment = Alignment::new(0.0, 0.0, 1.0, 1.0).map_err(source)?;
        alignment.set_child(Some(OwnedWidget::new(display.clone()))).map_err(source)?;
        alignment.widget().set_visible(true)?;
        let widget_class = Rc::new(TextViewWidgetClass(RefCell::new(WeakTextView::new())));
        let widget = WidgetState::with_builtin_class(widget_class.clone(), "GtkTextView", "textview");
        widget.set_can_focus(true)?;
        widget.set_has_window(true).map_err(source)?;
        let child_owner = OwnerId::new();
        alignment.widget().claim_container_parent(child_owner, &widget)?;
        use TextViewAction as A;
        let actions = [
            A::Backspace, A::CopyClipboard, A::CutClipboard, A::PasteClipboard, A::InsertEmoji,
            A::PopulatePopup, A::SetAnchor, A::ToggleOverwrite, A::ToggleCursorVisible, A::SelectAll,
        ].into_iter().map(|k| (k, ActionSignal::new())).collect();
        let view = Self(Rc::new(Inner {
            widget, child_owner, alignment, context, class, actions, display,
            children: RefCell::new(Vec::new()), im_handlers: RefCell::new(Vec::new()), im_cursor_updating: Cell::new(false),
            state: RefCell::new(State {
                buffer: None,
                attributes: TextAttributesValues {
                    wrap_mode: TextAttributeWrap::WordCharacter,
                    left_margin: 12, right_margin: 12,
                    ..TextAttributesValues::default()
                },
                margins: [10, 10], borders: [0; 4],
                accepts_tab: true, cursor_visible: true, overwrite: false, monospace: false, im_module: None, populate_all: false,
            }),
            insert: ActionSignal::new(), move_viewport: ActionSignal::new(), move_cursor: ActionSignal::new(),
            delete_cursor: ActionSignal::new(), extend_selection: Signal::new(), preedit_changed: Signal::new(),
            virtual_cursor: Cell::new(None), scroll_axes: RefCell::new([None, None]),
            scroll_policies: crate::viewport::ScrollablePolicies::default(), content_size: Cell::new([0.0; 2]),
            native: RefCell::new(Vec::new()), key_controller: RefCell::new(None), primary_input: RefCell::new(None),
            render_services: RefCell::new(None), derived_services: RefCell::new(None), styled_layout: RefCell::new(None), clipboard_services: RefCell::new(None),
            selection_clipboard: RefCell::new(None), realized_primary: Cell::new(false), clipboard_tasks: RefCell::new(Vec::new()),
            clipboard_completed: Signal::new(), lifecycle_handler: Cell::new(None), viewport_only: Cell::new(false),
            layout_epoch: Cell::new(0), dirty_offset: Cell::new(None), paragraph_cache: RefCell::default(), last_frame: RefCell::new(None),
            gpu_frame: RefCell::new(None), rows_tick: Cell::new(false), text_window_size: Cell::new((TEXT_WINDOW_INITIAL_SIZE, TEXT_WINDOW_INITIAL_SIZE)),
            first_validated: Cell::new(false), blink: RefCell::new(None), blink_explicit: Cell::new(false),
            blink_settings_handler: Cell::new(None), popup_cancel: RefCell::new(Rc::new(Cell::new(false))),
            popup_task: RefCell::new(None), popup: RefCell::new(None), populate_popup: ActionSignal::new(),
            pending_scroll: RefCell::new(None), emoji_chooser: RefCell::new(None),
        }));
        let weak = view.downgrade();
        view.widget().set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new))?;
        display_class.0.replace(view.downgrade());
        widget_class.0.replace(view.downgrade());
        let weak = view.downgrade();
        view.0.lifecycle_handler.set(Some(view.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(v)) = (c, weak.upgrade()) { v.retire(); }
        })?));
        let weak = view.downgrade();
        view.0.blink_settings_handler.set(Some(view.widget().connect_settings_changed(move |_| {
            if let Some(v) = weak.upgrade() { let _ = v.refresh_cursor_blink(); }
        })?));
        for axis in [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical] { view.bind_adjustment(axis, None)?; }
        let buffer = buffer.or_else(|| view.0.class.clone().create_buffer(&view).ok());
        if buffer.is_some() { view.set_buffer(buffer)?; }
        view.connect_input_method();
        view.install_key_controller()?;
        view.install_primary_input()?;
        view.synchronize()?;
        Ok(view)
    }

    fn retire(&self) {
        self.0.primary_input.take();
        self.0.blink.take();
        self.0.selection_clipboard.take();
        self.retire_all_children();
        self.0.alignment.widget().destroy();
        self.cancel_pending_scroll();
        self.cancel_clipboard_requests();
        self.cancel_popup_request();
        if let Some(popup) = self.0.popup.take() { popup.widget().destroy(); }
    }

    fn connect_input_method(&self) {
        let ctx = &self.0.context;
        let w1 = self.downgrade();
        let commit = ctx.connect_commit(move |text| { if let Some(v) = w1.upgrade() { let _ = v.commit_text(text); } });
        let w2 = self.downgrade();
        let preedit = ctx.connect_preedit_changed(move |_| { if let Some(v) = w2.upgrade() { let _ = v.update_preedit(); } });
        let w3 = self.downgrade();
        let retrieve = ctx.connect_retrieve_surrounding(move |_| w3.upgrade().is_some_and(|v| v.publish_surrounding().is_ok()));
        let w4 = self.downgrade();
        let delete = ctx.connect_delete_surrounding(move |r| {
            w4.upgrade().is_some_and(|v| matches!(v.delete_surrounding(r.offset_characters, r.count_characters), Ok(true)))
        });
        self.0.im_handlers.borrow_mut().extend([commit, preedit, retrieve, delete]);
    }

    fn update_preedit(&self) -> Result<(), ToolkitError> {
        let preedit = self.0.context.get_preedit_string().map_err(source)?;
        self.synchronize()?;
        self.0.preedit_changed.emit(&preedit.text);
        Ok(())
    }

    fn install_key_controller(&self) -> Result<(), ToolkitError> {
        let controller = EventControllerKey::new(&self.widget()).map_err(source)?;
        controller.set_im_context(Some(Rc::new(self.0.context.clone()))).map_err(source)?;
        let w1 = self.downgrade();
        controller.connect_focus_in(move |_| {
            if let Some(v) = w1.upgrade() {
                if v.get_editable() { let _ = v.0.context.focus_in(); }
                let _ = v.refresh_cursor_blink();
            }
        });
        let w2 = self.downgrade();
        controller.connect_focus_out(move |_| {
            if let Some(v) = w2.upgrade() { let _ = v.0.context.focus_out(); let _ = v.refresh_cursor_blink(); }
        });
        controller.controller().run_as_class_handler(crate::event_controller::ClassHandlerSlot::BeforeChainUp);
        let bindings = EventControllerKey::new(&self.widget()).map_err(source)?;
        bindings.controller().run_as_class_handler(crate::event_controller::ClassHandlerSlot::AfterChainUp);
        let weak = self.downgrade();
        bindings.connect_key_pressed(move |event| {
            let Some(v) = weak.upgrade() else { return false };
            let Some(res) = v.key_pressed(event.keyval, event.state) else { return false };
            res.and_then(|()| v.reset_cursor_blink()).is_ok()
        });
        *self.0.key_controller.borrow_mut() = Some(controller);
        crate::event_controller::EventController::with_class(&self.widget(), Rc::new(TextViewBlinkController(self.downgrade()))).map_err(source)?;
        Ok(())
    }

    fn key_pressed(&self, keyval: u32, state: u32) -> Option<Result<(), ToolkitError>> {
        use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_SHIFT};
        use EntryDeleteType as Del;
        use EntryMovementStep as Move;
        use TextViewAction as Act;
        let (control, extend) = (state & ACCEL_CONTROL != 0, state & ACCEL_SHIFT != 0);
        if state & ACCEL_ALT != 0 {
            let count = crate::accelerator::alt_word_direction(keyval, state)?;
            return Some(self.move_by_word(count, extend));
        }
        let plain = state & !TEXT_VIEW_POPUP_IGNORED_MODIFIERS;
        if plain & !ACCEL_SHIFT == ACCEL_CONTROL {
            let zoom = self.get_zoom();
            let next = match keyval {
                0x2b | 0x3d | 0xffab => Some(zoom + 10),
                0x2d | 0xffad => Some(zoom - 10),
                0x30 | 0xffb0 => Some(100),
                _ => None,
            };
            if let Some(next) = next {
                self.set_zoom(next);
                return Some(if self.get_editable() && self.widget().has_focus() { self.reveal_cursor() } else { Ok(()) });
            }
        }
        let dir = |back: u32| if keyval == back { -1 } else { 1 };
        Some(match keyval {
            0x61 | 0x41 if control => self.emit_action(Act::SelectAll, !extend),
            0x63 | 0x43 if control => self.emit_action(Act::CopyClipboard, false),
            0x78 | 0x58 if control => self.emit_action(Act::CutClipboard, false),
            0x76 | 0x56 if control => self.emit_action(Act::PasteClipboard, false),
            TEXT_VIEW_MENU_KEYVAL if plain == 0 => self.schedule_popup(TextViewPopupKind::Menu),
            TEXT_VIEW_F10_KEYVAL if plain == ACCEL_SHIFT => self.schedule_popup(TextViewPopupKind::Menu),
            TEXT_VIEW_F7_KEYVAL if plain == 0 => self.emit_action(Act::ToggleCursorVisible, false),
            TAB_KEYVAL if self.get_accepts_tab() && !control => self.insert_at_cursor("\t"),
            0xff0d | 0xff8d if !control => self.insert_at_cursor("\n"),
            0xff08 if control => self.delete_from_cursor(if extend { Del::ParagraphEnds } else { Del::WordEnds }, -1),
            0xff08 => self.emit_action(Act::Backspace, false),
            0xffff if extend && !control => self.emit_action(Act::CutClipboard, false),
            0xffff => self.delete_from_cursor(if control && extend { Del::ParagraphEnds } else if control { Del::WordEnds } else { Del::Characters }, 1),
            0xff63 if control => self.emit_action(Act::CopyClipboard, false),
            0xff63 if extend => self.emit_action(Act::PasteClipboard, false),
            0xff63 => self.emit_action(Act::ToggleOverwrite, false),
            0xff51 | 0xff53 => self.move_cursor(if control { Move::Words } else { Move::LogicalPositions }, dir(0xff51), extend),
            0xff52 | 0xff54 => self.move_cursor(if control { Move::Paragraphs } else { Move::DisplayLines }, dir(0xff52), extend),
            0xff50 | 0xff57 => self.move_cursor(if control { Move::BufferEnds } else { Move::DisplayLineEnds }, dir(0xff50), extend),
            0xff55 | 0xff56 => self.move_cursor(if control { Move::HorizontalPages } else { Move::Pages }, dir(0xff55), extend),
            _ => return None,
        })
    }

    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub fn downgrade(&self) -> WeakTextView { crate::handle::RcHandle::downgrade(self) }
    pub fn input_context(&self) -> ImContext { self.0.context.clone() }

    pub fn get_buffer(&self) -> TextBuffer {
        if let Some(buffer) = self.bound_buffer() { return buffer; }
        let buffer = self.0.class.clone().create_buffer(self).unwrap_or_else(|_| TextBuffer::new());
        let _ = self.set_buffer(Some(buffer));
        self.bound_buffer().unwrap_or_default()
    }

    fn selection_clipboard(&self) -> Option<Clipboard> {
        self.0.selection_clipboard.borrow().as_ref().map(|b| b.clipboard.clone())
    }

    pub fn set_selection_clipboard(&self, clipboard: Option<Clipboard>) -> Result<(), ToolkitError> {
        let unchanged = match (&self.selection_clipboard(), &clipboard) {
            (None, None) => true,
            (Some(a), Some(b)) => a.shares_identity(b),
            _ => false,
        };
        self.0.realized_primary.set(false);
        if !unchanged { self.bind_selection_clipboard(clipboard); }
        Ok(())
    }

    fn bind_realized_primary(&self) {
        if self.selection_clipboard().is_none() {
            if let Some(cb) = self.widget_clipboard(TEXT_VIEW_PRIMARY_SELECTION) {
                self.bind_selection_clipboard(Some(cb));
                self.0.realized_primary.set(true);
            }
        }
    }

    fn bind_selection_clipboard(&self, clipboard: Option<Clipboard>) {
        drop(self.0.selection_clipboard.take());
        if let Some(clipboard) = clipboard {
            let buffer = self.bound_buffer();
            if let Some(b) = &buffer { b.add_selection_clipboard(&clipboard); }
            *self.0.selection_clipboard.borrow_mut() = Some(TextViewSelectionClipboard { buffer, clipboard });
        }
    }

    pub fn get_hadjustment(&self) -> Adjustment { self.first_validate(); self.adjustment(WidgetLayoutAxis::Horizontal) }
    pub fn get_vadjustment(&self) -> Adjustment { self.first_validate(); self.adjustment(WidgetLayoutAxis::Vertical) }
    pub fn set_hadjustment(&self, adj: Option<Adjustment>) -> Result<(), ToolkitError> { self.set_adjustment(WidgetLayoutAxis::Horizontal, adj) }
    pub fn set_vadjustment(&self, adj: Option<Adjustment>) -> Result<(), ToolkitError> { self.set_adjustment(WidgetLayoutAxis::Vertical, adj) }
    pub fn get_hscroll_policy(&self) -> ViewportScrollPolicy { self.0.scroll_policies.get(WidgetLayoutAxis::Horizontal) }
    pub fn get_vscroll_policy(&self) -> ViewportScrollPolicy { self.0.scroll_policies.get(WidgetLayoutAxis::Vertical) }
    pub fn set_hscroll_policy(&self, p: ViewportScrollPolicy) -> Result<(), ToolkitError> { Ok(self.0.scroll_policies.set(&self.widget(), WidgetLayoutAxis::Horizontal, p)?) }
    pub fn set_vscroll_policy(&self, p: ViewportScrollPolicy) -> Result<(), ToolkitError> { Ok(self.0.scroll_policies.set(&self.widget(), WidgetLayoutAxis::Vertical, p)?) }

    fn first_validate(&self) {
        if self.0.first_validated.replace(true) { return; }
        let width = f64::from(self.0.text_window_size.get().0);
        let _ = match self.styled_layout(width) {
            Ok(layout) => self.update_adjustments(&layout),
            Err(_) => self.set_adjustment_values(WidgetLayoutAxis::Horizontal)
                .and_then(|()| self.set_adjustment_values(WidgetLayoutAxis::Vertical)),
        };
    }

    fn adjustment(&self, axis: WidgetLayoutAxis) -> Adjustment {
        self.0.scroll_axes.borrow()[axis_slot(axis)].as_ref().map(|b| b.adjustment.clone()).expect("axis bound")
    }

    fn set_adjustment(&self, axis: WidgetLayoutAxis, adj: Option<Adjustment>) -> Result<(), ToolkitError> {
        if adj.as_ref().is_some_and(|n| n.same_owner(&self.adjustment(axis))) { return Ok(()); }
        self.bind_adjustment(axis, adj)?;
        self.set_adjustment_values(axis)?;
        self.notify(if axis == WidgetLayoutAxis::Horizontal { "hadjustment" } else { "vadjustment" });
        Ok(())
    }

    fn bind_adjustment(&self, axis: WidgetLayoutAxis, adj: Option<Adjustment>) -> Result<(), ToolkitError> {
        let adjustment = match adj {
            Some(a) => a,
            None => Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).map_err(source)?,
        };
        let weak = self.downgrade();
        let handler = adjustment.connect_value_changed(move |_| {
            if let Some(v) = weak.upgrade() { let _ = v.scroll_value_changed(axis); }
        });
        drop(self.0.scroll_axes.borrow_mut()[axis_slot(axis)].replace(TextViewScrollAxis { adjustment, handler }));
        Ok(())
    }

    fn scroll_value_changed(&self, axis: WidgetLayoutAxis) -> Result<(), ToolkitError> {
        if !self.0.children.borrow().is_empty() { self.allocate_children()?; }
        if let Ok(layout) = self.layout_snapshot() { self.update_im_cursor_location(&layout)?; }
        if axis == WidgetLayoutAxis::Horizontal { return self.queue_rows_draw(); }
        self.invalidate_text(true)
    }

    fn queue_text_draw(&self) -> Result<(), ToolkitError> { self.invalidate_text(false) }

    fn invalidate_text(&self, scroll: bool) -> Result<(), ToolkitError> {
        if self.0.viewport_only.get() && self.0.children.borrow().is_empty() {
            if let Some(bin) = self.get_window(TextViewWindowType::Text) {
                if bin.invalidate_backing(scroll).map_err(source)? {
                    return Ok(self.widget().request_widget_phase(crate::frame_pacing::GdkFramePhase::Paint)?);
                }
            }
        }
        self.0.display.queue_draw()?;
        self.widget().queue_draw()?;
        Ok(())
    }

    fn update_adjustments(&self, layout: &TextViewStyledLayout) -> Result<(), ToolkitError> {
        let m = self.0.state.borrow().margins;
        self.0.content_size.set([layout.width + TEXT_VIEW_SPACE_FOR_CURSOR, layout.height + f64::from(m[0]) + f64::from(m[1])]);
        self.set_adjustment_values(WidgetLayoutAxis::Horizontal)?;
        self.set_adjustment_values(WidgetLayoutAxis::Vertical)
    }

    fn set_adjustment_values(&self, axis: WidgetLayoutAxis) -> Result<(), ToolkitError> {
        let text = self.window_area(TextViewWindowType::Text)?;
        let screen = f64::from(if axis == WidgetLayoutAxis::Horizontal { text.width } else { text.height });
        let content = self.0.content_size.get()[axis_slot(axis)];
        let adj = self.adjustment(axis);
        let old = adj.snapshot();
        let new = crate::adjustment::AdjustmentSnapshot {
            lower: 0.0,
            upper: screen.max(content),
            step_increment: screen * crate::viewport::VIEWPORT_STEP_FRACTION,
            page_increment: screen * crate::viewport::VIEWPORT_PAGE_FRACTION,
            page_size: screen,
            ..old
        };
        if new == old && old.value == old.clamped_value(old.value) { return Ok(()); }
        adj.configure(new.value, new.lower, new.upper, new.step_increment, new.page_increment, new.page_size).map_err(source)
    }

    fn notify(&self, name: &'static str) { self.widget().notify_property(name); }
    fn ensure_live(&self) -> Result<(), ToolkitError> { Ok(self.widget().ensure_live()?) }

    fn run_live<T>(&self, signal: &ActionSignal<T>, value: &T, default: impl FnOnce() -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        signal.run(value, || { self.ensure_live()?; default() })
    }

    pub fn set_viewport_only(&self, enabled: bool) {
        self.0.viewport_only.set(enabled);
        self.invalidate_layout();
    }

    fn invalidate_layout(&self) {
        self.0.layout_epoch.set(self.0.layout_epoch.get() + 1);
        self.0.dirty_offset.set(Some(0));
        *self.0.paragraph_cache.borrow_mut() = ParagraphCache::default();
        self.0.derived_services.take();
        self.0.last_frame.take();
        self.0.gpu_frame.take();
        drop(self.0.styled_layout.take());
    }

    pub fn set_buffer(&self, buffer: Option<TextBuffer>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let same = match (self.bound_buffer(), &buffer) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_buffer(b),
            _ => false,
        };
        if same { return Ok(()); }
        let anchored: Vec<_> = self.0.children.borrow().iter().filter(|c| c.is_anchored()).cloned().collect();
        for child in anchored {
            child.state.destroy();
            self.remove_child_by_owner(child.owner)?;
        }
        self.cancel_pending_scroll();
        let binding = buffer.map(|buffer| {
            let weak = self.downgrade();
            let handler = buffer.connect_committed(move |c| { if let Some(v) = weak.upgrade() { let _ = v.buffer_committed(c); } });
            BufferBinding { buffer, handler }
        });
        let retired = std::mem::replace(&mut self.0.state.borrow_mut().buffer, binding);
        self.cancel_clipboard_requests();
        self.cancel_popup_request();
        drop(retired);
        if let Some(cb) = self.selection_clipboard() { self.bind_selection_clipboard(Some(cb)); }
        self.synchronize()?;
        self.notify("buffer");
        Ok(())
    }

    fn bound_buffer(&self) -> Option<TextBuffer> { self.0.state.borrow().buffer.as_ref().map(|b| b.buffer.clone()) }
    fn cancel_pending_scroll(&self) { if let Some(p) = self.0.pending_scroll.take() { p.release(); } }

    fn buffer_committed(&self, change: &crate::text_buffer::TextBufferChange) -> Result<(), ToolkitError> {
        use crate::text_buffer::TextBufferChangeKind as Kind;
        if !self.0.viewport_only.get() || !self.0.children.borrow().is_empty() { return self.synchronize(); }
        let sel_mark = |m: &crate::text_buffer::TextMarkSnapshot| {
            m.handle == change.after.insert_mark() || m.handle == change.after.selection_bound_mark()
        };
        let selection_changed = match &change.kind {
            Kind::ModifiedChanged => return Ok(()),
            Kind::MarkCreated(m) | Kind::MarkDeleted(m) if !m.visible && !sel_mark(m) => return Ok(()),
            Kind::SelectionChanged => true,
            Kind::MarkMoved { after, .. } if sel_mark(after) => true,
            Kind::MarkMoved { before, after } if !before.visible && !after.visible => return Ok(()),
            Kind::MarkCreated(_) | Kind::MarkDeleted(_) | Kind::MarkMoved { .. } | Kind::MarkVisibilityChanged(_) => false,
            Kind::TextEdited { range, .. } => {
                let cur = self.0.dirty_offset.get();
                self.0.dirty_offset.set(Some(cur.map_or(range.start, |o| o.min(range.start))));
                self.0.layout_epoch.set(self.0.layout_epoch.get() + 1);
                false
            }
            Kind::TagsChanged => {
                if let Some(off) = change.before.first_tag_diff(&change.after) {
                    let cur = self.0.dirty_offset.get();
                    self.0.dirty_offset.set(Some(cur.map_or(off, |o| o.min(off))));
                }
                self.0.layout_epoch.set(self.0.layout_epoch.get() + 1);
                false
            }
            _ => {
                self.0.dirty_offset.set(Some(0));
                self.0.layout_epoch.set(self.0.layout_epoch.get() + 1);
                false
            }
        };
        if selection_changed && self.0.last_frame.borrow().is_none() {
            self.queue_selection_draw(change.before.selection_bounds(), change.after.selection_bounds())?;
        } else {
            self.queue_rows_draw()?;
        }
        self.refresh_cursor_blink()
    }

    fn synchronize(&self) -> Result<(), ToolkitError> {
        self.prune_anchor_children()?;
        self.invalidate_layout();
        self.widget().queue_resize()?;
        self.widget().queue_draw()?;
        self.0.display.queue_resize()?;
        self.0.display.queue_draw()?;
        self.refresh_cursor_blink()
    }

    pub fn set_property(&self, name: &'static str, value: TextViewPropertyValue) -> Result<(), ToolkitError> {
        self.assign_property(name, value, true)
    }

    fn assign_property(&self, name: &'static str, value: TextViewPropertyValue, ranged: bool) -> Result<(), ToolkitError> {
        use TextViewPropertyValue as V;
        let pixels = |v: i32| if v >= 0 || !ranged { Ok(v) } else { Err(invalid()) };
        self.ensure_live()?;
        let changed = match (name, value) {
            ("buffer", V::Buffer(b)) => { let _f = self.widget().freeze_notify(); let r = self.set_buffer(b); self.notify("buffer"); return r; }
            ("hadjustment", V::Adjustment(v)) => return self.set_hadjustment(v),
            ("vadjustment", V::Adjustment(v)) => return self.set_vadjustment(v),
            ("hscroll-policy", V::ScrollPolicy(v)) => return self.set_hscroll_policy(v),
            ("vscroll-policy", V::ScrollPolicy(v)) => return self.set_vscroll_policy(v),
            ("tabs", V::Tabs(v)) => return self.set_tabs(v),
            ("cursor-visible", V::Bool(v)) => return self.set_cursor_visible(v),
            ("populate-all", V::Bool(v)) => return self.set_populate_all(v),
            ("im-module", V::ImModule(m)) => return self.set_im_module(m.as_deref()),
            ("input-purpose", V::Purpose(v)) => {
                if self.get_input_purpose() != v { self.0.context.set_property(ImProperty::InputPurpose(v)); self.notify(name); }
                return Ok(());
            }
            ("input-hints", V::Hints(v)) => {
                if self.get_input_hints() != v { self.0.context.set_property(ImProperty::InputHints(v)); self.notify(name); }
                return Ok(());
            }
            ("editable", V::Bool(v)) => {
                if self.get_editable() == v { return Ok(()); }
                if !v { self.reset_im_context()?; }
                self.0.state.borrow_mut().attributes.editable = v;
                true
            }
            (name, value) => {
                let mut s = self.0.state.borrow_mut();
                let s = &mut *s;
                let a = &mut s.attributes;
                match (name, value) {
                    ("accepts-tab", V::Bool(v)) => replace_if_changed(&mut s.accepts_tab, v),
                    ("overwrite", V::Bool(v)) => replace_if_changed(&mut s.overwrite, v),
                    ("zoom", V::Number(v)) => {
                        if !(25..=400).contains(&v) { return Err(invalid()); }
                        replace_if_changed(&mut a.font_scale, f64::from(v) / 100.0)
                    }
                    ("monospace", V::Bool(v)) => replace_if_changed(&mut s.monospace, v),
                    ("wrap-mode", V::Wrap(v)) => replace_if_changed(&mut a.wrap_mode, v),
                    ("justification", V::Justification(v)) => replace_if_changed(&mut a.justification, v),
                    ("indent", V::Number(v)) => replace_if_changed(&mut a.indent, v),
                    ("pixels-above-lines", V::Number(v)) => replace_if_changed(&mut a.pixels_above_lines, pixels(v)?),
                    ("pixels-below-lines", V::Number(v)) => replace_if_changed(&mut a.pixels_below_lines, pixels(v)?),
                    ("pixels-inside-wrap", V::Number(v)) => replace_if_changed(&mut a.pixels_inside_wrap, pixels(v)?),
                    ("top-margin", V::Number(v)) => replace_if_changed(&mut s.margins[0], pixels(v)?),
                    ("bottom-margin", V::Number(v)) => replace_if_changed(&mut s.margins[1], pixels(v)?),
                    ("left-margin", V::Number(v)) => replace_if_changed(&mut a.left_margin, pixels(v)?),
                    ("right-margin", V::Number(v)) => replace_if_changed(&mut a.right_margin, pixels(v)?),
                    _ => return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidProperty, "text view: invalid property")),
                }
            }
        };
        if changed { self.synchronize()?; self.notify(name); }
        Ok(())
    }

    pub fn get_indent(&self) -> i32 { self.0.state.borrow().attributes.indent }
    pub fn set_indent(&self, v: i32) { let _ = self.set_property("indent", TextViewPropertyValue::Number(v)); }
    pub fn get_accepts_tab(&self) -> bool { self.0.state.borrow().accepts_tab }
    pub fn set_accepts_tab(&self, v: bool) -> Result<(), ToolkitError> { self.set_property("accepts-tab", TextViewPropertyValue::Bool(v)) }
    pub fn get_cursor_visible(&self) -> bool { self.0.state.borrow().cursor_visible }
    pub fn get_editable(&self) -> bool { self.0.state.borrow().attributes.editable }
    pub fn set_editable(&self, v: bool) -> Result<(), ToolkitError> { self.set_property("editable", TextViewPropertyValue::Bool(v)) }
    pub fn get_overwrite(&self) -> bool { self.0.state.borrow().overwrite }
    pub fn set_overwrite(&self, v: bool) -> Result<(), ToolkitError> { self.set_property("overwrite", TextViewPropertyValue::Bool(v)) }
    pub fn get_zoom(&self) -> i32 { (self.0.state.borrow().attributes.font_scale * 100.0).round() as i32 }
    pub fn set_zoom(&self, percent: i32) { let _ = self.set_property("zoom", TextViewPropertyValue::Number(percent.clamp(25, 400))); }
    pub fn get_monospace(&self) -> bool { self.0.state.borrow().monospace }
    pub fn set_monospace(&self, v: bool) -> Result<(), ToolkitError> { self.set_property("monospace", TextViewPropertyValue::Bool(v)) }
    pub fn get_wrap_mode(&self) -> TextAttributeWrap { self.0.state.borrow().attributes.wrap_mode }
    /// Switch between word wrapping with character fallback (the default),
    /// word-only, character-only and unwrapped layout without changing the buffer.
    pub fn set_wrap_mode(&self, v: TextAttributeWrap) -> Result<(), ToolkitError> { self.set_property("wrap-mode", TextViewPropertyValue::Wrap(v)) }
    pub fn set_justification(&self, v: TextJustification) -> Result<(), ToolkitError> { self.set_property("justification", TextViewPropertyValue::Justification(v)) }
    pub fn get_tabs(&self) -> Option<TextTabArray> { self.0.state.borrow().attributes.tabs.clone() }
    pub fn get_im_module(&self) -> Option<String> { self.0.state.borrow().im_module.clone() }
    pub fn get_populate_all(&self) -> bool { self.0.state.borrow().populate_all }

    pub fn set_cursor_visible(&self, value: bool) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if !replace_if_changed(&mut self.0.state.borrow_mut().cursor_visible, value) { return Ok(()); }
        let presented = if !self.widget().is_destroyed() && self.widget().has_focus() {
            self.refresh_cursor_blink().and_then(|()| self.widget().queue_draw().map_err(Into::into))
        } else { Ok(()) };
        self.notify("cursor-visible");
        presented
    }

    pub fn toggle_cursor_visible(&self) -> Result<(), ToolkitError> {
        let req = TextViewActionRequest { view: self.clone(), select: false };
        self.run_live(&self.0.actions[&TextViewAction::ToggleCursorVisible], &req, || {
            self.set_cursor_visible(!self.get_cursor_visible())
        })
    }

    pub fn set_tabs(&self, value: Option<TextTabArray>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        self.0.state.borrow_mut().attributes.tabs = value;
        let synced = self.synchronize();
        self.notify("tabs");
        synced
    }

    pub fn get_input_purpose(&self) -> EntryInputPurpose {
        match self.0.context.property("input-purpose").ok() { Some(ImProperty::InputPurpose(v)) => v, _ => EntryInputPurpose::default() }
    }
    pub fn get_input_hints(&self) -> EntryInputHints {
        match self.0.context.property("input-hints").ok() { Some(ImProperty::InputHints(v)) => v, _ => EntryInputHints::default() }
    }
    pub fn set_input_purpose(&self, v: EntryInputPurpose) -> Result<(), ToolkitError> { self.set_property("input-purpose", TextViewPropertyValue::Purpose(v)) }
    pub fn set_input_hints(&self, v: EntryInputHints) -> Result<(), ToolkitError> { self.set_property("input-hints", TextViewPropertyValue::Hints(v)) }

    pub fn set_im_module(&self, module: Option<&str>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if module.is_some_and(|m| m.contains('\0')) { return Err(invalid()); }
        self.0.state.borrow_mut().im_module = module.map(str::to_owned);
        let delegated = match self.0.context.as_multicontext() {
            Some(ctx) => ctx.set_context_id(module).map_err(source),
            None => Ok(()),
        };
        self.notify("im-module");
        delegated
    }

    pub fn im_context_filter_keypress(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        self.0.context.filter_keypress(event).map_err(source)
    }
    pub fn reset_im_context(&self) -> Result<(), ToolkitError> { self.0.context.reset().map_err(source) }

    pub fn insert_at_cursor(&self, text: &str) -> Result<(), ToolkitError> {
        if text.contains('\0') { return Err(invalid()); }
        let owned = text.to_owned();
        let class = self.0.class.clone();
        self.run_live(&self.0.insert, &owned, || class.insert_at_cursor(self, &owned))
    }

    pub(crate) fn insert_at_cursor_default(&self, text: &str) -> Result<(), ToolkitError> {
        if text.contains('\0') { return Err(invalid()); }
        if !self.get_buffer().insert_interactive_at_cursor(text, self.get_editable()).map_err(source)? {
            self.error_bell()?;
        }
        Ok(())
    }

    pub fn commit_text(&self, text: &str) -> Result<(), ToolkitError> {
        if text.contains('\0') { return Err(invalid()); }
        let buffer = self.get_buffer();
        buffer.begin_user_action();
        let committed = (|| -> Result<(), ToolkitError> {
            let editable = self.get_editable();
            let had_sel = buffer.delete_selection(true, editable).map_err(source)?;
            if self.get_overwrite() && !had_sel && text != "\n" {
                let img = buffer.snapshot();
                let cursor = img.iter_at_mark(img.insert_mark()).map_err(source)?;
                if !cursor.ends_line(&img).map_err(source)? {
                    let (end, _) = img.move_iter(cursor, crate::text_buffer::TextIterMoveKind::ForwardCursorPositions, 1).map_err(source)?;
                    buffer.delete_interactive(cursor, end, editable).map_err(source)?;
                }
            }
            buffer.insert_interactive_at_cursor(text, editable).map_err(source)?;
            Ok(())
        })();
        buffer.end_user_action().ok();
        committed?;
        self.reveal_cursor()?;
        self.reset_cursor_blink()
    }

    pub(crate) fn backspace_default(&self) -> Result<(), ToolkitError> {
        self.reset_im_context()?;
        let (buffer, editable) = (self.get_buffer(), self.get_editable());
        if buffer.delete_selection(true, editable).map_err(source)? { return Ok(()); }
        let insert = buffer.iter_at_mark(buffer.insert_mark()).map_err(source)?;
        if buffer.backspace(insert, true, editable).map_err(source)? {
            self.0.virtual_cursor.set(None);
            self.reveal_cursor()
        } else {
            self.error_bell()
        }
    }

    fn error_bell(&self) -> Result<(), ToolkitError> { self.widget().request_error_bell().map_err(source)?; Ok(()) }

    pub(crate) fn set_anchor_default(&self) -> Result<(), ToolkitError> {
        let buffer = self.get_buffer();
        let insert = buffer.iter_at_mark(buffer.insert_mark()).map_err(source)?;
        buffer.create_mark(Some("anchor"), insert, TextMarkGravity::Left).map_err(source)?;
        Ok(())
    }

    pub fn emit_action(&self, action: TextViewAction, select: bool) -> Result<(), ToolkitError> {
        if action == TextViewAction::ToggleCursorVisible { return self.toggle_cursor_visible(); }
        let req = TextViewActionRequest { view: self.clone(), select };
        self.run_live(&self.0.actions[&action], &req, || self.action_default(action, select))
    }

    fn action_default(&self, action: TextViewAction, select: bool) -> Result<(), ToolkitError> {
        let class = self.0.class.clone();
        match action {
            TextViewAction::Backspace => class.backspace(self),
            TextViewAction::CopyClipboard => class.copy_clipboard(self),
            TextViewAction::CutClipboard => class.cut_clipboard(self),
            TextViewAction::PasteClipboard => class.paste_clipboard(self),
            TextViewAction::InsertEmoji => class.insert_emoji(self),
            TextViewAction::PopulatePopup => self.schedule_popup(TextViewPopupKind::Menu),
            TextViewAction::SetAnchor => class.set_anchor(self),
            TextViewAction::ToggleOverwrite => class.toggle_overwrite(self),
            TextViewAction::SelectAll => {
                let buffer = self.get_buffer();
                let img = buffer.snapshot();
                if select {
                    buffer.select_range(img.iter_at_offset(0).map_err(source)?, img.iter_at_offset(-1).map_err(source)?)
                } else {
                    buffer.place_cursor(img.iter_at_mark(img.insert_mark()).map_err(source)?)
                }.map_err(source)
            }
            TextViewAction::ToggleCursorVisible => self.set_cursor_visible(!self.get_cursor_visible()),
        }
    }

    fn publish_surrounding(&self) -> Result<(), ToolkitError> {
        let img = self.get_buffer().snapshot();
        let cursor = img.iter_at_mark(img.insert_mark()).map_err(source)?;
        let first = img.iter_at_line(cursor.get_line(&img).map_err(source)?);
        let last = if first.ends_line(&img).map_err(source)? { first } else { img.forward_to_line_end(first).map_err(source)? };
        let text = img.text_between(first, last).map_err(source)?;
        let cursor_bytes = i32::try_from(img.text_between(first, cursor).map_err(source)?.len()).map_err(|_| invalid())?;
        self.0.context.set_surrounding(&text, -1, cursor_bytes).map_err(source)
    }

    fn delete_surrounding(&self, relative: i32, count: i32) -> Result<bool, ToolkitError> {
        if count < 0 { return Ok(false); }
        let buffer = self.get_buffer();
        let img = buffer.snapshot();
        let first = img.iter_at_mark(img.insert_mark()).map_err(source)?.get_offset(&img).map_err(source)? as i64 + i64::from(relative);
        let last = first + i64::from(count);
        if first < 0 || last > img.character_count() as i64 { return Ok(false); }
        buffer.delete_interactive(img.iter_at_offset(first).map_err(source)?, img.iter_at_offset(last).map_err(source)?, self.get_editable()).map_err(source)?;
        Ok(true)
    }

    pub fn take_error(&self) -> Option<ToolkitError> {
        self.0.blink.borrow().as_ref().and_then(|b| b.take_error()).map(source)
    }

    pub fn shape_paragraph(&self, provider: &dyn TextAttributeFontProvider, options: ShapedTextLayoutOptions, script: [u8; 4], dpi: f64) -> Result<ShapedTextLayout, ToolkitError> {
        let img = self.get_buffer().snapshot();
        let text = img.visible_text_between(img.iter_at_offset(0).map_err(source)?, img.iter_at_offset(-1).map_err(source)?).map_err(source)?;
        self.base_attributes().shape_paragraph(&text, provider, options, script, dpi).map_err(source)
    }

    fn base_attributes(&self) -> TextAttributesValues {
        let mut attrs = self.0.state.borrow().attributes.clone();
        if self.get_monospace() {
            attrs.font.get_or_insert_with(TextFontDescription::default).family = Some("monospace".to_owned());
        }
        attrs
    }

    pub(crate) fn move_viewport_default(&self, step: TextViewScrollStep, count: i32) -> Result<(), ToolkitError> {
        use TextViewScrollStep as S;
        let adj = match step {
            S::HorizontalSteps | S::HorizontalPages | S::HorizontalEnds => self.get_hadjustment(),
            _ => self.get_vadjustment(),
        };
        let inc = match step {
            S::Steps | S::HorizontalSteps => adj.get_step_increment(),
            S::Pages | S::HorizontalPages => adj.get_page_increment(),
            S::Ends | S::HorizontalEnds => adj.get_upper() - adj.get_lower(),
        };
        let req = adj.get_value() + f64::from(count) * inc;
        if !req.is_finite() { return Err(invalid()); }
        adj.animate_to_value(req).map_err(source)
    }

    pub fn connect_insert_at_cursor(&self, cb: impl Fn(&String) + 'static) -> HandlerId { self.0.insert.connect(false, cb) }
    pub fn connect_insert_at_cursor_after(&self, cb: impl Fn(&String) + 'static) -> HandlerId { self.0.insert.connect(true, cb) }
    pub fn connect_action(&self, action: TextViewAction, cb: impl Fn(&TextViewActionRequest) + 'static) -> HandlerId { self.0.actions[&action].connect(false, cb) }
    pub fn connect_action_after(&self, action: TextViewAction, cb: impl Fn(&TextViewActionRequest) + 'static) -> HandlerId { self.0.actions[&action].connect(true, cb) }
    pub fn stop_action_emission(&self, action: TextViewAction) -> bool { self.0.actions[&action].stop() }
    pub fn connect_preedit_changed(&self, cb: impl Fn(&String) + 'static) -> HandlerId { self.0.preedit_changed.connect(cb) }
    pub fn connect_property_notify(&self, cb: impl Fn(&'static str) + 'static) -> HandlerId {
        self.widget().connect_notify_details(TEXT_VIEW_NOTIFY_DETAILS, move |e| cb(e.name))
    }

    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.insert.disconnect(h) || self.0.move_viewport.disconnect(h) || self.0.move_cursor.disconnect(h)
            || self.0.delete_cursor.disconnect(h) || self.0.extend_selection.disconnect(h)
            || self.0.clipboard_completed.disconnect(h) || self.0.preedit_changed.disconnect(h)
            || self.0.populate_popup.disconnect(h) || self.widget().disconnect_notify(h)
            || self.0.actions.values().any(|s| s.disconnect(h))
    }

    pub fn add_child_at_anchor(&self, child: OwnedWidget, anchor: &TextChildAnchor) -> Result<(), ToolkitError> {
        self.get_buffer().iter_at_child_anchor(anchor).map_err(source)?;
        self.admit_child(child, TextViewChildPosition::Anchor(anchor.clone()))
    }

    pub fn add_child_in_window(&self, child: OwnedWidget, window: TextViewWindowType, x: i32, y: i32) -> Result<(), ToolkitError> {
        if window == TextViewWindowType::Private { return Err(invalid()); }
        self.admit_child(child, TextViewChildPosition::Window { window, x, y })
    }

    fn admit_child(&self, body: OwnedWidget, position: TextViewChildPosition) -> Result<(), ToolkitError> {
        let state = body.widget_state();
        let transition = state.prepare_parent_transition(Some(&self.widget()))?;
        let owner = OwnerId::new();
        state.claim_container_parent(owner, &self.widget())?;
        if let TextViewChildPosition::Anchor(anchor) = &position { anchor.register_widget(owner, &body); }
        let held = match &position {
            TextViewChildPosition::Anchor(_) => TextViewWindowType::Text,
            TextViewChildPosition::Window { window, .. } => *window,
        };
        if self.widget().get_realized() && !state.get_realized() {
            state.set_parent_window(self.get_window(held).filter(|_| held != TextViewWindowType::Widget)).map_err(source)?;
        }
        let child = Rc::new(TextViewChild { body, state: state.clone(), owner, position: RefCell::new(position), handler: Cell::new(None) });
        let weak = self.downgrade();
        child.handler.set(Some(state.connect_changed(move |change| {
            let Some(v) = weak.upgrade() else { return };
            match change {
                WidgetChange::Destroyed => { let _ = v.remove_child_by_owner(owner); }
                WidgetChange::Visible(_) | WidgetChange::Layout(_) => { v.invalidate_layout(); let _ = v.widget().queue_resize(); }
                _ => {}
            }
        })?));
        self.0.children.borrow_mut().push(child);
        self.invalidate_layout();
        transition.publish_now().map_err(source)?;
        self.widget().queue_resize()?;
        self.widget().queue_draw()?;
        Ok(())
    }

    fn child_for(&self, widget: &WidgetState) -> Option<Rc<TextViewChild>> {
        self.0.children.borrow().iter().find(|c| c.state.shares_state_with(widget)).cloned()
    }

    pub fn move_child(&self, widget: &WidgetState, x: i32, y: i32) -> Result<(), ToolkitError> {
        let child = self.child_for(widget).ok_or_else(invalid)?;
        {
            let mut pos = child.position.borrow_mut();
            let TextViewChildPosition::Window { x: ox, y: oy, .. } = &mut *pos else { return Err(invalid()) };
            if (*ox, *oy) == (x, y) { return Ok(()); }
            (*ox, *oy) = (x, y);
        }
        if child.state.is_visible() && self.widget().is_visible() { child.state.queue_resize()?; }
        Ok(())
    }

    pub fn remove_child(&self, widget: &WidgetState) -> Result<Option<OwnedWidget>, ToolkitError> {
        match self.child_for(widget) { Some(c) => self.remove_child_by_owner(c.owner), None => Ok(None) }
    }

    fn remove_child_by_owner(&self, owner: OwnerId) -> Result<Option<OwnedWidget>, ToolkitError> {
        let Some(child) = self.0.children.borrow().iter().find(|c| c.owner == owner).cloned() else { return Ok(None) };
        let transition = (!child.state.is_destroyed()).then(|| child.state.prepare_parent_transition(None)).transpose()?;
        self.0.children.borrow_mut().retain(|c| !Rc::ptr_eq(c, &child));
        child.detach();
        self.invalidate_layout();
        if let Some(t) = transition { t.publish_now().map_err(source)?; }
        self.widget().queue_resize()?;
        self.widget().queue_draw()?;
        Ok(Some(child.body.clone()))
    }

    fn retire_all_children(&self) {
        for child in std::mem::take(&mut *self.0.children.borrow_mut()) {
            child.detach();
            child.state.destroy();
        }
    }

    fn prune_anchor_children(&self) -> Result<(), ToolkitError> {
        let Some(buffer) = self.bound_buffer() else { return Ok(()) };
        let owners: Vec<_> = self.0.children.borrow().iter().filter_map(|c| match &*c.position.borrow() {
            TextViewChildPosition::Anchor(a) if buffer.iter_at_child_anchor(a).is_err() => Some(c.owner),
            _ => None,
        }).collect();
        for owner in owners {
            if let Some(body) = self.remove_child_by_owner(owner)? { body.widget_state().destroy(); }
        }
        Ok(())
    }

    fn measure_anchor(&self, anchor: &TextChildAnchor) -> Result<TextViewEmbeddedMeasure, ToolkitError> {
        let child = self.0.children.borrow().iter().find(|c| c.has_anchor(anchor)).cloned();
        match child {
            Some(c) => self.measure_child(&c),
            None => Ok(TextViewEmbeddedMeasure { child: None, pixels: None, width: 0.0, height: 0.0, baseline: 0.0 }),
        }
    }

    fn measure_child(&self, child: &TextViewChild) -> Result<TextViewEmbeddedMeasure, ToolkitError> {
        let mut m = TextViewEmbeddedMeasure { child: Some(child.owner), pixels: None, width: 0.0, height: 0.0, baseline: 0.0 };
        if child.state.is_visible() {
            let w = child.state.preferred_axis(WidgetLayoutAxis::Horizontal, -1).map_err(source)?;
            let (h, b) = child.state.preferred_height_and_baseline_for_width(w.natural).map_err(source)?;
            if w.natural < 0 || h.natural < 0 { return Err(invalid()); }
            m.width = f64::from(w.natural);
            m.height = f64::from(h.natural);
            m.baseline = f64::from(if b.natural < 0 { h.natural } else { b.natural.min(h.natural) });
        }
        Ok(m)
    }

    fn allocate_children(&self) -> Result<(), ToolkitError> {
        self.prune_anchor_children()?;
        let children = self.0.children.borrow().clone();
        let (xoff, yoff) = self.scroll_origin();
        let layout = if children.iter().any(|c| c.is_anchored()) {
            Some(self.styled_layout(f64::from(self.0.display.allocation().width))?)
        } else { None };
        for child in children.iter().rev() {
            let (measure, x, y) = match child.position.borrow().clone() {
                TextViewChildPosition::Anchor(anchor) => {
                    let primary = children.iter().find(|o| o.has_anchor(&anchor)).map(|o| o.owner);
                    let Some(pl) = layout.as_ref().and_then(|l| l.embedded.iter().find(|p| p.measure.child == primary)) else {
                        child.state.set_child_visible(false)?;
                        continue;
                    };
                    let m = if primary == Some(child.owner) { pl.measure.clone() } else { self.measure_child(child)? };
                    (m, pl.x - f64::from(xoff), pl.y - f64::from(yoff))
                }
                TextViewChildPosition::Window { window, x, y } => {
                    let area = self.window_area(window)?;
                    if window != TextViewWindowType::Widget && (area.width <= 0 || area.height <= 0) {
                        child.state.set_child_visible(false)?;
                        continue;
                    }
                    let (sx, sy) = window.scrolls();
                    (self.measure_child(child)?, (i64::from(x) - if sx { i64::from(xoff) } else { 0 }) as f64, (i64::from(y) - if sy { i64::from(yoff) } else { 0 }) as f64)
                }
            };
            let rect = GdkRectangle { x: pixel(x)?, y: pixel(y)?, width: pixel(measure.width)?, height: pixel(measure.height)? };
            let shown = rect.width > 0 && rect.height > 0;
            child.state.set_child_visible(shown)?;
            if shown && child.state.is_visible() {
                child.state.size_allocate_with_baseline(rect, pixel(measure.baseline)?).map_err(source)?;
            }
        }
        Ok(())
    }

    fn draw_children(&self, draw: &crate::widget::WidgetDraw) -> Result<(), ToolkitError> {
        let target = draw.context.target_window()?;
        let alloc = self.widget().allocation();
        let mut items = vec![(self.0.display.clone(), TextViewWindowType::Text)];
        items.extend(self.0.children.borrow().iter().rev().map(|c| (c.state.clone(), c.window_type())));
        for (state, window) in items {
            if let Some(target) = &target {
                if !self.get_window(window).is_some_and(|n| n.shares_object_with(target)) { continue; }
            }
            let area = self.window_area(window)?;
            let (Ok(w), Ok(h)) = (u32::try_from(area.width), u32::try_from(area.height)) else { continue };
            let (x, y) = (i64::from(alloc.x) + i64::from(area.x), i64::from(alloc.y) + i64::from(area.y));
            let Some(clip) = draw.context.clip.intersection(crate::geometry::PixelRect::new(x, y, w, h).map_err(source)?) else { continue };
            let mut ctx = draw.context.clone();
            ctx.clip = clip;
            state.draw(&ctx.translated(x, y).map_err(source)?)?;
        }
        Ok(())
    }

    fn window_area(&self, window: TextViewWindowType) -> Result<GdkRectangle, ToolkitError> {
        let widget = self.widget().allocation();
        let b = self.0.state.borrow().borders;
        let mut text = GdkRectangle {
            x: b[BORDER_LEFT], y: b[BORDER_TOP],
            width: (widget.width - b[BORDER_LEFT] - b[BORDER_RIGHT]).max(1),
            height: (widget.height - b[BORDER_TOP] - b[BORDER_BOTTOM]).max(1),
        };
        if (widget.width, widget.height) == UNALLOCATED_SIZE {
            (text.width, text.height) = self.0.text_window_size.get();
        } else {
            self.0.text_window_size.set((text.width, text.height));
        }
        Ok(match window {
            TextViewWindowType::Private => return Err(invalid()),
            TextViewWindowType::Widget => GdkRectangle { x: 0, y: 0, ..widget },
            TextViewWindowType::Text => text,
            TextViewWindowType::Left => GdkRectangle { x: 0, width: b[BORDER_LEFT], ..text },
            TextViewWindowType::Right => GdkRectangle { x: text.x + text.width, width: b[BORDER_RIGHT], ..text },
            TextViewWindowType::Top => GdkRectangle { y: 0, height: b[BORDER_TOP], ..text },
            TextViewWindowType::Bottom => GdkRectangle { y: text.y + text.height, height: b[BORDER_BOTTOM], ..text },
        })
    }

    fn child_window_type(&self, child: &WidgetState) -> TextViewWindowType {
        if self.0.alignment.widget().shares_state_with(child) { return TextViewWindowType::Text; }
        self.0.children.borrow().iter().find(|c| c.state.shares_state_with(child)).map_or(TextViewWindowType::Widget, |c| c.window_type())
    }

    pub fn get_window(&self, window: TextViewWindowType) -> Option<GdkWindow> {
        match window {
            TextViewWindowType::Private => None,
            TextViewWindowType::Widget => self.widget().get_window().filter(|_| self.widget().get_realized()),
            kind => self.0.native.borrow().iter().find(|n| n.kind == kind).map(|n| n.bin.clone()),
        }
    }

    pub fn get_window_type(&self, window: &GdkWindow) -> TextViewWindowType {
        if self.get_window(TextViewWindowType::Widget).is_some_and(|own| own.shares_object_with(window)) {
            return TextViewWindowType::Widget;
        }
        window.get_qdata(TEXT_VIEW_WINDOW_QDATA).and_then(|d| d.downcast_ref::<TextViewWindowType>().copied()).unwrap_or(TextViewWindowType::Private)
    }

    fn sync_text_cursor(&self) -> Result<(), ToolkitError> {
        let Some(bin) = self.get_window(TextViewWindowType::Text) else { return Ok(()) };
        let cursor = self.widget().is_effectively_sensitive().then(|| {
            crate::gdk_desktop::GdkCursor::new_from_name(&bin.get_display(), TEXT_VIEW_TEXT_CURSOR, &crate::gdk_desktop::GdkCursorTheme::default()).ok()
        }).flatten();
        let target = bin.clone();
        crate::container::wait_window(&bin, async move { target.set_cursor(cursor.as_ref()).await })
    }

    fn set_im_client_window(&self, bin: Option<&GdkWindow>) {
        let client = bin.and_then(|b| crate::gdk_device::GdkDeviceWindow::new(&b.get_display(), u64::from(b.native_window().id())).ok());
        let _ = self.0.context.set_client_window(client.as_ref());
        if bin.is_some() { if let Ok(layout) = self.layout_snapshot() { let _ = self.update_im_cursor_location(&layout); } }
    }

    fn update_im_cursor_location(&self, layout: &TextViewStyledLayout) -> Result<(), ToolkitError> {
        if self.get_window(TextViewWindowType::Text).is_none() || self.0.im_cursor_updating.replace(true) { return Ok(()); }
        struct Guard<'a>(&'a Cell<bool>);
        impl Drop for Guard<'_> { fn drop(&mut self) { self.0.set(false); } }
        let _g = Guard(&self.0.im_cursor_updating);
        let img = layout.buffer.snapshot();
        let insert = img.iter_at_mark(img.insert_mark()).map_err(source)?;
        let [strong, _] = layout.cursor_locations(insert)?;
        let mut rect = pango_rectangle(strong)?;
        let (x, y) = self.scroll_origin();
        rect.x = rect.x.checked_sub(x).ok_or_else(invalid)?;
        rect.y = rect.y.checked_sub(y).ok_or_else(invalid)?;
        rect.width = 0;
        self.0.context.set_cursor_location(rect).map_err(source)
    }

    fn needs_native(&self, kind: TextViewWindowType) -> bool {
        kind == TextViewWindowType::Text || self.get_border_window_size(kind) > 0
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let widget = self.widget();
        let mask = GdkEventMask::VISIBILITY_NOTIFY.union(GdkEventMask::EXPOSURE).union(GdkEventMask::SCROLL).union(GdkEventMask::SMOOTH_SCROLL);
        let window = crate::container::realize_own_window(&widget, mask)?;
        let created = TEXT_VIEW_NATIVE_KINDS.into_iter().filter(|k| self.needs_native(*k))
            .try_for_each(|k| self.create_native(&window, k))
            .and_then(|()| self.parent_children());
        if let Err(error) = created {
            self.set_im_client_window(None);
            for n in std::mem::take(&mut *self.0.native.borrow_mut()) { let _ = self.destroy_native(&n); }
            let _ = widget.unregister_window(&window);
            let _ = widget.set_window(None);
            let _ = widget.set_realized(false);
            let _ = crate::container::wait_window(&window, window.destroy());
            return Err(error);
        }
        self.bind_realized_primary();
        Ok(())
    }

    fn create_native(&self, parent: &GdkWindow, kind: TextViewWindowType) -> Result<(), ToolkitError> {
        let widget = self.widget();
        let area = self.window_area(kind).map_err(|_| ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range"))?;
        let outer = crate::container::create_widget_child_window(&widget, parent, area, GdkEventMask::VISIBILITY_NOTIFY, false)?;
        let events = GdkEventMask::EXPOSURE.union(GdkEventMask::SCROLL).union(GdkEventMask::SMOOTH_SCROLL)
            .union(GdkEventMask::KEY_PRESS).union(GdkEventMask::BUTTON_PRESS)
            .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::POINTER_MOTION);
        let bin = match crate::container::create_widget_child_window(&widget, &outer, GdkRectangle { x: 0, y: 0, ..area }, events, false) {
            Ok(bin) => bin,
            Err(e) => {
                let _ = widget.unregister_window(&outer);
                let _ = crate::container::wait_window(&outer, outer.destroy());
                return Err(e);
            }
        };
        for w in [&outer, &bin] { w.set_qdata(TEXT_VIEW_WINDOW_QDATA, Some(Rc::new(kind))); }
        self.0.native.borrow_mut().push(TextViewNativeWindow { kind, outer: outer.clone(), bin: bin.clone() });
        if kind == TextViewWindowType::Text {
            self.sync_text_cursor()?;
            self.set_im_client_window(Some(&bin));
        }
        crate::container::wait_window(&outer, async { outer.show().await?; outer.lower().await?; bin.show().await })
    }

    fn destroy_native(&self, native: &TextViewNativeWindow) -> Result<(), ToolkitError> {
        let widget = self.widget();
        for w in [&native.bin, &native.outer] {
            w.native_display().worker().wait_native(crate::container::destroy_widget_child_window(&widget, w))
                .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")))??;
        }
        Ok(())
    }

    fn parent_children(&self) -> Result<(), ToolkitError> {
        let mut items = vec![(self.0.alignment.widget(), TextViewWindowType::Text)];
        items.extend(self.0.children.borrow().iter().map(|c| (c.state.clone(), c.window_type())));
        for (state, kind) in items {
            if !state.get_realized() {
                state.set_parent_window(self.get_window(kind).filter(|_| kind != TextViewWindowType::Widget))?;
            }
        }
        Ok(())
    }

    fn handle_standalone_scroll(&self, event: &GdkEvent) -> bool {
        use crate::gdk_event::GdkScrollDirection as D;
        if self.widget().has_ancestor_type("GtkScrolledWindow") { return false; }
        let shifted = event.get_state().unwrap_or(0) & 1 != 0;
        let (rx, ry) = if let Some(d) = event.get_scroll_deltas() {
            (d.x, d.y)
        } else if let Some(dir) = event.get_scroll_direction() {
            match dir { D::Up => (0.0, -1.0), D::Down => (0.0, 1.0), D::Left => (-1.0, 0.0), D::Right => (1.0, 0.0), D::Smooth => (0.0, 0.0) }
        } else { return false };
        let (dx, dy) = if shifted { (ry, rx) } else { (rx, ry) };
        let mut handled = false;
        for (delta, adj) in [(dx, self.get_hadjustment()), (dy, self.get_vadjustment())] {
            if delta == 0.0 || !delta.is_finite() { continue; }
            let snap = adj.snapshot();
            let high = (snap.upper - snap.page_size).max(snap.lower);
            if high <= snap.lower + 0.5 { continue; }
            let step = if snap.step_increment > 0.0 { snap.step_increment * 3.0 } else { snap.page_size.powf(2.0 / 3.0).clamp(24.0, 120.0) };
            let target = (snap.value + delta * step).clamp(snap.lower, high);
            if (target - snap.value).abs() > f64::EPSILON && adj.set_value(target).is_ok() { handled = true; }
        }
        handled
    }

    async fn unrealize_native(&self) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        let widget = self.widget();
        if widget.get_mapped() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already mapped"));
        }
        let mut first = None;
        let mut states = vec![self.0.alignment.widget()];
        states.extend(self.0.children.borrow().iter().map(|c| c.state.clone()));
        for state in states.into_iter().filter(|s| !s.is_destroyed()) {
            first = first.or(state.unrealize().await?);
            state.set_parent_window(None)?;
        }
        let natives = std::mem::take(&mut *self.0.native.borrow_mut());
        if natives.iter().any(|n| n.kind == TextViewWindowType::Text) { self.set_im_client_window(None); }
        if self.0.realized_primary.replace(false) { self.bind_selection_clipboard(None); }
        for n in natives {
            for w in [&n.bin, &n.outer] { first = first.or(crate::container::destroy_widget_child_window(&widget, w).await?); }
        }
        Ok(first.or(widget.unrealize_default().await?))
    }

    fn configure_natives(&self) -> Result<(), ToolkitError> {
        let natives: Vec<_> = self.0.native.borrow().iter().map(|n| (n.kind, n.outer.clone(), n.bin.clone())).collect();
        for (kind, outer, bin) in natives {
            let a = self.window_area(kind).map_err(|_| ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range"))?;
            crate::container::wait_window(&outer, async {
                outer.move_resize(f64::from(a.x), f64::from(a.y), f64::from(a.width), f64::from(a.height)).await?;
                bin.move_resize(0.0, 0.0, f64::from(a.width), f64::from(a.height)).await
            })?;
        }
        Ok(())
    }

    fn sync_border_native(&self, kind: TextViewWindowType) -> Result<(), ToolkitError> {
        let widget = self.widget();
        if !widget.get_realized() { return Ok(()); }
        let present = self.get_window(kind).is_some();
        if self.needs_native(kind) && !present {
            let parent = widget.get_window().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window")).map_err(source)?;
            self.create_native(&parent, kind).map_err(source)?;
            return self.parent_children().map_err(source);
        }
        if self.needs_native(kind) || !present { return Ok(()); }
        let idx = self.0.native.borrow().iter().position(|n| n.kind == kind).expect("border window");
        let native = self.0.native.borrow_mut().remove(idx);
        let held: Vec<_> = self.0.children.borrow().iter().filter(|c| c.window_type() == kind).map(|c| c.state.clone()).collect();
        for state in held {
            native.bin.native_display().worker().wait_native(state.unrealize()).map_err(source)?.map_err(source)?;
            state.set_parent_window(None).map_err(source)?;
        }
        self.destroy_native(&native).map_err(source)
    }

    fn scroll_origin(&self) -> (i32, i32) {
        let top = self.0.state.borrow().margins[0];
        (self.get_hadjustment().get_value() as i32, (self.get_vadjustment().get_value() as i32).saturating_sub(top))
    }

    pub fn set_border_window_size(&self, window: TextViewWindowType, size: i32) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let border = window.border().ok_or_else(invalid)?;
        if size < 0 { return Err(invalid()); }
        if !replace_if_changed(&mut self.0.state.borrow_mut().borders[border], size) { return Ok(()); }
        self.sync_border_native(window)?;
        self.synchronize()
    }

    pub fn get_border_window_size(&self, window: TextViewWindowType) -> i32 {
        window.border().map_or(0, |b| self.0.state.borrow().borders[b])
    }

    pub fn buffer_to_window_coords(&self, window: TextViewWindowType, bx: i32, by: i32) -> Result<(i32, i32), ToolkitError> {
        let (sx, sy) = self.window_shift(window)?;
        let (ox, oy) = self.scroll_origin();
        Ok((bx.wrapping_sub(ox).wrapping_add(sx), by.wrapping_sub(oy).wrapping_add(sy)))
    }

    pub fn window_to_buffer_coords(&self, window: TextViewWindowType, wx: i32, wy: i32) -> Result<(i32, i32), ToolkitError> {
        let (sx, sy) = self.window_shift(window)?;
        let (ox, oy) = self.scroll_origin();
        Ok((wx.wrapping_sub(sx).wrapping_add(ox), wy.wrapping_sub(sy).wrapping_add(oy)))
    }

    fn window_shift(&self, window: TextViewWindowType) -> Result<(i32, i32), ToolkitError> {
        let b = self.0.state.borrow().borders;
        let text = self.window_area(TextViewWindowType::Text)?;
        Ok(match window {
            TextViewWindowType::Private => return Err(invalid()),
            TextViewWindowType::Text => (0, 0),
            TextViewWindowType::Widget => (b[BORDER_LEFT], b[BORDER_TOP]),
            TextViewWindowType::Left => (b[BORDER_LEFT], 0),
            TextViewWindowType::Right => (-text.width, 0),
            TextViewWindowType::Top => (0, b[BORDER_TOP]),
            TextViewWindowType::Bottom => (0, -text.height),
        })
    }
}

const TEXT_VIEW_LAYOUT_WIDTH_LIMIT: f64 = 1.0e9;
const SCROLL_LIMIT_EPSILON: f64 = 1e-12;
const TEXT_VIEW_POINTS_PER_INCH: f64 = 72.0;

pub struct TextViewRenderServices {
    provider: Rc<dyn TextAttributeFontProvider>,
    renderer: Rc<crate::renderer::Renderer>,
    pub options: ShapedTextLayoutOptions,
    pub keyboard_direction: crate::text_run::TextShapeDirection,
    pub script: [u8; 4],
    pub dpi: f64,
    pub foreground: crate::color::ProfiledColor,
    pub selection_background: crate::color::ProfiledColor,
    pub selection_foreground: crate::color::ProfiledColor,
    pub decorations: crate::text_attributes::TextDecorationMetrics,
    pub flatten: crate::vector_path::FlattenOptions,
    pub coverage: crate::vector_render::VectorCoverage,
    pub raster: crate::text_run::GlyphRasterOptions,
    derived_font: Option<(TextFontDescription, usize)>,
}

impl TextViewRenderServices {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        provider: Rc<dyn TextAttributeFontProvider>, renderer: Rc<crate::renderer::Renderer>,
        options: ShapedTextLayoutOptions, script: [u8; 4], dpi: f64,
        foreground: crate::color::ProfiledColor, selection_background: crate::color::ProfiledColor,
        selection_foreground: crate::color::ProfiledColor, decorations: crate::text_attributes::TextDecorationMetrics,
        flatten: crate::vector_path::FlattenOptions, coverage: crate::vector_render::VectorCoverage,
    ) -> Result<Self, ToolkitError> {
        let services = Self {
            provider, renderer, options, keyboard_direction: options.direction, script, dpi,
            foreground, selection_background, selection_foreground, decorations, flatten, coverage,
            raster: crate::text_run::GlyphRasterOptions::default(), derived_font: None,
        };
        services.validate()?;
        Ok(services)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_for_screen(
        screen: &crate::gdk_desktop::GdkNativeScreen, provider: Rc<dyn TextAttributeFontProvider>,
        renderer: Rc<crate::renderer::Renderer>, options: ShapedTextLayoutOptions, script: [u8; 4],
        foreground: crate::color::ProfiledColor, selection_background: crate::color::ProfiledColor,
        selection_foreground: crate::color::ProfiledColor, decorations: crate::text_attributes::TextDecorationMetrics,
        flatten: crate::vector_path::FlattenOptions, coverage: crate::vector_render::VectorCoverage,
    ) -> Result<Self, ToolkitError> {
        let mut services = Self::new(provider, renderer, options, script, crate::gdk_desktop::DEFAULT_SCREEN_FONT_DPI, foreground, selection_background, selection_foreground, decorations, flatten, coverage)?;
        let defaults = screen.create_text_context().map_err(source)?;
        services.options.font_size = defaults.points_to_pixels(options.font_size).map_err(source)?;
        services.dpi = defaults.effective_dpi().map_err(source)?;
        services.coverage = defaults.coverage(coverage).map_err(source)?;
        if let Some(fo) = &defaults.font_options { services.raster = fo.raster_options(); }
        services.validate()?;
        Ok(services)
    }

    fn decorations_for_font(
        &self,
        font: &crate::font::Font,
        font_size: f64,
        values: &TextAttributesValues,
    ) -> Result<crate::text_attributes::TextDecorationMetrics, ToolkitError> {
        if values.invisible { return Ok(self.decorations); }
        self.decorations.for_font(
            font, font_size, values.underline != crate::text_attributes::TextUnderline::None, values.strikethrough,
        ).map_err(source)
    }

    fn validate(&self) -> Result<(), ToolkitError> {
        if !self.dpi.is_finite() || self.dpi <= 0.0
            || !self.options.font_size.is_finite() || self.options.font_size <= 0.0
            || !self.options.line_spacing.is_finite() || self.options.line_spacing < 0.0
            || !self.options.width.is_finite() || self.options.width <= 0.0 || self.options.width > TEXT_VIEW_LAYOUT_WIDTH_LIMIT
            || self.script.iter().any(|b| !b.is_ascii_graphic() && *b != b' ')
        {
            return Err(invalid());
        }
        self.flatten.validate().map_err(source)?;
        crate::text_attributes::TextDecorationMetrics::new(
            self.decorations.underline_top, self.decorations.underline_thickness,
            self.decorations.strikethrough_top, self.decorations.strikethrough_thickness,
        ).map_err(source)?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct TextViewLayoutSpan { pub source: crate::editable::TextSelection, pub visual_order: usize, pub values: Rc<TextAttributesValues>, pub layout: Rc<ShapedTextLayout> }

#[derive(Clone, Debug)]
pub struct TextViewDisplayLine {
    pub source: crate::editable::TextSelection, pub paragraph: usize,
    pub x: f64, pub y: f64, pub width: f64, pub advance: f64, pub height: f64, pub baseline: f64,
    pub margin_left: f64, pub margin_right: f64,
    pub background: Option<crate::color::ProfiledColor>, pub background_width: f64, pub right_to_left: bool,
}

#[derive(Clone, Debug)]
pub struct TextViewClusterBox {
    pub source: crate::editable::TextSelection, pub line: usize,
    pub x: f64, pub y: f64, pub width: f64, pub height: f64, pub right_to_left: bool,
}

#[derive(Clone)]
struct TextViewObjectSpan {
    source: crate::editable::TextSelection, visual_order: usize, values: TextAttributesValues,
    font: std::sync::Arc<crate::font::Font>, font_size: f64, bounds: crate::text_attributes::TextAttributeSpanBox,
}

pub struct TextViewStyledLayout {
    caret_em: f64, viewport: (f64, f64, f64), width_independent: bool,
    uniform_row_height: Option<f64>, has_rtl_paragraph: bool,
    paragraphs: Rc<Vec<StyledParagraphRange>>, buffer: TextBuffer, text_generation: u64, epoch: u64,
    selection: crate::editable::TextSelection, cursor_paragraph: usize, shaped: std::ops::Range<usize>,
    caret_neutral: bool, row_tokens: Vec<(usize, Rc<ParagraphRows>)>,
    tag_table: Rc<crate::text_tag::TextTagTableSnapshot>, widget_direction: crate::widget_layout::WidgetLayoutDirection,
    pub width: f64, pub height: f64, pub spans: Vec<TextViewLayoutSpan>,
    pub lines: Vec<TextViewDisplayLine>, pub clusters: Vec<TextViewClusterBox>,
    embedded: Vec<TextViewEmbeddedBox>, tab_spans: Vec<TextViewObjectSpan>,
}

fn scalar_edge(cluster: &TextViewClusterBox, offset: usize, trailing: bool) -> f64 {
    let count = (cluster.source.end - cluster.source.start).max(1) as f64;
    let frac = (offset - cluster.source.start + usize::from(trailing)) as f64 / count;
    if cluster.right_to_left { cluster.x + cluster.width * (1.0 - frac) } else { cluster.x + cluster.width * frac }
}

fn line_edge(line: &TextViewDisplayLine, end: bool) -> f64 {
    if line.right_to_left == end { line.x } else { line.x + line.width }
}

fn nearest(value: f64, start: f64, extent: f64) -> f64 {
    if value < start { start - value } else if value >= start + extent { value - start - extent } else { 0.0 }
}

impl TextViewStyledLayout {
    pub fn vector_fills(&self, view: &TextView, services: &TextViewRenderServices) -> Result<Vec<crate::vector_render::VectorFill>, ToolkitError> {
        self.paint_fills(view, services, None, None)
    }

    fn is_current(&self, view: &TextView) -> bool {
        if !self.buffer.same_buffer(&view.get_buffer())
            || self.epoch != view.0.layout_epoch.get()
            || view.widget().direction() != self.widget_direction
            || !Rc::ptr_eq(&self.tag_table, &self.buffer.tag_table().snapshot())
        {
            return false;
        }
        let image = self.buffer.snapshot();
        if image.text_generation() != self.text_generation { return false; }
        let selection = image.selection_bounds();
        if selection != self.selection && !(selection.is_empty() && self.selection.is_empty()) {
            if !view.0.viewport_only.get() { return false; }
            if !selection.is_empty() && [selection.start, selection.end].into_iter().any(|cut| {
                let Ok(idx) = self.display_line_index(cut) else { return true };
                self.spans_on(idx..idx + 1).iter().any(|s| s.source.start < cut && cut < s.source.end && selection_needs_boxes(&s.values))
            }) {
                return false;
            }
        }
        image.iter_at_mark(image.insert_mark()).and_then(|it| it.get_line(&image))
            .is_ok_and(|line| line == self.cursor_paragraph || (self.caret_neutral && self.shaped.contains(&line)))
    }

    fn offset_iter(&self, offset: usize) -> Result<TextIter, ToolkitError> { self.buffer.snapshot().iter_at_offset(offset as i64).map_err(source) }
    fn offset_of(&self, iter: TextIter) -> Result<usize, ToolkitError> { iter.get_offset(&self.buffer.snapshot()).map_err(source) }

    pub fn iter_rectangle(&self, iter: TextIter) -> Result<[f64; 4], ToolkitError> {
        let offset = self.offset_of(iter)?;
        let index = self.display_line_index(offset)?;
        let line = &self.lines[index];
        let (leading, trailing) = match self.cluster_on(index, offset) {
            Some(c) => (scalar_edge(c, offset, false), scalar_edge(c, offset, true)),
            None => { let (_, (_, x)) = self.cursor_edges(index, offset); (x, x) }
        };
        Ok([leading, line.y, trailing - leading, line.height])
    }

    pub fn cursor_locations(&self, iter: TextIter) -> Result<[[f64; 4]; 2], ToolkitError> {
        let offset = self.offset_of(iter)?;
        let index = self.display_line_index(offset)?;
        let line = &self.lines[index];
        let (strong, weak) = self.cursor_x(index, offset);
        Ok([[strong, line.y, 0.0, line.height], [weak, line.y, 0.0, line.height]])
    }

    fn line_clusters(&self, index: usize) -> &[TextViewClusterBox] {
        let start = self.clusters.partition_point(|c| c.line < index);
        let end = self.clusters.partition_point(|c| c.line <= index);
        &self.clusters[start..end]
    }

    fn spans_on(&self, rows: std::ops::Range<usize>) -> &[TextViewLayoutSpan] {
        let b = |i: usize| self.lines.get(i).map_or(self.spans.len(), |l| self.spans.partition_point(|s| s.source.start < l.source.start));
        &self.spans[b(rows.start)..b(rows.end)]
    }

    fn cluster_on(&self, line: usize, offset: usize) -> Option<&TextViewClusterBox> {
        self.line_clusters(line).iter().find(|c| c.source.start <= offset && offset < c.source.end)
    }

    fn cursor_edges(&self, index: usize, offset: usize) -> ((bool, f64), (bool, f64)) {
        let line = &self.lines[index];
        let clusters = self.line_clusters(index);
        let before = (offset > line.source.start)
            .then(|| clusters.iter().filter(|c| c.source.start < offset).max_by_key(|c| c.source.start))
            .flatten()
            .map(|c| (c.right_to_left, scalar_edge(c, offset.min(c.source.end) - 1, true)));
        let after = (offset < line.source.end)
            .then(|| clusters.iter().filter(|c| c.source.end > offset).min_by_key(|c| c.source.start))
            .flatten()
            .map(|c| (c.right_to_left, scalar_edge(c, offset.max(c.source.start), false)));
        (before.unwrap_or((line.right_to_left, line_edge(line, false))), after.unwrap_or((line.right_to_left, line_edge(line, true))))
    }

    fn cursor_x(&self, index: usize, offset: usize) -> (f64, f64) {
        let ((before_rtl, before), (_, after)) = self.cursor_edges(index, offset);
        if before_rtl == self.lines[index].right_to_left { (before, after) } else { (after, before) }
    }

    fn visual_positions(&self, index: usize, image: &crate::text_buffer::TextBufferSnapshot) -> Result<Vec<(f64, usize)>, ToolkitError> {
        let line = &self.lines[index];
        let mut positions = Vec::new();
        for offset in line.source.start..=line.source.end {
            let iter = image.iter_at_offset(offset as i64).map_err(source)?;
            if image.is_cursor_position(iter).map_err(source)? { positions.push((self.cursor_x(index, offset).0, offset)); }
        }
        positions.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        Ok(positions)
    }

    fn visual_step(&self, offset: usize, right: bool) -> Result<Option<usize>, ToolkitError> {
        let image = self.buffer.snapshot();
        let index = self.display_line_index(offset)?;
        let line = &self.lines[index];
        let positions = self.visual_positions(index, &image)?;
        let next = match positions.iter().position(|(_, p)| *p == offset) {
            Some(cur) if right => cur.checked_add(1).filter(|&n| n < positions.len()),
            Some(cur) => cur.checked_sub(1),
            None => {
                let x = self.cursor_x(index, offset).0;
                if right { positions.iter().position(|(p, _)| *p > x) } else { positions.iter().rposition(|(p, _)| *p < x) }
            }
        };
        if let Some(next) = next { return Ok(Some(positions[next].1)); }
        let forward = right != line.right_to_left;
        let target = if forward { index.checked_add(1).filter(|&t| t < self.lines.len()) } else { index.checked_sub(1) };
        let Some(target) = target else { return Ok(None) };
        let tl = &self.lines[target];
        if tl.paragraph != line.paragraph { return Ok(Some(if forward { tl.source.start } else { tl.source.end })); }
        let mut entries = self.visual_positions(target, &image)?;
        if !right { entries.reverse(); }
        Ok(entries.iter().map(|(_, p)| *p).find(|&p| p != offset).or(Some(offset)))
    }

    fn next_display_line(&self, offset: usize) -> Result<usize, ToolkitError> {
        let idx = self.display_line_index(offset)?;
        Ok(self.lines.get(idx + 1).map_or_else(|| self.buffer.snapshot().character_count(), |l| l.source.start))
    }

    fn previous_display_line(&self, offset: usize) -> Result<usize, ToolkitError> {
        let idx = self.display_line_index(offset)?;
        let Some(prev) = idx.checked_sub(1).map(|i| &self.lines[i]) else { return Ok(offset) };
        Ok(if prev.paragraph == self.lines[idx].paragraph { prev.source.start } else { prev.source.end })
    }

    fn display_line_edge(&self, offset: usize, forward: bool) -> Result<usize, ToolkitError> {
        let idx = self.display_line_index(offset)?;
        if forward { self.display_line_end(idx) } else { Ok(self.lines[idx].source.start) }
    }

    fn display_line_end(&self, index: usize) -> Result<usize, ToolkitError> {
        let line = &self.lines[index];
        let end = line.source.end;
        let soft_wrap = self.lines.get(index + 1).is_some_and(|n| n.paragraph == line.paragraph && n.source.start == end);
        if !soft_wrap || end == line.source.start { return Ok(end); }
        let img = self.buffer.snapshot();
        let last = img.iter_at_offset(end as i64 - 1).map_err(source)?;
        Ok(if img.is_invisible(last).map_err(source)? { end } else { end - 1 })
    }

    fn line_containing(&self, offset: usize) -> Result<&TextViewDisplayLine, ToolkitError> {
        self.lines.iter().find(|l| l.source.start <= offset && offset <= l.source.end).or_else(|| self.lines.last()).ok_or_else(invalid)
    }

    fn line_at_y(&self, y: f64) -> Result<(usize, &TextViewDisplayLine), ToolkitError> {
        let next = self.lines.partition_point(|l| l.y + l.height < y);
        (next.saturating_sub(1)..=next)
            .filter_map(|i| self.lines.get(i).map(|l| (i, l)))
            .min_by(|(_, a), (_, b)| nearest(y, a.y, a.height).total_cmp(&nearest(y, b.y, b.height)))
            .ok_or_else(invalid)
    }

    pub fn iter_at_position(&self, x: f64, y: f64) -> Result<(TextIter, usize, bool), ToolkitError> {
        if !x.is_finite() || !y.is_finite() { return Err(invalid()); }
        let (index, line) = self.line_at_y(y)?;
        if index + 1 == self.lines.len() && y > line.y + line.height {
            return Ok((self.offset_iter(self.buffer.snapshot().character_count())?, 0, false));
        }
        let cluster = self.line_clusters(index).iter().min_by(|a, b| nearest(x, a.x, a.width).total_cmp(&nearest(x, b.x, b.width)));
        let (offset, trailing, inside) = if let Some(c) = cluster {
            let after = (x >= c.x + c.width / 2.0) != c.right_to_left;
            (c.source.start, if after { c.source.end - c.source.start } else { 0 },
                x >= c.x && x < c.x + c.width && y >= c.y && y < c.y + c.height)
        } else {
            (line.source.start, 0, false)
        };
        Ok((self.offset_iter(offset)?, trailing, inside))
    }

    fn iter_after_position(&self, x: f64, y: f64) -> Result<(TextIter, bool), ToolkitError> {
        let (iter, trailing, inside) = self.iter_at_position(x, y)?;
        Ok((self.offset_iter(iter.get_offset(&self.buffer.snapshot()).map_err(source)? + trailing)?, inside))
    }

    fn display_line_index(&self, offset: usize) -> Result<usize, ToolkitError> {
        self.lines.partition_point(|l| l.source.start <= offset).checked_sub(1).ok_or_else(invalid)
    }
}

#[derive(Clone)]
struct TextViewEmbeddedMeasure {
    child: Option<OwnerId>,
    pixels: Option<std::sync::Arc<crate::image::ImagePixels>>,
    width: f64, height: f64, baseline: f64,
}

struct TextViewEmbeddedBox {
    measure: TextViewEmbeddedMeasure,
    x: f64, y: f64,
    decoration: TextViewObjectSpan,
}

fn pixel(value: f64) -> Result<i32, ToolkitError> {
    let v = value.round();
    if v.is_finite() && v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX) { Ok(v as i32) } else { Err(invalid()) }
}

struct StyledParagraph<'a> {
    values: &'a TextAttributesValues,
    text: &'a str,
    source_bytes: &'a [usize],
    bidi: crate::text_bidi::TextBidiParagraph,
    shaping_levels: Vec<u8>,
    offset: usize,
    services: &'a TextViewRenderServices,
}

impl StyledParagraph<'_> {
    fn source_byte(&self, offset: usize) -> Result<usize, ToolkitError> {
        let pos = offset.checked_sub(self.offset).ok_or_else(invalid)?;
        Ok(*self.source_bytes.get(pos).ok_or_else(invalid)? - self.source_bytes[0])
    }
}

#[derive(PartialEq, Eq)]
struct StyledParagraphRange {
    start: usize, end: usize,
    strong: Option<crate::text_bidi::TextBidiDirection>,
    propagated: Option<crate::text_bidi::TextBidiDirection>,
}

fn styled_paragraph_ranges(image: &crate::text_buffer::TextBufferSnapshot) -> Result<Vec<StyledParagraphRange>, ToolkitError> {
    use crate::text_bidi::{BidiClass, TextBidiDirection};
    if image.text().contains('\0') {
        return Err(source("NUL-containing GTK paragraph direction segments are unfinished"));
    }
    let mut paragraphs = Vec::with_capacity(image.line_count());
    let mut previous = None;
    let bytes = image.byte_offsets();
    for (start, end) in image.paragraph_bounds() {
        let strong = image.text()[bytes[start]..bytes[end]].chars()
            .filter(|c| !c.is_ascii() || c.is_ascii_alphabetic())
            .find_map(|c| match crate::text_bidi::bidi_class(c) {
                BidiClass::L | BidiClass::Lre | BidiClass::Lro => Some(TextBidiDirection::LeftToRight),
                BidiClass::R | BidiClass::Al | BidiClass::Rle | BidiClass::Rlo => Some(TextBidiDirection::RightToLeft),
                _ => None,
            });
        if strong.is_some() { previous = strong; }
        paragraphs.push(StyledParagraphRange { start, end, strong, propagated: previous });
    }
    let mut following = None;
    for p in paragraphs.iter_mut().rev() {
        if p.strong.is_some() { following = p.strong; }
        if p.propagated.is_none() { p.propagated = following; }
    }
    Ok(paragraphs)
}

#[derive(PartialEq)]
struct ParagraphKey {
    text: Box<str>, runs: Vec<crate::text_buffer::TextAttributeRun>, values: TextAttributesValues,
    cuts: [Option<usize>; 2], right_to_left: bool, y: u64, width: u64,
}
struct ParagraphRows {
    key: ParagraphKey, lines: Vec<TextViewDisplayLine>, spans: Vec<TextViewLayoutSpan>,
    clusters: Vec<TextViewClusterBox>, tab_spans: Vec<TextViewObjectSpan>, next_y: f64, extent: f64,
}
#[derive(PartialEq)]
struct ParagraphCacheScope {
    font: Option<(TextFontDescription, usize)>, services: usize, options: ShapedTextLayoutOptions,
    script: [u8; 4], dpi: u64, keyboard: crate::text_run::TextShapeDirection,
    raster: crate::text_run::GlyphRasterOptions, base: TextAttributesValues,
    widget_direction: crate::widget_layout::WidgetLayoutDirection,
}
#[derive(PartialEq)]
struct DerivedServicesKey {
    measurement: Option<u64>,
    state: crate::widget::WidgetStateFlags,
    direction: crate::widget_layout::WidgetLayoutDirection,
    font_map: usize,
}
struct DerivedServicesCache {
    key: DerivedServicesKey,
    shared: std::sync::Arc<crate::widget::LabelRenderServices>,
    services: Rc<TextViewRenderServices>,
    background: crate::surface::RgbaPixel,
}
#[derive(Default)]
struct ParagraphCache {
    scope: Option<ParagraphCacheScope>,
    tick: u64,
    rows: std::collections::HashMap<u64, (u64, Rc<ParagraphRows>)>,
    settled_for: Option<(u64, u64, u64)>,
    settled: std::collections::HashMap<usize, (u64, SettledRows)>,
}
struct SettledRows { rows: Rc<ParagraphRows>, cursor: bool }

impl ParagraphCache {
    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }
    fn get_row(&mut self, slot: u64, key: &ParagraphKey) -> Option<Rc<ParagraphRows>> {
        let tick = self.next_tick();
        let entry = self.rows.get_mut(&slot)?;
        if entry.1.key != *key { return None; }
        entry.0 = tick;
        Some(entry.1.clone())
    }
    fn insert_row(&mut self, slot: u64, rows: Rc<ParagraphRows>) {
        let tick = self.next_tick();
        self.rows.insert(slot, (tick, rows));
        if self.rows.len() > PARAGRAPH_CACHE_LIMIT {
            let keep = PARAGRAPH_CACHE_LIMIT * 3 / 4;
            let drop_n = self.rows.len().saturating_sub(keep);
            let mut ticks: Vec<u64> = self.rows.values().map(|(t, _)| *t).collect();
            let (_, cutoff, _) = ticks.select_nth_unstable(drop_n);
            let cutoff = *cutoff;
            self.rows.retain(|_, (t, _)| *t >= cutoff);
        }
    }
    fn get_settled(&mut self, paragraph: usize, cursor: bool, y_bits: u64, cuts: [Option<usize>; 2]) -> Option<Rc<ParagraphRows>> {
        let tick = self.next_tick();
        let entry = self.settled.get_mut(&paragraph)?;
        if entry.1.cursor != cursor || entry.1.rows.key.y != y_bits || entry.1.rows.key.cuts != cuts {
            return None;
        }
        entry.0 = tick;
        Some(entry.1.rows.clone())
    }
    fn insert_settled(&mut self, paragraph: usize, rows: Rc<ParagraphRows>, cursor: bool) {
        let tick = self.next_tick();
        self.settled.insert(paragraph, (tick, SettledRows { rows, cursor }));
        if self.settled.len() > PARAGRAPH_CACHE_LIMIT {
            let keep = PARAGRAPH_CACHE_LIMIT * 3 / 4;
            let drop_n = self.settled.len().saturating_sub(keep);
            let mut ticks: Vec<u64> = self.settled.values().map(|(t, _)| *t).collect();
            let (_, cutoff, _) = ticks.select_nth_unstable(drop_n);
            let cutoff = *cutoff;
            self.settled.retain(|_, (t, _)| *t >= cutoff);
        }
    }
}

impl ParagraphRows {
    fn append(&self, out: &mut StyledOutput, start: usize, paragraph: usize) {
        let rebase = |s: crate::editable::TextSelection| crate::editable::TextSelection { start: s.start + start, end: s.end + start };
        let first = out.lines.len();
        out.lines.extend(self.lines.iter().map(|l| TextViewDisplayLine { source: rebase(l.source), paragraph, ..l.clone() }));
        out.spans.extend(self.spans.iter().map(|s| TextViewLayoutSpan { source: rebase(s.source), ..s.clone() }));
        out.clusters.extend(self.clusters.iter().map(|c| TextViewClusterBox { source: rebase(c.source), line: c.line + first, ..c.clone() }));
        out.tab_spans.extend(self.tab_spans.iter().map(|s| TextViewObjectSpan { source: rebase(s.source), ..s.clone() }));
    }
    fn append_into_line(&self, lines: &mut [TextViewDisplayLine], out: &mut StyledOutput, start: usize, paragraph: usize) {
        let rebase = |s: crate::editable::TextSelection| crate::editable::TextSelection { start: s.start + start, end: s.end + start };
        if let Some(l) = self.lines.first() {
            lines[paragraph] = TextViewDisplayLine { source: rebase(l.source), paragraph, ..l.clone() };
        }
        out.spans.extend(self.spans.iter().map(|s| TextViewLayoutSpan { source: rebase(s.source), ..s.clone() }));
        out.clusters.extend(self.clusters.iter().map(|c| TextViewClusterBox { source: rebase(c.source), line: c.line + paragraph, ..c.clone() }));
        out.tab_spans.extend(self.tab_spans.iter().map(|s| TextViewObjectSpan { source: rebase(s.source), ..s.clone() }));
    }
}

const PARAGRAPH_CACHE_LIMIT: usize = 4096;

impl ParagraphKey {
    fn width_independent(&self) -> bool {
        !self.right_to_left && self.values.wrap_mode == TextAttributeWrap::None
            && self.values.justification == TextJustification::Left && self.values.paragraph_background.is_none()
    }
    fn slot(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.text.hash(&mut h); self.y.hash(&mut h); self.width.hash(&mut h);
        h.finish()
    }
}

struct StyledPart {
    source: crate::editable::TextSelection, values: TextAttributesValues, text: String,
    layout: ShapedTextLayout, width: f64, ink_offset: f64, embedded: Option<TextViewEmbeddedMeasure>, tab: bool,
}
impl StyledPart {
    fn fitting_width(&self) -> f64 {
        if self.embedded.is_some() && (self.values.letter_spacing_active || self.values.letter_spacing != 0) {
            self.width + f64::from(self.values.letter_spacing) / f64::from(crate::text_run::TEXT_LAYOUT_UNITS)
        } else { self.width }
    }
    fn first_run(&self) -> Result<&crate::text_run::ShapedTextRun, ToolkitError> { Ok(self.layout.lines().first().ok_or_else(invalid)?.run()) }
}

#[derive(Clone, Copy)]
struct StyledTabField { part: usize, field: crate::text_layout::TextTabField }
struct StyledTabProbe { field: StyledTabField, adjustment: f64 }
impl StyledTabField {
    fn absorbs_items(line: &StyledLine) -> bool { line.pending_tab.as_ref().is_some_and(|t| t.field.is_aligned()) }
    fn probe(mut self, parts: &[StyledPart]) -> Result<StyledTabProbe, ToolkitError> {
        let before = self.field.advance();
        for p in parts {
            if p.embedded.is_some() { self.field.push_object('\u{fffc}', p.fitting_width()).map_err(source)?; }
            else { for l in p.layout.lines() { self.field.push_run(l.run()).map_err(source)?; } }
        }
        Ok(StyledTabProbe { adjustment: self.field.advance() - before, field: self })
    }
}
impl StyledTabProbe {
    fn commit(self, parts: &mut [StyledPart]) -> Result<StyledTabField, ToolkitError> {
        let tab = parts.get_mut(self.field.part).filter(|p| p.tab).ok_or_else(invalid)?;
        tab.width = self.field.field.advance();
        Ok(self.field)
    }
}

fn styled_line_items<'a>(parts: &'a mut [StyledPart], paragraph: &StyledParagraph<'_>) -> Result<Vec<crate::text_run::TextLineItem<'a>>, ToolkitError> {
    let mut items = Vec::with_capacity(parts.len());
    for p in parts {
        let source_byte = paragraph.source_byte(p.source.start)?;
        items.push(if p.tab || p.embedded.is_some() {
            crate::text_run::TextLineItem::Object {
                width: &mut p.width, offset: &mut p.ink_offset, source_byte,
                letter_spacing: (p.values.letter_spacing_active || p.values.letter_spacing != 0).then_some(p.values.letter_spacing),
            }
        } else {
            crate::text_run::TextLineItem::Glyphs { run: p.layout.single_line_run_mut().map_err(source)?, source_byte }
        });
    }
    Ok(items)
}

fn refresh_styled_line_widths(parts: &mut [StyledPart]) -> Result<(), ToolkitError> {
    for p in parts {
        if !p.tab && p.embedded.is_none() { p.layout.refresh_justified_span().map_err(source)?; p.width = p.first_run()?.advance()[0]; }
    }
    Ok(())
}

#[derive(Default)]
struct StyledOutput {
    spans: Vec<TextViewLayoutSpan>, lines: Vec<TextViewDisplayLine>, clusters: Vec<TextViewClusterBox>,
    embedded: Vec<TextViewEmbeddedBox>, tab_spans: Vec<TextViewObjectSpan>,
}
struct StyledLine {
    parts: Vec<StyledPart>, start: usize, x: f64, y: f64, available: f64, width: f64,
    tab_index: usize, pending_tab: Option<StyledTabField>, wrap_geometry: (f64, f64), paragraph: usize,
}

impl TextView {
    pub fn set_render_services(&self, services: Option<Rc<TextViewRenderServices>>) -> Result<(), ToolkitError> {
        if let Some(s) = &services { s.validate()?; }
        drop(self.0.render_services.replace(services));
        self.0.derived_services.take();
        self.invalidate_layout();
        self.synchronize()
    }

    fn render_services(&self) -> Result<Rc<TextViewRenderServices>, ToolkitError> {
        if let Some(s) = self.0.render_services.borrow().clone() { return Ok(s); }
        self.cached_derived_services().map(|(s, _)| s)
    }

    fn viewport_background(&self) -> Result<crate::surface::RgbaPixel, ToolkitError> {
        if self.0.render_services.borrow().is_none() {
            return self.cached_derived_services().map(|(_, bg)| bg);
        }
        Ok(self.widget().get_style_context().map_err(source)?.capture().map_err(source)?.computed().background.to_pixel())
    }

    fn cached_derived_services(&self) -> Result<(Rc<TextViewRenderServices>, crate::surface::RgbaPixel), ToolkitError> {
        let missing = |w: &str| source(format!("text view has no inherited {w}"));
        let widget = self.widget();
        widget.prepare_style_for_request().map_err(source)?;
        let shared = widget.effective_label_render_services()?.ok_or_else(|| missing("text render services"))?;
        let map = widget.effective_font_map()?.ok_or_else(|| missing("font map"))?;
        let key = DerivedServicesKey {
            measurement: widget.measurement_revision(),
            state: widget.get_state_flags(),
            direction: widget.direction(),
            font_map: map.identity(),
        };
        if let Some(cached) = self.0.derived_services.borrow().as_ref()
            && cached.key == key && std::sync::Arc::ptr_eq(&cached.shared, &shared)
        {
            return Ok((cached.services.clone(), cached.background));
        }
        let (services, background) = self.build_derived_render_services(&widget, &shared, map)?;
        let services = Rc::new(services);
        self.0.derived_services.replace(Some(DerivedServicesCache {
            key, shared, services: services.clone(), background,
        }));
        Ok((services, background))
    }

    #[cfg(test)]
    fn derived_render_services(&self) -> Result<TextViewRenderServices, ToolkitError> {
        let missing = |w: &str| source(format!("text view has no inherited {w}"));
        let widget = self.widget();
        widget.prepare_style_for_request().map_err(source)?;
        let shared = widget.effective_label_render_services()?.ok_or_else(|| missing("text render services"))?;
        let map = widget.effective_font_map()?.ok_or_else(|| missing("font map"))?;
        self.build_derived_render_services(&widget, &shared, map).map(|(s, _)| s)
    }

    fn build_derived_render_services(
        &self,
        widget: &WidgetState,
        shared: &std::sync::Arc<crate::widget::LabelRenderServices>,
        map: crate::FontMap,
    ) -> Result<(TextViewRenderServices, crate::surface::RgbaPixel), ToolkitError> {
        let missing = |w: &str| source(format!("text view has no inherited {w}"));
        let context = widget.get_style_context().map_err(source)?;
        let (base, capture) = context.font_and_capture(context.get_state(), true).map_err(source)?;
        let base = base.ok_or_else(|| missing("font description"))?;
        let background = capture.computed().background.to_pixel();
        let dpi = crate::gdk_desktop::DEFAULT_SCREEN_FONT_DPI;
        let font_size = f64::from(base.size) / f64::from(crate::text_attributes::TEXT_FONT_SCALE)
            * if base.absolute_size { 1.0 } else { dpi / TEXT_VIEW_POINTS_PER_INCH };
        let flags = crate::widget_path::WidgetPathState::from_bits(widget.get_state_flags().bits()).map_err(|_| invalid())?;
        let text = capture.child("text", &[], flags).map_err(source)?;
        let foreground = text.computed().color;
        let selection = text.child("selection", &[], flags).map_err(source)?.computed();
        let direction = if widget.direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft {
            crate::text_run::TextShapeDirection::RightToLeft
        } else { crate::text_run::TextShapeDirection::LeftToRight };
        let mut options = ShapedTextLayoutOptions::new(
            crate::vector_path::PathPoint::new(0.0, 0.0).map_err(source)?, TEXT_VIEW_LAYOUT_WIDTH_LIMIT, font_size, direction,
        );
        options.missing_glyphs = shared.missing_glyphs;
        let decorations = crate::text_attributes::TextDecorationMetrics::pango_fallback(font_size).map_err(source)?;
        let derived_font = Some((base.clone(), map.identity()));
        let mut services = TextViewRenderServices::new(
            Rc::new(crate::font_chooser::FontMapTextProvider { map, base }),
            Rc::new(crate::renderer::Renderer::software()),
            options, shared.shaping.script, dpi, foreground, selection.background, selection.color,
            decorations, shared.flatten, crate::vector_render::VectorCoverage::FourSamples,
        )?;
        services.derived_font = derived_font;
        Ok((services, background))
    }

    pub fn styled_layout(&self, width: f64) -> Result<Rc<TextViewStyledLayout>, ToolkitError> {
        self.layout_rows(width, 0, self.0.text_window_size.get().1.max(1) as u32, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_paragraph(
        &self,
        paragraph: usize,
        range: &StyledParagraphRange,
        mut y: f64,
        width: f64,
        fixed_rows: bool,
        cursor_paragraph: usize,
        widget_direction: crate::widget_layout::WidgetLayoutDirection,
        base: &TextAttributesValues,
        services: &TextViewRenderServices,
        buffer: &TextBuffer,
        image: &crate::text_buffer::TextBufferSnapshot,
        selection: crate::editable::TextSelection,
        out: &mut StyledOutput,
    ) -> Result<(f64, f64, Option<Rc<ParagraphRows>>), ToolkitError> {
        let (start, end) = (range.start, range.end);
        let (text, objects, bytes) = (image.text(), image.embedded_objects(), image.byte_offsets());
        let values_at = |pos: usize| buffer.attributes_at(image.iter_at_offset(pos as i64).map_err(source)?, base).map(|(v, _)| v).map_err(source);
        let cuts = [selection.start, selection.end].map(|c| (!selection.is_empty() && start < c && c < end).then(|| c - start));
        if let Some(rows) = self.0.paragraph_cache.borrow_mut().get_settled(paragraph, paragraph == cursor_paragraph, y.to_bits(), cuts) {
            rows.append(out, start, paragraph);
            return Ok((rows.next_y, rows.extent, Some(rows)));
        }
        let attributes = image.attribute_runs(
            image.iter_at_offset(start as i64).map_err(source)?,
            image.iter_at_offset(end as i64).map_err(source)?,
            base,
        ).map_err(source)?;
        let paragraph_values = values_at(start)?;
        y += f64::from(paragraph_values.pixels_above_lines);
        let paragraph_direction = if paragraph == cursor_paragraph && range.strong.is_none() {
            Some(if services.keyboard_direction == crate::text_run::TextShapeDirection::RightToLeft {
                crate::text_bidi::TextBidiDirection::RightToLeft
            } else { crate::text_bidi::TextBidiDirection::LeftToRight })
        } else { range.propagated };
        let paragraph_rtl = paragraph_direction.map_or_else(
            || match paragraph_values.direction {
                crate::text_attributes::TextDirection::LeftToRight => false,
                crate::text_attributes::TextDirection::RightToLeft => true,
                crate::text_attributes::TextDirection::None => widget_direction == crate::widget_layout::WidgetLayoutDirection::RightToLeft,
            },
            |d| d == crate::text_bidi::TextBidiDirection::RightToLeft,
        );
        let paragraph_text = &text[bytes[start]..bytes[end]];
        let first_obj = objects.partition_point(|s| s.offset < start);
        let cacheable = objects.get(first_obj).is_none_or(|s| s.offset >= end);
        let mut key = cacheable.then(|| ParagraphKey {
            text: paragraph_text.into(),
            runs: attributes.iter().map(|r| crate::text_buffer::TextAttributeRun {
                range: crate::editable::TextSelection { start: r.range.start.saturating_sub(start), end: r.range.end.saturating_sub(start) },
                values: r.values.clone(),
            }).collect(),
            values: paragraph_values.clone(), cuts, right_to_left: paragraph_rtl,
            y: (y - f64::from(paragraph_values.pixels_above_lines)).to_bits(), width: width.to_bits(),
        });
        if fixed_rows && objects.is_empty() && let Some(k) = key.as_mut().filter(|k| k.width_independent()) { k.width = 0; }
        let slot = key.as_ref().map(ParagraphKey::slot);
        let rows_before = [out.lines.len(), out.spans.len(), out.clusters.len(), out.tab_spans.len(), out.embedded.len()];
        if let (Some(k), Some(sl)) = (&key, slot) {
            let cached = self.0.paragraph_cache.borrow_mut().get_row(sl, k);
            if let Some(rows) = cached {
                rows.append(out, start, paragraph);
                self.0.paragraph_cache.borrow_mut().insert_settled(paragraph, rows.clone(), paragraph == cursor_paragraph);
                return Ok((rows.next_y, rows.extent, Some(rows)));
            }
        }
        let bidi = crate::text_bidi::TextBidiParagraph::resolve(
            paragraph_text,
            Some(if paragraph_rtl { crate::text_bidi::TextBidiDirection::RightToLeft } else { crate::text_bidi::TextBidiDirection::LeftToRight }),
        ).map_err(source)?;
        let mixed = bidi.levels().iter().flatten().any(|l| (*l % 2 != 0) != paragraph_rtl);
        if mixed && attributes.iter().any(|r| r.range.start < end && r.range.end > start && r.values.invisible) {
            return Err(source("mixed-direction invisible text itemization is unfinished"));
        }
        let has_bidi_content = bidi.levels().iter().any(Option::is_some);
        let shaping_levels = bidi.shaping_levels();
        let cursor_boundaries = crate::text_boundaries::TextCursorMap::for_gtk_paragraph(paragraph_text, usize::MAX).map_err(source)?;
        let line_breaks = crate::text_boundaries::TextLineBreakMap::new(paragraph_text, usize::MAX).map_err(source)?;
        let is_cursor_pos = |off: usize| cursor_boundaries.is_cursor_position(off - start).map_err(source);
        let paragraph_source = StyledParagraph {
            values: &paragraph_values, text: paragraph_text, source_bytes: &bytes[start..=end],
            bidi, shaping_levels, offset: start, services,
        };
        let indent = f64::from(paragraph_values.indent);
        // Include the insertion caret in the fitting decision, just as in update_adjustments.
        let line_geometry = |first: bool| {
            let inset = if first { indent.max(0.0) } else { (-indent).max(0.0) };
            (
                f64::from(paragraph_values.left_margin) + if paragraph_rtl { 0.0 } else { inset },
                (width - TEXT_VIEW_SPACE_FOR_CURSOR - f64::from(paragraph_values.left_margin) - f64::from(paragraph_values.right_margin) - inset).max(0.0),
            )
        };
        let tab_offset = |first: bool| {
            if paragraph_values.justification == TextJustification::Center { 0.0 }
            else if first { indent.max(0.0) } else { (-indent).max(0.0) }
        };
        let tabs = if paragraph_text.contains('\t') {
            let mut dv = paragraph_values.clone();
            dv.invisible = false; dv.font_features = None; dv.letter_spacing = 0; dv.letter_spacing_active = false;
            let measured = self.shape_styled_part(TEXT_TAB_DEFAULT_SPACES, start, dv, services, None)?;
            let interval = measured.layout.lines().first().map_or(0.0, |l| l.run().advance()[0]);
            Some(TextTabStops::from_array(paragraph_values.tabs.as_ref(), interval).map_err(source)?)
        } else { None };
        let (x, available) = line_geometry(true);
        let mut line = StyledLine {
            parts: Vec::new(), start, x, y, available, width: 0.0, tab_index: 0,
            pending_tab: None, wrap_geometry: line_geometry(false), paragraph,
        };
        let mut pos = start;
        while pos < end {
            if text[bytes[pos]..].starts_with('\u{2028}') {
                if !values_at(pos)?.invisible {
                    if line.parts.is_empty() {
                        line.parts.push(self.shape_styled_part("", pos, paragraph_values.clone(), services, Some(&paragraph_source))?);
                    }
                    self.break_styled_line(&mut line, pos, pos + 1, &paragraph_source, out)?;
                }
                pos += 1; continue;
            }
            if text.as_bytes()[bytes[pos]] == b'\t' {
                let vals = values_at(pos)?;
                if !vals.invisible {
                    let tabs = tabs.as_ref().ok_or_else(invalid)?;
                    let mut pl = tabs.placement(line.width, tab_offset(line.start == start), line.tab_index).map_err(source)?;
                    if paragraph_values.wrap_mode != TextAttributeWrap::None && line.width + pl.advance > line.available && !line.parts.is_empty() {
                        self.break_styled_line(&mut line, pos, pos, &paragraph_source, out)?;
                        pl = tabs.placement(line.width, tab_offset(false), line.tab_index).map_err(source)?;
                    }
                    let field = crate::text_layout::TextTabField::new(pl).map_err(source)?;
                    let mut part = self.shape_styled_part("", pos, vals, services, Some(&paragraph_source))?;
                    part.source.end = pos + 1; part.width = pl.advance; part.tab = true;
                    line.width += pl.advance; line.tab_index = pl.index;
                    line.pending_tab = Some(StyledTabField { part: line.parts.len(), field });
                    line.parts.push(part);
                }
                pos += 1; continue;
            }
            let mut token_end = pos + 1;
            while token_end < end && !text[bytes[token_end]..].starts_with(['\t', '\u{2028}']) {
                if line_breaks.at(token_end - start).map_err(source)?.opportunity != crate::text_boundaries::TextLineBreak::Prohibited
                    && is_cursor_pos(token_end)?
                {
                    break;
                }
                token_end += 1;
            }
            let (mut token, mut token_width) = (Vec::new(), 0.0);
            let first_run = attributes.partition_point(|r| r.range.end <= pos);
            for run in attributes[first_run..].iter().take_while(|r| r.range.start < token_end) {
                let (ps, pe) = (pos.max(run.range.start), token_end.min(run.range.end));
                if run.values.invisible || !has_bidi_content { continue; }
                let mut cuts = vec![ps, pe];
                if !selection.is_empty() && (!self.0.viewport_only.get() || selection_needs_boxes(&run.values)) {
                    for b in [selection.start, selection.end] { if ps < b && b < pe { cuts.push(b); } }
                }
                let fo = objects.partition_point(|s| s.offset < ps);
                for s in objects[fo..].iter().take_while(|s| s.offset < pe) {
                    for b in [s.offset, s.offset + 1] { if ps < b && b < pe { cuts.push(b); } }
                }
                let (classes, levels) = (paragraph_source.bidi.classes(), &paragraph_source.shaping_levels);
                let resettable = |c| {
                    use crate::text_bidi::BidiClass;
                    matches!(c, BidiClass::Ws | BidiClass::S | BidiClass::Lri | BidiClass::Rli | BidiClass::Fsi | BidiClass::Pdi)
                };
                for b in ps + 1..pe {
                    let l = b - start;
                    if levels[l - 1] != levels[l] || resettable(classes[l - 1]) != resettable(classes[l]) { cuts.push(b); }
                }
                cuts.sort_unstable(); cuts.dedup();
                for pair in cuts.windows(2) {
                    let level = paragraph_source.shaping_levels[pair[0] - start];
                    let mut vals = run.values.clone();
                    vals.direction = if level % 2 == 0 { crate::text_attributes::TextDirection::LeftToRight } else { crate::text_attributes::TextDirection::RightToLeft };
                    let obj = objects.binary_search_by_key(&pair[0], |s| s.offset).ok().map(|i| &objects[i]);
                    let mut part = self.shape_styled_part(
                        if obj.is_some() { "" } else { &text[bytes[pair[0]]..bytes[pair[1]]] },
                        pair[0], vals, services, Some(&paragraph_source),
                    )?;
                    if let Some(slot) = obj {
                        let measured = match &slot.object {
                            TextEmbeddedObject::ChildAnchor(a) => self.measure_anchor(a)?,
                            TextEmbeddedObject::Image(p) => {
                                let d = p.dimensions();
                                TextViewEmbeddedMeasure { child: None, pixels: Some(p.clone()), width: f64::from(d.width()), height: f64::from(d.height()), baseline: f64::from(d.height()) }
                            }
                        };
                        part.source.end = pair[1]; part.text = "\u{fffc}".to_owned(); part.width = measured.width; part.embedded = Some(measured);
                    }
                    token_width += part.fitting_width();
                    token.push(part);
                }
            }
            let mut token_probe = line.pending_tab.map(|f| f.probe(&token)).transpose()?;
            let mut token_adj = token_probe.as_ref().map_or(0.0, |p| p.adjustment);
            let absorbed = StyledTabField::absorbs_items(&line);
            let final_space = if token_end < end && !absorbed {
                token.last()
                    .filter(|p| p.source.end == token_end && !p.tab && p.embedded.is_none())
                    .and_then(|p| p.layout.lines().last())
                    .map(|s| s.run().final_space_advance()).transpose().map_err(source)?.unwrap_or(0.0)
            } else { 0.0 };
            if matches!(paragraph_values.wrap_mode, TextAttributeWrap::Word | TextAttributeWrap::WordCharacter)
                && line.width + token_width - final_space + token_adj > line.available
                && !line.parts.is_empty() && !absorbed
            {
                self.break_styled_line(&mut line, pos, pos, &paragraph_source, out)?;
                token_probe = None; token_adj = 0.0;
            }
            if paragraph_values.wrap_mode == TextAttributeWrap::Character
                || (paragraph_values.wrap_mode == TextAttributeWrap::WordCharacter && token_width - final_space + token_adj > line.available)
            {
                for part in token {
                    if part.embedded.is_some() {
                        self.place_wrapped_atom(&mut line, part, &is_cursor_pos, &paragraph_source, out)?;
                        continue;
                    }
                    let mut bounds = vec![0, part.text.len()];
                    if let Some(sh) = part.layout.lines().first() {
                        for g in sh.run().glyphs() { if !g.source.unsafe_to_break { bounds.push(g.source.byte_cluster); } }
                    }
                    bounds.sort_unstable(); bounds.dedup();
                    for pair in bounds.windows(2) {
                        let off = bytes.binary_search(&(bytes[part.source.start] + pair[0])).map_err(|_| invalid())?;
                        let atom = self.shape_styled_part(&part.text[pair[0]..pair[1]], off, part.values.clone(), services, Some(&paragraph_source))?;
                        self.place_wrapped_atom(&mut line, atom, &is_cursor_pos, &paragraph_source, out)?;
                    }
                }
            } else {
                if let Some(probe) = token_probe { line.pending_tab = Some(probe.commit(&mut line.parts)?); }
                line.width += token_width + token_adj;
                line.parts.extend(token);
            }
            pos = token_end;
        }
        if line.parts.is_empty() {
            line.parts.push(self.shape_styled_part("", end, paragraph_values.clone(), services, Some(&paragraph_source))?);
        }
        self.finish_styled_line(std::mem::take(&mut line.parts), line.start, end, paragraph, line.x, line.y, line.available, &paragraph_source, out)?;
        let last = out.lines.last().expect("paragraph line");
        let next_y = line.y + last.height + f64::from(paragraph_values.pixels_below_lines);
        let extent = last.x + last.width + f64::from(paragraph_values.right_margin);
        let token = if let (Some(key), Some(slot)) = (key, slot) && out.embedded.len() == rows_before[4] {
            let local = |s: crate::editable::TextSelection| crate::editable::TextSelection { start: s.start - start, end: s.end - start };
            let rows = Rc::new(ParagraphRows {
                key, next_y, extent,
                lines: out.lines[rows_before[0]..].iter().map(|l| TextViewDisplayLine { source: local(l.source), paragraph: 0, ..l.clone() }).collect(),
                spans: out.spans[rows_before[1]..].iter().map(|s| TextViewLayoutSpan { source: local(s.source), ..s.clone() }).collect(),
                clusters: out.clusters[rows_before[2]..].iter().map(|c| TextViewClusterBox { source: local(c.source), line: c.line - rows_before[0], ..c.clone() }).collect(),
                tab_spans: out.tab_spans[rows_before[3]..].iter().map(|s| TextViewObjectSpan { source: local(s.source), ..s.clone() }).collect(),
            });
            let mut cache = self.0.paragraph_cache.borrow_mut();
            cache.insert_row(slot, rows.clone());
            cache.insert_settled(paragraph, rows.clone(), paragraph == cursor_paragraph);
            Some(rows)
        } else { None };
        Ok((next_y, extent, token))
    }

    fn layout_rows(&self, width: f64, first: u32, height: u32, services: Option<Rc<TextViewRenderServices>>) -> Result<Rc<TextViewStyledLayout>, ToolkitError> {
        if !width.is_finite() || !(0.0..=TEXT_VIEW_LAYOUT_WIDTH_LIMIT).contains(&width) { return Err(invalid()); }
        let top = f64::from(self.scroll_origin().1) + f64::from(first);
        let bottom = top + f64::from(height);
        let base = self.base_attributes();
        let fixed_rows = self.0.viewport_only.get() && self.get_monospace() && base.wrap_mode == TextAttributeWrap::None;
        if let Ok(layout) = self.layout_snapshot() {
            let (ow, ot, ob) = layout.viewport;
            if (ow == width || layout.width_independent) && (!fixed_rows || (ot <= top && bottom <= ob)) {
                return Ok(layout);
            }
        }
        let services = services.map_or_else(|| self.render_services(), Ok)?;
        let services_id = if services.derived_font.is_some() { 0 } else { Rc::as_ptr(&services) as usize };
        let services = services.as_ref();
        let widget_direction = self.widget().direction();
        let buffer = self.get_buffer();
        let image = buffer.snapshot();
        let tag_table = buffer.tag_table().snapshot();
        let (objects, selection) = (image.embedded_objects(), image.selection_bounds());
        let epoch = self.0.layout_epoch.get();
        let text_generation = image.text_generation();
        let scope_changed = {
            let scope = ParagraphCacheScope {
                font: services.derived_font.clone(), services: services_id, options: services.options,
                script: services.script, dpi: services.dpi.to_bits(), keyboard: services.keyboard_direction,
                raster: services.raster, base: base.clone(), widget_direction,
            };
            let mut cache = self.0.paragraph_cache.borrow_mut();
            let changed = cache.scope.as_ref() != Some(&scope);
            if changed {
                cache.rows.clear(); cache.settled.clear(); cache.scope = Some(scope);
            }
            let settled_for = (text_generation, epoch, width.to_bits());
            if cache.settled_for != Some(settled_for) { cache.settled.clear(); cache.settled_for = Some(settled_for); }
            changed
        };
        let overscan = if fixed_rows { f64::from(height).min(1024.0) * 0.5 } else { 0.0 };
        // Keep the top margin in the cached viewport, including negative buffer coordinates.
        let (shape_top, shape_bottom) = (top - overscan, bottom + overscan);
        let cursor_paragraph = image.iter_at_mark(image.insert_mark()).map_err(source)?.get_line(&image).map_err(source)?;
        let dirty_offset = self.0.dirty_offset.take();
        let prev_layout = self.0.styled_layout.take()
            .filter(|l| l.buffer.same_buffer(&buffer));

        if fixed_rows && objects.is_empty() && !scope_changed
            && let Some(prev) = prev_layout.as_ref()
            && prev.text_generation == text_generation
            && prev.epoch == epoch && prev.widget_direction == widget_direction
            && Rc::ptr_eq(&prev.tag_table, &tag_table)
            && let Some(row_h) = prev.uniform_row_height
            && row_h > 0.0 && prev.lines.len() == prev.paragraphs.len() && !prev.paragraphs.is_empty()
        {
            let prev = prev_layout.unwrap();
            let n = prev.paragraphs.len();
            let vis_start = ((shape_top / row_h).floor().max(0.0) as usize).saturating_sub(2).max(1).min(n);
            let vis_end = ((shape_bottom / row_h).ceil().max(0.0) as usize + 2).min(n);
            let mut active = Vec::with_capacity(vis_end.saturating_sub(vis_start) + 2);
            active.push(0);
            if cursor_paragraph > 0 && cursor_paragraph < vis_start && cursor_paragraph < n {
                active.push(cursor_paragraph);
            }
            active.extend(vis_start..vis_end);
            if cursor_paragraph >= vis_end && cursor_paragraph < n {
                active.push(cursor_paragraph);
            }
            let old_shaped = prev.shaped.clone();
            let old_cursor = prev.cursor_paragraph;
            let paragraphs = prev.paragraphs.clone();
            let has_rtl_paragraph = prev.has_rtl_paragraph;
            let mut maximum_width = prev.width;
            let total_height = prev.height;
            let mut lines = match Rc::try_unwrap(prev) {
                Ok(owned) => owned.lines,
                Err(shared) => shared.lines.clone(),
            };
            let reset_placeholder = |lines: &mut [TextViewDisplayLine], p: usize| {
                if let Some(row) = lines.get_mut(p) {
                    row.width = 0.0; row.advance = 0.0; row.background = None;
                }
            };
            for p in old_shaped { if p > 0 { reset_placeholder(&mut lines, p); } }
            if old_cursor > 0 { reset_placeholder(&mut lines, old_cursor); }
            let mut out = StyledOutput::default();
            let mut row_tokens = Vec::with_capacity(active.len());
            let mut uniform = true;
            let mut scratch = StyledOutput::default();
            for p in active {
                let y = p as f64 * row_h;
                scratch.lines.clear(); scratch.spans.clear(); scratch.clusters.clear();
                scratch.tab_spans.clear(); scratch.embedded.clear();
                let (next_y, extent, token) = self.layout_paragraph(
                    p, &paragraphs[p], y, width, fixed_rows, cursor_paragraph, widget_direction,
                    &base, services, &buffer, &image, selection, &mut scratch,
                )?;
                let Some(rows) = token.filter(|r| {
                    r.lines.len() == 1 && r.lines[0].height == row_h && next_y == y + row_h
                }) else {
                    uniform = false;
                    break;
                };
                rows.append_into_line(&mut lines, &mut out, paragraphs[p].start, p);
                maximum_width = maximum_width.max(extent);
                if let Some(l) = lines.get(p) {
                    maximum_width = maximum_width.max(l.x + l.width + l.margin_right);
                }
                row_tokens.push((p, rows));
            }
            if uniform {
                let shaped = if vis_start < vis_end { vis_start..vis_end } else { 0..0 };
                let caret_neutral = services.keyboard_direction != crate::text_run::TextShapeDirection::RightToLeft
                    && widget_direction != crate::widget_layout::WidgetLayoutDirection::RightToLeft
                    && !has_rtl_paragraph;
                let layout = Rc::new(TextViewStyledLayout {
                    caret_em: services.options.font_size * base.font_scale,
                    viewport: (width, shape_top, shape_bottom),
                    width_independent: row_tokens.iter().all(|(_, r)| r.key.width_independent()),
                    uniform_row_height: Some(row_h), has_rtl_paragraph,
                    paragraphs, text_generation, epoch,
                    selection, cursor_paragraph, shaped, caret_neutral, row_tokens, buffer, tag_table, widget_direction,
                    width: maximum_width, height: total_height, spans: out.spans, lines, clusters: out.clusters,
                    embedded: out.embedded, tab_spans: out.tab_spans,
                });
                self.0.styled_layout.replace(Some(layout.clone()));
                if self.0.viewport_only.get() && self.0.first_validated.get() && first == 0
                    && i64::from(height) >= i64::from(self.0.text_window_size.get().1)
                {
                    let m = self.0.state.borrow().margins;
                    let content = [layout.width + TEXT_VIEW_SPACE_FOR_CURSOR, layout.height + f64::from(m[0]) + f64::from(m[1])];
                    if self.0.content_size.get() != content { self.update_adjustments(&layout)?; }
                }
                self.update_im_cursor_location(&layout)?;
                return Ok(layout);
            }
            return self.layout_rows_full(
                width, first, height, shape_top, shape_bottom, fixed_rows, cursor_paragraph,
                widget_direction, &base, services, buffer, image, tag_table, selection, epoch,
                text_generation, Some((paragraphs, has_rtl_paragraph, maximum_width)), None,
            );
        }
        let reused = prev_layout.as_ref()
            .filter(|l| l.text_generation == text_generation)
            .map(|l| (
                l.paragraphs.clone(),
                l.has_rtl_paragraph,
                if fixed_rows && l.epoch == epoch { l.width } else { 0.0 },
            ));
        let prefix = (!fixed_rows && objects.is_empty() && !scope_changed)
            .then_some(prev_layout)
            .flatten()
            .filter(|l| {
                (dirty_offset.is_some() || (l.text_generation == text_generation && l.epoch == epoch))
                    && l.viewport.0 == width
                    && l.widget_direction == widget_direction
                    && Rc::ptr_eq(&l.tag_table, &tag_table)
                    && l.shaped == (0..l.paragraphs.len())
                    && l.embedded.is_empty()
                    && l.row_tokens.len() == l.paragraphs.len()
            })
            .map(|l| (l, dirty_offset.unwrap_or(usize::MAX)));
        self.layout_rows_full(
            width, first, height, shape_top, shape_bottom, fixed_rows, cursor_paragraph,
            widget_direction, &base, services, buffer, image, tag_table, selection, epoch,
            text_generation, reused, prefix,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_rows_full(
        &self,
        width: f64,
        first: u32,
        height: u32,
        shape_top: f64,
        shape_bottom: f64,
        fixed_rows: bool,
        cursor_paragraph: usize,
        widget_direction: crate::widget_layout::WidgetLayoutDirection,
        base: &TextAttributesValues,
        services: &TextViewRenderServices,
        buffer: TextBuffer,
        image: Rc<crate::text_buffer::TextBufferSnapshot>,
        tag_table: Rc<crate::text_tag::TextTagTableSnapshot>,
        selection: crate::editable::TextSelection,
        epoch: u64,
        text_generation: u64,
        reused: Option<(Rc<Vec<StyledParagraphRange>>, bool, f64)>,
        prefix: Option<(Rc<TextViewStyledLayout>, usize)>,
    ) -> Result<Rc<TextViewStyledLayout>, ToolkitError> {
        let objects = image.embedded_objects();
        let (paragraphs, has_rtl_paragraph, seen_width) = match reused {
            Some((p, rtl, w)) => (p, rtl, w),
            None => {
                let p = Rc::new(styled_paragraph_ranges(&image)?);
                let rtl = p.iter().any(|r| r.propagated == Some(crate::text_bidi::TextBidiDirection::RightToLeft));
                (p, rtl, 0.0)
            }
        };
        let mut out = StyledOutput { lines: Vec::with_capacity(paragraphs.len()), ..StyledOutput::default() };
        let (mut y, mut maximum_width) = (0.0, seen_width);
        let mut shaped = if fixed_rows { 0..0 } else { 0..paragraphs.len() };
        let mut row_tokens = Vec::new();
        let mut start_paragraph = 0;
        if let Some((prev, dirty)) = prefix {
            let sel_touches = |s: crate::editable::TextSelection, r: &StyledParagraphRange| {
                !s.is_empty() && s.start < r.end && s.end > r.start
            };
            let keep = paragraphs.iter().zip(prev.paragraphs.iter()).enumerate()
                .take_while(|&(p, (cur, old))| {
                    cur == old
                        && cur.end < dirty
                        && (cur.strong.is_some() || (p != prev.cursor_paragraph && p != cursor_paragraph))
                        && !sel_touches(prev.selection, cur)
                        && !sel_touches(selection, cur)
                })
                .count();
            if keep > 0 {
                let (mut lc, mut sc, mut cc, mut tc) = (0, 0, 0, 0);
                for (_, r) in &prev.row_tokens[..keep] {
                    lc += r.lines.len();
                    sc += r.spans.len();
                    cc += r.clusters.len();
                    tc += r.tab_spans.len();
                }
                y = prev.row_tokens[keep - 1].1.next_y;
                match Rc::try_unwrap(prev) {
                    Ok(mut owned) => {
                        owned.lines.truncate(lc);
                        owned.spans.truncate(sc);
                        owned.clusters.truncate(cc);
                        owned.tab_spans.truncate(tc);
                        owned.row_tokens.truncate(keep);
                        out.lines = owned.lines;
                        out.spans = owned.spans;
                        out.clusters = owned.clusters;
                        out.tab_spans = owned.tab_spans;
                        row_tokens = owned.row_tokens;
                    }
                    Err(shared) => {
                        out.lines.extend_from_slice(&shared.lines[..lc]);
                        out.spans.extend_from_slice(&shared.spans[..sc]);
                        out.clusters.extend_from_slice(&shared.clusters[..cc]);
                        out.tab_spans.extend_from_slice(&shared.tab_spans[..tc]);
                        row_tokens.extend_from_slice(&shared.row_tokens[..keep]);
                    }
                }
                start_paragraph = keep;
            }
        }
        for (paragraph, range) in paragraphs.iter().enumerate().skip(start_paragraph) {
            let (start, end) = (range.start, range.end);
            let placeholder = fixed_rows && paragraph > 0
                && (y + out.lines[0].height * 2.0 < shape_top || y > shape_bottom + out.lines[0].height);
            if fixed_rows && paragraph > 0 && !placeholder {
                if shaped.is_empty() { shaped.start = paragraph; }
                shaped.end = paragraph + 1;
            }
            if placeholder && paragraph != cursor_paragraph {
                let mut row = out.lines[0].clone();
                row.source = crate::editable::TextSelection { start, end };
                row.paragraph = paragraph;
                row.baseline += y - row.y;
                row.y = y; row.width = 0.0; row.advance = 0.0; row.background = None;
                y += row.height;
                out.lines.push(row);
                continue;
            }
            let (next_y, extent, token) = self.layout_paragraph(
                paragraph, range, y, width, fixed_rows, cursor_paragraph, widget_direction,
                base, services, &buffer, &image, selection, &mut out,
            )?;
            y = next_y;
            maximum_width = maximum_width.max(extent);
            if let Some(rows) = token { row_tokens.push((paragraph, rows)); }
        }
        maximum_width = out.lines.iter().map(|l| l.x + l.width + l.margin_right).fold(maximum_width, f64::max);
        let uniform_row_height = (fixed_rows && objects.is_empty() && !out.lines.is_empty()
            && out.lines.len() == paragraphs.len() && out.lines[0].height > 0.0
            && row_tokens.iter().all(|(_, r)| {
                r.lines.len() == 1 && r.lines[0].height == out.lines[0].height
                    && r.next_y == f64::from_bits(r.key.y) + out.lines[0].height
            }))
            .then(|| out.lines[0].height);
        let caret_neutral = services.keyboard_direction != crate::text_run::TextShapeDirection::RightToLeft
            && widget_direction != crate::widget_layout::WidgetLayoutDirection::RightToLeft
            && !has_rtl_paragraph;
        let layout = Rc::new(TextViewStyledLayout {
            caret_em: services.options.font_size * base.font_scale,
            viewport: (width, shape_top, shape_bottom),
            width_independent: fixed_rows && objects.is_empty() && row_tokens.iter().all(|(_, r)| r.key.width_independent()),
            uniform_row_height, has_rtl_paragraph,
            paragraphs, text_generation, epoch,
            selection, cursor_paragraph, shaped, caret_neutral, row_tokens, buffer, tag_table, widget_direction,
            width: maximum_width, height: y, spans: out.spans, lines: out.lines, clusters: out.clusters,
            embedded: out.embedded, tab_spans: out.tab_spans,
        });
        self.0.styled_layout.replace(Some(layout.clone()));
        if self.0.viewport_only.get() && self.0.first_validated.get() && first == 0
            && i64::from(height) >= i64::from(self.0.text_window_size.get().1)
        {
            let m = self.0.state.borrow().margins;
            let content = [layout.width + TEXT_VIEW_SPACE_FOR_CURSOR, layout.height + f64::from(m[0]) + f64::from(m[1])];
            if self.0.content_size.get() != content { self.update_adjustments(&layout)?; }
        }
        self.update_im_cursor_location(&layout)?;
        Ok(layout)
    }

    fn break_styled_line(&self, line: &mut StyledLine, end: usize, next_start: usize, paragraph: &StyledParagraph<'_>, out: &mut StyledOutput) -> Result<(), ToolkitError> {
        self.finish_styled_line(std::mem::take(&mut line.parts), line.start, end, line.paragraph, line.x, line.y, line.available, paragraph, out)?;
        line.y += out.lines.last().expect("finished line").height + f64::from(paragraph.values.pixels_inside_wrap);
        line.start = next_start; line.width = 0.0; line.tab_index = 0; line.pending_tab = None;
        (line.x, line.available) = line.wrap_geometry;
        Ok(())
    }

    fn place_wrapped_atom(&self, line: &mut StyledLine, atom: StyledPart, is_cursor_pos: &dyn Fn(usize) -> Result<bool, ToolkitError>, paragraph: &StyledParagraph<'_>, out: &mut StyledOutput) -> Result<(), ToolkitError> {
        let mut probe = line.pending_tab.map(|f| f.probe(std::slice::from_ref(&atom))).transpose()?;
        let mut adj = probe.as_ref().map_or(0.0, |p| p.adjustment);
        if line.width + atom.fitting_width() + adj > line.available && !line.parts.is_empty()
            && !StyledTabField::absorbs_items(line) && is_cursor_pos(atom.source.start)?
        {
            let off = atom.source.start;
            self.break_styled_line(line, off, off, paragraph, out)?;
            probe = None; adj = 0.0;
        }
        if let Some(p) = probe { line.pending_tab = Some(p.commit(&mut line.parts)?); }
        line.width += atom.fitting_width() + adj;
        line.parts.push(atom);
        Ok(())
    }

    fn shape_styled_part(&self, text: &str, offset: usize, values: TextAttributesValues, services: &TextViewRenderServices, paragraph: Option<&StyledParagraph<'_>>) -> Result<StyledPart, ToolkitError> {
        let mut shaping = values.clone();
        shaping.left_margin = 0; shaping.right_margin = 0; shaping.indent = 0;
        shaping.pixels_above_lines = 0; shaping.pixels_below_lines = 0; shaping.pixels_inside_wrap = 0;
        shaping.rise = 0; shaping.wrap_mode = TextAttributeWrap::None; shaping.justification = TextJustification::Left;
        shaping.paragraph_background = None; shaping.tabs = None;
        let mut options = services.options;
        options.width = TEXT_VIEW_LAYOUT_WIDTH_LIMIT;
        options.origin = crate::vector_path::PathPoint::new(0.0, 0.0).map_err(source)?;
        let mut layout = shaping.shape_paragraph_with_raster(
            text, services.provider.as_ref(), options, services.script, services.dpi, services.raster,
        ).map_err(source)?;
        if let Some(p) = paragraph {
            let sb = p.source_byte(offset)?;
            layout.single_line_run_mut().map_err(source)?.retain_item_letter_spacing(p.text, sb).map_err(source)?;
            layout.refresh_justified_span().map_err(source)?;
        }
        let width = layout.lines().iter().map(|l| l.run().advance()[0]).sum();
        Ok(StyledPart {
            ink_offset: 0.0, source: crate::editable::TextSelection { start: offset, end: offset + text.chars().count() },
            values, text: text.to_owned(), layout, width, embedded: None, tab: false,
        })
    }

    fn reorder_styled_parts(&self, parts: Vec<StyledPart>, start: usize, end: usize, paragraph: &StyledParagraph<'_>) -> Result<Vec<StyledPart>, ToolkitError> {
        let runs = paragraph.bidi.visual_runs(start - paragraph.offset..end - paragraph.offset).map_err(source)?;
        let starts: Vec<_> = parts.iter().map(|p| p.source.start).collect();
        let mut pending: Vec<_> = parts.into_iter().map(Some).collect();
        let (mut ordered, mut selected) = (Vec::with_capacity(pending.len()), Vec::new());
        for run in runs {
            let range = run.scalars.start + paragraph.offset..run.scalars.end + paragraph.offset;
            let (first, last) = (starts.partition_point(|&s| s < range.start), starts.partition_point(|&s| s < range.end));
            for slot in &mut pending[first..last] {
                if slot.as_ref().is_some_and(|p| p.source.start < p.source.end && p.source.end <= range.end) {
                    selected.extend(slot.take());
                }
            }
            if run.level % 2 != 0 { selected.reverse(); }
            let dir = if run.level % 2 == 0 { crate::text_attributes::TextDirection::LeftToRight } else { crate::text_attributes::TextDirection::RightToLeft };
            for mut p in selected.drain(..) {
                if p.values.direction != dir {
                    p.values.direction = dir;
                    if p.embedded.is_none() && !p.tab {
                        let reshaped = self.shape_styled_part(&p.text, p.source.start, p.values.clone(), paragraph.services, Some(paragraph))?;
                        if reshaped.width != p.width { return Err(source("line-end bidi reshaping changes measured width")); }
                        p = reshaped;
                    }
                }
                ordered.push(p);
            }
        }
        for p in pending.into_iter().flatten() {
            if p.source.start != p.source.end { return Err(source("bidi run crosses a styled source boundary")); }
            ordered.push(p);
        }
        Ok(ordered)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_styled_line(
        &self, parts: Vec<StyledPart>, start: usize, end: usize, paragraph: usize,
        x: f64, y: f64, available: f64, paragraph_source: &StyledParagraph<'_>, out: &mut StyledOutput,
    ) -> Result<(), ToolkitError> {
        let pv = paragraph_source.values;
        let mut parts = self.reorder_styled_parts(parts, start, end, paragraph_source)?;
        let paragraph_end = paragraph_source.offset + paragraph_source.source_bytes.len() - 1;
        let soft_break = end < paragraph_end && !paragraph_source.text[paragraph_source.source_byte(end)?..].starts_with('\u{2028}');
        if soft_break {
            if let Some(p) = parts.iter_mut().find(|p| p.source.end == end) {
                if p.tab { p.width = 0.0; }
                else if p.embedded.is_none() {
                    p.layout.single_line_run_mut().map_err(source)?.collapse_final_space_in_place().map_err(source)?;
                    p.layout.refresh_justified_span().map_err(source)?;
                }
            }
        }
        let paragraph_rtl = paragraph_source.bidi.paragraph_direction() == crate::text_bidi::TextBidiDirection::RightToLeft;
        let direction = if paragraph_rtl { crate::text_run::TextShapeDirection::RightToLeft } else { crate::text_run::TextShapeDirection::LeftToRight };
        {
            let mut runs = styled_line_items(&mut parts, paragraph_source)?;
            crate::text_run::space_shaped_line(paragraph_source.text, &mut runs, direction).map_err(source)?;
        }
        refresh_styled_line_widths(&mut parts)?;
        if pv.justification == TextJustification::Fill && soft_break {
            let w: f64 = parts.iter().map(|p| p.width).sum();
            {
                let mut runs = styled_line_items(&mut parts, paragraph_source)?;
                crate::text_run::justify_shaped_line(paragraph_source.text, &mut runs, available - w).map_err(source)?;
            }
            refresh_styled_line_widths(&mut parts)?;
        }
        let advance: f64 = parts.iter().map(|p| p.width).sum();
        let (mut span, mut lpen) = ([0.0_f64; 2], 0.0);
        for p in &parts {
            let ps = if p.tab || p.embedded.is_some() { [p.width.min(0.0), p.width.max(0.0)] }
            else { p.layout.lines().first().ok_or_else(invalid)?.pen_span() };
            span[0] = span[0].min(lpen + ps[0]);
            span[1] = span[1].max(lpen + ps[1]);
            lpen += p.width;
        }
        let width = span[1] - span[0];
        let rise = |p: &StyledPart| f64::from(p.values.rise) / f64::from(crate::text_attributes::TEXT_FONT_SCALE);
        let ascent = parts.iter().map(|p| p.embedded.as_ref().map_or(p.layout.line_metrics().ascent, |m| m.baseline) + rise(p).max(0.0)).fold(0.0, f64::max);
        let descent = parts.iter().map(|p| p.embedded.as_ref().map_or(-p.layout.line_metrics().descent, |m| m.height - m.baseline) + (-rise(p)).max(0.0)).fold(0.0, f64::max);
        let gap = parts.iter().map(|p| p.layout.line_metrics().line_gap).fold(0.0, f64::max);
        let height = (ascent + descent + gap).max(0.0);
        if [x, y, width, advance, height, available, y + height].iter().any(|v| !v.is_finite()) { return Err(invalid()); }
        let line_index = out.lines.len();
        let shift = match pv.justification {
            TextJustification::Left | TextJustification::Fill if paragraph_rtl => available - advance,
            TextJustification::Right if !paragraph_rtl => available - advance,
            TextJustification::Center => (available - advance) / 2.0,
            _ => 0.0,
        }.max(0.0);
        let mut pen = x + shift;
        let mut cluster_indices = std::collections::BTreeMap::new();
        for (visual_order, part) in parts.into_iter().enumerate() {
            let rtl = part.values.direction == crate::text_attributes::TextDirection::RightToLeft;
            let baseline = y + ascent - rise(&part);
            if part.tab {
                let metrics = part.layout.line_metrics();
                let run = part.first_run()?;
                out.tab_spans.push(TextViewObjectSpan {
                    source: part.source, visual_order, font: run.font().clone(), font_size: run.options().font_size,
                    bounds: crate::text_attributes::TextAttributeSpanBox {
                        x: pen, top: baseline - metrics.ascent, width: part.width,
                        height: if part.values.background_full_height { height } else { metrics.ascent - metrics.descent },
                        baseline, ink: None,
                    },
                    values: part.values,
                });
                out.clusters.push(TextViewClusterBox { source: part.source, line: line_index, x: pen, y, width: part.width, height, right_to_left: rtl });
                pen += part.width;
                continue;
            }
            if let Some(m) = &part.embedded {
                let (cx, cy) = (pen + part.ink_offset, baseline - m.baseline);
                out.clusters.push(TextViewClusterBox { source: part.source, line: line_index, x: pen.min(pen + part.width), y: cy, width: part.width.abs(), height: m.height, right_to_left: rtl });
                let run = part.first_run()?;
                let ink = crate::vector_path::PathBounds::from_corners(
                    crate::vector_path::PathPoint::new(cx, cy).map_err(source)?,
                    crate::vector_path::PathPoint::new(cx + m.width, cy + m.height).map_err(source)?,
                ).ok_or_else(invalid)?;
                let decoration = TextViewObjectSpan {
                    source: part.source, visual_order, values: part.values.clone(), font: run.font().clone(), font_size: run.options().font_size,
                    bounds: crate::text_attributes::TextAttributeSpanBox { x: pen, top: cy, width: part.width, height: m.height, baseline: cy + m.baseline, ink: Some(ink) },
                };
                out.embedded.push(TextViewEmbeddedBox { measure: m.clone(), x: cx, y: cy, decoration });
                pen += part.width;
                continue;
            }
            let origin = crate::vector_path::PathPoint::new(pen, baseline - part.layout.line_metrics().ascent).map_err(source)?;
            let layout = part.layout.positioned_with_line_alignment(origin, part.width.max(0.0), crate::text_layout::TextLineAlignment::Start).map_err(source)?;
            if let Some(shaped) = layout.lines().first() {
                let run = shaped.run();
                let mut gpen = run.options().baseline.x();
                let mut bbounds: Vec<_> = part.text.char_indices().map(|(o, _)| o).collect();
                bbounds.push(part.text.len());
                let scalar = |b: usize| bbounds.binary_search(&b).map(|i| part.source.start + i).map_err(|_| invalid());
                for (gi, g) in run.glyphs().iter().enumerate() {
                    let after = gpen + run.glyph_advance(gi).ok_or_else(invalid)?[0];
                    let key = (scalar(g.source.byte_cluster)?, scalar(g.byte_end)?);
                    if let Some(&idx) = cluster_indices.get(&key) {
                        let ex: &mut TextViewClusterBox = &mut out.clusters[idx];
                        let right = (ex.x + ex.width).max(gpen.max(after));
                        ex.x = ex.x.min(gpen.min(after));
                        ex.width = right - ex.x;
                    } else {
                        cluster_indices.insert(key, out.clusters.len());
                        out.clusters.push(TextViewClusterBox {
                            source: crate::editable::TextSelection { start: key.0, end: key.1 },
                            line: line_index, x: gpen.min(after), y, width: (after - gpen).abs(), height,
                            right_to_left: run.options().direction == crate::text_run::TextShapeDirection::RightToLeft,
                        });
                    }
                    gpen = after;
                }
            }
            out.spans.push(TextViewLayoutSpan { source: part.source, visual_order, values: Rc::new(part.values), layout: Rc::new(layout) });
            pen += part.width;
        }
        out.lines.push(TextViewDisplayLine {
            source: crate::editable::TextSelection { start, end }, paragraph,
            x: x + shift + span[0], y, width, advance, height, baseline: y + ascent,
            margin_left: f64::from(pv.left_margin), margin_right: f64::from(pv.right_margin),
            background: pv.paragraph_background,
            background_width: (x + available - f64::from(pv.left_margin)).max(0.0),
            right_to_left: paragraph_rtl,
        });
        Ok(())
    }
}

struct TextViewUnderlinePart<'a> {
    line: usize, order: usize,
    source: crate::editable::TextSelection,
    values: &'a TextAttributesValues,
    decorations: crate::text_attributes::TextDecorationMetrics,
    bounds: crate::text_attributes::TextAttributeSpanBox,
}

enum TextViewPaintContent<'a> {
    Glyphs(&'a TextViewLayoutSpan),
    Object { span: &'a TextViewObjectSpan, placement: Option<&'a TextViewEmbeddedBox> },
}

fn has_underline(v: &TextAttributesValues) -> bool { !v.invisible && v.underline != crate::text_attributes::TextUnderline::None }
fn selection_needs_boxes(v: &TextAttributesValues) -> bool { v.draw_background || v.strikethrough || has_underline(v) }
fn selection_covers(sel: crate::editable::TextSelection, part: crate::editable::TextSelection) -> bool {
    !sel.is_empty() && part.start >= sel.start && part.end <= sel.end
}

impl TextViewStyledLayout {
    fn line_of(&self, source: crate::editable::TextSelection) -> Result<usize, ToolkitError> {
        let idx = self.lines.partition_point(|l| l.source.start <= source.start).checked_sub(1).ok_or_else(invalid)?;
        if source.end > self.lines[idx].source.end { return Err(invalid()); }
        Ok(idx)
    }

    fn ordered_paint_parts<'a>(&'a self, spans: &'a [TextViewLayoutSpan], rows: std::ops::Range<usize>) -> Result<Vec<TextViewPaintContent<'a>>, ToolkitError> {
        let mut parts = Vec::new();
        for s in spans { parts.push((self.line_of(s.source)?, s.visual_order, TextViewPaintContent::Glyphs(s))); }
        for s in &self.tab_spans {
            let i = self.line_of(s.source)?;
            if rows.contains(&i) { parts.push((i, s.visual_order, TextViewPaintContent::Object { span: s, placement: None })); }
        }
        for pl in &self.embedded {
            let i = self.line_of(pl.decoration.source)?;
            if rows.contains(&i) { parts.push((i, pl.decoration.visual_order, TextViewPaintContent::Object { span: &pl.decoration, placement: Some(pl) })); }
        }
        parts.sort_unstable_by_key(|(l, o, _)| (*l, *o));
        Ok(parts.into_iter().map(|(_, _, c)| c).collect())
    }

    fn decoration_objects(&self) -> impl Iterator<Item = &TextViewObjectSpan> {
        self.tab_spans.iter().chain(self.embedded.iter().map(|p| &p.decoration))
    }

    fn append_underlines(
        &self, spans: &[TextViewLayoutSpan], rows: std::ops::Range<usize>,
        selection: crate::editable::TextSelection, services: &TextViewRenderServices,
        fills: &mut Vec<crate::vector_render::VectorFill>,
    ) -> Result<(), ToolkitError> {
        if !spans.iter().any(|s| has_underline(&s.values)) && !self.decoration_objects().any(|t| has_underline(&t.values)) {
            return Ok(());
        }
        let mut parts = Vec::new();
        for span in spans {
            let [line] = span.layout.lines() else { return Err(source("a styled display part must own exactly one shaped line")) };
            let (base, metrics) = (line.run().options().baseline, span.layout.line_metrics());
            parts.push(TextViewUnderlinePart {
                line: self.line_of(span.source)?, order: span.visual_order, source: span.source, values: &span.values,
                decorations: services.decorations_for_font(line.run().font(), line.run().options().font_size, &span.values)?,
                bounds: crate::text_attributes::TextAttributeSpanBox {
                    x: base.x(), top: base.y() - metrics.ascent, width: line.run().advance()[0],
                    height: metrics.ascent - metrics.descent, baseline: base.y(),
                    ink: if has_underline(&span.values) { line.run().ink_bounds().map_err(source)? } else { None },
                },
            });
        }
        for tab in self.decoration_objects() {
            let idx = self.line_of(tab.source)?;
            if !rows.contains(&idx) { continue; }
            parts.push(TextViewUnderlinePart {
                line: idx, order: tab.visual_order, source: tab.source, values: &tab.values,
                decorations: services.decorations_for_font(&tab.font, tab.font_size, &tab.values)?,
                bounds: tab.bounds,
            });
        }
        parts.sort_unstable_by_key(|p| (p.line, p.order));
        let (mut active, mut underline) = (None, crate::text_attributes::TextUnderlineLine::new());
        for p in parts {
            if active != Some(p.line) { underline.finish(services.flatten, fills).map_err(source)?; active = Some(p.line); }
            let mut vals = p.values.clone();
            if selection_covers(selection, p.source) { vals.foreground = Some(services.selection_foreground); }
            underline.push(&vals, p.bounds, services.foreground, p.decorations, services.flatten, fills).map_err(source)?;
        }
        underline.finish(services.flatten, fills).map_err(source)
    }

    fn for_each_selection_rect(
        &self, view: &TextView, selection: crate::editable::TextSelection,
        rows: std::ops::Range<usize>, mut paint: impl FnMut([f64; 4]) -> Result<(), ToolkitError>,
    ) -> Result<(), ToolkitError> {
        let (first, last) = (self.display_line_index(selection.start)?, self.display_line_index(selection.end)?);
        let viewport = view.0.viewport_only.get();
        let right = self.width.max(f64::from(view.scroll_origin().0) + f64::from(view.0.display.allocation().width));
        for index in rows.start.max(first)..rows.end.min(last + 1) {
            let line = &self.lines[index];
            let clusters = self.line_clusters(index);
            let selected = clusters.iter().filter(|c| c.source.start < selection.end && c.source.end > selection.start && c.width > 0.0 && c.height > 0.0);
            if viewport && !line.right_to_left && !clusters.iter().any(|c| c.right_to_left) {
                let mut left = if index == first { line.x + line.width } else { line.margin_left };
                let mut end = if index == last { line.x } else { right };
                for c in selected { left = left.min(c.x); end = end.max(c.x + c.width); }
                let (top, bottom) = (line.y.round(), (line.y + line.height).round());
                if end > left && bottom > top { paint([left, top, end - left, bottom - top])?; }
            } else {
                for c in selected { paint([c.x, c.y, c.width, c.height])?; }
            }
        }
        Ok(())
    }

    fn paint_fills(
        &self, view: &TextView, services: &TextViewRenderServices,
        visible: Option<(f64, f64)>, gpu: Option<&crate::widget::WidgetDrawContext>,
    ) -> Result<Vec<crate::vector_render::VectorFill>, ToolkitError> {
        let cursor_colors = view.widget().get_style_context().map_err(source)?.legacy_cursor_colors().map_err(source)?;
        let image = self.buffer.snapshot();
        if image.text_generation() != self.text_generation { return Err(invalid()); }
        let selection = image.selection_bounds();
        let mut fills = Vec::new();
        view.0.class.draw_layer(view, TextViewLayer::BelowText, self, &mut fills)?;
        let rows = match visible {
            Some((top, bottom)) => self.lines.partition_point(|l| l.y + l.height < top)..self.lines.partition_point(|l| l.y <= bottom),
            None => 0..self.lines.len(),
        };
        let spans = self.spans_on(rows.clone());
        for l in &self.lines[rows.clone()] {
            if let Some(c) = l.background {
                fills.push(text_view_rectangle([l.margin_left, l.y, l.background_width, l.height], c, services.flatten)?);
            }
        }
        if !selection.is_empty() {
            let color = services.selection_background;
            if let Some(ctx) = gpu {
                paint_view_fills(ctx, std::mem::take(&mut fills))?;
                let pixel = color.convert(crate::color::RgbProfile::Srgb).color.to_pixel();
                self.for_each_selection_rect(view, selection, rows.clone(), |[x, y, w, h]| {
                    let rect = crate::geometry::PixelRect::new(
                        x.round() as i64, y.round() as i64,
                        ((x + w).round() - x.round()) as u32, ((y + h).round() - y.round()) as u32,
                    ).map_err(source)?;
                    ctx.fill(rect, pixel).map_err(source)?;
                    Ok(())
                })?;
            } else {
                self.for_each_selection_rect(view, selection, rows.clone(), |r| {
                    fills.push(text_view_rectangle(r, color, services.flatten)?);
                    Ok(())
                })?;
            }
        }
        for content in self.ordered_paint_parts(spans, rows.clone())? {
            match content {
                TextViewPaintContent::Object { span, placement } => {
                    let mut vals = span.values.clone();
                    vals.underline = crate::text_attributes::TextUnderline::None;
                    if selection_covers(selection, span.source) {
                        vals.foreground = Some(services.selection_foreground);
                        vals.draw_background = false;
                    }
                    let decs = services.decorations_for_font(&span.font, span.font_size, &vals)?;
                    fills.extend(vals.span_box_fills(span.bounds, services.flatten, services.foreground, decs).map_err(source)?);
                    let Some((pl, pixels)) = placement.and_then(|p| Some((p, p.measure.pixels.as_ref()?))) else { continue };
                    let x = (pl.x + TEXT_VIEW_PIXEL_ROUND_OFFSET).floor();
                    let base = (pl.y + pl.measure.baseline + TEXT_VIEW_PIXEL_ROUND_OFFSET).floor();
                    let origin = crate::vector_path::PathPoint::new(x, base - pl.measure.height).map_err(source)?;
                    fills.extend(crate::widget_paint::raster_pixel_fills(pixels, pixels.dimensions().bounds(), origin, services.flatten).map_err(source)?);
                }
                TextViewPaintContent::Glyphs(span) => {
                    let mut vals = TextAttributesValues::clone(&span.values);
                    vals.underline = crate::text_attributes::TextUnderline::None;
                    vals.paragraph_background = None;
                    if selection_covers(selection, span.source) {
                        vals.foreground = Some(services.selection_foreground);
                        vals.draw_background = false;
                    }
                    let run = span.layout.lines().first().ok_or_else(invalid)?.run();
                    if !selection.is_empty() && selection.start < span.source.end && selection.end > span.source.start && !selection_covers(selection, span.source) {
                        let bytes = image.byte_offsets();
                        let origin = bytes[span.source.start];
                        let (start, end) = (bytes[selection.start.max(span.source.start)] - origin, bytes[selection.end.min(span.source.end)] - origin);
                        let normal = vals.foreground.unwrap_or(services.foreground);
                        let colors: Vec<_> = run.glyphs().iter().map(|g| if g.source.byte_cluster < end && g.byte_end > start { services.selection_foreground } else { normal }).collect();
                        fills.extend(run.vector_fills_with_colors(services.flatten, &colors).map_err(source)?);
                        continue;
                    }
                    let decs = services.decorations_for_font(run.font(), run.options().font_size, &vals)?;
                    fills.extend(vals.paragraph_fills(&span.layout, services.flatten, services.foreground, decs).map_err(source)?);
                }
            }
        }
        self.append_underlines(spans, rows, selection, services, &mut fills)?;
        let [primary, secondary] = cursor_colors.map(|c| c.map(|c| {
            let ch = |v: u16| f64::from(v) / f64::from(u16::MAX);
            crate::color::GdkRgba::new(ch(c.red), ch(c.green), ch(c.blue), 1.0).to_profiled(crate::color::RgbProfile::Srgb).map_err(source)
        }).transpose());
        let (insert_color, secondary_color) = (primary?.unwrap_or(services.foreground), secondary?);
        let split = view.widget().setting_boolean(crate::settings::SPLIT_CURSOR_SETTING, true);
        let keyboard_rtl = services.keyboard_direction == crate::text_run::TextShapeDirection::RightToLeft;
        for mark in image.marks().iter().filter(|m| m.visible) {
            let insertion = mark.handle == image.insert_mark();
            if insertion && (!view.cursor_phase_visible() || !selection.is_empty() || !view.widget().has_focus()) { continue; }
            let [strong, weak] = self.cursor_locations(image.iter_at_mark(mark.handle).map_err(source)?)?;
            let line_rtl = self.lines[self.display_line_index(mark.offset)?].right_to_left;
            let color = if insertion { insert_color } else { services.foreground };
            let mut cursors = vec![(strong, line_rtl, color)];
            if strong[0].round() != weak[0].round() {
                if split { cursors.push((weak, !line_rtl, secondary_color.unwrap_or(color))); }
                else if keyboard_rtl != line_rtl { cursors = vec![(weak, !line_rtl, color)]; }
            }
            for ([x, y, _, height], rtl, color) in cursors {
                if height <= 0.0 { continue; }
                let (y, height) = if insertion {
                    let em = (self.caret_em * 0.9).round().clamp(1.0, height.max(1.0));
                    ((y + (height - em) * 0.5).round(), em)
                } else { (y, height) };
                let stem = (height * f64::from(crate::settings::DEFAULT_CURSOR_ASPECT_RATIO)).ceil().max(1.0);
                let offset = if rtl { stem - (stem / 2.0).floor() } else { (stem / 2.0).floor() };
                let mut left = x.round() - offset;
                if insertion {
                    let (start, w) = (f64::from(view.scroll_origin().0), f64::from(view.0.text_window_size.get().0));
                    if w >= stem && (start..=start + w).contains(&x) { left = left.clamp(start, start + w - stem); }
                }
                fills.push(text_view_rectangle([left, y, stem, height], color, services.flatten)?);
            }
        }
        Ok(fills)
    }
}

struct TextFrame { origin: (i32, i32), stamp: TextFrameStamp, rows: Vec<TextFrameRow>, pixels: std::sync::Arc<crate::image::ImagePixels> }
struct GpuTextFrame {
    ink_width: u32, bounds: crate::geometry::PixelRect, background: crate::surface::RgbaPixel,
    origin: (i32, i32), stamp: TextFrameStamp, rows: Vec<TextFrameRow>,
}
#[derive(PartialEq)]
struct TextFrameStamp {
    scale: crate::scaling::ScaleFactor, measurement: Option<u64>, state: crate::widget::WidgetStateFlags,
    focus: bool, colors: [crate::color::ProfiledColor; 3], font: Option<(TextFontDescription, usize)>,
    services: usize, options: ShapedTextLayoutOptions, raster: crate::text_run::GlyphRasterOptions,
}
struct TextFrameRow { y: f64, end: f64, rows: Rc<ParagraphRows>, selection: Option<(usize, usize)>, marks: u64 }
impl TextFrameRow {
    fn same(&self, o: &Self) -> bool {
        self.y.to_bits() == o.y.to_bits() && self.end.to_bits() == o.end.to_bits()
            && Rc::ptr_eq(&self.rows, &o.rows) && self.selection == o.selection && self.marks == o.marks
    }
    fn band(&self, top: i32, height: u32) -> Option<(u32, u32)> {
        let limit = f64::from(height);
        let first = (self.y - f64::from(top)).floor().clamp(0.0, limit);
        let last = (self.end - f64::from(top)).ceil().clamp(0.0, limit);
        (first < last).then_some((first as u32, last as u32))
    }
}
struct TextFrameUpdate { pixels: std::sync::Arc<crate::image::ImagePixels>, changed: Option<Vec<(u32, u32)>>, retained: bool }

fn merge_bands(mut bands: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    bands.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(bands.len());
    for (first, last) in bands {
        match merged.last_mut() {
            Some(prev) if first <= prev.1 => prev.1 = prev.1.max(last),
            _ => merged.push((first, last)),
        }
    }
    for b in &mut merged { b.1 -= b.0; }
    merged
}

fn changed_bands(old_rows: &[TextFrameRow], rows: &[TextFrameRow], (old_x, prev): (i32, i32), (x, top): (i32, i32), height: u32) -> Vec<(u32, u32)> {
    let moved = prev.abs_diff(top);
    let mut bands = Vec::new();
    if top > prev { bands.push((height - moved, height)); } else if moved > 0 { bands.push((0, moved)); }
    let mut old = old_rows.iter().peekable();
    for row in rows {
        while let Some(stale) = old.next_if(|o| o.y < row.y) { bands.extend(stale.band(top, height)); }
        match old.next_if(|o| o.y.to_bits() == row.y.to_bits()) {
            Some(k) if old_x == x && k.same(row) => {}
            Some(k) => { bands.extend(k.band(top, height)); bands.extend(row.band(top, height)); }
            None => bands.extend(row.band(top, height)),
        }
    }
    for stale in old { bands.extend(stale.band(top, height)); }
    merge_bands(bands)
}

impl TextView {
    fn frame_stamp(&self, scale: crate::scaling::ScaleFactor, services: &Rc<TextViewRenderServices>) -> TextFrameStamp {
        TextFrameStamp {
            scale, measurement: self.widget().measurement_revision(),
            state: self.widget().get_state_flags(), focus: self.widget().has_focus(),
            colors: [services.foreground, services.selection_background, services.selection_foreground],
            font: services.derived_font.clone(),
            services: if services.derived_font.is_some() { 0 } else { Rc::as_ptr(services) as usize },
            options: services.options, raster: services.raster,
        }
    }

    fn refresh_frame_scaled(&self, width: u32, height: u32, scale: crate::scaling::ScaleFactor, phys_width: u32, phys_height: u32) -> Result<TextFrameUpdate, ToolkitError> {
        use crate::image::ImagePixels;
        use std::sync::Arc;
        let profile = crate::color::RgbProfile::Srgb;
        let dims = crate::geometry::PixelDimensions::new(phys_width, phys_height).map_err(source)?;
        let origin = self.scroll_origin();
        let retain = self.0.viewport_only.get() && self.0.class.scrolls_with_text() && self.0.children.borrow().is_empty();
        let services = self.render_services()?;
        self.refresh_cursor_blink()?;
        if !retain {
            self.0.last_frame.take();
            let s = self.render_rows_scaled(width, height, 0, scale, phys_width, phys_height, services)?.into_surface();
            return Ok(TextFrameUpdate { pixels: Arc::new(ImagePixels::new(s, profile)), changed: None, retained: false });
        }
        let layout = self.layout_rows(f64::from(width), 0, height, Some(services.clone()))?;
        self.0.gpu_frame.take();
        let stamp = self.frame_stamp(scale, &services);
        let rows = self.frame_rows(&layout, origin.1, height);
        let previous = self.0.last_frame.take()
            .filter(|f| f.pixels.dimensions() == dims && f.stamp == stamp && f.origin.1.abs_diff(origin.1) < height);
        let int_scale = (scale.denominator() == 1 && phys_height == height.saturating_mul(scale.numerator())).then_some(scale.numerator());
        let mut reused = None;
        if let (Some(frame), Some(rows)) = (previous, &rows) {
            let moved = frame.origin.1.abs_diff(origin.1);
            let bands = changed_bands(&frame.rows, rows, frame.origin, origin, height);
            let changed: u32 = bands.iter().map(|b| b.1).sum();
            if changed == 0 {
                reused = Some((frame.pixels, Some(bands)));
            } else if let Some(factor) = int_scale && u64::from(changed) * 4 < u64::from(height) * 3 {
                let mut surface = frame.pixels.into_surface();
                let pm = moved.saturating_mul(factor);
                if pm > 0 { surface.shift_rows(pm, origin.1 > frame.origin.1); }
                for &(first, count) in &bands {
                    let strip = self.render_rows_scaled(width, count, first, scale, phys_width, count.saturating_mul(factor), services.clone())?.into_surface();
                    surface.replace_rows(&strip, first.saturating_mul(factor));
                }
                reused = Some((Arc::new(ImagePixels::new(surface, profile)), (moved == 0).then_some(bands)));
            }
        }
        let (pixels, damage) = match reused {
            Some(f) => f,
            None => {
                let s = self.render_rows_scaled(width, height, 0, scale, phys_width, phys_height, services)?.into_surface();
                (Arc::new(ImagePixels::new(s, profile)), None)
            }
        };
        let retained = rows.is_some();
        if let Some(rows) = rows {
            self.0.last_frame.replace(Some(TextFrame { origin, stamp, rows, pixels: pixels.clone() }));
        }
        Ok(TextFrameUpdate { pixels, changed: damage, retained })
    }

    fn frame_rows(&self, layout: &TextViewStyledLayout, top: i32, height: u32) -> Option<Vec<TextFrameRow>> {
        let (top, bottom) = (f64::from(top), f64::from(top) + f64::from(height));
        let image = layout.buffer.snapshot();
        let selection = image.selection_bounds();
        let tokens = &layout.row_tokens;
        let first = tokens.partition_point(|(_, r)| r.next_y <= top);
        let (mut rows, mut expected) = (Vec::new(), None);
        for (paragraph, token) in &tokens[first..] {
            let y = f64::from_bits(token.key.y);
            if y >= bottom { break; }
            if expected.is_some_and(|e| e != *paragraph) { return None; }
            expected = Some(*paragraph + 1);
            let range = layout.paragraphs.get(*paragraph)?;
            let (s, e) = (selection.start.max(range.start), selection.end.min(range.end + 1));
            rows.push(TextFrameRow {
                y, end: token.next_y, rows: token.clone(),
                selection: (s < e).then(|| (s - range.start, e - range.start)), marks: 0,
            });
        }
        let leading = tokens.get(first).map(|(p, _)| *p);
        match (rows.first(), leading) {
            (Some(r), Some(p)) if r.y <= top || p == 0 => {}
            (None, _) if layout.paragraphs.is_empty() => {}
            _ => return None,
        }
        if rows.last().is_some_and(|r| r.end < bottom) && expected.is_some_and(|n| n != layout.paragraphs.len()) { return None; }
        let caret = self.cursor_phase_visible() && selection.is_empty() && self.widget().has_focus();
        let first_p = leading.unwrap_or(0);
        for mark in image.marks().iter().filter(|m| m.visible) {
            let insertion = mark.handle == image.insert_mark();
            if insertion && !caret { continue; }
            let p = layout.paragraphs.partition_point(|r| r.start <= mark.offset).checked_sub(1)?;
            let Some(row) = p.checked_sub(first_p).and_then(|i| rows.get_mut(i)) else { continue };
            let pos = (mark.offset - layout.paragraphs[p].start) as u64;
            row.marks = (row.marks ^ ((pos << 1) | u64::from(insertion)).wrapping_add(1)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        Some(rows)
    }

    fn queue_rows_draw(&self) -> Result<(), ToolkitError> {
        if (self.0.last_frame.borrow().is_none() && self.0.gpu_frame.borrow().is_none())
            || !self.0.viewport_only.get() || !self.0.children.borrow().is_empty()
        {
            return self.queue_text_draw();
        }
        if self.0.rows_tick.replace(true) { return Ok(()); }
        let weak = self.downgrade();
        if self.widget().add_tick_callback(move |_| {
            if let Some(v) = weak.upgrade().filter(|v| !v.widget().is_destroyed()) {
                v.0.rows_tick.set(false);
                let _ = v.damage_changed_rows();
            }
            false
        }).is_err() {
            self.0.rows_tick.set(false);
            return self.queue_text_draw();
        }
        Ok(())
    }

    fn queue_selection_draw(&self, old: crate::editable::TextSelection, new: crate::editable::TextSelection) -> Result<(), ToolkitError> {
        let (Ok(layout), Some(bin)) = (self.layout_snapshot(), self.get_window(TextViewWindowType::Text)) else {
            return self.queue_text_draw();
        };
        self.update_im_cursor_location(&layout)?;
        let (a, b) = if old.start == new.start { (old.end, new.end) }
        else if old.end == new.end { (old.start, new.start) }
        else { (old.start.min(new.start), old.end.max(new.end)) };
        let (first, last) = (&layout.lines[layout.display_line_index(a.min(b))?], &layout.lines[layout.display_line_index(a.max(b))?]);
        let (y, height) = (f64::from(self.scroll_origin().1), f64::from(self.0.display.allocation().height.max(0)));
        let band = |s: &TextViewDisplayLine, e: &TextViewDisplayLine| {
            let t = (s.y - y).floor().clamp(0.0, height) as u32;
            (t, ((e.y + e.height - y).ceil().clamp(0.0, height) as u32).saturating_sub(t))
        };
        if old.is_empty() && new.is_empty() && first.y + first.height < last.y {
            self.damage_rows(&bin, &[band(first, first), band(last, last)])
        } else {
            self.damage_rows(&bin, &[band(first, last)])
        }
    }

    fn damage_changed_rows(&self) -> Result<(), ToolkitError> {
        let size = self.0.display.allocation();
        let bin = self.get_window(TextViewWindowType::Text).filter(|b| b.get_scale_factor().denominator() == 1);
        let (Some(bin), Ok(width), Ok(height)) = (bin, u32::try_from(size.width), u32::try_from(size.height)) else {
            return self.queue_text_draw();
        };
        if width == 0 || height == 0 { return self.queue_text_draw(); }
        let scale = bin.get_scale_factor();
        let factor = scale.numerator();
        if self.0.gpu_frame.borrow().is_some() {
            let services = self.render_services()?;
            let layout = self.layout_rows(f64::from(width), 0, height, Some(services.clone()))?;
            self.update_im_cursor_location(&layout)?;
            let origin @ (_, top) = self.scroll_origin();
            let stamp = self.frame_stamp(scale, &services);
            let Some(rows) = self.frame_rows(&layout, top, height) else { return self.queue_text_draw() };
            let changed = self.0.gpu_frame.borrow().as_ref()
                .filter(|o| o.stamp == stamp && o.origin.1 == top && o.bounds.width() == width && o.bounds.height() == height)
                .map(|o| changed_bands(&o.rows, &rows, o.origin, origin, height));
            return match changed { Some(b) => self.damage_rows(&bin, &b), None => self.queue_text_draw() };
        }
        let changed = self.refresh_frame_scaled(width, height, scale, width.saturating_mul(factor), height.saturating_mul(factor))?.changed;
        if let Ok(layout) = self.layout_snapshot() { self.update_im_cursor_location(&layout)?; }
        match changed { Some(b) => self.damage_rows(&bin, &b), None => self.queue_text_draw() }
    }

    fn damage_rows(&self, bin: &GdkWindow, bands: &[(u32, u32)]) -> Result<(), ToolkitError> {
        if bands.is_empty() { return Ok(()); }
        let scale = bin.get_scale_factor();
        if scale.denominator() != 1 { return self.queue_text_draw(); }
        let factor = scale.numerator();
        for &(first, count) in bands {
            if count == 0 { continue; }
            if !bin.invalidate_backing_rows(first.saturating_mul(factor), count.saturating_mul(factor)).map_err(source)? {
                return self.queue_text_draw();
            }
        }
        Ok(self.widget().request_widget_phase(crate::frame_pacing::GdkFramePhase::Paint)?)
    }

    pub(crate) fn layout_snapshot(&self) -> Result<Rc<TextViewStyledLayout>, ToolkitError> {
        self.0.styled_layout.borrow().clone().filter(|l| l.is_current(self))
            .ok_or_else(|| source("text view has no current styled frame"))
    }

    pub fn render_styled_viewport(&self, width: u32, height: u32) -> Result<crate::renderer::VectorRenderedFrame, ToolkitError> {
        let services = self.render_services()?;
        self.refresh_cursor_blink()?;
        self.render_rows_scaled(width, height, 0, crate::scaling::ScaleFactor::default(), width, height, services)
    }

    fn draw_text_viewport(&self, context: &crate::widget::WidgetDrawContext, bounds: crate::geometry::PixelRect) -> Result<bool, ToolkitError> {
        let viewport = self.0.viewport_only.get();
        if !self.0.children.borrow().is_empty() || (viewport && !context.records_gpu_commands())
            || (!viewport && self.0.render_services.borrow().is_some()) {
            return Ok(false);
        }
        let services = self.render_services()?;
        self.refresh_cursor_blink()?;
        let layout = self.layout_rows(f64::from(bounds.width()), 0, bounds.height(), Some(services.clone()))?;
        if layout.embedded.iter().any(|p| p.measure.pixels.is_some()) { return Ok(false); }
        self.0.last_frame.take();
        // The regular widget already has a background. Paint the glyph masks onto
        // it directly to avoid blending a transparent text image a second time.
        if !viewport {
            self.paint_text_band(context, bounds, &layout, &services, crate::surface::RgbaPixel::TRANSPARENT)?;
            return Ok(true);
        }
        let background = self.viewport_background()?;
        let origin @ (_, top) = self.scroll_origin();
        let scale = context.device_scale();
        let previous = self.0.gpu_frame.take();
        let height = bounds.height();
        if self.0.class.scrolls_with_text() && background.alpha == 255
            && let Some(rows) = self.frame_rows(&layout, top, height)
        {
            let stamp = self.frame_stamp(scale, &services);
            let prev_w = previous.as_ref().map(|f| f.ink_width);
            let mut strips = None;
            let phys_y = |logical: i32| -> Option<i32> {
                let num = i64::from(scale.numerator());
                let den = i64::from(scale.denominator());
                let scaled = i64::from(logical).checked_mul(num)?;
                let rounded = if scaled >= 0 { (scaled + den / 2) / den } else { (scaled - den / 2) / den };
                i32::try_from(rounded).ok()
            };
            if let Some(old) = previous.as_ref().filter(|o| o.stamp == stamp && o.bounds == bounds
                && o.background == background && o.origin.1 != top && o.origin.1.abs_diff(top) < height)
            {
                let mut bands = changed_bands(&old.rows, &rows, old.origin, origin, height);
                if scale.denominator() > 1 && !bands.is_empty() {
                    let padded: Vec<(u32, u32)> = bands.into_iter().map(|(first, count)| {
                        let start = first.saturating_sub(1);
                        let end = (first.saturating_add(count).saturating_add(1)).min(height);
                        (start, end)
                    }).collect();
                    bands = merge_bands(padded);
                }
                if bands.iter().map(|b| b.1).sum::<u32>() < height
                    && let (Some(old_py), Some(new_py)) = (phys_y(old.origin.1), phys_y(top))
                    && let Some(dy) = old_py.checked_sub(new_py)
                    && context.scroll_viewport(bounds, dy)
                {
                    strips = Some(bands);
                }
            }
            if let Some(ref bands) = strips {
                let mut strip = context.clone();
                for &(first, count) in bands {
                    strip.clip = crate::geometry::PixelRect::new(bounds.x(), bounds.y() + i64::from(first), bounds.width(), count).map_err(source)?;
                    self.paint_text_band(&strip, bounds, &layout, &services, background)?;
                }
            } else {
                self.paint_text_band(context, bounds, &layout, &services, background)?;
            }
            let ink_width = context.text_ink_width(prev_w, background);
            if self.0.rows_tick.get() && context.clip != bounds && strips.is_none() {
                self.0.gpu_frame.replace(previous);
            } else {
                self.0.gpu_frame.replace(Some(GpuTextFrame { ink_width, bounds, background, origin, stamp, rows }));
            }
        } else {
            self.paint_text_band(context, bounds, &layout, &services, background)?;
        }
        Ok(true)
    }

    fn paint_text_band(&self, context: &crate::widget::WidgetDrawContext, bounds: crate::geometry::PixelRect, layout: &TextViewStyledLayout, services: &Rc<TextViewRenderServices>, background: crate::surface::RgbaPixel) -> Result<(), ToolkitError> {
        if background.alpha != 0 { context.fill(bounds, background).map_err(source)?; }
        let local = context.translated(bounds.x(), bounds.y()).map_err(source)?;
        let (x, y) = self.scroll_origin();
        let buffer = local.translated(-i64::from(x), -i64::from(y)).map_err(source)?;
        let margin = layout.lines.first().map_or(0.0, |l| l.height);
        let Some(clip) = context.clip.intersection(bounds) else { return Ok(()) };
        let top = f64::from(y) + (clip.y() - bounds.y()) as f64;
        let visible = (top - margin, top + f64::from(clip.height()) + margin);
        let mut below = Vec::new();
        self.0.class.draw_layer(self, TextViewLayer::Below, layout, &mut below)?;
        paint_view_fills(&local, below)?;
        let mut text = layout.paint_fills(self, services, Some(visible), Some(&buffer))?;
        self.0.class.draw_layer(self, TextViewLayer::AboveText, layout, &mut text)?;
        let mut above = Vec::new();
        self.0.class.draw_layer(self, TextViewLayer::Above, layout, &mut above)?;
        paint_view_fills(&buffer, text)?;
        paint_view_fills(&local, above)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_rows_scaled(&self, width: u32, height: u32, first: u32, scale: crate::scaling::ScaleFactor, phys_width: u32, phys_height: u32, services: Rc<TextViewRenderServices>) -> Result<crate::renderer::VectorRenderedFrame, ToolkitError> {
        let layout = self.layout_rows(f64::from(width), first, height, Some(services.clone()))?;
        let (xoff, yoff_i) = self.scroll_origin();
        let yoff = f64::from(yoff_i) + f64::from(first);
        let transform = crate::vector_transform::VectorTransform::translation(-f64::from(xoff), -yoff).map_err(source)?;
        let class = self.0.class.clone();
        let mut below = Vec::new();
        class.draw_layer(self, TextViewLayer::Below, &layout, &mut below)?;
        let viewport = self.0.viewport_only.get();
        let visible = viewport.then(|| {
            let margin = layout.lines.first().map_or(0.0, |l| l.height);
            (yoff - margin, yoff + f64::from(height) + margin)
        });
        let mut text = layout.paint_fills(self, &services, visible, None)?;
        let (mut above, mut above_text) = (Vec::new(), Vec::new());
        class.draw_layer(self, TextViewLayer::Above, &layout, &mut above)?;
        class.draw_layer(self, TextViewLayer::AboveText, &layout, &mut above_text)?;
        let logical_dims = crate::geometry::PixelDimensions::new(width, height).map_err(source)?;
        let dims = crate::geometry::PixelDimensions::new(phys_width, phys_height).map_err(source)?;
        let background = if viewport {
            self.widget().get_style_context().map_err(source)?.capture().map_err(source)?.computed().background.to_pixel()
        } else { crate::surface::RgbaPixel::TRANSPARENT };
        use crate::vector_render::{MAX_VECTOR_FILL_JOBS, MAX_VECTOR_GPU_EDGES, VectorScene};
        let embedded = layout.embedded.iter().any(|p| p.measure.pixels.is_some());
        if viewport && !embedded && below.is_empty() && above.is_empty() {
            let (left, top) = (f64::from(xoff), yoff);
            text.append(&mut above_text);
            text.retain(|f| f.path.bounds().is_some_and(|b|
                b.maximum().y() >= top - 1.0 && b.minimum().y() < top + f64::from(height) + 1.0
                    && b.maximum().x() >= left - 1.0 && b.minimum().x() < left + f64::from(width) + 1.0));
            let target = Rc::new(RefCell::new(crate::surface::CpuSurface::new(dims, background).map_err(source)?));
            let ctx = crate::widget::WidgetDrawContext::new(target.clone(), logical_dims.bounds())
                .with_scale(scale).map_err(source)?.translated(-i64::from(xoff), -(yoff as i64)).map_err(source)?;
            let items: Vec<_> = text.into_iter().map(crate::vector_render::VectorFill::unclipped).collect();
            for batch in items.chunks(MAX_VECTOR_FILL_JOBS) { ctx.paint_vector_fills(batch).map_err(source)?; }
            drop(ctx);
            let surface = Rc::try_unwrap(target).map_err(|_| invalid())?.into_inner();
            return Ok(crate::renderer::VectorRenderedFrame {
                surface, output_profile: crate::color::RgbProfile::Srgb, coverage: services.coverage,
                report: crate::renderer::VectorRenderReport {
                    backend: crate::renderer::RenderBackend::Cpu,
                    compositing: crate::vector_render::VectorCompositing::QuantizedLayers,
                },
            });
        }
        let mut fills = below;
        for f in text { fills.push(f.transformed(transform).map_err(source)?); }
        fills.append(&mut above);
        for f in above_text { fills.push(f.transformed(transform).map_err(source)?); }
        if viewport {
            fills.retain(|f| f.path.bounds().is_some_and(|b|
                b.maximum().y() >= 0.0 && b.minimum().y() < f64::from(height) && b.maximum().x() >= 0.0 && b.minimum().x() < f64::from(width)));
        }
        if scale != crate::scaling::ScaleFactor::default() {
            let scaling = crate::vector_transform::VectorTransform::scaling(
                f64::from(phys_width) / f64::from(width.max(1)),
                f64::from(phys_height) / f64::from(height.max(1)),
            ).map_err(source)?;
            fills = fills.into_iter().map(|f| f.transformed(scaling).map_err(source)).collect::<Result<Vec<_>, _>>()?;
        }
        let (mut remaining, mut result) = (fills.as_slice(), None::<crate::renderer::VectorRenderedFrame>);
        loop {
            let mut edges = 0;
            let count = remaining.iter().take(MAX_VECTOR_FILL_JOBS).take_while(|f| {
                edges += f.path.fill_edge_count();
                edges <= MAX_VECTOR_GPU_EDGES
            }).count();
            if count == 0 && !remaining.is_empty() {
                return Err(source(ToolkitError::new(ErrorDomain::Render, ErrorKind::Overflow, "vector render: edge limit")));
            }
            let (batch, rest) = remaining.split_at(count);
            let clear = if result.is_none() { background } else { crate::surface::RgbaPixel::TRANSPARENT };
            let mut scene = VectorScene::prepare(dims, clear, crate::color::RgbProfile::Srgb, services.coverage, batch).map_err(source)?;
            if embedded { scene = scene.with_compositing(crate::vector_render::VectorCompositing::LinearSamples); }
            let layer = services.renderer.render_vector(&scene).map_err(source)?;
            if let Some(frame) = &mut result { frame.surface.blit(&layer.surface, dims.bounds(), 0, 0).map_err(source)?; }
            else { result = Some(layer); }
            if rest.is_empty() { return result.ok_or_else(invalid); }
            remaining = rest;
        }
    }
}

fn paint_view_fills(ctx: &crate::widget::WidgetDrawContext, fills: Vec<crate::vector_render::VectorFill>) -> Result<(), ToolkitError> {
    let items: Vec<_> = fills.into_iter().map(crate::vector_render::VectorFill::unclipped).collect();
    for batch in items.chunks(crate::vector_render::MAX_VECTOR_FILL_JOBS) {
        if !batch.iter().all(|i| i.fill.path.glyph_origin.is_some()) || !ctx.paint_text_masks(&[], batch).map_err(source)? {
            ctx.paint_vector_fills(batch).map_err(source)?;
        }
    }
    Ok(())
}

fn text_view_rectangle([x, y, w, h]: [f64; 4], color: crate::color::ProfiledColor, flatten: crate::vector_path::FlattenOptions) -> Result<crate::vector_render::VectorFill, ToolkitError> {
    use crate::vector_path::{PathBuilder, PathCommand, PathFillRule, PathPoint};
    let pt = |x, y| PathPoint::new(x, y).map_err(source);
    let mut path = PathBuilder::new();
    for cmd in [PathCommand::Move(pt(x, y)?), PathCommand::Line(pt(x + w, y)?), PathCommand::Line(pt(x + w, y + h)?), PathCommand::Line(pt(x, y + h)?), PathCommand::Close] {
        path.push(cmd).map_err(source)?;
    }
    Ok(crate::vector_render::VectorFill {
        path: std::sync::Arc::new(path.snapshot().flatten(flatten).map_err(source)?),
        color, rule: PathFillRule::NonZero,
    })
}

struct TextViewDisplayClass(RefCell<WeakTextView>);

impl TextViewDisplayClass {
    fn view(&self) -> Option<TextView> { self.0.borrow().upgrade() }

    fn measure(&self, width: Option<i32>, horizontal: bool) -> crate::widget_layout::WidgetAxisSize {
        let unknown = crate::widget_layout::WidgetAxisSize { minimum: -1, natural: -1 };
        let Some(view) = self.view() else { return crate::widget_layout::WidgetAxisSize { minimum: 0, natural: 0 } };
        if view.0.viewport_only.get() { return crate::widget_layout::WidgetAxisSize { minimum: 1, natural: 1 }; }
        let Ok(layout) = view.styled_layout(width.map(f64::from).unwrap_or(TEXT_VIEW_LAYOUT_WIDTH_LIMIT).max(0.0)) else { return unknown };
        let (min, nat) = if horizontal {
            (
                layout.clusters.iter().map(|c| c.width).fold(0.0, f64::max),
                layout.lines.iter().map(|l| l.width + l.margin_left + l.margin_right).fold(0.0, f64::max),
            )
        } else {
            let m = view.0.state.borrow().margins;
            let h = layout.height + f64::from(m[0]) + f64::from(m[1]);
            (h, h)
        };
        if nat.ceil() <= f64::from(i32::MAX) && min.ceil() <= f64::from(i32::MAX) {
            crate::widget_layout::WidgetAxisSize { minimum: min.ceil() as i32, natural: nat.ceil() as i32 }
        } else { unknown }
    }
}

impl crate::widget::WidgetClass for TextViewDisplayClass {
    fn get_request_mode(&self, _: &WidgetState) -> crate::widget_layout::WidgetRequestMode { crate::widget_layout::WidgetRequestMode::HeightForWidth }
    fn preferred_size(&self, w: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> crate::widget_layout::WidgetAxisSize {
        if axis == WidgetLayoutAxis::Horizontal {
            self.measure(None, true)
        } else if for_size >= 0 {
            self.measure(Some(for_size), false)
        } else {
            let width = w.allocation().width;
            self.measure((width > 0).then_some(width), false)
        }
    }

    fn size_allocate(&self, widget: &WidgetState, allocation: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        widget.set_allocation(allocation)?;
        let Some(view) = self.view() else { return Ok(()) };
        view.0.first_validated.set(true);
        let failed = |_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request");
        let layout = view.styled_layout(f64::from(allocation.width)).map_err(failed)?;
        view.update_adjustments(&layout).and_then(|()| view.flush_scroll()).map_err(failed)
    }

    fn draw(&self, draw: &crate::widget::WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(view) = self.view() else { return Ok(false) };
        let r = draw.widget.allocation();
        if r.width <= 0 || r.height <= 0 { return Ok(false); }
        let _ = (|| -> Result<(), ToolkitError> {
            let (w, h) = (r.width as u32, r.height as u32);
            let bounds = crate::geometry::PixelRect::new(i64::from(r.x), i64::from(r.y), w, h).map_err(source)?;
            if view.draw_text_viewport(&draw.context, bounds)? { return Ok(()); }
            let frame = if let Some((scale, phys)) = draw.context.direct_physical_target(bounds).map_err(source)?
                .filter(|(s, _)| *s != crate::scaling::ScaleFactor::default())
            {
                let frame = view.refresh_frame_scaled(w, h, scale, phys.width(), phys.height())?;
                draw.context.paint_physical_image(&crate::image::ImageSnapshot::from_pixels(frame.pixels.clone()), bounds).map_err(source)?;
                frame
            } else {
                let frame = view.refresh_frame_scaled(w, h, crate::scaling::ScaleFactor::default(), w, h)?;
                draw.context.paint_image(&crate::image::ImageSnapshot::from_pixels(frame.pixels.clone()), bounds).map(drop).map_err(source)?;
                frame
            };
            if !frame.retained { return Ok(()); }
            let clip = draw.context.clip;
            let wide = clip.x() <= bounds.x() && clip.right() >= bounds.right();
            let shown = |first: u32, count: u32| {
                let top = bounds.y() + i64::from(first);
                wide && clip.y() <= top && clip.bottom() >= top + i64::from(count)
            };
            match frame.changed {
                None if !shown(0, h) => view.queue_text_draw(),
                Some(bands) => {
                    let owed: Vec<_> = bands.into_iter().filter(|&(f, c)| !shown(f, c)).collect();
                    match view.get_window(TextViewWindowType::Text) {
                        Some(bin) if !owed.is_empty() => view.damage_rows(&bin, &owed),
                        _ => Ok(()),
                    }
                }
                None => Ok(()),
            }
        })();
        Ok(false)
    }
}

impl TextView {
    pub fn get_visible_rect(&self) -> Result<GdkRectangle, ToolkitError> {
        let ((x, y), text) = (self.scroll_origin(), self.window_area(TextViewWindowType::Text)?);
        Ok(GdkRectangle { x, y, width: text.width, height: text.height })
    }
    pub fn get_iter_location(&self, iter: TextIter) -> Result<GdkRectangle, ToolkitError> { pango_rectangle(self.current_navigation_layout()?.iter_rectangle(iter)?) }
    pub fn get_cursor_locations(&self, iter: Option<TextIter>) -> Result<(GdkRectangle, GdkRectangle), ToolkitError> {
        let layout = self.current_navigation_layout()?;
        let iter = match iter {
            Some(it) => it,
            None => { let img = layout.buffer.snapshot(); img.iter_at_mark(img.insert_mark()).map_err(source)? }
        };
        let [strong, weak] = layout.cursor_locations(iter)?;
        Ok((pango_rectangle(strong)?, pango_rectangle(weak)?))
    }
    pub fn get_iter_at_position(&self, x: i32, y: i32) -> Result<(TextIter, usize, bool), ToolkitError> { self.current_navigation_layout()?.iter_at_position(f64::from(x), f64::from(y)) }
    pub fn get_iter_at_location(&self, x: i32, y: i32) -> Result<(TextIter, bool), ToolkitError> { self.current_navigation_layout()?.iter_after_position(f64::from(x), f64::from(y)) }
    fn paragraph_lines(layout: &TextViewStyledLayout, paragraph: usize) -> (&TextViewDisplayLine, &TextViewDisplayLine) {
        let mut lines = layout.lines.iter().filter(|l| l.paragraph == paragraph);
        let first = lines.next().expect("paragraph line");
        (first, lines.last().unwrap_or(first))
    }
    pub fn get_line_yrange(&self, iter: TextIter) -> Result<(i32, i32), ToolkitError> {
        let layout = self.current_navigation_layout()?;
        let paragraph = layout.line_containing(layout.offset_of(iter)?)?.paragraph;
        let (first, last) = Self::paragraph_lines(&layout, paragraph);
        let top = pango_pixel(first.y)?;
        Ok((top, pango_pixel(last.y + last.height)? - top))
    }
    pub fn get_line_at_y(&self, y: i32) -> Result<(TextIter, i32), ToolkitError> {
        let layout = self.current_navigation_layout()?;
        let (_, line) = layout.line_at_y(f64::from(y))?;
        let (first, _) = Self::paragraph_lines(&layout, line.paragraph);
        Ok((layout.offset_iter(first.source.start)?, pango_pixel(first.y)?))
    }
    pub fn starts_display_line(&self, iter: TextIter) -> Result<bool, ToolkitError> {
        let layout = self.current_navigation_layout()?;
        let offset = layout.offset_of(iter)?;
        Ok(layout.lines.iter().any(|l| l.source.start == offset))
    }
    pub fn forward_display_line(&self, iter: &mut TextIter) -> Result<bool, ToolkitError> { self.move_display_line(iter, |l, o| l.next_display_line(o)) }
    pub fn backward_display_line(&self, iter: &mut TextIter) -> Result<bool, ToolkitError> { self.move_display_line(iter, |l, o| l.previous_display_line(o)) }
    pub fn forward_display_line_end(&self, iter: &mut TextIter) -> Result<bool, ToolkitError> { self.move_display_line(iter, |l, o| l.display_line_edge(o, true)) }
    pub fn backward_display_line_start(&self, iter: &mut TextIter) -> Result<bool, ToolkitError> { self.move_display_line(iter, |l, o| l.display_line_edge(o, false)) }
    fn move_display_line(&self, iter: &mut TextIter, motion: impl Fn(&TextViewStyledLayout, usize) -> Result<usize, ToolkitError>) -> Result<bool, ToolkitError> {
        let layout = self.current_navigation_layout()?;
        let offset = layout.offset_of(*iter)?;
        let next = motion(&layout, offset)?;
        *iter = layout.offset_iter(next)?;
        Ok(next != offset && next != layout.buffer.snapshot().character_count())
    }

    pub fn move_visually(&self, iter: &mut TextIter, count: i32) -> Result<bool, ToolkitError> {
        let layout = self.current_navigation_layout()?;
        let origin = layout.offset_of(*iter)?;
        let mut visited = vec![origin];
        let mut rem = count.unsigned_abs() as usize;
        let offset = loop {
            if rem == 0 { break *visited.last().expect("origin"); }
            let Some(next) = layout.visual_step(*visited.last().expect("origin"), count > 0)? else { break *visited.last().expect("origin") };
            rem -= 1;
            if let Some(s) = visited.iter().position(|&o| o == next) {
                break visited[s + rem % (visited.len() - s)];
            }
            visited.push(next);
        };
        *iter = layout.offset_iter(offset)?;
        Ok(offset != origin && offset != layout.buffer.snapshot().character_count())
    }

    pub fn scroll_to_iter(&self, iter: TextIter, within_margin: f64, use_align: bool, xalign: f64, yalign: f64) -> Result<bool, ToolkitError> {
        validate_scroll(within_margin, xalign, yalign)?;
        let rect = self.get_iter_location(iter)?;
        let screen = self.get_visible_rect()?;
        let mut scrolled = false;
        for (adj, pos, size, origin, extent, align, right_gap) in [
            (self.get_vadjustment(), rect.y, rect.height, screen.y, screen.height, yalign, 0),
            (self.get_hadjustment(), rect.x, rect.width, screen.x, screen.width, xalign, 1),
        ] {
            let inset = (f64::from(extent) * within_margin) as i32;
            let start = origin + inset;
            let length = (extent - inset * 2).max(1);
            let inc = if use_align {
                (f64::from(pos) + f64::from(size) * align - f64::from(length) * align) as i32 - start + inset
            } else if pos < start {
                pos - start - inset
            } else if pos + size > start + length - right_gap {
                pos + size - (start + length - right_gap) + inset
            } else { 0 };
            if inc != 0 {
                adj.set_value(adj.get_value().trunc() + f64::from(inc)).map_err(source)?;
                scrolled = true;
            }
        }
        if scrolled || !self.0.viewport_only.get() { self.queue_rows_draw()?; }
        Ok(scrolled)
    }

    pub fn scroll_to_mark(&self, mark: TextMarkHandle, within_margin: f64, use_align: bool, xalign: f64, yalign: f64) -> Result<(), ToolkitError> {
        validate_scroll(within_margin, xalign, yalign)?;
        let buffer = self.get_buffer();
        let placement = buffer.mark(mark).map_err(source)?;
        let iter = buffer.iter_at_mark(mark).map_err(source)?;
        let private = buffer.create_mark(None, iter, placement.gravity).map_err(source)?;
        if let Some(r) = self.0.pending_scroll.replace(Some(TextViewPendingScroll {
            buffer, mark: private, within_margin, use_align, xalign, yalign,
        })) { r.release(); }
        if self.0.display.allocation().width > 0 && self.render_services().is_ok() { self.flush_scroll()?; }
        Ok(())
    }

    pub fn scroll_mark_onscreen(&self, mark: TextMarkHandle) -> Result<(), ToolkitError> {
        self.scroll_to_mark(mark, 0.0, false, 0.0, 0.0)
    }

    fn flush_scroll(&self) -> Result<(), ToolkitError> {
        let Some(p) = self.0.pending_scroll.take() else { return Ok(()) };
        let res = if p.buffer.same_buffer(&self.get_buffer()) {
            p.buffer.iter_at_mark(p.mark).map_err(source)
                .and_then(|it| self.scroll_to_iter(it, p.within_margin, p.use_align, p.xalign, p.yalign)).map(drop)
        } else { Ok(()) };
        p.release();
        res
    }

    pub fn move_mark_onscreen(&self, mark: TextMarkHandle) -> Result<bool, ToolkitError> {
        let buffer = self.get_buffer();
        let Some(target) = self.clamp_iter_onscreen(buffer.iter_at_mark(mark).map_err(source)?)? else { return Ok(false) };
        buffer.move_mark(mark, target).map_err(source)?;
        Ok(true)
    }

    pub fn place_cursor_onscreen(&self) -> Result<bool, ToolkitError> {
        let buffer = self.get_buffer();
        let Some(target) = self.clamp_iter_onscreen(buffer.iter_at_mark(buffer.insert_mark()).map_err(source)?)? else { return Ok(false) };
        buffer.place_cursor(target).map_err(source)?;
        Ok(true)
    }

    fn clamp_iter_onscreen(&self, iter: TextIter) -> Result<Option<TextIter>, ToolkitError> {
        let layout = self.current_navigation_layout()?;
        let vis = self.get_visible_rect()?;
        let (top, bottom) = (f64::from(vis.y), f64::from(vis.y) + f64::from(vis.height));
        let [x, y, _, h] = layout.iter_rectangle(iter)?;
        let line = if y < top {
            layout.lines.iter().find(|l| l.y >= top).or(layout.lines.last())
        } else if y + h > bottom {
            layout.lines.iter().rev().find(|l| l.y + l.height <= bottom).or(layout.lines.first())
        } else { return Ok(None) };
        let line = line.ok_or_else(invalid)?;
        Ok(Some(layout.iter_after_position(x, line.y + line.height / 2.0)?.0))
    }

    fn reveal_cursor(&self) -> Result<(), ToolkitError> {
        let buffer = self.get_buffer();
        if self.0.viewport_only.get() && self.0.display.allocation().width > 0
            && self.0.pending_scroll.borrow().is_none() && self.render_services().is_ok()
        {
            let iter = buffer.iter_at_mark(buffer.insert_mark()).map_err(source)?;
            return self.scroll_to_iter(iter, 0.0, false, 0.0, 0.0).map(drop);
        }
        self.scroll_mark_onscreen(buffer.insert_mark())
    }
}

struct TextViewPendingScroll {
    buffer: TextBuffer, mark: TextMarkHandle,
    within_margin: f64, use_align: bool, xalign: f64, yalign: f64,
}
impl TextViewPendingScroll { fn release(self) { let _ = self.buffer.delete_mark(self.mark); } }

fn validate_scroll(within_margin: f64, xalign: f64, yalign: f64) -> Result<(), ToolkitError> {
    if !(0.0..0.5).contains(&within_margin) || [xalign, yalign].iter().any(|v| !(0.0..=1.0).contains(v)) {
        return Err(invalid());
    }
    Ok(())
}

fn pango_pixel(value: f64) -> Result<i32, ToolkitError> {
    let v = (value + TEXT_VIEW_PIXEL_ROUND_OFFSET).floor();
    if v.is_finite() && v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX) { Ok(v as i32) } else { Err(invalid()) }
}

fn pango_rectangle([x, y, w, h]: [f64; 4]) -> Result<GdkRectangle, ToolkitError> {
    Ok(GdkRectangle { x: pango_pixel(x)?, y: pango_pixel(y)?, width: pango_pixel(w)?, height: pango_pixel(h)? })
}

fn text_view_integer_rectangle([x, y, w, h]: [f64; 4]) -> Result<GdkRectangle, ToolkitError> {
    let edges = [x.floor(), y.floor(), (x + w).ceil(), (y + h).ceil()];
    if edges.iter().any(|v| !v.is_finite() || *v < f64::from(i32::MIN) || *v > f64::from(i32::MAX)) || w < 0.0 || h < 0.0 {
        return Err(invalid());
    }
    Ok(GdkRectangle {
        x: edges[0] as i32, y: edges[1] as i32,
        width: i32::try_from(edges[2] as i64 - edges[0] as i64).map_err(|_| invalid())?,
        height: i32::try_from(edges[3] as i64 - edges[1] as i64).map_err(|_| invalid())?,
    })
}

#[derive(Clone)]
pub struct TextViewMoveRequest { pub view: TextView, pub step: EntryMovementStep, pub count: i32, pub extend_selection: bool }

#[derive(Clone)]
pub struct TextViewDeleteRequest { pub view: TextView, pub kind: EntryDeleteType, pub count: i32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextExtendSelection { Word, Line }

pub struct TextViewExtendSelectionRequest {
    pub view: TextView, pub granularity: TextExtendSelection, pub location: TextIter,
    pub start: Cell<TextIter>, pub end: Cell<TextIter>,
}

impl TextView {
    pub fn connect_move_cursor(&self, after: bool, cb: impl Fn(&TextViewMoveRequest) + 'static) -> HandlerId { self.0.move_cursor.connect(after, cb) }
    pub fn connect_delete_from_cursor(&self, after: bool, cb: impl Fn(&TextViewDeleteRequest) + 'static) -> HandlerId { self.0.delete_cursor.connect(after, cb) }

    crate::signal_methods! {
        pub connect_ret connect_extend_selection(&TextViewExtendSelectionRequest, bool) => [0.extend_selection];
    }

    pub fn move_cursor(&self, step: EntryMovementStep, count: i32, extend_selection: bool) -> Result<(), ToolkitError> {
        let req = TextViewMoveRequest { view: self.clone(), step, count, extend_selection };
        let class = self.0.class.clone();
        self.run_live(&self.0.move_cursor, &req, || class.move_cursor(&req))
    }

    pub fn delete_from_cursor(&self, kind: EntryDeleteType, count: i32) -> Result<(), ToolkitError> {
        let req = TextViewDeleteRequest { view: self.clone(), kind, count };
        let class = self.0.class.clone();
        self.run_live(&self.0.delete_cursor, &req, || class.delete_from_cursor(&req))
    }

    pub fn extend_selection(&self, granularity: TextExtendSelection, location: TextIter) -> Result<(TextIter, TextIter, bool), ToolkitError> {
        self.ensure_live()?;
        let req = TextViewExtendSelectionRequest {
            view: self.clone(), granularity, location, start: Cell::new(location), end: Cell::new(location),
        };
        let handled = if self.0.extend_selection.emit_handled(&req).is_some() { true }
        else { self.ensure_live()?; self.0.class.clone().extend_selection(&req)? };
        Ok((req.start.get(), req.end.get(), handled))
    }

    pub(crate) fn extend_selection_default(&self, request: &TextViewExtendSelectionRequest) -> Result<bool, ToolkitError> {
        let img = self.get_buffer().snapshot();
        let (mut start, mut end) = (request.location, request.location);
        match request.granularity {
            TextExtendSelection::Word => {
                if start.inside_word(&img).map_err(source)? {
                    if !start.starts_word(&img).map_err(source)? { start.backward_visible_word_start(&img).map_err(source)?; }
                    if !end.ends_word(&img).map_err(source)? && !end.forward_visible_word_end(&img).map_err(source)? {
                        end.forward_to_end(&img).map_err(source)?;
                    }
                } else {
                    let mut p = start;
                    if p.backward_visible_word_start(&img).map_err(source)? { p.forward_visible_word_end(&img).map_err(source)?; }
                    if p.get_line(&img).map_err(source)? == start.get_line(&img).map_err(source)? { start = p; }
                    else { start.set_line_offset(&img, 0).map_err(source)?; }
                    let mut p = end;
                    if !p.forward_visible_word_end(&img).map_err(source)? { p.forward_to_end(&img).map_err(source)?; }
                    if p.ends_word(&img).map_err(source)? { p.backward_visible_word_start(&img).map_err(source)?; }
                    if p.get_line(&img).map_err(source)? == end.get_line(&img).map_err(source)? { end = p; }
                    else { end.forward_to_line_end(&img).map_err(source)?; }
                }
            }
            TextExtendSelection::Line => {
                if self.starts_display_line(start)? { self.backward_display_line(&mut start)?; }
                else {
                    self.backward_display_line_start(&mut start)?;
                    if !self.starts_display_line(end)? { self.forward_display_line_end(&mut end)?; }
                }
            }
        }
        request.start.set(start); request.end.set(end);
        Ok(true)
    }

    fn move_by_word(&self, count: i32, extend: bool) -> Result<(), ToolkitError> {
        self.set_cursor_visible(true)?;
        self.reset_im_context()?;
        let buffer = self.get_buffer();
        let img = buffer.snapshot();
        let insert = img.iter_at_mark(img.insert_mark()).map_err(source)?;
        let forward = (count > 0) != (self.widget().direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft);
        let mut target = insert;
        if forward { target.forward_visible_word_end(&img).map_err(source)?; }
        else { target.backward_visible_word_start(&img).map_err(source)?; }
        if target == insert {
            target = if forward { buffer.end_iter() } else { buffer.start_iter() };
        } else if target.get_line(&img).map_err(source)? != insert.get_line(&img).map_err(source)? {
            if forward { target.backward_visible_word_start(&img).map_err(source)?; }
            else { target.forward_visible_word_end(&img).map_err(source)?; }
        }
        if target != insert || (!extend && buffer.has_selection()) {
            self.move_insert(target, extend)?;
            self.reveal_cursor()?;
        }
        Ok(())
    }

    pub(crate) fn move_cursor_default(&self, step: EntryMovementStep, count: i32, extend_selection: bool) -> Result<(), ToolkitError> {
        use EntryMovementStep as S;
        if !self.get_cursor_visible() { return self.move_hidden_cursor(step, count); }
        self.reset_im_context()?;
        if matches!(step, S::Pages | S::HorizontalPages) {
            if !self.scroll_pages(step == S::Pages, count, extend_selection)? { self.error_bell()?; }
            return self.reset_cursor_blink();
        }
        let buffer = self.get_buffer();
        let img = buffer.snapshot();
        let rtl = self.widget().direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft;
        let mut insert = img.iter_at_mark(img.insert_mark()).map_err(source)?;
        let mut cancel_sel = false;
        if !extend_selection {
            let bound = img.iter_at_mark(img.selection_bound_mark()).map_err(source)?;
            let (first, last) = if bound.offset() <= insert.offset() { (bound, insert) } else { (insert, bound) };
            insert = if (count > 0) != rtl { last } else { first };
            cancel_sel = first != last;
        }
        let (mut newplace, mut leave, mut cursor_x) = (insert, None, None);
        match step {
            S::LogicalPositions if !cancel_sel => { newplace.forward_visible_cursor_positions(&img, count).map_err(source)?; }
            S::VisualPositions if !cancel_sel => { self.move_visually(&mut newplace, count)?; }
            S::Words => {
                let c = if rtl { count.saturating_neg() } else { count };
                if c < 0 { newplace.backward_visible_word_starts(&img, c.saturating_neg()).map_err(source)?; }
                else if c > 0 && !newplace.forward_visible_word_ends(&img, c).map_err(source)? {
                    newplace.forward_to_line_end(&img).map_err(source)?;
                }
            }
            S::DisplayLines => {
                let layout = self.current_navigation_layout()?;
                let x = self.virtual_cursor(&layout, insert)?[0];
                cursor_x = Some(x);
                leave = Some(if count < 0 { crate::widget::WidgetFocusDirection::Up } else { crate::widget::WidgetFocusDirection::Down });
                let mut off = newplace.offset();
                if Self::move_by_display_lines(&layout, &mut off, count)? { off = Self::display_offset_at_x(&layout, off, x)?; }
                else if count < 0 { off = layout.offset_of(img.iter_at_line(newplace.get_line(&img).map_err(source)?))?; }
                else if count > 0 { off = img.forward_to_line_end(newplace).map_err(source)?.offset(); }
                newplace = img.iter_at_offset(off as i64).map_err(source)?;
            }
            S::DisplayLineEnds => {
                let layout = self.current_navigation_layout()?;
                let (mut off, mut rem) = (newplace.offset(), count);
                if rem > 1 { rem -= 1; Self::move_by_display_lines(&layout, &mut off, rem)?; }
                else if rem < -1 { rem += 1; Self::move_by_display_lines(&layout, &mut off, rem)?; }
                if rem != 0 { off = layout.display_line_edge(off, rem > 0)?; }
                newplace = img.iter_at_offset(off as i64).map_err(source)?;
            }
            S::Paragraphs => {
                if count > 0 {
                    let mut rem = count;
                    if !newplace.ends_line(&img).map_err(source)? { newplace.forward_to_line_end(&img).map_err(source)?; rem -= 1; }
                    newplace.forward_visible_lines(&img, rem).map_err(source)?;
                    newplace.forward_to_line_end(&img).map_err(source)?;
                } else if count < 0 {
                    newplace.set_line_offset(&img, 0).map_err(source)?;
                    newplace.forward_visible_lines(&img, count).map_err(source)?;
                    newplace.set_line_offset(&img, 0).map_err(source)?;
                }
            }
            S::ParagraphEnds => {
                if count > 0 && !newplace.ends_line(&img).map_err(source)? { newplace.forward_to_line_end(&img).map_err(source)?; }
                else if count < 0 { newplace.set_line_offset(&img, 0).map_err(source)?; }
            }
            S::BufferEnds => {
                if count > 0 { newplace.forward_to_end(&img).map_err(source)?; }
                else if count < 0 { newplace = img.iter_at_offset(0).map_err(source)?; }
            }
            _ => {}
        }
        if cancel_sel { buffer.place_cursor(insert).map_err(source)?; }
        if newplace != insert {
            self.move_insert(newplace, extend_selection)?;
            self.reveal_cursor()?;
            if let Some(x) = cursor_x { self.set_virtual_cursor([Some(x), None])?; }
        } else if let Some(dir) = leave {
            if !self.widget().keynav_failed(dir)? { self.widget().move_focus(dir)?; }
        } else if !cancel_sel { self.error_bell()?; }
        self.reset_cursor_blink()
    }

    fn move_insert(&self, target: TextIter, extend: bool) -> Result<(), ToolkitError> {
        let buffer = self.get_buffer();
        if extend { buffer.move_mark(buffer.insert_mark(), target) } else { buffer.place_cursor(target) }.map_err(source)
    }

    fn virtual_cursor(&self, layout: &TextViewStyledLayout, insert: TextIter) -> Result<[f64; 2], ToolkitError> {
        let [x, y] = self.0.virtual_cursor.get().filter(|(at, _)| *at == insert).map_or([None; 2], |(_, p)| p);
        let [strong, _] = layout.cursor_locations(insert)?;
        Ok([x.unwrap_or(strong[0]), y.unwrap_or(strong[1] + strong[3] / 2.0)])
    }

    fn set_virtual_cursor(&self, position: [Option<f64>; 2]) -> Result<(), ToolkitError> {
        let buffer = self.get_buffer();
        self.0.virtual_cursor.set(Some((buffer.iter_at_mark(buffer.insert_mark()).map_err(source)?, position)));
        Ok(())
    }

    fn move_by_display_lines(layout: &TextViewStyledLayout, offset: &mut usize, count: i32) -> Result<bool, ToolkitError> {
        let end = layout.buffer.snapshot().character_count();
        let mut moved = true;
        for _ in 0..count.unsigned_abs() {
            let next = if count < 0 { layout.previous_display_line(*offset)? } else { layout.next_display_line(*offset)? };
            moved = next != *offset && next != end;
            *offset = next;
            if !moved { break; }
        }
        Ok(moved)
    }

    fn display_offset_at_x(layout: &TextViewStyledLayout, offset: usize, x: f64) -> Result<usize, ToolkitError> {
        let idx = layout.display_line_index(offset)?;
        let line = &layout.lines[idx];
        let target = layout.offset_of(layout.iter_after_position(x, line.y + line.height / 2.0)?.0)?.clamp(line.source.start, line.source.end);
        if target == line.source.end { layout.display_line_end(idx) } else { Ok(target) }
    }

    fn move_hidden_cursor(&self, step: EntryMovementStep, count: i32) -> Result<(), ToolkitError> {
        use crate::widget::WidgetFocusDirection as F;
        use EntryMovementStep as M;
        use TextViewScrollStep as S;
        let (scroll, leave) = match step {
            M::VisualPositions => (S::HorizontalSteps, Some(if count > 0 { F::Right } else { F::Left })),
            M::LogicalPositions | M::Words => (S::HorizontalSteps, None),
            M::DisplayLineEnds => (S::HorizontalEnds, None),
            M::DisplayLines => (S::Steps, Some(if count > 0 { F::Down } else { F::Up })),
            M::Paragraphs | M::ParagraphEnds => (S::Steps, None),
            M::Pages => (S::Pages, None),
            M::HorizontalPages => (S::HorizontalPages, None),
            M::BufferEnds => (S::Ends, None),
        };
        let (h, v) = (self.get_hadjustment(), self.get_vadjustment());
        let before = (h.get_value(), v.get_value());
        self.move_viewport_default(scroll, count)?;
        if let (true, Some(dir)) = (before == (h.get_target_value(), v.get_target_value()), leave) {
            if !self.widget().keynav_failed(dir)? { self.widget().move_focus(dir)?; }
        }
        Ok(())
    }

    fn scroll_pages(&self, vertical: bool, count: i32, extend_selection: bool) -> Result<bool, ToolkitError> {
        let buffer = self.get_buffer();
        let insert_mark = buffer.insert_mark();
        if self.0.pending_scroll.borrow().is_some() { self.cancel_pending_scroll(); } else { self.scroll_mark_onscreen(insert_mark)?; }
        let layout = self.current_navigation_layout()?;
        let img = buffer.snapshot();
        let old = img.iter_at_mark(insert_mark).map_err(source)?;
        let adj = if vertical { self.get_vadjustment() } else { self.get_hadjustment() };
        let val = adj.get_value();
        let at_start = count < 0 && val <= adj.get_lower() + SCROLL_LIMIT_EPSILON;
        let at_end = count > 0 && val >= adj.get_upper() - adj.get_page_size() - SCROLL_LIMIT_EPSILON;
        let target = if at_start || at_end {
            let mut t = old;
            if vertical && at_start { t = img.iter_at_offset(0).map_err(source)?; }
            else if vertical { t.forward_to_end(&img).map_err(source)?; }
            else if at_start { t.set_line_offset(&img, 0).map_err(source)?; }
            else if !t.ends_line(&img).map_err(source)? { t.forward_to_line_end(&img).map_err(source)?; }
            self.move_insert(t, extend_selection)?;
            t
        } else {
            let [mut x, mut y] = self.virtual_cursor(&layout, old)?;
            adj.set_value(val + f64::from(count) * adj.get_page_increment()).map_err(source)?;
            let moved = adj.get_value() - val;
            if vertical { y += moved; } else { x += moved; }
            let mut t = layout.iter_after_position(x, y)?.0;
            if let Some(c) = self.clamp_iter_onscreen(t)? { t = c; }
            self.move_insert(t, extend_selection)?;
            self.set_virtual_cursor([Some(x), Some(y)])?;
            t
        };
        self.scroll_mark_onscreen(insert_mark)?;
        Ok(target != old)
    }

    fn current_navigation_layout(&self) -> Result<Rc<TextViewStyledLayout>, ToolkitError> {
        let width = self.0.display.allocation().width;
        if !self.0.viewport_only.get() || width <= 0 {
            if let Ok(layout) = self.layout_snapshot() { return Ok(layout); }
        }
        if width <= 0 { return Err(source("display-line navigation requires an allocated styled body")); }
        self.styled_layout(f64::from(width))
    }

    pub(crate) fn delete_from_cursor_default(&self, kind: EntryDeleteType, count: i32) -> Result<(), ToolkitError> {
        self.reset_im_context()?;
        let (buffer, editable) = (self.get_buffer(), self.get_editable());
        if kind == EntryDeleteType::Characters && buffer.delete_selection(true, editable).map_err(source)? { return Ok(()); }
        let img = buffer.snapshot();
        let insert = img.iter_at_mark(img.insert_mark()).map_err(source)?;
        let (mut start, mut end) = (insert, insert);
        match kind {
            EntryDeleteType::Characters => { end.forward_cursor_positions(&img, count).map_err(source)?; }
            EntryDeleteType::WordEnds => {
                if count > 0 { end.forward_word_ends(&img, count).map_err(source)?; }
                else if count < 0 { start.backward_word_starts(&img, count.saturating_neg()).map_err(source)?; }
            }
            EntryDeleteType::ParagraphEnds => {
                if count > 0 {
                    let mut rem = count;
                    if end.ends_line(&img).map_err(source)? { end.forward_line(&img).map_err(source)?; rem -= 1; }
                    while rem > 0 && end.forward_to_line_end(&img).map_err(source)? { rem -= 1; }
                } else if count < 0 {
                    if start.starts_line(&img).map_err(source)? {
                        start.backward_line(&img).map_err(source)?;
                        if !end.ends_line(&img).map_err(source)? { start.forward_to_line_end(&img).map_err(source)?; }
                    } else { start.set_line_offset(&img, 0).map_err(source)?; }
                    start.backward_lines(&img, (count + 1).saturating_neg()).map_err(source)?;
                }
            }
            EntryDeleteType::Paragraphs if count > 0 => {
                start.set_line_offset(&img, 0).map_err(source)?;
                end.forward_to_line_end(&img).map_err(source)?;
                for _ in 1..count.min(img.line_count().saturating_add(1) as i32) { end.forward_to_line_end(&img).map_err(source)?; }
            }
            EntryDeleteType::Whitespace => {
                let chars: Vec<_> = img.text().chars().collect();
                let center = insert.offset();
                let first = chars[..center].iter().rposition(|c| !matches!(c, ' ' | '\t')).map_or(0, |p| p + 1);
                let last = chars[center..].iter().position(|c| !matches!(c, ' ' | '\t')).map_or(chars.len(), |p| center + p);
                start = img.iter_at_offset(first as i64).map_err(source)?;
                end = img.iter_at_offset(last as i64).map_err(source)?;
            }
            _ => {}
        }
        if start == end { return self.error_bell(); }
        if !buffer.delete_interactive(start, end, editable).map_err(source)? { self.error_bell()?; }
        self.0.virtual_cursor.set(None);
        self.reveal_cursor()
    }
}

#[derive(Clone)]
pub struct TextViewClipboardServices { pub clipboard: Clipboard, pub context: MainContext }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextViewClipboardRequestId(OwnerId);

pub struct TextViewClipboardCompletion {
    pub request: TextViewClipboardRequestId,
    pub action: TextViewAction,
    pub selection: crate::selection_data::SelectionTarget,
    pub result: Result<(), ToolkitError>,
}

struct TextViewClipboardTask { id: TextViewClipboardRequestId, request: TextBufferClipboardRequest, context: MainContext, task: TaskId }
impl Drop for TextViewClipboardTask { fn drop(&mut self) { self.request.cancel(); self.context.cancel(self.task); } }

impl TextView {
    pub fn set_clipboard_services(&self, services: Option<TextViewClipboardServices>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        drop(self.0.clipboard_services.replace(services));
        self.cancel_clipboard_requests();
        self.cancel_popup_request();
        Ok(())
    }

    fn clipboard_usable(&self, clipboard: &Clipboard) -> bool {
        if self.widget().is_destroyed() || clipboard.get_display().is_closed() { return false; }
        match self.widget().get_display() {
            Ok(d) => d == clipboard.get_display(),
            Err(ref e) if format!("{e:?}").contains("MissingWindow") || format!("{e:?}").contains("missing window") => true,
            Err(_) => false,
        }
    }

    pub fn cancel_clipboard_requests(&self) { drop(std::mem::take(&mut *self.0.clipboard_tasks.borrow_mut())); }

    fn install_primary_input(&self) -> Result<(), ToolkitError> {
        let gesture = crate::gesture::GestureMultiPress::new(&self.widget()).map_err(source)?;
        gesture.set_button(crate::gesture::GESTURE_ANY_BUTTON);
        let (weak, wg) = (self.downgrade(), gesture.downgrade());
        let handler = gesture.connect_pressed(move |press| {
            if let (Some(v), Some(g)) = (weak.upgrade(), wg.upgrade()) { let _ = v.primary_gesture_pressed(&g, press); }
        });
        *self.0.primary_input.borrow_mut() = Some(TextViewPrimaryInput { gesture, handler });
        Ok(())
    }

    fn primary_gesture_pressed(&self, gesture: &crate::gesture::Gesture, press: &crate::gesture::GesturePress) -> Result<(), ToolkitError> {
        let seq = gesture.get_current_sequence();
        let event = gesture.get_last_event(seq).ok_or_else(stale)?;
        let popup = press.count == 1 && event.triggers_context_menu();
        let button = gesture.get_current_button();
        let primary = button == crate::gdk_event::GDK_BUTTON_PRIMARY && !popup;
        if button != crate::gdk_event::GDK_BUTTON_MIDDLE && !popup && !primary { return Ok(()); }
        let widget = self.widget();
        widget.ensure_interactive()?;
        let (display, text) = (self.0.display.allocation(), self.window_area(TextViewWindowType::Text)?);
        let (x, y) = (press.position.x - f64::from(text.x) - f64::from(display.x), press.position.y - f64::from(text.y) - f64::from(display.y));
        if !(0.0..f64::from(display.width)).contains(&x) || !(0.0..f64::from(display.height)).contains(&y) { return Ok(()); }
        if primary { widget.deselect_previous_text(); }
        widget.grab_focus()?;
        gesture.set_sequence_state(seq, crate::gesture::EventSequenceState::Claimed).map_err(source)?;
        if press.count == 1 { self.reset_im_context()?; }
        if popup { return self.schedule_popup(TextViewPopupKind::Menu); }
        let (bx, by) = self.scroll_origin();
        let hit = self.current_navigation_layout()?.iter_after_position(x + f64::from(bx), y + f64::from(by))?;
        if primary {
            let extends = event.get_state().unwrap_or(0) & crate::accelerator::ACCEL_SHIFT != 0;
            self.select_from_click(hit, press.count, extends)?;
            return self.reset_cursor_blink();
        }
        if !widget.setting_boolean(crate::settings::ENABLE_PRIMARY_PASTE_SETTING, crate::settings::DEFAULT_ENABLE_PRIMARY_PASTE) { return Ok(()); }
        let cb = self.selection_clipboard().or_else(|| self.widget_clipboard(TEXT_VIEW_PRIMARY_SELECTION))
            .ok_or_else(|| source("PRIMARY transport is not configured"))?;
        self.paste_primary_at(&cb, hit.0)?;
        Ok(())
    }

    fn select_from_click(&self, (location, inside): (TextIter, bool), presses: u32, extends: bool) -> Result<(), ToolkitError> {
        let (mut insert, mut bound) = match (inside, presses) {
            (true, 2) => { let (s, e, _) = self.extend_selection(TextExtendSelection::Word, location)?; (s, e) }
            (true, 3) => { let (s, e, _) = self.extend_selection(TextExtendSelection::Line, location)?; (s, e) }
            _ => (location, location),
        };
        let buffer = self.get_buffer();
        let img = buffer.snapshot();
        if extends {
            let oi = img.iter_at_mark(img.insert_mark()).map_err(source)?;
            let ob = img.iter_at_mark(img.selection_bound_mark()).map_err(source)?;
            let (os, oe) = if oi.offset() <= ob.offset() { (oi, ob) } else { (ob, oi) };
            let cur = location.offset();
            if cur <= os.offset() || (cur < oe.offset() && oi.offset() <= ob.offset()) { bound = oe; }
            else { insert = bound; bound = os; }
        }
        buffer.select_range(insert, bound).map_err(source)
    }

    pub fn paste_primary_at(&self, clipboard: &Clipboard, position: TextIter) -> Result<Option<TextViewClipboardRequestId>, ToolkitError> {
        self.widget().ensure_interactive()?;
        if !self.widget().setting_boolean(crate::settings::ENABLE_PRIMARY_PASTE_SETTING, crate::settings::DEFAULT_ENABLE_PRIMARY_PASTE) { return Ok(None); }
        if clipboard.get_selection().name() != "PRIMARY" { return Err(invalid()); }
        let services = TextViewClipboardServices { context: clipboard.main_context(), clipboard: clipboard.clone() };
        self.schedule_clipboard_with(TextViewAction::PasteClipboard, services, Some(position)).map(Some)
    }

    pub fn schedule_clipboard(&self, action: TextViewAction) -> Result<TextViewClipboardRequestId, ToolkitError> {
        let services = self.clipboard_services().ok_or_else(|| source("clipboard transport is not configured"))?;
        self.schedule_clipboard_with(action, services, None)
    }

    fn clipboard_services(&self) -> Option<TextViewClipboardServices> {
        if let Some(s) = self.0.clipboard_services.borrow().clone() { return Some(s); }
        let clipboard = self.widget_clipboard(TEXT_VIEW_CLIPBOARD_SELECTION)?;
        Some(TextViewClipboardServices { context: clipboard.main_context(), clipboard })
    }

    fn widget_clipboard(&self, name: &str) -> Option<Clipboard> {
        self.widget().get_clipboard(crate::selection_data::SelectionTarget::new(name).ok()?).ok()
    }

    fn schedule_clipboard_with(&self, action: TextViewAction, services: TextViewClipboardServices, location: Option<TextIter>) -> Result<TextViewClipboardRequestId, ToolkitError> {
        if !self.clipboard_usable(&services.clipboard) { return Err(stale()); }
        let (buffer, editable, cb, request) = (self.get_buffer(), self.get_editable(), &services.clipboard, TextBufferClipboardRequest::new());
        let future = match action {
            TextViewAction::CopyClipboard => buffer.copy_clipboard_request(cb, &request),
            TextViewAction::CutClipboard => buffer.cut_clipboard_request(cb, editable, &request),
            TextViewAction::PasteClipboard => buffer.paste_clipboard_request(cb, location, editable, &request),
            _ => return Err(invalid()),
        };
        let (id, selection, weak) = (TextViewClipboardRequestId(OwnerId::new()), cb.get_selection(), self.downgrade());
        let task = services.context.spawn_local(async move {
            let result = future.await.map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text view: clipboard: {e:?}")));
            let Some(view) = weak.upgrade() else { return };
            let retired = {
                let mut tasks = view.0.clipboard_tasks.borrow_mut();
                tasks.iter().position(|t| t.id == id).map(|i| tasks.remove(i))
            };
            if retired.is_none() { return; }
            if result.is_ok() && action != TextViewAction::CopyClipboard { let _ = view.reveal_cursor(); }
            view.0.clipboard_completed.emit(&TextViewClipboardCompletion { request: id, action, selection, result });
        });
        self.0.clipboard_tasks.borrow_mut().push(TextViewClipboardTask { id, request, context: services.context, task });
        Ok(id)
    }

    crate::signal_methods! {
        pub connect connect_clipboard_completed(&TextViewClipboardCompletion) => [0.clipboard_completed];
    }
}

const TEXT_VIEW_POPUP_SPACING: i16 = 5;
const TEXT_VIEW_POPUP_MARGIN: i16 = 10;
const TEXT_VIEW_POPUP_ANCHOR_PADDING: f64 = 5.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextViewPopupKind { Menu, Touch }

#[derive(Clone)]
pub enum TextViewPopupContainer { Menu(crate::menu::Menu), Box(crate::widget_box::WidgetBox) }

pub struct TextViewPopup {
    pub kind: TextViewPopupKind,
    pub container: TextViewPopupContainer,
    popover: Option<crate::popover::Popover>,
}

impl TextViewPopup {
    pub fn widget(&self) -> WidgetState {
        match (&self.popover, &self.container) {
            (Some(p), _) => p.widget(),
            (None, TextViewPopupContainer::Menu(m)) => m.widget(),
            (None, TextViewPopupContainer::Box(b)) => b.widget(),
        }
    }
    pub fn close(&self) -> Result<(), ToolkitError> {
        match (&self.container, &self.popover) {
            (TextViewPopupContainer::Menu(m), _) => m.popdown().map_err(source),
            (_, Some(p)) => p.popdown().map_err(source),
            _ => Ok(()),
        }
    }
    fn show(&self) -> Result<(), ToolkitError> {
        match (&self.container, &self.popover) {
            (TextViewPopupContainer::Menu(m), _) => { m.widget().show()?; m.shell().select_first(false).map_err(source) }
            (_, Some(p)) => p.popup().map_err(source),
            _ => Ok(()),
        }
    }
}

#[derive(Clone)]
pub struct TextViewPopupRequest { pub view: TextView, pub popup: Rc<TextViewPopup>, stopped: Rc<Cell<bool>> }
impl TextViewPopupRequest { pub fn stop_emission(&self) { self.stopped.set(true); } }

#[derive(Clone, Copy)]
enum PopupAction { Cut, Copy, Paste, Delete, SelectAll, Emoji }

struct TextViewPopupTask { context: MainContext, task: TaskId }
impl Drop for TextViewPopupTask { fn drop(&mut self) { self.context.cancel(self.task); } }

pub(crate) type TextViewPopupFuture = Pin<Box<dyn Future<Output = Result<Rc<TextViewPopup>, ToolkitError>>>>;

#[derive(Clone)]
pub struct TextViewEmojiChooser {
    pub root: WidgetState,
    pub present: Rc<dyn Fn(&TextViewEmojiRequest) -> Result<(), ToolkitError>>,
}

pub struct TextViewEmojiRequest { pub view: WeakTextView, pub pointing_to: GdkRectangle }

impl TextView {
    pub fn set_emoji_chooser(&self, chooser: Option<TextViewEmojiChooser>) { drop(self.0.emoji_chooser.replace(chooser)); }
    pub fn emoji_chooser(&self) -> Option<TextViewEmojiChooser> { self.0.emoji_chooser.borrow().clone() }
    pub(crate) fn insert_emoji_default(&self) -> Result<(), ToolkitError> {
        let chooser = self.emoji_chooser().ok_or_else(|| source("emoji chooser is not configured"))?;
        if self.widget().is_ancestor(&chooser.root)? { return Ok(()); }
        let buffer = self.get_buffer();
        let mut pointing_to = self.get_iter_location(buffer.iter_at_mark(buffer.insert_mark()).map_err(source)?)?;
        (pointing_to.x, pointing_to.y) = self.buffer_to_window_coords(TextViewWindowType::Widget, pointing_to.x, pointing_to.y)?;
        (chooser.present)(&TextViewEmojiRequest { view: self.downgrade(), pointing_to })
    }
    pub fn set_populate_all(&self, value: bool) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if replace_if_changed(&mut self.0.state.borrow_mut().populate_all, value) { self.notify("populate-all"); }
        Ok(())
    }
    pub fn active_popup(&self) -> Option<Rc<TextViewPopup>> { self.0.popup.borrow().clone() }
    pub fn connect_populate_popup(&self, cb: impl Fn(&TextViewPopupRequest) + 'static) -> HandlerId { self.0.populate_popup.connect(false, cb) }
    pub fn disconnect_populate_popup(&self, h: HandlerId) -> bool { self.0.populate_popup.disconnect(h) }
    pub fn cancel_popup_request(&self) {
        self.0.popup_cancel.replace(Rc::new(Cell::new(false))).set(true);
        drop(self.0.popup_task.borrow_mut().take());
    }

    pub fn request_popup(&self, kind: TextViewPopupKind) -> Result<TextViewPopupFuture, ToolkitError> {
        self.widget().ensure_live()?;
        self.cancel_popup_request();
        let cancelled = self.0.popup_cancel.borrow().clone();
        let clipboard = self.clipboard_services().map(|s| s.clipboard).ok_or_else(|| source("popup clipboard services are not configured"))?;
        let weak = self.downgrade();
        Ok(Box::pin(async move {
            let targets = match clipboard.request_targets().await {
                Err(ref e) if e.is(ErrorKind::Unavailable) || e.has_tag("clipboard: timeout") => Vec::new(),
                t => t.map_err(source)?,
            };
            let view = weak.upgrade().filter(|_| !cancelled.get()).ok_or_else(stale)?;
            let has_text = crate::selection_data::targets_include_text(&targets, None).map_err(source)?;
            view.build_popup(kind, has_text)
        }))
    }

    pub fn schedule_popup(&self, kind: TextViewPopupKind) -> Result<(), ToolkitError> {
        let future = self.request_popup(kind)?;
        let context = self.clipboard_services().map(|s| s.context).ok_or_else(stale)?;
        let task = context.spawn_local(async move { let _ = future.await; });
        *self.0.popup_task.borrow_mut() = Some(TextViewPopupTask { context, task });
        Ok(())
    }

    fn activate_popup_action(&self, action: PopupAction) -> Result<(), ToolkitError> {
        if let Some(p) = self.active_popup() { p.close()?; }
        match action {
            PopupAction::Cut => self.emit_action(TextViewAction::CutClipboard, false),
            PopupAction::Copy => self.emit_action(TextViewAction::CopyClipboard, false),
            PopupAction::Paste => self.emit_action(TextViewAction::PasteClipboard, false),
            PopupAction::Emoji => self.emit_action(TextViewAction::InsertEmoji, false),
            PopupAction::SelectAll => self.emit_action(TextViewAction::SelectAll, true),
            PopupAction::Delete => { self.get_buffer().delete_selection(true, self.get_editable()).map_err(source)?; Ok(()) }
        }
    }

    fn build_popup(&self, kind: TextViewPopupKind, clipboard_text: bool) -> Result<Rc<TextViewPopup>, ToolkitError> {
        let buffer = self.get_buffer();
        let (img, editable) = (buffer.snapshot(), self.get_editable());
        let sel = img.selection_bounds();
        let can_insert = buffer.can_insert(img.iter_at_mark(img.insert_mark()).map_err(source)?, editable).map_err(source)?;
        let mut editable_sel = false;
        if !sel.is_empty() {
            let bounds = std::iter::once(sel.start).chain(img.tag_intervals().iter().flat_map(|i| [i.range.start, i.range.end]));
            for off in bounds {
                if sel.start <= off && off < sel.end && img.editable(img.iter_at_offset(off as i64).map_err(source)?, editable).map_err(source)? {
                    editable_sel = true; break;
                }
            }
        }
        if kind == TextViewPopupKind::Touch && !editable && sel.is_empty() {
            return Err(source("no touch selection actions are available"));
        }
        let mut items = Vec::new();
        if kind == TextViewPopupKind::Menu {
            items.extend([
                (PopupAction::Cut, "Cu_t", editable_sel), (PopupAction::Copy, "_Copy", !sel.is_empty()),
                (PopupAction::Paste, "_Paste", can_insert && clipboard_text), (PopupAction::Delete, "_Delete", editable_sel),
                (PopupAction::SelectAll, "Select _All", img.character_count() != 0),
            ]);
            if !self.get_input_hints().contains(EntryInputHints::NO_EMOJI) { items.push((PopupAction::Emoji, "Insert _Emoji", can_insert)); }
        } else {
            items.push((PopupAction::SelectAll, "Select all", sel.start != 0 || sel.end != img.character_count()));
            if editable_sel { items.push((PopupAction::Cut, "Cut", true)); }
            if !sel.is_empty() { items.push((PopupAction::Copy, "Copy", true)); }
            if can_insert { items.push((PopupAction::Paste, "Paste", clipboard_text)); }
        }
        let activate = |action| {
            let weak = self.downgrade();
            move || { if let Some(v) = weak.upgrade() { let _ = v.activate_popup_action(action); } }
        };
        let popup = if kind == TextViewPopupKind::Menu {
            let menu = crate::menu::Menu::new(&crate::menu::MenuEnvironment::default()).map_err(source)?;
            for (action, label, sensitive) in items {
                if matches!(action, PopupAction::SelectAll) {
                    let sep = crate::menu::MenuItem::new().map_err(source)?;
                    sep.widget().show()?;
                    menu.shell().append(&sep).map_err(source)?;
                }
                let item = crate::menu::MenuItem::new_with_mnemonic(label).map_err(source)?;
                item.widget().set_sensitive(sensitive)?;
                let act = activate(action);
                item.connect_activate(move |_| act());
                item.widget().show()?;
                menu.shell().append(&item).map_err(source)?;
            }
            menu.attach_to_widget(&self.widget(), None).map_err(source)?;
            TextViewPopup { kind, container: TextViewPopupContainer::Menu(menu), popover: None }
        } else {
            use crate::box_layout::BoxOrientation;
            let container = crate::widget_box::WidgetBox::new(BoxOrientation::Vertical, TEXT_VIEW_POPUP_SPACING);
            let toolbar = crate::widget_box::WidgetBox::new(BoxOrientation::Horizontal, TEXT_VIEW_POPUP_SPACING);
            for (action, label, sensitive) in items {
                let btn = crate::widget::Button::new(label);
                btn.widget().set_sensitive(sensitive)?;
                btn.set_focus_on_click(false)?;
                let act = activate(action);
                btn.connect_clicked(move |_| act())?;
                btn.widget().show()?;
                toolbar.pack_start(OwnedWidget::new(btn), false, true, 0).map_err(source)?;
            }
            for set in [WidgetState::set_margin_start, WidgetState::set_margin_end, WidgetState::set_margin_top, WidgetState::set_margin_bottom] {
                set(&container.widget(), TEXT_VIEW_POPUP_MARGIN);
            }
            toolbar.widget().show()?;
            container.pack_start(OwnedWidget::new(toolbar), false, true, 0).map_err(source)?;
            container.widget().show()?;
            let popover = crate::popover::Popover::new(Some(&self.widget())).map_err(source)?;
            popover.set_modal(false).map_err(source)?;
            popover.set_position(crate::popover::PopoverPosition::Bottom).map_err(source)?;
            popover.set_child(Some(&OwnedWidget::new(container.clone()))).map_err(source)?;
            TextViewPopup { kind, container: TextViewPopupContainer::Box(container), popover: Some(popover) }
        };
        let popup = Rc::new(popup);
        if let Some(retired) = self.0.popup.replace(Some(popup.clone())) { retired.widget().destroy(); }
        let shown = self.present_popup(&popup);
        if shown.is_err() {
            if self.0.popup.borrow().as_ref().is_some_and(|a| Rc::ptr_eq(a, &popup)) { drop(self.0.popup.take()); }
            popup.widget().destroy();
        }
        shown.map(|()| popup)
    }

    fn present_popup(&self, popup: &Rc<TextViewPopup>) -> Result<(), ToolkitError> {
        if popup.kind == TextViewPopupKind::Menu || self.get_populate_all() {
            let stopped = Rc::new(Cell::new(false));
            let req = TextViewPopupRequest { view: self.clone(), popup: popup.clone(), stopped: stopped.clone() };
            let class = self.0.class.clone();
            self.0.populate_popup.run_with(&req, stopped, || class.populate_popup_content(&req))?;
        }
        if popup.kind == TextViewPopupKind::Touch { self.position_touch_popup(popup)?; }
        popup.show()
    }

    fn position_touch_popup(&self, popup: &TextViewPopup) -> Result<(), ToolkitError> {
        let layout = self.current_navigation_layout()?;
        let img = layout.buffer.snapshot();
        let sel = img.selection_bounds();
        let mut rect = layout.iter_rectangle(img.iter_at_mark(img.insert_mark()).map_err(source)?)?;
        if rect[2] < 0.0 { rect = [rect[0] + rect[2], rect[1], -rect[2], rect[3]]; }
        if !sel.is_empty() {
            let mut it = layout.clusters.iter().filter(|c| c.source.start < sel.end && sel.start < c.source.end);
            if let Some(f) = it.next() {
                let mut e = [f.x, f.y, f.x + f.width, f.y + f.height];
                for c in it { e = [e[0].min(c.x), e[1].min(c.y), e[2].max(c.x + c.width), e[3].max(c.y + c.height)]; }
                rect = [e[0], e[1], e[2] - e[0], e[3] - e[1]];
            }
        }
        let pad = TEXT_VIEW_POPUP_ANCHOR_PADDING;
        let (dx, dy) = self.buffer_to_window_coords(TextViewWindowType::Widget, 0, 0)?;
        let r = text_view_integer_rectangle([rect[0] + f64::from(dx) - pad, rect[1] + f64::from(dy) - pad, rect[2] + pad * 2.0, rect[3] + pad * 2.0])?;
        popup.popover.as_ref().ok_or_else(invalid)?.set_pointing_to(Some(r)).map_err(source)
    }

    fn queue_gpu_caret_draw(&self) -> bool {
        if !self.0.viewport_only.get() || self.0.last_frame.borrow().is_some() || !self.0.children.borrow().is_empty() { return false; }
        let Some(buffer) = self.bound_buffer() else { return false };
        let offset = buffer.cursor_position();
        let caret = crate::editable::TextSelection { start: offset, end: offset };
        self.queue_selection_draw(caret, caret).is_ok()
    }

    fn cursor_outside(&self, top: i32, height: u32) -> bool {
        if !self.0.viewport_only.get() { return false; }
        let Ok(layout) = self.layout_snapshot() else { return false };
        let Ok(index) = layout.display_line_index(layout.buffer.cursor_position()) else { return false };
        let line = &layout.lines[index];
        let top = f64::from(top);
        line.y + line.height <= top || line.y >= top + f64::from(height)
    }

    fn blink_callback(&self) -> impl Fn(crate::cursor_blink::CursorBlinkSnapshot) + 'static {
        let weak = self.downgrade();
        move |_| {
            let Some(v) = weak.upgrade().filter(|v| !v.widget().is_destroyed()) else { return };
            if v.queue_gpu_caret_draw() || v.cursor_outside(v.scroll_origin().1, v.0.text_window_size.get().1.max(0) as u32) {
                return;
            }
            let _ = v.queue_rows_draw();
        }
    }

    pub fn set_cursor_blink_main_loop(&self, main_loop: Option<crate::context::MainLoop>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        drop(self.0.blink.take());
        self.0.blink_explicit.set(main_loop.is_some());
        if let Some(ml) = main_loop {
            *self.0.blink.borrow_mut() = Some(crate::cursor_blink::CursorBlink::new(ml, self.blink_callback()));
        }
        self.refresh_cursor_blink()
    }

    pub(crate) fn bind_cursor_blink_service(&self, service: crate::context::WeakRuntimeTimingService) -> Result<(), ToolkitError> {
        if self.0.blink_explicit.get() { return Ok(()); }
        let same = self.0.blink.borrow().as_ref().is_some_and(|b| b.timing_service().same_service(&service));
        if !same {
            drop(self.0.blink.take());
            *self.0.blink.borrow_mut() = Some(crate::cursor_blink::CursorBlink::with_service(service, self.blink_callback()));
        }
        self.refresh_cursor_blink()
    }

    fn cursor_policy(&self) -> Result<(crate::cursor_blink::CursorBlinkPolicy, bool), ToolkitError> {
        use crate::settings::SettingValue;
        let settings = self.widget().bound_settings()?;
        let setting = |name| settings.as_ref().map(|s| s.get(name)).transpose().map_err(source);
        let boolean = |name, default| match setting(name)? { Some(SettingValue::Boolean(v)) => Ok(v), None => Ok(default), _ => Err(invalid()) };
        let integer = |name, default| match setting(name)? {
            Some(SettingValue::Integer(v)) => u64::try_from(v).map_err(|_| invalid()),
            None => Ok(default),
            _ => Err(invalid()),
        };
        Ok((
            crate::cursor_blink::CursorBlinkPolicy {
                enabled: boolean("gtk-cursor-blink", true)?,
                cycle_milliseconds: integer("gtk-cursor-blink-time", crate::cursor_blink::DEFAULT_CURSOR_BLINK_TIME_MS)?,
                timeout_seconds: integer("gtk-cursor-blink-timeout", crate::cursor_blink::DEFAULT_CURSOR_BLINK_TIMEOUT_SECONDS)?,
            },
            boolean("gtk-keynav-use-caret", false)?,
        ))
    }

    fn refresh_cursor_blink(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let (policy, caret) = self.cursor_policy()?;
        let gate = match self.bound_buffer() {
            Some(buffer) => {
                let img = buffer.snapshot();
                let insert = img.iter_at_mark(img.insert_mark()).map_err(source)?;
                crate::cursor_blink::CursorBlinkGate {
                    visible: self.insertion_cursor_requested(&img, caret),
                    editable: self.get_editable() && img.editable(insert, self.get_editable()).map_err(source)?,
                }
            }
            None => crate::cursor_blink::CursorBlinkGate { visible: false, editable: self.get_editable() },
        };
        match self.0.blink.borrow().clone() {
            Some(blink) => blink.check(policy, gate).map_err(source),
            None => Ok(()),
        }
    }

    fn insertion_cursor_requested(&self, image: &crate::text_buffer::TextBufferSnapshot, caret: bool) -> bool {
        (caret || self.get_cursor_visible()) && self.widget().has_focus()
            && image.selection_bounds().is_empty() && image.mark(image.insert_mark()).is_ok_and(|m| m.visible)
    }

    fn cursor_phase_visible(&self) -> bool {
        let Ok((_, caret)) = self.cursor_policy() else { return false };
        let requested = self.0.state.borrow().buffer.as_ref().is_some_and(|b| self.insertion_cursor_requested(&b.buffer.snapshot(), caret));
        requested && self.0.blink.borrow().as_ref().is_none_or(|b| b.snapshot().visible)
    }

    pub fn reset_cursor_blink(&self) -> Result<(), ToolkitError> {
        self.refresh_cursor_blink()?;
        match self.0.blink.borrow().clone() { Some(b) => b.reset().map_err(source), None => Ok(()) }
    }
}

#[cfg(test)]
mod key_binding_tests {
    use super::*;
    use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_SHIFT};

    #[test]
    fn alt_arrows_move_and_extend_by_word() {
        let view = TextView::new().unwrap();
        let buffer = view.get_buffer();
        buffer.set_text("one  café").unwrap();
        buffer.place_cursor(buffer.start_iter()).unwrap();
        let key = |symbol, mods| view.key_pressed(symbol, mods).unwrap().unwrap();
        key(0xff53, ACCEL_ALT);
        assert_eq!(buffer.cursor_position(), 3);
        key(0xff53, ACCEL_ALT | ACCEL_SHIFT);
        let selection = buffer.selection_bounds();
        assert_eq!((selection.start, selection.end), (3, 9));
        buffer.place_cursor(buffer.end_iter()).unwrap();
        key(0xff51, ACCEL_ALT);
        assert_eq!(buffer.cursor_position(), 5);
        key(0xff51, ACCEL_CONTROL);
        assert_eq!(buffer.cursor_position(), 0);
        view.set_editable(false).unwrap();
        view.set_cursor_visible(false).unwrap();
        assert!(view.key_pressed(0xff52, ACCEL_ALT).is_none());
        assert!(!view.get_cursor_visible());
        key(0xff53, ACCEL_ALT | ACCEL_SHIFT);
        assert!(view.get_cursor_visible());
        assert!(!view.get_editable());
        assert_eq!(buffer.selection_bounds().end, 3);
        assert!(view.key_pressed(0xff53, ACCEL_ALT | ACCEL_CONTROL).is_none());
    }

    #[test]
    fn held_alt_arrows_land_on_near_word_edges_across_lines() {
        let view = TextView::new().unwrap();
        let buffer = view.get_buffer();
        buffer.set_text("one café!  \r\n\n  \n  next word").unwrap();
        let start = buffer.iter_at_line(3).offset() + 2;
        buffer.place_cursor(buffer.iter_at_offset(start as i64).unwrap()).unwrap();
        for expected in [8, 4, 0, 0] {
            view.key_pressed(0xff51, ACCEL_ALT).unwrap().unwrap();
            assert_eq!(buffer.cursor_position(), expected);
        }
        for expected in [3, 8, start, start + 4, start + 9, start + 9] {
            view.key_pressed(0xff53, ACCEL_ALT | ACCEL_SHIFT).unwrap().unwrap();
            assert_eq!(buffer.cursor_position(), expected);
            assert_eq!(buffer.selection_bounds().start, 0);
        }
    }

    #[test]
    fn zoom_is_local_even_for_read_only_views_of_a_shared_buffer() {
        let view = TextView::new().unwrap();
        let other = TextView::new().unwrap();
        let buffer = view.get_buffer();
        buffer.set_text("hello").unwrap();
        other.set_buffer(Some(buffer.clone())).unwrap();
        view.set_editable(false).unwrap();
        let key = |symbol, mods| view.key_pressed(symbol, mods).unwrap().unwrap();
        key(0x2b, ACCEL_CONTROL | ACCEL_SHIFT);
        key(0x3d, ACCEL_CONTROL);
        key(0xffab, ACCEL_CONTROL);
        assert_eq!(view.get_zoom(), 130);
        assert_eq!(view.base_attributes().font_scale, 1.3);
        assert_eq!(other.get_zoom(), 100);
        key(0x2d, ACCEL_CONTROL);
        key(0xffad, ACCEL_CONTROL);
        assert_eq!(view.get_zoom(), 110);
        key(0x30, ACCEL_CONTROL);
        assert_eq!(view.get_zoom(), 100);
        assert!(view.key_pressed(0x2b, 0).is_none());
        assert!(view.key_pressed(0x2d, ACCEL_CONTROL | ACCEL_ALT).is_none());
        view.set_zoom(400);
        key(0x2b, ACCEL_CONTROL);
        assert_eq!(view.get_zoom(), 400);
        view.set_zoom(0);
        assert_eq!(view.get_zoom(), 25);
        assert_eq!(buffer.text(), "hello");
    }
}

#[test]
fn blank_clicks_collapse_a_read_only_selection() {
    let view = TextView::new().unwrap();
    view.set_editable(false).unwrap();
    view.set_cursor_visible(false).unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("Agent ready.").unwrap();
    let layout = view.styled_layout(320.0).unwrap();
    let below = layout.iter_after_position(30., 200.).unwrap();
    assert_eq!(below, (buffer.end_iter(), false));
    for count in 1..=3 {
        buffer.select_range(buffer.end_iter(), buffer.start_iter()).unwrap();
        view.select_from_click(below, count, false).unwrap();
        assert!(!buffer.has_selection());
    }
    view.select_from_click((buffer.start_iter(), true), 1, true).unwrap();
    assert!(buffer.has_selection());
}

#[test]
fn clicking_another_text_field_preserves_the_insertion_point() {
    let window = crate::window::Window::new();
    let fields = crate::widget_box::WidgetBox::new(crate::box_layout::BoxOrientation::Vertical, 0);
    let view = TextView::new().unwrap();
    let entry = crate::entry::Entry::new("find").unwrap();
    let first = OwnedWidget::new(view.clone());
    let second = OwnedWidget::new(entry.clone());
    fields.add(first.clone()).unwrap();
    fields.add(second.clone()).unwrap();
    window.set_child(Some(&OwnedWidget::new(fields))).unwrap();

    let buffer = view.get_buffer();
    buffer.set_text("Agent ready.").unwrap();
    window.set_focus(Some(&first)).unwrap();
    let insert = buffer.iter_at_offset(6).unwrap();
    buffer.select_range(insert, buffer.end_iter()).unwrap();
    view.widget().deselect_previous_text();
    assert!(buffer.has_selection());
    entry.widget().deselect_previous_text();
    assert!(!buffer.has_selection());
    assert_eq!(buffer.iter_at_mark(buffer.insert_mark()).unwrap(), insert);

    window.set_focus(Some(&second)).unwrap();
    entry.editable().select_region(4, Some(1));
    view.widget().deselect_previous_text();
    assert!(entry.editable().selection_bounds().is_empty());
    assert_eq!(entry.editable().get_position(), 1);
}

#[test]
fn editor_width_change_only_reuses_width_independent_layout() {
    let view = TextView::new().unwrap();
    view.set_monospace(true).unwrap();
    view.set_wrap_mode(TextAttributeWrap::None).unwrap();
    view.set_viewport_only(true);
    view.get_buffer().set_text("some long source code here").unwrap();
    let wide = view.styled_layout(640.0).unwrap();
    assert!(Rc::ptr_eq(&wide, &view.styled_layout(80.0).unwrap()));
    // Force a fresh viewport through the paragraph cache at its new width.
    view.0.styled_layout.take();
    let narrow = view.styled_layout(80.0).unwrap();
    assert!(Rc::ptr_eq(&wide.row_tokens[0].1, &narrow.row_tokens[0].1));
    view.set_wrap_mode(TextAttributeWrap::WordCharacter).unwrap();
    let wrapped = view.styled_layout(640.0).unwrap();
    assert!(!Rc::ptr_eq(&wrapped, &view.styled_layout(80.0).unwrap()));
    view.set_wrap_mode(TextAttributeWrap::None).unwrap();
    view.set_justification(TextJustification::Center).unwrap();
    let centered = view.styled_layout(640.0).unwrap();
    assert!(!Rc::ptr_eq(&centered, &view.styled_layout(80.0).unwrap()));
}

#[test]
fn viewport_drag_reuses_wrapped_rows_and_recolors_utf8_glyphs() {
    let view = TextView::new().unwrap();
    view.set_viewport_only(true);
    view.set_wrap_mode(TextAttributeWrap::WordCharacter)
        .unwrap();
    let buffer = view.get_buffer();
    buffer
        .set_text("aébc\n\nwrapped text in the transcript with several words")
        .unwrap();
    let layout = view.styled_layout(96.0).unwrap();
    assert!(layout.lines.len() > 3);
    // The default headless theme can use the same foreground for both states.
    let mut services = view.derived_render_services().unwrap();
    services.selection_foreground = crate::color::GdkRgba::new(0.87, 0.13, 0.23, 1.0)
        .to_profiled(crate::color::RgbProfile::Srgb)
        .unwrap();
    for (end, anchor) in [(2, 1), (1, 2), (8, 1), (1, 8), (1, 1)] {
        buffer
            .select_range(
                buffer.iter_at_offset(end).unwrap(),
                buffer.iter_at_offset(anchor).unwrap(),
            )
            .unwrap();
        assert!(Rc::ptr_eq(&layout, &view.styled_layout(96.0).unwrap()));
        let fills = layout.vector_fills(&view, &services).unwrap();
        let selected = fills
            .iter()
            .filter(|f| f.color == services.selection_background)
            .count();
        let range = buffer.selection_bounds();
        let rows = layout.display_line_index(range.end).unwrap()
            - layout.display_line_index(range.start).unwrap();
        assert_eq!(selected, if end == anchor { 0 } else { rows + 1 });
        assert_eq!(
            fills
                .iter()
                .any(|f| f.color == services.selection_foreground),
            end != anchor
        );
    }
    buffer.set_text("changed").unwrap();
    assert!(!Rc::ptr_eq(&layout, &view.styled_layout(96.0).unwrap()));
}

#[test]
fn wide_gpu_selection_and_caret_after_buffer_restore_use_solid_rects() {
    use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
    use crate::geometry::PixelDimensions;
    use crate::gpu::{GpuDrawList, GpuDrawOp};
    use crate::scaling::ScaleFactor;
    use crate::surface::{CpuSurface, RgbaPixel};
    use crate::widget::WidgetDrawContext;

    let view = TextView::new().unwrap();
    view.set_viewport_only(true);
    view.get_buffer().set_text("replacement").unwrap();
    let buffer = TextBuffer::new();
    buffer.set_text("MAX_CHUNK = 24_000\n\n# Wiki constants\nINVALID_PAGE = 1").unwrap();
    view.set_buffer(Some(buffer.clone())).unwrap();
    let mut services = view.derived_render_services().unwrap();
    let blue = RgbaPixel::new(191, 214, 251, 255);
    services.selection_background = crate::color::ProfiledColor::from_pixel(
        blue, crate::color::RgbProfile::Srgb,
    );
    view.set_render_services(Some(Rc::new(services))).unwrap();

    let bounds = PixelDimensions::new(1300, 120).unwrap().bounds();
    let phys = PixelDimensions::new(2600, 240).unwrap();
    let target = Rc::new(RefCell::new(CpuSurface::new(phys, RgbaPixel::TRANSPARENT).unwrap()));
    let list = Rc::new(RefCell::new(GpuDrawList::new(2600, 240, phys.bounds())));
    let ctx = WidgetDrawContext::new(target, bounds)
        .with_scale(ScaleFactor::new(2, 1).unwrap()).unwrap()
        .with_direct_surface(true).with_gpu_list(list.clone());
    for (end, anchor) in [(45, 2), (2, 45)] {
        buffer.select_range(buffer.iter_at_offset(end).unwrap(), buffer.iter_at_offset(anchor).unwrap()).unwrap();
        list.borrow_mut().ops.clear();
        assert!(view.draw_text_viewport(&ctx, bounds).unwrap());
        let ops = &list.borrow().ops;
        assert!(ops.iter().any(|op| matches!(op, GpuDrawOp::GlyphQuad { .. })));
        assert!(!ops.iter().any(|op| matches!(op, GpuDrawOp::ImageQuad { .. })));
        let bands = ops.iter().filter(|op| matches!(op, GpuDrawOp::FillRect { color, .. } if *color == blue)).count();
        assert_eq!(bands, 4);
    }

    let mut focus = GdkEvent::new(GdkEventType::FocusChange);
    focus.set_payload(GdkEventPayload::Focus { in_: true }).unwrap();
    view.widget().send_focus_change(&focus, true);
    buffer.place_cursor(buffer.iter_at_offset(1).unwrap()).unwrap();
    list.borrow_mut().ops.clear();
    assert!(view.draw_text_viewport(&ctx, bounds).unwrap());
    let ops = &list.borrow().ops;
    assert!(!ops.iter().any(|op| matches!(op, GpuDrawOp::ImageQuad { .. })));
    assert!(ops.iter().any(|op| matches!(op,
        GpuDrawOp::FillRect { rect, .. } if rect.width() == 2 && rect.height() > 2
    )));
}

#[test]
fn horizontal_scroll_only_damages_occupied_rows() {
    let view = TextView::new().unwrap();
    view.set_wrap_mode(TextAttributeWrap::None).unwrap();
    view.set_viewport_only(true);
    view.get_buffer().set_text(&"abc".repeat(200)).unwrap();
    let layout = view.layout_rows(480.0, 0, 400, None).unwrap();
    let rows = view.frame_rows(&layout, 0, 400).unwrap();
    let (start, end) = rows[0].band(0, 400).unwrap();
    assert!(end < 400);
    assert_eq!(changed_bands(&rows, &rows, (0, 0), (18, 0), 400), [(start, end - start)]);
    assert!(changed_bands(&rows, &rows, (18, 0), (18, 0), 400).is_empty());
}

#[test]
fn editing_one_line_keeps_the_rows_above_and_below() {
    let view = TextView::new().unwrap();
    view.set_monospace(true).unwrap();
    view.set_wrap_mode(TextAttributeWrap::None).unwrap();
    view.set_viewport_only(true);
    let buffer = view.get_buffer();
    buffer.set_text("first\nsecond\nthird").unwrap();
    let rows = || {
        let layout = view.layout_rows(480.0, 0, 400, None).unwrap();
        view.frame_rows(&layout, 0, 400).unwrap()
    };
    let initial = rows();
    let at = buffer.iter_at_line_offset(1, 3);
    let end = buffer.replace(at, at, "é").unwrap();
    let edited = rows();
    let (start, bottom) = initial[1].band(0, 400).unwrap();
    let expected = [(start, bottom - start)];
    assert_eq!(changed_bands(&initial, &edited, (0, 0), (0, 0), 400), expected);
    buffer.replace(buffer.iter_at_line_offset(1, 3), end, "").unwrap();
    assert_eq!(changed_bands(&edited, &rows(), (0, 0), (0, 0), 400), expected);
}

#[test]
fn reflow_and_deletion_cover_both_old_and_new_rows() {
    let view = TextView::new().unwrap();
    view.set_viewport_only(true);
    view.set_wrap_mode(TextAttributeWrap::WordCharacter).unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("first\nmid\nlast").unwrap();
    let rows = || {
        let layout = view.layout_rows(100.0, 0, 500, None).unwrap();
        view.frame_rows(&layout, 0, 500).unwrap()
    };
    let initial = rows();
    let at = buffer.iter_at_line(1);
    buffer.replace(at, at, "more words to force a second line ").unwrap();
    let wrapped = rows();
    assert!(wrapped[2].end > initial[2].end);
    let start = initial[1].band(0, 500).unwrap().0;
    let bottom = wrapped[2].band(0, 500).unwrap().1;
    let expected = [(start, bottom - start)];
    assert_eq!(changed_bands(&initial, &wrapped, (0, 0), (0, 0), 500), expected);
    buffer.replace(buffer.iter_at_line(1), buffer.iter_at_line(2), "").unwrap();
    assert_eq!(changed_bands(&wrapped, &rows(), (0, 0), (0, 0), 500), expected);
}

#[test]
fn insertion_caret_has_solid_pixel_edges_at_each_position() {
    use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};

    let view = TextView::new().unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("def is_wiki(link):\n\n").unwrap();
    let mut focus = GdkEvent::new(GdkEventType::FocusChange);
    focus.set_payload(GdkEventPayload::Focus { in_: true }).unwrap();
    view.widget().send_focus_change(&focus, true);
    let services = view.derived_render_services().unwrap();

    for offset in 0..=buffer.end_iter().offset() {
        let pos = buffer.iter_at_offset(offset as i64).unwrap();
        buffer.place_cursor(pos).unwrap();
        let layout = view.styled_layout(480.0).unwrap();
        let x = layout.cursor_locations(pos).unwrap()[0][0];
        let fills = layout.vector_fills(&view, &services).unwrap();
        let stem = fills.last().unwrap().path.bounds().unwrap();
        assert_eq!(stem.minimum().x(), x.round());
        assert!(stem.maximum().x() >= stem.minimum().x() + 1.0);
    }
}
