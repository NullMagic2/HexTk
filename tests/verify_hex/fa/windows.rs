//! Module: hex_toolkit.tests.verify_hex.fa.windows
//! Purpose: Verify X11 window binding setup boundaries (merged decoration and close-button
//! Motif hints at the single initial Map, early setup failures that never reach Map), policy
//! changes after an accepted Map, and focus-query lifecycles on a scripted server.
//! Created: 2026-12-02
//! Architecture: A scripted window manager on the runner's Xvfb redirects root substructure so
//! the binding's MapWindow arrives as a MapRequest event (type 20, read raw), which marks the
//! exact point Map was processed; the redirect is removed on drop. Focus queries use FakeServer.

use crate::hex_h03_support::{counting_waker, poll_once};
use crate::hex_h03b_support::{FakeServer, NATIVE_WAIT, connect, read_property};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::x11::{
    X11Connection, X11Error, X11EventKind, X11EventMask, X11FocusRevert, X11FocusTime,
    X11ObservedFocus, X11ServerMessage, X11WindowClass, X11WindowGeometry,
};
use hex_toolkit::x11_window::{
    X11WindowBinding, X11WindowBindingState, X11WindowConfig, X11WindowDriver,
};
use hex_toolkit::x11_worker::X11Worker;
use std::time::{Duration, Instant};

const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 20,
    y: 30,
    width: 140,
    height: 70,
};
const STEP: Duration = Duration::from_millis(2);
const DRAIN: Duration = Duration::from_millis(5);
/// Quiet period after which no further MapRequest is expected.
const QUIET: Duration = Duration::from_millis(250);
/// Core MapRequest event code and the offset of its window field.
const MAP_REQUEST: u8 = 20;
const MAP_REQUEST_WINDOW: usize = 8;
const MOTIF_FUNCTIONS_FLAG: u32 = 1;
const MOTIF_DECORATIONS_FLAG: u32 = 2;
const MOTIF_ALL_EXCEPT_CLOSE: u32 = 33;
const MIN_MAX_FLAGS: u32 = (1 << 4) | (1 << 5);
/// A title above the 16 KiB property ceiling of one native write.
const OVERSIZED_TITLE: usize = 17 * 1024;
const PRESS_TIME: u32 = 4242;
/// Core PropertyNotify event code and the BadWindow error code.
const PROPERTY_NOTIFY: u8 = 28;
const BAD_WINDOW: u8 = 3;
const FAKE_WINDOW: u32 = 0x0040_0007;
const FAKE_ATOM: u32 = 99;
const POINTER_ROOT: u32 = 1;
const REVERT_PARENT: u8 = 2;

fn config(map: bool) -> X11WindowConfig {
    X11WindowConfig {
        geometry: GEOMETRY,
        events: X11EventMask::DEFAULT,
        class: X11WindowClass::new("hex-fa", "HexFa").unwrap(),
        map,
        close_time: X11FocusTime::timestamp(PRESS_TIME).unwrap(),
    }
}

/// Root substructure redirection; MapRequests are recorded and never granted.
struct Manager {
    connection: X11Connection,
    requests: Vec<u32>,
}

impl Manager {
    fn new() -> Self {
        let mut connection = connect();
        let root = connection.peer_window(connection.screen().root).unwrap();
        let mask = X11EventMask::from_bits(
            X11EventMask::SUBSTRUCTURE.bits() | X11EventMask::SUBSTRUCTURE_REDIRECT.bits(),
        )
        .unwrap();
        connection.set_peer_event_mask(root, mask).unwrap();
        assert!(connection.synchronize().unwrap().errors.is_empty());
        Self {
            connection,
            requests: Vec::new(),
        }
    }

    /// Read every pending event and record MapRequest windows.
    fn drain(&mut self) {
        while let Some(message) = self.connection.poll_message(DRAIN).unwrap() {
            if let X11ServerMessage::Event(event) = message {
                if let X11EventKind::Opaque { event_type, bytes } = event.kind {
                    if event_type == MAP_REQUEST {
                        let field = &bytes[MAP_REQUEST_WINDOW..MAP_REQUEST_WINDOW + 4];
                        self.requests
                            .push(u32::from_le_bytes(field.try_into().unwrap()));
                    }
                }
            }
        }
    }

