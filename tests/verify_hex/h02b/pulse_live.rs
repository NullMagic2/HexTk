//! Module: hex_toolkit.tests.verify_hex.h02b.pulse_live
//! Purpose: Prove PulseAudio service interoperability through the adapter: other clients
//! mutating endpoints and profiles, endpoint reloads, daemon restarts, an unreachable service
//! and recovery, and application-stream discovery across restarts and worker shutdown.
//! Created: 2026-11-25
//! Architecture: LivePactl answers the real adapter worker from an in-memory server; tests act
//! as other pactl clients, restart the daemon by changing its instance cookie, or take it down.
//! No sound server is contacted and no pactl process is started.

use crate::hex_h02_support::GatedPactl;
use crate::hex_h02b_support::{
    CARD_INDEX, CARD_NAME, CARD_SINK_INDEX, CARD_SINK_NAME, FIRST_COOKIE, FakeServer, HALF,
    HEADPHONE_PORT, NORMAL, RESTARTED_COOKIE, SERVICE_DOWN_STDERR, SINK_INDEX, SINK_NAME,
    STEREO_PROFILE, SURROUND51_MAP, SURROUND51_PROFILE, apply, assert_no_foreign_socket, done,
    endpoint_named, live, observe, raw_volumes, wait,
};
use hex_toolkit::ChannelPosition::{FrontLeft, FrontRight};
use hex_toolkit::{
    AudioCardId, PulseAudioAdapter, PulseEndpointCommand, PulseEndpointDirection, PulseError,
    PulseServerIdentity, PulseSoftwareMute, PulseVolumePercent, PulseWorkerState,
};

const PLAYBACK: PulseEndpointDirection = PulseEndpointDirection::Playback;
const CAPTURE: PulseEndpointDirection = PulseEndpointDirection::Capture;
const QUARTER_PERCENT: f64 = 25.0;
const QUARTER: u32 = NORMAL / 4;
const RELOADED_SINK_INDEX: u32 = 60;
const PROFILE_INDEX_STEP: u32 = 100;
const LEFT_CHANNEL: &str = "front-left";
/// Commands one running discovery issues: info, the listing, then the closing info.
const DISCOVERY_COMMANDS: usize = 3;

fn quarter() -> PulseVolumePercent {
    PulseVolumePercent::new(QUARTER_PERCENT).unwrap()
}

fn card() -> AudioCardId {
    AudioCardId::new(u64::from(CARD_INDEX))
}

fn server_changed(result: Result<impl std::fmt::Debug, PulseError>) -> (PulseServerIdentity, u32) {
    match result {
        Err(PulseError::ServerChanged { expected, observed }) => {
            (expected, observed.instance_cookie)
        }
        other => panic!("expected ServerChanged, got {other:?}"),
    }
}

fn refreshed(adapter: &PulseAudioAdapter) -> hex_toolkit::PulseServerSession {
    done(adapter.refresh_server_async()).expect("server refresh")
}

