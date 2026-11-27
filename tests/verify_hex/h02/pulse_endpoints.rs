//! Module: hex_toolkit.tests.verify_hex.h02.pulse_endpoints
//! Purpose: Prove PulseAudio endpoint discovery, sealed endpoint tokens, port and default
//! routing, volume and mute commands, software channel mute and failure history.
//! Created: 2026-11-18
//! Architecture: Every scenario drives the real adapter worker against FakePactl, whose
//! in-memory server applies set commands, so readback and journals behave as on a server.
//! Tests inspect the fake's command log to prove which writes were or were not attempted.

use crate::hex_h02_support::{
    AVAILABLE_LABEL, CARD_SINK_NAME, FakePactl, FakeServer, HALF, HDMI_PORT, HDMI_PRIORITY,
    HEADPHONE_PORT, MONITOR_NAME, NORMAL, PLAYBACK_STREAM_INDEX, RESTARTED_COOKIE, SINK_INDEX,
    SINK_NAME, SOURCE_NAME, SPEAKER_PORT, STEREO_MAP, UNKNOWN_LABEL, done, endpoint, fake, port,
};
use hex_toolkit::ChannelPosition::{FrontCenter, FrontLeft, FrontRight};
use hex_toolkit::{
    MAX_PACTL_VOLUME_CHANNELS, MAX_PULSE_CHANNELS, MAX_PULSE_ENDPOINTS, MAX_PULSE_PORTS,
    MAX_PULSE_TEXT_BYTES, PulseAudioAdapter, PulseAvailability, PulseEndpoint,
    PulseEndpointCommand, PulseEndpointDirection, PulseEndpointId, PulseError, PulsePortPolicy,
    PulseSoftwareMute, PulseVolumePercent,
};

const QUARTER: u32 = NORMAL / 4;
const THIRD_PERCENT: f64 = 33.3;
const THIRD_RAW: u32 = 21_823;
const EXTERNAL_RAW: u32 = 1_000;
const AUX_NAME: &str = "aux0";

fn percent(value: f64) -> PulseVolumePercent {
    PulseVolumePercent::new(value).unwrap()
}

fn discover(adapter: &PulseAudioAdapter, direction: PulseEndpointDirection) -> Vec<PulseEndpoint> {
    done(adapter.discover_endpoints_async(direction)).unwrap()
}

fn named(endpoints: &[PulseEndpoint], name: &str) -> PulseEndpoint {
    endpoints
        .iter()
        .find(|item| item.id.name() == name)
        .unwrap()
        .clone()
}

fn sink_id(adapter: &PulseAudioAdapter) -> PulseEndpointId {
    named(
        &discover(adapter, PulseEndpointDirection::Playback),
        SINK_NAME,
    )
    .id
}

fn apply(
    adapter: &PulseAudioAdapter,
    id: &PulseEndpointId,
    command: PulseEndpointCommand,
) -> Result<(), PulseError> {
    done(adapter.apply_endpoint_async(id, &command))
}

fn observe(adapter: &PulseAudioAdapter, id: &PulseEndpointId) -> Result<PulseEndpoint, PulseError> {
    done(adapter.observe_endpoint_async(id))
}

fn raw(endpoint: &PulseEndpoint) -> Vec<u32> {
    endpoint
        .channels
        .iter()
        .map(|item| item.raw_volume)
        .collect()
}

fn write_count(runner: &FakePactl) -> usize {
    runner.server().writes().len()
}

fn last_write(runner: &FakePactl) -> Vec<String> {
    let writes = runner.server().writes();
    let arguments = writes.last().unwrap();
    let separator = arguments.iter().position(|item| item == "--").unwrap();
    arguments[separator + 1..].to_vec()
}

fn volume_write(verb: &str, name: &str, volumes: &[u32]) -> Vec<String> {
    let mut expected = vec![verb.to_owned(), name.to_owned()];
    expected.extend(volumes.iter().map(u32::to_string));
    expected
}

