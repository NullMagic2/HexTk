//! Module: hex_toolkit.tests.verify_hex.h02.support
//! Purpose: Share hardware-free fakes for the hex-h02 session, device and PulseAudio scenarios.
//! Created: 2026-11-18
//! Architecture: FakePactl answers pactl argument vectors from an in-memory server model, so
//! the real adapter worker runs without any sound service. NativeServer is the far end of a
//! socketpair that speaks the PulseAudio native framing. Control helpers open real control
//! nodes read-only for queries; no helper opens a PCM node or writes a control value.

use hex_toolkit::{
    AudioControlDevice, AudioControlId, AudioControlInfo, AudioControlInterface, AudioControlNode,
    AudioControlOpenMode, AudioControlType, AudioDeviceCard, AudioDeviceError, AudioDeviceReply,
    AudioDeviceRequest, AudioDeviceWorker, AudioDeviceWorkerError, MAX_AUDIO_CONTROL_CARD_INDEX,
    PulseAudioAdapter, PulseCommandOutput, PulseCommandRunner, PulseError, PulseFuture,
};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub use crate::hex_h01_support::{WAIT_LIMIT, counting_waker, poll_once, wait};

pub const SERVER_STRING: &str = "unix:/hex-h02/fake/native";
pub const FIRST_COOKIE: u32 = 0x0a1b_2c3d;
pub const RESTARTED_COOKIE: u32 = 0x5e6f_7a8b;
pub const PROTOCOL_VERSION: u32 = 35;
pub const NORMAL: u32 = hex_toolkit::PULSE_NORMAL_VOLUME;
pub const HALF: u32 = NORMAL / 2;
pub const CARD_INDEX: u32 = 1;
pub const CARD_NAME: &str = "alsa_card.hex";
pub const STEREO_PROFILE: &str = "output:analog-stereo";
pub const SURROUND51_PROFILE: &str = "output:analog-surround-51";
pub const SURROUND71_PROFILE: &str = "output:analog-surround-71";
pub const SINK_INDEX: u32 = 3;
pub const SINK_NAME: &str = "hex-sink with spaces;$(no shell)";
pub const CARD_SINK_INDEX: u32 = 4;
pub const CARD_SINK_NAME: &str = "alsa_output.hex.analog-stereo";
pub const SOURCE_INDEX: u32 = 7;
pub const SOURCE_NAME: &str = "hex-mic";
pub const MONITOR_INDEX: u32 = 8;
pub const MONITOR_NAME: &str = "hex-sink.monitor";
pub const SPEAKER_PORT: &str = "analog-output-speaker";
pub const HEADPHONE_PORT: &str = "analog-output-headphones";
pub const HDMI_PORT: &str = "hdmi-output-0";
pub const AVAILABLE_LABEL: &str = "available";
pub const UNAVAILABLE_LABEL: &str = "not available";
pub const UNKNOWN_LABEL: &str = "availability unknown";
pub const SPEAKER_PRIORITY: u64 = 100;
pub const HEADPHONE_PRIORITY: u64 = 200;
pub const HDMI_PRIORITY: u64 = 10;
pub const PLAYBACK_STREAM_INDEX: u32 = 20;
pub const CAPTURE_STREAM_INDEX: u32 = 21;
pub const CLIENT_INDEX: u32 = 5;
pub const MODULE_INDEX: u32 = 9;
pub const STREAM_DRIVER: &str = "protocol-native.c";
pub const STREAM_SAMPLE_SPEC: &str = "float32le 2ch 48000Hz";
pub const STREAM_APPLICATION: &str = "hex test player";
pub const SINK_PROFILE_INDEX_STEP: u32 = 100;
pub const STEREO_MAP: [&str; 2] = ["front-left", "front-right"];
pub const SURROUND51_MAP: [&str; 6] = [
    "front-left",
    "front-right",
    "rear-left",
    "rear-right",
    "front-center",
    "lfe",
];
const FAILURE_STATUS: i32 = 1;
const VALVE_LIMIT: Duration = Duration::from_secs(10);
const ACCESS_DENIED: &str = "Failure: Access denied";
const HALF_WORD_BITS: u32 = 16;
const HALF_WORD_MASK: u32 = 0xffff;

