//! Module: hex_toolkit.window
//! Purpose: Own window content, custom titlebars, focus/default/key routing, native X11/Wayland adapters, and offscreen rendering.
//! Architecture: WidgetObject slots claim their children and publish copy-on-write composition
//! snapshots; HeaderBar titles sync both ways; default/focus activation selects weak bodies.
//! With environment native services a shown or realized window creates, binds and presents its
//! own native window, allocated at GTK's configure request and resized by layout (move_resize).

use crate::accelerator::{
    ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_MODIFIER_MASK,
    ACCEL_SHIFT, ACCEL_SUPER, AcceleratorGroup, AcceleratorKey, AcceleratorPhysicalLookup,
    AcceleratorPolicy, AcceleratorTarget,
};
use crate::application::{Application, ApplicationInner, WeakApplication};
use crate::context::{
    EventRuntime, MainContext, MainLoop, MainSourceId, RuntimeTimer, TaskId, WeakEventRuntime,
    WeakMainContext,
};
use crate::dmabuf::{DmabufCapabilities, DmabufFrame};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame_pacing::{GdkFrameClock, GdkFramePhase};
use crate::gdk_cairo::GdkRasterSurface;
use crate::gdk_desktop::{GdkCursor, GdkCursorTheme, GdkCursorType, GdkMonitor, GdkNativeDisplay, GdkNativeScreen, GdkVisual};
use crate::gdk_device::{GdkDeviceType, GdkDeviceWindow, GdkInputSource};
use crate::gdk_event::{
    GDK_BUTTON_MIDDLE, GDK_BUTTON_PRIMARY, GDK_BUTTON_SECONDARY, GdkEvent, GdkEventMask,
    GdkEventPayload, GdkEventType, GdkEventWindow,
};
use crate::gdk_keymap::GdkKeymap;
use crate::gdk_window::{
    GDK_WINDOW_STATE_FOCUSED, GDK_WINDOW_STATE_FULLSCREEN, GDK_WINDOW_STATE_MAXIMIZED,
    GDK_WINDOW_STATE_WITHDRAWN, GdkGeometryHints, GdkGravity, GdkNativeWindowCreated, GdkWindow,
    GdkWindowDisplay, GdkWindowState, GdkWindowTypeHint,
};
use crate::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use crate::gpu::{GpuBackendKind, GpuDeviceInfo, GpuPreference, RendererDiagnostics};
use crate::header_bar::{HeaderBar, HeaderBarChangeKind, WeakHeaderBar};
use crate::icon_theme::{IconLookupFlags, IconTheme};
use crate::identity::OwnerId;
use crate::image::ImagePixels;
use crate::menu::{
    CheckMenuItem, Menu, MenuBar, MenuDetach, MenuEnvironment, MenuItem, MenuNativePopup,
    MenuNativePopupAnchor, SeparatorMenuItem, WeakMenu,
};
use crate::popover::{Popover, PopoverPosition, WeakPopover};
use crate::scaling::ScaleFactor;
use crate::settings::SettingValue;
use crate::signal::{HandlerId, Signal};
use crate::surface::{CpuSurface, RgbaPixel};
use crate::widget::{
    Button, WeakButton, WeakWidgetState, WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext,
    WidgetError, WidgetEvent, WidgetFocusDirection, WidgetFocusRequest, WidgetNativeClassFuture,
    WidgetNativeLifecycleKind, WidgetState, WidgetStateFlags,
};
use crate::widget_layout::{
    Requisition, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis,
    WidgetLayoutDirection,
};
use crate::widget_object::{OwnedWidget, WeakOwnedWidget, WidgetObject};
use crate::window_group::{WindowEnvironment, WindowGroup, WindowNativeServices};
use crate::x11::{
    X11_KEYBOARD_DRAG_BUTTON, X11EventKind, X11EventMask, X11FocusTime, X11NormalSizeHints,
    X11PeerWindow, X11ResizeEdge, X11WindowGeometry, X11WindowMapState, X11WmStateHint,
};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const UNSET_WINDOW_DEFAULT_SIZE: i32 = -1;
const WINDOW_GEOMETRY_RADIX: i32 = 10;
const WINDOW_GEOMETRY_AXES: usize = 2;
const WINDOW_SLOT_COUNT: usize = 2;
const WINDOW_EMPTY_CONTENT_NATURAL: i32 = 200;
const WINDOW_MNEMONIC_DELAY_MILLISECONDS: u64 = 300;
const WINDOW_ACTION_EXTRA_MODIFIERS: u32 = ACCEL_SUPER | ACCEL_HYPER | ACCEL_META | ACCEL_MOD4;
const WINDOW_ACTIVATE_FOCUS_KEYS: [u32; 2] = [0x20, 0xff80];
const WINDOW_ACTIVATE_DEFAULT_KEYS: [u32; 3] = [0xff0d, 0xfe34, 0xff8d];
const WINDOW_TAB_KEYS: [u32; 2] = [0xff09, 0xff89];
const WINDOW_ISO_LEFT_TAB_KEY: u32 = 0xfe20;
const WINDOW_ARROW_KEYS: [(u32, WidgetFocusDirection); 8] = [
    (0xff51, WidgetFocusDirection::Left), (0xff52, WidgetFocusDirection::Up),
    (0xff53, WidgetFocusDirection::Right), (0xff54, WidgetFocusDirection::Down),
    (0xff96, WidgetFocusDirection::Left), (0xff97, WidgetFocusDirection::Up),
    (0xff98, WidgetFocusDirection::Right), (0xff99, WidgetFocusDirection::Down),
];
const WINDOW_MENU_BAR_ACCEL_SETTING: &str = "gtk-menu-bar-accel";
const WINDOW_MENU_BAR_ACCEL_DEFAULT: &str = "F10";
const WINDOW_CSD_STYLE_CLASS: &str = "csd";
const CSD_CORNER_RADIUS: f64 = crate::window_chrome::CLASSIC_CORNER_RADIUS_PX;
const WINDOW_SOLID_CSD_STYLE_CLASS: &str = "solid-csd";
const WINDOW_DEFAULT_DECORATION_CLASS: &str = "default-decoration";
const WINDOW_TITLEBAR_STYLE_CLASS: &str = "titlebar";
const WINDOW_ICON_FALLBACK_SIZE: u32 = 48;
const WINDOW_STARTUP_TIME_MARKER: &str = "_TIME";

fn win_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Window, kind, msg)
}
fn win_fmt(kind: ErrorKind, prefix: &str, err: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Window, kind, format!("{prefix}: {err:?}"))
}
fn stale_err() -> ToolkitError { win_err(ErrorKind::Stale, "window native: stale") }
fn rejected_err() -> ToolkitError { win_err(ErrorKind::InvalidArgument, "window native: rejected") }
fn wrong_prop_err() -> ToolkitError { win_err(ErrorKind::InvalidProperty, "window native: wrong property") }
fn widget_unavail() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable")
}
fn native_stale() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation")
}
fn invalid_req() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowControlRequest { Close, Minimize, Maximize, Restore }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WindowType { #[default] Toplevel, Popup }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WindowPosition { #[default] None, Center, Mouse, CenterAlways, CenterOnParent }

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WindowWmClass {
    pub name: Option<Arc<str>>,
    pub class: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WindowGeometrySpec {
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub from_right: bool,
    pub from_bottom: bool,
}

fn read_geometry_int(bytes: &[u8], index: &mut usize) -> i32 {
    let neg = match bytes.get(*index) {
        Some(b'+') => { *index += 1; false }
        Some(b'-') => { *index += 1; true }
        _ => false,
    };
    let mut val = 0_i32;
    while let Some(b @ b'0'..=b'9') = bytes.get(*index).copied() {
        val = val.wrapping_mul(WINDOW_GEOMETRY_RADIX).wrapping_add(i32::from(b - b'0'));
        *index += 1;
    }
    if neg { val.wrapping_neg() } else { val }
}

impl WindowGeometrySpec {
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        let mut i = usize::from(bytes.first() == Some(&b'='));
        let mut res = Self::default();
        let field = |i: &mut usize| { let s = *i; let v = read_geometry_int(bytes, i); (*i != s).then_some(v) };
        if !matches!(bytes.get(i), Some(b'+' | b'-' | b'x')) { res.width = Some(field(&mut i)?); }
        if matches!(bytes.get(i), Some(b'x' | b'X')) { i += 1; res.height = Some(field(&mut i)?); }
        for axis in 0..WINDOW_GEOMETRY_AXES {
            let Some(sign @ (b'+' | b'-')) = bytes.get(i).copied() else { break; };
            i += 1;
            let neg = sign == b'-';
            let v = field(&mut i)?;
            let v = if neg { v.wrapping_neg() } else { v };
            if axis == 0 { res.x = Some(v); res.from_right = neg; } else { res.y = Some(v); res.from_bottom = neg; }
        }
        (i == bytes.len() && res != Self::default()).then_some(res)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowSlot { Titlebar, Content }
impl WindowSlot {
    fn index(self) -> usize { match self { Self::Titlebar => 0, Self::Content => 1 } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowDefaultSize { pub width: i32, pub height: i32 }
impl Default for WindowDefaultSize {
    fn default() -> Self { Self { width: UNSET_WINDOW_DEFAULT_SIZE, height: UNSET_WINDOW_DEFAULT_SIZE } }
}

#[derive(Clone)]
pub struct WindowPropertyNotification { pub name: &'static str }

#[derive(Clone)]
pub struct WindowChildSnapshot { pub object: OwnedWidget, pub widget: WidgetState }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowDefaultButtonId(u64);
pub type WindowDefaultId = WindowDefaultButtonId;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowFocusId(u64);

#[derive(Clone)]
pub enum WindowDefaultTarget { Widget(OwnedWidget), Button(Button) }

impl WindowDefaultTarget {
    pub fn widget_state(&self) -> WidgetState {
        match self { Self::Widget(o) => o.widget_state(), Self::Button(b) => b.widget().clone() }
    }
    pub fn as_button(&self) -> Option<Button> {
        match self { Self::Widget(o) => o.downcast_ref::<Button>().cloned(), Self::Button(b) => Some(b.clone()) }
    }
    fn downgrade(&self) -> WeakDefaultTarget {
        match self { Self::Widget(o) => WeakDefaultTarget::Widget(o.downgrade()), Self::Button(b) => WeakDefaultTarget::Button(b.downgrade()) }
    }
}

#[derive(Clone)]
enum WeakDefaultTarget { Widget(WeakOwnedWidget), Button(WeakButton) }

fn current_body(object: &WeakOwnedWidget) -> Option<OwnedWidget> {
    object.capture_current_body().ok().flatten()
}

macro_rules! impl_id_binding {
    ($ty:ident) => {
        impl fmt::Debug for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($ty)).field("id", &self.id).finish_non_exhaustive()
            }
        }
        impl PartialEq for $ty { fn eq(&self, other: &Self) -> bool { self.id == other.id } }
        impl Eq for $ty {}
    };
}

#[derive(Clone)]
pub struct WindowDefaultBinding { id: WindowDefaultId, target: WeakDefaultTarget, descendant: bool }
impl_id_binding!(WindowDefaultBinding);

impl WindowDefaultBinding {
    pub fn id(&self) -> WindowDefaultId { self.id }
    pub fn target(&self) -> Option<WindowDefaultTarget> {
        match &self.target {
            WeakDefaultTarget::Widget(o) => current_body(o).map(WindowDefaultTarget::Widget),
            WeakDefaultTarget::Button(b) => b.upgrade().map(WindowDefaultTarget::Button),
        }
    }
    pub fn widget_state(&self) -> Option<WidgetState> {
        match &self.target {
            WeakDefaultTarget::Widget(o) => o.base_state(),
            WeakDefaultTarget::Button(b) => b.upgrade().map(|b| b.widget().clone()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowDefaultButtonBinding { binding: WindowDefaultBinding }
impl WindowDefaultButtonBinding {
    pub fn id(&self) -> WindowDefaultButtonId { self.binding.id }
    pub fn target(&self) -> Option<Button> { self.binding.target()?.as_button() }
}

#[derive(Clone)]
pub struct WindowFocusBinding { id: WindowFocusId, target: WeakOwnedWidget }
impl_id_binding!(WindowFocusBinding);

impl WindowFocusBinding {
    pub fn id(&self) -> WindowFocusId { self.id }
    pub fn target(&self) -> Option<OwnedWidget> { current_body(&self.target) }
    pub fn widget_state(&self) -> Option<WidgetState> { self.target.base_state() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowActivationKind { Default, Focus }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum DefaultGate { #[default] Open, Running, Panicked }

struct DefaultGateGuard<'a>(&'a Cell<DefaultGate>);
impl Drop for DefaultGateGuard<'_> {
    fn drop(&mut self) {
        self.0.set(if std::thread::panicking() { DefaultGate::Panicked } else { DefaultGate::Open });
    }
}

#[derive(Clone)]
pub struct WindowFocusRequest { pub window: Window, pub target: Option<OwnedWidget> }

#[derive(Clone)]
pub struct WindowSnapshot {
    pub default_size: WindowDefaultSize,
    pub resizable: bool,
    pub deletable: bool,
    pub accept_focus: bool,
    pub decorated: bool,
    pub default_widget: Option<WindowDefaultBinding>,
    pub focus: Option<WindowFocusBinding>,
    pub title: Option<Arc<str>>,
    pub titlebar: Option<WindowChildSnapshot>,
    pub content: Option<WindowChildSnapshot>,
}

impl WindowSnapshot {
    pub fn child(&self, slot: WindowSlot) -> Option<&WindowChildSnapshot> {
        match slot { WindowSlot::Titlebar => self.titlebar.as_ref(), WindowSlot::Content => self.content.as_ref() }
    }
    pub fn client_decorations_requested(&self) -> bool { self.titlebar.is_some() }
    fn set_child(&mut self, slot: WindowSlot, child: Option<WindowChildSnapshot>) {
        match slot { WindowSlot::Titlebar => self.titlebar = child, WindowSlot::Content => self.content = child }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowChangeKind {
    Title, DefaultSize, Resizable, Deletable, AcceptFocus, Decorated, DefaultButton, Focus,
    Slot(WindowSlot), ChildState(WindowSlot), BaseState, Invalidated, Destroyed,
}

#[derive(Clone)]
pub struct WindowChange { pub kind: WindowChangeKind, pub before: Rc<WindowSnapshot>, pub after: Rc<WindowSnapshot> }
impl fmt::Debug for WindowChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WindowChange").field("kind", &self.kind).finish_non_exhaustive()
    }
}

struct TitlebarHook { source: WeakHeaderBar, handler: HandlerId }
impl TitlebarHook {
    fn disconnect(self) {
        if let Some(h) = self.source.upgrade() { h.disconnect_changed(self.handler); }
    }
}

struct State {
    snapshot: Rc<WindowSnapshot>,
    handlers: [Option<HandlerId>; WINDOW_SLOT_COUNT],
    titlebar_hook: Option<TitlebarHook>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            snapshot: Rc::new(WindowSnapshot {
                default_size: WindowDefaultSize::default(),
                resizable: true, deletable: true, accept_focus: true, decorated: true,
                default_widget: None, focus: None, title: None, titlebar: None, content: None,
            }),
            handlers: [None; WINDOW_SLOT_COUNT],
            titlebar_hook: None,
        }
    }
}

impl State {
    fn release(&mut self, owner: OwnerId) {
        if let Some(hook) = self.titlebar_hook.take() { hook.disconnect(); }
        for slot in [WindowSlot::Titlebar, WindowSlot::Content] {
            if let Some(child) = self.snapshot.child(slot) {
                if let Some(h) = self.handlers[slot.index()].take() { child.widget.disconnect_changed(h); }
                child.widget.release_container_parent(owner);
            }
        }
    }
}

struct SelectionHook { owner: WeakWindow, owner_handler: HandlerId, observed: Vec<(WeakWidgetState, HandlerId)> }
impl Drop for SelectionHook {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.upgrade() { owner.disconnect_changed(self.owner_handler); }
        for (src, h) in &self.observed {
            if let Some(w) = src.upgrade() { w.disconnect_changed(*h); }
        }
    }
}

fn queue_default_redraw(widget: &WidgetState) {
    if widget.get_realized() && widget.get_mapped() { let _ = widget.queue_draw(); }
}

fn clear_default_visuals(snapshot: &WindowSnapshot) {
    let selected = snapshot.default_widget.as_ref().and_then(WindowDefaultBinding::widget_state);
    if let Some(focused) = snapshot.focus.as_ref().and_then(WindowFocusBinding::widget_state)
        && focused.receives_default()
        && selected.as_ref().is_none_or(|s| !s.shares_state_with(&focused))
    {
        focused.set_default_state(false);
        queue_default_redraw(&focused);
    }
    if let Some(selected) = selected {
        selected.set_default_state(false);
        queue_default_redraw(&selected);
        selected.notify_property("has-default");
    }
}

fn activate_widget(widget: &WidgetState) -> bool { widget.activate().unwrap_or(false) }

#[derive(Clone, Copy)]
enum SelectionKind { Default, Focus }

struct WindowPopover {
    popover: WeakPopover,
    widget: WeakWidgetState,
    position: PopoverPosition,
    pointing: GdkRectangle,
    clamp: bool,
}
impl WindowPopover {
    fn holds(&self, widget: &WidgetState) -> bool {
        self.widget.upgrade().is_some_and(|w| w.shares_state_with(widget))
    }
}

pub(crate) type WindowSubclassMapStep = Rc<dyn Fn(&Window, bool)>;

#[derive(Clone)]
pub(crate) struct ActiveWidgetMenu {
    pub(crate) menu: WeakMenu,
    pub(crate) anchor: WeakWidgetState,
    pub(crate) widget_anchor: GdkGravity,
    pub(crate) menu_anchor: GdkGravity,
}

#[derive(Clone, Default)]
pub(crate) enum WindowIconSource { #[default] Default, Pixels(Vec<Arc<ImagePixels>>), Name(Arc<str>) }

pub(crate) fn load_window_icon_file(path: &std::path::Path) -> Result<Arc<ImagePixels>, ToolkitError> {
    crate::image::load_image_file_pixels(path, crate::png::PngDecodeOptions::pixbuf())
        .map_err(|err| win_fmt(ErrorKind::Render, "window icon: image", err))
}

impl WindowIconSource {
    pub(crate) fn images(&self, theme: &IconTheme) -> Result<Vec<Arc<ImagePixels>>, ToolkitError> {
        match self {
            Self::Default => Ok(Vec::new()),
            Self::Pixels(images) => Ok(images.clone()),
            Self::Name(name) => {
                if name.contains('\0') { return Err(win_err(ErrorKind::InvalidText, "window icon: invalid name")); }
                if name.is_empty() { return Ok(Vec::new()); }
                let mut sizes = theme.get_icon_sizes(name);
                sizes.sort_unstable();
                sizes.dedup();
                sizes.into_iter().map(|s| {
                    let size = if s <= 0 { WINDOW_ICON_FALLBACK_SIZE } else { s as u32 };
                    theme.load_icon(name, size, IconLookupFlags::default())
                        .map_err(|err| win_fmt(ErrorKind::Style, "window icon: theme", err))
                }).collect()
            }
        }
    }
}

struct WindowAcceleratorBinding { group: AcceleratorGroup, target: AcceleratorTarget, handler: HandlerId }
impl Drop for WindowAcceleratorBinding {
    fn drop(&mut self) {
        self.group.disconnect_changed(self.handler);
        self.group.detach_target(&self.target);
    }
}

const WINDOW_TRANSIENT_NATIVE_EVENTS: &[WidgetNativeLifecycleKind] = &[
    WidgetNativeLifecycleKind::Realize,
    WidgetNativeLifecycleKind::Unrealize,
];

struct TransientParent {
    parent: WeakWindow,
    widget: WeakWidgetState,
    handler: Option<HandlerId>,
    screen_handler: Option<HandlerId>,
    native_handlers: Vec<(WidgetNativeLifecycleKind, HandlerId)>,
    inherited_group: Option<WindowGroup>,
}
impl Drop for TransientParent {
    fn drop(&mut self) {
        if let Some(w) = self.widget.upgrade() {
            if let Some(h) = self.handler { w.disconnect_changed(h); }
            if let Some(h) = self.screen_handler { w.disconnect_notify(h); }
            for &(kind, h) in &self.native_handlers { w.disconnect_native_lifecycle(kind, h); }
        }
    }
}

struct WindowAttachment { widget: WeakWidgetState, handler: HandlerId, registration: OwnerId }
impl Drop for WindowAttachment {
    fn drop(&mut self) {
        if let Some(w) = self.widget.upgrade() {
            w.disconnect_changed(self.handler);
            w.unregister_attached_window(self.registration);
        }
    }
}

#[derive(Clone, Copy)]
struct WindowKeyEntry { key: AcceleratorKey, mnemonic: bool }

#[derive(Default)]
struct WindowKeysQueue { pending: Cell<bool>, source: RefCell<Option<(MainLoop, MainSourceId)>> }
impl WindowKeysQueue {
    fn remove_source(&self) {
        if let Some((ml, src)) = self.source.take() { ml.source_remove(src); }
    }
    fn cancel(&self) { self.pending.set(false); self.remove_source(); }
}
impl Drop for WindowKeysQueue { fn drop(&mut self) { self.remove_source(); } }

#[derive(Default)]
struct WindowFocusState {
    active: Cell<bool>,
    toplevel: Cell<bool>,
    focused: Cell<bool>,
    wm_focused: Cell<Option<bool>>,
    ever_observed: Cell<bool>,
}

struct WindowMnemonicQuery { identity: OwnerId, context: WeakMainContext, task: TaskId }
impl WindowMnemonicQuery {
    fn cancel(self) { if let Some(ctx) = self.context.upgrade() { ctx.cancel(self.task); } }
}

#[derive(Default)]
struct WindowMnemonicState {
    explicit: Cell<bool>,
    focused: Cell<bool>,
    observed: Cell<bool>,
    query: RefCell<Option<WindowMnemonicQuery>>,
    timer: RefCell<Option<RuntimeTimer>>,
}
impl Drop for WindowMnemonicState {
    fn drop(&mut self) { if let Some(q) = self.query.get_mut().take() { q.cancel(); } }
}

async fn mnemonic_modifier_held(native: &GdkWindow, modifier: u32, mask: u32) -> bool {
    let Some(display) = native.native_display().native_desktop() else { return false; };
    for seat in display.list_seats() {
        let Some(pointer) = seat.get_pointer() else { return false; };
        match pointer.query_window_pointer(native).await {
            Ok(q) if q.modifiers & mask == modifier => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

#[derive(Clone, Copy)]
struct WindowGeometryPlan { hints: GdkGeometryHints, position: Option<(i32, i32)> }

#[derive(Clone, Copy, Default)]
struct WindowInitialHints { type_hint: Option<GdkWindowTypeHint>, skip_taskbar: Option<bool> }

#[derive(Clone)]
pub(crate) struct WindowPlugRole {
    pub(crate) parent: Option<X11PeerWindow>,
    pub(crate) focus: Rc<dyn Fn(&WidgetFocusRequest) -> Result<bool, WidgetError>>,
}

struct WindowAutomaticNative { adapter: WindowNative, native: GdkWindow, events: EventRuntime }

#[derive(Default)]
struct WindowOwnedPresentation {
    enabled: Cell<bool>,
    modal: Cell<Option<bool>>,
    pending: Cell<bool>,
    task: Cell<Option<TaskId>>,
    running: Cell<bool>,
    resuming: Cell<bool>,
    settled: RefCell<Vec<std::task::Waker>>,
}
impl WindowOwnedPresentation {
    fn wake_settled(&self) { for w in self.settled.take() { w.wake(); } }
}

#[derive(Default)]
struct WindowFlags {
    gpu_preference: Cell<Option<GpuPreference>>,
    position: Cell<WindowPosition>,
    position_pending: Cell<bool>,
    wm_class_explicit: Cell<bool>,
    maximized: Cell<bool>,
    fullscreen: Cell<bool>,
    csd_rgba: Cell<bool>,
    csd_requested: Cell<bool>,
    rounded_corners: Cell<bool>,
    geometry_hints: Cell<GdkGeometryHints>,
    hide_titlebar_when_maximized: Cell<bool>,
    destroy_with_parent: Cell<bool>,
    children_destroying_announced: Cell<bool>,
    popup_creation: Cell<bool>,
    initial_hints: Cell<WindowInitialHints>,
    fullscreen_monitor: Cell<Option<usize>>,
    initial_position: Cell<Option<(i32, i32)>>,
    configure_request: Cell<Option<(i32, i32)>>,
    using_default_icon: Cell<bool>,
    offscreen: Cell<bool>,
    raster_scale: Cell<ScaleFactor>,
    allocating: Cell<bool>,
    has_user_ref_count: Cell<bool>,
    revision: Cell<u64>,
}

#[doc(hidden)]
#[derive(Default)]
pub struct WindowRuntimeState {
    state: RefCell<State>,
    base_handler: Cell<Option<HandlerId>>,
    changed: Signal<WindowChange>,
    keys_queue: WindowKeysQueue,
    key_table: RefCell<Option<Rc<Vec<WindowKeyEntry>>>>,
    keys_changed: Signal<Window>,
    accelerator_policy: AcceleratorPolicy,
    accelerator_groups: RefCell<Vec<WindowAcceleratorBinding>>,
    mnemonics: WindowMnemonicState,
    set_focus: Signal<WindowFocusRequest>,
    set_focus_after: Signal<WindowFocusRequest>,
    next_default: Cell<u64>,
    next_focus: Cell<u64>,
    default_hook: RefCell<Option<SelectionHook>>,
    focus_hook: RefCell<Option<SelectionHook>>,
    initial_focus: RefCell<Option<WindowFocusBinding>>,
    focus_state: WindowFocusState,
    default_gate: Cell<DefaultGate>,
    active_widget_menu: RefCell<Option<ActiveWidgetMenu>>,
    wm_class: RefCell<WindowWmClass>,
    startup_id: RefCell<Option<Arc<str>>>,
    icon_source: RefCell<WindowIconSource>,
    application: RefCell<Option<WeakApplication>>,
    transient_parent: RefCell<Option<TransientParent>>,
    explicit_group: RefCell<Option<WindowGroup>>,
    attachment: RefCell<Option<WindowAttachment>>,
    children_destroying: Signal<Window>,
    native_bridge: RefCell<Weak<WindowNativeInner>>,
    owned_presentation: WindowOwnedPresentation,
    decoration_context: RefCell<Option<WeakMainContext>>,
    decoration_runtime: RefCell<Option<WeakEventRuntime>>,
    automatic_native: RefCell<Option<WindowAutomaticNative>>,
    native_failure: RefCell<Option<ToolkitError>>,
    plug_role: RefCell<Option<WindowPlugRole>>,
    subclass_map: RefCell<Option<WindowSubclassMapStep>>,
    dialog_action_area: RefCell<Option<WeakWidgetState>>,
    popovers: RefCell<Vec<WindowPopover>>,
    active_combo_popup: RefCell<Option<crate::combo_box::WeakComboBox>>,
    flags: WindowFlags,
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    owner: OwnerId,
    window_type: WindowType,
    environment: WindowEnvironment,
    accelerator_target: AcceleratorTarget,
    mnemonic_modifier: Cell<u32>,
    mnemonics_visible: Cell<bool>,
    focus_visible: Cell<bool>,
    focus_on_map: Cell<bool>,
    rt: WindowRuntimeState,
}

impl std::ops::Deref for Inner {
    type Target = WindowRuntimeState;
    fn deref(&self) -> &Self::Target { &self.rt }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.widget.task_scope().close();
        if let Some(h) = self.rt.base_handler.take() { self.widget.disconnect_changed(h); }
        self.rt.state.get_mut().release(self.owner);
    }
}

#[derive(Clone)]
pub struct Window { inner: Rc<Inner> }
crate::impl_rc_handle!(Window => Inner, inner);
pub type WeakWindow = crate::handle::WeakHandle<Window>;

struct WindowWidgetClass(WeakWindow);

const CHILD_PLUG_EVENTS: GdkEventMask = GdkEventMask::EXPOSURE
    .union(GdkEventMask::KEY_PRESS).union(GdkEventMask::KEY_RELEASE)
    .union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY)
    .union(GdkEventMask::STRUCTURE);

const TOPLEVEL_REALIZE_EVENTS: GdkEventMask = CHILD_PLUG_EVENTS
    .union(GdkEventMask::BUTTON_PRESS).union(GdkEventMask::BUTTON_RELEASE)
    .union(GdkEventMask::BUTTON_MOTION).union(GdkEventMask::FOCUS_CHANGE);

impl WindowWidgetClass {
    fn owner_of(&self, widget: &WidgetState) -> Option<Window> {
        self.0.upgrade().filter(|o| o.widget().shares_state_with(widget))
    }
    fn measure(&self, axis: WidgetLayoutAxis, constraint: i32) -> WidgetAxisSize {
        self.0.upgrade().and_then(|o| o.measure_children(axis, constraint).ok())
            .unwrap_or(WidgetAxisSize { minimum: -1, natural: -1 })
    }
    fn key_event(&self, event: &WidgetEvent) -> bool {
        let Some(window) = self.0.upgrade() else { return false; };
        let pressed = event.event.get_event_type() == GdkEventType::KeyPress;
        if pressed && window.activate_key(&event.event) != Ok(false) { return true; }
        if window.propagate_key_current(&event.event) || event.widget.key_event_default(event) { return true; }
        if !pressed || window.widget().is_destroyed() { return false; }
        event.event.get_keyval().is_some_and(|kv| {
            window.handle_key_binding(kv, event.event.get_state().unwrap_or(0)) != Ok(false)
        })
    }
}

impl WidgetClass for WindowWidgetClass {
    fn destroy(&self, widget: &WidgetState) {
        if let Some(o) = self.owner_of(widget) { o.announce_children_destroying(); }
    }
    fn focus_in_event(&self, event: &WidgetEvent) -> bool {
        if let Some(o) = self.owner_of(&event.widget) && o.widget().is_visible() { o.observe_focus_state(true); }
        false
    }
    fn focus_out_event(&self, event: &WidgetEvent) -> bool {
        if let Some(o) = self.owner_of(&event.widget) { o.observe_focus_state(false); }
        false
    }
    fn window_state_event(&self, event: &WidgetEvent) -> bool {
        if let Some(o) = self.owner_of(&event.widget)
            && let GdkEventPayload::WindowState { changed_mask, new_window_state } = event.event.payload()
        {
            if *changed_mask & GDK_WINDOW_STATE_FULLSCREEN != 0 {
                o.inner.flags.fullscreen.set(*new_window_state & GDK_WINDOW_STATE_FULLSCREEN != 0);
            }
            if *changed_mask & GDK_WINDOW_STATE_MAXIMIZED != 0 {
                o.observe_maximized(*new_window_state & GDK_WINDOW_STATE_MAXIMIZED != 0);
            }
            if *changed_mask & GDK_WINDOW_STATE_FOCUSED != 0 {
                o.observe_wm_focus_state(*new_window_state & GDK_WINDOW_STATE_FOCUSED != 0);
            }
            if *changed_mask & (GDK_WINDOW_STATE_MAXIMIZED | GDK_WINDOW_STATE_FULLSCREEN) != 0 {
                o.sync_window_state_classes();
                let _ = o.update_titlebar();
                o.sync_window_shape();
            }
        }
        false
    }
    fn realize(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        let owner = self.owner_of(widget).ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window"))?;
        if widget.has_container_parent() {
            widget.set_has_window(true)?;
            crate::container::realize_own_window(widget, CHILD_PLUG_EVENTS)?;
            return Ok(());
        }
        if owner.creates_own_native() { return owner.realize_native_toplevel(); }
        if owner.inner.flags.offscreen.get() { return widget.set_realized(true); }
        widget.realize_adopted_window()
    }
    fn unrealize<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            if let Some(o) = self.owner_of(widget) {
                o.release_automatic_native(false);
            }
            widget.unrealize_default().await
        })
    }
    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let Some(o) = self.owner_of(widget) else { return widget.unmap_default().await; };
            o.run_subclass_map_step(false);
            widget.unmap_container_default().await
        })
    }
    fn map<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let owner = self.owner_of(widget).ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window"))?;
            if widget.has_container_parent() { return widget.map_container_default().await; }
            owner.run_subclass_map_step(true);
            let startup = owner.prepare_startup_map().await?;
            let req = if owner.inner.plug_role.borrow().is_some() {
                widget.set_mapped(true)?;
                None
            } else {
                widget.map_container_default().await?
            };
            if let Some(job) = startup { job.complete().await?; }
            let map_err = |e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("widget native: window: {e:?}"));
            if !owner.inner.mnemonics.explicit.get() { owner.set_mnemonics_visible(false).map_err(map_err)?; }
            owner.set_focus_visible(owner.transient_for().is_some_and(|p| p.get_focus_visible())).map_err(map_err)?;
            if !owner.inner.flags.offscreen.get() { owner.initialize_focus_after_map().map_err(map_err)?; }
            Ok(req)
        })
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let Some(o) = self.owner_of(&req.widget) else { return req.widget.focus_default(); };
        let plug_role = o.inner.plug_role.borrow().clone();
        match plug_role {
            Some(role) => (role.focus)(req),
            None => o.focus_toplevel(req.direction),
        }
    }
    fn move_focus(&self, req: &WidgetFocusRequest) -> Result<(), WidgetError> {
        match self.owner_of(&req.widget) {
            Some(o) if req.widget.is_toplevel() => o.move_focus_toplevel(req),
            _ => req.widget.move_focus_default(req.direction),
        }
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size) }
    fn adjust_size_request(&self, w: &WidgetState, axis: WidgetLayoutAxis, req: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        w.layout_properties().adjust_size_request(axis, req)
    }
    fn adjust_size_allocation(&self, w: &WidgetState, axis: WidgetLayoutAxis, alloc: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> {
        w.layout_properties().adjust_size_allocation(axis, w.direction(), alloc)
    }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> {
        w.layout_properties().adjust_baseline_request(b)
    }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> {
        w.layout_properties().adjust_baseline_allocation(b)
    }
    fn size_allocate(&self, widget: &WidgetState, allocation: GdkRectangle, _baseline: i32) -> Result<(), ToolkitError> {
        widget.set_allocation(allocation)?;
        let owner = self.0.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        let reentered = owner.inner.flags.allocating.replace(true);
        let allocated = owner.allocate_children(allocation);
        if allocated.is_ok() { owner.allocate_popovers(); owner.sync_window_shape(); }
        owner.inner.flags.allocating.set(reentered);
        allocated
    }
    fn check_resize(&self, _: &WidgetState) -> Result<bool, ToolkitError> {
        match self.0.upgrade() { Some(o) => o.toplevel_check_resize(), None => Ok(false) }
    }
    fn button_press_event(&self, event: &WidgetEvent) -> bool {
        if event.widget.dispatch_event_controllers(&event.event, crate::event_controller::PropagationPhase::Bubble) { return true; }
        self.0.upgrade().and_then(|o| o.native_adapter()).is_some_and(|a| a.queue_titlebar_input(&event.event))
    }
    fn key_press_event(&self, event: &WidgetEvent) -> bool { self.key_event(event) }
    fn key_release_event(&self, event: &WidgetEvent) -> bool { self.key_event(event) }
    fn style_updated(&self, _widget: &WidgetState) {
        if let Some(owner) = self.0.upgrade() {
            owner.sync_window_shape();
        }
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(owner) = self.owner_of(&draw.widget) else { return Ok(false); };
        let use_base_chrome = owner.uses_unified_base_chrome();
        if owner.inner.flags.offscreen.get() && !use_base_chrome { return Ok(false); }
        let alloc = draw.widget.allocation();
        let max_or_full = owner.is_maximized_or_fullscreen();
        let titlebar_height = owner
            .snapshot()
            .titlebar
            .as_ref()
            .filter(|tb| tb.widget.is_child_visible() && tb.widget.is_visible())
            .filter(|tb| {
                tb.widget
                    .get_style_context()
                    .is_ok_and(|s| s.has_class(WINDOW_DEFAULT_DECORATION_CLASS))
            })
            .map_or(0, |tb| tb.widget.allocation().height);
        let radii = if use_base_chrome && !draw.widget.get_app_paintable() {
            owner.resolved_corner_radii(
                alloc.width.max(1) as u32,
                alloc.height.max(1) as u32,
            )
        } else {
            [0.0; 4]
        };
        let chrome_style = if use_base_chrome && !draw.widget.get_app_paintable() {
            Some(crate::window_chrome::WindowChromeStyle::current())
        } else {
            None
        };
        if !draw.widget.get_app_paintable() {
            if let Some(style) = chrome_style.as_ref() {
                crate::window_chrome::paint_window_chrome_background(
                    &draw.context,
                    alloc,
                    titlebar_height,
                    radii,
                    max_or_full,
                    style,
                )?;
            } else {
                crate::container::draw_css_box(&draw.widget, &draw.context, alloc)?;
            }
        }
        let drawn = crate::container::draw_container_children(draw)?;
        owner.draw_active_combo_popup(&draw.context)?;
        if let Some(style) = chrome_style.as_ref() {
            crate::window_chrome::paint_window_chrome_overlay(
                &draw.context,
                alloc,
                titlebar_height,
                radii,
                style,
                max_or_full,
            )?;
        }
        Ok(drawn)
    }
}

