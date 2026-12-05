//! Module: hex_toolkit.tests.verify_gtk.s02.window
//! Purpose: Sweep the GtkWindow leftovers against GTK 3.24: startup notification with auto
//! startup notification on and off (messages and the startup-id value), interactive debugging,
//! propagate_key_event, reshow_with_initial_size, accel group, drag, application and resize grip
//! edges in every window state.
//! Created: 2026-11-30
//! Architecture: probes/window3.out (V/probes/gtk3-s02/window3.c). Startup rows compare the
//! client message types GDK broadcasts on the root window (an xev root watcher on the runner's
//! Xvfb, synchronised by a root property write) and the window's _NET_STARTUP_ID (xprop). GTK
//! rows whose text column is the decoded message keep only the types and the property.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_k02_support::wait;
use crate::gtk_r02_support::{WindowState, new_window, place};
use crate::sweep::{Notes, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{AcceleratorGroup, AcceleratorPolicy, accel_groups_from_object};
use hex_toolkit::application::Application;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::widget::WidgetEventKind;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowPropertyValue, WindowType};
use hex_toolkit::window_group::list_toplevels;
use hex_toolkit::x11::{X11FocusTime, X11ResizeEdge};
use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/window3.out");
const KEY_FIELDS: usize = 2;
const SYNC_PROPERTY: &str = "_HEXTK_S02_SYNC";
const WATCH_LIMIT: Duration = Duration::from_secs(5);
/// The probe's spin_ms(150) before it drains the watcher.
const MESSAGE_SETTLE: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(100);
const KEY_A: u32 = 0x61;
const KEYCODE_A: u16 = 38;
const STATES: [WindowState; 4] = [
    WindowState::Unrealized,
    WindowState::Mapped,
    WindowState::Hidden,
    WindowState::Destroyed,
];

fn tool(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .expect("the X tool runs");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// An xev watcher of the root window's PropertyChangeMask events (GDK's startup broadcasts).
struct RootMessages {
    child: Child,
    lines: mpsc::Receiver<String>,
    syncs: u32,
}

impl RootMessages {
    fn start() -> Self {
        let mut child = Command::new("xev")
            .args(["-root", "-1", "-event", "property"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("xev starts");
        let stdout = child.stdout.take().expect("xev output");
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            while matches!(reader.read_line(&mut line), Ok(read) if read > 0) {
                if sender.send(std::mem::take(&mut line)).is_err() {
                    break;
                }
            }
        });
        let mut watch = Self {
            child,
            lines,
            syncs: 0,
        };
        // xev may still be selecting input: repeat the barrier until it is seen.
        let start = Instant::now();
        let mut ready = false;
        while !ready && start.elapsed() < WATCH_LIMIT {
            ready = watch.sync().is_some();
        }
        if !ready {
            let probe = Command::new("xprop")
                .args(["-root", SYNC_PROPERTY])
                .output();
            let detail = probe.map_or("xprop did not run".to_owned(), |out| {
                String::from_utf8_lossy(&out.stderr).into_owned()
            });
            panic!("the xev root watcher never saw the sync property: {detail}");
        }
        watch
    }

    /// Writes the sync property and collects lines until its PropertyNotify (server order):
    /// every earlier root event has been printed by then. None when it never arrives.
    fn sync(&mut self) -> Option<Vec<String>> {
        self.syncs += 1;
        let value = self.syncs.to_string();
        tool(
            "xprop",
            &[
                "-root",
                "-f",
                SYNC_PROPERTY,
                "8s",
                "-set",
                SYNC_PROPERTY,
                &value,
            ],
        );
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            match self.lines.recv_timeout(Duration::from_millis(20)) {
                Ok(line) if line.contains(SYNC_PROPERTY) => return Some(seen),
                Ok(line) => seen.push(line),
                Err(_) => {}
            }
        }
        None
    }

    /// The client message types broadcast since the last call, as the probe prints them.
    fn take(&mut self, scene: &Scene) -> String {
        scene.settle_for(MESSAGE_SETTLE);
        let lines = self.sync().unwrap_or_default();
        let types: Vec<String> = lines
            .iter()
            .filter(|line| line.starts_with("ClientMessage"))
            .filter_map(|line| {
                let after = line.split("message_type").nth(1)?;
                let open = after.find('(')?;
                let close = after.find(')')?;
                Some(after[open + 1..close].to_owned())
            })
            .collect();
        format!("[{}]", types.join(","))
    }
}