#[derive(Clone, Debug)]
pub struct FakePort {
    pub name: String,
    pub label: String,
    pub priority: u64,
}

pub fn port(name: &str, label: &str, priority: u64) -> FakePort {
    FakePort {
        name: name.to_owned(),
        label: label.to_owned(),
        priority,
    }
}

/// One sink or source; channels keep the server's ordered map with raw volumes.
#[derive(Clone, Debug)]
pub struct FakeEndpoint {
    pub index: u32,
    pub name: String,
    pub channels: Vec<(String, u32)>,
    pub muted: bool,
    pub ports: Vec<FakePort>,
    pub active_port: Option<String>,
    pub card: Option<u32>,
    pub monitor: Option<String>,
}

pub fn endpoint(index: u32, name: &str, map: &[&str], volume: u32) -> FakeEndpoint {
    FakeEndpoint {
        index,
        name: name.to_owned(),
        channels: map
            .iter()
            .map(|name| ((*name).to_owned(), volume))
            .collect(),
        muted: false,
        ports: Vec::new(),
        active_port: None,
        card: None,
        monitor: None,
    }
}

#[derive(Clone, Debug)]
pub struct FakeCard {
    pub index: u32,
    pub name: String,
    pub profiles: Vec<(String, Value, u64)>,
    pub active: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FakeStream {
    pub index: u32,
    pub endpoint: u32,
    pub client: Option<u32>,
    pub channels: Vec<(String, u32)>,
    pub muted: bool,
    pub corked: bool,
    pub properties: Vec<(String, String)>,
}

type Hook = Box<dyn FnOnce(&mut FakeServer) + Send>;

/// In-memory server answering lists from state that set commands mutate. Hooks run once after
/// their verb; refused verbs fail like pactl; ignore_writes acknowledges without applying.
pub struct FakeServer {
    pub server_string: String,
    pub cookie: u32,
    pub sinks: Vec<FakeEndpoint>,
    pub sources: Vec<FakeEndpoint>,
    pub cards: Vec<FakeCard>,
    pub sink_inputs: Vec<FakeStream>,
    pub source_outputs: Vec<FakeStream>,
    pub default_sink: String,
    pub default_source: String,
    pub ignore_writes: bool,
    pub refuse: Vec<String>,
    pub hooks: Vec<(String, Hook)>,
    pub log: Vec<Vec<String>>,
}

impl FakeServer {
    pub fn empty() -> Self {
        Self {
            server_string: SERVER_STRING.to_owned(),
            cookie: FIRST_COOKIE,
            sinks: Vec::new(),
            sources: Vec::new(),
            cards: Vec::new(),
            sink_inputs: Vec::new(),
            source_outputs: Vec::new(),
            default_sink: String::new(),
            default_source: String::new(),
            ignore_writes: false,
            refuse: Vec::new(),
            hooks: Vec::new(),
            log: Vec::new(),
        }
    }

