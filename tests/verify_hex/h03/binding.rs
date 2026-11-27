//! Module: hex_toolkit.tests.verify_hex.h03.binding
//! Purpose: Prove the X11 window binding's ordered setup, reconciliation, controls, observations
//! and cleanup against real Xvfb windows.
//! Created: 2026-11-18
//! Architecture: A local Window drives a binding over a real X11Worker; the test polls the
//! binding's driver future by hand with bounded waits. An observer connection reads every
//! property and geometry the binding claims to have written. Event observations are fed with
//! exact core events for the binding's own native token.

use crate::hex_h03_support::{
    Gate, GateGuard, NATIVE_WAIT, connect, counting_waker, input_event, key, keymap, poll_once,
    read_property, root,
};
use hex_toolkit::Label;
use hex_toolkit::box_layout::BoxMeasurement;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::header_bar::{HeaderBar, HeaderBarChildAllocation, HeaderBarGeometry};
use hex_toolkit::input::InputOutcome;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowControlRequest};
use hex_toolkit::x11::{
    X11Event, X11EventKind, X11EventMask, X11FocusTime, X11InputKind, X11Window, X11WindowClass,
    X11WindowGeometry, X11WindowMapState,
};
use hex_toolkit::x11_input::{
    X11InputRoutingOutcome, X11KeyAction, X11SyntheticInputPolicy, X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{X11CoreKeyPolicy, X11KeyReleaseDisposition, X11KeyboardMapper};
use hex_toolkit::x11_window::{
    X11HeaderInputError, X11WindowBinding, X11WindowBindingError, X11WindowBindingState,
    X11WindowConfig, X11WindowDriver, X11WindowEventEffect,
};
use hex_toolkit::x11_worker::{MAX_X11_WORKER_REQUESTS, X11Operation, X11Worker, X11WorkerError};
use hex_toolkit::{Button, PixelRect};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 30,
    y: 40,
    width: 160,
    height: 90,
};
const MOVED: X11WindowGeometry = X11WindowGeometry {
    x: 70,
    y: 80,
    width: 200,
    height: 120,
};
const DRIVE_STEP: Duration = Duration::from_millis(2);
const INPUT_HINT_FLAG: u32 = 1;
const MOTIF_FUNCTIONS_FLAG: u32 = 1;
const MOTIF_DECORATIONS_FLAG: u32 = 2;
const MOTIF_ALL: u32 = 1;
const MOTIF_ALL_EXCEPT_CLOSE: u32 = 33;
const MIN_MAX_FLAGS: u32 = (1 << 4) | (1 << 5);

fn config(map: bool) -> X11WindowConfig {
    X11WindowConfig {
        geometry: GEOMETRY,
        events: X11EventMask::DEFAULT,
        class: X11WindowClass::new("hex-bound", "HexBound").unwrap(),
        map,
        close_time: X11FocusTime::current_time(),
    }
}

/// Polls the driver until the condition holds; the driver is Ready only once Closed.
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

fn words(observer: &mut hex_toolkit::x11::X11Connection, id: u32, name: &str) -> Vec<u32> {
    read_property(observer, id, name)
        .map(|property| property.words())
        .unwrap_or_default()
}

fn event(kind: X11EventKind) -> X11Event {
    X11Event {
        sequence: Some(4),
        synthetic: false,
        kind,
    }
}

