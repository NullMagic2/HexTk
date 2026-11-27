//! Module: hex_toolkit.tests.verify_v01_input.harness
//! Purpose: Open real X displays, drive async GDK operations and synthesize XTEST input.
//! Created: 2026-11-13
//! Architecture: Test-only helpers shared by the v01 scenarios. The display comes only from
//! the xvfb-run environment (DISPLAY and XAUTHORITY); input goes through xdotool (XTEST).

use hex_toolkit::gdk_desktop::{GdkNativeDisplay, GdkNativeDisplayManager};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventMask, GdkEventQueues, GdkEventType};
use hex_toolkit::gdk_window::{GdkNativeWindowType, GdkWindowAttr};
use hex_toolkit::{GdkWindow, GdkWindowDisplay};
use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;
use std::time::{Duration, Instant};

/// Upper bound for one async native operation before the test fails instead of hanging.
pub const OPERATION_TIMEOUT: Duration = Duration::from_secs(10);

/// Socket timeout handed to the X11 connection handshake.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long event pumps wait for the server to deliver an expected event.
pub const EVENT_TIMEOUT: Duration = Duration::from_secs(5);

/// Pause between empty event polls.
const POLL_INTERVAL: Duration = Duration::from_millis(5);

struct ThreadWake(Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls a future on this thread, parking between wakes; panics after OPERATION_TIMEOUT.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    let deadline = Instant::now() + OPERATION_TIMEOUT;
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        let now = Instant::now();
        assert!(now < deadline, "async native operation timed out");
        std::thread::park_timeout(deadline - now);
    }
}

/// One opened native display with its window registry and GDK event queues.
pub struct Session {
    pub manager: GdkNativeDisplayManager,
    pub display: GdkNativeDisplay,
    pub windows: GdkWindowDisplay,
    pub queues: GdkEventQueues,
}

impl Session {
    pub fn open() -> Self {
        let manager = GdkNativeDisplayManager::new();
        let name = std::env::var("DISPLAY").expect("xvfb-run sets DISPLAY");
        let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
        let display = block_on(manager.open_display(&name, cookie, CONNECT_TIMEOUT))
            .expect("open the Xvfb display");
        let windows = GdkWindowDisplay::from_native(&display).expect("native window registry");
        let queues = manager.event_queues();
        Self {
            manager,
            display,
            windows,
            queues,
        }
    }

    /// A toplevel at (x, y) with the given size and logical event mask.
    pub fn toplevel(
        &self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        mask: GdkEventMask,
    ) -> GdkWindow {
        let attributes = GdkWindowAttr {
            x: Some(x),
            y: Some(y),
            width,
            height,
            event_mask: mask,
            window_type: GdkNativeWindowType::Toplevel,
            ..GdkWindowAttr::default()
        };
        block_on(GdkWindow::new(&self.windows, None, &attributes)).expect("create toplevel")
    }

    /// Maps the window and waits until its Map GdkEvent is delivered.
    pub fn show_and_wait(&self, window: &GdkWindow) -> Vec<GdkEvent> {
        block_on(window.show()).expect("show window");
        self.wait_for(|event| is_for(event, window) && event.get_event_type() == GdkEventType::Map)
    }

    /// Pumps GDK events until one satisfies the predicate; returns every event seen, in order.
    pub fn wait_for(&self, mut predicate: impl FnMut(&GdkEvent) -> bool) -> Vec<GdkEvent> {
        let deadline = Instant::now() + EVENT_TIMEOUT;
        let mut seen = Vec::new();
        loop {
            assert!(
                Instant::now() < deadline,
                "expected event not delivered; saw {:?}",
                seen.iter()
                    .map(GdkEvent::get_event_type)
                    .collect::<Vec<_>>()
            );
            match self.queues.get().expect("event queue") {
                Some(event) => {
                    let done = predicate(&event);
                    seen.push(event);
                    if done {
                        return seen;
                    }
                }
                None => std::thread::sleep(POLL_INTERVAL),
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.windows.close();
        self.display.close();
    }
}

/// True when the event's window is the given native window.
pub fn is_for(event: &GdkEvent, window: &GdkWindow) -> bool {
    event
        .get_window()
        .is_some_and(|identity| identity.native_id() == u64::from(window.native_window().id()))
}

/// Runs xdotool (XTEST) against the xvfb-run display and asserts it succeeded.
pub fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool");
    assert!(status.success(), "xdotool {arguments:?} failed");
}
