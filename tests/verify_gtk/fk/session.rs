//! Module: hex_toolkit.tests.verify_gtk.fk.session
//! Purpose: GtkApplication inhibit, uninhibit, is_inhibited and screensaver-active against a
//! fake org.gnome.SessionManager and org.gnome.ScreenSaver on the runner's private bus.
//! Created: 2026-12-04
//! Architecture: The fake (fakebus.rs) serves the same answers as V/probes/fake-gtk/fakebus.c:
//! cookies from 101, IsInhibited over the live cookies' flags, unknown cookies refused. The
//! scenario repeats V/probes/fake-gtk/inhibit.c (probes/inhibit-plain.* without session
//! registration, probes/inhibit-register.* with it) and compares the result rows and the
//! session-manager calls, with the window's X id normalised. GTK crashes on an unregistered
//! application (inhibit-before-*.err); HexTk refuses before startup.

use super::fakebus::{FakeAnswer, FakeService, FakeSignal, probe_calls};
use crate::sweep::{ProbeTable, Scene};
use hex_toolkit::application::{
    Application, ApplicationError, ApplicationFlags, ApplicationInhibitFlags,
    ApplicationSessionError,
};
use hex_toolkit::desktop_bus::{BusValue, DesktopBusConnection};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

const APPLICATION_ID: &str = "org.hextk.FakeProbe";
const SESSION_NAME: &str = "org.gnome.SessionManager";
const SCREENSAVER_NAME: &str = "org.gnome.ScreenSaver";
const SCREENSAVER_PATH: &str = "/org/gnome/ScreenSaver";
const FIRST_COOKIE: u32 = 101;
const UNKNOWN_COOKIE: u32 = 9999;
const ALL_FLAGS: u32 = 15;
/// One pass of the application main loop while waiting for a session event.
const LOOP_STEP: Duration = Duration::from_millis(5);
const SESSION_WAIT: Duration = Duration::from_secs(5);
/// Longer than one worker poll (250 ms) plus one UI poll (100 ms) with load margin.
const SIGNAL_SETTLE: Duration = Duration::from_millis(1000);
const PLAIN_OUT: &str = include_str!("probes/inhibit-plain.out");
const PLAIN_FAKE: &str = include_str!("probes/inhibit-plain.fake");
const REGISTER_OUT: &str = include_str!("probes/inhibit-register.out");
const REGISTER_FAKE: &str = include_str!("probes/inhibit-register.fake");
/// Probe rows with no HexTk counterpart: GTK's shutdown (the application is unregistered after
/// g_application_run, so later calls crash) and the window id itself (normalised instead).
const SKIPPED_ROWS: [&str; 3] = ["run", "after shutdown screensaver-active", "window xid"];

/// The fake session manager and screensaver, answering as fakebus.c does.
fn session_manager() -> FakeService {
    let mut cookies: BTreeMap<u32, u32> = BTreeMap::new();
    let mut next_cookie = FIRST_COOKIE;
    let mut clients = 0;
    let active = false;
    FakeService::start(
        &[SESSION_NAME, SCREENSAVER_NAME],
        Box::new(move |message| {
            let member = message.member.as_deref().unwrap_or("");
            match (member, message.body.as_slice()) {
                ("RegisterClient", _) => {
                    clients += 1;
                    let path = format!("/org/gnome/SessionManager/Client{clients}");
                    FakeAnswer::Return(vec![BusValue::ObjectPath(path)])
                }
                ("Inhibit", [_, _, _, BusValue::U32(flags)]) => {
                    let cookie = next_cookie;
                    next_cookie += 1;
                    cookies.insert(cookie, *flags);
                    FakeAnswer::Return(vec![BusValue::U32(cookie)])
                }
                ("Uninhibit", [BusValue::U32(cookie)]) => match cookies.remove(cookie) {
                    Some(_) => FakeAnswer::Return(Vec::new()),
                    None => FakeAnswer::Error("org.gnome.SessionManager.GeneralError"),
                },
                ("IsInhibited", [BusValue::U32(flags)]) => {
                    let all = cookies.values().fold(0, |all, flags| all | flags);
                    FakeAnswer::Return(vec![BusValue::Bool(all & flags != 0)])
                }
                ("GetActive", _) => FakeAnswer::Return(vec![BusValue::Bool(active)]),
                _ => FakeAnswer::Error("org.freedesktop.DBus.Error.UnknownMethod"),
            }
        }),
    )
}

fn active_changed(active: bool) -> FakeSignal {
    FakeSignal {
        destination: None,
        path: SCREENSAVER_PATH.to_owned(),
        interface: SCREENSAVER_NAME.to_owned(),
        member: "ActiveChanged".to_owned(),
        body: vec![BusValue::Bool(active)],
    }
}

fn flags(bits: u32) -> ApplicationInhibitFlags {
    ApplicationInhibitFlags::from_bits(bits).expect("known inhibit flags")
}

struct Run<'a> {
    scene: &'a Scene,
    app: Application,
    rows: Vec<(String, String)>,
    notifies: Rc<Cell<usize>>,
}