impl Drop for RootMessages {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        tool("xprop", &["-root", "-remove", SYNC_PROPERTY]);
    }
}

/// The window's _NET_STARTUP_ID as the probe prints it: the text, none or unrealized.
fn startup_property(window: &Window) -> String {
    let Some(native) = window.widget().get_window() else {
        return "unrealized".to_owned();
    };
    let id = format!("{}", native.native_window().id());
    let text = tool("xprop", &["-id", &id, "_NET_STARTUP_ID"]);
    match (text.find('"'), text.rfind('"')) {
        (Some(open), Some(close)) if close > open => text[open + 1..close].to_owned(),
        _ => "none".to_owned(),
    }
}

/// Rows that print no property column (no window, or a destroyed one).
const NO_PROPERTY_ROWS: [&str; 2] = ["auto on again none shown", "destroyed after map"];

/// The probe's row without the decoded message text: "[types] property".
fn startup_want(table: &ProbeTable, case: &str) -> String {
    let row = table.want(&format!("startup|{case}"));
    let types = row.split(' ').next().unwrap_or_default();
    match row.rsplit(' ').next() {
        Some(property) if !NO_PROPERTY_ROWS.contains(&case) => format!("{types} {property}"),
        _ => types.to_owned(),
    }
}

fn shown(scene: &Scene, id: Option<&str>) -> Window {
    let window = new_window(scene, WindowType::Toplevel);
    if id.is_some() {
        let _ = wait(scene, window.set_startup_id(id));
    }
    window.widget().show().unwrap();
    assert!(scene.settle_until(|| window.widget().get_mapped()));
    window
}

#[test]
fn startup_notification_follows_auto_startup_and_the_startup_id_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let environment = scene.runtime().window_environment();
        let mut watch = RootMessages::start();
        let mut sweep = Sweep::new("startup notification");
        let row = |sweep: &mut Sweep, case: &str, got: String| {
            sweep.check(case, "startup", got, startup_want(&table, case));
        };
        let mut windows = Vec::new();
        let mut step = |scene: &Scene, id: Option<&str>, watch: &mut RootMessages| {
            let window = shown(scene, id);
            let got = format!("{} {}", watch.take(scene), startup_property(&window));
            windows.push(window.clone());
            (window, got)
        };
        let (_, got) = step(&scene, Some("s02a"), &mut watch);
        row(&mut sweep, "auto on id", got);
        let (_, got) = step(&scene, None, &mut watch);
        row(&mut sweep, "auto on no id", got);
        environment.set_auto_startup_notification(false);
        let (_, got) = step(&scene, Some("s02b"), &mut watch);
        row(&mut sweep, "auto off id", got);
        environment.set_auto_startup_notification(false);
        let (c, got) = step(&scene, Some("s02c"), &mut watch);
        row(&mut sweep, "auto off twice", got);
        let _ = wait(&scene, c.set_startup_id(Some("s02c2")));
        let got = format!("{} {}", watch.take(&scene), startup_property(&c));
        row(&mut sweep, "auto off set mapped", got);
        environment.set_auto_startup_notification(true);
        let got = watch.take(&scene);
        row(&mut sweep, "auto on again none shown", got);
        let (d, got) = step(&scene, Some("s02d"), &mut watch);
        row(&mut sweep, "auto on again id", got);
        let _ = wait(&scene, d.set_startup_id(Some("s02d2")));
        let got = format!("{} {}", watch.take(&scene), startup_property(&d));
        row(&mut sweep, "auto on set mapped", got);
        let f = shown(&scene, Some("s02f"));
        f.widget().hide().unwrap();
        assert!(scene.settle_until(|| !f.widget().get_mapped()));
        watch.take(&scene);
        f.widget().show().unwrap();
        assert!(scene.settle_until(|| f.widget().get_mapped()));
        let got = format!("{} {}", watch.take(&scene), startup_property(&f));
        row(&mut sweep, "remapped", got);
        let g = shown(&scene, Some("s02g"));
        g.widget().destroy();
        let got = watch.take(&scene);
        row(&mut sweep, "destroyed after map", got);
        for window in windows.iter().chain([&f]) {
            window.widget().destroy();
        }
        sweep.finish();
    });
}

