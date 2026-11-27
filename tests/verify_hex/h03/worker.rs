//! Module: hex_toolkit.tests.verify_hex.h03.worker
//! Purpose: Prove the X11 worker's admission, lifecycle, completion, polling and native jobs.
//! Created: 2026-11-18
//! Architecture: Gated factories hold the worker before it owns a connection, so queue states
//! are observed deterministically; the gate then lets the real Xvfb connection run the jobs.
//! Polling scenarios run the worker on a fake-server connection whose packets the test writes.
//! An observer connection checks every native effect a job claims.

use crate::hex_h03_support::{
    EXPOSE_CODE, FakeServer, Gate, GateGuard, NATIVE_WAIT, PREDEFINED_ATOM, atom, atom_name,
    connect, counting_waker, event_packet, peer, poll_once, read_property, root, wait, words,
};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::x11::{
    X11ClientDecoration, X11CloseButtonPolicy, X11Error, X11EventMask, X11FocusDestination,
    X11FocusRevert, X11FocusTime, X11GpuProtocol, X11GpuProtocolVersion, X11ImagePosition,
    X11NormalSizeHints, X11ObservedFocus, X11ServerMessage, X11Window, X11WindowClass,
    X11WindowControl, X11WindowGeometry, X11WindowTitle, X11WmInputModel,
};
use hex_toolkit::x11_worker::{
    MAX_X11_WORKER_POLL_MESSAGES, MAX_X11_WORKER_REQUESTS, X11AdmissionError, X11MessagePollStop,
    X11Operation, X11OperationFuture, X11OperationResult, X11OperationStatus, X11Worker,
    X11WorkerError,
};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 5,
    y: 6,
    width: 32,
    height: 24,
};
const STATUS_POLL: Duration = Duration::from_millis(5);
const PIXEL_RED: RgbaPixel = RgbaPixel::new(0xd0, 0x20, 0x10, 0xff);
const PIXEL_BLUE: RgbaPixel = RgbaPixel::new(0x10, 0x30, 0xe0, 0xff);

/// A worker whose factory waits at the gate before opening its Xvfb connection.
fn gated_worker(gate: &Arc<Gate>) -> X11Worker {
    let gate = Arc::clone(gate);
    X11Worker::with_factory(move || {
        gate.pass();
        Ok(connect())
    })
    .unwrap()
}

fn run(worker: &X11Worker, operation: X11Operation) -> X11OperationResult {
    let mut future = worker.submit(operation).expect("admitted");
    wait(&mut future).expect("operation succeeds")
}

fn intern(name: &str) -> X11Operation {
    X11Operation::InternAtom {
        name: atom_name(name),
        only_if_exists: false,
    }
}

fn wait_status(future: &X11OperationFuture, status: X11OperationStatus) {
    let deadline = Instant::now() + NATIVE_WAIT;
    while future.status() != status {
        assert!(Instant::now() < deadline, "status {status:?} not reached");
        std::thread::sleep(STATUS_POLL);
    }
}

fn wait_joined(worker: &X11Worker) {
    let deadline = Instant::now() + NATIVE_WAIT;
    while !worker.try_join().unwrap() {
        assert!(Instant::now() < deadline, "worker thread did not finish");
        std::thread::sleep(STATUS_POLL);
    }
}

fn created_window(result: X11OperationResult) -> X11Window {
    match result {
        X11OperationResult::Created { window, .. } => window,
        other => panic!("not created: {other:?}"),
    }
}

