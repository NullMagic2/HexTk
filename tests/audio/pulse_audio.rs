//! Module: hex_toolkit.tests.pulse_audio
//! Purpose: Verify asynchronous PulseAudio compatibility using command mocks only.
//! Created: 2026-10-05
//! Architecture: Scripted worker runners check discovery fixtures, error mapping,
//! queued cancellation and worker panic completion. These tests never invoke pactl,
//! change system audio, or establish real service/hardware parity.

use hex_toolkit::{AudioCardId, ChannelPosition, PulseAudioAdapter, PulseAvailability,
    PulseCommandOutput, PulseCommandRunner, PulseError, PulseFuture,
    PulseVolumePercent, SoundMode, PULSE_NORMAL_VOLUME};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

const CARD_INDEX: u64 = 7;
const SINK_INDEX: u32 = 9;
const SINK_NAME: &str = "sink with spaces;$(no shell)";
const CARD_NAME: &str = "Discovered card";
const STEREO_PROFILE: &str = "output:analog-stereo+input:analog-stereo";
const SURROUND_PROFILE: &str = "output:analog-surround-51";
const HALF_RAW: u32 = PULSE_NORMAL_VOLUME / 2;
const QUARTER_RAW: u32 = PULSE_NORMAL_VOLUME / 4;
const TEST_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const SERVER_STRING: &str = "unix:/run/user/1000/pulse/native";

fn args(values: &[&str]) -> Vec<String> { values.iter().map(|value| (*value).to_owned()).collect() }

// Discovery observes the server identity first and qualifies each listing with its server.
fn info_args() -> Vec<String> { args(&["--format=json", "--", "info"]) }

fn list_args(kind: &str) -> Vec<String> {
    args(&[&format!("--server={SERVER_STRING}"), "--format=json", "--", "list", kind])
}

fn server_info() -> Value {
    json!({"server_string": SERVER_STRING, "server_name": "pulseaudio", "server_version": "17.0",
        "user_name": "tester", "host_name": "localhost", "server_protocol_version": 35,
        "cookie": "0a1b:2c3d"})
}

// A discovery run: identity, cards, sinks, then identity again to reject a restarted server.
fn discovery_steps(cards: Value, sinks: Value) -> Vec<(Vec<String>, Result<PulseCommandOutput, PulseError>)> {
    vec![(info_args(), success(server_info())), (list_args("cards"), success(cards)),
        (list_args("sinks"), success(sinks)), (info_args(), success(server_info()))]
}

fn success(value: Value) -> Result<PulseCommandOutput, PulseError> {
    Ok(PulseCommandOutput { status: 0, stdout: serde_json::to_vec(&value).unwrap(), stderr: Vec::new() })
}

fn failure(message: &str) -> Result<PulseCommandOutput, PulseError> {
    Ok(PulseCommandOutput { status: 1, stdout: Vec::new(), stderr: message.as_bytes().to_vec() })
}

fn cards() -> Value {
    json!([{"index": CARD_INDEX, "name": CARD_NAME, "profiles": {
        STEREO_PROFILE: {"available": "yes", "priority": 100},
        SURROUND_PROFILE: {"available": "yes", "priority": 50},
        "output:analog-surround-71": {"available": "no", "priority": 200},
        "output:custom": {"available": "unknown", "priority": 0}
    }}])
}

fn sinks(left: u32, right: u32) -> Value {
    json!([{"index": SINK_INDEX, "name": SINK_NAME, "card": CARD_INDEX,
        "mute": false, "channel_map": "front-left,front-right", "volume": {
            "front-left": {"value": left}, "front-right": {"value": right}
        }}])
}

struct Step {
    arguments: Vec<String>,
    output: Result<PulseCommandOutput, PulseError>,
}

struct MockRunner {
    owner: ThreadId,
    steps: Mutex<VecDeque<Step>>,
}

impl MockRunner {
    fn new(steps: Vec<(Vec<String>, Result<PulseCommandOutput, PulseError>)>) -> Arc<Self> {
        Arc::new(Self { owner: thread::current().id(), steps: Mutex::new(steps.into_iter()
            .map(|(arguments, output)| Step { arguments, output }).collect()) })
    }

    fn assert_finished(&self) { assert!(self.steps.lock().unwrap().is_empty()); }
}

impl PulseCommandRunner for MockRunner {
    fn run(&self, arguments: &[String]) -> Result<PulseCommandOutput, PulseError> {
        assert_ne!(thread::current().id(), self.owner, "process boundary ran on owner thread");
        let step = self.steps.lock().unwrap().pop_front().expect("unexpected command");
        assert_eq!(arguments, step.arguments);
        step.output
    }
}

struct ThreadWake(thread::Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) { self.0.unpark(); }

    fn wake_by_ref(self: &Arc<Self>) { self.0.unpark(); }
}

