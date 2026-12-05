//! Module: hex_toolkit.tests.verify_hex.fl.x11_epochs
//! Purpose: Prove retained WM_PROTOCOLS write epochs: they survive superseding writes, record
//! owned and peer writes and aliasing ChangeProperty errors, bound unqualified writes, block
//! property writes that would reuse their low sixteen sequence bits, and retire at a core query.
//! The protocol editor refuses lists over MAX_X11_WM_PROTOCOL_ATOMS before any write.
//! Created: 2026-12-02
//! Architecture: One connection on the runner's Xvfb writes protocol lists for its own windows
//! and a destroyed peer; a quiet mapped window absorbs no-op MapWindow requests to advance the
//! sequence by 65536 without server events. Every wait is bounded.

use crate::hex_h03_support::read_property;
use crate::hex_h03b_support::{atom, connect, window};
use hex_toolkit::x11::{
    MAX_X11_PROTOCOL_EPOCHS, MAX_X11_WM_PROTOCOL_ATOMS, X11Connection, X11Error, X11EventMask,
    X11PropertyData, X11ProtocolWriteKind, X11Window, X11WmInputModel,
};

const BAD_WINDOW: u8 = 3;
const CHANGE_PROPERTY: u8 = 18;
const WIRE_SEQUENCES: u64 = 1 << 16;

fn listed_protocols(connection: &mut X11Connection, target: X11Window) -> Vec<u32> {
    read_property(connection, target.id(), "WM_PROTOCOLS")
        .map(|property| property.words())
        .unwrap_or_default()
}

fn replace_protocols(connection: &mut X11Connection, target: X11Window, words: Vec<u32>) {
    let protocols = atom(connection, "WM_PROTOCOLS");
    let atom_type = atom(connection, "ATOM");
    let data = X11PropertyData::from_words(words).unwrap();
    connection
        .change_property(target, protocols, atom_type, &data)
        .unwrap();
    assert!(connection.synchronize().unwrap().errors.is_empty());
}

fn protocol_atoms(connection: &mut X11Connection) -> (u32, u32) {
    (
        atom(connection, "WM_DELETE_WINDOW").id(),
        atom(connection, "WM_TAKE_FOCUS").id(),
    )
}

#[test]
fn protocol_writes_are_retained_past_supersession_until_a_core_query() {
    let mut owner = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let (delete, take_focus) = protocol_atoms(&mut owner);
    assert!(owner.retained_protocol_epochs().is_empty());
    let first = owner.register_delete_window(target).unwrap();
    owner
        .configure_wm_input_model(target, X11WmInputModel::LocallyActive)
        .unwrap();
    let epochs = owner.retained_protocol_epochs();
    assert_eq!(epochs.len(), 2, "the superseded first list stays retained");
    assert_eq!(epochs[0].request, first);
    assert_eq!(epochs[0].request.opcode, CHANGE_PROPERTY);
    assert_eq!(epochs[0].kind, X11ProtocolWriteKind::Protocols);
    assert_eq!(epochs[0].protocols, Some(vec![delete]));
    assert_eq!(epochs[1].protocols, Some(vec![delete, take_focus]));
    assert_eq!(epochs[1].window.id(), target.id());
    assert!(epochs[0].request.sequence < epochs[1].request.sequence);

    let protocols = atom(&mut owner, "WM_PROTOCOLS");
    let atom_type = atom(&mut owner, "ATOM");
    let list = X11PropertyData::from_words(vec![delete]).unwrap();
    let owned = owner
        .change_property(target, protocols, atom_type, &list)
        .unwrap();
    let epochs = owner.retained_protocol_epochs();
    assert_eq!(epochs.len(), 3);
    assert_eq!(epochs[2].request, owned);
    assert_eq!(epochs[2].kind, X11ProtocolWriteKind::Owned);
    assert_eq!(
        epochs[2].protocols, None,
        "a raw write keeps no decoded list"
    );

    let mut other = connect();
    let doomed = window(&mut other, X11EventMask::DEFAULT);
    let peer = owner.peer_window(doomed.id()).unwrap();
    other.destroy_window(doomed).unwrap();
    other.synchronize().unwrap();
    let peer_write = owner
        .change_peer_property(peer, protocols, atom_type, &list)
        .unwrap();
    atom(&mut owner, "HEX_FL_EPOCH_ROUND_TRIP");
    let epochs = owner.retained_protocol_epochs();
    let last = epochs.last().unwrap();
    assert_eq!(last.kind, X11ProtocolWriteKind::Peer);
    assert_eq!(last.window.id(), doomed.id());
    let rejection = last
        .rejection
        .expect("the error read meanwhile is kept with its write");
    assert_eq!(
        (rejection.code, rejection.major_opcode),
        (BAD_WINDOW, CHANGE_PROPERTY)
    );
    assert!(rejection.is_for(peer_write));
    assert!(epochs[..3].iter().all(|epoch| epoch.rejection.is_none()));

    let barrier = owner.synchronize().unwrap();
    assert!(barrier.errors.iter().any(|error| error.is_for(peer_write)));
    assert!(
        owner.retained_protocol_epochs().is_empty(),
        "a completed core query qualifies them"
    );
    owner.destroy_window(target).unwrap();
    assert!(owner.retained_protocol_epochs().is_empty());
}

