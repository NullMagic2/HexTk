//! Module: hex_toolkit.tests.verify_gdk.g03.selections
//! Purpose: Prove the gdk_property_* and gdk_selection_* functions between two clients of one
//! fake server: property get/change/delete with offsets, lengths, modes, types and deletion,
//! selection ownership hand-over, and a full conversion (convert, request, property, notify,
//! selection_property_get) including refusals and closed displays.
//! Created: 2026-11-21
//! Architecture: Two FakeSessions share an Xvfb; each reads its raw server events (g03
//! support next_raw) so one client's requests are seen as the other's events. Behaviour follows
//! gdkproperty-x11.c and gdkselection-x11.c of GTK 3.24.52 (GDK_SELECTION reply property, the
//! property length in bytes and offset in 32-bit units).

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g03_support::next_raw;
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_desktop::GDK_CURRENT_TIME;
use hex_toolkit::x11::{
    X11Atom, X11DesktopOperation, X11DesktopResult, X11Event, X11EventKind,
    X11NativeDesktopOperation, X11PeerWindow, X11PropertyData, X11PropertyMode, X11PropertyState,
    X11SelectionNotifyEvent,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult};

const PROPERTY: &str = "GDK_G03_PROPERTY";
const SELECTION: &str = "GDK_G03_SELECTION";
const TARGET: &str = "UTF8_STRING";
const REPLY: &[u8] = b"converted text";
const WORDS: [u32; 4] = [1, 2, 3, 4];

/// This session's peer handle for a window number of any client.
fn peer(session: &FakeSession, id: u32) -> X11PeerWindow {
    let pending = session
        .display
        .worker()
        .submit(X11Operation::Desktop(X11DesktopOperation::PeerWindow {
            id,
        }))
        .expect("peer lookup submits");
    match session.run(pending) {
        Ok(X11OperationResult::Desktop(X11DesktopResult::PeerWindow(peer))) => peer,
        other => panic!("peer window {id}: {other:?}"),
    }
}

fn words(reply_data: &[u8]) -> Vec<u32> {
    reply_data
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect()
}

fn change(
    session: &FakeSession,
    window: &GdkWindow,
    property: X11Atom,
    property_type: X11Atom,
    mode: X11PropertyMode,
    data: X11PropertyData,
) {
    session
        .run(session.display.property_change(
            window.native_window(),
            property,
            property_type,
            mode,
            data,
        ))
        .unwrap();
    session.run(session.display.sync()).unwrap();
}

fn property_notify(atom: X11Atom, state: X11PropertyState) -> impl Fn(&X11Event) -> bool {
    move |event| {
        matches!(event.kind, X11EventKind::PropertyChanged { atom: seen, state: got, .. }
            if seen == atom.id() && got == state)
    }
}