#[test]
fn other_clients_change_volumes_ports_and_defaults_and_commands_use_the_fresh_state() {
    let (runner, adapter) = live(FakeServer::standard());
    let id = endpoint_named(&adapter, PLAYBACK, SINK_NAME).id;
    let revision = adapter.control_revision();
    // Another client lowers the left channel, picks the headphone port and the card sink.
    runner.external(&[
        "--",
        "set-sink-volume",
        SINK_NAME,
        &HALF.to_string(),
        &NORMAL.to_string(),
    ]);
    runner.external(&["--", "set-sink-port", SINK_NAME, HEADPHONE_PORT]);
    runner.external(&["--", "set-default-sink", CARD_SINK_NAME]);
    let fresh = observe(&adapter, &id).unwrap();
    assert_eq!(fresh.id, id, "the endpoint identity survives value changes");
    assert_eq!(raw_volumes(&fresh), [HALF, NORMAL]);
    assert_eq!(fresh.active_port.as_deref(), Some(HEADPHONE_PORT));
    assert!(adapter.session_is_current(id.server_session()));
    assert_eq!(
        adapter.control_revision(),
        revision,
        "observations are not control requests"
    );
    // A one-channel command writes the whole vector from the fresh observation.
    let command = PulseEndpointCommand::SetChannelVolume {
        channel: FrontRight,
        volume: quarter(),
    };
    assert_eq!(apply(&adapter, &id, command), Ok(()));
    assert_eq!(
        runner.writes(),
        [format!("set-sink-volume {SINK_NAME} {HALF} {QUARTER}")]
    );
    assert_eq!(adapter.control_revision(), revision + 1);
    // The default command reads back this endpoint, not the other client's earlier choice.
    assert_eq!(
        apply(&adapter, &id, PulseEndpointCommand::SetDefault),
        Ok(())
    );
    assert_eq!(runner.server().default_sink, SINK_NAME);
    // An endpoint-wide mute by another client is observed without inventing software mutes.
    runner.external(&["--", "set-sink-mute", SINK_NAME, "1"]);
    let muted = observe(&adapter, &id).unwrap();
    assert!(muted.muted && muted.software_mutes.is_empty());
    assert_eq!(raw_volumes(&muted), [HALF, QUARTER]);
    assert_eq!(adapter.control_revision(), revision + 2);
    assert_no_foreign_socket();
}

#[test]
fn reloaded_remapped_or_removed_endpoints_refuse_commands_before_any_write() {
    let (runner, adapter) = live(FakeServer::standard());
    let id = endpoint_named(&adapter, PLAYBACK, SINK_NAME).id;
    let mute = PulseEndpointCommand::SetMuted(true);
    // Another client unloads and reloads the sink: same name, new server index.
    runner.server().sinks[0].index = RELOADED_SINK_INDEX;
    assert_eq!(
        apply(&adapter, &id, mute.clone()),
        Err(PulseError::EndpointChanged)
    );
    assert_eq!(
        observe(&adapter, &id).err(),
        Some(PulseError::EndpointChanged)
    );
    // Same index and name, but the server now exposes a 5.1 map behind it.
    {
        let mut server = runner.server();
        server.sinks[0].index = SINK_INDEX;
        server.sinks[0].channels = SURROUND51_MAP
            .iter()
            .map(|name| ((*name).to_owned(), NORMAL))
            .collect();
    }
    let volume = PulseEndpointCommand::SetVolume(quarter());
    assert_eq!(
        apply(&adapter, &id, volume),
        Err(PulseError::EndpointChanged)
    );
    // Removed outright.
    let removed = runner.server().sinks.remove(0);
    assert_eq!(
        apply(&adapter, &id, mute.clone()),
        Err(PulseError::EndpointChanged)
    );
    assert!(runner.writes().is_empty(), "a changed endpoint was written");
    assert!(
        adapter.session_is_current(id.server_session()),
        "endpoint changes are not server restarts"
    );
    // Rediscovery of the reloaded endpoint yields a working token for the new index.
    let mut reloaded = removed;
    reloaded.index = RELOADED_SINK_INDEX;
    runner.server().sinks.insert(0, reloaded);
    let renewed = endpoint_named(&adapter, PLAYBACK, SINK_NAME).id;
    assert_eq!(renewed.index(), RELOADED_SINK_INDEX);
    assert_eq!(renewed.channel_names().len(), SURROUND51_MAP.len());
    assert_ne!(renewed, id);
    assert_eq!(apply(&adapter, &renewed, mute), Ok(()));
    assert_eq!(runner.writes(), [format!("set-sink-mute {SINK_NAME} 1")]);
}

