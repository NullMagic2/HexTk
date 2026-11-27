//! Module: hex_toolkit.tests.verify_hex.h02.pulse_events
//! Purpose: Prove PulseAudio event subscriptions: bounded line delivery with local sequences,
//! typed facilities and kinds, session invalidation hints, terminal errors, stop/drop teardown
//! and the reconnecting subscription that follows a restarted server.
//! Created: 2026-11-18
//! Architecture: The adapter always launches "pactl subscribe", so each scenario reruns itself
//! in a child test process whose PATH starts with a fake pactl script. The script replays a
//! scenario file named by its --server argument and optionally holds until killed. FakePactl
//! answers every other command, so no sound server is contacted. Files live in cargo's scratch.

use crate::hex_h02_support::{
    FakeServer, NORMAL, RESTARTED_COOKIE, SINK_INDEX, SINK_NAME, done, eventually, fake, wait,
};
use hex_toolkit::ChannelPosition::FrontLeft;
use hex_toolkit::{
    MAX_PULSE_EVENT_BUFFER_BYTES, MAX_PULSE_SUBSCRIPTION_EVENTS, PulseAudioAdapter,
    PulseEndpointCommand, PulseEndpointDirection, PulseError, PulseEvent, PulseEventFacility,
    PulseEventKind, PulseProcessStop, PulseServerSession, PulseSubscription,
    PulseSubscriptionStatus,
};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

const SCRIPT_MODE: u32 = 0o755;
const OVERFLOW_EVENTS: usize = 8;
const FAKE_PACTL: &str = "#!/bin/sh
# hex-h02 fake pactl: replays <path>.events for --server=unix:<path>, then holds while
# <path>.hold exists. Only the subscribe command is expected.
events=''
for argument in \"$@\"; do
    case \"$argument\" in
        --server=unix:*) events=\"${argument#--server=unix:}\" ;;
    esac
done
[ -n \"$events\" ] || exit 1
cat \"$events.events\"
if [ -e \"$events.hold\" ]; then exec sleep 10; fi
exit 0
";

const CHILD_MARKER: &str = "HEX_H02_FAKE_PACTL_CHILD";

fn scratch() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hex-h02-events")
}

/// Write the fake pactl script and return its directory.
fn install_fake_pactl() -> PathBuf {
    let directory = scratch().join("bin");
    std::fs::create_dir_all(&directory).unwrap();
    let script = directory.join("pactl");
    let staged = directory.join(format!("pactl.{}", std::process::id()));
    std::fs::write(&staged, FAKE_PACTL).unwrap();
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(SCRIPT_MODE)).unwrap();
    std::fs::rename(&staged, &script).unwrap();
    directory
}

