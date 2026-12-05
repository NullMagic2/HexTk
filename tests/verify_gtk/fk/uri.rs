//! Module: hex_toolkit.tests.verify_gtk.fk.uri
//! Purpose: gtk_show_uri, gtk_show_uri_on_window and the AboutDialog activate-link class handler
//! against a fake org.freedesktop.portal.Desktop OpenURI, and without any portal.
//! Created: 2026-12-04
//! Architecture: The scenario runs in a child process of this binary (uri_child) with
//! GIO_USE_PORTALS set or unset and empty XDG data/config directories (no desktop file, nothing
//! launchable; the crate denies the unsafe set_var). It repeats V/probes/fake-gtk/showuri.c
//! (probes/showuri-gioportal.*, showuri-none.*): started flags, error dialogs and each OpenURI
//! (parent_window, uri) with window ids normalised. Only custom-scheme or invalid URIs are used.

use super::fakebus::{FakeAnswer, FakeService, FakeSignal};
use crate::sweep::{ProbeTable, Scene};
use hex_toolkit::about_dialog::{AboutDefaults, AboutDialog};
use hex_toolkit::desktop_bus::BusValue;
use hex_toolkit::uri_launcher::{UriLaunchError, UriLaunchResponse, show_uri, show_uri_on_window};
use hex_toolkit::window::Window;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MODE_VARIABLE: &str = "HEXTK_FK_URI_MODE";
const PORTAL_MODE: &str = "gioportal";
const NONE_MODE: &str = "none";
const CHILD_TEST: &str = "gtk_fk::uri::uri_child";
const CHILD_TIMEOUT: Duration = Duration::from_secs(90);
const CHILD_POLL: Duration = Duration::from_millis(50);
const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const REQUEST_PREFIX: &str = "/org/freedesktop/portal/desktop/request";
const PORTAL_VERSION: u32 = 4;
const RESPONSE_DELAY: Duration = Duration::from_millis(100);
const CALL_SETTLE: Duration = Duration::from_millis(300);
const LAUNCH_WAIT: Duration = Duration::from_secs(5);
const RESPONSE_REFUSED: u32 = 2;
const RESPONSE_CANCELLED: u32 = 1;
const PORTAL_OUT: &str = include_str!("probes/showuri-gioportal.out");
const PORTAL_FAKE: &str = include_str!("probes/showuri-gioportal.fake");
const NONE_OUT: &str = include_str!("probes/showuri-none.out");
/// Probe rows that only carry the window ids or the mode.
const ID_ROWS: [&str; 3] = ["mode", "parent xid", "about xid"];
/// Terminal destroy: HexTk refuses a destroyed parent (StaleParent) and a destroyed dialog
/// emits nothing, where GTK exports the dead window as "x11:0" and still launches.
const DESTROYED_ROWS: [&str; 2] = [
    "show_uri_on_window destroyed parent",
    "about destroyed activate-link",
];
const DESTROYED_URIS: [&str; 2] = ["hextk-probe://open/e", "hextk-probe://destroyed"];

type Calls = Arc<Mutex<Vec<(String, String)>>>;

