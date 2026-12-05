//! Module: hex_toolkit.tests.verify_hex.a4.window_bounds
//! Purpose: Prove X11 window binding boundaries: absent, non-Latin-1 and oversized titles,
//! titlebar presence flips, redundant and unpreparable resize policy, malformed WM_HINTS found
//! during setup, and stale policy operations retained across worker Backpressure before the
//! latest local policy is reconciled.
//! Created: 2026-11-29
//! Architecture: A local Window drives a binding over a real worker on the runner's Xvfb. The
//! worker is shared with a blocker window, so ReadNextMessage jobs released by blocker property
//! changes hold it and synchronous jobs fill its eight-request capacity at chosen stages; an
//! observer connection reads and writes properties as another client.

use crate::hex_h03_support::{counting_waker, poll_once};
use crate::hex_h03b_support::{NATIVE_WAIT, atom, connect, quiet_events, read_property};
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::x11::{
    X11Connection, X11Error, X11EventKind, X11EventMask, X11FocusTime, X11PropertyData, X11Window,
    X11WindowClass, X11WindowGeometry, X11WindowMapState,
};
use hex_toolkit::x11_window::{
    X11WindowBinding, X11WindowBindingError, X11WindowBindingState, X11WindowConfig,
    X11WindowDriver,
};
use hex_toolkit::x11_worker::{
    MAX_X11_WORKER_REQUESTS, X11Operation, X11OperationFuture, X11OperationResult,
    X11OperationStatus, X11Worker, X11WorkerError,
};
use std::time::{Duration, Instant};

const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 4,
    y: 6,
    width: 150,
    height: 80,
};
const DRIVE_STEP: Duration = Duration::from_millis(2);
const STATUS_STEP: Duration = Duration::from_millis(1);
const QUIET: Duration = Duration::from_millis(150);
const PRESS_TIME: u32 = 4242;
const MOTIF_FUNCTIONS_INDEX: usize = 1;
const MOTIF_DECORATIONS_FLAG: u32 = 1 << 1;
const MOTIF_ALL: u32 = 1;
const MOTIF_ALL_BUT_CLOSE: u32 = 1 | (1 << 5);
const WM_HINTS_INPUT_INDEX: usize = 1;
const MIN_MAX_FLAGS: u32 = (1 << 4) | (1 << 5);
const PROPERTY_LIMIT: usize = 16_384;
const MAX_FIXED_SIDE: u16 = 16_384;

/// Binding windows select no events, so nothing releases a held ReadNextMessage by accident.
fn quiet_config(map: bool, geometry: X11WindowGeometry) -> X11WindowConfig {
    X11WindowConfig {
        geometry,
        events: X11EventMask::from_bits(0).unwrap(),
        class: X11WindowClass::new("hex-a4", "HexA4").unwrap(),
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
            return done(binding);
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(DRIVE_STEP);
    }
}

fn poll(driver: &mut X11WindowDriver) {
    let (_, waker) = counting_waker();
    let _ = poll_once(driver, &waker);
}

fn words(observer: &mut X11Connection, id: u32, name: &str) -> Vec<u32> {
    read_property(observer, id, name)
        .map(|property| property.words())
        .unwrap_or_default()
}

fn bytes(observer: &mut X11Connection, id: u32, name: &str) -> Option<Vec<u8>> {
    read_property(observer, id, name).map(|property| property.bytes)
}

fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(DRIVE_STEP);
    }
    condition()
}

fn wait_status(future: &X11OperationFuture, status: X11OperationStatus) {
    let deadline = Instant::now() + NATIVE_WAIT;
    while future.status() != status {
        assert!(Instant::now() < deadline, "status {status:?} not reached");
        std::thread::sleep(STATUS_STEP);
    }
}

/// A worker shared by the binding and a blocker window whose property changes release reads.
struct Held {
    worker: X11Worker,
    blocker: X11Window,
    observer: X11Connection,
}

impl Held {
    fn new() -> Self {
        let worker = X11Worker::with_factory(|| Ok(connect())).unwrap();
        let blocker = match crate::hex_a4_support::run(
            &worker,
            X11Operation::Create {
                geometry: GEOMETRY,
                events: X11EventMask::PROPERTY_CHANGED,
            },
        ) {
            X11OperationResult::Created { window, .. } => window,
            other => panic!("unexpected {other:?}"),
        };
        crate::hex_a4_support::run(&worker, X11Operation::Synchronize);
        Self {
            worker,
            blocker,
            observer: connect(),
        }
    }

