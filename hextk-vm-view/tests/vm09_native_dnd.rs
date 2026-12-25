//! Module: hextk_vm_view.tests.vm09_native_dnd
//! Purpose: Integration tests for VM09 native wl_surface and XDND v5 bidirectional DnD.
//! Created: 2026-12-25
//! Architecture: Verifies incoming Host -> Peer lazy file/MIME drops, outbound Peer -> Host
//! drags with ghost thumbnails and TransferPortal, and live policy revocation without recreate.

#![deny(unsafe_code)]

use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions, gdk_actions_to_wayland};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use hextk_transfer::{
    ClipboardOffer, FusePortalConfig, HostRangeReader, MIME_GNOME_COPIED_FILES, MIME_IMAGE_PNG,
    MIME_TEXT_PLAIN, MIME_TEXT_URI_LIST, MIME_XDG_FILE_TRANSFER, MemoryXdgFileTransferPortal,
    OfferEpoch, PolicyRevocation, RemoteStreamSource, SessionHub, SharingPolicy, TransferEntry,
    TransferEntryId, TransferEntryKind, TransferManifest, TransferPeer, TransferPortal,
    XdgPortalTransport, XdgTransferOptions, encode_uri_list, regular_file_entry,
};
use hextk_vm_view::dnd_bridge::{
    DndDropFeedback, DndProtocolKind, DropStreamOpener, IncomingDragEnter, IncomingDragMotion,
    IncomingDropOutcome, IncomingMimeDrop, MemoryDndBackend, NativeSurfaceHandle,
    OutboundDragGhost, OutboundDragPayload, OutboundDragRequest, SurfaceDndBridge,
    WaylandDndWireOp, XDND_PROTOCOL_VERSION, XdndActionAtoms, XdndV5Message,
};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const TEST_WL_SURFACE_ID: u32 = 42;
const TEST_X11_WINDOW_ID: u32 = 0x0040_0007;
const TEST_X11_SOURCE_WINDOW: u32 = 0x0020_0003;
const TEST_ENTER_SERIAL: u32 = 7001;
const TEST_BUTTON_SERIAL: u32 = 9001;
const TEST_GHOST_WIDTH: u32 = 4;
const TEST_GHOST_HEIGHT: u32 = 4;
const TEST_GHOST_HOTSPOT_X: i32 = 2;
const TEST_GHOST_HOTSPOT_Y: i32 = 2;

struct RecordingPeer {
    name: String,
    host_clipboards: Mutex<Vec<ClipboardOffer>>,
    host_file_readers: Mutex<Vec<Arc<dyn HostRangeReader>>>,
    revoked_epochs: Mutex<Vec<OfferEpoch>>,
    aborts: Mutex<Vec<PolicyRevocation>>,
}

impl RecordingPeer {
    fn new(name: &str) -> Arc<Self> {
        Arc::new(Self {
            name: name.to_owned(),
            host_clipboards: Mutex::new(Vec::new()),
            host_file_readers: Mutex::new(Vec::new()),
            revoked_epochs: Mutex::new(Vec::new()),
            aborts: Mutex::new(Vec::new()),
        })
    }

    fn clipboard_offers(&self) -> Vec<ClipboardOffer> {
        self.host_clipboards.lock().unwrap().clone()
    }

    fn host_file_reader_count(&self) -> usize {
        self.host_file_readers.lock().unwrap().len()
    }
}

impl TransferPeer for RecordingPeer {
    fn peer_name(&self) -> &str {
        &self.name
    }

    fn advertise_host_clipboard(&self, offer: ClipboardOffer) -> ToolkitResult<()> {
        self.host_clipboards.lock().unwrap().push(offer);
        Ok(())
    }

    fn clear_host_clipboard(&self) -> ToolkitResult<()> {
        Ok(())
    }

    fn open_peer_clipboard_stream(
        &self,
        _epoch: OfferEpoch,
        _mime: &str,
    ) -> ToolkitResult<Box<dyn Read + Send>> {
        Err(ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::Unavailable,
            "test peer: no clipboard stream",
        ))
    }

    fn advertise_host_files(&self, reader: Arc<dyn HostRangeReader>) -> ToolkitResult<()> {
        self.host_file_readers.lock().unwrap().push(reader);
        Ok(())
    }

    fn revoke_host_files(&self, epoch: OfferEpoch) -> ToolkitResult<()> {
        self.revoked_epochs.lock().unwrap().push(epoch);
        Ok(())
    }

    fn abort_active_transfers(&self, revocation: PolicyRevocation) {
        self.aborts.lock().unwrap().push(revocation);
    }
}

struct CountingRemoteSource {
    manifest: TransferManifest,
    payloads: HashMap<TransferEntryId, Vec<u8>>,
    read_calls: AtomicU64,
    bytes_read: AtomicU64,
}

