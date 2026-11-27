//! Module: hex_toolkit.tests.verify_gdk.g05.support
//! Purpose: Shared helpers of the gdk-g05 batch: a fake server managed by a real xfwm4, managed
//! toplevels, bounded waits on WM-reported state, recorded window-state events and xprop reads
//! that observe the server independently of HexTk.
//! Created: 2026-11-21
//! Architecture: WmScene owns the session, the window manager and the server, dropped in that
//! order. Every wait pumps native events through the session manager (which updates the cached
//! window state) and is bounded by WM_WAIT; nothing waits on a fixed sleep alone.

use crate::fakes::{FakeSession, FakeWm, FakeX, FakeXOptions};
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload};
use std::time::{Duration, Instant};

/// Upper bound for one window-manager reaction (map, state change, drag step).
pub const WM_WAIT: Duration = Duration::from_secs(5);
/// Quiet period used to prove that nothing more arrives.
pub const SETTLE: Duration = Duration::from_millis(250);
const STEP: Duration = Duration::from_millis(5);
const WARM_UP_STEP: Duration = Duration::from_millis(300);
/// ICCCM WM_STATE values the window manager writes.
pub const ICCCM_NORMAL: u32 = 1;
pub const ICCCM_ICONIC: u32 = 3;
/// xfwm4's default theme frame: left, right, top (title bar), bottom.
pub const FRAME: [i32; 4] = [5, 5, 29, 5];
/// The default fake screen and xfwm4's work area on it (no panels).
pub const SCREEN: (i32, i32) = (640, 480);

/// A fake server with xfwm4 managing it and a HexTk session on it.
pub struct WmScene {
    pub session: FakeSession,
    pub wm: FakeWm,
    pub fake: FakeX,
}

impl WmScene {
    pub fn start(name: &str) -> Self {
        Self::start_with(name, FakeXOptions::default())
    }

    pub fn start_with(name: &str, options: FakeXOptions) -> Self {
        Self::start_prepared(name, options, |_| {})
    }

    /// Starts the server, lets the test prepare it (monitors, root properties), then the WM.
    pub fn start_prepared(name: &str, options: FakeXOptions, prepare: impl FnOnce(&FakeX)) -> Self {
        let fake = FakeX::start(options);
        prepare(&fake);
        let wm = FakeWm::start(&fake, name);
        let session = FakeSession::open(&fake);
        let scene = Self { session, wm, fake };
        scene.warm_up_focus();
        scene
    }

    // xfwm4 announces itself before it gives new windows the focus; a throwaway window is
    // mapped until the WM activates one (bounded), then destroyed, so tests start settled.
    fn warm_up_focus(&self) {
        let s = &self.session;
        let probe = s.toplevel(0, 0, 10, 10);
        let deadline = Instant::now() + WM_WAIT;
        loop {
            s.run(probe.show()).expect("warm-up window shows");
            let mapped = wait_managed(s, &probe, ICCCM_NORMAL);
            if mapped && pump_while(s, WARM_UP_STEP, || active_window(self) == id(&probe)) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the window manager focuses new windows: {}",
                self.wm.log()
            );
            s.run(probe.hide()).expect("warm-up window hides");
            pump_while(s, WM_WAIT, || icccm_state(s, &probe) == Some(0));
        }
        s.run(probe.destroy()).expect("warm-up window is destroyed");
        assert!(pump_while(s, WM_WAIT, || active_window(self) != id(&probe)));
        while let Ok(Some(_)) = s.run(s.manager.event_get()) {}
    }

    /// xprop's text for one property of a window, read straight from the server.
    pub fn xprop(&self, window: &GdkWindow, name: &str) -> String {
        let id = window.native_window().id().to_string();
        let output = self.fake.tool("xprop", &["-id", &id, name]);
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    pub fn root_xprop(&self, name: &str) -> String {
        self.fake.root_property(name)
    }

    /// A shown toplevel the window manager has adopted (WM_STATE Normal, frame published).
    pub fn managed(&self, x: i32, y: i32, width: i32, height: i32) -> GdkWindow {
        let window = self.session.toplevel(x, y, width, height);
        self.session.run(window.show()).expect("toplevel shows");
        assert!(
            wait_managed(&self.session, &window, ICCCM_NORMAL),
            "the window manager adopts the window: {}",
            self.wm.log()
        );
        window
    }
}