fn started(window: &Window, map: bool) -> (X11WindowBinding, X11WindowDriver, X11Window) {
    let worker = X11Worker::from_connection(connect()).unwrap();
    let binding = X11WindowBinding::new(window, worker, config(map)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    assert!(
        drive_until(&mut driver, &binding, |binding| {
            binding.state() == X11WindowBindingState::Ready
        }),
        "binding stalled"
    );
    let native = binding.native_window().expect("created token");
    (binding, driver, native)
}

#[test]
fn binding_setup_orders_class_title_protocols_and_policy_hints_before_mapping() {
    let window = Window::new();
    window.set_title(Some("Bound title")).unwrap();
    window.set_resizable(false);
    window.set_deletable(false);
    window.set_accept_focus(false);
    let worker = X11Worker::from_connection(connect()).unwrap();
    let binding = X11WindowBinding::new(&window, worker.clone(), config(true)).unwrap();
    assert_eq!(binding.state(), X11WindowBindingState::Idle);
    assert!(binding.native_window().is_none());
    let mut driver = binding.drive().unwrap();
    assert!(matches!(
        binding.drive(),
        Err(X11WindowBindingError::DriverActive)
    ));
    let (_, waker) = counting_waker();
    assert!(poll_once(&mut driver, &waker).is_pending());
    assert_eq!(
        binding.state(),
        X11WindowBindingState::Idle,
        "no work before start"
    );
    binding.start().unwrap();
    assert!(matches!(
        binding.start(),
        Err(X11WindowBindingError::InvalidState)
    ));
    assert!(
        drive_until(&mut driver, &binding, |binding| {
            binding.state() == X11WindowBindingState::Ready
        }),
        "binding stalled"
    );
    let native = binding.native_window().unwrap();
    let mut observer = connect();
    assert_eq!(binding.native_root(), Some(observer.screen().root));
    let id = native.id();
    assert_eq!(
        read_property(&mut observer, id, "WM_CLASS").unwrap().bytes,
        b"hex-bound\0HexBound\0"
    );
    assert_eq!(
        read_property(&mut observer, id, "_NET_WM_NAME")
            .unwrap()
            .bytes,
        b"Bound title"
    );
    assert_eq!(
        words(&mut observer, id, "WM_PROTOCOLS"),
        vec![crate::hex_h03_support::atom(&mut observer, "WM_DELETE_WINDOW").id()]
    );
    let motif = words(&mut observer, id, "_MOTIF_WM_HINTS");
    assert_eq!(
        motif[0], MOTIF_FUNCTIONS_FLAG,
        "no titlebar keeps server decorations"
    );
    assert_eq!(motif[1], MOTIF_ALL_EXCEPT_CLOSE);
    assert_eq!(
        words(&mut observer, id, "WM_HINTS")[..2],
        [INPUT_HINT_FLAG, 0]
    );
    let normal = words(&mut observer, id, "WM_NORMAL_HINTS");
    assert_eq!(normal[0] & MIN_MAX_FLAGS, MIN_MAX_FLAGS);
    assert_eq!(normal[5..9], [160, 90, 160, 90]);
    let peer = observer.peer_window(id).unwrap();
    assert_eq!(
        observer.query_window_attributes(peer).unwrap().map_state,
        X11WindowMapState::Viewable
    );

    window.set_title(Some("Renamed")).unwrap();
    window.set_deletable(true);
    window.set_resizable(true);
    window.set_accept_focus(true);
    let titlebar = Label::new("titlebar");
    window
        .set_titlebar(Some(&OwnedWidget::new(titlebar.widget().clone())))
        .unwrap();
    assert!(
        drive_until(&mut driver, &binding, |_| {
            let mut probe = connect();
            let title =
                read_property(&mut probe, id, "_NET_WM_NAME").map(|property| property.bytes);
            let hints = words(&mut probe, id, "WM_HINTS");
            let normal = words(&mut probe, id, "WM_NORMAL_HINTS");
            let motif = words(&mut probe, id, "_MOTIF_WM_HINTS");
            title.as_deref() == Some(b"Renamed".as_slice())
                && hints.get(1) == Some(&1)
                && normal
                    .first()
                    .is_some_and(|flags| flags & MIN_MAX_FLAGS == 0)
                && motif.get(1) == Some(&MOTIF_ALL)
                && motif
                    .first()
                    .is_some_and(|flags| flags & MOTIF_DECORATIONS_FLAG != 0)
        }),
        "reconciliation stalled: {:?} {:?} {:?} {:?}",
        read_property(&mut observer, id, "_NET_WM_NAME").map(|property| property.bytes),
        words(&mut observer, id, "WM_HINTS"),
        words(&mut observer, id, "WM_NORMAL_HINTS"),
        words(&mut observer, id, "_MOTIF_WM_HINTS")
    );
    assert_eq!(binding.state(), X11WindowBindingState::Ready);
    assert_eq!(
        words(&mut observer, id, "_MOTIF_WM_HINTS")[2],
        0,
        "client titlebar"
    );

    binding.request_configure(MOVED).unwrap();
    assert!(matches!(
        binding.request_configure(X11WindowGeometry { width: 0, ..MOVED }),
        Err(X11WindowBindingError::InvalidGeometry)
    ));
    binding
        .request_control(WindowControlRequest::Minimize)
        .unwrap();
    assert!(
        drive_until(&mut driver, &binding, |_| {
            let mut probe = connect();
            let peer = probe.peer_window(id).unwrap();
            probe.query_window_geometry(peer).unwrap().geometry == MOVED
        }),
        "binding stalled"
    );

    binding.close();
    assert!(matches!(
        binding.request_control(WindowControlRequest::Close),
        Err(X11WindowBindingError::InvalidState)
    ));
    assert!(
        drive_until(&mut driver, &binding, |binding| {
            binding.state() == X11WindowBindingState::Closed
        }),
        "binding stalled"
    );
    assert_eq!(binding.state(), X11WindowBindingState::Closed);
    assert!(binding.native_window().is_none());
    assert!(binding.take_failure().is_none());
    let tree = observer.query_window_tree(root(&observer)).unwrap();
    assert!(!tree.children.iter().any(|child| child.id() == id));
    binding.close();
    assert_eq!(binding.state(), X11WindowBindingState::Closed);
    assert!(matches!(
        binding.start(),
        Err(X11WindowBindingError::InvalidState)
    ));
    drop(driver);
    let mut again = binding.drive().unwrap();
    assert!(poll_once(&mut again, &counting_waker().1).is_ready());
}

#[test]
fn binding_ingests_structural_observations_and_exact_damage_acknowledgement() {
    let window = Window::new();
    let (binding, mut driver, native) = started(&window, false);
    let id = native.id();
    let geometry = X11WindowGeometry {
        x: -2,
        y: 3,
        width: 99,
        height: 77,
    };
    assert_eq!(
        binding
            .ingest_event(
                native,
                &event(X11EventKind::Map {
                    event_window: id,
                    window: id,
                    override_redirect: false
                })
            )
            .unwrap(),
        X11WindowEventEffect::Mapped
    );
    assert_eq!(binding.observation().mapped, Some(true));
    assert_eq!(
        binding
            .ingest_event(
                native,
                &event(X11EventKind::Configure {
                    event_window: 0x123,
                    window: id,
                    above_sibling: 9,
                    geometry,
                    border_width: 1,
                    override_redirect: false
                })
            )
            .unwrap(),
        X11WindowEventEffect::Configured
    );
    let configuration = binding.observation().configuration.unwrap();
    assert_eq!(
        (
            configuration.event_window,
            configuration.geometry,
            configuration.above_sibling
        ),
        (0x123, geometry, 9)
    );
    let expose = event(X11EventKind::Expose {
        window: id,
        x: 0,
        y: 0,
        width: 5,
        height: 5,
        remaining: 0,
    });
    assert_eq!(
        binding.ingest_event(native, &expose).unwrap(),
        X11WindowEventEffect::Exposed
    );
    let seen = binding.observation().exposes;
    assert_eq!(
        binding.ingest_event(native, &expose).unwrap(),
        X11WindowEventEffect::Exposed
    );
    assert!(
        !binding.acknowledge_expose(seen),
        "a later Expose keeps the damage dirty"
    );
    assert!(binding.observation().dirty);
    assert!(binding.acknowledge_expose(seen + 1));
    assert!(!binding.observation().dirty);
    assert!(!binding.acknowledge_expose(seen + 1));
    let mut synthetic = expose.clone();
    synthetic.synthetic = true;
    assert_eq!(
        binding.ingest_event(native, &synthetic).unwrap(),
        X11WindowEventEffect::SyntheticObservation
    );
    assert!(!binding.observation().dirty);
    assert_eq!(
        binding
            .ingest_event(
                native,
                &event(X11EventKind::CloseRequested {
                    window: native,
                    time_ms: 0
                })
            )
            .unwrap(),
        X11WindowEventEffect::CloseOffered
    );
    assert_eq!(
        binding
            .ingest_event(
                native,
                &event(X11EventKind::TakeFocusRequested {
                    window: native,
                    time_ms: 0
                })
            )
            .unwrap(),
        X11WindowEventEffect::TakeFocusOffered
    );
    assert_eq!(
        binding.state(),
        X11WindowBindingState::Ready,
        "offers never close"
    );
    assert!(matches!(
        binding.ingest_event(
            native,
            &event(X11EventKind::Expose {
                window: id + 1,
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                remaining: 0
            })
        ),
        Err(X11WindowBindingError::EventMismatch)
    ));
    let mut stranger = connect();
    let foreign = crate::hex_h03_support::window(&mut stranger, X11EventMask::DEFAULT);
    assert!(matches!(
        binding.ingest_event(foreign, &expose),
        Err(X11WindowBindingError::ForeignWindow)
    ));
    assert_eq!(
        binding
            .ingest_event(
                native,
                &event(X11EventKind::Unmap {
                    event_window: id,
                    window: id,
                    from_configure: false
                })
            )
            .unwrap(),
        X11WindowEventEffect::Unmapped
    );
    let destroy = event(X11EventKind::Destroy {
        event_window: id,
        window: id,
    });
    let mut synthetic_destroy = destroy.clone();
    synthetic_destroy.synthetic = true;
    assert_eq!(
        binding.ingest_event(native, &synthetic_destroy).unwrap(),
        X11WindowEventEffect::SyntheticObservation
    );
    assert!(binding.native_window().is_some());
    assert_eq!(
        binding.ingest_event(native, &destroy).unwrap(),
        X11WindowEventEffect::Destroyed
    );
    assert!(binding.observation().destroyed);
    assert!(binding.native_window().is_none());
    assert_eq!(
        binding.ingest_event(native, &expose).unwrap(),
        X11WindowEventEffect::Unchanged
    );
    assert!(matches!(
        binding.request_configure(MOVED),
        Err(X11WindowBindingError::NativeDestroyed)
    ));
    assert!(
        drive_until(&mut driver, &binding, |binding| {
            binding.state() == X11WindowBindingState::Closed
        }),
        "binding stalled"
    );
    let mut observer = connect();
    let peer = observer.peer_window(id).unwrap();
    assert!(
        observer.query_window_geometry(peer).is_ok(),
        "a reported destroy is never re-sent for the retired token"
    );
}

#[test]
fn default_size_and_owner_loss_shape_the_binding_before_any_native_request() {
    let window = Window::new();
    window.set_default_size(300, -1).unwrap();
    let requests = BoxMeasurement {
        horizontal: RequestedSize::new(320, 400).unwrap(),
        vertical: RequestedSize::new(10, 100).unwrap(),
    };
    let worker = X11Worker::from_connection(connect()).unwrap();
    let scale = ScaleFactor::new(3, 2).unwrap();
    let (binding, logical) = X11WindowBinding::new_with_default_size(
        &window,
        worker.clone(),
        config(false),
        requests,
        scale,
    )
    .unwrap();
    assert_eq!(logical, PixelDimensions::new(320, 100).unwrap());
    assert_eq!(binding.state(), X11WindowBindingState::Idle);
    let huge = ScaleFactor::new(1000, 1).unwrap();
    assert!(matches!(
        X11WindowBinding::new_with_default_size(
            &window,
            worker.clone(),
            config(false),
            requests,
            huge
        ),
        Err(X11WindowBindingError::InvalidGeometry | X11WindowBindingError::Scaling(_))
    ));
    let mut driver = binding.drive().unwrap();
    binding.start().unwrap();
    assert!(
        drive_until(&mut driver, &binding, |binding| {
            binding.state() == X11WindowBindingState::Ready
        }),
        "binding stalled"
    );
    let id = binding.native_window().unwrap().id();
    let mut observer = connect();
    let peer = observer.peer_window(id).unwrap();
    let observed = observer.query_window_geometry(peer).unwrap().geometry;
    assert_eq!((observed.width, observed.height), (480, 150));
    assert_eq!(
        (observed.x, observed.y),
        (GEOMETRY.x, GEOMETRY.y),
        "the caller origin is kept"
    );
    assert_eq!(
        observer.query_window_attributes(peer).unwrap().map_state,
        X11WindowMapState::Unmapped
    );

    let zero = X11WindowConfig {
        geometry: X11WindowGeometry {
            width: 0,
            ..GEOMETRY
        },
        ..config(false)
    };
    assert!(matches!(
        X11WindowBinding::new(&window, worker.clone(), zero),
        Err(X11WindowBindingError::InvalidGeometry)
    ));
    let gone = Window::new();
    gone.widget().destroy();
    assert!(matches!(
        X11WindowBinding::new(&gone, worker.clone(), config(false)),
        Err(X11WindowBindingError::OwnerGone)
    ));
    drop(window);
    assert!(
        drive_until(&mut driver, &binding, |binding| {
            binding.state() == X11WindowBindingState::Closed
        }),
        "binding stalled"
    );
    assert!(
        observer.query_window_geometry(peer).is_err(),
        "owner loss destroys the window"
    );
    assert!(matches!(
        binding.start(),
        Err(X11WindowBindingError::OwnerGone)
    ));
}

#[test]
fn header_input_frames_route_titlebar_children_at_fractional_scale_and_retire_on_structure() {
    let window = Window::new();
    let header = HeaderBar::new().unwrap();
    header.widget().set_visible(true).unwrap();
    let button = Button::new("header action");
    button.widget().set_visible(true).unwrap();
    let clicks = Rc::new(Cell::new(0));
    let observed = Rc::clone(&clicks);
    button
        .connect_clicked(move |_| observed.set(observed.get() + 1))
        .unwrap();
    let child = header
        .pack_start(&OwnedWidget::new(button.clone()))
        .unwrap();
    window
        .set_titlebar(Some(&OwnedWidget::new(header.clone())))
        .unwrap();
    window.widget().set_visible(true).unwrap();
    let (binding, mut driver, native) = started(&window, true);
    let root = binding.native_root().unwrap();
    let metadata = X11WindowInputMetadata {
        root,
        eligible: true,
        event_bounds: PixelRect::new(0, 0, 160, 90).unwrap(),
        router_offset_x: 0,
        router_offset_y: 0,
        primary_button: 1,
        synthetic_input: X11SyntheticInputPolicy::Reject,
    };
    let geometry = HeaderBarGeometry {
        bounds: PixelRect::new(0, 0, 100, 20).unwrap(),
        children: vec![HeaderBarChildAllocation {
            id: child,
            rectangle: PixelRect::new(4, 4, 40, 12).unwrap(),
            drawable: true,
        }],
        center: None,
        drawable: true,
    };
    let scale = ScaleFactor::new(3, 2).unwrap();
    assert!(matches!(
        binding.install_header_input(
            &geometry,
            scale,
            X11WindowInputMetadata {
                root: root + 1,
                ..metadata
            }
        ),
        Err(X11HeaderInputError::ForeignRoot)
    ));
    let wide = HeaderBarGeometry {
        bounds: PixelRect::new(0, 0, 400, 20).unwrap(),
        ..geometry.clone()
    };
    let outside = binding.install_header_input(&wide, scale, metadata);
    assert!(
        matches!(outside, Err(X11HeaderInputError::GeometryOutsideWindow)),
        "{outside:?}"
    );
    let targets = binding
        .install_header_input(&geometry, scale, metadata)
        .unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].child, child);
    assert_eq!(
        targets[0].bounds,
        PixelRect::new(6, 6, 60, 18).unwrap(),
        "edges snap at 3/2"
    );
    assert_eq!(binding.header_input_targets().unwrap().len(), 1);
    let press = input_event(native, root, X11InputKind::ButtonPress, 1, 0, (10, 10));
    let release = input_event(native, root, X11InputKind::ButtonRelease, 1, 0, (10, 10));
    let ignore = |_: &hex_toolkit::x11::X11InputEvent| X11KeyAction::Ignore;
    assert!(matches!(
        binding.route_header_input(native, &press, ignore).unwrap(),
        X11InputRoutingOutcome::Routed(InputOutcome::Captured(target)) if target == targets[0].target
    ));
    assert!(matches!(
        binding
            .route_header_input(native, &release, ignore)
            .unwrap(),
        X11InputRoutingOutcome::Routed(InputOutcome::Activated(_))
    ));
    assert_eq!(clicks.get(), 1);
    assert!(
        !binding
            .set_header_input_focus(Some(targets[0].target))
            .unwrap(),
        "the press already focused it"
    );
    assert!(binding.set_header_input_focus(None).unwrap());
    assert!(
        binding
            .set_header_input_focus(Some(targets[0].target))
            .unwrap()
    );
    let rows: [&[u32]; 1] = [&[0xff0d, 0]];
    let mut mapper = X11KeyboardMapper::new(
        native,
        root,
        keymap(36, 2, &rows),
        X11CoreKeyPolicy::default(),
    )
    .unwrap();
    assert!(matches!(
        binding
            .route_header_keyboard(
                native,
                &key(native, root, true, 36, 0),
                &mut mapper,
                X11KeyReleaseDisposition::Genuine
            )
            .unwrap(),
        X11InputRoutingOutcome::Routed(InputOutcome::Activated(_))
    ));
    assert_eq!(clicks.get(), 2);
    assert!(matches!(
        binding.route_header_input(
            native,
            &event(X11EventKind::Expose {
                window: native.id(),
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                remaining: 0
            }),
            ignore
        ),
        Err(X11HeaderInputError::NotInputEvent)
    ));

    binding
        .ingest_event(
            native,
            &event(X11EventKind::Configure {
                event_window: native.id(),
                window: native.id(),
                above_sibling: 0,
                geometry: MOVED,
                border_width: 0,
                override_redirect: false,
            }),
        )
        .unwrap();
    assert!(
        binding.header_input_targets().is_none(),
        "a genuine configure retires the frame"
    );
    assert!(matches!(
        binding.route_header_input(native, &press, ignore),
        Err(X11HeaderInputError::StaleFrame)
    ));
    binding
        .install_header_input(&geometry, scale, metadata)
        .unwrap();
    assert!(binding.clear_header_input());
    assert!(!binding.clear_header_input());
    binding
        .install_header_input(&geometry, scale, metadata)
        .unwrap();
    window.set_titlebar(None).unwrap();
    assert!(matches!(
        binding.route_header_input(native, &press, ignore),
        Err(X11HeaderInputError::StaleFrame)
    ));
    binding.close();
    assert!(
        drive_until(&mut driver, &binding, |binding| {
            binding.state() == X11WindowBindingState::Closed
        }),
        "binding stalled"
    );
    assert!(matches!(
        binding.install_header_input(&geometry, scale, metadata),
        Err(X11HeaderInputError::Binding(
            X11WindowBindingError::InvalidState
        ))
    ));
}