impl CountingRemoteSource {
    fn single_file(epoch: OfferEpoch, name: &str, data: Vec<u8>) -> Arc<Self> {
        let id = TransferEntryId(1);
        let entry = regular_file_entry(id.0, name, data.len() as u64);
        let manifest = TransferManifest::new(epoch, vec![entry]);
        let mut payloads = HashMap::new();
        payloads.insert(id, data);
        Arc::new(Self {
            manifest,
            payloads,
            read_calls: AtomicU64::new(0),
            bytes_read: AtomicU64::new(0),
        })
    }

    fn read_calls(&self) -> u64 {
        self.read_calls.load(Ordering::Acquire)
    }

    fn bytes_read(&self) -> u64 {
        self.bytes_read.load(Ordering::Acquire)
    }
}

impl RemoteStreamSource for CountingRemoteSource {
    fn manifest(&self, _epoch: OfferEpoch) -> ToolkitResult<TransferManifest> {
        Ok(self.manifest.clone())
    }

    fn read_range(
        &self,
        _epoch: OfferEpoch,
        entry: TransferEntryId,
        offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize> {
        self.read_calls.fetch_add(1, Ordering::Relaxed);
        let data = self.payloads.get(&entry).ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Io, ErrorKind::NotFound, "missing entry")
        })?;
        let start = usize::try_from(offset).unwrap_or(data.len());
        if start >= data.len() || buf.is_empty() {
            return Ok(0);
        }
        let n = (data.len() - start).min(buf.len());
        buf[..n].copy_from_slice(&data[start..start + n]);
        self.bytes_read.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

fn create_temp_file(tag: &str, contents: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "hextk_vm09_{tag}_{}_{:?}.bin",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, contents).expect("write test temp file");
    path
}

fn static_stream_opener(
    mime_expected: &'static str,
    bytes: Vec<u8>,
    open_counter: Arc<AtomicU64>,
) -> DropStreamOpener {
    Arc::new(move |mime: &str| {
        open_counter.fetch_add(1, Ordering::Relaxed);
        if mime != mime_expected {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Unsupported,
                "unexpected mime requested",
            ));
        }
        Ok(Box::new(Cursor::new(bytes.clone())) as Box<dyn Read + Send>)
    })
}

fn build_fuse_req(opcode: u32, unique: u64, nodeid: u64, body: &[u8]) -> Vec<u8> {
    let total = (hextk_transfer::fuse_fs::FUSE_IN_HEADER_BYTES + body.len()) as u32;
    let mut pkt = Vec::with_capacity(total as usize);
    pkt.extend_from_slice(&total.to_le_bytes());
    pkt.extend_from_slice(&opcode.to_le_bytes());
    pkt.extend_from_slice(&unique.to_le_bytes());
    pkt.extend_from_slice(&nodeid.to_le_bytes());
    pkt.extend_from_slice(&0u32.to_le_bytes());
    pkt.extend_from_slice(&0u32.to_le_bytes());
    pkt.extend_from_slice(&0u32.to_le_bytes());
    pkt.extend_from_slice(&0u32.to_le_bytes());
    pkt.extend_from_slice(body);
    pkt
}

fn fuse_reply_errno(reply: &[u8]) -> i32 {
    i32::from_le_bytes(reply[4..8].try_into().expect("errno"))
}

fn make_bridge(
    surface: NativeSurfaceHandle,
    backend: Arc<MemoryDndBackend>,
    policy: SharingPolicy,
) -> (
    SurfaceDndBridge,
    Arc<RecordingPeer>,
    Arc<MemoryXdgFileTransferPortal>,
) {
    let hub = SessionHub::new(SharingPolicy::bidirectional());
    let peer = RecordingPeer::new("vm09-peer");
    let session = hub.create_session("vm09-guest", peer.clone(), policy);
    let xdg_portal = Arc::new(MemoryXdgFileTransferPortal::new());
    let portal = TransferPortal::new(
        session.clone(),
        xdg_portal.clone(),
        FusePortalConfig::default(),
    );
    let bridge = SurfaceDndBridge::new(surface, session, portal, xdg_portal.clone(), backend)
        .expect("construct SurfaceDndBridge");
    (bridge, peer, xdg_portal)
}

