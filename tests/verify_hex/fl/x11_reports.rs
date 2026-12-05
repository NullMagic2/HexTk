//! Module: hex_toolkit.tests.verify_hex.fl.x11_reports
//! Purpose: Prove the reported window-manager hint, window-control and focus requests: original
//! words, replacements, written requests, barriers, matched rejections and failure stages.
//! Created: 2026-12-02
//! Architecture: Normal scenarios run on the runner's Xvfb with an observer connection reading
//! the properties another client sees; malformed records are written by that observer. A
//! scripted fake server (socketpair) supplies rejections, broken barrier replies and a peer that
//! stops reading, which Xvfb cannot produce on demand. Every wait is bounded.

use crate::hex_h03_support::{error_packet, reply_packet, words};
use crate::hex_h03b_support::{FakeServer, atom, connect, read_property, window};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::x11::report::{MAX_X11_REPORTED_HINT_WORDS, X11HintRequest};
use hex_toolkit::x11::{
    MAX_X11_BARRIER_ERRORS, X11ClientDecoration, X11CloseButtonPolicy, X11Connection, X11Error,
    X11EventMask, X11FocusDestination, X11FocusRevert, X11FocusTime, X11NormalSizeHints,
    X11ObservedFocus, X11PropertyData, X11ReportStage, X11Window, X11WindowControl,
    X11WindowGeometry,
};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;

const WM_HINT_WORDS: usize = 9;
const INPUT_HINT: u32 = 1;
const ICON_PIXMAP_HINT: u32 = 1 << 2;
const MOTIF_WORDS: usize = 5;
const MOTIF_FUNCTIONS: u32 = 1;
const MOTIF_DECORATIONS: u32 = 1 << 1;
const MOTIF_ALL: u32 = 1;
const MOTIF_CLOSE: u32 = 1 << 5;
const SIZE_HINT_WORDS: usize = 18;
const MIN_MAX_FLAGS: u32 = (1 << 4) | (1 << 5);
const PROGRAM_POSITION: u32 = 1 << 2;
const BAD_WINDOW: u8 = 3;
const BAD_MATCH: u8 = 8;
const CHANGE_PROPERTY: u8 = 18;
const SEND_EVENT: u8 = 25;
const SET_INPUT_FOCUS: u8 = 42;
const MOVE_RESIZE: &str = "_NET_WM_MOVERESIZE";
const FAKE_WINDOW_ID: u32 = 0x0040_0000;
const FAKE_GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 0,
    y: 0,
    width: 32,
    height: 24,
};

fn word_bytes(values: &[u32]) -> Vec<u8> {
    words(values)
}

fn set_words(
    observer: &mut X11Connection,
    window: X11Window,
    name: &str,
    kind: &str,
    data: &[u32],
) {
    let target = observer.peer_window(window.id()).unwrap();
    let property = atom(observer, name);
    let property_type = atom(observer, kind);
    observer
        .change_peer_property(
            target,
            property,
            property_type,
            &X11PropertyData::from_words(data.to_vec()).unwrap(),
        )
        .unwrap();
    assert!(observer.synchronize().unwrap().errors.is_empty());
}

fn observed_words(observer: &mut X11Connection, window: X11Window, name: &str) -> Vec<u32> {
    read_property(observer, window.id(), name)
        .map(|property| property.words())
        .unwrap_or_default()
}

/// A rejected request on the connection: a property write to a window another client destroyed.
fn queue_foreign_rejection(owner: &mut X11Connection) -> hex_toolkit::x11::X11Request {
    let mut other = connect();
    let doomed = window(&mut other, X11EventMask::DEFAULT);
    let peer = owner.peer_window(doomed.id()).unwrap();
    other.destroy_window(doomed).unwrap();
    other.synchronize().unwrap();
    let property = atom(owner, "HEX_FL_DOOMED");
    let string = atom(owner, "STRING");
    owner
        .change_peer_property(
            peer,
            property,
            string,
            &X11PropertyData::from_bytes(b"gone".to_vec()).unwrap(),
        )
        .unwrap()
}

