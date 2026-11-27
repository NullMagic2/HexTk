//! Module: hex_toolkit.tests.verify_v03_xembed.plug_local
//! Purpose: Verify same-process plug joining: child widget adoption, embedded and plug-added.
//! Created: 2026-11-13
//! Architecture: A socket inside a shown toplevel publishes its window ID; a plug of the same
//! environment constructed for that ID joins it as GTK's _gtk_plug_add_to_socket does.

use crate::v03_harness::{SETTLE, XSession, pump_until, settle, x_parent};
use hex_toolkit::context::MainContext;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::xembed::{
    Plug, PlugClass, PlugPropertyValue, Socket, SocketClass, XEmbedErrorKind,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

static SOCKET_NAMES: AtomicUsize = AtomicUsize::new(0);

// A window ID no client of a fresh Xvfb server owns (resource bases start far below it).
const UNUSED_WINDOW_ID: u32 = 0x7fff_fff0;

type Log = Rc<RefCell<Vec<String>>>;

fn log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

fn record(log: &Log, entry: &str) {
    log.borrow_mut().push(entry.to_owned());
}

fn entries(log: &Log) -> Vec<String> {
    log.borrow().clone()
}

/// A shown toplevel holding one shown socket, settled on the server.
struct Host {
    window: Window,
    socket: Socket,
}

fn shown_host(session: &XSession) -> Host {
    let window = Window::with_environment(&session.environment).expect("toplevel");
    let socket = Socket::new();
    window
        .set_child(Some(&OwnedWidget::new(socket.clone())))
        .expect("socket child");
    socket.widget().show().expect("socket shown");
    window.widget().show().expect("toplevel shown");
    settle(&[session]);
    Host { window, socket }
}

/// The plug is a direct child widget of the socket: its parent carries the socket's unique
/// name and the socket is its ancestor.
fn is_child_of(plug: &Plug, socket: &Socket) -> bool {
    let name = format!(
        "v03-socket-{}",
        SOCKET_NAMES.fetch_add(1, Ordering::Relaxed)
    );
    socket.widget().set_name(Some(&name)).expect("socket named");
    plug.widget()
        .container_parent()
        .is_some_and(|parent| &*parent.get_name() == name.as_str())
        && plug.widget().is_ancestor(&socket.widget()).unwrap_or(false)
}

struct PlugClassLog(Log);

impl PlugClass for PlugClassLog {
    fn embedded(&self, plug: &Plug) {
        let state = if plug.get_embedded() {
            "class:embedded"
        } else {
            "class:loose"
        };
        record(&self.0, state);
    }
}

struct SocketClassLog(Log, bool);

impl SocketClass for SocketClassLog {
    fn plug_added(&self, _socket: &Socket) {
        record(&self.0, "class:plug-added");
    }

    fn plug_removed(&self, _socket: &Socket) -> bool {
        record(&self.0, "class:plug-removed");
        self.1
    }
}

#[test]
fn socket_get_id_realizes_anchored_socket_and_refuses_unanchored() {
    let context = MainContext::new();
    let session = XSession::open(&context);
    let loose = Socket::new();
    assert!(!loose.widget().get_realized());
    let error = loose
        .get_id()
        .expect_err("a socket outside a toplevel has no ID");
    assert_eq!(error.kind, XEmbedErrorKind::NotAnchored);
    assert_eq!(
        loose.add_id(UNUSED_WINDOW_ID).expect_err("no adding").kind,
        XEmbedErrorKind::NotAnchored
    );
    assert!(loose.get_plug_window().is_none());

    let window = Window::with_environment(&session.environment).expect("toplevel");
    let socket = Socket::new();
    window
        .set_child(Some(&OwnedWidget::new(socket.clone())))
        .expect("socket child");
    assert!(!socket.widget().get_realized());
    let id = socket.get_id().expect("anchored socket realizes");
    assert!(socket.widget().get_realized());
    assert_ne!(id, 0);
    assert_eq!(socket.get_id().expect("stable ID"), id);
    let toplevel = window
        .widget()
        .get_window()
        .expect("toplevel window")
        .native_window()
        .id();
    assert_eq!(
        x_parent(id),
        Some(toplevel),
        "the socket owns a child X window"
    );
    assert!(socket.get_plug_window().is_none());
}

#[test]
fn plug_constructed_for_local_socket_becomes_its_child() {
    let context = MainContext::new();
    let session = XSession::open(&context);
    let host = shown_host(&session);
    let socket_id = host.socket.get_id().expect("socket ID");

    let events = log();
    let plug = Plug::new(&session.environment, 0).expect("unplugged plug");
    assert!(!plug.get_embedded());
    assert!(plug.get_socket_window().is_none());
    assert!(plug.widget().is_toplevel());
    plug.set_class(Some(Rc::new(PlugClassLog(events.clone()))));
    let sink = events.clone();
    plug.connect_embedded(false, move |plug| {
        let state = if plug.get_embedded() {
            "embedded"
        } else {
            "loose"
        };
        record(&sink, state);
    });
    let sink = events.clone();
    plug.connect_embedded(true, move |_| record(&sink, "after:embedded"));
    let sink = events.clone();
    plug.widget()
        .connect_notify(Some("embedded"), move |_| record(&sink, "notify"));
    let sink = events.clone();
    host.socket.connect_plug_added(false, move |socket| {
        let state = if socket.widget().get_realized() {
            "plug-added"
        } else {
            "early"
        };
        record(&sink, state);
    });
    host.socket
        .set_class(Some(Rc::new(SocketClassLog(events.clone(), true))));
    let sink = events.clone();
    host.socket
        .connect_plug_added(true, move |_| record(&sink, "after:plug-added"));

    plug.construct(socket_id).expect("same-process join");

    // gtk_plug_construct_for_display: _gtk_plug_add_to_socket emits embedded, notifies and
    // emits plug-added, then construct emits embedded and notifies once more.
    let once = ["embedded", "class:embedded", "after:embedded", "notify"];
    let added = ["plug-added", "class:plug-added", "after:plug-added"];
    let expected: Vec<String> = once
        .iter()
        .chain(added.iter())
        .chain(once.iter())
        .map(|entry| (*entry).to_owned())
        .collect();
    assert_eq!(entries(&events), expected);
    assert!(plug.get_embedded());
    assert!(
        !plug.widget().is_toplevel(),
        "a socket child is no toplevel"
    );
    assert!(is_child_of(&plug, &host.socket));
    let socket_window = plug.get_socket_window().expect("socket window");
    assert_eq!(socket_window.get_id(), socket_id);
    assert_eq!(socket_window.get_display(), session.display.identity());
    match plug.property("embedded") {
        Some(PlugPropertyValue::Embedded(true)) => {}
        _ => panic!("embedded property reads true"),
    }
    match plug.property("socket-window") {
        Some(PlugPropertyValue::SocketWindow(Some(window))) => {
            assert_eq!(window.get_id(), socket_id)
        }
        _ => panic!("socket-window property names the socket"),
    }
    assert!(plug.property("no-such-property").is_none());
    assert!(host.socket.take_failure().is_none());
    assert!(plug.take_failure().is_none());
    drop(host.window);
}

#[test]
fn local_plug_child_realizes_inside_the_socket_window() {
    let context = MainContext::new();
    let session = XSession::open(&context);
    let host = shown_host(&session);
    let socket_id = host.socket.get_id().expect("socket ID");
    let plug = Plug::new(&session.environment, socket_id).expect("joined plug");
    assert!(plug.get_embedded());
    plug.widget().show().expect("plug shown");
    pump_until(&[&session], SETTLE, || plug.widget().get_mapped());
    assert!(
        plug.widget().get_realized(),
        "a shown child of a mapped socket realizes"
    );
    assert!(plug.widget().get_mapped());
    let plug_id = plug.get_id().expect("plug window ID");
    assert_ne!(plug_id, socket_id);
    assert_eq!(
        x_parent(plug_id),
        Some(socket_id),
        "the plug window lives in the socket"
    );
    let allocation = plug.widget().allocation();
    let socket_allocation = host.socket.widget().allocation();
    assert_eq!(allocation.width, socket_allocation.width);
    assert_eq!(allocation.height, socket_allocation.height);
    assert!(plug.take_failure().is_none());
    assert!(host.socket.take_failure().is_none());
}

#[test]
fn plug_new_for_display_joins_and_constructs_like_new() {
    let context = MainContext::new();
    let session = XSession::open(&context);
    let host = shown_host(&session);
    let socket_id = host.socket.get_id().expect("socket ID");
    let plug = Plug::new_for_display(&session.environment, &session.display, socket_id)
        .expect("plug for display");
    assert!(plug.get_embedded());
    assert_eq!(
        plug.get_socket_window().map(|window| window.get_id()),
        Some(socket_id)
    );

    let loose = Plug::new_for_display(&session.environment, &session.display, 0)
        .expect("unplugged plug for display");
    assert!(!loose.get_embedded());
    loose
        .construct_for_display(&session.display, 0)
        .expect("zero is a no-op");
    assert!(!loose.get_embedded());
    let second = shown_host(&session);
    let second_id = second.socket.get_id().expect("second socket ID");
    loose
        .construct_for_display(&session.display, second_id)
        .expect("construct joins");
    assert!(loose.get_embedded());
    assert!(is_child_of(&loose, &second.socket));
}

#[test]
fn plug_construct_refuses_missing_and_non_socket_windows() {
    let context = MainContext::new();
    let session = XSession::open(&context);
    let host = shown_host(&session);
    let socket_id = host.socket.get_id().expect("socket ID");

    let plug = Plug::new(&session.environment, 0).expect("unplugged plug");
    let notified = log();
    let sink = notified.clone();
    plug.connect_embedded(false, move |_| record(&sink, "embedded"));
    plug.construct(UNUSED_WINDOW_ID)
        .expect("a missing window leaves the plug unplugged");
    assert!(!plug.get_embedded());
    assert!(plug.get_socket_window().is_none());

    // The toplevel's own window belongs to a widget that is no socket.
    let toplevel = host
        .window
        .widget()
        .get_window()
        .expect("toplevel window")
        .native_window()
        .id();
    let error = plug.construct(toplevel).expect_err("not a socket");
    assert_eq!(error.kind, XEmbedErrorKind::WrongNativeWindow);
    assert!(!plug.get_embedded());
    assert!(
        entries(&notified).is_empty(),
        "no embedded emission without a socket"
    );

    // After both refusals the plug still joins a real socket normally.
    plug.construct(socket_id).expect("join after refusals");
    assert!(plug.get_embedded());
    assert!(is_child_of(&plug, &host.socket));
    assert_eq!(entries(&notified), ["embedded", "embedded"]);
}

#[test]
fn embedded_and_plug_added_handlers_may_disconnect_during_emission() {
    let context = MainContext::new();
    let session = XSession::open(&context);
    let host = shown_host(&session);
    let socket_id = host.socket.get_id().expect("socket ID");
    let events = log();
    let plug = Plug::new(&session.environment, 0).expect("unplugged plug");
    let handler = Rc::new(RefCell::new(None));
    let sink = events.clone();
    let own = handler.clone();
    let id = plug.connect_embedded(false, move |plug| {
        record(&sink, "self-removing");
        if let Some(id) = own.borrow_mut().take() {
            assert!(plug.disconnect_embedded(id));
        }
    });
    handler.replace(Some(id));
    let sink = events.clone();
    plug.connect_embedded(false, move |_| record(&sink, "steady"));

    let added = Rc::new(RefCell::new(None));
    let sink = events.clone();
    let own = added.clone();
    let id = host.socket.connect_plug_added(false, move |socket| {
        record(&sink, "added-once");
        if let Some(id) = own.borrow_mut().take() {
            assert!(socket.disconnect_plug_added(id));
        }
    });
    added.replace(Some(id));

    plug.construct(socket_id).expect("join");
    assert_eq!(
        entries(&events),
        ["self-removing", "steady", "added-once", "steady"]
    );
    assert!(!plug.disconnect_embedded(id), "already gone");
    assert!(plug.get_embedded());
}

#[test]
fn unrealizing_the_socket_removes_its_local_plug() {
    let context = MainContext::new();
    let session = XSession::open(&context);
    let host = shown_host(&session);
    let socket_id = host.socket.get_id().expect("socket ID");
    let plug = Plug::new(&session.environment, socket_id).expect("joined plug");
    plug.widget().show().expect("plug shown");
    pump_until(&[&session], SETTLE, || plug.widget().get_realized());
    let events = log();
    host.socket
        .set_class(Some(Rc::new(SocketClassLog(events.clone(), false))));
    let sink = events.clone();
    host.socket.connect_plug_removed(false, move |socket| {
        let state = if socket.get_plug_window().is_none() {
            "removed"
        } else {
            "stale"
        };
        record(&sink, state);
        false
    });
    let sink = events.clone();
    host.socket.connect_plug_removed(true, move |_| {
        record(&sink, "after:removed");
        true
    });
    let sink = events.clone();
    plug.widget()
        .connect_notify(Some("embedded"), move |_| record(&sink, "notify"));

    host.window.widget().hide().expect("toplevel hidden");
    let unrealized = session.run(host.window.widget().unrealize());
    assert!(unrealized.is_ok());
    pump_until(&[&session], SETTLE, || !entries(&events).is_empty());

    // _gtk_plug_remove_from_socket: the plug leaves, then plug-removed runs until handled.
    assert_eq!(
        entries(&events),
        ["removed", "class:plug-removed", "after:removed"]
    );
    assert!(!plug.get_embedded());
    assert!(plug.get_socket_window().is_none());
    assert!(plug.widget().container_parent().is_none());
    assert!(
        plug.widget().is_toplevel(),
        "a removed plug is a toplevel again"
    );
    assert!(
        !host.socket.widget().is_destroyed(),
        "a handled removal keeps the socket"
    );
}

#[test]
fn unhandled_plug_removal_destroys_the_socket() {
    let context = MainContext::new();
    let session = XSession::open(&context);
    let host = shown_host(&session);
    let socket_id = host.socket.get_id().expect("socket ID");
    let plug = Plug::new(&session.environment, socket_id).expect("joined plug");
    let removed = log();
    let sink = removed.clone();
    host.socket.connect_plug_removed(false, move |_| {
        record(&sink, "removed");
        false
    });
    // GTK's gtk_widget_unrealize returns nothing; the socket destroying itself from its own
    // plug-removed default handler only makes this call report the destruction.
    let _ = session.run(host.socket.widget().unrealize());
    settle(&[&session]);
    assert_eq!(entries(&removed), ["removed"]);
    assert!(!plug.get_embedded());
    assert!(
        host.socket.widget().is_destroyed(),
        "GTK's default plug-removed handler destroys the socket"
    );
}
