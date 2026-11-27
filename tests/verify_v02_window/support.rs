//! Module: hex_toolkit.tests.verify_v02_window.support
//! Purpose: Share the Xvfb display fixture, main-loop pumping and xprop probes.
//! Created: 2026-11-13
//! Architecture: Opens DISPLAY (set only by xvfb-run) with its XAUTHORITY cookie, installs it as
//! the window environment's native services and reads server state with the xprop tool.

use hex_toolkit::{
    EventRuntime, GdkNativeDisplay, GdkNativeDisplayManager, MainContext, Window,
    WindowEnvironment, WindowNativeServices,
};
use std::process::Command;
use std::time::{Duration, Instant};

pub const NATIVE_TIMEOUT: Duration = Duration::from_secs(5);
pub const PUMP_STEP: Duration = Duration::from_millis(5);

/// Owns the opened display and its manager for the whole test, so windows keep their screen.
pub struct NativeFixture {
    _manager: GdkNativeDisplayManager,
    _display: GdkNativeDisplay,
    pub context: MainContext,
    pub environment: WindowEnvironment,
}

impl NativeFixture {
    pub fn open() -> Self {
        let manager = GdkNativeDisplayManager::new();
        let context = MainContext::new();
        let name = std::env::var("DISPLAY").expect("xvfb-run sets DISPLAY");
        let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
        let display = context
            .wait_future(
                manager.open_display(&name, cookie, NATIVE_TIMEOUT),
                NATIVE_TIMEOUT,
            )
            .expect("display opening finishes")
            .expect("Xvfb display opens");
        let environment = WindowEnvironment::new();
        environment.set_native_services(Some(WindowNativeServices {
            displays: manager.clone(),
            events: EventRuntime::new(context.clone()),
        }));
        Self {
            _manager: manager,
            _display: display,
            context,
            environment,
        }
    }

    pub fn window(&self) -> Window {
        Window::with_environment(&self.environment).expect("window joins environment")
    }

    /// Iterates the main context until the condition holds or the timeout passes.
    pub fn pump_until(&self, mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + NATIVE_TIMEOUT;
        loop {
            let _ = self.context.iteration();
            if condition() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(PUMP_STEP);
        }
    }
}

pub fn xid(window: &Window) -> Option<u32> {
    window
        .widget()
        .get_window()
        .map(|native| native.native_window().id())
}

/// The xprop output for one property of a native window, trimmed.
pub fn xprop(id: u32, property: &str) -> String {
    let output = Command::new("xprop")
        .arg("-id")
        .arg(format!("{id:#x}"))
        .arg(property)
        .output()
        .expect("xprop runs");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

pub fn map_state(id: u32) -> String {
    let output = Command::new("xwininfo")
        .arg("-id")
        .arg(format!("{id:#x}"))
        .output()
        .expect("xwininfo runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.lines()
        .find_map(|line| line.trim().strip_prefix("Map State: ").map(str::to_owned))
        .unwrap_or_default()
}