#[test]
fn hint_reports_keep_original_words_replacement_write_and_both_barriers() {
    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);

    let earlier = queue_foreign_rejection(&mut owner);
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(false));
    assert!(report.failure.is_none(), "{:?}", report.failure);
    assert_eq!(report.request, X11HintRequest::AcceptFocus(false));
    assert_eq!(
        report.original,
        Some(Vec::new()),
        "absent WM_HINTS reads as no words"
    );
    let mut expected = vec![0; WM_HINT_WORDS];
    expected[0] = INPUT_HINT;
    assert_eq!(report.replacement.as_deref(), Some(expected.as_slice()));
    let preflight = report.preflight.as_ref().expect("preflight barrier");
    assert!(
        preflight.errors.iter().any(|error| error.is_for(earlier)),
        "an earlier rejection is ordered by the preflight barrier and never attributed"
    );
    let write = report.write.expect("write");
    let barrier = report.barrier.as_ref().expect("final barrier");
    assert!(preflight.request.sequence < write.sequence);
    assert!(write.sequence < barrier.request.sequence);
    assert!(report.rejection.is_none() && report.core_accepted());
    assert_eq!(observed_words(&mut observer, target, "WM_HINTS"), expected);

    let mut present = vec![0; WM_HINT_WORDS];
    present[0] = ICON_PIXMAP_HINT;
    present[3] = 0x1234;
    set_words(&mut observer, target, "WM_HINTS", "WM_HINTS", &present);
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(true));
    assert_eq!(report.original.as_deref(), Some(present.as_slice()));
    let mut merged = present.clone();
    merged[0] |= INPUT_HINT;
    merged[1] = 1;
    assert_eq!(report.replacement.as_deref(), Some(merged.as_slice()));
    assert!(report.core_accepted());
    assert_eq!(observed_words(&mut observer, target, "WM_HINTS"), merged);

    let report = owner.report_window_hint(
        target,
        X11HintRequest::CloseButton(X11CloseButtonPolicy::Disabled),
    );
    let mut motif = vec![0; MOTIF_WORDS];
    motif[0] = MOTIF_FUNCTIONS;
    motif[1] = MOTIF_ALL | MOTIF_CLOSE;
    assert_eq!(report.original, Some(Vec::new()));
    assert_eq!(report.replacement.as_deref(), Some(motif.as_slice()));
    assert!(report.core_accepted());
    let report = owner.report_window_hint(
        target,
        X11HintRequest::Decoration(X11ClientDecoration::Client),
    );
    assert_eq!(report.original.as_deref(), Some(motif.as_slice()));
    motif[0] |= MOTIF_DECORATIONS;
    assert_eq!(
        report.replacement.as_deref(),
        Some(motif.as_slice()),
        "the decoration edit keeps the functions word"
    );
    assert_eq!(
        observed_words(&mut observer, target, "_MOTIF_WM_HINTS"),
        motif
    );

    let mut size = vec![0; SIZE_HINT_WORDS];
    size[0] = PROGRAM_POSITION;
    size[1] = 7;
    set_words(
        &mut observer,
        target,
        "WM_NORMAL_HINTS",
        "WM_SIZE_HINTS",
        &size,
    );
    let fixed = X11NormalSizeHints::fixed(PixelDimensions::new(40, 30).unwrap());
    let report = owner.report_window_hint(target, X11HintRequest::NormalSize(fixed));
    assert_eq!(report.request, X11HintRequest::NormalSize(fixed));
    assert_eq!(report.original.as_deref(), Some(size.as_slice()));
    let replacement = report.replacement.clone().unwrap();
    assert_eq!(replacement[0], PROGRAM_POSITION | MIN_MAX_FLAGS);
    assert_eq!(replacement[1], 7, "unrelated fields stay");
    assert_eq!(&replacement[5..9], &[40, 30, 40, 30]);
    assert!(report.core_accepted());
    assert_eq!(
        observed_words(&mut observer, target, "WM_NORMAL_HINTS"),
        replacement
    );
}