#[test]
fn incoming_host_to_peer_file_and_image_drop_wayland_and_xdnd_v5() {
    // Part A: Wayland wl_data_device incoming file drop + live action negotiation + lazy reader.
    let wl_backend = Arc::new(MemoryDndBackend::wayland());
    let (wl_bridge, wl_peer, _wl_xdg) = make_bridge(
        NativeSurfaceHandle::WaylandSurface {
            wl_surface_id: TEST_WL_SURFACE_ID,
        },
        wl_backend.clone(),
        SharingPolicy::bidirectional(),
    );

    let file_contents = b"HEXTK-VM09-LAZY-HOST-DROP-PAYLOAD-1234567890";
    let temp_file = create_temp_file("wl_file", file_contents);
    let uri_list = encode_uri_list(std::slice::from_ref(&temp_file));

    let enter_fb = wl_bridge
        .on_drag_enter(IncomingDragEnter {
            protocol: DndProtocolKind::WaylandDataDevice,
            serial: TEST_ENTER_SERIAL,
            source_window: None,
            x: 120.0,
            y: 80.0,
            mimes: vec![MIME_TEXT_URI_LIST.to_owned(), MIME_TEXT_PLAIN.to_owned()],
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move]),
            preferred_action: Some(GdkDragAction::Copy),
        })
        .expect("wayland drag enter");
    assert_eq!(
        enter_fb,
        DndDropFeedback {
            accepted: true,
            preferred_action: Some(GdkDragAction::Copy),
            accepted_mime: Some(MIME_TEXT_URI_LIST.to_owned()),
        }
    );

    let move_fb = wl_bridge
        .on_drag_motion(IncomingDragMotion {
            x: 200.0,
            y: 160.0,
            timestamp_ms: 15,
            suggested_action: Some(GdkDragAction::Move),
        })
        .expect("wayland drag motion move");
    assert_eq!(move_fb.preferred_action, Some(GdkDragAction::Move));
    assert!(move_fb.accepted);

    // Requesting an unadvertised action falls back to the highest-priority allowed action (Copy).
    let fallback_fb = wl_bridge
        .on_drag_motion(IncomingDragMotion {
            x: 210.0,
            y: 165.0,
            timestamp_ms: 20,
            suggested_action: Some(GdkDragAction::Link),
        })
        .expect("wayland drag motion fallback");
    assert_eq!(fallback_fb.preferred_action, Some(GdkDragAction::Copy));

    let uri_opens = Arc::new(AtomicU64::new(0));
    let drop_outcome = wl_bridge
        .on_drag_drop(static_stream_opener(
            MIME_TEXT_URI_LIST,
            uri_list,
            uri_opens.clone(),
        ))
        .expect("wayland file drop");
    assert_eq!(uri_opens.load(Ordering::Acquire), 1);

    match drop_outcome {
        IncomingDropOutcome::FilesExported {
            mime,
            action,
            reader,
            handle,
        } => {
            assert_eq!(mime, MIME_TEXT_URI_LIST);
            assert_eq!(action, GdkDragAction::Copy);
            assert_eq!(wl_peer.host_file_reader_count(), 1);
            // Zero disk reads and zero open FDs until the peer actually pulls a byte range.
            assert_eq!(reader.bytes_read_from_disk(), 0);
            assert_eq!(reader.disk_read_calls(), 0);
            assert_eq!(reader.open_fd_count(), 0);

            let manifest = reader.stat_manifest().expect("stat manifest");
            assert_eq!(manifest.file_count(), 1);
            assert_eq!(manifest.total_bytes, file_contents.len() as u64);
            assert_eq!(reader.bytes_read_from_disk(), 0);

            let entry_id = manifest.entries[0].id;
            let mut pulled = vec![0u8; file_contents.len()];
            let n = reader
                .read_range(entry_id, 0, &mut pulled)
                .expect("lazy peer pull");
            assert_eq!(n, file_contents.len());
            assert_eq!(&pulled[..n], file_contents);
            assert_eq!(reader.bytes_read_from_disk(), file_contents.len() as u64);
            assert_eq!(handle.progress().bytes_transferred, file_contents.len() as u64);
        }
        other => panic!(
            "expected FilesExported outcome, got non-file variant: {:?}",
            matches!(other, IncomingDropOutcome::MimeDelivered { .. })
        ),
    }

    let wl_ops = wl_backend.wayland_ops();
    assert!(wl_ops.contains(&WaylandDndWireOp::DataOfferAccept {
        serial: TEST_ENTER_SERIAL,
        mime: Some(MIME_TEXT_URI_LIST.to_owned()),
    }));
    assert!(wl_ops.contains(&WaylandDndWireOp::DataOfferFinish));

    // Part B: Wayland incoming image/png drop delivered lazily to callback (0 reads until pulled).
    let captured_drop: Arc<Mutex<Option<IncomingMimeDrop>>> = Arc::new(Mutex::new(None));
    let capture_slot = captured_drop.clone();
    wl_bridge.set_mime_drop_handler(Some(Arc::new(move |drop_ev| {
        *capture_slot.lock().unwrap() = Some(drop_ev);
        Ok(())
    })));

    let img_fb = wl_bridge
        .on_drag_enter(IncomingDragEnter {
            protocol: DndProtocolKind::WaylandDataDevice,
            serial: TEST_ENTER_SERIAL + 1,
            source_window: None,
            x: 32.0,
            y: 48.0,
            mimes: vec![MIME_IMAGE_PNG.to_owned()],
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            preferred_action: None,
        })
        .expect("wayland image enter");
    assert_eq!(img_fb.accepted_mime.as_deref(), Some(MIME_IMAGE_PNG));

    let png_bytes = b"\x89PNG\r\n\x1a\nMOCK-PNG-PAYLOAD".to_vec();
    let img_opens = Arc::new(AtomicU64::new(0));
    let img_outcome = wl_bridge
        .on_drag_drop(static_stream_opener(
            MIME_IMAGE_PNG,
            png_bytes.clone(),
            img_opens.clone(),
        ))
        .expect("wayland image drop");
    // Stream was not eagerly opened during drop dispatch.
    assert_eq!(img_opens.load(Ordering::Acquire), 0);
    match img_outcome {
        IncomingDropOutcome::MimeDelivered {
            mime,
            delivered_to_handler,
            forwarded_to_peer_clipboard,
            ..
        } => {
            assert_eq!(mime, MIME_IMAGE_PNG);
            assert!(delivered_to_handler);
            assert!(!forwarded_to_peer_clipboard);
        }
        _ => panic!("expected MimeDelivered for image/png"),
    }
    let received_drop = captured_drop.lock().unwrap().take().expect("captured image drop");
    let mut reader = (received_drop.open_stream)(MIME_IMAGE_PNG).expect("open image stream");
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf).expect("read png bytes");
    assert_eq!(buf, png_bytes);
    assert_eq!(img_opens.load(Ordering::Acquire), 1);

    // Part C: X11 XDND v5 wire roundtrip + portal file drop + TransferPeer fallback for image/png.
    let atoms = XdndActionAtoms::default();
    let sample_messages = [
        XdndV5Message::Enter {
            source_window: TEST_X11_SOURCE_WINDOW,
            version: XDND_PROTOCOL_VERSION,
            more_than_three_types: true,
            inline_type_atoms: [11, 22, 33],
        },
        XdndV5Message::Position {
            source_window: TEST_X11_SOURCE_WINDOW,
            root_x: -12,
            root_y: 640,
            timestamp: 12345,
            action_atom: atoms.copy,
        },
        XdndV5Message::Status {
            target_window: TEST_X11_WINDOW_ID,
            accepted: true,
            wants_position: true,
            rect_x: 10,
            rect_y: 20,
            rect_width: 300,
            rect_height: 200,
            action_atom: atoms.move_action,
        },
        XdndV5Message::Leave {
            source_window: TEST_X11_SOURCE_WINDOW,
        },
        XdndV5Message::Drop {
            source_window: TEST_X11_SOURCE_WINDOW,
            timestamp: 99999,
        },
        XdndV5Message::Finished {
            target_window: TEST_X11_WINDOW_ID,
            accepted: true,
            action_atom: atoms.copy,
        },
    ];
    for msg in sample_messages {
        let words = msg.to_client_message_words();
        let decoded = XdndV5Message::from_client_message_words(msg.message_type_name(), words)
            .expect("decode XDND v5 wire message");
        assert_eq!(decoded, msg);
    }

    let x11_backend = Arc::new(MemoryDndBackend::x11_xdnd());
    let (x11_bridge, x11_peer, x11_xdg) = make_bridge(
        NativeSurfaceHandle::X11Window {
            window_id: TEST_X11_WINDOW_ID,
        },
        x11_backend.clone(),
        SharingPolicy::bidirectional(),
    );

    let portal_key = x11_xdg
        .start_transfer(XdgTransferOptions::default())
        .expect("start portal xfer");
    x11_xdg
        .add_files(&portal_key, std::slice::from_ref(&temp_file))
        .expect("add file to portal");

    let x11_enter = x11_bridge
        .on_drag_enter(IncomingDragEnter {
            protocol: DndProtocolKind::X11XdndV5,
            serial: 1,
            source_window: Some(TEST_X11_SOURCE_WINDOW),
            x: 50.0,
            y: 60.0,
            mimes: vec![MIME_XDG_FILE_TRANSFER.to_owned()],
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            preferred_action: Some(GdkDragAction::Copy),
        })
        .expect("x11 drag enter");
    assert!(x11_enter.accepted);
    assert_eq!(x11_enter.accepted_mime.as_deref(), Some(MIME_XDG_FILE_TRANSFER));

    let x11_portal_opens = Arc::new(AtomicU64::new(0));
    let x11_drop = x11_bridge
        .on_drag_drop(static_stream_opener(
            MIME_XDG_FILE_TRANSFER,
            portal_key.as_mime_bytes(),
            x11_portal_opens,
        ))
        .expect("x11 portal file drop");
    match x11_drop {
        IncomingDropOutcome::FilesExported { reader, .. } => {
            assert_eq!(reader.bytes_read_from_disk(), 0);
            assert_eq!(reader.disk_read_calls(), 0);
            let manifest = reader.stat_manifest().expect("x11 stat");
            let mut out = vec![0u8; file_contents.len()];
            let n = reader
                .read_range(manifest.entries[0].id, 0, &mut out)
                .expect("x11 lazy pull");
            assert_eq!(&out[..n], file_contents);
        }
        _ => panic!("expected FilesExported for x11 portal drop"),
    }

    // X11 image/png drop with no custom handler falls back lazily to TransferPeer clipboard offer.
    let x11_img_enter = x11_bridge
        .on_drag_enter(IncomingDragEnter {
            protocol: DndProtocolKind::X11XdndV5,
            serial: 2,
            source_window: Some(TEST_X11_SOURCE_WINDOW),
            x: 64.0,
            y: 64.0,
            mimes: vec![MIME_IMAGE_PNG.to_owned()],
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            preferred_action: Some(GdkDragAction::Copy),
        })
        .expect("x11 image enter");
    assert!(x11_img_enter.accepted);

    let x11_img_opens = Arc::new(AtomicU64::new(0));
    let x11_img_drop = x11_bridge
        .on_drag_drop(static_stream_opener(
            MIME_IMAGE_PNG,
            png_bytes,
            x11_img_opens.clone(),
        ))
        .expect("x11 image drop");
    assert_eq!(x11_img_opens.load(Ordering::Acquire), 0);
    match x11_img_drop {
        IncomingDropOutcome::MimeDelivered {
            delivered_to_handler,
            forwarded_to_peer_clipboard,
            ..
        } => {
            assert!(!delivered_to_handler);
            assert!(forwarded_to_peer_clipboard);
        }
        _ => panic!("expected MimeDelivered for x11 image drop"),
    }
    assert_eq!(x11_peer.clipboard_offers().len(), 1);
    assert_eq!(x11_peer.clipboard_offers()[0].mimes, vec![MIME_IMAGE_PNG]);

    let x11_msgs = x11_backend.xdnd_messages();
    assert!(x11_msgs.iter().any(|m| matches!(
        m,
        XdndV5Message::Status {
            target_window,
            accepted: true,
            ..
        } if *target_window == TEST_X11_WINDOW_ID
    )));
    assert!(x11_msgs.iter().any(|m| matches!(
        m,
        XdndV5Message::Finished {
            target_window,
            accepted: true,
            ..
        } if *target_window == TEST_X11_WINDOW_ID
    )));

    let _ = std::fs::remove_file(&temp_file);
}

