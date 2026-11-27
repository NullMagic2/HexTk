//! Module: hex_toolkit.tests.verify_hex.h06.desktop
//! Purpose: Prove the desktop bus codec, notification client and tray item over the private bus.
//! Created: 2026-11-18
//! Architecture: Codec tests marshal and unmarshal owned messages without sockets. Service
//! tests own org.freedesktop.Notifications or a StatusNotifierWatcher name on the
//! dbus-run-session bus through BusService and talk to the crate's workers with real calls.

use crate::hex_h06_support::{
    Answer, BusService, DEADLINE, Gate, QUIET, ServiceSignal, peer, poll_until, strings, wait,
};
use hex_toolkit::desktop_bus::{
    BUS_NO_REPLY_EXPECTED, BusMessage, BusMessageKind, BusValue, DesktopBusError,
    MAX_DESKTOP_BUS_MESSAGE_BYTES,
};
use hex_toolkit::desktop_notifications::{
    NotificationAction, NotificationBody, NotificationClient, NotificationClosedReason,
    NotificationError, NotificationEvent, NotificationExpiration, NotificationHint,
    NotificationHintValue, NotificationImageData, NotificationOutcome, NotificationPolicy,
    NotificationPolicyConfig, NotificationPolicyDocumentError, NotificationRequest,
    NotificationStatus, NotificationSuppression, NotificationUrgency, ProductId,
};
use hex_toolkit::system_tray::{
    MAX_TRAY_EVENTS, TrayCategory, TrayError, TrayIconPixmap, TrayInput, TrayProperties,
    TrayRegistration, TrayReply, TrayRequest, TrayScrollOrientation, TraySnapshot, TrayStatus,
    TrayToolTip, TrayWatcherProtocol, TrayWorker,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";
const KDE_WATCHER: &str = "org.kde.StatusNotifierWatcher";
const FD_WATCHER: &str = "org.freedesktop.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const KDE_ITEM: &str = "org.kde.StatusNotifierItem";
const FD_ITEM: &str = "org.freedesktop.StatusNotifierItem";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";
const REQUESTED_REASON: u32 = 3;
const DISMISSED_REASON: u32 = 2;
const RESERVED_REASON: u32 = 9;
const SERIAL: u32 = 7;
const ARGB_SIDE: u32 = 2;
const ARGB_BYTES: usize = 16;
const KDE_WINDOW_ID: u32 = 0x8000_0001;
const PROPERTY_COUNT: usize = 16;
const NESTING_LIMIT: usize = 64;
const SHORT_CALL: Duration = Duration::from_millis(300);
const EVENT_BATCH: usize = 16;

fn product(name: &str) -> ProductId {
    ProductId::new(name).expect("valid product")
}

fn request(name: &str, summary: &str) -> NotificationRequest {
    NotificationRequest::new(product(name), summary.into()).expect("valid request")
}

fn closed_signal(id: u32, reason: u32) -> ServiceSignal {
    service_signal(
        "NotificationClosed",
        vec![BusValue::U32(id), BusValue::U32(reason)],
    )
}

fn service_signal(member: &str, body: Vec<BusValue>) -> ServiceSignal {
    ServiceSignal {
        path: NOTIFICATIONS_PATH.into(),
        interface: NOTIFICATIONS.into(),
        member: member.into(),
        body,
    }
}

/// A notification daemon numbering accepted notifications from one; Notify blocks on the
/// gate while hold is set, so tests can keep the worker busy.
fn daemon_with(
    capabilities: &'static [&'static str],
    hold: Option<(Arc<AtomicBool>, Arc<Gate>)>,
) -> BusService {
    let mut next = 0;
    BusService::start(NOTIFICATIONS, move |call| match call.member.as_deref() {
        Some("GetCapabilities") => Answer::Return(vec![strings(capabilities)]),
        Some("Notify") => {
            if let Some((held, gate)) = &hold {
                if held.load(Ordering::Acquire) {
                    gate.pass();
                }
            }
            let replace = match call.body.get(1) {
                Some(BusValue::U32(id)) => *id,
                _ => 0,
            };
            let id = if replace != 0 {
                replace
            } else {
                next += 1;
                next
            };
            Answer::Return(vec![BusValue::U32(id)])
        }
        Some("CloseNotification") => match call.body.first() {
            Some(BusValue::U32(id)) => {
                Answer::ReturnThenSignals(Vec::new(), vec![closed_signal(*id, REQUESTED_REASON)])
            }
            _ => Answer::Error(INVALID_ARGS),
        },
        _ => Answer::Error(UNKNOWN_METHOD),
    })
}

fn daemon() -> BusService {
    daemon_with(&["actions", "body"], None)
}

fn accepted(
    result: Result<NotificationOutcome, NotificationError>,
) -> hex_toolkit::desktop_notifications::NotificationHandle {
    match result {
        Ok(NotificationOutcome::Accepted(handle)) => handle,
        other => panic!("expected acceptance, got {other:?}"),
    }
}

/// Retries a client call while the worker holds the queue lock: the client reports that
/// contention as Busy and leaves the retry to the caller.
fn retry<T>(mut call: impl FnMut() -> Result<T, NotificationError>) -> T {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match call() {
            Err(NotificationError::Busy) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(1))
            }
            result => return result.expect("admitted"),
        }
    }
}

fn admit(
    client: &NotificationClient,
    request: NotificationRequest,
) -> hex_toolkit::desktop_notifications::NotificationFuture {
    retry(|| client.send(request.clone()))
}

fn send(client: &NotificationClient, request: NotificationRequest) -> NotificationOutcome {
    wait(&mut admit(client, request)).expect("send result")
}

/// Dispatches events until count arrived or DEADLINE passes.
fn collect_all(client: &NotificationClient, count: usize) -> Vec<NotificationEvent> {
    collect_matching(client, count, |_| true)
}

/// Like collect_all, without the first-discovery ServerChanged event.
fn collect_events(client: &NotificationClient, count: usize) -> Vec<NotificationEvent> {
    collect_matching(client, count, |event| {
        !matches!(
            event,
            NotificationEvent::ServerChanged { previous: None, .. }
        )
    })
}

fn collect_matching(
    client: &NotificationClient,
    count: usize,
    keep: impl Fn(&NotificationEvent) -> bool + 'static,
) -> Vec<NotificationEvent> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    let id = client.connect_event(move |event| {
        if keep(event) {
            sink.borrow_mut().push(event.clone())
        }
    });
    poll_until(|| {
        client.dispatch_events(EVENT_BATCH);
        seen.borrow().len() >= count
    });
    client.disconnect_event(id);
    let events = seen.borrow().clone();
    events
}

fn shutdown(client: NotificationClient) {
    client.request_shutdown();
    assert!(
        poll_until(|| client.try_join().expect("worker joins")),
        "notification worker exits"
    );
}

