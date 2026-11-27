//! Module: hex_toolkit.tests.verify_hex.h06b.desktop
//! Purpose: Prove the lifecycle of the desktop bus codec, notification requests, images and
//! shared policies across clients, and the StatusNotifierItem worker from export to close.
//! Created: 2026-11-24
//! Architecture: Codec values are encoded, decoded and reused around refused operations
//! without sockets. Service scenarios own org.freedesktop.Notifications or talk to the tray
//! item on the private dbus-run-session bus; every client call is made only while a scripted
//! service owns the name it targets, so the bus never needs to start a service.

use crate::hex_h06_support::{Answer, BusService, peer, poll_until, strings, wait};
use hex_toolkit::desktop_bus::{
    BusMessage, BusMessageKind, BusValue, MAX_DESKTOP_BUS_MESSAGE_BYTES,
};
use hex_toolkit::desktop_notifications::{
    NotificationClient, NotificationError, NotificationHint, NotificationImageData,
    NotificationOutcome, NotificationPolicy, NotificationRequest, NotificationSuppression,
    ProductId,
};
use hex_toolkit::system_tray::{
    TrayProperties, TrayReply, TrayRequest, TraySnapshot, TrayWatcherProtocol, TrayWorker,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const DBUS: &str = "org.freedesktop.DBus";
const SERIAL: u32 = 11;
const ITEM_PATH: &str = "/StatusNotifierItem";
const KDE_ITEM: &str = "org.kde.StatusNotifierItem";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

fn product(name: &str) -> ProductId {
    ProductId::new(name).unwrap()
}

fn request(name: &str, summary: &str) -> NotificationRequest {
    NotificationRequest::new(product(name), summary.into()).unwrap()
}

/// The unique owner of a well-known name on the private bus, if any.
fn owner(name: &str) -> Option<String> {
    let mut connection = peer();
    let reply = connection
        .call(
            DBUS,
            "/org/freedesktop/DBus",
            DBUS,
            "GetNameOwner",
            vec![BusValue::String(name.into())],
        )
        .ok()?;
    match reply.body.as_slice() {
        [BusValue::String(owner)] => Some(owner.clone()),
        _ => None,
    }
}

fn admitted(
    client: &NotificationClient,
    request: NotificationRequest,
) -> Result<NotificationOutcome, NotificationError> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match client.send(request.clone()) {
            Err(NotificationError::Busy) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(1))
            }
            Err(error) => return Err(error),
            Ok(mut future) => return wait(&mut future),
        }
    }
}

#[test]
fn codec_messages_encode_identically_across_clones_reuse_and_refusals() {
    let mut message = BusMessage::new(
        BusMessageKind::MethodCall,
        vec![
            BusValue::String("hex".into()),
            BusValue::Array {
                element_signature: "{sv}".into(),
                values: vec![BusValue::DictEntry(
                    Box::new(BusValue::String("k".into())),
                    Box::new(BusValue::Variant(Box::new(BusValue::I32(-1)))),
                )],
            },
        ],
    );
    message.serial = SERIAL;
    message.path = Some("/hex/verify".into());
    message.interface = Some("org.hexverify.Codec".into());
    message.member = Some("Call".into());
    let first = message.encode().unwrap();
    let copy = message.clone();
    assert_eq!(
        copy.encode().unwrap(),
        first,
        "clones encode the same frame"
    );
    assert_eq!(
        message.encode().unwrap(),
        first,
        "encoding does not consume the message"
    );
    let decoded = BusMessage::decode(&first).unwrap();
    assert_eq!(
        decoded.encode().unwrap(),
        first,
        "decode then encode round-trips bytes"
    );
    message.serial = 0;
    assert!(message.encode().is_err(), "a zero serial refuses");
    message.serial = SERIAL;
    assert_eq!(
        message.encode().unwrap(),
        first,
        "the refusal changed nothing"
    );
    assert!(BusMessage::decode(&first[..first.len() / 2]).is_err());
    assert_eq!(
        BusMessage::decode(&first).unwrap(),
        decoded,
        "a failed decode leaves later decoding intact"
    );
    let oversized = BusMessage {
        body: vec![BusValue::ByteArray(vec![0; MAX_DESKTOP_BUS_MESSAGE_BYTES])],
        ..message.clone()
    };
    assert!(oversized.encode().is_err(), "the packet limit refuses");
    drop(oversized);
    assert_eq!(message.encode().unwrap(), first);
    let value = BusValue::Struct(vec![BusValue::U32(1), BusValue::String("x".into())]);
    let signature = value.signature().unwrap();
    let moved = value.clone();
    drop(value);
    assert_eq!(
        moved.signature().unwrap(),
        signature,
        "values own their content"
    );
}

fn image() -> NotificationImageData {
    NotificationImageData::new(2, 1, 8, false, vec![1, 2, 3, 4, 5, 6, 0, 0]).unwrap()
}