    fn map_requests(&self, id: u32) -> usize {
        self.requests.iter().filter(|window| **window == id).count()
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        let root = self
            .connection
            .peer_window(self.connection.screen().root)
            .unwrap();
        let _ = self
            .connection
            .set_peer_event_mask(root, X11EventMask::from_bits(0).unwrap());
        let _ = self.connection.synchronize();
    }
}

/// Polls the binding and drains the manager until the condition holds or NATIVE_WAIT passes.
fn drive(
    driver: &mut X11WindowDriver,
    binding: &X11WindowBinding,
    manager: &mut Manager,
    mut done: impl FnMut(&X11WindowBinding, &Manager) -> bool,
) -> bool {
    let (_, waker) = counting_waker();
    let deadline = Instant::now() + NATIVE_WAIT;
    loop {
        let _ = poll_once(driver, &waker);
        manager.drain();
        if done(binding, manager) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(STEP);
    }
}

fn words(observer: &mut X11Connection, id: u32, name: &str) -> Vec<u32> {
    read_property(observer, id, name)
        .map(|property| property.words())
        .unwrap_or_default()
}

#[test]
fn close_policy_merges_with_client_decoration_before_the_single_initial_map() {
    let mut manager = Manager::new();
    let window = Window::new();
    let titlebar = Label::new("titlebar");
    window
        .set_titlebar(Some(&OwnedWidget::new(titlebar.widget().clone())))
        .unwrap();
    window.set_deletable(false);
    window.set_resizable(false);
    let worker = X11Worker::from_connection(connect()).unwrap();
    let binding = X11WindowBinding::new(&window, worker, config(true)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    assert!(drive(&mut driver, &binding, &mut manager, |binding, _| {
        binding.state() == X11WindowBindingState::Ready
    }));
    let id = binding.native_window().unwrap().id();
    assert!(drive(
        &mut driver,
        &binding,
        &mut manager,
        |_, manager| manager.map_requests(id) == 1
    ));
    let mut observer = connect();
    let motif = words(&mut observer, id, "_MOTIF_WM_HINTS");
    assert_eq!(
        motif[0],
        MOTIF_FUNCTIONS_FLAG | MOTIF_DECORATIONS_FLAG,
        "the close stage keeps the decoration stage's field"
    );
    assert_eq!(
        motif[1], MOTIF_ALL_EXCEPT_CLOSE,
        "close-button function hint"
    );
    assert_eq!(
        motif[2], 0,
        "a client-side titlebar removes server decorations"
    );
    let normal = words(&mut observer, id, "WM_NORMAL_HINTS");
    assert_eq!(normal[0] & MIN_MAX_FLAGS, MIN_MAX_FLAGS);
    std::thread::sleep(QUIET);
    manager.drain();
    assert_eq!(manager.map_requests(id), 1, "setup maps exactly once");
    binding.close();
    assert!(drive(&mut driver, &binding, &mut manager, |binding, _| {
        binding.state() == X11WindowBindingState::Closed
    }));
    window.widget().destroy();
}

#[test]
fn an_oversized_title_fails_setup_before_any_map_is_requested() {
    let mut manager = Manager::new();
    let window = Window::new();
    window
        .set_title(Some(&"t".repeat(OVERSIZED_TITLE)))
        .unwrap();
    let worker = X11Worker::from_connection(connect()).unwrap();
    let binding = X11WindowBinding::new(&window, worker, config(true)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    assert!(drive(&mut driver, &binding, &mut manager, |binding, _| {
        binding.state() == X11WindowBindingState::Failed
    }));
    assert!(binding.take_failure().is_some(), "the failure is reported");
    std::thread::sleep(QUIET);
    manager.drain();
    assert!(
        manager.requests.is_empty(),
        "a title failure stops setup before Map: {:?}",
        manager.requests
    );
    binding.close();
    assert!(drive(&mut driver, &binding, &mut manager, |binding, _| {
        binding.state() == X11WindowBindingState::Closed
    }));
    window.widget().destroy();
}

#[test]
fn policy_changes_after_an_accepted_map_reconcile_without_mapping_again() {
    let mut manager = Manager::new();
    let window = Window::new();
    window.set_deletable(true);
    window.set_resizable(true);
    let worker = X11Worker::from_connection(connect()).unwrap();
    let binding = X11WindowBinding::new(&window, worker, config(true)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    let mut native = None;
    assert!(drive(
        &mut driver,
        &binding,
        &mut manager,
        |binding, manager| {
            native = native.or_else(|| binding.native_window().map(|window| window.id()));
            native.is_some_and(|id| manager.map_requests(id) == 1)
        }
    ));
    let id = native.unwrap();
    window.set_deletable(false);
    window.set_resizable(false);
    window.set_deletable(true);
    window.set_deletable(false);
    assert!(drive(&mut driver, &binding, &mut manager, |binding, _| {
        if binding.state() != X11WindowBindingState::Ready {
            return false;
        }
        let mut probe = connect();
        let motif = words(&mut probe, id, "_MOTIF_WM_HINTS");
        let normal = words(&mut probe, id, "WM_NORMAL_HINTS");
        motif.get(1) == Some(&MOTIF_ALL_EXCEPT_CLOSE)
            && normal
                .first()
                .is_some_and(|flags| flags & MIN_MAX_FLAGS == MIN_MAX_FLAGS)
    }));
    std::thread::sleep(QUIET);
    manager.drain();
    assert_eq!(
        manager.map_requests(id),
        1,
        "the accepted Map stays once-only while later policy reconciles"
    );
    binding.close();
    assert!(drive(&mut driver, &binding, &mut manager, |binding, _| {
        binding.state() == X11WindowBindingState::Closed
    }));
    window.widget().destroy();
}

fn focus_reply(sequence: u16, focus: u32) -> Vec<u8> {
    crate::hex_h03_support::reply_packet(
        sequence,
        REVERT_PARENT,
        &crate::hex_h03_support::words(&[focus]),
        &[],
    )
}

#[test]
fn focus_queries_keep_prior_errors_once_defer_events_and_end_with_the_stream() {
    let (mut client, mut server) = FakeServer::open();
    let peer = client.peer_window(FAKE_WINDOW).unwrap();
    client
        .set_peer_event_mask(peer, X11EventMask::PROPERTY_CHANGED)
        .unwrap();
    let mut body = crate::hex_h03_support::words(&[FAKE_WINDOW, FAKE_ATOM, 1]);
    body.push(0);
    server.send(&crate::hex_h03_support::event_packet(
        PROPERTY_NOTIFY,
        0,
        1,
        &body,
    ));
    server.send(&crate::hex_h03_support::error_packet(
        BAD_WINDOW,
        1,
        FAKE_WINDOW,
        18,
    ));
    server.send(&focus_reply(2, POINTER_ROOT));
    let first = client.synchronize().unwrap();
    assert_eq!(
        first.errors.len(),
        1,
        "an error read while waiting is returned"
    );
    assert_eq!(first.errors[0].code, BAD_WINDOW);
    server.send(&focus_reply(3, 0));
    let state = client.get_input_focus().unwrap();
    assert_eq!(
        (state.focus, state.revert_to),
        (X11ObservedFocus::None, X11FocusRevert::Parent)
    );
    server.send(&focus_reply(4, POINTER_ROOT));
    assert!(
        client.synchronize().unwrap().errors.is_empty(),
        "a returned error is never replayed"
    );
    match client.poll_message(Duration::from_millis(50)).unwrap() {
        Some(X11ServerMessage::Event(event)) => assert!(
            matches!(
                event.kind,
                X11EventKind::PropertyChanged {
                    window: FAKE_WINDOW,
                    atom: FAKE_ATOM,
                    ..
                }
            ),
            "{event:?}"
        ),
        other => panic!("the deferred event survives the queries: {other:?}"),
    }
    server.send(&focus_reply(9, POINTER_ROOT));
    assert!(
        client.get_input_focus().is_err(),
        "a reply for another sequence is a framing failure"
    );
    assert!(client.is_closed());
    assert!(matches!(client.get_input_focus(), Err(X11Error::Closed)));
    assert!(matches!(client.synchronize(), Err(X11Error::Closed)));
}
