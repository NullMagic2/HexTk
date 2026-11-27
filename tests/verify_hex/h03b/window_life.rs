//! Module: hex_toolkit.tests.verify_hex.h03b.window_life
//! Purpose: Prove X11 window binding lifecycles: policy changes while setup is queued, hint
//! reconciliation scoped to changed policy, FIFO controls at a scripted manager, close and
//! owner or native destruction retiring further dispatch.
//! Created: 2026-11-25
//! Architecture: A local Window drives a binding over a real worker; a gated factory holds the
//! worker so local changes land while setup is queued. An observer reads properties and, for
//! controls, plays the window manager with root substructure redirection removed on drop.

use crate::hex_h03_support::{Gate, GateGuard, counting_waker, poll_once};
use crate::hex_h03b_support::{
    NATIVE_WAIT, atom, connect, input_event, key, keymap, next_event, read_property,
};
use hex_toolkit::header_bar::{HeaderBar, HeaderBarChildAllocation, HeaderBarGeometry};
use hex_toolkit::input::InputOutcome;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowControlRequest};
use hex_toolkit::x11::X11InputKind;
use hex_toolkit::x11::{
    X11Connection, X11Event, X11EventKind, X11EventMask, X11FocusTime, X11PropertyData,
    X11PropertyState, X11WindowClass, X11WindowGeometry,
};
use hex_toolkit::x11_input::{
    X11InputRoutingOutcome, X11KeyAction, X11SyntheticInputPolicy, X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{X11CoreKeyPolicy, X11KeyReleaseDisposition, X11KeyboardMapper};
use hex_toolkit::x11_window::X11HeaderInputError;
use hex_toolkit::x11_window::{
    X11WindowBinding, X11WindowBindingError, X11WindowBindingState, X11WindowConfig,
    X11WindowDriver, X11WindowEventEffect,
};
use hex_toolkit::x11_worker::X11Worker;
use hex_toolkit::{Button, PixelRect};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 12,
    y: 14,
    width: 150,
    height: 80,
};
const DRIVE_STEP: Duration = Duration::from_millis(2);
const QUIET: Duration = Duration::from_millis(200);
const INPUT_HINT_FLAG: u32 = 1;
const MOTIF_FUNCTIONS_FLAG: u32 = 1;
const MOTIF_ALL: u32 = 1;
const MIN_MAX_FLAGS: u32 = (1 << 4) | (1 << 5);
const PRESS_TIME: u32 = 777;
const EWMH_SOURCE: u32 = 1;
const ICONIC_STATE: u32 = 3;

fn config(map: bool) -> X11WindowConfig {
    X11WindowConfig {
        geometry: GEOMETRY,
        events: X11EventMask::DEFAULT,
        class: X11WindowClass::new("hex-life", "HexLife").unwrap(),
        map,
        close_time: X11FocusTime::timestamp(PRESS_TIME).unwrap(),
    }
}

fn drive_until(
    driver: &mut X11WindowDriver,
    binding: &X11WindowBinding,
    mut done: impl FnMut(&X11WindowBinding) -> bool,
) -> bool {
    let (_, waker) = counting_waker();
    let deadline = Instant::now() + NATIVE_WAIT;
    loop {
        let poll = poll_once(driver, &waker);
        if done(binding) || poll.is_ready() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(DRIVE_STEP);
    }
}

fn words(observer: &mut X11Connection, id: u32, name: &str) -> Vec<u32> {
    read_property(observer, id, name)
        .map(|property| property.words())
        .unwrap_or_default()
}

fn ready(window: &Window) -> (X11WindowBinding, X11WindowDriver, u32) {
    let worker = X11Worker::from_connection(connect()).unwrap();
    let binding = X11WindowBinding::new(window, worker, config(false)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Ready));
    let id = binding.native_window().unwrap().id();
    (binding, driver, id)
}

fn genuine(kind: X11EventKind) -> X11Event {
    X11Event {
        sequence: Some(9),
        synthetic: false,
        kind,
    }
}

/// Root redirection and _NET_SUPPORTED of a scripted manager, removed on drop.
struct Manager {
    connection: X11Connection,
}