#[test]
fn malformed_short_long_and_foreign_hint_targets_refuse_before_any_replacement() {
    let mut owner = connect();
    let mut observer = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);

    let text = observer.peer_window(target.id()).unwrap();
    let hints = atom(&mut observer, "WM_HINTS");
    let string = atom(&mut observer, "STRING");
    observer
        .change_peer_property(
            text,
            hints,
            string,
            &X11PropertyData::from_bytes(b"wrong".to_vec()).unwrap(),
        )
        .unwrap();
    observer.synchronize().unwrap();
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(true));
    let failure = report.failure.as_ref().expect("wrong type refused");
    assert_eq!(failure.stage, X11ReportStage::Read);
    assert!(matches!(
        failure.error,
        X11Error::Invalid(_) | X11Error::Limit(_)
    ));
    assert!(report.preflight.is_some() && report.original.is_none());
    assert!(report.replacement.is_none() && report.write.is_none());
    assert!(!report.core_accepted());

    let short = [ICON_PIXMAP_HINT, 0, 0];
    set_words(&mut observer, target, "WM_HINTS", "WM_HINTS", &short);
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(true));
    assert_eq!(
        report.original.as_deref(),
        Some(short.as_slice()),
        "the original read is kept"
    );
    let failure = report.failure.as_ref().unwrap();
    assert_eq!(failure.stage, X11ReportStage::Read);
    assert!(matches!(failure.error, X11Error::Invalid(_)));
    assert!(report.replacement.is_none() && report.write.is_none());
    assert_eq!(observed_words(&mut observer, target, "WM_HINTS"), short);

    let long = vec![3; MAX_X11_REPORTED_HINT_WORDS + 1];
    set_words(
        &mut observer,
        target,
        "_MOTIF_WM_HINTS",
        "_MOTIF_WM_HINTS",
        &long,
    );
    let report = owner.report_window_hint(
        target,
        X11HintRequest::CloseButton(X11CloseButtonPolicy::Enabled),
    );
    assert_eq!(report.original.as_ref().map(Vec::len), Some(long.len()));
    let failure = report.failure.as_ref().unwrap();
    assert!(matches!(failure.error, X11Error::Limit(_)));
    assert!(report.replacement.is_none() && report.write.is_none());
    let capped = vec![3; MAX_X11_REPORTED_HINT_WORDS];
    set_words(
        &mut observer,
        target,
        "_MOTIF_WM_HINTS",
        "_MOTIF_WM_HINTS",
        &capped,
    );
    let report = owner.report_window_hint(
        target,
        X11HintRequest::CloseButton(X11CloseButtonPolicy::Enabled),
    );
    assert!(report.core_accepted(), "exactly the cap is admitted");
    assert_eq!(
        report.replacement.as_ref().map(Vec::len),
        Some(capped.len())
    );

    let size = [MIN_MAX_FLAGS, 0, 0, 0];
    set_words(
        &mut observer,
        target,
        "WM_NORMAL_HINTS",
        "WM_SIZE_HINTS",
        &size,
    );
    let fixed = X11NormalSizeHints::fixed(PixelDimensions::new(8, 8).unwrap());
    let report = owner.report_window_hint(target, X11HintRequest::NormalSize(fixed));
    assert_eq!(report.original.as_deref(), Some(size.as_slice()));
    assert!(matches!(
        report.failure.as_ref().unwrap().error,
        X11Error::Invalid(_)
    ));
    assert!(report.replacement.is_none() && report.write.is_none());
    assert_eq!(
        observed_words(&mut observer, target, "WM_NORMAL_HINTS"),
        size
    );

    let foreign = window(&mut observer, X11EventMask::DEFAULT);
    let before = owner.request_serial_snapshot().unwrap().next_sequence();
    let report = owner.report_window_hint(foreign, X11HintRequest::AcceptFocus(true));
    let failure = report.failure.as_ref().unwrap();
    assert_eq!(failure.stage, X11ReportStage::Validation);
    assert!(matches!(failure.error, X11Error::InvalidWindow));
    assert!(report.preflight.is_none());
    owner.destroy_window(target).unwrap();
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(false));
    assert_eq!(report.failure.unwrap().stage, X11ReportStage::Validation);
    assert_eq!(
        owner.request_serial_snapshot().unwrap().next_sequence(),
        before + 1,
        "refusals wrote nothing; only the destroy was sent"
    );
}

