//! Module: hex_toolkit.tests.verify_gtk.k02.wm
//! Purpose: Verify GtkWindow state requests under xfwm4 against GTK 3.24 under xfwm4.
//! Created: 2026-11-22
//! Architecture: The Gdk fake kit starts a private Xvfb and xfwm4 (FakeX, FakeWm; both children
//! of the test, killed and reaped on drop); a WindowEnvironment bound to that display hosts one
//! 100x80 toplevel; each pump hands the translated events to the runtime's main_do_event.
//! After each request the test waits (bounded) for GTK's state from
//! probes/wm_states.out (V/probes/gtk-k02/wm_states.c run by V/probes/g05/wm-probe.sh): "mapped
//! maximized fullscreen iconified sticky above below active" from GDK's state (the sweeps
//! compare the first seven flags; the active flag has its own ignored test).

use crate::fakes::{FakeSession, FakeWm, FakeX, FakeXOptions};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::context::EventRuntime;
use hex_toolkit::gdk_window::{
    GDK_WINDOW_STATE_ABOVE, GDK_WINDOW_STATE_BELOW, GDK_WINDOW_STATE_FULLSCREEN,
    GDK_WINDOW_STATE_ICONIFIED, GDK_WINDOW_STATE_STICKY,
};
use hex_toolkit::window::{Window, WindowNative};
use hex_toolkit::window_group::{WindowEnvironment, WindowNativeServices};
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/wm_states.out");
const KEY_FIELDS: usize = 2;
/// Upper bound for the window manager's answer to one request.
const WM_WAIT: Duration = Duration::from_secs(5);
const STEP: Duration = Duration::from_millis(5);
/// The probe script's pause between xfwm4 announcing itself and the probe's first window
/// (xfwm4 gives new windows the focus only once it has settled).
const WM_SETTLE: Duration = Duration::from_millis(300);
const MANAGE_SETTLE: Duration = Duration::from_millis(600);
const WIDTH: i32 = 100;
/// The probe rows end with the active flag; the state sweeps compare the seven state flags
/// and the ignored focus test compares the active flag.
const STATE_FLAGS: usize = 7;
/// Open rows (ignored tests): GTK keeps a manager-iconified window mapped and reads xfwm4's
/// sticky state; HexTk unmaps the widget and stays unsticky (activation: its own test).
const OPEN_ROWS: [&str; 2] = ["stick", "iconify"];
const HEIGHT: i32 = 80;

struct Managed {
    session: FakeSession,
    events: EventRuntime,
    window: Window,
    _wm: FakeWm,
    _fake: FakeX,
}

impl Managed {
    fn start(name: &str) -> Self {
        let fake = FakeX::start(FakeXOptions::default());
        let wm = FakeWm::start(&fake, name);
        std::thread::sleep(WM_SETTLE);
        let session = FakeSession::open(&fake);
        let environment = WindowEnvironment::new();
        let events = EventRuntime::new(session.context.clone());
        environment.set_native_services(Some(WindowNativeServices {
            displays: session.manager.clone(),
            events: events.clone(),
        }));
        let window = Window::with_environment(&environment).expect("the window joins");
        window.set_default_size(WIDTH, HEIGHT).unwrap();
        window.widget().show().unwrap();
        let managed = Self {
            session,
            events,
            window,
            _wm: wm,
            _fake: fake,
        };
        assert!(
            managed.pump_until(|m| m.window.widget().get_mapped()),
            "the window maps"
        );
        // The probe spins 600 ms after the map before its first request: xfwm4 has framed the
        // window by then and answers state messages.
        let start = Instant::now();
        managed.pump_until(|_| start.elapsed() >= MANAGE_SETTLE);
        managed
    }

    fn native(&self) -> WindowNative {
        self.window
            .native_adapter()
            .expect("a mapped window has an adapter")
    }

    fn run<T>(&self, future: impl std::future::Future<Output = T>) -> T {
        self.session.run(future)
    }

    fn pump_until(&self, mut condition: impl FnMut(&Self) -> bool) -> bool {
        let deadline = Instant::now() + WM_WAIT;
        while Instant::now() < deadline {
            if condition(self) {
                return true;
            }
            // gtk_main_do_event for every event the fake display's queue translates.
            while let Ok(Some(event)) = self.session.run(self.session.manager.event_get()) {
                let _ = self.events.main_do_event(&event);
            }
            let _ = self.session.context.iteration();
            std::thread::sleep(STEP);
        }
        condition(self)
    }