impl Run<'_> {
    fn row(&mut self, step: &str, value: impl ToString) {
        self.rows.push((step.to_owned(), value.to_string()));
    }

    fn wait<T>(&self, future: impl std::future::Future<Output = T>) -> T {
        self.scene
            .runtime()
            .context()
            .wait_future(future, SESSION_WAIT)
            .expect("the session request finishes")
    }

    fn inhibit(
        &self,
        window: Option<&hex_toolkit::window::Window>,
        bits: u32,
        reason: Option<&str>,
    ) -> u32 {
        let pending = self
            .app
            .inhibit(window, flags(bits), reason)
            .expect("inhibit is admitted");
        self.wait(pending).expect("the session manager inhibits")
    }

    fn is_inhibited(&self, bits: u32) -> i32 {
        let pending = self
            .app
            .is_inhibited(flags(bits))
            .expect("the query is admitted");
        i32::from(self.wait(pending).expect("the session manager answers"))
    }

    fn uninhibit(&self, cookie: u32) -> Result<(), ApplicationSessionError> {
        let pending = self.app.uninhibit(cookie).expect("uninhibit is admitted");
        self.wait(pending)
    }

    fn active(&self) -> i32 {
        i32::from(self.app.get_screensaver_active())
    }

    /// Emits ActiveChanged and waits for its notify, or for SIGNAL_SETTLE when the value does
    /// not change (the worker polls the bus every 250 ms, the UI every 100 ms).
    fn screensaver(&mut self, fake: &FakeService, active: bool, step: &str) {
        let before = self.notifies.get();
        fake.emit(active_changed(active));
        // The application's session events run on its main loop, as in g_application_run.
        let main_loop = self.app.main_loop();
        let start = Instant::now();
        while self.notifies.get() == before && start.elapsed() < SIGNAL_SETTLE {
            let _ = main_loop.main_iteration_do(false);
            std::thread::sleep(LOOP_STEP);
        }
        let value = format!(
            "notifies={} active={}",
            self.notifies.get() - before,
            self.active()
        );
        self.row(step, value);
    }
}

/// inhibit.c's activate handler, step for step; returns the mapped window's X id.
fn sequence(run: &mut Run, fake: &FakeService, register: bool) -> u32 {
    run.row("startup register-session", i32::from(register));
    let initial = format!("{} notifies={}", run.active(), run.notifies.get());
    run.row("initial screensaver-active", initial);
    let fresh = run.is_inhibited(ALL_FLAGS);
    run.row("is_inhibited all fresh", fresh);
    let first = run.inhibit(None, 1, Some("first reason"));
    run.row("inhibit no window logout", first);
    for (step, bits) in [
        ("is_inhibited logout", 1),
        ("is_inhibited idle", 8),
        ("is_inhibited none", 0),
    ] {
        let value = run.is_inhibited(bits);
        run.row(step, value);
    }
    let window = run.scene.window();
    let cookie = run.inhibit(Some(&window), 8, Some("unrealized"));
    run.row("inhibit unrealized window idle", cookie);
    window.widget().show().unwrap();
    assert!(run.scene.settle_until(|| window.widget().get_mapped()));
    let xid = window
        .widget()
        .get_window()
        .expect("the mapped window is realized")
        .native_window()
        .id();
    let cookie = run.inhibit(Some(&window), 8 | 4, Some("second reason"));
    // The probe's step reads "idle|suspend": its key ends at the first '|'.
    run.row("inhibit mapped window idle", format!("suspend|{cookie}"));
    let value = run.is_inhibited(4);
    run.row("is_inhibited suspend", value);
    window.widget().hide().unwrap();
    run.scene.settle_for(Duration::from_millis(100));
    let cookie = run.inhibit(Some(&window), 2, Some("hidden"));
    run.row("inhibit hidden window switch", cookie);
    let cookie = run.inhibit(None, 0, Some(""));
    run.row("inhibit zero flags empty reason", cookie);
    let cookie = run.inhibit(None, 8, None);
    run.row("inhibit null reason", cookie);

    assert!(run.uninhibit(first).is_ok(), "a live cookie is released");
    run.row("uninhibit first", "done");
    let value = run.is_inhibited(1);
    run.row("is_inhibited logout after uninhibit", value);
    // GTK hands stale and unknown cookies to the session manager, which refuses them.
    assert!(matches!(
        run.uninhibit(first),
        Err(ApplicationSessionError::Bus(_))
    ));
    run.row("uninhibit first again", "done");
    assert!(matches!(
        run.uninhibit(UNKNOWN_COOKIE),
        Err(ApplicationSessionError::Bus(_))
    ));
    run.row("uninhibit unknown", "done");
    // gtk_application_uninhibit: g_return_if_fail (cookie > 0), no call.
    assert!(matches!(
        run.app.uninhibit(0),
        Err(ApplicationError::InvalidName)
    ));
    run.row("uninhibit zero", "done");

    window.widget().destroy();
    run.scene.settle_for(Duration::from_millis(100));
    let cookie = run.inhibit(Some(&window), 1, Some("destroyed window"));
    run.row("inhibit destroyed window", cookie);
    let value = run.is_inhibited(ALL_FLAGS);
    run.row("is_inhibited all live", value);

    run.screensaver(fake, true, "screensaver true");
    run.screensaver(fake, true, "screensaver true again");
    run.screensaver(fake, false, "screensaver false");
    xid
}

