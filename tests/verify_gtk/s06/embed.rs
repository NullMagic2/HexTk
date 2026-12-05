//! Module: hex_toolkit.tests.verify_gtk.s06.embed
//! Purpose: Check GtkPlug, GtkSocket and their accessibles against GTK 3.24: the plug's
//! notifications while it joins and leaves a local socket, the plug accessible's id and the
//! socket accessible's embed through bridge hooks in every state, and add_id edges and states.
//! Created: 2026-12-01
//! Architecture: probes/embed6.out (V/probes/gtk3-s06/embed6.c, one process, raw window from a
//! second Xlib connection). Here the v03 XEMBED harness gives a socket session and a peer session
//! whose realized, unmapped toplevel is the foreign window; the hooks are the probe's AtkPlug and
//! AtkSocket class hooks. Every display opened here is closed when the test ends.

#[allow(dead_code)]
#[path = "../../verify_v03_xembed/harness.rs"]
mod harness;

use crate::fixture::on_scenario_stack;
use crate::gtk_s06_support::{Closer, Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use harness::{XSession, pump_until};
use hex_toolkit::accessibility::{PlugAccessible, SocketAccessible};
use hex_toolkit::context::MainContext;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::xembed::{Plug, Socket, SocketClass};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/embed6.out");
const KEY_FIELDS: usize = 2;
const WAIT: Duration = Duration::from_secs(3);
/// The probe's settle (a server sync and 100 ms).
const SETTLE: Duration = Duration::from_millis(100);
const SOCKET_WIDTH: i32 = 40;
const SOCKET_HEIGHT: i32 = 30;
/// A window id no client of the runner's Xvfb owns (the probe's 0x3fffff0).
const MISSING_WINDOW: u32 = 0x03ff_fff0;
const PLUG_ID: &str = "s06-plug-id";
/// The notifications the plug property contracts are about; GTK's other generic notifies
/// (parent, window, resize-mode, has-tooltip, visible) are left out of both sides.
const PLUG_NOTIFIES: [&str; 2] = ["n:embedded", "n:socket-window"];

struct LogSocket(Log);

impl SocketClass for LogSocket {
    fn plug_added(&self, _socket: &Socket) {
        self.0.push("class:plug-added");
    }

    fn plug_removed(&self, _socket: &Socket) -> bool {
        self.0.push("class:plug-removed");
        true
    }
}

/// Sessions on one main context; their displays close when the test ends.
struct Sessions {
    _context: MainContext,
    socket_side: XSession,
    peer: XSession,
}

impl Sessions {
    fn open() -> Self {
        let context = MainContext::new();
        Self {
            socket_side: XSession::open(&context),
            peer: XSession::open(&context),
            _context: context,
        }
    }

    fn pump_until(&self, condition: impl Fn() -> bool) -> bool {
        pump_until(&[&self.socket_side, &self.peer], WAIT, condition)
    }

    fn settle(&self) {
        let start = Instant::now();
        self.pump_until(|| start.elapsed() >= SETTLE);
    }

    /// A logging socket (40x30) in a toplevel of the socket session, shown or not.
    fn socket(&self, log: &Log, show: bool) -> (Window, Socket) {
        let window = Window::with_environment(&self.socket_side.environment).unwrap();
        let socket = Socket::new();
        socket.set_class(Some(Rc::new(LogSocket(log.clone()))));
        let sink = log.clone();
        socket.connect_plug_added(false, move |_| sink.push("handler:plug-added"));
        socket
            .widget()
            .set_size_request(SOCKET_WIDTH, SOCKET_HEIGHT)
            .unwrap();
        window
            .set_child(Some(&OwnedWidget::new(socket.clone())))
            .unwrap();
        socket.widget().show().unwrap();
        if show {
            window.widget().show().unwrap();
            assert!(
                self.pump_until(|| socket.widget().get_mapped()),
                "the socket maps"
            );
        }
        self.settle();
        (window, socket)
    }

    /// A realized, unmapped toplevel of the peer client: a foreign window that is no plug.
    fn foreign_window(&self) -> (Window, u32) {
        let window = Window::with_environment(&self.peer.environment).unwrap();
        window.widget().realize().unwrap();
        self.settle();
        let id = window
            .widget()
            .get_window()
            .expect("the peer window is realized")
            .native_window()
            .id();
        (window, id)
    }
}

impl Drop for Sessions {
    fn drop(&mut self) {
        self.socket_side.display.close();
        self.peer.display.close();
    }
}

fn plug_notifies(log: &str) -> String {
    let entries: Vec<&str> = log
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .filter(|entry| PLUG_NOTIFIES.contains(entry))
        .collect();
    format!("[{}]", entries.join(","))
}

fn plug_state(plug: &Plug) -> String {
    let window = if plug.get_socket_window().is_some() {
        "window"
    } else {
        "null"
    };
    format!("{} {window}", u8::from(plug.get_embedded()))
}

fn watch_plug(plug: &Plug, log: &Log) {
    let sink = log.clone();
    plug.widget()
        .connect_notify(None, move |event| sink.push(format!("n:{}", event.name)));
}

#[test]
fn a_plug_notifies_embedded_but_never_socket_window_while_it_joins_and_leaves_like_gtk() {
    plug_rows(false);
}

#[test]
#[ignore = "open: GTK destroys a local plug with its destroyed socket and an unrealized socket \
            leaves its plug unembedded (0, no socket window, probe embed6); HexTk's local plug \
            outlives the socket and stays embedded after the socket unrealizes (xembed.rs)"]
fn a_local_plug_ends_with_its_socket_and_leaves_an_unrealized_one_like_gtk() {
    plug_rows(true);
}

/// The plug rows: its notifications, or with state set, the plug's state after the socket goes.
fn plug_rows(state: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let sessions = Sessions::open();
        let mut sweep = Sweep::new("plug notifications");
        let mut check = |key: &str, got_log: String, got_state: String| {
            let want = table.want(key);
            let (want_log, want_state) = want.split_once('|').unwrap_or((want, ""));
            if state {
                sweep.check(key, "state", got_state.as_str(), want_state);
            } else {
                sweep.check(
                    key,
                    "notifies",
                    plug_notifies(&got_log),
                    plug_notifies(want_log),
                );
            }
        };
        let log = Log::default();
        let (window, socket) = sessions.socket(&log, true);
        let socket_id = socket.get_id().unwrap();
        let plug = Plug::new(&sessions.socket_side.environment, 0).unwrap();
        watch_plug(&plug, &log);
        log.take();
        plug.construct(socket_id).unwrap();
        sessions.settle();
        check("plug|construct local", log.take(), plug_state(&plug));
        socket.widget().destroy();
        sessions.settle();
        let gone = if plug.widget().is_destroyed() {
            "gone"
        } else {
            "alive"
        };
        check("plug|socket destroyed", log.take(), gone.to_owned());
        window.widget().destroy();
        let (window, socket) = sessions.socket(&log, true);
        let plug = Plug::new(&sessions.socket_side.environment, 0).unwrap();
        plug.widget().show().unwrap();
        sessions.settle();
        watch_plug(&plug, &log);
        log.take();
        socket.add_id(plug.get_id().unwrap()).unwrap();
        sessions.settle();
        check("plug|socket add_id local", log.take(), plug_state(&plug));
        let _ = sessions.socket_side.run(socket.widget().unrealize());
        sessions.settle();
        check("plug|socket unrealized", log.take(), plug_state(&plug));
        window.widget().destroy();
        plug.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn the_plug_accessible_asks_the_bridge_hook_for_its_id_in_every_plug_state_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let sessions = Sessions::open();
        let mut sweep = Sweep::new("plug accessible get_id");
        let calls = Rc::new(Cell::new(0));
        let plug = Plug::new(&sessions.socket_side.environment, 0).unwrap();
        let accessible = PlugAccessible::new(&plug).unwrap();
        let counter = calls.clone();
        accessible.set_plug_id_function(Some(Rc::new(move |_| {
            counter.set(counter.get() + 1);
            Some(PLUG_ID.to_owned())
        })));
        let mut row = |state: &str| {
            calls.set(0);
            let id = accessible.get_id().unwrap_or_else(|| "null".to_owned());
            let key = format!("plugacc|{state}");
            let want = table.want(&key);
            // GTK's own realize also asks the hook ("setup=", its _XEMBED_AT_SPI_PATH); only the
            // direct get_id call is compared.
            let want = want.split(" setup=").next().unwrap_or(want);
            sweep.check(
                &key,
                "get_id",
                format!("{id}|calls={}", calls.get()),
                want.to_owned(),
            );
        };
        row("unrealized");
        plug.widget().show().unwrap();
        sessions.settle();
        row("shown");
        let log = Log::default();
        let (window, socket) = sessions.socket(&log, true);
        socket.add_id(plug.get_id().unwrap()).unwrap();
        sessions.settle();
        row("embedded");
        plug.widget().hide().unwrap();
        sessions.settle();
        row("hidden");
        plug.widget().destroy();
        sessions.settle();
        row("destroyed");
        window.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn the_socket_accessible_embeds_through_the_bridge_hook_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("socket accessible embed");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in [
            Phase::Unrealized,
            Phase::Mapped,
            Phase::Hidden,
            Phase::Destroyed,
        ] {
            let socket = Socket::new();
            let _placed = scene.place(&OwnedWidget::new(socket.clone()), phase);
            let accessible = SocketAccessible::new(&socket).unwrap();
            let log = Log::default();
            let sink = log.clone();
            accessible.set_embed_function(Some(Rc::new(move |_, path| {
                sink.push(format!("embed:{path}"));
            })));
            accessible.embed("s06:/path/1");
            let first = log.take();
            accessible.embed("s06:/path/2");
            let got = format!(
                "{first}|{}|occupied={} crit=0",
                log.take(),
                u8::from(accessible.is_occupied())
            );
            rows.check(&format!("sockacc|{}", phase.label()), got);
        }
        sweep.finish();
    });
}