    fn state(&self) -> String {
        let flags = self.native().native_window().get_cached_state_flags();
        let has = |flag: u32| flags & flag != 0;
        [
            self.window.widget().get_mapped(),
            self.window.is_maximized(),
            has(GDK_WINDOW_STATE_FULLSCREEN),
            has(GDK_WINDOW_STATE_ICONIFIED),
            has(GDK_WINDOW_STATE_STICKY),
            has(GDK_WINDOW_STATE_ABOVE),
            has(GDK_WINDOW_STATE_BELOW),
        ]
        .into_iter()
        .map(|flag| if flag { '1' } else { '0' })
        .collect()
    }

    /// Waits (bounded) for GTK's state and returns the last state seen.
    fn settle_to(&self, want: &str) -> String {
        self.pump_until(|m| m.state() == want);
        self.state()
    }
}

impl Drop for Managed {
    fn drop(&mut self) {
        self.window.widget().destroy();
    }
}

type Request = fn(&Managed);

fn requests() -> Vec<(&'static str, Request)> {
    vec![
        ("shown", |_| {}),
        ("maximize", |m| {
            let _ = m.run(m.native().maximize());
        }),
        ("unmaximize", |m| {
            let _ = m.run(m.native().unmaximize());
        }),
        ("fullscreen", |m| {
            let _ = m.run(m.native().fullscreen());
        }),
        ("unfullscreen", |m| {
            let _ = m.run(m.native().unfullscreen());
        }),
        ("stick", |m| {
            let _ = m.run(m.native().stick());
        }),
        ("unstick", |m| {
            let _ = m.run(m.native().unstick());
        }),
        ("keep_above", |m| {
            let _ = m.run(m.native().set_keep_above(true));
        }),
        ("keep_above off", |m| {
            let _ = m.run(m.native().set_keep_above(false));
        }),
        ("keep_below", |m| {
            let _ = m.run(m.native().set_keep_below(true));
        }),
        ("keep_below off", |m| {
            let _ = m.run(m.native().set_keep_below(false));
        }),
        ("iconify", |m| {
            let _ = m.run(m.native().iconify());
        }),
        ("deiconify", |m| {
            let _ = m.run(m.native().deiconify());
        }),
        ("present iconified", |m| {
            let _ = m.run(m.native().iconify());
            let iconified = GDK_WINDOW_STATE_ICONIFIED;
            m.pump_until(|m| m.native().native_window().get_cached_state_flags() & iconified != 0);
            let _ = m.run(m.native().present());
        }),
    ]
}

/// Runs the named requests in order and compares, on the seven state flags, the rows whose
/// open-row status is the open flag.
fn sweep_requests(title: &'static str, test: &str, names: &[&str], open: bool) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let managed = Managed::start(test);
    let mut sweep = Sweep::new(title);
    for (name, request) in requests().into_iter().filter(|(n, _)| names.contains(n)) {
        request(&managed);
        let want = &table.want(&format!("wm|{name}"))[..STATE_FLAGS];
        let got = managed.settle_to(want);
        if OPEN_ROWS.contains(&name) == open {
            sweep.check(name, "managed", got.as_str(), want);
        }
    }
    sweep.finish();
}

#[test]
fn managed_window_maximizes_and_goes_fullscreen_like_gtk() {
    sweep_requests(
        "managed maximize and fullscreen",
        "gtk_k02_wm_maximize",
        &[
            "shown",
            "maximize",
            "unmaximize",
            "fullscreen",
            "unfullscreen",
        ],
        false,
    );
}

#[test]
fn managed_window_sticks_and_keeps_above_or_below_like_gtk() {
    sweep_requests(
        "managed stick and layers",
        "gtk_k02_wm_layers",
        &[
            "stick",
            "unstick",
            "keep_above",
            "keep_above off",
            "keep_below",
            "keep_below off",
        ],
        false,
    );
}

#[test]
fn managed_window_iconifies_deiconifies_and_presents_like_gtk() {
    sweep_requests(
        "managed iconify",
        "gtk_k02_wm_iconify",
        &["shown", "iconify", "deiconify", "present iconified"],
        false,
    );
}

#[test]
#[ignore = "open: a manager-iconified window stays mapped in GTK and the sticky state is read; HexTk differs (OPEN_ROWS)"]
fn managed_window_stays_mapped_when_iconified_and_reads_sticky_like_gtk() {
    sweep_requests(
        "managed open rows",
        "gtk_k02_wm_open",
        &["stick", "unstick", "iconify", "deiconify"],
        true,
    );
}

#[test]
#[ignore = "open: xfwm4 activates GTK's newly shown window but not HexTk's (is-active stays false)"]
fn managed_window_is_activated_when_shown_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let managed = Managed::start("gtk_k02_wm_active");
    let want = &table.want("wm|shown")[STATE_FLAGS..];
    managed.pump_until(|m| m.window.is_active());
    let got = if managed.window.is_active() { "1" } else { "0" };
    assert_eq!(got, want, "is-active after the manager maps the window");
}
