//! Module: hex_toolkit.tests.verify_hex.h02b.native_life
//! Purpose: Prove the lifecycle of direct PulseAudio native commands: refusal before the
//! connection is ready, server error replies that keep it usable, queued cancellation, a
//! hang-up that fails every later command, and retirement of unanswered commands.
//! Created: 2026-11-25
//! Architecture: The test owns both ends of a socketpair; NativeServer answers in lockstep on
//! the test thread, so no PulseAudio or PipeWire server is contacted.

use crate::hex_h02_support::{
    NATIVE_AUTH, NATIVE_DESCRIPTOR_BYTES, NATIVE_INVALID_INDEX, NATIVE_SET_CLIENT_NAME,
    NativeServer, TagWriter,
};
use crate::hex_h02b_support::assert_no_foreign_socket;
use hex_toolkit::pulse_native::PULSE_NATIVE_COOKIE_BYTES;
use hex_toolkit::{
    PulseNativeConnection, PulseNativeCookie, PulseNativeDirection, PulseNativeError,
    PulseNativeEvent, PulseNativeQuery, PulseNativeState,
};
use std::io::Read;

const COOKIE_BYTE: u8 = 0x2c;
const CLIENT_NAME: &str = "hex2-h02 native client";
const SERVER_PROTOCOL: u32 = 35;
const CLIENT_INDEX: u32 = 23;
const PUMP_ROUNDS: usize = 8;
const ENDPOINT: &str = "hex-sink";
const SOURCE: &str = "hex-mic";
const PORT: &str = "analog-output-headphones";
const CARD: &str = "hex-card";
const PROFILE: &str = "output:analog-surround-51";
const APPLICATION_INDEX: u32 = 41;
const NORMAL_VOLUME: u32 = 65_536;
const SUBSCRIPTION_ALL: u32 = 0x02ff;
const NO_ENTITY: u32 = 5;
// Command identities from PulseAudio v17 native-common.h.
const GET_SINKS: u32 = 22;
const SET_SINK_VOLUME: u32 = 36;
const SET_SOURCE_MUTE: u32 = 40;
const SET_DEFAULT_SINK: u32 = 44;
const SET_CARD_PROFILE: u32 = 90;
const SET_SINK_PORT: u32 = 96;

fn cookie() -> PulseNativeCookie {
    PulseNativeCookie::from_bytes([COOKIE_BYTE; PULSE_NATIVE_COOKIE_BYTES])
}

fn pump(connection: &mut PulseNativeConnection) -> Result<(), PulseNativeError> {
    for _ in 0..PUMP_ROUNDS {
        connection.pump()?;
    }
    Ok(())
}

fn connect() -> (NativeServer, PulseNativeConnection) {
    let (server, client) = NativeServer::pair();
    let connection = PulseNativeConnection::from_stream(client, cookie(), CLIENT_NAME).unwrap();
    (server, connection)
}

/// Answer AUTH and SET_CLIENT_NAME and consume the Ready event.
fn authenticate(server: &mut NativeServer, connection: &mut PulseNativeConnection) {
    pump(connection).unwrap();
    let auth = server.read_frame();
    assert_eq!(auth.command(), NATIVE_AUTH);
    server.reply(auth.tag(), TagWriter::default().u32(SERVER_PROTOCOL));
    pump(connection).unwrap();
    let name = server.read_frame();
    assert_eq!(name.command(), NATIVE_SET_CLIENT_NAME);
    server.reply(name.tag(), TagWriter::default().u32(CLIENT_INDEX));
    pump(connection).unwrap();
    assert!(matches!(
        connection.next_event(),
        Some(PulseNativeEvent::Ready { .. })
    ));
}

/// Issue every direct command once; each result is the command's tag or its refusal.
fn every_command(connection: &mut PulseNativeConnection) -> Vec<Result<u32, PulseNativeError>> {
    let playback = PulseNativeDirection::Playback;
    vec![
        connection.set_volume(playback, ENDPOINT, &[NORMAL_VOLUME, NORMAL_VOLUME]),
        connection.set_muted(playback, ENDPOINT, true),
        connection.set_default(playback, ENDPOINT),
        connection.set_port(playback, ENDPOINT, PORT),
        connection.set_card_profile(CARD, PROFILE),
        connection.move_application_stream(playback, APPLICATION_INDEX, ENDPOINT),
        connection.query(PulseNativeQuery::Sinks),
        connection.subscribe(SUBSCRIPTION_ALL),
    ]
}

fn reply_result(connection: &mut PulseNativeConnection) -> (u32, u32, Result<Vec<u8>, u32>) {
    match connection.next_event() {
        Some(PulseNativeEvent::Reply {
            tag,
            command,
            result,
        }) => (tag, command, result),
        other => panic!("expected Reply, got {other:?}"),
    }
}