fn move_focus_binding(keyval: u32, modifiers: u32) -> Option<WidgetFocusDirection> {
    if WINDOW_TAB_KEYS.contains(&keyval) && modifiers & !(ACCEL_CONTROL | ACCEL_SHIFT) == 0 {
        return Some(if modifiers & ACCEL_SHIFT == 0 { WidgetFocusDirection::TabForward } else { WidgetFocusDirection::TabBackward });
    }
    if keyval == WINDOW_ISO_LEFT_TAB_KEY && modifiers & !(ACCEL_CONTROL | ACCEL_SHIFT) == 0 {
        return Some(WidgetFocusDirection::TabBackward);
    }
    (modifiers & !ACCEL_CONTROL == 0).then(|| WINDOW_ARROW_KEYS.iter().find(|(k, _)| *k == keyval).map(|(_, d)| *d)).flatten()
}

fn clamp_popover_axis(value: i32, low: i32, high: i32) -> i32 { value.clamp(low.min(high), high) }

fn same_native_screen(a: &GdkNativeScreen, b: &GdkNativeScreen) -> bool {
    a.get_display() == b.get_display() && a.get_root_window() == b.get_root_window()
}

fn physical_key_matches(lookup: &AcceleratorPhysicalLookup<'_>, entries: &[WindowKeyEntry]) -> Vec<WindowKeyEntry> {
    let mut matches = Vec::new();
    let mut exact = false;
    for entry in entries {
        match lookup.classify(entry.key) {
            Some(true) => { if !exact { matches.clear(); } exact = true; }
            Some(false) if !exact => {}
            _ => continue,
        }
        matches.push(*entry);
    }
    if !exact {
        if lookup.fuzzy_shadowed(matches.iter().map(|e| e.key)) { return Vec::new(); }
        matches.sort_by_key(|e| AcceleratorPhysicalLookup::symbol(e.key));
    }
    matches.sort_by_key(|e| e.key.modifiers.count_ones());
    matches
}

impl Default for Window { fn default() -> Self { Self::new() } }

impl WidgetObject for Window {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let s = self.snapshot();
        crate::widget_object::collect_show_all_children(s.content.iter().chain(s.titlebar.iter()).map(|c| &c.object))
    }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if self.child().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget child addition: refused"));
        }
        self.set_child(Some(child)).map(drop).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let s = self.snapshot();
        let holds = |slot| s.child(slot).is_some_and(|e| e.widget.shares_state_with(&child.widget_state()));
        let slot = if holds(WindowSlot::Content) { WindowSlot::Content }
            else if holds(WindowSlot::Titlebar) { WindowSlot::Titlebar }
            else { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child")); };
        self.replace(slot, None).map(drop).map_err(ToolkitError::class)
    }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let mut children = self.show_all_children()?;
        children.extend(self.popover_children());
        Ok(children)
    }
}

impl Window {
    pub fn new() -> Self {
        Self::with_environment(&WindowEnvironment::new()).expect("fresh window environment")
    }
    pub fn with_environment(environment: &WindowEnvironment) -> Result<Self, ToolkitError> {
        Self::with_type_environment(WindowType::Toplevel, environment)
    }
    pub fn with_type_environment(window_type: WindowType, environment: &WindowEnvironment) -> Result<Self, ToolkitError> {
        let window = Self {
            inner: Rc::new_cyclic(|owner| Inner {
                widget: WidgetState::with_builtin_class(
                    Rc::new(WindowWidgetClass(WeakWindow::from_weak(owner.clone()))),
                    "GtkWindow", "window",
                ),
                owner: OwnerId::new(),
                window_type,
                environment: environment.clone(),
                accelerator_target: AcceleratorTarget::new(OwnerId::new()),
                mnemonic_modifier: Cell::new(ACCEL_ALT),
                mnemonics_visible: Cell::new(true),
                focus_visible: Cell::new(true),
                focus_on_map: Cell::new(true),
                rt: WindowRuntimeState::default(),
            }),
        };
        let body_source = window.downgrade();
        window.widget().set_owned_body_capture(move || body_source.upgrade().map(OwnedWidget::new)).expect("fresh window body capture");
        window.widget().tag_window(window.downgrade());
        register_live_window(&window.inner);
        let weak = window.downgrade();
        let handler = window.widget().connect_changed(move |change| {
            let Some(owner) = weak.upgrade() else { return; };
            if matches!(change, WidgetChange::Destroyed) { owner.retire_on_destroy(); }
            if let WidgetChange::Visible(v) = change {
                if v.current { owner.realize_on_show(); }
                owner.present_visibility_now();
            }
            owner.observe_base_change(change);
        }).expect("fresh window base state is live");
        window.inner.base_handler.set(Some(handler));
        let weak = window.downgrade();
        window.inner.changed.connect(move |change| {
            if let Some(w) = weak.upgrade() { w.forward_properties(change); }
        });
        window.inner.accelerator_target.bind_window(window.downgrade());
        environment.register(&window);
        Ok(window)
    }

    // ---- Basic accessors ----