#[test]
fn bus_values_derive_signatures_and_frames_round_trip_exactly() {
    let dictionary = BusValue::Array {
        element_signature: "{sv}".into(),
        values: vec![BusValue::DictEntry(
            Box::new(BusValue::String("urgency".into())),
            Box::new(BusValue::Variant(Box::new(BusValue::Byte(2)))),
        )],
    };
    let record = BusValue::Struct(vec![
        BusValue::I32(-5),
        BusValue::Bool(true),
        BusValue::ByteArray(vec![1, 2, 3]),
    ]);
    assert_eq!(dictionary.signature().unwrap(), "a{sv}");
    assert_eq!(record.signature().unwrap(), "(ibay)");
    assert_eq!(
        BusValue::ObjectPath("/a/b".into()).signature().unwrap(),
        "o"
    );
    let entry = BusValue::DictEntry(
        Box::new(BusValue::String("k".into())),
        Box::new(BusValue::U32(1)),
    );
    assert!(
        entry.signature().is_err(),
        "a standalone dict entry rejects"
    );
    let mixed = BusValue::Array {
        element_signature: "s".into(),
        values: vec![BusValue::I32(1)],
    };
    assert!(matches!(
        mixed.signature(),
        Err(DesktopBusError::Protocol("heterogeneous array"))
    ));
    assert!(BusValue::ObjectPath("relative".into()).signature().is_err());
    assert!(BusValue::String("nul\0".into()).signature().is_err());
    assert!(BusValue::Struct(Vec::new()).signature().is_err());
    let mut deep = BusValue::U32(1);
    for _ in 0..=NESTING_LIMIT {
        deep = BusValue::Variant(Box::new(deep));
    }
    assert!(deep.signature().is_err(), "value nesting is bounded");

    let mut message = BusMessage::new(
        BusMessageKind::MethodCall,
        vec![
            BusValue::String("app".into()),
            BusValue::U64(u64::MAX),
            BusValue::Double(0.5),
            dictionary.clone(),
            record.clone(),
        ],
    );
    message.serial = SERIAL;
    message.path = Some("/org/example/Item".into());
    message.interface = Some("org.example.Item".into());
    message.member = Some("Call".into());
    message.destination = Some("org.example.Service".into());
    assert_eq!(message.body_signature().unwrap(), "stda{sv}(ibay)");
    let bytes = message.encode().expect("message encodes");
    assert_eq!(bytes[0], b'l', "little-endian frame");
    assert_eq!(bytes[1], 1, "method-call kind");
    assert_eq!(bytes[3], 1, "protocol version");
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), SERIAL);
    let body_length = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let header_fields = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let header_end = (16 + header_fields).next_multiple_of(8);
    assert_eq!(bytes.len(), header_end + body_length, "exact frame length");
    let decoded = BusMessage::decode(&bytes).expect("frame decodes");
    assert_eq!(decoded, message);

    let mut unsent = message.clone();
    unsent.serial = 0;
    assert!(matches!(
        unsent.encode(),
        Err(DesktopBusError::Protocol("zero serial"))
    ));
    let mut signal = BusMessage::new(BusMessageKind::Signal, Vec::new());
    signal.serial = SERIAL;
    signal.path = Some("/a".into());
    signal.member = Some("Changed".into());
    assert!(signal.encode().is_err(), "signals need an interface");
    let mut local = message.clone();
    local.path = Some("/org/freedesktop/DBus/Local".into());
    assert!(local.encode().is_err(), "reserved local path refuses");
    assert!(BusMessage::decode(&bytes[..bytes.len() - 1]).is_err());
    let mut corrupt = bytes.clone();
    corrupt[0] = b'x';
    assert!(BusMessage::decode(&corrupt).is_err(), "bad endian refuses");
}

#[test]
fn oversized_bodies_and_descriptor_types_fail_explicitly() {
    let mut message = BusMessage::new(
        BusMessageKind::Signal,
        vec![BusValue::ByteArray(vec![0; MAX_DESKTOP_BUS_MESSAGE_BYTES])],
    );
    message.serial = SERIAL;
    message.path = Some("/a".into());
    message.interface = Some("org.example.A".into());
    message.member = Some("Big".into());
    assert!(
        matches!(message.encode(), Err(DesktopBusError::Limit(_))),
        "a frame above four MiB refuses"
    );
    message.body = vec![BusValue::U32(5)];
    let mut bytes = message.encode().unwrap();
    let signature = bytes
        .windows(3)
        .position(|window| window == [1, b'u', 0])
        .expect("signature field");
    bytes[signature + 1] = b'h';
    assert!(
        matches!(
            BusMessage::decode(&bytes),
            Err(DesktopBusError::UnsupportedType(b'h'))
        ),
        "Unix descriptors refuse instead of coercing"
    );
}

#[test]
fn session_calls_select_exact_replies_and_retain_unrelated_signals() {
    let echo = BusService::start("org.hexverify.h06.Echo", |call| {
        match call.member.as_deref() {
            Some("Echo") => Answer::Return(call.body.clone()),
            Some("Announce") => Answer::SignalsThenReturn(
                vec![ServiceSignal {
                    path: "/echo".into(),
                    interface: "org.hexverify.h06.Echo".into(),
                    member: "Before".into(),
                    body: vec![BusValue::U32(1)],
                }],
                vec![BusValue::String("after".into())],
            ),
            Some("Hang") => Answer::Silent,
            _ => Answer::Error(UNKNOWN_METHOD),
        }
    });
    let mut client = peer();
    let other = peer();
    assert!(client.unique_name().starts_with(':'));
    assert_ne!(
        client.unique_name(),
        other.unique_name(),
        "Hello names differ"
    );
    let reply = client
        .call(
            "org.hexverify.h06.Echo",
            "/echo",
            "org.hexverify.h06.Echo",
            "Echo",
            vec![BusValue::I32(-9), BusValue::String("x".into())],
        )
        .unwrap();
    assert_eq!(reply.kind, BusMessageKind::MethodReturn);
    assert_eq!(reply.sender.as_deref(), Some(echo.unique_name.as_str()));
    assert_eq!(
        reply.body,
        vec![BusValue::I32(-9), BusValue::String("x".into())]
    );
    let error = client
        .call(
            "org.hexverify.h06.Echo",
            "/echo",
            "org.hexverify.h06.Echo",
            "Missing",
            Vec::new(),
        )
        .unwrap();
    assert_eq!(error.kind, BusMessageKind::Error);
    assert_eq!(error.error_name.as_deref(), Some(UNKNOWN_METHOD));

    client
        .add_match("type='signal',interface='org.hexverify.h06.Echo'")
        .unwrap();
    let reply = client
        .call(
            &echo.unique_name,
            "/echo",
            "org.hexverify.h06.Echo",
            "Announce",
            Vec::new(),
        )
        .unwrap();
    assert_eq!(reply.body, vec![BusValue::String("after".into())]);
    let pending: Vec<_> = client
        .take_pending()
        .into_iter()
        .filter(|message| message.sender.as_deref() == Some(echo.unique_name.as_str()))
        .collect();
    assert_eq!(pending.len(), 1, "the earlier signal stays retained");
    assert_eq!(pending[0].member.as_deref(), Some("Before"));
    assert_eq!(pending[0].body, vec![BusValue::U32(1)]);
    assert!(
        client.take_pending().is_empty(),
        "taking drains the retained queue"
    );

    let started = Instant::now();
    let hang = client.call_timeout(
        "org.hexverify.h06.Echo",
        "/echo",
        "org.hexverify.h06.Echo",
        "Hang",
        Vec::new(),
        SHORT_CALL,
    );
    assert!(started.elapsed() < DEADLINE);
    assert!(matches!(
        hang,
        Err(DesktopBusError::Timeout {
            serial: Some(_),
            effect_indeterminate: true
        })
    ));
    let zero = client.call_timeout(
        "org.hexverify.h06.Echo",
        "/e",
        "a.b",
        "C",
        vec![],
        Duration::ZERO,
    );
    assert!(matches!(
        zero,
        Err(DesktopBusError::Timeout { serial: None, .. })
    ));
    let long = client.call_timeout(
        "org.hexverify.h06.Echo",
        "/e",
        "a.b",
        "C",
        vec![],
        Duration::from_secs(61),
    );
    assert!(matches!(
        long,
        Err(DesktopBusError::Limit("operation timeout"))
    ));
    assert!(
        client.request_name(":1.5", 0).is_err(),
        "unique names refuse"
    );
    assert!(
        client
            .request_name("org.hexverify.h06.Flags", 0x08)
            .is_err()
    );
    assert!(matches!(
        client.add_match(&"x".repeat(4097)),
        Err(DesktopBusError::Limit("match rule length"))
    ));
    assert_eq!(
        client.get_name_owner("org.hexverify.h06.Echo").unwrap(),
        echo.unique_name
    );
    drop(echo);
    match client.get_name_owner("org.hexverify.h06.Echo") {
        Err(DesktopBusError::RemoteError(message)) => assert_eq!(
            message.error_name.as_deref(),
            Some("org.freedesktop.DBus.Error.NameHasNoOwner")
        ),
        other => panic!("released name keeps an owner: {other:?}"),
    }
}