/// The fake OpenURI portal of fakebus.c: version 4, a request handle per call and its
/// Response (code from the shared cell) after a short delay.
fn portal(calls: Calls, response: Arc<AtomicU32>) -> FakeService {
    let mut anonymous = 0;
    FakeService::start(
        &[PORTAL_NAME],
        Box::new(move |message| {
            let member = message.member.as_deref().unwrap_or("");
            match (member, message.body.as_slice()) {
                ("Get", [_, BusValue::String(property)]) if property == "version" => {
                    FakeAnswer::Return(vec![BusValue::Variant(Box::new(BusValue::U32(
                        PORTAL_VERSION,
                    )))])
                }
                (
                    "OpenURI",
                    [
                        BusValue::String(parent),
                        BusValue::String(uri),
                        BusValue::Array { values, .. },
                    ],
                ) => {
                    calls.lock().unwrap().push((parent.clone(), uri.clone()));
                    let token = values
                        .iter()
                        .find_map(|entry| match entry {
                            BusValue::DictEntry(key, value)
                                if **key == BusValue::String("handle_token".to_owned()) =>
                            {
                                match value.as_ref() {
                                    BusValue::Variant(inner) => match inner.as_ref() {
                                        BusValue::String(token) => Some(token.clone()),
                                        _ => None,
                                    },
                                    _ => None,
                                }
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| {
                            anonymous += 1;
                            format!("fake{anonymous}")
                        });
                    let sender = message.sender.clone().unwrap_or_default();
                    let who = sender.trim_start_matches(':').replace('.', "_");
                    let path = format!("{REQUEST_PREFIX}/{who}/{token}");
                    let signal = FakeSignal {
                        destination: Some(sender),
                        path: path.clone(),
                        interface: "org.freedesktop.portal.Request".to_owned(),
                        member: "Response".to_owned(),
                        body: vec![
                            BusValue::U32(response.load(Ordering::Acquire)),
                            BusValue::Array {
                                element_signature: "{sv}".to_owned(),
                                values: Vec::new(),
                            },
                        ],
                    };
                    FakeAnswer::ReturnThen(vec![BusValue::ObjectPath(path)], signal, RESPONSE_DELAY)
                }
                ("Close", _) => FakeAnswer::Return(Vec::new()),
                _ => FakeAnswer::Error("org.freedesktop.DBus.Error.UnknownMethod"),
            }
        }),
    )
}

/// (parent_window, uri) of each OpenURI line of the C fake's log.
fn probe_open_calls(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once("OpenURI.OpenURI ('"))
        .map(|(_, rest)| {
            let (parent, rest) = rest.split_once("', '").expect("two strings");
            let uri = rest.split_once('\'').expect("closing quote").0;
            (parent.to_owned(), uri.to_owned())
        })
        .collect()
}

/// Rows with a '|' (the probe's handler trace lines have none).
fn probe_rows(text: &str) -> ProbeTable {
    let rows: Vec<&str> = text.lines().filter(|line| line.contains('|')).collect();
    ProbeTable::parse(&rows.join("\n"), 1)
}

struct Run<'a> {
    scene: &'a Scene,
    rows: Vec<(String, String)>,
}

impl Run<'_> {
    /// The started flag as GTK prints it: 1 when the call started a launch.
    fn launched(
        &mut self,
        step: &str,
        result: Result<hex_toolkit::uri_launcher::UriLaunchFuture, UriLaunchError>,
        portal: bool,
    ) {
        let started = match result {
            Ok(future) => {
                let outcome = self
                    .scene
                    .runtime()
                    .context()
                    .wait_future(future, LAUNCH_WAIT)
                    .expect("the launch settles");
                if portal {
                    assert!(
                        matches!(outcome, Ok(UriLaunchResponse::Success)),
                        "{step}: the portal accepts the request ({outcome:?})"
                    );
                } else {
                    assert!(
                        matches!(outcome, Err(UriLaunchError::NoDefaultHandler)),
                        "{step}: no handler and no portal ({outcome:?})"
                    );
                }
                1
            }
            Err(UriLaunchError::StaleParent) if step.contains("destroyed") => {
                self.rows.push((step.to_owned(), "stale".to_owned()));
                return;
            }
            Err(_) => 0,
        };
        self.scene.settle_for(CALL_SETTLE);
        self.rows.push((step.to_owned(), started.to_string()));
    }

    fn on_window(&mut self, step: &str, parent: Option<&Window>, uri: &str, portal: bool) {
        let result = show_uri_on_window(parent, uri, hex_toolkit::gdk_desktop::GDK_CURRENT_TIME);
        self.launched(step, result, portal);
    }

    fn on_screen(&mut self, step: &str, uri: &str, portal: bool) {
        let screen = self
            .scene
            .runtime()
            .display_manager()
            .list_displays()
            .first()
            .expect("the scene display")
            .get_default_screen()
            .identity();
        let result = show_uri(
            Some(&screen),
            uri,
            hex_toolkit::gdk_desktop::GDK_CURRENT_TIME,
        );
        self.launched(step, result, portal);
    }

    /// Visible toplevels other than the about dialog: GTK's link error dialog would be one.
    fn others(&self, about: &AboutDialog) -> usize {
        let about = about.window().widget();
        self.scene
            .runtime()
            .window_environment()
            .list_toplevels()
            .iter()
            .filter(|window| {
                let widget = window.widget();
                widget.is_visible() && !crate::fixture::same_widget(&widget, &about)
            })
            .count()
    }
}

fn native_id(window: &Window) -> String {
    let id = window
        .widget()
        .get_window()
        .expect("realized")
        .native_window()
        .id();
    format!("{id:x}")
}

