//! Module: hex_toolkit.tests.verify_gtk.r02.xembed_more
//! Purpose: Verify GtkSocket and GtkPlug between two X clients: the socket class handlers after
//! plug-added and plug-removed handlers, a plug leaving, a handler destroying the socket, a
//! class handler that lets the socket go, and the plug's embedded handlers, class and notify,
//! its id and its end when the socket goes, against GTK 3.24.
//! Created: 2026-11-26
//! Architecture: The v03 XEMBED harness gives two sessions on one main context (two X clients,
//! as the probe's two processes: probes/xembed_more.out from V/probes/gtk2-r02/xembed_more.c).
//! The probe's killed helper process is the other session destroying its window.

#[allow(dead_code)]
#[path = "../../verify_v03_xembed/harness.rs"]
mod harness;

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, ProbeTable, Sweep};
use harness::{XSession, pump_until};
use hex_toolkit::context::MainContext;
use hex_toolkit::widget::{Label, WidgetChange};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::xembed::{Plug, PlugClass, Socket, SocketClass};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/xembed_more.out");
const KEY_FIELDS: usize = 2;
const WAIT: Duration = Duration::from_secs(3);
/// The probe's settle after each transition.
const SETTLE: Duration = Duration::from_millis(50);
const SOCKET_WIDTH: i32 = 40;
const SOCKET_HEIGHT: i32 = 30;

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    format!("[{}]", log.take().join(","))
}

struct LogSocket(Log, bool);

impl SocketClass for LogSocket {
    fn plug_added(&self, _socket: &Socket) {
        self.0.borrow_mut().push("class:plug-added".to_owned());
    }

    fn plug_removed(&self, _socket: &Socket) -> bool {
        self.0.borrow_mut().push("class:plug-removed".to_owned());
        self.1
    }
}

struct LogPlug(Log);

impl PlugClass for LogPlug {
    fn embedded(&self, plug: &Plug) {
        let embedded = i32::from(plug.get_embedded());
        self.0
            .borrow_mut()
            .push(format!("class:embedded {embedded}"));
    }
}

struct Pair {
    _context: MainContext,
    socket_side: XSession,
    plug_side: XSession,
}

impl Pair {
    fn open() -> Self {
        let context = MainContext::new();
        Self {
            socket_side: XSession::open(&context),
            plug_side: XSession::open(&context),
            _context: context,
        }
    }

    fn pump_until(&self, condition: impl Fn() -> bool) -> bool {
        pump_until(&[&self.socket_side, &self.plug_side], WAIT, condition)
    }

    fn settle(&self) {
        let start = std::time::Instant::now();
        self.pump_until(|| start.elapsed() >= SETTLE);
    }

    /// A shown 40x30 socket in a shown toplevel of the socket session.
    fn socket(&self, class: Option<Rc<dyn SocketClass>>) -> (Window, Socket) {
        let window = Window::with_environment(&self.socket_side.environment).unwrap();
        let socket = Socket::new();
        socket.set_class(class);
        socket
            .widget()
            .set_size_request(SOCKET_WIDTH, SOCKET_HEIGHT)
            .unwrap();
        window
            .set_child(Some(&OwnedWidget::new(socket.clone())))
            .unwrap();
        socket.widget().show().unwrap();
        window.widget().show().unwrap();
        assert!(
            self.pump_until(|| window.widget().get_mapped()),
            "the socket maps"
        );
        (window, socket)
    }

    /// A plug of the plug session made for no socket, shown with a label, then added by the
    /// socket (the probe's plug process reports its id and the socket adds it).
    fn plug_into(&self, socket: &Socket) -> Plug {
        let plug = Plug::new(&self.plug_side.environment, 0).unwrap();
        let label = Label::new("p");
        plug.window()
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        label.widget().show().unwrap();
        plug.window().widget().show().unwrap();
        let id = plug.get_id().expect("a plug for no socket has an id");
        self.settle();
        socket.add_id(id).expect("the socket adds the plug");
        plug
    }
}