impl Manager {
    fn new() -> Self {
        let mut connection = connect();
        let root = connection.peer_window(connection.screen().root).unwrap();
        let names = [
            "_NET_CLOSE_WINDOW",
            "_NET_WM_STATE",
            "_NET_WM_STATE_MAXIMIZED_VERT",
            "_NET_WM_STATE_MAXIMIZED_HORZ",
        ];
        let ids: Vec<u32> = names
            .iter()
            .map(|name| atom(&mut connection, name).id())
            .collect();
        let supported = atom(&mut connection, "_NET_SUPPORTED");
        let kind = atom(&mut connection, "ATOM");
        connection
            .change_peer_property(
                root,
                supported,
                kind,
                &X11PropertyData::from_words(ids).unwrap(),
            )
            .unwrap();
        connection
            .set_peer_event_mask(
                root,
                X11EventMask::from_bits(
                    X11EventMask::SUBSTRUCTURE.bits() | X11EventMask::SUBSTRUCTURE_REDIRECT.bits(),
                )
                .unwrap(),
            )
            .unwrap();
        assert!(connection.synchronize().unwrap().errors.is_empty());
        Self { connection }
    }

    fn quiet(&mut self) -> bool {
        crate::hex_h03b_support::quiet_events(&mut self.connection, QUIET)
            .iter()
            .all(|event| !matches!(event.kind, X11EventKind::ClientMessage { .. }))
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        let root = self
            .connection
            .peer_window(self.connection.screen().root)
            .unwrap();
        let supported = atom(&mut self.connection, "_NET_SUPPORTED");
        let _ = self.connection.delete_property(root, supported);
        let _ = self
            .connection
            .set_peer_event_mask(root, X11EventMask::from_bits(0).unwrap());
        let _ = self.connection.synchronize();
    }
}

#[test]
fn policy_changes_while_setup_is_queued_reach_the_server_as_final_values() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let worker = X11Worker::with_factory(move || {
        factory_gate.pass();
        Ok(connect())
    })
    .unwrap();
    let window = Window::new();
    window.set_deletable(false);
    window.set_accept_focus(false);
    window.set_resizable(true);
    let binding = X11WindowBinding::new(&window, worker, config(true)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    let (_, waker) = counting_waker();
    assert!(poll_once(&mut driver, &waker).is_pending());
    assert_eq!(binding.state(), X11WindowBindingState::Starting);
    window.set_deletable(true);
    window.set_deletable(false);
    window.set_deletable(true);
    window.set_accept_focus(true);
    window.set_resizable(false);
    guard.release();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Ready));
    let id = binding.native_window().unwrap().id();
    let mut observer = connect();
    let motif = words(&mut observer, id, "_MOTIF_WM_HINTS");
    assert_eq!(
        (motif[0] & MOTIF_FUNCTIONS_FLAG, motif[1]),
        (MOTIF_FUNCTIONS_FLAG, MOTIF_ALL),
        "the latest deletable value wins over queued history"
    );
    assert_eq!(
        words(&mut observer, id, "WM_HINTS")[..2],
        [INPUT_HINT_FLAG, 1]
    );
    let normal = words(&mut observer, id, "WM_NORMAL_HINTS");
    assert_eq!(normal[0] & MIN_MAX_FLAGS, MIN_MAX_FLAGS);
    assert_eq!(
        normal[5..9],
        [150, 80, 150, 80],
        "fixed size uses the initial geometry"
    );
    let peer = observer.peer_window(id).unwrap();
    assert_eq!(
        observer.query_window_attributes(peer).unwrap().map_state,
        hex_toolkit::x11::X11WindowMapState::Viewable,
        "Map ran after every policy stage"
    );

    observer
        .set_peer_event_mask(peer, X11EventMask::PROPERTY_CHANGED)
        .unwrap();
    observer.synchronize().unwrap();
    let normal_atom = atom(&mut observer, "WM_NORMAL_HINTS").id();
    let hints_atom = atom(&mut observer, "WM_HINTS").id();
    window.set_title(Some("unrelated revision")).unwrap();
    assert!(drive_until(&mut driver, &binding, |_| {
        let mut probe = connect();
        read_property(&mut probe, id, "_NET_WM_NAME").map(|property| property.bytes)
            == Some(b"unrelated revision".to_vec())
    }));
    let touched: Vec<u32> = crate::hex_h03b_support::quiet_events(&mut observer, QUIET)
        .into_iter()
        .filter_map(|event| match event.kind {
            X11EventKind::PropertyChanged { atom, .. } => Some(atom),
            _ => None,
        })
        .collect();
    assert!(
        !touched.contains(&normal_atom) && !touched.contains(&hints_atom),
        "an unrelated revision rewrites no policy hints: {touched:?}"
    );
    window.set_resizable(true);
    assert!(drive_until(&mut driver, &binding, |_| {
        let mut probe = connect();
        words(&mut probe, id, "WM_NORMAL_HINTS")
            .first()
            .is_some_and(|flags| flags & MIN_MAX_FLAGS == 0)
    }));
    let mut errors = Vec::new();
    assert!(next_event(&mut observer, &mut errors, |event| {
        matches!(event.kind, X11EventKind::PropertyChanged { atom, state: X11PropertyState::NewValue, .. } if atom == normal_atom)
    })
    .is_some());

    binding.close();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Closed));
    window.set_deletable(false);
    window.set_accept_focus(false);
    assert_eq!(binding.state(), X11WindowBindingState::Closed);
    assert!(binding.native_window().is_none());
    assert!(binding.take_failure().is_none());
}