#[test]
fn property_change_get_and_delete_follow_gdk_property_rules() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, 10, 10);
    let watch = hex_toolkit::gdk_event::GdkEventMask::PROPERTY_CHANGE;
    session.run(window.set_events(watch)).unwrap();
    let (property, cardinal, string) = (
        session.atom(PROPERTY),
        session.atom("CARDINAL"),
        session.atom("STRING"),
    );
    let me = peer(&session, window.native_window().id());
    // A missing property: no type, no data.
    let missing = session
        .run(
            session
                .display
                .property_get(me, property, None, 0, 64, false),
        )
        .unwrap();
    assert!(missing.property_type.is_none() && missing.data.is_none());

    let data = X11PropertyData::from_words(WORDS.to_vec()).unwrap();
    change(
        &session,
        &window,
        property,
        cardinal,
        X11PropertyMode::Replace,
        data,
    );
    assert!(
        next_raw(
            &session,
            property_notify(property, X11PropertyState::NewValue)
        )
        .is_some()
    );
    let all = session
        .run(
            session
                .display
                .property_get(me, property, Some(cardinal), 0, 16, false),
        )
        .unwrap();
    assert_eq!(all.property_type, Some(cardinal));
    assert_eq!(all.format, 32);
    assert_eq!(words(all.data.unwrap().encoded()), WORDS);
    assert_eq!(all.bytes_after, 0);
    // The offset counts 32-bit units, the length bytes (rounded up to whole units).
    let part = session
        .run(
            session
                .display
                .property_get(me, property, None, 1, 5, false),
        )
        .unwrap();
    assert_eq!(words(part.data.unwrap().encoded()), [2, 3]);
    assert_eq!(part.bytes_after, 4);
    let empty = session
        .run(
            session
                .display
                .property_get(me, property, None, 4, 8, false),
        )
        .unwrap();
    assert_eq!(empty.property_type, Some(cardinal));
    assert_eq!(empty.data.map(|data| data.units()), Some(0));
    assert!(
        session
            .run(
                session
                    .display
                    .property_get(me, property, None, 5, 4, false)
            )
            .is_err(),
        "an offset past the end is a BadValue"
    );
    // A different requested type reports the actual type and returns no data.
    let mismatch = session
        .run(
            session
                .display
                .property_get(me, property, Some(string), 0, 16, false),
        )
        .unwrap();
    assert_eq!(mismatch.property_type, Some(cardinal));
    assert!(mismatch.data.is_none());
    // Append and prepend extend the value in place.
    let tail = X11PropertyData::from_words(vec![5]).unwrap();
    change(
        &session,
        &window,
        property,
        cardinal,
        X11PropertyMode::Append,
        tail,
    );
    let head = X11PropertyData::from_words(vec![0]).unwrap();
    change(
        &session,
        &window,
        property,
        cardinal,
        X11PropertyMode::Prepend,
        head,
    );
    let grown = session
        .run(
            session
                .display
                .property_get(me, property, None, 0, 64, false),
        )
        .unwrap();
    assert_eq!(words(grown.data.unwrap().encoded()), [0, 1, 2, 3, 4, 5]);
    // A partial read with delete keeps the property; a complete one removes it.
    let partial = session
        .run(session.display.property_get(me, property, None, 0, 4, true))
        .unwrap();
    assert!(!partial.deleted);
    let whole = session
        .run(
            session
                .display
                .property_get(me, property, None, 0, 64, true),
        )
        .unwrap();
    assert!(whole.deleted);
    assert!(
        next_raw(
            &session,
            property_notify(property, X11PropertyState::Deleted)
        )
        .is_some()
    );
    let gone = session
        .run(
            session
                .display
                .property_get(me, property, None, 0, 64, false),
        )
        .unwrap();
    assert!(gone.property_type.is_none());
    // property_delete removes a byte property and tells the window.
    let text = X11PropertyData::from_bytes(b"abc".to_vec()).unwrap();
    change(
        &session,
        &window,
        property,
        string,
        X11PropertyMode::Replace,
        text,
    );
    let bytes = session
        .run(
            session
                .display
                .property_get(me, property, None, 0, 3, false),
        )
        .unwrap();
    assert_eq!(
        (bytes.format, bytes.data.unwrap().encoded().to_vec()),
        (8, b"abc".to_vec())
    );
    session
        .run(session.display.property_delete(me, property))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(
        next_raw(
            &session,
            property_notify(property, X11PropertyState::Deleted)
        )
        .is_some()
    );
    assert!(
        session
            .run(
                session
                    .display
                    .property_get(me, property, None, 0, 3, false)
            )
            .unwrap()
            .property_type
            .is_none()
    );
    // Deleting a missing property is harmless.
    session
        .run(session.display.property_delete(me, property))
        .unwrap();
    assert!(session.run(session.display.sync()).is_ok());
}

#[test]
fn properties_of_another_client_and_of_gone_windows() {
    let fake = FakeX::plain();
    let owner = FakeSession::open(&fake);
    let reader = FakeSession::open(&fake);
    let window = owner.toplevel(0, 0, 10, 10);
    let property = owner.atom(PROPERTY);
    let string = owner.atom("STRING");
    let data = X11PropertyData::from_bytes(b"shared".to_vec()).unwrap();
    change(
        &owner,
        &window,
        property,
        string,
        X11PropertyMode::Replace,
        data,
    );
    let foreign = peer(&reader, window.native_window().id());
    let seen = reader
        .run(
            reader
                .display
                .property_get(foreign, reader.atom(PROPERTY), None, 0, 64, false),
        )
        .unwrap();
    assert_eq!(seen.property_type.map(X11Atom::id), Some(string.id()));
    assert_eq!(seen.data.unwrap().encoded(), b"shared");
    // The other client may delete it; the owner sees it gone.
    reader
        .run(
            reader
                .display
                .property_delete(foreign, reader.atom(PROPERTY)),
        )
        .unwrap();
    reader.run(reader.display.sync()).unwrap();
    let after = owner
        .run(owner.display.property_get(
            peer(&owner, window.native_window().id()),
            property,
            None,
            0,
            64,
            false,
        ))
        .unwrap();
    assert!(after.property_type.is_none());
    // Once the window is destroyed every property request on it fails.
    let me = peer(&owner, window.native_window().id());
    owner.run(window.destroy()).unwrap();
    owner.run(owner.display.sync()).unwrap();
    assert!(
        reader
            .run(
                reader
                    .display
                    .property_get(foreign, reader.atom(PROPERTY), None, 0, 8, false)
            )
            .is_err()
    );
    assert!(
        owner
            .run(owner.display.property_change(
                window.native_window(),
                property,
                string,
                X11PropertyMode::Replace,
                X11PropertyData::from_bytes(b"x".to_vec()).unwrap()
            ))
            .is_err()
    );
    assert!(
        owner
            .run(owner.display.property_get(me, property, None, 0, 8, false))
            .is_err()
    );
    // A closed display refuses all three.
    let fresh = owner.toplevel(0, 0, 10, 10);
    let fresh_peer = peer(&owner, fresh.native_window().id());
    owner.display.close();
    assert!(
        owner
            .run(
                owner
                    .display
                    .property_get(fresh_peer, property, None, 0, 8, false)
            )
            .is_err()
    );
    assert!(
        owner
            .run(owner.display.property_delete(fresh_peer, property))
            .is_err()
    );
    assert!(
        owner
            .run(owner.display.property_change(
                fresh.native_window(),
                property,
                string,
                X11PropertyMode::Replace,
                X11PropertyData::from_bytes(Vec::new()).unwrap()
            ))
            .is_err()
    );
}

