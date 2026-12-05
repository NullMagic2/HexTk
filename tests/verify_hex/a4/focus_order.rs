//! Module: hex_toolkit.tests.verify_hex.a4.focus_order
//! Purpose: Prove that the shared GetInputFocus query keeps earlier traffic in order: errors of
//! requests sent before a barrier are returned with it, and events read while waiting for the
//! focus reply are deferred and delivered afterwards in server order.
//! Created: 2026-11-29
//! Architecture: A connection on the runner's Xvfb selects property events on its own window;
//! an observer writes properties there and destroys a peer window, so the server queues events
//! and an error ahead of the focus reply. Every wait is bounded.

use crate::hex_h03b_support::{NATIVE_WAIT, POLL_STEP, atom, connect, window};
use hex_toolkit::x11::{X11EventKind, X11EventMask, X11PropertyData, X11ServerMessage};
use std::time::Instant;

const BAD_WINDOW: u8 = 3;
const NAMES: [&str; 3] = ["HEX_A4_ORDER_ONE", "HEX_A4_ORDER_TWO", "HEX_A4_ORDER_THREE"];

#[test]
fn focus_queries_return_prior_errors_and_defer_events_in_server_order() {
    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::PROPERTY_CHANGED);
    let doomed = window(&mut observer, X11EventMask::DEFAULT);
    let doomed_peer = owner.peer_window(doomed.id()).unwrap();
    let atoms: Vec<_> = NAMES.iter().map(|name| atom(&mut owner, name)).collect();
    let kind = atom(&mut owner, "STRING");
    observer.destroy_window(doomed).unwrap();
    observer.synchronize().unwrap();
    let rejected = owner
        .change_peer_property(
            doomed_peer,
            atoms[0],
            kind,
            &X11PropertyData::from_bytes(b"gone".to_vec()).unwrap(),
        )
        .unwrap();
    let barrier = owner.synchronize().unwrap();
    let errors: Vec<_> = barrier
        .errors
        .iter()
        .filter(|error| error.is_for(rejected))
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "the earlier rejection comes back with the barrier"
    );
    assert_eq!(errors[0].code, BAD_WINDOW);
    assert!(barrier.request.sequence > rejected.sequence);
    assert!(
        owner.synchronize().unwrap().errors.is_empty(),
        "a returned error is not replayed by the next barrier"
    );

    let observed_target = observer.peer_window(target.id()).unwrap();
    for name in NAMES {
        let property = atom(&mut observer, name);
        let string = atom(&mut observer, "STRING");
        observer
            .change_peer_property(
                observed_target,
                property,
                string,
                &X11PropertyData::from_bytes(name.as_bytes().to_vec()).unwrap(),
            )
            .unwrap();
    }
    observer.synchronize().unwrap();
    let state = owner.get_input_focus().unwrap();
    assert_eq!(
        owner.get_input_focus().unwrap(),
        state,
        "a repeated query observes the same native state"
    );
    let mut seen = Vec::new();
    let deadline = Instant::now() + NATIVE_WAIT;
    while seen.len() < NAMES.len() && Instant::now() < deadline {
        if let Some(X11ServerMessage::Event(event)) = owner.poll_message(POLL_STEP).unwrap() {
            if let X11EventKind::PropertyChanged { window, atom, .. } = event.kind {
                assert_eq!(window, target.id());
                seen.push(atom);
            }
        }
    }
    let expected: Vec<u32> = atoms.iter().map(|atom| atom.id()).collect();
    assert_eq!(
        seen, expected,
        "events read while waiting for focus replies stay deferred in order"
    );
}
