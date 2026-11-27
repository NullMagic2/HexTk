//! Module: hex_toolkit.tests.verify_v03_xembed.harness
//! Purpose: Open isolated native X sessions and pump their events for the XEMBED scenarios.
//! Created: 2026-11-13
//! Architecture: A session pairs one display connection with its own window environment and
//! event runtime on a shared main context, so two sessions behave as two X clients.

use hex_toolkit::context::{EventRuntime, MainContext, MainLoop};
use hex_toolkit::gdk_desktop::{GdkNativeDisplay, GdkNativeDisplayManager};
use hex_toolkit::window_group::{WindowEnvironment, WindowNativeServices};
use std::time::{Duration, Instant};

pub const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
pub const POLL_TIMEOUT: Duration = Duration::from_millis(500);
pub const SETTLE: Duration = Duration::from_millis(300);
pub const WAIT: Duration = Duration::from_secs(3);
const PUMP_PAUSE: Duration = Duration::from_millis(5);

/// One X client: a display connection, its environment and the runtime dispatching its events.
pub struct XSession {
    pub context: MainContext,
    pub main_loop: MainLoop,
    pub manager: GdkNativeDisplayManager,
    pub display: GdkNativeDisplay,
    pub environment: WindowEnvironment,
    pub events: EventRuntime,
}

impl XSession {
    pub fn open(context: &MainContext) -> Self {
        let manager = GdkNativeDisplayManager::new();
        let name = std::env::var("DISPLAY").expect("xvfb-run sets DISPLAY");
        let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
        let display = context
            .wait_future(
                manager.open_display(&name, cookie, OPEN_TIMEOUT),
                OPEN_TIMEOUT,
            )
            .expect("display open finished")
            .expect("Xvfb display opened");
        let main_loop = MainLoop::new(context.clone());
        let events = EventRuntime::with_main_loop(main_loop.clone());
        let environment = WindowEnvironment::new();
        environment.set_native_services(Some(WindowNativeServices {
            displays: manager.clone(),
            events: events.clone(),
        }));
        Self {
            context: context.clone(),
            main_loop,
            manager,
            display,
            environment,
            events,
        }
    }

    /// Translates and dispatches every event the server has delivered so far.
    pub fn dispatch_pending(&self) {
        loop {
            let event = self
                .context
                .wait_future(self.manager.event_get(), POLL_TIMEOUT);
            match event {
                Ok(Ok(Some(event))) => {
                    let _ = self
                        .events
                        .main_do_native_event(&self.display.identity(), &event);
                }
                _ => return,
            }
        }
    }

    pub fn sync(&self) {
        let _ = self.context.wait_future(self.display.sync(), POLL_TIMEOUT);
    }

    pub fn run<F: std::future::Future>(&self, future: F) -> F::Output {
        self.context
            .wait_future(future, WAIT)
            .expect("future finished before the deadline")
    }
}

/// Pumps tasks and events of all sessions until the predicate holds or the timeout passes.
pub fn pump_until(sessions: &[&XSession], timeout: Duration, predicate: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        for session in sessions {
            session.sync();
            session.dispatch_pending();
            let _ = session.main_loop.main_iteration_do(false);
        }
        if predicate() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(PUMP_PAUSE);
    }
}

/// Pumps all sessions for a fixed settling period.
pub fn settle(sessions: &[&XSession]) {
    pump_until(sessions, SETTLE, || false);
}

/// Runs an X client tool against the Xvfb display and returns its standard output.
pub fn x_tool(program: &str, arguments: &[&str]) -> String {
    let output = std::process::Command::new(program)
        .args(arguments)
        .output()
        .expect("X tool runs");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The parent window ID xwininfo reports for a window.
pub fn x_parent(window: u32) -> Option<u32> {
    let tree = x_tool("xwininfo", &["-tree", "-id", &window.to_string()]);
    let line = tree
        .lines()
        .find(|line| line.contains("Parent window id:"))?;
    let hex = line.split("0x").nth(1)?.split_whitespace().next()?;
    u32::from_str_radix(hex, 16).ok()
}
