//! Module: hex_toolkit.tests.verify_hex.h02b.support
//! Purpose: Share second-round session, device and PulseAudio helpers for hex2-h02.
//! Created: 2026-11-25
//! Architecture: Builds on the round-one fakes. LivePactl wraps FakePactl so a test can take
//! the service down or act as another pactl client; control workers run factories that wait
//! on a gate and return a typed refusal without calling any open path. Guards prove that no
//! /dev/snd node is open and that no socket names a sound-server path outside the sandbox.

use crate::hex_h01_support::{Gate, GateGuard, WAIT_LIMIT};
pub use crate::hex_h01b_support::{assert_no_sound_node, worker_threads};
pub use crate::hex_h02_support::{
    CARD_INDEX, CARD_NAME, CARD_SINK_INDEX, CARD_SINK_NAME, FIRST_COOKIE, FakePactl, FakeServer,
    HALF, HEADPHONE_PORT, NORMAL, RESTARTED_COOKIE, SINK_INDEX, SINK_NAME, STEREO_PROFILE,
    SURROUND51_MAP, SURROUND51_PROFILE, counting_waker, done, poll_once, wait,
};
use hex_toolkit::{
    AudioDeviceError, AudioDeviceWorker, PulseAudioAdapter, PulseCommandOutput, PulseCommandRunner,
    PulseEndpoint, PulseEndpointCommand, PulseEndpointDirection, PulseEndpointId, PulseError,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, MutexGuard};
use std::time::Instant;

/// Kernel name prefix of the control worker thread ("hex-toolkit-audio-control", 15 bytes).
const CONTROL_THREAD_PREFIX: &str = "hex-toolkit-aud";
/// What pactl prints when no daemon answers on the server socket.
pub const SERVICE_DOWN_STDERR: &str = "Connection failure: Connection refused";
const SERVICE_DOWN_STATUS: i32 = 1;
const SOUND_SERVER_WORDS: [&str; 2] = ["pulse", "pipewire"];
const UNIX_TABLE: &str = "/proc/self/net/unix";
const UNIX_INODE_COLUMN: usize = 6;
const UNIX_PATH_COLUMN: usize = 7;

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

/// No socket of this process is bound or named under a sound-server path, and every named
/// socket lies under the sandbox (the parent of the runner's HOME).
pub fn assert_no_foreign_socket() {
    let sandbox = std::env::var_os("HOME")
        .map(|home| {
            Path::new(&home)
                .parent()
                .unwrap_or(Path::new("/"))
                .to_owned()
        })
        .expect("the runner sets HOME");
    let inodes: Vec<String> = std::fs::read_dir("/proc/self/fd")
        .expect("descriptor table")
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
        .filter_map(|target| {
            let text = target.to_string_lossy().into_owned();
            let inode = text.strip_prefix("socket:[")?.strip_suffix(']')?;
            Some(inode.to_owned())
        })
        .collect();
    let table = std::fs::read_to_string(UNIX_TABLE).expect("unix socket table");
    for line in table.lines().skip(1) {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let (Some(inode), Some(path)) = (
            columns.get(UNIX_INODE_COLUMN),
            columns.get(UNIX_PATH_COLUMN),
        ) else {
            continue;
        };
        if !inodes.iter().any(|owned| owned == inode) {
            continue;
        }
        let lower = path.to_ascii_lowercase();
        assert!(
            !SOUND_SERVER_WORDS.iter().any(|word| lower.contains(word)),
            "a socket names a sound server path: {path}"
        );
        assert!(
            path.starts_with('@') || Path::new(path).starts_with(&sandbox),
            "a socket names a path outside the sandbox: {path}"
        );
    }
}

/// Live native control worker threads of this process.
pub fn control_threads() -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("task table")
        .flatten()
        .filter_map(|task| std::fs::read_to_string(task.path().join("comm")).ok())
        .filter(|name| name.trim_end().starts_with(CONTROL_THREAD_PREFIX))
        .count()
}

/// A control worker whose factory waits at a gate, then refuses with InvalidCardIndex. The
/// factory never calls an open path, so no node path is even built.
pub struct RefusingControl {
    pub worker: AudioDeviceWorker,
    pub entered: Arc<AtomicBool>,
    pub gate: GateGuard,
}