/// A fake connection whose server end reads requests on a thread and answers them in order.
fn fake_owner() -> (X11Connection, FakeServer, X11Window) {
    let (connection, mut server) = FakeServer::open();
    let mut connection = connection;
    let (target, _) = connection
        .create_window(FAKE_GEOMETRY, X11EventMask::DEFAULT)
        .unwrap();
    assert_eq!(target.id(), FAKE_WINDOW_ID);
    skip_setup(&mut server.stream);
    read_one(&mut server.stream);
    (connection, server, target)
}

/// Consume the client's connection setup prefix: 12 fixed bytes plus padded authorization.
fn skip_setup(stream: &mut UnixStream) {
    let mut prefix = [0u8; 12];
    stream.read_exact(&mut prefix).expect("setup prefix");
    let name = usize::from(u16::from_le_bytes([prefix[6], prefix[7]]));
    let data = usize::from(u16::from_le_bytes([prefix[8], prefix[9]]));
    let mut rest = vec![0u8; name.next_multiple_of(4) + data.next_multiple_of(4)];
    stream.read_exact(&mut rest).expect("setup authorization");
}

fn read_one(stream: &mut UnixStream) -> Vec<u8> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).expect("request header");
    let length = usize::from(u16::from_le_bytes([header[2], header[3]])) * 4;
    let mut rest = vec![0u8; length - 4];
    stream.read_exact(&mut rest).expect("request body");
    let mut request = header.to_vec();
    request.extend(rest);
    request
}

fn focus_reply(sequence: u16) -> Vec<u8> {
    reply_packet(sequence, 0, &word_bytes(&[0]), &[])
}

fn absent_property(sequence: u16) -> Vec<u8> {
    reply_packet(sequence, 0, &word_bytes(&[0, 0, 0]), &[])
}

/// One hint edit on a fresh fake whose server rejects the write; interns are the property
/// atoms the edit resolves first.
fn rejected_hint(request: X11HintRequest, interns: u16) {
    let (mut owner, mut server, target) = fake_owner();
    server.send(&focus_reply(2));
    for index in 0..interns {
        server.send(&reply_packet(
            3 + index,
            0,
            &word_bytes(&[0x60 + u32::from(index)]),
            &[],
        ));
    }
    let read = 3 + interns;
    server.send(&absent_property(read));
    server.send(&error_packet(
        BAD_WINDOW,
        read + 1,
        target.id(),
        CHANGE_PROPERTY,
    ));
    server.send(&focus_reply(read + 2));
    let report = owner.report_window_hint(target, request);
    let write = report.write.expect("write sent");
    assert_eq!(write.sequence, u64::from(read + 1), "{request:?}");
    assert!(report.rejection.expect("matched rejection").is_for(write));
    assert!(report.failure.is_none() && !report.core_accepted());
    owner.destroy_window(target).unwrap();
    let after = owner.report_window_hint(target, request);
    assert_eq!(after.failure.unwrap().stage, X11ReportStage::Validation);
}