fn wait<T: Clone>(future: &mut PulseFuture<T>) -> Result<T, PulseError> {
    let deadline = Instant::now() + TEST_TIMEOUT;
    let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
    loop {
        if let Poll::Ready(result) = Pin::new(&mut *future).poll(&mut Context::from_waker(&waker)) {
            return result;
        }
        assert!(Instant::now() < deadline, "worker future did not complete");
        thread::park_timeout(POLL_INTERVAL);
    }
}

#[test]
fn discovery_parses_owned_cards_profiles_and_ordered_sink_channels_on_worker() {
    let runner = MockRunner::new(discovery_steps(cards(), sinks(HALF_RAW, PULSE_NORMAL_VOLUME)));
    let adapter = PulseAudioAdapter::new(runner.clone());
    let mut future = adapter.discover_async().unwrap();
    let snapshot = wait(&mut future).unwrap();
    assert_eq!(snapshot.cards[0].id, AudioCardId::new(CARD_INDEX));
    assert_eq!(snapshot.cards[0].name, CARD_NAME);
    let profile = snapshot.cards[0].profiles.iter().find(|profile| profile.name == STEREO_PROFILE).unwrap();
    assert_eq!(profile.mode, Some(SoundMode::Stereo));
    assert_eq!(profile.availability, PulseAvailability::Available);
    assert_eq!(snapshot.sinks[0].name, SINK_NAME);
    assert_eq!(snapshot.sinks[0].channels[0].position, Some(ChannelPosition::FrontLeft));
    assert_eq!(snapshot.sinks[0].channels[0].raw_volume, HALF_RAW);
    assert_eq!(snapshot.sinks[0].channels[1].raw_volume, PULSE_NORMAL_VOLUME);
    assert!(!future.cancel());
    runner.assert_finished();
}

#[test]
fn discovery_accepts_profile_arrays_and_channel_map_arrays_without_guessing_positions() {
    let card_json = json!([{"index": CARD_INDEX, "name": CARD_NAME, "profiles": [
        {"name": STEREO_PROFILE, "available": true, "priority": 100}
    ]}]);
    let sink_json = json!([{"index": SINK_INDEX, "name": SINK_NAME, "card": null,
        "mute": true, "channel_map": ["front-right", "aux0"], "volume": {
            "front-right": {"value": HALF_RAW}, "aux0": {"value": QUARTER_RAW}
        }}]);
    let runner = MockRunner::new(discovery_steps(card_json, sink_json));
    let adapter = PulseAudioAdapter::new(runner.clone());
    let snapshot = wait(&mut adapter.discover_async().unwrap()).unwrap();
    assert_eq!(snapshot.cards[0].profiles[0].availability, PulseAvailability::Available);
    assert_eq!(snapshot.sinks[0].card, None);
    assert!(snapshot.sinks[0].muted);
    assert_eq!(snapshot.sinks[0].channels[0].position, Some(ChannelPosition::FrontRight));
    assert_eq!(snapshot.sinks[0].channels[1].position, None);
    runner.assert_finished();
}

#[test]
fn percentages_outside_zero_through_hundred_are_rejected() {
    for invalid in [f64::NAN, f64::INFINITY, -1.0, 101.0] {
        assert_eq!(PulseVolumePercent::new(invalid), Err(PulseError::InvalidVolume));
    }
    assert_eq!(PulseVolumePercent::new(0.0).unwrap().value(), 0.0);
    assert_eq!(PulseVolumePercent::new(100.0).unwrap().value(), 100.0);
}

#[test]
fn missing_utility_unavailable_service_and_malformed_json_have_distinct_errors() {
    for output in [Err(PulseError::MissingUtility), failure("Connection failure: Connection refused"),
        Ok(PulseCommandOutput { status: 0, stdout: b"not JSON".to_vec(), stderr: Vec::new() })] {
        let expected = output.clone();
        let runner = MockRunner::new(vec![(info_args(), output)]);
        let adapter = PulseAudioAdapter::new(runner.clone());
        let result = wait(&mut adapter.discover_async().unwrap());
        match expected {
            Err(PulseError::MissingUtility) => assert_eq!(result, Err(PulseError::MissingUtility)),
            Ok(output) if output.status != 0 => assert!(matches!(result, Err(PulseError::ServiceUnavailable(_)))),
            _ => assert!(matches!(result, Err(PulseError::InvalidJson(_)))),
        }
        runner.assert_finished();
    }
}

#[test]
fn invalid_discovery_shapes_and_duplicate_channel_maps_fail_explicitly() {
    let invalid_sinks = [json!({}), json!([{"index": SINK_INDEX, "name": SINK_NAME,
        "mute": false, "channel_map": "front-left,front-left", "volume": {"front-left": {"value": HALF_RAW}}}]),
        json!([{"index": SINK_INDEX, "name": SINK_NAME, "mute": false,
            "channel_map": "front-left", "volume": {}}])];
    for sink_json in invalid_sinks {
        let runner = MockRunner::new(discovery_steps(cards(), sink_json));
        let adapter = PulseAudioAdapter::new(runner.clone());
        assert!(matches!(wait(&mut adapter.discover_async().unwrap()), Err(PulseError::InvalidJson(_))));
        runner.assert_finished();
    }
}