    pub(crate) fn owner_id(&self) -> OwnerId { self.inner.owner }
    pub fn environment(&self) -> WindowEnvironment { self.inner.environment.clone() }
    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakWindow { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> Rc<WindowSnapshot> { self.inner.state.borrow().snapshot.clone() }
    pub fn title(&self) -> Option<Arc<str>> { self.snapshot().title.clone() }
    pub fn default_size(&self) -> WindowDefaultSize { self.snapshot().default_size }
    pub fn resizable(&self) -> bool { self.snapshot().resizable }
    pub fn deletable(&self) -> bool { self.snapshot().deletable }
    pub fn accept_focus(&self) -> bool { self.snapshot().accept_focus }
    pub fn get_decorated(&self) -> bool { self.snapshot().decorated }
    pub fn titlebar(&self) -> Option<OwnedWidget> { self.snapshot().titlebar.as_ref().map(|c| c.object.clone()) }
    pub fn child(&self) -> Option<OwnedWidget> { self.snapshot().content.as_ref().map(|c| c.object.clone()) }
    pub fn revision(&self) -> u64 { self.inner.flags.revision.get() }
    pub fn get_window_type(&self) -> WindowType { self.inner.window_type }
    pub fn get_position_policy(&self) -> WindowPosition { self.inner.flags.position.get() }
    pub fn get_wmclass(&self) -> WindowWmClass { self.inner.wm_class.borrow().clone() }
    pub fn is_maximized(&self) -> bool { self.inner.flags.maximized.get() }
    pub fn is_fullscreen(&self) -> bool { self.inner.flags.fullscreen.get() }
    pub fn get_focus_visible(&self) -> bool { self.inner.focus_visible.get() }
    pub fn is_active(&self) -> bool { self.inner.focus_state.active.get() }
    pub fn has_toplevel_focus(&self) -> bool { self.inner.focus_state.toplevel.get() }
    pub fn get_mnemonics_visible(&self) -> bool { self.inner.mnemonics_visible.get() }
    pub fn mnemonic_modifier(&self) -> u32 { self.inner.mnemonic_modifier.get() }
    pub fn destroy_with_parent(&self) -> bool { self.inner.flags.destroy_with_parent.get() }
    pub fn accelerator_target(&self) -> AcceleratorTarget { self.inner.accelerator_target.clone() }
    pub fn accelerator_policy(&self) -> AcceleratorPolicy { self.inner.accelerator_policy.clone() }
    pub fn get_focus_on_map(&self) -> bool { self.inner.focus_on_map.get() }
    pub fn get_hide_titlebar_when_maximized(&self) -> bool { self.inner.flags.hide_titlebar_when_maximized.get() }
    pub fn get_modal(&self) -> bool { self.inner.owned_presentation.modal.get().unwrap_or(false) }
    pub fn take_native_error(&self) -> Option<ToolkitError> { self.inner.native_failure.borrow_mut().take() }
    pub fn has_group(&self) -> bool { self.inner.explicit_group.borrow().is_some() }
    pub(crate) fn explicit_group(&self) -> Option<WindowGroup> { self.inner.explicit_group.borrow().clone() }
    pub(crate) fn replace_explicit_group(&self, g: Option<WindowGroup>) -> Option<WindowGroup> { self.inner.explicit_group.replace(g) }
    pub fn get_group(&self) -> WindowGroup { self.explicit_group().unwrap_or_else(|| self.inner.environment.default_group()) }
    pub fn native_adapter(&self) -> Option<WindowNative> { self.inner.native_bridge.borrow().upgrade().map(WindowNative) }
    pub(crate) fn is_offscreen(&self) -> bool { self.inner.flags.offscreen.get() }
    pub(crate) fn raster_scale_factor(&self) -> ScaleFactor { self.inner.flags.raster_scale.get() }
    pub(crate) fn allocating_popovers(&self) -> bool { self.inner.flags.allocating.get() }
    pub fn get_gravity(&self) -> GdkGravity { self.inner.flags.geometry_hints.get().gravity.unwrap_or(GdkGravity::NorthWest) }
    pub(crate) fn set_subclass_map_step(&self, step: Option<WindowSubclassMapStep>) { drop(self.inner.subclass_map.replace(step)); }
    pub(crate) fn requested_type_hint(&self) -> GdkWindowTypeHint { self.inner.flags.initial_hints.get().type_hint.unwrap_or(GdkWindowTypeHint::Normal) }
    pub(crate) fn set_plug_role(&self, role: Option<WindowPlugRole>) { drop(self.inner.plug_role.replace(role)); }
    pub(crate) fn set_dialog_action_area(&self, area: &WidgetState) { self.inner.dialog_action_area.replace(Some(area.downgrade())); }
    pub(crate) fn request_initial_hints(&self, type_hint: Option<GdkWindowTypeHint>, skip_taskbar: Option<bool>) {
        self.inner.flags.initial_hints.set(WindowInitialHints { type_hint, skip_taskbar });
    }
    pub(crate) fn set_is_toplevel(&self, toplevel: bool) {
        if toplevel { self.widget().tag_window(self.downgrade()); } else { self.widget().untag_window(); }
    }
    pub(crate) fn widget_work_context(&self) -> Option<MainContext> {
        self.inner.decoration_context.borrow().as_ref().and_then(WeakMainContext::upgrade)
    }
    pub(crate) fn decoration_runtime(&self) -> Option<EventRuntime> {
        self.inner.decoration_runtime.borrow().as_ref().and_then(WeakEventRuntime::upgrade)
    }
    fn window_work_context(&self) -> Option<MainContext> {
        self.widget_work_context().or_else(|| self.environment().native_services().map(|s| s.events.context()))
    }
    fn record_err(&self, res: Result<(), ToolkitError>) {
        if let Err(e) = res { self.inner.native_failure.replace(Some(e)); }
    }
    fn notify_property(&self, name: &'static str) { self.widget().notify_property(name); }
    fn live(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }

    // ---- GPU, Renderer Diagnostics & DMA-BUF ----

    pub fn renderer_diagnostics(&self) -> RendererDiagnostics {
        if let Some(native) = self.widget().get_window() { return native.renderer_diagnostics(); }
        let requested = self.gpu_preference();
        RendererDiagnostics {
            requested, active: GpuBackendKind::Cpu, hardware_accelerated: false, device_name: None,
            fallback_reason: (requested != GpuPreference::Cpu).then(|| "window not realized".to_owned()),
        }
    }
    pub fn dmabuf_capabilities(&self) -> DmabufCapabilities {
        self.widget().get_window().map(|n| n.dmabuf_capabilities()).unwrap_or_else(DmabufCapabilities::cpu)
    }
    pub fn try_import_dmabuf(&self, frame: &DmabufFrame) -> Result<(), ToolkitError> {
        let Some(native) = self.widget().get_window() else {
            let err = ToolkitError::new(ErrorDomain::Render, ErrorKind::Unavailable, "dmabuf GPU import unavailable: window not realized");
            frame.record_import_result(Err(err.clone()));
            return Err(err);
        };
        native.try_import_dmabuf(frame)
    }
    pub fn set_gpu_preference(&self, preference: Option<GpuPreference>) {
        self.inner.flags.gpu_preference.set(preference);
        if let Some(native) = self.widget().get_window() { native.set_gpu_preference(preference); }
        let _ = self.widget().queue_draw();
    }
    pub fn gpu_preference(&self) -> GpuPreference {
        self.inner.flags.gpu_preference.get().unwrap_or_else(crate::gpu::gpu_preference)
    }
    pub fn gpu_preference_override(&self) -> Option<GpuPreference> { self.inner.flags.gpu_preference.get() }
    pub fn active_gpu_backend(&self) -> GpuBackendKind {
        self.widget().get_window().and_then(|n| n.active_gpu_backend()).unwrap_or(GpuBackendKind::Cpu)
    }
    pub fn gpu_device_info(&self) -> Option<GpuDeviceInfo> {
        self.widget().get_window().and_then(|n| n.gpu_device_info())
    }

    #[cfg(test)]
    pub(crate) fn capture_surface(&self) -> Result<CpuSurface, WidgetError> {
        let widget = self.widget();
        widget.ensure_live()?;
        let alloc = widget.allocation();
        if alloc.width <= 0 || alloc.height <= 0 { return Err(widget_unavail()); }
        let scale = widget.get_window().map(|w| w.get_scale_factor()).unwrap_or_else(|| self.inner.flags.raster_scale.get());
        let logical = PixelDimensions::new(alloc.width as u32, alloc.height as u32).map_err(|_| widget_unavail())?;
        let pr = scale.snap_rect(logical.bounds()).map_err(|_| widget_unavail())?;
        let physical = PixelDimensions::new(pr.width(), pr.height()).map_err(|_| widget_unavail())?;
        let bg = widget.get_style_context().ok().and_then(|c| c.capture().ok()).map(|s| {
            let c = s.computed().background.to_pixel();
            RgbaPixel::new(c.red, c.green, c.blue, 255)
        }).unwrap_or(RgbaPixel::WHITE);
        let staged = Rc::new(RefCell::new(CpuSurface::new(physical, bg).map_err(|_| widget_unavail())?));
        let ctx = WidgetDrawContext::new(staged.clone(), logical.bounds()).with_scale(scale)?.with_direct_surface(true);
        widget.draw(&ctx)?;
        let surface = staged.borrow().clone();
        Ok(surface)
    }

    // ---- Signals & Property Notify ----

    pub fn connect_property_notify(&self, cb: impl Fn(&WindowPropertyNotification) + 'static) -> HandlerId {
        self.widget().connect_notify(None, move |e| cb(&WindowPropertyNotification { name: e.name }))
    }
    pub fn disconnect_property_notify(&self, handler: HandlerId) -> bool { self.widget().disconnect_notify(handler) }

    crate::signal_methods! {
        pub connect connect_keys_changed(&Window) => [inner.keys_changed];
        pub connect connect_changed(&WindowChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub(crate) connect_live_self connect_children_destroying(&Window) => [inner.children_destroying];
        pub(crate) disconnect disconnect_children_destroying => [inner.children_destroying];
    }
    pub fn disconnect_keys_changed(&self, handler: HandlerId) -> bool { self.inner.keys_changed.disconnect(handler) }
    pub fn connect_set_focus(&self, after: bool, cb: impl Fn(&WindowFocusRequest) + 'static) -> HandlerId {
        if after { self.inner.set_focus_after.connect(cb) } else { self.inner.set_focus.connect(cb) }
    }
    pub fn disconnect_set_focus(&self, handler: HandlerId) -> bool {
        self.inner.set_focus.disconnect(handler) || self.inner.set_focus_after.disconnect(handler)
    }

    // ---- Composition Snapshot & Property Forwarding ----

    fn forward_properties(&self, change: &WindowChange) {
        let (b, a) = (&change.before, &change.after);
        for (name, changed) in [
            ("accept-focus", b.accept_focus != a.accept_focus),
            ("deletable", b.deletable != a.deletable),
            ("resizable", b.resizable != a.resizable),
            ("title", b.title != a.title),
            ("default-height", b.default_size.height != a.default_size.height),
            ("default-width", b.default_size.width != a.default_size.width),
        ] {
            if changed { self.notify_property(name); }
        }
    }
    fn install(&self, update: impl FnOnce(&mut WindowSnapshot)) -> (Rc<WindowSnapshot>, Rc<WindowSnapshot>) {
        let before = self.snapshot();
        let mut next = (*before).clone();
        update(&mut next);
        let after = Rc::new(next);
        self.inner.state.borrow_mut().snapshot = after.clone();
        self.inner.flags.revision.set(self.inner.flags.revision.get().wrapping_add(1));
        (before, after)
    }
    fn publish(&self, kind: WindowChangeKind, before: Rc<WindowSnapshot>, after: Rc<WindowSnapshot>) {
        self.inner.changed.emit(&WindowChange { kind, before, after });
    }
    fn commit(&self, kind: WindowChangeKind, update: impl FnOnce(&mut WindowSnapshot)) {
        let (before, after) = self.install(update);
        self.publish(kind, before, after);
    }

    fn observe(&self, kind: WindowChangeKind) { let s = self.snapshot(); self.publish(kind, s.clone(), s); }
    pub fn invalidate_layout(&self) { self.observe(WindowChangeKind::Invalidated); }

    pub fn find_owned_widget(&self, source: &WidgetState) -> Result<Option<OwnedWidget>, WidgetError> {
        let mut pending = vec![OwnedWidget::new(self.clone())];
        while let Some(obj) = pending.pop() {
            if obj.widget_state().shares_state_with(source) { return Ok(Some(obj)); }
            pending.extend(obj.all_children()?.into_iter().rev());
        }
        Ok(None)
    }

    // ---- Popovers ----

    pub(crate) fn add_popover(&self, popover: &Popover, clamp: bool) {
        let widget = popover.widget();
        let mut popovers = self.inner.popovers.borrow_mut();
        popovers.retain(|e| e.widget.upgrade().is_some());
        if !popovers.iter().any(|e| e.holds(&widget)) {
            popovers.push(WindowPopover {
                popover: popover.downgrade(), widget: widget.downgrade(),
                position: popover.get_position(), pointing: GdkRectangle::default(), clamp,
            });
        }
    }
    pub(crate) fn remove_popover(&self, widget: &WidgetState) {
        let retired: Vec<_> = {
            let mut popovers = self.inner.popovers.borrow_mut();
            let (retired, kept) = std::mem::take(&mut *popovers)
                .into_iter().partition(|e| e.holds(widget) || e.widget.upgrade().is_none());
            *popovers = kept;
            retired
        };
        drop(retired);
    }
    pub(crate) fn has_popover(&self, widget: &WidgetState) -> bool {
        self.inner.popovers.borrow().iter().any(|e| e.holds(widget))
    }
    pub(crate) fn set_popover_position(&self, widget: &WidgetState, position: PopoverPosition, pointing: GdkRectangle) -> bool {
        let mut popovers = self.inner.popovers.borrow_mut();
        let Some(entry) = popovers.iter_mut().find(|e| e.holds(widget)) else { return false; };
        if entry.position == position && entry.pointing == pointing { return false; }
        entry.position = position;
        entry.pointing = pointing;
        true
    }
    fn popover_children(&self) -> Vec<OwnedWidget> {
        let widgets: Vec<_> = self.inner.popovers.borrow().iter()
            .filter_map(|e| e.widget.upgrade()).filter(|w| !w.is_destroyed()).collect();
        widgets.iter().filter_map(|w| w.capture_owning_body().ok()).collect()
    }
    pub(crate) fn popover_rect(&self, widget: &WidgetState) -> Result<GdkRectangle, ToolkitError> {
        let (position, pointing, clamp) = {
            let popovers = self.inner.popovers.borrow();
            let e = popovers.iter().find(|e| e.holds(widget)).ok_or_else(invalid_req)?;
            (e.position, e.pointing, e.clamp)
        };
        let (_, req) = widget.get_preferred_size()?;
        let area = self.widget().allocation();
        let mut rect = GdkRectangle { x: 0, y: 0, width: req.width, height: req.height };
        let center = |start: i32, ext: i32, sz: i32| start + ext / 2 - sz / 2;
        if matches!(position, PopoverPosition::Left | PopoverPosition::Right) {
            if req.height < area.height && widget.compute_expand(WidgetLayoutAxis::Vertical)? {
                (rect.y, rect.height) = (area.y, area.height);
            } else {
                rect.y = clamp_popover_axis(center(pointing.y, pointing.height, req.height), 0, area.y + area.height - req.height);
            }
            if (position == PopoverPosition::Left) == (widget.direction() == WidgetLayoutDirection::LeftToRight) {
                rect.x = pointing.x - req.width;
            } else {
                rect.x = pointing.x + pointing.width;
                if clamp { rect.x = rect.x.min(area.width - req.width); }
            }
        } else {
            if req.width < area.width && widget.compute_expand(WidgetLayoutAxis::Horizontal)? {
                (rect.x, rect.width) = (area.x, area.width);
            } else {
                rect.x = clamp_popover_axis(center(pointing.x, pointing.width, req.width), 0, area.x + area.width - req.width);
            }
            if position == PopoverPosition::Top {
                rect.y = pointing.y - req.height;
            } else {
                rect.y = pointing.y + pointing.height;
                if clamp { rect.y = rect.y.min(area.height - req.height); }
            }
        }
        Ok(rect)
    }
    fn allocate_popovers(&self) {
        let popovers: Vec<_> = self.inner.popovers.borrow().iter().filter_map(|e| e.popover.upgrade()).collect();
        for popover in popovers { popover.place_in_window_keeping_error(self); }
    }

    // ---- Active Widget Menu ----

    pub(crate) fn set_active_widget_menu(&self, active: Option<ActiveWidgetMenu>) { self.inner.active_widget_menu.replace(active); }
    pub(crate) fn active_widget_menu(&self) -> Option<ActiveWidgetMenu> { self.inner.active_widget_menu.borrow().clone() }
    pub(crate) fn clear_active_widget_menu_for(&self, menu: &Menu) {
        let mut slot = self.inner.active_widget_menu.borrow_mut();
        if slot.as_ref().and_then(|a| a.menu.upgrade()).is_some_and(|c| c.widget().shares_state_with(&menu.widget())) {
            *slot = None;
        }
    }

    pub(crate) fn set_active_combo_popup(&self, combo: Option<crate::combo_box::WeakComboBox>) {
        let previous = self.inner.active_combo_popup.replace(combo.clone());
        if let Some(prev) = previous.and_then(|w| w.upgrade()) {
            let same = combo
                .as_ref()
                .and_then(crate::combo_box::WeakComboBox::upgrade)
                .is_some_and(|next| prev.widget().shares_state_with(&next.widget()));
            if !same {
                let _ = prev.close_popup();
            }
        }
    }

    pub(crate) fn clear_active_combo_popup(&self, widget: &WidgetState) {
        let mut slot = self.inner.active_combo_popup.borrow_mut();
        if slot
            .as_ref()
            .and_then(crate::combo_box::WeakComboBox::upgrade)
            .is_some_and(|c| c.widget().shares_state_with(widget))
        {
            *slot = None;
        }
    }

    pub(crate) fn draw_active_combo_popup(&self, ctx: &WidgetDrawContext) -> Result<(), ToolkitError> {
        let active = self
            .inner
            .active_combo_popup
            .borrow()
            .as_ref()
            .and_then(crate::combo_box::WeakComboBox::upgrade);
        if let Some(combo) = active {
            combo.draw_popup_overlay(ctx, self.widget().allocation())?;
        }
        Ok(())
    }
    pub(crate) fn popdown_active_widget_menu(&self) {
        let menu = self.inner.active_widget_menu.take().and_then(|a| a.menu.upgrade());
        if let Some(menu) = menu {
            let _ = menu.shell().deactivate();
            let _ = menu.popdown();
        }
    }

    // ---- Keys, Accelerators, Mnemonics ----

    fn rebuild_key_table(&self) -> Result<Rc<Vec<WindowKeyEntry>>, ToolkitError> {
        self.inner.key_table.borrow_mut().take();
        let modifiers = self.mnemonic_modifier();
        let mut entries: Vec<_> = self.widget().mnemonic_key_snapshot()?.into_iter()
            .map(|keyval| WindowKeyEntry { key: AcceleratorKey { keyval, modifiers }, mnemonic: true }).collect();
        let groups: Vec<_> = self.inner.accelerator_groups.borrow().iter().map(|b| b.group.clone()).collect();
        for group in groups {
            entries.extend(group.key_snapshot().into_iter().map(|key| WindowKeyEntry { key, mnemonic: false }));
        }
        let table = Rc::new(entries);
        *self.inner.key_table.borrow_mut() = Some(table.clone());
        Ok(table)
    }
    fn key_table(&self) -> Result<Rc<Vec<WindowKeyEntry>>, ToolkitError> {
        let cached = self.inner.key_table.borrow().clone();
        match cached { Some(t) => Ok(t), None => self.rebuild_key_table() }
    }
    pub(crate) fn key_bindings(&self) -> Result<Vec<AcceleratorKey>, ToolkitError> {
        Ok(self.key_table()?.iter().map(|e| e.key).collect())
    }
    fn first_enabled_entry(&self, entries: impl IntoIterator<Item = WindowKeyEntry>) -> Option<WindowKeyEntry> {
        let (mnem, accel) = (self.widget().setting_boolean("gtk-enable-mnemonics", true), self.widget().setting_boolean("gtk-enable-accels", true));
        let mut found = None;
        for entry in entries {
            if entry.mnemonic { if mnem { return Some(entry); } }
            else if accel && found.is_none() { found = Some(entry); }
        }
        found
    }

    pub fn activate_key(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if event.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        let key_err = || win_err(ErrorKind::InvalidArgument, "window: key lookup failed");
        if let Some(screen) = self.widget().bound_native_screen().map_err(|_| key_err())?
            && let Some(keymap) = screen.get_prepared_keymap().map_err(|_| key_err())?
        {
            return self.activate_key_with_keymap(event, &keymap);
        }
        let Some(keyval) = event.get_keyval() else { return Ok(false); };
        let modifiers = event.get_state().unwrap_or(0) & (self.inner.accelerator_policy.get_default_mod_mask() | WINDOW_ACTION_EXTRA_MODIFIERS);
        let entries = self.key_table()?;
        let keyval = crate::keysym::lower_keyval(keyval);
        let matches = entries.iter().copied().filter(|e| crate::keysym::lower_keyval(e.key.keyval) == keyval && e.key.modifiers == modifiers);
        self.activate_key_or_menubar(matches, event)
    }

    pub(crate) fn activate_key_with_keymap(&self, event: &GdkEvent, keymap: &GdkKeymap) -> Result<bool, ToolkitError> {
        if event.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        let GdkEventPayload::Key { hardware_keycode, state, group, .. } = event.payload() else { return Ok(false); };
        let key_err = || win_err(ErrorKind::InvalidArgument, "window: key lookup failed");
        let display = keymap.get_display();
        if event.get_screen().is_some_and(|s| *s.display() != display) || event.get_device().is_some_and(|d| d.get_display() != display) {
            return Err(key_err());
        }
        match self.widget().get_display() {
            Ok(cur) if cur == display => {}
            Err(ref e) if format!("{e:?}").contains("MissingWindow") || format!("{e:?}").contains("missing window") => {}
            _ => return Err(key_err()),
        }
        let Some(lookup) = AcceleratorPhysicalLookup::new(
            keymap, u32::from(*hardware_keycode), *state, *group, self.inner.accelerator_policy.get_default_mod_mask(),
        ).map_err(|_| key_err())? else { return Ok(self.activate_menubar(event)); };
        let entries = self.key_table()?;
        self.activate_key_or_menubar(physical_key_matches(&lookup, &entries), event)
    }

    fn activate_key_or_menubar(&self, matches: impl IntoIterator<Item = WindowKeyEntry>, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if let Some(entry) = self.first_enabled_entry(matches) {
            if entry.mnemonic { return self.mnemonic_activate(entry.key.keyval, entry.key.modifiers); }
            if self.activate_accelerator(entry.key)? { return Ok(true); }
        }
        Ok(self.activate_menubar(event))
    }

    fn activate_menubar(&self, event: &GdkEvent) -> bool {
        let accel = match self.widget().bound_settings().ok().flatten().and_then(|s| s.get(WINDOW_MENU_BAR_ACCEL_SETTING).ok()) {
            Some(SettingValue::Text(Some(text))) => text,
            Some(_) => return false,
            None => WINDOW_MENU_BAR_ACCEL_DEFAULT.to_owned(),
        };
        let policy = &self.inner.accelerator_policy;
        let Ok(key) = policy.parse(&accel) else { return false; };
        let mask = policy.get_default_mod_mask();
        if key.keyval == 0 || event.get_keyval() != Some(key.keyval) || event.get_state().unwrap_or(0) & mask != key.modifiers & mask {
            return false;
        }
        let focus = self.get_focus().map(|f| f.widget_state());
        if let Some(tb) = self.snapshot().titlebar.as_ref()
            && !focus.as_ref().is_some_and(|f| f.is_ancestor(&tb.widget).unwrap_or(false))
            && tb.widget.child_focus(WidgetFocusDirection::TabForward).unwrap_or(false)
        {
            return true;
        }
        let mut menubars = Vec::new();
        self.collect_viewable_menubars(&self.widget(), &mut menubars);
        menubars.sort_by_key(|m| { let a = m.widget().allocation(); (a.y, a.x) });
        let Some(first) = menubars.first() else { return false; };
        let shell = first.shell();
        shell.set_keyboard_mode(true);
        let _ = shell.select_first(false);
        true
    }

    fn collect_viewable_menubars(&self, widget: &WidgetState, menubars: &mut Vec<MenuBar>) {
        let Some(body) = widget.capture_owned_body().ok().flatten() else { return; };
        if let Some(menubar) = body.downcast_ref::<MenuBar>() {
            let (mut viewable, mut cur) = (true, Some(widget.clone()));
            while let Some(node) = cur { viewable &= node.get_mapped(); cur = node.container_parent(); }
            if viewable { menubars.push(menubar.clone()); }
        }
        for child in body.all_children().unwrap_or_default() {
            self.collect_viewable_menubars(&child.widget_state(), menubars);
        }
    }

    fn propagate_key_current(&self, event: &GdkEvent) -> bool {
        let window = self.widget();
        let (mut current, mut target) = (self.selected_focus().map(|f| f.widget_state()), true);
        while let Some(focus) = current {
            if focus.shares_state_with(&window) || focus.is_destroyed() || !focus.get_toplevel().is_ok_and(|r| r.shares_state_with(&window)) {
                break;
            }
            if focus.is_effectively_sensitive() && focus.emit_event(event, target) { return true; }
            target = false;
            current = focus.container_parent();
        }
        false
    }

    pub fn keys_changed(&self) -> Result<(), ToolkitError> {
        self.live()?;
        let rebuilt = self.rebuild_key_table();
        self.inner.keys_changed.emit(self);
        rebuilt.map(drop)
    }
    pub(crate) fn invalidate_mnemonic_registry(&self) -> Result<(), ToolkitError> { self.queue_keys_changed() }
    pub(crate) fn invalidate_application_accels(&self) -> Result<(), ToolkitError> { self.queue_keys_changed() }

    fn queue_keys_changed(&self) -> Result<(), ToolkitError> {
        let queue = &self.inner.keys_queue;
        queue.pending.set(true);
        if queue.source.borrow().is_some() { return Ok(()); }
        let Some(ml) = self.decoration_runtime().or_else(|| self.environment().native_services().map(|s| s.events))
            .and_then(|r| r.context().default_main_loop()) else { return Ok(()); };
        let weak = self.downgrade();
        let src = ml.post(move || {
            if let Some(w) = weak.upgrade() {
                drop(w.inner.keys_queue.source.take());
                if w.inner.keys_queue.pending.replace(false) && !w.widget().is_destroyed() { let _ = w.keys_changed(); }
            }
        }).map_err(|_| win_err(ErrorKind::InvalidArgument, "window: key scheduling failed"))?;
        queue.source.replace(Some((ml, src)));
        Ok(())
    }

    pub(crate) fn query_nonaccelerator(&self, key: AcceleratorKey) -> bool {
        if self.widget().is_destroyed() { return false; }
        const MOVEMENT_KEYS: &[&str] = &[
            "space", "KP_Space", "Return", "ISO_Enter", "KP_Enter", "Up", "KP_Up", "Down",
            "KP_Down", "Left", "KP_Left", "Right", "KP_Right", "Tab", "KP_Tab", "ISO_Left_Tab",
        ];
        if key.modifiers == 0 && MOVEMENT_KEYS.iter().any(|n| crate::keysym::keyval_from_name(n) == key.keyval) {
            return true;
        }
        key.modifiers == self.mnemonic_modifier() && self.widget().has_mnemonic_target(key.keyval)
    }

    pub fn add_accel_group(&self, group: &AcceleratorGroup) -> Result<(), ToolkitError> {
        if self.inner.accelerator_groups.borrow().iter().any(|b| b.group.same_group(group)) { return Ok(()); }
        let _ = group.attach_target(&self.inner.accelerator_target);
        let weak = self.downgrade();
        let handler = group.connect_changed(move |_| {
            if let Some(w) = weak.upgrade().filter(|w| !w.widget().is_destroyed()) { let _ = w.queue_keys_changed(); }
        });
        self.inner.accelerator_groups.borrow_mut().insert(0, WindowAcceleratorBinding {
            group: group.clone(), target: self.inner.accelerator_target.clone(), handler,
        });
        self.queue_keys_changed()
    }
    pub fn remove_accel_group(&self, group: &AcceleratorGroup) -> Result<(), ToolkitError> {
        let retired = {
            let mut groups = self.inner.accelerator_groups.borrow_mut();
            groups.iter().position(|b| b.group.same_group(group)).map(|i| groups.remove(i))
        };
        drop(retired);
        self.queue_keys_changed()
    }
    pub fn activate_accelerator(&self, key: AcceleratorKey) -> Result<bool, ToolkitError> {
        self.widget().ensure_interactive()?;
        Ok(crate::accelerator::accel_groups_activate(&self.inner.accelerator_target, key, &self.inner.accelerator_policy))
    }

    fn handle_key_binding(&self, keyval: u32, state: u32) -> Result<bool, ToolkitError> {
        let modifiers = self.inner.accelerator_policy.get_default_mod_mask() | WINDOW_ACTION_EXTRA_MODIFIERS;
        if let Some(dir) = move_focus_binding(keyval, state & modifiers) {
            self.widget().move_focus(dir)?;
            return Ok(true);
        }
        if state & modifiers != 0 { return Ok(false); }
        let kind = if WINDOW_ACTIVATE_FOCUS_KEYS.contains(&keyval) { WindowActivationKind::Focus }
            else if WINDOW_ACTIVATE_DEFAULT_KEYS.contains(&keyval) { WindowActivationKind::Default }
            else { return Ok(false); };
        self.activate_selected(kind);
        Ok(true)
    }

    pub fn set_mnemonic_modifier(&self, modifier: u32) -> Result<(), ToolkitError> {
        if modifier & !ACCEL_MODIFIER_MASK != 0 { return Err(win_err(ErrorKind::InvalidArgument, "window: invalid modifier")); }
        self.inner.mnemonic_modifier.set(modifier);
        if let Some(a) = self.native_adapter() { a.queue_chrome(); }
        self.mark_owned_presentation_changed();
        if !self.widget().is_destroyed() { self.queue_keys_changed()?; }
        Ok(())
    }
    pub fn mnemonic_activate(&self, keyval: u32, modifiers: u32) -> Result<bool, ToolkitError> {
        if modifiers != self.mnemonic_modifier() { return Ok(false); }
        self.widget().activate_mnemonic_target(keyval)
    }
    pub fn set_mnemonics_visible(&self, visible: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let changed = self.inner.mnemonics_visible.replace(visible) != visible;
        if changed { self.notify_property("mnemonics-visible"); }
        self.retire_mnemonic_work();
        self.inner.mnemonics.explicit.set(true);
        if changed && !self.widget().is_destroyed() { self.widget().queue_draw()?; }
        Ok(())
    }
    fn retire_mnemonic_work(&self) {
        if let Some(q) = self.inner.mnemonics.query.take() { q.cancel(); }
        drop(self.inner.mnemonics.timer.take());
    }

    fn queue_mnemonic_focus(&self) {
        let state = &self.inner.mnemonics;
        state.focused.set(true);
        if let Some(prev) = state.query.take() { prev.cancel(); }
        let modifier = self.mnemonic_modifier();
        if modifier == 0 { return; }
        let rt = self.widget().current_event_runtime().ok().flatten().or_else(|| self.decoration_runtime());
        let (Some(rt), Some(native)) = (rt, self.widget().get_window()) else { return; };
        let (mask, identity, ctx, weak, weak_rt) = (
            self.inner.accelerator_policy.get_default_mod_mask(), OwnerId::new(), rt.context(), self.downgrade(), rt.downgrade(),
        );
        let task = ctx.spawn_local(async move {
            let held = mnemonic_modifier_held(&native, modifier, mask).await;
            let Some(owner) = weak.upgrade() else { return; };
            {
                let mut slot = owner.inner.mnemonics.query.borrow_mut();
                if slot.as_ref().is_some_and(|q| q.identity == identity) { *slot = None; }
            }
            if let (true, Some(rt)) = (held, weak_rt.upgrade()) { owner.schedule_mnemonic_visibility(&rt); }
        });
        *state.query.borrow_mut() = Some(WindowMnemonicQuery { identity, context: ctx.downgrade(), task });
    }
    pub(crate) fn schedule_mnemonic_visibility(&self, runtime: &EventRuntime) {
        if self.inner.mnemonics.timer.borrow().is_some() { return; }
        let Some(timing) = runtime.timing_service().and_then(|t| t.upgrade()) else { return; };
        let weak = self.downgrade();
        if let Ok(timer) = timing.timeout(WINDOW_MNEMONIC_DELAY_MILLISECONDS, move || {
            let Some(owner) = weak.upgrade() else { return; };
            let fired = owner.inner.mnemonics.timer.take();
            if !owner.widget().is_destroyed() { let _ = owner.set_mnemonics_visible(true); }
            drop(fired);
        }) {
            *self.inner.mnemonics.timer.borrow_mut() = Some(timer);
        }
    }
    pub(crate) fn ensure_mnemonic_visibility_observer(&self) {
        if self.inner.mnemonics.observed.replace(true) { return; }
        let weak = self.downgrade();
        self.widget().connect_notify(Some("mnemonics-visible"), move |_| {
            if let Some(o) = weak.upgrade() {
                let current = || !o.widget().is_destroyed();
                let _ = o.widget().apply_label_mnemonics_visible(o.get_mnemonics_visible(), &current);
            }
        });
    }

    // ---- Focus, Backdrop, Window Policies, Close, Transient, Attachment ----

    pub fn set_position(&self, position: WindowPosition) -> Result<(), ToolkitError> {
        self.live()?;
        let prev = self.inner.flags.position.replace(position);
        if prev == WindowPosition::CenterAlways || position == WindowPosition::CenterAlways {
            self.inner.flags.position_pending.set(true);
            self.widget().queue_resize_no_redraw()?;
        }
        if prev != position { self.notify_property("window-position"); }
        if let Some(a) = self.native_adapter() { a.queue_placement(); }
        Ok(())
    }
    pub fn set_wmclass(&self, name: Option<&str>, class: Option<&str>) -> Result<(), ToolkitError> {
        if [name, class].into_iter().flatten().any(|v| v.contains('\0')) {
            return Err(win_err(ErrorKind::InvalidArgument, "window: invalid wm class"));
        }
        *self.inner.wm_class.borrow_mut() = WindowWmClass { name: name.map(Arc::from), class: class.map(Arc::from) };
        self.inner.flags.wm_class_explicit.set(true);
        Ok(())
    }
    fn observe_maximized(&self, maximized: bool) {
        if self.inner.flags.maximized.replace(maximized) != maximized {
            self.sync_window_state_classes();
            self.notify_property("is-maximized");
        }
    }

    fn sync_window_state_classes(&self) {
        if let Ok(style) = self.widget().get_style_context() {
            if self.is_maximized() {
                if !style.has_class("maximized") { let _ = style.add_class("maximized"); }
            } else if style.has_class("maximized") {
                style.remove_class("maximized");
            }
            if self.is_fullscreen() {
                if !style.has_class("fullscreen") { let _ = style.add_class("fullscreen"); }
            } else if style.has_class("fullscreen") {
                style.remove_class("fullscreen");
            }
        }
    }

    pub(crate) fn uses_unified_base_chrome(&self) -> bool {
        self.widget()
            .get_style_context()
            .is_ok_and(|s| s.has_class(WINDOW_DEFAULT_DECORATION_CLASS))
            || (self.is_dialog_window() && self.snapshot().titlebar.is_some())
    }

    pub(crate) fn is_maximized_or_fullscreen(&self) -> bool {
        self.is_maximized()
            || self.is_fullscreen()
            || self.widget().get_style_context().is_ok_and(|s| {
                s.has_class("maximized") || s.has_class("fullscreen")
            })
    }

    pub fn close(&self, runtime: &EventRuntime) -> Result<Option<TaskId>, ToolkitError> {
        if !self.widget().get_realized() { return Ok(None); }
        let (weak, weak_rt) = (self.downgrade(), runtime.downgrade());
        Ok(Some(runtime.context().spawn_local(async move {
            if let Some(w) = weak.upgrade().filter(|w| !w.widget().is_destroyed()) {
                let _ = w.dispatch_close(&weak_rt).await;
            }
        })))
    }
    pub(crate) fn close_attached(&self) -> Result<Option<TaskId>, ToolkitError> {
        if !self.widget().get_realized() { return Ok(None); }
        let rt = self.decoration_runtime().ok_or_else(|| win_err(ErrorKind::NotFound, "window close: missing native adapter"))?;
        self.close(&rt)
    }

    async fn dispatch_close(&self, runtime: &WeakEventRuntime) -> Result<(), ToolkitError> {
        let Some(native) = self.widget().get_window().filter(|n| !n.is_destroyed()) else { return Ok(()); };
        if !self.widget().get_realized() { return Ok(()); }
        if let Some(grab) = self.get_group().get_current_grab() {
            let owner = grab.widget_state().containing_window()
                .map_err(|e| ToolkitError::from_debug(ErrorDomain::Window, ErrorKind::Native, e))?;
            if owner.is_none_or(|o| o.owner_id() != self.owner_id()) { return Ok(()); }
        }
        let adapter = self.inner.native_bridge.borrow().upgrade()
            .ok_or_else(|| win_err(ErrorKind::NotFound, "window close: missing native adapter"))?;
        let id = GdkDeviceWindow::new(&native.get_display(), u64::from(native.native_window().id()))
            .map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window close: device", e))?;
        let win = GdkEventWindow::new(id, adapter.screen.identity(), None, None, 0)
            .map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window close: event", e))?;
        let mut event = GdkEvent::new(GdkEventType::Delete);
        event.set_window(Some(win)).map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window close: event", e))?;
        event.set_send_event(true);
        let rt = runtime.upgrade().ok_or_else(|| win_err(ErrorKind::Stale, "window close: stale"))?;
        let handled = rt.propagate_event(&self.widget(), &event)
            .map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window close: runtime", e))?;
        if !handled && !self.widget().is_destroyed() { self.widget().destroy(); }
        if self.widget().is_destroyed() {
            native.destroy().await.map_err(|e| win_fmt(ErrorKind::Native, "window close: native", e))?;
        }
        Ok(())
    }

    pub fn get_attached_to(&self) -> Option<WidgetState> {
        self.inner.attachment.borrow().as_ref().and_then(|b| b.widget.upgrade()).filter(|w| !w.is_destroyed())
    }
    pub fn set_attached_to(&self, widget: Option<&WidgetState>) -> Result<(), ToolkitError> {
        self.live()?;
        match (&self.inner.attachment.borrow().as_ref().map(|b| b.widget.upgrade()), widget) {
            (None, None) => return Ok(()),
            (Some(Some(cur)), Some(w)) if cur.shares_state_with(w) => return Ok(()),
            _ => {}
        }
        let mut ancestor = widget.cloned();
        while let Some(cand) = ancestor {
            if cand.shares_state_with(&self.widget()) {
                return Err(win_err(ErrorKind::InvalidArgument, "window: invalid attachment"));
            }
            ancestor = cand.container_parent().or_else(|| {
                cand.containing_window().ok().flatten()
                    .filter(|o| o.widget().shares_state_with(&cand))
                    .and_then(|o| o.get_attached_to())
            });
        }
        let binding = match widget {
            Some(w) => {
                let registration = w.register_attached_window(self)?;
                let weak = self.downgrade();
                let handler = w.connect_changed(move |change| {
                    if matches!(change, WidgetChange::Destroyed) && let Some(win) = weak.upgrade() {
                        let _ = win.set_attached_to(None);
                    }
                }).inspect_err(|_| w.unregister_attached_window(registration))?;
                Some(WindowAttachment { widget: w.downgrade(), handler, registration })
            }
            None => None,
        };
        drop(self.inner.attachment.replace(binding));
        let parent = widget.map(WidgetState::get_style_context).transpose()?;
        self.widget().get_style_context()?.set_parent(parent.as_ref())?;
        self.widget().queue_draw()?;
        self.notify_property("attached-to");
        Ok(())
    }
    pub(crate) fn retire_attached_source(&self, registration: OwnerId) {
        if self.inner.attachment.borrow().as_ref().is_some_and(|b| b.registration == registration)
            && self.set_attached_to(None).is_err()
        {
            drop(self.inner.attachment.take());
            if !self.widget().is_destroyed() { let _ = self.widget().clear_owned_style_parent(); }
        }
    }

    pub fn set_focus_visible(&self, visible: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.inner.focus_visible.replace(visible) != visible {
            self.notify_property("focus-visible");
            if !self.widget().is_destroyed() && let Some(f) = self.focused_widget_state() { f.queue_focus_draw()?; }
        }
        Ok(())
    }

    pub(crate) fn is_focused_for_input(&self) -> bool {
        if self.inner.window_type == WindowType::Popup {
            return self.transient_for().is_none_or(|p| p.is_focused_for_input());
        }
        if !self.accept_focus() { return true; }
        if self.widget().get_state_flags().contains(WidgetStateFlags::BACKDROP) { return false; }
        let state = &self.inner.focus_state;
        if let Some(wm) = state.wm_focused.get() { return wm || self.is_active(); }
        if state.ever_observed.get() {
            return self.is_active() || self.widget().get_window().is_some_and(|n| n.has_toplevel_focus_window());
        }
        if let Some(native) = self.widget().get_window() {
            let (mapped, focused) = native.mapped_focus_state();
            if mapped { return self.is_active() || focused; }
        }
        true
    }

    fn observe_wm_focus_state(&self, focused: bool) {
        let state = &self.inner.focus_state;
        state.ever_observed.set(true);
        state.wm_focused.set(Some(focused));
        let active = focused || state.active.get();
        self.sync_backdrop_state(!active);
        if !active { self.popdown_active_widget_menu(); }
    }
    #[cfg(test)]
    pub(crate) fn observe_wm_focus_state_for_test(&self, focused: bool) { self.observe_wm_focus_state(focused); }

    fn sync_backdrop_state(&self, backdrop: bool) {
        let w = self.widget();
        if w.is_destroyed() { return; }
        if backdrop != w.get_state_flags().contains(WidgetStateFlags::BACKDROP) {
            let _ = if backdrop { w.set_state_flags(WidgetStateFlags::BACKDROP, false) } else { w.unset_state_flags(WidgetStateFlags::BACKDROP) };
        }
    }

    fn update_focus_flag(&self, toplevel: bool, focused: bool) {
        let state = &self.inner.focus_state;
        let (flag, name) = if toplevel { (&state.toplevel, "has-toplevel-focus") } else { (&state.active, "is-active") };
        if flag.replace(focused) == focused { return; }
        let combined = state.toplevel.get() && state.active.get();
        if state.focused.replace(combined) != combined { let _ = self.propagate_focus_state(combined); }
        self.notify_property(name);
    }

    fn observe_focus_state(&self, focused: bool) {
        self.inner.focus_state.ever_observed.set(true);
        self.update_focus_flag(true, focused);
        self.update_focus_flag(false, focused);
        if focused {
            self.sync_backdrop_state(false);
            self.queue_mnemonic_focus();
        } else {
            self.inner.mnemonics.focused.set(false);
            let _ = self.set_mnemonics_visible(false);
            // Non-focusable hosts can receive focus-out during a popup grab
            // without losing input ownership. Match is_focused_for_input().
            if self.accept_focus() && !self.widget().get_window().is_some_and(|n| n.has_toplevel_focus_window()) {
                self.sync_backdrop_state(true);
                self.popdown_active_widget_menu();
            }
        }
    }
    pub(crate) fn observe_embedded_focus(&self, toplevel: bool, focused: bool) {
        self.update_focus_flag(toplevel, focused);
    }

    fn propagate_focus_state(&self, focused: bool) -> Result<(), ToolkitError> {
        let Some(target) = self.selected_focus() else { return Ok(()); };
        let widget = target.widget_state();
        if widget.shares_state_with(&self.widget()) || widget.has_focus() == focused { return Ok(()); }
        self.deliver_focus_change(&widget, focused)
    }

    fn deliver_focus_change(&self, widget: &WidgetState, focused: bool) -> Result<(), ToolkitError> {
        if focused && widget.is_destroyed() { return Ok(()); }
        let missing = || win_err(ErrorKind::Unavailable, "window focus state: missing native display");
        let id = if self.widget().is_destroyed() {
            self.widget().retained_native_display().ok_or_else(missing)?
        } else {
            self.widget().get_display().map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window focus state: display", e))?
        };
        let manager = id.native_display().ok_or_else(missing)?.get_device_manager();
        let native = widget.get_window();
        for kind in [GdkDeviceType::Master, GdkDeviceType::Slave, GdkDeviceType::Floating] {
            for device in &manager.list_devices(kind) {
                if device.get_source() != GdkInputSource::Keyboard { continue; }
                let event = match &native {
                    Some(native) => {
                        if device.get_device_type() != GdkDeviceType::Master
                            && native.get_device_events(device).map_err(|e| win_fmt(ErrorKind::Native, "window focus state: native", e))?.bits() == 0
                        {
                            continue;
                        }
                        GdkEvent::native_focus(native, Some(device.clone()), focused)
                            .map_err(|e| win_fmt(ErrorKind::Native, "window focus state: native", e))?
                    }
                    None => {
                        let mut ev = GdkEvent::new(GdkEventType::FocusChange);
                        ev.set_payload(GdkEventPayload::Focus { in_: focused }).map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window focus state: event", e))?;
                        ev.set_device(Some(device.clone())).map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window focus state: event", e))?;
                        ev
                    }
                };
                widget.send_window_focus_change(&event);
            }
        }
        Ok(())
    }

    fn retire_on_destroy(&self) {
        self.release_automatic_native(true);
        if self.inner.flags.has_user_ref_count.replace(false) {
            self.environment().hold_toolkit_reference(self, false);
        }
        self.inner.mnemonics.focused.set(false);
        self.retire_mnemonic_work();
        drop(self.inner.attachment.take());
        drop(std::mem::take(&mut *self.inner.accelerator_groups.borrow_mut()));
    }
    pub fn set_has_user_ref_count(&self, setting: bool) {
        if !self.widget().is_destroyed() && self.inner.flags.has_user_ref_count.replace(setting) != setting {
            self.environment().hold_toolkit_reference(self, setting);
        }
    }
    pub fn set_destroy_with_parent(&self, value: bool) {
        if !self.widget().is_destroyed() && self.inner.flags.destroy_with_parent.replace(value) != value {
            self.notify_property("destroy-with-parent");
            if let Some(a) = self.native_adapter() { a.queue_chrome(); }
            self.mark_owned_presentation_changed();
        }
    }
    pub fn transient_for(&self) -> Option<Window> {
        self.inner.transient_parent.borrow().as_ref().and_then(|b| b.parent.upgrade()).filter(|p| !p.widget().is_destroyed())
    }

    pub fn set_transient_for(&self, parent: Option<&Window>) -> Result<(), ToolkitError> {
        if parent.is_some_and(|p| p.owner_id() == self.owner_id()) {
            return Err(win_err(ErrorKind::InvalidArgument, "window: invalid transient parent"));
        }
        let retired = self.inner.transient_parent.borrow_mut().take();
        if let Some(group) = retired.as_ref().and_then(|b| b.inherited_group.clone())
            && self.explicit_group().is_some_and(|cur| cur.same_group(&group))
        {
            group.remove_window(self)?;
        }
        drop(retired);
        if let Some(parent) = parent {
            let mut binding = TransientParent {
                parent: parent.downgrade(), widget: parent.widget().downgrade(),
                handler: None, screen_handler: None, native_handlers: Vec::new(), inherited_group: None,
            };
            let weak = self.downgrade();
            binding.handler = Some(parent.widget().connect_changed(move |change| {
                if !matches!(change, WidgetChange::Destroyed) { return; }
                let Some(w) = weak.upgrade() else { return; };
                if w.inner.transient_parent.borrow_mut().take().is_none() { return; }
                if w.destroy_with_parent() { w.widget().destroy(); } else {
                    w.notify_property("transient-for");
                    if let Some(a) = w.native_adapter() { a.queue_chrome(); }
                    w.mark_owned_presentation_changed();
                }
            })?);
            for &kind in WINDOW_TRANSIENT_NATIVE_EVENTS {
                let weak = self.downgrade();
                let h = parent.widget().connect_native_lifecycle(kind, true, move |_| {
                    if let Some(w) = weak.upgrade() { w.mark_owned_presentation_changed(); }
                })?;
                binding.native_handlers.push((kind, h));
            }
            let (weak, weak_parent) = (self.downgrade(), parent.downgrade());
            binding.screen_handler = Some(parent.widget().connect_notify(Some("screen"), move |_| {
                if let (Some(w), Some(p)) = (weak.upgrade(), weak_parent.upgrade()) && let Some(s) = p.get_screen() {
                    w.record_err(w.request_screen(&s));
                }
            }));
            if let Some(screen) = parent.get_screen() { self.record_err(self.request_screen(&screen)); }
            let group = parent.get_group();
            if parent.has_group() || (self.get_window_type() == WindowType::Popup && !self.has_group() && !self.get_group().same_group(&group)) {
                group.add_window(self)?;
                binding.inherited_group = Some(group);
            }
            *self.inner.transient_parent.borrow_mut() = Some(binding);
        }
        self.notify_property("transient-for");
        if let Some(a) = self.native_adapter() { a.queue_chrome(); }
        self.mark_owned_presentation_changed();
        Ok(())
    }

    // ---- Default Widget & Focus Selection ----

    fn selection_valid(&self, widget: &WidgetState, descendant: bool) -> bool {
        !widget.is_destroyed() && (!descendant || widget.is_ancestor(&self.widget()).unwrap_or(false))
    }
    fn is_descendant(&self, widget: &WidgetState) -> Result<bool, ToolkitError> {
        Ok(!widget.shares_state_with(&self.widget()) && widget.is_ancestor(&self.widget())?)
    }

    fn selection_hook(&self, widget: &WidgetState, kind: SelectionKind) -> Result<SelectionHook, ToolkitError> {
        let reconcile = move |o: &Window| match kind {
            SelectionKind::Default => { o.reconcile_default_widget(); }
            SelectionKind::Focus => { o.reconcile_focus(); }
        };
        let window = self.widget();
        let (mut observed, mut current) = (Vec::new(), Some(widget.clone()));
        while let Some(member) = current.take() {
            if member.shares_state_with(&window) || member.is_destroyed() { break; }
            let weak = self.downgrade();
            let h = member.connect_changed(move |_| { if let Some(o) = weak.upgrade() { reconcile(&o); } })?;
            observed.push((member.downgrade(), h));
            current = member.container_parent();
        }
        let weak = self.downgrade();
        let owner_handler = self.connect_changed(move |_| { if let Some(o) = weak.upgrade() { reconcile(&o); } });
        Ok(SelectionHook { owner: self.downgrade(), owner_handler, observed })
    }

    fn default_state(&self, b: &WindowDefaultBinding) -> Option<WidgetState> {
        b.widget_state().filter(|w| self.selection_valid(w, b.descendant))
    }
    fn default_widget_state(&self) -> Option<WidgetState> {
        self.snapshot().default_widget.as_ref().and_then(|b| self.default_state(b))
    }
    pub fn get_default_widget(&self) -> Option<WindowDefaultTarget> { self.get_default_widget_binding()?.target() }
    pub fn get_default_widget_binding(&self) -> Option<WindowDefaultBinding> {
        self.snapshot().default_widget.clone().filter(|b| self.default_state(b).is_some())
    }
    pub fn get_default_button(&self) -> Option<Button> { self.get_default_widget()?.as_button() }
    pub fn set_default_widget(&self, object: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        self.set_default_target(object.cloned().map(WindowDefaultTarget::Widget))
    }
    pub fn set_default_button(&self, button: Option<&Button>) -> Result<(), ToolkitError> {
        self.live()?;
        self.set_default_target(button.cloned().map(WindowDefaultTarget::Button))
    }

    fn set_default_target(&self, requested: Option<WindowDefaultTarget>) -> Result<(), ToolkitError> {
        if requested.as_ref().is_some_and(|t| !t.widget_state().can_default()) {
            return Err(win_err(ErrorKind::InvalidArgument, "window: cannot default"));
        }
        let current = self.snapshot().default_widget.clone();
        let same = match (&requested, &current) {
            (None, None) => true,
            (Some(req), Some(b)) => self.default_state(b).is_some_and(|c| c.shares_state_with(&req.widget_state())),
            _ => false,
        };
        if same { return Ok(()); }
        let (old_w, new_w) = (current.as_ref().and_then(WindowDefaultBinding::widget_state), requested.as_ref().map(WindowDefaultTarget::widget_state));
        let (binding, hook) = match (&requested, &new_w) {
            (Some(target), Some(w)) => {
                let hook = self.selection_hook(w, SelectionKind::Default)?;
                let id = self.inner.next_default.get() + 1;
                self.inner.next_default.set(id);
                (Some(WindowDefaultBinding { id: WindowDefaultButtonId(id), target: target.downgrade(), descendant: self.is_descendant(w)? }), Some(hook))
            }
            _ => (None, None),
        };
        let (before, after) = self.install(|s| s.default_widget = binding);
        drop(self.inner.default_hook.replace(hook));
        let focus = self.focused_widget_state();
        if let Some(old) = &old_w {
            if focus.as_ref().is_none_or(|f| !f.shares_state_with(old)) || !old.receives_default() { old.set_default_state(false); }
            queue_default_redraw(old);
        }
        if let Some(new) = &new_w {
            if focus.as_ref().is_none_or(|f| !f.receives_default()) { new.set_default_state(true); }
            queue_default_redraw(new);
        }
        for w in old_w.iter().chain(new_w.iter()) { w.notify_property("has-default"); }
        self.publish(WindowChangeKind::DefaultButton, before, after);
        Ok(())
    }

    pub fn reconcile_default_widget(&self) -> bool {
        self.snapshot().default_widget.as_ref().is_some_and(|b| self.default_state(b).is_none())
            && self.set_default_target(None).is_ok()
    }
    fn focus_target(&self, b: &WindowFocusBinding) -> Option<OwnedWidget> {
        b.target().filter(|t| self.selection_valid(&t.widget_state(), true))
    }
    fn focused_widget_state(&self) -> Option<WidgetState> {
        self.snapshot().focus.as_ref().and_then(WindowFocusBinding::widget_state).filter(|w| self.selection_valid(w, true))
    }
    pub fn get_focus(&self) -> Option<OwnedWidget> {
        let initial = self.inner.initial_focus.borrow().clone();
        if let Some(initial) = initial {
            if let Some(target) = self.focus_target(&initial) { return Some(target); }
            self.inner.initial_focus.take();
        }
        self.selected_focus()
    }
    fn selected_focus(&self) -> Option<OwnedWidget> {
        self.snapshot().focus.as_ref().and_then(|b| self.focus_target(b))
    }
    pub fn get_focus_binding(&self) -> Option<WindowFocusBinding> {
        self.snapshot().focus.clone().filter(|b| b.widget_state().is_some_and(|w| self.selection_valid(&w, true)))
    }
    fn new_focus_binding(&self, object: &OwnedWidget) -> WindowFocusBinding {
        let id = self.inner.next_focus.get() + 1;
        self.inner.next_focus.set(id);
        WindowFocusBinding { id: WindowFocusId(id), target: object.downgrade() }
    }

    pub fn set_focus(&self, object: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        let Some(object) = object else {
            if let Some(f) = self.selected_focus() { f.widget_state().clear_window_focus_ancestors(self)?; }
            return self.set_focus_from_widget(None);
        };
        let widget = object.widget_state();
        if widget.is_destroyed() || !widget.can_focus() || !self.is_descendant(&widget)? {
            return Err(win_err(ErrorKind::InvalidArgument, "window: invalid focus"));
        }
        if self.widget().is_visible() { widget.grab_focus()?; }
        else { self.inner.initial_focus.replace(Some(self.new_focus_binding(object))); }
        Ok(())
    }
    pub(crate) fn set_focus_from_widget(&self, object: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        self.inner.initial_focus.borrow_mut().take();
        let same = match (object, self.focused_widget_state()) {
            (Some(o), Some(c)) => c.shares_state_with(&o.widget_state()) && o.widget_state().has_focus(),
            (None, None) => true,
            _ => false,
        };
        if same { Ok(()) } else { self.emit_set_focus(object) }
    }
    fn emit_set_focus(&self, object: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        let req = WindowFocusRequest { window: self.clone(), target: object.cloned() };
        self.inner.set_focus.emit(&req);
        if object.is_some() { self.live()?; }
        let res = self.set_focus_internal(object, true);
        self.inner.set_focus_after.emit(&req);
        res
    }

    fn focus_toplevel(&self, direction: WidgetFocusDirection) -> Result<bool, WidgetError> {
        let old = self.widget().get_focus_child();
        if let Some(old) = &old && old.child_focus(direction)? { return Ok(true); }
        if self.selected_focus().is_some() {
            if !matches!(direction, WidgetFocusDirection::TabForward | WidgetFocusDirection::TabBackward) { return Ok(false); }
            self.set_focus(None).map_err(|e| e.to_widget_error())?;
        }
        let s = self.snapshot();
        let (tb, content) = (s.titlebar.as_ref().map(|c| c.widget.clone()), s.content.as_ref().map(|c| c.widget.clone()));
        let mut order = if matches!(direction, WidgetFocusDirection::TabBackward | WidgetFocusDirection::Up | WidgetFocusDirection::Left) {
            [tb, content]
        } else {
            [content, tb]
        };
        if let Some(prev) = old && order[0].as_ref().is_some_and(|first| first.shares_state_with(&prev)) {
            order.swap(0, 1);
        }
        for child in order.into_iter().flatten() {
            if child.child_focus(direction)? { return Ok(true); }
        }
        Ok(false)
    }
    fn move_focus_toplevel(&self, req: &WidgetFocusRequest) -> Result<(), WidgetError> {
        req.widget.child_focus(req.direction)?;
        if req.widget.get_focus_child().is_none() && self.selected_focus().is_some() {
            self.set_focus(None).map_err(|e| e.to_widget_error())?;
        }
        Ok(())
    }

    fn initialize_focus_after_map(&self) -> Result<(), ToolkitError> {
        if !self.widget().is_visible() || self.snapshot().focus.is_some() { return Ok(()); }
        let initial = self.inner.initial_focus.borrow().clone().and_then(|i| self.focus_target(&i));
        if let Some(target) = initial { return self.set_focus(Some(&target)); }
        self.inner.initial_focus.take();
        let area = self.inner.dialog_action_area.borrow().clone().and_then(|a| a.upgrade());
        if let Some(area) = area {
            self.dialog_initial_focus(&area)?;
            if self.snapshot().focus.is_some() { return Ok(()); }
        }
        self.widget().child_focus(WidgetFocusDirection::TabForward)?;
        Ok(())
    }
    fn dialog_initial_focus(&self, area: &WidgetState) -> Result<(), ToolkitError> {
        let mut first: Option<WidgetState> = None;
        loop {
            self.widget().move_focus(WidgetFocusDirection::TabForward)?;
            let focus = self.focused_widget_state();
            let label = focus.as_ref().and_then(WidgetState::attached_label);
            if let Some(l) = &label && l.get_current_uri().is_none() { let _ = l.select_region(0, 0); }
            match (&first, &focus) {
                (None, _) => first = focus.clone(),
                (Some(f), Some(c)) if f.shares_state_with(c) => break,
                _ => {}
            }
            if label.is_none() { break; }
        }
        let focus = self.focused_widget_state();
        let (Some(default), Some(body)) = (self.default_widget_state(), area.owned_body()) else { return Ok(()); };
        for child in body.children()? {
            let child = child.widget_state();
            if focus.as_ref().is_none_or(|f| f.shares_state_with(&child)) && !child.shares_state_with(&default) {
                default.grab_focus()?;
                break;
            }
        }
        Ok(())
    }

    fn set_focus_internal(&self, object: Option<&OwnedWidget>, refresh_same: bool) -> Result<(), ToolkitError> {
        let before = self.snapshot();
        let (old, new) = (before.focus.as_ref().and_then(WindowFocusBinding::widget_state), object.map(OwnedWidget::widget_state));
        let same = match (&new, &before.focus) {
            (None, None) => true,
            (Some(n), Some(_)) => self.focused_widget_state().is_some_and(|c| c.shares_state_with(n)),
            _ => false,
        };
        if same && !(refresh_same && object.is_some()) { return Ok(()); }
        let selection = match (object, &new) {
            (Some(obj), Some(w)) => {
                if !self.is_descendant(w)? { return Err(win_err(ErrorKind::InvalidArgument, "window: invalid focus")); }
                Some((self.new_focus_binding(obj), self.selection_hook(w, SelectionKind::Focus)?))
            }
            _ => None,
        };
        let focused = || self.inner.focus_state.focused.get();
        let (old_flag, new_flag) = (old.as_ref().is_some_and(WidgetState::has_default), new.as_ref().is_some_and(WidgetState::has_default));
        let default_flag = self.default_widget_state().is_some_and(|w| w.has_default());
        let (old_freeze, new_freeze) = (old.as_ref().and_then(|w| w.freeze_property_notify()), new.as_ref().and_then(|w| w.freeze_property_notify()));
        let mut committed = before.clone();
        if let Some(old) = &old {
            let selected = self.default_widget_state();
            if old.receives_default() && selected.as_ref().is_none_or(|s| !s.shares_state_with(old)) {
                old.set_default_state(false);
                queue_default_redraw(old);
                if let Some(s) = &selected { s.set_default_state(true); }
            }
        }
        if before.focus.is_some() {
            committed = self.install(|s| s.focus = None).1;
            drop(self.inner.focus_hook.borrow_mut().take());
            if let Some(old) = &old {
                if focused() { let _ = self.deliver_focus_change(old, false); }
                old.notify_focus_selection();
            }
        }
        if let Some((binding, hook)) = selection {
            committed = self.install(|s| s.focus = Some(binding)).1;
            drop(self.inner.focus_hook.replace(Some(hook)));
            if let Some(new) = &new {
                let selected = self.default_widget_state();
                if new.receives_default() && selected.as_ref().is_none_or(|s| !s.shares_state_with(new)) {
                    if new.can_default() { new.set_default_state(true); }
                    if let Some(s) = &selected { s.set_default_state(false); }
                }
                if focused() { let _ = self.deliver_focus_change(new, true); }
                new.notify_focus_selection();
            }
        }
        if !same { self.publish(WindowChangeKind::Focus, before, committed); }
        if let Some(w) = self.default_widget_state() && default_flag != w.has_default() { queue_default_redraw(&w); }
        for (w, prev, freeze) in [(old, old_flag, old_freeze), (new, new_flag, new_freeze)] {
            if let Some(w) = w {
                if prev != w.has_default() { queue_default_redraw(&w); }
                if let Some(f) = freeze { f.finish(); }
            }
        }
        Ok(())
    }

    pub fn reconcile_focus(&self) -> bool {
        self.snapshot().focus.is_some() && self.focused_widget_state().is_none() && self.set_focus_internal(None, false).is_ok()
    }
    fn activate_selected(&self, kind: WindowActivationKind) -> bool {
        if self.widget().is_destroyed() { return false; }
        let focus = self.focused_widget_state();
        if kind == WindowActivationKind::Default
            && let Some(def) = self.default_widget_state().filter(WidgetState::is_effectively_sensitive)
            && !focus.as_ref().is_some_and(WidgetState::receives_default)
        {
            return activate_widget(&def);
        }
        focus.filter(WidgetState::is_effectively_sensitive).is_some_and(|f| activate_widget(&f))
    }
    pub(crate) fn activate_default(&self) -> bool { self.activate_selected(WindowActivationKind::Default) }
    pub(crate) fn activate_reported(&self, kind: WindowActivationKind) -> bool {
        if self.widget().is_destroyed() || self.inner.default_gate.get() != DefaultGate::Open { return false; }
        self.inner.default_gate.set(DefaultGate::Running);
        let _guard = DefaultGateGuard(&self.inner.default_gate);
        self.activate_selected(kind)
    }

    // ---- Policy Setters, Title, Slots, Titlebar, CSD, Layout ----

    fn set_snapshot_flag(&self, kind: WindowChangeKind, cur: bool, v: bool, set: impl FnOnce(&mut WindowSnapshot)) {
        if !self.widget().is_destroyed() && cur != v { self.commit(kind, set); }
    }
    pub fn set_accept_focus(&self, v: bool) { self.set_snapshot_flag(WindowChangeKind::AcceptFocus, self.accept_focus(), v, |s| s.accept_focus = v); }
    pub fn set_deletable(&self, v: bool) { self.set_snapshot_flag(WindowChangeKind::Deletable, self.deletable(), v, |s| s.deletable = v); }
    pub fn set_resizable(&self, v: bool) { self.set_snapshot_flag(WindowChangeKind::Resizable, self.resizable(), v, |s| s.resizable = v); }

    pub fn set_default_size(&self, width: i32, height: i32) {
        if self.widget().is_destroyed() { return; }
        let norm = |v: i32| { let v = v.max(UNSET_WINDOW_DEFAULT_SIZE); if v == 0 { 1 } else { v } };
        let size = WindowDefaultSize { width: norm(width), height: norm(height) };
        if self.default_size() != size {
            self.commit(WindowChangeKind::DefaultSize, |s| s.default_size = size);
            let _ = self.widget().queue_resize_no_redraw();
        }
    }

    fn adopt(&self, slot: WindowSlot, object: &OwnedWidget) -> Result<(WindowChildSnapshot, HandlerId, Option<TitlebarHook>), ToolkitError> {
        let (owner, widget) = (self.inner.owner, object.widget_state());
        widget.claim_container_parent(owner, &self.widget())?;
        let (weak, watched) = (self.downgrade(), widget.downgrade());
        let handler = widget.connect_changed(move |change| {
            let (Some(w), Some(watched)) = (weak.upgrade(), watched.upgrade()) else { return; };
            if !w.snapshot().child(slot).is_some_and(|c| c.widget.shares_state_with(&watched)) { return; }
            if matches!(change, WidgetChange::Destroyed) { let _ = w.replace(slot, None); }
            else { w.observe(WindowChangeKind::ChildState(slot)); }
        }).inspect_err(|_| widget.release_container_parent(owner))?;
        let hook = object.downcast_ref::<HeaderBar>().filter(|_| slot == WindowSlot::Titlebar).map(|header| {
            let (weak, source) = (self.downgrade(), header.downgrade());
            let cb_source = source.clone();
            let h = header.connect_changed(move |change| {
                if change.kind == HeaderBarChangeKind::Title && let (Some(w), Some(h)) = (weak.upgrade(), cb_source.upgrade()) {
                    w.forward_titlebar(&h);
                }
            });
            TitlebarHook { source, handler: h }
        });
        Ok((WindowChildSnapshot { object: object.clone(), widget }, handler, hook))
    }

    fn replace(&self, slot: WindowSlot, object: Option<&OwnedWidget>) -> Result<Option<OwnedWidget>, ToolkitError> {
        let old = self.snapshot().child(slot).cloned();
        match (&old, object) {
            (None, None) => return Ok(None),
            (Some(old), Some(obj)) if old.object.shares_object_with(obj) => return Ok(None),
            _ => {}
        }
        let mut transitions = Vec::new();
        if let Some(old) = old.as_ref().filter(|c| !c.widget.is_destroyed()) {
            transitions.push(old.widget.prepare_parent_transition(None)?);
        }
        if let Some(obj) = object { transitions.push(obj.widget_state().prepare_parent_transition(Some(&self.widget()))?); }
        let (child, handler, hook) = match object {
            Some(obj) => { let (c, h, hk) = self.adopt(slot, obj)?; (Some(c), Some(h), hk) }
            None => (None, None, None),
        };
        let header = hook.as_ref().and_then(|h| h.source.upgrade());
        let (before, after) = self.install(|s| s.set_child(slot, child));
        let (old_handler, old_hook) = {
            let mut st = self.inner.state.borrow_mut();
            let oh = std::mem::replace(&mut st.handlers[slot.index()], handler);
            let ok = if slot == WindowSlot::Titlebar { std::mem::replace(&mut st.titlebar_hook, hook) } else { None };
            (oh, ok)
        };
        if let Some(hk) = old_hook { hk.disconnect(); }
        if let Some(old) = &old {
            if let Some(h) = old_handler { old.widget.disconnect_changed(h); }
            old.widget.release_container_parent(self.inner.owner);
        }
        let published: Vec<_> = transitions.into_iter().map(|t| t.publish_now()).collect();
        if let Some(header) = header { self.forward_titlebar(&header); }
        self.publish(WindowChangeKind::Slot(slot), before, after);
        for res in published { res.map_err(|e| e.to_widget_error())?; }
        Ok(old.map(|c| c.object))
    }

    fn forward_titlebar(&self, header: &HeaderBar) {
        if self.snapshot().titlebar.as_ref().is_some_and(|c| c.widget.shares_state_with(&header.widget())) && !header.widget().is_destroyed() {
            let _ = self.set_title_internal(header.title().as_deref(), false);
        }
    }
    pub fn set_title(&self, title: Option<&str>) -> Result<(), ToolkitError> { self.set_title_internal(title, true) }
    fn set_title_internal(&self, title: Option<&str>, update_titlebar: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if title.is_some_and(|t| t.contains('\0')) { return Err(win_err(ErrorKind::InvalidArgument, "window: invalid title")); }
        if self.snapshot().title.as_deref() == title { return Ok(()); }
        let (before, after) = self.install(|s| s.title = title.map(Arc::from));
        if update_titlebar && let Some(h) = after.titlebar.as_ref().and_then(|c| c.object.downcast_ref::<HeaderBar>()) {
            let text: Arc<str> = after.title.clone().unwrap_or_else(|| Arc::from(""));
            let _ = h.set_title(Some(&*text));
        }
        self.publish(WindowChangeKind::Title, before, after);
        Ok(())
    }

    pub fn set_titlebar(&self, object: Option<&OwnedWidget>) -> Result<Option<OwnedWidget>, ToolkitError> {
        self.live()?;
        let had_titlebar = self.snapshot().client_decorations_requested();
        let widget = self.widget();
        let style = widget.get_style_context().map_err(|_| widget_unavail())?;
        let old = self.replace(WindowSlot::Titlebar, object)?;
        match object {
            None => {
                style.remove_class(WINDOW_CSD_STYLE_CLASS);
                style.remove_class(WINDOW_SOLID_CSD_STYLE_CLASS);
                style.remove_class(WINDOW_DEFAULT_DECORATION_CLASS);
                self.inner.flags.csd_rgba.set(false);
            }
            Some(tb) => {
                let shadow = self.get_screen().is_some_and(|s| s.is_composited() && s.get_rgba_visual().is_some());
                self.inner.flags.csd_rgba.set(shadow);
                style.add_class(if shadow { WINDOW_CSD_STYLE_CLASS } else { WINDOW_SOLID_CSD_STYLE_CLASS }).map_err(|_| widget_unavail())?;
                let tb_style = tb.widget_state().get_style_context().map_err(|_| widget_unavail())?;
                tb_style.add_class(WINDOW_TITLEBAR_STYLE_CLASS).map_err(|_| widget_unavail())?;
                if tb_style.has_class(WINDOW_DEFAULT_DECORATION_CLASS) {
                    style.add_class(WINDOW_DEFAULT_DECORATION_CLASS).map_err(|_| widget_unavail())?;
                } else {
                    style.remove_class(WINDOW_DEFAULT_DECORATION_CLASS);
                }
            }
        }
        if let Some(a) = self.native_adapter() { a.queue_chrome(); }
        self.update_titlebar()?;
        if had_titlebar != object.is_some() && widget.get_realized() { self.spawn_rerealize(widget.get_mapped()); }
        Ok(old)
    }

    pub(crate) fn request_csd(&self) { self.inner.flags.csd_requested.set(true); }
    pub(crate) fn enable_requested_csd(&self, screen: &GdkNativeScreen) -> Result<Option<GdkVisual>, ToolkitError> {
        if !self.inner.flags.csd_requested.get() { return Ok(None); }
        let visual = screen.get_rgba_visual().filter(|_| screen.is_composited());
        self.inner.flags.csd_rgba.set(visual.is_some());
        if visual.is_some() {
            self.widget().get_style_context().map_err(|_| widget_unavail())?.add_class(WINDOW_CSD_STYLE_CLASS).map_err(|_| widget_unavail())?;
        }
        Ok(visual)
    }
    pub fn set_child(&self, object: Option<&OwnedWidget>) -> Result<Option<OwnedWidget>, ToolkitError> {
        self.live()?;
        self.replace(WindowSlot::Content, object)
    }

    fn observe_base_change(&self, change: &WidgetChange) {
        if !matches!(change, WidgetChange::Destroyed) { self.observe(WindowChangeKind::BaseState); return; }
        self.inner.initial_focus.borrow_mut().take();
        if self.snapshot().focus.is_some() { let _ = self.emit_set_focus(None); }
        self.destroy_children();
        self.inner.keys_changed.disconnect_all();
        self.inner.set_focus.disconnect_all();
        self.inner.set_focus_after.disconnect_all();
    }
    fn destroy_children(&self) {
        self.announce_children_destroying();
        let before = self.snapshot();
        let after = Rc::new(WindowSnapshot { titlebar: None, content: None, default_widget: None, focus: None, ..(*before).clone() });
        let mut retired = {
            let mut st = self.inner.state.borrow_mut();
            let retired = State { snapshot: before.clone(), handlers: std::mem::take(&mut st.handlers), titlebar_hook: st.titlebar_hook.take() };
            st.snapshot = after.clone();
            retired
        };
        self.inner.flags.revision.set(self.inner.flags.revision.get().wrapping_add(1));
        clear_default_visuals(&before);
        self.inner.keys_queue.cancel();
        let _ = self.get_group().cleanup_window(self);
        drop(self.inner.default_hook.borrow_mut().take());
        drop(self.inner.focus_hook.borrow_mut().take());
        retired.release(self.inner.owner);
        for slot in [WindowSlot::Titlebar, WindowSlot::Content] {
            if let Some(c) = before.child(slot) { c.widget.destroy(); }
        }
        self.publish(WindowChangeKind::Destroyed, before, after);
    }
    fn announce_children_destroying(&self) {
        if !self.inner.flags.children_destroying_announced.replace(true) { self.inner.children_destroying.emit(self); }
    }

    fn layout_child(&self, slot: WindowSlot) -> Option<WidgetState> {
        let s = self.snapshot();
        let child = match slot { WindowSlot::Titlebar => s.titlebar.as_ref().filter(|_| s.decorated), WindowSlot::Content => s.content.as_ref() }?;
        let w = child.object.widget_state();
        (w.is_visible() && w.is_child_visible()).then_some(w)
    }
    fn measure_child(&self, slot: WindowSlot, axis: WidgetLayoutAxis, constraint: i32) -> Result<WidgetAxisSize, ToolkitError> {
        let Some(w) = self.layout_child(slot) else { return Ok(WidgetAxisSize { minimum: 0, natural: 0 }); };
        match (axis, constraint) {
            (WidgetLayoutAxis::Horizontal, -1) => w.get_preferred_width(),
            (WidgetLayoutAxis::Vertical, -1) => w.get_preferred_height(),
            (WidgetLayoutAxis::Horizontal, h) => w.get_preferred_width_for_height(h),
            (WidgetLayoutAxis::Vertical, width) => w.get_preferred_height_for_width(width),
        }
    }
    // A native child surface can cover its parent's overlay. Keep it inside the
    // frame on all three exposed edges. The title bar already covers the top.
    fn content_insets(&self) -> (i32, i32, i32) {
        let border = i32::from(self.widget().container_border_width());
        if self.widget().get_app_paintable() || !self.uses_unified_base_chrome()
            || self.is_maximized_or_fullscreen()
            || !crate::effects::current_effect_settings().effective_border_highlights().needs_rim_pass()
        {
            return (border, border, border);
        }
        let edge = border.max(crate::window_chrome::CLASSIC_OUTER_RIM_WIDTH_PX.ceil() as i32);
        let top = if self.layout_child(WindowSlot::Titlebar).is_some() { border } else { edge };
        (edge, top, edge)
    }
    pub fn measure_children(&self, axis: WidgetLayoutAxis, constraint: i32) -> Result<WidgetAxisSize, ToolkitError> {
        if constraint < -1 { return Err(invalid_req()); }
        let (side, top, bottom) = self.content_insets();
        let (pad, cross_pad) = match axis {
            WidgetLayoutAxis::Horizontal => (side * 2, top + bottom),
            WidgetLayoutAxis::Vertical => (top + bottom, side * 2),
        };
        let (title, child_c) = if axis == WidgetLayoutAxis::Horizontal && constraint >= 0 {
            let h = self.measure_child(WindowSlot::Titlebar, WidgetLayoutAxis::Vertical, -1)?.natural;
            (self.measure_child(WindowSlot::Titlebar, axis, h)?, constraint.saturating_sub(h).saturating_sub(cross_pad).max(0))
        } else {
            let inner = if constraint >= 0 { constraint.saturating_sub(cross_pad).max(0) } else { constraint };
            (self.measure_child(WindowSlot::Titlebar, axis, constraint)?, inner)
        };
        let mut content = self.measure_child(WindowSlot::Content, axis, child_c)?;
        let (rw, rh) = self.widget().size_request().as_signed();
        if rw < 0 && rh < 0 && (self.layout_child(WindowSlot::Content).is_none() || (content.natural == 0 && child_c <= 0)) {
            content.natural = WINDOW_EMPTY_CONTENT_NATURAL;
        }
        if self.layout_child(WindowSlot::Content).is_some() {
            content.minimum = content.minimum.checked_add(pad).ok_or_else(invalid_req)?;
            content.natural = content.natural.checked_add(pad).ok_or_else(invalid_req)?;
        }
        Ok(match axis {
            WidgetLayoutAxis::Horizontal => WidgetAxisSize { minimum: title.minimum.max(content.minimum), natural: title.natural.max(content.natural) },
            WidgetLayoutAxis::Vertical => WidgetAxisSize {
                minimum: title.minimum.checked_add(content.minimum).ok_or_else(invalid_req)?,
                natural: title.natural.checked_add(content.natural).ok_or_else(invalid_req)?,
            },
        })
    }
    pub fn allocate_children(&self, bounds: GdkRectangle) -> Result<(), ToolkitError> {
        if bounds.width <= 0 || bounds.height <= 0 { return Err(invalid_req()); }
        let title_h = self.measure_child(WindowSlot::Titlebar, WidgetLayoutAxis::Vertical, bounds.width)?.natural;
        if let Some(tb) = self.layout_child(WindowSlot::Titlebar) {
            tb.size_allocate(GdkRectangle { x: 0, y: 0, width: bounds.width, height: title_h.max(1) })?;
        }
        if let Some(content) = self.layout_child(WindowSlot::Content) {
            let (side, top, bottom) = self.content_insets();
            content.size_allocate(GdkRectangle {
                x: side, y: title_h.saturating_add(top),
                width: bounds.width.saturating_sub(2 * side).max(1),
                height: bounds.height.saturating_sub(title_h).saturating_sub(top + bottom).max(1),
            })?;
        }
        Ok(())
    }

    pub(crate) fn titlebar_shows_app_menu(&self) -> bool {
        self.snapshot().titlebar.as_ref().and_then(|c| c.object.downcast_ref::<HeaderBar>()).is_some_and(|h| h.shows_app_menu())
    }
    fn has_titlebar_header(&self, header: &HeaderBar) -> bool {
        self.snapshot().titlebar.as_ref().is_some_and(|c| c.object.widget_state().shares_state_with(&header.widget()))
    }
    pub(crate) fn run_title_button(&self, action: WindowControlRequest, toggle_maximized: bool) {
        let action = match (toggle_maximized, self.is_maximized()) {
            (true, true) => WindowControlRequest::Restore,
            (true, false) => WindowControlRequest::Maximize,
            (false, _) => action,
        };
        if let Some(a) = self.native_adapter() { a.queue_control_action(action); }
    }

    // ---- Icons & Application Binding ----

    pub fn get_icon(&self) -> Option<Arc<ImagePixels>> { self.get_icon_list().first().cloned() }
    pub fn get_icon_list(&self) -> Vec<Arc<ImagePixels>> {
        match &*self.inner.icon_source.borrow() { WindowIconSource::Pixels(i) => i.clone(), _ => Vec::new() }
    }
    pub fn get_icon_name(&self) -> Option<Arc<str>> {
        match &*self.inner.icon_source.borrow() { WindowIconSource::Name(n) => Some(n.clone()), _ => None }
    }
    fn resolve_icon_images(&self, source: &WindowIconSource) -> Result<Vec<Arc<ImagePixels>>, ToolkitError> {
        let env = self.environment();
        let theme = env.icon_theme();
        match source { WindowIconSource::Default => env.default_icon_source().images(&theme), src => src.images(&theme) }
    }
    fn commit_icon_source(&self, source: WindowIconSource) {
        let changed = match (&*self.inner.icon_source.borrow(), &source) {
            (WindowIconSource::Default, WindowIconSource::Default) => false,
            (WindowIconSource::Name(a), WindowIconSource::Name(b)) => a != b,
            _ => true,
        };
        if changed {
            let named = matches!(source, WindowIconSource::Name(_))
                || (matches!(source, WindowIconSource::Default) && matches!(*self.inner.icon_source.borrow(), WindowIconSource::Name(_)));
            self.inner.icon_source.replace(source);
            if named { self.notify_property("icon-name"); self.notify_property("icon-name"); } else { self.notify_property("icon"); }
        }
    }
    fn uses_themed_icon(&self) -> bool {
        match &*self.inner.icon_source.borrow() {
            WindowIconSource::Name(_) => true,
            WindowIconSource::Default => matches!(self.environment().default_icon_source(), WindowIconSource::Name(_)),
            WindowIconSource::Pixels(_) => false,
        }
    }
    pub(crate) async fn refresh_default_icon(&self) -> Result<(), ToolkitError> {
        if !matches!(*self.inner.icon_source.borrow(), WindowIconSource::Default) || self.widget().is_destroyed() || !self.inner.flags.using_default_icon.get() {
            return Ok(());
        }
        if let Some(a) = self.native_adapter() { a.synchronize_icons().await?; }
        Ok(())
    }
    async fn set_own_icon_source(&self, source: WindowIconSource) -> Result<(), ToolkitError> {
        self.live()?;
        if let Some(a) = self.native_adapter() { a.apply_icon_source(source).await }
        else { source.images(&self.environment().icon_theme())?; self.commit_icon_source(source); Ok(()) }
    }
    pub async fn set_icon(&self, image: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        self.set_own_icon_source(image.map_or(WindowIconSource::Default, |i| WindowIconSource::Pixels(vec![i]))).await
    }
    pub async fn set_icon_name(&self, name: Option<&str>) -> Result<(), ToolkitError> {
        self.set_own_icon_source(name.map_or(WindowIconSource::Default, |n| WindowIconSource::Name(Arc::from(n)))).await
    }

    pub fn get_application(&self) -> Option<Application> {
        (!self.widget().is_destroyed()).then(|| self.inner.application.borrow().as_ref().and_then(WeakApplication::upgrade)).flatten()
    }
    pub(crate) fn bind_application(&self, app: &Application) {
        if self.get_application().is_some_and(|c| c.same_application(app)) { return; }
        *self.inner.application.borrow_mut() = Some(app.downgrade());
        self.notify_property("application");
        self.widget().notify_action_groups_changed();
    }
    pub(crate) fn clear_application_if(&self, app: &WeakApplication) {
        if self.inner.application.borrow().as_ref().is_some_and(|c| c.same_weak(app)) { self.clear_application(); }
    }
    pub(crate) fn clear_application_inner(&self, app: &ApplicationInner) {
        if self.inner.application.borrow().as_ref().is_some_and(|c| c.points_to(app)) { self.clear_application(); }
    }
    fn clear_application(&self) {
        drop(self.inner.application.borrow_mut().take());
        self.notify_property("application");
        self.widget().notify_action_groups_changed();
    }

    // ---- Startup, Decorations, Modality, Context ----

    pub(crate) async fn prepare_startup_map(&self) -> Result<Option<WindowStartupMap>, ToolkitError> {
        let Some(adapter) = self.native_adapter() else { return Ok(None); };
        let job = WindowStartupMap::capture(&adapter);
        adapter.current()?;
        job.prepare_decorations().await?;
        job.prepare().await?;
        Ok(Some(job))
    }
    pub async fn set_startup_id(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        if value.is_some_and(|id| id.is_empty() || id.contains('\0')) { return Err(win_err(ErrorKind::Overflow, "window: invalid bounds")); }
        let id = value.map(Arc::<str>::from);
        *self.inner.startup_id.borrow_mut() = id.clone();
        let Some(adapter) = self.native_adapter().filter(|_| self.widget().get_realized()) else { return Ok(()); };
        adapter.current()?;
        let job = WindowStartupMap::capture(&adapter);
        job.prepare().await?;
        if id.as_deref().is_some_and(|s| s.starts_with(WINDOW_STARTUP_TIME_MARKER)) {
            let ts = startup_timestamp(id.as_deref());
            let time = if ts == 0 { X11FocusTime::current_time() }
                else { X11FocusTime::timestamp(ts).map_err(|e| win_fmt(ErrorKind::Native, "gdk window: native", e))? };
            adapter.present_with_time(time).await
        } else if self.widget().get_mapped() && self.environment().auto_startup_notification() {
            job.notify_mapped(false).await
        } else {
            Ok(())
        }
    }

    pub fn request_decorated(&self, value: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.get_decorated() == value { return Ok(()); }
        self.commit(WindowChangeKind::Decorated, |s| s.decorated = value);
        if let Some(a) = self.native_adapter() { a.queue_chrome(); }
        self.update_titlebar()?;
        self.notify_property("decorated");
        Ok(())
    }
    pub fn titlebar_policy_visible(&self) -> bool {
        self.get_decorated() && !self.is_fullscreen() && !(self.is_maximized() && self.get_hide_titlebar_when_maximized())
    }
    fn update_titlebar(&self) -> Result<(), ToolkitError> {
        if let Some(tb) = self.snapshot().titlebar.as_ref() {
            if let Some(header) = tb.object.downcast_ref::<HeaderBar>() {
                header.update_window_buttons().map_err(|e| {
                    if e.is(ErrorKind::Destroyed) { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed") }
                    else { win_err(ErrorKind::NotFound, "window: missing header bar") }
                })?;
            }
            let visible = self.titlebar_policy_visible();
            if tb.widget.is_child_visible() != visible { tb.widget.set_child_visible(visible)?; }
        }
        self.widget().queue_resize()
    }
    pub async fn set_decorated(&self, value: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.get_decorated() == value { return Ok(()); }
        self.commit(WindowChangeKind::Decorated, |s| s.decorated = value);
        let adapter = self.native_adapter();
        let res = async {
            if let Some(a) = &adapter { a.set_decorated(value && !self.snapshot().client_decorations_requested()).await?; }
            self.update_titlebar()
        }.await;
        if !self.widget().is_destroyed() { self.notify_property("decorated"); }
        if let Some(a) = &adapter { a.queue_chrome(); }
        res
    }

    pub(crate) fn inherit_modality(&self, parent: &Window) -> Result<(), ToolkitError> {
        match parent.widget_work_context() { Some(ctx) => self.configure_owned_presentation(&ctx, parent.get_modal()), None => Ok(()) }
    }
    pub(crate) fn request_owned_modal(&self, parent: Option<&Window>, modal: bool) -> Result<(), ToolkitError> {
        match parent.and_then(Window::widget_work_context).or_else(|| self.widget_work_context()) {
            Some(ctx) => self.configure_owned_presentation(&ctx, modal),
            None => { self.inner.owned_presentation.modal.set(Some(modal)); Ok(()) }
        }
    }
    pub(crate) fn configure_owned_presentation(&self, context: &MainContext, modal: bool) -> Result<(), ToolkitError> {
        if self.widget_work_context().is_none() { self.set_decoration_context(Some(context.clone()))?; }
        let p = &self.inner.owned_presentation;
        p.enabled.set(true);
        p.modal.set(Some(modal));
        if let Some(a) = self.native_adapter() {
            a.0.modal_requested.set(modal);
            a.synchronize_modal_grab()?;
            a.queue_owned_presentation()?;
        }
        Ok(())
    }
    fn mark_owned_presentation_changed(&self) {
        if self.inner.owned_presentation.enabled.get() && let Some(a) = self.native_adapter() {
            let _ = a.synchronize_modal_grab().and_then(|()| a.queue_owned_presentation());
        }
    }
    pub fn set_decoration_context(&self, context: Option<MainContext>) -> Result<(), ToolkitError> {
        self.live()?;
        self.inner.decoration_runtime.borrow_mut().take();
        let retired = self.inner.decoration_context.replace(context.as_ref().map(MainContext::downgrade)).and_then(|c| c.upgrade());
        if let Some(a) = self.native_adapter() {
            let p = &self.inner.owned_presentation;
            let tasks = [a.0.chrome.task.take(), p.task.take()];
            if let Some(retired) = &retired { for t in tasks.into_iter().flatten() { retired.cancel(t); } }
            p.pending.set(true);
            a.queue_chrome();
            if context.is_some() { let _ = a.queue_owned_presentation(); }
        }
        Ok(())
    }
    pub(crate) fn set_decoration_runtime(&self, runtime: &EventRuntime) -> Result<(), ToolkitError> {
        self.set_decoration_context(Some(runtime.context()))?;
        self.inner.decoration_runtime.replace(Some(runtime.downgrade()));
        Ok(())
    }
    pub fn set_modal(&self, modal: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let changed = self.get_modal() != modal;
        match (self.window_work_context(), self.native_adapter()) {
            (Some(ctx), Some(_)) => self.configure_owned_presentation(&ctx, modal)
                .map_err(|_| win_err(ErrorKind::InvalidArgument, "window: obsolete snapshot"))?,
            _ => self.inner.owned_presentation.modal.set(Some(modal)),
        }
        if changed { self.notify_property("modal"); }
        Ok(())
    }
    fn run_subclass_map_step(&self, mapped: bool) {
        let step = self.inner.subclass_map.borrow().clone();
        if let Some(step) = step { step(self, mapped); }
    }

    // ---- Screen, Fullscreen, Geometry, Automatic Native Realization, CSD ----

    pub fn get_screen(&self) -> Option<GdkNativeScreen> {
        self.widget().bound_native_screen().ok().flatten().or_else(|| self.environment().default_screen())
    }
    pub async fn set_screen(&self, screen: &GdkNativeScreen) -> Result<(), ToolkitError> {
        self.live()?;
        let prev = self.get_screen();
        if prev.as_ref().is_some_and(|c| same_native_screen(c, screen)) { return Ok(()); }
        if screen.get_display().is_closed() { return Err(stale_err()); }
        let widget = self.widget();
        let was_mapped = widget.get_mapped();
        if was_mapped { widget.unmap().await?; }
        if widget.get_realized() { widget.unrealize().await?; }
        self.commit_screen(screen, prev)?;
        if was_mapped { self.realize_and_map().await?; }
        Ok(())
    }
    async fn realize_and_map(&self) -> Result<(), ToolkitError> {
        self.widget().realize()?;
        match self.native_adapter() { Some(a) => a.remap().await?, None => drop(self.widget().map().await?) }
        Ok(())
    }
    fn commit_screen(&self, screen: &GdkNativeScreen, prev: Option<GdkNativeScreen>) -> Result<(), ToolkitError> {
        self.widget().bind_native_screen(Some(screen))?;
        self.publish_screen(prev)
    }
    fn publish_screen(&self, prev: Option<GdkNativeScreen>) -> Result<(), ToolkitError> {
        self.inner.flags.fullscreen_monitor.set(None);
        self.queue_keys_changed()?;
        self.widget().propagate_screen_changed(prev)?;
        self.notify_property("screen");
        Ok(())
    }
    fn spawn_rerealize(&self, was_mapped: bool) {
        let Some(ctx) = self.window_work_context() else { return; };
        let weak = self.downgrade();
        ctx.spawn_local(async move {
            if let Some(w) = weak.upgrade() { let res = w.rerealize(was_mapped).await; w.record_err(res); }
        });
    }
    fn request_screen(&self, screen: &GdkNativeScreen) -> Result<(), ToolkitError> {
        let prev = self.get_screen();
        if prev.as_ref().is_some_and(|c| same_native_screen(c, screen)) { return Ok(()); }
        let widget = self.widget();
        if !widget.get_realized() { return self.commit_screen(screen, prev); }
        if screen.get_display().is_closed() { return Err(stale_err()); }
        if self.window_work_context().is_none() { return Err(rejected_err()); }
        let was_mapped = widget.get_mapped();
        widget.retarget_native_screen(screen)?;
        self.publish_screen(prev)?;
        self.spawn_rerealize(was_mapped);
        Ok(())
    }
    async fn rerealize(&self, was_mapped: bool) -> Result<(), ToolkitError> {
        let widget = self.widget();
        widget.unmap().await?;
        widget.unrealize().await?;
        if was_mapped && widget.is_visible() && !widget.is_destroyed() { self.realize_and_map().await?; }
        Ok(())
    }

    pub async fn fullscreen_on_monitor(&self, screen: &GdkNativeScreen, monitor: usize) -> Result<(), ToolkitError> {
        if !screen.get_monitor(monitor).is_some_and(|m| m.is_valid()) { return Err(wrong_prop_err()); }
        self.set_screen(screen).await?;
        self.inner.flags.fullscreen_monitor.set(Some(monitor));
        if let Some(a) = self.native_adapter() { a.fullscreen_on_monitor(screen, monitor).await?; }
        Ok(())
    }

    fn creates_own_native(&self) -> bool {
        let w = self.widget();
        self.get_window_type() == WindowType::Toplevel && !w.has_container_parent() && !w.get_realized()
            && w.get_window().is_none() && self.native_adapter().is_none()
            && !self.inner.flags.offscreen.get() && self.environment().native_services().is_some()
    }
    fn allocate_configure_request(&self, (width, height): (i32, i32)) -> Result<(), ToolkitError> {
        self.inner.flags.configure_request.set(Some((width, height)));
        self.widget().size_allocate(GdkRectangle { x: 0, y: 0, width, height })
    }
    fn toplevel_check_resize(&self) -> Result<bool, ToolkitError> {
        let w = self.widget();
        let applies = w.get_realized() && w.is_visible() && !w.has_container_parent()
            && !self.inner.flags.offscreen.get() && self.inner.plug_role.borrow().is_none();
        let Some(adapter) = self.native_adapter().filter(|_| applies) else { return Ok(false); };
        match adapter.0.pending_configure.take() {
            Some(geometry) => adapter.allocate_configured(geometry)?,
            None => self.move_resize(&adapter)?,
        }
        Ok(true)
    }
    fn move_resize(&self, adapter: &WindowNative) -> Result<(), ToolkitError> {
        let widget = self.widget();
        if let Some(bounds) = adapter.0.physical_bounds.get() {
            let alloc = WindowNative::physical_allocation(bounds, adapter.0.native.get_scale_factor())
                .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {e:?}")))?;
            return self.allocate_configure_request((alloc.width, alloc.height));
        }
        let current = widget.allocation();
        // A child relayout must respect the window manager's assigned size.
        // Only initial placement and fixed-size dialogs negotiate their size.
        let req = if self.resizable() { self.current_size() } else { self.requested_size() };
        if self.inner.flags.configure_request.get() == Some(req) || req == (current.width, current.height) {
            self.inner.flags.configure_request.set(Some(req));
            return widget.size_allocate(current);
        }
        let Some(ctx) = self.widget_work_context() else { return widget.size_allocate(current); };
        let (resized, weak) = (adapter.clone(), self.downgrade());
        ctx.spawn_local(async move {
            let res = resized.resize(f64::from(req.0), f64::from(req.1)).await;
            if let Some(w) = weak.upgrade() { w.record_err(res); }
        });
        self.allocate_configure_request(req)
    }
    fn present_visibility_now(&self) {
        let w = self.widget();
        if !w.is_destroyed() && !w.has_container_parent() && let Some(a) = self.native_adapter() {
            self.record_err(a.reconcile_owned_presentation_now());
        }
    }
    fn realize_on_show(&self) {
        let w = self.widget();
        if !w.is_destroyed() && self.creates_own_native() && self.get_screen().is_some() { self.record_err(w.realize()); }
    }
    fn requested_size(&self) -> (i32, i32) {
        let d = self.default_size();
        let unset = Requisition { width: 1, height: 1 };
        let (min, nat) = self.widget().get_preferred_size().unwrap_or((unset, unset));
        let axis = |def: i32, min: i32, nat: i32| if def > 0 { def.max(min) } else { nat }.max(1);
        (axis(d.width, min.width, nat.width), axis(d.height, min.height, nat.height))
    }
    fn current_size(&self) -> (i32, i32) {
        let w = self.widget();
        if w.get_mapped() { let a = w.allocation(); (a.width, a.height) } else { self.requested_size() }
    }
    fn initial_native_geometry(&self, scale: ScaleFactor, root: ScaleFactor, (w, h): (i32, i32)) -> Result<X11WindowGeometry, ToolkitError> {
        let inv = || ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: window: invalid bounds");
        let edge = |v: i32| scale.snap_edge(i64::from(v)).map_err(|_| inv())?.try_into().ok().filter(|e: &u16| *e > 0).ok_or_else(inv);
        let coord = |v: i32| root.snap_edge(i64::from(v)).map_err(|_| inv())?.try_into().map_err(|_| inv());
        let (x, y) = self.inner.flags.initial_position.get().unwrap_or((0, 0));
        Ok(X11WindowGeometry { x: coord(x)?, y: coord(y)?, width: edge(w)?, height: edge(h)? })
    }

    pub fn parse_geometry(&self, text: &str) -> bool {
        let plan = match self.plan_geometry(text) {
            Ok(Some(p)) => p,
            Ok(None) => return false,
            Err(e) => { self.inner.native_failure.replace(Some(e)); return true; }
        };
        let Some(adapter) = self.native_adapter().filter(|_| self.widget().get_realized()) else {
            if plan.position.is_some() { self.inner.flags.initial_position.set(plan.position); }
            return true;
        };
        let Some(ctx) = self.window_work_context() else {
            self.inner.native_failure.replace(Some(rejected_err()));
            return true;
        };
        let weak = self.downgrade();
        ctx.spawn_local(async move {
            let res = adapter.apply_geometry_plan(plan).await;
            if let Some(w) = weak.upgrade() { w.record_err(res); }
        });
        true
    }
    fn plan_geometry(&self, text: &str) -> Result<Option<WindowGeometryPlan>, ToolkitError> {
        let Some(spec) = WindowGeometrySpec::parse(text) else { return Ok(None); };
        let size_set = spec.width.is_some() || spec.height.is_some();
        let (w, h) = (spec.width.unwrap_or(UNSET_WINDOW_DEFAULT_SIZE), spec.height.unwrap_or(UNSET_WINDOW_DEFAULT_SIZE));
        if size_set && w >= UNSET_WINDOW_DEFAULT_SIZE && h >= UNSET_WINDOW_DEFAULT_SIZE { self.set_default_size(w, h); }
        let (cw, ch) = self.current_size();
        let (sw, sh) = self.get_screen().map_or((0, 0), |s| (s.get_width() as i32, s.get_height() as i32));
        let mut x = spec.x.unwrap_or(0);
        let mut y = spec.y.unwrap_or(0);
        if spec.from_bottom { y = sh.wrapping_sub(ch).wrapping_add(y); }
        if spec.from_right { x = sw.wrapping_sub(cw).wrapping_add(x); }
        let pos_set = spec.x.is_some() || spec.y.is_some();
        let mut hints = self.inner.flags.geometry_hints.get();
        if pos_set {
            let gravity = match (spec.from_right, spec.from_bottom) {
                (false, false) => GdkGravity::NorthWest, (true, false) => GdkGravity::NorthEast,
                (false, true) => GdkGravity::SouthWest, (true, true) => GdkGravity::SouthEast,
            };
            let changed = self.get_gravity() != gravity;
            hints.gravity = Some(gravity);
            hints.user_position = true;
            if changed { self.inner.flags.geometry_hints.set(hints); self.notify_property("gravity"); }
        }
        if size_set { hints.user_size = true; }
        self.inner.flags.geometry_hints.set(hints);
        Ok(Some(WindowGeometryPlan { hints, position: pos_set.then_some((x.max(0), y.max(0))) }))
    }

    fn is_dialog_window(&self) -> bool {
        self.inner.dialog_action_area.borrow().is_some()
            || self.requested_type_hint() == GdkWindowTypeHint::Dialog
            || (self.get_modal() && self.transient_for().is_some())
    }
    pub fn set_rounded_corners(&self, enabled: bool) {
        self.inner.flags.rounded_corners.set(enabled);
        self.sync_window_shape();
    }

    fn resolve_widget_css_radii(widget: &WidgetState, width: u32, height: u32) -> [f64; 4] {
        widget
            .get_style_context()
            .ok()
            .and_then(|ctx| ctx.capture().ok())
            .map(|snap| {
                let css = snap.computed();
                let (wf, hf) = (f64::from(width.max(1)), f64::from(height.max(1)));
                let res = |c: crate::css::CssCornerRadius| c.x.resolve(wf).min(c.y.resolve(hf)).max(0.0);
                [
                    res(css.border_radii.top_left),
                    res(css.border_radii.top_right),
                    res(css.border_radii.bottom_right),
                    res(css.border_radii.bottom_left),
                ]
            })
            .unwrap_or([0.0; 4])
    }

    pub fn corner_radii(&self, width: u32, height: u32) -> [f64; 4] {
        self.resolved_corner_radii(width, height)
    }

    pub(crate) fn resolved_corner_radii(&self, width: u32, height: u32) -> [f64; 4] {
        if self.is_maximized_or_fullscreen() {
            return [0.0; 4];
        }
        let snap = self.snapshot();
        let titled = snap.titlebar.is_some();
        let mut css = Self::resolve_widget_css_radii(&self.widget(), width, height);
        if let Some(bar) = snap.titlebar.as_ref() {
            let bar_r = Self::resolve_widget_css_radii(&bar.widget, width, height);
            css[0] = css[0].max(bar_r[0]);
            css[1] = css[1].max(bar_r[1]);
        }
        let corners_enabled = crate::effects::current_effect_settings().effective_corners().enabled;
        let fallback = if !corners_enabled {
            [0.0; 4]
        } else if self.inner.flags.rounded_corners.get()
            || self.is_dialog_window()
            || (titled && self.get_decorated())
        {
            [CSD_CORNER_RADIUS; 4]
        } else {
            [0.0; 4]
        };
        [
            css[0].max(fallback[0]),
            css[1].max(fallback[1]),
            css[2].max(fallback[2]),
            css[3].max(fallback[3]),
        ]
    }

    fn sync_window_shape(&self) {
        if self.inner.flags.offscreen.get() { return; }
        let Some(native) = self.widget().get_window() else { return; };
        let bounds = self.widget().allocation();
        if bounds.width <= 0 || bounds.height <= 0 { return; }
        let (w, h) = (bounds.width as u32, bounds.height as u32);
        let titled = self.snapshot().titlebar.is_some();
        let plain = !self.get_decorated() || self.is_maximized() || self.is_fullscreen();
        native.set_client_shadow(titled && !plain);
        let radii = self.resolved_corner_radii(w, h);
        let has_radius = radii.iter().any(|&r| r > 0.0);
        if !has_radius && !titled && !self.inner.flags.rounded_corners.get() && !self.is_dialog_window() {
            let _ = native.queue_rounded_bounding_shape(w, h, [0.0; 4]);
            return;
        }
        let _ = native.queue_rounded_bounding_shape(w, h, radii);
    }

    /// Installs the unified HexTk base window HeaderBar decoration (shared by Window,
    /// DialogWindow, Assistant, AboutDialog, FileChooserDialog, and all Window subclasses).
    pub fn install_base_header_bar(
        &self,
        title: Option<&str>,
        show_close_button: bool,
    ) -> Result<HeaderBar, ToolkitError> {
        let bar = HeaderBar::new().map_err(|_| widget_unavail())?;
        bar.set_has_subtitle(false).map_err(|_| widget_unavail())?;
        bar.set_spacing(crate::window_chrome::CLASSIC_BUTTON_GAP_PX);
        bar.set_title(title).map_err(|_| widget_unavail())?;
        let w = bar.widget();
        if let Ok(style) = w.get_style_context() {
            let _ = style.add_class(WINDOW_DEFAULT_DECORATION_CLASS);
        }
        bar.set_show_close_button(show_close_button);
        w.set_visible(true)?;
        self.set_titlebar(Some(&OwnedWidget::new(bar.clone())))?;
        Ok(bar)
    }

    /// Installs the default base window decoration if no title bar has been installed yet.
    pub fn install_default_csd_titlebar(&self) -> Result<(), ToolkitError> {
        if self.snapshot().titlebar.is_some() {
            return Ok(());
        }
        let title = self.snapshot().title.clone();
        self.install_base_header_bar(title.as_deref(), true)?;
        Ok(())
    }

    /// Renders this window (including its unified base window chrome, title bar, controls,
    /// and children) into an offscreen RGBA CpuSurface at the given logical size and scale.
    pub fn render_offscreen_surface(
        &self,
        width: u32,
        height: u32,
        scale: ScaleFactor,
    ) -> Result<CpuSurface, ToolkitError> {
        let logical = PixelDimensions::new(width.max(1), height.max(1))?;
        let phys_w = scale
            .snap_edge(i64::from(logical.width()))
            .unwrap_or(i64::from(logical.width()))
            .max(1) as u32;
        let phys_h = scale
            .snap_edge(i64::from(logical.height()))
            .unwrap_or(i64::from(logical.height()))
            .max(1) as u32;
        let phys = PixelDimensions::new(phys_w, phys_h)?;
        let widget = self.widget();
        self.inner.flags.raster_scale.set(scale);
        let was_realized = widget.get_realized();
        let prev_offscreen = self.inner.flags.offscreen.replace(true);
        let res = (|| -> Result<CpuSurface, ToolkitError> {
            widget.show_all()?;
            widget.size_allocate(GdkRectangle {
                x: 0,
                y: 0,
                width: logical.width() as i32,
                height: logical.height() as i32,
            })?;
            if !widget.get_realized() {
                widget.set_realized(true)?;
            }
            if !widget.get_mapped() {
                drive_raster(widget.map())?;
            }
            drive_raster(widget.sync_raster_descendants())?;
            widget.refresh_scale_subtree()?;
            let staged = Rc::new(RefCell::new(CpuSurface::new(phys, RgbaPixel::TRANSPARENT)?));
            let ctx = WidgetDrawContext::new(staged.clone(), logical.bounds())
                .with_scale(scale)?
                .with_direct_surface(true);
            widget.draw_checked(&ctx)?;
            let mut frame = staged.borrow().clone();
            // Native uploads clip the composed frame. Apply the same coverage
            // here so overlapping title, body and rim layers cannot fill the arc.
            if self.uses_unified_base_chrome() && !widget.get_app_paintable() {
                let factor = f64::from(scale.numerator()) / f64::from(scale.denominator());
                let radii = self.resolved_corner_radii(logical.width(), logical.height()).map(|r| r * factor);
                if radii.iter().any(|&r| r > 0.0) {
                    let mut pixels = frame.into_pixels();
                    crate::gdk_window::clip_rounded_pixels(
                        &mut pixels, phys_w as usize, 0, 0, phys_w as i32, phys_h as i32, radii,
                    );
                    frame = CpuSurface::from_pixels(phys, pixels)?;
                }
            }
            Ok(frame)
        })();
        if !was_realized && widget.get_realized() {
            let _ = drive_raster(widget.unrealize());
        }
        self.inner.flags.offscreen.set(prev_offscreen);
        res
    }

    fn realize_native_toplevel(&self) -> Result<(), ToolkitError> {
        let missing = || ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window");
        let services = self.environment().native_services().ok_or_else(missing)?;
        let screen = match self.widget().bound_native_screen()? { Some(s) => s, None => services.displays.get_default_screen().ok_or_else(missing)? };
        let display = services.displays.list_displays().into_iter().find(|d| d.identity() == screen.get_display()).ok_or_else(native_stale)?;
        let windows = GdkWindowDisplay::from_native(&display)?;
        let (x, y) = self.inner.flags.initial_position.get().unwrap_or((0, 0));
        let scale = screen.get_monitor_at_point(f64::from(x), f64::from(y))
            .and_then(|i| screen.get_monitor_scale_factor(i)).unwrap_or_else(|| screen.get_root_scale_factor());
        self.widget().adopt_native_screen(&screen)?;
        if self.widget().bound_settings()?.is_none() && let Ok(s) = screen.get_settings() { self.widget().set_settings(Some(s))?; }
        if (self.is_dialog_window() || !display.worker().supports_server_decorations())
            && self.get_window_type() == WindowType::Toplevel && self.get_decorated()
            && self.inner.plug_role.borrow().is_none() && self.snapshot().titlebar.is_none()
        {
            let _ = self.install_default_csd_titlebar();
        }
        let req = self.requested_size();
        let _ = self.allocate_configure_request(req);
        let geom = self.initial_native_geometry(scale, screen.get_root_scale_factor(), req)?;
        self.enable_requested_csd(&screen).map_err(|_| native_stale())?;
        let events = self.toplevel_realize_events();
        let wants_alpha = self.inner.flags.csd_rgba.get()
            || self.is_dialog_window()
            || self.inner.flags.rounded_corners.get()
            || self.snapshot().titlebar.is_some()
            || self
                .resolved_corner_radii(req.0.max(1) as u32, req.1.max(1) as u32)
                .iter()
                .any(|&r| r > 0.0);
        let visual = screen
            .get_rgba_visual()
            .filter(|_| wants_alpha && (display.worker().is_wayland() || screen.is_composited()))
            .map_or_else(|| screen.get_system_visual().native_description(), |v| v.native_description());
        let parent = self.inner.plug_role.borrow().as_ref().and_then(|r| r.parent);
        let owner = self.clone();
        display.worker().wait_native(async move {
            let native = windows.create_output_with_events(parent.unwrap_or_else(|| screen.get_root_window()), geom, events, scale, visual, false).await?.window;
            let res = owner.adopt_automatic_native(&native, &screen, &display, &services).await;
            if res.is_err() { owner.rollback_automatic_native(&native); }
            res
        }).map_err(|_| native_stale())?
    }
    fn toplevel_realize_events(&self) -> GdkEventMask {
        let events = self.widget().get_events();
        if self.inner.plug_role.borrow().is_some() { return events.union(CHILD_PLUG_EVENTS); }
        let csd = self.inner.flags.csd_requested.get() || self.snapshot().client_decorations_requested();
        let events = events.union(TOPLEVEL_REALIZE_EVENTS);
        if self.get_decorated() && csd { events.union(GdkEventMask::POINTER_MOTION) } else { events }
    }
    async fn adopt_automatic_native(
        &self, native: &GdkWindow, screen: &GdkNativeScreen, display: &GdkNativeDisplay, services: &WindowNativeServices,
    ) -> Result<(), ToolkitError> {
        if self.inner.plug_role.borrow().is_none() { native.register_delete_protocol().await?; }
        let widget = self.widget();
        widget.adopt_native_screen(screen)?;
        widget.set_has_window(true)?;
        widget.set_window(Some(native.clone()))?;
        widget.register_window(native.clone())?;
        self.sync_window_shape();
        WindowNative::initialize_wm_class(self, native, display).await?;
        let hints = self.inner.flags.initial_hints.get();
        if let Some(hint) = hints.type_hint { native.set_type_hint(hint).await?; }
        if let Some(skip) = hints.skip_taskbar { native.set_skip_taskbar_hint(skip).await?; }
        if let Some(mon) = self.inner.flags.fullscreen_monitor.get() { native.fullscreen_on_monitor(screen, mon).await?; }
        widget.set_realized(true)?;
        let adapter = WindowNative::bind(self, native, display).await?;
        let geom = self.inner.flags.geometry_hints.get();
        if geom.gravity.is_some() || geom.user_position || geom.user_size { adapter.set_geometry_hints(geom).await?; }
        self.inner.automatic_native.replace(Some(WindowAutomaticNative { adapter, native: native.clone(), events: services.events.clone() }));
        services.events.register_owned_native_window(native, &widget).await.map_err(|_| native_stale())?;
        if display.get_monitor(0).is_some_and(|m| m.native_output().native_id() != 0) {
            display.watch_output_changes().await.map_err(|_| native_stale())?;
        }
        native.set_follow_output_scale(true).await?;
        self.configure_owned_presentation(&services.events.context(), self.get_modal())
    }
    fn rollback_automatic_native(&self, native: &GdkWindow) {
        self.release_automatic_native(false);
        let w = self.widget();
        if w.get_window().is_some_and(|cur| cur.native_window() == native.native_window()) {
            let _ = w.set_realized(false);
            let _ = w.unregister_window(native);
            let _ = w.set_window(None);
        }
        let _ = native.destroy_queued();
    }
    fn release_automatic_native(&self, destroy: bool) {
        let Some(WindowAutomaticNative { adapter, native, events }) = self.inner.automatic_native.borrow_mut().take() else { return; };
        drop(adapter);
        if let Ok(win) = GdkDeviceWindow::new(&native.get_display(), u64::from(native.native_window().id())) {
            events.unregister_window(&win);
        }
        if destroy && !native.is_destroyed() { let _ = native.destroy_queued(); }
    }
    pub fn titlebar_policy(&self, gesture: WindowTitlebarGesture) -> Result<WindowTitlebarAction, ToolkitError> {
        let settings = self.widget().bound_settings()
            .map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window titlebar action: widget", e))?
            .ok_or_else(|| win_err(ErrorKind::NotFound, "window titlebar action: missing settings"))?;
        let val = settings.get(gesture.setting_name())
            .map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window titlebar action: settings", e))?;
        let SettingValue::Text(val) = val else { return Err(win_err(ErrorKind::InvalidArgument, "window titlebar action: wrong type")); };
        Ok(WindowTitlebarAction::from_setting(val.as_deref()))
    }
}

fn register_live_window(inner: &Rc<Inner>) {
    crate::island::register_live_window(&Window { inner: inner.clone() });
}

pub(crate) fn apply_global_gpu_preference_on_current_island() {
    let windows = crate::island::live_windows_on_current_island();
    for w in windows {
        if w.inner.flags.gpu_preference.get().is_some() { continue; }
        if let Some(n) = w.widget().get_window() && n.gpu_preference_override().is_none() { n.reset_gpu_presenter(); }
        let _ = w.widget().queue_draw();
    }
    crate::island::note_gpu_preference_applied_on_current_island();
}

pub(crate) fn notify_global_gpu_preference_changed() {
    let origin = crate::island::current_island_id_if_bound();
    if origin.is_some() {
        apply_global_gpu_preference_on_current_island();
    }
    crate::island::broadcast_gpu_preference_changed(origin);
}

impl Window {
    /// Spawns a top-level Window on its own dedicated UI Island OS thread and MainLoop.
    /// Destroying the window automatically exits the island loop cleanly.
    pub fn spawn_on_own_thread<F>(
        name: impl Into<String>,
        init: F,
    ) -> Result<crate::island::IslandHandle, ToolkitError>
    where
        F: FnOnce(&Window, &crate::island::UiIslandSession) + Send + 'static,
    {
        crate::island::UiIsland::spawn(name, move |session| {
            let window = Window::new();
            session.retain(window.clone());
            let main_loop = session.main_loop().clone();
            let _ = window.widget().connect_changed(move |change| {
                if matches!(change, WidgetChange::Destroyed) {
                    main_loop.main_quit();
                }
            });
            init(&window, session);
        })
    }
}

// ---------------------------------------------------------------------------
// WindowNative, WindowNativePopup, Placement, Startup & Chrome Sync
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum WindowNativeValue {
    Boolean(bool), Integer(i32), Number(f64), Text(Option<String>),
    TypeHint(GdkWindowTypeHint), Gravity(GdkGravity), Image(Option<Arc<ImagePixels>>),
}
impl PartialEq for WindowNativeValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Boolean(a), Self::Boolean(b)) => a == b,
            (Self::Integer(a), Self::Integer(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::TypeHint(a), Self::TypeHint(b)) => a == b,
            (Self::Gravity(a), Self::Gravity(b)) => a == b,
            (Self::Image(None), Self::Image(None)) => true,
            (Self::Image(Some(a)), Self::Image(Some(b))) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Default)]
struct WindowChromeQueue {
    task: Cell<Option<TaskId>>,
    pending: Cell<bool>,
    handler: Cell<Option<HandlerId>>,
    header: RefCell<Option<WindowChromeHeader>>,
}
impl WindowChromeQueue {
    fn release(&mut self, owner: &Window) {
        if let (Some(t), Some(ctx)) = (self.task.take(), owner.widget_work_context()) { ctx.cancel(t); }
        if let Some(h) = self.handler.take() { owner.disconnect_changed(h); }
        self.header.get_mut().take();
    }
}

struct WindowChromeHeader { header: WeakHeaderBar, changed: HandlerId, settings: HandlerId }
impl Drop for WindowChromeHeader {
    fn drop(&mut self) {
        if let Some(h) = self.header.upgrade() {
            h.disconnect_changed(self.changed);
            h.widget().disconnect_settings_changed(self.settings);
        }
    }
}

#[derive(Default)]
struct WindowNativeState {
    maximized_ready: Cell<bool>,
    maximized_pending: Cell<bool>,
    initial_size_applied: Cell<bool>,
    initial_position_applied: Cell<bool>,
    resize_restore: RefCell<Option<X11NormalSizeHints>>,
    forced_size: Cell<bool>,
    physical_bounds: Cell<Option<PixelRect>>,
    pending_configure: Cell<Option<X11WindowGeometry>>,
    event_handler: Cell<Option<HandlerId>>,
    scale_handler: Cell<Option<HandlerId>>,
    widget_handler: Cell<Option<HandlerId>>,
    mapping_handler: Cell<Option<HandlerId>>,
    modal_requested: Cell<bool>,
    modal_hint_requested: Cell<Option<bool>>,
    skip_taskbar_requested: Cell<bool>,
    skip_pager_requested: Cell<bool>,
    modal_group: RefCell<Option<(WindowGroup, OwnerId)>>,
    chrome: WindowChromeQueue,
    system_menu: RefCell<Option<WindowSystemMenu>>,
    keep_above_requested: Cell<Option<bool>>,
    placement_context: RefCell<Option<MainContext>>,
    placement_task: Cell<Option<TaskId>>,
    icon_theme_handler: RefCell<Option<(IconTheme, HandlerId)>>,
    show_time: Cell<Option<X11FocusTime>>,
}

struct WindowNativeInner {
    owner: Window,
    native: GdkWindow,
    screen: GdkNativeScreen,
    display: GdkNativeDisplay,
    st: WindowNativeState,
}
impl std::ops::Deref for WindowNativeInner {
    type Target = WindowNativeState;
    fn deref(&self) -> &Self::Target { &self.st }
}
impl Drop for WindowNativeInner {
    fn drop(&mut self) {
        if let Some((theme, h)) = self.st.icon_theme_handler.get_mut().take() { theme.disconnect_changed(h); }
        self.st.chrome.release(&self.owner);
        if let Some(menu) = self.st.system_menu.get_mut().take() { menu.retire(); }
        if let (Some(ctx), Some(task)) = (self.st.placement_context.get_mut().take(), self.st.placement_task.take()) { ctx.cancel(task); }
        if let Some(h) = self.st.event_handler.take() { self.native.disconnect_event(h); }
        if let Some(h) = self.st.scale_handler.take() { self.native.disconnect_scale_changed(h); }
        if let Some(h) = self.st.widget_handler.take() { self.owner.inner.widget.disconnect_changed(h); }
        if let Some(h) = self.st.mapping_handler.take() { self.owner.inner.widget.disconnect_mapping_changed(h); }
        if let Some((group, tok)) = self.st.modal_group.get_mut().take() { group.remove_owned_grab(tok); }
    }
}

#[derive(Clone)]
pub struct WindowNative(Rc<WindowNativeInner>);

struct WindowPopupAdmission(WeakWindow);
impl Drop for WindowPopupAdmission {
    fn drop(&mut self) { if let Some(o) = self.0.upgrade() { o.inner.flags.popup_creation.set(false); } }
}
struct WindowPopupResource { owner: Window, native: GdkWindow }
impl Drop for WindowPopupResource {
    fn drop(&mut self) {
        if self.owner.widget().get_window().is_some_and(|c| c.native_window() == self.native.native_window() && c.get_display() == self.native.get_display()) {
            self.owner.widget().destroy();
        }
        let _ = self.native.destroy_queued();
    }
}
pub struct WindowNativePopup { adapter: WindowNative, _resource: WindowPopupResource }
impl WindowNativePopup { pub fn adapter(&self) -> &WindowNative { &self.adapter } }

macro_rules! native_fwd {
    ($(pub async fn $name:ident(&self) -> Result<$ret:ty, ToolkitError> => $native:ident;)*) => {
        $(pub async fn $name(&self) -> Result<$ret, ToolkitError> { self.current()?; Ok(self.0.native.$native().await?) })*
    };
}
macro_rules! native_bool_hint {
    ($(pub async fn $name:ident => $native:ident, $field:ident, $prop:literal;)*) => {
        $(pub async fn $name(&self, value: bool) -> Result<(), ToolkitError> {
            self.current()?;
            self.0.native.$native(value).await?;
            if self.0.$field.replace(value) != value { self.0.owner.notify_property($prop); }
            self.current()
        })*
    };
}

impl WindowNative {
    pub async fn create_popup(owner: &Window, parent: &GdkWindow, geometry: X11WindowGeometry, events: X11EventMask) -> Result<WindowNativePopup, ToolkitError> {
        if owner.inner.flags.popup_creation.replace(true) {
            return Err(win_err(ErrorKind::AlreadyAttached, "window native popup: already creating"));
        }
        let _admission = WindowPopupAdmission(owner.downgrade());
        owner.live().map_err(|e| win_fmt(ErrorKind::Native, "window native popup: window", e))?;
        if owner.get_window_type() != WindowType::Popup || owner.widget().get_realized() || owner.widget().get_window().is_some() || owner.native_adapter().is_some() {
            return Err(win_err(ErrorKind::InvalidArgument, "window native popup: invalid owner"));
        }
        let display = parent.native_display().native_desktop()
            .ok_or_else(|| win_err(ErrorKind::Unsupported, "window native popup: unsupported parent"))?;
        let root = parent.get_geometry().await.map_err(|e| win_fmt(ErrorKind::Native, "window native popup: native", e))?.native.root;
        let created = parent.native_display().create_temporary_output(root, geometry, events, parent.get_scale_factor()).await
            .map_err(|e| win_fmt(ErrorKind::Native, "window native popup: native", e))?;
        let resource = WindowPopupResource { owner: owner.clone(), native: created.window };
        let adapter = Self::bind(owner, &resource.native, &display).await
            .map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window native popup: binding", e))?;
        resource.native.set_follow_output_scale(true).await
            .map_err(|e| win_fmt(ErrorKind::Native, "window native popup: native", e))?;
        Ok(WindowNativePopup { adapter, _resource: resource })
    }

    pub async fn bind(owner: &Window, native: &GdkWindow, display: &GdkNativeDisplay) -> Result<Self, ToolkitError> {
        if native.get_display() != display.identity() || display.is_closed() { return Err(stale_err()); }
        let root = native.get_geometry().await?.native.root;
        let modal = native.get_modal_hint().await?;
        let skip_taskbar = native.state_hint(X11WmStateHint::SkipTaskbar).await?;
        let skip_pager = native.state_hint(X11WmStateHint::SkipPager).await?;
        let attrs = native.attributes().await?;
        if attrs.override_redirect != (owner.get_window_type() == WindowType::Popup) { return Err(wrong_prop_err()); }
        let screen = (0..display.get_n_screens()).filter_map(|i| display.get_screen(i))
            .find(|s| s.get_root_window() == root).ok_or_else(stale_err)?;
        if let Some(bound) = owner.widget().bound_native_screen()? && !same_native_screen(&bound, &screen) { return Err(wrong_prop_err()); }
        owner.widget().adopt_native_screen(&screen)?;
        if owner.widget().bound_settings()?.is_none() {
            let settings = screen.get_settings().map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window native: settings", e))?;
            owner.widget().set_settings(Some(settings))?;
        }
        owner.live()?;
        if let Some(existing) = owner.inner.native_bridge.borrow().upgrade() {
            return if existing.native.native_window() == native.native_window() { Ok(Self(existing)) } else { Err(stale_err()) };
        }
        if let Some(data) = native.get_user_data() {
            let same = data.downcast::<WeakWidgetState>().ok().and_then(|w| w.upgrade()).is_some_and(|w| w.shares_state_with(&owner.widget()));
            if !same { return Err(stale_err()); }
        }
        if let Some(cur) = owner.widget().get_window() {
            if cur.native_window() != native.native_window() || (owner.widget().get_realized() && !owner.widget().get_has_window()) {
                return Err(stale_err());
            }
            if !owner.widget().get_realized() { owner.widget().set_has_window(true)?; }
        } else {
            owner.widget().set_has_window(true)?;
            owner.widget().set_window(Some(native.clone()))?;
        }
        if native.get_user_data().is_none() { owner.widget().register_window(native.clone())?; }
        if let Some(pref) = owner.inner.flags.gpu_preference.get() { native.set_gpu_preference(Some(pref)); }
        let mapped = attrs.map_state != X11WindowMapState::Unmapped;
        if !owner.widget().get_realized() && !mapped { Self::initialize_wm_class(owner, native, display).await?; }
        owner.widget().realize()?;
        owner.widget().set_mapped(mapped)?;
        let pres = &owner.inner.owned_presentation;
        if pres.modal.get().is_none() { pres.modal.set(Some(modal)); }
        let st = WindowNativeState {
            initial_size_applied: Cell::new(mapped),
            initial_position_applied: Cell::new(mapped),
            modal_requested: Cell::new(pres.modal.get().unwrap_or(modal)),
            modal_hint_requested: Cell::new(Some(modal)),
            skip_taskbar_requested: Cell::new(skip_taskbar),
            skip_pager_requested: Cell::new(skip_pager),
            ..WindowNativeState::default()
        };
        let adapter = Self(Rc::new(WindowNativeInner { owner: owner.clone(), native: native.clone(), screen, display: display.clone(), st }));
        let cursor = GdkCursor::new_for_display(&native.get_display(), GdkCursorType::LEFT_PTR, &GdkCursorTheme::default())
            .map_err(|e| win_fmt(ErrorKind::Native, "gdk window: cursor native", e))?;
        native.set_inherited_cursor(&cursor).await?;
        adapter.connect_observers()?;
        *owner.inner.native_bridge.borrow_mut() = Rc::downgrade(&adapter.0);
        adapter.initialize_maximized_observer().await?;
        adapter.0.native.set_decorated(owner.get_decorated() && owner.snapshot().titlebar.is_none()).await?;
        adapter.current()?;
        adapter.queue_owned_presentation()?;
        adapter.queue_chrome();
        Ok(adapter)
    }

    fn connect_observers(&self) -> Result<(), ToolkitError> {
        let owner = &self.0.owner;
        let weak = Rc::downgrade(&self.0);
        self.0.event_handler.set(Some(self.0.native.connect_event(move |event| {
            let Some(a) = weak.upgrade().map(WindowNative) else { return; };
            let owner = &a.0.owner;
            match event.kind {
                X11EventKind::Destroy { .. } if !event.synthetic => {
                    if owner.widget().get_window().is_some_and(|w| w.native_window() == a.0.native.native_window()) {
                        owner.widget().destroy();
                    }
                }
                X11EventKind::Unmap { .. } if !event.synthetic => { let _ = owner.widget().set_mapped(false); a.retire_modal_grab(); }
                X11EventKind::Map { .. } if !event.synthetic => { if owner.widget().set_mapped(true).is_ok() { let _ = a.synchronize_modal_grab(); } }
                X11EventKind::PropertyChanged { .. } if !event.synthetic => {
                    if a.0.maximized_ready.get() { let _ = a.0.native.native_display().worker().wait_native(a.observe_maximized()); }
                    else { a.0.maximized_pending.set(true); }
                    a.queue_chrome();
                }
                X11EventKind::Configure { geometry, .. } => {
                    owner.record_err(a.schedule_configure(geometry));
                    if owner.get_position_policy() == WindowPosition::CenterAlways {
                        owner.inner.flags.position_pending.set(true);
                        a.queue_placement();
                    }
                }
                _ => {}
            }
        })));
        let weak = Rc::downgrade(&self.0);
        self.0.scale_handler.set(Some(self.0.native.connect_scale_changed(move |_| {
            let Some(a) = weak.upgrade().map(WindowNative) else { return; };
            let res = a.0.native.native_display().worker().wait_native(a.reconcile_backing_scale())
                .map_err(|_| native_stale()).and_then(|r| r);
            a.0.owner.record_err(res);
            a.queue_chrome();
        })));
        self.connect_icon_theme();
        let weak = Rc::downgrade(&self.0);
        self.0.widget_handler.set(Some(owner.widget().connect_changed(move |change| {
            let Some(a) = weak.upgrade().map(WindowNative) else { return; };
            if matches!(change, WidgetChange::Destroyed) && let Some(m) = a.0.system_menu.borrow_mut().take() { m.retire(); }
            if matches!(change, WidgetChange::Visible(_) | WidgetChange::Destroyed) { let _ = a.synchronize_modal_grab(); }
        })?));
        let weak = Rc::downgrade(&self.0);
        self.0.mapping_handler.set(Some(owner.widget().connect_mapping_changed(move |change| {
            if let Some(i) = weak.upgrade() {
                i.initial_position_applied.set(change.current);
                if !change.current { i.owner.inner.flags.position_pending.set(true); }
            }
        })?));
        self.current()?;
        self.synchronize_modal_grab()?;
        let weak = Rc::downgrade(&self.0);
        self.0.chrome.handler.set(Some(owner.inner.changed.connect(move |change| {
            let (b, a) = (&change.before, &change.after);
            let tb_changed = match (&b.titlebar, &a.titlebar) {
                (Some(o), Some(n)) => !o.object.widget_state().shares_state_with(&n.object.widget_state()),
                (o, n) => o.is_some() != n.is_some(),
            };
            if let Some(ad) = weak.upgrade().map(WindowNative) {
                if b.resizable != a.resizable || b.deletable != a.deletable || b.decorated != a.decorated || tb_changed { ad.queue_chrome(); }
                if b.title != a.title { ad.queue_native_title(); }
            }
        })));
        Ok(())
    }

    async fn initialize_wm_class(owner: &Window, native: &GdkWindow, display: &GdkNativeDisplay) -> Result<(), ToolkitError> {
        let req = if owner.inner.flags.wm_class_explicit.get() { owner.get_wmclass() } else {
            let d = display.program().snapshot();
            WindowWmClass { name: d.program_name.map(Arc::from), class: d.program_class.map(Arc::from) }
        };
        if let Some(name) = req.name.as_deref() { native.set_window_class(name, req.class.as_deref().unwrap_or("")).await?; }
        Ok(())
    }

    async fn reconcile_backing_scale(&self) -> Result<(), ToolkitError> {
        self.current()?;
        if self.0.physical_bounds.get().is_some() {
            self.reconcile_physical_bounds().await?;
            self.0.native.refresh_scaled_cursors().await?;
            return Ok(());
        }
        let native = &self.0.native;
        let constrained = native.get_cached_state_flags() & (GDK_WINDOW_STATE_MAXIMIZED | GDK_WINDOW_STATE_FULLSCREEN) != 0;
        let widget = self.0.owner.widget();
        let mut alloc = widget.allocation();
        if constrained {
            let g = native.get_geometry().await?;
            (alloc.width, alloc.height) = (g.width.round().max(1.0) as i32, g.height.round().max(1.0) as i32);
        } else if alloc.width > 0 && alloc.height > 0 {
            native.resize(f64::from(alloc.width), f64::from(alloc.height)).await?;
        }
        self.current()?;
        native.set_geometry_hints(self.0.owner.inner.flags.geometry_hints.get()).await?;
        native.refresh_scaled_cursors().await?;
        widget.size_allocate(alloc).map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window native: layout", e))?;
        widget.queue_draw()
    }

    fn schedule_configure(&self, geometry: X11WindowGeometry) -> Result<(), ToolkitError> {
        let widget = self.0.owner.widget();
        if widget.get_mapped() && widget.attached_frame_clock().is_some() {
            // Normal layout consumes the most recent configure once per frame.
            self.0.pending_configure.set(Some(geometry));
            widget.queue_layout_request(false)
        } else {
            self.0.pending_configure.take();
            self.allocate_configured(geometry)
        }
    }

    fn allocate_configured(&self, geometry: X11WindowGeometry) -> Result<(), ToolkitError> {
        self.current()?;
        let scale = self.0.native.get_scale_factor();
        let alloc = if self.0.physical_bounds.get().is_some() {
            Self::physical_allocation(PixelRect::new(0, 0, u32::from(geometry.width), u32::from(geometry.height)).map_err(|_| rejected_err())?, scale)?
        } else {
            let extent = |v| scale.unscale_edge(i64::from(v)).ok().and_then(|l| i32::try_from(l).ok())
                .filter(|l| *l > 0).ok_or_else(|| win_err(ErrorKind::Overflow, "window: invalid bounds"));
            GdkRectangle { x: 0, y: 0, width: extent(geometry.width)?, height: extent(geometry.height)? }
        };
        self.0.owner.widget().size_allocate(alloc).map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window native: layout", e))
    }

    pub fn owner(&self) -> Window { self.0.owner.clone() }
    pub fn native_window(&self) -> GdkWindow { self.0.native.clone() }
    pub fn get_screen(&self) -> GdkNativeScreen { self.0.screen.clone() }

    fn current(&self) -> Result<(), ToolkitError> {
        self.0.owner.live()?;
        if self.0.display.is_closed() || self.0.native.is_destroyed()
            || !self.0.owner.widget().get_window().is_some_and(|c| c.native_window() == self.0.native.native_window())
        {
            return Err(stale_err());
        }
        Ok(())
    }

    native_fwd! {
        pub async fn get_role(&self) -> Result<Option<String>, ToolkitError> => native_role;
        pub async fn get_type_hint(&self) -> Result<GdkWindowTypeHint, ToolkitError> => get_type_hint;
        pub async fn is_active(&self) -> Result<bool, ToolkitError> => active;
        pub async fn has_toplevel_focus(&self) -> Result<bool, ToolkitError> => has_toplevel_focus;
        pub async fn get_position(&self) -> Result<(f64, f64), ToolkitError> => get_root_origin;
        pub async fn iconify(&self) -> Result<(), ToolkitError> => iconify;
        pub async fn deiconify(&self) -> Result<(), ToolkitError> => deiconify;
        pub async fn stick(&self) -> Result<(), ToolkitError> => stick;
        pub async fn maximize(&self) -> Result<(), ToolkitError> => maximize;
        pub async fn unmaximize(&self) -> Result<(), ToolkitError> => unmaximize;
    }
    native_bool_hint! {
        pub async fn set_skip_taskbar_hint => set_skip_taskbar_hint, skip_taskbar_requested, "skip-taskbar-hint";
        pub async fn set_skip_pager_hint => set_skip_pager_hint, skip_pager_requested, "skip-pager-hint";
    }

    pub async fn get_modal(&self) -> Result<bool, ToolkitError> { self.current()?; Ok(self.0.modal_requested.get()) }
    pub async fn get_opacity(&self) -> Result<f64, ToolkitError> { self.current()?; Ok(self.0.owner.widget().get_opacity()) }
    pub async fn get_size(&self) -> Result<(f64, f64), ToolkitError> {
        self.current()?;
        let g = self.0.native.get_geometry().await?;
        Ok((g.width, g.height))
    }
    pub async fn set_title(&self, title: Option<&str>) -> Result<(), ToolkitError> {
        self.current()?; self.0.native.set_title(title.unwrap_or("")).await?; self.0.owner.set_title(title)?; self.current()
    }
    pub async fn set_accept_focus(&self, v: bool) -> Result<(), ToolkitError> {
        self.current()?; self.0.native.set_accept_focus(v).await?; self.0.owner.set_accept_focus(v); self.current()
    }
    pub async fn set_deletable(&self, v: bool) -> Result<(), ToolkitError> {
        self.current()?; self.0.native.set_deletable(v).await?; self.0.owner.set_deletable(v); self.current()
    }
    pub async fn set_role(&self, v: Option<&str>) -> Result<(), ToolkitError> {
        self.current()?; self.0.native.set_role(v).await?; self.0.owner.notify_property("role"); self.current()
    }
    pub async fn set_opacity(&self, v: f64) -> Result<(), ToolkitError> {
        self.current()?;
        let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        self.0.native.set_opacity(v).await?;
        self.0.owner.widget().set_opacity(v);
        self.current()
    }
    pub async fn set_resizable(&self, value: bool) -> Result<(), ToolkitError> {
        self.current()?;
        let prev = if value || self.0.forced_size.get() { None } else { Some(self.0.native.normal_size_hints().await?) };
        let hints = if value {
            match *self.0.resize_restore.borrow() { Some(saved) => saved, None => self.0.native.normal_size_hints().await? }
        } else {
            let sz = self.0.native.get_geometry().await?.native.geometry;
            X11NormalSizeHints::fixed(PixelDimensions::new(u32::from(sz.width), u32::from(sz.height))?)
        };
        self.0.native.apply_normal_size_hints(hints).await?;
        if value { self.0.resize_restore.take(); } else if prev.is_some() { self.0.resize_restore.replace(prev); }
        self.0.forced_size.set(!value);
        self.0.owner.set_resizable(value);
        self.current()
    }
    pub async fn set_decorated(&self, value: bool) -> Result<(), ToolkitError> {
        self.current()?;
        self.0.native.set_decorated(value && self.0.owner.snapshot().titlebar.is_none()).await?;
        self.0.owner.request_decorated(value)?;
        self.synchronize_decorations().await?;
        self.queue_chrome();
        Ok(())
    }
    pub async fn set_type_hint(&self, value: GdkWindowTypeHint) -> Result<(), ToolkitError> {
        self.current()?;
        let before = self.0.native.get_type_hint().await?;
        self.0.native.set_type_hint(value).await?;
        if before != value { self.0.owner.notify_property("type-hint"); }
        let mut hints = self.0.owner.inner.flags.initial_hints.get();
        hints.type_hint = Some(value);
        self.0.owner.inner.flags.initial_hints.set(hints);
        self.queue_chrome();
        self.current()
    }
    pub async fn set_modal(&self, value: bool) -> Result<(), ToolkitError> {
        self.current()?;
        self.0.modal_hint_requested.set(None);
        self.0.native.set_modal_hint(value).await?;
        self.current()?;
        self.0.modal_requested.set(value);
        self.0.modal_hint_requested.set(Some(value));
        let p = &self.0.owner.inner.owned_presentation;
        if p.modal.get() != Some(value) { p.modal.set(Some(value)); p.pending.set(true); }
        self.queue_chrome();
        self.synchronize_modal_grab()?;
        self.current()
    }
    pub async fn set_startup_id(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        self.current()?; self.0.owner.set_startup_id(value).await?; self.current()
    }
    pub async fn set_focus_on_map(&self, enabled: bool) -> Result<(), ToolkitError> {
        self.current()?;
        self.0.native.set_focus_on_map(enabled).await?;
        if self.0.owner.inner.focus_on_map.replace(enabled) != enabled { self.0.owner.notify_property("focus-on-map"); }
        self.current()
    }
    pub async fn set_keep_above(&self, value: bool) -> Result<(), ToolkitError> {
        self.current()?; self.0.keep_above_requested.set(Some(value)); self.0.native.set_keep_above(value).await
    }
    pub async fn fullscreen(&self) -> Result<(), ToolkitError> {
        self.current()?; self.0.owner.inner.flags.fullscreen_monitor.set(None); self.0.native.fullscreen().await
    }
    pub async fn unfullscreen(&self) -> Result<(), ToolkitError> {
        self.current()?; self.0.owner.inner.flags.fullscreen_monitor.set(None); self.0.native.unfullscreen().await
    }
    pub async fn is_maximized(&self) -> Result<bool, ToolkitError> { self.observe_maximized().await }
    pub async fn observe_maximized(&self) -> Result<bool, ToolkitError> {
        self.current()?;
        let flags = self.0.native.get_cached_state_flags();
        let max = if flags & GDK_WINDOW_STATE_WITHDRAWN != 0 { flags & GDK_WINDOW_STATE_MAXIMIZED != 0 } else { self.0.native.maximized().await? };
        self.current()?;
        self.0.owner.observe_maximized(max);
        Ok(max)
    }
    async fn initialize_maximized_observer(&self) -> Result<(), ToolkitError> {
        self.0.native.merge_event_mask(GdkEventMask::PROPERTY_CHANGE).await?;
        self.observe_maximized().await?;
        self.0.maximized_ready.set(true);
        if self.0.maximized_pending.replace(false) { self.observe_maximized().await?; }
        Ok(())
    }

    pub async fn move_window(&self, x: f64, y: f64) -> Result<(), ToolkitError> {
        self.current()?;
        if self.0.owner.get_position_policy() == WindowPosition::CenterAlways { return self.reconcile_placement().await; }
        self.0.native.move_window(x, y).await?;
        Ok(())
    }
    pub async fn set_physical_bounds(&self, bounds: Option<PixelRect>) -> Result<(), ToolkitError> {
        self.current()?;
        if let Some(b) = bounds {
            if b.width() == 0 || b.height() == 0 || u16::try_from(b.width()).is_err() || u16::try_from(b.height()).is_err()
                || i32::try_from(b.x()).is_err() || i32::try_from(b.y()).is_err()
            {
                return Err(rejected_err());
            }
            Self::physical_allocation(b, self.0.native.get_scale_factor())?;
        }
        self.0.physical_bounds.set(bounds);
        self.0.owner.inner.flags.configure_request.set(None);
        if bounds.is_some() {
            self.0.initial_size_applied.set(true);
            self.0.initial_position_applied.set(true);
            self.reconcile_physical_bounds().await
        } else {
            self.0.owner.widget().queue_resize()
        }
    }
    fn physical_allocation(bounds: PixelRect, scale: ScaleFactor) -> Result<GdkRectangle, ToolkitError> {
        let extent = |phys: u32| {
            let num = u64::from(phys) * u64::from(scale.denominator());
            i32::try_from(num.div_ceil(u64::from(scale.numerator())).max(1)).map_err(|_| rejected_err())
        };
        Ok(GdkRectangle { x: 0, y: 0, width: extent(bounds.width())?, height: extent(bounds.height())? })
    }
    async fn reconcile_physical_bounds(&self) -> Result<(), ToolkitError> {
        self.current()?;
        let Some(bounds) = self.0.physical_bounds.get() else { return Ok(()); };
        let scale = self.0.native.get_scale_factor();
        let still = || self.current().is_ok() && self.0.physical_bounds.get() == Some(bounds) && self.0.native.get_scale_factor() == scale;
        let geom = self.0.native.get_geometry().await?.native.geometry;
        let origin = self.0.native.get_origin().await?;
        if !still() { return Ok(()); }
        if !origin.same_screen { return Err(stale_err()); }
        if i64::from(origin.native_x) != bounds.x() || i64::from(origin.native_y) != bounds.y()
            || u32::from(geom.width) != bounds.width() || u32::from(geom.height) != bounds.height()
        {
            self.0.native.move_resize(
                bounds.x() as f64, bounds.y() as f64,
                scale.physical_to_logical(i64::from(bounds.width())), scale.physical_to_logical(i64::from(bounds.height())),
            ).await?;
        }
        if !still() { return Ok(()); }
        let alloc = Self::physical_allocation(bounds, scale)?;
        self.0.owner.inner.flags.configure_request.set(Some((alloc.width, alloc.height)));
        self.0.owner.widget().size_allocate(alloc).map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window native: layout", e))?;
        self.0.owner.widget().queue_draw()
    }
    pub async fn resize(&self, width: f64, height: f64) -> Result<(), ToolkitError> {
        self.current()?;
        if self.0.physical_bounds.get().is_some() { return self.reconcile_physical_bounds().await; }
        if !(width > 0.0 && height > 0.0) { return Err(rejected_err()); }
        self.0.native.resize(width, height).await?;
        if self.0.owner.get_position_policy() == WindowPosition::CenterAlways {
            self.0.owner.inner.flags.position_pending.set(true);
            self.queue_placement();
        }
        Ok(())
    }
    fn visible_for_drag(&self) -> Result<(), ToolkitError> {
        if self.0.owner.widget().is_visible() { Ok(()) } else { Err(rejected_err()) }
    }
    pub async fn begin_move_drag(&self, button: u8, root_x: f64, root_y: f64, time: X11FocusTime) -> Result<(), ToolkitError> {
        self.current()?; self.visible_for_drag()?; self.0.native.begin_move_drag(root_x, root_y, button, time).await
    }
    pub async fn begin_resize_drag(&self, edge: X11ResizeEdge, button: u8, root_x: f64, root_y: f64, time: X11FocusTime) -> Result<(), ToolkitError> {
        self.current()?; self.visible_for_drag()?; self.0.native.begin_resize_drag(edge, button, root_x, root_y, time).await
    }

    pub async fn set_icon(&self, image: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        self.apply_icon_source(image.map_or(WindowIconSource::Default, |i| WindowIconSource::Pixels(vec![i]))).await
    }
    pub async fn set_icon_name(&self, name: Option<&str>) -> Result<(), ToolkitError> {
        self.apply_icon_source(name.map_or(WindowIconSource::Default, |n| WindowIconSource::Name(Arc::from(n)))).await
    }
    fn connect_icon_theme(&self) {
        let theme = self.0.owner.environment().icon_theme();
        let weak = Rc::downgrade(&self.0);
        let h = theme.connect_changed(move |_| {
            if let Some(a) = weak.upgrade().map(WindowNative) && a.0.owner.uses_themed_icon() && a.current().is_ok() {
                a.0.owner.notify_property("icon");
                let _ = a.0.native.native_display().worker().wait_native(a.synchronize_icons());
            }
        });
        self.0.icon_theme_handler.replace(Some((theme, h)));
    }
    async fn synchronize_icons(&self) -> Result<(), ToolkitError> {
        self.current()?;
        let source = self.0.owner.inner.icon_source.borrow().clone();
        let images = self.0.owner.resolve_icon_images(&source)?;
        self.0.native.set_icon_list(&images).await?;
        self.0.owner.inner.flags.using_default_icon.set(matches!(source, WindowIconSource::Default) && !images.is_empty());
        Ok(())
    }
    async fn apply_icon_source(&self, source: WindowIconSource) -> Result<(), ToolkitError> {
        self.current()?;
        let images = self.0.owner.resolve_icon_images(&source).map_err(|_| rejected_err())?;
        self.0.native.set_icon_list(&images).await?;
        self.0.owner.inner.flags.using_default_icon.set(matches!(source, WindowIconSource::Default) && !images.is_empty());
        self.0.owner.commit_icon_source(source);
        Ok(())
    }

    pub async fn set_geometry_hints(&self, hints: GdkGeometryHints) -> Result<(), ToolkitError> {
        self.current()?;
        let gravity = hints.gravity.unwrap_or(GdkGravity::NorthWest);
        let changed = self.0.owner.get_gravity() != gravity;
        self.0.native.set_geometry_hints(hints).await?;
        self.0.owner.inner.flags.geometry_hints.set(hints);
        if self.0.physical_bounds.get().is_none() {
            let g = self.0.native.get_geometry().await?;
            let cur = (g.width.round() as i32, g.height.round() as i32);
            let next = hints.constrain_size(cur.0, cur.1)?;
            if next != cur && next.0 > 0 && next.1 > 0 { self.0.native.resize(f64::from(next.0), f64::from(next.1)).await?; }
        }
        if changed { self.0.owner.notify_property("gravity"); }
        self.current()
    }
    pub async fn fullscreen_on_monitor(&self, screen: &GdkNativeScreen, index: usize) -> Result<(), ToolkitError> {
        self.current()?;
        if !same_native_screen(screen, &self.0.screen) || !screen.get_monitor(index).is_some_and(|m| m.is_valid()) {
            return Err(wrong_prop_err());
        }
        self.0.native.fullscreen_on_monitor(screen, index).await?;
        self.0.owner.inner.flags.fullscreen_monitor.set(Some(index));
        Ok(())
    }
    pub async fn parse_geometry(&self, text: &str) -> Result<bool, ToolkitError> {
        self.current()?;
        let Some(plan) = self.0.owner.plan_geometry(text)? else { return Ok(false); };
        self.apply_geometry_plan(plan).await?;
        Ok(true)
    }
    async fn apply_geometry_plan(&self, plan: WindowGeometryPlan) -> Result<(), ToolkitError> {
        self.current()?;
        self.set_geometry_hints(plan.hints).await?;
        if let Some((x, y)) = plan.position {
            if self.0.owner.get_position_policy() == WindowPosition::CenterAlways { self.reconcile_placement().await?; }
            else { self.0.native.move_window(f64::from(x), f64::from(y)).await?; }
        }
        Ok(())
    }

    fn queue_placement(&self) {
        if self.current().is_err() || !self.0.owner.inner.flags.position_pending.get() || self.0.placement_task.get().is_some() { return; }
        let (Some(ctx), Ok(job)) = (self.0.placement_context.borrow().clone(), WindowPlacementJob::capture(self)) else { return; };
        let weak = Rc::downgrade(&self.0);
        self.0.placement_task.set(Some(ctx.spawn_local(async move {
            let ok = job.run().await.is_ok();
            if let Some(i) = weak.upgrade() {
                i.placement_task.set(None);
                if ok { i.owner.inner.flags.position_pending.set(false); }
            }
        })));
    }
    pub async fn reconcile_placement(&self) -> Result<(), ToolkitError> {
        if let (Some(ctx), Some(t)) = (self.0.placement_context.borrow().clone(), self.0.placement_task.take()) { ctx.cancel(t); }
        if self.0.physical_bounds.get().is_some() { self.reconcile_physical_bounds().await?; }
        else { WindowPlacementJob::capture(self)?.run().await?; }
        self.0.owner.inner.flags.position_pending.set(false);
        Ok(())
    }
    pub fn set_default_size(&self, w: i32, h: i32) -> Result<(), ToolkitError> {
        self.current()?; self.0.owner.set_default_size(w, h); Ok(())
    }
    async fn remap(&self) -> Result<(), ToolkitError> { self.current()?; self.map_shown(X11FocusTime::current_time(), false).await }
    pub async fn present(&self) -> Result<(), ToolkitError> { self.present_with_time(X11FocusTime::current_time()).await }
    pub async fn present_with_time(&self, time: X11FocusTime) -> Result<(), ToolkitError> {
        self.current()?;
        self.owned_presentation_settled().await;
        self.current()?;
        let owner = &self.0.owner;
        if !owner.widget().is_visible() {
            self.0.show_time.set(Some(time));
            let shown = owner.widget().show();
            self.0.show_time.set(None);
            shown?;
            if owner.widget().get_mapped() || !owner.widget().is_visible() { return Ok(()); }
            return self.map_shown(time, false).await;
        }
        if !owner.widget().get_mapped() { return self.map_shown(time, true).await; }
        self.0.native.raise().await?;
        self.activate_native(time).await
    }
    async fn activate_native(&self, time: X11FocusTime) -> Result<(), ToolkitError> {
        if !self.0.native.request_activation(time).await? { self.0.native.focus(time).await?; }
        Ok(())
    }

    async fn map_shown(&self, time: X11FocusTime, activate: bool) -> Result<(), ToolkitError> {
        let owner = &self.0.owner;
        let unmapped = self.0.native.attributes().await?.map_state == X11WindowMapState::Unmapped;
        if self.0.physical_bounds.get().is_some() {
            self.reconcile_physical_bounds().await?;
        } else if !self.0.initial_size_applied.get() && unmapped {
            let (d, g) = (owner.default_size(), self.0.native.get_geometry().await?);
            self.0.native.resize(if d.width > 0 { f64::from(d.width) } else { g.width }, if d.height > 0 { f64::from(d.height) } else { g.height }).await?;
        }
        self.0.native.set_title(owner.title().as_deref().unwrap_or("")).await?;
        self.0.native.set_accept_focus(owner.accept_focus()).await?;
        self.0.native.set_deletable(owner.deletable()).await?;
        if !owner.resizable() && !self.0.forced_size.get() {
            let prev = self.0.native.normal_size_hints().await?;
            let g = self.0.native.get_geometry().await?.native.geometry;
            self.0.native.apply_normal_size_hints(X11NormalSizeHints::fixed(PixelDimensions::new(u32::from(g.width), u32::from(g.height))?)).await?;
            *self.0.resize_restore.borrow_mut() = Some(prev);
            self.0.forced_size.set(true);
        }
        let focus_on_map = owner.get_focus_on_map();
        self.0.native.set_focus_on_map(focus_on_map).await?;
        if time.value() != 0 && focus_on_map { self.0.native.set_user_time(time).await?; }
        self.synchronize_icons().await.map_err(|_| rejected_err())?;
        if !self.0.initial_position_applied.get() || owner.inner.flags.position_pending.get() || owner.get_position_policy() == WindowPosition::CenterAlways {
            self.reconcile_placement().await?;
        }
        owner.widget().sync_window_background_from_css(&self.0.native);
        let alloc = owner.widget().allocation();
        if (alloc.width <= 0 || alloc.height <= 0) && let Ok(g) = self.0.native.get_geometry().await {
            let (w, h) = (g.width.round() as i32, g.height.round() as i32);
            if w > 0 && h > 0 { let _ = owner.widget().size_allocate_with_baseline(GdkRectangle { x: 0, y: 0, width: w, height: h }, -1); }
        }
        owner.widget().map().await?;
        self.0.initial_size_applied.set(true);
        self.synchronize_modal_grab()?;
        if !owner.widget().get_mapped() { return Ok(()); }
        self.0.native.mark_tree_full_damage();
        let _ = self.0.native.process_updates(true).await;
        self.0.native.raise().await?;
        if !activate || (!focus_on_map && unmapped) { return Ok(()); }
        self.activate_native(time).await
    }

    fn retire_modal_grab(&self) {
        if let Some((group, tok)) = self.0.modal_group.take() { group.remove_owned_grab(tok); }
    }
    fn synchronize_modal_grab(&self) -> Result<(), ToolkitError> {
        let w = self.0.owner.widget();
        if !self.0.modal_requested.get() || w.is_destroyed() || !w.is_visible() || !w.get_mapped() {
            self.retire_modal_grab();
            return Ok(());
        }
        let group = self.0.owner.get_group();
        if self.0.modal_group.borrow().as_ref().is_some_and(|(cur, tok)| cur.same_group(&group) && cur.has_owned_grab(*tok)) {
            return Ok(());
        }
        self.retire_modal_grab();
        if let Some(tok) = group.add_owned_grab(&OwnedWidget::new(self.0.owner.clone()))
            .map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window native: group", e))?
        {
            *self.0.modal_group.borrow_mut() = Some((group, tok));
        }
        Ok(())
    }

    // ---- Owned Presentation Reconcile ----

    fn queue_owned_presentation(&self) -> Result<(), ToolkitError> {
        let owner = &self.0.owner;
        let p = &owner.inner.owned_presentation;
        if !p.enabled.get() { return Ok(()); }
        p.pending.set(true);
        if p.task.get().is_some() || p.resuming.get() { return Ok(()); }
        let ctx = owner.widget_work_context().ok_or_else(rejected_err)?;
        p.pending.set(false);
        let (adapter, window) = (Rc::downgrade(&self.0), owner.downgrade());
        p.task.set(Some(ctx.spawn_local(async move {
            if let Some(i) = adapter.upgrade() {
                i.owner.inner.owned_presentation.running.set(true);
                let _ = WindowNative(i).reconcile_owned_presentation().await;
            }
            if let Some(o) = window.upgrade() {
                let p = &o.inner.owned_presentation;
                p.running.set(false);
                p.task.set(None);
                p.wake_settled();
                if p.pending.get() && let Some(a) = o.native_adapter() { let _ = a.queue_owned_presentation(); }
            }
        })));
        Ok(())
    }
    fn reconcile_owned_presentation_now(&self) -> Result<(), ToolkitError> {
        let owner = &self.0.owner;
        let p = &owner.inner.owned_presentation;
        if !p.enabled.get() { return Ok(()); }
        if p.resuming.get() { p.pending.set(true); return Ok(()); }
        if !p.running.get() {
            if let (Some(t), Some(ctx)) = (p.task.take(), owner.widget_work_context()) { ctx.cancel(t); }
            p.pending.set(false);
        }
        let adapter = self.clone();
        match crate::widget::drive_resumable_native_phase(Box::pin(async move { adapter.reconcile_owned_presentation().await })) {
            Ok(res) => res,
            Err(rest) => {
                let ctx = owner.widget_work_context().ok_or_else(rejected_err)?;
                p.resuming.set(true);
                let window = owner.downgrade();
                ctx.spawn_local(async move {
                    let res = rest.await;
                    if let Some(o) = window.upgrade() {
                        o.record_err(res);
                        let p = &o.inner.owned_presentation;
                        p.resuming.set(false);
                        p.wake_settled();
                        if p.pending.get() && let Some(a) = o.native_adapter() { let _ = a.queue_owned_presentation(); }
                    }
                });
                Ok(())
            }
        }
    }
    async fn owned_presentation_settled(&self) {
        std::future::poll_fn(|cx| {
            let p = &self.0.owner.inner.owned_presentation;
            if p.resuming.get() { p.settled.borrow_mut().push(cx.waker().clone()); std::task::Poll::Pending }
            else { std::task::Poll::Ready(()) }
        }).await;
    }
    async fn reconcile_owned_presentation(&self) -> Result<(), ToolkitError> {
        let owner = &self.0.owner;
        let parent_native = owner.transient_for().and_then(|p| p.widget().get_window()).filter(|n| !n.is_destroyed());
        if let Some(pn) = &parent_native {
            if pn.get_display() != self.0.native.get_display() {
                return Err(win_err(ErrorKind::Io, "window native: transient display migration required"));
            }
            let pg = pn.get_geometry().await?;
            if pg.native.root != self.0.screen.get_root_window() {
                return Err(ToolkitError::message(
                    ErrorDomain::Window, ErrorKind::Io,
                    format!("window native: transient screen migration required (current={:?}, requested={:?})", self.0.screen.get_root_window(), pg.native.root),
                ));
            }
        }
        if self.0.native.native_transient_for().await? != parent_native.as_ref().map(|n| n.native_window().id()) {
            self.0.native.set_transient_for(parent_native.as_ref()).await?;
        }
        if let Some(modal) = owner.inner.owned_presentation.modal.get() && self.0.modal_hint_requested.get() != Some(modal) {
            self.set_modal(modal).await?;
        }
        let (visible, mapped) = (owner.widget().is_visible(), owner.widget().get_mapped());
        if visible && !mapped && owner.inner.plug_role.borrow().is_some() { owner.widget().map().await?; }
        else if visible && !mapped {
            let time = self.0.show_time.get().unwrap_or_else(X11FocusTime::current_time);
            self.map_shown(time, false).await?;
        } else if !visible && mapped { owner.widget().unmap().await?; }
        self.synchronize_modal_grab()
    }

    // ---- Chrome Sync & Control Actions ----

    fn queue_chrome(&self) {
        let chrome = &self.0.chrome;
        chrome.pending.set(true);
        if chrome.task.get().is_some() { return; }
        let Some(ctx) = self.0.owner.widget_work_context() else { return; };
        chrome.pending.set(false);
        let weak = Rc::downgrade(&self.0);
        chrome.task.set(Some(ctx.spawn_local(async move {
            let Some(a) = weak.upgrade().map(WindowNative) else { return; };
            let _ = a.synchronize_decorations().await;
            a.0.chrome.task.set(None);
            if a.0.chrome.pending.get() { a.queue_chrome(); }
        })));
    }
    pub async fn synchronize_decorations(&self) -> Result<(), ToolkitError> {
        let owner = &self.0.owner;
        let source = owner.snapshot();
        let server = source.decorated && source.titlebar.is_none();
        if self.0.native.decorated().await? != server { self.0.native.set_decorated(server).await?; }
        let Some(tb) = source.titlebar.as_ref() else { self.0.chrome.header.replace(None); return Ok(()); };
        match tb.object.downcast_ref::<HeaderBar>() {
            Some(h) => self.bind_chrome_header(h)?,
            None => drop(self.0.chrome.header.replace(None)),
        }
        owner.update_titlebar()
    }
    fn bind_chrome_header(&self, header: &HeaderBar) -> Result<(), ToolkitError> {
        if self.0.chrome.header.borrow().as_ref().and_then(|b| b.header.upgrade())
            .is_some_and(|old| old.widget().shares_state_with(&header.widget()))
        {
            return Ok(());
        }
        self.0.chrome.header.replace(None);
        let make_cb = || {
            let (adapter, hdr) = (Rc::downgrade(&self.0), header.downgrade());
            move || {
                if let (Some(a), Some(h)) = (adapter.upgrade().map(WindowNative), hdr.upgrade()) && a.0.owner.has_titlebar_header(&h) {
                    a.queue_chrome();
                }
            }
        };
        let (cb1, cb2) = (make_cb(), make_cb());
        let changed = header.connect_changed(move |_| cb1());
        let settings = header.widget().connect_settings_changed(move |_| cb2()).inspect_err(|_| { header.disconnect_changed(changed); })?;
        self.0.chrome.header.replace(Some(WindowChromeHeader { header: header.downgrade(), changed, settings }));
        Ok(())
    }
    fn queue_native_title(&self) {
        let Some(ctx) = self.0.owner.widget_work_context() else { return; };
        let adapter = Rc::downgrade(&self.0);
        let _ = ctx.spawn_local(async move {
            if let Some(a) = adapter.upgrade().map(WindowNative) && a.current().is_ok() {
                let _ = a.0.native.set_title(a.0.owner.title().as_deref().unwrap_or("")).await;
            }
        });
    }
    fn queue_control_action(&self, action: WindowControlRequest) {
        let Some(ctx) = self.0.owner.widget_work_context() else { return; };
        let adapter = Rc::downgrade(&self.0);
        let _ = ctx.spawn_local(async move {
            let Some(a) = adapter.upgrade().map(WindowNative) else { return; };
            match action {
                WindowControlRequest::Close => { let _ = a.0.owner.close_attached(); }
                WindowControlRequest::Minimize => { let _ = a.iconify().await; }
                WindowControlRequest::Maximize => { let _ = a.maximize().await; }
                WindowControlRequest::Restore => { let _ = a.unmaximize().await; }
            }
        });
    }
}

fn root_coordinate(value: f64) -> Result<i64, ToolkitError> {
    if !value.is_finite() || value < f64::from(i32::MIN) || value > f64::from(i32::MAX) {
        return Err(win_err(ErrorKind::Overflow, "window: invalid bounds"));
    }
    Ok(value.round() as i64)
}

struct WindowPlacementJob { owner: Weak<WindowNativeInner>, native: GdkWindow, screen: GdkNativeScreen, policy: WindowPosition, initial: bool }
impl WindowPlacementJob {
    fn capture(owner: &WindowNative) -> Result<Self, ToolkitError> {
        owner.current()?;
        Ok(Self {
            owner: Rc::downgrade(&owner.0), native: owner.0.native.clone(), screen: owner.0.screen.clone(),
            policy: owner.0.owner.get_position_policy(), initial: !owner.0.initial_position_applied.get(),
        })
    }
    fn current(&self) -> Result<(), ToolkitError> { WindowNative(self.owner.upgrade().ok_or_else(stale_err)?).current() }
    fn monitors(&self) -> impl Iterator<Item = GdkMonitor> + '_ {
        (0..self.screen.get_n_monitors()).filter_map(|i| self.screen.get_monitor(i)).filter(GdkMonitor::is_valid)
    }
    fn monitor_at(&self, x: i64, y: i64) -> Option<GdkMonitor> {
        self.monitors().min_by_key(|m| {
            let b = m.snapshot().native_bounds;
            let dx = if x < b.x() { i128::from(b.x()) - i128::from(x) } else { (i128::from(x) - i128::from(b.right())).max(0) };
            let dy = if y < b.y() { i128::from(b.y()) - i128::from(y) } else { (i128::from(y) - i128::from(b.bottom())).max(0) };
            dx * dx + dy * dy
        })
    }
    fn monitor_for_window(&self, x: i64, y: i64, w: i64, h: i64) -> Option<GdkMonitor> {
        let (mut best, mut largest) = (None, 0_i128);
        for m in self.monitors() {
            let b = m.snapshot().native_bounds;
            let area = i128::from(((x + w).min(b.right()) - x.max(b.x())).max(0))
                * i128::from(((y + h).min(b.bottom()) - y.max(b.y())).max(0));
            if area > largest { largest = area; best = Some(m); }
        }
        best.or_else(|| self.monitor_at(x + w / 2, y + h / 2))
    }
    async fn run(self) -> Result<(), ToolkitError> {
        self.current()?;
        if self.policy == WindowPosition::None || (!self.initial && self.policy != WindowPosition::CenterAlways) { return Ok(()); }
        let geom = self.native.get_geometry().await?;
        self.current()?;
        let (w, h) = (i64::from(geom.native.geometry.width), i64::from(geom.native.geometry.height));
        let (mut x, mut y, monitor) = if self.policy == WindowPosition::CenterOnParent {
            let Some(parent) = self.owner.upgrade().and_then(|o| o.owner.transient_for()).filter(|p| p.widget().get_mapped()) else { return Ok(()); };
            let native = parent.widget().get_window().ok_or_else(stale_err)?;
            drop(parent);
            let (origin, pg) = (native.get_origin().await?, native.get_geometry().await?);
            self.current()?;
            if pg.native.root != geom.native.root || !origin.same_screen { return Err(stale_err()); }
            let (px, py) = (i64::from(origin.native_x), i64::from(origin.native_y));
            let (pw, ph) = (i64::from(pg.native.geometry.width), i64::from(pg.native.geometry.height));
            (px + (pw - w) / 2, py + (ph - h) / 2, self.monitor_for_window(px, py, pw, ph))
        } else {
            let ptr = self.native.get_pointer().await?;
            self.current()?;
            let (px, py) = (root_coordinate(ptr.root_x)?, root_coordinate(ptr.root_y)?);
            let mon = if ptr.device.same_screen { self.monitor_at(px, py) } else { self.screen.get_monitor(self.screen.get_n_monitors() / 2) };
            if self.policy == WindowPosition::Mouse { (px - w / 2, py - h / 2, mon) } else {
                let mon = mon.ok_or_else(stale_err)?;
                let area = mon.snapshot().workarea;
                let (left, top) = (root_coordinate(area.x)?, root_coordinate(area.y)?);
                ((left + (root_coordinate(area.width)? - w) / 2).max(left), (top + (root_coordinate(area.height)? - h) / 2).max(top), Some(mon))
            }
        };
        if matches!(self.policy, WindowPosition::Mouse | WindowPosition::CenterOnParent) && let Some(mon) = &monitor {
            let b = mon.snapshot().native_bounds;
            let clamp = |pos: i64, ext: i64, base: i64, lim: i64| if ext > lim { base + lim / 2 - ext / 2 } else { pos.clamp(base, base + lim - ext) };
            (x, y) = (clamp(x, w, b.x(), i64::from(b.width())), clamp(y, h, b.y(), i64::from(b.height())));
        }
        let origin = self.native.get_origin().await?;
        self.current()?;
        if !origin.same_screen { return Err(stale_err()); }
        if (i64::from(origin.native_x), i64::from(origin.native_y)) != (x, y) {
            let rs = self.screen.get_root_scale_factor();
            self.native.move_window(rs.physical_to_logical(x), rs.physical_to_logical(y)).await?;
        }
        Ok(())
    }
}

fn startup_timestamp(identifier: Option<&str>) -> u32 {
    let Some(id) = identifier else { return 0; };
    let Some(marker) = id.rfind(WINDOW_STARTUP_TIME_MARKER) else { return 0; };
    let rest = id[marker + WINDOW_STARTUP_TIME_MARKER.len()..].trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (neg, rest) = match rest.as_bytes().first() {
        Some(b'-') => (true, &rest[1..]),
        Some(b'+') => (false, &rest[1..]),
        _ => (false, rest),
    };
    let (radix, rest) = if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X"))
        && hex.bytes().next().is_some_and(|b| b.is_ascii_hexdigit())
    {
        (16, hex)
    } else if rest.starts_with('0') {
        (8, rest)
    } else {
        (10, rest)
    };
    let digits = &rest[..rest.bytes().take_while(|b| char::from(*b).is_digit(radix)).count()];
    if digits.is_empty() { return 0; }
    let Ok(val) = u64::from_str_radix(digits, radix) else { return 0; };
    (if neg { val.wrapping_neg() } else { val }) as u32
}

pub(crate) struct WindowStartupMap { adapter: WindowNative, identifier: Option<Arc<str>> }
impl WindowStartupMap {
    fn capture(adapter: &WindowNative) -> Self {
        Self { adapter: adapter.clone(), identifier: adapter.0.owner.inner.startup_id.borrow().clone() }
    }
    async fn prepare_decorations(&self) -> Result<(), ToolkitError> {
        let owner = &self.adapter.0.owner;
        self.adapter.0.native.set_decorated(owner.get_decorated() && owner.snapshot().titlebar.is_none()).await
    }
    async fn prepare(&self) -> Result<(), ToolkitError> {
        let ts = startup_timestamp(self.identifier.as_deref());
        if ts != 0 {
            let time = X11FocusTime::timestamp(ts).map_err(|e| win_fmt(ErrorKind::Native, "gdk window: native", e))?;
            self.adapter.0.native.set_user_time(time).await?;
        }
        Ok(())
    }
    async fn notify_mapped(&self, consume: bool) -> Result<(), ToolkitError> {
        self.adapter.current()?;
        let owner = &self.adapter.0.owner;
        if !owner.environment().auto_startup_notification() || (consume && owner.get_window_type() == WindowType::Popup) { return Ok(()); }
        let id = self.identifier.as_deref();
        if id.is_none_or(|s| !s.starts_with(WINDOW_STARTUP_TIME_MARKER)) {
            self.adapter.0.native.set_startup_id(id).await?;
            let done = match id {
                Some(id) => self.adapter.0.display.notify_startup_complete(id).await,
                None => self.adapter.0.display.complete_initial_startup().await,
            };
            done.map_err(|e| win_fmt(ErrorKind::InvalidArgument, "window native: desktop", e))?;
        }
        if consume && self.identifier.is_some() { owner.inner.startup_id.borrow_mut().take(); }
        Ok(())
    }
    pub(crate) async fn complete(self) -> Result<(), ToolkitError> { self.notify_mapped(true).await }
}

// ---------------------------------------------------------------------------
// CSD System Menu, Titlebar Gestures & Edge Resize
// ---------------------------------------------------------------------------

const WINDOW_SYSTEM_MENU_KEYBOARD_POINT: [f64; 2] = [0.0, 0.0];
const WINDOW_SYSTEM_MENU_ANCHOR_EXTENT: i32 = 1;
const WINDOW_TITLEBAR_DOUBLE_CLICK_COUNT: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowSystemMenuAction { Restore, Move, Resize, Minimize, Maximize, ToggleAbove, Close }

const WINDOW_SYSTEM_MENU_ROWS: &[(WindowSystemMenuAction, &str)] = &[
    (WindowSystemMenuAction::Restore, "Restore"), (WindowSystemMenuAction::Move, "Move"),
    (WindowSystemMenuAction::Resize, "Resize"), (WindowSystemMenuAction::Minimize, "Minimize"),
    (WindowSystemMenuAction::Maximize, "Maximize"), (WindowSystemMenuAction::ToggleAbove, "Always on Top"),
    (WindowSystemMenuAction::Close, "Close"),
];

#[derive(Clone, Debug)]
pub struct WindowSystemMenuState {
    pub native: GdkWindowState,
    pub type_hint: GdkWindowTypeHint,
    pub visible: bool,
    pub resizable: bool,
    pub deletable: bool,
    pub above_requested: bool,
}
impl WindowSystemMenuState {
    fn sensitive(&self, action: WindowSystemMenuAction) -> bool {
        let iconified = self.native.iconified;
        let maximized = self.native.maximized && !iconified;
        let normal = self.type_hint == GdkWindowTypeHint::Normal;
        match action {
            WindowSystemMenuAction::Restore => (!self.visible || maximized || iconified) && (iconified || self.resizable) && normal,
            WindowSystemMenuAction::Move => !maximized && !iconified,
            WindowSystemMenuAction::Resize => self.resizable && !maximized && !iconified,
            WindowSystemMenuAction::Minimize => !iconified && normal,
            WindowSystemMenuAction::Maximize => !maximized && self.resizable && normal,
            WindowSystemMenuAction::ToggleAbove => !maximized,
            WindowSystemMenuAction::Close => self.deletable,
        }
    }
}

struct WindowSystemMenuInner {
    adapter: Weak<WindowNativeInner>,
    menu: Menu,
    rows: Vec<(WindowSystemMenuAction, MenuItem, HandlerId)>,
    state: WindowSystemMenuState,
    context: WeakMainContext,
    runtime: WeakEventRuntime,
    active: Cell<bool>,
    popup: RefCell<Option<WindowSystemMenuPopup>>,
}
impl WindowSystemMenuInner {
    fn retire(&self) {
        if self.active.replace(false) {
            if let Some(p) = self.popup.take() { p.close(); }
            self.menu.widget().destroy();
        }
    }
}
impl Drop for WindowSystemMenuInner {
    fn drop(&mut self) {
        self.retire();
        for (_, item, h) in &self.rows { item.disconnect(*h); }
    }
}

#[derive(Clone)]
pub struct WindowSystemMenu(Rc<WindowSystemMenuInner>);
impl WindowSystemMenu {
    pub fn menu(&self) -> Menu { self.0.menu.clone() }
    fn retire(&self) { self.0.retire(); }

