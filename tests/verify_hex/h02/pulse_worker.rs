//! Module: hex_toolkit.tests.verify_hex.h02.pulse_worker
//! Purpose: Prove the PulseAudio compatibility worker's lazy start, bounded FIFO admission,
//! once-only futures, cancellation, shutdown, owner drop and local diagnostics.
//! Created: 2026-11-18
//! Architecture: A valve-gated FakePactl holds the first command inside the runner, so later
//! requests stay queued while the test inspects status, cancels, drops or shuts down.

use crate::hex_h02_support::{
    FakeServer, GatedPactl, SERVER_STRING, counting_waker, done, eventually, fake, poll_once, wait,
};
use hex_toolkit::{
    MAX_PULSE_WORKER_REQUESTS, PulseEndpointDirection, PulseError, PulseWorkerState,
    PulseWorkerStatus,
};
use std::task::Poll;

fn status(state: PulseWorkerState, queued: usize, running: usize) -> PulseWorkerStatus {
    PulseWorkerStatus {
        state,
        queued,
        running,
    }
}

#[test]
fn construction_is_dormant_and_the_first_request_starts_one_worker_shared_by_clones() {
    let (runner, adapter) = fake(FakeServer::standard());
    let clone = adapter.clone();
    let (_, other) = fake(FakeServer::standard());
    assert_eq!(adapter.status(), status(PulseWorkerState::Dormant, 0, 0));
    assert!(adapter.same_owner(&clone));
    assert!(!adapter.same_owner(&other));
    assert_eq!(adapter.control_revision(), 0);
    assert!(adapter.control_is_idle());
    assert!(runner.server().log.is_empty(), "construction ran a command");
    let session = done(clone.refresh_server_async()).unwrap();
    assert_eq!(session.identity().server_string, SERVER_STRING);
    assert_eq!(adapter.status(), status(PulseWorkerState::Running, 0, 0));
    assert!(adapter.session_is_current(&session));
    assert!(!other.session_is_current(&session));
    assert_eq!(runner.server().verbs(), ["info"]);
    // Reads never advance the local control revision.
    assert_eq!(adapter.control_revision(), 0);
}

#[test]
fn the_worker_runs_queued_requests_in_fifo_order_outside_the_admission_lock() {
    let (runner, adapter) = GatedPactl::new(FakeServer::standard());
    runner.valve.close();
    let mut first = adapter
        .discover_endpoints_async(PulseEndpointDirection::Playback)
        .unwrap();
    runner.await_entered(1);
    // The runner is blocked inside the command, yet admission and status stay available.
    let mut second = adapter
        .discover_application_streams_async(PulseEndpointDirection::Playback)
        .unwrap();
    let mut third = adapter
        .discover_endpoints_async(PulseEndpointDirection::Capture)
        .unwrap();
    let mut fourth = adapter.refresh_server_async().unwrap();
    assert_eq!(adapter.status(), status(PulseWorkerState::Running, 3, 1));
    assert!(adapter.control_is_idle());
    runner.valve.open();
    assert_eq!(wait(&mut first).unwrap().len(), 2);
    assert_eq!(wait(&mut second).unwrap().len(), 1);
    assert_eq!(wait(&mut third).unwrap().len(), 2);
    wait(&mut fourth).unwrap();
    let verbs = runner.inner.server().log.clone();
    let order: Vec<String> = verbs
        .iter()
        .map(|arguments| arguments.last().unwrap().clone())
        .collect();
    assert_eq!(
        order,
        [
            "info",
            "sinks",
            "info",
            "info",
            "sink-inputs",
            "info",
            "info",
            "sources",
            "info",
            "info"
        ]
    );
    assert_eq!(adapter.status(), status(PulseWorkerState::Running, 0, 0));
}

#[test]
fn terminal_results_transfer_once_and_only_the_latest_waker_is_woken() {
    let (runner, adapter) = GatedPactl::new(FakeServer::standard());
    runner.valve.close();
    let mut future = adapter.refresh_server_async().unwrap();
    runner.await_entered(1);
    let (first_wake, first) = counting_waker();
    let (latest_wake, latest) = counting_waker();
    assert!(poll_once(&mut future, &first).is_pending());
    assert!(poll_once(&mut future, &latest).is_pending());
    // A dispatched request can no longer be cancelled.
    assert!(!future.cancel());
    runner.valve.open();
    eventually("the completion wake", || latest_wake.count() == 1);
    assert_eq!(first_wake.count(), 0);
    let session = match poll_once(&mut future, &latest) {
        Poll::Ready(result) => result.unwrap(),
        Poll::Pending => panic!("a woken future must be ready"),
    };
    assert_eq!(session.identity().server_string, SERVER_STRING);
    assert_eq!(
        poll_once(&mut future, &latest),
        Poll::Ready(Err(PulseError::AlreadyTaken))
    );
    assert!(!future.cancel());
    // A request whose reply is ready before its first poll still transfers once.
    let mut ready_first = adapter.refresh_server_async().unwrap();
    eventually("the second reply", || {
        let now = adapter.status();
        now.queued == 0 && now.running == 0
    });
    assert!(wait(&mut ready_first).is_ok());
    assert_eq!(wait(&mut ready_first), Err(PulseError::AlreadyTaken));
    assert_eq!(latest_wake.count(), 1);
}

