//! Module: hex_toolkit.tests.verify_hex.h02.pulse_cards
//! Purpose: Prove PulseAudio card profile and mode requests, the combined profile/default
//! selection, and application-stream discovery, identity, moves and failure receipts.
//! Created: 2026-11-18
//! Architecture: FakePactl recreates a card's sinks on a profile switch, as PulseAudio does,
//! so readback and endpoint association run through the real adapter worker paths.

use crate::hex_h02_support::{
    CAPTURE_STREAM_INDEX, CARD_INDEX, CARD_NAME, CARD_SINK_INDEX, CARD_SINK_NAME, CLIENT_INDEX,
    FakePactl, FakeServer, MONITOR_INDEX, MONITOR_NAME, NORMAL, PLAYBACK_STREAM_INDEX,
    RESTARTED_COOKIE, SINK_INDEX, SINK_NAME, SINK_PROFILE_INDEX_STEP, SOURCE_INDEX, STEREO_PROFILE,
    STREAM_APPLICATION, SURROUND51_MAP, SURROUND51_PROFILE, SURROUND71_PROFILE, done, fake,
};
use hex_toolkit::ChannelPosition::FrontLeft;
use hex_toolkit::{
    AudioCardId, PulseApplicationStream, PulseAudioAdapter, PulseAvailability, PulseEndpoint,
    PulseEndpointCommand, PulseEndpointDirection, PulseError, PulseSnapshot, SoundMode,
};
use serde_json::json;

const SURROUND51_SINK_NAME: &str = "alsa_output.hex.analog-surround-51";
const STEREO_SINK_NAME: &str = "alsa_output.hex.analog-stereo";
const UNKNOWN_CARD: u64 = 99;

fn card() -> AudioCardId {
    AudioCardId::new(u64::from(CARD_INDEX))
}

fn snapshot(adapter: &PulseAudioAdapter) -> PulseSnapshot {
    done(adapter.discover_async()).unwrap()
}

fn writes(runner: &FakePactl) -> Vec<String> {
    runner
        .server()
        .writes()
        .iter()
        .map(|arguments| {
            let separator = arguments.iter().position(|item| item == "--").unwrap();
            arguments[separator + 1..].join(" ")
        })
        .collect()
}

fn endpoints(adapter: &PulseAudioAdapter, direction: PulseEndpointDirection) -> Vec<PulseEndpoint> {
    done(adapter.discover_endpoints_async(direction)).unwrap()
}

fn endpoint(adapter: &PulseAudioAdapter, name: &str) -> PulseEndpoint {
    let playback = endpoints(adapter, PulseEndpointDirection::Playback);
    let capture = endpoints(adapter, PulseEndpointDirection::Capture);
    playback
        .into_iter()
        .chain(capture)
        .find(|item| item.id.name() == name)
        .unwrap()
}

fn streams(
    adapter: &PulseAudioAdapter,
    direction: PulseEndpointDirection,
) -> Vec<PulseApplicationStream> {
    done(adapter.discover_application_streams_async(direction)).unwrap()
}

