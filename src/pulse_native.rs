//! Bounded PulseAudio native Unix-socket connection (protocol 16) and PCM streams.

#![cfg(unix)]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::fs::File;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

pub const PULSE_NATIVE_PROTOCOL_VERSION: u32 = 16;
pub const PULSE_NATIVE_COOKIE_BYTES: usize = 256;
pub(crate) const MAX_PULSE_NATIVE_PACKET_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_PULSE_NATIVE_QUEUED_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_PULSE_NATIVE_EVENT_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_PULSE_NATIVE_EVENTS: usize = 128;
pub(crate) const MAX_PULSE_NATIVE_CHANNELS: usize = 32;
pub(crate) const MAX_PULSE_NATIVE_TEXT_BYTES: usize = 1024;
pub(crate) const PULSE_NATIVE_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

const DESCRIPTOR_BYTES: usize = 20;
const WORD_BYTES: usize = 4;
const PUMP_IO_TURNS: usize = 64;
const PUMP_BYTE_BUDGET: usize = 256 * 1024;
const INVALID_INDEX: u32 = u32::MAX;
const PROTOCOL_VERSION_MASK: u32 = 0xffff;
const MAX_SAMPLE_RATE: u32 = 384_000;
const MAX_CHANNEL_POSITION: u8 = 50;
const MAX_CREDIT_BYTES: u64 = u32::MAX as u64;
const NORMAL_VOLUME: u32 = 65_536;
const MAX_RAW_VOLUME: u32 = u32::MAX / 2;
const SUBSCRIPTION_MASK: u32 = 0x02ff;
const EXACT_STREAM_FLAGS: [bool; 7] = [true, true, false, false, false, false, false];
const METER_STREAM_FLAGS: [bool; 7] = [false, false, false, false, false, true, false];

const ERROR: u32 = 0;
const REPLY: u32 = 2;
const CREATE_PLAYBACK: u32 = 3;
const DELETE_PLAYBACK: u32 = 4;
const CREATE_CAPTURE: u32 = 5;
const DELETE_CAPTURE: u32 = 6;
const AUTH: u32 = 8;
const SET_CLIENT_NAME: u32 = 9;
const DRAIN_PLAYBACK: u32 = 12;
const GET_SERVER_INFO: u32 = 20;
const GET_SINKS: u32 = 22;
const GET_SOURCES: u32 = 24;
const GET_SINK_INPUTS: u32 = 30;
const GET_SOURCE_OUTPUTS: u32 = 32;
const SUBSCRIBE: u32 = 35;
const SET_SINK_VOLUME: u32 = 36;
const SET_SINK_INPUT_VOLUME: u32 = 37;
const SET_SOURCE_VOLUME: u32 = 38;
const SET_SINK_MUTE: u32 = 39;
const SET_SOURCE_MUTE: u32 = 40;
const CORK_PLAYBACK: u32 = 41;
const FLUSH_PLAYBACK: u32 = 42;
const SET_DEFAULT_SINK: u32 = 44;
const SET_DEFAULT_SOURCE: u32 = 45;
const CORK_CAPTURE: u32 = 58;
const FLUSH_CAPTURE: u32 = 59;
const REQUEST: u32 = 61;
const OVERFLOW: u32 = 62;
const UNDERFLOW: u32 = 63;
const PLAYBACK_KILLED: u32 = 64;
const CAPTURE_KILLED: u32 = 65;
const SUBSCRIBE_EVENT: u32 = 66;
const SET_SINK_INPUT_MUTE: u32 = 69;
const PLAYBACK_SUSPENDED: u32 = 76;
const CAPTURE_SUSPENDED: u32 = 77;
const PLAYBACK_MOVED: u32 = 78;
const CAPTURE_MOVED: u32 = 79;
const STARTED: u32 = 86;
const EXTENSION: u32 = 87;
const GET_CARDS: u32 = 89;
const PLAYBACK_BUFFER_CHANGED: u32 = 94;
const CAPTURE_BUFFER_CHANGED: u32 = 95;
const SET_SOURCE_OUTPUT_VOLUME: u32 = 98;
const SET_SOURCE_OUTPUT_MUTE: u32 = 99;
const SAVED_VOLUMES: &str = "module-stream-restore";
const SAVED_READ: u32 = 1;
const SAVED_WRITE: u32 = 2;
const SAVED_REPLACE: u32 = 2;

pub type PulseNativeError = ToolkitError;

fn malformed(msg: &str) -> PulseNativeError { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("pulse native: malformed: {msg}")) }
fn limit_err(msg: &str) -> PulseNativeError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, format!("pulse native: limit: {msg}")) }
fn invalid(msg: &'static str) -> PulseNativeError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, msg) }
fn unsup_flags(flags: u32) -> PulseNativeError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("pulse native: unsupported flags: {flags:?}")) }
fn io_error(e: std::io::Error) -> PulseNativeError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("pulse native: io: {:?}", e.to_string())) }

pub struct PulseNativeCookie([u8; PULSE_NATIVE_COOKIE_BYTES]);