#[test]
fn fixed_size_limits_are_checked_before_any_native_work() {
    let window = Window::new();
    window.set_resizable(false);
    let worker = X11Worker::from_connection(connect()).unwrap();
    let mut huge = config(false);
    huge.geometry.width = 16_385;
    assert!(matches!(
        X11WindowBinding::new(&window, worker.clone(), huge),
        Err(X11WindowBindingError::InvalidGeometry)
    ));
    let mut empty = config(false);
    empty.geometry.height = 0;
    assert!(matches!(
        X11WindowBinding::new(&window, worker.clone(), empty),
        Err(X11WindowBindingError::InvalidGeometry)
    ));
    window.set_resizable(true);
    let mut wide = config(false);
    wide.geometry.width = 16_385;
    let binding = X11WindowBinding::new(&window, worker.clone(), wide).unwrap();
    assert_eq!(
        binding.state(),
        X11WindowBindingState::Idle,
        "construction submits nothing"
    );
    assert!(binding.native_window().is_none());
    assert!(matches!(
        binding.request_control(WindowControlRequest::Maximize),
        Err(X11WindowBindingError::InvalidState)
    ));
    assert!(matches!(
        binding.request_configure(GEOMETRY),
        Err(X11WindowBindingError::InvalidState)
    ));
    binding.close();
    let mut driver = binding.drive().unwrap();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Closed));
    assert!(matches!(
        binding.start(),
        Err(X11WindowBindingError::InvalidState)
    ));
    window.widget().destroy();
    assert!(matches!(
        X11WindowBinding::new(&window, worker, config(false)),
        Err(X11WindowBindingError::OwnerGone)
    ));
}

#[test]
fn controls_reach_a_scripted_manager_in_order_and_close_drops_queued_ones() {
    let mut manager = Manager::new();
    let window = Window::new();
    let (binding, mut driver, id) = ready(&window);
    let state = atom(&mut manager.connection, "_NET_WM_STATE").id();
    let vertical = atom(&mut manager.connection, "_NET_WM_STATE_MAXIMIZED_VERT").id();
    let horizontal = atom(&mut manager.connection, "_NET_WM_STATE_MAXIMIZED_HORZ").id();
    let close = atom(&mut manager.connection, "_NET_CLOSE_WINDOW").id();
    let iconify = atom(&mut manager.connection, "WM_CHANGE_STATE").id();
    for action in [
        WindowControlRequest::Maximize,
        WindowControlRequest::Restore,
        WindowControlRequest::Minimize,
        WindowControlRequest::Close,
    ] {
        binding.request_control(action).unwrap();
    }
    let expected = [
        (state, [1, vertical, horizontal, EWMH_SOURCE, 0]),
        (state, [0, vertical, horizontal, EWMH_SOURCE, 0]),
        (iconify, [ICONIC_STATE, 0, 0, 0, 0]),
        (close, [PRESS_TIME, EWMH_SOURCE, 0, 0, 0]),
    ];
    let mut received = Vec::new();
    let deadline = Instant::now() + NATIVE_WAIT;
    while received.len() < expected.len() && Instant::now() < deadline {
        let (_, waker) = counting_waker();
        let _ = poll_once(&mut driver, &waker);
        let events =
            crate::hex_h03b_support::quiet_events(&mut manager.connection, DRIVE_STEP * 10);
        for event in events {
            if let X11EventKind::ClientMessage {
                window,
                message_type,
                data,
                ..
            } = event.kind
            {
                assert_eq!(window, id);
                let mut payload = [0; 5];
                for (index, word) in payload.iter_mut().enumerate() {
                    *word = u32::from_le_bytes(data[index * 4..index * 4 + 4].try_into().unwrap());
                }
                received.push((message_type, payload));
            }
        }
    }
    assert_eq!(
        received, expected,
        "controls dispatch in FIFO order with exact payloads"
    );
    assert_eq!(
        binding.state(),
        X11WindowBindingState::Ready,
        "Close advice is not local cleanup"
    );

    for _ in 0..3 {
        binding
            .request_control(WindowControlRequest::Maximize)
            .unwrap();
    }
    binding.close();
    assert!(matches!(
        binding.request_control(WindowControlRequest::Restore),
        Err(X11WindowBindingError::InvalidState)
    ));
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Closed));
    assert!(
        manager.quiet(),
        "controls queued before close are dropped, not sent"
    );
}