fn mute_channel(channel: hex_toolkit::ChannelPosition, muted: bool) -> PulseEndpointCommand {
    PulseEndpointCommand::SetChannelMuted { channel, muted }
}

#[test]
fn discovery_keeps_ordered_raw_channels_ports_labels_and_monitor_association() {
    let (runner, adapter) = fake(FakeServer::standard());
    let playback = discover(&adapter, PulseEndpointDirection::Playback);
    assert_eq!(playback.len(), 2);
    let sink = named(&playback, SINK_NAME);
    assert_eq!(sink.id.direction(), PulseEndpointDirection::Playback);
    assert_eq!(sink.id.index(), SINK_INDEX);
    assert_eq!(sink.id.channel_names(), STEREO_MAP);
    assert_eq!(sink.channels[0].position, Some(FrontLeft));
    assert_eq!(sink.channels[1].position, Some(FrontRight));
    assert_eq!(raw(&sink), [NORMAL, NORMAL]);
    assert!(!sink.muted);
    assert_eq!(sink.active_port.as_deref(), Some(SPEAKER_PORT));
    let availability: Vec<_> = sink.ports.iter().map(|item| item.availability).collect();
    assert_eq!(
        availability,
        [
            PulseAvailability::Available,
            PulseAvailability::Unavailable,
            PulseAvailability::Unknown
        ]
    );
    assert_eq!(sink.ports[2].availability_label, UNKNOWN_LABEL);
    assert_eq!(sink.ports[2].priority, HDMI_PRIORITY);
    assert_eq!(sink.ports[2].description, format!("{HDMI_PORT} jack"));
    assert_eq!(sink.monitor_source, None);
    assert!(sink.software_mutes.is_empty());
    let capture = discover(&adapter, PulseEndpointDirection::Capture);
    let monitor = named(&capture, MONITOR_NAME);
    assert_eq!(monitor.id.direction(), PulseEndpointDirection::Capture);
    assert_eq!(monitor.monitor_source.as_deref(), Some(SINK_NAME));
    assert_eq!(raw(&named(&capture, SOURCE_NAME)), [HALF, HALF]);
    assert_eq!(
        runner.server().verbs(),
        ["info", "list", "info", "info", "list", "info"]
    );
    assert_eq!(write_count(&runner), 0, "discovery wrote to the server");
}

#[test]
fn discovery_rejects_malformed_and_oversized_endpoint_listings() {
    let cases: Vec<(&str, Box<dyn Fn(&mut FakeServer)>, PulseError)> = vec![
        (
            "active port absent from ports",
            Box::new(|server| server.sinks[0].active_port = Some("missing".into())),
            PulseError::InvalidJson("active port absent from advertised ports".into()),
        ),
        (
            "duplicate index",
            Box::new(|server| server.sinks[1].index = SINK_INDEX),
            PulseError::InvalidJson("duplicate endpoint index or name".into()),
        ),
        (
            "duplicate port",
            Box::new(|server| server.sinks[0].ports[1].name = SPEAKER_PORT.into()),
            PulseError::InvalidJson("duplicate port name".into()),
        ),
        (
            "too many channels",
            Box::new(|server| {
                let aux: Vec<String> = (0..=MAX_PULSE_CHANNELS)
                    .map(|i| format!("aux{i}"))
                    .collect();
                server.sinks[0].channels = aux.into_iter().map(|name| (name, NORMAL)).collect();
            }),
            PulseError::EndpointLimit("channel count"),
        ),
        (
            "too many endpoints",
            Box::new(|server| {
                server.sinks = (0..=MAX_PULSE_ENDPOINTS as u32)
                    .map(|index| endpoint(index, &format!("sink{index}"), &STEREO_MAP, NORMAL))
                    .collect();
            }),
            PulseError::EndpointLimit("endpoint count"),
        ),
        (
            "too many ports",
            Box::new(|server| {
                server.sinks[0].ports = (0..=MAX_PULSE_PORTS)
                    .map(|index| port(&format!("port{index}"), AVAILABLE_LABEL, 0))
                    .collect();
                server.sinks[0].active_port = None;
            }),
            PulseError::EndpointLimit("port count"),
        ),
        (
            "oversized name",
            Box::new(|server| server.sinks[0].name = "n".repeat(MAX_PULSE_TEXT_BYTES + 1)),
            PulseError::EndpointLimit("text bytes"),
        ),
    ];
    for (what, edit, expected) in cases {
        let mut server = FakeServer::standard();
        edit(&mut server);
        let (runner, adapter) = fake(server);
        let result = done(adapter.discover_endpoints_async(PulseEndpointDirection::Playback));
        assert_eq!(result.err(), Some(expected), "{what}");
        assert_eq!(write_count(&runner), 0);
    }
    // The maximum text length itself is accepted.
    let mut server = FakeServer::standard();
    server.sinks[0].name = "n".repeat(MAX_PULSE_TEXT_BYTES);
    let (_, adapter) = fake(server);
    assert_eq!(
        discover(&adapter, PulseEndpointDirection::Playback).len(),
        2
    );
}

