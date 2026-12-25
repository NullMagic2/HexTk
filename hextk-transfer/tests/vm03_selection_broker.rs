//! Integration test: VM03 Headless SelectionBroker (Wayland Data-Control + X11 XFIXES Multiplexer).

#![deny(unsafe_code)]

use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use hextk_transfer::{
    ClipboardOffer, HostRangeReader, HostSelectionBackend, MemorySelectionBackend, OfferEpoch,
    PolicyRevocation, SelectionBroker, ShareDirection, SharingPolicy, TransferPeer,
};
use std::io::{Cursor, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct RecordingPeer {
    name: String,
    host_offers: Mutex<Vec<ClipboardOffer>>,
    payload: Mutex<Vec<u8>>,
    clear_count: Mutex<usize>,
    revocations: Mutex<Vec<PolicyRevocation>>,
}

impl RecordingPeer {
    fn new(name: &str, payload: &[u8]) -> Arc<Self> {
        Arc::new(Self {
            name: name.to_owned(),
            host_offers: Mutex::new(Vec::new()),
            payload: Mutex::new(payload.to_vec()),
            clear_count: Mutex::new(0),
            revocations: Mutex::new(Vec::new()),
        })
    }

    fn received_offers(&self) -> Vec<ClipboardOffer> {
        self.host_offers.lock().unwrap().clone()
    }

    fn received_count(&self) -> usize {
        self.host_offers.lock().unwrap().len()
    }
}

impl TransferPeer for RecordingPeer {
    fn peer_name(&self) -> &str {
        &self.name
    }

    fn advertise_host_clipboard(&self, offer: ClipboardOffer) -> ToolkitResult<()> {
        self.host_offers.lock().unwrap().push(offer);
        Ok(())
    }

    fn clear_host_clipboard(&self) -> ToolkitResult<()> {
        *self.clear_count.lock().unwrap() += 1;
        Ok(())
    }

    fn open_peer_clipboard_stream(
        &self,
        _epoch: OfferEpoch,
        _mime: &str,
    ) -> ToolkitResult<Box<dyn Read + Send>> {
        let data = self.payload.lock().unwrap().clone();
        Ok(Box::new(Cursor::new(data)))
    }

    fn advertise_host_files(&self, _reader: Arc<dyn HostRangeReader>) -> ToolkitResult<()> {
        Ok(())
    }

    fn revoke_host_files(&self, _epoch: OfferEpoch) -> ToolkitResult<()> {
        Ok(())
    }

    fn abort_active_transfers(&self, revocation: PolicyRevocation) {
        self.revocations.lock().unwrap().push(revocation);
    }
}

#[test]
fn two_sessions_dev_and_sandbox_live_revocation_under_2ms_and_global_kill_switch() {
    let backend = Arc::new(MemorySelectionBackend::new());
    let broker = SelectionBroker::new(backend.clone());
    assert!(!broker.is_observing_host(), "no sessions yet -> idle");

    let dev_peer = RecordingPeer::new("dev", b"from-dev-guest");
    let sandbox_peer = RecordingPeer::new("sandbox", b"secret-from-sandbox");

    let dev = broker.create_session("dev", dev_peer.clone(), SharingPolicy::bidirectional());
    let sandbox = broker.create_session(
        "sandbox",
        sandbox_peer.clone(),
        SharingPolicy::host_to_guest_only(),
    );
    assert!(broker.is_observing_host());

    // Copying inside sandbox (HostToGuest-only) must never leak to the host.
    let leak_attempt = broker.publish_peer_offer(
        sandbox.id(),
        ClipboardOffer::new(sandbox.next_epoch(), vec!["text/plain".into()]),
    );
    assert_eq!(leak_attempt.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(backend.publish_count(), 0);
    assert!(broker.active_offer_token().is_none());

    // Publishing from dev succeeds and exposes a lazy stream on the host backend.
    let dev_token = broker
        .publish_peer_offer(
            dev.id(),
            ClipboardOffer::new(dev.next_epoch(), vec!["text/plain;charset=utf-8".into()])
                .with_digest([0xAA; 32]),
        )
        .expect("dev bidirectional publish");
    assert_eq!(broker.active_offer_token(), Some(dev_token));
    assert_eq!(broker.active_host_owner(), Some(dev.id()));

    let live_offer = backend.published_offer().expect("live host offer");
    let mut reader = (live_offer.open_stream)("text/plain;charset=utf-8").expect("open lazy stream");
    let mut body = Vec::new();
    reader.read_to_end(&mut body).expect("read stream");
    assert_eq!(body, b"from-dev-guest");

    // Toggling dev off withdraws its live host offer in < 2 ms without disturbing sandbox.
    let t0 = Instant::now();
    dev.set_enabled(false);
    let revoke_elapsed = t0.elapsed();
    assert!(
        revoke_elapsed < Duration::from_millis(2),
        "live offer revocation took {revoke_elapsed:?}, expected < 2 ms"
    );
    assert!(broker.active_offer_token().is_none());
    assert!(broker.active_host_owner().is_none());
    assert_eq!(backend.withdraw_count(), 1);
    assert!(broker.is_observing_host(), "sandbox still observes HostToGuest");

    // Host copy still reaches sandbox while dev remains isolated.
    backend.simulate_external_host_copy(vec!["text/plain".into()], Some([0x11; 32]));
    assert_eq!(sandbox_peer.received_count(), 1);
    assert_eq!(dev_peer.received_count(), 0);

    // Re-enable dev, publish again, then test global master kill switch.
    dev.set_enabled(true);
    let dev_token_2 = broker
        .publish_peer_offer(
            dev.id(),
            ClipboardOffer::new(dev.next_epoch(), vec!["text/plain".into()]),
        )
        .expect("second dev publish");
    assert_eq!(broker.active_offer_token(), Some(dev_token_2));

    let t1 = Instant::now();
    broker.set_enabled(false);
    let global_elapsed = t1.elapsed();
    assert!(
        global_elapsed < Duration::from_millis(2),
        "global revocation took {global_elapsed:?}, expected < 2 ms"
    );
    assert!(broker.active_offer_token().is_none());
    assert!(!broker.is_observing_host(), "global off parks observation");

    // Neither session receives host copies or can publish while globally disabled.
    backend.simulate_external_host_copy(vec!["text/plain".into()], Some([0x22; 32]));
    assert_eq!(sandbox_peer.received_count(), 1);
    assert_eq!(dev_peer.received_count(), 0);
    let blocked = broker.publish_peer_offer(
        dev.id(),
        ClipboardOffer::new(dev.next_epoch(), vec!["text/plain".into()]),
    );
    assert_eq!(blocked.unwrap_err().kind(), ErrorKind::PermissionDenied);
}

#[test]
fn self_echo_and_digest_ping_pong_suppression_plus_idle_observation() {
    let backend = Arc::new(MemorySelectionBackend::new());
    let broker = SelectionBroker::new(backend.clone());

    let dev_peer = RecordingPeer::new("dev", b"echo-guard");
    let sandbox_peer = RecordingPeer::new("sandbox", b"");

    let dev = broker.create_session("dev", dev_peer.clone(), SharingPolicy::bidirectional());
    let sandbox = broker.create_session(
        "sandbox",
        sandbox_peer.clone(),
        SharingPolicy::host_to_guest_only(),
    );

    let digest = [0x5Au8; 32];
    broker
        .publish_peer_offer(
            dev.id(),
            ClipboardOffer::new(dev.next_epoch(), vec!["text/plain".into()]).with_digest(digest),
        )
        .expect("publish");

    // 1. Same owner_token echo from Wayland/X11 must not loop back to dev.
    backend.simulate_host_copy(vec!["text/plain".into()], None);
    assert_eq!(dev_peer.received_count(), 0);
    assert_eq!(sandbox_peer.received_count(), 1);
    assert_eq!(broker.echo_suppressed_count(), 1);

    // 2. Even if owner_token is lost by a clipboard manager, matching content digest suppresses echo.
    backend.simulate_external_host_copy(vec!["text/plain".into()], Some(digest));
    assert_eq!(dev_peer.received_count(), 0);
    assert_eq!(sandbox_peer.received_count(), 2);
    assert_eq!(broker.echo_suppressed_count(), 2);

    // 3. Genuine external host copy with a fresh digest reaches both sessions.
    backend.simulate_external_host_copy(vec!["image/png".into()], Some([0x99; 32]));
    assert_eq!(dev_peer.received_count(), 1);
    assert_eq!(sandbox_peer.received_count(), 3);
    assert_eq!(dev_peer.received_offers()[0].mimes, vec!["image/png".to_owned()]);

    // 4. Switching all sessions away from HostToGuest parks host observation automatically.
    dev.set_clipboard(ShareDirection::GuestToHost);
    assert!(broker.is_observing_host(), "sandbox still allows HostToGuest");
    sandbox.set_clipboard(ShareDirection::Disabled);
    assert!(!broker.is_observing_host(), "zero sessions allow HostToGuest -> idle");

    sandbox.set_clipboard(ShareDirection::HostToGuest);
    assert!(broker.is_observing_host(), "re-enabling HostToGuest wakes observation");
}

#[cfg(target_os = "linux")]
#[test]
fn wayland_data_control_prefers_ext_and_falls_back_to_zwlr_over_unix_socket() {
    use hextk_transfer::wayland_data_control::{
        DATA_CONTROL_DEVICE_EVENT_DATA_OFFER, DATA_CONTROL_DEVICE_EVENT_SELECTION,
        DATA_CONTROL_DEVICE_SET_SELECTION, DATA_CONTROL_MANAGER_CREATE_SOURCE,
        DATA_CONTROL_OFFER_EVENT_OFFER, DATA_CONTROL_SOURCE_DESTROY, DATA_CONTROL_SOURCE_OFFER,
        DataControlProtocol, EXT_DATA_CONTROL_MANAGER_INTERFACE, WL_CALLBACK_EVENT_DONE,
        WL_DISPLAY_GET_REGISTRY_OPCODE, WL_DISPLAY_OBJECT_ID, WL_DISPLAY_SYNC_OPCODE,
        WL_REGISTRY_EVENT_GLOBAL, WL_SEAT_INTERFACE, WaylandDataControlBackend,
        ZWLR_DATA_CONTROL_MANAGER_INTERFACE, encode_wl_message, encode_wl_string, read_wl_message,
    };
    use std::io::Write;
    use std::os::unix::net::UnixStream;

    fn send_global(
        server: &mut UnixStream,
        registry_id: u32,
        name: u32,
        iface: &str,
        version: u32,
    ) -> ToolkitResult<()> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&name.to_ne_bytes());
        payload.extend_from_slice(&encode_wl_string(iface)?);
        payload.extend_from_slice(&version.to_ne_bytes());
        let frame = encode_wl_message(registry_id, WL_REGISTRY_EVENT_GLOBAL, &payload)?;
        server
            .write_all(&frame)
            .map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("{e}")))
    }

    // Case A: Compositor advertises both ext and zwlr -> prefers ext_data_control_manager_v1.
    let (client_a, mut server_a) = UnixStream::pair().expect("unix pair A");
    let _ = server_a.set_read_timeout(Some(Duration::from_secs(2)));
    let recorded_ops = Arc::new(Mutex::new(Vec::<(u32, u16, Vec<u8>)>::new()));
    let ops_clone = recorded_ops.clone();

    let server_a_thread = std::thread::spawn(move || {
        let m1 = read_wl_message(&mut server_a).unwrap().unwrap();
        assert_eq!((m1.object_id, m1.opcode), (WL_DISPLAY_OBJECT_ID, WL_DISPLAY_GET_REGISTRY_OPCODE));
        let registry_id = u32::from_ne_bytes(m1.payload[0..4].try_into().unwrap());

        let m2 = read_wl_message(&mut server_a).unwrap().unwrap();
        assert_eq!((m2.object_id, m2.opcode), (WL_DISPLAY_OBJECT_ID, WL_DISPLAY_SYNC_OPCODE));
        let cb_id = u32::from_ne_bytes(m2.payload[0..4].try_into().unwrap());

        send_global(&mut server_a, registry_id, 1, WL_SEAT_INTERFACE, 5).unwrap();
        send_global(&mut server_a, registry_id, 2, ZWLR_DATA_CONTROL_MANAGER_INTERFACE, 2).unwrap();
        send_global(&mut server_a, registry_id, 3, EXT_DATA_CONTROL_MANAGER_INTERFACE, 1).unwrap();
        let done = encode_wl_message(cb_id, WL_CALLBACK_EVENT_DONE, &0u32.to_ne_bytes()).unwrap();
        server_a.write_all(&done).unwrap();

        let _ = server_a.set_read_timeout(Some(Duration::from_millis(50)));
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match read_wl_message(&mut server_a) {
                Ok(Some(msg)) => {
                    ops_clone
                        .lock()
                        .unwrap()
                        .push((msg.object_id, msg.opcode, msg.payload));
                }
                Ok(None) => {
                    if ops_clone.lock().unwrap().iter().any(|(_, op, p)| {
                        *op == DATA_CONTROL_DEVICE_SET_SELECTION && p == &0u32.to_ne_bytes()
                    }) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let backend_a = Arc::new(WaylandDataControlBackend::connect_stream(client_a).expect("connect A"));
    assert_eq!(backend_a.protocol(), DataControlProtocol::ExtDataControlV1);
    assert_eq!(backend_a.backend_name(), EXT_DATA_CONTROL_MANAGER_INTERFACE);

    let broker_a = SelectionBroker::new(backend_a.clone());
    let dev_peer = RecordingPeer::new("dev", b"wayland-payload");
    let dev = broker_a.create_session("dev", dev_peer, SharingPolicy::bidirectional());

    broker_a
        .publish_peer_offer(
            dev.id(),
            ClipboardOffer::new(dev.next_epoch(), vec!["text/plain;charset=utf-8".into()]),
        )
        .expect("wl publish");

    // Revoking dev withdraws the Wayland selection in < 2 ms and parks the worker with zero wakeups.
    let t0 = Instant::now();
    dev.set_enabled(false);
    let elapsed = t0.elapsed();
    assert!(elapsed < Duration::from_millis(2), "wl revoke took {elapsed:?}");
    assert!(broker_a.active_offer_token().is_none());
    assert!(!broker_a.is_observing_host());

    server_a_thread.join().expect("server A join");
    let ops = recorded_ops.lock().unwrap();
    assert!(ops.iter().any(|(_, op, _)| *op == DATA_CONTROL_MANAGER_CREATE_SOURCE));
    assert!(ops.iter().any(|(_, op, _)| *op == DATA_CONTROL_SOURCE_OFFER));
    assert!(ops.iter().any(|(_, op, p)| {
        *op == DATA_CONTROL_DEVICE_SET_SELECTION && p == &0u32.to_ne_bytes()
    }));
    assert!(ops.iter().any(|(_, op, _)| *op == DATA_CONTROL_SOURCE_DESTROY));

    // Verify zero background wakeups once parked idle.
    std::thread::sleep(Duration::from_millis(40));
    let wakes_before = backend_a.worker_wake_count();
    std::thread::sleep(Duration::from_millis(80));
    let wakes_after = backend_a.worker_wake_count();
    assert_eq!(
        wakes_before, wakes_after,
        "idle Wayland backend woke up without work ({wakes_before} -> {wakes_after})"
    );
    drop(broker_a);
    drop(backend_a);

    // Case B: Compositor advertises only zwlr_data_control_manager_v1 (v2) -> fallback & receive offer.
    let (client_b, mut server_b) = UnixStream::pair().expect("unix pair B");
    let _ = server_b.set_read_timeout(Some(Duration::from_secs(2)));

    let server_b_thread = std::thread::spawn(move || {
        let m1 = read_wl_message(&mut server_b).unwrap().unwrap();
        let registry_id = u32::from_ne_bytes(m1.payload[0..4].try_into().unwrap());
        let m2 = read_wl_message(&mut server_b).unwrap().unwrap();
        let cb_id = u32::from_ne_bytes(m2.payload[0..4].try_into().unwrap());

        send_global(&mut server_b, registry_id, 1, WL_SEAT_INTERFACE, 3).unwrap();
        send_global(&mut server_b, registry_id, 2, ZWLR_DATA_CONTROL_MANAGER_INTERFACE, 2).unwrap();
        let done = encode_wl_message(cb_id, WL_CALLBACK_EVENT_DONE, &0u32.to_ne_bytes()).unwrap();
        server_b.write_all(&done).unwrap();

        // Drain the 3 bind/get_device requests from handshake.
        for _ in 0..3 {
            let _ = read_wl_message(&mut server_b).unwrap();
        }
        // Push a synthetic host selection offer (device_id = 6, offer_id = 0xFF000001).
        let device_id = 6u32;
        let offer_id = 0xFF00_0001u32;
        let f1 = encode_wl_message(device_id, DATA_CONTROL_DEVICE_EVENT_DATA_OFFER, &offer_id.to_ne_bytes()).unwrap();
        let mime_payload = encode_wl_string("text/plain;charset=utf-8").unwrap();
        let f2 = encode_wl_message(offer_id, DATA_CONTROL_OFFER_EVENT_OFFER, &mime_payload).unwrap();
        let f3 = encode_wl_message(device_id, DATA_CONTROL_DEVICE_EVENT_SELECTION, &offer_id.to_ne_bytes()).unwrap();
        server_b.write_all(&f1).unwrap();
        server_b.write_all(&f2).unwrap();
        server_b.write_all(&f3).unwrap();
        std::thread::sleep(Duration::from_millis(120));
    });

    let backend_b = Arc::new(WaylandDataControlBackend::connect_stream(client_b).expect("connect B"));
    assert_eq!(backend_b.protocol(), DataControlProtocol::ZwlrDataControlV1);
    let broker_b = SelectionBroker::new(backend_b.clone());
    let sandbox_peer = RecordingPeer::new("sandbox", b"");
    let _sandbox = broker_b.create_session(
        "sandbox",
        sandbox_peer.clone(),
        SharingPolicy::host_to_guest_only(),
    );

    let wait_until = Instant::now() + Duration::from_secs(1);
    while sandbox_peer.received_count() == 0 && Instant::now() < wait_until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(sandbox_peer.received_count(), 1);
    assert_eq!(
        sandbox_peer.received_offers()[0].mimes,
        vec!["text/plain;charset=utf-8".to_owned()]
    );
    server_b_thread.join().expect("server B join");
}

#[test]
fn per_vm_clipboard_toggle_preserves_direction_and_isolates_other_vms() {
    let backend = Arc::new(MemorySelectionBackend::new());
    let broker = SelectionBroker::new(backend);

    let vm_a_peer = RecordingPeer::new("vm-a", b"secret-a");
    let vm_b_peer = RecordingPeer::new("vm-b", b"secret-b");
    let vm_a = broker.create_session("vm-a", vm_a_peer, SharingPolicy::bidirectional());
    let vm_b = broker.create_session(
        "vm-b",
        vm_b_peer,
        SharingPolicy::bidirectional().with_clipboard(ShareDirection::HostToGuest),
    );

    assert_eq!(broker.session_by_name("vm-a").map(|s| s.id()), Some(vm_a.id()));
    assert_eq!(broker.is_session_clipboard_enabled(vm_a.id()), Some(true));
    assert_eq!(broker.session_clipboard_direction(vm_b.id()), Some(ShareDirection::HostToGuest));

    broker
        .publish_peer_offer(
            vm_a.id(),
            ClipboardOffer::new(vm_a.next_epoch(), vec!["text/plain;charset=utf-8".into()]),
        )
        .expect("vm-a publish");
    assert_eq!(broker.active_host_owner(), Some(vm_a.id()));

    // Toggle clipboard OFF only for vm-a: withdraws vm-a host offer while leaving vm-b enabled.
    assert_eq!(broker.toggle_session_clipboard(vm_a.id()), Some(false));
    assert_eq!(broker.is_session_clipboard_enabled(vm_a.id()), Some(false));
    assert_eq!(broker.is_session_clipboard_enabled(vm_b.id()), Some(true));
    assert!(broker.active_host_owner().is_none());

    // Toggle vm-b OFF then back ON: remembers HostToGuest instead of resetting to Bidirectional.
    assert_eq!(broker.toggle_session_clipboard(vm_b.id()), Some(false));
    assert_eq!(broker.session_clipboard_direction(vm_b.id()), Some(ShareDirection::Disabled));
    assert_eq!(broker.toggle_session_clipboard(vm_b.id()), Some(true));
    assert_eq!(broker.session_clipboard_direction(vm_b.id()), Some(ShareDirection::HostToGuest));

    // Toggle vm-a back ON: restores Bidirectional cleanly.
    assert!(broker.set_session_clipboard_enabled(vm_a.id(), true));
    assert_eq!(broker.session_clipboard_direction(vm_a.id()), Some(ShareDirection::Bidirectional));

    // Global clipboard switch gates all VMs without losing per-VM directions.
    broker.set_global_clipboard_enabled(false);
    assert_eq!(broker.is_session_clipboard_enabled(vm_a.id()), Some(false));
    assert_eq!(broker.is_session_clipboard_enabled(vm_b.id()), Some(false));
    broker.set_global_clipboard_enabled(true);
    assert_eq!(broker.session_clipboard_direction(vm_a.id()), Some(ShareDirection::Bidirectional));
    assert_eq!(broker.session_clipboard_direction(vm_b.id()), Some(ShareDirection::HostToGuest));
}
