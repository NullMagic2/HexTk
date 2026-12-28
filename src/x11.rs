//! Module: hex_toolkit.x11
//! Purpose: Supply a safe Rust X11 core socket/window/input foundation.
//! Created: 2026-10-05
//! Architecture: Core messages over UnixStream with explicit display/auth; uploads, window
//! metadata, ICCCM focus, DRI3/Present, XI2, XKB, XFixes and synthetic input use Rust wire
//! messages. Operations return the decoded value or the first transport/server error.
//! No Xlib/XCB or IME; blocking I/O belongs on a worker.
//! Provenance: synthetic input follows GTK3.24.52 gdktestutils-x11.c (Tim Janik/Imendio AB,
//! LGPL-2.0-or-later); layouts follow X.Org core, ICCCM, EWMH, DRI3 and Present specs.
//! Reference: https://xorg.freedesktop.org/archive/X11R7.7/doc/xproto/x11protocol.html

#![deny(unsafe_code)]
#![cfg_attr(not(unix), allow(dead_code))]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
pub mod composite;
mod cursor;
pub mod drag_grab;
pub mod error_trap;
pub mod input;
pub use cursor::{
    MAX_X11_CURSOR_EDGE, MAX_X11_CURSOR_GLYPH, X11_CURSOR_REPLACEMENT_VERSION,
    X11CursorAnimationFrame, X11CursorCapabilities, X11CursorDither, X11CursorImage,
    X11CursorLease, X11CursorPolicy,
};
pub mod outputs;
#[path = "x11_pixel.rs"]
mod pixel;
pub(crate) mod report;
pub mod xsettings;
use crate::geometry::{PixelDimensions, PixelRect};
use crate::icc::{IccError, IccProfile};
use crate::identity::OwnerId;
use crate::surface::CpuSurface;
use crate::x11_keyboard::{
    X11CoreKeymap, X11CoreModifierMap, X11KeyboardMappingRequest,
    X11KeyboardRange, X11ModifierMappingRequest,
};
use pixel::ImagePlan;
pub use pixel::{
    MAX_X11_IMAGE_READBACK_BYTES, MAX_X11_IMAGE_REQUEST_BYTES, X11ImageFormat, X11ImagePosition,
    X11ImageReadback, X11ImageReadbackError, X11ImageTarget, X11ImageUploadProgress,
};
use report::X11HintRequest;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
type X11Stream = UnixStream;
#[cfg(not(unix))]
struct X11Stream;
#[cfg(not(unix))]
impl X11Stream {
    fn set_nonblocking(&self, _: bool) -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Unsupported)) }
    fn read_timeout(&self) -> io::Result<Option<Duration>> { Ok(None) }
    fn set_read_timeout(&self, _: Option<Duration>) -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Unsupported)) }
    fn set_write_timeout(&self, _: Option<Duration>) -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Unsupported)) }
}
#[cfg(not(unix))]
impl Read for X11Stream {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> { Err(io::Error::from(io::ErrorKind::Unsupported)) }
}
#[cfg(not(unix))]
impl Write for X11Stream {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> { Err(io::Error::from(io::ErrorKind::Unsupported)) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const MAX_X11_SERVER_PAYLOAD_BYTES: usize = 65_536;
pub(crate) const MAX_X11_EXPLICIT_REPLY_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_X11_PROPERTY_BYTES: usize = 16_384;
pub const X11_NORMAL_SIZE_HINT_WORDS: usize = 18;
pub(crate) const MAX_X11_IO_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const MAX_X11_BARRIER_ERRORS: usize = 256;
pub(crate) const MAX_X11_PROTOCOL_EPOCHS: usize = 256;
pub(crate) const MAX_X11_WM_PROTOCOL_ATOMS: usize = 64;
const OPCODE_FREE_PIXMAP: u8 = 54;

const PROTOCOL_MAJOR: u16 = 11;
const PROTOCOL_MINOR: u16 = 0;
const LITTLE_ENDIAN_MARKER: u8 = b'l';
const WORD_BYTES: usize = 4;
const SERVER_PACKET_BYTES: usize = 32;
const SERVER_SEQUENCE_OFFSET: usize = 2;
const WIRE_SEQUENCE_MODULUS: u64 = 1u64 << u16::BITS;
const READ_SCRATCH_BYTES: usize = 8192;
const MAX_IMMEDIATE_READS: usize = 2;
const SERVER_SETUP_FIXED_BYTES: usize = 32;
const SCREEN_BYTES: usize = 40;
const DEPTH_BYTES: usize = 8;
const VISUAL_BYTES: usize = 24;
const FORMAT_BYTES: usize = 8;
const REPLY_LENGTH_OFFSET: usize = 4;
const RESOURCE_REQUEST_BYTES: usize = 8;
const EWMH_APPLICATION_SOURCE: u32 = 1;
const EWMH_STATE_REMOVE: u32 = 0;
const EWMH_STATE_ADD: u32 = 1;
const ICCCM_ICONIC_STATE: u32 = 3;
const EWMH_MOVE_POINTER: u32 = 8;
const EWMH_RESIZE_KEYBOARD: u32 = 9;
const EWMH_MOVE_KEYBOARD: u32 = 10;
const EWMH_MOVE_CANCEL: u32 = 11;
const NAME_NET_SUPPORTED: &[u8] = b"_NET_SUPPORTED";
const NAME_NET_CLOSE_WINDOW: &[u8] = b"_NET_CLOSE_WINDOW";
const NAME_WM_CHANGE_STATE: &[u8] = b"WM_CHANGE_STATE";
const NAME_NET_WM_STATE: &[u8] = b"_NET_WM_STATE";
const NAME_NET_MAXIMIZED_VERT: &[u8] = b"_NET_WM_STATE_MAXIMIZED_VERT";
const NAME_NET_MAXIMIZED_HORZ: &[u8] = b"_NET_WM_STATE_MAXIMIZED_HORZ";
const NAME_NET_WM_MOVERESIZE: &[u8] = b"_NET_WM_MOVERESIZE";
const NAME_GTK_SHOW_WINDOW_MENU: &[u8] = b"_GTK_SHOW_WINDOW_MENU";
const WINDOW_MENU_CORE_DEVICE_ID: u32 = 0;
const LATIN1_REPLACEMENT: u8 = b'?';
const NAME_NET_WM_NAME: &[u8] = b"_NET_WM_NAME";
const NAME_UTF8_STRING: &[u8] = b"UTF8_STRING";
const NAME_WM_PROTOCOLS: &[u8] = b"WM_PROTOCOLS";
const NAME_WM_DELETE_WINDOW: &[u8] = b"WM_DELETE_WINDOW";
const NAME_WM_TAKE_FOCUS: &[u8] = b"WM_TAKE_FOCUS";
const CROSSING_FOCUS_FLAG: u8 = 1 << 0;
const CROSSING_SAME_SCREEN_FLAG: u8 = 1 << 1;
const MAPPING_REQUEST_MODIFIER: u8 = 0;
const MAPPING_REQUEST_KEYBOARD: u8 = 1;
const MAPPING_REQUEST_POINTER: u8 = 2;
const COOKIE_BYTES: usize = 16;
const CLIENT_MESSAGE_BYTES: usize = 20;
const COOKIE_PROTOCOL: &[u8] = b"MIT-MAGIC-COOKIE-1";
const RESOURCE_ALLOWED_BITS: u32 = 0x1fff_ffff;
const MIN_RESOURCE_MASK_BITS: u32 = 18;
const OPCODE_CREATE_WINDOW: u8 = 1;
const OPCODE_CHANGE_WINDOW_ATTRIBUTES: u8 = 2;
const OPCODE_GET_WINDOW_ATTRIBUTES: u8 = 3;
const OPCODE_DESTROY_WINDOW: u8 = 4;
const OPCODE_MAP_WINDOW: u8 = 8;
const OPCODE_CONFIGURE_WINDOW: u8 = 12;
const OPCODE_INTERN_ATOM: u8 = 16;
const OPCODE_GET_ATOM_NAME: u8 = 17;
const OPCODE_CHANGE_PROPERTY: u8 = 18;
const OPCODE_DELETE_PROPERTY: u8 = 19;
const OPCODE_GET_PROPERTY: u8 = 20;
const OPCODE_SET_SELECTION_OWNER: u8 = 22;
const OPCODE_GET_SELECTION_OWNER: u8 = 23;
const OPCODE_CONVERT_SELECTION: u8 = 24;
const OPCODE_SEND_EVENT: u8 = 25;
const OPCODE_UNGRAB_POINTER: u8 = 27;
const OPCODE_UNGRAB_KEYBOARD: u8 = 32;
const OPCODE_SET_INPUT_FOCUS: u8 = 42;
const OPCODE_GET_INPUT_FOCUS: u8 = 43;
const OPCODE_CREATE_GC: u8 = 55;
const OPCODE_FREE_GC: u8 = 60;
const OPCODE_CREATE_COLORMAP: u8 = 78;
const OPCODE_QUERY_EXTENSION: u8 = 98;
const QUERY_EXTENSION_FIXED_BYTES: usize = 8;
const GPU_QUERY_VERSION_BYTES: usize = 12;
const GPU_QUERY_VERSION_MINOR_OPCODE: u8 = 0;
const EXTENSION_MAJOR_OPCODE_MINIMUM: u8 = 128;
const EXTENSION_PRESENT_OFFSET: usize = 8;
const EXTENSION_MAJOR_OPCODE_OFFSET: usize = 9;
const EXTENSION_FIRST_EVENT_OFFSET: usize = 10;
const EXTENSION_FIRST_ERROR_OFFSET: usize = 11;
const GPU_VERSION_MAJOR_OFFSET: usize = 8;
const DRI3_GET_MODIFIERS_OPCODE: u8 = 6;
const DRI3_GET_MODIFIERS_BYTES: usize = 12;
const DRI3_WINDOW_MODIFIER_COUNT_OFFSET: usize = 8;
const DRI3_MODIFIER_BYTES: usize = std::mem::size_of::<u64>();
const PRESENT_SELECT_INPUT_OPCODE: u8 = 3;
const PRESENT_NOTIFY_MSC_OPCODE: u8 = 2;
const PRESENT_QUERY_CAPABILITIES_OPCODE: u8 = 4;
const REPLY_TYPE: u8 = 1;
const ROOT_WM_EVENT_MASK: u32 = (1 << 19) | (1 << 20);
const MOTIF_MINIMUM_WORDS: usize = 5;
const MOTIF_FLAGS_INDEX: usize = 0;
const MOTIF_FUNCTIONS_INDEX: usize = 1;
const MOTIF_DECORATIONS_INDEX: usize = 2;
const MOTIF_FUNCTIONS_FLAG: u32 = 1 << 0;
const MOTIF_DECORATIONS_FLAG: u32 = 1 << 1;
const MOTIF_FUNCTION_ALL: u32 = 1 << 0;
const MOTIF_FUNCTION_CLOSE: u32 = 1 << 5;
const NAME_MOTIF_HINTS: &[u8] = b"_MOTIF_WM_HINTS";
const NAME_WM_NORMAL_HINTS: &[u8] = b"WM_NORMAL_HINTS";
const NAME_WM_SIZE_HINTS: &[u8] = b"WM_SIZE_HINTS";
const NORMAL_HINT_MIN_SIZE_FLAG: u32 = 1 << 4;
const NORMAL_HINT_MAX_SIZE_FLAG: u32 = 1 << 5;
const WINDOW_ATTRIBUTES_ADDITIONAL_BYTES: usize = 12;
const SEND_EVENT_BYTES: usize = 12 + SERVER_PACKET_BYTES;
const CHANGE_PROPERTY_FIXED_BYTES: usize = 24;
const PROPERTY_FORMAT_BYTES: u8 = 8;
const PROPERTY_FORMAT_SHORTS: u8 = 16;
const PROPERTY_FORMAT_WORDS: u8 = 32;
const PREDEFINED_ATOM: u32 = 4;
const PREDEFINED_CARDINAL: u32 = 6;
const PREDEFINED_STRING: u32 = 31;
const PREDEFINED_WM_HINTS: u32 = 35;
const PREDEFINED_WM_NAME: u32 = 39;
const PREDEFINED_WM_CLASS: u32 = 67;
const WM_HINT_MINIMUM_WORDS: usize = 9;
const WM_HINT_FLAGS_INDEX: usize = 0;
const WM_HINT_INPUT_INDEX: usize = 1;
const WM_HINT_INPUT_FLAG: u32 = 1;
const CREATE_WINDOW_HEADER_BYTES: usize = 32;
const CREATE_WINDOW_BYTES: usize = CREATE_WINDOW_HEADER_BYTES + 2 * WORD_BYTES;
const INPUT_OUTPUT_CLASS: u16 = 1;
const ATTRIBUTE_BACKGROUND_PIXEL: u32 = 1 << 1;
const ATTRIBUTE_BORDER_PIXEL: u32 = 1 << 3;
const ATTRIBUTE_BIT_GRAVITY: u32 = 1 << 4;
const NORTH_WEST_GRAVITY: u32 = 1;
const ATTRIBUTE_EVENT_MASK: u32 = 1 << 11;
const ATTRIBUTE_COLORMAP: u32 = 1 << 13;
const EVENT_KEY_PRESS: u8 = 2;
const EVENT_KEY_RELEASE: u8 = 3;
const EVENT_BUTTON_PRESS: u8 = 4;
const EVENT_BUTTON_RELEASE: u8 = 5;
const EVENT_MOTION: u8 = 6;
const EVENT_ENTER_WINDOW: u8 = 7;
const EVENT_LEAVE_WINDOW: u8 = 8;
const EVENT_FOCUS_IN: u8 = 9;
const EVENT_FOCUS_OUT: u8 = 10;
const EVENT_KEYMAP: u8 = 11;
const EVENT_EXPOSE: u8 = 12;
const EVENT_DESTROY: u8 = 17;
const EVENT_UNMAP: u8 = 18;
const EVENT_MAP: u8 = 19;
const EVENT_REPARENT: u8 = 21;
const EVENT_CONFIGURE: u8 = 22;
const EVENT_PROPERTY_NOTIFY: u8 = 28;
const EVENT_SELECTION_CLEAR: u8 = 29;
const EVENT_SELECTION_REQUEST: u8 = 30;
const EVENT_SELECTION_NOTIFY: u8 = 31;
const EVENT_CLIENT_MESSAGE: u8 = 33;
const EVENT_MAPPING_NOTIFY: u8 = 34;
const EVENT_GENERIC: u8 = 35;
const SYNTHETIC_EVENT_BIT: u8 = 0x80;
const EVENT_TYPE_MASK: u8 = 0x7f;

pub type X11Error = crate::error::ToolkitError;

fn err_closed() -> X11Error { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "x11: closed") }
fn err_invalid_win() -> X11Error { ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "x11: invalid window") }
fn err_invalid_atom() -> X11Error { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11: invalid atom") }
fn err_invalid_gc() -> X11Error { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidText, "x11: invalid graphics context") }
fn err_invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }
fn err_unsupported(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("x11: unsupported: {msg}")) }
fn err_limit(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, format!("x11: limit: {msg}")) }
fn err_keyboard(e: impl fmt::Debug) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: keyboard: {e:?}")) }

/// Explicit local Unix-socket display address; TCP, SSH forwarding and abstract sockets are absent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11Display {
    pub display: u16,
    pub screen: u16,
}

impl X11Display {
    pub fn parse(value: &str) -> Result<Self, X11Error> {
        let number = value.strip_prefix(':').or_else(|| value.strip_prefix("unix:")).or_else(|| value.strip_prefix("unix/:"))
            .ok_or_else(|| err_unsupported("remote or non-filesystem display address"))?;
        let mut parts = number.split('.');
        let display = decimal(parts.next().unwrap_or_default())?;
        let screen = match parts.next() { Some(v) => decimal(v)?, None => 0 };
        if parts.next().is_some() { return Err(err_invalid("display address")); }
        Ok(Self { display, screen })
    }
    pub fn socket_path(self) -> PathBuf { PathBuf::from(format!("/tmp/.X11-unix/X{}", self.display)) }
}

fn decimal(value: &str) -> Result<u16, X11Error> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(err_invalid("decimal display component"));
    }
    value.parse().map_err(|_| err_invalid("display component range"))
}

