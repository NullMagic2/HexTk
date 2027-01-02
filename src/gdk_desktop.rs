//! Module: hex_toolkit::gdk_desktop
//! Purpose: Own display services, cursor images and native input/output observations.
//! Created: 2026-10-24
//! Architecture: Follows GTK3.24.52 gdkapplaunchcontext.c, gdkcursor.c, gdkdisplay-x11.c (GTK
//! authors, LGPL-2.0-or-later). GdkNativeDisplay owns worker-backed queries, XI2 queries, keymap
//! preparation, selection translation, settings/Xft defaults and cursor caches; callbacks run
//! directly. Xcursor layout follows X.Org libXcursor1.2.3; HYPER follows GdkPixbuf2.42.12 pixops.
//! GdkEventSource tasks on the manager's attached main context deliver events.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::surface::RgbaPixel;
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt;
use std::rc::{Rc, Weak};

pub(crate) const MAX_GDK_CURSOR_EDGE: u32 = 1024;
pub(crate) const MAX_GDK_CURSOR_PIXELS: usize = MAX_GDK_CURSOR_EDGE as usize * MAX_GDK_CURSOR_EDGE as usize;
pub(crate) const MAX_GDK_CURSOR_FILE_BYTES: usize = 64 * 1_048_576;
pub(crate) const MAX_GDK_CURSOR_FILE_TOC: usize = 65_536;
pub(crate) const MAX_GDK_CURSOR_FILE_PIXELS: usize = MAX_GDK_CURSOR_PIXELS * 16;
pub(crate) const MAX_GDK_CURSOR_THEME_DEPTH: usize = 32;
pub(crate) const MAX_GDK_CURSOR_THEME_LOOKUPS: usize = 16_384;
pub(crate) const MAX_GDK_CURSOR_THEME_INDEX_BYTES: usize = 1_048_576;
const CURSOR_THEME_INDEX_LINE_BYTES: usize = 8191;
const CURSOR_DEFAULT_THEME_PATH: &str = "~/.local/share/icons:~/.icons:/usr/share/icons:/usr/share/pixmaps";
const CURSOR_THEME_PATH_ENVIRONMENT: &str = "XCURSOR_PATH";
const CURSOR_THEME_ENVIRONMENT: &str = "XCURSOR_THEME";
const CURSOR_RESIZED_ENVIRONMENT: &str = "XCURSOR_RESIZED";
const CURSOR_THEME_HOME_ENVIRONMENT: &str = "HOME";
pub(crate) const GDK_CURRENT_TIME: u32 = 0;
const DEFAULT_DOUBLE_CLICK_TIME_MS: u32 = 250;
const DEFAULT_DOUBLE_CLICK_DISTANCE: u32 = 5;
const CURSOR_LAST_BUILTIN: i32 = crate::x11::MAX_X11_CURSOR_GLYPH as i32;
const CURSOR_BLANK: i32 = -2;
const CURSOR_PIXMAP: i32 = -1;
const CURSOR_BUILTIN_NAMES: [&str; CURSOR_LAST_BUILTIN as usize / 2 + 1] = [
    "X_cursor", "arrow", "based_arrow_down", "based_arrow_up", "boat", "bogosity",
    "bottom_left_corner", "bottom_right_corner", "bottom_side", "bottom_tee", "box_spiral",
    "center_ptr", "circle", "clock", "coffee_mug", "cross", "cross_reverse", "crosshair",
    "diamond_cross", "dot", "dotbox", "double_arrow", "draft_large", "draft_small", "draped_box",
    "exchange", "fleur", "gobbler", "gumby", "hand1", "hand2", "heart", "icon", "iron_cross",
    "left_ptr", "left_side", "left_tee", "leftbutton", "ll_angle", "lr_angle", "man",
    "middlebutton", "mouse", "pencil", "pirate", "plus", "question_arrow", "right_ptr",
    "right_side", "right_tee", "rightbutton", "rtl_logo", "sailboat", "sb_down_arrow",
    "sb_h_double_arrow", "sb_left_arrow", "sb_right_arrow", "sb_up_arrow", "sb_v_double_arrow",
    "shuttle", "sizing", "spider", "spraycan", "star", "target", "tcross", "top_left_arrow",
    "top_left_corner", "top_right_corner", "top_side", "top_tee", "trek", "ul_angle", "umbrella",
    "ur_angle", "watch", "xterm",
];
const CURSOR_CSS_FALLBACKS: &[(&str, &str)] = &[
    ("default", "left_ptr"), ("help", "left_ptr"), ("context-menu", "left_ptr"), ("pointer", "hand"),
    ("progress", "left_ptr_watch"), ("wait", "watch"), ("cell", "crosshair"), ("crosshair", "cross"),
    ("text", "xterm"), ("vertical-text", "xterm"), ("alias", "dnd-link"), ("copy", "dnd-copy"),
    ("move", "dnd-move"), ("no-drop", "dnd-none"), ("dnd-ask", "dnd-copy"),
    ("not-allowed", "crossed_circle"), ("grab", "hand2"), ("grabbing", "hand2"),
    ("all-scroll", "left_ptr"), ("col-resize", "h_double_arrow"), ("row-resize", "v_double_arrow"),
    ("n-resize", "top_side"), ("e-resize", "right_side"), ("s-resize", "bottom_side"),
    ("w-resize", "left_side"), ("ne-resize", "top_right_corner"), ("nw-resize", "top_left_corner"),
    ("se-resize", "bottom_right_corner"), ("sw-resize", "bottom_left_corner"),
    ("ew-resize", "h_double_arrow"), ("ns-resize", "v_double_arrow"),
    ("nesw-resize", "fd_double_arrow"), ("nwse-resize", "bd_double_arrow"),
    ("zoom-in", "left_ptr"), ("zoom-out", "left_ptr"), ("all-resize", "move"),
];
const CURSOR_HYPER_PHASE_BITS: u32 = 4;
const CURSOR_HYPER_PHASES: usize = 1 << CURSOR_HYPER_PHASE_BITS;
const CURSOR_HYPER_SHIFT: u32 = 16;
const CURSOR_HYPER_ONE: i64 = 1 << CURSOR_HYPER_SHIFT;
const CURSOR_HYPER_RADIUS_PADDING: f64 = 3.0;
const CURSOR_HYPER_OFFSET: i64 = -CURSOR_HYPER_ONE;
const CURSOR_HYPER_PRESCALE_TAPS: usize = 1000;
const CURSOR_HYPER_DISABLE_PRESCALE: &str = "GDK_PIXBUF_DISABLE_TWO_STEP_SCALER";
const XCURSOR_FILE_MAGIC: u32 = 0x7275_6358;
const XCURSOR_IMAGE_TYPE: u32 = 0xfffd_0002;
const XCURSOR_WORD_BYTES: usize = 4;
const XCURSOR_HEADER_LENGTH: usize = 4 * XCURSOR_WORD_BYTES;
const XCURSOR_IMAGE_HEADER_LENGTH: usize = 9 * XCURSOR_WORD_BYTES;
const XCURSOR_IMAGE_VERSION: u32 = 1;

fn err_new(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Native, kind, msg) }
fn err_msg(kind: ErrorKind, msg: String) -> ToolkitError { ToolkitError::message(ErrorDomain::Native, kind, msg) }
fn nd_wrong() -> ToolkitError { err_new(ErrorKind::InvalidArgument, "gdk native desktop: wrong reply") }
fn nd_stale() -> ToolkitError { err_new(ErrorKind::Stale, "gdk native desktop: stale") }
fn nd_desktop(e: impl fmt::Debug) -> ToolkitError { err_msg(ErrorKind::InvalidArgument, format!("gdk native desktop: desktop: {e:?}")) }
fn nd_worker(e: impl fmt::Debug) -> ToolkitError { err_msg(ErrorKind::InvalidArgument, format!("gdk native desktop: worker: {e:?}")) }
fn nd_device(e: impl fmt::Debug) -> ToolkitError { err_msg(ErrorKind::InvalidArgument, format!("gdk native desktop: device: {e:?}")) }
fn nd_native(e: impl fmt::Debug) -> ToolkitError { err_msg(ErrorKind::Native, format!("gdk native desktop: native: {e:?}")) }
fn nd_program(e: impl fmt::Debug) -> ToolkitError { err_msg(ErrorKind::InvalidArgument, format!("gdk native desktop: program: {e:?}")) }
fn cursor_worker(e: impl fmt::Debug) -> ToolkitError { err_msg(ErrorKind::InvalidArgument, format!("gdk cursor native: worker: {e:?}")) }
fn settings_stale() -> ToolkitError { err_new(ErrorKind::Stale, "gdk native settings: stale") }
fn settings_wrap(e: impl fmt::Debug) -> ToolkitError { err_msg(ErrorKind::InvalidArgument, format!("gdk native settings: settings: {e:?}")) }
fn settings_desktop(e: impl fmt::Debug) -> ToolkitError { err_msg(ErrorKind::InvalidArgument, format!("gdk native settings: desktop: {e:?}")) }
fn win_coord() -> ToolkitError { ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range") }
fn win_native(e: impl fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Window, ErrorKind::Native, format!("gdk window: native: {e:?}")) }
fn err_invalid_image() -> ToolkitError { err_new(ErrorKind::Render, "gdk desktop: invalid image") }

struct DisplayInner {
    owner: OwnerId,
    name: String,
    closed: Cell<bool>,
    native: RefCell<Option<WeakGdkNativeDisplay>>,
    native_opening: Cell<bool>,
    click_time: Cell<u32>,
    click_distance: Cell<u32>,
    click_settings: Cell<Option<OwnerId>>,
    clicks: RefCell<crate::gdk_event::GdkClickState>,
    grabs: RefCell<Vec<GdkGrabEntry>>,
    cursor_defaults: RefCell<Option<Result<GdkCursorDefaultsSnapshot, ToolkitError>>>,
    cursor_defaults_revision: Cell<u64>,
    drag_sources: RefCell<Vec<LocalDragSource>>,
}

struct LocalDragSource {
    token: OwnerId,
    window: crate::gdk_window::WeakGdkWindow,
    body: crate::widget_object::WeakOwnedWidget,
    visible: Rc<Cell<bool>>,
    context: crate::gdk_drag::WeakGdkDragContext,
}

#[derive(Clone)]
pub struct GdkDisplay(Rc<DisplayInner>);

impl fmt::Debug for GdkDisplay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GdkDisplay").field("name", &self.0.name).field("closed", &self.is_closed()).finish()
    }
}
impl PartialEq for GdkDisplay { fn eq(&self, other: &Self) -> bool { self.0.owner == other.0.owner } }
impl Eq for GdkDisplay {}

impl GdkDisplay {
    pub fn new(name: &str) -> Result<Self, ToolkitError> {
        Ok(Self(Rc::new(DisplayInner {
            owner: OwnerId::new(), name: desktop_name(name)?, closed: Cell::new(false),
            native: RefCell::new(None), native_opening: Cell::new(false),
            click_time: Cell::new(DEFAULT_DOUBLE_CLICK_TIME_MS),
            click_distance: Cell::new(DEFAULT_DOUBLE_CLICK_DISTANCE),
            click_settings: Cell::new(None), clicks: RefCell::new(Default::default()),
            grabs: RefCell::new(Vec::new()), cursor_defaults: RefCell::new(None),
            cursor_defaults_revision: Cell::new(0), drag_sources: RefCell::new(Vec::new()),
        })))
    }

    pub fn name(&self) -> &str { &self.0.name }
    pub fn is_closed(&self) -> bool { self.0.closed.get() }
    pub fn native_display(&self) -> Option<GdkNativeDisplay> {
        self.0.native.borrow().as_ref().and_then(WeakGdkNativeDisplay::upgrade)
    }
    pub fn close(&self) {
        self.0.closed.set(true);
        self.0.click_settings.set(None);
        self.0.clicks.borrow_mut().clear();
        self.0.grabs.borrow_mut().clear();
    }
    pub(crate) fn ensure_open(&self) -> Result<(), ToolkitError> {
        if self.is_closed() { Err(err_new(ErrorKind::Unavailable, "gdk desktop: display closed")) } else { Ok(()) }
    }

    pub(crate) fn register_local_drag_source(
        &self, token: OwnerId, window: &crate::gdk_window::GdkWindow, body: &crate::widget_object::OwnedWidget,
        visible: Rc<Cell<bool>>, context: crate::gdk_drag::WeakGdkDragContext,
    ) -> Result<(), ToolkitError> {
        if window.get_display() != *self { return Err(err_new(ErrorKind::InvalidArgument, "gdk drag: display mismatch")); }
        self.0.drag_sources.borrow_mut().push(LocalDragSource {
            token, window: window.downgrade(), body: body.downgrade(), visible, context,
        });
        Ok(())
    }

    pub(crate) fn local_drag_context(&self, source_window: u32) -> Option<crate::gdk_drag::GdkDragContext> {
        self.0.drag_sources.borrow().iter().rev().find_map(|r| {
            let win = r.window.upgrade()?;
            (win.native_window().id() == source_window).then(|| r.context.upgrade()).flatten()
        })
    }

    pub(crate) fn unregister_local_drag_source(&self, token: OwnerId) {
        self.0.drag_sources.borrow_mut().retain(|r| r.token != token);
    }