impl RefusingControl {
    pub fn new() -> Self {
        let gate = Arc::new(Gate::default());
        let entered = Arc::new(AtomicBool::new(false));
        let (factory_gate, flag) = (gate.clone(), entered.clone());
        let worker = AudioDeviceWorker::new(move || {
            flag.store(true, Ordering::SeqCst);
            factory_gate.pass();
            Err(AudioDeviceError::InvalidCardIndex)
        })
        .expect("control worker thread");
        let refusing = Self {
            worker,
            entered,
            gate: GateGuard(gate),
        };
        assert!(
            eventually(|| refusing.entered.load(Ordering::SeqCst)),
            "the control factory never started"
        );
        refusing
    }
}

/// FakePactl with a service switch and an external-client entry point. While down, every
/// command fails as pactl does without a daemon; external commands leave no adapter log entry.
pub struct LivePactl {
    pub pactl: FakePactl,
    down: AtomicBool,
    refused_while_down: AtomicUsize,
}

impl LivePactl {
    pub fn server(&self) -> MutexGuard<'_, FakeServer> {
        self.pactl.server()
    }

    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    pub fn refused_while_down(&self) -> usize {
        self.refused_while_down.load(Ordering::SeqCst)
    }

    /// Run one command as another pactl client of the same server.
    pub fn external(&self, arguments: &[&str]) {
        let arguments: Vec<String> = arguments.iter().map(|word| (*word).to_owned()).collect();
        let output = self.pactl.run(&arguments).expect("external command");
        assert_eq!(output.status, 0, "the external client was refused");
        self.server().log.pop();
    }

    /// Adapter write commands, without the global options before the separator.
    pub fn writes(&self) -> Vec<String> {
        self.server()
            .writes()
            .iter()
            .map(|arguments| {
                let separator = arguments.iter().position(|item| item == "--").unwrap();
                arguments[separator + 1..].join(" ")
            })
            .collect()
    }

    pub fn commands(&self) -> usize {
        self.server().log.len()
    }
}

impl PulseCommandRunner for LivePactl {
    fn run(&self, arguments: &[String]) -> Result<PulseCommandOutput, PulseError> {
        if self.down.load(Ordering::SeqCst) {
            self.refused_while_down.fetch_add(1, Ordering::SeqCst);
            return Ok(PulseCommandOutput {
                status: SERVICE_DOWN_STATUS,
                stdout: Vec::new(),
                stderr: SERVICE_DOWN_STDERR.as_bytes().to_vec(),
            });
        }
        self.pactl.run(arguments)
    }
}

pub fn live(server: FakeServer) -> (Arc<LivePactl>, PulseAudioAdapter) {
    let runner = Arc::new(LivePactl {
        pactl: FakePactl {
            state: std::sync::Mutex::new(server),
        },
        down: AtomicBool::new(false),
        refused_while_down: AtomicUsize::new(0),
    });
    let adapter = PulseAudioAdapter::new(runner.clone());
    (runner, adapter)
}

pub fn endpoint_named(
    adapter: &PulseAudioAdapter,
    direction: PulseEndpointDirection,
    name: &str,
) -> PulseEndpoint {
    done(adapter.discover_endpoints_async(direction))
        .expect("endpoint discovery")
        .into_iter()
        .find(|endpoint| endpoint.id.name() == name)
        .expect("the named endpoint")
}

pub fn apply(
    adapter: &PulseAudioAdapter,
    id: &PulseEndpointId,
    command: PulseEndpointCommand,
) -> Result<(), PulseError> {
    done(adapter.apply_endpoint_async(id, &command))
}

pub fn observe(
    adapter: &PulseAudioAdapter,
    id: &PulseEndpointId,
) -> Result<PulseEndpoint, PulseError> {
    done(adapter.observe_endpoint_async(id))
}

pub fn raw_volumes(endpoint: &PulseEndpoint) -> Vec<u32> {
    endpoint
        .channels
        .iter()
        .map(|channel| channel.raw_volume)
        .collect()
}
