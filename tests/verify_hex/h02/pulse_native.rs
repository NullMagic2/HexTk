//! Module: hex_toolkit.tests.verify_hex.h02.pulse_native
//! Purpose: Prove the pure-Rust PulseAudio native connection: cookie authentication, bounded
//! framing, tagged commands, stream negotiation, playback credit, capture delivery, stream
//! control, subscriptions and retirement.
//! Created: 2026-11-18
//! Architecture: The test owns both ends of a socketpair. NativeServer plays the daemon in
//! lockstep on the test thread: the client pumps, the server reads exactly what was sent and
//! answers, so no real PulseAudio or PipeWire server is ever contacted.

use crate::hex_h02_support::{
    NATIVE_AUTH, NATIVE_DESCRIPTOR_BYTES, NATIVE_INVALID_INDEX, NATIVE_SET_CLIENT_NAME,
    NativeFrame, NativeServer, TagWriter, descriptor, native_command,
};
use hex_toolkit::pulse_native::{
    MAX_PULSE_NATIVE_CHANNELS, MAX_PULSE_NATIVE_EVENTS, MAX_PULSE_NATIVE_PACKET_BYTES,
    MAX_PULSE_NATIVE_QUEUED_BYTES, MAX_PULSE_NATIVE_TEXT_BYTES, PULSE_NATIVE_COOKIE_BYTES,
};
use hex_toolkit::{
    PULSE_NATIVE_PROTOCOL_VERSION, PulseNativeBufferAttributes, PulseNativeChange,
    PulseNativeConnection, PulseNativeCookie, PulseNativeDirection, PulseNativeError,
    PulseNativeEvent, PulseNativeQuery, PulseNativeSampleFormat, PulseNativeSampleSpec,
    PulseNativeState, PulseNativeStream, PulseNativeStreamConfig, PulseNativeStreamControl,
    PulseNativeStreamNotice, PulseNativeTagReader, PulseNativeValue,
};
use std::path::PathBuf;

const COOKIE_BYTE: u8 = 0x5a;
const CLIENT_NAME: &str = "hex-h02 native client";
const SERVER_PROTOCOL: u32 = 35;
const CLIENT_INDEX: u32 = 17;
const PUMP_ROUNDS: usize = 8;
const FLOAT_WIRE_FORMAT: u8 = 5;
const SIGNED16_WIRE_FORMAT: u8 = 3;
const FRONT_LEFT: u8 = 1;
const FRONT_RIGHT: u8 = 2;
const RATE: u32 = 48_000;
const FRAME_BYTES: usize = 8;
const MAXIMUM_BYTES: u32 = 8_192;
const TARGET_BYTES: u32 = 4_096;
const PREBUFFER_BYTES: u32 = 1_024;
const MINIMUM_REQUEST_BYTES: u32 = 512;
const FRAGMENT_BYTES: u32 = 1_024;
const PLAYBACK_CHANNEL: u32 = 0;
const CAPTURE_CHANNEL: u32 = 1;
const APPLICATION_INDEX: u32 = 33;
const INITIAL_CREDIT: u32 = 64;
const ENDPOINT_INDEX: u32 = 3;
const MOVED_ENDPOINT_INDEX: u32 = 4;
const ENDPOINT_NAME: &str = "hex-sink";
const MOVED_ENDPOINT_NAME: &str = "hex-other-sink";
const LATENCY_MICROS: u64 = 20_000;
const NORMAL_VOLUME: u32 = 65_536;
const ACCESS_DENIED: u32 = 1;
const NO_ENTITY: u32 = 5;
const EXTRA_EVENTS: usize = 2;
const PARTIAL_HEADER_BYTES: usize = 7;
const PARTIAL_PAYLOAD_BYTES: usize = 3;
const VERSION_FLAG_BIT: u32 = 0x8000_0000;
const FLAGS_OFFSET: usize = 16;
// The connection writes at most this many bytes per pump (pulse_native PUMP_BYTE_BUDGET).
const PUMP_BYTE_BUDGET: usize = 256 * 1024;

// Server-side command identities from PulseAudio v17 native-common.h.
const CREATE_PLAYBACK: u32 = 3;
const DELETE_PLAYBACK: u32 = 4;
const CREATE_CAPTURE: u32 = 5;
const DRAIN_PLAYBACK: u32 = 12;
const GET_SINKS: u32 = 22;
const SUBSCRIBE: u32 = 35;
const SET_SINK_VOLUME: u32 = 36;
const SET_SOURCE_MUTE: u32 = 40;
const CORK_PLAYBACK: u32 = 41;
const FLUSH_PLAYBACK: u32 = 42;
const SET_DEFAULT_SINK: u32 = 44;
const REQUEST: u32 = 61;
const UNDERFLOW: u32 = 63;
const PLAYBACK_KILLED: u32 = 64;
const SUBSCRIBE_EVENT: u32 = 66;
const MOVE_SINK_INPUT: u32 = 67;
const PLAYBACK_SUSPENDED: u32 = 76;
const PLAYBACK_MOVED: u32 = 78;
const STARTED: u32 = 86;
const SET_CARD_PROFILE: u32 = 90;
const SET_SOURCE_PORT: u32 = 97;
const SUBSCRIPTION_ALL: u32 = 0x02ff;
const SUBSCRIPTION_SINK_CHANGED: u32 = 0x10;
const SUBSCRIPTION_SOURCE_REMOVED: u32 = 0x21;
const SUBSCRIPTION_CARD_NEW: u32 = 0x09;
const SUBSCRIPTION_BAD_FACILITY: u32 = 0x0a;

fn cookie() -> PulseNativeCookie {
    PulseNativeCookie::from_bytes([COOKIE_BYTE; PULSE_NATIVE_COOKIE_BYTES])
}

/// Pump a few times; the server end answers synchronously, so this drains all progress.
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

/// Complete AUTH and SET_CLIENT_NAME and consume the Ready event.
fn ready() -> (NativeServer, PulseNativeConnection) {
    let (mut server, mut connection) = connect();
    pump(&mut connection).unwrap();
    let auth = server.read_frame();
    server.reply(auth.tag(), TagWriter::default().u32(SERVER_PROTOCOL));
    pump(&mut connection).unwrap();
    let name = server.read_frame();
    server.reply(name.tag(), TagWriter::default().u32(CLIENT_INDEX));
    pump(&mut connection).unwrap();
    assert!(matches!(
        connection.next_event(),
        Some(PulseNativeEvent::Ready { .. })
    ));
    (server, connection)
}

