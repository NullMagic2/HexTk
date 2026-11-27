//! Module: hex_toolkit.tests.verify_hex.h03.jobs
//! Purpose: Prove the X11 worker's Present, screen-ICC subscription, DRI3 refusal, graphics
//! context and capacity-observer jobs against Xvfb.
//! Created: 2026-11-18
//! Architecture: Each scenario owns one worker connection and sends typed jobs only; events the
//! worker's connection receives are collected with bounded PollMessages jobs, so no event pump
//! runs outside the worker. Root ICC data is written by a second client and removed by a guard.

use crate::hex_h03_native::{IccGuard, icc_profile, write_root_icc};
use crate::hex_h03_support::{
    Gate, GateGuard, NATIVE_WAIT, PREDEFINED_CARDINAL, connect, counting_waker, poll_once, wait,
};
use hex_toolkit::x11::{
    X11Error, X11EventKind, X11EventMask, X11GpuProtocol, X11GpuProtocolVersion,
    X11PresentCompleteKind, X11PresentEvent, X11PresentEventMask, X11PresentMscSchedule,
    X11ScreenIccState, X11ServerMessage, X11Window, X11WindowGeometry,
};
use hex_toolkit::x11_worker::{
    MAX_X11_WORKER_REQUESTS, X11AdmissionError, X11Operation, X11OperationResult,
    X11OperationStatus, X11Worker, X11WorkerError,
};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 1,
    y: 1,
    width: 20,
    height: 20,
};
const SERIAL: u32 = 0x5151;
const POLL_PAUSE: Duration = Duration::from_millis(10);

fn run(worker: &X11Worker, operation: X11Operation) -> X11OperationResult {
    wait(&mut worker.submit(operation).unwrap()).expect("job succeeds")
}

fn failure(worker: &X11Worker, operation: X11Operation) -> Arc<X11Error> {
    match wait(&mut worker.submit(operation).unwrap()) {
        Err(X11WorkerError::Connection(error)) => error,
        other => panic!("job unexpectedly finished: {other:?}"),
    }
}

fn create(worker: &X11Worker) -> X11Window {
    match run(
        worker,
        X11Operation::Create {
            geometry: GEOMETRY,
            events: X11EventMask::DEFAULT,
        },
    ) {
        X11OperationResult::Created { window, .. } => window,
        other => panic!("unexpected {other:?}"),
    }
}

/// Polls the worker connection until a message matches or the wait limit passes.
fn poll_until(
    worker: &X11Worker,
    mut matches: impl FnMut(&X11ServerMessage) -> bool,
) -> Option<X11ServerMessage> {
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline {
        if let X11OperationResult::MessagesPolled(report) =
            run(worker, X11Operation::PollMessages { maximum: 16 })
        {
            if let Some(found) = report.messages.into_iter().find(|message| matches(message)) {
                return Some(found);
            }
        }
        std::thread::sleep(POLL_PAUSE);
    }
    None
}