impl PulseNativeCookie {
    pub fn from_bytes(bytes: [u8; PULSE_NATIVE_COOKIE_BYTES]) -> Self { Self(bytes) }
    pub fn read_from(path: impl AsRef<Path>) -> Result<Self, PulseNativeError> {
        let mut file = File::open(path).map_err(io_error)?;
        let mut bytes = [0; PULSE_NATIVE_COOKIE_BYTES];
        file.read_exact(&mut bytes).map_err(|_| invalid("pulse native: invalid cookie"))?;
        let mut extra = [0];
        if file.read(&mut extra).map_err(io_error)? != 0 { return Err(invalid("pulse native: invalid cookie")); }
        Ok(Self(bytes))
    }
}
impl fmt::Debug for PulseNativeCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("PulseNativeCookie([redacted])") }
}
impl Drop for PulseNativeCookie {
    fn drop(&mut self) { self.0.fill(0); }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PulseNativeDirection { Playback, Capture }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PulseNativeSampleFormat { Signed16LittleEndian, Float32LittleEndian }

impl PulseNativeSampleFormat {
    fn wire(self) -> u8 { match self { Self::Signed16LittleEndian => 3, Self::Float32LittleEndian => 5 } }
    fn sample_bytes(self) -> usize { match self { Self::Signed16LittleEndian => 2, Self::Float32LittleEndian => 4 } }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PulseNativeSampleSpec { pub format: PulseNativeSampleFormat, pub rate: u32, pub positions: Vec<u8> }

impl PulseNativeSampleSpec {
    pub fn validate(&self) -> Result<(), PulseNativeError> {
        if self.rate == 0 || self.rate > MAX_SAMPLE_RATE || self.positions.is_empty()
            || self.positions.len() > MAX_PULSE_NATIVE_CHANNELS
            || self.positions.iter().enumerate().any(|(i, p)| *p > MAX_CHANNEL_POSITION || self.positions[..i].contains(p))
        {
            return Err(invalid("pulse native: invalid sample spec"));
        }
        Ok(())
    }
    pub fn frame_bytes(&self) -> usize { self.format.sample_bytes() * self.positions.len() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PulseNativeBufferAttributes {
    pub maximum_bytes: u32,
    pub target_bytes: u32,
    pub prebuffer_bytes: u32,
    pub minimum_request_bytes: u32,
    pub capture_fragment_bytes: u32,
}

impl PulseNativeBufferAttributes {
    fn validate(self, frame_bytes: usize, direction: PulseNativeDirection) -> Result<(), PulseNativeError> {
        let max = self.maximum_bytes as usize;
        if max == 0 || max > MAX_PULSE_NATIVE_QUEUED_BYTES || max % frame_bytes != 0 {
            return Err(invalid("pulse native: invalid buffer"));
        }
        let fields = match direction {
            PulseNativeDirection::Playback => [self.target_bytes, self.prebuffer_bytes, self.minimum_request_bytes],
            PulseNativeDirection::Capture => [self.capture_fragment_bytes; 3],
        };
        let bad = fields.iter().any(|v| *v > self.maximum_bytes || *v as usize % frame_bytes != 0)
            || match direction {
                PulseNativeDirection::Playback => self.target_bytes == 0 || self.minimum_request_bytes == 0 || self.prebuffer_bytes > self.target_bytes,
                PulseNativeDirection::Capture => self.capture_fragment_bytes == 0 || self.capture_fragment_bytes as usize > MAX_PULSE_NATIVE_PACKET_BYTES,
            };
        if bad { return Err(invalid("pulse native: invalid buffer")); }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PulseNativeStreamConfig {
    pub direction: PulseNativeDirection,
    pub endpoint_name: Option<String>,
    pub media_name: String,
    pub sample: PulseNativeSampleSpec,
    pub buffer: PulseNativeBufferAttributes,
    pub start_corked: bool,
}

#[derive(Clone, Debug)]
pub struct PulseNativeStream { owner: Weak<()>, identity: u32, channel: u32, direction: PulseNativeDirection }
impl PulseNativeStream {
    pub fn channel(&self) -> u32 { self.channel }
    pub fn direction(&self) -> PulseNativeDirection { self.direction }
}
impl PartialEq for PulseNativeStream {
    fn eq(&self, o: &Self) -> bool {
        Weak::ptr_eq(&self.owner, &o.owner) && self.identity == o.identity && self.channel == o.channel && self.direction == o.direction
    }
}
impl Eq for PulseNativeStream {}

#[derive(Clone, Debug)]
pub struct PulseNativeStreamState {
    pub stream: PulseNativeStream,
    pub application_stream_index: u32,
    pub endpoint_index: u32,
    pub endpoint_name: String,
    pub sample: PulseNativeSampleSpec,
    pub buffer: PulseNativeBufferAttributes,
    pub configured_latency_micros: u64,
    pub suspended: bool,
    pub corked: bool,
    pub playback_credit_bytes: u64,
    pub control_pending: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PulseNativeState { Authenticating, SettingClientName, Ready, Failed, Closed }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PulseNativeQuery { Server, Sinks, Sources, SinkInputs, SourceOutputs, Cards }

#[derive(Clone, Debug, PartialEq)]
pub enum PulseNativeValue<'a> {
    String(Option<&'a str>),
    Unsigned32(u32),
    Unsigned8(u8),
    Unsigned64(u64),
    Signed64(i64),
    Boolean(bool),
    Microseconds(u64),
    Timeval { seconds: u32, microseconds: u32 },
    Bytes(&'a [u8]),
    SampleSpec { format: u8, channels: u8, rate: u32 },
    ChannelMap(&'a [u8]),
    ChannelVolumes(Vec<u32>),
    Volume(u32),
    Properties(Vec<(&'a str, &'a [u8])>),
}

pub struct PulseNativeTagReader<'a> { reader: Reader<'a> }
impl<'a> PulseNativeTagReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self, PulseNativeError> {
        if bytes.len() > MAX_PULSE_NATIVE_PACKET_BYTES { return Err(limit_err("tag payload bytes")); }
        Ok(Self { reader: Reader::new(bytes) })
    }
    pub fn remaining(&self) -> &'a [u8] { self.reader.remaining() }

    pub fn next_value(&mut self) -> Result<Option<PulseNativeValue<'a>>, PulseNativeError> {
        if self.reader.remaining().is_empty() { return Ok(None); }
        const MAX_PROPERTIES: usize = 256;
        let kind = self.reader.remaining()[0];
        let val = match kind {
            b't' | b'N' => PulseNativeValue::String(self.reader.string()?),
            b'L' => PulseNativeValue::Unsigned32(self.reader.u32()?),
            b'B' => { self.reader.tag(kind)?; PulseNativeValue::Unsigned8(self.reader.take(1)?[0]) }
            b'R' | b'r' | b'U' => {
                self.reader.tag(kind)?;
                let raw = u64::from_be_bytes(self.reader.take(8)?.try_into().unwrap());
                match kind { b'R' => PulseNativeValue::Unsigned64(raw), b'r' => PulseNativeValue::Signed64(raw as i64), _ => PulseNativeValue::Microseconds(raw) }
            }
            b'1' | b'0' => PulseNativeValue::Boolean(self.reader.boolean()?),
            b'T' => {
                self.reader.tag(kind)?;
                let (seconds, microseconds) = (self.reader.raw_u32()?, self.reader.raw_u32()?);
                if microseconds >= 1_000_000 { return Err(malformed("timeval microseconds")); }
                PulseNativeValue::Timeval { seconds, microseconds }
            }
            b'x' => { self.reader.tag(kind)?; let n = self.reader.raw_u32()? as usize; PulseNativeValue::Bytes(self.reader.take(n)?) }
            b'a' => {
                self.reader.tag(kind)?;
                let b = self.reader.take(2)?;
                let (format, channels, rate) = (b[0], b[1], self.reader.raw_u32()?);
                if channels == 0 || channels as usize > MAX_PULSE_NATIVE_CHANNELS || rate == 0 {
                    return Err(invalid("pulse native: invalid sample spec"));
                }
                PulseNativeValue::SampleSpec { format, channels, rate }
            }
            b'm' => {
                self.reader.tag(kind)?;
                let count = self.reader.take(1)?[0] as usize;
                if count == 0 || count > MAX_PULSE_NATIVE_CHANNELS { return Err(invalid("pulse native: invalid sample spec")); }
                let pos = self.reader.take(count)?;
                if pos.iter().any(|p| *p > MAX_CHANNEL_POSITION) { return Err(invalid("pulse native: invalid sample spec")); }
                PulseNativeValue::ChannelMap(pos)
            }
            b'v' => {
                self.reader.tag(kind)?;
                let count = self.reader.take(1)?[0] as usize;
                if count > MAX_PULSE_NATIVE_CHANNELS { return Err(limit_err("volume channels")); }
                PulseNativeValue::ChannelVolumes((0..count).map(|_| self.reader.raw_u32()).collect::<Result<_, _>>()?)
            }
            b'V' => { self.reader.tag(kind)?; PulseNativeValue::Volume(self.reader.raw_u32()?) }
            b'P' => {
                self.reader.tag(kind)?;
                let mut fields = Vec::new();
                while let Some(key) = self.reader.string()? {
                    if fields.len() >= MAX_PROPERTIES { return Err(limit_err("property fields")); }
                    validate_text(key)?;
                    let len = self.reader.u32()? as usize;
                    self.reader.tag(b'x')?;
                    if self.reader.raw_u32()? as usize != len { return Err(malformed("property length")); }
                    let v = self.reader.take(len)?;
                    match fields.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, old)) => *old = v,
                        None => fields.push((key, v)),
                    }
                }
                PulseNativeValue::Properties(fields)
            }
            _ => return Err(malformed("unsupported native tag")),
        };
        Ok(Some(val))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PulseNativeStreamControl { Cork(bool), Flush, Drain, Delete }

#[derive(Debug)]
pub enum PulseNativeEvent {
    Ready { server_protocol: u32, client_index: u32 },
    Reply { tag: u32, command: u32, result: Result<Vec<u8>, u32> },
    StreamCreated { tag: u32, state: PulseNativeStreamState },
    PlaybackCredit { stream: PulseNativeStream, additional_bytes: u32, available_bytes: u64 },
    PlaybackSent { stream: PulseNativeStream, bytes: Vec<u8> },
    Captured { stream: PulseNativeStream, bytes: Vec<u8> },
    Subscription { facility: u8, operation: PulseNativeChange, index: u32 },
    StreamNotice { stream: PulseNativeStream, notice: PulseNativeStreamNotice },
    Unsolicited { command: u32, tag: u32, payload: Vec<u8> },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PulseNativeChange { New, Changed, Removed }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PulseNativeStreamNotice { Started, Underflow, Overflow, Suspended(bool), Moved, BufferChanged }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PulseNativePumpReport {
    pub read_bytes: usize,
    pub written_bytes: usize,
    pub received_frames: usize,
    pub would_block: bool,
    pub backpressured: bool,
}

#[derive(Debug)]
pub struct PulseNativePlaybackRejection { pub bytes: Vec<u8>, pub reason: PulseNativeError }

#[derive(Debug)]
pub struct PulseNativePendingPlayback {
    pub stream: PulseNativeStream,
    pub bytes: Vec<u8>,
    pub header_bytes_sent: usize,
    pub payload_bytes_sent: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PulseNativePendingRequest {
    pub tag: u32,
    pub command: u32,
    pub wire_bytes_sent: usize,
    pub creating: Option<PulseNativeStreamConfig>,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub struct PulseNativeRetired {
    pub failure: Option<PulseNativeError>,
    pub shutdown_error: Option<String>,
    pub playback: Vec<PulseNativePendingPlayback>,
    pub requests: Vec<PulseNativePendingRequest>,
    pub events: VecDeque<PulseNativeEvent>,
    pub partial_header: Vec<u8>,
    pub partial_payload: Vec<u8>,
    pub expected_payload_bytes: usize,
}

#[derive(Clone)]
enum PendingKind { Auth, Name, Plain, Query, Create(PulseNativeStreamConfig), Control(PulseNativeStream, PulseNativeStreamControl) }

struct PendingRequest { command: u32, kind: PendingKind, born: Instant, wire_sent: usize, body: Vec<u8> }
impl PendingRequest {
    fn into_public(self, tag: u32) -> PulseNativePendingRequest {
        PulseNativePendingRequest {
            tag, command: self.command, wire_bytes_sent: self.wire_sent,
            creating: match self.kind { PendingKind::Create(c) => Some(c), _ => None },
            body: self.body,
        }
    }
}

struct Outbound {
    header: [u8; DESCRIPTOR_BYTES],
    header_sent: usize,
    payload: Vec<u8>,
    payload_sent: usize,
    tag: Option<u32>,
    playback: Option<PulseNativeStream>,
    secret: bool,
}
impl Drop for Outbound {
    fn drop(&mut self) { if self.secret { self.payload.fill(0); } }
}

pub struct PulseNativeConnection {
    socket: UnixStream,
    owner: Arc<()>,
    state: PulseNativeState,
    server_protocol: u32,
    client_name: String,
    next_tag: u32,
    pending: BTreeMap<u32, PendingRequest>,
    outgoing: VecDeque<Outbound>,
    outgoing_bytes: usize,
    events: VecDeque<PulseNativeEvent>,
    event_bytes: usize,
    streams: Vec<PulseNativeStreamState>,
    read_header: [u8; DESCRIPTOR_BYTES],
    header_read: usize,
    read_payload: Vec<u8>,
    payload_read: usize,
    failure: Option<PulseNativeError>,
}

impl fmt::Debug for PulseNativeConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PulseNativeConnection")
            .field("state", &self.state).field("pending", &self.pending.len()).field("streams", &self.streams.len())
            .field("outgoing_bytes", &self.outgoing_bytes).field("event_bytes", &self.event_bytes).finish()
    }
}

impl PulseNativeConnection {
    pub fn connect(path: impl AsRef<Path>, cookie: PulseNativeCookie, client_name: &str) -> Result<Self, PulseNativeError> {
        validate_text(client_name)?;
        Self::from_stream(UnixStream::connect(path).map_err(io_error)?, cookie, client_name)
    }

    pub fn from_stream(socket: UnixStream, cookie: PulseNativeCookie, client_name: &str) -> Result<Self, PulseNativeError> {
        validate_text(client_name)?;
        socket.set_nonblocking(true).map_err(io_error)?;
        let mut conn = Self {
            socket, owner: Arc::new(()), state: PulseNativeState::Authenticating, server_protocol: 0,
            client_name: client_name.to_owned(), next_tag: 0, pending: BTreeMap::new(), outgoing: VecDeque::new(),
            outgoing_bytes: 0, events: VecDeque::new(), event_bytes: 0, streams: Vec::new(),
            read_header: [0; DESCRIPTOR_BYTES], header_read: 0, read_payload: Vec::new(), payload_read: 0, failure: None,
        };
        let mut body = Tags::new();
        body.u32(PULSE_NATIVE_PROTOCOL_VERSION);
        body.arbitrary(&cookie.0);
        conn.enqueue(AUTH, body.bytes, PendingKind::Auth, true)?;
        Ok(conn)
    }

    pub fn state(&self) -> PulseNativeState { self.state }
    pub fn streams(&self) -> &[PulseNativeStreamState] { &self.streams }

    pub fn next_event(&mut self) -> Option<PulseNativeEvent> {
        let ev = self.events.pop_front()?;
        self.event_bytes -= event_payload_bytes(&ev);
        Some(ev)
    }

    pub fn subscribe(&mut self, mask: u32) -> Result<u32, PulseNativeError> {
        self.require_ready()?;
        if mask & !SUBSCRIPTION_MASK != 0 { return Err(unsup_flags(mask)); }
        let mut body = Tags::new();
        body.u32(mask);
        self.enqueue(SUBSCRIBE, body.bytes, PendingKind::Plain, false)
    }

    pub fn query(&mut self, query: PulseNativeQuery) -> Result<u32, PulseNativeError> {
        self.require_ready()?;
        let cmd = match query {
            PulseNativeQuery::Server => GET_SERVER_INFO,
            PulseNativeQuery::Sinks => GET_SINKS,
            PulseNativeQuery::Sources => GET_SOURCES,
            PulseNativeQuery::SinkInputs => GET_SINK_INPUTS,
            PulseNativeQuery::SourceOutputs => GET_SOURCE_OUTPUTS,
            PulseNativeQuery::Cards => GET_CARDS,
        };
        self.enqueue(cmd, Vec::new(), PendingKind::Query, false)
    }

    pub fn set_volume(&mut self, direction: PulseNativeDirection, endpoint: &str, volumes: &[u32]) -> Result<u32, PulseNativeError> {
        self.require_ready()?; validate_text(endpoint)?; validate_volumes(volumes)?;
        let mut body = Tags::new();
        body.u32(INVALID_INDEX); body.string(Some(endpoint)); body.cvolume(volumes);
        self.enqueue(by_direction(direction, SET_SINK_VOLUME, SET_SOURCE_VOLUME), body.bytes, PendingKind::Plain, false)
    }

    pub fn set_muted(&mut self, direction: PulseNativeDirection, endpoint: &str, muted: bool) -> Result<u32, PulseNativeError> {
        self.require_ready()?; validate_text(endpoint)?;
        let mut body = Tags::new();
        body.u32(INVALID_INDEX); body.string(Some(endpoint)); body.boolean(muted);
        self.enqueue(by_direction(direction, SET_SINK_MUTE, SET_SOURCE_MUTE), body.bytes, PendingKind::Plain, false)
    }

    pub fn set_default(&mut self, direction: PulseNativeDirection, endpoint: &str) -> Result<u32, PulseNativeError> {
        self.require_ready()?; validate_text(endpoint)?;
        let mut body = Tags::new();
        body.string(Some(endpoint));
        self.enqueue(by_direction(direction, SET_DEFAULT_SINK, SET_DEFAULT_SOURCE), body.bytes, PendingKind::Plain, false)
    }

    pub fn set_application_volume(&mut self, direction: PulseNativeDirection, index: u32, volumes: &[u32]) -> Result<u32, PulseNativeError> {
        self.require_ready()?; validate_application(index)?; validate_volumes(volumes)?;
        let mut body = Tags::new();
        body.u32(index); body.cvolume(volumes);
        self.enqueue(by_direction(direction, SET_SINK_INPUT_VOLUME, SET_SOURCE_OUTPUT_VOLUME), body.bytes, PendingKind::Plain, false)
    }

    pub fn set_application_muted(&mut self, direction: PulseNativeDirection, index: u32, muted: bool) -> Result<u32, PulseNativeError> {
        self.require_ready()?; validate_application(index)?;
        let mut body = Tags::new();
        body.u32(index); body.boolean(muted);
        self.enqueue(by_direction(direction, SET_SINK_INPUT_MUTE, SET_SOURCE_OUTPUT_MUTE), body.bytes, PendingKind::Plain, false)
    }

    pub fn query_saved_volumes(&mut self) -> Result<u32, PulseNativeError> {
        self.require_ready()?;
        let mut body = Tags::new();
        body.u32(INVALID_INDEX); body.string(Some(SAVED_VOLUMES)); body.u32(SAVED_READ);
        self.enqueue(EXTENSION, body.bytes, PendingKind::Query, false)
    }

    pub fn set_saved_volume(&mut self, name: &str, positions: &[u8], volumes: &[u32], muted: bool) -> Result<u32, PulseNativeError> {
        self.require_ready()?; validate_text(name)?; validate_volumes(volumes)?;
        if positions.len() != volumes.len() || positions.iter().any(|p| *p > MAX_CHANNEL_POSITION) {
            return Err(invalid("pulse native: invalid sample spec"));
        }
        let mut body = Tags::new();
        body.u32(INVALID_INDEX); body.string(Some(SAVED_VOLUMES)); body.u32(SAVED_WRITE); body.u32(SAVED_REPLACE);
        body.boolean(true); body.string(Some(name)); body.channel_map(positions); body.cvolume(volumes);
        body.string(None); body.boolean(muted);
        self.enqueue(EXTENSION, body.bytes, PendingKind::Plain, false)
    }

    pub fn create_peak_meter(&mut self, config: &PulseNativeStreamConfig, application: Option<u32>) -> Result<u32, PulseNativeError> {
        if config.direction != PulseNativeDirection::Capture { return Err(invalid("pulse native: invalid buffer")); }
        self.create(config, Some(application))
    }

    fn create(&mut self, config: &PulseNativeStreamConfig, meter: Option<Option<u32>>) -> Result<u32, PulseNativeError> {
        self.require_ready()?;
        config.sample.validate()?;
        validate_text(&config.media_name)?;
        if let Some(n) = &config.endpoint_name { validate_text(n)?; }
        config.buffer.validate(config.sample.frame_bytes(), config.direction)?;
        let sync_id = self.next_tag.checked_add(1).filter(|v| *v != INVALID_INDEX)
            .ok_or_else(|| invalid("pulse native: identity exhausted"))?;
        let mut body = Tags::new();
        body.sample(&config.sample);
        body.channel_map(&config.sample.positions);
        body.u32(INVALID_INDEX);
        body.string(config.endpoint_name.as_deref());
        body.u32(config.buffer.maximum_bytes);
        body.boolean(config.start_corked);
        let playback = config.direction == PulseNativeDirection::Playback;
        if playback {
            body.u32(config.buffer.target_bytes);
            body.u32(config.buffer.prebuffer_bytes);
            body.u32(config.buffer.minimum_request_bytes);
            body.u32(sync_id);
            body.cvolume(&vec![NORMAL_VOLUME; config.sample.positions.len()]);
        } else {
            body.u32(config.buffer.capture_fragment_bytes);
        }
        for flag in if meter.is_some() { METER_STREAM_FLAGS } else { EXACT_STREAM_FLAGS } { body.boolean(flag); }
        body.boolean(meter.is_some());
        body.boolean(meter.is_some());
        body.properties(&[("media.name", &config.media_name)]);
        if !playback { body.u32(meter.flatten().unwrap_or(INVALID_INDEX)); }
        for _ in 0..(if playback { 5 } else { 3 }) { body.boolean(false); }
        self.enqueue(by_direction(config.direction, CREATE_PLAYBACK, CREATE_CAPTURE), body.bytes, PendingKind::Create(config.clone()), false)
    }

    pub fn control_stream(&mut self, stream: &PulseNativeStream, control: PulseNativeStreamControl) -> Result<u32, PulseNativeError> {
        self.require_ready()?;
        let index = self.stream_index(stream)?;
        if self.streams[index].control_pending.is_some() || self.outgoing.iter().any(|p| p.playback.as_ref() == Some(stream)) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Busy, "pulse native: stream busy"));
        }
        let cmd = match (stream.direction, control) {
            (PulseNativeDirection::Playback, PulseNativeStreamControl::Cork(_)) => CORK_PLAYBACK,
            (PulseNativeDirection::Capture, PulseNativeStreamControl::Cork(_)) => CORK_CAPTURE,
            (PulseNativeDirection::Playback, PulseNativeStreamControl::Flush) => FLUSH_PLAYBACK,
            (PulseNativeDirection::Capture, PulseNativeStreamControl::Flush) => FLUSH_CAPTURE,
            (PulseNativeDirection::Playback, PulseNativeStreamControl::Drain) => DRAIN_PLAYBACK,
            (PulseNativeDirection::Capture, PulseNativeStreamControl::Drain) => return Err(invalid("pulse native: invalid buffer")),
            (PulseNativeDirection::Playback, PulseNativeStreamControl::Delete) => DELETE_PLAYBACK,
            (PulseNativeDirection::Capture, PulseNativeStreamControl::Delete) => DELETE_CAPTURE,
        };
        let mut body = Tags::new();
        body.u32(stream.channel);
        if let PulseNativeStreamControl::Cork(corked) = control { body.boolean(corked); }
        let tag = self.enqueue(cmd, body.bytes, PendingKind::Control(stream.clone(), control), false)?;
        self.streams[index].control_pending = Some(tag);
        Ok(tag)
    }