fn stereo_float() -> PulseNativeSampleSpec {
    PulseNativeSampleSpec {
        format: PulseNativeSampleFormat::Float32LittleEndian,
        rate: RATE,
        positions: vec![FRONT_LEFT, FRONT_RIGHT],
    }
}

fn playback_config() -> PulseNativeStreamConfig {
    PulseNativeStreamConfig {
        direction: PulseNativeDirection::Playback,
        endpoint_name: Some(ENDPOINT_NAME.into()),
        media_name: "hex tone".into(),
        sample: stereo_float(),
        buffer: PulseNativeBufferAttributes {
            maximum_bytes: MAXIMUM_BYTES,
            target_bytes: TARGET_BYTES,
            prebuffer_bytes: PREBUFFER_BYTES,
            minimum_request_bytes: MINIMUM_REQUEST_BYTES,
            capture_fragment_bytes: 0,
        },
        start_corked: false,
    }
}

fn capture_config() -> PulseNativeStreamConfig {
    PulseNativeStreamConfig {
        direction: PulseNativeDirection::Capture,
        endpoint_name: None,
        media_name: "hex capture".into(),
        sample: stereo_float(),
        buffer: PulseNativeBufferAttributes {
            maximum_bytes: MAXIMUM_BYTES,
            target_bytes: 0,
            prebuffer_bytes: 0,
            minimum_request_bytes: 0,
            capture_fragment_bytes: FRAGMENT_BYTES,
        },
        start_corked: true,
    }
}

fn playback_buffer(tags: TagWriter) -> TagWriter {
    tags.u32(MAXIMUM_BYTES)
        .u32(TARGET_BYTES)
        .u32(PREBUFFER_BYTES)
        .u32(MINIMUM_REQUEST_BYTES)
}

fn created_reply(direction: PulseNativeDirection, channel: u32, format: u8) -> TagWriter {
    let tags = TagWriter::default().u32(channel).u32(APPLICATION_INDEX);
    let tags = match direction {
        PulseNativeDirection::Playback => playback_buffer(tags.u32(INITIAL_CREDIT)),
        PulseNativeDirection::Capture => tags.u32(MAXIMUM_BYTES).u32(FRAGMENT_BYTES),
    };
    tags.sample(format, RATE, &[FRONT_LEFT, FRONT_RIGHT])
        .u32(ENDPOINT_INDEX)
        .string(Some(ENDPOINT_NAME))
        .boolean(false)
        .usec(LATENCY_MICROS)
}