fn compare_rows(rows: &[(String, String)], table: &str, failures: &mut Vec<String>) {
    let table = ProbeTable::parse(table, 1);
    let mut wanted = 0;
    for (step, want) in table.rows() {
        if SKIPPED_ROWS.contains(&step) || step.starts_with("notify ") {
            continue;
        }
        wanted += 1;
        match rows.iter().find(|(key, _)| key == step) {
            Some((_, got)) if got == want => {}
            Some((_, got)) => failures.push(format!("{step}: got {got}, GTK {want}")),
            None => failures.push(format!("{step}: no HexTk row")),
        }
    }
    assert_eq!(wanted, rows.len(), "every HexTk row has a probe row");
}

/// Replaces the window's X id in a logged Inhibit call.
fn normalise(calls: Vec<String>, xid: u32) -> Vec<String> {
    let id = format!("uint32 {xid},");
    calls
        .into_iter()
        .map(|call| call.replace(&id, "uint32 XID,"))
        .collect()
}

fn probe_xid(table: &str) -> u32 {
    ProbeTable::parse(table, 1)
        .want("window xid")
        .parse()
        .expect("the probe printed the window id")
}

fn run_session(register: bool, table: &str, fake_log: &str) {
    let fake = session_manager();
    if register {
        // The fake's ActiveChanged reaches a subscriber on the bus.
        let mut listener = DesktopBusConnection::connect_session().expect("private bus");
        listener
            .add_match("type='signal',interface='org.gnome.ScreenSaver',member='ActiveChanged'")
            .unwrap();
        fake.emit(active_changed(false));
        let deadline = Instant::now() + SESSION_WAIT;
        let mut seen = false;
        while !seen && Instant::now() < deadline {
            if let Ok(Some(message)) = listener.receive(Duration::from_millis(50)) {
                seen = message.member.as_deref() == Some("ActiveChanged");
            }
        }
        assert!(seen, "the fake screensaver signal is delivered");
    }
    let scene = Scene::open();
    let app = Application::with_flags(
        Some(APPLICATION_ID),
        ApplicationFlags::NON_UNIQUE,
        scene.runtime(),
    )
    .expect("the application builds");
    app.set_register_session(register);
    // GTK crashes here (an unregistered application has no impl); HexTk refuses.
    assert!(matches!(
        app.inhibit(None, flags(1), Some("early")),
        Err(ApplicationError::NotStarted)
    ));
    assert!(matches!(
        app.is_inhibited(flags(1)),
        Err(ApplicationError::NotStarted)
    ));
    assert!(matches!(
        app.uninhibit(FIRST_COOKIE),
        Err(ApplicationError::NotStarted)
    ));
    assert!(
        fake.calls().is_empty(),
        "nothing reaches the bus before startup"
    );
    let notifies = Rc::new(Cell::new(0));
    let sink = notifies.clone();
    app.connect_changed(move |name| {
        if *name == "screensaver-active" {
            sink.set(sink.get() + 1);
        }
    });
    app.register()
        .expect("the application registers on the private bus");
    if register {
        assert!(fake.wait_calls(2), "GetActive and RegisterClient arrive");
    }
    let mut run = Run {
        scene: &scene,
        app,
        rows: Vec::new(),
        notifies,
    };
    let xid = sequence(&mut run, &fake, register);
    let mut failures = Vec::new();
    compare_rows(&run.rows, table, &mut failures);
    let got = normalise(fake.take_calls(), xid);
    let want = normalise(probe_calls(fake_log), probe_xid(table));
    if got != want {
        failures.push(format!("session calls:\n  HexTk {got:#?}\n  GTK {want:#?}"));
    }
    if !failures.is_empty() {
        failures.push(format!("stored error: {:?}", run.app.take_error()));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    // Dropping the application ends its session connection, so the session manager drops
    // the connection's inhibitors.
    let mut observer = DesktopBusConnection::connect_session().expect("private bus");
    let sender = fake.senders().pop().expect("the session client called");
    drop(run);
    let deadline = Instant::now() + SESSION_WAIT;
    while observer.get_name_owner(&sender).is_ok() {
        assert!(Instant::now() < deadline, "the session connection closes");
        scene.settle_for(Duration::from_millis(50));
    }
}

#[test]
fn inhibit_uninhibit_and_is_inhibited_reach_the_session_manager_like_gtk() {
    run_session(false, PLAIN_OUT, PLAIN_FAKE);
}

#[test]
fn registered_session_tracks_the_screensaver_and_inhibits_like_gtk() {
    run_session(true, REGISTER_OUT, REGISTER_FAKE);
}