    /// A stereo sink with three ports, a card sink, a microphone, a sink monitor, one card
    /// with stereo/5.1/7.1 profiles and one stream per direction.
    pub fn standard() -> Self {
        let mut server = Self::empty();
        let mut sink = endpoint(SINK_INDEX, SINK_NAME, &STEREO_MAP, NORMAL);
        sink.ports = vec![
            port(SPEAKER_PORT, AVAILABLE_LABEL, SPEAKER_PRIORITY),
            port(HEADPHONE_PORT, UNAVAILABLE_LABEL, HEADPHONE_PRIORITY),
            port(HDMI_PORT, UNKNOWN_LABEL, HDMI_PRIORITY),
        ];
        sink.active_port = Some(SPEAKER_PORT.to_owned());
        let mut card_sink = endpoint(CARD_SINK_INDEX, CARD_SINK_NAME, &STEREO_MAP, NORMAL);
        card_sink.card = Some(CARD_INDEX);
        let mut monitor = endpoint(MONITOR_INDEX, MONITOR_NAME, &STEREO_MAP, NORMAL);
        monitor.monitor = Some(SINK_NAME.to_owned());
        server.sinks = vec![sink, card_sink];
        server.sources = vec![
            endpoint(SOURCE_INDEX, SOURCE_NAME, &STEREO_MAP, HALF),
            monitor,
        ];
        server.cards = vec![FakeCard {
            index: CARD_INDEX,
            name: CARD_NAME.to_owned(),
            profiles: vec![
                (STEREO_PROFILE.to_owned(), json!("yes"), 100),
                (SURROUND51_PROFILE.to_owned(), json!(true), 80),
                (SURROUND71_PROFILE.to_owned(), json!("no"), 90),
            ],
            active: Some(STEREO_PROFILE.to_owned()),
        }];
        server.sink_inputs = vec![stream(PLAYBACK_STREAM_INDEX, SINK_INDEX)];
        server.source_outputs = vec![stream(CAPTURE_STREAM_INDEX, SOURCE_INDEX)];
        server.default_sink = SINK_NAME.to_owned();
        server.default_source = SOURCE_NAME.to_owned();
        server
    }

    pub fn hook(&mut self, verb: &str, hook: impl FnOnce(&mut FakeServer) + Send + 'static) {
        self.hooks.push((verb.to_owned(), Box::new(hook)));
    }

    /// The verbs (last argument word before operands) of every logged command.
    pub fn verbs(&self) -> Vec<String> {
        self.log
            .iter()
            .map(|arguments| verb_of(arguments))
            .collect()
    }