    pub(crate) fn local_drag_source(&self, window: &crate::gdk_window::GdkWindow, context: &crate::gdk_drag::GdkDragContext) -> Option<crate::widget_object::OwnedWidget> {
        if window.get_display() != *self { return None; }
        let weak = window.downgrade();
        let records = self.0.drag_sources.borrow();
        let src = records.iter().rev().find(|r| r.context.same_context(context))
            .or_else(|| records.iter().rev().find(|r| r.window.shares_state_with(&weak)))?;
        src.visible.get().then(|| src.body.upgrade()).flatten()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GdkScreen { display: GdkDisplay, number: u32, launch_display_name: String }
impl GdkScreen {
    pub fn new(display: &GdkDisplay, number: u32, launch_display_name: &str) -> Result<Self, ToolkitError> {
        display.ensure_open()?;
        Ok(Self { display: display.clone(), number, launch_display_name: desktop_name(launch_display_name)? })
    }
    pub fn display(&self) -> &GdkDisplay { &self.display }
    pub fn number(&self) -> u32 { self.number }
}

#[derive(Clone)]
pub struct GdkLaunchIconObject(Rc<dyn Any>);
impl GdkLaunchIconObject {
    pub(crate) fn type_id(&self) -> TypeId { self.0.as_ref().type_id() }
}
impl PartialEq for GdkLaunchIconObject { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for GdkLaunchIconObject {}
impl fmt::Debug for GdkLaunchIconObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GdkLaunchIconObject").field("type_id", &self.type_id()).finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub(crate) struct GdkAppLaunchContext(Rc<GdkAppLaunchInner>);
#[doc(hidden)]
pub(crate) struct GdkAppLaunchInner { display: GdkDisplay, timestamp: Cell<u32> }
crate::impl_rc_handle!(GdkAppLaunchContext => GdkAppLaunchInner);
impl GdkAppLaunchContext {
    pub(crate) fn for_display(display: &GdkDisplay) -> Result<Self, ToolkitError> {
        display.ensure_open()?;
        Ok(Self(Rc::new(GdkAppLaunchInner { display: display.clone(), timestamp: Cell::new(GDK_CURRENT_TIME) })))
    }
    pub(crate) fn set_timestamp(&self, timestamp: u32) { self.0.timestamp.set(timestamp); }
    pub(crate) fn launch_display_name(&self) -> String { self.0.display.name().to_owned() }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct GdkCursorType(i32);
impl GdkCursorType {
    pub const LEFT_PTR: Self = Self(68);
    pub const BLANK: Self = Self(CURSOR_BLANK);
    pub const PIXMAP: Self = Self(CURSOR_PIXMAP);
    pub fn from_raw(value: i32) -> Result<Self, ToolkitError> {
        if value == CURSOR_BLANK || value == CURSOR_PIXMAP || ((0..=CURSOR_LAST_BUILTIN).contains(&value) && value % 2 == 0) {
            Ok(Self(value))
        } else { Err(err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid cursor type")) }
    }
    pub fn raw(self) -> i32 { self.0 }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GdkCursorSurface {
    width: u32, height: u32, pixels: Rc<[RgbaPixel]>, hotspot: [f64; 2], scale: [f64; 2],
}
impl GdkCursorSurface {
    pub fn new(width: u32, height: u32, pixels: &[RgbaPixel], hotspot: [f64; 2], scale: [f64; 2]) -> Result<Self, ToolkitError> {
        if width == 0 || height == 0 || width > MAX_GDK_CURSOR_EDGE || height > MAX_GDK_CURSOR_EDGE
            || width as usize * height as usize != pixels.len()
            || scale.iter().any(|s| !s.is_finite() || *s <= 0.0)
        {
            return Err(err_invalid_image());
        }
        if hotspot.iter().any(|h| !h.is_finite() || *h < 0.0) || hotspot[0] >= f64::from(width) || hotspot[1] >= f64::from(height) {
            return Err(err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid hotspot"));
        }
        Ok(Self { width, height, pixels: Rc::from(pixels), hotspot, scale })
    }
    pub fn dimensions(&self) -> [u32; 2] { [self.width, self.height] }
    pub fn pixels(&self) -> &[RgbaPixel] { &self.pixels }
    pub fn hotspot(&self) -> [f64; 2] { self.hotspot }
    pub fn scale(&self) -> [f64; 2] { self.scale }
}

#[derive(Clone, Debug)]
pub struct GdkCursorImage { pub surface: Rc<crate::image::ImagePixels>, pub hotspot: [i32; 2] }
impl PartialEq for GdkCursorImage {
    fn eq(&self, other: &Self) -> bool {
        self.hotspot == other.hotspot && self.surface.dimensions() == other.surface.dimensions()
            && self.surface.profile() == other.surface.profile()
            && self.surface.surface().pixels() == other.surface.surface().pixels()
    }
}

#[doc(hidden)]
pub struct CursorInner {
    display: GdkDisplay,
    cursor_type: GdkCursorType,
    name: Option<String>,
    images: RefCell<CursorImageState>,
    native: RefCell<Vec<Rc<GdkNativeCursor>>>,
    native_families: RefCell<Vec<Weak<CursorNativeFamily>>>,
    preparing_native: Cell<bool>,
    density_frames: RefCell<Vec<CursorDensityFrames>>,
}
const MAX_CURSOR_DENSITY_VARIANTS: usize = 8;
struct CursorDensityFrames { content: OwnerId, scale: crate::scaling::ScaleFactor, frames: Rc<[GdkCursorFrame]> }

#[derive(Clone)]
struct CursorRasterSource { bytes: Rc<[u8]>, logical_nominal: crate::scaling::ScaleFactor, resized: bool }

#[derive(Clone)]
struct CursorImageState {
    revision: OwnerId, content: OwnerId, surface: Option<GdkCursorSurface>,
    animation: Option<Rc<[GdkCursorFrame]>>, core_glyph: Option<u16>,
    theme_epoch: Option<OwnerId>, raster_source: Option<CursorRasterSource>,
}
impl CursorImageState {
    fn new(surface: Option<GdkCursorSurface>, animation: Option<Rc<[GdkCursorFrame]>>, core_glyph: Option<u16>, theme_epoch: Option<OwnerId>) -> Self {
        Self { revision: OwnerId::new(), content: OwnerId::new(), surface, animation, core_glyph, theme_epoch, raster_source: None }
    }
}

#[derive(Clone)]
pub struct GdkCursor(Rc<CursorInner>);
crate::impl_rc_handle!(GdkCursor => CursorInner);
pub(crate) type WeakGdkCursor = crate::handle::WeakHandle<GdkCursor>;

pub struct GdkNativeCursor {
    display: GdkDisplay, worker: crate::x11_worker::X11Worker, lease: crate::x11::X11CursorLease,
    source: NativeCursorSource, scale: crate::scaling::ScaleFactor, family: Rc<CursorNativeFamily>,
}
struct CursorNativeFamily {
    owner: Weak<GdkNativeCursor>, group: Cell<OwnerId>, content: Cell<OwnerId>, scale: crate::scaling::ScaleFactor,
}
#[derive(Clone, Debug, Eq, PartialEq)]
enum NativeCursorSource { Raster(crate::x11::X11CursorImage), Glyph(u16) }

impl fmt::Debug for GdkNativeCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GdkNativeCursor").field("lease", &self.lease).field("display", &self.display).finish_non_exhaustive()
    }
}
impl Drop for GdkNativeCursor { fn drop(&mut self) { drop(self.worker.retire_cursor(self.lease)); } }
impl GdkNativeCursor {
    pub fn output_scale(&self) -> crate::scaling::ScaleFactor { self.scale }
    pub(crate) fn lease_for(&self, windows: &crate::gdk_window::GdkWindowDisplay) -> Result<crate::x11::X11CursorLease, ToolkitError> {
        if self.display != windows.display() || !self.worker.shares_connection_with(&windows.worker()) {
            return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: display mismatch"));
        }
        self.display.ensure_open()?;
        if self.worker.is_closed() {
            return Err(cursor_worker(err_new(ErrorKind::Unavailable, "x11 worker: closed")));
        }
        Ok(self.lease)
    }
}

#[derive(Clone)]
struct CursorThemeAsset { surface: GdkCursorSurface, animation: Option<Rc<[GdkCursorFrame]>> }

#[derive(Clone, Debug, PartialEq)]
pub struct GdkCursorFrame {
    pub version: u32, pub surface: GdkCursorSurface, pub pixel_hotspot: [u32; 2],
    pub device_scale: crate::scaling::ScaleFactor, pub delay_ms: u32,
}

#[derive(Clone, Debug)]
pub struct GdkCursorFile {
    pub version: u32, pub nominal_size: u32, pub scale: crate::scaling::ScaleFactor, pub frames: Rc<[GdkCursorFrame]>,
}

impl CursorRasterSource {
    fn capture(display: &GdkNativeDisplay, lookup: &GdkCursorThemeLookup) -> Option<Self> {
        use std::io::Read;
        let GdkCursorThemeSource::File { path, file } = &lookup.source else { return None; };
        let search = display.0.cursor_theme_search.borrow().clone()?.ok()?;
        let mut bytes = Vec::new();
        std::fs::File::open(path).ok()?.take(MAX_GDK_CURSOR_FILE_BYTES as u64 + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() > MAX_GDK_CURSOR_FILE_BYTES { return None; }
        let mut decoded = GdkCursorFile::decode_physical(&bytes, file.nominal_size, file.scale).ok()?;
        if search.resized { decoded = decoded.resized_physical(file.nominal_size).ok()?; }
        if decoded.frames != file.frames { return None; }
        let logical_nominal = crate::scaling::ScaleFactor::new(
            file.nominal_size.checked_mul(file.scale.denominator())?, file.scale.numerator(),
        ).ok()?;
        Some(Self { bytes: bytes.into(), logical_nominal, resized: search.resized })
    }

    fn frames(&self, scale: crate::scaling::ScaleFactor) -> Option<Rc<[GdkCursorFrame]>> {
        let num = u64::from(self.logical_nominal.numerator()) * u64::from(scale.numerator());
        let den = u64::from(self.logical_nominal.denominator()) * u64::from(scale.denominator());
        let rem = num % den;
        let requested = u32::try_from(num / den + u64::from(rem >= den - rem)).ok()?.max(1);
        let mut decoded = GdkCursorFile::decode_physical(&self.bytes, requested, scale).ok()?;
        if self.resized { decoded = decoded.resized_physical(requested).ok()?; }
        let density = crate::scaling::ScaleFactor::new(
            decoded.nominal_size.checked_mul(self.logical_nominal.denominator())?, self.logical_nominal.numerator(),
        ).ok()?;
        let factor = scale_ratio(density);
        Some(decoded.frames.iter().cloned().map(|mut f| {
            f.device_scale = density;
            f.surface.scale = [factor; 2];
            f.surface.hotspot = f.pixel_hotspot.map(|v| f64::from(v) / factor);
            f
        }).collect::<Vec<_>>().into())
    }
}

fn scale_ratio(scale: crate::scaling::ScaleFactor) -> f64 {
    f64::from(scale.numerator()) / f64::from(scale.denominator())
}

fn cursor_frame(width: u32, height: u32, pixels: Vec<RgbaPixel>, hotspot: [u32; 2], scale: crate::scaling::ScaleFactor, delay_ms: u32, version: u32) -> GdkCursorFrame {
    let factor = scale_ratio(scale);
    GdkCursorFrame {
        version,
        surface: GdkCursorSurface {
            width, height, pixels: Rc::from(pixels),
            hotspot: hotspot.map(|v| f64::from(v) / factor), scale: [factor; 2],
        },
        pixel_hotspot: hotspot, device_scale: scale, delay_ms,
    }
}

impl GdkCursorFile {
    fn decode_physical(bytes: &[u8], requested: u32, scale: crate::scaling::ScaleFactor) -> Result<Self, ToolkitError> {
        let cap_err = || err_new(ErrorKind::Overflow, "gdk cursor decode: capacity");
        let trunc_err = |o: usize| err_msg(ErrorKind::InvalidArgument, format!("gdk cursor decode: truncated (offset={o})"));
        let hdr_err = || err_new(ErrorKind::InvalidArgument, "gdk cursor decode: invalid header");
        if bytes.len() > MAX_GDK_CURSOR_FILE_BYTES { return Err(cap_err()); }
        let word = |offset: usize| -> Result<u32, ToolkitError> {
            let end = offset.checked_add(XCURSOR_WORD_BYTES).ok_or_else(cap_err)?;
            Ok(u32::from_le_bytes(bytes.get(offset..end).ok_or_else(|| trunc_err(offset))?.try_into().expect("cursor CARD32 width")))
        };
        if word(0)? != XCURSOR_FILE_MAGIC { return Err(hdr_err()); }
        let (header, version, count) = (word(4)? as usize, word(8)?, word(12)? as usize);
        if header < XCURSOR_HEADER_LENGTH { return Err(hdr_err()); }
        if count > MAX_GDK_CURSOR_FILE_TOC { return Err(cap_err()); }
        let table_end = count.checked_mul(3 * XCURSOR_WORD_BYTES).and_then(|l| header.checked_add(l)).ok_or_else(cap_err)?;
        if table_end > bytes.len() { return Err(trunc_err(header)); }
        let entry = |i: usize| header + i * 3 * XCURSOR_WORD_BYTES;
        let mut best: Option<u32> = None;
        for i in 0..count {
            if word(entry(i))? != XCURSOR_IMAGE_TYPE { continue; }
            let size = word(entry(i) + 4)?;
            if size != 0 && best.is_none_or(|b| size.abs_diff(requested) < b.abs_diff(requested)) { best = Some(size); }
        }
        let nominal_size = best.ok_or_else(|| err_new(ErrorKind::NotFound, "gdk cursor decode: no image"))?;
        let mut frames = Vec::new();
        let mut total_pixels = 0usize;
        for i in 0..count {
            let e = entry(i);
            if word(e)? != XCURSOR_IMAGE_TYPE || word(e + 4)? != nominal_size { continue; }
            let offset = word(e + 8)? as usize;
            let iw = |idx: usize| word(offset.checked_add(idx * XCURSOR_WORD_BYTES).ok_or_else(cap_err)?);
            let chunk_err = || err_msg(ErrorKind::InvalidArgument, format!("gdk cursor decode: invalid chunk (offset={offset})"));
            let image_header = iw(0)? as usize;
            if image_header < XCURSOR_IMAGE_HEADER_LENGTH || iw(1)? != XCURSOR_IMAGE_TYPE || iw(2)? != nominal_size {
                return Err(chunk_err());
            }
            let image_version = iw(3)?.min(XCURSOR_IMAGE_VERSION);
            let (width, height, hotspot, delay_ms) = (iw(4)?, iw(5)?, [iw(6)?, iw(7)?], iw(8)?);
            if width == 0 || height == 0 || width > MAX_GDK_CURSOR_EDGE || height > MAX_GDK_CURSOR_EDGE
                || hotspot[0] >= width || hotspot[1] >= height
            {
                return Err(chunk_err());
            }
            let pixels = width as usize * height as usize;
            total_pixels += pixels;
            if total_pixels > MAX_GDK_CURSOR_FILE_PIXELS { return Err(cap_err()); }
            let start = offset.checked_add(image_header).ok_or_else(cap_err)?;
            let image = start.checked_add(pixels * XCURSOR_WORD_BYTES).and_then(|end| bytes.get(start..end)).ok_or_else(|| trunc_err(start))?;
            let decoded = image.chunks_exact(4).map(|enc| {
                let v = u32::from_le_bytes(enc.try_into().expect("cursor pixel CARD32"));
                let a = (v >> 24) & 0xff;
                let unp = |sh: u32| if a == 0 { 0 } else { (((v >> sh) & 0xff) * 255 + a / 2) / a }.min(255) as u8;
                RgbaPixel { red: unp(16), green: unp(8), blue: unp(0), alpha: a as u8 }
            }).collect();
            frames.push(cursor_frame(width, height, decoded, hotspot, scale, delay_ms, image_version));
        }
        Ok(Self { version, nominal_size, scale, frames: Rc::from(frames) })
    }

    fn read_file_bytes(file: std::fs::File) -> Result<Vec<u8>, ToolkitError> {
        use std::io::Read;
        let io_err = |e| err_msg(ErrorKind::Io, format!("gdk cursor decode: io: {e:?}"));
        let cap_err = || err_new(ErrorKind::Overflow, "gdk cursor decode: capacity");
        let meta = file.metadata().map_err(io_err)?;
        if !meta.is_file() || meta.len() > MAX_GDK_CURSOR_FILE_BYTES as u64 { return Err(cap_err()); }
        let mut bytes = Vec::new();
        file.take(MAX_GDK_CURSOR_FILE_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(io_err)?;
        if bytes.len() > MAX_GDK_CURSOR_FILE_BYTES { return Err(cap_err()); }
        Ok(bytes)
    }

    pub fn resized_physical(&self, size: u32) -> Result<Self, ToolkitError> {
        let cap_err = || err_new(ErrorKind::Overflow, "gdk cursor decode: capacity");
        if size == self.nominal_size { return Ok(self.clone()); }
        if self.nominal_size == 0 || self.frames.is_empty() { return Err(cap_err()); }
        let ratio = f64::from(size) / f64::from(self.nominal_size);
        let mut frames = Vec::with_capacity(self.frames.len());
        let mut total = 0usize;
        for frame in self.frames.iter() {
            let ext = frame.surface.dimensions().map(|v| (f64::from(v) * ratio).trunc());
            if ext.iter().any(|v| !v.is_finite() || *v < 1.0 || *v > f64::from(MAX_GDK_CURSOR_EDGE)) { return Err(cap_err()); }
            let [width, height] = ext.map(|v| v as u32);
            let hotspot = frame.pixel_hotspot.map(|v| (f64::from(v) * ratio) as u32);
            if hotspot[0] >= width || hotspot[1] >= height {
                return Err(err_msg(ErrorKind::Native, format!("gdk cursor decode: surface: {:?}", err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid hotspot"))));
            }
            total += width as usize * height as usize;
            if total > MAX_GDK_CURSOR_FILE_PIXELS { return Err(cap_err()); }
            let src = &frame.surface;
            let mut pixels = Vec::with_capacity(width as usize * height as usize);
            for y in 0..height {
                let sy = (f64::from(y) / ratio) as u32;
                for x in 0..width {
                    let sx = (f64::from(x) / ratio) as u32;
                    if sx >= src.width || sy >= src.height { return Err(cap_err()); }
                    pixels.push(src.pixels[sy as usize * src.width as usize + sx as usize]);
                }
            }
            frames.push(cursor_frame(width, height, pixels, hotspot, self.scale, frame.delay_ms, XCURSOR_IMAGE_VERSION));
        }
        Ok(Self { version: self.version, nominal_size: size, scale: self.scale, frames: Rc::from(frames) })
    }
}

#[derive(Debug)]
pub enum GdkCursorThemeSource { File { path: std::path::PathBuf, file: GdkCursorFile }, FontGlyph(u16), Missing }

#[derive(Debug)]
pub struct GdkCursorThemeLookup { pub source: GdkCursorThemeSource, pub failure: Option<ToolkitError> }

#[derive(Clone, Debug)]
pub struct GdkCursorThemeSearch {
    roots: Rc<[std::path::PathBuf]>, theme: Option<std::ffi::OsString>, resized: bool,
}

enum CursorThemeScan { File(std::path::PathBuf, std::fs::File), Core, Missing }

fn cursor_theme_os_string(bytes: Vec<u8>) -> Result<std::ffi::OsString, ToolkitError> {
    #[cfg(unix)] { use std::os::unix::ffi::OsStringExt; Ok(std::ffi::OsString::from_vec(bytes)) }
    #[cfg(not(unix))] {
        String::from_utf8(bytes).map(std::ffi::OsString::from)
            .map_err(|_| err_new(ErrorKind::Unsupported, "gdk cursor theme: unsupported encoding"))
    }
}

fn cursor_theme_append_path(path: &mut std::ffi::OsString, part: &std::ffi::OsStr) -> Result<(), ToolkitError> {
    let bytes = part.as_encoded_bytes();
    let start = bytes.iter().position(|b| *b != b'/').unwrap_or(bytes.len());
    if path.as_encoded_bytes().last() != Some(&b'/') { path.push("/"); }
    path.push(cursor_theme_os_string(bytes[start..].to_vec())?);
    Ok(())
}

fn cursor_theme_name_valid(bytes: &[u8]) -> bool { !bytes.contains(&0) }
fn err_theme_name() -> ToolkitError { err_new(ErrorKind::InvalidText, "gdk cursor theme: invalid name") }

impl GdkCursorThemeSearch {
    pub fn new(paths: &[std::path::PathBuf], theme: Option<&str>, home: Option<&std::ffi::OsStr>) -> Result<Self, ToolkitError> {
        if !theme.is_none_or(|t| cursor_theme_name_valid(t.as_bytes())) || !home.is_none_or(|h| cursor_theme_name_valid(h.as_encoded_bytes())) {
            return Err(err_theme_name());
        }
        let mut roots = Vec::with_capacity(paths.len());
        for path in paths {
            let bytes = path.as_os_str().as_encoded_bytes();
            if !cursor_theme_name_valid(bytes) { return Err(err_theme_name()); }
            let mut root = std::ffi::OsString::new();
            if bytes.first() == Some(&b'~') {
                let Some(home) = home else { continue; };
                cursor_theme_append_path(&mut root, home)?;
                cursor_theme_append_path(&mut root, &cursor_theme_os_string(bytes[1..].to_vec())?)?;
            } else {
                cursor_theme_append_path(&mut root, path.as_os_str())?;
            }
            roots.push(std::path::PathBuf::from(root));
        }
        Ok(Self { roots: Rc::from(roots), theme: theme.map(std::ffi::OsString::from), resized: false })
    }

    pub fn from_environment() -> Result<Self, ToolkitError> { Self::from_environment_with_resources(None, None) }

    pub(crate) fn with_theme(&self, theme: &str) -> Result<Self, ToolkitError> {
        if !cursor_theme_name_valid(theme.as_bytes()) { return Err(err_theme_name()); }
        Ok(Self { theme: Some(std::ffi::OsString::from(theme)), ..self.clone() })
    }

    fn from_environment_with_resources(theme_fallback: Option<&[u8]>, resized_fallback: Option<&[u8]>) -> Result<Self, ToolkitError> {
        let path = std::env::var_os(CURSOR_THEME_PATH_ENVIRONMENT).unwrap_or_else(|| CURSOR_DEFAULT_THEME_PATH.into());
        let paths: Vec<_> = std::env::split_paths(&path).collect();
        let theme = match std::env::var_os(CURSOR_THEME_ENVIRONMENT) {
            Some(t) => Some(t),
            None => theme_fallback.map(|b| cursor_theme_os_string(until_nul(b).to_vec())).transpose()?,
        };
        if !theme.as_ref().is_none_or(|t| cursor_theme_name_valid(t.as_encoded_bytes())) { return Err(err_theme_name()); }
        let home = std::env::var_os(CURSOR_THEME_HOME_ENVIRONMENT);
        let mut search = Self::new(&paths, None, home.as_deref())?;
        search.theme = theme;
        let resized = std::env::var_os(CURSOR_RESIZED_ENVIRONMENT);
        search.resized = resized.as_ref().map(|v| v.as_encoded_bytes()).or(resized_fallback)
            .and_then(cursor_policy_boolean).unwrap_or(false);
        Ok(search)
    }

    pub fn lookup_physical(&self, name: &str, size: u32, scale: crate::scaling::ScaleFactor) -> Result<GdkCursorThemeLookup, ToolkitError> {
        if name.is_empty() || name.contains('\0') { return Err(err_theme_name()); }
        let glyph = CURSOR_BUILTIN_NAMES.iter().position(|s| *s == name).map(|i| (i * 2) as u16);
        let mut steps = 0;
        let found = match self.theme.as_deref() {
            Some(t) => self.scan(t, name, 1, &mut steps),
            None => Ok(CursorThemeScan::Missing),
        }.and_then(|f| match f {
            CursorThemeScan::Missing => self.scan(std::ffi::OsStr::new("default"), name, 1, &mut steps),
            other => Ok(other),
        });
        let (mut failure, mut source) = (None, GdkCursorThemeSource::Missing);
        match found {
            Ok(CursorThemeScan::File(path, file)) => {
                let decoded = GdkCursorFile::read_file_bytes(file)
                    .and_then(|b| GdkCursorFile::decode_physical(&b, size, scale))
                    .and_then(|f| if self.resized { f.resized_physical(size) } else { Ok(f) });
                match decoded {
                    Ok(file) => source = GdkCursorThemeSource::File { path, file },
                    Err(src) => failure = Some(err_msg(ErrorKind::Render, format!("gdk cursor theme: decode (path={path:?}, source={src:?})"))),
                }
            }
            Ok(CursorThemeScan::Core | CursorThemeScan::Missing) => (),
            Err(error) => failure = Some(error),
        }
        if let (GdkCursorThemeSource::Missing, Some(glyph)) = (&source, glyph) {
            source = GdkCursorThemeSource::FontGlyph(glyph);
        }
        Ok(GdkCursorThemeLookup { source, failure })
    }

    fn scan(&self, theme: &std::ffi::OsStr, name: &str, depth: usize, steps: &mut usize) -> Result<CursorThemeScan, ToolkitError> {
        if theme == "core" && CURSOR_BUILTIN_NAMES.contains(&name) { return Ok(CursorThemeScan::Core); }
        let bytes = theme.as_encoded_bytes();
        let current = cursor_theme_os_string(bytes[..until(bytes, b':')].to_vec())?;
        let mut inherited = None;
        for root in self.roots.iter() {
            *steps += 1;
            if *steps > MAX_GDK_CURSOR_THEME_LOOKUPS { return Err(err_new(ErrorKind::Overflow, "gdk cursor theme: capacity")); }
            let mut dir = root.as_os_str().to_os_string();
            cursor_theme_append_path(&mut dir, &current)?;
            let mut path = dir.clone();
            cursor_theme_append_path(&mut path, std::ffi::OsStr::new("cursors"))?;
            cursor_theme_append_path(&mut path, std::ffi::OsStr::new(name))?;
            let path = std::path::PathBuf::from(path);
            if let Ok(file) = std::fs::File::open(&path) { return Ok(CursorThemeScan::File(path, file)); }
            if inherited.is_none() && depth < MAX_GDK_CURSOR_THEME_DEPTH {
                cursor_theme_append_path(&mut dir, std::ffi::OsStr::new("index.theme"))?;
                inherited = cursor_theme_inherits(std::path::Path::new(&dir))?;
            }
        }
        for next in inherited.unwrap_or_default() {
            if next == theme { continue; }
            match self.scan(&next, name, depth + 1, steps)? {
                CursorThemeScan::Missing => {}
                found => return Ok(found),
            }
        }
        Ok(CursorThemeScan::Missing)
    }
}

fn until(bytes: &[u8], separator: u8) -> usize { bytes.iter().position(|b| *b == separator).unwrap_or(bytes.len()) }
fn until_nul(bytes: &[u8]) -> &[u8] { &bytes[..until(bytes, 0)] }

fn cursor_theme_inherits(path: &std::path::Path) -> Result<Option<Vec<std::ffi::OsString>>, ToolkitError> {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else { return Ok(None); };
    let mut bytes = Vec::new();
    if file.take(MAX_GDK_CURSOR_THEME_INDEX_BYTES as u64 + 1).read_to_end(&mut bytes).is_err() { return Ok(None); }
    if bytes.len() > MAX_GDK_CURSOR_THEME_INDEX_BYTES { return Err(err_new(ErrorKind::Overflow, "gdk cursor theme: capacity")); }
    for line in bytes.split(|b| *b == b'\n').flat_map(|l| l.chunks(CURSOR_THEME_INDEX_LINE_BYTES)) {
        let Some(val) = until_nul(line).strip_prefix(b"Inherits") else { continue; };
        let start = val.iter().position(|b| *b != b' ').unwrap_or(val.len());
        let Some(val) = val[start..].strip_prefix(b"=") else { continue; };
        return val.split(|b| matches!(*b, b' ' | b'\t' | b'\n' | b';' | b',' | b':'))
            .filter(|t| !t.is_empty()).map(|t| cursor_theme_os_string(t.to_vec())).collect::<Result<Vec<_>, _>>().map(Some);
    }
    Ok(None)
}

#[derive(Default)]
pub struct GdkCursorTheme;

fn cursor_lookup_asset(lookup: &GdkCursorThemeLookup) -> Option<CursorThemeAsset> {
    let GdkCursorThemeSource::File { file, .. } = &lookup.source else { return None; };
    let first = file.frames.first()?;
    Some(CursorThemeAsset { surface: first.surface.clone(), animation: Some(file.frames.clone()) })
}

struct ResetOnDrop<'a>(&'a Cell<bool>);
impl Drop for ResetOnDrop<'_> { fn drop(&mut self) { self.0.set(false); } }

fn window_error(error: ToolkitError) -> ToolkitError {
    err_msg(ErrorKind::Render, format!("gdk cursor native: image: {:?}", Box::new(error)))
}

impl GdkCursor {
    pub async fn prepare_native_at_scale(
        &self, windows: &crate::gdk_window::GdkWindowDisplay, scale: crate::scaling::ScaleFactor,
    ) -> Result<Rc<GdkNativeCursor>, ToolkitError> {
        use crate::x11_worker::{X11Operation, X11OperationResult};
        if self.0.preparing_native.replace(true) {
            return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: reentered"));
        }
        struct Preparing<'a> { active: &'a Cell<bool>, display: Option<WeakGdkNativeDisplay> }
        impl Drop for Preparing<'_> {
            fn drop(&mut self) {
                self.active.set(false);
                if let Some(d) = self.display.as_ref().and_then(WeakGdkNativeDisplay::upgrade) {
                    if d.0.cursor_refresh_pending.get() && !d.0.cursor_refreshing.get() { d.refresh_cursor_theme(); }
                }
            }
        }
        let _scope = Preparing { active: &self.0.preparing_native, display: self.get_display().native_display().map(|d| d.downgrade()) };
        if *self.get_display() != windows.display() {
            return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: display mismatch"));
        }
        self.get_display().ensure_open()?;
        let worker = windows.worker();
        let images = self.0.images.borrow().clone();
        let check_current = || if self.source_is_current(windows, &images) { Ok(()) } else {
            Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: source changed"))
        };
        check_current()?;
        if let Some(failure) = windows.native_desktop().and_then(|d| d.0.cursor_policy_failure.borrow().clone()) {
            return Err(err_msg(ErrorKind::InvalidArgument, format!("gdk cursor native: policy: {failure:?}")));
        }
        let source = match images.core_glyph {
            Some(glyph) => NativeCursorSource::Glyph(glyph),
            None => NativeCursorSource::Raster(self.native_first_frame_at_scale(scale).map_err(window_error)?),
        };
        self.get_display().ensure_open()?;
        check_current()?;
        if let Some(cached) = self.0.native.borrow().iter().find(|c| {
            c.scale == scale && c.source == source && c.worker.shares_connection_with(&worker) && c.family.content.get() == images.content
        }).cloned() {
            cached.lease_for(windows)?;
            return Ok(cached);
        }
        let density_frames = self.native_density_frames(scale);
        let operation = match (&density_frames, &source) {
            (Some(anim), _) if anim.len() > 1 => X11Operation::CreateAnimatedCursor(
                anim.iter().map(|f| Ok(crate::x11::X11CursorAnimationFrame {
                    image: Self::native_frame_image(f, scale).map_err(window_error)?, delay_ms: f.delay_ms,
                })).collect::<Result<Vec<_>, ToolkitError>>()?,
            ),
            (_, NativeCursorSource::Raster(img)) => X11Operation::CreateCursor(img.clone()),
            (_, NativeCursorSource::Glyph(g)) => X11Operation::CreateGlyphCursor(*g),
        };
        let result = worker.submit(operation).map_err(|r| cursor_worker(r.error))?.await.map_err(cursor_worker)?;
        let X11OperationResult::CursorCreated(lease) = result else {
            return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: wrong reply"));
        };
        let native = Rc::new_cyclic(|owner| GdkNativeCursor {
            display: self.get_display().clone(), worker, lease, source, scale,
            family: Rc::new(CursorNativeFamily {
                owner: owner.clone(), group: Cell::new(OwnerId::new()), content: Cell::new(images.content), scale,
            }),
        });
        check_current()?;
        native.lease_for(windows)?;
        self.register_native_family(&native);
        let retired = {
            let mut prepared = self.0.native.borrow_mut();
            let old = prepared.iter().position(|o| o.scale == scale).map(|i| prepared.remove(i));
            prepared.push(native.clone());
            old
        };
        drop(retired);
        Ok(native)
    }

    fn source_is_current(&self, windows: &crate::gdk_window::GdkWindowDisplay, images: &CursorImageState) -> bool {
        self.0.images.borrow().revision == images.revision
            && images.theme_epoch.is_none_or(|e| windows.native_desktop().is_some_and(|d| d.0.cursor_theme_epoch.get() == e))
    }

    fn register_native_family(&self, native: &Rc<GdkNativeCursor>) {
        let mut families = self.0.native_families.borrow_mut();
        families.retain(|f| f.strong_count() != 0);
        let weak = Rc::downgrade(&native.family);
        if !families.iter().any(|f| Weak::ptr_eq(f, &weak)) { families.push(weak); }
    }

    fn live_families(&self) -> Vec<Rc<CursorNativeFamily>> {
        self.0.native_families.borrow().iter().filter_map(Weak::upgrade).collect()
    }

    fn live_native_instances(&self) -> Vec<Rc<GdkNativeCursor>> {
        self.live_families().iter().filter_map(|f| f.owner.upgrade()).collect()
    }

    fn relabel_native_group(&self, previous: OwnerId, group: OwnerId, content: OwnerId) {
        for f in self.live_families() {
            if f.group.get() == previous { f.group.set(group); f.content.set(content); }
        }
    }

    fn themed(display: &GdkDisplay, cursor_type: GdkCursorType, name: Option<String>, images: CursorImageState) -> Self {
        Self(Rc::new(CursorInner {
            display: display.clone(), cursor_type, name, images: RefCell::new(images),
            native: RefCell::new(Vec::new()), native_families: RefCell::new(Vec::new()),
            preparing_native: Cell::new(false), density_frames: RefCell::new(Vec::new()),
        }))
    }

    fn resolve_theme_images(
        display: &GdkNativeDisplay, cursor_type: GdkCursorType, name: Option<&str>, construct: bool,
    ) -> Result<CursorImageState, ToolkitError> {
        display.identity().ensure_open()?;
        if cursor_type == GdkCursorType::BLANK { return Ok(CursorImageState::new(None, None, None, None)); }
        let mut candidates = [None; 3];
        if cursor_type == GdkCursorType::PIXMAP {
            let name = name.ok_or_else(|| err_new(ErrorKind::Unsupported, "gdk desktop: unsupported cursor"))?;
            let fb = CURSOR_CSS_FALLBACKS.iter().find(|(css, _)| construct && *css == name).map(|(_, f)| *f);
            candidates = [Some(name), fb, fb.map(|_| "left_ptr")];
        } else {
            let glyph = u16::try_from(cursor_type.raw()).ok()
                .filter(|g| *g <= crate::x11::MAX_X11_CURSOR_GLYPH && g % 2 == 0)
                .ok_or_else(|| err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid cursor type"))?;
            candidates[0] = Some(CURSOR_BUILTIN_NAMES[usize::from(glyph) / 2]);
        }
        let mut failure = None;
        for candidate in candidates.into_iter().flatten() {
            let lookup = display.cursor_theme_lookup(candidate)
                .map_err(|e| err_msg(ErrorKind::Style, format!("gdk cursor native: theme: {e:?}")))?;
            let asset = cursor_lookup_asset(&lookup);
            let glyph = match lookup.source { GdkCursorThemeSource::FontGlyph(g) => Some(g), _ => None };
            if asset.is_some() || glyph.is_some() {
                let mut images = display.themed_images(asset, glyph);
                images.raster_source = CursorRasterSource::capture(display, &lookup);
                return Ok(images);
            }
            if failure.is_none() { failure = lookup.failure; }
        }
        Err(match failure {
            Some(f) => err_msg(ErrorKind::Style, format!("gdk cursor native: theme: {:?}", Rc::new(f))),
            None => err_new(ErrorKind::Unsupported, "gdk desktop: unsupported cursor"),
        })
    }

    fn finish_native_constructor(cursor: Self) -> Result<Self, ToolkitError> {
        let display = cursor.get_display().native_display()
            .ok_or_else(|| err_new(ErrorKind::InvalidArgument, "gdk cursor native: display unbound"))?;
        let windows = crate::gdk_window::GdkWindowDisplay::from_native(&display).map_err(window_error)?;
        let scale = display.cursor_output_scale();
        let native = display.worker().wait_native(cursor.prepare_native_at_scale(&windows, scale)).map_err(cursor_worker)??;
        display.identity().ensure_open()?;
        if display.is_closed() || display.cursor_output_scale() != scale || !cursor.theme_current(&display) {
            return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: source changed"));
        }
        display.remember_cursor(&cursor)?;
        native.lease_for(&windows)?;
        Ok(cursor)
    }

    fn theme_current(&self, display: &GdkNativeDisplay) -> bool {
        self.0.images.borrow().theme_epoch.is_none_or(|e| display.0.cursor_theme_epoch.get() == e)
    }

    pub fn new(default_display: &GdkDisplay, cursor_type: GdkCursorType, theme: &GdkCursorTheme) -> Result<Self, ToolkitError> {
        Self::new_for_display(default_display, cursor_type, theme)
    }

    pub fn new_for_display(display: &GdkDisplay, cursor_type: GdkCursorType, _theme: &GdkCursorTheme) -> Result<Self, ToolkitError> {
        Self::new_themed(display, cursor_type, None)
    }

    pub fn new_from_name(display: &GdkDisplay, name: &str, theme: &GdkCursorTheme) -> Result<Self, ToolkitError> {
        display.ensure_open()?;
        let name = desktop_name(name)?;
        if name == "none" { return Self::new_for_display(display, GdkCursorType::BLANK, theme); }
        Self::new_themed(display, GdkCursorType::PIXMAP, Some(name))
    }

    fn new_themed(display: &GdkDisplay, cursor_type: GdkCursorType, name: Option<String>) -> Result<Self, ToolkitError> {
        display.ensure_open()?;
        let native = display.native_display()
            .ok_or_else(|| err_new(ErrorKind::InvalidArgument, "gdk cursor native: display unbound"))?;
        if let Some(cursor) = native.cached_cursor(cursor_type, name.as_deref())? { return Ok(cursor); }
        let images = Self::resolve_theme_images(&native, cursor_type, name.as_deref(), true)?;
        Self::finish_native_constructor(Self::themed(display, cursor_type, name, images))
    }

    pub fn new_from_surface(display: &GdkDisplay, surface: GdkCursorSurface) -> Result<Self, ToolkitError> {
        display.ensure_open()?;
        Self::finish_native_constructor(Self::themed(display, GdkCursorType::PIXMAP, None, CursorImageState::new(Some(surface), None, None, None)))
    }

    pub fn new_from_pixels(display: &GdkDisplay, width: u32, height: u32, pixels: &[RgbaPixel], mut hotspot: [i32; 2], options: [Option<&str>; 2]) -> Result<Self, ToolkitError> {
        for i in 0..2 {
            if hotspot[i] == -1 {
                let text = options[i].ok_or_else(|| err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid hotspot"))?;
                hotspot[i] = cursor_hotspot_option(text)?;
            }
        }
        Self::new_from_surface(display, GdkCursorSurface::new(width, height, pixels, hotspot.map(f64::from), [1.0, 1.0])?)
    }

    pub(crate) fn native_first_frame_at_scale(&self, scale: crate::scaling::ScaleFactor) -> Result<crate::x11::X11CursorImage, ToolkitError> {
        match self.native_density_frames(scale).as_ref().and_then(|f| f.first()) {
            Some(frame) => Self::native_frame_image(frame, scale),
            None => self.native_image_at_scale(scale),
        }
    }

    pub(crate) fn native_image_at_scale(&self, scale: crate::scaling::ScaleFactor) -> Result<crate::x11::X11CursorImage, ToolkitError> {
        if let Some(frames) = self.native_density_frames(scale) {
            if frames.len() > 1 { return Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::Unsupported, "gdk window: unsupported cursor")); }
            if let Some(frame) = frames.first() { return Self::native_frame_image(frame, scale); }
        }
        match self.get_surface().map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: display: {e:?}")))? {
            Some(surface) => Self::native_surface_image(&surface, scale),
            None if self.get_cursor_type() == GdkCursorType::BLANK =>
                crate::x11::X11CursorImage::new(1, 1, [0, 0], &[RgbaPixel::TRANSPARENT]).map_err(win_native),
            None => Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::Unsupported, "gdk window: unsupported cursor")),
        }
    }

    fn native_density_frames(&self, scale: crate::scaling::ScaleFactor) -> Option<Rc<[GdkCursorFrame]>> {
        let images = self.0.images.borrow().clone();
        let Some(source) = images.raster_source else { return images.animation; };
        if let Some(c) = self.0.density_frames.borrow().iter().find(|c| c.content == images.content && c.scale == scale) {
            return Some(c.frames.clone());
        }
        let frames = source.frames(scale).or(images.animation)?;
        let mut cache = self.0.density_frames.borrow_mut();
        cache.retain(|c| c.content == images.content);
        if cache.len() >= MAX_CURSOR_DENSITY_VARIANTS { cache.remove(0); }
        cache.push(CursorDensityFrames { content: images.content, scale, frames: frames.clone() });
        Some(frames)
    }

    fn native_surface_image(surface: &GdkCursorSurface, scale: crate::scaling::ScaleFactor) -> Result<crate::x11::X11CursorImage, ToolkitError> {
        if surface.scale() == [1.0, 1.0] && scale == crate::scaling::ScaleFactor::default() {
            return Self::direct_image(surface, surface.hotspot().map(|v| v as u32));
        }
        let logical = [f64::from(surface.width) / surface.scale[0], f64::from(surface.height) / surface.scale[1]].map(f64::ceil);
        if logical.iter().any(|v| !v.is_finite() || *v < 1.0 || *v > f64::from(i32::MAX)) { return Err(win_coord()); }
        let snap = |v: f64, min: i64| -> Result<u32, ToolkitError> {
            let s = scale.snap_edge(v as i64).map_err(|_| win_coord())?;
            u32::try_from(s.max(min)).map_err(|_| win_coord())
        };
        Self::raster_cursor_surface(surface, scale, [snap(logical[0], 1)?, snap(logical[1], 1)?], [snap(surface.hotspot[0], 0)?, snap(surface.hotspot[1], 0)?])
    }

    fn direct_image(surface: &GdkCursorSurface, hotspot: [u32; 2]) -> Result<crate::x11::X11CursorImage, ToolkitError> {
        let [w, h] = surface.dimensions();
        crate::x11::X11CursorImage::new(
            u16::try_from(w).map_err(|_| win_coord())?, u16::try_from(h).map_err(|_| win_coord())?,
            hotspot.map(|v| v as u16), surface.pixels(),
        ).map_err(win_native)
    }

    fn native_frame_image(frame: &GdkCursorFrame, scale: crate::scaling::ScaleFactor) -> Result<crate::x11::X11CursorImage, ToolkitError> {
        if frame.device_scale == scale { return Self::direct_image(&frame.surface, frame.pixel_hotspot); }
        let rescale = |v: u32| -> Result<u32, ToolkitError> {
            let prod = u128::from(v) * u128::from(frame.device_scale.denominator()) * u128::from(scale.numerator());
            let div = u128::from(frame.device_scale.numerator()) * u128::from(scale.denominator());
            let rem = prod % div;
            u32::try_from(prod / div + u128::from(rem >= div - rem)).map_err(|_| win_coord())
        };
        Self::raster_cursor_surface(
            &frame.surface, scale,
            [rescale(frame.surface.width)?.max(1), rescale(frame.surface.height)?.max(1)],
            [rescale(frame.pixel_hotspot[0])?, rescale(frame.pixel_hotspot[1])?],
        )
    }

    fn raster_cursor_surface(surface: &GdkCursorSurface, scale: crate::scaling::ScaleFactor, extent: [u32; 2], hotspot: [u32; 2]) -> Result<crate::x11::X11CursorImage, ToolkitError> {
        if extent.iter().any(|v| *v == 0 || *v > MAX_GDK_CURSOR_EDGE) { return Err(win_coord()); }
        if hotspot[0] >= extent[0] || hotspot[1] >= extent[1] {
            return Err(ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument,
                format!("gdk window: display: {:?}", err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid hotspot"))));
        }
        let pixels = (|| -> Result<_, ToolkitError> {
            use crate::gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterSurface};
            let dims = crate::geometry::PixelDimensions::new(surface.width, surface.height)?;
            let src = GdkRasterSurface::new(
                crate::surface::CpuSurface::from_pixels(dims, surface.pixels().to_vec())?,
                crate::scaling::ScaleFactor::default(), [0.0; 2], crate::color::RgbProfile::Srgb,
            )?;
            let target = GdkRasterSurface::allocate(
                crate::geometry::PixelDimensions::new(extent[0], extent[1])?, scale,
                crate::color::RgbProfile::Srgb, GdkRasterContent::ColorAlpha,
            )?;
            let ctx = GdkRasterContext::new(&target)?;
            ctx.set_transform(crate::vector_transform::VectorTransform::scaling(1.0 / surface.scale[0], 1.0 / surface.scale[1])?)?;
            ctx.set_source_surface(&src, 0.0, 0.0)?;
            ctx.paint()?;
            target.snapshot()
        })().map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: cursor raster: {:?}", Box::new(e))))?;
        crate::x11::X11CursorImage::new(extent[0] as u16, extent[1] as u16, hotspot.map(|v| v as u16), pixels.surface().pixels()).map_err(win_native)
    }

    pub(crate) fn get_cursor_type(&self) -> GdkCursorType { self.0.cursor_type }
    pub fn get_display(&self) -> &GdkDisplay { &self.0.display }
    pub(crate) fn stored_surface(&self) -> Option<GdkCursorSurface> { self.0.images.borrow().surface.clone() }
    pub fn get_surface(&self) -> Result<Option<GdkCursorSurface>, ToolkitError> { Ok(self.stored_surface()) }

    pub fn get_image(&self) -> Result<Option<GdkCursorImage>, ToolkitError> {
        let Some(surface) = self.get_surface()? else { return Ok(None); };
        let dims = if surface.scale[0] != 1.0 {
            let scaled = [f64::from(surface.width) / surface.scale[0], f64::from(surface.height) / surface.scale[1]];
            if scaled.iter().any(|v| !v.is_finite() || *v < 1.0 || v.trunc() > f64::from(MAX_GDK_CURSOR_EDGE)) {
                return Err(err_invalid_image());
            }
            scaled.map(|v| v as u32)
        } else { surface.dimensions() };
        let pixels = cursor_hyper_scale(
            surface.pixels(), surface.dimensions(), dims,
            [f64::from(dims[0]) / f64::from(surface.width), f64::from(dims[1]) / f64::from(surface.height)],
        )?;
        let dims = crate::geometry::PixelDimensions::new(dims[0], dims[1]).map_err(|_| err_invalid_image())?;
        let pixels = crate::surface::CpuSurface::from_pixels(dims, pixels).map_err(|_| err_invalid_image())?;
        Ok(Some(GdkCursorImage {
            surface: Rc::new(crate::image::ImagePixels::new(pixels, crate::color::RgbProfile::Srgb)),
            hotspot: surface.hotspot.map(|v| v as i32),
        }))
    }

    pub fn name(&self) -> Option<&str> { self.0.name.as_deref() }
    pub fn downgrade(&self) -> WeakGdkCursor { crate::handle::RcHandle::downgrade(self) }
}

struct CursorHyperDimension { taps: usize, weights: Vec<f64> }

fn cursor_hyper_half(start: f64, end: f64) -> f64 {
    let (s, e) = (start.max(0.0), end.min(1.0));
    if e > s { 0.5 * (e * e - s * s) } else { 0.0 }
}

fn cursor_hyper_taps(scale: f64) -> Result<usize, ToolkitError> {
    let taps = (1.0 / scale + CURSOR_HYPER_RADIUS_PADDING).ceil();
    if !taps.is_finite() || taps < 1.0 || taps > f64::from(u32::MAX) { return Err(err_invalid_image()); }
    Ok(taps as usize)
}

fn cursor_hyper_dimension(scale: f64) -> Result<CursorHyperDimension, ToolkitError> {
    let taps = cursor_hyper_taps(scale)?;
    let mut weights = Vec::with_capacity(taps * CURSOR_HYPER_PHASES);
    for phase in 0..CURSOR_HYPER_PHASES {
        let start = phase as f64 / CURSOR_HYPER_PHASES as f64;
        let end = start + 1.0 / scale;
        for i in 0..taps {
            let idx = i as f64;
            weights.push((cursor_hyper_half(0.5 + idx - end, 0.5 + idx - start) + cursor_hyper_half(1.5 + start - idx, 1.5 + end - idx)) * scale);
        }
    }
    Ok(CursorHyperDimension { taps, weights })
}

fn cursor_hyper_weights(h: &CursorHyperDimension, v: &CursorHyperDimension) -> Result<Vec<u32>, ToolkitError> {
    let mut table = Vec::with_capacity(h.taps * v.taps * CURSOR_HYPER_PHASES * CURSOR_HYPER_PHASES);
    for yp in 0..CURSOR_HYPER_PHASES {
        for xp in 0..CURSOR_HYPER_PHASES {
            let first = table.len();
            let mut total = 0i64;
            for y in 0..v.taps {
                for x in 0..h.taps {
                    let w = h.weights[xp * h.taps + x] * v.weights[yp * v.taps + y] * CURSOR_HYPER_ONE as f64 + 0.5;
                    if !w.is_finite() || w < 0.0 || w >= (CURSOR_HYPER_ONE + 1) as f64 { return Err(err_invalid_image()); }
                    let w = w as u32;
                    total += i64::from(w);
                    table.push(w);
                }
            }
            let corr = CURSOR_HYPER_ONE - total;
            let (mut rem, mut div, mut part) = (corr, 1i64, corr);
            while part != 0 && rem != 0 {
                for w in table[first..].iter_mut().rev() {
                    if part == 0 || rem == 0 { break; }
                    let adj = i64::from(*w) + part;
                    if (0..=CURSOR_HYPER_ONE).contains(&adj) {
                        *w = adj as u32;
                        rem -= part;
                        if (rem > 0 && rem < part) || (rem < 0 && rem > part) { part = rem; }
                    }
                }
                div += 1;
                part = corr / div;
            }
            if rem != 0 { return Err(err_invalid_image()); }
        }
    }
    Ok(table)
}

fn cursor_hyper_scale(source: &[RgbaPixel], source_size: [u32; 2], dest_size: [u32; 2], scale: [f64; 2]) -> Result<Vec<RgbaPixel>, ToolkitError> {
    if scale.iter().any(|s| !s.is_finite() || *s <= 0.0)
        || source_size.iter().chain(dest_size.iter()).any(|s| *s == 0 || *s > MAX_GDK_CURSOR_EDGE)
        || source.len() != source_size[0] as usize * source_size[1] as usize
    {
        return Err(err_invalid_image());
    }
    if source_size == dest_size && scale == [1.0, 1.0] { return Ok(source.to_vec()); }
    let taps_prod = cursor_hyper_taps(scale[0])? * cursor_hyper_taps(scale[1])?;
    let prescaled;
    let (source, source_size, scale) = if taps_prod > CURSOR_HYPER_PRESCALE_TAPS && std::env::var_os(CURSOR_HYPER_DISABLE_PRESCALE).is_none() {
        let red = scale.map(f64::sqrt);
        let mid = [(f64::from(source_size[0]) * red[0]).round_ties_even(), (f64::from(source_size[1]) * red[1]).round_ties_even()];
        if mid.iter().any(|s| *s < 1.0 || *s > f64::from(MAX_GDK_CURSOR_EDGE)) { return Err(err_invalid_image()); }
        let mid = mid.map(|s| s as u32);
        prescaled = cursor_hyper_scale(source, source_size, mid, red)?;
        (prescaled.as_slice(), mid, [scale[0] / red[0], scale[1] / red[1]])
    } else { (source, source_size, scale) };
    let (h, v) = (cursor_hyper_dimension(scale[0])?, cursor_hyper_dimension(scale[1])?);
    let taps = h.taps * v.taps;
    let weights = cursor_hyper_weights(&h, &v)?;
    let step = scale.map(|s| (CURSOR_HYPER_ONE as f64 / s) as i64);
    if step.contains(&0) { return Err(err_invalid_image()); }
    let start_phase = |idx: u32, st: i64| {
        let fixed = i64::from(idx) * st + CURSOR_HYPER_OFFSET;
        (fixed >> CURSOR_HYPER_SHIFT, ((fixed >> (CURSOR_HYPER_SHIFT - CURSOR_HYPER_PHASE_BITS)) & (CURSOR_HYPER_PHASES as i64 - 1)) as usize)
    };
    let opaque = u64::from(u8::MAX) * CURSOR_HYPER_ONE as u64;
    let mut output = Vec::with_capacity(dest_size[0] as usize * dest_size[1] as usize);
    for y in 0..dest_size[1] {
        let (y_start, y_phase) = start_phase(y, step[1]);
        for x in 0..dest_size[0] {
            let (x_start, x_phase) = start_phase(x, step[0]);
            let first = (y_phase * CURSOR_HYPER_PHASES + x_phase) * taps;
            let (mut alpha, mut ch) = (0u64, [0u64; 3]);
            for row in 0..v.taps {
                let sy = (y_start + row as i64).clamp(0, i64::from(source_size[1]) - 1) as usize;
                for col in 0..h.taps {
                    let sx = (x_start + col as i64).clamp(0, i64::from(source_size[0]) - 1) as usize;
                    let p = source[sy * source_size[0] as usize + sx];
                    let c = u64::from(p.alpha) * u64::from(weights[first + row * h.taps + col]);
                    alpha += c;
                    ch[0] += c * u64::from(p.red); ch[1] += c * u64::from(p.green); ch[2] += c * u64::from(p.blue);
                }
            }
            let rgb = if alpha == opaque { ch.map(|c| (c / opaque) as u8) }
                else if alpha != 0 { let inv = 1.0 / alpha as f64; ch.map(|c| (c as f64 * inv) as u8) }
                else { [0; 3] };
            output.push(RgbaPixel { red: rgb[0], green: rgb[1], blue: rgb[2], alpha: (alpha >> CURSOR_HYPER_SHIFT) as u8 });
        }
    }
    Ok(output)
}

fn desktop_name(value: &str) -> Result<String, ToolkitError> {
    if value.is_empty() || value.contains('\0') {
        return Err(err_new(ErrorKind::InvalidText, "gdk desktop: invalid name"));
    }
    Ok(value.to_owned())
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[repr(u8)]
pub(crate) enum GdkVisualType { StaticGray = 0, Grayscale = 1, StaticColor = 2, PseudoColor = 3, TrueColor = 4, DirectColor = 5 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GdkByteOrder { LeastSignificantFirst, MostSignificantFirst }

#[derive(Clone, Debug)]
pub struct GdkVisual(Rc<GdkVisualInner>);
#[derive(Debug)]
struct GdkVisualInner {
    screen: GdkScreen, native: crate::x11::X11Visual,
    #[allow(dead_code)] kind: GdkVisualType, #[allow(dead_code)] order: GdkByteOrder,
}

impl GdkVisual {
    pub(crate) fn from_x11(screen: &GdkScreen, native: crate::x11::X11Visual, order: GdkByteOrder) -> Result<Self, ToolkitError> {
        screen.display.ensure_open()?;
        let bad = || err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid visual");
        let kind = match native.class {
            0 => GdkVisualType::StaticGray, 1 => GdkVisualType::Grayscale, 2 => GdkVisualType::StaticColor,
            3 => GdkVisualType::PseudoColor, 4 => GdkVisualType::TrueColor, 5 => GdkVisualType::DirectColor,
            _ => return Err(bad()),
        };
        if native.id == 0 || native.depth == 0 || native.depth > 32 || native.bits_per_rgb == 0
            || native.bits_per_rgb > 32 || native.colormap_entries == 0
        {
            return Err(bad());
        }
        let m = [native.red_mask, native.green_mask, native.blue_mask];
        if matches!(kind, GdkVisualType::TrueColor | GdkVisualType::DirectColor) {
            if m.iter().any(|&v| v == 0 || (32 - v.leading_zeros()) > u32::from(native.depth)
                || (v >> v.trailing_zeros()).count_ones() != (32 - v.leading_zeros() - v.trailing_zeros()))
                || (m[0] & m[1]) | (m[1] & m[2]) | (m[0] & m[2]) != 0
            {
                return Err(bad());
            }
        } else if m != [0; 3] { return Err(bad()); }
        Ok(Self(Rc::new(GdkVisualInner { screen: screen.clone(), native, kind, order })))
    }
    pub fn native_id(&self) -> u32 { self.0.native.id }
    pub(crate) fn native_description(&self) -> crate::x11::X11Visual { self.0.native }
    pub(crate) fn get_screen(&self) -> GdkScreen { self.0.screen.clone() }
}

#[derive(Clone)]
pub(crate) struct GdkVisuals { visuals: Rc<Vec<GdkVisual>>, system: GdkVisual }
impl GdkVisuals {
    fn from_metadata(screen: &GdkScreen, metadata: &crate::x11::X11ScreenMetadata, system: u32, little_endian: bool) -> Result<Self, ToolkitError> {
        let order = if little_endian { GdkByteOrder::LeastSignificantFirst } else { GdkByteOrder::MostSignificantFirst };
        let visuals = metadata.visuals.iter().map(|v| {
            let mut n = *v;
            if n.class < GdkVisualType::TrueColor as u8 { n.red_mask = 0; n.green_mask = 0; n.blue_mask = 0; }
            GdkVisual::from_x11(screen, n, order)
        }).collect::<Result<Vec<_>, _>>()?;
        Self::new(screen, visuals, system, true)
    }
    pub fn new(screen: &GdkScreen, mut visuals: Vec<GdkVisual>, system: u32, _complete: bool) -> Result<Self, ToolkitError> {
        let bad = || err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid visual");
        if visuals.is_empty() { return Err(bad()); }
        if visuals.iter().any(|v| v.0.screen != *screen) { return Err(err_new(ErrorKind::InvalidArgument, "gdk desktop: display mismatch")); }
        let mut ids = std::collections::BTreeSet::new();
        if visuals.iter().any(|v| !ids.insert(v.native_id())) { return Err(bad()); }
        let system = visuals.iter().find(|v| v.native_id() == system).cloned().ok_or_else(bad)?;
        crate::x11::order_visuals(&mut visuals, GdkVisual::native_description);
        Ok(Self { visuals: Rc::new(visuals), system })
    }
    pub(crate) fn get_system(&self) -> GdkVisual { self.system.clone() }
    pub(crate) fn list_visuals(&self) -> &[GdkVisual] { &self.visuals }
}

const EWMH_CARDINAL_TYPE: u32 = 6;
const EWMH_WINDOW_TYPE: u32 = 33;
const EWMH_ATOM_TYPE: u32 = 4;
const EWMH_WORKAREA_WORDS: usize = 4;
const NATIVE_PROPERTY_WORD_BYTES: usize = 4;

pub type GdkNativeDesktopError = crate::error::ToolkitError;

fn closed_error() -> GdkNativeDesktopError { nd_desktop(err_new(ErrorKind::Unavailable, "gdk desktop: display closed")) }
fn mismatch_error() -> GdkNativeDesktopError { nd_desktop(err_new(ErrorKind::InvalidArgument, "gdk desktop: display mismatch")) }

async fn native_submit(worker: &crate::x11_worker::X11Worker, op: crate::x11_worker::X11Operation) -> Result<crate::x11_worker::X11OperationResult, GdkNativeDesktopError> {
    worker.submit(op).map_err(|r| nd_worker(r.error))?.await.map_err(nd_worker)
}

pub type GdkMonitorGeometry = crate::geometry::LogicalRect;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkSubpixelLayout { Unknown, None, HorizontalRgb, HorizontalBgr, VerticalRgb, VerticalBgr }

#[derive(Clone, Debug, PartialEq)]
pub struct GdkMonitorSnapshot {
    pub native_bounds: crate::geometry::PixelRect, pub native_workarea: crate::geometry::PixelRect,
    pub geometry: GdkMonitorGeometry, pub workarea: GdkMonitorGeometry,
    pub width_mm: u32, pub height_mm: u32,
    pub manufacturer: Option<String>, pub model: Option<String>,
    pub refresh_rate_millihz: i32, pub scale: crate::scaling::ScaleFactor,
    pub subpixel: GdkSubpixelLayout, pub primary: bool, pub plug_name: String,
}

struct NativeMonitorInner {
    display: GdkDisplay, output: crate::x11::outputs::X11OutputId, screen: usize,
    snapshot: RefCell<GdkMonitorSnapshot>, valid: Cell<bool>,
    invalidated: crate::signal::Signal<GdkMonitor>, changed: crate::signal::Signal<GdkMonitorSnapshot>,
}

#[derive(Clone)]
pub struct GdkMonitor(Rc<NativeMonitorInner>);
impl GdkMonitor {
    pub(crate) fn same_monitor(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn native_output(&self) -> crate::x11::outputs::X11OutputId { self.0.output }
    pub fn is_valid(&self) -> bool { self.0.valid.get() && !self.0.display.is_closed() }
    pub fn snapshot(&self) -> GdkMonitorSnapshot { self.0.snapshot.borrow().clone() }
    pub fn get_geometry(&self) -> GdkMonitorGeometry { self.0.snapshot.borrow().geometry }
    pub fn get_workarea(&self) -> GdkMonitorGeometry { self.0.snapshot.borrow().workarea }
    pub(crate) fn get_native_geometry(&self) -> crate::geometry::PixelRect { self.0.snapshot.borrow().native_bounds }
    pub(crate) fn get_native_workarea(&self) -> crate::geometry::PixelRect { self.0.snapshot.borrow().native_workarea }
    pub(crate) fn get_refresh_rate(&self) -> i32 { self.0.snapshot.borrow().refresh_rate_millihz }
    pub fn get_scale_factor(&self) -> crate::scaling::ScaleFactor { self.0.snapshot.borrow().scale }
    pub(crate) fn is_primary(&self) -> bool { self.0.snapshot.borrow().primary }
    crate::signal_methods! {
        pub connect connect_invalidate(&GdkMonitor) => [0.invalidated];
        pub connect connect_changed(&GdkMonitorSnapshot) => [0.changed];
    }
    pub fn disconnect(&self, handler: crate::signal::HandlerId) -> bool {
        self.0.invalidated.disconnect(handler) || self.0.changed.disconnect(handler)
    }
}

enum MonitorArrival { Changed(GdkMonitor, GdkMonitorSnapshot), Added(GdkMonitor) }

struct ScreenMonitorObservation {
    monitors: Vec<(crate::x11::outputs::X11OutputId, GdkMonitorSnapshot)>,
    millimeters: Option<(u16, u16)>,
    composited: bool,
}

fn subpixel_layout(order: u8) -> GdkSubpixelLayout {
    match order {
        1 => GdkSubpixelLayout::HorizontalRgb, 2 => GdkSubpixelLayout::HorizontalBgr,
        3 => GdkSubpixelLayout::VerticalRgb, 4 => GdkSubpixelLayout::VerticalBgr,
        5 => GdkSubpixelLayout::None, _ => GdkSubpixelLayout::Unknown,
    }
}

fn randr_monitors(discovered: &crate::x11::outputs::X11OutputSnapshot, scale: crate::scaling::ScaleFactor) -> Result<Vec<(crate::x11::outputs::X11OutputId, GdkMonitorSnapshot)>, GdkNativeDesktopError> {
    let describe = |output: &crate::x11::outputs::X11Output, bounds: crate::geometry::PixelRect, mm: (u32, u32), name: &str, primary: bool| {
        (output.id, GdkMonitorSnapshot {
            native_bounds: bounds, native_workarea: bounds,
            geometry: GdkMonitorGeometry::from_native(bounds, scale), workarea: GdkMonitorGeometry::from_native(bounds, scale),
            width_mm: mm.0, height_mm: mm.1, manufacturer: output.manufacturer.clone(), model: Some(name.to_owned()),
            refresh_rate_millihz: output.refresh_rate_millihz, scale: output.scale,
            subpixel: subpixel_layout(output.subpixel), primary, plug_name: name.to_owned(),
        })
    };
    let lit = |id: u32| discovered.outputs.iter().find(|o| o.id.native_id() == id);
    let mut monitors: Vec<_> = discovered.monitors.iter().flatten()
        .filter_map(|m| m.outputs.first().and_then(|id| lit(*id)).map(|o| describe(o, m.bounds, m.millimeters, &m.name, m.primary)))
        .collect();
    if monitors.is_empty() {
        monitors.extend(discovered.outputs.iter().map(|o| describe(o, o.bounds, o.millimeters, &o.name, o.primary)));
    }
    Ok(monitors)
}

struct NativeScreenInner {
    identity: GdkScreen, text: ScreenTextState, xft_defaults: RefCell<Option<Rc<NativeXftDefaults>>>,
    root: crate::x11::X11PeerWindow, physical_mm: Cell<(u16, u16)>, geometry: Cell<crate::x11::X11WindowGeometry>,
    visuals: GdkVisuals, monitor_state: Weak<NativeDesktopInner>, composited: Cell<bool>,
    monitors_changed: crate::signal::Signal<GdkNativeScreen>, size_changed: crate::signal::Signal<GdkNativeScreen>,
    composited_changed: crate::signal::Signal<GdkNativeScreen>,
}

#[derive(Clone)]
pub struct GdkNativeScreen(Rc<NativeScreenInner>);
impl GdkNativeScreen {
    pub fn identity(&self) -> GdkScreen { self.0.identity.clone() }
    pub fn get_settings(&self) -> Result<crate::settings::Settings, ToolkitError> {
        let display = self.0.monitor_state.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Settings, ErrorKind::Unavailable, "settings: screen closed"))?;
        display.settings.get_for_screen(&self.0.identity)
    }
    pub fn get_display(&self) -> GdkDisplay { self.0.identity.display().clone() }
    pub fn get_number(&self) -> u32 { self.0.identity.number() }
    pub fn get_root_window(&self) -> crate::x11::X11PeerWindow { self.0.root }
    pub fn get_width(&self) -> f64 {
        self.bounding_size().map_or_else(|| self.default_scale().physical_to_logical(i64::from(self.0.geometry.get().width)), |(w, _)| w)
    }
    pub fn get_height(&self) -> f64 {
        self.bounding_size().map_or_else(|| self.default_scale().physical_to_logical(i64::from(self.0.geometry.get().height)), |(_, h)| h)
    }
    fn bounding_size(&self) -> Option<(f64, f64)> {
        let geoms: Vec<_> = self.monitors().iter().map(GdkMonitor::get_geometry).collect();
        let left = geoms.iter().map(|a| a.x).reduce(f64::min)?;
        let top = geoms.iter().map(|a| a.y).reduce(f64::min)?;
        let right = geoms.iter().map(|a| a.x + a.width).reduce(f64::max)?;
        let bottom = geoms.iter().map(|a| a.y + a.height).reduce(f64::max)?;
        Some((right - left, bottom - top))
    }
    pub(crate) fn get_system_visual(&self) -> GdkVisual { self.0.visuals.get_system() }
    pub(crate) fn list_visuals(&self) -> &[GdkVisual] { self.0.visuals.list_visuals() }
    pub(crate) fn get_rgba_visual(&self) -> Option<GdkVisual> {
        self.list_visuals().iter().find(|v| v.native_description().is_rgba_8888()).cloned()
    }
    pub fn is_composited(&self) -> bool { self.0.composited.get() }
    fn desktop(&self) -> Option<GdkNativeDisplay> { self.0.monitor_state.upgrade().map(GdkNativeDisplay) }
    pub(crate) fn display_monitor(&self, index: usize) -> Option<GdkMonitor> { self.desktop().and_then(|d| d.get_monitor(index)) }
    fn monitors(&self) -> Vec<GdkMonitor> {
        self.desktop().map(|d| d.0.monitors.borrow().iter().filter(|m| m.0.screen == self.get_number() as usize).cloned().collect()).unwrap_or_default()
    }
    pub fn get_root_scale_factor(&self) -> crate::scaling::ScaleFactor { self.default_scale() }
    fn default_scale(&self) -> crate::scaling::ScaleFactor { crate::scaling::ScaleFactor::default() }
    pub fn get_n_monitors(&self) -> usize { self.monitors().len() }
    pub fn get_monitor(&self, index: usize) -> Option<GdkMonitor> { self.monitors().get(index).cloned() }
    pub(crate) fn get_monitor_at_point(&self, x: f64, y: f64) -> Option<usize> {
        let monitors = self.monitors();
        let nearest = nearest_monitor(&monitors, x, y)?;
        monitors.iter().position(|m| m.same_monitor(&nearest))
    }
    pub(crate) fn get_monitor_scale_factor(&self, index: usize) -> Option<crate::scaling::ScaleFactor> {
        self.get_monitor(index).map(|m| m.get_scale_factor())
    }
    crate::signal_methods! {
        pub connect connect_monitors_changed(&GdkNativeScreen) => [0.monitors_changed];
        pub connect connect_size_changed(&GdkNativeScreen) => [0.size_changed];
        pub connect connect_composited_changed(&GdkNativeScreen) => [0.composited_changed];
    }
    pub fn disconnect(&self, handler: crate::signal::HandlerId) -> bool {
        self.0.monitors_changed.disconnect(handler) || self.0.size_changed.disconnect(handler)
            || self.0.composited_changed.disconnect(handler) || self.0.text.changed.disconnect(handler)
    }
}

struct SettingsObserver { settings: crate::settings::Settings, handler: crate::signal::HandlerId }
impl Drop for SettingsObserver { fn drop(&mut self) { self.settings.disconnect(self.handler); } }

#[doc(hidden)]
pub struct NativeDesktopInner {
    identity: GdkDisplay,
    program: RefCell<crate::gdk_program::GdkProgram>,
    settings: crate::settings::SettingsRegistry,
    worker: crate::x11_worker::X11Worker,
    window_registry: RefCell<Option<crate::gdk_window::WeakGdkWindowDisplay>>,
    motion_hints: RefCell<Option<crate::gdk_event::GdkNativeMotionHints>>,
    group_leader: RefCell<Option<NativeGroupLeader>>,
    group_creating: Cell<bool>,
    native_settings: NativeSettingsState,
    native_click_settings: RefCell<Option<GdkClickSettingsBinding>>,
    settings_observers: RefCell<Vec<SettingsObserver>>,
    cursor_policy_failure: RefCell<Option<Rc<ToolkitError>>>,
    cursor_theme_search: RefCell<Option<Result<Rc<GdkCursorThemeSearch>, Rc<ToolkitError>>>>,
    cursor_theme_epoch: Cell<OwnerId>,
    cursor_cache: RefCell<Vec<GdkCursor>>,
    cursor_refreshing: Cell<bool>,
    cursor_refresh_pending: Cell<bool>,
    selected_screen: usize,
    resource_root: crate::x11::X11PeerWindow,
    keymap: RefCell<Option<crate::gdk_keymap::GdkKeymap>>,
    keymap_preparing: Cell<bool>,
    keymap_failure: RefCell<Option<Rc<ToolkitError>>>,
    keymap_refresh: NativeKeymapRefreshState,
    keymap_events: RefCell<Option<crate::gdk_keymap::GdkKeymapEventSelection>>,
    devices: crate::gdk_device::GdkDeviceManager,
    core_pointer: crate::gdk_device::GdkDevice,
    core_keyboard: crate::gdk_device::GdkDevice,
    device_atoms: RefCell<crate::gdk_values::GdkAtomTable>,
    seats: RefCell<Vec<crate::gdk_device::GdkSeat>>,
    seat_added: crate::signal::Signal<crate::gdk_device::GdkSeat>,
    seat_removed: crate::signal::Signal<crate::gdk_device::GdkSeat>,
    opened: crate::signal::Signal<GdkNativeDisplay>,
    opened_after: crate::signal::Signal<GdkNativeDisplay>,
    device_cleanup: Cell<Option<crate::signal::HandlerId>>,
    screens: RefCell<Vec<GdkNativeScreen>>,
    monitors: RefCell<Vec<GdkMonitor>>,
    events: RefCell<std::collections::VecDeque<Rc<crate::x11::X11ObservedMessage>>>,
    event_poll_active: Cell<bool>,
    pending_event_poll: RefCell<Option<NativePendingEventPoll>>,
    protocol_messages: RefCell<std::collections::VecDeque<crate::x11::X11ServerMessage>>,
    generation: Cell<u64>,
    output_options: RefCell<crate::x11::outputs::X11OutputOptions>,
    output_watch: Cell<Option<crate::x11::outputs::X11OutputWatch>>,
    monitor_added: crate::signal::Signal<GdkMonitor>,
    monitor_removed: crate::signal::Signal<GdkMonitor>,
    closed: crate::signal::Signal<bool>,
    native_filters: crate::signal::Signal<crate::x11::X11Event>,
    xkb_autorepeat: Cell<bool>,
    input_opcode: Cell<Option<u8>>,
    selection_owners: RefCell<Vec<(u32, u32)>>,
    window_manager_check: Cell<Option<(bool, std::time::Instant)>>,
    deferred_motion: RefCell<std::collections::VecDeque<crate::gdk_event::GdkDeferredMotion>>,
    event_queues: RefCell<Option<crate::gdk_event::WeakGdkEventQueues>>,
    synthesized_pending: RefCell<Vec<crate::gdk_event::GdkEvent>>,
    startup_id: RefCell<Option<Rc<str>>>,
    manager: RefCell<Option<Weak<NativeDisplayManagerInner>>>,
}

#[derive(Clone)]
pub struct GdkNativeDisplay(Rc<NativeDesktopInner>);
crate::impl_rc_handle!(GdkNativeDisplay => NativeDesktopInner);
pub(crate) type WeakGdkNativeDisplay = crate::handle::WeakHandle<GdkNativeDisplay>;

struct NativeOpeningInner {
    claimed: Cell<bool>,
    normal: crate::signal::Signal<GdkNativeDisplay>,
    after: crate::signal::Signal<GdkNativeDisplay>,
}

#[derive(Clone)]
pub(crate) struct GdkDisplayOpening(Rc<NativeOpeningInner>);
impl Default for GdkDisplayOpening { fn default() -> Self { Self::new() } }
impl GdkDisplayOpening {
    pub fn new() -> Self {
        Self(Rc::new(NativeOpeningInner {
            claimed: Cell::new(false), normal: crate::signal::Signal::new(), after: crate::signal::Signal::new(),
        }))
    }
    crate::signal_methods! {
        pub connect connect_opened(&GdkNativeDisplay) => [0.normal];
        pub connect connect_opened_after(&GdkNativeDisplay) => [0.after];
    }
    fn claim(&self) -> Result<(), GdkNativeDesktopError> {
        if self.0.claimed.replace(true) { Err(err_new(ErrorKind::AlreadyAttached, "gdk native desktop: opening already used")) } else { Ok(()) }
    }
}

impl GdkNativeDisplay {
    #[allow(dead_code)]
    pub async fn sync(&self) -> Result<crate::x11::X11SyncReport, GdkNativeDesktopError> {
        match self.submit(crate::x11_worker::X11Operation::Synchronize).await? {
            crate::x11_worker::X11OperationResult::Synchronized(report) => Ok(report),
            _ => Err(nd_wrong()),
        }
    }

    async fn from_worker_unpublished(
        worker: crate::x11_worker::X11Worker, identity: &GdkDisplay,
        opening: &GdkDisplayOpening, program: Option<&crate::gdk_program::GdkProgram>,
    ) -> Result<Self, GdkNativeDesktopError> {
        use crate::gdk_device as device;
        identity.ensure_open().map_err(nd_desktop)?;
        if identity.native_display().is_some() || identity.0.native_opening.replace(true) {
            return Err(err_new(ErrorKind::AlreadyAttached, "gdk native desktop: identity already bound"));
        }
        let _opening = ResetOnDrop(&identity.0.native_opening);
        let program = program.cloned().unwrap_or_default();
        program.mark_opened().map_err(nd_program)?;
        let crate::x11::X11DesktopResult::Setup { setup, selected_screen, roots } =
            native_desktop_operation(&worker, crate::x11::X11DesktopOperation::Setup).await?
        else { return Err(nd_wrong()); };
        if setup.screens.len() != roots.len() || setup.screens.len() != setup.screen_metadata.len() || selected_screen >= roots.len() {
            return Err(nd_wrong());
        }
        let devices = device::GdkDeviceManager::new(identity).map_err(nd_device)?;
        let desc = |name: &str, source, has_cursor| device::GdkDeviceDescriptor {
            name: name.to_owned(), device_type: device::GdkDeviceType::Master, source,
            mode: device::GdkInputMode::Screen, has_cursor, vendor_id: None, product_id: None,
            num_touches: 0, axes: Vec::new(), keys: Vec::new(), pad: None,
        };
        let mut pdesc = desc(CORE_POINTER_NAME, device::GdkInputSource::Mouse, true);
        let atoms = crate::gdk_values::GdkAtomTable::new();
        for use_ in [device::GdkAxisUse::X, device::GdkAxisUse::Y] {
            pdesc.axes.push(device::GdkDeviceAxis { label: None, use_, minimum: 0.0, maximum: 0.0, resolution: 0.0 });
        }
        let pointer = devices.add_device(pdesc, None).map_err(nd_device)?;
        let keyboard = devices.add_device(desc(CORE_KEYBOARD_NAME, device::GdkInputSource::Keyboard, false), None).map_err(nd_device)?;
        devices.pair_masters(&pointer, &keyboard).map_err(nd_device)?;
        devices.set_client_pointer(Some(&pointer)).map_err(nd_device)?;
        let seat = device::GdkSeat::new(&devices, NATIVE_CORE_SEAT_ID, &pointer, &keyboard).map_err(nd_device)?;
        let display = Self(Rc::new(NativeDesktopInner {
            identity: identity.clone(), program: RefCell::new(program),
            settings: crate::settings::SettingsRegistry::new(), worker,
            window_registry: RefCell::new(None), motion_hints: RefCell::new(None),
            group_leader: RefCell::new(None), group_creating: Cell::new(false),
            native_settings: NativeSettingsState::default(), native_click_settings: RefCell::new(None),
            settings_observers: RefCell::new(Vec::new()), cursor_policy_failure: RefCell::new(None),
            cursor_theme_search: RefCell::new(None), cursor_theme_epoch: Cell::new(OwnerId::new()),
            cursor_cache: RefCell::new(Vec::new()), cursor_refreshing: Cell::new(false),
            cursor_refresh_pending: Cell::new(false), selected_screen, resource_root: roots[0],
            keymap: RefCell::new(None), keymap_preparing: Cell::new(false),
            keymap_failure: RefCell::new(None), keymap_refresh: NativeKeymapRefreshState::default(),
            keymap_events: RefCell::new(None), devices, core_pointer: pointer, core_keyboard: keyboard,
            device_atoms: RefCell::new(atoms), seats: RefCell::new(vec![seat]),
            seat_added: crate::signal::Signal::new(), seat_removed: crate::signal::Signal::new(),
            opened: opening.0.normal.clone(), opened_after: opening.0.after.clone(),
            device_cleanup: Cell::new(None), screens: RefCell::new(Vec::new()),
            monitors: RefCell::new(Vec::new()), events: RefCell::new(Default::default()),
            event_poll_active: Cell::new(false), pending_event_poll: RefCell::new(None),
            protocol_messages: RefCell::new(Default::default()), generation: Cell::new(0),
            output_options: RefCell::new(Default::default()), output_watch: Cell::new(None),
            monitor_added: crate::signal::Signal::new(), monitor_removed: crate::signal::Signal::new(),
            closed: crate::signal::Signal::new(), native_filters: crate::signal::Signal::new(),
            xkb_autorepeat: Cell::new(false), input_opcode: Cell::new(None),
            selection_owners: RefCell::new(Vec::new()), window_manager_check: Cell::new(None),
            deferred_motion: RefCell::new(Default::default()), event_queues: RefCell::new(None),
            synthesized_pending: RefCell::new(Vec::new()), startup_id: RefCell::new(None), manager: RefCell::new(None),
        }));
        let native = &setup.screens[selected_screen];
        let screen = GdkScreen::new(identity, selected_screen as u32, &native_screen_name(identity.name(), selected_screen)).map_err(nd_desktop)?;
        let metadata = &setup.screen_metadata[selected_screen];
        let visuals = GdkVisuals::from_metadata(&screen, metadata, native.visual.id, setup.image_little_endian).map_err(nd_desktop)?;
        *display.0.screens.borrow_mut() = vec![GdkNativeScreen(Rc::new(NativeScreenInner {
            identity: screen, text: ScreenTextState::default(), xft_defaults: RefCell::new(None),
            root: roots[selected_screen], physical_mm: Cell::new((metadata.width_mm, metadata.height_mm)),
            geometry: Cell::new(crate::x11::X11WindowGeometry { x: 0, y: 0, width: native.width, height: native.height }),
            visuals, monitor_state: Rc::downgrade(&display.0), composited: Cell::new(false),
            monitors_changed: crate::signal::Signal::new(), size_changed: crate::signal::Signal::new(),
            composited_changed: crate::signal::Signal::new(),
        }))];
        let cap = |_| err_new(ErrorKind::Overflow, "gdk native desktop: capacity");
        display.0.settings.set_default_screen(Some(&display.get_default_screen().identity())).map_err(cap)?;
        display.0.settings.get_default().map_err(cap)?;
        let settings = display.get_settings().map_err(cap)?;
        display.0.native_click_settings.replace(Some(identity.bind_click_settings(&settings).map_err(cap)?));
        display.initialize_native_cursor_defaults().await;
        identity.ensure_open().map_err(nd_desktop)?;
        display.bind_native_cursor_settings(&settings).map_err(cap)?;
        display.bind_native_dpi_settings(&settings).map_err(cap)?;
        display.apply_xft_resolution_default().await;
        identity.ensure_open().map_err(nd_desktop)?;
        display.bind_native_font_options_settings(&settings).map_err(cap)?;
        for bound in [&display.0.core_pointer, &display.0.core_keyboard] {
            bound.bind_native_queries(&display).map_err(nd_device)?;
        }
        display.0.devices.bind_native_queries(&display).map_err(nd_device)?;
        drop(display.prepare_keymap().await);
        identity.ensure_open().map_err(nd_desktop)?;
        display.prepare_detectable_autorepeat().await;
        display.publish_native_hierarchy().await;
        identity.ensure_open().map_err(nd_desktop)?;
        display.get_default_group().await.map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("gdk native desktop: group: {:?}", Box::new(e))))?;
        identity.ensure_open().map_err(nd_desktop)?;
        identity.0.native.replace(Some(display.downgrade()));
        Ok(display)
    }

    fn emit_opened(&self, manager: Option<&GdkNativeDisplayManager>) {
        let (normal_ids, after_ids) = (self.0.opened.snapshot_ids(), self.0.opened_after.snapshot_ids());
        self.0.opened.emit_in(self, &normal_ids, |_, ()| false, || false);
        if !self.is_closed() {
            let weak = Rc::downgrade(&self.0);
            let handler = self.0.devices.on_device_removed(move |device| {
                if let Some(d) = weak.upgrade() {
                    d.identity.0.clicks.borrow_mut().remove_device(device);
                    d.identity.0.grabs.borrow_mut().retain(|e| !e.device.matches(device));
                }
            });
            self.0.device_cleanup.set(Some(handler));
        }
        if let Some(m) = manager { m.register_opened(self); }
        self.0.opened_after.emit_in(self, &after_ids, |_, ()| false, || false);
    }

    pub fn downgrade(&self) -> WeakGdkNativeDisplay { crate::handle::RcHandle::downgrade(self) }
    pub fn identity(&self) -> GdkDisplay { self.0.identity.clone() }
    pub fn program(&self) -> crate::gdk_program::GdkProgram { self.0.program.borrow().clone() }

    pub(crate) fn motion_hints(&self) -> Result<crate::gdk_event::GdkNativeMotionHints, ToolkitError> {
        if self.is_closed() { return Err(err_new(ErrorKind::Stale, "gdk motion hint: stale")); }
        let hints = self.0.motion_hints.borrow().clone().unwrap_or_else(|| crate::gdk_event::GdkNativeMotionHints::for_native_display(self));
        self.0.motion_hints.replace(Some(hints.clone()));
        Ok(hints)
    }

    pub fn worker(&self) -> crate::x11_worker::X11Worker { self.0.worker.clone() }
    /// Actual display protocol, including X11 for XWayland clients.
    pub fn backend(&self) -> crate::DisplayBackend { crate::DisplayBackend::for_worker(&self.0.worker) }
    pub fn is_wayland(&self) -> bool { self.0.worker.is_wayland() }

    #[cfg(target_os = "linux")]
    pub fn poll_wayland_dnd_events(&self) -> Vec<crate::wayland::WaylandDndEvent> {
        self.0
            .worker
            .wayland_dnd()
            .map_or_else(Vec::new, |dnd| dnd.poll_events())
    }

    #[cfg(target_os = "linux")]
    pub fn set_wayland_dnd_event_callback(
        &self,
        callback: Option<std::sync::Arc<dyn Fn(crate::wayland::WaylandDndEvent) + Send + Sync>>,
    ) {
        if let Some(dnd) = self.0.worker.wayland_dnd() {
            dnd.set_event_callback(callback);
        }
    }

    #[cfg(target_os = "linux")]
    pub fn connect_wayland_dnd_event(
        &self,
        callback: impl Fn(crate::wayland::WaylandDndEvent) + Send + Sync + 'static,
    ) -> Option<u64> {
        let dnd = self.0.worker.wayland_dnd()?;
        Some(dnd.add_event_listener(std::sync::Arc::new(callback)))
    }

    #[cfg(target_os = "linux")]
    pub fn disconnect_wayland_dnd_event(&self, id: u64) -> bool {
        self.0
            .worker
            .wayland_dnd()
            .is_some_and(|dnd| dnd.remove_event_listener(id))
    }
    pub fn get_name(&self) -> &str { self.0.identity.name() }
    pub fn is_closed(&self) -> bool { self.0.identity.is_closed() || self.0.worker.is_closed() }
    fn ensure_open(&self) -> Result<(), GdkNativeDesktopError> { if self.is_closed() { Err(closed_error()) } else { Ok(()) } }
    pub fn close(&self) { self.close_observed(false); }

    fn close_observed(&self, is_error: bool) {
        if self.0.identity.is_closed() { return; }
        self.0.identity.close();
        self.0.cursor_cache.borrow_mut().clear();
        self.0.pending_event_poll.borrow_mut().take();
        self.0.events.borrow_mut().clear();
        self.0.motion_hints.borrow_mut().take();
        self.0.native_settings.epoch.set(OwnerId::new());
        self.0.settings_observers.borrow_mut().clear();
        self.0.native_click_settings.borrow_mut().take();
        self.0.group_leader.borrow_mut().take();
        self.0.generation.set(self.0.generation.get() + 1);
        self.0.worker.request_shutdown();
        for m in self.0.monitors.borrow().iter() { m.0.valid.set(false); }
        self.0.closed.emit(&is_error);
        self.0.monitors.borrow_mut().clear();
        self.0.seats.borrow_mut().clear();
        if let Some(m) = self.0.manager.borrow_mut().take().and_then(|m| m.upgrade()) {
            GdkNativeDisplayManager(m).remove_display(self);
        }
    }

    pub(crate) fn get_n_screens(&self) -> usize { self.0.screens.borrow().len() }
    pub(crate) fn get_screen(&self, index: usize) -> Option<GdkNativeScreen> { self.0.screens.borrow().get(index).cloned() }
    fn screens(&self) -> Vec<GdkNativeScreen> { self.0.screens.borrow().clone() }
    pub fn get_settings(&self) -> Result<crate::settings::Settings, ToolkitError> {
        self.0.settings.get_for_screen(&self.get_default_screen().identity())
    }
    pub fn get_default_screen(&self) -> GdkNativeScreen { self.0.screens.borrow()[0].clone() }
    pub(crate) fn screen_numbered(&self, number: u32) -> Option<GdkNativeScreen> {
        self.screens().into_iter().find(|s| s.get_number() == number)
    }
    pub fn get_n_monitors(&self) -> usize { self.0.monitors.borrow().len() }
    pub fn get_monitor(&self, index: usize) -> Option<GdkMonitor> { self.0.monitors.borrow().get(index).cloned() }
    pub fn get_primary_monitor(&self) -> Option<GdkMonitor> {
        self.0.monitors.borrow().iter().find(|m| m.0.screen == self.0.selected_screen && m.is_primary()).cloned()
    }

    pub(crate) async fn get_monitor_at_window(&self, window: &crate::gdk_window::GdkWindow) -> Result<Option<GdkMonitor>, GdkNativeDesktopError> {
        if window.get_display() != self.identity() { return Err(mismatch_error()); }
        let geom = window.get_geometry().await.map_err(|_| nd_stale())?;
        let orig = window.get_origin().await.map_err(|_| nd_stale())?;
        let rect = GdkMonitorGeometry {
            x: f64::from(orig.native_x), y: f64::from(orig.native_y),
            width: f64::from(geom.native.geometry.width), height: f64::from(geom.native.geometry.height),
        };
        let monitors: Vec<_> = self.0.monitors.borrow().iter().filter(|m| {
            self.screen_numbered(m.0.screen as u32).is_some_and(|s| s.get_root_window() == geom.native.root)
        }).cloned().collect();
        let overlap = |m: &GdkMonitor| {
            let b = GdkMonitorGeometry::from_native(m.0.snapshot.borrow().native_bounds, crate::scaling::ScaleFactor::default());
            ((b.x + b.width).min(rect.x + rect.width) - b.x.max(rect.x)).max(0.0)
                * ((b.y + b.height).min(rect.y + rect.height) - b.y.max(rect.y)).max(0.0)
        };
        Ok(match monitors.iter().map(|m| (m, overlap(m))).max_by(|a, b| a.1.total_cmp(&b.1)) {
            Some((m, area)) if area > 0.0 => Some(m.clone()),
            _ => nearest_monitor(&monitors, rect.x + rect.width / 2.0, rect.y + rect.height / 2.0),
        })
    }

    async fn execute(&self, op: crate::x11::X11DesktopOperation) -> Result<crate::x11::X11DesktopResult, GdkNativeDesktopError> {
        self.0.identity.ensure_open().map_err(nd_desktop)?;
        native_desktop_operation(&self.0.worker, op).await
    }

    async fn submit(&self, op: crate::x11_worker::X11Operation) -> Result<crate::x11_worker::X11OperationResult, GdkNativeDesktopError> {
        native_submit(&self.0.worker, op).await
    }

    async fn sent(&self, op: crate::x11::X11DesktopOperation) -> Result<crate::x11::X11Request, GdkNativeDesktopError> {
        match self.execute(op).await? { crate::x11::X11DesktopResult::Sent(r) => Ok(r), _ => Err(nd_wrong()) }
    }

    async fn property_words(&self, window: Option<crate::x11::X11PeerWindow>, name: &[u8], expected_type: u32) -> Result<Option<Vec<u32>>, GdkNativeDesktopError> {
        let name = crate::x11::X11AtomName::new(name.to_vec()).map_err(nd_native)?;
        let crate::x11::X11DesktopResult::Property(prop) = self.execute(crate::x11::X11DesktopOperation::ReadProperty { window, name }).await? else {
            return Err(nd_wrong());
        };
        let Some(prop) = prop.filter(|p| p.property_type.is_some()) else { return Ok(None); };
        let inv = || err_new(ErrorKind::InvalidProperty, "gdk native desktop: invalid property");
        if prop.format != 32 || prop.bytes_after != 0 || prop.property_type.is_none_or(|k| k.id() != expected_type) {
            return Err(inv());
        }
        let data = prop.data.ok_or_else(inv)?;
        Ok(Some(data.encoded().chunks_exact(NATIVE_PROPERTY_WORD_BYTES)
            .map(|b| u32::from_le_bytes(b.try_into().expect("word"))).collect()))
    }

    pub async fn request_serial_snapshot(&self) -> Result<crate::x11::X11RequestSerial, GdkNativeDesktopError> {
        if self.is_closed() { return Err(nd_stale()); }
        let out = self.submit(crate::x11_worker::X11Operation::RequestSerialSnapshot).await?;
        if self.is_closed() { return Err(nd_stale()); }
        match out { crate::x11_worker::X11OperationResult::RequestSerial(s) => Ok(s), _ => Err(nd_wrong()) }
    }

    pub async fn flush(&self) -> Result<(), GdkNativeDesktopError> {
        match self.execute(crate::x11::X11DesktopOperation::Flush).await? {
            crate::x11::X11DesktopResult::Flushed => Ok(()), _ => Err(nd_wrong()),
        }
    }

    pub async fn get_native_pointer(&self) -> Result<crate::x11::X11PointerObservation, GdkNativeDesktopError> {
        match self.execute(crate::x11::X11DesktopOperation::RootPointer { screen: self.0.selected_screen }).await? {
            crate::x11::X11DesktopResult::Pointer(p) => Ok(p), _ => Err(nd_wrong()),
        }
    }

    pub(crate) async fn warp_pointer(&self, screen: usize, x: i16, y: i16) -> Result<crate::x11::X11Request, GdkNativeDesktopError> {
        self.sent(crate::x11::X11DesktopOperation::Warp { screen, x, y }).await
    }

    pub async fn pointer_ungrab(&self, time: u32) -> Result<(), GdkNativeDesktopError> { self.ungrab_devices(true, time).await }
    pub async fn keyboard_ungrab(&self, time: u32) -> Result<(), GdkNativeDesktopError> { self.ungrab_devices(false, time).await }

    async fn ungrab_devices(&self, pointer: bool, time: u32) -> Result<(), GdkNativeDesktopError> {
        self.ensure_open()?;
        for seat in self.list_seats() {
            self.ensure_open()?;
            if let Some(dev) = if pointer { seat.get_pointer() } else { seat.get_keyboard() } {
                drop(dev.ungrab_async(time).await);
            }
        }
        Ok(())
    }

    pub(crate) fn pop_queued_observed_event(&self) -> Option<Rc<crate::x11::X11ObservedMessage>> { self.0.events.borrow_mut().pop_front() }
    pub(crate) fn peek_queued_observed_event(&self) -> Option<Rc<crate::x11::X11ObservedMessage>> { self.0.events.borrow().front().cloned() }

    pub fn pop_queued_event(&self) -> Option<crate::x11::X11Event> {
        let obs = self.pop_queued_observed_event()?;
        match Rc::try_unwrap(obs) {
            Ok(msg) => match msg.into_message() { crate::x11::X11ServerMessage::Event(e) => Some(e), _ => None },
            Err(msg) => observed_event(&msg),
        }
    }

    pub(crate) fn peek_queued_event(&self) -> Option<crate::x11::X11Event> {
        let obs = self.peek_queued_observed_event()?;
        observed_event(&obs)
    }

    fn ingest_observed_messages(
        &self,
        messages: Vec<crate::x11::X11ObservedMessage>,
        failure: Option<&std::sync::Arc<crate::x11::X11Error>>,
    ) -> Vec<crate::x11::X11ServerMessage> {
        let (mut other, mut published) = (Vec::new(), Vec::new());
        for message in messages {
            if matches!(message.message(), crate::x11::X11ServerMessage::Event(_)) {
                let message = Rc::new(message);
                self.0.events.borrow_mut().push_back(message.clone());
                published.push(message);
            } else { other.push(message.into_message()); }
        }
        for message in &published {
            if let crate::x11::X11ServerMessage::Event(event) = message.message() {
                self.observe_native_mapping(event);
                self.program().show_native_event(event);
                self.0.native_filters.emit(event);
            }
        }
        if failure.is_some() { self.close_observed(true); }
        other
    }

    pub async fn has_pending(&self) -> Result<bool, GdkNativeDesktopError> {
        self.refresh_native_keymap().await;
        if self.0.worker.is_event_push_active() {
            if self.0.events.borrow().is_empty() {
                let (messages, failure, _) = self.0.worker.drain_pushed_events(None);
                if !messages.is_empty() || failure.is_some() {
                    let other = self.ingest_observed_messages(messages, failure.as_ref());
                    self.0.protocol_messages.borrow_mut().extend(other);
                    if failure.is_some() { return Err(closed_error()); }
                    self.refresh_native_keymap().await;
                }
            }
            return Ok(!self.0.events.borrow().is_empty());
        }
        while self.0.events.borrow().is_empty() {
            let poll = self.poll_events(crate::x11_worker::MAX_X11_WORKER_POLL_MESSAGES).await?;
            self.0.protocol_messages.borrow_mut().extend(poll.other_messages);
            if poll.failure.is_some() { return Err(closed_error()); }
            self.refresh_native_keymap().await;
            if poll.stop == crate::x11_worker::X11MessagePollStop::NoCompleteMessage { break; }
        }
        Ok(!self.0.events.borrow().is_empty())
    }

    pub async fn poll_events(&self, maximum: usize) -> Result<GdkNativeEventPoll, GdkNativeDesktopError> {
        if maximum == 0 || maximum > crate::x11_worker::MAX_X11_WORKER_POLL_MESSAGES {
            return Err(err_new(ErrorKind::Overflow, "gdk native desktop: capacity"));
        }
        if self.0.worker.is_event_push_active() {
            self.ensure_open()?;
            let (messages, failure, has_more) = self.0.worker.drain_pushed_events(Some(maximum));
            let stop = if failure.is_some() {
                crate::x11_worker::X11MessagePollStop::Failed
            } else if has_more || messages.len() == maximum {
                crate::x11_worker::X11MessagePollStop::MessageLimit
            } else {
                crate::x11_worker::X11MessagePollStop::NoCompleteMessage
            };
            let other = self.ingest_observed_messages(messages, failure.as_ref());
            if failure.is_none() && other.is_empty() { self.refresh_native_keymap().await; }
            return Ok(GdkNativeEventPoll { other_messages: other, failure, stop });
        }
        if self.0.event_poll_active.replace(true) {
            return Err(err_new(ErrorKind::Busy, "gdk native desktop: event poll busy"));
        }
        let mut guard = NativeEventPollGuard { display: &self.0, pending: self.0.pending_event_poll.borrow_mut().take() };
        match &guard.pending {
            Some(p) if p.maximum > maximum => return Err(err_msg(ErrorKind::InvalidArgument, format!("gdk native desktop: event poll pending (maximum={:?})", p.maximum))),
            Some(_) => {}
            None => {
                self.ensure_open()?;
                let future = self.0.worker.submit(crate::x11_worker::X11Operation::PollObservedMessages { maximum }).map_err(|e| nd_worker(e.error))?;
                guard.pending = Some(NativePendingEventPoll { maximum, future });
            }
        }
        let result = (&mut guard.pending.as_mut().expect("owned native poll").future).await;
        guard.pending = None;
        drop(guard);
        let crate::x11_worker::X11OperationResult::ObservedMessagesPolled(report) = result.map_err(nd_worker)? else {
            return Err(nd_wrong());
        };
        let other = self.ingest_observed_messages(report.messages, report.failure.as_ref());
        if report.failure.is_none() && other.is_empty() { self.refresh_native_keymap().await; }
        Ok(GdkNativeEventPoll { other_messages: other, failure: report.failure, stop: report.stop })
    }

    pub async fn refresh_outputs(&self, options: crate::x11::outputs::X11OutputOptions) -> Result<(), GdkNativeDesktopError> {
        self.0.identity.ensure_open().map_err(nd_desktop)?;
        let generation = self.0.generation.get() + 1;
        self.0.generation.set(generation);
        let superseded = || self.is_closed() || self.0.generation.get() != generation;
        let screens = self.screens();
        let mut observations = Vec::new();
        for screen in &screens { observations.push(self.observe_screen_monitors(screen, &options).await?); }
        if superseded() { return Err(nd_stale()); }
        let old = self.0.monitors.borrow().clone();
        let old_sizes: Vec<_> = screens.iter().map(GdkNativeScreen::bounding_size).collect();
        let (mut kept, mut changes, mut screen_changes) = (Vec::new(), Vec::new(), Vec::new());
        for (screen, obs) in screens.iter().zip(observations) {
            let index = screen.get_number() as usize;
            let mut monitors_changed = false;
            for (output, snapshot) in obs.monitors {
                let known = old.iter().find(|m| m.0.output == output && m.0.snapshot.borrow().plug_name == snapshot.plug_name);
                match known {
                    Some(m) => {
                        let prev = m.snapshot();
                        if prev != snapshot {
                            monitors_changed |= prev.geometry != snapshot.geometry || prev.width_mm != snapshot.width_mm
                                || prev.height_mm != snapshot.height_mm || prev.primary != snapshot.primary;
                            changes.push(MonitorArrival::Changed(m.clone(), snapshot));
                        }
                        kept.push(m.clone());
                    }
                    None => {
                        let m = GdkMonitor(Rc::new(NativeMonitorInner {
                            display: self.identity(), output, screen: index, snapshot: RefCell::new(snapshot),
                            valid: Cell::new(true), invalidated: crate::signal::Signal::new(), changed: crate::signal::Signal::new(),
                        }));
                        changes.push(MonitorArrival::Added(m));
                        monitors_changed = true;
                    }
                }
            }
            let removed_here = old.iter().any(|m| m.0.screen == index && !kept.iter().any(|k| k.same_monitor(m)));
            screen_changes.push((screen.clone(), monitors_changed || removed_here, obs.millimeters, obs.composited));
        }
        let deliver = |emit: &dyn Fn()| if superseded() { Err(nd_stale()) } else { emit(); Ok(()) };
        let mut added = Vec::new();
        for change in changes {
            match change {
                MonitorArrival::Changed(m, snap) => {
                    *m.0.snapshot.borrow_mut() = snap.clone();
                    deliver(&|| m.0.changed.emit(&snap))?;
                }
                MonitorArrival::Added(m) => {
                    self.0.monitors.borrow_mut().push(m.clone());
                    added.push(m);
                }
            }
        }
        if superseded() { return Err(nd_stale()); }
        let listed = self.0.monitors.borrow().clone();
        for m in listed.iter().rev() {
            if added.iter().any(|n| n.same_monitor(m)) {
                deliver(&|| self.0.monitor_added.emit(m))?;
            } else if !kept.iter().any(|k| k.same_monitor(m)) {
                self.0.monitors.borrow_mut().retain(|l| !l.same_monitor(m));
                m.0.valid.set(false);
                deliver(&|| self.0.monitor_removed.emit(m))?;
                deliver(&|| m.0.invalidated.emit(m))?;
            }
        }
        let notifications: Vec<_> = screen_changes.into_iter().zip(old_sizes).map(|((screen, mc, mm, comp), old_sz)| {
            if let Some(mm) = mm { screen.0.physical_mm.set(mm); }
            let resized = screen.bounding_size() != old_sz;
            let comp_changed = screen.0.composited.replace(comp) != comp;
            (screen, mc, resized, comp_changed)
        }).collect();
        for (screen, mc, resized, cc) in notifications {
            for (changed, sig) in [(mc, &screen.0.monitors_changed), (resized, &screen.0.size_changed), (cc, &screen.0.composited_changed)] {
                deliver(&|| if changed { sig.emit(&screen); })?;
            }
        }
        if superseded() { return Err(nd_stale()); }
        *self.0.output_options.borrow_mut() = options;
        if let Some(registry) = self.native_window_registry() {
            registry.refresh_output_scales().await.map_err(|e| err_msg(ErrorKind::Native, format!("gdk native desktop: window: {:?}", Box::new(e))))?;
        }
        Ok(())
    }

    pub async fn watch_output_changes(&self) -> Result<(), GdkNativeDesktopError> {
        use crate::x11_worker::{X11Operation as O, X11OperationResult as R};
        self.ensure_open()?;
        let watch = match self.submit(O::CurrentOutputWatch).await? {
            R::OutputWatchCurrent(Some(w)) => w,
            R::OutputWatchCurrent(None) => match self.submit(O::WatchOutputs).await? {
                R::OutputWatchInstalled(w) => w, _ => return Err(nd_wrong()),
            },
            _ => return Err(nd_wrong()),
        };
        self.0.output_watch.set(Some(watch));
        Ok(())
    }

    async fn watch_new_settings_manager(&self) -> Result<(), GdkNativeDesktopError> {
        let Some(watch) = self.0.output_watch.get() else { return Ok(()); };
        let removed = self.0.worker.submit(crate::x11_worker::X11Operation::UnwatchOutputs(watch)).map_err(|e| nd_worker(e.error))?.await;
        if removed.is_ok() { self.watch_output_changes().await } else { Ok(()) }
    }

    async fn observe_screen_monitors(&self, screen: &GdkNativeScreen, options: &crate::x11::outputs::X11OutputOptions) -> Result<ScreenMonitorObservation, GdkNativeDesktopError> {
        let index = screen.get_number() as usize;
        let outputs = match self.submit(crate::x11_worker::X11Operation::DiscoverOutputsOnScreen { screen: index, options: options.clone() }).await {
            Ok(crate::x11_worker::X11OperationResult::OutputsDiscovered(o)) => Some(o),
            Ok(_) => return Err(nd_wrong()),
            Err(ref e) if e.is(ErrorKind::Unsupported) => None,
            Err(e) => return Err(e),
        };
        if let Some(o) = &outputs {
            if !o.stable_topology || o.root != screen.get_root_window() { return Err(nd_stale()); }
        }
        let crate::x11::X11DesktopResult::Geometry(geom_obs) = self.execute(crate::x11::X11DesktopOperation::RootGeometry { screen: index }).await? else {
            return Err(nd_wrong());
        };
        let geometry = geom_obs.geometry;
        screen.0.geometry.set(geometry);
        let root = screen.get_root_window();
        let workarea = if self.window_manager_supports(root, b"_NET_WORKAREA").await? { self.root_workarea(root).await? } else { None };
        let cm_name = crate::x11::X11AtomName::new(format!("_NET_WM_CM_S{index}").into_bytes()).map_err(nd_native)?;
        let crate::x11::X11DesktopResult::SelectionOwner(cm_owner) = self.execute(crate::x11::X11DesktopOperation::SelectionOwner { name: cm_name }).await? else {
            return Err(nd_wrong());
        };
        let scale = screen.default_scale();
        let mut monitors = match &outputs { Some(o) => randr_monitors(o, scale)?, None => Vec::new() };
        if monitors.is_empty() {
            let (width_mm, height_mm) = screen.0.physical_mm.get();
            let bounds = crate::geometry::PixelRect::new(i64::from(geometry.x), i64::from(geometry.y), u32::from(geometry.width), u32::from(geometry.height)).map_err(|_| nd_wrong())?;
            monitors.push((crate::x11::outputs::X11OutputId::whole_screen(root), GdkMonitorSnapshot {
                native_bounds: bounds, native_workarea: bounds,
                geometry: GdkMonitorGeometry::from_native(bounds, scale), workarea: GdkMonitorGeometry::from_native(bounds, scale),
                width_mm: u32::from(width_mm), height_mm: u32::from(height_mm), manufacturer: None, model: None,
                refresh_rate_millihz: 0, scale: options.default_scale, subpixel: GdkSubpixelLayout::Unknown, primary: true, plug_name: String::new(),
            }));
        }
        if !monitors.iter().any(|(_, s)| s.primary) { if let Some((_, first)) = monitors.first_mut() { first.primary = true; } }
        const OUTPUT_WORKAREAS_PROPERTY: &[u8] = b"_HEXTK_OUTPUT_WORKAREAS";
        let per_output = if self.window_manager_supports(root, OUTPUT_WORKAREAS_PROPERTY).await? {
            ignore_invalid_prop(self.property_words(Some(root), OUTPUT_WORKAREAS_PROPERTY, EWMH_CARDINAL_TYPE).await)?.unwrap_or_default()
        } else { Vec::new() };
        let wire_rect = |w: &[u32]| crate::geometry::PixelRect::new(i64::from(w[0] as i32), i64::from(w[1] as i32), w[2], w[3]).ok();
        let published_workarea = |words: &[u32], bounds: crate::geometry::PixelRect| -> Option<crate::geometry::PixelRect> {
            if words.first() != Some(&1) || !(words.len() - 1).is_multiple_of(8) || (words.len() - 1) / 8 > crate::x11::outputs::MAX_X11_OUTPUTS {
                return None;
            }
            let mut found = None;
            for rec in words[1..].chunks_exact(8) {
                let (out, area) = (wire_rect(&rec[..4])?, wire_rect(&rec[4..])?);
                if out.intersection(area) != Some(area) || area.is_empty() { return None; }
                if out == bounds { if found.is_some() { return None; } found = Some(area); }
            }
            found
        };
        for (_, snap) in &mut monitors {
            if let Some(area) = published_workarea(&per_output, snap.native_bounds) {
                snap.native_workarea = area;
                snap.workarea = GdkMonitorGeometry::from_native(area, snap.scale);
            } else if let Some(area) = workarea.filter(|_| snap.primary).and_then(|a| snap.native_bounds.intersection(a)) {
                snap.native_workarea = area;
                snap.workarea = GdkMonitorGeometry::from_native(area, snap.scale);
            }
        }
        Ok(ScreenMonitorObservation {
            monitors, millimeters: outputs.as_ref().and_then(|o| o.screen_millimeters), composited: cm_owner.is_some(),
        })
    }

    async fn root_workarea(&self, root: crate::x11::X11PeerWindow) -> Result<Option<crate::geometry::PixelRect>, GdkNativeDesktopError> {
        let desktop = ignore_invalid_prop(self.property_words(Some(root), b"_NET_CURRENT_DESKTOP", EWMH_CARDINAL_TYPE).await)?
            .and_then(|w| w.first().copied()).unwrap_or(0) as usize;
        let Some(words) = ignore_invalid_prop(self.property_words(Some(root), b"_NET_WORKAREA", EWMH_CARDINAL_TYPE).await)? else {
            return Ok(None);
        };
        let fields = desktop.checked_mul(EWMH_WORKAREA_WORDS).and_then(|o| words.get(o..o + EWMH_WORKAREA_WORDS));
        Ok(fields.and_then(|f| crate::geometry::PixelRect::new(i64::from(f[0] as i32), i64::from(f[1] as i32), f[2], f[3]).ok()))
    }

    pub async fn window_manager_supports(&self, root: crate::x11::X11PeerWindow, hint: &[u8]) -> Result<bool, GdkNativeDesktopError> {
        const CHECK: &[u8] = b"_NET_SUPPORTING_WM_CHECK";
        let Some(check) = ignore_invalid_prop(self.property_words(Some(root), CHECK, EWMH_WINDOW_TYPE).await)?
            .and_then(|w| w.first().copied()).filter(|&w| w != 0) else { return Ok(false); };
        let crate::x11::X11DesktopResult::PeerWindow(peer) = self.execute(crate::x11::X11DesktopOperation::PeerWindow { id: check }).await? else {
            return Err(nd_wrong());
        };
        let Ok(own) = ignore_invalid_prop(self.property_words(Some(peer), CHECK, EWMH_WINDOW_TYPE).await) else { return Ok(false); };
        if own.and_then(|w| w.first().copied()) != Some(check) { return Ok(false); }
        let name = crate::x11::X11AtomName::new(hint.to_vec()).map_err(nd_native)?;
        let crate::x11_worker::X11OperationResult::AtomInterned(atom) = self.submit(crate::x11_worker::X11Operation::InternAtom { name, only_if_exists: true }).await? else {
            return Err(nd_wrong());
        };
        let Some(atom) = atom else { return Ok(false); };
        let supported = ignore_invalid_prop(self.property_words(Some(root), b"_NET_SUPPORTED", EWMH_ATOM_TYPE).await)?;
        Ok(supported.is_some_and(|atoms| atoms.contains(&atom.id())))
    }

    crate::signal_methods! {
        pub connect connect_monitor_added(&GdkMonitor) => [0.monitor_added];
        pub connect connect_monitor_removed(&GdkMonitor) => [0.monitor_removed];
        pub connect connect_closed(&bool) => [0.closed];
    }
    pub fn add_native_filter(&self, cb: impl Fn(&crate::x11::X11Event) + 'static) -> crate::signal::HandlerId { self.0.native_filters.connect(cb) }
    pub fn remove_native_filter(&self, handler: crate::signal::HandlerId) -> bool { self.0.native_filters.disconnect(handler) }
    pub fn disconnect(&self, handler: crate::signal::HandlerId) -> bool {
        self.0.monitor_added.disconnect(handler) || self.0.monitor_removed.disconnect(handler)
            || self.0.closed.disconnect(handler) || self.0.seat_added.disconnect(handler)
            || self.0.seat_removed.disconnect(handler) || self.0.opened.disconnect(handler)
            || self.0.opened_after.disconnect(handler)
    }

    pub async fn native_operation(&self, op: crate::x11::X11NativeDesktopOperation) -> Result<crate::x11::X11NativeDesktopResult, GdkNativeDesktopError> {
        match self.execute(crate::x11::X11DesktopOperation::Native(op)).await? {
            crate::x11::X11DesktopResult::Native(r) => Ok(r), _ => Err(nd_wrong()),
        }
    }

    pub(crate) async fn extension_version(&self, ext: crate::x11::X11NativeExtension) -> Result<Option<crate::x11::X11NativeVersion>, GdkNativeDesktopError> {
        match self.native_operation(crate::x11::X11NativeDesktopOperation::Version(ext)).await? {
            crate::x11::X11NativeDesktopResult::Version(v) => Ok(v), _ => Err(nd_wrong()),
        }
    }

    async fn version_at_least(&self, ext: crate::x11::X11NativeExtension, min: (u32, u32)) -> Result<bool, GdkNativeDesktopError> {
        Ok(self.extension_version(ext).await?.is_some_and(|v| (v.major, v.minor) >= min))
    }

    async fn native_property(&self, op: crate::x11::X11NativeDesktopOperation) -> Result<crate::x11::X11PropertyReply, GdkNativeDesktopError> {
        match self.native_operation(op).await? { crate::x11::X11NativeDesktopResult::Property(p) => Ok(p), _ => Err(nd_wrong()) }
    }

    pub(crate) async fn property_delete(&self, window: crate::x11::X11PeerWindow, property: crate::x11::X11Atom) -> Result<crate::x11::X11Request, GdkNativeDesktopError> {
        self.native_sent(crate::x11::X11NativeDesktopOperation::PropertyDelete { window, property }).await
    }

    async fn native_sent(&self, op: crate::x11::X11NativeDesktopOperation) -> Result<crate::x11::X11Request, GdkNativeDesktopError> {
        match self.native_operation(op).await? { crate::x11::X11NativeDesktopResult::Sent(r) => Ok(r), _ => Err(nd_wrong()) }
    }

    pub(crate) async fn selection_owner_set(&self, selection: crate::x11::X11Atom, window: Option<crate::x11::X11Window>, time: u32) -> Result<crate::x11::X11SelectionOwner, GdkNativeDesktopError> {
        match self.native_operation(crate::x11::X11NativeDesktopOperation::SelectionOwnerSet { selection, window, time }).await? {
            crate::x11::X11NativeDesktopResult::SelectionOwner(owner) => {
                let mut owners = self.0.selection_owners.borrow_mut();
                owners.retain(|(atom, _)| *atom != selection.id());
                if let Some(w) = window { owners.push((selection.id(), w.id())); }
                Ok(owner)
            }
            _ => Err(nd_wrong()),
        }
    }

    pub(crate) async fn selection_convert(&self, window: crate::x11::X11Window, selection: crate::x11::X11Atom, target: crate::x11::X11Atom, time: u32) -> Result<crate::x11::X11Request, GdkNativeDesktopError> {
        self.native_sent(crate::x11::X11NativeDesktopOperation::SelectionConvert { window, selection, target, time }).await
    }

    pub(crate) async fn selection_property_get(&self, window: crate::x11::X11Window) -> Result<crate::x11::X11PropertyReply, GdkNativeDesktopError> {
        self.native_property(crate::x11::X11NativeDesktopOperation::SelectionPropertyGet { window }).await
    }

    pub(crate) async fn request_selection_notification(&self, listener: crate::x11::X11Window, selection: crate::x11::X11Atom) -> Result<crate::x11::X11Request, GdkNativeDesktopError> {
        self.native_sent(crate::x11::X11NativeDesktopOperation::SelectionWatch { window: listener, selection }).await
    }

    pub(crate) fn cached_keymap(&self) -> Option<crate::gdk_keymap::GdkKeymap> { self.0.keymap.borrow().clone() }
    pub(crate) fn publish_keymap(&self, value: crate::gdk_keymap::GdkKeymap) -> crate::gdk_keymap::GdkKeymap {
        self.0.keymap.borrow_mut().get_or_insert(value).clone()
    }

    pub(crate) async fn notify_startup_complete(&self, identifier: &str) -> Result<(), GdkNativeDesktopError> {
        match self.native_operation(crate::x11::X11NativeDesktopOperation::StartupComplete { identifier: identifier.to_owned() }).await? {
            crate::x11::X11NativeDesktopResult::Done => Ok(()), _ => Err(nd_wrong()),
        }
    }

    pub fn set_initial_startup_id(&self, identifier: Option<&str>) -> Result<(), GdkNativeDesktopError> {
        self.ensure_open()?;
        if identifier.is_some_and(|id| id.is_empty() || id.contains('\0')) {
            return Err(err_new(ErrorKind::InvalidText, "gdk native desktop: invalid property"));
        }
        *self.0.startup_id.borrow_mut() = identifier.map(Rc::from);
        Ok(())
    }

    pub(crate) async fn complete_initial_startup(&self) -> Result<(), GdkNativeDesktopError> {
        let Some(identifier) = self.0.startup_id.borrow().clone() else { return Ok(()); };
        self.notify_startup_complete(&identifier).await?;
        let mut current = self.0.startup_id.borrow_mut();
        if current.as_ref().is_some_and(|c| Rc::ptr_eq(c, &identifier)) { current.take(); }
        Ok(())
    }

    pub(crate) fn native_core_pointer(&self) -> crate::gdk_device::GdkDevice { self.0.core_pointer.clone() }
    pub(crate) fn native_core_keyboard(&self) -> crate::gdk_device::GdkDevice { self.0.core_keyboard.clone() }
    pub(crate) fn get_device_manager(&self) -> crate::gdk_device::GdkDeviceManager { self.0.devices.clone() }
    pub fn get_default_seat(&self) -> Option<crate::gdk_device::GdkSeat> { self.0.seats.borrow().first().cloned() }
    pub(crate) fn list_seats(&self) -> Vec<crate::gdk_device::GdkSeat> { self.0.seats.borrow().clone() }

    pub fn list_devices(&self) -> Vec<crate::gdk_device::GdkDevice> {
        let Some(seat) = self.get_default_seat() else { return Vec::new(); };
        let mut devices: Vec<_> = seat.get_pointer().into_iter().collect();
        devices.extend(seat.get_slaves(crate::gdk_device::GdkSeatCapabilities::ALL_POINTING));
        devices
    }

    pub(crate) fn add_seat(&self, seat: crate::gdk_device::GdkSeat) -> Result<(), GdkNativeDesktopError> {
        self.identity().ensure_open().map_err(nd_desktop)?;
        if seat.get_display() != self.identity() { return Err(mismatch_error()); }
        {
            let mut seats = self.0.seats.borrow_mut();
            if seats.iter().any(|c| c == &seat || c.id() == seat.id()) {
                return Err(nd_device(err_new(ErrorKind::InvalidArgument, "gdk device: invalid hierarchy")));
            }
            seats.push(seat.clone());
        }
        self.0.seat_added.emit(&seat);
        Ok(())
    }

    pub(crate) fn remove_seat(&self, seat: &crate::gdk_device::GdkSeat) -> Result<bool, GdkNativeDesktopError> {
        self.identity().ensure_open().map_err(nd_desktop)?;
        let removed = {
            let mut seats = self.0.seats.borrow_mut();
            seats.iter().position(|c| c == seat).map(|i| seats.remove(i))
        };
        if let Some(ref r) = removed { self.0.seat_removed.emit(r); }
        Ok(removed.is_some())
    }

    crate::signal_methods! {
        pub connect connect_seat_added(&crate::gdk_device::GdkSeat) => [0.seat_added];
        pub connect connect_seat_removed(&crate::gdk_device::GdkSeat) => [0.seat_removed];
        pub connect connect_opened(&GdkNativeDisplay) => [0.opened];
        pub connect connect_opened_after(&GdkNativeDisplay) => [0.opened_after];
    }

    pub(crate) async fn query_peer_pointer(&self, window: crate::x11::X11PeerWindow) -> Result<crate::x11::X11PointerObservation, GdkNativeDesktopError> {
        match self.execute(crate::x11::X11DesktopOperation::PeerPointer { window }).await? {
            crate::x11::X11DesktopResult::Pointer(p) => Ok(p), _ => Err(nd_wrong()),
        }
    }
}

fn ignore_invalid_prop(res: Result<Option<Vec<u32>>, GdkNativeDesktopError>) -> Result<Option<Vec<u32>>, GdkNativeDesktopError> {
    match res {
        Err(ref e) if e.is(ErrorKind::InvalidProperty) || e.has_tag("gdk native desktop: invalid property") => Ok(None),
        other => other,
    }
}

fn observed_event(message: &crate::x11::X11ObservedMessage) -> Option<crate::x11::X11Event> {
    match message.message() { crate::x11::X11ServerMessage::Event(e) => Some(e.clone()), _ => None }
}

async fn native_desktop_operation(worker: &crate::x11_worker::X11Worker, op: crate::x11::X11DesktopOperation) -> Result<crate::x11::X11DesktopResult, GdkNativeDesktopError> {
    match native_submit(worker, crate::x11_worker::X11Operation::Desktop(op)).await? {
        crate::x11_worker::X11OperationResult::Desktop(r) => Ok(r), _ => Err(nd_wrong()),
    }
}

fn native_screen_name(display: &str, screen: usize) -> String {
    let base = display.rsplit_once('.').filter(|(_, s)| s.bytes().all(|b| b.is_ascii_digit())).map_or(display, |(b, _)| b);
    format!("{base}.{screen}")
}

fn monitor_distance(rect: GdkMonitorGeometry, x: f64, y: f64) -> f64 {
    let axis = |p: f64, s: f64, l: f64| if p < s { s - p } else if s + l <= p { p - (s + l) + 1.0 } else { 0.0 };
    axis(x, rect.x, rect.width) + axis(y, rect.y, rect.height)
}

fn nearest_monitor(monitors: &[GdkMonitor], x: f64, y: f64) -> Option<GdkMonitor> {
    if !x.is_finite() || !y.is_finite() { return None; }
    monitors.iter().min_by(|a, b| monitor_distance(a.get_geometry(), x, y).total_cmp(&monitor_distance(b.get_geometry(), x, y))).cloned()
}

pub struct GdkNativeEventPoll {
    pub other_messages: Vec<crate::x11::X11ServerMessage>,
    pub failure: Option<std::sync::Arc<crate::x11::X11Error>>,
    pub stop: crate::x11_worker::X11MessagePollStop,
}

struct NativePendingEventPoll { maximum: usize, future: crate::x11_worker::X11OperationFuture }
struct NativeEventPollGuard<'a> { display: &'a NativeDesktopInner, pending: Option<NativePendingEventPoll> }
impl Drop for NativeEventPollGuard<'_> {
    fn drop(&mut self) {
        if let Some(p) = self.pending.take() { if !self.display.identity.is_closed() { self.display.pending_event_poll.replace(Some(p)); } }
        self.display.event_poll_active.set(false);
    }
}

struct NativeDisplayManagerInner {
    program: crate::gdk_program::GdkProgram,
    initialization: RefCell<Option<crate::gdk_program::WeakGdkInitialization>>,
    displays: RefCell<Vec<GdkNativeDisplay>>,
    default: RefCell<Option<GdkNativeDisplay>>,
    opened: crate::signal::Signal<GdkNativeDisplay>,
    changed: crate::signal::Signal<Option<GdkNativeDisplay>>,
    events: crate::gdk_event::GdkEventQueues,
    event_context: RefCell<Option<crate::context::WeakMainContext>>,
}

#[derive(Clone)]
pub struct GdkNativeDisplayManager(Rc<NativeDisplayManagerInner>);
impl Default for GdkNativeDisplayManager { fn default() -> Self { Self::new() } }

impl GdkNativeDisplayManager {
    pub fn new() -> Self { Self::with_program(crate::gdk_program::GdkProgram::default()) }
    pub(crate) fn with_program(program: crate::gdk_program::GdkProgram) -> Self {
        Self(Rc::new(NativeDisplayManagerInner {
            program, initialization: RefCell::new(None), displays: RefCell::new(Vec::new()),
            default: RefCell::new(None), opened: crate::signal::Signal::new(),
            changed: crate::signal::Signal::new(), events: crate::gdk_event::GdkEventQueues::new(),
            event_context: RefCell::new(None),
        }))
    }

    pub fn attach_event_context(&self, context: &crate::context::MainContext) -> bool {
        if let Some(cur) = self.0.event_context.borrow().as_ref().and_then(crate::context::WeakMainContext::upgrade) {
            return cur.shares_context(context);
        }
        self.0.event_context.replace(Some(context.downgrade()));
        for d in self.list_displays() { self.spawn_event_source(context, &d); }
        true
    }

    fn spawn_event_source(&self, context: &crate::context::MainContext, display: &GdkNativeDisplay) {
        display.worker().enable_event_push();
        let state = Rc::new(EventSourceState {
            display: display.identity(), queues: self.0.events.downgrade(), context: context.downgrade(),
            dispatch_scheduled: Cell::new(false), source: RefCell::new(None),
        });
        context.spawn_local(GdkEventSource { native: display.downgrade(), state });
    }

    pub fn get(&self) -> Self { self.clone() }
    pub(crate) fn initialization_authority(&self) -> Option<crate::gdk_program::GdkInitialization> {
        self.0.initialization.borrow().as_ref().and_then(crate::gdk_program::WeakGdkInitialization::upgrade)
    }
    pub(crate) fn register_initialization_authority(&self, init: crate::gdk_program::WeakGdkInitialization) {
        self.0.initialization.replace(Some(init));
    }
    pub fn program(&self) -> crate::gdk_program::GdkProgram { self.0.program.clone() }
    pub(crate) fn get_default_settings(&self) -> Result<Option<crate::settings::Settings>, ToolkitError> {
        self.get_default_display().map(|d| d.get_settings()).transpose()
    }
    pub fn get_default_display(&self) -> Option<GdkNativeDisplay> {
        self.0.default.borrow().clone().filter(|d| !d.is_closed())
    }
    pub fn get_default_screen(&self) -> Option<GdkNativeScreen> { self.get_default_display().map(|d| d.get_default_screen()) }
    pub(crate) fn list_displays(&self) -> Vec<GdkNativeDisplay> {
        self.0.displays.borrow().iter().filter(|d| !d.is_closed()).cloned().collect()
    }

    fn change_default_display(&self, next: Option<GdkNativeDisplay>) {
        drop(self.0.default.replace(next.clone()));
        self.0.changed.emit(&next);
    }

    pub async fn open_display(&self, name: &str, cookie: Option<crate::x11::X11Cookie>, timeout: std::time::Duration) -> Result<GdkNativeDisplay, GdkNativeDesktopError> {
        self.open_display_with_opening(name, cookie, timeout, &GdkDisplayOpening::new()).await
    }

    async fn finish_open(&self, worker: crate::x11_worker::X11Worker, identity: &GdkDisplay, opening: &GdkDisplayOpening) -> Result<GdkNativeDisplay, GdkNativeDesktopError> {
        let display = GdkNativeDisplay::from_worker_unpublished(worker, identity, opening, Some(&self.0.program)).await?;
        let _ = display.refresh_outputs(crate::x11::outputs::X11OutputOptions::default()).await;
        display.emit_opened(Some(self));
        Ok(display)
    }

    pub(crate) async fn open_display_with_opening(
        &self, name: &str, mut cookie: Option<crate::x11::X11Cookie>, timeout: std::time::Duration, opening: &GdkDisplayOpening,
    ) -> Result<GdkNativeDisplay, GdkNativeDesktopError> {
        opening.claim()?;
        let backends = self.0.program.prepare_opening().map_err(nd_program)?;
        let looks_like_x11 = name.contains(':') || name.starts_with("/tmp/.X11-unix/");
        #[cfg(target_os = "linux")]
        let x11_allowed = backends.contains(&crate::gdk_program::GdkBackendKind::X11);
        let missing_name = || nd_program(err_new(ErrorKind::Unavailable, "gdk program: missing display name"));
        let mut last_error: Option<GdkNativeDesktopError> = None;

        for (index, backend) in backends.iter().copied().enumerate() {
            let has_fallback = index + 1 < backends.len();
            match backend {
                crate::gdk_program::GdkBackendKind::Win32 => {
                    let win_name = if name.is_empty() { "win32".to_owned() } else { name.to_owned() };
                    match crate::x11_worker::X11Worker::with_win32(Some(win_name.clone())) {
                        Ok((worker, _)) => {
                            let identity = GdkDisplay::new(&win_name).map_err(nd_desktop)?;
                            return self.finish_open(worker, &identity, opening).await;
                        }
                        Err(err) => last_error = Some(nd_worker(err)),
                    }
                }
                crate::gdk_program::GdkBackendKind::Wayland => {
                    #[cfg(target_os = "linux")]
                    {
                        if looks_like_x11 && x11_allowed { continue; }
                        let wl_name = if !name.is_empty() && !looks_like_x11 { Some(name.to_owned()) }
                            else { std::env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty()) };
                        let Some(wl_name) = wl_name else {
                            if !has_fallback { return Err(missing_name()); }
                            continue;
                        };
                        match crate::x11_worker::X11Worker::with_wayland(Some(wl_name.clone())) {
                            Ok((worker, _)) => {
                                let identity = GdkDisplay::new(&wl_name).map_err(nd_desktop)?;
                                return self.finish_open(worker, &identity, opening).await;
                            }
                            Err(err) => last_error = Some(nd_worker(err)),
                        }
                    }
                    #[cfg(not(target_os = "linux"))]
                    if !has_fallback { return Err(nd_program(err_new(ErrorKind::Unavailable, "gdk program: no allowed backend"))); }
                }
                crate::gdk_program::GdkBackendKind::X11 => {
                    let x11_name = if !name.is_empty() && looks_like_x11 { name.to_owned() }
                        else if let Some(d) = std::env::var("DISPLAY").ok().filter(|s| !s.is_empty()) { d }
                        else if !name.is_empty() { name.to_owned() }
                        else { last_error = Some(missing_name()); continue; };
                    let address = match crate::x11::X11Display::parse(&x11_name) {
                        Ok(a) => a,
                        Err(e) => { last_error = Some(nd_native(e)); continue; }
                    };
                    let identity = GdkDisplay::new(&x11_name).map_err(nd_desktop)?;
                    let x11_cookie = cookie.take();
                    let worker = crate::x11_worker::X11Worker::with_factory(move || {
                        crate::x11::X11Connection::connect(address, x11_cookie.as_ref(), timeout)
                    }).map_err(nd_worker)?;
                    match self.finish_open(worker, &identity, opening).await {
                        Ok(display) => return Ok(display),
                        Err(err) => last_error = Some(err),
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(missing_name))
    }

    fn register_opened(&self, display: &GdkNativeDisplay) {
        if display.is_closed() { return; }
        self.0.displays.borrow_mut().retain(|d| !d.is_closed());
        if self.0.displays.borrow().is_empty() { self.change_default_display(Some(display.clone())); }
        if display.is_closed() { return; }
        self.0.displays.borrow_mut().insert(0, display.clone());
        display.0.manager.replace(Some(Rc::downgrade(&self.0)));
        let poller = GdkNativeEventPoller { display: display.downgrade(), queues: self.0.events.downgrade() };
        display.0.event_queues.replace(Some(self.0.events.downgrade()));
        drop(self.0.events.add_display(display.identity(), Some(Rc::new(poller))));
        for event in std::mem::take(&mut *display.0.synthesized_pending.borrow_mut()) {
            drop(self.0.events.push_native(&display.identity(), event));
        }
        if let Some(ctx) = self.0.event_context.borrow().as_ref().and_then(crate::context::WeakMainContext::upgrade) {
            self.spawn_event_source(&ctx, display);
        }
        self.0.opened.emit(display);
    }

    fn remove_display(&self, display: &GdkNativeDisplay) {
        self.0.displays.borrow_mut().retain(|c| !Rc::ptr_eq(&c.0, &display.0));
        if self.0.default.borrow().as_ref().is_some_and(|cur| Rc::ptr_eq(&cur.0, &display.0)) {
            self.change_default_display(self.list_displays().into_iter().next());
        }
    }

    crate::signal_methods! {
        pub connect connect_display_opened(&GdkNativeDisplay) => [0.opened];
        pub connect connect_default_changed(&Option<GdkNativeDisplay>) => [0.changed];
    }
    pub fn disconnect(&self, handler: crate::signal::HandlerId) -> bool {
        self.0.opened.disconnect(handler) || self.0.changed.disconnect(handler)
    }
    fn require_default_display(&self) -> Result<GdkNativeDisplay, GdkNativeDesktopError> {
        self.get_default_display().ok_or_else(nd_stale)
    }
    pub fn get_display(&self) -> Option<String> { self.get_default_display().map(|d| d.get_name().to_owned()) }
    pub fn event_queues(&self) -> crate::gdk_event::GdkEventQueues { self.0.events.clone() }
    pub async fn flush(&self) -> Result<(), GdkNativeDesktopError> { self.require_default_display()?.flush().await }
    pub async fn keyboard_ungrab(&self, time: u32) -> Result<(), GdkNativeDesktopError> { self.require_default_display()?.keyboard_ungrab(time).await }
    pub async fn pointer_ungrab(&self, time: u32) -> Result<(), GdkNativeDesktopError> { self.require_default_display()?.pointer_ungrab(time).await }
}

impl Drop for NativeDesktopInner {
    fn drop(&mut self) {
        if let Some(h) = self.device_cleanup.take() { self.devices.disconnect(h); }
        self.identity.close();
        self.worker.request_shutdown();
        for m in self.monitors.get_mut().iter() { m.0.valid.set(false); }
    }
}

const NATIVE_CORE_SEAT_ID: u64 = 1;
const CORE_POINTER_NAME: &str = "Core Pointer";
const CORE_KEYBOARD_NAME: &str = "Core Keyboard";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdkClickPolicy { pub time_ms: u32, pub distance: u32 }

pub(crate) struct GdkClickSettingsBinding {
    display: Weak<DisplayInner>, settings: crate::settings::Settings,
    handler: crate::signal::HandlerId, identity: OwnerId,
}
impl Drop for GdkClickSettingsBinding {
    fn drop(&mut self) {
        self.settings.disconnect(self.handler);
        if let Some(d) = self.display.upgrade() {
            if d.click_settings.get() == Some(self.identity) { d.click_settings.set(None); }
        }
    }
}

impl GdkDisplay {
    pub(crate) fn double_click_policy(&self) -> GdkClickPolicy {
        GdkClickPolicy { time_ms: self.0.click_time.get(), distance: self.0.click_distance.get() }
    }

    pub(crate) fn bind_click_settings(&self, settings: &crate::settings::Settings) -> Result<GdkClickSettingsBinding, ToolkitError> {
        use crate::settings::SettingValue;
        self.ensure_open().map_err(|_| ToolkitError::new(ErrorDomain::Settings, ErrorKind::Unavailable, "settings: screen closed"))?;
        let bad = || ToolkitError::new(ErrorDomain::Settings, ErrorKind::InvalidArgument, "settings: invalid value");
        if settings.screen().display() != self { return Err(bad()); }
        let integer = |name| match settings.get(name)? {
            SettingValue::Integer(v) => u32::try_from(v).map_err(|_| bad()),
            _ => Err(bad()),
        };
        let (time, distance) = (integer("gtk-double-click-time")?, integer("gtk-double-click-distance")?);
        let identity = OwnerId::new();
        let weak = Rc::downgrade(&self.0);
        let handler = settings.connect_changed(move |event| {
            let Some(d) = weak.upgrade() else { return; };
            if d.closed.get() || d.click_settings.get() != Some(identity) { return; }
            let SettingValue::Integer(v) = &event.current.value else { return; };
            let Ok(v) = u32::try_from(*v) else { return; };
            match event.name.as_str() {
                "gtk-double-click-time" => d.click_time.set(v),
                "gtk-double-click-distance" => d.click_distance.set(v),
                _ => {}
            }
        });
        self.0.click_settings.set(Some(identity));
        self.0.click_time.set(time);
        self.0.click_distance.set(distance);
        Ok(GdkClickSettingsBinding { display: Rc::downgrade(&self.0), settings: settings.clone(), handler, identity })
    }

    pub(crate) fn native_click_event(&self, event: &crate::gdk_event::GdkEvent) -> Result<Option<crate::gdk_event::GdkEvent>, ToolkitError> {
        if self.is_closed() { return Err(err_new(ErrorKind::Unavailable, "gdk event: display closed")); }
        self.0.clicks.borrow_mut().observe(self, event, self.double_click_policy())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GdkDeviceGrabSnapshot {
    pub window: Option<u64>, pub owner_events: bool, pub time: u32,
    pub grab_request: Option<crate::x11::X11Request>, pub release_request: Option<crate::x11::X11Request>,
    pub released: bool, pub pending_change: bool,
}

struct GdkGrabEntry {
    device: crate::gdk_device::WeakGdkDevice, token: OwnerId,
    snapshot: GdkDeviceGrabSnapshot, native_window: Option<crate::gdk_window::WeakGdkWindow>,
}
impl GdkGrabEntry {
    fn window_dead(&self) -> bool { self.native_window.as_ref().is_some_and(|w| !w.is_alive()) }
    fn on_window(&self, w: &crate::gdk_window::WeakGdkWindow) -> bool { self.native_window.as_ref().is_some_and(|c| c.shares_state_with(w)) }
}

pub(crate) struct GdkGrabChange { display: Weak<DisplayInner>, token: OwnerId, previous_pending: bool }
impl GdkGrabChange {
    fn update(&self, cb: impl FnOnce(&mut GdkGrabEntry)) -> bool {
        let Some(d) = self.display.upgrade().filter(|d| !d.closed.get()) else { return false; };
        let mut entries = d.grabs.borrow_mut();
        let Some(entry) = entries.iter_mut().find(|e| e.token == self.token) else { return false; };
        cb(entry);
        true
    }
    pub(crate) fn refused(&self) { self.update(|e| e.snapshot.pending_change = self.previous_pending); }
    pub(crate) fn grab(&self, window: u64, owner_events: bool, time: u32, request: Option<crate::x11::X11Request>, native_window: Option<crate::gdk_window::WeakGdkWindow>) -> bool {
        self.update(|e| {
            e.snapshot = GdkDeviceGrabSnapshot { window: Some(window), owner_events, time, grab_request: request, ..Default::default() };
            e.native_window = native_window;
        })
    }
    pub(crate) fn release(&self, request: Option<crate::x11::X11Request>) -> bool {
        self.release_at(crate::x11::X11FocusTime::current_time().value(), request)
    }
    pub(crate) fn release_at(&self, time: u32, request: Option<crate::x11::X11Request>) -> bool {
        self.update(|e| {
            let cur = crate::x11::X11FocusTime::current_time().value();
            let g = e.snapshot.time;
            let half = u32::MAX / 2;
            let later = (g > time && g - time < half) || (g < time && time - g > half);
            if time == cur || g == cur || !later {
                e.snapshot.released = true;
                e.snapshot.pending_change = false;
                e.snapshot.release_request = request;
            } else { e.snapshot.pending_change = self.previous_pending; }
        })
    }
}

impl GdkDisplay {
    fn validate_grab_device(&self, device: &crate::gdk_device::GdkDevice) -> Result<(), ToolkitError> {
        self.ensure_open()?;
        if device.get_display() != *self { return Err(err_new(ErrorKind::InvalidArgument, "gdk desktop: display mismatch")); }
        if device.is_retired() { return Err(err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid device")); }
        Ok(())
    }

    fn with_grab_entry<R>(&self, device: &crate::gdk_device::GdkDevice, read: impl FnOnce(Option<&GdkGrabEntry>) -> R) -> Result<R, ToolkitError> {
        self.validate_grab_device(device)?;
        Ok(read(self.0.grabs.borrow().iter().find(|e| e.device.matches(device))))
    }

    pub(crate) fn begin_grab_change(&self, device: &crate::gdk_device::GdkDevice) -> Result<GdkGrabChange, ToolkitError> {
        self.validate_grab_device(device)?;
        let mut entries = self.0.grabs.borrow_mut();
        entries.retain(|e| e.device.is_alive());
        let token = OwnerId::new();
        let previous_pending = match entries.iter_mut().find(|e| e.device.matches(device)) {
            Some(e) => {
                if e.window_dead() { e.snapshot = GdkDeviceGrabSnapshot::default(); e.native_window = None; }
                e.token = token;
                std::mem::replace(&mut e.snapshot.pending_change, true)
            }
            None => {
                entries.push(GdkGrabEntry {
                    device: device.downgrade(), token,
                    snapshot: GdkDeviceGrabSnapshot { pending_change: true, ..Default::default() },
                    native_window: None,
                });
                false
            }
        };
        Ok(GdkGrabChange { display: Rc::downgrade(&self.0), token, previous_pending })
    }

    pub(crate) fn idle_device_grab_intent(&self, device: &crate::gdk_device::GdkDevice) -> Result<Option<OwnerId>, ToolkitError> {
        self.with_grab_entry(device, |e| match e {
            None => Ok(None),
            Some(e) if e.snapshot.pending_change || e.snapshot.window.is_some() => Err(err_new(ErrorKind::Native, "gdk desktop: unresolved grab")),
            Some(e) => Ok(Some(e.token)),
        })?
    }

    pub(crate) fn last_device_grab_info(&self, device: &crate::gdk_device::GdkDevice) -> Result<Option<crate::gdk_device::GdkDeviceGrabInfo>, ToolkitError> {
        let info = self.with_grab_entry(device, |e| {
            e.filter(|e| !e.window_dead() && !e.snapshot.released).and_then(|e| e.snapshot.window.map(|w| (w, e.snapshot.owner_events)))
        })?;
        info.map(|(w, owner_events)| Ok(crate::gdk_device::GdkDeviceGrabInfo {
            window: crate::gdk_device::GdkDeviceWindow::new(self, w)?, owner_events,
        })).transpose()
    }

    pub(crate) fn device_grab_snapshot(&self, device: &crate::gdk_device::GdkDevice) -> Result<GdkDeviceGrabSnapshot, ToolkitError> {
        self.with_grab_entry(device, |e| e.filter(|e| !e.window_dead()).map(|e| e.snapshot).unwrap_or_default())
    }

    pub(crate) fn device_is_grabbed(&self, device: &crate::gdk_device::GdkDevice) -> Result<bool, ToolkitError> {
        let snap = self.device_grab_snapshot(device)?;
        if snap.pending_change { return Err(err_new(ErrorKind::Native, "gdk desktop: unresolved grab")); }
        Ok(snap.window.is_some() && !snap.released)
    }

    pub(crate) fn end_window_grabs_on_hide(&self, window: &crate::gdk_window::WeakGdkWindow) {
        for e in self.0.grabs.borrow_mut().iter_mut() { if !e.snapshot.pending_change && e.on_window(window) { e.snapshot.released = true; } }
    }

    pub(crate) fn retire_window_grabs(&self, window: &crate::gdk_window::WeakGdkWindow) {
        for e in self.0.grabs.borrow_mut().iter_mut() {
            if e.on_window(window) { e.snapshot.released = true; e.snapshot.pending_change = false; }
        }
    }
}

pub(crate) const DEFAULT_SCREEN_FONT_DPI: f64 = 96.0;
const SCREEN_FONT_POINTS_PER_INCH: f64 = 72.0;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkFontAntialias { #[default] Default, None, Gray, Subpixel, Fast, Good, Best }
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkFontSubpixelOrder { #[default] Default, Rgb, Bgr, Vrgb, Vbgr }
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkFontHintStyle { #[default] Default, None, Slight, Medium, Full }
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkFontHintMetrics { #[default] Default, Off, On }

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GdkFontOptions {
    pub antialias: GdkFontAntialias, pub subpixel_order: GdkFontSubpixelOrder,
    pub hint_style: GdkFontHintStyle, pub hint_metrics: GdkFontHintMetrics, pub variations: Option<String>,
}

crate::define_property_enum! { pub(crate) enum GdkScreenTextProperty { FontOptions => "font-options", Resolution => "resolution", } }

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GdkScreenTextValue { FontOptions(Option<Rc<GdkFontOptions>>), Resolution(f64) }

#[derive(Clone, Debug)]
pub(crate) struct GdkScreenTextSnapshot {
    pub resolution: f64, pub explicitly_set_resolution: bool, pub font_options: Option<Rc<GdkFontOptions>>,
}

#[derive(Clone, Debug)]
pub(crate) struct GdkScreenTextChange {
    #[allow(dead_code)] pub property: GdkScreenTextProperty,
    #[allow(dead_code)] pub snapshot: GdkScreenTextSnapshot,
}

struct ScreenTextState {
    font_overrides: RefCell<Option<Rc<GdkFontOptions>>>,
    snapshot: RefCell<GdkScreenTextSnapshot>,
    changed: crate::signal::Signal<GdkScreenTextChange>,
}
impl Default for ScreenTextState {
    fn default() -> Self {
        Self {
            font_overrides: RefCell::new(None),
            snapshot: RefCell::new(GdkScreenTextSnapshot { resolution: -1.0, explicitly_set_resolution: false, font_options: None }),
            changed: crate::signal::Signal::new(),
        }
    }
}

impl GdkScreenTextSnapshot {
    pub(crate) fn effective_dpi(&self) -> Result<f64, ToolkitError> {
        let dpi = if self.resolution < 0.0 { DEFAULT_SCREEN_FONT_DPI } else { self.resolution };
        if !dpi.is_finite() || dpi <= 0.0 { Err(err_new(ErrorKind::Io, "gdk screen text: invalid resolution")) } else { Ok(dpi) }
    }
    pub(crate) fn points_to_pixels(&self, points: f64) -> Result<f64, ToolkitError> {
        let px = points * self.effective_dpi()? / SCREEN_FONT_POINTS_PER_INCH;
        if !points.is_finite() || points < 0.0 || !px.is_finite() { Err(err_new(ErrorKind::Io, "gdk screen text: invalid resolution")) } else { Ok(px) }
    }
    pub fn coverage(&self, fallback: crate::vector_render::VectorCoverage) -> Result<crate::vector_render::VectorCoverage, ToolkitError> {
        match self.font_options.as_ref() { Some(o) => o.coverage(fallback), None => Ok(fallback) }
    }
}

impl GdkFontOptions {
    pub fn coverage(&self, fallback: crate::vector_render::VectorCoverage) -> Result<crate::vector_render::VectorCoverage, ToolkitError> {
        if self.variations.as_ref().is_some_and(|v| !v.is_empty()) {
            return Err(err_new(ErrorKind::Unsupported, "gdk screen text: unsupported font options"));
        }
        Ok(match self.antialias {
            GdkFontAntialias::None => crate::vector_render::VectorCoverage::Center,
            GdkFontAntialias::Default => fallback,
            _ => crate::vector_render::VectorCoverage::FourSamples,
        })
    }

    pub fn merged(&self, other: &Self) -> Self {
        let mut m = self.clone();
        if other.antialias != GdkFontAntialias::Default { m.antialias = other.antialias; }
        if other.subpixel_order != GdkFontSubpixelOrder::Default { m.subpixel_order = other.subpixel_order; }
        if other.hint_style != GdkFontHintStyle::Default { m.hint_style = other.hint_style; }
        if other.hint_metrics != GdkFontHintMetrics::Default { m.hint_metrics = other.hint_metrics; }
        if let Some(added) = &other.variations {
            m.variations = Some(match &self.variations { Some(own) => format!("{own},{added}"), None => added.clone() });
        }
        m
    }

    pub(crate) fn raster_options(&self) -> crate::text_run::GlyphRasterOptions {
        use crate::text_run::{GlyphAntialias, GlyphHintStyle};
        use crate::vector_path::PathSubpixelOrder;
        let antialias = match self.antialias {
            GdkFontAntialias::None => GlyphAntialias::None,
            GdkFontAntialias::Subpixel => GlyphAntialias::Subpixel(match self.subpixel_order {
                GdkFontSubpixelOrder::Default | GdkFontSubpixelOrder::Rgb => PathSubpixelOrder::Rgb,
                GdkFontSubpixelOrder::Bgr => PathSubpixelOrder::Bgr,
                GdkFontSubpixelOrder::Vrgb => PathSubpixelOrder::Vrgb,
                GdkFontSubpixelOrder::Vbgr => PathSubpixelOrder::Vbgr,
            }),
            _ => GlyphAntialias::Gray,
        };
        let hint_style = match self.hint_style {
            GdkFontHintStyle::None => GlyphHintStyle::None,
            GdkFontHintStyle::Default | GdkFontHintStyle::Slight => GlyphHintStyle::Slight,
            GdkFontHintStyle::Medium => GlyphHintStyle::Medium,
            GdkFontHintStyle::Full => GlyphHintStyle::Full,
        };
        crate::text_run::GlyphRasterOptions { antialias, hint_style, hint_metrics: self.hint_metrics != GdkFontHintMetrics::Off }
    }
}

impl GdkNativeScreen {
    pub fn get_resolution(&self) -> f64 { self.0.text.snapshot.borrow().resolution }
    pub(crate) fn text_snapshot(&self) -> GdkScreenTextSnapshot { self.0.text.snapshot.borrow().clone() }

    pub(crate) fn create_text_context(&self) -> Result<GdkScreenTextSnapshot, ToolkitError> {
        self.get_display().ensure_open().map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("gdk screen text: display: {e:?}")))?;
        let snap = self.text_snapshot();
        snap.effective_dpi()?;
        Ok(snap)
    }

    fn set_text_value(&self, property: GdkScreenTextProperty, value: GdkScreenTextValue, force_notify: bool, explicit: bool) -> Result<(), ToolkitError> {
        let state = &self.0.text;
        let changed = {
            let mut snap = state.snapshot.borrow_mut();
            match (property, &value) {
                (GdkScreenTextProperty::Resolution, GdkScreenTextValue::Resolution(dpi)) => {
                    let dpi = if *dpi < 0.0 { -1.0 } else { *dpi };
                    if !explicit && snap.explicitly_set_resolution { return Ok(()); }
                    snap.explicitly_set_resolution |= explicit;
                    std::mem::replace(&mut snap.resolution, dpi) != dpi
                }
                (GdkScreenTextProperty::FontOptions, GdkScreenTextValue::FontOptions(opts)) => {
                    if explicit { state.font_overrides.replace(opts.clone()); }
                    let same = match (&snap.font_options, opts) {
                        (None, None) => true, (Some(a), Some(b)) => Rc::ptr_eq(a, b), _ => false,
                    };
                    if !same { snap.font_options = opts.as_ref().map(|o| Rc::new((**o).clone())); }
                    !same
                }
                _ => return Err(err_new(ErrorKind::InvalidArgument, "gdk screen text: wrong type")),
            }
        };
        if changed || force_notify { state.changed.emit(&GdkScreenTextChange { property, snapshot: self.text_snapshot() }); }
        drop(value);
        Ok(())
    }

    fn set_native_resolution_default(&self, dpi: f64) -> Result<(), ToolkitError> {
        self.get_display().ensure_open().map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("gdk screen text: display: {e:?}")))?;
        self.set_text_value(GdkScreenTextProperty::Resolution, GdkScreenTextValue::Resolution(dpi), false, false)
    }

    crate::signal_methods! { pub(crate) connect connect_text_notify(&GdkScreenTextChange) => [0.text.changed]; }
}

const NATIVE_GROUP_LEADER_POSITION: i16 = 10;
const NATIVE_GROUP_LEADER_EXTENT: u16 = 10;

#[derive(Debug)]
pub(crate) enum GdkDefaultGroupFailure { Closed, Busy, Stale, #[allow(dead_code)] Window(ToolkitError) }
#[derive(Debug)]
pub(crate) struct GdkDefaultGroupError { primary: GdkDefaultGroupFailure }
impl fmt::Display for GdkDefaultGroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "default native group: {:?}", self.primary) }
}
impl std::error::Error for GdkDefaultGroupError {}

struct NativeGroupLeader(crate::gdk_window::GdkWindow);
impl Drop for NativeGroupLeader { fn drop(&mut self) { drop(self.0.destroy_queued()); } }

impl GdkNativeDisplay {
    pub(crate) fn native_window_registry(&self) -> Option<crate::gdk_window::GdkWindowDisplay> {
        self.0.window_registry.borrow().as_ref()?.upgrade()
    }
    pub(crate) fn remember_native_window_registry(&self, registry: &crate::gdk_window::GdkWindowDisplay) {
        *self.0.window_registry.borrow_mut() = Some(registry.downgrade());
    }

    pub(crate) async fn get_default_group(&self) -> Result<crate::gdk_window::GdkWindow, GdkDefaultGroupError> {
        let err = |primary| GdkDefaultGroupError { primary };
        if self.is_closed() { return Err(err(GdkDefaultGroupFailure::Closed)); }
        if let Some(leader) = self.0.group_leader.borrow().as_ref() { return Ok(leader.0.clone()); }
        if self.0.group_creating.replace(true) { return Err(err(GdkDefaultGroupFailure::Busy)); }
        let _creation = ResetOnDrop(&self.0.group_creating);
        let program = self.program();
        let source = program.snapshot();
        let display = crate::gdk_window::GdkWindowDisplay::from_native(self).map_err(|f| err(GdkDefaultGroupFailure::Window(f)))?;
        let window = display.create_input_only_with_policy(
            self.get_default_screen().get_root_window(),
            crate::x11::X11WindowGeometry { x: NATIVE_GROUP_LEADER_POSITION, y: NATIVE_GROUP_LEADER_POSITION, width: NATIVE_GROUP_LEADER_EXTENT, height: NATIVE_GROUP_LEADER_EXTENT },
            crate::x11::X11EventMask::from_bits(0).expect("empty native event mask"),
            crate::scaling::ScaleFactor::default(), false,
        ).await.map_err(|f| err(GdkDefaultGroupFailure::Window(f)))?;
        let leader = NativeGroupLeader(window);
        let check = || if self.is_closed() || !self.program().shares_authority_with(&program) { Err(err(GdkDefaultGroupFailure::Stale)) } else { Ok(()) };
        check()?;
        let window = leader.0.clone();
        window.mark_foreign_registration();
        window.set_window_class(source.program_name.as_deref().unwrap_or(""), source.program_class.as_deref().unwrap_or(""))
            .await.map_err(|f| err(GdkDefaultGroupFailure::Window(f)))?;
        check()?;
        drop(self.0.group_leader.replace(Some(leader)));
        check()?;
        Ok(window)
    }
}

const NATIVE_SETTINGS_DPI_UNITS: f64 = 1024.0;
const NATIVE_SETTINGS_SELECTION_PREFIX: &str = "_XSETTINGS_S";
const NATIVE_SETTINGS_ORIGIN: &str = "native-xsettings";
const NATIVE_SETTING_NAMES: &[(&str, &str)] = &[
    ("Net/DoubleClickTime", "gtk-double-click-time"), ("Net/DoubleClickDistance", "gtk-double-click-distance"),
    ("Net/DndDragThreshold", "gtk-dnd-drag-threshold"), ("Net/CursorBlink", "gtk-cursor-blink"),
    ("Net/CursorBlinkTime", "gtk-cursor-blink-time"), ("Net/ThemeName", "gtk-theme-name"),
    ("Net/IconThemeName", "gtk-icon-theme-name"), ("Gtk/ColorPalette", "gtk-color-palette"),
    ("Gtk/FontName", "gtk-font-name"), ("Gtk/KeyThemeName", "gtk-key-theme-name"),
    ("Gtk/Modules", "gtk-modules"), ("Gtk/ButtonImages", "gtk-button-images"),
    ("Gtk/MenuImages", "gtk-menu-images"), ("Gtk/CursorThemeName", "gtk-cursor-theme-name"),
    ("Gtk/CursorThemeSize", "gtk-cursor-theme-size"), ("Gtk/ColorScheme", "gtk-color-scheme"),
    ("Gtk/EnableAnimations", "gtk-enable-animations"),
    ("Xft/Antialias", crate::settings::XFT_ANTIALIAS_SETTING), ("Xft/Hinting", crate::settings::XFT_HINTING_SETTING),
    ("Xft/HintStyle", crate::settings::XFT_HINTSTYLE_SETTING), ("Xft/RGBA", crate::settings::XFT_RGBA_SETTING),
    ("Xft/DPI", "gtk-xft-dpi"), ("Gtk/EnableAccels", "gtk-enable-accels"),
    ("Gtk/ScrolledWindowPlacement", "gtk-scrolled-window-placement"), ("Gtk/IMModule", "gtk-im-module"),
    ("Fontconfig/Timestamp", "gtk-fontconfig-timestamp"), ("Net/SoundThemeName", "gtk-sound-theme-name"),
    ("Net/EnableInputFeedbackSounds", "gtk-enable-input-feedback-sounds"),
    ("Net/EnableEventSounds", "gtk-enable-event-sounds"), ("Gtk/CursorBlinkTimeout", "gtk-cursor-blink-timeout"),
    ("Gtk/ShellShowsAppMenu", "gtk-shell-shows-app-menu"), ("Gtk/ShellShowsMenubar", "gtk-shell-shows-menubar"),
    ("Gtk/ShellShowsDesktop", "gtk-shell-shows-desktop"), ("Gtk/SessionBusId", "gtk-session-bus-id"),
    ("Gtk/DecorationLayout", "gtk-decoration-layout"), ("Gtk/TitlebarDoubleClick", "gtk-titlebar-double-click"),
    ("Gtk/TitlebarMiddleClick", "gtk-titlebar-middle-click"), ("Gtk/TitlebarRightClick", "gtk-titlebar-right-click"),
    ("Gtk/DialogsUseHeader", "gtk-dialogs-use-header"),
    ("Gtk/EnablePrimaryPaste", crate::settings::ENABLE_PRIMARY_PASTE_SETTING),
    ("Gtk/PrimaryButtonWarpsSlider", crate::settings::PRIMARY_BUTTON_WARPS_SLIDER_SETTING),
    ("Gtk/RecentFilesMaxAge", "gtk-recent-files-max-age"), ("Gtk/RecentFilesEnabled", "gtk-recent-files-enabled"),
    ("Gtk/KeynavUseCaret", "gtk-keynav-use-caret"),
    ("Gtk/OverlayScrolling", crate::settings::OVERLAY_SCROLLING_SETTING),
    ("Gdk/WindowScalingFactor", "gdk-window-scaling-factor"), ("Gdk/UnscaledDPI", "gdk-unscaled-dpi"),
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GdkScreenSettingValue {
    SignedByte(i8), UnsignedByte(u8), Boolean(bool), Integer(i32), Unsigned(u32),
    Integer64(i64), Unsigned64(u64), Float(f32), Double(f64), Text(String), Color(crate::color::GdkRgba),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GdkScreenSettingType {
    SignedByte, UnsignedByte, Boolean, Integer, Unsigned, Integer64, Unsigned64, Float, Double, Text, Color,
}

impl GdkScreenSettingValue {
    pub fn value_type(&self) -> GdkScreenSettingType {
        use GdkScreenSettingType as T;
        match self {
            Self::SignedByte(_) => T::SignedByte, Self::UnsignedByte(_) => T::UnsignedByte,
            Self::Boolean(_) => T::Boolean, Self::Integer(_) => T::Integer, Self::Unsigned(_) => T::Unsigned,
            Self::Integer64(_) => T::Integer64, Self::Unsigned64(_) => T::Unsigned64,
            Self::Float(_) => T::Float, Self::Double(_) => T::Double, Self::Text(_) => T::Text, Self::Color(_) => T::Color,
        }
    }

    fn transform_native(self, dest: GdkScreenSettingType) -> Option<Self> {
        use GdkScreenSettingType as T;
        if self.value_type() == dest { return Some(self); }
        let Self::Integer(v) = self else { return None; };
        Some(match dest {
            T::SignedByte => Self::SignedByte(v as i8), T::UnsignedByte => Self::UnsignedByte(v as u8),
            T::Boolean => Self::Boolean(v != 0), T::Integer => Self::Integer(v), T::Unsigned => Self::Unsigned(v as u32),
            T::Integer64 => Self::Integer64(i64::from(v)), T::Unsigned64 => Self::Unsigned64(v as u64),
            T::Float => Self::Float(v as f32), T::Double => Self::Double(f64::from(v)),
            T::Text => Self::Text(v.to_string()), T::Color => return None,
        })
    }
}

const NATIVE_XFT_SETTING_PREFIX: &str = "gtk-xft-";
const NATIVE_XFT_CONSTANTS: &[(&[u8], i32)] = &[
    (b"thin", 0), (b"extralight", 40), (b"ultralight", 40), (b"demilight", 55), (b"semilight", 55),
    (b"light", 50), (b"book", 75), (b"regular", 80), (b"normal", 80), (b"medium", 100),
    (b"demibold", 180), (b"semibold", 180), (b"bold", 200), (b"extrabold", 205), (b"ultrabold", 205),
    (b"black", 210), (b"heavy", 210), (b"extrablack", 215), (b"ultrablack", 215), (b"roman", 0),
    (b"italic", 100), (b"oblique", 110), (b"ultracondensed", 50), (b"extracondensed", 63),
    (b"condensed", 75), (b"semicondensed", 87), (b"normal", 100), (b"semiexpanded", 113),
    (b"expanded", 125), (b"extraexpanded", 150), (b"ultraexpanded", 200), (b"proportional", 0),
    (b"dual", 90), (b"mono", 100), (b"charcell", 110), (b"unknown", 0), (b"rgb", 1), (b"bgr", 2),
    (b"vrgb", 3), (b"vbgr", 4), (b"none", 5), (b"hintnone", 0), (b"hintslight", 1),
    (b"hintmedium", 2), (b"hintfull", 3), (b"antialias", 1), (b"hinting", 1), (b"verticallayout", 1),
    (b"autohint", 1), (b"globaladvance", 1), (b"outline", 1), (b"scalable", 1), (b"minspace", 1),
    (b"embolden", 1), (b"embeddedbitmap", 1), (b"decorative", 1), (b"lcdnone", 0), (b"lcddefault", 1),
    (b"lcdlight", 2), (b"lcdlegacy", 3),
];

struct NativeXftDefaults { antialias: i32, hinting: i32, hintstyle: i32, rgba: i32, dpi: i32 }
impl NativeXftDefaults {
    fn read(resources: &GdkCursorResources) -> Result<Self, GdkNativeSettingsError> {
        let raw = &resources.xft;
        Ok(Self {
            antialias: native_xft_boolean(raw.antialias.as_ref()).unwrap_or(true) as i32,
            hinting: native_xft_boolean(raw.hinting.as_ref()).unwrap_or(true) as i32,
            hintstyle: native_xft_integer(raw.hintstyle.as_ref()).unwrap_or(2),
            rgba: native_xft_integer(raw.rgba.as_ref()).unwrap_or(0),
            dpi: native_xft_dpi(resources.font_dpi.as_deref())
                .ok_or_else(|| err_new(ErrorKind::Unsupported, "gdk native settings: unsupported resource number"))?,
        })
    }

    fn value(&self, name: &str) -> Option<GdkScreenSettingValue> {
        use GdkScreenSettingValue::{Integer, Text};
        Some(match name.strip_prefix(NATIVE_XFT_SETTING_PREFIX)? {
            "antialias" => Integer(self.antialias),
            "hinting" => Integer(self.hinting),
            "dpi" => Integer(self.dpi),
            "hintstyle" => Text(match self.hintstyle { 0 => "hintnone", 1 => "hintslight", 2 => "hintmedium", 3 => "hintfull", _ => return None }.to_owned()),
            "rgba" => Text(match self.rgba { 1 => "rgb", 2 => "bgr", 3 => "vrgb", 4 => "vbgr", 5 => "none", _ => return None }.to_owned()),
            _ => return None,
        })
    }
}

fn native_xft_boolean(resource: Option<&GdkXResourceValue>) -> Option<bool> { cursor_policy_boolean(&resource?.value) }

fn fontconfig_case_fold(bytes: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut folded = Vec::with_capacity(text.len());
    for c in text.chars() {
        let c = match c { '\u{017f}' => 's', '\u{212a}' => 'k', o => o.to_ascii_lowercase() };
        let mut buf = [0; 4];
        folded.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }
    Some(folded)
}

fn native_xft_integer(resource: Option<&GdkXResourceValue>) -> Option<i32> {
    let bytes = until_nul(&resource?.value);
    let folded = fontconfig_case_fold(bytes);
    if let Some((_, v)) = NATIVE_XFT_CONSTANTS.iter().find(|(n, _)| folded.as_deref() == Some(*n)) { return Some(*v); }
    let mut bytes = bytes.trim_ascii_start();
    let negative = bytes.first() == Some(&b'-');
    if matches!(bytes.first(), Some(b'+' | b'-')) { bytes = &bytes[1..]; }
    let mut radix = 10u32;
    if bytes.first() == Some(&b'0') {
        radix = 8;
        if bytes.get(1).is_some_and(|b| matches!(*b, b'x' | b'X')) && bytes.get(2).is_some_and(u8::is_ascii_hexdigit) {
            radix = 16; bytes = &bytes[2..];
        }
    }
    let (mut consumed, mut mag) = (false, 0_u64);
    let limit = i64::MAX as u64 + u64::from(negative);
    for &b in bytes {
        let Some(d) = char::from(b).to_digit(radix) else { break; };
        consumed = true;
        mag = mag.saturating_mul(u64::from(radix)).saturating_add(u64::from(d)).min(limit);
    }
    if !consumed { return None; }
    Some((if negative { (mag as i64).wrapping_neg() } else { mag as i64 }) as i32)
}

fn native_xft_dpi(bytes: Option<&[u8]>) -> Option<i32> {
    let Some(bytes) = bytes else { return xft_dpi_units(DEFAULT_SCREEN_FONT_DPI); };
    let text = until_nul(bytes);
    let ascii = c_strtod(text, b".");
    let localized = (!text.is_ascii() || text.contains(&b','))
        .then(locale_decimal_point).flatten().filter(|p| p.as_slice() != b".").map(|p| c_strtod(text, &p));
    let value = match (localized, ascii) {
        (Some(local), ascii) => {
            let (le, ae) = (local.map_or(0, |(_, e)| e), ascii.map_or(0, |(_, e)| e));
            if le == text.len() || le >= ae { local } else { ascii }
        }
        (None, ascii) => ascii,
    };
    xft_dpi_units(value.map_or(DEFAULT_SCREEN_FONT_DPI, |(v, _)| v))
}

fn c_strtod(text: &[u8], point: &[u8]) -> Option<(f64, usize)> {
    let mut cur = text.iter().position(|b| !matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')).unwrap_or(text.len());
    let negative = text.get(cur) == Some(&b'-');
    if matches!(text.get(cur), Some(b'+' | b'-')) { cur += 1; }
    let sign = if negative { -1.0 } else { 1.0 };
    let tail = &text[cur..];
    if let Some((v, len)) = hexadecimal_float(tail) { return Some((sign * v, cur + len)); }
    for (name, v) in [(b"infinity".as_slice(), f64::INFINITY), (b"inf", f64::INFINITY), (b"nan", f64::NAN)] {
        if tail.get(..name.len()).is_some_and(|p| p.eq_ignore_ascii_case(name)) { return Some((sign * v, cur + name.len())); }
    }
    let (mut dec, mut idx) = (String::new(), 0);
    let digits = |i: &mut usize, dst: &mut String| {
        let s = *i;
        while let Some(&b) = tail.get(*i).filter(|b| b.is_ascii_digit()) { dst.push(char::from(b)); *i += 1; }
        *i - s
    };
    let mut count = digits(&mut idx, &mut dec);
    if !point.is_empty() && tail[idx..].starts_with(point) {
        let mut frac = idx + point.len();
        dec.push('.');
        let fd = digits(&mut frac, &mut dec);
        if count + fd > 0 { idx = frac; count += fd; } else { dec.pop(); }
    }
    if count == 0 { return None; }
    if matches!(tail.get(idx), Some(b'e' | b'E')) {
        let (mut exp, mut buf) = (idx + 1, String::from("e"));
        if let Some(&s) = tail.get(exp).filter(|b| matches!(b, b'+' | b'-')) { buf.push(char::from(s)); exp += 1; }
        if digits(&mut exp, &mut buf) > 0 { dec.push_str(&buf); idx = exp; }
    }
    Some((sign * dec.parse::<f64>().ok()?, cur + idx))
}

fn locale_decimal_point() -> Option<Vec<u8>> {
    let out = std::process::Command::new("locale").args(["-k", "decimal_point"])
        .stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success())?;
    let line = out.stdout.split(|b| *b == b'\n').find_map(|l| l.strip_prefix(b"decimal_point=\""))?;
    let pt = line.strip_suffix(b"\"")?;
    (!pt.is_empty()).then(|| pt.to_vec())
}

fn xft_dpi_units(value: f64) -> Option<i32> {
    let t = (0.5 + NATIVE_SETTINGS_DPI_UNITS * value).trunc();
    if !t.is_finite() || t < f64::from(i32::MIN) || t > f64::from(i32::MAX) { None } else { Some(t as i32) }
}

fn hexadecimal_float(bytes: &[u8]) -> Option<(f64, usize)> {
    let digits = bytes.strip_prefix(b"0x").or_else(|| bytes.strip_prefix(b"0X"))?;
    let (mut val, mut scale, mut cur, mut seen, mut frac) = (0.0, 0_i32, 0, false, false);
    while let Some(&b) = digits.get(cur) {
        if b == b'.' && !frac { frac = true; }
        else if let Some(d) = char::from(b).to_digit(16) {
            val = val * 16.0 + f64::from(d);
            if frac { scale -= 4; }
            seen = true;
        } else { break; }
        cur += 1;
    }
    if !seen { return None; }
    if matches!(digits.get(cur), Some(b'p' | b'P')) {
        let mut ec = cur + 1;
        let neg = digits.get(ec) == Some(&b'-');
        if matches!(digits.get(ec), Some(b'+' | b'-')) { ec += 1; }
        let (start, mut exp) = (ec, 0_i32);
        while let Some(&d) = digits.get(ec).filter(|b| b.is_ascii_digit()) {
            exp = exp.saturating_mul(10).saturating_add(i32::from(d - b'0'));
            ec += 1;
        }
        if ec > start { scale = scale.saturating_add(if neg { -exp } else { exp }); cur = ec; }
    }
    Some((val * 2_f64.powi(scale), 2 + cur))
}

pub(crate) type GdkNativeSettingsError = crate::error::ToolkitError;

struct NativeSettingsState {
    epoch: Cell<OwnerId>,
    cursor_source_scale: Cell<crate::scaling::ScaleFactor>,
    applied: RefCell<BTreeMap<&'static str, String>>,
    values: RefCell<BTreeMap<&'static str, GdkScreenSettingValue>>,
    watch: RefCell<Option<Rc<NativeSettingsWatch>>>,
}
impl Default for NativeSettingsState {
    fn default() -> Self {
        Self {
            epoch: Cell::new(OwnerId::new()), cursor_source_scale: Cell::new(Default::default()),
            applied: RefCell::new(BTreeMap::new()), values: RefCell::new(BTreeMap::new()), watch: RefCell::new(None),
        }
    }
}

struct NativeSettingsWatch {
    display: WeakGdkNativeDisplay, context: crate::context::WeakMainContext,
    manager: Cell<Option<u32>>, selection: Cell<Option<u32>>, property: Cell<Option<u32>>,
    selection_watched: Cell<bool>, queued: Cell<Option<NativeSettingsWork>>,
    handler: Cell<Option<crate::signal::HandlerId>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd, Ord)]
enum NativeSettingsWork { Refresh, CheckManager }

impl NativeSettingsWatch {
    fn observe(self: &Rc<Self>, event: &crate::x11::X11Event) {
        use crate::x11::X11EventKind as K;
        let work = match &event.kind {
            K::PropertyChanged { window, atom, .. } if Some(*window) == self.manager.get() && Some(*atom) == self.property.get() => NativeSettingsWork::Refresh,
            K::Destroy { window, .. } if Some(*window) == self.manager.get() => NativeSettingsWork::CheckManager,
            K::SelectionOwnerChanged(c) if Some(c.selection.id()) == self.selection.get() => NativeSettingsWork::CheckManager,
            _ => return,
        };
        let queued = self.queued.get();
        self.queued.set(Some(queued.map_or(work, |q| q.max(work))));
        if queued.is_some() { return; }
        let Some(context) = self.context.upgrade() else { return; };
        let watch = self.clone();
        context.spawn_local(async move {
            if let Some(work) = watch.queued.take() { let _ = watch.run(work).await; }
        });
    }

    async fn run(self: &Rc<Self>, work: NativeSettingsWork) -> Result<(), GdkNativeSettingsError> {
        let display = self.display.upgrade().ok_or_else(settings_stale)?;
        if work == NativeSettingsWork::CheckManager { self.check_manager(&display).await?; }
        display.get_default_screen().refresh_native_settings().await
    }

    async fn check_manager(self: &Rc<Self>, display: &GdkNativeDisplay) -> Result<(), GdkNativeSettingsError> {
        use crate::x11::{X11EventMask, X11NativeDesktopOperation, X11PeerCoreOperation};
        let screen = display.get_default_screen();
        let (snapshot, _) = screen.read_native_settings_raw().await?;
        self.property.set(snapshot.property);
        let manager = snapshot.final_manager.or(snapshot.manager);
        self.manager.set(manager.map(|m| m.id()));
        if let Some(manager) = manager {
            let events = X11EventMask::from_bits(X11EventMask::PROPERTY_CHANGED.bits() | X11EventMask::STRUCTURE.bits())
                .map_err(|_| err_new(ErrorKind::InvalidText, "gdk native settings: invalid text"))?;
            let _ = display.native_operation(X11NativeDesktopOperation::PeerCore {
                window: manager, operation: X11PeerCoreOperation::SelectEvents(events),
            }).await;
        }
        if self.selection_watched.get() { return Ok(()); }
        let name = crate::x11::X11AtomName::new(format!("{NATIVE_SETTINGS_SELECTION_PREFIX}{}", screen.get_number()).into_bytes())
            .map_err(|_| err_new(ErrorKind::InvalidText, "gdk native settings: invalid text"))?;
        let res = display.submit(crate::x11_worker::X11Operation::InternAtom { name, only_if_exists: false }).await.map_err(settings_desktop)?;
        let crate::x11_worker::X11OperationResult::AtomInterned(Some(selection)) = res else { return Err(settings_desktop(nd_wrong())); };
        self.selection.set(Some(selection.id()));
        let leader = display.get_default_group().await.map_err(|_| settings_stale())?;
        display.request_selection_notification(leader.native_window(), selection).await.map_err(settings_desktop)?;
        self.selection_watched.set(true);
        Ok(())
    }
}

fn snapshot_setting(snapshot: &crate::x11::xsettings::X11DesktopSettings, name: &str) -> Result<Option<GdkScreenSettingValue>, GdkNativeSettingsError> {
    use crate::x11::xsettings::X11SettingValue;
    let Some((native, _)) = NATIVE_SETTING_NAMES.iter().find(|(_, p)| *p == name) else { return Ok(None); };
    let named = |n: &str| snapshot.entries.iter().find(|e| e.name == n);
    let entry = if name == "gtk-xft-dpi" { named("Gdk/UnscaledDPI").or_else(|| named(native)) } else { named(native) };
    entry.map(|e| match &e.value {
        X11SettingValue::Integer(v) => Ok(GdkScreenSettingValue::Integer(*v)),
        X11SettingValue::String(bytes) => {
            let bad = || err_new(ErrorKind::InvalidText, "gdk native settings: invalid text");
            let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
            if text.contains('\0') { return Err(bad()); }
            Ok(GdkScreenSettingValue::Text(text.to_owned()))
        }
        X11SettingValue::Color(v) => {
            let u = f64::from(u16::MAX);
            Ok(GdkScreenSettingValue::Color(crate::color::GdkRgba {
                red: f64::from(v[0]) / u, green: f64::from(v[1]) / u, blue: f64::from(v[2]) / u, alpha: f64::from(v[3]) / u,
            }))
        }
    }).transpose()
}

fn native_setting_write(value: GdkScreenSettingValue, domain: &crate::settings::SettingDomain) -> Option<Result<crate::settings::SettingValue, String>> {
    use crate::settings::{SettingDomain as D, SettingValue as V};
    use GdkScreenSettingValue::{Integer, Text};
    Some(match (value, domain) {
        (Integer(v), D::Boolean) => Ok(V::Boolean(v != 0)),
        (Integer(v), D::Integer { minimum, maximum } | D::SignedInteger { minimum, maximum, .. }) => Ok(V::Integer(i64::from(v).clamp(*minimum, *maximum))),
        (Integer(v), D::UnsignedInteger { width, minimum, maximum }) => Ok(width.unsigned_value(width.cast_unsigned(i64::from(v)).clamp(*minimum, *maximum))),
        (Integer(v), D::Enumeration(_)) => Ok(V::Integer(i64::from(v))),
        (Integer(v), D::Flags(_)) => Ok(V::Integer(i64::from(v as u32))),
        (Integer(v), D::Double { minimum, maximum }) => Ok(V::Double(f64::from(v).clamp(*minimum, *maximum))),
        (Integer(v), D::Float { minimum, maximum }) => Ok(V::Double(f64::from(v).clamp(f64::from(*minimum), f64::from(*maximum)))),
        (Text(v), D::Text) => Ok(V::Text(Some(v))),
        (Text(v), _) => Err(v),
        (Integer(v), D::Text) => Err(v.to_string()),
        _ => return None,
    })
}

impl GdkNativeScreen {
    pub async fn read_native_settings(&self) -> Result<Rc<crate::x11::xsettings::X11DesktopSettings>, GdkNativeSettingsError> {
        let (snapshot, ok) = self.read_native_settings_raw().await?;
        if !ok { return Err(err_new(ErrorKind::Native, "gdk native settings: protocol")); }
        Ok(snapshot)
    }

    async fn read_native_settings_raw(&self) -> Result<(Rc<crate::x11::xsettings::X11DesktopSettings>, bool), GdkNativeSettingsError> {
        let display = self.desktop().filter(|d| !d.is_closed()).ok_or_else(settings_stale)?;
        let res = display.submit(crate::x11_worker::X11Operation::ObserveDesktopSettings { screen: self.get_number() as usize }).await.map_err(settings_desktop)?;
        let crate::x11_worker::X11OperationResult::DesktopSettings(snap) = res else { return Err(settings_desktop(nd_wrong())); };
        let snap = Rc::new(snap);
        if display.is_closed() { return Err(settings_stale()); }
        let ok = snap.stable_owner && snap.error.is_none();
        Ok((snap, ok))
    }

    async fn xft_defaults(&self) -> Result<Rc<NativeXftDefaults>, GdkNativeSettingsError> {
        let display = self.desktop().filter(|d| !d.is_closed()).ok_or_else(settings_stale)?;
        if let Some(c) = self.0.xft_defaults.borrow().clone() { return Ok(c); }
        let resources = display.read_cursor_resources().await.map_err(|e| err_msg(ErrorKind::InvalidArgument, format!("gdk native settings: resources: {e:?}")))?;
        if display.is_closed() { return Err(settings_stale()); }
        if let Some(c) = self.0.xft_defaults.borrow().clone() { return Ok(c); }
        let defaults = Rc::new(NativeXftDefaults::read(&resources)?);
        *self.0.xft_defaults.borrow_mut() = Some(defaults.clone());
        Ok(defaults)
    }

    pub async fn refresh_native_settings(&self) -> Result<(), GdkNativeSettingsError> {
        use crate::settings::SettingSource::Session;
        let display = self.desktop().ok_or_else(settings_stale)?;
        if self.get_root_window() != display.get_default_screen().get_root_window() {
            return Err(err_new(ErrorKind::InvalidArgument, "gdk native settings: non default screen"));
        }
        let state = &display.0.native_settings;
        let epoch = OwnerId::new();
        state.epoch.set(epoch);
        let current = || if !display.is_closed() && state.epoch.get() == epoch { Ok(()) } else { Err(settings_stale()) };
        let snapshot = self.read_native_settings().await?;
        current()?;
        let settings = self.get_settings().map_err(settings_wrap)?;
        let source_scale = snapshot.effective_scale().unwrap_or_default();
        let cursor_density_changed = state.cursor_source_scale.replace(source_scale) != source_scale;
        if cursor_density_changed {
            display.0.cursor_theme_epoch.set(OwnerId::new());
            display.0.cursor_refresh_pending.set(true);
        }
        let specs = display.0.settings.list_properties();
        let mut desired = std::collections::BTreeSet::new();
        for &(_, prop) in NATIVE_SETTING_NAMES {
            let Some(spec) = specs.iter().find(|s| s.name == prop) else { continue; };
            let mut value = snapshot_setting(&snapshot, prop)?;
            if prop.starts_with(NATIVE_XFT_SETTING_PREFIX) {
                use crate::settings::SettingDomain as D;
                let dest = match &spec.domain {
                    D::Integer { .. } | D::SignedInteger { .. } | D::UnsignedInteger { .. } | D::Enumeration(_) | D::Flags(_) => GdkScreenSettingType::Integer,
                    D::Text => GdkScreenSettingType::Text,
                    _ => return Err(settings_wrap(ToolkitError::new(ErrorDomain::Settings, ErrorKind::InvalidArgument, "settings: invalid value"))),
                };
                value = value.and_then(|v| v.transform_native(dest));
                if value.is_none() {
                    current()?;
                    let defaults = self.xft_defaults().await?;
                    current()?;
                    value = defaults.value(prop);
                }
            }
            let Some(value) = value else { continue; };
            desired.insert(prop);
            current()?;
            let owned = match state.applied.borrow().get(prop) {
                Some(origin) => settings.source_observation(prop, Session).map_err(settings_wrap)?.is_some_and(|o| o.origin.as_ref() == Some(origin)),
                None => false,
            };
            if owned && state.values.borrow().get(prop) == Some(&value) { continue; }
            state.values.borrow_mut().insert(prop, value.clone());
            let origin = format!("{NATIVE_SETTINGS_ORIGIN}:{:?}", OwnerId::new());
            let prev_origin = state.applied.borrow_mut().insert(prop, origin.clone());
            let _ = match native_setting_write(value, &spec.domain) {
                Some(Ok(v)) => settings.set_source_value(prop, v, Session, Some(&origin)),
                Some(Err(t)) => settings.parse_and_set(prop, &t, Session, Some(&origin)),
                None => Err(ToolkitError::new(ErrorDomain::Settings, ErrorKind::InvalidArgument, "settings: invalid value")),
            };
            let actual_origin = settings.source_observation(prop, Session).map_err(settings_wrap)?.and_then(|o| o.origin);
            let mut tracked = state.applied.borrow_mut();
            if tracked.get(prop) == Some(&origin) && actual_origin.as_ref() != Some(&origin) {
                match prev_origin.filter(|p| actual_origin.as_ref() == Some(p)) {
                    Some(p) => tracked.insert(prop, p),
                    None => tracked.remove(prop),
                };
            }
            drop(tracked);
            current()?;
        }
        let removed: Vec<_> = state.applied.borrow().iter().filter(|(n, _)| !desired.contains(*n)).map(|(n, o)| (*n, o.clone())).collect();
        for (prop, origin) in removed {
            current()?;
            state.applied.borrow_mut().remove(prop);
            state.values.borrow_mut().remove(prop);
            if settings.clear_source_value_if_origin(prop, Session, &origin).is_err()
                && settings.source_observation(prop, Session).map_err(settings_wrap)?.is_some_and(|v| v.origin.as_deref() == Some(origin.as_str()))
            {
                state.applied.borrow_mut().entry(prop).or_insert(origin);
            }
            current()?;
        }
        if cursor_density_changed || display.0.cursor_refresh_pending.get() {
            current()?;
            display.refresh_cursor_theme();
        }
        Ok(())
    }
}

fn native_dpi_scale() -> f64 {
    let Ok(text) = std::env::var("GDK_DPI_SCALE") else { return 1.0; };
    let text = text.trim_start();
    let end = (0..=text.len()).rev().find(|e| text.is_char_boundary(*e) && text[..*e].parse::<f64>().is_ok()).unwrap_or(0);
    match text[..end].parse::<f64>() { Ok(s) if s != 0.0 && s.is_finite() => s, _ => 1.0 }
}

impl GdkNativeDisplay {
    fn apply_native_font_options(&self) -> Result<(), GdkNativeSettingsError> {
        self.identity().ensure_open().map_err(|e| {
            err_msg(ErrorKind::InvalidText, format!("gdk native settings: screen text: {:?}", err_msg(ErrorKind::InvalidArgument, format!("gdk screen text: display: {e:?}"))))
        })?;
        let settings = self.get_settings().map_err(settings_wrap)?;
        let options = Rc::new(settings.font_options().map_err(settings_wrap)?);
        let screen = self.get_default_screen();
        let merged = match screen.0.text.font_overrides.borrow().as_deref() {
            Some(ov) => Rc::new(options.merged(ov)), None => options,
        };
        screen.set_text_value(GdkScreenTextProperty::FontOptions, GdkScreenTextValue::FontOptions(Some(merged)), false, false)
            .map_err(|e| err_msg(ErrorKind::InvalidText, format!("gdk native settings: screen text: {e:?}")))
    }

    async fn apply_xft_resolution_default(&self) {
        let screen = self.get_default_screen();
        if screen.get_resolution() >= 0.0 { return; }
        if let Ok(defaults) = screen.xft_defaults().await {
            let _ = screen.set_native_resolution_default(f64::from(defaults.dpi) / NATIVE_SETTINGS_DPI_UNITS * native_dpi_scale());
        }
    }

    fn apply_native_dpi_setting(&self) -> Result<(), ToolkitError> {
        if self.is_closed() {
            return Err(err_msg(ErrorKind::InvalidArgument, format!("gdk screen text: display: {:?}", err_new(ErrorKind::Unavailable, "gdk desktop: display closed"))));
        }
        let wrong = || err_new(ErrorKind::InvalidArgument, "gdk screen text: wrong type");
        let dpi = match self.get_settings().map_err(|_| wrong())?.get("gtk-xft-dpi").map_err(|_| wrong())? {
            crate::settings::SettingValue::Integer(v) if v > 0 => v as f64 / NATIVE_SETTINGS_DPI_UNITS * native_dpi_scale(),
            crate::settings::SettingValue::Integer(_) => -1.0,
            _ => return Err(wrong()),
        };
        self.get_default_screen().set_native_resolution_default(dpi)
    }

    fn observe_settings(&self, settings: &crate::settings::Settings, matches: fn(&str) -> bool, apply: fn(&GdkNativeDisplay)) -> Result<(), ToolkitError> {
        let weak = self.downgrade();
        let handler = settings.connect_changed(move |event| {
            if matches(event.name.as_str()) { if let Some(d) = weak.upgrade() { apply(&d); } }
        });
        self.0.settings_observers.borrow_mut().push(SettingsObserver { settings: settings.clone(), handler });
        apply(self);
        Ok(())
    }

    fn bind_native_font_options_settings(&self, settings: &crate::settings::Settings) -> Result<(), ToolkitError> {
        self.observe_settings(settings, |n| crate::settings::XFT_FONT_OPTIONS_SETTINGS.contains(&n), |d| { let _ = d.apply_native_font_options(); })
    }

    fn bind_native_dpi_settings(&self, settings: &crate::settings::Settings) -> Result<(), ToolkitError> {
        self.observe_settings(settings, |n| n == "gtk-xft-dpi", |d| { let _ = d.apply_native_dpi_setting(); })
    }

    pub async fn refresh_native_settings(&self) -> Result<(), GdkNativeSettingsError> { self.get_default_screen().refresh_native_settings().await }

    pub fn watch_native_settings(&self, context: &crate::context::MainContext) {
        if self.is_closed() || self.0.native_settings.watch.borrow().is_some() { return; }
        let watch = Rc::new(NativeSettingsWatch {
            display: self.downgrade(), context: context.downgrade(),
            manager: Cell::new(None), selection: Cell::new(None), property: Cell::new(None),
            selection_watched: Cell::new(false), queued: Cell::new(Some(NativeSettingsWork::CheckManager)),
            handler: Cell::new(None),
        });
        let obs = Rc::downgrade(&watch);
        watch.handler.set(Some(self.add_native_filter(move |ev| { if let Some(w) = obs.upgrade() { w.observe(ev); } })));
        *self.0.native_settings.watch.borrow_mut() = Some(watch.clone());
        context.spawn_local(async move {
            if let Some(work) = watch.queued.take() { let _ = watch.run(work).await; }
        });
    }

    fn pointer_query_source(&self) -> Result<(crate::gdk_device::GdkSeat, crate::gdk_device::GdkDevice), ToolkitError> {
        if self.is_closed() { return Err(err_new(ErrorKind::Stale, "gdk device query: stale")); }
        let unbound = || err_new(ErrorKind::InvalidArgument, "gdk device query: unbound");
        let unsup = || err_new(ErrorKind::Unsupported, "gdk device query: unsupported device");
        let seat = self.get_default_seat().ok_or_else(unbound)?;
        let ptr = seat.get_pointer().ok_or_else(unbound)?;
        if ptr != self.native_core_pointer() || ptr.is_retired() { return Err(unsup()); }
        let bound = ptr.native_query_source()?;
        if bound.identity() != self.identity() || !bound.worker().shares_connection_with(&self.worker()) { return Err(unsup()); }
        Ok((seat, ptr))
    }

    fn pointer_query_current(&self, (seat, ptr): &(crate::gdk_device::GdkSeat, crate::gdk_device::GdkDevice)) -> Result<(), ToolkitError> {
        if self.is_closed() || self.get_default_seat().as_ref() != Some(seat) || seat.get_pointer().as_ref() != Some(ptr) || ptr.is_retired() {
            return Err(err_new(ErrorKind::Stale, "gdk device query: stale"));
        }
        Ok(())
    }

    fn screen_with_root(&self, root: crate::x11::X11PeerWindow) -> Option<GdkNativeScreen> {
        self.screens().into_iter().find(|s| s.get_root_window() == root)
    }

    pub async fn get_pointer(&self) -> Result<GdkDisplayPointerPosition, ToolkitError> {
        let source = self.pointer_query_source()?;
        let observed = self.get_native_pointer().await?;
        self.pointer_query_current(&source)?;
        let screen = self.screen_with_root(observed.root).ok_or_else(|| err_new(ErrorKind::Io, "gdk device query: invalid observation"))?;
        let root_scale = self.get_default_screen().default_scale();
        Ok(GdkDisplayPointerPosition {
            screen: screen.identity(),
            x: pointer_coordinate(root_scale, observed.root_x)?,
            y: pointer_coordinate(root_scale, observed.root_y)?,
            modifiers: u32::from(observed.modifiers),
            native: observed,
        })
    }
}

#[derive(Clone)]
pub struct GdkDisplayPointerPosition {
    pub screen: GdkScreen, pub x: i32, pub y: i32, pub modifiers: u32, pub native: crate::x11::X11PointerObservation,
}

fn pointer_coordinate(scale: crate::scaling::ScaleFactor, value: i16) -> Result<i32, ToolkitError> {
    let l = scale.physical_to_logical(i64::from(value)).round();
    if !l.is_finite() || l < f64::from(i32::MIN) || l > f64::from(i32::MAX) {
        Err(err_new(ErrorKind::Io, "gdk device query: invalid observation"))
    } else { Ok(l as i32) }
}

const CURSOR_SCREEN_DIMENSION_DIVISOR: u32 = 48;
const CURSOR_SIZE_ENVIRONMENT: &str = "XCURSOR_SIZE";
const CURSOR_SIZE_SETTING: &str = "gtk-cursor-theme-size";
const CURSOR_THEME_SETTING: &str = "gtk-cursor-theme-name";
const CURSOR_CORE_ENVIRONMENT: &str = "XCURSOR_CORE";
const CURSOR_ANIM_ENVIRONMENT: &str = "XCURSOR_ANIM";
const CURSOR_DITHER_ENVIRONMENT: &str = "XCURSOR_DITHER";
const CURSOR_INTEGER_WHITESPACE: [u8; 6] = [b' ', b'\t', b'\r', b'\n', 0x0b, 0x0c];
const CURSOR_POINT_HEIGHT: i32 = 16;
const CURSOR_POINTS_PER_INCH: i32 = 72;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GdkCursorDefaultOrigin {
    Environment, WaylandDefault, ScreenDimensions, ResourceManager, ResourceFile, ResourceDpi, Settings,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdkCursorDefaultsSnapshot { pub size: i32, pub origin: GdkCursorDefaultOrigin, pub revision: u64 }

impl GdkNativeDisplay {
    fn themed_images(&self, asset: Option<CursorThemeAsset>, glyph: Option<u16>) -> CursorImageState {
        CursorImageState::new(
            asset.as_ref().map(|a| a.surface.clone()), asset.and_then(|a| a.animation),
            glyph, Some(self.0.cursor_theme_epoch.get()),
        )
    }

    pub(crate) fn refresh_cursor_theme(&self) {
        self.0.cursor_refresh_pending.set(true);
        if self.0.cursor_refreshing.replace(true) { return; }
        let _scope = ResetOnDrop(&self.0.cursor_refreshing);
        while self.0.cursor_refresh_pending.replace(false) && !self.is_closed() {
            let epoch = self.0.cursor_theme_epoch.get();
            match self.worker().wait_native(self.refresh_cursor_theme_pass(epoch)) {
                Ok(Ok(true)) => return,
                Ok(Err(ref e)) if { let s = format!("{e:?}"); s.contains("SourceChanged") || s.contains("source changed") } => {
                    self.0.cursor_refresh_pending.set(true);
                }
                _ => {}
            }
        }
    }

    async fn refresh_cursor_theme_pass(&self, epoch: OwnerId) -> Result<bool, ToolkitError> {
        let scale = self.cursor_output_scale();
        let current = || !self.is_closed() && self.0.cursor_theme_epoch.get() == epoch && self.cursor_output_scale() == scale;
        let changed = || err_new(ErrorKind::InvalidArgument, "gdk cursor native: source changed");
        if !current() { return Err(changed()); }
        let targets: Vec<_> = self.0.cursor_cache.borrow().iter().filter(|cursor| {
            let images = cursor.0.images.borrow();
            cursor.get_cursor_type() != GdkCursorType::BLANK && (images.theme_epoch != Some(epoch)
                || cursor.live_families().iter().any(|f| f.owner.strong_count() != 0 && f.content.get() != images.content))
        }).cloned().collect();
        if targets.is_empty() { return Ok(false); }
        let supported = self.version_at_least(crate::x11::X11NativeExtension::XFixes, crate::x11::X11_CURSOR_REPLACEMENT_VERSION)
            .await.map_err(|e| err_msg(ErrorKind::Native, format!("gdk cursor native: desktop native: {:?}", Rc::new(e))))?;
        let mut deferred = false;
        for cursor in targets {
            if !current() { return Err(changed()); }
            let res = self.refresh_one_cursor(&cursor, epoch, supported, &current).await;
            deferred |= res.as_ref().is_err_and(|e| { let s = format!("{e:?}"); s.contains("Reentered") || s.contains("reentered") });
        }
        if !current() { return Err(changed()); }
        Ok(deferred)
    }

    async fn refresh_one_cursor(&self, cursor: &GdkCursor, epoch: OwnerId, supported: bool, current: &dyn Fn() -> bool) -> Result<(), ToolkitError> {
        use crate::x11_worker::{X11Operation, X11OperationResult};
        if cursor.0.preparing_native.replace(true) {
            self.0.cursor_refresh_pending.set(true);
            return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: reentered"));
        }
        let _preparing = ResetOnDrop(&cursor.0.preparing_native);
        let previous = cursor.0.images.borrow().clone();
        let source_current = || if current() && cursor.0.images.borrow().revision == previous.revision { Ok(()) } else {
            Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: source changed"))
        };
        source_current()?;
        let retain = || {
            let mut images = previous.clone();
            images.revision = OwnerId::new();
            images.theme_epoch = Some(epoch);
            cursor.0.images.replace(images);
        };
        if !supported { retain(); return Ok(()); }
        let name = cursor.name();
        let images = match GdkCursor::resolve_theme_images(self, cursor.get_cursor_type(), name, false) {
            Ok(img) => img,
            Err(ref e) if { let s = format!("{e:?}"); s.contains("UnsupportedCursor") || s.contains("unsupported cursor") } => {
                retain(); return Ok(());
            }
            Err(e) => { retain(); return Err(e); }
        };
        let prepared = GdkCursor::themed(&self.identity(), cursor.get_cursor_type(), name.map(str::to_owned), images.clone());
        let windows = crate::gdk_window::GdkWindowDisplay::from_native(self).map_err(window_error)?;
        let worker = self.worker();
        let mut latest = cursor.0.native.borrow().clone();
        let mut first_failure = None;
        for prev_native in cursor.live_native_instances() {
            source_current()?;
            let res: Result<(), ToolkitError> = async {
                let candidate = prepared.prepare_native_at_scale(&windows, prev_native.family.scale).await?;
                cursor.register_native_family(&candidate);
                source_current()?;
                let pending = worker.submit(X11Operation::ReplaceCursor {
                    source: candidate.lease_for(&windows)?, destination: prev_native.lease_for(&windows)?,
                }).map_err(|r| cursor_worker(r.error))?;
                let group = prev_native.family.group.get();
                cursor.relabel_native_group(group, group, OwnerId::new());
                let X11OperationResult::CursorReplaced(replaced) = pending.await.map_err(cursor_worker)? else {
                    return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: wrong reply"));
                };
                if !replaced { return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: replacement rejected")); }
                cursor.relabel_native_group(prev_native.family.group.get(), candidate.family.group.get(), images.content);
                match latest.iter().position(|n| n.scale == candidate.scale) {
                    Some(i) => latest[i] = candidate, None => latest.push(candidate),
                }
                Ok(())
            }.await;
            if let Err(e) = res { first_failure.get_or_insert(e); }
        }
        source_current()?;
        drop(cursor.0.images.replace(images));
        drop(cursor.0.native.replace(latest));
        if !current() { return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: source changed")); }
        first_failure.map_or(Ok(()), Err)
    }

    fn cached_cursor(&self, cursor_type: GdkCursorType, name: Option<&str>) -> Result<Option<GdkCursor>, ToolkitError> {
        if self.is_closed() { return Err(err_new(ErrorKind::Unavailable, "gdk desktop: display closed")); }
        let cached = self.0.cursor_cache.borrow().iter().find(|c| {
            c.0.cursor_type == cursor_type && c.0.name.as_deref() == name && c.theme_current(self)
        }).cloned();
        if let Some(cursor) = cached.as_ref() {
            let windows = crate::gdk_window::GdkWindowDisplay::from_native(self).map_err(window_error)?;
            let scale = self.cursor_output_scale();
            let native = self.worker().wait_native(cursor.prepare_native_at_scale(&windows, scale)).map_err(cursor_worker)??;
            native.lease_for(&windows)?;
            if self.cursor_output_scale() != scale { return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: source changed")); }
        }
        Ok(cached)
    }

    fn remember_cursor(&self, cursor: &GdkCursor) -> Result<(), ToolkitError> {
        if cursor.0.cursor_type == GdkCursorType::PIXMAP && cursor.0.name.is_none() { return Ok(()); }
        if cursor.get_display() != &self.identity() { return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: display mismatch")); }
        let retired = {
            let mut cache = self.0.cursor_cache.borrow_mut();
            match cache.iter().position(|o| o.0.cursor_type == cursor.0.cursor_type && o.0.name == cursor.0.name) {
                Some(i) => Some(std::mem::replace(&mut cache[i], cursor.clone())),
                None => { cache.push(cursor.clone()); None }
            }
        };
        drop(retired);
        if self.is_closed() { return Err(err_new(ErrorKind::Unavailable, "gdk desktop: display closed")); }
        if !cursor.theme_current(self) { return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor native: source changed")); }
        Ok(())
    }

    fn cursor_output_scale(&self) -> crate::scaling::ScaleFactor {
        let screen = self.get_default_screen();
        screen.get_monitor_scale_factor(0).unwrap_or_else(|| screen.get_root_scale_factor())
    }

    pub(crate) fn cursor_theme_lookup(&self, name: &str) -> Result<GdkCursorThemeLookup, Rc<ToolkitError>> {
        if self.is_closed() { return Err(Rc::new(err_new(ErrorKind::Unavailable, "gdk cursor theme: display closed"))); }
        let search = self.0.cursor_theme_search.borrow().clone()
            .unwrap_or_else(|| Err(Rc::new(err_new(ErrorKind::InvalidArgument, "gdk cursor theme: unbound"))))?;
        let def_err = |e: ToolkitError| Rc::new(err_msg(ErrorKind::InvalidArgument, format!("gdk cursor theme: defaults: {e:?}")));
        let int_range = || err_new(ErrorKind::InvalidArgument, "gdk cursor defaults: integer range");
        let size = self.cursor_defaults_snapshot().and_then(|d| u32::try_from(d.size).map_err(|_| int_range())).map_err(def_err)?;
        let (size, scale) = if self.is_wayland() {
            let scale = self.cursor_output_scale();
            let pixels = scale.snap_edge(i64::from(size)).ok().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| def_err(int_range()))?;
            (pixels, scale)
        } else {
            (size, self.0.native_settings.cursor_source_scale.get())
        };
        search.lookup_physical(name, size, scale).map_err(Rc::new)
    }

    async fn initialize_native_cursor_defaults(&self) {
        let env = std::env::var_os(CURSOR_SIZE_ENVIRONMENT);
        let policy_env = [CURSOR_CORE_ENVIRONMENT, CURSOR_ANIM_ENVIRONMENT, CURSOR_DITHER_ENVIRONMENT].map(std::env::var_os);
        let resources = self.read_cursor_resources().await;
        if let Ok(snap) = self.get_default_screen().read_native_settings().await {
            self.0.native_settings.cursor_source_scale.set(snap.effective_scale().unwrap_or_default());
        }
        if self.is_closed() { return; }
        let search = match &resources {
            Err(e) if std::env::var_os(CURSOR_THEME_ENVIRONMENT).is_none() || std::env::var_os(CURSOR_RESIZED_ENVIRONMENT).is_none() =>
                Err(err_msg(ErrorKind::InvalidArgument, format!("gdk cursor theme: resources: {:?}", e.clone()))),
            _ => {
                let p = resources.as_ref().ok().map(|r| &r.policy);
                GdkCursorThemeSearch::from_environment_with_resources(
                    p.and_then(|p| Some(p.theme.as_ref()?.value.as_slice())),
                    p.and_then(|p| Some(p.resized.as_ref()?.value.as_slice())),
                )
            }
        };
        self.0.cursor_theme_search.replace(Some(search.map(Rc::new).map_err(Rc::new)));
        self.initialize_native_cursor_policy(&policy_env, &resources).await;
        if self.is_closed() { return; }
        let res_err = || err_new(ErrorKind::Unavailable, "gdk cursor defaults: resource lookup");
        let ovf_err = || err_new(ErrorKind::Overflow, "gdk cursor defaults: integer range");
        let result = (|| {
            if self.is_wayland() {
                let (size, origin) = wayland_cursor_size(env.as_deref());
                return Ok(GdkCursorDefaultsSnapshot { size, origin, revision: 0 });
            }
            let (mut size, mut origin) = match env.as_ref() {
                Some(v) => (cursor_integer_bytes(v.to_string_lossy().as_bytes())?, GdkCursorDefaultOrigin::Environment),
                None => {
                    let r = resources.as_ref().map_err(|_| res_err())?;
                    let sz = r.cursor_size.as_deref().map(cursor_integer_bytes).transpose()?.unwrap_or(0);
                    (sz, if r.cursor_size_file.is_some() { GdkCursorDefaultOrigin::ResourceFile } else { GdkCursorDefaultOrigin::ResourceManager })
                }
            };
            if size == 0 {
                let r = resources.as_ref().map_err(|_| res_err())?;
                if let Some(dpi) = r.font_dpi.as_deref() {
                    size = cursor_integer_bytes(dpi)?.checked_mul(CURSOR_POINT_HEIGHT).ok_or_else(ovf_err)? / CURSOR_POINTS_PER_INCH;
                    origin = GdkCursorDefaultOrigin::ResourceDpi;
                }
            }
            if size == 0 {
                let d = self.get_default_screen().0.geometry.get();
                size = i32::try_from(u32::from(d.width.min(d.height)) / CURSOR_SCREEN_DIMENSION_DIVISOR).map_err(|_| ovf_err())?;
                origin = GdkCursorDefaultOrigin::ScreenDimensions;
            }
            Ok(GdkCursorDefaultsSnapshot { size, origin, revision: 0 })
        })();
        self.identity().0.cursor_defaults.replace(Some(result));
    }

    fn apply_native_cursor_setting(&self, settings: &crate::settings::Settings) {
        use crate::settings::SettingValue;
        if self.is_closed() { return; }
        let identity = &self.0.identity.0;
        let prev_epoch = self.0.cursor_theme_epoch.get();
        let bad = || err_new(ErrorKind::InvalidArgument, "gdk cursor defaults: invalid setting");
        let theme = match settings.get(CURSOR_THEME_SETTING) {
            Ok(SettingValue::Text(Some(t))) => t,
            Ok(SettingValue::Text(None)) => return,
            _ => { identity.cursor_defaults.replace(Some(Err(bad()))); return; }
        };
        // Drop the RefCell read guard before a desktop theme change replaces the search.
        let current_search = self.0.cursor_theme_search.borrow().clone();
        if let Some(Ok(search)) = current_search {
            if search.theme.as_deref() != Some(std::ffi::OsStr::new(&theme)) {
                self.0.cursor_theme_epoch.set(OwnerId::new());
                self.0.cursor_theme_search.replace(Some(search.with_theme(&theme).map(Rc::new).map_err(Rc::new)));
            }
        }
        let prev = identity.cursor_defaults.borrow().clone().and_then(Result::ok);
        let size = match settings.get(CURSOR_SIZE_SETTING) {
            Ok(SettingValue::Integer(s)) if s > 0 => i32::try_from(s).map_err(|_| err_new(ErrorKind::InvalidArgument, "gdk cursor defaults: integer range")),
            Ok(SettingValue::Integer(s)) => {
                if prev.map(|v| i64::from(v.size)) != Some(s) && self.0.cursor_theme_epoch.get() == prev_epoch {
                    self.0.cursor_theme_epoch.set(OwnerId::new());
                }
                self.refresh_cursor_setting_if_changed(prev_epoch);
                return;
            }
            _ => Err(bad()),
        };
        let result = size.map(|size| match prev.filter(|p| p.size == size) {
            Some(p) => p,
            None => {
                let revision = identity.cursor_defaults_revision.get() + 1;
                identity.cursor_defaults_revision.set(revision);
                self.0.cursor_theme_epoch.set(OwnerId::new());
                GdkCursorDefaultsSnapshot { size, origin: GdkCursorDefaultOrigin::Settings, revision }
            }
        });
        identity.cursor_defaults.replace(Some(result));
        self.refresh_cursor_setting_if_changed(prev_epoch);
    }

    fn refresh_cursor_setting_if_changed(&self, previous: OwnerId) {
        if self.0.cursor_theme_epoch.get() != previous || self.0.cursor_refresh_pending.get() { self.refresh_cursor_theme(); }
    }

    fn bind_native_cursor_settings(&self, settings: &crate::settings::Settings) -> Result<(), ToolkitError> {
        self.observe_settings(settings, |n| n == CURSOR_SIZE_SETTING || n == CURSOR_THEME_SETTING, |d| {
            if let Ok(s) = d.get_settings() { d.apply_native_cursor_setting(&s); }
        })
    }

    pub(crate) fn cursor_defaults_snapshot(&self) -> Result<GdkCursorDefaultsSnapshot, ToolkitError> {
        if self.is_closed() { return Err(err_new(ErrorKind::Unavailable, "gdk cursor defaults: display closed")); }
        self.identity().0.cursor_defaults.borrow().clone().ok_or_else(|| err_new(ErrorKind::InvalidArgument, "gdk cursor defaults: unbound"))?
    }

    pub(crate) fn get_default_cursor_size(&self) -> Result<(u32, u32), ToolkitError> {
        let size = self.cursor_defaults_snapshot()?.size as u32;
        Ok((size, size))
    }
}

fn cursor_hotspot_option(text: &str) -> Result<i32, ToolkitError> {
    let bad = || err_new(ErrorKind::InvalidArgument, "gdk desktop: invalid hotspot");
    let bytes = text.as_bytes();
    let mut start = bytes.iter().position(|b| !CURSOR_INTEGER_WHITESPACE.contains(b)).unwrap_or(bytes.len());
    if matches!(bytes.get(start), Some(b'+' | b'-')) { start += 1; }
    if bytes.get(start).is_none_or(|b| !b.is_ascii_digit()) { return Err(bad()); }
    let value = cursor_integer_bytes(bytes).map_err(|_| bad())?;
    if value < 0 || value == i32::MAX { Err(bad()) } else { Ok(value) }
}

pub(crate) fn wayland_cursor_size(value: Option<&std::ffi::OsStr>) -> (i32, GdkCursorDefaultOrigin) {
    match value.and_then(|s| s.to_str()?.parse::<i32>().ok()) {
        Some(size @ 1..=256) => (size, GdkCursorDefaultOrigin::Environment),
        _ => (24, GdkCursorDefaultOrigin::WaylandDefault),
    }
}

#[cfg(test)]
#[path = "../tests/unit/gdk_desktop_input.rs"]
mod input_tests;

fn cursor_integer_bytes(bytes: &[u8]) -> Result<i32, ToolkitError> {
    let range = || err_new(ErrorKind::InvalidArgument, "gdk cursor defaults: integer range");
    let mut i = bytes.iter().position(|b| !CURSOR_INTEGER_WHITESPACE.contains(b)).unwrap_or(bytes.len());
    let neg = bytes.get(i) == Some(&b'-');
    if matches!(bytes.get(i), Some(b'-' | b'+')) { i += 1; }
    let limit = i64::from(i32::MAX) + i64::from(neg);
    let mut val = 0i64;
    while let Some(&d) = bytes.get(i).filter(|b| b.is_ascii_digit()) {
        val = val * 10 + i64::from(d - b'0');
        if val > limit { return Err(range()); }
        i += 1;
    }
    i32::try_from(if neg { -val } else { val }).map_err(|_| range())
}

const CURSOR_RESOURCE_PROPERTY: &[u8] = b"RESOURCE_MANAGER";
const CURSOR_RESOURCE_STRING_TYPE: u32 = 31;
const CURSOR_RESOURCE_BYTE_FORMAT: u8 = 8;
const MAX_CURSOR_RESOURCE_BYTES: usize = 1024 * 1024;
const MAX_CURSOR_RESOURCE_TOTAL_BYTES: usize = 16 * MAX_CURSOR_RESOURCE_BYTES;
const XRM_MAX_INCLUDE_DEPTH: usize = 100;
const CURSOR_RESOURCE_SPACE: [u8; 2] = [b' ', b'\t'];
const CURSOR_RESOURCE_CLASSES: [&[u8]; 2] = [b"Program", b"Name"];
const CURSOR_RESOURCE_QUERY_COUNT: usize = 11;
const CURSOR_RESOURCE_NAMES: [[&[u8]; 2]; CURSOR_RESOURCE_QUERY_COUNT] = [
    [b"Xcursor", b"size"], [b"Xft", b"dpi"], [b"Xft", b"antialias"], [b"Xft", b"hinting"],
    [b"Xft", b"hintstyle"], [b"Xft", b"rgba"], [b"Xcursor", b"core"], [b"Xcursor", b"anim"],
    [b"Xcursor", b"dither"], [b"Xcursor", b"theme"], [b"Xcursor", b"resized"],
];

#[derive(Debug)]
pub struct GdkXResourceValue { pub value: Vec<u8>, pub file: Option<std::path::PathBuf> }
#[derive(Debug, Default)]
pub struct GdkXftResources {
    pub antialias: Option<GdkXResourceValue>, pub hinting: Option<GdkXResourceValue>,
    pub hintstyle: Option<GdkXResourceValue>, pub rgba: Option<GdkXResourceValue>,
}
#[derive(Debug, Default)]
pub struct GdkCursorPolicyResources {
    pub core: Option<GdkXResourceValue>, pub anim: Option<GdkXResourceValue>,
    pub dither: Option<GdkXResourceValue>, pub theme: Option<GdkXResourceValue>, pub resized: Option<GdkXResourceValue>,
}
#[derive(Debug)]
pub struct GdkCursorResources {
    pub cursor_size: Option<Vec<u8>>, pub font_dpi: Option<Vec<u8>>,
    pub xft: GdkXftResources, pub policy: GdkCursorPolicyResources,
    pub cursor_size_file: Option<std::path::PathBuf>, pub font_dpi_file: Option<std::path::PathBuf>,
}

impl GdkNativeDisplay {
    pub async fn read_cursor_resources(&self) -> Result<Rc<GdkCursorResources>, Rc<ToolkitError>> {
        let (home, overlay, root) = (std::env::var_os("HOME"), std::env::var_os("XENVIRONMENT"), self.0.resource_root);
        let result = async {
            let inv = || err_new(ErrorKind::InvalidProperty, "gdk cursor resource: invalid property");
            let stale = || err_new(ErrorKind::Stale, "gdk cursor resource: stale");
            let name = crate::x11::X11AtomName::new(CURSOR_RESOURCE_PROPERTY.to_vec())?;
            let crate::x11::X11DesktopResult::Property(prop) = self.execute(crate::x11::X11DesktopOperation::ReadProperty { window: Some(root), name }).await? else {
                return Err(inv());
            };
            if self.is_closed() { return Err(stale()); }
            let base = match prop.filter(|p| p.property_type.is_some()) {
                Some(p) => {
                    if p.property_type.is_none_or(|k| k.id() != CURSOR_RESOURCE_STRING_TYPE)
                        || p.format != CURSOR_RESOURCE_BYTE_FORMAT || p.bytes_after != 0 { return Err(inv()); }
                    let data = p.data.as_ref().ok_or_else(inv)?.encoded();
                    if data.len() > MAX_CURSOR_RESOURCE_BYTES { return Err(err_new(ErrorKind::Overflow, "gdk cursor resource: limit")); }
                    Some(data.to_vec())
                }
                None => None,
            };
            let [size, dpi, antialias, hinting, hintstyle, rgba, core, anim, dither, theme, resized] =
                cursor_resource_file_layers(home, overlay, base)?;
            if self.is_closed() { return Err(stale()); }
            let val = |v: Option<CursorResourceValue>| v.map(|v| GdkXResourceValue { value: v.value, file: v.file });
            let (size, dpi) = (val(size), val(dpi));
            Ok(GdkCursorResources {
                cursor_size_file: size.as_ref().and_then(|s| s.file.clone()),
                cursor_size: size.map(|s| s.value),
                font_dpi_file: dpi.as_ref().and_then(|d| d.file.clone()),
                font_dpi: dpi.map(|d| d.value),
                xft: GdkXftResources { antialias: val(antialias), hinting: val(hinting), hintstyle: val(hintstyle), rgba: val(rgba) },
                policy: GdkCursorPolicyResources { core: val(core), anim: val(anim), dither: val(dither), theme: val(theme), resized: val(resized) },
            })
        }.await;
        result.map(Rc::new).map_err(Rc::new)
    }

    async fn initialize_native_cursor_policy(&self, env: &[Option<std::ffi::OsString>; 3], resources: &Result<Rc<GdkCursorResources>, Rc<ToolkitError>>) {
        use crate::x11_worker::{X11Operation, X11OperationResult};
        let result = async {
            let stale = || err_new(ErrorKind::Stale, "gdk cursor policy: stale");
            if self.is_closed() { return Err(stale()); }
            let policy_res = match resources {
                Ok(r) => Some(&r.policy),
                Err(e) if env.iter().any(Option::is_none) => return Err(err_msg(ErrorKind::InvalidArgument, format!("gdk cursor policy: resources: {:?}", e.clone()))),
                Err(_) => None,
            };
            let res_vals = policy_res.map(|p| [&p.core, &p.anim, &p.dither]);
            let values: [Option<&[u8]>; 3] = std::array::from_fn(|i| {
                env[i].as_ref().map(|v| v.as_encoded_bytes()).or_else(|| Some(res_vals?[i].as_ref()?.value.as_slice()))
            });
            let mut policy = crate::x11::X11CursorPolicy::default();
            policy.prefer_argb = values[0].and_then(cursor_policy_boolean) != Some(true);
            policy.animate = policy.prefer_argb && values[1].and_then(cursor_policy_boolean) != Some(false);
            if let Some(v) = values[2] {
                policy.dither = match until_nul(v) {
                    b"median" => crate::x11::X11CursorDither::Median,
                    b"ordered" => crate::x11::X11CursorDither::Ordered,
                    b"diffuse" => crate::x11::X11CursorDither::Diffuse,
                    _ => crate::x11::X11CursorDither::Threshold,
                };
            }
            let pw = |e: ToolkitError| err_msg(ErrorKind::InvalidArgument, format!("gdk cursor policy: worker: {e:?}"));
            let pending = self.worker().submit(X11Operation::ConfigureCursorPolicy(policy)).map_err(|r| pw(r.error))?;
            match pending.await.map_err(pw)? {
                X11OperationResult::CursorPolicyChanged { current, .. } if current == policy => {}
                _ => return Err(err_new(ErrorKind::InvalidArgument, "gdk cursor policy: wrong reply")),
            }
            if self.is_closed() { return Err(stale()); }
            Ok(())
        }.await;
        self.0.cursor_policy_failure.replace(result.err().map(Rc::new));
    }
}

fn cursor_policy_boolean(value: &[u8]) -> Option<bool> {
    match value.first()?.to_ascii_lowercase() {
        b't' | b'y' | b'1' => Some(true),
        b'f' | b'n' | b'0' => Some(false),
        b'o' => match value.get(1)?.to_ascii_lowercase() { b'n' => Some(true), b'f' => Some(false), _ => None },
        _ => None,
    }
}

struct CursorResourceValue { rank: [u8; 2], value: Vec<u8>, file: Option<std::path::PathBuf> }
type CursorResourceValues = [Option<CursorResourceValue>; CURSOR_RESOURCE_QUERY_COUNT];
#[derive(Clone, Copy)]
struct CursorResourceComponent<'a> { loose: bool, name: &'a [u8] }
struct CursorResourcePattern<'a> { components: [Option<CursorResourceComponent<'a>>; 2], length: usize }

fn cursor_resource_pattern(mut bytes: &[u8]) -> Option<CursorResourcePattern<'_>> {
    while bytes.last().is_some_and(|b| CURSOR_RESOURCE_SPACE.contains(b)) { bytes = &bytes[..bytes.len() - 1]; }
    let mut pat = CursorResourcePattern { components: [None; 2], length: 0 };
    let mut i = 0;
    while i < bytes.len() {
        let mut loose = false;
        while bytes.get(i).is_some_and(|b| matches!(*b, b'.' | b'*')) { loose |= bytes[i] == b'*'; i += 1; }
        let start = i;
        while bytes.get(i).is_some_and(|b| !matches!(*b, b'.' | b'*')) {
            if !bytes[i].is_ascii_graphic() { return None; }
            i += 1;
        }
        if i == start { return None; }
        if pat.length < 2 { pat.components[pat.length] = Some(CursorResourceComponent { loose, name: &bytes[start..i] }); }
        pat.length += 1;
        if i == bytes.len() && &bytes[start..i] == b"?" { return None; }
    }
    (pat.length != 0).then_some(pat)
}

fn cursor_resource_rank(c: CursorResourceComponent<'_>, name: &[u8], class: &[u8]) -> Option<u8> {
    let r = if c.name == name { 3 } else if c.name == class { 2 } else if c.name == b"?" { 1 } else { return None };
    Some(r * 2 + u8::from(!c.loose))
}

fn cursor_resource_match(pat: &CursorResourcePattern<'_>, names: [&[u8]; 2]) -> Option<[u8; 2]> {
    let first = pat.components[0]?;
    match pat.length {
        1 if first.loose => Some([0, cursor_resource_rank(first, names[1], CURSOR_RESOURCE_CLASSES[1])?]),
        2 => Some([cursor_resource_rank(first, names[0], CURSOR_RESOURCE_CLASSES[0])?, cursor_resource_rank(pat.components[1]?, names[1], CURSOR_RESOURCE_CLASSES[1])?]),
        _ => None,
    }
}

fn cursor_resource_value(bytes: &[u8], index: &mut usize, capture: bool, codeset: XrmCodeset) -> Vec<u8> {
    let (mut value, mut leading) = (Vec::new(), true);
    while let Some(&byte) = bytes.get(*index) {
        let width = codeset.character_width(bytes, *index);
        if width > 1 {
            if capture { value.extend_from_slice(&bytes[*index..*index + width]); }
            *index += width; leading = false; continue;
        }
        *index += 1;
        if byte == b'\n' { break; }
        if leading && CURSOR_RESOURCE_SPACE.contains(&byte) { continue; }
        let out = if byte == b'\\' {
            let Some(&esc) = bytes.get(*index) else { break; };
            *index += 1;
            if esc == b'\n' { continue; }
            leading = false;
            if esc == b'n' { Some(b'\n') }
            else if esc == b'\\' { Some(b'\\') }
            else if (b'0'..=b'7').contains(&esc) {
                let (mut oct, mut cnt) = (u16::from(esc - b'0'), 1);
                while cnt < 3 && bytes.get(*index).is_some_and(|b| (b'0'..=b'7').contains(b)) {
                    oct = oct * 8 + u16::from(bytes[*index] - b'0'); *index += 1; cnt += 1;
                }
                if cnt == 3 { Some(oct as u8) } else { if capture { value.extend_from_slice(&bytes[*index - cnt..*index]); } None }
            } else { Some(esc) }
        } else { leading = false; Some(byte) };
        if let Some(o) = out.filter(|_| capture) { value.push(o); }
    }
    value
}

struct XrmParse { codeset: XrmCodeset, total: usize }

fn cursor_resource_parse(bytes: &[u8], file: Option<&std::path::Path>, depth: usize, parse: &mut XrmParse, values: &mut CursorResourceValues) -> Result<(), ToolkitError> {
    let lim = || err_new(ErrorKind::Overflow, "gdk cursor file: limit");
    if bytes.len() > MAX_CURSOR_RESOURCE_BYTES { return Err(lim()); }
    parse.total += bytes.len();
    if parse.total > MAX_CURSOR_RESOURCE_TOTAL_BYTES { return Err(lim()); }
    let bytes = until_nul(bytes);
    let mut index = 0;
    while index < bytes.len() {
        while bytes.get(index).is_some_and(|b| CURSOR_RESOURCE_SPACE.contains(b) || *b == b'\n') { index += 1; }
        let Some(&first) = bytes.get(index) else { break; };
        let end = parse.codeset.find(&bytes[index..], b'\n').map_or(bytes.len(), |o| index + o);
        if first == b'!' || first == b'#' {
            if let Some(quoted) = bytes[index + 1..end].trim_ascii_start().strip_prefix(b"include").filter(|_| first == b'#').and_then(|r| r.trim_ascii_start().strip_prefix(b"\"")) {
                if let Some(close) = parse.codeset.find(quoted, b'"') {
                    cursor_resource_include(&quoted[..close], file, depth, parse, values)?;
                }
            }
            index = end; continue;
        }
        let Some(colon) = parse.codeset.find(&bytes[index..end], b':').map(|o| index + o) else { index = end; continue; };
        let pat = cursor_resource_pattern(&bytes[index..colon]);
        index = colon + 1;
        let ranks = CURSOR_RESOURCE_NAMES.map(|names| pat.as_ref().and_then(|p| cursor_resource_match(p, names)));
        let winners: [_; CURSOR_RESOURCE_QUERY_COUNT] = std::array::from_fn(|s| ranks[s].filter(|r| values[s].as_ref().is_none_or(|o| *r >= o.rank)));
        let value = cursor_resource_value(bytes, &mut index, winners.iter().any(Option::is_some), parse.codeset);
        for (slot, rank) in winners.into_iter().enumerate() {
            if let Some(rank) = rank {
                values[slot] = Some(CursorResourceValue { rank, file: file.map(std::path::Path::to_owned), value: value.clone() });
            }
        }
    }
    Ok(())
}

fn cursor_resource_include(name: &[u8], base: Option<&std::path::Path>, depth: usize, parse: &mut XrmParse, values: &mut CursorResourceValues) -> Result<(), ToolkitError> {
    if name.is_empty() || depth >= XRM_MAX_INCLUDE_DEPTH { return Ok(()); }
    #[cfg(unix)]
    let name_buf = { use std::os::unix::ffi::OsStrExt; std::path::PathBuf::from(std::ffi::OsStr::from_bytes(name)) };
    #[cfg(not(unix))]
    let name_buf = std::path::PathBuf::from(String::from_utf8_lossy(name).into_owned());
    let name = name_buf.as_path();
    let path = match base.and_then(std::path::Path::parent).filter(|d| !d.as_os_str().is_empty()) {
        Some(dir) if !name.is_absolute() => dir.join(name),
        _ => name.to_owned(),
    };
    let Some(bytes) = cursor_resource_read_file(&path, MAX_CURSOR_RESOURCE_BYTES)? else { return Ok(()); };
    cursor_resource_parse(&bytes, Some(&path), depth + 1, parse, values)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum XrmCodeset { Bytes, ShiftJis, DoubleByte, Gb18030 }
impl XrmCodeset {
    fn from_environment() -> Self {
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().filter_map(|n| std::env::var(n).ok()).find(|v| !v.is_empty()).unwrap_or_default();
        let cs = locale.split_once('.').map_or("", |(_, r)| r.split('@').next().unwrap_or_default()).to_ascii_lowercase().replace(['-', '_'], "");
        match cs.as_str() {
            "sjis" | "shiftjis" | "cp932" | "windows31j" => Self::ShiftJis,
            "big5" | "big5hkscs" | "gbk" | "cp936" | "cp949" | "cp950" | "uhc" => Self::DoubleByte,
            "gb18030" => Self::Gb18030,
            _ => Self::Bytes,
        }
    }
    fn character_width(self, bytes: &[u8], i: usize) -> usize {
        let (lead, next) = (bytes[i], bytes.get(i + 1).copied());
        let w = match self {
            Self::ShiftJis if matches!(lead, 0x81..=0x9f | 0xe0..=0xfc) => 2,
            Self::DoubleByte if matches!(lead, 0x81..=0xfe) => 2,
            Self::Gb18030 if matches!(lead, 0x81..=0xfe) => if next.is_some_and(|b| b.is_ascii_digit()) { 4 } else { 2 },
            _ => 1,
        };
        w.min(bytes.len() - i)
    }
    fn find(self, bytes: &[u8], wanted: u8) -> Option<usize> {
        let mut i = 0;
        while i < bytes.len() {
            let w = self.character_width(bytes, i);
            if w == 1 && bytes[i] == wanted { return Some(i); }
            i += w;
        }
        None
    }
}

fn cursor_resource_file_path(home: &Option<std::ffi::OsString>, suffix: &[u8]) -> Result<std::path::PathBuf, ToolkitError> {
    let mut path = home.clone().unwrap_or_default();
    #[cfg(unix)]
    { use std::os::unix::ffi::OsStrExt; path.push(std::ffi::OsStr::from_bytes(suffix)); }
    #[cfg(not(unix))]
    path.push(String::from_utf8_lossy(suffix).as_ref());
    Ok(std::path::PathBuf::from(path))
}

fn cursor_resource_read_file(path: &std::path::Path, limit: usize) -> Result<Option<Vec<u8>>, ToolkitError> {
    use std::io::Read;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    { use std::os::unix::fs::OpenOptionsExt; opts.custom_flags(0x800); }
    let Ok(file) = opts.open(path) else { return Ok(None); };
    if !file.metadata().is_ok_and(|m| m.is_file()) { return Ok(None); }
    let mut bytes = Vec::new();
    if file.take(limit as u64 + 1).read_to_end(&mut bytes).is_err() { return Ok(None); }
    if bytes.len() > limit { return Err(err_new(ErrorKind::Overflow, "gdk cursor file: limit")); }
    Ok(Some(bytes))
}

fn cursor_resource_home(home: Option<std::ffi::OsString>) -> Option<std::ffi::OsString> {
    if home.is_some() { return home; }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let (key, by_name) = match std::env::var_os("USER") {
            Some(u) => (u.into_vec(), true),
            None => (current_user_id()?.to_string().into_bytes(), false),
        };
        let entry = std::process::Command::new("getent").arg("passwd").arg(std::ffi::OsString::from_vec(key.clone()))
            .stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| o.stdout)
            .or_else(|| std::fs::read("/etc/passwd").ok())?;
        let field = if by_name { 0 } else { 2 };
        entry.split(|b| *b == b'\n').map(|l| l.split(|b| *b == b':').collect::<Vec<_>>())
            .find(|f| f.len() > 5 && f[field] == key.as_slice()).map(|f| std::ffi::OsString::from_vec(f[5].to_vec()))
    }
    #[cfg(not(unix))]
    {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
    }
}

#[cfg(unix)]
fn current_user_id() -> Option<u32> {
    std::fs::read_to_string("/proc/self/status").ok()?.lines()
        .find_map(|l| l.strip_prefix("Uid:"))?.split_whitespace().next()?.parse().ok()
}

fn cursor_resource_file_layers(home: Option<std::ffi::OsString>, overlay: Option<std::ffi::OsString>, base: Option<Vec<u8>>) -> Result<CursorResourceValues, ToolkitError> {
    let mut values = std::array::from_fn(|_| None);
    let mut parse = XrmParse { codeset: XrmCodeset::from_environment(), total: 0 };
    let home = if base.is_none() || overlay.is_none() { cursor_resource_home(home) } else { home };
    match base {
        Some(b) => cursor_resource_parse(&b, None, 0, &mut parse, &mut values)?,
        None => {
            let path = cursor_resource_file_path(&home, b"/.Xdefaults")?;
            if let Some(b) = cursor_resource_read_file(&path, MAX_CURSOR_RESOURCE_BYTES)? {
                cursor_resource_parse(&b, Some(&path), 0, &mut parse, &mut values)?;
            }
        }
    }
    let overlay = match overlay {
        Some(o) => std::path::PathBuf::from(o),
        #[cfg(not(target_os = "linux"))]
        None => return Err(err_new(ErrorKind::Unsupported, "gdk cursor file: unsupported platform")),
        #[cfg(target_os = "linux")]
        None => {
            let unavail = || err_new(ErrorKind::Unavailable, "gdk cursor file: hostname unavailable");
            let hostname = cursor_resource_read_file(std::path::Path::new("/proc/sys/kernel/hostname"), 256)?.ok_or_else(unavail)?;
            let hostname = hostname.strip_suffix(b"\n").unwrap_or(&hostname);
            if hostname.contains(&0) { return Err(unavail()); }
            let mut suffix = b"/.Xdefaults-".to_vec();
            suffix.extend_from_slice(hostname);
            cursor_resource_file_path(&home, &suffix)?
        }
    };
    if let Some(b) = cursor_resource_read_file(&overlay, MAX_CURSOR_RESOURCE_BYTES)? {
        cursor_resource_parse(&b, Some(overlay.as_path()), 0, &mut parse, &mut values)?;
    }
    Ok(values)
}

pub(crate) struct GdkNativeInputDescription {
    pub observation: std::sync::Arc<crate::x11::input::X11InputDetails>,
    #[allow(dead_code)] pub classification: crate::gdk_device::GdkNativeInputClassification,
    pub descriptor: Result<crate::gdk_device::GdkDeviceDescriptor, ToolkitError>,
}

#[derive(Debug)]
pub(crate) struct GdkNativeInputPointer { pub observation: crate::x11::input::X11InputPointer, pub modifiers: u32 }

impl GdkNativeScreen {
    pub(crate) fn get_prepared_keymap(&self) -> Result<Option<crate::gdk_keymap::GdkKeymap>, Rc<ToolkitError>> {
        let closed = || Rc::new(err_new(ErrorKind::Unavailable, "gdk keymap: closed"));
        let display = self.desktop().ok_or_else(closed)?;
        if display.identity() != self.get_display() { return Err(Rc::new(err_new(ErrorKind::Stale, "gdk keymap: stale"))); }
        let res = display.get_prepared_keymap();
        if res.is_ok() && self.get_display().is_closed() { return Err(closed()); }
        res
    }
}

#[derive(Default)]
struct NativeKeymapRefreshState { pending: RefCell<Vec<crate::x11::X11Event>>, active: Cell<bool> }

const WINDOW_MANAGER_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);
const INPUT_ALL_DEVICES: u16 = 0;
const INPUT_DEVICE_CHANGED: u16 = 1;
const INPUT_HIERARCHY_CHANGED: u16 = 11;
const INPUT_PROPERTY_EVENT: u16 = 12;
const INPUT_HIERARCHY_EVENTS: u32 = (1 << INPUT_DEVICE_CHANGED) | (1 << INPUT_HIERARCHY_CHANGED) | (1 << INPUT_PROPERTY_EVENT);
const VISIBILITY_NOTIFY_EVENT: u8 = 15;

fn little_u16(bytes: &[u8], o: usize) -> Option<u16> { Some(u16::from_le_bytes(bytes.get(o..o + 2)?.try_into().ok()?)) }
fn little_u32(bytes: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(bytes.get(o..o + 4)?.try_into().ok()?)) }

fn selecting_window(window: &crate::gdk_window::GdkWindow, mut event: crate::gdk_event::GdkEvent, device: &crate::gdk_device::GdkDevice) -> Option<(crate::gdk_window::GdkWindow, crate::gdk_event::GdkEvent)> {
    use crate::gdk_event::{GdkEventMask, GdkEventPoint, GdkEventType};
    let selects = |c: &crate::gdk_window::GdkWindow| {
        let sel = c.get_events();
        match event.get_event_type() {
            GdkEventType::Scroll => scroll_selected(&event, sel),
            GdkEventType::ButtonPress => sel.contains(GdkEventMask::BUTTON_PRESS),
            GdkEventType::ButtonRelease => sel.contains(GdkEventMask::BUTTON_RELEASE),
            _ => sel.selects_motion(event.get_state().unwrap_or(0)),
        }
    };
    if device.grab_info_libgtk_only().ok().flatten().is_some() || selects(window) { return Some((window.clone(), event)); }
    let button = matches!(event.get_event_type(), GdkEventType::ButtonPress | GdkEventType::ButtonRelease);
    let (mut target, mut offset) = (window.clone(), Some(GdkEventPoint::default()));
    while !selects(&target) {
        offset = offset.zip(target.logical_position()).map(|(o, (x, y))| GdkEventPoint { x: o.x + x, y: o.y + y });
        let Some(parent) = target.logical_parent_window() else {
            return (button && !target.embedding_at_root()).then(|| (window.clone(), event));
        };
        target = parent;
    }
    let Some(offset) = offset else { return button.then(|| (window.clone(), event)); };
    event.retarget_native(&target, offset).ok()?;
    Some((target, event))
}

fn core_pointer_selection(window: &crate::gdk_window::GdkWindow, event: crate::gdk_event::GdkEvent) -> Option<crate::gdk_event::GdkEvent> {
    use crate::gdk_event::GdkEventType;
    let ptr = matches!(event.get_event_type(), GdkEventType::ButtonPress | GdkEventType::ButtonRelease | GdkEventType::Scroll);
    match event.get_device() {
        Some(dev) if ptr => selecting_window(window, event, &dev).map(|(_, e)| e),
        _ => Some(event),
    }
}

fn scroll_selected(event: &crate::gdk_event::GdkEvent, selected: crate::gdk_event::GdkEventMask) -> bool {
    use crate::gdk_event::{GdkEventMask, GdkScrollDirection};
    let smooth = selected.contains(GdkEventMask::SMOOTH_SCROLL);
    if !smooth && !selected.contains(GdkEventMask::SCROLL) { return false; }
    match event.get_scroll_direction() {
        Some(GdkScrollDirection::Smooth) => smooth,
        _ => !(smooth && event.get_pointer_emulated()),
    }
}

fn native_event_window(event: &crate::x11::X11Event) -> Option<u32> {
    use crate::x11::X11EventKind as K;
    Some(match &event.kind {
        K::Input(i) => i.window,
        K::Crossing(c) => c.window,
        K::Focus { window, .. } | K::Expose { window, .. } | K::Destroy { window, .. }
        | K::Map { window, .. } | K::Unmap { window, .. } | K::Reparent { window, .. }
        | K::Configure { window, .. } | K::PropertyChanged { window, .. } | K::ClientMessage { window, .. } => *window,
        K::SelectionCleared { owner_window, .. } => *owner_window,
        K::SelectionRequested(r) => r.owner_window,
        K::SelectionNotified(r) => r.requestor_window,
        K::CloseRequested { window, .. } | K::TakeFocusRequested { window, .. } => window.id(),
        K::SelectionOwnerChanged(c) => c.window.id(),
        K::Damage(d) => d.drawable,
        K::Opaque { event_type, bytes } if *event_type == VISIBILITY_NOTIFY_EVENT => little_u32(bytes, 4)?,
        _ => return None,
    })
}

struct GdkNativeEventPoller { display: WeakGdkNativeDisplay, queues: crate::gdk_event::WeakGdkEventQueues }
impl crate::gdk_event::GdkEventPoller for GdkNativeEventPoller {
    fn poll_event(&self, display: &GdkDisplay) -> Result<Option<crate::gdk_event::GdkEvent>, ToolkitError> {
        let closed = || err_new(ErrorKind::Unavailable, "gdk event: display closed");
        let (Some(native), Some(queues)) = (self.display.upgrade(), self.queues.upgrade()) else { return Err(closed()); };
        if native.identity() != *display { return Err(err_new(ErrorKind::ForeignChild, "gdk event: foreign display")); }
        let fetch = async {
            use crate::x11::X11EventKind::{Configure, Expose, Opaque};
            // Resizing uncovers or obscures children between Configure events.
            // Translate the burst in order, yielding at input or after 128 events.
            const RESIZE_BATCH: usize = 128;
            let mut resizing = false;
            let mut count = 0;
            while native.has_pending().await? {
                match native.peek_queued_event().map(|e| e.kind) {
                    Some(Configure { .. }) => resizing = true,
                    Some(Expose { .. } | Opaque { event_type: VISIBILITY_NOTIFY_EVENT, .. }) if resizing => {}
                    _ if resizing && queues.has_display_events(display) => break,
                    _ => resizing = false,
                }
                native.translate_next_native(&queues).await?;
                count += 1;
                if (!resizing || count >= RESIZE_BATCH) && queues.has_display_events(display) { break; }
            }
            Ok::<(), GdkNativeDesktopError>(())
        };
        match native.worker().wait_native(fetch) { Ok(Ok(())) => Ok(None), _ => Err(closed()) }
    }
}

struct EventSourceState {
    display: GdkDisplay, queues: crate::gdk_event::WeakGdkEventQueues, context: crate::context::WeakMainContext,
    dispatch_scheduled: Cell<bool>, source: RefCell<Option<std::task::Waker>>,
}
impl EventSourceState {
    fn schedule_dispatch(self: &Rc<Self>) {
        let Some(ctx) = self.context.upgrade() else { return; };
        self.dispatch_scheduled.set(true);
        let state = self.clone();
        ctx.post(move || {
            state.dispatch_scheduled.set(false);
            let Some(queues) = state.queues.upgrade() else { return; };
            if let Some(w) = state.source.borrow().clone() { w.wake(); }
            queues.dispatch_display_event(&state.display);
            if !state.dispatch_scheduled.get() && queues.has_display_events(&state.display) { state.schedule_dispatch(); }
        });
    }
}

struct GdkEventSource { native: WeakGdkNativeDisplay, state: Rc<EventSourceState> }
impl std::future::Future for GdkEventSource {
    type Output = ();
    fn poll(self: std::pin::Pin<&mut Self>, task: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        use std::task::Poll;
        let state = &self.state;
        let (Some(native), Some(queues)) = (self.native.upgrade(), state.queues.upgrade()) else { return Poll::Ready(()); };
        if native.is_closed() || !queues.watch_display(&state.display, task.waker()) { return Poll::Ready(()); }
        state.source.replace(Some(task.waker().clone()));
        if !queues.has_handler() || state.dispatch_scheduled.get() { return Poll::Pending; }
        loop {
            match queues.prepare_display(&state.display) {
                Ok(true) => { state.schedule_dispatch(); return Poll::Pending; }
                Ok(false) => {}
                Err(_) if native.is_closed() => return Poll::Ready(()),
                Err(_) => return Poll::Pending,
            }
            if queues.display_paused(&state.display) { return Poll::Pending; }
            match native.worker().register_event_waker(task.waker()) {
                crate::x11_worker::EventInboxWatch::Waiting => return Poll::Pending,
                crate::x11_worker::EventInboxWatch::Ready => continue,
                crate::x11_worker::EventInboxWatch::Closed => return Poll::Ready(()),
            }
        }
    }
}

impl GdkNativeDisplay {
    async fn input_query(&self, op: crate::x11_worker::X11Operation) -> Result<crate::x11_worker::X11OperationResult, GdkNativeDesktopError> {
        self.identity().ensure_open().map_err(nd_desktop)?;
        let res = self.submit(op).await?;
        if self.is_closed() { return Err(nd_stale()); }
        Ok(res)
    }

    pub async fn query_input_devices(&self) -> Result<std::sync::Arc<crate::x11::input::X11InputDiscovery>, GdkNativeDesktopError> {
        match self.input_query(crate::x11_worker::X11Operation::QueryInputDevices).await? {
            crate::x11_worker::X11OperationResult::InputDevices(o) => Ok(o), _ => Err(nd_wrong()),
        }
    }

    pub(crate) async fn query_input_description(&self, device: crate::x11::input::X11InputDeviceId) -> Result<GdkNativeInputDescription, GdkNativeDesktopError> {
        let crate::x11_worker::X11OperationResult::InputDetails(observation) = self.input_query(crate::x11_worker::X11Operation::QueryInputDetails(device)).await? else {
            return Err(nd_wrong());
        };
        let classification = crate::gdk_device::classify_native_input(&observation).map_err(nd_device)?;
        let descriptor = crate::gdk_device::native_device_descriptor(&observation, &classification, &mut self.0.device_atoms.borrow_mut());
        Ok(GdkNativeInputDescription { observation, classification, descriptor })
    }

    pub(crate) async fn query_input_pointer(&self, device: crate::x11::input::X11InputDeviceId, window: crate::x11::X11PeerWindow) -> Result<GdkNativeInputPointer, GdkNativeDesktopError> {
        let crate::x11_worker::X11OperationResult::InputPointer(observation) = self.input_query(crate::x11_worker::X11Operation::QueryInputPointer { device, window }).await? else {
            return Err(nd_wrong());
        };
        Ok(GdkNativeInputPointer { modifiers: crate::gdk_device::native_input_modifier_state(&observation), observation })
    }

    pub(crate) async fn prepare_keymap(&self) -> Result<crate::gdk_keymap::GdkKeymap, Rc<ToolkitError>> {
        if self.is_closed() { return Err(Rc::new(err_new(ErrorKind::Unavailable, "gdk keymap: closed"))); }
        if self.0.keymap_preparing.replace(true) { return Err(Rc::new(err_new(ErrorKind::Busy, "gdk keymap: busy"))); }
        let _guard = ResetOnDrop(&self.0.keymap_preparing);
        self.prepare_keymap_events().await;
        let stale = || err_new(ErrorKind::Stale, "gdk keymap: stale");
        let outcome = if self.is_closed() { Err(stale()) } else { crate::gdk_keymap::GdkKeymap::get_for_display(self).await }
            .and_then(|km| if !self.is_closed() && km.native_source_revision(self).is_ok() && self.cached_keymap().is_some_and(|a| a.same_keymap(&km)) { Ok(km) } else { Err(stale()) })
            .map_err(Rc::new);
        self.0.keymap_failure.replace(outcome.as_ref().err().cloned());
        outcome
    }

    pub(crate) fn get_prepared_keymap(&self) -> Result<Option<crate::gdk_keymap::GdkKeymap>, Rc<ToolkitError>> {
        if self.is_closed() { return Err(Rc::new(err_new(ErrorKind::Unavailable, "gdk keymap: closed"))); }
        if let Some(km) = self.cached_keymap() { km.native_source_revision(self).map_err(Rc::new)?; return Ok(Some(km)); }
        if let Some(err) = self.0.keymap_failure.borrow().clone() { return Err(err); }
        if self.0.keymap_preparing.get() { return Err(Rc::new(err_new(ErrorKind::Busy, "gdk keymap: busy"))); }
        Ok(None)
    }

    fn observe_native_mapping(&self, event: &crate::x11::X11Event) {
        if !matches!(&event.kind, crate::x11::X11EventKind::MappingChanged(_) | crate::x11::X11EventKind::Xkb(_)) { return; }
        let Some(km) = self.cached_keymap() else { return; };
        km.invalidate_native_mapping();
        self.0.keymap_refresh.pending.borrow_mut().push(event.clone());
    }

    pub(crate) async fn refresh_native_keymap(&self) {
        let state = &self.0.keymap_refresh;
        if self.is_closed() || state.active.get() { return; }
        let Some(map) = self.cached_keymap() else { return; };
        if !map.native_mapping_pending() && state.pending.borrow().is_empty() { return; }
        state.active.set(true);
        let _active = ResetOnDrop(&state.active);
        let events = std::mem::take(&mut *state.pending.borrow_mut());
        drop(map.refresh_native_mapping(&events).await);
    }

    pub(crate) fn keymap_event_selection(&self) -> Option<crate::gdk_keymap::GdkKeymapEventSelection> { self.0.keymap_events.borrow().clone() }

    async fn prepare_keymap_events(&self) {
        if self.keymap_event_selection().is_some_and(|p| p.is_ok()) && !self.is_closed() { return; }
        let outcome = async {
            if self.is_closed() { return Err(err_new(ErrorKind::Unavailable, "gdk keymap: closed")); }
            let op = crate::x11_worker::X11Operation::Desktop(crate::x11::X11DesktopOperation::Native(crate::x11::X11NativeDesktopOperation::XkbSelectEvents));
            let kw = |e: ToolkitError| err_msg(ErrorKind::InvalidArgument, format!("gdk keymap: worker: {e:?}"));
            match self.0.worker.submit(op).map_err(|e| kw(e.error))?.await.map_err(kw)? {
                crate::x11_worker::X11OperationResult::Desktop(crate::x11::X11DesktopResult::Native(crate::x11::X11NativeDesktopResult::XkbEvents(s))) => Ok(s),
                _ => Err(err_new(ErrorKind::InvalidArgument, "gdk keymap: invalid reply")),
            }
        }.await;
        self.0.keymap_events.replace(Some(Rc::new(outcome)));
    }

    pub async fn translate_next_native(&self, queues: &crate::gdk_event::GdkEventQueues) -> Result<bool, GdkNativeDesktopError> {
        use crate::x11::X11EventKind as K;
        self.ensure_open()?;
        self.retry_deferred_motion(queues);
        let Some(message) = self.pop_queued_observed_event() else { return Ok(false); };
        let Some(event) = observed_event(&message) else { return Ok(true); };
        if self.0.output_watch.get().is_some_and(|w| w.matches(&event)) {
            if matches!(event.kind, K::ClientMessage { .. }) { self.watch_new_settings_manager().await?; }
            let opts = self.0.output_options.borrow().clone();
            self.refresh_outputs(opts).await?;
        }
        let lookup = |id: u32| self.native_window_registry().and_then(|r| r.lookup_native_window(id));
        if let K::Generic(generic) = &event.kind {
            let dev_win = crate::gdk_window::input_event_window(generic)
                .filter(|_| Some(generic.extension_opcode()) == self.0.input_opcode.get()).and_then(lookup);
            let Some(window) = dev_win else { self.handle_input_generic(generic).await; return Ok(true); };
            window.move_resize_input_event(generic);
            let ctx = crate::gdk_window::GdkNativeTranslation {
                queues, keymap: self.cached_keymap(), release_repeats: false,
                window_manager: self.window_manager_present(&window).await,
            };
            if let Ok(events) = window.translate_input_device_event(generic, &ctx).await {
                for ev in events { self.queue_device_event(queues, &message, &window, ev); }
            }
            return Ok(true);
        }
        let Some(window) = native_event_window(&event).and_then(lookup) else { return Ok(true); };
        if let K::Input(input) = &event.kind && input.kind == crate::x11::X11InputKind::Motion {
            if self.is_wayland()
                && u32::from(input.state) & crate::gdk_event::GDK_BUTTON1_MASK != 0
                && window.get_event_compression()
                && let Some(next) = self.peek_queued_observed_event()
                && let crate::x11::X11ServerMessage::Event(next) = next.message()
                && crate::gdk_window::same_pointer_motion(&event, next)
            {
                return Ok(true);
            }
            self.admit_motion(queues, &message, &window, event);
            return Ok(true);
        }
        let release_repeats = self.release_repeats(&event).await?;
        let window_manager = match event.kind { K::Crossing(_) | K::Focus { .. } => self.window_manager_present(&window).await, _ => true };
        let ctx = crate::gdk_window::GdkNativeTranslation { queues, keymap: self.cached_keymap(), release_repeats, window_manager };
        let Ok(events) = window.translate_native_event(&event, &ctx, message.event_serial()).await else { return Ok(true); };
        let identity = self.identity();
        for ev in events {
            if let Some(ev) = core_pointer_selection(&window, ev) { drop(queues.push_native(&identity, ev)); }
        }
        Ok(true)
    }

    fn admit_motion(&self, queues: &crate::gdk_event::GdkEventQueues, message: &crate::x11::X11ObservedMessage, window: &crate::gdk_window::GdkWindow, event: crate::x11::X11Event) {
        let Ok(Some(filtered)) = window.filter_native_event(event, message.event_serial()) else { return; };
        if let Ok(Some(motion)) = window.translate_motion_event(&filtered) {
            if self.is_wayland() {
                if window.get_events().selects_motion(motion.get_state().unwrap_or(0)) {
                    drop(queues.push_native(&self.identity(), motion));
                }
                return;
            }
        }
        if let Ok(crate::gdk_event::GdkMotionHintAdmission::Deferred(d)) = self.motion_hints().and_then(|h| h.admit_window_motion(queues, message, window)) {
            self.0.deferred_motion.borrow_mut().push_back(d);
        }
    }

    fn queue_device_event(&self, queues: &crate::gdk_event::GdkEventQueues, message: &crate::x11::X11ObservedMessage, window: &crate::gdk_window::GdkWindow, event: crate::gdk_event::GdkEvent) {
        use crate::gdk_event::GdkEventType as T;
        let Some(device) = event.get_device() else { drop(queues.push_native(&self.identity(), event)); return; };
        let Ok(dev_events) = window.get_device_events(&device) else { return; };
        let ptr = matches!(event.get_event_type(), T::MotionNotify | T::ButtonPress | T::ButtonRelease | T::Scroll | T::TouchBegin | T::TouchUpdate | T::TouchEnd);
        if ptr && device.get_device_type() != crate::gdk_device::GdkDeviceType::Master && dev_events.bits() == 0 { return; }
        if !matches!(event.get_event_type(), T::MotionNotify | T::Scroll | T::ButtonPress | T::ButtonRelease) {
            drop(queues.push_native(&self.identity(), event)); return;
        }
        let Some((target, event)) = selecting_window(window, event, &device) else { return; };
        let (T::MotionNotify, Some(serial)) = (event.get_event_type(), message.event_serial()) else {
            drop(queues.push_native(&self.identity(), event)); return;
        };
        let selected = target.get_events();
        if let Ok(crate::gdk_event::GdkMotionHintAdmission::Deferred(d)) = self.motion_hints().and_then(|h| h.admit_native_motion(queues, event, &target, serial.sequence(), selected)) {
            self.0.deferred_motion.borrow_mut().push_back(d);
        }
    }

    fn retry_deferred_motion(&self, queues: &crate::gdk_event::GdkEventQueues) {
        let pending = std::mem::take(&mut *self.0.deferred_motion.borrow_mut());
        let Ok(hints) = self.motion_hints() else { return; };
        for d in pending {
            if let Ok(crate::gdk_event::GdkMotionHintAdmission::Deferred(again)) = d.retry(&hints, queues) {
                self.0.deferred_motion.borrow_mut().push_back(again);
            }
        }
    }

    async fn release_repeats(&self, event: &crate::x11::X11Event) -> Result<bool, GdkNativeDesktopError> {
        use crate::x11::{X11EventKind as K, X11InputKind};
        let K::Input(rel) = &event.kind else { return Ok(false); };
        if rel.kind != X11InputKind::KeyRelease || self.0.xkb_autorepeat.get() { return Ok(false); }
        if self.0.events.borrow().is_empty() { self.has_pending().await?; }
        Ok(self.peek_queued_event().is_some_and(|next| {
            matches!(&next.kind, K::Input(p) if p.kind == X11InputKind::KeyPress && p.detail == rel.detail && p.time_ms == rel.time_ms)
        }))
    }

    async fn window_manager_present(&self, window: &crate::gdk_window::GdkWindow) -> bool {
        if let Some((present, checked)) = self.0.window_manager_check.get() {
            if checked.elapsed() < WINDOW_MANAGER_CHECK_INTERVAL { return present; }
        }
        let present = window.window_manager_running().await.unwrap_or(false);
        self.0.window_manager_check.set(Some((present, std::time::Instant::now())));
        present
    }

    async fn handle_input_generic(&self, generic: &crate::x11::X11GenericEvent) {
        if Some(generic.extension_opcode()) != self.0.input_opcode.get() { return; }
        let h = generic.header();
        match generic.event_type() {
            INPUT_HIERARCHY_CHANGED => {
                let count = little_u16(h, 20).unwrap_or(0);
                let changes: Vec<_> = generic.additional().chunks_exact(12).take(usize::from(count))
                    .filter_map(|info| Some(crate::gdk_device::GdkNativeHierarchyChange { device: little_u16(info, 0)?, flags: little_u32(info, 8)? }))
                    .collect();
                let _ = self.0.devices.apply_native_hierarchy(&changes).await;
            }
            INPUT_PROPERTY_EVENT => {
                if let (Some(dev), Some(prop), Some(what)) = (
                    little_u16(h, 10).and_then(|id| self.0.devices.native_device_by_value(id)),
                    little_u32(h, 16), h.get(20),
                ) {
                    self.update_device_tool(&dev, prop, *what == 0).await;
                }
            }
            INPUT_DEVICE_CHANGED => {
                let src = little_u16(h, 18).and_then(|id| self.0.devices.native_device_by_value(id));
                if let Some(dev) = little_u16(h, 10).and_then(|id| self.0.devices.native_device_by_value(id)) {
                    let _ = self.0.devices.refresh_native_axes(&dev).await;
                }
                if let Some(src) = src { src.reset_scroll_valuators(); }
            }
            _ => {}
        }
    }

    async fn update_device_tool(&self, device: &crate::gdk_device::GdkDevice, property: u32, deleted: bool) {
        use crate::gdk_device::{GdkDeviceTool, GdkDeviceToolProperties, GdkDeviceToolType};
        use crate::x11_worker::{X11Operation, X11OperationResult};
        let Some(id) = device.get_native_input_id() else { return; };
        let Ok(X11OperationResult::InputTool(Some(report))) = self.input_query(X11Operation::QueryInputTool { device: id, property, deleted }).await else { return; };
        let mut tool = None;
        if let (Some((serial, hw)), Some(seat)) = (report.ids, device.get_seat()) {
            let (serial, hardware_id) = (u64::from(serial), u64::from(hw));
            tool = seat.get_tool(serial, hardware_id);
            let tool_type = match report.tool_type.as_deref() {
                Some("STYLUS") => GdkDeviceToolType::Pen, Some("ERASER") => GdkDeviceToolType::Eraser,
                Some("CURSOR") => GdkDeviceToolType::Mouse, _ => GdkDeviceToolType::Unknown,
            };
            if tool.is_none() && serial > 0 && tool_type != GdkDeviceToolType::Unknown {
                let created = GdkDeviceTool::new(GdkDeviceToolProperties {
                    serial, hardware_id, tool_type, axes: crate::gdk_device::GdkAxisFlags::default(),
                });
                seat.add_tool(created.clone());
                tool = Some(created);
            }
        }
        let _ = device.update_tool(tool);
    }

    async fn prepare_detectable_autorepeat(&self) {
        let res = self.native_operation(crate::x11::X11NativeDesktopOperation::XkbDetectableAutorepeat).await;
        self.0.xkb_autorepeat.set(matches!(res, Ok(crate::x11::X11NativeDesktopResult::XkbAutorepeat(true))));
    }

    pub(crate) fn delivers_master_input(&self) -> bool {
        if self.0.input_opcode.get().is_none() { return false; }
        let ptr = self.native_core_pointer();
        ptr.get_native_input_id().is_some() || self.0.devices.client_master_id(&ptr).is_some()
    }

    pub(crate) fn client_master_device(&self, device: &crate::gdk_device::GdkDevice) -> Option<crate::x11::input::X11InputDeviceId> {
        self.delivers_master_input().then(|| self.0.devices.client_master(device)).flatten()
    }

    pub(crate) fn bound_event_queues(&self) -> Option<crate::gdk_event::GdkEventQueues> {
        self.0.event_queues.borrow().as_ref().and_then(crate::gdk_event::WeakGdkEventQueues::upgrade)
    }

    async fn publish_native_hierarchy(&self) {
        if self.program().snapshot().core_devices_only || std::env::var_os("GDK_CORE_DEVICE_EVENTS").is_some() { return; }
        let mut opcode = None;
        for screen in self.screens() {
            let op = crate::x11::X11NativeDesktopOperation::InputSelectEvents {
                window: screen.get_root_window(),
                masks: vec![crate::x11::input::X11InputEventMask { device: INPUT_ALL_DEVICES, events: INPUT_HIERARCHY_EVENTS }],
            };
            match self.native_operation(op).await {
                Ok(crate::x11::X11NativeDesktopResult::InputEventsSelected(code)) => opcode = Some(code),
                _ => return,
            }
        }
        self.0.input_opcode.set(opcode);
        let _ = self.0.devices.import_native_hierarchy().await;
    }

    pub(crate) fn intern_device_atom(&self, name: &str) -> Option<crate::gdk_values::GdkAtom> {
        self.0.device_atoms.borrow_mut().intern(name, false).ok()
    }

    pub(crate) fn release_selection_owner(&self, selection: u32, window: u32) -> bool {
        let mut owners = self.0.selection_owners.borrow_mut();
        match owners.iter().position(|(a, _)| *a == selection) {
            Some(i) if owners[i].1 == window => { owners.remove(i); true }
            _ => false,
        }
    }
}