#[test]
fn selection_ownership_moves_between_clients_and_ends_with_the_owner() {
    let fake = FakeX::plain();
    let first = FakeSession::open(&fake);
    let second = FakeSession::open(&fake);
    let (one, two) = (first.toplevel(0, 0, 10, 10), second.toplevel(0, 0, 10, 10));
    let (selection, seen) = (first.atom(SELECTION), second.atom(SELECTION));
    assert!(
        first
            .run(first.manager.selection_owner_get(selection))
            .unwrap()
            .window
            .is_none()
    );
    let owned = first
        .run(first.manager.selection_owner_set(
            selection,
            Some(one.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    assert_eq!(
        owned.window.map(X11PeerWindow::id),
        Some(one.native_window().id())
    );
    // The second client takes it over; the first is told with SelectionClear.
    let taken = second
        .run(
            second
                .manager
                .selection_owner_set(seen, Some(two.native_window()), GDK_CURRENT_TIME),
        )
        .unwrap();
    assert_eq!(
        taken.window.map(X11PeerWindow::id),
        Some(two.native_window().id())
    );
    let cleared = next_raw(&first, |event| {
        matches!(event.kind, X11EventKind::SelectionCleared { selection: atom, owner_window, .. }
            if atom == selection.id() && owner_window == one.native_window().id())
    });
    assert!(cleared.is_some(), "the old owner receives SelectionClear");
    assert_eq!(
        first
            .run(first.manager.selection_owner_get(selection))
            .unwrap()
            .window
            .map(X11PeerWindow::id),
        Some(two.native_window().id())
    );
    // A stale timestamp cannot take it back.
    let stale = first
        .run(
            first
                .manager
                .selection_owner_set(selection, Some(one.native_window()), 1),
        )
        .unwrap();
    assert_eq!(
        stale.window.map(X11PeerWindow::id),
        Some(two.native_window().id())
    );
    // Destroying the owner window ends the ownership.
    second.run(two.destroy()).unwrap();
    second.run(second.display.sync()).unwrap();
    assert!(
        first
            .run(first.manager.selection_owner_get(selection))
            .unwrap()
            .window
            .is_none()
    );
    // Closing the owner's display ends it too; a closed display cannot query or set.
    first
        .run(first.manager.selection_owner_set(
            selection,
            Some(one.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    first.display.close();
    assert!(second.run(second.manager.selection_owner_get(seen)).is_ok());
    drop(first);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while second
        .run(second.manager.selection_owner_get(seen))
        .unwrap()
        .window
        .is_some()
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        second
            .run(second.manager.selection_owner_get(seen))
            .unwrap()
            .window
            .is_none()
    );
    second.display.close();
    assert!(
        second
            .run(second.manager.selection_owner_get(seen))
            .is_err()
    );
    assert!(
        second
            .run(
                second
                    .manager
                    .selection_owner_set(seen, None, GDK_CURRENT_TIME)
            )
            .is_err()
    );
}

#[test]
fn a_selection_conversion_round_trips_through_gdk_selection() {
    let fake = FakeX::plain();
    let owner = FakeSession::open(&fake);
    let requestor = FakeSession::open(&fake);
    let source = owner.toplevel(0, 0, 10, 10);
    let target_window = requestor.toplevel(0, 0, 10, 10);
    let selection = owner.atom(SELECTION);
    owner
        .run(owner.display.selection_owner_set(
            selection,
            Some(source.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    let (wanted, target) = (requestor.atom(SELECTION), requestor.atom(TARGET));
    // Before any reply the GDK_SELECTION property is absent.
    let nothing = requestor
        .run(
            requestor
                .display
                .selection_property_get(target_window.native_window()),
        )
        .unwrap();
    assert!(nothing.property_type.is_none());
    requestor
        .run(requestor.display.selection_convert(
            target_window.native_window(),
            wanted,
            target,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    requestor.run(requestor.display.sync()).unwrap();
    let request = next_raw(&owner, |event| {
        matches!(event.kind, X11EventKind::SelectionRequested(_))
    })
    .expect("the owner receives the request");
    let X11EventKind::SelectionRequested(request) = request.kind else {
        unreachable!()
    };
    assert_eq!(request.selection, selection.id());
    assert_eq!(request.requestor_window, target_window.native_window().id());
    assert_eq!(request.owner_window, source.native_window().id());
    let reply_property = request.property.expect("GDK names its reply property");
    let reply_name = owner.atom("GDK_SELECTION");
    assert_eq!(
        reply_property,
        reply_name.id(),
        "the reply goes to GDK_SELECTION"
    );
    // The owner stores the data on the requestor and notifies it.
    let requestor_peer = peer(&owner, request.requestor_window);
    let utf8 = owner.atom(TARGET);
    owner
        .run(
            owner
                .display
                .native_operation(X11NativeDesktopOperation::PeerPropertyChange {
                    window: requestor_peer,
                    property: reply_name,
                    property_type: utf8,
                    data: X11PropertyData::from_bytes(REPLY.to_vec()).unwrap(),
                }),
        )
        .unwrap();
    let notification = X11SelectionNotifyEvent {
        time_ms: request.time_ms,
        requestor_window: request.requestor_window,
        selection: request.selection,
        target: request.target,
        property: Some(reply_property),
    };
    owner
        .run(
            owner
                .manager
                .selection_send_notify(requestor_peer, notification),
        )
        .unwrap();
    owner.run(owner.display.sync()).unwrap();
    let notified = next_raw(&requestor, |event| {
        matches!(event.kind, X11EventKind::SelectionNotified(_))
    })
    .expect("the requestor is notified");
    assert!(notified.synthetic, "SelectionNotify is sent by the owner");
    let X11EventKind::SelectionNotified(notice) = notified.kind else {
        unreachable!()
    };
    assert_eq!(notice.property, Some(reply_property));
    assert_eq!(notice.target, target.id());
    let reply = requestor
        .run(
            requestor
                .display
                .selection_property_get(target_window.native_window()),
        )
        .unwrap();
    assert_eq!(reply.property_type.map(X11Atom::id), Some(target.id()));
    assert_eq!(reply.format, 8);
    assert_eq!(reply.data.unwrap().encoded(), REPLY);
    // Reading leaves it in place, as GDK's X11 reader does not delete.
    let again = requestor
        .run(
            requestor
                .display
                .selection_property_get(target_window.native_window()),
        )
        .unwrap();
    assert_eq!(again.data.unwrap().encoded(), REPLY);

    // A refused conversion is a notify without a property.
    owner
        .run(owner.display.selection_send_notify(
            requestor_peer,
            X11SelectionNotifyEvent {
                property: None,
                ..notification
            },
        ))
        .unwrap();
    owner.run(owner.display.sync()).unwrap();
    let refused = next_raw(&requestor, |event| {
        matches!(event.kind, X11EventKind::SelectionNotified(_))
    })
    .expect("the refusal arrives");
    assert!(
        matches!(refused.kind, X11EventKind::SelectionNotified(notice) if notice.property.is_none())
    );
    // Without an owner the server itself refuses the conversion.
    owner
        .run(
            owner
                .display
                .selection_owner_set(selection, None, GDK_CURRENT_TIME),
        )
        .unwrap();
    owner.run(owner.display.sync()).unwrap();
    requestor
        .run(requestor.display.selection_convert(
            target_window.native_window(),
            wanted,
            target,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    let unowned = next_raw(&requestor, |event| {
        matches!(event.kind, X11EventKind::SelectionNotified(_))
    })
    .expect("the server answers an unowned selection");
    assert!(!unowned.synthetic);
    assert!(
        matches!(unowned.kind, X11EventKind::SelectionNotified(notice) if notice.property.is_none())
    );
    // A notify to a destroyed requestor fails; a closed display converts nothing.
    requestor.run(target_window.destroy()).unwrap();
    requestor.run(requestor.display.sync()).unwrap();
    owner
        .run(
            owner
                .display
                .selection_send_notify(requestor_peer, notification),
        )
        .ok();
    assert!(
        owner.run(owner.display.sync()).is_ok(),
        "the owner's connection survives"
    );
    let other = requestor.toplevel(0, 0, 5, 5);
    requestor.display.close();
    assert!(
        requestor
            .run(requestor.display.selection_convert(
                other.native_window(),
                wanted,
                target,
                GDK_CURRENT_TIME
            ))
            .is_err()
    );
    assert!(
        requestor
            .run(
                requestor
                    .display
                    .selection_property_get(other.native_window())
            )
            .is_err()
    );
    owner.display.close();
    assert!(
        owner
            .run(
                owner
                    .manager
                    .selection_send_notify(requestor_peer, notification)
            )
            .is_err()
    );
}