pub struct X11Cookie { bytes: [u8; COOKIE_BYTES] }
impl fmt::Debug for X11Cookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("X11Cookie([redacted])") }
}
impl X11Cookie { pub const fn from_bytes(bytes: [u8; COOKIE_BYTES]) -> Self { Self { bytes } } }
impl Drop for X11Cookie { fn drop(&mut self) { self.bytes.fill(0); } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11Visual {
    pub id: u32,
    pub class: u8,
    pub depth: u8,
    pub bits_per_rgb: u8,
    pub colormap_entries: u16,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
}

const X11_RGBA_VISUAL_MASKS: [u32; 3] = [0xff0000, 0x00ff00, 0x0000ff];

impl X11Visual {
    pub(crate) fn is_rgba_8888(self) -> bool {
        self.depth == 32 && matches!(self.class, 4 | 5) && [self.red_mask, self.green_mask, self.blue_mask] == X11_RGBA_VISUAL_MASKS
    }
}

// GTK3 visual enumeration uses pairwise swaps; a stable sort changes tied identities.
pub(crate) fn order_visuals<T>(visuals: &mut [T], describe: impl Fn(&T) -> X11Visual) {
    for current in 0..visuals.len() {
        for candidate in current + 1..visuals.len() {
            let (first, next) = (describe(&visuals[current]), describe(&visuals[candidate]));
            if next.depth < first.depth { continue; }
            let replace = if next.depth == 8 && first.depth == 8 {
                next.class == 3 || (first.class != 3 && next.class > first.class)
            } else {
                next.depth > first.depth || (next.depth == first.depth && next.class > first.class)
            };
            if replace { visuals.swap(current, candidate); }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11GlxVisualConfig {
    pub visual: X11Visual, pub version: X11NativeVersion, pub request: X11Request,
    pub config_id: u32, pub rgba_bits: [u8; 4], pub buffer_bits: u16,
    pub depth_bits: u8, pub stencil_bits: u8, pub aux_buffers: u32,
    pub accum_bits: [u8; 4], pub sample_buffers: u32, pub samples: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11Screen {
    pub root: u32, pub default_colormap: u32, pub white_pixel: u32, pub black_pixel: u32,
    pub width: u16, pub height: u16, pub visual: X11Visual,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11PixmapFormat { pub depth: u8, pub bits_per_pixel: u8, pub scanline_pad: u8 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11GraphicsContext { owner: OwnerId, id: u32, root: u32, depth: u8 }
impl X11GraphicsContext {
    pub(crate) const fn from_parts(owner: OwnerId, id: u32, root: u32, depth: u8) -> Self { Self { owner, id, root, depth } }
    pub const fn id(self) -> u32 { self.id }
}

#[derive(Clone, Debug)]
pub struct X11Setup {
    pub release: u32, pub resource_id_base: u32, pub resource_id_mask: u32,
    pub maximum_request_words: u16, pub vendor: Vec<u8>,
    pub image_little_endian: bool, pub bitmap_least_significant_first: bool,
    pub bitmap_scanline_unit: u8, pub bitmap_scanline_pad: u8,
    pub minimum_keycode: u8, pub maximum_keycode: u8,
    pub formats: Vec<X11PixmapFormat>, pub screens: Vec<X11Screen>, pub screen_metadata: Vec<X11ScreenMetadata>,
}

#[derive(Clone, Debug)]
pub struct X11ScreenMetadata { pub width_mm: u16, pub height_mm: u16, pub visuals: Vec<X11Visual> }
impl X11ScreenMetadata {
    fn rgba_visual(&self) -> Option<X11Visual> {
        let mut visuals = self.visuals.clone();
        order_visuals(&mut visuals, |v| *v);
        visuals.into_iter().find(|v| v.is_rgba_8888())
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct X11AtomName { bytes: Vec<u8> }
impl X11AtomName {
    pub fn new(bytes: Vec<u8>) -> Result<Self, X11Error> {
        if bytes.is_empty() || bytes.len() > usize::from(u16::MAX) { return Err(err_invalid("atom name length")); }
        Ok(Self { bytes })
    }
    pub fn as_bytes(&self) -> &[u8] { &self.bytes }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11Atom { owner: OwnerId, id: u32 }
impl X11Atom {
    pub(crate) const fn from_parts(owner: OwnerId, id: u32) -> Self { Self { owner, id } }
    pub const fn id(self) -> u32 { self.id }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11PeerWindow { owner: OwnerId, id: u32 }
impl X11PeerWindow {
    pub(crate) const fn from_parts(owner: OwnerId, id: u32) -> Self { Self { owner, id } }
    pub const fn id(self) -> u32 { self.id }
}

#[derive(Debug)]
pub struct X11PropertyReply {
    pub property_type: Option<X11Atom>, pub format: u8, pub data: Option<X11PropertyData>,
    pub bytes_after: u32, pub deleted: bool, pub request: X11Request,
}

#[derive(Debug)]
pub enum X11ScreenIccState { Absent, UnsupportedProperty, Incomplete, ProfileRejected(IccError), Parsed(Arc<IccProfile>) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11ScreenIccSubscription { root: X11PeerWindow, atom: X11Atom }
impl X11ScreenIccSubscription {
    pub const fn root(self) -> X11PeerWindow { self.root }
    pub const fn atom(self) -> X11Atom { self.atom }
}

struct ScreenIccObserver { token: X11ScreenIccSubscription, previous: X11EventMask, installed: X11EventMask }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11SelectionOwner { pub window: Option<X11PeerWindow>, pub request: X11Request }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11SelectionRequestEvent {
    pub time_ms: u32, pub owner_window: u32, pub requestor_window: u32,
    pub selection: u32, pub target: u32, pub property: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11SelectionNotifyEvent {
    pub time_ms: u32, pub requestor_window: u32, pub selection: u32, pub target: u32, pub property: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11PropertyState { NewValue, Deleted }

#[derive(Debug)]
pub struct X11WindowTitle { text: String }
impl X11WindowTitle {
    pub fn new(text: String) -> Result<Self, X11Error> {
        if text.contains('\0') { return Err(err_invalid("title NUL")); }
        Ok(Self { text })
    }
    pub fn as_str(&self) -> &str { &self.text }
}

#[derive(Debug)]
pub struct X11WindowClass { bytes: Vec<u8> }
impl X11WindowClass {
    pub fn new(instance: &str, class: &str) -> Result<Self, X11Error> {
        Self::from_bytes(instance.as_bytes(), class.as_bytes())
    }
    pub fn from_bytes(instance: &[u8], class: &[u8]) -> Result<Self, X11Error> {
        if instance.contains(&0) || class.contains(&0) { return Err(err_invalid("WM_CLASS NUL")); }
        let mut bytes = instance.to_vec();
        bytes.push(0);
        bytes.extend_from_slice(class);
        bytes.push(0);
        Ok(Self { bytes })
    }
    pub fn components(&self) -> (&[u8], &[u8]) {
        let split = self.bytes.iter().position(|b| *b == 0).expect("validated WM_CLASS");
        (&self.bytes[..split], &self.bytes[split + 1..self.bytes.len() - 1])
    }
    pub fn encoded(&self) -> &[u8] { &self.bytes }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11NormalSizeHints { minimum: Option<PixelDimensions>, maximum: Option<PixelDimensions> }
impl X11NormalSizeHints {
    pub fn new(minimum: Option<PixelDimensions>, maximum: Option<PixelDimensions>) -> Result<Self, X11Error> {
        if let (Some(min), Some(max)) = (minimum, maximum)
            && (min.width() > max.width() || min.height() > max.height())
        {
            return Err(err_invalid("minimum normal size exceeds maximum"));
        }
        Ok(Self { minimum, maximum })
    }
    pub const fn fixed(dimensions: PixelDimensions) -> Self { Self { minimum: Some(dimensions), maximum: Some(dimensions) } }
    pub const fn unconstrained() -> Self { Self { minimum: None, maximum: None } }
    pub const fn minimum(self) -> Option<PixelDimensions> { self.minimum }
    pub const fn maximum(self) -> Option<PixelDimensions> { self.maximum }
    pub fn words(self) -> [u32; X11_NORMAL_SIZE_HINT_WORDS] {
        let mut words = [0; X11_NORMAL_SIZE_HINT_WORDS];
        self.apply(&mut words);
        words
    }
    fn apply(self, words: &mut [u32]) {
        words[0] &= !(NORMAL_HINT_MIN_SIZE_FLAG | NORMAL_HINT_MAX_SIZE_FLAG);
        if let Some(d) = self.minimum { words[0] |= NORMAL_HINT_MIN_SIZE_FLAG; (words[5], words[6]) = (d.width(), d.height()); }
        if let Some(d) = self.maximum { words[0] |= NORMAL_HINT_MAX_SIZE_FLAG; (words[7], words[8]) = (d.width(), d.height()); }
    }
}

#[derive(Clone, Debug)]
pub struct X11PropertyData { format: u8, units: u32, bytes: Vec<u8> }
impl X11PropertyData {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, X11Error> {
        if bytes.len() > MAX_X11_PROPERTY_BYTES { return Err(err_limit("property bytes")); }
        Ok(Self { format: PROPERTY_FORMAT_BYTES, units: bytes.len() as u32, bytes })
    }
    pub(crate) fn from_shorts(values: Vec<u16>) -> Result<Self, X11Error> {
        Self::from_units(PROPERTY_FORMAT_SHORTS, values.len(), 2, values.into_iter().flat_map(u16::to_le_bytes))
    }
    pub fn from_words(values: Vec<u32>) -> Result<Self, X11Error> {
        Self::from_units(PROPERTY_FORMAT_WORDS, values.len(), 4, values.into_iter().flat_map(u32::to_le_bytes))
    }
    fn from_units(format: u8, count: usize, unit_bytes: usize, values: impl Iterator<Item = u8>) -> Result<Self, X11Error> {
        if count.saturating_mul(unit_bytes) > MAX_X11_PROPERTY_BYTES { return Err(err_limit("property bytes")); }
        Ok(Self { format, units: count as u32, bytes: values.collect() })
    }
    pub const fn format(&self) -> u8 { self.format }
    pub const fn units(&self) -> u32 { self.units }
    pub fn encoded(&self) -> &[u8] { &self.bytes }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11ClientDecoration { Client, ServerDefault }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11WmStateHint {
    Modal, Sticky, Fullscreen, Above, Below, SkipTaskbar, SkipPager,
    DemandsAttention, MaximizedVertical, MaximizedHorizontal,
}
impl X11WmStateHint {
    pub const fn atom_name(self) -> &'static [u8] {
        match self {
            Self::Modal => b"_NET_WM_STATE_MODAL", Self::Sticky => b"_NET_WM_STATE_STICKY",
            Self::Fullscreen => b"_NET_WM_STATE_FULLSCREEN", Self::Above => b"_NET_WM_STATE_ABOVE",
            Self::Below => b"_NET_WM_STATE_BELOW", Self::SkipTaskbar => b"_NET_WM_STATE_SKIP_TASKBAR",
            Self::SkipPager => b"_NET_WM_STATE_SKIP_PAGER", Self::DemandsAttention => b"_NET_WM_STATE_DEMANDS_ATTENTION",
            Self::MaximizedVertical => b"_NET_WM_STATE_MAXIMIZED_VERT", Self::MaximizedHorizontal => b"_NET_WM_STATE_MAXIMIZED_HORZ",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum X11ResizeEdge { NorthWest, North, NorthEast, East, SouthEast, South, SouthWest, West }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11CloseButtonPolicy { Enabled, Disabled }

pub(crate) const X11_KEYBOARD_DRAG_BUTTON: u8 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11WindowControl {
    Activate { time: X11FocusTime },
    Desktop { desktop: u32 },
    State { state: X11WmStateHint, enabled: bool },
    FullscreenMonitors { edges: [u32; 4] },
    WindowMenu { root: X11PeerWindow, root_x: i32, root_y: i32 },
    WindowMenuSupport { root: X11PeerWindow },
    WindowMenuForDevice { root: X11PeerWindow, device: Option<input::X11InputDeviceId>, root_x: i32, root_y: i32 },
    Resize { root_x: i32, root_y: i32, direction: X11ResizeEdge, button: u8, time: X11FocusTime },
    Close { time: X11FocusTime },
    Minimize, Maximize, Restore,
    Move { root_x: i32, root_y: i32, button: u8, time: X11FocusTime },
    CancelMove,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11WmInputModel { NoInput, Passive, LocallyActive, GloballyActive }
impl X11WmInputModel {
    fn input_hint(self) -> bool { matches!(self, Self::Passive | Self::LocallyActive) }
    fn takes_focus(self) -> bool { matches!(self, Self::LocallyActive | Self::GloballyActive) }
}

struct WmProtocolState { protocols: X11Atom, delete_window: Option<X11Atom>, take_focus: Option<X11Atom> }
struct WindowControlPlan {
    root: X11PeerWindow, message_type: X11Atom, required: Vec<X11Atom>,
    payload: [u32; 5], release_time: Option<X11FocusTime>, support_only: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum X11ProtocolWriteKind { Protocols, Owned, Peer }

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct X11ProtocolEpoch {
    pub window: X11PeerWindow, pub request: X11Request, pub kind: X11ProtocolWriteKind,
    pub protocols: Option<Vec<u32>>, pub rejection: Option<X11RequestError>,
}

struct DeferredEvent { event: X11Event, serial: Option<X11EventSerial> }
enum DeferredMessage { Event(DeferredEvent), Error(X11RequestError) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11WindowGeometry { pub x: i16, pub y: i16, pub width: u16, pub height: u16 }
impl X11WindowGeometry {
    fn validate(self) -> Result<(), X11Error> {
        if self.width == 0 || self.height == 0 { return Err(err_invalid("zero window dimension")); }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11EventMask(u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct X11EventMaskObservation {
    pub window: X11PeerWindow,
    pub events: X11EventMask,
    pub request: X11Request,
}

impl X11EventMask {
    pub(crate) const ENTER_WINDOW: Self = Self(1 << 4);
    pub const LEAVE_WINDOW: Self = Self(1 << 5);
    pub(crate) const POINTER_MOTION_HINT: Self = Self(1 << 7);
    pub(crate) const VISIBILITY: Self = Self(1 << 16);
    pub const SUBSTRUCTURE: Self = Self(1 << 19);
    pub const SUBSTRUCTURE_REDIRECT: Self = Self(1 << 20);
    pub const DEFAULT: Self = Self(
        (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | Self::ENTER_WINDOW.0 | Self::LEAVE_WINDOW.0
            | (1 << 6) | (1 << 15) | (1 << 17) | (1 << 21),
    );
    pub const PROPERTY_CHANGED: Self = Self(1 << 22);
    const BUTTON_MOTION_SELECTIONS: u32 = (1 << 8) | (1 << 9) | (1 << 10) | (1 << 11) | (1 << 12) | (1 << 13);
    pub const STRUCTURE: Self = Self(1 << 17);

    pub fn from_bits(bits: u32) -> Result<Self, X11Error> {
        let allowed = Self::DEFAULT.0 | Self::PROPERTY_CHANGED.0 | Self::BUTTON_MOTION_SELECTIONS
            | Self::POINTER_MOTION_HINT.0 | Self::VISIBILITY.0 | Self::SUBSTRUCTURE.0 | Self::SUBSTRUCTURE_REDIRECT.0;
        if bits & !allowed != 0 { return Err(err_unsupported("event selection mask")); }
        Ok(Self(bits))
    }
    pub const fn bits(self) -> u32 { self.0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11Window { owner: OwnerId, id: u32 }
impl X11Window {
    pub(crate) const fn from_parts(owner: OwnerId, id: u32) -> Self { Self { owner, id } }
    pub const fn id(self) -> u32 { self.id }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11RequestSerial { owner: OwnerId, next: u64 }
impl X11RequestSerial {
    pub(crate) const fn from_parts(owner: OwnerId, next: u64) -> Self { Self { owner, next } }
    pub const fn next_sequence(self) -> u64 { self.next }
    pub(crate) fn is_for_window(self, window: X11Window) -> bool { self.owner == window.owner }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct X11EventSerial { owner: OwnerId, sequence: u64 }
impl X11EventSerial {
    pub const fn sequence(self) -> u64 { self.sequence }
    pub(crate) fn is_for_window(self, window: X11Window) -> bool { self.owner == window.owner }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11Request { pub sequence: u64, pub opcode: u8 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11GpuProtocol { Dri3, Present }
impl X11GpuProtocol {
    fn name(self) -> &'static [u8] { match self { Self::Dri3 => b"DRI3", Self::Present => b"Present" } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct X11GpuProtocolVersion { pub major: u32, pub minor: u32 }
impl X11GpuProtocolVersion {
    fn validate(self) -> Result<(), X11Error> {
        if self.major != 1 || self.minor > 4 { return Err(err_unsupported("GPU protocol version offer outside 1.0..1.4")); }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct X11Dri3Modifiers { window: Vec<u64>, screen: Vec<u64> }
impl X11Dri3Modifiers {
    pub fn window(&self) -> &[u64] { &self.window }
    pub fn screen(&self) -> &[u64] { &self.screen }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11PresentCapabilities(u32);
impl X11PresentCapabilities {
    pub(crate) const ASYNC_BIT: u32 = 1 << 0;
    pub(crate) const FENCE_BIT: u32 = 1 << 1;
    pub(crate) const UST_BIT: u32 = 1 << 2;
    pub(crate) const ASYNC_MAY_TEAR_BIT: u32 = 1 << 3;
    pub(crate) const SYNCOBJ_BIT: u32 = 1 << 4;
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn asynchronous(self) -> bool { self.0 & Self::ASYNC_BIT != 0 }
    pub const fn fences(self) -> bool { self.0 & Self::FENCE_BIT != 0 }
    pub const fn ust(self) -> bool { self.0 & Self::UST_BIT != 0 }
    pub const fn asynchronous_may_tear(self) -> bool { self.0 & Self::ASYNC_MAY_TEAR_BIT != 0 }
    pub const fn sync_objects(self) -> bool { self.0 & Self::SYNCOBJ_BIT != 0 }
    pub const fn unknown_bits(self) -> u32 {
        self.0 & !(Self::ASYNC_BIT | Self::FENCE_BIT | Self::UST_BIT | Self::ASYNC_MAY_TEAR_BIT | Self::SYNCOBJ_BIT)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11PresentEventMask(u32);
impl X11PresentEventMask {
    pub const NONE: Self = Self(0);
    pub const CONFIGURE: Self = Self(1 << 0);
    pub(crate) const COMPLETE: Self = Self(1 << 1);
    pub const IDLE: Self = Self(1 << 2);
    pub const ALL: Self = Self(Self::CONFIGURE.0 | Self::COMPLETE.0 | Self::IDLE.0);
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11PresentSelection {
    window: X11Window, event_id: u32, opcode: u8, mask: X11PresentEventMask, request: X11Request,
}
impl X11PresentSelection {
    pub const fn window(self) -> X11Window { self.window }
    pub const fn event_id(self) -> u32 { self.event_id }
    pub const fn mask(self) -> X11PresentEventMask { self.mask }
    pub const fn request(self) -> X11Request { self.request }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11PresentMscSchedule { target: u64, divisor: u64, remainder: u64 }
impl X11PresentMscSchedule {
    pub fn new(target: u64, divisor: u64, remainder: u64) -> Result<Self, X11Error> {
        if (divisor == 0 && remainder != 0) || (divisor != 0 && remainder >= divisor) {
            return Err(err_invalid("Present MSC divisor/remainder"));
        }
        Ok(Self { target, divisor, remainder })
    }
    pub const fn target(self) -> u64 { self.target }
    pub const fn divisor(self) -> u64 { self.divisor }
    pub const fn remainder(self) -> u64 { self.remainder }
    fn encode(self, bytes: &mut Vec<u8>) {
        for v in [self.target, self.divisor, self.remainder] { bytes.extend(v.to_le_bytes()); }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11RequestError {
    pub code: u8, pub sequence: u16, pub bad_value: u32, pub minor_opcode: u16, pub major_opcode: u8,
}
impl X11RequestError {
    pub(crate) fn is_for(&self, request: X11Request) -> bool {
        self.sequence == request.sequence as u16 && self.major_opcode == request.opcode
    }
}
impl fmt::Display for X11RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "X11 request opcode {} sequence {} failed with code {}", self.major_opcode, self.sequence, self.code)
    }
}
impl std::error::Error for X11RequestError {}

pub(crate) fn x11_server_request_error(error: X11RequestError) -> ToolkitError {
    ToolkitError::with_source(ErrorDomain::Native, ErrorKind::Native, "x11: server request", error)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11InputKind { KeyPress, KeyRelease, ButtonPress, ButtonRelease, Motion }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputEvent {
    pub kind: X11InputKind, pub detail: u8, pub time_ms: u32, pub root: u32, pub window: u32,
    pub child: u32, pub root_x: i16, pub root_y: i16, pub x: i16, pub y: i16, pub state: u16, pub same_screen: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11CrossingEvent {
    pub entered: bool, pub detail: u8, pub time_ms: u32, pub root: u32, pub window: u32, pub child: u32,
    pub root_x: i16, pub root_y: i16, pub x: i16, pub y: i16, pub state: u16, pub mode: u8,
    pub focus: bool, pub same_screen: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11MappingKind { Modifier, Keyboard, Pointer, Unknown(u8) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11MappingChange { pub kind: X11MappingKind, pub first_keycode: u8, pub count: u8 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11SelectionOwnerChange {
    pub window: X11PeerWindow, pub owner: Option<X11PeerWindow>, pub selection: X11Atom,
    pub reason: u8, pub time_ms: u32, pub selection_time_ms: u32,
}
impl X11SelectionOwnerChange {
    pub(crate) fn is_for(&self, window: X11Window) -> bool {
        self.window.owner == window.owner && self.window.id == window.id
            && self.selection.owner == window.owner && self.owner.is_none_or(|o| o.owner == window.owner)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum X11EventKind {
    Damage(composite::X11CompositeDamage),
    Xkb(X11XkbEvent),
    SelectionOwnerChanged(X11SelectionOwnerChange),
    MappingChanged(X11MappingChange),
    Input(X11InputEvent),
    Crossing(X11CrossingEvent),
    Focus { window: u32, focused: bool, detail: u8, mode: u8 },
    Expose { window: u32, x: u16, y: u16, width: u16, height: u16, remaining: u16 },
    Destroy { event_window: u32, window: u32 },
    Map { event_window: u32, window: u32, override_redirect: bool },
    Unmap { event_window: u32, window: u32, from_configure: bool },
    Reparent { event_window: u32, window: u32, parent: u32, x: i16, y: i16, override_redirect: bool },
    Configure { event_window: u32, window: u32, above_sibling: u32, geometry: X11WindowGeometry, border_width: u16, override_redirect: bool },
    PropertyChanged { window: u32, atom: u32, time_ms: u32, state: X11PropertyState },
    SelectionCleared { time_ms: u32, owner_window: u32, selection: u32 },
    SelectionRequested(X11SelectionRequestEvent),
    SelectionNotified(X11SelectionNotifyEvent),
    ClientMessage { window: u32, message_type: u32, format: u8, data: [u8; CLIENT_MESSAGE_BYTES] },
    CloseRequested { window: X11Window, time_ms: u32 },
    TakeFocusRequested { window: X11Window, time_ms: u32 },
    Generic(X11GenericEvent),
    Opaque { event_type: u8, bytes: [u8; SERVER_PACKET_BYTES] },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct X11Event { pub sequence: Option<u16>, pub synthetic: bool, pub kind: X11EventKind }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct X11GenericEvent { header: [u8; SERVER_PACKET_BYTES], additional: Vec<u8> }
impl X11GenericEvent {
    pub const fn extension_opcode(&self) -> u8 { self.header[1] }
    pub fn event_type(&self) -> u16 { u16::from_le_bytes([self.header[8], self.header[9]]) }
    pub fn header(&self) -> &[u8; SERVER_PACKET_BYTES] { &self.header }
    pub fn additional(&self) -> &[u8] { &self.additional }
}

#[derive(Debug)]
pub struct X11Reply { pub sequence: u16, pub header: [u8; SERVER_PACKET_BYTES], pub additional: Vec<u8> }

#[derive(Debug)]
pub enum X11ServerMessage { Event(X11Event), Error(X11RequestError), Reply(X11Reply) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11FocusDestination { None, PointerRoot, Owned(X11Window), Peer(X11PeerWindow) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11FocusRevert { None, PointerRoot, Parent }
impl X11FocusRevert {
    fn encoded(self) -> u8 { match self { Self::None => 0, Self::PointerRoot => 1, Self::Parent => 2 } }
    fn decoded(value: u8) -> Result<Self, X11Error> {
        match value { 0 => Ok(Self::None), 1 => Ok(Self::PointerRoot), 2 => Ok(Self::Parent), _ => Err(err_invalid("input focus revert policy")) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11FocusTime { value: u32 }
impl X11FocusTime {
    pub const fn current_time() -> Self { Self { value: 0 } }
    pub fn timestamp(value: u32) -> Result<Self, X11Error> {
        if value == 0 { return Err(err_invalid("use explicit focus CurrentTime")); }
        Ok(Self { value })
    }
    pub const fn value(self) -> u32 { self.value }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11ObservedFocus { None, PointerRoot, Window(X11PeerWindow) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11FocusState { pub focus: X11ObservedFocus, pub revert_to: X11FocusRevert }

#[derive(Debug)]
pub struct X11ObservedMessage { message: X11ServerMessage, event_serial: Option<X11EventSerial> }
impl X11ObservedMessage {
    pub(crate) fn unqualified_event(event: X11Event) -> Self { Self { message: X11ServerMessage::Event(event), event_serial: None } }
    pub fn message(&self) -> &X11ServerMessage { &self.message }
    pub(crate) const fn event_serial(&self) -> Option<X11EventSerial> { self.event_serial }
    pub(crate) fn into_message(self) -> X11ServerMessage { self.message }
}

#[derive(Debug)]
pub struct X11SyncReport { pub request: X11Request, pub errors: Vec<X11RequestError>, pub omitted: usize }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11ReportStage { Validation, Preflight, Read, Write, Query }

#[derive(Debug)]
pub struct X11ReportFailure { pub stage: X11ReportStage, pub error: X11Error }
impl X11ReportFailure { pub fn new(stage: X11ReportStage, error: X11Error) -> Self { Self { stage, error } } }

pub struct X11Connection {
    stream: Option<X11Stream>,
    owner: OwnerId,
    setup: X11Setup,
    screen: usize,
    next_resource: u64,
    sequence: u64,
    server_sequence_floor: u64,
    last_event_serial: Option<X11EventSerial>,
    error_traps: Vec<error_trap::TrapRecord>,
    error_trap_processed: u64,
    error_trap_barrier: bool,
    windows: BTreeSet<u32>,
    pending_creates: BTreeMap<u16, u32>,
    image_formats: BTreeMap<u32, ImageTargetFormat>,
    visual_colormaps: BTreeMap<(u32, u32), u32>,
    pending_colormaps: BTreeMap<u16, (u32, u32)>,
    graphics_contexts: BTreeSet<u32>,
    pending_graphics_contexts: BTreeMap<u16, u32>,
    atoms: BTreeMap<X11AtomName, X11Atom>,
    screen_icc_observer: Option<ScreenIccObserver>,
    output_watch: Option<outputs::OutputWatchState>,
    class_frozen: BTreeSet<u32>,
    composites: BTreeMap<u32, composite::CompositeRecord>,
    drag_grab: Option<drag_grab::DragGrabRecord>,
    input_negotiation: Option<input::InputNegotiation>,
    cursors: Vec<cursor::X11CursorLease>,
    cursor_policy: cursor::X11CursorPolicy,
    xkb_event_base: Option<u8>,
    xfixes_event_base: Option<u8>,
    wm_protocols: BTreeMap<u32, WmProtocolState>,
    protocol_epochs: VecDeque<X11ProtocolEpoch>,
    present_opcode: Option<u8>,
    dri3_negotiation: Option<(u8, X11GpuProtocolVersion)>,
    present_selections: Vec<X11PresentSelection>,
    queued: VecDeque<DeferredMessage>,
    incoming: Vec<u8>,
}

#[derive(Clone, Copy)]
struct ImageTargetFormat { format: X11ImageFormat, root: u32, depth: u8 }

impl X11Connection {
    #[cfg(unix)]
    pub fn connect(display: X11Display, cookie: Option<&X11Cookie>, timeout: Duration) -> Result<Self, X11Error> {
        Self::from_stream(UnixStream::connect(display.socket_path())?, display.screen, cookie, timeout)
    }

    #[cfg(not(unix))]
    pub fn connect(_display: X11Display, _cookie: Option<&X11Cookie>, _timeout: Duration) -> Result<Self, X11Error> {
        Err(err_unsupported("x11 unix socket unsupported on this platform"))
    }

    #[cfg(unix)]
    pub fn from_stream(
        mut stream: UnixStream,
        screen: u16,
        cookie: Option<&X11Cookie>,
        timeout: Duration,
    ) -> Result<Self, X11Error> {
        if timeout.is_zero() || timeout > MAX_X11_IO_TIMEOUT { return Err(err_invalid("socket timeout")); }
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        let name = if cookie.is_some() { COOKIE_PROTOCOL } else { &[] };
        let mut req = vec![LITTLE_ENDIAN_MARKER, 0];
        put_u16s(&mut req, &[PROTOCOL_MAJOR, PROTOCOL_MINOR, name.len() as u16, cookie.map_or(0, |_| COOKIE_BYTES as u16), 0]);
        req.extend(name);
        pad(&mut req);
        if let Some(cookie) = cookie { req.extend(cookie.bytes); }
        pad(&mut req);
        let sent = stream.write_all(&req);
        req.fill(0);
        sent?;
        let mut prefix = [0u8; 8];
        stream.read_exact(&mut prefix)?;
        let mut hdr = Cursor::new(&prefix);
        let status = hdr.u8()?;
        hdr.skip(1)?;
        let (major, minor) = (hdr.u16()?, hdr.u16()?);
        let mut body = vec![0; usize::from(hdr.u16()?) * WORD_BYTES];
        stream.read_exact(&mut body)?;
        if status != 1 { return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: setup rejected: {status:?}"))); }
        if major != PROTOCOL_MAJOR || minor != PROTOCOL_MINOR { return Err(err_unsupported("server protocol version or byte order")); }
        let setup = parse_setup(&body)?;
        if usize::from(screen) >= setup.screens.len() { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "x11: screen unavailable")); }
        let next_resource = u64::from(setup.resource_id_base == 0);
        Ok(Self {
            stream: Some(stream), owner: OwnerId::new(), setup, screen: usize::from(screen), next_resource,
            sequence: 0, server_sequence_floor: 0, last_event_serial: None,
            error_traps: Vec::new(), error_trap_processed: 0, error_trap_barrier: false,
            windows: BTreeSet::new(), pending_creates: BTreeMap::new(), image_formats: BTreeMap::new(),
            visual_colormaps: BTreeMap::new(), pending_colormaps: BTreeMap::new(),
            graphics_contexts: BTreeSet::new(), pending_graphics_contexts: BTreeMap::new(),
            atoms: BTreeMap::new(), screen_icc_observer: None, output_watch: None,
            class_frozen: BTreeSet::new(), composites: BTreeMap::new(), drag_grab: None,
            input_negotiation: None, cursors: Vec::new(), cursor_policy: cursor::X11CursorPolicy::default(),
            xkb_event_base: None, xfixes_event_base: None, wm_protocols: BTreeMap::new(),
            protocol_epochs: VecDeque::new(), present_opcode: None, dri3_negotiation: None,
            present_selections: Vec::new(), queued: VecDeque::new(), incoming: Vec::new(),
        })
    }

    pub const fn setup(&self) -> &X11Setup { &self.setup }
    pub fn screen(&self) -> X11Screen { self.setup.screens[self.screen] }
    fn root_peer(&self) -> X11PeerWindow { X11PeerWindow { owner: self.owner, id: self.screen().root } }
    fn check_open(&self) -> Result<(), X11Error> { if self.stream.is_none() { Err(err_closed()) } else { Ok(()) } }
    fn opt_peer(&self, id: u32) -> Result<Option<X11PeerWindow>, X11Error> {
        if id == 0 { Ok(None) } else { Ok(Some(self.peer_window(id)?)) }
    }
    fn send_words(&mut self, opcode: u8, detail: u8, words: &[u32]) -> Result<X11Request, X11Error> {
        let mut bytes = request(opcode, detail, WORD_BYTES + words.len() * WORD_BYTES);
        put_u32s(&mut bytes, words);
        self.send(&bytes)
    }
    fn send_named_request(&mut self, opcode: u8, detail: u8, name: &[u8]) -> Result<X11Request, X11Error> {
        let mut bytes = request(opcode, detail, QUERY_EXTENSION_FIXED_BYTES + name.len() + padding(name.len()));
        put_u16s(&mut bytes, &[name.len() as u16, 0]);
        bytes.extend_from_slice(name);
        pad(&mut bytes);
        self.send(&bytes)
    }
    fn send_event_packet(&mut self, propagate: u8, dest: u32, mask: u32, fill: impl FnOnce(&mut Vec<u8>)) -> Result<X11Request, X11Error> {
        let mut bytes = request(OPCODE_SEND_EVENT, propagate, SEND_EVENT_BYTES);
        put_u32s(&mut bytes, &[dest, mask]);
        fill(&mut bytes);
        bytes.resize(SEND_EVENT_BYTES, 0);
        self.send(&bytes)
    }
    fn setup_root_screen(&self, root: u32) -> Option<(usize, X11Screen)> {
        self.setup.screens.iter().position(|s| s.root == root).map(|i| (i, self.setup.screens[i]))
    }

    fn drawable_visual(&mut self, window: X11PeerWindow) -> Result<(X11WindowAttributes, X11GeometryObservation, X11Visual), X11Error> {
        let attributes = self.query_window_attributes(window)?;
        let geometry = self.query_window_geometry(window)?;
        let (index, _) = self.setup_root_screen(geometry.root.id).ok_or_else(|| err_unsupported("drawable screen root"))?;
        let visual = self.setup.screen_metadata[index].visuals.iter().copied()
            .find(|v| v.id == attributes.visual_id && v.depth == geometry.depth)
            .ok_or_else(|| err_unsupported("drawable visual description"))?;
        Ok((attributes, geometry, visual))
    }

    pub fn create_window(&mut self, geometry: X11WindowGeometry, events: X11EventMask) -> Result<(X11Window, X11Request), X11Error> {
        self.create_owned_window(self.screen().root, geometry, events, false, false, None)
    }

    pub fn create_output_window(
        &mut self, parent: X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask, override_redirect: bool,
    ) -> Result<(X11Window, X11Request, X11Screen), X11Error> {
        self.check_peer(parent)?;
        let (_, screen) = self.setup_root_screen(parent.id).ok_or_else(|| err_unsupported("InputOutput creation requires a setup root"))?;
        let (window, request) = self.create_owned_window(parent.id, geometry, events, false, override_redirect, None)?;
        Ok((window, request, screen))
    }

    pub fn create_output_window_with_visual(
        &mut self, parent: X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask,
        visual: X11Visual, override_redirect: bool,
    ) -> Result<(X11Window, X11Request, X11Screen), X11Error> {
        self.check_peer(parent)?;
        geometry.validate()?;
        let (index, screen) = self.setup_root_screen(parent.id).or_else(|| self.visual_screen(visual))
            .ok_or_else(|| err_unsupported("visual output requires a screen visual"))?;
        if !self.setup.screen_metadata[index].visuals.contains(&visual) {
            return Err(err_invalid("output visual not on selected screen"));
        }
        let key = (screen.root, visual.id);
        let colormap = if visual == screen.visual {
            screen.default_colormap
        } else if let Some(&cm) = self.visual_colormaps.get(&key) {
            cm
        } else {
            let id = self.allocate_resource()?;
            let create = self.send_words(OPCODE_CREATE_COLORMAP, 0, &[id, screen.root, visual.id])?;
            self.visual_colormaps.insert(key, id);
            self.pending_colormaps.insert(create.sequence as u16, key);
            id
        };
        let (window, request) = self.create_owned_window(parent.id, geometry, events, false, override_redirect, Some((visual, colormap)))?;
        Ok((window, request, screen))
    }

    fn visual_screen(&self, visual: X11Visual) -> Option<(usize, X11Screen)> {
        let i = self.setup.screen_metadata.iter().position(|m| m.visuals.contains(&visual))?;
        Some((i, *self.setup.screens.get(i)?))
    }

    pub(crate) fn create_child_output_window(&mut self, parent: X11Window, geometry: X11WindowGeometry, events: X11EventMask) -> Result<(X11Window, X11Request), X11Error> {
        self.check_window(parent)?;
        self.create_owned_window(parent.id(), geometry, events, false, false, None)
    }
    pub(crate) fn create_child_input_window(&mut self, parent: X11Window, geometry: X11WindowGeometry, events: X11EventMask) -> Result<(X11Window, X11Request), X11Error> {
        self.check_window(parent)?;
        self.create_owned_window(parent.id(), geometry, events, true, false, None)
    }
    pub(crate) fn create_input_window_with_policy(&mut self, parent: X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask, override_redirect: bool) -> Result<(X11Window, X11Request), X11Error> {
        self.check_peer(parent)?;
        self.create_owned_window(parent.id, geometry, events, true, override_redirect, None)
    }

    fn create_owned_window(
        &mut self, parent: u32, geometry: X11WindowGeometry, events: X11EventMask,
        input_only: bool, override_redirect: bool, visual: Option<(X11Visual, u32)>,
    ) -> Result<(X11Window, X11Request), X11Error> {
        geometry.validate()?;
        let screen = (!input_only).then(|| self.setup_root_screen(parent).map(|(_, s)| s)).flatten();
        if !input_only && screen.is_none() && visual.is_none() && !self.windows.contains(&parent) {
            return Err(err_unsupported("InputOutput creation requires a setup root or owned parent"));
        }
        let bypass = input_only || override_redirect;
        let mut attrs = ATTRIBUTE_EVENT_MASK;
        if !input_only { attrs |= ATTRIBUTE_BIT_GRAVITY; }
        if visual.is_some() { attrs |= ATTRIBUTE_COLORMAP | ATTRIBUTE_BORDER_PIXEL; }
        if screen.is_some() { attrs |= ATTRIBUTE_BACKGROUND_PIXEL; }
        if bypass { attrs |= CORE_OVERRIDE_REDIRECT_MASK; }
        let (depth, visual_id) = match (visual, screen) {
            (Some((v, _)), _) => (v.depth, v.id),
            (None, Some(s)) => (s.visual.depth, s.visual.id),
            (None, None) => (0, 0),
        };
        let id = self.allocate_resource()?;
        let mut bytes = request(OPCODE_CREATE_WINDOW, depth, CREATE_WINDOW_HEADER_BYTES + attrs.count_ones() as usize * WORD_BYTES);
        put_u32s(&mut bytes, &[id, parent]);
        put_u16s(&mut bytes, &[
            geometry.x as u16, geometry.y as u16, geometry.width, geometry.height, 0,
            if input_only { CORE_INPUT_ONLY_CLASS } else { INPUT_OUTPUT_CLASS },
        ]);
        put_u32s(&mut bytes, &[visual_id, attrs]);
        if let Some(s) = screen { put_u32(&mut bytes, if visual.is_some() { 0 } else { s.black_pixel }); }
        if visual.is_some() { put_u32(&mut bytes, 0); }
        if !input_only { put_u32(&mut bytes, NORTH_WEST_GRAVITY); }
        if bypass { put_u32(&mut bytes, u32::from(override_redirect)); }
        put_u32(&mut bytes, events.bits());
        if let Some((_, colormap)) = visual { put_u32(&mut bytes, colormap); }
        let token = self.send(&bytes)?;
        self.windows.insert(id);
        self.pending_creates.insert(token.sequence as u16, id);
        Ok((X11Window { owner: self.owner, id }, token))
    }

    pub fn map_window(&mut self, window: X11Window) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        let req = self.resource_request(OPCODE_MAP_WINDOW, window.id)?;
        self.class_frozen.insert(window.id);
        Ok(req)
    }

    pub fn configure_window(&mut self, window: X11Window, geometry: X11WindowGeometry) -> Result<X11Request, X11Error> {
        geometry.validate()?;
        self.configure_core_fields(window, Some((geometry.x, geometry.y)), Some((geometry.width, geometry.height)))
    }

    pub fn destroy_window(&mut self, window: X11Window) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        let token = self.resource_request(OPCODE_DESTROY_WINDOW, window.id)?;
        self.forget_window(window.id);
        Ok(token)
    }

    pub(crate) fn read_message(&mut self) -> Result<X11ServerMessage, X11Error> {
        self.read_observed_message().map(X11ObservedMessage::into_message)
    }

    pub(crate) fn read_observed_message(&mut self) -> Result<X11ObservedMessage, X11Error> {
        self.check_open()?;
        if let Some(message) = self.queued.pop_front() {
            return Ok(match message {
                DeferredMessage::Event(e) => X11ObservedMessage { message: X11ServerMessage::Event(e.event), event_serial: e.serial },
                DeferredMessage::Error(e) => X11ObservedMessage { message: X11ServerMessage::Error(e), event_serial: None },
            });
        }
        let message = self.read_wire_message()?;
        Ok(X11ObservedMessage { message, event_serial: self.last_event_serial.take() })
    }

    pub fn poll_message(&mut self, timeout: Duration) -> Result<Option<X11ServerMessage>, X11Error> {
        self.poll_observed_message(timeout).map(|m| m.map(X11ObservedMessage::into_message))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn input_descriptor(&self) -> Option<std::os::fd::RawFd> {
        use std::os::fd::AsRawFd;
        self.stream.as_ref().map(|s| s.as_raw_fd())
    }

    pub(crate) fn has_pending_input(&mut self) -> bool {
        if !self.queued.is_empty() { return true; }
        let Ok(desired) = packet_length(&self.incoming, None) else { return true };
        if self.incoming.len() == desired { return true; }
        let Some(stream) = self.stream.as_mut() else { return false };
        if stream.set_nonblocking(true).is_err() { return false; }
        let mut scratch = [0u8; SERVER_PACKET_BYTES];
        let wanted = (desired - self.incoming.len()).min(scratch.len());
        let readable = match stream.read(&mut scratch[..wanted]) {
            Ok(n) => { self.incoming.extend_from_slice(&scratch[..n]); true }
            Err(e) => !matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted),
        };
        if stream.set_nonblocking(false).is_err() { self.stream = None; return true; }
        readable
    }

    pub fn poll_observed_message(&mut self, timeout: Duration) -> Result<Option<X11ObservedMessage>, X11Error> {
        self.check_open()?;
        if timeout > MAX_X11_IO_TIMEOUT { return Err(err_limit("poll timeout")); }
        if !self.queued.is_empty() { return self.read_observed_message().map(Some); }
        match self.read_poll_packet(timeout) {
            Ok(Some((header, additional))) => {
                let message = self.apply_message_result(decode_server_packet(header, additional))?;
                Ok(Some(X11ObservedMessage { message, event_serial: self.last_event_serial.take() }))
            }
            Ok(None) => Ok(None),
            Err(error) => self.close_with(error),
        }
    }

    pub fn set_input_focus(&mut self, destination: X11FocusDestination, revert_to: X11FocusRevert, time: X11FocusTime) -> Result<X11Request, X11Error> {
        let focus = match destination {
            X11FocusDestination::None => 0,
            X11FocusDestination::PointerRoot => 1,
            X11FocusDestination::Owned(w) => { self.check_window(w)?; w.id }
            X11FocusDestination::Peer(w) => {
                self.check_peer(w)?;
                if w.id == 1 { return Err(err_invalid_win()); }
                w.id
            }
        };
        self.send_words(OPCODE_SET_INPUT_FOCUS, revert_to.encoded(), &[focus, time.value()])
    }

    fn query_input_focus(&mut self) -> Result<(X11FocusState, X11SyncReport), X11Error> {
        let token = self.send(&request(OPCODE_GET_INPUT_FOCUS, 0, WORD_BYTES))?;
        let (mut errors, mut omitted) = (Vec::new(), 0);
        let mut keep = |error, errors: &mut Vec<X11RequestError>| {
            if errors.len() < MAX_X11_BARRIER_ERRORS { errors.push(error); } else { omitted += 1; }
        };
        for message in std::mem::take(&mut self.queued) {
            match message { DeferredMessage::Error(e) => keep(e, &mut errors), event => self.queued.push_back(event) }
        }
        loop {
            match self.read_wire_message()? {
                X11ServerMessage::Reply(reply) => {
                    if reply.sequence != token.sequence as u16 || reply.header[0] != REPLY_TYPE || !reply.additional.is_empty() {
                        return self.close_with(err_invalid("unexpected input focus reply"));
                    }
                    let revert_to = match X11FocusRevert::decoded(reply.header[1]) {
                        Ok(v) => v, Err(e) => return self.close_with(e),
                    };
                    let mut fields = Cursor::new(&reply.header);
                    fields.skip(8)?;
                    let focus = match fields.u32()? {
                        0 => X11ObservedFocus::None,
                        1 => X11ObservedFocus::PointerRoot,
                        id => X11ObservedFocus::Window(self.peer_window(id)?),
                    };
                    self.server_sequence_floor = self.server_sequence_floor.max(token.sequence);
                    self.pending_creates.clear();
                    self.pending_graphics_contexts.clear();
                    self.pending_colormaps.clear();
                    self.protocol_epochs.clear();
                    return Ok((X11FocusState { focus, revert_to }, X11SyncReport { request: token, errors, omitted }));
                }
                X11ServerMessage::Error(e) if e.is_for(token) => return self.close_with(x11_server_request_error(e)),
                X11ServerMessage::Error(e) => keep(e, &mut errors),
                X11ServerMessage::Event(e) => self.defer_event(e),
            }
        }
    }

    pub fn get_input_focus(&mut self) -> Result<X11FocusState, X11Error> { Ok(self.query_input_focus()?.0) }

    pub fn synchronize(&mut self) -> Result<X11SyncReport, X11Error> {
        let previous = std::mem::replace(&mut self.error_trap_barrier, true);
        let obs = self.query_input_focus();
        self.error_trap_barrier = previous;
        Ok(obs?.1)
    }

    fn confirm(&mut self, requests: &[X11Request]) -> Result<(), X11Error> {
        match self.synchronize()?.errors.into_iter().find(|e| requests.iter().any(|r| e.is_for(*r))) {
            Some(e) => Err(x11_server_request_error(e)),
            None => Ok(()),
        }
    }

    pub fn request_serial_snapshot(&self) -> Result<X11RequestSerial, X11Error> {
        self.check_open()?;
        Ok(X11RequestSerial { owner: self.owner, next: self.sequence + 1 })
    }
    pub fn is_closed(&self) -> bool { self.stream.is_none() }
    pub fn image_format(&self) -> Result<X11ImageFormat, X11Error> {
        self.check_open()?;
        X11ImageFormat::select(&self.setup, self.screen())
    }

    fn image_target_format(&mut self, window: X11PeerWindow) -> Result<ImageTargetFormat, X11Error> {
        self.check_peer(window)?;
        let owned = self.windows.contains(&window.id);
        if let Some(&cached) = self.image_formats.get(&window.id).filter(|_| owned) { return Ok(cached); }
        let (attrs, geom, visual) = self.drawable_visual(window)?;
        if attrs.input_only { return Err(err_unsupported("InputOnly image target")); }
        let target = ImageTargetFormat {
            format: X11ImageFormat::select_visual(&self.setup, visual)?, root: geom.root.id, depth: geom.depth,
        };
        if owned { self.image_formats.insert(window.id, target); }
        Ok(target)
    }

    pub fn read_image(&mut self, window: X11PeerWindow, rectangle: X11WindowGeometry) -> Result<CpuSurface, X11ImageReadbackError> {
        let format = self.image_target_format(window)?.format;
        let maximum = format.readback_bytes(rectangle.width, rectangle.height)?;
        let req = self.send(&pixel::readback_request(window, rectangle))?;
        let reply = self.await_reply_with_limit(req, None, maximum)?;
        format.decode_reply(rectangle.width, rectangle.height, &reply)
    }

    pub fn create_graphics_context(&mut self, window: X11Window) -> Result<(X11GraphicsContext, X11Request), X11Error> {
        self.check_window(window)?;
        let target = self.image_target_format(self.peer_window(window.id)?)?;
        let id = self.allocate_resource()?;
        let token = self.send_words(OPCODE_CREATE_GC, 0, &[
            id, window.id, 1 | (1 << 1) | (1 << 16), 3, ((1u64 << target.depth) - 1) as u32, 0,
        ])?;
        self.graphics_contexts.insert(id);
        self.pending_graphics_contexts.insert(token.sequence as u16, id);
        Ok((X11GraphicsContext { owner: self.owner, id, root: target.root, depth: target.depth }, token))
    }

    pub fn free_graphics_context(&mut self, context: X11GraphicsContext) -> Result<X11Request, X11Error> {
        self.check_graphics_context(context)?;
        let req = self.resource_request(OPCODE_FREE_GC, context.id)?;
        self.graphics_contexts.remove(&context.id);
        Ok(req)
    }

    pub fn upload_surface(&mut self, window: X11Window, context: X11GraphicsContext, surface: &CpuSurface, position: X11ImagePosition) -> Result<Option<X11Request>, X11Error> {
        let progress = self.upload_surface_reported(window, context, surface, position);
        match progress.failure { Some(f) => Err(f.error), None => Ok(progress.last) }
    }

    pub(crate) fn upload_surface_reported(&mut self, window: X11Window, context: X11GraphicsContext, surface: &CpuSurface, position: X11ImagePosition) -> X11ImageUploadProgress {
        let mut progress = X11ImageUploadProgress::default();
        let plan = match self.upload_plan(window, context, surface, position) {
            Ok(p) => p,
            Err(e) => { progress.failure = Some(X11ReportFailure::new(X11ReportStage::Validation, e)); return progress; }
        };
        progress.planned_requests = plan.requests;
        let mut scratch = Vec::with_capacity(plan.maximum_request_bytes);
        for index in 0..plan.requests {
            let tile = plan.tile(index);
            plan.encode(&mut scratch, surface, window.id, context.id, &tile);
            match self.send(&scratch) {
                Ok(req) => progress.record(req, &tile, scratch.len()),
                Err(e) => { progress.failure = Some(X11ReportFailure::new(X11ReportStage::Write, e)); break; }
            }
        }
        progress
    }

    fn upload_plan(&mut self, window: X11Window, context: X11GraphicsContext, surface: &CpuSurface, position: X11ImagePosition) -> Result<ImagePlan, X11Error> {
        self.check_window(window)?;
        self.check_graphics_context(context)?;
        let target = self.image_target_format(self.peer_window(window.id)?)?;
        if context.root != target.root || context.depth != target.depth { return Err(err_invalid_gc()); }
        ImagePlan::new(target.format, surface, position, self.setup.maximum_request_words)
    }

    fn check_graphics_context(&self, context: X11GraphicsContext) -> Result<(), X11Error> {
        self.check_open()?;
        if context.owner != self.owner || !self.graphics_contexts.contains(&context.id) { return Err(err_invalid_gc()); }
        Ok(())
    }

    pub fn intern_atom(&mut self, name: &X11AtomName, only_if_exists: bool) -> Result<Option<X11Atom>, X11Error> {
        self.check_open()?;
        if let Some(&atom) = self.atoms.get(name) { return Ok(Some(atom)); }
        let token = self.send_named_request(OPCODE_INTERN_ATOM, u8::from(only_if_exists), &name.bytes)?;
        let reply = self.await_core_reply(token)?;
        if !reply.additional.is_empty() { return self.close_with(err_invalid("unexpected atom reply")); }
        let mut fields = Cursor::new(&reply.header);
        fields.skip(8)?;
        let id = fields.u32()?;
        if id == 0 {
            return if only_if_exists { Ok(None) } else { self.close_with(err_invalid("zero created atom")) };
        }
        let atom = self.predefined(id);
        self.atoms.insert(name.clone(), atom);
        Ok(Some(atom))
    }

    pub fn get_atom_name(&mut self, atom: X11Atom) -> Result<X11AtomName, X11Error> {
        self.check_atom(atom)?;
        if let Some((name, _)) = self.atoms.iter().find(|(_, k)| **k == atom) { return Ok(name.clone()); }
        let token = self.resource_request(OPCODE_GET_ATOM_NAME, atom.id)?;
        let reply = self.await_core_reply(token)?;
        let len = usize::from(u16::from_le_bytes([reply.header[8], reply.header[9]]));
        if len == 0 || reply.additional.len() != len + padding(len) {
            return self.close_with(err_invalid("atom name reply length"));
        }
        X11AtomName::new(reply.additional[..len].to_vec())
    }

    pub(crate) fn read_screen_icc_profile(&mut self) -> Result<X11ScreenIccState, X11Error> { Ok(self.read_screen_icc()?.1) }

    fn read_screen_icc(&mut self) -> Result<(Option<X11Atom>, X11ScreenIccState), X11Error> {
        let Some(atom) = self.intern_atom(&X11AtomName::new(b"_ICC_PROFILE".to_vec())?, true)? else {
            return Ok((None, X11ScreenIccState::Absent));
        };
        let prop = self.get_property(self.root_peer(), atom, None, 0, (MAX_X11_PROPERTY_BYTES / WORD_BYTES) as u32, false)?;
        let state = if prop.property_type.is_none() {
            X11ScreenIccState::Absent
        } else if prop.property_type != Some(self.predefined(PREDEFINED_CARDINAL)) || prop.format != PROPERTY_FORMAT_BYTES {
            X11ScreenIccState::UnsupportedProperty
        } else if prop.bytes_after != 0 {
            X11ScreenIccState::Incomplete
        } else {
            let data = prop.data.ok_or_else(|| err_invalid("ICC property data absent"))?;
            match IccProfile::parse(data.encoded()) {
                Ok(profile) => X11ScreenIccState::Parsed(Arc::new(profile)),
                Err(source) => X11ScreenIccState::ProfileRejected(source),
            }
        };
        Ok((Some(atom), state))
    }

    pub(crate) fn subscribe_screen_icc_profile(&mut self) -> Result<(X11ScreenIccState, Option<X11ScreenIccSubscription>), X11Error> {
        if self.screen_icc_observer.is_some() { return Err(err_invalid("ICC root already subscribed")); }
        let root = self.root_peer();
        let (atom, state) = self.read_screen_icc()?;
        let Some(atom) = atom else { return Ok((state, None)) };
        let previous = self.get_peer_event_mask(root)?.events;
        let installed = X11EventMask(previous.0 | X11EventMask::PROPERTY_CHANGED.0);
        if installed != previous {
            let write = self.set_peer_event_mask(root, installed)?;
            self.confirm(&[write])?;
        }
        let token = X11ScreenIccSubscription { root, atom };
        self.screen_icc_observer = Some(ScreenIccObserver { token, previous, installed });
        Ok((state, Some(token)))
    }

    pub(crate) fn unsubscribe_screen_icc_profile(&mut self, subscription: X11ScreenIccSubscription) -> Result<(), X11Error> {
        let obs = self.screen_icc_observer.as_ref().filter(|o| o.token == subscription)
            .ok_or_else(|| err_invalid("foreign or retired ICC root subscription"))?;
        let (previous, installed) = (obs.previous, obs.installed);
        if self.get_peer_event_mask(subscription.root)?.events == installed && previous != installed {
            let write = self.set_peer_event_mask(subscription.root, previous)?;
            self.confirm(&[write])?;
        }
        self.screen_icc_observer = None;
        Ok(())
    }

    pub(crate) fn current_screen_icc_subscription(&self) -> Option<X11ScreenIccSubscription> {
        self.screen_icc_observer.as_ref().map(|o| o.token)
    }

    pub(crate) fn observe_screen_icc_event(&self, subscription: X11ScreenIccSubscription, event: &X11Event) -> bool {
        self.stream.is_some()
            && self.screen_icc_observer.as_ref().is_some_and(|o| o.token == subscription)
            && !event.synthetic
            && matches!(&event.kind, X11EventKind::PropertyChanged { window, atom, .. }
                if *window == subscription.root.id && *atom == subscription.atom.id)
    }

    pub(crate) fn query_gpu_protocol(&mut self, protocol: X11GpuProtocol, offered: X11GpuProtocolVersion) -> Result<Option<X11GpuProtocolVersion>, X11Error> {
        let report = self.query_gpu_protocol_reported(protocol, offered);
        match report.failure { Some(f) => Err(f.error), None => Ok(report.negotiated) }
    }

    pub(crate) fn query_dri3_modifiers(&mut self, window: X11Window, depth: u8, bits_per_pixel: u8) -> Result<X11Dri3Modifiers, X11Error> {
        let report = self.query_dri3_modifiers_reported(window, depth, bits_per_pixel);
        match (report.modifiers, report.failure) {
            (_, Some(f)) => Err(f.error),
            (Some(m), None) => Ok(m),
            (None, None) => Err(err_invalid("DRI3 modifier report")),
        }
    }

    fn dri3_opcode(&self) -> Result<u8, X11Error> {
        let (opcode, version) = self.dri3_negotiation.ok_or_else(|| err_unsupported("DRI3 not negotiated on this connection"))?;
        if version.minor < 2 { return Err(err_unsupported("DRI3 requires version 1.2")); }
        Ok(opcode)
    }

    pub(crate) fn select_present_events(&mut self, window: X11Window, mask: X11PresentEventMask) -> Result<X11PresentSelection, X11Error> {
        self.check_window(window)?;
        if mask == X11PresentEventMask::NONE { return Err(err_invalid("empty initial Present interests")); }
        let opcode = self.present_opcode.ok_or_else(|| err_unsupported("Present not negotiated on this connection"))?;
        let event_id = self.allocate_resource()?;
        let request = self.present_select_input(opcode, event_id, window, mask)?;
        let selection = X11PresentSelection { window, event_id, opcode, mask, request };
        self.present_selections.push(selection);
        Ok(selection)
    }

    fn present_select_input(&mut self, opcode: u8, event_id: u32, window: X11Window, mask: X11PresentEventMask) -> Result<X11Request, X11Error> {
        self.send_words(opcode, PRESENT_SELECT_INPUT_OPCODE, &[event_id, window.id, mask.bits()])
    }

    pub(crate) fn deselect_present_events(&mut self, selection: X11PresentSelection) -> Result<X11Request, X11Error> {
        let index = self.check_present_selection(selection)?;
        let req = self.present_select_input(selection.opcode, selection.event_id, selection.window, X11PresentEventMask::NONE)?;
        self.present_selections.remove(index);
        Ok(req)
    }

    pub(crate) fn notify_present_msc(&mut self, selection: X11PresentSelection, serial: u32, schedule: X11PresentMscSchedule) -> Result<X11Request, X11Error> {
        self.check_present_selection(selection)?;
        if !selection.mask.contains(X11PresentEventMask::COMPLETE) { return Err(err_invalid("Present Complete interest required")); }
        let mut bytes = request(selection.opcode, PRESENT_NOTIFY_MSC_OPCODE, 40);
        put_u32s(&mut bytes, &[selection.window.id, serial, 0]);
        schedule.encode(&mut bytes);
        self.send(&bytes)
    }

    pub(crate) fn query_present_capabilities(&mut self, window: X11Window) -> Result<X11PresentCapabilities, X11Error> {
        self.check_window(window)?;
        let opcode = self.present_opcode.ok_or_else(|| err_unsupported("Present not negotiated on this connection"))?;
        let token = self.send_words(opcode, PRESENT_QUERY_CAPABILITIES_OPCODE, &[window.id])?;
        let reply = self.await_reply(token, Some(u16::from(PRESENT_QUERY_CAPABILITIES_OPCODE)))?;
        if !reply.additional.is_empty() { return self.close_with(err_invalid("Present capabilities reply length")); }
        let mut fields = Cursor::new(&reply.header);
        fields.skip(8)?;
        Ok(X11PresentCapabilities(fields.u32()?))
    }

    fn check_present_selection(&self, selection: X11PresentSelection) -> Result<usize, X11Error> {
        self.check_window(selection.window)?;
        if self.present_opcode != Some(selection.opcode) { return Err(err_unsupported("Present not negotiated on this connection")); }
        self.present_selections.iter().position(|c| *c == selection).ok_or_else(|| err_invalid("inactive or foreign Present selection"))
    }

    pub fn keyboard_mapping(&mut self) -> Result<X11CoreKeymap, X11Error> {
        let range = X11KeyboardRange::from_setup(&self.setup).map_err(err_keyboard)?;
        self.get_keyboard_mapping(X11KeyboardMappingRequest::all(range).map_err(err_keyboard)?)
    }

    fn check_keyboard_range(&self, range: X11KeyboardRange) -> Result<(), X11Error> {
        if range != X11KeyboardRange::from_setup(&self.setup).map_err(err_keyboard)? {
            return Err(err_keyboard(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11 keyboard: invalid range")));
        }
        Ok(())
    }

    pub fn get_keyboard_mapping(&mut self, query: X11KeyboardMappingRequest) -> Result<X11CoreKeymap, X11Error> {
        self.check_keyboard_range(query.range())?;
        let token = self.send(&query.wire_bytes())?;
        let reply = self.await_core_reply(token)?;
        X11CoreKeymap::from_reply(query, token, &reply).map_err(err_keyboard)
    }

    pub fn modifier_mapping(&mut self) -> Result<X11CoreModifierMap, X11Error> {
        let range = X11KeyboardRange::from_setup(&self.setup).map_err(err_keyboard)?;
        self.get_modifier_mapping(X11ModifierMappingRequest::new(range))
    }

    pub fn get_modifier_mapping(&mut self, query: X11ModifierMappingRequest) -> Result<X11CoreModifierMap, X11Error> {
        self.check_keyboard_range(query.range())?;
        let token = self.send(&query.wire_bytes())?;
        let reply = self.await_core_reply(token)?;
        X11CoreModifierMap::from_reply(query, token, &reply).map_err(err_keyboard)
    }

    pub fn change_property(&mut self, window: X11Window, property: X11Atom, property_type: X11Atom, data: &X11PropertyData) -> Result<X11Request, X11Error> {
        if property.id == PREDEFINED_WM_CLASS && self.class_frozen.contains(&window.id) {
            return Err(err_unsupported("WM_CLASS after first mapping"));
        }
        self.change_property_mode(window, property, property_type, data, X11PropertyMode::Replace)
    }

    fn change_property_mode(&mut self, window: X11Window, property: X11Atom, property_type: X11Atom, data: &X11PropertyData, mode: X11PropertyMode) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        let token = self.write_property(window.id, property, property_type, data, mode)?;
        if self.wm_protocols.get(&window.id).is_some_and(|s| s.protocols.id == property.id) {
            self.wm_protocols.remove(&window.id);
        }
        Ok(token)
    }

    fn write_property(&mut self, window: u32, property: X11Atom, property_type: X11Atom, data: &X11PropertyData, mode: X11PropertyMode) -> Result<X11Request, X11Error> {
        self.check_atom(property)?;
        self.check_atom(property_type)?;
        let protocols = X11AtomName::new(b"WM_PROTOCOLS".to_vec()).ok()
            .and_then(|n| self.atoms.get(&n).copied()).is_some_and(|a| a == property);
        if protocols && self.protocol_epochs.len() >= MAX_X11_PROTOCOL_EPOCHS {
            return Err(err_limit("unqualified WM_PROTOCOLS writes"));
        }
        let len = CHANGE_PROPERTY_FIXED_BYTES + data.bytes.len() + padding(data.bytes.len());
        let mut bytes = request(OPCODE_CHANGE_PROPERTY, mode as u8, len);
        put_u32s(&mut bytes, &[window, property.id, property_type.id]);
        bytes.extend([data.format, 0, 0, 0]);
        put_u32(&mut bytes, data.units);
        bytes.extend(&data.bytes);
        pad(&mut bytes);
        let token = self.send(&bytes)?;
        if protocols {
            let kind = if self.windows.contains(&window) { X11ProtocolWriteKind::Owned } else { X11ProtocolWriteKind::Peer };
            self.protocol_epochs.push_back(X11ProtocolEpoch {
                window: X11PeerWindow { owner: self.owner, id: window }, request: token, kind, protocols: None, rejection: None,
            });
        }
        Ok(token)
    }

    pub fn observed_atom(&self, id: u32) -> Result<X11Atom, X11Error> {
        self.check_open()?;
        if id == 0 { return Err(err_invalid_atom()); }
        Ok(self.predefined(id))
    }

    pub fn peer_window(&self, id: u32) -> Result<X11PeerWindow, X11Error> {
        self.check_open()?;
        if id == 0 { return Err(err_invalid_win()); }
        Ok(X11PeerWindow { owner: self.owner, id })
    }

    pub(crate) fn validate_owned_window(&self, window: X11Window) -> Result<(), X11Error> { self.check_window(window) }
    pub(crate) fn validate_atom(&self, atom: X11Atom) -> Result<(), X11Error> { self.check_atom(atom) }

    pub fn maximum_property_bytes(&self) -> usize {
        let avail = (usize::from(self.setup.maximum_request_words) * WORD_BYTES)
            .saturating_sub(CHANGE_PROPERTY_FIXED_BYTES).min(MAX_X11_PROPERTY_BYTES);
        avail - avail % WORD_BYTES
    }

    pub(crate) fn set_window_event_mask(&mut self, window: X11Window, events: X11EventMask) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        self.set_peer_event_mask(X11PeerWindow { owner: window.owner, id: window.id }, events)
    }

    pub(crate) fn get_peer_event_mask(&mut self, window: X11PeerWindow) -> Result<X11EventMaskObservation, X11Error> {
        self.check_peer(window)?;
        let token = self.resource_request(OPCODE_GET_WINDOW_ATTRIBUTES, window.id)?;
        let reply = self.await_core_reply(token)?;
        if reply.additional.len() != WINDOW_ATTRIBUTES_ADDITIONAL_BYTES {
            return self.close_with(err_invalid("window attributes reply length"));
        }
        let bits = u32::from_le_bytes(reply.additional[4..8].try_into().expect("fixed client mask range"));
        Ok(X11EventMaskObservation { window, events: X11EventMask::from_bits(bits)?, request: token })
    }

    pub fn set_peer_event_mask(&mut self, window: X11PeerWindow, events: X11EventMask) -> Result<X11Request, X11Error> {
        self.check_peer(window)?;
        if let Some(observer) = &mut self.output_watch { observer.invalidate_root(window); }
        self.send_words(OPCODE_CHANGE_WINDOW_ATTRIBUTES, 0, &[window.id, ATTRIBUTE_EVENT_MASK, events.bits()])
    }

    pub fn set_selection_owner(&mut self, selection: X11Atom, window: Option<X11Window>, time_ms: u32) -> Result<X11Request, X11Error> {
        self.check_atom(selection)?;
        if let Some(w) = window { self.check_window(w)?; }
        self.send_words(OPCODE_SET_SELECTION_OWNER, 0, &[window.map_or(0, |w| w.id), selection.id, time_ms])
    }

    pub fn get_selection_owner(&mut self, selection: X11Atom) -> Result<X11SelectionOwner, X11Error> {
        self.check_atom(selection)?;
        let token = self.resource_request(OPCODE_GET_SELECTION_OWNER, selection.id)?;
        let reply = self.await_core_reply(token)?;
        if !reply.additional.is_empty() { return self.close_with(err_invalid("selection owner reply length")); }
        let id = u32::from_le_bytes(reply.header[8..12].try_into().expect("fixed header range"));
        Ok(X11SelectionOwner { window: self.opt_peer(id)?, request: token })
    }

    pub fn convert_selection(
        &mut self, window: X11Window, selection: X11Atom, target: X11Atom, property: Option<X11Atom>, time_ms: u32,
    ) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        self.check_atom(selection)?;
        self.check_atom(target)?;
        if let Some(p) = property { self.check_atom(p)?; }
        self.send_words(OPCODE_CONVERT_SELECTION, 0, &[window.id, selection.id, target.id, property.map_or(0, |a| a.id), time_ms])
    }

    pub fn get_property(
        &mut self, window: X11PeerWindow, property: X11Atom, property_type: Option<X11Atom>,
        offset_words: u32, length_words: u32, delete: bool,
    ) -> Result<X11PropertyReply, X11Error> {
        self.check_peer(window)?;
        self.check_atom(property)?;
        if let Some(pt) = property_type { self.check_atom(pt)?; }
        if delete { self.check_peer_property_deletion(window, property)?; }
        if length_words > (MAX_X11_PROPERTY_BYTES / WORD_BYTES) as u32 {
            return Err(err_limit("GetProperty retrieval bytes"));
        }
        let token = self.send_words(OPCODE_GET_PROPERTY, u8::from(delete), &[
            window.id, property.id, property_type.map_or(0, |a| a.id), offset_words, length_words,
        ])?;
        let reply = self.await_core_reply(token)?;
        let format = reply.header[1];
        let read_word = |o| u32::from_le_bytes(reply.header[o..o + WORD_BYTES].try_into().expect("fixed property header"));
        let (actual_type, bytes_after, units) = (read_word(8), read_word(12), read_word(16));
        if format == 0 {
            if actual_type != 0 || units != 0 || bytes_after != 0 || !reply.additional.is_empty() {
                return self.close_with(err_invalid("absent property reply"));
            }
            return Ok(X11PropertyReply { property_type: None, format: 0, data: None, bytes_after: 0, deleted: false, request: token });
        }
        let unit_bytes = match format {
            PROPERTY_FORMAT_BYTES => 1,
            PROPERTY_FORMAT_SHORTS => 2,
            PROPERTY_FORMAT_WORDS => WORD_BYTES,
            _ => return self.close_with(err_invalid("property reply format")),
        };
        if actual_type == 0 { return self.close_with(err_invalid("nonempty property type")); }
        if property_type.is_some_and(|a| a.id != actual_type) {
            if units != 0 || !reply.additional.is_empty() {
                return self.close_with(err_invalid("mismatched property payload"));
            }
            return Ok(X11PropertyReply {
                property_type: Some(self.observed_atom(actual_type)?), format, data: None, bytes_after, deleted: false, request: token,
            });
        }
        let length = usize::try_from(units).ok().and_then(|u| u.checked_mul(unit_bytes))
            .ok_or_else(|| err_limit("property reply units"))?;
        if actual_type == 0 || length > MAX_X11_PROPERTY_BYTES || length > length_words as usize * WORD_BYTES
            || length + padding(length) != reply.additional.len()
        {
            return self.close_with(err_invalid("property reply size"));
        }
        let mut data = reply.additional;
        data.truncate(length);
        let deleted = delete && bytes_after == 0;
        if deleted { self.invalidate_deleted_protocol(window, property); }
        Ok(X11PropertyReply {
            property_type: Some(self.observed_atom(actual_type)?), format,
            data: Some(X11PropertyData { format, units, bytes: data }),
            bytes_after, deleted, request: token,
        })
    }

    pub fn delete_property(&mut self, window: X11PeerWindow, property: X11Atom) -> Result<X11Request, X11Error> {
        self.check_peer(window)?;
        self.check_atom(property)?;
        self.check_peer_property_deletion(window, property)?;
        let token = self.send_words(OPCODE_DELETE_PROPERTY, 0, &[window.id, property.id])?;
        self.invalidate_deleted_protocol(window, property);
        Ok(token)
    }

    pub fn change_peer_property(&mut self, window: X11PeerWindow, property: X11Atom, property_type: X11Atom, data: &X11PropertyData) -> Result<X11Request, X11Error> {
        self.check_peer(window)?;
        if self.windows.contains(&window.id) {
            return self.change_property(X11Window { owner: self.owner, id: window.id }, property, property_type, data);
        }
        self.write_property(window.id, property, property_type, data, X11PropertyMode::Replace)
    }

    pub fn send_selection_notify(&mut self, window: X11PeerWindow, n: X11SelectionNotifyEvent) -> Result<X11Request, X11Error> {
        self.check_peer(window)?;
        if n.requestor_window != window.id || n.selection == 0 || n.target == 0 || n.property == Some(0) {
            return Err(err_invalid("selection notification fields"));
        }
        self.send_event_packet(0, window.id, 0, |b| {
            b.extend([EVENT_SELECTION_NOTIFY, 0, 0, 0]);
            put_u32s(b, &[n.time_ms, n.requestor_window, n.selection, n.target, n.property.unwrap_or(0)]);
        })
    }

    fn check_peer(&self, window: X11PeerWindow) -> Result<(), X11Error> {
        self.check_open()?;
        if window.owner != self.owner || window.id == 0 { return Err(err_invalid_win()); }
        Ok(())
    }

    fn await_core_reply(&mut self, token: X11Request) -> Result<X11Reply, X11Error> { self.await_reply(token, None) }

    fn await_reply(&mut self, token: X11Request, minor: Option<u16>) -> Result<X11Reply, X11Error> {
        self.await_reply_with_limit(token, minor, MAX_X11_SERVER_PAYLOAD_BYTES)
    }

    fn await_reply_with_limit(&mut self, token: X11Request, minor: Option<u16>, maximum: usize) -> Result<X11Reply, X11Error> {
        if maximum > MAX_X11_EXPLICIT_REPLY_BYTES { return Err(err_limit("explicit reply budget")); }
        loop {
            let result = self.read_packet(Some((token, maximum)));
            match self.apply_message_result(result)? {
                X11ServerMessage::Reply(reply) if reply.sequence == token.sequence as u16 => {
                    self.server_sequence_floor = self.server_sequence_floor.max(token.sequence);
                    return Ok(reply);
                }
                X11ServerMessage::Reply(_) => return self.close_with(err_invalid("unexpected core reply")),
                X11ServerMessage::Error(error) if error.is_for(token) && minor.is_none_or(|o| o == error.minor_opcode) => {
                    self.server_sequence_floor = self.server_sequence_floor.max(token.sequence);
                    return Err(crate::x11::x11_server_request_error(error));
                }
                X11ServerMessage::Error(error) => self.queued.push_back(DeferredMessage::Error(error)),
                X11ServerMessage::Event(event) => self.defer_event(event),
            }
        }
    }

    pub fn set_title(&mut self, window: X11Window, title: &X11WindowTitle) -> Result<(), X11Error> {
        self.check_window(window)?;
        let legacy: Vec<u8> = title.text.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(LATIN1_REPLACEMENT)).collect();
        let utf8_data = X11PropertyData::from_bytes(title.text.as_bytes().to_vec())?;
        let legacy_data = X11PropertyData::from_bytes(legacy)?;
        let property = self.resolve_atom(NAME_NET_WM_NAME)?;
        let property_type = self.resolve_atom(NAME_UTF8_STRING)?;
        self.change_property(window, property, property_type, &utf8_data)?;
        self.change_property(window, self.predefined(PREDEFINED_WM_NAME), self.predefined(PREDEFINED_STRING), &legacy_data)?;
        Ok(())
    }

    pub(crate) fn set_window_class(&mut self, window: X11Window, class: &X11WindowClass) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        let data = X11PropertyData::from_bytes(class.bytes.clone())?;
        self.change_property(window, self.predefined(PREDEFINED_WM_CLASS), self.predefined(PREDEFINED_STRING), &data)
    }

    fn edit_window_words(
        &mut self, window: X11Window, property: X11Atom, property_type: X11Atom,
        (minimum_words, maximum_words): (usize, usize), edit: impl FnOnce(&mut Vec<u32>),
    ) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        let mut words = self.read_peer_words(self.peer_window(window.id)?, property, property_type)?;
        if words.len() > maximum_words { return Err(err_limit("window-manager hint words")); }
        if words.is_empty() { words.resize(minimum_words, 0); }
        else if words.len() < minimum_words { return Err(err_invalid("window-manager property word count")); }
        edit(&mut words);
        if words.len() > maximum_words { return Err(err_limit("window-manager hint words")); }
        let data = X11PropertyData::from_words(words)?;
        self.change_property(window, property, property_type, &data)
    }

    fn edit_window_hint(&mut self, window: X11Window, hint: X11HintRequest) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        let target = self.hint_target(hint)?;
        self.edit_window_words(window, target.property, target.property_type, (target.minimum_words, report::MAX_X11_REPORTED_HINT_WORDS), |w| hint.apply(w))
    }

    pub(crate) fn configure_normal_size_hints(&mut self, window: X11Window, hints: X11NormalSizeHints) -> Result<X11Request, X11Error> {
        self.edit_window_hint(window, X11HintRequest::NormalSize(hints))
    }
    pub(crate) fn configure_client_decoration(&mut self, window: X11Window, policy: X11ClientDecoration) -> Result<X11Request, X11Error> {
        self.edit_window_hint(window, X11HintRequest::Decoration(policy))
    }
    pub(crate) fn configure_close_button(&mut self, window: X11Window, policy: X11CloseButtonPolicy) -> Result<X11Request, X11Error> {
        self.edit_window_hint(window, X11HintRequest::CloseButton(policy))
    }

    pub fn request_window_control(&mut self, window: X11Window, action: X11WindowControl) -> Result<bool, X11Error> {
        let plan = self.plan_window_control(window, action)?;
        if !self.window_control_supported(&plan)? { return Ok(false); }
        if plan.support_only { return Ok(true); }
        if let Some(time) = plan.release_time {
            for opcode in [OPCODE_UNGRAB_POINTER, OPCODE_UNGRAB_KEYBOARD] { self.resource_request(opcode, time.value())?; }
        }
        self.send_window_control(window, &plan)?;
        Ok(true)
    }

    fn plan_window_control(&mut self, window: X11Window, action: X11WindowControl) -> Result<WindowControlPlan, X11Error> {
        self.check_window(window)?;
        let root = match action {
            X11WindowControl::WindowMenu { root, .. }
            | X11WindowControl::WindowMenuSupport { root }
            | X11WindowControl::WindowMenuForDevice { root, .. } => {
                self.check_peer(root)?;
                if self.query_window_geometry(self.peer_window(window.id)?)?.root != root {
                    return Err(err_invalid("window menu root differs from window screen"));
                }
                root
            }
            _ => self.root_peer(),
        };
        let src = EWMH_APPLICATION_SOURCE;
        let (message_type, required, payload) = match action {
            X11WindowControl::WindowMenu { root_x, root_y, .. }
            | X11WindowControl::WindowMenuForDevice { root_x, root_y, .. } => {
                let atom = self.resolve_atom(NAME_GTK_SHOW_WINDOW_MENU)?;
                let device = match action {
                    X11WindowControl::WindowMenuForDevice { device: Some(id), .. } => self.window_menu_input_id(id)?,
                    _ => WINDOW_MENU_CORE_DEVICE_ID,
                };
                (atom, vec![atom], [device, root_x as u32, root_y as u32, 0, 0])
            }
            X11WindowControl::WindowMenuSupport { .. } => {
                let atom = self.resolve_atom(NAME_GTK_SHOW_WINDOW_MENU)?;
                (atom, vec![atom], [0; 5])
            }
            X11WindowControl::Activate { time } => {
                let atom = self.resolve_atom(b"_NET_ACTIVE_WINDOW")?;
                (atom, vec![atom], [src, time.value(), 0, 0, 0])
            }
            X11WindowControl::Desktop { desktop } => {
                let atom = self.resolve_atom(b"_NET_WM_DESKTOP")?;
                (atom, vec![atom], [desktop, src, 0, 0, 0])
            }
            X11WindowControl::FullscreenMonitors { edges: [t, b, l, r] } => {
                let atom = self.resolve_atom(b"_NET_WM_FULLSCREEN_MONITORS")?;
                (atom, vec![atom], [t, b, l, r, src])
            }
            X11WindowControl::State { state, enabled } => {
                let prop = self.resolve_atom(NAME_NET_WM_STATE)?;
                let atom = self.resolve_atom(state.atom_name())?;
                (prop, vec![prop, atom], [if enabled { EWMH_STATE_ADD } else { EWMH_STATE_REMOVE }, atom.id, 0, src, 0])
            }
            X11WindowControl::Resize { root_x, root_y, direction, button, .. } => {
                let atom = self.resolve_atom(NAME_NET_WM_MOVERESIZE)?;
                let dir = if button == X11_KEYBOARD_DRAG_BUTTON { EWMH_RESIZE_KEYBOARD } else { direction as u32 };
                (atom, vec![atom], [root_x as u32, root_y as u32, dir, button.into(), src])
            }
            X11WindowControl::Close { time } => {
                let atom = self.resolve_atom(NAME_NET_CLOSE_WINDOW)?;
                (atom, vec![atom], [time.value(), src, 0, 0, 0])
            }
            X11WindowControl::Minimize => (self.resolve_atom(NAME_WM_CHANGE_STATE)?, Vec::new(), [ICCCM_ICONIC_STATE, 0, 0, 0, 0]),
            X11WindowControl::Maximize | X11WindowControl::Restore => {
                let (atom, v, h) = (self.resolve_atom(NAME_NET_WM_STATE)?, self.resolve_atom(NAME_NET_MAXIMIZED_VERT)?, self.resolve_atom(NAME_NET_MAXIMIZED_HORZ)?);
                let op = if action == X11WindowControl::Maximize { EWMH_STATE_ADD } else { EWMH_STATE_REMOVE };
                (atom, vec![atom, v, h], [op, v.id, h.id, src, 0])
            }
            X11WindowControl::Move { root_x, root_y, button, .. } => {
                let atom = self.resolve_atom(NAME_NET_WM_MOVERESIZE)?;
                let dir = if button == X11_KEYBOARD_DRAG_BUTTON { EWMH_MOVE_KEYBOARD } else { EWMH_MOVE_POINTER };
                (atom, vec![atom], [root_x as u32, root_y as u32, dir, button.into(), src])
            }
            X11WindowControl::CancelMove => {
                let atom = self.resolve_atom(NAME_NET_WM_MOVERESIZE)?;
                (atom, vec![atom], [0, 0, EWMH_MOVE_CANCEL, 0, src])
            }
        };
        let release_time = match action {
            X11WindowControl::Move { time, .. } | X11WindowControl::Resize { time, .. } => Some(time),
            X11WindowControl::WindowMenu { .. } => Some(X11FocusTime::current_time()),
            _ => None,
        };
        Ok(WindowControlPlan {
            root, message_type, required, payload, release_time,
            support_only: matches!(action, X11WindowControl::WindowMenuSupport { .. }),
        })
    }

    fn window_control_supported(&mut self, plan: &WindowControlPlan) -> Result<bool, X11Error> {
        if plan.required.is_empty() { return Ok(true); }
        let supported = self.resolve_atom(NAME_NET_SUPPORTED)?;
        let words = self.read_peer_words(plan.root, supported, self.predefined(PREDEFINED_ATOM))?;
        Ok(plan.required.iter().all(|a| words.contains(&a.id)))
    }

    fn send_window_control(&mut self, window: X11Window, plan: &WindowControlPlan) -> Result<X11Request, X11Error> {
        self.send_event_packet(0, plan.root.id, ROOT_WM_EVENT_MASK, |b| {
            b.extend([EVENT_CLIENT_MESSAGE, PROPERTY_FORMAT_WORDS, 0, 0]);
            put_u32s(b, &[window.id, plan.message_type.id]);
            put_u32s(b, &plan.payload);
        })
    }

    pub(crate) fn send_delete_window(&mut self, window: X11Window) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        let protocols = self.resolve_atom(NAME_WM_PROTOCOLS)?;
        let delete_window = self.resolve_atom(NAME_WM_DELETE_WINDOW)?;
        self.send_event_packet(0, window.id, 0, |b| {
            b.extend([EVENT_CLIENT_MESSAGE, PROPERTY_FORMAT_WORDS, 0, 0]);
            put_u32s(b, &[window.id, protocols.id, delete_window.id]);
        })
    }

    pub fn register_delete_window(&mut self, window: X11Window) -> Result<X11Request, X11Error> {
        let delete_window = self.resolve_atom(NAME_WM_DELETE_WINDOW)?;
        self.edit_wm_protocols(window, |words| {
            if !words.contains(&delete_window.id) { words.push(delete_window.id); }
        })
    }

    pub(crate) fn configure_accept_focus(&mut self, window: X11Window, accept_focus: bool) -> Result<X11Request, X11Error> {
        self.edit_window_hint(window, X11HintRequest::AcceptFocus(accept_focus))
    }

    pub(crate) fn configure_wm_input_model(&mut self, window: X11Window, model: X11WmInputModel) -> Result<(), X11Error> {
        let take_focus = self.resolve_atom(NAME_WM_TAKE_FOCUS)?;
        let words = self.plan_wm_protocols(window, |words| {
            if !model.takes_focus() { words.retain(|w| *w != take_focus.id); }
            else if !words.contains(&take_focus.id) { words.push(take_focus.id); }
        })?;
        self.configure_accept_focus(window, model.input_hint())?;
        self.write_wm_protocols(window, words)?;
        Ok(())
    }

    fn edit_wm_protocols(&mut self, window: X11Window, edit: impl FnOnce(&mut Vec<u32>)) -> Result<X11Request, X11Error> {
        let words = self.plan_wm_protocols(window, edit)?;
        self.write_wm_protocols(window, words)
    }

    fn plan_wm_protocols(&mut self, window: X11Window, edit: impl FnOnce(&mut Vec<u32>)) -> Result<Vec<u32>, X11Error> {
        self.check_window(window)?;
        let protocols = self.resolve_atom(NAME_WM_PROTOCOLS)?;
        let mut words = self.read_peer_words(self.peer_window(window.id)?, protocols, self.predefined(PREDEFINED_ATOM))?;
        if words.contains(&0) { return Err(err_invalid("zero WM_PROTOCOLS atom")); }
        if words.len() > MAX_X11_WM_PROTOCOL_ATOMS { return Err(err_limit("WM_PROTOCOLS atoms")); }
        edit(&mut words);
        if words.len() > MAX_X11_WM_PROTOCOL_ATOMS { return Err(err_limit("WM_PROTOCOLS atoms")); }
        if self.protocol_epochs.len() >= MAX_X11_PROTOCOL_EPOCHS {
            return Err(err_limit("unqualified WM_PROTOCOLS writes"));
        }
        Ok(words)
    }

    fn write_wm_protocols(&mut self, window: X11Window, words: Vec<u32>) -> Result<X11Request, X11Error> {
        let (protocols, delete_window, take_focus) = (
            self.resolve_atom(NAME_WM_PROTOCOLS)?,
            self.resolve_atom(NAME_WM_DELETE_WINDOW)?,
            self.resolve_atom(NAME_WM_TAKE_FOCUS)?,
        );
        let data = X11PropertyData::from_words(words.clone())?;
        let req = self.change_property(window, protocols, self.predefined(PREDEFINED_ATOM), &data)?;
        if let Some(epoch) = self.protocol_epochs.back_mut() {
            epoch.kind = X11ProtocolWriteKind::Protocols;
            epoch.protocols = Some(words.clone());
        }
        let listed = |a: X11Atom| words.contains(&a.id).then_some(a);
        self.wm_protocols.insert(window.id, WmProtocolState {
            protocols, delete_window: listed(delete_window), take_focus: listed(take_focus),
        });
        Ok(req)
    }

    fn read_peer_words(&mut self, window: X11PeerWindow, property: X11Atom, expected_type: X11Atom) -> Result<Vec<u32>, X11Error> {
        let reply = self.get_property(window, property, None, 0, (MAX_X11_PROPERTY_BYTES / WORD_BYTES) as u32, false)?;
        if reply.bytes_after != 0 { return Err(err_limit("window-manager property words")); }
        if reply.property_type.is_none() { return Ok(Vec::new()); }
        if reply.property_type != Some(expected_type) || reply.format != PROPERTY_FORMAT_WORDS {
            return Err(err_invalid("window-manager property type/format"));
        }
        let data = reply.data.ok_or_else(|| err_invalid("window-manager property data"))?;
        Ok(data.bytes.chunks_exact(WORD_BYTES).map(|b| u32::from_le_bytes(b.try_into().expect("property word"))).collect())
    }

    fn check_atom(&self, atom: X11Atom) -> Result<(), X11Error> {
        if atom.owner != self.owner || atom.id == 0 { return Err(err_invalid_atom()); }
        Ok(())
    }

    fn predefined(&self, id: u32) -> X11Atom { X11Atom { owner: self.owner, id } }

    fn resolve_atom(&mut self, bytes: &[u8]) -> Result<X11Atom, X11Error> {
        self.intern_atom(&X11AtomName::new(bytes.to_vec())?, false)?.ok_or_else(|| err_invalid("missing created atom"))
    }

    fn check_peer_property_deletion(&self, window: X11PeerWindow, property: X11Atom) -> Result<(), X11Error> {
        if self.windows.contains(&window.id) && property.id == PREDEFINED_WM_CLASS && self.class_frozen.contains(&window.id) {
            return Err(err_unsupported("WM_CLASS after first mapping"));
        }
        Ok(())
    }

    fn invalidate_deleted_protocol(&mut self, window: X11PeerWindow, property: X11Atom) {
        if self.wm_protocols.get(&window.id).is_some_and(|s| s.protocols == property) {
            self.wm_protocols.remove(&window.id);
        }
    }

    fn defer_event(&mut self, event: X11Event) {
        let serial = self.last_event_serial.take().filter(|s| event.sequence == Some(s.sequence as u16));
        self.queued.push_back(DeferredMessage::Event(DeferredEvent { event, serial }));
    }

    fn input_event_serial(&mut self, low: u16) -> Option<X11EventSerial> {
        let sequence = self.server_sequence_floor.checked_add(u64::from(low.wrapping_sub(self.server_sequence_floor as u16)))?;
        if sequence > self.sequence || sequence.checked_add(WIRE_SEQUENCE_MODULUS).is_some_and(|n| n <= self.sequence) {
            return None;
        }
        self.server_sequence_floor = sequence;
        Some(X11EventSerial { owner: self.owner, sequence })
    }

    fn classify_window_protocol(&self, event: &mut X11Event) -> Result<(), X11Error> {
        let X11EventKind::ClientMessage { window, message_type, format: PROPERTY_FORMAT_WORDS, data } = &event.kind else {
            return Ok(());
        };
        let Some(state) = self.wm_protocols.get(window)
            .filter(|s| self.windows.contains(window) && s.protocols.id == *message_type) else { return Ok(()); };
        let mut payload = Cursor::new(data);
        let (protocol, time_ms) = (payload.u32()?, payload.u32()?);
        let owned = X11Window { owner: self.owner, id: *window };
        if state.delete_window.is_some_and(|a| a.id == protocol) {
            event.kind = X11EventKind::CloseRequested { window: owned, time_ms };
        } else if state.take_focus.is_some_and(|a| a.id == protocol) {
            event.kind = X11EventKind::TakeFocusRequested { window: owned, time_ms };
        }
        Ok(())
    }

    fn allocate_resource(&mut self) -> Result<u32, X11Error> {
        self.check_open()?;
        let mask = self.setup.resource_id_mask;
        if self.next_resource >= 1u64 << mask.count_ones() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11: identity exhausted"));
        }
        let id = self.setup.resource_id_base | ((self.next_resource as u32) << mask.trailing_zeros());
        self.next_resource += 1;
        Ok(id)
    }

    fn check_window(&self, window: X11Window) -> Result<(), X11Error> {
        self.check_open()?;
        if window.owner != self.owner || !self.windows.contains(&window.id) { return Err(err_invalid_win()); }
        Ok(())
    }

    fn resource_request(&mut self, opcode: u8, id: u32) -> Result<X11Request, X11Error> {
        self.send_words(opcode, 0, &[id])
    }

    fn next_request(&self, bytes: &[u8]) -> Result<X11Request, X11Error> {
        if bytes.len() < WORD_BYTES || bytes.len() % WORD_BYTES != 0
            || bytes.len() / WORD_BYTES > usize::from(self.setup.maximum_request_words)
        {
            return Err(err_limit("core request bytes"));
        }
        let req = X11Request { sequence: self.sequence + 1, opcode: bytes[0] };
        if req.opcode == OPCODE_CHANGE_PROPERTY && self.property_write_aliases(req) {
            return Err(err_limit("property write would alias a retained protocol write"));
        }
        self.trap_request_budget(req.sequence)?;
        Ok(req)
    }

    fn property_write_aliases(&self, req: X11Request) -> bool {
        let low = req.sequence as u16;
        self.protocol_epochs.iter().any(|e| e.request.sequence as u16 == low)
            || self.queued.iter().any(|m| matches!(m, DeferredMessage::Error(e)
                if e.major_opcode == OPCODE_CHANGE_PROPERTY && e.sequence == low))
    }

    fn send(&mut self, bytes: &[u8]) -> Result<X11Request, X11Error> {
        let req = self.next_request(bytes)?;
        let stream = self.stream.as_mut().ok_or_else(err_closed)?;
        if let Err(error) = stream.write_all(bytes) { return self.close_with(error.into()); }
        self.sequence = req.sequence;
        Ok(req)
    }

    fn read_wire_message(&mut self) -> Result<X11ServerMessage, X11Error> {
        let result = self.read_packet(None);
        self.apply_message_result(result)
    }

    fn apply_message_result(&mut self, result: Result<X11ServerMessage, X11Error>) -> Result<X11ServerMessage, X11Error> {
        self.last_event_serial = None;
        let result = result.and_then(|mut message| {
            self.observe_error_traps(&message);
            if let X11ServerMessage::Event(event) = &mut message {
                let input_opcode = self.input_negotiation.as_ref().map(|n| n.version().opcode);
                let is_input = match &event.kind {
                    X11EventKind::Input(_) => true,
                    X11EventKind::Generic(g) => Some(g.extension_opcode()) == input_opcode,
                    _ => false,
                };
                if is_input {
                    self.last_event_serial = event.sequence.and_then(|low| self.input_event_serial(low));
                }
                self.observe_screen_change(event);
                self.classify_window_protocol(event)?;
                self.classify_composite_damage(event)?;
                self.classify_xkb_event(event)?;
                self.classify_selection_owner_change(event)?;
            }
            Ok(message)
        });
        match &result {
            Ok(X11ServerMessage::Event(event)) if !event.synthetic => match &event.kind {
                X11EventKind::Destroy { window, .. } => self.forget_window(*window),
                X11EventKind::Map { window, .. } if self.windows.contains(window) => { self.class_frozen.insert(*window); }
                _ => {}
            },
            Ok(X11ServerMessage::Error(error)) => match error.major_opcode {
                OPCODE_CHANGE_PROPERTY => if let Some(epoch) = self.protocol_epochs.iter_mut().rev().find(|e| e.request.sequence as u16 == error.sequence) {
                    epoch.rejection = Some(*error);
                },
                OPCODE_CREATE_COLORMAP => if let Some(key) = self.pending_colormaps.remove(&error.sequence) { self.visual_colormaps.remove(&key); },
                OPCODE_CREATE_GC => if let Some(id) = self.pending_graphics_contexts.remove(&error.sequence) { self.graphics_contexts.remove(&id); },
                OPCODE_CREATE_WINDOW => if let Some(id) = self.pending_creates.remove(&error.sequence) { self.forget_window(id); },
                _ => {}
            },
            Err(_) => self.stream = None,
            _ => {}
        }
        result
    }

    fn forget_window(&mut self, window: u32) {
        self.windows.remove(&window);
        self.image_formats.remove(&window);
        self.present_selections.retain(|s| s.window.id != window);
        self.pending_creates.retain(|_, id| *id != window);
        self.class_frozen.remove(&window);
        self.wm_protocols.remove(&window);
    }

    fn read_packet(&mut self, reply: Option<(X11Request, usize)>) -> Result<X11ServerMessage, X11Error> {
        loop {
            let desired = packet_length(&self.incoming, reply)?;
            if self.incoming.len() == desired {
                let (header, additional) = take_packet(&mut self.incoming);
                return decode_server_packet(header, additional);
            }
            let mut scratch = [0u8; READ_SCRATCH_BYTES];
            let wanted = (desired - self.incoming.len()).min(READ_SCRATCH_BYTES);
            let stream = self.stream.as_mut().ok_or_else(err_closed)?;
            match stream.read(&mut scratch[..wanted]) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "X11 packet ended early").into()),
                Ok(count) => self.incoming.extend_from_slice(&scratch[..count]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn read_poll_packet(&mut self, timeout: Duration) -> Result<Option<([u8; SERVER_PACKET_BYTES], Vec<u8>)>, X11Error> {
        let stream = self.stream.as_mut().ok_or_else(err_closed)?;
        let previous_timeout = stream.read_timeout()?;
        let immediate = timeout.is_zero();
        if immediate { stream.set_nonblocking(true)?; }
        let started = Instant::now();
        let incoming = &mut self.incoming;
        let result = (|| -> Result<_, X11Error> {
            let mut attempts = 0usize;
            loop {
                let desired = packet_length(incoming, None)?;
                if incoming.len() == desired { return Ok(Some(take_packet(incoming))); }
                if immediate {
                    if attempts == MAX_IMMEDIATE_READS { return Ok(None); }
                } else {
                    let Some(rem) = timeout.checked_sub(started.elapsed()).filter(|t| !t.is_zero()) else { return Ok(None); };
                    stream.set_read_timeout(Some(rem))?;
                }
                attempts += 1;
                let mut scratch = [0u8; READ_SCRATCH_BYTES];
                let wanted = (desired - incoming.len()).min(READ_SCRATCH_BYTES);
                match stream.read(&mut scratch[..wanted]) {
                    Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "X11 packet ended early").into()),
                    Ok(count) => incoming.extend_from_slice(&scratch[..count]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(None),
                    Err(e) => return Err(e.into()),
                }
            }
        })();
        let restore_mode = if immediate { stream.set_nonblocking(false) } else { Ok(()) };
        let restore_timeout = stream.set_read_timeout(previous_timeout);
        let packet = result?;
        restore_mode?;
        restore_timeout?;
        Ok(packet)
    }

    fn close_with<T>(&mut self, error: X11Error) -> Result<T, X11Error> { self.stream = None; Err(error) }
}

fn packet_length(incoming: &[u8], reply: Option<(X11Request, usize)>) -> Result<usize, X11Error> {
    if incoming.len() < SERVER_PACKET_BYTES { return Ok(SERVER_PACKET_BYTES); }
    let variable = incoming[0] == REPLY_TYPE || incoming[0] & EVENT_TYPE_MASK == EVENT_GENERIC;
    let additional = if variable {
        let words = u32::from_le_bytes(incoming[REPLY_LENGTH_OFFSET..REPLY_LENGTH_OFFSET + WORD_BYTES].try_into().expect("fixed payload length"));
        usize::try_from(words).ok().and_then(|w| w.checked_mul(WORD_BYTES))
            .ok_or_else(|| err_limit("server payload bytes"))?
    } else { 0 };
    let seq = u16::from_le_bytes([incoming[SERVER_SEQUENCE_OFFSET], incoming[SERVER_SEQUENCE_OFFSET + 1]]);
    let maximum = reply.filter(|(r, _)| incoming[0] == REPLY_TYPE && seq == r.sequence as u16)
        .map_or(MAX_X11_SERVER_PAYLOAD_BYTES, |(_, m)| m);
    if additional > maximum { return Err(err_limit("server payload bytes")); }
    Ok(SERVER_PACKET_BYTES + additional)
}

fn take_packet(incoming: &mut Vec<u8>) -> ([u8; SERVER_PACKET_BYTES], Vec<u8>) {
    let mut bytes = std::mem::take(incoming);
    let mut header = [0u8; SERVER_PACKET_BYTES];
    header.copy_from_slice(&bytes[..SERVER_PACKET_BYTES]);
    bytes.drain(..SERVER_PACKET_BYTES);
    (header, bytes)
}

fn decode_server_packet(bytes: [u8; SERVER_PACKET_BYTES], additional: Vec<u8>) -> Result<X11ServerMessage, X11Error> {
    let mut c = Cursor::new(&bytes);
    let (response, detail, sequence) = (c.u8()?, c.u8()?, c.u16()?);
    match response {
        0 => Ok(X11ServerMessage::Error(X11RequestError {
            code: detail, sequence, bad_value: c.u32()?, minor_opcode: c.u16()?, major_opcode: c.u8()?,
        })),
        1 => Ok(X11ServerMessage::Reply(X11Reply { sequence, header: bytes, additional })),
        _ => {
            let event_type = response & EVENT_TYPE_MASK;
            if event_type == EVENT_GENERIC {
                if detail < EXTENSION_MAJOR_OPCODE_MINIMUM || additional.len() > MAX_X11_SERVER_PAYLOAD_BYTES
                    || packet_length(&bytes, None)? != SERVER_PACKET_BYTES + additional.len()
                {
                    return Err(err_invalid("generic extension event framing"));
                }
                return Ok(X11ServerMessage::Event(X11Event {
                    sequence: Some(sequence), synthetic: response & !EVENT_TYPE_MASK != 0,
                    kind: X11EventKind::Generic(X11GenericEvent { header: bytes, additional }),
                }));
            }
            if event_type < EVENT_KEY_PRESS { return Err(err_invalid("event type")); }
            Ok(X11ServerMessage::Event(decode_event(bytes)?))
        }
    }
}

fn parse_setup(bytes: &[u8]) -> Result<X11Setup, X11Error> {
    if bytes.len() < SERVER_SETUP_FIXED_BYTES { return Err(err_invalid("short setup")); }
    let mut cursor = Cursor::new(bytes);
    let (release, base, mask) = (cursor.u32()?, cursor.u32()?, cursor.u32()?);
    let contiguous = mask >> mask.trailing_zeros().min(u32::BITS - 1);
    if mask.count_ones() < MIN_RESOURCE_MASK_BITS || base & mask != 0
        || (base | mask) & !RESOURCE_ALLOWED_BITS != 0 || contiguous & contiguous.wrapping_add(1) != 0
    {
        return Err(err_invalid("resource ID base/mask"));
    }
    cursor.skip(WORD_BYTES)?;
    let (vendor_bytes, maximum_request_words) = (usize::from(cursor.u16()?), cursor.u16()?);
    let (screen_count, format_count) = (usize::from(cursor.u8()?), usize::from(cursor.u8()?));
    let image_little_endian = !protocol_bool(cursor.u8()?)?;
    let bitmap_least_significant_first = !protocol_bool(cursor.u8()?)?;
    let (unit, bitmap_pad, minimum_keycode, maximum_keycode) = (cursor.u8()?, cursor.u8()?, cursor.u8()?, cursor.u8()?);
    cursor.skip(WORD_BYTES)?;
    if screen_count == 0 || format_count == 0 || usize::from(maximum_request_words) < CREATE_WINDOW_BYTES / WORD_BYTES {
        return Err(err_invalid("setup counts or request size"));
    }
    if !scanline_bits(unit) || !scanline_bits(bitmap_pad) || unit > bitmap_pad
        || minimum_keycode < 8 || maximum_keycode < minimum_keycode
    {
        return Err(err_invalid("setup bitmap or keycode range"));
    }
    let vendor = cursor.take(vendor_bytes)?.to_vec();
    cursor.skip(padding(vendor_bytes))?;
    let mut formats = Vec::with_capacity(format_count);
    for _ in 0..format_count {
        let mut f = Cursor::new(cursor.take(FORMAT_BYTES)?);
        let (depth, bits_per_pixel, scanline_pad) = (f.u8()?, f.u8()?, f.u8()?);
        if depth == 0 || depth > 32 || !matches!(bits_per_pixel, 1 | 4 | 8 | 16 | 24 | 32)
            || bits_per_pixel < depth || !scanline_bits(scanline_pad)
        {
            return Err(err_invalid("pixmap format"));
        }
        formats.push(X11PixmapFormat { depth, bits_per_pixel, scanline_pad });
    }
    let (mut screens, mut screen_metadata) = (Vec::with_capacity(screen_count), Vec::with_capacity(screen_count));
    for _ in 0..screen_count {
        let mut s = Cursor::new(cursor.take(SCREEN_BYTES)?);
        let (root, default_colormap, white_pixel, black_pixel) = (s.u32()?, s.u32()?, s.u32()?, s.u32()?);
        s.skip(WORD_BYTES)?;
        let (width, height, width_mm, height_mm) = (s.u16()?, s.u16()?, s.u16()?, s.u16()?);
        s.skip(4)?;
        let root_visual = s.u32()?;
        let backing_store = s.u8()?;
        protocol_bool(s.u8()?)?;
        let (root_depth, depth_count) = (s.u8()?, usize::from(s.u8()?));
        if root == 0 || default_colormap == 0 || root_visual == 0 || width == 0 || height == 0
            || backing_store > 2 || root_depth == 0 || root_depth > 32 || depth_count == 0
        {
            return Err(err_invalid("root screen"));
        }
        let (mut selected, mut visuals) = (None, Vec::new());
        for _ in 0..depth_count {
            let mut d = Cursor::new(cursor.take(DEPTH_BYTES)?);
            let depth = d.u8()?;
            d.skip(1)?;
            let count = usize::from(d.u16()?);
            if depth == 0 || depth > 32 { return Err(err_invalid("setup depth")); }
            for _ in 0..count {
                let mut v = Cursor::new(cursor.take(VISUAL_BYTES)?);
                let (id, class, bits_per_rgb, colormap_entries) = (v.u32()?, v.u8()?, v.u8()?, v.u16()?);
                let (red_mask, green_mask, blue_mask) = (v.u32()?, v.u32()?, v.u32()?);
                if id == 0 || class > 5 || bits_per_rgb == 0 || colormap_entries == 0 {
                    return Err(err_invalid("visual metadata"));
                }
                let described = X11Visual { id, class, depth, bits_per_rgb, colormap_entries, red_mask, green_mask, blue_mask };
                visuals.push(described);
                if id == root_visual {
                    if selected.is_some() || depth != root_depth { return Err(err_invalid("root visual/depth")); }
                    selected = Some(described);
                }
            }
        }
        let visual = selected.ok_or_else(|| err_invalid("missing root visual"))?;
        if !formats.iter().any(|f| f.depth == root_depth) { return Err(err_invalid("missing root pixmap format")); }
        screens.push(X11Screen { root, default_colormap, white_pixel, black_pixel, width, height, visual });
        screen_metadata.push(X11ScreenMetadata { width_mm, height_mm, visuals });
    }
    if cursor.remaining() != 0 { return Err(err_invalid("trailing setup bytes")); }
    Ok(X11Setup {
        release, resource_id_base: base, resource_id_mask: mask, maximum_request_words, vendor,
        image_little_endian, bitmap_least_significant_first, bitmap_scanline_unit: unit,
        bitmap_scanline_pad: bitmap_pad, minimum_keycode, maximum_keycode, formats, screens, screen_metadata,
    })
}

fn decode_event(bytes: [u8; SERVER_PACKET_BYTES]) -> Result<X11Event, X11Error> {
    let mut c = Cursor::new(&bytes);
    let (response, detail, sequence) = (c.u8()?, c.u8()?, c.u16()?);
    let event_type = response & EVENT_TYPE_MASK;
    let kind = match event_type {
        EVENT_KEY_PRESS | EVENT_KEY_RELEASE | EVENT_BUTTON_PRESS | EVENT_BUTTON_RELEASE | EVENT_MOTION => {
            let kind = match event_type {
                EVENT_KEY_PRESS => X11InputKind::KeyPress,
                EVENT_KEY_RELEASE => X11InputKind::KeyRelease,
                EVENT_BUTTON_PRESS => X11InputKind::ButtonPress,
                EVENT_BUTTON_RELEASE => X11InputKind::ButtonRelease,
                _ => X11InputKind::Motion,
            };
            X11EventKind::Input(X11InputEvent {
                kind, detail, time_ms: c.u32()?, root: c.u32()?, window: c.u32()?, child: c.u32()?,
                root_x: c.i16()?, root_y: c.i16()?, x: c.i16()?, y: c.i16()?,
                state: c.u16()?, same_screen: protocol_bool(c.u8()?)?,
            })
        }
        EVENT_ENTER_WINDOW | EVENT_LEAVE_WINDOW => {
            let (time_ms, root, window, child) = (c.u32()?, c.u32()?, c.u32()?, c.u32()?);
            let (root_x, root_y, x, y, state, mode, flags) = (c.i16()?, c.i16()?, c.i16()?, c.i16()?, c.u16()?, c.u8()?, c.u8()?);
            X11EventKind::Crossing(X11CrossingEvent {
                entered: event_type == EVENT_ENTER_WINDOW, detail, time_ms, root, window, child,
                root_x, root_y, x, y, state, mode,
                focus: flags & CROSSING_FOCUS_FLAG != 0, same_screen: flags & CROSSING_SAME_SCREEN_FLAG != 0,
            })
        }
        EVENT_FOCUS_IN | EVENT_FOCUS_OUT => X11EventKind::Focus {
            window: c.u32()?, focused: event_type == EVENT_FOCUS_IN, detail, mode: c.u8()?,
        },
        EVENT_EXPOSE => X11EventKind::Expose {
            window: c.u32()?, x: c.u16()?, y: c.u16()?, width: c.u16()?, height: c.u16()?, remaining: c.u16()?,
        },
        EVENT_DESTROY => X11EventKind::Destroy { event_window: c.u32()?, window: c.u32()? },
        EVENT_MAP => X11EventKind::Map { event_window: c.u32()?, window: c.u32()?, override_redirect: protocol_bool(c.u8()?)? },
        EVENT_UNMAP => X11EventKind::Unmap { event_window: c.u32()?, window: c.u32()?, from_configure: protocol_bool(c.u8()?)? },
        EVENT_REPARENT => X11EventKind::Reparent {
            event_window: c.u32()?, window: c.u32()?, parent: c.u32()?,
            x: c.i16()?, y: c.i16()?, override_redirect: protocol_bool(c.u8()?)?,
        },
        EVENT_CONFIGURE => X11EventKind::Configure {
            event_window: c.u32()?, window: c.u32()?, above_sibling: c.u32()?,
            geometry: X11WindowGeometry { x: c.i16()?, y: c.i16()?, width: c.u16()?, height: c.u16()? },
            border_width: c.u16()?, override_redirect: protocol_bool(c.u8()?)?,
        },
        EVENT_PROPERTY_NOTIFY => {
            let (window, atom, time_ms) = (c.u32()?, c.u32()?, c.u32()?);
            let state = match c.u8()? {
                0 => X11PropertyState::NewValue,
                1 => X11PropertyState::Deleted,
                _ => return Err(err_invalid("property notification state")),
            };
            X11EventKind::PropertyChanged { window, atom, time_ms, state }
        }
        EVENT_SELECTION_CLEAR => X11EventKind::SelectionCleared { time_ms: c.u32()?, owner_window: c.u32()?, selection: c.u32()? },
        EVENT_SELECTION_REQUEST => {
            let (time_ms, owner_window, requestor_window, selection, target, prop) = (c.u32()?, c.u32()?, c.u32()?, c.u32()?, c.u32()?, c.u32()?);
            X11EventKind::SelectionRequested(X11SelectionRequestEvent {
                time_ms, owner_window, requestor_window, selection, target, property: (prop != 0).then_some(prop),
            })
        }
        EVENT_SELECTION_NOTIFY => {
            let (time_ms, requestor_window, selection, target, prop) = (c.u32()?, c.u32()?, c.u32()?, c.u32()?, c.u32()?);
            X11EventKind::SelectionNotified(X11SelectionNotifyEvent {
                time_ms, requestor_window, selection, target, property: (prop != 0).then_some(prop),
            })
        }
        EVENT_MAPPING_NOTIFY => {
            let kind = match c.u8()? {
                MAPPING_REQUEST_MODIFIER => X11MappingKind::Modifier,
                MAPPING_REQUEST_KEYBOARD => X11MappingKind::Keyboard,
                MAPPING_REQUEST_POINTER => X11MappingKind::Pointer,
                raw => X11MappingKind::Unknown(raw),
            };
            X11EventKind::MappingChanged(X11MappingChange { kind, first_keycode: c.u8()?, count: c.u8()? })
        }
        EVENT_CLIENT_MESSAGE => {
            if !matches!(detail, 8 | 16 | 32) { return Err(err_invalid("client message format")); }
            let (window, message_type) = (c.u32()?, c.u32()?);
            let mut data = [0u8; CLIENT_MESSAGE_BYTES];
            data.copy_from_slice(c.take(CLIENT_MESSAGE_BYTES)?);
            X11EventKind::ClientMessage { window, message_type, format: detail, data }
        }
        _ => X11EventKind::Opaque { event_type, bytes },
    };
    Ok(X11Event {
        sequence: (event_type != EVENT_KEYMAP).then_some(sequence),
        synthetic: response & SYNTHETIC_EVENT_BIT != 0, kind,
    })
}

fn protocol_bool(value: u8) -> Result<bool, X11Error> {
    match value { 0 => Ok(false), 1 => Ok(true), _ => Err(err_invalid("protocol boolean")) }
}
fn scanline_bits(value: u8) -> bool { matches!(value, 8 | 16 | 32) }
fn padding(length: usize) -> usize { (WORD_BYTES - length % WORD_BYTES) % WORD_BYTES }
fn pad(bytes: &mut Vec<u8>) { bytes.resize(bytes.len() + padding(bytes.len()), 0); }
fn put_u16(bytes: &mut Vec<u8>, value: u16) { bytes.extend(value.to_le_bytes()); }
fn put_u16s(bytes: &mut Vec<u8>, values: &[u16]) { for &v in values { put_u16(bytes, v); } }
fn put_u32(bytes: &mut Vec<u8>, value: u32) { bytes.extend(value.to_le_bytes()); }
fn put_u32s(bytes: &mut Vec<u8>, values: &[u32]) { for &v in values { put_u32(bytes, v); } }
fn request(opcode: u8, detail: u8, total_bytes: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(total_bytes);
    bytes.extend([opcode, detail]);
    put_u16(&mut bytes, (total_bytes / WORD_BYTES) as u16);
    bytes
}

struct Cursor<'a> { bytes: &'a [u8], position: usize }
impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self { Self { bytes, position: 0 } }
    fn remaining(&self) -> usize { self.bytes.len() - self.position }
    fn take(&mut self, count: usize) -> Result<&'a [u8], X11Error> {
        let end = self.position.checked_add(count).ok_or_else(|| err_invalid("field length overflow"))?;
        let bytes = self.bytes.get(self.position..end).ok_or_else(|| err_invalid("truncated field"))?;
        self.position = end;
        Ok(bytes)
    }
    fn skip(&mut self, count: usize) -> Result<(), X11Error> { self.take(count).map(|_| ()) }
    fn u8(&mut self) -> Result<u8, X11Error> { Ok(self.take(1)?[0]) }
    fn u16(&mut self) -> Result<u16, X11Error> { let b = self.take(2)?; Ok(u16::from_le_bytes([b[0], b[1]])) }
    fn i16(&mut self) -> Result<i16, X11Error> { Ok(self.u16()? as i16) }
    fn u32(&mut self) -> Result<u32, X11Error> { let b = self.take(4)?; Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]])) }
    fn u64(&mut self) -> Result<u64, X11Error> { Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("checked eight-byte field"))) }
}

const CORE_UNMAP_WINDOW_OPCODE: u8 = 10;
const CORE_REPARENT_WINDOW_OPCODE: u8 = 7;
const CORE_GET_GEOMETRY_OPCODE: u8 = 14;
const CORE_QUERY_TREE_OPCODE: u8 = 15;
const CORE_QUERY_POINTER_OPCODE: u8 = 38;
const CORE_GET_MOTION_EVENTS_OPCODE: u8 = 39;
const CORE_TIME_COORD_BYTES: usize = 8;
const CORE_TRANSLATE_COORDINATES_OPCODE: u8 = 40;
const CORE_BELL_OPCODE: u8 = 104;
const CORE_STACK_MASK: u16 = 1 << 6;
const CORE_SIBLING_MASK: u16 = 1 << 5;
const CORE_OVERRIDE_REDIRECT_MASK: u32 = 1 << 9;
const CORE_BACKGROUND_PIXMAP_MASK: u32 = 1 << 0;
const CORE_BACKGROUND_PIXEL_MASK: u32 = 1 << 1;
const CORE_BACKGROUND_PIXMAP_NONE: u32 = 0;
const CORE_BACKGROUND_PARENT_RELATIVE: u32 = 1;
const CORE_INPUT_ONLY_CLASS: u16 = 2;
const CORE_REPLY_DATA_OFFSET: usize = 8;
const CORE_REPARENT_BYTES: usize = 16;
const CORE_CONFIGURE_FIXED_BYTES: usize = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11StackMode { Above, Below, TopIf, BottomIf, Opposite }
impl X11StackMode {
    fn wire(self) -> u32 {
        match self { Self::Above => 0, Self::Below => 1, Self::TopIf => 2, Self::BottomIf => 3, Self::Opposite => 4 }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11WindowMapState { Unmapped, Unviewable, Viewable }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11GeometryObservation {
    pub window: X11PeerWindow, pub request: X11Request, pub root: X11PeerWindow,
    pub depth: u8, pub geometry: X11WindowGeometry, pub border_width: u16,
}

#[derive(Clone, Debug)]
pub struct X11TreeObservation {
    pub window: X11PeerWindow, pub request: X11Request, pub root: X11PeerWindow,
    pub parent: Option<X11PeerWindow>, pub children: Vec<X11PeerWindow>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11PointerObservation {
    pub window: X11PeerWindow, pub request: X11Request, pub root: X11PeerWindow,
    pub child: Option<X11PeerWindow>, pub same_screen: bool,
    pub root_x: i16, pub root_y: i16, pub x: i16, pub y: i16, pub modifiers: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11CoordinateObservation {
    pub source: X11PeerWindow, pub destination: X11PeerWindow, pub request: X11Request,
    pub child: Option<X11PeerWindow>, pub same_screen: bool, pub x: i16, pub y: i16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11WindowAttributes {
    pub window: X11PeerWindow, pub request: X11Request, pub visual_id: u32, pub input_only: bool,
    pub bit_gravity: u8, pub window_gravity: u8, pub backing_store: u8, pub backing_planes: u32,
    pub backing_pixel: u32, pub save_under: bool, pub map_is_installed: bool, pub map_state: X11WindowMapState,
    pub override_redirect: bool, pub colormap: u32, pub all_event_masks: u32, pub your_event_mask: u32,
    pub do_not_propagate_mask: u16,
}

#[derive(Clone, Debug)]
pub enum X11WindowBackground { None, Solid(crate::color::GdkRgba), ParentRelative }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11SimulatedInputKind { KeyPress, KeyRelease, ButtonPress, ButtonRelease }
impl X11SimulatedInputKind {
    fn event_type(self) -> u8 {
        match self {
            Self::KeyPress => EVENT_KEY_PRESS, Self::KeyRelease => EVENT_KEY_RELEASE,
            Self::ButtonPress => EVENT_BUTTON_PRESS, Self::ButtonRelease => EVENT_BUTTON_RELEASE,
        }
    }
    fn event_mask(self) -> u32 { 1 << (self.event_type() - EVENT_KEY_PRESS) }
}

#[derive(Clone, Copy, Debug)]
pub struct X11SimulatedInput {
    pub kind: X11SimulatedInputKind, pub detail: u8, pub modifiers: u16, pub x: i16, pub y: i16, pub warp: bool,
}

#[derive(Clone, Debug)]
pub enum X11CoreWindowOperation {
    SyncRendering,
    SimulateInputPair(X11SimulatedInput),
    SimulateInput(X11SimulatedInput),
    Unmap,
    Move { x: i16, y: i16 },
    Resize { width: u16, height: u16 },
    Stack { sibling: Option<X11PeerWindow>, mode: X11StackMode },
    Reparent { parent: X11PeerWindow, x: i16, y: i16 },
    Geometry, Screen, Visual, GlxVisualConfig, Tree, Attributes, Pointer,
    MotionHistory { start: u32, stop: u32 },
    Translate { destination: Option<X11PeerWindow>, x: i16, y: i16 },
    SetOverrideRedirect(bool),
    SetEvents(X11EventMask),
    SetBackground(X11WindowBackground),
    Bell(i8),
}

#[derive(Debug)]
pub enum X11CoreWindowResult {
    Done,
    Screen(X11Screen),
    Visual(X11Visual),
    GlxVisualConfig(X11GlxVisualConfig),
    Sent(X11Request),
    Geometry(X11GeometryObservation),
    Tree(X11TreeObservation),
    Attributes(X11WindowAttributes),
    Pointer(X11PointerObservation),
    MotionHistory(X11MotionHistoryObservation),
    Coordinates(X11CoordinateObservation),
}

impl X11Connection {
    fn simulate_window_input(&mut self, window: X11Window, input: X11SimulatedInput) -> Result<(), X11Error> {
        let peer = self.peer_window(window.id)?;
        let root = self.query_window_geometry(peer)?.root;
        let coords = self.translate_window_coordinates(peer, root, input.x, input.y)?;
        let mut sent = Vec::new();
        if input.warp { sent.push(self.warp_pointer(window.id, input.x, input.y)?); }
        sent.push(self.send_event_packet(1, window.id, input.kind.event_mask(), |b| {
            b.extend([input.kind.event_type(), input.detail, 0, 0]);
            put_u32s(b, &[0, root.id, window.id, coords.child.unwrap_or(peer).id]);
            put_u16s(b, &[coords.x as u16, coords.y as u16, input.x as u16, input.y as u16, input.modifiers]);
            b.extend([u8::from(coords.same_screen), 0]);
        })?);
        self.confirm(&sent)
    }

    fn warp_pointer(&mut self, destination: u32, x: i16, y: i16) -> Result<X11Request, X11Error> {
        let mut bytes = request(DESKTOP_WARP_POINTER_OPCODE, 0, DESKTOP_WARP_POINTER_BYTES);
        put_u32s(&mut bytes, &[0, destination]);
        put_u16s(&mut bytes, &[0, 0, 0, 0, x as u16, y as u16]);
        self.send(&bytes)
    }

    fn synchronize_rendering(&mut self) -> Result<(), X11Error> {
        let screen = self.screen();
        let pixel = X11WindowGeometry { x: 0, y: 0, width: 1, height: 1 };
        let req = self.send(&pixel::readback_request(self.root_peer(), pixel))?;
        let reply = self.await_reply_with_limit(req, None, WORD_BYTES)?;
        let mut fields = Cursor::new(&reply.header);
        fields.skip(8)?;
        if reply.header[1] != screen.visual.depth || fields.u32()? != screen.visual.id || reply.additional.len() != WORD_BYTES {
            return Err(err_invalid("render synchronization image reply"));
        }
        Ok(())
    }

    fn set_window_background(&mut self, window: X11Window, background: X11WindowBackground) -> Result<(), X11Error> {
        let mut pixel = None;
        if let X11WindowBackground::Solid(c) = background {
            if [c.red, c.green, c.blue, c.alpha].into_iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) {
                return Err(err_invalid("background color channels"));
            }
            if c.alpha == 1.0 {
                let (_, _, visual) = self.drawable_visual(self.peer_window(window.id)?)?;
                pixel = pixel::background_pixel(visual, c).ok();
            }
        }
        let mut pixmap = CORE_BACKGROUND_PIXMAP_NONE;
        if matches!(background, X11WindowBackground::ParentRelative) {
            let peer = self.peer_window(window.id)?;
            let depth = self.query_window_geometry(peer)?.depth;
            if let Some(parent) = self.query_window_tree(peer)?.parent {
                if self.query_window_geometry(parent)?.depth == depth { pixmap = CORE_BACKGROUND_PARENT_RELATIVE; }
            }
        }
        let mask = if pixel.is_some() { CORE_BACKGROUND_PIXEL_MASK } else { CORE_BACKGROUND_PIXMAP_MASK };
        let write = self.send_words(OPCODE_CHANGE_WINDOW_ATTRIBUTES, 0, &[window.id, mask, pixel.unwrap_or(pixmap)])?;
        self.confirm(&[write])
    }

    pub fn window_core_operation(&mut self, window: X11Window, operation: X11CoreWindowOperation) -> Result<X11CoreWindowResult, X11Error> {
        use X11CoreWindowOperation as Op;
        use X11CoreWindowResult as R;
        self.check_window(window)?;
        let peer = self.peer_window(window.id)?;
        let done = |r: Result<(), X11Error>| r.map(|()| R::Done);
        match operation {
            Op::SyncRendering => done(self.synchronize_rendering()),
            Op::SimulateInputPair(input) => {
                let release = match input.kind {
                    X11SimulatedInputKind::KeyPress => X11SimulatedInputKind::KeyRelease,
                    X11SimulatedInputKind::ButtonPress => X11SimulatedInputKind::ButtonRelease,
                    _ => return Err(err_invalid("input pair requires a press")),
                };
                self.simulate_window_input(window, input)?;
                done(self.simulate_window_input(window, X11SimulatedInput { kind: release, ..input }))
            }
            Op::SimulateInput(input) => done(self.simulate_window_input(window, input)),
            Op::Move { x, y } => self.configure_core_fields(window, Some((x, y)), None).map(R::Sent),
            Op::Resize { width, height } => self.configure_core_fields(window, None, Some((width, height))).map(R::Sent),
            Op::Unmap => self.resource_request(CORE_UNMAP_WINDOW_OPCODE, window.id).map(R::Sent),
            Op::Stack { sibling, mode } => self.stack_window(window, sibling, mode).map(R::Sent),
            Op::Reparent { parent, x, y } => self.reparent_window(window, parent, x, y).map(R::Sent),
            Op::Screen => {
                let geom = self.query_window_geometry(peer)?;
                self.setup_root_screen(geom.root.id).map(|(_, s)| R::Screen(s))
                    .ok_or_else(|| err_unsupported("window screen root"))
            }
            Op::GlxVisualConfig => self.glx_visual_config(window).map(R::GlxVisualConfig),
            Op::Visual => self.drawable_visual(peer).map(|(_, _, v)| R::Visual(v)),
            Op::Geometry => self.query_window_geometry(peer).map(R::Geometry),
            Op::Tree => self.query_window_tree(peer).map(R::Tree),
            Op::Attributes => self.query_window_attributes(peer).map(R::Attributes),
            Op::Pointer => self.query_window_pointer(peer).map(R::Pointer),
            Op::MotionHistory { start, stop } => self.query_motion_history(peer, start, stop).map(R::MotionHistory),
            Op::Translate { destination, x, y } => {
                let dest = match destination { Some(d) => d, None => self.query_window_geometry(peer)?.root };
                self.translate_window_coordinates(peer, dest, x, y).map(R::Coordinates)
            }
            Op::SetEvents(events) => self.set_window_event_mask(window, events).map(R::Sent),
            Op::SetBackground(bg) => done(self.set_window_background(window, bg)),
            Op::SetOverrideRedirect(v) => self.send_words(OPCODE_CHANGE_WINDOW_ATTRIBUTES, 0, &[window.id, CORE_OVERRIDE_REDIRECT_MASK, u32::from(v)]).map(R::Sent),
            Op::Bell(percent) => {
                if !(-100..=100).contains(&percent) { return Err(err_invalid("bell percent")); }
                self.send(&request(CORE_BELL_OPCODE, percent as u8, WORD_BYTES)).map(R::Sent)
            }
        }
    }

    fn configure_core_fields(&mut self, window: X11Window, position: Option<(i16, i16)>, size: Option<(u16, u16)>) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        if size.is_some_and(|(w, h)| w == 0 || h == 0) { return Err(err_invalid("zero configured dimension")); }
        let len = CORE_CONFIGURE_FIXED_BYTES + (WORD_BYTES * 2) * (usize::from(position.is_some()) + usize::from(size.is_some()));
        let mut bytes = request(OPCODE_CONFIGURE_WINDOW, 0, len);
        put_u32(&mut bytes, window.id);
        put_u16s(&mut bytes, &[if position.is_some() { 0x0003 } else { 0 } | if size.is_some() { 0x000c } else { 0 }, 0]);
        if let Some((x, y)) = position { put_u32s(&mut bytes, &[u32::from(x as u16), u32::from(y as u16)]); }
        if let Some((w, h)) = size { put_u32s(&mut bytes, &[u32::from(w), u32::from(h)]); }
        self.send(&bytes)
    }

    pub fn stack_window(&mut self, window: X11Window, sibling: Option<X11PeerWindow>, mode: X11StackMode) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        if let Some(s) = sibling {
            self.check_peer(s)?;
            if s.id == window.id { return Err(err_invalid("same stack sibling")); }
        }
        let size = CORE_CONFIGURE_FIXED_BYTES + WORD_BYTES + usize::from(sibling.is_some()) * WORD_BYTES;
        let mut bytes = request(OPCODE_CONFIGURE_WINDOW, 0, size);
        put_u32(&mut bytes, window.id);
        put_u16s(&mut bytes, &[CORE_STACK_MASK | if sibling.is_some() { CORE_SIBLING_MASK } else { 0 }, 0]);
        if let Some(s) = sibling { put_u32(&mut bytes, s.id); }
        put_u32(&mut bytes, mode.wire());
        self.send(&bytes)
    }

    pub fn reparent_window(&mut self, window: X11Window, parent: X11PeerWindow, x: i16, y: i16) -> Result<X11Request, X11Error> {
        self.check_window(window)?;
        self.check_peer(parent)?;
        if window.id == parent.id { return Err(err_invalid("same reparent window")); }
        let mut bytes = request(CORE_REPARENT_WINDOW_OPCODE, 0, CORE_REPARENT_BYTES);
        put_u32s(&mut bytes, &[window.id, parent.id]);
        put_u16s(&mut bytes, &[x as u16, y as u16]);
        self.send(&bytes)
    }

    pub fn query_window_geometry(&mut self, window: X11PeerWindow) -> Result<X11GeometryObservation, X11Error> {
        self.check_peer(window)?;
        let req = self.resource_request(CORE_GET_GEOMETRY_OPCODE, window.id)?;
        let reply = self.await_core_reply(req)?;
        if !reply.additional.is_empty() { return self.close_with(err_invalid("geometry reply length")); }
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let root = self.peer_window(f.u32()?)?;
        let geometry = X11WindowGeometry { x: f.i16()?, y: f.i16()?, width: f.u16()?, height: f.u16()? };
        if geometry.width == 0 || geometry.height == 0 { return self.close_with(err_invalid("zero observed geometry")); }
        Ok(X11GeometryObservation { window, request: req, root, depth: reply.header[1], geometry, border_width: f.u16()? })
    }

    pub fn query_window_tree(&mut self, window: X11PeerWindow) -> Result<X11TreeObservation, X11Error> {
        self.check_peer(window)?;
        let req = self.resource_request(CORE_QUERY_TREE_OPCODE, window.id)?;
        let reply = self.await_core_reply(req)?;
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let (root, parent, count) = (self.peer_window(f.u32()?)?, f.u32()?, usize::from(f.u16()?));
        if reply.additional.len() != count * WORD_BYTES { return self.close_with(err_invalid("query tree reply length")); }
        let children = reply.additional.chunks_exact(WORD_BYTES)
            .map(|id| self.peer_window(u32::from_le_bytes(id.try_into().expect("word")))).collect::<Result<_, _>>()?;
        Ok(X11TreeObservation { window, request: req, root, parent: self.opt_peer(parent)?, children })
    }

    pub fn query_window_pointer(&mut self, window: X11PeerWindow) -> Result<X11PointerObservation, X11Error> {
        self.check_peer(window)?;
        let req = self.resource_request(CORE_QUERY_POINTER_OPCODE, window.id)?;
        let reply = self.await_core_reply(req)?;
        if !reply.additional.is_empty() || reply.header[1] > 1 { return self.close_with(err_invalid("query pointer reply")); }
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let (root, child) = (self.peer_window(f.u32()?)?, f.u32()?);
        Ok(X11PointerObservation {
            window, request: req, root, child: self.opt_peer(child)?, same_screen: reply.header[1] != 0,
            root_x: f.i16()?, root_y: f.i16()?, x: f.i16()?, y: f.i16()?, modifiers: f.u16()?,
        })
    }

    pub fn translate_window_coordinates(&mut self, source: X11PeerWindow, destination: X11PeerWindow, x: i16, y: i16) -> Result<X11CoordinateObservation, X11Error> {
        self.check_peer(source)?;
        self.check_peer(destination)?;
        let mut bytes = request(CORE_TRANSLATE_COORDINATES_OPCODE, 0, CORE_REPARENT_BYTES);
        put_u32s(&mut bytes, &[source.id, destination.id]);
        put_u16s(&mut bytes, &[x as u16, y as u16]);
        let req = self.send(&bytes)?;
        let reply = self.await_core_reply(req)?;
        if !reply.additional.is_empty() || reply.header[1] > 1 { return self.close_with(err_invalid("translate coordinates reply")); }
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let child = f.u32()?;
        Ok(X11CoordinateObservation {
            source, destination, request: req, child: self.opt_peer(child)?,
            same_screen: reply.header[1] != 0, x: f.i16()?, y: f.i16()?,
        })
    }

    pub fn query_window_attributes(&mut self, window: X11PeerWindow) -> Result<X11WindowAttributes, X11Error> {
        self.check_peer(window)?;
        let req = self.resource_request(OPCODE_GET_WINDOW_ATTRIBUTES, window.id)?;
        let reply = self.await_core_reply(req)?;
        if reply.additional.len() != WINDOW_ATTRIBUTES_ADDITIONAL_BYTES {
            return self.close_with(err_invalid("window attributes length"));
        }
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let (visual_id, class) = (f.u32()?, f.u16()?);
        if class != INPUT_OUTPUT_CLASS && class != CORE_INPUT_ONLY_CLASS { return self.close_with(err_invalid("window class")); }
        let (bit_gravity, window_gravity, backing_planes, backing_pixel) = (f.u8()?, f.u8()?, f.u32()?, f.u32()?);
        let (save_under, map_is_installed, map_state, override_redirect) = (f.u8()?, f.u8()?, f.u8()?, f.u8()?);
        if save_under > 1 || map_is_installed > 1 || override_redirect > 1 || reply.header[1] > 2 {
            return self.close_with(err_invalid("window attributes enum"));
        }
        let map_state = match map_state {
            0 => X11WindowMapState::Unmapped, 1 => X11WindowMapState::Unviewable, 2 => X11WindowMapState::Viewable,
            _ => return self.close_with(err_invalid("map state")),
        };
        let colormap = f.u32()?;
        let mut add = Cursor::new(&reply.additional);
        Ok(X11WindowAttributes {
            window, request: req, visual_id, input_only: class != INPUT_OUTPUT_CLASS,
            bit_gravity, window_gravity, backing_store: reply.header[1], backing_planes, backing_pixel,
            save_under: save_under != 0, map_is_installed: map_is_installed != 0, map_state,
            override_redirect: override_redirect != 0, colormap,
            all_event_masks: add.u32()?, your_event_mask: add.u32()?, do_not_propagate_mask: add.u16()?,
        })
    }
}

const DESKTOP_WARP_POINTER_OPCODE: u8 = 41;
const DESKTOP_WARP_POINTER_BYTES: usize = 24;
const DESKTOP_UNGRAB_POINTER_OPCODE: u8 = 27;
const DESKTOP_UNGRAB_KEYBOARD_OPCODE: u8 = 32;

#[derive(Clone, Debug)]
pub enum X11DesktopOperation {
    ClientMessage { destination: X11PeerWindow, window: X11PeerWindow, message_type: X11Atom, payload: [u32; 5] },
    SelectedClientMessage { destination: X11PeerWindow, window: X11PeerWindow, message_type: X11Atom, payload: [u32; 5], event_mask: X11EventMask },
    PeerWindow { id: u32 },
    Native(X11NativeDesktopOperation),
    PeerGeometry { window: X11PeerWindow },
    PeerTree { window: X11PeerWindow },
    PeerAttributes { window: X11PeerWindow },
    Setup, Flush,
    RootGeometry { screen: usize },
    RootPointer { screen: usize },
    PointerWindowSnapshot { screen: usize },
    PeerPointer { window: X11PeerWindow },
    RootTree { screen: usize },
    ReadProperty { window: Option<X11PeerWindow>, name: X11AtomName },
    SelectionOwner { name: X11AtomName },
    Extension { name: X11AtomName },
    Bell,
    Warp { screen: usize, x: i16, y: i16 },
    UngrabPointer { time: u32 },
    UngrabKeyboard { time: u32 },
}

#[derive(Debug)]
pub enum X11DesktopResult {
    PeerWindow(X11PeerWindow),
    Native(X11NativeDesktopResult),
    Flushed,
    Setup { setup: X11Setup, selected_screen: usize, roots: Vec<X11PeerWindow> },
    Geometry(X11GeometryObservation),
    Pointer(X11PointerObservation),
    PointerWindowSnapshot(Vec<X11PointerObservation>),
    Tree(X11TreeObservation),
    Attributes(X11WindowAttributes),
    Property(Option<X11PropertyReply>),
    SelectionOwner(Option<X11PeerWindow>),
    Extension { present: bool, opcode: u8, first_event: u8, first_error: u8 },
    Sent(X11Request),
}

impl X11Connection {
    fn send_selected_client_message(
        &mut self, destination: X11PeerWindow, window: X11PeerWindow,
        message_type: X11Atom, payload: [u32; 5], event_mask: X11EventMask,
    ) -> Result<X11DesktopResult, X11Error> {
        self.check_peer(destination)?;
        self.check_peer(window)?;
        self.check_atom(message_type)?;
        self.send_event_packet(0, destination.id, event_mask.bits(), |b| {
            b.extend([EVENT_CLIENT_MESSAGE, PROPERTY_FORMAT_WORDS, 0, 0]);
            put_u32s(b, &[window.id, message_type.id]);
            put_u32s(b, &payload);
        }).map(X11DesktopResult::Sent)
    }

    pub fn desktop_operation(&mut self, operation: X11DesktopOperation) -> Result<X11DesktopResult, X11Error> {
        use X11DesktopOperation as Op;
        use X11DesktopResult as R;
        match operation {
            Op::ClientMessage { destination, window, message_type, payload } =>
                self.send_selected_client_message(destination, window, message_type, payload, X11EventMask(0)),
            Op::SelectedClientMessage { destination, window, message_type, payload, event_mask } =>
                self.send_selected_client_message(destination, window, message_type, payload, event_mask),
            Op::PeerWindow { id } => self.peer_window(id).map(R::PeerWindow),
            Op::Native(op) => self.native_desktop_extra(op).map(R::Native),
            Op::PeerGeometry { window } => self.query_window_geometry(window).map(R::Geometry),
            Op::PeerTree { window } => self.query_window_tree(window).map(R::Tree),
            Op::PeerAttributes { window } => self.query_window_attributes(window).map(R::Attributes),
            Op::Flush => { self.check_open()?; Ok(R::Flushed) }
            Op::Setup => Ok(R::Setup {
                setup: self.setup.clone(), selected_screen: self.screen,
                roots: (0..self.setup.screens.len()).map(|s| self.desktop_root(s)).collect::<Result<_, _>>()?,
            }),
            Op::RootGeometry { screen } => { let r = self.desktop_root(screen)?; self.query_window_geometry(r).map(R::Geometry) }
            Op::RootPointer { screen } => { let r = self.desktop_root(screen)?; self.query_window_pointer(r).map(R::Pointer) }
            Op::PointerWindowSnapshot { screen } => self.pointer_window_snapshot(screen).map(R::PointerWindowSnapshot),
            Op::PeerPointer { window } => self.query_window_pointer(window).map(R::Pointer),
            Op::RootTree { screen } => { let r = self.desktop_root(screen)?; self.query_window_tree(r).map(R::Tree) }
            Op::ReadProperty { window, name } => {
                let win = match window { Some(w) => w, None => self.desktop_root(self.screen)? };
                self.check_peer(win)?;
                let Some(atom) = self.intern_atom(&name, true)? else { return Ok(R::Property(None)); };
                self.get_property(win, atom, None, 0, (MAX_X11_PROPERTY_BYTES / WORD_BYTES) as u32, false)
                    .map(|v| R::Property(Some(v)))
            }
            Op::SelectionOwner { name } => {
                let Some(atom) = self.intern_atom(&name, true)? else { return Ok(R::SelectionOwner(None)); };
                self.get_selection_owner(atom).map(|o| R::SelectionOwner(o.window))
            }
            Op::Extension { name } => {
                let found = self.query_extension(name.as_bytes())?;
                let (opcode, first_event, first_error) = found.unwrap_or_default();
                Ok(R::Extension { present: found.is_some(), opcode, first_event, first_error })
            }
            Op::Bell => self.send(&request(CORE_BELL_OPCODE, 0, WORD_BYTES)).map(R::Sent),
            Op::Warp { screen, x, y } => { let r = self.desktop_root(screen)?; self.warp_pointer(r.id, x, y).map(R::Sent) }
            Op::UngrabPointer { time } => self.resource_request(DESKTOP_UNGRAB_POINTER_OPCODE, time).map(R::Sent),
            Op::UngrabKeyboard { time } => self.resource_request(DESKTOP_UNGRAB_KEYBOARD_OPCODE, time).map(R::Sent),
        }
    }

    fn desktop_root(&self, screen: usize) -> Result<X11PeerWindow, X11Error> {
        self.peer_window(self.setup.screens.get(screen).ok_or_else(|| err_invalid("screen index"))?.root)
    }

    fn query_extension(&mut self, name: &[u8]) -> Result<Option<(u8, u8, u8)>, X11Error> {
        let token = self.send_named_request(OPCODE_QUERY_EXTENSION, 0, name)?;
        let reply = self.await_core_reply(token)?;
        let h = reply.header;
        if !reply.additional.is_empty() || h[EXTENSION_PRESENT_OFFSET] > 1 {
            return self.close_with(err_invalid("extension reply"));
        }
        if h[EXTENSION_PRESENT_OFFSET] == 0 { return Ok(None); }
        let opcode = h[EXTENSION_MAJOR_OPCODE_OFFSET];
        if opcode < EXTENSION_MAJOR_OPCODE_MINIMUM { return self.close_with(err_invalid("extension opcode")); }
        Ok(Some((opcode, h[EXTENSION_FIRST_EVENT_OFFSET], h[EXTENSION_FIRST_ERROR_OFFSET])))
    }
}

#[derive(Debug)]
pub enum X11WindowHintOperation {
    Replace { name: X11AtomName, property_type: X11AtomName, data: X11PropertyData },
    Delete { name: X11AtomName },
    EditWords { name: X11AtomName, property_type: X11AtomName, minimum_words: usize, edits: Vec<(usize, u32)>, flags: u32, clear_flags: u32 },
    EditAtoms { name: X11AtomName, atom: X11AtomName, enabled: bool },
}

impl X11Connection {
    pub(crate) fn window_hint_operation(&mut self, window: X11Window, operation: X11WindowHintOperation) -> Result<(), X11Error> {
        self.check_window(window)?;
        let write = match operation {
            X11WindowHintOperation::Replace { name, property_type, data } => {
                let (p, pt) = (self.resolve_atom(name.as_bytes())?, self.resolve_atom(property_type.as_bytes())?);
                self.change_property(window, p, pt, &data)?
            }
            X11WindowHintOperation::Delete { name } => {
                let Some(p) = self.intern_atom(&name, true)? else { return Ok(()); };
                self.delete_property(self.peer_window(window.id)?, p)?
            }
            X11WindowHintOperation::EditWords { name, property_type, minimum_words, edits, flags, clear_flags } => {
                if !(MOTIF_MINIMUM_WORDS..=X11_NORMAL_SIZE_HINT_WORDS).contains(&minimum_words)
                    || edits.iter().any(|(i, _)| *i == 0 || *i >= minimum_words)
                {
                    return Err(err_invalid("hint word edits"));
                }
                let (p, pt) = (self.resolve_atom(name.as_bytes())?, self.resolve_atom(property_type.as_bytes())?);
                self.edit_window_words(window, p, pt, (minimum_words, report::MAX_X11_REPORTED_HINT_WORDS), |words| {
                    words[0] = (words[0] & !clear_flags) | flags;
                    for (index, value) in edits { words[index] = value; }
                })?
            }
            X11WindowHintOperation::EditAtoms { name, atom, enabled } => {
                let (p, a) = (self.resolve_atom(name.as_bytes())?, self.resolve_atom(atom.as_bytes())?);
                self.edit_window_words(window, p, self.predefined(PREDEFINED_ATOM), (0, MAX_X11_PROPERTY_BYTES / WORD_BYTES), |words| {
                    if !enabled { words.retain(|w| *w != a.id); }
                    else if !words.contains(&a.id) { words.push(a.id); }
                })?
            }
        };
        self.confirm(&[write])
    }
}

const NATIVE_EXTENSION_VERSION_OPCODE: u8 = 0;
const NATIVE_QUERY_BEST_SIZE_OPCODE: u8 = 97;
const NATIVE_VERSION_REQUEST_BYTES: usize = WORD_BYTES * 3;
const NATIVE_CURSOR_SHAPE_CLASS: u8 = 0;
const NATIVE_CURSOR_QUERY_BYTES: usize = WORD_BYTES * 3;
const NATIVE_CURSOR_QUERY_EDGE: u16 = 128;
const SHAPE_RECTANGLES_OPCODE: u8 = 1;
const SHAPE_MASK_OPCODE: u8 = 2;
const SHAPE_EXTENTS_OPCODE: u8 = 5;
const SHAPE_GET_RECTANGLES_OPCODE: u8 = 8;
const SHAPE_RECTANGLES_FIXED_BYTES: usize = WORD_BYTES * 4;
const SHAPE_MASK_BYTES: usize = WORD_BYTES * 5;
const SHAPE_GET_RECTANGLES_BYTES: usize = WORD_BYTES * 3;
const SHAPE_SET_OPERATION: u8 = 0;
const SHAPE_BOUNDING_KIND: u8 = 0;
const SHAPE_CLIP_KIND: u8 = 1;
const SHAPE_INPUT_KIND: u8 = 2;
const SHAPE_UNSORTED: u8 = 0;
const SHAPE_MAX_ORDERING: u8 = 3;
const SHAPE_ORDERING_OFFSET: usize = 1;
const XFIXES_SELECT_SELECTION_OPCODE: u8 = 2;
const XFIXES_SELECTION_EVENTS: u32 = (1 << 0) | (1 << 1) | (1 << 2);
const XFIXES_FIRST_EXTENSION_EVENT: u8 = 64;
const XFIXES_SELECTION_NOTIFY_EVENT: u8 = 0;
pub(crate) const X11_COMPOSITE_REQUIRED_VERSION: (u32, u32) = (0, 4);
pub(crate) const X11_SHAPE_INPUT_VERSION: (u32, u32) = (1, 1);
const XFIXES_OFFERED_VERSION: (u32, u32) = (5, 0);
const XRENDER_OFFERED_VERSION: (u32, u32) = (0, 11);
const GLX_OFFERED_VERSION: (u32, u32) = (1, 4);
const GLX_FRAMEBUFFER_VERSION: (u32, u32) = (1, 3);
const GLX_QUERY_VERSION_OPCODE: u8 = 7;
const GLX_GET_FB_CONFIGS_OPCODE: u8 = 21;
const GLX_CONFIG_ATTRIBUTE_BYTES: usize = WORD_BYTES * 2;
const GLX_BUFFER_SIZE: u32 = 2;
const GLX_LEVEL: u32 = 3;
const GLX_DOUBLEBUFFER: u32 = 5;
const GLX_STEREO: u32 = 6;
const GLX_AUX_BUFFERS: u32 = 7;
const GLX_RED_SIZE: u32 = 8;
const GLX_GREEN_SIZE: u32 = 9;
const GLX_BLUE_SIZE: u32 = 10;
const GLX_ALPHA_SIZE: u32 = 11;
const GLX_DEPTH_SIZE: u32 = 12;
const GLX_STENCIL_SIZE: u32 = 13;
const GLX_ACCUM_RED_SIZE: u32 = 14;
const GLX_ACCUM_GREEN_SIZE: u32 = 15;
const GLX_ACCUM_BLUE_SIZE: u32 = 16;
const GLX_ACCUM_ALPHA_SIZE: u32 = 17;
const GLX_CONFIG_CAVEAT: u32 = 0x20;
const GLX_TRANSPARENT_TYPE: u32 = 0x23;
const GLX_NONE: u32 = 0x8000;
const GLX_SLOW_CONFIG: u32 = 0x8001;
const GLX_NON_CONFORMANT_CONFIG: u32 = 0x800d;
const GLX_SAMPLE_BUFFERS: u32 = 100000;
const GLX_SAMPLES: u32 = 100001;
const GLX_VISUAL_ID: u32 = 0x800b;
const GLX_DRAWABLE_TYPE: u32 = 0x8010;
const GLX_RENDER_TYPE: u32 = 0x8011;
const GLX_CONFIG_ID: u32 = 0x8013;
const GLX_WINDOW_BIT: u32 = 1;
const GLX_RGBA_BIT: u32 = 1;
const NATIVE_SHAPE_RECTANGLE_BYTES: usize = 8;

struct GlxFramebufferCandidate {
    config_id: u32, rgba_bits: [u32; 4], buffer_bits: u32, caveat: u32,
    depth_bits: u32, stencil_bits: u32, aux_buffers: u32, accum_bits: [u32; 4],
    sample_buffers: u32, samples: u32,
}

impl GlxFramebufferCandidate {
    fn preferred_to(&self, other: &Self, alpha_required: bool) -> bool {
        use std::cmp::Reverse;
        let pref = |c: &Self| (
            c.caveat,
            Reverse(c.rgba_bits.iter().take(4 - usize::from(!alpha_required)).map(|b| u64::from(*b)).sum::<u64>()),
            c.buffer_bits, c.aux_buffers, c.sample_buffers, c.samples, Reverse(c.depth_bits), c.stencil_bits,
        );
        pref(self) < pref(other)
    }

    fn observation(self, visual: X11Visual, version: X11NativeVersion, request: X11Request) -> Result<X11GlxVisualConfig, X11Error> {
        let prec = |b| u8::try_from(b).map_err(|_| err_unsupported("GLX component precision"));
        let rgba_bits = [prec(self.rgba_bits[0])?, prec(self.rgba_bits[1])?, prec(self.rgba_bits[2])?, prec(self.rgba_bits[3])?];
        let accum_bits = [prec(self.accum_bits[0])?, prec(self.accum_bits[1])?, prec(self.accum_bits[2])?, prec(self.accum_bits[3])?];
        Ok(X11GlxVisualConfig {
            visual, version, request, config_id: self.config_id, rgba_bits,
            buffer_bits: u16::try_from(self.buffer_bits).map_err(|_| err_unsupported("GLX color buffer precision"))?,
            depth_bits: prec(self.depth_bits)?, stencil_bits: prec(self.stencil_bits)?,
            aux_buffers: self.aux_buffers, accum_bits, sample_buffers: self.sample_buffers, samples: self.samples,
        })
    }
}

fn glx_store_attribute(target: &mut Option<u32>, value: u32) -> Result<(), X11Error> {
    if target.replace(value).is_some() { return Err(err_invalid("duplicate GLX framebuffer attribute")); }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11NativeExtension { Xkb, Glx, Render, Shape, Composite, Damage, XFixes, Xinerama }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11NativeVersion { pub opcode: u8, pub major: u32, pub minor: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum X11PropertyMode { Replace = 0, Prepend = 1, Append = 2 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11ShapeKind { Bounding, Clip, Input }

#[derive(Clone, Debug)]
pub enum X11NativeDesktopOperation {
    ErrorTrap { status: error_trap::X11ErrorTrapStatus, action: error_trap::X11ErrorTrapAction },
    Composite(composite::X11CompositeCommand),
    Withdraw { window: X11Window, notify_root: bool },
    XineramaScreens { window: X11Window },
    WindowCursor { window: X11Window, image: Option<X11CursorImage> },
    ShapeRectangles { window: X11PeerWindow, kind: X11ShapeKind },
    AtomFromId { id: u32 },
    PeerPropertyChange { window: X11PeerWindow, property: X11Atom, property_type: X11Atom, data: X11PropertyData },
    KeyboardGrab { window: X11Window, owner_events: bool, time: X11FocusTime },
    PointerGrab { window: X11Window, owner_events: bool, events: u16, confine_to: Option<X11Window>, time: X11FocusTime },
    StartupComplete { identifier: String },
    XkbMap, XkbState, XkbSelectEvents, XkbDetectableAutorepeat,
    InputSelectEvents { window: X11PeerWindow, masks: Vec<input::X11InputEventMask> },
    ChildShapes { window: X11Window, children: Vec<X11Window>, kind: X11ShapeKind, merge: bool, parent_input_specified: bool },
    Version(X11NativeExtension),
    CursorLimit { screen: usize },
    ShapeSet { window: X11Window, kind: X11ShapeKind, rectangles: Option<Vec<PixelRect>>, x: i16, y: i16 },
    ShapeQuery { window: X11Window },
    PropertyGet { window: X11PeerWindow, property: X11Atom, expected_type: Option<X11Atom>, offset: u32, length: u32, delete: bool },
    PropertyDelete { window: X11PeerWindow, property: X11Atom },
    PropertyChange { window: X11Window, property: X11Atom, property_type: X11Atom, mode: X11PropertyMode, data: X11PropertyData },
    SelectionOwnerGet { selection: X11Atom },
    SelectionOwnerSet { selection: X11Atom, window: Option<X11Window>, time: u32 },
    SelectionConvert { window: X11Window, selection: X11Atom, target: X11Atom, time: u32 },
    StoreClipboard { window: X11Window, time: u32, targets: Vec<X11AtomName> },
    SelectionPropertyGet { window: X11Window },
    SelectionNotify { window: X11PeerWindow, notification: X11SelectionNotifyEvent },
    SelectionWatch { window: X11Window, selection: X11Atom },
    PeerCore { window: X11PeerWindow, operation: X11PeerCoreOperation },
}

#[derive(Clone, Copy, Debug)]
pub enum X11PeerCoreOperation {
    SelectEvents(X11EventMask),
    Reparent { parent: X11PeerWindow, x: i16, y: i16 },
    Map, Unmap,
    Configure(X11WindowGeometry),
    SendConfigure { width: u16, height: u16 },
    SendKey { press: bool, keycode: u8, state: u16, time: u32 },
    SaveSetInsert,
}

#[derive(Debug)]
pub enum X11NativeDesktopResult {
    Done,
    ErrorTrap(u8),
    XineramaScreens(Vec<PixelRect>),
    ShapeRectangles(Vec<PixelRect>),
    Atom(X11Atom),
    Grab(X11CoreGrabObservation),
    XkbMap(Option<X11XkbMapObservation>),
    XkbEvents(bool),
    XkbAutorepeat(bool),
    InputEventsSelected(u8),
    XkbState(X11XkbState),
    Version(Option<X11NativeVersion>),
    CursorLimit { width: u16, height: u16 },
    Shaped { bounding: bool, clip: bool },
    Property(X11PropertyReply),
    SelectionOwner(X11SelectionOwner),
    ClipboardStore(bool),
    Sent(X11Request),
}

const XFIXES_CHANGE_SAVE_SET_OPCODE: u8 = 1;
const XFIXES_CHANGE_SAVE_SET_BYTES: usize = WORD_BYTES * 3;
const XFIXES_SAVE_SET_INSERT: u8 = 0;
const XFIXES_SAVE_SET_ROOT: u8 = 1;
const XFIXES_SAVE_SET_UNMAP: u8 = 1;
const PEER_CONFIGURE_ALL_MASK: u16 = 0x000f;

impl X11Connection {
    fn peer_core_operation(&mut self, window: X11PeerWindow, op: X11PeerCoreOperation) -> Result<X11NativeDesktopResult, X11Error> {
        self.check_peer(window)?;
        let sent = match op {
            X11PeerCoreOperation::SelectEvents(events) => self.set_peer_event_mask(window, events)?,
            X11PeerCoreOperation::Reparent { parent, x, y } => {
                self.check_peer(parent)?;
                let mut b = request(CORE_REPARENT_WINDOW_OPCODE, 0, CORE_REPARENT_BYTES);
                put_u32s(&mut b, &[window.id, parent.id]);
                put_u16s(&mut b, &[x as u16, y as u16]);
                self.send(&b)?
            }
            X11PeerCoreOperation::Map => self.resource_request(OPCODE_MAP_WINDOW, window.id)?,
            X11PeerCoreOperation::Unmap => self.resource_request(CORE_UNMAP_WINDOW_OPCODE, window.id)?,
            X11PeerCoreOperation::Configure(g) => {
                if g.width == 0 || g.height == 0 { return Err(err_invalid("zero configured dimension")); }
                let mut b = request(OPCODE_CONFIGURE_WINDOW, 0, CORE_CONFIGURE_FIXED_BYTES + WORD_BYTES * 4);
                put_u32(&mut b, window.id);
                put_u16s(&mut b, &[PEER_CONFIGURE_ALL_MASK, 0]);
                put_u32s(&mut b, &[u32::from(g.x as u16), u32::from(g.y as u16), u32::from(g.width), u32::from(g.height)]);
                self.send(&b)?
            }
            X11PeerCoreOperation::SendConfigure { width, height } => {
                let root = self.query_window_geometry(window)?.root;
                let origin = self.translate_window_coordinates(window, root, 0, 0)?;
                self.send_event_packet(0, window.id, 0, |b| {
                    b.extend([EVENT_CONFIGURE, 0, 0, 0]);
                    put_u32s(b, &[window.id, window.id, 0]);
                    put_u16s(b, &[origin.x as u16, origin.y as u16, width, height]);
                })?
            }
            X11PeerCoreOperation::SendKey { press, keycode, state, time } => {
                let root = self.query_window_geometry(window)?.root;
                self.send_event_packet(0, window.id, 0, |b| {
                    b.extend([if press { EVENT_KEY_PRESS } else { EVENT_KEY_RELEASE }, keycode, 0, 0]);
                    put_u32s(b, &[time, root.id, window.id, 0, 0, 0]);
                    put_u16(b, state);
                    b.push(1);
                })?
            }
            X11PeerCoreOperation::SaveSetInsert => {
                let Some(ver) = self.native_extension_version(X11NativeExtension::XFixes)? else {
                    return Ok(X11NativeDesktopResult::Done);
                };
                let mut b = request(ver.opcode, XFIXES_CHANGE_SAVE_SET_OPCODE, XFIXES_CHANGE_SAVE_SET_BYTES);
                b.extend([XFIXES_SAVE_SET_INSERT, XFIXES_SAVE_SET_ROOT, XFIXES_SAVE_SET_UNMAP, 0]);
                put_u32(&mut b, window.id);
                self.send(&b)?
            }
        };
        Ok(X11NativeDesktopResult::Sent(sent))
    }

    fn native_withdraw(&mut self, window: X11Window, notify_root: bool) -> Result<(), X11Error> {
        self.check_window(window)?;
        let root = self.query_window_geometry(self.peer_window(window.id)?)?.root;
        let mut sent = vec![self.resource_request(CORE_UNMAP_WINDOW_OPCODE, window.id)?];
        if notify_root {
            sent.push(self.send_event_packet(0, root.id, ROOT_WM_EVENT_MASK, |b| {
                b.extend([EVENT_UNMAP, 0, 0, 0]);
                put_u32s(b, &[root.id, window.id]);
            })?);
        }
        self.confirm(&sent)
    }

    fn native_extension_version(&mut self, ext: X11NativeExtension) -> Result<Option<X11NativeVersion>, X11Error> {
        use X11NativeExtension as E;
        let name: &[u8] = match ext {
            E::Shape => b"SHAPE", E::Xkb => b"XKEYBOARD", E::Render => b"RENDER", E::Glx => b"GLX",
            E::Composite => b"Composite", E::Damage => b"DAMAGE", E::XFixes => b"XFIXES", E::Xinerama => b"XINERAMA",
        };
        let Some((opcode, first_event, _)) = self.query_extension(name)? else { return Ok(None); };
        let (minor_opcode, length) = match ext {
            E::Glx => (GLX_QUERY_VERSION_OPCODE, NATIVE_VERSION_REQUEST_BYTES),
            E::Shape => (NATIVE_EXTENSION_VERSION_OPCODE, WORD_BYTES),
            E::Xkb | E::Xinerama => (NATIVE_EXTENSION_VERSION_OPCODE, XKB_USE_EXTENSION_BYTES),
            _ => (NATIVE_EXTENSION_VERSION_OPCODE, NATIVE_VERSION_REQUEST_BYTES),
        };
        let mut bytes = request(opcode, minor_opcode, length);
        match ext {
            E::Shape => {}
            E::Xkb => put_u16s(&mut bytes, &[XKB_REQUIRED_VERSION.0 as u16, XKB_REQUIRED_VERSION.1 as u16]),
            E::Xinerama => bytes.extend_from_slice(&[1, 1, 0, 0]),
            _ => {
                let (maj, min) = match ext {
                    E::Render => XRENDER_OFFERED_VERSION, E::Glx => GLX_OFFERED_VERSION,
                    E::Composite => X11_COMPOSITE_REQUIRED_VERSION, E::Damage => composite::DAMAGE_OFFERED_VERSION,
                    _ => XFIXES_OFFERED_VERSION,
                };
                put_u32s(&mut bytes, &[maj, min]);
            }
        }
        let token = self.send(&bytes)?;
        let reply = self.await_core_reply(token)?;
        if !reply.additional.is_empty() { return Err(err_invalid("native extension version extent")); }
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        if ext == E::Xkb {
            match reply.header[XKB_REPLY_SUPPORTED_OFFSET] {
                0 => return Ok(None), 1 => {}
                _ => return Err(err_invalid("XKB support flag")),
            }
        }
        let (major, minor) = if matches!(ext, E::Shape | E::Xkb | E::Xinerama) {
            (u32::from(f.u16()?), u32::from(f.u16()?))
        } else { (f.u32()?, f.u32()?) };
        if ext == E::Xkb {
            if !(XKB_FIRST_EXTENSION_EVENT..=EVENT_TYPE_MASK).contains(&first_event) {
                return Err(err_invalid("XKB extension event base"));
            }
            self.xkb_event_base = Some(first_event);
        }
        if ext == E::XFixes && major >= 1 {
            if !(XFIXES_FIRST_EXTENSION_EVENT..=EVENT_TYPE_MASK).contains(&first_event) {
                return Err(err_invalid("XFixes extension event base"));
            }
            self.xfixes_event_base = Some(first_event);
        }
        Ok(Some(X11NativeVersion { opcode, major, minor }))
    }

    fn glx_visual_config(&mut self, window: X11Window) -> Result<X11GlxVisualConfig, X11Error> {
        self.check_window(window)?;
        let (attrs, geom, visual) = self.drawable_visual(self.peer_window(window.id)?)?;
        if attrs.input_only { return Err(err_unsupported("input-only GL visual")); }
        let (screen, _) = self.setup_root_screen(geom.root.id).expect("drawable visual screen");
        let alpha_required = self.setup.screen_metadata[self.screen].rgba_visual().is_some_and(|r| r.id == visual.id);
        let version = self.native_extension_version(X11NativeExtension::Glx)?.ok_or_else(|| err_unsupported("GLX extension"))?;
        if (version.major, version.minor) < GLX_FRAMEBUFFER_VERSION {
            return Err(err_unsupported("GLX framebuffer configuration version"));
        }
        let screen_u32 = u32::try_from(screen).map_err(|_| err_limit("GLX screen index"))?;
        let token = self.send_words(version.opcode, GLX_GET_FB_CONFIGS_OPCODE, &[screen_u32])?;
        let reply = self.await_reply_with_limit(token, None, MAX_X11_EXPLICIT_REPLY_BYTES)?;
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let (count, props) = (f.u32()? as usize, f.u32()? as usize);
        let expected = count.checked_mul(props).and_then(|v| v.checked_mul(GLX_CONFIG_ATTRIBUTE_BYTES))
            .ok_or_else(|| err_limit("GLX framebuffer configuration extent"))?;
        if reply.additional.len() != expected { return Err(err_invalid("GLX framebuffer configuration extent")); }
        let mut data = Cursor::new(&reply.additional);
        let mut selected: Option<GlxFramebufferCandidate> = None;
        for _ in 0..count {
            let (mut config, mut cand_vis, mut level, mut stereo, mut doublebuffer) = (None, None, None, None, None);
            let (mut drawable, mut render, mut rgba, mut accum) = (None, None, [None; 4], [None; 4]);
            let (mut buffer_bits, mut caveat, mut transparent, mut depth, mut stencil) = (None, None, None, None, None);
            let (mut aux, mut sample_buffers, mut samples) = (None, None, None);
            for _ in 0..props {
                let (prop, val) = (data.u32()?, data.u32()?);
                let slot = match prop {
                    GLX_CONFIG_ID => &mut config, GLX_VISUAL_ID => &mut cand_vis, GLX_LEVEL => &mut level,
                    GLX_STEREO => &mut stereo, GLX_DOUBLEBUFFER => &mut doublebuffer, GLX_DRAWABLE_TYPE => &mut drawable,
                    GLX_RENDER_TYPE => &mut render, GLX_RED_SIZE => &mut rgba[0], GLX_GREEN_SIZE => &mut rgba[1],
                    GLX_BLUE_SIZE => &mut rgba[2], GLX_ALPHA_SIZE => &mut rgba[3], GLX_ACCUM_RED_SIZE => &mut accum[0],
                    GLX_ACCUM_GREEN_SIZE => &mut accum[1], GLX_ACCUM_BLUE_SIZE => &mut accum[2],
                    GLX_ACCUM_ALPHA_SIZE => &mut accum[3], GLX_BUFFER_SIZE => &mut buffer_bits,
                    GLX_CONFIG_CAVEAT => &mut caveat, GLX_TRANSPARENT_TYPE => &mut transparent,
                    GLX_DEPTH_SIZE => &mut depth, GLX_STENCIL_SIZE => &mut stencil, GLX_AUX_BUFFERS => &mut aux,
                    GLX_SAMPLE_BUFFERS => &mut sample_buffers, GLX_SAMPLES => &mut samples,
                    _ => continue,
                };
                glx_store_attribute(slot, val)?;
            }
            if cand_vis == Some(visual.id) && config.is_some_and(|id| id != 0) && transparent == Some(GLX_NONE)
                && (!alpha_required || rgba[3].is_some_and(|b| b > 0)) && level == Some(0) && stereo == Some(0)
                && doublebuffer == Some(1) && drawable.is_some_and(|v| v & GLX_WINDOW_BIT != 0)
                && render.is_some_and(|v| v & GLX_RGBA_BIT != 0) && rgba[..3].iter().all(|b| b.is_some_and(|v| v > 0))
            {
                let req = |v: Option<u32>| v.ok_or_else(|| err_invalid("missing GLX framebuffer attribute"));
                let rgba_bits = [req(rgba[0])?, req(rgba[1])?, req(rgba[2])?, req(rgba[3])?];
                let accum_bits = [req(accum[0])?, req(accum[1])?, req(accum[2])?, req(accum[3])?];
                let caveat = req(caveat)?;
                if !matches!(caveat, GLX_NONE | GLX_SLOW_CONFIG | GLX_NON_CONFORMANT_CONFIG) {
                    return Err(err_invalid("GLX configuration caveat"));
                }
                let (sample_buffers, samples) = match (sample_buffers, samples) {
                    (None, None) => (0, 0), (Some(b), Some(s)) => (b, s),
                    _ => return Err(err_invalid("incomplete GLX sample attributes")),
                };
                let candidate = GlxFramebufferCandidate {
                    config_id: req(config)?, rgba_bits, buffer_bits: req(buffer_bits)?, caveat,
                    depth_bits: req(depth)?, stencil_bits: req(stencil)?, aux_buffers: req(aux)?,
                    accum_bits, sample_buffers, samples,
                };
                if selected.as_ref().is_none_or(|cur| candidate.preferred_to(cur, alpha_required)) {
                    selected = Some(candidate);
                }
            }
        }
        selected.ok_or_else(|| err_unsupported("GLX window visual framebuffer format"))?.observation(visual, version, token)
    }

    fn native_xinerama_screens(&mut self, window: X11Window) -> Result<Vec<PixelRect>, X11Error> {
        self.check_window(window)?;
        if self.query_window_geometry(self.peer_window(window.id)?)?.root.id != self.screen().root {
            return Err(err_unsupported("Xinerama monitor root"));
        }
        let ver = self.native_extension_version(X11NativeExtension::Xinerama)?
            .filter(|v| (v.major, v.minor) >= (1, 1)).ok_or_else(|| err_unsupported("Xinerama 1.1 monitor indices"))?;
        let active = self.send(&request(ver.opcode, 4, WORD_BYTES))?;
        let active = self.await_core_reply(active)?;
        if !active.additional.is_empty() { return Err(err_invalid("Xinerama active extent")); }
        let mut f = Cursor::new(&active.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        match f.u32()? {
            0 => return Err(err_unsupported("inactive Xinerama")),
            1 => (),
            _ => return Err(err_invalid("Xinerama active flag")),
        }
        let query = self.send(&request(ver.opcode, 5, WORD_BYTES))?;
        let reply = self.await_core_reply(query)?;
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let count = f.u32()? as usize;
        if count == 0 || count.checked_mul(8) != Some(reply.additional.len()) {
            return Err(err_invalid("Xinerama monitor extent"));
        }
        let mut screens = Vec::with_capacity(count);
        let mut data = Cursor::new(&reply.additional);
        for _ in 0..count {
            let (x, y, w, h) = (i64::from(data.i16()?), i64::from(data.i16()?), u32::from(data.u16()?), u32::from(data.u16()?));
            if w == 0 || h == 0 { return Err(err_invalid("empty Xinerama monitor")); }
            screens.push(PixelRect::new(x, y, w, h).map_err(|_| err_invalid("Xinerama monitor geometry"))?);
        }
        Ok(screens)
    }

    fn native_desktop_extra(&mut self, operation: X11NativeDesktopOperation) -> Result<X11NativeDesktopResult, X11Error> {
        use X11NativeDesktopOperation as Op;
        use X11NativeDesktopResult as R;
        let done = |_| R::Done;
        match operation {
            Op::ErrorTrap { status, action } => self.error_trap(&status, action).map(R::ErrorTrap),
            Op::Composite(cmd) => self.configure_composite(cmd.status(), cmd.enabled()).map(done),
            Op::Withdraw { window, notify_root } => self.native_withdraw(window, notify_root).map(done),
            Op::XineramaScreens { window } => self.native_xinerama_screens(window).map(R::XineramaScreens),
            Op::WindowCursor { window, image } => self.install_window_cursor(window, image).map(done),
            Op::ShapeRectangles { window, kind } => {
                self.check_peer(window)?;
                let Some(ver) = self.native_extension_version(X11NativeExtension::Shape)? else {
                    let g = self.query_window_geometry(window)?.geometry;
                    let bounds = PixelRect::new(0, 0, u32::from(g.width), u32::from(g.height))
                        .map_err(|_| err_invalid("shape fallback bounds"))?;
                    return Ok(R::ShapeRectangles(vec![bounds]));
                };
                check_shape_kind(ver, kind)?;
                self.native_shape_rectangles(ver.opcode, window, kind).map(R::ShapeRectangles)
            }
            Op::AtomFromId { id } => self.observed_atom(id).map(R::Atom),
            Op::PeerPropertyChange { window, property, property_type, data } =>
                self.change_peer_property(window, property, property_type, &data).map(R::Sent),
            Op::KeyboardGrab { window, owner_events, time } =>
                self.native_core_grab(window, owner_events, None, time).map(R::Grab),
            Op::PointerGrab { window, owner_events, events, confine_to, time } =>
                self.native_core_grab(window, owner_events, Some((events, confine_to)), time).map(R::Grab),
            Op::StartupComplete { identifier } => self.native_startup_complete(identifier).map(done),
            Op::XkbSelectEvents => self.native_xkb_select_events().map(R::XkbEvents),
            Op::XkbDetectableAutorepeat => self.native_xkb_detectable_autorepeat().map(R::XkbAutorepeat),
            Op::InputSelectEvents { window, masks } => self.select_input_events(window, &masks).map(R::InputEventsSelected),
            Op::XkbMap => self.native_xkb_map().map(R::XkbMap),
            Op::XkbState => {
                let ver = self.native_extension_version(X11NativeExtension::Xkb)?.ok_or_else(|| err_unsupported("XKB state"))?;
                self.native_xkb_state(ver.opcode).map(R::XkbState)
            }
            Op::ChildShapes { window, children, kind, merge, parent_input_specified } =>
                self.native_child_shapes(window, children, kind, merge, parent_input_specified).map(done),
            Op::Version(ext) => self.native_extension_version(ext).map(R::Version),
            Op::CursorLimit { screen } => {
                let root = self.desktop_root(screen)?;
                let mut b = request(NATIVE_QUERY_BEST_SIZE_OPCODE, NATIVE_CURSOR_SHAPE_CLASS, NATIVE_CURSOR_QUERY_BYTES);
                put_u32(&mut b, root.id);
                put_u16s(&mut b, &[NATIVE_CURSOR_QUERY_EDGE, NATIVE_CURSOR_QUERY_EDGE]);
                let token = self.send(&b)?;
                let reply = self.await_core_reply(token)?;
                if !reply.additional.is_empty() { return Err(err_invalid("cursor limit reply extent")); }
                let mut f = Cursor::new(&reply.header);
                f.skip(CORE_REPLY_DATA_OFFSET)?;
                Ok(R::CursorLimit { width: f.u16()?, height: f.u16()? })
            }
            Op::ShapeSet { window, kind, rectangles, x, y } =>
                self.native_shape_set(window, kind, rectangles.as_deref(), x, y).map(done),
            Op::ShapeQuery { window } => {
                let (bounding, clip) = self.native_shape_query(window)?;
                Ok(R::Shaped { bounding, clip })
            }
            Op::PropertyGet { window, property, expected_type, offset, length, delete } =>
                self.get_property(window, property, expected_type, offset, length, delete).map(R::Property),
            Op::PropertyDelete { window, property } => self.delete_property(window, property).map(R::Sent),
            Op::PropertyChange { window, property, property_type, mode, data } =>
                self.change_property_mode(window, property, property_type, &data, mode).map(R::Sent),
            Op::SelectionOwnerGet { selection } => self.get_selection_owner(selection).map(R::SelectionOwner),
            Op::SelectionOwnerSet { selection, window, time } => {
                self.set_selection_owner(selection, window, time)?;
                self.get_selection_owner(selection).map(R::SelectionOwner)
            }
            Op::SelectionConvert { window, selection, target, time } => {
                let prop = self.resolve_atom(b"GDK_SELECTION")?;
                self.convert_selection(window, selection, target, Some(prop), time).map(R::Sent)
            }
            Op::StoreClipboard { window, time, targets } => self.store_clipboard(window, time, &targets).map(R::ClipboardStore),
            Op::SelectionPropertyGet { window } => {
                self.check_window(window)?;
                let prop = self.resolve_atom(b"GDK_SELECTION")?;
                self.get_property(self.peer_window(window.id)?, prop, None, 0, (MAX_X11_PROPERTY_BYTES / WORD_BYTES) as u32, false).map(R::Property)
            }
            Op::SelectionNotify { window, notification } => self.send_selection_notify(window, notification).map(R::Sent),
            Op::SelectionWatch { window, selection } => {
                self.check_window(window)?;
                self.check_atom(selection)?;
                let ver = self.native_extension_version(X11NativeExtension::XFixes)?
                    .filter(|v| v.major >= 1).ok_or_else(|| err_unsupported("XFIXES selection notification"))?;
                self.send_words(ver.opcode, XFIXES_SELECT_SELECTION_OPCODE, &[window.id, selection.id, XFIXES_SELECTION_EVENTS]).map(R::Sent)
            }
            Op::PeerCore { window, operation } => self.peer_core_operation(window, operation),
        }
    }

    fn shape_version(&mut self, kind: X11ShapeKind) -> Result<X11NativeVersion, X11Error> {
        let ver = self.native_extension_version(X11NativeExtension::Shape)?.ok_or_else(|| err_unsupported("SHAPE"))?;
        check_shape_kind(ver, kind)?;
        Ok(ver)
    }

    fn native_shape_set(&mut self, window: X11Window, kind: X11ShapeKind, rectangles: Option<&[PixelRect]>, x: i16, y: i16) -> Result<(), X11Error> {
        self.check_window(window)?;
        let mut wire = Vec::new();
        for r in rectangles.unwrap_or_default() {
            let rx = i16::try_from(r.x()).map_err(|_| err_invalid("shape"))? as u16;
            let ry = i16::try_from(r.y()).map_err(|_| err_invalid("shape"))? as u16;
            let rw = u16::try_from(r.width()).map_err(|_| err_invalid("shape"))?;
            let rh = u16::try_from(r.height()).map_err(|_| err_invalid("shape"))?;
            put_u16s(&mut wire, &[rx, ry, rw, rh]);
        }
        let ver = self.shape_version(kind)?;
        let mut bytes = if rectangles.is_some() {
            request(ver.opcode, SHAPE_RECTANGLES_OPCODE, SHAPE_RECTANGLES_FIXED_BYTES + wire.len())
        } else {
            request(ver.opcode, SHAPE_MASK_OPCODE, SHAPE_MASK_BYTES)
        };
        bytes.extend([SHAPE_SET_OPERATION, shape_kind_wire(kind), SHAPE_UNSORTED, 0]);
        put_u32(&mut bytes, window.id);
        put_u16s(&mut bytes, &[x as u16, y as u16]);
        if rectangles.is_some() { bytes.extend(wire); } else { put_u32(&mut bytes, 0); }
        let token = self.send(&bytes)?;
        self.confirm(&[token])
    }

    fn native_shape_query(&mut self, window: X11Window) -> Result<(bool, bool), X11Error> {
        self.check_window(window)?;
        let ver = self.native_extension_version(X11NativeExtension::Shape)?.ok_or_else(|| err_unsupported("SHAPE"))?;
        let token = self.send_words(ver.opcode, SHAPE_EXTENTS_OPCODE, &[window.id])?;
        let reply = self.await_core_reply(token)?;
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let (bounding, clip) = (protocol_bool(f.u8()?)?, protocol_bool(f.u8()?)?);
        if !reply.additional.is_empty() { return Err(err_invalid("shape extents reply")); }
        Ok((bounding, clip))
    }

    fn native_shape_rectangles(&mut self, opcode: u8, window: X11PeerWindow, kind: X11ShapeKind) -> Result<Vec<PixelRect>, X11Error> {
        self.check_peer(window)?;
        let mut bytes = request(opcode, SHAPE_GET_RECTANGLES_OPCODE, SHAPE_GET_RECTANGLES_BYTES);
        put_u32(&mut bytes, window.id);
        bytes.extend([shape_kind_wire(kind), 0, 0, 0]);
        let token = self.send(&bytes)?;
        let reply = self.await_core_reply(token)?;
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let count = f.u32()? as usize;
        if reply.header[SHAPE_ORDERING_OFFSET] > SHAPE_MAX_ORDERING || count * NATIVE_SHAPE_RECTANGLE_BYTES != reply.additional.len() {
            return Err(err_invalid("shape rectangle reply"));
        }
        reply.additional.chunks_exact(NATIVE_SHAPE_RECTANGLE_BYTES).map(|b| {
            let mut c = Cursor::new(b);
            PixelRect::new(i64::from(c.i16()?), i64::from(c.i16()?), u32::from(c.u16()?), u32::from(c.u16()?))
                .map_err(|_| err_invalid("shape rectangle"))
        }).collect()
    }

    fn native_child_shapes(
        &mut self, window: X11Window, children: Vec<X11Window>, kind: X11ShapeKind, merge: bool, parent_input_specified: bool,
    ) -> Result<(), X11Error> {
        self.check_window(window)?;
        for child in &children { self.check_window(*child)?; }
        let opcode = self.shape_version(kind)?.opcode;
        let peer = self.peer_window(window.id)?;
        let geom = self.query_window_geometry(peer)?.geometry;
        let tree = self.query_window_tree(peer)?;
        let local_bounds = |w: u16, h: u16| PixelRect::new(0, 0, u32::from(w), u32::from(h)).map_err(|_| err_invalid("shape bounds"));
        let bounds = local_bounds(geom.width, geom.height)?;
        let mut rectangles = Vec::new();
        if merge {
            let mut kinds = Vec::new();
            if self.native_shape_query(window)?.0 { kinds.push(X11ShapeKind::Bounding); }
            if kind == X11ShapeKind::Input && parent_input_specified { kinds.push(X11ShapeKind::Input); }
            for pk in kinds {
                rectangles.extend(self.native_shape_rectangles(opcode, peer, pk)?.into_iter().filter_map(|r| r.intersection(bounds)));
            }
        }
        for child in children {
            let Some(cp) = tree.children.iter().find(|c| c.id == child.id).copied() else { continue; };
            let attrs = self.query_window_attributes(cp)?;
            if attrs.map_state == X11WindowMapState::Unmapped || attrs.input_only { continue; }
            let cg = self.query_window_geometry(cp)?.geometry;
            let local = local_bounds(cg.width, cg.height)?;
            let bounding = self.native_shape_rectangles(opcode, cp, X11ShapeKind::Bounding)?;
            let input = if kind == X11ShapeKind::Input { Some(self.native_shape_rectangles(opcode, cp, X11ShapeKind::Input)?) } else { None };
            for rect in bounding.into_iter().filter_map(|r| r.intersection(local)) {
                let pieces = match &input {
                    None => vec![rect],
                    Some(inp) => inp.iter().filter_map(|i| i.intersection(rect)).collect(),
                };
                for p in pieces {
                    let tr = PixelRect::new(p.x() + i64::from(cg.x), p.y() + i64::from(cg.y), p.width(), p.height())
                        .map_err(|_| err_invalid("child shape translation"))?;
                    rectangles.extend(tr.intersection(bounds));
                }
            }
        }
        self.native_shape_set(window, kind, Some(&rectangles), 0, 0)
    }
}

fn shape_kind_wire(kind: X11ShapeKind) -> u8 {
    match kind { X11ShapeKind::Bounding => SHAPE_BOUNDING_KIND, X11ShapeKind::Clip => SHAPE_CLIP_KIND, X11ShapeKind::Input => SHAPE_INPUT_KIND }
}

fn check_shape_kind(version: X11NativeVersion, kind: X11ShapeKind) -> Result<(), X11Error> {
    if kind == X11ShapeKind::Input && (version.major, version.minor) < X11_SHAPE_INPUT_VERSION {
        return Err(err_unsupported("SHAPE input regions"));
    }
    Ok(())
}

const XKB_USE_EXTENSION_BYTES: usize = WORD_BYTES * 2;
const XKB_REQUIRED_VERSION: (u32, u32) = (1, 0);
const XKB_CORE_KEYBOARD: u16 = 0x0100;
const XKB_GET_STATE_OPCODE: u8 = 4;
const XKB_GET_CONTROLS_OPCODE: u8 = 6;
const XKB_CONTROLS_REPLY_BYTES: usize = 92;
const XKB_CONTROLS_NUM_GROUPS_OFFSET: usize = 9;
const XKB_GET_MAP_OPCODE: u8 = 8;
const XKB_GET_NAMES_OPCODE: u8 = 17;
const XKB_GET_MAP_BYTES: usize = WORD_BYTES * 7;
const XKB_GET_NAMES_BYTES: usize = WORD_BYTES * 3;
const XKB_GET_MAP_COMPONENTS: u16 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 6);
const XKB_VIRTUAL_MODIFIER_NAMES: u32 = 1 << 11;
const XKB_MAP_HEAD_RANGE_BYTES: usize = 8;
const XKB_MAP_TAIL_RANGE_BYTES: usize = 6;
const XKB_REPLY_SUPPORTED_OFFSET: usize = 1;
const XKB_MAXIMUM_GROUPS: u8 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11XkbState {
    pub modifiers: u8, pub base_modifiers: u8, pub latched_modifiers: u8,
    pub locked_modifiers: u8, pub group: u8, pub request: X11Request,
}

#[derive(Debug)]
pub struct X11XkbMapObservation {
    pub mapping: X11Reply, pub names: X11Reply, pub state: X11XkbState,
    pub num_groups: u8, pub virtual_role_atoms: [Option<X11Atom>; 3],
}

impl X11Connection {
    fn native_xkb_state(&mut self, opcode: u8) -> Result<X11XkbState, X11Error> {
        let mut bytes = request(opcode, XKB_GET_STATE_OPCODE, RESOURCE_REQUEST_BYTES);
        put_u16s(&mut bytes, &[XKB_CORE_KEYBOARD, 0]);
        let token = self.send(&bytes)?;
        let reply = self.await_core_reply(token)?;
        if !reply.additional.is_empty() { return Err(err_invalid("XKB state reply extent")); }
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        let (modifiers, base_modifiers, latched_modifiers, locked_modifiers, group) = (f.u8()?, f.u8()?, f.u8()?, f.u8()?, f.u8()?);
        if group >= XKB_MAXIMUM_GROUPS { return Err(err_invalid("XKB effective group")); }
        Ok(X11XkbState { modifiers, base_modifiers, latched_modifiers, locked_modifiers, group, request: token })
    }

    fn native_xkb_map(&mut self) -> Result<Option<X11XkbMapObservation>, X11Error> {
        let Some(ver) = self.native_extension_version(X11NativeExtension::Xkb)? else { return Ok(None); };
        let mut b = request(ver.opcode, XKB_GET_MAP_OPCODE, XKB_GET_MAP_BYTES);
        put_u16s(&mut b, &[XKB_CORE_KEYBOARD, XKB_GET_MAP_COMPONENTS, 0]);
        b.extend([0; XKB_MAP_HEAD_RANGE_BYTES]);
        put_u16(&mut b, u16::MAX);
        b.extend([0; XKB_MAP_TAIL_RANGE_BYTES]);
        put_u16(&mut b, 0);
        let token = self.send(&b)?;
        let mapping = self.await_core_reply(token)?;
        let mut b = request(ver.opcode, XKB_GET_NAMES_OPCODE, XKB_GET_NAMES_BYTES);
        put_u16s(&mut b, &[XKB_CORE_KEYBOARD, 0]);
        put_u32(&mut b, XKB_VIRTUAL_MODIFIER_NAMES);
        let token = self.send(&b)?;
        let names = self.await_core_reply(token)?;
        let mut virtual_role_atoms = [None; 3];
        for (i, name) in [b"Meta".as_slice(), b"Super", b"Hyper"].into_iter().enumerate() {
            virtual_role_atoms[i] = self.intern_atom(&X11AtomName::new(name.to_vec())?, true)?;
        }
        let mut b = request(ver.opcode, XKB_GET_CONTROLS_OPCODE, RESOURCE_REQUEST_BYTES);
        put_u16s(&mut b, &[XKB_CORE_KEYBOARD, 0]);
        let token = self.send(&b)?;
        let controls = self.await_core_reply(token)?;
        if controls.header.len() + controls.additional.len() != XKB_CONTROLS_REPLY_BYTES {
            return Err(err_invalid("XKB controls reply extent"));
        }
        let num_groups = controls.header[XKB_CONTROLS_NUM_GROUPS_OFFSET];
        if num_groups > XKB_MAXIMUM_GROUPS { return Err(err_invalid("XKB controls group count")); }
        let state = self.native_xkb_state(ver.opcode)?;
        if num_groups != 0 && state.group >= num_groups { return Err(err_invalid("XKB state group outside controls")); }
        Ok(Some(X11XkbMapObservation { mapping, names, state, num_groups, virtual_role_atoms }))
    }

    fn native_startup_complete(&mut self, identifier: String) -> Result<(), X11Error> {
        if identifier.contains('\0') { return Err(err_invalid("startup notification identifier")); }
        let mut message = b"remove: ID=\"".to_vec();
        for &byte in identifier.as_bytes() {
            if matches!(byte, b'\\' | b'"' | b' ') { message.push(b'\\'); }
            message.push(byte);
        }
        message.extend([b'"', 0]);
        let (begin, cont) = (self.resolve_atom(b"_NET_STARTUP_INFO_BEGIN")?, self.resolve_atom(b"_NET_STARTUP_INFO")?);
        let (sender, create) = self.create_window(X11WindowGeometry { x: 0, y: 0, width: 1, height: 1 }, X11EventMask(0))?;
        let mut sent = vec![create];
        let mut result = Ok(());
        let root = self.screen().root;
        for (index, chunk) in message.chunks(CLIENT_MESSAGE_BYTES).enumerate() {
            match self.send_event_packet(0, root, STARTUP_BROADCAST_MASK, |b| {
                b.extend([EVENT_CLIENT_MESSAGE, PROPERTY_FORMAT_BYTES, 0, 0]);
                put_u32s(b, &[sender.id, if index == 0 { begin.id } else { cont.id }]);
                b.extend_from_slice(chunk);
            }) {
                Ok(req) => sent.push(req),
                Err(e) => { result = Err(e); break; }
            }
        }
        sent.push(self.destroy_window(sender)?);
        result?;
        self.confirm(&sent)
    }
}

const STARTUP_BROADCAST_MASK: u32 = 1 << 22;
const CORE_GRAB_POINTER_OPCODE: u8 = 26;
const CORE_GRAB_KEYBOARD_OPCODE: u8 = 31;
const CORE_GRAB_ASYNCHRONOUS: u8 = 1;
const CORE_POINTER_GRAB_BYTES: usize = WORD_BYTES * 6;
const CORE_KEYBOARD_GRAB_BYTES: usize = WORD_BYTES * 4;
const CORE_POINTER_GRAB_EVENT_MASK: u16 = 0x3ffc;
const CORE_GRAB_REPLY_STATUS: usize = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11CoreGrabStatus { Success, AlreadyGrabbed, InvalidTime, NotViewable, Frozen }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11CoreGrabObservation {
    pub window: X11Window, pub pointer: bool, pub status: X11CoreGrabStatus, pub request: X11Request,
}

fn decode_core_grab_status(status: u8) -> Result<X11CoreGrabStatus, X11Error> {
    match status {
        0 => Ok(X11CoreGrabStatus::Success), 1 => Ok(X11CoreGrabStatus::AlreadyGrabbed),
        2 => Ok(X11CoreGrabStatus::InvalidTime), 3 => Ok(X11CoreGrabStatus::NotViewable),
        4 => Ok(X11CoreGrabStatus::Frozen),
        _ => Err(err_invalid("native grab status")),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11MotionTimeCoord { pub time: u32, pub x: i16, pub y: i16 }

#[derive(Debug)]
pub struct X11MotionHistoryObservation { pub window: X11PeerWindow, pub request: X11Request, pub events: Vec<X11MotionTimeCoord> }

const CORE_GRAB_SERVER_OPCODE: u8 = 36;
const CORE_UNGRAB_SERVER_OPCODE: u8 = 37;
const XKB_SELECT_EVENTS_OPCODE: u8 = 1;
const XKB_PER_CLIENT_FLAGS_OPCODE: u8 = 21;
const XKB_PER_CLIENT_FLAGS_BYTES: usize = WORD_BYTES * 7;
const XKB_DETECTABLE_AUTOREPEAT: u32 = 1;
const XKB_SELECT_EVENTS_BYTES: usize = WORD_BYTES * 5;
const XKB_EVENT_NEW_KEYBOARD: u8 = 0;
const XKB_EVENT_MAP: u8 = 1;
const XKB_EVENT_STATE: u8 = 2;
const XKB_SELECTED_EVENTS: u16 = (1 << XKB_EVENT_NEW_KEYBOARD) | (1 << XKB_EVENT_MAP) | (1 << XKB_EVENT_STATE);
const XKB_ALL_MAP_PARTS: u16 = 0x00ff;
const XKB_ALL_STATE_PARTS: u16 = 0x3fff;
const XKB_SELECTED_STATE_PARTS: u16 = (1 << 0) | (1 << 4);
const XKB_FIRST_EXTENSION_EVENT: u8 = 64;
const XKB_NEW_KEYBOARD_RANGE_AND_REQUEST_BYTES: usize = 6;
const XKB_STATE_GROUP_COMPAT_AND_BUTTON_BYTES: usize = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11XkbEvent {
    pub event_base: u8, pub time_ms: u32, pub device: u8,
    pub notification: X11XkbNotification, pub bytes: [u8; SERVER_PACKET_BYTES],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11XkbNotification {
    NewKeyboard { old_device: u8, changed: u16 },
    Map { changed: u16 },
    State { modifiers: u8, base_modifiers: u8, latched_modifiers: u8, locked_modifiers: u8, group: u8, changed: u16 },
}

impl X11Connection {
    fn native_core_grab(&mut self, window: X11Window, owner_events: bool, pointer: Option<(u16, Option<X11Window>)>, time: X11FocusTime) -> Result<X11CoreGrabObservation, X11Error> {
        self.native_core_grab_with_cursor(window, owner_events, pointer, time, 0)
    }

    fn native_core_grab_with_cursor(
        &mut self, window: X11Window, owner_events: bool, pointer: Option<(u16, Option<X11Window>)>, time: X11FocusTime, cursor: u32,
    ) -> Result<X11CoreGrabObservation, X11Error> {
        self.check_window(window)?;
        let (op, len) = if pointer.is_some() { (CORE_GRAB_POINTER_OPCODE, CORE_POINTER_GRAB_BYTES) } else { (CORE_GRAB_KEYBOARD_OPCODE, CORE_KEYBOARD_GRAB_BYTES) };
        let mut bytes = request(op, u8::from(owner_events), len);
        put_u32(&mut bytes, window.id);
        if let Some((events, confine)) = pointer {
            if events & !CORE_POINTER_GRAB_EVENT_MASK != 0 { return Err(err_invalid("core pointer grab events")); }
            if let Some(c) = confine { self.check_window(c)?; }
            put_u16(&mut bytes, events);
            bytes.extend([CORE_GRAB_ASYNCHRONOUS; 2]);
            put_u32s(&mut bytes, &[confine.map_or(0, |w| w.id), cursor, time.value]);
        } else {
            put_u32(&mut bytes, time.value);
            bytes.extend([CORE_GRAB_ASYNCHRONOUS, CORE_GRAB_ASYNCHRONOUS, 0, 0]);
        }
        let token = self.send(&bytes)?;
        let reply = self.await_core_reply(token)?;
        if !reply.additional.is_empty() { return Err(err_invalid("core grab reply extent")); }
        let status = decode_core_grab_status(reply.header[CORE_GRAB_REPLY_STATUS])?;
        if status == X11CoreGrabStatus::Success { self.supersede_drag_grab(pointer.is_some()); }
        Ok(X11CoreGrabObservation { window, pointer: pointer.is_some(), status, request: token })
    }

    pub(crate) fn query_motion_history(&mut self, window: X11PeerWindow, start: u32, stop: u32) -> Result<X11MotionHistoryObservation, X11Error> {
        self.check_peer(window)?;
        let req = self.send_words(CORE_GET_MOTION_EVENTS_OPCODE, 0, &[window.id, start, stop])?;
        let reply = self.await_core_reply(req)?;
        let mut h = Cursor::new(&reply.header);
        h.skip(CORE_REPLY_DATA_OFFSET)?;
        let count = h.u32()? as usize;
        if count.checked_mul(CORE_TIME_COORD_BYTES) != Some(reply.additional.len()) {
            return self.close_with(err_invalid("motion history reply"));
        }
        let mut coords = Cursor::new(&reply.additional);
        let events = (0..count).map(|_| Ok(X11MotionTimeCoord { time: coords.u32()?, x: coords.i16()?, y: coords.i16()? }))
            .collect::<Result<_, X11Error>>()?;
        Ok(X11MotionHistoryObservation { window, request: req, events })
    }

    pub(crate) fn store_clipboard(&mut self, window: X11Window, time: u32, targets: &[X11AtomName]) -> Result<bool, X11Error> {
        self.check_window(window)?;
        let (manager, save) = (self.resolve_atom(b"CLIPBOARD_MANAGER")?, self.resolve_atom(b"SAVE_TARGETS")?);
        if self.get_selection_owner(manager)?.window.is_none() { return Ok(false); }
        let mut property = None;
        if !targets.is_empty() {
            let selection = self.resolve_atom(b"GDK_SELECTION")?;
            let ids = targets.iter().map(|n| Ok(self.resolve_atom(n.as_bytes())?.id)).collect::<Result<Vec<_>, X11Error>>()?;
            let values = X11PropertyData::from_words(ids)?;
            self.change_property(window, selection, self.predefined(PREDEFINED_ATOM), &values)?;
            property = Some(selection);
        }
        self.convert_selection(window, manager, save, property, time)?;
        Ok(true)
    }

    pub(crate) fn pointer_window_snapshot(&mut self, screen: usize) -> Result<Vec<X11PointerObservation>, X11Error> {
        let selected_root = self.desktop_root(screen)?;
        let grab = self.send(&request(CORE_GRAB_SERVER_OPCODE, 0, WORD_BYTES))?;
        let mut observations = Vec::new();
        let result = (|| {
            let initial = self.query_window_pointer(selected_root)?;
            observations.push(initial);
            let mut next = if initial.root == selected_root { initial.child } else { Some(initial.root) };
            while let Some(win) = next {
                if observations.iter().skip(1).any(|s| s.window == win) {
                    return Err(err_invalid("pointer window ancestry cycle"));
                }
                let obs = self.query_window_pointer(win)?;
                observations.push(obs);
                if !obs.same_screen || obs.root != initial.root || obs.root_x != initial.root_x || obs.root_y != initial.root_y {
                    return Err(err_invalid("pointer moved during window query"));
                }
                next = obs.child;
            }
            Ok(())
        })();
        let ungrab = self.send(&request(CORE_UNGRAB_SERVER_OPCODE, 0, WORD_BYTES))?;
        result?;
        self.confirm(&[grab, ungrab])?;
        Ok(observations)
    }

    fn native_xkb_select_events(&mut self) -> Result<bool, X11Error> {
        let Some(ver) = self.native_extension_version(X11NativeExtension::Xkb)? else { return Ok(false); };
        let mut b = request(ver.opcode, XKB_SELECT_EVENTS_OPCODE, XKB_SELECT_EVENTS_BYTES);
        put_u16s(&mut b, &[
            XKB_CORE_KEYBOARD, XKB_SELECTED_EVENTS, 0,
            (1 << XKB_EVENT_NEW_KEYBOARD) | (1 << XKB_EVENT_MAP),
            XKB_ALL_MAP_PARTS, XKB_ALL_MAP_PARTS, XKB_ALL_STATE_PARTS, XKB_SELECTED_STATE_PARTS,
        ]);
        let token = self.send(&b)?;
        self.confirm(&[token])?;
        Ok(true)
    }

    fn native_xkb_detectable_autorepeat(&mut self) -> Result<bool, X11Error> {
        let Some(ver) = self.native_extension_version(X11NativeExtension::Xkb)? else { return Ok(false); };
        let mut b = request(ver.opcode, XKB_PER_CLIENT_FLAGS_OPCODE, XKB_PER_CLIENT_FLAGS_BYTES);
        put_u16s(&mut b, &[XKB_CORE_KEYBOARD, 0]);
        put_u32s(&mut b, &[XKB_DETECTABLE_AUTOREPEAT, XKB_DETECTABLE_AUTOREPEAT, 0, 0, 0]);
        let token = self.send(&b)?;
        let reply = self.await_core_reply(token)?;
        let mut f = Cursor::new(&reply.header);
        f.skip(CORE_REPLY_DATA_OFFSET)?;
        Ok(f.u32()? & f.u32()? & XKB_DETECTABLE_AUTOREPEAT != 0)
    }

    fn classify_selection_owner_change(&self, event: &mut X11Event) -> Result<(), X11Error> {
        let X11EventKind::Opaque { event_type, bytes } = &event.kind else { return Ok(()); };
        if self.xfixes_event_base.and_then(|b| b.checked_add(XFIXES_SELECTION_NOTIFY_EVENT)) != Some(*event_type) {
            return Ok(());
        }
        let mut f = Cursor::new(bytes);
        let (_, reason, _) = (f.u8()?, f.u8()?, f.u16()?);
        let window = self.peer_window(f.u32()?)?;
        let owner = self.opt_peer(f.u32()?)?;
        let selection = self.observed_atom(f.u32()?)?;
        let (time_ms, selection_time_ms) = (f.u32()?, f.u32()?);
        event.kind = X11EventKind::SelectionOwnerChanged(X11SelectionOwnerChange {
            window, owner, selection, reason, time_ms, selection_time_ms,
        });
        Ok(())
    }

    fn classify_xkb_event(&self, event: &mut X11Event) -> Result<(), X11Error> {
        let X11EventKind::Opaque { event_type, bytes } = &event.kind else { return Ok(()); };
        if self.xkb_event_base != Some(*event_type) { return Ok(()); }
        let bytes = *bytes;
        let mut f = Cursor::new(&bytes);
        let (_, subtype, _) = (f.u8()?, f.u8()?, f.u16()?);
        let (time_ms, device) = (f.u32()?, f.u8()?);
        let notification = match subtype {
            XKB_EVENT_NEW_KEYBOARD => {
                let old_device = f.u8()?;
                f.skip(XKB_NEW_KEYBOARD_RANGE_AND_REQUEST_BYTES)?;
                X11XkbNotification::NewKeyboard { old_device, changed: f.u16()? }
            }
            XKB_EVENT_MAP => { let _ = f.u8()?; X11XkbNotification::Map { changed: f.u16()? } }
            XKB_EVENT_STATE => {
                let (modifiers, base_modifiers, latched_modifiers, locked_modifiers, group) = (f.u8()?, f.u8()?, f.u8()?, f.u8()?, f.u8()?);
                if group >= XKB_MAXIMUM_GROUPS { return Err(err_invalid("XKB event effective group")); }
                f.skip(XKB_STATE_GROUP_COMPAT_AND_BUTTON_BYTES)?;
                X11XkbNotification::State { modifiers, base_modifiers, latched_modifiers, locked_modifiers, group, changed: f.u16()? }
            }
            _ => return Ok(()),
        };
        event.kind = X11EventKind::Xkb(X11XkbEvent { event_base: bytes[0] & EVENT_TYPE_MASK, time_ms, device, notification, bytes });
        Ok(())
    }
}