/// The inspector's visible toplevel count above the scene's own (the probe's second column;
/// GTK's first column counts its inspector's internal toplevels, which HexTk does not have).
fn visible_extra(environment: &hex_toolkit::window_group::WindowEnvironment, base: usize) -> i64 {
    let visible = list_toplevels(environment)
        .iter()
        .filter(|window| window.widget().is_visible())
        .count();
    visible as i64 - base as i64
}

#[test]
fn interactive_debugging_creates_shows_and_hides_one_inspector_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let environment = scene.runtime().window_environment();
        let base = visible_extra(&environment, 0) as usize;
        let mut sweep = Sweep::new("interactive debugging");
        let mut inspectors = Vec::new();
        for (case, enable) in [
            ("disable first", false),
            ("enable", true),
            ("enable twice", true),
            ("disable", false),
            ("enable again", true),
        ] {
            let result = Window::set_interactive_debugging(&environment, enable);
            scene.settle_for(Duration::from_millis(50));
            let want = table.want(&format!("debugging|{case}"));
            let visible = want.split(' ').nth(1).unwrap_or_default();
            sweep.check(
                case,
                "visible",
                format!("{} {}", result.is_ok(), visible_extra(&environment, base)),
                format!("true {visible}"),
            );
            inspectors.push(environment.inspector().map(|inspector| inspector.window()));
        }
        let first = inspectors[0]
            .clone()
            .expect("the first call creates the inspector");
        let same = inspectors.iter().all(|window| {
            window
                .as_ref()
                .is_some_and(|w| same_widget(&w.widget(), &first.widget()))
        });
        sweep.check("inspector", "one window", same, true);
        let _ = Window::set_interactive_debugging(&environment, false);
        first.widget().destroy();
        sweep.finish();
    });
}

fn key_event() -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval: KEY_A,
            hardware_keycode: KEYCODE_A,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    event
}

const PROPAGATE_CASES: [&str; 6] = [
    "focus handles",
    "parent handles",
    "nobody handles",
    "focus insensitive",
    "outer focus",
    "no focus",
];

/// Terminal destroy: a destroyed window handles nothing (GTK's row reads a finalized window).
fn propagate_row(scene: &Scene, state: WindowState, case: &str) -> String {
    let window = new_window(scene, WindowType::Toplevel);
    let (outer, inner) = (EventBox::new(), EventBox::new());
    inner.widget().set_can_focus(true).unwrap();
    outer
        .add(&OwnedWidget::new(inner.clone()))
        .expect("the outer box takes the inner one");
    window
        .set_child(Some(&OwnedWidget::new(outer.clone())))
        .unwrap();
    let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    for (widget, name, stops) in [
        (inner.widget(), "inner", case == "focus handles"),
        (outer.widget(), "outer", case == "parent handles"),
        (window.widget(), "window", true),
    ] {
        let sink = log.clone();
        widget
            .connect_specific_event(WidgetEventKind::KeyPress, move |_| {
                sink.borrow_mut().push(name);
                stops
            })
            .unwrap();
    }
    outer.widget().show().unwrap();
    inner.widget().show().unwrap();
    let mapped = !matches!(state, WindowState::Unrealized);
    if mapped {
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| window.widget().get_mapped()));
    }
    if case != "no focus" {
        let _ = window.set_focus(Some(&OwnedWidget::new(inner.clone())));
    }
    if case == "focus insensitive" {
        inner.widget().set_sensitive(false).unwrap();
    }
    if case == "outer focus" {
        let _ = window.set_focus(Some(&OwnedWidget::new(outer.clone())));
    }
    match state {
        WindowState::Hidden => window.widget().hide().unwrap(),
        WindowState::Destroyed => window.widget().destroy(),
        _ => {}
    }
    let runtime = scene.runtime().event_runtime().expect("scene services");
    let handled = window
        .propagate_key_event(&runtime, &key_event())
        .unwrap_or(false);
    let got = format!("{} [{}]", i32::from(handled), log.borrow().join(","));
    window.widget().destroy();
    got
}