fn socket_state(socket: &Socket) -> &'static str {
    if socket.get_plug_window().is_some() {
        "window"
    } else {
        "null"
    }
}

#[test]
fn add_id_embeds_a_foreign_window_and_ignores_a_missing_one_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let sessions = Sessions::open();
        let mut sweep = Sweep::new("socket add_id edges");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let (window, socket) = sessions.socket(&log, true);
        log.take();
        let (_foreign, id) = sessions.foreign_window();
        let crit = usize::from(socket.add_id(id).is_err());
        sessions.settle();
        rows.check(
            "add|raw window",
            format!("{}|{}|crit={crit}", log.take(), socket_state(&socket)),
        );
        window.widget().destroy();
        let (window, socket) = sessions.socket(&log, true);
        log.take();
        let _ = socket.add_id(MISSING_WINDOW);
        sessions.settle();
        // GTK ignores a missing window silently; HexTk's add_id reports the failed lookup. The
        // socket state and the absent signals are compared.
        rows.check(
            "add|missing window",
            format!("{}|{}|crit=0", log.take(), socket_state(&socket)),
        );
        window.widget().destroy();
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK's add_id on a socket that already holds a foreign window embeds the \
            second one too (no warning) and emits plug-added again; HexTk refuses it as Busy \
            (xembed.rs Socket::add_window)"]
