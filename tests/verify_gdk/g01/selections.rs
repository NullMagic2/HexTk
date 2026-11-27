//! Module: hex_toolkit.tests.verify_gdk.g01.selections
//! Purpose: Prove the display selection functions (owner get/set, send notify, owner-change
//! notification, clipboard persistence and store) and the X error traps between two clients of
//! one fake server.
//! Created: 2026-11-21
//! Architecture: Two FakeSessions open the same Xvfb, each with its own manager and toplevel
//! window, so one client's requests are observed as server events by the other. Event waits
//! drain the display queue with a bounded loop.

use crate::fakes::{FakeSession, FakeX, FakeXOptions};
use hex_toolkit::gdk_desktop::{GDK_CURRENT_TIME, GdkErrorTrapError};
use hex_toolkit::gdk_event::{GdkEventPayload, GdkEventType};
use hex_toolkit::gdk_values::GdkAtomTable;
use hex_toolkit::x11::{X11Event, X11EventKind, X11SelectionNotifyEvent};
use std::time::{Duration, Instant};

const EVENT_WAIT: Duration = Duration::from_secs(3);
/// The X protocol BadWindow error code.
const BAD_WINDOW: u8 = 3;
const SELECTION: &str = "GDK_G01_SELECTION";

/// Reads server events until one matches; None after the wait bound.
fn next_event(session: &FakeSession, wanted: impl Fn(&X11Event) -> bool) -> Option<X11Event> {
    let deadline = Instant::now() + EVENT_WAIT;
    while Instant::now() < deadline {
        match session.run(session.display.get_event()).unwrap() {
            Some(event) if wanted(&event) => return Some(event),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

#[test]
fn selection_ownership_is_seen_by_every_client_and_released_by_none() {
    let fake = FakeX::plain();
    let owner = FakeSession::open(&fake);
    let viewer = FakeSession::open(&fake);
    let window = owner.toplevel(0, 0, 10, 10);
    let atom = owner.atom(SELECTION);
    let seen = viewer.atom(SELECTION);
    assert_eq!(
        atom.id(),
        seen.id(),
        "both clients name the same server atom"
    );
    assert!(
        viewer
            .run(viewer.display.selection_owner_get(seen))
            .unwrap()
            .window
            .is_none()
    );

    let set = owner
        .run(owner.display.selection_owner_set(
            atom,
            Some(window.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    assert_eq!(
        set.window.map(|peer| peer.id()),
        Some(window.native_window().id())
    );
    let observed = viewer
        .run(viewer.display.selection_owner_get(seen))
        .unwrap();
    assert_eq!(
        observed.window.map(|peer| peer.id()),
        Some(window.native_window().id())
    );
    let through_manager = viewer
        .run(viewer.manager.selection_owner_get(seen))
        .unwrap();
    assert_eq!(through_manager.window, observed.window);

    let stale = owner
        .run(owner.display.selection_owner_set(atom, None, 1))
        .unwrap();
    assert_eq!(
        stale.window.map(|peer| peer.id()),
        Some(window.native_window().id()),
        "a timestamp older than the ownership is ignored by the server"
    );
    let released = owner
        .run(
            owner
                .manager
                .selection_owner_set(atom, None, GDK_CURRENT_TIME),
        )
        .unwrap();
    assert!(released.window.is_none());
    assert!(
        viewer
            .run(viewer.display.selection_owner_get(seen))
            .unwrap()
            .window
            .is_none()
    );

    owner.display.close();
    assert!(owner.run(owner.display.selection_owner_get(atom)).is_err());
    assert!(owner.run(owner.manager.selection_owner_get(atom)).is_err());
}

#[test]
fn a_selection_notify_reaches_the_requestor_window() {
    let fake = FakeX::plain();
    let sender = FakeSession::open(&fake);
    let requestor = FakeSession::open(&fake);
    let window = requestor.toplevel(0, 0, 10, 10);
    let selection = requestor.atom(SELECTION);
    // The sender learns the requestor's window as a peer through the selection owner.
    requestor
        .run(requestor.display.selection_owner_set(
            selection,
            Some(window.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    let peer = sender
        .run(sender.display.selection_owner_get(sender.atom(SELECTION)))
        .unwrap()
        .window
        .expect("the requestor owns the selection");
    let target = sender.atom("UTF8_STRING");
    let notification = X11SelectionNotifyEvent {
        time_ms: GDK_CURRENT_TIME,
        requestor_window: peer.id(),
        selection: selection.id(),
        target: target.id(),
        property: None,
    };
    sender
        .run(sender.manager.selection_send_notify(peer, notification))
        .unwrap();
    sender.run(sender.display.sync()).unwrap();
    let event = next_event(&requestor, |event| {
        matches!(event.kind, X11EventKind::SelectionNotified(_))
    })
    .expect("the SelectionNotify arrives");
    assert!(
        event.synthetic,
        "SendEvent marks the notification synthetic"
    );
    let X11EventKind::SelectionNotified(received) = event.kind else {
        unreachable!();
    };
    assert_eq!(received, notification, "a refusal carries no property");
    sender.display.close();
    assert!(
        sender
            .run(sender.display.selection_send_notify(peer, notification))
            .is_err()
    );
}

#[test]
fn owner_change_notification_needs_xfixes_and_translates_to_owner_change_events() {
    let fake = FakeX::plain();
    let listener = FakeSession::open(&fake);
    let other = FakeSession::open(&fake);
    assert!(
        listener
            .run(listener.display.supports_selection_notification())
            .unwrap()
    );
    let window = listener.toplevel(0, 0, 10, 10);
    let selection = listener.atom(SELECTION);
    listener
        .run(
            listener
                .display
                .request_selection_notification(window.native_window(), selection),
        )
        .unwrap();
    let owner_window = other.toplevel(0, 0, 10, 10);
    other
        .run(other.display.selection_owner_set(
            other.atom(SELECTION),
            Some(owner_window.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    other.run(other.display.sync()).unwrap();
    let event = next_event(&listener, |event| {
        matches!(event.kind, X11EventKind::SelectionOwnerChanged(_))
    })
    .expect("XFixes reports the new owner");
    let X11EventKind::SelectionOwnerChanged(change) = &event.kind else {
        unreachable!();
    };
    assert_eq!(
        change.owner.map(|peer| peer.id()),
        Some(owner_window.native_window().id())
    );
    assert_eq!(change.selection.id(), selection.id());
    let translated = listener
        .run(listener.display.selection_owner_change_event(&event))
        .unwrap()
        .expect("the listener window is registered");
    assert_eq!(translated.get_event_type(), GdkEventType::OwnerChange);
    let GdkEventPayload::OwnerChange {
        owner,
        selection: named,
        ..
    } = translated.payload()
    else {
        panic!("an owner-change payload");
    };
    assert_eq!(
        owner.as_ref().map(|owner| owner.native_id()),
        Some(u64::from(owner_window.native_window().id()))
    );
    assert_eq!(
        named.as_ref().map(|atom| atom.name()),
        Some(SELECTION.to_owned())
    );
    listener.display.close();
    assert!(
        listener
            .run(
                listener
                    .display
                    .request_selection_notification(window.native_window(), selection)
            )
            .is_err()
    );
}

#[test]
fn selection_notification_is_refused_without_xfixes() {
    let fake = FakeX::start(FakeXOptions::screen(320, 240, 24).without_extension("XFIXES"));
    let session = FakeSession::open(&fake);
    assert!(
        !session
            .run(session.display.supports_selection_notification())
            .unwrap()
    );
    let window = session.toplevel(0, 0, 10, 10);
    let selection = session.atom(SELECTION);
    assert!(
        session
            .run(
                session
                    .display
                    .request_selection_notification(window.native_window(), selection)
            )
            .is_err(),
        "GDK cannot watch owners without XFixes"
    );
}

#[test]
fn a_clipboard_manager_owner_enables_persistence_and_receives_save_targets() {
    let fake = FakeX::plain();
    let app = FakeSession::open(&fake);
    let manager_client = FakeSession::open(&fake);
    let app_window = app.toplevel(0, 0, 10, 10);
    let mut atoms = GdkAtomTable::new();
    let targets = [atoms.intern("UTF8_STRING", false).unwrap()];
    assert!(
        !app.run(app.display.supports_clipboard_persistence())
            .unwrap()
    );
    assert!(
        !app.run(
            app.display
                .store_clipboard(&app_window, GDK_CURRENT_TIME, &targets)
        )
        .unwrap(),
        "without a clipboard manager nothing is stored"
    );

    let manager_window = manager_client.toplevel(0, 0, 10, 10);
    manager_client
        .run(manager_client.display.selection_owner_set(
            manager_client.atom("CLIPBOARD_MANAGER"),
            Some(manager_window.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    assert!(
        app.run(app.display.supports_clipboard_persistence())
            .unwrap()
    );
    assert!(
        app.run(
            app.display
                .store_clipboard(&app_window, GDK_CURRENT_TIME, &targets)
        )
        .unwrap()
    );
    app.run(app.display.sync()).unwrap();
    let event = next_event(&manager_client, |event| {
        matches!(event.kind, X11EventKind::SelectionRequested(_))
    })
    .expect("the manager is asked to SAVE_TARGETS");
    let X11EventKind::SelectionRequested(request) = event.kind else {
        unreachable!();
    };
    assert_eq!(request.target, manager_client.atom("SAVE_TARGETS").id());
    assert_eq!(request.requestor_window, app_window.native_window().id());
    assert_eq!(
        request.property,
        Some(manager_client.atom("GDK_SELECTION").id())
    );

    let other_display = FakeSession::open(&fake);
    let foreign = other_display.toplevel(0, 0, 10, 10);
    assert!(
        app.run(
            app.display
                .store_clipboard(&foreign, GDK_CURRENT_TIME, &targets)
        )
        .is_err(),
        "a window of another display is refused"
    );
    app.run(app_window.destroy()).unwrap();
    assert!(
        app.run(
            app.display
                .store_clipboard(&app_window, GDK_CURRENT_TIME, &targets)
        )
        .is_err()
    );
}

#[test]
fn error_traps_report_the_last_error_and_refuse_unpaired_pops() {
    let fake = FakeX::plain();
    let owner = FakeSession::open(&fake);
    let session = FakeSession::open(&fake);
    let manager = &session.manager;
    assert_eq!(
        session.run(manager.error_trap_pop()),
        Err(GdkErrorTrapError::Unpaired),
        "a pop without a push is refused"
    );
    assert_eq!(
        session.run(manager.error_trap_pop_ignored()),
        Err(GdkErrorTrapError::Unpaired)
    );

    // A window the other client destroys leaves this client a stale peer id.
    let window = owner.toplevel(0, 0, 10, 10);
    owner
        .run(owner.display.selection_owner_set(
            owner.atom(SELECTION),
            Some(window.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    let selection = session.atom(SELECTION);
    let stale = session
        .run(session.display.selection_owner_get(selection))
        .unwrap()
        .window
        .unwrap();
    owner.run(window.destroy()).unwrap();
    owner.run(owner.display.sync()).unwrap();

    manager.error_trap_push();
    assert_eq!(
        session.run(manager.error_trap_pop()),
        Ok(0),
        "no request failed"
    );
    manager.error_trap_push();
    manager.error_trap_push();
    session
        .run(session.display.property_delete(stale, selection))
        .unwrap();
    assert_eq!(
        session.run(manager.error_trap_pop()),
        Ok(BAD_WINDOW),
        "the inner trap sees BadWindow"
    );
    assert_eq!(
        session.run(manager.error_trap_pop()),
        Ok(0),
        "the outer trap saw no error"
    );
    manager.error_trap_push();
    session
        .run(session.display.property_delete(stale, selection))
        .unwrap();
    assert_eq!(session.run(manager.error_trap_pop_ignored()), Ok(()));
    manager.error_trap_push();
    drop(session.run(session.display.sync()));
    assert_eq!(
        session.run(manager.error_trap_pop()),
        Ok(0),
        "the ignored error is gone"
    );
}