    /// Queues a ReadNextMessage; the first one runs at once and occupies the worker.
    fn read(&self) -> X11OperationFuture {
        self.worker.submit(X11Operation::ReadNextMessage).unwrap()
    }

    fn fill(&self, count: usize) -> Vec<X11OperationFuture> {
        (0..count)
            .map(|_| self.worker.submit(X11Operation::Synchronize).unwrap())
            .collect()
    }

    /// One blocker PropertyNotify releases exactly one running read.
    fn release(&mut self) {
        let target = self.observer.peer_window(self.blocker.id()).unwrap();
        let property = atom(&mut self.observer, "HEX_A4_RELEASE");
        let kind = atom(&mut self.observer, "STRING");
        self.observer
            .change_peer_property(
                target,
                property,
                kind,
                &X11PropertyData::from_bytes(b"go".to_vec()).unwrap(),
            )
            .unwrap();
        self.observer.synchronize().unwrap();
    }
}

fn ready(window: &Window, worker: X11Worker) -> (X11WindowBinding, X11WindowDriver, u32) {
    let binding = X11WindowBinding::new(window, worker, quiet_config(false, GEOMETRY)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Ready));
    let id = binding.native_window().unwrap().id();
    (binding, driver, id)
}

fn closed(driver: &mut X11WindowDriver, binding: &X11WindowBinding) {
    binding.close();
    assert!(drive_until(driver, binding, |binding| binding.state()
        == X11WindowBindingState::Closed));
}

fn exists(observer: &mut X11Connection, id: u32) -> bool {
    let root = observer.peer_window(observer.screen().root).unwrap();
    observer
        .query_window_tree(root)
        .unwrap()
        .children
        .iter()
        .any(|child| child.id() == id)
}

#[test]
fn titles_and_titlebar_presence_reconcile_absent_unicode_and_oversized_values() {
    let window = Window::new();
    let worker = X11Worker::from_connection(connect()).unwrap();
    let (binding, mut driver, id) = ready(&window, worker);
    let mut observer = connect();
    assert_eq!(
        bytes(&mut observer, id, "_NET_WM_NAME"),
        Some(Vec::new()),
        "an absent title is written as an empty UTF8 title"
    );
    assert_eq!(bytes(&mut observer, id, "WM_NAME"), Some(Vec::new()));

    window.set_title(Some("Ångström 日本")).unwrap();
    assert!(drive_until(&mut driver, &binding, |_| {
        bytes(&mut connect(), id, "_NET_WM_NAME") == Some("Ångström 日本".as_bytes().to_vec())
    }));
    assert_eq!(
        bytes(&mut observer, id, "WM_NAME"),
        Some(b"\xc5ngstr\xf6m ??".to_vec()),
        "the legacy STRING keeps Latin-1 and replaces the rest"
    );

    let header = HeaderBar::new().unwrap();
    window
        .set_titlebar(Some(&OwnedWidget::new(header.clone())))
        .unwrap();
    window.set_titlebar(None).unwrap();
    window.set_title(None).unwrap();
    assert!(drive_until(&mut driver, &binding, |binding| {
        binding.blocked_reason().is_none()
            && bytes(&mut connect(), id, "_NET_WM_NAME") == Some(Vec::new())
            && words(&mut connect(), id, "_MOTIF_WM_HINTS")
                .first()
                .is_some_and(|flags| flags & MOTIF_DECORATIONS_FLAG == 0)
    }));
    window
        .set_titlebar(Some(&OwnedWidget::new(header.clone())))
        .unwrap();
    assert!(drive_until(&mut driver, &binding, |_| {
        let motif = words(&mut connect(), id, "_MOTIF_WM_HINTS");
        motif[0] & MOTIF_DECORATIONS_FLAG != 0 && motif[2] == 0
    }));

    window.set_title(Some("kept")).unwrap();
    assert!(drive_until(&mut driver, &binding, |_| {
        bytes(&mut connect(), id, "WM_NAME") == Some(b"kept".to_vec())
    }));
    let oversized = "t".repeat(PROPERTY_LIMIT + 1);
    window.set_title(Some(&oversized)).unwrap();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Failed));
    match binding.take_failure() {
        Some(X11WindowBindingError::Worker(X11WorkerError::Connection(error))) => {
            assert!(matches!(*error, X11Error::Limit(_)), "{error:?}");
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        (
            bytes(&mut observer, id, "WM_NAME"),
            bytes(&mut observer, id, "_NET_WM_NAME")
        ),
        (Some(b"kept".to_vec()), Some(b"kept".to_vec())),
        "neither title property was replaced"
    );
    window.set_title(Some("later")).unwrap();
    poll(&mut driver);
    assert_eq!(
        bytes(&mut observer, id, "WM_NAME"),
        Some(b"kept".to_vec()),
        "a failed binding dispatches nothing more"
    );
    closed(&mut driver, &binding);
    assert!(!exists(&mut observer, id), "close still destroys it");
}