#[test]
fn commands_refuse_until_ready_and_after_a_hangup_while_earlier_replies_stay_owned() {
    let (mut server, mut connection) = connect();
    assert_eq!(connection.state(), PulseNativeState::Authenticating);
    for refusal in every_command(&mut connection) {
        assert_eq!(refusal, Err(PulseNativeError::NotReady));
    }
    // Only the authentication frame reaches the socket.
    let report = connection.pump().unwrap();
    let auth = server.read_frame();
    assert_eq!(auth.command(), NATIVE_AUTH);
    assert_eq!(
        report.written_bytes,
        NATIVE_DESCRIPTOR_BYTES + auth.payload.len()
    );
    server.reply(auth.tag(), TagWriter::default().u32(SERVER_PROTOCOL));
    pump(&mut connection).unwrap();
    let name = server.read_frame();
    server.reply(name.tag(), TagWriter::default().u32(CLIENT_INDEX));
    pump(&mut connection).unwrap();
    assert!(matches!(
        connection.next_event(),
        Some(PulseNativeEvent::Ready { .. })
    ));
    // Two commands go out; the server answers the first and hangs up.
    let playback = PulseNativeDirection::Playback;
    let volume = connection
        .set_volume(playback, ENDPOINT, &[NORMAL_VOLUME, 0])
        .unwrap();
    let sinks = connection.query(PulseNativeQuery::Sinks).unwrap();
    pump(&mut connection).unwrap();
    let sent = [server.read_frame(), server.read_frame()];
    assert_eq!((sent[0].tag(), sent[1].tag()), (volume, sinks));
    server.reply(volume, TagWriter::default());
    drop(server);
    assert_eq!(pump(&mut connection), Err(PulseNativeError::Disconnected));
    assert_eq!(connection.state(), PulseNativeState::Failed);
    for refusal in every_command(&mut connection) {
        assert_eq!(refusal, Err(PulseNativeError::Disconnected));
    }
    assert_eq!(connection.pump(), Err(PulseNativeError::Disconnected));
    // The reply that arrived before the hang-up is still delivered once.
    assert_eq!(
        reply_result(&mut connection),
        (volume, SET_SINK_VOLUME, Ok(Vec::new()))
    );
    assert!(connection.next_event().is_none());
    let retired = connection.retire();
    assert_eq!(retired.failure, Some(PulseNativeError::Disconnected));
    assert_eq!(
        retired.requests.len(),
        1,
        "only the unanswered query remains"
    );
    let pending = &retired.requests[0];
    assert_eq!((pending.tag, pending.command), (sinks, GET_SINKS));
    assert_eq!(
        pending.wire_bytes_sent,
        NATIVE_DESCRIPTOR_BYTES + sent[1].payload.len()
    );
    assert!(pending.body.is_empty() && pending.creating.is_none());
    assert!(retired.playback.is_empty() && retired.events.is_empty());
    assert_no_foreign_socket();
}

#[test]
fn server_error_replies_keep_the_connection_and_retirement_returns_unanswered_commands() {
    let (mut server, mut connection) = connect();
    authenticate(&mut server, &mut connection);
    let profile = connection.set_card_profile(CARD, PROFILE).unwrap();
    pump(&mut connection).unwrap();
    let frame = server.read_frame();
    assert_eq!((frame.command(), frame.tag()), (SET_CARD_PROFILE, profile));
    server.error(profile, NO_ENTITY);
    pump(&mut connection).unwrap();
    assert_eq!(
        reply_result(&mut connection),
        (profile, SET_CARD_PROFILE, Err(NO_ENTITY))
    );
    assert_eq!(connection.state(), PulseNativeState::Ready);
    // Later commands still work, with strictly increasing tags.
    let playback = PulseNativeDirection::Playback;
    let port = connection.set_port(playback, ENDPOINT, PORT).unwrap();
    let default = connection.set_default(playback, ENDPOINT).unwrap();
    assert!(profile < port && port < default);
    // The unsent default command is cancelled with its exact body; none of it is written.
    let cancelled = connection.cancel_queued_request(default).unwrap().unwrap();
    assert_eq!(
        (cancelled.tag, cancelled.command, cancelled.wire_bytes_sent),
        (default, SET_DEFAULT_SINK, 0)
    );
    assert_eq!(
        cancelled.body,
        TagWriter::default().string(Some(ENDPOINT)).bytes
    );
    pump(&mut connection).unwrap();
    let frame = server.read_frame();
    assert_eq!((frame.command(), frame.tag()), (SET_SINK_PORT, port));
    let port_body = TagWriter::default()
        .u32(NATIVE_INVALID_INDEX)
        .string(Some(ENDPOINT))
        .string(Some(PORT));
    assert_eq!(frame.body(), port_body.bytes.as_slice());
    server.reply(port, TagWriter::default());
    pump(&mut connection).unwrap();
    assert_eq!(
        reply_result(&mut connection),
        (port, SET_SINK_PORT, Ok(Vec::new()))
    );
    // A sent but unanswered command comes back on retirement with its exact progress.
    let muted = connection
        .set_muted(PulseNativeDirection::Capture, SOURCE, true)
        .unwrap();
    pump(&mut connection).unwrap();
    let frame = server.read_frame();
    let retired = connection.retire();
    assert_eq!(retired.failure, None);
    assert_eq!(retired.requests.len(), 1);
    let pending = &retired.requests[0];
    assert_eq!((pending.tag, pending.command), (muted, SET_SOURCE_MUTE));
    assert_eq!(
        pending.wire_bytes_sent,
        NATIVE_DESCRIPTOR_BYTES + frame.payload.len()
    );
    let mute_body = TagWriter::default()
        .u32(NATIVE_INVALID_INDEX)
        .string(Some(SOURCE))
        .boolean(true);
    assert_eq!(pending.body, mute_body.bytes);
    // Retirement closes the socket, so the server end reads end of stream.
    let mut byte = [0_u8; 1];
    assert_eq!(server.stream.read(&mut byte).unwrap(), 0);
}