/// The (iiibiiay) image-data hint of the last Notify call, if any.
fn image_hint(service: &BusService) -> Option<BusValue> {
    let calls = service.calls();
    let notify = calls
        .iter()
        .rev()
        .find(|call| call.member.as_deref() == Some("Notify"))?;
    let BusValue::Array { values, .. } = notify.body.get(6)? else {
        return None;
    };
    values.iter().find_map(|entry| match entry {
        BusValue::DictEntry(key, value) if **key == BusValue::String("image-data".into()) => {
            match &**value {
                BusValue::Variant(inner) => Some((**inner).clone()),
                _ => None,
            }
        }
        _ => None,
    })
}

#[test]
fn shared_policies_requests_and_images_outlive_clients_and_suppress_before_notify() {
    let mut next = 0;
    let service = BusService::start(NOTIFICATIONS, move |call| match call.member.as_deref() {
        Some("GetCapabilities") => Answer::Return(vec![strings(&["body", "actions"])]),
        Some("Notify") => {
            next += 1;
            Answer::Return(vec![BusValue::U32(next)])
        }
        _ => Answer::Error("org.freedesktop.DBus.Error.UnknownMethod"),
    });
    assert_eq!(
        owner(NOTIFICATIONS),
        Some(service.unique_name.clone()),
        "our daemon owns the name"
    );
    let policy = NotificationPolicy::new();
    let first = NotificationClient::new(policy.clone()).unwrap();
    let second = NotificationClient::new(policy.clone()).unwrap();
    let mut pictured = request("mail", "with image");
    pictured.hints = vec![NotificationHint::image_data(image())];
    let reused = pictured.clone();
    assert!(matches!(
        admitted(&first, pictured),
        Ok(NotificationOutcome::Accepted(_))
    ));
    let hint = image_hint(&service).expect("image-data hint");
    assert_eq!(
        hint,
        BusValue::Struct(vec![
            BusValue::I32(2),
            BusValue::I32(1),
            BusValue::I32(8),
            BusValue::Bool(false),
            BusValue::I32(8),
            BusValue::I32(3),
            BusValue::ByteArray(vec![1, 2, 3, 4, 5, 6, 0, 0]),
        ]),
        "signed dimensions, stride, alpha, bits, channels and the exact padded bytes"
    );
    assert!(
        matches!(
            admitted(&second, reused),
            Ok(NotificationOutcome::Accepted(_))
        ),
        "a request is reusable after another client sent its twin"
    );
    let notifies = || {
        service
            .members()
            .iter()
            .filter(|member| *member == "Notify")
            .count()
    };
    assert_eq!(notifies(), 2);
    assert!(policy.set_product_muted(&product("mail"), true));
    for client in [&first, &second] {
        assert!(matches!(
            admitted(client, request("mail", "muted")),
            Ok(NotificationOutcome::Suppressed(
                NotificationSuppression::ProductMuted
            ))
        ));
    }
    assert!(matches!(
        admitted(&first, request("chat", "other product")),
        Ok(NotificationOutcome::Accepted(_))
    ));
    assert!(policy.set_muted(true));
    assert!(matches!(
        admitted(&second, request("chat", "muted globally")),
        Ok(NotificationOutcome::Suppressed(
            NotificationSuppression::GlobalMuted
        ))
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(notifies(), 3, "suppressed requests never reach Notify");
    let exported = policy.export_json().unwrap();
    first.request_shutdown();
    assert!(poll_until(|| first.try_join().unwrap()));
    // The policy gate precedes admission: a muted policy still answers Suppressed locally.
    let muted = first
        .send(request("chat", "late"))
        .map(|mut future| wait(&mut future));
    assert!(
        matches!(
            muted,
            Ok(Ok(NotificationOutcome::Suppressed(
                NotificationSuppression::GlobalMuted
            )))
        ),
        "{muted:?}"
    );
    let capabilities = first.capabilities().err();
    assert!(
        matches!(capabilities, Some(NotificationError::Closed)),
        "{capabilities:?}"
    );
    assert_eq!(
        policy.export_json().unwrap(),
        exported,
        "the policy outlives its clients"
    );
    let fresh = NotificationPolicy::new();
    assert!(fresh.restore_json(&exported).unwrap());
    assert!(
        policy
            .restore_json(&NotificationPolicy::new().export_json().unwrap())
            .unwrap()
    );
    assert!(
        matches!(
            admitted(&second, request("mail", "restored")),
            Ok(NotificationOutcome::Accepted(_))
        ),
        "a restore applies to running clients"
    );
    let closed = first.send(request("mail", "after shutdown")).err();
    assert!(
        matches!(closed, Some(NotificationError::Closed)),
        "{closed:?}"
    );
    assert!(
        fresh.config().muted,
        "independent policies do not share state"
    );
    assert!(policy.restore_json("{").is_err());
    assert!(
        !policy.config().muted,
        "a malformed restore changes nothing"
    );
    let capabilities = second.capabilities().map(|mut future| wait(&mut future));
    assert!(matches!(capabilities, Ok(Ok(_))), "{capabilities:?}");
    second.request_shutdown();
    assert!(poll_until(|| second.try_join().unwrap()));
    assert!(second.try_join().unwrap(), "joining twice is harmless");
    drop(service);
}

fn tray_snapshot(id: &str, title: &str) -> Arc<TraySnapshot> {
    Arc::new(TraySnapshot::new(TrayProperties::new(id.into(), title.into())).unwrap())
}

fn title(
    connection: &mut hex_toolkit::desktop_bus::DesktopBusConnection,
    item: &str,
) -> Option<String> {
    let reply = connection
        .call(
            item,
            ITEM_PATH,
            PROPERTIES,
            "Get",
            vec![
                BusValue::String(KDE_ITEM.into()),
                BusValue::String("Title".into()),
            ],
        )
        .ok()?;
    match reply.body.as_slice() {
        [BusValue::Variant(value)] => match &**value {
            BusValue::String(text) => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

#[test]
fn tray_items_answer_until_closed_and_refuse_every_request_after() {
    let snapshot = tray_snapshot("hex.lifecycle", "First");
    let mut worker =
        TrayWorker::connect_session_with_protocol(snapshot.clone(), TrayWatcherProtocol::Kde)
            .unwrap();
    let info = match wait(&mut worker.submit(TrayRequest::Info).unwrap()) {
        Ok(TrayReply::Info(info)) => info,
        other => panic!("info: {other:?}"),
    };
    let item = info.unique_name.clone();
    let mut client = peer();
    assert_eq!(title(&mut client, &item).as_deref(), Some("First"));
    let introspection = client
        .call(
            &item,
            ITEM_PATH,
            "org.freedesktop.DBus.Introspectable",
            "Introspect",
            Vec::new(),
        )
        .unwrap();
    assert!(
        matches!(introspection.body.as_slice(), [BusValue::String(xml)] if xml.contains(KDE_ITEM)),
        "introspection advertises the item interface"
    );
    let activated = client
        .call(
            &item,
            ITEM_PATH,
            KDE_ITEM,
            "Activate",
            vec![BusValue::I32(4), BusValue::I32(5)],
        )
        .unwrap();
    assert_eq!(activated.kind, BusMessageKind::MethodReturn);
    let scrolled = client
        .call(
            &item,
            ITEM_PATH,
            KDE_ITEM,
            "Scroll",
            vec![BusValue::I32(-2), BusValue::String("horizontal".into())],
        )
        .unwrap();
    assert_eq!(scrolled.kind, BusMessageKind::MethodReturn);
    let update = tray_snapshot("hex.lifecycle", "Second");
    let updated = wait(&mut worker.submit(TrayRequest::Update(update.clone())).unwrap());
    assert!(
        matches!(updated, Ok(TrayReply::Updated { .. })),
        "{updated:?}"
    );
    assert_eq!(title(&mut client, &item).as_deref(), Some("Second"));
    assert_eq!(
        snapshot.properties().title,
        "First",
        "submitted snapshots stay immutable"
    );
    let events = worker.take_events();
    assert_eq!(
        events.len(),
        2,
        "activation and scroll were queued for the caller"
    );
    let mut closed = worker.submit(TrayRequest::Close).unwrap();
    assert!(matches!(wait(&mut closed), Ok(TrayReply::Closed)));
    assert!(poll_until(|| worker.try_join()), "the worker exits");
    let refused = worker
        .submit(TrayRequest::Info)
        .err()
        .expect("closed workers refuse");
    assert!(
        matches!(refused.request, TrayRequest::Info),
        "the request is handed back"
    );
    let gone = client.call(
        &item,
        ITEM_PATH,
        PROPERTIES,
        "Get",
        vec![
            BusValue::String(KDE_ITEM.into()),
            BusValue::String("Title".into()),
        ],
    );
    assert!(
        gone.map_or(true, |reply| reply.kind == BusMessageKind::Error),
        "the item's connection is gone after close"
    );
    assert!(
        worker.take_events().is_empty(),
        "nothing arrives after close"
    );
    let reopened =
        TrayWorker::connect_session_with_protocol(update, TrayWatcherProtocol::Kde).unwrap();
    let mut close_again = reopened.submit(TrayRequest::Close).unwrap();
    assert!(
        matches!(wait(&mut close_again), Ok(TrayReply::Closed)),
        "snapshots are reusable"
    );
    let mut reopened = reopened;
    assert!(poll_until(|| reopened.try_join()));
}