#[test]
fn resize_policy_rewrites_the_latest_value_once_and_refuses_unpreparable_fixed_sizes() {
    let window = Window::new();
    window.set_resizable(true);
    let worker = X11Worker::from_connection(connect()).unwrap();
    let (binding, mut driver, id) = ready(&window, worker);
    let mut observer = connect();
    let peer = observer.peer_window(id).unwrap();
    observer
        .set_peer_event_mask(peer, X11EventMask::PROPERTY_CHANGED)
        .unwrap();
    observer.synchronize().unwrap();
    let normal = atom(&mut observer, "WM_NORMAL_HINTS").id();
    window.set_resizable(false);
    window.set_resizable(true);
    let mut writes = 0;
    let count = |observer: &mut X11Connection| {
        quiet_events(observer, DRIVE_STEP * 5)
            .into_iter()
            .filter(|event| matches!(event.kind, X11EventKind::PropertyChanged { atom, .. } if atom == normal))
            .count()
    };
    assert!(drive_until(&mut driver, &binding, |_| {
        writes += count(&mut observer);
        writes >= 1
    }));
    let deadline = Instant::now() + QUIET;
    while Instant::now() < deadline {
        poll(&mut driver);
        writes += count(&mut observer);
    }
    assert!(
        words(&mut observer, id, "WM_NORMAL_HINTS")
            .first()
            .is_some_and(|flags| flags & MIN_MAX_FLAGS == 0),
        "the latest resizable policy is advertised"
    );
    assert_eq!(writes, 1, "a net-unchanged flip still reconciles once");
    closed(&mut driver, &binding);

    let wide = X11WindowGeometry {
        width: MAX_FIXED_SIDE + 1,
        ..GEOMETRY
    };
    let window = Window::new();
    window.set_resizable(true);
    let worker = X11Worker::from_connection(connect()).unwrap();
    let binding = X11WindowBinding::new(&window, worker, quiet_config(false, wide)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Ready));
    let id = binding.native_window().unwrap().id();
    let before = words(&mut observer, id, "WM_NORMAL_HINTS");
    window.set_resizable(false);
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Failed));
    assert!(matches!(
        binding.take_failure(),
        Some(X11WindowBindingError::InvalidGeometry)
    ));
    assert_eq!(
        words(&mut observer, id, "WM_NORMAL_HINTS"),
        before,
        "an unpreparable fixed size writes no hints"
    );
    closed(&mut driver, &binding);
}

#[test]
fn malformed_wm_hints_found_during_setup_fail_the_focus_stage_before_any_map() {
    let mut held = Held::new();
    let window = Window::new();
    window.set_accept_focus(false);
    let binding =
        X11WindowBinding::new(&window, held.worker.clone(), quiet_config(true, GEOMETRY)).unwrap();
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .native_window()
        .is_some()));
    let read = held.read();
    wait_status(&read, X11OperationStatus::Running);
    let id = binding.native_window().unwrap().id();
    let target = held.observer.peer_window(id).unwrap();
    let hints = atom(&mut held.observer, "WM_HINTS");
    held.observer
        .change_peer_property(
            target,
            hints,
            hints,
            &X11PropertyData::from_words(vec![1, 1]).unwrap(),
        )
        .unwrap();
    held.observer.synchronize().unwrap();
    held.release();
    assert!(drive_until(&mut driver, &binding, |binding| binding
        .state()
        == X11WindowBindingState::Failed));
    match binding.take_failure() {
        Some(X11WindowBindingError::Worker(X11WorkerError::Connection(error))) => {
            assert!(matches!(*error, X11Error::Invalid(_)), "{error:?}");
        }
        other => panic!("unexpected {other:?}"),
    }
    let mut observer = connect();
    assert_eq!(
        words(&mut observer, id, "WM_HINTS"),
        vec![1, 1],
        "the undersized record is refused, not replaced"
    );
    assert_eq!(
        words(&mut observer, id, "_MOTIF_WM_HINTS")[MOTIF_FUNCTIONS_INDEX],
        MOTIF_ALL,
        "the earlier close-function stage completed"
    );
    assert!(
        read_property(&mut observer, id, "WM_NORMAL_HINTS").is_none(),
        "later stages never ran"
    );
    let peer = observer.peer_window(id).unwrap();
    assert_eq!(
        observer.query_window_attributes(peer).unwrap().map_state,
        X11WindowMapState::Unmapped,
        "the initial Map was never sent"
    );
    closed(&mut driver, &binding);
    assert!(!exists(&mut observer, id));
}

