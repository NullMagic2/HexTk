//! Module: hex_toolkit.tests.fake_alsa.harness
//! Purpose: Bounded waiting and process-hygiene guards for tests that drive the fake ALSA kernel.
//! Created: 2026-11-25
//! Architecture: Self-contained so any test binary including fake_alsa gets them: a parking
//! block_on with a hard deadline, a bounded condition poll, and /proc/self checks that no
//! descriptor points into /dev/snd, that no Unix socket names a sound server or a path outside
//! the sandbox, and how many descriptors are open (for leak checks).

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

/// Upper bound of every wait on a worker reply or condition.
pub const WAIT_LIMIT: Duration = Duration::from_secs(5);
const SOUND_DIRECTORY: &str = "/dev/snd";
const SOUND_SERVER_WORDS: [&str; 2] = ["pulse", "pipewire"];
const UNIX_TABLE: &str = "/proc/self/net/unix";
const UNIX_INODE_COLUMN: usize = 6;
const UNIX_PATH_COLUMN: usize = 7;

struct ParkWake(Thread);

impl Wake for ParkWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Poll a future to completion on this thread; panics after WAIT_LIMIT.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    let waker = Waker::from(Arc::new(ParkWake(thread::current())));
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        if let Poll::Ready(output) = Pin::new(&mut future).poll(&mut Context::from_waker(&waker)) {
            return output;
        }
        let now = Instant::now();
        assert!(
            now < deadline,
            "future did not complete within the wait limit"
        );
        thread::park_timeout(deadline - now);
    }
}

/// Poll a condition until it holds or WAIT_LIMIT expires; returns the last evaluation.
pub fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + WAIT_LIMIT;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::yield_now();
    }
    condition()
}

fn descriptor_targets() -> Vec<String> {
    std::fs::read_dir("/proc/self/fd")
        .expect("descriptor table")
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
        .map(|target| target.to_string_lossy().into_owned())
        .collect()
}

pub fn open_descriptors() -> usize {
    descriptor_targets().len()
}

/// No descriptor of this process refers to a /dev/snd node.
pub fn assert_no_sound_node() {
    for target in descriptor_targets() {
        assert!(
            !Path::new(&target).starts_with(SOUND_DIRECTORY),
            "open: {target}"
        );
    }
}

/// No socket of this process names a sound-server path, and every named socket lies under the
/// sandbox (the parent of the runner's HOME) or the abstract namespace.
pub fn assert_no_foreign_socket() {
    let sandbox = std::env::var_os("HOME")
        .map(|home| {
            Path::new(&home)
                .parent()
                .unwrap_or(Path::new("/"))
                .to_owned()
        })
        .expect("the runner sets HOME");
    let inodes: Vec<String> = descriptor_targets()
        .iter()
        .filter_map(|target| {
            Some(
                target
                    .strip_prefix("socket:[")?
                    .strip_suffix(']')?
                    .to_owned(),
            )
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
            "sound server socket: {path}"
        );
        assert!(
            path.starts_with('@') || Path::new(path).starts_with(&sandbox),
            "socket outside the sandbox: {path}"
        );
    }
}

/// Both hygiene guards at once, for the end of every fake-backed test.
pub fn assert_clean_process() {
    assert_no_sound_node();
    assert_no_foreign_socket();
}