#[test]
fn a_restarted_daemon_invalidates_every_old_token_until_explicit_rediscovery() {
    let (runner, adapter) = live(FakeServer::standard());
    let snapshot = done(adapter.discover_async()).unwrap();
    let id = endpoint_named(&adapter, PLAYBACK, SINK_NAME).id;
    let card_sink = endpoint_named(&adapter, PLAYBACK, CARD_SINK_NAME).id;
    let stream = done(adapter.discover_application_streams_async(PLAYBACK)).unwrap()[0]
        .id
        .clone();
    let mute_left = |muted| PulseEndpointCommand::SetChannelMuted {
        channel: FrontLeft,
        muted,
    };
    assert_eq!(apply(&adapter, &id, mute_left(true)), Ok(()));
    let journal = observe(&adapter, &id).unwrap().software_mutes;
    let saved = PulseSoftwareMute {
        channel_name: LEFT_CHANNEL.into(),
        restore_raw_volume: NORMAL,
    };
    assert_eq!(journal, [saved]);
    // The daemon restarts; the pure local check cannot see an unobserved restart.
    runner.server().cookie = RESTARTED_COOKIE;
    assert!(adapter.session_is_current(id.server_session()));
    let (expected, observed) = server_changed(apply(&adapter, &id, mute_left(false)));
    assert_eq!(&expected, id.server_session().identity());
    assert_eq!(observed, RESTARTED_COOKIE);
    assert!(!adapter.session_is_current(id.server_session()));
    // Old snapshots, stream ids and endpoint tokens are refused before any command runs.
    let commands = runner.commands();
    let profile =
        adapter.set_card_profile_from_snapshot_async(&snapshot, card(), SURROUND51_PROFILE);
    assert_eq!(done(profile), Err(PulseError::ServerSessionInvalidated));
    let moving = adapter.move_application_stream_async(&stream, &card_sink);
    assert_eq!(done(moving), Err(PulseError::ServerSessionInvalidated));
    assert_eq!(
        observe(&adapter, &id).err(),
        Some(PulseError::ServerSessionInvalidated)
    );
    assert_eq!(runner.commands(), commands, "a stale token ran a command");
    // Explicit refresh follows the new instance; the old journal is not revived, so the
    // silenced channel stays at zero and unmuting it is a no-op without a write.
    let session = refreshed(&adapter);
    assert_eq!(session.identity().instance_cookie, RESTARTED_COOKIE);
    assert!(adapter.session_is_current(&session));
    let renewed = endpoint_named(&adapter, PLAYBACK, SINK_NAME);
    assert!(renewed.software_mutes.is_empty());
    assert_eq!(raw_volumes(&renewed), [0, NORMAL]);
    assert_eq!(apply(&adapter, &renewed.id, mute_left(false)), Ok(()));
    assert_eq!(
        runner.writes().len(),
        1,
        "only the original mute was written"
    );
    // The first instance cookie comes back: identities match, epochs do not.
    runner.server().cookie = FIRST_COOKIE;
    let again = refreshed(&adapter);
    assert_eq!(again.identity(), id.server_session().identity());
    assert_ne!(&again, id.server_session());
    assert_eq!(
        observe(&adapter, &id).err(),
        Some(PulseError::ServerSessionInvalidated)
    );
    assert_eq!(
        observe(&adapter, &renewed.id).err(),
        Some(PulseError::ServerSessionInvalidated)
    );
}

#[test]
fn a_restart_during_a_command_stops_before_the_write_or_reports_after_it() {
    let (runner, adapter) = live(FakeServer::standard());
    let id = endpoint_named(&adapter, PLAYBACK, SINK_NAME).id;
    // Restart between the preflight listing and the write: nothing is written.
    runner
        .server()
        .hook("list", |server| server.cookie = RESTARTED_COOKIE);
    let volume = PulseEndpointCommand::SetVolume(quarter());
    let (_, observed) = server_changed(apply(&adapter, &id, volume.clone()));
    assert_eq!(observed, RESTARTED_COOKIE);
    assert!(runner.writes().is_empty());
    // Restart right after the write: the write happened and the error reports the restart.
    let renewed = endpoint_named(&adapter, PLAYBACK, SINK_NAME).id;
    runner
        .server()
        .hook("set-sink-volume", |server| server.cookie = FIRST_COOKIE);
    let (expected, observed) = server_changed(apply(&adapter, &renewed, volume));
    assert_eq!(
        (expected.instance_cookie, observed),
        (RESTARTED_COOKIE, FIRST_COOKIE)
    );
    assert_eq!(
        runner.writes(),
        [format!("set-sink-volume {SINK_NAME} {QUARTER} {QUARTER}")]
    );
    assert_eq!(runner.server().sinks[0].channels[0].1, QUARTER);
    assert!(!adapter.session_is_current(renewed.server_session()));
}