    pub fn writes(&self) -> Vec<Vec<String>> {
        self.log
            .iter()
            .filter(|arguments| is_write(&verb_of(arguments)))
            .cloned()
            .collect()
    }
}

pub fn stream(index: u32, endpoint: u32) -> FakeStream {
    FakeStream {
        index,
        endpoint,
        client: Some(CLIENT_INDEX),
        channels: STEREO_MAP
            .iter()
            .map(|name| ((*name).to_owned(), NORMAL))
            .collect(),
        muted: false,
        corked: false,
        properties: vec![("application.name".to_owned(), STREAM_APPLICATION.to_owned())],
    }
}

fn verb_of(arguments: &[String]) -> String {
    let separator = arguments.iter().position(|item| item == "--").unwrap_or(0);
    arguments.get(separator + 1).cloned().unwrap_or_default()
}

fn is_write(verb: &str) -> bool {
    verb.starts_with("set-") || verb.starts_with("move-")
}

pub struct FakePactl {
    pub state: Mutex<FakeServer>,
}

impl FakePactl {
    pub fn server(&self) -> MutexGuard<'_, FakeServer> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// Build a fake runner and an adapter that owns it; nothing runs until a request is polled.
pub fn fake(server: FakeServer) -> (Arc<FakePactl>, PulseAudioAdapter) {
    let runner = Arc::new(FakePactl {
        state: Mutex::new(server),
    });
    let adapter = PulseAudioAdapter::new(runner.clone());
    (runner, adapter)
}

/// Await an admitted adapter future within the shared wait limit.
pub fn done<T>(future: Result<PulseFuture<T>, PulseError>) -> Result<T, PulseError> {
    wait(&mut future.expect("the adapter admitted the request"))
}

fn success(stdout: Vec<u8>) -> Result<PulseCommandOutput, PulseError> {
    Ok(PulseCommandOutput {
        status: 0,
        stdout,
        stderr: Vec::new(),
    })
}

fn json_output(value: Value) -> Result<PulseCommandOutput, PulseError> {
    success(serde_json::to_vec(&value).unwrap())
}

fn volume_json(channels: &[(String, u32)]) -> Value {
    let mut volume = serde_json::Map::new();
    for (name, raw) in channels {
        volume.insert(name.clone(), json!({ "value": raw }));
    }
    Value::Object(volume)
}

fn map_text(channels: &[(String, u32)]) -> String {
    let names: Vec<&str> = channels.iter().map(|(name, _)| name.as_str()).collect();
    names.join(",")
}

fn endpoint_json(item: &FakeEndpoint) -> Value {
    let ports: Vec<Value> = item
        .ports
        .iter()
        .map(|port| {
            json!({"name": port.name, "description": format!("{} jack", port.name),
                "availability": port.label, "priority": port.priority})
        })
        .collect();
    json!({"index": item.index, "name": item.name, "card": item.card, "mute": item.muted,
        "channel_map": map_text(&item.channels), "volume": volume_json(&item.channels),
        "ports": ports, "active_port": item.active_port, "monitor_source": item.monitor})
}

fn card_json(card: &FakeCard) -> Value {
    let mut profiles = serde_json::Map::new();
    for (name, available, priority) in &card.profiles {
        profiles.insert(
            name.clone(),
            json!({"available": available, "priority": priority}),
        );
    }
    json!({"index": card.index, "name": card.name, "profiles": profiles,
        "active_profile": card.active})
}

fn stream_json(item: &FakeStream, route_field: &str) -> Value {
    let mut properties = serde_json::Map::new();
    for (key, value) in &item.properties {
        properties.insert(key.clone(), json!(value));
    }
    let mut value = json!({"index": item.index, "client": item.client,
        "owner_module": MODULE_INDEX.to_string(), "driver": STREAM_DRIVER,
        "sample_specification": STREAM_SAMPLE_SPEC, "channel_map": map_text(&item.channels),
        "volume": volume_json(&item.channels), "properties": properties, "mute": item.muted,
        "corked": item.corked});
    value[route_field] = json!(item.endpoint);
    value
}

fn cookie_text(cookie: u32) -> String {
    format!(
        "{:04x}:{:04x}",
        cookie >> HALF_WORD_BITS,
        cookie & HALF_WORD_MASK
    )
}

fn refused(arguments: &[String]) -> Result<PulseCommandOutput, PulseError> {
    let _ = arguments;
    Ok(PulseCommandOutput {
        status: FAILURE_STATUS,
        stdout: Vec::new(),
        stderr: ACCESS_DENIED.as_bytes().to_vec(),
    })
}

/// Recreate the card's sinks for the new profile, as PulseAudio does on a profile switch.
fn rebuild_card_sinks(server: &mut FakeServer, card: u32, profile: &str) {
    let map: &[&str] = if profile.contains("surround-51") {
        &SURROUND51_MAP
    } else {
        &STEREO_MAP
    };
    for sink in server
        .sinks
        .iter_mut()
        .filter(|sink| sink.card == Some(card))
    {
        let suffix = profile.trim_start_matches("output:");
        sink.index += SINK_PROFILE_INDEX_STEP;
        sink.name = format!("alsa_output.hex.{suffix}");
        sink.channels = map
            .iter()
            .map(|name| ((*name).to_owned(), NORMAL))
            .collect();
    }
}

fn apply_write(server: &mut FakeServer, verb: &str, operands: &[String]) -> Result<(), String> {
    let (noun, action) = verb
        .trim_start_matches("set-")
        .split_once('-')
        .unwrap_or(("", ""));
    match verb {
        "set-card-profile" => {
            let card = server
                .cards
                .iter_mut()
                .find(|card| card.name == operands[0])
                .ok_or("No such entity")?;
            card.active = Some(operands[1].clone());
            let index = card.index;
            rebuild_card_sinks(server, index, &operands[1]);
            return Ok(());
        }
        "set-default-sink" => server.default_sink = operands[0].clone(),
        "set-default-source" => server.default_source = operands[0].clone(),
        "move-sink-input" | "move-source-output" => {
            let index: u32 = operands[0].parse().map_err(|_| "Invalid index")?;
            let (streams, targets) = if verb == "move-sink-input" {
                (&mut server.sink_inputs, &server.sinks)
            } else {
                (&mut server.source_outputs, &server.sources)
            };
            let target = targets
                .iter()
                .find(|item| item.name == operands[1])
                .ok_or("No such entity")?
                .index;
            let stream = streams
                .iter_mut()
                .find(|item| item.index == index)
                .ok_or("No such entity")?;
            stream.endpoint = target;
        }
        _ => {
            let endpoints = if noun == "source" {
                &mut server.sources
            } else {
                &mut server.sinks
            };
            let item = endpoints
                .iter_mut()
                .find(|item| item.name == operands[0])
                .ok_or("No such entity")?;
            match action {
                "volume" => {
                    let raw: Vec<u32> = operands[1..].iter().map(|v| v.parse().unwrap()).collect();
                    if raw.len() != item.channels.len() {
                        return Err("Invalid volume specification".into());
                    }
                    for ((_, volume), value) in item.channels.iter_mut().zip(raw) {
                        *volume = value;
                    }
                }
                "mute" => item.muted = operands[1] == "1",
                "port" => item.active_port = Some(operands[1].clone()),
                other => return Err(format!("unsupported fake action {other}")),
            }
        }
    }
    Ok(())
}

impl PulseCommandRunner for FakePactl {
    fn run(&self, arguments: &[String]) -> Result<PulseCommandOutput, PulseError> {
        let mut server = self.server();
        server.log.push(arguments.to_vec());
        let mut words = arguments.iter().peekable();
        if let Some(first) = words.peek() {
            if let Some(target) = first.strip_prefix("--server=") {
                assert_eq!(
                    target, server.server_string,
                    "a command left the observed server"
                );
                words.next();
            }
        }
        let words: Vec<String> = words.cloned().collect();
        let separator = words.iter().position(|item| item == "--").unwrap();
        let verb = words[separator + 1].clone();
        let operands = words[separator + 2..].to_vec();
        let output = if server.refuse.contains(&verb) {
            refused(arguments)
        } else {
            match verb.as_str() {
                "info" => json_output(json!({"server_string": server.server_string,
                    "server_name": "pulseaudio", "server_version": "17.0",
                    "user_name": "tester", "host_name": "localhost",
                    "server_protocol_version": PROTOCOL_VERSION,
                    "cookie": cookie_text(server.cookie)})),
                "list" => {
                    let value = match operands[0].as_str() {
                        "cards" => Value::Array(server.cards.iter().map(card_json).collect()),
                        "sinks" => Value::Array(server.sinks.iter().map(endpoint_json).collect()),
                        "sources" => {
                            Value::Array(server.sources.iter().map(endpoint_json).collect())
                        }
                        "sink-inputs" => Value::Array(
                            server
                                .sink_inputs
                                .iter()
                                .map(|item| stream_json(item, "sink"))
                                .collect(),
                        ),
                        "source-outputs" => Value::Array(
                            server
                                .source_outputs
                                .iter()
                                .map(|item| stream_json(item, "source"))
                                .collect(),
                        ),
                        other => panic!("unexpected list kind {other}"),
                    };
                    json_output(value)
                }
                "get-default-sink" => success(format!("{}\n", server.default_sink).into_bytes()),
                "get-default-source" => {
                    success(format!("{}\n", server.default_source).into_bytes())
                }
                write if is_write(write) => {
                    if server.ignore_writes {
                        success(Vec::new())
                    } else {
                        match apply_write(&mut server, write, &operands) {
                            Ok(()) => success(Vec::new()),
                            Err(_) => refused(arguments),
                        }
                    }
                }
                other => panic!("unexpected pactl verb {other}"),
            }
        };
        if let Some(position) = server.hooks.iter().position(|(name, _)| *name == verb) {
            let (_, hook) = server.hooks.remove(position);
            hook(&mut server);
        }
        output
    }
}

/// A reopenable barrier: pass blocks while closed, bounded by the wait limit.
#[derive(Default)]
pub struct Valve {
    closed: Mutex<bool>,
    changed: Condvar,
}

impl Valve {
    pub fn close(&self) {
        *self.closed.lock().unwrap() = true;
    }