#[test]
fn replies_require_an_owned_method_call_that_expects_one() {
    let mut connection = peer();
    let mut signal = BusMessage::new(BusMessageKind::Signal, Vec::new());
    signal.serial = SERIAL;
    signal.sender = Some(":1.1".into());
    assert!(connection.reply(&signal, Vec::new()).is_err());
    let mut quiet = BusMessage::new(BusMessageKind::MethodCall, Vec::new());
    quiet.serial = SERIAL;
    quiet.flags = BUS_NO_REPLY_EXPECTED;
    quiet.sender = Some(":1.1".into());
    quiet.path = Some("/a".into());
    quiet.member = Some("M".into());
    assert!(connection.reply(&quiet, Vec::new()).is_err());
    quiet.flags = 0;
    quiet.sender = Some("org.example.WellKnown".into());
    assert!(
        connection
            .reply_error(&quiet, UNKNOWN_METHOD, Vec::new())
            .is_err(),
        "only unique or daemon sources can be answered"
    );
}

#[test]
fn notification_requests_validate_strings_actions_hints_and_expiration() {
    assert!(matches!(
        ProductId::new(""),
        Err(NotificationError::InvalidProduct)
    ));
    assert!(matches!(
        ProductId::new("a b"),
        Err(NotificationError::InvalidProduct)
    ));
    assert_eq!(product("Mail.app-2_x").as_str(), "Mail.app-2_x");
    assert!(NotificationRequest::new(product("mail"), String::new()).is_err());
    let base = request("mail", "New message");
    assert_eq!(base.body, NotificationBody::Text(String::new()));
    assert_eq!(base.expiration, NotificationExpiration::ServerDefault);
    assert_eq!(base.urgency, NotificationUrgency::Normal);
    let refused = |change: &dyn Fn(&mut NotificationRequest)| {
        let mut candidate = base.clone();
        change(&mut candidate);
        candidate.validate().is_err()
    };
    assert!(refused(&|r| r.summary = "a\0b".into()));
    assert!(refused(&|r| r.body = NotificationBody::Text("\0".into())));
    assert!(refused(&|r| {
        r.actions = vec![
            NotificationAction::default_action("Open".into()),
            NotificationAction::default_action("Again".into()),
        ]
    }));
    assert!(refused(&|r| {
        r.actions = vec![NotificationAction {
            id: String::new(),
            label: "x".into(),
        }]
    }));
    let hint = |name: &str, value: NotificationHintValue| NotificationHint {
        name: name.into(),
        value,
    };
    assert!(refused(
        &|r| r.hints = vec![hint("urgency", NotificationHintValue::Byte(2))]
    ));
    assert!(refused(
        &|r| r.hints = vec![hint("category", NotificationHintValue::Bool(true))]
    ));
    assert!(refused(
        &|r| r.hints = vec![hint("x", NotificationHintValue::I32(3))]
    ));
    assert!(refused(
        &|r| r.hints = vec![hint("custom", NotificationHintValue::U32(3))]
    ));
    assert!(refused(&|r| {
        r.hints = vec![
            hint("x-a", NotificationHintValue::U32(3)),
            hint("x-a", NotificationHintValue::U32(4)),
        ]
    }));
    assert!(refused(
        &|r| r.expiration = NotificationExpiration::Milliseconds(0)
    ));
    assert!(refused(&|r| {
        r.expiration = NotificationExpiration::Milliseconds(i32::MAX as u32 + 1)
    }));
    let mut accepted = base.clone();
    accepted.hints = vec![
        hint("x", NotificationHintValue::I32(3)),
        hint("y", NotificationHintValue::I32(4)),
        hint("x-vendor", NotificationHintValue::U32(1)),
        hint("transient", NotificationHintValue::Bool(true)),
    ];
    accepted.expiration = NotificationExpiration::Milliseconds(i32::MAX as u32);
    accepted
        .validate()
        .expect("paired position and vendor hints admit");
}

#[test]
fn notification_images_check_rows_stride_and_keep_caller_bytes() {
    let rgb = NotificationImageData::new(2, 2, 8, false, vec![7; 14]).expect("unpadded last row");
    assert_eq!(rgb.dimensions(), [2, 2]);
    assert_eq!(rgb.row_stride(), 8);
    assert!(!rgb.has_alpha());
    assert_eq!(rgb.into_bytes(), vec![7; 14]);
    NotificationImageData::new(2, 2, 8, false, vec![0; 16]).expect("padded last row");
    let rgba = NotificationImageData::new(1, 1, 4, true, vec![1, 2, 3, 4]).unwrap();
    assert_eq!(rgba.bytes(), &[1, 2, 3, 4]);
    for (width, height, stride, alpha, length) in [
        (0, 1, 4, true, 4),
        (1, 0, 4, true, 0),
        (2, 1, 5, false, 6),
        (2, 2, 8, false, 15),
        (1, 1, 4, true, 3),
        (i32::MAX as u32 + 1, 1, 4, false, 4),
    ] {
        assert!(
            NotificationImageData::new(width, height, stride, alpha, vec![0; length]).is_err(),
            "{width}x{height} stride {stride} length {length} refuses"
        );
    }
    let mut misnamed = request("mail", "pic");
    misnamed.hints = vec![NotificationHint {
        name: "icon_data".into(),
        value: NotificationHintValue::ImageData(rgba.clone()),
    }];
    assert!(
        misnamed.validate().is_err(),
        "image payloads need image-data"
    );
    let mut good = request("mail", "pic");
    good.hints = vec![NotificationHint::image_data(rgba)];
    good.validate().unwrap();
}

