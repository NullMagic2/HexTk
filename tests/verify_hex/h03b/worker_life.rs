//! Module: hex_toolkit.tests.verify_hex.h03b.worker_life
//! Purpose: Prove per-operation worker lifecycles for window metadata, focus, GPU, ICC and
//! output jobs: queued cancellation, drop, shutdown, refusal and continued service.
//! Created: 2026-11-25
//! Architecture: A worker on its own Xvfb connection is held busy by a ReadNextMessage job
//! that an observer releases with a property change on a dedicated blocker window, so every
//! later job is observed while queued. The observer then reads what each job really wrote.

use crate::hex_h03_native::{IccGuard, icc_profile, write_root_icc};
use crate::hex_h03b_support::{NATIVE_WAIT, atom, atom_name, connect, read_property, wait};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::x11::{
    X11ClientDecoration, X11CloseButtonPolicy, X11Error, X11EventMask, X11FocusDestination,
    X11FocusRevert, X11FocusTime, X11GpuProtocol, X11GpuProtocolVersion, X11NormalSizeHints,
    X11PropertyData, X11ScreenIccState, X11Window, X11WindowGeometry, X11WmInputModel,
};
use hex_toolkit::x11_worker::{
    MAX_X11_WORKER_REQUESTS, X11AdmissionError, X11Operation, X11OperationFuture,
    X11OperationResult, X11OperationStatus, X11Worker, X11WorkerError,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 3,
    y: 4,
    width: 40,
    height: 30,
};
const STATUS_POLL: Duration = Duration::from_millis(5);
const PRESENT_OFFER: X11GpuProtocolVersion = X11GpuProtocolVersion { major: 1, minor: 2 };
const PREDEFINED_CARDINAL: u32 = 6;
const PREDEFINED_STRING: u32 = 31;
const MOTIF_FUNCTIONS_FLAG: u32 = 1;
const MOTIF_DECORATIONS_FLAG: u32 = 2;
const INPUT_HINT_FLAG: u32 = 1;

fn run(worker: &X11Worker, operation: X11Operation) -> X11OperationResult {
    let mut future = worker.submit(operation).expect("admitted");
    wait(&mut future).expect("operation succeeds")
}

fn failure(worker: &X11Worker, operation: X11Operation) -> Arc<X11Error> {
    match wait(&mut worker.submit(operation).expect("admitted")) {
        Err(X11WorkerError::Connection(error)) => error,
        other => panic!("expected a connection error: {other:?}"),
    }
}

fn wait_status(future: &X11OperationFuture, status: X11OperationStatus) {
    let deadline = Instant::now() + NATIVE_WAIT;
    while future.status() != status {
        assert!(Instant::now() < deadline, "status {status:?} not reached");
        std::thread::sleep(STATUS_POLL);
    }
}

fn create(worker: &X11Worker, events: X11EventMask) -> X11Window {
    match run(
        worker,
        X11Operation::Create {
            geometry: GEOMETRY,
            events,
        },
    ) {
        X11OperationResult::Created { window, .. } => window,
        other => panic!("not created: {other:?}"),
    }
}

/// Worker plus a blocker window whose property changes release a running ReadNextMessage.
struct Held {
    worker: X11Worker,
    blocker: X11Window,
    observer: hex_toolkit::x11::X11Connection,
}

impl Held {
    fn new() -> Self {
        let worker = X11Worker::with_factory(|| Ok(connect())).unwrap();
        let blocker = create(&worker, X11EventMask::PROPERTY_CHANGED);
        run(&worker, X11Operation::Synchronize);
        Self {
            worker,
            blocker,
            observer: connect(),
        }
    }

    /// Occupies the worker until release; returns the running read.
    fn hold(&self) -> X11OperationFuture {
        let read = self.worker.submit(X11Operation::ReadNextMessage).unwrap();
        wait_status(&read, X11OperationStatus::Running);
        read
    }