/// showuri.c main(): the show_uri rows, then the about rows; returns the parent and about ids.
fn sequence(run: &mut Run, response: &AtomicU32, portal: bool) -> (String, String) {
    run.on_window(
        "show_uri_on_window no parent",
        None,
        "hextk-probe://open/a",
        portal,
    );
    let parent = run.scene.window();
    run.on_window(
        "show_uri_on_window unrealized parent",
        Some(&parent),
        "hextk-probe://open/b",
        portal,
    );
    parent.widget().show().unwrap();
    assert!(run.scene.settle_until(|| parent.widget().get_mapped()));
    let parent_id = native_id(&parent);
    run.on_window(
        "show_uri_on_window mapped parent",
        Some(&parent),
        "hextk-probe://open/c",
        portal,
    );
    parent.widget().hide().unwrap();
    run.scene.settle_for(Duration::from_millis(100));
    run.on_window(
        "show_uri_on_window hidden parent",
        Some(&parent),
        "hextk-probe://open/d",
        portal,
    );
    run.on_window("show_uri_on_window empty uri", None, "", portal);
    run.on_window(
        "show_uri_on_window no scheme",
        None,
        "no scheme here",
        portal,
    );
    response.store(RESPONSE_REFUSED, Ordering::Release);
    run.on_window(
        "show_uri_on_window portal refuses",
        None,
        "hextk-probe://refused",
        portal,
    );
    response.store(RESPONSE_CANCELLED, Ordering::Release);
    run.on_window(
        "show_uri_on_window portal cancelled",
        None,
        "hextk-probe://cancelled",
        portal,
    );
    response.store(0, Ordering::Release);
    parent.widget().destroy();
    run.scene.settle_for(Duration::from_millis(100));
    run.on_window(
        "show_uri_on_window destroyed parent",
        Some(&parent),
        "hextk-probe://open/e",
        portal,
    );
    run.on_screen("show_uri screen", "hextk-probe://screen/a", portal);
    run.on_screen("show_uri screen empty uri", "", portal);
    run.on_screen("show_uri screen no scheme", "no scheme here", portal);

    let environment = run.scene.runtime().window_environment();
    let about =
        AboutDialog::new_with_environment(AboutDefaults::default(), None, &environment).unwrap();
    about.set_website(Some("hextk-probe://site")).unwrap();
    let handler = about.connect_activate_link(|_| false);
    let about_row = |run: &mut Run, step: &str, uri: &str| {
        let handled = about.activate_link(uri);
        run.scene.settle_for(CALL_SETTLE);
        let value = format!("{} toplevels={}", i32::from(handled), run.others(&about));
        run.rows.push((step.to_owned(), value));
    };
    about_row(
        run,
        "about unrealized activate-link",
        "hextk-probe://unrealized",
    );
    about.window().widget().show().unwrap();
    assert!(
        run.scene
            .settle_until(|| about.window().widget().get_mapped())
    );
    let about_id = native_id(&about.window());
    about_row(run, "about mapped activate-link", "hextk-probe://mapped");
    about_row(run, "about empty uri activate-link", "");
    about.disconnect_activate_link(handler);
    about.window().widget().destroy();
    run.scene.settle_for(Duration::from_millis(100));
    about_row(
        run,
        "about destroyed activate-link",
        "hextk-probe://destroyed",
    );
    // GTK crashes for the screen of a closed display (showuri-closedscreen*.out end after the
    // mode line); HexTk refuses it before any launch or portal call.
    let display = run
        .scene
        .runtime()
        .display_manager()
        .list_displays()
        .first()
        .cloned()
        .expect("the scene display");
    let screen = display.get_default_screen().identity();
    display.close();
    let closed = show_uri(
        Some(&screen),
        "hextk-probe://closed",
        hex_toolkit::gdk_desktop::GDK_CURRENT_TIME,
    );
    assert!(
        matches!(closed, Err(UriLaunchError::Display(_))),
        "a closed display's screen is refused"
    );
    (parent_id, about_id)
}

fn normalise(calls: &[(String, String)], parent: &str, about: &str) -> Vec<(String, String)> {
    let parent = format!("x11:{parent}");
    let about = format!("x11:{about}");
    calls
        .iter()
        .map(|(window, uri)| {
            let window = if *window == parent {
                "x11:PARENT".to_owned()
            } else if *window == about {
                "x11:ABOUT".to_owned()
            } else {
                window.clone()
            };
            (window, uri.clone())
        })
        .collect()
}

