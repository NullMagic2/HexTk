//! Module: hex_toolkit.tests.verify_hex.h04b.support
//! Purpose: Share round-two GPU helpers: lavapipe and descriptor guards, thread census, bounded
//! polling, a libxcb window on the runner's Xvfb for native window presentation and readback.
//! Created: 2026-11-25
//! Architecture: Builds on the round-one kit (scenes, ICC profiles, lavapipe selection). The X
//! window exists only because VK_KHR_xcb_surface needs a real libxcb connection; it is loaded
//! with libloading, refuses to run unless DISPLAY names a running Xvfb, and reads pixels back with
//! GetImage. Descriptor guards prove no /dev/dri node is ever open in this process.

#![allow(unsafe_code)]

pub use crate::hex_h04_support::*;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vulkan::presentation::{PresentationNativeWindow, PresentationSelection};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void};
use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const POLL_STEP: Duration = Duration::from_millis(2);
pub const POLL_LIMIT: Duration = Duration::from_secs(5);

/// Polls a condition until it holds or the bound expires; returns the final evaluation.
pub fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + POLL_LIMIT;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(POLL_STEP);
    }
    condition()
}

fn descriptor_targets() -> Vec<std::path::PathBuf> {
    std::fs::read_dir("/proc/self/fd")
        .expect("fd table")
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
        .collect()
}

/// No descriptor points into /dev/dri or /dev/dma_heap: Vulkan stayed on lavapipe's CPU device.
/// lavapipe keeps /dev/udmabuf open while a device lives; that node is only counted.
pub fn assert_no_gpu_node() {
    for target in descriptor_targets() {
        assert!(
            !target.starts_with("/dev/dri") && !target.starts_with("/dev/dma_heap"),
            "a GPU or DMA heap node is open: {}",
            target.display()
        );
    }
}

pub fn udmabuf_descriptors() -> usize {
    descriptor_targets()
        .iter()
        .filter(|target| target.starts_with("/dev/udmabuf"))
        .count()
}

/// Live threads whose kernel name (truncated to 15 bytes) starts with the prefix.
pub fn threads_named(prefix: &str) -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("task table")
        .flatten()
        .filter_map(|task| std::fs::read_to_string(task.path().join("comm")).ok())
        .filter(|name| name.trim_end().starts_with(prefix))
        .count()
}

/// Kernel name of the recording workers ("hex-toolkit-vector-record") and of the vector queue
/// worker ("hex-toolkit-vector-render"): both truncate to this prefix.
pub const VECTOR_THREAD_PREFIX: &str = "hex-toolkit-vec";

/// Waits until the named-thread count drops back to the given level.
pub fn threads_settle_to(prefix: &str, level: usize) -> bool {
    eventually(|| threads_named(prefix) <= level)
}

pub fn selection(width: u32, height: u32) -> PresentationSelection {
    PresentationSelection {
        device_index: 0,
        display_index: 0,
        mode_index: 0,
        plane_index: 0,
        dimensions: dims(width, height),
    }
}

/// DISPLAY must name a running Xvfb (set by xvfb-run); anything else stops the test.
pub fn assert_xvfb_display() {
    let display = std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY");
    let number = display
        .split('.')
        .next()
        .and_then(|head| head.strip_prefix(':'))
        .expect("local display name");
    let wanted = format!(":{number}");
    let running = std::fs::read_dir("/proc")
        .expect("process table")
        .flatten()
        .any(|entry| {
            let Ok(command) = std::fs::read(entry.path().join("cmdline")) else {
                return false;
            };
            let arguments: Vec<&[u8]> = command.split(|byte| *byte == 0).collect();
            let program = arguments.first().copied().unwrap_or_default();
            program.ends_with(b"Xvfb")
                && arguments
                    .iter()
                    .any(|argument| *argument == wanted.as_bytes())
        });
    assert!(running, "DISPLAY {display} is not a running Xvfb");
}