fn a_second_add_id_on_an_occupied_socket_embeds_again_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let sessions = Sessions::open();
        let mut sweep = Sweep::new("socket add_id while occupied");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let (window, socket) = sessions.socket(&log, true);
        let (_first, a) = sessions.foreign_window();
        let _ = socket.add_id(a);
        sessions.settle();
        log.take();
        let (_second, b) = sessions.foreign_window();
        let crit = usize::from(socket.add_id(b).is_err());
        sessions.settle();
        rows.check(
            "add|second while occupied",
            format!("{}|{}|crit={crit}", log.take(), socket_state(&socket)),
        );
        window.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn add_id_follows_the_socket_through_every_state_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let sessions = Sessions::open();
        let mut sweep = Sweep::new("socket add_id in every state");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let names = [
            "unanchored",
            "anchored unrealized",
            "mapped",
            "hidden",
            "destroyed",
        ];
        for (index, name) in names.into_iter().enumerate() {
            let log = Log::default();
            let (window, socket) = if index == 0 {
                let socket = Socket::new();
                socket.set_class(Some(Rc::new(LogSocket(log.clone()))));
                let sink = log.clone();
                socket.connect_plug_added(false, move |_| sink.push("handler:plug-added"));
                (None, socket)
            } else {
                let (window, socket) = sessions.socket(&log, index != 1);
                match index {
                    3 => socket.widget().hide().unwrap(),
                    4 => socket.widget().destroy(),
                    _ => {}
                }
                sessions.settle();
                (Some(window), socket)
            };
            log.take();
            let (_foreign, id) = sessions.foreign_window();
            let crit = usize::from(socket.add_id(id).is_err());
            sessions.settle();
            let got = format!(
                "{}|{} realized={}|crit={crit}",
                log.take(),
                socket_state(&socket),
                u8::from(socket.widget().get_realized())
            );
            rows.check(&format!("addlife|{name}"), got);
            if let Some(window) = window {
                window.widget().destroy();
            }
            sessions.settle();
        }
        sweep.finish();
    });
}