/// Run body in a child test process whose PATH starts with the fake pactl directory; the
/// parent only waits for that child. Changing PATH in this process would need unsafe code.
fn with_fake_pactl(test: &str, body: impl FnOnce()) {
    if std::env::var_os(CHILD_MARKER).is_some() {
        return body();
    }
    let directory = install_fake_pactl();
    let current = std::env::var_os("PATH").unwrap_or_default();
    let paths = std::iter::once(directory).chain(std::env::split_paths(&current));
    let module = module_path!()
        .split_once("::")
        .map_or(module_path!(), |(_, rest)| rest);
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("{module}::{test}"), "--test-threads=1"])
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env(CHILD_MARKER, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "child test failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Write a scenario and return the server string that makes the fake replay it.
fn scenario(name: &str, lines: &[&str], hold: bool) -> String {
    let base = scratch().join(name);
    let mut text = lines.join("\n");
    if !lines.is_empty() {
        text.push('\n');
    }
    std::fs::write(base.with_extension("events"), text).unwrap();
    let hold_path = base.with_extension("hold");
    if hold {
        std::fs::write(&hold_path, b"").unwrap();
    } else {
        let _ = std::fs::remove_file(&hold_path);
    }
    format!("unix:{}", base.display())
}

fn adapter_for(
    server_string: String,
) -> (
    std::sync::Arc<crate::hex_h02_support::FakePactl>,
    PulseAudioAdapter,
) {
    let mut server = FakeServer::standard();
    server.server_string = server_string;
    fake(server)
}

fn next(subscription: &mut PulseSubscription) -> Result<Option<PulseEvent>, PulseError> {
    wait(&mut Box::pin(subscription.next_event()))
}

fn subscribe(adapter: &PulseAudioAdapter) -> (PulseServerSession, PulseSubscription) {
    let session = done(adapter.refresh_server_async()).unwrap();
    let subscription = done(adapter.subscribe_system_async(&session)).unwrap();
    (session, subscription)
}

fn kinds(event: &PulseEvent) -> (u64, PulseEventKind, PulseEventFacility, u32) {
    (
        event.sequence,
        event.kind.clone(),
        event.facility.clone(),
        event.index,
    )
}

#[test]
fn subscriptions_deliver_typed_hints_with_local_sequences_until_stopped() {
    with_fake_pactl(
        "subscriptions_deliver_typed_hints_with_local_sequences_until_stopped",
        || {
            let server = scenario(
                "delivery",
                &[
                    r#"{"index":3,"event":"change","on":"sink"}"#,
                    r#"{"index":20,"event":"new","on":"sink-input"}"#,
                    r#"{"index":9,"event":"frobnicate","on":"module"}"#,
                    r#"{"index":1,"event":"change","on":"widget"}"#,
                ],
                true,
            );
            let (_, adapter) = adapter_for(server);
            let (session, mut subscription) = subscribe(&adapter);
            assert_eq!(subscription.session(), session);
            assert_eq!(subscription.reconnect_count(), 0);
            let first = next(&mut subscription).unwrap().unwrap();
            assert_eq!(
                kinds(&first),
                (
                    1,
                    PulseEventKind::Change,
                    PulseEventFacility::Sink,
                    SINK_INDEX
                )
            );
            assert_eq!(
                subscription.status(),
                PulseSubscriptionStatus::ProcessRunning
            );
            let events: Vec<_> = (0..3)
                .map(|_| kinds(&next(&mut subscription).unwrap().unwrap()))
                .collect();
            assert_eq!(
                events,
                [
                    (2, PulseEventKind::New, PulseEventFacility::SinkInput, 20),
                    (
                        3,
                        PulseEventKind::Unknown("frobnicate".into()),
                        PulseEventFacility::Module,
                        9
                    ),
                    (
                        4,
                        PulseEventKind::Change,
                        PulseEventFacility::Unknown("widget".into()),
                        1
                    ),
                ]
            );
            assert!(matches!(subscription.try_next(), Ok(None)));
            // The structural sink-input event revoked the cached session.
            assert!(!adapter.session_is_current(&session));
            subscription.request_stop();
            eventually("the stopped subscription", || {
                subscription.status() == PulseSubscriptionStatus::Ended
            });
            assert!(matches!(next(&mut subscription), Ok(None)));
            assert!(matches!(subscription.try_next(), Ok(None)));
        },
    );
}

#[test]
fn value_and_card_hints_keep_the_session_while_card_changes_clear_mute_journals() {
    with_fake_pactl(
        "value_and_card_hints_keep_the_session_while_card_changes_clear_mute_journals",
        || {
            let server = scenario(
                "hints",
                &[
                    r#"{"index":3,"event":"change","on":"sink"}"#,
                    r#"{"index":5,"event":"change","on":"client"}"#,
                    r#"{"index":1,"event":"change","on":"card"}"#,
                ],
                true,
            );
            let (runner, adapter) = adapter_for(server);
            let endpoints =
                done(adapter.discover_endpoints_async(PulseEndpointDirection::Playback)).unwrap();
            let sink = endpoints
                .iter()
                .find(|item| item.id.name() == SINK_NAME)
                .unwrap()
                .id
                .clone();
            let mute = PulseEndpointCommand::SetChannelMuted {
                channel: FrontLeft,
                muted: true,
            };
            done(adapter.apply_endpoint_async(&sink, &mute)).unwrap();
            let mut subscription =
                done(adapter.subscribe_system_async(sink.server_session())).unwrap();
            for expected in [PulseEventFacility::Sink, PulseEventFacility::Client] {
                assert_eq!(next(&mut subscription).unwrap().unwrap().facility, expected);
                assert!(adapter.session_is_current(sink.server_session()));
            }
            let card = next(&mut subscription).unwrap().unwrap();
            assert_eq!(card.facility, PulseEventFacility::Card);
            assert!(adapter.session_is_current(sink.server_session()));
            let observed = done(adapter.observe_endpoint_async(&sink)).unwrap();
            assert!(
                observed.software_mutes.is_empty(),
                "a card change kept the journal"
            );
            assert_eq!(observed.channels[0].raw_volume, 0, "nothing was restored");
            assert_eq!(runner.server().sinks[0].channels[1].1, NORMAL);
            drop(subscription);
            // Dropping the handle stops the worker; a new subscription still works.
            let mut again = done(adapter.subscribe_system_async(sink.server_session())).unwrap();
            assert_eq!(next(&mut again).unwrap().unwrap().sequence, 1);
        },
    );
}

#[test]
fn subscription_failures_end_visibly_after_buffered_events_and_revoke_the_session() {
    with_fake_pactl(
        "subscription_failures_end_visibly_after_buffered_events_and_revoke_the_session",
        || {
            let server = scenario(
                "malformed",
                &[r#"{"index":3,"event":"change","on":"sink"}"#, "not json"],
                true,
            );
            let (_, malformed) = adapter_for(server);
            let (session, mut subscription) = subscribe(&malformed);
            assert_eq!(next(&mut subscription).unwrap().unwrap().sequence, 1);
            assert!(matches!(
                next(&mut subscription),
                Err(PulseError::InvalidJson(_))
            ));
            assert_eq!(subscription.status(), PulseSubscriptionStatus::Ended);
            assert!(matches!(
                subscription.try_next(),
                Err(PulseError::InvalidJson(_))
            ));
            assert!(!malformed.session_is_current(&session));
            // A process that exits ends the subscription after every line it wrote.
            let lines = [
                r#"{"index":1,"event":"new","on":"card"}"#,
                r#"{"index":2,"event":"remove","on":"source"}"#,
            ];
            let (_, adapter) = adapter_for(scenario("exit", &lines, false));
            let (_, mut subscription) = subscribe(&adapter);
            let delivered: Vec<_> = (0..lines.len())
                .map(|_| next(&mut subscription).unwrap().unwrap().kind)
                .collect();
            assert_eq!(delivered, [PulseEventKind::New, PulseEventKind::Remove]);
            assert!(matches!(
                next(&mut subscription),
                Err(PulseError::SubscriptionEnded)
            ));
            // An unterminated line longer than the event buffer ends the subscription.
            let long = "x".repeat(MAX_PULSE_EVENT_BUFFER_BYTES + 1);
            let (_, adapter) = adapter_for(scenario("overflow", &[long.as_str()], true));
            let (_, mut subscription) = subscribe(&adapter);
            assert!(matches!(
                next(&mut subscription),
                Err(PulseError::ProcessInterrupted(
                    PulseProcessStop::StdoutLimit
                ))
            ));
            // Stale or foreign sessions are refused before any process starts.
            let (_, other) = adapter_for(scenario("unused", &[], true));
            assert_eq!(
                other.subscribe_system_async(&session).err(),
                Some(PulseError::ServerSessionInvalidated)
            );
            assert_eq!(
                done(malformed.subscribe_system_async(&session)).err(),
                Some(PulseError::ServerSessionInvalidated)
            );
        },
    );
}

#[test]
fn reconnecting_subscriptions_follow_a_restarted_server_with_a_server_change_event() {
    with_fake_pactl(
        "reconnecting_subscriptions_follow_a_restarted_server_with_a_server_change_event",
        || {
            let line = r#"{"index":3,"event":"change","on":"sink"}"#;
            let (runner, adapter) = adapter_for(scenario("reconnect", &[line], false));
            let mut subscription = done(adapter.subscribe_system_reconnecting_async()).unwrap();
            let first = subscription.session();
            let event = next(&mut subscription).unwrap().unwrap();
            assert_eq!(kinds(&event).0, 1);
            // The replay process exits; the server restarts before the reconnect probe.
            runner.server().cookie = RESTARTED_COOKIE;
            let server_change = next(&mut subscription).unwrap().unwrap();
            assert_eq!(
                kinds(&server_change),
                (2, PulseEventKind::Change, PulseEventFacility::Server, 0)
            );
            assert!(subscription.reconnect_count() >= 1);
            let followed = subscription.session();
            assert_ne!(followed, first);
            assert_eq!(followed.identity().instance_cookie, RESTARTED_COOKIE);
            let replayed = next(&mut subscription).unwrap().unwrap();
            assert_eq!(
                (replayed.sequence, replayed.facility),
                (3, PulseEventFacility::Sink)
            );
            subscription.request_stop();
            eventually("the stopped reconnecting subscription", || {
                subscription.status() == PulseSubscriptionStatus::Ended
            });
            loop {
                match next(&mut subscription) {
                    Ok(Some(_)) => {}
                    Ok(None) | Err(PulseError::SubscriptionEnded) => break,
                    other => panic!("unexpected terminal outcome {other:?}"),
                }
            }
        },
    );
}

#[test]
fn an_unread_event_queue_is_bounded_and_overflow_ends_the_subscription_visibly() {
    with_fake_pactl(
        "an_unread_event_queue_is_bounded_and_overflow_ends_the_subscription_visibly",
        || {
            let line = r#"{"index":3,"event":"change","on":"sink"}"#;
            let lines = vec![line; MAX_PULSE_SUBSCRIPTION_EVENTS + OVERFLOW_EVENTS];
            let (_, adapter) = adapter_for(scenario("overflowing-queue", &lines, true));
            let (session, mut subscription) = subscribe(&adapter);
            eventually("the overflowed subscription", || {
                subscription.status() == PulseSubscriptionStatus::Ended
            });
            let mut delivered = 0;
            let terminal = loop {
                match next(&mut subscription) {
                    Ok(Some(event)) => {
                        delivered += 1;
                        assert_eq!(event.sequence, delivered);
                    }
                    other => break other,
                }
            };
            assert_eq!(delivered, MAX_PULSE_SUBSCRIPTION_EVENTS as u64);
            assert!(matches!(terminal, Err(PulseError::Backpressure)));
            assert!(!adapter.session_is_current(&session));
        },
    );
}