#[test]
fn binding_retries_worker_backpressure_and_resumes_after_its_driver_is_dropped() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let worker = X11Worker::with_factory(move || {
        factory_gate.pass();
        Ok(connect())
    })
    .unwrap();
    let mut fillers: Vec<_> = (0..MAX_X11_WORKER_REQUESTS)
        .map(|_| worker.submit(X11Operation::Synchronize).unwrap())
        .collect();
    let window = Window::new();
    let binding = X11WindowBinding::new(&window, worker.clone(), config(false)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    let (wakes, waker) = counting_waker();
    assert!(poll_once(&mut driver, &waker).is_pending());
    assert!(matches!(
        binding.blocked_reason(),
        Some(X11WorkerError::Backpressure)
    ));
    assert_eq!(binding.state(), X11WindowBindingState::Starting);
    assert!(binding.native_window().is_none());
    guard.release();
    for filler in &mut fillers {
        assert!(crate::hex_h03_support::wait(filler).is_ok());
    }
    binding.nudge();
    assert!(wakes.count() >= 1, "nudge wakes the parked driver");
    assert!(poll_once(&mut driver, &waker).is_pending());
    assert!(
        binding.blocked_reason().is_none(),
        "the retained Create was admitted"
    );
    drop(driver);
    let mut resumed = binding.drive().unwrap();
    assert!(
        drive_until(&mut resumed, &binding, |binding| {
            binding.state() == X11WindowBindingState::Ready
        }),
        "binding stalled"
    );
    assert!(binding.native_window().is_some());
    worker.request_shutdown();
    binding
        .request_control(WindowControlRequest::Maximize)
        .unwrap();
    assert!(
        drive_until(&mut resumed, &binding, |binding| {
            binding.state() == X11WindowBindingState::Failed
        }),
        "binding stalled"
    );
    assert!(matches!(
        binding.take_failure(),
        Some(X11WindowBindingError::Worker(X11WorkerError::Closed))
    ));
    assert!(binding.take_failure().is_none());
}