#[test]
fn card_discovery_keeps_advertised_profiles_availability_hints_and_active_profile() {
    let (runner, adapter) = fake(FakeServer::standard());
    let snapshot = snapshot(&adapter);
    assert_eq!(snapshot.cards.len(), 1);
    let discovered = &snapshot.cards[0];
    assert_eq!(
        (discovered.id, discovered.name.as_str()),
        (card(), CARD_NAME)
    );
    assert_eq!(discovered.active_profile.as_deref(), Some(STEREO_PROFILE));
    let profile = |name: &str| {
        discovered
            .profiles
            .iter()
            .find(|item| item.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(profile(STEREO_PROFILE).mode, Some(SoundMode::Stereo));
    assert_eq!(
        profile(STEREO_PROFILE).availability,
        PulseAvailability::Available
    );
    assert_eq!(
        profile(SURROUND51_PROFILE).availability,
        PulseAvailability::Available
    );
    // The 7.1 name is a mode hint even though the server reports it unavailable.
    assert_eq!(
        profile(SURROUND71_PROFILE).mode,
        Some(SoundMode::Surround71)
    );
    assert_eq!(
        profile(SURROUND71_PROFILE).availability,
        PulseAvailability::Unavailable
    );
    let card_sinks: Vec<_> = snapshot
        .sinks
        .iter()
        .filter(|sink| sink.card == Some(card()))
        .map(|sink| sink.index)
        .collect();
    assert_eq!(card_sinks, [CARD_SINK_INDEX]);
    assert_eq!(snapshot.sinks[0].card, None);
    assert!(adapter.session_is_current(&snapshot.server_session));
    assert!(writes(&runner).is_empty());
}

#[test]
fn profile_requests_reobserve_advertised_availability_and_read_back_the_active_profile() {
    let (runner, adapter) = fake(FakeServer::standard());
    let snapshot = snapshot(&adapter);
    done(adapter.set_card_profile_from_snapshot_async(&snapshot, card(), SURROUND51_PROFILE))
        .unwrap();
    assert_eq!(
        writes(&runner),
        [format!("set-card-profile {CARD_NAME} {SURROUND51_PROFILE}")]
    );
    assert_eq!(
        runner.server().cards[0].active.as_deref(),
        Some(SURROUND51_PROFILE)
    );
    // Refusals before admission or before the write leave the server untouched.
    assert_eq!(
        adapter
            .set_card_profile_from_snapshot_async(&snapshot, card(), "output:missing")
            .err(),
        Some(PulseError::UnsupportedMode)
    );
    assert_eq!(
        adapter
            .set_card_profile_from_snapshot_async(
                &snapshot,
                AudioCardId::new(UNKNOWN_CARD),
                STEREO_PROFILE
            )
            .err(),
        Some(PulseError::UnknownCard)
    );
    assert!(matches!(
        adapter.set_card_profile_from_snapshot_async(&snapshot, card(), "bad\0profile"),
        Err(PulseError::InvalidJson(_))
    ));
    assert_eq!(
        adapter
            .set_card_mode_from_snapshot_async(&snapshot, card(), SoundMode::Surround71)
            .err(),
        Some(PulseError::UnsupportedMode)
    );
    assert_eq!(
        done(adapter.set_card_profile_from_snapshot_async(&snapshot, card(), SURROUND71_PROFILE)),
        Err(PulseError::UnsupportedMode)
    );
    runner.server().cards[0].profiles[0].1 = json!(false);
    assert_eq!(
        done(adapter.set_card_mode_from_snapshot_async(&snapshot, card(), SoundMode::Stereo)),
        Err(PulseError::UnsupportedMode),
        "a profile that became unavailable is refused on fresh observation"
    );
    assert_eq!(writes(&runner).len(), 1);
    runner.server().cards[0].profiles[0].1 = json!("yes");
    done(adapter.set_card_mode_from_snapshot_async(&snapshot, card(), SoundMode::Stereo)).unwrap();
    assert_eq!(
        writes(&runner)[1],
        format!("set-card-profile {CARD_NAME} {STEREO_PROFILE}")
    );
    // An acknowledged profile write that does not read back is a mismatch.
    runner.server().ignore_writes = true;
    assert_eq!(
        done(adapter.set_card_profile_from_snapshot_async(&snapshot, card(), SURROUND51_PROFILE)),
        Err(PulseError::ReadbackMismatch)
    );
    assert_eq!(writes(&runner).len(), 3);
}

#[test]
fn profile_attempts_clear_every_software_mute_journal_without_restoring_channels() {
    let (runner, adapter) = fake(FakeServer::standard());
    let snapshot = snapshot(&adapter);
    let sink = endpoint(&adapter, SINK_NAME).id;
    let mute = PulseEndpointCommand::SetChannelMuted {
        channel: FrontLeft,
        muted: true,
    };
    done(adapter.apply_endpoint_async(&sink, &mute)).unwrap();
    assert_eq!(endpoint(&adapter, SINK_NAME).software_mutes.len(), 1);
    done(adapter.set_card_profile_from_snapshot_async(&snapshot, card(), SURROUND51_PROFILE))
        .unwrap();
    let observed = endpoint(&adapter, SINK_NAME);
    assert!(observed.software_mutes.is_empty());
    assert_eq!(
        observed.channels[0].raw_volume, 0,
        "the channel stays silent"
    );
    let unmute = PulseEndpointCommand::SetChannelMuted {
        channel: FrontLeft,
        muted: false,
    };
    let before = writes(&runner).len();
    done(adapter.apply_endpoint_async(&sink, &unmute)).unwrap();
    assert_eq!(
        writes(&runner).len(),
        before,
        "a stale journal was restored"
    );
}

#[test]
fn combined_selection_switches_the_profile_then_defaults_the_matching_card_sink() {
    let (runner, adapter) = fake(FakeServer::standard());
    let snapshot = snapshot(&adapter);
    let selection =
        done(adapter.select_card_from_snapshot_async(&snapshot, card(), SoundMode::Surround51))
            .unwrap();
    assert_eq!(selection.card, card());
    assert_eq!(selection.profile, SURROUND51_PROFILE);
    assert_eq!(selection.sink, CARD_SINK_INDEX + SINK_PROFILE_INDEX_STEP);
    assert_eq!(selection.endpoint.name(), SURROUND51_SINK_NAME);
    assert_eq!(selection.endpoint.channel_names(), SURROUND51_MAP);
    assert_eq!(selection.server_session, snapshot.server_session);
    assert_eq!(
        writes(&runner),
        [
            format!("set-card-profile {CARD_NAME} {SURROUND51_PROFILE}"),
            format!("set-default-sink {SURROUND51_SINK_NAME}")
        ]
    );
    assert_eq!(runner.server().default_sink, SURROUND51_SINK_NAME);
    // The same snapshot can select stereo again; the card sink is recreated once more.
    let stereo =
        done(adapter.select_card_from_snapshot_async(&snapshot, card(), SoundMode::Stereo))
            .unwrap();
    assert_eq!(stereo.profile, STEREO_PROFILE);
    assert_eq!(stereo.endpoint.name(), STEREO_SINK_NAME);
    assert_eq!(runner.server().default_sink, STEREO_SINK_NAME);
    assert!(adapter.control_revision() >= 2);
}

#[test]
fn combined_selection_refuses_before_mutation_and_keeps_partial_effects_after_it() {
    let mut server = FakeServer::standard();
    server.sinks[1].card = None;
    let (runner, adapter) = fake(server);
    let snapshot = snapshot(&adapter);
    assert_eq!(
        done(adapter.select_card_from_snapshot_async(&snapshot, card(), SoundMode::Surround51)),
        Err(PulseError::UnknownSink),
        "a missing sink/card association refuses before mutation"
    );
    assert_eq!(
        done(adapter.select_card_from_snapshot_async(&snapshot, card(), SoundMode::Surround71)),
        Err(PulseError::UnsupportedMode)
    );
    assert!(writes(&runner).is_empty());
    let (_, other) = fake(FakeServer::standard());
    assert_eq!(
        other
            .select_card_from_snapshot_async(&snapshot, card(), SoundMode::Stereo)
            .err(),
        Some(PulseError::ServerSessionInvalidated)
    );
    assert_eq!(
        adapter
            .select_card_from_snapshot_async(
                &snapshot,
                AudioCardId::new(UNKNOWN_CARD),
                SoundMode::Stereo
            )
            .err(),
        Some(PulseError::UnknownCard)
    );
    // After the profile write, a sink without the requested map stops before the default.
    runner.server().sinks[1].card = Some(CARD_INDEX);
    runner.server().hook("set-card-profile", |server| {
        server.sinks[1].channels.truncate(2);
    });
    assert_eq!(
        done(adapter.select_card_from_snapshot_async(&snapshot, card(), SoundMode::Surround51)),
        Err(PulseError::UnknownSink)
    );
    assert_eq!(
        writes(&runner),
        [format!("set-card-profile {CARD_NAME} {SURROUND51_PROFILE}")]
    );
    assert_eq!(
        runner.server().cards[0].active.as_deref(),
        Some(SURROUND51_PROFILE),
        "the applied profile is retained without rollback"
    );
    assert_eq!(runner.server().default_sink, SINK_NAME);
    // A restarted server is detected before any further write.
    runner.server().cookie = RESTARTED_COOKIE;
    assert!(matches!(
        done(adapter.select_card_from_snapshot_async(&snapshot, card(), SoundMode::Stereo)),
        Err(PulseError::ServerChanged { .. })
    ));
    assert_eq!(writes(&runner).len(), 1);
}

#[test]
fn application_stream_discovery_retains_route_client_map_properties_and_state() {
    let mut server = FakeServer::standard();
    server.sink_inputs[0].corked = true;
    server.sink_inputs[0].client = None;
    let (runner, adapter) = fake(server);
    let playback = streams(&adapter, PulseEndpointDirection::Playback);
    assert_eq!(playback.len(), 1);
    let stream = &playback[0];
    assert_eq!(stream.id.index(), PLAYBACK_STREAM_INDEX);
    assert_eq!(stream.id.direction(), PulseEndpointDirection::Playback);
    assert_eq!(stream.id.client(), None);
    assert_eq!(
        stream
            .id
            .properties()
            .get("application.name")
            .map(String::as_str),
        Some(STREAM_APPLICATION)
    );
    assert_eq!(stream.endpoint_index, SINK_INDEX);
    assert_eq!(stream.channels.len(), 2);
    assert_eq!(stream.channels[0].raw_volume, NORMAL);
    assert!(stream.corked && !stream.muted);
    let capture = streams(&adapter, PulseEndpointDirection::Capture);
    assert_eq!(capture[0].id.index(), CAPTURE_STREAM_INDEX);
    assert_eq!(capture[0].id.client(), Some(CLIENT_INDEX));
    assert_eq!(capture[0].endpoint_index, SOURCE_INDEX);
    assert!(writes(&runner).is_empty());
    // Duplicate indices and non-text properties are malformed listings.
    let duplicate = runner.server().sink_inputs[0].clone();
    runner.server().sink_inputs.push(duplicate);
    assert!(matches!(
        done(adapter.discover_application_streams_async(PulseEndpointDirection::Playback)),
        Err(PulseError::InvalidJson(_))
    ));
    runner.server().sink_inputs.pop();
    runner.server().sink_inputs[0]
        .properties
        .push(("media.name".into(), "bad\0text".into()));
    assert!(matches!(
        done(adapter.discover_application_streams_async(PulseEndpointDirection::Playback)),
        Err(PulseError::InvalidJson(_))
    ));
}

#[test]
fn stream_moves_check_direction_session_and_destination_then_read_back_the_route() {
    let (runner, adapter) = fake(FakeServer::standard());
    let stream = streams(&adapter, PulseEndpointDirection::Playback)[0]
        .id
        .clone();
    let target = endpoint(&adapter, CARD_SINK_NAME).id;
    done(adapter.move_application_stream_async(&stream, &target)).unwrap();
    assert_eq!(
        writes(&runner),
        [format!(
            "move-sink-input {PLAYBACK_STREAM_INDEX} {CARD_SINK_NAME}"
        )]
    );
    assert_eq!(runner.server().sink_inputs[0].endpoint, CARD_SINK_INDEX);
    let capture = streams(&adapter, PulseEndpointDirection::Capture)[0]
        .id
        .clone();
    let monitor = endpoint(&adapter, MONITOR_NAME).id;
    done(adapter.move_application_stream_async(&capture, &monitor)).unwrap();
    assert_eq!(runner.server().source_outputs[0].endpoint, MONITOR_INDEX);
    assert_eq!(adapter.control_revision(), 2);
    // Pure admission checks reject without queuing work.
    assert_eq!(
        adapter
            .move_application_stream_async(&stream, &monitor)
            .err(),
        Some(PulseError::StreamDirectionMismatch)
    );
    let (_, other) = fake(FakeServer::standard());
    assert_eq!(
        other.move_application_stream_async(&stream, &target).err(),
        Some(PulseError::StreamChanged)
    );
    runner.server().cookie = RESTARTED_COOKIE;
    let renewed = endpoint(&adapter, SINK_NAME).id;
    assert_eq!(
        adapter
            .move_application_stream_async(&stream, &renewed)
            .err(),
        Some(PulseError::ServerSessionInvalidated)
    );
    assert_eq!(adapter.control_revision(), 2);
    assert_eq!(writes(&runner).len(), 2);
}

#[test]
fn stream_identity_changes_are_refused_before_the_move_is_written() {
    let (runner, adapter) = fake(FakeServer::standard());
    let stream = streams(&adapter, PulseEndpointDirection::Playback)[0]
        .id
        .clone();
    let target = endpoint(&adapter, CARD_SINK_NAME).id;
    let edits: Vec<Box<dyn Fn(&mut FakeServer)>> = vec![
        Box::new(|server| server.sink_inputs[0].properties[0].1 = "other player".into()),
        Box::new(|server| server.sink_inputs[0].client = Some(CLIENT_INDEX + 1)),
        Box::new(|server| server.sink_inputs[0].channels.reverse()),
        Box::new(|server| server.sink_inputs.clear()),
    ];
    for edit in edits {
        let saved = runner.server().sink_inputs.clone();
        edit(&mut runner.server());
        assert_eq!(
            done(adapter.move_application_stream_async(&stream, &target)),
            Err(PulseError::StreamChanged)
        );
        runner.server().sink_inputs = saved;
    }
    runner.server().sinks[1].name = "renamed".into();
    assert_eq!(
        done(adapter.move_application_stream_async(&stream, &target)),
        Err(PulseError::EndpointChanged)
    );
    assert!(writes(&runner).is_empty());
}

#[test]
fn stream_move_failures_keep_original_errors_without_retry_or_rollback() {
    let (runner, adapter) = fake(FakeServer::standard());
    let stream = streams(&adapter, PulseEndpointDirection::Playback)[0]
        .id
        .clone();
    let target = endpoint(&adapter, CARD_SINK_NAME).id;
    runner.server().ignore_writes = true;
    assert_eq!(
        done(adapter.move_application_stream_async(&stream, &target)),
        Err(PulseError::ReadbackMismatch)
    );
    runner.server().ignore_writes = false;
    // The stream vanished right after an applied move: the effect stays uncertain.
    runner
        .server()
        .hook("move-sink-input", |server| server.sink_inputs.clear());
    assert_eq!(
        done(adapter.move_application_stream_async(&stream, &target)),
        Err(PulseError::StreamChanged)
    );
    assert_eq!(writes(&runner).len(), 2);
    runner.server().sink_inputs = FakeServer::standard().sink_inputs;
    runner.server().refuse.push("move-sink-input".into());
    assert!(matches!(
        done(adapter.move_application_stream_async(&stream, &target)),
        Err(PulseError::CommandFailed { status: 1, .. })
    ));
    assert_eq!(writes(&runner).len(), 3, "a failed move was retried");
    assert!(!adapter.session_is_current(stream.server_session()));
    assert_eq!(
        done(adapter.move_application_stream_async(&stream, &target)),
        Err(PulseError::ServerSessionInvalidated)
    );
    assert_eq!(writes(&runner).len(), 3);
}
