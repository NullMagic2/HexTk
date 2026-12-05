//! Module: hex_toolkit.tests.verify_hex.a4.window_offers
//! Purpose: Prove that classified WM close and take-focus offers stay inert caller-visible
//! events through every window binding state: before creation, while ready, after local close
//! and after a genuine destruction, without native focus changes or local destruction.
//! Created: 2026-11-29
//! Architecture: A local Window drives a binding over a real worker on the runner's Xvfb; the
//! test ingests offers built the way the connection classifies them and an observer connection
//! checks native focus and the window tree.

use crate::hex_h03_support::{counting_waker, poll_once};
use crate::hex_h03b_support::{NATIVE_WAIT, connect};
use hex_toolkit::window::Window;
use hex_toolkit::x11::{
    X11Connection, X11Event, X11EventKind, X11EventMask, X11FocusTime, X11Window, X11WindowClass,
    X11WindowGeometry,
};
use hex_toolkit::x11_window::{
    X11WindowBinding, X11WindowBindingError, X11WindowBindingState, X11WindowConfig,
    X11WindowDriver, X11WindowEventEffect,
};
use hex_toolkit::x11_worker::X11Worker;
use std::time::{Duration, Instant};

const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 3,
    y: 5,
    width: 60,
    height: 40,
};
const DRIVE_STEP: Duration = Duration::from_millis(2);
const OFFER_TIME: u32 = 9_001;

fn drive_until(
    driver: &mut X11WindowDriver,
    binding: &X11WindowBinding,
    state: X11WindowBindingState,
) -> bool {
    let (_, waker) = counting_waker();
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline {
        let _ = poll_once(driver, &waker);
        if binding.state() == state {
            return true;
        }
        std::thread::sleep(DRIVE_STEP);
    }
    false
}

fn offer(close: bool, window: X11Window, time_ms: u32, synthetic: bool) -> X11Event {
    let kind = if close {
        X11EventKind::CloseRequested { window, time_ms }
    } else {
        X11EventKind::TakeFocusRequested { window, time_ms }
    };
    X11Event {
        sequence: Some(3),
        synthetic,
        kind,
    }
}

fn exists(observer: &mut X11Connection, id: u32) -> bool {
    let root = observer.peer_window(observer.screen().root).unwrap();
    observer
        .query_window_tree(root)
        .unwrap()
        .children
        .iter()
        .any(|child| child.id() == id)
}

#[test]
fn close_and_take_focus_offers_stay_inert_through_every_binding_state() {
    let window = Window::new();
    let worker = X11Worker::from_connection(connect()).unwrap();
    let config = X11WindowConfig {
        geometry: GEOMETRY,
        events: X11EventMask::DEFAULT,
        class: X11WindowClass::new("hex-a4-offers", "HexA4Offers").unwrap(),
        map: true,
        close_time: X11FocusTime::current_time(),
    };
    let binding = X11WindowBinding::new(&window, worker, config).unwrap();
    let stranger = connect()
        .create_window(GEOMETRY, X11EventMask::DEFAULT)
        .unwrap()
        .0;
    for close in [true, false] {
        assert!(
            matches!(
                binding.ingest_event(stranger, &offer(close, stranger, OFFER_TIME, false)),
                Err(X11WindowBindingError::ForeignWindow)
            ),
            "an idle binding owns no native window yet"
        );
    }
    binding.start().unwrap();
    let mut driver = binding.drive().unwrap();
    assert!(drive_until(
        &mut driver,
        &binding,
        X11WindowBindingState::Ready
    ));
    let native = binding.native_window().unwrap();
    let mut observer = connect();
    let focus = observer.get_input_focus().unwrap();
    let expected = [
        (true, OFFER_TIME, X11WindowEventEffect::CloseOffered),
        (false, OFFER_TIME, X11WindowEventEffect::TakeFocusOffered),
        (false, 0, X11WindowEventEffect::TakeFocusOffered),
    ];
    for synthetic in [false, true] {
        for (close, time, effect) in expected {
            assert_eq!(
                binding
                    .ingest_event(native, &offer(close, native, time, synthetic))
                    .unwrap(),
                effect
            );
        }
    }
    let (_, waker) = counting_waker();
    for _ in 0..4 {
        let _ = poll_once(&mut driver, &waker);
    }
    assert_eq!(binding.state(), X11WindowBindingState::Ready);
    assert!(!window.widget().is_destroyed(), "no local destruction");
    assert!(exists(&mut observer, native.id()), "no native destruction");
    assert_eq!(
        observer.get_input_focus().unwrap(),
        focus,
        "no native focus change"
    );
    assert_eq!(
        binding.observation().mapped,
        None,
        "offers are no observations"
    );

    binding.close();
    assert!(drive_until(
        &mut driver,
        &binding,
        X11WindowBindingState::Closed
    ));
    assert!(!exists(&mut observer, native.id()));
    assert_eq!(
        binding
            .ingest_event(native, &offer(true, native, OFFER_TIME, false))
            .unwrap(),
        X11WindowEventEffect::CloseOffered,
        "a late offer for the retired token stays an inert event"
    );
    assert_eq!(binding.state(), X11WindowBindingState::Closed);
    let destroyed = X11Event {
        sequence: Some(4),
        synthetic: false,
        kind: X11EventKind::Destroy {
            event_window: native.id(),
            window: native.id(),
        },
    };
    assert_eq!(
        binding.ingest_event(native, &destroyed).unwrap(),
        X11WindowEventEffect::Destroyed
    );
    for close in [true, false] {
        assert_eq!(
            binding
                .ingest_event(native, &offer(close, native, OFFER_TIME, false))
                .unwrap(),
            X11WindowEventEffect::Unchanged,
            "offers after a genuine destruction change nothing"
        );
    }
    assert_eq!(binding.state(), X11WindowBindingState::Closed);
    assert!(!window.widget().is_destroyed());
}