#[test]
fn global_and_product_suppression_completes_without_bus_traffic() {
    let policy = NotificationPolicy::new();
    assert_eq!(policy.config(), NotificationPolicyConfig::default());
    let client = NotificationClient::new(policy.clone()).unwrap();
    let mail = product("mail");
    assert!(policy.set_product_muted(&mail, true));
    assert!(
        !policy.set_product_muted(&mail, true),
        "equal mute reports no change"
    );
    let mut critical = request("mail", "Critical");
    critical.urgency = NotificationUrgency::Critical;
    let mut future = admit(&client, critical.clone());
    assert_eq!(
        future.status(),
        NotificationStatus::Completed,
        "ready before discovery"
    );
    assert!(matches!(
        wait(&mut future),
        Ok(NotificationOutcome::Suppressed(
            NotificationSuppression::ProductMuted
        ))
    ));
    assert_eq!(future.status(), NotificationStatus::Taken);
    assert!(matches!(
        wait(&mut future),
        Err(NotificationError::AlreadyTaken)
    ));
    assert!(policy.set_muted(true));
    assert!(matches!(
        send(&client, request("chat", "Hi")),
        NotificationOutcome::Suppressed(NotificationSuppression::GlobalMuted)
    ));
    assert!(policy.set_enabled(false));
    assert!(matches!(
        send(&client, critical),
        NotificationOutcome::Suppressed(NotificationSuppression::Disabled)
    ));
    let duplicate = NotificationPolicyConfig {
        enabled: true,
        muted: false,
        muted_products: vec![mail.clone(), mail.clone()],
    };
    assert!(matches!(
        policy.replace_config(duplicate),
        Err(NotificationError::DuplicateProduct)
    ));
    assert!(
        !policy.config().enabled,
        "refused configuration changes nothing"
    );
    let other = NotificationClient::new(NotificationPolicy::new()).unwrap();
    assert!(policy.set_enabled(true));
    assert!(policy.set_muted(false));
    assert!(matches!(
        send(&client, request("mail", "Still muted")),
        NotificationOutcome::Suppressed(NotificationSuppression::ProductMuted)
    ));
    assert!(
        other.policy().config().muted_products.is_empty(),
        "policies are independent"
    );
    shutdown(other);
    shutdown(client);
}

#[test]
fn policy_json_exports_versioned_configuration_and_restores_atomically() {
    let policy = NotificationPolicy::new();
    policy.set_muted(true);
    policy.set_product_muted(&product("b"), true);
    policy.set_product_muted(&product("a"), true);
    let document = policy.export_json().unwrap();
    let value: serde_json::Value = serde_json::from_str(&document).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "schema_version": 1, "enabled": true, "muted": true, "muted_products": ["b", "a"]
        })
    );
    let restored = NotificationPolicy::new();
    assert!(restored.restore_json(&document).unwrap());
    assert_eq!(restored.config(), policy.config());
    assert!(
        !restored.restore_json(&document).unwrap(),
        "equal restore is no change"
    );
    let before = restored.config();
    for (bad, schema) in [
        (
            r#"{"schema_version":2,"enabled":true,"muted":false,"muted_products":[]}"#,
            true,
        ),
        (r#"{"schema_version":1,"enabled":true,"muted":false}"#, true),
        (
            r#"{"schema_version":1,"enabled":1,"muted":false,"muted_products":[]}"#,
            true,
        ),
        (
            r#"{"schema_version":1,"enabled":true,"muted":false,"muted_products":[],"x":1}"#,
            true,
        ),
        (
            r#"{"schema_version":1,"enabled":true,"enabled":false,"muted":false,"muted_products":[]}"#,
            true,
        ),
        (
            r#"{"schema_version":1,"enabled":true,"muted":false,"muted_products":["a b"]}"#,
            false,
        ),
        (
            r#"{"schema_version":1,"enabled":true,"muted":false,"muted_products":["a","a"]}"#,
            false,
        ),
        ("[]", true),
        ("{", false),
    ] {
        let error = restored.restore_json(bad).expect_err(bad);
        if schema {
            assert!(
                matches!(error, NotificationPolicyDocumentError::Schema(_)),
                "{bad}: {error:?}"
            );
        }
        assert_eq!(
            restored.config(),
            before,
            "{bad} leaves the policy unchanged"
        );
    }
}

#[test]
fn notify_encodes_actions_hints_and_images_and_returns_service_ids() {
    let service = daemon_with(&["actions", "body", "body-markup"], None);
    let client = NotificationClient::new(NotificationPolicy::new()).unwrap();
    let image = NotificationImageData::new(1, 2, 4, false, vec![1, 2, 3, 0, 4, 5, 6]).unwrap();
    let mut message = request("mail", "Report");
    message.app_name = "Mailer".into();
    message.icon = "mail-unread".into();
    message.body = NotificationBody::Text("a<b & 'c'".into());
    message.actions = vec![
        NotificationAction::default_action("Open".into()),
        NotificationAction {
            id: "archive".into(),
            label: "Archive".into(),
        },
    ];
    message.hints = vec![
        NotificationHint {
            name: "category".into(),
            value: NotificationHintValue::Text("email.arrived".into()),
        },
        NotificationHint::image_data(image),
    ];
    message.urgency = NotificationUrgency::Critical;
    message.expiration = NotificationExpiration::Milliseconds(1500);
    let handle = accepted(wait(&mut admit(&client, message)));
    assert_eq!(handle.server_id(), 1);
    assert_eq!(handle.server_owner(), service.unique_name);
    assert_eq!(service.members(), ["GetCapabilities", "Notify"]);
    let notify = &service.calls()[1];
    let entry = |name: &str, value: BusValue| {
        BusValue::DictEntry(
            Box::new(BusValue::String(name.into())),
            Box::new(BusValue::Variant(Box::new(value))),
        )
    };
    let image_wire = BusValue::Struct(vec![
        BusValue::I32(1),
        BusValue::I32(2),
        BusValue::I32(4),
        BusValue::Bool(false),
        BusValue::I32(8),
        BusValue::I32(3),
        BusValue::ByteArray(vec![1, 2, 3, 0, 4, 5, 6]),
    ]);
    assert_eq!(
        notify.body,
        vec![
            BusValue::String("Mailer".into()),
            BusValue::U32(0),
            BusValue::String("mail-unread".into()),
            BusValue::String("Report".into()),
            BusValue::String("a&lt;b &amp; &apos;c&apos;".into()),
            strings(&["default", "Open", "archive", "Archive"]),
            BusValue::Array {
                element_signature: "{sv}".into(),
                values: vec![
                    entry("category", BusValue::String("email.arrived".into())),
                    entry("image-data", image_wire),
                    entry("urgency", BusValue::Byte(2)),
                ],
            },
            BusValue::I32(1500),
        ]
    );
    let second = accepted(wait(&mut admit(&client, request("mail", "Next"))));
    assert_eq!(second.server_id(), 2);
    assert_eq!(service.members().len(), 3, "capabilities stay cached");
    shutdown(client);
}