#[test]
fn endpoint_tokens_refetch_identity_and_reject_foreign_changed_or_stale_tokens() {
    let (runner, adapter) = fake(FakeServer::standard());
    let (_, other) = fake(FakeServer::standard());
    let id = sink_id(&adapter);
    let fresh = observe(&adapter, &id).unwrap();
    assert_eq!(fresh.id, id);
    let mute = PulseEndpointCommand::SetMuted(true);
    assert_eq!(
        other.observe_endpoint_async(&id).err(),
        Some(PulseError::EndpointChanged)
    );
    assert_eq!(
        other.apply_endpoint_async(&id, &mute).err(),
        Some(PulseError::EndpointChanged)
    );
    // A rename or a changed ordered map is a different endpoint behind the same index.
    runner.server().sinks[0].name = "renamed".into();
    assert_eq!(
        observe(&adapter, &id).err(),
        Some(PulseError::EndpointChanged)
    );
    assert_eq!(
        apply(&adapter, &id, mute.clone()),
        Err(PulseError::EndpointChanged)
    );
    runner.server().sinks[0].name = SINK_NAME.into();
    runner.server().sinks[0].channels.reverse();
    assert_eq!(
        observe(&adapter, &id).err(),
        Some(PulseError::EndpointChanged)
    );
    runner.server().sinks[0].channels.reverse();
    assert!(observe(&adapter, &id).is_ok());
    assert_eq!(write_count(&runner), 0);
    // A restarted server instance invalidates the token's session.
    let expected = id.server_session().identity().clone();
    runner.server().cookie = RESTARTED_COOKIE;
    match observe(&adapter, &id) {
        Err(PulseError::ServerChanged {
            expected: before,
            observed,
        }) => {
            assert_eq!(before, expected);
            assert_eq!(observed.instance_cookie, RESTARTED_COOKIE);
        }
        other => panic!("expected ServerChanged, got {other:?}"),
    }
    assert!(!adapter.session_is_current(id.server_session()));
    assert_eq!(
        observe(&adapter, &id).err(),
        Some(PulseError::ServerSessionInvalidated)
    );
    // Rediscovery yields a current token; a failed command starts a new epoch again.
    let renewed = sink_id(&adapter);
    assert_ne!(renewed, id);
    assert!(adapter.session_is_current(renewed.server_session()));
    runner.server().refuse.push("list".into());
    assert!(matches!(
        observe(&adapter, &renewed),
        Err(PulseError::CommandFailed { .. })
    ));
    runner.server().refuse.clear();
    assert!(!adapter.session_is_current(renewed.server_session()));
    assert_eq!(
        observe(&adapter, &renewed).err(),
        Some(PulseError::ServerSessionInvalidated)
    );
    assert_eq!(write_count(&runner), 0);
}