#[test]
fn an_unreachable_service_reports_unavailable_and_recovers_on_explicit_refresh() {
    let (runner, adapter) = live(FakeServer::standard());
    let id = endpoint_named(&adapter, PLAYBACK, SINK_NAME).id;
    runner.set_down(true);
    match done(adapter.refresh_server_async()) {
        Err(PulseError::ServiceUnavailable(stderr)) => assert_eq!(stderr, SERVICE_DOWN_STDERR),
        other => panic!("expected ServiceUnavailable, got {other:?}"),
    }
    assert!(!adapter.session_is_current(id.server_session()));
    let refused = runner.refused_while_down();
    // A token of the lost session is refused locally, without trying the service again.
    let mute = PulseEndpointCommand::SetMuted(true);
    assert_eq!(
        apply(&adapter, &id, mute.clone()),
        Err(PulseError::ServerSessionInvalidated)
    );
    assert_eq!(runner.refused_while_down(), refused);
    assert!(matches!(
        done(adapter.discover_endpoints_async(CAPTURE)),
        Err(PulseError::ServiceUnavailable(_))
    ));
    assert_eq!(adapter.status().state, PulseWorkerState::Running);
    // The same instance answers again: a new epoch, and the old token stays refused.
    runner.set_down(false);
    let session = refreshed(&adapter);
    assert_eq!(session.identity(), id.server_session().identity());
    assert_ne!(&session, id.server_session());
    assert_eq!(
        apply(&adapter, &id, mute.clone()),
        Err(PulseError::ServerSessionInvalidated)
    );
    let renewed = endpoint_named(&adapter, PLAYBACK, SINK_NAME).id;
    assert_eq!(renewed.server_session(), &session);
    assert_eq!(apply(&adapter, &renewed, mute.clone()), Ok(()));
    assert_eq!(runner.writes(), [format!("set-sink-mute {SINK_NAME} 1")]);
    // Shutdown ends local admission and currency; nothing reaches the service afterwards.
    adapter.request_shutdown();
    assert!(!adapter.session_is_current(&session));
    assert!(matches!(
        adapter.status().state,
        PulseWorkerState::Closing | PulseWorkerState::Closed
    ));
    assert_eq!(
        adapter.refresh_server_async().err(),
        Some(PulseError::WorkerClosed)
    );
    assert_eq!(
        adapter.apply_endpoint_async(&renewed, &mute).err(),
        Some(PulseError::WorkerClosed)
    );
    assert_eq!(runner.writes().len(), 1);
}