#[test]
fn queued_cancel_and_drop_suppress_commands_while_the_running_request_finishes() {
    let (runner, adapter) = GatedPactl::new(FakeServer::standard());
    let snapshot = done(adapter.discover_async()).unwrap();
    let before = runner.entered();
    runner.valve.close();
    let mut running = adapter.refresh_server_async().unwrap();
    runner.await_entered(before + 1);
    let mut cancelled = adapter
        .set_card_profile_from_snapshot_async(
            &snapshot,
            snapshot.cards[0].id,
            &snapshot.cards[0].profiles[1].name,
        )
        .unwrap();
    let dropped = adapter
        .discover_endpoints_async(PulseEndpointDirection::Capture)
        .unwrap();
    assert_eq!(adapter.control_revision(), 1);
    assert!(!adapter.control_is_idle());
    assert!(cancelled.cancel());
    assert!(!cancelled.cancel());
    assert_eq!(wait(&mut cancelled), Err(PulseError::Cancelled));
    assert_eq!(wait(&mut cancelled), Err(PulseError::AlreadyTaken));
    drop(dropped);
    assert_eq!(adapter.status(), status(PulseWorkerState::Running, 0, 1));
    // The cancelled mutating request still counted toward the local revision.
    assert_eq!(adapter.control_revision(), 1);
    assert!(adapter.control_is_idle());
    runner.valve.open();
    wait(&mut running).unwrap();
    assert_eq!(runner.entered(), before + 1);
    assert!(runner.inner.server().writes().is_empty());
}

#[test]
fn shutdown_seals_admission_rejects_queued_work_and_lets_the_running_request_finish() {
    let (runner, adapter) = GatedPactl::new(FakeServer::standard());
    let session = done(adapter.refresh_server_async()).unwrap();
    runner.valve.close();
    let mut running = adapter.refresh_server_async().unwrap();
    runner.await_entered(2);
    let mut queued = adapter.discover_async().unwrap();
    adapter.request_shutdown();
    assert_eq!(wait(&mut queued), Err(PulseError::WorkerClosed));
    assert_eq!(adapter.status(), status(PulseWorkerState::Closing, 0, 1));
    assert!(!adapter.session_is_current(&session));
    assert_eq!(
        adapter.refresh_server_async().err(),
        Some(PulseError::WorkerClosed)
    );
    // A second shutdown keeps the first closure cause.
    adapter.request_shutdown();
    runner.valve.open();
    assert!(wait(&mut running).is_ok(), "dispatched work finishes");
    eventually("the closed state", || {
        adapter.status().state == PulseWorkerState::Closed
    });
    assert_eq!(adapter.status(), status(PulseWorkerState::Closed, 0, 0));
    assert_eq!(runner.entered(), 2);
}

#[test]
fn last_owner_drop_rejects_queued_work_without_joining_the_running_command() {
    let (runner, adapter) = GatedPactl::new(FakeServer::standard());
    runner.valve.close();
    let mut running = adapter.refresh_server_async().unwrap();
    runner.await_entered(1);
    let queued = adapter.discover_async().unwrap();
    let clone = adapter.clone();
    drop(adapter);
    assert!(queued.cancel(), "a clone still owns the queue");
    let mut queued = clone.discover_async().unwrap();
    drop(clone);
    // Drop returned while the runner is still blocked, so it did not join the worker.
    assert_eq!(runner.entered(), 1);
    assert_eq!(wait(&mut queued), Err(PulseError::WorkerDropped));
    runner.valve.open();
    assert!(wait(&mut running).is_ok());
    assert_eq!(runner.entered(), 1);
}

#[test]
fn admission_bounds_queued_and_running_requests_to_sixteen_slots() {
    let (runner, adapter) = GatedPactl::new(FakeServer::standard());
    runner.valve.close();
    let mut admitted = vec![adapter.refresh_server_async().unwrap()];
    runner.await_entered(1);
    for _ in 1..MAX_PULSE_WORKER_REQUESTS {
        admitted.push(adapter.refresh_server_async().unwrap());
    }
    assert_eq!(
        adapter.status(),
        status(PulseWorkerState::Running, MAX_PULSE_WORKER_REQUESTS - 1, 1)
    );
    assert_eq!(
        adapter.discover_async().err(),
        Some(PulseError::Backpressure)
    );
    // Refusal leaves the queue unchanged; a cancellation frees one slot.
    assert_eq!(
        adapter.status().queued + adapter.status().running,
        MAX_PULSE_WORKER_REQUESTS
    );
    assert!(admitted.last().unwrap().cancel());
    admitted.push(adapter.refresh_server_async().unwrap());
    runner.valve.open();
    eventually("an idle worker", || {
        adapter.status() == status(PulseWorkerState::Running, 0, 0)
    });
    // Completed but unpolled replies hold no slot.
    let more: Vec<_> = (0..MAX_PULSE_WORKER_REQUESTS)
        .map(|_| adapter.refresh_server_async().unwrap())
        .collect();
    for mut future in admitted.into_iter().chain(more) {
        let _ = wait(&mut future);
    }
}

#[test]
fn a_panicking_runner_completes_its_future_and_the_worker_keeps_serving() {
    let mut server = FakeServer::standard();
    server.hook("info", |_| panic!("hex-h02 scripted runner panic"));
    let (runner, adapter) = fake(server);
    assert_eq!(
        done(adapter.refresh_server_async()),
        Err(PulseError::WorkerPanicked)
    );
    assert_eq!(adapter.status(), status(PulseWorkerState::Running, 0, 0));
    let session = done(adapter.refresh_server_async()).unwrap();
    assert!(adapter.session_is_current(&session));
    assert_eq!(runner.server().verbs(), ["info", "info"]);
}