#[test]
fn rejected_broken_and_cut_hint_edits_keep_every_completed_stage() {
    let fixed = X11NormalSizeHints::fixed(PixelDimensions::new(9, 9).unwrap());
    for (request, interns) in [
        (
            X11HintRequest::CloseButton(X11CloseButtonPolicy::Enabled),
            1,
        ),
        (X11HintRequest::Decoration(X11ClientDecoration::Client), 1),
        (X11HintRequest::NormalSize(fixed), 2),
    ] {
        rejected_hint(request, interns);
    }
    let (mut owner, mut server, target) = fake_owner();
    server.send(&focus_reply(2));
    server.send(&absent_property(3));
    server.send(&error_packet(BAD_WINDOW, 4, target.id(), CHANGE_PROPERTY));
    server.send(&focus_reply(5));
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(true));
    let write = report.write.expect("write sent");
    assert_eq!((write.sequence, write.opcode), (4, CHANGE_PROPERTY));
    let rejection = report.rejection.expect("matched rejection");
    assert!(rejection.is_for(write));
    assert!(
        report.barrier.as_ref().unwrap().errors.is_empty(),
        "moved out of the barrier"
    );
    assert!(report.failure.is_none() && !report.core_accepted());
    assert!(report.replacement.is_some());

    server.send(&focus_reply(6));
    server.send(&reply_packet(7, 0, &word_bytes(&[0x50]), &[]));
    server.send(&absent_property(8));
    server.send(&focus_reply(99));
    let report = owner.report_window_hint(
        target,
        X11HintRequest::Decoration(X11ClientDecoration::ServerDefault),
    );
    let failure = report.failure.as_ref().expect("broken final barrier");
    assert_eq!(failure.stage, X11ReportStage::Query);
    assert_eq!(
        report.write.map(|write| write.sequence),
        Some(9),
        "intern 7, read 8, write 9"
    );
    assert!(report.barrier.is_none() && owner.is_closed());
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(true));
    let failure = report.failure.unwrap();
    assert_eq!(failure.stage, X11ReportStage::Validation);
    assert!(matches!(failure.error, X11Error::Closed));
    drop(server);

    let (mut owner, server, target) = fake_owner();
    let mut far = server.stream.try_clone().unwrap();
    let peer = std::thread::spawn(move || {
        read_one(&mut far);
        far.write_all(&focus_reply(2)).unwrap();
        read_one(&mut far);
        far.shutdown(Shutdown::Read).unwrap();
        far.write_all(&absent_property(3)).unwrap();
    });
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(false));
    peer.join().unwrap();
    let failure = report.failure.as_ref().expect("cut write");
    assert_eq!(failure.stage, X11ReportStage::Write);
    assert!(matches!(failure.error, X11Error::Io(_)));
    assert_eq!(report.original, Some(Vec::new()));
    assert!(report.replacement.is_some() && report.write.is_none());
    assert!(
        owner.is_closed(),
        "a failed write may be partial and closes transport"
    );
    drop(server);

    let (mut owner, mut server, target) = fake_owner();
    server.send(&focus_reply(7));
    let report = owner.report_window_hint(target, X11HintRequest::AcceptFocus(true));
    assert_eq!(report.failure.unwrap().stage, X11ReportStage::Preflight);
    assert!(report.original.is_none() && report.write.is_none());
}

/// Deletes the named root properties on drop, so a failing scenario leaves no fake manager.
struct RootPropertyGuard(&'static [&'static str]);

impl Drop for RootPropertyGuard {
    fn drop(&mut self) {
        let mut cleaner = connect();
        let target = cleaner.peer_window(cleaner.screen().root).unwrap();
        for name in self.0 {
            let property = atom(&mut cleaner, name);
            let _ = cleaner.delete_property(target, property);
        }
        let _ = cleaner.synchronize();
    }
}