#[test]
fn admission_bounds_eight_unfinished_jobs_runs_them_fifo_and_returns_rejected_operations() {
    assert_eq!(MAX_X11_WORKER_REQUESTS, 8);
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated_worker(&gate);
    let names: Vec<String> = (0..MAX_X11_WORKER_REQUESTS)
        .map(|index| format!("HEX_H03_FIFO_{index}_{}", std::process::id()))
        .collect();
    let mut futures: Vec<X11OperationFuture> = names
        .iter()
        .map(|name| worker.submit(intern(name)).unwrap())
        .collect();
    assert!(
        futures
            .iter()
            .all(|future| future.status() == X11OperationStatus::Queued)
    );
    assert!(futures.windows(2).all(|pair| pair[0].id() < pair[1].id()));
    let rejected = worker
        .submit(intern("HEX_H03_REJECTED"))
        .err()
        .expect("rejected");
    assert!(matches!(rejected.error, X11WorkerError::Backpressure));
    assert!(matches!(
        rejected.operation,
        X11Operation::InternAtom { ref name, only_if_exists: false } if name.as_bytes() == b"HEX_H03_REJECTED"
    ));
    let retirement_window = connect()
        .create_window(GEOMETRY, X11EventMask::DEFAULT)
        .unwrap()
        .0;
    assert!(worker.retire_window(retirement_window).is_ok());

    let (wakes, waker) = counting_waker();
    let mut capacity = worker.wait_for_capacity().unwrap();
    assert!(poll_once(&mut capacity, &waker).is_pending());
    let cancelled = futures.remove(3);
    assert!(cancelled.cancel());
    assert!(!cancelled.cancel());
    assert_eq!(cancelled.status(), X11OperationStatus::Completed);
    assert!(matches!(
        worker
            .submit(intern("HEX_H03_STILL_FULL"))
            .err()
            .expect("rejected")
            .error,
        X11WorkerError::Backpressure
    ));
    assert!(poll_once(&mut capacity, &waker).is_pending());
    guard.release();
    let mut ids = Vec::new();
    for future in &mut futures {
        match wait(future).unwrap() {
            X11OperationResult::AtomInterned(Some(atom)) => ids.push(atom.id()),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(
        ids.windows(2).all(|pair| pair[0] < pair[1]),
        "FIFO atom ids {ids:?}"
    );
    let mut cancelled = cancelled;
    assert!(matches!(
        wait(&mut cancelled),
        Err(X11WorkerError::Cancelled)
    ));
    assert!(wakes.count() >= 1);
    assert_eq!(poll_once(&mut capacity, &waker), Poll::Ready(Ok(())));
    let mut observer = connect();
    assert_eq!(
        observer.intern_atom(&atom_name(&names[3]), true).unwrap(),
        None,
        "a cancelled queued job never runs"
    );
    assert!(worker.submit(X11Operation::Synchronize).is_ok());
}

#[test]
fn shutdown_factory_failure_and_last_handle_drop_complete_pending_work_as_closed() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated_worker(&gate);
    let mut first = worker.submit(X11Operation::Synchronize).unwrap();
    let second = worker.submit(X11Operation::GetInputFocus).unwrap();
    assert!(second.cancel());
    worker.request_shutdown();
    assert!(worker.is_closed());
    let refused = worker
        .submit(X11Operation::Synchronize)
        .err()
        .expect("rejected");
    assert!(matches!(refused.error, X11WorkerError::Closed));
    assert!(matches!(refused.operation, X11Operation::Synchronize));
    assert!(matches!(
        worker.wait_for_capacity(),
        Err(X11AdmissionError::Closed)
    ));
    assert!(matches!(
        worker.retire_window(
            connect()
                .create_window(GEOMETRY, X11EventMask::DEFAULT)
                .unwrap()
                .0
        ),
        Err(X11WorkerError::Closed)
    ));
    guard.release();
    assert!(matches!(wait(&mut first), Err(X11WorkerError::Closed)));
    assert!(matches!(
        wait(&mut first),
        Err(X11WorkerError::AlreadyTaken)
    ));
    wait_joined(&worker);
    assert!(worker.try_join().unwrap());

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let failing_gate = Arc::clone(&gate);
    let failing = X11Worker::with_factory(move || {
        failing_gate.pass();
        Err(X11Error::ScreenUnavailable)
    })
    .unwrap();
    let mut pending = failing.submit(X11Operation::Synchronize).unwrap();
    guard.release();
    match wait(&mut pending) {
        Err(X11WorkerError::Connection(error)) => {
            assert!(matches!(*error, X11Error::ScreenUnavailable));
        }
        other => panic!("factory failure not shared: {other:?}"),
    }
    assert!(failing.is_closed());
    assert!(matches!(
        failing
            .submit(X11Operation::Synchronize)
            .err()
            .expect("rejected")
            .error,
        X11WorkerError::Closed
    ));
    wait_joined(&failing);

    let panicking = X11Worker::with_factory(|| panic!("factory panic for hex-h03")).unwrap();
    let deadline = Instant::now() + NATIVE_WAIT;
    while !panicking.is_closed() && Instant::now() < deadline {
        std::thread::sleep(STATUS_POLL);
    }
    assert!(panicking.is_closed());
    assert!(matches!(
        panicking.try_join(),
        Err(X11WorkerError::WorkerPanicked) | Ok(true)
    ));

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let dropped = gated_worker(&gate);
    let clone = dropped.clone();
    let mut orphan = dropped.submit(X11Operation::Synchronize).unwrap();
    drop(dropped);
    assert!(
        !clone.is_closed(),
        "a remaining handle keeps the worker open"
    );
    drop(clone);
    guard.release();
    assert!(matches!(wait(&mut orphan), Err(X11WorkerError::Closed)));
}

#[test]
fn completions_transfer_once_wake_the_latest_waker_and_retire_abandoned_windows() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated_worker(&gate);
    let mut future = worker.submit(X11Operation::Synchronize).unwrap();
    let (first_wakes, first) = counting_waker();
    let (second_wakes, second) = counting_waker();
    assert!(poll_once(&mut future, &first).is_pending());
    assert!(poll_once(&mut future, &second).is_pending());
    guard.release();
    wait_status(&future, X11OperationStatus::Completed);
    assert_eq!((first_wakes.count(), second_wakes.count()), (0, 1));
    match poll_once(&mut future, &second) {
        Poll::Ready(Ok(X11OperationResult::Synchronized(report))) => {
            assert!(report.errors.is_empty());
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(future.status(), X11OperationStatus::Taken);
    assert!(matches!(
        poll_once(&mut future, &second),
        Poll::Ready(Err(X11WorkerError::AlreadyTaken))
    ));
    assert!(!future.cancel());

    let abandoned = worker
        .submit(X11Operation::Create {
            geometry: GEOMETRY,
            events: X11EventMask::DEFAULT,
        })
        .unwrap();
    wait_status(&abandoned, X11OperationStatus::Completed);
    drop(abandoned);
    let kept = created_window(run(
        &worker,
        X11Operation::Create {
            geometry: GEOMETRY,
            events: X11EventMask::DEFAULT,
        },
    ));
    run(&worker, X11Operation::Synchronize);
    let mut observer = connect();
    let children: Vec<u32> = observer
        .query_window_tree(root(&observer))
        .unwrap()
        .children
        .iter()
        .map(|child| child.id())
        .collect();
    assert!(children.contains(&kept.id()));
    assert!(
        !children.contains(&(kept.id() - 1)),
        "the abandoned window was destroyed"
    );

    let detached = worker.submit(X11Operation::Synchronize).unwrap().detach();
    let id = detached.id();
    let mut detached = detached;
    assert!(matches!(
        wait(&mut detached),
        Ok(X11OperationResult::Synchronized(_))
    ));
    assert!(id > 0);
    let mut retired = worker.retire_window(kept).unwrap();
    assert!(matches!(
        wait(&mut retired),
        Ok(X11OperationResult::Destroyed(_))
    ));
}

#[test]
fn immediate_poll_jobs_return_bounded_prefixes_and_keep_terminal_failures_beside_them() {
    let (connection, mut server) = FakeServer::open();
    let worker = X11Worker::from_connection(connection).unwrap();
    for maximum in [0, MAX_X11_WORKER_POLL_MESSAGES + 1] {
        match wait(
            &mut worker
                .submit(X11Operation::PollMessages { maximum })
                .unwrap(),
        ) {
            Err(X11WorkerError::Connection(error)) => {
                assert!(matches!(*error, X11Error::Limit(_)));
            }
            other => panic!("unbounded poll admitted: {other:?}"),
        }
    }
    assert!(!worker.is_closed());
    for window in [1, 2, 3] {
        server.send(&event_packet(EXPOSE_CODE, 0, 0, &words(&[window])));
    }
    let poll =
        |worker: &X11Worker, maximum| match run(worker, X11Operation::PollMessages { maximum }) {
            X11OperationResult::MessagesPolled(report) => report,
            other => panic!("unexpected {other:?}"),
        };
    let report = poll(&worker, 2);
    assert_eq!(
        (report.maximum, report.polls, report.messages.len()),
        (2, 2, 2)
    );
    assert_eq!(report.stop, X11MessagePollStop::MessageLimit);
    assert!(report.failure.is_none());
    let report = poll(&worker, MAX_X11_WORKER_POLL_MESSAGES);
    assert_eq!((report.polls, report.messages.len()), (2, 1));
    assert_eq!(report.stop, X11MessagePollStop::NoCompleteMessage);
    assert!(matches!(
        &report.messages[0],
        X11ServerMessage::Event(event) if matches!(event.kind, hex_toolkit::x11::X11EventKind::Expose { window: 3, .. })
    ));

    let split = event_packet(EXPOSE_CODE, 0, 0, &words(&[4]));
    server.send(&split[..12]);
    assert_eq!(poll(&worker, 4).messages.len(), 0);
    server.send(&split[12..]);
    match run(&worker, X11Operation::PollObservedMessages { maximum: 4 }) {
        X11OperationResult::ObservedMessagesPolled(report) => {
            assert_eq!(report.messages.len(), 1);
            assert_eq!(report.messages[0].event_serial(), None);
        }
        other => panic!("unexpected {other:?}"),
    }

    server.send(&event_packet(EXPOSE_CODE, 0, 0, &words(&[5])));
    server.send(&event_packet(EXPOSE_CODE, 0, 0, &words(&[6])));
    server.send(&event_packet(33, 9, 0, &[]));
    let mut failing = worker
        .submit(X11Operation::PollMessages { maximum: 8 })
        .unwrap();
    let mut later = worker.submit(X11Operation::Synchronize).unwrap();
    let report = match wait(&mut failing).unwrap() {
        X11OperationResult::MessagesPolled(report) => report,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(report.messages.len(), 2);
    assert_eq!(report.stop, X11MessagePollStop::Failed);
    let cause = report.failure.expect("terminal framing failure retained");
    assert!(matches!(*cause, X11Error::Invalid(_)));
    match wait(&mut later) {
        Err(X11WorkerError::Connection(shared)) => assert!(Arc::ptr_eq(&shared, &cause)),
        other => panic!("later job did not share the cause: {other:?}"),
    }
    assert!(worker.is_closed());
    wait_joined(&worker);
}

#[test]
fn native_window_metadata_jobs_write_the_same_properties_as_direct_requests() {
    let worker = X11Worker::from_connection(connect()).unwrap();
    let window = match run(
        &worker,
        X11Operation::Create {
            geometry: GEOMETRY,
            events: X11EventMask::DEFAULT,
        },
    ) {
        X11OperationResult::Created { window, screen, .. } => {
            assert_eq!(screen.width, 1280);
            window
        }
        other => panic!("unexpected {other:?}"),
    };
    let jobs = vec![
        X11Operation::SetTitle {
            window,
            title: X11WindowTitle::new("worker title".to_owned()).unwrap(),
        },
        X11Operation::SetWindowClass {
            window,
            class: X11WindowClass::new("worker", "Worker").unwrap(),
        },
        X11Operation::RegisterDeleteWindow(window),
        X11Operation::ConfigureWmInputModel {
            window,
            model: X11WmInputModel::GloballyActive,
        },
        X11Operation::ConfigureClientDecoration {
            window,
            policy: X11ClientDecoration::Client,
        },
        X11Operation::ConfigureCloseButton {
            window,
            policy: X11CloseButtonPolicy::Disabled,
        },
        X11Operation::ConfigureAcceptFocus {
            window,
            accept_focus: true,
        },
        X11Operation::SetNormalSizeHints {
            window,
            hints: X11NormalSizeHints::fixed(PixelDimensions::new(32, 24).unwrap()),
        },
        X11Operation::RequestWindowControl {
            window,
            action: X11WindowControl::Minimize,
        },
    ];
    let mut results = Vec::new();
    for job in jobs {
        results.push(run(&worker, job));
    }
    assert!(matches!(results[0], X11OperationResult::TitleSet));
    assert!(matches!(results[1], X11OperationResult::WindowClassSet(_)));
    assert!(matches!(
        results[2],
        X11OperationResult::DeleteWindowRegistered(_)
    ));
    assert!(matches!(results[3], X11OperationResult::WmInputModelSet));
    assert!(matches!(
        results[4],
        X11OperationResult::ClientDecorationSet(_)
    ));
    assert!(matches!(results[5], X11OperationResult::CloseButtonSet(_)));
    assert!(matches!(results[6], X11OperationResult::AcceptFocusSet(_)));
    assert!(matches!(
        results[7],
        X11OperationResult::NormalSizeHintsSet(_)
    ));
    assert!(matches!(
        results[8],
        X11OperationResult::WindowControlSent(true)
    ));
    match run(&worker, X11Operation::Synchronize) {
        X11OperationResult::Synchronized(report) => assert!(report.errors.is_empty()),
        other => panic!("unexpected {other:?}"),
    }

    let mut observer = connect();
    let id = window.id();
    assert_eq!(
        read_property(&mut observer, id, "_NET_WM_NAME")
            .unwrap()
            .bytes,
        b"worker title"
    );
    assert_eq!(
        read_property(&mut observer, id, "WM_CLASS").unwrap().bytes,
        b"worker\0Worker\0"
    );
    let protocols = read_property(&mut observer, id, "WM_PROTOCOLS").unwrap();
    assert_eq!(protocols.type_id, PREDEFINED_ATOM);
    assert_eq!(
        protocols.words(),
        vec![
            atom(&mut observer, "WM_DELETE_WINDOW").id(),
            atom(&mut observer, "WM_TAKE_FOCUS").id()
        ]
    );
    assert_eq!(
        read_property(&mut observer, id, "WM_HINTS")
            .unwrap()
            .words()[..2],
        [1, 1]
    );
    assert_eq!(
        read_property(&mut observer, id, "_MOTIF_WM_HINTS")
            .unwrap()
            .words(),
        vec![3, 33, 0, 0, 0]
    );
    assert_eq!(
        read_property(&mut observer, id, "WM_NORMAL_HINTS")
            .unwrap()
            .words()[5..9],
        [32, 24, 32, 24]
    );

    let foreign = observer
        .create_window(GEOMETRY, X11EventMask::DEFAULT)
        .unwrap()
        .0;
    match wait(
        &mut worker
            .submit(X11Operation::SetTitle {
                window: foreign,
                title: X11WindowTitle::new("x".to_owned()).unwrap(),
            })
            .unwrap(),
    ) {
        Err(X11WorkerError::Connection(error)) => {
            assert!(matches!(*error, X11Error::InvalidWindow));
        }
        other => panic!("foreign token accepted: {other:?}"),
    }
    assert!(!worker.is_closed());
    assert!(matches!(
        run(&worker, X11Operation::Destroy(window)),
        X11OperationResult::Destroyed(_)
    ));
    match wait(&mut worker.submit(X11Operation::Map(window)).unwrap()) {
        Err(X11WorkerError::Connection(error)) => {
            assert!(matches!(*error, X11Error::InvalidWindow));
        }
        other => panic!("destroyed token accepted: {other:?}"),
    }
}

#[test]
fn native_focus_keyboard_and_protocol_queries_run_as_typed_worker_jobs() {
    let worker = X11Worker::from_connection(connect()).unwrap();
    let window = created_window(run(
        &worker,
        X11Operation::Create {
            geometry: GEOMETRY,
            events: X11EventMask::STRUCTURE,
        },
    ));
    run(&worker, X11Operation::Map(window));
    run(&worker, X11Operation::Synchronize);
    let sent = run(
        &worker,
        X11Operation::SetInputFocus {
            destination: X11FocusDestination::Owned(window),
            revert_to: X11FocusRevert::Parent,
            time: X11FocusTime::current_time(),
        },
    );
    assert!(matches!(sent, X11OperationResult::InputFocusSent(request) if request.opcode == 42));
    match run(&worker, X11Operation::GetInputFocus) {
        X11OperationResult::InputFocusObserved(state) => {
            assert!(
                matches!(state.focus, X11ObservedFocus::Window(peer) if peer.id() == window.id())
            );
            assert_eq!(state.revert_to, X11FocusRevert::Parent);
        }
        other => panic!("unexpected {other:?}"),
    }
    run(
        &worker,
        X11Operation::SetInputFocus {
            destination: X11FocusDestination::PointerRoot,
            revert_to: X11FocusRevert::PointerRoot,
            time: X11FocusTime::current_time(),
        },
    );
    match run(&worker, X11Operation::KeyboardMapping) {
        X11OperationResult::KeyboardMapped(keymap) => {
            assert!(keymap.columns() > 0);
            assert_eq!(keymap.query().first_keycode(), 8);
        }
        other => panic!("unexpected {other:?}"),
    }
    match run(&worker, X11Operation::ModifierMapping) {
        X11OperationResult::ModifiersMapped(map) => {
            assert_eq!(
                map.keycodes().len(),
                usize::from(map.keycodes_per_modifier()) * 8
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    let offered = X11GpuProtocolVersion { major: 1, minor: 2 };
    match run(
        &worker,
        X11Operation::QueryGpuProtocol {
            protocol: X11GpuProtocol::Present,
            offered,
        },
    ) {
        X11OperationResult::GpuProtocolQueried(Some(version)) => assert_eq!(version.major, 1),
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        run(
            &worker,
            X11Operation::QueryGpuProtocol {
                protocol: X11GpuProtocol::Dri3,
                offered
            }
        ),
        X11OperationResult::GpuProtocolQueried(None)
    ));
    match wait(
        &mut worker
            .submit(X11Operation::QueryGpuProtocol {
                protocol: X11GpuProtocol::Present,
                offered: X11GpuProtocolVersion { major: 2, minor: 0 },
            })
            .unwrap(),
    ) {
        Err(X11WorkerError::Connection(error)) => {
            assert!(matches!(*error, X11Error::Unsupported(_)));
        }
        other => panic!("bad offer admitted: {other:?}"),
    }
    match run(&worker, X11Operation::ReadScreenIccProfile) {
        X11OperationResult::ScreenIccProfileRead(state) => {
            assert!(matches!(state, hex_toolkit::x11::X11ScreenIccState::Absent));
        }
        other => panic!("unexpected {other:?}"),
    }
    match run(&worker, X11Operation::RequestSerialSnapshot) {
        X11OperationResult::RequestSerial(serial) => {
            assert!(serial.is_for_window(window));
            assert!(serial.next_sequence() > 1);
        }
        other => panic!("unexpected {other:?}"),
    }
    worker.request_shutdown();
    wait_joined(&worker);
}

#[test]
fn graphics_contexts_and_surface_uploads_round_trip_through_core_images() {
    let mut connection = connect();
    let target = crate::hex_h03_support::window(&mut connection, X11EventMask::STRUCTURE);
    connection.map_window(target).unwrap();
    let mut errors = Vec::new();
    crate::hex_h03_support::next_event(&mut connection, &mut errors, |event| {
        matches!(event.kind, hex_toolkit::x11::X11EventKind::Map { .. })
    })
    .expect("mapped");
    let format = connection.image_format().unwrap();
    assert!(!format.has_alpha());
    assert_eq!(format.visual().depth, 24);
    let (context, _) = connection.create_graphics_context(target).unwrap();
    let mut surface = CpuSurface::new(PixelDimensions::new(16, 8).unwrap(), PIXEL_RED).unwrap();
    surface.fill_rect(PixelRect::new(8, 0, 8, 8).unwrap(), PIXEL_BLUE);
    let worker = X11Worker::from_connection(connection).unwrap();
    let uploaded = run(
        &worker,
        X11Operation::UploadSurface {
            window: target,
            context,
            surface,
            position: X11ImagePosition { x: 4, y: 2 },
        },
    );
    assert!(matches!(
        uploaded,
        X11OperationResult::SurfaceUploaded(Some(_))
    ));
    match run(&worker, X11Operation::Synchronize) {
        X11OperationResult::Synchronized(report) => assert!(report.errors.is_empty()),
        other => panic!("unexpected {other:?}"),
    }
    let mut observer = connect();
    let readback = observer
        .read_image(
            peer(&observer, target),
            X11WindowGeometry {
                x: 4,
                y: 2,
                width: 16,
                height: 8,
            },
        )
        .unwrap();
    assert_eq!(readback.pixel(0, 0), Some(PIXEL_RED));
    assert_eq!(readback.pixel(15, 7), Some(PIXEL_BLUE));
    assert_eq!(readback.pixel(7, 3), Some(PIXEL_RED));
    assert_eq!(readback.pixel(8, 3), Some(PIXEL_BLUE));

    let edge = CpuSurface::new(PixelDimensions::new(1, 1).unwrap(), PIXEL_RED).unwrap();
    assert!(
        matches!(
            run(
                &worker,
                X11Operation::UploadSurface {
                    window: target,
                    context,
                    surface: edge,
                    position: X11ImagePosition { x: i16::MAX, y: 0 },
                }
            ),
            X11OperationResult::SurfaceUploaded(Some(_))
        ),
        "the last signed column is still addressable"
    );
    let refusals = [
        (
            CpuSurface::new(PixelDimensions::new(2, 1).unwrap(), PIXEL_RED).unwrap(),
            X11ImagePosition { x: i16::MAX, y: 0 },
        ),
        (
            CpuSurface::new(
                PixelDimensions::new(1, 1).unwrap(),
                RgbaPixel::new(1, 2, 3, 4),
            )
            .unwrap(),
            X11ImagePosition::default(),
        ),
    ];
    for (surface, position) in refusals {
        match wait(
            &mut worker
                .submit(X11Operation::UploadSurface {
                    window: target,
                    context,
                    surface,
                    position,
                })
                .unwrap(),
        ) {
            Err(X11WorkerError::Connection(error)) => {
                assert!(
                    matches!(*error, X11Error::Limit(_) | X11Error::Unsupported(_)),
                    "{error:?}"
                );
            }
            other => panic!("refused upload accepted: {other:?}"),
        }
    }
    assert!(
        !worker.is_closed(),
        "refusals happen before any byte is written"
    );
    assert!(matches!(
        run(&worker, X11Operation::FreeGraphicsContext(context)),
        X11OperationResult::GraphicsContextFreed(_)
    ));
    let reuse = CpuSurface::new(PixelDimensions::new(2, 2).unwrap(), PIXEL_RED).unwrap();
    match wait(
        &mut worker
            .submit(X11Operation::UploadSurface {
                window: target,
                context,
                surface: reuse,
                position: X11ImagePosition::default(),
            })
            .unwrap(),
    ) {
        Err(X11WorkerError::Connection(error)) => {
            assert!(matches!(*error, X11Error::InvalidGraphicsContext));
        }
        other => panic!("freed context accepted: {other:?}"),
    }
    assert!(matches!(
        observer.create_graphics_context(target),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn argb_visual_windows_upload_premultiplied_pixels_and_read_back_straight_alpha() {
    let mut connection = connect();
    let visual = connection.setup().screen_metadata[0]
        .visuals
        .iter()
        .copied()
        .find(|visual| visual.depth == 32 && visual.class == 4)
        .expect("Xvfb offers a depth-32 TrueColor visual");
    let root = crate::hex_h03_support::root(&connection);
    let (target, _, screen) = connection
        .create_output_window_with_visual(root, GEOMETRY, X11EventMask::DEFAULT, visual, false)
        .unwrap();
    assert_eq!(screen.root, root.id());
    let (second, _, _) = connection
        .create_output_window_with_visual(root, GEOMETRY, X11EventMask::DEFAULT, visual, true)
        .unwrap();
    connection.map_window(target).unwrap();
    let mut errors = Vec::new();
    crate::hex_h03_support::next_event(&mut connection, &mut errors, |event| {
        matches!(event.kind, hex_toolkit::x11::X11EventKind::Expose { window, .. } if window == target.id())
    })
    .expect("ARGB window exposed");
    assert!(errors.is_empty(), "{errors:?}");
    let (context, _) = connection.create_graphics_context(target).unwrap();
    assert!(
        matches!(
            connection.upload_surface(
                second,
                context,
                &CpuSurface::new(PixelDimensions::new(1, 1).unwrap(), PIXEL_RED).unwrap(),
                X11ImagePosition::default()
            ),
            Ok(Some(_))
        ),
        "a context serves every owned window of the same root and depth"
    );
    let translucent = RgbaPixel::new(200, 100, 50, 128);
    let mut surface = CpuSurface::new(PixelDimensions::new(4, 2).unwrap(), translucent).unwrap();
    surface.set_pixel(3, 1, RgbaPixel::new(9, 9, 9, 0)).unwrap();
    connection
        .upload_surface(target, context, &surface, X11ImagePosition::default())
        .unwrap();
    assert!(connection.synchronize().unwrap().errors.is_empty());
    let mut observer = connect();
    let readback = observer
        .read_image(
            peer(&observer, target),
            X11WindowGeometry {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
            },
        )
        .unwrap();
    let pixel = readback.pixel(0, 0).unwrap();
    assert_eq!(pixel.alpha, 128);
    for (actual, expected) in [(pixel.red, 200), (pixel.green, 100), (pixel.blue, 50)] {
        assert!(actual.abs_diff(expected) <= 1, "{pixel:?}");
    }
    assert_eq!(
        readback.pixel(3, 1),
        Some(RgbaPixel::new(0, 0, 0, 0)),
        "fully transparent pixels keep no color"
    );
    let opaque_format = observer.image_format().unwrap();
    assert!(!opaque_format.has_alpha(), "the root visual stays opaque");
}