#[test]
fn present_jobs_negotiate_select_notify_and_deselect_on_the_worker_connection() {
    let worker = X11Worker::from_connection(connect()).unwrap();
    let target = create(&worker);
    let error = failure(
        &worker,
        X11Operation::SelectPresentEvents {
            window: target,
            mask: X11PresentEventMask::COMPLETE,
        },
    );
    assert!(
        matches!(*error, X11Error::Unsupported(_)),
        "Present needs negotiation first"
    );
    assert!(matches!(
        run(
            &worker,
            X11Operation::QueryGpuProtocol {
                protocol: X11GpuProtocol::Present,
                offered: X11GpuProtocolVersion { major: 1, minor: 0 }
            }
        ),
        X11OperationResult::GpuProtocolQueried(Some(_))
    ));
    let capabilities = match run(&worker, X11Operation::QueryPresentCapabilities(target)) {
        X11OperationResult::PresentCapabilitiesQueried(capabilities) => capabilities,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(capabilities.unknown_bits() & 0x1f, 0);
    let selection = match run(
        &worker,
        X11Operation::SelectPresentEvents {
            window: target,
            mask: X11PresentEventMask::COMPLETE,
        },
    ) {
        X11OperationResult::PresentEventsSelected(selection) => selection,
        other => panic!("unexpected {other:?}"),
    };
    let schedule = X11PresentMscSchedule::new(0, 0, 0).unwrap();
    assert!(matches!(
        run(
            &worker,
            X11Operation::NotifyPresentMsc {
                selection,
                serial: SERIAL,
                schedule
            }
        ),
        X11OperationResult::PresentMscRequested(_)
    ));
    let message = poll_until(&worker, |message| {
        matches!(message, X11ServerMessage::Event(event) if matches!(event.kind, X11EventKind::Generic(_)))
    })
    .expect("Present completion polled on the worker");
    let X11ServerMessage::Event(event) = message else {
        unreachable!()
    };
    let observation = selection.decode_event(&event).unwrap().unwrap();
    assert!(matches!(
        observation.kind,
        X11PresentEvent::Complete {
            kind: X11PresentCompleteKind::NotifyMsc,
            serial: SERIAL,
            ..
        }
    ));
    assert!(matches!(
        run(&worker, X11Operation::DeselectPresentEvents(selection)),
        X11OperationResult::PresentEventsDeselected(_)
    ));
    let error = failure(
        &worker,
        X11Operation::NotifyPresentMsc {
            selection,
            serial: SERIAL,
            schedule,
        },
    );
    assert!(
        matches!(*error, X11Error::Invalid(_)),
        "a retired selection slot refuses"
    );
    assert!(!worker.is_closed());
}

#[test]
fn dri3_and_graphics_context_jobs_return_typed_refusals_and_owned_tokens() {
    let worker = X11Worker::from_connection(connect()).unwrap();
    let target = create(&worker);
    assert!(matches!(
        run(
            &worker,
            X11Operation::QueryGpuProtocol {
                protocol: X11GpuProtocol::Dri3,
                offered: X11GpuProtocolVersion { major: 1, minor: 2 }
            }
        ),
        X11OperationResult::GpuProtocolQueried(None)
    ));
    let error = failure(
        &worker,
        X11Operation::QueryDri3Modifiers {
            window: target,
            depth: 24,
            bits_per_pixel: 32,
        },
    );
    assert!(matches!(*error, X11Error::Unsupported(_)));
    let error = failure(&worker, X11Operation::PrepareDri3Output(target));
    assert!(matches!(*error, X11Error::Unsupported(_)));
    let (context, request) = match run(&worker, X11Operation::CreateGraphicsContext(target)) {
        X11OperationResult::GraphicsContextCreated { context, request } => (context, request),
        other => panic!("unexpected {other:?}"),
    };
    assert_ne!(context.id(), target.id());
    assert_eq!(request.opcode, 55);
    match run(&worker, X11Operation::Synchronize) {
        X11OperationResult::Synchronized(report) => assert!(report.errors.is_empty()),
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        run(&worker, X11Operation::FreeGraphicsContext(context)),
        X11OperationResult::GraphicsContextFreed(_)
    ));
    let error = failure(&worker, X11Operation::FreeGraphicsContext(context));
    assert!(matches!(*error, X11Error::InvalidGraphicsContext));
    run(&worker, X11Operation::Destroy(target));
    let error = failure(&worker, X11Operation::CreateGraphicsContext(target));
    assert!(matches!(*error, X11Error::InvalidWindow));
    assert!(!worker.is_closed());
}

