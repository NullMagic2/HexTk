//! Module: hex_toolkit.tests.verify_hex.h01b.support
//! Purpose: Share second-round PCM helpers: descriptor guards, hostile wakers and paired workers.
//! Created: 2026-11-25
//! Architecture: Builds on the round-one gated workers (factories wait on a gate and then fail
//! through the real out-of-range open refusal). Descriptor guards read /proc/self/fd and prove no
//! /dev/snd node is open; hostile wakers panic on wake so scheduling hooks can be checked.

pub use crate::hex_h01_support::*;
use hex_toolkit::{
    AudioDeviceError, AudioPcmDevice, AudioPcmDirection, AudioPcmFormat, AudioPcmWorker,
    AudioPcmWorkerDeviceFactoryError,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Wake, Waker};
use std::time::Instant;

/// Kernel name prefix of the PCM worker thread ("hex-toolkit-pcm-device", cut to 15 bytes).
const PCM_THREAD_PREFIX: &str = "hex-toolkit-pcm";

/// Message carried by every scripted waker panic, so stderr noise is recognizable.
pub const HOSTILE_WAKE: &str = "hex2-h01 scripted waker panic";

fn descriptor_targets() -> Vec<PathBuf> {
    std::fs::read_dir("/proc/self/fd")
        .expect("descriptor table")
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
        .collect()
}

/// No descriptor of this process points into /dev/snd: no PCM, control, timer or sequencer node.
pub fn assert_no_sound_node() {
    for target in descriptor_targets() {
        assert!(
            !target.starts_with("/dev/snd"),
            "a sound device node is open: {}",
            target.display()
        );
    }
}

/// Open socket descriptor targets ("socket:[inode]"); each PCM worker owns one interrupt pair.
pub fn socket_descriptors() -> BTreeSet<String> {
    descriptor_targets()
        .iter()
        .map(|target| target.to_string_lossy().into_owned())
        .filter(|target| target.starts_with("socket:["))
        .collect()
}

/// Live PCM worker threads of this process.
pub fn worker_threads() -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("task table")
        .flatten()
        .filter_map(|task| std::fs::read_to_string(task.path().join("comm")).ok())
        .filter(|name| name.trim_end().starts_with(PCM_THREAD_PREFIX))
        .count()
}

/// Polls a condition until it holds or WAIT_LIMIT expires; returns the last evaluation.
pub fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + WAIT_LIMIT;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

/// A waker whose wake panics; it counts attempts so isolation can be observed.
#[derive(Default)]
pub struct HostileWake {
    attempts: AtomicUsize,
}

impl HostileWake {
    pub fn attempts(&self) -> usize {
        self.attempts.load(Ordering::SeqCst)
    }
}

impl Wake for HostileWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        panic!("{HOSTILE_WAKE}");
    }
}

pub fn hostile_waker() -> (Arc<HostileWake>, Waker) {
    let wake = Arc::new(HostileWake::default());
    (wake.clone(), Waker::from(wake))
}

/// A waker whose last drop panics (only outside an unwind, so it can never abort the binary).
pub struct DropPanicWake {
    pub armed: AtomicBool,
}

impl Wake for DropPanicWake {
    fn wake(self: Arc<Self>) {}
}

impl Drop for DropPanicWake {
    fn drop(&mut self) {
        if self.armed.load(Ordering::SeqCst) && !std::thread::panicking() {
            panic!("{HOSTILE_WAKE}");
        }
    }
}

/// How a paired (PCM plus control) factory fails once its gate opens.
#[derive(Clone, Copy, Debug)]
pub enum PairedEnd {
    /// The real out-of-range PCM open refusal.
    Pcm,
    /// A control-side refusal, as an out-of-range control card would produce.
    Control,
}

/// The paired constructors under test.
#[derive(Clone, Copy, Debug)]
pub enum PairedConstructor {
    Controls,
    ControlsAndAccess,
    ControlsAccessAndTimestamps,
}

/// A paired worker whose factory records its thread name, waits at a gate, then refuses.
pub struct PairedWorker {
    pub worker: AudioPcmWorker,
    pub factory_thread: Arc<Mutex<Option<String>>>,
    pub calls: Arc<AtomicUsize>,
    pub gate: GateGuard,
}

impl PairedWorker {
    pub fn await_factory(&self) {
        assert!(
            eventually(|| self.calls.load(Ordering::SeqCst) == 1),
            "the paired factory never started"
        );
    }
}

pub fn paired_worker(
    constructor: PairedConstructor,
    direction: AudioPcmDirection,
    format: AudioPcmFormat,
    end: PairedEnd,
) -> PairedWorker {
    use hex_toolkit::{AudioPcmAccess, AudioPcmTimestampClock};
    let gate = Arc::new(Gate::default());
    let factory_thread = Arc::new(Mutex::new(None));
    let calls = Arc::new(AtomicUsize::new(0));
    let (factory_gate, thread_name, counter) =
        (gate.clone(), factory_thread.clone(), calls.clone());
    let factory = move || {
        *thread_name.lock().unwrap() = std::thread::current().name().map(str::to_owned);
        counter.fetch_add(1, Ordering::SeqCst);
        factory_gate.pass();
        match end {
            PairedEnd::Pcm => AudioPcmDevice::open(unreachable_endpoint(direction))
                .map(|_| unreachable!("the out-of-range open is refused"))
                .map_err(AudioPcmWorkerDeviceFactoryError::Pcm),
            PairedEnd::Control => Err(AudioPcmWorkerDeviceFactoryError::Control(
                AudioDeviceError::InvalidCardIndex,
            )),
        }
    };
    let configuration = request(format, &STEREO);
    let worker = match constructor {
        PairedConstructor::Controls => {
            AudioPcmWorker::new_with_controls(endpoint(direction), configuration, factory)
        }
        PairedConstructor::ControlsAndAccess => AudioPcmWorker::new_with_controls_and_access(
            endpoint(direction),
            configuration,
            AudioPcmAccess::RwNonInterleaved,
            factory,
        ),
        PairedConstructor::ControlsAccessAndTimestamps => {
            AudioPcmWorker::new_with_controls_access_and_timestamps(
                endpoint(direction),
                configuration,
                AudioPcmAccess::MmapInterleaved,
                AudioPcmTimestampClock::MonotonicRaw,
                factory,
            )
        }
    }
    .expect("valid paired worker input");
    PairedWorker {
        worker,
        factory_thread,
        calls,
        gate: GateGuard(gate),
    }
}