    pub fn pump(&mut self) -> Result<PulseNativePumpReport, PulseNativeError> {
        if let Some(e) = &self.failure { return Err(e.clone()); }
        if self.state == PulseNativeState::Closed {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "pulse native: closed"));
        }
        let res = self.pump_inner();
        if let Err(e) = &res {
            self.failure = Some(e.clone());
            self.state = PulseNativeState::Failed;
            let _ = self.socket.shutdown(Shutdown::Both);
        }
        res
    }

    pub fn retire(mut self) -> PulseNativeRetired {
        let shutdown_error = self.socket.shutdown(Shutdown::Both).err().map(|e| e.to_string());
        self.state = PulseNativeState::Closed;
        let mut playback = Vec::new();
        while let Some(mut p) = self.outgoing.pop_front() {
            if let Some(stream) = p.playback.take() {
                playback.push(PulseNativePendingPlayback {
                    stream, bytes: std::mem::take(&mut p.payload),
                    header_bytes_sent: p.header_sent, payload_bytes_sent: p.payload_sent,
                });
            }
        }
        let requests = std::mem::take(&mut self.pending).into_iter().map(|(t, r)| r.into_public(t)).collect();
        self.read_payload.truncate(self.payload_read);
        PulseNativeRetired {
            failure: self.failure.take(), shutdown_error, playback, requests,
            events: std::mem::take(&mut self.events),
            partial_header: self.read_header[..self.header_read].to_vec(),
            partial_payload: std::mem::take(&mut self.read_payload),
            expected_payload_bytes: if self.header_read == DESCRIPTOR_BYTES { read_word(&self.read_header, 0) as usize } else { 0 },
        }
    }