    pub async fn popup_at_event(&self, event: &GdkEvent) -> Result<WindowSystemMenuPopup, ToolkitError> {
        let parent = self.0.adapter.upgrade().filter(|_| self.0.active.get()).map(WindowNative)
            .ok_or_else(|| win_err(ErrorKind::Stale, "window system menu: stale"))?;
        if !event.get_window().is_some_and(|w| w.display() == &parent.0.native.get_display() && w.native_id() == u64::from(parent.0.native.native_window().id())) {
            return Err(win_err(ErrorKind::ForeignChild, "window system menu: foreign event"));
        }
        if self.0.popup.borrow().is_some() {
            return Err(win_err(ErrorKind::AlreadyAttached, "window system menu: popup already prepared"));
        }
        let runtime = self.0.runtime.upgrade().ok_or_else(|| win_err(ErrorKind::NotFound, "window system menu: missing runtime"))?;
        let owner = Window::with_type_environment(WindowType::Popup, &parent.0.owner.environment())
            .map_err(|e| win_fmt(ErrorKind::Native, "window system menu: window", e))?;
        let popup = WindowSystemMenuPopup(Rc::new(WindowSystemMenuPopupInner {
            owner, runtime: runtime.downgrade(),
            created: RefCell::new(None), adapter: RefCell::new(None), binding: RefCell::new(None),
            registration: RefCell::new(None), closed: Cell::new(false), native_retired: Cell::new(false),
        }));
        self.0.popup.replace(Some(popup.clone()));
        if let Err(err) = popup.prepare(self, &parent, &runtime, event).await {
            popup.close();
            self.0.popup.replace(None);
            return Err(err);
        }
        Ok(popup)
    }
}

struct WindowSystemMenuPopupInner {
    owner: Window,
    runtime: WeakEventRuntime,
    created: RefCell<Option<GdkNativeWindowCreated>>,
    adapter: RefCell<Option<WindowNative>>,
    binding: RefCell<Option<MenuNativePopup>>,
    registration: RefCell<Option<(GdkDeviceWindow, OwnerId)>>,
    closed: Cell<bool>,
    native_retired: Cell<bool>,
}
impl WindowSystemMenuPopupInner {
    fn close(&self) {
        if !self.closed.replace(true) { self.owner.widget().destroy(); }
        drop(self.binding.take());
        if let (Some((win, adm)), Some(rt)) = (self.registration.take(), self.runtime.upgrade()) {
            rt.unregister_native_admission(&win, adm);
        }
        let win = self.created.borrow().as_ref().map(|c| c.window.clone());
        if let Some(w) = win.filter(|_| !self.native_retired.replace(true)) { let _ = w.destroy_queued(); }
    }
}
impl Drop for WindowSystemMenuPopupInner { fn drop(&mut self) { self.close(); } }

#[derive(Clone)]
pub struct WindowSystemMenuPopup(Rc<WindowSystemMenuPopupInner>);
impl WindowSystemMenuPopup {
    pub fn close(&self) { self.0.close(); }
    async fn prepare(&self, menu: &WindowSystemMenu, parent: &WindowNative, runtime: &EventRuntime, event: &GdkEvent) -> Result<(), ToolkitError> {
        let open = || if self.0.closed.get() { Err(win_err(ErrorKind::Stale, "window system menu: stale")) } else { Ok(()) };
        let bad_size = || win_err(ErrorKind::InvalidGeometry, "window system menu: invalid size");
        let (owner, menu_w, parent_w) = (&self.0.owner, menu.menu().widget(), parent.0.owner.widget());
        owner.set_decoration_runtime(runtime)?;
        owner.set_transient_for(Some(&parent.0.owner))?;
        let services = parent_w.effective_label_render_services()?;
        owner.widget().set_label_render_services(services.clone())?;
        menu_w.set_label_render_services(services)?;
        owner.widget().set_font_map(parent_w.get_font_map().as_ref())?;
        owner.widget().set_font_options(parent_w.get_font_options().as_ref())?;
        owner.widget().set_direction(Some(parent_w.direction()))?;
        menu.menu().adopt_popup_window(owner)?;
        menu_w.show()?;
        let width = menu_w.get_preferred_width()?;
        let height = menu_w.get_preferred_height_for_width(width.natural)?;
        if width.natural <= 0 || height.natural <= 0 { return Err(bad_size()); }
        owner.set_default_size(width.natural, height.natural);
        let scale = parent.0.native.get_scale_factor();
        let phys = scale.damage_rect(PixelRect::new(0, 0, width.natural as u32, height.natural as u32)?)?;
        let geom = X11WindowGeometry { x: 0, y: 0, width: u16::try_from(phys.width()).map_err(|_| bad_size())?, height: u16::try_from(phys.height()).map_err(|_| bad_size())? };
        let device = event.get_device().ok_or_else(|| win_err(ErrorKind::InvalidArgument, "window system menu: foreign event"))?;
        let device = if device.get_source() == GdkInputSource::Keyboard { device.get_associated_device().unwrap_or(device) } else { device };
        let ptr = parent.0.native.get_device_position(&device).await?;
        open()?;
        let anchor = MenuNativePopupAnchor {
            rect: GdkRectangle { x: ptr.x, y: ptr.y, width: WINDOW_SYSTEM_MENU_ANCHOR_EXTENT, height: WINDOW_SYSTEM_MENU_ANCHOR_EXTENT },
            rect_anchor: GdkGravity::SouthEast, menu_anchor: GdkGravity::NorthWest,
        };
        let created = GdkWindowDisplay::from_native(&parent.0.display)?
            .create_temporary_output(parent.0.screen.get_root_window(), geom, X11EventMask::DEFAULT, scale).await?;
        let native = created.window.clone();
        self.0.created.replace(Some(created));
        open()?;
        native.set_transient_for(Some(&parent.0.native)).await?;
        open()?;
        let adapter = WindowNative::bind(owner, &native, &parent.0.display).await?;
        self.0.adapter.replace(Some(adapter.clone()));
        open()?;
        runtime.register_native_window(&native, &owner.widget()).await?;
        open()?;
        let dev_win = GdkDeviceWindow::new(&native.get_display(), u64::from(native.native_window().id()))?;
        let adm = runtime.event_coordinates().registration_identity(&dev_win)?;
        self.0.registration.replace(Some((dev_win, adm)));
        let binding = MenuNativePopup::bind(&menu.menu(), &adapter, &runtime.context())?;
        self.0.binding.replace(Some(binding.clone()));
        binding.popup_at_rect(anchor)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowTitlebarGesture { DoubleClick, MiddleClick, RightClick }
impl WindowTitlebarGesture {
    pub const fn setting_name(self) -> &'static str {
        match self { Self::DoubleClick => "gtk-titlebar-double-click", Self::MiddleClick => "gtk-titlebar-middle-click", Self::RightClick => "gtk-titlebar-right-click" }
    }
    fn from_event(event: &GdkEvent) -> Option<Self> {
        if !matches!(event.get_event_type(), GdkEventType::ButtonPress | GdkEventType::DoubleButtonPress | GdkEventType::TripleButtonPress) { return None; }
        match event.get_button()? {
            GDK_BUTTON_PRIMARY if event.get_click_count() == Some(WINDOW_TITLEBAR_DOUBLE_CLICK_COUNT) => Some(Self::DoubleClick),
            GDK_BUTTON_MIDDLE => Some(Self::MiddleClick),
            GDK_BUTTON_SECONDARY => Some(Self::RightClick),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WindowTitlebarAction { None, ToggleMaximize, Minimize, Lower, Menu, Unsupported(String) }
impl WindowTitlebarAction {
    fn from_setting(value: Option<&str>) -> Self {
        match value {
            None | Some("none") => Self::None,
            Some(v) if v.starts_with("toggle-maximize") => Self::ToggleMaximize,
            Some("minimize") => Self::Minimize,
            Some("lower") => Self::Lower,
            Some("menu") => Self::Menu,
            Some(v) => Self::Unsupported(v.to_owned()),
        }
    }
}

impl WindowNative {
    pub fn system_menu(&self) -> Option<WindowSystemMenu> { self.0.system_menu.borrow().clone() }

    pub async fn build_system_menu(&self, runtime: &EventRuntime) -> Result<WindowSystemMenu, ToolkitError> {
        let (native, type_hint, owner) = (self.0.native.get_state().await?, self.get_type_hint().await?, &self.0.owner);
        let snapshot = owner.snapshot();
        let state = WindowSystemMenuState {
            above_requested: self.0.keep_above_requested.get().unwrap_or(native.above),
            native, type_hint, visible: owner.widget().is_visible(), resizable: snapshot.resizable, deletable: snapshot.deletable,
        };
        let menu = Menu::new(&MenuEnvironment::default())?;
        menu.widget().set_settings(owner.widget().bound_settings()?)?;
        let adapter = Rc::downgrade(&self.0);
        menu.attach_to_widget(&owner.widget(), Some(Rc::new(move |ev: &MenuDetach| {
            if let Some(a) = adapter.upgrade() {
                let retired = {
                    let mut cur = a.system_menu.borrow_mut();
                    if cur.as_ref().is_some_and(|m| m.menu().id() == ev.menu) { cur.take() } else { None }
                };
                if let Some(m) = retired { m.retire(); }
            }
        })))?;
        menu.widget().get_style_context()?.add_class("context-menu")?;
        let mut rows = Vec::new();
        for &(action, label) in WINDOW_SYSTEM_MENU_ROWS {
            if matches!(action, WindowSystemMenuAction::ToggleAbove | WindowSystemMenuAction::Close) {
                let sep = SeparatorMenuItem::new()?;
                menu.shell().append(&sep.menu_item())?;
                sep.widget().show()?;
            }
            let item = if action == WindowSystemMenuAction::ToggleAbove {
                let check = CheckMenuItem::new_with_label(label)?;
                check.set_active(state.above_requested)?;
                check.item().clone()
            } else {
                MenuItem::new_with_label(label)?
            };
            item.widget().set_sensitive(state.sensitive(action))?;
            item.widget().show()?;
            menu.shell().append(&item)?;
            let weak = Rc::downgrade(&self.0);
            let h = item.connect_activate(move |item| {
                if let Some(a) = weak.upgrade().map(WindowNative) { a.queue_system_menu_action(action, item); }
            });
            rows.push((action, item, h));
        }
        let menu = WindowSystemMenu(Rc::new(WindowSystemMenuInner {
            adapter: Rc::downgrade(&self.0), menu, rows, state,
            context: runtime.context().downgrade(), runtime: runtime.downgrade(),
            active: Cell::new(true), popup: RefCell::new(None),
        }));
        if let Some(old) = self.0.system_menu.replace(Some(menu.clone())) { old.retire(); }
        Ok(menu)
    }

    fn queue_system_menu_action(&self, action: WindowSystemMenuAction, item: &MenuItem) {
        let Some(menu) = self.system_menu() else { return; };
        if !menu.0.active.get() || !menu.0.rows.iter().any(|(k, r, _)| *k == action && r.id() == item.id()) { return; }
        let Some(ctx) = menu.0.context.upgrade() else { return; };
        let above = (action == WindowSystemMenuAction::ToggleAbove)
            .then(|| !self.0.keep_above_requested.get().unwrap_or(menu.0.state.above_requested));
        let (adapter, source) = (Rc::downgrade(&self.0), Rc::downgrade(&menu.0));
        ctx.spawn_local(async move {
            if let (Some(a), Some(m)) = (adapter.upgrade(), source.upgrade()) && m.active.get() {
                let _ = WindowNative(a).execute_system_menu_action(&WindowSystemMenu(m), action, above).await;
            }
        });
        if let Some(above) = above { self.0.keep_above_requested.set(Some(above)); }
    }

    async fn execute_system_menu_action(&self, menu: &WindowSystemMenu, action: WindowSystemMenuAction, above: Option<bool>) -> Result<(), ToolkitError> {
        let state = self.0.native.get_state().await?;
        let ([x, y], btn, time) = (WINDOW_SYSTEM_MENU_KEYBOARD_POINT, X11_KEYBOARD_DRAG_BUTTON, X11FocusTime::current_time());
        match action {
            WindowSystemMenuAction::Restore => if state.maximized { self.unmaximize().await?; } else if state.iconified { self.deiconify().await?; },
            WindowSystemMenuAction::Move => self.begin_move_drag(btn, x, y, time).await?,
            WindowSystemMenuAction::Resize => self.begin_resize_drag(X11ResizeEdge::NorthWest, btn, x, y, time).await?,
            WindowSystemMenuAction::Minimize => { if state.maximized { self.unmaximize().await?; } self.iconify().await?; }
            WindowSystemMenuAction::Maximize => { if state.iconified { self.deiconify().await?; } self.maximize().await?; }
            WindowSystemMenuAction::ToggleAbove => if let Some(above) = above { self.0.native.set_keep_above(above).await?; },
            WindowSystemMenuAction::Close => {
                let rt = menu.0.runtime.upgrade().ok_or_else(|| win_err(ErrorKind::Unavailable, "window system menu: missing runtime"))?;
                self.0.owner.close(&rt)?;
            }
        }
        Ok(())
    }

    fn queue_titlebar_input(&self, event: &GdkEvent) -> bool { self.admit_titlebar_input(event).unwrap_or(false) }

    fn admit_titlebar_input(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        let owner = &self.0.owner;
        let snapshot = owner.snapshot();
        let Some(child) = snapshot.titlebar.as_ref().filter(|_| snapshot.decorated) else { return Ok(false); };
        let Some(runtime) = owner.widget().current_event_runtime()? else { return Ok(false); };
        let Some(target) = runtime.current_event_target() else { return Ok(false); };
        let device = event.get_device().ok_or_else(|| win_err(ErrorKind::NotFound, "window titlebar action: missing device"))?;
        if self.0.display.identity().device_is_grabbed(&device)? { return Ok(false); }
        let single_primary = event.get_event_type() == GdkEventType::ButtonPress
            && event.get_button() == Some(GDK_BUTTON_PRIMARY) && event.get_click_count().unwrap_or(1) == 1;
        let edge = (single_primary && owner.resizable() && !owner.is_maximized() && !owner.is_fullscreen()).then(|| {
            let a = owner.widget().allocation();
            runtime.event_coordinates().point(event, &owner.widget()).ok().and_then(|p| csd_resize_edge(p.x, p.y, a.width, a.height))
        }).flatten();
        let gesture = WindowTitlebarGesture::from_event(event);
        if !single_primary && gesture.is_none() { return Ok(false); }
        if edge.is_none() {
            let tb = child.object.widget_state();
            if !tb.is_effectively_visible() || !tb.is_effectively_sensitive() { return Ok(false); }
            let (pt, a) = (runtime.event_coordinates().point(event, &tb)?, tb.allocation());
            if pt.x < 0.0 || pt.y < 0.0 || pt.x >= f64::from(a.width) || pt.y >= f64::from(a.height) { return Ok(false); }
            if target.shares_state_with(&owner.widget()) {
                for item in tb.direct_children()? {
                    let w = item.widget_state();
                    if !w.get_mapped() || w.get_style_context().is_ok_and(|c| c.has_class("title")) { continue; }
                    let (loc, b) = (runtime.event_coordinates().point(event, &w)?, w.allocation());
                    if loc.x >= 0.0 && loc.y >= 0.0 && loc.x < f64::from(b.width) && loc.y < f64::from(b.height) { return Ok(false); }
                }
            } else if !titlebar_background(&target, &child.object) {
                return Ok(false);
            }
        }
        if single_primary {
            let root = event.get_root_coords().map(|p| (p.x, p.y)).unwrap_or_default();
            let time = X11FocusTime::timestamp(event.get_time()).unwrap_or_else(|_| X11FocusTime::current_time());
            let adapter = Rc::downgrade(&self.0);
            runtime.context().spawn_local(async move {
                if let Some(a) = adapter.upgrade().map(WindowNative) {
                    let btn = GDK_BUTTON_PRIMARY as u8;
                    let _ = match edge {
                        Some(edge) => a.begin_resize_drag(edge, btn, root.0, root.1, time).await,
                        None => a.begin_move_drag(btn, root.0, root.1, time).await,
                    };
                }
            });
            return Ok(true);
        }
        let Some(gesture) = gesture else { return Ok(false); };
        if matches!(owner.titlebar_policy(gesture)?, WindowTitlebarAction::None | WindowTitlebarAction::Unsupported(_)) { return Ok(false); }
        let (adapter, weak_rt, ev) = (Rc::downgrade(&self.0), runtime.downgrade(), event.clone());
        runtime.context().spawn_local(async move {
            if let Some(a) = adapter.upgrade().map(WindowNative) { let _ = a.execute_titlebar_action(&ev, weak_rt.upgrade()).await; }
        });
        Ok(true)
    }

    async fn execute_titlebar_action(&self, event: &GdkEvent, runtime: Option<EventRuntime>) -> Result<bool, ToolkitError> {
        let Some(gesture) = WindowTitlebarGesture::from_event(event) else { return Ok(false); };
        if !event.get_window().is_some_and(|w| w.display() == &self.0.native.get_display() && w.native_id() == u64::from(self.0.native.native_window().id())) {
            return Err(win_err(ErrorKind::ForeignChild, "window titlebar action: foreign event"));
        }
        match self.0.owner.titlebar_policy(gesture)? {
            WindowTitlebarAction::None | WindowTitlebarAction::Unsupported(_) => Ok(false),
            WindowTitlebarAction::ToggleMaximize => {
                if self.0.owner.resizable() && self.get_type_hint().await? == GdkWindowTypeHint::Normal {
                    if self.is_maximized().await? { self.unmaximize().await?; } else { self.maximize().await?; }
                }
                Ok(true)
            }
            WindowTitlebarAction::Minimize => { self.iconify().await?; Ok(true) }
            WindowTitlebarAction::Lower => { self.0.native.lower().await?; Ok(true) }
            WindowTitlebarAction::Menu => {
                if self.0.native.show_window_menu(event).await? { return Ok(true); }
                let rt = match runtime.or_else(|| self.0.owner.decoration_runtime()) {
                    Some(rt) => rt,
                    None => self.0.owner.widget().current_event_runtime()?
                        .ok_or_else(|| win_err(ErrorKind::NotFound, "window titlebar action: missing runtime"))?,
                };
                self.build_system_menu(&rt).await?.popup_at_event(event).await?;
                Ok(true)
            }
        }
    }
}

fn titlebar_background(target: &WidgetState, titlebar: &OwnedWidget) -> bool {
    let tb = titlebar.widget_state();
    target.shares_state_with(&tb)
        || (target.get_style_context().ok().is_some_and(|c| c.has_class("title")) && target.is_ancestor(&tb).unwrap_or(false))
}

fn csd_resize_edge(x: f64, y: f64, width: i32, height: i32) -> Option<X11ResizeEdge> {
    use X11ResizeEdge as E;
    const B: f64 = 5.0;
    let (w, h) = (f64::from(width), f64::from(height));
    if w <= B * 2.0 || h <= B * 2.0 || x < 0.0 || y < 0.0 || x >= w || y >= h { return None; }
    match (x < B, x >= w - B, y < B, y >= h - B) {
        (true, false, true, false) => Some(E::NorthWest), (false, true, true, false) => Some(E::NorthEast),
        (true, false, false, true) => Some(E::SouthWest), (false, true, false, true) => Some(E::SouthEast),
        (true, false, false, false) => Some(E::West), (false, true, false, false) => Some(E::East),
        (false, false, true, false) => Some(E::North), (false, false, false, true) => Some(E::South),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// OffscreenWindow
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct OffscreenTarget {
    pixels: Rc<RefCell<CpuSurface>>,
    surface: GdkRasterSurface,
    dimensions: PixelDimensions,
    logical_dimensions: PixelDimensions,
}

struct OffscreenClock { clock: GdkFrameClock, handlers: Vec<HandlerId> }
impl Drop for OffscreenClock {
    fn drop(&mut self) { for h in self.handlers.drain(..) { self.clock.disconnect(h); } }
}

#[derive(Default)]
struct OffscreenState {
    target: RefCell<Option<OffscreenTarget>>,
    clock: RefCell<Option<OffscreenClock>>,
    draw_handler: Cell<Option<HandlerId>>,
    change_handler: Cell<Option<HandlerId>>,
    rendering: Cell<bool>,
    painted: Cell<bool>,
    drive_pending: Rc<Cell<bool>>,
    damaged: Signal<OffscreenDamage>,
}

struct OffscreenInner { window: Window, st: OffscreenState }
impl std::ops::Deref for OffscreenInner {
    type Target = OffscreenState;
    fn deref(&self) -> &Self::Target { &self.st }
}
impl Drop for OffscreenInner {
    fn drop(&mut self) {
        let w = self.window.widget();
        if let Some(h) = self.st.draw_handler.take() { w.disconnect_frame_handler(h); }
        if let Some(h) = self.st.change_handler.take() { w.disconnect_changed(h); }
        w.detach_frame_clock();
    }
}

#[derive(Clone, Copy, Debug)]
pub struct OffscreenDamage { pub dimensions: PixelDimensions }

struct OffscreenRenderScope<'a>(&'a Cell<bool>);
impl Drop for OffscreenRenderScope<'_> { fn drop(&mut self) { self.0.set(false); } }

fn drive_raster<T>(future: impl std::future::Future<Output = Result<T, ToolkitError>>) -> Result<T, ToolkitError> {
    let mut future = std::pin::pin!(future);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match std::future::Future::poll(future.as_mut(), &mut cx) {
        std::task::Poll::Ready(res) => res.map_err(|e| win_fmt(ErrorKind::Native, "offscreen window: native", e)),
        std::task::Poll::Pending => Err(win_err(ErrorKind::Native, "offscreen window: native pending")),
    }
}

#[derive(Clone)]
pub struct OffscreenWindow(Rc<OffscreenInner>);

impl WidgetObject for OffscreenWindow {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        crate::widget_object::collect_show_all_children(self.0.window.child().iter())
    }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if child.widget_state().is_toplevel() {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget child addition: refused"));
        }
        self.0.window.add_child(child)?;
        let _ = self.widget().queue_resize();
        Ok(())
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.0.window.remove_child(child) }
}

impl OffscreenWindow {
    pub fn new() -> Result<Self, ToolkitError> { Self::with_environment(&WindowEnvironment::new()) }
    pub fn with_environment(environment: &WindowEnvironment) -> Result<Self, ToolkitError> {
        let window = Window::with_environment(environment)?;
        window.inner.flags.offscreen.set(true);
        window.widget().set_constructed_type("GtkOffscreenWindow", "window");
        let owner = Self(Rc::new(OffscreenInner { window, st: OffscreenState::default() }));
        let weak = Rc::downgrade(&owner.0);
        owner.widget().set_owned_body_capture(move || weak.upgrade().map(|i| OwnedWidget::new(OffscreenWindow(i))))?;
        let weak = Rc::downgrade(&owner.0);
        owner.0.draw_handler.set(Some(owner.widget().connect_draw(move |event| {
            if let Some(o) = weak.upgrade().map(OffscreenWindow) {
                o.0.painted.set(true);
                if let Some(c) = o.0.window.child() { let _ = c.widget_state().draw(&event.context); }
            }
            false
        })?));
        let weak = Rc::downgrade(&owner.0);
        owner.0.change_handler.set(Some(owner.widget().connect_changed(move |change| {
            let Some(o) = weak.upgrade().map(OffscreenWindow) else { return; };
            match change {
                WidgetChange::Destroyed => o.unrealize(),
                WidgetChange::Visible(v) if v.current => { if !o.0.rendering.get() { let _ = o.render(); } }
                WidgetChange::Visible(_) => { let _ = drive_raster(o.widget().unmap()); }
                _ => {}
            }
        })?));
        Ok(owner)
    }

    pub fn window(&self) -> Window { self.0.window.clone() }
    pub fn widget(&self) -> WidgetState { self.0.window.widget() }
    pub fn child(&self) -> Option<OwnedWidget> { self.0.window.child() }
    pub fn get_surface(&self) -> Option<GdkRasterSurface> { self.0.target.borrow().as_ref().map(|t| t.surface.clone()) }
    pub fn get_pixbuf(&self) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
        self.get_surface().map(|s| s.snapshot().map_err(|e| win_fmt(ErrorKind::InvalidArgument, "offscreen window: raster", e))).transpose()
    }
    pub(crate) fn logical_dimensions(&self) -> Option<PixelDimensions> { self.0.target.borrow().as_ref().map(|t| t.logical_dimensions) }

    pub fn set_child(&self, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        if child.is_some_and(|c| c.widget_state().is_toplevel()) {
            return Err(win_err(ErrorKind::InvalidArgument, "offscreen window: nested toplevel"));
        }
        self.0.window.set_child(child)?;
        let _ = self.widget().queue_resize();
        Ok(())
    }
    pub fn unrealize(&self) {
        if !self.widget().is_destroyed() { let _ = drive_raster(self.widget().unrealize()); }
        let retired = self.0.target.replace(None);
        self.widget().detach_frame_clock();
        drop((retired, self.0.clock.replace(None)));
    }

    crate::signal_methods! {
        pub connect connect_damage(&OffscreenDamage) => [0.damaged];
        pub disconnect disconnect_damage => [0.damaged];
    }

    fn minimum_dimensions(&self) -> Result<PixelDimensions, ToolkitError> {
        PixelDimensions::new(self.widget().get_preferred_width()?.minimum.max(1) as u32, self.widget().get_preferred_height()?.minimum.max(1) as u32)
    }
    pub fn render(&self) -> Result<(), ToolkitError> { self.render_at_size(self.minimum_dimensions()?) }
    pub fn render_at_scale(&self, scale: ScaleFactor) -> Result<(), ToolkitError> {
        if self.0.rendering.get() { return Err(win_err(ErrorKind::Busy, "offscreen window: reentrant")); }
        if self.0.window.inner.flags.raster_scale.replace(scale) != scale {
            self.widget().detach_frame_clock();
            self.0.target.borrow_mut().take();
        }
        self.render()
    }
    pub fn render_at_size(&self, dimensions: PixelDimensions) -> Result<(), ToolkitError> {
        if self.widget().get_window().is_some() { return Err(win_err(ErrorKind::Native, "offscreen window: native window bound")); }
        if self.0.rendering.replace(true) { return Err(win_err(ErrorKind::Busy, "offscreen window: reentrant")); }
        let _scope = OffscreenRenderScope(&self.0.rendering);
        self.widget().set_visible(true)?;
        self.allocate(dimensions)?;
        let target = self.realize_cpu(dimensions)?;
        let widget = self.widget();
        drive_raster(widget.map())?;
        drive_raster(widget.sync_raster_descendants())?;
        widget.refresh_scale_subtree()?;
        let staged = Rc::new(RefCell::new(CpuSurface::new(target.dimensions, RgbaPixel::TRANSPARENT)?));
        widget.draw(&WidgetDrawContext::new(staged.clone(), dimensions.bounds()).with_scale(self.0.window.inner.flags.raster_scale.get())?.with_direct_surface(true))?;
        *target.pixels.borrow_mut() = staged.borrow().clone();
        self.0.painted.set(false);
        if self.0.clock.borrow().is_none() { self.install_clock(GdkFrameClock::new(), true)?; } else { self.bind_clock_target()?; }
        self.0.damaged.emit(&OffscreenDamage { dimensions: target.dimensions });
        Ok(())
    }
    fn allocate(&self, d: PixelDimensions) -> Result<(), ToolkitError> {
        let to_i32 = |v: u32| i32::try_from(v).map_err(|_| win_err(ErrorKind::Overflow, "window: invalid bounds"));
        self.widget().size_allocate(GdkRectangle { x: 0, y: 0, width: to_i32(d.width())?, height: to_i32(d.height())? })
    }
    pub fn attach_frame_clock(&self, clock: &GdkFrameClock) -> Result<(), ToolkitError> {
        if self.0.target.borrow().is_none() { return Err(win_err(ErrorKind::InvalidArgument, "offscreen window: not realized")); }
        self.install_clock(clock.clone(), false)
    }
    fn install_clock(&self, clock: GdkFrameClock, owned: bool) -> Result<(), ToolkitError> {
        self.widget().detach_frame_clock();
        self.0.clock.replace(None);
        let weak = Rc::downgrade(&self.0);
        let layout = clock.connect_phase(GdkFramePhase::Layout, move |_| {
            if let Some(o) = weak.upgrade().map(OffscreenWindow) { let _ = o.follow_request(); }
        });
        let weak = Rc::downgrade(&self.0);
        let after = clock.connect_phase(GdkFramePhase::AfterPaint, move |_| {
            let Some(o) = weak.upgrade().map(OffscreenWindow) else { return; };
            let target = o.0.target.borrow().clone();
            if let (true, Some(t)) = (o.0.painted.replace(false), target) {
                o.0.damaged.emit(&OffscreenDamage { dimensions: t.dimensions });
            }
        });
        let mut handlers = vec![layout, after];
        if owned && let Some(ctx) = self.0.window.window_work_context() {
            let (pending, source) = (self.0.drive_pending.clone(), clock.downgrade());
            handlers.push(clock.connect_schedule(move |deadline| {
                let Some(deadline) = *deadline else { return; };
                if pending.replace(true) { return; }
                let (pending, source) = (pending.clone(), source.clone());
                ctx.spawn_local(async move {
                    pending.set(false);
                    if let Some(clock) = source.upgrade() {
                        let _ = clock.drive_at(deadline.max(clock.observe_monotonic_time().unwrap_or(0)));
                    }
                });
            }));
        }
        self.0.clock.replace(Some(OffscreenClock { clock, handlers }));
        self.bind_clock_target()
    }
    fn bind_clock_target(&self) -> Result<(), ToolkitError> {
        let err = || win_err(ErrorKind::InvalidArgument, "offscreen window: not realized");
        let target = self.0.target.borrow().clone().ok_or_else(err)?;
        let clock = self.0.clock.borrow().as_ref().map(|c| c.clock.clone()).ok_or_else(err)?;
        self.widget().attach_frame_clock(&clock, Some(WidgetDrawContext::new(target.pixels, target.logical_dimensions.bounds()).with_scale(target.surface.device_scale())?))
    }
    fn follow_request(&self) -> Result<(), ToolkitError> {
        if !self.widget().is_visible() || self.0.rendering.get() { return Ok(()); }
        if self.widget().get_mapped() { drive_raster(self.widget().sync_raster_descendants())?; }
        let d = self.minimum_dimensions()?;
        if self.0.target.borrow().as_ref().map(|t| t.logical_dimensions) == Some(d) { return Ok(()); }
        self.allocate(d)?;
        self.realize_cpu(d)?;
        self.bind_clock_target()?;
        self.widget().queue_draw()
    }
    fn realize_cpu(&self, logical_dimensions: PixelDimensions) -> Result<OffscreenTarget, ToolkitError> {
        let scale = self.0.window.inner.flags.raster_scale.get();
        let phys = scale.damage_rect(logical_dimensions.bounds())?;
        let dimensions = PixelDimensions::new(phys.width(), phys.height())?;
        if let Some(t) = self.0.target.borrow().as_ref().filter(|t| t.dimensions == dimensions && t.logical_dimensions == logical_dimensions && t.surface.device_scale() == scale) {
            return Ok(t.clone());
        }
        let pixels = Rc::new(RefCell::new(CpuSurface::new(dimensions, RgbaPixel::TRANSPARENT)?));
        let surface = GdkRasterSurface::from_shared_pixels(pixels.clone(), scale, [0.0; 2], crate::color::RgbProfile::Srgb)?;
        let target = OffscreenTarget { pixels, surface, dimensions, logical_dimensions };
        drop(self.0.target.replace(Some(target.clone())));
        Ok(target)
    }
}

#[cfg(test)]
mod csd_tests {
    use super::{Window, csd_resize_edge};
    use crate::x11::X11ResizeEdge;

    #[test]
    fn default_csd_titlebar_installs_and_syncs_title() {
        let win = Window::new();
        win.set_title(Some("Initial Title")).expect("set_title");
        assert!(win.snapshot().titlebar.is_none());
        win.install_default_csd_titlebar().expect("install default CSD titlebar");
        assert!(win.snapshot().titlebar.is_some());
        assert!(win.snapshot().client_decorations_requested());
        let tb = win.snapshot().titlebar.as_ref().expect("titlebar present").object.widget_state();
        assert!(tb.get_style_context().expect("style").has_class("default-decoration"));
        assert!(tb.get_style_context().expect("style").has_class("titlebar"));
        win.set_title(Some("Updated Title")).expect("update title");
        assert_eq!(win.snapshot().title.as_deref(), Some("Updated Title"));
    }

    #[test]
    fn csd_resize_edge_detects_corners_edges_and_interior() {
        assert_eq!(csd_resize_edge(2.0, 2.0, 800, 600), Some(X11ResizeEdge::NorthWest));
        assert_eq!(csd_resize_edge(798.0, 2.0, 800, 600), Some(X11ResizeEdge::NorthEast));
        assert_eq!(csd_resize_edge(2.0, 598.0, 800, 600), Some(X11ResizeEdge::SouthWest));
        assert_eq!(csd_resize_edge(798.0, 598.0, 800, 600), Some(X11ResizeEdge::SouthEast));
        assert_eq!(csd_resize_edge(2.0, 300.0, 800, 600), Some(X11ResizeEdge::West));
        assert_eq!(csd_resize_edge(798.0, 300.0, 800, 600), Some(X11ResizeEdge::East));
        assert_eq!(csd_resize_edge(400.0, 2.0, 800, 600), Some(X11ResizeEdge::North));
        assert_eq!(csd_resize_edge(400.0, 598.0, 800, 600), Some(X11ResizeEdge::South));
        assert_eq!(csd_resize_edge(400.0, 300.0, 800, 600), None);
    }
}