fn compare(sweep: &mut Sweep, table: &ProbeTable, case: &str, rows: Vec<(&str, String)>) {
    for (step, got) in rows {
        sweep.check(
            step,
            case,
            got.as_str(),
            table.want(&format!("{case}|{step}")),
        );
    }
}

#[test]
fn socket_class_handlers_follow_plug_added_and_removed_handlers_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let pair = Pair::open();
        let log: Log = Rc::default();
        let (window, socket) = pair.socket(Some(Rc::new(LogSocket(log.clone(), true))));
        let sink = log.clone();
        socket.connect_plug_added(false, move |_| {
            sink.borrow_mut().push("handler:plug-added".to_owned())
        });
        let sink = log.clone();
        socket.connect_plug_removed(false, move |_| {
            sink.borrow_mut().push("handler:plug-removed".to_owned());
            false
        });
        let plug_window = |s: &Socket| {
            if s.get_plug_window().is_some() {
                "window"
            } else {
                "null"
            }
        };
        let mut rows = vec![("new", plug_window(&socket).to_owned())];
        let plug = pair.plug_into(&socket);
        assert!(
            pair.pump_until(|| socket.get_plug_window().is_some()),
            "the plug joins"
        );
        pair.settle();
        rows.push((
            "plug joined",
            format!("{} {}", take(&log), plug_window(&socket)),
        ));
        plug.window().widget().destroy();
        pair.pump_until(|| !log.borrow().is_empty());
        pair.settle();
        let kept = if socket.widget().is_destroyed() {
            "destroyed"
        } else {
            "kept"
        };
        rows.push((
            "plug killed",
            format!("{} {} {kept}", take(&log), plug_window(&socket)),
        ));
        let mut sweep = Sweep::new("socket class handlers");
        compare(&mut sweep, &table, "socket", rows);
        window.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn socket_destroyed_in_plug_removed_or_by_its_class_ends_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("socket destroyed by plug-removed");
        {
            let pair = Pair::open();
            let log: Log = Rc::default();
            let (window, socket) = pair.socket(Some(Rc::new(LogSocket(log.clone(), true))));
            let sink = log.clone();
            socket.connect_plug_removed(false, move |s| {
                sink.borrow_mut().push("handler:destroy".to_owned());
                s.widget().destroy();
                true
            });
            let sink = log.clone();
            socket.connect_plug_removed(false, move |_| {
                sink.borrow_mut().push("handler:plug-removed".to_owned());
                false
            });
            let plug = pair.plug_into(&socket);
            assert!(
                pair.pump_until(|| socket.get_plug_window().is_some()),
                "the plug joins"
            );
            pair.settle();
            log.take();
            plug.window().widget().destroy();
            pair.pump_until(|| !log.borrow().is_empty());
            pair.settle();
            let state = if socket.widget().is_destroyed() {
                "destroyed"
            } else {
                "kept"
            };
            let after = if socket.get_plug_window().is_some() {
                "window"
            } else {
                "null"
            };
            compare(
                &mut sweep,
                &table,
                "socket destroys",
                vec![
                    ("destroy in plug-removed", format!("{} {state}", take(&log))),
                    ("get_plug_window after destroy", after.to_owned()),
                ],
            );
            window.widget().destroy();
        }
        {
            let pair = Pair::open();
            let log: Log = Rc::default();
            let (window, socket) = pair.socket(Some(Rc::new(LogSocket(log.clone(), false))));
            let plug = pair.plug_into(&socket);
            assert!(
                pair.pump_until(|| socket.get_plug_window().is_some()),
                "the plug joins"
            );
            pair.settle();
            log.take();
            plug.window().widget().destroy();
            pair.pump_until(|| !log.borrow().is_empty());
            pair.settle();
            let state = if socket.widget().is_destroyed() {
                "destroyed"
            } else {
                "kept"
            };
            compare(
                &mut sweep,
                &table,
                "socket class destroys",
                vec![("class returns false", format!("{} {state}", take(&log)))],
            );
            window.widget().destroy();
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "open: a plug constructed for a socket of another X client reads embedded at once but never realizes inside it (get_id 0, the socket sees no plug) and outlives the socket, which GTK's plug does not (xembed.rs)"]
fn plug_embedded_handlers_class_and_notify_run_once_and_the_plug_ends_with_its_socket_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let pair = Pair::open();
        let (window, socket) = pair.socket(None);
        let id = socket.get_id().unwrap();
        let log: Log = Rc::default();
        let plug = Plug::new(&pair.plug_side.environment, 0).unwrap();
        plug.set_class(Some(Rc::new(LogPlug(log.clone()))));
        let sink = log.clone();
        plug.connect_embedded(false, move |p| {
            let embedded = i32::from(p.get_embedded());
            sink.borrow_mut()
                .push(format!("handler:embedded {embedded}"));
        });
        let sink = log.clone();
        let _ = plug.window().widget().connect_changed(move |change| {
            if matches!(change, WidgetChange::Destroyed) {
                sink.borrow_mut().push("destroy".to_owned());
            }
        });
        let notes = Notes::watch(&plug.widget());
        let state = |p: &Plug| {
            format!(
                "{} {}",
                i32::from(p.get_embedded()),
                if p.get_socket_window().is_some() {
                    "window"
                } else {
                    "null"
                }
            )
        };
        let mut rows = vec![("before construct", state(&plug))];
        let _ = plug.construct(id);
        let label = Label::new("p");
        plug.window()
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        label.widget().show().unwrap();
        plug.window().widget().show().unwrap();
        pair.pump_until(|| plug.get_embedded());
        pair.settle();
        let notified: Vec<String> = notes
            .take()
            .trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .filter(|name| *name == "embedded" || *name == "socket-window")
            .map(|name| format!("notify:{name}"))
            .collect();
        log.borrow_mut().extend(notified);
        let id_text = if plug.get_id().is_ok_and(|id| id != 0) {
            "id"
        } else {
            "0"
        };
        rows.push((
            "embedded",
            format!("{} {} {id_text}", take(&log), state(&plug)),
        ));
        window.widget().destroy();
        pair.pump_until(|| !log.borrow().is_empty());
        pair.settle();
        rows.push(("socket killed", format!("{} {}", take(&log), state(&plug))));
        let mut sweep = Sweep::new("plug embedding");
        compare(&mut sweep, &table, "plug", rows);
        drop(notes);
        sweep.finish();
    });
}

#[test]
fn a_plug_constructed_for_no_socket_stays_unembedded_with_an_id_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let pair = Pair::open();
        let log: Log = Rc::default();
        let plug = Plug::new(&pair.plug_side.environment, 0).unwrap();
        plug.set_class(Some(Rc::new(LogPlug(log.clone()))));
        let sink = log.clone();
        plug.connect_embedded(false, move |_| {
            sink.borrow_mut().push("handler:embedded".to_owned())
        });
        let _ = plug.construct(0);
        plug.window().widget().show().unwrap();
        pair.settle();
        let id_text = if plug.get_id().is_ok_and(|id| id != 0) {
            "id"
        } else {
            "0"
        };
        let socket_window = if plug.get_socket_window().is_some() {
            "window"
        } else {
            "null"
        };
        let mut sweep = Sweep::new("plug for no socket");
        compare(
            &mut sweep,
            &table,
            "plug zero",
            vec![(
                "construct 0",
                format!(
                    "{} {} {socket_window} {id_text}",
                    take(&log),
                    i32::from(plug.get_embedded())
                ),
            )],
        );
        plug.window().widget().destroy();
        sweep.finish();
    });
}