#[test]
fn owner_destruction_and_genuine_native_destroy_retire_dispatch() {
    let window = Window::new();
    let (binding, mut driver, id) = ready(&window);
    window.widget().destroy();
    assert!(matches!(
        binding.request_control(WindowControlRequest::Minimize),
        Err(X11WindowBindingError::OwnerGone)
    ));
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Closed));
    let mut observer = connect();
    let root = observer.peer_window(observer.screen().root).unwrap();
    let children = observer.query_window_tree(root).unwrap().children;
    assert!(
        !children.iter().any(|child| child.id() == id),
        "destroying the owner destroys the native window"
    );

    let second = Window::new();
    let (binding, mut driver, id) = ready(&second);
    let native = binding.native_window().unwrap();
    let other = connect()
        .create_window(GEOMETRY, X11EventMask::DEFAULT)
        .unwrap()
        .0;
    let destroy = |window: u32| X11EventKind::Destroy {
        event_window: window,
        window,
    };
    assert!(matches!(
        binding.ingest_event(other, &genuine(destroy(other.id()))),
        Err(X11WindowBindingError::ForeignWindow)
    ));
    assert!(matches!(
        binding.ingest_event(native, &genuine(destroy(id + 1))),
        Err(X11WindowBindingError::EventMismatch)
    ));
    let mut synthetic = genuine(destroy(id));
    synthetic.synthetic = true;
    assert_eq!(
        binding.ingest_event(native, &synthetic).unwrap(),
        X11WindowEventEffect::SyntheticObservation
    );
    assert!(
        !binding.observation().destroyed,
        "a synthetic destroy retires nothing"
    );
    binding.request_configure(GEOMETRY).unwrap();
    assert_eq!(
        binding.ingest_event(native, &genuine(destroy(id))).unwrap(),
        X11WindowEventEffect::Destroyed
    );
    assert_eq!(binding.state(), X11WindowBindingState::Closing);
    assert!(binding.native_window().is_none());
    assert!(matches!(
        binding.request_configure(GEOMETRY),
        Err(X11WindowBindingError::NativeDestroyed)
    ));
    assert!(matches!(
        binding.request_control(WindowControlRequest::Close),
        Err(X11WindowBindingError::NativeDestroyed)
    ));
    assert_eq!(
        binding.ingest_event(native, &genuine(destroy(id))).unwrap(),
        X11WindowEventEffect::Unchanged,
        "a second destroy changes nothing"
    );
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Closed));
    let observation = binding.observation();
    assert_eq!(
        (observation.destroyed, observation.mapped),
        (true, Some(false))
    );
    let peer = observer.peer_window(id).unwrap();
    assert_eq!(
        observer.query_window_geometry(peer).unwrap().geometry,
        GEOMETRY,
        "no Destroy or queued Configure was sent after an observed destruction"
    );
}

