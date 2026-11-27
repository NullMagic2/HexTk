//! Module: hex_toolkit.tests.verify_gdk.g04.support
//! Purpose: Shared helpers of the gdk-g04 batch: a software-only GL sandbox that reruns one test
//! of this binary in bubblewrap, shown and painted windows, and pixel reads.
//! Created: 2026-11-21
//! Architecture: A GL test runs twice. The outer run starts the fake server and reruns the same
//! test (--exact) in a bwrap sandbox whose /dev holds no GPU nodes, with Mesa forced to llvmpipe
//! through the surfaceless EGL platform; the inner run (marked by GL_CHILD_DISPLAY) does the GL
//! work on that server. The outer run waits a bounded time, kills on overrun and reports output.

use crate::fakes::{FakeSession, FakeX, FakeXOptions};
use crate::gdk_g02_support::pump_until;
use hex_toolkit::GdkWindow;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_cairo::pixbuf_get_from_window;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::surface::RgbaPixel;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Names the fake display for the sandboxed rerun; its presence marks the inner run.
pub const GL_CHILD_DISPLAY: &str = "HEXTK_G04_GL_DISPLAY";
const GL_CHILD_TIMEOUT: Duration = Duration::from_secs(90);
const CHILD_POLL: Duration = Duration::from_millis(20);
const REPORT_TAIL_LINES: usize = 40;
const SANDBOX: &str = "bwrap";
const MESA_VENDOR: &str = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
/// Environment of the inner run: software Mesa only, one rasterizer thread, no shader cache.
const SOFTWARE_GL_ENVIRONMENT: [(&str, &str); 6] = [
    ("LIBGL_ALWAYS_SOFTWARE", "1"),
    ("GALLIUM_DRIVER", "llvmpipe"),
    ("LP_NUM_THREADS", "1"),
    ("EGL_PLATFORM", "surfaceless"),
    ("__EGL_VENDOR_LIBRARY_FILENAMES", MESA_VENDOR),
    ("MESA_SHADER_CACHE_DISABLE", "true"),
];
/// Sandbox arguments: the host tree, a fresh /dev without GPU nodes and hidden device classes.
const SANDBOX_ARGUMENTS: [&str; 12] = [
    "--dev-bind",
    "/",
    "/",
    "--dev",
    "/dev",
    "--tmpfs",
    "/sys/class/drm",
    "--tmpfs",
    "/sys/bus/pci",
    "--tmpfs",
    "/run/udev",
    "--die-with-parent",
];

/// Runs the body in the software GL sandbox on a fake server with the given options; the test
/// name is the full "module::test" name of the calling test.
pub fn in_gl_sandbox(test: &str, options: FakeXOptions, body: impl FnOnce(&FakeSession)) {
    if let Some(display) = std::env::var_os(GL_CHILD_DISPLAY) {
        let session = FakeSession::open_name(display.to_str().expect("display name"));
        body(&session);
        return;
    }
    let fake = FakeX::start(options);
    let executable = std::env::current_exe().expect("test executable");
    let mut command = Command::new(SANDBOX);
    command
        .args(SANDBOX_ARGUMENTS)
        .arg(executable)
        .args(["--exact", test, "--test-threads=1"])
        .env(GL_CHILD_DISPLAY, fake.name())
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .envs(SOFTWARE_GL_ENVIRONMENT)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("the GL sandbox starts");
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let readers = [
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            text
        }),
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        }),
    ];
    let deadline = Instant::now() + GL_CHILD_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the GL sandbox is waitable") {
            break Some(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(CHILD_POLL);
    };
    let output: Vec<String> = readers
        .into_iter()
        .map(|reader| reader.join().unwrap_or_default())
        .collect();
    let text = output.join("\n");
    let tail: Vec<&str> = text.lines().rev().take(REPORT_TAIL_LINES).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    let report = tail.join("\n");
    let status = status.unwrap_or_else(|| panic!("the GL sandbox overran:\n{report}"));
    assert!(status.success(), "the sandboxed GL test failed:\n{report}");
    assert!(
        output[0].contains("1 passed"),
        "the sandbox ran exactly this test:\n{report}"
    );
    drop(fake);
}

/// A shown toplevel that the server reports viewable, with an opaque background colour.
pub fn shown_window(session: &FakeSession, width: i32, height: i32) -> GdkWindow {
    let window = crate::gdk_g02_support::shown_toplevel(session, 0, 0, width, height);
    session.run(session.display.sync()).unwrap();
    window
}

/// Reads one window pixel from the server as RGBA bytes, after a render sync.
pub fn window_pixel(session: &FakeSession, window: &GdkWindow, x: i32, y: i32) -> RgbaPixel {
    session.run(window.sync_rendering()).expect("render sync");
    let image = session
        .run(pixbuf_get_from_window(window, x, y, 1, 1, RgbProfile::Srgb))
        .expect("window pixels read back");
    image.surface().pixel(0, 0).expect("one pixel")
}

/// Waits until the server shows the given pixel at a window position.
pub fn wait_for_pixel(
    session: &FakeSession,
    window: &GdkWindow,
    x: i32,
    y: i32,
    expected: RgbaPixel,
) -> bool {
    pump_until(session, || window_pixel(session, window, x, y) == expected)
}

pub fn rect(x: i64, y: i64, width: u32, height: u32) -> PixelRect {
    PixelRect::new(x, y, width, height).expect("rectangle")
}