#[test]
fn port_policy_checks_fresh_availability_before_writing_and_reads_back_the_active_port() {
    let (runner, adapter) = fake(FakeServer::standard());
    let id = sink_id(&adapter);
    let set_port = |name: &str, policy| PulseEndpointCommand::SetPort {
        name: name.into(),
        policy,
    };
    let require = PulsePortPolicy::RequireAvailable;
    let allow = PulsePortPolicy::AllowUnknown;
    assert_eq!(
        apply(&adapter, &id, set_port(HDMI_PORT, require)),
        Err(PulseError::UnavailablePort)
    );
    assert_eq!(
        apply(&adapter, &id, set_port(HEADPHONE_PORT, allow)),
        Err(PulseError::UnavailablePort)
    );
    assert_eq!(
        apply(&adapter, &id, set_port("missing", allow)),
        Err(PulseError::UnknownPort)
    );
    assert!(matches!(
        adapter.apply_endpoint_async(&id, &set_port("bad\0port", allow)),
        Err(PulseError::InvalidJson(_))
    ));
    assert_eq!(write_count(&runner), 0, "a refused port request wrote");
    // Refusals before writing keep the session current.
    assert!(adapter.session_is_current(id.server_session()));
    apply(&adapter, &id, set_port(HDMI_PORT, allow)).unwrap();
    assert_eq!(last_write(&runner), ["set-sink-port", SINK_NAME, HDMI_PORT]);
    assert_eq!(
        observe(&adapter, &id).unwrap().active_port.as_deref(),
        Some(HDMI_PORT)
    );
    apply(&adapter, &id, set_port(SPEAKER_PORT, require)).unwrap();
    assert_eq!(
        observe(&adapter, &id).unwrap().active_port.as_deref(),
        Some(SPEAKER_PORT)
    );
    // An acknowledged port write whose readback differs reports a mismatch.
    runner.server().ignore_writes = true;
    assert_eq!(
        apply(&adapter, &id, set_port(HDMI_PORT, allow)),
        Err(PulseError::ReadbackMismatch)
    );
    assert_eq!(write_count(&runner), 3);
}

#[test]
fn default_endpoint_commands_read_back_the_default_without_moving_streams() {
    let (runner, adapter) = fake(FakeServer::standard());
    let playback = discover(&adapter, PulseEndpointDirection::Playback);
    let card_sink = named(&playback, CARD_SINK_NAME).id;
    apply(&adapter, &card_sink, PulseEndpointCommand::SetDefault).unwrap();
    assert_eq!(last_write(&runner), ["set-default-sink", CARD_SINK_NAME]);
    assert_eq!(runner.server().default_sink, CARD_SINK_NAME);
    assert!(
        runner
            .server()
            .verbs()
            .contains(&"get-default-sink".to_owned())
    );
    // Existing application streams stay where they were.
    let stream = runner.server().sink_inputs[0].clone();
    assert_eq!(
        (stream.index, stream.endpoint),
        (PLAYBACK_STREAM_INDEX, SINK_INDEX)
    );
    let capture = discover(&adapter, PulseEndpointDirection::Capture);
    let monitor = named(&capture, MONITOR_NAME).id;
    apply(&adapter, &monitor, PulseEndpointCommand::SetDefault).unwrap();
    assert_eq!(last_write(&runner), ["set-default-source", MONITOR_NAME]);
    assert_eq!(runner.server().default_source, MONITOR_NAME);
    runner.server().ignore_writes = true;
    let sink = named(&playback, SINK_NAME).id;
    assert_eq!(
        apply(&adapter, &sink, PulseEndpointCommand::SetDefault),
        Err(PulseError::ReadbackMismatch)
    );
    assert_eq!(runner.server().default_sink, CARD_SINK_NAME);
}