#[test]
fn outbound_peer_to_host_drag_with_serial_ghost_thumbnail_and_lazy_portal() {
    let backend = Arc::new(MemoryDndBackend::wayland());
    let (bridge, _peer, xdg_portal) = make_bridge(
        NativeSurfaceHandle::WaylandSurface {
            wl_surface_id: TEST_WL_SURFACE_ID,
        },
        backend.clone(),
        SharingPolicy::bidirectional(),
    );

    let peer_bytes = b"REMOTE-VM-ASSET-BYTES-NEVER-READ-ON-DRAG-START".to_vec();
    let source = CountingRemoteSource::single_file(OfferEpoch(1), "render.png", peer_bytes.clone());
    let manifest = source.manifest(OfferEpoch(1)).expect("manifest");

    // Ghost thumbnail byte-length validation rejects malformed RGBA8 buffers.
    assert!(
        OutboundDragGhost::new(TEST_GHOST_WIDTH, TEST_GHOST_HEIGHT, 0, 0, vec![0u8; 7]).is_err()
    );
    assert!(OutboundDragGhost::new(0, 4, 0, 0, Vec::new()).is_err());

    let rgba_len = (TEST_GHOST_WIDTH * TEST_GHOST_HEIGHT * 4) as usize;
    let ghost = OutboundDragGhost::new(
        TEST_GHOST_WIDTH,
        TEST_GHOST_HEIGHT,
        TEST_GHOST_HOTSPOT_X,
        TEST_GHOST_HOTSPOT_Y,
        vec![0xCCu8; rgba_len],
    )
    .expect("valid ghost thumbnail");

    // Outbound drag MUST fail without a non-zero button-press serial.
    let no_serial_err = bridge
        .start_outbound_drag(OutboundDragRequest {
            trigger_serial: None,
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            ghost: Some(ghost.clone()),
            payload: OutboundDragPayload::FileManifest {
                manifest: manifest.clone(),
                source: source.clone(),
            },
        })
        .expect_err("zero button serial must be rejected");
    assert_eq!(no_serial_err.kind(), ErrorKind::InvalidArgument);
    assert_eq!(source.read_calls(), 0);
    assert!(backend.active_outbound_drag().is_none());

    // Record button-press serial on the viewer surface and launch the outbound drag.
    bridge.record_button_press_serial(TEST_BUTTON_SERIAL);
    assert_eq!(bridge.button_press_serial(), TEST_BUTTON_SERIAL);

    let allowed = GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move]);
    let started = bridge
        .start_outbound_drag(OutboundDragRequest {
            trigger_serial: None,
            allowed_actions: allowed,
            ghost: Some(ghost.clone()),
            payload: OutboundDragPayload::FileManifest {
                manifest,
                source: source.clone(),
            },
        })
        .expect("start outbound file manifest drag");

    assert_eq!(started.protocol, DndProtocolKind::WaylandDataDevice);
    assert_eq!(started.serial, TEST_BUTTON_SERIAL);
    assert_eq!(started.allowed_actions, allowed);
    assert!(started.has_ghost);
    assert_eq!(
        started.advertised_mimes,
        vec![
            MIME_TEXT_URI_LIST.to_owned(),
            MIME_GNOME_COPIED_FILES.to_owned(),
            MIME_XDG_FILE_TRANSFER.to_owned(),
        ]
    );
    // Zero peer byte reads on drag start.
    assert_eq!(source.read_calls(), 0);
    assert_eq!(source.bytes_read(), 0);

    let portal_offer = started.portal_offer.expect("portal file offer");
    assert!(xdg_portal.is_active(&portal_offer.xdg_portal_key));

    // Verify backend received StartDrag with ghost icon surface, serial, and allowed actions.
    let active_desc = backend
        .active_outbound_drag()
        .expect("active outbound drag on backend");
    assert_eq!(active_desc.serial, TEST_BUTTON_SERIAL);
    assert_eq!(active_desc.ghost.as_ref(), Some(&ghost));
    assert_eq!(active_desc.mimes, started.advertised_mimes);

    let ops = backend.wayland_ops();
    assert!(ops.iter().any(|op| matches!(
        op,
        WaylandDndWireOp::DataDeviceStartDrag {
            source_surface_id,
            icon_surface_id: Some(_),
            serial,
            dnd_actions,
            ..
        } if *source_surface_id == TEST_WL_SURFACE_ID
            && *serial == TEST_BUTTON_SERIAL
            && *dnd_actions == gdk_actions_to_wayland(allowed)
    )));

    // Pulling all 3 advertised desktop MIMEs returns metadata only (still 0 peer file reads).
    let uri_bytes = backend
        .open_outbound_mime(MIME_TEXT_URI_LIST)
        .expect("open text/uri-list");
    let gnome_bytes = backend
        .open_outbound_mime(MIME_GNOME_COPIED_FILES)
        .expect("open gnome-copied-files");
    let xdg_bytes = backend
        .open_outbound_mime(MIME_XDG_FILE_TRANSFER)
        .expect("open xdg filetransfer");
    assert_eq!(uri_bytes, portal_offer.uri_list);
    assert_eq!(gnome_bytes, portal_offer.gnome_copied_files);
    assert_eq!(xdg_bytes, portal_offer.xdg_portal_key.as_mime_bytes());
    assert_eq!(source.read_calls(), 0);

    // Host consumer reading from the FUSE3 virtual FS pulls lazily from the peer.
    let fuse = bridge.portal().fuse_fs();
    assert_eq!(fuse.active_epoch(), Some(OfferEpoch(1)));
    let lookup_rep = fuse
        .handle_fuse_packet(&build_fuse_req(
            hextk_transfer::fuse_fs::FUSE_LOOKUP,
            1,
            hextk_transfer::ROOT_INODE,
            b"render.png\0",
        ))
        .expect("lookup reply");
    assert_eq!(fuse_reply_errno(&lookup_rep), 0);
    let file_inode = u64::from_le_bytes(lookup_rep[16..24].try_into().expect("inode"));
    assert_eq!(source.read_calls(), 0);

    let open_rep = fuse
        .handle_fuse_packet(&build_fuse_req(
            hextk_transfer::fuse_fs::FUSE_OPEN,
            2,
            file_inode,
            &[],
        ))
        .expect("open reply");
    assert_eq!(fuse_reply_errno(&open_rep), 0);
    let fh = u64::from_le_bytes(open_rep[16..24].try_into().expect("fh"));
    assert_eq!(source.read_calls(), 0);

    let mut read_body = Vec::with_capacity(20);
    read_body.extend_from_slice(&fh.to_le_bytes());
    read_body.extend_from_slice(&0u64.to_le_bytes());
    read_body.extend_from_slice(&(peer_bytes.len() as u32).to_le_bytes());
    let read_rep = fuse
        .handle_fuse_packet(&build_fuse_req(
            hextk_transfer::fuse_fs::FUSE_READ,
            3,
            file_inode,
            &read_body,
        ))
        .expect("read reply");
    assert_eq!(fuse_reply_errno(&read_rep), 0);
    assert_eq!(&read_rep[hextk_transfer::fuse_fs::FUSE_OUT_HEADER_BYTES..], peer_bytes.as_slice());
    assert_eq!(source.read_calls(), 1);
    assert_eq!(source.bytes_read(), peer_bytes.len() as u64);

    let release_rep = fuse
        .handle_fuse_packet(&build_fuse_req(
            hextk_transfer::fuse_fs::FUSE_RELEASE,
            4,
            file_inode,
            &fh.to_le_bytes(),
        ))
        .expect("release reply");
    assert_eq!(fuse_reply_errno(&release_rep), 0);

    // Verify outbound plain MIME drag also works with an explicit trigger serial.
    let mime_reads = Arc::new(AtomicU64::new(0));
    let mime_reads_cb = mime_reads.clone();
    let mime_started = bridge
        .start_outbound_drag(OutboundDragRequest {
            trigger_serial: Some(TEST_BUTTON_SERIAL + 5),
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            ghost: None,
            payload: OutboundDragPayload::MimeOffers {
                mimes: vec![MIME_TEXT_PLAIN.to_owned()],
                open_stream: Arc::new(move |_| {
                    mime_reads_cb.fetch_add(1, Ordering::Relaxed);
                    Ok(Box::new(Cursor::new(b"hello-from-guest".to_vec())))
                }),
            },
        })
        .expect("start outbound plain mime drag");
    assert_eq!(mime_started.serial, TEST_BUTTON_SERIAL + 5);
    assert!(!mime_started.has_ghost);
    assert_eq!(mime_reads.load(Ordering::Acquire), 0);
    let pulled_text = backend
        .open_outbound_mime(MIME_TEXT_PLAIN)
        .expect("open plain mime");
    assert_eq!(pulled_text, b"hello-from-guest");
    assert_eq!(mime_reads.load(Ordering::Acquire), 1);
}