    pub fn open(&self) {
        *self.closed.lock().unwrap() = false;
        self.changed.notify_all();
    }

    fn pass(&self) {
        let closed = self.closed.lock().unwrap();
        let _closed = self
            .changed
            .wait_timeout_while(closed, VALVE_LIMIT, |closed| *closed)
            .unwrap();
    }
}

/// FakePactl behind a valve; entered counts commands that reached the runner, so tests can
/// tell a running request from queued ones without timing assumptions.
pub struct GatedPactl {
    pub valve: Valve,
    pub entered: Mutex<Vec<Vec<String>>>,
    pub inner: FakePactl,
}

impl GatedPactl {
    pub fn new(server: FakeServer) -> (Arc<Self>, PulseAudioAdapter) {
        let runner = Arc::new(Self {
            valve: Valve::default(),
            entered: Mutex::new(Vec::new()),
            inner: FakePactl {
                state: Mutex::new(server),
            },
        });
        let adapter = PulseAudioAdapter::new(runner.clone());
        (runner, adapter)
    }

    pub fn entered(&self) -> usize {
        self.entered.lock().unwrap().len()
    }

    /// Spin until count commands have entered the runner, bounded by the wait limit.
    pub fn await_entered(&self, count: usize) {
        let deadline = Instant::now() + WAIT_LIMIT;
        while self.entered() < count {
            assert!(Instant::now() < deadline, "the runner never entered");
            std::thread::yield_now();
        }
    }
}

impl PulseCommandRunner for GatedPactl {
    fn run(&self, arguments: &[String]) -> Result<PulseCommandOutput, PulseError> {
        self.entered.lock().unwrap().push(arguments.to_vec());
        self.valve.pass();
        self.inner.run(arguments)
    }
}

/// Spin until the condition holds, bounded by the wait limit.
pub fn eventually(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::yield_now();
    }
}

// PulseAudio native wire helpers for the far end of a socketpair.

pub const NATIVE_DESCRIPTOR_BYTES: usize = 20;
pub const NATIVE_INVALID_INDEX: u32 = u32::MAX;
pub const NATIVE_ERROR: u32 = 0;
pub const NATIVE_REPLY: u32 = 2;
pub const NATIVE_AUTH: u32 = 8;
pub const NATIVE_SET_CLIENT_NAME: u32 = 9;
pub const NATIVE_SERVER_TIMEOUT: Duration = Duration::from_secs(5);
const WORD_BYTES: usize = 4;

/// Tag encoder mirroring PulseAudio's tagstruct layout.
#[derive(Default)]
pub struct TagWriter {
    pub bytes: Vec<u8>,
}

impl TagWriter {
    pub fn u32(mut self, value: u32) -> Self {
        self.bytes.push(b'L');
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn boolean(mut self, value: bool) -> Self {
        self.bytes.push(if value { b'1' } else { b'0' });
        self
    }

    pub fn string(mut self, value: Option<&str>) -> Self {
        match value {
            Some(text) => {
                self.bytes.push(b't');
                self.bytes.extend_from_slice(text.as_bytes());
                self.bytes.push(0);
            }
            None => self.bytes.push(b'N'),
        }
        self
    }

    pub fn usec(mut self, value: u64) -> Self {
        self.bytes.push(b'U');
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn sample(mut self, format: u8, rate: u32, positions: &[u8]) -> Self {
        self.bytes.push(b'a');
        self.bytes.push(format);
        self.bytes.push(positions.len() as u8);
        self.bytes.extend_from_slice(&rate.to_be_bytes());
        self.bytes.push(b'm');
        self.bytes.push(positions.len() as u8);
        self.bytes.extend_from_slice(positions);
        self
    }

    pub fn raw(mut self, bytes: &[u8]) -> Self {
        self.bytes.extend_from_slice(bytes);
        self
    }
}

pub fn native_command(command: u32, tag: u32) -> TagWriter {
    TagWriter::default().u32(command).u32(tag)
}

pub fn descriptor(length: usize, channel: u32) -> [u8; NATIVE_DESCRIPTOR_BYTES] {
    let mut bytes = [0; NATIVE_DESCRIPTOR_BYTES];
    bytes[..WORD_BYTES].copy_from_slice(&(length as u32).to_be_bytes());
    bytes[WORD_BYTES..WORD_BYTES * 2].copy_from_slice(&channel.to_be_bytes());
    bytes
}

/// One frame received by the fake server: channel and complete payload.
#[derive(Debug)]
pub struct NativeFrame {
    pub channel: u32,
    pub payload: Vec<u8>,
}

impl NativeFrame {
    pub fn word(&self, index: usize) -> u32 {
        let offset = index * (WORD_BYTES + 1) + 1;
        assert_eq!(self.payload[offset - 1], b'L');
        u32::from_be_bytes(
            self.payload[offset..offset + WORD_BYTES]
                .try_into()
                .unwrap(),
        )
    }

    pub fn command(&self) -> u32 {
        self.word(0)
    }

    pub fn tag(&self) -> u32 {
        self.word(1)
    }

    /// Bytes after the command and tag words.
    pub fn body(&self) -> &[u8] {
        &self.payload[2 * (WORD_BYTES + 1)..]
    }
}

/// Blocking far end of the client socket with a read timeout, so no test can hang.
pub struct NativeServer {
    pub stream: UnixStream,
}

impl NativeServer {
    pub fn pair() -> (Self, UnixStream) {
        let (server, client) = UnixStream::pair().unwrap();
        server
            .set_read_timeout(Some(NATIVE_SERVER_TIMEOUT))
            .unwrap();
        (Self { stream: server }, client)
    }

    pub fn read_frame(&mut self) -> NativeFrame {
        let mut header = [0; NATIVE_DESCRIPTOR_BYTES];
        self.stream.read_exact(&mut header).unwrap();
        let length = u32::from_be_bytes(header[..WORD_BYTES].try_into().unwrap()) as usize;
        let channel = u32::from_be_bytes(header[WORD_BYTES..WORD_BYTES * 2].try_into().unwrap());
        let mut payload = vec![0; length];
        self.stream.read_exact(&mut payload).unwrap();
        NativeFrame { channel, payload }
    }

    pub fn send_raw(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).unwrap();
    }

    pub fn send_frame(&mut self, channel: u32, payload: &[u8]) {
        self.send_raw(&descriptor(payload.len(), channel));
        self.send_raw(payload);
    }

    pub fn send(&mut self, tags: TagWriter) {
        self.send_frame(NATIVE_INVALID_INDEX, &tags.bytes);
    }

    pub fn reply(&mut self, tag: u32, body: TagWriter) {
        self.send(native_command(NATIVE_REPLY, tag).raw(&body.bytes));
    }

    pub fn error(&mut self, tag: u32, code: u32) {
        self.send(native_command(NATIVE_ERROR, tag).u32(code));
    }
}

// Read-only control-node helpers. They open ALSA control descriptors only, never PCM.

/// Factory input the real open path refuses before touching the filesystem.
pub const UNREACHABLE_CONTROL_CARD: u32 = MAX_AUDIO_CONTROL_CARD_INDEX + 1;

pub fn refused_control() -> Result<AudioControlDevice, AudioDeviceError> {
    AudioControlDevice::open(UNREACHABLE_CONTROL_CARD, AudioControlOpenMode::ReadOnly)
}

/// Discovered control nodes; every test using hardware first checks this list.
pub fn control_nodes() -> Vec<AudioControlNode> {
    AudioControlDevice::discover().expect("control discovery is a read-only directory scan")
}

pub fn open_read_only(card: u32) -> AudioControlDevice {
    AudioControlDevice::open(card, AudioControlOpenMode::ReadOnly).expect("read-only control open")
}

/// A control worker whose factory opens one card read-only; the descriptor never writes.
pub fn control_worker(card: u32) -> AudioDeviceWorker {
    AudioDeviceWorker::new(move || AudioControlDevice::open(card, AudioControlOpenMode::ReadOnly))
        .expect("control worker thread")
}

/// Submit one request and wait for its owned terminal reply.
pub fn ask(
    worker: &AudioDeviceWorker,
    request: AudioDeviceRequest,
) -> Result<AudioDeviceReply, AudioDeviceWorkerError> {
    let mut future = worker
        .submit(request)
        .expect("the worker admitted the request");
    wait(&mut future)
}

/// Fresh metadata of every control the worker's own descriptor lists.
pub fn worker_controls(worker: &AudioDeviceWorker) -> Vec<AudioControlInfo> {
    let Ok(AudioDeviceReply::Controls(ids)) = ask(worker, AudioDeviceRequest::ListControls) else {
        panic!("ListControls failed");
    };
    ids.into_iter()
        .map(
            |id| match ask(worker, AudioDeviceRequest::ControlInfo(id)) {
                Ok(AudioDeviceReply::ControlInfo(info)) => info,
                other => panic!("ControlInfo failed: {other:?}"),
            },
        )
        .collect()
}

/// The first card whose controls satisfy the predicate, with a worker on that card and the
/// matching metadata snapshots in catalog order. None means this machine lacks such controls.
pub fn card_with(
    predicate: impl Fn(&AudioControlInfo) -> bool,
) -> Option<(u32, AudioDeviceWorker, Vec<AudioControlInfo>)> {
    for node in control_nodes() {
        let worker = control_worker(node.card_index);
        let matching: Vec<_> = worker_controls(&worker)
            .into_iter()
            .filter(|info| predicate(info))
            .collect();
        if !matching.is_empty() {
            return Some((node.card_index, worker, matching));
        }
    }
    None
}

/// Report a hardware-dependent scenario this machine cannot exercise.
pub fn skip(what: &str) {
    eprintln!("hex-h02: no control node offers {what}; scenario skipped");
}

pub fn card_info(worker: &AudioDeviceWorker) -> AudioDeviceCard {
    match ask(worker, AudioDeviceRequest::CardInfo) {
        Ok(AudioDeviceReply::CardInfo { card, .. }) => card,
        other => panic!("CardInfo failed: {other:?}"),
    }
}

/// Find the first control matching the predicate and return its card with a fresh descriptor.
pub fn find_control(
    predicate: impl Fn(&AudioControlInfo) -> bool,
) -> Option<(AudioControlDevice, AudioControlId, AudioControlInfo)> {
    for node in control_nodes() {
        let mut device = open_read_only(node.card_index);
        let ids = device.list_controls().unwrap();
        for id in ids {
            let info = device.control_info(&id).unwrap();
            if predicate(&info) {
                return Some((device, id, info));
            }
        }
    }
    None
}

pub fn is_mixer(info: &AudioControlInfo, kind: AudioControlType) -> bool {
    info.id().interface() == AudioControlInterface::Mixer
        && info.control_type() == kind
        && info.is_readable()
        && !info.is_inactive()
}