#[test]
fn volume_commands_write_complete_raw_vectors_and_preserve_other_channels() {
    let mut server = FakeServer::standard();
    server.sinks[0].channels[1].0 = AUX_NAME.into();
    let (runner, adapter) = fake(server);
    let id = sink_id(&adapter);
    assert_eq!(id.channel_names(), ["front-left", AUX_NAME]);
    apply(
        &adapter,
        &id,
        PulseEndpointCommand::SetVolume(percent(50.0)),
    )
    .unwrap();
    assert_eq!(
        last_write(&runner),
        volume_write("set-sink-volume", SINK_NAME, &[HALF, HALF])
    );
    let channel_volume = PulseEndpointCommand::SetChannelVolume {
        channel: FrontLeft,
        volume: percent(THIRD_PERCENT),
    };
    apply(&adapter, &id, channel_volume).unwrap();
    assert_eq!(
        last_write(&runner),
        volume_write("set-sink-volume", SINK_NAME, &[THIRD_RAW, HALF])
    );
    let observed = observe(&adapter, &id).unwrap();
    assert_eq!(raw(&observed), [THIRD_RAW, HALF]);
    assert_eq!(observed.channels[1].position, None);
    // Endpoint mute is independent of channel volumes.
    apply(&adapter, &id, PulseEndpointCommand::SetMuted(true)).unwrap();
    assert_eq!(last_write(&runner), ["set-sink-mute", SINK_NAME, "1"]);
    let observed = observe(&adapter, &id).unwrap();
    assert!(observed.muted);
    assert_eq!(raw(&observed), [THIRD_RAW, HALF]);
    let writes = write_count(&runner);
    let absent = PulseEndpointCommand::SetChannelVolume {
        channel: FrontCenter,
        volume: percent(50.0),
    };
    assert_eq!(
        apply(&adapter, &id, absent),
        Err(PulseError::UnsupportedChannel)
    );
    assert_eq!(write_count(&runner), writes);
    // Capture endpoints use the source verbs.
    let capture = discover(&adapter, PulseEndpointDirection::Capture);
    let mic = named(&capture, SOURCE_NAME).id;
    apply(
        &adapter,
        &mic,
        PulseEndpointCommand::SetVolume(percent(25.0)),
    )
    .unwrap();
    assert_eq!(
        last_write(&runner),
        volume_write("set-source-volume", SOURCE_NAME, &[QUARTER, QUARTER])
    );
    assert!(adapter.control_revision() >= 4);
}

#[test]
fn software_channel_mute_zeroes_one_channel_and_restores_the_journal_target() {
    let (runner, adapter) = fake(FakeServer::standard());
    let id = sink_id(&adapter);
    apply(&adapter, &id, mute_channel(FrontLeft, true)).unwrap();
    assert_eq!(
        last_write(&runner),
        volume_write("set-sink-volume", SINK_NAME, &[0, NORMAL])
    );
    let observed = observe(&adapter, &id).unwrap();
    assert_eq!(raw(&observed), [0, NORMAL]);
    assert_eq!(
        observed.software_mutes,
        [PulseSoftwareMute {
            channel_name: "front-left".into(),
            restore_raw_volume: NORMAL
        }]
    );
    assert!(!observed.muted, "software mute is not the endpoint switch");
    let writes = write_count(&runner);
    apply(&adapter, &id, mute_channel(FrontLeft, true)).unwrap();
    apply(&adapter, &id, mute_channel(FrontRight, false)).unwrap();
    assert_eq!(write_count(&runner), writes, "a no-op mute wrote");
    // Volume changes keep the muted channel silent and retarget its restore value.
    apply(
        &adapter,
        &id,
        PulseEndpointCommand::SetVolume(percent(50.0)),
    )
    .unwrap();
    assert_eq!(
        last_write(&runner),
        volume_write("set-sink-volume", SINK_NAME, &[0, HALF])
    );
    let channel_volume = PulseEndpointCommand::SetChannelVolume {
        channel: FrontLeft,
        volume: percent(25.0),
    };
    apply(&adapter, &id, channel_volume).unwrap();
    let observed = observe(&adapter, &id).unwrap();
    assert_eq!(raw(&observed), [0, HALF]);
    assert_eq!(observed.software_mutes[0].restore_raw_volume, QUARTER);
    apply(&adapter, &id, mute_channel(FrontLeft, false)).unwrap();
    assert_eq!(
        last_write(&runner),
        volume_write("set-sink-volume", SINK_NAME, &[QUARTER, HALF])
    );
    assert!(observe(&adapter, &id).unwrap().software_mutes.is_empty());
    // Capture endpoints keep a separate journal.
    let capture = discover(&adapter, PulseEndpointDirection::Capture);
    let mic = named(&capture, SOURCE_NAME).id;
    apply(&adapter, &mic, mute_channel(FrontRight, true)).unwrap();
    assert_eq!(
        last_write(&runner),
        volume_write("set-source-volume", SOURCE_NAME, &[HALF, 0])
    );
    assert!(observe(&adapter, &id).unwrap().software_mutes.is_empty());
    assert_eq!(observe(&adapter, &mic).unwrap().software_mutes.len(), 1);
}