#[derive(Default)]
struct CounterWake(AtomicUsize);

impl Wake for CounterWake {
    fn wake(self: Arc<Self>) { self.wake_by_ref(); }

    fn wake_by_ref(self: &Arc<Self>) { self.0.fetch_add(1, Ordering::SeqCst); }
}

struct GatedRunner {
    entered: (Mutex<bool>, Condvar),
    released: (Mutex<bool>, Condvar),
    calls: AtomicUsize,
}

impl GatedRunner {
    fn new() -> Arc<Self> {
        Arc::new(Self { entered: (Mutex::new(false), Condvar::new()),
            released: (Mutex::new(false), Condvar::new()), calls: AtomicUsize::new(0) })
    }

    fn await_entry(&self) {
        let entered = self.entered.0.lock().unwrap();
        let (entered, timeout) = self.entered.1.wait_timeout_while(entered, TEST_TIMEOUT, |entered| !*entered).unwrap();
        assert!(*entered && !timeout.timed_out());
    }

    fn release(&self) {
        *self.released.0.lock().unwrap() = true;
        self.released.1.notify_all();
    }
}

impl PulseCommandRunner for GatedRunner {
    fn run(&self, arguments: &[String]) -> Result<PulseCommandOutput, PulseError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.entered.0.lock().unwrap() = true;
        self.entered.1.notify_all();
        let released = self.released.0.lock().unwrap();
        let (released, timeout) = self.released.1.wait_timeout_while(released, TEST_TIMEOUT, |released| !*released).unwrap();
        assert!(*released && !timeout.timed_out());
        if arguments == info_args() { success(server_info()) }
        else if arguments == list_args("cards") { success(cards()) }
        else if arguments == list_args("sinks") { success(sinks(HALF_RAW, PULSE_NORMAL_VOLUME)) }
        else { panic!("cancelled operation unexpectedly ran") }
    }
}

#[test]
fn latest_waiter_wakes_once_and_running_operation_cannot_be_cancelled() {
    let runner = GatedRunner::new();
    let adapter = PulseAudioAdapter::new(runner.clone());
    let mut future = adapter.discover_async().unwrap();
    runner.await_entry();
    let first = Arc::new(CounterWake::default());
    let latest = Arc::new(CounterWake::default());
    assert!(Pin::new(&mut future).poll(&mut Context::from_waker(&Waker::from(first.clone()))).is_pending());
    assert!(Pin::new(&mut future).poll(&mut Context::from_waker(&Waker::from(latest.clone()))).is_pending());
    assert!(!future.cancel());
    runner.release();
    let deadline = Instant::now() + TEST_TIMEOUT;
    while latest.0.load(Ordering::SeqCst) == 0 && Instant::now() < deadline { thread::yield_now(); }
    assert_eq!(first.0.load(Ordering::SeqCst), 0);
    assert_eq!(latest.0.load(Ordering::SeqCst), 1);
    wait(&mut future).unwrap();
    // The terminal result transfers once.
    assert_eq!(wait(&mut future), Err(PulseError::AlreadyTaken));
    assert_eq!(latest.0.load(Ordering::SeqCst), 1);
}

#[test]
fn queued_cancel_and_drop_prevent_requests_behind_running_request() {
    let runner = GatedRunner::new();
    let adapter = PulseAudioAdapter::new(runner.clone());
    let mut first = adapter.discover_async().unwrap();
    runner.await_entry();
    let mut cancelled = adapter.discover_async().unwrap();
    assert!(cancelled.cancel());
    assert!(!cancelled.cancel());
    assert_eq!(wait(&mut cancelled), Err(PulseError::Cancelled));
    let dropped = adapter.discover_async().unwrap();
    drop(dropped);
    runner.release();
    wait(&mut first).unwrap();
    // Only the running discovery's four commands ran.
    assert_eq!(runner.calls.load(Ordering::SeqCst), 4);
}

struct PanickingRunner;

impl PulseCommandRunner for PanickingRunner {
    fn run(&self, _: &[String]) -> Result<PulseCommandOutput, PulseError> { panic!("intentional worker runner failure") }
}

#[test]
fn worker_runner_panics_complete_future_and_keep_worker_usable() {
    let adapter = PulseAudioAdapter::new(Arc::new(PanickingRunner));
    let mut future = adapter.discover_async().unwrap();
    assert_eq!(wait(&mut future), Err(PulseError::WorkerPanicked));
    assert_eq!(wait(&mut future), Err(PulseError::AlreadyTaken));
    assert_eq!(wait(&mut adapter.discover_async().unwrap()), Err(PulseError::WorkerPanicked));
}