/// The window's ICCCM WM_STATE as the window manager last wrote it.
pub fn icccm_state(session: &FakeSession, window: &GdkWindow) -> Option<u32> {
    session
        .run(window.get_state())
        .ok()
        .and_then(|state| state.icccm_state)
}

/// Pumps until the window manager reports the ICCCM state and the frame extents are present.
pub fn wait_managed(session: &FakeSession, window: &GdkWindow, state: u32) -> bool {
    pump_while(session, WM_WAIT, || {
        icccm_state(session, window) == Some(state)
            && session
                .run(window.read_native_property(b"_NET_FRAME_EXTENTS"))
                .is_ok_and(|reply| reply.is_some_and(|reply| reply.property_type.is_some()))
    })
}

/// Translates native events (updating cached state) until the condition holds; false after the
/// bound.
pub fn pump_while(
    session: &FakeSession,
    bound: Duration,
    mut condition: impl FnMut() -> bool,
) -> bool {
    let deadline = Instant::now() + bound;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        while let Ok(Some(_)) = session.run(session.manager.event_get()) {}
        std::thread::sleep(STEP);
    }
}

/// Pumps until the cached GDK state has exactly the expected bits under the mask.
pub fn wait_flags(session: &FakeSession, window: &GdkWindow, mask: u32, expected: u32) -> bool {
    pump_while(session, WM_WAIT, || {
        window.get_cached_state_flags() & mask == expected
    })
}

/// Translated events recorded while pumping; window-state events are read back per window.
#[derive(Default)]
pub struct EventLog {
    pub events: Vec<GdkEvent>,
}

impl EventLog {
    fn pump_once(&mut self, session: &FakeSession) {
        while let Ok(Some(event)) = session.run(session.manager.event_get()) {
            self.events.push(event);
        }
    }

    /// Records events until the condition holds on the log; false after WM_WAIT.
    pub fn until(
        &mut self,
        session: &FakeSession,
        mut condition: impl FnMut(&Self) -> bool,
    ) -> bool {
        let deadline = Instant::now() + WM_WAIT;
        loop {
            self.pump_once(session);
            if condition(self) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(STEP);
        }
    }

    /// Records everything that arrives within the duration.
    pub fn settle(&mut self, session: &FakeSession, duration: Duration) {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            self.pump_once(session);
            std::thread::sleep(STEP);
        }
    }

    /// (new state, changed mask) of every window-state event of the window, in order.
    pub fn states(&self, window: &GdkWindow) -> Vec<(u32, u32)> {
        let id = u64::from(window.native_window().id());
        self.events
            .iter()
            .filter(|event| event.get_window().is_some_and(|w| w.native_id() == id))
            .filter_map(|event| match event.payload() {
                GdkEventPayload::WindowState {
                    changed_mask,
                    new_window_state,
                } => Some((*new_window_state, *changed_mask)),
                _ => None,
            })
            .collect()
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }
}

/// Root position of the window's client area.
pub fn origin(session: &FakeSession, window: &GdkWindow) -> (i32, i32) {
    let point = session.run(window.get_origin()).expect("window origin");
    (point.x as i32, point.y as i32)
}

pub fn size(session: &FakeSession, window: &GdkWindow) -> (i32, i32) {
    let geometry = session.run(window.get_geometry()).expect("window geometry");
    (geometry.width as i32, geometry.height as i32)
}

/// The numbers of an xprop CARDINAL/WINDOW reply ("NAME(TYPE) = 1, 2" or "window id # 0x..").
pub fn numbers(text: &str) -> Vec<i64> {
    let Some((_, values)) = text.split_once(['=', '#']) else {
        return Vec::new();
    };
    values
        .split(',')
        .filter_map(|value| {
            let value = value.trim().trim_start_matches("window id # ");
            match value.strip_prefix("0x") {
                Some(hex) => i64::from_str_radix(hex, 16).ok(),
                None => value.parse().ok(),
            }
        })
        .collect()
}

/// _NET_FRAME_EXTENTS as the window manager published it: left, right, top, bottom.
pub fn frame_extents(scene: &WmScene, window: &GdkWindow) -> Vec<i64> {
    numbers(&scene.xprop(window, "_NET_FRAME_EXTENTS"))
}

/// The root _NET_ACTIVE_WINDOW id, 0 when none.
pub fn active_window(scene: &WmScene) -> i64 {
    numbers(&scene.root_xprop("_NET_ACTIVE_WINDOW"))
        .first()
        .copied()
        .unwrap_or(0)
}

pub fn id(window: &GdkWindow) -> i64 {
    i64::from(window.native_window().id())
}