#[test]
fn runtime_policy_revocation_mid_drag_aborts_and_reenables_without_recreate() {
    let backend = Arc::new(MemoryDndBackend::wayland());
    let (bridge, _peer, xdg_portal) = make_bridge(
        NativeSurfaceHandle::WaylandSurface {
            wl_surface_id: TEST_WL_SURFACE_ID,
        },
        backend.clone(),
        SharingPolicy::bidirectional(),
    );

    let temp_file = create_temp_file("revoke", b"SENSITIVE-HOST-PAYLOAD");
    let uri_list = encode_uri_list(std::slice::from_ref(&temp_file));
    let remote_source =
        CountingRemoteSource::single_file(OfferEpoch(1), "secret.txt", b"GUEST-SECRET".to_vec());
    let manifest = TransferManifest::new(
        OfferEpoch(1),
        vec![TransferEntry {
            id: TransferEntryId(1),
            relative_path: "secret.txt".to_owned(),
            kind: TransferEntryKind::RegularFile,
            size_bytes: 12,
            mode: 0o644,
            mtime_secs: 1_700_000_000,
        }],
    );

    // Scenario A: session.set_dnd_enabled(false) mid-drag cancels both directions immediately.
    let fb = bridge
        .on_drag_enter(IncomingDragEnter {
            protocol: DndProtocolKind::WaylandDataDevice,
            serial: TEST_ENTER_SERIAL,
            source_window: None,
            x: 10.0,
            y: 10.0,
            mimes: vec![MIME_TEXT_URI_LIST.to_owned()],
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            preferred_action: Some(GdkDragAction::Copy),
        })
        .expect("enter before dnd revoke");
    assert!(fb.accepted);
    assert!(bridge.has_active_incoming_drag());

    bridge.record_button_press_serial(TEST_BUTTON_SERIAL);
    let out1 = bridge
        .start_outbound_drag(OutboundDragRequest {
            trigger_serial: None,
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            ghost: None,
            payload: OutboundDragPayload::FileManifest {
                manifest: manifest.clone(),
                source: remote_source.clone(),
            },
        })
        .expect("outbound drag before dnd revoke");
    let key1 = out1.portal_offer.expect("portal offer 1").xdg_portal_key;
    assert!(xdg_portal.is_active(&key1));
    assert_eq!(bridge.active_outbound_drag_id(), Some(out1.drag_id));

    // Toggle DnD off live without recreating the bridge or surface.
    bridge.session().set_dnd_enabled(false);

    assert!(!bridge.has_active_incoming_drag());
    assert_eq!(bridge.incoming_revocation_count(), 1);
    assert_eq!(bridge.active_outbound_drag_id(), None);
    assert_eq!(bridge.outbound_revocation_count(), 1);
    assert!(backend.cancelled_drag_ids().contains(&out1.drag_id));
    assert!(backend.active_outbound_drag().is_none());
    assert_eq!(bridge.portal().active_portal_key(), None);
    assert!(!xdg_portal.is_active(&key1));
    assert!(backend.wayland_ops().contains(&WaylandDndWireOp::DataSourceCancel {
        drag_id: out1.drag_id,
        serial: TEST_BUTTON_SERIAL,
    }));

    // Subsequent motion and drop are rejected with zero stream opens.
    let rejected_motion = bridge
        .on_drag_motion(IncomingDragMotion {
            x: 20.0,
            y: 20.0,
            timestamp_ms: 50,
            suggested_action: Some(GdkDragAction::Copy),
        })
        .expect("motion after dnd disable");
    assert_eq!(rejected_motion, DndDropFeedback::rejected());

    let blocked_opens = Arc::new(AtomicU64::new(0));
    let drop_err = bridge
        .on_drag_drop(static_stream_opener(
            MIME_TEXT_URI_LIST,
            uri_list.clone(),
            blocked_opens.clone(),
        ))
        .err()
        .expect("drop must be denied after set_dnd_enabled(false)");
    assert_eq!(drop_err.kind(), ErrorKind::PermissionDenied);
    assert_eq!(blocked_opens.load(Ordering::Acquire), 0);

    let out_denied = bridge
        .start_outbound_drag(OutboundDragRequest {
            trigger_serial: Some(TEST_BUTTON_SERIAL + 1),
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            ghost: None,
            payload: OutboundDragPayload::FileManifest {
                manifest: manifest.clone(),
                source: remote_source.clone(),
            },
        })
        .expect_err("outbound drag denied while dnd disabled");
    assert_eq!(out_denied.kind(), ErrorKind::PermissionDenied);

    // Re-enabling DnD on the exact same bridge restores both directions cleanly.
    bridge.session().set_dnd_enabled(true);

    let fb2 = bridge
        .on_drag_enter(IncomingDragEnter {
            protocol: DndProtocolKind::WaylandDataDevice,
            serial: TEST_ENTER_SERIAL + 2,
            source_window: None,
            x: 30.0,
            y: 30.0,
            mimes: vec![MIME_TEXT_URI_LIST.to_owned()],
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            preferred_action: Some(GdkDragAction::Copy),
        })
        .expect("enter after dnd re-enable");
    assert!(fb2.accepted);

    let out2 = bridge
        .start_outbound_drag(OutboundDragRequest {
            trigger_serial: Some(TEST_BUTTON_SERIAL + 2),
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            ghost: None,
            payload: OutboundDragPayload::FileManifest {
                manifest: manifest.clone(),
                source: remote_source.clone(),
            },
        })
        .expect("outbound drag after dnd re-enable");
    let key2 = out2.portal_offer.expect("portal offer 2").xdg_portal_key;
    assert!(xdg_portal.is_active(&key2));

    // Scenario B: Master session.set_enabled(false) mid-drag also cancels both directions.
    bridge.session().set_enabled(false);

    assert!(!bridge.has_active_incoming_drag());
    assert_eq!(bridge.incoming_revocation_count(), 2);
    assert_eq!(bridge.active_outbound_drag_id(), None);
    assert_eq!(bridge.outbound_revocation_count(), 2);
    assert!(backend.cancelled_drag_ids().contains(&out2.drag_id));
    assert!(!xdg_portal.is_active(&key2));
    assert_eq!(bridge.portal().active_portal_key(), None);

    let master_drop_err = bridge
        .on_drag_drop(static_stream_opener(
            MIME_TEXT_URI_LIST,
            uri_list.clone(),
            blocked_opens.clone(),
        ))
        .err()
        .expect("drop must be denied after set_enabled(false)");
    assert_eq!(master_drop_err.kind(), ErrorKind::PermissionDenied);
    assert_eq!(blocked_opens.load(Ordering::Acquire), 0);

    // Master re-enable restores incoming drop and outbound drag without recreating the surface.
    bridge.session().set_enabled(true);

    let fb3 = bridge
        .on_drag_enter(IncomingDragEnter {
            protocol: DndProtocolKind::WaylandDataDevice,
            serial: TEST_ENTER_SERIAL + 3,
            source_window: None,
            x: 40.0,
            y: 40.0,
            mimes: vec![MIME_TEXT_URI_LIST.to_owned()],
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            preferred_action: Some(GdkDragAction::Copy),
        })
        .expect("enter after master re-enable");
    assert!(fb3.accepted);

    let restored_opens = Arc::new(AtomicU64::new(0));
    let restored_drop = bridge
        .on_drag_drop(static_stream_opener(
            MIME_TEXT_URI_LIST,
            uri_list,
            restored_opens.clone(),
        ))
        .expect("drop succeeds after master re-enable");
    assert!(matches!(
        restored_drop,
        IncomingDropOutcome::FilesExported { .. }
    ));
    assert_eq!(restored_opens.load(Ordering::Acquire), 1);

    let out3 = bridge
        .start_outbound_drag(OutboundDragRequest {
            trigger_serial: Some(TEST_BUTTON_SERIAL + 3),
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
            ghost: None,
            payload: OutboundDragPayload::FileManifest {
                manifest,
                source: remote_source,
            },
        })
        .expect("outbound drag succeeds after master re-enable");
    let key3 = out3.portal_offer.expect("portal offer 3").xdg_portal_key;
    assert!(xdg_portal.is_active(&key3));

    // Dropping the bridge cleanly unsubscribes policy listener, cancels active drag, and revokes key.
    let session = bridge.session().clone();
    drop(bridge);
    assert!(backend.cancelled_drag_ids().contains(&out3.drag_id));
    assert!(!xdg_portal.is_active(&key3));
    session.set_enabled(false);

    let _ = std::fs::remove_file(&temp_file);
}