#[repr(C)]
struct XcbScreen {
    root: u32,
    default_colormap: u32,
    white_pixel: u32,
    black_pixel: u32,
    current_input_masks: u32,
    width_in_pixels: u16,
    height_in_pixels: u16,
    width_in_mm: u16,
    height_in_mm: u16,
    min_installed_maps: u16,
    max_installed_maps: u16,
    root_visual: u32,
    backing_stores: u8,
    save_unders: u8,
    root_depth: u8,
    allowed_depths_len: u8,
}

#[repr(C)]
struct XcbScreenIterator {
    data: *mut XcbScreen,
    rem: c_int,
    index: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XcbCookie {
    sequence: u32,
}

#[repr(C)]
struct XcbImageReply {
    response_type: u8,
    depth: u8,
    sequence: u16,
    length: u32,
    visual: u32,
    pad: [u8; 20],
}

unsafe extern "C" {
    fn free(pointer: *mut c_void);
}

const XCB_WINDOW_CLASS_INPUT_OUTPUT: u16 = 1;
const XCB_COPY_FROM_PARENT: u8 = 0;
const XCB_CW_BACK_PIXEL: u32 = 2;
const XCB_CONFIG_WINDOW_WIDTH: u16 = 4;
const XCB_CONFIG_WINDOW_HEIGHT: u16 = 8;
const XCB_IMAGE_FORMAT_Z_PIXMAP: u8 = 2;
const ALL_PLANES: u32 = u32::MAX;
const ZPIXMAP_BYTES_PER_PIXEL: usize = 4;
/// Background the window shows before any presentation (an X pixel value, 0xRRGGBB).
pub const WINDOW_BACKGROUND: u32 = 0x00_80_80_80;

type Connect = unsafe extern "C" fn(*const c_char, *mut c_int) -> *mut c_void;
type HasError = unsafe extern "C" fn(*mut c_void) -> c_int;
type GetSetup = unsafe extern "C" fn(*mut c_void) -> *const c_void;
type RootsIterator = unsafe extern "C" fn(*const c_void) -> XcbScreenIterator;
type GenerateId = unsafe extern "C" fn(*mut c_void) -> u32;
type CreateWindow = unsafe extern "C" fn(
    *mut c_void,
    u8,
    u32,
    u32,
    i16,
    i16,
    u16,
    u16,
    u16,
    u16,
    u32,
    u32,
    *const u32,
) -> XcbCookie;
type WindowCall = unsafe extern "C" fn(*mut c_void, u32) -> XcbCookie;
type Configure = unsafe extern "C" fn(*mut c_void, u32, u16, *const u32) -> XcbCookie;
type Flush = unsafe extern "C" fn(*mut c_void) -> c_int;
type FocusRequest = unsafe extern "C" fn(*mut c_void) -> XcbCookie;
type FocusReply = unsafe extern "C" fn(*mut c_void, XcbCookie, *mut *mut c_void) -> *mut c_void;
type ImageRequest =
    unsafe extern "C" fn(*mut c_void, u8, u32, i16, i16, u16, u16, u32) -> XcbCookie;
type ImageReply =
    unsafe extern "C" fn(*mut c_void, XcbCookie, *mut *mut c_void) -> *mut XcbImageReply;
type ImageData = unsafe extern "C" fn(*const XcbImageReply) -> *mut u8;
type ImageLength = unsafe extern "C" fn(*const XcbImageReply) -> c_int;
type Disconnect = unsafe extern "C" fn(*mut c_void);

/// One mapped top-level window on the runner's Xvfb, owned through its own libxcb connection.
/// The connection pointer is kept as an address so the owner can be shared with the presenter.
pub struct XcbWindow {
    library: Library,
    connection: usize,
    window: u32,
    destroyed: std::sync::atomic::AtomicBool,
}

impl XcbWindow {
    pub fn open(width: u16, height: u16) -> Arc<Self> {
        assert_xvfb_display();
        // SAFETY: libxcb is the system X protocol library; symbols below have the declared ABI.
        let library = unsafe { Library::new("libxcb.so.1") }.expect("libxcb");
        let mut screen_number = 0;
        // SAFETY: Null display name selects DISPLAY, already proven to be the runner's Xvfb.
        let connection = unsafe {
            let connect = *library.get::<Connect>(b"xcb_connect\0").unwrap();
            connect(std::ptr::null(), &mut screen_number)
        };
        assert!(!connection.is_null());
        // SAFETY: Live connection; the setup and screen records belong to it.
        let window = unsafe {
            let has_error = *library
                .get::<HasError>(b"xcb_connection_has_error\0")
                .unwrap();
            assert_eq!(has_error(connection), 0, "Xvfb connection failed");
            let setup = (*library.get::<GetSetup>(b"xcb_get_setup\0").unwrap())(connection);
            let roots = (*library
                .get::<RootsIterator>(b"xcb_setup_roots_iterator\0")
                .unwrap())(setup);
            assert!(roots.rem >= 1 && screen_number == 0);
            let screen = &*roots.data;
            let window = (*library.get::<GenerateId>(b"xcb_generate_id\0").unwrap())(connection);
            let background = [WINDOW_BACKGROUND];
            (*library.get::<CreateWindow>(b"xcb_create_window\0").unwrap())(
                connection,
                XCB_COPY_FROM_PARENT,
                window,
                screen.root,
                0,
                0,
                width,
                height,
                0,
                XCB_WINDOW_CLASS_INPUT_OUTPUT,
                u32::from(XCB_COPY_FROM_PARENT),
                XCB_CW_BACK_PIXEL,
                background.as_ptr(),
            );
            (*library.get::<WindowCall>(b"xcb_map_window\0").unwrap())(connection, window);
            window
        };
        let owner = Self {
            library,
            connection: connection as usize,
            window,
            destroyed: std::sync::atomic::AtomicBool::new(false),
        };
        owner.round_trip();
        Arc::new(owner)
    }