fn header_button(
    header: &HeaderBar,
    label: &str,
) -> (
    Button,
    hex_toolkit::header_bar::HeaderBarChildId,
    Rc<Cell<u32>>,
) {
    let button = Button::new(label);
    button.widget().set_visible(true).unwrap();
    let clicks = Rc::new(Cell::new(0));
    let seen = Rc::clone(&clicks);
    button
        .connect_clicked(move |_| seen.set(seen.get() + 1))
        .unwrap();
    let child = header
        .pack_start(&OwnedWidget::new(button.clone()))
        .unwrap();
    (button, child, clicks)
}

#[test]
fn header_frames_refuse_stale_dispatch_after_nested_callbacks_and_replacement() {
    let window = Window::new();
    let header = HeaderBar::new().unwrap();
    header.widget().set_visible(true).unwrap();
    let (first, first_child, first_clicks) = header_button(&header, "first");
    let (_second, second_child, second_clicks) = header_button(&header, "second");
    window
        .set_titlebar(Some(&OwnedWidget::new(header.clone())))
        .unwrap();
    window.widget().set_visible(true).unwrap();
    let (binding, mut driver, id) = ready(&window);
    let native = binding.native_window().unwrap();
    let root = binding.native_root().unwrap();
    let metadata = X11WindowInputMetadata {
        root,
        eligible: true,
        event_bounds: PixelRect::new(0, 0, 150, 80).unwrap(),
        router_offset_x: 0,
        router_offset_y: 0,
        primary_button: 1,
        synthetic_input: X11SyntheticInputPolicy::Reject,
    };
    let geometry = HeaderBarGeometry {
        bounds: PixelRect::new(0, 0, 100, 20).unwrap(),
        children: vec![
            HeaderBarChildAllocation {
                id: first_child,
                rectangle: PixelRect::new(0, 0, 40, 20).unwrap(),
                drawable: true,
            },
            HeaderBarChildAllocation {
                id: second_child,
                rectangle: PixelRect::new(50, 0, 40, 20).unwrap(),
                drawable: true,
            },
        ],
        center: None,
        drawable: true,
    };
    let unit = ScaleFactor::default();
    let original = binding
        .install_header_input(&geometry, unit, metadata)
        .unwrap();
    assert_eq!(original.len(), 2);
    let (first_target, second_target) = (original[0].target, original[1].target);
    assert_eq!(
        (original[0].child, original[1].child),
        (first_child, second_child)
    );
    let ignore = |_: &hex_toolkit::x11::X11InputEvent| X11KeyAction::Ignore;
    let click = |x: i16| {
        let press = input_event(native, root, X11InputKind::ButtonPress, 1, 0, (x, 5));
        let release = input_event(native, root, X11InputKind::ButtonRelease, 1, 0, (x, 5));
        let pressed = binding.route_header_input(native, &press, ignore);
        let released = binding.route_header_input(native, &release, ignore);
        (pressed, released)
    };

    let nested = binding.clone();
    let moved = Rc::new(Cell::new(false));
    let moved_flag = Rc::clone(&moved);
    first
        .connect_clicked(move |_| {
            if !moved_flag.replace(true) {
                nested.set_header_input_focus(Some(second_target)).unwrap();
            }
        })
        .unwrap();
    let rows: [&[u32]; 1] = [&[0xff0d, 0]];
    let mut mapper = X11KeyboardMapper::new(
        native,
        root,
        keymap(36, 2, &rows),
        X11CoreKeyPolicy::default(),
    )
    .unwrap();
    binding.set_header_input_focus(Some(first_target)).unwrap();
    let enter = binding
        .route_header_keyboard(
            native,
            &key(native, root, true, 36, 0),
            &mut mapper,
            X11KeyReleaseDisposition::Genuine,
        )
        .unwrap();
    assert!(
        matches!(enter, X11InputRoutingOutcome::Routed(InputOutcome::Activated(target)) if target == first_target)
    );
    assert_eq!(
        (first_clicks.get(), second_clicks.get()),
        (1, 0),
        "focus moved inside the callback never activates the new target for the outer key"
    );
    binding
        .route_header_keyboard(
            native,
            &key(native, root, false, 36, 0),
            &mut mapper,
            X11KeyReleaseDisposition::Genuine,
        )
        .unwrap();
    let enter = binding
        .route_header_keyboard(
            native,
            &key(native, root, true, 36, 0),
            &mut mapper,
            X11KeyReleaseDisposition::Genuine,
        )
        .unwrap();
    assert!(
        matches!(enter, X11InputRoutingOutcome::Routed(InputOutcome::Activated(target)) if target == second_target)
    );
    assert_eq!(
        second_clicks.get(),
        1,
        "the nested focus change applies to the next key"
    );

    let replacing = binding.clone();
    let replacement = HeaderBar::new().unwrap();
    replacement.widget().set_visible(true).unwrap();
    let swap_window = window.clone();
    let swap_header = replacement.clone();
    let swapped = Rc::new(Cell::new(false));
    let swapped_flag = Rc::clone(&swapped);
    first
        .connect_clicked(move |_| {
            if !swapped_flag.replace(true) {
                swap_window
                    .set_titlebar(Some(&OwnedWidget::new(swap_header.clone())))
                    .unwrap();
                assert!(
                    replacing.header_input_targets().is_none(),
                    "replacement retires the frame"
                );
            }
        })
        .unwrap();
    let (pressed, released) = click(10);
    assert!(matches!(
        pressed,
        Ok(X11InputRoutingOutcome::Routed(InputOutcome::Captured(_)))
    ));
    assert!(matches!(
        released,
        Ok(X11InputRoutingOutcome::Routed(InputOutcome::Activated(_)))
    ));
    assert!(swapped.get());
    assert_eq!(first_clicks.get(), 2);
    assert!(matches!(click(60).0, Err(X11HeaderInputError::StaleFrame)));
    assert_eq!(
        second_clicks.get(),
        1,
        "no dispatch through the replaced frame"
    );
    assert_eq!(
        (original[0].target, original[1].target),
        (first_target, second_target),
        "an earlier target snapshot stays immutable history"
    );
    let empty = HeaderBarGeometry {
        bounds: PixelRect::new(0, 0, 100, 20).unwrap(),
        children: Vec::new(),
        center: None,
        drawable: true,
    };
    assert!(
        binding
            .install_header_input(&empty, unit, metadata)
            .unwrap()
            .is_empty()
    );
    binding.close();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Closed));
    assert!(matches!(
        click(10).0,
        Err(X11HeaderInputError::StaleFrame | X11HeaderInputError::Binding(_))
    ));
    let _ = id;
}