#[test]
fn another_clients_profile_switch_replaces_card_sinks_while_the_snapshot_still_selects() {
    let (runner, adapter) = live(FakeServer::standard());
    let snapshot = done(adapter.discover_async()).unwrap();
    let card_sink = endpoint_named(&adapter, PLAYBACK, CARD_SINK_NAME).id;
    // Another client switches the card to 5.1; the server recreates the card sink.
    runner.external(&["--", "set-card-profile", CARD_NAME, SURROUND51_PROFILE]);
    let volume = PulseEndpointCommand::SetVolume(quarter());
    assert_eq!(
        apply(&adapter, &card_sink, volume),
        Err(PulseError::EndpointChanged)
    );
    let surround = done(adapter.discover_async()).unwrap();
    assert_eq!(
        surround.cards[0].active_profile.as_deref(),
        Some(SURROUND51_PROFILE)
    );
    let replaced = surround
        .sinks
        .iter()
        .find(|sink| sink.card == Some(card()))
        .unwrap();
    assert_eq!(replaced.index, CARD_SINK_INDEX + PROFILE_INDEX_STEP);
    assert_eq!(replaced.channels.len(), SURROUND51_MAP.len());
    // The session did not change, so the older snapshot still drives an explicit profile.
    assert!(adapter.session_is_current(&snapshot.server_session));
    let stereo = adapter.set_card_profile_from_snapshot_async(&snapshot, card(), STEREO_PROFILE);
    assert_eq!(done(stereo), Ok(()));
    assert_eq!(
        runner.writes(),
        [format!("set-card-profile {CARD_NAME} {STEREO_PROFILE}")]
    );
    let restored = endpoint_named(&adapter, PLAYBACK, CARD_SINK_NAME);
    assert_eq!(
        restored.id.index(),
        CARD_SINK_INDEX + 2 * PROFILE_INDEX_STEP
    );
    assert_eq!(raw_volumes(&restored), [NORMAL, NORMAL]);
    assert_ne!(restored.id, card_sink);
}

#[test]
fn application_discovery_fails_on_a_restart_inside_its_brackets_and_follows_shutdown() {
    let (runner, adapter) = live(FakeServer::standard());
    let first = done(adapter.discover_application_streams_async(PLAYBACK)).unwrap();
    let old = first[0].id.clone();
    let target = endpoint_named(&adapter, PLAYBACK, CARD_SINK_NAME).id;
    // The daemon restarts while the listing is produced: no stale streams are returned.
    runner
        .server()
        .hook("list", |server| server.cookie = RESTARTED_COOKIE);
    let (expected, observed) =
        server_changed(done(adapter.discover_application_streams_async(PLAYBACK)));
    assert_eq!(
        (expected.instance_cookie, observed),
        (FIRST_COOKIE, RESTARTED_COOKIE)
    );
    let moving = adapter.move_application_stream_async(&old, &target);
    assert_eq!(done(moving), Err(PulseError::ServerSessionInvalidated));
    let renewed = done(adapter.discover_application_streams_async(PLAYBACK)).unwrap();
    assert_eq!(renewed.len(), first.len());
    assert_eq!(renewed[0].id.index(), old.index());
    assert_ne!(
        renewed[0].id, old,
        "a new instance gives new stream identities"
    );
    assert_eq!(
        renewed[0].id.server_session().identity().instance_cookie,
        RESTARTED_COOKIE
    );
    assert!(runner.writes().is_empty());
    // Worker lifecycle: a running discovery finishes, queued ones never reach the runner.
    let (gated, adapter) = GatedPactl::new(FakeServer::standard());
    gated.valve.close();
    let mut running = adapter.discover_application_streams_async(CAPTURE).unwrap();
    gated.await_entered(1);
    let mut queued = adapter
        .discover_application_streams_async(PLAYBACK)
        .unwrap();
    let mut cancelled = adapter
        .discover_application_streams_async(PLAYBACK)
        .unwrap();
    drop(
        adapter
            .discover_application_streams_async(PLAYBACK)
            .unwrap(),
    );
    assert!(cancelled.cancel());
    assert_eq!(adapter.status().queued, 1);
    adapter.request_shutdown();
    gated.valve.open();
    let captured = wait(&mut running).unwrap();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].id.direction(), CAPTURE);
    assert_eq!(wait(&mut queued).err(), Some(PulseError::WorkerClosed));
    assert_eq!(wait(&mut cancelled).err(), Some(PulseError::Cancelled));
    assert_eq!(gated.entered(), DISCOVERY_COMMANDS);
    assert_eq!(
        adapter.discover_application_streams_async(PLAYBACK).err(),
        Some(PulseError::WorkerClosed)
    );
    assert_no_foreign_socket();
}