    fn require_ready(&self) -> Result<(), PulseNativeError> {
        if self.state == PulseNativeState::Ready { Ok(()) }
        else { Err(self.failure.clone().unwrap_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "pulse native: not ready"))) }
    }

    fn stream_index(&self, stream: &PulseNativeStream) -> Result<usize, PulseNativeError> {
        if !Weak::ptr_eq(&stream.owner, &Arc::downgrade(&self.owner)) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::ForeignChild, "pulse native: foreign stream"));
        }
        self.streams.iter().position(|s| s.stream == *stream)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "pulse native: unknown stream"))
    }

    fn channel_index(&self, channel: u32, dir: PulseNativeDirection) -> Result<usize, PulseNativeError> {
        self.streams.iter().position(|s| s.stream.channel == channel && s.stream.direction == dir)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "pulse native: unknown stream"))
    }

    fn admit_outgoing(&mut self, len: usize, cap: usize) -> Result<(), PulseNativeError> {
        if len > MAX_PULSE_NATIVE_PACKET_BYTES { return Err(limit_err("packet bytes")); }
        if self.outgoing_bytes + DESCRIPTOR_BYTES + cap > MAX_PULSE_NATIVE_QUEUED_BYTES { return Err(invalid("pulse native: backpressure")); }
        Ok(())
    }

    fn enqueue(&mut self, command: u32, mut payload: Vec<u8>, kind: PendingKind, secret: bool) -> Result<u32, PulseNativeError> {
        let tag = self.next_tag.checked_add(1).filter(|t| *t != INVALID_INDEX)
            .ok_or_else(|| invalid("pulse native: identity exhausted"))?;
        let mut tags = Tags::new();
        tags.u32(command); tags.u32(tag); tags.bytes.extend_from_slice(&payload);
        if secret { payload.fill(0); }
        if let Err(e) = self.admit_outgoing(tags.bytes.len(), tags.bytes.capacity()) {
            if secret { tags.bytes.fill(0); }
            return Err(e);
        }
        self.next_tag = tag;
        self.pending.insert(tag, PendingRequest { command, kind, born: Instant::now(), wire_sent: 0, body: if secret { Vec::new() } else { payload } });
        self.outgoing_bytes += DESCRIPTOR_BYTES + tags.bytes.capacity();
        self.outgoing.push_back(Outbound {
            header: descriptor(tags.bytes.len(), INVALID_INDEX), header_sent: 0, payload: tags.bytes,
            payload_sent: 0, tag: Some(tag), playback: None, secret,
        });
        Ok(tag)
    }

    fn push_event(&mut self, event: PulseNativeEvent) -> Result<(), PulseNativeError> {
        let bytes = event_payload_bytes(&event);
        if self.events.len() >= MAX_PULSE_NATIVE_EVENTS || self.event_bytes.checked_add(bytes).is_none_or(|t| t > MAX_PULSE_NATIVE_EVENT_BYTES) {
            return Err(invalid("pulse native: backpressure"));
        }
        self.event_bytes += bytes;
        self.events.push_back(event);
        Ok(())
    }

    fn pump_inner(&mut self) -> Result<PulseNativePumpReport, PulseNativeError> {
        if let Some((&tag, _)) = self.pending.iter().find(|(_, r)| r.born.elapsed() >= PULSE_NATIVE_REQUEST_TIMEOUT) {
            return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("pulse native: request timeout: {tag:?}")));
        }
        let mut report = PulseNativePumpReport::default();
        for _ in 0..PUMP_IO_TURNS {
            if report.written_bytes >= PUMP_BYTE_BUDGET || self.outgoing.is_empty() { break; }
            let pkt = self.outgoing.front_mut().ok_or_else(|| malformed("write queue"))?;
            if pkt.playback.is_some() && (self.events.len() >= MAX_PULSE_NATIVE_EVENTS || self.event_bytes + pkt.payload.capacity() > MAX_PULSE_NATIVE_EVENT_BYTES) {
                report.backpressured = true; break;
            }
            let buf = if pkt.header_sent < DESCRIPTOR_BYTES { &pkt.header[pkt.header_sent..] } else { &pkt.payload[pkt.payload_sent..] };
            let n = buf.len().min(PUMP_BYTE_BUDGET - report.written_bytes);
            match self.socket.write(&buf[..n]) {
                Ok(0) => return Err(invalid("pulse native: disconnected")),
                Ok(w) => {
                    if pkt.header_sent < DESCRIPTOR_BYTES { pkt.header_sent += w; } else { pkt.payload_sent += w; }
                    if let Some(tag) = pkt.tag { if let Some(r) = self.pending.get_mut(&tag) { r.wire_sent += w; } }
                    report.written_bytes += w;
                    if pkt.header_sent == DESCRIPTOR_BYTES && pkt.payload_sent == pkt.payload.len() {
                        let mut done = self.outgoing.pop_front().ok_or_else(|| malformed("write completion"))?;
                        self.outgoing_bytes -= DESCRIPTOR_BYTES + done.payload.capacity();
                        if let Some(stream) = done.playback.take() {
                            self.push_event(PulseNativeEvent::PlaybackSent { stream, bytes: std::mem::take(&mut done.payload) })?;
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => { report.would_block = true; break; }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_error(e)),
            }
        }
        for _ in 0..PUMP_IO_TURNS {
            if report.read_bytes >= PUMP_BYTE_BUDGET { break; }
            if self.events.len() >= MAX_PULSE_NATIVE_EVENTS { report.backpressured = true; break; }
            if self.header_read == DESCRIPTOR_BYTES {
                let expected = read_word(&self.read_header, 0) as usize;
                if expected == 0 || expected > MAX_PULSE_NATIVE_PACKET_BYTES { return Err(limit_err("incoming frame")); }
                let flags = read_word(&self.read_header, 4);
                if flags != 0 || read_word(&self.read_header, 2) != 0 || read_word(&self.read_header, 3) != 0 {
                    return Err(unsup_flags(flags));
                }
                if self.event_bytes + expected > MAX_PULSE_NATIVE_EVENT_BYTES { report.backpressured = true; break; }
                if self.read_payload.len() != expected { self.read_payload.resize(expected, 0); }
                if self.event_bytes + self.read_payload.capacity() > MAX_PULSE_NATIVE_EVENT_BYTES { report.backpressured = true; break; }
                if self.payload_read == expected {
                    let ch = read_word(&self.read_header, 1);
                    let mut payload = std::mem::take(&mut self.read_payload);
                    if let Err(e) = self.receive_frame(ch, &mut payload) { self.read_payload = payload; return Err(e); }
                    self.header_read = 0; self.payload_read = 0; report.received_frames += 1;
                    continue;
                }
            }
            let buf = if self.header_read < DESCRIPTOR_BYTES { &mut self.read_header[self.header_read..] } else { &mut self.read_payload[self.payload_read..] };
            let n = buf.len().min(PUMP_BYTE_BUDGET - report.read_bytes);
            match self.socket.read(&mut buf[..n]) {
                Ok(0) => return Err(invalid("pulse native: disconnected")),
                Ok(r) => {
                    if self.header_read < DESCRIPTOR_BYTES { self.header_read += r; } else { self.payload_read += r; }
                    report.read_bytes += r;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => { report.would_block = true; break; }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_error(e)),
            }
        }
        Ok(report)
    }

    fn receive_frame(&mut self, channel: u32, payload: &mut Vec<u8>) -> Result<(), PulseNativeError> {
        if channel != INVALID_INDEX {
            let idx = self.channel_index(channel, PulseNativeDirection::Capture)?;
            let st = &self.streams[idx];
            if payload.len() % st.sample.frame_bytes() != 0 { return Err(malformed("unaligned capture")); }
            return self.push_event(PulseNativeEvent::Captured { stream: st.stream.clone(), bytes: std::mem::take(payload) });
        }
        let mut tags = Reader::new(payload);
        let (cmd, tag) = (tags.u32()?, tags.u32()?);
        if cmd == REPLY || cmd == ERROR { return self.receive_reply(cmd, tag, tags); }
        match cmd {
            REQUEST => {
                let (ch, add) = (tags.u32()?, tags.u32()?);
                tags.finish()?;
                let idx = self.channel_index(ch, PulseNativeDirection::Playback)?;
                let st = &mut self.streams[idx];
                st.playback_credit_bytes = st.playback_credit_bytes.checked_add(u64::from(add))
                    .filter(|v| *v <= MAX_CREDIT_BYTES).ok_or_else(|| limit_err("playback credit"))?;
                let ev = PulseNativeEvent::PlaybackCredit { stream: st.stream.clone(), additional_bytes: add, available_bytes: st.playback_credit_bytes };
                self.push_event(ev)
            }
            SUBSCRIBE_EVENT => {
                let (ev, index) = (tags.u32()?, tags.u32()?);
                tags.finish()?;
                let facility = (ev & 0x0f) as u8;
                if facility > 9 || ev & !0x3f != 0 { return Err(malformed("subscription event")); }
                let operation = match ev & 0x30 {
                    0 => PulseNativeChange::New, 0x10 => PulseNativeChange::Changed, 0x20 => PulseNativeChange::Removed,
                    _ => return Err(malformed("subscription operation")),
                };
                self.push_event(PulseNativeEvent::Subscription { facility, operation, index })
            }
            PLAYBACK_KILLED | CAPTURE_KILLED => { let _ = tags.u32()?; tags.finish()?; Err(invalid("pulse native: stream killed")) }
            OVERFLOW | UNDERFLOW | STARTED | PLAYBACK_SUSPENDED | CAPTURE_SUSPENDED
            | PLAYBACK_MOVED | CAPTURE_MOVED | PLAYBACK_BUFFER_CHANGED | CAPTURE_BUFFER_CHANGED => self.receive_stream_notice(cmd, tags),
            _ => self.push_event(PulseNativeEvent::Unsolicited { command: cmd, tag, payload: payload[tags.position..].to_vec() }),
        }
    }

    fn receive_reply(&mut self, cmd: u32, tag: u32, mut tags: Reader<'_>) -> Result<(), PulseNativeError> {
        if self.outgoing.iter().any(|p| p.tag == Some(tag)) { return Err(malformed("reply before complete request")); }
        let pending = self.pending.get(&tag).ok_or_else(|| malformed("unmatched reply"))?;
        let (req_cmd, kind) = (pending.command, pending.kind.clone());
        if cmd == ERROR {
            let code = tags.u32()?;
            tags.finish()?;
            if let PendingKind::Control(s, _) = &kind { let i = self.stream_index(s)?; self.streams[i].control_pending = None; }
            if matches!(kind, PendingKind::Auth | PendingKind::Name) {
                return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("pulse native: server: {code:?}")));
            }
            self.push_event(PulseNativeEvent::Reply { tag, command: req_cmd, result: Err(code) })?;
            self.pending.remove(&tag);
            return Ok(());
        }
        let res = match kind {
            PendingKind::Auth => {
                let ver = tags.u32()?; tags.finish()?;
                if ver & !PROTOCOL_VERSION_MASK != 0 { return Err(unsup_flags(ver)); }
                if ver < PULSE_NATIVE_PROTOCOL_VERSION {
                    return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("pulse native: unsupported version: {ver:?}")));
                }
                self.server_protocol = ver;
                let mut name = Tags::new();
                name.properties(&[("application.name", &self.client_name)]);
                self.enqueue(SET_CLIENT_NAME, name.bytes, PendingKind::Name, false)?;
                self.state = PulseNativeState::SettingClientName;
                Ok(())
            }
            PendingKind::Name => {
                let client_index = tags.u32()?; tags.finish()?;
                if client_index == INVALID_INDEX { return Err(malformed("client index")); }
                self.state = PulseNativeState::Ready;
                self.push_event(PulseNativeEvent::Ready { server_protocol: self.server_protocol, client_index })
            }
            PendingKind::Create(cfg) => {
                let (ch, app_idx) = (tags.u32()?, tags.u32()?);
                if ch == INVALID_INDEX || app_idx == INVALID_INDEX || self.streams.iter().any(|s| s.stream.channel == ch && s.stream.direction == cfg.direction) {
                    return Err(malformed("created stream identity"));
                }
                let credit = if cfg.direction == PulseNativeDirection::Playback { u64::from(tags.u32()?) } else { 0 };
                let buffer = tags.buffer(cfg.direction)?;
                let sample = tags.sample()?;
                if sample != cfg.sample { return Err(malformed("changed sample specification")); }
                buffer.validate(sample.frame_bytes(), cfg.direction)?;
                let endpoint_index = tags.u32()?;
                let endpoint_name = tags.string()?.ok_or_else(|| malformed("endpoint name"))?.to_owned();
                validate_text(&endpoint_name)?;
                if endpoint_index == INVALID_INDEX { return Err(malformed("endpoint index")); }
                let (suspended, latency) = (tags.boolean()?, tags.usec()?);
                tags.finish()?;
                let stream = PulseNativeStream { owner: Arc::downgrade(&self.owner), identity: tag, channel: ch, direction: cfg.direction };
                let state = PulseNativeStreamState {
                    stream, application_stream_index: app_idx, endpoint_index, endpoint_name, sample, buffer,
                    configured_latency_micros: latency, suspended, corked: cfg.start_corked, playback_credit_bytes: credit, control_pending: None,
                };
                self.streams.push(state.clone());
                self.push_event(PulseNativeEvent::StreamCreated { tag, state })
            }
            PendingKind::Control(s, ctrl) => {
                tags.finish()?;
                let i = self.stream_index(&s)?;
                self.streams[i].control_pending = None;
                match ctrl {
                    PulseNativeStreamControl::Cork(v) => self.streams[i].corked = v,
                    PulseNativeStreamControl::Delete => { self.streams.remove(i); }
                    _ => {}
                }
                self.push_event(PulseNativeEvent::Reply { tag, command: req_cmd, result: Ok(Vec::new()) })
            }
            PendingKind::Plain => { tags.finish()?; self.push_event(PulseNativeEvent::Reply { tag, command: req_cmd, result: Ok(Vec::new()) }) }
            PendingKind::Query => self.push_event(PulseNativeEvent::Reply { tag, command: req_cmd, result: Ok(tags.remaining().to_vec()) }),
        };
        if res.is_ok() { self.pending.remove(&tag); }
        res
    }

    fn receive_stream_notice(&mut self, cmd: u32, mut tags: Reader<'_>) -> Result<(), PulseNativeError> {
        let ch = tags.u32()?;
        let dir = if matches!(cmd, CAPTURE_SUSPENDED | CAPTURE_MOVED | CAPTURE_BUFFER_CHANGED) {
            PulseNativeDirection::Capture
        } else { PulseNativeDirection::Playback };
        let i = self.channel_index(ch, dir)?;
        let st = &mut self.streams[i];
        let notice = match cmd {
            OVERFLOW => PulseNativeStreamNotice::Overflow,
            UNDERFLOW => PulseNativeStreamNotice::Underflow,
            STARTED => PulseNativeStreamNotice::Started,
            PLAYBACK_SUSPENDED | CAPTURE_SUSPENDED => { let v = tags.boolean()?; st.suspended = v; PulseNativeStreamNotice::Suspended(v) }
            PLAYBACK_MOVED | CAPTURE_MOVED => {
                let endpoint_index = tags.u32()?;
                let name = tags.string()?.ok_or_else(|| malformed("moved endpoint"))?.to_owned();
                if endpoint_index == INVALID_INDEX { return Err(malformed("moved index")); }
                let (suspended, buffer) = (tags.boolean()?, tags.buffer(dir)?);
                buffer.validate(st.sample.frame_bytes(), dir)?;
                let latency = tags.usec()?;
                st.endpoint_index = endpoint_index; st.endpoint_name = name; st.suspended = suspended;
                st.buffer = buffer; st.configured_latency_micros = latency;
                PulseNativeStreamNotice::Moved
            }
            PLAYBACK_BUFFER_CHANGED | CAPTURE_BUFFER_CHANGED => {
                let buffer = tags.buffer(dir)?;
                buffer.validate(st.sample.frame_bytes(), dir)?;
                st.buffer = buffer; st.configured_latency_micros = tags.usec()?;
                PulseNativeStreamNotice::BufferChanged
            }
            _ => return Err(malformed("stream notice")),
        };
        tags.finish()?;
        let stream = st.stream.clone();
        self.push_event(PulseNativeEvent::StreamNotice { stream, notice })
    }
}