#[test]
fn stale_or_invalidated_mute_journals_are_never_restored_silently() {
    let (runner, adapter) = fake(FakeServer::standard());
    let id = sink_id(&adapter);
    apply(&adapter, &id, mute_channel(FrontLeft, true)).unwrap();
    // An external writer raised the muted channel: the journal is dropped, not restored.
    runner.server().sinks[0].channels[0].1 = EXTERNAL_RAW;
    assert_eq!(
        done(adapter.discover_endpoints_async(PulseEndpointDirection::Playback)).err(),
        Some(PulseError::EndpointChanged)
    );
    let writes = write_count(&runner);
    apply(&adapter, &id, mute_channel(FrontLeft, false)).unwrap();
    assert_eq!(write_count(&runner), writes);
    let observed = observe(&adapter, &id).unwrap();
    assert_eq!(raw(&observed), [EXTERNAL_RAW, NORMAL]);
    assert!(observed.software_mutes.is_empty());
    // A port change clears that endpoint's restoration journal.
    apply(&adapter, &id, mute_channel(FrontRight, true)).unwrap();
    let set_port = PulseEndpointCommand::SetPort {
        name: HDMI_PORT.into(),
        policy: PulsePortPolicy::AllowUnknown,
    };
    apply(&adapter, &id, set_port).unwrap();
    assert!(observe(&adapter, &id).unwrap().software_mutes.is_empty());
    apply(&adapter, &id, mute_channel(FrontRight, false)).unwrap();
    assert_eq!(raw(&observe(&adapter, &id).unwrap()), [EXTERNAL_RAW, 0]);
    // A changed channel map makes a saved channel stale.
    apply(
        &adapter,
        &id,
        PulseEndpointCommand::SetVolume(percent(100.0)),
    )
    .unwrap();
    apply(&adapter, &id, mute_channel(FrontLeft, true)).unwrap();
    runner.server().sinks[0]
        .channels
        .push(("front-center".into(), NORMAL));
    assert_eq!(
        observe(&adapter, &id).err(),
        Some(PulseError::EndpointChanged)
    );
    runner.server().sinks[0].channels.pop();
    assert!(observe(&adapter, &id).unwrap().software_mutes.is_empty());
}