    fn connection(&self) -> *mut c_void {
        self.connection as *mut c_void
    }

    /// Flushes and waits for one reply so every earlier request has been processed.
    pub fn round_trip(&self) {
        // SAFETY: Live owned connection; the reply is freed with the C allocator.
        unsafe {
            (*self.library.get::<Flush>(b"xcb_flush\0").unwrap())(self.connection());
            let request = *self
                .library
                .get::<FocusRequest>(b"xcb_get_input_focus\0")
                .unwrap();
            let reply = *self
                .library
                .get::<FocusReply>(b"xcb_get_input_focus_reply\0")
                .unwrap();
            let mut error = std::ptr::null_mut();
            let answer = reply(self.connection(), request(self.connection()), &mut error);
            free(error);
            free(answer);
        }
    }

    pub fn resize(&self, width: u16, height: u16) {
        let values = [u32::from(width), u32::from(height)];
        // SAFETY: Live owned connection and window; the value list matches the mask order.
        unsafe {
            (*self
                .library
                .get::<Configure>(b"xcb_configure_window\0")
                .unwrap())(
                self.connection(),
                self.window,
                XCB_CONFIG_WINDOW_WIDTH | XCB_CONFIG_WINDOW_HEIGHT,
                values.as_ptr(),
            );
        }
        self.round_trip();
    }

    /// Destroys the X window while the connection (and any Vulkan surface on it) stays alive.
    pub fn destroy_window(&self) {
        if self
            .destroyed
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        // SAFETY: Live owned connection; destroying the window invalidates only the X resource.
        unsafe {
            (*self
                .library
                .get::<WindowCall>(b"xcb_destroy_window\0")
                .unwrap())(self.connection(), self.window);
        }
        self.round_trip();
    }