fn by_direction(d: PulseNativeDirection, p: u32, c: u32) -> u32 { match d { PulseNativeDirection::Playback => p, PulseNativeDirection::Capture => c } }
fn validate_application(i: u32) -> Result<(), PulseNativeError> {
    if i == INVALID_INDEX { Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "pulse native: unknown stream")) } else { Ok(()) }
}
fn validate_volumes(v: &[u32]) -> Result<(), PulseNativeError> {
    if v.is_empty() || v.len() > MAX_PULSE_NATIVE_CHANNELS || v.iter().any(|x| *x > MAX_RAW_VOLUME) {
        Err(invalid("pulse native: invalid buffer"))
    } else { Ok(()) }
}
fn validate_text(t: &str) -> Result<(), PulseNativeError> {
    if t.is_empty() || t.len() > MAX_PULSE_NATIVE_TEXT_BYTES || t.contains('\0') {
        Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidText, "pulse native: invalid text"))
    } else { Ok(()) }
}
fn descriptor(length: usize, channel: u32) -> [u8; DESCRIPTOR_BYTES] {
    let mut b = [0; DESCRIPTOR_BYTES];
    b[..4].copy_from_slice(&(length as u32).to_be_bytes());
    b[4..8].copy_from_slice(&channel.to_be_bytes());
    b
}
fn read_word(b: &[u8], w: usize) -> u32 { let o = w * WORD_BYTES; u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) }
fn event_payload_bytes(ev: &PulseNativeEvent) -> usize {
    match ev {
        PulseNativeEvent::Reply { result: Ok(b), .. }
        | PulseNativeEvent::PlaybackSent { bytes: b, .. }
        | PulseNativeEvent::Captured { bytes: b, .. }
        | PulseNativeEvent::Unsolicited { payload: b, .. } => b.capacity(),
        _ => 0,
    }
}