/// Create one stream and return its handle from the StreamCreated event.
fn create(
    server: &mut NativeServer,
    connection: &mut PulseNativeConnection,
    config: &PulseNativeStreamConfig,
    channel: u32,
) -> PulseNativeStream {
    let tag = connection.create_stream(config).unwrap();
    pump(connection).unwrap();
    let request = server.read_frame();
    assert_eq!(request.tag(), tag);
    server.reply(
        tag,
        created_reply(config.direction, channel, FLOAT_WIRE_FORMAT),
    );
    pump(connection).unwrap();
    match connection.next_event() {
        Some(PulseNativeEvent::StreamCreated {
            tag: created,
            state,
        }) => {
            assert_eq!(created, tag);
            state.stream
        }
        other => panic!("expected StreamCreated, got {other:?}"),
    }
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

fn scratch(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hex-h02-native");
    std::fs::create_dir_all(&directory).unwrap();
    directory.join(name)
}

#[test]
fn authentication_sends_the_exact_cookie_then_names_the_client_before_ready() {
    let (mut server, mut connection) = connect();
    assert_eq!(connection.state(), PulseNativeState::Authenticating);
    assert_eq!(
        connection.query(PulseNativeQuery::Server),
        Err(PulseNativeError::NotReady)
    );
    assert_eq!(
        connection.subscribe(SUBSCRIPTION_ALL),
        Err(PulseNativeError::NotReady)
    );
    pump(&mut connection).unwrap();
    let auth = server.read_frame();
    assert_eq!(auth.channel, NATIVE_INVALID_INDEX);
    assert_eq!(auth.command(), NATIVE_AUTH);
    let mut expected = TagWriter::default()
        .u32(PULSE_NATIVE_PROTOCOL_VERSION)
        .bytes;
    expected.push(b'x');
    expected.extend_from_slice(&(PULSE_NATIVE_COOKIE_BYTES as u32).to_be_bytes());
    expected.extend_from_slice(&[COOKIE_BYTE; PULSE_NATIVE_COOKIE_BYTES]);
    assert_eq!(auth.body(), expected.as_slice());
    server.reply(auth.tag(), TagWriter::default().u32(SERVER_PROTOCOL));
    pump(&mut connection).unwrap();
    assert_eq!(connection.state(), PulseNativeState::SettingClientName);
    let name = server.read_frame();
    assert_eq!(name.command(), NATIVE_SET_CLIENT_NAME);
    let body = String::from_utf8_lossy(name.body()).into_owned();
    assert!(body.contains("application.name") && body.contains(CLIENT_NAME));
    server.reply(name.tag(), TagWriter::default().u32(CLIENT_INDEX));
    pump(&mut connection).unwrap();
    assert_eq!(connection.state(), PulseNativeState::Ready);
    match connection.next_event() {
        Some(PulseNativeEvent::Ready {
            server_protocol,
            client_index,
        }) => assert_eq!(
            (server_protocol, client_index),
            (SERVER_PROTOCOL, CLIENT_INDEX)
        ),
        other => panic!("expected Ready, got {other:?}"),
    }
    assert!(connection.next_event().is_none());
    assert!(connection.streams().is_empty());
    // Diagnostics never show secret bytes.
    assert_eq!(format!("{:?}", cookie()), "PulseNativeCookie([redacted])");
    assert!(!format!("{connection:?}").contains(&COOKIE_BYTE.to_string()));
}

#[test]
fn cookie_files_and_client_names_are_validated_before_any_socket_traffic() {
    let exact = scratch("exact.cookie");
    std::fs::write(&exact, [COOKIE_BYTE; PULSE_NATIVE_COOKIE_BYTES]).unwrap();
    assert!(PulseNativeCookie::read_from(&exact).is_ok());
    let short = scratch("short.cookie");
    std::fs::write(&short, [COOKIE_BYTE; PULSE_NATIVE_COOKIE_BYTES - 1]).unwrap();
    assert_eq!(
        PulseNativeCookie::read_from(&short).err(),
        Some(PulseNativeError::InvalidCookie)
    );
    let long = scratch("long.cookie");
    std::fs::write(&long, [COOKIE_BYTE; PULSE_NATIVE_COOKIE_BYTES + 1]).unwrap();
    assert_eq!(
        PulseNativeCookie::read_from(&long).err(),
        Some(PulseNativeError::InvalidCookie)
    );
    assert!(matches!(
        PulseNativeCookie::read_from(scratch("missing.cookie")),
        Err(PulseNativeError::Io(_))
    ));
    let oversized = "n".repeat(MAX_PULSE_NATIVE_TEXT_BYTES + 1);
    for name in ["", "nul\0name", oversized.as_str()] {
        let (mut server, client) = NativeServer::pair();
        assert_eq!(
            PulseNativeConnection::from_stream(client, cookie(), name).err(),
            Some(PulseNativeError::InvalidText)
        );
        server.stream.set_nonblocking(true).unwrap();
        let mut probe = [0; 1];
        assert!(
            std::io::Read::read(&mut server.stream, &mut probe).is_ok_and(|read| read == 0),
            "a refused client sent bytes"
        );
    }
    // A missing socket path fails explicitly; nothing falls back to a default server.
    assert!(matches!(
        PulseNativeConnection::connect(scratch("absent.socket"), cookie(), CLIENT_NAME),
        Err(PulseNativeError::Io(_))
    ));
}

#[test]
fn authentication_refusals_fail_the_connection_and_keep_the_first_error() {
    let auth_reply = |reply: TagWriter| {
        let (mut server, mut connection) = connect();
        pump(&mut connection).unwrap();
        let auth = server.read_frame();
        server.send(native_command(2, auth.tag()).raw(&reply.bytes));
        let error = pump(&mut connection).unwrap_err();
        (connection, error)
    };
    let old = PULSE_NATIVE_PROTOCOL_VERSION - 1;
    let (mut connection, error) = auth_reply(TagWriter::default().u32(old));
    assert_eq!(error, PulseNativeError::UnsupportedVersion(old));
    assert_eq!(connection.state(), PulseNativeState::Failed);
    assert_eq!(
        connection.pump(),
        Err(PulseNativeError::UnsupportedVersion(old))
    );
    assert_eq!(
        connection.query(PulseNativeQuery::Sinks),
        Err(PulseNativeError::UnsupportedVersion(old))
    );
    let retired = connection.retire();
    assert_eq!(
        retired.failure,
        Some(PulseNativeError::UnsupportedVersion(old))
    );
    let flagged = SERVER_PROTOCOL | VERSION_FLAG_BIT;
    let (_, error) = auth_reply(TagWriter::default().u32(flagged));
    assert_eq!(error, PulseNativeError::UnsupportedFlags(flagged));
    // A daemon error to AUTH or SET_CLIENT_NAME is a connection failure.
    let (mut server, mut connection) = connect();
    pump(&mut connection).unwrap();
    let auth = server.read_frame();
    server.error(auth.tag(), ACCESS_DENIED);
    assert_eq!(
        pump(&mut connection),
        Err(PulseNativeError::Server(ACCESS_DENIED))
    );
    let (mut server, mut connection) = connect();
    pump(&mut connection).unwrap();
    let auth = server.read_frame();
    server.reply(auth.tag(), TagWriter::default().u32(SERVER_PROTOCOL));
    pump(&mut connection).unwrap();
    let name = server.read_frame();
    server.reply(name.tag(), TagWriter::default().u32(NATIVE_INVALID_INDEX));
    assert_eq!(
        pump(&mut connection),
        Err(PulseNativeError::Malformed("client index"))
    );
    assert_eq!(connection.state(), PulseNativeState::Failed);
}

#[test]
fn framing_reassembles_partial_frames_and_rejects_bad_descriptors() {
    let (mut server, mut connection) = ready();
    let tag = connection.query(PulseNativeQuery::Sinks).unwrap();
    pump(&mut connection).unwrap();
    let request = server.read_frame();
    assert_eq!((request.command(), request.tag()), (GET_SINKS, tag));
    assert!(request.body().is_empty());
    let payload = native_command(2, tag)
        .u32(ENDPOINT_INDEX)
        .string(Some(ENDPOINT_NAME))
        .bytes;
    let header = descriptor(payload.len(), NATIVE_INVALID_INDEX);
    let half = payload.len() / 2;
    server.send_raw(&header[..PARTIAL_HEADER_BYTES]);
    let report = connection.pump().unwrap();
    assert_eq!(report.read_bytes, PARTIAL_HEADER_BYTES);
    assert!(report.would_block && report.received_frames == 0);
    server.send_raw(&header[PARTIAL_HEADER_BYTES..]);
    server.send_raw(&payload[..half]);
    assert_eq!(connection.pump().unwrap().received_frames, 0);
    assert!(connection.next_event().is_none());
    server.send_raw(&payload[half..]);
    assert_eq!(connection.pump().unwrap().received_frames, 1);
    let (reply_tag, command, result) = reply_result(&mut connection);
    assert_eq!((reply_tag, command), (tag, GET_SINKS));
    let body = result.unwrap();
    let mut reader = PulseNativeTagReader::new(&body).unwrap();
    assert_eq!(
        reader.next_value().unwrap(),
        Some(PulseNativeValue::Unsigned32(ENDPOINT_INDEX))
    );
    assert_eq!(
        reader.next_value().unwrap(),
        Some(PulseNativeValue::String(Some(ENDPOINT_NAME)))
    );
    assert_eq!(reader.next_value().unwrap(), None);
    // Each malformed descriptor fails its connection.
    let mut flagged = descriptor(1, NATIVE_INVALID_INDEX);
    flagged[FLAGS_OFFSET..].copy_from_slice(&1_u32.to_be_bytes());
    let empty = descriptor(0, NATIVE_INVALID_INDEX);
    let huge = descriptor(MAX_PULSE_NATIVE_PACKET_BYTES + 1, NATIVE_INVALID_INDEX);
    let unmatched = native_command(2, tag + 100).bytes;
    let cases: Vec<(Vec<u8>, PulseNativeError)> = vec![
        (flagged.to_vec(), PulseNativeError::UnsupportedFlags(1)),
        (empty.to_vec(), PulseNativeError::Limit("incoming frame")),
        (huge.to_vec(), PulseNativeError::Limit("incoming frame")),
        (
            [
                descriptor(unmatched.len(), NATIVE_INVALID_INDEX).to_vec(),
                unmatched,
            ]
            .concat(),
            PulseNativeError::Malformed("unmatched reply"),
        ),
    ];
    for (bytes, expected) in cases {
        let (mut server, mut connection) = ready();
        server.send_raw(&bytes);
        assert_eq!(pump(&mut connection), Err(expected.clone()));
        assert_eq!(connection.state(), PulseNativeState::Failed);
        assert_eq!(connection.retire().failure, Some(expected));
    }
    let (server, mut connection) = ready();
    drop(server);
    assert_eq!(pump(&mut connection), Err(PulseNativeError::Disconnected));
}

#[test]
fn tag_reader_decodes_every_supported_value_and_rejects_malformed_tags() {
    let mut bytes = TagWriter::default()
        .string(Some("text"))
        .string(None)
        .u32(7)
        .boolean(true)
        .boolean(false)
        .usec(LATENCY_MICROS)
        .sample(SIGNED16_WIRE_FORMAT, RATE, &[FRONT_LEFT])
        .bytes;
    bytes.extend_from_slice(&[b'B', 9]);
    bytes.push(b'R');
    bytes.extend_from_slice(&u64::MAX.to_be_bytes());
    bytes.push(b'r');
    bytes.extend_from_slice(&(-2_i64).to_be_bytes());
    bytes.push(b'T');
    bytes.extend_from_slice(&5_u32.to_be_bytes());
    bytes.extend_from_slice(&999_999_u32.to_be_bytes());
    bytes.extend_from_slice(&[b'x', 0, 0, 0, 2, 0xaa, 0xbb]);
    bytes.extend_from_slice(&[b'v', 2]);
    bytes.extend_from_slice(&NORMAL_VOLUME.to_be_bytes());
    bytes.extend_from_slice(&0_u32.to_be_bytes());
    bytes.push(b'V');
    bytes.extend_from_slice(&NORMAL_VOLUME.to_be_bytes());
    bytes.push(b'P');
    bytes.extend_from_slice(&TagWriter::default().string(Some("key")).u32(2).bytes);
    bytes.extend_from_slice(&[b'x', 0, 0, 0, 2, b'v', 0, b'N']);
    let mut reader = PulseNativeTagReader::new(&bytes).unwrap();
    let mut values = Vec::new();
    while let Some(value) = reader.next_value().unwrap() {
        values.push(value);
    }
    assert!(reader.remaining().is_empty());
    assert_eq!(
        values,
        [
            PulseNativeValue::String(Some("text")),
            PulseNativeValue::String(None),
            PulseNativeValue::Unsigned32(7),
            PulseNativeValue::Boolean(true),
            PulseNativeValue::Boolean(false),
            PulseNativeValue::Microseconds(LATENCY_MICROS),
            PulseNativeValue::SampleSpec {
                format: SIGNED16_WIRE_FORMAT,
                channels: 1,
                rate: RATE
            },
            PulseNativeValue::ChannelMap(&[FRONT_LEFT]),
            PulseNativeValue::Unsigned8(9),
            PulseNativeValue::Unsigned64(u64::MAX),
            PulseNativeValue::Signed64(-2),
            PulseNativeValue::Timeval {
                seconds: 5,
                microseconds: 999_999
            },
            PulseNativeValue::Bytes(&[0xaa, 0xbb]),
            PulseNativeValue::ChannelVolumes(vec![NORMAL_VOLUME, 0]),
            PulseNativeValue::Volume(NORMAL_VOLUME),
            PulseNativeValue::Properties(vec![("key", b"v\0".as_slice())]),
        ]
    );
    let mut too_many_volumes = vec![b'v', MAX_PULSE_NATIVE_CHANNELS as u8 + 1];
    too_many_volumes.extend(std::iter::repeat_n(0, (MAX_PULSE_NATIVE_CHANNELS + 1) * 4));
    let mut duplicate = vec![b'P'];
    for _ in 0..2 {
        duplicate.extend_from_slice(&TagWriter::default().string(Some("key")).u32(1).bytes);
        duplicate.extend_from_slice(&[b'x', 0, 0, 0, 1, 0]);
    }
    duplicate.push(b'N');
    let malformed: Vec<(Vec<u8>, PulseNativeError)> = vec![
        (
            [
                vec![b'T'],
                1_u32.to_be_bytes().to_vec(),
                1_000_000_u32.to_be_bytes().to_vec(),
            ]
            .concat(),
            PulseNativeError::Malformed("timeval microseconds"),
        ),
        (duplicate, PulseNativeError::Malformed("duplicate property")),
        (
            vec![b'z'],
            PulseNativeError::Malformed("unsupported native tag"),
        ),
        (vec![b'm', 0], PulseNativeError::InvalidSampleSpec),
        (
            vec![
                b'a',
                FLOAT_WIRE_FORMAT,
                MAX_PULSE_NATIVE_CHANNELS as u8 + 1,
                0,
                0,
                0,
                1,
            ],
            PulseNativeError::InvalidSampleSpec,
        ),
        (too_many_volumes, PulseNativeError::Limit("volume channels")),
        (vec![b'L', 0, 0], PulseNativeError::Malformed("short tag")),
        (
            b"tunterminated".to_vec(),
            PulseNativeError::Limit("string bytes"),
        ),
    ];
    for (bytes, expected) in malformed {
        let mut reader = PulseNativeTagReader::new(&bytes).unwrap();
        assert_eq!(reader.next_value(), Err(expected));
    }
    let oversized = vec![0; MAX_PULSE_NATIVE_PACKET_BYTES + 1];
    assert_eq!(
        PulseNativeTagReader::new(&oversized).err(),
        Some(PulseNativeError::Limit("tag payload bytes"))
    );
}

#[test]
fn direct_commands_encode_exact_requests_and_return_owned_replies() {
    let (mut server, mut connection) = ready();
    let playback = PulseNativeDirection::Playback;
    let capture = PulseNativeDirection::Capture;
    let tags = [
        connection
            .set_volume(playback, ENDPOINT_NAME, &[NORMAL_VOLUME, 0])
            .unwrap(),
        connection.set_muted(capture, "hex-mic", true).unwrap(),
        connection.set_default(playback, ENDPOINT_NAME).unwrap(),
        connection.set_port(capture, "hex-mic", "mic-port").unwrap(),
        connection
            .set_card_profile("hex-card", "output:analog-stereo")
            .unwrap(),
        connection
            .move_application_stream(playback, APPLICATION_INDEX, ENDPOINT_NAME)
            .unwrap(),
    ];
    pump(&mut connection).unwrap();
    let frames: Vec<NativeFrame> = tags.iter().map(|_| server.read_frame()).collect();
    let mut volume = TagWriter::default()
        .u32(NATIVE_INVALID_INDEX)
        .string(Some(ENDPOINT_NAME))
        .bytes;
    volume.extend_from_slice(&[b'v', 2]);
    volume.extend_from_slice(&NORMAL_VOLUME.to_be_bytes());
    volume.extend_from_slice(&0_u32.to_be_bytes());
    let expected: [(u32, Vec<u8>); 6] = [
        (SET_SINK_VOLUME, volume),
        (
            SET_SOURCE_MUTE,
            TagWriter::default()
                .u32(NATIVE_INVALID_INDEX)
                .string(Some("hex-mic"))
                .boolean(true)
                .bytes,
        ),
        (
            SET_DEFAULT_SINK,
            TagWriter::default().string(Some(ENDPOINT_NAME)).bytes,
        ),
        (
            SET_SOURCE_PORT,
            TagWriter::default()
                .u32(NATIVE_INVALID_INDEX)
                .string(Some("hex-mic"))
                .string(Some("mic-port"))
                .bytes,
        ),
        (
            SET_CARD_PROFILE,
            TagWriter::default()
                .u32(NATIVE_INVALID_INDEX)
                .string(Some("hex-card"))
                .string(Some("output:analog-stereo"))
                .bytes,
        ),
        (
            MOVE_SINK_INPUT,
            TagWriter::default()
                .u32(APPLICATION_INDEX)
                .u32(NATIVE_INVALID_INDEX)
                .string(Some(ENDPOINT_NAME))
                .bytes,
        ),
    ];
    for ((frame, tag), (command, body)) in frames.iter().zip(tags).zip(expected) {
        assert_eq!((frame.command(), frame.tag()), (command, tag));
        assert_eq!(frame.body(), body.as_slice());
    }
    server.reply(tags[0], TagWriter::default());
    server.error(tags[1], NO_ENTITY);
    pump(&mut connection).unwrap();
    assert_eq!(
        reply_result(&mut connection),
        (tags[0], SET_SINK_VOLUME, Ok(Vec::new()))
    );
    assert_eq!(
        reply_result(&mut connection),
        (tags[1], SET_SOURCE_MUTE, Err(NO_ENTITY))
    );
    // Local validation refuses before queuing anything.
    let too_many = vec![NORMAL_VOLUME; MAX_PULSE_NATIVE_CHANNELS + 1];
    for volumes in [&[][..], &too_many[..], &[u32::MAX][..]] {
        assert_eq!(
            connection.set_volume(playback, ENDPOINT_NAME, volumes),
            Err(PulseNativeError::InvalidBuffer)
        );
    }
    assert_eq!(
        connection.set_default(playback, ""),
        Err(PulseNativeError::InvalidText)
    );
    assert_eq!(
        connection.move_application_stream(playback, NATIVE_INVALID_INDEX, ENDPOINT_NAME),
        Err(PulseNativeError::UnknownStream)
    );
    assert_eq!(connection.pump().unwrap().written_bytes, 0);
}

#[test]
fn stream_creation_negotiates_the_exact_sample_spec_and_scopes_handles_to_one_connection() {
    let (mut server, mut connection) = ready();
    let config = playback_config();
    let tag = connection.create_stream(&config).unwrap();
    pump(&mut connection).unwrap();
    let request = server.read_frame();
    assert_eq!(request.command(), CREATE_PLAYBACK);
    let prefix = TagWriter::default()
        .sample(FLOAT_WIRE_FORMAT, RATE, &[FRONT_LEFT, FRONT_RIGHT])
        .u32(NATIVE_INVALID_INDEX)
        .string(Some(ENDPOINT_NAME))
        .u32(MAXIMUM_BYTES)
        .boolean(false)
        .u32(TARGET_BYTES)
        .u32(PREBUFFER_BYTES)
        .u32(MINIMUM_REQUEST_BYTES)
        .bytes;
    assert_eq!(&request.body()[..prefix.len()], prefix.as_slice());
    server.reply(
        tag,
        created_reply(
            PulseNativeDirection::Playback,
            PLAYBACK_CHANNEL,
            FLOAT_WIRE_FORMAT,
        ),
    );
    pump(&mut connection).unwrap();
    let state = match connection.next_event() {
        Some(PulseNativeEvent::StreamCreated { state, .. }) => state,
        other => panic!("expected StreamCreated, got {other:?}"),
    };
    assert_eq!(state.stream.channel(), PLAYBACK_CHANNEL);
    assert_eq!(state.stream.direction(), PulseNativeDirection::Playback);
    assert_eq!(state.application_stream_index, APPLICATION_INDEX);
    assert_eq!(
        (state.endpoint_index, state.endpoint_name.as_str()),
        (ENDPOINT_INDEX, ENDPOINT_NAME)
    );
    assert_eq!(state.sample, config.sample);
    assert_eq!(state.buffer, config.buffer);
    assert_eq!(state.configured_latency_micros, LATENCY_MICROS);
    assert_eq!(state.playback_credit_bytes, u64::from(INITIAL_CREDIT));
    assert!(!state.corked && !state.suspended && state.control_pending.is_none());
    assert_eq!(connection.streams().len(), 1);
    assert_eq!(
        connection.stream_state(&state.stream).unwrap().stream,
        state.stream
    );
    // A handle from another connection is foreign even with the same channel.
    let (mut other_server, mut other) = ready();
    let foreign = create(
        &mut other_server,
        &mut other,
        &playback_config(),
        PLAYBACK_CHANNEL,
    );
    assert_ne!(foreign, state.stream);
    assert_eq!(
        connection.stream_state(&foreign).err(),
        Some(PulseNativeError::ForeignStream)
    );
    // Invalid configurations are refused before queuing.
    let mutate = |edit: fn(&mut PulseNativeStreamConfig)| {
        let mut config = playback_config();
        edit(&mut config);
        config
    };
    let invalid: [(PulseNativeStreamConfig, PulseNativeError); 7] = [
        (
            mutate(|c| c.sample.rate = 0),
            PulseNativeError::InvalidSampleSpec,
        ),
        (
            mutate(|c| c.sample.positions = vec![FRONT_LEFT, FRONT_LEFT]),
            PulseNativeError::InvalidSampleSpec,
        ),
        (
            mutate(|c| c.sample.positions.clear()),
            PulseNativeError::InvalidSampleSpec,
        ),
        (
            mutate(|c| c.buffer.maximum_bytes = 0),
            PulseNativeError::InvalidBuffer,
        ),
        (
            mutate(|c| c.buffer.maximum_bytes = MAXIMUM_BYTES + 1),
            PulseNativeError::InvalidBuffer,
        ),
        (
            mutate(|c| c.buffer.prebuffer_bytes = TARGET_BYTES + FRAME_BYTES as u32),
            PulseNativeError::InvalidBuffer,
        ),
        (
            mutate(|c| c.media_name.clear()),
            PulseNativeError::InvalidText,
        ),
    ];
    for (config, expected) in invalid {
        assert_eq!(connection.create_stream(&config), Err(expected));
    }
    let mut capture = capture_config();
    capture.buffer.capture_fragment_bytes = 0;
    assert_eq!(
        connection.create_stream(&capture),
        Err(PulseNativeError::InvalidBuffer)
    );
    assert_eq!(connection.pump().unwrap().written_bytes, 0);
    // A reply that changes the negotiated sample spec fails the connection.
    let tag = connection.create_stream(&config).unwrap();
    pump(&mut connection).unwrap();
    server.read_frame();
    server.reply(
        tag,
        created_reply(
            PulseNativeDirection::Playback,
            PLAYBACK_CHANNEL + 1,
            SIGNED16_WIRE_FORMAT,
        ),
    );
    assert_eq!(
        pump(&mut connection),
        Err(PulseNativeError::Malformed("changed sample specification"))
    );
}

#[test]
fn playback_copies_pcm_only_within_server_credit_and_reports_sent_bytes() {
    let (mut server, mut connection) = ready();
    let stream = create(
        &mut server,
        &mut connection,
        &playback_config(),
        PLAYBACK_CHANNEL,
    );
    let credit = INITIAL_CREDIT as usize;
    let too_much = vec![1; credit + FRAME_BYTES];
    let rejected = connection
        .queue_playback(&stream, too_much.clone())
        .unwrap_err();
    assert_eq!(rejected.reason, PulseNativeError::NoPlaybackCredit);
    assert_eq!(
        rejected.bytes, too_much,
        "the caller's PCM was not returned"
    );
    for bytes in [vec![], vec![1; FRAME_BYTES - 1]] {
        let rejected = connection
            .queue_playback(&stream, bytes.clone())
            .unwrap_err();
        assert_eq!(
            (rejected.reason, rejected.bytes),
            (PulseNativeError::InvalidBuffer, bytes)
        );
    }
    let pcm: Vec<u8> = (0..credit as u8).collect();
    connection.queue_playback(&stream, pcm.clone()).unwrap();
    assert_eq!(
        connection
            .stream_state(&stream)
            .unwrap()
            .playback_credit_bytes,
        0
    );
    pump(&mut connection).unwrap();
    let frame = server.read_frame();
    assert_eq!(
        (frame.channel, frame.payload.clone()),
        (PLAYBACK_CHANNEL, pcm.clone())
    );
    match connection.next_event() {
        Some(PulseNativeEvent::PlaybackSent {
            stream: sent,
            bytes,
        }) => {
            assert_eq!((sent, bytes), (stream.clone(), pcm));
        }
        other => panic!("expected PlaybackSent, got {other:?}"),
    }
    // The server grants more credit with REQUEST.
    let grant = (2 * FRAME_BYTES) as u32;
    server.send(
        native_command(REQUEST, NATIVE_INVALID_INDEX)
            .u32(PLAYBACK_CHANNEL)
            .u32(grant),
    );
    pump(&mut connection).unwrap();
    match connection.next_event() {
        Some(PulseNativeEvent::PlaybackCredit {
            additional_bytes,
            available_bytes,
            ..
        }) => assert_eq!(
            (additional_bytes, available_bytes),
            (grant, u64::from(grant))
        ),
        other => panic!("expected PlaybackCredit, got {other:?}"),
    }
    // Queued, unsent PCM can be cancelled and its credit restored.
    connection
        .queue_playback(&stream, vec![2; FRAME_BYTES])
        .unwrap();
    connection
        .queue_playback(&stream, vec![3; FRAME_BYTES])
        .unwrap();
    assert_eq!(
        connection.control_stream(&stream, PulseNativeStreamControl::Flush),
        Err(PulseNativeError::StreamBusy)
    );
    let returned = connection.cancel_queued_playback(&stream).unwrap();
    assert_eq!(returned, [vec![2; FRAME_BYTES], vec![3; FRAME_BYTES]]);
    assert_eq!(
        connection
            .stream_state(&stream)
            .unwrap()
            .playback_credit_bytes,
        u64::from(grant)
    );
    assert_eq!(connection.pump().unwrap().written_bytes, 0);
}

#[test]
fn capture_streams_deliver_owned_frame_aligned_payloads() {
    let (mut server, mut connection) = ready();
    let stream = create(
        &mut server,
        &mut connection,
        &capture_config(),
        CAPTURE_CHANNEL,
    );
    let state = connection.stream_state(&stream).unwrap();
    assert!(state.corked, "start_corked is retained");
    assert_eq!(state.playback_credit_bytes, 0);
    assert_eq!(state.buffer.capture_fragment_bytes, FRAGMENT_BYTES);
    let pcm: Vec<u8> = (0..2 * FRAME_BYTES as u8).collect();
    server.send_frame(CAPTURE_CHANNEL, &pcm);
    pump(&mut connection).unwrap();
    match connection.next_event() {
        Some(PulseNativeEvent::Captured {
            stream: from,
            bytes,
        }) => {
            assert_eq!((from, bytes), (stream.clone(), pcm));
        }
        other => panic!("expected Captured, got {other:?}"),
    }
    assert_eq!(
        connection.control_stream(&stream, PulseNativeStreamControl::Drain),
        Err(PulseNativeError::InvalidBuffer)
    );
    let rejected = connection
        .queue_playback(&stream, vec![0; FRAME_BYTES])
        .unwrap_err();
    assert_eq!(rejected.reason, PulseNativeError::InvalidBuffer);
    server.send_frame(CAPTURE_CHANNEL, &[0; FRAME_BYTES - 2]);
    assert_eq!(
        pump(&mut connection),
        Err(PulseNativeError::Malformed("unaligned capture"))
    );
}

#[test]
fn stream_controls_hold_one_pending_barrier_and_delete_retires_the_handle() {
    let (mut server, mut connection) = ready();
    let stream = create(
        &mut server,
        &mut connection,
        &playback_config(),
        PLAYBACK_CHANNEL,
    );
    let cork = connection
        .control_stream(&stream, PulseNativeStreamControl::Cork(true))
        .unwrap();
    assert_eq!(
        connection.stream_state(&stream).unwrap().control_pending,
        Some(cork)
    );
    assert_eq!(
        connection.control_stream(&stream, PulseNativeStreamControl::Flush),
        Err(PulseNativeError::StreamBusy)
    );
    let rejected = connection
        .queue_playback(&stream, vec![0; FRAME_BYTES])
        .unwrap_err();
    assert_eq!(rejected.reason, PulseNativeError::StreamBusy);
    pump(&mut connection).unwrap();
    let frame = server.read_frame();
    assert_eq!(frame.command(), CORK_PLAYBACK);
    assert_eq!(
        frame.body(),
        TagWriter::default()
            .u32(PLAYBACK_CHANNEL)
            .boolean(true)
            .bytes
    );
    server.reply(cork, TagWriter::default());
    pump(&mut connection).unwrap();
    assert_eq!(
        reply_result(&mut connection),
        (cork, CORK_PLAYBACK, Ok(Vec::new()))
    );
    let state = connection.stream_state(&stream).unwrap();
    assert!(state.corked && state.control_pending.is_none());
    for (control, command) in [
        (PulseNativeStreamControl::Flush, FLUSH_PLAYBACK),
        (PulseNativeStreamControl::Drain, DRAIN_PLAYBACK),
    ] {
        let tag = connection.control_stream(&stream, control).unwrap();
        pump(&mut connection).unwrap();
        assert_eq!(server.read_frame().command(), command);
        server.error(tag, NO_ENTITY);
        pump(&mut connection).unwrap();
        assert_eq!(
            reply_result(&mut connection),
            (tag, command, Err(NO_ENTITY))
        );
        assert!(
            connection
                .stream_state(&stream)
                .unwrap()
                .control_pending
                .is_none()
        );
    }
    // Server notices update the retained stream state.
    server.send(native_command(STARTED, NATIVE_INVALID_INDEX).u32(PLAYBACK_CHANNEL));
    server.send(native_command(UNDERFLOW, NATIVE_INVALID_INDEX).u32(PLAYBACK_CHANNEL));
    server.send(
        native_command(PLAYBACK_SUSPENDED, NATIVE_INVALID_INDEX)
            .u32(PLAYBACK_CHANNEL)
            .boolean(true),
    );
    let moved = native_command(PLAYBACK_MOVED, NATIVE_INVALID_INDEX)
        .u32(PLAYBACK_CHANNEL)
        .u32(MOVED_ENDPOINT_INDEX)
        .string(Some(MOVED_ENDPOINT_NAME))
        .boolean(false);
    server.send(playback_buffer(moved).usec(LATENCY_MICROS));
    pump(&mut connection).unwrap();
    let notices: Vec<PulseNativeStreamNotice> = std::iter::from_fn(|| connection.next_event())
        .map(|event| match event {
            PulseNativeEvent::StreamNotice { notice, .. } => notice,
            other => panic!("expected StreamNotice, got {other:?}"),
        })
        .collect();
    assert_eq!(
        notices,
        [
            PulseNativeStreamNotice::Started,
            PulseNativeStreamNotice::Underflow,
            PulseNativeStreamNotice::Suspended(true),
            PulseNativeStreamNotice::Moved
        ]
    );
    let state = connection.stream_state(&stream).unwrap();
    assert_eq!(
        (
            state.endpoint_index,
            state.endpoint_name.as_str(),
            state.suspended
        ),
        (MOVED_ENDPOINT_INDEX, MOVED_ENDPOINT_NAME, false)
    );
    let delete = connection
        .control_stream(&stream, PulseNativeStreamControl::Delete)
        .unwrap();
    pump(&mut connection).unwrap();
    assert_eq!(server.read_frame().command(), DELETE_PLAYBACK);
    server.reply(delete, TagWriter::default());
    pump(&mut connection).unwrap();
    assert_eq!(reply_result(&mut connection).1, DELETE_PLAYBACK);
    assert!(connection.streams().is_empty());
    assert_eq!(
        connection.stream_state(&stream).err(),
        Some(PulseNativeError::UnknownStream)
    );
    // A server-killed stream fails the whole connection explicitly.
    let (mut server, mut connection) = ready();
    create(
        &mut server,
        &mut connection,
        &playback_config(),
        PLAYBACK_CHANNEL,
    );
    server.send(native_command(PLAYBACK_KILLED, NATIVE_INVALID_INDEX).u32(PLAYBACK_CHANNEL));
    assert_eq!(pump(&mut connection), Err(PulseNativeError::StreamKilled));
    assert_eq!(connection.state(), PulseNativeState::Failed);
}

#[test]
fn subscriptions_validate_the_mask_and_queue_bounded_typed_change_notices() {
    let (mut server, mut connection) = ready();
    assert_eq!(
        connection.subscribe(SUBSCRIPTION_ALL + 1),
        Err(PulseNativeError::UnsupportedFlags(SUBSCRIPTION_ALL + 1))
    );
    let tag = connection.subscribe(SUBSCRIPTION_ALL).unwrap();
    pump(&mut connection).unwrap();
    let frame = server.read_frame();
    assert_eq!(frame.command(), SUBSCRIBE);
    assert_eq!(
        frame.body(),
        TagWriter::default().u32(SUBSCRIPTION_ALL).bytes
    );
    server.reply(tag, TagWriter::default());
    let event = |kind: u32, index: u32| {
        native_command(SUBSCRIBE_EVENT, NATIVE_INVALID_INDEX)
            .u32(kind)
            .u32(index)
    };
    server.send(event(SUBSCRIPTION_SINK_CHANGED, ENDPOINT_INDEX));
    server.send(event(SUBSCRIPTION_SOURCE_REMOVED, 7));
    server.send(event(SUBSCRIPTION_CARD_NEW, 1));
    pump(&mut connection).unwrap();
    assert_eq!(
        reply_result(&mut connection),
        (tag, SUBSCRIBE, Ok(Vec::new()))
    );
    let notices: Vec<(u8, PulseNativeChange, u32)> = std::iter::from_fn(|| connection.next_event())
        .map(|event| match event {
            PulseNativeEvent::Subscription {
                facility,
                operation,
                index,
            } => (facility, operation, index),
            other => panic!("expected Subscription, got {other:?}"),
        })
        .collect();
    assert_eq!(
        notices,
        [
            (0, PulseNativeChange::Changed, ENDPOINT_INDEX),
            (1, PulseNativeChange::Removed, 7),
            (9, PulseNativeChange::New, 1)
        ]
    );
    // The event queue is bounded: reading stops and reports backpressure until drained.
    for index in 0..(MAX_PULSE_NATIVE_EVENTS + EXTRA_EVENTS) as u32 {
        server.send(event(SUBSCRIPTION_SINK_CHANGED, index));
    }
    let mut backpressured = false;
    for _ in 0..PUMP_ROUNDS {
        backpressured |= connection.pump().unwrap().backpressured;
    }
    assert!(backpressured);
    let first: Vec<_> = std::iter::from_fn(|| connection.next_event()).collect();
    assert_eq!(first.len(), MAX_PULSE_NATIVE_EVENTS);
    pump(&mut connection).unwrap();
    assert_eq!(
        std::iter::from_fn(|| connection.next_event()).count(),
        EXTRA_EVENTS
    );
    server.send(event(SUBSCRIPTION_BAD_FACILITY, 0));
    assert_eq!(
        pump(&mut connection),
        Err(PulseNativeError::Malformed("subscription event"))
    );
}

#[test]
fn retirement_returns_pending_requests_unsent_pcm_and_partial_receive_state() {
    let (mut server, mut connection) = ready();
    let stream = create(
        &mut server,
        &mut connection,
        &playback_config(),
        PLAYBACK_CHANNEL,
    );
    let queued = connection.query(PulseNativeQuery::Cards).unwrap();
    let cancelled = connection.cancel_queued_request(queued).unwrap().unwrap();
    assert_eq!(
        (cancelled.tag, cancelled.wire_bytes_sent, cancelled.creating),
        (queued, 0, None)
    );
    assert_eq!(connection.cancel_queued_request(queued), Ok(None));
    let sent = connection
        .set_default(PulseNativeDirection::Playback, ENDPOINT_NAME)
        .unwrap();
    pump(&mut connection).unwrap();
    let frame = server.read_frame();
    assert_eq!(
        connection.cancel_queued_request(sent),
        Ok(None),
        "sent work was cancelled"
    );
    // One pump writes the queued create request and reads a partial frame.
    let creating = connection.create_stream(&capture_config()).unwrap();
    let header = descriptor(PARTIAL_PAYLOAD_BYTES + 1, NATIVE_INVALID_INDEX);
    server.send_raw(&header);
    server.send_raw(&[0; PARTIAL_PAYLOAD_BYTES]);
    let report = connection.pump().unwrap();
    assert_eq!(report.read_bytes, header.len() + PARTIAL_PAYLOAD_BYTES);
    assert_eq!(report.received_frames, 0);
    let pcm = vec![4; FRAME_BYTES];
    connection.queue_playback(&stream, pcm.clone()).unwrap();
    let retired = connection.retire();
    assert_eq!(retired.failure, None);
    assert_eq!(retired.partial_header, header);
    assert_eq!(retired.partial_payload, [0; PARTIAL_PAYLOAD_BYTES]);
    assert_eq!(retired.expected_payload_bytes, PARTIAL_PAYLOAD_BYTES + 1);
    let requests: Vec<_> = retired.requests.iter().map(|request| request.tag).collect();
    assert_eq!(requests, [sent, creating]);
    assert_eq!(
        retired.requests[0].wire_bytes_sent,
        frame.payload.len() + NATIVE_DESCRIPTOR_BYTES
    );
    assert_eq!(retired.requests[1].command, CREATE_CAPTURE);
    assert_eq!(retired.requests[1].creating, Some(capture_config()));
    assert_eq!(retired.playback.len(), 1);
    let pending = &retired.playback[0];
    assert_eq!(pending.stream, stream);
    assert_eq!(pending.bytes, pcm);
    assert_eq!(
        (pending.header_bytes_sent, pending.payload_bytes_sent),
        (0, 0)
    );
    let (server, mut connection) = ready();
    drop(server);
    assert_eq!(pump(&mut connection), Err(PulseNativeError::Disconnected));
    let retired = connection.retire();
    assert_eq!(retired.failure, Some(PulseNativeError::Disconnected));
    assert!(retired.requests.is_empty() && retired.playback.is_empty());
}

#[test]
fn large_playback_is_written_in_bounded_turns_and_retirement_keeps_exact_socket_progress() {
    let (mut server, mut connection) = ready();
    let stream = create(
        &mut server,
        &mut connection,
        &playback_config(),
        PLAYBACK_CHANNEL,
    );
    let packet = MAX_PULSE_NATIVE_PACKET_BYTES;
    let grant = u32::try_from(MAX_PULSE_NATIVE_QUEUED_BYTES).unwrap();
    server.send(
        native_command(REQUEST, NATIVE_INVALID_INDEX)
            .u32(PLAYBACK_CHANNEL)
            .u32(grant),
    );
    pump(&mut connection).unwrap();
    assert!(matches!(
        connection.next_event(),
        Some(PulseNativeEvent::PlaybackCredit { .. })
    ));
    // Oversized packets and queue overflow return the caller's bytes with the reason.
    let oversized = connection
        .queue_playback(&stream, vec![0; packet + FRAME_BYTES])
        .unwrap_err();
    assert_eq!(oversized.reason, PulseNativeError::Limit("packet bytes"));
    assert_eq!(oversized.bytes.len(), packet + FRAME_BYTES);
    let mut queued = 0;
    let overflow = loop {
        match connection.queue_playback(&stream, vec![1; packet]) {
            Ok(()) => queued += 1,
            Err(rejection) => break rejection,
        }
    };
    assert_eq!(overflow.reason, PulseNativeError::Backpressure);
    assert_eq!(overflow.bytes, vec![1; packet]);
    assert!(queued >= 1);
    // One pump writes at most its byte budget, leaving a partially sent packet.
    let report = connection.pump().unwrap();
    assert!(report.written_bytes > 0 && report.written_bytes <= PUMP_BYTE_BUDGET);
    assert_eq!(
        connection.cancel_queued_playback(&stream),
        Err(PulseNativeError::StreamBusy),
        "partially sent PCM cannot be cancelled"
    );
    let retired = connection.retire();
    let sent: usize = retired
        .playback
        .iter()
        .map(|pending| pending.header_bytes_sent + pending.payload_bytes_sent)
        .sum();
    assert_eq!(sent, report.written_bytes);
    assert_eq!(retired.playback.len(), queued);
    assert_eq!(
        retired.playback[0].header_bytes_sent,
        NATIVE_DESCRIPTOR_BYTES
    );
    assert!(retired.playback[0].payload_bytes_sent < packet);
    assert!(
        retired
            .playback
            .iter()
            .all(|pending| pending.stream == stream)
    );
    assert!(
        retired.playback[1..]
            .iter()
            .all(|pending| pending.header_bytes_sent == 0 && pending.payload_bytes_sent == 0)
    );
}
