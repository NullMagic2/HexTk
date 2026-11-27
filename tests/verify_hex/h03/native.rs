//! Module: hex_toolkit.tests.verify_hex.h03.native
//! Purpose: Prove Present, DRI3 refusal, screen ICC, selection wire, peer interest and core
//! keyboard queries against the real Xvfb server.
//! Created: 2026-11-18
//! Architecture: Xvfb advertises Present but no DRI3, so Present observations run for real and
//! DRI3 contracts are checked on their documented refusal paths. Root ICC properties are written
//! by a second client and removed by a guard. Selection traffic crosses two connections.

use crate::hex_h03_support::{
    PREDEFINED_CARDINAL, PREDEFINED_STRING, atom, connect, next_event, peer, read_property_atom,
    root, window,
};
use hex_toolkit::x11::{
    X11Connection, X11Error, X11EventKind, X11EventMask, X11GpuProtocol, X11GpuProtocolVersion,
    X11PresentCompleteKind, X11PresentEvent, X11PresentEventMask, X11PresentMscSchedule,
    X11PropertyData, X11PropertyState, X11ScreenIccState, X11SelectionNotifyEvent,
};
use hex_toolkit::x11_keyboard::{
    X11CoreLockRole, X11CoreModifierSlot, X11KeyboardError, X11KeyboardMappingRequest,
    X11KeyboardRange, X11ModifierMappingRequest,
};

const PRESENT_OFFER: X11GpuProtocolVersion = X11GpuProtocolVersion { major: 1, minor: 2 };
const MSC_SERIAL: u32 = 0x00c0_ffee;
const ICC_PROPERTY: &str = "_ICC_PROFILE";
const SELECTION: &str = "HEX_H03_WIRE_SELECTION";
const TARGET: &str = "HEX_H03_WIRE_TARGET";
const REPLY_PROPERTY: &str = "HEX_H03_WIRE_REPLY";
const SELECTION_TIME: u32 = 1;
const LATIN_A: u32 = 0x61;
const KEYCODE_A: u8 = 38;

/// Minimal ICC v2 RGB display profile with sRGB D50 primaries and a shared gamma curve.
pub fn icc_profile() -> Vec<u8> {
    fn fixed(value: f64) -> [u8; 4] {
        ((value * 65_536.0).round() as i32).to_be_bytes()
    }
    fn xyz(values: [f64; 3]) -> Vec<u8> {
        let mut tag = b"XYZ \0\0\0\0".to_vec();
        for value in values {
            tag.extend(fixed(value));
        }
        tag
    }
    let tags: [(&[u8; 4], Vec<u8>); 4] = [
        (b"rXYZ", xyz([0.4361, 0.2225, 0.0139])),
        (b"gXYZ", xyz([0.3851, 0.7169, 0.0971])),
        (b"bXYZ", xyz([0.1431, 0.0606, 0.7141])),
        (b"wtpt", xyz([0.9642, 1.0, 0.8249])),
    ];
    let mut curve = b"curv\0\0\0\0".to_vec();
    curve.extend(1u32.to_be_bytes());
    curve.extend(0x0233u16.to_be_bytes());
    let curve_bytes = curve.len();
    curve.extend([0, 0]);
    let count = tags.len() + 3;
    let mut offset = 128 + 4 + count * 12;
    let mut table = (count as u32).to_be_bytes().to_vec();
    let mut data: Vec<u8> = Vec::new();
    for (signature, payload) in &tags {
        table.extend(*signature);
        table.extend((offset as u32).to_be_bytes());
        table.extend((payload.len() as u32).to_be_bytes());
        data.extend(payload);
        offset += payload.len();
    }
    for signature in [b"rTRC", b"gTRC", b"bTRC"] {
        table.extend(signature);
        table.extend((offset as u32).to_be_bytes());
        table.extend((curve_bytes as u32).to_be_bytes());
    }
    data.extend(&curve);
    let mut header = vec![0u8; 128];
    let total = 128 + table.len() + data.len();
    header[..4].copy_from_slice(&(total as u32).to_be_bytes());
    header[8] = 2;
    header[12..16].copy_from_slice(b"mntr");
    header[16..20].copy_from_slice(b"RGB ");
    header[20..24].copy_from_slice(b"XYZ ");
    header[36..40].copy_from_slice(b"acsp");
    for (index, value) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
        header[68 + index * 4..72 + index * 4].copy_from_slice(&fixed(value));
    }
    let mut profile = header;
    profile.extend(table);
    profile.extend(data);
    profile
}