#[test]
fn capabilities_report_service_names_and_missing_markup_or_service() {
    let client = NotificationClient::new(NotificationPolicy::new()).unwrap();
    let missing = wait(&mut retry(|| client.capabilities()));
    assert!(
        matches!(missing, Err(NotificationError::Bus(_))),
        "no daemon keeps the discovery cause: {missing:?}"
    );
    let service = daemon();
    let NotificationOutcome::Capabilities(found) =
        wait(&mut retry(|| client.capabilities())).unwrap()
    else {
        panic!("capabilities outcome");
    };
    assert_eq!(found.names, ["actions", "body"]);
    assert_eq!(found.server_owner, service.unique_name);
    assert!(found.supports("actions") && !found.supports("body-markup"));
    let policy = client.policy();
    policy.set_muted(true);
    assert!(
        wait(&mut retry(|| client.capabilities())).is_ok(),
        "muted policy still answers capability queries"
    );
    policy.set_muted(false);
    let mut markup = request("mail", "Markup");
    markup.body = NotificationBody::Markup("<b>x</b>".into());
    assert!(matches!(
        wait(&mut admit(&client, markup)),
        Err(NotificationError::CapabilityMissing("body-markup"))
    ));
    assert!(
        !service.members().contains(&"Notify".to_owned()),
        "no Notify was sent"
    );
    shutdown(client);
}

#[test]
fn service_signals_dispatch_owned_action_token_and_closed_events() {
    let service = daemon();
    let client = NotificationClient::new(NotificationPolicy::new()).unwrap();
    let mut message = request("chat", "Ping");
    message.actions = vec![NotificationAction::default_action("Open".into())];
    let handle = accepted(wait(&mut admit(&client, message)));
    let id = handle.server_id();
    service.emit(service_signal(
        "ActionInvoked",
        vec![BusValue::U32(id), BusValue::String("unknown".into())],
    ));
    service.emit(service_signal(
        "ActionInvoked",
        vec![BusValue::U32(id), BusValue::String("default".into())],
    ));
    service.emit(service_signal(
        "ActivationToken",
        vec![BusValue::U32(id), BusValue::String("token-1".into())],
    ));
    service.emit(service_signal(
        "ActionInvoked",
        vec![BusValue::U32(id + 50), BusValue::String("default".into())],
    ));
    service.emit(closed_signal(id, DISMISSED_REASON));
    let events = collect_all(&client, 4);
    assert_eq!(
        events,
        vec![
            NotificationEvent::ServerChanged {
                previous: None,
                current: Some(service.unique_name.clone()),
                invalidated: 0,
            },
            NotificationEvent::Action {
                notification: handle.clone(),
                product: product("chat"),
                action: "default".into(),
            },
            NotificationEvent::ActivationToken {
                notification: handle.clone(),
                product: product("chat"),
                token: "token-1".into(),
            },
            NotificationEvent::Closed {
                notification: handle.clone(),
                product: product("chat"),
                reason: NotificationClosedReason::Dismissed,
            },
        ]
    );
    let second = accepted(wait(&mut admit(&client, request("chat", "Two"))));
    service.emit(closed_signal(second.server_id(), RESERVED_REASON));
    let ignored = Rc::new(RefCell::new(0));
    let sink = ignored.clone();
    let removed = client.connect_event(move |_| *sink.borrow_mut() += 1);
    assert!(client.disconnect_event(removed));
    let events = collect_events(&client, 1);
    assert!(matches!(
        events.as_slice(),
        [NotificationEvent::Closed {
            reason: NotificationClosedReason::Other(RESERVED_REASON),
            ..
        }]
    ));
    assert_eq!(*ignored.borrow(), 0, "disconnected callbacks never run");
    assert_eq!(client.dispatch_events(EVENT_BATCH).dispatched, 0);
    shutdown(client);
}

#[test]
fn handles_guard_close_replace_foreign_use_and_service_restarts() {
    let service = daemon();
    let client = NotificationClient::new(NotificationPolicy::new()).unwrap();
    let stranger = NotificationClient::new(NotificationPolicy::new()).unwrap();
    let first = accepted(wait(&mut admit(&client, request("mail", "One"))));
    assert!(matches!(
        stranger.close(&first),
        Err(NotificationError::ForeignHandle)
    ));
    assert!(matches!(
        stranger.replace(&first, request("mail", "x")),
        Err(NotificationError::ForeignHandle)
    ));
    let replaced = accepted(wait(
        &mut retry(|| client.replace(&first, request("mail", "One'"))),
    ));
    assert_eq!(
        replaced.server_id(),
        first.server_id(),
        "service keeps the id"
    );
    assert_ne!(replaced, first, "replacement is a new generation");
    assert!(matches!(
        wait(&mut retry(|| client.close(&first))),
        Err(NotificationError::StaleHandle)
    ));
    assert!(matches!(
        wait(&mut retry(|| client.replace(&replaced, request("chat", "y")))),
        Err(NotificationError::ProductMismatch)
    ));
    let closed = wait(&mut retry(|| client.close(&replaced))).unwrap();
    assert!(matches!(closed, NotificationOutcome::CloseAccepted(ref h) if *h == replaced));
    let events = collect_events(&client, 1);
    assert!(matches!(
        events.as_slice(),
        [NotificationEvent::Closed {
            reason: NotificationClosedReason::Requested,
            ..
        }]
    ));
    assert!(matches!(
        wait(&mut retry(|| client.close(&replaced))),
        Err(NotificationError::StaleHandle)
    ));
    let survivor = accepted(wait(&mut admit(&client, request("mail", "Two"))));
    let old_owner = service.unique_name.clone();
    drop(service);
    let events = collect_events(&client, 1);
    assert_eq!(
        events,
        vec![NotificationEvent::ServerChanged {
            previous: Some(old_owner),
            current: None,
            invalidated: 1,
        }]
    );
    let restarted = daemon();
    assert!(matches!(
        wait(&mut retry(|| client.close(&survivor))),
        Err(NotificationError::StaleHandle)
    ));
    let fresh = accepted(wait(&mut admit(&client, request("mail", "Three"))));
    assert_eq!(fresh.server_owner(), restarted.unique_name);
    shutdown(stranger);
    shutdown(client);
}

#[test]
fn queued_work_cancels_rechecks_policy_and_shutdown_closes_admission() {
    let held = Arc::new(AtomicBool::new(true));
    let gate = Arc::new(Gate::default());
    let service = daemon_with(&["body"], Some((held.clone(), gate.clone())));
    let policy = NotificationPolicy::new();
    let client = NotificationClient::new(policy.clone()).unwrap();
    let mut running = admit(&client, request("mail", "Blocked"));
    assert!(poll_until(
        || running.status() == NotificationStatus::Running
    ));
    assert!(service.wait_calls(2), "Notify reached the daemon");
    let mut queued = admit(&client, request("mail", "Queued"));
    let cancelled = admit(&client, request("mail", "Cancelled"));
    assert_eq!(queued.status(), NotificationStatus::Queued);
    assert!(cancelled.cancel(), "queued work cancels");
    assert!(!cancelled.cancel(), "cancel is once only");
    assert!(!running.cancel(), "running work cannot cancel");
    assert!(policy.set_muted(true));
    held.store(false, Ordering::Release);
    gate.open();
    assert!(matches!(
        wait(&mut running),
        Ok(NotificationOutcome::Accepted(_))
    ));
    assert!(matches!(
        wait(&mut queued),
        Ok(NotificationOutcome::Suppressed(
            NotificationSuppression::GlobalMuted
        ))
    ));
    std::thread::sleep(QUIET);
    assert_eq!(
        service
            .members()
            .iter()
            .filter(|member| *member == "Notify")
            .count(),
        1,
        "the cancelled and suppressed requests never reached Notify"
    );
    assert!(policy.set_muted(false));
    client.request_shutdown();
    assert!(matches!(
        client.send(request("other", "late")),
        Err(NotificationError::Closed)
    ));
    assert!(matches!(
        client.capabilities(),
        Err(NotificationError::Closed)
    ));
    assert!(poll_until(|| client.try_join().unwrap()));
    assert!(client.try_join().unwrap(), "joining twice is harmless");
}