#[test]
fn propagate_key_event_walks_from_the_focus_widget_up_like_gtk_in_every_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("propagate_key_event");
        for state in STATES {
            for case in PROPAGATE_CASES {
                let got = propagate_row(&scene, state, case);
                let key = format!("propagate|{} {case}", state.label());
                sweep.check(case, state.label(), got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}

/// GTK's unrealized row shows the window from nothing; HexTk's reshow is a WindowNative call
/// and an unrealized window has no adapter, so that row is not compared (see the report).
#[test]
fn reshow_with_initial_size_maps_the_default_size_again_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("reshow_with_initial_size");
        for state in [
            WindowState::Mapped,
            WindowState::Hidden,
            WindowState::Destroyed,
        ] {
            let window = new_window(&scene, WindowType::Toplevel);
            if state != WindowState::Unrealized {
                place(&scene, &window, WindowState::Mapped);
                if let Some(native) = window.native_adapter() {
                    let _ = wait(&scene, native.resize(160.0, 120.0));
                }
                scene.settle_for(SETTLE);
            }
            match state {
                WindowState::Hidden => window.widget().hide().unwrap(),
                WindowState::Destroyed => window.widget().destroy(),
                _ => {}
            }
            if let Some(native) = window.native_adapter() {
                let _ = wait(&scene, native.reshow_with_initial_size());
            }
            scene.settle_until(|| window.widget().get_mapped());
            scene.settle_for(SETTLE);
            let size = window
                .native_adapter()
                .and_then(|native| wait(&scene, native.get_size()).ok())
                .map_or((0, 0), |(w, h)| (w as i32, h as i32));
            let got = format!(
                "{} {} {} {}",
                i32::from(window.widget().is_visible()),
                i32::from(window.widget().get_mapped()),
                size.0,
                size.1
            );
            let key = format!("reshow|{}", state.label());
            sweep.check("reshow", state.label(), got.as_str(), table.want(&key));
            window.widget().destroy();
        }
        sweep.finish();
    });
}

fn group_count(window: &Window) -> usize {
    accel_groups_from_object(&window.accelerator_target()).len()
}

#[test]
fn accel_groups_attach_once_and_ignore_strangers_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("window accel group edges");
        let policy = AcceleratorPolicy::default();
        let check = |sweep: &mut Sweep, case: &str, got: String| {
            sweep.check(
                case,
                "accel",
                got.as_str(),
                table.want(&format!("accel|{case}")),
            );
        };
        let window = new_window(&scene, WindowType::Toplevel);
        let (group, stranger) = (
            AcceleratorGroup::new(&policy),
            AcceleratorGroup::new(&policy),
        );
        let _ = window.add_accel_group(&group);
        check(&mut sweep, "add", group_count(&window).to_string());
        let _ = window.add_accel_group(&group);
        check(&mut sweep, "add twice", group_count(&window).to_string());
        let _ = window.remove_accel_group(&stranger);
        check(
            &mut sweep,
            "remove stranger",
            group_count(&window).to_string(),
        );
        let _ = window.remove_accel_group(&group);
        check(&mut sweep, "remove", group_count(&window).to_string());
        let _ = window.remove_accel_group(&group);
        check(&mut sweep, "remove again", group_count(&window).to_string());
        let other = new_window(&scene, WindowType::Toplevel);
        let _ = other.add_accel_group(&group);
        let _ = window.add_accel_group(&group);
        let got = format!("{} {}", group_count(&window), group_count(&other));
        check(&mut sweep, "shared by two windows", got);
        other.widget().destroy();
        check(
            &mut sweep,
            "other destroyed",
            group_count(&window).to_string(),
        );
        window.widget().destroy();
        sweep.finish();
    });
}

const DRAG_CASES: [&str; 5] = [
    "move",
    "resize",
    "move button 0",
    "resize button 0",
    "move far",
];

/// Each row opens its own scene: an emulated drag keeps the pointer grab until its connection
/// closes, as GTK's isolated probe children do when they exit.
#[test]
fn move_and_resize_drags_need_a_visible_window_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("window drags");
        for state in STATES {
            for (index, case) in DRAG_CASES.into_iter().enumerate() {
                let scene = Scene::open();
                let _closer = crate::gtk_s02_support::Closer::new(&scene);
                let window = new_window(&scene, WindowType::Toplevel);
                place(&scene, &window, state);
                if let Some(native) = window.native_adapter() {
                    let time = X11FocusTime::current_time();
                    let edge = X11ResizeEdge::SouthEast;
                    let _ = match index {
                        0 => wait(&scene, native.begin_move_drag(1, 10.0, 10.0, time)),
                        1 => wait(&scene, native.begin_resize_drag(edge, 1, 10.0, 10.0, time)),
                        2 => wait(&scene, native.begin_move_drag(0, 10.0, 10.0, time)),
                        3 => wait(&scene, native.begin_resize_drag(edge, 0, 10.0, 10.0, time)),
                        _ => wait(&scene, native.begin_move_drag(1, -5000.0, 99999.0, time)),
                    };
                }
                scene.settle_for(Duration::from_millis(60));
                let grabbed = scene
                    .runtime()
                    .display_manager()
                    .pointer_is_grabbed()
                    .unwrap_or(false);
                let got = format!(
                    "{} {}",
                    i32::from(window.widget().get_mapped()),
                    i32::from(grabbed)
                );
                let key = format!("drag|{} {case}", state.label());
                sweep.check(case, state.label(), got.as_str(), table.want(&key));
                window.widget().destroy();
            }
        }
        sweep.finish();
    });
}

