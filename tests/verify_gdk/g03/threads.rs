//! Module: hex_toolkit.tests.verify_gdk.g03.threads
//! Purpose: Prove the gdk_threads functions: lock initialization and custom lock functions,
//! enter/leave pairing, and idle/timeout sources added from other threads that run under the
//! GDK lock on the main loop.
//! Created: 2026-11-21
//! Architecture: A MainLoop with explicit GdkThreadLocks stands in for GDK's global lock; its
//! Send handle is what gdk_threads_add_* use from worker threads. Custom lock functions record
//! enter/leave so each callback's bracketing is visible. Every loop wait is bounded.

use hex_toolkit::MainContext;
use hex_toolkit::context::{
    ContextError, GdkThreadError, GdkThreadLocks, MainLoop, MainLoopHandle,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LOOP_WAIT: Duration = Duration::from_secs(3);
const SHORT_TIMEOUT_MS: u64 = 30;
const REPEATS: usize = 3;

/// An ordered record shared with lock functions and callbacks on any thread.
#[derive(Clone, Default)]
struct Journal(Arc<Mutex<Vec<String>>>);

impl Journal {
    fn push(&self, entry: impl Into<String>) {
        self.0.lock().unwrap().push(entry.into());
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// A loop whose GDK lock is the journal's custom enter/leave pair.
fn journaled_loop() -> (MainLoop, Journal) {
    let journal = Journal::default();
    let locks = GdkThreadLocks::new();
    let (enter, leave) = (journal.clone(), journal.clone());
    locks
        .threads_set_lock_functions(move || enter.push("enter"), move || leave.push("leave"))
        .unwrap();
    (
        MainLoop::with_thread_locks(MainContext::new(), locks),
        journal,
    )
}

/// Iterates the loop without blocking until the condition holds; false after LOOP_WAIT.
fn iterate_until(main_loop: &MainLoop, condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + LOOP_WAIT;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        main_loop.main_iteration_do(false).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
    condition()
}

/// Adds sources from a worker thread, as gdk_threads_add_* are called off the main thread.
fn from_thread<T: Send + 'static>(
    handle: &MainLoopHandle,
    add: impl FnOnce(&MainLoopHandle) -> T + Send + 'static,
) -> T {
    let handle = handle.clone();
    std::thread::spawn(move || add(&handle)).join().unwrap()
}

#[test]
fn threads_init_makes_enter_exclusive_and_leave_releases_it() {
    let locks = GdkThreadLocks::new();
    // Before gdk_threads_init enter and leave do nothing and never block.
    locks.threads_enter().unwrap();
    locks.threads_enter().unwrap();
    locks.threads_leave().unwrap();
    locks.threads_init();
    locks.threads_init();
    locks.threads_enter().unwrap();
    assert_eq!(
        locks.threads_enter(),
        Err(GdkThreadError::ReentrantEnter),
        "the default GDK mutex is not recursive"
    );
    // Another thread waits for the lock until this one leaves.
    let entered = Arc::new(AtomicUsize::new(0));
    let (other, flag) = (locks.clone(), entered.clone());
    let waiter = std::thread::spawn(move || {
        other.threads_enter().unwrap();
        flag.store(1, Ordering::SeqCst);
        assert_eq!(
            other.threads_leave(),
            Ok(()),
            "the owner leaves its own lock"
        );
    });
    std::thread::sleep(Duration::from_millis(SHORT_TIMEOUT_MS));
    assert_eq!(entered.load(Ordering::SeqCst), 0, "the waiter is blocked");
    locks.threads_leave().unwrap();
    waiter.join().unwrap();
    assert_eq!(entered.load(Ordering::SeqCst), 1);
    // Leaving an unlocked default lock is tolerated; a foreign owner cannot be released.
    locks.threads_leave().unwrap();
    locks.threads_enter().unwrap();
    let other = locks.clone();
    let foreign = std::thread::spawn(move || other.threads_leave())
        .join()
        .unwrap();
    assert_eq!(foreign, Err(GdkThreadError::ForeignLeave));
    locks.threads_leave().unwrap();
    // Lock functions can no longer be installed once the default lock exists.
    assert_eq!(
        locks.threads_set_lock_functions(|| {}, || {}),
        Err(GdkThreadError::AlreadyConfigured)
    );
}

#[test]
fn custom_lock_functions_run_for_enter_and_leave_and_cannot_be_replaced() {
    let journal = Journal::default();
    let locks = GdkThreadLocks::default();
    let (enter, leave) = (journal.clone(), journal.clone());
    locks
        .threads_set_lock_functions(move || enter.push("enter"), move || leave.push("leave"))
        .unwrap();
    assert_eq!(
        locks.threads_set_lock_functions(|| {}, || {}),
        Err(GdkThreadError::AlreadyConfigured),
        "set_lock_functions is a one-time configuration"
    );
    // threads_init keeps the custom functions instead of installing the default mutex.
    locks.threads_init();
    locks.threads_enter().unwrap();
    locks.threads_enter().unwrap();
    locks.threads_leave().unwrap();
    locks.threads_leave().unwrap();
    assert_eq!(journal.take(), ["enter", "enter", "leave", "leave"]);
    // Clones share one configuration across threads.
    let other = locks.clone();
    std::thread::spawn(move || {
        other.threads_enter().unwrap();
        other.threads_leave().unwrap();
    })
    .join()
    .unwrap();
    assert_eq!(journal.take(), ["enter", "leave"]);
}

#[test]
fn threads_add_idle_runs_under_the_lock_and_repeats_while_true() {
    let (main_loop, journal) = journaled_loop();
    let handle = main_loop.handle();
    let runs = Arc::new(AtomicUsize::new(0));
    let (counter, log) = (runs.clone(), journal.clone());
    let id = from_thread(&handle, move |handle| {
        handle.idle_add(move || {
            log.push("idle");
            counter.fetch_add(1, Ordering::SeqCst) + 1 < REPEATS
        })
    })
    .unwrap();
    assert!(iterate_until(&main_loop, || runs.load(Ordering::SeqCst) == REPEATS));
    // A few more iterations: the source removed itself by returning false.
    for _ in 0..REPEATS {
        main_loop.main_iteration_do(false).unwrap();
    }
    assert_eq!(runs.load(Ordering::SeqCst), REPEATS);
    let expected: Vec<String> = (0..REPEATS)
        .flat_map(|_| ["enter", "idle", "leave"])
        .map(str::to_owned)
        .collect();
    assert_eq!(
        journal.take(),
        expected,
        "every run is bracketed by the lock"
    );
    assert!(!main_loop.source_remove(id), "a finished source is gone");
}

#[test]
fn threads_add_idle_full_orders_by_priority_and_removal_stops_it() {
    const HIGH: i32 = -10;
    const LOW: i32 = 300;
    let (main_loop, journal) = journaled_loop();
    let handle = main_loop.handle();
    let log = journal.clone();
    let ids = from_thread(&handle, move |handle| {
        let (low_log, high_log, removed_log) = (log.clone(), log.clone(), log);
        let low = handle
            .idle_add_full(LOW, move || {
                low_log.push("low");
                false
            })
            .unwrap();
        let high = handle
            .idle_add_full(HIGH, move || {
                high_log.push("high");
                false
            })
            .unwrap();
        let removed = handle
            .idle_add_full(HIGH, move || {
                removed_log.push("removed");
                true
            })
            .unwrap();
        assert!(handle.source_remove(removed), "removal before it runs");
        assert!(
            !handle.source_remove(removed),
            "a second removal is refused"
        );
        (low, high)
    });
    assert_ne!(ids.0, ids.1, "every source has its own id");
    assert!(iterate_until(&main_loop, || journal
        .0
        .lock()
        .unwrap()
        .contains(&"low".to_owned())));
    assert_eq!(
        journal.take(),
        ["enter", "high", "leave", "enter", "low", "leave"],
        "the higher priority idle runs first and a removed one never runs"
    );
    // A source of another loop is not this loop's to remove.
    let other = MainLoop::new(MainContext::new());
    let foreign = other.handle().idle_add(|| false).unwrap();
    assert!(!handle.source_remove(foreign));
    assert!(other.source_remove(foreign));
}

#[test]
fn threads_add_timeout_and_timeout_full_wait_their_interval() {
    let (main_loop, journal) = journaled_loop();
    let handle = main_loop.handle();
    let fired = Arc::new(Mutex::new(Vec::new()));
    let start = Instant::now();
    let (plain, full) = (fired.clone(), fired.clone());
    from_thread(&handle, move |handle| {
        handle
            .timeout_add(SHORT_TIMEOUT_MS, move || {
                plain.lock().unwrap().push(("timeout", start.elapsed()));
                false
            })
            .unwrap();
        handle
            .timeout_add_full(-1, SHORT_TIMEOUT_MS * 2, move || {
                full.lock().unwrap().push(("full", start.elapsed()));
                false
            })
            .unwrap();
    });
    assert!(iterate_until(&main_loop, || fired.lock().unwrap().len() == 2));
    let fired = fired.lock().unwrap().clone();
    assert_eq!(fired[0].0, "timeout");
    assert!(fired[0].1 >= Duration::from_millis(SHORT_TIMEOUT_MS));
    assert_eq!(fired[1].0, "full");
    assert!(fired[1].1 >= Duration::from_millis(SHORT_TIMEOUT_MS * 2));
    assert_eq!(journal.take(), ["enter", "leave", "enter", "leave"]);
    // The longest millisecond interval is accepted and simply never comes due here; zero
    // fires on the next iteration.
    let never = handle
        .timeout_add(u64::MAX, || panic!("never due"))
        .unwrap();
    let zero = Arc::new(AtomicUsize::new(0));
    let counter = zero.clone();
    handle
        .timeout_add(0, move || {
            counter.fetch_add(1, Ordering::SeqCst);
            false
        })
        .unwrap();
    assert!(iterate_until(&main_loop, || zero.load(Ordering::SeqCst) == 1));
    assert!(handle.source_remove(never));
}

#[test]
fn threads_add_timeout_seconds_fire_after_whole_seconds() {
    let (main_loop, journal) = journaled_loop();
    let handle = main_loop.handle();
    let fired = Arc::new(Mutex::new(Vec::new()));
    let start = Instant::now();
    let (one, zero) = (fired.clone(), fired.clone());
    from_thread(&handle, move |handle| {
        handle
            .timeout_add_seconds(1, move || {
                one.lock().unwrap().push(("one", start.elapsed()));
                false
            })
            .unwrap();
        handle
            .timeout_add_seconds_full(-1, 0, move || {
                zero.lock().unwrap().push(("zero", start.elapsed()));
                false
            })
            .unwrap();
    });
    assert!(iterate_until(&main_loop, || fired.lock().unwrap().len() == 2));
    let fired = fired.lock().unwrap().clone();
    assert_eq!(fired[0].0, "zero", "a zero-second timeout runs first");
    assert_eq!(fired[1].0, "one");
    assert!(fired[1].1 >= Duration::from_secs(1));
    assert_eq!(journal.take(), ["enter", "leave", "enter", "leave"]);
    assert_eq!(
        handle.timeout_add_seconds_full(0, u64::MAX, || false),
        Err(ContextError::InvalidTimeout)
    );
}

#[test]
fn a_closed_or_dropped_loop_refuses_new_thread_sources_and_never_runs_old_ones() {
    let (main_loop, journal) = journaled_loop();
    let handle = main_loop.handle();
    let runs = Arc::new(AtomicUsize::new(0));
    let counter = runs.clone();
    from_thread(&handle, move |handle| {
        handle
            .timeout_add(SHORT_TIMEOUT_MS, move || {
                counter.fetch_add(1, Ordering::SeqCst);
                true
            })
            .unwrap()
    });
    // A source removed while it is due never runs.
    let removed = handle
        .idle_add(|| panic!("a removed idle never runs"))
        .unwrap();
    assert!(handle.source_remove(removed));
    assert!(iterate_until(&main_loop, || runs.load(Ordering::SeqCst) >= 1));
    assert!(handle.close(), "the first close succeeds");
    assert!(!handle.close(), "the loop closes once");
    assert!(handle.is_closed());
    let before = runs.load(Ordering::SeqCst);
    assert_eq!(
        main_loop.main_iteration_do(false),
        Err(ContextError::Closed)
    );
    std::thread::sleep(Duration::from_millis(SHORT_TIMEOUT_MS * 2));
    assert!(main_loop.main_iteration_do(false).is_err());
    assert_eq!(
        runs.load(Ordering::SeqCst),
        before,
        "a closed loop runs nothing"
    );
    let refused = from_thread(&handle, |handle| {
        (
            handle.idle_add(|| false).err(),
            handle.idle_add_full(0, || false).err(),
            handle.timeout_add(1, || false).err(),
            handle.timeout_add_full(0, 1, || false).err(),
            handle.timeout_add_seconds(1, || false).err(),
            handle.timeout_add_seconds_full(0, 1, || false).err(),
        )
    });
    assert_eq!(
        refused,
        (
            Some(ContextError::Closed),
            Some(ContextError::Closed),
            Some(ContextError::Closed),
            Some(ContextError::Closed),
            Some(ContextError::Closed),
            Some(ContextError::Closed)
        )
    );
    let entries = journal.take();
    assert_eq!(entries.len() % 2, 0, "every enter has its leave");
    // Dropping the loop closes a handle that outlives it.
    let (dropped, _) = journaled_loop();
    let orphan = dropped.handle();
    drop(dropped);
    assert_eq!(orphan.idle_add(|| false), Err(ContextError::Closed));
}

#[test]
fn sources_added_from_many_threads_each_run_once_under_the_lock() {
    const THREADS: usize = 4;
    const PER_THREAD: usize = 5;
    let (main_loop, journal) = journaled_loop();
    let handle = main_loop.handle();
    let runs = Arc::new(AtomicUsize::new(0));
    let workers: Vec<_> = (0..THREADS)
        .map(|index| {
            let (handle, runs, log) = (handle.clone(), runs.clone(), journal.clone());
            std::thread::spawn(move || {
                for item in 0..PER_THREAD {
                    let (runs, log) = (runs.clone(), log.clone());
                    let callback = move || {
                        log.push(format!("run {index}.{item}"));
                        runs.fetch_add(1, Ordering::SeqCst);
                        false
                    };
                    if item % 2 == 0 {
                        handle.idle_add(callback).unwrap();
                    } else {
                        handle.timeout_add(1, callback).unwrap();
                    }
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    assert!(iterate_until(&main_loop, || runs.load(Ordering::SeqCst)
        == THREADS * PER_THREAD));
    for _ in 0..REPEATS {
        main_loop.main_iteration_do(false).unwrap();
    }
    assert_eq!(
        runs.load(Ordering::SeqCst),
        THREADS * PER_THREAD,
        "each source ran once"
    );
    let entries = journal.take();
    assert_eq!(entries.len(), THREADS * PER_THREAD * 3);
    for triple in entries.chunks(3) {
        assert_eq!(triple[0], "enter");
        assert!(triple[1].starts_with("run "));
        assert_eq!(triple[2], "leave");
    }
}