    /// The window as a Vulkan native-window description; the presenter retains this owner.
    pub fn native(self: &Arc<Self>) -> PresentationNativeWindow {
        let connection = NonNull::new(self.connection()).expect("live connection");
        let window = NonZeroU32::new(self.window).expect("window id");
        // SAFETY: The connection is a live xcb_connection_t, the window belongs to it and the
        // Arc lifetime keeps both alive until the Vulkan surface is destroyed.
        unsafe { PresentationNativeWindow::xcb(connection, window, Arc::clone(self) as _) }
    }

    /// ZPixmap readback of the whole window as RGBA (alpha forced opaque), or None on error.
    pub fn pixels(&self, width: u16, height: u16) -> Option<Vec<RgbaPixel>> {
        self.image(self.window, width, height)
    }

    /// ZPixmap readback of any window on this Xvfb through this connection.
    pub fn image(&self, window: u32, width: u16, height: u16) -> Option<Vec<RgbaPixel>> {
        // SAFETY: Live owned connection and window; reply memory is freed after copying.
        unsafe {
            let request = *self
                .library
                .get::<ImageRequest>(b"xcb_get_image\0")
                .unwrap();
            let reply = *self
                .library
                .get::<ImageReply>(b"xcb_get_image_reply\0")
                .unwrap();
            let data = *self
                .library
                .get::<ImageData>(b"xcb_get_image_data\0")
                .unwrap();
            let length = *self
                .library
                .get::<ImageLength>(b"xcb_get_image_data_length\0")
                .unwrap();
            let cookie = request(
                self.connection(),
                XCB_IMAGE_FORMAT_Z_PIXMAP,
                window,
                0,
                0,
                width,
                height,
                ALL_PLANES,
            );
            let mut error = std::ptr::null_mut();
            let answer = reply(self.connection(), cookie, &mut error);
            if answer.is_null() {
                free(error);
                return None;
            }
            let bytes = std::slice::from_raw_parts(data(answer), length(answer) as usize);
            let expected = usize::from(width) * usize::from(height) * ZPIXMAP_BYTES_PER_PIXEL;
            let pixels = (bytes.len() >= expected).then(|| {
                bytes[..expected]
                    .chunks_exact(ZPIXMAP_BYTES_PER_PIXEL)
                    .map(|bgrx| RgbaPixel::new(bgrx[2], bgrx[1], bgrx[0], u8::MAX))
                    .collect()
            });
            free(answer.cast());
            pixels
        }
    }

    /// Polls readback until it satisfies the predicate; returns the last image seen.
    pub fn wait_pixels(
        &self,
        width: u16,
        height: u16,
        mut predicate: impl FnMut(&[RgbaPixel]) -> bool,
    ) -> Vec<RgbaPixel> {
        let mut last = Vec::new();
        eventually(|| {
            last = self.pixels(width, height).unwrap_or_default();
            !last.is_empty() && predicate(&last)
        });
        last
    }
}

impl Drop for XcbWindow {
    fn drop(&mut self) {
        self.destroy_window();
        // SAFETY: Last owner: no Vulkan surface references this connection any more.
        unsafe {
            (*self.library.get::<Flush>(b"xcb_flush\0").unwrap())(self.connection());
            (*self.library.get::<Disconnect>(b"xcb_disconnect\0").unwrap())(self.connection());
        }
    }
}

/// Every pixel equals the expected one within the tolerance.
pub fn all_close(pixels: &[RgbaPixel], expected: RgbaPixel, tolerance: u8) -> bool {
    pixels.iter().all(|pixel| {
        pixel.red.abs_diff(expected.red) <= tolerance
            && pixel.green.abs_diff(expected.green) <= tolerance
            && pixel.blue.abs_diff(expected.blue) <= tolerance
    })
}

/// RGB channels match within the tolerance; alpha is ignored (X windows have no alpha).
pub fn rgb_close(actual: &[RgbaPixel], expected: &[RgbaPixel], tolerance: u8) -> bool {
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            actual.red.abs_diff(expected.red) <= tolerance
                && actual.green.abs_diff(expected.green) <= tolerance
                && actual.blue.abs_diff(expected.blue) <= tolerance
        })
}

type OpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type DefaultScreen = unsafe extern "C" fn(*mut c_void) -> c_int;
type ScreenValue = unsafe extern "C" fn(*mut c_void, c_int) -> std::ffi::c_ulong;
type CreateSimpleWindow = unsafe extern "C" fn(
    *mut c_void,
    std::ffi::c_ulong,
    c_int,
    c_int,
    std::ffi::c_uint,
    std::ffi::c_uint,
    std::ffi::c_uint,
    std::ffi::c_ulong,
    std::ffi::c_ulong,
) -> std::ffi::c_ulong;
type DisplayWindowCall = unsafe extern "C" fn(*mut c_void, std::ffi::c_ulong) -> c_int;
type Sync = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type CloseDisplay = unsafe extern "C" fn(*mut c_void) -> c_int;

/// One mapped Xlib window on the runner's Xvfb, placed away from the origin so it never overlaps
/// the xcb test windows; readback goes through a separate xcb connection.
pub struct XlibWindow {
    library: Library,
    display: usize,
    window: std::ffi::c_ulong,
}

impl XlibWindow {
    pub const ORIGIN: i32 = 300;

    pub fn open(width: u16, height: u16) -> Arc<Self> {
        assert_xvfb_display();
        // SAFETY: libX11 is the system Xlib; symbols below have the declared ABI.
        let library = unsafe { Library::new("libX11.so.6") }.expect("libX11");
        // SAFETY: Null name selects DISPLAY, proven to be the runner's Xvfb; window calls use the
        // live display and its default screen.
        unsafe {
            let display =
                (*library.get::<OpenDisplay>(b"XOpenDisplay\0").unwrap())(std::ptr::null());
            assert!(!display.is_null(), "Xvfb display");
            let screen = (*library.get::<DefaultScreen>(b"XDefaultScreen\0").unwrap())(display);
            let root = (*library.get::<ScreenValue>(b"XRootWindow\0").unwrap())(display, screen);
            let window = (*library
                .get::<CreateSimpleWindow>(b"XCreateSimpleWindow\0")
                .unwrap())(
                display,
                root,
                Self::ORIGIN,
                Self::ORIGIN,
                u32::from(width),
                u32::from(height),
                0,
                0,
                std::ffi::c_ulong::from(WINDOW_BACKGROUND),
            );
            (*library.get::<DisplayWindowCall>(b"XMapWindow\0").unwrap())(display, window);
            (*library.get::<Sync>(b"XSync\0").unwrap())(display, 0);
            Arc::new(Self {
                library,
                display: display as usize,
                window,
            })
        }
    }

    pub fn id(&self) -> u32 {
        u32::try_from(self.window).expect("X resource ids fit 29 bits")
    }

    pub fn native(self: &Arc<Self>) -> PresentationNativeWindow {
        let display = NonNull::new(self.display as *mut c_void).expect("live display");
        let window = std::num::NonZeroUsize::new(self.window as usize).expect("window id");
        // SAFETY: The display is a live Xlib Display, the window belongs to it and the Arc
        // lifetime keeps both alive until the Vulkan surface is destroyed.
        unsafe { PresentationNativeWindow::xlib(display, window, Arc::clone(self) as _) }
    }
}

impl Drop for XlibWindow {
    fn drop(&mut self) {
        let display = self.display as *mut c_void;
        // SAFETY: Last owner: no Vulkan surface references this display any more.
        unsafe {
            (*self
                .library
                .get::<DisplayWindowCall>(b"XDestroyWindow\0")
                .unwrap())(display, self.window);
            (*self.library.get::<Sync>(b"XSync\0").unwrap())(display, 0);
            (*self
                .library
                .get::<CloseDisplay>(b"XCloseDisplay\0")
                .unwrap())(display);
        }
    }
}