    fn release(&mut self) {
        let target = self.observer.peer_window(self.blocker.id()).unwrap();
        let property = atom(&mut self.observer, "HEX_H03B_RELEASE");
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

    fn words(&mut self, window: X11Window, name: &str) -> Option<Vec<u32>> {
        read_property(&mut self.observer, window.id(), name).map(|property| property.words())
    }
}

fn hints() -> X11NormalSizeHints {
    X11NormalSizeHints::new(
        Some(PixelDimensions::new(20, 10).unwrap()),
        Some(PixelDimensions::new(200, 100).unwrap()),
    )
    .unwrap()
}

#[test]
fn queued_metadata_jobs_cancel_or_drop_without_native_writes() {
    let mut held = Held::new();
    let target = create(&held.worker, X11EventMask::DEFAULT);
    let read = held.hold();
    let close = held
        .worker
        .submit(X11Operation::ConfigureCloseButton {
            window: target,
            policy: X11CloseButtonPolicy::Disabled,
        })
        .unwrap();
    let accept = held
        .worker
        .submit(X11Operation::ConfigureAcceptFocus {
            window: target,
            accept_focus: false,
        })
        .unwrap();
    let sizes = held
        .worker
        .submit(X11Operation::SetNormalSizeHints {
            window: target,
            hints: hints(),
        })
        .unwrap();
    let mut input = held
        .worker
        .submit(X11Operation::ConfigureWmInputModel {
            window: target,
            model: X11WmInputModel::Passive,
        })
        .unwrap();
    let mut decoration = held
        .worker
        .submit(X11Operation::ConfigureClientDecoration {
            window: target,
            policy: X11ClientDecoration::Client,
        })
        .unwrap();
    for future in [&close, &accept, &sizes, &input, &decoration] {
        assert_eq!(future.status(), X11OperationStatus::Queued);
    }
    assert!(close.cancel());
    assert!(!close.cancel(), "a second cancel reports nothing new");
    assert!(accept.cancel());
    drop(sizes);
    held.release();
    assert!(matches!(
        wait(&mut { read }),
        Ok(X11OperationResult::Message(_))
    ));
    assert!(matches!(
        wait(&mut input),
        Ok(X11OperationResult::WmInputModelSet)
    ));
    assert!(matches!(
        wait(&mut decoration),
        Ok(X11OperationResult::ClientDecorationSet(_))
    ));
    let mut close = close;
    assert!(matches!(wait(&mut close), Err(X11WorkerError::Cancelled)));
    assert!(matches!(
        wait(&mut close),
        Err(X11WorkerError::AlreadyTaken)
    ));
    run(&held.worker, X11Operation::Synchronize);

    let motif = held
        .words(target, "_MOTIF_WM_HINTS")
        .expect("decoration hints");
    assert_eq!(
        motif[0] & (MOTIF_FUNCTIONS_FLAG | MOTIF_DECORATIONS_FLAG),
        MOTIF_DECORATIONS_FLAG,
        "the cancelled close-button job wrote no functions word"
    );
    let wm_hints = held.words(target, "WM_HINTS").expect("input hints");
    assert_eq!(
        (wm_hints[0] & INPUT_HINT_FLAG, wm_hints[1]),
        (INPUT_HINT_FLAG, 1),
        "the cancelled accept-focus job never cleared the input hint"
    );
    assert!(
        held.words(target, "WM_NORMAL_HINTS").is_none(),
        "a dropped queued size-hint job never ran"
    );

    let read = held.hold();
    let mut queued = held
        .worker
        .submit(X11Operation::SetNormalSizeHints {
            window: target,
            hints: hints(),
        })
        .unwrap();
    let mut close = held
        .worker
        .submit(X11Operation::ConfigureCloseButton {
            window: target,
            policy: X11CloseButtonPolicy::Enabled,
        })
        .unwrap();
    held.worker.request_shutdown();
    let refused = held
        .worker
        .submit(X11Operation::ConfigureAcceptFocus {
            window: target,
            accept_focus: true,
        })
        .err()
        .expect("closed worker refuses");
    assert!(matches!(refused.error, X11WorkerError::Closed));
    assert!(matches!(
        refused.operation,
        X11Operation::ConfigureAcceptFocus { window, accept_focus: true } if window == target
    ));
    held.release();
    assert!(matches!(
        wait(&mut { read }),
        Ok(X11OperationResult::Message(_))
    ));
    assert!(matches!(wait(&mut queued), Err(X11WorkerError::Closed)));
    assert!(matches!(wait(&mut close), Err(X11WorkerError::Closed)));
}

#[test]
fn metadata_and_focus_jobs_on_destroyed_windows_fail_typed_and_the_worker_continues() {
    let mut held = Held::new();
    let target = create(&held.worker, X11EventMask::DEFAULT);
    run(&held.worker, X11Operation::Map(target));
    run(&held.worker, X11Operation::Synchronize);
    assert!(matches!(
        run(
            &held.worker,
            X11Operation::SetInputFocus {
                destination: X11FocusDestination::Owned(target),
                revert_to: X11FocusRevert::Parent,
                time: X11FocusTime::current_time(),
            }
        ),
        X11OperationResult::InputFocusSent(request) if request.opcode == 42
    ));
    match run(&held.worker, X11Operation::GetInputFocus) {
        X11OperationResult::InputFocusObserved(state) => {
            assert_eq!(state.revert_to, X11FocusRevert::Parent);
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        run(&held.worker, X11Operation::Destroy(target)),
        X11OperationResult::Destroyed(_)
    ));
    let observer_root = held.observer.screen().root;
    match run(&held.worker, X11Operation::GetInputFocus) {
        X11OperationResult::InputFocusObserved(state) => {
            assert!(
                matches!(state.focus, hex_toolkit::x11::X11ObservedFocus::Window(window) if window.id() == observer_root),
                "focus reverted to the parent root: {state:?}"
            );
            assert_eq!(
                state.revert_to,
                X11FocusRevert::None,
                "RevertToParent becomes None"
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    let destroyed_jobs = [
        X11Operation::ConfigureCloseButton {
            window: target,
            policy: X11CloseButtonPolicy::Disabled,
        },
        X11Operation::ConfigureAcceptFocus {
            window: target,
            accept_focus: true,
        },
        X11Operation::SetNormalSizeHints {
            window: target,
            hints: hints(),
        },
        X11Operation::ConfigureWmInputModel {
            window: target,
            model: X11WmInputModel::NoInput,
        },
        X11Operation::ConfigureClientDecoration {
            window: target,
            policy: X11ClientDecoration::ServerDefault,
        },
        X11Operation::SetInputFocus {
            destination: X11FocusDestination::Owned(target),
            revert_to: X11FocusRevert::None,
            time: X11FocusTime::current_time(),
        },
    ];
    for operation in destroyed_jobs {
        let label = format!("{operation:?}");
        let error = failure(&held.worker, operation);
        assert!(
            matches!(*error, X11Error::InvalidWindow),
            "{label}: {error:?}"
        );
    }
    assert!(
        !held.worker.is_closed(),
        "local refusals keep the worker open"
    );
    let foreign = connect()
        .create_window(GEOMETRY, X11EventMask::DEFAULT)
        .unwrap()
        .0;
    let error = failure(
        &held.worker,
        X11Operation::SetNormalSizeHints {
            window: foreign,
            hints: hints(),
        },
    );
    assert!(
        matches!(*error, X11Error::InvalidWindow),
        "foreign token: {error:?}"
    );
    let fresh = create(&held.worker, X11EventMask::DEFAULT);
    assert!(matches!(
        run(
            &held.worker,
            X11Operation::SetNormalSizeHints {
                window: fresh,
                hints: hints()
            }
        ),
        X11OperationResult::NormalSizeHintsSet(_)
    ));
    run(&held.worker, X11Operation::Synchronize);
    let normal = held.words(fresh, "WM_NORMAL_HINTS").expect("hints written");
    assert_eq!(&normal[5..9], &[20, 10, 200, 100]);
    held.release();
}

#[test]
fn gpu_and_icc_jobs_refuse_without_dri3_and_follow_queue_lifecycle() {
    let _guard = IccGuard;
    let mut held = Held::new();
    let target = create(&held.worker, X11EventMask::DEFAULT);
    let mut writer = connect();
    let root = writer.peer_window(writer.screen().root).unwrap();
    let icc = atom(&mut writer, "_ICC_PROFILE");
    writer.delete_property(root, icc).unwrap();
    writer.synchronize().unwrap();

    assert!(matches!(
        run(
            &held.worker,
            X11Operation::QueryGpuProtocol {
                protocol: X11GpuProtocol::Present,
                offered: PRESENT_OFFER
            }
        ),
        X11OperationResult::GpuProtocolQueried(Some(version)) if version.major == 1 && version.minor <= 2
    ));
    assert!(matches!(
        run(
            &held.worker,
            X11Operation::QueryGpuProtocol {
                protocol: X11GpuProtocol::Dri3,
                offered: PRESENT_OFFER
            }
        ),
        X11OperationResult::GpuProtocolQueried(None)
    ));
    let unsupported = failure(
        &held.worker,
        X11Operation::QueryGpuProtocol {
            protocol: X11GpuProtocol::Present,
            offered: X11GpuProtocolVersion { major: 2, minor: 0 },
        },
    );
    assert!(matches!(*unsupported, X11Error::Unsupported(_)));
    let modifiers = failure(
        &held.worker,
        X11Operation::QueryDri3Modifiers {
            window: target,
            depth: 24,
            bits_per_pixel: 32,
        },
    );
    assert!(
        !matches!(*modifiers, X11Error::Io(_)),
        "a refusal, not a transport error"
    );
    let prepared = failure(&held.worker, X11Operation::PrepareDri3Output(target));
    assert!(!matches!(*prepared, X11Error::Io(_)));
    assert!(!held.worker.is_closed());
    assert!(matches!(
        run(&held.worker, X11Operation::ReadScreenIccProfile),
        X11OperationResult::ScreenIccProfileRead(X11ScreenIccState::Absent)
    ));

    let read = held.hold();
    let gpu = held
        .worker
        .submit(X11Operation::QueryGpuProtocol {
            protocol: X11GpuProtocol::Present,
            offered: PRESENT_OFFER,
        })
        .unwrap();
    let icc_read = held
        .worker
        .submit(X11Operation::ReadScreenIccProfile)
        .unwrap();
    let mut subscribe = held
        .worker
        .submit(X11Operation::SubscribeScreenIccProfile)
        .unwrap()
        .detach();
    assert!(gpu.cancel() && icc_read.cancel());
    write_root_icc(&mut writer, PREDEFINED_CARDINAL, icc_profile());
    held.release();
    assert!(matches!(
        wait(&mut { read }),
        Ok(X11OperationResult::Message(_))
    ));
    let subscription = match wait(&mut subscribe) {
        Ok(X11OperationResult::ScreenIccSubscribed {
            state: X11ScreenIccState::Parsed(_),
            subscription: Some(subscription),
        }) => subscription,
        other => panic!("unexpected {other:?}"),
    };
    assert!(matches!(wait(&mut { gpu }), Err(X11WorkerError::Cancelled)));
    let second = failure(&held.worker, X11Operation::SubscribeScreenIccProfile);
    assert!(
        matches!(*second, X11Error::Invalid(_)),
        "one subscription per connection"
    );
    assert!(matches!(
        run(&held.worker, X11Operation::CurrentScreenIccSubscription),
        X11OperationResult::ScreenIccSubscriptionCurrent(Some(current)) if current == subscription
    ));
    write_root_icc(&mut writer, PREDEFINED_STRING, b"not a profile".to_vec());
    assert!(matches!(
        run(&held.worker, X11Operation::ReadScreenIccProfile),
        X11OperationResult::ScreenIccProfileRead(X11ScreenIccState::UnsupportedProperty)
    ));
    write_root_icc(&mut writer, PREDEFINED_CARDINAL, vec![7; 64]);
    assert!(matches!(
        run(&held.worker, X11Operation::ReadScreenIccProfile),
        X11OperationResult::ScreenIccProfileRead(X11ScreenIccState::ProfileRejected(_))
    ));
    assert!(matches!(
        run(
            &held.worker,
            X11Operation::UnsubscribeScreenIccProfile(subscription)
        ),
        X11OperationResult::ScreenIccUnsubscribed
    ));
    let retired = failure(
        &held.worker,
        X11Operation::UnsubscribeScreenIccProfile(subscription),
    );
    assert!(matches!(*retired, X11Error::Invalid(_)));
    assert!(matches!(
        run(&held.worker, X11Operation::CurrentScreenIccSubscription),
        X11OperationResult::ScreenIccSubscriptionCurrent(None)
    ));
    let pending = held
        .worker
        .submit(X11Operation::ReadScreenIccProfile)
        .unwrap();
    held.worker.request_shutdown();
    let refused = held
        .worker
        .submit(X11Operation::QueryGpuProtocol {
            protocol: X11GpuProtocol::Dri3,
            offered: PRESENT_OFFER,
        })
        .err()
        .expect("closed");
    assert!(matches!(
        refused.operation,
        X11Operation::QueryGpuProtocol {
            protocol: X11GpuProtocol::Dri3,
            ..
        }
    ));
    assert!(matches!(
        wait(&mut { pending }),
        Ok(X11OperationResult::ScreenIccProfileRead(_)) | Err(X11WorkerError::Closed)
    ));
}

#[test]
fn capacity_observers_wake_on_skipped_cancellations_and_end_with_the_worker() {
    let mut held = Held::new();
    let read = held.hold();
    let mut queued: Vec<X11OperationFuture> = (1..MAX_X11_WORKER_REQUESTS)
        .map(|index| {
            held.worker
                .submit(X11Operation::InternAtom {
                    name: atom_name(&format!("HEX_H03B_CAPACITY_{index}")),
                    only_if_exists: false,
                })
                .unwrap()
        })
        .collect();
    assert!(matches!(
        held.worker
            .submit(X11Operation::Synchronize)
            .err()
            .map(|error| error.error),
        Some(X11WorkerError::Backpressure)
    ));
    let (first_wakes, first) = crate::hex_h01_support::counting_waker();
    let (second_wakes, second) = crate::hex_h01_support::counting_waker();
    let mut early = held.worker.wait_for_capacity().unwrap();
    let mut late = held.worker.wait_for_capacity().unwrap();
    assert!(crate::hex_h01_support::poll_once(&mut early, &first).is_pending());
    assert!(crate::hex_h01_support::poll_once(&mut late, &second).is_pending());
    assert!(queued[0].cancel());
    assert!(
        held.worker.submit(X11Operation::Synchronize).is_err(),
        "a cancelled queued job holds its slot until the worker skips it"
    );
    held.release();
    assert!(matches!(
        wait(&mut { read }),
        Ok(X11OperationResult::Message(_))
    ));
    for future in queued.iter_mut().skip(1) {
        assert!(matches!(
            wait(future),
            Ok(X11OperationResult::AtomInterned(Some(_)))
        ));
    }
    assert!(
        first_wakes.count() >= 1 && second_wakes.count() >= 1,
        "every observer wakes"
    );
    assert!(matches!(
        crate::hex_h01_support::poll_once(&mut early, &first),
        std::task::Poll::Ready(Ok(()))
    ));
    let mut observer = connect();
    assert_eq!(
        observer
            .intern_atom(&atom_name("HEX_H03B_CAPACITY_1"), true)
            .unwrap(),
        None,
        "the skipped job never interned its atom"
    );
    held.worker.request_shutdown();
    assert!(matches!(
        crate::hex_h01_support::poll_once(&mut late, &second),
        std::task::Poll::Ready(Err(X11AdmissionError::Closed))
    ));
    assert!(matches!(
        held.worker.wait_for_capacity(),
        Err(X11AdmissionError::Closed)
    ));
    let survivor = {
        let worker = X11Worker::with_factory(|| Ok(connect())).unwrap();
        let observer = worker.wait_for_capacity().unwrap();
        drop(worker);
        observer
    };
    let mut survivor = survivor;
    assert!(matches!(
        wait(&mut survivor),
        Err(X11AdmissionError::Closed)
    ));
}

#[test]
fn keyboard_queries_on_the_worker_refuse_foreign_ranges_and_follow_the_queue() {
    use hex_toolkit::x11_keyboard::{
        X11KeyboardError, X11KeyboardMappingRequest, X11KeyboardRange, X11ModifierMappingRequest,
    };
    let mut held = Held::new();
    let range = X11KeyboardRange::from_setup(held.observer.setup()).unwrap();
    let foreign = X11KeyboardRange::new(range.minimum() + 1, range.maximum()).unwrap();
    let refused = failure(
        &held.worker,
        X11Operation::GetModifierMapping(X11ModifierMappingRequest::new(foreign)),
    );
    assert!(matches!(
        *refused,
        X11Error::Keyboard(X11KeyboardError::InvalidRange)
    ));
    let foreign_keys = X11KeyboardMappingRequest::all(foreign).unwrap();
    let refused = failure(&held.worker, X11Operation::GetKeyboardMapping(foreign_keys));
    assert!(matches!(
        *refused,
        X11Error::Keyboard(X11KeyboardError::InvalidRange)
    ));
    assert!(!held.worker.is_closed());
    let read = held.hold();
    let keymap = held.worker.submit(X11Operation::KeyboardMapping).unwrap();
    let mut modifiers = held.worker.submit(X11Operation::ModifierMapping).unwrap();
    assert!(keymap.cancel());
    held.release();
    assert!(matches!(
        wait(&mut { read }),
        Ok(X11OperationResult::Message(_))
    ));
    assert!(matches!(
        wait(&mut { keymap }),
        Err(X11WorkerError::Cancelled)
    ));
    match wait(&mut modifiers) {
        Ok(X11OperationResult::ModifiersMapped(map)) => assert_eq!(map.range(), range),
        other => panic!("unexpected {other:?}"),
    }
    match run(&held.worker, X11Operation::KeyboardMapping) {
        X11OperationResult::KeyboardMapped(keymap) => {
            assert_eq!(keymap.query().range(), range);
            assert_eq!(keymap.lookup_unicode_column(38, 0).unwrap(), Some('a'));
        }
        other => panic!("unexpected {other:?}"),
    }
    held.worker.request_shutdown();
    let rejected = held
        .worker
        .submit(X11Operation::ModifierMapping)
        .err()
        .expect("closed");
    assert!(matches!(rejected.operation, X11Operation::ModifierMapping));
}