#[test]
fn unqualified_protocol_writes_are_bounded_and_aliasing_property_writes_wait_for_a_query() {
    let mut owner = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    owner.synchronize().unwrap();
    for _ in 0..MAX_X11_PROTOCOL_EPOCHS {
        owner.register_delete_window(target).unwrap();
    }
    assert_eq!(
        owner.retained_protocol_epochs().len(),
        MAX_X11_PROTOCOL_EPOCHS
    );
    assert!(matches!(
        owner.register_delete_window(target),
        Err(X11Error::Limit(_))
    ));
    assert_eq!(
        owner.retained_protocol_epochs().len(),
        MAX_X11_PROTOCOL_EPOCHS,
        "the refused replacement wrote nothing"
    );
    owner.synchronize().unwrap();
    let epoch = owner.register_delete_window(target).unwrap();
    assert_eq!(owner.retained_protocol_epochs().len(), 1);

    let quiet = owner
        .create_window(
            crate::hex_h03_support::WINDOW_GEOMETRY,
            X11EventMask::from_bits(0).unwrap(),
        )
        .unwrap()
        .0;
    owner.map_window(quiet).unwrap();
    let property = atom(&mut owner, "HEX_FL_ALIAS");
    let string = atom(&mut owner, "STRING");
    let data = X11PropertyData::from_bytes(b"x".to_vec()).unwrap();
    let alias = epoch.sequence + WIRE_SEQUENCES;
    while owner.request_serial_snapshot().unwrap().next_sequence() < alias {
        owner.map_window(quiet).unwrap();
    }
    assert!(matches!(
        owner.change_property(target, property, string, &data),
        Err(X11Error::Limit(_))
    ));
    assert_eq!(
        owner.request_serial_snapshot().unwrap().next_sequence(),
        alias,
        "the aliasing write was refused before the wire"
    );
    let barrier = owner.synchronize().unwrap();
    assert_eq!(
        barrier.request.sequence, alias,
        "a core query may take the aliasing sequence"
    );
    assert!(barrier.errors.is_empty());
    assert!(owner.retained_protocol_epochs().is_empty());
    owner
        .change_property(target, property, string, &data)
        .expect("qualified epochs no longer block property writes");
    assert!(owner.synchronize().unwrap().errors.is_empty());

    let (delete, take_focus) = protocol_atoms(&mut owner);
    let full = vec![delete; MAX_X11_WM_PROTOCOL_ATOMS];
    replace_protocols(&mut owner, target, full.clone());
    assert!(matches!(
        owner.configure_wm_input_model(target, X11WmInputModel::LocallyActive),
        Err(X11Error::Limit(_))
    ));
    assert!(
        owner.retained_protocol_epochs().is_empty(),
        "a list growing past the cap is not written"
    );
    assert!(
        read_property(&mut owner, target.id(), "WM_HINTS").is_none(),
        "the refused model writes no WM_HINTS either"
    );
    assert_eq!(listed_protocols(&mut owner, target), full);
    owner
        .register_delete_window(target)
        .expect("a list of exactly the cap is written");
    assert_eq!(owner.retained_protocol_epochs().len(), 1);
    assert!(owner.synchronize().unwrap().errors.is_empty());

    let over = vec![delete; MAX_X11_WM_PROTOCOL_ATOMS + 1];
    replace_protocols(&mut owner, target, over.clone());
    assert!(matches!(
        owner.register_delete_window(target),
        Err(X11Error::Limit(_))
    ));
    assert!(
        owner.retained_protocol_epochs().is_empty(),
        "a read list over the cap is not rewritten"
    );
    assert_eq!(listed_protocols(&mut owner, target), over);

    let mut short = vec![take_focus; MAX_X11_WM_PROTOCOL_ATOMS - 1];
    replace_protocols(&mut owner, target, short.clone());
    owner
        .register_delete_window(target)
        .expect("the connection stays usable after the refusals");
    assert!(owner.synchronize().unwrap().errors.is_empty());
    short.push(delete);
    assert_eq!(listed_protocols(&mut owner, target), short);
}