#[derive(Clone, Copy, Debug)]
enum Policy {
    Close,
    AcceptFocus,
    Resizable,
}

impl Policy {
    fn change(self, window: &Window, stale: bool) {
        match self {
            Self::Close => window.set_deletable(!stale),
            Self::AcceptFocus => window.set_accept_focus(!stale),
            Self::Resizable => window.set_resizable(!stale),
        }
    }

    /// Whether the observer sees the stale (true) or the current (false) native value.
    fn shows(self, observer: &mut X11Connection, id: u32, stale: bool) -> bool {
        match self {
            Self::Close => {
                let motif = words(observer, id, "_MOTIF_WM_HINTS");
                let expected = if stale {
                    MOTIF_ALL_BUT_CLOSE
                } else {
                    MOTIF_ALL
                };
                motif.get(MOTIF_FUNCTIONS_INDEX) == Some(&expected)
            }
            Self::AcceptFocus => {
                words(observer, id, "WM_HINTS").get(WM_HINTS_INPUT_INDEX)
                    == Some(&u32::from(!stale))
            }
            Self::Resizable => words(observer, id, "WM_NORMAL_HINTS")
                .first()
                .is_some_and(|flags| (flags & MIN_MAX_FLAGS == MIN_MAX_FLAGS) == stale),
        }
    }
}

#[test]
fn stale_policy_operations_survive_backpressure_before_the_latest_policy_is_reconciled() {
    for policy in [Policy::Close, Policy::AcceptFocus, Policy::Resizable] {
        let mut held = Held::new();
        let window = Window::new();
        let (binding, mut driver, id) = ready(&window, held.worker.clone());
        let mut observer = connect();
        assert!(policy.shows(&mut observer, id, false), "{policy:?} setup");

        let first = held.read();
        wait_status(&first, X11OperationStatus::Running);
        policy.change(&window, true);
        poll(&mut driver);
        let second = held.read();
        let mut queued = held.fill(MAX_X11_WORKER_REQUESTS - 3);
        held.release();
        wait_status(&second, X11OperationStatus::Running);
        poll(&mut driver);
        let third = held.read();
        held.release();
        wait_status(&third, X11OperationStatus::Running);
        queued.extend(held.fill(MAX_X11_WORKER_REQUESTS - 1));
        poll(&mut driver);
        assert!(
            matches!(binding.blocked_reason(), Some(X11WorkerError::Backpressure)),
            "{policy:?}: the policy stage met a full worker"
        );
        policy.change(&window, false);
        poll(&mut driver);
        assert!(matches!(
            binding.blocked_reason(),
            Some(X11WorkerError::Backpressure)
        ));
        held.release();
        for job in &mut queued {
            assert!(crate::hex_a4_support::wait(job).is_ok());
        }
        poll(&mut driver);
        assert!(
            eventually(|| policy.shows(&mut connect(), id, true)),
            "{policy:?}: the retained original operation is sent unchanged"
        );
        assert!(
            drive_until(&mut driver, &binding, |_| policy.shows(
                &mut connect(),
                id,
                false
            )),
            "{policy:?}: the dirty policy reconciles to the latest value"
        );
        assert!(binding.blocked_reason().is_none());
        assert_eq!(binding.state(), X11WindowBindingState::Ready);
        for read in [first, second, third] {
            let mut read = read;
            assert!(crate::hex_a4_support::wait(&mut read).is_ok());
        }
        closed(&mut driver, &binding);
    }
}