#[test]
fn screen_icc_subscription_jobs_install_observe_and_restore_on_the_worker() {
    let _guard = IccGuard;
    let mut writer = connect();
    write_root_icc(&mut writer, PREDEFINED_CARDINAL, icc_profile());
    let worker = X11Worker::from_connection(connect()).unwrap();
    let subscription = match run(&worker, X11Operation::SubscribeScreenIccProfile) {
        X11OperationResult::ScreenIccSubscribed {
            state: X11ScreenIccState::Parsed(_),
            subscription: Some(subscription),
        } => subscription,
        other => panic!("unexpected {other:?}"),
    };
    assert!(matches!(
        run(&worker, X11Operation::CurrentScreenIccSubscription),
        X11OperationResult::ScreenIccSubscriptionCurrent(Some(current)) if current == subscription
    ));
    write_root_icc(&mut writer, PREDEFINED_CARDINAL, vec![9, 9]);
    let message = poll_until(&worker, |message| {
        matches!(message, X11ServerMessage::Event(event)
            if matches!(event.kind, X11EventKind::PropertyChanged { atom, .. } if atom == subscription.atom().id()))
    })
    .expect("root profile change on the worker connection");
    let X11ServerMessage::Event(event) = message else {
        unreachable!()
    };
    assert!(matches!(
        run(
            &worker,
            X11Operation::ObserveScreenIccEvent {
                subscription,
                event: event.clone()
            }
        ),
        X11OperationResult::ScreenIccEventObserved(true)
    ));
    match run(&worker, X11Operation::ReadScreenIccProfile) {
        X11OperationResult::ScreenIccProfileRead(state) => {
            assert!(matches!(state, X11ScreenIccState::ProfileRejected(_)));
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        run(
            &worker,
            X11Operation::UnsubscribeScreenIccProfile(subscription)
        ),
        X11OperationResult::ScreenIccUnsubscribed
    ));
    assert!(matches!(
        run(
            &worker,
            X11Operation::ObserveScreenIccEvent {
                subscription,
                event
            }
        ),
        X11OperationResult::ScreenIccEventObserved(false)
    ));
    let error = failure(
        &worker,
        X11Operation::UnsubscribeScreenIccProfile(subscription),
    );
    assert!(matches!(*error, X11Error::Invalid(_)));
}

#[test]
fn capacity_observers_wake_on_retirement_and_closure_without_keeping_the_worker_alive() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let worker = X11Worker::with_factory(move || {
        factory_gate.pass();
        Ok(connect())
    })
    .unwrap();
    let mut full: Vec<_> = (0..MAX_X11_WORKER_REQUESTS)
        .map(|_| worker.submit(X11Operation::RequestSerialSnapshot).unwrap())
        .collect();
    let (first_wakes, first) = counting_waker();
    let (second_wakes, second) = counting_waker();
    let mut early = worker.wait_for_capacity().unwrap();
    let mut late = worker.wait_for_capacity().unwrap();
    assert!(poll_once(&mut early, &first).is_pending());
    assert!(
        poll_once(&mut early, &first).is_pending(),
        "re-polling with the same waker is idempotent"
    );
    assert!(poll_once(&mut late, &second).is_pending());
    guard.release();
    for future in &mut full {
        assert!(matches!(
            wait(future),
            Ok(X11OperationResult::RequestSerial(_))
        ));
    }
    assert!(
        first_wakes.count() >= 1 && second_wakes.count() >= 1,
        "every registered observer wakes"
    );
    assert_eq!(poll_once(&mut early, &first), Poll::Ready(Ok(())));
    assert_eq!(poll_once(&mut late, &second), Poll::Ready(Ok(())));
    assert_eq!(full[0].status(), X11OperationStatus::Taken);

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let closing = X11Worker::with_factory(move || {
        factory_gate.pass();
        Ok(connect())
    })
    .unwrap();
    let _queued: Vec<_> = (0..MAX_X11_WORKER_REQUESTS)
        .map(|_| closing.submit(X11Operation::Synchronize).unwrap())
        .collect();
    let (wakes, waker) = counting_waker();
    let mut observer = closing.wait_for_capacity().unwrap();
    assert!(poll_once(&mut observer, &waker).is_pending());
    closing.request_shutdown();
    assert!(wakes.count() >= 1, "closure wakes capacity observers");
    assert_eq!(
        poll_once(&mut observer, &waker),
        Poll::Ready(Err(X11AdmissionError::Closed))
    );
    assert!(matches!(
        closing.wait_for_capacity(),
        Err(X11AdmissionError::Closed)
    ));
    drop(closing);
    guard.release();
    let weak = {
        let short_lived = X11Worker::from_connection(connect()).unwrap();
        short_lived.wait_for_capacity().unwrap()
    };
    let mut weak = weak;
    let deadline = Instant::now() + NATIVE_WAIT;
    loop {
        match poll_once(&mut weak, &waker) {
            Poll::Ready(Err(X11AdmissionError::Closed)) => break,
            _ => assert!(
                Instant::now() < deadline,
                "a dropped worker never closed its observer"
            ),
        }
        std::thread::sleep(POLL_PAUSE);
    }
}