fn tray_properties(id: &str) -> TrayProperties {
    let mut properties = TrayProperties::new(id.into(), "Hex Tray".into());
    properties.category = TrayCategory::Communications;
    properties.window_id = KDE_WINDOW_ID;
    properties.icon_name = "mail".into();
    properties.icon_pixmaps =
        vec![TrayIconPixmap::new(ARGB_SIDE, ARGB_SIDE, vec![9; ARGB_BYTES]).unwrap()];
    properties.tooltip = TrayToolTip {
        icon_name: "tip".into(),
        pixmaps: Vec::new(),
        title: "Tip".into(),
        description: "<b>body</b>".into(),
    };
    properties
}

fn tray_snapshot(id: &str) -> Arc<TraySnapshot> {
    Arc::new(TraySnapshot::new(tray_properties(id)).unwrap())
}

fn tray_info(worker: &TrayWorker) -> hex_toolkit::system_tray::TrayInfo {
    match wait(&mut worker.submit(TrayRequest::Info).unwrap()) {
        Ok(TrayReply::Info(info)) => info,
        other => panic!("info: {other:?}"),
    }
}

/// A watcher at the StatusNotifierWatcher path that accepts or refuses registrations and
/// reports the given host state.
fn watcher(name: &'static str, accept: bool, host: bool) -> BusService {
    BusService::start(name, move |call| match call.member.as_deref() {
        _ if call.path.as_deref() != Some(WATCHER_PATH) => {
            Answer::Error("org.freedesktop.DBus.Error.UnknownObject")
        }
        Some("RegisterStatusNotifierItem") if accept => Answer::Return(Vec::new()),
        Some("RegisterStatusNotifierItem") => Answer::Error("org.hexverify.Refused"),
        Some("Get") => Answer::Return(vec![BusValue::Variant(Box::new(BusValue::Bool(host)))]),
        _ => Answer::Error(UNKNOWN_METHOD),
    })
}

fn item_call(
    connection: &mut hex_toolkit::desktop_bus::DesktopBusConnection,
    item: &str,
    interface: &str,
    member: &str,
    body: Vec<BusValue>,
) -> BusMessage {
    connection
        .call(item, ITEM_PATH, interface, member, body)
        .expect("item call transport")
}

fn get(
    connection: &mut hex_toolkit::desktop_bus::DesktopBusConnection,
    item: &str,
    interface: &str,
    property: &str,
) -> BusValue {
    let reply = item_call(
        connection,
        item,
        PROPERTIES,
        "Get",
        vec![
            BusValue::String(interface.into()),
            BusValue::String(property.into()),
        ],
    );
    match reply.body.as_slice() {
        [BusValue::Variant(value)] => (**value).clone(),
        other => panic!("{property}: {other:?} {:?}", reply.error_name),
    }
}

fn close_tray(mut worker: TrayWorker) {
    let mut closed = worker.submit(TrayRequest::Close).unwrap();
    assert!(matches!(wait(&mut closed), Ok(TrayReply::Closed)));
    assert!(poll_until(|| worker.try_join()), "tray worker exits");
}

#[test]
fn tray_snapshots_validate_before_any_worker_submission() {
    assert!(TrayIconPixmap::new(0, 1, Vec::new()).is_err());
    assert!(TrayIconPixmap::new(1, 1, vec![0; 3]).is_err());
    assert!(TrayIconPixmap::new(i32::MAX as u32 + 1, 1, Vec::new()).is_err());
    let pixmap = TrayIconPixmap::new(1, 1, vec![255, 1, 2, 3]).unwrap();
    assert_eq!(
        (pixmap.width(), pixmap.height(), pixmap.argb()),
        (1, 1, &[255u8, 1, 2, 3][..])
    );
    assert!(matches!(
        TraySnapshot::new(TrayProperties::new(String::new(), "t".into())),
        Err(TrayError::InvalidSnapshot("empty id"))
    ));
    let mut nul = TrayProperties::new("id".into(), "t".into());
    nul.tooltip.description = "a\0".into();
    assert!(TraySnapshot::new(nul).is_err());
    let snapshot = TraySnapshot::new(TrayProperties::new("id".into(), "t".into())).unwrap();
    assert_eq!(snapshot.properties().status, TrayStatus::Active);
    assert_eq!(
        snapshot.properties().category,
        TrayCategory::ApplicationStatus
    );
    assert_eq!(snapshot.properties().window_id, 0);
}

#[test]
fn failed_tray_factories_close_queued_work_and_refuse_later_requests() {
    let gate = Arc::new(Gate::default());
    let release = gate.clone();
    let mut worker = TrayWorker::with_factory(
        tray_snapshot("hex.factory"),
        TrayWatcherProtocol::Auto,
        move || {
            release.pass();
            Err(DesktopBusError::UnsupportedAddress)
        },
    )
    .unwrap();
    let mut info = worker.submit(TrayRequest::Info).unwrap();
    let dropped = worker.submit(TrayRequest::RefreshRegistration).unwrap();
    assert!(dropped.cancel(), "queued work cancels");
    drop(dropped);
    gate.open();
    assert!(matches!(wait(&mut info), Err(TrayError::Closed(_))));
    assert!(matches!(wait(&mut info), Err(TrayError::ResultTaken)));
    assert!(poll_until(|| worker.try_join()));
    let refused = worker
        .submit(TrayRequest::Info)
        .err()
        .expect("closed worker refuses");
    assert!(
        matches!(refused.request, TrayRequest::Info),
        "request is returned"
    );
}

