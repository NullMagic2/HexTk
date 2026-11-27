//! Module: hex_toolkit.tests.verify_v05_dnd.clipboard
//! Purpose: Verify clipboard ownership and transfers between independent X connections.
//! Created: 2026-11-13
//! Architecture: The owner peer runs on its own thread with its own clipboard runtime and
//! main context; the reader peer on the test thread converts CLIPBOARD through the X server.

use crate::fixture::{Peer, WAIT, stop_flag, wait_selection_unowned};
use hex_toolkit::clipboard::ClipboardRuntime;
use hex_toolkit::selection_data::{SELECTION_STRING, SELECTION_UTF8, SelectionTarget};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

/// Text the owner peer places on CLIPBOARD; non-ASCII checks the UTF8_STRING path.
const OWNER_TEXT: &str = "hello, v05 \u{00e9}t\u{00e9}";

/// Targets GTK 3.24 advertises after gtk_clipboard_set_text: the text targets, the
/// metadata targets every owner serves and SAVE_TARGETS from gtk_clipboard_set_can_store.
const GTK_SET_TEXT_TARGETS: [&str; 9] = [
    "TARGETS",
    "TIMESTAMP",
    "SAVE_TARGETS",
    SELECTION_UTF8,
    "COMPOUND_TEXT",
    "TEXT",
    SELECTION_STRING,
    "text/plain;charset=utf-8",
    "text/plain",
];

/// GDK_CURRENT_TIME: the backend asks the server for a timestamp.
fn runtime(peer: &Peer) -> ClipboardRuntime {
    ClipboardRuntime::native(
        peer.context.clone(),
        Rc::new(|| hex_toolkit::gdk_desktop::GDK_CURRENT_TIME),
    )
}

/// What the owner thread observed: whether set_text claimed the selection and whether
/// get_owner reports no owner object afterwards (set_text installs none, as in GTK).
struct OwnerReport {
    claimed: bool,
    no_owner_object: bool,
}

#[test]
fn text_crosses_connections() {
    let stop = stop_flag();
    let (ready_tx, ready_rx) = mpsc::channel();
    let owner_stop = stop.clone();
    let owner = std::thread::spawn(move || {
        let peer = Peer::open();
        let clipboards = runtime(&peer);
        let clipboard = clipboards.get_default(&peer.display.identity()).unwrap();
        let claimed = peer.wait(clipboard.set_text(OWNER_TEXT)).unwrap();
        ready_tx.send(claimed).unwrap();
        peer.serve_until(&owner_stop, WAIT * 3);
        OwnerReport {
            claimed,
            no_owner_object: clipboard.get_owner().is_none(),
        }
    });
    assert!(
        ready_rx.recv_timeout(WAIT).unwrap(),
        "set_text claims CLIPBOARD"
    );

    let reader = Peer::open();
    let clipboards = runtime(&reader);
    let clipboard = clipboards.get_default(&reader.display.identity()).unwrap();
    assert_eq!(clipboard.get_selection().name(), "CLIPBOARD");
    assert!(clipboard.get_display() == reader.display.identity());
    let text = clipboard.wait_for_text();
    let targets = clipboard.wait_for_targets();
    let available = clipboard.wait_is_text_available();
    let string = clipboard.wait_for_contents(SelectionTarget::new(SELECTION_STRING).unwrap());
    stop.store(true, Ordering::Release);
    let report = owner.join().expect("owner thread");

    assert!(report.claimed);
    assert!(report.no_owner_object, "set_text installs no owner object");
    assert_eq!(text.unwrap().as_deref(), Some(OWNER_TEXT));
    let targets = targets.unwrap();
    let names: Vec<&str> = targets.iter().map(SelectionTarget::name).collect();
    for expected in GTK_SET_TEXT_TARGETS {
        assert!(
            names.contains(&expected),
            "{expected} advertised in {names:?}"
        );
    }
    assert!(available.unwrap());
    let string = string.unwrap();
    assert_eq!(
        string.data_type().map(SelectionTarget::name),
        Some(SELECTION_STRING)
    );
    assert_eq!(string.text().unwrap(), OWNER_TEXT);

    // Dropping the owner's runtime ends its selection worker and connection, so the server
    // drops the ownership and later reads find nothing, as after a GTK application exits.
    assert!(
        wait_selection_unowned("CLIPBOARD"),
        "owner drop releases CLIPBOARD"
    );
    assert_eq!(clipboard.wait_for_text().unwrap(), None);
    assert!(!clipboard.wait_is_text_available().unwrap());
}
