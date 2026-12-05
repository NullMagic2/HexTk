//! Module: hex_toolkit.tests.verify_hex.fc.window
//! Purpose: Prove resize-hint records of X11 window bindings: accepted hints keep the original
//! written values and request, a hint operation refused by a full worker is recorded once as
//! deferred and sent unchanged, a later policy change reconciles separately, and the record
//! list is bounded and taken once.
//! Created: 2026-12-02
//! Architecture: A local Window drives a binding over a real worker on the runner's Xvfb. As in
//! the a4 window_bounds tests, a blocker window's ReadNextMessage jobs hold the worker so that
//! synchronous jobs fill its capacity exactly when the hint stage is prepared.

use crate::hex_h03_support::{counting_waker, poll_once};
use crate::hex_h03b_support::{NATIVE_WAIT, atom, connect, read_property};
use hex_toolkit::PixelDimensions;
use hex_toolkit::window::Window;
use hex_toolkit::x11::{
    X11Connection, X11EventMask, X11FocusTime, X11NormalSizeHints, X11PropertyData, X11Window,
    X11WindowClass, X11WindowGeometry,
};
use hex_toolkit::x11_window::{
    MAX_RESIZE_HINT_RECORDS, X11ResizeHintRecord, X11WindowBinding, X11WindowBindingState,
    X11WindowConfig, X11WindowDriver,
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
const PRESS_TIME: u32 = 4242;
const MIN_MAX_FLAGS: u32 = (1 << 4) | (1 << 5);
/// Toggles beyond the record bound, so the oldest records are dropped.
const EXTRA_TOGGLES: usize = 3;

fn quiet_config() -> X11WindowConfig {
    X11WindowConfig {
        geometry: GEOMETRY,
        events: X11EventMask::from_bits(0).unwrap(),
        class: X11WindowClass::new("hex-fc", "HexFc").unwrap(),
        map: false,
        close_time: X11FocusTime::timestamp(PRESS_TIME).unwrap(),
    }
}

fn fixed() -> X11NormalSizeHints {
    X11NormalSizeHints::fixed(
        PixelDimensions::new(u32::from(GEOMETRY.width), u32::from(GEOMETRY.height)).unwrap(),
    )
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

/// Whether the observer sees min/max size flags (a fixed-size window).
fn shows_fixed(observer: &mut X11Connection, id: u32) -> bool {
    read_property(observer, id, "WM_NORMAL_HINTS")
        .map(|property| property.words())
        .and_then(|words| words.first().copied())
        .is_some_and(|flags| flags & MIN_MAX_FLAGS == MIN_MAX_FLAGS)
}

fn wait_status(future: &X11OperationFuture, status: X11OperationStatus) {
    let deadline = Instant::now() + NATIVE_WAIT;
    while future.status() != status {
        assert!(Instant::now() < deadline, "status {status:?} not reached");
        std::thread::sleep(STATUS_STEP);
    }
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

/// A worker shared with a blocker window whose property changes release held reads.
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

    fn read(&self) -> X11OperationFuture {
        self.worker.submit(X11Operation::ReadNextMessage).unwrap()
    }

    fn fill(&self, count: usize) -> Vec<X11OperationFuture> {
        (0..count)
            .map(|_| self.worker.submit(X11Operation::Synchronize).unwrap())
            .collect()
    }

    fn release(&mut self) {
        let target = self.observer.peer_window(self.blocker.id()).unwrap();
        let property = atom(&mut self.observer, "HEX_FC_RELEASE");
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
    let binding = X11WindowBinding::new(window, worker, quiet_config()).unwrap();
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

fn accepted(record: &X11ResizeHintRecord) -> Option<(X11NormalSizeHints, bool)> {
    match record {
        X11ResizeHintRecord::Accepted {
            hints, superseded, ..
        } => Some((*hints, *superseded)),
        X11ResizeHintRecord::Deferred { .. } => None,
    }
}

#[test]
fn accepted_resize_hints_keep_their_original_values_and_records_are_bounded() {
    let window = Window::new();
    let worker = X11Worker::from_connection(connect()).unwrap();
    let (binding, mut driver, id) = ready(&window, worker);
    let mut observer = connect();
    let (setup, dropped) = binding.take_resize_hint_records();
    assert_eq!(dropped, 0);
    assert_eq!(
        setup.iter().map(accepted).collect::<Vec<_>>(),
        [Some((X11NormalSizeHints::unconstrained(), false))],
        "setup wrote the resizable policy once"
    );
    let (empty, _) = binding.take_resize_hint_records();
    assert!(empty.is_empty(), "records are taken once");

    window.set_resizable(false);
    assert!(drive_until(&mut driver, &binding, |_| shows_fixed(
        &mut observer,
        id
    )));
    let (records, _) = binding.take_resize_hint_records();
    let [
        X11ResizeHintRecord::Accepted {
            hints,
            request,
            superseded: false,
        },
    ] = records.as_slice()
    else {
        panic!("one accepted write expected: {records:?}");
    };
    assert_eq!(*hints, fixed());
    assert!(request.sequence > 0, "the native request is kept");
    window.set_resizable(false);
    poll(&mut driver);
    assert!(
        binding.take_resize_hint_records().0.is_empty(),
        "an unchanged policy writes nothing"
    );

    let toggles = MAX_RESIZE_HINT_RECORDS + EXTRA_TOGGLES;
    for index in 0..toggles {
        let resizable = index % 2 == 0;
        window.set_resizable(resizable);
        assert!(drive_until(&mut driver, &binding, |_| shows_fixed(
            &mut observer,
            id
        ) != resizable));
    }
    let (records, dropped) = binding.take_resize_hint_records();
    assert_eq!(records.len(), MAX_RESIZE_HINT_RECORDS);
    assert_eq!(dropped, EXTRA_TOGGLES as u64, "older records are counted");
    let last = if (toggles - 1) % 2 == 0 {
        X11NormalSizeHints::unconstrained()
    } else {
        fixed()
    };
    assert_eq!(
        accepted(records.last().unwrap()),
        Some((last, false)),
        "the newest record is the last write"
    );
    closed(&mut driver, &binding);
    window.set_resizable(true);
    assert!(binding.take_resize_hint_records().0.is_empty());
}

#[test]
fn deferred_hints_are_sent_unchanged_and_a_later_change_reconciles_separately() {
    let mut held = Held::new();
    let window = Window::new();
    let (binding, mut driver, id) = ready(&window, held.worker.clone());
    binding.take_resize_hint_records();
    let mut observer = connect();
    assert!(!shows_fixed(&mut observer, id));

    let first = held.read();
    wait_status(&first, X11OperationStatus::Running);
    window.set_resizable(false);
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
    assert!(matches!(
        binding.blocked_reason(),
        Some(X11WorkerError::Backpressure)
    ));
    window.set_resizable(true);
    poll(&mut driver);
    poll(&mut driver);
    held.release();
    for job in &mut queued {
        assert!(crate::hex_a4_support::wait(job).is_ok());
    }
    assert!(drive_until(&mut driver, &binding, |_| shows_fixed(
        &mut observer,
        id
    )));
    assert!(drive_until(&mut driver, &binding, |_| !shows_fixed(
        &mut observer,
        id
    )));
    let (records, dropped) = binding.take_resize_hint_records();
    assert_eq!(dropped, 0);
    assert_eq!(
        records.first(),
        Some(&X11ResizeHintRecord::Deferred { hints: fixed() }),
        "the refused operation is recorded once, with its original hints"
    );
    let writes: Vec<_> = records.iter().filter_map(accepted).collect();
    assert_eq!(
        writes,
        [
            (fixed(), true),
            (X11NormalSizeHints::unconstrained(), false)
        ],
        "the stale write keeps its value; the latest policy reconciles after it"
    );
    assert_eq!(
        records
            .iter()
            .filter(|record| matches!(record, X11ResizeHintRecord::Deferred { .. }))
            .count(),
        1,
        "repeated polls at a full worker do not duplicate the deferral"
    );
    assert_eq!(binding.state(), X11WindowBindingState::Ready);
    for mut read in [first, second, third] {
        assert!(crate::hex_a4_support::wait(&mut read).is_ok());
    }
    assert!(eventually(|| binding.blocked_reason().is_none()));
    closed(&mut driver, &binding);
}