#[test]
fn tray_registration_distinguishes_absent_rejecting_and_registered_watchers() {
    let worker = TrayWorker::connect_session(tray_snapshot("hex.registration")).unwrap();
    let info = tray_info(&worker);
    assert!(info.unique_name.starts_with(':'));
    assert!(matches!(
        info.registration,
        TrayRegistration::Unavailable { .. }
    ));
    let refusing = watcher(KDE_WATCHER, false, false);
    let refreshed = wait(&mut worker.submit(TrayRequest::RefreshRegistration).unwrap()).unwrap();
    let TrayReply::Registration(refreshed) = refreshed else {
        panic!("registration reply")
    };
    assert_eq!(
        refreshed.registration,
        TrayRegistration::Rejected {
            protocol: TrayWatcherProtocol::Kde,
            owner: refusing.unique_name.clone(),
            error_name: "org.hexverify.Refused".into(),
        }
    );
    drop(refusing);
    let fd = watcher(FD_WATCHER, true, false);
    wait(&mut worker.submit(TrayRequest::RefreshRegistration).unwrap()).unwrap();
    assert_eq!(
        tray_info(&worker).registration,
        TrayRegistration::Registered {
            protocol: TrayWatcherProtocol::Freedesktop,
            owner: fd.unique_name.clone(),
            host_available: Some(false),
        },
        "Auto falls back to the freedesktop watcher"
    );
    let register = fd
        .calls()
        .into_iter()
        .find(|call| call.member.as_deref() == Some("RegisterStatusNotifierItem"))
        .unwrap();
    assert_eq!(
        register.body,
        vec![BusValue::String(info.unique_name.clone())]
    );
    let kde = watcher(KDE_WATCHER, true, true);
    wait(&mut worker.submit(TrayRequest::RefreshRegistration).unwrap()).unwrap();
    assert_eq!(
        tray_info(&worker).registration,
        TrayRegistration::Registered {
            protocol: TrayWatcherProtocol::Kde,
            owner: kde.unique_name.clone(),
            host_available: Some(true),
        },
        "Auto prefers the KDE watcher"
    );
    drop(kde);
    assert!(
        poll_until(|| matches!(
            tray_info(&worker).registration,
            TrayRegistration::Unavailable { .. }
        )),
        "losing the watcher invalidates registration"
    );
    drop(fd);
    close_tray(worker);
}

#[test]
fn tray_properties_introspection_and_peer_calls_answer_exact_values() {
    let worker = TrayWorker::connect_session_with_protocol(
        tray_snapshot("hex.properties"),
        TrayWatcherProtocol::Kde,
    )
    .unwrap();
    let item = tray_info(&worker).unique_name;
    let mut client = peer();
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "Id"),
        BusValue::String("hex.properties".into())
    );
    assert_eq!(
        get(&mut client, &item, FD_ITEM, "Category"),
        BusValue::String("Communications".into())
    );
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "Status"),
        BusValue::String("Active".into())
    );
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "WindowId"),
        BusValue::I32(KDE_WINDOW_ID as i32)
    );
    assert_eq!(
        get(&mut client, &item, FD_ITEM, "WindowId"),
        BusValue::U32(KDE_WINDOW_ID)
    );
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "Menu"),
        BusValue::ObjectPath("/".into())
    );
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "ItemIsMenu"),
        BusValue::Bool(false)
    );
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "IconPixmap"),
        BusValue::Array {
            element_signature: "(iiay)".into(),
            values: vec![BusValue::Struct(vec![
                BusValue::I32(2),
                BusValue::I32(2),
                BusValue::ByteArray(vec![9; ARGB_BYTES]),
            ])],
        }
    );
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "ToolTip"),
        BusValue::Struct(vec![
            BusValue::String("tip".into()),
            BusValue::Array {
                element_signature: "(iiay)".into(),
                values: Vec::new(),
            },
            BusValue::String("Tip".into()),
            BusValue::String("<b>body</b>".into()),
        ])
    );
    let all = item_call(
        &mut client,
        &item,
        PROPERTIES,
        "GetAll",
        vec![BusValue::String(KDE_ITEM.into())],
    );
    let [BusValue::Array { values, .. }] = all.body.as_slice() else {
        panic!("GetAll dictionary")
    };
    assert_eq!(values.len(), PROPERTY_COUNT);
    let error = |reply: BusMessage| reply.error_name.unwrap_or_default();
    let set = item_call(
        &mut client,
        &item,
        PROPERTIES,
        "Set",
        vec![
            BusValue::String(KDE_ITEM.into()),
            BusValue::String("Title".into()),
            BusValue::Variant(Box::new(BusValue::String("x".into()))),
        ],
    );
    assert_eq!(error(set), "org.freedesktop.DBus.Error.PropertyReadOnly");
    let unknown = item_call(
        &mut client,
        &item,
        PROPERTIES,
        "Get",
        vec![
            BusValue::String(KDE_ITEM.into()),
            BusValue::String("Nope".into()),
        ],
    );
    assert_eq!(error(unknown), "org.freedesktop.DBus.Error.UnknownProperty");
    let foreign = item_call(
        &mut client,
        &item,
        PROPERTIES,
        "GetAll",
        vec![BusValue::String("org.example.Other".into())],
    );
    assert_eq!(
        error(foreign),
        "org.freedesktop.DBus.Error.UnknownInterface"
    );
    let wrong_path = client
        .call(
            &item,
            "/Elsewhere",
            PROPERTIES,
            "GetAll",
            vec![BusValue::String(KDE_ITEM.into())],
        )
        .unwrap();
    assert_eq!(
        error(wrong_path),
        "org.freedesktop.DBus.Error.UnknownObject"
    );
    let xml = item_call(
        &mut client,
        &item,
        "org.freedesktop.DBus.Introspectable",
        "Introspect",
        Vec::new(),
    );
    let [BusValue::String(xml)] = xml.body.as_slice() else {
        panic!("introspection text")
    };
    for fragment in [
        "<interface name=\"org.kde.StatusNotifierItem\">",
        "<interface name=\"org.freedesktop.StatusNotifierItem\">",
        "<property name=\"WindowId\" type=\"i\" access=\"read\"/>",
        "<property name=\"WindowId\" type=\"u\" access=\"read\"/>",
        "<method name=\"Scroll\">",
        "<interface name=\"org.freedesktop.DBus.Peer\">",
    ] {
        assert!(xml.contains(fragment), "introspection lists {fragment}");
    }
    let ping = item_call(
        &mut client,
        &item,
        "org.freedesktop.DBus.Peer",
        "Ping",
        Vec::new(),
    );
    assert_eq!(ping.kind, BusMessageKind::MethodReturn);
    let extra = item_call(
        &mut client,
        &item,
        "org.freedesktop.DBus.Introspectable",
        "Introspect",
        vec![BusValue::U32(1)],
    );
    assert_eq!(error(extra), INVALID_ARGS);
    close_tray(worker);
}