struct Tags { bytes: Vec<u8> }
impl Tags {
    fn new() -> Self { Self { bytes: Vec::new() } }
    fn u32(&mut self, v: u32) { self.bytes.push(b'L'); self.bytes.extend_from_slice(&v.to_be_bytes()); }
    fn boolean(&mut self, v: bool) { self.bytes.push(if v { b'1' } else { b'0' }); }
    fn string(&mut self, v: Option<&str>) {
        if let Some(s) = v { self.bytes.push(b't'); self.bytes.extend_from_slice(s.as_bytes()); self.bytes.push(0); }
        else { self.bytes.push(b'N'); }
    }
    fn arbitrary(&mut self, b: &[u8]) {
        self.bytes.push(b'x'); self.bytes.extend_from_slice(&(b.len() as u32).to_be_bytes()); self.bytes.extend_from_slice(b);
    }
    fn sample(&mut self, s: &PulseNativeSampleSpec) {
        self.bytes.extend_from_slice(&[b'a', s.format.wire(), s.positions.len() as u8]);
        self.bytes.extend_from_slice(&s.rate.to_be_bytes());
    }
    fn channel_map(&mut self, pos: &[u8]) { self.bytes.extend_from_slice(&[b'm', pos.len() as u8]); self.bytes.extend_from_slice(pos); }
    fn cvolume(&mut self, vols: &[u32]) {
        self.bytes.extend_from_slice(&[b'v', vols.len() as u8]);
        for v in vols { self.bytes.extend_from_slice(&v.to_be_bytes()); }
    }
    fn properties(&mut self, fields: &[(&str, &str)]) {
        self.bytes.push(b'P');
        for (k, v) in fields {
            self.string(Some(k)); self.u32((v.len() + 1) as u32);
            let mut b = v.as_bytes().to_vec(); b.push(0); self.arbitrary(&b);
        }
        self.string(None);
    }
}