#[test]
fn window_control_reports_keep_support_releases_message_and_matched_rejections() {
    let mut owner = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let move_window = X11WindowControl::Move {
        root_x: 5,
        root_y: 6,
        button: 1,
        time: X11FocusTime::current_time(),
    };
    let report = owner.report_window_control(target, move_window);
    assert_eq!(
        report.supported,
        Some(false),
        "Xvfb advertises no EWMH actions"
    );
    assert!(report.preflight.is_some());
    assert!(report.release.is_empty() && report.message.is_none() && report.barrier.is_none());
    assert!(report.failure.is_none() && !report.core_accepted());

    let _guard = RootPropertyGuard(&["_NET_SUPPORTED"]);
    let mut manager = connect();
    let root = manager.peer_window(manager.screen().root).unwrap();
    let supported = atom(&mut manager, "_NET_SUPPORTED");
    let atom_type = atom(&mut manager, "ATOM");
    let move_resize = atom(&mut manager, MOVE_RESIZE);
    manager
        .change_peer_property(
            root,
            supported,
            atom_type,
            &X11PropertyData::from_words(vec![move_resize.id()]).unwrap(),
        )
        .unwrap();
    manager.synchronize().unwrap();
    let report = owner.report_window_control(target, move_window);
    assert_eq!(report.action, move_window);
    assert_eq!(report.supported, Some(true));
    assert_eq!(
        report.release.len(),
        2,
        "pointer and keyboard grabs are released first"
    );
    let message = report.message.expect("client message");
    assert_eq!(message.opcode, SEND_EVENT);
    assert!(
        report
            .release
            .iter()
            .all(|release| release.sequence < message.sequence)
    );
    assert!(message.sequence < report.barrier.as_ref().unwrap().request.sequence);
    assert!(report.rejections.is_empty() && report.core_accepted());

    let report = owner.report_window_control(target, X11WindowControl::Maximize);
    assert_eq!(
        report.supported,
        Some(false),
        "maximize needs atoms the root lacks"
    );
    let foreign = window(&mut manager, X11EventMask::DEFAULT);
    let report = owner.report_window_control(foreign, move_window);
    assert_eq!(report.failure.unwrap().stage, X11ReportStage::Validation);
    assert!(report.preflight.is_none());
}

#[test]
fn faked_control_rejection_and_cut_barrier_stay_with_their_written_requests() {
    let (mut owner, mut server, target) = fake_owner();
    let close = X11WindowControl::Close {
        time: X11FocusTime::current_time(),
    };
    server.send(&reply_packet(2, 0, &word_bytes(&[0x40]), &[]));
    server.send(&focus_reply(3));
    server.send(&reply_packet(4, 0, &word_bytes(&[0x41]), &[]));
    let supported = word_bytes(&[0x40]);
    server.send(&reply_packet(5, 32, &word_bytes(&[4, 0, 1]), &supported));
    server.send(&error_packet(BAD_WINDOW, 6, target.id(), SEND_EVENT));
    server.send(&focus_reply(7));
    let report = owner.report_window_control(target, close);
    assert_eq!(report.supported, Some(true));
    assert!(report.release.is_empty(), "close releases no grab");
    let message = report.message.expect("message written");
    assert_eq!(message.sequence, 6);
    assert_eq!(report.rejections.len(), 1);
    assert!(report.rejections[0].is_for(message));
    assert!(report.failure.is_none() && !report.core_accepted());

    server.send(&focus_reply(8));
    let supported = word_bytes(&[0x40]);
    server.send(&reply_packet(9, 32, &word_bytes(&[4, 0, 1]), &supported));
    server.send(&focus_reply(77));
    let report = owner.report_window_control(target, close);
    assert_eq!(report.message.map(|message| message.sequence), Some(10));
    assert_eq!(report.failure.unwrap().stage, X11ReportStage::Query);
    assert!(report.barrier.is_none() && owner.is_closed());
}