#[test]
fn tray_activation_and_scroll_input_queue_owned_events_with_limits() {
    let worker = TrayWorker::connect_session_with_protocol(
        tray_snapshot("hex.input"),
        TrayWatcherProtocol::Freedesktop,
    )
    .unwrap();
    let item = tray_info(&worker).unique_name;
    let mut client = peer();
    let sender = client.unique_name().to_owned();
    let point = |x: i32, y: i32| vec![BusValue::I32(x), BusValue::I32(y)];
    for (interface, member, body) in [
        (KDE_ITEM, "Activate", point(10, 20)),
        (FD_ITEM, "SecondaryActivate", point(-5, 7)),
        (KDE_ITEM, "ContextMenu", point(1, 2)),
        (
            KDE_ITEM,
            "Scroll",
            vec![BusValue::I32(i32::MIN), BusValue::String("vertical".into())],
        ),
        (
            FD_ITEM,
            "Scroll",
            vec![BusValue::I32(3), BusValue::String("horizontal".into())],
        ),
    ] {
        let reply = item_call(&mut client, &item, interface, member, body);
        assert_eq!(reply.kind, BusMessageKind::MethodReturn, "{member}");
    }
    for (member, body) in [
        (
            "Scroll",
            vec![BusValue::I32(1), BusValue::String("diagonal".into())],
        ),
        ("Activate", vec![BusValue::U32(1), BusValue::U32(2)]),
        ("Scroll", vec![BusValue::I32(1)]),
    ] {
        let reply = item_call(&mut client, &item, KDE_ITEM, member, body);
        assert_eq!(
            reply.error_name.as_deref(),
            Some(INVALID_ARGS),
            "{member} refuses"
        );
    }
    let mut seen = Vec::new();
    worker.dispatch_events(|event| seen.push((event.sequence, event.sender.clone(), event.input)));
    assert_eq!(
        seen,
        vec![
            (
                1,
                Some(sender.clone()),
                TrayInput::Activate { x: 10, y: 20 }
            ),
            (
                2,
                Some(sender.clone()),
                TrayInput::SecondaryActivate { x: -5, y: 7 }
            ),
            (
                3,
                Some(sender.clone()),
                TrayInput::ContextMenu { x: 1, y: 2 }
            ),
            (
                4,
                Some(sender.clone()),
                TrayInput::Scroll {
                    delta: i32::MIN,
                    orientation: TrayScrollOrientation::Vertical,
                },
            ),
            (
                5,
                Some(sender.clone()),
                TrayInput::Scroll {
                    delta: 3,
                    orientation: TrayScrollOrientation::Horizontal,
                },
            ),
        ]
    );
    assert!(worker.take_events().is_empty(), "draining consumes events");
    for index in 0..MAX_TRAY_EVENTS {
        let reply = item_call(
            &mut client,
            &item,
            KDE_ITEM,
            "Activate",
            point(index as i32, 0),
        );
        assert_eq!(reply.kind, BusMessageKind::MethodReturn);
    }
    let full = item_call(&mut client, &item, KDE_ITEM, "Activate", point(0, 0));
    assert_eq!(
        full.error_name.as_deref(),
        Some("org.freedesktop.DBus.Error.LimitsExceeded")
    );
    let drained = worker.take_events();
    assert_eq!(drained.len(), MAX_TRAY_EVENTS);
    assert_eq!(drained.last().unwrap().sequence, 5 + MAX_TRAY_EVENTS as u64);
    let again = item_call(&mut client, &item, KDE_ITEM, "Activate", point(0, 0));
    assert_eq!(
        again.kind,
        BusMessageKind::MethodReturn,
        "drained queue admits again"
    );
    close_tray(worker);
}

#[test]
fn tray_updates_signal_exact_changes_and_refuse_identity_changes() {
    let worker = TrayWorker::connect_session_with_protocol(
        tray_snapshot("hex.updates"),
        TrayWatcherProtocol::Kde,
    )
    .unwrap();
    let item = tray_info(&worker).unique_name;
    let mut client = peer();
    client
        .add_match(&format!("type='signal',sender='{item}'"))
        .unwrap();
    let mut changed = tray_properties("hex.updates");
    changed.title = "Renamed".into();
    changed.status = TrayStatus::NeedsAttention;
    let reply = wait(
        &mut worker
            .submit(TrayRequest::Update(Arc::new(
                TraySnapshot::new(changed).unwrap(),
            )))
            .unwrap(),
    );
    assert!(matches!(reply, Ok(TrayReply::Updated { .. })));
    let mut signals = Vec::new();
    let deadline = Instant::now() + DEADLINE;
    while signals.len() < 6 && Instant::now() < deadline {
        if let Some(message) = client.receive(Duration::from_millis(50)).unwrap() {
            if message.kind == BusMessageKind::Signal
                && message.sender.as_deref() == Some(item.as_str())
            {
                signals.push(message);
            }
        }
    }
    let names: Vec<_> = signals
        .iter()
        .map(|signal| {
            format!(
                "{}.{}",
                signal.interface.clone().unwrap_or_default(),
                signal.member.clone().unwrap_or_default()
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            "org.kde.StatusNotifierItem.NewTitle",
            "org.kde.StatusNotifierItem.NewStatus",
            "org.freedesktop.StatusNotifierItem.NewTitle",
            "org.freedesktop.StatusNotifierItem.NewStatus",
            "org.freedesktop.DBus.Properties.PropertiesChanged",
            "org.freedesktop.DBus.Properties.PropertiesChanged",
        ]
    );
    assert_eq!(
        signals[1].body,
        vec![BusValue::String("NeedsAttention".into())]
    );
    let changed_names = |signal: &BusMessage| match signal.body.get(1) {
        Some(BusValue::Array { values, .. }) => values
            .iter()
            .map(|entry| match entry {
                BusValue::DictEntry(key, _) => format!("{key:?}"),
                _ => String::new(),
            })
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert_eq!(
        changed_names(&signals[4]),
        ["String(\"Title\")", "String(\"Status\")"]
    );
    assert_eq!(signals[4].body[0], BusValue::String(KDE_ITEM.into()));
    assert_eq!(signals[5].body[0], BusValue::String(FD_ITEM.into()));
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "Title"),
        BusValue::String("Renamed".into())
    );
    let same = tray_properties("hex.updates");
    let mut same_changed = same;
    same_changed.title = "Renamed".into();
    same_changed.status = TrayStatus::NeedsAttention;
    let equal = wait(
        &mut worker
            .submit(TrayRequest::Update(Arc::new(
                TraySnapshot::new(same_changed).unwrap(),
            )))
            .unwrap(),
    );
    assert!(equal.is_ok());
    std::thread::sleep(QUIET);
    let mut extra = Vec::new();
    while let Some(message) = client.receive(Duration::ZERO).unwrap() {
        if message.kind == BusMessageKind::Signal
            && message.sender.as_deref() == Some(item.as_str())
        {
            extra.push(message);
        }
    }
    assert!(extra.is_empty(), "equal updates emit no signals");
    let mut moved = tray_properties("hex.other");
    moved.title = "x".into();
    let refused = wait(
        &mut worker
            .submit(TrayRequest::Update(Arc::new(
                TraySnapshot::new(moved).unwrap(),
            )))
            .unwrap(),
    );
    assert!(matches!(refused, Err(TrayError::IdentityChange)));
    assert_eq!(
        get(&mut client, &item, KDE_ITEM, "Id"),
        BusValue::String("hex.updates".into())
    );
    let mut closed = worker.submit(TrayRequest::Close).unwrap();
    assert!(!closed.cancel(), "an accepted close cannot be cancelled");
    let refused = worker
        .submit(TrayRequest::Info)
        .err()
        .expect("sealed after close");
    assert!(matches!(refused.request, TrayRequest::Info));
    assert!(matches!(wait(&mut closed), Ok(TrayReply::Closed)));
    let mut worker = worker;
    assert!(poll_until(|| worker.try_join()));
    let gone = client
        .call(
            &item,
            ITEM_PATH,
            "org.freedesktop.DBus.Peer",
            "Ping",
            Vec::new(),
        )
        .unwrap();
    assert_eq!(
        gone.kind,
        BusMessageKind::Error,
        "closed items leave the bus"
    );
}