fn child_scenario(mode: &str) {
    let portal_mode = mode == PORTAL_MODE;
    let calls: Calls = Arc::default();
    let response = Arc::new(AtomicU32::new(0));
    let fake = portal(calls.clone(), response.clone());
    let scene = Scene::open();
    let mut run = Run {
        scene: &scene,
        rows: Vec::new(),
    };
    let (parent, about) = sequence(&mut run, &response, portal_mode);
    let table = probe_rows(if portal_mode { PORTAL_OUT } else { NONE_OUT });
    let mut failures = Vec::new();
    for (step, want) in table.rows() {
        if ID_ROWS.contains(&step) {
            continue;
        }
        let got = run.rows.iter().find(|(key, _)| key == step);
        let got = got.map_or("missing", |(_, value)| value.as_str());
        if DESTROYED_ROWS.contains(&step) {
            let refused = got == "stale" || got.starts_with("0 toplevels=0");
            if !refused {
                failures.push(format!("{step}: HexTk {got}, want the destroyed refusal"));
            }
            continue;
        }
        // GTK prints "<started> <error>" for calls and "<handled> toplevels=N" for links.
        let want = if want.contains("toplevels") {
            want.to_owned()
        } else {
            want.split(' ').next().unwrap_or(want).to_owned()
        };
        if got != want {
            failures.push(format!("{step}: HexTk {got}, GTK {want}"));
        }
    }
    drop(fake);
    let got = normalise(&calls.lock().unwrap(), &parent, &about);
    let table = probe_rows(PORTAL_OUT);
    let want: Vec<(String, String)> = if portal_mode {
        let probe_calls = probe_open_calls(PORTAL_FAKE);
        normalise(
            &probe_calls,
            table.want("parent xid"),
            table.want("about xid"),
        )
        .into_iter()
        .filter(|(_, uri)| !DESTROYED_URIS.contains(&uri.as_str()))
        .collect()
    } else {
        Vec::new()
    };
    if got != want {
        failures.push(format!("OpenURI calls:\n HexTk {got:?}\n GTK {want:?}"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[ignore = "child process of the gtk_fk::uri tests; runs only with HEXTK_FK_URI_MODE set"]
fn uri_child() {
    let Ok(mode) = std::env::var(MODE_VARIABLE) else {
        return;
    };
    crate::fixture::on_scenario_stack(move || child_scenario(&mode));
}

/// Runs uri_child in a child process: GIO_USE_PORTALS per mode, empty XDG directories.
fn run_child(mode: &str) {
    let empty = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fk-uri-empty");
    std::fs::create_dir_all(&empty).expect("empty XDG directory");
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    command
        .args(["--exact", CHILD_TEST, "--ignored", "--test-threads=1"])
        .env(MODE_VARIABLE, mode)
        .env("XDG_DATA_DIRS", &empty)
        .env("XDG_DATA_HOME", &empty)
        .env("XDG_CONFIG_HOME", &empty)
        .env("XDG_CONFIG_DIRS", &empty)
        .env_remove("SNAP")
        .env_remove("BROWSER")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if mode == PORTAL_MODE {
        command.env("GIO_USE_PORTALS", "1");
    } else {
        command.env_remove("GIO_USE_PORTALS");
    }
    let mut child = command.spawn().expect("the child test starts");
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let out_reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = stdout_pipe.as_mut() {
            let _ = std::io::Read::read_to_string(pipe, &mut text);
        }
        text
    });
    let err_reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = std::io::Read::read_to_string(pipe, &mut text);
        }
        text
    });
    let deadline = Instant::now() + CHILD_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().expect("child status") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the {mode} child finishes within {CHILD_TIMEOUT:?}");
        }
        std::thread::sleep(CHILD_POLL);
    };
    let stdout = out_reader.join().expect("stdout reader");
    let stderr = err_reader.join().expect("stderr reader");
    assert!(
        status.success() && stdout.contains("1 passed"),
        "{mode} child failed:\n{stdout}\n{stderr}"
    );
}

#[test]
fn show_uri_and_about_links_reach_the_openuri_portal_like_gtk() {
    run_child(PORTAL_MODE);
}

#[test]
fn show_uri_without_a_portal_or_handler_fails_like_gtk() {
    run_child(NONE_MODE);
}