struct Reader<'a> { bytes: &'a [u8], position: usize }
impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self { Self { bytes, position: 0 } }
    fn take(&mut self, len: usize) -> Result<&'a [u8], PulseNativeError> {
        let end = self.position.checked_add(len).ok_or_else(|| malformed("tag length overflow"))?;
        let slice = self.bytes.get(self.position..end).ok_or_else(|| malformed("short tag"))?;
        self.position = end;
        Ok(slice)
    }
    fn tag(&mut self, expected: u8) -> Result<(), PulseNativeError> {
        if self.take(1)?[0] == expected { Ok(()) } else { Err(malformed("tag type")) }
    }
    fn raw_u32(&mut self) -> Result<u32, PulseNativeError> { Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap())) }
    fn u32(&mut self) -> Result<u32, PulseNativeError> { self.tag(b'L')?; self.raw_u32() }
    fn usec(&mut self) -> Result<u64, PulseNativeError> { self.tag(b'U')?; Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap())) }
    fn boolean(&mut self) -> Result<bool, PulseNativeError> {
        match self.take(1)?[0] { b'1' => Ok(true), b'0' => Ok(false), _ => Err(malformed("boolean")) }
    }
    fn string(&mut self) -> Result<Option<&'a str>, PulseNativeError> {
        match self.take(1)?[0] {
            b'N' => Ok(None),
            b't' => {
                let len = self.remaining().iter().take(MAX_PULSE_NATIVE_TEXT_BYTES + 1).position(|b| *b == 0)
                    .ok_or_else(|| limit_err("string bytes"))?;
                let text = std::str::from_utf8(self.take(len)?).map_err(|_| malformed("UTF-8 string"))?;
                self.take(1)?;
                Ok(Some(text))
            }
            _ => Err(malformed("string tag")),
        }
    }
    fn sample(&mut self) -> Result<PulseNativeSampleSpec, PulseNativeError> {
        self.tag(b'a')?;
        let raw = self.take(2)?;
        let format = match raw[0] { 3 => PulseNativeSampleFormat::Signed16LittleEndian, 5 => PulseNativeSampleFormat::Float32LittleEndian, _ => return Err(invalid("pulse native: invalid sample spec")) };
        let (channels, rate) = (usize::from(raw[1]), self.raw_u32()?);
        self.tag(b'm')?;
        let count = usize::from(self.take(1)?[0]);
        if count != channels || count > MAX_PULSE_NATIVE_CHANNELS { return Err(invalid("pulse native: invalid sample spec")); }
        let sample = PulseNativeSampleSpec { format, rate, positions: self.take(count)?.to_vec() };
        sample.validate()?;
        Ok(sample)
    }
    fn buffer(&mut self, dir: PulseNativeDirection) -> Result<PulseNativeBufferAttributes, PulseNativeError> {
        let maximum_bytes = self.u32()?;
        Ok(if dir == PulseNativeDirection::Playback {
            PulseNativeBufferAttributes { maximum_bytes, target_bytes: self.u32()?, prebuffer_bytes: self.u32()?, minimum_request_bytes: self.u32()?, capture_fragment_bytes: 0 }
        } else {
            PulseNativeBufferAttributes { maximum_bytes, target_bytes: 0, prebuffer_bytes: 0, minimum_request_bytes: 0, capture_fragment_bytes: self.u32()? }
        })
    }
    fn remaining(&self) -> &'a [u8] { &self.bytes[self.position..] }
    fn finish(&self) -> Result<(), PulseNativeError> {
        if self.position == self.bytes.len() { Ok(()) } else { Err(malformed("trailing tags")) }
    }
}