/// Terminal destroy: a destroyed window refuses an application and notifies nothing, where
/// GTK's disposed window takes it.
const DESTROYED_APP_ROWS: [(&str, &str); 8] = [
    ("set null first", "null []"),
    ("set app", "null []"),
    ("set same", "null []"),
    ("set other", "null []"),
    ("set null", "null []"),
    ("set null again", "null []"),
    ("property set", "[]"),
    ("property same", "[]"),
];

#[test]
fn set_application_stores_notifies_changes_and_ends_with_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let app = Application::new(Some("org.hextk.VerifyS02"), scene.runtime()).unwrap();
        let other = Application::new(Some("org.hextk.VerifyS02b"), scene.runtime()).unwrap();
        assert!(app.register().is_ok() && other.register().is_ok());
        let mut sweep = Sweep::new("window application");
        for state in STATES {
            let window = new_window(&scene, WindowType::Toplevel);
            place(&scene, &window, state);
            let notes = Notes::watch(&window.widget());
            let who = |window: &Window| match window.get_application() {
                Some(found) if found.same_application(&app) => "app",
                Some(found) if found.same_application(&other) => "other",
                Some(_) => "?",
                None => "null",
            };
            let mut rows = Vec::new();
            for (case, target) in [
                ("set null first", None),
                ("set app", Some(&app)),
                ("set same", Some(&app)),
                ("set other", Some(&other)),
                ("set null", None),
                ("set null again", None),
            ] {
                let _ = window.set_application(target);
                rows.push((case, format!("{} {}", who(&window), notes.take())));
            }
            for case in ["property set", "property same"] {
                let value = WindowPropertyValue::Application(Some(app.clone()));
                let _ = window.set_property("application", value);
                rows.push((case, notes.take()));
            }
            for (case, got) in rows {
                let mut want = table
                    .want(&format!("app|{} {case}", state.label()))
                    .to_owned();
                if state.destroyed() {
                    if let Some((_, named)) = DESTROYED_APP_ROWS.iter().find(|(n, _)| *n == case) {
                        want = (*named).to_owned();
                    }
                }
                sweep.check(case, state.label(), got, want);
            }
            let _ = window.set_application(None);
            window.widget().destroy();
        }
        sweep.finish();
    });
}

#[test]
fn resize_grip_stays_invisible_and_never_notifies_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let mut sweep = Sweep::new("resize grip");
        for state in STATES {
            let window = new_window(&scene, WindowType::Toplevel);
            let notes = Notes::watch(&window.widget());
            place(&scene, &window, state);
            notes.take();
            let mut rows = Vec::new();
            for (case, value) in [("set true", true), ("set false", false)] {
                window.set_has_resize_grip(value);
                let visible = i32::from(window.resize_grip_is_visible());
                rows.push((case, format!("{visible} {}", notes.take())));
            }
            if state == WindowState::Mapped {
                if let Some(native) = window.native_adapter() {
                    let _ = wait(&scene, native.resize(150.0, 120.0));
                }
                scene.settle_for(SETTLE);
                let visible = i32::from(window.resize_grip_is_visible());
                let names = notes.take();
                // Only resize-grip-visible is compared: a resize notifies other properties.
                let grip = if names.contains("resize-grip-visible") {
                    "[resize-grip-visible]"
                } else {
                    "[]"
                };
                rows.push(("resized", format!("{visible} {grip}")));
            }
            rows.push((
                "property",
                i32::from(window.resize_grip_is_visible()).to_string(),
            ));
            for (case, got) in rows {
                let key = format!("grip|{} {case}", state.label());
                sweep.check(case, state.label(), got.as_str(), table.want(&key));
            }
            window.widget().destroy();
        }
        sweep.finish();
    });
}