#[test]
fn focus_progress_keeps_the_sent_request_rejection_and_observed_state_apart() {
    let mut owner = connect();
    let target = window(&mut owner, X11EventMask::DEFAULT);
    let progress = owner.set_input_focus_reported(
        X11FocusDestination::Owned(target),
        X11FocusRevert::None,
        X11FocusTime::current_time(),
    );
    let sent = progress.sent.expect("SetInputFocus written");
    assert_eq!(sent.opcode, SET_INPUT_FOCUS);
    let rejection = progress
        .rejection
        .expect("an unmapped window cannot take focus");
    assert_eq!(rejection.code, BAD_MATCH);
    assert!(rejection.is_for(sent));
    let observed = progress
        .observed
        .expect("state observed after the rejection");
    assert_ne!(
        observed.focus,
        X11ObservedFocus::Window(owner.peer_window(target.id()).unwrap()),
        "core processing is not a focus change"
    );
    assert!(progress.failure.is_none());

    owner.map_window(target).unwrap();
    owner.synchronize().unwrap();
    let progress = owner.set_input_focus_reported(
        X11FocusDestination::Owned(target),
        X11FocusRevert::PointerRoot,
        X11FocusTime::current_time(),
    );
    assert!(progress.rejection.is_none() && progress.failure.is_none());
    assert_eq!(progress.destination, X11FocusDestination::Owned(target));
    let observed = progress.observed.unwrap();
    assert_eq!(
        observed.focus,
        X11ObservedFocus::Window(owner.peer_window(target.id()).unwrap())
    );
    assert_eq!(observed.revert_to, X11FocusRevert::PointerRoot);
    assert!(sent.sequence < progress.sent.unwrap().sequence);
    let progress = owner.set_input_focus_reported(
        X11FocusDestination::PointerRoot,
        X11FocusRevert::None,
        X11FocusTime::current_time(),
    );
    assert_eq!(
        progress.observed.unwrap().focus,
        X11ObservedFocus::PointerRoot
    );

    let foreign = window(&mut connect(), X11EventMask::DEFAULT);
    let progress = owner.set_input_focus_reported(
        X11FocusDestination::Owned(foreign),
        X11FocusRevert::None,
        X11FocusTime::current_time(),
    );
    assert_eq!(progress.failure.unwrap().stage, X11ReportStage::Validation);
    assert!(progress.sent.is_none() && progress.observed.is_none());

    let (mut fake, mut server, _) = fake_owner();
    server.send(&focus_reply(9));
    let progress = fake.set_input_focus_reported(
        X11FocusDestination::PointerRoot,
        X11FocusRevert::None,
        X11FocusTime::current_time(),
    );
    assert_eq!(progress.sent.map(|sent| sent.sequence), Some(2));
    let failure = progress.failure.expect("query after the send failed");
    assert_eq!(failure.stage, X11ReportStage::Query);
    assert!(progress.observed.is_none() && fake.is_closed());
    let progress = fake.set_input_focus_reported(
        X11FocusDestination::PointerRoot,
        X11FocusRevert::None,
        X11FocusTime::current_time(),
    );
    assert!(matches!(progress.failure.unwrap().error, X11Error::Closed));
}

#[test]
fn completed_focus_queries_keep_at_most_the_bound_of_prior_errors_in_order() {
    let mut owner = connect();
    let mut other = connect();
    let doomed = window(&mut other, X11EventMask::DEFAULT);
    let peer = owner.peer_window(doomed.id()).unwrap();
    other.destroy_window(doomed).unwrap();
    other.synchronize().unwrap();
    let property = atom(&mut owner, "HEX_FL_FLOOD");
    let string = atom(&mut owner, "STRING");
    let data = X11PropertyData::from_bytes(b"x".to_vec()).unwrap();
    let extra = 44;
    let sent: Vec<_> = (0..MAX_X11_BARRIER_ERRORS + extra)
        .map(|_| {
            owner
                .change_peer_property(peer, property, string, &data)
                .unwrap()
        })
        .collect();
    let barrier = owner.synchronize().unwrap();
    assert_eq!(barrier.errors.len(), MAX_X11_BARRIER_ERRORS);
    assert_eq!(barrier.omitted, extra);
    for (error, request) in barrier.errors.iter().zip(&sent) {
        assert!(
            error.is_for(*request),
            "the earliest errors are kept in server order"
        );
    }
    let next = owner.synchronize().unwrap();
    assert!(
        next.errors.is_empty() && next.omitted == 0,
        "nothing is replayed"
    );
    let state = owner.get_input_focus().unwrap();
    assert_eq!(owner.get_input_focus().unwrap(), state);
}