/// Removes the root ICC property on drop so other scenarios see a profile-free screen.
pub struct IccGuard;

impl Drop for IccGuard {
    fn drop(&mut self) {
        let mut cleaner = connect();
        let target = root(&cleaner);
        let property = atom(&mut cleaner, ICC_PROPERTY);
        let _ = cleaner.delete_property(target, property);
        let _ = cleaner.synchronize();
    }
}

pub fn write_root_icc(writer: &mut X11Connection, type_id: u32, bytes: Vec<u8>) {
    let target = root(writer);
    let property = atom(writer, ICC_PROPERTY);
    let property_type = writer.observed_atom(type_id).unwrap();
    let data = X11PropertyData::from_bytes(bytes).unwrap();
    writer
        .change_peer_property(target, property, property_type, &data)
        .unwrap();
    assert!(writer.synchronize().unwrap().errors.is_empty());
}

#[test]
fn present_selection_notify_msc_and_capabilities_decode_exact_namespace_events() {
    let mut connection = connect();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    let schedule = X11PresentMscSchedule::new(0, 0, 0).unwrap();
    assert!(matches!(
        connection.select_present_events(target, X11PresentEventMask::COMPLETE),
        Err(X11Error::Unsupported(_))
    ));
    assert!(matches!(
        connection.query_present_capabilities(target),
        Err(X11Error::Unsupported(_))
    ));
    let before = connection.request_serial_snapshot().unwrap();
    assert!(matches!(
        connection.query_gpu_protocol(
            X11GpuProtocol::Present,
            X11GpuProtocolVersion { major: 1, minor: 5 }
        ),
        Err(X11Error::Unsupported(_))
    ));
    assert_eq!(connection.request_serial_snapshot().unwrap(), before);
    let negotiated = connection
        .query_gpu_protocol(X11GpuProtocol::Present, PRESENT_OFFER)
        .unwrap()
        .expect("Xvfb advertises Present");
    assert_eq!(negotiated.major, 1);
    assert!(negotiated.minor <= PRESENT_OFFER.minor);

    let capabilities = connection.query_present_capabilities(target).unwrap();
    assert_eq!(
        capabilities.unknown_bits(),
        capabilities.bits() & !0x1f,
        "known bits are separated from future ones"
    );
    assert!(matches!(
        connection.select_present_events(target, X11PresentEventMask::NONE),
        Err(X11Error::Invalid(_))
    ));
    let idle_only = connection
        .select_present_events(target, X11PresentEventMask::IDLE)
        .unwrap();
    assert!(matches!(
        connection.notify_present_msc(idle_only, MSC_SERIAL, schedule),
        Err(X11Error::Invalid(_))
    ));
    let selection = connection
        .select_present_events(
            target,
            X11PresentEventMask::COMPLETE.union(X11PresentEventMask::CONFIGURE),
        )
        .unwrap();
    assert_eq!(selection.window(), target);
    assert!(selection.mask().contains(X11PresentEventMask::COMPLETE));
    assert_ne!(selection.event_id(), idle_only.event_id());
    let notify = connection
        .notify_present_msc(selection, MSC_SERIAL, schedule)
        .unwrap();
    assert!(notify.sequence > selection.request().sequence);
    let mut errors = Vec::new();
    let event = next_event(&mut connection, &mut errors, |event| {
        matches!(event.kind, X11EventKind::Generic(_))
    })
    .expect("Present CompleteNotify");
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(idle_only.decode_event(&event).unwrap(), None);
    let observation = selection.decode_event(&event).unwrap().expect("decoded");
    assert_eq!(observation.selection, selection);
    assert!(!observation.synthetic);
    assert_eq!(Some(observation.sequence), event.sequence);
    match observation.kind {
        X11PresentEvent::Complete {
            kind, serial, msc, ..
        } => {
            assert_eq!(kind, X11PresentCompleteKind::NotifyMsc);
            assert_eq!(serial, MSC_SERIAL);
            assert!(msc >= schedule.target());
        }
        other => panic!("unexpected {other:?}"),
    }

    connection.deselect_present_events(selection).unwrap();
    assert!(matches!(
        connection.deselect_present_events(selection),
        Err(X11Error::Invalid(_))
    ));
    assert!(matches!(
        connection.notify_present_msc(selection, MSC_SERIAL, schedule),
        Err(X11Error::Invalid(_))
    ));
    assert!(selection.decode_event(&event).unwrap().is_some());
    assert!(matches!(
        X11PresentMscSchedule::new(5, 0, 1),
        Err(X11Error::Invalid(_))
    ));
    assert!(matches!(
        X11PresentMscSchedule::new(5, 4, 4),
        Err(X11Error::Invalid(_))
    ));
    let paced = X11PresentMscSchedule::new(9, 4, 3).unwrap();
    assert_eq!(
        (paced.target(), paced.divisor(), paced.remainder()),
        (9, 4, 3)
    );
    let mut other = connect();
    let foreign = window(&mut other, X11EventMask::DEFAULT);
    assert!(matches!(
        connection.select_present_events(foreign, X11PresentEventMask::COMPLETE),
        Err(X11Error::InvalidWindow)
    ));
    connection.destroy_window(target).unwrap();
    assert!(matches!(
        connection.notify_present_msc(idle_only, MSC_SERIAL, schedule),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn dri3_paths_refuse_without_the_extension_before_any_import_or_selection() {
    let mut connection = connect();
    let target = window(&mut connection, X11EventMask::DEFAULT);
    assert_eq!(
        connection
            .query_gpu_protocol(X11GpuProtocol::Dri3, PRESENT_OFFER)
            .unwrap(),
        None
    );
    assert!(matches!(
        connection.query_dri3_modifiers(target, 24, 32),
        Err(X11Error::Unsupported(_))
    ));
    let before = connection
        .request_serial_snapshot()
        .unwrap()
        .next_sequence();
    assert!(matches!(
        connection.prepare_dri3_output(target),
        Err(X11Error::Unsupported(_))
    ));
    let after = connection
        .request_serial_snapshot()
        .unwrap()
        .next_sequence();
    assert!(after > before, "discovery was attempted");
    assert!(connection.synchronize().unwrap().errors.is_empty());
    assert!(!connection.is_closed());
    assert!(matches!(
        connection.query_gpu_protocol(
            X11GpuProtocol::Dri3,
            X11GpuProtocolVersion { major: 0, minor: 0 }
        ),
        Err(X11Error::Unsupported(_))
    ));
    connection.destroy_window(target).unwrap();
    assert!(matches!(
        connection.prepare_dri3_output(target),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn screen_icc_discovery_qualifies_root_property_shape_and_subscriptions_restore_masks() {
    let _guard = IccGuard;
    let mut reader = connect();
    let mut writer = connect();
    let writer_root = root(&writer);
    let property = atom(&mut writer, ICC_PROPERTY);
    writer.delete_property(writer_root, property).unwrap();
    writer.synchronize().unwrap();
    assert!(matches!(
        reader.read_screen_icc_profile().unwrap(),
        X11ScreenIccState::Absent
    ));
    let profile = icc_profile();
    write_root_icc(&mut writer, PREDEFINED_CARDINAL, profile.clone());
    match reader.read_screen_icc_profile().unwrap() {
        X11ScreenIccState::Parsed(parsed) => assert_eq!(parsed.version_major(), 2),
        other => panic!("profile not parsed: {other:?}"),
    }
    write_root_icc(&mut writer, PREDEFINED_STRING, profile.clone());
    assert!(matches!(
        reader.read_screen_icc_profile().unwrap(),
        X11ScreenIccState::UnsupportedProperty
    ));
    write_root_icc(&mut writer, PREDEFINED_CARDINAL, Vec::new());
    assert!(matches!(
        reader.read_screen_icc_profile().unwrap(),
        X11ScreenIccState::ProfileRejected(_)
    ));
    let mut corrupt = profile.clone();
    corrupt[36] = b'x';
    write_root_icc(&mut writer, PREDEFINED_CARDINAL, corrupt);
    assert!(matches!(
        reader.read_screen_icc_profile().unwrap(),
        X11ScreenIccState::ProfileRejected(_)
    ));

    let reader_root = root(&reader);
    let initial = reader.get_peer_event_mask(reader_root).unwrap().events;
    let (state, subscription) = reader.subscribe_screen_icc_profile().unwrap();
    assert!(matches!(state, X11ScreenIccState::ProfileRejected(_)));
    let subscription = subscription.expect("ICC atom exists");
    assert_eq!(subscription.root(), reader_root);
    assert_eq!(reader.current_screen_icc_subscription(), Some(subscription));
    assert!(matches!(
        reader.subscribe_screen_icc_profile(),
        Err(X11Error::Invalid(_))
    ));
    let installed = reader.get_peer_event_mask(reader_root).unwrap().events;
    assert_eq!(
        installed.bits(),
        initial.bits() | X11EventMask::PROPERTY_CHANGED.bits()
    );
    write_root_icc(&mut writer, PREDEFINED_CARDINAL, profile);
    let mut errors = Vec::new();
    let change = next_event(&mut reader, &mut errors, |event| {
        matches!(event.kind, X11EventKind::PropertyChanged { atom, .. } if atom == subscription.atom().id())
    })
    .expect("root profile change");
    assert!(reader.observe_screen_icc_event(subscription, &change));
    let mut synthetic = change.clone();
    synthetic.synthetic = true;
    assert!(!reader.observe_screen_icc_event(subscription, &synthetic));
    let mut unrelated = change.clone();
    unrelated.kind = X11EventKind::PropertyChanged {
        window: reader_root.id(),
        atom: PREDEFINED_STRING,
        time_ms: 0,
        state: X11PropertyState::NewValue,
    };
    assert!(!reader.observe_screen_icc_event(subscription, &unrelated));

    reader.unsubscribe_screen_icc_profile(subscription).unwrap();
    assert_eq!(reader.current_screen_icc_subscription(), None);
    assert_eq!(
        reader.get_peer_event_mask(reader_root).unwrap().events,
        initial
    );
    assert!(!reader.observe_screen_icc_event(subscription, &change));
    assert!(matches!(
        reader.unsubscribe_screen_icc_profile(subscription),
        Err(X11Error::Invalid(_))
    ));

    let (_, second) = reader.subscribe_screen_icc_profile().unwrap();
    let second = second.unwrap();
    let structure = X11EventMask::from_bits(
        X11EventMask::PROPERTY_CHANGED.bits() | X11EventMask::STRUCTURE.bits(),
    )
    .unwrap();
    reader.set_peer_event_mask(reader_root, structure).unwrap();
    reader.unsubscribe_screen_icc_profile(second).unwrap();
    assert_eq!(
        reader.get_peer_event_mask(reader_root).unwrap().events,
        structure,
        "a caller-changed mask is never overwritten"
    );
    reader.set_peer_event_mask(reader_root, initial).unwrap();
    reader.synchronize().unwrap();
}

#[test]
fn selection_wire_requests_correlate_owner_requestor_and_peer_replies_exactly() {
    let mut owner = connect();
    let mut requestor = connect();
    let owner_window = window(&mut owner, X11EventMask::PROPERTY_CHANGED);
    let requestor_window = window(&mut requestor, X11EventMask::PROPERTY_CHANGED);
    let selection = atom(&mut owner, SELECTION);
    owner
        .set_selection_owner(selection, Some(owner_window), SELECTION_TIME)
        .unwrap();
    let observed = owner.get_selection_owner(selection).unwrap();
    assert_eq!(observed.window.unwrap().id(), owner_window.id());
    let requestor_selection = atom(&mut requestor, SELECTION);
    let target = atom(&mut requestor, TARGET);
    let property = atom(&mut requestor, REPLY_PROPERTY);
    assert_eq!(
        requestor
            .get_selection_owner(requestor_selection)
            .unwrap()
            .window
            .unwrap(),
        peer(&requestor, owner_window)
    );
    let convert = requestor
        .convert_selection(
            requestor_window,
            requestor_selection,
            target,
            Some(property),
            SELECTION_TIME + 1,
        )
        .unwrap();
    assert_eq!(convert.opcode, 24);
    let mut errors = Vec::new();
    let request = next_event(&mut owner, &mut errors, |event| {
        matches!(event.kind, X11EventKind::SelectionRequested(_))
    })
    .expect("SelectionRequest");
    let X11EventKind::SelectionRequested(request) = request.kind else {
        unreachable!()
    };
    assert_eq!(request.owner_window, owner_window.id());
    assert_eq!(request.requestor_window, requestor_window.id());
    assert_eq!(
        (request.selection, request.target, request.property),
        (selection.id(), target.id(), Some(property.id()))
    );
    assert_eq!(request.time_ms, SELECTION_TIME + 1);

    let requestor_peer = owner.peer_window(request.requestor_window).unwrap();
    let reply_property = owner.observed_atom(request.property.unwrap()).unwrap();
    let reply_type = owner.observed_atom(request.target).unwrap();
    owner
        .change_peer_property(
            requestor_peer,
            reply_property,
            reply_type,
            &X11PropertyData::from_bytes(b"payload".to_vec()).unwrap(),
        )
        .unwrap();
    let notification = X11SelectionNotifyEvent {
        time_ms: request.time_ms,
        requestor_window: request.requestor_window,
        selection: request.selection,
        target: request.target,
        property: request.property,
    };
    assert!(matches!(
        owner.send_selection_notify(
            requestor_peer,
            X11SelectionNotifyEvent {
                requestor_window: owner_window.id(),
                ..notification
            }
        ),
        Err(X11Error::Invalid(_))
    ));
    assert!(matches!(
        owner.send_selection_notify(
            requestor_peer,
            X11SelectionNotifyEvent {
                property: Some(0),
                ..notification
            }
        ),
        Err(X11Error::Invalid(_))
    ));
    owner
        .send_selection_notify(requestor_peer, notification)
        .unwrap();
    assert!(owner.synchronize().unwrap().errors.is_empty());
    owner.validate_owned_window(owner_window).unwrap();
    let notified = next_event(&mut requestor, &mut errors, |event| {
        matches!(event.kind, X11EventKind::SelectionNotified(_))
    })
    .expect("SelectionNotify");
    assert!(notified.synthetic);
    assert_eq!(notified.kind, X11EventKind::SelectionNotified(notification));
    let requestor_peer_self = peer(&requestor, requestor_window);
    let value = requestor
        .get_property(requestor_peer_self, property, None, 0, 64, true)
        .unwrap();
    assert!(value.deleted);
    assert_eq!(value.property_type.unwrap(), target);
    assert_eq!(value.data.unwrap().encoded(), b"payload");
    assert!(read_property_atom(&mut requestor, requestor_peer_self, property).is_none());

    requestor
        .set_selection_owner(
            requestor_selection,
            Some(requestor_window),
            SELECTION_TIME + 2,
        )
        .unwrap();
    let cleared = next_event(&mut owner, &mut errors, |event| {
        matches!(event.kind, X11EventKind::SelectionCleared { .. })
    })
    .expect("SelectionClear");
    assert_eq!(
        cleared.kind,
        X11EventKind::SelectionCleared {
            time_ms: SELECTION_TIME + 2,
            owner_window: owner_window.id(),
            selection: selection.id()
        }
    );
    requestor
        .set_selection_owner(requestor_selection, None, SELECTION_TIME + 3)
        .unwrap();
    assert_eq!(
        requestor
            .get_selection_owner(requestor_selection)
            .unwrap()
            .window,
        None
    );
    assert!(matches!(
        requestor.set_selection_owner(requestor_selection, Some(owner_window), 0),
        Err(X11Error::InvalidWindow)
    ));
    assert!(matches!(
        requestor.convert_selection(requestor_window, selection, target, None, 0),
        Err(X11Error::InvalidAtom)
    ));
    assert!(errors.is_empty(), "{errors:?}");
    requestor.destroy_window(requestor_window).unwrap();
    assert!(matches!(
        requestor.convert_selection(requestor_window, requestor_selection, target, None, 0),
        Err(X11Error::InvalidWindow)
    ));
}

#[test]
fn peer_event_interest_reports_only_this_client_mask_and_payload_ceiling() {
    let mut first = connect();
    let mut second = connect();
    let target = window(&mut first, X11EventMask::DEFAULT);
    let first_peer = peer(&first, target);
    assert_eq!(
        first.get_peer_event_mask(first_peer).unwrap().events,
        X11EventMask::DEFAULT
    );
    let second_peer = peer(&second, target);
    let observed = second.get_peer_event_mask(second_peer).unwrap();
    assert_eq!(observed.events.bits(), 0);
    assert_eq!(observed.window, second_peer);
    second
        .set_peer_event_mask(second_peer, X11EventMask::PROPERTY_CHANGED)
        .unwrap();
    assert_eq!(
        second.get_peer_event_mask(second_peer).unwrap().events,
        X11EventMask::PROPERTY_CHANGED
    );
    assert_eq!(
        first.get_peer_event_mask(first_peer).unwrap().events,
        X11EventMask::DEFAULT
    );
    first
        .set_window_event_mask(target, X11EventMask::STRUCTURE)
        .unwrap();
    assert_eq!(
        first.get_peer_event_mask(first_peer).unwrap().events,
        X11EventMask::STRUCTURE
    );
    let name = atom(&mut first, "HEX_H03_INTEREST");
    first
        .change_property(
            target,
            name,
            name,
            &X11PropertyData::from_bytes(vec![1]).unwrap(),
        )
        .unwrap();
    let mut errors = Vec::new();
    assert!(
        next_event(&mut second, &mut errors, |event| matches!(
            event.kind,
            X11EventKind::PropertyChanged { window, .. } if window == target.id()
        ))
        .is_some()
    );
    assert!(matches!(
        X11EventMask::from_bits(1 << 24),
        Err(X11Error::Unsupported(_))
    ));
    assert!(matches!(
        second.set_window_event_mask(target, X11EventMask::DEFAULT),
        Err(X11Error::InvalidWindow)
    ));
    assert!(matches!(
        second.get_peer_event_mask(first_peer),
        Err(X11Error::InvalidWindow)
    ));
    let ceiling = first.maximum_property_bytes();
    assert_eq!(ceiling % 4, 0);
    assert_eq!(ceiling, 16_384);
    assert!(errors.is_empty(), "{errors:?}");
    first.destroy_window(target).unwrap();
    let bogus = first.peer_window(target.id()).unwrap();
    assert!(matches!(
        first.get_peer_event_mask(bogus),
        Err(X11Error::ServerRequest(_))
    ));
    assert!(!first.is_closed());
}

#[test]
fn core_keyboard_and_modifier_queries_validate_ranges_and_correlate_replies() {
    let mut connection = connect();
    let full = connection.keyboard_mapping().unwrap();
    let range = full.query().range();
    assert_eq!(
        range,
        X11KeyboardRange::from_setup(connection.setup()).unwrap()
    );
    assert_eq!(
        usize::from(full.query().keycode_count()),
        usize::from(range.maximum() - range.minimum()) + 1
    );
    assert_eq!(full.lookup_column(KEYCODE_A, 0).unwrap(), Some(LATIN_A));
    assert_eq!(full.lookup_unicode_column(KEYCODE_A, 0).unwrap(), Some('a'));
    let subset = X11KeyboardMappingRequest::new(range, KEYCODE_A, 3).unwrap();
    let rows = connection.get_keyboard_mapping(subset).unwrap();
    assert_eq!(rows.columns(), full.columns());
    assert_eq!(rows.row(KEYCODE_A).unwrap(), full.row(KEYCODE_A).unwrap());
    assert_eq!(
        rows.row(KEYCODE_A + 3),
        Err(X11KeyboardError::MissingKeycode)
    );
    let foreign = X11KeyboardRange::new(9, 200).unwrap();
    assert!(matches!(
        connection.get_keyboard_mapping(X11KeyboardMappingRequest::all(foreign).unwrap()),
        Err(X11Error::Keyboard(X11KeyboardError::InvalidRange))
    ));
    let modifiers = connection.modifier_mapping().unwrap();
    assert_eq!(modifiers.range(), range);
    let shift = modifiers.slot(X11CoreModifierSlot::Shift);
    assert!(
        shift
            .iter()
            .any(|code| *code != 0 && full.lookup_column(*code, 0).unwrap() == Some(0xffe1))
    );
    let explicit = connection
        .get_modifier_mapping(X11ModifierMappingRequest::new(range))
        .unwrap();
    assert_eq!(explicit.keycodes(), modifiers.keycodes());
    assert!(matches!(
        connection.get_modifier_mapping(X11ModifierMappingRequest::new(foreign)),
        Err(X11Error::Keyboard(X11KeyboardError::InvalidRange))
    ));
    let policy = modifiers
        .derive_text_policy(&full, 0, Default::default())
        .unwrap();
    assert_eq!(policy.num_lock_mask, X11CoreModifierSlot::Mod2.mask());
    assert_eq!(policy.lock_role, X11CoreLockRole::CapsLock);
}
