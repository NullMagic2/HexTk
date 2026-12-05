//! Module: hex_toolkit.tests.verify_hex.c4.desktop
//! Purpose: Prove the lifecycle of an exported desktop object on the runner's private bus:
//! replies, errors and signals while the exporter lives, then a pending call and a later call
//! after the exporter's connection is gone.
//! Created: 2026-11-30
//! Architecture: Two connections on the runner's private no-activation bus. The exporter owns
//! a test name before any call is made and serves on its own thread; the client calls it with
//! bounded timeouts. Nothing is activated and no user bus is reached.

use crate::hex_h06_support::peer;
use hex_toolkit::desktop_bus::{BusMessageKind, BusValue, DesktopBusError};
use std::sync::mpsc;
use std::time::Duration;

const NAME: &str = "org.hextk.verify.c4.Export";
const PATH: &str = "/org/hextk/verify/c4";
const INTERFACE: &str = "org.hextk.verify.c4";
const FAILURE: &str = "org.hextk.verify.c4.Error.Refused";
const WAIT: Duration = Duration::from_secs(5);
const NAME_OWNER_FLAGS: u32 = 4;

/// The error name of a call that ended in an error reply, delivered either as the reply
/// message or as a typed remote error; None for any other outcome.
fn error_name(
    result: &Result<hex_toolkit::desktop_bus::BusMessage, DesktopBusError>,
) -> Option<String> {
    match result {
        Ok(message) if message.kind == BusMessageKind::Error => message.error_name.clone(),
        Err(DesktopBusError::RemoteError(message)) => message.error_name.clone(),
        _ => None,
    }
}

#[test]
fn exported_objects_reply_fail_and_signal_until_their_connection_ends() {
    let (ready, ready_rx) = mpsc::channel();
    let (finish, finish_rx) = mpsc::channel::<()>();
    let exporter = std::thread::spawn(move || {
        let mut server = peer();
        let owned = server.request_name(NAME, NAME_OWNER_FLAGS).unwrap();
        ready
            .send((owned, server.unique_name().to_owned()))
            .unwrap();
        let mut served = Vec::new();
        while served.len() < 3 {
            let Some(message) = server.receive(WAIT).unwrap() else {
                break;
            };
            if message.kind != BusMessageKind::MethodCall || message.path.as_deref() != Some(PATH) {
                continue;
            }
            let member = message.member.clone().unwrap_or_default();
            match member.as_str() {
                "Echo" => {
                    let body = message.body.clone();
                    server.reply(&message, body).unwrap();
                    server
                        .signal(
                            PATH,
                            INTERFACE,
                            "Echoed",
                            vec![BusValue::String("e".into())],
                        )
                        .unwrap();
                }
                "Fail" => {
                    server
                        .reply_error(&message, FAILURE, vec![BusValue::String("no".into())])
                        .unwrap();
                }
                // The last call is left pending: the exporter drops its connection instead.
                _ => {}
            }
            served.push(member);
        }
        let _ = finish_rx.recv_timeout(WAIT);
        drop(server);
        served
    });
    let (owned, exporter_name) = ready_rx.recv_timeout(WAIT).unwrap();
    assert_eq!(owned, 1, "primary owner of the test name");

    let mut client = peer();
    assert_eq!(client.get_name_owner(NAME).unwrap(), exporter_name);
    client
        .add_match(&format!("type='signal',interface='{INTERFACE}'"))
        .unwrap();
    let reply = client
        .call_timeout(NAME, PATH, INTERFACE, "Echo", vec![BusValue::U32(7)], WAIT)
        .unwrap();
    assert_eq!(reply.kind, BusMessageKind::MethodReturn);
    assert_eq!(reply.body, [BusValue::U32(7)]);
    let signal = loop {
        let message = client.receive(WAIT).unwrap().expect("the Echoed signal");
        if message.kind == BusMessageKind::Signal && message.member.as_deref() == Some("Echoed") {
            break message;
        }
    };
    assert_eq!(signal.sender.as_deref(), Some(exporter_name.as_str()));
    let failed = client.call_timeout(NAME, PATH, INTERFACE, "Fail", Vec::new(), WAIT);
    assert_eq!(error_name(&failed).as_deref(), Some(FAILURE), "{failed:?}");
    assert_eq!(failed.unwrap().body, [BusValue::String("no".into())]);

    // A call the exporter never answers ends with the bus's error once its connection closes.
    let (pending_tx, pending_rx) = mpsc::channel();
    let caller = std::thread::spawn(move || {
        let result = client.call_timeout(NAME, PATH, INTERFACE, "Hold", Vec::new(), WAIT);
        pending_tx.send(()).unwrap();
        (client, result)
    });
    // The exporter waits for this only after it has read Hold, so the pending call is
    // queued at the exporter before its connection drops.
    finish.send(()).unwrap();
    let served = exporter.join().unwrap();
    assert_eq!(served, ["Echo", "Fail", "Hold"]);
    pending_rx.recv_timeout(WAIT * 2).unwrap();
    let (mut client, held) = caller.join().unwrap();
    assert_eq!(
        error_name(&held).as_deref(),
        Some("org.freedesktop.DBus.Error.NoReply"),
        "{held:?}"
    );
    // After the exporter is gone its name has no owner: the client's owner lookup refuses
    // before any call is sent, so nothing can be activated.
    let gone = client.call_timeout(NAME, PATH, INTERFACE, "Echo", Vec::new(), WAIT);
    assert_eq!(
        error_name(&gone).as_deref(),
        Some("org.freedesktop.DBus.Error.NameHasNoOwner"),
        "{gone:?}"
    );
}