#[test]
fn failed_or_mismatched_writes_keep_original_errors_and_clear_restoration_state() {
    let (runner, adapter) = fake(FakeServer::standard());
    let id = sink_id(&adapter);
    apply(&adapter, &id, mute_channel(FrontLeft, true)).unwrap();
    runner.server().refuse.push("set-sink-volume".into());
    match apply(
        &adapter,
        &id,
        PulseEndpointCommand::SetVolume(percent(50.0)),
    ) {
        Err(PulseError::CommandFailed {
            arguments,
            status,
            stderr,
        }) => {
            let expected = [SINK_NAME.to_owned(), "0".to_owned(), HALF.to_string()];
            assert_eq!(arguments[arguments.len() - 3..], expected);
            assert_eq!(status, 1);
            assert_eq!(stderr, "Failure: Access denied");
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
    runner.server().refuse.clear();
    assert!(!adapter.session_is_current(id.server_session()));
    assert_eq!(
        apply(&adapter, &id, PulseEndpointCommand::SetMuted(true)),
        Err(PulseError::ServerSessionInvalidated)
    );
    let id = sink_id(&adapter);
    assert!(observe(&adapter, &id).unwrap().software_mutes.is_empty());
    // Acknowledged but ignored writes are reported, never retried.
    runner.server().ignore_writes = true;
    let writes = write_count(&runner);
    assert_eq!(
        apply(
            &adapter,
            &id,
            PulseEndpointCommand::SetVolume(percent(50.0))
        ),
        Err(PulseError::ReadbackMismatch)
    );
    assert_eq!(write_count(&runner), writes + 1);
    runner.server().ignore_writes = false;
    // A restart between write and readback keeps the applied effect without rollback.
    runner
        .server()
        .hook("set-sink-volume", |server| server.cookie = RESTARTED_COOKIE);
    assert!(matches!(
        apply(
            &adapter,
            &id,
            PulseEndpointCommand::SetVolume(percent(25.0))
        ),
        Err(PulseError::ServerChanged { .. })
    ));
    assert_eq!(
        runner.server().sinks[0]
            .channels
            .iter()
            .map(|item| item.1)
            .collect::<Vec<_>>(),
        [QUARTER, QUARTER]
    );
    assert_eq!(write_count(&runner), writes + 2);
}

#[test]
fn pactl_volume_vectors_are_bounded_before_any_write() {
    let mut server = FakeServer::empty();
    let map: Vec<String> = (0..MAX_PULSE_CHANNELS)
        .map(|index| format!("aux{index}"))
        .collect();
    let map: Vec<&str> = map.iter().map(String::as_str).collect();
    server.sinks = vec![endpoint(SINK_INDEX, SINK_NAME, &map, NORMAL)];
    server.default_sink = SINK_NAME.into();
    let (runner, adapter) = fake(server);
    let id = sink_id(&adapter);
    assert_eq!(id.channel_names().len(), MAX_PACTL_VOLUME_CHANNELS + 1);
    assert_eq!(
        apply(
            &adapter,
            &id,
            PulseEndpointCommand::SetVolume(percent(50.0))
        ),
        Err(PulseError::EndpointLimit("pactl volume channel count"))
    );
    assert_eq!(write_count(&runner), 0);
    assert!(adapter.session_is_current(id.server_session()));
    // Commands without a volume vector still work on the same endpoint.
    apply(&adapter, &id, PulseEndpointCommand::SetMuted(true)).unwrap();
    assert_eq!(write_count(&runner), 1);
}

#[test]
fn borrowed_tokens_and_commands_survive_cancellation_and_admission_rejection() {
    let (runner, adapter) = crate::hex_h02_support::GatedPactl::new(FakeServer::standard());
    let id = sink_id(&adapter);
    let command = PulseEndpointCommand::SetVolume(percent(50.0));
    let before = runner.entered();
    runner.valve.close();
    let mut running = adapter.refresh_server_async().unwrap();
    runner.await_entered(before + 1);
    let queued = adapter.apply_endpoint_async(&id, &command).unwrap();
    assert!(queued.cancel());
    drop(queued);
    let observing = adapter.observe_endpoint_async(&id).unwrap();
    drop(observing);
    runner.valve.open();
    crate::hex_h02_support::wait(&mut running).unwrap();
    assert!(
        runner.inner.server().writes().is_empty(),
        "cancelled work ran"
    );
    // The same borrowed token and command are reused after cancellation.
    done(adapter.apply_endpoint_async(&id, &command)).unwrap();
    assert_eq!(
        runner.inner.server().writes().len(),
        1,
        "exactly the resubmitted command wrote"
    );
    assert_eq!(raw(&observe(&adapter, &id).unwrap()), [HALF, HALF]);
    // A sealed queue rejects admission synchronously; the caller still owns both inputs.
    adapter.request_shutdown();
    assert_eq!(
        adapter.apply_endpoint_async(&id, &command).err(),
        Some(PulseError::WorkerClosed)
    );
    assert_eq!(id.name(), SINK_NAME);
    assert_eq!(command, PulseEndpointCommand::SetVolume(percent(50.0)));
}
