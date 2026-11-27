//! Module: hex_toolkit.tests.verify_v05_dnd.fixture
//! Purpose: Open independent native displays and drive futures with bounded waits.
//! Created: 2026-11-13
//! Architecture: Every peer gets its own display manager, X connection and main context so
//! selection traffic crosses the X server exactly as between two applications. A peer that must
//! keep serving while another one waits lives on its own thread and pumps its context there.

use hex_toolkit::context::MainContext;
use hex_toolkit::gdk_desktop::{GdkNativeDisplay, GdkNativeDisplayManager};
use hex_toolkit::x11::{X11AtomName, X11Connection, X11Display};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Upper bound for one native round trip or selection transfer in a test.
pub const WAIT: Duration = Duration::from_secs(10);

/// Pause between main-context turns of a serving peer.
const SERVE_INTERVAL: Duration = Duration::from_millis(2);

/// One simulated application: its own main context and native display connection. The
/// manager stays alive with the peer because it owns the display's event queues.
pub struct Peer {
    pub context: MainContext,
    _manager: GdkNativeDisplayManager,
    pub display: GdkNativeDisplay,
}

impl Peer {
    pub fn open() -> Self {
        let context = MainContext::new();
        let manager = GdkNativeDisplayManager::new();
        let name = std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY");
        let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
        let display = context
            .wait_future(manager.open_display(&name, cookie, WAIT), WAIT)
            .expect("open within timeout")
            .expect("native display opens");
        Self {
            context,
            _manager: manager,
            display,
        }
    }

    pub fn wait<F: Future>(&self, future: F) -> F::Output {
        self.context
            .wait_future(future, WAIT)
            .expect("future completes within timeout")
    }

    /// Runs main-context turns until stop is raised or the serving deadline passes, so this
    /// peer answers selection requests coming from other connections.
    pub fn serve_until(&self, stop: &AtomicBool, deadline: Duration) {
        let start = Instant::now();
        while !stop.load(Ordering::Acquire) && start.elapsed() < deadline {
            self.context.iteration().expect("serving iteration");
            std::thread::sleep(SERVE_INTERVAL);
        }
    }
}

/// Pause between selection-owner queries while waiting for an owner to go away.
const OWNER_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Polls on a fresh connection until the selection has no owner (false after WAIT); an ended
/// peer thread still owns it until its selection worker's next pump.
pub fn wait_selection_unowned(selection: &str) -> bool {
    let name = std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY");
    let address = X11Display::parse(&name).expect("display name parses");
    let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
    let mut connection =
        X11Connection::connect(address, cookie.as_ref(), WAIT).expect("raw connection");
    let atom_name = X11AtomName::new(selection.as_bytes().to_vec()).expect("atom name");
    let atom = connection
        .intern_atom(&atom_name, false)
        .expect("intern selection")
        .expect("atom exists");
    let start = Instant::now();
    while start.elapsed() < WAIT {
        let owner = connection.get_selection_owner(atom).expect("owner query");
        if owner.window.is_none() {
            return true;
        }
        std::thread::sleep(OWNER_POLL_INTERVAL);
    }
    false
}

/// Stop flag shared between a serving peer thread and the test thread.
pub fn stop_flag() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