#[test]
fn configure_intents_queued_during_setup_dispatch_in_order_after_ready() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let worker = X11Worker::with_factory(move || {
        factory_gate.pass();
        Ok(connect())
    })
    .unwrap();
    let window = Window::new();
    let binding = X11WindowBinding::new(&window, worker, config(false)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    let (_, waker) = counting_waker();
    assert!(poll_once(&mut driver, &waker).is_pending());
    let first = X11WindowGeometry {
        x: 5,
        y: 6,
        width: 70,
        height: 40,
    };
    let second = X11WindowGeometry {
        x: 9,
        y: 11,
        width: 90,
        height: 50,
    };
    binding.request_configure(first).unwrap();
    binding.request_configure(second).unwrap();
    guard.release();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .native_window()
        .is_some()));
    let id = binding.native_window().unwrap().id();
    let mut observer = connect();
    let peer = observer.peer_window(id).unwrap();
    observer
        .set_peer_event_mask(peer, X11EventMask::STRUCTURE)
        .unwrap();
    observer.synchronize().unwrap();
    let mut seen = Vec::new();
    let deadline = Instant::now() + NATIVE_WAIT;
    while seen.len() < 2 && Instant::now() < deadline {
        let (_, waker) = counting_waker();
        let _ = poll_once(&mut driver, &waker);
        for event in crate::hex_h03b_support::quiet_events(&mut observer, DRIVE_STEP * 10) {
            if let X11EventKind::Configure { geometry, .. } = event.kind {
                seen.push(geometry);
            }
        }
    }
    let current = observer.query_window_geometry(peer).unwrap().geometry;
    assert_eq!(current, second, "the last queued intent wins on the server");
    assert!(
        seen.is_empty() || seen.last() == Some(&second),
        "notifications end with the last request: {seen:?}"
    );
    assert_eq!(
        binding.observation().configuration,
        None,
        "requests are not observations"
    );
    binding.close();
    assert!(matches!(
        binding.request_configure(first),
        Err(X11WindowBindingError::InvalidState)
    ));
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Closed));
}
